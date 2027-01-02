//! Blender's own files, so that a scene opens there by a double click: objects, meshes,
//! materials with their nodes and pictures, lights, cameras, rigs and everything that moves.
//! Written as Blender 4.0 would; later ones bring such files up to date as they open them.
//!
//! Written from what such files say about themselves and from experiments. None of Blender's
//! code is used, and Blender need not be there.

mod file;
mod look;
mod rig;
mod shape;

use crate::gather::{gather, parts_of, Gathered};
use engine3d_import::document::{Document, GChannel, GLightKind, GPath, GTarget};
use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_scene::Scene;
use file::{fit, Out, Rec};
use glam::{DMat4, DQuat, DVec3};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, PI};

const LUMENS_PER_WATT: f64 = 683.0;

/// Places in Blender, whose Z is up and whose Y goes away from the one who looks.
fn place(v: [f64; 3]) -> DVec3 {
    DVec3::new(v[0], -v[2], v[1])
}
fn turn(q: &[f64]) -> DQuat {
    DQuat::from_xyzw(q[0], -q[2], q[1], q[3]).normalize()
}
fn size(s: &[f64]) -> DVec3 {
    DVec3::new(s[0], s[2], s[1])
}
fn matrix(m: &DMat4) -> DMat4 {
    let p = DMat4::from_rotation_x(FRAC_PI_2);
    p * *m * p.inverse()
}

/// Cameras and lights look along -Z there too, but that is down.
fn facing() -> DQuat {
    DQuat::from_rotation_x(FRAC_PI_2)
}

/// A number over time.
struct Curve {
    path: String,
    index: usize,
    /// Frames and values.
    keys: Vec<(f64, f64)>,
    step: bool,
}

/// How things move, kept until the end: it has names of its own.
struct Action {
    at: u64,
    name: String,
    code: [u8; 2],
    curves: Vec<Curve>,
}

struct Writer<'a> {
    g: &'a Gathered<'a>,
    out: Out,
    names: HashSet<String>,
    actions: Vec<Action>,
    warnings: Vec<String>,
    /// What lamps are multiplied by, so that the picture is neither dark nor white without
    /// setting the exposure.
    light: f64,
    /// By day, or with no lights at all: the sky is bright.
    day: bool,
    objects: Vec<u64>,
    looks: HashMap<(Option<usize>, bool), u64>,
    pictures: HashMap<(usize, bool), u64>,
    moved: usize,
}

/// An object before it is written.
struct Object<'a> {
    at: u64,
    name: &'a str,
    /// The number Blender has for what it is.
    kind: i64,
    data: u64,
    parent: Option<Hung>,
    place: (DVec3, DQuat, DVec3),
    materials: usize,
    /// The armature that bends it.
    bent: u64,
    curves: Vec<Curve>,
    /// Lamps shine out of it.
    bulb: bool,
}

/// What an object hangs on: another, or a bone of it, and how it sits there.
#[derive(Clone)]
struct Hung {
    on: u64,
    bone: Option<String>,
    sits: DMat4,
}

const EMPTY: i64 = 0;
const MESH: i64 = 1;
const LAMP: i64 = 10;
const CAMERA: i64 = 11;
const ARMATURE: i64 = 25;

