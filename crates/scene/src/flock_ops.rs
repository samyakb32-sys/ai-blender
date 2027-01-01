//! `flock.create`: birds, bats, butterflies and fish that stay together and keep clear of things.

use std::collections::BTreeSet;
use std::sync::Arc;

use engine3d_geometry::flock::{body, Flock, Goal, Habit, Kind as Form, Order, Solid};
use engine3d_protocol::{self as p, ErrorInfo, FlockKind, FlockOrder, TrackPath};
use glam::{DQuat, DVec3};

use super::super::{attach, detach, finite3, new_id, new_id_at, require, Changes, Ctx, MAX_FRAME};
use super::copy_ops::{Tree, Way};
use super::liquid_ops::frames;
use super::person_ops::seed;
use super::physics_ops::{
    frames_per_second, invalid, poses, skinned, subtree, triangles, write_steps,
};
use crate::eval::Pose;
use crate::model::{Kind, Material, MeshAsset, Node, Scene, Trs};

const MOST: u32 = 600;
/// Most places all of them together may have over time.
const MOST_PLACES: usize = 250_000;
/// Triangles that can be in the way.
const MOST_SOLID: usize = 3_000_000;

fn form(kind: FlockKind) -> Form {
    match kind {
        FlockKind::Bird => Form::Bird,
        FlockKind::Pigeon => Form::Pigeon,
        FlockKind::Crow => Form::Crow,
        FlockKind::Gull => Form::Gull,
        FlockKind::Goose => Form::Goose,
        FlockKind::Bat => Form::Bat,
        FlockKind::Butterfly => Form::Butterfly,
        FlockKind::Fish => Form::Fish,
    }
}

/// A smooth line through the places, in even steps.
fn smooth(places: &[DVec3], step: f64) -> Vec<DVec3> {
    let n = places.len();
    let at = |k: isize| {
        if k < 0 {
            places[0] * 2.0 - places[1]
        } else if k as usize >= n {
            places[n - 1] * 2.0 - places[n - 2]
        } else {
            places[k as usize]
        }
    };
    let mut fine = vec![places[0]];
    for k in 0..n as isize - 1 {
        let [a, b, c, d] = [-1, 0, 1, 2].map(|o| at(k + o));
        for j in 1..=64 {
            let t = f64::from(j) / 64.0;
            let (t2, t3) = (t * t, t * t * t);
            fine.push(
                0.5 * (b * 2.0
                    + (c - a) * t
                    + (a * 2.0 - b * 5.0 + c * 4.0 - d) * t2
                    + (b * 3.0 - a - c * 3.0 + d) * t3),
            );
        }
    }
    let long: f64 = fine.windows(2).map(|w| w[0].distance(w[1])).sum();
    let count = (long / step).ceil().clamp(1.0, 20_000.0);
    let step = long / count;
    let mut out = vec![fine[0]];
    let mut gone = 0.0;
    for w in fine.windows(2) {
        let d = w[0].distance(w[1]);
        while out.len() as f64 * step <= gone + d && out.len() < count as usize {
            let t = (out.len() as f64 * step - gone) / d;
            out.push(w[0].lerp(w[1], t));
        }
        gone += d;
    }
    out.push(fine[fine.len() - 1]);
    out
}

fn number(
    cx: &Ctx,
    o: &p::FlockCreate,
    field: &str,
    v: Option<f64>,
    (lo, hi): (f64, f64),
) -> Result<Option<f64>, ErrorInfo> {
    match v {
        Some(v) if !(lo..=hi).contains(&v) => {
            let m = format!("{field} must be {lo} to {hi}, got {v}");
            Err(invalid(cx, field, &o.id, m))
        }
        v => Ok(v),
    }
}

/// Where a node is in every frame.
fn places(
    scene: &Scene,
    cx: &Ctx,
    id: &str,
    (from, to): (i64, i64),
) -> Result<Vec<DVec3>, ErrorInfo> {
    let all = poses(scene, cx, Some((from, to)), &[id])?;
    Ok(all
        .0
        .iter()
        .map(|q| q.world[id].w_axis.truncate())
        .collect())
}

