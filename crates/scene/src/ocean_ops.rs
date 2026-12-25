//! Open water with waves, and what rides on it.

use super::super::{finite, finite3, new_id, require, Changes, Ctx};
use super::grass_ops::Ground;
use super::liquid_ops::frames;
use super::node_ops::material_nodes;
use super::physics_ops::{
    extent, frames_per_second, invalid, poses, ranged, subtree, write_tracks, Poses,
};
use crate::model::{Kind, MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::sea::{caps, film, height_of, sheet, tint, Rings, Sea, Weather, LONGEST};
use engine3d_geometry::surf::{Shore, Surf};
use engine3d_geometry::wake::Wake;
use engine3d_geometry::{Aabb, Face, Mesh};
use engine3d_physics::Place;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DMat4, DQuat, DVec2, DVec3};
use serde_json::json;
use std::collections::BTreeSet;

/// Points over all frames, those of the foam among them.
const MAX_KEPT: usize = 40_000_000;
/// Frames from one kept shape of the water to the next: in between it goes straight, which is off
/// by less than 2 mm for the shortest waves.
const STEP: usize = 3;
/// Metres from the middle within which waves know of the land.
const COAST: f64 = 250.0;
/// Sand, where the ground has no colours of its own.
const SAND: DVec3 = DVec3::new(0.42, 0.34, 0.22);

