//! Constraints: what things and bones are led by.

use super::file::At;
use super::motion::Curves;
use super::pose::{angles, field, parts, put, Rig, Stage, OFF};
use glam::{DMat3, DMat4, DQuat, DVec3};

/// What is led.
#[derive(Clone, Copy)]
pub enum Who<'w, 'a> {
    Thing(&'w At<'a>),
    Bone(&'w At<'a>, &'w Rig, usize),
}

impl<'a> Who<'_, 'a> {
    fn of(&self) -> &At<'a> {
        match self {
            Who::Thing(o) | Who::Bone(o, ..) => o,
        }
    }

    fn order(&self) -> i64 {
        match self {
            Who::Thing(o) => o.n("rotmode").max(1),
            Who::Bone(_, rig, i) => rig.bones[*i].order(),
        }
    }

    pub fn path(&self, c: &At, what: &str) -> String {
        match self {
            Who::Thing(_) => field(c, what),
            Who::Bone(_, rig, i) => format!("{}{}", rig.bones[*i].path(), field(c, what)),
        }
    }
}

pub fn axis(flag: i64) -> DVec3 {
    let a = [DVec3::X, DVec3::Y, DVec3::Z][(flag.rem_euclid(6) % 3) as usize];
    if flag.rem_euclid(6) > 2 {
        -a
    } else {
        a
    }
}

/// Two places on top of each other, with the sizes kept to their own axes.
fn aligned(a: &DMat4, b: &DMat4) -> DMat4 {
    let ((sa, ra, _), (sb, rb, _)) = (parts(a), parts(b));
    put(sa * sb, ra * rb, (*a * *b).w_axis.truncate())
}

/// Everything apart: places added, turns and sizes multiplied.
fn split(a: &DMat4, b: &DMat4) -> DMat4 {
    let ((sa, ra, ta), (sb, rb, tb)) = (parts(a), parts(b));
    put(sa * sb, ra * rb, ta + tb)
}

/// How long each axis is.
fn sizes(m: &DMat4) -> DVec3 {
    let l = |v: glam::DVec4| v.truncate().length();
    DVec3::new(l(m.x_axis), l(m.y_axis), l(m.z_axis))
}

/// The same with axes of other sizes.
fn resized(m: &DMat4, by: DVec3) -> DMat4 {
    *m * DMat4::from_scale(by)
}

/// A turn by three angles, as near as it can be written to other three.
fn angles_near(mode: i64, m: &DMat4, to: [f64; 3]) -> [f64; 3] {
    let all = angles(mode, super::reach::turn(m));
    let close = |a: [f64; 3]| {
        let mut a = a;
        for (a, to) in a.iter_mut().zip(to) {
            *a -= ((*a - to) / std::f64::consts::TAU).round() * std::f64::consts::TAU;
        }
        a
    };
    let far = |a: &[f64; 3]| (0..3).map(|k| (a[k] - to[k]).abs()).sum::<f64>();
    let [a, b] = all.map(close);
    if far(&a) <= far(&b) {
        a
    } else {
        b
    }
}

/// Turned so that one axis looks along `way` and another as near to `high` as that allows.
fn looking(way: DVec3, high: DVec3, look: DVec3, up: DVec3) -> DQuat {
    let high = high
        .reject_from_normalized(way)
        .try_normalize()
        .unwrap_or(DVec3::Y);
    let to = DMat3::from_cols(way, high, way.cross(high));
    let own = DMat3::from_cols(look, up, look.cross(up));
    DQuat::from_mat3(&(to * own.transpose()))
}

fn turned_by(mode: i64, a: [f64; 3]) -> DQuat {
    super::pose::euler(mode, a)
}

fn range(d: &At, bits: [i64; 2], k: usize) -> [Option<f64>; 2] {
    let names = [["xmin", "xmax"], ["ymin", "ymax"], ["zmin", "zmax"]][k];
    [0, 1].map(|i| (d.n("flag") & bits[i] != 0).then(|| d.f(names[i])))
}

fn kept(v: f64, [lo, hi]: [Option<f64>; 2]) -> f64 {
    let v = lo.map_or(v, |lo| v.max(lo));
    hi.map_or(v, |hi| v.min(hi))
}

