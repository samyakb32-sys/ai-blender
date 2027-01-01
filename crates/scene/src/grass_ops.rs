//! `grass.create`: a meadow round a camera.

use super::super::{attach, finite, new_id, new_id_at, require, Changes, Ctx};
use super::hair_ops::{blowing, MAX_KEPT, STRIDE};
use super::make_ops::Kept;
use super::person_ops::{color, seed, within};
use super::physics_ops::{frames_per_second, invalid, poses, subtree, triangles, vector};
use crate::model::{Camera, Kind, Material, MeshAsset, Moves, Node, Scene, Trs, TICKS_PER_FRAME};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::grass::{grow, Eye, Meadow, Spot};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DVec2, DVec3, Vec3};
use std::collections::BTreeSet;
use std::sync::Arc;

const MAX_BLADES: u32 = 300_000;
/// Places on the way of a moving camera.
const EYES: usize = 32;

/// The surface it grows on.
pub(super) struct Ground {
    corners: Vec<[DVec3; 3]>,
    /// None: it has none of its own.
    colors: Vec<Option<[Vec3; 3]>>,
    tree: Bvh,
    top: f64,
}

impl Ground {
    pub(super) fn of(
        scene: &Scene,
        cx: &Ctx,
        on: &BTreeSet<String>,
        near: &[DVec2],
        far: f64,
    ) -> Result<Ground, ErrorInfo> {
        let ids: Vec<&str> = on.iter().map(String::as_str).collect();
        let pose = poses(scene, cx, None, &ids)?;
        let (from, to) = near.iter().fold((DVec2::MAX, DVec2::MIN), |(a, b), q| {
            (a.min(*q - far), b.max(*q + far))
        });
        let (mut corners, mut colors) = (Vec::new(), Vec::new());
        let mut top = f64::MIN;
        for id in on {
            let mesh = scene.nodes[id].mesh.as_ref();
            let Some(m) = mesh.and_then(|m| scene.meshes.get(m)) else {
                continue;
            };
            let m = &m.mesh;
            let world = pose.at(0).world[id];
            let points: Vec<DVec3> = (m.positions.iter())
                .map(|q| world.transform_point3(DVec3::from_array(*q)))
                .collect();
            let painted = m.colors.len() == m.positions.len();
            for i in triangles(m) {
                let t = i.map(|i| points[i as usize]);
                let low = t[0].min(t[1]).min(t[2]);
                let high = t[0].max(t[1]).max(t[2]);
                let beside = low.x > to.x || high.x < from.x || low.z > to.y || high.z < from.y;
                if beside || !t.iter().all(|v| v.is_finite()) {
                    continue;
                }
                top = top.max(high.y);
                corners.push(t);
                colors.push(painted.then(|| i.map(|i| Vec3::from_array(m.colors[i as usize]))));
            }
        }
        let tris: Vec<Tri> = corners
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|v| v.as_vec3());
                Tri {
                    v0: a,
                    e1: b - a,
                    e2: c - a,
                }
            })
            .collect();
        Ok(Ground {
            tree: Bvh::new(&tris),
            corners,
            colors,
            top,
        })
    }

    /// Height, way up and colour of the highest there.
    pub(super) fn at(&self, p: DVec2) -> Option<(f64, DVec3, Option<Vec3>)> {
        let from = DVec3::new(p.x, self.top + 1.0, p.y).as_vec3();
        let hit = self
            .tree
            .trace(from, Vec3::NEG_Y, f32::MAX, false, |_| true)?;
        let t = &self.corners[hit.tri as usize];
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
        if n.y.abs() < 1e-3 {
            return None;
        }
        let y = t[0].y - (n.x * (p.x - t[0].x) + n.z * (p.y - t[0].z)) / n.y;
        let (u, v) = (hit.u, hit.v);
        let mix = |c: [Vec3; 3]| c[0] * (1.0 - u - v) + c[1] * u + c[2] * v;
        Some((y, n * n.y.signum(), self.colors[hit.tri as usize].map(mix)))
    }
}

/// How much of the ground is grass by its colour: sand, rock and snow stay bare, dry meadows do not.
fn green(c: Vec3) -> f64 {
    let step = |a: f32, b: f32, v: f32| {
        let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
        f64::from(t * t * (3.0 - 2.0 * t))
    };
    let y = c.y.max(1e-6);
    step(0.36, 0.58, (y - c.z) / y) * step(1.4, 1.2, c.x / y)
}

