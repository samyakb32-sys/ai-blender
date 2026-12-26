//! Drawn lines: ribbons with round ends, as wide as the pen presses, that grow along their way.

use crate::extrude::extrude;
use crate::flat::Area;
use crate::noise::noise;
use crate::{Face, Mesh};
use glam::{DVec2, DVec3};

/// How a pen draws.
#[derive(Debug, Clone, Copy)]
pub struct Pen {
    pub width: f64,
    /// How far from an end, in widths, a line gets thin.
    pub taper: f64,
    /// How much the width changes, 0 to 1.
    pub press: f64,
    /// How far lines stray, in widths.
    pub shake: f64,
    /// How long the picture on the line is, in widths.
    pub picture: f64,
    pub color: [f32; 3],
}

/// A corner of the mesh: how far along its line, and from its middle in half widths: ahead, to
/// the left and up.
#[derive(Debug, Clone, Copy)]
struct Corner {
    s: f64,
    off: DVec3,
}

/// A piece of a line without a sharp turn.
#[derive(Debug, Clone)]
struct Run {
    points: Vec<DVec3>,
    /// Between two points.
    step: f64,
    /// Where it begins on its line, and how long that is.
    from: f64,
    whole: f64,
    pen: Pen,
    /// Lies in a plane, as a ribbon.
    flat: bool,
    corners: Vec<Corner>,
}

/// Areas of colour that come one after the other.
#[derive(Debug, Clone)]
struct Patch {
    points: Vec<DVec3>,
}

#[derive(Debug, Clone)]
enum Part {
    /// The number of the line, which grows.
    Run(usize, Run),
    /// The number of the fill, and the share of it that is done before this part comes.
    Patch(usize, f64, Patch),
}

/// Lines and fills on their way to a mesh. Each has a number, and a share that is drawn.
#[derive(Debug, Clone, Default)]
pub struct Ink {
    parts: Vec<Part>,
    faces: Vec<Face>,
    colors: Vec<[f32; 3]>,
    /// Metres of each.
    lengths: Vec<f64>,
    seed: u64,
}

