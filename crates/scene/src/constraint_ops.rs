//! The constraint ops (`constraint.rest`, `.align`, `.offset`, `.attach`, `.inside`,
//! `.mirror`, `.look_at`, `.upright`, `.yaw`, `.frame`, `.delete`), and the check that runs when a batch that
//! leaves constraints in the scene is committed.

use super::{finite, require, suggest, upsert_id, valid_id, Changes, Ctx};
use crate::constrain::{solve, SolveError};
use crate::model::{axes_str, Constraint, Follower, Kind, Light, Rule, Scene};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, Op, TrackPath};
use std::sync::Arc;

/// The ID of the constraint an op creates or replaces, if it is a constraint op.
pub(super) fn constraint_op_id(op: &Op) -> Option<&str> {
    Some(match op {
        Op::ConstraintRest(o) => &o.id,
        Op::ConstraintAlign(o) => &o.id,
        Op::ConstraintOffset(o) => &o.id,
        Op::ConstraintAttach(o) => &o.id,
        Op::ConstraintInside(o) => &o.id,
        Op::ConstraintMirror(o) => &o.id,
        Op::ConstraintLookAt(o) => &o.id,
        Op::ConstraintUpright(o) => &o.id,
        Op::ConstraintYaw(o) => &o.id,
        Op::ConstraintReach(o) => &o.id,
        Op::ConstraintFrame(o) => &o.id,
        Op::ConstraintLine(o) => &o.id,
        Op::ConstraintCircle(o) => &o.id,
        _ => return None,
    })
}

/// `+0.0` turns `-0.0` into `0.0`, so equal definitions hash equally.
fn num(cx: &Ctx, field: &str, v: f64) -> Result<f64, ErrorInfo> {
    Ok(finite(cx, field, v)? + 0.0)
}

fn vec3(cx: &Ctx, field: &str, v: [f64; 3]) -> Result<[f64; 3], ErrorInfo> {
    let mut out = [0.0; 3];
    for i in 0..3 {
        out[i] = num(cx, &format!("{field}/{i}"), v[i])?;
    }
    Ok(out)
}

/// A direction: finite and not (nearly) zero.
fn direction(cx: &Ctx, field: &str, v: [f64; 3]) -> Result<[f64; 3], ErrorInfo> {
    let v = vec3(cx, field, v)?;
    if v.iter().map(|x| x * x).sum::<f64>().sqrt() < 1e-9 {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            field,
            format!("{field} must be a nonzero direction"),
        ));
    }
    Ok(v)
}

fn non_negative(cx: &Ctx, field: &str, v: Option<f64>) -> Result<f64, ErrorInfo> {
    let v = num(cx, field, v.unwrap_or(0.0))?;
    if v < 0.0 {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            field,
            format!("{field} must be zero or positive"),
        ));
    }
    Ok(v)
}

