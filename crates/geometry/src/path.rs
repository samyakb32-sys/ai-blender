//! A way through points, measured in metres along it, and outlines swept along one: roads,
//! rails, kerbs, mouldings, picture frames, ribbons.

use crate::sweep::{crossing, curve, outline, SweepError};
use crate::{Face, Mesh};
use glam::{DQuat, DVec2, DVec3};

fn fail<T>(field: &'static str, message: impl Into<String>) -> Result<T, SweepError> {
    Err(SweepError {
        field,
        message: message.into(),
    })
}

/// The way through some points: a smooth curve (or straight pieces), closed where the last
/// point equals the first.
#[derive(Debug, Clone)]
pub struct Course {
    points: Vec<DVec3>,
    /// Metres from the beginning, at every point.
    along: Vec<f64>,
    /// Which of the given points it is near: 2.5 is halfway from point 2 to 3.
    near: Vec<f64>,
    closed: bool,
}

impl Course {
    /// None without two different points.
    pub fn new(path: &[[f64; 3]], smooth: bool, steps: u32) -> Option<Course> {
        let given: Vec<DVec3> = path.iter().map(|p| DVec3::from_array(*p)).collect();
        if given.len() < 2 {
            return None;
        }
        let c = curve(&given, smooth, steps, false)?;
        let mut points: Vec<DVec3> = c.samples.iter().map(|s| s.p).collect();
        let mut near: Vec<f64> = c.samples.iter().map(|s| s.at).collect();
        if c.closed {
            points.push(points[0]);
            near.push((path.len() - 1) as f64);
        }
        let mut along = vec![0.0];
        for w in points.windows(2) {
            along.push(along[along.len() - 1] + (w[1] - w[0]).length());
        }
        Some(Course {
            points,
            along,
            near,
            closed: c.closed,
        })
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Metres from end to end, or once around.
    pub fn length(&self) -> f64 {
        self.along[self.along.len() - 1]
    }

    /// The piece that holds this distance, and how far through it.
    fn piece(&self, s: f64) -> (usize, f64) {
        let i = self.along.partition_point(|a| *a <= s);
        let i = i.clamp(1, self.points.len() - 1) - 1;
        let len = self.along[i + 1] - self.along[i];
        (i, ((s - self.along[i]) / len.max(1e-300)).clamp(0.0, 1.0))
    }

    fn within(&self, s: f64) -> f64 {
        if self.closed {
            s.rem_euclid(self.length())
        } else {
            s.clamp(0.0, self.length())
        }
    }

    /// The place this many metres along. A closed way goes round; another goes straight on
    /// beyond its ends.
    pub fn at(&self, s: f64) -> DVec3 {
        let on = self.within(s);
        let (i, t) = self.piece(on);
        let beyond = if self.closed { 0.0 } else { s - on };
        let way = (self.points[i + 1] - self.points[i]).normalize_or_zero();
        self.points[i].lerp(self.points[i + 1], t) + way * beyond
    }

    /// Where it goes there: from `reach` metres before to as far after, so that corners are
    /// turned on the way through. Unit length.
    pub fn way(&self, s: f64, reach: f64) -> DVec3 {
        let reach = reach.clamp(self.length() * 1e-6, self.length() * 0.2);
        let d = self.at(s + reach) - self.at(s - reach);
        if d.length() > reach * 1e-6 {
            return d.normalize();
        }
        let (i, _) = self.piece(self.within(s));
        (self.points[i + 1] - self.points[i]).normalize_or(DVec3::Z)
    }
}

/// What [`sweep`] is to make.
#[derive(Debug, Clone)]
pub struct Sweep<'a> {
    /// Points `[right, up]` of the outline, looking along the way. It closes by itself.
    pub outline: &'a [[f64; 2]],
    pub smooth_outline: bool,
    /// What is up for the outline. The way must not run along it.
    pub up: DVec3,
    /// Turn of the outline from one end to the other, in degrees.
    pub twist_deg: f64,
    /// Size of the outline at every given point of the way; empty: 1.
    pub sizes: &'a [f64],
    /// Metres of a piece, and of the gap after it.
    pub dash: Option<[f64; 2]>,
}

/// A place where the outline stands.
struct Station {
    at: DVec3,
    /// Directions of the pieces before and after it.
    before: DVec3,
    after: DVec3,
    along: f64,
    near: f64,
}