fn length(p: &[DVec3]) -> f64 {
    p.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// So many points, evenly spread along a line.
fn even(p: &[DVec3], pieces: usize) -> Vec<DVec3> {
    let whole = length(p);
    let mut out = Vec::with_capacity(pieces + 1);
    let (mut i, mut done) = (0, 0.0);
    for k in 0..=pieces {
        let want = whole * k as f64 / pieces as f64;
        while i + 2 < p.len() && done + p[i].distance(p[i + 1]) < want {
            done += p[i].distance(p[i + 1]);
            i += 1;
        }
        let d = p[i].distance(p[i + 1]).max(1e-12);
        out.push(p[i].lerp(p[i + 1], ((want - done) / d).clamp(0.0, 1.0)));
    }
    out
}

const CAP: usize = 6;

impl Run {
    fn half(&self, s: f64, seed: u64) -> f64 {
        let (pen, s) = (&self.pen, s + self.from);
        let end = s.min(self.whole - s).max(0.0);
        let far = (pen.taper * pen.width).min(self.whole * 0.4).max(1e-12);
        let thin = if pen.taper > 0.0 {
            0.25 + 0.75 * (1.0 - (1.0 - (end / far).min(1.0)).powi(2)).sqrt()
        } else {
            1.0
        };
        let at = DVec3::new(s / (pen.width * 9.0), 0.37, seed as f64 * 0.71);
        pen.width * 0.5 * thin * (1.0 + 0.8 * pen.press * noise(at, seed, None))
    }

    /// The line as the hand draws it this time.
    fn drawn(&self, seed: u64) -> Vec<DVec3> {
        let by = self.pen.shake * self.pen.width;
        let place = |(i, p): (usize, &DVec3)| {
            let s = (self.from + i as f64 * self.step) / (self.pen.width * 11.0);
            let of = |k: f64| {
                let q = DVec3::new(s, k, 0.5);
                noise(q, seed, None) + 0.35 * noise(q * 2.7, seed + 1, None)
            };
            let up = if self.flat { 0.0 } else { of(9.3) };
            *p + DVec3::new(of(1.3), of(5.3), up) * by
        };
        self.points.iter().enumerate().map(place).collect()
    }

    /// Its corners with the part between two places drawn.
    fn place(&self, seed: u64, (from, to): (f64, f64), out: &mut Vec<DVec3>) {
        let line = self.drawn(seed);
        let long = self.step * (line.len() - 1) as f64;
        let (from, to) = (from.clamp(0.0, long), to.clamp(0.0, long));
        let last = line.len() - 1;
        let at = |s: f64| {
            let x = s / self.step;
            let i = (x as usize).min(last - 1);
            let t = x - i as f64;
            let way = |i: usize| line[(i + 1).min(last)] - line[i.saturating_sub(1)];
            let way = way(i).lerp(way(i + 1), t).normalize_or(DVec3::X);
            let left = if self.flat || way.z.abs() < 0.95 {
                DVec3::Z.cross(way).normalize_or(DVec3::Y)
            } else {
                (DVec3::X - way * way.x).normalize_or(DVec3::Y)
            };
            (line[i].lerp(line[i + 1], t), way, left)
        };
        let gone = to - from < 1e-12;
        for c in &self.corners {
            let s = c.s.clamp(from, to);
            let (p, way, left) = at(s);
            let half = if gone {
                0.0
            } else {
                self.half(s, self.seed_of())
            };
            let up = way.cross(left);
            out.push(p + (way * c.off.x + left * c.off.y + up * c.off.z) * half);
        }
    }

    /// Lines differ, each stays the same.
    fn seed_of(&self) -> u64 {
        (self.whole * 1e4) as u64 % 9973
    }
}

impl Ink {
    pub fn new(seed: u64) -> Ink {
        Ink {
            seed,
            ..Ink::default()
        }
    }

    pub fn count(&self) -> usize {
        self.lengths.len()
    }

    /// Metres of a line, or what stands for them in a fill.
    pub fn length(&self, of: usize) -> f64 {
        self.lengths[of]
    }

    pub fn corners(&self) -> usize {
        self.colors.len()
    }

    /// Adds a line through points; `false` without two different ones. In space it is round.
    pub fn line(&mut self, points: &[DVec3], mut pen: Pen, tag: Option<&str>) -> bool {
        let mut p: Vec<DVec3> = Vec::with_capacity(points.len());
        for q in points {
            if p.last().is_none_or(|l| l.distance(*q) > pen.width * 1e-3) {
                p.push(*q);
            }
        }
        let whole = length(&p);
        if p.len() < 2 || !whole.is_finite() {
            return false;
        }
        if p[0].distance(p[p.len() - 1]) < pen.width {
            // A ring has no ends to get thin at.
            pen.taper = 0.0;
        }
        let number = self.lengths.len();
        self.lengths.push(whole);
        let flat = p.iter().all(|q| (q.z - p[0].z).abs() < 1e-9);
        let (mut from, mut done) = (0, 0.0);
        for i in 1..p.len() {
            let sharp = i + 1 == p.len()
                || (p[i] - p[i - 1])
                    .normalize_or_zero()
                    .dot((p[i + 1] - p[i]).normalize_or_zero())
                    < 0.72;
            if !sharp {
                continue;
            }
            let part = &p[from..=i];
            let long = length(part);
            let pieces = (long / pen.width).ceil().clamp(4.0, 600.0) as usize;
            let mut run = Run {
                points: even(part, pieces),
                step: long / pieces as f64,
                from: done,
                whole,
                pen,
                flat,
                corners: Vec::new(),
            };
            if flat {
                self.ribbon(&mut run, tag);
            } else {
                self.tube(&mut run, tag);
            }
            self.colors
                .extend(std::iter::repeat_n(pen.color, run.corners.len()));
            self.parts.push(Part::Run(number, run));
            (from, done) = (i, done + long);
        }
        true
    }

    fn face(&mut self, run: &Run, of: &[usize], tag: Option<&str>) {
        let first = self.colors.len();
        let uv = |i: &usize| {
            let c = run.corners[*i];
            let s = run.from + c.s + c.off.x * run.pen.width * 0.5 + run.seed_of() as f64;
            let u = s / (run.pen.width * run.pen.picture);
            [u as f32, (0.5 - 0.5 * c.off.y) as f32]
        };
        self.faces.push(Face {
            indices: of.iter().map(|i| (first + i) as u32).collect(),
            uvs: of.iter().map(uv).collect(),
            tag: tag.map(str::to_owned),
        });
    }

    fn ribbon(&mut self, run: &mut Run, tag: Option<&str>) {
        let n = run.points.len();
        let long = run.step * (n - 1) as f64;
        for i in 0..n {
            for side in [-1.0, 1.0] {
                run.corners.push(Corner {
                    s: i as f64 * run.step,
                    off: DVec3::new(0.0, side, 0.0),
                });
            }
        }
        for (s, turn) in [(0.0, 0.5), (long, -0.5)] {
            for k in 1..CAP {
                let a = (turn + k as f64 / CAP as f64) * std::f64::consts::PI;
                let off = DVec3::new(a.cos(), a.sin(), 0.0);
                run.corners.push(Corner { s, off });
            }
        }
        for i in 0..n - 1 {
            self.face(run, &[2 * i, 2 * i + 2, 2 * i + 3, 2 * i + 1], tag);
        }
        let mut cap = vec![1];
        cap.extend(2 * n..2 * n + CAP - 1);
        cap.push(0);
        self.face(run, &cap, tag);
        let mut cap = vec![2 * n - 2];
        cap.extend(2 * n + CAP - 1..2 * n + 2 * CAP - 2);
        cap.push(2 * n - 1);
        self.face(run, &cap, tag);
    }

    fn tube(&mut self, run: &mut Run, tag: Option<&str>) {
        const SIDES: usize = 8;
        let n = run.points.len();
        let long = run.step * (n - 1) as f64;
        // Rings, with a smaller one ahead of each end.
        let mut rings = vec![(0.0, -0.7, 0.7)];
        rings.extend((0..n).map(|i| (i as f64 * run.step, 0.0, 1.0)));
        rings.push((long, 0.7, 0.7));
        for (s, ahead, wide) in &rings {
            for k in 0..SIDES {
                let a = k as f64 / SIDES as f64 * std::f64::consts::TAU;
                let off = DVec3::new(*ahead, a.cos() * wide, a.sin() * wide);
                run.corners.push(Corner { s: *s, off });
            }
        }
        for r in 0..rings.len() - 1 {
            for k in 0..SIDES {
                let (a, b) = (r * SIDES + k, r * SIDES + (k + 1) % SIDES);
                self.face(run, &[a, b, b + SIDES, a + SIDES], tag);
            }
        }
        let first: Vec<usize> = (0..SIDES).rev().collect();
        self.face(run, &first, tag);
        let end = (rings.len() - 1) * SIDES;
        let last: Vec<usize> = (end..end + SIDES).collect();
        self.face(run, &last, tag);
    }

    /// Adds a colour within outlines at height `z`, which comes in slanting strips as long as
    /// `lengthy` metres of line take; `false` if they hold nothing.
    pub fn fill(
        &mut self,
        outlines: &[Vec<DVec2>],
        z: f64,
        (color, tag): ([f32; 3], Option<&str>),
        (lengthy, strips): (f64, usize),
    ) -> bool {
        let (slant, back) = (DVec2::from_angle(0.7), DVec2::from_angle(-0.7));
        let turned = outlines
            .iter()
            .map(|l| l.iter().map(|p| slant.rotate(*p)).collect())
            .collect();
        let area = Area::new(turned, true);
        let Some((lo, hi)) = area.bounds() else {
            return false;
        };
        let number = self.lengths.len();
        let fine = (hi - lo).max_element() * 1e-5;
        let mut any = false;
        for k in 0..strips {
            let x = |k: usize| lo.x + (hi.x - lo.x) * k as f64 / strips as f64;
            // A hair over the last one, so that nothing shows between them.
            let (a, b) = (x(k) - (x(1) - lo.x) * 0.01, x(k + 1));
            let strip = Area::new(
                vec![vec![
                    DVec2::new(a, lo.y - 1.0),
                    DVec2::new(b, lo.y - 1.0),
                    DVec2::new(b, hi.y + 1.0),
                    DVec2::new(a, hi.y + 1.0),
                ]],
                false,
            );
            let part = if strips == 1 {
                area.clone()
            } else {
                area.common(&strip)
            };
            let (regions, _) = part.regions(fine, |p| p);
            let Ok(solid) = extrude(&regions, 1.0, None) else {
                continue;
            };
            let front = |f: &&Face| f.tag.as_deref() == Some("front");
            let mut points = Vec::new();
            for f in solid.faces.iter().filter(front) {
                let first = self.colors.len() + points.len();
                for i in &f.indices {
                    let p = solid.positions[*i as usize];
                    let p = back.rotate(DVec2::new(p[0], p[1]));
                    points.push(p.extend(z));
                }
                self.faces.push(Face {
                    indices: (first..first + f.indices.len()).map(|i| i as u32).collect(),
                    uvs: vec![[0.0, 0.5]; f.indices.len()],
                    tag: tag.map(str::to_owned),
                });
            }
            if points.is_empty() {
                continue;
            }
            any = true;
            self.colors.extend(std::iter::repeat_n(color, points.len()));
            let share = (k as f64 + 1.0) / strips as f64;
            self.parts
                .push(Part::Patch(number, share, Patch { points }));
        }
        if any {
            self.lengths.push(lengthy);
        }
        any
    }

    /// Where all corners are. `shown` tells for each line which part of it is there, as shares of
    /// its length; `again` draws it anew with the same hand.
    pub fn at(&self, again: u64, shown: impl Fn(usize) -> (f64, f64)) -> Vec<DVec3> {
        let mut out = Vec::with_capacity(self.corners());
        for part in &self.parts {
            match part {
                Part::Run(n, run) => {
                    let (from, to) = shown(*n);
                    let on = |t: f64| t * self.lengths[*n] - run.from;
                    let seed = self.seed.wrapping_add(*n as u64 * 7919 + again * 104_729);
                    run.place(seed, (on(from), on(to)), &mut out);
                }
                Part::Patch(n, share, patch) => {
                    let (from, to) = shown(*n);
                    if *share <= to + 1e-9 && *share > from {
                        out.extend(&patch.points);
                    } else {
                        out.extend(std::iter::repeat_n(patch.points[0], patch.points.len()));
                    }
                }
            }
        }
        out
    }

    /// The place of the pen when so much of a line is drawn.
    pub fn tip(&self, again: u64, of: usize, share: f64) -> DVec3 {
        let mut last = DVec3::ZERO;
        for part in &self.parts {
            match part {
                Part::Run(n, run) if *n == of => {
                    let s = share * self.lengths[*n] - run.from;
                    if s < 0.0 {
                        break;
                    }
                    let seed = self.seed.wrapping_add(*n as u64 * 7919 + again * 104_729);
                    let line = run.drawn(seed);
                    let x = (s / run.step).min((line.len() - 1) as f64);
                    let i = (x as usize).min(line.len() - 2);
                    last = line[i].lerp(line[i + 1], x - i as f64);
                }
                Part::Patch(n, at, patch) if *n == of && *at <= share + 0.05 => {
                    // Up one strip and down the next.
                    let ends = patch.points.iter().copied();
                    let key = |p: &DVec3| p.y - p.x;
                    let up = (at * 24.0).round() as i64 % 2 == 0;
                    let pick = |a: DVec3, b: DVec3| if (key(&a) > key(&b)) == up { a } else { b };
                    last = ends.reduce(pick).unwrap_or(last);
                }
                _ => {}
            }
        }
        last
    }

    /// The mesh with everything drawn.
    pub fn mesh(&self) -> Mesh {
        Mesh {
            positions: self
                .at(0, |_| (0.0, 1.0))
                .iter()
                .map(|p| p.to_array())
                .collect(),
            faces: self.faces.clone(),
            colors: self.colors.clone(),
            smooth_deg: Some(60.0),
        }
    }
}

/// What a line leaves on the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trace {
    Pencil,
    Chalk,
    Brush,
}

