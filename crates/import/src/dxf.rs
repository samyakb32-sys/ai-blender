//! Drawings of CAD programs (DXF) as closed outlines, for cutting, milling and pulling into solids.

use glam::{DAffine2, DMat2, DVec2};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

/// What a drawing holds, in metres.
#[derive(Debug, Clone, Default)]
pub struct Outlines {
    /// Each closed by itself; the first point is not said again at the end.
    pub lines: Vec<Vec<DVec2>>,
    /// What was left out on purpose, and the unit if it is a guess.
    pub notes: Vec<String>,
    /// What may be wrong in the drawing.
    pub warnings: Vec<String>,
}

/// What to take from a drawing.
#[derive(Debug, Clone, Copy)]
pub struct Want<'a> {
    /// Only these layers, whatever they look like. Else all that are shown with full lines.
    pub layers: Option<&'a [String]>,
    /// Metres of one unit. Else as the file says, or millimetres.
    pub unit: Option<f64>,
    /// Corners round a circle.
    pub segments: u32,
}

const MOST_PIECES: usize = 100_000;
const MOST_POINTS: usize = 400_000;
const DEEPEST: usize = 16;
/// How the error about a wrong layer begins.
pub const NO_LAYER: &str = "nothing is on a layer";

/// Metres of a unit by its name.
pub fn unit(name: &str) -> Option<f64> {
    Some(match name.to_ascii_lowercase().as_str() {
        "mm" => 0.001,
        "cm" => 0.01,
        "dm" => 0.1,
        "m" => 1.0,
        "in" | "inch" => 0.0254,
        "ft" | "foot" => 0.3048,
        _ => return None,
    })
}

/// A thing in the file: its name and the numbered values that follow.
#[derive(Default)]
struct Thing<'a> {
    name: &'a str,
    of: Vec<(i32, &'a str)>,
}

impl Thing<'_> {
    fn text(&self, code: i32) -> Option<&str> {
        self.of.iter().find(|v| v.0 == code).map(|v| v.1)
    }

    fn get(&self, code: i32) -> Option<f64> {
        let v: f64 = self.text(code)?.parse().ok()?;
        v.is_finite().then_some(v)
    }

    fn num(&self, code: i32, usual: f64) -> f64 {
        self.get(code).unwrap_or(usual)
    }

    fn flags(&self) -> i64 {
        self.num(70, 0.0) as i64
    }

    fn point(&self, code: i32) -> DVec2 {
        DVec2::new(self.num(code, 0.0), self.num(code + 10, 0.0))
    }

    fn all(&self, code: i32) -> Vec<f64> {
        let own = self.of.iter().filter(|v| v.0 == code);
        own.filter_map(|v| v.1.parse().ok())
            .filter(|v: &f64| v.is_finite())
            .collect()
    }

    fn points(&self, code: i32) -> Vec<DVec2> {
        let (x, y) = (self.all(code), self.all(code + 10));
        x.into_iter().zip(y).map(DVec2::from).collect()
    }

    fn layer(&self) -> &str {
        self.text(8).unwrap_or("0")
    }

    /// Seen from behind, x runs the other way. None: it does not lie flat.
    fn side(&self) -> Option<DAffine2> {
        let n = [(210, 0.0), (220, 0.0), (230, 1.0)].map(|(c, v)| self.num(c, v));
        if n[0].abs() > 1e-6 || n[1].abs() > 1e-6 || n[2] == 0.0 {
            return None;
        }
        Some(DAffine2::from_scale(DVec2::new(n[2].signum(), 1.0)))
    }
}

#[derive(Default)]
struct Block<'a> {
    base: DVec2,
    things: Vec<Thing<'a>>,
}

#[derive(Default)]
struct Layer {
    hidden: bool,
    dashed: bool,
}

#[derive(Default)]
struct File<'a> {
    unit: Option<i64>,
    layers: BTreeMap<String, Layer>,
    blocks: BTreeMap<String, Block<'a>>,
    things: Vec<Thing<'a>>,
}

const BINARY: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";

/// A binary DXF as the text it stands for.
fn unpacked(bytes: &[u8]) -> Result<String, String> {
    fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
        let (own, more) = (rest.split_at_checked(n)).ok_or("the binary DXF breaks off")?;
        *rest = more;
        Ok(own)
    }
    fn array<const N: usize>(rest: &mut &[u8]) -> Result<[u8; N], String> {
        let mut out = [0; N];
        out.copy_from_slice(take(rest, N)?);
        Ok(out)
    }
    let mut rest = bytes;
    // It starts with code 0, in one byte up to release 12 and in two since.
    let wide = rest.get(1) == Some(&0);
    let mut out = String::with_capacity(bytes.len() * 2);
    while !rest.is_empty() {
        let code = if wide {
            i16::from_le_bytes(array(&mut rest)?)
        } else {
            match take(&mut rest, 1)?[0] {
                255 => i16::from_le_bytes(array(&mut rest)?),
                c => i16::from(c),
            }
        };
        let value = match code {
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
                f64::from_le_bytes(array(&mut rest)?).to_string()
            }
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                i16::from_le_bytes(array(&mut rest)?).to_string()
            }
            90..=99 | 420..=429 | 440..=459 | 1071 => {
                i32::from_le_bytes(array(&mut rest)?).to_string()
            }
            160..=169 => i64::from_le_bytes(array(&mut rest)?).to_string(),
            290..=299 => take(&mut rest, 1)?[0].to_string(),
            310..=319 | 1004 => {
                let n = take(&mut rest, 1)?[0];
                take(&mut rest, usize::from(n))?;
                continue;
            }
            0..=9
            | 100..=109
            | 300..=309
            | 320..=369
            | 390..=399
            | 410..=419
            | 430..=439
            | 470..=481
            | 999..=1009 => {
                let n = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
                let own = take(&mut rest, n)?;
                rest = rest.get(1..).unwrap_or_default();
                letters(own).replace(['\r', '\n'], " ")
            }
            _ => {
                return Err(format!(
                    "the binary DXF holds a value of unknown kind ({code})"
                ))
            }
        };
        out.push_str(&format!("{code}\n{value}\n"));
    }
    Ok(out)
}

