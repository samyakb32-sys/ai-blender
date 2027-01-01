//! Persistent one-way constraints. A constraint reads its target's solved pose and drives
//! some world axes of its follower's translation, or part of its rotation. There is no iteration: nodes are solved
//! once each, in a dependency order that puts every parent and every target first, so a
//! solve is deterministic and costs one pass over the scene.
//!
//! The authored (base) transform is never changed: the solve produces a [`Pose`] only.

use crate::eval::{local_at, Pose};
use crate::model::{axes_str, Camera, Constraint, Follower, Kind, Light, Rule, Scene};
use engine3d_geometry::Aabb;
use engine3d_protocol::{Axis, BoundsMode, ErrorCode, ErrorInfo, Face};
use glam::{DMat3, DMat4, DQuat, DVec3};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

/// Positional tolerance in metres.
pub const EPS: f64 = 1e-6;

/// Angular tolerance in radians.
pub const EPS_RAD: f64 = 1e-6;

/// Names of the five drivable parts of a node: three world axes, tilt and heading.
fn slots_str(s: [bool; 5]) -> String {
    let mut out = axes_str([s[0], s[1], s[2]]);
    let turn = match (s[3], s[4]) {
        (true, true) => "rotation",
        (true, false) => "tilt",
        (false, true) => "yaw",
        _ => "",
    };
    if !turn.is_empty() {
        if !out.is_empty() {
            out.push('+');
        }
        out.push_str(turn);
    }
    out
}

fn slots(c: &Constraint) -> [bool; 5] {
    let (w, t) = (c.writes(), c.turns());
    [w[0], w[1], w[2], t[0], t[1]]
}

