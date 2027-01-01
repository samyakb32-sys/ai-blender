//! Copies of a node with everything below it: its parts, their motion, skins, rules and lamps.

use super::super::{attach, finite3, new_id_at, set_trs, unknown, valid_id, Changes, Ctx};
use super::physics_ops::subtree;
use crate::eval::Pose;
use crate::model::{Kind, Light, Node, Rule, Scene, Track, Trs};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, TrackPath};
use glam::{DMat4, DQuat, DVec3};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Most nodes all copies of one operation may have together.
const MAX_COPIED: usize = 20_000;

/// How a copy lies beside the node it was made from, both seen from their parent.
#[derive(Clone, Copy)]
pub(super) struct Way {
    /// Moves places.
    pub at: DMat4,
    /// Turns, after the mirror.
    pub turn: DQuat,
    pub scale: DVec3,
    /// The axis that is mirrored.
    pub flip: Option<usize>,
}

impl Way {
    /// From one placing to another, without a mirror.
    pub fn between(old: &Trs, new: &Trs) -> Way {
        let v = DVec3::from_array;
        let turn = DQuat::from_array(new.rotation) * DQuat::from_array(old.rotation).inverse();
        Way {
            at: DMat4::from_translation(v(new.translation))
                * DMat4::from_quat(turn)
                * DMat4::from_translation(-v(old.translation)),
            turn,
            scale: v(new.scale) / v(old.scale),
            flip: None,
        }
    }

    /// The other side of the plane where `axis` is `plane`.
    fn mirror(axis: usize, plane: f64) -> Way {
        let mut s = DVec3::ONE;
        s[axis] = -1.0;
        let mut t = DVec3::ZERO;
        t[axis] = 2.0 * plane;
        Way {
            at: DMat4::from_translation(t) * DMat4::from_scale(s),
            turn: DQuat::IDENTITY,
            scale: s,
            flip: Some(axis),
        }
    }

    fn turned(&self, q: [f64; 4]) -> [f64; 4] {
        let mut q = q;
        if let Some(a) = self.flip {
            // The axis of a turn seen in a mirror keeps its part across the mirror.
            for k in (0..3).filter(|k| *k != a) {
                q[k] = -q[k];
            }
        }
        (self.turn * DQuat::from_array(q)).normalize().to_array()
    }

    fn trs(&self, t: &Trs) -> Trs {
        Trs {
            translation: self
                .at
                .transform_point3(DVec3::from_array(t.translation))
                .to_array(),
            rotation: self.turned(t.rotation),
            scale: (DVec3::from_array(t.scale) * self.scale).to_array(),
        }
    }

    fn track(&self, path: TrackPath, t: &Track) -> Track {
        let mut t = t.clone();
        for (_, v) in &mut t.keys {
            let three = |v: &[f64]| DVec3::new(v[0], v[1], v[2]);
            *v = match path {
                TrackPath::Translation => self.at.transform_point3(three(v)).to_array().to_vec(),
                TrackPath::Scale => (three(v) * self.scale).to_array().to_vec(),
                _ => self.turned([v[0], v[1], v[2], v[3]]).to_vec(),
            };
        }
        t
    }
}

/// The lamp carried along.
fn along(cx: &Ctx, field: &str, light: &Light, moved: &DMat4) -> Result<Light, ErrorInfo> {
    let mut light = light.clone();
    if let Light::Point { position, .. }
    | Light::Spot { position, .. }
    | Light::Area { position, .. } = &mut light
    {
        let at = moved.transform_point3(DVec3::from_array(*position));
        *position = finite3(cx, field, at.to_array())?;
    }
    if let Light::Spot { direction, .. } | Light::Area { direction, .. } = &mut light {
        let d = DVec3::from_array(*direction);
        *direction = moved.transform_vector3(d).normalize_or(d).to_array();
    }
    if let (Light::Area { roll_deg, .. }, true) = (&mut light, moved.determinant() < 0.0) {
        *roll_deg = -*roll_deg;
    }
    Ok(light)
}

/// A node with all below it, ready to be copied.
pub(super) struct Tree {
    pub root: Arc<Node>,
    /// The node first, parents before what is below them.
    ids: Vec<String>,
    skins: Vec<String>,
    rules: Vec<String>,
    lights: Vec<String>,
    /// Where the node and what it hangs on are in the world.
    parent: DMat4,
}

