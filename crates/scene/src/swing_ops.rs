//! `joints.swing`: chains of joints (hair, tails, ears, straps) that lag behind what carries
//! them, swing on and come to rest.

use super::super::{finite, require, Changes, Ctx};
use super::move_ops::{turn_of, words, MAX_FRAMES};
use super::physics_ops::{frames_per_second, invalid, poses, subtree, vector, write_track};
use crate::eval::Pose;
use crate::model::{Kind, Scene, TICKS_PER_FRAME};
use engine3d_geometry::noise::noise;
use engine3d_protocol::{self as p, ErrorInfo, TrackPath};
use glam::{DMat3, DMat4, DQuat, DVec3};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

/// Steps for each frame.
const STEPS: usize = 8;
const G: f64 = 9.81;
/// How strongly chains side by side keep together, a second squared.
const TOGETHER: f64 = 150.0;

struct Air {
    /// Turns a second of the spring that brings it back to its shape.
    spring: f64,
    damping: f64,
    /// None: the shape it has is how it hangs.
    gravity: Option<f64>,
    wind: DVec3,
    /// Furthest from the shape, for each joint.
    limit: f64,
    collide: bool,
}

struct Bone {
    id: String,
    /// The bone above, or the frame-by-frame place of what carries the chain.
    up: Result<usize, String>,
    /// Within what is above, at each frame (one where it stays the same).
    local: Vec<DMat4>,
    turns: Vec<DQuat>,
    /// Where the bone ends, in its own coordinates.
    tip: DVec3,
    /// Which way is down in its own coordinates, as it is made.
    down: DVec3,
    /// How near each solid it may come.
    near: Vec<f64>,
    /// The same bone of the chains on either side, which it keeps together with.
    beside: Vec<usize>,
    /// Cloth over legs: its shape is already how it hangs in each pose. Which way is out, in its
    /// own coordinates.
    laid: Option<DVec3>,
    /// Where a chain of cloth begins within what is above, at each frame.
    moves: Vec<Vec<f64>>,
}

/// A part of the body: all within a distance of a line in a joint's coordinates.
struct Solid {
    joint: String,
    ends: [DVec3; 2],
    radius: f64,
}

fn mix(a: &DMat4, b: &DMat4, t: f64) -> DMat4 {
    if a == b || t == 0.0 {
        return *a;
    }
    let (sa, qa, pa) = a.to_scale_rotation_translation();
    let (sb, qb, pb) = b.to_scale_rotation_translation();
    DMat4::from_scale_rotation_translation(sa.lerp(sb, t), qa.slerp(qb, t), pa.lerp(pb, t))
}

