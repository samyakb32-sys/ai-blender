//! Bodies stuck together until something hits them hard enough.
//!
//! Those that hold together are one rigid body, so a wall stands as still as a single block.
//! A blow brings energy; opening a crack costs energy by its area. Cracks open from the blow
//! outwards until it is used up, and what no longer hangs together goes its own way.

use super::{shape, v, w, Body, Motion, Stage, World};
use glam::DVec3;
use rapier3d_f64::prelude as r;
use rapier3d_f64::prelude::PhysicsWorld;
use std::collections::HashMap;
use std::sync::Arc;

/// Some bodies stuck to each other where they touch at the start. All are free, let go at
/// the same time, and in no joint.
#[derive(Debug, Clone, PartialEq)]
pub struct Glue {
    pub bodies: Vec<usize>,
    /// Joules it takes to crack a square metre.
    pub hold: f64,
    /// Also stuck to the floor and to bodies that never move.
    pub anchored: bool,
}

/// A sudden push away from a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Burst {
    pub at: DVec3,
    /// The frame it goes off at.
    pub frame: usize,
    /// Metres per second given to what is right beside it; less farther off, none at `radius`.
    pub speed: f64,
    pub radius: f64,
}

/// What a glue came to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    /// The first frame at which it is in more parts than at the start.
    pub broke: Option<usize>,
    /// Parts at the start: 1 if everything touches.
    pub parts: usize,
    /// Bodies held by the floor or something still at the start.
    pub anchors: usize,
}

/// Where two bodies touch, in the space all bodies of a glue share.
struct Bond {
    a: usize,
    /// None: the world.
    b: Option<usize>,
    at: DVec3,
    area: f64,
    whole: bool,
}

struct Group {
    bodies: Vec<usize>,
    bonds: Vec<Bond>,
    hold: f64,
    held: Held,
    let_go: usize,
}

#[derive(Default)]
pub(crate) struct Glued {
    groups: Vec<Group>,
    /// Which group a body is in.
    of: HashMap<usize, usize>,
}

struct Skin {
    triangles: Vec<[DVec3; 3]>,
    lo: DVec3,
    hi: DVec3,
}

impl Skin {
    fn new(body: &Body) -> Skin {
        let at = match &body.motion {
            Motion::Still(p) => *p,
            Motion::Led(p) | Motion::Free { held: p, .. } => p[0],
        };
        let mut s = Skin {
            triangles: Vec::new(),
            lo: DVec3::INFINITY,
            hi: DVec3::NEG_INFINITY,
        };
        for part in &body.parts {
            let points: Vec<DVec3> = part.points.iter().map(|p| at.at + at.turn * *p).collect();
            for p in &points {
                s.lo = s.lo.min(*p);
                s.hi = s.hi.max(*p);
            }
            s.triangles
                .extend(part.triangles.iter().map(|t| t.map(|i| points[i as usize])));
        }
        s
    }

    fn size(&self) -> f64 {
        (self.hi - self.lo).max_element()
    }

    fn near(&self, o: &Skin, tol: f64) -> bool {
        let t = DVec3::splat(tol);
        (self.lo - t).cmple(o.hi).all() && (o.lo - t).cmple(self.hi).all()
    }

    /// Triangles that reach into the bounds of another.
    fn facing<'a>(
        &'a self,
        o: &'a Skin,
        tol: f64,
    ) -> impl Iterator<Item = (&'a [DVec3; 3], DVec3)> {
        let t = DVec3::splat(tol);
        self.triangles.iter().filter_map(move |c| {
            let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
            let near = (lo - t).cmple(o.hi).all() && (o.lo - t).cmple(hi).all();
            let n = (c[1] - c[0]).cross(c[2] - c[0]).normalize_or_zero();
            (near && n != DVec3::ZERO).then_some((c, n))
        })
    }
}

