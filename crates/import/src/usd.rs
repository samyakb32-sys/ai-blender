//! USD reader (`.usda`, `.usdc`, `.usd`, `.usdz`), over the pure-Rust
//! [openusd](https://crates.io/crates/openusd): layers, references, payloads and variants
//! are composed as USD says, and every file they name comes through the caller's loader, so
//! nothing outside the asset root is read.
//!
//! Read: polygons with holes left out, UVs and `displayColor`, `UsdPreviewSurface` with its
//! textures, material subsets, any stack of transforms and its animation, point instancers,
//! the simple shapes, cameras, lights, skeletons with their animation, blend shapes, and
//! meshes whose points are given over time.

use crate::document::*;
use crate::gltf::Loader;
use crate::shade::Corners;
use crate::{image, unit_matrix};
use engine3d_geometry::{Face, Mesh};
use glam::{DMat4, DQuat, DVec3};
use openusd::vt::Value;
use openusd::{ar, gf, sdf, usd, usdz};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Most prims read, instances counted each time.
const MOST_PRIMS: usize = 200_000;
/// Most samples read of one animated transform or mesh.
const MOST_SAMPLES: usize = 10_000;
/// Most points over all times of the moving meshes.
const MOST_MOVED: usize = 50_000_000;
/// Files a stage may be made of.
const MOST_FILES: usize = 2_000;

/// The files met so far, by their path under the asset root; `None` for one that is not
/// there. What is asked for and not here is written down, and the caller fetches it.
#[derive(Default)]
struct Shelf {
    files: HashMap<String, Option<Arc<Vec<u8>>>>,
    wanted: BTreeSet<String>,
    /// Layers that could not be had, and why.
    lost: Vec<String>,
}

#[derive(Clone)]
struct Files(Arc<Mutex<Shelf>>);

impl Files {
    fn shelf(&self) -> std::sync::MutexGuard<'_, Shelf> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, path: &str) -> Option<Arc<Vec<u8>>> {
        let mut shelf = self.shelf();
        match shelf.files.get(path) {
            Some(found) => found.clone(),
            None => {
                shelf.wanted.insert(path.to_owned());
                None
            }
        }
    }
}

