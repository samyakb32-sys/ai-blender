//! FBX writer: binary, version 7.4, in centimetres and Y up, the way most programs read it
//! without being told anything. Written from the published layout of the format; nothing of
//! Autodesk's own library is used.
//!
//! Polygons stay as they are. Skins, blend shapes, animation, cameras and lights come
//! along; turns are written at every frame, since other programs turn between keys by
//! angles. Materials are Phong, with the values where Blender and most engines look for
//! metal and roughness.

use crate::gather::{bound, gather, parts_of, Gathered, Part};
use engine3d_geometry::Mesh;
use engine3d_import::document::{
    Finish, GChannel, GLightKind, GMaterial, GPath, GTarget, UvPlace, GEOMETRY,
};
use engine3d_import::image;
use engine3d_import::{FINISH, GLASS, IOR, MOST_CLEAR, TWO_SIDED};
use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_scene::Scene;
use glam::{DMat4, DQuat, DVec3, EulerRot};
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::FRAC_PI_2;

/// Centimetres in a metre.
const CM: f64 = 100.0;
/// Steps of time in a second.
const SECOND: f64 = 46_186_158_000.0;
/// The sun's light: the power in watts other programs ask for, from lumens.
const LUMENS_PER_WATT: f64 = 683.0;
/// The most that light passes through glass in the file, so that some of it is seen.
/// Most numbers in the moving shapes of one file.
const MOST_MOVED: usize = 40_000_000;

enum P {
    Bool(bool),
    I32(i32),
    I64(i64),
    F64(f64),
    Str(String),
    Raw(Vec<u8>),
    Doubles(Vec<f64>),
    Floats(Vec<f32>),
    Ints(Vec<i32>),
    Longs(Vec<i64>),
}

struct E {
    name: &'static str,
    props: Vec<P>,
    kids: Vec<E>,
}

fn e(name: &'static str, props: Vec<P>, kids: Vec<E>) -> E {
    E { name, props, kids }
}
fn one(name: &'static str, p: P) -> E {
    e(name, vec![p], Vec::new())
}
fn int(name: &'static str, v: i32) -> E {
    one(name, P::I32(v))
}
fn text(name: &'static str, v: &str) -> E {
    one(name, P::Str(v.into()))
}
fn list(name: &'static str, v: Vec<f64>) -> E {
    one(name, P::Doubles(v))
}

/// A property as `Properties70` lists them: name, type, label, flags, values.
fn prop(name: &str, kind: &str, label: &str, flags: &str, values: Vec<P>) -> E {
    let head = [name, kind, label, flags].map(|s| P::Str(s.into()));
    e("P", head.into_iter().chain(values).collect(), Vec::new())
}
fn number(name: &str, v: f64) -> E {
    prop(name, "Number", "", "A", vec![P::F64(v)])
}
fn double(name: &str, v: f64) -> E {
    prop(name, "double", "Number", "", vec![P::F64(v)])
}
fn choice(name: &str, v: i32) -> E {
    prop(name, "enum", "", "", vec![P::I32(v)])
}
fn whole(name: &str, v: i32) -> E {
    prop(name, "int", "Integer", "", vec![P::I32(v)])
}
fn yes(name: &str, v: bool) -> E {
    prop(name, "bool", "", "", vec![P::I32(i32::from(v))])
}
fn color(name: &str, v: [f64; 3]) -> E {
    prop(name, "Color", "", "A", v.map(P::F64).into())
}
fn time(name: &str, v: i64) -> E {
    prop(name, "KTime", "Time", "", vec![P::I64(v)])
}
fn props(list: Vec<E>) -> E {
    e("Properties70", Vec::new(), list)
}

/// Packed the way zlib itself does. The reader of Blender (ufbx) refuses what others write now
/// and then, though it is allowed: a repeat that runs on from the lengths of the letters' codes
/// into those of the distances' ("Bad DEFLATE data").
fn zip(plain: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0; zlib_rs::compress_bound(plain.len())];
    let (packed, code) = zlib_rs::compress_slice(&mut out, plain, zlib_rs::DeflateConfig::new(6));
    let len = packed.len();
    (code == zlib_rs::ReturnCode::Ok).then(|| {
        out.truncate(len);
        out
    })
}

fn array(out: &mut Vec<u8>, tag: u8, count: usize, plain: Vec<u8>) {
    out.push(tag);
    out.extend((count as u32).to_le_bytes());
    let small = (plain.len() > 128).then(|| zip(&plain)).flatten();
    let packed = small.is_some();
    let bytes = small.unwrap_or(plain);
    out.extend(u32::from(packed).to_le_bytes());
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
}

