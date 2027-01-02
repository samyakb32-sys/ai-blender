//! Materials whose nodes make patterns: the nodes become a small program that says what a
//! surface is at a place of it. [`super::paint`] then paints it. What each node does was found by
//! comparing values with those Blender gives; the patterns themselves are in [`super::chaos`].

use super::chaos::{self, Cells, Layers};
use super::file::At;
use super::material::{input, outside, plain, Around, Tree, DEEP};
use crate::image;
use glam::{DMat4, DVec2, DVec3, EulerRot};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// A place on a surface, in the measures of the file.
#[derive(Clone, Copy, Default)]
pub struct Spot {
    /// 0 to 1 within the box around the mesh before its modifiers.
    pub within: DVec3,
    pub p: DVec3,
    pub n: DVec3,
    pub uv: DVec2,
    pub color: DVec3,
    /// Of a hair: how far along it, its length, and a number of its own.
    pub hair: Option<DVec3>,
}

type Calc = Box<dyn Fn(&[DVec3]) -> DVec3 + Send + Sync>;
type Look = Box<dyn Fn(&Spot) -> DVec3 + Send + Sync>;

enum Step {
    Is(DVec3),
    Spot(Look),
    Calc(Vec<usize>, Calc),
    Given(usize),
}

/// Steps one after the other; each knows what those before it came to.
#[derive(Default)]
pub struct Program {
    steps: Vec<Step>,
}

impl Program {
    pub fn run(&self, at: &Spot, room: &mut Vec<DVec3>) {
        self.steps(at, &[], room);
    }

    /// For nodes that are given what they work with.
    pub fn given(&self, given: &[DVec3], room: &mut Vec<DVec3>) {
        self.steps(&Spot::default(), given, room);
    }

    fn steps(&self, at: &Spot, given: &[DVec3], room: &mut Vec<DVec3>) {
        room.clear();
        for s in &self.steps {
            let v = match s {
                Step::Is(v) => *v,
                Step::Spot(f) => f(at),
                Step::Given(i) => given.get(*i).copied().unwrap_or_default(),
                Step::Calc(of, f) => {
                    let mut all = [DVec3::ZERO; 12];
                    for (a, i) in all.iter_mut().zip(of) {
                        *a = room[*i];
                    }
                    f(&all[..of.len()])
                }
            };
            room.push(if v.is_finite() { v } else { DVec3::ZERO });
        }
    }

    /// What a step always comes to, if it is always the same.
    pub fn always(&self, i: usize) -> Option<DVec3> {
        match self.steps.get(i) {
            Some(Step::Is(v)) => Some(*v),
            _ => None,
        }
    }
}

/// What a surface is made of: steps of the program.
#[derive(Clone, Copy, Debug)]
pub struct Skin {
    pub base: usize,
    pub metal: usize,
    pub rough: usize,
    pub alpha: usize,
    pub glow: usize,
    /// How far out it stands.
    pub height: usize,
    /// Which way it faces, along the surface's own ways right, up and out.
    pub facing: usize,
}

/// A picture, its colours as light.
pub struct Pixels {
    pub wide: usize,
    pub high: usize,
    /// As stored: colours still as for a screen.
    pub all: Vec<[f32; 4]>,
    /// Not colours.
    data: bool,
    /// What the fourth number is: 0 how solid, 1 the same and the colours have it in them, 2 a
    /// number of its own, 3 nothing.
    mode: i64,
}

impl Pixels {
    pub fn new(png: &[u8], data: bool, mode: i64) -> Option<Pixels> {
        let img = image::read(png, "").ok()?;
        let all = img.to_rgba32f().into_raw();
        Some(Pixels {
            data,
            mode,
            wide: img.width() as usize,
            high: img.height() as usize,
            all: all
                .chunks_exact(4)
                .map(|c| [c[0], c[1], c[2], c[3]])
                .collect(),
        })
    }

    /// `beyond`: 0 again, 1 its rim, 2 nothing, 3 mirrored. Colours that are not solid come out
    /// darker, unless how solid they are is `used` too.
    fn at(&self, uv: DVec2, beyond: i64, sharp: bool, used: bool) -> [f64; 4] {
        let mut c = self.stored(uv, beyond, sharp);
        if self.data {
            return c;
        }
        if self.mode < 2 && used && c[3] > 0.0 {
            for k in 0..3 {
                c[k] /= c[3];
            }
        }
        for k in &mut c[..3] {
            *k = image::from_srgb(*k);
        }
        c
    }

    /// As it is stored. `beyond`: 1 its rim, 3 again, others nothing.
    pub fn bare(&self, uv: DVec2, beyond: i64, sharp: bool) -> [f64; 4] {
        if !matches!(beyond, 1 | 3) && (uv.min_element() < 0.0 || uv.max_element() > 1.0) {
            return [0.0; 4];
        }
        let side = |k: i64, n: usize| -> Option<usize> {
            let n = n as i64;
            let k = match beyond {
                1 => k.clamp(0, n - 1),
                3 => k.rem_euclid(n),
                _ => k,
            };
            (k >= 0 && k < n).then_some(k as usize)
        };
        let get = |x: i64, y: i64| match (side(x, self.wide), side(y, self.high)) {
            (Some(x), Some(y)) => self.all[(self.high - 1 - y) * self.wide + x].map(f64::from),
            _ => [0.0; 4],
        };
        let q = uv * DVec2::new(self.wide as f64, self.high as f64);
        if sharp {
            return get(q.x.floor() as i64, q.y.floor() as i64);
        }
        let q = q - 0.5;
        let (low, mut f) = (q.floor(), q - q.floor());
        let (x, y) = (low.x as i64, low.y as i64);
        // Up to its last row and column Blender keeps to the one before.
        if beyond == 1 {
            f.x *= f64::from(x + 2 != self.wide as i64);
            f.y *= f64::from(y + 2 != self.high as i64);
        }
        let share = [
            (1.0 - f.x) * (1.0 - f.y),
            f.x * (1.0 - f.y),
            (1.0 - f.x) * f.y,
            f.x * f.y,
        ];
        let of = [get(x, y), get(x + 1, y), get(x, y + 1), get(x + 1, y + 1)];
        // What is not solid adds no colour.
        let solid: f64 = (0..4).map(|k| share[k] * of[k][3]).sum();
        let mut sum = [0.0, 0.0, 0.0, solid];
        if solid > 0.0 {
            for (k, s) in sum.iter_mut().enumerate().take(3) {
                *s = (0..4).map(|i| share[i] * of[i][3] * of[i][k]).sum::<f64>() / solid;
            }
        }
        sum
    }

    fn stored(&self, uv: DVec2, beyond: i64, sharp: bool) -> [f64; 4] {
        if beyond == 2 && (uv.min_element() < 0.0 || uv.max_element() > 1.0) {
            return [0.0; 4];
        }
        let side = |k: i64, n: usize| -> usize {
            let n = n as i64;
            (match beyond {
                1 | 2 => k.clamp(0, n - 1),
                3 => {
                    let k = k.rem_euclid(2 * n);
                    k.min(2 * n - 1 - k)
                }
                _ => k.rem_euclid(n),
            }) as usize
        };
        let get = |x: i64, y: i64| {
            let (x, y) = (side(x, self.wide), side(y, self.high));
            let [r, g, b, a] = self.all[(self.high - 1 - y) * self.wide + x].map(f64::from);
            match self.mode {
                0 if !self.data => [r * a, g * a, b * a, a],
                3 => [r, g, b, 1.0],
                _ => [r, g, b, a],
            }
        };
        let q = uv * DVec2::new(self.wide as f64, self.high as f64);
        if sharp {
            return get(q.x.floor() as i64, q.y.floor() as i64);
        }
        let q = q - 0.5;
        let (low, f) = (q.floor(), q - q.floor());
        let (x, y) = (low.x as i64, low.y as i64);
        let mut sum = [0.0; 4];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let share =
                (if dx == 1 { f.x } else { 1.0 - f.x }) * (if dy == 1 { f.y } else { 1.0 - f.y });
            for (s, v) in sum.iter_mut().zip(get(x + dx, y + dy)) {
                *s += v * share;
            }
        }
        sum
    }
}

/// What the nodes need to know of what is around them.
pub trait Around3 {
    /// The colours of a picture.
    fn pixels(&mut self, image: &str, at: &At) -> Option<Arc<Pixels>>;
    /// Where an object is in the world.
    fn seen(&self, of: &At) -> DMat4;
}

/// What a node is given by others that are worked out elsewhere.
#[derive(Clone, Copy)]
pub enum Given {
    Is(DVec3),
    /// One of a list that is another for each place.
    Column(usize),
}

/// Nothing is around.
struct Nothing;

