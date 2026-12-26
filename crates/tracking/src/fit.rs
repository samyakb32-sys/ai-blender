//! Cameras, points and the angle of the lens that fit best to what was seen (bundle adjustment).

use crate::sums;
use engine3d_geometry::par;
use glam::{dvec2, DMat3, DQuat, DVec2, DVec3};

/// A camera looks along its -Z, with +Y up in the picture.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    /// Turns the world so that the camera looks along -Z.
    pub turn: DQuat,
    pub eye: DVec3,
}

impl Default for Pose {
    fn default() -> Self {
        Self::START
    }
}

impl Pose {
    pub const START: Self = Self {
        turn: DQuat::IDENTITY,
        eye: DVec3::ZERO,
    };

    pub fn local(&self, p: DVec3) -> DVec3 {
        self.turn * (p - self.eye)
    }

    /// The direction in the world in which `at` is seen.
    pub fn ray(&self, at: DVec2, long: f64) -> DVec3 {
        self.turn.inverse() * at.extend(-long).normalize()
    }
}

/// Where a point is in the picture: half the picture's height is 1.
pub fn shown(p: DVec3, long: f64) -> Option<DVec2> {
    (p.z < -1e-9).then(|| dvec2(p.x, p.y) * (-long / p.z))
}

/// Point `point` is at `at` in the picture of camera `camera`.
#[derive(Clone, Copy, Debug)]
pub struct Sight {
    pub camera: usize,
    pub point: usize,
    pub at: DVec2,
}

#[derive(Clone)]
pub struct Model {
    pub poses: Vec<Pose>,
    pub points: Vec<DVec3>,
    /// The focal length, where half the picture's height is 1.
    pub long: f64,
}

/// What may change, and how errors count.
#[derive(Clone, Copy)]
pub struct How {
    pub rounds: usize,
    /// The lens is known.
    pub fixed_lens: bool,
    /// The camera only turns.
    pub turning: bool,
    /// Pixels in half the picture's height: errors are counted in pixels.
    pub pixels: f64,
}

/// Errors larger than this many pixels count less and less.
const LOOSE: f64 = 1.5;
/// What a point behind the camera costs.
const BEHIND: f64 = 6.0;

pub fn cost_of(square: f64) -> f64 {
    LOOSE * LOOSE * (1.0 + square / (LOOSE * LOOSE)).ln()
}

/// The mean cost of what is seen.
pub fn cost(m: &Model, all: &[Sight], pixels: f64) -> f64 {
    let sum: f64 = all.iter().map(|s| one_cost(m, s, pixels)).sum();
    sum / all.len().max(1) as f64
}

fn one_cost(m: &Model, s: &Sight, pixels: f64) -> f64 {
    let p = m.poses[s.camera].local(m.points[s.point]);
    shown(p, m.long).map_or(LOOSE * LOOSE * BEHIND, |q| {
        cost_of((q - s.at).length_squared() * pixels * pixels)
    })
}

/// How far a point is seen from where it should be, in pixels.
pub fn miss(m: &Model, s: &Sight, pixels: f64) -> f64 {
    let p = m.poses[s.camera].local(m.points[s.point]);
    shown(p, m.long).map_or(f64::MAX, |q| (q - s.at).length() * pixels)
}

type Slopes = (DVec2, [[f64; 6]; 2], [[f64; 3]; 2]);

/// The change of a picture place with the camera's turn and eye (6), and with the point (3).
fn slopes(pose: &Pose, r: DMat3, x: DVec3, long: f64) -> Option<Slopes> {
    let p = pose.local(x);
    let at = shown(p, long)?;
    let by = -long / p.z;
    // Rows of d(at)/d(p).
    let rows = [
        DVec3::new(by, 0.0, -at.x / p.z),
        DVec3::new(0.0, by, -at.y / p.z),
    ];
    let mut camera = [[0.0; 6]; 2];
    let mut point = [[0.0; 3]; 2];
    for k in 0..2 {
        // dp = w x p, so row . (w x p) = w . (p x row).
        let w = p.cross(rows[k]);
        let x = r.transpose() * rows[k];
        camera[k] = [w.x, w.y, w.z, -x.x, -x.y, -x.z];
        point[k] = x.to_array();
    }
    Some((at, camera, point))
}