/// Text as UTF-8, or as older programs in the west wrote it.
fn letters(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(t) => t.to_owned(),
        Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
    }
}

/// Letters written as `\U+00C4`.
fn spelled(text: String) -> String {
    let mut parts = text.split("\\U+");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for p in parts {
        let c = p.get(..4).and_then(|h| u32::from_str_radix(h, 16).ok());
        match c.and_then(char::from_u32).filter(|c| !c.is_control()) {
            Some(c) => {
                out.push(c);
                out.push_str(&p[4..]);
            }
            None => {
                out.push_str("\\U+");
                out.push_str(p);
            }
        }
    }
    out
}

fn read_file(text: &str) -> Result<File<'_>, String> {
    let mut all: Vec<Thing> = Vec::new();
    let mut lines = text.lines();
    let mut unit = None;
    let mut asked = false;
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        let Ok(code) = code.trim().parse::<i32>() else {
            if all.is_empty() {
                return Err("it is not a DXF file".into());
            }
            return Err(format!("a line that should hold a number says {code:.40?}"));
        };
        let value = value.trim();
        match code {
            0 => all.push(Thing {
                name: value,
                of: Vec::new(),
            }),
            9 => asked = value == "$INSUNITS",
            70 if asked => {
                unit = value.parse().ok();
                asked = false;
            }
            999 => {}
            _ => {
                if let Some(t) = all.last_mut() {
                    t.of.push((code, value));
                }
            }
        }
    }
    if !all.iter().any(|t| t.name == "SECTION") {
        return Err("it is not a DXF file".into());
    }
    let mut file = File {
        unit,
        ..File::default()
    };
    let mut section = String::new();
    let mut block: Option<(String, Block)> = None;
    for t in all {
        match (section.as_str(), t.name) {
            (_, "SECTION") => section = t.text(2).unwrap_or_default().to_owned(),
            (_, "ENDSEC") => section.clear(),
            ("TABLES", "LAYER") => {
                let of = Layer {
                    hidden: t.flags() & 1 != 0 || t.num(62, 7.0) < 0.0,
                    dashed: t.text(6).is_some_and(is_dashed),
                };
                let name = t.text(2).unwrap_or("0");
                file.layers.insert(name.to_lowercase(), of);
            }
            ("BLOCKS", "BLOCK") => {
                let of = Block {
                    base: t.point(10),
                    things: Vec::new(),
                };
                block = Some((t.text(2).unwrap_or_default().to_lowercase(), of));
            }
            ("BLOCKS", "ENDBLK") => file.blocks.extend(block.take()),
            ("BLOCKS", _) => {
                if let Some((_, b)) = &mut block {
                    b.things.push(t);
                }
            }
            ("ENTITIES", _) => file.things.push(t),
            _ => {}
        }
    }
    Ok(file)
}

fn is_dashed(name: &str) -> bool {
    let full = ["CONTINUOUS", "BYLAYER", "BYBLOCK", ""];
    !full.iter().any(|f| name.eq_ignore_ascii_case(f))
}

/// One drawn piece, before it is made of straight steps.
enum Shape {
    /// Corners, each with the bulge of the way to the next.
    Poly(Vec<(DVec2, f64)>, bool),
    /// Middle, the two half axes, from and to where.
    Round(DVec2, DVec2, DVec2, f64, f64),
    Spline(Spline),
}

struct Spline {
    degree: usize,
    knots: Vec<f64>,
    /// With their weights.
    points: Vec<(DVec2, f64)>,
}

impl Spline {
    fn of(t: &Thing) -> Option<Spline> {
        let points = t.points(10);
        if points.is_empty() {
            return Spline::through(&t.points(11));
        }
        let degree = t.num(71, 3.0) as usize;
        let (knots, weights) = (t.all(40), t.all(41));
        let n = points.len();
        let good = (1..=10).contains(&degree)
            && n > degree
            && knots.len() == n + degree + 1
            && knots.windows(2).all(|k| k[0] <= k[1])
            && (weights.is_empty() || weights.len() == n && weights.iter().all(|w| *w > 0.0));
        let weights = weights.into_iter().chain(std::iter::repeat(1.0));
        good.then(|| Spline {
            degree,
            knots,
            points: points.into_iter().zip(weights).collect(),
        })
    }

    /// A curve with even bends through points, as programs draw them that store only these.
    fn through(p: &[DVec2]) -> Option<Spline> {
        let mut p = p.to_vec();
        p.dedup();
        let n = p.len();
        if n < 2 {
            return None;
        }
        let mut at = vec![0.0];
        for w in p.windows(2) {
            at.push(at[at.len() - 1] + w[0].distance(w[1]));
        }
        let round = n > 3 && p[0].distance(p[n - 1]) < at[n - 1] * 1e-6;
        // Its slope at every point: bends meet evenly, the ends are straight.
        let gap = |i: usize| at[i + 1] - at[i];
        let rise = |i: usize| (p[i + 1] - p[i]) / gap(i);
        let mut slope: Vec<DVec2> = (0..n).map(|i| rise(i.min(n - 2))).collect();
        for _ in 0..60 {
            for i in 0..n {
                let (a, b) = match i {
                    0 if round => (n - 2, 0),
                    0 => {
                        slope[0] = (rise(0) * 3.0 - slope[1]) / 2.0;
                        continue;
                    }
                    i if i == n - 1 && round => {
                        slope[i] = slope[0];
                        continue;
                    }
                    i if i == n - 1 => {
                        slope[i] = (rise(i - 1) * 3.0 - slope[i - 1]) / 2.0;
                        continue;
                    }
                    i => (i - 1, i),
                };
                let (ha, hb) = (gap(a), gap(b));
                let right = (rise(a) * hb + rise(b) * ha) * 3.0;
                slope[i] = (right - slope[a] * hb - slope[b + 1] * ha) / ((ha + hb) * 2.0);
            }
        }
        let (mut points, mut knots) = (vec![(p[0], 1.0)], vec![at[0]; 4]);
        for i in 0..n - 1 {
            let h = gap(i) / 3.0;
            points.push((p[i] + slope[i] * h, 1.0));
            points.push((p[i + 1] - slope[i + 1] * h, 1.0));
            points.push((p[i + 1], 1.0));
            knots.extend([at[i + 1]; 3]);
        }
        knots.push(at[n - 1]);
        Some(Spline {
            degree: 3,
            knots,
            points,
        })
    }