fn nearest([a, b]: [DVec3; 2], q: DVec3) -> DVec3 {
    let d = b - a;
    let long = d.length_squared();
    let t = if long > 0.0 {
        ((q - a).dot(d) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    a + d * t
}

/// How far to go from `q` along `way` to leave everything behind that lies on this line within
/// `r` of a leg.
fn beyond(leg: [DVec3; 2], r: f64, q: DVec3, way: DVec3) -> f64 {
    let far = |s: f64| (q + way * s).distance(nearest(leg, q + way * s)) - r;
    // Coming from outside.
    let mut s = (leg[0] - q).dot(way).max((leg[1] - q).dot(way)) + r;
    for _ in 0..24 {
        if s <= 0.0 {
            return 0.0;
        }
        let d = far(s);
        if d < 5e-4 {
            return s;
        }
        s -= d;
    }
    s.max(0.0)
}

/// The body around the skeleton that carries the chains, from the meshes bound to it.
fn solids(scene: &Scene, chain: &BTreeSet<String>, above: &BTreeSet<String>) -> Vec<Solid> {
    let mut held: BTreeMap<&String, Vec<DVec3>> = BTreeMap::new();
    for n in scene.nodes.values() {
        let (Some(mesh), Some(skin)) = (&n.mesh, &n.skin) else {
            continue;
        };
        let (Some(mesh), Some(skin)) = (scene.meshes.get(mesh), scene.skins.get(skin)) else {
            continue;
        };
        if !skin.joints.iter().any(|j| above.contains(j)) {
            continue;
        }
        let spots = mesh.mesh.positions.iter();
        for ((at, slots), shares) in spots.zip(&*skin.joint_indices).zip(&*skin.weights) {
            let loose =
                |k: usize| shares[k] > 0.0 && chain.contains(&skin.joints[usize::from(slots[k])]);
            if (0..4).any(loose) {
                continue;
            }
            for k in (0..4).filter(|k| shares[*k] > 0.5) {
                let j = usize::from(slots[k]);
                let back = DMat4::from_cols_array(&skin.inverse_bind[j]);
                let list = held.entry(&skin.joints[j]).or_default();
                list.push(back.transform_point3(DVec3::from_array(*at)));
            }
        }
    }
    let mut out = Vec::new();
    for (j, points) in held {
        if points.len() < 12 {
            continue;
        }
        let below = scene.nodes.get(j).into_iter().flat_map(|n| &n.children);
        let below = below.filter(|c| scene.skins.values().any(|s| s.joints.contains(c)));
        let next = below
            .filter(|c| !chain.contains(*c))
            .map(|c| DVec3::from_array(scene.nodes[c].local.translation))
            .max_by(|a, b| a.length().total_cmp(&b.length()));
        let mid = points.iter().sum::<DVec3>() / points.len() as f64;
        let ends = next.map_or([mid, mid], |n| [DVec3::ZERO, n]);
        let mut far: Vec<f64> = points
            .iter()
            .map(|q| (*q - nearest(ends, *q)).length())
            .collect();
        far.sort_by(f64::total_cmp);
        out.push(Solid {
            joint: j.clone(),
            ends,
            radius: far[far.len() / 2],
        });
    }
    out
}

/// Chains from these nodes down, in order: what is above comes first.
fn bones(scene: &Scene, roots: &[String], rest: &Pose, up: DQuat) -> Vec<Bone> {
    let mut out: Vec<Bone> = Vec::new();
    for id in roots.iter().flat_map(|r| subtree(scene, r)) {
        let node = &scene.nodes[&id];
        let above = node.parent.clone().unwrap_or_default();
        let known = out.iter().position(|b| b.id == above);
        let world = rest.world[&id];
        let at = world.w_axis.truncate();
        let far = |c: &String| rest.world[c].w_axis.truncate();
        let next = node.children.iter().map(far);
        let next = next.max_by(|a, b| a.distance(at).total_cmp(&b.distance(at)));
        let tiny = |q: &DVec3| q.distance(at) > 1e-6;
        let tip = next.filter(tiny).or_else(|| {
            let body = rest.node_bounds(scene, &id).filter(|_| node.skin.is_none());
            body.map(|b| (b.min + b.max) / 2.0).filter(tiny)
        });
        let tip = tip.or_else(|| {
            let from = out[known?].id.as_str();
            Some(at * 2.0 - rest.world[from].w_axis.truncate()).filter(tiny)
        });
        let tip = tip.unwrap_or(at - DVec3::Y * 0.1);
        let made = up.inverse() * turn_of(&world);
        out.push(Bone {
            tip: world.inverse().transform_point3(tip),
            down: made.inverse() * DVec3::NEG_Y,
            up: known.ok_or(above),
            id,
            local: Vec::new(),
            turns: Vec::new(),
            near: Vec::new(),
            beside: Vec::new(),
            laid: None,
            moves: Vec::new(),
        });
    }
    let spot = |b: &Bone| rest.world[&b.id].w_axis.truncate();
    let reach = |b: &Bone| spot(b).distance(rest.world[&b.id].transform_point3(b.tip));
    let mut start: Vec<usize> = (0..out.len()).filter(|k| out[*k].up.is_err()).collect();
    start.push(out.len());
    let mut pairs: Vec<_> = start.windows(3).map(|w| (w[0]..w[1], w[1]..w[2])).collect();
    if start.len() > 6 {
        // All around, as a skirt.
        let last = start.len() - 1;
        pairs.push((start[last - 1]..start[last], start[0]..start[1]));
    }
    for (a, b) in pairs {
        let long: f64 = out[a.clone()].iter().map(reach).sum();
        let near = spot(&out[a.start]).distance(spot(&out[b.start])) < 0.7 * long;
        if a.len() == b.len() && out[a.start].up == out[b.start].up && near {
            for (i, j) in a.zip(b) {
                out[i].beside.push(j);
                out[j].beside.push(i);
            }
        }
    }
    out
}

struct Sway<'a> {
    bones: &'a [Bone],
    solids: &'a [Solid],
    air: &'a Air,
    /// What carries the chains, and the solid parts, at each frame.
    film: &'a [Pose],
    /// Ends of the bones and how fast they go.
    ends: Vec<(DVec3, DVec3)>,
    /// Where the ends would be without swinging.
    calm: Vec<DVec3>,
    world: Vec<DMat4>,
    /// As if nothing of the chain swung.
    stiff: Vec<DMat4>,
    /// Turned away from the shape by this much, in the world.
    turned: Vec<DQuat>,
    /// The same, as neighbours keep together in it: of cloth, away from how it hangs calmly.
    aside: Vec<DQuat>,
}

impl Sway<'_> {
    fn above(&self, id: &str, k: usize, t: f64) -> DMat4 {
        let at = |k: usize| {
            let pose = &self.film[k.min(self.film.len() - 1)];
            pose.world.get(id).copied().unwrap_or(DMat4::IDENTITY)
        };
        mix(&at(k), &at(k + 1), t)
    }

    /// One step of `h` seconds that ends at `t` between the frames `k` and `k + 1`.
    fn step(&mut self, k: usize, t: f64, h: f64, clock: f64, first: bool) {
        let body: Vec<[DVec3; 2]> = self
            .solids
            .iter()
            .map(|s| {
                let m = self.above(&s.joint, k, t);
                s.ends.map(|e| m.transform_point3(e))
            })
            .collect();
        let air = self.air;
        let w = TAU * air.spring;
        // Cloth is one piece.
        let sheet = self.bones.iter().any(|b| b.laid.is_some());
        let together = if sheet { 4.0 * TOGETHER } else { TOGETHER };
        for (i, b) in self.bones.iter().enumerate() {
            let (above, calm) = match &b.up {
                Ok(u) => (self.world[*u], self.stiff[*u]),
                Err(id) => [self.above(id, k, t); 2].into(),
            };
            let of = |k: usize| &b.local[k.min(b.local.len() - 1)];
            let local = mix(of(k), of(k + 1), t);
            let still = above * local;
            self.stiff[i] = calm * local;
            let at = still.w_axis.truncate();
            let goal = still.transform_point3(b.tip);
            let (way, long) = ((goal - at).normalize_or(DVec3::NEG_Y), (goal - at).length());
            if first || goal.distance(self.calm[i]) > 0.5 + 4.0 * long {
                // The start, or a jump from one place to another.
                let before = self.calm[i];
                self.ends[i].0 += goal - before;
                if first {
                    self.ends[i] = (goal, DVec3::ZERO);
                }
                self.calm[i] = goal;
            }
            let (end, v) = self.ends[i];
            let go = (goal - self.calm[i]) / h;
            let own = turn_of(&still);
            let lean = DQuat::from_rotation_arc(way, (end - at).normalize_or(way));
            // What hangs goes back to how it hangs from what carries it. Bent like the bone above,
            // the bends would add up.
            let calm = self.stiff[i].transform_vector3(b.tip).normalize_or(way);
            let shape = match air.gravity {
                Some(_) => way,
                None if b.laid.is_some() => calm,
                None => way.lerp(calm, 0.75).normalize_or(way),
            };
            let mut pull = (at + shape * long - end) * w * w;
            pull += match air.gravity {
                Some(g) => DVec3::NEG_Y * G * g,
                None if b.laid.is_some() => DVec3::ZERO,
                None => (DVec3::NEG_Y - lean * own * b.down) * G,
            };
            let base = if b.laid.is_some() { calm } else { way };
            for n in &b.beside {
                pull +=
                    (at + self.aside[*n] * base * long - end) * together / b.beside.len() as f64;
            }
            // Gusts pass over neighbours at almost the same time.
            let gust = noise(DVec3::new(clock * 1.7, 0.0, 0.0) - end * 0.8, 77, None);
            let wind = air.wind * (1.0 + 0.7 * gust).max(0.0);
            let inner = 2.0 * air.damping * w + 1.5 * air.damping;
            let outer = 0.6 + 2.0 * air.damping;
            let v = (v + (pull + go * inner + wind * outer) * h) / (1.0 + (inner + outer) * h);
            let mut dir = (end + v * h - at).normalize_or(way);
            // Cloth goes further than it would by itself where a leg pushes it.
            let within = |dir: DVec3| {
                let angle = base.angle_between(dir);
                let lean = DQuat::from_rotation_arc(base, dir);
                if angle > air.limit {
                    DQuat::IDENTITY.slerp(lean, air.limit / angle)
                } else {
                    lean
                }
            };
            if b.laid.is_some() {
                dir = within(dir) * base;
            }
            let free = at + dir * long;
            let out = b.laid.map(|o| turn_of(&self.stiff[i]) * o);
            for _ in 0..2 {
                for (s, r) in body.iter().zip(&b.near) {
                    let q = at + dir * long;
                    if let Some(o) = out {
                        dir = (q + o * beyond(*s, *r, q, o) - at).normalize_or(dir);
                        continue;
                    }
                    let from = q - nearest(*s, q);
                    let d = from.length();
                    if d < *r && d > 1e-9 {
                        dir = (q + from * ((r - d) / d) - at).normalize_or(dir);
                    }
                }
            }
            let pushed = (at + dir * long - free).normalize_or_zero();
            let lean = if b.laid.is_some() {
                self.aside[i] = DQuat::from_rotation_arc(base, dir);
                DQuat::from_rotation_arc(way, dir)
            } else {
                self.aside[i] = within(dir);
                self.aside[i]
            };
            dir = lean * way;
            let next = at + dir * long;
            // What was in the way takes speed but gives none.
            let v = (free - end) / h;
            let v = v - pushed * v.dot(pushed).min(0.0);
            self.ends[i] = (next, v);
            self.calm[i] = goal;
            self.turned[i] = lean;
            self.world[i] = DMat4::from_translation(at)
                * DMat4::from_quat(lean)
                * DMat4::from_translation(-at)
                * still;
        }
    }

    /// How a bone is turned within what is above it.
    fn turn(&self, i: usize, k: usize) -> DQuat {
        let b = &self.bones[i];
        let above = match &b.up {
            Ok(u) => self.world[*u],
            Err(id) => self.above(id, k, 0.0),
        };
        let m = DMat3::from_mat4(above);
        let by = m.inverse() * DMat3::from_quat(self.turned[i]) * m;
        let unit = |v: DVec3| v.normalize_or_zero();
        let by = DMat3::from_cols(unit(by.x_axis), unit(by.y_axis), unit(by.z_axis));
        let q = DQuat::from_mat3(&by) * b.turns[k.min(b.turns.len() - 1)];
        if q.is_finite() {
            q.normalize()
        } else {
            DQuat::IDENTITY
        }
    }
}

