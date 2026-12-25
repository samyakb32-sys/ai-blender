//! 3MF, the format of 3D printing programs: a ZIP with XML inside, in real units, Z up.

use crate::{check_solid, Imported, Welder};
use engine3d_geometry::Mesh;
use glam::{DMat4, DVec3, DVec4};
use resvg::usvg::roxmltree::{Document, Node};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

/// Bytes that one part of the package may unpack to.
const MOST: u64 = 1 << 29;
/// Parts put together of parts, that deep.
const DEEP: usize = 16;
const MOST_CORNERS: usize = 60_000_000;

/// One file of a ZIP.
struct Entry {
    start: usize,
    packed: usize,
    method: u16,
}

struct Package<'a> {
    bytes: &'a [u8],
    files: HashMap<String, Entry>,
}

fn number(b: &[u8], at: usize, n: usize) -> Option<usize> {
    let own = b.get(at..at.checked_add(n)?)?;
    let sum = |sum: u64, v: &u8| sum << 8 | u64::from(*v);
    usize::try_from(own.iter().rev().fold(0, sum)).ok()
}

impl<'a> Package<'a> {
    fn open(b: &'a [u8]) -> Option<Package<'a>> {
        // The list of files is found from the end.
        let from = b.len().saturating_sub(66_000);
        let end = (from..b.len().checked_sub(21)?)
            .rev()
            .find(|i| b[*i..].starts_with(b"PK\x05\x06"))?;
        let (count, mut at) = (number(b, end + 10, 2)?, number(b, end + 16, 4)?);
        let mut files = HashMap::new();
        for _ in 0..count {
            if !b.get(at..)?.starts_with(b"PK\x01\x02") {
                return None;
            }
            let n = |o: usize, n: usize| number(b, at + o, n);
            let name = b.get(at + 46..at + 46 + n(28, 2)?)?;
            let name = String::from_utf8_lossy(name).to_ascii_lowercase();
            let local = n(42, 4)?;
            let start = local + 30 + number(b, local + 26, 2)? + number(b, local + 28, 2)?;
            let entry = Entry {
                start,
                packed: n(20, 4)?,
                method: n(10, 2)? as u16,
            };
            files.insert(name.trim_start_matches('/').to_owned(), entry);
            at += 46 + n(28, 2)? + n(30, 2)? + n(32, 2)?;
        }
        Some(Package { bytes: b, files })
    }

    fn text(&self, name: &str) -> Result<String, String> {
        let key = name.trim_start_matches('/').to_ascii_lowercase();
        let e = self
            .files
            .get(&key)
            .ok_or_else(|| format!("'{name}' is not in the package"))?;
        let end = e.start.checked_add(e.packed);
        let own = end.and_then(|end| self.bytes.get(e.start..end));
        let own = own.ok_or("the package is cut short")?;
        let mut out = Vec::new();
        match e.method {
            0 => out.extend(own),
            8 => {
                let mut read = flate2::read::DeflateDecoder::new(own).take(MOST + 1);
                let done = read.read_to_end(&mut out);
                done.map_err(|e| format!("'{name}' does not unpack: {e}"))?;
            }
            m => return Err(format!("'{name}' is packed in an unknown way ({m})")),
        }
        if out.len() as u64 > MOST {
            return Err(format!("'{name}' is larger than 512 MB"));
        }
        String::from_utf8(out).map_err(|_| format!("'{name}' is not UTF-8 text"))
    }
}

/// Of each corner of a triangle, if it has one.
type Shades = [Option<[u8; 3]>; 3];

struct Solid {
    points: Vec<DVec3>,
    triangles: Vec<([u32; 3], Shades)>,
}

enum Object {
    Solid(Solid),
    Made(Vec<(String, String, DMat4)>),
}

fn named<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.tag_name().name() == name)
}

/// By its name alone, whichever namespace it is in.
fn attribute<'a>(n: &Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

fn coordinate(n: &Node, name: &str) -> Result<f64, String> {
    let v = attribute(n, name).and_then(|v| v.trim().parse::<f64>().ok());
    v.filter(|v| v.is_finite())
        .ok_or_else(|| format!("a point without {name}"))
}