/// The part of a polygon behind the sides of a triangle seen along its normal.
fn overlap(t: &[DVec3; 3], n: DVec3, with: &[DVec3; 3]) -> (f64, DVec3) {
    let mut poly: Vec<DVec3> = with.iter().map(|p| *p - n * n.dot(*p - t[0])).collect();
    for k in 0..3 {
        let out = (t[(k + 1) % 3] - t[k]).cross(n);
        let side = |p: DVec3| out.dot(p - t[k]);
        let mut next = Vec::with_capacity(poly.len() + 1);
        for (i, a) in poly.iter().enumerate() {
            let b = poly[(i + 1) % poly.len()];
            let (sa, sb) = (side(*a), side(b));
            if sa <= 0.0 {
                next.push(*a);
            }
            if (sa <= 0.0) != (sb <= 0.0) {
                next.push(a.lerp(b, sa / (sa - sb)));
            }
        }
        poly = next;
        if poly.len() < 3 {
            return (0.0, DVec3::ZERO);
        }
    }
    let (mut area, mut middle) = (0.0, DVec3::ZERO);
    for i in 2..poly.len() {
        let (a, b, c) = (poly[0], poly[i - 1], poly[i]);
        let s = (b - a).cross(c - a).length() / 2.0;
        area += s;
        middle += (a + b + c) / 3.0 * s;
    }
    (area, middle)
}

/// How much of two bodies lies against each other, and where.
fn touching(a: &Skin, b: &Skin, tol: f64) -> Option<(f64, DVec3)> {
    if !a.near(b, tol) {
        return None;
    }
    let others: Vec<_> = b.facing(a, tol).collect();
    let (mut area, mut middle) = (0.0, DVec3::ZERO);
    for (t, n) in a.facing(b, tol) {
        for (o, m) in &others {
            if n.dot(*m) > -0.999 || n.dot(o[0] - t[0]).abs() > tol {
                continue;
            }
            let (s, at) = overlap(t, n, o);
            area += s;
            middle += at;
        }
    }
    let least = (a.size().min(b.size()) * 1e-3).powi(2);
    (area > least).then(|| (area, middle / area))
}

impl Group {
    /// The bodies in lists of those that hang together, the largest first.
    fn parts(&self) -> Vec<Vec<usize>> {
        let mut to: HashMap<usize, usize> = self.bodies.iter().map(|b| (*b, *b)).collect();
        fn root(to: &HashMap<usize, usize>, mut i: usize) -> usize {
            while to[&i] != i {
                i = to[&i];
            }
            i
        }
        for bond in self.bonds.iter().filter(|b| b.whole) {
            let Some(b) = bond.b else { continue };
            let (a, b) = (root(&to, bond.a), root(&to, b));
            to.insert(a.max(b), a.min(b));
        }
        let mut lists: Vec<(usize, Vec<usize>)> = Vec::new();
        for b in &self.bodies {
            let r = root(&to, *b);
            match lists.iter_mut().find(|l| l.0 == r) {
                Some(l) => l.1.push(*b),
                None => lists.push((r, vec![*b])),
            }
        }
        // Anything that is still held stays as the body it is.
        lists.sort_by_key(|l| (!self.anchored(&l.1), usize::MAX - l.1.len(), l.0));
        lists.into_iter().map(|l| l.1).collect()
    }

    fn anchored(&self, part: &[usize]) -> bool {
        let mut held = self.bonds.iter().filter(|b| b.whole && b.b.is_none());
        held.any(|b| part.contains(&b.a))
    }

    /// Opens cracks among some of the bodies from a point outwards. Gives the energy used.
    fn crack(&mut self, part: &[usize], from: DVec3, energy: f64) -> f64 {
        let mut order: Vec<(f64, usize)> = self
            .bonds
            .iter()
            .enumerate()
            .filter(|(_, b)| b.whole && part.contains(&b.a))
            .map(|(i, b)| (b.at.distance_squared(from), i))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut used = 0.0;
        for (_, i) in order {
            let cost = self.bonds[i].area * self.hold;
            if used + cost > energy {
                break;
            }
            used += cost;
            self.bonds[i].whole = false;
        }
        used
    }
}

