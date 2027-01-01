//! Where things and bones stand at a frame.

use super::file::At;
use super::motion::{Curves, MOST_FRAMES};
use super::Bones;
use glam::{DMat4, DQuat, DVec3};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

/// Longest line of things that hang on or follow each other.
const DEEP: usize = 200;

pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    /// In the space of the rig.
    pub rest: DMat4,
    pub long: f64,
    /// Moves the points in the group of its name.
    pub bends: bool,
    flag: i64,
    inherit: i64,
    /// Turned by the numbers of the pose.
    own: Own,
    /// As it was when the file was saved, after everything that acts on it.
    saved: DMat4,
    held: bool,
}

pub struct Rig {
    pub bones: Vec<Bone>,
    /// Shown as it was built.
    resting: bool,
}

/// Place, turn and size as numbers.
#[derive(Clone, Copy)]
struct Own {
    at: [f64; 3],
    quat: [f64; 4],
    euler: [f64; 3],
    axis: [f64; 3],
    angle: f64,
    mode: i64,
    size: [f64; 3],
}

const PARTS: [&str; 5] = [
    "location",
    "rotation_quaternion",
    "rotation_euler",
    "rotation_axis_angle",
    "scale",
];
/// The other numbers added on top of an object's own.
const MORE: [&str; 5] = [
    "delta_location",
    "delta_rotation_quaternion",
    "delta_rotation_euler",
    "delta_rotation_axis_angle",
    "delta_scale",
];

fn euler(mode: i64, r: [f64; 3]) -> DQuat {
    let [x, y, z] = [
        DQuat::from_rotation_x(r[0]),
        DQuat::from_rotation_y(r[1]),
        DQuat::from_rotation_z(r[2]),
    ];
    // The letters say what is turned first.
    match mode {
        2 => y * z * x,
        3 => z * x * y,
        4 => x * z * y,
        5 => y * x * z,
        6 => x * y * z,
        _ => z * y * x,
    }
}

impl Own {
    /// With what curves say at a frame.
    fn moved(mut self, c: &Curves, before: &str, names: &[&str; 5], frame: f64) -> Own {
        if c.paths().next().is_none() {
            return self;
        }
        let set = |to: &mut [f64], name: &str, off: usize| {
            let path = format!("{before}{name}");
            for (k, v) in to.iter_mut().enumerate() {
                *v = c.at(&path, k + off, frame).unwrap_or(*v);
            }
        };
        set(&mut self.at, names[0], 0);
        set(&mut self.quat, names[1], 0);
        set(&mut self.euler, names[2], 0);
        set(&mut self.axis, names[3], 1);
        set(std::slice::from_mut(&mut self.angle), names[3], 0);
        set(&mut self.size, names[4], 0);
        self
    }

    fn turn(&self) -> DQuat {
        match self.mode {
            0 => {
                let [w, x, y, z] = self.quat;
                let q = DQuat::from_xyzw(x, y, z, w);
                if q.length_squared() > 1e-12 {
                    q.normalize()
                } else {
                    DQuat::IDENTITY
                }
            }
            -1 => match DVec3::from_array(self.axis).try_normalize() {
                Some(a) => DQuat::from_axis_angle(a, self.angle),
                None => DQuat::IDENTITY,
            },
            m => euler(m, self.euler),
        }
    }

    fn matrix(&self) -> DMat4 {
        DMat4::from_scale_rotation_translation(self.size.into(), self.turn(), self.at.into())
    }
}

fn square(o: &At, name: &str) -> DMat4 {
    let m = DMat4::from_cols_array(&o.v::<16>(name));
    if m.is_finite() && m.determinant().abs() > 1e-30 {
        m
    } else {
        DMat4::IDENTITY
    }
}

/// A bone and the rest of a path that moves it.
pub fn bone_of(path: &str) -> Option<(String, &str)> {
    let (name, rest) = path.strip_prefix("pose.bones[\"")?.split_once("\"].")?;
    Some((name.replace("\\\"", "\"").replace("\\\\", "\\"), rest))
}

fn axis(flag: i64) -> DVec3 {
    let a = [DVec3::X, DVec3::Y, DVec3::Z][(flag.rem_euclid(6) % 3) as usize];
    if flag.rem_euclid(6) > 2 {
        -a
    } else {
        a
    }
}