struct Wanted<'a> {
    roots: &'a [String],
    /// Upright here is how the chains were made.
    frame: Option<&'a str>,
    /// Start from the pose at rest, whatever turns the chains had before.
    fresh: bool,
    /// Lies over the legs.
    skirt: bool,
    from: i64,
    to: i64,
}

/// The legs of the body that a skirt hangs from: hips, then thigh, shin and foot of each.
struct Legs {
    hips: String,
    sides: [[String; 3]; 2],
}

fn legs(scene: &Scene, id: &str) -> Option<Legs> {
    let of = |n: &str| Some(format!("{id}_{n}")).filter(|j| scene.nodes.contains_key(j));
    let side = |s: &str| {
        Some([
            of(&format!("hip_{s}"))?,
            of(&format!("knee_{s}"))?,
            of(&format!("foot_{s}"))?,
        ])
    };
    Some(Legs {
        hips: of("hips")?,
        sides: [side("l")?, side("r")?],
    })
}

fn step_up(from: f64, to: f64, x: f64) -> f64 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Lays the bones of a skirt over the legs, frame by frame: how it would hang without swinging.
fn lay(bones: &mut [Bone], legs: &Legs, rest: &Pose, film: &[Pose]) {
    let back = |j: &String| rest.world[j].inverse();
    let hips = back(&legs.hips);
    let at = |j: &String| hips.transform_point3(rest.world[j].w_axis.truncate());
    let [l, r] = &legs.sides;
    let (left, right) = (at(&l[0]), at(&r[0]));
    let (mid, half) = ((left + right) / 2.0, (left - right) / 2.0);
    let wide = half.length().max(1e-6);
    let (knee, foot) = (at(&l[1]), at(&l[2]));
    let thigh = left.distance(knee);
    // How a point goes with the legs: where it is within each joint at rest, and its share.
    let held = |end: DVec3| {
        let q = hips.transform_point3(end);
        let side = step_up(-0.7, 0.7, (q - mid).dot(half) / (wide * wide));
        let down = step_up(left.y + 0.05 * thigh, left.y - 0.3 * thigh, q.y);
        let shin = 0.8 * step_up(knee.y + 0.15 * thigh, knee.y - 0.15 * thigh, q.y);
        let shin = if q.y > foot.y - thigh { shin } else { 0.0 };
        let mut parts = Vec::new();
        for (s, share) in [(l, side), (r, 1.0 - side)] {
            for (j, share) in [(&s[0], share * (1.0 - shin)), (&s[1], share * shin)] {
                parts.push((j, &s[0], share * down, back(j).transform_point3(end)));
            }
        }
        (q, parts)
    };
    type Held<'a> = (DVec3, Vec<(&'a String, &'a String, f64, DVec3)>);
    // For each bone: its end, and the start of what hangs from the hips itself.
    let plan: Vec<(Held, Option<Held>)> = bones
        .iter()
        .map(|b| {
            let m = rest.world[&b.id];
            let start = b.up.is_err().then(|| held(m.w_axis.truncate()));
            (held(m.transform_point3(b.tip)), start)
        })
        .collect();
    for (b, ((q, _), _)) in bones.iter_mut().zip(&plan) {
        let out = DVec3::new(q.x - mid.x, 0.0, q.z - mid.z).normalize_or(DVec3::Z);
        let out = rest.world[&legs.hips].transform_vector3(out);
        b.laid = Some(turn_of(&rest.world[&b.id]).inverse() * out.normalize_or(DVec3::Z));
    }
    for pose in film {
        let hips = pose.world[&legs.hips];
        let upright = turn_of(&hips);
        // A leg that is lifted far, as on a chair, takes the cloth along with it.
        let much = |j: &String| {
            let was = turn_of(&rest.world[&legs.hips]).inverse() * turn_of(&rest.world[j]);
            let is = upright.inverse() * turn_of(&pose.world[j]);
            let lifted = (is * was.inverse() * DVec3::NEG_Y).angle_between(DVec3::NEG_Y);
            0.75 + 0.25 * step_up(0.6, 1.2, lifted)
        };
        let much: Vec<(&String, f64)> = [&l[0], &r[0]].map(|j| (j, much(j))).into();
        let mut world: Vec<DMat4> = Vec::with_capacity(bones.len());
        let place = |(q, parts): &Held| {
            let mut goal = DVec3::ZERO;
            let mut all = 0.0;
            for (j, thigh, share, p) in parts {
                let k = much.iter().find(|m| m.0 == *thigh).map_or(1.0, |m| m.1);
                goal += pose.world[*j].transform_point3(*p) * share * k;
                all += share * k;
            }
            goal + hips.transform_point3(*q) * (1.0 - all)
        };
        for (b, (end, start)) in bones.iter_mut().zip(&plan) {
            let goal = place(end);
            let above = match &b.up {
                Ok(u) => world[*u],
                Err(id) => pose.world[id],
            };
            let (scale, turn, mut at) = rest.local[&b.id].matrix().to_scale_rotation_translation();
            if let Some(start) = start {
                at = above.inverse().transform_point3(place(start));
                b.moves.push(at.to_array().to_vec());
            }
            let to = above.inverse().transform_point3(goal) - at;
            let way = turn * (b.tip * scale);
            let q = DQuat::from_rotation_arc(way.normalize_or(DVec3::NEG_Y), to.normalize_or(way));
            let turn = if q.is_finite() { q * turn } else { turn };
            let local = DMat4::from_scale_rotation_translation(scale, turn, at);
            world.push(above * local);
            b.local.push(local);
            b.turns.push(turn);
        }
    }
}