/// Most of a blow's energy that opens cracks. The rest still moves things.
const TO_CRACKS: f64 = 0.5;

/// A blow on a group: where, how fast, and on what.
struct Hit {
    group: usize,
    part: r::RigidBodyHandle,
    other: r::RigidBodyHandle,
    at: DVec3,
    /// Away from `other`.
    normal: DVec3,
    speed: f64,
    /// Mass that takes part in it.
    mass: f64,
}

/// Speed of every body before a step.
pub(crate) type Speeds = HashMap<r::RigidBodyHandle, (r::Vector, r::Vector)>;

impl Glued {
    /// Makes one body of each part of a glue. Bodies stay in the frame they have.
    pub(crate) fn new(world: &World, stage: &mut Stage) -> Glued {
        let mut out = Glued::default();
        let floor = world.floor;
        for glue in &world.glued {
            let skins: Vec<Skin> = glue
                .bodies
                .iter()
                .map(|b| Skin::new(&world.bodies[*b]))
                .collect();
            let mut sizes: Vec<f64> = skins.iter().map(Skin::size).collect();
            sizes.sort_by(f64::total_cmp);
            // Mortar and rounding: a gap of two in a hundred still touches.
            let tol = sizes.get(sizes.len() / 2).copied().unwrap_or(1.0) * 0.02;
            // Everything is measured in the frame of the first body.
            let first = *stage.sim.bodies[stage.handles[glue.bodies[0]]].position();
            let local = |p: DVec3| w(first.inverse_transform_point(v(p)));
            let mut bonds = Vec::new();
            for (i, a) in skins.iter().enumerate() {
                for (j, b) in skins.iter().enumerate().skip(i + 1) {
                    if let Some((area, at)) = touching(a, b, tol) {
                        bonds.push(Bond {
                            a: glue.bodies[i],
                            b: Some(glue.bodies[j]),
                            at: local(at),
                            area,
                            whole: true,
                        });
                    }
                }
            }
            let mut anchors = 0;
            if glue.anchored {
                let still = world
                    .bodies
                    .iter()
                    .filter(|b| matches!(b.motion, Motion::Still(_)));
                let still: Vec<Skin> = still.map(Skin::new).collect();
                for (i, a) in skins.iter().enumerate() {
                    let mut area = 0.0;
                    let mut at = DVec3::ZERO;
                    let mut add = |s: f64, p: DVec3| {
                        area += s;
                        at += p * s;
                    };
                    if let Some(y) = floor.filter(|y| a.lo.y - tol <= *y) {
                        let mut wide = (a.hi - a.lo).truncate();
                        wide.y = a.hi.z - a.lo.z;
                        add(
                            wide.element_product(),
                            DVec3::new((a.lo.x + a.hi.x) / 2.0, y, (a.lo.z + a.hi.z) / 2.0),
                        );
                    }
                    for s in &still {
                        if let Some((area, at)) = touching(a, s, tol) {
                            add(area, at);
                        } else if s.triangles.iter().any(|t| cuts(t, a, tol)) {
                            // Let into it: a pane in its groove.
                            let span = a.hi - a.lo;
                            let most = span.max_element();
                            let slim = span.element_product() / most.max(1e-12);
                            add(slim, (a.lo.max(s.lo) + a.hi.min(s.hi)) / 2.0);
                        }
                    }
                    if area > 0.0 {
                        anchors += 1;
                        bonds.push(Bond {
                            a: glue.bodies[i],
                            b: None,
                            at: local(at / area),
                            area,
                            whole: true,
                        });
                    }
                }
            }
            let let_go = match &world.bodies[glue.bodies[0]].motion {
                Motion::Free { held, .. } => held.len() - 1,
                _ => usize::MAX,
            };
            let group = Group {
                bodies: glue.bodies.clone(),
                bonds,
                hold: glue.hold,
                held: Held {
                    anchors,
                    ..Held::default()
                },
                let_go,
            };
            for b in &group.bodies {
                out.of.insert(*b, out.groups.len());
            }
            out.groups.push(group);
            out.join(stage, first);
        }
        out
    }