/// Apply any constraint-creating op: validate it and create or replace the definition.
pub(super) fn constraint_op(
    scene: &mut Scene,
    cx: &Ctx,
    op: &Op,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let mut on = Follower::Node;
    let mut grouped = false;
    let (id, node, target, rule) = match op {
        Op::ConstraintLine(o) => {
            members(scene, cx, &o.nodes)?;
            grouped = true;
            let rule = Rule::Line {
                nodes: o.nodes.clone(),
                axis: o.axis.unwrap_or_default(),
                gap: non_negative(cx, "gap", o.gap)?,
                bounds: o.bounds.unwrap_or_default(),
            };
            (&o.id, &o.nodes[0], &o.target, rule)
        }
        Op::ConstraintCircle(o) => {
            members(scene, cx, &o.nodes)?;
            grouped = true;
            let radius = num(cx, "radius", o.radius)?;
            if radius <= 0.0 {
                return Err(cx.err(
                    ErrorCode::InvalidValue,
                    "radius",
                    "radius must be positive (metres from the target's origin)",
                ));
            }
            let rule = Rule::Circle {
                nodes: o.nodes.clone(),
                radius,
                // One stored form per ring: 370 and 10 are the same start.
                start_deg: turn_deg(num(cx, "start_deg", o.start_deg.unwrap_or(0.0))?),
            };
            (&o.id, &o.nodes[0], &o.target, rule)
        }
        Op::ConstraintRest(o) => {
            if o.slide == Some(true) && o.offset.is_some() {
                return Err(cx
                    .err(
                        ErrorCode::InvalidValue,
                        "offset",
                        "offset and slide cannot be combined",
                    )
                    .with_hint(
                        "With slide the node keeps its own X and Z; place it with node.update.",
                    ));
            }
            let offset = o.offset.unwrap_or([0.0, 0.0]);
            let rule = Rule::Rest {
                offset: [
                    num(cx, "offset/0", offset[0])?,
                    num(cx, "offset/1", offset[1])?,
                ],
                gap: non_negative(cx, "gap", o.gap)?,
                slide: o.slide.unwrap_or(false),
                bounds: o.bounds.unwrap_or_default(),
            };
            (&o.id, &o.node, &o.target, rule)
        }
        Op::ConstraintAlign(o) => {
            let face = o.face.unwrap_or_default();
            let rule = Rule::Align {
                axis: o.axis,
                face,
                to: o.to.unwrap_or(face),
                offset: num(cx, "offset", o.offset.unwrap_or(0.0))?,
                bounds: o.bounds.unwrap_or_default(),
            };
            (&o.id, &o.node, &o.target, rule)
        }
        Op::ConstraintOffset(o) => {
            let rule = Rule::Offset {
                offset: vec3(cx, "offset", o.offset)?,
            };
            (&o.id, &o.node, &o.target, rule)
        }
        Op::ConstraintAttach(o) => {
            let rule = Rule::Attach {
                point: vec3(cx, "point", o.point.unwrap_or([0.0; 3]))?,
            };
            (&o.id, &o.node, &o.target, rule)
        }
        Op::ConstraintInside(o) => {
            let rule = Rule::Inside {
                margin: non_negative(cx, "margin", o.margin)?,
                bounds: o.bounds.unwrap_or_default(),
            };
            (&o.id, &o.node, &o.target, rule)
        }
        Op::ConstraintMirror(o) => {
            let rule = Rule::Mirror {
                axis: o.axis.unwrap_or_default(),
                plane: num(cx, "plane", o.plane.unwrap_or(0.0))?,
            };
            (&o.id, &o.node, &o.target, rule)
        }
        Op::ConstraintLookAt(o) => {
            let given: Vec<(&str, &String, Follower)> = [
                ("camera", &o.camera, Follower::Camera),
                ("node", &o.node, Follower::Node),
                ("light", &o.light, Follower::Light),
            ]
            .into_iter()
            .filter_map(|(f, v, k)| v.as_ref().map(|v| (f, v, k)))
            .collect();
            let (_, follower, kind) = match given.as_slice() {
                [] => {
                    return Err(cx
                        .err(
                            ErrorCode::InvalidValue,
                            "node",
                            "constraint.look_at needs what to turn: node, camera or light",
                        )
                        .with_id(&o.id))
                }
                [one] => *one,
                [_, (second, ..), ..] => {
                    return Err(cx
                        .err(
                            ErrorCode::InvalidValue,
                            second,
                            "give one of camera, node or light; each look_at turns one thing",
                        )
                        .with_id(&o.id))
                }
            };
            on = kind;
            let rule = Rule::LookAt {
                up: direction(cx, "up", o.up.unwrap_or([0.0, 1.0, 0.0]))?,
            };
            (&o.id, follower, &o.target, rule)
        }
        Op::ConstraintFrame(o) => {
            on = Follower::Camera;
            let dir = direction(cx, "direction", o.direction.unwrap_or([0.0, 0.5, 1.0]))?;
            let up = direction(cx, "up", o.up.unwrap_or([0.0, 1.0, 0.0]))?;
            if crate::framing::basis(glam::DVec3::from_array(dir), glam::DVec3::from_array(up))
                .is_err()
            {
                return Err(cx
                    .err(ErrorCode::InvalidValue, "up", "up is parallel to direction")
                    .with_id(&o.id)
                    .with_hint("Pick an up vector that is not parallel to direction, e.g. [0,0,-1] for a top view."));
            }
            let margin = num(cx, "margin", o.margin.unwrap_or(0.15))?;
            if !(0.0..=4.0).contains(&margin) {
                return Err(cx.err(
                    ErrorCode::InvalidValue,
                    "margin",
                    "margin is a padding fraction within 0..4, e.g. 0.1 for 10%",
                ));
            }
            let aspect = num(cx, "aspect", o.aspect.unwrap_or(1.0))?;
            if !(0.05..=20.0).contains(&aspect) {
                return Err(cx.err(
                    ErrorCode::InvalidValue,
                    "aspect",
                    "aspect (width / height) must be within 0.05..20",
                ));
            }
            let rule = Rule::Frame {
                direction: dir,
                up,
                margin,
                aspect,
                bounds: o.bounds.unwrap_or_default(),
            };
            (&o.id, &o.camera, &o.target, rule)
        }
        Op::ConstraintUpright(o) => {
            let rule = Rule::Upright {
                normal: direction(cx, "normal", o.normal.unwrap_or([0.0, 1.0, 0.0]))?,
            };
            (&o.id, &o.node, &o.target, rule)
        }
        Op::ConstraintYaw(o) => (&o.id, &o.node, &o.target, Rule::Yaw),
        Op::ConstraintReach(o) => {
            require(scene, cx, "node", &o.node, Kind::Node)?;
            let rule = Rule::Reach {
                chain: chain_above(scene, cx, &o.node, o.bones.unwrap_or(2))?,
                bend: o.bend.map(|b| direction(cx, "bend", b)).transpose()?,
                turn: o.turn.unwrap_or(false),
            };
            (&o.id, &o.node, &o.target, rule)
        }
        _ => unreachable!("constraint_op called with {}", op.name()),
    };
    let existed = upsert_id(scene, cx, id, Kind::Constraint)?;
    let kind = match on {
        Follower::Node => Kind::Node,
        Follower::Camera => Kind::Camera,
        Follower::Light => Kind::Light,
    };
    if !grouped {
        require(scene, cx, on.field(), node, kind)?;
    }
    if on == Follower::Light {
        not_aimable(scene, cx, node)?;
    }
    require(scene, cx, "target", target, Kind::Node)?;
    let c = Constraint {
        node: node.clone(),
        on,
        target: target.clone(),
        rule,
    };
    scene.constraints.insert(id.clone(), Arc::new(c));
    if existed {
        ch.update(id);
    } else {
        ch.create(id);
    }
    Ok(())
}