pub struct Stage<'a> {
    pub first: f64,
    pub last: f64,
    pub fps: f64,
    curves: RefCell<HashMap<usize, Rc<Curves>>>,
    rigs: RefCell<HashMap<usize, Option<Bones>>>,
    worlds: RefCell<HashMap<(usize, u64), DMat4>>,
    pub notes: RefCell<BTreeSet<String>>,
    kind: std::marker::PhantomData<&'a ()>,
}

type Spans = Vec<(f64, f64, bool, Vec<f64>)>;

impl<'a> Stage<'a> {
    pub fn new(first: f64, last: f64, fps: f64) -> Self {
        Stage {
            first,
            last,
            fps,
            curves: RefCell::default(),
            rigs: RefCell::default(),
            worlds: RefCell::default(),
            notes: RefCell::default(),
            kind: std::marker::PhantomData,
        }
    }

    fn note(&self, name: &str, what: &str) {
        self.notes.borrow_mut().insert(format!("'{name}' {what}"));
    }

    pub fn curves(&self, o: &At<'a>) -> Rc<Curves> {
        if let Some(c) = self.curves.borrow().get(&o.id()) {
            return c.clone();
        }
        let c = Curves::of(o);
        if c.drivers > 0 {
            self.note(
                &o.name(),
                "has values moved by drivers; they keep what they were saved with",
            );
        }
        if c.unknown {
            self.note(
                &o.name(),
                "has noise or other changes on its curves, which were left out",
            );
        }
        let c = Rc::new(c);
        self.curves.borrow_mut().insert(o.id(), c.clone());
        c
    }

    /// The bones of a rig, parents first.
    pub fn rig(&self, o: &At<'a>) -> Option<Bones> {
        if let Some(r) = self.rigs.borrow().get(&o.id()) {
            return r.clone();
        }
        let made = o
            .go("data")
            .map(|d| self.bones(o, &d))
            .filter(|r| !r.bones.is_empty())
            .map(Rc::new);
        self.rigs.borrow_mut().insert(o.id(), made.clone());
        made
    }

    fn bones(&self, o: &At<'a>, data: &At<'a>) -> Rig {
        let pose = o.go("pose").map(|p| p.list("chanbase")).unwrap_or_default();
        let by: HashMap<String, At> = pose.into_iter().map(|c| (c.s("name"), c)).collect();
        let mut bones: Vec<Bone> = Vec::new();
        let mut open: Vec<(At, Option<usize>)> = data
            .list("bonebase")
            .into_iter()
            .rev()
            .map(|b| (b, None))
            .collect();
        while let Some((b, parent)) = open.pop() {
            if bones.len() >= 10_000 {
                break;
            }
            let name = b.s("name");
            let c = by.get(&name);
            let plain = Own {
                at: [0.0; 3],
                quat: [1.0, 0.0, 0.0, 0.0],
                euler: [0.0; 3],
                axis: [0.0, 1.0, 0.0],
                angle: 0.0,
                mode: 1,
                size: [1.0; 3],
            };
            let own = c.map_or(plain, |c| Own {
                at: c.v("loc"),
                quat: c.v("quat"),
                euler: c.v("eul"),
                axis: c.v("rotAxis"),
                angle: c.f("rotAngle"),
                mode: c.n("rotmode"),
                size: c.v("size"),
            });
            let on = |c: &At| {
                c.list("constraints")
                    .iter()
                    .any(|c| c.n("flag") & OFF == 0 && c.f("enforce") > 0.0)
            };
            bones.push(Bone {
                name,
                parent,
                rest: square(&b, "arm_mat"),
                long: b.f("length"),
                // Not meant to bend anything.
                bends: b.n("flag") & 8192 == 0,
                flag: b.n("flag"),
                inherit: b.n("inherit_scale_mode"),
                own,
                saved: c.map_or(DMat4::IDENTITY, |c| square(c, "pose_mat")),
                held: c.is_some_and(on),
            });
            let i = bones.len() - 1;
            open.extend(b.list("childbase").into_iter().rev().map(|c| (c, Some(i))));
        }
        Rig {
            bones,
            resting: data.n("flag") & 1 != 0,
        }
    }

