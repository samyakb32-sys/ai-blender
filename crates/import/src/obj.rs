//! Wavefront OBJ: `v` (with a colour, if it has one), `vt`, `vn`, `f` (polygons; 1-based or
//! negative indices). For one mesh the `o`/`g` names become face tags and the materials stay
//! out; as a scene every `o` is an object, with the materials of the `.mtl` file and their
//! pictures. Lines and points are dropped with a warning.

use crate::document::*;
use crate::gltf::Loader;
use crate::shade::Corners;
use crate::{check_solid, image, Imported, Welder};
use engine3d_geometry::Mesh;
use glam::{DMat4, DVec3};
use std::collections::{BTreeSet, HashMap};

/// The corners of a face: point, texture place, normal.
type Corner = (usize, Option<usize>, Option<usize>);

struct RawFace {
    corners: std::ops::Range<usize>,
    /// Which names it belongs to.
    object: Option<usize>,
    group: Option<usize>,
    material: Option<usize>,
    /// Whether the file says it is smooth, if it says so.
    smooth: Option<bool>,
}

#[derive(Default)]
struct Raw {
    v: Vec<[f64; 3]>,
    /// As light; as long as `v`, or empty.
    colors: Vec<[f32; 3]>,
    vt: Vec<[f32; 2]>,
    vn: Vec<[f32; 3]>,
    corners: Vec<Corner>,
    faces: Vec<RawFace>,
    objects: Vec<String>,
    groups: Vec<String>,
    materials: Vec<String>,
    libraries: Vec<String>,
    lines: usize,
}

fn number(names: &mut Vec<String>, index: &mut HashMap<String, usize>, name: &str) -> usize {
    *index.entry(name.to_owned()).or_insert_with(|| {
        names.push(name.to_owned());
        names.len() - 1
    })
}

fn read(bytes: &[u8], m: &DMat4) -> Result<Raw, String> {
    // Names in other alphabets come in old encodings; the numbers are plain either way.
    let text = String::from_utf8_lossy(bytes).replace("\\\r\n", " ");
    let text = text.replace("\\\n", " ");
    let mut r = Raw::default();
    let mut seen: [HashMap<String, usize>; 3] = Default::default();
    let (mut object, mut group, mut material, mut smooth) = (None, None, None, None);
    let flip = m.determinant() < 0.0;
    for (ln, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut it = line.split_whitespace();
        let Some(kw) = it.next() else { continue };
        let rest = line[kw.len()..].trim();
        let nums = |it: std::str::SplitWhitespace| -> Result<Vec<f64>, String> {
            it.map(|t| {
                t.parse::<f64>()
                    .ok()
                    .filter(|x| x.is_finite())
                    .ok_or_else(|| format!("line {}: bad number {t:?}", ln + 1))
            })
            .collect()
        };
        match kw {
            "v" => {
                let n = nums(it)?;
                if n.len() < 3 {
                    return Err(format!("line {}: vertex needs x y z", ln + 1));
                }
                let p = m.transform_point3(DVec3::new(n[0], n[1], n[2]));
                if n.len() >= 6 {
                    let c = [n[3], n[4], n[5]];
                    r.colors.resize(r.v.len(), [1.0; 3]);
                    r.colors
                        .push(c.map(|c| image::from_srgb(c.clamp(0.0, 1.0)) as f32));
                } else if !r.colors.is_empty() {
                    r.colors.push([1.0; 3]);
                }
                r.v.push(p.to_array());
            }
            "vt" => {
                let n = nums(it)?;
                let u = n.first().copied().unwrap_or(0.0) as f32;
                let w = n.get(1).copied().unwrap_or(0.0) as f32;
                if !u.is_finite() || !w.is_finite() {
                    return Err(format!("line {}: texture coordinate out of range", ln + 1));
                }
                r.vt.push([u, 1.0 - w]); // OBJ v points up; glTF/engine v points down
            }
            "vn" => {
                let n = nums(it)?;
                r.vn.push([0, 1, 2].map(|k| n.get(k).copied().unwrap_or(0.0) as f32));
            }
            "f" => {
                let begin = r.corners.len();
                for tok in it {
                    let mut parts = tok.split('/');
                    let resolve = |s: Option<&str>, len: usize| -> Result<Option<usize>, String> {
                        match s.filter(|s| !s.is_empty()) {
                            None => Ok(None),
                            Some(s) => {
                                let i: i64 = s
                                    .parse()
                                    .map_err(|_| format!("line {}: bad index {s:?}", ln + 1))?;
                                let k = if i > 0 {
                                    i - 1
                                } else {
                                    (len as i64).saturating_add(i)
                                };
                                if i == 0 || k < 0 || k as usize >= len {
                                    return Err(format!("line {}: index {i} out of range", ln + 1));
                                }
                                Ok(Some(k as usize))
                            }
                        }
                    };
                    let v = resolve(parts.next(), r.v.len())?
                        .ok_or_else(|| format!("line {}: face corner without a vertex", ln + 1))?;
                    let t = resolve(parts.next(), r.vt.len())?;
                    let n = resolve(parts.next(), r.vn.len())?;
                    r.corners.push((v, t, n));
                }
                if flip {
                    r.corners[begin..].reverse();
                }
                r.faces.push(RawFace {
                    corners: begin..r.corners.len(),
                    object,
                    group,
                    material,
                    smooth,
                });
            }
            "o" => {
                object = (!rest.is_empty()).then(|| number(&mut r.objects, &mut seen[0], rest));
                group = None;
            }
            "g" => {
                group = (!rest.is_empty()).then(|| number(&mut r.groups, &mut seen[1], rest));
            }
            "usemtl" => {
                material = (!rest.is_empty()).then(|| number(&mut r.materials, &mut seen[2], rest));
            }
            "mtllib" => r.libraries.push(rest.to_owned()),
            "s" => smooth = Some(!matches!(rest, "off" | "0")),
            "l" | "p" => r.lines += 1,
            _ => {}
        }
    }
    Ok(r)
}

