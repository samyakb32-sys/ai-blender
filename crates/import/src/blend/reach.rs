//! Chains of bones that reach for something.

use glam::{DMat3, DMat4, DQuat, DVec3};

/// One bone of a chain.
pub struct Link {
    /// Where it stands: its head, and its axes with their sizes.
    pub m: DMat4,
    /// The one it hangs on, further up in the list.
    pub up: Option<usize>,
    /// How it would stand if it were not turned, as seen from that one.
    pub rest: DMat4,
    pub long: f64,
    /// May not turn about these axes of its own.
    pub locked: [bool; 3],
    /// How far it may turn about each.
    pub limits: [Option<[f64; 2]>; 3],
    /// 0 gives way, 1 doesn't.
    pub stiff: [f64; 3],
}

pub struct Goal {
    pub tip: usize,
    /// What reaches is the tail of the tip, not its head.
    pub tail: bool,
    pub to: Option<DVec3>,
    pub turn: Option<DQuat>,
    pub weights: [f64; 2],
    /// Where the chain bends to, and the turn that is added to it.
    pub pole: Option<(DVec3, f64)>,
}

fn turned(m: &DMat4, q: DQuat, about: DVec3) -> DMat4 {
    DMat4::from_translation(about) * DMat4::from_quat(q) * DMat4::from_translation(-about) * *m
}

/// The turn of a matrix without its sizes.
pub fn turn(m: &DMat4) -> DMat3 {
    DMat3::from_cols(
        m.x_axis.truncate().normalize_or(DVec3::X),
        m.y_axis.truncate().normalize_or(DVec3::Y),
        m.z_axis.truncate().normalize_or(DVec3::Z),
    )
}

impl Goal {
    fn end(&self, all: &[Link]) -> DVec3 {
        let l = &all[self.tip];
        l.m.transform_point3(DVec3::Y * if self.tail { l.long } else { 0.0 })
    }
}

/// Whether a link is the other or hangs on it.
fn carries(all: &[Link], who: usize, tip: usize) -> bool {
    let mut at = Some(tip);
    while let Some(i) = at {
        if i == who {
            return true;
        }
        at = all[i].up;
    }
    false
}

fn swing(all: &mut [Link], who: usize, q: DQuat) {
    let about = all[who].m.w_axis.truncate();
    for i in who..all.len() {
        if carries(all, who, i) {
            all[i].m = turned(&all[i].m, q, about);
        }
    }
}

/// Turns the links until their tips are where they should be, or as near as they come, each
/// turning as little as it can.
pub fn reach(all: &mut [Link], goals: &[Goal]) {
    // First as it stands, only towards the goal and with its bend to the pole.
    for g in goals {
        let (Some((pole, more)), Some(to)) = (g.pole, g.to) else {
            continue;
        };
        let mut root = g.tip;
        while let Some(p) = all[root].up {
            root = p;
        }
        let head = all[root].m.w_axis.truncate();
        let side = turn(&all[root].m) * DVec3::new(more.cos(), 0.0, more.sin());
        let frame = |way: DVec3, high: DVec3| {
            let way = way.try_normalize()?;
            let high = high.reject_from_normalized(way).try_normalize()?;
            Some(DMat3::from_cols(way, high, way.cross(high)))
        };
        let (was, is) = (
            frame(g.end(all) - head, side),
            frame(to - head, pole - head),
        );
        if let (Some(was), Some(is)) = (was, is) {
            swing(all, root, DQuat::from_mat3(&(is * was.transpose())));
        }
    }
    // Then by selectively damped least squares (Buss and Kim, 2005).
    const MOST: f64 = std::f64::consts::FRAC_PI_4;
    let step = all
        .iter()
        .map(|l| l.long * stretched(&l.m))
        .fold(0.0, f64::max)
        / 2.0;
    let free = |l: &Link, k: usize| !l.locked[k] && l.stiff[k] < 0.999;
    let joints: Vec<(usize, usize)> = (0..all.len())
        .flat_map(|i| (0..3).map(move |k| (i, k)))
        .filter(|(i, k)| free(&all[*i], *k))
        .collect();
    // Those that are at the end of what they may turn, for one step.
    let mut held = vec![false; joints.len()];
    let mut steps = 0;
    while steps < 500 {
        // What is missing, and what each joint does about it: one row for each number.
        let (mut miss, mut ways): (Vec<f64>, Vec<Vec<f64>>) = (Vec::new(), Vec::new());
        let axis = |i: usize, k: usize| turn(&all[i].m).col(k) * (1.0 - all[i].stiff[k]);
        for g in goals {
            let mut add = |off: DVec3, way: &dyn Fn(usize, usize) -> DVec3, weight: f64| {
                for c in 0..3 {
                    miss.push(off[c] * weight);
                    let one = |((i, k), held): (&(usize, usize), &bool)| {
                        if !held && carries(all, *i, g.tip) {
                            way(*i, *k)[c] * weight
                        } else {
                            0.0
                        }
                    };
                    ways.push(joints.iter().zip(&held).map(one).collect());
                }
            };
            if let Some(to) = g.to {
                let end = g.end(all);
                let arm = |i: usize, k: usize| axis(i, k).cross(end - all[i].m.w_axis.truncate());
                add((to - end).clamp_length_max(step), &arm, g.weights[0]);
            }
            if let Some(q) = g.turn {
                let d = q * DQuat::from_mat3(&turn(&all[g.tip].m)).inverse();
                let d = if d.w < 0.0 { -d } else { d };
                add(
                    d.to_scaled_axis().clamp_length_max(MOST),
                    &axis,
                    g.weights[1],
                );
            }
        }
        let n = miss.len();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let square = |i: usize| (0..n).map(|k| dot(&ways[i], &ways[k])).collect();
        let mut square: Vec<Vec<f64>> = (0..n).map(square).collect();
        let main = main_ways(&mut square);
        let strong = (0..n).map(|i| square[i][i]).fold(0.0, f64::max).sqrt();
        let most = |v: &[f64]| v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        let mut by = vec![0.0; joints.len()];
        for (i, u) in main.iter().enumerate() {
            let s = square[i][i].max(0.0).sqrt();
            if s < 1e-9 || s < strong * 1e-7 {
                continue;
            }
            let v: Vec<f64> = (0..joints.len())
                .map(|j| (0..n).map(|r| ways[r][j] * u[r]).sum::<f64>() / s)
                .collect();
            // How far the ends go by it, and how far all joints together would take them.
            let (mut goes, mut could) = (0.0, 0.0);
            for e in (0..n).step_by(3) {
                goes += DVec3::new(u[e], u[e + 1], u[e + 2]).length();
                for (j, v) in v.iter().enumerate() {
                    let way = DVec3::new(ways[e][j], ways[e + 1][j], ways[e + 2][j]);
                    could += v.abs() * way.length() / s;
                }
            }
            let limit = MOST * (goes / could.max(1e-12)).min(1.0);
            let much = dot(u, &miss) / s;
            let much = much.clamp(-limit / most(&v), limit / most(&v));
            by.iter_mut().zip(&v).for_each(|(b, v)| *b += v * much);
        }
        let far = most(&by);
        let less = (MOST / far.max(1e-12)).min(1.0);
        let mut turns = vec![DVec3::ZERO; all.len()];
        for ((i, k), b) in joints.iter().zip(&by) {
            turns[*i] += axis(*i, *k) * (b * less);
        }
        // Whoever would go too far stops there, and the others do without.
        let mut stopped = false;
        for (j, (i, k)) in joints.iter().enumerate() {
            let Some(ends) = all[*i].limits[*k].filter(|_| !held[j]) else {
                continue;
            };
            let (_, now) = own_angles(all, *i, DQuat::IDENTITY);
            let (_, next) = own_angles(all, *i, DQuat::from_scaled_axis(turns[*i]));
            let to = next[*k].min(ends[1].max(0.0)).max(ends[0].min(0.0));
            if (to - next[*k]).abs() > 1e-9 {
                (held[j], stopped) = (true, true);
                let mut a = now;
                a[*k] = to;
                set_angles(all, *i, a);
            }
        }
        if stopped {
            continue;
        }
        held.fill(false);
        steps += 1;
        if far < 1e-6 {
            break;
        }
        // Those further out first, so that each turns about its axes as they were.
        for i in (0..all.len()).rev() {
            swing(all, i, DQuat::from_scaled_axis(turns[i]));
        }
    }
}

