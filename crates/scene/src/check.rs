//! The `check` output: a review of the scene for problems an agent cannot easily see
//! in a render or an inspect report, each with the ops that fix it when the fix is
//! unambiguous. Everything here is geometric and deterministic.
//!
//! Conventions: the floor is y = 0; lengths below [`TOL`] count as touching.

use std::collections::{BTreeMap, BTreeSet};

use engine3d_geometry::csg::{self, BoolOp, Tris};
use engine3d_geometry::Aabb;
use engine3d_protocol::{self as p, Issue, NodeUpdate, Op, Severity};
use glam::{DMat4, DVec3};

use crate::eval::Pose;
use crate::model::{Kind, Scene};

/// Gap, in metres, below which two surfaces count as touching.
pub const TOL: f64 = 0.002;
/// At most this many overlapping pairs get an exact intersection volume.
const MAX_EXACT_PAIRS: usize = 200;

/// Points of a skinned mesh that are looked at for whether they are inside another.
const MAX_POINTS: usize = 300;

struct Item<'a> {
    id: &'a str,
    bounds: Aabb,
    /// World-space triangles of a closed, unskinned mesh, for exact overlap volumes.
    solid: Option<(Tris, f64)>,
    /// World-space points of a skinned mesh as it is posed.
    points: Option<Vec<DVec3>>,
}

pub fn check(scene: &Scene, req: &p::CheckRequest) -> Result<p::CheckReport, p::ErrorInfo> {
    let mut ids: Vec<&str> = Vec::new();
    match &req.nodes {
        Some(list) => {
            for (i, id) in list.iter().enumerate() {
                if !scene.nodes.contains_key(id) {
                    let mut e = p::ErrorInfo::new(
                        p::ErrorCode::UnknownNode,
                        format!("no node named '{id}'"),
                    )
                    .with_path(format!("/nodes/{i}"))
                    .with_id(id);
                    e.candidates = crate::ops::suggest(id, scene.ids_of(Kind::Node));
                    return Err(e);
                }
                let mut stack = vec![id.as_str()];
                while let Some(c) = stack.pop() {
                    ids.push(c);
                    stack.extend(scene.nodes[c].children.iter().map(String::as_str));
                }
            }
        }
        None => ids = scene.nodes_in_order(),
    }
    let mut seen = BTreeSet::new();
    ids.retain(|id| seen.insert(*id));
    let eligible = |id: &&str| scene.effectively_visible(id) && scene.nodes[*id].mesh.is_some();
    ids.retain(eligible);
    // Support and contact depend on the whole scene, so a filter only selects which
    // findings are reported: a lamp checked alone still rests on its table.
    let selected: BTreeSet<&str> = ids.iter().copied().collect();
    if req.nodes.is_some() {
        ids = scene.nodes_in_order();
        ids.retain(eligible);
    }
    let posed = scene.posed(req.frame.map(|f| f as f64));
    let scene: &Scene = &posed;
    let pose =
        Pose::try_evaluate_nodes(scene, req.frame.map(|f| f as f64), &ids).map_err(|mut e| {
            if req.frame.is_some() {
                e.path = Some("/frame".into());
            }
            e
        })?;

    let mut issues = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    let mut tiny = Vec::new();
    for &id in &ids {
        let Some(b) = pose.node_bounds(scene, id).filter(|b| !b.is_empty()) else {
            continue;
        };
        if (b.max - b.min).max_element() < 1e-3 {
            if selected.contains(id) {
                tiny.push(id.to_owned());
            }
            continue;
        }
        let node = &scene.nodes[id];
        // A picture stuck to something lies on it, as it should.
        if node.one && node.mesh.is_some() {
            continue;
        }
        let asset = node.mesh.as_ref().and_then(|m| scene.meshes.get(m));
        let solid = asset
            .filter(|a| a.topology.closed_manifold && node.skin.is_none())
            .and_then(|a| {
                let world = pose.world.get(id).copied().unwrap_or(DMat4::IDENTITY);
                let mesh = a.mesh.transformed(&world);
                let v = mesh.volume().abs();
                (v > 0.0).then(|| (csg::to_tris(&mesh), v))
            });
        items.push(Item {
            id,
            bounds: b,
            solid,
            points: pose.skinned_positions(scene, id),
        });
    }
    if !tiny.is_empty() {
        issues.push(Issue {
            code: "TINY".into(),
            severity: Severity::Warning,
            message: format!(
                "{} smaller than 1 mm in every direction, so it will not show in renders \
                 (a scale of 0, or a size in millimetres instead of metres?)",
                plural(&tiny, "is", "are")
            ),
            nodes: tiny,
            fix: vec![],
        });
    }

    overlaps(scene, &items, &selected, &mut issues);
    let floor = match req.floor {
        None | Some(p::Floor::Is(true)) => Some(0.0),
        Some(p::Floor::At(h)) if h.is_finite() => Some(h),
        Some(_) => None,
    };
    if let Some(floor) = floor {
        support(scene, &items, floor, &mut issues);
    }
    issues.retain(|i| i.nodes.is_empty() || i.nodes.iter().any(|n| selected.contains(n.as_str())));
    for i in &mut issues {
        withhold_fix(scene, &selected, i);
    }

    // Open meshes: fine to draw, but not solids (booleans, volume, 3D printing).
    let mut open: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    // Ready-made ones have openings where they need them.
    let own = |it: &&Item| selected.contains(it.id) && made_as(scene, it.id).is_none();
    for it in items.iter().filter(own) {
        let m = scene.nodes[it.id].mesh.as_deref().unwrap_or_default();
        if scene
            .meshes
            .get(m)
            .is_some_and(|a| !a.topology.closed_manifold)
        {
            open.entry(m).or_default().push(it.id.to_owned());
        }
    }
    for (mesh, nodes) in open {
        issues.push(Issue {
            code: "OPEN_MESH".into(),
            severity: Severity::Info,
            message: format!(
                "mesh '{mesh}' is not a closed solid (it has holes or loose edges): it renders, \
                 but booleans, volume and 3D printing need closed meshes"
            ),
            nodes,
            fix: vec![],
        });
    }

    let plain: Vec<String> = items
        .iter()
        .filter(|it| selected.contains(it.id))
        .filter(|it| {
            // The first is that of the faces with no material of their own.
            let first = scene.material_parts(it.id).first().and_then(|p| p.0);
            first.is_none_or(|m| !scene.materials.contains_key(m))
        })
        .map(|it| it.id.to_owned())
        .collect();
    if !plain.is_empty() {
        issues.push(Issue {
            code: "DEFAULT_MATERIAL".into(),
            severity: Severity::Info,
            message: format!(
                "{} the default grey material; give {} a material.create colour for a finished look",
                plural(&plain, "uses", "use"),
                if plain.len() == 1 { "it" } else { "them" }
            ),
            nodes: plain,
            fix: vec![],
        });
    }

    issues.sort_by_key(|i| i.severity);
    shorten(&mut issues);
    issues.sort_by_key(|i| i.severity);
    Ok(p::CheckReport {
        nodes_checked: selected.len(),
        issues,
    })
}