/// What stands about, as it is at the start.
fn solid(
    scene: &Scene,
    cx: &Ctx,
    o: &p::FlockCreate,
    from: i64,
    not: &BTreeSet<String>,
) -> Result<Option<Solid>, ErrorInfo> {
    let mut ids = BTreeSet::new();
    match &o.avoid {
        Some(list) => {
            for (i, id) in list.iter().enumerate() {
                require(scene, cx, &format!("avoid/{i}"), id, Kind::Node)?;
                ids.extend(subtree(scene, id));
            }
        }
        None => ids.extend(scene.nodes.keys().cloned()),
    }
    ids.retain(|id| {
        scene.nodes[id].mesh.is_some() && scene.effectively_visible(id) && !not.contains(id)
    });
    let list: Vec<&str> = ids.iter().map(String::as_str).collect();
    if list.is_empty() {
        return Ok(None);
    }
    let pose: &Pose = &poses(scene, cx, Some((from, from)), &list)?.0[0];
    let mut all = Vec::new();
    for id in &ids {
        let node = &scene.nodes[id];
        let Some(mesh) = node.mesh.as_ref().and_then(|m| scene.meshes.get(m)) else {
            continue;
        };
        let points: Vec<DVec3> = if node.skin.is_some() {
            skinned(scene, id, pose)
        } else {
            let now = match (&mesh.moves, pose.ticks) {
                (Some(m), Some(t)) if m.skins.is_empty() => Some(m.at(t)),
                _ => scene.shaped_points(id, pose.ticks),
            };
            let at = &pose.world[id];
            (now.as_ref().unwrap_or(&mesh.mesh.positions).iter())
                .map(|q| at.transform_point3(DVec3::from_array(*q)))
                .collect()
        };
        for t in triangles(&mesh.mesh) {
            let t = t.map(|i| points[i as usize]);
            if t.iter().all(|v| v.is_finite()) {
                all.push(t);
            }
        }
        if all.len() > MOST_SOLID {
            let m = format!("more than {MOST_SOLID} triangles are in the way");
            return Err(invalid(cx, "avoid", &o.id, m).with_hint(
                "Name only what the flock comes near: avoid: [\"tower\"], or [] for nothing.",
            ));
        }
    }
    Ok((!all.is_empty()).then(|| Solid::new(&all)))
}

/// A part's name, its mesh, the part it hangs on and where, and how it swings.
type Piece = (String, String, Option<usize>, DVec3, (DVec3, f64, usize));

/// One of them as it is made.
struct Design {
    parts: Vec<Piece>,
    mat: String,
}

fn designs(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::FlockCreate,
    kind: Form,
    ch: &mut Changes,
) -> Result<Vec<Design>, ErrorInfo> {
    let own = |name: &str| format!("{}_{name}", o.id);
    let colors: Vec<[f64; 3]> = match &o.colors {
        Some(c) if (1..=8).contains(&c.len()) => {
            if c.iter().flatten().any(|v| !(0.0..=1.0).contains(v)) {
                return Err(invalid(cx, "colors", &o.id, "colours are 0 to 1"));
            }
            c.clone()
        }
        Some(c) => {
            let m = format!("give 1 to 8 colours, got {}", c.len());
            return Err(invalid(cx, "colors", &o.id, m));
        }
        None => kind.colors().to_vec(),
    };
    let mat = own("mat");
    new_id_at(scene, cx, "id", &mat)?;
    let made = Material {
        base_color: [1.0; 4],
        roughness: if kind.flies() { 0.7 } else { 0.28 },
        metallic: if kind.flies() { 0.0 } else { 0.35 },
        double_sided: true,
        ..Material::default()
    };
    scene.materials.insert(mat.clone(), Arc::new(made));
    ch.create_quietly(&mat);
    let mut out = Vec::new();
    for (k, c) in colors.iter().enumerate() {
        let mut parts = Vec::new();
        for part in body(kind, *c) {
            let name = if part.name.is_empty() {
                "body"
            } else {
                part.name
            };
            let mesh = own(&format!("mesh{k}_{name}"));
            new_id_at(scene, cx, "id", &mesh)?;
            scene.meshes.insert(mesh.clone(), MeshAsset::new(part.mesh));
            ch.create_quietly(&mesh);
            parts.push((part.name.to_owned(), mesh, part.on, part.at, part.turns));
        }
        out.push(Design {
            parts,
            mat: mat.clone(),
        });
    }
    Ok(out)
}

