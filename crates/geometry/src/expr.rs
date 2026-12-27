//! Small formulas of a position, such as `mix(steel, rust, smoothstep(0.4, 0.6, noise(p * 8)))`:
//! what a graph of material nodes says, in one line. Also used for clouds and smoke.
//!
//! Values are numbers or triples (points and colours). A number stands for a triple of itself,
//! so everything works component by component. Formulas are checked once and then run on many
//! points at a time.

use crate::noise::{self, Pattern};
use glam::{DQuat, DVec3};
use std::collections::BTreeMap;

/// What is wrong, and in which formula: a name of `lets` or of an output.
#[derive(Debug, Clone, PartialEq)]
pub struct Fault {
    pub place: String,
    pub is_let: bool,
    pub message: String,
}

/// Measures of the surface around a point that take rays to find.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Probe {
    /// How much the surface bends away within this many metres: 1 on a sharp edge.
    Edge(f64),
    /// How much is close by in front of it: 1 deep in a corner.
    Cavity(f64),
}

/// A value every formula can name.
#[derive(Debug, Clone, Copy)]
pub struct Var<'a> {
    pub name: &'a str,
    pub wide: bool,
    /// How it changes one picture further to the right, and one further down.
    pub wind: [DVec3; 2],
}

const MAX_DEPTH: usize = 60;
const MAX_STEPS: usize = 3000;
const MAX_TEXT: usize = 8000;
/// Points worked on at a time.
pub const BATCH: usize = 256;
/// A period no noise gets to.
const ENDLESS: i64 = 1 << 30;

type One = fn(DVec3) -> DVec3;
type Two = fn(DVec3, DVec3) -> DVec3;
type Three = fn(DVec3, DVec3, DVec3) -> DVec3;

#[derive(Debug, Clone)]
enum Step {
    Const(DVec3),
    Var(usize),
    Probe(usize),
    One(One, u32),
    Two(Two, u32, u32),
    Three(Three, u32, u32, u32),
    Noise {
        ridged: bool,
        at: u32,
        octaves: u32,
        seed: u64,
        period: [i64; 3],
    },
    Cells {
        at: u32,
        seed: u64,
        period: [i64; 3],
    },
    Random {
        at: u32,
        seed: u64,
        period: [i64; 3],
    },
    Look {
        kind: Pattern,
        at: u32,
        repeat: u32,
        seed: u64,
    },
    Ramp {
        at: u32,
        colors: Vec<u32>,
    },
}

/// What is known of a step's value besides how to get it.
#[derive(Debug, Clone, Copy)]
struct Kind {
    wide: bool,
    /// See [`Var::wind`]; `None` if it does not come back to itself in a simple way.
    wind: Option<[DVec3; 2]>,
}

/// Formulas ready to run.
#[derive(Debug, Clone)]
pub struct Program {
    steps: Vec<Step>,
    outputs: Vec<u32>,
    pub probes: Vec<Probe>,
    /// For each output whether it fits together where pictures meet.
    pub tiles: Vec<bool>,
}

const FUNCTIONS: &str = "abs floor ceil fract sqrt exp log sin cos tan atan2 deg sign saturate min max pow mod step smoothstep clamp mix dot cross length distance normalize turn_x turn_y turn_z box ring segment smin smax vec2 vec3 rgb hsv blackbody ramp noise ridged cells cracks random checker stripes dots tiles bricks wood planks marble pebbles edge cavity";

pub struct Setting<'a> {
    pub lets: &'a BTreeMap<String, String>,
    pub vars: &'a [Var<'a>],
    pub seed: u64,
    /// Default reach of `edge` and `cavity`, or none where there is no surface.
    pub reach: Option<f64>,
}

/// `outputs` are names, formulas, and whether a triple is allowed.
pub fn compile(of: &Setting, outputs: &[(&str, &str, bool)]) -> Result<Program, Fault> {
    let mut b = Builder {
        of,
        steps: Vec::new(),
        kinds: Vec::new(),
        named: BTreeMap::new(),
        open: Vec::new(),
        probes: Vec::new(),
        depth: 0,
    };
    let mut ids = Vec::new();
    let mut tiles = Vec::new();
    for (name, text, wide) in outputs {
        let id = b.formula(name, false, text)?;
        let kind = b.kinds[id as usize];
        if kind.wide && !wide {
            return Err(Fault {
                place: (*name).to_owned(),
                is_let: false,
                message: "this gives three numbers (a colour or point) where one is needed: take a part, like .x".into(),
            });
        }
        tiles.push(
            kind.wind
                .is_some_and(|w| w.iter().all(|w| w.length() < 1e-9)),
        );
        ids.push(id);
    }
    // Formulas nobody uses are checked too: a typing mistake there is still one.
    for (name, text) in of.lets {
        if !b.named.contains_key(name.as_str()) {
            b.formula(name, true, text)?;
        }
    }
    Ok(Program {
        steps: b.steps,
        outputs: ids,
        probes: b.probes,
        tiles,
    })
}

impl Program {
    /// The value of an output that is the same everywhere.
    pub fn constant(&self, output: usize) -> Option<DVec3> {
        match self.steps[self.outputs[output] as usize] {
            Step::Const(v) => Some(v),
            _ => None,
        }
    }