impl Raw {
    fn warn(&self, bad: usize, warnings: &mut Vec<String>) {
        if self.lines > 0 {
            warnings.push(format!("{} line/point elements dropped", self.lines));
        }
        if bad > 0 {
            warnings.push(format!(
                "{bad} degenerate faces (fewer than 3 distinct corners) dropped"
            ));
        }
    }

    /// Some of the faces as a mesh, their normals, and how many were none. `tag` names them.
    fn mesh<'a>(
        &'a self,
        faces: impl Iterator<Item = &'a RawFace>,
        tag: impl Fn(&RawFace) -> Option<&'a str>,
    ) -> (Mesh, Vec<Corners>, usize) {
        let mut weld = Welder::default();
        let (mut out, mut normals, mut bad) = (Vec::new(), Vec::new(), 0);
        let mut colors: Vec<[f32; 3]> = Vec::new();
        // No normals, and the file says of every face that it is flat.
        let mut flat = true;
        for f in faces {
            let own = &self.corners[f.corners.clone()];
            let place = |c: &Corner| (self.v[c.0], c.1.map_or([0.0; 2], |t| self.vt[t]));
            let corners: Vec<_> = own.iter().map(place).collect();
            if !weld.face(&mut out, &corners, tag(f)) {
                bad += 1;
                continue;
            }
            flat &= f.smooth == Some(false) && own.iter().all(|c| c.2.is_none());
            let at = |c: &Corner| Some((weld.find(self.v[c.0])?, self.vn[c.2?]));
            normals.push(own.iter().filter_map(at).collect());
            if !self.colors.is_empty() {
                colors.resize(weld.positions.len(), [1.0; 3]);
                for c in own {
                    if let Some(i) = weld.find(self.v[c.0]) {
                        colors[i as usize] = self.colors[c.0];
                    }
                }
            }
        }
        colors.resize(weld.positions.len(), [1.0; 3]);
        if colors.iter().all(|c| *c == [1.0; 3]) {
            colors.clear();
        }
        let mesh = Mesh {
            positions: weld.positions,
            faces: out,
            colors,
            smooth_deg: flat.then_some(0.0),
        };
        (mesh, normals, bad)
    }
}