/// A failed solve. `info` has no path yet: the caller points it at the request field that
/// caused it, using `field` (inside the constraint's op) or `cause` (a node field).
#[derive(Debug, Clone)]
pub struct SolveError {
    pub info: ErrorInfo,
    /// Field of the constraint op to blame, e.g. `"offset/0"` or `"target"`.
    pub field: Option<String>,
    /// Node fields that feed the failure, e.g. `("table", "mesh")`.
    pub causes: Vec<(String, &'static str)>,
    /// The field to blame in each named constraint's op, where it differs from `field`.
    pub fields: Vec<(String, String)>,
}

impl SolveError {
    fn new(code: ErrorCode, constraint: &str, field: &str, msg: impl Into<String>) -> Self {
        let mut info = ErrorInfo::new(code, msg);
        info.constraints = vec![constraint.to_owned()];
        Self {
            info,
            field: Some(field.to_owned()),
            causes: Vec::new(),
            fields: Vec::new(),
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
pub(crate) fn box_nodes<'a>(scene: &'a Scene, id: &'a str, mode: BoundsMode) -> Vec<&'a str> {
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
    let followers: BTreeSet<&str> = scene
        .constraints
        .values()
        .filter(|c| c.on_node())
        .flat_map(|c| c.followers())
        .collect();
    // Edges `from -> to` with the constraint that adds them (None for parenting).
    let mut edges: BTreeMap<(&str, &str), Option<&str>> = BTreeMap::new();
    for (id, node) in &scene.nodes {
        if let Some(p) = &node.parent {
            edges.insert((p.as_str(), id.as_str()), None);
        }
    }
    // Cameras and lights are read by nothing, so they are solved after every node
    // (`solve_views`) and take no part in the order.
    for (cid, c) in scene.constraints.iter().filter(|(_, c)| c.on_node()) {
        if let Rule::Line { nodes, .. } = &c.rule {
            line_members(scene, cid, nodes, &mut edges)?;
        }
        if let Rule::Reach { chain, .. } = &c.rule {
            chain_holds(scene, cid, &c.node, chain)?;
        }
        let t = c.target();
        let mode = c.bounds();
        // A row is centred on its target's origin: only its members are measured.
        let target_mode = if matches!(c.rule, Rule::Line { .. }) {
            None
        } else {
            mode
        };
        for f in c.followers() {
            let ffield = c.follower_field(f);
            for (role, field, id, m) in [
                ("node", ffield.as_str(), f, mode),
                ("target", "target", t, target_mode),
            ] {
                let nodes = match m {
                    Some(m) => box_nodes(scene, id, m),
                    None => vec![id],
                };
                if let Some(sk) = nodes
                    .iter()
                    .find(|n| scene.nodes.get(**n).is_some_and(|x| x.skin.is_some()))
                {
                    let (msg, hint) = if m.is_some() {
                        (
                            format!("{role} box of constraint '{cid}' includes skinned node '{sk}'"),
                            "Constraints do not handle skinned meshes yet: use an unskinned proxy node, or bounds \"self\" on an unskinned parent.",
                        )
                    } else {
                        (
                            format!("{role} '{sk}' of constraint '{cid}' is skinned: its mesh is drawn from its joints, so its own origin does not show where it is"),
                            "Constrain one of its joints, or an unskinned parent or marker node, instead.",
                        )
                    };
                    return Err(
                        SolveError::new(ErrorCode::ConstraintUnsupported, cid, field, msg)
                            .id(sk)
                            .hint(hint),
                    );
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
            let w = slots(c);
            for (axis, on) in w.iter().enumerate() {
                if !on {
                    continue;
                }
                if let Some(prev) = writer.insert((f, axis), cid) {
                    let pc = &scene.constraints[prev];
                    let pw = slots(pc);
                    let both = slots_str([0, 1, 2, 3, 4].map(|a| w[a] && pw[a]));
                    let mut e = SolveError::new(
                        ErrorCode::ConstraintConflict,
                        cid,
                        &conflict_field(c, f),
                        format!("constraints '{prev}' and '{cid}' both drive {f}.{both}"),
                    )
                    .id(f)
                    .hint(format!("Each axis, and each part of a rotation (tilt, yaw), can have one driver. Delete or replace '{prev}', or constrain a different node. look_at drives the whole rotation; upright (tilt) and yaw can be combined."));
                    e.fields.push((prev.to_owned(), conflict_field(pc, f)));
                    e.info.constraints = vec![prev.to_owned(), cid.to_owned()];
                    e.info.axes = Some(both);
                    return Err(e);
                }
            }
            driven.entry(f).or_default().push(cid);
        }
    }
    unturned_rows(scene, &driven)?;
    still_chains(scene, &driven)?;
    aim_box_cycles(scene, &driven)?;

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

/// The field a conflict points at in constraint `c`'s op, for follower `f`.
fn conflict_field(c: &Constraint, f: &str) -> String {
    match c.rule {
        Rule::Align { .. } => "axis".into(),
        _ => c.follower_field(f),
    }
}

/// Checks and dependencies of a row: members are not nested, and every member waits for
/// all members' parents, since its place depends on their widths.
fn line_members<'a>(
    scene: &'a Scene,
    cid: &'a str,
    nodes: &'a [String],
    edges: &mut BTreeMap<(&'a str, &'a str), Option<&'a str>>,
) -> Result<(), SolveError> {
    for (k, n) in nodes.iter().enumerate() {
        let mut cur = scene.nodes[n.as_str()].parent.as_deref();
        while let Some(a) = cur {
            if let Some(i) = nodes.iter().position(|m| m == a) {
                let (lo, hi) = (i.min(k), i.max(k));
                return Err(SolveError::new(
                    ErrorCode::ConstraintUnsupported,
                    cid,
                    &format!("nodes/{hi}"),
                    format!("'{a}' contains '{n}', and both are members of row '{cid}'"),
                )
                .id(&nodes[hi])
                .hint(format!("Row members must be separate nodes: drop nodes/{hi}, or line up '{}' and its siblings instead.", nodes[lo])));
            }
            cur = scene.nodes[a].parent.as_deref();
        }
        if let Some(p) = scene.nodes[n.as_str()].parent.as_deref() {
            for m in nodes {
                edges.entry((p, m.as_str())).or_insert(Some(cid));
            }
        }
    }
    Ok(())
}

/// The joints of a `reach` are still the ones above its end, and the end is not skinned.
fn chain_holds(scene: &Scene, cid: &str, end: &str, chain: &[String]) -> Result<(), SolveError> {
    if scene.nodes[end].skin.is_some() {
        return Err(SolveError::new(
            ErrorCode::ConstraintUnsupported,
            cid,
            "node",
            format!("'{end}' is skinned: its mesh is drawn from its joints, so it is not the end of a chain"),
        )
        .id(end)
        .hint("Name the last joint (the hand, the foot) as node."));
    }
    let mut at = end;
    for want in chain.iter().rev() {
        let up = scene.nodes[at].parent.as_deref();
        if up != Some(want) {
            return Err(SolveError::new(
                ErrorCode::ConstraintUnsupported,
                cid,
                "node",
                format!("'{at}' no longer hangs from '{want}', a joint of '{cid}'"),
            )
            .id(at)
            .cause(at, "parent")
            .hint(format!(
                "Send constraint.reach '{cid}' again after changing parents, or delete it first."
            )));
        }
        at = want;
    }
    Ok(())
}

/// A `reach` turns its joints knowing where each hangs, so no other rule may move one
/// below the top.
fn still_chains(scene: &Scene, driven: &BTreeMap<&str, Vec<&str>>) -> Result<(), SolveError> {
    for (cid, c) in &scene.constraints {
        let Rule::Reach { chain, .. } = &c.rule else {
            continue;
        };
        for n in chain[1..].iter().chain([&c.node]) {
            let mover = driven.get(n.as_str()).and_then(|cs| {
                cs.iter()
                    .find(|m| scene.constraints[**m].writes() != [false; 3])
            });
            if let Some(m) = mover {
                let late = if *m > cid.as_str() { m } else { cid.as_str() };
                let mut e = SolveError::new(
                    ErrorCode::ConstraintUnsupported,
                    late,
                    "node",
                    format!("'{m}' moves '{n}', which hangs on the chain that '{cid}' turns"),
                )
                .id(n)
                .hint("A chain keeps its bone lengths, so only its top joint can be moved. Move the reach's target instead.");
                e.info.constraints = vec![cid.clone(), (*m).to_owned()];
                e.info.constraints.sort();
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Row members are measured unturned (each member's place depends on the others'
/// widths), so they cannot also be turned by a rotation rule.
fn unturned_rows(scene: &Scene, driven: &BTreeMap<&str, Vec<&str>>) -> Result<(), SolveError> {
    for (cid, c) in &scene.constraints {
        let Rule::Line { nodes, .. } = &c.rule else {
            continue;
        };
        for (k, n) in nodes.iter().enumerate() {
            let turner = driven.get(n.as_str()).and_then(|cs| {
                cs.iter()
                    .find(|t| scene.constraints[**t].turns() != [false, false])
            });
            if let Some(t) = turner {
                let member = format!("nodes/{k}");
                let mut e = SolveError::new(
                    ErrorCode::ConstraintUnsupported,
                    if t > &cid.as_str() { t } else { cid },
                    if t > &cid.as_str() { "node" } else { &member },
                    format!("'{n}' is in row '{cid}' and turned by '{t}'; row members are measured unturned"),
                )
                .id(n)
                .hint("Line up parent nodes and turn a child of each.");
                e.fields.push((cid.clone(), format!("nodes/{k}")));
                e.fields.push(((*t).to_owned(), "node".into()));
                e.info.constraints = vec![cid.clone(), (*t).to_owned()];
                return Err(e);
            }
        }
    }
    Ok(())
}

/// A rule that aims from a node's origin cannot share the node with a rule that places
/// that origin from the node's turned box: each would need the other's result first.
/// Yaw about world +Y is the exception for rules that move only Y (a chair resting on a
/// floor can still face a table), since moving along the turning axis keeps the heading.
fn aim_box_cycles(scene: &Scene, driven: &BTreeMap<&str, Vec<&str>>) -> Result<(), SolveError> {
    for (&f, cids) in driven {
        let has_upright = cids
            .iter()
            .any(|c| matches!(scene.constraints[*c].rule, Rule::Upright { .. }));
        for &r in cids {
            let rc = &scene.constraints[r];
            if !rc.reads_origin() {
                continue;
            }
            for &b in cids {
                let bc = &scene.constraints[b];
                if bc.bounds().is_none() {
                    continue;
                }
                let w = bc.writes();
                let ok = matches!(rc.rule, Rule::Yaw) && !has_upright && !w[0] && !w[2];
                if ok {
                    continue;
                }
                let mut e = SolveError::new(
                    ErrorCode::ConstraintCycle,
                    if b > r { b } else { r },
                    "node",
                    format!(
                        "'{r}' turns '{f}' from its origin, and '{b}' moves that origin from the turned box: each needs the other first"
                    ),
                )
                .id(f)
                .hint("Place a parent node with the box rule (bounds \"self\") and turn a child of it, or place the node with offset, attach or mirror instead.");
                e.info.constraints = if b < r {
                    vec![b.to_owned(), r.to_owned()]
                } else {
                    vec![r.to_owned(), b.to_owned()]
                };
                e.info.cycle = vec![f.to_owned(), f.to_owned()];
                return Err(e);
            }
        }
    }
    Ok(())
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
        ticks,
        local: BTreeMap::new(),
        world: BTreeMap::new(),
    };
    // Rotations of chain joints, found when each chain's top is.
    let mut chains: BTreeMap<&str, DQuat> = BTreeMap::new();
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
            // Origins first (they never read the node's rotation), then the rotation (which
            // may aim from that origin), then rules that read the turned box.
            let moves = |box_rule: bool| {
                cids.iter().copied().filter(move |c| {
                    let c = &scene.constraints[*c];
                    c.writes() != [false; 3] && c.bounds().is_some() == box_rule
                })
            };
            for cid in moves(false) {
                let c = &scene.constraints[cid];
                let want = rule_delta(scene, &pose, cid, c, id, m0, ticks)?;
                for axis in 0..3 {
                    if c.writes()[axis] {
                        p[axis] = p0[axis] + want[axis];
                    }
                }
            }
            let turns: Vec<&str> = cids
                .iter()
                .copied()
                .filter(|c| scene.constraints[*c].turns() != [false, false])
                .collect();
            let mut m_box = m0;
            let mut want_rot = None;
            if !turns.is_empty() {
                let prot = similarity(node, id, parent_world, &turns)?;
                if trs.scale.iter().any(|s| *s <= 0.0) {
                    let mut e = SolveError::new(
                        ErrorCode::ConstraintUnsupported,
                        turns[0],
                        "node",
                        format!("'{id}' has a zero or negative scale, so its forward and top are not defined"),
                    )
                    .id(id)
                    .cause(id, "scale")
                    .hint("Use positive scales on a turned node; mirror the mesh on a child node instead.");
                    e.info.constraints = turns.iter().map(|s| (*s).to_owned()).collect();
                    return Err(e);
                }
                let q0 = (prot * DQuat::from_array(trs.rotation)).normalize();
                let reach = turns
                    .iter()
                    .find(|c| matches!(scene.constraints[**c].rule, Rule::Reach { .. }));
                if let Some(cid) = reach {
                    let c = scene.constraints[*cid].as_ref();
                    if matches!(&c.rule, Rule::Reach { chain, .. } if chain[0] == id) {
                        chains.extend(bend_chain(scene, &pose, cid, c, p, parent_world, ticks)?);
                    }
                }
                let q = match chains.get(id) {
                    Some(q) => *q,
                    None => orient(scene, &pose, &turns, p, q0)?,
                };
                trs.rotation = canon((prot.inverse() * q).normalize()).to_array();
                m_box = parent_world * trs.matrix();
                want_rot = Some(q);
            }
            // Box rules measure the node where the origin rules put it. Each writes its own
            // axes, so their order matters only to a sliding rest: it also reads X and Z (its
            // centre must be over the target), so it runs last, wherever its ID sorts.
            let mut boxed: Vec<&str> = moves(true).collect();
            boxed.sort_by_key(|c| {
                matches!(scene.constraints[*c].rule, Rule::Rest { slide: true, .. })
            });
            for cid in boxed {
                let c = &scene.constraints[cid];
                let mut m = m_box;
                m.w_axis = p.extend(1.0);
                let want = rule_delta(scene, &pose, cid, c, id, m, ticks)?;
                for axis in 0..3 {
                    if c.writes()[axis] {
                        p[axis] += want[axis];
                    }
                }
            }
            if !p.is_finite() {
                let mut e = SolveError::new(
                    ErrorCode::ConstraintUnreachable,
                    cids[0],
                    "node",
                    format!("the position the constraints give '{id}' is not a finite number"),
                )
                .id(id)
                .hint("Use coordinates and offsets well inside ±1e15 m; scenes are in metres.");
                e.info.constraints = cids.iter().map(|s| (*s).to_owned()).collect();
                return Err(e);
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
            let mut err = (got - p).abs().max_element();
            if let Some(q) = want_rot {
                // Angle errors count as metres at 1 m, within the same tolerance.
                err = err.max(rot_error(world, q));
            }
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

/// The world rotations that make a chain's end meet its target.
///
/// The chain's base pose gives where it points and which way it bends. That frame takes the
/// shortest turn to point at the target; in it, every joint bends by its share (as in the
/// base pose, or evenly) of one angle, found so that the end is as far away as the target.
/// With two bones this is the triangle of the law of cosines.
fn bend_chain<'a>(
    scene: &'a Scene,
    pose: &Pose,
    cid: &str,
    c: &'a Constraint,
    top: DVec3,
    parent_world: DMat4,
    ticks: Option<f64>,
) -> Result<Vec<(&'a str, DQuat)>, SolveError> {
    let Rule::Reach { chain, bend, turn } = &c.rule else {
        unreachable!("only a reach bends a chain")
    };
    let body = similarity(&scene.nodes[&chain[0]], &chain[0], parent_world, &[cid])?;
    let mut size = parent_world.x_axis.truncate().length();
    // Each joint's base rotation, and its bone (to the next node) as the base pose has it,
    // all in the space of the body.
    let mut turned = DQuat::IDENTITY;
    let mut base: Vec<(DQuat, DVec3)> = Vec::with_capacity(chain.len());
    for (i, id) in chain.iter().enumerate() {
        let next = chain.get(i + 1).unwrap_or(&c.node);
        let node = &scene.nodes[id];
        let own = local_at(scene, id, node.local, ticks);
        let to = local_at(scene, next, scene.nodes[next].local, ticks).translation;
        turned = (turned * DQuat::from_array(node.local.rotation)).normalize();
        let bone = turned * (DVec3::from_array(own.scale) * DVec3::from_array(to)) * size;
        if bone.length().is_nan() || bone.length() < 1e-9 {
            return Err(SolveError::new(
                ErrorCode::ConstraintUnsupported,
                cid,
                "node",
                format!("'{next}' is at the origin of '{id}', so there is no bone between them to turn"),
            )
            .id(next)
            .cause(next, "translation")
            .hint("Give every joint of the chain a translation from the one above it, or a smaller bones."));
        }
        size *= own.scale[0];
        base.push((turned, bone));
    }
    let span: DVec3 = base.iter().map(|b| b.1).sum();
    let along = match span.try_normalize() {
        Some(d) if span.length() > 1e-9 => d,
        _ => base[0].1.normalize(),
    };
    // How far the base pose's joints stand off the straight line, on their side of it.
    let mut at = DVec3::ZERO;
    let mut off = DVec3::ZERO;
    for (_, bone) in &base[..base.len() - 1] {
        at += *bone;
        let out = project(at, along);
        if out.length() > off.length() {
            off = out;
        }
    }
    let total: f64 = base.iter().map(|b| b.1.length()).sum();
    let straight = off.length() < 1e-4 * total;
    let side = match bend {
        Some(b) => project(DVec3::from_array(*b).normalize(), along),
        None => off,
    };
    let side = if side.length() > 1e-6 && (bend.is_some() || !straight) {
        side.normalize()
    } else if chain.len() == 1 {
        along.any_orthonormal_vector() // one bone does not bend
    } else {
        let msg = match bend {
            Some(_) => format!(
                "bend points along the chain from '{}' to '{}'",
                chain[0], c.node
            ),
            None => format!(
                "the chain from '{}' to '{}' is straight, so it is not known which way to bend it",
                chain[0], c.node
            ),
        };
        return Err(SolveError::new(ErrorCode::ConstraintUnsupported, cid, "bend", msg)
            .id(&c.node)
            .hint("Give bend: the way the middle joint should point, e.g. [0,0,1] for a knee or [0,0,-1] for an elbow of a character that faces +Z."));
    };
    // Each joint's share of the bending, in the plane of `along` and `side`.
    let flat = |v: DVec3| v.dot(side).atan2(v.dot(along));
    let mut share: Vec<f64> = base
        .windows(2)
        .map(|w| {
            (flat(w[0].1) - flat(w[1].1))
                .sin()
                .atan2((flat(w[0].1) - flat(w[1].1)).cos())
        })
        .collect();
    let most = share.iter().fold(0.0f64, |m, s| m.max(s.abs()));
    if straight || bend.is_some_and(|_| off.dot(side) <= 0.0) || most < 1e-3 {
        share.fill(1.0);
    } else {
        share.iter_mut().for_each(|s| *s /= most);
    }
    let lengths: Vec<f64> = base.iter().map(|b| b.1.length()).collect();
    // The end, and the direction of each bone, when the joints bend by their share of `a`.
    let curl = |a: f64| -> (glam::DVec2, Vec<f64>) {
        let (mut end, mut dir) = (glam::DVec2::ZERO, 0.0);
        let mut dirs = Vec::with_capacity(lengths.len());
        for (i, l) in lengths.iter().enumerate() {
            if i > 0 {
                dir -= a * share[i - 1];
            }
            dirs.push(dir);
            end += glam::DVec2::from_angle(dir) * *l;
        }
        (end, dirs)
    };
    let goal = body.inverse() * (pose.world[c.target.as_str()].w_axis.truncate() - top);
    let far = goal.length();
    let a = if far >= total || share.is_empty() {
        0.0
    } else {
        // The first angle that brings the end near enough, then halving.
        const STEPS: u32 = 180;
        let step = |k: u32| std::f64::consts::PI * f64::from(k) / f64::from(STEPS);
        let near = |a: f64| curl(a).0.length();
        match (1..=STEPS).find(|k| near(step(*k)) <= far) {
            Some(k) => {
                let (mut lo, mut hi) = (step(k - 1), step(k));
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    if near(mid) > far {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                0.5 * (lo + hi)
            }
            // Too close for these bones: as near as they come.
            None => (0..=STEPS)
                .map(step)
                .min_by(|a, b| near(*a).total_cmp(&near(*b)))
                .unwrap_or(0.0),
        }
    };
    let (end, dirs) = curl(a);
    let lean = if end.length() > 1e-12 {
        end.to_angle()
    } else {
        0.0
    };
    // The whole chain swings the short way to point at the target.
    let aim = if far > 1e-9 { goal / far } else { along };
    let swing = if along.dot(aim) < -1.0 + 1e-12 {
        DQuat::from_axis_angle(along.cross(side), std::f64::consts::PI)
    } else {
        DQuat::from_rotation_arc(along, aim)
    };
    let out = chain
        .iter()
        .zip(&base)
        .zip(&dirs)
        .map(|((id, (q, bone)), dir)| {
            let (s, co) = (dir - lean).sin_cos();
            let want = swing * (along * co + side * s);
            let had = swing * bone.normalize();
            let arc = if had.dot(want) < -1.0 + 1e-12 {
                DQuat::from_axis_angle(swing * along.cross(side), std::f64::consts::PI)
            } else {
                DQuat::from_rotation_arc(had, want)
            };
            (id.as_str(), (body * arc * swing * *q).normalize())
        });
    let mut out: Vec<_> = out.collect();
    if *turn {
        let (_, q, _) = pose.world[c.target.as_str()].to_scale_rotation_translation();
        out.push((c.node.as_str(), q.normalize()));
    }
    Ok(out)
}

/// A line for every chain whose end does not meet its target at `pose`.
pub fn out_of_reach(scene: &Scene, pose: &Pose) -> Vec<String> {
    let mut out = Vec::new();
    for (id, c) in &scene.constraints {
        let Rule::Reach { .. } = &c.rule else {
            continue;
        };
        let (gap, _, _) = measure(scene, pose, c);
        if gap > EPS {
            out.push(format!(
                "CONSTRAINT_OUT_OF_REACH: '{}' stops {gap:.3} m from '{}' ({id}): the target is too far for the bones, or closer than they can fold. Move the target or the body, or lengthen the bones.",
                c.node, c.target
            ));
        }
    }
    out
}

/// Rotation part of a parent that turned children can be solved under: equal positive
/// scale on every axis, no shear and no mirroring.
fn similarity(
    node: &crate::model::Node,
    id: &str,
    parent_world: DMat4,
    turns: &[&str],
) -> Result<DQuat, SolveError> {
    let cols = [
        parent_world.x_axis,
        parent_world.y_axis,
        parent_world.z_axis,
    ]
    .map(|c| c.truncate());
    let l = cols.map(|c| c.length());
    let n = cols.map(|c| c.normalize_or_zero());
    let uniform = l[0] > 0.0
        && l.iter()
            .all(|x| x.is_finite() && (x - l[0]).abs() <= 1e-9 * l[0])
        && n[0].dot(n[1]).abs() <= 1e-9
        && n[0].dot(n[2]).abs() <= 1e-9
        && n[1].dot(n[2]).abs() <= 1e-9
        && parent_world.determinant() > 0.0;
    if !uniform {
        let mut e = SolveError::new(
            ErrorCode::ConstraintUnsupported,
            turns[0],
            "node",
            format!("'{id}' is turned by a constraint, but its parent's world transform has unequal or negative scale, so no local rotation gives the wanted world rotation"),
        )
        .id(id)
        .hint("Keep equal positive scale on every axis of a turned node's parents: put non-uniform scale on a child mesh node, or reparent the node.");
        e.info.constraints = turns.iter().map(|s| (*s).to_owned()).collect();
        if let Some(par) = &node.parent {
            e = e.cause(par, "scale");
        }
        return Err(e);
    }
    Ok(DQuat::from_mat3(&DMat3::from_cols(n[0], n[1], n[2])).normalize())
}

/// Same rotation with a non-negative W, so equal rotations store and hash equally.
fn canon(q: DQuat) -> DQuat {
    if q.w < 0.0 {
        -q
    } else {
        q
    }
}

fn angle(a: DVec3, b: DVec3) -> f64 {
    a.cross(b).length().atan2(a.dot(b))
}

fn project(v: DVec3, u: DVec3) -> DVec3 {
    v - u * v.dot(u)
}

/// World rotation with forward (-Z) `f` and top (+Y) `u`, both unit and orthogonal.
fn from_frame(f: DVec3, u: DVec3) -> DQuat {
    DQuat::from_mat3(&DMat3::from_cols(f.cross(u), u, -f)).normalize()
}

/// Largest angle between the axes of `world` and of rotation `q`.
fn rot_error(world: DMat4, q: DQuat) -> f64 {
    let cols = [world.x_axis, world.y_axis, world.z_axis].map(|c| c.truncate().normalize_or_zero());
    [DVec3::X, DVec3::Y, DVec3::Z]
        .iter()
        .zip(cols)
        .map(|(axis, c)| angle(c, q * *axis))
        .fold(0.0, f64::max)
}

/// The world-space top (+Y) an `upright` rule asks for.
fn upright_axis(
    pose: &Pose,
    cid: &str,
    c: &Constraint,
    normal: [f64; 3],
) -> Result<DVec3, SolveError> {
    let m = pose.world[c.target.as_str()];
    let a = DMat3::from_cols(
        m.x_axis.truncate(),
        m.y_axis.truncate(),
        m.z_axis.truncate(),
    );
    let u = a.inverse().transpose() * DVec3::from_array(normal);
    // Relative to the axis lengths, as in `to_local`: a tiny but even scale is fine.
    let norm = a.x_axis.length() * a.y_axis.length() * a.z_axis.length();
    let flat = norm == 0.0 || !norm.is_finite() || (a.determinant() / norm).abs() <= 1e-12;
    if flat || !u.is_finite() || u.length() == 0.0 {
        return Err(SolveError::new(
            ErrorCode::ConstraintSingular,
            cid,
            "target",
            format!(
                "'{}' has a zero scale, so its surface normal is not defined",
                c.target
            ),
        )
        .id(&c.target)
        .cause(&c.target, "scale")
        .hint("Give the target a nonzero scale on every axis."));
    }
    Ok(u.normalize())
}

/// Sampled heading kept by `upright` alone, or yaw's starting heading: the node's forward
/// projected flat against `u`; when it points along `u`, the one its right side implies.
fn kept_forward(q0: DQuat, u: DVec3) -> DVec3 {
    let f = project(q0 * DVec3::NEG_Z, u);
    if f.length() >= 1e-6 {
        f.normalize()
    } else {
        u.cross(project(q0 * DVec3::X, u).normalize())
    }
}

/// The world rotation that the rotation rules `cids` of one node ask for, given the node's
/// solved origin `p` and sampled world rotation `q0`.
fn orient(
    scene: &Scene,
    pose: &Pose,
    cids: &[&str],
    p: DVec3,
    q0: DQuat,
) -> Result<DQuat, SolveError> {
    let rule = |pick: fn(&Rule) -> bool| {
        cids.iter()
            .map(|c| (*c, &*scene.constraints[*c]))
            .find(|(_, c)| pick(&c.rule))
    };
    let toward = |cid: &str, c: &Constraint, u: Option<DVec3>| -> Result<DVec3, SolveError> {
        let t = pose.world[c.target.as_str()].w_axis.truncate();
        let d = match u {
            Some(u) => project(t - p, u),
            None => t - p,
        };
        if d.length() < 1e-6 {
            let msg = if u.is_some() {
                format!("'{}' is straight above or below '{}' (or at it), so there is no heading to face", c.target, c.node)
            } else {
                format!(
                    "'{}' is at the origin of '{}', so there is no direction to aim",
                    c.target, c.node
                )
            };
            return Err(SolveError::new(ErrorCode::ConstraintUnreachable, cid, "target", msg)
                .id(&c.node)
                .hint("Move the target away from the node, or aim at a marker node placed in front of it."));
        }
        Ok(d.normalize())
    };
    if let Some((cid, c)) = rule(|r| matches!(r, Rule::LookAt { .. })) {
        let Rule::LookAt { up } = &c.rule else {
            unreachable!()
        };
        let f = toward(cid, c, None)?;
        let r = f.cross(DVec3::from_array(*up).normalize());
        if r.length() < 1e-6 {
            return Err(SolveError::new(
                ErrorCode::ConstraintUnreachable,
                cid,
                "up",
                format!("'{}' aims along its up direction, so its roll is not defined", c.node),
            )
            .id(&c.node)
            .hint("Give an up direction that is not parallel to the aim, e.g. [0,0,1] for a node looking straight down."));
        }
        let r = r.normalize();
        return Ok(from_frame(f, r.cross(f)));
    }
    let upright = rule(|r| matches!(r, Rule::Upright { .. }));
    let yaw = rule(|r| matches!(r, Rule::Yaw));
    if let Some((cid, c)) = upright {
        let Rule::Upright { normal } = &c.rule else {
            unreachable!()
        };
        let u = upright_axis(pose, cid, c, *normal)?;
        let f = match yaw {
            Some((ycid, yc)) => toward(ycid, yc, Some(u))?,
            None => kept_forward(q0, u),
        };
        return Ok(from_frame(f, u));
    }
    let (ycid, yc) = yaw.expect("a turned node has a rotation rule");
    let f0 = kept_forward(q0, DVec3::Y);
    let f = toward(ycid, yc, Some(DVec3::Y))?;
    let a = f0.cross(f).dot(DVec3::Y).atan2(f0.dot(f));
    Ok((DQuat::from_axis_angle(DVec3::Y, a) * q0).normalize())
}

/// Cameras and lights as the constraints place them at a pose; only the driven ones.
#[derive(Debug, Clone, Default)]
pub struct Views {
    pub cameras: BTreeMap<String, Camera>,
    pub lights: BTreeMap<String, Light>,
}

impl Views {
    /// The scene with its cameras and lights replaced by these.
    pub fn apply(&self, scene: &Scene) -> Scene {
        let mut s = scene.clone();
        for (id, c) in &self.cameras {
            s.cameras.insert(id.clone(), std::sync::Arc::new(c.clone()));
        }
        for (id, l) in &self.lights {
            s.lights.insert(id.clone(), std::sync::Arc::new(l.clone()));
        }
        s
    }

    pub fn is_empty(&self) -> bool {
        self.cameras.is_empty() && self.lights.is_empty()
    }
}

/// The parts of a camera or light that constraints drive: a camera's eye and aim, a spot
/// light's direction.
fn view_slots(c: &Constraint) -> &'static [&'static str] {
    match (c.on, &c.rule) {
        (Follower::Camera, Rule::Frame { .. }) => &["eye", "aim"],
        (Follower::Camera, _) => &["aim"],
        _ => &["direction"],
    }
}

/// Whether cameras or lights depend on the time or on nodes.
pub fn has_views(scene: &Scene) -> bool {
    scene.constraints.values().any(|c| !c.on_node())
        || scene.values.keys().any(|k| scene.lights.contains_key(&k.0))
        || scene.cameras.values().any(|c| !c.moves.is_empty())
        || !scene.carried.is_empty()
}

/// Solve every moving or constrained camera and light against the solved node `pose`.
pub fn solve_views(scene: &Scene, pose: &Pose) -> Result<Views, SolveError> {
    let mut views = Views::default();
    if pose.ticks.is_some() {
        let moving = scene.cameras.iter().filter(|(_, c)| !c.moves.is_empty());
        views.cameras = moving
            .map(|(id, c)| (id.clone(), c.at(pose.ticks)))
            .collect();
        for id in scene.changers(Kind::Light) {
            let now = scene.light_at(id, pose.ticks.unwrap_or(0.0));
            views.lights.extend(now.map(|l| (id.to_owned(), l)));
        }
    }
    for (id, node) in &scene.carried {
        let now = views
            .lights
            .get(id)
            .or_else(|| scene.lights.get(id).map(|l| &**l));
        if let (Some(l), Some(at)) = (now, pose.world.get(node)) {
            let l = l.moved(at);
            views.lights.insert(id.clone(), l);
        }
    }
    let mut writer: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    for (cid, c) in scene.constraints.iter().filter(|(_, c)| !c.on_node()) {
        for slot in view_slots(c) {
            if let Some(prev) = writer.insert((c.node.as_str(), slot), cid) {
                let mut e = SolveError::new(
                    ErrorCode::ConstraintConflict,
                    cid,
                    c.on.field(),
                    format!(
                        "constraints '{prev}' and '{cid}' both drive {}.{slot}",
                        c.node
                    ),
                )
                .id(&c.node)
                .hint(format!(
                    "A camera or light can have one aim. Delete or replace '{prev}'."
                ));
                e.info.constraints = vec![prev.to_string(), cid.clone()];
                e.info.axes = Some((*slot).to_owned());
                return Err(e);
            }
        }
        // A skinned node's origin is not where its mesh is drawn, so aiming at it would
        // point at nothing visible. Framing measures the deformed mesh, so it may target one.
        if matches!(c.rule, Rule::LookAt { .. })
            && scene
                .nodes
                .get(c.target.as_str())
                .is_some_and(|n| n.skin.is_some())
        {
            return Err(SolveError::new(
                ErrorCode::ConstraintUnsupported,
                cid,
                "target",
                format!(
                    "target '{}' of constraint '{cid}' is skinned: its mesh is drawn from its joints, so its own origin does not show where it is",
                    c.target
                ),
            )
            .id(&c.target)
            .hint("Aim at one of its joints (for a head, the head joint), or use constraint.frame, which fits the deformed mesh."));
        }
        let target = pose.world[c.target.as_str()].w_axis.truncate();
        let away = |what: &str, from: DVec3| -> Result<DVec3, SolveError> {
            let d = target - from;
            if d.length() < 1e-9 {
                return Err(SolveError::new(
                    ErrorCode::ConstraintUnreachable,
                    cid,
                    "target",
                    format!(
                        "'{}' is at the {what} of {} '{}', so there is no direction to aim",
                        c.target,
                        c.on.field(),
                        c.node
                    ),
                )
                .id(&c.node)
                .hint("Move the target away, or aim at a marker node placed in front."));
            }
            Ok(d.normalize())
        };
        match c.on {
            Follower::Camera => {
                let mut cam = scene.cameras[c.node.as_str()].at(pose.ticks);
                match &c.rule {
                    Rule::LookAt { up } => {
                        let f = away("eye", DVec3::from_array(cam.eye))?;
                        if f.cross(DVec3::from_array(*up).normalize()).length() < 1e-6 {
                            return Err(SolveError::new(
                                ErrorCode::ConstraintUnreachable,
                                cid,
                                "up",
                                format!("camera '{}' looks along its up direction, so its roll is not defined", c.node),
                            )
                            .id(&c.node)
                            .hint("Give an up direction that is not parallel to the view, e.g. [0,0,-1] to look straight down."));
                        }
                        cam.target = target.to_array();
                        cam.up = *up;
                    }
                    Rule::Frame {
                        direction,
                        up,
                        margin,
                        aspect,
                        bounds,
                    } => {
                        let fit = frame_fit(
                            scene, pose, cid, c, &cam, *direction, *up, *margin, *aspect, *bounds,
                        )?;
                        cam.eye = fit.eye.to_array();
                        cam.ortho_height = fit.ortho_height;
                        cam.target = fit.center.to_array();
                        cam.up = *up;
                        (cam.shift, cam.upright) = ([0.0; 2], false);
                    }
                    _ => unreachable!("only look_at and frame drive cameras"),
                }
                views.cameras.insert(c.node.clone(), cam);
            }
            Follower::Light => {
                let now = views.lights.get(c.node.as_str());
                let mut light = now.unwrap_or(&scene.lights[c.node.as_str()]).clone();
                let (Light::Spot {
                    position,
                    direction,
                    ..
                }
                | Light::Area {
                    position,
                    direction,
                    ..
                }) = &mut light
                else {
                    return Err(SolveError::new(
                        ErrorCode::WrongKind,
                        cid,
                        "light",
                        format!(
                            "'{}' is no longer a spot or area light, so it cannot be aimed",
                            c.node
                        ),
                    )
                    .id(&c.node)
                    .cause(&c.node, "kind")
                    .hint("Keep it a spot or area light, or delete the constraint first."));
                };
                *direction = away("position", DVec3::from_array(*position))?.to_array();
                views.lights.insert(c.node.clone(), light);
            }
            Follower::Node => unreachable!(),
        }
    }
    Ok(views)
}

/// The fit `constraint.frame` asks for at `pose`.
#[allow(clippy::too_many_arguments)]
fn frame_fit(
    scene: &Scene,
    pose: &Pose,
    cid: &str,
    c: &Constraint,
    cam: &Camera,
    direction: [f64; 3],
    up: [f64; 3],
    margin: f64,
    aspect: f64,
    bounds: BoundsMode,
) -> Result<crate::framing::Fit, SolveError> {
    use crate::framing::{fit, select, Clip, FitError, FitParams};
    let nodes = select(scene, &[c.target.as_str()], bounds);
    let boxes: Vec<Aabb> = nodes
        .iter()
        .filter_map(|n| pose.node_bounds(scene, n))
        .filter(|b| !b.is_empty())
        .collect();
    let params = FitParams {
        direction: DVec3::from_array(direction),
        up: DVec3::from_array(up),
        fov_deg: cam.vertical_fov_deg,
        ortho: cam.ortho_height.is_some(),
        aspect,
        margin,
        clip: Clip::Fixed {
            near: cam.near,
            far: cam.far,
        },
    };
    fit(&boxes, &params).map_err(|e| match e {
        FitError::TooDeep { required_far } => SolveError::new(
            ErrorCode::ConstraintUnreachable,
            cid,
            "camera",
            format!(
                "framing '{}' puts its far side {required_far:.4} m from camera '{}', beyond its far clip of {:.4} m",
                c.target, c.node, cam.far
            ),
        )
        .id(&c.node)
        .hint(format!("Recreate the camera with far of at least {required_far:.4}, or frame a smaller subject.")),
        _ => SolveError::new(
            ErrorCode::ConstraintBounds,
            cid,
            "target",
            format!("constraint '{cid}' frames '{}', but it has no visible mesh (with bounds {})", c.target, serde_json::to_value(bounds).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()),
        )
        .id(&c.target)
        .cause(&c.target, "mesh")
        .hint("Frame a node with a visible mesh, or use bounds \"subtree\" for a group."),
    })
}

/// How well solved `views` meet a camera or light constraint: `(error_m, error_rad)`.
pub fn measure_view(
    scene: &Scene,
    pose: &Pose,
    views: &Views,
    c: &Constraint,
) -> (f64, Option<f64>) {
    let target = pose.world[c.target.as_str()].w_axis.truncate();
    match c.on {
        Follower::Camera => {
            let Some(cam) = views.cameras.get(&c.node) else {
                return (f64::INFINITY, None);
            };
            let eye = DVec3::from_array(cam.eye);
            let look = DVec3::from_array(cam.target) - eye;
            match &c.rule {
                Rule::Frame {
                    direction,
                    up,
                    margin,
                    aspect,
                    bounds,
                } => {
                    let base = &scene.cameras[c.node.as_str()].at(pose.ticks);
                    match frame_fit(
                        scene, pose, "", c, base, *direction, *up, *margin, *aspect, *bounds,
                    ) {
                        Ok(f) => (
                            (eye - f.eye).abs().max_element().max(
                                (DVec3::from_array(cam.target) - f.center)
                                    .abs()
                                    .max_element(),
                            ),
                            None,
                        ),
                        Err(_) => (f64::INFINITY, None),
                    }
                }
                _ => (0.0, Some(angle(look, target - eye))),
            }
        }
        _ => match views.lights.get(&c.node).map(|l| l.aim()) {
            Some(Some((p, d))) => (
                0.0,
                Some(angle(DVec3::from_array(d), target - DVec3::from_array(p))),
            ),
            _ => (0.0, Some(f64::INFINITY)),
        },
    }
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
        if let Some(nb) = scene.mesh_bounds(n, &m, ticks) {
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
#[allow(clippy::too_many_arguments)]
fn boxes(
    scene: &Scene,
    pose: &Pose,
    cid: &str,
    c: &Constraint,
    node: &str,
    mode: BoundsMode,
    m0: DMat4,
    ticks: Option<f64>,
) -> Result<(Aabb, Aabb), SolveError> {
    let tn = box_nodes(scene, &c.target, mode);
    let bt = pose_bounds(scene, pose, &tn);
    if bt.is_empty() {
        return Err(empty_box(cid, "target", &c.target, "target", &tn));
    }
    let fnodes = box_nodes(scene, node, mode);
    let bf = bounds_at(scene, &fnodes, m0, ticks);
    if bf.is_empty() {
        return Err(empty_box(cid, "node", node, "node", &fnodes));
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
    node: &str,
    m0: DMat4,
    ticks: Option<f64>,
) -> Result<DVec3, SolveError> {
    let p0 = m0.w_axis.truncate();
    let target_world = || pose.world[c.target.as_str()];
    let target = c.target.as_str();
    match &c.rule {
        Rule::Rest {
            offset,
            gap,
            slide,
            bounds,
        } => {
            let (bt, bf) = boxes(scene, pose, cid, c, node, *bounds, m0, ticks)?;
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
            let (bt, bf) = boxes(scene, pose, cid, c, node, *bounds, m0, ticks)?;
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
            let (bt, bf) = boxes(scene, pose, cid, c, node, *bounds, m0, ticks)?;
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
        Rule::Line {
            nodes,
            axis,
            gap,
            bounds,
        } => {
            let a = axis.index();
            let mut widths = Vec::with_capacity(nodes.len());
            let mut own = (0, 0.0);
            for (j, n) in nodes.iter().enumerate() {
                let m = if n == node {
                    m0
                } else {
                    incoming(scene, pose, n, ticks)
                };
                let fnodes = box_nodes(scene, n, *bounds);
                let b = bounds_at(scene, &fnodes, m, ticks);
                if b.is_empty() {
                    return Err(empty_box(cid, "member", n, &format!("nodes/{j}"), &fnodes));
                }
                widths.push(b.max[a] - b.min[a]);
                if n == node {
                    own = (j, b.min[a]);
                }
            }
            let lows = row_lows(target_world().w_axis.truncate()[a], &widths, *gap);
            let mut d = DVec3::ZERO;
            d[a] = lows[own.0] - own.1;
            Ok(d)
        }
        Rule::Circle {
            nodes,
            radius,
            start_deg,
        } => {
            let k = nodes.iter().position(|n| n == node).unwrap_or(0);
            let want = ring_point(
                target_world().w_axis.truncate(),
                *radius,
                *start_deg,
                k,
                nodes.len(),
            );
            Ok(DVec3::new(want.x - p0.x, 0.0, want.z - p0.z))
        }
        Rule::LookAt { .. }
        | Rule::Upright { .. }
        | Rule::Yaw
        | Rule::Reach { .. }
        | Rule::Frame { .. } => Ok(DVec3::ZERO),
    }
}

/// World matrix of `id` before its own constraints: its solved parent times its sampled
/// local transform.
fn incoming(scene: &Scene, pose: &Pose, id: &str, ticks: Option<f64>) -> DMat4 {
    let node = &scene.nodes[id];
    let pw = node
        .parent
        .as_ref()
        .and_then(|p| pose.world.get(p).copied())
        .unwrap_or(DMat4::IDENTITY);
    pw * local_at(scene, id, node.local, ticks).matrix()
}

/// Low faces of a row of `widths` with `gap` between neighbours, centred on `centre`.
fn row_lows(centre: f64, widths: &[f64], gap: f64) -> Vec<f64> {
    let total = widths.iter().sum::<f64>() + gap * (widths.len() - 1) as f64;
    let mut at = centre - total / 2.0;
    widths
        .iter()
        .map(|w| {
            let low = at;
            at += w + gap;
            low
        })
        .collect()
}

/// Where member `k` of `n` sits on a ring: angle 0 at +X, positive toward -Z.
fn ring_point(centre: DVec3, radius: f64, start_deg: f64, k: usize, n: usize) -> DVec3 {
    let theta =
        start_deg.rem_euclid(360.0).to_radians() + std::f64::consts::TAU * k as f64 / n as f64;
    DVec3::new(
        centre.x + radius * theta.cos(),
        centre.y,
        centre.z - radius * theta.sin(),
    )
}

/// How well `pose` meets constraint `c`: `(error_m, gap_m, error_rad)`.
pub fn measure(scene: &Scene, pose: &Pose, c: &Constraint) -> (f64, Option<f64>, Option<f64>) {
    if !c.on_node() {
        return (0.0, None, None);
    }
    if let Rule::Reach { turn, .. } = &c.rule {
        let at = |id: &str| pose.world.get(id).copied().unwrap_or(DMat4::IDENTITY);
        let (end, goal) = (at(&c.node), at(&c.target));
        let gap = (end.w_axis - goal.w_axis).truncate().length();
        let (_, q, _) = goal.to_scale_rotation_translation();
        return (gap, None, turn.then(|| rot_error(end, q.normalize())));
    }
    if c.turns() != [false, false] {
        return (0.0, None, Some(measure_turn(scene, pose, c)));
    }
    let (e, g) = measure_move(scene, pose, c);
    (e, g, None)
}

/// Angle error of a rotation rule at `pose` (infinite when its aim is undefined).
fn measure_turn(scene: &Scene, pose: &Pose, c: &Constraint) -> f64 {
    let Some(m) = pose.world.get(c.node.as_str()).copied() else {
        return f64::INFINITY;
    };
    let p = m.w_axis.truncate();
    let top = m.y_axis.truncate().normalize_or_zero();
    let fwd = -m.z_axis.truncate().normalize_or_zero();
    let t = pose.world[c.target.as_str()].w_axis.truncate();
    let upright = |node: &str| {
        scene.constraints.iter().find_map(|(id, k)| match &k.rule {
            Rule::Upright { normal } if k.node == node => upright_axis(pose, id, k, *normal).ok(),
            _ => None,
        })
    };
    match &c.rule {
        Rule::LookAt { up } => {
            let f = (t - p).normalize_or_zero();
            let r = f.cross(DVec3::from_array(*up).normalize());
            if f == DVec3::ZERO || r.length() < 1e-6 {
                return f64::INFINITY;
            }
            let u = r.normalize().cross(f);
            angle(fwd, f).max(angle(top, u))
        }
        Rule::Upright { normal } => match upright_axis(pose, "", c, *normal) {
            Ok(u) => angle(top, u),
            Err(_) => f64::INFINITY,
        },
        Rule::Yaw => {
            let u = upright(&c.node).unwrap_or(DVec3::Y);
            let want = project(t - p, u);
            let have = project(fwd, u);
            if want.length() < 1e-6 {
                return f64::INFINITY;
            }
            if have.length() < 1e-6 {
                // Facing along the axis: compare the right side instead.
                let r = m.x_axis.truncate().normalize_or_zero();
                return angle(project(r, u), want.normalize().cross(u));
            }
            angle(have, want)
        }
        _ => 0.0,
    }
}

fn measure_move(scene: &Scene, pose: &Pose, c: &Constraint) -> (f64, Option<f64>) {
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
        Rule::Line {
            nodes,
            axis,
            gap,
            bounds,
        } => {
            let a = axis.index();
            let bs: Vec<Aabb> = nodes
                .iter()
                .map(|n| pose_bounds(scene, pose, &box_nodes(scene, n, *bounds)))
                .collect();
            if bs.iter().any(Aabb::is_empty) {
                return (f64::INFINITY, None);
            }
            let widths: Vec<f64> = bs.iter().map(|b| b.max[a] - b.min[a]).collect();
            let lows = row_lows(pt.w_axis.truncate()[a], &widths, *gap);
            let err = bs
                .iter()
                .zip(&lows)
                .map(|(b, l)| (b.min[a] - l).abs())
                .fold(0.0, f64::max);
            let smallest = bs
                .windows(2)
                .map(|w| w[1].min[a] - w[0].max[a])
                .fold(f64::INFINITY, f64::min);
            (err, Some(smallest))
        }
        Rule::Circle {
            nodes,
            radius,
            start_deg,
        } => {
            let err = nodes
                .iter()
                .enumerate()
                .map(|(k, n)| {
                    let want =
                        ring_point(pt.w_axis.truncate(), *radius, *start_deg, k, nodes.len());
                    let got = world(n).w_axis.truncate();
                    (got.x - want.x).abs().max((got.z - want.z).abs())
                })
                .fold(0.0, f64::max);
            (err, None)
        }
        Rule::LookAt { .. }
        | Rule::Upright { .. }
        | Rule::Yaw
        | Rule::Reach { .. }
        | Rule::Frame { .. } => (0.0, None),
    }
}

/// The constraint as an op a caller can send again, with defaults left out.
pub fn to_op(id: &str, c: &Constraint) -> serde_json::Value {
    use serde_json::json;
    let mut o = json!({"op": c.op_name(), "id": id});
    match &c.rule {
        Rule::Line { nodes, .. } | Rule::Circle { nodes, .. } => o["nodes"] = json!(nodes),
        _ => o[c.on.field()] = json!(c.node),
    }
    o["target"] = json!(c.target);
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
        Rule::LookAt { up } => {
            if *up != [0.0, 1.0, 0.0] {
                o["up"] = json!(up);
            }
        }
        Rule::Upright { normal } => {
            if *normal != [0.0, 1.0, 0.0] {
                o["normal"] = json!(normal);
            }
        }
        Rule::Yaw => {}
        Rule::Reach { chain, bend, turn } => {
            if chain.len() != 2 {
                o["bones"] = json!(chain.len());
            }
            if let Some(b) = bend {
                o["bend"] = json!(b);
            }
            if *turn {
                o["turn"] = json!(true);
            }
        }
        Rule::Line {
            axis, gap, bounds, ..
        } => {
            if *axis != Axis::X {
                o["axis"] = json!(axis);
            }
            if *gap != 0.0 {
                o["gap"] = json!(gap);
            }
            bounds_of(&mut o, bounds);
        }
        Rule::Circle {
            radius, start_deg, ..
        } => {
            o["radius"] = json!(radius);
            if *start_deg != 0.0 {
                o["start_deg"] = json!(start_deg);
            }
        }
        Rule::Frame {
            direction,
            up,
            margin,
            aspect,
            bounds,
        } => {
            if *direction != [0.0, 0.5, 1.0] {
                o["direction"] = json!(direction);
            }
            if *up != [0.0, 1.0, 0.0] {
                o["up"] = json!(up);
            }
            if *margin != 0.15 {
                o["margin"] = json!(margin);
            }
            if *aspect != 1.0 {
                o["aspect"] = json!(aspect);
            }
            bounds_of(&mut o, bounds);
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

    fn scene(ops: &[&str]) -> Scene {
        let mut s = Scene::default();
        let mut ch = Changes::default();
        for (i, op) in ops.iter().enumerate() {
            apply_op(&mut s, &serde_json::from_str(op).unwrap(), i, &mut ch).unwrap();
        }
        s
    }

    fn at(pose: &Pose, id: &str) -> glam::DVec3 {
        pose.world[id].w_axis.truncate()
    }

    const LEG: [&str; 5] = [
        r#"{"op":"node.create","id":"body","translation":[0,1,0],"rotation_euler_deg":[0,90,0]}"#,
        r#"{"op":"node.create","id":"hip","parent":"body"}"#,
        r#"{"op":"node.create","id":"knee","parent":"hip","translation":[0,-0.5,0]}"#,
        r#"{"op":"node.create","id":"foot","parent":"knee","translation":[0,-0.4,0]}"#,
        r#"{"op":"node.create","id":"mark","translation":[0.3,0.4,0.1],"rotation_euler_deg":[0,30,10]}"#,
    ];

    /// Two bones: the end meets the target, bones keep their length, and the knee is where
    /// the law of cosines puts it, on the side asked for.
    #[test]
    fn a_leg_reaches_its_mark() {
        let mut ops = LEG.to_vec();
        ops.push(r#"{"op":"constraint.reach","id":"step","node":"foot","target":"mark","bend":[0,0,1],"turn":true}"#);
        let s = scene(&ops);
        let pose = super::solve(&s, None).unwrap();
        let (hip, knee, foot) = (at(&pose, "hip"), at(&pose, "knee"), at(&pose, "foot"));
        let mark = at(&pose, "mark");
        assert!((foot - mark).length() < 1e-9, "{foot} {mark}");
        assert!((knee.distance(hip) - 0.5).abs() < 1e-12);
        assert!((knee.distance(foot) - 0.4).abs() < 1e-12);
        let d = hip.distance(mark);
        let along = (0.25 + d * d - 0.16) / (2.0 * d);
        let dir = (mark - hip) / d;
        assert!(((knee - hip).dot(dir) - along).abs() < 1e-9);
        // The body is turned a quarter: its +Z is the world's +X.
        let out = (knee - hip) - dir * along;
        assert!(out.x > 0.1 && out.x > 2.0 * out.z.abs(), "{out}");
        let (e, _, rad) = super::measure(&s, &pose, &s.constraints["step"]);
        assert!(e < 1e-9 && rad.unwrap() < 1e-9, "{e} {rad:?}");
        assert!(super::out_of_reach(&s, &pose).is_empty());
    }

    /// A target too far away is pointed at, and reported.
    #[test]
    fn too_far_is_straight_and_said() {
        let mut ops = LEG.to_vec();
        ops.push(r#"{"op":"node.update","id":"mark","translation":[0,1,3]}"#);
        ops.push(
            r#"{"op":"constraint.reach","id":"step","node":"foot","target":"mark","bend":[0,0,1]}"#,
        );
        let s = scene(&ops);
        let pose = super::solve(&s, None).unwrap();
        assert!((at(&pose, "foot") - glam::DVec3::new(0.0, 1.0, 0.9)).length() < 1e-9);
        let said = super::out_of_reach(&s, &pose);
        assert!(
            said.len() == 1 && said[0].contains("stops 2.100 m"),
            "{said:?}"
        );
    }

    /// A chain built straight does not say which way it bends; one built bent does.
    #[test]
    fn the_bend_comes_from_the_pose_or_is_asked_for() {
        let mut ops = LEG.to_vec();
        ops.push(r#"{"op":"constraint.reach","id":"step","node":"foot","target":"mark"}"#);
        let e = super::solve(&scene(&ops), None).unwrap_err();
        assert_eq!(e.field.as_deref(), Some("bend"));
        ops.push(r#"{"op":"node.update","id":"knee","rotation_euler_deg":[20,0,0]}"#);
        let bent = super::solve(&scene(&ops), None).unwrap();
        // Shin turned +20 about X: the foot goes back (-Z), so the knee is in front (+Z).
        ops.pop();
        ops[5] =
            r#"{"op":"constraint.reach","id":"step","node":"foot","target":"mark","bend":[0,0,1]}"#;
        let asked = super::solve(&scene(&ops), None).unwrap();
        let gap = at(&bent, "knee").distance(at(&asked, "knee"));
        assert!(at(&bent, "foot").distance(at(&bent, "mark")) < 1e-9);
        assert!(gap < 0.08, "{gap}");
    }

    /// Long chains of uneven bones, all over the place: always the end on the target, bones
    /// their own length, and a small step of the target a small step of every joint.
    #[test]
    fn long_chains_reach_everywhere_and_move_smoothly() {
        let mut ops: Vec<String> = vec![r#"{"op":"node.create","id":"j0","scale":[2,2,2]}"#.into()];
        let lengths = [0.5, 0.4, 0.45, 0.3, 0.2];
        for (i, l) in lengths.iter().enumerate() {
            ops.push(format!(
                r#"{{"op":"node.create","id":"j{}","parent":"j{i}","translation":[{l},0,0]}}"#,
                i + 1
            ));
        }
        ops.push(r#"{"op":"node.create","id":"mark"}"#.into());
        ops.push(r#"{"op":"track.set","node":"mark","path":"translation","keys":[[0,[3,0.5,0]],[60,[-1,2,1]],[120,[0.4,0.3,-1.2]],[180,[3,-1,0.5]]]}"#.into());
        ops.push(r#"{"op":"constraint.reach","id":"r","node":"j5","target":"mark","bones":5,"bend":[0,1,0]}"#.into());
        let refs: Vec<&str> = ops.iter().map(String::as_str).collect();
        let s = scene(&refs);
        let mut last: Option<Vec<glam::DVec3>> = None;
        for k in 0..=1800 {
            let pose = super::solve(&s, Some(Scene::frame_to_ticks(f64::from(k) * 0.1))).unwrap();
            let p: Vec<_> = (0..6).map(|i| at(&pose, &format!("j{i}"))).collect();
            assert!(p[5].distance(at(&pose, "mark")) < 1e-9, "step {k}");
            for (i, l) in lengths.iter().enumerate() {
                assert!((p[i].distance(p[i + 1]) - 2.0 * l).abs() < 1e-9);
            }
            if let Some(q) = &last {
                let jump = p
                    .iter()
                    .zip(q)
                    .map(|(a, b)| a.distance(*b))
                    .fold(0.0, f64::max);
                assert!(jump < 0.08, "step {k}: {jump}");
            }
            last = Some(p);
        }
    }

    /// A dog's hind leg folds as it was built: hock back, knee forward.
    #[test]
    fn a_zigzag_leg_folds_as_a_zigzag() {
        let s = scene(&[
            r#"{"op":"node.create","id":"a","translation":[0,1,0]}"#,
            r#"{"op":"node.create","id":"b","parent":"a","translation":[0,-0.3,0.15]}"#,
            r#"{"op":"node.create","id":"c","parent":"b","translation":[0,-0.3,-0.25]}"#,
            r#"{"op":"node.create","id":"d","parent":"c","translation":[0,-0.3,0.1]}"#,
            r#"{"op":"node.create","id":"mark","translation":[0,0.5,0]}"#,
            r#"{"op":"constraint.reach","id":"r","node":"d","target":"mark","bones":3}"#,
        ]);
        let pose = super::solve(&s, None).unwrap();
        assert!(at(&pose, "d").distance(at(&pose, "mark")) < 1e-9);
        let (b, c) = (at(&pose, "b"), at(&pose, "c"));
        assert!(b.z > 0.1 && c.z < -0.1, "{b} {c}");
    }

    #[test]
    fn a_chain_is_not_pulled_two_ways() {
        let mut ops = LEG.to_vec();
        ops.push(
            r#"{"op":"constraint.reach","id":"step","node":"foot","target":"mark","bend":[0,0,1]}"#,
        );
        for (more, word) in [
            (
                r#"{"op":"constraint.look_at","id":"z","node":"knee","target":"mark"}"#,
                "both drive knee",
            ),
            (
                r#"{"op":"constraint.offset","id":"z","node":"foot","target":"mark","offset":[0,0,0]}"#,
                "moves 'foot'",
            ),
            (
                r#"{"op":"node.update","id":"foot","parent":"hip"}"#,
                "no longer hangs",
            ),
            (
                r#"{"op":"node.update","id":"mark","parent":"foot"}"#,
                "form a loop",
            ),
        ] {
            ops.push(more);
            let e = super::solve(&scene(&ops), None).unwrap_err();
            assert!(e.info.message.contains(word), "{:?}", e.info);
            ops.pop();
        }
    }
}
