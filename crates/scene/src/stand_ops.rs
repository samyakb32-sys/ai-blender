//! Things that stand on others: the height of the ground below them.

use super::super::{Changes, Ctx};
use super::physics_ops::{invalid, poses, subtree, triangles};
use crate::eval::Pose;
use crate::model::Scene;
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_protocol::{self as p, ErrorInfo};
use glam::{DMat4, DQuat, DVec2, DVec3};
use std::collections::BTreeSet;
use std::sync::Arc;

/// The surface below a rectangle, seen from the sky.
#[derive(Default)]
pub struct Below(Vec<[DVec3; 3]>);

fn beside(t: &[DVec3; 3], from: DVec2, to: DVec2) -> bool {
    let low = t[0].min(t[1]).min(t[2]);
    let high = t[0].max(t[1]).max(t[2]);
    low.x > to.x || high.x < from.x || low.z > to.y || high.z < from.y
}

impl Below {
    /// Of these nodes and all below them; the pose holds them.
    pub fn of(scene: &Scene, pose: &Pose, on: &BTreeSet<String>, from: DVec2, to: DVec2) -> Below {
        let mut out = Vec::new();
        for id in on {
            let mesh = scene.nodes[id].mesh.as_ref();
            let Some(mesh) = mesh.and_then(|m| scene.meshes.get(m)) else {
                continue;
            };
            let world = pose.world[id];
            let now = match (&mesh.moves, pose.ticks) {
                (Some(m), Some(t)) if m.skins.is_empty() => Some(m.at(t)),
                _ => scene.shaped_points(id, pose.ticks),
            };
            let points: Vec<DVec3> = (now.as_ref().unwrap_or(&mesh.mesh.positions).iter())
                .map(|q| world.transform_point3(DVec3::from_array(*q)))
                .collect();
            for t in triangles(&mesh.mesh) {
                let t = t.map(|i| points[i as usize]);
                if t.iter().all(|v| v.is_finite()) && !beside(&t, from, to) {
                    out.push(t);
                }
            }
        }
        Below(out)
    }

    fn within(&self, from: DVec2, to: DVec2) -> Below {
        let near = self.0.iter().filter(|t| !beside(t, from, to));
        Below(near.copied().collect())
    }

    /// For many places.
    fn tree(&self) -> Bvh {
        let tri = |t: &[DVec3; 3]| {
            let [a, b, c] = t.map(|v| v.as_vec3());
            Tri {
                v0: a,
                e1: b - a,
                e2: c - a,
            }
        };
        Bvh::new(&self.0.iter().map(tri).collect::<Vec<_>>())
    }

    /// The highest of it at a place.
    pub fn at(&self, p: DVec2) -> Option<f64> {
        let mut top: Option<f64> = None;
        for t in &self.0 {
            let q = t.map(|v| DVec2::new(v.x, v.z));
            let whole = (q[1] - q[0]).perp_dot(q[2] - q[0]);
            if whole.abs() < 1e-14 {
                continue;
            }
            let part = |k: usize| (q[(k + 2) % 3] - q[(k + 1) % 3]).perp_dot(p - q[(k + 1) % 3]);
            let w = [0, 1, 2].map(|k| part(k) / whole);
            if w.iter().all(|w| *w >= -1e-9) {
                let y = w[0] * t[0].y + w[1] * t[1].y + w[2] * t[2].y;
                top = Some(top.map_or(y, |t| t.max(y)));
            }
        }
        top
    }
}

/// The nodes something stands on, with all below them.
fn ground(
    scene: &Scene,
    cx: &Ctx,
    on: &p::Names,
    who: &str,
) -> Result<BTreeSet<String>, ErrorInfo> {
    let own: BTreeSet<String> = if scene.nodes.contains_key(who) {
        subtree(scene, who).into_iter().collect()
    } else {
        BTreeSet::new()
    };
    let mut all = BTreeSet::new();
    for (i, id) in on.list().iter().enumerate() {
        let field = on.field(i);
        super::super::require(scene, cx, &field, id, crate::model::Kind::Node)?;
        let below = subtree(scene, id);
        if below.iter().any(|n| own.contains(n)) {
            let m = format!("'{id}' is part of '{who}' itself");
            return Err(invalid(cx, &field, who, m));
        }
        all.extend(below);
    }
    if !all.iter().any(|n| scene.nodes[n].mesh.is_some()) {
        let m = "nothing to stand on: these nodes have no mesh";
        return Err(invalid(cx, "on", who, m));
    }
    Ok(all)
}

/// What the ground is like below something.
pub struct Footing {
    /// Its lowest height: nothing hangs in the air there.
    pub low: f64,
    pub high: f64,
    /// From upright to square on the slope.
    pub tilt: DQuat,
    /// How high it is in the middle, on that slope.
    pub middle: f64,
}