    /// Every bone at a frame, in the space of the rig.
    pub fn pose(&self, o: &At<'a>, rig: &Rig, frame: f64) -> Vec<DMat4> {
        if rig.resting {
            return rig.bones.iter().map(|b| b.rest).collect();
        }
        let c = self.curves(o);
        let still = !c.paths().any(|p| bone_of(p).is_some());
        let held = rig.bones.iter().any(|b| b.held);
        if held && still {
            return rig.bones.iter().map(|b| b.saved).collect();
        }
        if held {
            self.note(
                &o.name(),
                "has bones led by constraints (such as IK) that are not worked out here; bake its movement first (Object > Animation > Bake Action with Visual Keying)",
            );
        }
        let mut out: Vec<DMat4> = Vec::with_capacity(rig.bones.len());
        for b in &rig.bones {
            let before = format!(
                "pose.bones[\"{}\"].",
                b.name.replace('\\', "\\\\").replace('"', "\\\"")
            );
            let own = b.own.moved(&c, &before, &PARTS, frame);
            out.push(match b.parent {
                None => {
                    // Without "local location" the numbers are along the axes of the rig.
                    let mut m = b.rest * own.matrix();
                    if b.flag & 4_194_304 != 0 {
                        m.w_axis =
                            (b.rest.w_axis.truncate() + DVec3::from_array(own.at)).extend(1.0);
                    }
                    m
                }
                Some(p) => self.child(b, &rig.bones[p], &out[p], &own),
            });
        }
        out
    }

    fn child(&self, b: &Bone, parent: &Bone, above: &DMat4, own: &Own) -> DMat4 {
        let off = parent.rest.inverse() * b.rest;
        let whole = *above * off;
        let turn_off = b.flag & 512 != 0;
        let mut frame = whole;
        // Sizes that come on top along the bone's own axes.
        let mut last = DVec3::ONE;
        if turn_off || b.inherit != 0 {
            let (size, turn, _) = above.to_scale_rotation_translation();
            let turn = if turn_off {
                parent.rest.to_scale_rotation_translation().1
            } else {
                turn
            };
            let all = size;
            let size = match b.inherit {
                0 | 1 => size,
                2 => DVec3::splat((size.x * size.y * size.z).abs().cbrt()),
                _ => DVec3::ONE,
            };
            last = if b.inherit == 5 { all } else { DVec3::ONE };
            frame = DMat4::from_scale_rotation_translation(size, turn, DVec3::ZERO) * off;
            frame.w_axis = whole.w_axis;
        }
        let mut m = frame * own.matrix() * DMat4::from_scale(last);
        // Where it is moved to follows the parent in full.
        let by = DVec3::from_array(own.at);
        m.w_axis = whole.transform_point3(by).extend(1.0);
        if b.flag & 4_194_304 != 0 {
            m.w_axis = (whole.w_axis.truncate() + above.transform_vector3(by)).extend(1.0);
        }
        m
    }

    /// Which bone of its parent holds a thing.
    pub fn held_by(&self, o: &At<'a>) -> Option<usize> {
        let p = o
            .go("parent")
            .filter(|p| o.n("partype") & 15 == 7 && p.n("type") == super::ARMATURE)?;
        let name = o.s("parsubstr");
        self.rig(&p)?.bones.iter().position(|b| b.name == name)
    }

    fn numbers(&self, o: &At<'a>, frame: f64) -> DMat4 {
        let c = self.curves(o);
        let mode = o.n("rotmode");
        let own = Own {
            at: o.v("loc"),
            quat: o.v("quat"),
            euler: o.v("rot"),
            axis: o.v("rotAxis"),
            angle: o.f("rotAngle"),
            mode,
            size: o.v("size"),
        };
        let more = Own {
            at: o.v("dloc"),
            quat: o.v("dquat"),
            euler: o.v("drot"),
            axis: o.v("drotAxis"),
            angle: o.f("drotAngle"),
            mode,
            size: o.v("dscale"),
        };
        let own = own.moved(&c, "", &PARTS, frame);
        let more = more.moved(&c, "", &MORE, frame);
        let size = DVec3::from_array(own.size) * DVec3::from_array(more.size);
        let at = DVec3::from_array(own.at) + DVec3::from_array(more.at);
        DMat4::from_scale_rotation_translation(size, more.turn() * own.turn(), at)
    }

    /// A thing as seen from what it hangs on: its parent, or the bone of it.
    pub fn beside(&self, o: &At<'a>, frame: f64) -> DMat4 {
        let up = o.go("parent");
        if self.follows(o) {
            let Some(p) = up else {
                return self.world(o, frame);
            };
            let from = self.world(&p, frame) * self.end(o, &p, frame, false);
            return from.inverse() * self.world(o, frame);
        }
        match up {
            None => self.numbers(o, frame),
            Some(_) => self.tail(o) * square(o, "parentinv") * self.numbers(o, frame),
        }
    }

