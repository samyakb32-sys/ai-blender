//! Hair, fur and grass.

use super::super::{new_id, require, Changes, Ctx};
use super::physics_ops::{frames_per_second, invalid, ranged, vector, warn_still};
use super::positive;
use crate::model::{Kind, MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::expr::{compile, Setting};
use engine3d_geometry::hair::{grow, Feather, Hair, OUTPUTS, VARS};
use engine3d_protocol::{self as p, ErrorInfo};
use glam::DVec3;
use std::collections::BTreeMap;

const MAX_STRANDS: u32 = 100_000;
/// Points of all strands together, before they get their thickness.
const MAX_POINTS: usize = 800_000;
/// Corners kept over all frames.
pub(super) const MAX_KEPT: usize = 30_000_000;
/// Frames between two shapes that sway.
pub(super) const STRIDE: i64 = 3;

pub fn hair(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshHair,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "source", &o.source, Kind::Mesh)?;
    let worn = format!("{}_mat", o.id);
    if o.feathers.is_some() {
        new_id(scene, cx, &worn)?;
        if o.blades.is_some() {
            let m = "blades are for grass: leave them out with feathers";
            return Err(invalid(cx, "blades", &o.id, m));
        }
    }
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    if !(1..=MAX_STRANDS).contains(&o.count) {
        return Err(bad(
            "count",
            format!("must be 1 to {MAX_STRANDS}, got {}", o.count),
        ));
    }
    let share =
        |field: &str, v: Option<f64>, or: f64| ranged(cx, field, v.unwrap_or(or), 1.0, &o.id);
    let turns = ranged(cx, "turns", o.turns.unwrap_or(3.0), 50.0, &o.id)?;
    let curl = ranged(cx, "curl", o.curl.unwrap_or(0.0), 1e6, &o.id)?;
    // Curls are not smooth with fewer.
    let least = if curl > 0.0 {
        (turns * 5.0).ceil().clamp(6.0, 32.0) as u32
    } else {
        if o.feathers == Some(p::FeatherKind::Round) {
            4
        } else {
            6
        }
    };
    let segments = o.segments.unwrap_or(least);
    if !(2..=32).contains(&segments) {
        return Err(bad("segments", format!("must be 2 to 32, got {segments}")));
    }
    let points = o.count as usize * (segments as usize + 1);
    if points > MAX_POINTS {
        let m = format!(
            "{} strands of {segments} segments are {points} points, over {MAX_POINTS}",
            o.count
        );
        return Err(bad("count", m).with_hint("Fewer, thicker strands (radius) look as full."));
    }

    let lets = BTreeMap::new();
    let setting = Setting {
        lets: &lets,
        vars: &VARS,
        seed: o.seed.unwrap_or(0).into(),
        reach: None,
    };
    let text =
        |f: &Option<p::Formula>, or: &str| f.as_ref().map_or(or.to_owned(), p::Formula::text);
    let formulas = [
        o.length.text(),
        text(&o.density, "1"),
        text(
            &o.comb,
            if o.feathers == Some(p::FeatherKind::Round) {
                "vec3(0, -3, -0.5)"
            } else {
                "0"
            },
        ),
        text(
            &o.color,
            "mix(#4a2f1b, #a57c52, along) * (0.7 + 0.5 * strand)",
        ),
    ];
    let asked: Vec<(&str, &str, bool)> = OUTPUTS
        .iter()
        .zip(&formulas)
        .map(|((n, wide), f)| (*n, f.as_str(), *wide))
        .collect();
    let program = compile(&setting, &asked).map_err(|f| bad(&f.place, f.message))?;
    let source = &scene.meshes[&o.source];
    let b = source.local_bounds;
    let size = if b.is_empty() {
        1.0
    } else {
        (b.max - b.min).max_element()
    };
    if let Some(v) = program.constant(0) {
        if !(v.x > 0.0 && v.x <= size * 1e3) {
            return Err(bad(
                "length",
                format!(
                    "must be more than 0 and not over a thousand times the mesh, got {}",
                    v.x
                ),
            ));
        }
    }
    let radius = match o.radius {
        Some(r) => positive(cx, "radius", r, &o.id)?,
        None => program.constant(0).map_or(size * 0.001, |v| v.x / 150.0),
    };
    let blades = o.blades == Some(true);
    let fine = o.feathers.is_none();
    let of = Hair {
        count: o.count as usize,
        segments: segments as usize,
        radius,
        tip: if blades { 0.05 } else { 0.25 },
        flat: if blades { 0.12 } else { 1.0 },
        droop: share("droop", o.droop, if fine { 0.2 } else { 0.0 })?,
        down: DVec3::NEG_Y,
        vary: share("vary", o.vary, if fine { 0.3 } else { 0.15 })? * 0.999,
        frizz: share("frizz", o.frizz, if fine { 0.1 } else { 0.02 })?,
        curl: (curl, turns),
        clump: (
            share("clump", o.clump, 0.0)?,
            o.clumps.unwrap_or(o.count / 40).clamp(1, 5000) as usize,
        ),
        feather: o.feathers.map(|k| {
            let (kind, share) = match k {
                p::FeatherKind::Round => (Feather::Round, 0.30),
                p::FeatherKind::Long => (Feather::Long, 0.09),
            };
            (kind, if o.radius.is_some() { 0.0 } else { share })
        }),
        seed: o.seed.unwrap_or(0).into(),
    };
    let wind = match o.wind {
        Some(w) => vector(cx, "wind", w, 100.0)?,
        None => DVec3::ZERO,
    };
    let motion = blowing(cx, &o.id, o.wind.is_some(), o.from, o.to)?;
    let from = o.from.unwrap_or(0);
    let Some(strands) = grow(&source.mesh, &of, &program) else {
        return Err(bad("source", format!("mesh '{}' has no surface", o.source)));
    };
    if strands.count() == 0 {
        let m = "no strand grows: density or length is 0 nearly everywhere".to_owned();
        return Err(bad(
            if o.density.is_some() {
                "density"
            } else {
                "length"
            },
            m,
        ));
    }
    if fine && strands.count() < of.count {
        ch.warnings.push(format!(
            "mesh.hair '{}': only {} of {} strands found a place where density lets them grow",
            o.id,
            strands.count(),
            of.count
        ));
    }
    let mut mesh = strands.mesh();
    let limit = |p: &[f64; 3]| p.iter().all(|v| v.abs() < 1e9);
    if !mesh.positions.iter().all(limit) {
        return Err(bad("length", "strands reach beyond 1e9 m".to_owned()));
    }
    let asset = if let Some(frames) = motion {
        let fps = frames_per_second(scene);
        let steps = (frames + STRIDE - 1) / STRIDE;
        if (steps + 1) as usize * mesh.positions.len() > MAX_KEPT {
            let m = format!("over {MAX_KEPT} points over all frames");
            return Err(bad("to", m).with_hint("Fewer strands, segments or frames."));
        }
        let mut keys = Vec::new();
        for k in 0..=steps {
            let f = (k * STRIDE).min(frames);
            let shape = strands.skin(&strands.blown(wind, f as f64 / fps));
            let shape: Vec<[f32; 3]> = shape.iter().map(|p| p.map(|v| v as f32)).collect();
            keys.push(((from + f) * TICKS_PER_FRAME, shape));
        }
        mesh.positions = keys[0].1.iter().map(|p| p.map(f64::from)).collect();
        MeshAsset::moving(
            mesh,
            Moves {
                keys,
                skins: Vec::new(),
            },
        )
    } else {
        if o.wind.is_some() {
            mesh.positions = strands.skin(&strands.blown(wind, 0.0));
        }
        MeshAsset::new(mesh)
    };
    warn_still(scene, &o.id, &o.source, ch);
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    if !fine {
        ch.notes.push(format!(
            "mesh.hair '{}': {} feathers; wear them with {{\"op\":\"node.create\",\"id\":\"..\",\"mesh\":\"{}\",\"material\":\"{worn}\"}}",
            o.id,
            strands.count(),
            o.id
        ));
        super::person_ops::feather_material(scene, &worn, ch);
    }
    Ok(())
}

/// How many frames something sways in the wind; `None` for what stands still.
pub(super) fn blowing(
    cx: &Ctx,
    id: &str,
    wind: bool,
    from: Option<i64>,
    to: Option<i64>,
) -> Result<Option<i64>, ErrorInfo> {
    let bad = |field: &str, m: String| invalid(cx, field, id, m);
    let start = from;
    let from = start.unwrap_or(0);
    match (wind, to) {
        (false, None) if start.is_none() => Ok(None),
        (true, Some(to)) => {
            let frames = to
                .checked_sub(from)
                .filter(|f| (1..=3000).contains(f) && from.unsigned_abs() <= 1_000_000);
            let Some(frames) = frames else {
                let m = format!("to must be 1 to 3000 frames after from ({from}), got {to}");
                return Err(bad("to", m));
            };
            Ok(Some(frames))
        }
        (true, None) => Ok(None),
        (false, _) => {
            let m = "from and to are for wind: name it too".to_owned();
            Err(bad("wind", m))
        }
    }
}