    /// Puts the bodies of the last group together.
    fn join(&mut self, stage: &mut Stage, frame: r::Pose) {
        let Some(group) = self.groups.last_mut() else {
            return;
        };
        let parts = group.parts();
        group.held.parts = parts.len();
        for part in parts {
            let main = stage.handles[part[0]];
            for b in &part {
                let old = stage.handles[*b];
                let at = frame.inverse() * *stage.sim.bodies[old].position();
                stage.local[*b] = at;
                for c in stage.colliders[*b].clone() {
                    if old != main {
                        let s = &mut stage.sim;
                        s.colliders.set_parent(c, Some(main), &mut s.bodies);
                    }
                    if let Some(s) = stage.sim.colliders.get_mut(c) {
                        s.set_position_wrt_parent(at);
                    }
                }
                if old != main {
                    stage.sim.remove_body(old);
                }
                stage.handles[*b] = main;
            }
            let body = &mut stage.sim.bodies[main];
            body.set_position(frame, true);
            if group.anchored(&part) {
                body.set_body_type(r::RigidBodyType::Fixed, true);
            }
        }
    }

    pub(crate) fn held(&self) -> Vec<Held> {
        self.groups.iter().map(|g| g.held).collect()
    }

    /// Looks at the blows of the step just made, and breaks what they were too much for.
    pub(crate) fn after(
        &mut self,
        world: &World,
        stage: &mut Stage,
        before: &Speeds,
        frame: usize,
    ) {
        let sim = &stage.sim;
        // Things that lie on each other gain this much between two steps.
        let slow = 4.0 * sim.gravity.length() * sim.integration_parameters.dt;
        let mut hits: Vec<Hit> = Vec::new();
        for pair in sim.contact_pairs() {
            let (ca, cb) = (pair.collider1, pair.collider2);
            let group = |c| {
                let g = stage.of.get(&c).and_then(|b| self.of.get(b))?;
                (self.groups[*g].let_go <= frame).then_some(*g)
            };
            let (ga, gb) = (group(ca), group(cb));
            if ga.is_none() && gb.is_none() {
                continue;
            }
            let parent = |c| sim.colliders.get(c).and_then(|c| c.parent());
            let (Some(a), Some(b)) = (parent(ca), parent(cb)) else {
                continue;
            };
            for m in pair.manifolds() {
                let n = w(m.data.normal);
                let place =
                    *sim.colliders[ca].position() * m.subshape_pos1().copied().unwrap_or_default();
                let touch = m.points.iter().filter(|p| p.data.impulse > 0.0);
                let (sum, count) = touch.fold((DVec3::ZERO, 0.0), |(s, k), p| {
                    (s + w(place * p.local_p1), k + 1.0)
                });
                if count == 0.0 {
                    continue;
                }
                let at = sum / count;
                let speed = |h| {
                    let body = &sim.bodies[h];
                    before.get(&h).map_or(DVec3::ZERO, |(lin, ang)| {
                        w(*lin) + w(*ang).cross(at - w(body.center_of_mass()))
                    })
                };
                let closing = (speed(a) - speed(b)).dot(n);
                if closing <= slow {
                    continue;
                }
                // How hard each is to push at that point.
                let give = |h| {
                    let body: &r::RigidBody = &sim.bodies[h];
                    if !body.is_dynamic() {
                        return 0.0;
                    }
                    let arm = at - w(body.center_of_mass());
                    let p = body.mass_properties();
                    let turn = p.effective_world_inv_inertia * v(arm.cross(n));
                    1.0 / body.mass().max(1e-12) + w(turn).cross(arm).dot(n)
                };
                let sum = give(a) + give(b);
                if sum <= 0.0 {
                    continue;
                }
                let share = if ga.is_some() && gb.is_some() {
                    0.5
                } else {
                    1.0
                };
                for (g, part, other, n) in [(ga, a, b, -n), (gb, b, a, n)] {
                    let Some(group) = g else { continue };
                    let hit = Hit {
                        group,
                        part,
                        other,
                        at,
                        normal: n,
                        speed: closing,
                        mass: share / sum,
                    };
                    // One for each pair of bodies: the hardest.
                    match hits.iter_mut().find(|h| h.part == part && h.other == other) {
                        Some(h) if h.speed * h.speed * h.mass < closing * closing * hit.mass => {
                            *h = hit
                        }
                        Some(_) => {}
                        None => hits.push(hit),
                    }
                }
            }
        }
        hits.sort_by_key(|h| (h.part.into_raw_parts(), h.other.into_raw_parts()));
        for h in hits {
            // Broken off by the blow before this one.
            let part = stage.together(h.part);
            if part.len() < 2 && !stage.sim.bodies[h.part].is_fixed() {
                continue;
            }
            let energy = h.mass * h.speed * h.speed / 2.0;
            let from = w(stage.sim.bodies[h.part]
                .position()
                .inverse_transform_point(v(h.at)));
            let used = self.groups[h.group].crack(&part, from, energy * TO_CRACKS);
            if used == 0.0 {
                continue;
            }
            // Both go on as if the wall had been in pieces already, less what that cost.
            let push = h.mass * h.speed * (1.0 - (1.0 - used / energy).max(0.0).sqrt());
            if !self.split(world, stage, h.group, h.part, Some(before), frame) {
                continue;
            }
            let other = &mut stage.sim.bodies[h.other];
            if other.is_dynamic() {
                if let Some((lin, ang)) = before.get(&h.other) {
                    other.set_linvel(*lin, true);
                    other.set_angvel(*ang, true);
                }
                other.apply_impulse_at_point(v(-h.normal * push), v(h.at), true);
            }
        }
    }