impl<'a> Stage<'a> {
    /// A matrix of the world as it is told in one of the spaces of a constraint.
    fn told(&self, who: &Who<'_, 'a>, m: DMat4, space: i64, c: &At<'a>, frame: f64) -> DMat4 {
        match (space, who) {
            (2, Who::Bone(o, ..)) => self.world(o, frame).inverse() * m,
            (3, Who::Bone(o, rig, i)) => {
                rig.bones[*i].rest.inverse() * self.world(o, frame).inverse() * m
            }
            (1, Who::Bone(o, rig, i)) => {
                self.near(o, rig, *i, self.world(o, frame).inverse() * m, frame)
            }
            (1, Who::Thing(o)) => self.base(o, frame).inverse() * m,
            (5, _) => self.custom(c, frame).inverse() * m,
            _ => m,
        }
    }

    fn untold(&self, who: &Who<'_, 'a>, m: DMat4, space: i64, c: &At<'a>, frame: f64) -> DMat4 {
        match (space, who) {
            (2, Who::Bone(o, ..)) => self.world(o, frame) * m,
            (3, Who::Bone(o, rig, i)) => self.world(o, frame) * rig.bones[*i].rest * m,
            (1, Who::Bone(o, rig, i)) => self.world(o, frame) * self.far(o, rig, *i, m, frame),
            (1, Who::Thing(o)) => self.base(o, frame) * m,
            (5, _) => self.custom(c, frame) * m,
            _ => m,
        }
    }

    /// What the numbers of a thing are seen from. Without a parent: its own axes.
    pub fn base(&self, o: &At<'a>, frame: f64) -> DMat4 {
        match o.go("parent") {
            Some(_) => self.outside(o, frame),
            None => DMat4::from_quat(parts(&self.numbers(o, frame)).1),
        }
    }

    fn custom(&self, c: &At<'a>, frame: f64) -> DMat4 {
        let Some(t) = c.go("space_object") else {
            return DMat4::IDENTITY;
        };
        let w = self.world(&t, frame);
        let bone = self
            .rig(&t)
            .and_then(|r| Some((r.named(&c.s("space_subtarget"))?, r)));
        bone.map_or(w, |(i, r)| w * self.bone(&t, &r, i, frame))
    }

    pub fn influence(&self, who: &Who<'_, 'a>, c: &At<'a>, frame: f64) -> f64 {
        let by = self.moves(who.of()).at(&who.path(c, "influence"), 0, frame);
        by.unwrap_or_else(|| c.f("enforce")).clamp(0.0, 1.0)
    }

    /// Whether a constraint does anything, now or later.
    pub fn works(&self, who: &Who<'_, 'a>, c: &At<'a>) -> bool {
        let path = || who.path(c, "influence");
        let strong = || {
            c.f("enforce") > 0.0 || {
                let p = path();
                let found = self.moves(who.of()).paths().any(|q| q == p);
                found
            }
        };
        c.n("flag") & OFF == 0 && strong()
    }

    /// Where a target of a constraint is, in the world: itself, or a spot along a bone of it.
    pub fn target(&self, t: &At<'a>, bone: &str, along: f64, frame: f64) -> DMat4 {
        let w = self.world(t, frame);
        if bone.is_empty() {
            return w;
        }
        let Some(rig) = self.rig(t) else {
            self.note(
                &t.name(),
                "leads others by some of its points; all of it does here",
            );
            return w;
        };
        match rig.named(bone) {
            Some(i) => {
                let m = w * self.bone(t, &rig, i, frame);
                let mut out = m;
                out.w_axis = m * DVec3::new(0.0, rig.bones[i].long * along, 0.0).extend(1.0);
                out
            }
            None => w,
        }
    }

