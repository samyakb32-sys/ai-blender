//! Meshes as they are in the file, with what else each point and face carries.

use super::file::{At, Place};
use super::nodes::{
    self,
    geo::{Attr, Attrs, Cloud, Geo, Lines},
};
use super::skin::Thick;
use engine3d_geometry::{Face, Mesh, AUTO_SMOOTH_DEG};
use glam::{DVec2, DVec3, DVec4};
use std::collections::{BTreeMap, BTreeSet};

pub type Edge = (u32, u32);

pub fn edge(a: u32, b: u32) -> Edge {
    (a.min(b), a.max(b))
}

/// Where the numbers of a layer belong.
#[derive(Clone, Copy, PartialEq)]
pub enum On {
    Point,
    Edge,
    Face,
    Corner,
    Curve,
}

/// A mesh on its way through the modifiers. The tag of a face is its material's number, and
/// `s` behind it if it is shaded smooth.
#[derive(Clone, Default)]
pub struct Body {
    pub mesh: Mesh,
    /// Per point: vertex groups and how much it belongs to them. Empty: none has any.
    pub weights: Vec<Vec<(u32, f64)>>,
    pub groups: Vec<String>,
    /// How far each point goes with each shape.
    pub shapes: Vec<Vec<[f64; 3]>>,
    pub shape_names: Vec<(String, f64)>,
    /// When each is there, the mesh itself first, if they follow one another.
    pub shape_times: Vec<f64>,
    /// Where the points are at some frames, if modifiers move them.
    pub moves: Vec<(f64, Vec<[f64; 3]>)>,
    pub creases: BTreeSet<Edge>,
    pub sharp: BTreeSet<Edge>,
    pub bevels: BTreeMap<Edge, f64>,
    /// Edges of no face: an outline that is still to be turned into something.
    pub wires: Vec<Edge>,
    /// How thick each point is for a skin round the lines. Empty: none has been given one.
    pub thick: Vec<Thick>,
    /// Set by a modifier: everything shaded smooth up to so many degrees.
    pub smooth_by: Option<f64>,
    /// The colours are where the points were, 0 to 1 within the box around them all.
    pub within: bool,
    /// That box: its lowest corner and its size.
    pub around: [[f64; 3]; 2],
    /// What the numbers of its materials stand for.
    pub slots: Vec<Option<Place>>,
    /// Lines, loose points and copies that go with the mesh, from or for geometry nodes.
    pub more: Geo,
    /// Of a curve: whether its lines are still to be given the thickness that the curve has.
    pub curve: Option<bool>,
    /// Lines that are seen as hair.
    pub hair: Lines,
}

pub fn tag(material: i64, smooth: bool) -> String {
    format!("{}{}", material.max(0), if smooth { "s" } else { "" })
}

pub fn read_tag(t: Option<&str>) -> (usize, bool) {
    let t = t.unwrap_or("0");
    (
        t.trim_end_matches('s').parse().unwrap_or(0),
        t.ends_with('s'),
    )
}

