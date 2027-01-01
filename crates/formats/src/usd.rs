//! USD writer: text (`.usda`) with its pictures beside it, or everything in one `.usdz`.
//! Metres and Y up, `UsdPreviewSurface` materials, UsdLux lights, UsdSkel for skins and
//! blend shapes, and points over time for cloth and liquids.

use crate::gather::{bound, gather, normals, parts_of, Gathered, Part};
use engine3d_geometry::Mesh;
use engine3d_import::document::{GChannel, GLightKind, GMaterial, GPath, GTarget, GEOMETRY};
use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_scene::Scene;
use glam::{DMat4, DQuat};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{Display, Write as _};

/// Most frames of a skeleton's animation.
const MOST_FRAMES: usize = 10_000;
/// Most numbers in moving points and skeletons together.
const MOST_MOVED: usize = 60_000_000;

/// Text with its indentation.
#[derive(Default)]
struct Out {
    text: String,
    deep: usize,
}

impl Out {
    fn line(&mut self, s: impl Display) {
        (0..self.deep).for_each(|_| self.text.push_str("    "));
        let _ = writeln!(self.text, "{s}");
    }

    fn open(&mut self, s: impl Display) {
        self.line(s);
        self.deep += 1;
    }

    fn close(&mut self, s: &str) {
        self.deep -= 1;
        self.line(s);
    }

    /// `def Kind "name" (metadata) {`
    fn def(&mut self, kind: &str, name: &str, metadata: &[String]) {
        if metadata.is_empty() {
            self.line(format_args!("def {kind} \"{name}\""));
        } else {
            self.open(format_args!("def {kind} \"{name}\" ("));
            metadata.iter().for_each(|m| self.line(m));
            self.close(")");
        }
        self.open("{");
    }

    fn end(&mut self) {
        self.close("}");
    }

    /// An attribute, at rest or over time.
    fn timed(&mut self, name: &str, keys: &[(f64, String)]) {
        self.open(format_args!("{name}.timeSamples = {{"));
        for (t, v) in keys {
            self.line(format_args!("{}: {v},", num(*t)));
        }
        self.close("}");
    }
}

/// The shortest text of a number, at the accuracy that points have.
fn num(v: f64) -> String {
    let v = v as f32;
    let v = if v == 0.0 { 0.0 } else { v };
    if v != 0.0 && (v.abs() < 1e-4 || v.abs() >= 1e9) {
        format!("{v:e}")
    } else {
        format!("{v}")
    }
}

fn tuple(v: &[f64]) -> String {
    let all: Vec<String> = v.iter().map(|v| num(*v)).collect();
    format!("({})", all.join(", "))
}

fn listed<T>(items: impl IntoIterator<Item = T>, how: impl Fn(T) -> String) -> String {
    let mut s = String::from("[");
    for (i, x) in items.into_iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(&how(x));
    }
    s.push(']');
    s
}

fn three(v: &[f32; 3]) -> String {
    tuple(&v.map(f64::from))
}

fn quat(q: DQuat) -> String {
    tuple(&[q.w, q.x, q.y, q.z])
}

fn matrix(m: &DMat4) -> String {
    let c = m.to_cols_array();
    let full = |r: &[f64]| {
        let r: Vec<String> = r
            .iter()
            .map(|v| format!("{}", if *v == 0.0 { 0.0 } else { *v }))
            .collect();
        format!("({})", r.join(", "))
    };
    let rows: Vec<String> = c.chunks(4).map(full).collect();
    format!("( {} )", rows.join(", "))
}

fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Names that USD allows, each given once.
#[derive(Default)]
struct Names(BTreeSet<String>);

impl Names {
    fn take(&mut self, name: &str) -> String {
        let ok = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
        let mut s: String = name.chars().map(ok).collect();
        if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
            s.insert(0, '_');
        }
        let mut out = s.clone();
        let mut n = 1;
        while !self.0.insert(out.clone()) {
            n += 1;
            out = format!("{s}_{n}");
        }
        out
    }
}

/// What moves a mesh by joints or shapes: the nodes its joints are, and where each was.
struct Rig {
    /// `(node, inverse bind)`, those above first.
    joints: Vec<(usize, DMat4)>,
    tokens: Vec<String>,
    above: Vec<Option<usize>>,
    /// The skin's own number of each joint, as this order has it.
    place: Vec<usize>,
    path: String,
    /// The node whose shapes it carries, and their names there.
    shapes: Option<(usize, Vec<String>)>,
    base: DMat4,
}

struct Writer<'a> {
    g: &'a Gathered<'a>,
    o: Out,
    rate: f64,
    paths: Vec<String>,
    names: Vec<String>,
    materials: Vec<String>,
    painted: BTreeMap<usize, String>,
    /// Meshes that several nodes have: where they are written once.
    shared: HashMap<usize, String>,
    rigs: Vec<Rig>,
    rig_of: HashMap<usize, usize>,
    moved: usize,
}