    /// Gives the parts of a body that no longer hang together bodies of their own.
    fn split(
        &mut self,
        world: &World,
        stage: &mut Stage,
        group: usize,
        body: r::RigidBodyHandle,
        before: Option<&Speeds>,
        frame: usize,
    ) -> bool {
        let group = &mut self.groups[group];
        let mut parts = group.parts();
        parts.retain(|p| stage.handles[p[0]] == body);
        let stays = parts.first().is_some_and(|p| group.anchored(p));
        let old = &stage.sim.bodies[body];
        let was_fixed = old.is_fixed();
        if parts.len() < 2 && stays == was_fixed {
            return false;
        }
        group.held.broke.get_or_insert(frame + 1);
        let at = *old.position();
        let middle = w(old.center_of_mass());
        let (lin, ang) = before
            .and_then(|b| b.get(&body).copied())
            .unwrap_or((old.linvel(), old.angvel()));
        let drag = old.angular_damping();
        for part in parts.iter().skip(1) {
            let sim = &mut stage.sim;
            let handle = sim.insert_body(
                r::RigidBodyBuilder::dynamic()
                    .pose(at)
                    .ccd_enabled(true)
                    .can_sleep(stage.sleeps)
                    .angular_damping(drag),
            );
            for b in part {
                for c in &stage.colliders[*b] {
                    sim.colliders.set_parent(*c, Some(handle), &mut sim.bodies);
                    if let Some(c) = sim.colliders.get_mut(*c) {
                        c.set_position_wrt_parent(stage.local[*b]);
                    }
                }
                loosen(sim, &stage.colliders[*b], &world.bodies[*b]);
                stage.handles[*b] = handle;
            }
        }
        for part in &parts {
            let sim = &mut stage.sim;
            let b = &mut sim.bodies[stage.handles[part[0]]];
            if group.anchored(part) {
                b.set_body_type(r::RigidBodyType::Fixed, true);
                continue;
            }
            if b.is_fixed() {
                b.set_body_type(r::RigidBodyType::Dynamic, true);
            }
            b.recompute_mass_properties_from_colliders(&sim.colliders);
            let arm = w(b.center_of_mass()) - middle;
            b.set_linvel(lin + v(w(ang).cross(arm)), true);
            b.set_angvel(ang, true);
        }
        true
    }

