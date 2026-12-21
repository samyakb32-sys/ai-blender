//! Persistent one-way constraints. A constraint reads its target's solved pose and drives
//! some world axes of its follower's translation. There is no iteration: nodes are solved
//! once each, in a dependency order that puts every parent and every target first, so a
//! solve is deterministic and costs one pass over the scene.
//!
//! The authored (base) transform is never changed: the solve produces a [`Pose`] only.

use crate::eval::{local_at, Pose};
use crate::model::{axes_str, Constraint, Rule, Scene};
use engine3d_geometry::Aabb;
use engine3d_protocol::{Axis, BoundsMode, ErrorCode, ErrorInfo, Face};
use glam::{DMat4, DVec3};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

/// Positional tolerance in metres.
pub const EPS: f64 = 1e-6;

/// A failed solve. `info` has no path yet: the caller points it at the request field that
/// caused it, using `field` (inside the constraint's op) or `cause` (a node field).
#[derive(Debug, Clone)]
pub struct SolveError {
    pub info: ErrorInfo,
    /// Field of the constraint op to blame, e.g. `"offset/0"` or `"target"`.
    pub field: Option<String>,
    /// Node fields that feed the failure, e.g. `("table", "mesh")`.
    pub causes: Vec<(String, &'static str)>,
}

impl SolveError {
    fn new(code: ErrorCode, constraint: &str, field: &str, msg: impl Into<String>) -> Self {
        let mut info = ErrorInfo::new(code, msg);
        info.constraints = vec![constraint.to_owned()];
        Self {
            info,
            field: Some(field.to_owned()),
            causes: Vec::new(),
        }
    }

    fn id(mut self, id: &str) -> Self {
        self.info.id = Some(id.to_owned());
        self
    }

    fn hint(mut self, h: impl Into<String>) -> Self {
        self.info.hint = Some(h.into());
        self
    }

    fn cause(mut self, node: &str, field: &'static str) -> Self {
        self.causes.push((node.to_owned(), field));
        self
    }
}

/// Which nodes make up a box: just the node, or the node and its descendants.
fn box_nodes<'a>(scene: &'a Scene, id: &'a str, mode: BoundsMode) -> Vec<&'a str> {
    let has_mesh = scene.nodes.get(id).is_some_and(|n| n.mesh.is_some());
    let subtree = match mode {
        BoundsMode::Own => false,
        BoundsMode::Subtree => true,
        BoundsMode::Auto => !has_mesh,
    };
    let mut out = vec![id];
    if subtree {
        let mut k = 0;
        while k < out.len() {
            if let Some(n) = scene.nodes.get(out[k]) {
                out.extend(n.children.iter().map(String::as_str));
            }
            k += 1;
        }
    }
    out
}

/// The static part of a solve: checks that do not depend on time, and the order.
struct Plan<'a> {
    order: Vec<&'a str>,
    /// Constraints driving each follower, in ID order.
    driven: BTreeMap<&'a str, Vec<&'a str>>,
}