    /// Of the stretch between knots `k` and `k + 1`.
    fn at(&self, k: usize, t: f64) -> DVec2 {
        let d = self.degree;
        let mut of: Vec<(DVec2, f64)> = (0..=d)
            .map(|i| {
                let (p, w) = self.points[k - d + i];
                (p * w, w)
            })
            .collect();
        for r in 1..=d {
            for i in (r..=d).rev() {
                let (a, b) = (self.knots[k - d + i], self.knots[k + 1 + i - r]);
                let s = if b > a { (t - a) / (b - a) } else { 0.0 };
                let (p, q) = (of[i - 1], of[i]);
                of[i] = (p.0.lerp(q.0, s), p.1 + (q.1 - p.1) * s);
            }
        }
        of[d].0 / of[d].1
    }
}

/// How fine: the widest turn of a step, and how far it may leave the curve.
#[derive(Clone, Copy)]
struct Fine {
    turn: f64,
    off: f64,
}

impl Fine {
    fn steps(&self, radius: f64, turn: f64) -> usize {
        let flat = (1.0 - self.off / radius.max(1e-300)).clamp(-1.0, 1.0);
        let most = (2.0 * flat.acos()).clamp(TAU / 720.0, self.turn);
        ((turn.abs() / most - 1e-6).ceil() as usize).max(1)
    }
}

impl Shape {
    fn line(&self, at: &DAffine2, fine: Fine) -> Vec<DVec2> {
        let big = at.matrix2.determinant().abs().sqrt();
        let mut out = Vec::new();
        match self {
            Shape::Poly(of, closed) => {
                let n = of.len();
                for (i, (p, bulge)) in of.iter().enumerate() {
                    out.push(*p);
                    if i + 1 == n && !closed || *bulge == 0.0 {
                        continue;
                    }
                    let q = of[(i + 1) % n].0;
                    let (half, turn) = ((q - *p) / 2.0, bulge.atan() * 4.0);
                    let mid = *p + half + half.perp() * ((1.0 - bulge * bulge) / (2.0 * bulge));
                    let from = *p - mid;
                    let steps = fine.steps(from.length() * big, turn);
                    for k in 1..steps {
                        let a = DVec2::from_angle(turn * k as f64 / steps as f64);
                        out.push(mid + a.rotate(from));
                    }
                }
                if *closed && n > 0 {
                    out.push(of[0].0);
                }
            }
            Shape::Round(mid, x, y, from, turn) => {
                let steps = fine.steps(x.length().max(y.length()) * big, *turn);
                out.extend((0..=steps).map(|k| {
                    let (s, c) = (from + turn * k as f64 / steps as f64).sin_cos();
                    *mid + *x * c + *y * s
                }));
            }
            Shape::Spline(s) => {
                let n = s.points.len();
                for k in s.degree..n {
                    let (a, b) = (s.knots[k], s.knots[k + 1]);
                    if b <= a {
                        continue;
                    }
                    let steps = if s.degree == 1 { 1 } else { 32 };
                    let first = usize::from(!out.is_empty());
                    for j in first..=steps {
                        out.push(s.at(k, a + (b - a) * j as f64 / steps as f64));
                    }
                }
                out = thinned(out, fine, big);
            }
        }
        out.iter().map(|p| at.transform_point2(*p)).collect()
    }
}

/// Without the points that a longer step passes closely enough.
fn thinned(line: Vec<DVec2>, fine: Fine, big: f64) -> Vec<DVec2> {
    if line.len() < 3 {
        return line;
    }
    let (mut out, mut from) = (vec![line[0]], 0);
    while from + 1 < line.len() {
        let mut to = from + 1;
        let mut turn = 0.0;
        while to + 1 < line.len() {
            turn += (line[to] - line[to - 1])
                .angle_to(line[to + 1] - line[to])
                .abs();
            let (a, along) = (line[from], line[to + 1] - line[from]);
            let long = along.length();
            let near = |p: &DVec2| ((*p - a).perp_dot(along)).abs() * big <= fine.off * long;
            if !turn.is_finite() || turn > fine.turn || !line[from + 1..=to].iter().all(near) {
                break;
            }
            to += 1;
        }
        out.push(line[to]);
        from = to;
    }
    out
}

/// Walks through the drawing and its blocks.
struct Walk<'a> {
    file: &'a File<'a>,
    want: Want<'a>,
    shapes: Vec<(Shape, DAffine2)>,
    /// The borders of filled areas, each of some pieces.
    fills: Vec<(Vec<Shape>, DAffine2)>,
    /// What is not taken, and how many.
    left: BTreeMap<&'static str, usize>,
    /// Layers with something on them.
    seen: BTreeSet<String>,
    visits: usize,
}