    /// Things held by a bone sit at its far end.
    fn tail(&self, o: &At<'a>) -> DMat4 {
        let long = self
            .held_by(o)
            .and_then(|b| Some(self.rig(&o.go("parent")?)?.bones[b].long));
        let to = if o.has("parent_bone_head_tail_factor") {
            o.f("parent_bone_head_tail_factor")
        } else {
            1.0
        };
        DMat4::from_translation(DVec3::Y * long.unwrap_or(0.0) * to)
    }

    fn end(&self, o: &At<'a>, parent: &At<'a>, frame: f64, whole: bool) -> DMat4 {
        let (Some(b), Some(rig)) = (self.held_by(o), self.rig(parent)) else {
            return DMat4::IDENTITY;
        };
        let bone = self.pose(parent, &rig, frame)[b];
        if whole {
            bone * self.tail(o)
        } else {
            bone
        }
    }

    /// Whether constraints of a thing lead it.
    fn follows(&self, o: &At<'a>) -> bool {
        o.list("constraints").iter().any(|c| self.works(o, c))
    }

    /// Whether a constraint does anything, now or later.
    fn works(&self, o: &At<'a>, c: &At<'a>) -> bool {
        let strong =
            || c.f("enforce") > 0.0 || self.curves(o).paths().any(|p| p == field(c, "influence"));
        c.n("flag") & OFF == 0 && strong()
    }

    pub fn world(&self, o: &At<'a>, frame: f64) -> DMat4 {
        self.at(o, frame, 0)
    }

    fn at(&self, o: &At<'a>, frame: f64, deep: usize) -> DMat4 {
        let key = (o.id(), frame.to_bits());
        if let Some(m) = self.worlds.borrow().get(&key) {
            return *m;
        }
        if deep > DEEP {
            self.note(&o.name(), "hangs on itself");
            return DMat4::IDENTITY;
        }
        let mut m = self.numbers(o, frame);
        if let Some(p) = o.go("parent") {
            let up = self.at(&p, frame, deep + 1) * self.end(o, &p, frame, true);
            m = up * square(o, "parentinv") * m;
            if matches!(o.n("partype") & 15, 5 | 6) {
                self.note(
                    &o.name(),
                    "hangs on points of a mesh; it moves with the whole of it here",
                );
            }
        }
        for c in o.list("constraints") {
            if !self.works(o, &c) {
                continue;
            }
            m = self.led(o, &c, m, frame, deep + 1);
        }
        self.worlds.borrow_mut().insert(key, m);
        m
    }