/// The numbers of a layer and how many each element has. Newer files keep them in one list for
/// the mesh, older ones in one for its points, one for its edges and so on.
pub fn layer(m: &At, on: On, name: Option<&str>, kinds: &[&str]) -> Option<(Vec<f64>, usize)> {
    let (place, list, count) = match on {
        On::Point if m.has("curve_size") => (0, "point_data", m.n("point_size")),
        On::Point if m.has("totpoint") => (0, "pdata", m.n("totpoint")),
        On::Curve => (4, "curve_data", m.n("curve_size")),
        On::Point => (0, "vdata", m.n("totvert")),
        On::Edge => (1, "edata", m.n("totedge")),
        On::Face => (2, "pdata", m.n("totpoly")),
        On::Corner => (3, "ldata", m.n("totloop")),
    };
    let count = usize::try_from(count).ok()?;
    let is = |n: &str| name.is_none_or(|want| want == n);
    if let Some(store) = m.sub("attribute_storage") {
        let n = store.n("dna_attributes_num").max(0) as usize;
        for a in store.many("dna_attributes", "Attribute", n) {
            let (kind, wide) = match a.n("data_type") {
                0 => ("bool", 1),
                1 => ("int8_t", 1),
                2 => ("short", 2),
                3 => ("int", 1),
                4 => ("int", 2),
                5 => ("float", 1),
                6 => ("float", 2),
                7 => ("float", 3),
                9 => ("uchar", 4),
                10 => ("float", 4),
                _ => continue,
            };
            let called = format!("{kind}{wide}");
            if a.n("domain") != place || !is(&a.text("name")) || !kinds.contains(&&*called) {
                continue;
            }
            let one = a.n("storage_type") == 1;
            let data = match one {
                true => a.go_typed("data", "AttributeSingle"),
                false => a.go_typed("data", "AttributeArray"),
            }?;
            let mut v = data.numbers("data", kind);
            if one {
                v = v[..wide.min(v.len())].repeat(count);
            }
            return (v.len() >= count * wide).then_some((v, wide));
        }
    }
    let data = m.sub(list)?;
    let all = data.many(
        "layers",
        "CustomDataLayer",
        data.n("totlayer").max(0) as usize,
    );
    for l in &all {
        let (kind, wide) = match l.n("type") {
            10 => ("float", 1),
            11 => ("int", 1),
            45 => ("int8_t", 1),
            17 => ("uchar", 4),
            47 => ("float", 4),
            48 => ("float", 3),
            49 => ("float", 2),
            50 => ("bool", 1),
            _ => continue,
        };
        if is(&l.s("name")) && kinds.contains(&&*format!("{kind}{wide}")) {
            // Of several the one that pictures are made with.
            let l = match name {
                None => all
                    .iter()
                    .filter(|o| o.n("type") == l.n("type"))
                    .nth(l.n("active_rnd") as usize)?,
                _ => l,
            };
            let v = l.numbers("data", kind);
            return (v.len() >= count * wide).then_some((v, wide));
        }
    }
    None
}

/// Hair and points of their own kind: lines or loose points with values.
pub fn loose(data: &At) -> Option<(Lines, Cloud)> {
    let of = data.sub("geometry").unwrap_or(*data);
    let lines = of.has("curve_size");
    let (p, _) = layer(&of, On::Point, Some("position"), &["float3"])?;
    let p: Vec<DVec3> = p.chunks_exact(3).map(DVec3::from_slice).collect();
    let all = p.len();
    let mut attrs = Attrs::new();
    let mut put = |name: &str, on: On, to: nodes::geo::On, kinds: &[&str]| {
        let Some((v, wide)) = layer(&of, on, Some(name), kinds) else {
            return;
        };
        let v = v.chunks_exact(wide).map(|v| match *v {
            [x, y, z, ..] => DVec4::new(x, y, z, 0.0),
            [x, y] => DVec4::new(x, y, 0.0, 0.0),
            _ => DVec4::splat(v[0]),
        });
        let (v, yes) = (v.collect(), false);
        attrs.insert(name.into(), Attr { on: to, v, yes });
    };
    put("radius", On::Point, nodes::geo::On::Point, &["float1"]);
    if !lines {
        return Some((Lines::default(), Cloud { p, attrs }));
    }
    put(
        "surface_uv_coordinate",
        On::Curve,
        nodes::geo::On::Curve,
        &["float2"],
    );
    put(
        "material_index",
        On::Curve,
        nodes::geo::On::Curve,
        &["int1"],
    );
    let closed = layer(&of, On::Curve, Some("cyclic"), &["bool1"]);
    let count = usize::try_from(of.n("curve_size")).ok()?;
    let ends = of.numbers("curve_offsets", "int");
    let n = (0..count).map(|i| {
        let (a, b) = (*ends.get(i)?, *ends.get(i + 1)?);
        (a >= 0.0 && b >= a && b <= all as f64).then_some((b - a) as usize)
    });
    let n: Vec<usize> = n.collect::<Option<_>>()?;
    if n.iter().sum::<usize>() != all {
        return None;
    }
    let closed = (0..count).map(|i| closed.as_ref().is_some_and(|c| c.0[i] != 0.0));
    let closed = closed.collect();
    Some((
        Lines {
            p,
            n,
            closed,
            attrs,
        },
        Cloud::default(),
    ))
}