pub fn export(
    scene: &Scene,
    animation: bool,
    package: bool,
    stem: &str,
) -> Result<crate::Files, ErrorInfo> {
    let g = gather(scene, animation)?;
    let folder = if package {
        "textures".to_owned()
    } else {
        format!("{stem}_textures")
    };
    let mut names = Names::default();
    let fixed = ["World", "Looks", "Meshes", "Skeletons", GEOMETRY];
    fixed.iter().for_each(|n| {
        names.take(n);
    });
    let doc = &g.doc;
    let own: Vec<String> = doc
        .nodes
        .iter()
        .map(|n| names.take(n.name.as_deref().unwrap_or("node")))
        .collect();
    let mut paths = vec![String::new(); own.len()];
    let mut order: Vec<usize> = Vec::new();
    let mut stack: Vec<(usize, String)> = doc
        .roots
        .iter()
        .rev()
        .map(|r| (*r, "/World".into()))
        .collect();
    while let Some((i, up)) = stack.pop() {
        paths[i] = format!("{up}/{}", own[i]);
        order.push(i);
        let below = doc.nodes[i].children.iter().rev();
        stack.extend(below.map(|c| (*c, paths[i].clone())));
    }
    let mut looks = Names::default();
    let materials: Vec<String> = doc
        .materials
        .iter()
        .map(|m| looks.take(m.name.as_deref().unwrap_or("material")))
        .collect();
    let mut w = Writer {
        rate: g.rate,
        g: &g,
        o: Out::default(),
        paths,
        names: own,
        materials,
        painted: BTreeMap::new(),
        shared: HashMap::new(),
        rigs: Vec::new(),
        rig_of: HashMap::new(),
        moved: 0,
    };
    // Colours painted on a mesh take the place of its material's colour.
    for p in &g.parts {
        let all = p.material.into_iter().chain(p.others.iter().map(|o| o.0));
        for m in all.filter(|_| !p.mesh.colors.is_empty()) {
            if !w.painted.contains_key(&m) {
                let name = looks.take(&format!("{}_painted", w.materials[m]));
                w.painted.insert(m, name);
            }
        }
    }
    let mut files = Names::default();
    let images: Vec<String> = doc
        .images
        .iter()
        .map(|i| files.take(i.name.as_deref().unwrap_or("picture")))
        .map(|n| format!("{folder}/{n}.png"))
        .collect();
    w.rigs(&order);

    // Head.
    let o = &mut w.o;
    o.line("#usda 1.0");
    o.open("(");
    o.line("defaultPrim = \"World\"");
    let version = env!("CARGO_PKG_VERSION");
    o.line(format_args!("documentation = \"engine3d {version}\""));
    if let Some((a, b)) = g.span {
        o.line(format_args!("startTimeCode = {}", num(a * g.rate)));
        o.line(format_args!("endTimeCode = {}", num(b * g.rate)));
    }
    o.line("metersPerUnit = 1");
    for field in ["framesPerSecond", "timeCodesPerSecond"] {
        o.line(format_args!("{field} = {}", g.rate));
    }
    o.line("upAxis = \"Y\"");
    o.close(")");
    let skinned = !w.rigs.is_empty();
    w.o.def(if skinned { "SkelRoot" } else { "Xform" }, "World", &[]);

    if !doc.materials.is_empty() {
        w.o.def("Scope", "Looks", &[]);
        for i in 0..doc.materials.len() {
            let name = w.materials[i].clone();
            w.material(i, &name, &format!("/World/Looks/{name}"), &images, false);
            if let Some(name) = w.painted.get(&i).cloned() {
                w.material(i, &name, &format!("/World/Looks/{name}"), &images, true);
            }
        }
        w.o.end();
    }

    // A mesh of several nodes is written once, where nothing draws it.
    let mut users = vec![0usize; doc.meshes.len()];
    for i in &order {
        if let Some(m) = doc.nodes[*i].mesh.filter(|_| !w.rig_of.contains_key(i)) {
            users[m] += 1;
        }
    }
    let many: Vec<usize> = (0..users.len()).filter(|m| users[*m] > 1).collect();
    if !many.is_empty() {
        w.o.line("class Scope \"Meshes\"");
        w.o.open("{");
        for m in many {
            let name = names.take(&g.parts[m].id);
            w.o.def("Mesh", &name, &w.mesh_head(m));
            w.mesh(m, None)?;
            w.o.end();
            w.shared.insert(m, format!("/World/Meshes/{name}"));
        }
        w.o.end();
    }

    // The tree, without going deeper here than it does.
    enum Step {
        Open(usize),
        Close,
    }
    let mut todo: Vec<Step> = doc.roots.iter().rev().map(|r| Step::Open(*r)).collect();
    while let Some(step) = todo.pop() {
        match step {
            Step::Close => w.o.end(),
            Step::Open(i) => {
                w.node(i)?;
                todo.push(Step::Close);
                todo.extend(doc.nodes[i].children.iter().rev().map(|c| Step::Open(*c)));
            }
        }
    }
    w.skeletons()?;
    w.o.end();

    let text = std::mem::take(&mut w.o.text);
    let mut warnings = g.warnings.clone();
    if w.moved > 9_000_000 {
        warnings.push(
            "USD keeps every point of what changes its shape for each frame, which makes this file large; GLB and FBX keep only what changes".to_string(),
        );
    }
    let pictures: Vec<(String, Vec<u8>)> = images
        .into_iter()
        .zip(&doc.images)
        .filter_map(|(n, i)| Some((n, i.png.clone()?)))
        .collect();
    if !package {
        return Ok(crate::Files {
            bytes: text.into_bytes(),
            beside: pictures,
            warnings,
        });
    }
    let (layer, kind) = match binary(&text) {
        Ok(bytes) => (bytes, "usdc"),
        Err(why) => {
            warnings.push(format!(
                "the package holds USD as text, which Apple's viewers refuse: {why}"
            ));
            (text.into_bytes(), "usda")
        }
    };
    let mut all = vec![(format!("{}.{kind}", Names::default().take(stem)), layer)];
    all.extend(pictures);
    Ok(crate::Files {
        bytes: zip(&all)?,
        beside: Vec::new(),
        warnings,
    })
}

#[cfg(feature = "usd")]
fn binary(text: &str) -> Result<Vec<u8>, String> {
    let data = openusd::usda::parse(text).map_err(|e| e.to_string())?;
    let mut out = std::io::Cursor::new(Vec::new());
    openusd::usdc::CrateWriter::write(&data, &mut out).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

#[cfg(not(feature = "usd"))]
fn binary(_: &str) -> Result<Vec<u8>, String> {
    Err("this build was made without usd".into())
}

pub(crate) fn crc(bytes: &[u8]) -> u32 {
    let table: [u32; 256] = std::array::from_fn(|i| {
        (0..8).fold(i as u32, |c, _| {
            if c & 1 == 1 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            }
        })
    });
    let step = |c: u32, b: &u8| table[((c ^ u32::from(*b)) & 255) as usize] ^ (c >> 8);
    !bytes.iter().fold(!0u32, step)
}

