//! Where things and bones stand at a frame.

use super::drive::{Moves, Moving};
use super::file::At;
use super::lead::Who;
use super::motion::{Curves, MOST_FRAMES};
use super::reach::{reach, Goal, Link};
use super::Bones;
use glam::{DMat3, DMat4, DQuat, DVec3};
use std::cell::{Cell, RefCell};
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
    /// What it gives way to when it reaches: axes that don't turn, limits, stiffness.
    joint: [Joint; 3],
    /// May grow to reach.
    grows: bool,
}

#[derive(Clone, Copy, Default)]
struct Joint {
    locked: bool,
    limits: Option<[f64; 2]>,
    stiff: f64,
}

pub struct Rig {
    pub bones: Vec<Bone>,
    by: HashMap<String, usize>,
    /// Shown as it was built.
    resting: bool,
}

/// What moves numbers by their path and place.
type Says<'s> = &'s dyn Fn(&str, usize) -> Option<f64>;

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

pub const PARTS: [&str; 5] = [
    "location",
    "rotation_quaternion",
    "rotation_euler",
    "rotation_axis_angle",
    "scale",
];
/// The other numbers added on top of an object's own.
pub const MORE: [&str; 5] = [
    "delta_location",
    "delta_rotation_quaternion",
    "delta_rotation_euler",
    "delta_rotation_axis_angle",
    "delta_scale",
];

pub fn euler(mode: i64, r: [f64; 3]) -> DQuat {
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

pub fn euler_matrix(mode: i64, r: [f64; 3]) -> DMat3 {
    DMat3::from_quat(euler(mode, r))
}

/// The two ways to say a turn in three angles, the smaller first.
pub fn angles(mode: i64, m: DMat3) -> [[f64; 3]; 2] {
    let (i, j, k, e) = match mode {
        2 => (0, 2, 1, -1.0),
        3 => (1, 0, 2, -1.0),
        4 => (1, 2, 0, 1.0),
        5 => (2, 0, 1, 1.0),
        6 => (2, 1, 0, -1.0),
        _ => (0, 1, 2, 1.0),
    };
    let at = |row: usize, col: usize| m.col(col)[row];
    let flat = at(i, i).hypot(at(j, i));
    let said = |a: f64, b: f64, c: f64| {
        let mut out = [0.0; 3];
        (out[i], out[j], out[k]) = (a, b, c);
        out
    };
    let high = -e * at(k, i);
    if flat < 1e-9 {
        let one = said((-e * at(j, k)).atan2(at(j, j)), high.atan2(flat), 0.0);
        return [one; 2];
    }
    let [a, b] = [1.0, -1.0].map(|s| {
        said(
            (s * e * at(k, j)).atan2(s * at(k, k)),
            high.atan2(s * flat),
            (s * e * at(j, i)).atan2(s * at(i, i)),
        )
    });
    let all = |a: &[f64; 3]| a.iter().map(|a| a.abs()).sum::<f64>();
    if all(&a) > all(&b) {
        [b, a]
    } else {
        [a, b]
    }
}

/// Size, turn and place. All axes the other way round if it is a mirror.
pub fn parts(m: &DMat4) -> (DVec3, DQuat, DVec3) {
    let t = super::reach::turn(m);
    let s = DVec3::from_array([0, 1, 2].map(|k| m.col(k).truncate().length()));
    let at = m.w_axis.truncate();
    if t.determinant() < 0.0 {
        (-s, DQuat::from_mat3(&(t * -1.0)).normalize(), at)
    } else {
        (s, DQuat::from_mat3(&t).normalize(), at)
    }
}

pub fn put(size: DVec3, turn: DQuat, at: DVec3) -> DMat4 {
    DMat4::from_scale_rotation_translation(size, turn, at)
}

/// A moment of an action of a thing, from nothing.
pub fn acted(c: &Curves, mode: i64, frame: f64) -> DMat4 {
    let own = Own { mode, ..PLAIN };
    own.moved(&|p, i| c.at(p, i, frame), "", &PARTS).matrix()
}

const PLAIN: Own = Own {
    at: [0.0; 3],
    quat: [1.0, 0.0, 0.0, 0.0],
    euler: [0.0; 3],
    axis: [0.0, 1.0, 0.0],
    angle: 0.0,
    mode: 1,
    size: [1.0; 3],
};

impl Bone {
    /// Hangs on the end of its parent and cannot leave it.
    fn tied(&self) -> bool {
        self.flag & 16 != 0 && self.parent.is_some()
    }

    /// How its angles are to be read.
    pub fn order(&self) -> i64 {
        self.own.mode.max(1)
    }

    /// The front of the paths of its numbers.
    pub fn path(&self) -> String {
        let name = self.name.replace('\\', "\\\\").replace('"', "\\\"");
        format!("pose.bones[\"{name}\"].")
    }

    pub fn acted(&self, c: &Curves, frame: f64) -> DMat4 {
        let own = Own {
            mode: self.own.mode,
            ..PLAIN
        };
        own.moved(&|p, i| c.at(p, i, frame), &self.path(), &PARTS)
            .matrix()
    }
}

impl Rig {
    pub fn named(&self, name: &str) -> Option<usize> {
        self.by.get(name).copied()
    }
}

/// A chain of bones that is solved as one.
struct Chain<'a> {
    /// Those nearer to the root first.
    bones: Vec<usize>,
    /// The constraints, each with the bone that has it.
    by: Vec<(At<'a>, usize)>,
    /// Lies along a line.
    line: bool,
}

/// What leads the bones of a rig.
struct Holds<'a> {
    on: Vec<Vec<At<'a>>>,
    chains: Vec<Chain<'a>>,
    of: Vec<Option<usize>>,
}