/// Structures of files before 4.0: of the list, or of the pointer older ones have besides.
fn old<'a>(m: &At<'a>, list: &str, kind: i64, own: &str, called: &str, n: usize) -> Vec<At<'a>> {
    let from_list = m.sub(list).and_then(|d| {
        let all = d.many("layers", "CustomDataLayer", d.n("totlayer").max(0) as usize);
        let l = all.iter().find(|l| l.n("type") == kind)?;
        let l = all
            .iter()
            .filter(|o| o.n("type") == kind)
            .nth(l.n("active_rnd") as usize)?;
        Some(l.many("data", called, n))
    });
    from_list
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| m.many(own, called, n))
}

fn count(m: &At, name: &str) -> usize {
    m.n(name).max(0) as usize
}

pub fn read(m: &At, colors: bool) -> Result<Body, String> {
    let (nv, nf, nc) = (
        count(m, "totvert"),
        count(m, "totpoly"),
        count(m, "totloop"),
    );
    let mut body = Body::default();
    let mesh = &mut body.mesh;
    mesh.positions = match layer(m, On::Point, Some("position"), &["float3"]) {
        Some((v, _)) => v[..nv * 3]
            .chunks_exact(3)
            .map(|p| [p[0], p[1], p[2]])
            .collect(),
        None => {
            let old = old(m, "vdata", 0, "mvert", "MVert", nv);
            old.iter().map(|v| v.v("co")).collect()
        }
    };
    if mesh.positions.len() != nv {
        return Err("its points are not in the file".into());
    }
    // Where the corners of each face begin.
    let starts = m.numbers("poly_offset_indices", "int");
    let polys = old(m, "pdata", 25, "mpoly", "MPoly", nf);
    let faces: Vec<(usize, usize)> = if starts.len() > nf {
        let two = |w: &[f64]| (w[0].max(0.0) as usize, w[1].max(0.0) as usize);
        starts[..=nf].windows(2).map(two).collect()
    } else {
        let of = |p: &At| {
            let from = count(p, "loopstart");
            (from, from + count(p, "totloop"))
        };
        polys.iter().map(of).collect()
    };
    if faces.len() != nf {
        return Err(
            "it was saved by a version of Blender before 2.63, or its faces are not in the file"
                .into(),
        );
    }
    let corners: Vec<u32> = match layer(m, On::Corner, Some(".corner_vert"), &["int1"]) {
        Some((v, _)) => v[..nc].iter().map(|v| *v as u32).collect(),
        None => {
            let old = old(m, "ldata", 26, "mloop", "MLoop", nc);
            old.iter().map(|l| l.n("v") as u32).collect()
        }
    };
    let which = m.text("default_uv_map_attribute");
    let uvs: Vec<[f32; 2]> = Some(&*which)
        .filter(|w| !w.is_empty())
        .and_then(|w| layer(m, On::Corner, Some(w), &["float2"]))
        .or_else(|| layer(m, On::Corner, None, &["float2"]))
        .map(|(v, _)| {
            v.chunks_exact(2)
                .map(|p| [p[0] as f32, p[1] as f32])
                .collect()
        })
        .unwrap_or_else(|| {
            let old = old(m, "ldata", 16, "mloopuv", "MLoopUV", nc);
            old.iter().map(|l| l.v("uv").map(|v| v as f32)).collect()
        });
    let one = |on, name, kinds: &[&str]| layer(m, on, Some(name), kinds).map(|l| l.0);
    let slots = one(On::Face, "material_index", &["int1"]);
    let flat = one(On::Face, "sharp_face", &["bool1"]);
    // Without a list of the flat faces they are all smooth, from when there was such a list.
    let smooth = |i: usize| match (&flat, polys.get(i)) {
        (Some(f), _) => f[i] == 0.0,
        (_, Some(p)) => p.n("flag") & 1 != 0,
        _ => true,
    };
    let slot = |i: usize| match (&slots, polys.get(i)) {
        (Some(s), _) => s[i] as i64,
        (_, Some(p)) => p.n("mat_nr"),
        _ => 0,
    };
    for (i, (from, to)) in faces.into_iter().enumerate() {
        let Some(c) = corners.get(from..to).filter(|c| c.len() > 2) else {
            continue;
        };
        if c.iter().any(|v| *v as usize >= nv) {
            return Err("a face has a corner that is not there".into());
        }
        let uv = uvs.get(from..to).filter(|_| uvs.len() == corners.len());
        mesh.faces.push(Face {
            indices: c.to_vec(),
            uvs: uv.map_or_else(
                || vec![[0.0; 2]; c.len()],
                |u| u.iter().map(|u| [u[0], 1.0 - u[1]]).collect(),
            ),
            tag: Some(tag(slot(i), smooth(i))),
        });
    }
    if colors {
        mesh.colors = read_colors(m, &corners, nv).unwrap_or_default();
    }
    read_edges(m, &mut body);
    read_weights(m, &mut body);
    read_thick(m, &mut body);
    read_shapes(m, &mut body);
    Ok(body)
}