fn plan(scene: &Scene) -> Result<Plan<'_>, SolveError> {
    let mut driven: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut writer: BTreeMap<(&str, usize), &str> = BTreeMap::new();
    let followers: BTreeSet<&str> = scene.constraints.values().map(|c| c.follower()).collect();
    // Edges `from -> to` with the constraint that adds them (None for parenting).
    let mut edges: BTreeMap<(&str, &str), Option<&str>> = BTreeMap::new();
    for (id, node) in &scene.nodes {
        if let Some(p) = &node.parent {
            edges.insert((p.as_str(), id.as_str()), None);
        }
    }
    for (cid, c) in &scene.constraints {
        let (f, t) = (c.follower(), c.target());
        let mode = c.bounds();
        for (role, field, id) in [("node", "node", f), ("target", "target", t)] {
            let nodes = match mode {
                Some(m) => box_nodes(scene, id, m),
                None => vec![id],
            };
            if let Some(sk) = nodes
                .iter()
                .find(|n| scene.nodes.get(**n).is_some_and(|x| x.skin.is_some()))
            {
                return Err(SolveError::new(
                    ErrorCode::ConstraintUnsupported,
                    cid,
                    field,
                    format!("{role} box of constraint '{cid}' includes skinned node '{sk}'"),
                )
                .id(sk)
                .hint("Constraints do not handle skinned meshes yet: use an unskinned proxy node, or bounds \"self\" on an unskinned parent."));
            }
            if role == "node" {
                if let Some(inner) = nodes[1..].iter().find(|n| followers.contains(*n)) {
                    return Err(SolveError::new(
                        ErrorCode::ConstraintUnsupported,
                        cid,
                        "bounds",
                        format!("'{f}' is measured with its subtree, which contains '{inner}', and '{inner}' is driven by another constraint"),
                    )
                    .id(inner)
                    .hint("Use bounds \"self\", or constrain the parent only."));
                }
            } else {
                for n in nodes {
                    edges.entry((n, f)).or_insert(Some(cid));
                }
            }
        }
        edges.insert((t, f), Some(cid));
        let w = c.writes();
        for (axis, on) in w.iter().enumerate() {
            if !on {
                continue;
            }
            if let Some(prev) = writer.insert((f, axis), cid) {
                let pw = scene.constraints[prev].writes();
                let both = axes_str([0, 1, 2].map(|a| w[a] && pw[a]));
                let mut e = SolveError::new(
                    ErrorCode::ConstraintConflict,
                    cid,
                    "node",
                    format!("constraints '{prev}' and '{cid}' both drive {f}.{both}"),
                )
                .id(f)
                .hint(format!("An axis of a node can have one driver. Delete or replace '{prev}', or constrain a different node."));
                e.info.constraints = vec![prev.to_owned(), cid.to_owned()];
                e.info.axes = Some(both);
                return Err(e);
            }
        }
        driven.entry(f).or_default().push(cid);
    }

    // Kahn's algorithm, smallest ID first, so the order never depends on hashing.
    let mut indeg: BTreeMap<&str, usize> = scene.nodes.keys().map(|k| (k.as_str(), 0)).collect();
    let mut out_edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for &(a, b) in edges.keys() {
        *indeg.entry(b).or_default() += 1;
        out_edges.entry(a).or_default().push(b);
    }
    let mut ready: BinaryHeap<Reverse<&str>> = indeg
        .iter()
        .filter(|(_, d)| **d == 0)
        .map(|(k, _)| Reverse(*k))
        .collect();
    let mut order = Vec::with_capacity(indeg.len());
    while let Some(Reverse(v)) = ready.pop() {
        order.push(v);
        for &w in out_edges.get(v).map(Vec::as_slice).unwrap_or(&[]) {
            let d = indeg.get_mut(w).expect("edge target is a node");
            *d -= 1;
            if *d == 0 {
                ready.push(Reverse(w));
            }
        }
    }
    if order.len() < indeg.len() {
        return Err(cycle_error(&indeg, &edges));
    }
    Ok(Plan { order, driven })
}

/// Every vertex left after Kahn's algorithm has a predecessor that is also left, so
/// walking predecessors must repeat. The loop found is reported forwards, starting at its
/// smallest ID.
fn cycle_error(
    indeg: &BTreeMap<&str, usize>,
    edges: &BTreeMap<(&str, &str), Option<&str>>,
) -> SolveError {
    let left: BTreeSet<&str> = indeg
        .iter()
        .filter(|(_, d)| **d > 0)
        .map(|(k, _)| *k)
        .collect();
    let pred = |v: &str| -> &str {
        edges
            .keys()
            .filter(|(a, b)| *b == v && left.contains(a))
            .map(|(a, _)| *a)
            .min()
            .expect("a vertex in a cycle has a predecessor in it")
    };
    let mut seen: Vec<&str> = Vec::new();
    let mut v = *left.iter().next().expect("cycle is not empty");
    while !seen.contains(&v) {
        seen.push(v);
        v = pred(v);
    }
    let start = seen.iter().position(|x| *x == v).unwrap_or(0);
    let mut lp: Vec<&str> = seen[start..].to_vec();
    lp.reverse(); // predecessors walked backwards; now forwards
    let k = lp
        .iter()
        .enumerate()
        .min_by_key(|(_, x)| **x)
        .map(|(i, _)| i)
        .unwrap_or(0);
    lp.rotate_left(k);
    let mut walk: Vec<String> = lp.iter().map(|s| (*s).to_owned()).collect();
    walk.push(walk[0].clone());
    let mut constraints = Vec::new();
    let mut parents = Vec::new();
    for w in walk.windows(2) {
        match edges.get(&(w[0].as_str(), w[1].as_str())) {
            Some(Some(c)) => {
                if !constraints.contains(&(*c).to_owned()) {
                    constraints.push((*c).to_owned());
                }
            }
            _ => parents.push(w[1].clone()),
        }
    }
    let mut e = SolveError::new(
        ErrorCode::ConstraintCycle,
        constraints.first().map(String::as_str).unwrap_or(""),
        "target",
        format!(
            "constraints form a loop: {}",
            walk.join(" -> ")
        ),
    )
    .hint("A node cannot depend on itself. Remove the dependency that closes the loop, or pick a target that does not depend on the node (a node cannot rest on its own child).");
    e.info.constraints = constraints;
    e.info.cycle = walk;
    e.info.id = e.info.cycle.first().cloned();
    for c in parents {
        e = e.cause(&c, "parent");
    }
    e
}