/// Mesh of an outline swept along a way, and the given point where it folds into itself, if it
/// does. Tagged `side`, `start` and `end`; textured in metres, across and along.
pub fn sweep(c: &Course, o: &Sweep) -> Result<(Mesh, Option<usize>), SweepError> {
    let mut line: Vec<DVec2> = Vec::new();
    for p in o.outline {
        let p = DVec2::from_array(*p);
        if line.last() != Some(&p) || o.smooth_outline {
            line.push(p);
        }
    }
    if !o.smooth_outline && line.len() > 1 && line[0] == line[line.len() - 1] {
        line.pop();
    }
    if o.smooth_outline {
        line = outline(&line, 6).unwrap_or_default();
    }
    let n = line.len();
    let area = (0..n)
        .map(|i| line[i].perp_dot(line[(i + 1) % n]))
        .sum::<f64>()
        / 2.0;
    if n < 3 || area.abs() < 1e-18 {
        return fail("outline", "give at least three points around an area");
    }
    if let Some(i) = crossing(&line, true) {
        return fail(
            "outline",
            format!(
                "the outline crosses itself near [{}, {}]",
                line[i].x, line[i].y
            ),
        );
    }
    if area < 0.0 {
        line.reverse();
    }
    let mut round = vec![0.0];
    for i in 0..n {
        round.push(round[i] + (line[(i + 1) % n] - line[i]).length());
    }

    let k = c.points.len();
    let dirs: Vec<DVec3> = c
        .points
        .windows(2)
        .map(|w| (w[1] - w[0]).normalize_or_zero())
        .collect();
    let corner = |i: usize| Station {
        at: c.points[i],
        before: match i {
            0 if c.closed => dirs[k - 2],
            0 => dirs[0],
            _ => dirs[i - 1],
        },
        after: match i {
            _ if i == k - 1 && c.closed => dirs[0],
            _ => dirs[i.min(k - 2)],
        },
        along: c.along[i],
        near: c.near[i],
    };
    let between = |s: f64| {
        let (i, t) = c.piece(s);
        Station {
            at: c.points[i].lerp(c.points[i + 1], t),
            before: dirs[i],
            after: dirs[i],
            along: s,
            near: c.near[i] + (c.near[i + 1] - c.near[i]) * t,
        }
    };
    let total = c.length();
    let mut pieces: Vec<Vec<Station>> = Vec::new();
    match o.dash {
        None => pieces.push((0..k).map(corner).collect()),
        Some([on, off]) => {
            let mut s = 0.0;
            while s < total - on * 0.01 {
                let e = (s + on).min(total);
                let mut one = vec![between(s)];
                let inside = |a: f64| a > s + on * 1e-6 && a < e - on * 1e-6;
                one.extend((0..k).filter(|i| inside(c.along[*i])).map(corner));
                one.push(between(e));
                pieces.push(one);
                s += on + off;
            }
        }
    }

    let mut m = Mesh::default();
    let mut folds_at = None;
    for piece in &pieces {
        let first = m.positions.len() as u32;
        let ring = o.dash.is_none() && c.closed;
        let rows = piece.len() - ring as usize;
        for s in &piece[..rows] {
            let t = s.before + s.after;
            if t.length() < 0.05 {
                let i = s.near.round();
                return fail(
                    "path",
                    format!("the path doubles back on itself at point {i}"),
                );
            }
            let t = t.normalize();
            let up = o.up - t * t.dot(o.up);
            let climbs = |d: DVec3| (o.up - d * d.dot(o.up)).length() < 0.03;
            if climbs(t) || climbs(s.after) {
                let i = s.near.round();
                return fail(
                    "up",
                    format!("near point {i} the path runs along `up`, which leaves open how the outline stands"),
                );
            }
            let turn = DQuat::from_axis_angle(t, (o.twist_deg * s.along / total).to_radians());
            let up = turn * up.normalize();
            let right = t.cross(up);
            let size = match o.sizes {
                [] => 1.0,
                z => {
                    let i = (s.near.floor() as usize).min(z.len() - 1);
                    let next = z[(i + 1).min(z.len() - 1)];
                    z[i] + (next - z[i]) * (s.near - i as f64).clamp(0.0, 1.0)
                }
            };
            // At a corner it stands on the bisector, stretched to keep its width.
            let bend = (s.after - s.before).normalize_or_zero();
            let stretch = 1.0 / t.dot(s.after).max(0.3) - 1.0;
            for q in &line {
                let d = (right * q.x + up * q.y) * size;
                let p = s.at + d + bend * (d.dot(bend) * stretch);
                m.positions.push(p.to_array());
            }
        }
        let at = |row: usize, i: usize| first + ((row % rows) * n + i % n) as u32;
        for r in 0..piece.len() - 1 {
            let (va, vb) = (piece[r].along as f32, piece[r + 1].along as f32);
            let dir = piece[r].after;
            for i in 0..n {
                let (ua, ub) = (round[i] as f32, round[i + 1] as f32);
                let indices = vec![at(r, i + 1), at(r, i), at(r + 1, i), at(r + 1, i + 1)];
                let p = |v: u32| DVec3::from_array(m.positions[v as usize]);
                if folds_at.is_none() && (p(indices[2]) - p(indices[1])).dot(dir) < 0.0 {
                    folds_at = Some(piece[r].near.round() as usize);
                }
                m.faces.push(Face {
                    indices,
                    uvs: vec![[ub, va], [ua, va], [ua, vb], [ub, vb]],
                    tag: Some("side".into()),
                });
            }
        }
        if !ring {
            let uv = |i: usize| [line[i].x as f32, line[i].y as f32];
            m.faces.push(Face {
                indices: (0..n).map(|i| at(0, i)).collect(),
                uvs: (0..n).map(uv).collect(),
                tag: Some("start".into()),
            });
            m.faces.push(Face {
                indices: (0..n).rev().map(|i| at(rows - 1, i)).collect(),
                uvs: (0..n).rev().map(uv).collect(),
                tag: Some("end".into()),
            });
        }
    }
    Ok((m, folds_at))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: [[f64; 2]; 4] = [[-0.5, 0.0], [0.5, 0.0], [0.5, 0.2], [-0.5, 0.2]];

    fn plain(outline: &[[f64; 2]]) -> Sweep<'_> {
        Sweep {
            outline,
            smooth_outline: false,
            up: DVec3::Y,
            twist_deg: 0.0,
            sizes: &[],
            dash: None,
        }
    }

    fn volume(m: &Mesh) -> f64 {
        m.faces
            .iter()
            .flat_map(|f| {
                let p = |i: usize| DVec3::from_array(m.positions[f.indices[i] as usize]);
                (1..f.indices.len() - 1).map(move |i| p(0).dot(p(i).cross(p(i + 1))) / 6.0)
            })
            .sum()
    }

    #[test]
    fn a_way_is_measured_in_metres() {
        let c = Course::new(&[[0.0; 3], [3.0, 0.0, 0.0], [3.0, 0.0, 4.0]], false, 1).unwrap();
        assert_eq!(c.length(), 7.0);
        assert_eq!(c.at(5.0), DVec3::new(3.0, 0.0, 2.0));
        assert_eq!(c.at(9.0), DVec3::new(3.0, 0.0, 6.0));
        assert_eq!(c.at(-2.0), DVec3::new(-2.0, 0.0, 0.0));
        assert!((c.way(3.0, 1.0) - DVec3::new(1.0, 0.0, 1.0).normalize()).length() < 1e-9);
        assert!((c.way(0.0, 1.0) - DVec3::X).length() < 1e-9);
        // A circle through eight points.
        let round: Vec<[f64; 3]> = (0..9)
            .map(|i| f64::from(i % 8) * std::f64::consts::FRAC_PI_4)
            .map(|a| [2.0 * a.cos(), 0.0, 2.0 * a.sin()])
            .collect();
        let c = Course::new(&round, true, 32).unwrap();
        assert!(c.closed() && (c.length() - 4.0 * std::f64::consts::PI).abs() < 0.02);
        assert!((c.at(c.length() + 1.0) - c.at(1.0)).length() < 1e-9);
        assert!(Course::new(&[[1.0; 3], [1.0; 3]], true, 8).is_none());
    }

    #[test]
    fn a_swept_bar_keeps_its_width_round_a_corner() {
        let c = Course::new(&[[0.0; 3], [3.0, 0.0, 0.0], [3.0, 0.0, 4.0]], false, 1).unwrap();
        let (m, folds) = sweep(&c, &plain(&BAR)).unwrap();
        assert_eq!(folds, None);
        // Mitred: as much as the middle line is long, however the outline is wound.
        assert!((volume(&m) - 7.0 * 0.2).abs() < 1e-9, "{}", volume(&m));
        let back: Vec<[f64; 2]> = BAR.iter().rev().copied().collect();
        assert!((volume(&sweep(&c, &plain(&back)).unwrap().0) - 1.4).abs() < 1e-9);
        let high = m.positions.iter().map(|p| p[1]).fold(0.0, f64::max);
        assert_eq!(high, 0.2);
        // The outline's right side is on the right: the corner turns right, so it is inside.
        let one = plain(&[[0.0, 0.0], [0.5, 0.0], [0.5, 0.2], [0.0, 0.2]]);
        assert!(volume(&sweep(&c, &one).unwrap().0) < 0.7);
    }

    #[test]
    fn dashes_are_pieces_with_gaps() {
        let c = Course::new(&[[0.0; 3], [0.0, 0.0, 10.0]], true, 8).unwrap();
        let mut o = plain(&BAR);
        o.dash = Some([1.0, 2.0]);
        let (m, _) = sweep(&c, &o).unwrap();
        assert!((volume(&m) - 4.0 * 0.2).abs() < 1e-9);
        assert_eq!(m.faces.len(), 4 * 6);
    }

    #[test]
    fn what_cannot_be_swept_says_why() {
        let c = Course::new(&[[0.0; 3], [0.0, 2.0, 0.0]], true, 8).unwrap();
        assert_eq!(sweep(&c, &plain(&BAR)).unwrap_err().field, "up");
        let c = Course::new(&[[0.0; 3], [2.0, 0.0, 0.0]], true, 8).unwrap();
        let bow = [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]];
        assert_eq!(sweep(&c, &plain(&bow)).unwrap_err().field, "outline");
        assert_eq!(sweep(&c, &plain(&BAR[..2])).unwrap_err().field, "outline");
    }
}
