//! Trees and bushes.

use super::super::{new_id, Changes, Ctx};
use super::hair_ops::{blowing, MAX_KEPT, STRIDE};
use super::physics_ops::{frames_per_second, invalid, ranged, vector};
use super::positive;
use crate::model::{MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::tree::{grow, usual_height, Kind, Tree};
use engine3d_protocol::{self as p, ErrorInfo};
use glam::DVec3;

pub fn tree(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshTree,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let kind = match o.kind {
        p::TreeKind::Oak => Kind::Oak,
        p::TreeKind::Birch => Kind::Birch,
        p::TreeKind::Pine => Kind::Pine,
        p::TreeKind::Spruce => Kind::Spruce,
        p::TreeKind::Cypress => Kind::Cypress,
        p::TreeKind::Willow => Kind::Willow,
        p::TreeKind::Palm => Kind::Palm,
        p::TreeKind::Bush => Kind::Bush,
    };
    let height = positive(cx, "height", o.height.unwrap_or(usual_height(kind)), &o.id)?;
    if !(0.01..=1000.0).contains(&height) {
        let m = format!("height must be 0.01 to 1000 metres, got {height}");
        return Err(invalid(cx, "height", &o.id, m));
    }
    let detail = o.detail.unwrap_or(1.0);
    if !(0.05..=1.5).contains(&detail) {
        let m = format!("detail must be 0.05 to 1.5, got {detail}");
        return Err(invalid(cx, "detail", &o.id, m));
    }
    let color = |field: &str, c: Option<p::Vec3>| match c {
        None => Ok(None),
        Some(c) if c.iter().all(|v| (0.0..=1.0).contains(v)) => Ok(Some(DVec3::from_array(c))),
        Some(c) => {
            let m = format!("{field} must be three numbers from 0 to 1, got {c:?}");
            Err(invalid(cx, field, &o.id, m))
        }
    };
    let of = Tree {
        kind,
        height,
        seed: o.seed.unwrap_or(0).into(),
        leaves: ranged(cx, "leaves", o.leaves.unwrap_or(1.0), 1.0, &o.id)?,
        detail,
        leaf_color: color("leaf_color", o.leaf_color)?,
        bark_color: color("bark_color", o.bark_color)?,
    };
    let wind = match o.wind {
        Some(w) => vector(cx, "wind", w, 100.0)?,
        None => DVec3::ZERO,
    };
    let motion = blowing(cx, &o.id, o.wind.is_some(), o.from, o.to)?;
    let from = o.from.unwrap_or(0);
    let mut grown = grow(&of);
    if let Some(part) = o.only {
        grown.keep(part == p::TreePart::Leaves);
        if grown.mesh.faces.is_empty() {
            let m = "there are none: leaves is 0".to_owned();
            return Err(invalid(cx, "only", &o.id, m));
        }
    }
    let asset = if let Some(frames) = motion {
        let fps = frames_per_second(scene);
        let steps = (frames + STRIDE - 1) / STRIDE;
        if (steps + 1) as usize * grown.mesh.positions.len() > MAX_KEPT {
            let m = format!("over {MAX_KEPT} points over all frames");
            let hint = "Less detail or fewer frames.";
            return Err(invalid(cx, "to", &o.id, m).with_hint(hint));
        }
        let keys: Vec<(i64, Vec<[f32; 3]>)> = (0..=steps)
            .map(|k| {
                let f = (k * STRIDE).min(frames);
                let shape = grown.blown(wind, f as f64 / fps);
                let shape = shape.iter().map(|p| p.map(|v| v as f32)).collect();
                ((from + f) * TICKS_PER_FRAME, shape)
            })
            .collect();
        let mut mesh = grown.mesh;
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
            grown.mesh.positions = grown.blown(wind, 0.0);
        }
        MeshAsset::new(grown.mesh)
    };
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    Ok(())
}