    /// Works out all outputs for up to [`BATCH`] points. `vars` in the order of
    /// [`Setting::vars`], `probes` in that of [`Program::probes`]. `room` is kept between runs.
    pub fn run(
        &self,
        n: usize,
        vars: &[Vec<DVec3>],
        probes: &[Vec<f64>],
        room: &mut Vec<Vec<DVec3>>,
    ) {
        room.resize_with(self.steps.len(), Vec::new);
        for (k, step) in self.steps.iter().enumerate() {
            let (done, rest) = room.split_at_mut(k);
            let out = &mut rest[0];
            let get = |i: u32| &done[i as usize][..n];
            if let (Step::Const(_), true) = (step, out.len() >= n) {
                continue;
            }
            out.clear();
            match step {
                Step::Const(v) => out.resize(n.max(BATCH), *v),
                Step::Var(i) => out.extend_from_slice(&vars[*i][..n]),
                Step::Probe(i) => out.extend(probes[*i][..n].iter().map(|v| DVec3::splat(*v))),
                Step::One(f, a) => out.extend(get(*a).iter().map(|a| f(*a))),
                Step::Two(f, a, b) => {
                    out.extend(get(*a).iter().zip(get(*b)).map(|(a, b)| f(*a, *b)));
                }
                Step::Three(f, a, b, c) => {
                    let ab = get(*a).iter().zip(get(*b));
                    out.extend(ab.zip(get(*c)).map(|((a, b), c)| f(*a, *b, *c)));
                }
                Step::Noise {
                    ridged,
                    at,
                    octaves,
                    seed,
                    period,
                } => out.extend(get(*at).iter().map(|p| {
                    let v = noise::layered(near(*p), *seed, *octaves, *ridged, Some(*period));
                    let v = if *ridged { v } else { 0.5 + 0.75 * v };
                    DVec3::splat(v.clamp(0.0, 1.0))
                })),
                Step::Cells { at, seed, period } => {
                    out.extend(get(*at).iter().map(|p| cells(near(*p), *seed, *period)));
                }
                Step::Random { at, seed, period } => out.extend(get(*at).iter().map(|p| {
                    let c = near(*p).floor().to_array().map(|v| v as i64);
                    let c = [0, 1, 2].map(|a| c[a].rem_euclid(period[a]));
                    DVec3::splat(noise::random(c, *seed))
                })),
                Step::Look {
                    kind,
                    at,
                    repeat,
                    seed,
                } => out.extend(get(*at).iter().map(|p| {
                    let q = near(*p);
                    let q = q - q.floor();
                    DVec3::from_array(noise::look(*kind, q.x, q.y, *repeat, *seed))
                })),
                Step::Ramp { at, colors } => out.extend((0..n).map(|i| {
                    let t = get(*at)[i].x.clamp(0.0, 1.0) * (colors.len() - 1) as f64;
                    let k = (t as usize).min(colors.len() - 2);
                    get(colors[k])[i].lerp(get(colors[k + 1])[i], t - k as f64)
                })),
            }
        }
    }

    /// An output after [`Program::run`]. What is not a number is 0.
    pub fn output(&self, room: &[Vec<DVec3>], output: usize, point: usize) -> DVec3 {
        let v = room[self.outputs[output] as usize][point];
        DVec3::from_array(v.to_array().map(|v| {
            if v.is_finite() {
                v.clamp(-1e9, 1e9)
            } else {
                0.0
            }
        }))
    }
}

/// A place noise can deal with.
fn near(p: DVec3) -> DVec3 {
    DVec3::from_array(p.to_array().map(|v| {
        if v.is_finite() {
            v.clamp(-1e8, 1e8)
        } else {
            0.0
        }
    }))
}

/// Irregular cells: distance to the nearest middle, distance to the nearest border, and a
/// number for the cell.
fn cells(p: DVec3, seed: u64, period: [i64; 3]) -> DVec3 {
    let base = p.floor();
    let f = p - base;
    let i = base.to_array().map(|v| v as i64);
    let mut near = [(f64::INFINITY, DVec3::ZERO, 0.0); 2];
    let mut all = [DVec3::ZERO; 27];
    for (k, all) in all.iter_mut().enumerate() {
        let o = [k % 3, k / 3 % 3, k / 9].map(|v| v as i64 - 1);
        let c = [0, 1, 2].map(|a| (i[a] + o[a]).rem_euclid(period[a]));
        let r = |s: u64| noise::random(c, seed.wrapping_add(s));
        let at = DVec3::new(o[0] as f64, o[1] as f64, o[2] as f64)
            + DVec3::new(r(101), r(102), r(103)) * 0.9
            + 0.05
            - f;
        *all = at;
        let d = at.length();
        if d < near[0].0 {
            near = [(d, at, r(104)), near[0]];
        } else if d < near[1].0 {
            near[1] = (d, at, 0.0);
        }
    }
    let a = near[0].1;
    let mut border = f64::INFINITY;
    for b in all {
        let way = b - a;
        if way.length_squared() > 1e-12 {
            border = border.min((a + b).dot(way.normalize()) * 0.5);
        }
    }
    DVec3::new(near[0].0.min(1.0), border.clamp(0.0, 1.0), near[0].2)
}

/// The smaller one, rounded where they are less than `k` apart.
fn softly(a: DVec3, b: DVec3, k: DVec3) -> DVec3 {
    let k = k.max(DVec3::splat(1e-12));
    let h = (0.5 + 0.5 * (b - a) / k).clamp(DVec3::ZERO, DVec3::ONE);
    b + (a - b) * h - k * h * (1.0 - h)
}

pub fn hsv(c: DVec3) -> DVec3 {
    let k = |n: f64| {
        let k = (n + c.x.rem_euclid(1.0) * 6.0).rem_euclid(6.0);
        c.z - c.z * c.y * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    DVec3::new(k(5.0), k(3.0), k(1.0))
}

/// Colour of a glowing body at a temperature in kelvin, linear, its largest part 1; black
/// below what one can see.
pub fn blackbody(kelvin: f64) -> DVec3 {
    if kelvin.is_nan() || kelvin < 500.0 {
        return DVec3::ZERO;
    }
    // Planck's law at the wavelengths of red, green and blue, against daylight's 6500 K.
    let t = kelvin.min(40000.0);
    let light = |nm: f64, t: f64| 1.0 / ((1.438_777e7 / (nm * t)).exp() - 1.0);
    let c = DVec3::new(610.0, 550.0, 465.0).to_array();
    let c = DVec3::from_array(c.map(|nm| light(nm, t) / light(nm, 6500.0)));
    c / c.max_element().max(1e-300)
}

fn truth(yes: bool) -> DVec3 {
    DVec3::splat(f64::from(u8::from(yes)))
}

fn linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Color(DVec3),
    Name(String),
    Sign(char),
    /// `<=`, `>=`, `==`, `!=`
    OrEqual(char),
    /// `&&`, `||`
    Both(char),
}

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    if text.len() > MAX_TEXT {
        return Err(format!("longer than {MAX_TEXT} characters"));
    }
    let c: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let from = i;
        let next = c.get(i + 1).copied().unwrap_or(' ');
        match c[i] {
            v if v.is_whitespace() => i += 1,
            '0'..='9' | '.' if c[i] != '.' || next.is_ascii_digit() => {
                while i < c.len()
                    && (c[i].is_ascii_digit()
                        || c[i] == '.'
                        || matches!(c[i], 'e' | 'E')
                            && c.get(i + 1)
                                .is_some_and(|n| n.is_ascii_digit() || matches!(n, '-' | '+'))
                        || matches!(c[i], '-' | '+') && matches!(c[i - 1], 'e' | 'E') && i > from)
                {
                    i += 1;
                }
                let t: String = c[from..i].iter().collect();
                let v: f64 = t.parse().map_err(|_| format!("'{t}' is no number"))?;
                out.push(Token::Number(v));
            }
            '#' => {
                i += 1;
                while i < c.len() && c[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let t: String = c[from + 1..i].iter().collect();
                let v = u32::from_str_radix(&t, 16)
                    .ok()
                    .filter(|_| t.len() == 6)
                    .ok_or_else(|| format!("'#{t}' is no colour: write #rrggbb"))?;
                let part = |s: u32| linear(f64::from(v >> s & 255) / 255.0);
                out.push(Token::Color(DVec3::new(part(16), part(8), part(0))));
            }
            v if v.is_ascii_alphabetic() || v == '_' => {
                while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                    i += 1;
                }
                out.push(Token::Name(c[from..i].iter().collect()));
            }
            v @ ('<' | '>' | '=' | '!') if next == '=' => {
                out.push(Token::OrEqual(v));
                i += 2;
            }
            v @ ('&' | '|') if next == v => {
                out.push(Token::Both(v));
                i += 2;
            }
            v @ ('&' | '|' | '=') => {
                return Err(format!("'{v}' has no meaning here; there is '{v}{v}'"));
            }
            v @ ('+' | '-' | '*' | '/' | '%' | '^' | '(' | ')' | ',' | '.' | '<' | '>' | '?'
            | ':' | '!') => {
                out.push(Token::Sign(v));
                i += 1;
            }
            v => return Err(format!("'{v}' has no meaning here")),
        }
    }
    Ok(out)
}

