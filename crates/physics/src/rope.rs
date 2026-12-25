//! Ropes, cables and chains between two ends that are led about. Every short piece keeps its
//! length exactly: the pull along the whole rope is found at once, not piece by piece.

use crate::wave;
use glam::DVec3;

#[derive(Debug, Clone)]
pub struct Rope {
    /// Where each end is at every frame; one entry if it stands still. The second end may be
    /// free.
    pub first: Vec<DVec3>,
    pub last: Option<Vec<DVec3>>,
    /// Metres.
    pub length: f64,
    /// How many pieces it bends between.
    pub pieces: usize,
    pub radius: f64,
    /// It bends no tighter than round this, in metres.
    pub bend: f64,
    /// Kilograms per metre.
    pub weight: f64,
    pub gravity: DVec3,
    /// Height of the floor it lies on.
    pub floor: Option<f64>,
    /// Metres per second.
    pub wind: DVec3,
    /// How unsteady the wind is, 0 to 1.
    pub gusts: f64,
    pub frames_per_second: f64,
    /// Frames after the first.
    pub frames: usize,
}

/// Seconds it hangs still before the first frame.
const BEFORE: f64 = 4.0;
const STEPS_PER_SECOND: f64 = 480.0;
/// Air, times how round things catch it, times half: newtons per square metre at 1 m/s.
const CATCH: f64 = 0.5 * 1.2 * 1.1;

/// The points of the rope at every frame, and by how much it was pulled longer than it is.
pub fn hang(r: &Rope) -> (Vec<Vec<DVec3>>, f64) {
    let at = |way: &[DVec3], frame: usize, t: f64| {
        let a = way[frame.min(way.len() - 1)];
        a.lerp(way[(frame + 1).min(way.len() - 1)], t)
    };
    let ends = |frame: usize, t: f64| {
        let last = r.last.as_ref().map(|w| at(w, frame, t));
        (at(&r.first, frame, t), last)
    };
    let mut p = start(r, ends(0, 0.0));
    let mut speed = vec![DVec3::ZERO; p.len()];
    let mut over = 0.0f64;
    let dt = 1.0 / STEPS_PER_SECOND;
    let calm = (BEFORE * STEPS_PER_SECOND) as usize;
    for i in 0..calm {
        // Slowed down at first, then as it will hang in this wind.
        let slow = if i < calm / 2 { 6.0 } else { 1.0 };
        let time = (i as f64 - calm as f64) * dt;
        over = over.max(step(r, &mut p, &mut speed, ends(0, 0.0), (dt, time, slow)));
    }
    let steps = (STEPS_PER_SECOND / r.frames_per_second).ceil().max(1.0) as usize;
    let dt = 1.0 / (r.frames_per_second * steps as f64);
    let mut out = Vec::with_capacity(r.frames + 1);
    out.push(p.clone());
    for frame in 0..r.frames {
        for s in 1..=steps {
            let t = s as f64 / steps as f64;
            let time = (frame as f64 + t) / r.frames_per_second;
            over = over.max(step(r, &mut p, &mut speed, ends(frame, t), (dt, time, 0.0)));
        }
        out.push(p.clone());
    }
    (out, over)
}

/// A bow of the right length between the ends, that keeps off the floor.
fn start(r: &Rope, (a, b): (DVec3, Option<DVec3>)) -> Vec<DVec3> {
    let n = r.pieces;
    let down = r.gravity.try_normalize().unwrap_or(DVec3::NEG_Y);
    let side = down.any_orthonormal_vector();
    let room = r
        .floor
        .map_or(f64::MAX, |y| (a.y.min(b.map_or(a.y, |b| b.y)) - y).max(0.0));
    let Some(b) = b else {
        // Straight down, the rest of it along the floor.
        return (0..=n)
            .map(|i| {
                let s = r.length * i as f64 / n as f64;
                let fall = s.min(room);
                a + down * fall + side * ((s - fall) + s * 1e-3)
            })
            .collect();
    };
    let far = (b - a).length();
    let spare = (r.length * r.length - far * far).max(0.0);
    // Of a flat bow: its length is that of the line and 8/3 of its depth squared over it. A deep
    // one is nearly two straight halves.
    let deep = (spare * 3.0 / 16.0)
        .sqrt()
        .max(spare.sqrt() / 2.0 * (1.0 - far / r.length));
    let fall = deep.min(room);
    let aside = (deep * deep - fall * fall).max(0.0).sqrt() + deep * 1e-3;
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            a.lerp(b, t) + (down * fall + side * aside) * (4.0 * t * (1.0 - t))
        })
        .collect()
}