impl Writer<'_> {
    /// A name nobody else of its kind has, with the two letters of the kind before it.
    fn name(&mut self, code: &str, want: &str) -> String {
        let want = if want.is_empty() { "thing" } else { want };
        let mut name = format!("{code}{}", fit(want, 63));
        let mut k = 1;
        while !self.names.insert(name.clone()) {
            name = format!("{code}{}.{k:03}", fit(want, 56));
            k += 1;
        }
        name
    }

    fn frame(&self, seconds: f64) -> f64 {
        seconds * self.g.rate
    }

    /// One curve for each part of a value.
    fn curves(&self, path: &str, c: &GChannel, how: impl Fn(&[f64]) -> Vec<f64>) -> Vec<Curve> {
        let all: Vec<(f64, Vec<f64>)> = (c.times.iter().zip(&c.values))
            .map(|(t, v)| (self.frame(*t), how(v)))
            .collect();
        split(path, &all, c.step)
    }

    /// Makes something move; returns what it points to for that.
    fn moves(&mut self, code: &[u8; 2], name: &str, mut curves: Vec<Curve>) -> u64 {
        // What stays is told once: it need not be as the thing itself is.
        for c in &mut curves {
            if c.keys.iter().all(|k| (k.1 - c.keys[0].1).abs() < 1e-9) {
                c.keys.truncate(1);
            }
        }
        if curves.is_empty() {
            return 0;
        }
        let name = self.name("AC", &format!("{}Action", fit(name, 50)));
        let action = self.out.place();
        self.actions.push(Action {
            at: action,
            name,
            code: *code,
            curves,
        });
        let at = self.out.place();
        let rec = Rec::new("AnimData")
            .p("action", action)
            .f("act_influence", &[1.0]);
        self.out.data(at, &rec);
        at
    }

    fn actions(&mut self) {
        for a in std::mem::take(&mut self.actions) {
            let mut all = Vec::new();
            for c in &a.curves {
                let path = self.out.raw(format!("{}\0", c.path).as_bytes());
                let keys: Vec<Rec> = (0..c.keys.len())
                    .map(|k| {
                        let (t, v) = c.keys[k];
                        let third = |o: Option<&(f64, f64)>, or: f64| match o {
                            Some((a, b)) => (t + (a - t) / 3.0, v + (b - v) / 3.0),
                            None => (t + or, v),
                        };
                        let before = third(k.checked_sub(1).and_then(|k| c.keys.get(k)), -1.0);
                        let after = third(c.keys.get(k + 1), 1.0);
                        let three = [before, (t, v), after].map(|p| [p.0, p.1, 0.0]);
                        // Held until the next, or straight to it.
                        Rec::new("BezTriple")
                            .f("vec", three.as_flattened())
                            .i("ipo", &[i64::from(!c.step)])
                            .i("h1", &[2])
                            .i("h2", &[2])
                    })
                    .collect();
                let at = self.out.place();
                self.out.many(at, &keys);
                all.push(
                    Rec::new("FCurve")
                        .p("bezt", at)
                        .i("totvert", &[keys.len() as i64])
                        .i("flag", &[1])
                        .p("rna_path", path)
                        .i("array_index", &[c.index as i64]),
                );
            }
            let list = self.out.list(all);
            let code = i64::from(u16::from_le_bytes(a.code));
            let rec = Rec::new("bAction")
                .s("id.name", &a.name)
                .i("id.us", &[1])
                .l("curves", &list)
                .i("idroot", &[code]);
            self.out.id(b"AC", a.at, &rec);
        }
    }

    /// Where a node goes over time; a light or camera is turned to what it looks along.
    fn goes(&self, node: usize, face: DQuat) -> Vec<Curve> {
        let g = self.g;
        let mut out = Vec::new();
        if let Some(c) = g.channel(node, GPath::Translation) {
            let how = |v: &[f64]| place([v[0], v[1], v[2]]).to_array().to_vec();
            out.extend(self.curves("location", c, how));
        }
        if let Some(c) = g.channel(node, GPath::Rotation) {
            let keys = self.turns(c, |q| q * face);
            out.extend(split("rotation_quaternion", &keys, c.step));
        }
        if let Some(c) = g.channel(node, GPath::Scale) {
            let how = |v: &[f64]| size(v).to_array().to_vec();
            out.extend(self.curves("scale", c, how));
        }
        out
    }

    /// Turns at their keys, and between keys that are far apart; each on the near side of the
    /// one before, since the four numbers are blended one by one.
    fn turns(&self, c: &GChannel, how: impl Fn(DQuat) -> DQuat) -> Vec<(f64, Vec<f64>)> {
        let mut times = Vec::with_capacity(c.times.len());
        for (k, t) in c.times.iter().enumerate() {
            if k > 0 && !c.step {
                let [a, b] = [k - 1, k].map(|k| DQuat::from_slice(&c.values[k]));
                let (from, long) = (c.times[k - 1], t - c.times[k - 1]);
                let angle = 2.0 * a.dot(b).abs().min(1.0).acos();
                let most = (long * self.g.rate).ceil().max(1.0);
                let parts = (angle / 0.2).ceil().clamp(1.0, most) as usize;
                times.extend((1..parts).map(|i| from + long * i as f64 / parts as f64));
            }
            times.push(*t);
        }
        let mut last: Option<DQuat> = None;
        let mut out = Vec::with_capacity(times.len());
        for t in times {
            let mut q = how(turn(&c.at(t)));
            if last.is_some_and(|l| l.dot(q) < 0.0) {
                q = -q;
            }
            last = Some(q);
            out.push((self.frame(t), vec![q.w, q.x, q.y, q.z]));
        }
        out
    }

    fn object(&mut self, o: Object, rig: Option<&rig::Rig>) {
        let name = self.name("OB", o.name);
        let (t, q, s) = o.place;
        let nothing = vec![0u8; 8 * o.materials];
        let mat = self.out.raw(&nothing);
        let bits = self.out.raw(&vec![0u8; o.materials]);
        let adt = self.moves(b"OB", o.name, o.curves);
        let mut modifiers = Vec::new();
        if o.bent != 0 {
            let rec = Rec::new("ArmatureModifierData")
                .i("modifier.type", &[8])
                .i("modifier.mode", &[3])
                .i("modifier.ui_expand_flag", &[1])
                .s("modifier.name", "Armature")
                .i("deformflag", &[1])
                .p("object", o.bent);
            let at = self.out.place();
            self.out.data(at, &rec);
            modifiers.push(at);
        }
        let one = DMat4::IDENTITY.to_cols_array();
        let mut rec = Rec::new("Object")
            .s("id.name", &name)
            .i("id.us", &[1])
            .p("adt", adt)
            .i("type", &[o.kind])
            .p("data", o.data)
            .l("modifiers", &modifiers)
            .p("mat", mat)
            .p("matbits", bits)
            .i("totcol", &[o.materials as i64])
            .i("actcol", &[o.materials.min(1) as i64])
            .f("loc", &t.to_array())
            .f("size", &s.to_array())
            .f("dscale", &[1.0; 3])
            .f("quat", &[q.w, q.x, q.y, q.z])
            .f("dquat", &[1.0])
            .f("rotAxis", &[0.0, 1.0])
            .f("drotAxis", &[0.0, 1.0])
            .f("obmat", &one)
            .f("parentinv", &one)
            // By four numbers, not by angles.
            .i("rotmode", &[0])
            .i("dt", &[5])
            .i("empty_drawtype", &[2])
            // Lamps themselves are not seen here either, and bulbs throw no shadow.
            .i(
                "restrictflag",
                &[match o.kind {
                    LAMP => 8,
                    _ if o.bulb => 256,
                    _ => 0,
                }],
            )
            .f("empty_drawsize", &[0.1])
            .f("col", &[1.0; 4])
            .i("shapenr", &[1]);
        if let Some(p) = &o.parent {
            rec = rec
                .p("parent", p.on)
                .f("parentinv", &p.sits.to_cols_array());
            if let Some(b) = &p.bone {
                rec = rec.i("partype", &[7]).s("parsubstr", b);
            }
        }
        if let Some(rig) = rig {
            rec = self.pose(rec, rig);
        }
        self.out.id(b"OB", o.at, &rec);
        self.objects.push(o.at);
    }

    fn camera(&mut self, k: usize) -> u64 {
        let c = &self.g.doc.cameras[k];
        let name = self.name("CA", c.name.as_deref().unwrap_or("camera"));
        let high = 24.0;
        let long = high * 0.5 / (c.fov_y_deg.to_radians() * 0.5).tan();
        let at = self.out.place();
        let rec = Rec::new("Camera")
            .s("id.name", &name)
            .i("id.us", &[1])
            .i("type", &[i64::from(c.ortho_height.is_some())])
            .i("flag", &[4])
            .f("passepartalpha", &[0.5])
            .f("clipsta", &[c.near])
            .f("clipend", &[c.far])
            .f(
                "lens",
                &[if c.ortho_height.is_some() { 50.0 } else { long }],
            )
            .f("ortho_scale", &[c.ortho_height.unwrap_or(6.0)])
            .f("shiftx", &[c.shift[0]])
            .f("shifty", &[c.shift[1]])
            .f("drawsize", &[0.5])
            .f("sensor_x", &[36.0])
            .f("sensor_y", &[high])
            // What is seen from bottom to top stays, whatever the shape of the picture.
            .i("sensor_fit", &[2])
            .i("panorama_type", &[2])
            .f("dof.focus_distance", &[10.0])
            .f("dof.aperture_fstop", &[2.8])
            .f("dof.aperture_ratio", &[1.0]);
        self.out.id(b"CA", at, &rec);
        at
    }

    fn lamp(&mut self, k: usize) -> u64 {
        let g = self.g;
        let l = &g.doc.lights[k];
        let plain = l.name.as_deref().unwrap_or("light");
        let name = self.name("LA", plain);
        let by = self.light / LUMENS_PER_WATT;
        let (kind, power) = match l.kind {
            GLightKind::Point { lumens } => (0, lumens),
            GLightKind::Directional { lux } => (1, lux),
            GLightKind::Spot { lumens, .. } => (2, lumens),
            GLightKind::Area { lumens, .. } => (4, lumens),
        };
        let mut curves = Vec::new();
        let on = GTarget::Light(k);
        if let Some(c) = g.change(on, "brightness") {
            curves.extend(self.curves("energy", c, |v| vec![v[0] * by]));
        }
        if let Some(c) = g.change(on, "color") {
            curves.extend(self.curves("color", c, <[f64]>::to_vec));
        }
        let adt = self.moves(b"LA", plain, curves);
        let (mut cone, mut soft) = (FRAC_PI_2 / 2.0, 0.15);
        let mut wide = [0.25; 2];
        match l.kind {
            GLightKind::Spot {
                angle_deg, blend, ..
            } => {
                cone = angle_deg.to_radians();
                // The soft edge is a share of the cosines there and goes over evenly from both
                // sides, so the same light comes through with more of it.
                let (edge, clear) = ((cone / 2.0).cos(), (cone / 2.0 * (1.0 - blend)).cos());
                soft = ((clear - edge) / (1.0 - edge).max(1e-9) / 0.75).min(1.0);
            }
            GLightKind::Area { size, .. } => wide = size,
            _ => {}
        }
        let at = self.out.place();
        let rec = Rec::new("Lamp")
            .s("id.name", &name)
            .i("id.us", &[1])
            .p("adt", adt)
            .i("type", &[kind])
            .i("mode", &[i64::from(l.shadows)])
            .f("r", &[l.color[0]])
            .f("g", &[l.color[1]])
            .f("b", &[l.color[2]])
            .f("energy_new", &[power * by])
            .f("radius", &[l.radius.unwrap_or(0.0)])
            .f("spotsize", &[cone])
            .f("spotblend", &[soft])
            .i("area_shape", &[1])
            .f("area_size", &[wide[0]])
            .f("area_sizey", &[wide[1]])
            .f("area_sizez", &[0.25])
            .f("area_spread", &[PI])
            .f("sun_angle", &[0.009_3])
            .f("bias", &[1.0])
            .f("clipsta", &[0.05])
            .f("clipend", &[40.0])
            .f("cascade_max_dist", &[200.0])
            .f("cascade_exponent", &[0.8])
            .f("cascade_fade", &[0.1])
            .i("cascade_count", &[4])
            .f("contact_dist", &[0.2])
            .f("contact_bias", &[0.03])
            .f("contact_thickness", &[0.2])
            .f("diff_fac", &[1.0])
            .f("volume_fac", &[1.0])
            .f("spec_fac", &[1.0])
            .f("att_dist", &[40.0])
            .f("shadow_softness_factor", &[1.0])
            .f("shadow_trace_distance", &[10.0]);
        self.out.id(b"LA", at, &rec);
        at
    }
}