/// Drop a fix that would move a node outside the selection, or a node a constraint
/// places or reads (that fix belongs to the constraint, not to node.update).
fn withhold_fix(scene: &Scene, selected: &BTreeSet<&str>, issue: &mut Issue) {
    if issue.fix.is_empty() {
        return;
    }
    let mut blocking: Vec<String> = Vec::new();
    let mut outside = false;
    for op in &issue.fix {
        let Op::NodeUpdate(u) = op else { continue };
        if !selected.contains(u.id.as_str()) {
            outside = true;
        }
        // The node, or anything below it, is placed by a constraint or read by one.
        let mut stack = vec![u.id.as_str()];
        while let Some(n) = stack.pop() {
            for c in scene.constraints_naming(n) {
                if !blocking.iter().any(|b| b == c) {
                    blocking.push(c.to_owned());
                }
            }
            if let Some(node) = scene.nodes.get(n) {
                stack.extend(node.children.iter().map(String::as_str));
            }
        }
    }
    if !blocking.is_empty() {
        blocking.sort();
        let many = blocking.len() > 1;
        issue.message.push_str(&format!(
            "; no fix is offered because constraint{} {} place{} or read{} these nodes: inspect {} and change the constraint instead, or leave it if it is meant to be there",
            if many { "s" } else { "" },
            blocking.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(", "),
            if many { "" } else { "s" },
            if many { "" } else { "s" },
            if many { "them" } else { "it" },
        ));
        issue.fix.clear();
    } else if outside {
        issue.fix.clear();
    }
}