/// How many widths of the line its picture is long.
pub const PICTURE: f64 = 16.0;

/// A white picture, wide and high, whose alpha is what a line leaves, the line going from left to
/// right. It repeats along the line.
pub fn trace(of: Trace) -> (Vec<u8>, u32, u32) {
    let (wide, high) = (1024u32, 64u32);
    let mut out = Vec::with_capacity((wide * high * 4) as usize);
    let step = |lo: f64, hi: f64, x: f64| {
        let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    for y in 0..high {
        for x in 0..wide {
            // In widths of the line.
            let u = (f64::from(x) + 0.5) / f64::from(wide) * PICTURE;
            let v = (f64::from(y) + 0.5) / f64::from(high);
            // Cells per width along and across.
            let n = |a: f64, b: f64, seed: u64| {
                let p = DVec3::new(u * a, v * b, 0.5);
                noise(p, seed, Some([(PICTURE * a) as i64, 1 << 20, 1 << 20]))
            };
            let edge = 1.0 - (2.0 * v - 1.0).abs();
            let a = match of {
                Trace::Pencil => {
                    let grain = 0.7 * n(6.0, 6.0, 1) + 0.6 * n(12.0, 12.0, 2);
                    0.92 * step(-0.55, 0.15, grain + 0.35 * step(0.0, 0.7, edge) - 0.15)
                        * step(0.0, 0.3, edge)
                }
                Trace::Chalk => {
                    let grain =
                        0.7 * n(5.0, 5.0, 3) + 0.7 * n(11.0, 11.0, 4) + 0.3 * n(1.0, 2.0, 5);
                    0.97 * step(-0.35, 0.05, grain + 0.5 * step(0.0, 0.8, edge) - 0.25)
                        * step(0.0, 0.12, edge)
                }
                Trace::Brush => {
                    let hairs = n(0.5, 14.0, 6) + 0.5 * n(1.0, 27.0, 7);
                    let dry = 0.5 * n(0.25, 2.0, 8);
                    step(-0.95, -0.35, hairs + dry + 0.35 * step(0.0, 0.8, edge))
                        * step(0.0, 0.08, edge)
                }
            };
            out.extend([255, 255, 255, (a * 255.0).round() as u8]);
        }
    }
    (out, wide, high)
}

/// Lines to and fro that shade an area, `gap` apart, each going on where the last one ended.
pub fn hatch(outlines: &[Vec<DVec2>], gap: f64, angle: f64) -> Vec<Vec<DVec2>> {
    let (slant, back) = (DVec2::from_angle(-angle), DVec2::from_angle(angle));
    let turned: Vec<Vec<DVec2>> = outlines
        .iter()
        .map(|l| l.iter().map(|p| slant.rotate(*p)).collect())
        .collect();
    let ys = turned.iter().flatten().map(|p| p.y);
    let (lo, hi) = ys.fold((f64::MAX, f64::MIN), |(l, h), y| (l.min(y), h.max(y)));
    let rows = ((hi - lo) / gap).floor();
    if rows.is_nan() || rows < 1.0 {
        return Vec::new();
    }
    let gap = (hi - lo) / rows.min(2000.0);
    let mut out: Vec<Vec<DVec2>> = Vec::new();
    for r in 0..rows.min(2000.0) as usize {
        let y = lo + (r as f64 + 0.5) * gap;
        let mut cuts: Vec<f64> = Vec::new();
        for l in &turned {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                if (a.y > y) != (b.y > y) {
                    cuts.push(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y));
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        let mut row: Vec<[DVec2; 2]> = cuts
            .chunks_exact(2)
            .filter(|c| c[1] - c[0] > gap * 0.6)
            .map(|c| {
                let by = gap * 0.25;
                [DVec2::new(c[0] + by, y), DVec2::new(c[1] - by, y)]
            })
            .collect();
        if r % 2 == 1 {
            row.reverse();
            row.iter_mut().for_each(|l| l.reverse());
        }
        out.extend(row.iter().map(|l| l.map(|p| back.rotate(p)).to_vec()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEN: Pen = Pen {
        width: 0.02,
        taper: 0.0,
        press: 0.0,
        shake: 0.0,
        picture: 8.0,
        color: [0.0; 3],
    };

    fn area(m: &Mesh, p: &[DVec3]) -> f64 {
        let of = |f: &Face| {
            let at = |k: usize| p[f.indices[k] as usize];
            let part = |k| (at(k) - at(0)).cross(at(k + 1) - at(0)).z / 2.0;
            (1..f.indices.len() - 1).map(part).sum::<f64>()
        };
        m.faces.iter().map(of).sum()
    }

    #[test]
    fn a_line_is_as_wide_and_long_as_asked_and_grows() {
        let mut ink = Ink::new(1);
        let l = [DVec3::ZERO, DVec3::X, DVec3::new(1.0, 1.0, 0.0)];
        assert!(ink.line(&l, PEN, None) && !ink.line(&[DVec3::X, DVec3::X], PEN, None));
        let m = ink.mesh();
        assert_eq!(m.positions.len(), ink.corners());
        let round = 0.01f64.powi(2) * 3.0;
        for share in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let a = area(&m, &ink.at(0, |_| (0.0, share)));
            let want = share * 2.0 * 0.02;
            assert!((a - want).abs() < 2.5 * round, "{share}: {a} {want}");
        }
        let rest = area(&m, &ink.at(0, |_| (0.75, 1.0)));
        assert!((rest - 0.01).abs() < 2.5 * round, "{rest}");
        assert!(ink.tip(0, 0, 0.75).distance(DVec3::new(1.0, 0.5, 0.0)) < 1e-6);
    }

    #[test]
    fn a_fill_covers_its_outline_without_the_hole() {
        let square = |r: f64| {
            let c = [(-r, -r), (r, -r), (r, r), (-r, r)];
            c.map(DVec2::from).to_vec()
        };
        let mut ink = Ink::new(1);
        assert!(ink.fill(
            &[square(1.0), square(0.5)],
            0.0,
            ([1.0; 3], None),
            (1.0, 24)
        ));
        // The strips lie a hundredth of their width over each other.
        let m = ink.mesh();
        assert!((area(&m, &ink.at(0, |_| (0.0, 1.0))) - 3.03).abs() < 0.01);
        let half = area(&m, &ink.at(0, |_| (0.0, 0.5)));
        assert!((half - 1.5).abs() < 0.02, "{half}");
        assert_eq!(area(&m, &ink.at(0, |_| (0.0, 0.0))), 0.0);
        let lines = hatch(&[square(1.0), square(0.5)], 0.1, 0.7);
        let long: f64 = lines.iter().map(|l| l[0].distance(l[1])).sum();
        assert!((long * 0.1 - 3.0).abs() < 0.4, "{long}");
    }

    #[test]
    fn lines_in_space_are_round_and_closed() {
        let mut ink = Ink::new(3);
        let l: Vec<DVec3> = (0..40)
            .map(|i| {
                let a = f64::from(i) * 0.2;
                DVec3::new(a.cos(), a.sin(), a * 0.1)
            })
            .collect();
        assert!(ink.line(&l, PEN, None));
        let m = ink.mesh();
        let p: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from_array(*p)).collect();
        let part = |f: &Face| {
            let at = |k: usize| p[f.indices[k] as usize];
            let of = |k| at(0).dot(at(k).cross(at(k + 1))) / 6.0;
            (1..f.indices.len() - 1).map(of).sum::<f64>()
        };
        let inside: f64 = m.faces.iter().map(part).sum();
        let want = ink.length(0) * std::f64::consts::PI * 0.01f64.powi(2);
        assert!((inside / want - 0.92).abs() < 0.08, "{inside} {want}");
    }
}
