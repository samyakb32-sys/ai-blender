//! Water and other liquids, on `engine3d-physics`.

use super::super::{finite3, new_id, require, Changes, Ctx};
use super::particle_ops::film;
use super::physics_ops::{
    can_fall, count, falling, floor, frames_per_second, gravity, in_the_way, invalid, obstacles,
    poses, ranged, rigid_bodies, skinned, soft_free, store_bodies, strands, subtree, triangles,
    vector, Around, Named, Parts as Shapes, Poses,
};
use super::positive;
use crate::model::{liquid_mesh, Kind, MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::noise::random;
use engine3d_geometry::particles::{Look, Particle};
use engine3d_geometry::{sculpt, Aabb};
use engine3d_physics::liquid::foam::{Fleck, Foam};
use engine3d_physics::liquid::{Fill, Liquid, Pour, Simulation, Solid};
use engine3d_physics::{Place, World};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DMat4, DVec3};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const MAX_FRAMES: i64 = 1000;
const MAX_CELLS: usize = 6_000_000;
const MAX_PARTICLES: f64 = 2_000_000.0;
/// Cells or particles times frames.
const MAX_WORK: f64 = 6e8;
/// Flecks of foam at once.
const MAX_FLECKS: usize = 80_000;
/// Points kept over all frames.
const MAX_KEPT: usize = 30_000_000;
/// Points of moving solids over all frames.
const MAX_LED: usize = 20_000_000;
/// Water weighs a tonne per cubic metre, and other liquids about the same.
const DENSITY: f64 = 1000.0;

/// A node in the way.
pub(super) struct Block {
    pub id: String,
    /// Over all frames.
    pub bounds: Aabb,
    pub moves: bool,
    pub solid: Solid,
}

/// Things as solids, where they are at every frame.
pub(super) fn blocks(
    scene: &Scene,
    cx: &Ctx,
    of: &str,
    ids: &[String],
    poses: &Poses,
) -> Result<Vec<Block>, ErrorInfo> {
    let mut solids: Vec<Block> = Vec::new();
    let mut led = 0;
    for id in ids.iter().filter(|id| !strands(scene, id)) {
        let asset = &scene.meshes[scene.nodes[id].mesh.as_deref().unwrap_or_default()];
        let skin = scene.nodes[id].skin.as_ref().map(|s| &scene.skins[s]);
        let ways: Vec<_> = poses.0.iter().map(|p| p.world[id]).collect();
        let moves = match skin {
            Some(s) => {
                let mut pairs = poses.0.windows(2);
                pairs.any(|w| s.joints.iter().any(|j| w[0].world[j] != w[1].world[j]))
            }
            None => ways.windows(2).any(|w| w[0] != w[1]),
        };
        let ways = if moves { &ways[..] } else { &ways[..1] };
        led += if moves {
            ways.len() * asset.mesh.positions.len()
        } else {
            0
        };
        if led > MAX_LED {
            let m = "the moving things in the way have too many points".to_owned();
            return Err(invalid(cx, "solids", of, m)
                .with_hint("Name only the nodes that matter in solids."));
        }
        let points: Vec<Vec<DVec3>> = ways
            .iter()
            .zip(&poses.0)
            .map(|(w, pose)| {
                if skin.is_some() {
                    return skinned(scene, id, pose);
                }
                let at = |p: &[f64; 3]| w.transform_point3(DVec3::from_array(*p));
                asset.mesh.positions.iter().map(at).collect()
            })
            .collect();
        let mut b = Aabb::EMPTY;
        points.iter().flatten().for_each(|p| b.include(*p));
        if b.is_empty() || !(b.min.is_finite() && b.max.is_finite()) {
            continue;
        }
        let solid = Solid {
            triangles: Arc::new(triangles(&asset.mesh)),
            points,
            closed: asset.topology.closed_manifold,
        };
        solids.push(Block {
            id: id.clone(),
            bounds: b,
            moves,
            solid,
        });
    }
    Ok(solids)
}