fn node(
    scene: &mut Scene,
    cx: &Ctx,
    (id, parent): (&str, Option<&str>),
    show: Option<(&str, &str)>,
    (at, scale): (DVec3, f64),
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id_at(scene, cx, "id", id)?;
    let made = Node {
        parent: parent.map(str::to_owned),
        children: Vec::new(),
        mesh: show.map(|s| s.0.to_owned()),
        material: show.map(|s| s.1.to_owned()),
        materials: Default::default(),
        local: Trs {
            translation: at.to_array(),
            rotation: DQuat::IDENTITY.to_array(),
            scale: [scale; 3],
        },
        visible: true,
        skin: None,
        shapes: Default::default(),
        whole: None,
        one: false,
    };
    scene.nodes.insert(id.to_owned(), made.into());
    attach(scene, id, parent);
    ch.create_quietly(id);
    Ok(())
}

pub fn flock_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::FlockCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |f: &str, m: String| invalid(cx, f, &o.id, m);
    let (kind, tree) = match (o.kind, &o.node) {
        (Some(k), None) => (form(k), None),
        (None, Some(n)) => {
            require(scene, cx, "node", n, Kind::Node)?;
            (Form::Crow, Some(Tree::of(scene, cx, n)?))
        }
        _ => {
            let m = "give either `kind` (bird, pigeon, crow, gull, goose, bat, butterfly, fish) or `node`, a thing of your own that faces +Z";
            return Err(bad("kind", m.to_owned()));
        }
    };
    let count = o.count.unwrap_or(40);
    if !(1..=MOST).contains(&count) {
        return Err(bad(
            "count",
            format!("count must be 1 to {MOST}, got {count}"),
        ));
    }
    let count = count as usize;
    if let Some(t) = &tree {
        t.room_for(cx, "count", count)?;
        if o.colors.is_some() {
            return Err(bad("colors", "a node keeps its own colours".into()));
        }
    }
    let mut habit: Habit = kind.habit();
    let usual = habit.size;
    if let Some(t) = &tree {
        let scale = DVec3::from_array(t.root.local.scale);
        let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        for q in t.points(scene) {
            lo = lo.min(q * scale);
            hi = hi.max(q * scale);
        }
        let d = (hi - lo).max_element();
        habit.size = if d.is_finite() && d > 1e-6 { d } else { 1.0 };
    }
    let natural = habit.size;
    if let Some(v) = number(cx, o, "size", o.size, (0.01, 100.0))? {
        habit.size = v;
    }
    // Larger ones are faster, by the root of their size.
    let brisk = habit.size / usual;
    habit = habit.faster(habit.speed * brisk.sqrt());
    if let Some(v) = number(cx, o, "gap", o.gap, (0.5, 50.0))? {
        habit.gap = v;
    }

    let from = o.from.unwrap_or(0);
    if from.abs() > MAX_FRAME {
        return Err(bad("from", "is too far away".into()));
    }
    let fps = frames_per_second(scene);
    let given = number(cx, o, "speed", o.speed, (0.01, 200.0))?;
    let ways = [o.path.is_some(), o.follow.is_some(), o.within.is_some()];
    if ways.iter().filter(|w| **w).count() > 1 {
        let m = "give one of `path` (go along it), `follow` (stay with a node) and `within` (stay in a box about `at`)";
        return Err(bad("path", m.to_owned()));
    }
    let high = if kind.flies() { 8.0 } else { 0.0 };
    let at = finite3(cx, "at", o.at.unwrap_or([0.0, high, 0.0]))?;
    let at = DVec3::from_array(at);
    let mut route = None;
    if let Some(list) = &o.path {
        if !(2..=200).contains(&list.len()) {
            return Err(bad(
                "path",
                format!("needs 2 to 200 places, got {}", list.len()),
            ));
        }
        let mut all = Vec::new();
        for (i, q) in list.iter().enumerate() {
            let q = DVec3::from_array(finite3(cx, &format!("path/{i}"), *q)?);
            if all.last().is_some_and(|l: &DVec3| l.distance(q) < 1e-6) {
                let m = "is the same place as the one before".to_owned();
                return Err(bad(&format!("path/{i}"), m));
            }
            all.push(q);
        }
        let rough: f64 = all.windows(2).map(|w| w[0].distance(w[1])).sum();
        let line = smooth(&all, (habit.size * 0.5).max(rough / 10_000.0));
        let long: f64 = line.windows(2).map(|w| w[0].distance(w[1])).sum();
        route = Some((line, long));
    }
    let to = match (o.to, &route) {
        (Some(t), _) => t,
        (None, Some((_, long))) => {
            let time = long / given.unwrap_or(habit.speed) * fps;
            from + (time.ceil() as i64).clamp(1, 1000)
        }
        _ => from.saturating_add(150),
    };
    let shown = frames(cx, &o.id, from, to, 1)?;
    if (shown + 1) as usize * count > MOST_PLACES {
        let m = format!(
            "{count} of them for {shown} frames is too much: at most {} frames",
            MOST_PLACES / count
        );
        return Err(bad("to", m));
    }
    let speed = match (given, &route, o.to) {
        (Some(v), ..) => v,
        (None, Some((_, long)), Some(_)) => long / (shown as f64 / fps),
        _ => habit.speed,
    };
    if !(0.3..=3.5).contains(&(speed / habit.speed)) {
        ch.warnings.push(format!(
            "flock.create: {speed:.2} m/s is not how fast these go (about {:.1}): change `to`, `speed` or the path",
            habit.speed
        ));
    }
    habit = habit.faster(speed);
    let order = match o.order {
        Some(FlockOrder::Loose) => Order::Loose,
        Some(FlockOrder::V) => Order::V,
        Some(FlockOrder::Line) => Order::Line,
        None if kind == Form::Goose && o.follow.is_none() => Order::V,
        None => Order::Loose,
    };

    let mut own: BTreeSet<String> = BTreeSet::new();
    if let Some(n) = &o.node {
        own.extend(subtree(scene, n));
    }
    let goal = if let Some(n) = &o.follow {
        habit = habit.nimble();
        require(scene, cx, "follow", n, Kind::Node)?;
        if order != Order::Loose {
            let m = "a V or a line needs a path, or a place to go round";
            return Err(bad("order", m.to_owned()));
        }
        let above = o.at.map_or(DVec3::Y * (high * 0.5), DVec3::from_array);
        let all = places(scene, cx, n, (from, to))?;
        Goal::Follow(all.into_iter().map(|q| q + above).collect())
    } else if let Some((points, long)) = route {
        let step = long / (points.len() - 1) as f64;
        Goal::Path { points, step }
    } else {
        let body = habit.size * habit.gap * (count as f64).cbrt();
        let least = (speed * 7.0).max(body * 4.0);
        let room = match o.within {
            Some(w) => {
                let w = DVec3::from_array(finite3(cx, "within", w)?);
                let least = habit.size * 3.0;
                if w.min_element() < least {
                    let m = format!("the box must be at least {least:.2} m each way: three times as large as one of them");
                    return Err(bad("within", m));
                }
                w
            }
            None => DVec3::new(
                least,
                if kind.flies() {
                    high * 1.2
                } else {
                    least * 0.3
                },
                least,
            ),
        };
        Goal::Roam { at, room }
    };
    let mut fear = Vec::new();
    for (i, n) in o.flee.iter().flatten().enumerate() {
        require(scene, cx, &format!("flee/{i}"), n, Kind::Node)?;
        own.extend(subtree(scene, n));
        let far = (habit.size * 14.0).max(speed * 0.9);
        fear.push((places(scene, cx, n, (from, to))?, far));
    }
    if let Some(n) = &o.follow {
        own.extend(subtree(scene, n).into_iter().filter(|_| o.avoid.is_none()));
    }
    let solid = solid(scene, cx, o, from, &own)?;
    let size = habit.size;
    let seed = seed(o.seed, &o.id);
    let flock = Flock {
        habit,
        flies: kind.flies(),
        count,
        order,
        goal,
        solid: solid.as_ref(),
        fear,
        frames: shown as usize + 1,
        fps,
        seed,
    };
    let all = flock.run();

    node(scene, cx, (&o.id, None), None, (DVec3::ZERO, 1.0), ch)?;
    let designs = if tree.is_none() {
        designs(scene, cx, o, kind, ch)?
    } else {
        Vec::new()
    };
    for i in 0..count {
        let id = format!("{}_{}", o.id, i + 1);
        let grown = 0.93 + 0.14 * engine3d_geometry::noise::random([i as i64, 7, 7], seed);
        let scale = size / natural * grown;
        let steps =
            |f: &dyn Fn(usize) -> Vec<f64>| -> Vec<Vec<f64>> { (0..all.len()).map(f).collect() };
        if let Some(tree) = &tree {
            node(
                scene,
                cx,
                (&id, Some(&o.id)),
                None,
                (DVec3::ZERO, scale),
                ch,
            )?;
            let inner = format!("{id}_it");
            let place = Trs {
                translation: [0.0; 3],
                ..tree.root.local
            };
            tree.copy(
                scene,
                cx,
                ("id", &inner),
                &Way::between(&tree.root.local, &place),
                ch,
            )?;
            let old = scene.nodes[&inner].parent.clone();
            detach(scene, &inner, old.as_deref());
            let mut n = Node::clone(&scene.nodes[&inner]);
            n.parent = Some(id.clone());
            scene.nodes.insert(inner.clone(), n.into());
            attach(scene, &inner, Some(&id));
        } else {
            let pick = engine3d_geometry::noise::random([i as i64, 9, 9], seed);
            let d = &designs[((pick * designs.len() as f64) as usize).min(designs.len() - 1)];
            let named = |k: usize| match d.parts[k].0.as_str() {
                "" => id.clone(),
                n => format!("{id}_{n}"),
            };
            for (k, (_, mesh, on, at, (axis, share, which))) in d.parts.iter().enumerate() {
                let up = on.map_or(o.id.clone(), named);
                let place = if k == 0 {
                    (DVec3::ZERO, scale)
                } else {
                    (*at, 1.0)
                };
                node(
                    scene,
                    cx,
                    (&named(k), Some(&up)),
                    Some((mesh, &d.mat)),
                    place,
                    ch,
                )?;
                if k > 0 {
                    let turn = |f: usize| {
                        let a = all[f][i].swing[*which] * share;
                        DQuat::from_axis_angle(*axis, a.to_radians())
                            .to_array()
                            .to_vec()
                    };
                    write_steps(
                        scene,
                        &named(k),
                        TrackPath::Rotation,
                        (from, 1),
                        &steps(&turn),
                        1e-4,
                    );
                }
            }
        }
        let at = steps(&|f| all[f][i].at.to_array().to_vec());
        if at
            .iter()
            .any(|q| !super::super::in_range(&[q[0], q[1], q[2]]))
        {
            return Err(bad("path", super::OUT_OF_RANGE.to_owned()));
        }
        write_steps(
            scene,
            &id,
            TrackPath::Translation,
            (from, 1),
            &at,
            size * 1e-3,
        );
        let turn = steps(&|f| all[f][i].turn.to_array().to_vec());
        write_steps(scene, &id, TrackPath::Rotation, (from, 1), &turn, 1e-4);
    }
    ch.notes.push(format!(
        "flock.create: {count} nodes '{0}_1' to '{0}_{count}' below '{0}', about {size:.2} m each, {speed:.1} m/s, frames {from} to {to}",
        o.id
    ));
    Ok(())
}