/// The `bones` nodes above `node`, top first.
fn chain_above(scene: &Scene, cx: &Ctx, node: &str, bones: u32) -> Result<Vec<String>, ErrorInfo> {
    if !(1..=64).contains(&bones) {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            "bones",
            "bones must be within 1..64",
        ));
    }
    let mut chain = Vec::new();
    let mut at = node;
    while chain.len() < bones as usize {
        let Some(up) = scene.nodes[at].parent.as_deref() else {
            let found = chain.len();
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    "bones",
                    format!("'{node}' has {found} node(s) above it, but {bones} bones were asked for"),
                )
                .with_id(node)
                .with_hint("The joints of a limb are nodes, each the child of the one before (hip, knee, foot). Parent them so, or give a smaller bones."));
        };
        chain.push(up.to_owned());
        at = up;
    }
    chain.reverse();
    Ok(chain)
}

/// The members of a `line` or `circle`: two or more distinct existing nodes.
fn members(scene: &Scene, cx: &Ctx, nodes: &[String]) -> Result<(), ErrorInfo> {
    if nodes.len() < 2 {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "nodes",
                format!(
                    "a row or ring needs at least two nodes, got {}",
                    nodes.len()
                ),
            )
            .with_hint("Place a single node with constraint.align or constraint.offset."));
    }
    for (i, n) in nodes.iter().enumerate() {
        require(scene, cx, &format!("nodes/{i}"), n, Kind::Node)?;
        if let Some(j) = nodes[..i].iter().position(|m| m == n) {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    &format!("nodes/{i}"),
                    format!("'{n}' is listed twice (nodes/{j} and nodes/{i})"),
                )
                .with_id(n)
                .with_hint("List each member once."));
        }
    }
    Ok(())
}