impl Walk<'_> {
    fn leave(&mut self, what: &'static str) {
        *self.left.entry(what).or_default() += 1;
    }

    /// If it is to be drawn: not hidden, and no helping line.
    fn shown(&mut self, t: &Thing, layer: &str) -> bool {
        self.seen.insert(layer.to_owned());
        if let Some(only) = self.want.layers {
            return only.iter().any(|l| l.eq_ignore_ascii_case(layer));
        }
        let of = self.file.layers.get(&layer.to_lowercase());
        if t.num(60, 0.0) != 0.0 || of.is_some_and(|l| l.hidden) {
            self.leave("hidden pieces");
            return false;
        }
        let kind = t.text(6).filter(|k| !k.eq_ignore_ascii_case("BYLAYER"));
        if kind.map_or(of.is_some_and(|l| l.dashed), is_dashed) {
            self.leave("dashed or centre lines");
            return false;
        }
        true
    }

    fn things(
        &mut self,
        of: &[Thing],
        at: DAffine2,
        above: &str,
        deep: usize,
    ) -> Result<(), String> {
        let mut k = 0;
        while k < of.len() {
            let t = &of[k];
            k += 1;
            self.visits += 1;
            if self.visits > MOST_PIECES * 4 || self.shapes.len() > MOST_PIECES {
                return Err(format!("it holds more than {MOST_PIECES} lines"));
            }
            // The corners of an old polyline are things of their own.
            let own = k;
            if t.name == "POLYLINE" {
                while k < of.len() && of[k].name == "VERTEX" {
                    k += 1;
                }
            }
            if matches!(t.name, "SEQEND" | "ATTRIB" | "VERTEX") || t.num(67, 0.0) == 1.0 {
                continue;
            }
            let layer = match t.layer() {
                "0" => above,
                l => l,
            };
            if t.name == "INSERT" {
                self.insert(t, at, layer, deep)?;
                continue;
            }
            let shape = match t.name {
                "LINE" => Shape::Poly(vec![(t.point(10), 0.0), (t.point(11), 0.0)], false),
                "CIRCLE" | "ARC" => {
                    let (r, mut from, mut turn) = (t.num(40, 0.0), 0.0, TAU);
                    if t.name == "ARC" {
                        let (a, z) = (t.num(50, 0.0).to_radians(), t.num(51, 360.0).to_radians());
                        (from, turn) = (a, (z - a).rem_euclid(TAU));
                        if turn < 1e-12 {
                            turn = TAU;
                        }
                    }
                    if r <= 0.0 {
                        continue;
                    }
                    Shape::Round(t.point(10), DVec2::X * r, DVec2::Y * r, from, turn)
                }
                "ELLIPSE" => {
                    let side = t.num(230, 1.0).signum();
                    let (x, a) = (t.point(11), t.num(41, 0.0));
                    let mut turn = (t.num(42, TAU) - a).rem_euclid(TAU);
                    if turn < 1e-9 {
                        turn = TAU;
                    }
                    Shape::Round(t.point(10), x, x.perp() * t.num(40, 1.0) * side, a, turn)
                }
                "LWPOLYLINE" => Shape::Poly(light(t), t.flags() & 1 != 0),
                "POLYLINE" if t.flags() & (16 | 64) == 0 => {
                    let corners = of[own..k].iter().filter(|v| v.flags() & 16 == 0);
                    let corners = corners.map(|v| (v.point(10), v.num(42, 0.0)));
                    Shape::Poly(corners.collect(), t.flags() & 1 != 0)
                }
                "SPLINE" => match Spline::of(t) {
                    Some(s) => Shape::Spline(s),
                    None => {
                        self.leave("broken curves");
                        continue;
                    }
                },
                "HATCH" | "SOLID" | "TRACE" => {
                    // Counted in any case: most only fill what has an outline.
                    self.leave("filled areas");
                    if let Some(s) = t.side().filter(|_| self.shown(t, layer)) {
                        let borders = match t.name {
                            "HATCH" => hatched(t),
                            _ => {
                                let of = [10, 11, 13, 12].map(|c| (t.point(c), 0.0));
                                vec![vec![Shape::Poly(of.to_vec(), true)]]
                            }
                        };
                        let count: usize = self.fills.iter().map(|f| f.0.len()).sum();
                        if count + borders.len() > MOST_PIECES {
                            return Err(format!("it holds more than {MOST_PIECES} lines"));
                        }
                        (self.fills).extend(borders.into_iter().map(|b| (b, at * s)));
                    }
                    continue;
                }
                name => {
                    self.leave(match name {
                        "TEXT" | "MTEXT" | "ATTDEF" => "texts",
                        "DIMENSION" | "ARC_DIMENSION" | "LEADER" | "MULTILEADER" | "MLEADER"
                        | "TOLERANCE" => "sizes and notes",
                        "WIPEOUT" => "filled areas",
                        "POINT" | "VIEWPORT" | "XLINE" | "RAY" => continue,
                        "3DSOLID" | "BODY" | "REGION" | "SURFACE" | "3DFACE" | "MESH"
                        | "POLYLINE" => "3D bodies and faces",
                        _ => "things of other kinds",
                    });
                    continue;
                }
            };
            if !self.shown(t, layer) {
                continue;
            }
            let side = match t.name {
                "LINE" | "ELLIPSE" | "SPLINE" => Some(DAffine2::IDENTITY),
                _ => t.side(),
            };
            match side {
                Some(s) => self.shapes.push((shape, at * s)),
                None => self.leave("pieces that stand on edge"),
            }
        }
        Ok(())
    }

    fn insert(&mut self, t: &Thing, at: DAffine2, layer: &str, deep: usize) -> Result<(), String> {
        let name = t.text(2).unwrap_or_default().to_lowercase();
        let file = self.file;
        let (Some(block), Some(side)) = (file.blocks.get(&name), t.side()) else {
            self.leave("blocks that are not there");
            return Ok(());
        };
        if deep >= DEEPEST {
            return Err(format!("blocks lie more than {DEEPEST} deep in each other"));
        }
        // A hidden layer hides what hangs on it.
        let of = file.layers.get(&layer.to_lowercase());
        if self.want.layers.is_none() && (of.is_some_and(|l| l.hidden) || t.num(60, 0.0) != 0.0) {
            self.leave("hidden pieces");
            return Ok(());
        }
        let turn = DMat2::from_angle(t.num(50, 0.0).to_radians());
        let size = DVec2::new(t.num(41, 1.0), t.num(42, 1.0));
        let count = [70, 71].map(|c| t.num(c, 1.0).clamp(1.0, 10_000.0) as usize);
        for (r, c) in (0..count[1]).flat_map(|r| (0..count[0]).map(move |c| (r, c))) {
            let step = DVec2::new(t.num(44, 0.0) * c as f64, t.num(45, 0.0) * r as f64);
            let own = DAffine2::from_mat2_translation(
                turn * DMat2::from_diagonal(size),
                t.point(10) + turn * step,
            ) * DAffine2::from_translation(-block.base);
            self.visits += 1;
            self.things(&block.things, at * side * own, layer, deep + 1)?;
        }
        Ok(())
    }
}