/// Curves of the parts of a value.
fn split(path: &str, all: &[(f64, Vec<f64>)], step: bool) -> Vec<Curve> {
    let parts = all.first().map_or(0, |k| k.1.len());
    let one = |index: usize| Curve {
        path: path.to_owned(),
        index,
        keys: all.iter().map(|(t, v)| (*t, v[index])).collect(),
        step,
    };
    (0..parts).map(one).collect()
}

/// What lamps are multiplied by. By day the sun is as bright as people set it there; without
/// one, a room is lit as its own exposure would have it here.
fn lit(g: &Gathered) -> (f64, bool) {
    let suns = g.doc.lights.iter().filter_map(|l| match l.kind {
        GLightKind::Directional { lux } => Some(lux),
        _ => None,
    });
    let most = suns.fold(0.0, f64::max);
    if most > 1.0 {
        (3.5 * LUMENS_PER_WATT / most, true)
    } else {
        (20.0, g.doc.lights.is_empty())
    }
}

/// Whether the first camera stands in a room: what it would see of the sky is nearly all behind
/// walls and a ceiling.
fn indoors(doc: &Document) -> bool {
    let mut worlds = vec![DMat4::IDENTITY; doc.nodes.len()];
    let mut open: Vec<(usize, DMat4)> = doc.roots.iter().map(|r| (*r, DMat4::IDENTITY)).collect();
    while let Some((i, up)) = open.pop() {
        worlds[i] = up * doc.nodes[i].matrix();
        open.extend(doc.nodes[i].children.iter().map(|c| (*c, worlds[i])));
    }
    let Some(eye) = doc.nodes.iter().position(|n| n.camera.is_some()) else {
        return false;
    };
    let eye = worlds[eye].w_axis.truncate();
    const RAYS: usize = 40;
    let rays: Vec<DVec3> = (0..RAYS)
        .map(|k| {
            let y = (k as f64 + 0.5) / RAYS as f64;
            let (s, c) = (k as f64 * 2.399_963).sin_cos();
            DVec3::new(c, 0.0, s) * (1.0 - y * y).sqrt() + DVec3::Y * y
        })
        .collect();
    let mut shut = [false; RAYS];
    for (n, world) in doc.nodes.iter().zip(&worlds) {
        let Some(mesh) = n.mesh.filter(|_| n.skin.is_none()) else {
            continue;
        };
        for prim in &doc.meshes[mesh].primitives {
            let clear = |m: usize| {
                let m = &doc.materials[m];
                m.transmission > 0.5 || m.base_color[3] < 0.5
            };
            if prim.material.is_some_and(clear) {
                continue;
            }
            let at: Vec<DVec3> = (prim.mesh.positions.iter())
                .map(|p| world.transform_point3(DVec3::from_array(*p)) - eye)
                .collect();
            for f in &prim.mesh.faces {
                let v = &f.indices;
                for k in 1..v.len().saturating_sub(1) {
                    let t = [v[0], v[k], v[k + 1]].map(|i| at[i as usize]);
                    if t.iter().all(|p| p.y < 0.0) {
                        continue;
                    }
                    let sides = [t[0].cross(t[1]), t[1].cross(t[2]), t[2].cross(t[0])];
                    let front = t[0].dot(sides[1]);
                    for (ray, shut) in rays.iter().zip(&mut shut) {
                        let s = sides.map(|s| s.dot(*ray) * front.signum());
                        *shut |= front != 0.0 && s.iter().all(|s| *s >= 0.0);
                    }
                }
            }
        }
    }
    shut.iter().filter(|s| **s).count() * 20 >= RAYS * 17
}

