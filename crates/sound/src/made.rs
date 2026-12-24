//! Noises made from scratch out of filtered noise and dying tones. Good enough to tell what
//! happens; a recording sounds better.

use crate::{peak, samples, Dice, Filter, Stereo, RATE};
use std::f32::consts::TAU;

/// Sounds that happen once.
pub const ONCE: &[&str] = &[
    "step", "thud", "knock", "clang", "glass", "crash", "pop", "click", "beep", "bell", "whoosh",
    "splash", "boom",
];
/// Sounds that go on for as long as asked.
pub const LASTING: &[&str] = &["wind", "rain", "fire", "water", "engine", "night", "birds"];

/// Seconds, at a pace: how far a sample is from the start.
fn time(i: usize) -> f32 {
    i as f32 / RATE as f32
}

/// Dies away to a thousandth in `seconds`.
fn dying(t: f32, seconds: f32) -> f32 {
    (-6.9 * t / seconds).exp()
}

/// Tones that die away one by one: (Hz, loudness, seconds).
fn ring(out: &mut [f32], tones: &[(f32, f32, f32)]) {
    for &(hz, loud, seconds) in tones {
        for (i, v) in out.iter_mut().enumerate() {
            let t = time(i);
            *v += (TAU * hz * t).sin() * loud * dying(t, seconds);
        }
    }
}

/// Noise between two pitches that dies away, from `start` seconds.
#[allow(clippy::too_many_arguments)]
fn puff(out: &mut [f32], d: &mut Dice, start: f32, hz: f32, q: f32, loud: f32, seconds: f32) {
    let mut f = Filter::default();
    let from = samples(f64::from(start)).min(out.len());
    let most = samples(f64::from(seconds) * 1.2);
    for (i, v) in out[from..].iter_mut().take(most).enumerate() {
        let t = time(i);
        let rise = (t / 0.001).min(1.0);
        *v += f.band(d.noise(), hz, q) * loud * rise * dying(t, seconds);
    }
}