/// Parse OBJ text into one mesh, transforming positions by `m`.
pub fn parse(bytes: &[u8], m: &DMat4) -> Result<Imported, String> {
    let r = read(bytes, m)?;
    let mut warnings = Vec::new();
    if !(r.materials.is_empty() && r.libraries.is_empty()) {
        warnings.push("the materials of the file stay out; scene.import brings them in".into());
    }
    let tag = |f: &RawFace| {
        let name = f.group.map(|i| &r.groups[i]);
        name.or(f.object.map(|i| &r.objects[i])).map(|s| &**s)
    };
    let (mut mesh, normals, bad) = r.mesh(r.faces.iter(), tag);
    r.warn(bad, &mut warnings);
    if mesh.smooth_deg.is_none() {
        mesh.smooth_deg = crate::shade::smooth_deg(&mesh, &normals);
    }
    check_solid(&mut mesh, &mut warnings);
    Ok(Imported { mesh, warnings })
}

/// Parse OBJ text into a scene: a node for each object, one mesh each, with materials.
/// `name` is the file's own.
pub fn scene(bytes: &[u8], m: &DMat4, name: &str, load: Loader) -> Result<Document, String> {
    let r = read(bytes, m)?;
    let mut doc = Document::default();
    let file = name.rsplit(['/', '\\']).next().unwrap_or("");
    let stem = file.rsplit_once('.').map_or(file, |s| s.0);
    // The faces of each object by material.
    type Coats<'a> = Vec<(Option<usize>, Vec<&'a RawFace>)>;
    let mut parts: Vec<(Option<usize>, Coats)> = Vec::new();
    let mut place: HashMap<Option<usize>, usize> = HashMap::new();
    let mut coat: HashMap<(usize, Option<usize>), usize> = HashMap::new();
    for f in &r.faces {
        let i = *place.entry(f.object).or_insert_with(|| {
            parts.push((f.object, Vec::new()));
            parts.len() - 1
        });
        let own = &mut parts[i].1;
        let k = *coat.entry((i, f.material)).or_insert_with(|| {
            own.push((f.material, Vec::new()));
            own.len() - 1
        });
        own[k].1.push(f);
    }
    let materials = materials(&mut doc, &r, stem, load);
    let mut bad = 0;
    for (object, coats) in parts {
        let name = match object {
            Some(i) => r.objects[i].clone(),
            None if stem.is_empty() => "object".to_owned(),
            None => stem.to_owned(),
        };
        let mut mesh = GMesh {
            name: Some(name.clone()),
            ..Default::default()
        };
        for (material, faces) in coats {
            let tag = |f: &RawFace| f.group.map(|i| &*r.groups[i]);
            let (made, normals, b) = r.mesh(faces.into_iter(), tag);
            bad += b;
            mesh.primitives.push(GPrim {
                mesh: made,
                material: material.map(|i| materials[i]),
                by_tag: Vec::new(),
                skin_weights: None,
                normals,
                shapes: Vec::new(),
                moves: Vec::new(),
            });
        }
        doc.meshes.push(mesh);
        doc.nodes.push(GNode {
            name: Some(name),
            mesh: Some(doc.meshes.len() - 1),
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            ..Default::default()
        });
    }
    doc.roots = (0..doc.nodes.len()).collect();
    r.warn(bad, &mut doc.warnings);
    Ok(doc)
}