/// Evaluate the whole scene at `ticks` (or rest) and apply every constraint.
pub fn solve(scene: &Scene, ticks: Option<f64>) -> Result<Pose, SolveError> {
    let plan = plan(scene)?;
    let mut pose = Pose {
        local: BTreeMap::new(),
        world: BTreeMap::new(),
    };
    for &id in &plan.order {
        let node = &scene.nodes[id];
        let parent_world = node
            .parent
            .as_ref()
            .and_then(|p| pose.world.get(p).copied())
            .unwrap_or(DMat4::IDENTITY);
        let mut trs = local_at(scene, id, node.local, ticks);
        if let Some(cids) = plan.driven.get(id) {
            let m0 = parent_world * trs.matrix();
            let p0 = m0.w_axis.truncate();
            let mut p = p0;
            for &cid in cids {
                let c = &scene.constraints[cid];
                let want = rule_delta(scene, &pose, cid, c, m0, ticks)?;
                for axis in 0..3 {
                    if c.writes()[axis] {
                        p[axis] = p0[axis] + want[axis];
                    }
                }
            }
            let local_t = to_local(parent_world, p).map_err(|mut e| {
                e.info.constraints = cids.iter().map(|s| (*s).to_owned()).collect();
                e.field = Some("node".into());
                if let Some(par) = &node.parent {
                    e = e.cause(par, "scale");
                }
                e.id(id)
            })?;
            trs.translation = local_t.to_array();
            let world = parent_world * trs.matrix();
            let got = world.w_axis.truncate();
            let err = (got - p).abs().max_element();
            if !got.is_finite() || err > EPS {
                let mut e = SolveError::new(
                    ErrorCode::ConstraintResidual,
                    cids[0],
                    "node",
                    format!("solving '{id}' left an error of {err:.3e} m"),
                )
                .id(id)
                .hint("Reduce extreme scales or very large coordinates on the node's parents.");
                e.info.constraints = cids.iter().map(|s| (*s).to_owned()).collect();
                return Err(e);
            }
        }
        pose.world
            .insert(id.to_owned(), parent_world * trs.matrix());
        pose.local.insert(id.to_owned(), trs);
    }
    Ok(pose)
}

/// Convert a desired world origin into the local translation under `parent`.
fn to_local(parent: DMat4, p: DVec3) -> Result<DVec3, SolveError> {
    let cols = [parent.x_axis, parent.y_axis, parent.z_axis].map(|c| c.truncate());
    let lens = cols.map(|c| c.length());
    let det = parent.determinant();
    let norm = lens[0] * lens[1] * lens[2];
    if norm == 0.0 || !norm.is_finite() || (det / norm).abs() <= 1e-12 {
        return Err(SolveError::new(
            ErrorCode::ConstraintSingular,
            "",
            "node",
            "the node's parent transform cannot be inverted (a zero or degenerate scale)",
        )
        .hint("Give the parent a nonzero scale on every axis, or reparent the node."));
    }
    let l = parent.inverse().transform_point3(p);
    if !l.is_finite() {
        return Err(SolveError::new(
            ErrorCode::ConstraintSingular,
            "",
            "node",
            "the node's parent transform cannot be inverted",
        ));
    }
    Ok(l)
}

/// Bounds of `nodes` (a node, maybe with its subtree) at `pose`.
fn pose_bounds(scene: &Scene, pose: &Pose, nodes: &[&str]) -> Aabb {
    let mut b = Aabb::EMPTY;
    for n in nodes {
        if let Some(nb) = pose.node_bounds(scene, n) {
            if !nb.is_empty() {
                b = b.union(&nb);
            }
        }
    }
    b
}

