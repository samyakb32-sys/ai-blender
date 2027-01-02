//! A face of a solid, a piece of a surface inside some loops, as triangles. The points of the
//! loops are shared with the faces beside it, so that a closed solid comes out closed.

use super::shape::{Pole, Surface};
use glam::{DVec2, DVec3};
use spade::{handles::FixedVertexHandle, Triangulation};
use spade::{ConstrainedDelaunayTriangulation, HasPosition, Point2, PositionInTriangulation};
use std::collections::HashMap;

/// A point of a loop: which one, and where on the surface.
#[derive(Debug, Clone, Copy)]
struct At {
    id: u32,
    q: DVec2,
}

type Line = Vec<At>;

pub struct Done {
    /// Each face as its corners, anticlockwise from outside.
    pub faces: Vec<Vec<u32>>,
    /// Something did not fit: the face may have a flaw.
    pub rough: bool,
}

struct Spot {
    p: Point2<f64>,
    id: u32,
}

impl HasPosition for Spot {
    type Scalar = f64;
    fn position(&self) -> Point2<f64> {
        self.p
    }
}

/// Points that one face may be made of.
const MOST: usize = 400_000;
/// Flat faces with at most so many corners and no holes stay whole.
const WHOLE: usize = 120;

struct Job<'a> {
    points: &'a mut Vec<DVec3>,
    surface: &'a Surface,
    /// The loops run anticlockwise where the surface faces us.
    left: bool,
    size: f64,
    tol: f64,
    poles: Vec<Pole>,
    periods: [Option<f64>; 2],
    steps: DVec2,
}

/// `loops` are numbers in `points`, in order; one of a single point is the tip of a cone.
/// `same`: the face looks where its surface does.
pub fn mesh(
    points: &mut Vec<DVec3>,
    surface: &Surface,
    same: bool,
    loops: &[Vec<u32>],
    size: f64,
    tol: f64,
) -> Option<Done> {
    if let Surface::Plane(_) = surface {
        return flat(points, surface, loops, size);
    }
    let mut job = Job {
        poles: surface.poles(),
        periods: surface.periods(),
        points,
        surface,
        left: same,
        size,
        tol,
        steps: DVec2::ONE,
    };
    let (lines, rough) = job.lines(loops)?;
    job.fill(&lines, rough)
}

fn flat(points: &[DVec3], surface: &Surface, loops: &[Vec<u32>], size: f64) -> Option<Done> {
    let lines: Vec<Line> = (loops.iter().filter(|l| l.len() > 2))
        .map(|l| {
            (l.iter())
                .map(|id| At {
                    id: *id,
                    q: surface.find(points[*id as usize], None) / size,
                })
                .collect()
        })
        .collect();
    if let [line] = &lines[..] {
        let mut ids: Vec<u32> = line.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.len() == line.len() && line.len() <= WHOLE {
            return Some(Done {
                faces: vec![line.iter().map(|a| a.id).collect()],
                rough: false,
            });
        }
    }
    // The edges say which way it looks: neighbours share them.
    let most = lines
        .iter()
        .map(|l| area(l))
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))?;
    let mut net = Net::new(&lines)?;
    net.keep();
    Some(net.done(most > 0.0, false))
}

fn area(l: &[At]) -> f64 {
    let o = l[0].q;
    let n = l.len();
    (0..n)
        .map(|k| (l[k].q - o).perp_dot(l[(k + 1) % n].q - o))
        .sum::<f64>()
        / 2.0
}

fn inside(lines: &[Line], p: DVec2) -> bool {
    let mut odd = false;
    for l in lines {
        let mut a = l[l.len() - 1].q;
        for b in l {
            let b = b.q;
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                odd = !odd;
            }
            a = b;
        }
    }
    odd
}

/// Does the way from `a` to `b` cross the line, other than at its ends?
fn crosses(l: &[At], closed: bool, a: DVec2, b: DVec2) -> bool {
    let n = l.len();
    (0..if closed { n } else { n - 1 }).any(|k| {
        let (c, d) = (l[k].q, l[(k + 1) % n].q);
        let side = |p: DVec2, q: DVec2, r: DVec2| (q - p).perp_dot(r - p);
        side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
    })
}