/// What an `.mtl` file says of a material.
#[derive(Default, Clone)]
struct Coat {
    color: Option<[f64; 3]>,
    shine: Option<[f64; 3]>,
    glow: [f64; 3],
    exponent: Option<f64>,
    rough: Option<f64>,
    metal: Option<f64>,
    solid: Option<f64>,
    ior: Option<f64>,
    illum: Option<u32>,
    coat: f64,
    coat_rough: Option<f64>,
    /// By the key without `map_`, in small letters.
    maps: HashMap<String, Map>,
}

#[derive(Default, Clone)]
struct Map {
    file: String,
    shift: [f64; 2],
    times: Option<[f64; 2]>,
    bump: Option<f64>,
}

/// `-o 0.5 0 -s 2 2 -bm 0.3 the picture.png`
fn map(rest: &str) -> Map {
    let mut out = Map::default();
    let mut left = rest;
    fn word(s: &str) -> Option<(&str, &str)> {
        let s = s.trim_start();
        (!s.is_empty()).then(|| s.split_at(s.find(char::is_whitespace).unwrap_or(s.len())))
    }
    while let Some((w, after)) = word(left).filter(|w| w.0.starts_with('-')) {
        let numbers = |most: usize| {
            let (mut v, mut at) = (Vec::new(), after);
            while let Some((w, next)) = word(at).filter(|_| v.len() < most) {
                let Some(n) = w.parse::<f64>().ok().filter(|n| n.is_finite()) else {
                    break;
                };
                v.push(n);
                at = next;
            }
            (v, at)
        };
        let skip = |n: usize| {
            let mut at = after;
            for _ in 0..n {
                at = word(at).map_or("", |w| w.1);
            }
            at
        };
        left = match w {
            "-o" | "-s" => {
                let (v, at) = numbers(3);
                if let Some(a) = v.first() {
                    let b = v.get(1).copied();
                    if w == "-o" {
                        out.shift = [*a, b.unwrap_or(0.0)];
                    } else {
                        out.times = Some([*a, b.unwrap_or(1.0)]);
                    }
                }
                at
            }
            "-t" => numbers(3).1,
            "-mm" => numbers(2).1,
            "-bm" => {
                let (v, at) = numbers(1);
                out.bump = v.first().copied();
                at
            }
            "-blendu" | "-blendv" | "-boost" | "-cc" | "-clamp" | "-imfchan" | "-texres"
            | "-type" | "-colorspace" => skip(1),
            _ => break,
        };
    }
    out.file = left.trim().trim_matches('"').replace('\\', "/");
    out
}

fn library(text: &str, out: &mut HashMap<String, Coat>) {
    let mut now: Option<String> = None;
    for raw in text.lines() {
        // A `#` may be in the name of a picture; only at the start it begins a remark.
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some(kw) = line.split_whitespace().next() else {
            continue;
        };
        let rest = line[kw.len()..].trim();
        let key = kw.to_ascii_lowercase();
        if key == "newmtl" {
            now = Some(rest.to_owned());
            out.insert(rest.to_owned(), Coat::default());
            continue;
        }
        let Some(c) = now.as_ref().and_then(|n| out.get_mut(n)) else {
            continue;
        };
        let n: Vec<f64> = rest
            .split_whitespace()
            .map_while(|t| t.parse::<f64>().ok().filter(|v| v.is_finite()))
            .collect();
        let one = n.first().copied();
        // One number stands for all three.
        let three = one.map(|r| {
            let at = |k: usize| n.get(k).copied().unwrap_or(r).max(0.0);
            [r.max(0.0), at(1), at(2)]
        });
        match &*key {
            "kd" => c.color = three,
            "ks" => c.shine = three,
            "ke" => c.glow = three.unwrap_or_default(),
            "ns" => c.exponent = one,
            "ni" => c.ior = one,
            "d" => c.solid = one.or(n.get(1).copied()).or(c.solid),
            "tr" => c.solid = c.solid.or(one.map(|t| 1.0 - t)),
            "illum" => c.illum = one.map(|v| v as u32),
            "pr" => c.rough = one,
            "pm" => c.metal = one,
            "pc" => c.coat = one.unwrap_or(0.0),
            "pcr" => c.coat_rough = one,
            _ => {
                let of = match key.strip_prefix("map_") {
                    Some("bump") => "bump",
                    Some("kn") => "norm",
                    Some(k) => k,
                    None if key == "bump" || key == "norm" => &key,
                    None => continue,
                };
                let m = map(rest);
                if !m.file.is_empty() {
                    c.maps.insert(of.to_owned(), m);
                }
            }
        }
    }
}