/// Bounds of `nodes` with the first one placed at world matrix `root` and the rest
/// following it by their (sampled) local transforms.
fn bounds_at(scene: &Scene, nodes: &[&str], root: DMat4, ticks: Option<f64>) -> Aabb {
    let mut world: BTreeMap<&str, DMat4> = BTreeMap::new();
    let mut b = Aabb::EMPTY;
    for (i, &n) in nodes.iter().enumerate() {
        let node = &scene.nodes[n];
        let m = if i == 0 {
            root
        } else {
            let pw = node
                .parent
                .as_deref()
                .and_then(|p| world.get(p).copied())
                .unwrap_or(DMat4::IDENTITY);
            pw * local_at(scene, n, node.local, ticks).matrix()
        };
        world.insert(n, m);
        if let Some(mesh) = node.mesh.as_ref().and_then(|id| scene.meshes.get(id)) {
            let nb = mesh.mesh.transformed_bounds(&m);
            if !nb.is_empty() {
                b = b.union(&nb);
            }
        }
    }
    b
}

fn empty_box(cid: &str, role: &str, id: &str, field: &str, nodes: &[&str]) -> SolveError {
    let what = if nodes.len() > 1 {
        "nor any of its descendants has"
    } else {
        "has"
    };
    SolveError::new(
        ErrorCode::ConstraintBounds,
        cid,
        field,
        format!("constraint '{cid}' needs the {role}'s box, but '{id}' {what} no mesh"),
    )
    .id(id)
    .cause(id, "mesh")
    .hint("Give the node a mesh, use bounds \"subtree\" for a group, or constrain a proxy node with a mesh.")
}

/// The two boxes a box rule compares: target at the solved pose, follower at its
/// incoming pose `m0`.
fn boxes(
    scene: &Scene,
    pose: &Pose,
    cid: &str,
    c: &Constraint,
    mode: BoundsMode,
    m0: DMat4,
    ticks: Option<f64>,
) -> Result<(Aabb, Aabb), SolveError> {
    let tn = box_nodes(scene, &c.target, mode);
    let bt = pose_bounds(scene, pose, &tn);
    if bt.is_empty() {
        return Err(empty_box(cid, "target", &c.target, "target", &tn));
    }
    let fnodes = box_nodes(scene, &c.node, mode);
    let bf = bounds_at(scene, &fnodes, m0, ticks);
    if bf.is_empty() {
        return Err(empty_box(cid, "node", &c.node, "node", &fnodes));
    }
    Ok((bt, bf))
}

fn face(b: &Aabb, axis: usize, f: Face) -> f64 {
    match f {
        Face::Min => b.min[axis],
        Face::Center => b.center()[axis],
        Face::Max => b.max[axis],
    }
}

const AXES: [&str; 3] = ["x", "y", "z"];