fn plural(nodes: &[String], one: &str, many: &str) -> String {
    match nodes {
        [n] => format!("'{n}' {one}"),
        _ => format!("{} nodes {many}", nodes.len()),
    }
}

/// Depth of overlap of two boxes on each axis (negative: a gap).
fn overlap(a: &Aabb, b: &Aabb) -> DVec3 {
    a.max.min(b.max) - a.min.max(b.min)
}

fn tris_volume(t: &Tris) -> f64 {
    let mut v = 0.0;
    for tri in &t.triangles {
        let [a, b, c] = tri.map(|i| DVec3::from_array(t.positions[i as usize]));
        v += a.dot(b.cross(c));
    }
    (v / 6.0).abs()
}

/// Pairs of objects that pass through each other, by exact intersection volume where
/// both are closed solids, else by bounding-box overlap.
fn overlaps(scene: &Scene, items: &[Item], selected: &BTreeSet<&str>, issues: &mut Vec<Issue>) {
    let kernel = csg::default_kernel();
    let mut exact_budget = MAX_EXACT_PAIRS;
    let mut skipped = 0usize;
    for i in 0..items.len() {
        for j in i + 1..items.len() {
            let (a, b) = (&items[i], &items[j]);
            if !selected.contains(a.id) && !selected.contains(b.id) {
                continue;
            }
            let o = overlap(&a.bounds, &b.bounds);
            if o.min_element() <= TOL || is_land(a) || is_land(b) {
                continue;
            }
            // Parts of one ready-made thing.
            if made_as(scene, a.id).is_some_and(|t| made_as(scene, b.id) == Some(t)) {
                continue;
            }
            let (va, vb) = (a.solid.as_ref().map(|s| s.1), b.solid.as_ref().map(|s| s.1));
            // Same box and same volume: a duplicate. Decided before any kernel call,
            // because coincident surfaces are the kernels' hardest input.
            let same_box = (a.bounds.min - b.bounds.min).abs().max_element() <= TOL
                && (a.bounds.max - b.bounds.max).abs().max_element() <= TOL;
            if same_box
                && va
                    .zip(vb)
                    .is_none_or(|(x, y)| (x - y).abs() <= x.max(y) * 0.02)
            {
                issues.push(Issue {
                    code: "COINCIDENT".into(),
                    severity: Severity::Error,
                    message: format!(
                        "'{}' and '{}' occupy the same space: a duplicate, which renders \
                         as flickering surfaces; delete one or move it",
                        a.id, b.id
                    ),
                    nodes: vec![a.id.to_owned(), b.id.to_owned()],
                    fix: vec![],
                });
                continue;
            }
            let box_volume = o.x * o.y * o.z;
            // Solids that fill their bounding box (axis-aligned boxes, the common case)
            // overlap exactly by the boxes' overlap: no kernel needed.
            let boxy = |it: &Item, v: Option<f64>| {
                let d = it.bounds.max - it.bounds.min;
                v.is_some_and(|v| (d.x * d.y * d.z - v).abs() <= v * 1e-3)
            };
            let exact = match (&a.solid, &b.solid, kernel) {
                _ if boxy(a, va) && boxy(b, vb) => Some(box_volume),
                (Some((ta, _)), Some((tb, _)), Some(k)) if exact_budget > 0 => {
                    exact_budget -= 1;
                    k.run(BoolOp::Intersection, ta, std::slice::from_ref(tb))
                        .ok()
                        .map(|t| tris_volume(&t))
                        // A result larger than the boxes allow is a kernel failure.
                        .filter(|v| *v <= box_volume * 1.001 + 1e-12)
                }
                (Some(_), Some(_), Some(_)) => {
                    skipped += 1;
                    None
                }
                _ => None,
            };
            let nodes = vec![a.id.to_owned(), b.id.to_owned()];
            let nested = above(scene, a.id, b.id) || above(scene, b.id, a.id);
            let joined = nested || top(scene, a.id) == top(scene, b.id);
            match (exact, va, vb) {
                (Some(v), Some(va), Some(vb)) => {
                    let small = va.min(vb);
                    if v <= small * 1e-4 {
                        continue; // touching or grazing
                    }
                    let share = v / small;
                    if v >= va.max(vb) * 0.98 && (va - vb).abs() <= va.max(vb) * 0.02 {
                        issues.push(Issue {
                            code: "COINCIDENT".into(),
                            severity: Severity::Error,
                            message: format!(
                                "'{}' and '{}' occupy the same space: a duplicate, which renders \
                                 as flickering surfaces; delete one or move it",
                                a.id, b.id
                            ),
                            nodes,
                            fix: vec![],
                        });
                    } else {
                        let fix = rest_on(scene, a, b).or_else(|| rest_on(scene, b, a));
                        issues.push(Issue {
                            code: "INTERSECTING".into(),
                            severity: if share > 0.02 && !joined {
                                Severity::Warning
                            } else {
                                Severity::Info
                            },
                            message: format!(
                                "'{}' and '{}' pass through each other: {:.0}% of the smaller \
                                 one is inside the other{}",
                                a.id,
                                b.id,
                                share * 100.0,
                                if joined && !nested {
                                    " (parts of one object: taken as an intended joint)"
                                } else if joined {
                                    " (one is the other's parent: taken as an intended joint)"
                                } else if share > 0.02 {
                                    if fix.is_some() {
                                        "; the fix lifts the upper one to rest on the lower. If \
                                         they are parts of one object, make one the parent of \
                                         the other instead"
                                    } else {
                                        ". If they are parts of one object, make one the parent \
                                         of the other"
                                    }
                                } else {
                                    " (a small overlap, often an intended joint)"
                                }
                            ),
                            nodes,
                            fix: fix.filter(|_| share > 0.02 && !joined).unwrap_or_default(),
                        });
                    }
                }
                _ => {
                    // No exact volume: report the bounding-box overlap.
                    let bv = box_volume;
                    let size = |b: &Aabb| {
                        let d = b.max - b.min;
                        d.x * d.y * d.z
                    };
                    let (sa, sb) = (size(&a.bounds), size(&b.bounds));
                    // Things on a hill are always inside the hill's box: it says nothing.
                    let open = |id: &str| {
                        let n = &scene.nodes[id];
                        let mesh = n.mesh.as_ref().and_then(|m| scene.meshes.get(m));
                        n.skin.is_none() && mesh.is_some_and(|m| !m.topology.closed_manifold)
                    };
                    // Nor does one box round many small parts, such as the panes of a whole house.
                    let sparse = |b: &Item, size: f64| {
                        b.solid.as_ref().is_some_and(|(_, v)| *v < 0.05 * size)
                    };
                    let hollow = |b: &Item, size: f64| open(b.id) || sparse(b, size);
                    if (sa > 8.0 * sb && hollow(a, sa)) || (sb > 8.0 * sa && hollow(b, sb)) {
                        continue;
                    }
                    // Nor does the box of walls round someone in a room: count their points
                    // that are inside the walls themselves.
                    let within = match (&a.points, &a.solid, &b.points, &b.solid) {
                        (Some(p), _, _, Some((t, _))) => Some((a.id, p, b.id, t)),
                        (_, Some((t, _)), Some(p), _) => Some((b.id, p, a.id, t)),
                        _ => None,
                    };
                    if let Some((who, points, what, solid)) = within {
                        let share = inside(points, solid);
                        if share > 0.02 {
                            issues.push(Issue {
                                code: "INTERSECTING".into(),
                                severity: if share > 0.25 && !joined {
                                    Severity::Warning
                                } else {
                                    Severity::Info
                                },
                                message: format!(
                                    "{:.0}% of '{who}' is inside '{what}'",
                                    share * 100.0
                                ),
                                nodes,
                                fix: vec![],
                            });
                        }
                        continue;
                    }
                    let share = bv / sa.min(sb).max(1e-12);
                    issues.push(Issue {
                        code: "INTERSECTING".into(),
                        severity: if share > 0.25 && !joined {
                            Severity::Warning
                        } else {
                            Severity::Info
                        },
                        message: format!(
                            "the bounding boxes of '{}' and '{}' overlap by {:.3} x {:.3} x {:.3} m \
                             (an estimate: no exact volume for open, skinned or unmeasured meshes)",
                            a.id, b.id, o.x, o.y, o.z
                        ),
                        nodes,
                        fix: vec![],
                    });
                }
            }
        }
    }
    if skipped > 0 {
        issues.push(Issue {
            code: "INTERSECTING".into(),
            severity: Severity::Info,
            message: format!(
                "{skipped} more overlapping pairs were not measured (limit {MAX_EXACT_PAIRS}); \
                 check fewer nodes at a time"
            ),
            nodes: vec![],
            fix: vec![],
        });
    }
}