fn put(out: &mut Vec<u8>, node: E) {
    let start = out.len();
    out.extend([0u8; 12]);
    out.push(node.name.len() as u8);
    out.extend(node.name.as_bytes());
    let from = out.len();
    let count = node.props.len() as u32;
    for p in node.props {
        match p {
            P::Bool(v) => out.extend([b'C', u8::from(v)]),
            P::I32(v) => {
                out.push(b'I');
                out.extend(v.to_le_bytes());
            }
            P::I64(v) => {
                out.push(b'L');
                out.extend(v.to_le_bytes());
            }
            P::F64(v) => {
                out.push(b'D');
                out.extend(v.to_le_bytes());
            }
            P::Str(s) => {
                out.push(b'S');
                out.extend((s.len() as u32).to_le_bytes());
                out.extend(s.as_bytes());
            }
            P::Raw(b) => {
                out.push(b'R');
                out.extend((b.len() as u32).to_le_bytes());
                out.extend(b);
            }
            P::Doubles(v) => {
                let b = v.iter().flat_map(|v| v.to_le_bytes()).collect();
                array(out, b'd', v.len(), b);
            }
            P::Floats(v) => {
                let b = v.iter().flat_map(|v| v.to_le_bytes()).collect();
                array(out, b'f', v.len(), b);
            }
            P::Ints(v) => {
                let b = v.iter().flat_map(|v| v.to_le_bytes()).collect();
                array(out, b'i', v.len(), b);
            }
            P::Longs(v) => {
                let b = v.iter().flat_map(|v| v.to_le_bytes()).collect();
                array(out, b'l', v.len(), b);
            }
        }
    }
    let long = (out.len() - from) as u32;
    // A list ends with an empty entry; so do these two, even when they hold nothing.
    let ends = count == 0
        || !node.kids.is_empty()
        || matches!(node.name, "AnimationStack" | "AnimationLayer");
    for k in node.kids {
        put(out, k);
    }
    if ends {
        out.extend([0u8; 13]);
    }
    let end = out.len() as u32;
    for (i, v) in [end, count, long].into_iter().enumerate() {
        out[start + i * 4..start + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// These and the time they stand for are fixed: every program checks that they go together.
const FILE_ID: [u8; 16] = [
    0x28, 0xb3, 0x2a, 0xeb, 0xb6, 0x24, 0xcc, 0xc2, 0xbf, 0xc8, 0xb0, 0x2a, 0xa9, 0x2b, 0xfc, 0xf1,
];
const FOOT_ID: [u8; 16] = [
    0xfa, 0xbc, 0xab, 0x09, 0xd0, 0xc8, 0xd4, 0x66, 0xb1, 0x76, 0xfb, 0x83, 0x1c, 0xf7, 0x26, 0x7e,
];
const FOOT_END: [u8; 16] = [
    0xf8, 0x5a, 0x8c, 0x6a, 0xde, 0xf5, 0xd9, 0x7e, 0xec, 0xe9, 0x0c, 0xe3, 0x75, 0x8f, 0x29, 0x0b,
];
const MADE: &str = "1970-01-01 10:00:00:000";
const VERSION: u32 = 7400;

fn file(top: Vec<E>) -> Vec<u8> {
    let mut out = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    out.extend(VERSION.to_le_bytes());
    for n in top {
        put(&mut out, n);
    }
    out.extend([0u8; 13]);
    out.extend(FOOT_ID);
    out.extend([0u8; 4]);
    out.extend(vec![0u8; 16 - out.len() % 16]);
    out.extend(VERSION.to_le_bytes());
    out.extend([0u8; 120]);
    out.extend(FOOT_END);
    out
}

/// Objects and what hangs from what.
struct Writer<'a> {
    g: &'a Gathered<'a>,
    objects: Vec<E>,
    links: Vec<E>,
    next: i64,
    counts: BTreeMap<&'static str, i32>,
    warnings: Vec<String>,
    layer: i64,
    moved: usize,
}

impl Writer<'_> {
    fn id(&mut self) -> i64 {
        self.next += 1;
        self.next
    }

    /// An object of a class; returns its number.
    fn add(&mut self, kind: &'static str, name: &str, class: &str, sub: &str, kids: Vec<E>) -> i64 {
        let id = self.id();
        let full = format!("{name}\0\x01{class}");
        let head = vec![P::I64(id), P::Str(full), P::Str(sub.into())];
        self.objects.push(e(kind, head, kids));
        *self.counts.entry(kind).or_default() += 1;
        id
    }

    fn link(&mut self, child: i64, parent: i64) {
        let p = vec![P::Str("OO".into()), P::I64(child), P::I64(parent)];
        self.links.push(e("C", p, Vec::new()));
    }

    fn link_to(&mut self, child: i64, parent: i64, name: &str) {
        let p = vec![
            P::Str("OP".into()),
            P::I64(child),
            P::I64(parent),
            P::Str(name.into()),
        ];
        self.links.push(e("C", p, Vec::new()));
    }

    /// Animates a property: one curve for each part of it. Held values are marked so, and
    /// have a second key just before the next one for programs that ignore the mark.
    fn curves(
        &mut self,
        on: i64,
        name: &str,
        short: &str,
        parts: &[&str],
        keys: &Keys,
        step: bool,
    ) {
        let mut held: Keys = Vec::new();
        if step {
            for (t, v) in keys {
                let before = t - 1e-3 / self.g.rate;
                if let Some(last) = held.last().filter(|l| l.0 < before && l.1 != *v) {
                    held.push((before, last.1.clone()));
                }
                held.push((*t, v.clone()));
            }
        }
        let keys = if step { &held } else { keys };
        let Some(first) = keys.first() else { return };
        let list = parts.iter().zip(&first.1);
        let list = list.map(|(p, v)| number(&format!("d|{p}"), *v)).collect();
        let node = self.add(
            "AnimationCurveNode",
            short,
            "AnimCurveNode",
            "",
            vec![props(list)],
        );
        self.link(node, self.layer);
        self.link_to(node, on, name);
        for (i, p) in parts.iter().enumerate() {
            let n = keys.len() as i32;
            let times = keys.iter().map(|k| (k.0 * SECOND).round() as i64);
            let values = keys.iter().map(|k| k.1[i] as f32);
            let kids = vec![
                one("Default", P::F64(keys[0].1[i])),
                int("KeyVer", 4008),
                one("KeyTime", P::Longs(times.collect())),
                one("KeyValueFloat", P::Floats(values.collect())),
                // Held until the next, or straight to it.
                one("KeyAttrFlags", P::Ints(vec![if step { 2 } else { 4 }])),
                one("KeyAttrDataFloat", P::Floats(vec![0.0; 4])),
                one("KeyAttrRefCount", P::Ints(vec![n])),
            ];
            let curve = self.add("AnimationCurve", "", "AnimCurve", "", kids);
            self.link_to(curve, node, &format!("d|{p}"));
        }
    }
}

type Keys = Vec<(f64, Vec<f64>)>;

fn degrees(q: DQuat) -> [f64; 3] {
    let (z, y, x) = q.to_euler(EulerRot::ZYX);
    [x, y, z].map(f64::to_degrees)
}

/// The same turn in angles nearest to the ones before.
fn unrolled(q: DQuat, last: Option<&Vec<f64>>) -> Vec<f64> {
    let a = degrees(q);
    let Some(last) = last else { return a.to_vec() };
    let near = |v: f64, l: f64| v - ((v - l) / 360.0).round() * 360.0;
    let fit = |a: [f64; 3]| -> Vec<f64> { (0..3).map(|i| near(a[i], last[i])).collect() };
    let far = |v: &[f64]| -> f64 { v.iter().zip(last).map(|(a, b)| (a - b).abs()).sum() };
    let (a, b) = (fit(a), fit([a[0] + 180.0, 180.0 - a[1], a[2] + 180.0]));
    if far(&b) < far(&a) {
        b
    } else {
        a
    }
}

/// `add` turned to what its kind looks along here: cameras along +X, lights along -Y.
fn facing(node: &engine3d_import::document::GNode) -> DQuat {
    if node.camera.is_some() {
        DQuat::from_rotation_y(FRAC_PI_2)
    } else if node.light.is_some() {
        DQuat::from_rotation_x(FRAC_PI_2)
    } else {
        DQuat::IDENTITY
    }
}

fn scaled(m: &[f64; 16]) -> Vec<f64> {
    let mut m = m.to_vec();
    (12..15).for_each(|i| m[i] *= CM);
    m
}

pub fn export(scene: &Scene, animation: bool) -> Result<crate::Files, ErrorInfo> {
    let g = gather(scene, animation)?;
    let mut w = Writer {
        g: &g,
        objects: Vec::new(),
        links: Vec::new(),
        next: 1_000_000,
        counts: BTreeMap::new(),
        warnings: Vec::new(),
        layer: 0,
        moved: 0,
    };
    let doc = &g.doc;
    let (first, last) = g.span.unwrap_or((0.0, 0.0));
    let ticks = |t: f64| (t * SECOND).round() as i64;
    if g.span.is_some() {
        let span = vec![
            time("LocalStart", ticks(first)),
            time("LocalStop", ticks(last)),
            time("ReferenceStart", ticks(first)),
            time("ReferenceStop", ticks(last)),
        ];
        let stack = w.add(
            "AnimationStack",
            "Scene",
            "AnimStack",
            "",
            vec![props(span)],
        );
        w.layer = w.add("AnimationLayer", "BaseLayer", "AnimLayer", "", Vec::new());
        w.link(w.layer, stack);
    }

    let mut pictures = Pictures::default();
    let materials: Vec<i64> = doc
        .materials
        .iter()
        .enumerate()
        .map(|(i, m)| w.material(i, m, &mut pictures))
        .collect::<Result<_, _>>()?;
    for (i, id) in materials.iter().enumerate() {
        w.turns(i, *id);
    }

    // Nodes, each under its parent.
    let joints = g.joints();
    let worlds = doc.worlds(&doc.places(None));
    let mut parent: Vec<Option<usize>> = vec![None; doc.nodes.len()];
    for (i, n) in doc.nodes.iter().enumerate() {
        n.children.iter().for_each(|c| parent[*c] = Some(i));
    }
    let mut models: Vec<i64> = Vec::new();
    let mut shared: HashMap<(usize, Option<usize>), Shape> = HashMap::new();
    let mut hung: Vec<(usize, usize, i64)> = Vec::new();
    for (i, n) in doc.nodes.iter().enumerate() {
        let name = n.name.as_deref().unwrap_or("node");
        // A skinned mesh stands where it was bound; its joints alone move it.
        let skin = n
            .skin
            .filter(|_| n.children.is_empty() && !joints.contains(&i));
        let (mut t, mut q, mut s) = parts_of(&n.matrix());
        if let Some(k) = skin {
            let k = &doc.skins[k];
            let above = parent[i].map_or(DMat4::IDENTITY, |p| worlds[p]);
            let local = above.inverse() * bound(&worlds, &k.joints, &k.inverse_bind);
            if local.is_finite() {
                (t, q, s) = parts_of(&local);
            }
        }
        if let Some(GLightKind::Area { size, .. }) = n.light.map(|l| &doc.lights[l].kind) {
            s = DVec3::new(size[0], 1.0, size[1]);
        }
        let face = facing(n);
        let q = q * face;
        // A joint with a mesh of its own carries it one level below.
        let mesh_below = n.mesh.is_some() && joints.contains(&i);
        let sub = match (joints.contains(&i), n.mesh, n.camera, n.light) {
            (true, ..) => "LimbNode",
            (_, Some(_), ..) => "Mesh",
            (_, _, Some(_), _) => "Camera",
            (_, _, _, Some(_)) => "Light",
            _ => "Null",
        };
        let model = w.model(name, sub, t, q, s);
        models.push(model);
        let attribute = match sub {
            "LimbNode" => {
                let size = props(vec![double("Size", 5.0)]);
                Some(vec![size, text("TypeFlags", "Skeleton")])
            }
            "Null" => Some(vec![text("TypeFlags", "Null")]),
            "Camera" => n.camera.map(|c| lens(&doc.cameras[c])),
            "Light" => n.light.map(|l| lamp(&doc.lights[l])),
            _ => None,
        };
        if let Some(kids) = attribute {
            let a = w.add("NodeAttribute", name, "NodeAttribute", sub, kids);
            w.link(a, model);
            if let Some(l) = n.light.filter(|_| sub == "Light") {
                w.shines(l, a);
            }
        }
        if let Some(m) = n.mesh {
            let on = if mesh_below {
                let q = DQuat::IDENTITY;
                let below = w.model(GEOMETRY, "Mesh", DVec3::ZERO, q, DVec3::ONE);
                w.link(below, model);
                below
            } else {
                model
            };
            // How much a shape is on belongs to the geometry here, so each node that has
            // shapes needs its own.
            let own = !doc.meshes[m].shapes.is_empty();
            let key = (m, own.then_some(i));
            let shape = match shared.get(&key) {
                Some(shape) => shape.clone(),
                None => {
                    let made = w.geometry(&g.parts[m], n.weights.as_deref())?;
                    if n.skin.is_some() {
                        hung.push((i, m, made.id));
                    }
                    shared.insert(key, made.clone());
                    made
                }
            };
            w.link(shape.id, on);
            if let Some(c) = g.parts[m].material {
                w.link(materials[c], on);
            }
            for (c, _) in &g.parts[m].others {
                w.link(materials[*c], on);
            }
            let turned = g.channel(i, GPath::Weights).filter(|_| own);
            if let Some(c) = turned {
                for (k, channel) in shape.channels.into_iter().enumerate() {
                    let of = |(t, v): (&f64, &Vec<f64>)| (*t, vec![v[k] * 100.0]);
                    let keys: Keys = c.times.iter().zip(&c.values).map(of).collect();
                    let name = "DeformPercent";
                    w.curves(channel, name, name, &[name], &keys, c.step);
                }
            }
        }
        if skin.is_some() {
            continue;
        }
        w.moves(i, model, face);
    }
    for (i, up) in parent.iter().enumerate() {
        w.link(models[i], up.map_or(0, |p| models[p]));
    }

    // Skins: which points each joint moves, and where both stood when bound.
    // Programs take one such place for each joint. Where skins disagree about it, further joints
    // that go along with the first stand in for it.
    let mut poses: Vec<(i64, Vec<f64>)> = Vec::new();
    let mut stands: BTreeMap<usize, Vec<(i64, Vec<f64>)>> = BTreeMap::new();
    for (node, m, geometry) in hung {
        let (Some(k), Some(skin)) = (doc.nodes[node].skin, g.parts[m].skin) else {
            continue;
        };
        let k = &doc.skins[k];
        let base = bound(&worlds, &k.joints, &k.inverse_bind);
        let kids = vec![int("Version", 101), one("Link_DeformAcuracy", P::F64(50.0))];
        let name = &g.parts[m].id;
        let deformer = w.add("Deformer", name, "Deformer", "Skin", kids);
        w.link(deformer, geometry);
        for (j, joint) in k.joints.iter().enumerate() {
            let (mut at, mut weights) = (Vec::new(), Vec::new());
            for (v, (four, by)) in skin.joint_indices.iter().zip(&*skin.weights).enumerate() {
                let on: f32 = (0..4)
                    .filter(|c| four[*c] as usize == j)
                    .map(|c| by[c])
                    .sum();
                if on > 0.0 {
                    at.push(v as i32);
                    weights.push(f64::from(on));
                }
            }
            let inverse = DMat4::from_cols_array(&k.inverse_bind[j]);
            let stood = base * inverse.inverse();
            let stood = if stood.is_finite() {
                stood
            } else {
                worlds[*joint]
            };
            let stood = scaled(&stood.to_cols_array());
            let name = doc.nodes[*joint].name.as_deref().unwrap_or("joint");
            let known = stands.entry(*joint).or_default();
            let alike = |p: &&(i64, Vec<f64>)| {
                let near = |(k, (a, b)): (usize, (&f64, &f64))| {
                    (a - b).abs() <= if k < 12 { 1e-5 } else { 1e-3 }
                };
                at.is_empty() || p.1.iter().zip(&stood).enumerate().all(near)
            };
            let mover = match known.iter().find(alike) {
                Some(p) => p.0,
                None => {
                    let model = if known.is_empty() {
                        models[*joint]
                    } else {
                        let name = format!("{name}__{}", known.len() + 1);
                        let (o, one) = (DVec3::ZERO, DVec3::ONE);
                        let model = w.model(&name, "LimbNode", o, DQuat::IDENTITY, one);
                        let size = props(vec![double("Size", 5.0)]);
                        let kids = vec![size, text("TypeFlags", "Skeleton")];
                        let a = w.add("NodeAttribute", &name, "NodeAttribute", "LimbNode", kids);
                        w.link(a, model);
                        w.link(model, models[*joint]);
                        model
                    };
                    known.push((model, stood.clone()));
                    poses.push((model, stood.clone()));
                    model
                }
            };
            let kids = vec![
                int("Version", 100),
                e(
                    "UserData",
                    vec![P::Str(String::new()), P::Str(String::new())],
                    Vec::new(),
                ),
                one("Indexes", P::Ints(at)),
                list("Weights", weights),
                list("Transform", scaled(&k.inverse_bind[j])),
                list("TransformLink", stood),
            ];
            let cluster = w.add("Deformer", name, "SubDeformer", "Cluster", kids);
            w.link(cluster, deformer);
            w.link(mover, cluster);
        }
        poses.push((models[node], scaled(&base.to_cols_array())));
    }
    if !poses.is_empty() {
        let mut kids = vec![
            text("Type", "BindPose"),
            int("Version", 100),
            int("NbPoseNodes", poses.len() as i32),
        ];
        kids.extend(poses.into_iter().map(|(model, m)| {
            let kids = vec![one("Node", P::I64(model)), list("Matrix", m)];
            e("PoseNode", Vec::new(), kids)
        }));
        w.add("Pose", "BIND_POSES", "Pose", "BindPose", kids);
    }

    let mut warnings = g.warnings.clone();
    warnings.append(&mut w.warnings);
    if g.parts.iter().any(|p| !p.mesh.colors.is_empty()) {
        warnings.push(
            "colours painted on meshes are in the file; most programs show them only if the \
             material is set up to"
                .into(),
        );
    }
    let (objects, links, counts) = (w.objects, w.links, w.counts);
    let bytes = document(g.rate, (ticks(first), ticks(last)), objects, links, counts);
    if bytes.len() as u64 >= u64::from(u32::MAX) {
        return Err(ErrorInfo::new(
            ErrorCode::InvalidValue,
            "the scene is too large for one FBX file (4 GB)",
        ));
    }
    Ok(crate::Files {
        bytes,
        beside: Vec::new(),
        warnings,
    })
}

fn document(
    rate: f64,
    span: (i64, i64),
    objects: Vec<E>,
    links: Vec<E>,
    counts: BTreeMap<&'static str, i32>,
) -> Vec<u8> {
    // The rates with a number of their own; any other is written out.
    let known = [
        (60.0, 3),
        (30.0, 6),
        (25.0, 10),
        (24.0, 11),
        (120.0, 1),
        (50.0, 5),
    ];
    let mode = known.iter().find(|k| k.0 == rate).map_or(14, |k| k.1);
    let maker = "engine3d";
    let version = env!("CARGO_PKG_VERSION");
    let stamp = [
        ("Version", 1000),
        ("Year", 1970),
        ("Month", 1),
        ("Day", 1),
        ("Hour", 10),
        ("Minute", 0),
        ("Second", 0),
        ("Millisecond", 0),
    ];
    let words = |n: &str, v: &str| prop(n, "KString", "", "", vec![P::Str(v.into())]);
    let info = e(
        "SceneInfo",
        vec![
            P::Str("GlobalInfo\0\x01SceneInfo".into()),
            P::Str("UserData".into()),
        ],
        vec![
            text("Type", "UserData"),
            int("Version", 100),
            props(vec![
                words("DocumentUrl", "/scene.fbx"),
                words("SrcDocumentUrl", "/scene.fbx"),
                prop("Original", "Compound", "", "", Vec::new()),
                words("Original|ApplicationName", maker),
                words("Original|ApplicationVersion", version),
                prop("LastSaved", "Compound", "", "", Vec::new()),
                words("LastSaved|ApplicationName", maker),
                words("LastSaved|ApplicationVersion", version),
            ]),
        ],
    );
    let header = e(
        "FBXHeaderExtension",
        Vec::new(),
        vec![
            int("FBXHeaderVersion", 1003),
            int("FBXVersion", VERSION as i32),
            int("EncryptionType", 0),
            e(
                "CreationTimeStamp",
                Vec::new(),
                stamp.iter().map(|(n, v)| int(n, *v)).collect(),
            ),
            text("Creator", &format!("{maker} {version}")),
            info,
        ],
    );
    let settings = e(
        "GlobalSettings",
        Vec::new(),
        vec![
            int("Version", 1000),
            props(vec![
                whole("UpAxis", 1),
                whole("UpAxisSign", 1),
                whole("FrontAxis", 2),
                whole("FrontAxisSign", 1),
                whole("CoordAxis", 0),
                whole("CoordAxisSign", 1),
                whole("OriginalUpAxis", 1),
                whole("OriginalUpAxisSign", 1),
                double("UnitScaleFactor", 1.0),
                double("OriginalUnitScaleFactor", 1.0),
                prop(
                    "AmbientColor",
                    "ColorRGB",
                    "Color",
                    "",
                    vec![P::F64(0.0), P::F64(0.0), P::F64(0.0)],
                ),
                words("DefaultCamera", "Producer Perspective"),
                choice("TimeMode", mode),
                time("TimeSpanStart", span.0),
                time("TimeSpanStop", span.1),
                double("CustomFrameRate", rate),
            ]),
        ],
    );
    let documents = e(
        "Documents",
        Vec::new(),
        vec![
            int("Count", 1),
            e(
                "Document",
                vec![
                    P::I64(999_999),
                    P::Str("Scene".into()),
                    P::Str("Scene".into()),
                ],
                vec![
                    props(vec![
                        prop("SourceObject", "object", "", "", Vec::new()),
                        words("ActiveAnimStackName", "Scene"),
                    ]),
                    one("RootNode", P::I64(0)),
                ],
            ),
        ],
    );
    let total = 1 + counts.values().sum::<i32>();
    let mut kinds = vec![int("Version", 100), int("Count", total)];
    let of = |name: &str, n: i32| {
        let kids = vec![int("Count", n)];
        e("ObjectType", vec![P::Str(name.into())], kids)
    };
    kinds.push(of("GlobalSettings", 1));
    kinds.extend(counts.iter().map(|(k, n)| of(k, *n)));
    file(vec![
        header,
        one("FileId", P::Raw(FILE_ID.to_vec())),
        text("CreationTime", MADE),
        text("Creator", &format!("{maker} {version}")),
        settings,
        documents,
        e("References", Vec::new(), Vec::new()),
        e("Definitions", Vec::new(), kinds),
        e("Objects", Vec::new(), objects),
        e("Connections", Vec::new(), links),
        e(
            "Takes",
            Vec::new(),
            vec![text("Current", if span.1 > span.0 { "Scene" } else { "" })],
        ),
    ])
}

fn lens(c: &engine3d_import::document::GCamera) -> Vec<E> {
    // A 36 mm picture, 16 to 9.
    let (wide, high) = (36.0, 20.25);
    let long = high * 0.5 / (c.fov_y_deg.to_radians() * 0.5).tan();
    let across = 2.0 * (wide * 0.5 / long).atan().to_degrees();
    let mut flat = Vec::new();
    if let Some(m) = c.ortho_height {
        // As Blender writes and reads it: the width of the picture in metres.
        flat = vec![
            choice("CameraProjectionType", 1),
            double("OrthoZoom", m * wide / high),
        ];
    }
    vec![
        props(
            vec![
                choice("AspectRatioMode", 2),
                double("AspectWidth", 1920.0),
                double("AspectHeight", 1080.0),
                double("FilmWidth", wide / 25.4),
                double("FilmHeight", high / 25.4),
                double("FilmAspectRatio", wide / high),
                double("FilmOffsetX", c.shift[0] * high / 25.4),
                double("FilmOffsetY", c.shift[1] * high / 25.4),
                choice("ApertureMode", 3),
                choice("GateFit", 2),
                prop("FieldOfView", "FieldOfView", "", "A", vec![P::F64(across)]),
                prop("FocalLength", "Number", "", "A", vec![P::F64(long)]),
                double("NearPlane", c.near * CM),
                double("FarPlane", c.far * CM),
            ]
            .into_iter()
            .chain(flat)
            .collect(),
        ),
        text("TypeFlags", "Camera"),
        int("GeometryVersion", 124),
    ]
}

fn lamp(l: &engine3d_import::document::GLight) -> Vec<E> {
    let (kind, power, cone) = match l.kind {
        GLightKind::Point { lumens } => (0, lumens, None),
        GLightKind::Directional { lux } => (1, lux, None),
        GLightKind::Spot {
            lumens,
            angle_deg,
            blend,
        } => (2, lumens, Some((angle_deg, blend))),
        GLightKind::Area { lumens, .. } => (3, lumens, None),
    };
    let mut list = vec![
        choice("LightType", kind),
        yes("CastLight", true),
        color("Color", l.color),
        number("Intensity", power / LUMENS_PER_WATT * 100.0),
        choice("DecayType", if kind == 1 { 0 } else { 2 }),
        yes("CastShadows", l.shadows),
    ];
    if let Some((outer, blend)) = cone {
        list.push(number("InnerAngle", outer * (1.0 - blend)));
        list.push(number("OuterAngle", outer));
    }
    if kind == 3 {
        list.push(choice("AreaLightShape", 0));
    }
    vec![
        props(list),
        text("TypeFlags", "Light"),
        int("GeometryVersion", 124),
    ]
}

/// A mesh as written: its number and those of its shapes.
#[derive(Clone)]
struct Shape {
    id: i64,
    channels: Vec<i64>,
}

/// Makes a picture out of another.
type Make = Box<dyn Fn(&[u8]) -> Result<Vec<u8>, String>>;
/// What a picture is for, which one it is, what is done to it, and how.
type Slot = (&'static str, usize, String, Make);

/// Pictures by what they were made from.
#[derive(Default)]
struct Pictures {
    made: HashMap<(usize, String), i64>,
}

fn corner_uvs(mesh: &Mesh) -> Vec<f64> {
    let mut out = Vec::new();
    for f in mesh.faces.iter().filter(|f| f.indices.len() >= 3) {
        for k in 0..f.indices.len() {
            let uv = f.uvs.get(k).copied().unwrap_or([0.0, 0.0]);
            out.extend([f64::from(uv[0]), 1.0 - f64::from(uv[1])]);
        }
    }
    out
}

impl Writer<'_> {
    fn model(&mut self, name: &str, sub: &str, t: DVec3, q: DQuat, s: DVec3) -> i64 {
        let three = |n: &str, v: [f64; 3]| prop(n, n, "", "A", v.map(P::F64).into());
        let kids = vec![
            int("Version", 232),
            props(vec![
                three("Lcl Translation", (t * CM).to_array()),
                three("Lcl Rotation", degrees(q)),
                three("Lcl Scaling", s.to_array()),
                choice("InheritType", 1),
                whole("DefaultAttributeIndex", 0),
            ]),
            one("Shading", P::Bool(true)),
            text("Culling", "CullingOff"),
        ];
        self.add("Model", name, "Model", sub, kids)
    }

    fn moves(&mut self, node: usize, model: i64, face: DQuat) {
        let xyz = ["X", "Y", "Z"];
        let g = self.g;
        let plain = |c: &GChannel, by: f64| -> Keys {
            let of = |(t, v): (&f64, &Vec<f64>)| (*t, v.iter().map(|v| v * by).collect());
            c.times.iter().zip(&c.values).map(of).collect()
        };
        if let Some(c) = g.channel(node, GPath::Translation) {
            self.curves(model, "Lcl Translation", "T", &xyz, &plain(c, CM), c.step);
        }
        if let Some(c) = g.channel(node, GPath::Rotation) {
            let mut keys: Keys = Vec::new();
            for t in g.moments(c) {
                let q = DQuat::from_slice(&c.at(t)) * face;
                keys.push((t, unrolled(q, keys.last().map(|k| &k.1))));
            }
            self.curves(model, "Lcl Rotation", "R", &xyz, &keys, c.step);
        }
        let sized = g.doc.nodes[node].light.is_some();
        if let Some(c) = g.channel(node, GPath::Scale).filter(|_| !sized) {
            self.curves(model, "Lcl Scaling", "S", &xyz, &plain(c, 1.0), c.step);
        }
    }

    fn plain(&self, c: &GChannel, how: impl Fn(&[f64]) -> Vec<f64>) -> Keys {
        c.times
            .iter()
            .zip(&c.values)
            .map(|(t, v)| (*t, how(v)))
            .collect()
    }

    /// Brightness and colour of a light over time.
    fn shines(&mut self, light: usize, id: i64) {
        let (g, on) = (self.g, GTarget::Light(light));
        if let Some(c) = g.change(on, "brightness") {
            let keys = self.plain(c, |v| vec![v[0] / LUMENS_PER_WATT * 100.0]);
            self.curves(id, "Intensity", "Intensity", &["Intensity"], &keys, c.step);
        }
        if let Some(c) = g.change(on, "color") {
            let keys = self.plain(c, <[f64]>::to_vec);
            self.curves(id, "Color", "Color", &["X", "Y", "Z"], &keys, c.step);
        }
    }

    /// What a material changes over time.
    fn turns(&mut self, material: usize, id: i64) {
        let (g, on) = (self.g, GTarget::Material(material));
        let xyz = ["X", "Y", "Z"];
        if let Some(c) = g.change(on, "base_color") {
            let keys = self.plain(c, |v| v[..3].to_vec());
            self.curves(id, "DiffuseColor", "DiffuseColor", &xyz, &keys, c.step);
        }
        if let Some(c) = g.change(on, "emissive") {
            let most = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
            let keys = self.plain(c, |v| {
                let by = if most(v) > 0.0 { most(v) } else { 1.0 };
                v.iter().map(|v| v / by).collect()
            });
            self.curves(id, "EmissiveColor", "EmissiveColor", &xyz, &keys, c.step);
            let keys = self.plain(c, |v| vec![most(v)]);
            let name = "EmissiveFactor";
            self.curves(id, name, name, &[name], &keys, c.step);
        }
        if let Some(c) = g.change(on, "roughness") {
            let keys = self.plain(c, |v| vec![((1.0 - v[0]) * 10.0).powi(2)]);
            for name in ["Shininess", "ShininessExponent"] {
                self.curves(id, name, name, &[name], &keys, c.step);
            }
        }
        if let Some(c) = g.change(on, "metallic") {
            let keys = self.plain(c, <[f64]>::to_vec);
            let name = "ReflectionFactor";
            self.curves(id, name, name, &[name], &keys, c.step);
        }
        if let Some(c) = g.solid(material, MOST_CLEAR) {
            let keys = self.plain(&c, |v| vec![1.0 - v[0]]);
            let name = "TransparencyFactor";
            self.curves(id, name, name, &[name], &keys, c.step);
            let keys = self.plain(&c, <[f64]>::to_vec);
            self.curves(id, "Opacity", "Opacity", &["Opacity"], &keys, c.step);
        }
    }

    fn geometry(&mut self, part: &Part, on: Option<&[f64]>) -> Result<Shape, ErrorInfo> {
        let mesh = &*part.mesh;
        let points = mesh.positions.iter().flatten().map(|v| v * CM).collect();
        let mut corners: Vec<i32> = Vec::new();
        for f in mesh.faces.iter().filter(|f| f.indices.len() >= 3) {
            corners.extend(f.indices.iter().map(|i| *i as i32));
            // The last of each face is marked by being turned over.
            if let Some(last) = corners.last_mut() {
                *last = !*last;
            }
        }
        let layer = |name: &'static str, version: i32, title: &str, by: &str, how: &str| {
            let kids = vec![
                int("Version", version),
                text("Name", title),
                text("MappingInformationType", by),
                text("ReferenceInformationType", how),
            ];
            e(name, vec![P::I32(0)], kids)
        };
        let normals = part.normals.iter().flatten().map(|v| f64::from(*v));
        let mut n = layer("LayerElementNormal", 101, "", "ByPolygonVertex", "Direct");
        n.kids.push(list("Normals", normals.collect()));
        let mut u = layer("LayerElementUV", 101, "UVMap", "ByPolygonVertex", "Direct");
        u.kids.push(list("UV", corner_uvs(mesh)));
        let mut layers = vec![n];
        if mesh.faces.iter().any(|f| !f.uvs.is_empty()) {
            layers.push(u);
        }
        if !mesh.colors.is_empty() {
            let how = "IndexToDirect";
            let mut c = layer("LayerElementColor", 101, "Col", "ByPolygonVertex", how);
            let of = |c: &[f32; 3]| {
                let [r, g, b] = c.map(|v| image::to_srgb(f64::from(v)));
                [r, g, b, 1.0]
            };
            let all = mesh.colors.iter().flat_map(of).collect();
            c.kids.push(list("Colors", all));
            let at = corners.iter().map(|i| if *i < 0 { !*i } else { *i });
            c.kids.push(one("ColorIndex", P::Ints(at.collect())));
            layers.push(c);
        }
        let several = !part.others.is_empty();
        let by = if several { "ByPolygon" } else { "AllSame" };
        let mut m = layer("LayerElementMaterial", 101, "", by, "IndexToDirect");
        let mut which = vec![0; if several { mesh.faces.len() } else { 1 }];
        for (k, (_, faces)) in part.others.iter().enumerate() {
            faces.iter().for_each(|f| which[*f] = k as i32 + 1);
        }
        if several {
            let drawn = |f: &(i32, &engine3d_geometry::Face)| f.1.indices.len() >= 3;
            let all = which.into_iter().zip(&mesh.faces);
            which = all.filter(drawn).map(|f| f.0).collect();
        }
        m.kids.push(one("Materials", P::Ints(which)));
        layers.push(m);
        let named = layers.iter().map(|l| {
            let kids = vec![text("Type", l.name), int("TypedIndex", 0)];
            e("LayerElement", Vec::new(), kids)
        });
        let mut top = vec![int("Version", 100)];
        top.extend(named);
        let mut kids = vec![
            int("GeometryVersion", 124),
            list("Vertices", points),
            one("PolygonVertexIndex", P::Ints(corners)),
        ];
        kids.extend(layers);
        kids.push(e("Layer", vec![P::I32(0)], top));
        let id = self.add("Geometry", &part.id, "Geometry", "Mesh", kids);
        let mut channels = Vec::new();
        if let Some(shapes) = &part.shapes {
            let deformer = self.add("Deformer", &part.id, "Deformer", "BlendShape", {
                vec![int("Version", 100)]
            });
            self.link(deformer, id);
            for (k, (name, by)) in shapes.iter().enumerate() {
                let on = on.and_then(|w| w.get(k)).copied().unwrap_or(0.0);
                channels.push(self.shape(deformer, name, by, on));
            }
        }
        if let Some(moves) = &part.moves {
            if !moves.skins.is_empty() {
                self.warnings.push(format!(
                    "mesh '{}' is a liquid, which FBX cannot animate: only its last shape is in \
                     the file; USD can",
                    part.id
                ));
                return Ok(Shape { id, channels });
            }
            let stays = moves.stays();
            self.moved += stays.unwrap_or(moves.keys.len() * mesh.positions.len()) * 3;
            if self.moved > MOST_MOVED {
                return Err(ErrorInfo::new(
                    ErrorCode::InvalidValue,
                    format!(
                        "mesh '{}' moves through too many shapes for FBX, which keeps one for \
                         each key",
                        part.id
                    ),
                )
                .with_hint("Export usdz, which has moving points, bake fewer keys, or set animation to false."));
            }
            // One shape for each key, on at its time alone; or what it changes, on from then.
            let deformer = self.add("Deformer", &part.id, "Deformer", "BlendShape", {
                vec![int("Version", 100)]
            });
            self.link(deformer, id);
            let at =
                |t: i64| self.g.rate.recip() * t as f64 / engine3d_scene::TICKS_PER_FRAME as f64;
            let times: Vec<f64> = moves.keys.iter().map(|k| at(k.0)).collect();
            for (k, (tick, points)) in moves.keys.iter().enumerate() {
                let by: Vec<[f32; 3]> = if stays.is_some() && k > 0 {
                    let last = &moves.keys[k - 1].1;
                    let pairs = points.iter().zip(last);
                    pairs.map(|(a, b)| [0, 1, 2].map(|i| a[i] - b[i])).collect()
                } else {
                    let pairs = points.iter().zip(&mesh.positions);
                    pairs
                        .map(|(a, b)| [0, 1, 2].map(|i| (f64::from(a[i]) - b[i]) as f32))
                        .collect()
                };
                let name = format!("frame {}", tick / engine3d_scene::TICKS_PER_FRAME);
                let on = f64::from(u8::from(k == 0));
                let channel = self.shape(deformer, &name, &by, on);
                let mut keys: Keys = Vec::new();
                for (j, on) in [(k.wrapping_sub(1), 0.0), (k, 100.0), (k + 1, 0.0)] {
                    if j > k && stays.is_some() {
                        break;
                    }
                    keys.extend(times.get(j).map(|t| (*t, vec![on])));
                }
                let name = "DeformPercent";
                self.curves(channel, name, name, &[name], &keys, false);
            }
        }
        Ok(Shape { id, channels })
    }

    /// One blend shape, of the points that it moves. Returns its channel.
    fn shape(&mut self, deformer: i64, name: &str, by: &[[f32; 3]], on: f64) -> i64 {
        let moved = by.iter().enumerate().filter(|(_, d)| **d != [0.0; 3]);
        let (mut at, mut to) = (Vec::new(), Vec::new());
        for (i, d) in moved {
            at.push(i as i32);
            to.extend(d.map(|v| f64::from(v) * CM));
        }
        // Blender refuses a file with a shape of no points at all.
        if at.is_empty() {
            at.push(0);
            to.extend([0.0; 3]);
        }
        let flat = vec![0.0; to.len()];
        let kids = vec![
            int("Version", 100),
            one("Indexes", P::Ints(at)),
            list("Vertices", to),
            list("Normals", flat),
        ];
        let shape = self.add("Geometry", name, "Geometry", "Shape", kids);
        let kids = vec![
            int("Version", 100),
            props(vec![number("DeformPercent", on * 100.0)]),
            one("DeformPercent", P::F64(on * 100.0)),
            list("FullWeights", vec![100.0]),
        ];
        let channel = self.add("Deformer", name, "SubDeformer", "BlendShapeChannel", kids);
        self.link(channel, deformer);
        self.link(shape, channel);
        channel
    }

    fn material(
        &mut self,
        index: usize,
        m: &GMaterial,
        seen: &mut Pictures,
    ) -> Result<i64, ErrorInfo> {
        let name = m.name.as_deref().unwrap_or("material");
        let picture = |slot: &str| m.textures.iter().find(|t| t.0 == slot).map(|t| t.1);
        let base = [m.base_color[0], m.base_color[1], m.base_color[2]];
        // See-through here takes the highlights along: wholly clear glass would be gone.
        let clear = m.transmission.min(MOST_CLEAR);
        let through = 1.0 - m.base_color[3].clamp(0.0, 1.0) * (1.0 - clear);
        let glow = m.emissive.iter().copied().fold(0.0, f64::max);
        let tone = if glow > 0.0 {
            m.emissive.map(|e| e / glow)
        } else {
            [0.0; 3]
        };
        // How smooth it is, as the square of ten times that.
        let shine = ((1.0 - m.roughness) * 10.0).powi(2);
        if m.alpha_cutoff.is_some() {
            self.warnings.push(format!(
                "material '{name}': the holes in its picture are in the picture only; switch \
                 on its alpha after import"
            ));
        }
        if m.transmission > 0.0 {
            self.warnings.push(format!(
                "material '{name}' is glass; FBX has only see-through, which does not bend the light"
            ));
        }
        if m.finish.coat > 0.0 || m.finish.sheen != [0.0; 3] || m.finish.subsurface > 0.0 {
            self.warnings.push(format!(
                "material '{name}': FBX has no fields for coat, sheen and light under the \
                 surface; only this engine reads them back"
            ));
        }
        let mut finish = Vec::new();
        if m.finish != Finish::default() {
            let numbers = FINISH.iter().zip(m.finish.numbers());
            finish.extend(numbers.map(|(name, v)| number(name, v)));
        }
        let kids = vec![
            int("Version", 102),
            text("ShadingModel", "phong"),
            int("MultiLayer", 0),
            props({
                let mut all = vec![
                    color("DiffuseColor", base),
                    number("DiffuseFactor", 1.0),
                    color("EmissiveColor", tone),
                    number("EmissiveFactor", glow),
                    color("AmbientColor", [0.0; 3]),
                    color("TransparentColor", [1.0; 3]),
                    number("TransparencyFactor", through),
                    number("Opacity", 1.0 - through),
                    color("SpecularColor", [1.0; 3]),
                    number("SpecularFactor", 0.25),
                    number("Shininess", shine),
                    number("ShininessExponent", shine),
                    color("ReflectionColor", [1.0; 3]),
                    number("ReflectionFactor", m.metallic),
                    // For this engine alone.
                    number(GLASS, m.transmission),
                    number(IOR, m.ior),
                    number(TWO_SIDED, f64::from(u8::from(m.double_sided))),
                ];
                all.extend(finish);
                all
            }),
        ];
        let id = self.add("Material", name, "Material", "", kids);
        let packed = picture("metallic_roughness");
        let same = |v: [f64; 3]| v.iter().all(|v| (v - 1.0).abs() < 1e-6);
        let mut slots: Vec<Slot> = Vec::new();
        let mut add = |to, i: Option<usize>, how: String, make: Make| {
            slots.extend(i.map(|i| (to, i, how, make)));
        };
        let as_is = || -> Make { Box::new(|b: &[u8]| Ok(b.to_vec())) };
        if same(base) {
            add(
                "DiffuseColor",
                picture("base_color"),
                String::new(),
                as_is(),
            );
        } else {
            let how = format!(
                "_{:02x}{:02x}{:02x}",
                hex(base[0]),
                hex(base[1]),
                hex(base[2])
            );
            let make = Box::new(move |b: &[u8]| image::tint(b, base));
            add("DiffuseColor", picture("base_color"), how, make);
        }
        let (rough, metal) = (m.roughness, m.metallic);
        for (to, channel, by, title) in [
            ("ShininessExponent", 1, rough, "rough"),
            ("ReflectionFactor", 2, metal, "metal"),
        ] {
            let how = format!("_{title}{:02x}", hex(by));
            let make = Box::new(move |b: &[u8]| image::grey(b, channel, by));
            add(to, packed, how, make);
        }
        add("NormalMap", picture("normal"), String::new(), as_is());
        add("EmissiveColor", picture("emissive"), String::new(), as_is());
        let (place, exact) = lie(&m.place);
        if !slots.is_empty() {
            if !exact {
                self.warnings.push(format!(
                    "material '{name}': FBX cannot turn pictures that repeat more often one way \
                     than the other; they are a little off"
                ));
            }
            if place[1][2].abs() > 1e-9 {
                self.warnings.push(format!(
                    "material '{name}': its pictures are turned, which Blender reads wrongly \
                     from FBX (degrees as radians); GLB and USD come out right there"
                ));
            }
            if !self.g.places(index).is_empty() {
                self.warnings.push(format!(
                    "material '{name}': its pictures move over it here, but not in the file"
                ));
            }
        }
        for (to, i, how, make) in slots {
            let key = (i, format!("{how} {place:?}"));
            let texture = match seen.made.get(&key) {
                Some(t) => *t,
                None => {
                    let t = self.texture(i, &how, &make, &place)?;
                    seen.made.insert(key, t);
                    t
                }
            };
            self.link_to(texture, id, to);
        }
        Ok(id)
    }

    fn texture(
        &mut self,
        image: usize,
        how: &str,
        make: &Make,
        place: &[[f64; 3]; 3],
    ) -> Result<i64, ErrorInfo> {
        let img = &self.g.doc.images[image];
        let name = img.name.as_deref().unwrap_or("picture");
        let name = format!("{name}{how}");
        let file = format!("{name}.png");
        let bytes = make(img.png.as_deref().unwrap_or_default())
            .map_err(|e| ErrorInfo::new(ErrorCode::Internal, format!("texture '{name}': {e}")))?;
        let words = |n: &str| prop(n, "KString", "XRefUrl", "", vec![P::Str(file.clone())]);
        let kids = vec![
            text("Type", "Clip"),
            props(vec![words("Path"), words("RelPath")]),
            int("UseMipMap", 0),
            text("Filename", &file),
            text("RelativeFilename", &file),
            one("Content", P::Raw(bytes)),
        ];
        let video = self.add("Video", &name, "Video", "Clip", kids);
        let kids = vec![
            text("Type", "TextureVideoClip"),
            int("Version", 202),
            text("TextureName", &format!("{name}\0\x01Texture")),
            props({
                let mut all = vec![
                    yes("UseMaterial", true),
                    prop("UVSet", "KString", "", "", vec![P::Str("UVMap".into())]),
                ];
                let names = ["Translation", "Rotation", "Scaling"];
                if *place != PLAIN {
                    all.extend(
                        names
                            .iter()
                            .zip(place)
                            .map(|(name, v)| prop(name, "Vector", "", "A", v.map(P::F64).into())),
                    );
                }
                all
            }),
            text("Media", &format!("{name}\0\x01Video")),
            text("FileName", &file),
            text("RelativeFilename", &file),
            e("ModelUVTranslation", vec![P::F64(0.0), P::F64(0.0)], vec![]),
            e("ModelUVScaling", vec![P::F64(1.0), P::F64(1.0)], vec![]),
            text("Texture_Alpha_Source", "None"),
        ];
        let texture = self.add("Texture", &name, "Texture", "", kids);
        self.link(video, texture);
        Ok(texture)
    }
}

