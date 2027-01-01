//! Ground that remembers what went over it.

use super::super::{attach, finite, new_id, require, Changes, Ctx};
use super::physics_ops::{invalid, ranged, strands, subtree, thinned, triangles};
use crate::eval::Pose;
use crate::model::{Kind, Material, MeshAsset, Moves, Node, Scene, TICKS_PER_FRAME};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::tread::{layer, lows, Cell, Ground, Near, Soil};
use engine3d_geometry::{brush, modify, par};
use engine3d_protocol::{self as p, ErrorInfo, TrackKind};
use glam::DVec3;
use std::collections::BTreeSet;
use std::sync::Arc;

const MAX_FRAMES: i64 = 3000;
/// Cells of the rectangle round all tracks.
const MAX_CELLS: usize = 30_000_000;
const MAX_TOUCHED: usize = 400_000;
const MAX_TRIANGLES: usize = 1_500_000;
/// Points over all times kept.
const MAX_KEPT: usize = 12_000_000;
/// Closer than this it leaves a print on a floor.
const TOUCH: f64 = 0.01;
const LIFT: f64 = 0.0015;
const NEVER: u32 = u32::MAX;

struct Walker<'a> {
    id: &'a str,
    faces: Vec<[u32; 3]>,
}

/// Where its points are.
fn points(scene: &Scene, pose: &Pose, id: &str, ticks: f64) -> Vec<DVec3> {
    if let Some(at) = pose.skinned_positions(scene, id) {
        return at;
    }
    let world = pose.world[id];
    let Some(asset) = scene.nodes[id].mesh.as_ref().map(|m| &scene.meshes[m]) else {
        return Vec::new();
    };
    let now = match &asset.moves {
        Some(m) if m.skins.is_empty() => Some(m.at(ticks)),
        _ => scene.shaped_points(id, Some(ticks)),
    };
    let now = now.as_ref().unwrap_or(&asset.mesh.positions);
    let to = |q: &[f64; 3]| world.transform_point3(DVec3::from_array(*q));
    now.iter().map(to).collect()
}

/// The ground as it lies: world positions, and its faces that look up.
struct Lie {
    at: Vec<DVec3>,
    high: f64,
    tree: Bvh,
}

impl Lie {
    fn height(&self, c: Cell, cell: f64) -> f64 {
        let [x, z] = [c.0, c.1].map(|v| (f64::from(v) + 0.5) * cell);
        super::along_ops::ground(&self.tree, x, z, Some(self.high + 1.0)).unwrap_or(f64::NAN)
    }
}