impl Around3 for Nothing {
    fn pixels(&mut self, _: &str, _: &At) -> Option<Arc<Pixels>> {
        None
    }

    fn seen(&self, _: &At) -> DMat4 {
        DMat4::IDENTITY
    }
}

/// One node by itself: its program, the step that is its answer, and notes.
pub fn alone<'a>(
    t: &Tree<'a>,
    node: &At<'a>,
    out: &At<'a>,
    given: HashMap<usize, Given>,
) -> (Program, usize, BTreeSet<String>) {
    let mut nothing = Nothing;
    let mut w = Weaver::new(&mut nothing, DMat4::IDENTITY, node.version());
    w.known = given;
    let step = w.make(t, &Vec::new(), node, out, 0);
    (w.program, step, w.notes)
}

/// A colour told as red, green and blue (0), as hue, saturation and value (1) or as hue,
/// saturation and lightness (2).
pub fn color_from(how: i64, v: DVec3) -> DVec3 {
    match how {
        1 => from_hsv(v),
        2 => from_hsl(v),
        _ => v,
    }
}

pub fn color_to(how: i64, v: DVec3) -> DVec3 {
    match how {
        1 => to_hsv(v),
        2 => to_hsl(v),
        _ => v,
    }
}

pub struct Weaver<'a, 'w> {
    pub program: Program,
    pub notes: BTreeSet<String>,
    pub around: &'w mut dyn Around3,
    /// Of the object it is on.
    pub world: DMat4,
    /// Of the Blender that made the file: 402 for 4.2.
    pub version: u32,
    /// Width or height of the largest picture used.
    pub largest: usize,
    done: HashMap<(usize, Vec<usize>), usize>,
    /// What arrives at these sockets, whatever they are linked to.
    known: HashMap<usize, Given>,
    marker: std::marker::PhantomData<&'a ()>,
}

fn level(c: DVec3) -> f64 {
    c.dot(DVec3::new(0.2126, 0.7152, 0.0722))
}

fn four(v: DVec3, w: f64) -> [f64; 4] {
    [v.x, v.y, v.z, w]
}

fn over(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        0.0
    } else {
        a / b
    }
}

fn soft(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn wrap(v: f64, high: f64, low: f64) -> f64 {
    let wide = high - low;
    if wide == 0.0 {
        low
    } else {
        v - wide * ((v - low) / wide).floor()
    }
}

fn none_of(w: &mut Weaver) -> usize {
    w.is(0.0)
}

/// Numbers as the node "Math" numbers them.
pub fn math(op: i64, a: f64, b: f64, c: f64) -> f64 {
    let less = |a: f64, b: f64| {
        if c == 0.0 {
            return a.min(b);
        }
        let h = (c - (a - b).abs()).max(0.0) / c;
        a.min(b) - h * h * h * c / 6.0
    };
    match op {
        0 => a + b,
        1 => a - b,
        2 => a * b,
        3 => over(a, b),
        4 => a.sin(),
        5 => a.cos(),
        6 => a.tan(),
        7 if a.abs() <= 1.0 => a.asin(),
        8 if a.abs() <= 1.0 => a.acos(),
        7 | 8 => 0.0,
        9 => a.atan(),
        10 if a >= 0.0 || b == b.trunc() => a.powf(b),
        11 if a > 0.0 && b > 0.0 => over(a.ln(), b.ln()),
        10 | 11 => 0.0,
        12 => a.min(b),
        13 => a.max(b),
        14 => (a + 0.5).floor(),
        15 => f64::from(u8::from(a < b)),
        16 => f64::from(u8::from(a > b)),
        17 if b != 0.0 => a % b,
        17 => 0.0,
        18 => a.abs(),
        19 => a.atan2(b),
        20 => a.floor(),
        21 => a.ceil(),
        22 => a - a.floor(),
        23 => a.max(0.0).sqrt(),
        24 if a > 0.0 => 1.0 / a.sqrt(),
        24 => 0.0,
        25 if a == 0.0 => 0.0,
        25 => a.signum(),
        26 => a.exp(),
        27 => a.to_radians(),
        28 => a.to_degrees(),
        29 => a.sinh(),
        30 => a.cosh(),
        31 => a.tanh(),
        32 => a.trunc(),
        33 => over(a, b).floor() * b,
        34 => wrap(a, b, c),
        35 => f64::from(u8::from((a - b).abs() <= c.max(1e-5))),
        36 => a * b + c,
        37 if b == 0.0 => 0.0,
        37 => {
            let f = (a - b) / (b * 2.0);
            ((f - f.floor()) * b * 2.0 - b).abs()
        }
        38 => less(a, b),
        39 => -less(-a, -b),
        40 if b != 0.0 => a - (a / b).floor() * b,
        40 => 0.0,
        _ => a,
    }
}

fn vectors(op: i64, a: DVec3, b: DVec3, c: DVec3, by: f64) -> DVec3 {
    let each = |f: &dyn Fn(f64, f64, f64) -> f64| {
        DVec3::new(f(a.x, b.x, c.x), f(a.y, b.y, c.y), f(a.z, b.z, c.z))
    };
    match op {
        0 => a + b,
        1 => a - b,
        2 => a * b,
        3 => each(&|a, b, _| over(a, b)),
        4 => a.cross(b),
        5 => b * over(a.dot(b), b.dot(b)),
        6 => {
            let n = b.normalize_or_zero();
            a - 2.0 * n.dot(a) * n
        }
        7 => DVec3::splat(a.dot(b)),
        8 => DVec3::splat(a.distance(b)),
        9 => DVec3::splat(a.length()),
        10 => a * by,
        11 => a.normalize_or_zero(),
        12 => each(&|a, b, _| over(a, b).floor() * b),
        13 => a.floor(),
        14 => a.ceil(),
        15 => each(&|a, b, _| math(17, a, b, 0.0)),
        16 => a - a.floor(),
        17 => a.abs(),
        18 => a.min(b),
        19 => a.max(b),
        20 => each(&|a, b, c| wrap(a, b, c)),
        21 => each(&|a, _, _| a.sin()),
        22 => each(&|a, _, _| a.cos()),
        23 => each(&|a, _, _| a.tan()),
        25 if c.dot(b) >= 0.0 => -a,
        26 => a * b + c,
        27 => each(&|a, b, _| math(10, a, b, 0.0)),
        28 => each(&|a, _, _| math(25, a, 0.0, 0.0)),
        29 => each(&|a, _, _| (a + 0.5).floor()),
        _ => a,
    }
}

fn to_hsv(c: DVec3) -> DVec3 {
    let (high, low) = (c.max_element(), c.min_element());
    let wide = high - low;
    if wide == 0.0 {
        return DVec3::new(0.0, 0.0, high);
    }
    let h = if high == c.x {
        (c.y - c.z) / wide
    } else if high == c.y {
        2.0 + (c.z - c.x) / wide
    } else {
        4.0 + (c.x - c.y) / wide
    };
    DVec3::new((h / 6.0).rem_euclid(1.0), over(wide, high), high)
}

/// The full colour of a hue.
fn hue(h: f64) -> DVec3 {
    let h = h.rem_euclid(1.0) * 6.0;
    DVec3::new(
        (h - 3.0).abs() - 1.0,
        2.0 - (h - 2.0).abs(),
        2.0 - (h - 4.0).abs(),
    )
    .clamp(DVec3::ZERO, DVec3::ONE)
}

fn from_hsv(c: DVec3) -> DVec3 {
    ((hue(c.x) - 1.0) * c.y + 1.0) * c.z
}

fn to_hsl(c: DVec3) -> DVec3 {
    let (high, low) = (c.max_element().min(1.0), c.min_element());
    let l = ((high + low) / 2.0).min(1.0);
    let s = if high == low {
        0.0
    } else if l > 0.5 {
        (high - low) / (2.0 - high - low)
    } else {
        (high - low) / (high + low)
    };
    DVec3::new(to_hsv(c).x, s, l)
}

fn from_hsl(c: DVec3) -> DVec3 {
    (hue(c.x) - 0.5) * (1.0 - (2.0 * c.z - 1.0).abs()) * c.y + c.z
}

/// Two colours, as the node "Mix Color" numbers its ways.
fn blend(how: i64, by: f64, a: DVec3, b: DVec3) -> DVec3 {
    let each = |f: &dyn Fn(f64, f64) -> f64| DVec3::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z));
    let to = |c: DVec3| a + (c - a) * by;
    let rest = 1.0 - by;
    match how {
        1 => a + b * by,
        2 => to(a * b),
        3 => a - b * by,
        4 => to(1.0 - (1.0 - a) * (1.0 - b)),
        5 => each(&|a, b| if b == 0.0 { a } else { a + (a / b - a) * by }),
        6 => to((a - b).abs()),
        7 => to(a.min(b)),
        8 => to(a.max(b)),
        9 => each(&|a, b| {
            if a < 0.5 {
                a * (rest + 2.0 * by * b)
            } else {
                1.0 - (rest + 2.0 * by * (1.0 - b)) * (1.0 - a)
            }
        }),
        10 => each(&|a, b| {
            let d = 1.0 - by * b;
            if a == 0.0 {
                0.0
            } else if d <= 0.0 {
                1.0
            } else {
                (a / d).min(1.0)
            }
        }),
        11 => each(&|a, b| {
            let d = rest + by * b;
            if d <= 0.0 {
                0.0
            } else {
                (1.0 - (1.0 - a) / d).clamp(0.0, 1.0)
            }
        }),
        12..=15 => {
            let (x, y) = (to_hsv(a), to_hsv(b));
            match how {
                12 if y.y != 0.0 => to(from_hsv(DVec3::new(y.x, x.y, x.z))),
                13 if x.y != 0.0 => from_hsv(DVec3::new(x.x, x.y + (y.y - x.y) * by, x.z)),
                14 => from_hsv(DVec3::new(x.x, x.y, x.z + (y.z - x.z) * by)),
                15 if y.y != 0.0 => to(from_hsv(DVec3::new(y.x, y.y, x.z))),
                _ => a,
            }
        }
        16 => {
            let screen = 1.0 - (1.0 - a) * (1.0 - b);
            to((1.0 - a) * b * a + a * screen)
        }
        17 => a + by * (2.0 * b - 1.0),
        18 => to(a + b - 2.0 * a * b),
        _ => to(b),
    }
}

