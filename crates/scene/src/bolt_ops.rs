//! Lightning: a forked channel that glows, its light, and the flashes of a strike.

use super::super::{apply_op, finite3, new_id, Changes, Ctx};
use super::physics_ops::{invalid, ranged};
use super::positive;
use crate::model::{MeshAsset, Scene};
use engine3d_geometry::noise::random;
use engine3d_geometry::sweep::tube;
use engine3d_geometry::Mesh;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, Op};
use glam::DVec3;
use serde_json::{json, Value};

/// Most strikes of one bolt.
const MAX_STRIKES: usize = 50;
/// How bright it is, and how many frames after it struck: lightning flashes several times.
const FLASHES: [(i64, f64); 8] = [
    (0, 1.0),
    (1, 0.45),
    (2, 0.12),
    (3, 0.8),
    (5, 0.15),
    (7, 0.5),
    (9, 0.1),
    (11, 0.0),
];

/// Numbers from -1 to 1, one after the other.
struct Dice(u64, i64);

impl Dice {
    fn roll(&mut self) -> f64 {
        self.1 += 1;
        random([self.1, 5, 11], self.0) * 2.0 - 1.0
    }

    fn way(&mut self) -> DVec3 {
        DVec3::new(self.roll(), self.roll(), self.roll())
    }
}

/// From `a` to `b` in corners: every half is pushed aside by a share of its length.
fn channel(dice: &mut Dice, a: DVec3, b: DVec3, jag: f64, rounds: u32) -> Vec<DVec3> {
    let mut all = vec![a, b];
    for _ in 0..rounds {
        let mut finer = Vec::with_capacity(all.len() * 2);
        for w in all.windows(2) {
            let along = w[1] - w[0];
            let aside = dice.way().reject_from(along.normalize_or(DVec3::Y));
            finer.push(w[0]);
            finer.push((w[0] + w[1]) / 2.0 + aside * along.length() * jag * 0.45);
        }
        finer.push(b);
        all = finer;
    }
    all
}

/// Adds a channel that gets thinner from `thick` to `thin`.
fn add(mesh: &mut Mesh, path: &[DVec3], [thick, thin]: [f64; 2], tag: &str) {
    let n = path.len().max(2) - 1;
    let points: Vec<[f64; 3]> = path.iter().map(|p| p.to_array()).collect();
    let radii: Vec<f64> = (0..path.len())
        .map(|i| thick + (thin - thick) * i as f64 / n as f64)
        .collect();
    let Ok(t) = tube(&points, &radii, false, 1, 6, false) else {
        return;
    };
    let first = mesh.positions.len() as u32;
    mesh.positions.extend(t.mesh.positions);
    mesh.faces.extend(t.mesh.faces.into_iter().map(|mut f| {
        f.indices.iter_mut().for_each(|i| *i += first);
        f.tag = Some(tag.to_owned());
        f
    }));
}