struct Builder<'a> {
    of: &'a Setting<'a>,
    steps: Vec<Step>,
    kinds: Vec<Kind>,
    /// Formulas done.
    named: BTreeMap<&'a str, u32>,
    /// Formulas being worked on.
    open: Vec<String>,
    probes: Vec<Probe>,
    depth: usize,
}

struct Reader {
    tokens: Vec<Token>,
    at: usize,
}

impl Reader {
    fn sign(&mut self, c: char) -> bool {
        let yes = self.tokens.get(self.at) == Some(&Token::Sign(c));
        self.at += usize::from(yes);
        yes
    }

    /// `&&` or `||`, or the word for it.
    fn both(&mut self, c: char, word: &str) -> bool {
        let yes = match self.tokens.get(self.at) {
            Some(Token::Both(d)) => *d == c,
            Some(Token::Name(n)) => n == word,
            _ => false,
        };
        self.at += usize::from(yes);
        yes
    }

    fn need(&mut self, c: char) -> Result<(), Trouble> {
        if self.sign(c) {
            return Ok(());
        }
        Err(Trouble::Here(match self.tokens.get(self.at) {
            Some(t) => format!("expected '{c}' before {}", shown(t)),
            None => format!("expected '{c}' at the end"),
        }))
    }
}

fn shown(t: &Token) -> String {
    match t {
        Token::Number(v) => format!("{v}"),
        Token::Color(_) => "a colour".into(),
        Token::Name(n) => format!("'{n}'"),
        Token::Sign(c) => format!("'{c}'"),
        Token::OrEqual(c) => format!("'{c}='"),
        Token::Both(c) => format!("'{c}{c}'"),
    }
}

/// Found in the formula being read, or in another one it names.
enum Trouble {
    Here(String),
    There(Fault),
}

impl From<String> for Trouble {
    fn from(m: String) -> Trouble {
        Trouble::Here(m)
    }
}

type Made = Result<u32, Trouble>;

const NOTHING: Option<[DVec3; 2]> = Some([DVec3::ZERO; 2]);