    /// The thing after one constraint.
    fn led(&self, o: &At<'a>, c: &At<'a>, m: DMat4, frame: f64, deep: usize) -> DMat4 {
        let Some(d) = c.go("data") else { return m };
        let kind = d.kind();
        let to = d.go("tar").map(|t| {
            let w = self.at(&t, frame, deep);
            let bone = d
                .has("subtarget")
                .then(|| d.s("subtarget"))
                .filter(|s| !s.is_empty());
            let at = bone.and_then(|b| {
                let rig = self.rig(&t)?;
                let i = rig.bones.iter().position(|o| o.name == b)?;
                Some(self.pose(&t, &rig, frame)[i])
            });
            (t, w * at.unwrap_or(DMat4::IDENTITY))
        });
        let by = self
            .curves(o)
            .at(&field(c, "influence"), 0, frame)
            .unwrap_or_else(|| c.f("enforce"));
        let by = by.clamp(0.0, 1.0);
        let Some((t, to)) = to else {
            if !kind.starts_with("bTrack") && !kind.starts_with("bDamp") {
                self.note(
                    &o.name(),
                    &format!("is led by '{}', which is not known here", c.s("name")),
                );
            }
            return m;
        };
        let (size, turn, at) = m.to_scale_rotation_translation();
        let (_, to_turn, to_at) = to.to_scale_rotation_translation();
        // Only along or about some axes.
        let some = |own: DVec3, other: DVec3| {
            let f = d.n("flag");
            let pick = |k: usize, a: f64, b: f64| if f & (1 << k) != 0 { b } else { a };
            DVec3::new(
                pick(0, own.x, other.x),
                pick(1, own.y, other.y),
                pick(2, own.z, other.z),
            )
        };
        let mix = |s: DVec3, r: DQuat, t: DVec3| {
            DMat4::from_scale_rotation_translation(
                size.lerp(s, by),
                turn.slerp(r, by),
                at.lerp(t, by),
            )
        };
        // Turned so that one axis looks along `way` and another as near to `high` as that allows.
        let looking = |way: DVec3, high: DVec3, look: DVec3, up: DVec3| {
            let high = high
                .reject_from_normalized(way)
                .try_normalize()
                .unwrap_or(DVec3::Y);
            let to = glam::DMat3::from_cols(way, high, way.cross(high));
            let own = glam::DMat3::from_cols(look, up, look.cross(up));
            DQuat::from_mat3(&(to * own.transpose()))
        };
        // All numbers are taken in the space of the world.
        let world = c.n("ownspace") == 0 && c.n("tarspace") == 0;
        let kind = if world { kind } else { "" };
        match kind {
            "bFollowPathConstraint" => {
                // Only curves that are meant as a way.
                let way = |d: &At| t.n("type") == super::CURVE && d.n("flag") & 8 != 0;
                let line = t
                    .go("data")
                    .filter(way)
                    .and_then(|d| Some((d, super::curve::path(&d)?)));
                let Some((data, (points, ways, closed))) = line else {
                    return m;
                };
                let how = d.n("followflag");
                let part = if how & 2 != 0 {
                    self.curves(o)
                        .at(&field(c, "offset_factor"), 0, frame)
                        .unwrap_or_else(|| d.f("offset_fac"))
                } else {
                    let now = Curves::of(&data)
                        .at("eval_time", 0, frame)
                        .unwrap_or_else(|| data.f("ctime"));
                    let off = self
                        .curves(o)
                        .at(&field(c, "offset"), 0, frame)
                        .unwrap_or_else(|| d.f("offset"));
                    (now - off) / data.f("pathlen").max(1.0)
                };
                let part = if closed {
                    part.rem_euclid(1.0)
                } else {
                    part.clamp(0.0, 1.0)
                };
                let n = if closed {
                    points.len()
                } else {
                    points.len() - 1
                };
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
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                let on = a.lerp(b, (left / long[i].max(1e-12)).clamp(0.0, 1.0));
                let mut there = DMat4::from_translation(on);
                if how & 1 != 0 {
                    // The direction turns evenly between the points.
                    let t = (left / long[i].max(1e-12)).clamp(0.0, 1.0);
                    let (a, b) = (&ways[i], &ways[(i + 1) % points.len()]);
                    let ahead = a.z_axis.lerp(b.z_axis, t).normalize_or(DVec3::X);
                    let high = a.y_axis.lerp(b.y_axis, t);
                    let q = looking(ahead, high, axis(d.n("trackflag")), axis(d.n("upflag") % 3));
                    there *= DMat4::from_quat(q);
                }
                let (s, r, p) = (to * there * m).to_scale_rotation_translation();
                mix(s, r, p)
            }
            "bTrackToConstraint" => {
                let Some(way) = (to_at - at).try_normalize() else {
                    return m;
                };
                mix(
                    size,
                    looking(
                        way,
                        DVec3::Z,
                        axis(d.n("reserved1")),
                        axis(d.n("reserved2") % 3),
                    ),
                    at,
                )
            }
            "bDampTrackConstraint" => {
                let Some(way) = (to_at - at).try_normalize() else {
                    return m;
                };
                let now = turn * axis(d.n("trackflag"));
                mix(size, DQuat::from_rotation_arc(now, way) * turn, at)
            }
            "bLocateLikeConstraint" => {
                let f = d.n("flag");
                let turned = |k: i64| if f & (16 << k) != 0 { -1.0 } else { 1.0 };
                let more = if f & 128 != 0 { at } else { DVec3::ZERO };
                let to = to_at * DVec3::new(turned(0), turned(1), turned(2)) + more;
                mix(size, turn, some(at, to))
            }
            "bRotateLikeConstraint" if d.n("flag") & 0x77 == 7 && d.n("mix_mode") == 0 => {
                mix(size, to_turn, at)
            }
            "bTransLikeConstraint" => {
                let (s, r, p) = to.to_scale_rotation_translation();
                mix(s, r, p)
            }
            "bChildOfConstraint" => {
                let (s, r, p) = (to * square(&d, "invmat") * m).to_scale_rotation_translation();
                mix(s, r, p)
            }
            _ => {
                let _ = t;
                self.note(
                    &o.name(),
                    &format!(
                        "is led by '{}', which is not known here; bake its movement first",
                        c.s("name")
                    ),
                );
                m
            }
        }
    }