/// The share of some points that lie inside a solid: where its surface goes round them.
fn inside(points: &[DVec3], solid: &Tris) -> f64 {
    let step = points.len().div_ceil(MAX_POINTS).max(1);
    let corners: Vec<DVec3> = solid
        .positions
        .iter()
        .map(|p| DVec3::from_array(*p))
        .collect();
    let box_ = corners
        .iter()
        .fold(Aabb::EMPTY, |b, p| b.union(&Aabb { min: *p, max: *p }));
    let (mut all, mut within) = (0usize, 0usize);
    for p in points.iter().step_by(step) {
        all += 1;
        if p.cmplt(box_.min).any() || p.cmpgt(box_.max).any() {
            continue;
        }
        let mut angle = 0.0;
        for t in &solid.triangles {
            let [a, b, c] = t.map(|i| corners[i as usize] - *p);
            let (la, lb, lc) = (a.length(), b.length(), c.length());
            let under = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
            angle += a.dot(b.cross(c)).atan2(under);
        }
        // Twice this is the angle the surface is seen under: a full turn from inside.
        if angle.abs() > std::f64::consts::PI {
            within += 1;
        }
    }
    within as f64 / all.max(1) as f64
}

/// The ready-made thing a node is a part of.
fn made_as<'a>(scene: &'a Scene, id: &'a str) -> Option<&'a str> {
    let up = |id: &&str| scene.nodes.get(*id).and_then(|n| n.parent.as_deref());
    std::iter::successors(Some(id), up).find(|p| scene.nodes.get(*p).is_some_and(|n| n.one))
}