/// A loop that goes all round the surface once, in the direction in which `w` grows.
struct Round {
    line: Line,
    /// The face is on the side where the other number is larger.
    above: bool,
    height: f64,
}

impl Job<'_> {
    fn pole(&self, p: DVec3) -> Option<Pole> {
        let near = |k: &&Pole| (k.at - p).length() < self.size * 1e-6;
        self.poles.iter().find(near).copied()
    }

    fn make(&mut self, q: DVec2) -> At {
        self.points.push(self.surface.at(q).0);
        At {
            id: self.points.len() as u32 - 1,
            q,
        }
    }

    /// A number of a surface that repeats, as near to another as it goes.
    fn near(&self, mut q: DVec2, to: DVec2) -> DVec2 {
        for k in 0..2 {
            if let Some(p) = self.periods[k] {
                q[k] -= p * ((q[k] - to[k]) / p).round();
            }
        }
        q
    }

    /// The loops as closed lines in the two numbers of the surface, with seams where it goes
    /// round.
    fn lines(&mut self, loops: &[Vec<u32>]) -> Option<(Vec<Line>, bool)> {
        let mut raw: Vec<Vec<(u32, DVec2, Option<Pole>)>> = Vec::new();
        let mut tips: Vec<(u32, Pole)> = Vec::new();
        let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
        for l in loops {
            let marks: Vec<Option<Pole>> = (l.iter())
                .map(|i| self.pole(self.points[*i as usize]))
                .collect();
            let Some(start) = marks.iter().position(Option::is_none) else {
                if let (Some(i), Some(Some(p))) = (l.first(), marks.first()) {
                    tips.push((*i, *p));
                }
                continue;
            };
            if l.len() < 2 {
                continue;
            }
            let mut out = Vec::with_capacity(l.len());
            let mut last: Option<DVec2> = None;
            for k in 0..l.len() {
                let k = (start + k) % l.len();
                let p = self.points[l[k] as usize];
                if let Some(pole) = marks[k] {
                    out.push((l[k], DVec2::ZERO, Some(pole)));
                    continue;
                }
                let mut q = self.surface.find(p, last);
                if let Some(to) = last {
                    q = self.near(q, to);
                }
                (lo, hi) = (lo.min(q), hi.max(q));
                last = Some(q);
                out.push((l[k], q, None));
            }
            raw.push(out);
        }
        for p in &self.poles {
            let used = tips.iter().any(|t| t.1.value == p.value)
                || raw
                    .iter()
                    .flatten()
                    .any(|r| r.2.is_some_and(|q| q.value == p.value));
            if used {
                let k = 1 - p.free;
                (lo[k], hi[k]) = (lo[k].min(p.value), hi[k].max(p.value));
            }
        }
        if lo.x > hi.x || lo.y > hi.y {
            (lo, hi) = self.all()?;
        }
        self.steps = (self.surface.steps(lo, hi, self.tol)).unwrap_or(DVec2::ONE);
        let mut shut: Vec<Line> = Vec::new();
        let mut rounds: [Vec<Round>; 2] = [Vec::new(), Vec::new()];
        for l in &raw {
            let (line, turns) = self.trace(l);
            match turns {
                [0, 0] => shut.push(line),
                [_, 0] => rounds[0].push(self.round(line, 0, turns[0])),
                [0, _] => rounds[1].push(self.round(line, 1, turns[1])),
                _ => return None,
            }
        }
        let axis = usize::from(rounds[0].is_empty());
        if !rounds[0].is_empty() && !rounds[1].is_empty() {
            return None;
        }
        let rounds = std::mem::take(&mut rounds[axis]);
        if !rounds.is_empty() {
            return self.joined(rounds, axis, &tips, shut);
        }
        // One that runs the wrong way round leaves all of the surface but what it holds.
        let sum: f64 = shut.iter().map(|l| area(l)).sum();
        let endless = matches!(self.surface, Surface::Ball(..) | Surface::Ring(..));
        // Not one that runs along its own seam, there and back: that holds what it runs around,
        // whichever way some programs write it.
        let seam = || {
            let mut ids: Vec<u32> = (raw.iter().flatten())
                .filter(|r| r.2.is_none())
                .map(|r| r.0)
                .collect();
            ids.sort_unstable();
            ids.windows(2).filter(|w| w[0] == w[1]).count() > 1
        };
        if shut.is_empty() || endless && (sum > 0.0) != self.left && !seam() {
            return self.round_about(shut);
        }
        let most = |a: &&Line, b: &&Line| area(a).abs().total_cmp(&area(b).abs());
        let outer = shut.iter().max_by(most)?.clone();
        let first = outer[0].id;
        let mut out = vec![outer];
        for l in shut.into_iter().filter(|l| l[0].id != first) {
            out.push(self.placed(l, &out[..1]));
        }
        Some((out, false))
    }

    /// The whole range of both numbers, for a surface without an end.
    fn all(&self) -> Option<(DVec2, DVec2)> {
        let mut out = (DVec2::ZERO, DVec2::ZERO);
        for k in 0..2 {
            let ends: Vec<f64> = (self.poles.iter())
                .filter(|p| p.free != k)
                .map(|p| p.value)
                .collect();
            (out.0[k], out.1[k]) = match (self.periods[k], &ends[..]) {
                (Some(p), _) => (0.0, p),
                (None, [a, b]) => (a.min(*b), a.max(*b)),
                _ => return None,
            };
        }
        Some(out)
    }

    /// Follows a loop over poles, and counts how often it goes round.
    fn trace(&mut self, l: &[(u32, DVec2, Option<Pole>)]) -> (Line, [i32; 2]) {
        let mut line: Line = Vec::with_capacity(l.len() + 8);
        let mut moved = DVec2::ZERO;
        let mut last = l[0].1;
        let mut waiting: Option<(u32, Pole)> = None;
        for k in 0..=l.len() {
            let (id, q, pole) = l[k % l.len()];
            if let Some(p) = pole {
                waiting = Some((id, p));
                continue;
            }
            let mut q = q + moved;
            if k == l.len() {
                q = self.near(q, last);
                moved = q - l[0].1;
            }
            if let Some((id, p)) = waiting.take() {
                let f = p.free;
                if let Some(round) = self.periods[f] {
                    // The face lies to the left of the line, or to the right.
                    let far = p.value > last[1 - f];
                    let grows = (far == (f == 1)) == self.left;
                    let way = if grows { 1.0 } else { -1.0 };
                    let gap = ((q[f] - last[f]) * way).rem_euclid(round);
                    let gap = if gap < round * 1e-6 { round } else { gap };
                    let to = last[f] + way * gap;
                    moved[f] += to - q[f];
                    q[f] = to;
                }
                let n = ((q[f] - last[f]).abs() / self.steps[f])
                    .ceil()
                    .clamp(1.0, 400.0);
                for i in 0..=n as usize {
                    let mut at = DVec2::splat(p.value);
                    at[f] = last[f] + (q[f] - last[f]) * i as f64 / n;
                    line.push(At { id, q: at });
                }
            }
            if k < l.len() {
                line.push(At { id, q });
                last = q;
            }
        }
        let turns = [0, 1].map(|k| match self.periods[k] {
            Some(p) => (moved[k] / p).round() as i32,
            None => 0,
        });
        (line, turns)
    }

    fn round(&self, mut line: Line, axis: usize, turns: i32) -> Round {
        let grows = turns > 0;
        if !grows {
            line.reverse();
        }
        let height = line.iter().map(|a| a.q[1 - axis]).sum::<f64>() / line.len() as f64;
        Round {
            line,
            above: (grows == (axis == 0)) == self.left,
            height,
        }
    }

    /// Moves a loop by whole turns to where it lies inside others.
    fn placed(&self, l: Line, outer: &[Line]) -> Line {
        let turns = |k: usize| match self.periods[k] {
            Some(p) => vec![0.0, p, -p, 2.0 * p, -2.0 * p],
            None => vec![0.0],
        };
        for a in turns(0) {
            for b in turns(1) {
                let by = DVec2::new(a, b);
                let hits = (l.iter()).filter(|p| inside(outer, p.q + by)).count();
                if hits * 2 > l.len() {
                    return l.iter().map(|p| At { q: p.q + by, ..*p }).collect();
                }
            }
        }
        l
    }

    /// Is a seam in nobody's way?
    fn free(&self, a: DVec2, b: DVec2, holes: &[Line]) -> bool {
        let turns = |k: usize| match self.periods[k] {
            Some(p) => vec![0.0, p, -p, 2.0 * p, -2.0 * p],
            None => vec![0.0],
        };
        holes.iter().all(|l| {
            (turns(0).iter()).all(|x| {
                let by = |y: &f64| DVec2::new(*x, *y);
                (turns(1).iter()).all(|y| !crosses(l, true, a + by(y), b + by(y)))
            })
        })
    }

    /// New points between two places.
    fn seam(&mut self, a: DVec2, b: DVec2) -> Line {
        let n = ((b - a) / self.steps)
            .abs()
            .max_element()
            .ceil()
            .clamp(1.0, 2000.0) as usize;
        (1..n)
            .map(|k| self.make(a + (b - a) * k as f64 / n as f64))
            .collect()
    }

    /// Faces between loops that go round, each cut open along a seam.
    fn joined(
        &mut self,
        mut rounds: Vec<Round>,
        axis: usize,
        tips: &[(u32, Pole)],
        holes: Vec<Line>,
    ) -> Option<(Vec<Line>, bool)> {
        let round = self.periods[axis]?;
        let mut rough = false;
        rounds.sort_by(|a, b| a.height.total_cmp(&b.height));
        if let [a, b] = &rounds[..] {
            if a.above == b.above {
                rough = true;
                (rounds[0].above, rounds[1].above) = (true, false);
            } else if !a.above {
                // Over the end and on from the beginning, or else the wrong way round.
                match self.periods[1 - axis] {
                    Some(p) => {
                        for a in &mut rounds[0].line {
                            a.q[1 - axis] += p;
                        }
                        rounds.swap(0, 1);
                    }
                    None => (rounds[0].above, rounds[1].above) = (true, false),
                }
            }
        }
        let mut out: Vec<Line> = Vec::new();
        let mut rest = rounds.into_iter().peekable();
        while let Some(r) = rest.next() {
            let other = match (r.above, rest.peek()) {
                (true, Some(n)) if !n.above => rest.next(),
                _ => None,
            };
            let (low, high) = match (r.above, other) {
                (true, Some(o)) => (r.line, o.line),
                (up, None) => {
                    let line = r.line;
                    let value = |p: &Pole| p.value - r.height;
                    let pole = (self.poles.iter())
                        .filter(|p| p.free == axis && (value(p) > 0.0) == up)
                        .min_by(|a, b| value(a).abs().total_cmp(&value(b).abs()))
                        .copied()?;
                    let tip = tips.iter().find(|t| t.1.value == pole.value);
                    let id = tip.map_or_else(
                        || {
                            self.points.push(pole.at);
                            self.points.len() as u32 - 1
                        },
                        |t| t.0,
                    );
                    let n = (round / self.steps[axis]).ceil().clamp(3.0, 400.0) as usize;
                    let edge = (0..n).map(|k| {
                        let mut q = DVec2::splat(pole.value);
                        q[axis] = round * k as f64 / n as f64;
                        At { id, q }
                    });
                    let edge: Line = edge.collect();
                    if up {
                        (line, edge)
                    } else {
                        (edge, line)
                    }
                }
                _ => return None,
            };
            out.push(self.strip(&low, &high, axis, round, &holes));
        }
        let outer = out.clone();
        for h in holes {
            out.push(self.placed(h, &outer));
        }
        Some((out, rough))
    }

    /// The closed line around what lies between two lines that go round, both the way the
    /// number grows.
    fn strip(&mut self, low: &Line, high: &Line, axis: usize, round: f64, holes: &[Line]) -> Line {
        let turned = |l: &Line, from: usize, by: f64| -> Line {
            let n = l.len();
            (0..=n)
                .map(|k| {
                    let mut a = l[(from + k) % n];
                    a.q[axis] += by + if from + k >= n { round } else { 0.0 };
                    a
                })
                .collect()
        };
        let near = |w: f64| {
            let off = |k: usize| {
                let d = high[k].q[axis] - w;
                (d - round * (d / round).round()).abs()
            };
            (0..high.len()).min_by(|a, b| off(*a).total_cmp(&off(*b)))
        };
        let mut best = None;
        let every = (low.len() / 64).max(1);
        for i in (0..low.len()).step_by(every) {
            let w = low[i].q[axis];
            let j = near(w).unwrap_or(0);
            let by = -round * ((high[j].q[axis] - w) / round).round();
            let (a, b) = (turned(low, i, 0.0), turned(high, j, by));
            let (p, q) = (a[0].q, b[0].q);
            let good =
                self.free(p, q, holes) && !crosses(&a, false, p, q) && !crosses(&b, false, p, q);
            if good || best.is_none() {
                best = Some((a, b));
            }
            if good {
                break;
            }
        }
        let (a, mut b) = best.unwrap_or_default();
        let seam = self.seam(a[0].q, b[0].q);
        let mut line = a;
        line.extend(seam.iter().map(|s| {
            let mut s = *s;
            s.q[axis] += round;
            s
        }));
        b.reverse();
        line.extend(b);
        line.extend(seam.iter().rev());
        line
    }

    /// All of a surface without an end, but for some holes.
    fn round_about(&mut self, holes: Vec<Line>) -> Option<(Vec<Line>, bool)> {
        let (lo, hi) = self.all()?;
        let size = hi - lo;
        let mut from = lo;
        'found: for k in 0..144 {
            let at = DVec2::new(f64::from(k % 12), f64::from(k / 12)) / 12.0;
            let mut a = lo;
            for i in 0..2 {
                if self.periods[i].is_some() {
                    a[i] += size[i] * at[i];
                }
            }
            let x = DVec2::new(size.x, 0.0);
            let y = DVec2::new(0.0, size.y);
            if self.free(a, a + y, &holes) && self.free(a, a + x, &holes) {
                from = a;
                break 'found;
            }
        }
        let corner = |p: DVec2| from + size * p;
        let mut line: Line = Vec::new();
        let ends = [DVec2::ZERO, DVec2::X, DVec2::ONE, DVec2::Y];
        let first = self.make(from);
        // The lower edge and the left one; the others are the same again or poles.
        let below = self.seam(corner(ends[0]), corner(ends[1]));
        let left = self.seam(corner(ends[0]), corner(ends[3]));
        let pole = |v: f64| self.poles.iter().find(|p| p.free == 0 && p.value == v);
        let tip = [pole(lo.y).map(|p| p.at), pole(hi.y).map(|p| p.at)];
        let tip = tip.map(|p| {
            p.map(|p| {
                self.points.push(p);
                self.points.len() as u32 - 1
            })
        });
        let row = |up: bool, line: &mut Line| {
            let id = tip[usize::from(up)];
            let y = if up { size.y } else { 0.0 };
            let all = std::iter::once(&first).chain(&below);
            for a in all {
                line.push(At {
                    id: id.unwrap_or(a.id),
                    q: a.q + DVec2::new(0.0, y),
                });
            }
            line.push(At {
                id: id.unwrap_or(first.id),
                q: from + DVec2::new(size.x, y),
            });
        };
        row(false, &mut line);
        line.extend(left.iter().map(|a| At {
            q: a.q + DVec2::new(size.x, 0.0),
            ..*a
        }));
        let mut top = Vec::new();
        row(true, &mut top);
        top.reverse();
        line.extend(top);
        line.extend(left.iter().rev());
        let mut out = vec![line];
        for h in holes {
            let h = self.placed(h, &out[..1]);
            out.push(h);
        }
        Some((out, false))
    }

    fn fill(&mut self, lines: &[Line], rough: bool) -> Option<Done> {
        let steps = self.steps;
        let scaled: Vec<Line> = (lines.iter())
            .map(|l| {
                l.iter()
                    .map(|a| At {
                        q: a.q / steps,
                        ..*a
                    })
                    .collect()
            })
            .collect();
        let mut net = Net::new(&scaled)?;
        if self.surface.is_bulged() {
            self.grid(&scaled, &mut net);
        }
        net.keep();
        // Long ones are cut where the surface bends away from them.
        for _ in 0..12 {
            let more = net.long();
            if more.is_empty() || net.cdt.num_vertices() + more.len() > MOST {
                break;
            }
            for q in more {
                let a = self.make(q * steps);
                if !net.add(At { q, ..a }) {
                    self.points.pop();
                }
            }
            net.keep();
        }
        Some(net.done(self.left, rough))
    }

    /// Points spread inside.
    fn grid(&mut self, lines: &[Line], net: &mut Net) {
        let all = || lines.iter().flatten().map(|a| a.q);
        let lo = all().fold(DVec2::MAX, DVec2::min);
        let hi = all().fold(DVec2::MIN, DVec2::max);
        let n = (hi - lo).ceil().max(DVec2::ONE);
        if n.x * n.y > MOST as f64 {
            return;
        }
        let gap = (hi - lo) / n;
        let edges: Vec<(DVec2, DVec2)> = (lines.iter())
            .flat_map(|l| (0..l.len()).map(move |k| (l[k].q, l[(k + 1) % l.len()].q)))
            .collect();
        for i in 1..n.x as usize {
            let x = lo.x + gap.x * i as f64;
            // The edges around this column, and where it goes in and out.
            let near: Vec<&(DVec2, DVec2)> = (edges.iter())
                .filter(|(a, b)| a.x.min(b.x) < x + 0.45 && a.x.max(b.x) > x - 0.45)
                .collect();
            let mut cuts: Vec<f64> = (near.iter())
                .filter(|(a, b)| (a.x > x) != (b.x > x))
                .map(|(a, b)| a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x))
                .collect();
            cuts.sort_by(f64::total_cmp);
            for j in 1..n.y as usize {
                let q = DVec2::new(x, lo.y + gap.y * j as f64);
                let clear = || {
                    near.iter().all(|(a, b)| {
                        let d = *b - *a;
                        let t = ((q - *a).dot(d) / d.length_squared().max(1e-300)).clamp(0.0, 1.0);
                        (*a + d * t - q).length() > 0.4
                    })
                };
                if cuts.partition_point(|c| *c < q.y) % 2 == 1 && clear() {
                    let a = self.make(q * self.steps);
                    if !net.add(At { q, ..a }) {
                        self.points.pop();
                    }
                }
            }
        }
    }
}