impl Builder<'_> {
    fn formula(&mut self, name: &str, is_let: bool, text: &str) -> Result<u32, Fault> {
        let made = tokens(text).map_err(Trouble::Here).and_then(|tokens| {
            let mut r = Reader { tokens, at: 0 };
            let id = self.either(&mut r)?;
            match r.tokens.get(r.at) {
                None => Ok(id),
                Some(t) => Err(format!("{} does not fit there", shown(t)).into()),
            }
        });
        made.map_err(|t| match t {
            Trouble::There(f) => f,
            Trouble::Here(message) => Fault {
                place: name.to_owned(),
                is_let,
                message,
            },
        })
    }

    fn add(&mut self, step: Step, kind: Kind) -> Made {
        if self.steps.len() >= MAX_STEPS {
            return Err(format!("more than {MAX_STEPS} steps in all").into());
        }
        self.steps.push(step);
        self.kinds.push(kind);
        Ok(self.steps.len() as u32 - 1)
    }

    fn fixed(&self, id: u32) -> Option<DVec3> {
        match self.steps[id as usize] {
            Step::Const(v) => Some(v),
            _ => None,
        }
    }

    fn constant(&mut self, v: DVec3, wide: bool) -> Made {
        if !v.is_finite() {
            return Err("this has no finite value".to_owned().into());
        }
        self.add(
            Step::Const(v),
            Kind {
                wide,
                wind: NOTHING,
            },
        )
    }

    /// Whether all of these come back to themselves on the next picture.
    fn still(&self, ids: &[u32]) -> Option<[DVec3; 2]> {
        let still = |i: &u32| {
            self.kinds[*i as usize]
                .wind
                .is_some_and(|w| w.iter().all(|w| w.length() < 1e-9))
        };
        if ids.iter().all(still) {
            NOTHING
        } else {
            None
        }
    }

    fn one(&mut self, f: One, a: u32, wide: Option<bool>, wind: Option<[DVec3; 2]>) -> Made {
        let wide = wide.unwrap_or(self.kinds[a as usize].wide);
        if let Some(v) = self.fixed(a) {
            return self.constant(f(v), wide);
        }
        self.add(Step::One(f, a), Kind { wide, wind })
    }

    fn two(
        &mut self,
        f: Two,
        a: u32,
        b: u32,
        wide: Option<bool>,
        wind: Option<[DVec3; 2]>,
    ) -> Made {
        let wide = wide.unwrap_or(self.kinds[a as usize].wide || self.kinds[b as usize].wide);
        if let (Some(x), Some(y)) = (self.fixed(a), self.fixed(b)) {
            return self.constant(f(x, y), wide);
        }
        self.add(Step::Two(f, a, b), Kind { wide, wind })
    }

    fn three(&mut self, f: Three, a: [u32; 3], wide: Option<bool>) -> Made {
        let wide = wide.unwrap_or(a.iter().any(|i| self.kinds[*i as usize].wide));
        if let [Some(x), Some(y), Some(z)] = a.map(|i| self.fixed(i)) {
            return self.constant(f(x, y, z), wide);
        }
        let wind = self.still(&a);
        self.add(Step::Three(f, a[0], a[1], a[2]), Kind { wide, wind })
    }

    fn sum(&mut self, f: Two, a: u32, b: u32, sign: f64) -> Made {
        let w = [a, b].map(|i| self.kinds[i as usize].wind);
        let wind = match w {
            [Some(x), Some(y)] => Some([0, 1].map(|k| x[k] + y[k] * sign)),
            _ => None,
        };
        self.two(f, a, b, None, wind)
    }

    /// `a ? b : c`
    fn either(&mut self, r: &mut Reader) -> Made {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("nested deeper than {MAX_DEPTH}").into());
        }
        let a = self.any(r)?;
        let made = if r.sign('?') {
            let b = self.either(r)?;
            r.need(':')?;
            let c = self.either(r)?;
            let wide = [b, c].iter().any(|i| self.kinds[*i as usize].wide);
            self.three(
                |a, b, c| if a.x > 0.5 { b } else { c },
                [a, b, c],
                Some(wide),
            )
        } else {
            Ok(a)
        };
        self.depth -= 1;
        made
    }

    /// `a || b`; `a or b` too.
    fn any(&mut self, r: &mut Reader) -> Made {
        let mut a = self.every(r)?;
        while r.both('|', "or") {
            let b = self.every(r)?;
            let wind = self.still(&[a, b]);
            let or = |a: DVec3, b: DVec3| truth(a.x > 0.5 || b.x > 0.5);
            a = self.two(or, a, b, Some(false), wind)?;
        }
        Ok(a)
    }

    /// `a && b`; `a and b` too.
    fn every(&mut self, r: &mut Reader) -> Made {
        let mut a = self.compare(r)?;
        while r.both('&', "and") {
            let b = self.compare(r)?;
            let wind = self.still(&[a, b]);
            let and = |a: DVec3, b: DVec3| truth(a.x > 0.5 && b.x > 0.5);
            a = self.two(and, a, b, Some(false), wind)?;
        }
        Ok(a)
    }

    fn compare(&mut self, r: &mut Reader) -> Made {
        let a = self.sums(r)?;
        if let Some(Token::OrEqual(c @ ('=' | '!'))) = r.tokens.get(r.at) {
            // As near as makes no difference.
            let same: Two = if *c == '=' {
                |a, b| truth((a - b).abs().max_element() < 1e-9)
            } else {
                |a, b| truth((a - b).abs().max_element() >= 1e-9)
            };
            r.at += 1;
            let b = self.sums(r)?;
            let wind = self.still(&[a, b]);
            return self.two(same, a, b, Some(false), wind);
        }
        let turned = match r.tokens.get(r.at) {
            Some(Token::Sign(c @ ('<' | '>')) | Token::OrEqual(c)) => *c == '<',
            _ => return Ok(a),
        };
        r.at += 1;
        let b = self.sums(r)?;
        let (a, b) = if turned { (b, a) } else { (a, b) };
        let wind = self.still(&[a, b]);
        self.two(
            |a, b| DVec3::select(a.cmpge(b), DVec3::ONE, DVec3::ZERO),
            a,
            b,
            None,
            wind,
        )
    }

    fn sums(&mut self, r: &mut Reader) -> Made {
        let mut a = self.products(r)?;
        loop {
            if r.sign('+') {
                let b = self.products(r)?;
                a = self.sum(|a, b| a + b, a, b, 1.0)?;
            } else if r.sign('-') {
                let b = self.products(r)?;
                a = self.sum(|a, b| a - b, a, b, -1.0)?;
            } else {
                return Ok(a);
            }
        }
    }

    fn times(&mut self, a: u32, b: u32) -> Made {
        let scaled = |of: u32, by: u32| {
            let by = self.fixed(by)?;
            Some(self.kinds[of as usize].wind?.map(|w| w * by))
        };
        let wind = scaled(a, b)
            .or_else(|| scaled(b, a))
            .or_else(|| self.still(&[a, b]));
        self.two(|a, b| a * b, a, b, None, wind)
    }

    fn products(&mut self, r: &mut Reader) -> Made {
        let mut a = self.signed(r)?;
        loop {
            if r.sign('*') {
                let b = self.signed(r)?;
                a = self.times(a, b)?;
            } else if r.sign('/') {
                let b = self.signed(r)?;
                let wind = match (self.fixed(b), self.kinds[a as usize].wind) {
                    (Some(d), Some(w)) => Some(w.map(|w| w / d)).filter(|w| w[0].is_finite()),
                    _ => self.still(&[a, b]),
                };
                a = self.two(|a, b| a / b, a, b, None, wind)?;
            } else if r.sign('%') {
                let b = self.signed(r)?;
                a = self.modulo(a, b)?;
            } else {
                return Ok(a);
            }
        }
    }

    fn modulo(&mut self, a: u32, b: u32) -> Made {
        let wind = match (self.fixed(b), self.kinds[a as usize].wind) {
            (Some(d), Some(w)) if w.iter().all(|w| whole(*w / d)) => NOTHING,
            _ => self.still(&[a, b]),
        };
        self.two(|a, b| a - b * (a / b).floor(), a, b, None, wind)
    }

    fn signed(&mut self, r: &mut Reader) -> Made {
        let mut turned = false;
        if r.sign('!') {
            let mut yes = false;
            while r.sign('!') {
                yes = !yes;
            }
            let a = self.power(r)?;
            let wind = self.still(&[a]);
            let to: One = if yes {
                |a| truth(a.x > 0.5)
            } else {
                |a| truth(a.x <= 0.5)
            };
            return self.one(to, a, Some(false), wind);
        }
        loop {
            if r.sign('-') {
                turned = !turned;
            } else if !r.sign('+') {
                break;
            }
        }
        let a = self.power(r)?;
        if !turned {
            return Ok(a);
        }
        let wind = self.kinds[a as usize].wind.map(|w| w.map(|w| -w));
        self.one(|a| -a, a, None, wind)
    }

    fn power(&mut self, r: &mut Reader) -> Made {
        let a = self.part(r)?;
        if !r.sign('^') {
            return Ok(a);
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("nested deeper than {MAX_DEPTH}").into());
        }
        let b = self.signed(r)?;
        self.depth -= 1;
        self.raised(a, b)
    }

    fn raised(&mut self, a: u32, b: u32) -> Made {
        let f = |a: DVec3, b: DVec3| {
            let f = |a: f64, b: f64| {
                if a < 0.0 && b.fract() != 0.0 {
                    0.0
                } else {
                    a.powf(b)
                }
            };
            DVec3::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z))
        };
        let wind = self.still(&[a, b]);
        self.two(f, a, b, None, wind)
    }

    /// A value, with `.x`, `.xz` or `.r` behind it.
    fn part(&mut self, r: &mut Reader) -> Made {
        let mut a = self.atom(r)?;
        while r.sign('.') {
            let Some(Token::Name(n)) = r.tokens.get(r.at).cloned() else {
                return Err("expected a part like .x after '.'".to_owned().into());
            };
            r.at += 1;
            let picked: Option<Vec<usize>> = n
                .chars()
                .map(|c| {
                    "xyzrgbuv"
                        .find(c)
                        .map(|i| if i > 5 { i - 6 } else { i % 3 })
                })
                .collect();
            let Some(p) = picked.filter(|p| p.len() <= 3) else {
                return Err(
                    format!("there is no part '.{n}': use .x .y .z, .r .g .b or .xz").into(),
                );
            };
            let v = [0, 1, 2].map(|k| p.get(k).copied());
            a = self.pick(a, v, p.len() > 1)?;
        }
        Ok(a)
    }

    fn pick(&mut self, a: u32, v: [Option<usize>; 3], wide: bool) -> Made {
        const PICK: [One; 3] = [
            |a| DVec3::splat(a.x),
            |a| DVec3::splat(a.y),
            |a| DVec3::splat(a.z),
        ];
        let part = |b: &mut Self, k: Option<usize>| match k {
            None => b.constant(DVec3::ZERO, false),
            Some(k) => {
                let wind = b.kinds[a as usize].wind.map(|w| w.map(PICK[k]));
                b.one(PICK[k], a, Some(false), wind)
            }
        };
        let x = part(self, v[0])?;
        if !wide {
            return Ok(x);
        }
        let y = part(self, v[1])?;
        let z = part(self, v[2])?;
        self.pack([x, y, z])
    }

    fn pack(&mut self, v: [u32; 3]) -> Made {
        let f = |a: DVec3, b: DVec3, c: DVec3| DVec3::new(a.x, b.x, c.x);
        if v.iter().all(|i| self.fixed(*i).is_some()) {
            return self.three(f, v, Some(true));
        }
        let w = v.map(|i| self.kinds[i as usize].wind);
        let wind = match w {
            [Some(x), Some(y), Some(z)] => Some([0, 1].map(|k| DVec3::new(x[k].x, y[k].x, z[k].x))),
            _ => None,
        };
        self.add(Step::Three(f, v[0], v[1], v[2]), Kind { wide: true, wind })
    }

    fn atom(&mut self, r: &mut Reader) -> Made {
        let Some(t) = r.tokens.get(r.at).cloned() else {
            return Err("it ends too early".to_owned().into());
        };
        r.at += 1;
        match t {
            Token::Number(v) => self.constant(DVec3::splat(v), false),
            Token::Color(c) => self.constant(c, true),
            Token::Sign('(') => {
                let a = self.either(r)?;
                r.need(')')?;
                Ok(a)
            }
            Token::Name(n) => {
                if r.sign('(') {
                    let mut args = Vec::new();
                    if !r.sign(')') {
                        loop {
                            args.push(self.either(r)?);
                            if !r.sign(',') {
                                break;
                            }
                        }
                        r.need(')')?;
                    }
                    return self.call(&n, &args);
                }
                self.name(&n)
            }
            t => Err(format!("{} does not fit there", shown(&t)).into()),
        }
    }

    fn name(&mut self, n: &str) -> Made {
        if let Some(id) = self.named.get(n) {
            return Ok(*id);
        }
        let of = self.of;
        if let Some((name, text)) = of.lets.get_key_value(n) {
            if self.open.iter().any(|o| o == n) {
                return Err(format!("'{n}' needs itself").into());
            }
            self.open.push(n.to_owned());
            // Counted on, so that long chains stay within the depth too.
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(format!("nested deeper than {MAX_DEPTH}").into());
            }
            let id = self.formula(n, true, text).map_err(Trouble::There)?;
            self.depth -= 1;
            self.open.pop();
            self.named.insert(name, id);
            return Ok(id);
        }
        if let Some(i) = of.vars.iter().position(|v| v.name == n) {
            let v = of.vars[i];
            let kind = Kind {
                wide: v.wide,
                wind: Some(v.wind),
            };
            return self.add(Step::Var(i), kind);
        }
        match n {
            "pi" => return self.constant(DVec3::splat(std::f64::consts::PI), false),
            // Without brackets, as they need nothing.
            "edge" | "cavity" => return self.call(n, &[]),
            _ => {}
        }
        let known: Vec<&str> = of
            .vars
            .iter()
            .map(|v| v.name)
            .chain(of.lets.keys().map(String::as_str))
            .collect();
        if FUNCTIONS.split(' ').any(|f| f == n) {
            return Err(format!("'{n}' is a function: write {n}(...)").into());
        }
        Err(format!("there is no '{n}'; known here: {}", known.join(", ")).into())
    }

    /// A number that must be the same everywhere.
    fn setting(&self, args: &[u32], k: usize, low: f64, high: f64, or: f64) -> Result<f64, String> {
        let Some(id) = args.get(k) else {
            return Ok(or);
        };
        let v = self
            .fixed(*id)
            .ok_or_else(|| format!("number {} in the brackets must be a plain number", k + 1))?;
        if (low..=high).contains(&v.x) {
            Ok(v.x)
        } else {
            Err(format!("must be {low} to {high}, got {}", v.x))
        }
    }

    /// The lattice a noise repeats on, if its place moves by whole cells from picture to picture.
    fn period(&self, at: u32) -> ([i64; 3], Option<[DVec3; 2]>) {
        let endless = [ENDLESS; 3];
        let Some([u, v]) = self.kinds[at as usize].wind else {
            return (endless, None);
        };
        if !whole(u) || !whole(v) {
            return (endless, None);
        }
        let mut out = endless;
        for a in 0..3 {
            let (u, v) = (u[a].round() as i64, v[a].round() as i64);
            match (u, v) {
                (0, 0) => {}
                (n, 0) | (0, n) if n.abs() < ENDLESS => out[a] = n.abs(),
                _ => return (endless, None),
            }
        }
        (out, NOTHING)
    }

    fn call(&mut self, name: &str, args: &[u32]) -> Made {
        let count = |low: usize, high: usize, how: &str| {
            if (low..=high).contains(&args.len()) {
                Ok(())
            } else {
                Err(format!("write {how}; got {} in the brackets", args.len()))
            }
        };
        let of_one = |f: One, how: &str| count(1, 1, how).map(|()| f);
        let still = self.still(args);
        let kind = match name {
            "checker" => Some((Pattern::Checker, 4)),
            "stripes" => Some((Pattern::Stripes, 4)),
            "dots" => Some((Pattern::Dots, 4)),
            "tiles" => Some((Pattern::Tiles, 4)),
            "bricks" => Some((Pattern::Bricks, 4)),
            "planks" => Some((Pattern::Planks, 4)),
            "wood" => Some((Pattern::Wood, 1)),
            "marble" => Some((Pattern::Marble, 1)),
            "pebbles" => Some((Pattern::Cells, 1)),
            _ => None,
        };
        if let Some((kind, repeat)) = kind {
            count(1, 3, &format!("{name}(uv, repeat, seed)"))?;
            let repeat = self.setting(args, 1, 1.0, 64.0, f64::from(repeat))? as u32;
            let seed = self.setting(args, 2, 0.0, 1e9, 0.0)? as u64;
            let seed = seed.wrapping_add(self.of.seed);
            let (_, wind) = self.period(args[0]);
            let kind = Step::Look {
                kind,
                at: args[0],
                repeat,
                seed,
            };
            return self.add(kind, Kind { wide: true, wind });
        }
        match name {
            "abs" => self.one(of_one(|a| a.abs(), "abs(x)")?, args[0], None, still),
            "sqrt" => {
                let f = |a: DVec3| DVec3::from_array(a.to_array().map(|v| v.max(0.0).sqrt()));
                self.one(of_one(f, "sqrt(x)")?, args[0], None, still)
            }
            "exp" => self.one(of_one(|a| a.exp(), "exp(x)")?, args[0], None, still),
            "log" => {
                let f = |a: DVec3| DVec3::from_array(a.to_array().map(|v| v.max(1e-300).ln()));
                self.one(of_one(f, "log(x)")?, args[0], None, still)
            }
            "deg" => self.one(
                of_one(|a| a * (180.0 / std::f64::consts::PI), "deg(radians)")?,
                args[0],
                None,
                still,
            ),
            "sign" => self.one(of_one(|a| a.signum(), "sign(x)")?, args[0], None, still),
            "saturate" => {
                let f = |a: DVec3| a.clamp(DVec3::ZERO, DVec3::ONE);
                self.one(of_one(f, "saturate(x)")?, args[0], None, still)
            }
            "sin" | "cos" | "tan" => {
                let f: One = match name {
                    "sin" => |a| DVec3::from_array(a.to_array().map(f64::sin)),
                    "cos" => |a| DVec3::from_array(a.to_array().map(f64::cos)),
                    _ => |a| DVec3::from_array(a.to_array().map(f64::tan)),
                };
                let f = of_one(f, "sin(x)")?;
                let turn = std::f64::consts::TAU;
                let round = self.kinds[args[0] as usize]
                    .wind
                    .is_some_and(|w| w.iter().all(|w| whole(*w / turn)));
                self.one(f, args[0], None, if round { NOTHING } else { None })
            }
            "floor" | "ceil" | "fract" => {
                let f: One = match name {
                    "floor" => |a| a.floor(),
                    "ceil" => |a| a.ceil(),
                    _ => |a| a - a.floor(),
                };
                let f = of_one(f, "floor(x)")?;
                let w = self.kinds[args[0] as usize].wind;
                let w = w.filter(|w| w.iter().all(|w| whole(*w)));
                let w = if name == "fract" { w.and(NOTHING) } else { w };
                self.one(f, args[0], None, w)
            }
            "min" | "max" | "mod" | "pow" | "step" | "atan2" | "atan" | "distance" | "dot"
            | "cross" => {
                count(2, 2, &format!("{name}(a, b)"))?;
                let (a, b) = (args[0], args[1]);
                match name {
                    "min" => self.two(|a, b| a.min(b), a, b, None, still),
                    "max" => self.two(|a, b| a.max(b), a, b, None, still),
                    "mod" => self.modulo(a, b),
                    "pow" => self.raised(a, b),
                    "step" => self.two(
                        |a, b| DVec3::select(b.cmpge(a), DVec3::ONE, DVec3::ZERO),
                        a,
                        b,
                        None,
                        still,
                    ),
                    "atan2" | "atan" => {
                        let f = |a: DVec3, b: DVec3| {
                            DVec3::new(a.x.atan2(b.x), a.y.atan2(b.y), a.z.atan2(b.z))
                        };
                        self.two(f, a, b, None, still)
                    }
                    "distance" => {
                        let f = |a: DVec3, b: DVec3| DVec3::splat(a.distance(b));
                        self.two(f, a, b, Some(false), still)
                    }
                    "dot" => {
                        let f = |a: DVec3, b: DVec3| DVec3::splat(a.dot(b));
                        self.two(f, a, b, Some(false), still)
                    }
                    _ => self.two(|a, b| a.cross(b), a, b, Some(true), still),
                }
            }
            "turn_x" | "turn_y" | "turn_z" => {
                count(2, 2, &format!("{name}(p, degrees)"))?;
                let f: Two = match name {
                    "turn_x" => |p, a| DQuat::from_rotation_x(a.x.to_radians()) * p,
                    "turn_y" => |p, a| DQuat::from_rotation_y(a.x.to_radians()) * p,
                    _ => |p, a| DQuat::from_rotation_z(a.x.to_radians()) * p,
                };
                self.two(f, args[0], args[1], Some(true), still)
            }
            // How far it is to a shape, below 0 inside.
            "box" => {
                count(2, 2, "box(p, half its size)")?;
                let f = |p: DVec3, half: DVec3| {
                    let q = p.abs() - half;
                    DVec3::splat(q.max(DVec3::ZERO).length() + q.max_element().min(0.0))
                };
                self.two(f, args[0], args[1], Some(false), still)
            }
            "ring" => {
                count(2, 2, "ring(p, radius)")?;
                let f = |p: DVec3, r: DVec3| DVec3::splat((p.x.hypot(p.z) - r.x).hypot(p.y));
                self.two(f, args[0], args[1], Some(false), still)
            }
            "segment" => {
                count(3, 3, "segment(p, from, to)")?;
                let f = |p: DVec3, a: DVec3, b: DVec3| {
                    let way = b - a;
                    let t = (p - a).dot(way) / way.length_squared().max(1e-300);
                    DVec3::splat(p.distance(a + way * t.clamp(0.0, 1.0)))
                };
                self.three(f, [args[0], args[1], args[2]], Some(false))
            }
            "smin" | "smax" => {
                count(3, 3, &format!("{name}(a, b, how soft)"))?;
                let f: Three = match name {
                    "smin" => softly,
                    _ => |a, b, k| -softly(-a, -b, k),
                };
                self.three(f, [args[0], args[1], args[2]], None)
            }
            "length" => {
                let f = of_one(|a| DVec3::splat(a.length()), "length(p)")?;
                self.one(f, args[0], Some(false), still)
            }
            "normalize" => {
                let f = of_one(|a| a.normalize_or_zero(), "normalize(p)")?;
                self.one(f, args[0], None, still)
            }
            "clamp" | "mix" | "smoothstep" => {
                let how = match name {
                    "clamp" => "clamp(x, low, high)",
                    "mix" => "mix(a, b, share)",
                    _ => "smoothstep(from, to, x)",
                };
                count(3, 3, how)?;
                let f: Three = match name {
                    "clamp" => |x, a, b| x.max(a).min(b),
                    "mix" => |a, b, t| a + (b - a) * t,
                    _ => |a, b, x| {
                        let t = ((x - a) / (b - a)).clamp(DVec3::ZERO, DVec3::ONE);
                        // Where both ends are the same it is a step.
                        let t = DVec3::select(
                            a.cmpeq(b),
                            DVec3::select(x.cmpge(a), DVec3::ONE, DVec3::ZERO),
                            t,
                        );
                        t * t * (3.0 - 2.0 * t)
                    },
                };
                self.three(f, [args[0], args[1], args[2]], None)
            }
            "vec2" => {
                count(2, 2, "vec2(x, y)")?;
                let z = self.constant(DVec3::ZERO, false)?;
                self.pack([args[0], args[1], z])
            }
            // One number for all three.
            "vec3" if args.len() == 1 && !self.kinds[args[0] as usize].wide => {
                self.one(|a| DVec3::splat(a.x), args[0], Some(true), still)
            }
            // Put together from what there is, as in GLSL.
            "vec3" if args.len() == 1 => Ok(args[0]),
            "vec3" if args.len() == 2 => {
                let wide = [0, 1].map(|k| self.kinds[args[k] as usize].wide);
                let two = |b: &mut Self, a: u32| -> Result<[u32; 2], Trouble> {
                    let one = |k: usize| [Some(k), None, None];
                    Ok([b.pick(a, one(0), false)?, b.pick(a, one(1), false)?])
                };
                match wide {
                    [true, false] => {
                        let [x, y] = two(self, args[0])?;
                        self.pack([x, y, args[1]])
                    }
                    [false, true] => {
                        let [y, z] = two(self, args[1])?;
                        self.pack([args[0], y, z])
                    }
                    _ => Err("vec3 takes three numbers, or two of a point and a number: \
                              vec3(uv, 0)"
                        .to_owned()
                        .into()),
                }
            }
            "vec3" | "rgb" | "hsv" => {
                count(3, 3, &format!("{name}(a, b, c)"))?;
                let v = self.pack([args[0], args[1], args[2]])?;
                if name == "hsv" {
                    return self.one(hsv, v, Some(true), still);
                }
                Ok(v)
            }
            "blackbody" => {
                let f = of_one(|a| blackbody(a.x), "blackbody(kelvin)")?;
                self.one(f, args[0], Some(true), still)
            }
            "ramp" => {
                count(3, 17, "ramp(x, colour at 0, ..., colour at 1)")?;
                let wide = args[1..].iter().any(|i| self.kinds[*i as usize].wide);
                let step = Step::Ramp {
                    at: args[0],
                    colors: args[1..].to_vec(),
                };
                self.add(step, Kind { wide, wind: still })
            }
            "noise" | "ridged" => {
                count(1, 3, &format!("{name}(p, detail, seed)"))?;
                let octaves = self.setting(args, 1, 1.0, 10.0, 4.0)? as u32;
                let seed = self.setting(args, 2, 0.0, 1e9, 0.0)? as u64;
                let (period, wind) = self.period(args[0]);
                let step = Step::Noise {
                    ridged: name == "ridged",
                    at: args[0],
                    octaves,
                    seed: seed.wrapping_mul(977).wrapping_add(self.of.seed),
                    period,
                };
                self.add(step, Kind { wide: false, wind })
            }
            "cells" | "cracks" | "random" => {
                count(1, 2, &format!("{name}(p, seed)"))?;
                let seed = self.setting(args, 1, 0.0, 1e9, 0.0)? as u64;
                let seed = seed.wrapping_mul(977).wrapping_add(self.of.seed);
                let (period, wind) = self.period(args[0]);
                let at = args[0];
                let step = if name == "random" {
                    Step::Random { at, seed, period }
                } else {
                    Step::Cells { at, seed, period }
                };
                let made = self.add(
                    step,
                    Kind {
                        wide: name != "random",
                        wind,
                    },
                )?;
                if name == "cracks" {
                    return self.one(|a| DVec3::splat(a.y), made, Some(false), wind);
                }
                Ok(made)
            }
            "edge" | "cavity" => {
                count(0, 1, &format!("{name}(metres)"))?;
                let Some(reach) = self.of.reach else {
                    return Err(format!("{name}() looks at a surface: name the mesh").into());
                };
                let reach = self.setting(args, 0, 1e-6, 1e6, reach)?;
                let probe = if name == "edge" {
                    Probe::Edge(reach)
                } else {
                    Probe::Cavity(reach)
                };
                let k = self.probes.iter().position(|p| *p == probe);
                let k = match k {
                    Some(k) => k,
                    None if self.probes.len() >= 6 => {
                        let m = "at most 6 different edge() and cavity()";
                        return Err(m.to_owned().into());
                    }
                    None => {
                        self.probes.push(probe);
                        self.probes.len() - 1
                    }
                };
                let kind = Kind {
                    wide: false,
                    wind: NOTHING,
                };
                self.add(Step::Probe(k), kind)
            }
            _ => Err(format!("there is no function '{name}'; there are: {FUNCTIONS}").into()),
        }
    }
}

