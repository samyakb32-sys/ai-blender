//! Soft bodies in `physics.simulate`: what they are made of, and the meshes they become.

use super::super::{Changes, Ctx};
use super::physics_ops::{invalid, ranged, subtree, thinned, triangles, vector, Poses};
use super::{in_range, positive, OUT_OF_RANGE};
use crate::model::{MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::{subdivide::subdivide, Mesh};
use engine3d_physics::Soft;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DAffine3, DMat4, DVec3};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Cells times frames.
const MAX_WORK: f64 = 1.2e6;
/// Points times frames kept.
const MAX_KEPT: usize = 5_000_000;
/// Most points a mesh is split into to bend well.
const FINE: usize = 6000;

/// A soft node made ready: its mesh, and how it gets from there to the world at every frame.
pub(super) struct Made {
    id: String,
    mesh_id: String,
    mesh: Mesh,
    ways: Vec<DMat4>,
}

struct Stuff {
    /// How many times its own weight in water it carries before it is flat, or so.
    firm: f64,
    full: f64,
    damping: f64,
    gives: Option<f64>,
    density: f64,
}

fn stuff(kind: p::SoftKind) -> Stuff {
    let of = |firm, full, damping, gives, density| Stuff {
        firm,
        full,
        damping,
        gives,
        density,
    };
    match kind {
        p::SoftKind::Jelly => of(12.0, 0.42, 1.5, None, 1000.0),
        p::SoftKind::Rubber => of(80.0, 0.42, 1.0, None, 1100.0),
        p::SoftKind::Cushion => of(15.0, 0.15, 40.0, None, 100.0),
        p::SoftKind::Clay => of(25.0, 0.42, 60.0, Some(0.04), 1800.0),
    }
}

/// Settings that go with `soft` only, named without it; or the other way round.
pub(super) fn check(
    cx: &Ctx,
    at: &dyn Fn(&str) -> String,
    s: &p::BodySettings,
    limp: bool,
) -> Result<(), ErrorInfo> {
    let (wrong, why): (&[(&str, bool)], &str) = if limp {
        if s.firmness.is_some_and(|f| !(0.0..=1.0).contains(&f)) {
            let m = "firmness of a body with joints goes from 0, limp, to 1, stiff".to_owned();
            return Err(invalid(cx, &at("firmness"), &s.node, m));
        }
        (
            &[
                ("shape", s.shape.is_some()),
                ("strength", s.strength.is_some()),
                ("anchored", s.anchored.is_some()),
                ("soft", s.soft.is_some()),
                ("pin_side", s.pin_side.is_some()),
                ("detail", s.detail.is_some()),
            ],
            "is not for bodies that bend with their joints",
        )
    } else if s.soft.is_some() {
        (
            &[
                ("bounce", s.bounce.is_some()),
                ("shape", s.shape.is_some()),
                ("strength", s.strength.is_some()),
                ("anchored", s.anchored.is_some()),
            ],
            "is for what is hard: how a soft thing bounces comes from its material and firmness",
        )
    } else {
        (
            &[
                ("firmness", s.firmness.is_some()),
                ("pin_side", s.pin_side.is_some()),
                ("detail", s.detail.is_some()),
            ],
            "is for what is soft: name soft too, such as \"jelly\"",
        )
    };
    match wrong.iter().find(|w| w.1) {
        Some((f, _)) => Err(invalid(cx, &at(f), &s.node, format!("{f} {why}"))),
        None => Ok(()),
    }
}

/// Splits long edges, so that a box bends and not only its corners move.
fn split(mesh: &Mesh, world: &DMat4, cell: f64) -> Mesh {
    let mut m = mesh.clone();
    for _ in 0..6 {
        let at = |i: u32| world.transform_point3(DVec3::from_array(m.positions[i as usize]));
        let mut edges = BTreeSet::new();
        let mut long = 0.0f64;
        for f in &m.faces {
            for (k, a) in f.indices.iter().enumerate() {
                let b = f.indices[(k + 1) % f.indices.len()];
                edges.insert((b.min(*a), b.max(*a)));
                long = long.max(at(*a).distance(at(b)));
            }
        }
        if long <= cell * 1.3 || m.positions.len() * 4 > FINE {
            break;
        }
        // With every edge sharp, faces are split and nothing is rounded.
        match subdivide(&m, 1, &edges) {
            Ok(finer) => m = finer,
            Err(_) => break,
        }
    }
    m
}