impl Tree {
    pub fn of(scene: &Scene, cx: &Ctx, id: &str) -> Result<Tree, ErrorInfo> {
        let root = scene.nodes.get(id);
        let root = root.ok_or_else(|| unknown(scene, cx, "id", id, Kind::Node))?;
        let ids = subtree(scene, id);
        let all: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        let mut skins = BTreeSet::new();
        for n in &ids {
            let Some(skin) = &scene.nodes[n].skin else {
                continue;
            };
            if let Some(j) = scene.skins[skin]
                .joints
                .iter()
                .find(|j| !all.contains(j.as_str()))
            {
                let m = format!(
                    "node '{n}' is bent by joint '{j}', which is not below '{id}': a copy would lie exactly on it"
                );
                return Err(cx
                    .err(ErrorCode::InvalidValue, "id", m)
                    .with_id(n)
                    .with_hint("Copy the node that holds the skinned mesh and its joints."));
            }
            skins.insert(skin.clone());
        }
        // Rules among the parts, and those that tie a part to something outside. What places the
        // whole is left to the copy.
        let rules = scene.constraints.iter().filter(|(_, c)| {
            c.on_node()
                && c.followers().iter().all(|f| all.contains(f))
                && !c.followers().contains(&id)
        });
        let own = format!("{id}_");
        let lights = scene
            .lights
            .iter()
            .filter(|(l, light)| match scene.carried.get(*l) {
                Some(node) => all.contains(node.as_str()),
                None => l.starts_with(&own) && !matches!(***light, Light::Directional { .. }),
            });
        let pose = Pose::try_evaluate_nodes(scene, None, &[id]).map_err(|mut e| {
            e.path = Some(format!("/ops/{}/id", cx.index));
            e.op_index = Some(cx.index);
            e
        })?;
        Ok(Tree {
            root: root.clone(),
            parent: match &root.parent {
                Some(up) => pose.world.get(up).copied().unwrap_or(DMat4::IDENTITY),
                None => DMat4::IDENTITY,
            },
            skins: skins.into_iter().collect(),
            rules: rules.map(|(k, _)| k.clone()).collect(),
            lights: lights.map(|(k, _)| k.clone()).collect(),
            ids,
        })
    }

    /// Refuses more copies than a scene can hold.
    pub fn room_for(&self, cx: &Ctx, field: &str, copies: usize) -> Result<(), ErrorInfo> {
        let n = copies.saturating_mul(self.ids.len());
        if self.ids.len() == 1 || n <= MAX_COPIED {
            return Ok(());
        }
        let m = format!(
            "{copies} copies of '{}' with its {} parts would be {n} nodes; the limit is {MAX_COPIED}",
            self.ids[0],
            self.ids.len() - 1
        );
        Err(cx
            .err(ErrorCode::InvalidValue, field, m)
            .with_id(&self.ids[0]))
    }

    /// All its corners, as they would be if the node itself were not moved, turned or scaled.
    pub fn points(&self, scene: &Scene) -> Vec<DVec3> {
        let mut at: BTreeMap<&str, DMat4> = BTreeMap::new();
        let mut out = Vec::new();
        for id in &self.ids {
            let n = &scene.nodes[id];
            let up = n.parent.as_deref().and_then(|p| at.get(p));
            let here = up.map_or(DMat4::IDENTITY, |m| *m * n.local.matrix());
            at.insert(id, here);
            if let Some(m) = n.mesh.as_ref().and_then(|m| scene.meshes.get(m)) {
                let p = m.mesh.positions.iter();
                out.extend(p.map(|p| here.transform_point3(DVec3::from_array(*p))));
            }
        }
        out
    }