fn read_colors(m: &At, corners: &[u32], nv: usize) -> Option<Vec<[f32; 3]>> {
    let which = m.text("default_color_attribute");
    let name = Some(&*which).filter(|w| !w.is_empty());
    let kinds = ["uchar4", "float4"];
    let light = |v: &[f64], bytes: bool| -> [f32; 3] {
        // Bytes are stored for the screen.
        [0, 1, 2].map(|k| match bytes {
            true => crate::from_srgb(v[k] as u8),
            false => v[k] as f32,
        })
    };
    for on in [On::Point, On::Corner] {
        for kind in kinds {
            let Some((v, _)) = layer(m, on, name, &[kind]) else {
                continue;
            };
            let all = v.chunks_exact(4).map(|c| light(c, kind == "uchar4"));
            if on == On::Point {
                return Some(all.take(nv).collect());
            }
            let mut sum = vec![([0.0f32; 3], 0.0f32); nv];
            for (c, v) in all.zip(corners) {
                let s = sum.get_mut(*v as usize)?;
                (0..3).for_each(|k| s.0[k] += c[k]);
                s.1 += 1.0;
            }
            return Some(
                sum.iter()
                    .map(|s| s.0.map(|c| if s.1 > 0.0 { c / s.1 } else { 1.0 }))
                    .collect(),
            );
        }
    }
    None
}

fn read_edges(m: &At, body: &mut Body) {
    let one = |name, kinds: &[&str]| layer(m, On::Edge, Some(name), kinds).map(|l| l.0);
    let ne = count(m, "totedge");
    let old = old(m, "edata", 3, "medge", "MEdge", ne);
    let ends: Vec<Edge> = match layer(m, On::Edge, Some(".edge_verts"), &["int2"]) {
        Some((v, _)) => v
            .chunks_exact(2)
            .map(|e| edge(e[0] as u32, e[1] as u32))
            .collect(),
        // 4.0 and 4.1 have pairs of whole numbers in a kind of layer of their own.
        None if old.is_empty() => pairs(m, ne),
        None => old
            .iter()
            .map(|e| edge(e.n("v1") as u32, e.n("v2") as u32))
            .collect(),
    };
    let used: BTreeSet<Edge> = (body.mesh.faces.iter())
        .flat_map(|f| {
            let n = f.indices.len();
            (0..n).map(move |i| edge(f.indices[i], f.indices[(i + 1) % n]))
        })
        .collect();
    let there = body.mesh.positions.len() as u32;
    let bare = |e: &&Edge| e.0 != e.1 && e.1 < there && !used.contains(e);
    body.wires = ends.iter().filter(bare).copied().collect();
    let crease = one("crease_edge", &["float1"]);
    let bevel = one("bevel_weight_edge", &["float1"]);
    let sharp = one("sharp_edge", &["bool1"]);
    for (i, e) in ends.iter().enumerate() {
        let old = old.get(i);
        let has = |list: &Option<Vec<f64>>, name: &str| match list {
            Some(l) => l.get(i).copied().unwrap_or(0.0),
            None => old.map_or(0.0, |o| o.f(name) / 255.0),
        };
        if has(&crease, "crease") > 0.5 {
            body.creases.insert(*e);
        }
        let b = has(&bevel, "bweight");
        if b > 0.0 {
            body.bevels.insert(*e, b);
        }
        // Bit 9 of the flags in older files.
        let was = old.is_some_and(|o| o.n("flag") & (1 << 9) != 0);
        if sharp
            .as_ref()
            .map_or(was, |s| s.get(i).is_some_and(|s| *s != 0.0))
        {
            body.sharp.insert(*e);
        }
    }
}