struct Net<'a> {
    cdt: ConstrainedDelaunayTriangulation<Spot>,
    lines: &'a [Line],
    /// For each triangle, if it belongs to the face.
    kept: Vec<bool>,
    rough: bool,
}

impl Net<'_> {
    fn new(lines: &[Line]) -> Option<Net<'_>> {
        let mut net = Net {
            cdt: ConstrainedDelaunayTriangulation::new(),
            lines,
            kept: Vec::new(),
            rough: false,
        };
        for l in lines {
            let mut ends: Vec<FixedVertexHandle> = Vec::with_capacity(l.len());
            for a in l {
                let p = Point2::new(a.q.x, a.q.y);
                ends.push(net.cdt.insert(Spot { p, id: a.id }).ok()?);
            }
            for k in 0..ends.len() {
                let (a, b) = (ends[k], ends[(k + 1) % ends.len()]);
                if a != b && net.cdt.try_add_constraint(a, b).is_empty() {
                    net.rough |= !net.cdt.exists_constraint(a, b);
                }
            }
        }
        (net.cdt.num_vertices() > 2).then_some(net)
    }

    /// Puts a point inside; not on the edge of the face.
    fn add(&mut self, a: At) -> bool {
        let p = Point2::new(a.q.x, a.q.y);
        let good = match self.cdt.locate(p) {
            PositionInTriangulation::OnEdge(e) => !self.cdt.directed_edge(e).is_constraint_edge(),
            PositionInTriangulation::OnFace(_) => true,
            _ => false,
        };
        good && self.cdt.insert(Spot { p, id: a.id }).is_ok()
    }

    /// Finds which triangles lie inside the lines: those no edge of a line parts are alike.
    fn keep(&mut self) {
        let n = self.cdt.num_all_faces();
        let mut of = vec![usize::MAX; n];
        self.kept = vec![false; n];
        let mut parts: Vec<(f64, DVec2)> = Vec::new();
        for f in self.cdt.inner_faces() {
            if of[f.fix().index()] != usize::MAX {
                continue;
            }
            let k = parts.len();
            parts.push((-1.0, DVec2::ZERO));
            of[f.fix().index()] = k;
            let mut stack = vec![f];
            while let Some(f) = stack.pop() {
                let [a, b, c] = f.positions().map(|p| DVec2::new(p.x, p.y));
                let size = (b - a).perp_dot(c - a);
                // A fat one tells best.
                let long = (b - a).length().max((c - b).length()).max((a - c).length());
                let fat = size / long.max(1e-300);
                if fat > parts[k].0 {
                    parts[k] = (fat, (a + b + c) / 3.0);
                }
                for e in f.adjacent_edges() {
                    let Some(g) = e
                        .rev()
                        .face()
                        .as_inner()
                        .filter(|_| !e.is_constraint_edge())
                    else {
                        continue;
                    };
                    if of[g.fix().index()] == usize::MAX {
                        of[g.fix().index()] = k;
                        stack.push(g);
                    }
                }
            }
        }
        // Slivers that rounding made are told by what lies beside them.
        let mut told: Vec<Option<bool>> = (parts.iter())
            .map(|p| (p.0 > 1e-7).then(|| inside(self.lines, p.1)))
            .collect();
        while told.iter().any(Option::is_none) {
            let mut new = Vec::new();
            for f in self.cdt.inner_faces() {
                let k = of[f.fix().index()];
                if told[k].is_some() {
                    continue;
                }
                for e in f.adjacent_edges() {
                    let beside = match e.rev().face().as_inner() {
                        Some(g) => told[of[g.fix().index()]],
                        None => Some(false),
                    };
                    if let Some(b) = beside {
                        new.push((k, b != e.is_constraint_edge()));
                    }
                }
            }
            if new.is_empty() {
                break;
            }
            new.into_iter().for_each(|(k, b)| told[k] = Some(b));
        }
        let parts: Vec<bool> = told.into_iter().map(|t| t == Some(true)).collect();
        for (kept, k) in self.kept.iter_mut().zip(of) {
            *kept = k != usize::MAX && parts[k];
        }
    }

    /// The middles of edges inside that are longer than a step.
    fn long(&self) -> Vec<DVec2> {
        let mut seen: HashMap<usize, ()> = HashMap::new();
        let mut out = Vec::new();
        for f in self
            .cdt
            .inner_faces()
            .filter(|f| self.kept[f.fix().index()])
        {
            for e in f.adjacent_edges() {
                let [a, b] = e.positions().map(|p| DVec2::new(p.x, p.y));
                let d = (b - a).abs();
                if d.max_element() > 1.35
                    && !e.is_constraint_edge()
                    && seen.insert(e.as_undirected().fix().index(), ()).is_none()
                {
                    out.push((a + b) / 2.0);
                }
            }
        }
        out
    }

    fn done(&self, same: bool, rough: bool) -> Done {
        let mut faces = Vec::new();
        for f in self
            .cdt
            .inner_faces()
            .filter(|f| self.kept[f.fix().index()])
        {
            let mut t = f.vertices().map(|v| v.data().id);
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                continue;
            }
            if !same {
                t.swap(1, 2);
            }
            faces.push(t.to_vec());
        }
        Done {
            faces,
            rough: rough || self.rough,
        }
    }
}