/// What a soft node is to the solver.
pub(super) fn make(
    scene: &Scene,
    cx: &Ctx,
    (id, field, s): &(String, String, p::BodySettings),
    poses: &Poses,
    (from, to, settle): (i64, i64, bool),
    friction: f64,
) -> Result<(Soft, Made), ErrorInfo> {
    let base = field.trim_end_matches("/node");
    let at = |f: &str| format!("{base}/{f}");
    let bad = |m: String| invalid(cx, field, id, m);
    let below = subtree(scene, id);
    if let Some(c) = below[1..].iter().find(|c| scene.nodes[*c].mesh.is_some()) {
        let m = format!("node '{id}' is soft, but '{c}' below it has a mesh of its own, which would stay behind");
        return Err(
            bad(m).with_hint("Join them with mesh.boolean first, or name the one that is soft.")
        );
    }
    let Some(old) = scene.nodes[id].mesh.clone() else {
        return Err(bad(format!("node '{id}' has no mesh, so nothing to fall")));
    };
    let asset = &scene.meshes[&old];
    if asset.moves.is_some() {
        let m = format!("mesh '{old}' already moves");
        return Err(bad(m).with_hint("Set the node's mesh back to the still one first."));
    }
    if !asset.topology.closed_manifold {
        let m = format!("mesh '{old}' is not a closed solid, so it cannot be soft inside");
        return Err(bad(m).with_hint("Give it thickness, or use mesh.drape for cloth."));
    }
    let mesh_id = format!("{id}_soft");
    if scene.kind_of(&mesh_id).is_some() {
        let m = format!("the soft shape would become '{mesh_id}', which exists already");
        return Err(cx
            .err(ErrorCode::DuplicateId, field, m)
            .with_id(&mesh_id)
            .with_hint(
                "Set the node's mesh back to the still one and delete the old soft mesh first.",
            ));
    }
    let ways: Vec<DMat4> = poses.0.iter().map(|p| p.world[id]).collect();
    if ways.iter().any(|w| !w.inverse().is_finite()) {
        return Err(bad(format!(
            "node '{id}' is scaled to nothing along an axis"
        )));
    }
    let b = asset.mesh.transformed_bounds(&ways[0]);
    let size = b.max - b.min;
    let long = size.max_element();
    if !(long.is_finite() && long > 1e-6) {
        return Err(bad(format!("node '{id}' has no size")));
    }
    let detail = s.detail.unwrap_or(10);
    if !(4..=24).contains(&detail) {
        let m = format!("must be 4 to 24, got {detail}");
        return Err(invalid(cx, &at("detail"), id, m));
    }
    // Flat things still get a few cells across.
    let cell = (long / f64::from(detail))
        .min(size.min_element() / 2.0)
        .max(long / 40.0);
    let cells: f64 = (size / cell).ceil().to_array().iter().product();
    let frames = (to - from) as f64;
    if cells * frames > MAX_WORK {
        let m =
            format!("node '{id}' has {cells:.0} soft cells over {frames} frames: that is too much");
        return Err(
            invalid(cx, &at("detail"), id, m).with_hint("Lower detail or use fewer frames.")
        );
    }
    let mesh = split(&asset.mesh, &ways[0], cell);
    if !settle && mesh.positions.len() * (frames as usize + 1) > MAX_KEPT {
        let m = format!(
            "{} points over {frames} frames are more than {MAX_KEPT} together",
            mesh.positions.len()
        );
        return Err(
            invalid(cx, "to", id, m).with_hint("Use a mesh with fewer points or fewer frames.")
        );
    }
    let points: Vec<DVec3> = mesh
        .positions
        .iter()
        .map(|p| ways[0].transform_point3(DVec3::from_array(*p)))
        .collect();
    let mut cut = triangles(&mesh);
    if ways[0].determinant() < 0.0 {
        cut.iter_mut().for_each(|t| t.swap(1, 2));
    }
    let volume = asset.volume.unwrap_or(0.0).abs() * ways[0].determinant().abs();
    if volume <= 0.0 {
        return Err(bad(format!("mesh '{old}' encloses nothing")));
    }

    let kind = stuff(s.soft.unwrap_or(p::SoftKind::Jelly));
    let firmness = s.firmness.unwrap_or(1.0);
    if !(0.05..=20.0).contains(&firmness) {
        let m = format!("must be 0.05 to 20, got {firmness}");
        return Err(invalid(cx, &at("firmness"), id, m));
    }
    let density = match (s.mass, s.density) {
        (Some(m), _) => positive(cx, &at("mass"), m, id)? / volume,
        (None, d) => positive(cx, &at("density"), d.unwrap_or(kind.density), id)?,
    };
    let release = s.release.unwrap_or(from);
    if !(from..=to).contains(&release) {
        let m = format!("release must be a frame from {from} to {to}, got {release}");
        return Err(invalid(cx, &at("release"), id, m));
    }
    let held = match s.pin_side {
        Some(side) => {
            let way = super::physics_ops::way(side);
            let most = points.iter().map(|p| p.dot(way)).fold(f64::MIN, f64::max);
            points
                .iter()
                .map(|p| p.dot(way) > most - cell * 0.7)
                .collect()
        }
        None if release > from => vec![true; points.len()],
        None => Vec::new(),
    };
    let moves = ways.windows(2).any(|w| w[0] != w[1]);
    let led = if moves && !held.is_empty() {
        let back = ways[0].inverse();
        ways.iter()
            .map(|w| DAffine3::from_mat4(*w * back))
            .collect()
    } else {
        Vec::new()
    };
    let zero = [0.0; 3];
    let soft = Soft {
        points,
        triangles: cut,
        cell,
        density,
        // By its size, so that a large jelly stands as a small one does.
        stiffness: kind.firm * firmness * 1000.0 * 9.81 * size.y.max(long / 4.0),
        fullness: kind.full,
        damping: kind.damping + if settle { 30.0 } else { 0.0 },
        gives: kind.gives,
        friction: ranged(
            cx,
            &at("friction"),
            s.friction.unwrap_or(friction),
            10.0,
            id,
        )?,
        velocity: vector(cx, &at("velocity"), s.velocity.unwrap_or(zero), 1000.0)?,
        spin: vector(cx, &at("spin_deg"), s.spin_deg.unwrap_or(zero), 36_000.0)?
            * (std::f64::consts::PI / 180.0),
        release: (!held.is_empty() && s.release.is_some()).then_some((release - from) as usize),
        held,
        led,
    };
    let made = Made {
        id: id.clone(),
        mesh_id,
        mesh,
        ways,
    };
    Ok((soft, made))
}