    /// What is led after one constraint, in the world.
    pub fn led(&self, who: &Who<'_, 'a>, c: &At<'a>, was: DMat4, frame: f64) -> DMat4 {
        let Some(d) = c.go("data") else { return was };
        let by = self.influence(who, c, frame);
        if by <= 0.0 {
            return was;
        }
        let kind = d.kind();
        let bone = || match d.has("subtarget") {
            true => d.s("subtarget"),
            false => String::new(),
        };
        let to = d.go("tar").map(|t| {
            let name = bone();
            let w = self.target(&t, &name, c.f("headtail"), frame);
            let rig = self.rig(&t).filter(|_| !name.is_empty());
            let seen = match rig.as_ref().and_then(|r| Some((r, r.named(&name)?))) {
                Some((r, i)) => Who::Bone(&t, r, i),
                None => Who::Thing(&t),
            };
            let m = match c.n("tarspace") {
                // As its own numbers, but along the axes of what is led.
                6 => {
                    let m = self.told(&seen, w, 1, c, frame);
                    let turn = |w: &Who| match w {
                        Who::Bone(_, r, i) => parts(&r.bones[*i].rest).1,
                        Who::Thing(_) => DQuat::IDENTITY,
                    };
                    let q = DMat4::from_quat(turn(who).inverse() * turn(&seen));
                    q * m * q.inverse()
                }
                s => self.told(&seen, w, s, c, frame),
            };
            (t, m)
        });
        let m = self.told(who, was, c.n("ownspace"), c, frame);
        let Some(m) = self.ruled(who, c, &d, kind, m, to, frame) else {
            return was;
        };
        let m = self.untold(who, m, c.n("ownspace"), c, frame);
        if !m.is_finite() {
            return was;
        }
        if by >= 1.0 {
            return m;
        }
        let ((s, r, t), (s2, r2, t2)) = (parts(&was), parts(&m));
        put(s.lerp(s2, by), r.slerp(r2, by), t.lerp(t2, by))
    }