/// The materials of the file, by its own numbers.
fn materials(doc: &mut Document, r: &Raw, stem: &str, load: Loader) -> Vec<usize> {
    if r.materials.is_empty() {
        return Vec::new();
    }
    let mut known: HashMap<String, Coat> = HashMap::new();
    let mut read = |doc: &mut Document, file: &str| match load(&file.replace('\\', "/")) {
        Ok(b) => {
            library(&String::from_utf8_lossy(&b), &mut known);
            true
        }
        Err(e) => {
            doc.warnings.push(format!("materials of '{file}': {e}"));
            false
        }
    };
    let mut done = BTreeSet::new();
    for l in r.libraries.iter().filter(|l| done.insert(*l)) {
        // One name with spaces, or several.
        let before = doc.warnings.len();
        if !read(doc, l) && l.contains(char::is_whitespace) {
            doc.warnings.truncate(before);
            for one in l.split_whitespace() {
                read(doc, one);
            }
        }
    }
    if r.libraries.is_empty() && !stem.is_empty() {
        let before = doc.warnings.len();
        read(doc, &format!("{stem}.mtl"));
        doc.warnings.truncate(before);
    }
    let missing: Vec<&str> = r
        .materials
        .iter()
        .filter(|m| !known.contains_key(*m))
        .map(|m| &**m)
        .collect();
    if !missing.is_empty() {
        let some = missing.iter().take(5).copied().collect::<Vec<_>>();
        doc.warnings.push(format!(
            "no description of the material(s) {}{}; they are plain grey",
            some.join(", "),
            if missing.len() > 5 { ", .." } else { "" }
        ));
    }
    let mut pictures: HashMap<String, Option<usize>> = HashMap::new();
    for name in &r.materials {
        let c = known.get(name).cloned().unwrap_or_default();
        let made = material(doc, name, &c, &mut pictures, load);
        doc.materials.push(made);
    }
    (0..r.materials.len()).collect()
}

