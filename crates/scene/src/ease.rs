//! Easing between keys. Eased tracks are stored as straight ones with more keys, so that
//! whatever reads a track (exports, physics, other programs) sees the same motion.

use super::{Ctx, MAX_FRAME, MAX_TRACK_KEYS};
use crate::model::TICKS_PER_FRAME;
use engine3d_protocol::{Ease, ErrorCode, ErrorInfo, Interpolation};

pub(super) type Keys = Vec<(i64, Vec<f64>)>;

/// Fewest straight pieces a curve between two keys is stored as.
const PIECES: i64 = 8;

/// Whether what lies between two keys is a curve.
pub(super) fn curved(way: Ease) -> bool {
    !matches!(way, Ease::Step | Ease::Linear | Ease::Slerp)
}

/// How a track that was given like this is stored.
pub(super) fn stored(way: Ease, turns: bool) -> Interpolation {
    match (way, turns) {
        (Ease::Step, _) => Interpolation::Step,
        (_, true) => Interpolation::Slerp,
        _ => Interpolation::Linear,
    }
}

/// How far on the way from one key to the next at `u` of the time. `Smooth` here stops at both.
pub(super) fn share(way: Ease, u: f64) -> f64 {
    if u >= 1.0 {
        return 1.0;
    }
    match way {
        Ease::Step => 0.0,
        Ease::Linear | Ease::Slerp => u,
        Ease::Smooth | Ease::EaseInOut => u * u * (3.0 - 2.0 * u),
        Ease::EaseIn => u * u,
        Ease::EaseOut => u * (2.0 - u),
        Ease::Bounce => {
            // Falls from 1 down to 0, then hops of half the length, a quarter of the height.
            let (mut start, mut long) = (-1.0, 2.0);
            // The first fall is half a hop; all of them last 1 + 1 + 1/2 + 1/4.
            let t = u * 2.75;
            loop {
                if t < start + long || long < 0.3 {
                    let x = ((t - start) / long * 2.0 - 1.0).min(1.0);
                    return 1.0 - (long / 2.0).powi(2) * (1.0 - x * x);
                }
                start += long;
                long /= 2.0;
            }
        }
        Ease::Elastic => {
            let turns = u * 3.25;
            1.0 - 2f64.powf(-9.0 * u) * (1.0 - u) * (turns * std::f64::consts::TAU).cos()
        }
        Ease::Overshoot => {
            let v = u - 1.0;
            1.0 + v * v * (2.70158 * v + 1.70158)
        }
    }
}

/// The ticks between two keys at which a curve is stored: every frame, more often if they are
/// close together. Neither end is among them.
pub(super) fn between(from: i64, to: i64, least: i64) -> impl Iterator<Item = (i64, f64)> {
    let long = to - from;
    let pieces = (long / TICKS_PER_FRAME).max(PIECES).max(least).min(long);
    (1..pieces).map(move |i| {
        let t = from + (i128::from(long) * i128::from(i) / i128::from(pieces)) as i64;
        (t, (t - from) as f64 / long as f64)
    })
}

fn too_many(cx: &Ctx, field: &str) -> ErrorInfo {
    let m = format!("this makes more than {MAX_TRACK_KEYS} keys");
    cx.err(ErrorCode::InvalidValue, field, m)
        .with_hint("Curves are stored with a key per frame. Give a shorter stretch, or fewer rounds with repeat.")
}

/// Speed of each number at each key for one smooth curve that never leaves the range between
/// its keys (Fritsch and Carlson): none at both ends and where it turns back.
fn slopes(keys: &Keys) -> Vec<Vec<f64>> {
    let width = keys[0].1.len();
    let mut out = vec![vec![0.0; width]; keys.len()];
    for k in 1..keys.len().saturating_sub(1) {
        let (h0, h1) = (keys[k].0 - keys[k - 1].0, keys[k + 1].0 - keys[k].0);
        let (h0, h1) = (h0 as f64, h1 as f64);
        for (c, slope) in out[k].iter_mut().enumerate() {
            let before = (keys[k].1[c] - keys[k - 1].1[c]) / h0;
            let after = (keys[k + 1].1[c] - keys[k].1[c]) / h1;
            if before * after > 0.0 {
                let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
                *slope = (w0 + w1) / (w0 / before + w1 / after);
            }
        }
    }
    out
}