fn placed(n: &Node) -> Result<DMat4, String> {
    let Some(t) = attribute(n, "transform") else {
        return Ok(DMat4::IDENTITY);
    };
    let v: Option<Vec<f64>> = t.split_whitespace().map(|v| v.parse().ok()).collect();
    let v = v.filter(|v| v.len() == 12 && v.iter().all(|v| v.is_finite()));
    let v = v.ok_or("a transform that is not 12 numbers")?;
    let row = |i: usize, w: f64| DVec4::new(v[i], v[i + 1], v[i + 2], w);
    Ok(DMat4::from_cols(
        row(0, 0.0),
        row(3, 0.0),
        row(6, 0.0),
        row(9, 1.0),
    ))
}

fn shade(v: &str) -> Option<[u8; 3]> {
    let hex = v.trim().strip_prefix('#')?;
    let two = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([two(0)?, two(2)?, two(4)?])
}

/// The objects of one model file of the package, by the file and their number.
fn objects(
    file: &str,
    model: Node,
    all: &mut BTreeMap<(String, String), Object>,
) -> Result<(), String> {
    let mut shades: HashMap<&str, Vec<Option<[u8; 3]>>> = HashMap::new();
    for r in named(model, "resources").flat_map(|r| r.children()) {
        let id = attribute(&r, "id").unwrap_or_default();
        match r.tag_name().name() {
            "basematerials" | "colorgroup" => {
                let of = |c: Node| {
                    shade(attribute(&c, "displaycolor").or_else(|| attribute(&c, "color"))?)
                };
                let own = r.children().filter(|c| c.is_element()).map(of).collect();
                shades.insert(id, own);
            }
            "object" => {
                let color = |group: Option<&str>, i: Option<&str>| {
                    let i: usize = i?.trim().parse().ok()?;
                    *shades.get(group?)?.get(i)?
                };
                let (group, index) = (attribute(&r, "pid"), attribute(&r, "pindex"));
                let whole = color(group, index);
                let made = if let Some(mesh) = named(r, "mesh").next() {
                    let mut points = Vec::new();
                    for v in named(mesh, "vertices").flat_map(|v| named(v, "vertex")) {
                        let [x, y, z] = ["x", "y", "z"].map(|a| coordinate(&v, a));
                        points.push(DVec3::new(x?, y?, z?));
                    }
                    let mut triangles = Vec::new();
                    for t in named(mesh, "triangles").flat_map(|t| named(t, "triangle")) {
                        let mut at = [0; 3];
                        for (k, name) in ["v1", "v2", "v3"].into_iter().enumerate() {
                            let i = attribute(&t, name).and_then(|v| v.trim().parse().ok());
                            let i = i.filter(|i: &u32| (*i as usize) < points.len());
                            at[k] = i.ok_or("a triangle with a point that is not there")?;
                        }
                        let of = attribute(&t, "pid").or(group);
                        let first = attribute(&t, "p1");
                        let c = ["p1", "p2", "p3"]
                            .map(|p| color(of, attribute(&t, p).or(first)).or(whole));
                        triangles.push((at, c));
                    }
                    Object::Solid(Solid { points, triangles })
                } else {
                    let mut parts = Vec::new();
                    for c in named(r, "components").flat_map(|c| named(c, "component")) {
                        let on = attribute(&c, "path").unwrap_or(file);
                        let id = attribute(&c, "objectid").unwrap_or_default();
                        parts.push((on.to_owned(), id.to_owned(), placed(&c)?));
                    }
                    Object::Made(parts)
                };
                all.insert((file.to_owned(), id.to_owned()), made);
            }
            _ => {}
        }
    }
    Ok(())
}

fn put<'a>(
    all: &'a BTreeMap<(String, String), Object>,
    of: &(String, String),
    m: DMat4,
    deep: usize,
    out: &mut Vec<(&'a Solid, DMat4)>,
) -> Result<(), String> {
    let o = all
        .get(of)
        .ok_or_else(|| format!("there is no object {} in the package", of.1))?;
    match o {
        Object::Solid(s) => out.push((s, m)),
        Object::Made(_) if deep == DEEP => {
            return Err("objects within objects without end".into());
        }
        Object::Made(parts) => {
            for (file, id, at) in parts {
                put(all, &(file.clone(), id.clone()), m * *at, deep + 1, out)?;
                if out.len() > 100_000 {
                    return Err("more than 100,000 parts".into());
                }
            }
        }
    }
    Ok(())
}