fn material(
    doc: &mut Document,
    name: &str,
    c: &Coat,
    seen: &mut HashMap<String, Option<usize>>,
    load: Loader,
) -> GMaterial {
    let mut picture = |doc: &mut Document, key: &str| -> Option<usize> {
        let file = &c.maps.get(key)?.file;
        if let Some(i) = seen.get(file) {
            return *i;
        }
        let i = texture(doc, file, load);
        seen.insert(file.clone(), i);
        i
    };
    let mut textures: Vec<(String, usize)> = Vec::new();
    let add = |doc: &mut Document, what: &str, made: Result<Vec<u8>, String>| match made {
        Ok(png) => {
            doc.images.push(GImage {
                name: Some(format!("{name}_{what}")),
                png: Some(png),
            });
            Some(doc.images.len() - 1)
        }
        Err(e) => {
            doc.warnings.push(format!("material '{name}': {e}"));
            None
        }
    };
    let mut color = c.color.unwrap_or([0.8; 3]).map(|v| v.min(1.0));
    let mut solid = c.solid.unwrap_or(1.0).clamp(0.0, 1.0);
    let mut base = picture(doc, "kd");
    let holes = c.maps.contains_key("d");
    if solid <= 0.0 && !holes {
        doc.warnings.push(format!(
            "material '{name}' is quite see-through in the file (d 0), so nothing would show; read as solid"
        ));
        solid = 1.0;
    }
    if base.is_some() {
        // The picture stands in place of the colour.
        color = [1.0; 3];
    }
    let mut cut = false;
    if let Some(d) = picture(doc, "d") {
        let mask = doc.images[d].png.clone().unwrap_or_default();
        let under = base.and_then(|b| doc.images[b].png.clone());
        let made = image::with_holes(under.as_deref(), &mask);
        if let Some(i) = add(doc, "cut", made) {
            (base, cut, solid) = (Some(i), true, 1.0);
        }
    }
    textures.extend(base.map(|i| ("base_color".to_owned(), i)));

    let dull = matches!(c.illum, Some(0 | 1)) || c.shine == Some([0.0; 3]);
    let from_shine = c
        .exponent
        .map(|n| 1.0 - (n.clamp(0.0, 1000.0) / 1000.0).sqrt());
    let mut rough = c
        .rough
        .or(from_shine.filter(|_| !dull))
        .unwrap_or(if dull { 0.95 } else { 0.5 })
        .clamp(0.0, 1.0);
    let mut metal = c.metal.unwrap_or(0.0).clamp(0.0, 1.0);
    let (rough_map, metal_map) = (picture(doc, "pr"), picture(doc, "pm"));
    if rough_map.or(metal_map).is_some() {
        let png = |i: Option<usize>| i.and_then(|i| doc.images[i].png.clone());
        let (a, b) = (png(rough_map), png(metal_map));
        fn channel(png: &Option<Vec<u8>>) -> Option<image::Channel<'_>> {
            png.as_ref().map(|png| image::Channel {
                png,
                channel: 0,
                inverted: false,
            })
        }
        let made = image::pack(channel(&a), channel(&b));
        if let Some(i) = add(doc, "surface", made) {
            textures.push(("metallic_roughness".to_owned(), i));
            rough = if a.is_some() { 1.0 } else { rough };
            metal = if b.is_some() { 1.0 } else { metal };
        }
    }
    let normal = match picture(doc, "norm") {
        Some(i) => Some(i),
        // Many programs write the one under the name of the other.
        None => picture(doc, "bump").and_then(|i| {
            let png = doc.images[i].png.clone()?;
            if image::holds_normals(&png) {
                return Some(i);
            }
            let by = c.maps["bump"].bump.unwrap_or(1.0);
            add(doc, "normal", image::normals_of_heights(&png, by))
        }),
    };
    textures.extend(normal.map(|i| ("normal".to_owned(), i)));
    let mut emissive = c.glow;
    if let Some(i) = picture(doc, "ke") {
        textures.push(("emissive".to_owned(), i));
        if emissive == [0.0; 3] {
            emissive = [1.0; 3];
        }
    }
    if c.maps.contains_key("ns") && rough_map.is_none() {
        doc.warnings.push(format!(
            "material '{name}': its picture of the shine (map_Ns) is left out, programs mean different things by it"
        ));
    }
    let place = ["kd", "norm", "bump"]
        .iter()
        .find_map(|k| c.maps.get(*k))
        .map(|m| UvPlace::from_bottom(m.shift, 0.0, m.times.unwrap_or([1.0; 2])))
        .unwrap_or_default();
    // Glass, or just not quite there.
    let glass = matches!(c.illum, Some(4 | 6 | 7 | 9)) && solid < 1.0;
    GMaterial {
        name: Some(name.to_owned()),
        base_color: [
            color[0],
            color[1],
            color[2],
            if glass { 1.0 } else { solid },
        ],
        metallic: metal,
        roughness: rough,
        emissive,
        alpha_cutoff: cut.then_some(0.5),
        alpha_blend: false,
        attenuation: None,
        transmission: if glass { 1.0 - solid } else { 0.0 },
        ior: c.ior.filter(|i| (1.0..=4.0).contains(i)).unwrap_or(1.5),
        finish: Finish {
            coat: c.coat.clamp(0.0, 1.0),
            coat_roughness: c.coat_rough.unwrap_or(0.03).clamp(0.0, 1.0),
            ..Finish::default()
        },
        double_sided: true,
        textures,
        place,
    }
}

