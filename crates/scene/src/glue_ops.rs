//! Things that hold together in `physics.simulate` until they are hit.

use super::super::super::{Changes, Ctx};
use super::super::positive;
use super::{invalid, ranged, rigid, vector, write_tracks, Named, Place, Poses};
use crate::model::{Node, Scene, Track, Trs, TICKS_PER_FRAME};
use crate::ops::attach;
use engine3d_physics::{Body, Burst, Glue, Outcome};
use engine3d_protocol::{self as p, ErrorInfo, Interpolation, TrackPath};
use glam::{DMat4, DVec3};
use std::sync::Arc;

/// Joules a square metre of crack takes at strength 1.
const POTTERY: f64 = 300.0;
/// As good as gone: a scale of 0 is not a turn of anything.
const GONE: f64 = 1e-6;

fn whole_id(group: &str) -> String {
    format!("whole_{group}")
}

/// Takes back what an earlier run did to show broken things whole at first.
pub fn mend(scene: &mut Scene, nodes: &[p::FallingNode], ch: &mut Changes) {
    let names: Vec<&str> = nodes
        .iter()
        .map(|n| match n {
            p::FallingNode::Id(id) => id.as_str(),
            p::FallingNode::Settings(s) => s.node.as_str(),
        })
        .collect();
    let named = |id: &str| {
        names.iter().any(|n| match n.strip_suffix('*') {
            Some(start) => id.starts_with(start),
            None => id == *n,
        })
    };
    let groups: Vec<String> = scene
        .nodes
        .iter()
        .filter(|(id, n)| {
            let shown = scene.nodes.get(&whole_id(id));
            n.whole.is_some()
                && shown.is_some_and(|w| w.parent.as_ref() == Some(*id))
                && (named(id) || n.children.iter().any(|c| named(c)))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for g in groups {
        let gone = whole_id(&g);
        let children = scene.nodes[&g].children.clone();
        for c in children {
            scene.tracks.remove(&(c, TrackPath::Scale));
        }
        if let Some(n) = scene.nodes.get_mut(&g) {
            Arc::make_mut(n).children.retain(|c| *c != gone);
        }
        scene.nodes.remove(&gone);
        scene.tracks.retain(|(node, _), _| *node != gone);
        ch.delete(&gone);
    }
}

/// Falling nodes that were given a strength, in groups by the entry that named them.
pub fn glued(scene: &Scene, cx: &Ctx, all: &[Named]) -> Result<Vec<Glue>, ErrorInfo> {
    let mut out: Vec<(&str, Glue)> = Vec::new();
    for (i, (id, field, s)) in all.iter().enumerate() {
        let base = field.trim_end_matches("/node");
        let at = |f: &str| format!("{base}/{f}");
        let Some(strength) = s.strength else {
            if s.anchored.is_some() {
                let m = "anchored needs a strength: without one nothing holds";
                return Err(invalid(cx, &at("anchored"), id, m));
            }
            continue;
        };
        let strength = positive(cx, &at("strength"), strength, id)?.min(1e9);
        let anchored = s.anchored.unwrap_or(false);
        if anchored && s.release.is_some() {
            let m = "anchored things stay until they are hit: leave release out";
            return Err(invalid(cx, &at("release"), id, m));
        }
        match out.iter_mut().find(|g| g.0 == field) {
            Some(g) => g.1.bodies.push(i),
            None => out.push((
                field,
                Glue {
                    bodies: vec![i],
                    hold: strength * POTTERY,
                    anchored,
                },
            )),
        }
    }
    for (field, g) in &out {
        if let [one] = g.bodies[..] {
            let id = &all[one].0;
            let m = format!("node '{id}' is one piece, so it cannot break");
            let mut e = invalid(cx, field, id, m);
            if scene.nodes[id].mesh.is_some() {
                e = e.with_hint(format!(
                    "Cut it first: {{\"op\":\"node.break\",\"id\":\"{id}\"}}."
                ));
            }
            return Err(e);
        }
    }
    Ok(out.into_iter().map(|g| g.1).collect())
}

/// The mass of a broken thing is that of all its pieces together.
pub fn share_mass(scene: &Scene, all: &[Named], glued: &[Glue], bodies: &mut [Body]) {
    for g in glued {
        let (id, _, s) = &all[g.bodies[0]];
        let group = scene.nodes[id].parent.as_ref() == Some(&s.node);
        let Some(mass) = s.mass.filter(|_| group) else {
            continue;
        };
        let volume = |b: &Body| -> f64 {
            let parts = b.parts.iter().map(|p| {
                let at = |i: u32| p.points[i as usize];
                let t = p.triangles.iter();
                t.map(|t| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0)
                    .sum::<f64>()
            });
            f64::abs(parts.sum::<f64>()).max(1e-300)
        };
        let sum: f64 = g.bodies.iter().map(|b| volume(&bodies[*b])).sum();
        for &b in &g.bodies {
            bodies[b].mass = Some(mass * volume(&bodies[b]) / sum);
        }
    }
}

pub fn bursts(
    cx: &Ctx,
    o: &p::PhysicsSimulate,
    (from, to): (i64, i64),
) -> Result<Vec<Burst>, ErrorInfo> {
    let mut out = Vec::new();
    for (i, b) in o.bursts.iter().flatten().enumerate() {
        let at = |f: &str| format!("bursts/{i}/{f}");
        let frame = b.frame.unwrap_or(from);
        if !(from..to).contains(&frame) {
            let m = format!("frame must be {from} to {}, got {frame}", to - 1);
            return Err(invalid(cx, &at("frame"), "", m));
        }
        out.push(Burst {
            at: vector(cx, &at("at"), b.at, 1e6)?,
            frame: (frame - from) as usize,
            speed: ranged(cx, &at("speed"), b.speed.unwrap_or(10.0), 1000.0, "")?,
            radius: positive(cx, &at("radius"), b.radius.unwrap_or(3.0), "")?,
        });
    }
    Ok(out)
}

fn scale_keys(scene: &mut Scene, id: &str, keys: &[(i64, DVec3)]) {
    let keys = keys.iter();
    let track = Track {
        interpolation: Interpolation::Step,
        keys: keys
            .map(|(f, s)| (f * TICKS_PER_FRAME, s.to_array().to_vec()))
            .collect(),
    };
    let key = (id.to_owned(), TrackPath::Scale);
    scene.tracks.insert(key, Arc::new(track));
}

/// Says what became of each, and shows what was cut by `node.break` whole until it breaks:
/// glass without cracks, and smooth things without seams.
pub fn store(
    scene: &mut Scene,
    all: &[Named],
    glued: &[Glue],
    poses: &Poses,
    done: &Outcome,
    (from, settle): (i64, bool),
    ch: &mut Changes,
) {
    for (g, held) in glued.iter().zip(&done.glued) {
        let (first, _, s) = &all[g.bodies[0]];
        let name = &s.node;
        if g.anchored && held.anchors == 0 {
            ch.warnings.push(format!(
                "physics.simulate: '{name}' is anchored but touches neither the floor nor anything still, so it falls"
            ));
        }
        if held.parts > 1 {
            ch.warnings.push(format!(
                "physics.simulate: '{name}' is in {} parts from the start: only what touches holds together",
                held.parts
            ));
        }
        if held.broke.is_none() {
            ch.warnings.push(format!(
                "physics.simulate: '{name}' did not break; a lower strength or a harder hit would"
            ));
        }
        let Some(group) = scene.nodes[first].parent.clone().filter(|_| !settle) else {
            continue;
        };
        let ids: Vec<&String> = g.bodies.iter().map(|b| &all[*b].0).collect();
        let node = scene.nodes[&group].clone();
        let Some(was) = &node.whole else { continue };
        let id = whole_id(&group);
        let ready = held.parts == 1
            && scene.meshes.contains_key(&was.mesh)
            && scene.kind_of(&id).is_none()
            && node.children.iter().all(|c| ids.contains(&c));
        if !ready {
            continue;
        }
        let scale = DVec3::from_array(was.scale);
        let places = &done.bodies[g.bodies[0]];
        // At the frame it breaks this piece may be off on its own.
        let last = held.broke.map_or(places.len() - 1, |f| f.saturating_sub(1));
        let start = rigid(&places[0]).inverse() * poses.at(0).world[&group];
        let mut path = Vec::with_capacity(last + 1);
        for (k, at) in places.iter().enumerate().take(last + 1) {
            let local: DMat4 = poses.at(k).world[&group].inverse() * rigid(at) * start;
            let (_, turn, at) = local.to_scale_rotation_translation();
            path.push(Place {
                at,
                turn: turn.normalize(),
            });
        }
        let one = Node {
            parent: Some(group.clone()),
            children: Vec::new(),
            mesh: Some(was.mesh.clone()),
            material: node.material.clone(),
            local: Trs {
                scale: (scale * GONE).to_array(),
                ..Trs::default()
            },
            visible: true,
            skin: None,
            shapes: Default::default(),
            materials: node.materials.clone(),
            whole: None,
            one: false,
        };
        scene.nodes.insert(id.clone(), Arc::new(one));
        attach(scene, &id, Some(&group));
        ch.create(&id);
        let b = scene.meshes[&was.mesh].local_bounds;
        write_tracks(
            scene,
            &id,
            from,
            &path,
            ((b.max - b.min) * scale).abs().max_element(),
        );
        let shown = |a: DVec3, b: DVec3| match held.broke {
            Some(f) => vec![(from, a), (from + f as i64, b)],
            None => vec![(from, a)],
        };
        scale_keys(scene, &id, &shown(scale, scale * GONE));
        for c in ids {
            let full = DVec3::from_array(scene.nodes[c].local.scale);
            scale_keys(scene, c, &shown(full * GONE, full));
        }
    }
}