fn pairs(m: &At, n: usize) -> Vec<Edge> {
    let Some(d) = m.sub("edata") else {
        return Vec::new();
    };
    let all = d.many("layers", "CustomDataLayer", d.n("totlayer").max(0) as usize);
    let l = all.iter().find(|l| l.s("name") == ".edge_verts");
    let v = l.map(|l| l.numbers("data", "int")).unwrap_or_default();
    let two = |e: &[f64]| edge(e[0] as u32, e[1] as u32);
    v.chunks_exact(2).take(n).map(two).collect()
}

fn read_thick(m: &At, body: &mut Body) {
    let nv = body.mesh.positions.len();
    let all = old(m, "vdata", 36, "", "MVertSkin", nv);
    let of = |t: &At| Thick {
        size: DVec2::from_slice(&t.v::<3>("radius")[..2]),
        root: t.n("flag") & 1 != 0,
    };
    if all.len() == nv {
        body.thick = all.iter().map(of).collect();
    }
}

fn read_weights(m: &At, body: &mut Body) {
    let nv = body.mesh.positions.len();
    let all = old(m, "vdata", 2, "dvert", "MDeformVert", nv);
    if all.len() != nv {
        return;
    }
    let of = |v: &At| {
        let w = v.many("dw", "MDeformWeight", count(v, "totweight"));
        let pairs = w
            .iter()
            .map(|w| (w.n("def_nr").max(0) as u32, w.f("weight")));
        pairs.filter(|w| w.1 > 0.0).collect::<Vec<_>>()
    };
    let weights: Vec<_> = all.iter().map(of).collect();
    if weights.iter().any(|w| !w.is_empty()) {
        body.weights = weights;
    }
}

fn read_shapes(m: &At, body: &mut Body) {
    let Some(key) = m.go("key") else { return };
    let blocks = key.list("block");
    let nv = body.mesh.positions.len();
    let points = |b: &At| -> Option<Vec<DVec3>> {
        let v = b.numbers("data", "float");
        let v: Vec<DVec3> = v.chunks_exact(3).map(DVec3::from_slice).collect();
        (v.len() == nv).then_some(v)
    };
    let sets: Vec<Option<Vec<DVec3>>> = blocks.iter().map(points).collect();
    let Some(Some(rest)) = sets.first() else {
        return;
    };
    body.mesh.positions = rest.iter().map(|p| p.to_array()).collect();
    // Not some of each, but one after another.
    let times: Vec<f64> = blocks.iter().map(|b| b.f("pos")).collect();
    let row = key.n("type") == 0
        && blocks.len() > 1
        && sets.iter().all(Option::is_some)
        && times.windows(2).all(|t| t[0] < t[1]);
    if row {
        body.shape_times = times;
    }
    for (b, to) in blocks.iter().zip(&sets).skip(1) {
        let Some(to) = to else { continue };
        let from = (sets.get(count(b, "relative")).filter(|_| !row)).and_then(|s| s.as_ref());
        let from = from.unwrap_or(rest);
        let way = to.iter().zip(from).map(|(a, b)| (*a - *b).to_array());
        body.shapes.push(way.collect());
        let off = b.n("flag") & 1 != 0;
        let on = if off || row { 0.0 } else { b.f("curval") };
        body.shape_names.push((b.name(), on));
    }
}