/// A picture beside the file: where it says, by its name alone, or where most programs put them.
fn texture(doc: &mut Document, file: &str, load: Loader) -> Option<usize> {
    let short = file.rsplit('/').next().unwrap_or(file);
    let folder = |f: &str| format!("{f}/{short}");
    let tries = [
        file.to_owned(),
        short.to_owned(),
        folder("textures"),
        folder("Textures"),
        folder("maps"),
    ];
    let mut first = Err(String::new());
    for (i, path) in tries.iter().enumerate() {
        let got = load(path);
        if got.is_ok() || i == 0 {
            first = got;
        }
        if first.is_ok() {
            break;
        }
    }
    let png = match first.and_then(|b| image::to_png(b, short)) {
        Ok(png) => png,
        Err(e) => {
            let s = format!("texture '{short}': {e}; left out");
            doc.warnings.push(s);
            return None;
        }
    };
    let stem = short.rsplit_once('.').map_or(short, |s| s.0).to_owned();
    doc.images.push(GImage {
        name: Some(stem).filter(|s| !s.is_empty()),
        png: Some(png),
    });
    Some(doc.images.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE: &str = "# cube\no cube\nv -1 -1 -1\nv 1 -1 -1\nv -1 1 -1\nv 1 1 -1\nv -1 -1 1\nv 1 -1 1\nv -1 1 1\nv 1 1 1\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\ng sides\nf 2 4 8 6\nf 1 5 7 3\nf 3/1 7/2 8/3 4/4\nf 1 2 6 5\nf 5 6 8 7\nf -8 -6 -5 -7\nusemtl steel\n";

    #[test]
    fn huge_texture_coordinates_are_refused() {
        let e = parse(b"v 0 0 0\nvt 1e308 0\n", &DMat4::IDENTITY);
        assert!(e.is_err_and(|e| e.contains("line 2")));
    }

    #[test]
    fn cube_is_closed_with_tags_uvs_and_warnings() {
        let r = parse(CUBE.as_bytes(), &DMat4::from_scale(DVec3::splat(0.5))).unwrap();
        let t = r.mesh.topology();
        assert!(t.closed_manifold);
        assert_eq!((t.vertices, t.faces), (8, 6));
        assert!((r.mesh.volume() - 1.0).abs() < 1e-12);
        assert_eq!(r.mesh.tags(), vec!["sides"]);
        assert_eq!(r.mesh.faces[2].uvs[0], [0.0, 1.0]);
        assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    }

    #[test]
    fn errors_name_the_line() {
        let e = parse(b"v 0 0 0\nf 1 2 3\n", &DMat4::IDENTITY).unwrap_err();
        assert!(e.contains("line 2"), "{e}");
        assert!(parse(b"v 0 0 x\n", &DMat4::IDENTITY)
            .unwrap_err()
            .contains("line 1"));
    }

    const ROOM: &str = "mtllib my room.mtl\no Lamp shade\nv 0 0 0 1 0 0\nv 1 0 0 1 0 0\nv 0 1 0 1 0 0\nv 0 0 1 1 0 0\nvt 0 0\nvt 1 0\nvt 1 1\ns off\nusemtl glass\nf 1/1 3/2 2/3\nf 1 2 4\nusemtl old paint\nf 1 4 3\nf 2 3 4\no floor\nv 0 0 9\nv 1 0 9\nv 0 1 9\nusemtl gone\nf -3 -2 -1\n";
    const COATS: &str = "newmtl glass\nKd 1 1 1\nNi 1.33\nd 0.1\nillum 4\nNs 1000\nnewmtl old paint\nKd 0.5 0.25 0.1\nPr 0.7\nPm 1\nTr 0.25\nmap_Kd -s 2 3 -o 0.5 0 -clamp on wall\\my paint #2.png\nbump -bm 0.5 heights.png\n";

    fn grey(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let img = ::image::RgbImage::from_fn(w, h, |x, y| ::image::Rgb([f(x, y); 3]));
        image::encode(&::image::DynamicImage::ImageRgb8(img)).unwrap()
    }

    fn files(name: &str) -> Result<Vec<u8>, String> {
        match name {
            "my room.mtl" => Ok(COATS.into()),
            "textures/my paint #2.png" => Ok(grey(2, 2, |x, _| 200 * x as u8)),
            "heights.png" => Ok(grey(256, 4, |x, _| (x % 16 * 16) as u8)),
            _ => Err("not there".into()),
        }
    }

    #[test]
    fn objects_have_their_materials() {
        let d = scene(ROOM.as_bytes(), &DMat4::IDENTITY, "a/room.obj", &files).unwrap();
        let names: Vec<_> = d.nodes.iter().map(|n| n.name.as_deref().unwrap()).collect();
        assert_eq!(names, ["Lamp shade", "floor"]);
        let lamp = &d.meshes[0].primitives;
        assert_eq!(lamp.len(), 2);
        assert_eq!(
            lamp[0].mesh.smooth_deg,
            Some(0.0),
            "s off: every facet shows"
        );
        assert_eq!(lamp[0].mesh.colors[0], [1.0, 0.0, 0.0]);
        assert!(d.meshes[1].primitives[0].mesh.colors.is_empty());
        let [glass, paint, gone] = &d.materials[..] else {
            panic!("{:?}", d.materials);
        };
        assert!((glass.transmission - 0.9).abs() < 1e-9 && glass.base_color[3] == 1.0);
        assert_eq!((glass.roughness, glass.ior), (0.0, 1.33));
        assert_eq!(
            (paint.base_color, paint.metallic),
            ([1.0, 1.0, 1.0, 0.75], 1.0)
        );
        let slots: Vec<_> = paint.textures.iter().map(|t| &*t.0).collect();
        assert_eq!(slots, ["base_color", "normal"]);
        assert!(!paint.place.is_plain());
        assert_eq!(gone.base_color, [0.8, 0.8, 0.8, 1.0]);
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        // Brighter to the right is higher there, so it looks to the left.
        let slope = d.images[paint.textures[1].1].png.clone().unwrap();
        let slope = image::read(&slope, "").unwrap().to_rgb8();
        assert!(
            slope.get_pixel(3, 3).0[0] < 125,
            "{:?}",
            slope.get_pixel(3, 3)
        );
    }

    #[test]
    fn options_before_a_picture_are_read() {
        let m = map("-s 2 -mm 0 1 -bm 0.3 -o 1 2 3 a b.png");
        assert_eq!(
            (&*m.file, m.times, m.shift, m.bump),
            ("a b.png", Some([2.0, 1.0]), [1.0, 2.0], Some(0.3))
        );
        assert_eq!(map("-3d.png").file, "-3d.png");
        assert_eq!(map("-s").file, "");
    }

    #[test]
    fn damaged_files_end_in_a_result() {
        let mut seed = 7u64;
        let mut roll = move |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        for _ in 0..4000 {
            let mut bent = [ROOM.as_bytes().to_vec(), COATS.as_bytes().to_vec()];
            for text in &mut bent {
                for _ in 0..roll(6) {
                    let at = roll(text.len());
                    match roll(3) {
                        0 => text[at] = b" -/#\n0919.\\e"[roll(12)],
                        1 => drop(text.remove(at)),
                        _ => {
                            let end = (at + roll(40)).min(text.len());
                            let piece = text[at..end].to_vec();
                            text.extend(piece);
                        }
                    }
                }
            }
            let [room, coats] = bent;
            let load = |n: &str| {
                if n.ends_with("mtl") {
                    Ok(coats.clone())
                } else {
                    files(n)
                }
            };
            if let Ok(d) = scene(&room, &DMat4::IDENTITY, "room.obj", &load) {
                assert!(d
                    .materials
                    .iter()
                    .all(|m| m.roughness.is_finite() && m.ior.is_finite()));
            }
        }
    }
}