/// The outermost parent of a node, or itself.
fn top<'a>(scene: &'a Scene, id: &'a str) -> &'a str {
    let up = |id: &&str| scene.nodes.get(*id).and_then(|n| n.parent.as_deref());
    std::iter::successors(Some(id), up).last().unwrap_or(id)
}

/// Of many alike the first, and how many more there are: hundreds of planks that touch say no
/// more than ten.
fn shorten(issues: &mut Vec<Issue>) {
    const MOST: usize = 10;
    let mut seen: Vec<(String, Severity, usize)> = Vec::new();
    issues.retain(|i| {
        let k = seen.iter().position(|s| s.0 == i.code && s.1 == i.severity);
        let k = k.unwrap_or_else(|| {
            seen.push((i.code.clone(), i.severity, 0));
            seen.len() - 1
        });
        seen[k].2 += 1;
        seen[k].2 <= MOST
    });
    for (code, severity, n) in seen.into_iter().filter(|s| s.2 > MOST) {
        issues.push(Issue {
            message: format!(
                "{} more like the {MOST} above; `nodes` checks some alone",
                n - MOST
            ),
            code,
            severity,
            nodes: vec![],
            fix: vec![],
        });
    }
}

/// Whether node `a` is a parent of `b`, or a parent's parent.
fn above(scene: &Scene, a: &str, b: &str) -> bool {
    let up = |id: &str| scene.nodes.get(id).and_then(|n| n.parent.as_deref());
    std::iter::successors(up(b), |p| up(p)).any(|p| p == a)
}

/// When `upper` sits down into the top of `lower` (its centre is above `lower`'s top),
/// the op that lifts it to rest on that top. Only for nodes without a parent, whose
/// translation is in world space.
fn rest_on(scene: &Scene, upper: &Item, lower: &Item) -> Option<Vec<Op>> {
    let node = &scene.nodes[upper.id];
    if node.parent.is_some() || scene.tracks.keys().any(|(n, _)| n == upper.id) {
        return None;
    }
    let top = lower.bounds.max.y;
    if upper.bounds.center().y <= top || upper.bounds.min.y >= top {
        return None;
    }
    let t = node.local.translation;
    let dy = top - upper.bounds.min.y;
    // So deep it was set in on purpose: a window frame in its wall, a wall behind a bench.
    if dy > 0.35 * (upper.bounds.max.y - upper.bounds.min.y) {
        return None;
    }
    Some(vec![Op::NodeUpdate(NodeUpdate {
        id: upper.id.to_owned(),
        translation: Some([t[0], round(t[1] + dy), t[2]]),
        ..Default::default()
    })])
}

