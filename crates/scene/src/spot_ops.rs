//! Names of things in place of points, in the steps of `character.move`: "sit on the chair",
//! "look at the clock".

use super::super::{require, Ctx};
use super::physics_ops::{invalid, poses, subtree};
use super::stand_ops::heights_at;
use crate::model::{Kind, Scene};
use engine3d_geometry::Aabb;
use engine3d_protocol::{self as p, ErrorInfo, MoveKind, MoveStep, Places, Spot};
use glam::{DMat4, DVec2, DVec3};

/// The steps with a point for every name, and which of those asked for each was.
pub(super) type Placed = (p::CharacterMove, Vec<usize>);

/// Puts back what an error calls a step by its place among those worked out.
pub(super) fn as_asked(mut e: ErrorInfo, of: &[usize]) -> ErrorInfo {
    let path = e.path.take().map(|path| {
        let mut parts: Vec<String> = path.split('/').map(str::to_owned).collect();
        let at = parts.iter().position(|w| w == "steps").map_or(0, |k| k + 1);
        let own = parts.get(at).and_then(|w| w.parse::<usize>().ok());
        if let Some(i) = own.and_then(|k| of.get(k)) {
            parts[at] = i.to_string();
        }
        parts.join("/")
    });
    e.path = path;
    e
}

/// A thing as it stands at the start: the box around it, in its own directions.
struct Thing {
    /// Turns its own directions into those of the world.
    turn: DMat4,
    around: Aabb,
    /// Has joints: a person or an animal.
    alive: bool,
}

impl Thing {
    fn world(&self, q: DVec3) -> DVec3 {
        self.turn.transform_point3(q)
    }

    fn own(&self, q: DVec3) -> DVec3 {
        self.turn.transpose().transform_point3(q)
    }

    /// Where eyes go to: the face of the living.
    fn seen(&self) -> DVec3 {
        let mut q = self.around.center();
        if self.alive {
            q.y = self.around.max.y - 0.07 * (self.around.max.y - self.around.min.y);
        }
        self.world(q)
    }
}

struct Around<'a> {
    scene: &'a Scene,
    cx: &'a Ctx,
    who: &'a str,
    from: i64,
    leg: f64,
}

impl Around<'_> {
    fn thing(&self, field: &str, name: &str) -> Result<Thing, ErrorInfo> {
        let (scene, cx) = (self.scene, self.cx);
        require(scene, cx, field, name, Kind::Node)?;
        let all = subtree(scene, name);
        if all.iter().any(|n| n == self.who) {
            let m = format!("'{name}' is itself or carries it");
            return Err(invalid(cx, field, self.who, m));
        }
        let ids: Vec<&str> = all.iter().map(String::as_str).collect();
        let pose = poses(scene, cx, Some((self.from, self.from)), &ids)?;
        let pose = pose.at(0);
        let front = pose.world[name].z_axis.truncate();
        let yaw = if front.x.hypot(front.z) > 1e-3 * front.length() {
            front.x.atan2(front.z)
        } else {
            0.0
        };
        let turn = DMat4::from_rotation_y(yaw);
        let back = turn.transpose();
        let ticks = Some(self.from as f64 * crate::TICKS_PER_FRAME as f64);
        let mut around = Aabb::EMPTY;
        for n in &all {
            if let Some(b) = scene.mesh_bounds(n, &(back * pose.world[n]), ticks) {
                around = around.union(&b);
            }
        }
        if around.is_empty() {
            // A mark without a shape.
            let q = back.transform_point3(pose.world[name].w_axis.truncate());
            around = Aabb { min: q, max: q };
        }
        Ok(Thing {
            turn,
            around,
            alive: all.iter().any(|n| scene.nodes[n].skin.is_some()),
        })
    }

    fn seat(&self, field: &str, name: &str) -> Result<(Thing, DVec3), ErrorInfo> {
        let t = self.thing(field, name)?;
        let (lo, hi) = (t.around.min, t.around.max);
        let mut q = t.around.center();
        // The back of a chair takes room behind the seat.
        q.z += 0.06 * (hi.z - lo.z);
        q.y = hi.y;
        let mut at = t.world(q);
        let on = p::Names::One(name.to_owned());
        let [high] = heights_at(self.scene, self.cx, &on, self.who, [DVec2::new(at.x, at.z)])?;
        at.y = high.unwrap_or(at.y);
        Ok((t, at))
    }

    /// To the place in front of a seat, round it when coming from behind.
    fn before(&self, t: &Thing, seat: DVec3, at: DVec3) -> Vec<DVec3> {
        let (own, s) = (t.own(at), t.own(seat));
        let front = s.z + 0.5 * self.leg;
        let mut way = Vec::new();
        if own.z < s.z {
            let mid = t.around.center().x;
            let side = if own.x < mid { -1.0 } else { 1.0 };
            let half = (t.around.max.x - t.around.min.x) / 2.0;
            let x = mid + side * (half + 0.4 * self.leg);
            if own.z < t.around.min.z {
                way.push(DVec3::new(x, own.y, t.around.min.z));
            }
            way.push(DVec3::new(x, own.y, (s.z + front) / 2.0));
        }
        way.push(DVec3::new(s.x, own.y, front));
        way.into_iter().map(|q| t.world(q)).collect()
    }

    /// Up to a thing, from where it comes.
    fn beside(&self, t: &Thing, at: DVec3) -> DVec3 {
        let own = t.own(at);
        let near = own.clamp(t.around.min, t.around.max);
        let away = DVec2::new(own.x - near.x, own.z - near.z);
        let far = away.length();
        let bare = t.around.max.x - t.around.min.x < 1e-9;
        if bare || far < 1e-6 {
            return t.world(near).with_y(at.y);
        }
        let k = (0.5 * self.leg).min(far) / far;
        t.world(DVec3::new(near.x + away.x * k, own.y, near.z + away.y * k))
    }
}