/// One small step. Gives by how much the rope is too short for its ends.
fn step(
    r: &Rope,
    p: &mut [DVec3],
    speed: &mut [DVec3],
    (a, b): (DVec3, Option<DVec3>),
    (dt, time, slow): (f64, f64, f64),
) -> f64 {
    let n = p.len() - 1;
    let far = b.map_or(0.0, |b| (b - a).length());
    let piece = r.length.max(far) / n as f64;
    let held = |i: usize| i == 0 || (i == n && b.is_some());
    let before = p.to_vec();
    // The air pushes at its side, the more the faster it blows.
    let mass = (r.weight * piece).max(1e-12);
    for i in 0..=n {
        if held(i) {
            continue;
        }
        let along = (p[(i + 1).min(n)] - p[i - 1]).normalize_or_zero();
        let flow = blow(r, p[i], time) - speed[i];
        let across = flow - along * flow.dot(along);
        // Never past the speed of the air itself.
        let push = (CATCH * 2.0 * r.radius * piece * across.length() / mass * dt).min(1.0);
        speed[i] += r.gravity * dt + across * push;
        speed[i] *= 1.0 - (slow + 0.15).min(1.0 / dt) * dt;
    }
    // Its own threads rub: sharp kinks die out before long swings do.
    let rub = (40.0 * dt).min(0.5);
    let was = speed.to_vec();
    for i in 1..n {
        speed[i] += ((was[i - 1] + was[i + 1]) / 2.0 - was[i]) * rub;
    }
    for i in 0..=n {
        p[i] += speed[i] * dt;
    }
    p[0] = a;
    if let Some(b) = b {
        p[n] = b;
    }
    let low = r.floor.map(|y| y + r.radius);
    for _ in 0..4 {
        soften(p, piece * piece / r.bend.max(piece), &held);
        keep(p, piece, &held);
        if let Some(low) = low {
            for i in 0..=n {
                if p[i].y < low && !held(i) {
                    // It lies there and hardly slides.
                    let press = low - p[i].y;
                    p[i].y = low;
                    let slid = p[i] - before[i];
                    let slid = DVec3::new(slid.x, 0.0, slid.z);
                    let hold = (0.5 * press / slid.length().max(1e-12)).min(1.0);
                    p[i] -= slid * hold;
                }
            }
        }
    }
    for i in 0..=n {
        speed[i] = (p[i] - before[i]) / dt;
    }
    (far - r.length).max(0.0)
}

/// Open bends that are too tight: `most` is how far a point may be off the middle of its
/// neighbours, times two.
fn soften(p: &mut [DVec3], most: f64, held: &dyn Fn(usize) -> bool) {
    // To and fro, so that no end of it is favoured.
    let n = p.len();
    for i in (1..n - 1).chain((1..n - 1).rev()) {
        let off = p[i - 1] + p[i + 1] - p[i] * 2.0;
        let far = off.length();
        if far > most {
            let by = off * ((1.0 - most / far) / 6.0);
            p[i] += by * 2.0;
            for k in [i - 1, i + 1] {
                if !held(k) {
                    p[k] -= by;
                }
            }
        }
    }
}