/// A curve someone drew, as many values from 0 to 1.
struct Drawn {
    from: f64,
    to: f64,
    all: Vec<f64>,
}

impl Drawn {
    fn new(m: &At) -> Option<Drawn> {
        let n = m.n("totpoint").clamp(0, 256) as usize;
        let p: Vec<(DVec2, i64)> = m
            .many("curve", "CurveMapPoint", n)
            .iter()
            .map(|p| (DVec2::new(p.f("x"), p.f("y")), p.n("flag")))
            .collect();
        let (first, last) = (p.first()?.0, p.last()?.0);
        // Handles lie along the line between the neighbours, a good third of the way.
        let way = |i: usize, next: bool| -> DVec2 {
            let here = p[i].0;
            let before = i.checked_sub(1).map(|k| p[k].0);
            let after = p.get(i + 1).map(|k| k.0);
            let (b, a) = match (before, after) {
                (Some(b), Some(a)) => (here - b, a - here),
                (Some(b), None) => (here - b, here - b),
                (None, Some(a)) => (a - here, a - here),
                _ => return DVec2::ZERO,
            };
            // 2: a corner. 8: the ends stay level, others keep between their neighbours.
            if p[i].1 & 2 != 0 {
                return if next { a / 3.0 } else { -b / 3.0 };
            }
            let along = (a.normalize_or_zero() + b.normalize_or_zero()).normalize_or_zero();
            let h = if next {
                along * a.length()
            } else {
                -along * b.length()
            };
            h / 2.5614
        };
        let mut all = Vec::with_capacity(1025);
        let mut i = 0;
        for k in 0..=1024 {
            let x = first.x + (last.x - first.x) * f64::from(k) / 1024.0;
            while i + 2 < p.len() && p[i + 1].0.x < x {
                i += 1;
            }
            let Some(next) = p.get(i + 1) else {
                all.push(first.y);
                continue;
            };
            let (a, d) = (p[i].0, next.0);
            let (mut b, mut c) = (a + way(i, true), d + way(i + 1, false));
            // At the ends they aim at the next handle.
            let aim = |from: DVec2, h: DVec2, at: DVec2| {
                from + (at - from).normalize_or_zero() * h.length()
            };
            let corner = |i: usize| p[i].1 & 2 != 0;
            let (was_b, was_c) = (b, c);
            if i == 0 && p.len() > 2 && !corner(0) {
                b = aim(a, was_b - a, was_c);
            }
            if i + 2 == p.len() && p.len() > 2 && !corner(i + 1) {
                c = aim(d, was_c - d, was_b);
            }
            // No handle may reach back.
            b.x = b.x.clamp(a.x, d.x);
            c.x = c.x.clamp(a.x, d.x);
            let at = |t: f64| {
                let s = 1.0 - t;
                a * s * s * s + 3.0 * b * s * s * t + 3.0 * c * s * t * t + d * t * t * t
            };
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..30 {
                let mid = (low + high) / 2.0;
                if at(mid).x < x {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            all.push(at(low).y);
        }
        Some(Drawn {
            from: first.x,
            to: last.x,
            all,
        })
    }

    fn at(&self, x: f64) -> f64 {
        let n = self.all.len() - 1;
        let u = (over(x - self.from, self.to - self.from)).clamp(0.0, 1.0) * n as f64;
        let i = (u as usize).min(n.saturating_sub(1));
        let (a, b) = (self.all[i], self.all[(i + 1).min(n)]);
        a + (b - a) * (u - i as f64)
    }
}

/// Stops of colour; the fourth number is how solid they are.
struct Ramp {
    stops: Vec<(f64, [f64; 4])>,
    how: i64,
}

impl Ramp {
    fn new(band: &At) -> Option<Ramp> {
        let n = band.n("tot").clamp(1, 32) as usize;
        let one = |s: &At| (s.f("pos"), [s.f("r"), s.f("g"), s.f("b"), s.f("a")]);
        Some(Ramp {
            stops: band.sub("data")?.next_to(n).iter().map(one).collect(),
            how: band.n("ipotype"),
        })
    }

    fn at(&self, x: f64) -> [f64; 4] {
        let s = &self.stops;
        let x = x.clamp(0.0, 1.0);
        let i = s.iter().position(|s| s.0 > x).unwrap_or(s.len());
        if i == 0 && self.how < 2 || i == 0 && self.how == 4 {
            return s[0].1;
        }
        if i == s.len() && (self.how < 2 || self.how == 4) {
            return s[i - 1].1;
        }
        // Before the first and after the last there is that colour once more.
        let get = |k: isize| {
            let c = s[k.clamp(0, s.len() as isize - 1) as usize];
            let edge = if k < 0 { 0.0 } else { 1.0 };
            let inside = (0..s.len() as isize).contains(&k);
            (if inside { c.0 } else { edge }, c.1)
        };
        let k = i as isize;
        let (a, b) = (get(k - 1), get(k));
        let u = over(x - a.0, b.0 - a.0).clamp(0.0, 1.0);
        let share = match self.how {
            1 => {
                let t = soft(u);
                [0.0, 1.0 - t, t, 0.0]
            }
            2 => {
                let (t, v) = (u, 1.0 - u);
                [
                    v * v * v / 6.0,
                    (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
                    (3.0 * v * v * v - 6.0 * v * v + 4.0) / 6.0,
                    t * t * t / 6.0,
                ]
            }
            3 => {
                let (t, f) = (u, 0.71);
                let (t2, t3) = (t * t, t * t * t);
                [
                    -f * t3 + 2.0 * f * t2 - f * t,
                    (2.0 - f) * t3 + (f - 3.0) * t2 + 1.0,
                    (f - 2.0) * t3 + (3.0 - 2.0 * f) * t2 + f * t,
                    f * t3 - f * t2,
                ]
            }
            4 => [0.0, 1.0, 0.0, 0.0],
            _ => [0.0, 1.0 - u, u, 0.0],
        };
        let all = [get(k - 2), a, b, get(k + 1)];
        [0, 1, 2, 3].map(|c| {
            let sum: f64 = all.iter().zip(share).map(|(s, w)| s.1[c] * w).sum();
            sum.clamp(0.0, 1.0)
        })
    }
}

impl<'a, 'w> Weaver<'a, 'w> {
    pub fn new(around: &'w mut dyn Around3, world: DMat4, version: u32) -> Self {
        Weaver {
            program: Program::default(),
            notes: BTreeSet::new(),
            around,
            world,
            version,
            largest: 0,
            done: HashMap::new(),
            known: HashMap::new(),
            marker: std::marker::PhantomData,
        }
    }

    fn note(&mut self, s: impl Into<String>) {
        self.notes.insert(s.into());
    }

    fn push(&mut self, s: Step) -> usize {
        self.program.steps.push(s);
        self.program.steps.len() - 1
    }

    fn is(&mut self, v: f64) -> usize {
        self.push(Step::Is(DVec3::splat(v)))
    }

    fn spot(&mut self, f: impl Fn(&Spot) -> DVec3 + Send + Sync + 'static) -> usize {
        self.push(Step::Spot(Box::new(f)))
    }

    /// What is always the same is worked out at once.
    fn calc<const N: usize>(
        &mut self,
        of: [usize; N],
        f: impl Fn(&[DVec3]) -> DVec3 + Send + Sync + 'static,
    ) -> usize {
        let known: Option<Vec<DVec3>> = of.iter().map(|i| self.program.always(*i)).collect();
        match known {
            Some(v) => {
                let v = f(&v);
                self.push(Step::Is(if v.is_finite() { v } else { DVec3::ZERO }))
            }
            None => self.push(Step::Calc(of.to_vec(), Box::new(f))),
        }
    }

    /// What arrives at a socket, turned into what the socket is for.
    fn wire(&mut self, t: &Tree<'a>, around: &Around<'a>, sock: &At<'a>, deep: usize) -> usize {
        match self.known.get(&sock.id()) {
            Some(Given::Is(v)) => return self.push(Step::Is(*v)),
            Some(Given::Column(i)) => return self.push(Step::Given(*i)),
            None => {}
        }
        let Some((node, out)) = t.links.get(&sock.id()).filter(|_| deep < DEEP) else {
            let [x, y, z, _] = plain(sock);
            return self.push(Step::Is(DVec3::new(x, y, z)));
        };
        let got = self.out(t, around, node, out, deep + 1);
        // 0 number, 1 vector, 2 colour.
        match (out.n("type"), sock.n("type")) {
            (2, 0) => self.calc([got], |v| DVec3::splat(level(v[0]))),
            (1, 0) => self.calc([got], |v| DVec3::splat(v[0].element_sum() / 3.0)),
            _ => got,
        }
    }

    fn given(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        node: &At<'a>,
        names: &[&str],
        otherwise: f64,
        deep: usize,
    ) -> usize {
        match input(node, names) {
            Some(s) => self.wire(t, around, &s, deep),
            None => self.is(otherwise),
        }
    }

    fn out(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        node: &At<'a>,
        out: &At<'a>,
        deep: usize,
    ) -> usize {
        let key = (out.id(), around.iter().map(|a| a.1.id()).collect());
        if let Some(i) = self.done.get(&key) {
            return *i;
        }
        let made = self.make(t, around, node, out, deep);
        self.done.insert(key, made);
        made
    }

    fn make(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        node: &At<'a>,
        out: &At<'a>,
        deep: usize,
    ) -> usize {
        let kind = node.s("idname");
        let which = out.s("identifier");
        let inputs = node.list("inputs");
        // Switched off: the first input that fits goes through.
        if node.n("flag") & 512 != 0 || kind == "NodeReroute" {
            let same = inputs.iter().find(|s| s.n("type") == out.n("type"));
            return match same.or(inputs.first()) {
                Some(s) => self.wire(t, around, s, deep),
                None => self.is(0.0),
            };
        }
        macro_rules! get {
            ($name:expr) => {
                self.given(t, around, node, &[$name], 0.0, deep)
            };
            ($name:expr, $otherwise:expr) => {
                self.given(t, around, node, &[$name], $otherwise, deep)
            };
        }
        let known: HashSet<usize> = self.known.keys().copied().collect();
        let linked = |n: &str| {
            let there = |s: &At| t.links.contains_key(&s.id()) || known.contains(&s.id());
            input(node, &[n]).filter(there)
        };
        let store = node.go("storage");
        let set = |n: &str| store.as_ref().map_or(0, |s| s.n(n));
        let splat = DVec3::splat;
        // Where patterns are when nothing says so.
        macro_rules! place {
            () => {
                match linked("Vector") {
                    Some(s) => self.wire(t, around, &s, deep),
                    None => self.spot(|s| s.within),
                }
            };
        }
        match &*kind {
            "ShaderNodeRGB" | "ShaderNodeValue" | "FunctionNodeInputVector" => {
                let [x, y, z, _] = plain(out);
                self.push(Step::Is(DVec3::new(x, y, z)))
            }
            "ShaderNodeGroup" => match super::material::inside(t, around, node, out) {
                Some((tree, around, sock)) => self.wire(&tree, &around, &sock, deep),
                None => self.is(0.5),
            },
            "NodeGroupInput" => match outside(around, out) {
                Some((tree, around, sock)) => self.wire(&tree, &around, &sock, deep),
                None => self.is(0.5),
            },
            "ShaderNodeTexCoord" => {
                match &*which {
                    "Generated" => self.spot(|s| s.within),
                    "UV" => self.spot(|s| s.uv.extend(0.0)),
                    "Normal" => self.spot(|s| s.n),
                    "Object" => match node.go("id") {
                        None => self.spot(|s| s.p),
                        Some(o) => {
                            let m = self.around.seen(&o).inverse() * self.world;
                            self.spot(move |s| m.transform_point3(s.p))
                        }
                    },
                    _ => {
                        self.note("what depends on where one looks from was read as it lies on the object");
                        self.spot(|s| s.p)
                    }
                }
            }
            "ShaderNodeUVMap" => self.spot(|s| s.uv.extend(0.0)),
            "ShaderNodeNewGeometry" => {
                let m = self.world;
                match &*which {
                    "Position" => self.spot(move |s| m.transform_point3(s.p)),
                    "Normal" | "True Normal" | "Incoming" => {
                        let m = m.inverse().transpose();
                        self.spot(move |s| m.transform_vector3(s.n).normalize_or_zero())
                    }
                    "Backfacing" => self.is(0.0),
                    _ => {
                        self.note(format!(
                            "'{}' of the geometry was read as a half",
                            out.s("name")
                        ));
                        self.is(0.5)
                    }
                }
            }
            "ShaderNodeHairInfo" => {
                let of = |f: fn(DVec3) -> f64| move |s: &Spot| DVec3::splat(s.hair.map_or(0.0, f));
                match &*which {
                    "Is Strand" => self.spot(of(|_| 1.0)),
                    "Intercept" => self.spot(of(|h| h.x)),
                    "Length" => self.spot(of(|h| h.y)),
                    "Random" => self.spot(of(|h| h.z)),
                    "Tangent Normal" => self.spot(|s| s.n),
                    _ => self.is(0.0),
                }
            }
            "ShaderNodeObjectInfo" => match &*which {
                "Location" => {
                    let at = self.world.w_axis.truncate();
                    self.push(Step::Is(at))
                }
                "Color" | "Alpha" => self.is(1.0),
                "Object Index" | "Material Index" => self.is(0.0),
                _ => {
                    self.note("a number by chance for each object was read as a half");
                    self.is(0.5)
                }
            },
            "ShaderNodeVertexColor" | "ShaderNodeAttribute" => match &*which {
                "Alpha" => self.is(1.0),
                "Fac" => self.spot(|s| DVec3::splat(s.color.element_sum() / 3.0)),
                _ => self.spot(|s| s.color),
            },
            "ShaderNodeFresnel" => {
                let n = get!("IOR", 1.45);
                self.note("what depends on the angle of view was read as seen from the front");
                self.calc([n], move |v| {
                    splat(((v[0].x - 1.0) / (v[0].x + 1.0)).powi(2))
                })
            }
            "ShaderNodeLayerWeight" => {
                let by = get!("Blend", 0.5);
                self.note("what depends on the angle of view was read as seen from the front");
                let front = which == "Fresnel";
                self.calc([by], move |v| {
                    let n = 1.0 / (1.0 - v[0].x).max(1e-5);
                    splat(if front {
                        ((n - 1.0) / (n + 1.0)).powi(2)
                    } else {
                        0.0
                    })
                })
            }
            "ShaderNodeMapping" => {
                let p = match linked("Vector") {
                    Some(s) => self.wire(t, around, &s, deep),
                    None => get!("Vector"),
                };
                let old = |n: &str, d: f64| {
                    let s = store.as_ref().filter(|s| s.has("loc"));
                    s.map_or([d; 3], |s| s.v::<3>(n))
                };
                let part = |s: &mut Self, n: &str, was: &str, d: f64| match input(node, &[n]) {
                    Some(k) => s.wire(t, around, &k, deep),
                    // Before 2.81 they were not sockets.
                    None => s.push(Step::Is(DVec3::from_array(old(was, d)))),
                };
                let shift = part(self, "Location", "loc", 0.0);
                let turn = part(self, "Rotation", "rot", 0.0);
                let scale = part(self, "Scale", "size", 1.0);
                let how = node.n("custom1");
                self.calc([p, shift, turn, scale], move |v| {
                    let q = glam::DQuat::from_euler(EulerRot::ZYX, v[2].z, v[2].y, v[2].x);
                    let small = DVec3::new(over(1.0, v[3].x), over(1.0, v[3].y), over(1.0, v[3].z));
                    match how {
                        1 => q.inverse() * (v[0] - v[1]) * small,
                        2 => q * (v[0] * v[3]),
                        3 => (q * (v[0] * small)).normalize_or_zero(),
                        _ => q * (v[0] * v[3]) + v[1],
                    }
                })
            }
            "ShaderNodeVectorRotate" => {
                let (p, mid) = (get!("Vector"), get!("Center"));
                let (axis, angle, turn) = (get!("Axis"), get!("Angle"), get!("Rotation"));
                let (how, back) = (node.n("custom1"), node.n("custom2") != 0);
                self.calc([p, mid, axis, angle, turn], move |v| {
                    use glam::DQuat as Q;
                    let a = v[3].x;
                    let q = match how {
                        1 => Q::from_rotation_x(a),
                        2 => Q::from_rotation_y(a),
                        3 => Q::from_rotation_z(a),
                        4 => Q::from_euler(EulerRot::ZYX, v[4].z, v[4].y, v[4].x),
                        _ => match v[2].try_normalize() {
                            Some(n) => Q::from_axis_angle(n, a),
                            None => return v[0],
                        },
                    };
                    (if back { q.inverse() } else { q }) * (v[0] - v[1]) + v[1]
                })
            }
            "ShaderNodeTexImage" => self.picture(t, around, node, out, deep),
            "ShaderNodeTexNoise" | "ShaderNodeTexMusgrave" => {
                let p = place!();
                let old = kind == "ShaderNodeTexMusgrave";
                let n = set("dimensions").clamp(1, 4) as usize;
                let (w, scale) = (get!("W"), get!("Scale", 5.0));
                let (detail, finer) = (get!("Detail", 2.0), get!("Lacunarity", 2.0));
                let rough = get!(if old { "Dimension" } else { "Roughness" }, 0.5);
                let (offset, gain, bent) = (get!("Offset"), get!("Gain", 1.0), get!("Distortion"));
                let sum = !old && set("type") == 1
                    // The other kinds came in 4.1, until then they had a node of their own.
                    || !old && self.version < 401;
                let kind = if old {
                    set("musgrave_type")
                } else if sum {
                    1
                } else {
                    set("type")
                };
                let normal = !old
                    && store
                        .as_ref()
                        .is_none_or(|s| !s.has("normalize") || s.n("normalize") != 0);
                let color = which == "Color";
                let all = [p, w, scale, detail, finer, rough, offset, gain, bent];
                self.calc(all, move |v| {
                    let mut l = Layers {
                        kind,
                        detail: v[3].x.clamp(0.0, 15.0),
                        rough: v[5].x.max(0.0),
                        finer: v[4].x,
                        offset: v[6].x,
                        gain: v[7].x,
                        normal,
                    };
                    if old {
                        // The first layer counted there, and loudness came from the spacing.
                        l.rough = l.finer.max(1e-5).powf(-v[5].x.max(1e-5));
                        l.detail = (l.detail - 1.0).max(0.0);
                    }
                    let q = v[0] * v[2].x;
                    let w = v[1].x * v[2].x;
                    let mut q = if n == 1 {
                        [w, 0.0, 0.0, 0.0]
                    } else {
                        four(q, w)
                    };
                    if v[8].x != 0.0 {
                        let was = q;
                        for (k, c) in q.iter_mut().enumerate().take(n) {
                            *c += chaos::wavy(&chaos::away(&was, n, k as f64), n) * v[8].x;
                        }
                    }
                    let one = |q: &[f64; 4]| chaos::layers(q, n, &l);
                    let first = one(&q);
                    if !color {
                        return splat(first);
                    }
                    let more = |k: usize| one(&chaos::away(&q, n, (n + k) as f64));
                    DVec3::new(first, more(0), more(1))
                })
            }
            "ShaderNodeTexVoronoi" => {
                let p = place!();
                let (w, scale) = (get!("W"), get!("Scale", 5.0));
                let (detail, rough) = (get!("Detail"), get!("Roughness", 0.5));
                let (finer, smooth) = (get!("Lacunarity", 2.0), get!("Smoothness", 1.0));
                let (power, random) = (get!("Exponent", 0.5), get!("Randomness", 1.0));
                let cells = Cells {
                    n: set("dimensions").clamp(1, 4) as usize,
                    what: set("feature"),
                    far: set("distance"),
                    detail: 0.0,
                    rough: 0.0,
                    finer: 0.0,
                    soft: 0.0,
                    power: 0.0,
                    random: 0.0,
                    normal: set("normalize") != 0,
                    new: self.version >= 500,
                };
                let all = [p, w, scale, detail, rough, finer, smooth, power, random];
                self.calc(all, move |v| {
                    let c = Cells {
                        detail: v[3].x.clamp(0.0, 15.0),
                        rough: v[4].x.clamp(0.0, 1.0),
                        finer: v[5].x,
                        soft: (v[6].x / 2.0).clamp(0.0, 0.5),
                        power: v[7].x,
                        random: v[8].x.clamp(0.0, 1.0),
                        ..cells
                    };
                    let (q, w) = (v[0] * v[2].x, v[1].x * v[2].x);
                    let q = if c.n == 1 {
                        [w, 0.0, 0.0, 0.0]
                    } else {
                        four(q, w)
                    };
                    let got = c.at(&q);
                    let at = got.at.map(|a| over(a, v[2].x));
                    match &*which {
                        "Color" => DVec3::from_array(got.color),
                        "Position" => {
                            let on = |k: usize| if k < c.n { at[k] } else { 0.0 };
                            DVec3::new(on(0), on(1), on(2))
                        }
                        "W" => splat(if c.n == 1 { at[0] } else { at[3] }),
                        _ => splat(got.far),
                    }
                })
            }
            "ShaderNodeTexWave" => {
                let p = place!();
                let (scale, bent) = (get!("Scale", 5.0), get!("Distortion"));
                let (detail, size) = (get!("Detail", 2.0), get!("Detail Scale", 1.0));
                let (rough, phase) = (get!("Detail Roughness", 0.5), get!("Phase Offset"));
                let (rings, form) = (set("wave_type") == 1, set("wave_profile"));
                let way = set(if rings {
                    "rings_direction"
                } else {
                    "bands_direction"
                });
                self.calc([p, scale, bent, detail, size, rough, phase], move |v| {
                    let q = (v[0] * v[1].x + 0.000_001) * 0.999_999;
                    let mut n = match (rings, way) {
                        (false, 0..=2) => q[way as usize] * 20.0,
                        (false, _) => q.element_sum() * 10.0,
                        (true, 0..=2) => {
                            let mut q = q;
                            q[way as usize] = 0.0;
                            q.length() * 20.0
                        }
                        _ => q.length() * 20.0,
                    } + v[6].x;
                    if v[2].x != 0.0 {
                        let l = Layers {
                            kind: 1,
                            detail: v[3].x.clamp(0.0, 15.0),
                            rough: v[5].x.max(0.0),
                            finer: 2.0,
                            offset: 0.0,
                            gain: 0.0,
                            normal: true,
                        };
                        let k = chaos::layers(&four(q * v[4].x, 0.0), 3, &l);
                        n += v[2].x * (k * 2.0 - 1.0);
                    }
                    let round = n / std::f64::consts::TAU;
                    splat(match form {
                        1 => round - round.floor(),
                        2 => (round - (round + 0.5).floor()).abs() * 2.0,
                        _ => 0.5 + 0.5 * (n - std::f64::consts::FRAC_PI_2).sin(),
                    })
                })
            }
            "ShaderNodeTexGradient" => {
                let p = place!();
                let form = set("gradient_type");
                self.calc([p], move |v| {
                    let q = v[0];
                    let r = (0.999_999 - q.length()).max(0.0);
                    let f = match form {
                        1 => q.x.max(0.0).powi(2),
                        2 => soft(q.x),
                        3 => (q.x + q.y) / 2.0,
                        4 => q.y.atan2(q.x) / std::f64::consts::TAU + 0.5,
                        5 => r * r,
                        6 => r,
                        _ => q.x,
                    };
                    splat(f.clamp(0.0, 1.0))
                })
            }
            "ShaderNodeTexChecker" => {
                let p = place!();
                let (a, b, scale) = (get!("Color1", 0.8), get!("Color2", 0.2), get!("Scale", 5.0));
                let color = which == "Color";
                self.calc([p, a, b, scale], move |v| {
                    let q = ((v[0] * v[3].x + 0.000_001) * 0.999_999).floor();
                    let first = q.element_sum().rem_euclid(2.0) != 0.0;
                    match (color, first) {
                        (true, true) => v[1],
                        (true, false) => v[2],
                        _ => splat(f64::from(u8::from(first))),
                    }
                })
            }
            "ShaderNodeTexBrick" => {
                let p = place!();
                let all = [
                    p,
                    get!("Color1", 0.8),
                    get!("Color2", 0.2),
                    get!("Mortar"),
                    get!("Scale", 5.0),
                    get!("Mortar Size", 0.02),
                    get!("Mortar Smooth"),
                    get!("Bias"),
                    get!("Brick Width", 0.5),
                    get!("Row Height", 0.25),
                ];
                let (every, squashed) = (set("offset_freq"), set("squash_freq"));
                let get = |n: &str| store.as_ref().map_or(0.0, |s| s.f(n));
                let (off, squash) = (get("offset"), get("squash"));
                let color = which == "Color";
                self.calc(all, move |v| {
                    let q = v[0] * v[4].x;
                    let (mut wide, high) = (v[8].x, v[9].x);
                    let row = over(q.y, high).floor();
                    let mut shift = 0.0;
                    if every != 0 && squashed != 0 {
                        if row as i64 % squashed == 0 {
                            wide *= squash;
                        }
                        if row as i64 % every == 0 {
                            shift = wide * off;
                        }
                    }
                    let number = over(q.x + shift, wide).floor();
                    let (x, y) = (q.x + shift - wide * number, q.y - high * row);
                    let tint = chaos::brick(row as i64, number as i64) + v[7].x;
                    let near = x.min(y).min(wide - x).min(high - y);
                    let (joint, smooth) = (v[5].x, v[6].x);
                    let share = if near >= joint {
                        0.0
                    } else if smooth == 0.0 {
                        1.0
                    } else {
                        soft((1.0 - near / joint) / smooth)
                    };
                    if !color {
                        return splat(share);
                    }
                    let brick = v[1] + (v[2] - v[1]) * tint.clamp(0.0, 1.0);
                    brick + (v[3] - brick) * share
                })
            }
            "ShaderNodeTexWhiteNoise" => {
                let (p, w) = (get!("Vector"), get!("W"));
                let n = node.n("custom1").clamp(1, 4) as usize;
                let color = which == "Color";
                self.calc([p, w], move |v| {
                    let c = Cells {
                        n,
                        what: 0,
                        far: 0,
                        detail: 0.0,
                        rough: 0.0,
                        finer: 0.0,
                        soft: 0.0,
                        power: 0.0,
                        random: 1.0,
                        normal: false,
                        new: false,
                    };
                    let q = if n == 1 {
                        [v[1].x, 0.0, 0.0, 0.0]
                    } else {
                        four(v[0], v[1].x)
                    };
                    let got = c.chance(&q);
                    if color {
                        DVec3::from_array(got)
                    } else {
                        splat(got[0])
                    }
                })
            }
            "ShaderNodeMath" => {
                let v: Vec<usize> = inputs
                    .iter()
                    .take(3)
                    .map(|s| self.wire(t, around, s, deep))
                    .collect();
                let none = self.is(0.0);
                let at = |i: usize| v.get(i).copied().unwrap_or(none);
                let (op, kept) = (node.n("custom1"), node.n("custom2") & 1 != 0);
                self.calc([at(0), at(1), at(2)], move |v| {
                    let r = math(op, v[0].x, v[1].x, v[2].x);
                    splat(if kept { r.clamp(0.0, 1.0) } else { r })
                })
            }
            "ShaderNodeVectorMath" => {
                let (a, b) = (get!("Vector"), get!("Vector_001"));
                let (c, by) = (get!("Vector_002"), get!("Scale", 1.0));
                let op = node.n("custom1");
                self.calc([a, b, c, by], move |v| {
                    vectors(op, v[0], v[1], v[2], v[3].x)
                })
            }
            "ShaderNodeMix" | "ShaderNodeMixRGB" => {
                let new = store.as_ref().filter(|_| kind == "ShaderNodeMix");
                let each = new.is_some_and(|s| s.n("data_type") == 1 && s.n("factor_mode") == 1);
                let (how, names) = match new {
                    None => (node.n("custom1"), ["Fac", "Color1", "Color2"]),
                    Some(s) => match s.n("data_type") {
                        2 => (s.n("blend_type"), ["Factor_Float", "A_Color", "B_Color"]),
                        1 if each => (0, ["Factor_Vector", "A_Vector", "B_Vector"]),
                        1 => (0, ["Factor_Float", "A_Vector", "B_Vector"]),
                        _ => (0, ["Factor_Float", "A_Float", "B_Float"]),
                    },
                };
                let (by, a, b) = (get!(names[0], 0.5), get!(names[1]), get!(names[2]));
                let kept = new.is_none_or(|s| s.n("clamp_factor") != 0);
                let whole = match new {
                    None => node.n("custom2") & 2 != 0,
                    Some(s) => s.n("data_type") == 2 && s.n("clamp_result") != 0,
                };
                self.calc([by, a, b], move |v| {
                    let by = if kept {
                        v[0].clamp(DVec3::ZERO, DVec3::ONE)
                    } else {
                        v[0]
                    };
                    let c = if each {
                        v[1] + (v[2] - v[1]) * by
                    } else {
                        blend(how, by.x, v[1], v[2])
                    };
                    if whole {
                        c.clamp(DVec3::ZERO, DVec3::ONE)
                    } else {
                        c
                    }
                })
            }
            "ShaderNodeValToRGB" => {
                let x = get!("Fac", 0.5);
                let band = store.as_ref();
                let Some(r) = band.and_then(Ramp::new).filter(|r| !r.stops.is_empty()) else {
                    return self.is(0.5);
                };
                if band.is_some_and(|b| b.n("color_mode") != 0) {
                    self.note("a colour ramp that goes by hue was read as going straight");
                }
                let solid = which == "Alpha";
                self.calc([x], move |v| {
                    let [r, g, b, a] = r.at(v[0].x);
                    if solid {
                        splat(a)
                    } else {
                        DVec3::new(r, g, b)
                    }
                })
            }
            "ShaderNodeRGBCurve" | "ShaderNodeVectorCurve" | "ShaderNodeFloatCurve" => {
                let (by, c) = match &*kind {
                    "ShaderNodeRGBCurve" => (get!("Fac", 1.0), get!("Color")),
                    "ShaderNodeVectorCurve" => (get!("Fac", 1.0), get!("Vector")),
                    _ => (get!("Factor", 1.0), get!("Value")),
                };
                let maps = store
                    .as_ref()
                    .and_then(|s| s.sub("cm"))
                    .map(|c| c.next_to(4));
                let all: Vec<Option<Drawn>> = maps.iter().flatten().map(Drawn::new).collect();
                let one = kind == "ShaderNodeFloatCurve";
                let colors = kind == "ShaderNodeRGBCurve";
                self.calc([by, c], move |v| {
                    let on = |k: usize, x: f64| match all.get(k) {
                        Some(Some(d)) => d.at(x),
                        _ => x,
                    };
                    let mut r = v[1];
                    for k in 0..3 {
                        // The fourth curve is for all three, before their own.
                        r[k] = match (one, colors) {
                            (true, _) => on(0, r[k]),
                            (_, true) => on(k, on(3, r[k])),
                            _ => on(k, r[k]),
                        };
                    }
                    v[1] + (r - v[1]) * v[0].x
                })
            }
            "ShaderNodeMapRange" => {
                let wide = set("data_type") == 48;
                let (how, kept) = (set("interpolation_type"), set("clamp") != 0);
                let all = if wide {
                    [
                        get!("Vector"),
                        get!("From_Min_FLOAT3"),
                        get!("From_Max_FLOAT3", 1.0),
                        get!("To_Min_FLOAT3"),
                        get!("To_Max_FLOAT3", 1.0),
                        get!("Steps_FLOAT3", 4.0),
                    ]
                } else {
                    [
                        get!("Value"),
                        get!("From Min"),
                        get!("From Max", 1.0),
                        get!("To Min"),
                        get!("To Max", 1.0),
                        get!("Steps", 4.0),
                    ]
                };
                // Before 2.90 these were elsewhere.
                let kept = kept || store.is_none() && node.n("custom1") != 0;
                self.calc(all, move |v| {
                    let mut r = DVec3::ZERO;
                    for k in 0..3 {
                        let [x, a, b, c, d, n] = [0, 1, 2, 3, 4, 5].map(|i| v[i][k]);
                        if a == b {
                            continue;
                        }
                        let u = (x - a) / (b - a);
                        let u = match how {
                            1 => over((u * (n + 1.0)).floor(), n),
                            2 => soft(u),
                            3 => {
                                let t = u.clamp(0.0, 1.0);
                                t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
                            }
                            _ => u,
                        };
                        let y = c + u * (d - c);
                        r[k] = if kept && how < 2 {
                            y.clamp(c.min(d), c.max(d))
                        } else {
                            y
                        };
                    }
                    r
                })
            }
            "ShaderNodeClamp" => {
                let (x, a, b) = (get!("Value"), get!("Min"), get!("Max", 1.0));
                let either = node.n("custom1") == 1;
                self.calc([x, a, b], move |v| {
                    let (a, b) = (v[1].x, v[2].x);
                    let (a, b) = if either && a > b { (b, a) } else { (a, b) };
                    splat(v[0].x.max(a).min(b))
                })
            }
            "ShaderNodeGamma" => {
                let (c, by) = (get!("Color"), get!("Gamma", 1.0));
                self.calc([c, by], |v| {
                    let one = |c: f64| if c > 0.0 { c.powf(v[1].x) } else { c };
                    DVec3::new(one(v[0].x), one(v[0].y), one(v[0].z))
                })
            }
            "ShaderNodeBrightContrast" => {
                let (c, more, apart) = (get!("Color"), get!("Bright"), get!("Contrast"));
                self.calc([c, more, apart], |v| {
                    let (b, a) = (v[1].x, v[2].x);
                    (v[0] * (1.0 + a) + b - a * 0.5).max(DVec3::ZERO)
                })
            }
            "ShaderNodeHueSaturation" => {
                let (h, s) = (get!("Hue", 0.5), get!("Saturation", 1.0));
                let (b, by, c) = (get!("Value", 1.0), get!("Fac", 1.0), get!("Color"));
                self.calc([h, s, b, by, c], |v| {
                    let mut q = to_hsv(v[4]);
                    q.x = (q.x + v[0].x + 0.5).rem_euclid(1.0);
                    q.y = (q.y * v[1].x).clamp(0.0, 1.0);
                    q.z *= v[2].x;
                    (v[4] + (from_hsv(q) - v[4]) * v[3].x).max(DVec3::ZERO)
                })
            }
            "ShaderNodeInvert" => {
                let (by, c) = (get!("Fac", 1.0), get!("Color"));
                self.calc([by, c], |v| v[1] + (1.0 - 2.0 * v[1]) * v[0].x)
            }
            "ShaderNodeRGBToBW" => {
                let c = get!("Color");
                self.calc([c], move |v| splat(level(v[0])))
            }
            "ShaderNodeSeparateColor"
            | "ShaderNodeSeparateRGB"
            | "ShaderNodeSeparateHSV"
            | "ShaderNodeSeparateXYZ" => {
                let k = match &*which {
                    "Green" | "G" | "Y" | "S" => 1,
                    "Blue" | "B" | "Z" | "V" => 2,
                    _ => 0,
                };
                let how = if kind.ends_with("HSV") {
                    1
                } else {
                    set("mode")
                };
                let c = match inputs.first() {
                    Some(s) => self.wire(t, around, s, deep),
                    None => self.is(0.0),
                };
                self.calc([c], move |v| {
                    let c = match how {
                        1 => to_hsv(v[0]),
                        2 => to_hsl(v[0]),
                        _ => v[0],
                    };
                    splat(c[k])
                })
            }
            "ShaderNodeCombineColor"
            | "ShaderNodeCombineRGB"
            | "ShaderNodeCombineHSV"
            | "ShaderNodeCombineXYZ" => {
                let v: Vec<usize> = inputs
                    .iter()
                    .take(3)
                    .map(|s| self.wire(t, around, s, deep))
                    .collect();
                let none = self.is(0.0);
                let at = |i: usize| v.get(i).copied().unwrap_or(none);
                let how = if kind.ends_with("HSV") {
                    1
                } else {
                    set("mode")
                };
                self.calc([at(0), at(1), at(2)], move |v| {
                    let c = DVec3::new(v[0].x, v[1].x, v[2].x);
                    match how {
                        1 => from_hsv(c),
                        2 => from_hsl(c),
                        _ => c,
                    }
                })
            }
            "ShaderNodeBlackbody" => {
                let k = get!("Temperature", 5000.0);
                self.calc([k], |v| DVec3::from_array(super::material::heat(v[0].x)))
            }
            _ => {
                let what = match kind.starts_with("ShaderNodeTex") {
                    true => "the pattern",
                    false => "the node",
                };
                self.note(format!(
                    "{what} '{}' was read as one value; material.nodes makes patterns",
                    node.s("name")
                ));
                let [x, y, z, _] = plain(out);
                let own = DVec3::new(x, y, z);
                let own = if own == DVec3::ZERO { splat(0.5) } else { own };
                self.push(Step::Is(own))
            }
        }
    }

    fn picture(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        node: &At<'a>,
        out: &At<'a>,
        deep: usize,
    ) -> usize {
        let pixels = node.go("id").and_then(|i| {
            let space = i.sub("colorspace_settings").map(|s| s.s("name"));
            self.around.pixels(&space.unwrap_or_default(), &i)
        });
        let Some(pixels) = pixels else {
            return self.push(Step::Is(DVec3::new(1.0, 0.0, 1.0)));
        };
        self.largest = self.largest.max(pixels.wide).max(pixels.high);
        let store = node.go("storage");
        let set = |n: &str| store.as_ref().map_or(0, |s| s.n(n));
        let (flat, beyond, sharp) = (
            set("projection"),
            set("extension"),
            set("interpolation") == 1,
        );
        let wide = store.as_ref().map_or(0.0, |s| s.f("projection_blend"));
        let solid = out.s("identifier") == "Alpha";
        let both = t
            .links
            .values()
            .any(|(n, s)| n.id() == node.id() && s.s("identifier") == "Alpha");
        let linked = input(node, &["Vector"]).filter(|s| t.links.contains_key(&s.id()));
        let p = match linked {
            Some(s) => self.wire(t, around, &s, deep),
            None => self.spot(|s| s.uv.extend(0.0)),
        };
        let n = self.spot(|s| s.n);
        let seen = move |uv: DVec2| {
            let [r, g, b, a] = pixels.at(uv, beyond, sharp, both);
            if solid {
                DVec3::splat(a)
            } else {
                DVec3::new(r, g, b)
            }
        };
        match flat {
            1 => self.calc([p, n], move |v| {
                let (q, n) = (v[0], v[1]);
                let side = |k: usize| match k {
                    0 => DVec2::new(if n.x < 0.0 { 1.0 - q.y } else { q.y }, q.z),
                    1 => DVec2::new(if n.y > 0.0 { 1.0 - q.x } else { q.x }, q.z),
                    _ => DVec2::new(if n.z > 0.0 { 1.0 - q.y } else { q.y }, q.x),
                };
                let w = n.abs() / n.abs().element_sum().max(1e-9);
                let most = (0..3).max_by(|a, b| w[*a].total_cmp(&w[*b])).unwrap_or(0);
                if wide <= 0.0 {
                    return seen(side(most));
                }
                // Near an edge the two or three sides run into each other.
                let limit = 0.5 * (1.0 - wide);
                let mut share = DVec3::ZERO;
                for k in 0..3 {
                    let (a, b) = (w[(k + 1) % 3], w[(k + 2) % 3]);
                    let (a, b) = (w[k] / (w[k] + a).max(1e-9), w[k] / (w[k] + b).max(1e-9));
                    let up = |x: f64| ((x - limit) / (1.0 - 2.0 * limit).max(1e-9)).clamp(0.0, 1.0);
                    share[k] = up(a) * up(b);
                }
                let all = share.element_sum().max(1e-9);
                (0..3)
                    .filter(|k| share[*k] > 0.0)
                    .map(|k| seen(side(k)) * (share[k] / all))
                    .sum()
            }),
            2 | 3 => self.calc([p], move |v| {
                let q = (v[0] - 0.5) * 2.0;
                let (long, tau) = (q.length(), std::f64::consts::TAU);
                let round = if q.x == 0.0 && q.y == 0.0 {
                    0.0
                } else {
                    (1.0 - q.x.atan2(q.y) / (tau / 2.0)) / 2.0
                };
                seen(match flat {
                    2 if long > 0.0 => DVec2::new(
                        round,
                        1.0 - (q.z / long).clamp(-1.0, 1.0).acos() * 2.0 / tau,
                    ),
                    _ => DVec2::new(round, (q.z + 1.0) / 2.0),
                })
            }),
            _ => self.calc([p], move |v| seen(v[0].truncate())),
        }
    }

    fn bare(&mut self) -> Skin {
        let (none, one) = (self.is(0.0), self.is(1.0));
        Skin {
            base: none,
            metal: none,
            rough: one,
            alpha: one,
            glow: none,
            height: none,
            facing: self.push(Step::Is(DVec3::Z)),
        }
    }

    /// What is linked to a socket for a surface.
    pub fn skin(&mut self, t: &Tree<'a>, around: &Around<'a>, sock: &At<'a>, deep: usize) -> Skin {
        let mut s = self.bare();
        let Some((node, out)) = t.links.get(&sock.id()).filter(|_| deep < DEEP) else {
            return s;
        };
        let deep = deep + 1;
        let kind = node.s("idname");
        macro_rules! get {
            ($names:expr, $otherwise:expr) => {
                self.given(t, around, node, $names, $otherwise, deep)
            };
        }
        let inputs = node.list("inputs");
        match &*kind {
            "ShaderNodeBsdfPrincipled" => {
                s.base = get!(&["Base Color"], 0.8);
                s.metal = get!(&["Metallic"], 0.0);
                s.rough = get!(&["Roughness"], 0.5);
                s.alpha = get!(&["Alpha"], 1.0);
                let glow = get!(&["Emission Color", "Emission"], 0.0);
                let by = get!(&["Emission Strength"], 1.0);
                s.glow = self.calc([glow, by], |v| v[0] * v[1].x);
                self.bumps(t, around, node, &mut s, deep);
            }
            "ShaderNodeBsdfGlossy" | "ShaderNodeBsdfAnisotropic" | "ShaderNodeBsdfMetallic" => {
                s.base = get!(&["Color", "Base Color"], 0.8);
                s.rough = get!(&["Roughness"], 0.2);
                s.metal = self.is(1.0);
                self.bumps(t, around, node, &mut s, deep);
            }
            "ShaderNodeBsdfGlass" | "ShaderNodeBsdfRefraction" => {
                s.base = get!(&["Color"], 1.0);
                s.rough = get!(&["Roughness"], 0.0);
                self.bumps(t, around, node, &mut s, deep);
            }
            "ShaderNodeBsdfHairPrincipled" => {
                let how = super::material::hair_kind(node);
                let of = match how {
                    0 => [get!(&["Color"], 0.02), none_of(self), none_of(self)],
                    1 => [
                        get!(&["Melanin"], 0.8),
                        get!(&["Melanin Redness"], 1.0),
                        get!(&["Tint"], 1.0),
                    ],
                    _ => [
                        get!(&["Absorption Coefficient"], 0.5),
                        none_of(self),
                        none_of(self),
                    ],
                };
                s.base = self.calc(of, move |v| {
                    super::material::hair_color(how, [v[0], v[1], v[2]])
                });
                s.rough = get!(&["Roughness"], 0.3);
            }
            "ShaderNodeEmission" | "ShaderNodeBackground" => {
                let (glow, by) = (get!(&["Color"], 1.0), get!(&["Strength"], 1.0));
                s.glow = self.calc([glow, by], |v| v[0] * v[1].x);
            }
            "ShaderNodeBsdfTransparent" | "ShaderNodeHoldout" => s.alpha = self.is(0.0),
            "NodeReroute" => {
                if let Some(k) = inputs.first() {
                    return self.skin(t, around, k, deep);
                }
            }
            "ShaderNodeGroup" => {
                if let Some((tree, around, k)) = super::material::inside(t, around, node, out) {
                    return self.skin(&tree, &around, &k, deep);
                }
            }
            "NodeGroupInput" => {
                if let Some((tree, around, k)) = outside(around, out) {
                    return self.skin(&tree, &around, &k, deep);
                }
            }
            "ShaderNodeAddShader" => {
                let [a, b] = match &inputs[..] {
                    [a, b, ..] => [a, b].map(|k| self.skin(t, around, k, deep)),
                    _ => return s,
                };
                let sum = |s: &mut Self, a, b| s.calc([a, b], |v| v[0] + v[1]);
                let high = |s: &mut Self, a, b| s.calc([a, b], |v| v[0].max(v[1]));
                return Skin {
                    base: high(self, a.base, b.base),
                    metal: high(self, a.metal, b.metal),
                    rough: self.calc([a.rough, b.rough], |v| v[0].min(v[1])),
                    alpha: self.calc([a.alpha, b.alpha], |v| v[0].min(v[1])),
                    glow: sum(self, a.glow, b.glow),
                    ..a
                };
            }
            "ShaderNodeMixShader" => {
                let [by, a, b] = match &inputs[..] {
                    [by, a, b, ..] => [by, a, b],
                    _ => return s,
                };
                let by = self.wire(t, around, by, deep);
                let (a, b) = (self.skin(t, around, a, deep), self.skin(t, around, b, deep));
                let by = self.calc([by], |v| v[0].clamp(DVec3::ZERO, DVec3::ONE));
                // What one sees through has no part in the colour.
                let share = self.calc([by, a.alpha, b.alpha], |v| {
                    let (a, b) = ((1.0 - v[0].x) * v[1].x, v[0].x * v[2].x);
                    DVec3::splat(over(b, a + b))
                });
                let mut to = |by: usize, a: usize, b: usize| {
                    self.calc([by, a, b], |v| v[1] + (v[2] - v[1]) * v[0].x)
                };
                return Skin {
                    base: to(share, a.base, b.base),
                    metal: to(share, a.metal, b.metal),
                    rough: to(share, a.rough, b.rough),
                    alpha: to(by, a.alpha, b.alpha),
                    glow: to(by, a.glow, b.glow),
                    height: to(share, a.height, b.height),
                    facing: to(share, a.facing, b.facing),
                };
            }
            _ => {
                s.base = get!(&["Color", "Base Color"], 0.8);
                self.bumps(t, around, node, &mut s, deep);
            }
        }
        s
    }

    fn bumps(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        node: &At<'a>,
        s: &mut Skin,
        deep: usize,
    ) {
        if let Some(k) = input(node, &["Normal"]) {
            self.raised(t, around, &k, s, deep);
        }
    }

    /// Heights and facings that come through a socket for normals.
    fn raised(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        sock: &At<'a>,
        s: &mut Skin,
        deep: usize,
    ) {
        let Some((node, out)) = t.links.get(&sock.id()).filter(|_| deep < DEEP) else {
            return;
        };
        let deep = deep + 1;
        match &*node.s("idname") {
            "ShaderNodeBump" => {
                let strength = self.given(t, around, node, &["Strength"], 1.0, deep);
                let far = self.given(t, around, node, &["Distance"], 1.0, deep);
                let height = self.given(t, around, node, &["Height"], 0.0, deep);
                let sign = if node.n("custom1") != 0 { -1.0 } else { 1.0 };
                s.height = self.calc([s.height, strength, far, height], move |v| {
                    v[0] + v[1] * v[2] * v[3] * sign
                });
                if let Some(k) = input(node, &["Normal"]) {
                    self.raised(t, around, &k, s, deep);
                }
            }
            "ShaderNodeNormalMap" => {
                let by = self.given(t, around, node, &["Strength"], 1.0, deep);
                let c = self.given(t, around, node, &["Color"], 0.5, deep);
                let store = node.go("storage");
                if store.as_ref().is_some_and(|s| s.n("space") != 0) {
                    self.note(
                        "a normal map in the space of the object was read as one along the surface",
                    );
                }
                let down = store.is_some_and(|s| s.n("convention") == 1);
                s.facing = self.calc([by, c], move |v| {
                    let mut n = v[1] * 2.0 - 1.0;
                    if down {
                        n.y = -n.y;
                    }
                    DVec3::new(
                        n.x * v[0].x,
                        n.y * v[0].x,
                        1.0 + (n.z - 1.0) * v[0].x.clamp(0.0, 1.0),
                    )
                });
            }
            "NodeReroute" => {
                if let Some(k) = node.list("inputs").first() {
                    self.raised(t, around, k, s, deep);
                }
            }
            "ShaderNodeGroup" => {
                if let Some((tree, around, k)) = super::material::inside(t, around, node, out) {
                    self.raised(&tree, &around, &k, s, deep);
                }
            }
            "NodeGroupInput" => {
                if let Some((tree, around, k)) = outside(around, out) {
                    self.raised(&tree, &around, &k, s, deep);
                }
            }
            _ => {}
        }
    }

    /// The bumps behind the socket for displacement, which are only seen, not made.
    pub fn displaced(&mut self, t: &Tree<'a>, sock: &At<'a>, s: &mut Skin) {
        let around = Vec::new();
        let Some((node, _)) = t.links.get(&sock.id()) else {
            return;
        };
        if node.s("idname") == "ShaderNodeDisplacement" {
            let height = self.given(t, &around, node, &["Height"], 0.0, 1);
            let scale = self.given(t, &around, node, &["Scale"], 1.0, 1);
            s.height = self.calc([s.height, height, scale], |v| v[0] + v[1] * v[2].x);
        }
    }
}