/// World-space change to the follower's origin that rule `c` asks for. Only the axes
/// the rule writes are used.
fn rule_delta(
    scene: &Scene,
    pose: &Pose,
    cid: &str,
    c: &Constraint,
    m0: DMat4,
    ticks: Option<f64>,
) -> Result<DVec3, SolveError> {
    let p0 = m0.w_axis.truncate();
    let target_world = || pose.world[c.target.as_str()];
    let (node, target) = (c.node.as_str(), c.target.as_str());
    match &c.rule {
        Rule::Rest {
            offset,
            gap,
            slide,
            bounds,
        } => {
            let (bt, bf) = boxes(scene, pose, cid, c, *bounds, m0, ticks)?;
            let (ct, cf) = (bt.center(), bf.center());
            let mut d = DVec3::ZERO;
            d.y = bt.max.y + gap - bf.min.y;
            let centre = if *slide {
                DVec3::new(cf.x, 0.0, cf.z)
            } else {
                d.x = ct.x + offset[0] - cf.x;
                d.z = ct.z + offset[1] - cf.z;
                DVec3::new(ct.x + offset[0], 0.0, ct.z + offset[1])
            };
            for (i, axis) in [(0usize, 0usize), (1, 2)] {
                let (lo, hi) = (bt.min[axis], bt.max[axis]);
                let v = centre[axis];
                if v < lo - EPS || v > hi + EPS {
                    let name = AXES[axis];
                    let msg = format!(
                        "'{node}' centre {name}={v:.4} is not over '{target}' (its top spans {name} {lo:.4}..{hi:.4})"
                    );
                    let mut e = if *slide {
                        SolveError::new(ErrorCode::ConstraintUnreachable, cid, "node", msg)
                            .id(node)
                            .cause(node, "translation")
                            .hint("Move the node back over the target, or delete the constraint first.")
                    } else {
                        SolveError::new(
                            ErrorCode::ConstraintUnreachable,
                            cid,
                            &format!("offset/{i}"),
                            msg,
                        )
                        .id(node)
                        .hint(format!(
                            "Keep offset {name} within ±{:.4} of the target centre.",
                            (hi - lo) / 2.0
                        ))
                    };
                    e.info.axes = Some(name.to_owned());
                    return Err(e);
                }
            }
            Ok(d)
        }
        Rule::Align {
            axis,
            face: f,
            to,
            offset,
            bounds,
        } => {
            let (bt, bf) = boxes(scene, pose, cid, c, *bounds, m0, ticks)?;
            let a = axis.index();
            let mut d = DVec3::ZERO;
            d[a] = face(&bt, a, *to) + offset - face(&bf, a, *f);
            Ok(d)
        }
        Rule::Offset { offset } => {
            Ok(target_world().w_axis.truncate() + DVec3::from_array(*offset) - p0)
        }
        Rule::Attach { point } => {
            Ok(target_world().transform_point3(DVec3::from_array(*point)) - p0)
        }
        Rule::Mirror { axis, plane } => {
            let mut p = target_world().w_axis.truncate();
            let a = axis.index();
            p[a] = 2.0 * plane - p[a];
            Ok(p - p0)
        }
        Rule::Inside { margin, bounds } => {
            let (bt, bf) = boxes(scene, pose, cid, c, *bounds, m0, ticks)?;
            let (cf, half) = (bf.center(), (bf.max - bf.min) / 2.0);
            let mut want = cf;
            for a in 0..3 {
                let lo = bt.min[a] + margin + half[a];
                let hi = bt.max[a] - margin - half[a];
                if lo > hi + EPS {
                    let need = 2.0 * (half[a] + margin);
                    let have = bt.max[a] - bt.min[a];
                    let name = AXES[a];
                    let mut e = SolveError::new(
                        ErrorCode::ConstraintUnreachable,
                        cid,
                        "margin",
                        format!(
                            "'{node}' does not fit inside '{target}' along {name}: it needs {need:.4} m (its size plus twice the margin) and '{target}' has {have:.4} m"
                        ),
                    )
                    .id(node)
                    .hint("Make the target larger, the node smaller, or the margin smaller.");
                    e.info.axes = Some(name.to_owned());
                    return Err(e);
                }
                want[a] = if lo > hi {
                    (lo + hi) / 2.0
                } else {
                    cf[a].clamp(lo, hi)
                };
            }
            Ok(want - cf)
        }
    }
}

/// How well `pose` meets constraint `c`: `(error_m, gap_m)`.
pub fn measure(scene: &Scene, pose: &Pose, c: &Constraint) -> (f64, Option<f64>) {
    let world = |id: &str| pose.world.get(id).copied().unwrap_or(DMat4::IDENTITY);
    let pf = world(&c.node).w_axis.truncate();
    let pt = world(&c.target);
    let boxes = |mode: BoundsMode| {
        let bt = pose_bounds(scene, pose, &box_nodes(scene, &c.target, mode));
        let bf = pose_bounds(scene, pose, &box_nodes(scene, &c.node, mode));
        (!bt.is_empty() && !bf.is_empty()).then_some((bt, bf))
    };
    let dist = |want: DVec3| (pf - want).abs().max_element();
    match &c.rule {
        Rule::Rest {
            offset,
            gap,
            slide,
            bounds,
        } => {
            let Some((bt, bf)) = boxes(*bounds) else {
                return (f64::INFINITY, None);
            };
            let measured = bf.min.y - bt.max.y;
            let mut err = (measured - gap).abs();
            let cf = bf.center();
            if !slide {
                let ct = bt.center();
                err = err
                    .max((cf.x - ct.x - offset[0]).abs())
                    .max((cf.z - ct.z - offset[1]).abs());
            }
            for axis in [0, 2] {
                err = err
                    .max(bt.min[axis] - cf[axis])
                    .max(cf[axis] - bt.max[axis]);
            }
            (err.max(0.0), Some(measured))
        }
        Rule::Align {
            axis,
            face: f,
            to,
            offset,
            bounds,
        } => {
            let Some((bt, bf)) = boxes(*bounds) else {
                return (f64::INFINITY, None);
            };
            let a = axis.index();
            let measured = face(&bf, a, *f) - face(&bt, a, *to);
            ((measured - offset).abs(), Some(measured))
        }
        Rule::Offset { offset } => (
            dist(pt.w_axis.truncate() + DVec3::from_array(*offset)),
            None,
        ),
        Rule::Attach { point } => (dist(pt.transform_point3(DVec3::from_array(*point))), None),
        Rule::Mirror { axis, plane } => {
            let mut p = pt.w_axis.truncate();
            p[axis.index()] = 2.0 * plane - p[axis.index()];
            (dist(p), None)
        }
        Rule::Inside { margin, bounds } => {
            let Some((bt, bf)) = boxes(*bounds) else {
                return (f64::INFINITY, None);
            };
            let mut err: f64 = 0.0;
            for a in 0..3 {
                let (lo, hi) = (bt.min[a] + margin, bt.max[a] - margin);
                if hi - lo >= bf.max[a] - bf.min[a] {
                    err = err.max(lo - bf.min[a]).max(bf.max[a] - hi);
                } else {
                    // Too tight on this axis: centred is the best it can be.
                    err = err.max((bf.center()[a] - bt.center()[a]).abs());
                }
            }
            // Smallest clearance to a wall.
            let gap = (0..3)
                .flat_map(|a| [bf.min[a] - bt.min[a], bt.max[a] - bf.max[a]])
                .fold(f64::INFINITY, f64::min);
            (err.max(0.0), Some(gap))
        }
    }
}