/// Only spot and area lights can be aimed.
fn not_aimable(scene: &Scene, cx: &Ctx, id: &str) -> Result<(), ErrorInfo> {
    let what = match scene.lights[id].as_ref() {
        Light::Spot { .. } | Light::Area { .. } => return Ok(()),
        Light::Point { .. } => "a point light shines every way",
        Light::Directional { .. } => "a directional light has no position to aim from",
    };
    Err(cx
        .err(
            ErrorCode::WrongKind,
            "light",
            format!("'{id}' cannot be aimed: {what}"),
        )
        .with_id(id)
        .with_hint("Aim a spot light (light.spot) or an area light (light.area) instead."))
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
    ch.delete(&o.id);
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
                "{} '{node}' is used by constraint{} {}",
                scene.kind_of(node).map_or("node", |k| k.name()),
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
    let pose = solve(after, None).map_err(|e| blame(e, ops, after))?;
    crate::constrain::solve_views(after, &pose).map_err(|e| blame(e, ops, after))?;
    masked_views(before, after, ch);
    ch.warnings
        .extend(crate::constrain::out_of_reach(after, &pose));
    // One warning per driven node, in ID order.
    let mut driven: std::collections::BTreeMap<&str, ([bool; 3], Vec<&str>)> = Default::default();
    masked_rotations(before, after, ch);
    for (id, c) in after
        .constraints
        .iter()
        .filter(|(_, c)| c.writes() != [false; 3])
    {
        for f in c.followers() {
            let d = driven.entry(f).or_default();
            for (a, w) in c.writes().iter().enumerate() {
                d.0[a] |= w;
            }
            d.1.push(id);
        }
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
        let was_driven = before
            .constraints
            .values()
            .any(|c| c.followers().contains(&node) && c.writes() != [false; 3]);
        let track = match (before.tracks.get(&key), after.tracks.get(&key)) {
            (_, None) => false,
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b) || !was_driven,
            (None, Some(_)) => true,
        };
        if !changed && !track {
            continue;
        }
        let clamp_only = ids
            .iter()
            .all(|c| matches!(after.constraints[*c].rule, Rule::Inside { .. }));
        if clamp_only {
            // The base still places the node; say so only when it was pushed back in.
            let base = new.local.translation;
            let solved = pose.local[node].translation;
            let pushed: Vec<bool> = (0..3)
                .map(|a| (base[a] - solved[a]).abs() > crate::constrain::EPS)
                .collect();
            if changed && pushed.iter().any(|p| *p) {
                ch.warnings.push(format!(
                    "CONSTRAINT_MASKED: {node} was clamped by {} to stay inside its target ({} moved back); its base translation is kept and still applies while it fits.",
                    ids.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(", "),
                    axes_str([pushed[0], pushed[1], pushed[2]])
                ));
            }
            continue;
        }
        let what = if changed {
            "the edit changed its base translation, which is used again if the constraint is deleted"
        } else {
            "its translation track is kept but has no effect on those axes while the constraint holds"
        };
        ch.warnings.push(format!(
            "CONSTRAINT_MASKED: {node}.{} is driven by {}; {what}. To move it, resend the constraint with new values (e.g. an offset), or delete it.",
            axes_str(axes),
            ids.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(())
}

/// Warn when an edit sets the rotation of a node whose whole rotation is driven (`look_at`,
/// or `upright` with `yaw`). With one of those alone the authored rotation still supplies
/// the other part, so editing it is not masked.
fn masked_rotations(before: &Scene, after: &Scene, ch: &mut Changes) {
    let mut turned: std::collections::BTreeMap<&str, ([bool; 2], Vec<&str>)> = Default::default();
    for (id, c) in &after.constraints {
        let t = c.turns();
        if t != [false, false] {
            for f in c.followers() {
                let d = turned.entry(f).or_default();
                d.0 = [d.0[0] || t[0], d.0[1] || t[1]];
                d.1.push(id);
            }
        }
    }
    let fully = |s: &Scene, node: &str| {
        let mut t = [false; 2];
        for c in s
            .constraints
            .values()
            .filter(|c| c.followers().contains(&node))
        {
            t = [t[0] || c.turns()[0], t[1] || c.turns()[1]];
        }
        t == [true, true]
    };
    for (node, (t, ids)) in turned {
        let Some(old) = before.nodes.get(node) else {
            continue;
        };
        if t != [true, true] {
            continue;
        }
        let changed = old.local.rotation != after.nodes[node].local.rotation;
        let key = (node.to_owned(), TrackPath::Rotation);
        let track = match (before.tracks.get(&key), after.tracks.get(&key)) {
            (_, None) => false,
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b) || !fully(before, node),
            (None, Some(_)) => true,
        };
        if !changed && !track {
            continue;
        }
        let what = if changed {
            "the edit changed its base rotation, which is used again if the constraint is deleted"
        } else {
            "its rotation track is kept but has no effect while the constraint holds"
        };
        ch.warnings.push(format!(
            "CONSTRAINT_MASKED: {node}.rotation is driven by {}; {what}. To turn it, move the target or resend the constraint (e.g. a new up), or delete it.",
            ids.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(", ")
        ));
    }
}

/// Warn when an edit sets a part of a camera or spot light that a constraint drives.
fn masked_views(before: &Scene, after: &Scene, ch: &mut Changes) {
    for (cid, c) in after.constraints.iter().filter(|(_, c)| !c.on_node()) {
        let id = c.node.as_str();
        let (what, changed) = match (c.on, &c.rule) {
            (Follower::Camera, rule) => {
                let (Some(a), Some(b)) = (before.cameras.get(id), after.cameras.get(id)) else {
                    continue;
                };
                if matches!(rule, Rule::Frame { .. }) {
                    ("eye and target", a.eye != b.eye || a.target != b.target)
                } else {
                    ("target", a.target != b.target)
                }
            }
            _ => {
                let (Some(a), Some(b)) = (before.lights.get(id), after.lights.get(id)) else {
                    continue;
                };
                ("direction", a.aim().map(|s| s.1) != b.aim().map(|s| s.1))
            }
        };
        if changed {
            ch.warnings.push(format!(
                "CONSTRAINT_MASKED: {} '{id}' has its {what} driven by '{cid}'; the edit changed the base value, which is used again if the constraint is deleted.",
                c.on.field()
            ));
        }
    }
}

/// Point a solve error at the latest op in the request that caused it.
pub fn blame(e: SolveError, ops: &[Op], scene: &Scene) -> ErrorInfo {
    let mut info = e.info;
    let mut hit: Option<(usize, String)> = None;
    for (i, op) in ops.iter().enumerate().rev() {
        if let Some(cid) = constraint_op_id(op) {
            if info.constraints.iter().any(|c| c == cid) {
                let own = e
                    .fields
                    .iter()
                    .find(|(c, _)| c == cid)
                    .map(|(_, f)| f.clone());
                hit = Some((
                    i,
                    own.or_else(|| e.field.clone())
                        .unwrap_or_else(|| "id".into()),
                ));
                break;
            }
        }
        if let Some(f) = e.causes.iter().find_map(|(n, f)| touches(op, n, f)) {
            hit = Some((i, f));
            break;
        }
    }
    if hit.is_none() {
        hit = nearest_edit(&info.constraints, ops, scene);
    }
    // Deleting a rule can break another that relied on it, which no longer names it.
    if hit.is_none() {
        hit = ops
            .iter()
            .rposition(|op| matches!(op, Op::ConstraintDelete(_)))
            .map(|i| (i, "id".to_owned()))
            .or_else(|| ops.len().checked_sub(1).map(|i| (i, String::new())));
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

/// An angle in degrees as one stored form in [0, 360): `rem_euclid` of a tiny negative
/// value rounds up to exactly 360, which is the same direction as 0.
fn turn_deg(d: f64) -> f64 {
    let t = d.rem_euclid(360.0);
    if t >= 360.0 {
        0.0
    } else {
        t
    }
}

/// Last resort: the latest op that edits a node one of `cids` moves or reads (a scale,
/// mesh, rotation or skin change, or a new child in a measured subtree). Points at the
/// op's one edited field when it has exactly one, else at the whole op.
fn nearest_edit(cids: &[String], ops: &[Op], scene: &Scene) -> Option<(usize, String)> {
    let named: Vec<&str> = cids
        .iter()
        .filter_map(|c| scene.constraints.get(c))
        .flat_map(|c| {
            let mut v = c.followers();
            v.push(c.target());
            v.push(c.follower());
            v
        })
        .collect();
    // Ancestors count too: a parent's scale or rotation moves what it carries.
    let mut nodes: Vec<&str> = Vec::new();
    for n in named {
        let mut cur = Some(n);
        while let Some(id) = cur {
            nodes.push(id);
            cur = scene.nodes.get(id).and_then(|x| x.parent.as_deref());
        }
    }
    for (i, op) in ops.iter().enumerate().rev() {
        let Ok(serde_json::Value::Object(o)) = serde_json::to_value(op) else {
            continue;
        };
        let hits = |k: &str| {
            o.get(k)
                .and_then(|v| v.as_str())
                .is_some_and(|v| nodes.contains(&v))
        };
        if hits("parent") {
            return Some((i, "parent".into()));
        }
        if hits("node") {
            return Some((i, "node".into()));
        }
        if hits("id") {
            let edited: Vec<&String> = o
                .keys()
                .filter(|k| !matches!(k.as_str(), "op" | "id"))
                .collect();
            let field = match edited.as_slice() {
                [one] => (*one).clone(),
                _ => String::new(),
            };
            return Some((i, field));
        }
    }
    None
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
        Op::LightDirectional(o) if field == "kind" && o.id == node => Some(String::new()),
        Op::LightMoon(o) if field == "kind" && o.id == node => Some(String::new()),
        Op::LightSun(o) if field == "kind" && o.id == node => Some(String::new()),
        Op::LightPoint(o) if field == "kind" && o.id == node => Some(String::new()),
        Op::LightSpot(o) if field == "kind" && o.id == node => Some(String::new()),
        Op::LightArea(o) if field == "kind" && o.id == node => Some(String::new()),
        Op::TrackSet(o) if o.node == node && field != "parent" && field != "mesh" => {
            Some(String::new())
        }
        _ => None,
    }
}