/// `a/./b/../c` as `a/c`. A path that climbs out keeps its `..`, which the loader refuses.
fn tidy(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split(['/', '\\']) {
        match p {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

impl ar::Resolver for Files {
    fn create_identifier(&self, path: &str, anchor: Option<&ar::ResolvedPath>) -> String {
        // Beside the file that asks, or beside the package it is in.
        let base = anchor.map(|a| {
            let a = a.to_string_lossy();
            let outer = ar::split_package_relative_path_outer(&a);
            outer.map_or_else(|| a.into_owned(), |(package, _)| package)
        });
        let dir = base
            .as_deref()
            .and_then(|b| b.rsplit_once('/'))
            .map(|b| b.0);
        match dir {
            Some(dir) => tidy(&format!("{dir}/{path}")),
            None => tidy(path),
        }
    }

    fn resolve(&self, path: &str) -> Option<ar::ResolvedPath> {
        let found = match ar::split_package_relative_path_outer(path) {
            Some((package, inner)) => {
                let package = tidy(&package);
                self.get(&package)?;
                usdz::package_contains(self, &package, &inner)
                    .then(|| ar::join_package_relative_path(&package, &inner))
            }
            None => {
                let path = tidy(path);
                self.get(&path).map(|_| path)
            }
        };
        found.map(|p| ar::ResolvedPath::new(PathBuf::from(p)))
    }

    fn resolve_for_new_asset(&self, _: &str) -> Option<ar::ResolvedPath> {
        None
    }

    fn open_asset(&self, path: &ar::ResolvedPath) -> io::Result<Box<dyn ar::Asset>> {
        let path = path.to_string_lossy();
        let bytes = match ar::split_package_relative_path_outer(&path) {
            Some((package, inner)) => usdz::package_entry(self, &package, &inner)
                .map_err(|e| io::Error::other(e.to_string()))?
                .as_ref()
                .to_vec(),
            None => {
                let bytes = self.get(&path).ok_or(io::ErrorKind::NotFound)?;
                bytes.to_vec()
            }
        };
        Ok(Box::new(io::Cursor::new(bytes)))
    }

    fn modification_timestamp(
        &self,
        _: &str,
        _: &ar::ResolvedPath,
    ) -> Option<std::time::SystemTime> {
        None
    }
}

/// `name` is the file's own, for its kind and for what lies beside it.
pub fn parse(bytes: &[u8], name: &str, load: Loader) -> Result<Document, String> {
    let kind = if bytes.starts_with(b"PK\x03\x04") {
        "usdz"
    } else if bytes.starts_with(b"PXR-USDC") {
        "usdc"
    } else if bytes.starts_with(b"#usda") {
        "usda"
    } else {
        return Err("neither USD text, USD binary nor a USD package".into());
    };
    let stem = name.rsplit(['/', '\\']).next().unwrap_or("");
    let stem = stem.rsplit_once('.').map_or(stem, |s| s.0);
    let main = format!("{}.{kind}", if stem.is_empty() { "scene" } else { stem });
    let files = Files(Arc::new(Mutex::new(Shelf::default())));
    let kept = Some(Arc::new(bytes.to_vec()));
    files.shelf().files.insert(main.clone(), kept);
    // The stage asks for files as it is put together, but cannot wait for them: open it
    // until it asks for nothing new.
    loop {
        let made = usd::Stage::builder().resolver(files.clone()).open(&main);
        let read = made
            .map_err(|e| e.to_string())
            .and_then(|stage| Reader::new(&stage, &files).read());
        let wanted = std::mem::take(&mut files.shelf().wanted);
        if wanted.is_empty() {
            let lost = std::mem::take(&mut files.shelf().lost);
            return read.map(|mut doc| {
                if !lost.is_empty() {
                    let some = lost.iter().take(8).cloned().collect::<Vec<_>>();
                    let n = lost.len();
                    let s = format!("{n} file(s) it is made of not read: {}", some.join(", "));
                    doc.warnings.push(s);
                }
                doc
            });
        }
        if files.shelf().files.len() + wanted.len() > MOST_FILES {
            return Err(format!("made of more than {MOST_FILES} files"));
        }
        for path in wanted {
            let got = if path.split('/').any(|p| p == "..") {
                Err("outside the asset root".to_owned())
            } else {
                load(&path)
            };
            let mut shelf = files.shelf();
            if let Err(why) = &got {
                let kind = path.rsplit('.').next().unwrap_or("");
                if kind.starts_with("usd") {
                    shelf.lost.push(format!("'{path}' ({why})"));
                }
            }
            shelf.files.insert(path, got.ok().map(Arc::new));
        }
    }
}

/// Any value made of numbers, one after the other. Quaternions as x, y, z, w.
fn numbers(v: &Value) -> Vec<f64> {
    macro_rules! each {
        ($v:expr, $n:literal, $t:ty) => {
            $v.iter()
                .flat_map(|x| <[$t; $n]>::from(*x).map(|x| f64::from(x)))
                .collect()
        };
    }
    macro_rules! quats {
        ($v:expr) => {
            $v.iter()
                .flat_map(|q| [q.x, q.y, q.z, q.w].map(|x| f64::from(x)))
                .collect()
        };
    }
    match v {
        Value::Bool(x) => vec![f64::from(u8::from(*x))],
        Value::Uchar(x) => vec![f64::from(*x)],
        Value::Int(x) => vec![f64::from(*x)],
        Value::Uint(x) => vec![f64::from(*x)],
        Value::Int64(x) => vec![*x as f64],
        Value::Uint64(x) => vec![*x as f64],
        Value::Half(x) => vec![f64::from(*x)],
        Value::Float(x) => vec![f64::from(*x)],
        Value::Double(x) => vec![*x],
        Value::IntVec(x) => x.iter().map(|x| f64::from(*x)).collect(),
        Value::UintVec(x) => x.iter().map(|x| f64::from(*x)).collect(),
        Value::HalfVec(x) => x.iter().map(|x| f64::from(*x)).collect(),
        Value::FloatVec(x) => x.iter().map(|x| f64::from(*x)).collect(),
        Value::DoubleVec(x) => x.clone(),
        Value::Vec2h(x) => each!([*x], 2, gf::f16),
        Value::Vec2f(x) => each!([*x], 2, f32),
        Value::Vec2d(x) => each!([*x], 2, f64),
        Value::Vec2hVec(x) => each!(x, 2, gf::f16),
        Value::Vec2fVec(x) => each!(x, 2, f32),
        Value::Vec2dVec(x) => each!(x, 2, f64),
        Value::Vec3h(x) => each!([*x], 3, gf::f16),
        Value::Vec3f(x) => each!([*x], 3, f32),
        Value::Vec3d(x) => each!([*x], 3, f64),
        Value::Vec3hVec(x) => each!(x, 3, gf::f16),
        Value::Vec3fVec(x) => each!(x, 3, f32),
        Value::Vec3dVec(x) => each!(x, 3, f64),
        Value::Vec4h(x) => each!([*x], 4, gf::f16),
        Value::Vec4f(x) => each!([*x], 4, f32),
        Value::Vec4d(x) => each!([*x], 4, f64),
        Value::Vec4hVec(x) => each!(x, 4, gf::f16),
        Value::Vec4fVec(x) => each!(x, 4, f32),
        Value::Vec4dVec(x) => each!(x, 4, f64),
        Value::Quath(x) => quats!([*x]),
        Value::Quatf(x) => quats!([*x]),
        Value::Quatd(x) => quats!([*x]),
        Value::QuathVec(x) => quats!(x),
        Value::QuatfVec(x) => quats!(x),
        Value::QuatdVec(x) => quats!(x),
        Value::Matrix4d(x) => x.0.to_vec(),
        Value::Matrix4dVec(x) => x.iter().flat_map(|m| m.0).collect(),
        _ => Vec::new(),
    }
}

/// The last part of a prim's path.
fn title(p: &usd::Prim) -> &str {
    p.path().name().unwrap_or("")
}

fn triples(v: &[f64]) -> impl Iterator<Item = [f64; 3]> + '_ {
    v.chunks_exact(3).map(|c| [c[0], c[1], c[2]])
}

fn words(v: &Value) -> Vec<String> {
    match v {
        Value::TokenVec(x) => x.iter().map(|t| t.as_str().to_owned()).collect(),
        Value::StringVec(x) => x.clone(),
        _ => Vec::new(),
    }
}

/// What a prim takes from the ones above it.
#[derive(Clone, Default)]
struct Inherited {
    material: Option<sdf::Path>,
    skeleton: Option<sdf::Path>,
    animation: Option<sdf::Path>,
}

/// A skeleton as read: its skin's joints, and where they stood when bound.
struct Bones {
    names: Vec<String>,
    nodes: Vec<usize>,
    bind: Vec<DMat4>,
}

struct Skinned {
    node: usize,
    mesh: usize,
    skeleton: sdf::Path,
    /// The mesh's own order of joints, if it has one.
    order: Vec<String>,
    geometry: DMat4,
}

struct Reader<'a> {
    /// Whether this engine wrote the file.
    ours: bool,
    stage: &'a usd::Stage,
    files: &'a Files,
    doc: Document,
    /// From the file's frame to ours.
    unit: DMat4,
    metres: f64,
    /// Time codes per second.
    rate: f64,
    meshes: HashMap<(String, Option<String>), Option<usize>>,
    materials: HashMap<String, Option<usize>>,
    images: HashMap<String, Option<usize>>,
    bones: BTreeMap<String, Bones>,
    skinned: Vec<Skinned>,
    channels: Vec<GChannel>,
    /// Shapes moved by a skeleton's animation: node, animation, the mesh's shape names.
    shaped: Vec<(usize, sdf::Path, Vec<String>)>,
    /// Meshes by what is in them.
    marks: HashMap<u128, usize>,
    /// Nodes by the path of their prim.
    at: HashMap<String, usize>,
    /// Nodes of cameras and lights, and the one hung below each to look the right way.
    turned: Vec<(usize, usize)>,
    smooth: usize,
    hidden: usize,
    moved: usize,
}

type Got<T> = Result<T, String>;

impl<'a> Reader<'a> {
    fn new(stage: &'a usd::Stage, files: &'a Files) -> Self {
        let number = |field: &str| {
            let v = stage.stage_metadata(field).ok().flatten();
            v.and_then(|v| numbers(&v).first().copied())
        };
        let metres = number("metersPerUnit").filter(|m| *m > 0.0 && m.is_finite());
        let metres = metres.unwrap_or(0.01);
        let up = stage.stage_metadata("upAxis").ok().flatten();
        let z_up = up.as_ref().and_then(Value::as_str) == Some("Z");
        let rate = stage.time_codes_per_second();
        Reader {
            stage,
            files,
            doc: Document::default(),
            unit: unit_matrix(metres, z_up),
            metres,
            rate: if rate > 0.0 && rate.is_finite() {
                rate
            } else {
                24.0
            },
            meshes: HashMap::new(),
            materials: HashMap::new(),
            images: HashMap::new(),
            bones: BTreeMap::new(),
            skinned: Vec::new(),
            channels: Vec::new(),
            shaped: Vec::new(),
            turned: Vec::new(),
            ours: false,
            at: HashMap::new(),
            marks: HashMap::new(),
            smooth: 0,
            hidden: 0,
            moved: 0,
        }
    }

    fn prim(&self, path: &sdf::Path) -> Option<usd::Prim> {
        self.stage.prim(path.clone()).ok()
    }

    /// The value at rest: the default, else the first sample.
    fn rest(&self, attr: &usd::Attribute) -> Option<Value> {
        let plain = attr.get::<Value>().ok().flatten();
        plain.or_else(|| {
            let first = *attr.time_sample_times().ok()?.first()?;
            self.at(attr, first)
        })
    }

    fn at(&self, attr: &usd::Attribute, time: f64) -> Option<Value> {
        let time = usd::TimeCode::new(time);
        attr.get_at::<Value>(Some(time)).ok().flatten()
    }

    fn list(&self, prim: &usd::Prim, name: &str) -> Vec<f64> {
        let v = self.rest(&prim.attribute(name));
        v.map_or(Vec::new(), |v| numbers(&v))
    }

    fn number(&self, prim: &usd::Prim, name: &str) -> Option<f64> {
        let v = self.list(prim, name).first().copied();
        v.filter(|v| v.is_finite())
    }

    fn word(&self, prim: &usd::Prim, name: &str) -> Option<String> {
        let v = self.rest(&prim.attribute(name))?;
        v.as_str().map(str::to_owned)
    }

    fn target(&self, prim: &usd::Prim, name: &str) -> Option<sdf::Path> {
        prim.relationship(name).targets().ok()?.into_iter().next()
    }

    fn read(mut self) -> Got<Document> {
        let roots = self.stage.prim("/").map_err(|e| e.to_string())?;
        let first = roots
            .filtered_children(usd::PrimPredicate::DEFAULT_PROXIES)
            .map_err(|e| e.to_string())?;
        // What this engine wrote hangs from one prim more than the scene had.
        let ours = self.stage.stage_metadata("documentation").ok().flatten();
        let ours = ours.as_ref().and_then(Value::as_str);
        let ours = ours.is_some_and(|d| d.starts_with(crate::WRITTEN_BY));
        self.ours = ours;
        let mut stack: Vec<(usd::Prim, Option<usize>, Inherited)> = Vec::new();
        for p in first.into_iter().rev() {
            if ours && title(&p) == "World" {
                let inner = p.filtered_children(usd::PrimPredicate::DEFAULT_PROXIES);
                let inner = inner.map_err(|e| e.to_string())?;
                stack.extend(
                    inner
                        .into_iter()
                        .rev()
                        .map(|c| (c, None, Inherited::default())),
                );
            } else {
                stack.push((p, None, Inherited::default()));
            }
        }
        let mut count = 0;
        while let Some((prim, parent, from)) = stack.pop() {
            count += 1;
            if count > MOST_PRIMS {
                return Err(format!("holds more than {MOST_PRIMS} objects"));
            }
            self.visit(&prim, parent, from, &mut stack)?;
        }
        self.skins();
        self.shape_tracks();
        self.untwist();
        self.prune();
        for m in &mut self.doc.materials {
            m.textures.retain(|t| t.0 != PAINTED);
        }
        if !self.channels.is_empty() {
            self.doc.animations.push(GAnimation {
                channels: std::mem::take(&mut self.channels),
                ..GAnimation::default()
            });
        }
        if self.smooth > 0 {
            self.doc.warnings.push(format!(
                "{} mesh(es) are meant to be smoothed by subdivision; they come as they are: \
                 mesh.modify with subdivide does it",
                self.smooth
            ));
        }
        if self.hidden > 0 {
            self.doc
                .warnings
                .push(format!("{} hidden object(s) left out", self.hidden));
        }
        let problems = self.stage.composition_errors();
        if !problems.is_empty() {
            self.doc.warnings.push(format!(
                "{} reference(s) in the file lead nowhere",
                problems.len()
            ));
        }
        Ok(self.doc)
    }

    fn node(&mut self, prim: &usd::Prim, parent: Option<usize>) -> usize {
        let shown = prim.metadata::<Value>("displayName").ok().flatten();
        let shown = shown.as_ref().and_then(Value::as_str);
        let name = shown.filter(|s| !s.is_empty()).unwrap_or(title(prim));
        self.add(name.to_owned(), parent, DMat4::IDENTITY)
    }

    fn add(&mut self, name: String, parent: Option<usize>, local: DMat4) -> usize {
        let i = self.doc.nodes.len();
        let mut node = GNode {
            name: Some(name),
            ..Default::default()
        };
        place(&mut node, &local);
        self.doc.nodes.push(node);
        match parent {
            Some(p) => self.doc.nodes[p].children.push(i),
            None => self.doc.roots.push(i),
        }
        i
    }

    /// A matrix of the file as one of ours.
    fn ours(&self, m: DMat4) -> DMat4 {
        self.unit * m * self.unit.inverse()
    }

    fn visit(
        &mut self,
        prim: &usd::Prim,
        parent: Option<usize>,
        mut from: Inherited,
        stack: &mut Vec<(usd::Prim, Option<usize>, Inherited)>,
    ) -> Got<()> {
        let kind = prim.type_name().ok().flatten();
        let kind = kind.as_ref().map_or("", |t| t.as_str()).to_owned();
        if matches!(
            &*kind,
            "Material" | "Shader" | "NodeGraph" | "GeomSubset" | "SkelAnimation" | "BlendShape"
        ) {
            return Ok(());
        }
        if self.word(prim, "visibility").as_deref() == Some("invisible") {
            self.hidden += 1;
            return Ok(());
        }
        if matches!(
            self.word(prim, "purpose").as_deref(),
            Some("proxy" | "guide")
        ) {
            return Ok(());
        }
        if let Some(m) = self.target(prim, "material:binding") {
            from.material = Some(m);
        }
        if let Some(s) = self.target(prim, "skel:skeleton") {
            from.skeleton = Some(s);
        }
        if let Some(a) = self.target(prim, "skel:animationSource") {
            from.animation = Some(a);
        }
        if kind == "Skeleton" && self.known_bones(prim) {
            return Ok(());
        }
        let id = self.node(prim, parent);
        self.at.insert(prim.path().as_str().to_owned(), id);
        self.transform(prim, id);
        match &*kind {
            "Mesh" => {
                let mesh = self.mesh(prim, from.material.as_ref())?;
                self.doc.nodes[id].mesh = mesh;
                if let Some(mesh) = mesh {
                    self.bind(prim, id, mesh, &from);
                }
            }
            "Cube" | "Sphere" | "Cylinder" | "Cone" | "Capsule" | "Plane" => {
                let key = (
                    prim.path().as_str().to_owned(),
                    from.material.as_ref().map(|m| m.as_str().to_owned()),
                );
                if let Some(found) = self.meshes.get(&key) {
                    self.doc.nodes[id].mesh = *found;
                    return Ok(());
                }
                self.meshes.insert(key, Some(self.doc.meshes.len()));
                let made = self.simple(prim, &kind);
                let material = from.material.as_ref().and_then(|m| self.material(m));
                let made = made.transformed(&self.unit);
                self.doc.meshes.push(GMesh {
                    name: Some(title(prim).to_owned()),
                    shapes: Vec::new(),
                    primitives: vec![GPrim {
                        mesh: made,
                        material,
                        by_tag: Vec::new(),
                        normals: Vec::new(),
                        skin_weights: None,
                        shapes: Vec::new(),
                        moves: Vec::new(),
                    }],
                });
                self.doc.nodes[id].mesh = Some(self.doc.meshes.len() - 1);
            }
            "Camera" => self.camera(prim, id),
            "DistantLight" | "SphereLight" | "RectLight" | "DiskLight" | "CylinderLight" => {
                self.light(prim, &kind, id)
            }
            "DomeLight" | "DomeLight_1" => self.doc.warnings.push(format!(
                "'{}' lights from all around; left out: set `environment` of the render",
                title(prim)
            )),
            "Skeleton" => self.skeleton(prim, id, &from),
            "PointInstancer" => return self.instances(prim, id, &from, stack),
            "BasisCurves" | "NurbsCurves" | "NurbsPatch" | "Points" | "Volume" | "TetMesh"
            | "HermiteCurves" => self.doc.warnings.push(format!(
                "'{}' is of kind {kind}, which cannot be read; left out",
                title(prim)
            )),
            _ => {}
        }
        let below = prim.filtered_children(usd::PrimPredicate::DEFAULT_PROXIES);
        let below = below.map_err(|e| e.to_string())?;
        for c in below.into_iter().rev() {
            stack.push((c, Some(id), from.clone()));
        }
        Ok(())
    }

    /// One matrix of the ordered stack of transforms, at a time.
    fn local(&self, prim: &usd::Prim, order: &[String], time: Option<f64>) -> DMat4 {
        let mut out = DMat4::IDENTITY;
        for op in order {
            if op == "!resetXformStack!" {
                out = DMat4::IDENTITY;
                continue;
            }
            let (name, back) = match op.strip_prefix("!invert!") {
                Some(n) => (n, true),
                None => (&**op, false),
            };
            let attr = prim.attribute(name);
            let v = match time {
                Some(t) => self.at(&attr, t),
                None => self.rest(&attr),
            };
            let v = v.map_or(Vec::new(), |v| numbers(&v));
            if v.is_empty() || v.iter().any(|x| !x.is_finite()) {
                continue;
            }
            let kind = name.split(':').nth(1).unwrap_or("");
            let one = |k: usize| v.get(k).copied().unwrap_or(0.0);
            let turn = |axes: &str| {
                let mut m = DMat4::IDENTITY;
                for a in axes.chars() {
                    let k = "XYZ".find(a).unwrap_or(0);
                    let by = if axes.len() == 1 { one(0) } else { one(k) };
                    let axis = DVec3::AXES[k];
                    m = DMat4::from_axis_angle(axis, by.to_radians()) * m;
                }
                m
            };
            let m = match kind {
                "translate" => DMat4::from_translation(DVec3::new(one(0), one(1), one(2))),
                "translateX" => DMat4::from_translation(DVec3::X * one(0)),
                "translateY" => DMat4::from_translation(DVec3::Y * one(0)),
                "translateZ" => DMat4::from_translation(DVec3::Z * one(0)),
                "scale" => DMat4::from_scale(DVec3::new(one(0), one(1), one(2))),
                "scaleX" => DMat4::from_scale(DVec3::new(one(0), 1.0, 1.0)),
                "scaleY" => DMat4::from_scale(DVec3::new(1.0, one(0), 1.0)),
                "scaleZ" => DMat4::from_scale(DVec3::new(1.0, 1.0, one(0))),
                "orient" => {
                    let q = DQuat::from_xyzw(one(0), one(1), one(2), one(3));
                    if q.length_squared() < 1e-12 {
                        continue;
                    }
                    DMat4::from_quat(q.normalize())
                }
                "transform" if v.len() == 16 => DMat4::from_cols_slice(&v),
                k => match k.strip_prefix("rotate") {
                    Some(axes) => turn(axes),
                    None => continue,
                },
            };
            out *= if back { m.inverse() } else { m };
        }
        out
    }

    fn transform(&mut self, prim: &usd::Prim, id: usize) {
        let order = self.rest(&prim.attribute("xformOpOrder"));
        let order = order.map_or(Vec::new(), |v| words(&v));
        if order.is_empty() {
            return;
        }
        let rest = self.ours(self.local(prim, &order, None));
        place(&mut self.doc.nodes[id], &rest);
        let mut times = BTreeSet::new();
        for op in &order {
            let name = op.strip_prefix("!invert!").unwrap_or(op);
            let all = prim.attribute(name).time_sample_times();
            times.extend(all.unwrap_or_default().iter().map(|t| Code(*t)));
        }
        if times.len() < 2 {
            return;
        }
        // Angles do not turn along the short way that rotations do: look at every frame.
        let turns = order.iter().any(|o| o.contains(":rotate"));
        let mut times: Vec<f64> = times.into_iter().map(|t| t.0).collect();
        if turns {
            times = dense(&times);
        }
        times.truncate(MOST_SAMPLES);
        let at = |t: &f64| (*t, self.ours(self.local(prim, &order, Some(*t))));
        let keys: Vec<(f64, DMat4)> = times.iter().map(at).collect();
        self.tracks(id, &keys);
    }

    /// Channels for the parts of a matrix over time that change. What does not is where the
    /// node stands.
    fn tracks(&mut self, id: usize, keys: &[(f64, DMat4)]) {
        let parts: Vec<(DVec3, DQuat, DVec3)> = keys.iter().map(|k| parts(&k.1)).collect();
        let times: Vec<f64> = keys.iter().map(|k| k.0 / self.rate).collect();
        let Some(first) = parts.first().copied() else {
            return;
        };
        let mut push = |path: GPath, values: Vec<Vec<f64>>| {
            self.channels.push(GChannel {
                node: id,
                path,
                step: false,
                times: times.clone(),
                values,
            })
        };
        let size = 1.0 + first.0.length();
        let node = &mut self.doc.nodes[id];
        if parts.iter().any(|p| (p.0 - first.0).length() > 1e-6 * size) {
            let v = parts.iter().map(|p| p.0.to_array().to_vec());
            push(GPath::Translation, v.collect());
        } else {
            node.translation = first.0.to_array();
        }
        if parts.iter().any(|p| p.1.dot(first.1).abs() < 1.0 - 1e-9) {
            let v = parts.iter().map(|p| p.1.to_array().to_vec());
            push(GPath::Rotation, v.collect());
        } else {
            node.rotation = first.1.to_array();
        }
        if parts.iter().any(|p| (p.2 - first.2).length() > 1e-5) {
            let v = parts.iter().map(|p| p.2.to_array().to_vec());
            push(GPath::Scale, v.collect());
        } else {
            node.scale = first.2.to_array();
        }
    }

    /// Cameras and lights look along -Z of the file's frame; where ours is another, they
    /// hang below their node, turned.
    fn aimed(&mut self, id: usize) -> usize {
        let turn = DQuat::from_mat4(&unit_matrix(
            1.0,
            self.unit.y_axis.y.abs() < 1e-9 * self.metres,
        ));
        if turn.is_near_identity() {
            return id;
        }
        let name = self.doc.nodes[id].name.clone().unwrap_or_default();
        let on = self.add(name, Some(id), DMat4::from_quat(turn));
        self.turned.push((id, on));
        on
    }

    /// Views that were hung below their node turn the node itself, if it holds nothing else.
    fn untwist(&mut self) {
        for (id, on) in std::mem::take(&mut self.turned) {
            if self.doc.nodes[id].children != [on] {
                continue;
            }
            let view = self.doc.nodes[on].clone();
            let turn = DQuat::from_array(view.rotation);
            let node = &mut self.doc.nodes[id];
            node.children.clear();
            (node.camera, node.light) = (view.camera, view.light);
            node.rotation = (DQuat::from_array(node.rotation) * turn).to_array();
            for c in &mut self.channels {
                if c.node == id && c.path == GPath::Rotation {
                    for v in &mut c.values {
                        *v = (DQuat::from_slice(v) * turn).to_array().to_vec();
                    }
                }
            }
        }
    }

    fn camera(&mut self, prim: &usd::Prim, id: usize) {
        let flat = self.word(prim, "projection").as_deref() == Some("orthographic");
        let long = self.number(prim, "focalLength").unwrap_or(50.0);
        let high = self.number(prim, "verticalAperture").unwrap_or(15.2908);
        let clip = self.list(prim, "clippingRange");
        let clip = if clip.len() == 2 {
            clip
        } else {
            vec![1.0, 1e6]
        };
        let near = (clip[0] * self.metres).max(1e-4);
        let camera = GCamera {
            name: self.doc.nodes[id].name.clone(),
            fov_y_deg: 2.0 * (high / (2.0 * long.max(1e-6))).atan().to_degrees(),
            // In tenths of the unit of the file.
            ortho_height: flat.then_some(high * 0.1 * self.metres),
            shift: ["horizontalApertureOffset", "verticalApertureOffset"]
                .map(|name| self.number(prim, name).unwrap_or(0.0) / high.max(1e-6)),
            near,
            far: (clip[1] * self.metres).max(near * 2.0),
        };
        self.doc.cameras.push(camera);
        let on = self.aimed(id);
        self.doc.nodes[on].camera = Some(self.doc.cameras.len() - 1);
    }

    fn light(&mut self, prim: &usd::Prim, kind: &str, id: usize) {
        let input = |name: &str| {
            let v = self.list(prim, &format!("inputs:{name}"));
            if v.is_empty() {
                self.list(prim, name)
            } else {
                v
            }
        };
        let one = |name: &str, or: f64| {
            let v = input(name).first().copied();
            v.filter(|v| v.is_finite()).unwrap_or(or)
        };
        let even = one("normalize", 0.0) != 0.0;
        let strength = if kind == "DistantLight" {
            50_000.0
        } else {
            1.0
        };
        let strength = one("intensity", strength) * 2f64.powf(one("exposure", 0.0));
        let m = self.metres;
        let pi = std::f64::consts::PI;
        let radius = one("radius", 0.5) * m;
        let (area, shape) = match kind {
            "RectLight" => {
                let (w, h) = (one("width", 1.0) * m, one("height", 1.0) * m);
                (w * h, [w, h])
            }
            // A square of the same area.
            "DiskLight" => {
                let side = radius * pi.sqrt();
                (pi * radius * radius, [side, side])
            }
            "CylinderLight" => (2.0 * pi * radius * one("length", 1.0) * m, [0.0; 2]),
            _ => (4.0 * pi * radius * radius, [0.0; 2]),
        };
        // Candela per square metre, so lumens are pi times the area; "normalize" takes the
        // area out.
        let lumens = pi * strength * if even { 1.0 } else { area };
        let cone = one("shaping:cone:angle", 180.0);
        let kind = match kind {
            "DistantLight" => {
                let half = (one("angle", 0.53) * 0.5).to_radians();
                let seen = pi * half.sin().powi(2);
                GLightKind::Directional {
                    lux: strength * if even { 1.0 } else { seen },
                }
            }
            "RectLight" | "DiskLight" => GLightKind::Area {
                lumens,
                size: shape.map(|s| s.max(1e-3)),
            },
            _ if cone < 90.0 => GLightKind::Spot {
                lumens,
                angle_deg: cone * 2.0,
                blend: one("shaping:cone:softness", 0.0),
            },
            _ => GLightKind::Point { lumens },
        };
        let color = input("color");
        let light = GLight {
            name: self.doc.nodes[id].name.clone(),
            color: if color.len() == 3 {
                [color[0], color[1], color[2]]
            } else {
                [1.0; 3]
            },
            range: None,
            radius: (radius > 0.0).then_some(radius),
            shadows: one("shadow:enable", 1.0) != 0.0,
            kind,
        };
        self.doc.lights.push(light);
        let on = self.aimed(id);
        self.doc.nodes[on].light = Some(self.doc.lights.len() - 1);
    }

    fn simple(&self, prim: &usd::Prim, kind: &str) -> Mesh {
        let one = |n: &str, or: f64| self.number(prim, n).unwrap_or(or).abs().max(1e-9);
        let (r, h) = (one("radius", 1.0), one("height", 2.0));
        let mesh = match kind {
            "Cube" => return Mesh::cuboid([one("size", 2.0); 3]),
            "Sphere" => return Mesh::uv_sphere(r, 48, 24),
            "Plane" => {
                let size = [one("width", 2.0), one("length", 2.0)];
                Mesh::plane(size, 1)
            }
            "Cone" => Mesh::frustum(r, 0.0, h, 48, 1),
            "Capsule" => {
                let (r, h) = (one("radius", 0.5), one("height", 1.0));
                let mut m = Mesh::uv_sphere(r, 48, 24);
                for p in &mut m.positions {
                    p[1] += h * 0.5 * if p[1] > 1e-9 { 1.0 } else { -1.0 };
                }
                m
            }
            _ => Mesh::cylinder(r, h, 48),
        };
        // Ours stand along Y; theirs along Z unless they say so.
        let turn = match self.word(prim, "axis").as_deref() {
            Some("X") => DMat4::from_rotation_z(-std::f64::consts::FRAC_PI_2),
            Some("Y") => return mesh,
            _ => DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2),
        };
        mesh.transformed(&turn)
    }

    fn mesh(&mut self, prim: &usd::Prim, material: Option<&sdf::Path>) -> Got<Option<usize>> {
        let key = (
            prim.path().as_str().to_owned(),
            material.map(|m| m.as_str().to_owned()),
        );
        if let Some(found) = self.meshes.get(&key) {
            return Ok(*found);
        }
        let made = self.new_mesh(prim, material)?;
        // Other programs draw both sides whatever the file says, so only ours is believed.
        if let Some(m) = made.as_ref().filter(|_| self.ours) {
            let both = self.rest(&prim.attribute("doubleSided"));
            let both = matches!(both, Some(Value::Bool(true)));
            for i in m.primitives.iter().filter_map(|p| p.material) {
                self.doc.materials[i].double_sided = both;
            }
        }
        // The same thing referred to from many places is one mesh.
        let index = made.map(|m| {
            let mark = fingerprint(&m);
            *self.marks.entry(mark).or_insert_with(|| {
                self.doc.meshes.push(m);
                self.doc.meshes.len() - 1
            })
        });
        self.meshes.insert(key, index);
        Ok(index)
    }

    fn new_mesh(&mut self, prim: &usd::Prim, material: Option<&sdf::Path>) -> Got<Option<GMesh>> {
        let own = self.own(prim, "mesh");
        let own = own.as_ref().and_then(Value::as_str);
        let name = own.unwrap_or(title(prim)).to_owned();
        let whole = |v: Vec<f64>| -> Vec<usize> { v.into_iter().map(|x| x as usize).collect() };
        let points = self.list(prim, "points");
        let points: Vec<DVec3> = triples(&points).map(DVec3::from_array).collect();
        let counts = whole(self.list(prim, "faceVertexCounts"));
        let indices = whole(self.list(prim, "faceVertexIndices"));
        if counts.is_empty() || points.is_empty() {
            return Ok(None);
        }
        let sum: usize = counts.iter().sum();
        if sum > indices.len() || indices.iter().any(|i| *i >= points.len()) {
            self.doc.warnings.push(format!(
                "mesh '{name}' names points it does not have; left out"
            ));
            return Ok(None);
        }
        if !matches!(
            self.word(prim, "subdivisionScheme").as_deref(),
            Some("none")
        ) {
            self.smooth += 1;
        }
        let holes: BTreeSet<usize> = whole(self.list(prim, "holeIndices")).into_iter().collect();
        let left = self.word(prim, "orientation").as_deref() == Some("leftHanded");
        let names = prim.attributes().unwrap_or_default();
        // The UVs: `st` if there is one, else the first that says it is.
        let uv = ["primvars:st", "primvars:UVMap", "primvars:st0"]
            .iter()
            .map(|n| prim.attribute(*n))
            .find(|a| self.rest(a).is_some())
            .or_else(|| {
                names.into_iter().find(|a| {
                    let kind = a.type_name().ok().flatten().map(|t| t.to_string());
                    a.name().starts_with("primvars:")
                        && kind.is_some_and(|k| k.starts_with("texCoord2"))
                })
            });
        let uv = uv.map(|a| self.primvar(prim, &a, 2));
        let paint = self.primvar(prim, &prim.attribute("primvars:displayColor"), 3);
        let ways = ["primvars:normals", "normals"]
            .iter()
            .map(|n| prim.attribute(*n))
            .find(|a| self.rest(a).is_some());
        let ways = ways.map(|a| self.primvar(prim, &a, 3));

        // Which material each face has.
        let own = material.and_then(|m| self.material(m));
        let mut coats: Vec<Option<usize>> = vec![own; counts.len()];
        let mut split = false;
        for c in prim.children().unwrap_or_default() {
            let kind = c.type_name().ok().flatten();
            let family = self.word(&c, "familyName");
            if kind.as_ref().map(|k| k.as_str()) != Some("GeomSubset")
                || family.is_some_and(|f| f != "materialBind")
            {
                continue;
            }
            let Some(m) = self.target(&c, "material:binding") else {
                continue;
            };
            let m = self.material(&m);
            for f in whole(self.list(&c, "indices")) {
                if let Some(coat) = coats.get_mut(f) {
                    *coat = m;
                    split = true;
                }
            }
        }
        let mut order: Vec<Option<usize>> = Vec::new();
        if split {
            for c in &coats {
                if !order.contains(c) {
                    order.push(*c);
                }
            }
        } else {
            order.push(own);
        }

        // Skin weights, some for each point or the same for all.
        let skinning = |n: &str| {
            let a = prim.attribute(format!("primvars:skel:{n}"));
            let v = self.rest(&a).map_or(Vec::new(), |v| numbers(&v));
            let k = a.metadata::<Value>("elementSize").ok().flatten();
            let k = k.and_then(|k| numbers(&k).first().copied());
            let k = (k.unwrap_or(1.0) as usize).max(1);
            (v, k)
        };
        let (joints, each) = skinning("jointIndices");
        let (weights, _) = skinning("jointWeights");
        let bound = !joints.is_empty() && joints.len() == weights.len();
        let one_for_all = joints.len() == each;

        // Blend shapes.
        let shape_list = self.rest(&prim.attribute("skel:blendShapes"));
        let shape_list = shape_list.map_or(Vec::new(), |v| words(&v));
        let targets = prim.relationship("skel:blendShapeTargets").targets();
        let targets = targets.unwrap_or_default();
        let mut shapes: Vec<Vec<DVec3>> = Vec::new();
        for (path, _) in targets.iter().zip(&shape_list) {
            let mut by = vec![DVec3::ZERO; points.len()];
            if let Some(p) = self.prim(path) {
                let offsets = self.list(&p, "offsets");
                let at = whole(self.list(&p, "pointIndices"));
                for (k, o) in triples(&offsets).enumerate() {
                    let i = if at.is_empty() { Some(&k) } else { at.get(k) };
                    if let Some(slot) = i.and_then(|i| by.get_mut(*i)) {
                        *slot = DVec3::from_array(o);
                    }
                }
            }
            shapes.push(by);
        }
        if shapes.len() < shape_list.len() {
            self.doc
                .warnings
                .push(format!("mesh '{name}': some of its shapes are not there"));
        }

        // Points over time, while the faces stay.
        let places = prim.attribute("points");
        let mut times = places.time_sample_times().unwrap_or_default();
        let faces_too = prim.attribute("faceVertexIndices").num_time_samples();
        if times.len() > 1 && faces_too.unwrap_or(0) > 1 {
            self.doc.warnings.push(format!(
                "mesh '{name}' has other faces at other times; only its first shape is read"
            ));
            times.clear();
        }
        let mut moves: Vec<(f64, Vec<DVec3>)> = Vec::new();
        if times.len() > 1 {
            times.truncate(MOST_SAMPLES);
            self.moved += times.len() * points.len();
            if self.moved > MOST_MOVED {
                return Err(format!(
                    "its moving meshes hold more than {MOST_MOVED} points over time"
                ));
            }
            for t in times {
                let v = self.at(&places, t).map_or(Vec::new(), |v| numbers(&v));
                let v: Vec<DVec3> = triples(&v).map(DVec3::from_array).collect();
                if v.len() == points.len() {
                    moves.push((t / self.rate, v));
                }
            }
        }

        let turn = |p: &DVec3| self.unit.transform_vector3(*p).as_vec3().to_array();
        let weld = !bound && shapes.is_empty() && moves.is_empty();
        let mut out = GMesh {
            name: Some(name),
            shapes: shape_names(shape_list.iter().take(shapes.len()).map(|s| &**s))
                .into_iter()
                .map(|n| (n, 0.0))
                .collect(),
            primitives: Vec::new(),
        };
        for coat in order {
            let mut made = Mesh {
                positions: Vec::new(),
                faces: Vec::new(),
                colors: Vec::new(),
                smooth_deg: None,
            };
            let mut normals: Vec<Corners> = Vec::new();
            let mut kept: Vec<usize> = Vec::new();
            let mut index: HashMap<usize, u32> = HashMap::new();
            let mut seen: HashMap<[u64; 3], u32> = HashMap::new();
            let mut color: Vec<([f64; 3], f64)> = Vec::new();
            let mut corner = 0;
            for (f, n) in counts.iter().enumerate() {
                let first = corner;
                corner += n;
                if split && coats[f] != coat || holes.contains(&f) {
                    continue;
                }
                let (mut ids, mut uvs) = (Vec::new(), Vec::new());
                let mut own: Corners = Vec::new();
                for c in first..corner {
                    let c = if left { corner - 1 - (c - first) } else { c };
                    let v = indices[c];
                    let k = *index.entry(v).or_insert_with(|| {
                        let p = self.unit.transform_point3(points[v]);
                        let p = p.to_array().map(|x| if x == 0.0 { 0.0 } else { x });
                        let mut new = || {
                            made.positions.push(p);
                            kept.push(v);
                            kept.len() as u32 - 1
                        };
                        if weld {
                            *seen.entry(p.map(f64::to_bits)).or_insert_with(new)
                        } else {
                            new()
                        }
                    });
                    if let Some(p) = paint.at(v, f, c) {
                        color.resize(color.len().max(k as usize + 1), ([0.0; 3], 0.0));
                        let sum = &mut color[k as usize];
                        (0..3).for_each(|i| sum.0[i] += p[i]);
                        sum.1 += 1.0;
                    }
                    if ids.last() == Some(&k) {
                        continue;
                    }
                    ids.push(k);
                    if let Some(n) = ways.as_ref().and_then(|w| w.at(v, f, c)) {
                        own.push((k, [0, 1, 2].map(|i| n[i] as f32)));
                    }
                    if let Some(uv) = uv.as_ref().and_then(|u| u.at(v, f, c)) {
                        uvs.push([uv[0] as f32, 1.0 - uv[1] as f32]);
                    }
                }
                while ids.len() > 1 && ids.first() == ids.last() {
                    ids.pop();
                    uvs.pop();
                }
                if ids.len() >= 3 {
                    if uvs.len() != ids.len() {
                        uvs.clear();
                    }
                    made.faces.push(Face {
                        indices: ids,
                        uvs,
                        tag: None,
                    });
                    normals.push(own);
                }
            }
            if !color.is_empty() {
                color.resize(kept.len(), ([1.0; 3], 1.0));
                let mean = |(c, n): &([f64; 3], f64)| c.map(|c| (c / n.max(1.0)) as f32);
                made.colors = color.iter().map(mean).collect();
            }
            // With a material the colour is its business, unless the material asks for it.
            if coat.is_some() && !self.painted(coat) {
                made.colors.clear();
            }
            let skin_weights = bound.then(|| {
                let of = |v: &usize| -> Vec<(u32, f64)> {
                    let at = if one_for_all { 0 } else { v * each };
                    (at..at + each)
                        .filter_map(|i| Some((*joints.get(i)? as u32, *weights.get(i)?)))
                        .filter(|(_, w)| *w > 0.0)
                        .collect()
                };
                kept.iter().map(of).collect()
            });
            out.primitives.push(GPrim {
                mesh: made,
                material: coat,
                by_tag: Vec::new(),
                normals,
                skin_weights,
                shapes: shapes
                    .iter()
                    .map(|s| kept.iter().map(|v| turn(&s[*v])).collect())
                    .collect(),
                moves: moves
                    .iter()
                    .map(|(t, p)| {
                        let to = |v: &usize| {
                            let p = self.unit.transform_point3(p[*v]);
                            p.as_vec3().to_array()
                        };
                        (*t, kept.iter().map(to).collect())
                    })
                    .collect(),
            });
        }
        out.primitives.retain(|p| !p.mesh.faces.is_empty());
        Ok((!out.primitives.is_empty()).then_some(out))
    }

    /// Does this material take its colour from the points?
    fn painted(&self, material: Option<usize>) -> bool {
        material.is_some_and(|m| {
            self.doc.materials[m]
                .textures
                .iter()
                .any(|t| t.0 == PAINTED)
        })
    }

    fn primvar(&self, prim: &usd::Prim, a: &usd::Attribute, width: usize) -> Primvar {
        let values = self.rest(a).map_or(Vec::new(), |v| numbers(&v));
        let how = a.metadata::<Value>("interpolation").ok().flatten();
        let how = how.as_ref().and_then(Value::as_str).unwrap_or("constant");
        let indices = self.list(prim, &format!("{}:indices", a.name()));
        Primvar {
            per: match how {
                "vertex" | "varying" => Per::Point,
                "faceVarying" => Per::Corner,
                "uniform" => Per::Face,
                _ => Per::Mesh,
            },
            indices: indices.into_iter().map(|i| i as usize).collect(),
            values,
            width,
        }
    }

    fn instances(
        &mut self,
        prim: &usd::Prim,
        id: usize,
        from: &Inherited,
        stack: &mut Vec<(usd::Prim, Option<usize>, Inherited)>,
    ) -> Got<()> {
        let kinds = prim.relationship("prototypes").targets();
        let kinds = kinds.map_err(|e| e.to_string())?;
        let which = self.list(prim, "protoIndices");
        let at = self.list(prim, "positions");
        let turn = self.list(prim, "orientations");
        let size = self.list(prim, "scales");
        if which.len() > MOST_PRIMS {
            return Err(format!("holds more than {MOST_PRIMS} objects"));
        }
        for (i, k) in which.iter().enumerate() {
            let Some(p) = kinds.get(*k as usize).and_then(|k| self.prim(k)) else {
                continue;
            };
            let some = |v: &[f64], n: usize| v.get(i * n..i * n + n).map(<[f64]>::to_vec);
            let q = some(&turn, 4).map(|q| DQuat::from_slice(&q));
            let q = q.filter(|q| q.length_squared() > 1e-12);
            let m = DMat4::from_scale_rotation_translation(
                some(&size, 3).map_or(DVec3::ONE, |s| DVec3::from_slice(&s)),
                q.map_or(DQuat::IDENTITY, |q| q.normalize()),
                some(&at, 3).map_or(DVec3::ZERO, |s| DVec3::from_slice(&s)),
            );
            let node = self.add(format!("{}_{i}", title(prim)), Some(id), self.ours(m));
            stack.push((p, Some(node), from.clone()));
        }
        Ok(())
    }

    // Skeletons.

    /// What this engine wrote about a prim beside what USD has a place for.
    fn own(&self, prim: &usd::Prim, key: &str) -> Option<Value> {
        match prim.metadata::<Value>("customData").ok().flatten()? {
            Value::Dictionary(d) => d.get(key).cloned(),
            _ => None,
        }
    }

    /// A skeleton this engine wrote: its joints are nodes that were read already.
    fn known_bones(&mut self, prim: &usd::Prim) -> bool {
        let Some(paths) = self.own(prim, "nodes") else {
            return false;
        };
        let paths = words(&paths);
        let nodes: Option<Vec<usize>> = paths.iter().map(|p| self.at.get(p).copied()).collect();
        let names = self.rest(&prim.attribute("joints"));
        let names = names.map_or(Vec::new(), |v| words(&v));
        let Some(nodes) = nodes.filter(|n| !n.is_empty() && n.len() == names.len()) else {
            return false;
        };
        let bind = self.list(prim, "bindTransforms");
        let bind = bind.chunks_exact(16).map(DMat4::from_cols_slice).collect();
        let key = prim.path().as_str().to_owned();
        self.bones.insert(key, Bones { names, nodes, bind });
        true
    }

    fn skeleton(&mut self, prim: &usd::Prim, id: usize, from: &Inherited) {
        let names = self.rest(&prim.attribute("joints"));
        let names = names.map_or(Vec::new(), |v| words(&v));
        let matrices = |v: Vec<f64>| -> Vec<DMat4> {
            v.chunks_exact(16).map(DMat4::from_cols_slice).collect()
        };
        let bind = matrices(self.list(prim, "bindTransforms"));
        let rest = matrices(self.list(prim, "restTransforms"));
        let of: HashMap<&str, usize> = names.iter().map(|n| &**n).zip(0..).collect();
        let above: Vec<Option<usize>> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut up = n.rsplit_once('/').map(|p| p.0);
                while let Some(p) = up {
                    if let Some(k) = of.get(p).filter(|k| **k < i) {
                        return Some(*k);
                    }
                    up = p.rsplit_once('/').map(|p| p.0);
                }
                None
            })
            .collect();
        let mut nodes: Vec<usize> = Vec::new();
        for (i, n) in names.iter().enumerate() {
            let short = n.rsplit('/').next().unwrap_or(n).to_owned();
            let local = rest.get(i).copied().or_else(|| {
                let up = above[i].map_or(Some(DMat4::IDENTITY), |k| bind.get(k).copied());
                Some(up?.inverse() * *bind.get(i)?)
            });
            let local = self.ours(local.unwrap_or(DMat4::IDENTITY));
            let parent = above[i].map_or(id, |k| nodes[k]);
            nodes.push(self.add(short, Some(parent), local));
        }
        // The animation's joints, by name.
        if let Some(anim) = from.animation.as_ref().and_then(|a| self.prim(a)) {
            self.joint_tracks(&anim, &of, &nodes);
        }
        let key = prim.path().as_str().to_owned();
        self.bones.insert(key, Bones { names, nodes, bind });
    }

    fn joint_tracks(&mut self, anim: &usd::Prim, of: &HashMap<&str, usize>, nodes: &[usize]) {
        let joints = self.rest(&anim.attribute("joints"));
        let joints = joints.map_or(Vec::new(), |v| words(&v));
        let attrs = ["translations", "rotations", "scales"].map(|n| anim.attribute(n));
        let times: BTreeSet<Code> = attrs
            .iter()
            .flat_map(|a| a.time_sample_times().unwrap_or_default())
            .map(Code)
            .collect();
        let times: Vec<f64> = times.into_iter().map(|t| t.0).take(MOST_SAMPLES).collect();
        if times.len() * joints.len() > MOST_MOVED / 10 {
            self.doc
                .warnings
                .push(format!("animation '{}' is too long; left out", title(anim)));
            return;
        }
        let steps: Vec<Option<f64>> = if times.is_empty() {
            vec![None]
        } else {
            times.iter().map(|t| Some(*t)).collect()
        };
        let mut keys: Vec<Vec<(f64, DMat4)>> = vec![Vec::new(); joints.len()];
        for t in steps {
            let read = |a: &usd::Attribute| {
                let v = match t {
                    Some(t) => self.at(a, t),
                    None => self.rest(a),
                };
                v.map_or(Vec::new(), |v| numbers(&v))
            };
            let [place, turn, size] = attrs.each_ref().map(read);
            for (j, keys) in keys.iter_mut().enumerate() {
                let some = |v: &[f64], n: usize| v.get(j * n..j * n + n).map(<[f64]>::to_vec);
                let (Some(p), Some(q)) = (some(&place, 3), some(&turn, 4)) else {
                    continue;
                };
                let q = DQuat::from_slice(&q);
                let q = if q.length_squared() > 1e-12 {
                    q.normalize()
                } else {
                    DQuat::IDENTITY
                };
                let s = some(&size, 3).map_or(DVec3::ONE, |s| DVec3::from_slice(&s));
                let p = DVec3::from_slice(&p);
                let m = DMat4::from_scale_rotation_translation(s, q, p);
                keys.push((t.unwrap_or(0.0), self.ours(m)));
            }
        }
        for (name, keys) in joints.iter().zip(&keys) {
            let Some(node) = of.get(&**name).map(|i| nodes[*i]) else {
                continue;
            };
            match &keys[..] {
                [] => {}
                [(_, m)] => place(&mut self.doc.nodes[node], m),
                many => self.tracks(node, many),
            }
        }
    }

    fn bind(&mut self, prim: &usd::Prim, node: usize, mesh: usize, from: &Inherited) {
        let made = &self.doc.meshes[mesh];
        if !made.shapes.is_empty() {
            let of = |p: &sdf::Path| {
                let p = self.prim(p)?;
                self.target(&p, "skel:animationSource")
            };
            let anim = from.animation.clone();
            let anim = anim.or_else(|| from.skeleton.as_ref().and_then(of));
            let names = self.rest(&prim.attribute("skel:blendShapes"));
            let names = names.map_or(Vec::new(), |v| words(&v));
            if let Some(anim) = anim {
                self.shaped.push((node, anim, names));
            }
        }
        let made = &self.doc.meshes[mesh];
        if made.primitives.iter().all(|p| p.skin_weights.is_none()) {
            return;
        }
        let Some(skeleton) = from.skeleton.clone() else {
            return;
        };
        let geometry = self.list(prim, "primvars:skel:geomBindTransform");
        let order = self.rest(&prim.attribute("skel:joints"));
        self.skinned.push(Skinned {
            node,
            mesh,
            skeleton,
            order: order.map_or(Vec::new(), |v| words(&v)),
            geometry: if geometry.len() == 16 {
                DMat4::from_cols_slice(&geometry)
            } else {
                DMat4::IDENTITY
            },
        });
    }

    fn skins(&mut self) {
        for s in std::mem::take(&mut self.skinned) {
            let Some(bones) = self.bones.get(s.skeleton.as_str()) else {
                let n = self.doc.nodes[s.node].name.clone().unwrap_or_default();
                self.doc
                    .warnings
                    .push(format!("'{n}': its skeleton is not there; not skinned"));
                continue;
            };
            // Bound to nothing but itself: it only carries shapes.
            if bones.nodes == [s.node] {
                for p in &mut self.doc.meshes[s.mesh].primitives {
                    p.skin_weights = None;
                }
                continue;
            }
            let pick = |n: &String| bones.names.iter().position(|b| b == n);
            let order: Vec<Option<usize>> = if s.order.is_empty() {
                (0..bones.names.len()).map(Some).collect()
            } else {
                s.order.iter().map(pick).collect()
            };
            let highest = self.doc.meshes[s.mesh]
                .primitives
                .iter()
                .filter_map(|p| p.skin_weights.as_ref())
                .flatten()
                .flatten()
                .map(|w| w.0 as usize)
                .max();
            if order.contains(&None) || highest.is_none_or(|h| h >= order.len()) {
                let n = self.doc.nodes[s.node].name.clone().unwrap_or_default();
                self.doc.warnings.push(format!(
                    "'{n}' names joints that are not there; not skinned"
                ));
                continue;
            }
            let order: Vec<usize> = order.into_iter().flatten().collect();
            let to = |i: &usize| {
                let bind = bones.bind.get(*i).copied().unwrap_or(DMat4::IDENTITY);
                let m = self.ours(bind.inverse() * s.geometry);
                if m.is_finite() {
                    m.to_cols_array()
                } else {
                    DMat4::IDENTITY.to_cols_array()
                }
            };
            let skin = GSkin {
                name: None,
                joints: order.iter().map(|i| bones.nodes[*i]).collect(),
                inverse_bind: order.iter().map(to).collect(),
            };
            self.doc.nodes[s.node].skin = Some(self.doc.skins.len());
            self.doc.skins.push(skin);
        }
    }

    fn shape_tracks(&mut self) {
        for (node, anim, names) in std::mem::take(&mut self.shaped) {
            let Some(anim) = self.prim(&anim) else {
                continue;
            };
            let known = self.rest(&anim.attribute("blendShapes"));
            let known = known.map_or(Vec::new(), |v| words(&v));
            let at: Vec<Option<usize>> = names
                .iter()
                .map(|n| known.iter().position(|k| k == n))
                .collect();
            let a = anim.attribute("blendShapeWeights");
            let pick = |v: Value| -> Vec<f64> {
                let v = numbers(&v);
                let one = |i: &Option<usize>| i.and_then(|i| v.get(i).copied()).unwrap_or(0.0);
                at.iter().map(one).collect()
            };
            let Some(rest) = self.rest(&a).map(pick) else {
                continue;
            };
            self.doc.nodes[node].weights = Some(rest);
            let times = a.time_sample_times().unwrap_or_default();
            let keys: Vec<(f64, Vec<f64>)> = times
                .iter()
                .take(MOST_SAMPLES)
                .filter_map(|t| Some((t / self.rate, pick(self.at(&a, *t)?))))
                .collect();
            if keys.len() > 1 {
                self.channels.push(GChannel {
                    node,
                    path: GPath::Weights,
                    step: false,
                    times: keys.iter().map(|k| k.0).collect(),
                    values: keys.into_iter().map(|k| k.1).collect(),
                });
            }
        }
    }

    /// Takes out the nodes with nothing on or below them that only held materials, and puts
    /// a mesh written below its node back on it.
    fn prune(&mut self) {
        let used: BTreeSet<usize> = self
            .doc
            .skins
            .iter()
            .flat_map(|s| s.joints.iter().copied())
            .chain(self.channels.iter().map(|c| c.node))
            .collect();
        // Children come after their parents.
        for i in (0..self.doc.nodes.len()).rev() {
            let below = self.doc.nodes[i].children.clone();
            for c in below {
                let n = &self.doc.nodes[c];
                let still = n.matrix().abs_diff_eq(DMat4::IDENTITY, 1e-9);
                let empty = n.mesh.is_none()
                    && n.camera.is_none()
                    && n.light.is_none()
                    && n.children.is_empty()
                    && !used.contains(&c)
                    && still;
                let kind = n.name.as_deref().unwrap_or("");
                if empty && MATERIAL_FOLDERS.contains(&kind) {
                    self.doc.nodes[i].children.retain(|k| *k != c);
                }
            }
        }
        let doc = &self.doc;
        let keep = |r: &usize| {
            let n = &doc.nodes[*r];
            let kind = n.name.as_deref().unwrap_or("");
            !(MATERIAL_FOLDERS.contains(&kind) && n.children.is_empty() && n.mesh.is_none())
        };
        let roots = doc.roots.iter().copied().filter(keep).collect();
        self.doc.roots = roots;
    }

    // Materials.

    fn material(&mut self, path: &sdf::Path) -> Option<usize> {
        let key = path.as_str().to_owned();
        if let Some(found) = self.materials.get(&key) {
            return *found;
        }
        let made = self.new_material(path);
        let index = made.map(|m| {
            self.doc.materials.push(m);
            self.doc.materials.len() - 1
        });
        self.materials.insert(key, index);
        index
    }

    /// Follows connections to a shader's output, or to a value.
    fn source(&self, attr: &usd::Attribute) -> Source {
        let mut attr = attr.clone();
        for _ in 0..16 {
            let to = attr.connections().unwrap_or_default().into_iter().next();
            let Some(to) = to else {
                return Source::Value(self.rest(&attr));
            };
            let name = to
                .name()
                .unwrap_or("")
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_owned();
            let Some(prim) = self.prim(&to.prim_path()) else {
                break;
            };
            let kind = prim.type_name().ok().flatten();
            if kind.as_ref().map(|k| k.as_str()) == Some("Shader") {
                let output = name.trim_start_matches("outputs:").to_owned();
                return Source::Shader(prim, output);
            }
            attr = prim.attribute(name);
        }
        Source::Value(None)
    }

    fn new_material(&mut self, path: &sdf::Path) -> Option<GMaterial> {
        let prim = self.prim(path)?;
        let shown = prim.metadata::<Value>("displayName").ok().flatten();
        let shown = shown.as_ref().and_then(Value::as_str);
        let name = shown.unwrap_or(title(&prim)).to_owned();
        let mut out = GMaterial {
            name: Some(name.clone()),
            base_color: [0.18, 0.18, 0.18, 1.0],
            metallic: 0.0,
            roughness: 0.5,
            emissive: [0.0; 3],
            alpha_cutoff: None,
            alpha_blend: false,
            attenuation: None,
            transmission: 0.0,
            ior: 1.5,
            finish: Finish::default(),
            double_sided: true,
            textures: Vec::new(),
            place: UvPlace::default(),
        };
        let mut lies: Option<UvPlace> = None;
        let Source::Shader(shader, _) = self.source(&prim.attribute("outputs:surface")) else {
            self.doc.warnings.push(format!(
                "material '{name}' has no surface that can be read; it is grey"
            ));
            return Some(out);
        };
        let id = self.word(&shader, "info:id").unwrap_or_default();
        if id != "UsdPreviewSurface" {
            self.doc.warnings.push(format!(
                "material '{name}' is made with '{id}', not UsdPreviewSurface; it is grey"
            ));
            return Some(out);
        }
        // Each input: a number or colour, a picture (which one, its channel, times what), or
        // the colour of the points.
        let mut inputs: HashMap<&str, Input> = HashMap::new();
        for n in [
            "diffuseColor",
            "emissiveColor",
            "metallic",
            "roughness",
            "opacity",
            "opacityThreshold",
            "ior",
            "normal",
            "occlusion",
        ] {
            let a = shader.attribute(format!("inputs:{n}"));
            let input = match self.source(&a) {
                Source::Value(None) => continue,
                Source::Value(Some(v)) => Input::Number(numbers(&v)),
                Source::Shader(s, output) => {
                    let id = self.word(&s, "info:id").unwrap_or_default();
                    if id == "UsdUVTexture" {
                        match self.picture(&s) {
                            Some(i) => {
                                let by = self.list(&s, "inputs:scale");
                                let own = self.lies(&s);
                                if *lies.get_or_insert(own) != own {
                                    self.doc.warnings.push(format!(
                                        "material '{name}': its pictures lie differently on the \
                                         surface; all of them lie as the first one here"
                                    ));
                                }
                                Input::Picture(i, output, by)
                            }
                            None => Input::Number(self.list(&s, "inputs:fallback")),
                        }
                    } else if id.starts_with("UsdPrimvarReader") {
                        Input::Painted
                    } else {
                        self.doc.warnings.push(format!(
                            "material '{name}': its {n} comes from '{id}', which cannot be read"
                        ));
                        continue;
                    }
                }
            };
            inputs.insert(n, input);
        }
        let first = |n: &str| match inputs.get(n) {
            Some(Input::Number(v)) => v.first().copied().filter(|v| v.is_finite()),
            _ => None,
        };
        let three = |v: &[f64]| (v.len() >= 3).then(|| [v[0], v[1], v[2]]);
        match inputs.get("diffuseColor") {
            Some(Input::Number(v)) => {
                let c = three(v).unwrap_or([0.18; 3]);
                out.base_color = [c[0], c[1], c[2], 1.0];
            }
            Some(Input::Picture(i, _, by)) => {
                let c = three(by).unwrap_or([1.0; 3]);
                out.base_color = [c[0], c[1], c[2], 1.0];
                out.textures.push(("base_color".into(), *i));
            }
            Some(Input::Painted) => {
                out.base_color = [1.0; 4];
                out.textures.push((PAINTED.into(), usize::MAX));
            }
            None => {}
        }
        match inputs.get("emissiveColor") {
            Some(Input::Number(v)) => out.emissive = three(v).unwrap_or_default(),
            Some(Input::Picture(i, _, by)) => {
                out.emissive = three(by).unwrap_or([1.0; 3]);
                out.textures.push(("emissive".into(), *i));
            }
            _ => {}
        }
        out.metallic = first("metallic").unwrap_or(0.0);
        out.roughness = first("roughness").unwrap_or(0.5);
        out.ior = first("ior").unwrap_or(1.5);
        let channel = |o: &str| "rgba".find(o.chars().next().unwrap_or('r')).unwrap_or(0);
        let grain = |n: &str| match inputs.get(n) {
            Some(Input::Picture(i, o, by)) => {
                let k = channel(o);
                Some((*i, k, by.get(k).copied().unwrap_or(1.0)))
            }
            _ => None,
        };
        let (rough, metal) = (grain("roughness"), grain("metallic"));
        if let Some(r) = rough {
            out.roughness = r.2;
        }
        if let Some(m) = metal {
            out.metallic = m.2;
        }
        let packed = match (rough, metal) {
            (None, None) => None,
            // As the renderer wants them already: G and B of one picture.
            (Some(r), Some(m)) if r.0 == m.0 && (r.1, m.1) == (1, 2) => Some(r.0),
            _ => {
                let made = {
                    let png = |g: Option<(usize, usize, f64)>| {
                        let g = g?;
                        let png = self.doc.images[g.0].png.as_deref()?;
                        Some(image::Channel {
                            png,
                            channel: g.1,
                            inverted: false,
                        })
                    };
                    image::pack(png(rough), png(metal))
                };
                self.push_image(format!("{name}_surface"), made)
            }
        };
        out.textures
            .extend(packed.map(|i| ("metallic_roughness".to_owned(), i)));
        if let Some(Input::Picture(i, ..)) = inputs.get("normal") {
            out.textures.push(("normal".into(), *i));
        }
        match grain("occlusion") {
            Some((i, 0, _)) => out.textures.push(("occlusion".into(), i)),
            Some((i, k, _)) => {
                let png = self.doc.images[i].png.clone().unwrap_or_default();
                let made = image::grey(&png, k, 1.0);
                let made = self.push_image(format!("{name}_occlusion"), made);
                out.textures
                    .extend(made.map(|i| ("occlusion".to_owned(), i)));
            }
            None => {}
        }
        out.place = lies.unwrap_or_default();
        out.finish.coat = first("clearcoat").unwrap_or(0.0);
        out.finish.coat_roughness = first("clearcoatRoughness").unwrap_or(0.01);
        let cut = first("opacityThreshold").filter(|t| *t > 0.0);
        let through = 1.0 - first("opacity").unwrap_or(1.0).clamp(0.0, 1.0);
        match inputs.get("opacity") {
            Some(Input::Picture(i, o, _)) => {
                let same = matches!(inputs.get("diffuseColor"),
                    Some(Input::Picture(k, ..)) if k == i);
                if same && channel(o) == 3 {
                    out.alpha_cutoff = cut;
                    out.alpha_blend = cut.is_none();
                } else {
                    self.doc.warnings.push(format!(
                        "material '{name}': how see-through it is comes from a picture of its \
                         own; it is solid"
                    ));
                }
            }
            // Glass says how it bends light.
            _ if cut.is_none() && inputs.contains_key("ior") => out.transmission = through,
            _ if cut.is_none() => out.base_color[3] = 1.0 - through,
            _ => {}
        }
        Some(out)
    }

    fn push_image(&mut self, name: String, made: Got<Vec<u8>>) -> Option<usize> {
        match made {
            Ok(png) => {
                self.doc.images.push(GImage {
                    name: Some(name),
                    png: Some(png),
                });
                Some(self.doc.images.len() - 1)
            }
            Err(e) => {
                self.doc
                    .warnings
                    .push(format!("picture '{name}': {e}; left out"));
                None
            }
        }
    }

    /// Where a picture lies: a `UsdTransform2d` on its way to the UVs. USD counts from the
    /// bottom up.
    fn lies(&self, shader: &usd::Prim) -> UvPlace {
        let Source::Shader(turn, _) = self.source(&shader.attribute("inputs:st")) else {
            return UvPlace::default();
        };
        if self.word(&turn, "info:id").as_deref() != Some("UsdTransform2d") {
            return UvPlace::default();
        }
        let two = |name: &str, or: f64| match self.list(&turn, name)[..] {
            [a, b, ..] if a.is_finite() && b.is_finite() => [a, b],
            _ => [or; 2],
        };
        let by = self.number(&turn, "inputs:rotation").unwrap_or(0.0);
        let shift = two("inputs:translation", 0.0);
        UvPlace::from_bottom(shift, by.to_radians(), two("inputs:scale", 1.0))
    }

    fn picture(&mut self, shader: &usd::Prim) -> Option<usize> {
        let file = match self.source(&shader.attribute("inputs:file")) {
            Source::Value(Some(Value::AssetPath(a))) => a,
            _ => return None,
        };
        let path = file
            .resolved_path()
            .filter(|p| !p.is_empty())
            .unwrap_or(file.as_str())
            .to_owned();
        if let Some(found) = self.images.get(&path) {
            return *found;
        }
        let inner = path.strip_suffix(']').and_then(|p| p.rsplit_once('['));
        let bytes = match inner {
            Some((package, entry)) => usdz::package_entry(self.files, package, entry)
                .map(|b| b.as_ref().to_vec())
                .map_err(|e| e.to_string()),
            None => self
                .files
                .get(&tidy(&path))
                .map(|b| b.to_vec())
                .ok_or_else(|| "not found".to_owned()),
        };
        let last = path.trim_end_matches(']').rsplit(['/', '[']).next();
        let last = last.unwrap_or("").to_owned();
        let stem = last.rsplit_once('.').map_or(&*last, |s| s.0).to_owned();
        let made = bytes.and_then(|b| image::to_png(b, &last));
        let index = self.push_image(stem, made);
        self.images.insert(path, index);
        index
    }
}