/// A package: files as they are, each starting at a multiple of 64.
pub(crate) fn zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, ErrorInfo> {
    let mut out: Vec<u8> = Vec::new();
    let mut index: Vec<u8> = Vec::new();
    let total: usize = files.iter().map(|f| f.1.len() + 300).sum();
    if total as u64 >= u64::from(u32::MAX) {
        return Err(ErrorInfo::new(
            ErrorCode::InvalidValue,
            "the scene is too large for one file (4 GB)",
        ));
    }
    for (name, bytes) in files {
        let at = out.len() as u32;
        let size = (bytes.len() as u32).to_le_bytes();
        // Version, flags, stored, 1 January 1980.
        let mut head: Vec<u8> = vec![10, 0, 0, 0, 0, 0, 0, 0, 0x21, 0];
        head.extend(crc(bytes).to_le_bytes());
        head.extend(size);
        head.extend(size);
        head.extend((name.len() as u16).to_le_bytes());
        let start = out.len() + 30 + name.len();
        // Filled up with an extra field, which has four bytes of its own.
        let fill = match (64 - start % 64) % 64 {
            0 => 0,
            n if n < 4 => n + 64,
            n => n,
        };
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend((fill as u16).to_le_bytes());
        out.extend(name.as_bytes());
        if fill > 0 {
            out.extend(0x1986u16.to_le_bytes());
            out.extend((fill as u16 - 4).to_le_bytes());
            out.extend(vec![0u8; fill - 4]);
        }
        out.extend(bytes);
        index.extend(b"PK\x01\x02");
        index.extend([10, 0]);
        index.extend(&head);
        index.extend([0u8; 12]);
        index.extend(at.to_le_bytes());
        index.extend(name.as_bytes());
    }
    let (at, long, n) = (out.len() as u32, index.len() as u32, files.len() as u16);
    out.extend(index);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend(long.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0u8; 2]);
    Ok(out)
}

/// Mesh faces that are drawn.
fn faces(mesh: &Mesh) -> impl Iterator<Item = &engine3d_geometry::Face> {
    mesh.faces.iter().filter(|f| f.indices.len() >= 3)
}

/// The normal of each point, if all corners there have the same one.
fn per_point(mesh: &Mesh, corners: &[[f32; 3]]) -> Option<Vec<[f32; 3]>> {
    let mut all: Vec<Option<[f32; 3]>> = vec![None; mesh.positions.len()];
    let at = faces(mesh).flat_map(|f| f.indices.iter());
    for (i, n) in at.zip(corners) {
        let has = all.get_mut(*i as usize)?.get_or_insert(*n);
        if has.iter().zip(n).any(|(a, b)| (a - b).abs() > 1e-4) {
            return None;
        }
    }
    Some(
        all.into_iter()
            .map(|n| n.unwrap_or([0.0, 1.0, 0.0]))
            .collect(),
    )
}

fn extent(points: &[[f64; 3]]) -> String {
    let (mut a, mut b) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in points {
        for k in 0..3 {
            (a[k], b[k]) = (a[k].min(p[k]), b[k].max(p[k]));
        }
    }
    if points.is_empty() {
        (a, b) = ([0.0; 3], [0.0; 3]);
    }
    format!("[{}, {}]", tuple(&a), tuple(&b))
}