/// A sound that happens once, its loudest sample at 0.5. `seed` varies it a little.
pub fn once(kind: &str, seed: u64) -> Option<Vec<f32>> {
    let mut d = Dice::new(seed);
    let vary = d.between(0.92, 1.09);
    let blank = |seconds: f64| vec![0.0f32; samples(seconds)];
    let mut out;
    match kind {
        // Heel, then sole.
        "step" => {
            out = blank(0.35);
            let sole = d.between(0.055, 0.075);
            ring(
                &mut out,
                &[(88.0 * vary, 0.55, 0.09), (150.0 * vary, 0.3, 0.05)],
            );
            puff(&mut out, &mut d, 0.0, 420.0 * vary, 0.8, 1.6, 0.07);
            puff(&mut out, &mut d, sole, 900.0 * vary, 0.7, 0.8, 0.09);
            puff(&mut out, &mut d, sole, 3200.0 * vary, 0.6, 0.22, 0.12);
        }
        "thud" => {
            out = blank(0.6);
            for (i, v) in out.iter_mut().enumerate() {
                let t = time(i);
                let hz = (52.0 + 70.0 * dying(t, 0.12)) * vary;
                *v += (TAU * hz * t).sin() * dying(t, 0.38);
            }
            puff(&mut out, &mut d, 0.0, 260.0 * vary, 0.7, 1.4, 0.11);
        }
        // Wood on wood.
        "knock" => {
            out = blank(0.3);
            let f = 330.0 * vary;
            ring(
                &mut out,
                &[
                    (f, 0.7, 0.11),
                    (f * 2.31, 0.45, 0.07),
                    (f * 3.9, 0.22, 0.045),
                ],
            );
            puff(&mut out, &mut d, 0.0, 1500.0 * vary, 0.8, 0.8, 0.025);
        }
        // Metal: tones that do not belong together.
        "clang" => {
            out = blank(1.8);
            let f = 370.0 * vary;
            let tones = [1.0, 1.51, 2.32, 2.97, 4.13, 5.43, 6.79, 8.21];
            let tones: Vec<_> = tones
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    (
                        f * r,
                        0.5 / (1.0 + i as f32 * 0.35),
                        1.7 / (1.0 + i as f32 * 0.3),
                    )
                })
                .collect();
            ring(&mut out, &tones);
            puff(&mut out, &mut d, 0.0, 4200.0, 0.7, 0.6, 0.03);
        }
        // A burst, then shards that tinkle down.
        "glass" => {
            out = blank(1.5);
            puff(&mut out, &mut d, 0.0, 5200.0, 0.5, 1.6, 0.16);
            for k in 0..38 {
                let at = if k < 9 {
                    d.unit() * 0.04
                } else {
                    d.unit().powf(1.6) * 1.0
                };
                let (hz, long) = (d.between(2300.0, 8200.0), d.between(0.05, 0.3));
                let loud = d.between(0.06, 0.3) * (1.0 - at * 0.7);
                let from = samples(f64::from(at));
                ring(
                    &mut out[from..],
                    &[(hz, loud, long), (hz * 1.52, loud * 0.4, long * 0.6)],
                );
            }
        }
        // Stone, bricks, planks: many knocks in a rumble.
        "crash" => {
            out = blank(2.0);
            puff(&mut out, &mut d, 0.0, 170.0 * vary, 0.6, 2.2, 1.0);
            puff(&mut out, &mut d, 0.0, 1100.0 * vary, 0.5, 1.0, 0.35);
            for _ in 0..46 {
                let at = d.unit().powf(1.8) * 1.4;
                let (hz, long) = (d.between(160.0, 1500.0), d.between(0.03, 0.12));
                let loud = d.between(0.2, 1.1) * (1.0 - at * 0.55);
                puff(&mut out, &mut d, at, hz, 2.2, loud, long);
            }
        }
        "pop" => {
            out = blank(0.14);
            for (i, v) in out.iter_mut().enumerate() {
                let t = time(i);
                *v += (TAU * (380.0 * t + 3300.0 * t * t) * vary).sin() * dying(t, 0.09);
            }
        }
        "click" => {
            out = blank(0.05);
            puff(&mut out, &mut d, 0.0, 3400.0 * vary, 1.2, 1.0, 0.012);
            ring(&mut out, &[(1900.0 * vary, 0.4, 0.012)]);
        }
        "beep" => {
            out = blank(0.22);
            let n = out.len();
            for (i, v) in out.iter_mut().enumerate() {
                let edge = (i.min(n - i) as f32 / 240.0).min(1.0);
                *v = (TAU * 1000.0 * time(i)).sin() * edge;
            }
        }
        "bell" => {
            out = blank(4.0);
            let f = 520.0;
            let tones = [
                (0.5, 0.35, 4.0),
                (1.0, 0.6, 3.4),
                (1.19, 0.35, 2.6),
                (1.5, 0.25, 2.2),
                (2.0, 0.45, 1.9),
                (2.74, 0.22, 1.1),
                (4.1, 0.12, 0.6),
            ];
            ring(&mut out, &tones.map(|(r, l, s)| (f * r, l, s)));
        }
        // Something rushes past.
        "whoosh" => {
            out = blank(0.8);
            let mut f = Filter::default();
            for (i, v) in out.iter_mut().enumerate() {
                let x = time(i) / 0.8;
                let swell = (std::f32::consts::PI * x.powf(0.8)).sin().max(0.0).powi(2);
                let hz = (300.0 + 1500.0 * swell) * vary;
                *v = f.band(d.noise(), hz, 1.4) * swell;
            }
        }
        "splash" => {
            out = blank(1.4);
            puff(&mut out, &mut d, 0.0, 900.0 * vary, 0.5, 1.5, 0.5);
            puff(&mut out, &mut d, 0.03, 3600.0 * vary, 0.5, 0.9, 0.8);
            for _ in 0..40 {
                let at = 0.08 + d.unit().powf(1.3) * 1.0;
                drop_of_water(&mut out, &mut d, at, 0.22 * (1.2 - at));
            }
        }
        // An explosion, with its rumble.
        "boom" => {
            out = blank(3.2);
            let (mut deep, mut mid) = (Filter::default(), Filter::default());
            for (i, v) in out.iter_mut().enumerate() {
                let t = time(i);
                let n = d.noise();
                let hz = 60.0 + 1400.0 * dying(t, 0.5);
                *v = deep.low(n, hz) * 2.6 * dying(t, 2.6)
                    + mid.band(n, 1800.0, 0.5) * 0.8 * dying(t, 0.15)
                    + (TAU * (34.0 * t + 6.0 * (1.0 - dying(t, 0.6)))).sin() * 0.9 * dying(t, 1.3);
                *v = (*v * 1.3).tanh();
            }
        }
        _ => return None,
    }
    // No click at the end.
    let n = out.len();
    for (i, v) in out[n - 240..].iter_mut().enumerate() {
        *v *= 1.0 - i as f32 / 240.0;
    }
    let loud = peak(&out).max(1e-6);
    out.iter_mut().for_each(|v| *v *= 0.5 / loud);
    Some(out)
}