/// The legs as far as the skirt is concerned, where they are not to be seen below it.
fn leg_solids(legs: &Legs, rest: &Pose) -> Vec<Solid> {
    let at = |j: &String| rest.world[j].w_axis.truncate();
    let [l, r] = &legs.sides;
    let wide = at(&l[0]).distance(at(&r[0]));
    let mut out = Vec::new();
    for s in [l, r] {
        for (k, radius) in [(0, 0.62), (1, 0.44)] {
            let end = rest.world[&s[k]].inverse().transform_point3(at(&s[k + 1]));
            out.push(Solid {
                joint: s[k].clone(),
                ends: [DVec3::ZERO, end],
                radius: radius * wide,
            });
        }
    }
    out
}

fn swing(scene: &mut Scene, cx: &Ctx, w: &Wanted, air: &Air) -> Result<usize, ErrorInfo> {
    let rest = &poses(scene, cx, None, &scene.nodes_in_order())?;
    let rest = rest.at(0);
    let up = w.frame.map_or(DQuat::IDENTITY, |f| turn_of(&rest.world[f]));
    let mut list = bones(scene, w.roots, rest, up);
    let chain: BTreeSet<String> = list.iter().map(|b| b.id.clone()).collect();
    let mut above = BTreeSet::new();
    for r in w.roots {
        let mut at = scene.nodes[r].parent.clone();
        while let Some(a) = at {
            at = scene.nodes[&a].parent.clone();
            above.insert(a);
        }
    }
    let legs = w.frame.filter(|_| w.skirt).and_then(|f| legs(scene, f));
    let solids = if let Some(legs) = legs.as_ref().filter(|_| air.collide) {
        leg_solids(legs, rest)
    } else if air.collide {
        solids(scene, &chain, &above)
    } else {
        Vec::new()
    };
    for b in &mut list {
        let end = rest.world[&b.id].transform_point3(b.tip);
        let near = |s: &Solid| {
            let m = rest.world[&s.joint];
            let far = end.distance(nearest(s.ends.map(|e| m.transform_point3(e)), end));
            // Cloth between two chains runs straight: a little more room.
            let far = if legs.is_some() { far * 1.2 } else { far };
            far.min(s.radius * m.x_axis.truncate().length())
        };
        b.near = solids.iter().map(near).collect();
    }

    let mut ids: Vec<&str> = above.iter().map(String::as_str).collect();
    ids.extend(solids.iter().map(|s| s.joint.as_str()));
    if !w.fresh {
        ids.extend(chain.iter().map(String::as_str));
    }
    if let Some(l) = &legs {
        ids.extend(l.sides.iter().flatten().map(String::as_str));
    }
    ids.sort_unstable();
    ids.dedup();
    let film = poses(scene, cx, Some((w.from, w.to)), &ids)?.0;
    if let Some(legs) = &legs {
        lay(&mut list, legs, rest, &film);
    }
    for b in list.iter_mut().filter(|_| legs.is_none()) {
        let of = |pose: &Pose| {
            let l = &pose.local[&b.id];
            (l.matrix(), DQuat::from_array(l.rotation))
        };
        let all = if w.fresh {
            vec![of(rest)]
        } else {
            film.iter().map(of).collect()
        };
        (b.local, b.turns) = all.into_iter().unzip();
    }

    let n = list.len();
    let mut sway = Sway {
        bones: &list,
        solids: &solids,
        air,
        film: &film,
        ends: vec![(DVec3::ZERO, DVec3::ZERO); n],
        calm: vec![DVec3::ZERO; n],
        world: vec![DMat4::IDENTITY; n],
        stiff: vec![DMat4::IDENTITY; n],
        turned: vec![DQuat::IDENTITY; n],
        aside: vec![DQuat::IDENTITY; n],
    };
    let h = 1.0 / (frames_per_second(scene) * STEPS as f64);
    // It has hung there for a while before the first frame.
    let rest_steps = (3.0 / h) as usize;
    for s in 0..rest_steps {
        sway.step(0, 0.0, h, (s as f64 - rest_steps as f64) * h, s == 0);
    }
    let frames = (w.to - w.from) as usize + 1;
    let mut turns: Vec<Vec<Vec<f64>>> = vec![Vec::with_capacity(frames); n];
    let mut last = vec![DQuat::IDENTITY; n];
    for k in 0..frames {
        for i in 0..n {
            let mut q = sway.turn(i, k);
            if q.dot(last[i]) < 0.0 {
                q = -q;
            }
            last[i] = q;
            turns[i].push(q.to_array().to_vec());
        }
        if k + 1 < frames {
            for s in 1..=STEPS {
                let t = s as f64 / STEPS as f64;
                sway.step(k, t, h, (k as f64 + t) * h * STEPS as f64, false);
            }
        }
    }
    for (b, t) in list.iter().zip(&turns) {
        write_track(scene, &b.id, TrackPath::Rotation, w.from, t, 2e-4);
        if !b.moves.is_empty() {
            write_track(scene, &b.id, TrackPath::Translation, w.from, &b.moves, 1e-4);
        }
    }
    Ok(n)
}