/// A floorboard, tile or slab: flat, with its top at the height of the floor. It is the floor, not sunk into it.
fn is_floor(b: &Aabb, floor: f64) -> bool {
    let s = b.max - b.min;
    (b.max.y - floor).abs() <= TOL && s.y < 0.5 * s.x.min(s.z)
}

/// Hills, a sea, a street that rises: a wide open surface that is not level. It is the ground
/// here, not y = 0, and what stands on it reaches into its box.
fn is_land(it: &Item) -> bool {
    let s = it.bounds.max - it.bounds.min;
    it.solid.is_none() && it.points.is_none() && s.x.min(s.z) >= 20.0 && s.y > TOL
}

/// Groups of objects that touch each other: a group touching nothing at or below the
/// floor is floating; an object reaching below the floor is sunk into it.
fn support(scene: &Scene, items: &[Item], floor: f64, issues: &mut Vec<Issue>) {
    let items: Vec<&Item> = items
        .iter()
        .filter(|it| !is_floor(&it.bounds, floor))
        .collect();
    let animated: BTreeSet<&str> = scene.tracks.keys().map(|(n, _)| n.as_str()).collect();
    let lifted: BTreeSet<&str> = scene
        .constraints
        .values()
        .filter(|c| c.writes()[1])
        .flat_map(|c| c.followers())
        .collect();
    // The node or one of its ancestors is in `set`.
    let under = |set: &BTreeSet<&str>, id: &str| {
        let mut cur = Some(id);
        while let Some(c) = cur {
            if set.contains(c) {
                return true;
            }
            cur = scene.nodes.get(c).and_then(|n| n.parent.as_deref());
        }
        false
    };
    // Union-find over "touching" (boxes within TOL on every axis).
    let n = items.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..n {
        for j in i + 1..n {
            if overlap(&items[i].bounds, &items[j].bounds).min_element() >= -TOL {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                parent[a] = b;
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    for members in groups.values() {
        let low = members
            .iter()
            .map(|&i| items[i].bounds.min.y)
            .fold(f64::INFINITY, f64::min)
            - floor;
        let names: Vec<String> = members.iter().map(|&i| items[i].id.to_owned()).collect();
        if members.iter().any(|&i| under(&animated, items[i].id)) {
            continue; // animated: leaving the floor may be the point
        }
        if low < -TOL && members.iter().any(|&i| is_land(items[i])) {
            continue; // it stands on the land
        }
        // Round letters reach a little below the line on which the others stand.
        let letters = |i: &usize| {
            let it = &items[*i];
            let tall = it.bounds.max.y - it.bounds.min.y;
            it.bounds.min.y - floor > -0.03 * tall
                && scene.nodes[it.id].mesh.as_ref().is_some_and(|m| {
                    let tags = &scene.meshes[m].tags;
                    ["side", "front"]
                        .iter()
                        .all(|t| tags.iter().any(|x| x == t))
                })
        };
        if low < -TOL
            && members
                .iter()
                .all(|i| letters(i) || items[*i].bounds.min.y >= floor - TOL)
        {
            continue;
        }
        // Fixable when every member's own transform moves it in world space one to one.
        let fix = |by: DVec3| -> Vec<Op> {
            let roots: Vec<&str> = members
                .iter()
                .map(|&i| items[i].id)
                .filter(|id| {
                    scene.nodes[*id]
                        .parent
                        .as_deref()
                        .is_none_or(|p| !names.iter().any(|n| n == p))
                })
                .collect();
            if roots.iter().any(|id| scene.nodes[*id].parent.is_some()) {
                return vec![];
            }
            let mut ops: Vec<Op> = roots
                .iter()
                .map(|id| {
                    let t = scene.nodes[*id].local.translation;
                    Op::NodeUpdate(NodeUpdate {
                        id: (*id).to_owned(),
                        translation: Some([
                            round(t[0] + by.x),
                            round(t[1] + by.y),
                            round(t[2] + by.z),
                        ]),
                        ..Default::default()
                    })
                })
                .collect();
            ops.sort_by(|a, b| a.name().cmp(b.name()));
            ops
        };
        // Let down it would end in what stands below, and is too wide to lie on it, or a lamp: a
        // ceiling, not a cup over a table.
        let glows = members.iter().any(|&i| {
            let m = scene.nodes[items[i].id].material.as_ref();
            let m = m.and_then(|m| scene.materials.get(m));
            m.is_some_and(|m| m.emissive.iter().any(|e| *e > 0.0))
        });
        let over = |dy: f64| {
            let mut blocked = false;
            for &i in members {
                let mut b = items[i].bounds;
                (b.min.y, b.max.y) = (b.min.y + dy, b.max.y + dy);
                for o in (0..n).filter(|k| !members.contains(k)) {
                    let o = &items[o].bounds;
                    if overlap(&b, o).min_element() <= TOL {
                        continue;
                    }
                    let held = b.min.x >= o.min.x - TOL
                        && b.max.x <= o.max.x + TOL
                        && b.min.z >= o.min.z - TOL
                        && b.max.z <= o.max.z + TOL;
                    if held && !glows {
                        return false;
                    }
                    blocked = true;
                }
            }
            blocked
        };
        if low > TOL && over(-low) {
            issues.push(Issue {
                code: "FLOATING".into(),
                severity: Severity::Info,
                message: format!(
                    "{} {:.3} m above the floor (y = {floor}) over other things, without touching any: fine for a ceiling or a lamp",
                    plural(&names, "hangs", "touching each other hang"),
                    low,
                ),
                fix: vec![],
                nodes: names,
            });
        } else if low > TOL {
            // A little way off a wall or a rail it was meant to hang on.
            let things = &items;
            let beside = members.iter().flat_map(|&i| {
                let b = &things[i].bounds;
                (0..n)
                    .filter(|k| !members.contains(k))
                    .filter_map(move |k| {
                        let o = &things[k].bounds;
                        let way =
                            (o.min - b.max).max(DVec3::ZERO) - (b.min - o.max).max(DVec3::ZERO);
                        let sides = way.to_array().iter().filter(|d| **d != 0.0).count();
                        (sides == 1 && way.length() < low.min(NEAR)).then_some((way, things[k].id))
                    })
            });
            let beside = beside.min_by(|a, b| a.0.length().total_cmp(&b.0.length()));
            // Constraints set every member's height: it hangs there on purpose.
            let held = members.iter().all(|&i| under(&lifted, items[i].id));
            issues.push(Issue {
                code: "FLOATING".into(),
                severity: if held {
                    Severity::Info
                } else {
                    Severity::Warning
                },
                message: format!(
                    "{} {:.3} m above the floor (y = {floor}) and not resting on anything{}",
                    plural(&names, "hangs", "touching each other hang"),
                    low,
                    match &beside {
                        Some((way, id)) => format!(
                            "; '{id}' is only {:.1} mm away, the fix moves it there",
                            way.length() * 1000.0
                        ),
                        None if names.len() > 1 => "; the fix lowers them together".to_owned(),
                        None => String::new(),
                    }
                ),
                fix: fix(beside.map_or(DVec3::NEG_Y * low, |(way, _)| way)),
                nodes: names,
            });
        } else if low < -TOL
            && !(low > -0.16 && names.iter().any(|n| n.ends_with("_floor_0_stone")))
        {
            // The foundation of a `house.create` belongs in the ground.
            issues.push(Issue {
                code: "BELOW_FLOOR".into(),
                severity: Severity::Warning,
                message: format!(
                    "{} {:.3} m into the floor (y = {floor}); primitives are centred on their origin, \
                     so a 1 m box there is half underground",
                    plural(&names, "reaches", "touching each other reach"),
                    -low
                ),
                fix: fix(DVec3::NEG_Y * low),
                nodes: names,
            });
        }
    }
}

/// What hangs this close to something was meant to touch it, in metres.
const NEAR: f64 = 0.03;

/// Round to 1 µm so suggested values read cleanly.
fn round(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}