/// `None` when there are only points. `at` and `yaw`: where it stands and looks.
pub(super) fn placed(
    scene: &Scene,
    cx: &Ctx,
    o: &p::CharacterMove,
    from: i64,
    (mut at, mut yaw): (DVec3, f64),
    leg: f64,
) -> Result<Option<Placed>, ErrorInfo> {
    let named = |s: &Option<Spot>| matches!(s, Some(Spot::Of(_)));
    let any = |s: &MoveStep| {
        [&s.face, &s.look, &s.seat].into_iter().any(named) || matches!(s.to, Some(Places::Of(_)))
    };
    if !o.steps.iter().any(any) {
        return Ok(None);
    }
    let all = Around {
        scene,
        cx,
        who: &o.character,
        from,
        leg,
    };
    let mut out = p::CharacterMove {
        steps: Vec::with_capacity(o.steps.len() + 4),
        ..o.clone()
    };
    let mut of = Vec::new();
    for (i, asked) in o.steps.iter().enumerate() {
        let field = |f: &str| format!("steps/{i}/{f}");
        let mut s = asked.clone();
        for (f, spot) in [("face", &mut s.face), ("look", &mut s.look)] {
            if let Some(Spot::Of(name)) = spot {
                let seen = all.thing(&field(f), name)?.seen();
                *spot = Some(Spot::At(seen.to_array()));
            }
        }
        if let Some(Places::Of(name)) = &asked.to {
            let t = all.thing(&field("to"), name)?;
            let next = o.steps.get(i + 1).and_then(|n| n.seat.as_ref());
            let goes = asked.kind != MoveKind::Jump;
            let way = if goes && next == Some(&Spot::Of(name.clone())) {
                let (t, seat) = all.seat(&field("to"), name)?;
                all.before(&t, seat, at)
            } else {
                vec![all.beside(&t, at)]
            };
            let mut way: Vec<[f64; 3]> = way.iter().map(DVec3::to_array).collect();
            s.to = Some(match way.len() {
                1 => Places::One(way.remove(0)),
                _ => Places::Many(way),
            });
        }
        if let Some(Spot::Of(name)) = &asked.seat {
            let (t, seat) = all.seat(&field("seat"), name)?;
            s.seat = Some(Spot::At(seat.to_array()));
            // Not in front of it yet: there first.
            let own = t.own(at) - t.own(seat);
            let there = own.x.abs() < 0.35 * leg && (0.25 * leg..0.8 * leg).contains(&own.z);
            if asked.kind == MoveKind::Sit && !there {
                let way = all.before(&t, seat, at);
                at = way[way.len() - 1];
                out.steps.push(MoveStep {
                    kind: MoveKind::Walk,
                    to: Some(Places::Many(way.iter().map(DVec3::to_array).collect())),
                    seconds: None,
                    speed: None,
                    height: None,
                    face: None,
                    look: None,
                    arms: asked.arms.filter(|a| *a == p::MoveArms::Carry),
                    seat: None,
                });
                of.push(i);
            }
        }
        // Where that leads, near enough to tell from where it comes next.
        let way = match &s.to {
            Some(Places::One(q)) => std::slice::from_ref(q),
            Some(Places::Many(all)) => &all[..],
            _ => &[],
        };
        for q in way {
            let q = DVec3::from_array(*q);
            if q.distance_squared(at) > 1e-12 {
                yaw = (q.x - at.x).atan2(q.z - at.z);
            }
            at = q;
        }
        let goes = matches!(s.kind, MoveKind::Walk | MoveKind::Trot | MoveKind::Run);
        if goes && way.is_empty() {
            let speed = s
                .speed
                .unwrap_or(if s.kind == MoveKind::Walk { 1.35 } else { 3.5 });
            at += DVec3::new(yaw.sin(), 0.0, yaw.cos()) * speed * s.seconds.unwrap_or(3.0);
        }
        if let Some(q) = s.face.as_ref().and_then(Spot::point) {
            yaw = (q[0] - at.x).atan2(q[2] - at.z);
        }
        out.steps.push(s);
        of.push(i);
    }
    Ok(Some((out, of)))
}
