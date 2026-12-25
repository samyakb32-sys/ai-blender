//! Open water with waves, and what rides on it.

use super::super::{finite, finite3, new_id, require, Changes, Ctx};
use super::liquid_ops::frames;
use super::physics_ops::{
    extent, frames_per_second, invalid, poses, ranged, subtree, write_tracks, Poses,
};
use crate::model::{Kind, MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::sea::{film, height_of, Caps, Rings, Sea, Weather, LONGEST};
use engine3d_geometry::Aabb;
use engine3d_physics::Place;
use engine3d_protocol::{self as p, ErrorInfo};
use glam::{DMat4, DQuat, DVec3};

/// Points over all frames, those of the foam among them.
const MAX_KEPT: usize = 40_000_000;
const MAX_PATCHES: usize = 30_000;
/// Frames from one kept shape of the water to the next: in between it goes straight, which is off
/// by less than 2 mm for the shortest waves.
const STEP: usize = 3;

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
    let sea = Sea::new(&Weather {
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
    for (id, places) in o.floats.iter().zip(&ways) {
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
    let mut all = film(&sea, &net, &times, foam > 0.0);
    let caps = (foam > 0.0).then(|| {
        let most = MAX_PATCHES.min(MAX_KEPT / 4 / (shown + 1));
        let round = period.map(|_| shown);
        let seed = u64::from(o.seed.unwrap_or(0));
        Caps::new(&all, &net, wind, foam, fps, lead, round, most, seed)
    });
    let key = |(f, s): (usize, Vec<[f32; 3]>)| ((from + f as i64) * TICKS_PER_FRAME, s);
    let points: Vec<_> = all.points.drain(..).skip(lead).collect();
    let mut mesh = net.mesh();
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
    if let Some(caps) = caps {
        let there = caps.points.iter().flatten();
        let deep = at.y - 4.0 - sea.height() * 3.0;
        if !there.clone().any(|p| f64::from(p[1]) > deep) {
            ch.warnings.push(format!(
                "mesh.ocean '{}': no crest breaks in a wind of {wind} m/s, so '{foam_id}' shows nothing; raise foam or wind",
                o.id
            ));
        }
        let mesh = caps.mesh();
        scene
            .meshes
            .insert(foam_id.clone(), asset(mesh, caps.points, 1));
        ch.create(&foam_id);
    }
    Ok(())
}

/// Where a floating node is at every frame, seen from its parent.
fn rides(
    scene: &Scene,
    sea: &Sea,
    poses: &Poses,
    id: &str,
    level: f64,
    (shown, fps): (usize, f64),
) -> Option<Vec<Place>> {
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
    places.iter().all(fine).then_some(places)
}