/// A bubble's "plip".
fn drop_of_water(out: &mut [f32], d: &mut Dice, at: f32, loud: f32) {
    let (hz, long) = (d.between(500.0, 2300.0), d.between(0.03, 0.09));
    let from = samples(f64::from(at.max(0.0))).min(out.len());
    for (i, v) in out[from..]
        .iter_mut()
        .take(samples(f64::from(long)))
        .enumerate()
    {
        let t = time(i);
        *v += (TAU * (hz * t + hz * 2.2 * t * t)).sin() * loud.max(0.0) * dying(t, long);
    }
}

/// How loud a lasting sound is on the whole (root of the mean square).
const LASTING_LEVEL: f64 = 0.07;

/// A sound that goes on for `n` samples; left and right differ, as they do outdoors.
pub fn lasting(kind: &str, n: usize, seed: u64) -> Option<Stereo> {
    if !LASTING.contains(&kind) {
        return None;
    }
    let mut both: Stereo = [0, 1].map(|ear| one_ear(kind, n, seed, ear));
    // Loud and quiet spells stay, but the whole is as loud as the others.
    let sum: f64 = both.iter().flatten().map(|v| f64::from(*v).powi(2)).sum();
    let level = (sum / (2 * n.max(1)) as f64).sqrt().max(1e-9);
    let gain = (LASTING_LEVEL / level) as f32;
    for v in both.iter_mut().flatten() {
        *v = (*v * gain).clamp(-0.7, 0.7);
    }
    Some(both)
}