const PLAIN: [[f64; 3]; 3] = [[0.0; 3], [0.0; 3], [1.0; 3]];

/// Translation, rotation and scaling of a texture as FBX programs take them: moved back, then
/// turned, then repeated; and whether that says it exactly.
fn lie(p: &UvPlace) -> ([[f64; 3]; 3], bool) {
    if p.is_plain() {
        return (PLAIN, true);
    }
    let (shift, turn, [a, b]) = p.to_bottom();
    let (s, c) = turn.sin_cos();
    // First repeated, then turned, as here.
    let m = [[c * a, -s * b], [s * a, c * b]];
    let det = a * b;
    let back = [
        (m[1][1] * shift[0] - m[0][1] * shift[1]) / det,
        (m[0][0] * shift[1] - m[1][0] * shift[0]) / det,
    ];
    let mut by = [
        m[0][0].hypot(m[0][1]),
        m[1][0].hypot(m[1][1]) * det.signum(),
    ];
    let mut turned = (m[1][0] / by[1]).atan2(m[0][0] / by[0]).to_degrees();
    if turned.abs() > 90.0 + 1e-9 {
        // The same with less turning, or none.
        by = by.map(|v| -v);
        turned -= 180.0f64.copysign(turned);
    }
    let skew = m[0][0] * m[1][0] + m[0][1] * m[1][1];
    let place = [
        [-back[0] + 0.0, -back[1] + 0.0, 0.0],
        [0.0, 0.0, turned],
        [by[0], by[1], 1.0],
    ];
    (place, skew.abs() < 1e-6 * det.abs())
}