/// Where a camera needs grass.
fn eye(cam: &Camera, ground: &Ground, tall: f64) -> Eye {
    let (e, t) = (DVec3::from_array(cam.eye), DVec3::from_array(cam.target));
    let flat = |v: DVec3| DVec2::new(v.x, v.z);
    let below = ground.at(flat(e)).or_else(|| ground.at(flat(t)));
    let high = (e.y - below.map_or(0.0, |b| b.0)).max(0.1);
    let (way, [aside, rise]) = match cam.upright || cam.shift != [0.0; 2] {
        true => (cam.ahead(), cam.shifted()),
        false => ((t - e).normalize_or(DVec3::X), [0.0; 2]),
    };
    let wide = 1.0 + 2.0 * aside.abs().max(rise.abs());
    let up = ((cam.vertical_fov_deg.to_radians() / 2.0).tan() * wide).atan();
    let up = up.min(1.5);
    // The lowest line of sight, below the horizon.
    let low = -way.y.asin() + up;
    let around = Eye {
        at: flat(e),
        high,
        ahead: flat(way).normalize_or(DVec2::X),
        half: std::f64::consts::PI,
        near: 0.0,
    };
    if cam.ortho_height.is_some() || low > 1.3 {
        return around;
    }
    // A picture of 16 by 9, and a little beside it.
    let half = (up.tan() * 16.0 / 9.0 / low.max(0.0).cos()).atan() + 0.08;
    let near = (high - tall * 1.5).max(0.0) / low.max(1e-3).tan();
    Eye {
        half,
        near: near.max(0.2) * 0.9,
        ..around
    }
}