    /// All that a thing's place beside its parent depends on.
    fn moved_by(&self, o: &At<'a>, out: &mut Spans, seen: &mut BTreeSet<usize>, whole: bool) {
        if !seen.insert(o.id()) {
            return;
        }
        let c = self.curves(o);
        let ours =
            |p: &str| PARTS.contains(&p) || MORE.contains(&p) || p.starts_with("constraints[");
        if let Some((a, b, s)) = c.span(ours, self.last) {
            out.push((a, b, s, c.keys(ours)));
        }
        if !self.follows(o) && !whole {
            return;
        }
        for t in o
            .list("constraints")
            .iter()
            .filter_map(|c| c.go("data")?.go("tar"))
        {
            self.moved_by(&t, out, seen, true);
            if let Some(d) = t.go("data").filter(|_| t.n("type") == super::CURVE) {
                let time = |p: &str| p == "eval_time";
                let c = Curves::of(&d);
                out.extend(
                    c.span(time, self.last)
                        .map(|(a, b, s)| (a, b, s, c.keys(time))),
                );
            }
            let bones = |p: &str| bone_of(p).is_some();
            if let Some((a, b, s)) = self.curves(&t).span(bones, self.last) {
                out.push((a, b, s, self.curves(&t).keys(bones)));
            }
        }
        if let Some(p) = o.go("parent") {
            self.moved_by(&p, out, seen, true);
            if o.n("partype") & 15 == 7 {
                let bones = |p: &str| bone_of(p).is_some();
                if let Some((a, b, s)) = self.curves(&p).span(bones, self.last) {
                    out.push((a, b, s, self.curves(&p).keys(bones)));
                }
            }
        }
    }

    /// The frames at which a thing has to be looked at, and whether it jumps between them. With
    /// all that it hangs on if it is `whole`.
    pub fn times(&self, o: &At<'a>, whole: bool) -> Option<(Vec<f64>, bool)> {
        let mut spans = Vec::new();
        self.moved_by(o, &mut spans, &mut BTreeSet::new(), whole);
        self.frames(spans)
    }

    pub fn pose_times(&self, o: &At<'a>, rig: &Rig) -> Option<(Vec<f64>, bool)> {
        let ours = |p: &str| bone_of(p).is_some_and(|b| rig.bones.iter().any(|o| o.name == b.0));
        self.span(&self.curves(o), ours)
    }

    pub fn span(&self, c: &Curves, ours: impl Fn(&str) -> bool) -> Option<(Vec<f64>, bool)> {
        let (a, b, s) = c.span(&ours, self.last)?;
        self.frames(vec![(a, b, s, c.keys(ours))])
    }

    fn frames(&self, spans: Spans) -> Option<(Vec<f64>, bool)> {
        let lo = spans
            .iter()
            .map(|s| s.0)
            .fold(f64::MAX, f64::min)
            .max(self.first);
        let hi = spans
            .iter()
            .map(|s| s.1)
            .fold(f64::MIN, f64::max)
            .min(self.first + MOST_FRAMES);
        if spans.is_empty() {
            return None;
        }
        // Over before it begins: it stays as it is then.
        if hi <= lo {
            return None;
        }
        if spans.iter().all(|s| s.2) {
            let mut at: Vec<f64> = spans
                .into_iter()
                .flat_map(|s| s.3)
                .filter(|f| *f >= lo)
                .collect();
            at.push(lo);
            at.sort_by(f64::total_cmp);
            at.dedup();
            return Some((at, true));
        }
        let mut at: Vec<f64> = vec![lo];
        let mut f = lo.floor() + 1.0;
        while f < hi {
            at.push(f);
            f += 1.0;
        }
        at.push(hi);
        Some((at, false))
    }
}

/// The path of a number of a constraint.
fn field(c: &At, what: &str) -> String {
    let name = c.s("name").replace('\\', "\\\\").replace('"', "\\\"");
    format!("constraints[\"{name}\"].{what}")
}

/// The bits of a constraint that is off or cannot work.
const OFF: i64 = 512 | 4;
