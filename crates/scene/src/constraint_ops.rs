//! `constraint.rest` and `constraint.delete`, and the check that runs when a batch that
//! leaves constraints in the scene is committed.

use super::{finite, require, suggest, upsert_id, valid_id, Changes, Ctx};
use crate::constrain::{solve, SolveError};
use crate::model::{axes_str, Constraint, Kind, Scene};
use engine3d_protocol::{self as p, BoundsMode, ErrorCode, ErrorInfo, Op, TrackPath};
use std::sync::Arc;

pub(super) fn constraint_rest(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::ConstraintRest,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let existed = upsert_id(scene, cx, &o.id, Kind::Constraint)?;
    require(scene, cx, "node", &o.node, Kind::Node)?;
    require(scene, cx, "target", &o.target, Kind::Node)?;
    if o.slide == Some(true) && o.offset.is_some() {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "offset",
                "offset and slide cannot be combined",
            )
            .with_hint("With slide the node keeps its own X and Z; place it with node.update."));
    }
    let offset = o.offset.unwrap_or([0.0, 0.0]);
    for (i, v) in offset.iter().enumerate() {
        finite(cx, &format!("offset/{i}"), *v)?;
    }
    let gap = finite(cx, "gap", o.gap.unwrap_or(0.0))?;
    if gap < 0.0 {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            "gap",
            "gap must be zero or positive",
        ));
    }
    let c = Constraint::Rest {
        node: o.node.clone(),
        target: o.target.clone(),
        // +0.0 turns -0.0 into 0.0, so equal definitions hash equally.
        offset: offset.map(|v| v + 0.0),
        gap: gap + 0.0,
        slide: o.slide.unwrap_or(false),
        bounds: o.bounds.unwrap_or(BoundsMode::Auto),
    };
    scene.constraints.insert(o.id.clone(), Arc::new(c));
    if existed {
        ch.update(&o.id);
    } else {
        ch.create(&o.id);
    }
    Ok(())
}

pub(super) fn constraint_delete(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::ConstraintDelete,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    valid_id(cx, "id", &o.id)?;
    if scene.constraints.remove(&o.id).is_none() {
        let mut e = cx
            .err(
                ErrorCode::UnknownConstraint,
                "id",
                format!("no constraint named '{}'", o.id),
            )
            .with_id(&o.id)
            .with_hint("Inspect the scene: its constraints are listed under \"constraints\".");
        e.candidates = suggest(&o.id, scene.ids_of(Kind::Constraint));
        return Err(e);
    }
    ch.deleted.push(o.id.clone());
    Ok(())
}

/// Refuse to delete nodes a constraint names. `subtree` is every node being removed.
pub(super) fn check_delete(scene: &Scene, cx: &Ctx, subtree: &[String]) -> Result<(), ErrorInfo> {
    let mut blocking: Vec<&str> = Vec::new();
    let mut first = None;
    for id in subtree {
        for c in scene.constraints_naming(id) {
            if !blocking.contains(&c) {
                blocking.push(c);
                first.get_or_insert(id.as_str());
            }
        }
    }
    let Some(node) = first else { return Ok(()) };
    blocking.sort_unstable();
    let deletes: Vec<String> = blocking
        .iter()
        .map(|c| format!("{{\"op\":\"constraint.delete\",\"id\":\"{c}\"}}"))
        .collect();
    let mut e = cx
        .err(
            ErrorCode::InUse,
            "id",
            format!(
                "node '{node}' is used by constraint{} {}",
                if blocking.len() > 1 { "s" } else { "" },
                blocking
                    .iter()
                    .map(|c| format!("'{c}'"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
        .with_id(node)
        .with_hint(format!(
            "Delete the constraint first, in the same request: {}.",
            deletes.join(", ")
        ));
    e.constraints = blocking.iter().map(|s| (*s).to_owned()).collect();
    Err(e)
}

/// Run after every op of a batch is applied: the rest pose must solve, and edits that a
/// constraint hides get a `CONSTRAINT_MASKED` warning.
pub fn finish_batch(
    before: &Scene,
    after: &Scene,
    ops: &[Op],
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    if after.constraints.is_empty() {
        return Ok(());
    }
    if let Err(e) = solve(after, None) {
        return Err(blame(e, ops));
    }
    // One warning per driven node, in ID order.
    let mut driven: std::collections::BTreeMap<&str, ([bool; 3], Vec<&str>)> = Default::default();
    for (id, c) in &after.constraints {
        let d = driven.entry(c.follower()).or_default();
        for (a, w) in c.writes().iter().enumerate() {
            d.0[a] |= w;
        }
        d.1.push(id);
    }
    for (node, (axes, ids)) in driven {
        // A new node's first placement is not an edit of a driven value.
        let Some(old) = before.nodes.get(node) else {
            continue;
        };
        let new = &after.nodes[node];
        let changed =
            (0..3).any(|a| axes[a] && old.local.translation[a] != new.local.translation[a]);
        let key = (node.to_owned(), TrackPath::Translation);
        let was_driven = before.constraints.values().any(|c| c.follower() == node);
        let track = match (before.tracks.get(&key), after.tracks.get(&key)) {
            (_, None) => false,
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b) || !was_driven,
            (None, Some(_)) => true,
        };
        if !changed && !track {
            continue;
        }
        let what = if changed {
            "the edit changed its base translation, which is used again if the constraint is deleted"
        } else {
            "its translation track is kept but has no effect on those axes while the constraint holds"
        };
        ch.warnings.push(format!(
            "CONSTRAINT_MASKED: {node}.{} is driven by {}; {what}. To move it, resend the constraint (e.g. a new offset, or slide: true to drive only the height).",
            axes_str(axes),
            ids.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(())
}

/// Point a solve error at the latest op in the request that caused it.
pub fn blame(e: SolveError, ops: &[Op]) -> ErrorInfo {
    let mut info = e.info;
    let mut hit: Option<(usize, String)> = None;
    for (i, op) in ops.iter().enumerate().rev() {
        if let Op::ConstraintRest(o) = op {
            if info.constraints.contains(&o.id) {
                hit = Some((i, e.field.clone().unwrap_or_else(|| "id".into())));
                break;
            }
        }
        if let Some(f) = e.causes.iter().find_map(|(n, f)| touches(op, n, f)) {
            hit = Some((i, f));
            break;
        }
    }
    if let Some((i, field)) = hit {
        info.op_index = Some(i);
        info.path = Some(if field.is_empty() {
            format!("/ops/{i}")
        } else {
            format!("/ops/{i}/{field}")
        });
    }
    info
}

/// If `op` sets `field` of node `node`, the field to point at ("" for the whole op).
fn touches(op: &Op, node: &str, field: &str) -> Option<String> {
    let set = |given: bool| {
        Some(if given {
            field.to_owned()
        } else {
            String::new()
        })
    };
    match op {
        Op::NodeUpdate(o) if o.id == node => {
            let given = match field {
                "mesh" => o.mesh.is_some(),
                "parent" => o.parent.is_some(),
                "translation" => o.translation.is_some(),
                "scale" => o.scale.is_some(),
                _ => false,
            };
            if given || field != "parent" {
                set(given)
            } else {
                None
            }
        }
        Op::NodeCreate(o) if o.id == node => set(match field {
            "mesh" => o.mesh.is_some(),
            "parent" => o.parent.is_some(),
            "translation" => o.translation.is_some(),
            "scale" => o.scale.is_some(),
            _ => false,
        }),
        Op::TrackSet(o) if o.node == node && field != "parent" && field != "mesh" => {
            Some(String::new())
        }
        _ => None,
    }
}
