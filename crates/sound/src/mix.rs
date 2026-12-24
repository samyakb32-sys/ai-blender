//! Putting sounds together.

use crate::{Stereo, RATE};

/// How a sound is laid into the film.
#[derive(Debug, Clone)]
pub struct Laid<'a> {
    /// Sample at which it starts.
    pub start: usize,
    pub gain: f32,
    /// -1 left to 1 right.
    pub pan: f32,
    /// Samples it takes to come up and to go.
    pub fade_in: usize,
    pub fade_out: usize,
    /// Loudness and side as they change: one (gain, pan) for each `every` samples of the film.
    pub path: Option<(&'a [(f32, f32)], f32)>,
}

/// Left and right shares of a sound at `pan`; 1 and 1 in the middle.
fn shares(pan: f32) -> [f32; 2] {
    let x = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    [x.cos(), x.sin()].map(|v| v * std::f32::consts::SQRT_2)
}

/// Add `[l, r]` (both sides may be the same sound) to `out`.
pub fn lay(out: &mut Stereo, [l, r]: [&[f32]; 2], how: &Laid) {
    let n = l.len().min(out[0].len().saturating_sub(how.start));
    let still = shares(how.pan);
    let [left, right] = out;
    for i in 0..n {
        let at = how.start + i;
        let mut gain = how.gain;
        if i < how.fade_in {
            gain *= i as f32 / how.fade_in as f32;
        }
        if l.len() - i <= how.fade_out {
            gain *= (l.len() - i) as f32 / how.fade_out as f32;
        }
        let [a, b] = match how.path {
            Some((path, every)) if !path.is_empty() => {
                let x = at as f32 / every;
                let k = (x as usize).min(path.len() - 1);
                let (p, q) = (path[k], path[(k + 1).min(path.len() - 1)]);
                let part = x - k as f32;
                // A cut to another camera is a jump.
                let part = if (p.1 - q.1).abs() > 0.5 {
                    0.0
                } else {
                    part.min(1.0)
                };
                gain *= p.0 + (q.0 - p.0) * part;
                shares(p.1 + (q.1 - p.1) * part)
            }
            _ => still,
        };
        left[at] += l[i] * gain * a;
        right[at] += r[i] * gain * b;
    }
}

/// Turn loud moments down so that nothing goes over full scale. Returns by how many dB the
/// loudest was turned down.
pub fn limit(s: &mut Stereo) -> f64 {
    const MOST: f32 = 0.89;
    let block = RATE / 1000;
    let need: Vec<f32> = s[0]
        .chunks(block)
        .zip(s[1].chunks(block))
        .map(|(a, b)| MOST / crate::peak(a).max(crate::peak(b)).max(MOST))
        .collect();
    let worst = need.iter().copied().fold(1.0, f32::min);
    if worst >= 1.0 {
        return 0.0;
    }
    // Down a little before the loud moment, and slowly back up.
    let mut gain = need.clone();
    for i in 1..gain.len() {
        gain[i] = gain[i].min(gain[i - 1] + (1.0 - gain[i - 1]) * 0.02 + 1e-4);
    }
    for i in (1..gain.len()).rev() {
        gain[i - 1] = gain[i - 1].min(gain[i] + 0.2);
    }
    for side in s.iter_mut() {
        let mut now = gain[0];
        for (k, part) in side.chunks_mut(block).enumerate() {
            // Within a block it moves to the next one's, but never above its own.
            let next = gain[(k + 1).min(gain.len() - 1)].min(gain[k]);
            let n = part.len() as f32;
            let from = now.min(gain[k]);
            for (i, v) in part.iter_mut().enumerate() {
                *v = (*v * (from + (next - from) * i as f32 / n)).clamp(-1.0, 1.0);
            }
            now = next;
        }
    }
    -20.0 * f64::from(worst).log10()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peak;

    #[test]
    fn sounds_start_where_they_are_laid_and_sit_on_their_side() {
        let one = vec![0.5f32; 100];
        let mut out: Stereo = [vec![0.0; 300], vec![0.0; 300]];
        let how = Laid {
            start: 50,
            gain: 1.0,
            pan: -1.0,
            fade_in: 10,
            fade_out: 10,
            path: None,
        };
        lay(&mut out, [&one, &one], &how);
        assert_eq!((out[0][49], out[0][150]), (0.0, 0.0));
        assert!(out[0][100] > 0.7 && out[1][100].abs() < 1e-6);
        assert!(out[0][52] < 0.2 && out[0][148] < 0.2);
        // Past the end it is cut off, and in the middle both sides are as they were.
        let mut out: Stereo = [vec![0.0; 300], vec![0.0; 300]];
        lay(
            &mut out,
            [&one, &one],
            &Laid {
                start: 250,
                pan: 0.0,
                ..how.clone()
            },
        );
        assert!((out[0][280] - 0.5).abs() < 1e-6 && (out[1][280] - 0.5).abs() < 1e-6);
        lay(&mut out, [&one, &one], &Laid { start: 5000, ..how });
    }

    #[test]
    fn a_moving_sound_follows_its_path() {
        let one = vec![0.5f32; 400];
        let mut out: Stereo = [vec![0.0; 400], vec![0.0; 400]];
        let path = [(1.0, 0.0), (1.0, 0.0), (0.0, 0.0), (0.0, 0.0)];
        let how = Laid {
            start: 0,
            gain: 1.0,
            pan: 0.0,
            fade_in: 0,
            fade_out: 0,
            path: Some((&path, 100.0)),
        };
        lay(&mut out, [&one, &one], &how);
        let at = |i: usize| out[0][i];
        assert!((at(50) - 0.5).abs() < 1e-5 && (at(150) - 0.25).abs() < 0.01 && at(300) == 0.0);
    }

    #[test]
    fn loud_moments_are_turned_down_and_quiet_ones_left_alone() {
        let tone = |i: usize| (i as f32 * 0.05).sin();
        let mut s: Stereo = [0, 1].map(|_| (0..96_000).map(|i| tone(i) * 0.3).collect());
        let was = s[0][90_000];
        assert_eq!(limit(&mut s), 0.0);
        for side in &mut s {
            side[40_000..41_000].iter_mut().for_each(|v| *v *= 10.0);
        }
        let by = limit(&mut s);
        assert!((by - 10.5).abs() < 0.3, "{by}");
        assert!(peak(&s[0]) <= 0.9, "{}", peak(&s[0]));
        assert!((s[0][90_000] - was).abs() < 0.01);
    }
}