pub fn mesh_ocean(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshOcean,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |f: &str, m: String| invalid(cx, f, &o.id, m);
    let within = |f: &str, v: f64, least: f64, most: f64| {
        if (least..=most).contains(&finite(cx, f, v)?) {
            return Ok(v);
        }
        Err(bad(f, format!("must be {least} to {most}, got {v}")))
    };
    let wind = within("wind", o.wind.unwrap_or(7.0), 0.5, 25.0)?;
    let heading_deg = finite(cx, "heading_deg", o.heading_deg.unwrap_or(0.0))? % 360.0;
    if let Some(h) = o.height {
        let most = 2.5 * height_of(wind);
        if !(0.0..=most).contains(&finite(cx, "height", h)?) || h == 0.0 {
            let m = format!(
                "waves of this wind are up to {:.2} m high, or {most:.2} m at most, got {h}",
                height_of(wind)
            );
            return Err(bad("height", m).with_hint(
                "Raise wind: it makes them longer too. Low waves on a flat lake: wind 1 to 3.",
            ));
        }
    }
    let choppy = ranged(cx, "choppy", o.choppy.unwrap_or(0.8), 1.0, &o.id)?;
    let at = DVec3::from_array(finite3(cx, "at", o.at.unwrap_or([0.0; 3]))?);
    if at.abs().max_element() > 1e5 {
        return Err(bad("at", "must be within 100000 m of the origin".into()));
    }
    let reach = within("reach", o.reach.unwrap_or(2000.0), 5.0, 20_000.0)?;
    let detail = o.detail.unwrap_or(200);
    if !(32..=512).contains(&detail) {
        return Err(bad("detail", format!("must be 32 to 512, got {detail}")));
    }
    let foam = ranged(cx, "foam", o.foam.unwrap_or(0.0), 20.0, &o.id)?;
    let foam_id = format!("{}_foam", o.id);
    if foam > 0.0 {
        new_id(scene, cx, &foam_id)?;
    }
    let play = o.from.is_some() || o.to.is_some();
    let from = o.from.unwrap_or(0);
    let to = o.to.unwrap_or(from.saturating_add(120));
    let shown = if play {
        frames(cx, &o.id, from, to, 1)? as usize
    } else {
        0
    };
    let fps = frames_per_second(scene);
    let period = (o.repeat == Some(true) && play).then_some(shown as f64 / fps);
    if o.repeat == Some(true) && !play {
        let m = "needs `to`: how many frames until it starts again";
        return Err(bad("repeat", m.into()));
    }
    let net = Rings::new(at, detail as usize, reach);
    let kept = net.count() * (shown + 1);
    if kept > MAX_KEPT {
        let m = format!("{} points over {shown} frames are too many", net.count());
        return Err(bad("to", m).with_hint("Use fewer frames, or a lower detail."));
    }
    for (i, id) in o.floats.iter().enumerate() {
        let field = format!("floats/{i}");
        require(scene, cx, &field, id, Kind::Node)?;
        if !play {
            let m = "nothing rides on water that stands still; give it `to`";
            return Err(bad("floats", m.into()));
        }
        if let Some(twice) = o
            .floats
            .iter()
            .find(|f| *f != id && subtree(scene, f).contains(id))
        {
            let m = format!("node '{id}' already goes with '{twice}', which floats too");
            return Err(invalid(cx, &field, id, m));
        }
        if o.floats[..i].contains(id) {
            return Err(invalid(
                cx,
                &field,
                id,
                format!("node '{id}' is named twice"),
            ));
        }
    }
    let wake = within("wake", o.wake.unwrap_or(1.0), 0.0, 3.0)?;
    let mut land = BTreeSet::new();
    for (i, id) in o.shore.iter().enumerate() {
        require(scene, cx, &format!("shore/{i}"), id, Kind::Node)?;
        land.extend(subtree(scene, id));
    }
    let half = reach.min(COAST);
    let ground = if land.is_empty() {
        None
    } else {
        let near = [DVec2::new(at.x, at.z)];
        Some(Ground::of(scene, cx, &land, &near, half * 1.5)?)
    };
    let mut sea = Sea::new(&Weather {
        wind,
        heading_deg,
        height: o.height,
        choppy,
        seed: u64::from(o.seed.unwrap_or(0)),
        finest: 0.4,
        period,
    });
    if period.is_some_and(|t| t < 0.6 * std::f64::consts::TAU * wind / (0.877 * 9.81)) {
        ch.warnings.push(format!(
            "mesh.ocean '{}': the long waves of this wind need {:.0} frames to pass, so in {shown} they run faster than real ones",
            o.id,
            std::f64::consts::TAU * wind / (0.877 * 9.81) * fps
        ));
    }
    if let Some(g) = &ground {
        match Shore::new(at, half, |p| Some(g.at(p)?.0)) {
            Some(shore) => {
                let every = std::f64::consts::TAU * wind / (0.877 * 9.81);
                let seed = u64::from(o.seed.unwrap_or(0));
                let high = sea.height();
                sea.surf = Some(Surf::new(shore, high, every, period, heading_deg, seed));
            }
            None => ch.warnings.push(format!(
                "mesh.ocean '{}': no edge of land and water within {half} m of `at`, so no waves break; move `at` near the beach",
                o.id
            )),
        }
    }
    let ways = if o.floats.is_empty() {
        Vec::new()
    } else {
        let ids: Vec<String> = o.floats.iter().flat_map(|f| subtree(scene, f)).collect();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let poses = poses(scene, cx, Some((from, to)), &ids)?;
        let ride = |(i, id): (usize, &String)| {
            rides(scene, &sea, &poses, id, at.y, (shown, fps)).ok_or_else(|| {
                let m = format!("node '{id}' has no mesh, is sheared or is scaled to nothing");
                invalid(cx, &format!("floats/{i}"), id, m)
            })
        };
        o.floats
            .iter()
            .enumerate()
            .map(ride)
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut wakes = Vec::new();
    for w in ways.iter().filter(|_| wake > 0.0) {
        let r = &w.1;
        wakes.extend(Wake::new(&r.middle, fps, r.half, r.volume * wake));
    }
    for (id, (places, _)) in o.floats.iter().zip(&ways) {
        let size = extent(scene, id);
        write_tracks(scene, id, from, places, size);
        ch.update(id);
    }

    let lead = if foam > 0.0 {
        (LONGEST * fps).ceil() as usize
    } else {
        0
    };
    let times: Vec<f64> = (0..=lead + shown)
        .map(|f| (f as f64 - lead as f64) / fps)
        .collect();
    let mut all = film(&sea, &net, &times, foam > 0.0, &wakes, lead);
    let mut mesh = net.mesh();
    let white = if foam > 0.0 {
        caps(&mut all, &net, wind, foam, fps);
        sheet(&all, &net, &mesh, u64::from(o.seed.unwrap_or(0)))
    } else {
        None
    };
    let key = |(f, s): (usize, Vec<[f32; 3]>)| ((from + f as i64) * TICKS_PER_FRAME, s);
    let points: Vec<_> = all.points.drain(..).skip(lead).collect();
    if let Some(g) = ground.as_ref().filter(|_| sea.surf.is_some()) {
        let paint = |q: &[f64; 3]| {
            let p = DVec2::new(q[0], q[2]);
            let depth = sea.surf.as_ref().map_or(1e3, |s| s.shore.depth(p));
            let c = g.at(p).and_then(|h| h.2);
            tint(depth, c.map_or(SAND, |c| c.as_dvec3()))
        };
        mesh.colors = mesh.positions.iter().map(paint).collect();
    }
    mesh.positions = points[0].iter().map(|p| p.map(f64::from)).collect();
    let asset = |mesh, points: Vec<Vec<[f32; 3]>>, step: usize| {
        if !play {
            return MeshAsset::new(mesh);
        }
        let keys = points.into_iter().enumerate();
        let keys = keys.filter(|k| k.0 % step == 0 || k.0 == shown);
        let keys = keys.map(key).collect();
        let skins = Vec::new();
        MeshAsset::moving(mesh, Moves { keys, skins })
    };
    scene.meshes.insert(o.id.clone(), asset(mesh, points, STEP));
    ch.create(&o.id);
    if foam > 0.0 {
        let (mesh, shapes) = match white {
            Some((mesh, film)) => (mesh, film.points.into_iter().skip(lead).collect()),
            None => {
                ch.warnings.push(format!(
                    "mesh.ocean '{}': no crest breaks in a wind of {wind} m/s, so '{foam_id}' shows nothing; raise foam or wind",
                    o.id
                ));
                let below = (at - DVec3::Y * (5.0 + sea.height())).to_array();
                let speck = Mesh {
                    positions: vec![below; 3],
                    faces: vec![Face {
                        indices: vec![0, 1, 2],
                        uvs: vec![[0.0; 2]; 3],
                        tag: None,
                    }],
                    ..Mesh::default()
                };
                let still = below.map(|v| v as f32);
                (speck, vec![vec![still; 3]; shown + 1])
            }
        };
        scene
            .meshes
            .insert(foam_id.clone(), asset(mesh, shapes, STEP));
        ch.create(&foam_id);
    }
    // Ready to show: nobody should have to write these formulas.
    let color = if sea.surf.is_some() {
        "1"
    } else {
        "vec3(0.01, 0.05, 0.07)"
    };
    let water = json!({
        "id": format!("{}_mat", o.id), "base_color": color, "roughness": "0.1", "tile": 10,
        "height": "0.045*noise(uv*vec3(9,14,1)) + 0.03*noise(uv*vec3(26,34,1) + 3) + 0.012*noise(uv*vec3(71,90,1) + 7)",
    });
    // Bubbles in a net of threads.
    let bubbles = json!({
        "id": format!("{}_foam_mat", o.id), "base_color": "vec3(0.88, 0.92, 0.94)", "roughness": "0.9",
        "let": {
            "w": "uv + 0.03*noise(uv*vec3(9,9,1))",
            "a": "1 - smoothstep(0.02, 0.24, cells(w*vec3(16,16,1)).y)",
            "b": "1 - smoothstep(0.02, 0.3, cells(w*vec3(47,47,1)).y)",
        },
        "alpha": "saturate(0.8*a + 0.5*b + 1.7*noise(uv*vec3(6,6,1), 3) - 1.05)", "alpha_blend": true,
    });
    for m in [Some(water), (foam > 0.0).then_some(bubbles)] {
        let Some(m) = m else { continue };
        let m: p::MaterialNodes = serde_json::from_value(m)
            .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e.to_string()))?;
        // One that is there already is what is wanted.
        if new_id(scene, cx, &m.id).is_ok() {
            material_nodes(scene, cx, &m, ch)?;
        }
    }
    Ok(())
}