pub fn export(scene: &Scene, animation: bool) -> Result<crate::Files, ErrorInfo> {
    let g = gather(scene, animation)?;
    let doc = &g.doc;
    let (light, day) = lit(&g);
    let mut w = Writer {
        g: &g,
        out: Out::new(),
        names: HashSet::new(),
        actions: Vec::new(),
        warnings: Vec::new(),
        light,
        day,
        objects: Vec::new(),
        looks: HashMap::new(),
        pictures: HashMap::new(),
        moved: 0,
    };
    let [stage, layer] = [w.out.place(), w.out.place()];
    let global = Rec::new("FileGlobal")
        .s("subvstr", "  36")
        .i("subversion", &[36])
        .i("minversion", &[306])
        .i("minsubversion", &[13])
        .p("curscene", stage)
        .p("cur_view_layer", layer);
    w.out.id(b"GLOB", 0x10, &global);

    let rigs = rig::Rigs::of(&g, &mut w.out);
    let mut parent: Vec<Option<usize>> = vec![None; doc.nodes.len()];
    for (i, n) in doc.nodes.iter().enumerate() {
        n.children.iter().for_each(|c| parent[*c] = Some(i));
    }
    let nodes: Vec<u64> = doc.nodes.iter().map(|_| w.out.place()).collect();
    let hung = |up: Option<usize>| -> Option<Hung> {
        let up = up?;
        Some(rigs.holds(up).unwrap_or(Hung {
            on: nodes[up],
            bone: None,
            sits: DMat4::IDENTITY,
        }))
    };
    for (k, r) in rigs.all.iter().enumerate() {
        w.rig(r, rigs.place(k), hung(r.within));
    }

    let bulbs = bulbs(doc);
    let mut shared: HashMap<shape::Key, (u64, usize)> = HashMap::new();
    let (mut cameras, mut lamps) = (BTreeMap::new(), BTreeMap::new());
    let mut eye = 0;
    let holds: HashSet<usize> = rigs.all.iter().filter_map(|r| r.within).collect();
    for (i, n) in doc.nodes.iter().enumerate() {
        let name = n.name.as_deref().unwrap_or("node");
        let bone = rigs.holds(i);
        let carried = !n.children.is_empty() || holds.contains(&i);
        let own = parts_of(&n.matrix());
        let own = (
            place(own.0.to_array()),
            turn(&own.1.to_array()),
            size(&own.2.to_array()),
        );
        let still = (DVec3::ZERO, DQuat::IDENTITY, DVec3::ONE);
        let bent = n.skin.and_then(|s| rigs.bends(s));
        let looks = n.camera.is_some() || n.light.is_some();
        // What looks along another way than what hangs on it, or stands where it was bound,
        // is an object of its own below the node.
        let apart = bone.is_some() || (carried && (looks || bent.is_some()));
        if apart && bone.is_none() {
            let name = &format!("{}_at", fit(name, 59))[..];
            w.object(
                Object {
                    at: nodes[i],
                    name,
                    kind: EMPTY,
                    data: 0,
                    parent: hung(parent[i]),
                    place: own,
                    materials: 0,
                    bent: 0,
                    curves: w.goes(i, DQuat::IDENTITY),
                    bulb: false,
                },
                None,
            );
        }
        let at = if apart { w.out.place() } else { nodes[i] };
        let up = if apart {
            hung(Some(i))
        } else {
            hung(parent[i])
        };
        let mut o = Object {
            at,
            name,
            kind: EMPTY,
            data: 0,
            parent: up,
            place: if apart { still } else { own },
            materials: 0,
            bent: 0,
            curves: Vec::new(),
            bulb: bulbs.contains(&i),
        };
        let face = if looks { facing() } else { DQuat::IDENTITY };
        if let Some(m) = n.mesh {
            let key = shape::Key {
                mesh: m,
                skin: n.skin,
                node: (!doc.meshes[m].shapes.is_empty()).then_some(i),
            };
            let (data, count) = match shared.get(&key) {
                Some(known) => *known,
                None => {
                    let names = n.skin.map(|s| rigs.names(s)).unwrap_or_default();
                    let made = w.mesh(&key, &names, n.weights.as_deref())?;
                    shared.insert(key, made);
                    made
                }
            };
            (o.kind, o.data, o.materials) = (MESH, data, count);
            if let Some(b) = bent {
                o.bent = b.on;
                o.place = parts_of(&b.sits);
                o.parent = Some(Hung {
                    sits: DMat4::IDENTITY,
                    ..b
                });
            }
        } else if let Some(c) = n.camera {
            o.kind = CAMERA;
            o.data = *cameras.entry(c).or_insert_with(|| w.camera(c));
            eye = if eye == 0 { at } else { eye };
        } else if let Some(l) = n.light {
            o.kind = LAMP;
            o.data = *lamps.entry(l).or_insert_with(|| w.lamp(l));
        } else if apart {
            continue;
        }
        o.place.1 *= face;
        if !apart && o.bent == 0 {
            o.curves = w.goes(i, face);
        }
        w.object(o, None);
    }
    w.stage(stage, layer, eye);
    w.actions();

    let mut warnings = g.warnings.clone();
    // What that says of sizes is of another format.
    let big = (warnings.iter()).position(|w| w.contains(" MB; the largest meshes: "));
    let big = big.map(|k| warnings.remove(k));
    warnings.append(&mut w.warnings);
    if w.out.too_large {
        return Err(ErrorInfo::new(
            ErrorCode::InvalidValue,
            "one of the meshes or pictures is too large for a .blend file (2 GB)",
        ));
    }
    let bytes = packed(w.out.end());
    if let Some((_, rest)) =
        (big.as_deref().filter(|_| bytes.len() > 10_000_000)).and_then(|b| b.split_once("; "))
    {
        warnings.push(format!("{} MB; {rest}", bytes.len() / 1_000_000));
    }
    Ok(crate::Files {
        bytes,
        beside: Vec::new(),
        warnings,
    })
}