    /// What goes off at this frame.
    pub(crate) fn burst(&mut self, world: &World, stage: &mut Stage, frame: usize) {
        for b in world.bursts.iter().filter(|b| b.frame == frame) {
            let push = |p: DVec3| {
                let d = p - b.at;
                let near = (1.0 - d.length() / b.radius).max(0.0);
                d.normalize_or(DVec3::Y) * b.speed * near
            };
            // First what it tears apart.
            let mut bodies: Vec<(usize, r::RigidBodyHandle)> = self
                .of
                .iter()
                .map(|(b, g)| (*g, stage.handles[*b]))
                .collect();
            bodies.sort_by_key(|b| (b.0, b.1.into_raw_parts()));
            bodies.dedup();
            for (g, h) in bodies {
                if self.groups[g].let_go > frame {
                    continue;
                }
                let part = stage.together(h);
                let mut energy = 0.0;
                for i in &part {
                    let (at, mass) = stage.weight(*i);
                    energy += mass * push(at).length_squared() / 2.0;
                }
                let from = w(stage.sim.bodies[h]
                    .position()
                    .inverse_transform_point(v(b.at)));
                if self.groups[g].crack(&part, from, energy) > 0.0 {
                    self.split(world, stage, g, h, None, frame);
                }
            }
            let mut done: Vec<r::RigidBodyHandle> = Vec::new();
            for i in 0..world.bodies.len() {
                let h = stage.handles[i];
                if done.contains(&h) || !stage.sim.bodies[h].is_dynamic() {
                    continue;
                }
                done.push(h);
                for k in stage.together(h) {
                    let (at, mass) = stage.weight(k);
                    stage.sim.bodies[h].apply_impulse_at_point(v(push(at) * mass), v(at), true);
                }
            }
        }
    }
}

/// Makes the shape of a body a hundredth smaller: a piece that fits its hole to the last bit
/// is stuck in it.
fn loosen(sim: &mut PhysicsWorld, colliders: &[r::ColliderHandle], body: &Body) {
    for (c, part) in colliders.iter().zip(&body.parts) {
        let ends = part
            .points
            .iter()
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(*p), hi.max(*p))
            });
        let middle = (ends.0 + ends.1) / 2.0;
        let small = part.points.iter().map(|p| middle + (*p - middle) * 0.99);
        let small = shape::Part {
            points: Arc::new(small.collect()),
            ..part.clone()
        };
        let made = shape::Cache::default().collider(&small, true);
        if let (Some(c), Some(shape)) = (sim.colliders.get_mut(*c), made) {
            c.set_shape(shape);
        }
    }
}

/// Whether a triangle comes near the bounds of a skin on every axis.
fn cuts(t: &[DVec3; 3], s: &Skin, tol: f64) -> bool {
    let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
    let tol = DVec3::splat(tol);
    if !((lo - tol).cmple(s.hi).all() && (s.lo - tol).cmple(hi).all()) {
        return false;
    }
    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
    let mid = (s.lo + s.hi) / 2.0;
    let reach = ((s.hi - s.lo) / 2.0 + tol).dot(n.abs());
    n.dot(mid - t[0]).abs() <= reach
}

pub(crate) fn speeds(sim: &PhysicsWorld) -> Speeds {
    let all = sim.rigid_bodies().filter(|(_, b)| !b.is_fixed());
    all.map(|(h, b)| (h, (b.linvel(), b.angvel()))).collect()
}