    /// In the spaces of the constraint. Nothing if it has nothing to do.
    #[allow(clippy::too_many_arguments)]
    fn ruled(
        &self,
        who: &Who<'_, 'a>,
        c: &At<'a>,
        d: &At<'a>,
        kind: &str,
        m: DMat4,
        to: Option<(At<'a>, DMat4)>,
        frame: f64,
    ) -> Option<DMat4> {
        let (size, turn, at) = parts(&m);
        let flag = d.n("flag");
        let on = |k: usize| flag & (1 << k) != 0;
        let moved = |p: DVec3| {
            let mut m = m;
            m.w_axis = p.extend(1.0);
            m
        };
        // Those that need nobody else.
        match kind {
            "bLocLimitConstraint" => {
                let one = |k: usize| kept(at[k], range(d, [1 << (2 * k), 2 << (2 * k)], k));
                return Some(moved(DVec3::new(one(0), one(1), one(2))));
            }
            "bRotLimitConstraint" => {
                let order = match d.n("euler_order") {
                    0 => who.order(),
                    o => o,
                };
                let mut a = angles(order, super::reach::turn(&m))[0];
                for (k, a) in a.iter_mut().enumerate().filter(|k| on(k.0)) {
                    let [lo, hi] = range(d, [1 << k, 1 << k], k).map(Option::unwrap_or_default);
                    *a = within(*a, lo, hi);
                }
                return Some(put(size, turned_by(order, a), at));
            }
            "bSizeLimitConstraint" => {
                let now = sizes(&m);
                let one = |k: usize| {
                    let to = kept(now[k], range(d, [1 << (2 * k), 2 << (2 * k)], k));
                    if now[k] > 1e-12 {
                        to / now[k]
                    } else {
                        1.0
                    }
                };
                return Some(resized(&m, DVec3::new(one(0), one(1), one(2))));
            }
            "bSameVolumeConstraint" => {
                let now = sizes(&m);
                let free = flag.clamp(0, 2) as usize;
                let others = [(free + 1) % 3, (free + 2) % 3];
                let all = now.x * now.y * now.z;
                let volume = d.f("volume");
                let mut by = DVec3::ONE;
                let side = now[others[0]] * now[others[1]];
                match d.n("mode") {
                    // By the free axis alone.
                    2 => {
                        let f = (volume / now[free].max(1e-12)).sqrt();
                        others.iter().for_each(|k| by[*k] = f);
                    }
                    1 => {
                        let f = (volume / all.max(1e-12)).sqrt() * side.sqrt();
                        others.iter().for_each(|k| by[*k] = f);
                    }
                    _ => {
                        let f = (volume / all.max(1e-12)).sqrt();
                        others.iter().for_each(|k| by[*k] = f);
                    }
                }
                return Some(resized(&m, by));
            }
            "bPivotConstraint" => return Some(pivoted(d, m, to)),
            "bArmatureConstraint" => return self.borne(d, m, frame),
            _ => {}
        }
        let Some((t, to)) = to else {
            if !matches!(
                kind,
                "bTrackToConstraint"
                    | "bDampTrackConstraint"
                    | "bLockTrackConstraint"
                    | "bStretchToConstraint"
            ) {
                self.unknown(who, c);
            }
            return None;
        };
        let (_, to_turn, to_at) = parts(&to);
        let some = |own: DVec3, other: DVec3| {
            let one = |k: usize| if on(k) { other[k] } else { own[k] };
            DVec3::new(one(0), one(1), one(2))
        };
        Some(match kind {
            "bFollowPathConstraint" => {
                // Only curves that are meant as a way.
                let data = t
                    .go("data")
                    .filter(|d| t.n("type") == super::CURVE && d.n("flag") & 8 != 0)?;
                self.along(who, c, d, &data, frame)
                    .map(|there| to * there * m)?
            }
            "bTrackToConstraint" => {
                let way = (to_at - at).try_normalize()?;
                let high = match d.n("flags") & 1 != 0 {
                    true => to.z_axis.truncate().try_normalize()?,
                    false => DVec3::Z,
                };
                let q = looking(
                    way,
                    high,
                    axis(d.n("reserved1")),
                    axis(d.n("reserved2") % 3),
                );
                put(size, q, at)
            }
            "bDampTrackConstraint" => {
                let way = (to_at - at).try_normalize()?;
                let now = turn * axis(d.n("trackflag"));
                DMat4::from_translation(at)
                    * DMat4::from_quat(DQuat::from_rotation_arc(now, way))
                    * DMat4::from_translation(-at)
                    * m
            }
            "bLockTrackConstraint" => {
                let about = turn * axis(d.n("lockflag") % 3);
                let way = (to_at - at).reject_from_normalized(about).try_normalize()?;
                let now = turn * axis(d.n("trackflag"));
                let angle = about.dot(now.cross(way)).atan2(now.dot(way));
                put(size, DQuat::from_axis_angle(about, angle) * turn, at)
            }
            "bStretchToConstraint" => {
                let long = to_at.distance(at);
                let way = (to_at - at).try_normalize()?;
                let first = match d.f("orglength") {
                    o if o > 0.0 => o,
                    _ => long,
                };
                let dist = long / size.y.abs().max(1e-12);
                let mut thick = (first / dist).powf(d.f("bulge"));
                if flag & 2 != 0 && thick > 1.0 {
                    thick = thick.min(d.f("bulge_max").max(1.0));
                }
                if flag & 1 != 0 && thick < 1.0 {
                    thick = thick.max(d.f("bulge_min").clamp(0.0, 1.0));
                }
                let (x, z) = match d.n("volmode") {
                    0 => (thick.sqrt(), thick.sqrt()),
                    1 => (thick, 1.0),
                    2 => (1.0, thick),
                    _ => (1.0, 1.0),
                };
                let own = super::reach::turn(&m);
                let q = match d.n("plane") {
                    0 => {
                        let z = own.x_axis.cross(way).try_normalize()?;
                        DQuat::from_mat3(&DMat3::from_cols(way.cross(z), way, z))
                    }
                    2 => {
                        let x = way.cross(own.z_axis).try_normalize()?;
                        DQuat::from_mat3(&DMat3::from_cols(x, way, x.cross(way)))
                    }
                    _ => DQuat::from_rotation_arc(turn * DVec3::Y, way) * turn,
                };
                put(size * DVec3::new(x, dist / first, z), q, at)
            }
            "bLocateLikeConstraint" => {
                let sign = |k: usize| if on(4 + k) { -1.0 } else { 1.0 };
                let more = if on(7) { at } else { DVec3::ZERO };
                let to = to_at * DVec3::new(sign(0), sign(1), sign(2)) + more;
                moved(some(at, to))
            }
            "bRotateLikeConstraint" => {
                let mix = d.n("mix_mode");
                if flag & 0x77 == 7 && mix == 0 {
                    return Some(put(size, to_turn, at));
                }
                let order = match d.n("euler_order") {
                    0 => who.order(),
                    o => o,
                };
                let own = angles(order, super::reach::turn(&m))[0];
                let mut a = angles_near(order, &to, own);
                for (k, a) in a.iter_mut().enumerate() {
                    if !on(k) {
                        *a = if mix == 0 { own[k] } else { 0.0 };
                    } else if on(4 + k) {
                        *a = -*a;
                    }
                }
                let q = match mix {
                    0 => turned_by(order, a),
                    1 | 2 => turned_by(order, [0, 1, 2].map(|k| a[k] + own[k])),
                    3 => turned_by(order, a) * turn,
                    _ => turn * turned_by(order, a),
                };
                put(size, q, at)
            }
            "bSizeLikeConstraint" => {
                let now = sizes(&m);
                let mut to = sizes(&to);
                let power = if d.has("power") { d.f("power") } else { 1.0 };
                (0..3).for_each(|k| to[k] = to[k].powf(power));
                if on(5) {
                    // As much as all its axes together.
                    let used = |k: usize| if on(k) { to[k] } else { 1.0 };
                    to = DVec3::splat((used(0) * used(1) * used(2)).cbrt());
                }
                if on(3) {
                    to = match on(4) {
                        true => to * now,
                        false => to + now - DVec3::ONE,
                    };
                }
                let one = |k: usize| match (on(k) || on(5)) && now[k] > 1e-12 {
                    true => to[k] / now[k],
                    false => 1.0,
                };
                resized(&m, DVec3::new(one(0), one(1), one(2)))
            }
            "bTransLikeConstraint" => match d.n("mix_mode") {
                0 => to,
                1 => aligned(&to, &m),
                2 => aligned(&m, &to),
                3 | 4 if d.n("mix_mode") == 3 => split(&to, &m),
                4 => split(&m, &to),
                5 => to * m,
                _ => m * to,
            },
            "bChildOfConstraint" => {
                // Of a bone in the space of its rig, the other is seen from there as well.
                let home = match who {
                    Who::Bone(o, ..) if c.n("ownspace") == 2 => self.world(o, frame).inverse(),
                    _ => DMat4::IDENTITY,
                };
                let back = super::pose::square(d, "invmat");
                if flag & 511 == 511 {
                    return Some(home * to * back * m);
                }
                let some = |m: &DMat4| {
                    let (s, r, t) = parts(m);
                    let a = angles(1, DMat3::from_quat(r))[0];
                    let pick = |k: usize, v: f64, none: f64| if on(k) { v } else { none };
                    put(
                        DVec3::new(pick(6, s.x, 1.0), pick(7, s.y, 1.0), pick(8, s.z, 1.0)),
                        turned_by(1, [0, 1, 2].map(|k| pick(3 + k, a[k], 0.0))),
                        DVec3::new(pick(0, t.x, 0.0), pick(1, t.y, 0.0), pick(2, t.z, 0.0)),
                    )
                };
                home * some(&to) * some(&back) * m
            }
            "bDistLimitConstraint" => {
                let (far, dist) = (at.distance(to_at), d.f("dist"));
                let goes = match d.n("mode") {
                    0 => far > dist,
                    1 => far < dist,
                    _ => true,
                };
                if !goes || dist == 0.0 || far < 1e-12 {
                    return None;
                }
                moved(to_at + (at - to_at) * (dist / far))
            }
            "bMinMaxConstraint" => {
                let k = d.n("minmaxflag").clamp(0, 5);
                let way = (k % 3) as usize;
                // Stands on a floor that may lean.
                let over = match flag & 4 != 0 {
                    true => put(DVec3::ONE, to_turn, to_at),
                    false => DMat4::from_translation(to_at),
                };
                let mut p = over.inverse().transform_point3(at);
                let edge = d.f("offset");
                if k > 2 {
                    p[way] = p[way].min(-edge);
                } else {
                    p[way] = p[way].max(edge);
                }
                moved(over.transform_point3(p))
            }
            "bTransformConstraint" => changed(d, &m, &to, who.order()),
            "bActionConstraint" => self.acted(who, c, d, m, &to, frame)?,
            _ => {
                self.unknown(who, c);
                return None;
            }
        })
    }

    fn unknown(&self, who: &Who<'_, 'a>, c: &At<'a>) {
        let whose = match who {
            Who::Thing(_) => String::new(),
            Who::Bone(_, rig, i) => format!("bone '{}' ", rig.bones[*i].name),
        };
        self.note(
            &who.of().name(),
            &format!(
                "{whose}is led by '{}', which is not worked out here; bake its movement in Blender first",
                c.s("name")
            ),
        );
    }

    /// Where somebody is on a way, as seen from the curve.
    fn along(
        &self,
        who: &Who<'_, 'a>,
        c: &At<'a>,
        d: &At<'a>,
        data: &At<'a>,
        frame: f64,
    ) -> Option<DMat4> {
        let (points, ways, closed) = super::curve::path(data)?;
        let how = d.n("followflag");
        let moves = self.moves(who.of());
        let own = |name: &str, field: &str| {
            moves
                .at(&who.path(c, name), 0, frame)
                .unwrap_or_else(|| d.f(field))
        };
        let part = if how & 2 != 0 {
            own("offset_factor", "offset_fac")
        } else {
            let now = self
                .moves(data)
                .at("eval_time", 0, frame)
                .unwrap_or_else(|| data.f("ctime"));
            (now - own("offset", "offset")) / data.f("pathlen").max(1.0)
        };
        let part = if closed {
            part.rem_euclid(1.0)
        } else {
            part.clamp(0.0, 1.0)
        };
        let n = points.len() - usize::from(!closed);
        let long: Vec<f64> = (0..n)
            .map(|i| points[i].distance(points[(i + 1) % points.len()]))
            .collect();
        let mut left = part * long.iter().sum::<f64>();
        let i = long.iter().position(|l| {
            let here = left <= *l;
            left -= if here { 0.0 } else { *l };
            here
        });
        let i = i.unwrap_or_else(|| {
            left = long[n - 1];
            n - 1
        });
        let t = (left / long[i].max(1e-12)).clamp(0.0, 1.0);
        let next = (i + 1) % points.len();
        let mut there = DMat4::from_translation(points[i].lerp(points[next], t));
        if how & 1 != 0 {
            // The direction turns evenly between the points.
            let (a, b) = (&ways[i], &ways[next]);
            let ahead = a.z_axis.lerp(b.z_axis, t).normalize_or(DVec3::X);
            let high = a.y_axis.lerp(b.y_axis, t);
            let q = looking(ahead, high, axis(d.n("trackflag")), axis(d.n("upflag") % 3));
            there *= DMat4::from_quat(q);
        }
        Some(there)
    }

    /// Carried by several bones at once, as a point of a mesh would be.
    fn borne(&self, d: &At<'a>, m: DMat4, frame: f64) -> Option<DMat4> {
        let mut all = Vec::new();
        for t in d.list("targets") {
            let (Some(of), w) = (t.go("tar"), t.f("weight")) else {
                continue;
            };
            let rig = self.rig(&of)?;
            let i = rig.named(&t.s("subtarget"))?;
            let world = self.world(&of, frame);
            let by = world
                * self.bone(&of, &rig, i, frame)
                * rig.bones[i].rest.inverse()
                * world.inverse();
            all.push((w, by));
        }
        let sum: f64 = all.iter().map(|a| a.0).sum();
        if sum <= 0.0 {
            return None;
        }
        if d.n("flag") & 1 != 0 {
            // Turned evenly between them.
            let first = parts(&all[0].1).1;
            let (mut s, mut q, mut t) = (
                DVec3::ZERO,
                DQuat::from_xyzw(0.0, 0.0, 0.0, 0.0),
                DVec3::ZERO,
            );
            let p = m.w_axis.truncate();
            for (w, by) in &all {
                let (size, turn, _) = parts(by);
                let turn = if turn.dot(first) < 0.0 { -turn } else { turn };
                s += size * (w / sum);
                q += turn * (w / sum);
                t += by.transform_point3(p) * (w / sum);
            }
            let m = put(s, q.normalize(), DVec3::ZERO) * m;
            let mut m = m;
            m.w_axis = t.extend(1.0);
            return Some(m);
        }
        let zero = DMat4::from_cols_array(&[0.0; 16]);
        let by = all.iter().fold(zero, |s, (w, by)| s + *by * (w / sum));
        Some(by * m)
    }

    /// A moment of a movement that the target picks.
    fn acted(
        &self,
        who: &Who<'_, 'a>,
        c: &At<'a>,
        d: &At<'a>,
        m: DMat4,
        to: &DMat4,
        frame: f64,
    ) -> Option<DMat4> {
        let action = d.go("act")?;
        let (lo, hi) = (d.f("min"), d.f("max"));
        let part = if d.n("flag") & 2 != 0 {
            let path = who.path(c, "eval_time");
            let now = self.moves(who.of()).at(&path, 0, frame);
            now.unwrap_or_else(|| d.f("eval_time"))
        } else {
            let k = d.n("type");
            let v = match k {
                0..=2 => angles(1, super::reach::turn(to))[0][k as usize].to_degrees(),
                10..=12 => sizes(to)[(k - 10) as usize],
                20..=22 => to.w_axis[(k - 20) as usize],
                _ => return None,
            };
            if (hi - lo).abs() < 1e-12 {
                0.0
            } else {
                (v - lo) / (hi - lo)
            }
        };
        let (a, b) = (d.f("start"), d.f("end"));
        let at = a + part.clamp(0.0, 1.0) * (b - a);
        let slot = d
            .has("action_slot_handle")
            .then(|| d.n("action_slot_handle"));
        let curves = Curves::slot(&action, slot);
        let by = match who {
            Who::Bone(_, rig, i) => rig.bones[*i].acted(&curves, at),
            Who::Thing(_) => super::pose::acted(&curves, who.order(), at),
        };
        Some(match d.n("mix_mode") {
            0 => m * by,
            1 => aligned(&m, &by),
            2 => aligned(&by, &m),
            3 => by * m,
            4 => split(&m, &by),
            5 => split(&by, &m),
            _ => by,
        })
    }
}

/// An angle kept between two, going the short way round.
fn within(a: f64, lo: f64, hi: f64) -> f64 {
    use std::f64::consts::TAU;
    if hi - lo >= TAU || lo > hi {
        return if lo > hi { a.min(hi).max(lo) } else { a };
    }
    let past = (a - lo).rem_euclid(TAU);
    if past <= hi - lo {
        return lo + past;
    }
    if past - (hi - lo) < TAU - past {
        hi
    } else {
        lo
    }
}

/// Some numbers of the target moved over onto others.
fn changed(d: &At, m: &DMat4, to: &DMat4, own: i64) -> DMat4 {
    let order = |name: &str, none: i64| match d.n(name) {
        0 => none,
        o => o,
    };
    let (from, into) = (d.n("from"), d.n("to"));
    let now = match from {
        2 => sizes(to).to_array(),
        1 => {
            let q = parts(to).1;
            let t = super::drive::turned(q, d.n("from_rotation_mode"), 1);
            [t[1], t[2], t[3]]
        }
        _ => to.w_axis.truncate().to_array(),
    };
    let ends = ["", "_rot", "_scale"];
    let name = |what: &str, k: i64| format!("{what}{}", ends[k.clamp(0, 2) as usize]);
    let (lo, hi) = (
        d.v::<3>(&name("from_min", from)),
        d.v::<3>(&name("from_max", from)),
    );
    let (a, b) = (
        d.v::<3>(&name("to_min", into)),
        d.v::<3>(&name("to_max", into)),
    );
    let on = d.n("expo") != 0;
    let part = |k: usize| {
        let wide = hi[k] - lo[k];
        let p = if wide.abs() < 1e-12 {
            0.0
        } else {
            (now[k] - lo[k]) / wide
        };
        if on {
            p
        } else {
            p.clamp(0.0, 1.0)
        }
    };
    let new = [0, 1, 2].map(|k| {
        let of = (d.nth("map", k) as usize).min(2);
        a[k] + part(of) * (b[k] - a[k])
    });
    let (size, turn, at) = parts(m);
    match into {
        1 => {
            let o = order("to_euler_order", own);
            let q = match d.n("mix_mode_rot") {
                0 => {
                    let was = angles(o, DMat3::from_quat(turn))[0];
                    turned_by(o, [0, 1, 2].map(|k| was[k] + new[k]))
                }
                1 => turned_by(o, new),
                2 => turned_by(o, new) * turn,
                _ => turn * turned_by(o, new),
            };
            put(size, q, at)
        }
        2 => {
            let s = DVec3::from_array(new);
            put(
                if d.n("mix_mode_scale") == 1 {
                    size * s
                } else {
                    s
                },
                turn,
                at,
            )
        }
        _ => {
            let t = DVec3::from_array(new);
            put(
                size,
                turn,
                if d.n("mix_mode_loc") == 1 { t } else { at + t },
            )
        }
    }
}

/// Turned about a point that is not its own.
fn pivoted(d: &At, m: DMat4, to: Option<(At, DMat4)>) -> DMat4 {
    let (_, turn, at) = parts(&m);
    let off = DVec3::from_array(d.v("offset"));
    let about = match to {
        Some((_, t)) => t.w_axis.truncate() + off,
        None if d.n("flag") & 1 == 0 => at + off,
        None => off,
    };
    let k = d.n("rotAxis");
    if k >= 0 {
        // Only while turned one way about an axis.
        let a = angles(1, DMat3::from_quat(turn))[0][(k % 3) as usize];
        if (k < 3) != (a <= 0.0) {
            return m;
        }
    }
    let mut m = m;
    m.w_axis = (about + turn * (at - about)).extend(1.0);
    m
}