/// Glowing things all round a lamp. Here the lamp shines out of them; in Blender they would keep
/// its light in.
fn bulbs(doc: &Document) -> HashSet<usize> {
    let worlds = doc.worlds(&doc.places(None));
    let lamps: Vec<DVec3> = (doc.nodes.iter().zip(&worlds))
        .filter(|(n, _)| n.light.is_some())
        .map(|(_, w)| w.w_axis.truncate())
        .collect();
    let glows = |m: Option<usize>| m.is_some_and(|m| doc.materials[m].emissive != [0.0; 3]);
    let round = |i: &usize| {
        let n = &doc.nodes[*i];
        let Some(mesh) = n.mesh.filter(|_| n.skin.is_none()) else {
            return false;
        };
        let parts = &doc.meshes[mesh].primitives;
        if lamps.is_empty() || !parts.iter().all(|p| glows(p.material)) {
            return false;
        }
        let world = worlds[*i];
        lamps.iter().any(|lamp| {
            // How much of all directions the faces cover: all if it is inside, else none.
            let mut angle = 0.0;
            for p in parts {
                let at = |i: u32| {
                    let p = DVec3::from_array(p.mesh.positions[i as usize]);
                    world.transform_point3(p) - *lamp
                };
                for f in &p.mesh.faces {
                    let v = &f.indices;
                    for k in 2..v.len() {
                        let [a, b, c] = [v[0], v[k - 1], v[k]].map(at);
                        let (la, lb, lc) = (a.length(), b.length(), c.length());
                        let below = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
                        angle += 2.0 * a.dot(b.cross(c)).atan2(below);
                    }
                }
            }
            angle.abs() > 3.9 * std::f64::consts::PI
        })
    };
    (0..doc.nodes.len()).filter(round).collect()
}