/// The corners of a light polyline: each x begins a new one.
fn light(t: &Thing) -> Vec<(DVec2, f64)> {
    let mut out: Vec<(DVec2, f64)> = Vec::new();
    for (code, v) in &t.of {
        let v = v.parse().unwrap_or(0.0);
        match (code, out.last_mut()) {
            (10, _) => out.push((DVec2::new(v, 0.0), 0.0)),
            (20, Some(p)) => p.0.y = v,
            (42, Some(p)) => p.1 = v,
            _ => {}
        }
    }
    out
}

/// The borders of a hatch, each of one or more pieces.
fn hatched(t: &Thing) -> Vec<Vec<Shape>> {
    let mut out: Vec<Vec<Shape>> = Vec::new();
    let from = t.of.iter().position(|v| v.0 == 91).unwrap_or(t.of.len());
    let mut of = t.of[from..].iter().copied().peekable();
    while let Some((code, value)) = of.next() {
        match code {
            75 => break,
            92 => {}
            _ => continue,
        }
        let kind = value.parse::<i64>().unwrap_or(0);
        let mut shapes = Vec::new();
        if kind & 2 != 0 {
            let mut own = Thing::default();
            while let Some(v) = of.next_if(|v| !matches!(v.0, 75 | 92 | 97)) {
                own.of.push(v);
            }
            shapes.push(Shape::Poly(light(&own), true));
        } else {
            // Each piece begins with its kind.
            while let Some(v) = of.next_if(|v| matches!(v.0, 72 | 93)) {
                if v.0 == 93 {
                    continue;
                }
                let mut own = Thing {
                    name: v.1,
                    of: Vec::new(),
                };
                let curve = v.1 == "4";
                while let Some(v) = of.next_if(|v| {
                    let ends = matches!(v.0, 72 | 75 | 92) || (v.0 == 97 && !curve);
                    // After a curve 97 may count points it goes through, or what it came from.
                    !ends && v.0 != 330
                }) {
                    own.of.push(v);
                }
                shapes.extend(edge(&own));
            }
        }
        // Borders of texts are no areas.
        if kind & 8 == 0 && !shapes.is_empty() {
            out.push(shapes);
        }
    }
    out
}

/// A piece of a hatch's border; the name is its kind.
fn edge(t: &Thing) -> Option<Shape> {
    let round = |x: DVec2, ratio: f64| {
        let back = t.num(73, 1.0) == 0.0;
        // Angles as seen from the middle, not along the curve.
        let along = |deg: f64| {
            let a = deg.to_radians();
            let p = (a.sin() / ratio).atan2(a.cos());
            p + ((a - p) / TAU).round() * TAU
        };
        let (a, z) = (along(t.num(50, 0.0)), along(t.num(51, 360.0)));
        let mut turn = (z - a).rem_euclid(TAU);
        if turn < 1e-9 || TAU - turn < 1e-9 {
            turn = TAU;
        }
        let from = if back { -a - turn } else { a };
        let whole = x.length() > 0.0 && ratio > 0.0;
        whole.then(|| Shape::Round(t.point(10), x, x.perp() * ratio, from, turn))
    };
    match t.name {
        "1" => Some(Shape::Poly(
            vec![(t.point(10), 0.0), (t.point(11), 0.0)],
            false,
        )),
        "2" => round(DVec2::X * t.num(40, 0.0), 1.0),
        "3" => round(t.point(11), t.num(40, 1.0)),
        "4" => {
            // As a curve of its own says it.
            let of = t.of.iter().filter_map(|(c, v)| match c {
                94 => Some((71, *v)),
                42 => Some((41, *v)),
                10 | 20 | 11 | 21 | 40 => Some((*c, *v)),
                _ => None,
            });
            let own = Thing {
                name: "SPLINE",
                of: of.collect(),
            };
            Spline::of(&own).map(Shape::Spline)
        }
        _ => None,
    }
}