/// Number of frames from `from` to `to`.
/// Where there is none (yet), a drop too small to see keeps the mesh a mesh.
pub(super) fn specks(
    keys: &mut [(i64, Vec<[f32; 3]>)],
    skins: &mut [Vec<[u32; 4]>],
    at: [f32; 3],
    size: f32,
) {
    for (key, skin) in keys.iter_mut().zip(skins).filter(|k| k.1.is_empty()) {
        let corner = |i: usize| {
            let on = |k: usize| if i >> k & 1 == 1 { size } else { 0.0 };
            [at[0] + on(0), at[1] + on(1), at[2] + on(2)]
        };
        key.1 = (0..8).map(corner).collect();
        *skin = vec![
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
    }
}

pub(super) fn frames(cx: &Ctx, id: &str, from: i64, to: i64, least: i64) -> Result<i64, ErrorInfo> {
    to.checked_sub(from)
        .filter(|f| (least..=MAX_FRAMES).contains(f) && from.unsigned_abs() <= 1_000_000)
        .ok_or_else(|| {
            let m =
                format!("to must be {least} to {MAX_FRAMES} frames after from ({from}), got {to}");
            invalid(cx, "to", id, m)
        })
}

pub(super) fn detail(cx: &Ctx, id: &str, asked: Option<u32>, least: u32) -> Result<u32, ErrorInfo> {
    let d = asked.unwrap_or(64);
    if (least..=200).contains(&d) {
        return Ok(d);
    }
    let m = format!("must be {least} to 200, got {d}");
    Err(invalid(cx, "detail", id, m))
}

struct Parts {
    fills: Vec<(Fill, DVec3)>,
    pours: Vec<Pour>,
    /// Box around all of it.
    bounds: Aabb,
    /// Nodes that hold it.
    vessels: Vec<String>,
    /// About how much there is, in cubic metres.
    amount: f64,
}

pub fn liquid(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshLiquid,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let foam_id = format!("{}_foam", o.id);
    let foam = ranged(cx, "foam", o.foam.unwrap_or(0.0), 4.0, &o.id)?;
    if foam > 0.0 {
        new_id(scene, cx, &foam_id)?;
    }
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    if o.fill.is_empty() && o.pour.is_empty() {
        let m = "there is no liquid: name fill or pour".to_owned();
        return Err(bad("fill", m).with_hint(
            "fill:[{\"in\":\"glass\",\"level\":0.5}] or pour:[{\"at\":[0,1,0],\"radius\":0.01}].",
        ));
    }
    let settle = o.result == Some(p::PhysicsResult::Settle);
    if o.seconds.is_some() && !settle {
        let m = "seconds is for result \"settle\"; give to for a motion".to_owned();
        return Err(bad("seconds", m));
    }
    if o.to.is_some() && settle {
        let m = "to is for a motion, but result is \"settle\"; give seconds".to_owned();
        return Err(bad("to", m));
    }
    if foam > 0.0 && settle {
        let m = "foam comes from motion, but result is \"settle\"".to_owned();
        return Err(bad("foam", m));
    }
    let fps = frames_per_second(scene);
    let from = o.from.unwrap_or(0);
    let seconds = ranged(cx, "seconds", o.seconds.unwrap_or(5.0), 20.0, &o.id)?;
    let to = if settle {
        from.saturating_add((seconds * fps).ceil() as i64)
    } else {
        o.to.unwrap_or(from.saturating_add(90))
    };
    let frames = self::frames(cx, &o.id, from, to, i64::from(!settle))?;
    let detail = self::detail(cx, &o.id, o.detail, 16)?;
    let viscosity = ranged(cx, "viscosity", o.viscosity.unwrap_or(0.001), 1e5, &o.id)?;
    let pull = gravity(cx, o.gravity)?;
    if o.walls == Some(true) && o.within.is_none() {
        let m = "walls stand at the sides of within: name it too".to_owned();
        return Err(bad("walls", m));
    }

    // What is in the way, and where it is at every frame.
    let floats = falling(scene, cx, &o.floats, "floats")?;
    count(cx, "floats", floats.len(), 0)?;
    soft_free(scene, cx, &floats)?;
    let moved: BTreeSet<String> = can_fall(scene, cx, &floats, settle)?.into_keys().collect();
    let around = Around {
        field: "solids",
        only: o.solids.as_deref(),
        moved: &moved,
        friction: 0.5,
        bounce: 0.2,
    };
    for (i, f) in o.fill.iter().enumerate() {
        if let Some(v) = &f.vessel {
            require(scene, cx, &format!("fill/{i}/in"), v, Kind::Node)?;
        }
    }
    let mut blocks = in_the_way(scene, cx, &around, ch)?;
    // A vessel holds its liquid even if `solids` leaves it out.
    for v in o.fill.iter().filter_map(|f| f.vessel.as_ref()) {
        for n in subtree(scene, v) {
            let node = &scene.nodes[&n];
            let solid = node
                .mesh
                .as_ref()
                .is_some_and(|m| scene.meshes[m].moves.is_none());
            if solid && !blocks.contains(&n) && !moved.contains(&n) {
                blocks.push(n);
            }
        }
    }
    let ids: Vec<&str> = blocks.iter().chain(&moved).map(String::as_str).collect();
    let poses = poses(scene, cx, (!settle).then_some((from, to)), &ids)?;
    let mut shapes = Shapes::default();
    let hard = if floats.is_empty() {
        Vec::new()
    } else {
        obstacles(scene, &around, &blocks, &poses, &mut shapes).bodies
    };
    let solids = self::blocks(scene, cx, &o.id, &blocks, &poses)?;
    let parts = parts(scene, cx, o, (from, fps), &poses.at(0).world)?;
    let lowest = solids
        .iter()
        .map(|s| s.bounds.min.y)
        .fold(parts.bounds.min.y, f64::min);
    let floor = floor(cx, o.floor, lowest)?;
    let (min, max) = match o.within {
        Some(r) => {
            let min = DVec3::from_array(finite3(cx, "within/min", r.min)?);
            let max = DVec3::from_array(finite3(cx, "within/max", r.max)?);
            if !(max - min).cmpgt(DVec3::splat(1e-6)).all() {
                return Err(bad(
                    "within",
                    "max must be above min on every axis".to_owned(),
                ));
            }
            (min, max)
        }
        None => space(&solids, &parts, floor),
    };
    let mut cell = (max - min).max_element() / f64::from(detail);
    // The walls and the floor need a cell of their own.
    let (mut min, mut max) = (min, max);
    if o.walls == Some(true) {
        (min, max) = (min - cell, max + DVec3::new(cell, 0.0, cell));
    }
    if let Some(y) = floor.filter(|y| *y > min.y - cell && *y < max.y) {
        min.y = min.y.max(y) - cell;
    }
    if (max - min).max_element() > 1e6 || (max - min).max_element() < 1e-4 {
        return Err(bad(
            "within",
            "the space must measure 0.1 mm to 1000 km".to_owned(),
        ));
    }
    // Thin space keeps a few cells.
    cell = cell.min((max - min).min_element() / 4.0);
    let (rafts, scales) = rafts(
        scene,
        cx,
        &floats,
        &poses,
        &mut shapes,
        (from, to),
        cell,
        ch,
    )?;
    let raft = (!floats.is_empty()).then(|| World {
        bodies: rafts.into_iter().chain(hard).collect(),
        joints: Vec::new(),
        glued: Vec::new(),
        bursts: Vec::new(),
        cloths: Vec::new(),
        softs: Vec::new(),
        gravity: pull,
        floor,
        frames_per_second: fps,
        frames: frames as usize,
        turn_drag: 0.1,
        until_rest: false,
    });
    let world = Liquid {
        min,
        max,
        cell,
        fills: parts.fills,
        pours: parts.pours,
        solids: solids.into_iter().map(|s| s.solid).collect(),
        floor,
        walls: o.walls == Some(true),
        gravity: pull,
        viscosity: viscosity / DENSITY,
        density: DENSITY,
        floats: raft,
        frames_per_second: fps,
    };
    let size = |v: DVec3| format!("[{:.3}, {:.3}, {:.3}]", v.x, v.y, v.z);
    let space = format!("{} to {}", size(min), size(max));
    let cells: usize = Simulation::cells(&world).iter().product();
    if cells > MAX_CELLS || parts.amount / cell.powi(3) * 8.0 > MAX_PARTICLES {
        let m = format!("too much for one simulation: {cells} cells over {space}");
        return Err(bad("detail", m).with_hint("Lower detail, or name a smaller within."));
    }
    let (work, wet) = (
        cells as f64 * frames as f64,
        parts.amount / cell.powi(3) * 8.0 * frames as f64,
    );
    if work > MAX_WORK || wet > MAX_WORK {
        let m = format!("{frames} frames of {cells} cells are too much for one simulation");
        return Err(bad(if settle { "seconds" } else { "to" }, m)
            .with_hint("Lower detail or use fewer frames."));
    }

    let mut sim = Simulation::new(&world);
    let mut ways: Vec<Vec<Place>> = vec![Vec::new(); floats.len()];
    let note = |sim: &Simulation, ways: &mut [Vec<Place>]| {
        for (w, p) in ways.iter_mut().zip(sim.places()) {
            w.push(p);
        }
    };
    note(&sim, &mut ways);
    let small = |v: DVec3| v.as_vec3().to_array();
    let skin = |sim: &mut Simulation| -> (Vec<[f32; 3]>, Vec<[u32; 4]>) {
        let (lo, cell, n, values) = sim.field(1.5);
        let (mut points, quads) = sculpt::surface(lo, cell, n, values);
        sim.touch(&mut points);
        (points.into_iter().map(small).collect(), quads)
    };
    if o.pour.is_empty() && sim.count().0 == 0 {
        let m = format!("there is no room for the liquid in the space worked out, {space}");
        return Err(bad("fill", m).with_hint(
            "A vessel needs an opening at the top and walls without gaps; raise level or detail.",
        ));
    }
    let mut keys = Vec::new();
    let mut skins = Vec::new();
    let mut kept = 0;
    let most = MAX_FLECKS.min(MAX_KEPT / (Look::Speck.points().len() * (frames as usize + 1)));
    let mut white = Foam::new(foam, most);
    let mut flecks: Vec<Vec<Option<Particle>>> = Vec::new();
    let (mut rest, mut still) = (false, 0);
    if settle {
        // What still moves then is too slow to see.
        let calm = 0.15 * (pull.length() * cell).sqrt();
        let wait = if floats.is_empty() { 1 } else { 10 };
        let poured = world
            .pours
            .iter()
            .map(|p| p.frames[1].min(1e9))
            .fold(0.0, f64::max);
        for f in 0..frames {
            sim.frame();
            note(&sim, &mut ways);
            // What bobs stands still for a moment at every turn.
            let quiet = sim.liveliness() < calm && sim.drifting() < 2.0 * calm;
            still = if quiet { still + 1 } else { 0 };
            rest = f as f64 > poured && f > 5 && still >= wait;
            if rest {
                break;
            }
        }
        let (points, skin) = skin(&mut sim);
        keys.push((0, points));
        skins.push(skin);
    } else {
        for f in 0..=frames {
            if f > 0 {
                sim.frame();
                note(&sim, &mut ways);
                if foam > 0.0 {
                    white.frame(&sim);
                }
            }
            if foam > 0.0 {
                flecks.push(white.slots.iter().map(|f| f.map(flying)).collect());
            }
            let (points, skin) = skin(&mut sim);
            kept += points.len();
            if kept > MAX_KEPT {
                let m = format!("over {MAX_KEPT} points by frame {}", from + f);
                return Err(bad("to", m).with_hint("Lower detail, or use fewer frames."));
            }
            keys.push(((from + f) * TICKS_PER_FRAME, points));
            skins.push(skin);
        }
    }
    let Some(first) = skins.iter().position(|s| !s.is_empty()) else {
        let m = format!("the liquid never shows in the space worked out, {space}");
        return Err(bad("pour", m)
            .with_hint("Check that at is clear of other things and the frames of the pour."));
    };
    let at = keys[first].1[0];
    specks(&mut keys, &mut skins, at, (cell * 1e-3) as f32);
    let (all, lost) = sim.count();
    if lost * 50 > all {
        ch.warnings.push(format!(
            "mesh.liquid '{}': {}% of it left the space it is worked out in ({space}) and is gone; name a larger within if it should be seen",
            o.id,
            lost * 100 / all.max(1)
        ));
    }
    if settle && !rest && frames > 0 {
        ch.warnings.push(format!(
            "mesh.liquid '{}': it still moved after {seconds} s; its shape is the one at that time",
            o.id
        ));
    }
    store_bodies(
        scene,
        cx,
        (&floats, &scales, "floats"),
        &poses,
        &ways,
        (from, settle),
        ch,
    )?;
    let last = keys.len() - 1;
    let mesh = liquid_mesh(&keys[last].1, &skins[last]);
    let asset = if settle {
        MeshAsset::new(mesh)
    } else {
        MeshAsset::moving(mesh, Moves { keys, skins })
    };
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    if foam > 0.0 {
        if white.slots.is_empty() {
            ch.warnings.push(format!(
                "mesh.liquid '{}': it moves too gently for foam, so '{foam_id}' shows nothing",
                o.id
            ));
            // A mesh all the same, for the node that shows it: a point in the liquid.
            let point = Fleck::nowhere(DVec3::from_array(at.map(f64::from)));
            flecks.iter_mut().for_each(|f| f.push(Some(flying(point))));
        }
        let big = world.cell * 0.17;
        let shapes = film(&flecks, &Look::Speck, 0, |p| {
            // Most are small.
            let size = 0.4 + 0.6 * random([p.own as i64, 0, 81], 0).powi(4);
            big * size * (p.life / 0.25).min(1.0)
        });
        let mut mesh = Look::Speck.mesh(white.slots.len().max(1));
        mesh.faces.iter_mut().for_each(|f| f.tag = None);
        mesh.positions = shapes[0].iter().map(|p| p.map(f64::from)).collect();
        let keys = shapes
            .into_iter()
            .enumerate()
            .map(|(f, s)| ((from + f as i64) * TICKS_PER_FRAME, s))
            .collect();
        let skins = Vec::new();
        let asset = MeshAsset::moving(mesh, Moves { keys, skins });
        scene.meshes.insert(foam_id.clone(), asset);
        ch.create(&foam_id);
    }
    Ok(())
}

/// A fleck of foam as a particle; its life is what is left of it.
fn flying(f: Fleck) -> Particle {
    Particle {
        own: f.own,
        at: f.at,
        velocity: f.velocity,
        age: 0.0,
        life: f.left,
        flown: 0.0,
        still: false,
        splashed: false,
    }
}

/// What floats, as bodies that weigh what their true shapes do.
#[allow(clippy::too_many_arguments)]
fn rafts(
    scene: &Scene,
    cx: &Ctx,
    floats: &[Named],
    poses: &Poses,
    shapes: &mut Shapes,
    range: (i64, i64),
    cell: f64,
    ch: &mut Changes,
) -> Result<(Vec<engine3d_physics::Body>, Vec<DVec3>), ErrorInfo> {
    let (mut bodies, scales, _) =
        rigid_bodies(scene, cx, floats, poses, shapes, range, (0.5, 0.2))?;
    let mut small: Option<(&str, f64)> = None;
    for (b, (id, field, _)) in bodies.iter_mut().zip(floats) {
        let mut volume = 0.0;
        let mut size = Aabb::EMPTY;
        for n in subtree(scene, id) {
            let Some(mesh) = scene.nodes[&n].mesh.as_ref() else {
                continue;
            };
            let (asset, world) = (&scene.meshes[mesh], &poses.at(0).world[&n]);
            size = size.union(&asset.mesh.transformed_bounds(world));
            if let Some(v) = asset.volume.filter(|_| asset.topology.closed_manifold) {
                volume += v.abs() * world.determinant().abs();
            }
        }
        if volume <= 0.0 {
            let m = format!("node '{id}' has no closed mesh, so it cannot float");
            return Err(
                invalid(cx, field, id, m).with_hint("Give it thickness, or close its holes.")
            );
        }
        b.mass = Some(b.mass.unwrap_or(volume * b.density));
        let mut span = (size.max - size.min).to_array();
        span.sort_by(f64::total_cmp);
        let across = span[1] / cell;
        if across < 4.0 && small.is_none_or(|s| across < s.1) {
            small = Some((id, across));
        }
    }
    if let Some((id, across)) = small {
        ch.warnings.push(format!(
            "mesh.liquid: '{id}' is only {across:.1} grid cells across, so it floats roughly; raise detail, or name a smaller within"
        ));
    }
    Ok((bodies, scales))
}

/// The liquid named in the request, checked.
fn parts(
    scene: &Scene,
    cx: &Ctx,
    o: &p::MeshLiquid,
    (from, fps): (i64, f64),
    world: &BTreeMap<String, DMat4>,
) -> Result<Parts, ErrorInfo> {
    let mut out = Parts {
        fills: Vec::new(),
        pours: Vec::new(),
        bounds: Aabb::EMPTY,
        vessels: Vec::new(),
        amount: 0.0,
    };
    for (i, f) in o.fill.iter().enumerate() {
        let path = |k: &str| format!("fill/{i}/{k}");
        let bad = |k: &str, m: &str| invalid(cx, &path(k), &o.id, m);
        let velocity = vector(
            cx,
            &path("velocity"),
            f.velocity.unwrap_or_default(),
            1000.0,
        )?;
        let fill = if let Some(v) = &f.vessel {
            if f.at.is_some() || f.size.is_some() || f.radius.is_some() || f.height.is_some() {
                return Err(bad(
                    "in",
                    "a vessel gives the shape: use only level with in",
                ));
            }
            let level = ranged(cx, &path("level"), f.level.unwrap_or(0.7), 1.0, &o.id)?;
            let mut b = Aabb::EMPTY;
            for n in subtree(scene, v) {
                let mesh = scene.nodes[&n].mesh.as_ref();
                if let (Some(m), Some(w)) = (mesh, world.get(&n)) {
                    b = b.union(&scene.meshes[m].mesh.transformed_bounds(w));
                    out.vessels.push(n);
                }
            }
            if b.is_empty() {
                let m = format!("node '{v}' has no mesh that could hold liquid");
                return Err(bad("in", &m));
            }
            b.max.y = b.min.y + (b.max.y - b.min.y) * level;
            Fill::Within(b.min, b.max)
        } else {
            let Some(at) = f.at else {
                return Err(bad(
                    "at",
                    "say where: in (a vessel), or at with size or radius",
                ));
            };
            let at = DVec3::from_array(finite3(cx, &path("at"), at)?);
            if f.level.is_some() {
                return Err(bad("level", "level goes with in"));
            }
            match (f.size, f.radius) {
                (Some(s), None) if f.height.is_none() => {
                    let s = DVec3::from_array(finite3(cx, &path("size"), s)?);
                    if s.min_element() <= 0.0 {
                        return Err(bad("size", "must be above 0 on every axis"));
                    }
                    Fill::Box(at - s / 2.0, at + s / 2.0)
                }
                (None, Some(r)) => {
                    let r = positive(cx, &path("radius"), r, &o.id)?;
                    match f.height {
                        Some(h) => {
                            let h = positive(cx, &path("height"), h, &o.id)?;
                            Fill::Column(at - DVec3::Y * h / 2.0, r, h)
                        }
                        None => Fill::Ball(at, r),
                    }
                }
                _ => {
                    return Err(bad(
                        "size",
                        "give size (a box) or radius (a ball; with height a cylinder)",
                    ))
                }
            }
        };
        let (lo, hi) = match fill {
            Fill::Box(a, b) | Fill::Within(a, b) => (a, b),
            Fill::Ball(c, r) => (c - r, c + r),
            Fill::Column(c, r, h) => (c - DVec3::new(r, 0.0, r), c + DVec3::new(r, h, r)),
        };
        out.bounds.include(lo);
        out.bounds.include(hi);
        let size = hi - lo;
        out.amount += size.x * size.y * size.z;
        out.fills.push((fill, velocity));
    }
    for (i, q) in o.pour.iter().enumerate() {
        let path = |k: &str| format!("pour/{i}/{k}");
        let at = DVec3::from_array(finite3(cx, &path("at"), q.at)?);
        let radius = positive(cx, &path("radius"), q.radius, &o.id)?;
        let v = vector(
            cx,
            &path("velocity"),
            q.velocity.unwrap_or([0.0, -0.5, 0.0]),
            1000.0,
        )?;
        if v.length() < 1e-3 {
            return Err(invalid(
                cx,
                &path("velocity"),
                &o.id,
                "a stream has to move",
            ));
        }
        let start = q.from.unwrap_or(from);
        let stop = q.to.unwrap_or(i64::MAX);
        if stop <= start || start < from {
            let m = format!("must start at frame {from} or later and stop after it starts");
            let field = if start < from { "from" } else { "to" };
            return Err(invalid(cx, &path(field), &o.id, m));
        }
        let end = match (q.to, o.to) {
            (Some(t), _) | (None, Some(t)) => t,
            _ => from.saturating_add((o.seconds.unwrap_or(5.0) * fps) as i64),
        };
        let time = end.saturating_sub(start).clamp(0, MAX_FRAMES) as f64 / fps;
        out.amount += std::f64::consts::PI * radius * radius * v.length() * time;
        out.bounds.include(at - radius);
        out.bounds.include(at + radius);
        // As far as it flies up.
        let rise = v.y.max(0.0).powi(2) / (2.0 * 9.81);
        out.bounds.include(at + DVec3::Y * rise.min(100.0));
        out.pours.push(Pour {
            at,
            velocity: v,
            radius,
            frames: [
                start.saturating_sub(from) as f64,
                stop.saturating_sub(from) as f64,
            ],
        });
    }
    if !out.bounds.min.is_finite() || !out.bounds.max.is_finite() {
        return Err(cx.err(ErrorCode::InvalidValue, "fill", super::OUT_OF_RANGE));
    }
    Ok(out)
}

/// The space the liquid is worked out in, if none is named.
fn space(solids: &[Block], parts: &Parts, floor: Option<f64>) -> (DVec3, DVec3) {
    let b = parts.bounds;
    let flat = |b: &Aabb| {
        let s = b.max - b.min;
        s.x.max(s.z)
    };
    let mut hold = Aabb::EMPTY;
    let mut moves = false;
    for s in solids.iter().filter(|s| parts.vessels.contains(&s.id)) {
        hold = hold.union(&s.bounds);
        moves |= s.moves;
    }
    if hold.is_empty() {
        // The smallest thing the liquid is over or in.
        let slack = flat(&b) * 0.1;
        let over = |s: &Aabb| {
            s.min.x <= b.min.x + slack
                && s.max.x >= b.max.x - slack
                && s.min.z <= b.min.z + slack
                && s.max.z >= b.max.z - slack
                && s.min.y <= b.max.y
        };
        let under = solids.iter().filter(|s| over(&s.bounds));
        if let Some(s) = under.min_by(|a, b| flat(&a.bounds).total_cmp(&flat(&b.bounds))) {
            (hold, moves) = (s.bounds, s.moves);
        }
    }
    let mut all = b;
    if hold.is_empty() || moves {
        // It falls and spreads.
        let start = if moves { hold.union(&b) } else { b };
        all = start;
        let near = |s: &Aabb| {
            flat(s) <= flat(&start) * 3.0
                && s.min.x < start.max.x
                && s.max.x > start.min.x
                && s.min.z < start.max.z
                && s.max.z > start.min.z
                && s.min.y < start.max.y
        };
        for s in solids.iter().filter(|s| near(&s.bounds)) {
            all = all.union(&s.bounds);
        }
        let height = floor.map_or(0.0, |y| (start.min.y - y).max(0.0));
        if !moves || height < flat(&start) * 3.0 {
            if let Some(y) = floor {
                all.min.y = all.min.y.min(y);
            }
        }
        let wide = 1.2 * parts.amount.cbrt() + 0.3 * height.min(3.0 * flat(&start));
        all.min -= DVec3::new(wide, 0.0, wide);
        all.max += DVec3::new(wide, 0.0, wide);
    } else {
        all = all.union(&hold);
    }
    let size = (all.max - all.min).max_element();
    // Room for splashes, and for the grid around the outer walls.
    let pad = size * 0.06;
    (all.min - pad, all.max + DVec3::new(pad, size * 0.12, pad))
}