    /// Makes the copy `new`. Its parts take their names from it.
    pub fn copy(
        &self,
        scene: &mut Scene,
        cx: &Ctx,
        (field, new): (&str, &str),
        way: &Way,
        ch: &mut Changes,
    ) -> Result<(), ErrorInfo> {
        new_id_at(scene, cx, field, new)?;
        let id = &self.ids[0];
        let mut names: BTreeMap<&str, String> = BTreeMap::from([(id.as_str(), new.to_owned())]);
        let mut taken: BTreeSet<String> = BTreeSet::from([new.to_owned()]);
        let others = [&self.ids[1..], &self.skins, &self.rules, &self.lights];
        for old in others.into_iter().flatten() {
            let rest = old.strip_prefix(id.as_str()).filter(|r| r.starts_with('_'));
            let mut name = match rest {
                Some(rest) => format!("{new}{rest}"),
                None => format!("{new}_{old}"),
            };
            if taken.contains(&name) {
                name = format!("{new}_{old}");
            }
            if self.rules.contains(old) {
                valid_id(cx, field, &name)?;
                if scene.constraints.contains_key(&name) {
                    let m = format!("the copy's rule would be called '{name}', which is taken");
                    return Err(cx.err(ErrorCode::DuplicateId, field, m).with_id(&name));
                }
            } else {
                new_id_at(scene, cx, field, &name)?;
            }
            taken.insert(name.clone());
            names.insert(old, name);
        }
        let named = |s: &str| names.get(s).cloned().unwrap_or_else(|| s.to_owned());
        for (k, old) in self.ids.iter().enumerate() {
            let mut n = Node::clone(&scene.nodes[old]);
            if k == 0 {
                n.local = way.trs(&self.root.local);
                finite3(cx, field, n.local.translation)?;
                finite3(cx, field, n.local.scale)?;
            } else {
                n.parent = n.parent.as_deref().map(named);
            }
            for c in &mut n.children {
                *c = named(c);
            }
            n.skin = n.skin.as_deref().map(named);
            scene.nodes.insert(names[old.as_str()].clone(), Arc::new(n));
            if k == 0 {
                ch.create(new);
            } else {
                ch.create_quietly(&names[old.as_str()]);
            }
            for path in [
                TrackPath::Translation,
                TrackPath::Rotation,
                TrackPath::Scale,
            ] {
                if let Some(t) = scene.tracks.get(&(old.clone(), path)).cloned() {
                    let t = if k == 0 {
                        Arc::new(way.track(path, &t))
                    } else {
                        t
                    };
                    scene.tracks.insert((named(old), path), t);
                }
            }
            let shapes = scene.shape_tracks.range((old.clone(), String::new())..);
            let shapes = shapes.take_while(|((n, _), _)| n == old);
            let shapes: Vec<_> = shapes.map(|((_, s), t)| (s.clone(), t.clone())).collect();
            for (s, t) in shapes {
                scene.shape_tracks.insert((named(old), s), t);
            }
            if let Some(t) = scene.fades.get(old).cloned() {
                scene.fades.insert(named(old), t);
            }
            if let Some(h) = scene.hides.get(old).cloned() {
                scene.hides.insert(named(old), h);
            }
            // A light for one thing is also for its copies.
            for l in scene.links.values_mut() {
                let l = Arc::make_mut(l);
                for list in l.only.iter_mut().chain([&mut l.except]) {
                    if list.contains(old) {
                        list.insert(named(old));
                    }
                }
            }
        }
        attach(scene, new, self.root.parent.as_deref());
        if let Some(up) = &self.root.parent {
            ch.update(up);
        }
        for old in &self.skins {
            let mut s = (*scene.skins[old]).clone();
            for j in &mut s.joints {
                *j = named(j);
            }
            scene.skins.insert(named(old), Arc::new(s));
            ch.create_quietly(&names[old.as_str()]);
        }
        for old in &self.rules {
            let mut c = (*scene.constraints[old]).clone();
            c.node = named(&c.node);
            c.target = named(&c.target);
            if let Rule::Line { nodes, .. }
            | Rule::Circle { nodes, .. }
            | Rule::Reach { chain: nodes, .. } = &mut c.rule
            {
                for n in nodes {
                    *n = named(n);
                }
            }
            scene.constraints.insert(named(old), Arc::new(c));
        }
        let old = self.parent * self.root.local.matrix();
        let moved = self.parent * scene.nodes[new].local.matrix() * old.inverse();
        for l in &self.lights {
            let name = names[l.as_str()].clone();
            let light = match scene.carried.get(l).map(|n| named(n)) {
                Some(node) => {
                    scene.carried.insert(name.clone(), node);
                    Light::clone(&scene.lights[l])
                }
                None => along(cx, field, &scene.lights[l], &moved)?,
            };
            scene.lights.insert(name.clone(), Arc::new(light));
            // Brightness and colour over time; a place over time is the first lamp's own.
            let values = scene.values.range((l.clone(), String::new())..);
            let values = values.take_while(|((n, _), _)| n == l);
            let own = scene.carried.contains_key(l);
            let values = values.filter(|((_, f), _)| {
                own || (f != "position" && f != "target" && f != "direction")
            });
            let values: Vec<_> = values.map(|((_, f), t)| (f.clone(), t.clone())).collect();
            for (f, t) in values {
                scene.values.insert((name.clone(), f), t);
            }
            ch.create_quietly(&name);
        }
        Ok(())
    }