/// The closed outlines of a drawing.
pub fn read(bytes: &[u8], want: Want) -> Result<Outlines, String> {
    if bytes.starts_with(b"AC10") {
        return Err("it is a DWG file; save it as DXF".into());
    }
    let text = spelled(match bytes.strip_prefix(BINARY) {
        Some(rest) => unpacked(rest)?,
        None => letters(bytes),
    });
    let file = read_file(text.trim_start_matches('\u{feff}'))?;
    let mut notes = Vec::new();
    let known = match file.unit {
        Some(1) => Some(0.0254),
        Some(2) => Some(0.3048),
        Some(4) => Some(0.001),
        Some(5) => Some(0.01),
        Some(6) => Some(1.0),
        Some(8) => Some(2.54e-8),
        Some(9) => Some(2.54e-5),
        Some(10) => Some(0.9144),
        Some(13) => Some(1e-6),
        Some(14) => Some(0.1),
        _ => None,
    };
    let unit = want.unit.or(known).unwrap_or_else(|| {
        notes.push("the file names no unit; taken as millimetres (say `unit` if not)".to_owned());
        0.001
    });
    let mut walk = Walk {
        file: &file,
        want,
        shapes: Vec::new(),
        fills: Vec::new(),
        left: BTreeMap::new(),
        seen: BTreeSet::new(),
        visits: 0,
    };
    walk.things(
        &file.things,
        DAffine2::from_scale(DVec2::splat(unit)),
        "0",
        0,
    )?;
    let seen: Vec<&str> = walk.seen.iter().take(20).map(String::as_str).collect();
    let seen = seen.join("`, `");
    for l in want.layers.into_iter().flatten() {
        if !walk.seen.iter().any(|s| s.eq_ignore_ascii_case(l)) {
            return Err(format!("{NO_LAYER} `{l}`; there are `{seen}`"));
        }
    }

    let turn = TAU / f64::from(want.segments.max(3));
    // A rough look first: how fine depends on how large it is.
    let rough = Fine {
        turn: TAU / 16.0,
        off: f64::INFINITY,
    };
    let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
    let fills = (walk.fills.iter()).flat_map(|(f, at)| f.iter().map(move |s| (s, at)));
    let drawn = walk.shapes.iter().map(|(s, at)| (s, at));
    for p in drawn.chain(fills).flat_map(|(s, at)| s.line(at, rough)) {
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    let size = (hi - lo).length();
    let left = |walk: &Walk, notes: &mut Vec<String>| {
        if !walk.left.is_empty() {
            let of: Vec<String> = walk.left.iter().map(|(k, n)| format!("{n} {k}")).collect();
            notes.push(format!("left out: {}", of.join(", ")));
        }
    };
    let none = walk.shapes.is_empty() && walk.fills.is_empty();
    if none || !size.is_finite() || size <= 0.0 {
        left(&walk, &mut notes);
        let why = notes.last().map(|n| format!(" ({n})")).unwrap_or_default();
        return Err(format!("it holds no lines to make an outline of{why}"));
    }
    let fine = Fine {
        turn,
        off: size * 2e-4,
    };
    let mut total = 0;
    let mut straight = |s: &Shape, at: &DAffine2| {
        let mut l = s.line(at, fine);
        l.dedup();
        total += l.len();
        if total > MOST_POINTS {
            return Err(format!("it has more than {MOST_POINTS} points"));
        }
        let good = l.len() > 1 && l.iter().all(|p| p.is_finite());
        Ok(good.then_some(l))
    };
    let mut pieces: Vec<Vec<DVec2>> = Vec::new();
    for (s, at) in &walk.shapes {
        pieces.extend(straight(s, at)?);
    }
    let near = size * 1e-7;
    let (mut lines, mut told) = joined(once(pieces, near), size);
    if lines.is_empty() && !walk.fills.is_empty() {
        // Nothing but filled areas: their borders are what is meant.
        for (shapes, at) in &walk.fills {
            let mut own = Vec::new();
            for s in shapes {
                own.extend(straight(s, at)?);
            }
            lines.extend(joined(own, size).0);
        }
        lines = once(lines, near);
        if !lines.is_empty() {
            walk.left.remove("filled areas");
            notes.push("no outline is drawn; taken from the borders of filled areas".to_owned());
        }
    }
    left(&walk, &mut notes);
    if lines.is_empty() {
        told.extend(notes);
        let why = told.join("; ");
        return Err(format!("no line in it closes ({why}); layers: `{seen}`"));
    }
    Ok(Outlines {
        lines,
        notes,
        warnings: told,
    })
}

/// Each line once, also where it is drawn twice on the same spot.
fn once(pieces: Vec<Vec<DVec2>>, near: f64) -> Vec<Vec<DVec2>> {
    let spot = |p: DVec2| {
        let q = (p / near).round();
        (q.x as i64, q.y as i64)
    };
    let mut seen = BTreeSet::new();
    let mut out = pieces;
    out.retain(|l| {
        let n = l.len();
        let (a, z) = (spot(l[0]), spot(l[n - 1]));
        // A circle may begin elsewhere: its box and length tell.
        let (lo, hi) = l
            .iter()
            .fold((l[0], l[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let long: f64 = l.windows(2).map(|w| w[0].distance(w[1])).sum();
        let ends = if a == z { (a, a) } else { (a.min(z), a.max(z)) };
        let ends = if a == z { None } else { Some(ends) };
        seen.insert((ends, spot(lo), spot(hi), (long / near).round() as i64))
    });
    out
}

/// Lines that meet become outlines; what stays open is counted.
fn joined(pieces: Vec<Vec<DVec2>>, size: f64) -> (Vec<Vec<DVec2>>, Vec<String>) {
    // Ends this far apart were meant to meet.
    let reach = size * 1e-3;
    let (exact, mut notes) = (size * 1e-6, Vec::new());
    let mut out = Vec::new();
    let mut open: Vec<Vec<DVec2>> = Vec::new();
    for mut l in pieces {
        if l.len() > 2 && l[0].distance(l[l.len() - 1]) <= exact {
            l.pop();
            out.push(l);
        } else {
            open.push(l);
        }
    }
    // Ends 2k and 2k + 1 are of piece k.
    let end = |e: usize| {
        let l = &open[e / 2];
        if e.is_multiple_of(2) {
            l[0]
        } else {
            l[l.len() - 1]
        }
    };
    let cell = |p: DVec2| ((p.x / reach).floor() as i64, (p.y / reach).floor() as i64);
    let mut grid: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for e in 0..open.len() * 2 {
        grid.entry(cell(end(e))).or_default().push(e);
    }
    let long: Vec<f64> = (open.iter())
        .map(|l| l.windows(2).map(|w| w[0].distance(w[1])).sum())
        .collect();
    let mut near: Vec<Vec<(f64, usize)>> = vec![Vec::new(); open.len() * 2];
    for (e, of) in near.iter_mut().enumerate() {
        let (p, (x, y)) = (end(e), cell(end(e)));
        for c in (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, y + j))) {
            for &f in grid.get(&c).into_iter().flatten() {
                let d = p.distance(end(f));
                let own = e / 2 == f / 2;
                if f != e && d <= reach && (!own || long[e / 2] > d * 8.0) && of.len() < 32 {
                    of.push((if d <= exact { 0.0 } else { d }, f));
                }
            }
        }
    }
    // What hangs loose at an end goes first, so that it does not lead an outline astray.
    let mut gone = vec![false; open.len()];
    loop {
        let loose = |k: usize| (0..2).any(|s| !near[2 * k + s].iter().any(|n| !gone[n.1 / 2]));
        let found: Vec<usize> = (0..open.len()).filter(|&k| !gone[k] && loose(k)).collect();
        if found.is_empty() {
            break;
        }
        found.into_iter().for_each(|k| gone[k] = true);
    }
    let forks = (near.iter().enumerate())
        .filter(|(e, n)| {
            !gone[e / 2] && n.iter().filter(|n| n.0 == 0.0 && !gone[n.1 / 2]).count() > 1
        })
        .map(|(e, _)| end(e))
        .next();
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (e, of) in near.iter().enumerate() {
        let of = of
            .iter()
            .filter(|n| e < n.1 && !gone[e / 2] && !gone[n.1 / 2]);
        pairs.extend(of.map(|n| (n.0, e, n.1)));
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let mut next: Vec<Option<usize>> = vec![None; open.len() * 2];
    let mut widest: f64 = 0.0;
    for (d, e, f) in pairs {
        if next[e].is_none() && next[f].is_none() {
            (next[e], next[f]) = (Some(f), Some(e));
            widest = widest.max(d);
        }
    }
    let mut done = gone.clone();
    let mut left = gone.iter().filter(|g| **g).count();
    for k in 0..open.len() {
        if done[k] {
            continue;
        }
        let (mut line, mut enter, mut count) = (Vec::new(), 2 * k, 0);
        let closed = loop {
            let of = enter / 2;
            if done[of] {
                break of == k;
            }
            done[of] = true;
            count += 1;
            let l = &open[of];
            // The last point is the first of the next piece.
            if enter.is_multiple_of(2) {
                line.extend(&l[..l.len() - 1]);
            } else {
                line.extend(l[1..].iter().rev());
            }
            match next[enter ^ 1] {
                Some(e) => enter = e,
                None => break false,
            }
        };
        if closed && line.len() > 2 {
            out.push(line);
        } else {
            left += count;
        }
    }
    if left > 0 {
        let at = (0..open.len() * 2).filter(|&e| next[e].is_none());
        let at = at.map(end).next().unwrap_or_default();
        notes.push(format!(
            "{left} lines do not close, such as at [{:.5}, {:.5}]",
            at.x, at.y
        ));
    }
    if let Some(p) = forks {
        notes.push(format!(
            "three or more lines meet at [{:.5}, {:.5}]; which of them go together is a guess",
            p.x, p.y
        ));
    }
    if widest > 0.0 {
        notes.push(format!("gaps of up to {widest:.6} m were closed"));
    }
    (out, notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine3d_geometry::extrude::area2;
    use std::f64::consts::PI;

    /// A drawing from `code value` pairs, one thing a line.
    fn file(head: &str, things: &str) -> String {
        let all = format!("0 SECTION 2 ENTITIES {things} 0 ENDSEC 0 EOF");
        let words: Vec<&str> = head
            .split_whitespace()
            .chain(all.split_whitespace())
            .collect();
        words.join("\n") + "\n"
    }

    const ALL: Want = Want {
        layers: None,
        unit: Some(1.0),
        segments: 720,
    };

    fn sizes(text: &str, want: Want) -> Vec<f64> {
        let lines = read(text.as_bytes(), want).unwrap().lines;
        let mut out: Vec<f64> = lines.iter().map(|l| area2(l).abs() / 2.0).collect();
        out.sort_by(f64::total_cmp);
        out
    }

    fn close(a: &[f64], b: &[f64]) {
        let near = |(a, b): (&f64, &f64)| (a - b).abs() < b * 1e-3;
        assert!(
            a.len() == b.len() && a.iter().zip(b).all(near),
            "{a:?} {b:?}"
        );
    }

    const SQUARE: &str = "0 LINE 10 0 20 0 11 4 21 0  0 LINE 10 4 20 4 11 4 21 0
        0 LINE 10 0 20 4 11 4 21 4  0 LINE 10 0 20 0 11 0 21 4";

    #[test]
    fn loose_lines_arcs_and_curves_close() {
        close(&sizes(&file("", SQUARE), ALL), &[16.0]);
        let round = "0 CIRCLE 10 1 20 1 40 2
            0 LWPOLYLINE 70 1 10 0 20 0 10 4 20 0 42 1 10 4 20 2 10 0 20 2 42 1
            0 ARC 10 9 20 0 40 3 50 0 51 180  0 LINE 10 6 20 0 11 12 21 0
            0 ELLIPSE 10 0 20 0 11 5 21 0 40 0.4 41 0 42 6.283185307179586";
        let want = [4.0 * PI, 8.0 + PI, 4.5 * PI, 10.0 * PI];
        let mut want = want.to_vec();
        want.sort_by(f64::total_cmp);
        close(&sizes(&file("", round), ALL), &want);
        let bow = "0 SPLINE 71 2 40 0 40 0 40 0 40 1 40 1 40 1
            10 0 20 0 10 3 20 6 10 6 20 0  0 LINE 10 0 20 0 11 6 21 0";
        close(&sizes(&file("", bow), ALL), &[12.0]);
    }

    #[test]
    fn untidy_drawings_still_close() {
        // Twice the same line, a loose end at a corner, a gap, a centre line, a hidden layer.
        let mess = format!(
            "{SQUARE} 0 LINE 10 4 20 0 11 0 21 0  0 LINE 10 4 20 4 11 9 21 9
             0 LINE 10 10 20 0 11 12 21 0  0 LINE 10 12.005 20 0 11 11 21 2
             0 LINE 10 11 20 2.004 11 10 21 0
             0 CIRCLE 6 CENTER 10 2 20 2 40 1  0 CIRCLE 8 Off 10 2 20 2 40 1.5"
        );
        let head = "0 SECTION 2 TABLES 0 LAYER 2 OFF 70 0 62 -7 0 ENDSEC";
        let text = file(head, &mess);
        let found = read(text.as_bytes(), ALL).unwrap();
        assert_eq!(found.lines.len(), 2, "{:?}", found.warnings);
        assert!(found.warnings[0].starts_with("1 lines do not close"));
        assert!(found.warnings[1].starts_with("gaps of up to 0.00"));
        assert_eq!(
            found.notes,
            ["left out: 1 dashed or centre lines, 1 hidden pieces"]
        );
        // Asked for by name it comes, hidden or not.
        let only = ["off".to_owned()];
        let want = Want {
            layers: Some(&only),
            ..ALL
        };
        close(&sizes(&text, want), &[PI * 2.25]);
    }

    #[test]
    fn blocks_turn_grow_and_repeat() {
        let head =
            "0 SECTION 2 BLOCKS 0 BLOCK 2 Key 10 1 20 0 0 CIRCLE 10 1 20 0 40 1 0 ENDBLK 0 ENDSEC";
        let put = "0 INSERT 2 KEY 10 5 20 5 41 2 42 2 50 90 70 3 71 2 44 10 45 20";
        let found = read(file(head, put).as_bytes(), ALL).unwrap().lines;
        assert_eq!(found.len(), 6);
        let (lo, hi) = found
            .iter()
            .flatten()
            .fold((DVec2::MAX, DVec2::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
        // Three along what was x go up, two along y go left.
        assert!(lo.distance(DVec2::new(-17.0, 3.0)) < 1e-3, "{lo}");
        assert!(hi.distance(DVec2::new(7.0, 27.0)) < 1e-3, "{hi}");
        // One that holds itself ends.
        let own = "0 SECTION 2 BLOCKS 0 BLOCK 2 A 0 INSERT 2 A 0 ENDBLK 0 ENDSEC";
        let e = read(file(own, "0 INSERT 2 A").as_bytes(), ALL).unwrap_err();
        assert!(e.contains("deep"), "{e}");
    }

    #[test]
    fn units_come_from_the_file() {
        let want = Want { unit: None, ..ALL };
        for (code, size) in [("1", 0.0254), ("4", 0.001), ("6", 1.0), ("0", 0.001)] {
            let head = format!("0 SECTION 2 HEADER 9 $INSUNITS 70 {code} 0 ENDSEC");
            close(
                &sizes(&file(&head, "0 CIRCLE 40 1"), want),
                &[PI * size * size],
            );
        }
    }

    #[test]
    fn filled_areas_count_where_nothing_is_outlined() {
        // A square with a round island; its border goes round backwards.
        let fill = "0 HATCH 10 0 20 0 30 0 70 1 71 0 91 2
            92 7 72 0 73 1 93 4 10 0 20 0 10 4 20 0 10 4 20 4 10 0 20 4 97 0
            92 16 93 1 72 2 10 2 20 2 40 1 50 0 51 360 73 0 97 0 75 1 76 1 98 0";
        close(&sizes(&file("", fill), ALL), &[PI, 16.0]);
        // Once there is an outline it only shows what is solid.
        close(&sizes(&file("", &format!("{fill} {SQUARE}")), ALL), &[16.0]);
        let solid = "0 SOLID 10 0 20 0 11 2 21 0 12 0 22 3 13 2 23 3";
        close(&sizes(&file("", solid), ALL), &[6.0]);
    }

    #[test]
    fn binary_files_and_old_letters() {
        let num = |c: i16, v: f64| [&c.to_le_bytes()[..], &v.to_le_bytes()].concat();
        let say = |c: i16, v: &[u8]| [&c.to_le_bytes()[..], v, b"\0"].concat();
        let mut all = BINARY.to_vec();
        for part in [
            say(0, b"SECTION"),
            say(2, b"ENTITIES"),
            say(0, b"CIRCLE"),
            say(8, b"Au\xdfen"),
            num(40, 2.0),
            say(0, b"ENDSEC"),
            say(0, b"EOF"),
        ] {
            all.extend(part);
        }
        let only = ["Au\u{df}en".to_owned()];
        let want = Want {
            layers: Some(&only),
            ..ALL
        };
        assert_eq!(read(&all, want).unwrap().lines.len(), 1);
        for n in BINARY.len()..all.len() {
            let _ = read(&all[..n], want);
        }
        let text = file("", "0 CIRCLE 8 Au\\U+00DFen 40 2");
        assert_eq!(read(text.as_bytes(), want).unwrap().lines.len(), 1);
    }

    #[test]
    fn what_cannot_be_used_says_why() {
        let e = |b: &[u8]| read(b, ALL).unwrap_err();
        assert!(e(b"").contains("not a DXF"));
        assert!(e(&[BINARY, b"\0\0SECTION\0\x0a\0abc"].concat()).contains("breaks off"));
        assert!(e(b"AC1027xx").contains("DWG"));
        assert!(e(file("", "").as_bytes()).contains("no lines"));
        let open = e(file("", "0 LINE 10 0 20 0 11 4 21 0").as_bytes());
        assert!(open.contains("no line in it closes"), "{open}");
    }
}