const HAIR: [&str; 4] = ["hair", "ponytail", "pigtail", "braid"];
const SKIRT: [&str; 1] = ["skirt"];

/// Topmost joints below a node that have one of these words in their names.
fn loose(scene: &Scene, id: &str, called: &[&str]) -> Vec<String> {
    let joints: BTreeSet<&String> = scene.skins.values().flat_map(|s| &s.joints).collect();
    let hair = |n: &String| {
        let own = n.strip_prefix(id).filter(|o| !o.is_empty()).unwrap_or(n);
        words(own).iter().any(|w| called.contains(&w.as_str()))
    };
    let all: Vec<String> = subtree(scene, id)
        .into_iter()
        .filter(|n| joints.contains(n) && hair(n))
        .collect();
    let set: BTreeSet<&String> = all.iter().collect();
    let top = |n: &&String| {
        let up = scene.nodes[*n].parent.as_ref();
        !up.is_some_and(|u| set.contains(u))
    };
    all.iter().filter(top).cloned().collect()
}

/// First and last frame of what moves these nodes or what they hang from.
fn moving(scene: &Scene, roots: &[String]) -> Option<(i64, i64)> {
    let mut ids: BTreeSet<&String> = BTreeSet::new();
    for r in roots {
        let mut at = scene.nodes[r].parent.as_ref();
        while let Some(a) = at {
            ids.insert(a);
            at = scene.nodes[a].parent.as_ref();
        }
    }
    let of = scene.tracks.iter().filter(|((n, _), _)| ids.contains(n));
    let keys = of.filter_map(|(_, t)| Some((t.keys.first()?.0, t.keys.last()?.0)));
    let (a, b) = keys.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))?;
    Some((
        a.div_euclid(TICKS_PER_FRAME),
        -(-b).div_euclid(TICKS_PER_FRAME),
    ))
}

