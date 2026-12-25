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
        });
    }
    let spot = |b: &Bone| rest.world[&b.id].w_axis.truncate();
    let reach = |b: &Bone| spot(b).distance(rest.world[&b.id].transform_point3(b.tip));
    let mut start: Vec<usize> = (0..out.len()).filter(|k| out[*k].up.is_err()).collect();
    start.push(out.len());
    for w in start.windows(3) {
        let (a, b) = (w[0]..w[1], w[1]..w[2]);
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
                None => way.lerp(calm, 0.75).normalize_or(way),
            };
            let mut pull = (at + shape * long - end) * w * w;
            pull += match air.gravity {
                Some(g) => DVec3::NEG_Y * G * g,
                None => (DVec3::NEG_Y - lean * own * b.down) * G,
            };
            for n in &b.beside {
                pull +=
                    (at + self.turned[*n] * way * long - end) * TOGETHER / b.beside.len() as f64;
            }
            // Gusts pass over neighbours at almost the same time.
            let gust = noise(DVec3::new(clock * 1.7, 0.0, 0.0) - end * 0.8, 77, None);
            let wind = air.wind * (1.0 + 0.7 * gust).max(0.0);
            let inner = 2.0 * air.damping * w + 1.5 * air.damping;
            let outer = 0.6 + 2.0 * air.damping;
            let v = (v + (pull + go * inner + wind * outer) * h) / (1.0 + (inner + outer) * h);
            let mut dir = (end + v * h - at).normalize_or(way);
            let free = at + dir * long;
            for _ in 0..2 {
                for (s, r) in body.iter().zip(&b.near) {
                    let q = at + dir * long;
                    let from = q - nearest(*s, q);
                    let d = from.length();
                    if d < *r && d > 1e-9 {
                        dir = (q + from * ((r - d) / d) - at).normalize_or(dir);
                    }
                }
            }
            let pushed = (at + dir * long - free).normalize_or_zero();
            let mut lean = DQuat::from_rotation_arc(way, dir);
            let angle = way.angle_between(dir);
            if angle > air.limit {
                lean = DQuat::IDENTITY.slerp(lean, air.limit / angle);
                dir = lean * way;
            }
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
    from: i64,
    to: i64,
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
    let solids = if air.collide {
        solids(scene, &chain, &above)
    } else {
        Vec::new()
    };
    for b in &mut list {
        let end = rest.world[&b.id].transform_point3(b.tip);
        let near = |s: &Solid| {
            let m = rest.world[&s.joint];
            let far = end.distance(nearest(s.ends.map(|e| m.transform_point3(e)), end));
            far.min(s.radius * m.x_axis.truncate().length())
        };
        b.near = solids.iter().map(near).collect();
    }

    let mut ids: Vec<&str> = above.iter().map(String::as_str).collect();
    ids.extend(solids.iter().map(|s| s.joint.as_str()));
    if !w.fresh {
        ids.extend(chain.iter().map(String::as_str));
    }
    ids.sort_unstable();
    ids.dedup();
    let film = poses(scene, cx, Some((w.from, w.to)), &ids)?.0;
    for b in &mut list {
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
    }
    Ok(n)
}

/// Topmost joints below a node that are hair by their names.
fn loose(scene: &Scene, id: &str, more: &[&str]) -> Vec<String> {
    let joints: BTreeSet<&String> = scene.skins.values().flat_map(|s| &s.joints).collect();
    let hair = |n: &String| {
        let own = n.strip_prefix(id).filter(|o| !o.is_empty()).unwrap_or(n);
        words(own).iter().any(|w| {
            ["hair", "ponytail", "pigtail", "braid"].contains(&w.as_str())
                || more.contains(&w.as_str())
        })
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

/// The hair of a character goes along with a movement it was just given.
pub fn hair_follows(scene: &mut Scene, cx: &Ctx, id: &str) -> Result<(), ErrorInfo> {
    let roots = loose(scene, id, &[]);
    if roots.is_empty() || tied(scene, &roots).is_some() {
        return Ok(());
    }
    let Some((from, to)) = moving(scene, &roots) else {
        return Ok(());
    };
    let wanted = Wanted {
        roots: &roots,
        frame: Some(id),
        fresh: true,
        from: from.min(0).max(to - MAX_FRAMES as i64),
        to,
    };
    swing(scene, cx, &wanted, &air(cx, id, None)?)?;
    Ok(())
}

fn air(cx: &Ctx, id: &str, o: Option<&p::JointsSwing>) -> Result<Air, ErrorInfo> {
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
        if hair { 0.35 } else { 0.25 },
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
            if hair { 35.0 } else { 80.0 },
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
    let (roots, frame, name) = match (&o.character, &o.nodes) {
        (Some(id), None) => {
            require(scene, cx, "character", id, Kind::Node)?;
            let roots = loose(scene, id, &["tail", "ear", "strap", "ribbon", "antenna"]);
            if roots.is_empty() {
                let m = format!("'{id}' has no joints for hair, a tail or ears");
                return Err(invalid(cx, "character", id, m).with_hint(
                    "People have them with hair `long`, `bob` or `ponytail`. Else name the joints or nodes that swing: \"nodes\":[\"tail_1\"]; all below them swing too.",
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
    let air = air(cx, &name, Some(o))?;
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
    let wanted = Wanted {
        roots: &roots,
        frame,
        fresh: frame.is_some(),
        from,
        to,
    };
    let n = swing(scene, cx, &wanted, &air)?;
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