/// Gives the node the shape it came to, or all of them.
pub(super) fn store(
    scene: &mut Scene,
    cx: &Ctx,
    m: Made,
    shapes: &[Vec<DVec3>],
    (from, settle): (i64, bool),
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let whole = |s: &Vec<DVec3>| s.len() == m.mesh.positions.len();
    let far = |p: &DVec3| !p.is_finite() || p.length() > 1e5;
    let end = shapes.last().filter(|s| whole(s));
    let Some(end) = end else {
        let text = format!("node '{}' could not be filled with soft cells", m.id);
        return Err(invalid(cx, "nodes", &m.id, text).with_hint("Is its mesh thin or inside out?"));
    };
    if end.iter().any(far) {
        let text = format!("node '{}' flies off without end", m.id);
        return Err(invalid(cx, "nodes", &m.id, text).with_hint(
            "Check that it does not start deep inside something, and that there is a floor.",
        ));
    }
    let mut mesh = m.mesh;
    let asset = if settle {
        let back = m.ways[0].inverse();
        for (p, q) in mesh.positions.iter_mut().zip(end) {
            *p = back.transform_point3(*q).to_array();
        }
        if !in_range(&mesh) {
            return Err(invalid(cx, "nodes", &m.id, OUT_OF_RANGE));
        }
        MeshAsset::new(mesh)
    } else {
        let mut keys = Vec::with_capacity(shapes.len());
        for (k, points) in shapes.iter().enumerate() {
            let back = m.ways[k.min(m.ways.len() - 1)].inverse();
            let at = |p: &DVec3| back.transform_point3(*p).as_vec3().to_array();
            let points: Vec<[f32; 3]> = points.iter().map(at).collect();
            if !points.iter().flatten().all(|v| v.abs() < 1e12) {
                return Err(invalid(cx, "nodes", &m.id, OUT_OF_RANGE));
            }
            keys.push(((from + k as i64) * TICKS_PER_FRAME, points));
        }
        let b = mesh.local_bounds();
        let near = (b.max - b.min).max_element() / 4000.0;
        let keys = thinned(keys, near as f32);
        MeshAsset::moving(
            mesh,
            Moves {
                keys,
                skins: Vec::new(),
            },
        )
    };
    scene.meshes.insert(m.mesh_id.clone(), asset);
    ch.create(&m.mesh_id);
    let node = Arc::make_mut(scene.nodes.get_mut(&m.id).expect("checked above"));
    node.mesh = Some(m.mesh_id);
    ch.update(&m.id);
    Ok(())
}