impl Writer<'_> {
    fn code(&self, seconds: f64) -> f64 {
        // Whole frames stay whole.
        let t = seconds * self.rate;
        if (t - t.round()).abs() < 1e-3 {
            t.round()
        } else {
            t
        }
    }

    /// Values of a channel over time. Held ones get a second key just before the next.
    fn keys(&self, c: &GChannel, how: impl Fn(&[f64]) -> String) -> Vec<(f64, String)> {
        let mut out: Vec<(f64, String)> = Vec::new();
        for (t, v) in c.times.iter().zip(&c.values) {
            let t = self.code(*t);
            if let Some(last) = out.last().filter(|_| c.step) {
                let held = (t - 1e-3, last.1.clone());
                if held.0 > last.0 {
                    out.push(held);
                }
            }
            out.push((t, how(v)));
        }
        out
    }

    fn node(&mut self, i: usize) -> Result<(), ErrorInfo> {
        let g = self.g;
        let n = &g.doc.nodes[i];
        let name = self.names[i].clone();
        let mut meta: Vec<String> = Vec::new();
        if n.name.as_deref().is_some_and(|own| own != name) {
            let own = quoted(n.name.as_deref().unwrap_or(""));
            meta.push(format!("displayName = {own}"));
        }
        // Shapes may not hold others in USD, so with children the mesh goes one below.
        let below = n.mesh.is_some() && !n.children.is_empty();
        let kind = match (n.mesh, n.camera, n.light.map(|l| &g.doc.lights[l].kind)) {
            (Some(_), ..) if !below => {
                meta.extend(self.used(i));
                "Mesh"
            }
            (_, Some(_), _) => "Camera",
            (_, _, Some(GLightKind::Directional { .. })) => "DistantLight",
            (_, _, Some(GLightKind::Area { .. })) => "RectLight",
            (_, _, Some(k)) => {
                if matches!(k, GLightKind::Spot { .. }) {
                    meta.push("prepend apiSchemas = [\"ShapingAPI\"]".into());
                }
                "SphereLight"
            }
            _ => "Xform",
        };
        self.o.def(kind, &name, &meta);
        self.place(i);
        match (n.camera, n.light) {
            (Some(c), _) => self.camera(c),
            (_, Some(l)) => self.light(l),
            _ => {}
        }
        if let Some(m) = n.mesh {
            if below {
                self.o.def("Mesh", GEOMETRY, &self.used(i));
            }
            if !self.shared.contains_key(&m) || self.rig_of.contains_key(&i) {
                self.mesh(m, self.rig_of.get(&i).copied().map(|r| (r, i)))?;
            }
            if below {
                self.o.end();
            }
        }
        Ok(())
    }

    /// What a node's mesh says of itself: that it is written elsewhere, or all it has.
    fn used(&self, i: usize) -> Vec<String> {
        let Some(m) = self.g.doc.nodes[i].mesh else {
            return Vec::new();
        };
        if self.rig_of.contains_key(&i) {
            let mut all = self.mesh_head(m);
            for a in &mut all {
                *a = a.replace(
                    "[\"MaterialBindingAPI\"]",
                    "[\"MaterialBindingAPI\", \"SkelBindingAPI\"]",
                );
            }
            if self.g.parts[m].material.is_none() {
                all.push("prepend apiSchemas = [\"SkelBindingAPI\"]".into());
            }
            return all;
        }
        match self.shared.get(&m) {
            Some(path) => vec![format!("prepend references = <{path}>")],
            None => self.mesh_head(m),
        }
    }

    fn mesh_head(&self, m: usize) -> Vec<String> {
        let p = &self.g.parts[m];
        let mut out = Vec::new();
        if p.material.is_some() {
            out.push("prepend apiSchemas = [\"MaterialBindingAPI\"]".into());
        }
        out.push(format!(
            "customData = {{ string mesh = {} }}",
            quoted(&p.id)
        ));
        out
    }

    fn place(&mut self, i: usize) {
        let g = self.g;
        let n = &g.doc.nodes[i];
        let mut order = Vec::new();
        let [x, y, z, w] = n.rotation;
        let parts: [(GPath, &str, bool, String); 3] = [
            (
                GPath::Translation,
                "double3 xformOp:translate",
                n.translation != [0.0; 3],
                tuple(&n.translation),
            ),
            (
                GPath::Rotation,
                "quatf xformOp:orient",
                n.rotation != [0.0, 0.0, 0.0, 1.0],
                tuple(&[w, x, y, z]),
            ),
            (
                GPath::Scale,
                "float3 xformOp:scale",
                n.scale != [1.0; 3],
                tuple(&n.scale),
            ),
        ];
        for (path, name, set, rest) in parts {
            let c = g.channel(i, path);
            if c.is_none() && !set {
                continue;
            }
            order.push(name.split(' ').next_back().unwrap_or(""));
            if let Some(c) = c {
                let keys = self.keys(c, |v| match path {
                    GPath::Rotation => quat(DQuat::from_slice(v)),
                    _ => tuple(v),
                });
                self.o.timed(name, &keys);
            } else {
                self.o.line(format_args!("{name} = {rest}"));
            }
        }
        if !order.is_empty() {
            let order = listed(order, quoted);
            self.o
                .line(format_args!("uniform token[] xformOpOrder = {order}"));
        }
    }

    fn camera(&mut self, c: usize) {
        let c = &self.g.doc.cameras[c];
        // A 36 mm picture, 16 to 9.
        let high = 20.25;
        let long = high * 0.5 / (c.fov_y_deg.to_radians() * 0.5).tan();
        let o = &mut self.o;
        o.line(format_args!(
            "float2 clippingRange = {}",
            tuple(&[c.near, c.far])
        ));
        o.line(format_args!("float focalLength = {}", num(long)));
        if c.shift != [0.0; 2] {
            // In the unit of the apertures.
            let up = c.ortho_height.map_or(high, |m| m * 10.0);
            for (name, by) in ["horizontal", "vertical"].iter().zip(c.shift) {
                o.line(format_args!(
                    "float {name}ApertureOffset = {}",
                    num(by * up)
                ));
            }
        }
        if let Some(m) = c.ortho_height {
            // In tenths of a metre.
            let up = m * 10.0;
            o.line(format_args!(
                "float horizontalAperture = {}",
                num(up * 16.0 / 9.0)
            ));
            o.line(format_args!("float verticalAperture = {}", num(up)));
            o.line("token projection = \"orthographic\"");
            return;
        }
        o.line("float horizontalAperture = 36");
        o.line(format_args!("float verticalAperture = {high}"));
        o.line("token projection = \"perspective\"");
    }

    /// The same over time, if it changes.
    fn change(&mut self, attribute: &str, on: GTarget, what: &str, how: impl Fn(&[f64]) -> String) {
        if let Some(c) = self.g.change(on, what) {
            let keys = self.keys(c, how);
            self.o.timed(attribute, &keys);
        }
    }

    fn light(&mut self, l: usize) {
        let on = GTarget::Light(l);
        let l = &self.g.doc.lights[l];
        let sun = matches!(l.kind, GLightKind::Directional { .. });
        self.change("color3f inputs:color", on, "color", tuple);
        self.change("float inputs:intensity", on, "brightness", |v| {
            num(if sun {
                v[0]
            } else {
                v[0] / std::f64::consts::PI
            })
        });
        let o = &mut self.o;
        let pi = std::f64::consts::PI;
        let mut set = |name: &str, v: String| o.line(format_args!("{name} = {v}"));
        set("color3f inputs:color", tuple(&l.color));
        // As much light whatever the size.
        set("bool inputs:normalize", "1".into());
        let strength = match l.kind {
            GLightKind::Directional { lux } => lux,
            GLightKind::Point { lumens }
            | GLightKind::Spot { lumens, .. }
            | GLightKind::Area { lumens, .. } => lumens / pi,
        };
        set("float inputs:intensity", num(strength));
        match l.kind {
            GLightKind::Directional { .. } => set("float inputs:angle", "0.53".into()),
            GLightKind::Area { size, .. } => {
                set("float inputs:width", num(size[0]));
                set("float inputs:height", num(size[1]));
            }
            _ => {
                match l.radius.filter(|r| *r > 0.0) {
                    Some(r) => set("float inputs:radius", num(r)),
                    None => {
                        set("float inputs:radius", "0.01".into());
                        set("bool treatAsPoint", "1".into());
                    }
                };
                if let GLightKind::Spot {
                    angle_deg, blend, ..
                } = l.kind
                {
                    set("float inputs:shaping:cone:angle", num(angle_deg * 0.5));
                    set("float inputs:shaping:cone:softness", num(blend));
                }
            }
        }
        if !l.shadows {
            set("bool inputs:shadow:enable", "0".into());
        }
    }

    /// The inside of a mesh; `rig` is what moves it and the node it is of.
    fn mesh(&mut self, m: usize, rig: Option<(usize, usize)>) -> Result<(), ErrorInfo> {
        let g = self.g;
        let p: &Part = &g.parts[m];
        let mesh = &*p.mesh;
        self.o.line("uniform token subdivisionScheme = \"none\"");
        let material = p.material.and_then(|m| g.doc.materials.get(m));
        if material.is_none_or(|m| m.double_sided) {
            self.o.line("uniform bool doubleSided = 1");
        }
        if let Some(c) = p.material {
            let name = if mesh.colors.is_empty() {
                &self.materials[c]
            } else {
                &self.painted[&c]
            };
            self.o
                .line(format_args!("rel material:binding = </World/Looks/{name}>"));
        }
        let counts = |m: &Mesh| listed(faces(m), |f| f.indices.len().to_string());
        let corners = |m: &Mesh| {
            let all = faces(m).flat_map(|f| f.indices.iter());
            listed(all, |i| i.to_string())
        };
        let points = |v: &[[f64; 3]]| listed(v, |p| tuple(p));
        let flat = |v: &[[f32; 3]]| listed(v, three);
        let moves = p.moves.as_ref().filter(|m| m.keys.len() > 1);
        if let Some(moves) = moves {
            self.moved += moves.keys.iter().map(|k| k.1.len() * 6).sum::<usize>();
            self.enough(&p.id)?;
            let liquid = !moves.skins.is_empty();
            let mut lines: [Vec<(f64, String)>; 5] = Default::default();
            let normal = "normal3f[] normals";
            // One normal for each point says it all where nothing has sharp edges.
            let mut shapes = moves.keys.iter().filter_map(|k| p.asset.at(k.0 as f64));
            let smooth = shapes.all(|s| per_point(&s.mesh, &normals(&s.mesh)).is_some());
            for k in &moves.keys {
                let Some(now) = p.asset.at(k.0 as f64) else {
                    continue;
                };
                let t = self.code(k.0 as f64 / engine3d_scene::TICKS_PER_FRAME as f64 / self.rate);
                let now = &*now.mesh;
                lines[0].push((t, points(&now.positions)));
                let corners_n = normals(now);
                let few = smooth.then(|| per_point(now, &corners_n)).flatten();
                lines[1].push((t, flat(few.as_ref().unwrap_or(&corners_n))));
                lines[2].push((t, extent(&now.positions)));
                if liquid {
                    lines[3].push((t, counts(now)));
                    lines[4].push((t, corners(now)));
                }
            }
            self.o.open("normal3f[] normals (");
            let how = if smooth { "vertex" } else { "faceVarying" };
            self.o.line(format_args!("interpolation = \"{how}\""));
            self.o.close(")");
            for (name, keys) in ["point3f[] points", normal, "float3[] extent"]
                .iter()
                .zip(&lines)
            {
                self.o.timed(name, keys);
            }
            if liquid {
                self.o.timed("int[] faceVertexCounts", &lines[3]);
                self.o.timed("int[] faceVertexIndices", &lines[4]);
            }
        }
        if moves.is_none() {
            let all = &mesh.positions;
            self.o
                .line(format_args!("float3[] extent = {}", extent(all)));
            self.o
                .line(format_args!("point3f[] points = {}", points(all)));
            self.varying("normal3f[] normals", &flat(&p.normals), "faceVarying", "");
        }
        if moves.is_none_or(|m| m.skins.is_empty()) {
            self.o
                .line(format_args!("int[] faceVertexCounts = {}", counts(mesh)));
            self.o
                .line(format_args!("int[] faceVertexIndices = {}", corners(mesh)));
        }
        if mesh.faces.iter().any(|f| !f.uvs.is_empty()) {
            let uv = faces(mesh).flat_map(|f| {
                (0..f.indices.len()).map(|k| f.uvs.get(k).copied().unwrap_or([0.0, 0.0]))
            });
            let all = listed(uv, |v| tuple(&[f64::from(v[0]), 1.0 - f64::from(v[1])]));
            self.varying("texCoord2f[] primvars:st", &all, "faceVarying", "");
        }
        if !mesh.colors.is_empty() {
            let by = material.map_or([1.0; 4], |m| m.base_color);
            let all = listed(&mesh.colors, |c| {
                tuple(&[0, 1, 2].map(|k| f64::from(c[k]) * by[k]))
            });
            self.varying("color3f[] primvars:displayColor", &all, "vertex", "");
        } else if let Some(m) = material {
            let c = tuple(&m.base_color[..3]);
            self.o
                .line(format_args!("color3f[] primvars:displayColor = [{c}]"));
        }
        if let Some((rig, node)) = rig {
            self.rigged(p, rig, node);
        }
        if !p.others.is_empty() {
            self.subsets(p);
        }
        Ok(())
    }

    /// The faces of each material.
    fn subsets(&mut self, p: &Part) {
        self.o
            .line("uniform token subsetFamily:materialBind:familyType = \"partition\"");
        // Faces are counted as they are written.
        let mut number = 0;
        let number: Vec<Option<usize>> = (p.mesh.faces.iter())
            .map(|f| {
                (f.indices.len() >= 3).then(|| {
                    number += 1;
                    number - 1
                })
            })
            .collect();
        let mut rest = vec![true; number.len()];
        for f in p.others.iter().flat_map(|o| &o.1) {
            rest[*f] = false;
        }
        let rest = (0..rest.len()).filter(|i| rest[*i]).collect();
        let first = p.material.map(|m| (m, rest));
        for (k, (m, on)) in first.iter().chain(&p.others).enumerate() {
            let apply = "prepend apiSchemas = [\"MaterialBindingAPI\"]".to_owned();
            self.o.def("GeomSubset", &format!("part_{k}"), &[apply]);
            self.o.line("uniform token elementType = \"face\"");
            self.o.line("uniform token familyName = \"materialBind\"");
            let on = listed(on.iter().filter_map(|i| number[*i]), |i| i.to_string());
            self.o.line(format_args!("int[] indices = {on}"));
            let name = if p.mesh.colors.is_empty() {
                &self.materials[*m]
            } else {
                &self.painted[m]
            };
            self.o
                .line(format_args!("rel material:binding = </World/Looks/{name}>"));
            self.o.close("}");
        }
    }

    fn varying(&mut self, name: &str, value: &str, how: &str, more: &str) {
        self.o.open(format_args!("{name} = {value} ("));
        if !more.is_empty() {
            self.o.line(more);
        }
        self.o.line(format_args!("interpolation = \"{how}\""));
        self.o.close(")");
    }

    fn enough(&self, id: &str) -> Result<(), ErrorInfo> {
        if self.moved > MOST_MOVED {
            return Err(ErrorInfo::new(
                ErrorCode::InvalidValue,
                format!("'{id}' and what else moves here hold too many points over time"),
            )
            .with_hint("Bake fewer keys, set animation to false, or export a part of the scene."));
        }
        Ok(())
    }

    // Skeletons.

    /// Finds what needs one: skinned meshes by their skin, and any with shapes, whose
    /// weights belong to the skeleton, one for each node.
    fn rigs(&mut self, order: &[usize]) {
        let g = self.g;
        let worlds = g.doc.worlds(&g.doc.places(None));
        let rank: HashMap<usize, usize> = order.iter().enumerate().map(|(k, i)| (*i, k)).collect();
        let mut up: Vec<Option<usize>> = vec![None; g.doc.nodes.len()];
        for (i, n) in g.doc.nodes.iter().enumerate() {
            n.children.iter().for_each(|c| up[*c] = Some(i));
        }
        let mut by_skin: HashMap<usize, usize> = HashMap::new();
        let mut names = Names::default();
        for &i in order {
            let n = &g.doc.nodes[i];
            let Some(m) = n.mesh else { continue };
            let shapes = g.parts[m].shapes.as_ref();
            let skin = n.skin.filter(|_| g.parts[m].skin.is_some());
            if shapes.is_none() && skin.is_none() {
                continue;
            }
            if let Some(r) = skin
                .filter(|_| shapes.is_none())
                .and_then(|s| by_skin.get(&s))
            {
                self.rig_of.insert(i, *r);
                continue;
            }
            let (joints, title) = match skin {
                Some(s) => {
                    let s = &g.doc.skins[s];
                    let all = s.joints.iter().zip(&s.inverse_bind);
                    let all = all.map(|(j, m)| (*j, DMat4::from_cols_array(m)));
                    (all.collect(), s.name.clone().unwrap_or_default())
                }
                None => (vec![(i, DMat4::IDENTITY)], self.names[i].clone()),
            };
            let base = match skin {
                Some(s) => {
                    let s = &g.doc.skins[s];
                    bound(&worlds, &s.joints, &s.inverse_bind)
                }
                None => worlds[i],
            };
            // Those above first, as USD wants it.
            let mut sorted: Vec<usize> = (0..joints.len()).collect();
            sorted.sort_by_key(|k| rank.get(&joints[*k].0).copied().unwrap_or(usize::MAX));
            let mut place = vec![0; joints.len()];
            sorted.iter().enumerate().for_each(|(to, k)| place[*k] = to);
            let joints: Vec<(usize, DMat4)> = sorted.iter().map(|k| joints[*k]).collect();
            let at: HashMap<usize, usize> = joints.iter().map(|j| j.0).zip(0..).collect();
            let mut above: Vec<Option<usize>> = Vec::new();
            let mut tokens: Vec<String> = Vec::new();
            for (node, _) in &joints {
                let mut p = up[*node];
                while let Some(k) = p.filter(|k| !at.contains_key(k)) {
                    p = up[k];
                }
                let p = p.and_then(|k| at.get(&k).copied());
                let name = &self.names[*node];
                tokens.push(match p {
                    Some(k) => format!("{}/{name}", tokens[k]),
                    None => name.clone(),
                });
                above.push(p);
            }
            let r = self.rigs.len();
            self.rig_of.insert(i, r);
            if let (Some(s), true) = (skin, shapes.is_none()) {
                by_skin.insert(s, r);
            }
            let shapes = shapes.map(|s| (i, s.keys().cloned().collect()));
            let name = names.take(&format!("{title}_skeleton"));
            self.rigs.push(Rig {
                joints,
                tokens,
                above,
                place,
                path: format!("/World/Skeletons/{name}"),
                shapes,
                base,
            });
        }
    }

    /// What a mesh says about its joints and shapes.
    fn rigged(&mut self, p: &Part, rig: usize, node: usize) {
        let r = &self.rigs[rig];
        let path = r.path.clone();
        let count = p.mesh.positions.len();
        let place = &r.place;
        let (joints, weights, each) = match p.skin {
            Some(s) => {
                let four = s.joint_indices.iter().zip(&*s.weights);
                let on = |j: u16, w: f32| {
                    if w > 0.0 {
                        place.get(j as usize).copied()
                    } else {
                        None
                    }
                };
                let joints = four.clone().flat_map(|(j, w)| {
                    [0, 1, 2, 3].map(|k| on(j[k], w[k]).unwrap_or(0).to_string())
                });
                let weights = four.flat_map(|(_, w)| w.map(|w| num(f64::from(w))));
                (listed(joints, |j| j), listed(weights, |w| w), 4)
            }
            None => {
                let ones = |v: &str| listed((0..count).map(|_| v.to_owned()), |v| v);
                (ones("0"), ones("1"), 1)
            }
        };
        let base = matrix(&r.base);
        let shapes = p.shapes.clone();
        let mesh_path = if self.g.doc.nodes[node].children.is_empty() {
            self.paths[node].clone()
        } else {
            format!("{}/{GEOMETRY}", self.paths[node])
        };
        let size = format!("elementSize = {each}");
        self.varying("int[] primvars:skel:jointIndices", &joints, "vertex", &size);
        self.varying(
            "float[] primvars:skel:jointWeights",
            &weights,
            "vertex",
            &size,
        );
        let o = &mut self.o;
        o.line(format_args!(
            "matrix4d primvars:skel:geomBindTransform = {base}"
        ));
        o.line(format_args!("rel skel:skeleton = <{path}>"));
        let Some(shapes) = shapes else { return };
        let mut names = Names::default();
        let prims: Vec<String> = shapes.keys().map(|n| names.take(n)).collect();
        o.line(format_args!(
            "uniform token[] skel:blendShapes = {}",
            listed(shapes.keys(), |n| quoted(n))
        ));
        o.line(format_args!(
            "rel skel:blendShapeTargets = {}",
            listed(&prims, |n| format!("<{mesh_path}/{n}>"))
        ));
        for (name, by) in prims.iter().zip(shapes.values()) {
            o.def("BlendShape", name, &[]);
            let moved: Vec<(usize, &[f32; 3])> =
                by.iter().enumerate().filter(|d| *d.1 != [0.0; 3]).collect();
            o.line(format_args!(
                "uniform vector3f[] offsets = {}",
                listed(&moved, |d| three(d.1))
            ));
            o.line(format_args!(
                "uniform int[] pointIndices = {}",
                listed(&moved, |d| d.0.to_string())
            ));
            o.end();
        }
    }

    fn skeletons(&mut self) -> Result<(), ErrorInfo> {
        if self.rigs.is_empty() {
            return Ok(());
        }
        let g = self.g;
        let doc = &g.doc;
        let moving = doc.moving();
        let frames = g.frames(MOST_FRAMES);
        let any = |r: &Rig| r.joints.iter().any(|j| moving.contains(&j.0));
        let numbers: usize = self
            .rigs
            .iter()
            .filter(|r| any(r))
            .map(|r| r.joints.len() * 10)
            .sum();
        self.moved += numbers * frames.len();
        self.enough("skeletons")?;
        let rest = doc.worlds(&doc.places(None));
        let over: Vec<(f64, Vec<DMat4>)> = if numbers > 0 {
            let at = |t: &f64| (self.code(*t), doc.worlds(&doc.places(Some(*t))));
            frames.iter().map(at).collect()
        } else {
            Vec::new()
        };
        self.o.def("Scope", "Skeletons", &[]);
        for r in std::mem::take(&mut self.rigs) {
            let local = |worlds: &[DMat4]| -> Vec<DMat4> {
                let one = |(j, up): (&(usize, DMat4), &Option<usize>)| match up {
                    Some(k) => worlds[r.joints[*k].0].inverse() * worlds[j.0],
                    None => worlds[j.0],
                };
                r.joints.iter().zip(&r.above).map(one).collect()
            };
            let name = r.path.rsplit('/').next().unwrap_or("").to_owned();
            let nodes = listed(&r.joints, |j| quoted(&self.paths[j.0]));
            let animation = format!("{}/animation", r.path);
            self.o.def(
                "Skeleton",
                &name,
                &[
                    "prepend apiSchemas = [\"SkelBindingAPI\"]".into(),
                    format!("customData = {{ string[] nodes = {nodes} }}"),
                ],
            );
            let tokens = listed(&r.tokens, |t| quoted(t));
            self.o
                .line(format_args!("uniform token[] joints = {tokens}"));
            let bind = listed(&r.joints, |(node, inverse)| {
                let m = r.base * inverse.inverse();
                matrix(if m.is_finite() { &m } else { &rest[*node] })
            });
            self.o
                .line(format_args!("uniform matrix4d[] bindTransforms = {bind}"));
            let stand = listed(&local(&rest), matrix);
            self.o
                .line(format_args!("uniform matrix4d[] restTransforms = {stand}"));
            self.o
                .line(format_args!("rel skel:animationSource = <{animation}>"));
            self.o.def("SkelAnimation", "animation", &[]);
            self.o
                .line(format_args!("uniform token[] joints = {tokens}"));
            let moment = |worlds: &[DMat4]| -> [String; 3] {
                let all: Vec<_> = local(worlds).iter().map(parts_of).collect();
                [
                    listed(&all, |p| tuple(&p.0.to_array())),
                    listed(&all, |p| quat(p.1)),
                    listed(&all, |p| tuple(&p.2.to_array())),
                ]
            };
            let names = [
                "float3[] translations",
                "quatf[] rotations",
                "half3[] scales",
            ];
            if any(&r) {
                let mut lines: [Vec<(f64, String)>; 3] = Default::default();
                for (t, worlds) in &over {
                    for (l, v) in lines.iter_mut().zip(moment(worlds)) {
                        l.push((*t, v));
                    }
                }
                for (n, l) in names.iter().zip(&lines) {
                    self.o.timed(n, l);
                }
            } else {
                for (n, v) in names.iter().zip(moment(&rest)) {
                    self.o.line(format_args!("{n} = {v}"));
                }
            }
            if let Some((node, shapes)) = &r.shapes {
                self.o.line(format_args!(
                    "uniform token[] blendShapes = {}",
                    listed(shapes, |s| quoted(s))
                ));
                let name = "float[] blendShapeWeights";
                let all = |v: &[f64]| listed(v, |v| num(*v));
                match g.channel(*node, GPath::Weights) {
                    Some(c) => {
                        let keys = self.keys(c, all);
                        self.o.timed(name, &keys);
                    }
                    None => {
                        let none = vec![0.0; shapes.len()];
                        let on = doc.nodes[*node].weights.as_ref().unwrap_or(&none);
                        self.o.line(format_args!("{name} = {}", all(on)));
                    }
                }
            }
            self.o.end();
            self.o.end();
        }
        self.o.end();
        Ok(())
    }

    // Materials.

    fn material(&mut self, index: usize, name: &str, path: &str, images: &[String], painted: bool) {
        let m: &GMaterial = &self.g.doc.materials[index];
        let own = m.name.as_deref().unwrap_or(name);
        let meta = if own == name {
            Vec::new()
        } else {
            vec![format!("displayName = {}", quoted(own))]
        };
        let picture = |slot: &str| m.textures.iter().find(|t| t.0 == slot).map(|t| t.1);
        let base = picture("base_color").filter(|_| !painted);
        let c = &m.base_color;
        let through = c[3].clamp(0.0, 1.0) * (1.0 - m.transmission);
        // Over time: numbers and colours, or what a picture is multiplied by.
        let on = GTarget::Material(index);
        let mut plain: Vec<(&str, Vec<(f64, String)>)> = Vec::new();
        let mut tint: Vec<(&str, Vec<(f64, String)>)> = Vec::new();
        for (field, slot, attribute) in [
            ("base_color", "base_color", "color3f inputs:diffuseColor"),
            ("emissive", "emissive", "color3f inputs:emissiveColor"),
            ("roughness", "metallic_roughness", "float inputs:roughness"),
            ("metallic", "metallic_roughness", "float inputs:metallic"),
        ] {
            let Some(c) = self.g.change(on, field) else {
                continue;
            };
            let first = |v: &[f64]| tuple(&v[..3]);
            match (picture(slot), field) {
                (Some(_), "base_color") if painted => {}
                (None, "base_color") if painted => {}
                (Some(_), "base_color") => {
                    tint.push((
                        "base",
                        self.keys(c, |v| tuple(&[v[0], v[1], v[2], through])),
                    ));
                }
                (Some(_), "emissive") => {
                    tint.push((
                        "glow",
                        self.keys(c, |v| tuple(&[v[0], v[1], v[2], through])),
                    ));
                }
                (Some(_), _) => {}
                (None, "base_color" | "emissive") => plain.push((attribute, self.keys(c, first))),
                (None, _) => plain.push((attribute, self.keys(c, |v| num(v[0])))),
            }
        }
        if base.is_none() {
            if let Some(c) = self.g.solid(index, 1.0) {
                plain.push(("float inputs:opacity", self.keys(&c, |v| num(v[0]))));
            }
        }
        let moving: Vec<(&str, Vec<(f64, String)>)> = (self.g.places(index).iter())
            .map(|(what, c)| match *what {
                "scale" => ("float2 inputs:scale", self.keys(c, tuple)),
                "turn" => ("float inputs:rotation", self.keys(c, |v| num(v[0]))),
                _ => ("float2 inputs:translation", self.keys(c, tuple)),
            })
            .collect();
        let placed = !m.place.is_plain() || !moving.is_empty();
        let o = &mut self.o;
        o.def("Material", name, &meta);
        o.line(format_args!(
            "token outputs:surface.connect = <{path}/surface.outputs:surface>"
        ));
        o.def("Shader", "surface", &[]);
        o.line("uniform token info:id = \"UsdPreviewSurface\"");
        for (attribute, keys) in &plain {
            o.timed(attribute, keys);
        }
        let mut slots: Vec<(&str, usize, String, String, &str)> = Vec::new();
        let wire = |o: &mut Out, input: &str, node: &str, output: &str| {
            o.line(format_args!(
                "{input}.connect = <{path}/{node}.outputs:{output}>"
            ));
        };
        let four = |c: [f64; 3]| tuple(&[c[0], c[1], c[2], through]);
        let still = "(0, 0, 0, 0)".to_owned();
        if painted {
            wire(o, "color3f inputs:diffuseColor", "paint", "result");
        } else if let Some(i) = base {
            slots.push(("base", i, four([c[0], c[1], c[2]]), still.clone(), "sRGB"));
            wire(o, "color3f inputs:diffuseColor", "base", "rgb");
        } else {
            o.line(format_args!(
                "color3f inputs:diffuseColor = {}",
                tuple(&c[..3])
            ));
        }
        if let Some(i) = picture("emissive") {
            slots.push(("glow", i, four(m.emissive), still.clone(), "sRGB"));
            wire(o, "color3f inputs:emissiveColor", "glow", "rgb");
        } else if m.emissive != [0.0; 3] {
            o.line(format_args!(
                "color3f inputs:emissiveColor = {}",
                tuple(&m.emissive)
            ));
        }
        if let Some(i) = picture("metallic_roughness") {
            let by = tuple(&[1.0, m.roughness, m.metallic, 1.0]);
            slots.push(("grain", i, by, still.clone(), "raw"));
            wire(o, "float inputs:roughness", "grain", "g");
            wire(o, "float inputs:metallic", "grain", "b");
        } else {
            o.line(format_args!(
                "float inputs:roughness = {}",
                num(m.roughness)
            ));
            o.line(format_args!("float inputs:metallic = {}", num(m.metallic)));
        }
        if let Some(i) = picture("normal") {
            let back = "(-1, -1, -1, 0)".to_owned();
            slots.push(("bumps", i, "(2, 2, 2, 1)".into(), back, "raw"));
            wire(o, "normal3f inputs:normal", "bumps", "rgb");
        }
        if let Some(i) = picture("occlusion") {
            slots.push(("corners", i, "(1, 1, 1, 1)".into(), still, "raw"));
            wire(o, "float inputs:occlusion", "corners", "r");
        }
        match m.alpha_cutoff.filter(|_| base.is_some()) {
            Some(cut) => {
                wire(o, "float inputs:opacity", "base", "a");
                o.line(format_args!("float inputs:opacityThreshold = {}", num(cut)));
            }
            None if m.alpha_blend && base.is_some() => {
                wire(o, "float inputs:opacity", "base", "a");
            }
            None if through < 1.0 => {
                o.line(format_args!("float inputs:opacity = {}", num(through)));
            }
            None => {}
        }
        if m.ior != 1.5 || m.transmission > 0.0 {
            o.line(format_args!("float inputs:ior = {}", num(m.ior)));
        }
        if m.finish.coat > 0.0 {
            let (coat, rough) = (m.finish.coat, m.finish.coat_roughness);
            o.line(format_args!("float inputs:clearcoat = {}", num(coat)));
            o.line(format_args!(
                "float inputs:clearcoatRoughness = {}",
                num(rough)
            ));
        }
        o.line("token outputs:surface");
        o.end();
        if painted {
            o.def("Shader", "paint", &[]);
            o.line("uniform token info:id = \"UsdPrimvarReader_float3\"");
            o.line("string inputs:varname = \"displayColor\"");
            o.line("float3 outputs:result");
            o.end();
        }
        if !slots.is_empty() {
            o.def("Shader", "uv", &[]);
            o.line("uniform token info:id = \"UsdPrimvarReader_float2\"");
            o.line("string inputs:varname = \"st\"");
            o.line("float2 outputs:result");
            o.end();
            if placed {
                let (shift, turn, by) = m.place.to_bottom();
                o.def("Shader", "place", &[]);
                o.line("uniform token info:id = \"UsdTransform2d\"");
                o.line(format_args!(
                    "float2 inputs:in.connect = <{path}/uv.outputs:result>"
                ));
                o.line(format_args!("float2 inputs:scale = {}", tuple(&by)));
                let turn = num(turn.to_degrees());
                o.line(format_args!("float inputs:rotation = {turn}"));
                o.line(format_args!(
                    "float2 inputs:translation = {}",
                    tuple(&shift)
                ));
                for (attribute, keys) in &moving {
                    o.timed(attribute, keys);
                }
                o.line("float2 outputs:result");
                o.end();
            }
        }
        for (name, i, scale, bias, space) in slots {
            o.def("Shader", name, &[]);
            o.line("uniform token info:id = \"UsdUVTexture\"");
            o.line(format_args!("asset inputs:file = @./{}@", images[i]));
            o.line(format_args!("token inputs:sourceColorSpace = \"{space}\""));
            o.line(format_args!("float4 inputs:scale = {scale}"));
            if let Some((_, keys)) = tint.iter().find(|t| t.0 == name) {
                o.timed("float4 inputs:scale", keys);
            }
            o.line(format_args!("float4 inputs:bias = {bias}"));
            let from = if placed { "place" } else { "uv" };
            o.line(format_args!(
                "float2 inputs:st.connect = <{path}/{from}.outputs:result>"
            ));
            for w in ["wrapS", "wrapT"] {
                o.line(format_args!("token inputs:{w} = \"repeat\""));
            }
            o.line("float3 outputs:rgb");
            for c in ["r", "g", "b", "a"] {
                o.line(format_args!("float outputs:{c}"));
            }
            o.end();
        }
        o.end();
    }
}