pub fn ground_tracks(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::GroundTracks,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    require(scene, cx, "on", &o.on, Kind::Node)?;
    let ground = scene.nodes[&o.on].clone();
    let Some(mesh_id) = ground.mesh.clone() else {
        let below = subtree(scene, &o.on).into_iter();
        let with: Vec<String> = below.filter(|n| scene.nodes[n].mesh.is_some()).collect();
        let e = bad("on", format!("'{}' has no mesh of its own", o.on));
        return Err(match with.first() {
            Some(n) => e
                .with_hint(format!("Below it these have one: {}", with.join(", ")))
                .with_id(n),
            None => e,
        });
    };
    if ground.skin.is_some() || scene.meshes[&mesh_id].moves.is_some() {
        let m = format!(
            "'{}' changes its shape itself; the ground has to lie still",
            o.on
        );
        return Err(bad("on", m).with_hint("All who leave tracks go into one command: by [..]."));
    }
    let prints = matches!(o.kind, TrackKind::Wet | TrackKind::Paint);
    let (depth, rim, slope) = match o.kind {
        TrackKind::Snow => (0.07, 0.3, 2.4),
        TrackKind::Sand => (0.035, 0.7, 0.7),
        TrackKind::Mud => (0.05, 0.6, 1.8),
        TrackKind::Wet | TrackKind::Paint => (0.0, 0.0, 1.0),
    };
    if prints {
        for (field, given) in [("depth", o.depth), ("rim", o.rim)] {
            if given.is_some() {
                let m = format!("{field} is for snow, sand and mud");
                return Err(bad(field, m));
            }
        }
    }
    let depth = match o.depth {
        Some(d) if !(0.002..=2.0).contains(&finite(cx, "depth", d)?) => {
            return Err(bad("depth", format!("must be 0.002 to 2 m, got {d}")));
        }
        d => d.unwrap_or(depth),
    };
    let rim = ranged(cx, "rim", o.rim.unwrap_or(rim), 1.0, &o.id)?;
    if let Some(f) = o.fine {
        if !(0.002..=1.0).contains(&finite(cx, "fine", f)?) {
            return Err(bad("fine", format!("must be 0.002 to 1 m, got {f}")));
        }
    }
    for c in o.color.iter().flatten() {
        ranged(cx, "color", *c, 1.0, &o.id)?;
    }
    if let Some(m) = &o.material {
        require(scene, cx, "material", m, Kind::Material)?;
        if o.color.is_some() {
            return Err(bad(
                "color",
                "either `color` or `material`, not both".into(),
            ));
        }
    }

    let mut by: BTreeSet<String> = BTreeSet::new();
    for (i, id) in o.by.list().iter().enumerate() {
        let field = o.by.field(i);
        require(scene, cx, &field, id, Kind::Node)?;
        let below = subtree(scene, id);
        if below.contains(&o.on) {
            let m = format!("'{}' is the ground itself, or holds it", id);
            return Err(bad(&field, m));
        }
        by.extend(below);
    }
    let on_scene = &*scene;
    let walkers: Vec<Walker> = (by.iter())
        .filter(|id| on_scene.effectively_visible(id) && !strands(on_scene, id))
        .filter_map(|id| {
            let mesh = on_scene.nodes[id].mesh.as_ref()?;
            Some(Walker {
                id,
                faces: triangles(&on_scene.meshes[mesh].mesh),
            })
        })
        .collect();
    if walkers.is_empty() {
        return Err(bad("by", "none of these has a mesh that is seen".into()));
    }
    // Their joints too, and all that these hang on.
    let mut ids: BTreeSet<&str> = walkers.iter().map(|w| w.id).collect();
    for w in &walkers {
        if let Some(s) = &scene.nodes[w.id].skin {
            ids.extend(scene.skins[s].joints.iter().map(String::as_str));
        }
    }
    let ids: Vec<&str> = ids.into_iter().collect();
    let pose = |f: f64| {
        Pose::try_evaluate_nodes(scene, Some(f), &ids).map_err(|mut e| {
            e.path = Some(format!("/ops/{}", cx.index));
            e.op_index = Some(cx.index);
            e
        })
    };
    let from = o.from.unwrap_or(0);
    let last = || {
        let keys = scene.tracks.iter().filter(|(k, _)| {
            let mut at = Some(k.0.as_str());
            while let Some(n) = at {
                if by.contains(n) || ids.binary_search(&n).is_ok() {
                    return true;
                }
                at = scene.nodes.get(n).and_then(|n| n.parent.as_deref());
            }
            false
        });
        let keys = keys.filter_map(|(_, t)| t.keys.last().map(|k| k.0));
        let moves = walkers.iter().filter_map(|w| {
            let m = scene.meshes[scene.nodes[w.id].mesh.as_ref()?]
                .moves
                .as_ref()?;
            m.keys.last().map(|k| k.0)
        });
        let end = keys.chain(moves).max().unwrap_or(0);
        ((end + TICKS_PER_FRAME - 1) / TICKS_PER_FRAME).clamp(from, from + MAX_FRAMES)
    };
    let to = o.to.unwrap_or_else(last);
    if from.unsigned_abs() > 1_000_000 || !(0..=MAX_FRAMES).contains(&to.saturating_sub(from)) {
        let m = format!("must be 0 to {MAX_FRAMES} frames after from ({from}), got {to}");
        return Err(bad("to", m));
    }

    // The ground as it lies.
    let world = Pose::try_evaluate_nodes(scene, Some(from as f64), &[o.on.as_str()])?.world[&o.on];
    let source = scene.meshes[&mesh_id].mesh.clone();
    let at: Vec<DVec3> = (source.positions.iter())
        .map(|q| world.transform_point3(DVec3::from_array(*q)))
        .collect();
    let small = |t: [DVec3; 3]| {
        let [a, b, c] = t.map(|v| v.as_vec3());
        Tri {
            v0: a,
            e1: b - a,
            e2: c - a,
        }
    };
    let up: Vec<Tri> = (triangles(&source).iter())
        .map(|t| t.map(|i| at[i as usize]))
        .filter(|[a, b, c]| (*b - *a).cross(*c - *a).normalize_or_zero().y > 0.2)
        .map(small)
        .collect();
    let high = at.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    let low = at.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let (lo, hi) = (at.iter()).fold((DVec3::MAX, DVec3::MIN), |(a, b), q| (a.min(*q), b.max(*q)));
    if up.is_empty() || !(low.is_finite() && high.is_finite()) {
        let m = format!("no side of '{}' looks up", o.on);
        return Err(bad("on", m));
    }
    let lie = Lie {
        tree: Bvh::new(&up),
        at,
        high,
    };

    // Between two frames a foot or a wheel goes on: look as often as it moves a few centimetres.
    let mut fast: f64 = 0.0;
    let mut before: Option<Pose> = None;
    for f in from..=to {
        let now = pose(f as f64)?;
        if let Some(b) = &before {
            for id in &ids {
                let d = now.world[*id].w_axis.distance(b.world[*id].w_axis);
                fast = fast.max(d);
            }
        }
        before = Some(now);
    }
    let step = if prints { 0.03 } else { 0.08 };
    let parts = ((fast / step).ceil() as i64).clamp(1, 8);
    // Down to this height it only brushes the top: a foot that swings leaves no furrow.
    let shell = (0.4 * depth).max(0.01);
    let steps = ((to - from) * parts + 1) as usize;
    let reach = if prints { TOUCH } else { depth };
    let look = |cell: f64| -> Vec<Vec<(Cell, f32)>> {
        par::map(steps, |s| {
            let f = from as f64 + s as f64 / parts as f64;
            let Ok(pose) = pose(f) else {
                return Vec::new();
            };
            let tris = walkers.iter().flat_map(|w| {
                let at = points(scene, &pose, w.id, f * TICKS_PER_FRAME as f64);
                let near = |t: &[[f64; 3]; 3]| {
                    let all = |k: usize, lo: f64, hi: f64| {
                        t.iter().any(|p| p[k] >= lo) && t.iter().any(|p| p[k] <= hi)
                    };
                    t.iter().all(|p| p.iter().all(|v| v.is_finite()))
                        && t.iter().any(|p| p[1] < high + reach)
                        && all(0, lo.x, hi.x)
                        && all(2, lo.z, hi.z)
                };
                let tri = |t: &[u32; 3]| t.map(|i| at[i as usize].to_array());
                w.faces.iter().map(tri).filter(near).collect::<Vec<_>>()
            });
            lows(tris, cell)
        })
    };
    let soil = |cell: f64| Soil {
        depth,
        rim,
        reach: if prints {
            cell
        } else {
            (0.03 + 0.5 * depth).max(1.5 * cell)
        },
        slope,
    };
    let mut cell = o.fine.unwrap_or(if prints { 0.01 } else { 0.015 });
    // What touches the ground: step by step, the cells and how high above the ground as it lies.
    let (mut field, seen) = loop {
        let seen = look(cell);
        let mut cells: Vec<Cell> = seen.iter().flatten().map(|c| c.0).collect();
        cells.sort_unstable();
        cells.dedup();
        let base = par::map(cells.len(), |i| lie.height(cells[i], cell));
        let over = |c: &(Cell, f32)| {
            let i = cells.binary_search(&c.0).ok()?;
            let high = f64::from(c.1) - base[i];
            // What is far under the floor is in another room.
            if prints {
                return (high > -0.05 && high < TOUCH.min(0.7 * cell)).then_some((c.0, 0.0));
            }
            let off = high * depth / shell - depth;
            (off < 0.0 && high > -0.5).then_some((c.0, off as f32))
        };
        let seen: Vec<Vec<(Cell, f32)>> = (seen.iter())
            .map(|s| s.iter().filter_map(over).collect())
            .collect();
        let mut touched: Vec<Cell> = seen.iter().flatten().map(|c| c.0).collect();
        touched.sort_unstable();
        touched.dedup();
        if touched.is_empty() {
            let m = format!(
                "nothing of {} touches '{}' from frame {from} to {to}",
                o.by.list().join(", "),
                o.on
            );
            return Err(bad("by", m).with_hint(
                "Let them walk or roll on it first (`on` of character.move and node.move), then make the tracks.",
            ));
        }
        let made = (touched.len() <= MAX_TOUCHED)
            .then(|| Ground::new(&touched, cell, soil(cell), MAX_CELLS))
            .flatten();
        match made {
            Some(g) => break (g, seen),
            None if o.fine.is_some() => {
                let m = format!("{cell} m is too fine for tracks this long");
                return Err(bad("fine", m).with_hint("Leave it out to have it fit by itself."));
            }
            None if cell > 2.0 => {
                let m = "the tracks go too far".to_owned();
                return Err(bad("to", m));
            }
            None => cell *= 1.5,
        }
    };
    let steps_of = |seen: &[(Cell, f32)], g: &Ground| -> Vec<(usize, f32)> {
        let at = seen.iter().filter_map(|(c, y)| Some((g.slot(*c)?, *y)));
        at.collect()
    };
    let frame_of = |step: usize| from + (step as i64 + parts - 1) / parts;

    if prints {
        let mut when = vec![NEVER; field.cells.len()];
        for (s, seen) in seen.iter().enumerate() {
            for (i, _) in steps_of(seen, &field) {
                when[i] = when[i].min(s as u32);
            }
        }
        let (mut mesh, shown) = layer(&field, &when);
        if mesh.faces.is_empty() {
            return Err(bad("by", "the prints are smaller than `fine`".into()));
        }
        let heights = par::map(mesh.positions.len(), |i| {
            let [x, _, z] = mesh.positions[i];
            super::along_ops::ground(&lie.tree, x, z, Some(high + 1.0)).unwrap_or(f64::NAN)
        });
        for (q, y) in mesh.positions.iter_mut().zip(&heights) {
            q[1] = if y.is_finite() { *y + LIFT } else { low - 1.0 };
        }
        let shown: Vec<i64> = shown.iter().map(|s| frame_of(*s as usize)).collect();
        let mut times: Vec<i64> = shown.clone();
        times.push(from);
        times.sort_unstable();
        times.dedup();
        // One moment it is not there yet, the next it is.
        let mut ticks: Vec<i64> = times
            .iter()
            .flat_map(|f| [f * TICKS_PER_FRAME - 1, f * TICKS_PER_FRAME])
            .skip(1)
            .collect();
        ticks.dedup();
        room(cx, o, ticks.len(), mesh.positions.len())?;
        let keys = (ticks.iter())
            .map(|t| {
                let at = mesh.positions.iter().zip(&shown);
                let at = at.map(|(q, f)| {
                    let hidden = if f * TICKS_PER_FRAME > *t { 0.03 } else { 0.0 };
                    [q[0] as f32, (q[1] - hidden) as f32, q[2] as f32]
                });
                (*t, at.collect())
            })
            .collect();
        let count = mesh.faces.len();
        let node_mesh = format!("{}_mesh", o.id);
        new_id(scene, cx, &node_mesh)?;
        let material = material(scene, cx, o, ch)?;
        store(scene, &node_mesh, mesh, keys);
        ch.create_quietly(&node_mesh);
        let node = Node {
            parent: None,
            children: Vec::new(),
            mesh: Some(node_mesh),
            material: Some(material),
            local: Default::default(),
            visible: true,
            skin: None,
            shapes: Default::default(),
            materials: Default::default(),
            whole: None,
            one: false,
        };
        scene.nodes.insert(o.id.clone(), Arc::new(node));
        attach(scene, &o.id, None);
        ch.create(&o.id);
        ch.notes.push(format!(
            "{}: prints from frame {} to {}, {count} faces of {cell} m",
            o.id,
            times.iter().find(|t| shown.contains(t)).unwrap_or(&from),
            times.last().unwrap_or(&to),
        ));
        return Ok(());
    }

    // How it lies after every frame.
    let mut offs: Vec<Vec<f32>> = Vec::new();
    let mut deep = Vec::new();
    for (s, seen) in seen.iter().enumerate() {
        let lows = steps_of(seen, &field);
        field.press(&lows);
        if s % parts as usize == 0 {
            deep.push(!lows.is_empty());
            offs.push(field.soft());
        }
    }
    let near = Near::new(&field);
    let mut mesh = modify::triangulated(&source);
    for (q, w) in mesh.positions.iter_mut().zip(&lie.at) {
        *q = w.to_array();
    }
    let open: Vec<bool> = (0..mesh.faces.len())
        .map(|i| mesh.face_normal(i).normalize_or_zero().y > 0.2)
        .collect();
    let touches = |t: [DVec3; 3]| near.touches(t.map(|v| [v.x, v.z]));
    if brush::finer(&mut mesh, open, &touches, cell, MAX_TRIANGLES).is_err() {
        let m = format!("over {MAX_TRIANGLES} triangles at {cell} m");
        return Err(bad("fine", m).with_hint("A larger `fine`, or fewer frames."));
    }
    let mut lifted = vec![false; mesh.positions.len()];
    for i in 0..mesh.faces.len() {
        if mesh.face_normal(i).normalize_or_zero().y > 0.2 {
            for k in &mesh.faces[i].indices {
                lifted[*k as usize] = true;
            }
        }
    }
    // Ground without a material gets the grain of its kind, over 10 m like a landscape.
    let own = ground.material.is_none() && o.material.is_none();
    if own {
        for f in &mut mesh.faces {
            let at = f.indices.iter().map(|i| mesh.positions[*i as usize]);
            f.uvs = at
                .map(|q| [q[0], q[2]].map(|v| (v / 10.0) as f32))
                .collect();
        }
        let color = o.color.unwrap_or(usual(o.kind).0).map(|v| v as f32);
        mesh.colors = vec![color; mesh.positions.len()];
    }
    let back = world.inverse();
    let round: Vec<[(usize, f32); 4]> = par::map(mesh.positions.len(), |i| {
        let q = mesh.positions[i];
        let round = field.round(q[0], q[2]);
        let most = (round.iter()).max_by(|a, b| a.1.total_cmp(&b.1));
        let most = most.and_then(|m| field.cells.get(m.0));
        // Another floor below the one that is walked on stays as it is.
        let top = most.is_some_and(|c| {
            let y = lie.height(*c, cell);
            (y - q[1]).abs() < 0.1 + 2.0 * cell
        });
        if lifted[i] && top {
            round
        } else {
            [(usize::MAX, 0.0); 4]
        }
    });
    let frames = offs.len();
    let stride = (frames * mesh.positions.len()).div_ceil(MAX_KEPT).max(1);
    if stride > 3 {
        room(cx, o, frames, mesh.positions.len())?;
    }
    let kept: Vec<usize> = (0..frames)
        .filter(|k| k % stride == 0 || *k + 1 == frames)
        .collect();
    let keys: Vec<(i64, Vec<[f32; 3]>)> = par::map(kept.len(), |k| {
        let f = kept[k];
        let off = &offs[f];
        let at = mesh.positions.iter().enumerate().map(|(i, q)| {
            let by: f32 = (round[i].iter())
                .map(|(s, w)| off.get(*s).map_or(0.0, |o| o * w))
                .sum();
            let by = if lifted[i] {
                depth + f64::from(by)
            } else {
                0.0
            };
            let q = back.transform_point3(DVec3::new(q[0], q[1] + by, q[2]));
            q.as_vec3().to_array()
        });
        ((from + f as i64) * TICKS_PER_FRAME, at.collect())
    });
    let scale = world.to_scale_rotation_translation().0.abs().max_element();
    let keys = thinned(keys, (0.0004 / scale.max(1e-9)) as f32);
    let count = mesh.faces.len();
    let times = keys.len();
    store(scene, &o.id, mesh, keys);
    ch.create(&o.id);
    let mut node = (*ground).clone();
    node.mesh = Some(o.id.clone());
    if own {
        let id = format!("{}_mat", o.id);
        new_id(scene, cx, &id)?;
        let kind = match o.kind {
            TrackKind::Snow => "snow",
            TrackKind::Sand => "sand",
            _ => "mud",
        };
        super::land_ops::ground_look(scene, cx, &id, kind, ch)?;
        node.material = Some(id);
    } else if o.material.is_some() {
        node.material = Some(material(scene, cx, o, ch)?);
    } else if o.color.is_some() {
        let m = format!("'{}' has a material already", o.on);
        return Err(bad("color", m).with_hint("Change that one's colour, or give `material`."));
    }
    scene.nodes.insert(o.on.clone(), Arc::new(node));
    ch.update(&o.on);
    let first = deep.iter().position(|d| *d).unwrap_or(0) as i64 + from;
    ch.notes.push(format!(
        "{}: {depth} m deep on '{}', tracks from frame {first} to {to}; {count} triangles, {cell} m where something goes, {times} shapes over time",
        o.id, o.on
    ));
    Ok(())
}