fn whole(v: DVec3) -> bool {
    (v - v.round()).abs().max_element() < 1e-7
}

#[cfg(test)]
mod tests {
    use super::*;

    const VARS: [Var; 2] = [
        Var {
            name: "uv",
            wide: true,
            wind: [DVec3::X, DVec3::Y],
        },
        Var {
            name: "t",
            wide: false,
            wind: [DVec3::ZERO; 2],
        },
    ];

    fn made(lets: &[(&str, &str)], text: &str) -> Result<Program, Fault> {
        let lets = lets
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect();
        let of = Setting {
            lets: &lets,
            vars: &VARS,
            seed: 3,
            reach: None,
        };
        compile(&of, &[("out", text, true)])
    }

    fn value(text: &str, uv: DVec3) -> DVec3 {
        let p = made(&[], text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        let mut room = Vec::new();
        p.run(1, &[vec![uv], vec![DVec3::splat(0.5)]], &[], &mut room);
        p.output(&room, 0, 0)
    }

    #[test]
    fn sums_follow_the_usual_order() {
        for (text, want) in [
            ("1 + 2 * 3", 7.0),
            ("(1 + 2) * 3", 9.0),
            ("2 ^ 3 ^ 2", 512.0),
            ("-2 ^ 2", -4.0),
            ("2 * -3 - -1", -5.0),
            ("deg(pi / 2)", 90.0),
            ("7 % 4", 3.0),
            ("-1 % 4", 3.0),
            ("1e2 + 1.5e-1 + .5", 100.65),
            ("uv.y * 10", 2.5),
            ("uv.x > 0.4 ? 5 : 6", 5.0),
            ("uv.x <= 0.4 ? 5 : 6", 6.0),
            ("uv.x > 1 || uv.y < 1 && t > 2 ? 5 : 6", 6.0),
            ("uv.x > 1 or uv.y < 1 and t < 2 ? 5 : 6", 5.0),
            ("!(uv.x > 1) + 1", 2.0),
            ("!!(uv.x > 1) + 1", 1.0),
            ("uv.x == 0.5 ? 5 : 6", 5.0),
            ("uv.x != 0.5 ? 5 : 6", 6.0),
            ("uv == vec3(0.5, 0.25, 0)", 1.0),
            ("uv == vec3(0.5, 0.2, 0)", 0.0),
            ("vec3(uv, 7) == vec3(0.5, 0.25, 7)", 1.0),
            ("vec3(7, uv) == vec3(7, 0.5, 0.25)", 1.0),
            ("smoothstep(0, 1, t)", 0.5),
            ("smoothstep(1, 0, 0.25)", 0.84375),
            ("mix(2, 4, t)", 3.0),
            ("atan2(1, 0) * 2", std::f64::consts::PI),
            ("atan(-1, -1) * 4", -3.0 * std::f64::consts::PI),
            ("clamp(9, 0, 1)", 1.0),
            ("length(vec3(2, 3, 6))", 7.0),
            ("dot(uv, vec2(2, 4))", 2.0),
            ("ramp(t, 0, 10, 0)", 10.0),
            ("pi", std::f64::consts::PI),
            ("1/0*uv.x", 0.0),
        ] {
            if text == "1/0*uv.x" {
                assert!(made(&[], text).is_err());
                continue;
            }
            let got = value(text, DVec3::new(0.5, 0.25, 0.0));
            assert!((got.x - want).abs() < 1e-9, "{text}: {got} {want}");
        }
        let c = value("#ff8000", DVec3::ZERO);
        assert!(c.x == 1.0 && (c.y - 0.2159).abs() < 1e-3 && c.z == 0.0);
        assert_eq!(
            value("uv.yx", DVec3::new(1.0, 2.0, 0.0)),
            DVec3::new(2.0, 1.0, 0.0)
        );
        assert_eq!(value("hsv(0.3333333333, 1, 1)", DVec3::ZERO).y, 1.0);
        let (red, white) = (blackbody(1500.0), blackbody(6500.0));
        assert!(red.x == 1.0 && red.z < 0.05 && white.min_element() > 0.99);
    }

    #[test]
    fn formulas_name_each_other_in_any_order() {
        let p = made(&[("a", "b * 2"), ("b", "t + 1")], "a + b").unwrap();
        let mut room = Vec::new();
        p.run(1, &[vec![DVec3::ZERO], vec![DVec3::ONE]], &[], &mut room);
        assert_eq!(p.output(&room, 0, 0).x, 6.0);
        assert_eq!(
            made(&[("a", "2 * 3")], "a").unwrap().constant(0),
            Some(DVec3::splat(6.0))
        );
    }

    #[test]
    fn faults_say_where_and_what() {
        for (lets, text, place, says) in [
            (vec![], "1 +", "out", "ends too early"),
            (vec![], "foo", "out", "no 'foo'"),
            (vec![], "noise", "out", "is a function"),
            (vec![], "foo(1)", "out", "no function"),
            (vec![], "mix(1, 2)", "out", "mix(a, b, share)"),
            (vec![], "(1", "out", "expected ')'"),
            (vec![], "1 2", "out", "does not fit"),
            (vec![], "#12", "out", "#rrggbb"),
            (vec![], "uv.q", "out", "no part"),
            (vec![], "noise(uv, t)", "out", "plain number"),
            (vec![], "edge()", "out", "name the mesh"),
            (vec![], "1 $ 2", "out", "no meaning"),
            (vec![], "1 | 2", "out", "there is '||'"),
            (vec![], "t = 2", "out", "there is '=='"),
            (vec![], "t > 2 ||", "out", "ends too early"),
            (vec![("a", "b"), ("b", "a")], "a", "b", "needs itself"),
            (vec![("a", "1 +")], "2", "a", "ends too early"),
        ] {
            let f = made(&lets, text).unwrap_err();
            assert!(
                f.place == place && f.message.contains(says),
                "{text}: {f:?}"
            );
        }
        for deep in [
            "(".repeat(5000),
            "-".repeat(5000),
            "2^".repeat(3000),
            "1?".repeat(3000),
        ] {
            assert!(made(&[], &deep).is_err());
        }
    }

    #[test]
    fn what_repeats_with_the_picture_is_known_and_does() {
        for (text, tiles) in [
            ("noise(uv * 4)", true),
            ("noise(uv * vec2(3, 7) + noise(uv * 2) * 0.4)", true),
            ("ridged(uv.yx * 5, 6)", true),
            ("cells(uv * 6)", true),
            ("cracks(uv * 6 + 0.3)", true),
            ("random(floor(uv * 8))", true),
            ("bricks(uv, 6)", true),
            ("sin(uv.x * 2 * pi * 3)", true),
            ("fract(uv.x * 4) + (uv.y * 6 % 2)", true),
            ("noise(uv * 4.5)", false),
            ("uv.x", false),
            ("sin(uv.x)", false),
            ("noise(uv * uv.x)", false),
        ] {
            let p = made(&[], text).unwrap();
            assert_eq!(p.tiles[0], tiles, "{text}");
            let mut worst = 0.0f64;
            for k in 0..200 {
                let r = |a: i64| noise::random([k, a, 0], 5);
                let q = DVec3::new(r(0), r(1), 0.0);
                let d = value(text, q) - value(text, q + DVec3::new(1.0, 1.0, 0.0));
                worst = worst.max(d.abs().max_element());
            }
            assert_eq!(worst < 1e-6, tiles, "{text}: {worst}");
        }
    }

    #[test]
    fn noise_uses_its_range() {
        for (text, low, high) in [
            ("noise(uv * 50)", 0.2, 0.8),
            ("ridged(uv * 50)", 0.3, 0.8),
            ("cracks(uv * 50)", 0.03, 0.4),
        ] {
            let mut v: Vec<f64> = (0..2000)
                .map(|k| {
                    let r = |a: i64| noise::random([k, a, 0], 5);
                    value(text, DVec3::new(r(0), r(1), 0.0)).x
                })
                .collect();
            v.sort_by(f64::total_cmp);
            println!("{text} {} {} {}", v[100], v[1000], v[1900]);
            assert!(v[100] < low + 0.15 && v[1900] > high - 0.15, "{text}");
        }
    }
}