pub fn lightning_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::LightningCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let a = DVec3::from_array(finite3(cx, "from", o.from)?);
    let b = DVec3::from_array(finite3(cx, "to", o.to)?);
    let length = a.distance(b);
    if !(1e-3..=1e5).contains(&length) {
        let text = format!("from and to are {length} m apart; 0.001 to 100000 works");
        return Err(invalid(cx, "to", &o.id, text));
    }
    let jag = ranged(cx, "jag", o.jag.unwrap_or(0.5), 1.0, &o.id)?;
    let forks = o.forks.unwrap_or(9);
    if forks > 60 {
        let text = format!("at most 60 forks, got {forks}");
        return Err(invalid(cx, "forks", &o.id, text));
    }
    let radius = match o.radius {
        Some(r) => positive(cx, "radius", r, &o.id)?,
        None => length * 0.0016,
    };
    let lumens = o.lumens.unwrap_or(150.0 * length * length);
    let lumens = ranged(cx, "lumens", lumens, 1e15, &o.id)?;
    let color = finite3(cx, "color", o.color.unwrap_or([0.55, 0.68, 1.0]))?;
    if color.iter().any(|c| *c < 0.0) {
        return Err(invalid(cx, "color", &o.id, "must not be below 0"));
    }
    let strikes = o.strikes.as_deref().unwrap_or_default();
    let last = FLASHES[FLASHES.len() - 1].0;
    if strikes.len() > MAX_STRIKES || strikes.windows(2).any(|w| w[1] - w[0] <= last) {
        let text = format!("give up to {MAX_STRIKES} frames, rising, more than {last} apart");
        return Err(invalid(cx, "strikes", &o.id, text));
    }
    if strikes.first().is_some_and(|f| *f < 1) {
        return Err(invalid(cx, "strikes", &o.id, "starts at frame 1"));
    }

    let mut dice = Dice(u64::from(o.seed.unwrap_or(0)), 0);
    let mut mesh = Mesh::default();
    let main = channel(&mut dice, DVec3::ZERO, b - a, jag, 7);
    add(&mut mesh, &main, [radius, radius * 0.7], "main");
    let down = (b - a) / length;
    for k in 0..forks {
        // Spread over its length, each on its way down and out.
        let at = (f64::from(k) + 0.5 + 0.4 * dice.roll()) / f64::from(forks) * 0.75 + 0.08;
        let start = main[(at * 127.0) as usize];
        let reach = length * (1.0 - at) * (0.3 + 0.16 * dice.roll());
        let way = (down + dice.way().reject_from(down).normalize_or_zero() * 0.9).normalize();
        let path = channel(&mut dice, start, start + way * reach, jag, 5);
        add(&mut mesh, &path, [radius * 0.5, radius * 0.12], "fork");
        for s in [10usize, 19] {
            let out = (way + dice.way() * 0.9).normalize_or(way);
            let small = channel(&mut dice, path[s], path[s] + out * reach * 0.35, jag, 4);
            add(&mut mesh, &small, [radius * 0.25, radius * 0.08], "fork");
        }
    }
    let (mesh_id, mat) = (format!("{}_mesh", o.id), format!("{}_mat", o.id));
    let lamps: Vec<String> = (1..=3).map(|k| format!("{}_light_{k}", o.id)).collect();
    for id in [&mesh_id, &mat].into_iter().chain(&lamps) {
        new_id(scene, cx, id)?;
    }
    scene.meshes.insert(mesh_id.clone(), MeshAsset::new(mesh));
    ch.create_quietly(&mesh_id);

    // The channel shows nearly white with its colour round it, as on photographs.
    let glow = o.glow.unwrap_or(1.0);
    let glow = ranged(cx, "glow", glow, 1e6, &o.id)?;
    let core = color.map(|c| (0.35 + 0.65 * c) * 40.0 * glow);
    let mut ops: Vec<Value> = vec![
        json!({"op": "material.create", "id": mat, "base_color": [0, 0, 0, 1], "roughness": 1,
            "emissive": core}),
        json!({"op": "node.create", "id": o.id, "mesh": mesh_id, "material": mat,
            "translation": a.to_array()}),
    ];
    for (k, id) in lamps.iter().enumerate() {
        let at = a + main[16 + 48 * k];
        ops.push(
            json!({"op": "light.point", "id": id, "position": at.to_array(),
            "lumens": lumens / 3.0, "color": color, "radius": length * 0.03}),
        );
    }
    if !strikes.is_empty() {
        let keys = |of: &dyn Fn(f64) -> Value| -> Vec<Value> {
            let first = std::iter::once(json!([0, of(0.0)]));
            let all = strikes
                .iter()
                .flat_map(|f| FLASHES.map(|(d, v)| json!([f + d, of(v)])));
            first.chain(all).collect()
        };
        let size = |v: f64| {
            let s = if v > 0.0 { 1.0 } else { 1e-4 };
            json!([s, s, s])
        };
        ops.push(json!({"op": "track.set", "node": o.id, "path": "scale",
            "interpolation": "step", "keys": keys(&size)}));
        ops.push(
            json!({"op": "value.animate", "id": mat, "interpolation": "step",
            "keys": {"emissive": keys(&|v| json!(core.map(|c| c * v)))}}),
        );
        for id in &lamps {
            ops.push(
                json!({"op": "value.animate", "id": id, "interpolation": "step",
                "keys": {"lumens": keys(&|v| json!(lumens / 3.0 * v))}}),
            );
        }
    }
    for op in ops {
        let op: Op = serde_json::from_value(op)
            .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e.to_string()))?;
        apply_op(scene, &op, cx.index, ch)?;
    }
    Ok(())
}