/// The ground below a thing that reaches from `lo` to `hi` in x and z about `at`, turned by
/// `turn` about Y.
#[allow(clippy::too_many_arguments)]
pub fn footing(
    below: &Below,
    cx: &Ctx,
    on: &p::Names,
    who: &str,
    at: DVec3,
    turn: DQuat,
    lo: DVec2,
    hi: DVec2,
) -> Result<Footing, ErrorInfo> {
    let places: Vec<DVec3> = (0..25)
        .map(|k| {
            let t = DVec2::new((k % 5) as f64, (k / 5) as f64) / 4.0;
            let q = lo + (hi - lo) * t;
            at + turn * DVec3::new(q.x, 0.0, q.y)
        })
        .collect();
    let flat = |v: &DVec3| DVec2::new(v.x, v.z);
    let (from, to) = places.iter().fold((flat(&at), flat(&at)), |(a, b), v| {
        (a.min(flat(v)), b.max(flat(v)))
    });
    let below = below.within(from, to);
    let found: Vec<(DVec3, f64)> = (places.iter())
        .filter_map(|v| below.at(flat(v)).map(|y| (*v, y)))
        .collect();
    let Some(low) = found.iter().map(|f| f.1).reduce(f64::min) else {
        let m = format!(
            "nothing of {} is below x {:.2}, z {:.2}",
            on.list().join(", "),
            at.x,
            at.z
        );
        let hint = "Move it over the ground, or leave `on` out and give its height.";
        return Err(invalid(cx, "on", who, m).with_hint(hint));
    };
    let high = found.iter().map(|f| f.1).fold(low, f64::max);
    // The plane that fits them best.
    let n = found.len() as f64;
    let mid = found.iter().map(|f| f.0).sum::<DVec3>() / n;
    let mean = found.iter().map(|f| f.1).sum::<f64>() / n;
    let (mut xx, mut xz, mut zz, mut xy, mut zy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (v, y) in &found {
        let (d, y) = (*v - mid, y - mean);
        xx += d.x * d.x;
        xz += d.x * d.z;
        zz += d.z * d.z;
        xy += d.x * y;
        zy += d.z * y;
    }
    let whole = xx * zz - xz * xz;
    let (a, b) = if whole > 1e-12 {
        ((xy * zz - zy * xz) / whole, (zy * xx - xy * xz) / whole)
    } else {
        (0.0, 0.0)
    };
    Ok(Footing {
        low,
        high,
        tilt: DQuat::from_rotation_arc(DVec3::Y, DVec3::new(-a, 1.0, -b).normalize()),
        middle: mean + a * (at.x - mid.x) + b * (at.z - mid.z),
    })
}

/// The surface of these nodes in a rectangle.
pub fn surface(
    scene: &Scene,
    cx: &Ctx,
    on: &p::Names,
    who: &[String],
    from: DVec2,
    to: DVec2,
) -> Result<Below, ErrorInfo> {
    let mut all = BTreeSet::new();
    for w in who {
        all = ground(scene, cx, on, w)?;
    }
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let pose = poses(scene, cx, None, &ids)?;
    Ok(Below::of(scene, pose.at(0), &all, from, to))
}

/// Heights in a request are above the ground: those of the ground there. Beside it: none.
pub fn heights_at<const N: usize>(
    scene: &Scene,
    cx: &Ctx,
    on: &p::Names,
    who: &str,
    at: [DVec2; N],
) -> Result<[Option<f64>; N], ErrorInfo> {
    let (from, to) = (at.iter()).fold((at[0], at[0]), |(a, b), q| (a.min(*q), b.max(*q)));
    let below = surface(scene, cx, on, &[who.to_owned()], from, to)?;
    Ok(at.map(|q| below.at(q)))
}

/// The height of the ground below a point.
pub fn below(
    scene: &Scene,
    cx: &Ctx,
    on: &p::Names,
    who: &str,
    at: [f64; 3],
) -> Result<f64, ErrorInfo> {
    let at = DVec3::from_array(at);
    let q = DVec2::new(at.x, at.z);
    let ground = surface(scene, cx, on, &[who.to_owned()], q, q)?;
    let zero = DVec2::ZERO;
    footing(&ground, cx, on, who, at, DQuat::IDENTITY, zero, zero).map(|f| f.low)
}

/// For `inspect`: the heights at places, `null` where nothing is.
pub fn measure(
    scene: &Scene,
    frame: Option<i64>,
    o: &p::HeightsAt,
) -> Result<Vec<Option<f64>>, ErrorInfo> {
    let bad = |field: String, m: String| {
        ErrorInfo::new(p::ErrorCode::InvalidValue, m).with_path(format!("/heights/{field}"))
    };
    if o.at.len() > 10_000 {
        let m = format!("at most 10000 places, got {}", o.at.len());
        return Err(bad("at".into(), m));
    }
    let mut all = BTreeSet::new();
    for (i, id) in o.on.list().iter().enumerate() {
        if !scene.nodes.contains_key(id) {
            let mut e = bad(o.on.field(i), format!("no node named '{id}'")).with_id(id);
            e.code = p::ErrorCode::UnknownNode;
            e.candidates = crate::ops::suggest(id, scene.ids_of(crate::model::Kind::Node));
            return Err(e);
        }
        all.extend(subtree(scene, id));
    }
    let places: Vec<DVec2> = o.at.iter().map(|q| DVec2::from_array(*q)).collect();
    if let Some(i) = places.iter().position(|q| !q.is_finite()) {
        return Err(bad(format!("at/{i}"), "must be numbers".into()));
    }
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let pose = Pose::try_evaluate_nodes(scene, frame.map(|f| f as f64), &ids)?;
    let (from, to) = places
        .iter()
        .fold((DVec2::MAX, DVec2::MIN), |(a, b), q| (a.min(*q), b.max(*q)));
    let ground = Below::of(scene, &pose, &all, from, to).tree();
    let round = |y: f64| (y * 1e3).round() / 1e3;
    let high = |q: &DVec2| super::along_ops::ground(&ground, q.x, q.y, None).map(round);
    Ok(places.iter().map(high).collect())
}

/// Says so if the ground is too uneven for it.
pub fn uneven(ch: &mut Changes, who: &str, at: DVec3, foot: &Footing, wide: f64) {
    let gap = foot.high - foot.low;
    if gap > 0.12 * wide.max(0.5) {
        ch.warnings.push(format!(
            "the ground below '{who}' rises by {gap:.2} m; it stands at its lowest place, {:.2}, and the rest of the \
             ground reaches up into it. `level`:[{{\"at\":[{:.1},{:.1}],\"radius\":{:.1}}}] in mesh.terrain makes it even",
            foot.low,
            at.x,
            at.z,
            wide * 0.75
        ));
    }
}

/// Stands nodes on others. `lift`: how far above them each is; without it, as high as it is now.
pub fn settle(
    scene: &mut Scene,
    cx: &Ctx,
    ids: &[String],
    on: &p::Names,
    lift: Option<f64>,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    /// Where it is, how far its origin is above its feet, and where these are about it.
    struct Feet {
        at: DVec3,
        own: f64,
        lo: DVec2,
        hi: DVec2,
        to_parent: DMat4,
    }
    let mut all = Vec::new();
    for id in ids {
        let below = subtree(scene, id);
        let mut names: Vec<&str> = below.iter().map(String::as_str).collect();
        names.extend(scene.nodes[id].parent.as_deref());
        let pose = poses(scene, cx, None, &names)?;
        let pose = pose.at(0);
        let at = pose.world[id].w_axis.truncate();
        let mut points = Vec::new();
        for n in &below {
            let mesh = scene.nodes[n].mesh.as_ref();
            if let Some(m) = mesh.and_then(|m| scene.meshes.get(m)) {
                let w = pose.world[n];
                let to = |q: &[f64; 3]| w.transform_point3(DVec3::from_array(*q));
                points.extend(m.mesh.positions.iter().map(to));
            }
        }
        points.retain(|v| v.is_finite());
        // It stands on the lowest twentieth of it: the foot of a tree, not its crown.
        let (low, high) = points
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v.y), b.max(v.y)));
        let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
        for v in points.iter().filter(|v| v.y <= low + 0.05 * (high - low)) {
            let q = DVec2::new(v.x - at.x, v.z - at.z);
            (lo, hi) = (lo.min(q), hi.max(q));
        }
        let mut own = at.y - low;
        if points.is_empty() {
            (own, lo, hi) = (0.0, DVec2::ZERO, DVec2::ZERO);
        }
        let parent = scene.nodes[id].parent.as_ref();
        let to_parent = parent.map_or(DMat4::IDENTITY, |p| pose.world[p].inverse());
        all.push(Feet {
            at,
            own,
            lo,
            hi,
            to_parent,
        });
    }
    let (mut from, mut to) = (DVec2::MAX, DVec2::MIN);
    for f in &all {
        let at = DVec2::new(f.at.x, f.at.z);
        (from, to) = (from.min(at + f.lo).min(at), to.max(at + f.hi).max(at));
    }
    let ground = surface(scene, cx, on, ids, from, to)?;
    for (id, f) in ids.iter().zip(&all) {
        let foot = footing(&ground, cx, on, id, f.at, DQuat::IDENTITY, f.lo, f.hi)?;
        uneven(ch, id, f.at, &foot, (f.hi - f.lo).max_element());
        let y = foot.low + f.own + lift.unwrap_or(f.at.y);
        let local = f.to_parent.transform_point3(DVec3::new(f.at.x, y, f.at.z));
        let mut node = (*scene.nodes[id]).clone();
        node.local.translation = super::super::finite3(cx, "on", local.to_array())?;
        scene.nodes.insert(id.clone(), Arc::new(node));
        if ids.len() == 1 {
            ch.notes.push(format!("{id}: stands at y {:.3}", foot.low));
        }
    }
    Ok(())
}