/// Too much to keep?
fn room(cx: &Ctx, o: &p::GroundTracks, times: usize, points: usize) -> Result<(), ErrorInfo> {
    if times * points <= MAX_KEPT {
        return Ok(());
    }
    let m = format!("{points} points at {times} times are more than {MAX_KEPT} together");
    let hint = "A larger `fine`, fewer frames, or a smaller ground.";
    Err(invalid(cx, "fine", &o.id, m).with_hint(hint))
}

fn store(
    scene: &mut Scene,
    id: &str,
    mut mesh: engine3d_geometry::Mesh,
    keys: Vec<(i64, Vec<[f32; 3]>)>,
) {
    mesh.positions = keys[0].1.iter().map(|q| q.map(f64::from)).collect();
    let moves = Moves {
        keys,
        skins: Vec::new(),
    };
    scene
        .meshes
        .insert(id.to_owned(), MeshAsset::moving(mesh, moves));
}

/// Colour and roughness.
fn usual(kind: TrackKind) -> ([f64; 3], f64) {
    match kind {
        TrackKind::Snow => ([0.93, 0.95, 0.98], 0.85),
        TrackKind::Sand => ([0.72, 0.56, 0.36], 0.95),
        TrackKind::Mud => ([0.12, 0.078, 0.048], 0.5),
        TrackKind::Wet => ([0.02, 0.02, 0.02], 0.08),
        TrackKind::Paint => ([0.55, 0.03, 0.02], 0.35),
    }
}

/// The one named, or its own.
fn material(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::GroundTracks,
    ch: &mut Changes,
) -> Result<String, ErrorInfo> {
    if let Some(m) = &o.material {
        return Ok(m.clone());
    }
    let id = format!("{}_mat", o.id);
    new_id(scene, cx, &id)?;
    let (color, roughness) = usual(o.kind);
    let [r, g, b] = o.color.unwrap_or(color);
    let wet = o.kind == TrackKind::Wet;
    let made = Material {
        base_color: [r, g, b, if wet { 0.5 } else { 1.0 }],
        roughness,
        metallic: 0.0,
        alpha_blend: wet,
        double_sided: true,
        ..Material::default()
    };
    scene.materials.insert(id.clone(), Arc::new(made));
    ch.create_quietly(&id);
    Ok(id)
}