    /// Whether anything but its shape comes along.
    pub fn single(&self) -> bool {
        self.ids.len() == 1
    }

    /// Puts the node itself where a copy would go.
    pub fn shift(
        &self,
        scene: &mut Scene,
        cx: &Ctx,
        field: &str,
        way: &Way,
    ) -> Result<(), ErrorInfo> {
        let id = &self.ids[0];
        let mut n = Node::clone(&scene.nodes[id]);
        n.local = way.trs(&self.root.local);
        finite3(cx, field, n.local.translation)?;
        finite3(cx, field, n.local.scale)?;
        scene.nodes.insert(id.clone(), Arc::new(n));
        for path in [
            TrackPath::Translation,
            TrackPath::Rotation,
            TrackPath::Scale,
        ] {
            if let Some(t) = scene.tracks.get_mut(&(id.clone(), path)) {
                *t = Arc::new(way.track(path, t));
            }
        }
        let old = self.parent * self.root.local.matrix();
        let moved = self.parent * scene.nodes[id].local.matrix() * old.inverse();
        for l in self
            .lights
            .iter()
            .filter(|l| !scene.carried.contains_key(*l))
            .cloned()
            .collect::<Vec<_>>()
            .iter()
        {
            let light = along(cx, field, &scene.lights[l], &moved)?;
            scene.lights.insert(l.clone(), Arc::new(light));
        }
        Ok(())
    }
}

pub fn node_copy(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodeCopy,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let tree = Tree::of(scene, cx, &o.id)?;
    let start = match o.mirror {
        Some(axis) => {
            if !tree.rules.is_empty() {
                let m = format!(
                    "the parts of '{}' are placed by rules ('{}'), which a mirror would not turn round",
                    o.id, tree.rules[0]
                );
                return Err(cx.err(ErrorCode::InvalidValue, "mirror", m).with_id(&o.id));
            }
            let plane = super::super::finite(cx, "plane", o.plane.unwrap_or(0.0))?;
            Way::mirror(axis.index(), plane)
        }
        None => {
            if o.plane.is_some() {
                let m = "plane is where the mirror stands; give mirror as well";
                return Err(cx.err(ErrorCode::InvalidValue, "plane", m).with_id(&o.id));
            }
            Way::between(&tree.root.local, &tree.root.local)
        }
    };
    let first = start.trs(&tree.root.local);
    let mut to = first;
    set_trs(
        cx,
        &mut to,
        o.translation,
        o.rotation,
        o.rotation_euler_deg,
        o.rotation_axis_angle_deg,
        o.scale,
    )?;
    if let Some(by) = o.by {
        if o.translation.is_some() {
            let m = "give translation (the place) or by (how far from the node), not both";
            return Err(cx.err(ErrorCode::InvalidValue, "by", m).with_id(&o.id));
        }
        let by = DVec3::from_array(finite3(cx, "by", by)?);
        to.translation = (DVec3::from_array(to.translation) + by).to_array();
    }
    let then = Way::between(&first, &to);
    let way = Way {
        at: then.at * start.at,
        turn: then.turn,
        scale: then.scale * start.scale,
        flip: start.flip,
    };
    if o.mirror.is_none() && to == tree.root.local {
        ch.warnings.push(format!(
            "node.copy '{}': the copy lies exactly on '{}'; give by, translation or mirror",
            o.to, o.id
        ));
    }
    tree.copy(scene, cx, ("to", &o.to), &way, ch)?;
    if let Some(on) = &o.on {
        super::stand_ops::settle(scene, cx, std::slice::from_ref(&o.to), on, Some(0.0), ch)?;
    }
    if !tree.single() {
        ch.notes.push(format!(
            "node.copy: '{}' has all {} parts of '{}', named after it ({})",
            o.to,
            tree.ids.len() - 1,
            o.id,
            scene.nodes[&o.to]
                .children
                .first()
                .map_or("", String::as_str),
        ));
    }
    Ok(())
}