/// Numbers that change from key to key in one way, as straight pieces. `least` is how many
/// pieces the stretch after a key needs at least.
pub(super) fn eased(
    cx: &Ctx,
    field: &str,
    keys: Keys,
    way: Ease,
    least: impl Fn(usize) -> i64,
) -> Result<Keys, ErrorInfo> {
    if !curved(way) || keys.len() < 2 {
        return Ok(keys);
    }
    let slopes = (way == Ease::Smooth).then(|| slopes(&keys));
    let mut out: Keys = Vec::new();
    for (k, pair) in keys.windows(2).enumerate() {
        let ((t0, a), (t1, b)) = (&pair[0], &pair[1]);
        out.push(pair[0].clone());
        // Where nothing changes there is nothing to ease.
        if a == b {
            continue;
        }
        let long = (t1 - t0) as f64;
        if (t1 - t0) / TICKS_PER_FRAME > (MAX_TRACK_KEYS - out.len().min(MAX_TRACK_KEYS)) as i64 {
            return Err(too_many(cx, field));
        }
        for (t, u) in between(*t0, *t1, least(k)) {
            let value = (0..a.len()).map(|c| match &slopes {
                Some(s) => {
                    let (u2, u3) = (u * u, u * u * u);
                    a[c] * (2.0 * u3 - 3.0 * u2 + 1.0)
                        + s[k][c] * long * (u3 - 2.0 * u2 + u)
                        + b[c] * (3.0 * u2 - 2.0 * u3)
                        + s[k + 1][c] * long * (u3 - u2)
                }
                None => a[c] + (b[c] - a[c]) * share(way, u),
            });
            out.push((t, value.collect()));
        }
    }
    out.extend(keys.last().cloned());
    if out.len() > MAX_TRACK_KEYS {
        return Err(too_many(cx, field));
    }
    Ok(out)
}