/// How much longer a bone is than it was made.
fn stretched(m: &DMat4) -> f64 {
    m.y_axis.truncate().length()
}

/// The directions in which a symmetric matrix only stretches, which leaves it with their
/// strengths on its diagonal (Jacobi's method).
fn main_ways(a: &mut [Vec<f64>]) -> Vec<Vec<f64>> {
    let n = a.len();
    let mut out: Vec<Vec<f64>> = (0..n)
        .map(|i| (0..n).map(|k| f64::from(u8::from(i == k))).collect())
        .collect();
    for _ in 0..30 {
        let all: f64 = (0..n).map(|i| a[i][i].abs()).sum();
        let mut off = 0.0;
        for i in 0..n {
            for k in i + 1..n {
                let x = a[i][k];
                off += x.abs();
                if x.abs() <= all * 1e-17 {
                    continue;
                }
                let t = (a[k][k] - a[i][i]) / (2.0 * x);
                let t = t.signum() / (t.abs() + t.hypot(1.0));
                let c = 1.0 / t.hypot(1.0);
                let s = t * c;
                for row in a.iter_mut() {
                    (row[i], row[k]) = (c * row[i] - s * row[k], s * row[i] + c * row[k]);
                }
                let (front, back) = a.split_at_mut(k);
                let mix = |(p, q): (&mut f64, &mut f64)| {
                    (*p, *q) = (c * *p - s * *q, s * *p + c * *q);
                };
                front[i].iter_mut().zip(back[0].iter_mut()).for_each(mix);
                let (front, back) = out.split_at_mut(k);
                front[i].iter_mut().zip(back[0].iter_mut()).for_each(mix);
            }
        }
        if off <= all * 1e-14 {
            break;
        }
    }
    out
}

/// The axes that a link is turned from, and its three angles if it were turned some more.
fn own_angles(all: &[Link], i: usize, more: DQuat) -> (DMat3, [f64; 3]) {
    let up = all[i].up.map_or(DMat4::IDENTITY, |p| all[p].m);
    let from = turn(&(up * all[i].rest));
    let now = from.transpose() * DMat3::from_quat(more) * turn(&all[i].m);
    (from, super::pose::angles(1, now)[0])
}

fn set_angles(all: &mut [Link], i: usize, to: [f64; 3]) {
    let (from, _) = own_angles(all, i, DQuat::IDENTITY);
    let q = from * super::pose::euler_matrix(1, to) * turn(&all[i].m).transpose();
    swing(all, i, DQuat::from_mat3(&q));
}