pub(in crate::ops) fn grass_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::GrassCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let (mesh_id, mat_id) = (format!("{}_mesh", o.id), format!("{}_mat", o.id));
    for n in [&mesh_id, &mat_id] {
        new_id_at(scene, cx, "id", n)?;
    }
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    let mut on = BTreeSet::new();
    for (i, id) in o.on.list().iter().enumerate() {
        require(scene, cx, &o.on.field(i), id, Kind::Node)?;
        on.extend(subtree(scene, id));
    }
    let count = o.count.unwrap_or(80_000);
    if !(1..=MAX_BLADES).contains(&count) {
        return Err(bad(
            "count",
            format!("must be 1 to {MAX_BLADES}, got {count}"),
        ));
    }
    let height = within(cx, "height", o.height, 0.01, 5.0)?.unwrap_or(0.15);
    let radius = within(cx, "radius", o.radius, 0.2, 500.0)?.unwrap_or(50.0);
    let flowers = within(cx, "flowers", o.flowers, 0.0, 500.0)?.unwrap_or(0.0);
    let own = color(cx, "color", o.color)?;
    let mut petals = Vec::new();
    for (i, c) in o.flower_colors.iter().flatten().enumerate() {
        let c = color(cx, &format!("flower_colors/{i}"), Some(*c))?;
        petals.extend(c.map(|c| Vec3::from_array(c.map(|v| v as f32))));
    }
    if petals.is_empty() {
        petals = vec![
            Vec3::new(0.9, 0.9, 0.86),
            Vec3::new(0.92, 0.62, 0.03),
            Vec3::new(0.32, 0.16, 0.62),
        ];
    }
    let clear = finite(cx, "clear", o.clear.unwrap_or(0.1))?;
    if clear < 0.0 {
        return Err(bad("clear", "must be 0 or more".into()));
    }
    let mut avoid = Vec::new();
    for (i, a) in o.avoid.iter().enumerate() {
        let field = format!("avoid/{i}");
        require(scene, cx, &field, a, Kind::Node)?;
        let below = subtree(scene, a);
        if below.iter().any(|b| on.contains(b)) {
            let m = format!("'{a}' is the ground itself, or holds it: nothing would be left");
            return Err(bad(&field, m));
        }
        avoid.extend(below);
    }
    // The road and the water of a landscape by themselves.
    let lands: Vec<&String> = on
        .iter()
        .filter_map(|n| scene.nodes[n].mesh.as_ref())
        .collect();
    for (id, n) in &scene.nodes {
        let part = n.mesh.as_ref().is_some_and(|m| {
            let of = |end| {
                m.strip_suffix(end)
                    .is_some_and(|l| lands.iter().any(|x| *x == l))
            };
            of("_road") || of("_water")
        });
        if part && !on.contains(id) && !avoid.contains(id) {
            avoid.push(id.clone());
        }
    }

    // Where it is seen from.
    let mut cams = Vec::new();
    let mut whose = String::new();
    let view = match (&o.view, &o.at) {
        (Some(_), Some(_)) => return Err(bad("at", "either `view` or `at`, not both".into())),
        (Some(v), None) => {
            require(scene, cx, "view", v, Kind::Camera)?;
            Some(v)
        }
        (None, None) if scene.cameras.len() == 1 => scene.cameras.keys().next(),
        (None, None) => {
            let m = "name the camera that sees it (`view`), or its middle (`at`: [x, z])";
            return Err(cx
                .err(ErrorCode::InvalidValue, "view", m)
                .with_id(&o.id)
                .with_hint("Make the camera first: grass is thick near it and thin far away."));
        }
        (None, Some(_)) => None,
    };
    if let Some(v) = view {
        whose = v.clone();
        let cam = &scene.cameras[v];
        match (cam.moves.first(), cam.moves.last()) {
            (Some(a), Some(b)) => {
                let (a, b) = (a.ticks as f64, b.ticks as f64);
                for k in 0..EYES {
                    let t = a + (b - a) * k as f64 / (EYES - 1) as f64;
                    cams.push(cam.at(Some(t)));
                }
            }
            _ => cams.push((**cam).clone()),
        }
    }
    let middle = match o.at {
        Some(at) => Some(DVec2::new(
            finite(cx, "at/0", at[0])?,
            finite(cx, "at/1", at[1])?,
        )),
        None => None,
    };
    let near: Vec<DVec2> = (cams.iter().map(|c| DVec2::new(c.eye[0], c.eye[2])))
        .chain(middle)
        .collect();
    let ground = Ground::of(scene, cx, &on, &near, radius)?;
    if ground.corners.is_empty() {
        let m = format!("no surface of {} within {radius} m", o.on.list().join(", "));
        return Err(bad("on", m));
    }
    let mut eyes: Vec<Eye> = cams.iter().map(|c| eye(c, &ground, height)).collect();
    if let Some(at) = middle {
        // The same all over: nobody in particular looks.
        eyes.push(Eye {
            at,
            high: radius,
            ahead: DVec2::X,
            half: std::f64::consts::PI,
            near: 0.0,
        });
    }

    let ids: Vec<&str> = avoid.iter().map(String::as_str).collect();
    let pose = poses(scene, cx, None, &ids)?;
    let kept = Kept::new(scene, pose.at(0), &avoid, Vec::new(), clear);
    let own = own.map(|c| Vec3::from_array(c.map(|v| v as f32)));
    let place = |q: DVec2| {
        let (y, normal, painted) = ground.at(q)?;
        if normal.y < 0.6 || kept.holds(q) {
            return None;
        }
        let color = match (own, painted) {
            (Some(c), _) => c,
            (None, Some(c)) => c,
            (None, None) => Vec3::new(0.09, 0.16, 0.035),
        };
        let grows = match own {
            Some(_) => 1.0,
            None => green(color),
        };
        (grows > 0.0).then_some(Spot {
            y,
            normal,
            color,
            grows,
        })
    };
    let of = Meadow {
        count: count as usize,
        radius,
        height,
        flowers,
        flower_colors: petals,
        seed: seed(o.seed, &o.id),
    };
    let grown = grow(&of, &eyes, place);
    if grown.count() == 0 {
        let m = "no place for a blade: the ground there is out of sight, avoided, too steep, or not green";
        let hint = "`color` lets it grow on ground of any colour.";
        return Err(bad("on", m.into()).with_hint(hint));
    }

    let wind = match o.wind {
        Some(w) => vector(cx, "wind", w, 100.0)?,
        None => DVec3::ZERO,
    };
    let motion = blowing(cx, &o.id, o.wind.is_some(), o.from, o.to)?;
    let from = o.from.unwrap_or(0);
    let mut mesh = grown.mesh(wind);
    let asset = if let Some(frames) = motion {
        let fps = frames_per_second(scene);
        let steps = (frames + STRIDE - 1) / STRIDE;
        if (steps + 1) as usize * mesh.positions.len() > MAX_KEPT {
            let m = format!("over {MAX_KEPT} points over all frames");
            return Err(bad("to", m).with_hint("Fewer blades (count) or frames."));
        }
        let keys: Vec<(i64, Vec<[f32; 3]>)> = (0..=steps)
            .map(|k| {
                let f = (k * STRIDE).min(frames);
                let shape = grown.points(wind, f as f64 / fps);
                let shape = shape.iter().map(|p| p.map(|v| v as f32)).collect();
                ((from + f) * TICKS_PER_FRAME, shape)
            })
            .collect();
        mesh.positions = keys[0].1.iter().map(|p| p.map(f64::from)).collect();
        MeshAsset::moving(
            mesh,
            Moves {
                keys,
                skins: Vec::new(),
            },
        )
    } else {
        MeshAsset::new(mesh)
    };
    scene.meshes.insert(mesh_id.clone(), asset);
    ch.create_quietly(&mesh_id);
    let mat = Material {
        roughness: 0.75,
        double_sided: true,
        ..Material::default()
    };
    scene.materials.insert(mat_id.clone(), Arc::new(mat));
    ch.create_quietly(&mat_id);
    let node = Node {
        parent: None,
        children: Vec::new(),
        mesh: Some(mesh_id),
        material: Some(mat_id),
        local: Trs::default(),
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
    let mut says = format!("{}: {} blades", o.id, grown.count());
    if flowers > 0.0 {
        says.push_str(&format!(", {} flowers", grown.flowers()));
    }
    if !whose.is_empty() {
        says.push_str(&format!(
            "; made for what camera '{whose}' sees now{}: if the camera changes, make it again",
            if cams.len() > 1 {
                " and on its way"
            } else {
                ""
            }
        ));
    }
    ch.notes.push(says);
    Ok(())
}