/// Large files are packed, as Blender does it with "Compress".
fn packed(plain: Vec<u8>) -> Vec<u8> {
    if plain.len() < 4_000_000 {
        return plain;
    }
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    out.extend(miniz_oxide::deflate::compress_to_vec(&plain, 1));
    out.extend(crate::usd::crc(&plain).to_le_bytes());
    out.extend((plain.len() as u32).to_le_bytes());
    out
}

impl Writer<'_> {
    /// The scene, with everything in one collection.
    fn stage(&mut self, at: u64, layer: u64, eye: u64) {
        let world = self.world();
        let members = std::mem::take(&mut self.objects);
        let members = members
            .iter()
            .map(|o| Rec::new("CollectionObject").p("ob", *o))
            .collect();
        let members = self.out.list(members);
        let all = self.out.place();
        let rec = Rec::new("Collection")
            .s("id.name", "GRScene Collection")
            .i("id.flag", &[1024])
            .l("gobject", &members)
            .i("color_tag", &[-1]);
        self.out.data(all, &rec);
        let shown = self.out.place();
        let rec = Rec::new("LayerCollection").p("collection", all);
        self.out.data(shown, &rec);
        let rec = Rec::new("ViewLayer")
            .s("name", "ViewLayer")
            .i("flag", &[5])
            .l("layer_collections", &[shown])
            .p("active_collection", shown)
            .i("layflag", &[32767])
            .i("passflag", &[1])
            .f("pass_alpha_threshold", &[0.5])
            .i("cryptomatte_flag", &[8])
            .i("cryptomatte_levels", &[6]);
        self.out.data(layer, &rec);
        let tools = self.out.place();
        let rec = Rec::new("ToolSettings")
            .f("doublimit", &[0.001])
            .i("selectmode", &[1])
            .f("uvcalc_margin", &[0.001])
            .f("proportional_size", &[1.0])
            .f("select_thresh", &[0.01])
            .i("transform_pivot_point", &[3]);
        self.out.data(tools, &rec);

        let (first, last) = self.g.span.unwrap_or((0.0, 0.0));
        let (first, last) = (self.frame(first).round(), self.frame(last).round());
        let (first, last) = (first.max(0.0) as i64, last.max(0.0) as i64);
        // Whole frames in so many seconds: 29.97 is 30 in 1.001.
        let whole = self.g.rate.ceil().clamp(1.0, 32000.0);
        let mut rec = Rec::new("Scene")
            .s("id.name", "SCScene")
            .i("id.us", &[1])
            .p("camera", eye)
            .p("world", world)
            .p("toolsettings", tools)
            .l("view_layers", &[layer])
            .p("master_collection", all)
            .f("engine3d_light", &[self.light])
            .i("r.cfra", &[first])
            .i("r.sfra", &[first])
            .i("r.efra", &[last.max(first)])
            .i("r.images", &[100])
            .i("r.framapto", &[100])
            .f("r.framelen", &[1.0])
            .f("r.blurfac", &[0.5])
            .i("r.frame_step", &[1])
            .i("r.size", &[100])
            .i("r.xsch", &[1920])
            .i("r.ysch", &[1080])
            .i("r.tilex", &[64])
            .i("r.tiley", &[64])
            .i("r.scemode", &[81])
            .i("r.mode", &[1])
            .i("r.frs_sec", &[whole as i64])
            .f("r.frs_sec_base", &[whole / self.g.rate])
            .f("r.xasp", &[1.0])
            .f("r.yasp", &[1.0])
            .i("r.color_mgt_flag", &[1])
            .f("r.dither_intensity", &[1.0])
            .s("r.pic", "//")
            .f("r.unit_line_thickness", &[1.0])
            .s("r.engine", "BLENDER_EEVEE")
            .i("r.simplify_subsurf", &[6])
            .i("r.simplify_subsurf_render", &[6])
            .f("r.simplify_particles", &[1.0])
            .f("r.simplify_particles_render", &[1.0])
            .f("r.simplify_volumes", &[1.0])
            .f("r.border.xmax", &[1.0])
            .f("r.border.ymax", &[1.0])
            .i("r.im_format.imtype", &[17])
            .i("r.im_format.depth", &[2])
            .i("r.im_format.planes", &[32])
            .i("r.im_format.quality", &[90])
            .i("r.im_format.compress", &[15])
            .f("unit.scale_length", &[1.0])
            .i("unit.system", &[1])
            .i("unit.length_unit", &[3])
            .i("unit.mass_unit", &[2])
            .i("unit.time_unit", &[3])
            .f("physics_settings.gravity", &[0.0, 0.0, -9.81])
            .i("physics_settings.flag", &[1])
            .s("sequencer_colorspace_settings.name", "sRGB");
        // How a shutter opens and shuts; films with motion blur are not made without it.
        let open = [0.0, 0.5, 1.0].map(|x| Rec::new("CurveMapPoint").f("x", &[x]).f("y", &[1.0]));
        let curve = self.out.place();
        self.out.many(curve, &open);
        let map = "r.mblur_shutter_curve";
        rec = rec
            .i(&format!("{map}.flag"), &[17])
            .i(&format!("{map}.cm.totpoint"), &[3])
            .i(&format!("{map}.cm.flag"), &[1])
            .f(&format!("{map}.cm.range"), &[256.0])
            .f(&format!("{map}.cm.maxtable"), &[1.0])
            .f(&format!("{map}.cm.ext_in"), &[-1.0, 0.0])
            .f(&format!("{map}.cm.ext_out"), &[1.0, 0.0])
            .p(&format!("{map}.cm.curve"), curve)
            .f(&format!("{map}.white"), &[1.0; 3])
            .f(&format!("{map}.bwmul"), &[1.0; 3]);
        for at in ["curr", "clipr"] {
            rec = rec
                .f(&format!("{map}.{at}.xmax"), &[1.0])
                .f(&format!("{map}.{at}.ymax"), &[1.0]);
        }
        rec = rec
            .f("display.light_direction", &[0.577; 3])
            .f("display.shadow_shift", &[0.1])
            .f("display.matcap_ssao_distance", &[0.2])
            .f("display.matcap_ssao_attenuation", &[1.0])
            .i("display.matcap_ssao_samples", &[16])
            .i("display.viewport_aa", &[1])
            .i("display.render_aa", &[8])
            .i("display.shading.type", &[3])
            .i("display.shading.prev_type", &[3])
            .i("display.shading.flag", &[16])
            .i("display.shading.light", &[1])
            .f("display.shading.shadow_intensity", &[0.5])
            .f("display.shading.single_color", &[0.8; 3])
            .f("display.shading.xray_alpha", &[0.5])
            .f("display.shading.cavity_valley_factor", &[1.0])
            .f("display.shading.cavity_ridge_factor", &[1.0])
            .i("display.shading.render_pass", &[1]);
        // Daylight in a room is a small part of that outside.
        if self.day && indoors(&self.g.doc) {
            rec = rec.f("view_settings.exposure", &[4.5]);
        }
        for (at, how, look) in [
            ("view_settings", "AgX", "AgX - Medium High Contrast"),
            ("r.im_format.view_settings", "Standard", "None"),
        ] {
            rec = rec
                .s(&format!("{at}.look"), look)
                .s(&format!("{at}.view_transform"), how)
                .f(&format!("{at}.gamma"), &[1.0]);
        }
        for at in ["display_settings", "r.im_format.display_settings"] {
            rec = rec.s(&format!("{at}.display_device"), "sRGB");
        }
        for (name, v) in [
            ("flag", 17_893_474),
            ("gi_diffuse_bounces", 3),
            ("gi_cubemap_resolution", 512),
            ("gi_visibility_resolution", 32),
            ("taa_samples", 16),
            ("taa_render_samples", 64),
            ("sss_samples", 7),
            ("volumetric_tile_size", 8),
            ("volumetric_samples", 64),
            ("volumetric_shadow_samples", 16),
            ("motion_blur_samples", 8),
            ("motion_blur_max", 32),
            ("motion_blur_steps", 1),
            ("shadow_method", 1),
            ("shadow_cube_size", 512),
            ("shadow_cascade_size", 1024),
            ("shadow_pool_size", 512),
        ] {
            rec = rec.i(&format!("eevee.{name}"), &[v]);
        }
        for (name, v) in [
            ("gi_irradiance_smoothing", 0.1),
            ("gi_filter_quality", 3.0),
            ("gi_cubemap_draw_size", 0.3),
            ("gi_irradiance_draw_size", 0.1),
            ("sss_jitter_threshold", 0.3),
            ("ssr_quality", 0.25),
            ("ssr_max_roughness", 0.5),
            ("ssr_thickness", 0.2),
            ("ssr_border_fade", 0.075),
            ("ssr_firefly_fac", 10.0),
            ("volumetric_start", 0.1),
            ("volumetric_end", 100.0),
            ("volumetric_sample_distribution", 0.8),
            ("gtao_distance", 0.2),
            ("gtao_factor", 1.0),
            ("gtao_quality", 0.25),
            ("bokeh_overblur", 5.0),
            ("bokeh_max_size", 100.0),
            ("bokeh_threshold", 1.0),
            ("bokeh_neighbor_max", 10.0),
            ("bokeh_denoise_fac", 0.75),
            ("bloom_threshold", 0.8),
            ("bloom_knee", 0.5),
            ("bloom_intensity", 0.05),
            ("bloom_radius", 6.5),
            ("motion_blur_shutter", 0.5),
            ("motion_blur_depth_scale", 100.0),
            ("light_threshold", 0.01),
            ("overscan", 3.0),
        ] {
            rec = rec.f(&format!("eevee.{name}"), &[v]);
        }
        rec = rec.f("eevee.bloom_color", &[1.0; 3]);
        self.out.id(b"SC", at, &rec);
    }
}