/// Bring every piece to its length: all pulls at once, from the row of equations they make.
fn keep(p: &mut [DVec3], piece: f64, held: &dyn Fn(usize) -> bool) {
    let n = p.len() - 1;
    let light = |i: usize| if held(i) { 0.0 } else { 1.0 };
    let way: Vec<DVec3> = p
        .windows(2)
        .map(|w| (w[1] - w[0]).try_normalize().unwrap_or(DVec3::X))
        .collect();
    // Thomas' way of solving rows that touch only their neighbours.
    let mut next = vec![0.0; n];
    let mut pull = vec![0.0; n];
    for i in 0..n {
        let off = |k: usize| -light(k) * way[k - 1].dot(way[k]);
        let miss = (p[i + 1] - p[i]).length() - piece;
        // A little give: between two held ends in one line no pull would be the right one.
        let own = light(i) + light(i + 1) + 1e-6;
        let (left, have) = if i > 0 {
            (off(i), pull[i - 1])
        } else {
            (0.0, 0.0)
        };
        let gone = if i > 0 { next[i - 1] } else { 0.0 };
        let m = 1.0 / (own - left * gone).max(1e-9);
        next[i] = if i + 1 < n { off(i + 1) * m } else { 0.0 };
        pull[i] = (miss - left * have) * m;
    }
    for i in (0..n.saturating_sub(1)).rev() {
        pull[i] -= next[i] * pull[i + 1];
    }
    for i in 0..n {
        let by = way[i] * pull[i].clamp(-piece, piece);
        p[i] += by * light(i);
        p[i + 1] -= by * light(i + 1);
    }
}