/// Marks a material that shows the colours of the points, while reading.
const PAINTED: &str = "\0painted";
const MATERIAL_FOLDERS: [&str; 6] = [
    "Looks",
    "Materials",
    "materials",
    "_materials",
    "mtl",
    "Skeletons",
];

enum Source {
    Value(Option<Value>),
    Shader(usd::Prim, String),
}

enum Input {
    Number(Vec<f64>),
    /// Image, output, scale.
    Picture(usize, String, Vec<f64>),
    Painted,
}

enum Per {
    Mesh,
    Face,
    Point,
    Corner,
}

struct Primvar {
    per: Per,
    indices: Vec<usize>,
    values: Vec<f64>,
    width: usize,
}

impl Primvar {
    fn at(&self, point: usize, face: usize, corner: usize) -> Option<&[f64]> {
        let i = match self.per {
            Per::Mesh => 0,
            Per::Face => face,
            Per::Point => point,
            Per::Corner => corner,
        };
        let i = if self.indices.is_empty() {
            i
        } else {
            *self.indices.get(i)?
        };
        let from = i.checked_mul(self.width)?;
        self.values.get(from..from.checked_add(self.width)?)
    }
}

/// Tells meshes apart by all they hold.
fn fingerprint(m: &GMesh) -> u128 {
    use std::hash::{Hash, Hasher};
    let half = |salt: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut h);
        m.name.hash(&mut h);
        m.shapes.iter().for_each(|s| s.0.hash(&mut h));
        let small = |h: &mut std::collections::hash_map::DefaultHasher, v: &[[f32; 3]]| {
            v.len().hash(h);
            v.iter().flatten().for_each(|v| v.to_bits().hash(h));
        };
        for p in &m.primitives {
            p.material.hash(&mut h);
            p.mesh.positions.len().hash(&mut h);
            let all = p.mesh.positions.iter().flatten();
            all.for_each(|v| v.to_bits().hash(&mut h));
            for f in &p.mesh.faces {
                f.indices.hash(&mut h);
                f.uvs
                    .iter()
                    .flatten()
                    .for_each(|v| v.to_bits().hash(&mut h));
            }
            small(&mut h, &p.mesh.colors);
            p.shapes.iter().for_each(|s| small(&mut h, s));
            for (t, s) in &p.moves {
                t.to_bits().hash(&mut h);
                small(&mut h, s);
            }
            for (j, w) in p.skin_weights.iter().flatten().flatten() {
                (j, w.to_bits()).hash(&mut h);
            }
        }
        h.finish()
    };
    u128::from(half(0)) << 64 | u128::from(half(1))
}

/// A time code that can be sorted.
#[derive(Clone, Copy, PartialEq)]
struct Code(f64);
impl Eq for Code {}
impl PartialOrd for Code {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Code {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// These times, and every whole one between them.
fn dense(times: &[f64]) -> Vec<f64> {
    let (Some(a), Some(b)) = (times.first(), times.last()) else {
        return Vec::new();
    };
    let mut all: BTreeSet<Code> = times.iter().map(|t| Code(*t)).collect();
    if b - a <= MOST_SAMPLES as f64 {
        let mut t = a.ceil();
        while t < *b {
            all.insert(Code(t));
            t += 1.0;
        }
    }
    all.into_iter().map(|t| t.0).collect()
}

fn parts(m: &DMat4) -> (DVec3, DQuat, DVec3) {
    let (s, r, t) = m.to_scale_rotation_translation();
    let r = if r.is_finite() && r.length_squared() > 1e-12 {
        r.normalize()
    } else {
        DQuat::IDENTITY
    };
    (t, r, s)
}

fn place(node: &mut GNode, m: &DMat4) {
    let (t, r, s) = parts(m);
    node.translation = t.to_array();
    node.rotation = r.to_array();
    node.scale = s.to_array();
}