/// Joints among these that a constraint places.
fn tied(scene: &Scene, roots: &[String]) -> Option<(String, String)> {
    let all: BTreeSet<String> = roots.iter().flat_map(|r| subtree(scene, r)).collect();
    scene.constraints.iter().find_map(|(c, k)| {
        let k = k.on_node().then(|| k.followers())?;
        let j = k.iter().find(|f| all.contains(**f))?;
        Some((c.clone(), (**j).to_owned()))
    })
}

/// The hair and the skirt of a character go along with a movement it was just given.
pub fn hair_follows(scene: &mut Scene, cx: &Ctx, id: &str) -> Result<(), ErrorInfo> {
    for (called, skirt) in [(&HAIR[..], false), (&SKIRT[..], true)] {
        let roots = loose(scene, id, called);
        if roots.is_empty() || tied(scene, &roots).is_some() {
            continue;
        }
        let Some((from, to)) = moving(scene, &roots) else {
            continue;
        };
        let wanted = Wanted {
            roots: &roots,
            frame: Some(id),
            fresh: true,
            skirt,
            from: from.min(0).max(to - MAX_FRAMES as i64),
            to,
        };
        swing(scene, cx, &wanted, &air(cx, id, None, skirt)?)?;
    }
    Ok(())
}

fn air(cx: &Ctx, id: &str, o: Option<&p::JointsSwing>, skirt: bool) -> Result<Air, ErrorInfo> {
    let get = |name: &str, v: Option<f64>, or: f64, lo: f64, hi: f64| {
        let v = finite(cx, name, v.unwrap_or(or))?;
        if (lo..=hi).contains(&v) {
            return Ok(v);
        }
        Err(invalid(
            cx,
            name,
            id,
            format!("must be {lo} to {hi}, got {v}"),
        ))
    };
    let hair = o.is_none_or(|o| o.character.is_some());
    let stiff = get(
        "stiffness",
        o.and_then(|o| o.stiffness),
        match (hair, skirt) {
            (_, true) => 0.5,
            (true, _) => 0.35,
            _ => 0.25,
        },
        0.0,
        1.0,
    )?;
    let gravity = o.and_then(|o| o.gravity);
    Ok(Air {
        spring: 6.0 * stiff.powf(1.5),
        damping: get(
            "damping",
            o.and_then(|o| o.damping),
            if hair { 0.6 } else { 0.35 },
            0.0,
            1.0,
        )?,
        gravity: match gravity {
            Some(_) => Some(get("gravity", gravity, 1.0, -10.0, 10.0)?),
            None => None,
        },
        wind: match o.and_then(|o| o.wind) {
            Some(w) => vector(cx, "wind", w, 100.0)?,
            None => DVec3::ZERO,
        },
        limit: get(
            "limit_deg",
            o.and_then(|o| o.limit_deg),
            match (hair, skirt) {
                (_, true) => 28.0,
                (true, _) => 35.0,
                _ => 80.0,
            },
            0.0,
            180.0,
        )?
        .to_radians(),
        collide: o.and_then(|o| o.collide).unwrap_or(true),
    })
}