fn one_ear(kind: &str, n: usize, seed: u64, ear: u64) -> Vec<f32> {
    // `d` differs from ear to ear; `same` is what both hear.
    let mut d = Dice::new(seed * 2 + ear + 1);
    let mut same = Dice::new(seed + 7_000);
    let mut out = vec![0.0f32; n];
    let seconds = n as f32 / RATE as f32;
    let (mut f, mut g) = (Filter::default(), Filter::default());
    match kind {
        "wind" => {
            let turn = [0.0; 3].map(|_: f32| same.between(0.0, TAU));
            for (i, v) in out.iter_mut().enumerate() {
                let t = time(i);
                let gust = 0.55
                    + 0.25 * (t * 0.71 + turn[0]).sin()
                    + 0.15 * (t * 1.63 + turn[1]).sin()
                    + 0.05 * (t * 3.9 + turn[2]).sin();
                let x = d.noise();
                *v = f.band(x, 220.0 + 520.0 * gust, 1.8) * gust * gust
                    + g.low(x, 160.0) * 0.5 * gust;
            }
        }
        "rain" => {
            for v in &mut out {
                let x = d.noise();
                *v = f.high(x, 1500.0) * 0.35 + g.low(x, 700.0) * 0.12;
            }
            for _ in 0..(seconds * 90.0) as usize {
                let at = d.unit() * seconds;
                let (hz, loud) = (d.between(1800.0, 7000.0), d.unit().powi(3) * 1.6);
                puff(&mut out, &mut d, at, hz, 1.5, loud, 0.012);
            }
        }
        "fire" => {
            let turn = same.between(0.0, TAU);
            for (i, v) in out.iter_mut().enumerate() {
                let t = time(i);
                let roar = 0.7 + 0.2 * (t * 5.3 + turn).sin() + 0.1 * (t * 11.7).sin();
                *v = f.low(d.noise(), 340.0) * roar;
            }
            // Crackles come in bunches, from one place.
            let mut at = 0.0;
            while at < seconds {
                at += same.unit().powi(2) * 0.28;
                let (hz, loud) = (
                    same.between(1200.0, 5200.0),
                    same.unit().powi(4) * 3.0 + 0.1,
                );
                let side = same.between(0.5, 1.0) * if ear == 0 { 1.0 } else { 0.9 };
                puff(&mut out, &mut d, at, hz, 0.9, loud * side, 0.018);
            }
        }
        "water" => {
            for v in &mut out {
                let x = d.noise();
                *v = f.band(x, 700.0, 0.6) * 0.22 + g.high(x, 3000.0) * 0.035;
            }
            for _ in 0..(seconds * 45.0) as usize {
                let (at, loud) = (d.unit() * seconds, d.between(0.03, 0.2));
                drop_of_water(&mut out, &mut d, at, loud);
            }
        }
        "engine" => {
            let mut phase = 0.0f32;
            for (i, v) in out.iter_mut().enumerate() {
                let hz = 46.0 + 1.5 * (time(i) * 1.9).sin();
                phase = (phase + hz / RATE as f32).fract();
                let fire = (1.0 - phase).powi(5) * 2.0 - 0.35;
                let half = (TAU * phase * 0.5).sin() * 0.4;
                *v = f.low(fire + half + d.noise() * 0.25, 420.0) + g.band(fire, 900.0, 2.0) * 0.1;
            }
        }
        // Crickets over a quiet hum.
        "night" => {
            for v in &mut out {
                *v = f.low(d.noise(), 300.0) * 0.12;
            }
            for k in 0..3 {
                let hz = same.between(3900.0, 5100.0);
                let (every, off) = (same.between(0.55, 0.95), same.unit());
                let side = [0.9, 0.35][usize::from((k + ear) % 2 == 1)];
                for (i, v) in out.iter_mut().enumerate() {
                    let t = time(i);
                    let x = ((t / every + off).fract() * every / 0.045).min(5.0);
                    let chirp = if x < 4.0 {
                        (x.fract() * TAU * 0.5).sin().powi(2)
                    } else {
                        0.0
                    };
                    *v += (TAU * hz * t).sin() * chirp * 0.07 * side;
                }
            }
        }
        // Birds that answer each other, over a breath of air.
        _ => {
            for v in &mut out {
                *v = f.low(d.noise(), 500.0) * 0.07;
            }
            let mut at = same.unit() * 0.6;
            while at < seconds {
                let (hz, notes) = (
                    same.between(2300.0, 4600.0),
                    2 + (same.unit() * 5.0) as usize,
                );
                let (bend, wave) = (same.between(-0.35, 0.45), same.between(12.0, 40.0));
                let pan = same.unit();
                let side = if ear == 0 {
                    1.0 - pan * 0.7
                } else {
                    0.3 + pan * 0.7
                };
                let loud = same.between(0.15, 0.6) * side;
                for k in 0..notes {
                    let long = 0.07 + 0.05 * same.unit();
                    let from = samples(f64::from(at + k as f32 * 0.13)).min(n);
                    let mut phase = 0.0;
                    for (i, v) in out[from..]
                        .iter_mut()
                        .take(samples(f64::from(long)))
                        .enumerate()
                    {
                        let x = time(i) / long;
                        let now = hz * (1.0 + bend * x + 0.05 * (TAU * wave * time(i)).sin());
                        phase += now / RATE as f32;
                        *v += (TAU * phase).sin() * (std::f32::consts::PI * x).sin().powi(2) * loud;
                    }
                }
                at += notes as f32 * 0.13 + 0.2 + same.unit() * 1.5;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level_db;

    #[test]
    fn every_noise_is_heard_ends_in_silence_and_repeats_itself_for_the_same_seed() {
        for kind in ONCE {
            let a = once(kind, 3).unwrap();
            assert!((peak(&a) - 0.5).abs() < 1e-3, "{kind}: {}", peak(&a));
            assert!(a.iter().all(|v| v.is_finite()), "{kind}");
            assert!(a[a.len() - 2].abs() < 0.01, "{kind} is cut off");
            assert_eq!(a, once(kind, 3).unwrap());
        }
        assert_ne!(once("step", 1), once("step", 2));
        for kind in LASTING {
            let [l, r] = lasting(kind, samples(4.0), 1).unwrap();
            assert_eq!(l.len(), samples(4.0));
            let db = level_db(&[&l, &r]);
            assert!((-26.0..-21.0).contains(&db), "{kind}: {db}");
            assert_ne!(l, r, "{kind} is flat");
            // It goes on to the end.
            let end = level_db(&[&l[samples(2.0)..]]);
            assert!(end > -40.0, "{kind} dies: {end}");
        }
        assert!(once("moo", 0).is_none() && lasting("moo", 10, 0).is_none());
        assert_eq!(lasting("rain", 0, 0).unwrap()[0].len(), 0);
    }
}
