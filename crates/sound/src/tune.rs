//! Tunes written as text, played by simple instruments.
//!
//! `"C4 E4 G4:2 - A3+C4+E4:4"`: notes with their octave (C4 is middle C), `#` and `b`, beats
//! after a colon (default 1), `-` for a rest, `+` between notes of a chord. Drums are the
//! words `kick`, `snare`, `hat`, `tom` and `clap`.

use crate::{samples, Dice, Filter, Stereo, RATE};
use std::f32::consts::TAU;

pub const INSTRUMENTS: &[&str] = &[
    "piano", "guitar", "strings", "pad", "flute", "organ", "bass", "bells",
];
const DRUMS: &[&str] = &["kick", "snare", "hat", "tom", "clap"];

/// Longest tune, in seconds.
pub const LONGEST: f64 = 600.0;

#[derive(Debug, Clone, PartialEq)]
enum What {
    /// Hz.
    Note(f32),
    Drum(&'static str),
}

/// Something that starts at a beat and lasts some.
#[derive(Debug, Clone, PartialEq)]
struct Note {
    what: What,
    at: f64,
    beats: f64,
}

/// A tune that was understood.
#[derive(Debug, Clone, PartialEq)]
pub struct Tune {
    notes: Vec<Note>,
    /// Length in beats.
    pub beats: f64,
}

/// Read a tune; the error says which word is wrong.
pub fn read(text: &str) -> Result<Tune, String> {
    let (mut notes, mut at) = (Vec::new(), 0.0);
    // Bars may be drawn.
    for word in text.split_whitespace().filter(|w| *w != "|") {
        let (what, beats) = match word.split_once(':') {
            Some((w, b)) => {
                let n: f64 = b.parse().map_err(|_| {
                    format!("'{word}': '{b}' is not a number of beats, e.g. C4:2 or C4:0.5")
                })?;
                if !(0.01..=1000.0).contains(&n) {
                    return Err(format!("'{word}': beats must be 0.01 to 1000"));
                }
                (w, n)
            }
            None => (word, 1.0),
        };
        if what != "-" {
            for one in what.split('+') {
                let what = match DRUMS.iter().find(|d| **d == one) {
                    Some(d) => What::Drum(d),
                    None => What::Note(pitch(one).ok_or_else(|| {
                        format!(
                            "'{one}' is not a note: write C4, F#3, Bb5, a chord as C4+E4+G4, a rest \
                             as -, or a drum: {}",
                            DRUMS.join(", ")
                        )
                    })?),
                };
                notes.push(Note { what, at, beats });
            }
        }
        at += beats;
    }
    if notes.is_empty() {
        return Err("there is no note in it".into());
    }
    Ok(Tune { notes, beats: at })
}

/// Hz of a note such as `C4` or `F#3`.
fn pitch(name: &str) -> Option<f32> {
    let mut c = name.chars();
    let step = match c.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = c.as_str();
    let (turn, octave) = match rest.chars().next()? {
        '#' => (1, &rest[1..]),
        'b' => (-1, &rest[1..]),
        _ => (0, rest),
    };
    let octave: i32 = octave.parse().ok().filter(|o| (0..=8).contains(o))?;
    let from_a4 = (octave - 4) * 12 + step + turn - 9;
    Some(440.0 * (from_a4 as f32 / 12.0).exp2())
}

/// Play it at `bpm` beats a minute, in a small hall. `n` samples, over and over if `again`.
pub fn play(tune: &Tune, instrument: &str, bpm: f64, n: usize, again: bool, seed: u64) -> Stereo {
    let beat = 60.0 / bpm;
    let whole = tune.beats * beat;
    let mut dry = vec![0.0f32; n];
    let mut dice = Dice::new(seed);
    let mut round = 0.0;
    loop {
        for note in &tune.notes {
            let start = samples(round + note.at * beat);
            if start >= n {
                continue;
            }
            let long = (note.beats * beat) as f32;
            let loud = dice.between(0.92, 1.0);
            let out = &mut dry[start..];
            match note.what {
                What::Note(hz) => sing(out, instrument, hz, long, loud, &mut dice),
                What::Drum(d) => drum(out, d, loud, &mut dice),
            }
        }
        round += whole;
        if !again || samples(round) >= n {
            break;
        }
    }
    hall(&dry)
}

/// Loudness of a single note.
const NOTE: f32 = 0.16;

fn sing(out: &mut [f32], instrument: &str, hz: f32, long: f32, loud: f32, d: &mut Dice) {
    // (rise, fall after the note ends) in seconds.
    let (rise, fall) = match instrument {
        "strings" => (0.12, 0.3),
        "pad" => (0.5, 0.9),
        "flute" => (0.05, 0.1),
        "organ" => (0.012, 0.06),
        "bells" => (0.001, 1.5),
        "guitar" => (0.001, 0.25),
        _ => (0.003, 0.18),
    };
    let n = samples(f64::from(long + fall)).min(out.len());
    let shape = |t: f32| {
        let up = (t / rise).min(1.0);
        let down = if t > long {
            (-(t - long) * 5.0 / fall).exp()
        } else {
            1.0
        };
        // The very end is silent.
        up * down * ((long + fall - t) / 0.01).clamp(0.0, 1.0)
    };
    let loud = loud * NOTE;
    let at = |i: usize| i as f32 / RATE as f32;
    match instrument {
        "guitar" => {
            // A plucked string: a burst of noise that goes round and loses its edge.
            let size = (RATE as f32 / hz).max(2.0);
            let len = size as usize;
            let mut soft = Filter::default();
            let mut string: Vec<f32> = (0..len).map(|_| soft.low(d.noise(), 5000.0)).collect();
            // The part of a sample that is left over keeps it in tune.
            let part = size - len as f32;
            let (mut k, mut last) = (0, 0.0);
            for (i, v) in out[..n].iter_mut().enumerate() {
                let now = string[k];
                let mean = now * (0.5 + part * 0.5) * 0.996 + last * (0.5 - part * 0.5) * 0.996;
                last = now;
                string[k] = mean;
                k = (k + 1) % len;
                *v += now * 2.6 * loud * shape(at(i));
            }
        }
        "strings" | "pad" => {
            // Several players, none quite in tune.
            let players = [-0.0045, -0.0016, 0.0019, 0.0042].map(|x: f32| (1.0 + x, d.unit()));
            let mut soft = Filter::default();
            let bright = if instrument == "pad" { 2.2 } else { 5.0 };
            for (i, v) in out[..n].iter_mut().enumerate() {
                let t = at(i);
                let sway = 0.0025 / (TAU * 5.2) * (TAU * 5.2 * t).sin();
                let saw: f32 = players
                    .iter()
                    .map(|(x, p)| ((t + sway) * hz * x + p).fract() * 2.0 - 1.0)
                    .sum();
                let open = (hz * bright).min(7000.0);
                *v += soft.low(saw * 0.4, open) * loud * shape(t);
            }
        }
        "flute" => {
            let mut air = Filter::default();
            for (i, v) in out[..n].iter_mut().enumerate() {
                let t = at(i);
                let sway = 0.004 / (TAU * 5.0) * (TAU * 5.0 * t).sin() * (t * 2.0).min(1.0);
                let x = TAU * hz * (t + sway);
                let tone = x.sin() + 0.22 * (2.0 * x).sin() + 0.07 * (3.0 * x).sin();
                let breath = air.band(d.noise(), hz * 2.0, 2.0) * 0.1;
                *v += (tone + breath) * 0.8 * loud * shape(t);
            }
        }
        "organ" => {
            for (i, v) in out[..n].iter_mut().enumerate() {
                let t = at(i);
                let pipes = [(0.5, 0.4), (1.0, 0.7), (2.0, 0.4), (3.0, 0.2), (4.0, 0.18)];
                let tone: f32 = pipes
                    .iter()
                    .map(|(r, l)| (TAU * hz * r * t).sin() * l)
                    .sum();
                *v += tone * 0.7 * loud * shape(t);
            }
        }
        "bells" => {
            for (i, v) in out[..n].iter_mut().enumerate() {
                let t = at(i);
                let glow = (-3.0 * t).exp();
                let x = TAU * hz * t;
                let tone = (x + 1.8 * glow * (3.5 * x).sin()).sin();
                *v += tone * (-1.7 * t).exp() * 1.2 * loud * shape(t);
            }
        }
        // Struck strings: high partials die first; "bass" has fewer.
        _ => {
            let most = if instrument == "bass" { 4 } else { 9 };
            for k in 1..=most {
                let r = k as f32;
                let f = hz * r * (1.0 + 0.0004 * r * r).sqrt();
                if f > 16_000.0 {
                    break;
                }
                let part = 0.9 / r.powf(1.25);
                let die = (0.7 + hz / 900.0) * (0.75 + 0.35 * r);
                for (i, v) in out[..n].iter_mut().enumerate() {
                    let t = at(i);
                    *v += (TAU * f * t).sin() * part * (-die * t).exp() * loud * shape(t);
                }
            }
        }
    }
}

fn drum(out: &mut [f32], kind: &str, loud: f32, d: &mut Dice) {
    let long = match kind {
        "hat" => 0.07,
        "kick" => 0.32,
        "tom" => 0.4,
        _ => 0.22,
    };
    let mut f = Filter::default();
    for (i, v) in out.iter_mut().take(samples(f64::from(long))).enumerate() {
        let t = i as f32 / RATE as f32;
        let die = (-6.0 * t / long).exp() * ((long - t) / 0.005).min(1.0);
        let n = d.noise();
        let tone =
            |low: f32, drop: f32| (TAU * (low * t + drop * 0.03 * (1.0 - (-t / 0.03).exp()))).sin();
        *v += loud
            * die
            * match kind {
                "kick" => tone(48.0, 110.0) * 0.5,
                "tom" => tone(105.0, 60.0) * 0.36,
                "hat" => f.high(n, 7500.0) * 0.16,
                "clap" => {
                    let again = if t < 0.03 { (t / 0.01).fract() } else { 0.0 };
                    f.band(n, 1300.0, 1.2) * 0.8 * (1.0 - again)
                }
                _ => f.high(n, 1200.0) * 0.2 + tone(185.0, 40.0) * 0.16,
            };
    }
}

/// A little echo from the walls of a small hall, another for each ear.
fn hall(dry: &[f32]) -> Stereo {
    [0, 1].map(|ear| {
        let mut wet = vec![0.0f32; dry.len()];
        for (k, ms) in [29.7, 37.1, 41.1, 43.7].into_iter().enumerate() {
            let size = samples((ms + f64::from(ear) * 0.9 + k as f64 * 0.1) / 1000.0);
            let (mut line, mut at, mut dull) = (vec![0.0f32; size], 0, 0.0f32);
            for (w, x) in wet.iter_mut().zip(dry) {
                let old = line[at];
                dull += (old - dull) * 0.45;
                line[at] = x + dull * 0.78;
                at = (at + 1) % size;
                *w += old * 0.25;
            }
        }
        for ms in [5.0, 1.7] {
            let size = samples(ms / 1000.0);
            let (mut line, mut at) = (vec![0.0f32; size], 0);
            for w in &mut wet {
                let old = line[at];
                let x = *w + old * 0.6;
                line[at] = x;
                at = (at + 1) % size;
                *w = old - x * 0.6;
            }
        }
        wet.iter()
            .zip(dry)
            .map(|(w, x)| x * 0.88 + w * 0.3)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{level_db, peak};

    /// The strongest pitch between 60 and 2000 Hz.
    fn heard(s: &[f32]) -> f32 {
        let s = &s[..samples(0.5)];
        let power = |hz: f32| {
            let (mut a, mut b) = (0.0f32, 0.0f32);
            for (i, v) in s.iter().enumerate() {
                let x = TAU * hz * i as f32 / RATE as f32;
                a += v * x.cos();
                b += v * x.sin();
            }
            a * a + b * b
        };
        let all = (0..1200).map(|i| 60.0 * (i as f32 / 240.0).exp2());
        all.map(|hz| (hz, power(hz)))
            .fold((0.0, 0.0), |m, x| if x.1 > m.1 { x } else { m })
            .0
    }

    #[test]
    fn notes_have_their_pitch_and_their_time() {
        assert!((pitch("A4").unwrap() - 440.0).abs() < 1e-3);
        assert!((pitch("C4").unwrap() - 261.63).abs() < 0.01);
        assert!((pitch("Bb3").unwrap() - pitch("a#3").unwrap()).abs() < 1e-3);
        let t = read("C4 - | E4+G4:2 kick:0.5").unwrap();
        assert_eq!(t.beats, 4.5);
        assert_eq!(
            t.notes.iter().map(|n| n.at).collect::<Vec<_>>(),
            [0.0, 2.0, 2.0, 4.0]
        );
        for (bad, word) in [
            ("C4 H2", "'H2'"),
            ("C", "'C'"),
            ("C4:x", "'C4:x'"),
            ("C4:0", "beats"),
            ("C9", "'C9'"),
            ("", "no note"),
            ("- -", "no note"),
            ("C#é", "'C#é'"),
        ] {
            let e = read(bad).unwrap_err();
            assert!(e.contains(word), "{bad}: {e}");
        }
        for i in INSTRUMENTS {
            for name in ["C3", "A4"] {
                let want = pitch(name).unwrap();
                let [l, r] = play(
                    &read(&format!("{name}:2")).unwrap(),
                    i,
                    120.0,
                    samples(2.0),
                    false,
                    1,
                );
                let got = heard(&l);
                // The organ has a pipe an octave below; a partial may be the strongest.
                let off = [0.5, 1.0, 2.0].map(|k| (got / (want * k)).log2().abs() * 12.0);
                let off = off.into_iter().fold(f32::MAX, f32::min);
                assert!(off < 0.35, "{i} {name}: {got} Hz, not {want}");
                assert!((0.03..0.4).contains(&peak(&l)), "{i}: {}", peak(&l));
                assert_ne!(l, r);
            }
        }
    }

    #[test]
    fn a_tune_can_go_round_and_round() {
        let t = read("kick hat snare hat").unwrap();
        // 4 beats at 240 a minute are a second.
        let [once, _] = play(&t, "piano", 240.0, samples(3.0), false, 1);
        let [again, _] = play(&t, "piano", 240.0, samples(3.0), true, 1);
        let late = |s: &[f32]| level_db(&[&s[samples(2.0)..]]);
        assert!(late(&once) < -60.0, "{}", late(&once));
        assert!(late(&again) > -40.0, "{}", late(&again));
    }
}