fn blow(r: &Rope, at: DVec3, time: f64) -> DVec3 {
    let strength = r.wind.length();
    if strength == 0.0 {
        return DVec3::ZERO;
    }
    let along = r.wind / strength;
    let side = along.any_orthonormal_vector();
    let gone = strength * time / 4.0 - at.dot(along) / 4.0;
    let swell = 0.6 * wave(gone * 0.7 + 0.2) + 0.3 * wave(gone * 1.9 + 0.1);
    let turn = 0.35 * wave(gone * 1.1 + 0.5) + 0.2 * wave(gone * 2.3);
    r.wind + (along * swell + side * turn) * strength * r.gusts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rope(first: DVec3, last: Option<DVec3>, length: f64) -> Rope {
        Rope {
            first: vec![first],
            last: last.map(|l| vec![l]),
            length,
            pieces: 40,
            radius: 0.01,
            bend: 0.06,
            weight: 0.2,
            gravity: DVec3::NEG_Y * 9.81,
            floor: None,
            wind: DVec3::ZERO,
            gusts: 0.0,
            frames_per_second: 30.0,
            frames: 0,
        }
    }

    fn long(p: &[DVec3]) -> f64 {
        p.windows(2).map(|w| (w[1] - w[0]).length()).sum()
    }

    #[test]
    fn a_slack_rope_hangs_in_a_catenary() {
        for length in [2.02, 2.5, 5.0] {
            let (out, over) = hang(&rope(DVec3::X * -1.0, Some(DVec3::X), length));
            let p = &out[0];
            assert!((long(p) - length).abs() < length * 1e-3, "{}", long(p));
            // Half the length is c sinh(1 / c), the depth c (cosh(1 / c) - 1).
            let (mut lo, mut hi) = (0.05, 100.0);
            for _ in 0..100 {
                let c: f64 = (lo + hi) / 2.0;
                if c * (1.0 / c).sinh() > length / 2.0 {
                    lo = c;
                } else {
                    hi = c;
                }
            }
            let deep = lo * ((1.0 / lo).cosh() - 1.0);
            let low = p.iter().map(|p| p.y).fold(0.0, f64::min);
            assert!((low + deep).abs() < 0.02 * deep, "{length}: {low} {deep}");
            assert!(over == 0.0 && p.iter().all(|p| p.z.abs() < 0.02));
        }
    }

    #[test]
    fn a_taut_rope_is_straight_and_says_when_it_is_too_short() {
        let (out, over) = hang(&rope(DVec3::ZERO, Some(DVec3::new(3.0, 4.0, 0.0)), 4.5));
        assert!((over - 0.5).abs() < 1e-9);
        for (i, p) in out[0].iter().enumerate() {
            let want = DVec3::new(3.0, 4.0, 0.0) * i as f64 / 40.0;
            assert!((*p - want).length() < 5e-3, "{i} {p} {want}");
        }
    }

    #[test]
    fn a_free_end_swings_like_a_hanging_chain() {
        // Its slowest swing takes 2 pi / (1.2024 sqrt(g / l)).
        let mut r = rope(DVec3::ZERO, None, 1.0);
        let push = |i: usize| DVec3::X * 0.05 * (1.0 - (i as f64 / 3.0).min(1.0));
        r.first = (0..200).map(push).collect();
        r.frames = 199;
        let (out, _) = hang(&r);
        let x: Vec<f64> = out.iter().map(|p| p[40].x).collect();
        let cross: Vec<f64> = (10..x.len())
            .filter(|i| x[i - 1] > 0.0 && x[*i] <= 0.0)
            .map(|i| i as f64 - x[i] / (x[i] - x[i - 1]))
            .collect();
        let long = (cross[cross.len() - 1] - cross[0]) / (cross.len() - 1) as f64 / 30.0;
        let want = std::f64::consts::TAU / (1.2024 * 9.81f64.sqrt());
        assert!((long - want).abs() < 0.06 * want, "{long} {want}");
    }

    #[test]
    fn what_is_too_long_lies_on_the_floor() {
        for last in [Some(DVec3::new(1.0, 0.8, 0.0)), None] {
            let mut r = rope(DVec3::Y * 0.8, last, 4.0);
            r.floor = Some(0.0);
            r.frames = 60;
            let (out, _) = hang(&r);
            for p in &out {
                assert!(p.iter().all(|p| p.y > 0.0099 && p.is_finite()));
                assert!((long(p) - 4.0).abs() < 0.03, "{}", long(p));
            }
            // Round the corner onto the floor, not folded.
            for w in out[60].windows(3) {
                let (a, b) = ((w[1] - w[0]).normalize(), (w[2] - w[1]).normalize());
                assert!(a.dot(b) > 0.2, "{}", a.dot(b));
            }
            let lying = out[60].iter().filter(|p| p.y < 0.02).count();
            assert!(lying > 14, "{lying}");
            let moved = out[59].iter().zip(&out[60]);
            let moved = moved.map(|(a, b)| (*a - *b).length()).fold(0.0, f64::max);
            assert!(moved < 3e-3, "{moved}");
        }
    }

    #[test]
    fn it_follows_its_ends_and_leans_in_the_wind() {
        let mut r = rope(DVec3::ZERO, Some(DVec3::X), 1.6);
        r.last = Some(
            (0..=60)
                .map(|i| DVec3::X * (1.0 + i as f64 / 100.0))
                .collect(),
        );
        r.frames = 60;
        let (out, over) = hang(&r);
        assert!(over < 1e-9);
        for (i, p) in out.iter().enumerate() {
            assert!((p[40].x - 1.0 - i as f64 / 100.0).abs() < 1e-9 && p[0] == DVec3::ZERO);
            assert!((long(p) - 1.6).abs() < 5e-3, "{i} {}", long(p));
        }
        let mut r = rope(DVec3::ZERO, None, 1.0);
        r.wind = DVec3::X * 12.0;
        let (out, _) = hang(&r);
        // A straight line at the angle where the wind across it is as strong as its weight.
        let (push, weight) = (CATCH * 0.02 * 144.0, 0.2 * 9.81);
        let end = out[0][40];
        let lean = end.x.atan2(-end.y);
        let rest = weight * lean.sin() - push * lean.cos().powi(2);
        assert!(rest.abs() < 0.03 * weight, "{lean} {rest}");
        assert!((end.length() - 1.0).abs() < 1e-3, "{end}");
    }
}
