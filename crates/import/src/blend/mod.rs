//! Blender's own files, read without Blender.
//!
//! A `.blend` file describes the structures it holds itself, so files of all versions can be
//! read by the names of their fields. What it does not hold is what comes of modifiers,
//! constraints and curves: those are worked out here with this engine's tools.

mod blob;
mod chaos;
mod curve;
mod drive;
mod file;
mod form;
mod hair;
mod ink;
mod lead;
mod material;
mod mesh;
mod modify;
mod motion;
mod nodes;
mod old;
mod paint;
mod pattern;
mod pose;
mod reach;
mod skin;

use crate::document::*;
use crate::gltf::Loader;
use engine3d_geometry::Mesh;
use file::{At, File, Place};
use glam::{DMat4, DQuat, DVec3};
use hair::{Ground, Rules, Strand};
use material::Materials;
use mesh::Body;
use motion::Curves;
use pattern::{Pixels, Spot};
use pose::{Rig, Stage};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

const EMPTY: i64 = 0;
const MESH: i64 = 1;
const CURVE: i64 = 2;
const SURFACE: i64 = 3;
const TEXT: i64 = 4;
const BLOBS: i64 = 5;
const LAMP: i64 = 10;
/// Hair of its own kind, and loose points.
const STRANDS: i64 = 27;
const POINTS: i64 = 28;
const CAMERA: i64 = 11;
const ARMATURE: i64 = 25;
/// A cage: only what it does to others is seen.
const LATTICE: i64 = 22;

/// Deepest nesting of collections shown by other things.
const DEEP: usize = 8;
/// Most things that copies of collections may come to.
const MOST_COPIES: usize = 20_000;
/// Watts of a lamp as lumens, as in the bridge to Blender.
const LUMENS_PER_WATT: f64 = 683.0;

/// Which file it is, by its first letters: a plain one, or one packed by Blender.
pub fn is_blend(bytes: &[u8]) -> bool {
    bytes.starts_with(b"BLENDER")
}

/// Most things that particles carry through the air.
const MOST_FLYING: usize = 3_000;

/// How a node stands to the thing in the file: cameras, lamps and bones keep their own axes.
#[derive(Clone, Copy, PartialEq)]
enum Axes {
    Ours,
    Theirs,
}

/// Meshes, and where they are.
type Places = Vec<(usize, DMat4)>;

struct Reader<'a, 'l> {
    file: &'a File,
    stage: Stage<'a>,
    /// What a file of our own says its lamps were multiplied by.
    made: Option<f64>,
    doc: Document,
    materials: Materials<'a, 'l>,
    /// Metres of one unit.
    unit: f64,
    /// Finished meshes by what they are made of.
    meshes: HashMap<(usize, Vec<usize>), Option<Made>>,
    /// The meshes that go with them as copies, and where they are.
    with: HashMap<(usize, Vec<usize>), Rc<Places>>,
    bodies: HashMap<usize, Option<Body>>,
    working: Vec<usize>,
    lights: HashMap<usize, usize>,
    cameras: HashMap<usize, usize>,
    channels: Vec<GChannel>,
    notes: BTreeSet<String>,
    copies: usize,
    /// Colours of drawings that are materials already.
    inks: Vec<(ink::Paint, usize)>,
    /// Width of the picture by its height.
    aspect: f64,
}

#[derive(Clone)]
struct Made {
    mesh: usize,
    groups: Vec<String>,
    shapes: Vec<(String, f64)>,
    /// When each is there, for shapes that follow one another.
    times: Vec<f64>,
}

/// The nodes made of a set of things.
struct Set {
    nodes: HashMap<usize, usize>,
    bones: HashMap<usize, Vec<usize>>,
    /// Bones that lean over, which their nodes cannot say, so nothing may hang on them.
    leaning: HashSet<(usize, usize)>,
}

impl Set {
    fn none() -> Set {
        Set {
            nodes: HashMap::new(),
            bones: HashMap::new(),
            leaning: HashSet::new(),
        }
    }
}

pub fn parse(bytes: &[u8], load: Loader) -> Result<Document, String> {
    let file = File::open(bytes)?;
    let scene = file.open_scene().ok_or("the file has no scene")?;
    let r = scene.sub("r").ok_or("the scene has no settings")?;
    let fps = r.f("frs_sec").max(1.0)
        / Some(r.f("frs_sec_base"))
            .filter(|b| *b > 0.0)
            .unwrap_or(1.0);
    let (first, last) = (r.f("sfra"), r.f("efra"));
    let unit = scene.sub("unit").map_or(1.0, |u| u.f("scale_length"));
    let unit = if unit.is_finite() && unit > 1e-9 && unit < 1e9 {
        unit
    } else {
        1.0
    };
    let (w, h) = (
        r.f("xsch") * r.f("xasp").max(1e-6),
        r.f("ysch") * r.f("yasp").max(1e-6),
    );
    let mut me = Reader {
        file: &file,
        stage: Stage::new(first, last.max(first), fps),
        made: Some(scene.f("engine3d_light")).filter(|m| *m > 0.0 && m.is_finite()),
        doc: Document::default(),
        materials: Materials::new(load),
        unit,
        meshes: HashMap::new(),
        with: HashMap::new(),
        bodies: HashMap::new(),
        working: Vec::new(),
        lights: HashMap::new(),
        cameras: HashMap::new(),
        channels: Vec::new(),
        notes: BTreeSet::new(),
        copies: 0,
        inks: Vec::new(),
        aspect: if w > 0.0 && h > 0.0 {
            w / h
        } else {
            16.0 / 9.0
        },
    };
    me.stage.scene.set(Some(scene));
    let shown = shown(&scene);
    if shown.is_empty() {
        me.notes
            .insert("nothing in the open scene is shown in pictures".into());
    }
    let set = me.set(&shown, None, 0);
    me.doc.roots = {
        let below: HashSet<usize> = me
            .doc
            .nodes
            .iter()
            .flat_map(|n| n.children.clone())
            .collect();
        (0..me.doc.nodes.len())
            .filter(|i| !below.contains(i))
            .collect()
    };
    let changes = me.changes();
    if !me.channels.is_empty() || !changes.is_empty() {
        me.doc.animations.push(GAnimation {
            name: Some(scene.name()),
            channels: std::mem::take(&mut me.channels),
            changes,
        });
    }
    me.others(&scene, &set);
    let mut doc = me.doc;
    doc.warnings.extend(me.stage.notes.into_inner());
    doc.warnings.extend(me.notes);
    Ok(doc)
}

/// A field of a material, when it changes and whether at once, and what it is then.
type Change = (&'static str, (Vec<f64>, bool), Vec<Vec<f64>>);

/// How much of a spot's half angle its soft edge takes. In Blender it is a share of the cosines
/// and goes over evenly from both sides; here it is a share of the angle and comes up as a
/// square. With three quarters of the width as much light comes through.
fn soft_edge(size: f64, blend: f64) -> f64 {
    let half = (size / 2.0).clamp(0.009, 1.562);
    let all = half.cos() + (1.0 - half.cos()) * blend.clamp(0.0, 1.0) * 0.75;
    1.0 - all.min(1.0).acos() / half
}

/// The things of a scene that are in its pictures, in the order they are kept.
fn shown<'a>(scene: &At<'a>) -> Vec<At<'a>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let Some(top) = scene.go("master_collection") else {
        // Before 2.8 a scene had a plain list.
        for b in scene.list("base") {
            out.extend(b.go("object").filter(|o| seen.insert(o.id())));
        }
        out.retain(|o| o.n("restrictflag") & 4 == 0);
        return out;
    };
    let layer = scene
        .list("view_layers")
        .first()
        .map(|v| v.list("layer_collections"));
    // Those left out of the layer, by the collection they stand for.
    let mut out_of = HashSet::new();
    let mut open = layer.unwrap_or_default();
    while let Some(l) = open.pop() {
        if l.n("flag") & 16 != 0 {
            out_of.extend(l.go("collection").map(|c| c.id()));
        } else {
            open.extend(l.list("layer_collections"));
        }
    }
    gather(&top, &out_of, &mut seen, &mut HashSet::new(), &mut out);
    out
}

fn gather<'a>(
    c: &At<'a>,
    without: &HashSet<usize>,
    seen: &mut HashSet<usize>,
    done: &mut HashSet<usize>,
    out: &mut Vec<At<'a>>,
) {
    // Hidden in pictures, or left out.
    if c.n("flag") & 8 != 0 || without.contains(&c.id()) || !done.insert(c.id()) {
        return;
    }
    for o in c.list("gobject").iter().filter_map(|l| l.go("ob")) {
        if o.n("restrictflag") & 4 == 0 && seen.insert(o.id()) {
            out.push(o);
        }
    }
    for child in c.list("children").iter().filter_map(|l| l.go("collection")) {
        gather(&child, without, seen, done, out);
    }
}

/// All things of a collection, also those that are only seen where they are shown.
fn inside<'a>(
    c: &At<'a>,
    seen: &mut HashSet<usize>,
    done: &mut HashSet<usize>,
    out: &mut Vec<At<'a>>,
) {
    if !done.insert(c.id()) {
        return;
    }
    let own = c.list("gobject");
    let own = own.iter().filter_map(|l| l.go("ob"));
    out.extend(own.filter(|o| seen.insert(o.id())));
    for child in c.list("children").iter().filter_map(|l| l.go("collection")) {
        inside(&child, seen, done, out);
    }
}

/// The axes of this engine from those of Blender: up is Y, not Z.
fn turned() -> DMat4 {
    DMat4::from_cols_array(&[
        1., 0., 0., 0., 0., 0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 1.,
    ])
}

/// Whether a thing is a drawing (grease pencil).
fn inked(o: &At) -> bool {
    o.go("data")
        .is_some_and(|d| matches!(d.kind(), "bGPdata" | "GreasePencil"))
}

pub(crate) fn turn(p: [f64; 3]) -> [f64; 3] {
    [p[0], p[2], -p[1]]
}

fn parts(m: &DMat4) -> ([f64; 3], [f64; 4], [f64; 3]) {
    let (s, r, t) = m.to_scale_rotation_translation();
    let r = if r.is_finite() {
        r.normalize()
    } else {
        DQuat::IDENTITY
    };
    let ok = |v: DVec3, d: f64| v.to_array().map(|v| if v.is_finite() { v } else { d });
    (ok(t, 0.0), r.to_array(), ok(s, 1.0))
}

/// Whether a place cannot be said as a shift, a turn and a stretch along its own axes.
fn skewed(m: &DMat4) -> bool {
    let (t, r, s) = parts(m);
    let made = DMat4::from_scale_rotation_translation(s.into(), DQuat::from_array(r), t.into());
    let size = DVec3::from_array(s).abs().max_element().max(1e-9);
    !made.abs_diff_eq(*m, 1e-3 * size)
}