/// Parse 3MF bytes into one mesh. `scale` is metres per unit of the file, by default what the
/// file says; `z_up` turns it to Y up.
pub fn parse(bytes: &[u8], scale: Option<f64>, z_up: bool) -> Result<Imported, String> {
    let package = Package::open(bytes).ok_or("not a 3MF file (not a whole ZIP package)")?;
    // Where the model is, is said in the package.
    let start = package.text("_rels/.rels").ok().and_then(|t| {
        let doc = Document::parse(&t).ok()?;
        let is = |n: &Node| n.attribute("Type").is_some_and(|t| t.ends_with("/3dmodel"));
        let found = doc.descendants().find(is)?;
        found.attribute("Target").map(str::to_owned)
    });
    let start = start.unwrap_or_else(|| "3D/3dmodel.model".into());
    let mut all = BTreeMap::new();
    let mut items: Vec<((String, String), DMat4)> = Vec::new();
    let mut unit = 0.001;
    let mut open = vec![start.clone()];
    let mut seen: Vec<String> = Vec::new();
    while let Some(file) = open.pop() {
        if seen.contains(&file) {
            continue;
        }
        let text = package.text(&file)?;
        let doc = Document::parse(&text).map_err(|e| format!("'{file}': {e}"))?;
        let model = doc.root_element();
        if model.tag_name().name() != "model" {
            return Err(format!("'{file}' holds no model"));
        }
        objects(&file, model, &mut all)?;
        if file == start {
            unit = match model.attribute("unit").unwrap_or("millimeter") {
                "micron" => 1e-6,
                "millimeter" => 1e-3,
                "centimeter" => 1e-2,
                "inch" => 0.0254,
                "foot" => 0.3048,
                "meter" => 1.0,
                other => return Err(format!("an unknown unit '{other}'")),
            };
            for i in named(model, "build").flat_map(|b| named(b, "item")) {
                let id = attribute(&i, "objectid").unwrap_or_default().to_owned();
                let on = attribute(&i, "path").unwrap_or(&file).to_owned();
                items.push(((on, id), placed(&i)?));
            }
        }
        for o in all.values() {
            if let Object::Made(parts) = o {
                open.extend(parts.iter().map(|p| p.0.clone()));
            }
        }
        open.extend(items.iter().map(|i| i.0 .0.clone()));
        seen.push(file);
        open.retain(|f| !seen.contains(f));
        open.sort();
        open.dedup();
    }

    let m = crate::unit_matrix(scale.unwrap_or(unit), z_up);
    let mut solids = Vec::new();
    for (of, at) in &items {
        put(&all, of, m * *at, 0, &mut solids)?;
    }
    if solids
        .iter()
        .map(|s| s.0.triangles.len() * 3)
        .sum::<usize>()
        > MOST_CORNERS
    {
        return Err("more than 20 million triangles".into());
    }
    let mut weld = Welder::default();
    let mut faces = Vec::new();
    let mut shades: Vec<Option<[u8; 3]>> = Vec::new();
    let (mut bad, mut mixed) = (0, false);
    for (s, m) in solids {
        let flip = m.determinant() < 0.0;
        let points: Vec<[f64; 3]> = s
            .points
            .iter()
            .map(|p| m.transform_point3(*p).to_array())
            .collect();
        for (at, c) in &s.triangles {
            let mut corners = at.map(|i| (points[i as usize], [0.0; 2])).to_vec();
            if flip {
                corners.reverse();
            }
            if !weld.face(&mut faces, &corners, None) {
                bad += 1;
                continue;
            }
            shades.resize(weld.positions.len(), None);
            for (i, c) in at.iter().zip(c) {
                let Some(k) = weld.find(points[*i as usize]).filter(|_| c.is_some()) else {
                    continue;
                };
                let old = &mut shades[k as usize];
                mixed |= old.is_some() && old != c;
                *old = old.or(*c);
            }
        }
    }
    let mut warnings = Vec::new();
    if bad > 0 {
        warnings.push(format!("{bad} degenerate triangles dropped"));
    }
    if mixed {
        warnings.push(
            "triangles of different colours meet; as colours belong to points here, they blend \
             over the triangles between"
                .into(),
        );
    }
    let colors = if shades.iter().any(Option::is_some) {
        let of = |c: &Option<[u8; 3]>| c.map_or([1.0; 3], |c| c.map(crate::from_srgb));
        shades.iter().map(of).collect()
    } else {
        Vec::new()
    };
    let mut mesh = Mesh {
        positions: weld.positions,
        faces,
        colors,
        smooth_deg: None,
    };
    check_solid(&mut mesh, &mut warnings);
    Ok(Imported { mesh, warnings })
}