/// Improves everything together. The first camera stays where it is.
pub fn fit(m: &mut Model, all: &[Sight], how: How) -> f64 {
    let (n, k) = (m.poses.len(), m.points.len());
    let size = n * 6 + 1;
    // What is seen of each point.
    let mut of: Vec<Vec<Sight>> = vec![Vec::new(); k];
    for s in all {
        of[s.point].push(*s);
    }
    // Points go in groups, each with sums of its own.
    let groups = 8.min(k.max(1));
    let mut now = cost(m, all, how.pixels);
    let mut damp = 1e-3;
    let start = m.long;
    for _ in 0..how.rounds {
        type Part = (Vec<f64>, Vec<f64>, Vec<([[f64; 3]; 3], [f64; 3])>);
        let turns: Vec<DMat3> = m.poses.iter().map(|p| DMat3::from_quat(p.turn)).collect();
        let model = &*m;
        let parts: Vec<Part> = par::map(groups, |g| {
            let mut s = vec![0.0; size * size];
            let mut b = vec![0.0; size];
            let mut kept = Vec::new();
            let own = (g * k / groups)..((g + 1) * k / groups);
            for (i, seen_by) in own.clone().zip(&of[own]) {
                let mut v = [[0.0; 3]; 3];
                let mut e = [0.0; 3];
                // Camera blocks against this point, and the lens against it.
                let mut w: Vec<(usize, [[f64; 3]; 6])> = Vec::with_capacity(seen_by.len());
                let mut lens = [0.0; 3];
                for sight in seen_by {
                    let c = sight.camera;
                    let x = model.points[i];
                    let seen = slopes(&model.poses[c], turns[c], x, model.long);
                    let Some((at, mut camera, point)) = seen else {
                        continue;
                    };
                    if how.turning {
                        camera.iter_mut().for_each(|r| r[3..].fill(0.0));
                    }
                    let d = (sight.at - at) * how.pixels;
                    let weight = how.pixels.powi(2) / (1.0 + d.length_squared() / (LOOSE * LOOSE));
                    let d = [sight.at.x - at.x, sight.at.y - at.y];
                    let own = [at.x, at.y];
                    let mut block = [[0.0; 3]; 6];
                    for r in 0..2 {
                        let (cam, pt) = (&camera[r], &point[r]);
                        for (a, va) in cam.iter().enumerate() {
                            let va = va * weight;
                            let row = (c * 6 + a) * size + c * 6;
                            for (to, vb) in s[row..row + 6].iter_mut().zip(cam) {
                                *to += va * vb;
                            }
                            s[(size - 1) * size + c * 6 + a] += va * own[r];
                            b[c * 6 + a] += va * d[r];
                            for (to, vb) in block[a].iter_mut().zip(pt) {
                                *to += va * vb;
                            }
                        }
                        s[size * size - 1] += own[r] * own[r] * weight;
                        b[size - 1] += own[r] * d[r] * weight;
                        for (a, va) in pt.iter().enumerate() {
                            for (to, vb) in v[a].iter_mut().zip(pt) {
                                *to += va * vb * weight;
                            }
                            e[a] += va * d[r] * weight;
                            lens[a] += va * own[r] * weight;
                        }
                    }
                    w.push((c, block));
                }
                // A point that hardly shows how far it is must not run away.
                let most = v[0][0] + v[1][1] + v[2][2];
                for (a, row) in v.iter_mut().enumerate() {
                    row[a] += damp * row[a] + 1e-9 * most + 1e-12;
                }
                let Some(back) = sums::inverse(v) else {
                    kept.push(([[0.0; 3]; 3], [0.0; 3]));
                    continue;
                };
                let through = |r: &[f64; 3]| -> [f64; 3] {
                    std::array::from_fn(|j| (0..3).map(|q| r[q] * back[q][j]).sum())
                };
                let dot = |a: &[f64; 3], b: &[f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                for (c, block) in &w {
                    for (a, row) in block.iter().enumerate() {
                        let t = through(row);
                        for (c2, other) in w.iter().filter(|o| o.0 <= *c) {
                            let at = (c * 6 + a) * size + c2 * 6;
                            for (to, o) in s[at..at + 6].iter_mut().zip(other) {
                                *to -= dot(&t, o);
                            }
                        }
                        s[(size - 1) * size + c * 6 + a] -= dot(&t, &lens);
                        b[c * 6 + a] -= dot(&t, &e);
                    }
                }
                let t = through(&lens);
                s[size * size - 1] -= dot(&t, &lens);
                b[size - 1] -= dot(&t, &e);
                kept.push((back, e));
            }
            (s, b, kept)
        });
        let mut s = vec![0.0; size * size];
        let mut b = vec![0.0; size];
        for (ps, pb, _) in &parts {
            s.iter_mut().zip(ps).for_each(|(a, b)| *a += b);
            b.iter_mut().zip(pb).for_each(|(a, b)| *a += b);
        }
        // An unusual lens needs a reason.
        let odd = 1.0 / 0.7f64.powi(2);
        s[size * size - 1] += odd;
        b[size - 1] -= odd * (m.long / start).ln();
        let hold = |s: &mut Vec<f64>, i: usize| s[i * size + i] += 1e18;
        let mut better = false;
        for _ in 0..6 {
            let (mut s, mut step) = (s.clone(), b.clone());
            for i in 0..size {
                let v = s[i * size + i];
                s[i * size + i] = v + damp * v.abs() + 1e-9;
            }
            for i in 0..if n > 1 { 6 } else { 0 } {
                hold(&mut s, i);
            }
            if how.turning {
                (0..n).for_each(|c| (3..6).for_each(|i| hold(&mut s, c * 6 + i)));
            }
            if how.fixed_lens {
                hold(&mut s, size - 1);
            }
            if !sums::solve(&mut s, &mut step) {
                damp = (damp * 8.0).max(1e-6);
                continue;
            }
            let mut next = m.clone();
            for (p, d) in next.poses.iter_mut().zip(step.chunks_exact(6)) {
                let w = DVec3::new(d[0], d[1], d[2]);
                p.turn = (DQuat::from_scaled_axis(w) * p.turn).normalize();
                p.eye += DVec3::new(d[3], d[4], d[5]);
            }
            let zoom = step[size - 1].clamp(-0.3, 0.3);
            next.long = (m.long * zoom.exp()).clamp(0.15, 60.0);
            let kept = parts.iter().flat_map(|p| &p.2);
            for (i, (back, e)) in kept.enumerate() {
                let mut e = *e;
                for s in &of[i] {
                    let seen = slopes(&m.poses[s.camera], turns[s.camera], m.points[i], m.long);
                    let Some((at, mut camera, point)) = seen else {
                        continue;
                    };
                    if how.turning {
                        camera.iter_mut().for_each(|r| r[3..].fill(0.0));
                    }
                    let d = (s.at - at) * how.pixels;
                    let w = how.pixels.powi(2) / (1.0 + d.length_squared() / (LOOSE * LOOSE));
                    let own = &step[s.camera * 6..s.camera * 6 + 6];
                    for r in 0..2 {
                        let moved: f64 = camera[r].iter().zip(own).map(|(a, b)| a * b).sum();
                        let moved = moved + [at.x, at.y][r] * step[size - 1];
                        for (to, v) in e.iter_mut().zip(point[r]) {
                            *to -= v * moved * w;
                        }
                    }
                }
                let d: [f64; 3] = std::array::from_fn(|j| (0..3).map(|q| back[j][q] * e[q]).sum());
                next.points[i] += DVec3::from_array(d);
            }
            let then = cost(&next, all, how.pixels);
            if then.is_finite() && then < now {
                let gain = (now - then) / now.max(1e-12);
                *m = next;
                now = then;
                damp = (damp * 0.2).max(1e-9);
                better = gain > 1e-5;
                break;
            }
            damp *= 8.0;
            if damp > 1e8 {
                break;
            }
        }
        if !better {
            break;
        }
    }
    now
}

/// One camera among points that stay: from a pose nearby. With the mean cost.
pub fn stand(mut pose: Pose, seen: &[(DVec3, DVec2)], long: f64, how: How) -> (Pose, f64) {
    let of = |p: &Pose| {
        let one = |(x, at): &(DVec3, DVec2)| {
            shown(p.local(*x), long).map_or(LOOSE * LOOSE * BEHIND, |q| {
                cost_of((q - *at).length_squared() * how.pixels.powi(2))
            })
        };
        seen.iter().map(one).sum::<f64>() / seen.len().max(1) as f64
    };
    let mut now = of(&pose);
    let mut damp = 1e-3;
    for _ in 0..how.rounds {
        let mut m = [[0.0; 6]; 6];
        let mut b = [0.0; 6];
        let r = DMat3::from_quat(pose.turn);
        for (x, to) in seen {
            let Some((at, mut camera, _)) = slopes(&pose, r, *x, long) else {
                continue;
            };
            if how.turning {
                camera.iter_mut().for_each(|r| r[3..].fill(0.0));
            }
            let d = *to - at;
            let w = how.pixels.powi(2)
                / (1.0 + d.length_squared() * how.pixels.powi(2) / (LOOSE * LOOSE));
            for (row, e) in camera.iter().zip([d.x, d.y]) {
                for a in 0..6 {
                    for c in 0..6 {
                        m[a][c] += row[a] * row[c] * w;
                    }
                    b[a] += row[a] * e * w;
                }
            }
        }
        let mut better = false;
        for _ in 0..8 {
            let mut m = m;
            for (k, row) in m.iter_mut().enumerate() {
                row[k] += damp * row[k] + 1e-9;
            }
            let Some(back) = sums::inverse(m) else {
                damp *= 10.0;
                continue;
            };
            let d: [f64; 6] =
                std::array::from_fn(|k| back[k].iter().zip(b).map(|(a, b)| a * b).sum());
            let next = Pose {
                turn: (DQuat::from_scaled_axis(DVec3::new(d[0], d[1], d[2])) * pose.turn)
                    .normalize(),
                eye: pose.eye + DVec3::new(d[3], d[4], d[5]),
            };
            let then = of(&next);
            if then < now {
                better = now - then > 1e-9 * now;
                (pose, now) = (next, then);
                damp = (damp * 0.2).max(1e-9);
                break;
            }
            damp *= 10.0;
        }
        if !better {
            break;
        }
    }
    (pose, now)
}

/// Where rays from several places meet, and the widest angle between two of them.
pub fn meet(rays: &[(DVec3, DVec3)]) -> Option<(DVec3, f64)> {
    let mut m = [[0.0; 3]; 3];
    let mut b = [0.0; 3];
    for (from, way) in rays {
        let d = way.to_array();
        for i in 0..3 {
            for j in 0..3 {
                let v = f64::from(u8::from(i == j)) - d[i] * d[j];
                m[i][j] += v;
                b[i] += v * from[j];
            }
        }
    }
    let back = sums::inverse(m)?;
    let at: [f64; 3] = std::array::from_fn(|k| (0..3).map(|j| back[k][j] * b[j]).sum());
    let at = DVec3::from_array(at);
    let mut wide = 0f64;
    let first = rays.first()?.1;
    for (_, way) in rays {
        wide = wide.max(first.cross(*way).length().atan2(first.dot(*way)));
    }
    let last = rays[rays.len() - 1].1;
    for (_, way) in rays {
        wide = wide.max(last.cross(*way).length().atan2(last.dot(*way)));
    }
    let ahead = rays.iter().all(|(from, way)| (at - *from).dot(*way) > 0.0);
    (ahead && at.is_finite()).then_some((at, wide))
}