impl<'a> Reader<'a, '_> {
    /// A way from one place to another in the axes and metres of this engine.
    fn ours(&self, m: DMat4) -> DMat4 {
        let c = turned();
        let mut out = c * m * c.transpose();
        out.w_axis = (out.w_axis.truncate() * self.unit).extend(1.0);
        out
    }

    fn local(&self, m: DMat4, above: Axes, own: Axes) -> DMat4 {
        let c = turned();
        let mut out = self.ours(m);
        if above == Axes::Theirs {
            out = c.transpose() * out;
        }
        if own == Axes::Theirs {
            out *= c;
        }
        out
    }

    fn axes(o: &At) -> Axes {
        match o.n("type") {
            LAMP | CAMERA => Axes::Theirs,
            _ => Axes::Ours,
        }
    }

    fn node(&mut self, name: String, above: Option<usize>, at: DMat4) -> usize {
        let (translation, rotation, scale) = parts(&at);
        self.doc.nodes.push(GNode {
            name: Some(name),
            translation,
            rotation,
            scale,
            ..Default::default()
        });
        let i = self.doc.nodes.len() - 1;
        if let Some(a) = above {
            self.doc.nodes[a].children.push(i);
        }
        i
    }

    /// Nodes for a set of things: under `below`, seen from which they are moved by its matrix.
    fn set(&mut self, objects: &[At<'a>], below: Option<(usize, DMat4)>, deep: usize) -> Set {
        // Those above them come first, also if they are not shown themselves.
        let mut order: Vec<(At<'a>, bool)> = Vec::new();
        let mut placed = HashSet::new();
        let ids: HashSet<usize> = objects.iter().map(|o| o.id()).collect();
        for o in objects {
            let mut line = vec![(*o, true)];
            let mut up = o.go("parent");
            while let Some(p) = up {
                if placed.contains(&p.id()) || line.iter().any(|l| l.0.id() == p.id()) {
                    break;
                }
                line.push((p, ids.contains(&p.id())));
                up = p.go("parent");
            }
            for l in line.into_iter().rev() {
                if placed.insert(l.0.id()) {
                    order.push(l);
                }
            }
        }
        let mut set = Set {
            nodes: HashMap::new(),
            bones: HashMap::new(),
            leaning: HashSet::new(),
        };
        for (o, _) in &order {
            self.place(o, below, &mut set);
        }
        for (o, seen) in &order {
            if *seen {
                self.fill(o, &set, deep);
            }
        }
        set
    }

    /// The node of a thing, with the bones of a rig.
    fn place(&mut self, o: &At<'a>, below: Option<(usize, DMat4)>, set: &mut Set) {
        let first = self.stage.first;
        let parent = o
            .go("parent")
            .and_then(|p| Some((p, *set.nodes.get(&p.id())?)));
        let bone = parent.and_then(|(p, _)| {
            let b = self.stage.held_by(o)?;
            Some(set.bones.get(&p.id())?[b])
        });
        let (above, from) = match (bone, parent, below) {
            (Some(b), ..) => (Some(b), Axes::Theirs),
            (_, Some((p, n)), _) => (Some(n), Self::axes(&p)),
            (_, _, Some((n, _))) => (Some(n), Axes::Ours),
            _ => (None, Axes::Ours),
        };
        let shift = match (parent, below) {
            (None, Some((_, m))) => m,
            _ => DMat4::IDENTITY,
        };
        let own = Self::axes(o);
        let mut above = above;
        let mut times = self.stage.times(o, false);
        let at = |me: &Self, f: f64| me.local(shift * me.stage.beside(o, f), from, own);
        let mut now = at(self, first);
        let mut row: Vec<DMat4> = times
            .iter()
            .flat_map(|t| &t.0)
            .map(|f| at(self, *f))
            .collect();
        let leans = |p: &(At<'a>, usize)| {
            self.stage
                .held_by(o)
                .is_some_and(|b| set.leaning.contains(&(p.0.id(), b)))
        };
        let slanted = parent.as_ref().is_some_and(leans);
        if slanted || skewed(&now) || row.iter().any(skewed) {
            // Under a parent that is stretched one way and turned another it leans over, which
            // a node cannot say. It may stand straight as seen from further up.
            let mut up = parent.and_then(|p| {
                if bone.is_some() {
                    Some(p.0)
                } else {
                    p.0.go("parent")
                }
            });
            let whole = self.stage.times(o, true);
            loop {
                let (n, from, shift) =
                    match (up.and_then(|p| Some((p, *set.nodes.get(&p.id())?))), below) {
                        (Some((p, n)), _) => (Some(n), Self::axes(&p), DMat4::IDENTITY),
                        (None, Some((n, m))) => (Some(n), Axes::Ours, m),
                        (None, None) => (None, Axes::Ours, DMat4::IDENTITY),
                    };
                let at = |me: &Self, f: f64| {
                    let from_there =
                        up.map_or(DMat4::IDENTITY, |p| me.stage.world(&p, f).inverse());
                    me.local(shift * from_there * me.stage.world(o, f), from, own)
                };
                let (one, all) = (
                    at(self, first),
                    whole
                        .iter()
                        .flat_map(|t| &t.0)
                        .map(|f| at(self, *f))
                        .collect::<Vec<_>>(),
                );
                if !skewed(&one) && !all.iter().any(skewed) {
                    (above, now, row, times) = (n, one, all, whole);
                    break;
                }
                let Some(p) = up else {
                    // As near as it comes, and at the right place.
                    self.note(&o.name(), "leans over because what it hangs on is stretched; it stands a little differently here");
                    (above, now, row, times) = (n, one, all, whole);
                    break;
                };
                up = p.go("parent");
            }
        }
        let node = self.node(o.name(), above, now);
        set.nodes.insert(o.id(), node);
        if let Some((times, step)) = times {
            self.moves(node, &times, step, &row);
        }
        if o.n("type") != ARMATURE {
            return;
        }
        let Some(rig) = self.stage.rig(o) else { return };
        let pose = self.stage.pose(o, &rig, first);
        let mut nodes: Vec<usize> = Vec::new();
        let near = |me: &Self, pose: &[DMat4], b: usize, up: Option<usize>| match up {
            Some(p) => me.local(pose[p].inverse() * pose[b], Axes::Theirs, Axes::Theirs),
            None => me.local(pose[b], Axes::Ours, Axes::Theirs),
        };
        let moving = self.stage.pose_times(o, &rig);
        let times = moving.iter().flat_map(|t| &t.0);
        let poses: Vec<Vec<DMat4>> = times.map(|f| self.stage.pose(o, &rig, *f)).collect();
        for (i, b) in rig.bones.iter().enumerate() {
            // Leaning over under a stretched one: it hangs further up, as things do.
            let mut up = b.parent;
            while let Some(p) = up.filter(|p| set.leaning.contains(&(o.id(), *p))) {
                up = rig.bones[p].parent;
            }
            let (now, row) = loop {
                let now = near(self, &pose, i, up);
                let row: Vec<DMat4> = poses.iter().map(|p| near(self, p, i, up)).collect();
                let Some(p) = up.filter(|_| skewed(&now) || row.iter().any(skewed)) else {
                    break (now, row);
                };
                up = rig.bones[p].parent;
            };
            if skewed(&now) || row.iter().any(skewed) {
                set.leaning.insert((o.id(), i));
            }
            let n = self.node(b.name.clone(), Some(up.map_or(node, |p| nodes[p])), now);
            nodes.push(n);
            if let Some((times, step)) = &moving {
                self.moves(n, times, *step, &row);
            }
        }
        set.bones.insert(o.id(), nodes);
    }

    /// Keys for a node that stands like this at these frames.
    fn moves(&mut self, node: usize, frames: &[f64], step: bool, row: &[DMat4]) {
        let mut all: Vec<_> = row.iter().map(parts).collect();
        for i in 1..all.len() {
            // The short way round.
            let (a, b) = (all[i - 1].1, all[i].1);
            if a.iter().zip(&b).map(|(a, b)| a * b).sum::<f64>() < 0.0 {
                all[i].1 = b.map(|v| -v);
            }
        }
        let far = all
            .iter()
            .flat_map(|a| a.0)
            .fold(0.0f64, |m, v| m.max(v.abs()));
        let rows: [(GPath, Vec<Vec<f64>>, f64); 3] = [
            (
                GPath::Translation,
                all.iter().map(|a| a.0.to_vec()).collect(),
                1e-5 * far.max(0.1),
            ),
            (
                GPath::Rotation,
                all.iter().map(|a| a.1.to_vec()).collect(),
                2e-5,
            ),
            (
                GPath::Scale,
                all.iter().map(|a| a.2.to_vec()).collect(),
                1e-5,
            ),
        ];
        for (path, values, near) in rows {
            self.channel(node, path, frames, step, values, near);
        }
    }

    fn keys(
        &self,
        frames: &[f64],
        step: bool,
        values: Vec<Vec<f64>>,
        near: f64,
    ) -> Option<(Vec<f64>, Vec<Vec<f64>>)> {
        let still = values
            .iter()
            .all(|v| v.iter().zip(&values[0]).all(|(a, b)| (a - b).abs() <= near));
        if still {
            return None;
        }
        let kept = match step {
            true => (0..frames.len()).collect(),
            false => motion::thin(frames, &values, near),
        };
        let time = |i: &usize| (frames[*i] - self.stage.first) / self.stage.fps;
        Some((
            kept.iter().map(time).collect(),
            kept.iter().map(|i| values[*i].clone()).collect(),
        ))
    }

    fn channel(
        &mut self,
        node: usize,
        path: GPath,
        frames: &[f64],
        step: bool,
        values: Vec<Vec<f64>>,
        near: f64,
    ) {
        if let Some((times, values)) = self.keys(frames, step, values, near) {
            self.channels.push(GChannel {
                node,
                path,
                step,
                times,
                values,
            });
        }
    }

    /// What is at the node of a thing.
    fn fill(&mut self, o: &At<'a>, set: &Set, deep: usize) {
        let node = set.nodes[&o.id()];
        let name = o.name();
        match o.n("type") {
            // What only carries its hair or particles is not seen itself.
            MESH if !o.list("particlesystem").is_empty()
                && o.has("duplicator_visibility_flag")
                && o.n("duplicator_visibility_flag") & 2 == 0 => {}
            MESH | CURVE | SURFACE | TEXT | STRANDS | POINTS => self.shape(o, node, set),
            LAMP => self.doc.nodes[node].light = self.light(o),
            CAMERA => self.doc.nodes[node].camera = self.camera(o),
            BLOBS => self.blobs(o, node, set),
            _ if inked(o) => self.ink(o, node),
            EMPTY | ARMATURE | LATTICE => {}
            _ => self.note(&name, "is of a kind that is not read (volume or sound)"),
        }
        if o.n("type") == MESH {
            self.particles(o, node, set, deep);
        }
        if o.n("transflag") & (16 | 512) != 0 {
            self.note(
                &name,
                "shows its children at its points or faces; that was left out",
            );
        }
        self.collection(o, node, deep);
    }

    /// A whole collection, if a thing stands for one.
    fn collection(&mut self, o: &At<'a>, node: usize, deep: usize) {
        let name = o.name();
        let Some(c) = o
            .go("dup_group")
            .filter(|_| o.n("type") == EMPTY && o.n("transflag") & 256 != 0)
        else {
            return;
        };
        let mut objects = Vec::new();
        gather(
            &c,
            &HashSet::new(),
            &mut HashSet::new(),
            &mut HashSet::new(),
            &mut objects,
        );
        self.copies += objects.len();
        if deep >= DEEP || self.copies > MOST_COPIES {
            self.note(
                &name,
                "shows collections in collections too many times; the rest was left out",
            );
            return;
        }
        let off = DVec3::from_array(c.v("dupli_ofs"));
        self.set(
            &objects,
            Some((node, DMat4::from_translation(-off))),
            deep + 1,
        );
    }

    /// The body of a thing as one of its modifiers finds it, and as it was before all of them.
    fn until(&mut self, o: &At<'a>, m: usize) -> Result<(Body, Body), String> {
        let bare = self.raw(o)?;
        let mut body = bare.clone();
        let frame = self.stage.first;
        let mut near = Near {
            reader: self,
            of: *o,
            frame,
        };
        modify::before(o, &mut body, &mut near, Some(m));
        Ok((bare, body))
    }

    /// Hair, and things shown by hair or by particles.
    fn particles(&mut self, o: &At<'a>, node: usize, set: &Set, deep: usize) {
        for p in o.list("particlesystem") {
            let Some(s) = p.go("part") else { continue };
            let by = o.list("modifiers").into_iter().find(|m| {
                m.is("ParticleSystemModifierData") && m.go("psys").is_some_and(|q| q.id() == p.id())
            });
            let Some(by) = by else { continue };
            if by.sub("modifier").is_some_and(|h| h.n("mode") & 2 == 0) {
                continue;
            }
            let turn = self.stage.world(o, self.stage.first);
            let rules = Rules::new(p, s, turn.to_scale_rotation_translation().1);
            if let Err(why) = self.system(o, node, (set, deep), &rules, by.id()) {
                let what = if rules.hair() { "hair" } else { "particles" };
                self.note(&o.name(), &format!("has {what} '{}': {why}", p.s("name")));
            }
        }
    }

    fn system(
        &mut self,
        o: &At<'a>,
        node: usize,
        (set, deep): (&Set, usize),
        r: &Rules<'a>,
        by: usize,
    ) -> Result<(), String> {
        let s = &r.s;
        let kind = s.n("ren_as");
        let shows = match kind {
            6 if r.hair() => Vec::new(),
            7 | 8 => self.shown_by(s),
            // Plain points and the ways of particles are not in its pictures either.
            _ => return Ok(()),
        };
        if kind != 6 && shows.is_empty() {
            return Ok(());
        }
        let (bare, body) = self.until(o, by)?;
        if body.mesh.faces.is_empty() {
            return Err("there is no surface for it".into());
        }
        let world = self.stage.world(o, self.stage.first);
        let (raw, on) = (Ground::new(&bare, &world), Ground::new(&body, &world));
        let first = self.stage.first;
        let near = Near {
            reader: self,
            of: *o,
            frame: first,
        };
        if form::alive(o, &near) {
            self.note(
                &o.name(),
                "has hair or particles on a surface that changes its shape; they stay as at the first frame",
            );
        }
        if !r.hair() {
            return self.thrown(o, node, r, &shows, (&raw, &on, &world), deep);
        }
        let parents = r.parents(&raw, &on, &world)?;
        let (mut all, thick) = r.seen(parents, &raw, &on);
        if kind != 6 {
            return self.stuck(o, node, r, &shows, (&all, &world), deep);
        }
        if s.n("child_flag") & 15 != 0 {
            self.note(
                &o.name(),
                "has hair with curves for clumps or roughness, which were read as even",
            );
        }
        // Back to the space of the thing, where it also has its thickness.
        let back = world.inverse();
        for h in &mut all {
            for p in &mut h.p {
                *p = back.transform_point3(*p);
            }
            h.normal = world
                .transpose()
                .transform_vector3(h.normal)
                .normalize_or(DVec3::Z);
        }
        let n = all.iter().map(Strand::length).sum::<f64>() / all.len().max(1) as f64;
        if thick > 1.0 {
            self.note(
                &o.name(),
                &format!(
                    "has {:.0} hairs; {} thicker ones stand for them",
                    thick * all.len() as f64,
                    all.len()
                ),
            );
        }
        let wide = |t: f64| r.wide(t) * thick;
        let bends = (wide(0.5) - (wide(0.0) + wide(1.0)) / 2.0).abs() > 0.1 * wide(0.0).max(1e-12);
        let slots = self.slots(o);
        let slot = (s.n("omat") - 1).clamp(0, slots.len().max(1) as i64 - 1) as usize;
        let material = slots.get(slot).copied().flatten();
        let wears = self.worn(material);
        let least = match (wears.is_some_and(|(_, lost)| lost), bends) {
            (true, _) => 6,
            (_, true) => 4,
            _ => 1,
        };
        hair::simpler(&mut all, (n * 0.005).max(wide(0.0) * 0.15), least);
        let rings = all.first().map_or(1, |h| h.p.len()).max(2) as f64;
        let across = |_: usize, k: usize| wide(k as f64 / (rings - 1.0));
        self.strands(
            o,
            node,
            set,
            (&all, &body.groups, r.p.s("name")),
            &across,
            wears,
        );
        Ok(())
    }

    /// A material's number, and whether its colour goes by where one is on it.
    fn worn(&mut self, m: Option<At<'a>>) -> Option<(usize, bool)> {
        let m = m?;
        let mut doc = std::mem::take(&mut self.doc);
        let i = self.materials.take(&mut doc, &m);
        self.doc = doc;
        Some((i, self.materials.lost.contains_key(&i)))
    }

    /// Hairs as a mesh of their own below a thing, bent by the same bones.
    fn strands(
        &mut self,
        o: &At<'a>,
        node: usize,
        set: &Set,
        (all, groups, name): (&[Strand], &[String], String),
        wide: &(dyn Fn(usize, usize) -> f64 + Sync),
        wears: Option<(usize, bool)>,
    ) {
        let Some(made) = self.hairs(o, (all, &name), wide, wears) else {
            return;
        };
        let held = made.1;
        let made = Made {
            mesh: made.0,
            groups: groups.to_vec(),
            shapes: Vec::new(),
            times: Vec::new(),
        };
        let n = self.node(format!("{}_{name}", o.name()), Some(node), DMat4::IDENTITY);
        self.doc.nodes[n].mesh = Some(made.mesh);
        if held {
            self.bend(o, n, &made, set);
        }
    }

    /// Hairs as a mesh, and whether any of them belongs to vertex groups.
    fn hairs(
        &mut self,
        o: &At<'a>,
        (all, name): (&[Strand], &str),
        wide: &(dyn Fn(usize, usize) -> f64 + Sync),
        wears: Option<(usize, bool)>,
    ) -> Option<(usize, bool)> {
        let rings = all.first()?.p.len();
        let mut material = wears.map(|w| w.0);
        let pictures = material.is_some_and(|m| !self.doc.materials[m].textures.is_empty());
        let lost = wears.is_some_and(|w| w.1);
        let mut mesh = hair::tubes(all, wide, pictures && !lost);
        if let Some(m) = material.filter(|_| lost) {
            let spots = all.iter().flat_map(|h| {
                let long = h.length();
                h.p.iter().enumerate().map(move |(k, p)| Spot {
                    p: *p,
                    n: h.normal,
                    uv: h.uv,
                    color: DVec3::ONE,
                    hair: Some(DVec3::new(
                        k as f64 / (rings - 1).max(1) as f64,
                        long,
                        h.chance,
                    )),
                    ..Spot::default()
                })
            });
            let spots: Vec<Spot> = spots.collect();
            let first = self.stage.first;
            let mut doc = std::mem::take(&mut self.doc);
            let (stage, file) = (&self.stage, self.file);
            let seen = |of: &At| stage.world(&file.again(of), first);
            let world = self.stage.world(o, first);
            let made = self.materials.strands(
                &mut doc,
                m,
                &spots,
                (world, name),
                &seen,
                self.file.version,
            );
            self.doc = doc;
            if let Some((m, colors)) = made {
                material = Some(m);
                mesh.colors = colors.iter().flat_map(|c| [*c; 3]).collect();
            }
        }
        for p in &mut mesh.positions {
            *p = turn(*p).map(|v| v * self.unit);
        }
        let held = all.iter().any(|h| !h.groups.is_empty());
        let weights = all
            .iter()
            .flat_map(|h| std::iter::repeat_n(h.groups.clone(), rings * 3));
        let prim = GPrim {
            material,
            by_tag: Vec::new(),
            skin_weights: held.then(|| weights.collect()),
            shapes: Vec::new(),
            normals: Vec::new(),
            moves: Vec::new(),
            mesh,
        };
        self.doc.meshes.push(GMesh {
            name: Some(format!("{}_{name}", o.name())),
            shapes: Vec::new(),
            primitives: vec![prim],
        });
        Some((self.doc.meshes.len() - 1, held))
    }

    /// Lines that are seen as hair: as thick as they say, or a hundredth across.
    fn lined(
        &mut self,
        o: &At<'a>,
        of: &nodes::geo::Lines,
        slots: &[Option<Place>],
    ) -> Option<usize> {
        let (mut all, wide, which) = hair::of_lines(of);
        let most = all.len();
        if most == 0 {
            return None;
        }
        let material = slots.get(which).copied().flatten();
        let material = material.map(|m| self.file.at(m));
        let wears = self.worn(material);
        let every = most.div_ceil(hair::MOST);
        if every > 1 {
            self.note(
                &o.name(),
                &format!(
                    "has {most} hairs; {} thicker ones stand for them",
                    most.div_ceil(every)
                ),
            );
            all = all.into_iter().step_by(every).collect();
        }
        let across = |i: usize, k: usize| wide[i * every][k] * every as f64;
        self.hairs(o, (&all, "hair"), &across, wears).map(|m| m.0)
    }

    /// The things that hairs or particles show, and how many of each in a row.
    fn shown_by(&self, s: &At<'a>) -> Vec<(At<'a>, usize)> {
        if s.n("ren_as") == 7 {
            return s.go("dup_ob").into_iter().map(|o| (o, 1)).collect();
        }
        let Some(c) = s.go("dup_group") else {
            return Vec::new();
        };
        let mut all = Vec::new();
        let (mut seen, mut done) = (HashSet::new(), HashSet::new());
        inside(&c, &mut seen, &mut done, &mut all);
        let counts = s.list("dupliweights");
        let counted = s.n("draw") & 64 != 0 && s.n("draw") & 1024 == 0;
        let of = |o: &At| {
            let own = counts
                .iter()
                .find(|w| w.go("ob").is_some_and(|q| q.id() == o.id()));
            own.filter(|_| counted)
                .map_or(1, |w| w.n("count").clamp(0, 1000) as usize)
        };
        all.into_iter().map(|o| (o, of(&o))).collect()
    }

    /// A node below a thing that is not stretched as the thing is, and what leads from the world
    /// to it.
    fn even(&mut self, o: &At<'a>, node: usize, world: &DMat4) -> (usize, DMat4) {
        let size = world.to_scale_rotation_translation().0;
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-4 * b.abs();
        if near(size.x, size.y) && near(size.y, size.z) {
            return (node, world.inverse());
        }
        let undo = DMat4::from_scale(size.map(|v| if v.abs() > 1e-9 { 1.0 / v } else { 1.0 }));
        let at = self.local(undo, Axes::Ours, Axes::Ours);
        let n = self.node(format!("{}_particles", o.name()), Some(node), at);
        (n, (*world * undo).inverse())
    }

    /// Whether so many more copies are still to be had; says so if not.
    fn room(&mut self, o: &At<'a>, n: usize) -> usize {
        let left = MOST_COPIES.saturating_sub(self.copies);
        if n > left {
            self.note(
                &o.name(),
                &format!("has too many copies; {} were left out", n - left),
            );
        }
        self.copies += n.min(left);
        n.min(left)
    }

    /// Copies of things on hairs.
    fn stuck(
        &mut self,
        o: &At<'a>,
        node: usize,
        r: &Rules<'a>,
        shows: &[(At<'a>, usize)],
        (all, world): (&[Strand], &DMat4),
        deep: usize,
    ) -> Result<(), String> {
        let whole = r.s.n("ren_as") == 8 && r.s.n("draw") & 16384 != 0;
        let each = if whole { shows.len() } else { 1 };
        let n = self.room(o, all.len() * each) / each;
        let counts: Vec<usize> = shows.iter().map(|s| s.1).collect();
        let (below, back) = self.even(o, node, world);
        let first = self.stage.first;
        let none = Set::none();
        for (i, h) in all.iter().take(n).enumerate() {
            let which = match whole {
                true => 0..shows.len(),
                false => {
                    let k = r.pick(i, &counts);
                    k..k + 1
                }
            };
            for (thing, _) in &shows[which] {
                let own = self.stage.world(thing, first);
                let m = back * hair::copy(r, h, i, &own, whole);
                self.shows(o, thing, i, below, &m, &none, deep);
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn shows(
        &mut self,
        o: &At<'a>,
        thing: &At<'a>,
        i: usize,
        below: usize,
        m: &DMat4,
        none: &Set,
        deep: usize,
    ) -> usize {
        let at = self.local(*m, Axes::Ours, Self::axes(thing));
        let n = self.node(format!("{}_{}", o.name(), i + 1), Some(below), at);
        match thing.n("type") {
            MESH | CURVE | SURFACE | TEXT | STRANDS | POINTS => self.shape(thing, n, none),
            _ if inked(thing) => self.ink(thing, n),
            LAMP => self.doc.nodes[n].light = self.light(thing),
            EMPTY if deep < DEEP => self.collection(thing, n, deep),
            _ => {}
        }
        n
    }

    /// Things that particles carry through the air.
    fn thrown(
        &mut self,
        o: &At<'a>,
        node: usize,
        r: &Rules<'a>,
        shows: &[(At<'a>, usize)],
        (raw, on, world): (&Ground, &Ground, &DMat4),
        deep: usize,
    ) -> Result<(), String> {
        let s = &r.s;
        match s.n("phystype") {
            0 | 1 => {}
            _ => return Err("they move as a flock, a liquid or from key to key, which is not read; flock.create, mesh.liquid and mesh.particles make such things".into()),
        }
        let whole = s.n("ren_as") == 8 && s.n("draw") & 16384 != 0;
        let each = if whole { shows.len() } else { 1 };
        let asked = s.n("totpart").clamp(0, 10_000_000) as usize * each;
        let still = r.stays();
        let most = match still {
            true => self.room(o, asked) / each,
            false => self.room(o, asked.min(MOST_FLYING)) / each,
        };
        if !still && asked > MOST_FLYING {
            self.note(
                &o.name(),
                &format!("throws {asked} things; {MOST_FLYING} of them are shown"),
            );
        }
        let (first, last) = (self.stage.first, self.stage.last);
        let scene = self.stage.scene.get();
        let on_earth = |s: At| {
            let falls = s
                .sub("physics_settings")
                .is_none_or(|p| p.n("flag") & 1 != 0);
            let g = s
                .sub("physics_settings")
                .map_or([0.0; 3], |p| p.v("gravity"));
            falls.then(|| DVec3::from_array(g))
        };
        let gravity = scene.and_then(on_earth).unwrap_or_default();
        if !still {
            let fields = self.file.all(b"OB").iter().any(|f| {
                f.go("pd")
                    .is_some_and(|p| p.n("forcefield") != 0 || p.n("deflect") != 0)
            });
            if fields || s.f("brownfac") != 0.0 {
                self.note(
                    &o.name(),
                    "has particles among winds, other forces or things they bounce off; here they only fly and fall",
                );
            }
        }
        let counts: Vec<usize> = shows.iter().map(|s| s.1).collect();
        // What is in the air does not go along with what threw it.
        let moves = self.stage.times(o, true).is_some();
        let (below, back) = self.even(o, node, world);
        if moves && !still {
            self.note(
                &o.name(),
                "throws particles while it moves; they all go along with it here",
            );
        }
        let none = Set::none();
        let unborn = (s.n("flag") & (1 << 5) != 0, s.n("flag") & (1 << 6) != 0);
        for (i, f) in r.flights(raw, on, world, most).iter().enumerate() {
            // Before it is there and after it is gone.
            let (from, to) = (
                if unborn.0 { first } else { f.from },
                if unborn.1 { last + 1.0 } else { f.to },
            );
            if from > last || to <= first {
                continue;
            }
            let which = match whole {
                true => 0..shows.len(),
                false => {
                    let k = r.pick(i, &counts);
                    k..k + 1
                }
            };
            let mut frames = Vec::new();
            if from > first {
                frames.extend([first, (from - 0.02).max(first)]);
            }
            let (a, b) = (from.max(first), to.min(last));
            frames.push(a);
            if !still {
                let n = ((b - a) / 2.0).ceil().clamp(1.0, 200.0);
                frames.extend((1..=n as usize).map(|k| a + (b - a) * k as f64 / n));
            } else if b > a {
                frames.push(b);
            }
            if to < last {
                frames.extend([to + 0.02, last.max(to + 0.02)]);
            }
            for (thing, _) in &shows[which] {
                let own = self.stage.world(thing, first);
                let at = |t: f64| {
                    let m =
                        back * r.flown(f, t.clamp(f.from, f.to.max(f.from)), gravity, &own, whole);
                    match t >= from && t <= to {
                        true => m,
                        false => m * DMat4::from_scale(DVec3::splat(1e-5)),
                    }
                };
                let n = self.shows(o, thing, i, below, &at(first), &none, deep);
                let row: Vec<DMat4> = frames
                    .iter()
                    .map(|t| self.local(at(*t), Axes::Ours, Self::axes(thing)))
                    .collect();
                if row.len() > 1 {
                    self.moves(n, &frames, false, &row);
                }
            }
        }
        Ok(())
    }

    fn note(&mut self, name: &str, what: &str) {
        self.notes.insert(format!("'{name}' {what}"));
    }

    /// The materials of the slots of a thing.
    fn slots(&self, o: &At<'a>) -> Vec<Option<At<'a>>> {
        let n = o.n("totcol").clamp(0, 1024) as usize;
        let own = o.row("mat", n);
        let data = o
            .go("data")
            .map(|d| {
                let list = ["mat", "material_array"].into_iter().find(|l| d.has(l));
                d.row(list.unwrap_or("mat"), n)
            })
            .unwrap_or_default();
        let bits = o.bytes("matbits").unwrap_or(&[]);
        let pick = |i: usize| match bits.get(i) {
            Some(1) => own.get(i).copied().flatten(),
            _ => data
                .get(i)
                .copied()
                .flatten()
                .or_else(|| own.get(i).copied().flatten()),
        };
        (0..n).map(pick).collect()
    }

    /// A mesh before its modifiers.
    fn raw(&mut self, o: &At<'a>) -> Result<Body, String> {
        let data = o
            .go("data")
            .ok_or("it has no data in this file; it may come from another file")?;
        let mut warn = Vec::new();
        let made = match o.n("type") {
            MESH => {
                let mut doc = std::mem::take(&mut self.doc);
                let slots = self.slots(o);
                let used: Vec<usize> = slots
                    .iter()
                    .flatten()
                    .map(|m| self.materials.take(&mut doc, m))
                    .collect();
                self.doc = doc;
                // Nodes may bring a material that asks for them.
                let colors = o
                    .list("modifiers")
                    .iter()
                    .any(|m| m.is("NodesModifierData"))
                    || used.iter().any(|m| self.materials.colored.contains(m));
                let mut body = mesh::read(&data, colors)?;
                let names = data.list("vertex_group_names");
                let names = if names.is_empty() {
                    o.list("defbase")
                } else {
                    names
                };
                body.groups = names.iter().map(|g| g.s("name")).collect();
                Ok(body)
            }
            STRANDS | POINTS => {
                let (lines, cloud) = mesh::loose(&data).ok_or("its points are missing")?;
                let mut body = Body::default();
                (body.more.lines, body.more.cloud) = (lines, cloud);
                Ok(body)
            }
            TEXT => curve::words(&data, &mut warn).map(|mesh| Body {
                mesh,
                ..Body::default()
            }),
            _ => curve::curve(&data, &mut warn).map(|mesh| {
                let mut body = Body {
                    mesh,
                    ..Body::default()
                };
                // Only nodes need the line itself.
                if o.list("modifiers")
                    .iter()
                    .any(|m| m.is("NodesModifierData"))
                {
                    body.more.lines = curve::bare(&data);
                    body.curve = Some(false);
                }
                body
            }),
        };
        for w in warn {
            self.note(&o.name(), &format!(": {w}"));
        }
        made.map(|mut body| {
            let slots = self.slots(o);
            let mut doc = std::mem::take(&mut self.doc);
            let all = slots.iter().flatten();
            let used: Vec<usize> = all.map(|m| self.materials.take(&mut doc, m)).collect();
            self.doc = doc;
            if used.iter().any(|m| self.materials.lost.contains_key(m)) {
                body.remember();
            }
            body.slots = slots.iter().map(|s| s.map(|s| s.place())).collect();
            body
        })
    }

    /// A mesh after its modifiers.
    fn whole(&mut self, o: &At<'a>) -> Option<Body> {
        if let Some(b) = self.bodies.get(&o.id()) {
            return b.clone();
        }
        if self.working.contains(&o.id()) {
            self.note(&o.name(), "needs itself in its modifiers");
            return None;
        }
        self.working.push(o.id());
        let made = self.raw(o);
        let made = match made {
            Ok(mut body) => {
                let bare = body.clone();
                let first = self.stage.first;
                let mut near = Near {
                    reader: self,
                    of: *o,
                    frame: first,
                };
                let mut left = modify::apply(o, &mut body, &mut near);
                if form::alive(o, &near) {
                    left.extend(near.film(&bare, &mut body));
                }
                for l in left {
                    self.note(&o.name(), &format!(": {l}"));
                }
                Some(body)
            }
            Err(e) => {
                self.note(&o.name(), &format!("was left out: {e}"));
                None
            }
        };
        self.working.pop();
        self.bodies.insert(o.id(), made.clone());
        made
    }

    fn shape(&mut self, o: &At<'a>, node: usize, set: &Set) {
        let Some(data) = o.go("data") else {
            self.note(&o.name(), "has its shape in another file, which is not read; use File > External Data > Pack Linked Libraries");
            return;
        };
        let slots = self.slots(o);
        // The same mesh with the same materials is stored once.
        let mut key: Vec<usize> = slots
            .iter()
            .map(|s| s.map_or(usize::MAX, |s| s.id()))
            .collect();
        let bends = |m: &At| matches!(m.kind(), "ArmatureModifierData");
        if o.list("modifiers").iter().any(|m| !bends(m)) || !o.list("defbase").is_empty() {
            key.push(o.id());
        }
        let key = (data.id(), key);
        if !self.meshes.contains_key(&key) {
            let mut body = self.whole(o);
            let with = match &mut body {
                Some(b) => self.copied(o, b),
                None => Vec::new(),
            };
            let lines = body.as_mut().map(|b| std::mem::take(&mut b.hair));
            let lines = lines.and_then(|l| self.lined(o, &l, &body.as_ref()?.slots.clone()));
            let bare = |b: &Body| b.mesh.faces.is_empty() && (!with.is_empty() || lines.is_some());
            let made = body.filter(|b| !bare(b)).and_then(|b| self.finish(o, b));
            self.bodies.remove(&o.id());
            self.meshes.insert(key.clone(), made);
            let mut with = with;
            with.extend(lines.map(|m| (m, DMat4::IDENTITY)));
            self.with.insert(key.clone(), Rc::new(with));
        }
        let with = self.with[&key].clone();
        for (i, (mesh, m)) in with.iter().enumerate() {
            self.copies += 1;
            if self.copies > MOST_COPIES {
                self.note(
                    &o.name(),
                    &format!("has too many copies; {} were left out", with.len() - i),
                );
                break;
            }
            let at = self.local(*m, Axes::Ours, Axes::Ours);
            let n = self.node(format!("{}_{}", o.name(), i + 1), Some(node), at);
            self.doc.nodes[n].mesh = Some(*mesh);
        }
        let Some(made) = self.meshes[&key].clone() else {
            return;
        };
        self.doc.nodes[node].mesh = Some(made.mesh);
        self.shapes(&data, node, &made);
        self.bend(o, node, &made, set);
    }

    /// The surface round all metaballs of one family, which hangs on the first of them.
    fn blobs(&mut self, o: &At<'a>, node: usize, set: &Set) {
        // They belong together if their names are the same but for the number.
        let split = |n: String| match n.rsplit_once('.') {
            Some((a, b)) if !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()) => {
                (a.to_string(), b.parse::<u64>().unwrap_or(u64::MAX))
            }
            _ => (n, 0),
        };
        let (own, number) = split(o.name());
        let all = self.file.all(b"OB");
        let here = |t: &&At<'a>| t.n("type") == BLOBS && set.nodes.contains_key(&t.id());
        let family = all.iter().filter(here);
        let family: Vec<At<'a>> = family
            .filter(|t| split(t.name()).0 == own)
            .copied()
            .collect();
        if family.iter().any(|t| split(t.name()).1 < number) {
            return;
        }
        let Some(data) = o.go("data") else { return };
        let (limit, size) = (data.f("thresh"), data.f("rendersize").clamp(0.005, 10.0));
        let (first, last) = (self.stage.first, self.stage.last);
        let at = |me: &Self, f: f64| -> Vec<DMat4> {
            let back = me.stage.world(o, f).inverse();
            let one = |t: &At<'a>| back * me.stage.world(t, f);
            family.iter().map(one).collect()
        };
        let near = |a: &[DMat4], b: &[DMat4]| a.iter().zip(b).all(|(a, b)| a.abs_diff_eq(*b, 1e-5));
        let step = ((last - first) / MOST_SHAPES).ceil().max(1.0);
        let mut times = vec![(first, at(self, first))];
        let others = family.iter().any(|t| self.stage.times(t, true).is_some());
        let mut f = first + step;
        while others && f <= last {
            let now = at(self, f);
            if times.last().is_some_and(|t| !near(&t.1, &now)) {
                times.push((f, now));
            }
            f += step;
        }
        let mut shapes = Vec::new();
        for (from, places) in times {
            let one = |(t, m): (&At<'a>, DMat4)| Some(blob::blobs(&t.go("data")?, m));
            let blobs: Vec<blob::Blob> = family
                .iter()
                .zip(places)
                .filter_map(one)
                .flatten()
                .collect();
            let mesh = blob::skin(&blobs, limit, size).filter(|m| !m.faces.is_empty());
            let made = mesh.and_then(|mesh| {
                let slots = self.slots(o).into_iter().map(|s| s.map(|s| s.place()));
                let body = Body {
                    mesh,
                    slots: slots.collect(),
                    ..Body::default()
                };
                Some(self.finish(o, body)?.mesh)
            });
            shapes.push((from, made));
        }
        self.sequence(o, node, &shapes);
    }

    /// Shapes of a thing that come one after the other, each there until the next.
    fn sequence(&mut self, o: &At<'a>, node: usize, shapes: &[(f64, Option<usize>)]) {
        if let [(_, one)] = shapes {
            self.doc.nodes[node].mesh = *one;
            return;
        }
        let first = self.stage.first;
        for (k, (from, mesh)) in shapes.iter().enumerate() {
            let Some(mesh) = mesh else { continue };
            let name = format!("{}_{}", o.name(), k + 1);
            let n = self.node(name, Some(node), DMat4::IDENTITY);
            self.doc.nodes[n].mesh = Some(*mesh);
            let mut keys = vec![(*from, 1.0)];
            if *from > first {
                keys.insert(0, (first, GONE));
                self.doc.nodes[n].scale = [GONE; 3];
            }
            keys.extend(shapes.get(k + 1).map(|t| (t.0, GONE)));
            let (frames, sizes): (Vec<f64>, Vec<Vec<f64>>) =
                keys.into_iter().map(|(f, s)| (f, vec![s; 3])).unzip();
            self.channel(n, GPath::Scale, &frames, true, sizes, 1e-9);
        }
    }

    /// A drawing of strokes (grease pencil).
    fn ink(&mut self, o: &At<'a>, node: usize) {
        let Some(data) = o.go("data") else { return };
        let mut warn = Vec::new();
        for m in ["greasepencil_modifiers", "modifiers"]
            .iter()
            .flat_map(|l| o.list(l))
        {
            let kind = m
                .kind()
                .trim_end_matches("ModifierData")
                .trim_start_matches("GreasePencil");
            let kind = kind.trim_end_matches("Gpencil").to_string();
            warn.push(format!("its modifier {kind} was left out"));
        }
        let (first, last) = (self.stage.first, self.stage.last);
        let lit = o.n("dtx") & 1024 != 0;
        let mut layers = ink::layers(&data, &self.slots(o), lit, &mut warn);
        let back = self.stage.world(o, first).inverse();
        for l in &mut layers {
            if let Some(p) = l.parent {
                l.place = back * self.stage.world(&p, first) * l.place;
            }
        }
        // Where it is looked at from, to put the later strokes before the earlier ones.
        let camera = self.stage.scene.get().and_then(|s| s.go("camera"));
        let eye = camera.map(|c| self.stage.world(&c, first).w_axis.truncate());
        let eye = match eye {
            Some(e) => back.transform_point3(e),
            None => DVec3::NEG_Y * 1e4,
        };
        let mut times: Vec<f64> = layers
            .iter()
            .flat_map(|l| l.frames.iter().map(|f| f.0))
            .collect();
        times.retain(|t| *t > first && *t <= last);
        times.push(first);
        times.sort_by(f64::total_cmp);
        times.dedup();
        let mut shapes = Vec::new();
        for t in times {
            let mut all = Vec::new();
            for (k, l) in layers.iter().enumerate() {
                let i = l.frames.partition_point(|f| f.0 <= t);
                let Some((_, strokes)) = i.checked_sub(1).map(|i| &l.frames[i]) else {
                    continue;
                };
                all.extend(strokes.iter().map(|s| ink::moved(s, &l.place, k)));
            }
            let (mut mesh, paints) = ink::drawn(&all, eye);
            for p in &mut mesh.positions {
                *p = turn(*p).map(|v| v * self.unit);
            }
            shapes.push((t, self.inked(o, mesh, &paints)));
        }
        if shapes.iter().all(|s| s.1.is_none()) {
            warn.push("there is nothing to see of it".into());
        }
        self.sequence(o, node, &shapes);
        for w in warn {
            self.note(&o.name(), &format!(": {w}"));
        }
    }

    /// A drawn mesh with its colours as materials.
    fn inked(&mut self, o: &At<'a>, mut mesh: Mesh, paints: &[ink::Paint]) -> Option<usize> {
        if mesh.faces.is_empty() {
            return None;
        }
        let mut of = Vec::new();
        for p in paints {
            let known = self.inks.iter().find(|i| i.0 == *p).map(|i| i.1);
            of.push(known.unwrap_or_else(|| {
                let [r, g, b, a] = p.color.map(|v| v.clamp(0.0, 1.0));
                let (base, glow) = match p.lit {
                    true => ([r, g, b, a], [0.0; 3]),
                    false => ([0.0, 0.0, 0.0, a], [r, g, b]),
                };
                self.doc.materials.push(GMaterial {
                    name: Some(p.name.clone()),
                    base_color: base,
                    roughness: 1.0,
                    emissive: glow,
                    ior: 1.0,
                    double_sided: true,
                    metallic: 0.0,
                    alpha_cutoff: None,
                    alpha_blend: false,
                    attenuation: None,
                    transmission: 0.0,
                    finish: Finish::default(),
                    textures: Vec::new(),
                    place: UvPlace::default(),
                });
                self.inks.push((p.clone(), self.doc.materials.len() - 1));
                self.doc.materials.len() - 1
            }));
        }
        for f in &mut mesh.faces {
            let i: usize = f.tag.as_deref().and_then(|t| t.parse().ok()).unwrap_or(0);
            f.tag = Some(of[i].to_string());
        }
        let mut by_tag: Vec<(String, usize)> = of.iter().map(|m| (m.to_string(), *m)).collect();
        by_tag.dedup();
        let material = Some(by_tag[0].1);
        by_tag.remove(0);
        let prim = GPrim {
            mesh,
            material,
            by_tag,
            skin_weights: None,
            shapes: Vec::new(),
            normals: Vec::new(),
            moves: Vec::new(),
        };
        self.doc.meshes.push(GMesh {
            name: Some(format!("{}_ink", o.name())),
            shapes: Vec::new(),
            primitives: vec![prim],
        });
        Some(self.doc.meshes.len() - 1)
    }

    /// Notes where points are if any of the materials goes by it.
    fn remembers(&mut self, body: &mut Body) {
        if body.around != [[0.0; 3]; 2] {
            return;
        }
        let mut doc = std::mem::take(&mut self.doc);
        let (mut lost, mut colored) = (false, false);
        for m in body.slots.iter().flatten() {
            let m = self.materials.take(&mut doc, &self.file.at(*m));
            lost |= self.materials.lost.contains_key(&m);
            colored |= self.materials.colored.contains(&m);
        }
        self.doc = doc;
        if lost {
            if !colored {
                body.mesh.colors.clear();
            }
            body.remember();
        }
    }

    /// The meshes of the copies that go with a body, each once, and where they all are.
    fn copied(&mut self, o: &At<'a>, body: &mut Body) -> Vec<(usize, DMat4)> {
        let more = std::mem::take(&mut body.more);
        let mut all = Vec::new();
        more.leaves(DMat4::IDENTITY, 0, &mut |g, m| {
            if !g.net.faces.is_empty() && all.len() <= MOST_COPIES {
                all.push((g.clone(), m));
            }
        });
        let mut known: HashMap<*const nodes::geo::Geo, Option<usize>> = HashMap::new();
        let mut out = Vec::new();
        for (g, m) in &all {
            let lean = skewed(m);
            let old = known.get(&Rc::as_ptr(g)).copied().filter(|_| !lean);
            let mesh = old.unwrap_or_else(|| {
                let mut net = g.net.clone();
                if lean {
                    // No node can stand like that, so the mesh itself does.
                    net.turned(m);
                    if m.determinant() < 0.0 {
                        net = nodes::solids::flipped(&net, &|_| true);
                    }
                }
                let mut b = Body {
                    mesh: net.mesh(),
                    slots: g.materials.clone(),
                    smooth_by: body.smooth_by,
                    ..Body::default()
                };
                if !net.attrs.contains_key(nodes::geo::COLOR) {
                    b.mesh.colors.clear();
                }
                let made = self.finish(o, b).map(|m| m.mesh);
                if !lean {
                    known.insert(Rc::as_ptr(g), made);
                }
                made
            });
            if let Some(mesh) = mesh {
                out.push((mesh, if lean { DMat4::IDENTITY } else { *m }));
            }
        }
        out
    }

    /// A finished mesh of the document.
    fn finish(&mut self, o: &At<'a>, mut body: Body) -> Option<Made> {
        if body.mesh.faces.is_empty() {
            self.note(&o.name(), "has no faces, so there is nothing to see of it");
            return None;
        }
        self.remembers(&mut body);
        body.shaded();
        let mut doc = std::mem::take(&mut self.doc);
        let slots = body.slots.iter();
        let of: Vec<Option<usize>> = slots
            .map(|s| s.map(|m| self.materials.take(&mut doc, &self.file.at(m))))
            .collect();
        self.doc = doc;
        let mut mesh = body.mesh;
        let mut areas: BTreeMap<Option<usize>, f64> = BTreeMap::new();
        for i in 0..mesh.faces.len() {
            let slot = mesh::read_tag(mesh.faces[i].tag.as_deref()).0;
            let m = of.get(slot).or(of.last()).copied().flatten();
            *areas.entry(m).or_default() += area(&mesh, i);
            mesh.faces[i].tag = m.map(|m| m.to_string());
        }
        // Points whose material has nothing to do with the colours, or has them painted on.
        let mut plain = Vec::new();
        if !body.within && !mesh.colors.is_empty() {
            let m = &self.materials;
            let keeps = |m2: usize| m.colored.contains(&m2) && !m.lost.contains_key(&m2);
            for f in &mesh.faces {
                let own = f.tag.as_ref().and_then(|t| t.parse().ok());
                if !own.is_some_and(keeps) {
                    plain.extend(f.indices.iter().copied());
                }
            }
        }
        if areas
            .keys()
            .flatten()
            .any(|m| self.materials.lost.contains_key(m))
        {
            self.paint(o, &mut mesh, &mut areas, (body.within, body.around));
        }
        if body.within {
            mesh.colors.clear();
        }
        for p in plain {
            mesh.colors[p as usize] = [1.0; 3];
        }
        if mesh.colors.iter().all(|c| *c == [1.0; 3]) {
            mesh.colors.clear();
        }
        // What there is most of is the material of the whole.
        let main = areas
            .iter()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .and_then(|a| *a.0);
        let several = areas.len() > 1;
        let mut by_tag = Vec::new();
        let mut names: HashMap<usize, String> = HashMap::new();
        for m in areas.keys().flatten().filter(|_| several) {
            let name = self.doc.materials[*m].name.clone().unwrap_or_default();
            names.insert(*m, name.clone());
            if Some(*m) != main {
                by_tag.push((name, *m));
            }
        }
        for f in &mut mesh.faces {
            let m = f.tag.as_ref().and_then(|t| t.parse::<usize>().ok());
            f.tag = m.and_then(|m| names.get(&m).cloned());
        }
        for p in &mut mesh.positions {
            *p = turn(*p).map(|v| v * self.unit);
        }
        let shapes = body.shapes.iter().map(|s| {
            s.iter()
                .map(|d| turn(*d).map(|v| (v * self.unit) as f32))
                .collect::<Vec<_>>()
        });
        let (first, fps) = (self.stage.first, self.stage.fps);
        let moves = std::mem::take(&mut body.moves);
        let moves = moves.into_iter().map(|(f, all)| {
            let all = all.iter().map(|p| turn(*p).map(|v| (v * self.unit) as f32));
            ((f - first) / fps, all.collect())
        });
        let moves = moves.collect();
        let weighted = body.weights.iter().any(|w| !w.is_empty());
        let prim = GPrim {
            material: main,
            by_tag,
            skin_weights: weighted.then_some(body.weights),
            shapes: shapes.collect(),
            normals: Vec::new(),
            moves,
            mesh,
        };
        self.doc.meshes.push(GMesh {
            name: o.go("data").map(|d| d.name()),
            shapes: body.shape_names.clone(),
            primitives: vec![prim],
        });
        Some(Made {
            mesh: self.doc.meshes.len() - 1,
            groups: body.groups,
            shapes: body.shape_names,
            times: body.shape_times,
        })
    }

    /// Materials whose nodes make patterns are painted onto the mesh.
    fn paint(
        &mut self,
        o: &At<'a>,
        mesh: &mut Mesh,
        areas: &mut BTreeMap<Option<usize>, f64>,
        (kept, [low, size]): (bool, [[f64; 3]; 2]),
    ) {
        let within = |i: usize| -> DVec3 {
            if let Some(c) = mesh.colors.get(i).filter(|_| kept) {
                return DVec3::from_array(c.map(f64::from));
            }
            let p = mesh.positions[i];
            DVec3::from_array([0, 1, 2].map(|k| (p[k] - low[k]) / size[k].max(1e-9)))
        };
        let within: Vec<DVec3> = (0..mesh.positions.len()).map(within).collect();
        if kept {
            mesh.colors.clear();
        }
        let first = self.stage.first;
        let lost: Vec<usize> = areas.keys().flatten().copied().collect();
        let lost = lost
            .into_iter()
            .filter(|m| self.materials.lost.contains_key(m));
        for m in lost.collect::<Vec<_>>() {
            let tag = Some(m.to_string());
            let all = mesh.faces.iter().enumerate();
            let ground = paint::Ground {
                faces: all.filter(|f| f.1.tag == tag).map(|f| f.0).collect(),
                within: within.clone(),
                world: self.stage.world(o, first),
                name: o.name(),
                mesh,
            };
            let mut doc = std::mem::take(&mut self.doc);
            let stage = &self.stage;
            let file = self.file;
            let seen = |of: &At| stage.world(&file.again(of), first);
            let (now, uvs) = self
                .materials
                .paint(&mut doc, m, &ground, &seen, self.file.version);
            self.doc = doc;
            let faces = ground.faces;
            for (k, f) in faces.iter().enumerate() {
                let f = &mut mesh.faces[*f];
                f.tag = Some(now.to_string());
                if let Some(uvs) = &uvs {
                    f.uvs.clone_from(&uvs[k]);
                }
            }
            if now != m {
                let area = areas.remove(&Some(m)).unwrap_or_default();
                areas.insert(Some(now), area);
            }
        }
    }

    /// Shapes that come and go.
    fn shapes(&mut self, data: &At<'a>, node: usize, made: &Made) {
        if made.shapes.is_empty() {
            return;
        }
        self.doc.nodes[node].weights = Some(made.shapes.iter().map(|s| s.1).collect());
        let Some(key) = data.go("key") else { return };
        let moves = self.stage.moves(&key);
        if !made.times.is_empty() {
            // One after another: at any time the two around it are on.
            let t = &made.times;
            let Some((times, step)) = self.stage.span(&moves, |p| p == "eval_time") else {
                return;
            };
            let row = |f: &f64| {
                let now = moves.at("eval_time", 0, *f).unwrap_or(0.0) / 100.0;
                let mut on = vec![0.0; t.len()];
                let k = t.partition_point(|t| *t <= now);
                if k == 0 || k == t.len() {
                    on[k.saturating_sub(1)] = 1.0;
                } else {
                    let by = (now - t[k - 1]) / (t[k] - t[k - 1]);
                    (on[k - 1], on[k]) = (1.0 - by, by);
                }
                // The first is the mesh itself.
                on.split_off(1)
            };
            let rows = times.iter().map(row).collect();
            self.channel(node, GPath::Weights, &times, step, rows, 1e-5);
            return;
        }
        let blocks = key.list("block");
        let still: Vec<String> = blocks
            .iter()
            .filter(|b| b.n("flag") & 1 != 0)
            .map(|b| b.name())
            .collect();
        let path = |n: &str| {
            format!(
                "key_blocks[\"{}\"].value",
                n.replace('\\', "\\\\").replace('"', "\\\"")
            )
        };
        // Those switched off stay so.
        let one = |s: &(String, f64)| {
            if still.contains(&s.0) {
                String::new()
            } else {
                path(&s.0)
            }
        };
        let paths: Vec<String> = made.shapes.iter().map(one).collect();
        let Some((times, step)) = self.stage.span(&moves, |p| paths.iter().any(|q| q == p)) else {
            return;
        };
        let at = |f: &f64| {
            let one = |(p, s): (&String, &(String, f64))| {
                // No further than its slider goes.
                let b = blocks.iter().find(|b| b.name() == s.0);
                let ends = b.map_or([0.0, 1.0], |b| [b.f("slidermin"), b.f("slidermax")]);
                let kept = |v: f64| v.min(ends[1]).max(ends[0]);
                moves.at(p, 0, *f).map_or(s.1, kept)
            };
            paths.iter().zip(&made.shapes).map(one).collect()
        };
        let rows = times.iter().map(at).collect();
        self.channel(node, GPath::Weights, &times, step, rows, 1e-5);
    }

    /// Bones that bend a mesh.
    fn bend(&mut self, o: &At<'a>, node: usize, made: &Made, set: &Set) {
        let by = o.list("modifiers").into_iter().find(|m| {
            let on = m.sub("modifier").is_some_and(|h| h.n("mode") & 2 != 0);
            on && m.is("ArmatureModifierData")
        });
        let rig = match by {
            Some(m) => m.go("object"),
            None => o
                .go("parent")
                .filter(|p| p.n("type") == ARMATURE && o.n("partype") & 15 == 4),
        };
        let Some(rig) = rig else { return };
        let Some(prim) = self.doc.meshes[made.mesh].primitives.first() else {
            return;
        };
        let Some(weights) = prim.skin_weights.clone() else {
            return;
        };
        let (Some(bones), Some(arm)) = (set.bones.get(&rig.id()), set.nodes.get(&rig.id())) else {
            self.note(
                &o.name(),
                "is bent by a rig that is not shown; it keeps its shape",
            );
            return;
        };
        let Some(bent) = self.stage.rig(&rig) else {
            return;
        };
        let which: Vec<Option<usize>> = made
            .groups
            .iter()
            .map(|g| bent.bones.iter().position(|b| &b.name == g && b.bends))
            .collect();
        let first = self.stage.first;
        let back = self.stage.world(&rig, first).inverse() * self.stage.world(o, first);
        let c = turned().transpose();
        let mut skin = GSkin {
            name: Some(rig.name()),
            ..Default::default()
        };
        for (b, n) in bent.bones.iter().zip(bones) {
            skin.joints.push(*n);
            skin.inverse_bind
                .push((c * self.ours(b.rest.inverse() * back)).to_cols_array());
        }
        // Points that no bone holds stay with the rig.
        let rest = skin.joints.len() as u32;
        let mut loose = false;
        let new = weights.iter().map(|w| {
            let mut to: Vec<(u32, f64)> = Vec::new();
            for (g, w) in w {
                if let Some(b) = which
                    .get(*g as usize)
                    .copied()
                    .flatten()
                    .filter(|_| *w > 0.0)
                {
                    to.push((b as u32, *w));
                }
            }
            let sum: f64 = to.iter().map(|t| t.1).sum();
            if sum <= 1e-9 {
                loose = true;
                return vec![(rest, 1.0)];
            }
            to.iter().map(|t| (t.0, t.1 / sum)).collect()
        });
        let new: Vec<Vec<(u32, f64)>> = new.collect();
        if loose {
            skin.joints.push(*arm);
            skin.inverse_bind.push(self.ours(back).to_cols_array());
        }
        self.doc.skins.push(skin);
        self.doc.nodes[node].skin = Some(self.doc.skins.len() - 1);
        // The weights are by group in the shared mesh and by bone here, so it gets its own if
        // another already has it.
        let used = self
            .doc
            .nodes
            .iter()
            .enumerate()
            .any(|(i, n)| i != node && n.mesh == Some(made.mesh));
        let at = if used {
            let copy = self.doc.meshes[made.mesh].clone();
            self.doc.meshes.push(copy);
            self.doc.meshes.len() - 1
        } else {
            // Later ones find the groups again.
            let copy = self.doc.meshes[made.mesh].clone();
            self.doc.meshes.push(copy);
            self.meshes
                .values_mut()
                .flatten()
                .filter(|m| m.mesh == made.mesh)
                .for_each(|m| {
                    m.mesh = self.doc.meshes.len() - 1;
                });
            made.mesh
        };
        self.doc.nodes[node].mesh = Some(at);
        self.doc.meshes[at].primitives[0].skin_weights = Some(new);
    }

    fn light(&mut self, o: &At<'a>) -> Option<usize> {
        let l = o.go("data")?;
        // An area is as large as its thing.
        let scale = self
            .stage
            .world(o, self.stage.first)
            .to_scale_rotation_translation()
            .0
            .abs();
        let area = l.n("type") == 4;
        if let Some(i) = self.lights.get(&l.id()).filter(|_| !area) {
            return Some(*i);
        }
        let power = self.power(&l, None);
        let round = || match l.n("area_shape") {
            // As large as the disk, and as a square.
            4 | 5 => (std::f64::consts::PI / 4.0).sqrt(),
            _ => 1.0,
        };
        let kind = match l.n("type") {
            1 => GLightKind::Directional { lux: power },
            2 => GLightKind::Spot {
                lumens: power,
                angle_deg: l.f("spotsize").to_degrees().clamp(1.0, 179.0),
                blend: soft_edge(l.f("spotsize"), l.f("spotblend")),
            },
            4 => {
                let long = l.f("area_size");
                let high = if matches!(l.n("area_shape"), 1 | 5) {
                    l.f("area_sizey")
                } else {
                    long
                };
                let k = round() * self.unit;
                GLightKind::Area {
                    lumens: power,
                    size: [
                        (long * scale.x * k).max(1e-4),
                        (high * scale.y * k).max(1e-4),
                    ],
                }
            }
            _ => GLightKind::Point { lumens: power },
        };
        if l.go("nodetree").is_some_and(|t| t.list("nodes").len() > 2) && l.n("use_nodes") != 0 {
            self.note(&o.name(), "has nodes of its own, which were not read");
        }
        let color = tint(&l);
        let round =
            Some(l.f("radius") * self.unit).filter(|r| *r > 0.0 && matches!(l.n("type"), 0 | 2));
        self.doc.lights.push(GLight {
            name: Some(l.name()),
            color,
            range: None,
            radius: round,
            shadows: l.n("mode") & 1 != 0,
            kind,
        });
        let i = self.doc.lights.len() - 1;
        self.lights.entry(l.id()).or_insert(i);
        Some(i)
    }

    /// Lumens of a lamp, or lux of the sun; at some value of its strength if one is given.
    fn power(&self, l: &At, watts: Option<f64>) -> f64 {
        let field = if l.has("energy_new") {
            "energy_new"
        } else {
            "energy"
        };
        let own = watts.unwrap_or_else(|| l.f(field)).max(0.0);
        let own = own
            * if l.has("exposure") {
                l.f("exposure").clamp(-32.0, 32.0).exp2()
            } else {
                1.0
            };
        let own = own / self.made.unwrap_or(1.0);
        match l.n("type") {
            1 => own * LUMENS_PER_WATT,
            // Watts reach farther in larger units.
            _ => own * LUMENS_PER_WATT * self.unit * self.unit,
        }
    }

    fn camera(&mut self, o: &At<'a>) -> Option<usize> {
        let c = o.go("data")?;
        if let Some(i) = self.cameras.get(&c.id()) {
            return Some(*i);
        }
        // The sensor's width or height is what the lens is for.
        let wide = match c.n("sensor_fit") {
            0 => self.aspect >= 1.0,
            fit => fit == 1,
        };
        let sensor = if c.n("sensor_fit") == 2 {
            c.f("sensor_y")
        } else {
            c.f("sensor_x")
        };
        let across = if wide { 1.0 / self.aspect } else { 1.0 };
        let fov = 2.0 * (sensor / 2.0 / c.f("lens").max(1e-3) * across).atan();
        if c.n("type") == 2 {
            self.note(
                &o.name(),
                "takes panoramas; it was read as a common camera (render with panorama:true)",
            );
        }
        self.doc.cameras.push(GCamera {
            name: Some(c.name()),
            fov_y_deg: fov.to_degrees().clamp(0.1, 179.0),
            ortho_height: (c.n("type") == 1)
                .then(|| (c.f("ortho_scale") * across * self.unit).max(1e-6)),
            // In widths or heights, whichever the lens is for.
            shift: ["shiftx", "shifty"].map(|s| c.f(s) / across),
            near: (c.f("clipsta") * self.unit).max(1e-4),
            far: (c.f("clipend") * self.unit).max(1e-3),
        });
        let i = self.doc.cameras.len() - 1;
        self.cameras.insert(c.id(), i);
        Some(i)
    }

    /// Lights and materials that change.
    fn changes(&mut self) -> Vec<GChange> {
        let mut out = Vec::new();
        let base = |on, what, (step, (times, values)): (bool, (Vec<f64>, Vec<Vec<f64>>))| GChange {
            on,
            what,
            by: GChannel {
                node: 0,
                path: GPath::Translation,
                step,
                times,
                values,
            },
        };
        let lights = self.file.all(b"LA");
        for l in &lights {
            let Some(i) = self.lights.get(&l.id()).copied() else {
                continue;
            };
            let moves = self.stage.moves(l);
            if let Some((times, step)) = self.stage.span(&moves, |p| p == "energy") {
                let one = |f: &f64| vec![self.power(l, moves.at("energy", 0, *f))];
                let rows: Vec<Vec<f64>> = times.iter().map(one).collect();
                let near = rows.iter().fold(0.0f64, |m, r| m.max(r[0])) * 1e-4;
                if let Some(k) = self.keys(&times, step, rows, near) {
                    out.push(base(GTarget::Light(i), "brightness", (step, k)));
                }
            }
            if let Some((times, step)) = self.stage.span(&moves, |p| p == "color") {
                let own = tint(l);
                let one = |f: &f64| {
                    (0..3)
                        .map(|k| moves.at("color", k, *f).unwrap_or(own[k]).max(0.0))
                        .collect()
                };
                if let Some(k) = self.keys(&times, step, times.iter().map(one).collect(), 1e-4) {
                    out.push(base(GTarget::Light(i), "color", (step, k)));
                }
            }
        }
        for (i, m) in self.materials.from.clone().iter().enumerate() {
            let Some(tree) = m.go("nodetree") else {
                continue;
            };
            let moves = self.stage.moves(&tree);
            let paths: BTreeSet<String> = moves.paths().map(str::to_owned).collect();
            let mut found: BTreeMap<&str, (String, [f64; 4])> = BTreeMap::new();
            for p in paths {
                match material::Spot::of(&p).and_then(|s| Materials::field(m, &s)) {
                    Some((what, own)) => {
                        found.entry(what).or_insert((p, own));
                    }
                    None => {
                        self.notes.insert(format!(
                            "material '{}': what moves in its nodes was read only in part",
                            m.name()
                        ));
                    }
                }
            }
            let now = self.doc.materials[i].clone();
            let on = GTarget::Material(i);
            // Some of what is found, over its time; `None` where that part stands still.
            let over = |names: &[&str]| {
                let ours: Vec<&str> = names
                    .iter()
                    .filter_map(|n| Some(&*found.get(n)?.0))
                    .collect();
                self.stage.span(&moves, |p| ours.contains(&p))
            };
            let at = |name: &str, f: f64| -> Option<[f64; 4]> {
                let (p, own) = found.get(name)?;
                Some([0, 1, 2, 3].map(|k| moves.at(p, k, f).unwrap_or(own[k])))
            };
            let mut all: Vec<Change> = Vec::new();
            if let Some(span) = over(&["base_color", "alpha"]) {
                let one = |f: &f64| {
                    let mut c = now.base_color;
                    if let Some(v) = at("base_color", *f) {
                        c[..3].copy_from_slice(&v[..3]);
                    }
                    if let Some(v) = at("alpha", *f) {
                        c[3] = v[0];
                    }
                    c.map(|v| v.clamp(0.0, 1.0)).to_vec()
                };
                let rows = span.0.iter().map(one).collect();
                all.push(("base_color", span, rows));
            }
            if let Some(span) = over(&["glow", "strength"]) {
                let strong = (found.get("strength").map(|s| s.1[0]))
                    .unwrap_or_else(|| Materials::strength(m));
                let plain = match strong > 0.0 {
                    true => now.emissive.map(|g| g / strong),
                    false => [1.0; 3],
                };
                let one = |f: &f64| {
                    let by = at("strength", *f).map_or(strong, |v| v[0]);
                    let c = at("glow", *f).map_or(plain, |v| [v[0], v[1], v[2]]);
                    c.map(|c| (c * by).max(0.0)).to_vec()
                };
                let rows = span.0.iter().map(one).collect();
                all.push(("emissive", span, rows));
            }
            for what in ["metallic", "roughness", "transmission"] {
                if let Some(span) = over(&[what]) {
                    let one = |f: &f64| vec![at(what, *f).map_or(0.0, |v| v[0].clamp(0.0, 1.0))];
                    let rows = span.0.iter().map(one).collect();
                    all.push((what, span, rows));
                }
            }
            if let Some(span) = over(&["location", "rotation", "scale"]) {
                let (to, turn, scale) = now.place.to_bottom();
                let rows: Vec<UvPlace> = (span.0.iter())
                    .map(|f| {
                        let two = |n: &str, or: [f64; 2]| at(n, *f).map_or(or, |v| [v[0], v[1]]);
                        let turn = at("rotation", *f).map_or(turn, |v| v[2]);
                        UvPlace::from_bottom(two("location", to), turn, two("scale", scale))
                    })
                    .collect();
                let mut add = |what, how: &dyn Fn(&UvPlace) -> Vec<f64>| {
                    all.push((what, span.clone(), rows.iter().map(how).collect()));
                };
                add("texture_offset", &|p| p.offset.to_vec());
                add("texture_scale", &|p| p.scale.to_vec());
                add("texture_turn_deg", &|p| vec![p.turn_deg]);
            }
            for (what, (times, step), rows) in all {
                if let Some(k) = self.keys(&times, step, rows, 1e-4) {
                    out.push(base(on, what, (step, k)));
                }
            }
        }
        out
    }

    /// The settings of a picture that shows it as Blender does.
    fn look(&mut self, scene: &At<'a>) {
        let mut set = Vec::new();
        let world = scene.go("world");
        let nodes = world.and_then(|w| w.go("nodetree"));
        let nodes = nodes.map(|t| t.list("nodes")).unwrap_or_default();
        let kind = |k: &str| nodes.iter().find(|n| n.s("idname") == k);
        let sky = nodes
            .iter()
            .any(|n| n.s("idname").starts_with("ShaderNodeTex"));
        if let Some(n) = kind("ShaderNodeTexEnvironment") {
            let photo = n.go("id").map(|i| i.s("name")).unwrap_or_default();
            let name = photo.rsplit(['/', '\\']).next().unwrap_or("");
            self.notes.insert(format!("the photo around the scene ('{name}') is given with each picture here: \"hdri\":{{\"path\":...}} with a .hdr or .exr file"));
        } else if sky {
            let text = "the sky around the scene is given with each picture here: \"preset\":\"sky\" with light.sun, or \"hdri\"";
            self.notes.insert(text.into());
        } else {
            let even = kind("ShaderNodeBackground").and_then(|n| {
                let sockets = n.list("inputs");
                let value = |name: &str| {
                    let s = sockets.iter().find(|s| s.s("name") == name)?;
                    s.go("default_value")
                };
                let strong = value("Strength")?.f("value");
                let [r, g, b, _] = value("Color")?.v::<4>("value");
                Some([r, g, b].map(|c| c * strong))
            });
            let old = || world.map(|w| ["horr", "horg", "horb"].map(|k| w.f(k)));
            let c = if nodes.is_empty() { old() } else { even };
            match c.filter(|c| c.iter().any(|c| *c > 5e-5)) {
                Some(c) => {
                    let [r, g, b] = c.map(|c| (c.clamp(0.0, 1000.0) * 1e4).round() / 1e4);
                    set.push(format!("\"hdri\":{{\"color\":[{r},{g},{b}]}}"));
                }
                None => set.push("\"preset\":\"none\"".into()),
            }
        }
        if let Some(v) = scene.sub("view_settings") {
            // 1 in Blender is 683 cd/m2 here, and white at 1.2 times two to the exposure.
            let ev = (683.0f64 / 1.2).log2() - v.f("exposure");
            if ev.is_finite() && ev.abs() < 30.0 && self.made.is_none() {
                set.push(format!(
                    "\"exposure_ev100\":{}",
                    (ev * 100.0).round() / 100.0
                ));
            }
            set.push(format!(
                "\"tonemap\":\"{}\"",
                match &v.s("view_transform")[..] {
                    "AgX" => "agx",
                    "Filmic" => "aces",
                    "Khronos PBR Neutral" => "neutral",
                    _ => "standard",
                }
            ));
        }
        let last = (self.stage.last - self.stage.first) / self.stage.fps * 30.0;
        let moves = match self.doc.animations.is_empty() {
            true => String::new(),
            false => format!("; it moves from frame 0 to {}", last.round()),
        };
        self.doc.notes.push(format!(
            "to see it as Blender shows it, render with {}{moves}",
            set.join(",")
        ));
    }

    /// What else is in the file and was not read.
    fn others(&mut self, scene: &At<'a>, set: &Set) {
        let from: Vec<String> = self.file.all(b"LI").iter().map(|l| l.s("name")).collect();
        if !from.is_empty() {
            self.notes.insert(format!(
                "it uses things out of other files, which are not read: {}",
                from.join(", ")
            ));
        }
        self.look(scene);
        // Movements of the rigs that are kept but not played.
        let mut names: BTreeSet<String> = BTreeSet::new();
        let all = self.file.all(b"AC");
        let rigs: Vec<At> = self
            .file
            .all(b"OB")
            .into_iter()
            .filter(|o| set.bones.contains_key(&o.id()))
            .collect();
        // By anybody, or as what an action constraint picks from.
        let mut played: HashSet<usize> = HashSet::new();
        for o in self.file.all(b"OB") {
            played.extend(o.go("adt").and_then(|a| a.go("action")).map(|a| a.id()));
            let pose = o.go("pose").map(|p| p.list("chanbase"));
            for b in pose.iter().flatten().chain([&o]) {
                let by = b.list("constraints").into_iter();
                let by = by.filter_map(|c| Some(c.go("data")?.go("act")?.id()));
                played.extend(by);
            }
        }
        for r in rigs {
            let Some(rig) = self.stage.rig(&r) else {
                continue;
            };
            for a in all.iter().filter(|a| !played.contains(&a.id())) {
                let c = Curves::only(a);
                let fits = c
                    .paths()
                    .filter_map(pose::bone_of)
                    .any(|b| rig.bones.iter().any(|o| o.name == b.0));
                if fits {
                    names.insert(a.name());
                }
            }
        }
        if !names.is_empty() {
            let some: Vec<String> = names.iter().take(20).cloned().collect();
            let more = if names.len() > 20 { ", ..." } else { "" };
            self.notes.insert(format!(
                "other movements in the file are not played by anything and were left out: {}{more}",
                some.join(", ")
            ));
        }
    }
}

fn area(m: &engine3d_geometry::Mesh, face: usize) -> f64 {
    let at = |i: u32| DVec3::from_array(m.positions[i as usize]);
    let f = &m.faces[face].indices;
    let one = |k: usize| (at(f[k]) - at(f[0])).cross(at(f[k + 1]) - at(f[0]));
    (1..f.len().saturating_sub(1))
        .map(one)
        .sum::<DVec3>()
        .length()
        / 2.0
}

/// The node and input that a path of a node tree means.
fn tint(l: &At) -> [f64; 3] {
    let own = [l.f("r"), l.f("g"), l.f("b")].map(|c| c.max(0.0));
    // By its warmth in degrees, if that is on.
    if l.has("temperature") && l.n("mode") & (1 << 24) != 0 {
        let heat = material::heat(l.f("temperature"));
        return [0, 1, 2].map(|k| own[k] * heat[k]);
    }
    own
}

/// What a modifier sees of other things.
struct Near<'a, 'l, 'r> {
    reader: &'r mut Reader<'a, 'l>,
    of: At<'a>,
    frame: f64,
}

impl modify::Others for Near<'_, '_, '_> {
    fn body(&mut self, of: &At) -> Option<Body> {
        let of = self.reader.file.again(of);
        self.reader.whole(&of)
    }

    fn seen(&self, of: &At) -> DMat4 {
        let s = &self.reader.stage;
        let of = self.reader.file.again(of);
        s.world(&self.of, self.frame).inverse() * s.world(&of, self.frame)
    }

    fn bone(&self, of: &At, name: &str) -> Option<DMat4> {
        let s = &self.reader.stage;
        let of = self.reader.file.again(of);
        let rig = s.rig(&of)?;
        Some(self.seen(&of) * s.bone(&of, &rig, rig.named(name)?, self.frame))
    }

    fn pixels(&mut self, image: &At) -> Option<Arc<Pixels>> {
        let image = self.reader.file.again(image);
        let r = &mut self.reader;
        r.materials.stored(&mut r.doc, &image)
    }

    fn world(&self) -> DMat4 {
        let s = &self.reader.stage;
        s.world(&self.of, self.frame)
    }

    fn frame(&self) -> f64 {
        self.frame
    }

    fn fps(&self) -> f64 {
        self.reader.stage.fps
    }

    fn value(&self, m: &At, name: &str, i: usize) -> Option<f64> {
        let path = own_path(m, name);
        self.reader.stage.moves(&self.of).at(&path, i, self.frame)
    }

    fn changes(&self, m: &At) -> bool {
        let path = own_path(m, "");
        let c = self.reader.stage.moves(&self.of);
        let found = c.paths().any(|p| p.starts_with(&path));
        found
    }

    fn moves(&self, of: &At) -> bool {
        let s = &self.reader.stage;
        let of = self.reader.file.again(of);
        let posed = || s.rig(&of).and_then(|r| s.pose_times(&of, &r)).is_some();
        s.times(&self.of, true).is_some() || s.times(&of, true).is_some() || posed()
    }
}

/// The path of a number of a modifier.
fn own_path(m: &At, what: &str) -> String {
    let name = m.sub("modifier").map(|h| h.s("name")).unwrap_or_default();
    let name = name.replace('\\', "\\\\").replace('"', "\\\"");
    format!("modifiers[\"{name}\"].{what}")
}

impl<'a> Near<'_, 'a, '_> {
    /// Where the points are at every frame, for modifiers that change with time.
    fn film(&mut self, bare: &Body, body: &mut Body) -> Option<String> {
        if !body.shapes.is_empty() {
            return Some(
                "modifiers that change with time and shapes (shape keys) do not go together here; it is as at the first frame"
                    .into(),
            );
        }
        if !body.more.copies.of.is_empty() {
            return Some("its nodes change with time, but so many copies stand still here".into());
        }
        let (first, last) = (self.reader.stage.first, self.reader.stage.last);
        let n = body.mesh.positions.len();
        // Fewer moments for very fine things; what is between is made evenly.
        let most = (MOST_MOVED / n.max(1)).clamp(2, 1000) as f64;
        let step = ((last - first) / most).ceil().max(1.0);
        let mut row = vec![(first, body.mesh.positions.clone())];
        let mut f = first;
        while f < last {
            f = (f + step).min(last);
            self.frame = f;
            let mut now = bare.clone();
            let of = self.of;
            modify::apply(&of, &mut now, self);
            if now.mesh.positions.len() != n {
                return Some(
                    "its modifiers make another number of points at other times; it is as at the first frame"
                        .into(),
                );
            }
            row.push((f, now.mesh.positions));
        }
        self.frame = first;
        // Without the moments it stands still, but for the last before and the first after.
        let same = |a: &Moment, b: &Moment| a.1 == b.1;
        let mut out: Vec<Moment> = Vec::new();
        for (i, r) in row.iter().enumerate() {
            let before = i == 0 || !same(r, &row[i - 1]);
            let after = row.get(i + 1).is_some_and(|b| !same(r, b));
            if i == 0 || before || after {
                out.push(r.clone());
            }
        }
        if out.len() > 1 {
            body.moves = out;
        }
        None
    }
}

/// A frame and where all points are then.
type Moment = (f64, Vec<[f64; 3]>);

/// Most shapes that follow one another where metaballs move.
const MOST_SHAPES: f64 = 90.0;

/// How large something is that is not there.
const GONE: f64 = 1e-5;

/// Most points, over all moments, of a thing that modifiers move.
const MOST_MOVED: usize = 12_000_000;

/// A rig for those that need only its bones.
pub(crate) type Bones = std::rc::Rc<Rig>;
