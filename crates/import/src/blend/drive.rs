//! Values that are worked out from others: drivers, and the small sums written in them.

use super::file::At;
use super::motion::{Curve, Curves};
use super::pose::{angles, bone_of, parts, Spans, Stage, MORE, PARTS};
use glam::{DMat3, DQuat};
use std::collections::BTreeSet;
use std::rc::Rc;

/// Longest line of values that hang on each other.
const DEEP: usize = 60;

/// A sum as written in Python.
#[derive(Debug)]
enum Sum {
    Is(f64),
    /// What a variable says.
    Var(usize),
    Frame,
    One(&'static str, Box<Sum>),
    Two(&'static str, Box<Sum>, Box<Sum>),
    /// A row of comparisons, which all have to hold.
    Row(Vec<Sum>, Vec<&'static str>),
    If(Box<[Sum; 3]>),
    Call(String, Vec<Sum>),
}

#[derive(Clone, Debug, PartialEq)]
enum Word {
    Is(f64),
    Name(String),
    Sign(&'static str),
}

const SIGNS: [&str; 20] = [
    "**", "//", "<=", ">=", "==", "!=", "+", "-", "*", "/", "%", "<", ">", "(", ")", ",", "&&",
    "||", "[", "]",
];

fn words(s: &str) -> Option<Vec<Word>> {
    let mut out = Vec::new();
    let mut s = s.trim_start();
    while let Some(c) = s.chars().next() {
        let taken = if c.is_ascii_digit()
            || (c == '.' && s[1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            let b = s.as_bytes();
            let mut n = 0;
            while n < b.len() {
                let sign = matches!(b[n], b'+' | b'-') && n > 0 && matches!(b[n - 1], b'e' | b'E');
                if !(b[n].is_ascii_digit() || matches!(b[n], b'.' | b'e' | b'E') || sign) {
                    break;
                }
                n += 1;
            }
            out.push(Word::Is(s[..n].parse().ok()?));
            n
        } else if c.is_alphabetic() || c == '_' {
            let n = s.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.')));
            let n = n.unwrap_or(s.len());
            out.push(Word::Name(s[..n].trim_start_matches("math.").to_owned()));
            n
        } else {
            let sign = SIGNS.iter().find(|g| s.starts_with(**g))?;
            out.push(Word::Sign(sign));
            sign.len()
        };
        s = s[taken..].trim_start();
    }
    Some(out)
}

/// Reads the words of a sum from the front.
struct Reading<'n> {
    words: Vec<Word>,
    at: usize,
    names: &'n [String],
    deep: usize,
}

type Made = Option<Sum>;

impl Reading<'_> {
    fn sign(&mut self, of: &[&'static str]) -> Option<&'static str> {
        let Some(Word::Sign(s)) = self.words.get(self.at) else {
            return None;
        };
        let s = of.iter().find(|o| *o == s)?;
        self.at += 1;
        Some(s)
    }

    fn name(&mut self, is: &str) -> bool {
        let here = matches!(self.words.get(self.at), Some(Word::Name(n)) if n == is);
        self.at += usize::from(here);
        here
    }

    fn whole(&mut self) -> Made {
        self.deep += 1;
        if self.deep > 100 {
            return None;
        }
        let a = self.or()?;
        let out = if self.name("if") {
            let when = self.or()?;
            if !self.name("else") {
                return None;
            }
            Sum::If(Box::new([when, a, self.whole()?]))
        } else {
            a
        };
        self.deep -= 1;
        Some(out)
    }

    fn or(&mut self) -> Made {
        let mut a = self.and()?;
        while self.name("or") {
            a = Sum::Two("or", Box::new(a), Box::new(self.and()?));
        }
        Some(a)
    }

    fn and(&mut self) -> Made {
        let mut a = self.not()?;
        while self.name("and") {
            a = Sum::Two("and", Box::new(a), Box::new(self.not()?));
        }
        Some(a)
    }

    fn not(&mut self) -> Made {
        let mut turns = 0;
        while self.name("not") {
            turns += 1;
        }
        let mut a = self.compared()?;
        for _ in 0..turns {
            a = Sum::One("not", Box::new(a));
        }
        Some(a)
    }

    fn compared(&mut self) -> Made {
        let first = self.added()?;
        let (mut all, mut how) = (vec![first], Vec::new());
        while let Some(s) = self.sign(&["<=", ">=", "==", "!=", "<", ">"]) {
            how.push(s);
            all.push(self.added()?);
        }
        Some(match how.is_empty() {
            true => all.remove(0),
            false => Sum::Row(all, how),
        })
    }

    fn added(&mut self) -> Made {
        let mut a = self.times()?;
        while let Some(s) = self.sign(&["+", "-"]) {
            a = Sum::Two(s, Box::new(a), Box::new(self.times()?));
        }
        Some(a)
    }

    fn times(&mut self) -> Made {
        let mut a = self.signed()?;
        while let Some(s) = self.sign(&["*", "//", "/", "%"]) {
            a = Sum::Two(s, Box::new(a), Box::new(self.signed()?));
        }
        Some(a)
    }

    fn signed(&mut self) -> Made {
        self.deep += 1;
        if self.deep > 100 {
            return None;
        }
        let out = match self.sign(&["-", "+"]) {
            Some(s) => Sum::One(s, Box::new(self.signed()?)),
            None => {
                let a = self.single()?;
                match self.sign(&["**"]) {
                    Some(s) => Sum::Two(s, Box::new(a), Box::new(self.signed()?)),
                    None => a,
                }
            }
        };
        self.deep -= 1;
        Some(out)
    }

    fn single(&mut self) -> Made {
        if self.sign(&["("]).is_some() {
            let a = self.whole()?;
            self.sign(&[")"])?;
            return Some(a);
        }
        let word = self.words.get(self.at)?.clone();
        self.at += 1;
        let name = match word {
            Word::Is(v) => return Some(Sum::Is(v)),
            Word::Name(n) => n,
            Word::Sign(_) => return None,
        };
        if self.sign(&["("]).is_some() {
            let mut of = Vec::new();
            if self.sign(&[")"]).is_none() {
                loop {
                    of.push(self.whole()?);
                    if self.sign(&[","]).is_none() {
                        self.sign(&[")"])?;
                        break;
                    }
                }
            }
            // Only those that are known, so that it is said here and not guessed later.
            called(&name, &vec![1.0; of.len()])?;
            return Some(Sum::Call(name, of));
        }
        if let Some(i) = self.names.iter().position(|n| *n == name) {
            return Some(Sum::Var(i));
        }
        Some(match &name[..] {
            "frame" => Sum::Frame,
            "pi" => Sum::Is(std::f64::consts::PI),
            "tau" => Sum::Is(std::f64::consts::TAU),
            "e" => Sum::Is(std::f64::consts::E),
            "True" => Sum::Is(1.0),
            "False" => Sum::Is(0.0),
            _ => return None,
        })
    }
}

/// Half goes to the even one.
fn nearest(v: f64) -> f64 {
    v.round_ties_even()
}

fn called(name: &str, v: &[f64]) -> Option<f64> {
    let first = *v.first()?;
    Some(match (name, v) {
        ("min", _) if v.len() > 1 => v.iter().copied().fold(first, f64::min),
        ("max", _) if v.len() > 1 => v.iter().copied().fold(first, f64::max),
        ("abs" | "fabs", [a]) => a.abs(),
        ("bool", [a]) => f64::from(*a != 0.0),
        ("float", [a]) => *a,
        ("int" | "trunc", [a]) => a.trunc(),
        ("round", [a]) => nearest(*a),
        ("round", [a, n]) => {
            let by = 10f64.powi(*n as i32);
            nearest(a * by) / by
        }
        ("floor", [a]) => a.floor(),
        ("ceil", [a]) => a.ceil(),
        ("sin", [a]) => a.sin(),
        ("cos", [a]) => a.cos(),
        ("tan", [a]) => a.tan(),
        ("asin", [a]) => a.asin(),
        ("acos", [a]) => a.acos(),
        ("atan", [a]) => a.atan(),
        ("sinh", [a]) => a.sinh(),
        ("cosh", [a]) => a.cosh(),
        ("tanh", [a]) => a.tanh(),
        ("atan2", [a, b]) => a.atan2(*b),
        ("hypot", [a, b]) => a.hypot(*b),
        ("copysign", [a, b]) => a.abs().copysign(*b),
        ("sqrt", [a]) => a.sqrt(),
        ("exp", [a]) => a.exp(),
        ("log", [a]) => a.ln(),
        ("log", [a, b]) => a.ln() / b.ln(),
        ("log10", [a]) => a.log10(),
        ("log2", [a]) => a.log2(),
        ("pow", [a, b]) => a.powf(*b),
        ("fmod", [a, b]) => a % b,
        ("radians", [a]) => a.to_radians(),
        ("degrees", [a]) => a.to_degrees(),
        ("clamp", [a]) => a.clamp(0.0, 1.0),
        ("clamp", [a, lo, hi]) => a.min(*hi).max(*lo),
        ("lerp" | "mix", [a, b, t]) => a + (b - a) * t,
        ("smoothstep", [lo, hi, a]) => {
            let t = ((a - lo) / (hi - lo)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
        _ => return None,
    })
}

impl Sum {
    fn read(s: &str, names: &[String]) -> Made {
        let mut r = Reading {
            words: words(s)?,
            at: 0,
            names,
            deep: 0,
        };
        let sum = r.whole()?;
        (r.at == r.words.len()).then_some(sum)
    }

    fn now(&self, v: &[f64], frame: f64) -> f64 {
        let on = |s: &Sum| s.now(v, frame);
        match self {
            Sum::Is(x) => *x,
            Sum::Var(i) => v[*i],
            Sum::Frame => frame,
            Sum::One(how, a) => match *how {
                "-" => -on(a),
                "not" => f64::from(on(a) == 0.0),
                _ => on(a),
            },
            Sum::Two(how, a, b) => {
                let a = on(a);
                match *how {
                    // The one that decides is the answer.
                    "and" if a == 0.0 => a,
                    "or" if a != 0.0 => a,
                    "and" | "or" => on(b),
                    "+" => a + on(b),
                    "-" => a - on(b),
                    "*" => a * on(b),
                    "/" => a / on(b),
                    "//" => (a / on(b)).floor(),
                    "%" => {
                        let b = on(b);
                        a - (a / b).floor() * b
                    }
                    _ => a.powf(on(b)),
                }
            }
            Sum::Row(all, how) => {
                let all: Vec<f64> = all.iter().map(on).collect();
                let holds = |(k, how): (usize, &&str)| match *how {
                    "<" => all[k] < all[k + 1],
                    ">" => all[k] > all[k + 1],
                    "<=" => all[k] <= all[k + 1],
                    ">=" => all[k] >= all[k + 1],
                    "==" => all[k] == all[k + 1],
                    _ => all[k] != all[k + 1],
                };
                f64::from(how.iter().enumerate().all(holds))
            }
            Sum::If(of) => match on(&of[0]) != 0.0 {
                true => on(&of[1]),
                false => on(&of[2]),
            },
            Sum::Call(name, of) => {
                let of: Vec<f64> = of.iter().map(on).collect();
                called(name, &of).unwrap_or(0.0)
            }
        }
    }

    fn timed(&self) -> bool {
        match self {
            Sum::Frame => true,
            Sum::Is(_) | Sum::Var(_) => false,
            Sum::One(_, a) => a.timed(),
            Sum::Two(_, a, b) => a.timed() || b.timed(),
            Sum::Row(all, _) | Sum::Call(_, all) => all.iter().any(Sum::timed),
            Sum::If(all) => all.iter().any(Sum::timed),
        }
    }
}

/// What a variable looks at.
struct Look<'a> {
    of: At<'a>,
    /// A bone of it.
    bone: Option<usize>,
    path: String,
    channel: i64,
    turned: i64,
    flag: i64,
    /// If the path leads nowhere.
    else_: Option<f64>,
}

struct Var<'a> {
    kind: i64,
    at: Vec<Look<'a>>,
}

enum How {
    Sum(Sum),
    Mean,
    All,
    Least,
    Most,
}

pub struct Driver<'a> {
    path: String,
    i: usize,
    how: How,
    vars: Vec<Var<'a>>,
    /// What becomes of the result.
    after: Option<Curve>,
}

/// All that moves the numbers of one thing.
pub struct Moves<'a> {
    pub curves: Curves,
    drivers: Vec<Driver<'a>>,
}

/// The same at hand, with what it needs to be worked out.
pub struct Moving<'s, 'a> {
    stage: &'s Stage<'a>,
    of: Rc<Moves<'a>>,
}

impl<'a> Moves<'a> {
    pub fn of(stage: &Stage<'a>, id: &At<'a>) -> Moves<'a> {
        let curves = Curves::of(id);
        let mut drivers = Vec::new();
        for c in id.go("adt").iter().flat_map(|a| a.list("drivers")) {
            let Some(d) = c.go("driver").filter(|_| c.n("flag") & 16 == 0) else {
                continue;
            };
            let path = c.text("rna_path");
            match Driver::read(stage, &c, &d) {
                Some(made) => drivers.push(made),
                // Of no matter here: what is shown while working in Blender.
                None if path.contains("hide_") || path.contains("show_") => {}
                None => stage.note(
                    &id.name(),
                    &format!("has a driver on {path} that is not worked out here ('{}'); the value stays as it was saved", d.s("expression")),
                ),
            }
        }
        Moves { curves, drivers }
    }
}

impl<'a> Driver<'a> {
    fn read(stage: &Stage<'a>, c: &At<'a>, d: &At<'a>) -> Option<Driver<'a>> {
        let (mut names, mut vars) = (Vec::new(), Vec::new());
        for v in d.list("variables") {
            let n = v.n("num_targets").clamp(0, 8) as usize;
            let mut at = Vec::new();
            for t in v.sub("targets")?.next_to(n) {
                // Properties of the scene that is open.
                let of = t.go("id").or_else(|| match v.n("type") {
                    4 => stage.scene.get(),
                    _ => None,
                })?;
                let name = t.s("pchan_name");
                let bone = match name.is_empty() || v.n("type") == 0 {
                    true => None,
                    false => Some(stage.rig(&of)?.named(&name)?),
                };
                at.push(Look {
                    of,
                    bone,
                    path: t.text("rna_path"),
                    channel: t.n("transChan"),
                    turned: t.n("rotation_mode"),
                    flag: t.n("flag"),
                    else_: (t.n("options") & 1 != 0).then(|| t.f("fallback_value")),
                });
            }
            let kind = v.n("type");
            if at.len() < if matches!(kind, 1 | 2) { 2 } else { 1 } {
                return None;
            }
            names.push(v.s("name"));
            vars.push(Var { kind, at });
        }
        let how = match d.n("type") {
            0 => How::Mean,
            1 => How::Sum(Sum::read(&d.s("expression"), &names)?),
            2 => How::All,
            3 => How::Least,
            _ => How::Most,
        };
        Some(Driver {
            path: c.text("rna_path"),
            i: c.n("array_index").max(0) as usize,
            how,
            vars,
            after: super::motion::curve(c, &mut false),
        })
    }
}

/// How far one turn is about X, Y and Z, or only that about one of them.
pub fn turned(q: DQuat, mode: i64, own: i64) -> [f64; 4] {
    let whole = |q: DQuat| {
        let q = if q.w < 0.0 { -q } else { q };
        [q.w, q.x, q.y, q.z]
    };
    match mode {
        7 => whole(q),
        8..=10 => {
            // What is turned about one axis, and how that axis then swings.
            let k = (mode - 8) as usize;
            let [w, x, y, z] = whole(q);
            let v = [x, y, z];
            let twist = 2.0 * v[k].atan2(w);
            let mut only = [0.0; 3];
            only[k] = v[k];
            let t = DQuat::from_xyzw(only[0], only[1], only[2], w);
            let swing = if t.length_squared() > 1e-18 {
                q * t.normalize().inverse()
            } else {
                q
            };
            let s = whole(swing);
            let mut out = s.map(|s| 2.0 * s.clamp(-1.0, 1.0).asin());
            out[0] = 2.0 * s[0].clamp(-1.0, 1.0).acos();
            out[k + 1] = twist;
            out
        }
        m => {
            let m = if m == 0 { own } else { m };
            let [x, y, z] = angles(m, DMat3::from_quat(q))[0];
            [0.0, x, y, z]
        }
    }
}

impl<'a> Stage<'a> {
    fn seen(&self, l: &Look<'a>, frame: f64) -> glam::DMat4 {
        let w = self.world(&l.of, frame);
        match l.bone.and_then(|b| Some((b, self.rig(&l.of)?))) {
            Some((b, rig)) => w * self.bone(&l.of, &rig, b, frame),
            None => w,
        }
    }

    fn variable(&self, v: &Var<'a>, frame: f64) -> Option<f64> {
        let a = &v.at[0];
        Some(match v.kind {
            1 => {
                let [a, b] = [0, 1].map(|k| parts(&self.seen(&v.at[k], frame)).1);
                let d = (a.inverse() * b).w.abs().min(1.0);
                2.0 * d.acos()
            }
            2 => {
                let of = |k: usize| {
                    let l: &Look = &v.at[k];
                    let m = match l.flag & 4 != 0 {
                        true => self.within(l, frame),
                        false => self.seen(l, frame),
                    };
                    m.w_axis.truncate()
                };
                of(0).distance(of(1))
            }
            3 => {
                let m = match l_local(a) {
                    true => self.within(a, frame),
                    false => self.seen(a, frame),
                };
                let size = [m.x_axis, m.y_axis, m.z_axis].map(|c| c.truncate().length());
                match a.channel {
                    c @ 0..=2 => m.w_axis[c as usize],
                    c @ 6..=8 => size[(c - 6) as usize],
                    9 => m.determinant().abs().cbrt(),
                    c => {
                        let own = match a.bone.and_then(|b| Some((b, self.rig(&a.of)?))) {
                            Some((b, rig)) => rig.bones[b].order(),
                            None => a.of.n("rotmode"),
                        };
                        let t = turned(parts(&m).1, a.turned, own.max(1));
                        t[if c == 10 {
                            0
                        } else {
                            (c - 2).clamp(0, 3) as usize
                        }]
                    }
                }
            }
            _ => self.value(&a.of, &a.path, frame).or(a.else_)?,
        })
    }

    /// A thing or bone by its own numbers, with or without what leads it.
    fn within(&self, l: &Look<'a>, frame: f64) -> glam::DMat4 {
        // 8: with its constraints, as seen from its parent.
        let led = l.flag & 8 != 0;
        match l.bone.and_then(|b| Some((b, self.rig(&l.of)?))) {
            Some((b, rig)) => match led {
                true => self.near(&l.of, &rig, b, self.bone(&l.of, &rig, b, frame), frame),
                false => self.own(&l.of, &rig, b, frame),
            },
            None => match led {
                true => self.base(&l.of, frame).inverse() * self.world(&l.of, frame),
                false => self.numbers(&l.of, frame),
            },
        }
    }

    /// A number of a thing by its path, moved or still.
    pub fn value(&self, of: &At<'a>, path: &str, frame: f64) -> Option<f64> {
        let (base, i) = place(path);
        if let Some(v) = self.moves(of).at(base, i, frame) {
            return Some(v);
        }
        if let Some((name, rest)) = bone_of(path).or_else(|| {
            let (n, r) = path.strip_prefix("pose.bones[\"")?.split_once("\"][")?;
            Some((n.to_owned(), &path[path.len() - r.len() - 1..]))
        }) {
            let pose = of.go("pose")?.list("chanbase");
            let b = pose.into_iter().find(|b| b.s("name") == name)?;
            return stored(&b, rest);
        }
        for (before, to) in [
            ("data.", "data"),
            ("shape_keys.", "key"),
            ("parent.", "parent"),
        ] {
            if let Some(rest) = path.strip_prefix(before) {
                return self.value(&of.go(to)?, rest, frame);
            }
        }
        match path {
            "frame_current" | "frame_current_final" | "frame_float" => return Some(frame),
            "render.fps" => return Some(self.fps),
            _ => {}
        }
        stored(of, path)
    }

    /// Where the movement of a path of a thing comes from.
    fn value_spans(&self, l: &Look<'a>, out: &mut Spans, seen: &mut BTreeSet<usize>) {
        let (mut of, mut path) = (l.of, &l.path[..]);
        loop {
            let (base, _) = place(path);
            if matches!(
                path,
                "frame_current" | "frame_current_final" | "frame_float"
            ) {
                out.push((self.first, self.last, false, Vec::new()));
            }
            self.moves(&of).spans(&|p| p == base, out, seen);
            let to = [
                ("data.", "data"),
                ("shape_keys.", "key"),
                ("parent.", "parent"),
            ];
            let next = to
                .iter()
                .find_map(|(b, t)| Some((of.go(t)?, path.strip_prefix(b)?)));
            match next {
                Some(n) => (of, path) = n,
                None => return,
            }
        }
    }
}

fn l_local(l: &Look) -> bool {
    l.flag & 4 != 0
}

/// A path without the number in its last brackets, and that number.
fn place(path: &str) -> (&str, usize) {
    if let Some((base, i)) = path.strip_suffix(']').and_then(|p| p.rsplit_once('[')) {
        if let Ok(i) = i.parse() {
            return (base, i);
        }
    }
    let ends = [".x", ".y", ".z"];
    match ends.iter().position(|e| path.ends_with(e)) {
        Some(k) => (&path[..path.len() - 2], k),
        None => (path, 0),
    }
}

/// What a name in brackets says.
fn named<'p>(path: &'p str, before: &str) -> Option<(String, &'p str)> {
    let (name, rest) = path
        .strip_prefix(before)?
        .strip_prefix("[\"")?
        .split_once("\"]")?;
    Some((name.replace("\\\"", "\"").replace("\\\\", "\\"), rest))
}

/// A number that somebody gave to a thing.
fn given(of: &At, name: &str, i: usize) -> Option<f64> {
    let group = of.go("prop").or_else(|| of.go("properties"))?;
    let all = group.sub("data")?.list("group");
    let p = all.into_iter().find(|p| p.s("name") == name)?;
    let d = p.sub("data")?;
    let bits = || d.n("val") as i32 as u32;
    Some(match p.n("type") {
        1 => d.f("val"),
        2 => f64::from(f32::from_bits(bits())),
        8 => f64::from_bits(u64::from(bits()) | (d.n("val2") as i32 as u32 as u64) << 32),
        10 => f64::from(u8::from(d.n("val") & 255 != 0)),
        5 => {
            let kind = match p.n("subtype") {
                1 => "int",
                2 => "float",
                8 => "double",
                _ => "int8_t",
            };
            *d.numbers("pointer", kind).get(i)?
        }
        _ => return None,
    })
}

/// A number as it was saved.
fn stored(of: &At, path: &str) -> Option<f64> {
    let (base, i) = place(path);
    if let Some((name, rest)) = named(base, "") {
        return given(of, &name, if rest.is_empty() { i } else { 0 });
    }
    if let Some((name, rest)) = named(path, "constraints") {
        let c = of
            .list("constraints")
            .into_iter()
            .find(|c| c.s("name") == name)?;
        return (rest == ".influence").then(|| c.f("enforce"));
    }
    if let Some((name, rest)) = named(path, "key_blocks") {
        let k = of.list("block").into_iter().find(|k| k.s("name") == name)?;
        return (rest == ".value").then(|| k.f("curval"));
    }
    let own = [
        "loc", "quat", "rot", "rotAxis", "size", "dloc", "dquat", "drot", "drotAxis", "dscale",
    ];
    let known = PARTS.iter().chain(&MORE).position(|p| *p == base);
    let field = match known {
        // The turn comes before its axis.
        Some(3 | 8) => {
            let angle = if known == Some(3) {
                "rotAngle"
            } else {
                "drotAngle"
            };
            return Some(match i {
                0 => of.f(angle),
                _ => of.nth(own[known?], i - 1),
            });
        }
        Some(2) if of.has("eul") => "eul",
        Some(k) => own[k],
        None => base,
    };
    of.has(field).then(|| of.nth(field, i))
}

impl<'s, 'a> Moving<'s, 'a> {
    pub fn new(stage: &'s Stage<'a>, of: Rc<Moves<'a>>) -> Self {
        Moving { stage, of }
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        let driven = self.of.drivers.iter().map(|d| &*d.path);
        self.of.curves.paths().chain(driven)
    }

    /// The value at a frame, if anything says one.
    pub fn at(&self, path: &str, i: usize, frame: f64) -> Option<f64> {
        let fits = |d: &&Driver| d.i == i && d.path == path;
        let Some(d) = self.of.drivers.iter().find(fits) else {
            return self.of.curves.at(path, i, frame);
        };
        let s = self.stage;
        if s.deep.get() > DEEP {
            s.note(path, "is driven by itself");
            return None;
        }
        s.deep.set(s.deep.get() + 1);
        let v: Option<Vec<f64>> = d.vars.iter().map(|v| s.variable(v, frame)).collect();
        s.deep.set(s.deep.get() - 1);
        let v = v?;
        let out = match &d.how {
            How::Sum(sum) => sum.now(&v, frame),
            How::Mean => v.iter().sum::<f64>() / v.len().max(1) as f64,
            How::All => v.iter().sum(),
            How::Least => v.iter().copied().reduce(f64::min)?,
            How::Most => v.iter().copied().reduce(f64::max)?,
        };
        let out = d.after.as_ref().map_or(out, |c| c.at(out));
        out.is_finite().then_some(out)
    }

    /// All times at which what `ours` picks moves, by itself or by others.
    pub fn spans(&self, ours: &dyn Fn(&str) -> bool, out: &mut Spans, seen: &mut BTreeSet<usize>) {
        if let Some((a, b, s)) = self.of.curves.span(ours, self.stage.last) {
            out.push((a, b, s, self.of.curves.keys(ours)));
        }
        for d in self.of.drivers.iter().filter(|d| ours(&d.path)) {
            if !seen.insert(std::ptr::from_ref(d) as usize) {
                continue;
            }
            if matches!(&d.how, How::Sum(s) if s.timed()) {
                out.push((self.stage.first, self.stage.last, false, Vec::new()));
            }
            let mut more = Spans::new();
            for v in &d.vars {
                for l in &v.at {
                    match v.kind {
                        0 | 4 => self.stage.value_spans(l, &mut more, seen),
                        _ => {
                            self.stage.moved_by(&l.of, &mut more, seen, true);
                            if l.bone.is_some() {
                                self.stage.posed_by(&l.of, &mut more, seen);
                            }
                        }
                    }
                }
            }
            out.extend(more);
        }
    }
}

#[test]
fn sums_are_those_of_python() {
    let names = ["a".to_owned(), "b".to_owned()];
    let of = |s: &str| Sum::read(s, &names).map(|m| m.now(&[2.0, -7.0], 5.0));
    for (s, v) in [
        ("1+2*3", 7.0),
        ("-a**2", -4.0),
        ("2**-1", 0.5),
        ("2**3**2", 512.0),
        ("b//2", -4.0),
        ("b%3", 2.0),
        ("10-3-2", 5.0),
        ("a if b > 0 else frame", 5.0),
        ("1 < a < 3", 1.0),
        ("not a or b", -7.0),
        ("0 and 3", 0.0),
        ("round(2.5)+round(3.5)", 6.0),
        ("max(a, b, 1e1)*.5", 5.0),
        ("math.cos(0)", 1.0),
        ("(a + b) / -1", 5.0),
    ] {
        assert_eq!(of(s), Some(v), "{s}");
    }
    let deep = "(".repeat(5000);
    for s in [
        "",
        "a b",
        "1+",
        "open('x')",
        "c",
        "a.x",
        "a=3",
        "min()",
        &deep,
    ] {
        assert!(of(s).is_none(), "{s:.20}");
    }
}