/// What a boat's wake comes from.
struct Hull {
    /// Of what is in the water, at every frame.
    middle: Vec<DVec2>,
    /// Half its length the way it goes, and half its width.
    half: DVec2,
    volume: f64,
}

/// Where a floating node is at every frame, seen from its parent.
fn rides(
    scene: &Scene,
    sea: &Sea,
    poses: &Poses,
    id: &str,
    level: f64,
    (shown, fps): (usize, f64),
) -> Option<(Vec<Place>, Hull)> {
    let (own, _) = poses.places(id)?;
    let rigid = |p: &Place| DMat4::from_rotation_translation(p.turn, p.at);
    let back = rigid(&own[0]).inverse();
    let mut size = Aabb::EMPTY;
    for n in subtree(scene, id) {
        if let Some(mesh) = scene.nodes[&n].mesh.as_ref() {
            let m = back * poses.at(0).world[&n];
            size = size.union(&scene.meshes[mesh].mesh.transformed_bounds(&m));
        }
    }
    if size.is_empty() {
        return None;
    }
    // Spots over the water that the thing covers.
    const SIDE: i32 = 2;
    let (mid, half) = ((size.min + size.max) / 2.0, (size.max - size.min) / 2.0);
    let spots: Vec<DVec3> = (-SIDE..=SIDE)
        .flat_map(|x| (-SIDE..=SIDE).map(move |z| (x, z)))
        .map(|(x, z)| {
            let part = |v: i32| f64::from(v) / f64::from(SIDE) * 0.8;
            DVec3::new(mid.x + part(x) * half.x, mid.y, mid.z + part(z) * half.z)
        })
        .collect();
    let parent = scene.nodes[id].parent.as_deref();
    let count = spots.len() as f64;
    let mut middle_at = Vec::with_capacity(shown + 1);
    let places = (0..=shown).map(|f| {
        let place = own[f.min(own.len() - 1)];
        let m = rigid(&place);
        let flat = |p: DVec3| DVec3::new(p.x, level, p.z);
        let on: Vec<DVec3> = spots.iter().map(|s| flat(m.transform_point3(*s))).collect();
        let middle = on.iter().sum::<DVec3>() / count;
        // Waves shorter than the gaps between the spots do not lift it.
        let cell = (half.x.max(half.z) * 0.8 / f64::from(SIDE) / 2.0).max(0.02);
        let time = f as f64 / fps;
        let by: Vec<DVec3> = on.iter().map(|p| sea.moved(p.x, p.z, time, cell)).collect();
        let carried = by.iter().sum::<DVec3>() / count;
        middle_at.push(DVec2::new(middle.x + carried.x, middle.z + carried.z));
        // The plane that fits best through the water below it.
        let [mut xx, mut xz, mut zz, mut xy, mut zy] = [0.0; 5];
        for (p, b) in on.iter().zip(&by) {
            let d = *p - middle;
            xx += d.x * d.x;
            xz += d.x * d.z;
            zz += d.z * d.z;
            xy += d.x * b.y;
            zy += d.z * b.y;
        }
        let det = xx * zz - xz * xz;
        let (sx, sz) = if det > 1e-9 * (xx + zz).powi(2) {
            ((xy * zz - zy * xz) / det, (zy * xx - xy * xz) / det)
        } else {
            (0.0, 0.0)
        };
        let up = DVec3::new(-sx, 1.0, -sz).normalize();
        let tilt = DQuat::from_rotation_arc(DVec3::Y, up);
        let world = Place {
            at: middle + carried + tilt * (place.at - middle),
            turn: tilt * place.turn,
        };
        let pose = poses.at(f);
        // Mirrored nodes keep the turn they were written with: only the change is added.
        let written = DQuat::from_array(pose.local[id].rotation).normalize();
        let (above, turn) = parent.map_or((DMat4::IDENTITY, DQuat::IDENTITY), |p| {
            let m = pose.world[p];
            (m, m.to_scale_rotation_translation().1)
        });
        let was = (turn.inverse() * place.turn).normalize();
        let now = (turn.inverse() * world.turn).normalize();
        Place {
            at: above.inverse().transform_point3(world.at),
            turn: (now * was.inverse() * written).normalize(),
        }
    });
    let places: Vec<Place> = places.collect();
    let fine = |p: &Place| p.at.is_finite() && p.turn.is_finite();
    let hull = hull(scene, poses, id, level, &middle_at);
    places.iter().all(fine).then_some((places, hull))
}