/// The keys `rounds` times in a row.
pub(super) fn repeated(
    cx: &Ctx,
    keys: Keys,
    rounds: Option<u32>,
    stored: Interpolation,
) -> Result<Keys, ErrorInfo> {
    let rounds = i64::from(rounds.unwrap_or(1));
    let bad = |m: &str| cx.err(ErrorCode::InvalidValue, "repeat", m);
    if rounds < 1 {
        return Err(bad(
            "repeat is how many times the keys are played, 1 or more",
        ));
    }
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
        return Ok(keys);
    };
    if rounds == 1 {
        return Ok(keys);
    }
    let long = last.0 - first.0;
    if long == 0 {
        return Err(bad("repeat needs at least two keys"));
    }
    if keys.len() as i64 * rounds > MAX_TRACK_KEYS as i64 {
        return Err(too_many(cx, "repeat"));
    }
    if last.0 + long * (rounds - 1) > MAX_FRAME * TICKS_PER_FRAME {
        return Err(bad("this goes on for too long"));
    }
    // Where a round ends elsewhere than it starts, it jumps back within a tick.
    let same =
        |a: &[f64], b: &[f64], sign: f64| a.iter().zip(b).all(|(a, b)| (a * sign - b).abs() < 1e-9);
    let joins = stored == Interpolation::Step
        || same(&first.1, &last.1, 1.0)
        || stored == Interpolation::Slerp && same(&first.1, &last.1, -1.0);
    let mut out: Keys = Vec::with_capacity(keys.len() * rounds as usize);
    for r in 0..rounds {
        for (k, (t, v)) in keys.iter().enumerate() {
            let mut t = t + long * r;
            if k + 1 == keys.len() && r + 1 < rounds {
                t -= 1;
                if joins || out.last().is_some_and(|l| l.0 >= t) {
                    continue;
                }
            }
            out.push((t, v.clone()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Ease; 7] = [
        Ease::Smooth,
        Ease::EaseIn,
        Ease::EaseOut,
        Ease::EaseInOut,
        Ease::Bounce,
        Ease::Elastic,
        Ease::Overshoot,
    ];

    #[test]
    fn curves_start_and_end_at_the_keys_without_a_jump() {
        for way in ALL {
            assert!(share(way, 0.0).abs() < 1e-9, "{way:?}");
            assert_eq!(share(way, 1.0), 1.0);
            let steps = (0..=2000).map(|i| share(way, f64::from(i) / 2000.0));
            let steps: Vec<f64> = steps.collect();
            let jump = steps.windows(2).map(|w| (w[1] - w[0]).abs());
            assert!(jump.fold(0.0, f64::max) < 0.015, "{way:?}");
            let most = steps.iter().copied().fold(0.0, f64::max);
            match way {
                Ease::Elastic => assert!((1.1..1.4).contains(&most), "{most}"),
                Ease::Overshoot => assert!((1.09..1.11).contains(&most), "{most}"),
                _ => assert!(most <= 1.0, "{way:?} {most}"),
            }
        }
    }

    #[test]
    fn a_bounce_hits_the_ground_again_and_again_lower_each_time() {
        let v: Vec<f64> = (0..=11_000)
            .map(|i| share(Ease::Bounce, f64::from(i) / 11_000.0))
            .collect();
        let tops = v.windows(3).filter(|w| w[1] > w[0] && w[1] >= w[2]).count();
        assert_eq!(tops, 3);
        let lows: Vec<f64> = v
            .windows(3)
            .filter(|w| w[1] < w[0] && w[1] <= w[2])
            .map(|w| w[1])
            .collect();
        assert_eq!(lows.len(), 3);
        assert!(lows.windows(2).all(|w| w[1] > w[0] + 0.01), "{lows:?}");
        assert!((lows[0] - 0.75).abs() < 1e-3);
    }

    #[test]
    fn one_smooth_curve_does_not_stop_between_and_stays_within_its_keys() {
        let cx = Ctx { index: 0 };
        let keys: Keys = [(0, 0.0), (10, 1.0), (20, 2.0), (40, 2.0), (50, 0.0)]
            .map(|(f, v)| (f * TICKS_PER_FRAME, vec![v]))
            .to_vec();
        let out = eased(&cx, "keys", keys, Ease::Smooth, |_| 1).unwrap();
        let at = |f: i64| {
            let i = out.iter().position(|k| k.0 == f * TICKS_PER_FRAME);
            out[i.unwrap()].1[0]
        };
        assert!(at(11) - at(9) > 0.15, "it slows down at a key between");
        assert!(at(1) < 0.04, "it starts at once");
        assert!(out.iter().all(|k| (-1e-9..=2.0 + 1e-9).contains(&k.1[0])));
        // Nothing is stored where nothing changes.
        assert!(!out
            .iter()
            .any(|k| k.0 > 20 * TICKS_PER_FRAME && k.0 < 40 * TICKS_PER_FRAME));
    }

    #[test]
    fn rounds_follow_each_other() {
        let cx = Ctx { index: 0 };
        let keys = |end: f64| vec![(0, vec![0.0]), (960, vec![1.0]), (1920, vec![end])];
        let out = repeated(&cx, keys(0.0), Some(3), Interpolation::Linear).unwrap();
        let ticks: Vec<i64> = out.iter().map(|k| k.0 / 960).collect();
        assert_eq!(ticks, [0, 1, 2, 3, 4, 5, 6]);
        // Ends at 5, starts again at 0: it jumps.
        let out = repeated(&cx, keys(5.0), Some(2), Interpolation::Linear).unwrap();
        assert_eq!(out[2], (1919, vec![5.0]));
        assert_eq!(out[3], (1920, vec![0.0]));
        assert!(repeated(&cx, keys(0.0), Some(0), Interpolation::Linear).is_err());
        assert!(repeated(&cx, keys(0.0), Some(u32::MAX), Interpolation::Linear).is_err());
    }
}