impl Own {
    /// With what curves say at a frame.
    fn moved(mut self, at: Says, before: &str, names: &[&str; 5]) -> Own {
        let set = |to: &mut [f64], name: &str, off: usize| {
            let path = format!("{before}{name}");
            for (k, v) in to.iter_mut().enumerate() {
                *v = at(&path, k + off).unwrap_or(*v);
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

pub fn square(o: &At, name: &str) -> DMat4 {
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

pub struct Stage<'a> {
    pub first: f64,
    pub last: f64,
    pub fps: f64,
    /// The open scene, for values that are its own.
    pub scene: Cell<Option<At<'a>>>,
    moves: RefCell<HashMap<usize, Rc<Moves<'a>>>>,
    rigs: RefCell<HashMap<usize, Option<Bones>>>,
    worlds: RefCell<HashMap<(usize, u64), DMat4>>,
    /// Bones by rig, frame and number; nothing while they are being worked out.
    posed: RefCell<HashMap<(usize, u64, usize), Option<DMat4>>>,
    holds: RefCell<HashMap<usize, Rc<Holds<'a>>>>,
    /// Rigs that never move.
    still: RefCell<HashMap<usize, bool>>,
    /// How deep values hang on each other right now.
    pub deep: Cell<usize>,
    pub notes: RefCell<BTreeSet<String>>,
}

/// Most places of bones that are kept in mind.
const MANY: usize = 2_000_000;

pub type Spans = Vec<(f64, f64, bool, Vec<f64>)>;

impl<'a> Stage<'a> {
    pub fn new(first: f64, last: f64, fps: f64) -> Self {
        Stage {
            first,
            last,
            fps,
            scene: Cell::new(None),
            moves: RefCell::default(),
            rigs: RefCell::default(),
            worlds: RefCell::default(),
            posed: RefCell::default(),
            holds: RefCell::default(),
            still: RefCell::default(),
            deep: Cell::new(0),
            notes: RefCell::default(),
        }
    }

    pub fn note(&self, name: &str, what: &str) {
        self.notes.borrow_mut().insert(format!("'{name}' {what}"));
    }

    /// What moves the numbers of a thing: its keys and drivers.
    pub fn moves(&self, o: &At<'a>) -> Moving<'_, 'a> {
        let known = self.moves.borrow().get(&o.id()).cloned();
        let made = known.unwrap_or_else(|| {
            // Drivers look at other things, which may have drivers.
            let m = Rc::new(Moves::of(self, o));
            if m.curves.unknown {
                self.note(
                    &o.name(),
                    "has noise or other changes on its curves, which were left out",
                );
            }
            self.moves.borrow_mut().insert(o.id(), m.clone());
            m
        });
        Moving::new(self, made)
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
            let own = c.map_or(PLAIN, |c| Own {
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
                grows: c.is_some_and(|c| c.f("ikstretch") > 0.0),
                joint: c.map_or([Joint::default(); 3], |c| {
                    [0, 1, 2].map(|k| Joint {
                        locked: c.n("ikflag") & (1 << k) != 0,
                        limits: (c.n("ikflag") & (8 << k) != 0)
                            .then(|| [c.nth("limitmin", k), c.nth("limitmax", k)]),
                        stiff: c.nth("stiffness", k).clamp(0.0, 1.0),
                    })
                }),
            });
            let i = bones.len() - 1;
            open.extend(b.list("childbase").into_iter().rev().map(|c| (c, Some(i))));
        }
        let by = bones.iter().enumerate();
        Rig {
            by: by.map(|(i, b)| (b.name.clone(), i)).collect(),
            bones,
            resting: data.n("flag") & 1 != 0,
        }
    }

    /// Every bone at a frame, in the space of the rig.
    pub fn pose(&self, o: &At<'a>, rig: &Rig, frame: f64) -> Vec<DMat4> {
        (0..rig.bones.len())
            .map(|i| self.bone(o, rig, i, frame))
            .collect()
    }

    /// Whether the bones stay as they were saved.
    fn is_still(&self, o: &At<'a>, rig: &Rig) -> bool {
        if let Some(s) = self.still.borrow().get(&o.id()) {
            return *s;
        }
        let led = |b: &Bone| b.held;
        let held = rig.bones.iter().any(led);
        let s = held && self.pose_times(o, rig).is_none();
        self.still.borrow_mut().insert(o.id(), s);
        s
    }

    /// One bone at a frame, in the space of the rig.
    pub fn bone(&self, o: &At<'a>, rig: &Rig, i: usize, frame: f64) -> DMat4 {
        let b = &rig.bones[i];
        if rig.resting {
            return b.rest;
        }
        if self.is_still(o, rig) {
            return b.saved;
        }
        let key = (o.id(), frame.to_bits(), i);
        match self.posed.borrow().get(&key) {
            Some(Some(m)) => return *m,
            Some(None) => {
                drop_note(self, o, b);
                return b.saved;
            }
            None => {}
        }
        if self.deep.get() > DEEP {
            return b.saved;
        }
        self.deep.set(self.deep.get() + 1);
        if self.posed.borrow().len() > MANY {
            self.posed.borrow_mut().retain(|_, m| m.is_none());
        }
        let holds = self.holds(o, rig);
        let m = match holds.of[i].map(|c| &holds.chains[c]) {
            Some(c) => {
                self.chained(o, rig, &holds, c, frame);
                self.posed.borrow().get(&key).copied().flatten()
            }
            None => {
                self.posed.borrow_mut().insert(key, None);
                let above = b.parent.map(|p| self.bone(o, rig, p, frame));
                let m = self.free(o, rig, &holds.on[i], i, above, frame);
                self.posed.borrow_mut().insert(key, Some(m));
                Some(m)
            }
        };
        self.deep.set(self.deep.get() - 1);
        m.unwrap_or(b.saved)
    }

    /// A bone by its own numbers.
    pub fn own(&self, o: &At<'a>, rig: &Rig, i: usize, frame: f64) -> DMat4 {
        let b = &rig.bones[i];
        let c = self.moves(o);
        let says = |p: &str, i: usize| c.at(p, i, frame);
        let mut m = b.own.moved(&says, &b.path(), &PARTS).matrix();
        if b.tied() {
            m.w_axis = glam::DVec4::W;
        }
        m
    }

    /// A bone that is in no chain, or before its chain is solved.
    fn free(
        &self,
        o: &At<'a>,
        rig: &Rig,
        on: &[At<'a>],
        i: usize,
        above: Option<DMat4>,
        frame: f64,
    ) -> DMat4 {
        let own = self.own(o, rig, i, frame);
        let mut m = self.under(rig, i, above, own);
        let who = Who::Bone(o, rig, i);
        let (mut world, at) = (None, m.w_axis);
        for c in on {
            let w = *world.get_or_insert_with(|| self.world(o, frame));
            m = w.inverse() * self.led(&who, c, w * m, frame);
        }
        if rig.bones[i].tied() {
            m.w_axis = at;
        }
        m
    }

    /// The bone with its own numbers put below another.
    fn under(&self, rig: &Rig, i: usize, above: Option<DMat4>, own: DMat4) -> DMat4 {
        let b = &rig.bones[i];
        match b.parent.zip(above) {
            None => {
                // Without "local location" the numbers are along the axes of the rig.
                let mut m = b.rest * own;
                if b.flag & 4_194_304 != 0 {
                    m.w_axis = (b.rest.w_axis.truncate() + own.w_axis.truncate()).extend(1.0);
                }
                m
            }
            Some((p, above)) => self.child(b, &rig.bones[p], &above, &own),
        }
    }

    /// From its own numbers to the space of the rig.
    pub fn far(&self, o: &At<'a>, rig: &Rig, i: usize, own: DMat4, frame: f64) -> DMat4 {
        let above = rig.bones[i].parent.map(|p| self.bone(o, rig, p, frame));
        self.under(rig, i, above, own)
    }

    /// And back: how it would be written in its own numbers.
    pub fn near(&self, o: &At<'a>, rig: &Rig, i: usize, m: DMat4, frame: f64) -> DMat4 {
        let above = rig.bones[i].parent.map(|p| self.bone(o, rig, p, frame));
        // Everything here is straight in the numbers: turn and size by one matrix, place by another.
        let of = |own: DMat4| self.under(rig, i, above, own);
        let zero = of(DMat4::IDENTITY);
        let about = zero.w_axis.truncate();
        let ways = [DVec3::X, DVec3::Y, DVec3::Z]
            .map(|v| of(DMat4::from_translation(v)).w_axis.truncate() - about);
        let place = DMat3::from_cols(ways[0], ways[1], ways[2]);
        let at = place.inverse() * (m.w_axis.truncate() - about);
        let turn = DMat3::from_mat4(zero).inverse() * DMat3::from_mat4(m);
        let mut out = DMat4::from_mat3(turn);
        out.w_axis = at.extend(1.0);
        out
    }

    fn holds(&self, o: &At<'a>, rig: &Rig) -> Rc<Holds<'a>> {
        if let Some(h) = self.holds.borrow().get(&o.id()) {
            return h.clone();
        }
        let pose = o.go("pose").map(|p| p.list("chanbase")).unwrap_or_default();
        let n = rig.bones.len();
        let mut h = Holds {
            on: (0..n).map(|_| Vec::new()).collect(),
            chains: Vec::new(),
            of: vec![None; n],
        };
        let mut tips: Vec<(usize, At, Vec<usize>, bool)> = Vec::new();
        for b in pose {
            let Some(i) = rig.named(&b.s("name")) else {
                continue;
            };
            for c in b.list("constraints") {
                if !self.works(&Who::Bone(o, rig, i), &c) {
                    continue;
                }
                let Some(d) = c.go("data") else { continue };
                let line = d.is("bSplineIKConstraint");
                if !line && !d.is("bKinematicConstraint") {
                    h.on[i].push(c);
                    continue;
                }
                let first = match line || d.n("flag") & 1 != 0 {
                    true => Some(i),
                    false => rig.bones[i].parent,
                };
                let most = match d.n(if line { "chainlen" } else { "rootbone" }) {
                    0 => usize::MAX,
                    k => k.max(1) as usize,
                };
                let up = std::iter::successors(first, |i| rig.bones[*i].parent);
                let mut all: Vec<usize> = up.take(most).collect();
                all.reverse();
                if !all.is_empty() {
                    tips.push((i, c, all, line));
                }
            }
        }
        for (i, c, all, line) in tips {
            // Those that share bones are solved together.
            let met = all.iter().find_map(|b| h.of[*b]);
            let k = match met {
                Some(k) if h.chains[k].line || line => {
                    self.note(&o.name(), "has bones that reach for two things at once in ways that are not worked out together here");
                    continue;
                }
                Some(k) => k,
                None => {
                    h.chains.push(Chain {
                        bones: Vec::new(),
                        by: Vec::new(),
                        line,
                    });
                    h.chains.len() - 1
                }
            };
            h.chains[k].by.push((c, i));
            for b in all {
                let was = h.of[b].replace(k);
                if was.is_none() {
                    h.chains[k].bones.push(b);
                } else if was != Some(k) {
                    // It joins two chains into one.
                    let gone = was.unwrap_or(k);
                    let moved = std::mem::take(&mut h.chains[gone].bones);
                    let by = std::mem::take(&mut h.chains[gone].by);
                    moved.iter().for_each(|b| h.of[*b] = Some(k));
                    h.chains[k].bones.extend(moved);
                    h.chains[k].by.extend(by);
                }
            }
            // Bones are kept with parents first.
            h.chains[k].bones.sort_unstable();
        }
        let h = Rc::new(h);
        self.holds.borrow_mut().insert(o.id(), h.clone());
        h
    }

    /// Works out all bones of a chain.
    fn chained(&self, o: &At<'a>, rig: &Rig, h: &Holds<'a>, c: &Chain<'a>, frame: f64) {
        let key = |i: usize| (o.id(), frame.to_bits(), i);
        for i in &c.bones {
            self.posed.borrow_mut().insert(key(*i), None);
        }
        let mut now: Vec<DMat4> = Vec::with_capacity(c.bones.len());
        for i in &c.bones {
            let above = rig.bones[*i]
                .parent
                .map(|p| match c.bones.iter().position(|b| *b == p) {
                    Some(k) => now[k],
                    None => self.bone(o, rig, p, frame),
                });
            now.push(self.free(o, rig, &h.on[*i], *i, above, frame));
            // Others may ask for it on the way.
            self.posed.borrow_mut().insert(key(*i), now.last().copied());
        }
        let made = match c.line {
            true => self.lined(o, rig, c, &now, frame),
            false => self.reached(o, rig, c, &now, frame),
        };
        for (i, m) in c.bones.iter().zip(made.unwrap_or(now)) {
            self.posed.borrow_mut().insert(key(*i), Some(m));
        }
    }

    fn reached(
        &self,
        o: &At<'a>,
        rig: &Rig,
        c: &Chain<'a>,
        now: &[DMat4],
        frame: f64,
    ) -> Option<Vec<DMat4>> {
        let back = self.world(o, frame).inverse();
        let place = |b: usize| c.bones.iter().position(|x| *x == b);
        let mut links: Vec<Link> = Vec::new();
        for (k, i) in c.bones.iter().enumerate() {
            let b = &rig.bones[*i];
            if b.grows {
                self.note(
                    &o.name(),
                    &format!(
                        "bone '{}' would stretch to reach; here it keeps its length",
                        b.name
                    ),
                );
            }
            let up = b.parent.and_then(place);
            let rest = match b.parent {
                Some(p) => rig.bones[p].rest.inverse() * b.rest,
                None => b.rest,
            };
            let rest = match (up, b.parent) {
                // Seen from a bone that is not in the chain.
                (None, Some(p)) => self.bone(o, rig, p, frame) * rest,
                _ => rest,
            };
            links.push(Link {
                m: now[k],
                up,
                rest,
                long: b.long,
                locked: b.joint.map(|j| j.locked),
                limits: b.joint.map(|j| j.limits),
                stiff: b.joint.map(|j| j.stiff),
            });
        }
        let (mut goals, mut most) = (Vec::new(), 0.0f64);
        for (c, i) in &c.by {
            let by = self.influence(&Who::Bone(o, rig, *i), c, frame);
            let Some(d) = c.go("data").filter(|_| by > 0.0) else {
                continue;
            };
            let flag = d.n("flag");
            let (Some(t), 0) = (d.go("tar"), d.n("type")) else {
                self.note(
                    &o.name(),
                    &format!(
                        "bone '{}' reaches in a way that is not worked out here",
                        rig.bones[*i].name
                    ),
                );
                continue;
            };
            let to = back * self.target(&t, &d.s("subtarget"), c.f("headtail"), frame);
            let pole = d.go("poletar").map(|t| {
                let m = back * self.target(&t, &d.s("polesubtarget"), 0.0, frame);
                (m.w_axis.truncate(), d.f("poleangle"))
            });
            let tail = flag & 1 != 0;
            let tip = place(if tail { *i } else { rig.bones[*i].parent? })?;
            most = most.max(by);
            goals.push(Goal {
                tip,
                tail: true,
                to: (flag & 32 != 0).then(|| to.w_axis.truncate()),
                turn: (flag & 2 != 0).then(|| parts(&to).1),
                weights: [d.f("weight"), d.f("orientweight")],
                pole,
            });
            if !tail {
                // Its head, which need not be the end of the bone before.
                let head = rig.bones[*i].rest.w_axis.truncate();
                let end = links[tip].m;
                let p = rig.bones[rig.bones[*i].parent?]
                    .rest
                    .inverse()
                    .transform_point3(head);
                let _ = end;
                links[tip].long = p.y;
            }
        }
        if goals.is_empty() {
            return None;
        }
        reach(&mut links, &goals);
        if most >= 1.0 {
            return Some(links.iter().map(|l| l.m).collect());
        }
        // Each bone only part of the way, as seen from the one before.
        let mut out: Vec<DMat4> = Vec::new();
        for (k, l) in links.iter().enumerate() {
            let (was, is) = match l.up {
                Some(p) => (now[p].inverse() * now[k], links[p].m.inverse() * l.m),
                None => (now[k], l.m),
            };
            let ((s, r, t), (_, r2, _)) = (parts(&was), parts(&is));
            let m = put(s, r.slerp(r2, most), t);
            out.push(match l.up {
                Some(p) => out[p] * m,
                None => m,
            });
        }
        Some(out)
    }

    /// Bones laid along a curve.
    fn lined(
        &self,
        o: &At<'a>,
        rig: &Rig,
        c: &Chain<'a>,
        now: &[DMat4],
        frame: f64,
    ) -> Option<Vec<DMat4>> {
        let (c_, tip) = c.by.first()?;
        let d = c_.go("data")?;
        let t = d.go("tar")?;
        let data = t.go("data").filter(|_| t.n("type") == super::CURVE)?;
        let (points, _, closed) = super::curve::path(&data)?;
        let thick = super::curve::thick(&data);
        let by = self.influence(&Who::Bone(o, rig, *tip), c_, frame);
        let flag = d.n("flag");
        let home = self.world(o, frame);
        let to = home.inverse() * self.world(&t, frame);
        // Lengths that are kept are kept in the world.
        let less = home.determinant().abs().cbrt().max(1e-12);
        let mut line: Vec<DVec3> = points.iter().map(|p| to.transform_point3(*p)).collect();
        if closed {
            line.push(line[0]);
        }
        let long: Vec<f64> = line.windows(2).map(|w| w[0].distance(w[1])).collect();
        let all: f64 = long.iter().sum();
        let on = |part: f64| -> (DVec3, f64) {
            let mut left = part.clamp(0.0, 1.0) * all;
            for (i, l) in long.iter().enumerate() {
                if left <= *l || i + 1 == long.len() {
                    let t = (left / l.max(1e-12)).min(1.0);
                    let r = |i: usize| thick.get(i % thick.len().max(1)).copied().unwrap_or(1.0);
                    return (line[i].lerp(line[i + 1], t), r(i) + (r(i + 1) - r(i)) * t);
                }
                left -= l;
            }
            (line[0], 1.0)
        };
        // How far along each bone begins and ends.
        let rest: Vec<f64> = c.bones.iter().map(|i| rig.bones[*i].long).collect();
        let sum: f64 = rest.iter().sum();
        let (mut out, mut from): (Vec<DMat4>, f64) = (Vec::new(), 0.0);
        for (k, i) in c.bones.iter().enumerate() {
            let up = rig.bones[*i]
                .parent
                .and_then(|p| c.bones.iter().position(|b| *b == p));
            // Carried along by the one before.
            let m = match up {
                Some(p) => out[p] * now[p].inverse() * now[k],
                None => now[k],
            };
            let (_, turn, at) = parts(&m);
            let size = parts(&now[k]).0;
            let part = match flag & 8 != 0 {
                true => 1.0 / rest.len() as f64,
                false => rest[k] / sum.max(1e-12),
            };
            let (head, _) = on(from);
            let y = d.n("yScaleMode");
            let (end, thick, next) = match y {
                1 => {
                    let (e, r) = on(from + part);
                    (e, r, from + part)
                }
                _ => {
                    // As long as it is: where the line is that far away.
                    let far = rest[k] / less * if y == 2 { size.y.abs() } else { 1.0 };
                    let steps = 400;
                    let found = (1..=steps)
                        .map(|s| from + (1.0 - from) * f64::from(s) / f64::from(steps))
                        .find(|p| on(*p).0.distance(head) >= far);
                    let (mut lo, mut hi) = (from, found.unwrap_or(1.0));
                    for _ in 0..50 {
                        let mid = (lo + hi) / 2.0;
                        if on(mid).0.distance(head) < far {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    let (e, r) = on(hi);
                    (e, r, hi)
                }
            };
            from = next;
            let way = (end - head).try_normalize().unwrap_or(turn * DVec3::Y);
            let q = DQuat::from_rotation_arc(turn * DVec3::Y, way) * turn;
            let q = turn.slerp(q, by);
            let tall = match y {
                1 => end.distance(head) / rest[k].max(1e-12),
                2 => size.y.abs() / less,
                _ => 1.0 / less,
            };
            let mut side = match d.n("xzScaleMode") {
                1 => (size.x, size.z),
                2 => {
                    let v = 1.0 / tall.max(1e-12).sqrt();
                    (size.x * v, size.z * v)
                }
                3 => {
                    let v = (1.0 / tall.max(1e-12)).powf(d.f("bulge"));
                    let v = if flag & 64 != 0 {
                        v.min(d.f("bulge_max").max(1.0))
                    } else {
                        v
                    };
                    let v = if flag & 32 != 0 {
                        v.max(d.f("bulge_min").min(1.0))
                    } else {
                        v
                    };
                    (v.sqrt(), v.sqrt())
                }
                _ => (1.0, 1.0),
            };
            if flag & 16 == 0 {
                side = (side.0 * thick, side.1 * thick);
            }
            let to = DVec3::new(side.0, tall, side.1);
            let start = if flag & 2 != 0 { at } else { head };
            out.push(put(size.lerp(to, by), q, at.lerp(start, by)));
        }
        Some(out)
    }

    fn child(&self, b: &Bone, parent: &Bone, above: &DMat4, own: &DMat4) -> DMat4 {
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
        let mut m = frame * *own * DMat4::from_scale(last);
        // Where it is moved to follows the parent in full.
        let by = own.w_axis.truncate();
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

    pub fn numbers(&self, o: &At<'a>, frame: f64) -> DMat4 {
        let c = self.moves(o);
        let says = |p: &str, i: usize| c.at(p, i, frame);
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
        let own = own.moved(&says, "", &PARTS);
        let more = more.moved(&says, "", &MORE);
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
        let bone = self.bone(parent, &rig, b, frame);
        if whole {
            bone * self.tail(o)
        } else {
            bone
        }
    }

    /// Whether constraints of a thing lead it.
    fn follows(&self, o: &At<'a>) -> bool {
        let who = Who::Thing(o);
        o.list("constraints").iter().any(|c| self.works(&who, c))
    }

    /// What its own numbers are seen from.
    pub fn outside(&self, o: &At<'a>, frame: f64) -> DMat4 {
        match o.go("parent") {
            Some(p) => {
                self.world(&p, frame) * self.end(o, &p, frame, true) * square(o, "parentinv")
            }
            None => DMat4::IDENTITY,
        }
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
            if !self.works(&Who::Thing(o), &c) {
                continue;
            }
            m = self.led(&Who::Thing(o), &c, m, frame);
        }
        self.worlds.borrow_mut().insert(key, m);
        m
    }

    /// All that a thing's place beside its parent depends on.
    pub fn moved_by(&self, o: &At<'a>, out: &mut Spans, seen: &mut BTreeSet<usize>, whole: bool) {
        if !seen.insert(o.id()) {
            return;
        }
        let ours =
            |p: &str| PARTS.contains(&p) || MORE.contains(&p) || p.starts_with("constraints[");
        self.moves(o).spans(&ours, out, seen);
        if !self.follows(o) && !whole {
            return;
        }
        for c in o.list("constraints") {
            self.led_by(o, &c, out, seen);
        }
        if let Some(p) = o.go("parent") {
            self.moved_by(&p, out, seen, true);
            if o.n("partype") & 15 == 7 {
                self.posed_by(&p, out, seen);
            }
        }
    }

    /// What the targets of a constraint depend on.
    fn led_by(&self, o: &At<'a>, c: &At<'a>, out: &mut Spans, seen: &mut BTreeSet<usize>) {
        let Some(d) = c.go("data") else { return };
        let mut all: Vec<At> = ["tar", "poletar", "target"]
            .iter()
            .filter_map(|n| d.go(n))
            .collect();
        all.extend(c.go("space_object"));
        if d.is("bArmatureConstraint") {
            all.extend(d.list("targets").iter().filter_map(|t| t.go("tar")));
        }
        for t in all {
            if t.id() != o.id() {
                self.moved_by(&t, out, seen, true);
            }
            if t.n("type") == super::ARMATURE {
                self.posed_by(&t, out, seen);
            }
            if let Some(d) = t.go("data").filter(|_| t.n("type") == super::CURVE) {
                self.moves(&d).spans(&|p| p == "eval_time", out, seen);
            }
        }
    }

    /// What the bones of a rig depend on.
    pub fn posed_by(&self, o: &At<'a>, out: &mut Spans, seen: &mut BTreeSet<usize>) {
        // Beside the thing itself, which begins at an even place.
        if !seen.insert(o.id() + 1) {
            return;
        }
        self.moves(o).spans(&|p| bone_of(p).is_some(), out, seen);
        for b in o.go("pose").iter().flat_map(|p| p.list("chanbase")) {
            for c in b
                .list("constraints")
                .iter()
                .filter(|c| c.n("flag") & OFF == 0)
            {
                self.led_by(o, c, out, seen);
                // What is seen in the world moves against it with the rig.
                if c.n("ownspace") == 0
                    || c.go("data").is_some_and(|d| d.is("bKinematicConstraint"))
                {
                    self.moved_by(o, out, seen, true);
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
        if rig.resting {
            return None;
        }
        let mut spans = Vec::new();
        self.posed_by(o, &mut spans, &mut BTreeSet::new());
        self.frames(spans)
    }

    pub fn span(
        &self,
        c: &Moving<'_, 'a>,
        ours: impl Fn(&str) -> bool,
    ) -> Option<(Vec<f64>, bool)> {
        let mut spans = Vec::new();
        c.spans(&ours, &mut spans, &mut BTreeSet::new());
        self.frames(spans)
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
pub fn field(c: &At, what: &str) -> String {
    let name = c.s("name").replace('\\', "\\\\").replace('"', "\\\"");
    format!("constraints[\"{name}\"].{what}")
}

/// The bits of a constraint that is off or cannot work.
pub const OFF: i64 = 512 | 4;

fn drop_note(s: &Stage, o: &At, b: &Bone) {
    s.note(
        &o.name(),
        &format!("bone '{}' hangs on itself through what leads it", b.name),
    );
}