fn hex(v: f64) -> u8 {
    (image::to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    /// Whether a repeat runs across from the first table of code lengths into the second, in the
    /// first block of a zlib stream.
    fn crosses(zlib: &[u8]) -> bool {
        const ORDER: [usize; 19] = [
            16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
        ];
        let data = &zlib[2..];
        let mut at = 0;
        let mut bits = |n: usize| {
            let v = (0..n).fold(0, |v, i| {
                let bit = usize::from(data[(at + i) / 8] >> ((at + i) % 8) & 1);
                v | bit << i
            });
            at += n;
            v
        };
        bits(1);
        if bits(2) != 2 {
            return false;
        }
        let (letters, far, count) = (bits(5) + 257, bits(5) + 1, bits(4) + 4);
        let mut lengths = [0; 19];
        for k in &ORDER[..count] {
            lengths[*k] = bits(3);
        }
        let mut done = 0;
        while done < letters + far {
            let (mut code, mut first, mut found) = (0, 0, None);
            for len in 1..8 {
                code = code << 1 | bits(1);
                let own: Vec<usize> = (0..19).filter(|k| lengths[*k] == len).collect();
                if code < first + own.len() {
                    found = Some(own[code - first]);
                    break;
                }
                first = (first + own.len()) << 1;
            }
            let run = match found.expect("a code") {
                16 => 3 + bits(2),
                17 => 3 + bits(3),
                18 => 11 + bits(7),
                _ => 1,
            };
            if done < letters && done + run > letters {
                return true;
            }
            done += run;
        }
        false
    }

    /// Heights of a walking foot, as another packer writes them and Blender does not read them.
    const REFUSED: [u8; 57] = [
        120, 156, 141, 142, 187, 9, 0, 48, 8, 68, 221, 33, 19, 164, 73, 145, 41, 51, 77, 192, 45,
        21, 84, 208, 194, 31, 60, 196, 194, 123, 7, 144, 207, 94, 31, 121, 61, 163, 187, 167, 232,
        159, 119, 4, 167, 112, 110, 213, 37, 201, 28, 249, 9, 67, 199, 32, 32,
    ];

    #[test]
    fn numbers_are_packed_as_blender_reads_them() {
        assert!(crosses(&REFUSED), "the check finds nothing");
        let foot = miniz_oxide::inflate::decompress_to_vec_zlib(&REFUSED).unwrap();
        let more = (0..400).map(|i| {
            (0..61 + i % 7)
                .map(|k| ((k * (i + 3)) as f32 * 0.013).sin() * (k / 9) as f32)
                .flat_map(f32::to_le_bytes)
                .collect()
        });
        for plain in std::iter::once(foot).chain(more) {
            let own = super::zip(&plain).unwrap();
            assert!(!crosses(&own));
            let back = miniz_oxide::inflate::decompress_to_vec_zlib(&own).unwrap();
            assert_eq!(back, plain);
        }
    }
}
