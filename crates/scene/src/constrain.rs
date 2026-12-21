//! Persistent one-way constraints. A constraint reads its target's solved pose and drives
//! some world axes of its follower's translation. There is no iteration: nodes are solved
//! once each, in a dependency order that puts every parent and every target first, so a
//! solve is deterministic and costs one pass over the scene.
//!
//! The authored (base) transform is never changed: the solve produces a [`Pose`] only.

use crate::eval::{local_at, Pose};
use crate::model::{axes_str, Constraint, Scene};
use engine3d_geometry::Aabb;
use engine3d_protocol::{BoundsMode, ErrorCode, ErrorInfo};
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
        let Constraint::Rest { bounds, .. } = &**c;
        for (role, field, id) in [("node", "node", f), ("target", "target", t)] {
            let nodes = box_nodes(scene, id, *bounds);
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
                .hint("Constraints do not measure skinned meshes yet: use an unskinned proxy node, or bounds \"self\" on an unskinned parent."));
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
                let want = rest_target(scene, &pose, cid, c, m0, ticks)?;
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

/// World-space delta to apply to the follower's origin for a rest constraint, per axis.
fn rest_target(
    scene: &Scene,
    pose: &Pose,
    cid: &str,
    c: &Constraint,
    m0: DMat4,
    ticks: Option<f64>,
) -> Result<DVec3, SolveError> {
    let Constraint::Rest {
        node,
        target,
        offset,
        gap,
        slide,
        bounds,
    } = c;
    let tn = box_nodes(scene, target, *bounds);
    let bt = pose_bounds(scene, pose, &tn);
    if bt.is_empty() {
        return Err(empty_box(cid, "target", target, "target", &tn));
    }
    let fnodes = box_nodes(scene, node, *bounds);
    let bf = bounds_at(scene, &fnodes, m0, ticks);
    if bf.is_empty() {
        return Err(empty_box(cid, "node", node, "node", &fnodes));
    }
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
            let name = if axis == 0 { "x" } else { "z" };
            let msg = format!(
                "'{node}' centre {name}={v:.4} is not over '{target}' (its top spans {name} {lo:.4}..{hi:.4})"
            );
            let e = if *slide {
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
            let mut e = e;
            e.info.axes = Some(name.to_owned());
            return Err(e);
        }
    }
    Ok(d)
}

/// How well `pose` meets constraint `c`: `(error_m, gap_m)`.
pub fn measure(scene: &Scene, pose: &Pose, c: &Constraint) -> (f64, Option<f64>) {
    let Constraint::Rest {
        node,
        target,
        offset,
        gap,
        slide,
        bounds,
    } = c;
    let bt = pose_bounds(scene, pose, &box_nodes(scene, target, *bounds));
    let bf = pose_bounds(scene, pose, &box_nodes(scene, node, *bounds));
    if bt.is_empty() || bf.is_empty() {
        return (f64::INFINITY, None);
    }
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

/// The constraint as an op a caller can send again, with defaults left out.
pub fn to_op(id: &str, c: &Constraint) -> serde_json::Value {
    let Constraint::Rest {
        node,
        target,
        offset,
        gap,
        slide,
        bounds,
    } = c;
    let mut o = serde_json::json!({"op":"constraint.rest","id":id,"node":node,"target":target});
    if *offset != [0.0, 0.0] {
        o["offset"] = serde_json::json!(offset);
    }
    if *gap != 0.0 {
        o["gap"] = serde_json::json!(gap);
    }
    if *slide {
        o["slide"] = serde_json::json!(true);
    }
    if *bounds != BoundsMode::Auto {
        o["bounds"] = serde_json::to_value(bounds).unwrap_or_default();
    }
    o
}