pub fn joints_swing(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::JointsSwing,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let (mut roots, frame, name) = match (&o.character, &o.nodes) {
        (Some(id), None) => {
            require(scene, cx, "character", id, Kind::Node)?;
            let more = ["tail", "ear", "strap", "ribbon", "antenna"];
            let roots = loose(scene, id, &[&HAIR[..], &more[..]].concat());
            if roots.is_empty() && loose(scene, id, &SKIRT).is_empty() {
                let m = format!("'{id}' has no joints for hair, a skirt, a tail or ears");
                return Err(invalid(cx, "character", id, m).with_hint(
                    "People have them with hair `long`, `bob` or `ponytail`, and with a skirt or dress. Else name the joints or nodes that swing: \"nodes\":[\"tail_1\"]; all below them swing too.",
                ));
            }
            (roots, Some(id.as_str()), id.clone())
        }
        (None, Some(list)) if !list.is_empty() => {
            for (i, id) in list.iter().enumerate() {
                require(scene, cx, &format!("nodes/{i}"), id, Kind::Node)?;
            }
            let all: BTreeSet<&String> = list.iter().collect();
            let mut roots = Vec::new();
            for id in list {
                let mut up = scene.nodes[id].parent.as_ref();
                while up.is_some_and(|u| !all.contains(u)) {
                    up = up.and_then(|u| scene.nodes[u].parent.as_ref());
                }
                if up.is_none() && !roots.contains(id) {
                    roots.push(id.clone());
                }
            }
            (roots, None, list[0].clone())
        }
        _ => {
            let m = "give either `character` (its hair, tail and ears) or `nodes` (the first of each chain)";
            return Err(cx.err(p::ErrorCode::InvalidValue, "nodes", m));
        }
    };
    let field = if frame.is_some() {
        "character"
    } else {
        "nodes"
    };
    let loose_parts = roots.len();
    let skirt = frame.map(|id| loose(scene, id, &SKIRT));
    roots.extend(skirt.into_iter().flatten());
    if let Some((c, j)) = tied(scene, &roots) {
        let m = format!("'{j}' is already placed by the constraint '{c}'");
        let hint = format!("Delete it first: {{\"op\":\"constraint.delete\",\"id\":\"{c}\"}}.");
        return Err(invalid(cx, field, &j, m).with_hint(hint));
    }
    let count: usize = roots.iter().map(|r| subtree(scene, r).len()).sum();
    if count > 2000 {
        let m = format!("{count} nodes swing here; at most 2000");
        return Err(invalid(cx, field, &name, m));
    }
    let of = |skirt| air(cx, &name, Some(o), skirt);

    let (air, wide) = (of(false)?, of(true)?);
    let span = moving(scene, &roots);
    let from = o.from.unwrap_or(span.map_or(0, |s| s.0.min(0)));
    let to =
        o.to.or(span.map(|s| s.1))
            .unwrap_or(from + 90)
            .max(from + 1);
    if from.unsigned_abs() > 1_000_000 {
        return Err(invalid(
            cx,
            "from",
            &name,
            "must be within a million frames",
        ));
    }
    if o.to.is_some_and(|t| t <= from) || to - from > MAX_FRAMES as i64 {
        let m = format!(
            "to must be after from ({from}) and at most {MAX_FRAMES} frames later; got {to}"
        );
        return Err(invalid(cx, "to", &name, m));
    }
    let mut n = 0;
    let (hair, hem) = roots.split_at(loose_parts);
    for (roots, skirt, air) in [(hair, false, &air), (hem, true, &wide)] {
        if roots.is_empty() {
            continue;
        }
        let wanted = Wanted {
            roots,
            frame,
            fresh: frame.is_some(),
            skirt,
            from,
            to,
        };
        n += swing(scene, cx, &wanted, air)?;
    }
    for id in roots.iter().flat_map(|r| subtree(scene, r)) {
        ch.update(&id);
    }
    if span.is_none() && air.wind == DVec3::ZERO && air.gravity.is_none() {
        ch.warnings.push(format!(
            "joints.swing '{name}': nothing that carries it moves, so it hangs still. Move the character or the node above first, or give `wind`"
        ));
    }
    ch.notes.push(format!(
        "joints.swing '{name}': {n} joints in {} chains swing from frame {from} to {to}",
        roots.len()
    ));
    Ok(())
}