/// The part of it that is in calm water, where it goes fastest.
fn hull(scene: &Scene, poses: &Poses, id: &str, level: f64, middle: &[DVec2]) -> Hull {
    let fastest = (1..middle.len()).max_by(|a, b| {
        let fast = |i: usize| middle[i].distance_squared(middle[i - 1]);
        fast(*a).total_cmp(&fast(*b))
    });
    let f = fastest.unwrap_or(0);
    let way = (middle[f] - middle[f.saturating_sub(1)]).normalize_or(DVec2::Y);
    let (mut low, mut high, mut deep) = (DVec2::MAX, DVec2::MIN, level);
    for n in subtree(scene, id) {
        let Some(mesh) = scene.nodes[&n].mesh.as_ref() else {
            continue;
        };
        let m = poses.at(f).world[&n];
        for p in &scene.meshes[mesh].mesh.positions {
            let p = m.transform_point3(DVec3::from_array(*p));
            if p.y <= level + 0.1 {
                let flat = DVec2::new(p.x, p.z);
                let q = DVec2::new(flat.dot(way), flat.perp_dot(way));
                (low, high, deep) = (low.min(q), high.max(q), deep.min(p.y));
            }
        }
    }
    let half = if low.x < high.x {
        ((high - low) / 2.0).max(DVec2::splat(0.05))
    } else {
        DVec2::splat(0.05)
    };
    // Hulls are pointed and round: half of the box around them.
    let volume = 4.0 * half.x * half.y * (level - deep) * 0.5;
    Hull {
        middle: middle.to_vec(),
        half,
        volume,
    }
}