/// The constraint as an op a caller can send again, with defaults left out.
pub fn to_op(id: &str, c: &Constraint) -> serde_json::Value {
    use serde_json::json;
    let mut o = json!({"op": c.op_name(), "id": id, "node": c.node, "target": c.target});
    let bounds_of = |o: &mut serde_json::Value, b: &BoundsMode| {
        if *b != BoundsMode::Auto {
            o["bounds"] = serde_json::to_value(b).unwrap_or_default();
        }
    };
    match &c.rule {
        Rule::Rest {
            offset,
            gap,
            slide,
            bounds,
        } => {
            if *offset != [0.0, 0.0] {
                o["offset"] = json!(offset);
            }
            if *gap != 0.0 {
                o["gap"] = json!(gap);
            }
            if *slide {
                o["slide"] = json!(true);
            }
            bounds_of(&mut o, bounds);
        }
        Rule::Align {
            axis,
            face,
            to,
            offset,
            bounds,
        } => {
            o["axis"] = json!(axis);
            if *face != Face::Center {
                o["face"] = json!(face);
            }
            if to != face {
                o["to"] = json!(to);
            }
            if *offset != 0.0 {
                o["offset"] = json!(offset);
            }
            bounds_of(&mut o, bounds);
        }
        Rule::Offset { offset } => o["offset"] = json!(offset),
        Rule::Attach { point } => {
            if *point != [0.0; 3] {
                o["point"] = json!(point);
            }
        }
        Rule::Inside { margin, bounds } => {
            if *margin != 0.0 {
                o["margin"] = json!(margin);
            }
            bounds_of(&mut o, bounds);
        }
        Rule::Mirror { axis, plane } => {
            if *axis != Axis::X {
                o["axis"] = json!(axis);
            }
            if *plane != 0.0 {
                o["plane"] = json!(plane);
            }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use crate::{apply_op, Changes, Pose, Scene};

    /// Acceptance case 12: an animated base under `inside`, sampled out of order and between
    /// frames (requests use whole frames, so this is only reachable from Rust).
    #[test]
    fn inside_clamps_an_animated_base_at_fractional_frames() {
        let mut s = Scene::default();
        let mut ch = Changes::default();
        for (i, op) in [
            r#"{"op":"mesh.box","id":"unit"}"#,
            r#"{"op":"mesh.box","id":"crate","size":[3,3,3]}"#,
            r#"{"op":"node.create","id":"bin","mesh":"crate"}"#,
            r#"{"op":"node.create","id":"ball","mesh":"unit"}"#,
            r#"{"op":"track.set","node":"ball","path":"translation","keys":[[0,[-2,0,0]],[4,[2,0,0]]]}"#,
            r#"{"op":"constraint.inside","id":"limit","node":"ball","target":"bin"}"#,
        ]
        .iter()
        .enumerate()
        {
            apply_op(&mut s, &serde_json::from_str(op).unwrap(), i, &mut ch).unwrap();
        }
        for (frame, x) in [
            (4.0, 1.0),
            (0.0, -1.0),
            (1.5, -0.5),
            (2.0, 0.0),
            (1.5, -0.5),
        ] {
            let pose = Pose::try_evaluate_nodes(&s, Some(frame), &["ball"]).unwrap();
            let got = pose.world["ball"].w_axis.x;
            assert!((got - x).abs() < 1e-6, "frame {frame}: {got} != {x}");
        }
    }
}