impl Body {
    /// The mesh with its tags turned into the angle up to which it is shaded smooth.
    /// Notes where the points are, for materials that go by it, as colours: those stay with the
    /// points whatever modifiers do.
    pub fn remember(&mut self) {
        let all = || self.mesh.positions.iter().map(|p| DVec3::from_array(*p));
        let low = all().fold(DVec3::INFINITY, DVec3::min);
        let size = all().fold(DVec3::NEG_INFINITY, DVec3::max) - low;
        if !size.is_finite() {
            return;
        }
        self.around = [low.to_array(), size.to_array()];
        if self.mesh.colors.is_empty() {
            self.within = true;
            let size = size.max(DVec3::splat(1e-9));
            self.mesh.colors = all()
                .map(|p| ((p - low) / size).as_vec3().to_array())
                .collect();
        }
    }

    pub fn shaded(&mut self) {
        let of = |f: &Face| read_tag(f.tag.as_deref()).1;
        if let Some(d) = self.smooth_by {
            self.mesh.smooth_deg = Some(d as f32);
            return;
        }
        let first = self.mesh.faces.first().map(of).unwrap_or(false);
        if self.sharp.is_empty() && self.mesh.faces.iter().all(|f| of(f) == first) {
            self.mesh.smooth_deg = Some(if first { 180.0 } else { 0.0 });
            return;
        }
        let (mut smooth, mut sharp) = ([0.0f64; 181], [0.0f64; 181]);
        let mut seen: BTreeMap<Edge, usize> = BTreeMap::new();
        let m = &self.mesh;
        for (i, f) in m.faces.iter().enumerate() {
            for (k, &a) in f.indices.iter().enumerate() {
                let b = f.indices[(k + 1) % f.indices.len()];
                let Some(j) = seen.insert(edge(a, b), i) else {
                    continue;
                };
                let deg = m
                    .face_normal(i)
                    .angle_between(m.face_normal(j))
                    .to_degrees();
                if !deg.is_finite() || deg < 3.0 {
                    continue;
                }
                let at = |i: u32| DVec3::from_array(m.positions[i as usize]);
                let long = at(a).distance(at(b));
                if of(f) && of(&m.faces[j]) && !self.sharp.contains(&edge(a, b)) {
                    smooth[deg as usize] += long;
                } else {
                    sharp[deg as usize] += long;
                }
            }
        }
        let deg = crate::shade::best(&smooth, &sharp);
        // One angle for all may not do where flat things and round things are one mesh.
        let up_to = deg.map_or(AUTO_SMOOTH_DEG, f64::from).ceil() as usize;
        let wrong = smooth[up_to.min(181)..].iter().sum::<f64>()
            + sharp[..up_to.min(181)].iter().sum::<f64>();
        let all = smooth.iter().chain(&sharp).sum::<f64>();
        let bends = self.shapes.len() + self.weights.len() + self.moves.len() > 0;
        if wrong <= all * 0.01 || bends || !self.sharp.is_empty() {
            self.mesh.smooth_deg = deg;
            return;
        }
        self.apart(|f| !read_tag(f.tag.as_deref()).1);
        self.mesh.smooth_deg = Some(180.0);
    }

    /// Gives each of some faces points of its own, so that nothing is shaded across its edges.
    fn apart(&mut self, which: impl Fn(&Face) -> bool) {
        let m = &mut self.mesh;
        let colored = m.colors.len() == m.positions.len();
        let (mut from, mut faces) = (Vec::new(), std::mem::take(&mut m.faces));
        let mut round = vec![false; m.positions.len()];
        for f in faces.iter().filter(|f| !which(f)) {
            f.indices.iter().for_each(|i| round[*i as usize] = true);
        }
        let mut taken = round;
        for f in faces.iter_mut().filter(|f| which(f)) {
            for i in &mut f.indices {
                // The first to come keeps the point that is there.
                if !std::mem::replace(&mut taken[*i as usize], true) {
                    continue;
                }
                from.push(*i);
                *i = (m.positions.len() + from.len() - 1) as u32;
            }
        }
        m.faces = faces;
        let new: Vec<_> = from.iter().map(|i| m.positions[*i as usize]).collect();
        m.positions.extend(new);
        if colored {
            let new: Vec<_> = from.iter().map(|i| m.colors[*i as usize]).collect();
            m.colors.extend(new);
        }
    }
}
