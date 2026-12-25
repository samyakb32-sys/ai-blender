//! Speech: which sounds a text is made of and how long each lasts, where they are in a
//! recording, what the lips do meanwhile, and a simple voice.

use crate::{spell, Dice, RATE};
use std::f64::consts::{PI, TAU};

/// Longest speech, in seconds.
pub const LONGEST: f64 = 120.0;
/// Moments a second at which a recording is listened to.
pub const EARS: f64 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Vowel,
    /// Between vowel and consonant: r, l, w, y.
    Glide,
    Nasal,
    Hiss,
    Stop,
    Pause,
}

/// What a sound is like.
#[derive(Debug)]
struct Sound {
    name: &'static str,
    kind: Kind,
    voiced: bool,
    seconds: f64,
    /// The three lowest tones of the mouth, in Hz.
    tones: [f64; 3],
    /// Pitch of its noise in Hz, and how loud that is.
    noise: (f64, f64),
    /// Of the lips: open, round, pressed together, wide.
    lips: [f64; 4],
}

const fn s(
    name: &'static str,
    kind: Kind,
    voiced: bool,
    seconds: f64,
    tones: [f64; 3],
    noise: (f64, f64),
    lips: [f64; 4],
) -> Sound {
    Sound {
        name,
        kind,
        voiced,
        seconds,
        tones,
        noise,
        lips,
    }
}

use Kind::{Glide, Hiss, Nasal, Pause, Stop, Vowel};
#[rustfmt::skip]
const SOUNDS: [Sound; 34] = [
    s("AA", Vowel, true, 0.15, [730.0, 1090.0, 2440.0], (0.0, 0.0), [0.80, 0.00, 0.0, 0.00]),
    s("AE", Vowel, true, 0.15, [660.0, 1720.0, 2410.0], (0.0, 0.0), [0.65, 0.00, 0.0, 0.25]),
    s("AH", Vowel, true, 0.09, [620.0, 1190.0, 2390.0], (0.0, 0.0), [0.42, 0.00, 0.0, 0.05]),
    s("AO", Vowel, true, 0.14, [570.0, 840.0, 2410.0], (0.0, 0.0), [0.55, 0.45, 0.0, 0.00]),
    s("EH", Vowel, true, 0.11, [530.0, 1840.0, 2480.0], (0.0, 0.0), [0.48, 0.00, 0.0, 0.25]),
    s("ER", Vowel, true, 0.14, [490.0, 1350.0, 1690.0], (0.0, 0.0), [0.28, 0.35, 0.0, 0.00]),
    s("IH", Vowel, true, 0.08, [390.0, 1990.0, 2550.0], (0.0, 0.0), [0.30, 0.00, 0.0, 0.30]),
    s("IY", Vowel, true, 0.13, [270.0, 2290.0, 3010.0], (0.0, 0.0), [0.18, 0.00, 0.0, 0.55]),
    s("OH", Vowel, true, 0.10, [480.0, 900.0, 2400.0], (0.0, 0.0), [0.42, 0.65, 0.0, 0.00]),
    s("UH", Vowel, true, 0.08, [440.0, 1020.0, 2240.0], (0.0, 0.0), [0.25, 0.45, 0.0, 0.00]),
    s("UW", Vowel, true, 0.13, [300.0, 870.0, 2240.0], (0.0, 0.0), [0.14, 0.90, 0.0, 0.00]),
    s("R", Glide, true, 0.07, [330.0, 1180.0, 1580.0], (0.0, 0.0), [0.18, 0.40, 0.0, 0.00]),
    s("L", Glide, true, 0.06, [360.0, 1300.0, 2700.0], (0.0, 0.0), [0.25, 0.00, 0.0, 0.10]),
    s("W", Glide, true, 0.07, [300.0, 650.0, 2200.0], (0.0, 0.0), [0.08, 0.95, 0.0, 0.00]),
    s("Y", Glide, true, 0.06, [270.0, 2200.0, 3000.0], (0.0, 0.0), [0.15, 0.00, 0.0, 0.40]),
    s("M", Nasal, true, 0.08, [250.0, 1000.0, 2200.0], (0.0, 0.0), [0.00, 0.00, 1.0, 0.00]),
    s("N", Nasal, true, 0.07, [250.0, 1600.0, 2500.0], (0.0, 0.0), [0.15, 0.00, 0.0, 0.10]),
    s("NG", Nasal, true, 0.08, [250.0, 2100.0, 2600.0], (0.0, 0.0), [0.22, 0.00, 0.0, 0.05]),
    s("B", Stop, true, 0.08, [220.0, 900.0, 2300.0], (900.0, 0.25), [0.00, 0.00, 1.0, 0.00]),
    s("D", Stop, true, 0.07, [220.0, 1700.0, 2600.0], (3800.0, 0.30), [0.15, 0.00, 0.0, 0.10]),
    s("G", Stop, true, 0.08, [220.0, 1900.0, 2400.0], (1900.0, 0.35), [0.22, 0.00, 0.0, 0.00]),
    s("P", Stop, false, 0.10, [300.0, 900.0, 2300.0], (900.0, 0.40), [0.00, 0.00, 1.0, 0.00]),
    s("T", Stop, false, 0.09, [300.0, 1700.0, 2600.0], (4200.0, 0.55), [0.14, 0.00, 0.0, 0.12]),
    s("K", Stop, false, 0.10, [300.0, 1900.0, 2400.0], (1900.0, 0.50), [0.22, 0.00, 0.0, 0.00]),
    s("F", Hiss, false, 0.10, [340.0, 1100.0, 2100.0], (6500.0, 0.16), [0.08, 0.00, 0.4, 0.00]),
    s("V", Hiss, true, 0.07, [230.0, 1100.0, 2100.0], (6000.0, 0.10), [0.08, 0.00, 0.4, 0.00]),
    s("TH", Hiss, false, 0.10, [320.0, 1300.0, 2550.0], (6000.0, 0.14), [0.18, 0.00, 0.0, 0.05]),
    s("DH", Hiss, true, 0.05, [270.0, 1300.0, 2550.0], (5000.0, 0.08), [0.18, 0.00, 0.0, 0.05]),
    s("S", Hiss, false, 0.11, [320.0, 1500.0, 2550.0], (5800.0, 0.50), [0.10, 0.00, 0.0, 0.28]),
    s("Z", Hiss, true, 0.08, [240.0, 1500.0, 2550.0], (5600.0, 0.30), [0.10, 0.00, 0.0, 0.28]),
    s("SH", Hiss, false, 0.11, [300.0, 1700.0, 2500.0], (2900.0, 0.50), [0.12, 0.55, 0.0, 0.00]),
    s("ZH", Hiss, true, 0.08, [260.0, 1700.0, 2500.0], (2800.0, 0.30), [0.12, 0.55, 0.0, 0.00]),
    s("HH", Hiss, false, 0.06, [500.0, 1500.0, 2500.0], (1500.0, 0.12), [0.30, 0.00, 0.0, 0.00]),
    s("-", Pause, false, 0.0, [500.0, 1500.0, 2500.0], (0.0, 0.0), [0.00, 0.00, 0.0, 0.00]),
];

fn sound(name: &str) -> usize {
    let at = SOUNDS.iter().position(|s| s.name == name);
    at.unwrap_or(SOUNDS.len() - 1)
}

/// One sound of a text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Phone {
    sound: usize,
    seconds: f64,
    /// The word it belongs to; a pause, to the word before.
    word: usize,
    /// The vowel that is said loudest in its word.
    stress: bool,
}

/// A text as it is spoken.
#[derive(Debug, Clone, Default)]
pub struct Speech {
    phones: Vec<Phone>,
    pub words: Vec<String>,
    /// For each word, whether a question or an exclamation ends with its sentence.
    lively: Vec<Option<char>>,
    /// Words whose letters are not known.
    pub unread: Vec<String>,
}

/// A sound at its place in time, in seconds.
#[derive(Debug, Clone, Copy)]
pub struct Said {
    phone: Phone,
    pub from: f64,
    pub to: f64,
}

/// What the lips do, each 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Lips {
    pub open: f64,
    pub round: f64,
    pub press: f64,
    pub wide: f64,
}

/// Read a text.
pub fn read(text: &str) -> Speech {
    let mut out = Speech::default();
    let ends = |c: char| ".!?…।\n".contains(c);
    let rests = |c: char| ",;:—–()".contains(c);
    // Points and commas inside numbers are no pauses.
    let mut pieces: Vec<String> = Vec::new();
    let all: Vec<char> = text.chars().collect();
    let mut open = false;
    for (i, c) in all.iter().enumerate() {
        let digit = |k: Option<&char>| k.is_some_and(char::is_ascii_digit);
        let inside = matches!(c, '.' | ',')
            && digit(i.checked_sub(1).and_then(|k| all.get(k)))
            && digit(all.get(i + 1));
        let mark = matches!(c, '\u{900}'..='\u{963}' | '\'' | '’');
        if inside || c.is_alphanumeric() || mark {
            if !open {
                pieces.push(String::new());
            }
            open = true;
            if let Some(p) = pieces.last_mut() {
                p.push(*c);
            }
        } else {
            open = false;
            let sign = match c {
                '%' => "percent",
                '&' => "and",
                '+' => "plus",
                '=' => "equals",
                c if ends(*c) || rests(*c) => {
                    pieces.push(c.to_string());
                    continue;
                }
                _ => continue,
            };
            pieces.push(sign.to_owned());
        }
    }
    let mut waiting = 0;
    for p in pieces {
        let first = p.chars().next().unwrap_or(' ');
        if ends(first) || rests(first) {
            let seconds = if ends(first) { 0.42 } else { 0.2 };
            let Some(last) = out.phones.last_mut() else {
                continue;
            };
            if last.sound == sound("-") {
                last.seconds = last.seconds.max(seconds);
            } else {
                let word = last.word;
                out.phones.push(Phone {
                    sound: sound("-"),
                    seconds,
                    word,
                    stress: false,
                });
            }
            if ends(first) {
                let mark = "!?".contains(first).then_some(first);
                out.lively[waiting..].fill(mark);
                waiting = out.words.len();
            }
            continue;
        }
        let said = spell::word(&p);
        if said.is_empty() {
            out.unread.push(p);
            continue;
        }
        let word = out.words.len();
        out.words.push(p);
        out.lively.push(None);
        let mut stressed = false;
        // Not the first of "again", but the first that is not a mere "uh".
        let weak = said
            .iter()
            .filter(|s| spell::is_vowel(s))
            .all(|s| *s == "AH");
        for name in said {
            let parts: &[(&str, f64)] = match name {
                "AY" => &[("AA", 0.7), ("IH", 0.8)],
                "AW" => &[("AA", 0.7), ("UH", 0.8)],
                "EY" => &[("EH", 0.8), ("IY", 0.5)],
                "OW" => &[("OH", 0.8), ("UH", 0.6)],
                "OY" => &[("AO", 0.7), ("IH", 0.8)],
                "CH" => &[("T", 0.5), ("SH", 0.7)],
                "JH" => &[("D", 0.6), ("ZH", 0.7)],
                name => &[(name, 1.0)],
            };
            let stress = !stressed && spell::is_vowel(name) && (weak || name != "AH");
            stressed |= stress;
            for (name, share) in parts {
                let sound = sound(name);
                let longer = if stress { 1.2 } else { 1.0 };
                out.phones.push(Phone {
                    sound,
                    seconds: SOUNDS[sound].seconds * share * longer,
                    word,
                    stress,
                });
            }
        }
    }
    // The last vowel before a pause is drawn out; the text does not end in one.
    let pause = sound("-");
    let last = out.phones.last().is_some_and(|p| p.sound == pause);
    if last {
        out.phones.pop();
    }
    for i in 0..out.phones.len() {
        let next = out.phones.get(i + 1..).unwrap_or_default();
        let near = next.iter().take(3).any(|p| p.sound == pause) || next.len() < 3;
        if near && SOUNDS[out.phones[i].sound].kind == Vowel {
            out.phones[i].seconds *= 1.3;
        }
    }
    out
}

impl Speech {
    pub fn is_empty(&self) -> bool {
        self.phones.is_empty()
    }

    /// Seconds it takes at an easy pace.
    pub fn seconds(&self) -> f64 {
        self.phones.iter().map(|p| p.seconds).sum()
    }

    /// Every sound after the other, all of it in `seconds`.
    pub fn paced(&self, seconds: Option<f64>) -> Vec<Said> {
        let pace = seconds.map_or(1.0, |s| s / self.seconds().max(1e-9));
        let mut at = 0.0;
        let place = |p: &Phone| {
            let from = at;
            at += p.seconds * pace;
            Said {
                phone: *p,
                from,
                to: at,
            }
        };
        self.phones.iter().map(place).collect()
    }

    /// Where in a recording each sound is.
    ///
    /// The cheapest way through the recording: each moment belongs to the same sound as the one
    /// before, or to the next, and costs what the two differ in.
    pub fn aligned(&self, heard: &[Heard]) -> Vec<Said> {
        let pause = sound("-");
        // Between words it may be silent or not.
        let mut states: Vec<(Phone, bool)> = Vec::new();
        for (i, p) in self.phones.iter().enumerate() {
            let before = i.checked_sub(1).map(|k| &self.phones[k]);
            let quiet = Phone {
                sound: pause,
                seconds: 0.0,
                stress: false,
                ..*p
            };
            let new = before.is_none_or(|b| b.word != p.word && b.sound != pause);
            if new && p.sound != pause {
                states.push((quiet, true));
            }
            states.push((*p, p.sound == pause));
        }
        if let Some(p) = self.phones.last() {
            let quiet = Phone {
                sound: pause,
                seconds: 0.0,
                stress: false,
                ..*p
            };
            states.push((quiet, true));
        }
        let (n, m) = (states.len(), heard.len());
        if n == 0 || m == 0 {
            return Vec::new();
        }
        // How far along the text should be, by how much has been said so far.
        let loud = |h: &Heard| if h.loud > 0.25 { 1.0 } else { 0.0 };
        let all: f64 = heard.iter().map(loud).sum::<f64>().max(1.0);
        let whole = self.phones.iter().filter(|p| p.sound != pause);
        let whole: f64 = whole.map(|p| p.seconds).sum::<f64>().max(1e-9);
        let mut far = Vec::with_capacity(n);
        let mut sum = 0.0;
        for (p, _) in &states {
            far.push(sum / whole);
            if p.sound != pause {
                sum += p.seconds;
            }
        }
        let mut cost = vec![f64::INFINITY; n];
        // From which state each was reached: 0 itself, 1 the one before, 2 the one before that.
        let mut from = vec![0u8; n * m];
        let mut said = 0.0;
        for (t, h) in heard.iter().enumerate() {
            said += loud(h);
            let mut next = vec![f64::INFINITY; n];
            for j in 0..n {
                let mut best = (cost[j], 0u8);
                if t == 0 {
                    best.0 = match j {
                        0 => 0.0,
                        1 if states[0].1 => 0.0,
                        _ => f64::INFINITY,
                    };
                } else {
                    // Sounds do not begin and end at once.
                    let step = 0.4;
                    if j > 0 && cost[j - 1] + step < best.0 {
                        best = (cost[j - 1] + step, 1);
                    }
                    if j > 1 && states[j - 1].1 && cost[j - 2] + step < best.0 {
                        best = (cost[j - 2] + step, 2);
                    }
                }
                if best.0.is_finite() {
                    let off = said / all - far[j];
                    next[j] = best.0 + h.unlike(&SOUNDS[states[j].0.sound]) + 6.0 * off * off;
                    from[t * n + j] = best.1;
                }
            }
            cost = next;
        }
        // Too short a recording for all the sounds: spread them evenly.
        let end = if cost[n - 1] <= cost[n.saturating_sub(2)] || !states[n - 1].1 {
            n - 1
        } else {
            n - 2
        };
        if !cost[end].is_finite() {
            return self.paced(Some(m as f64 / EARS));
        }
        let mut spans = vec![(usize::MAX, 0); n];
        let mut j = end;
        for t in (0..m).rev() {
            spans[j].0 = t;
            spans[j].1 = spans[j].1.max(t + 1);
            j -= from[t * n + j] as usize;
        }
        let spans = states.iter().zip(spans);
        let heard = spans.filter(|(_, s)| s.0 != usize::MAX);
        heard
            .map(|((p, _), s)| Said {
                phone: *p,
                from: s.0 as f64 / EARS,
                to: s.1 as f64 / EARS,
            })
            .collect()
    }

    /// Words with the seconds in which they are said, and whether a `?` or `!` follows.
    pub fn spans(&self, said: &[Said]) -> Vec<(String, f64, f64, Option<char>)> {
        let pause = sound("-");
        let one = |(k, w): (usize, &String)| {
            let mut own = said
                .iter()
                .filter(|s| s.phone.word == k && s.phone.sound != pause);
            let first = own.next()?;
            let last = own.next_back().unwrap_or(first);
            Some((w.clone(), first.from, last.to, self.lively[k]))
        };
        self.words.iter().enumerate().filter_map(one).collect()
    }
}

/// The middle of each stressed vowel, in seconds.
pub fn beats(said: &[Said]) -> Vec<f64> {
    let hit = said.iter().filter(|s| s.phone.stress);
    let mut out: Vec<f64> = Vec::new();
    for s in hit {
        let at = (s.from + s.to) / 2.0;
        // The two halves of "ay" are one.
        if out.last().is_none_or(|b| at - b > 0.12) {
            out.push(at);
        }
    }
    out
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The lips at a moment. They are on their way before a sound is heard, and lips that must
/// touch do touch.
pub fn lips(said: &[Said], at: f64) -> Lips {
    const REACH: f64 = 0.085;
    let first = said.partition_point(|s| s.to < at - REACH);
    let near = said[first..].iter().take_while(|s| s.from < at + REACH);
    let (mut sum, mut all, mut press) = ([0.0; 3], 1e-9, 0.0f64);
    for s in near {
        let is = &SOUNDS[s.phone.sound];
        // How much of it is within reach, the nearest counting most.
        let bell = |x: f64| smooth(1.0 - (x / REACH).abs());
        let (a, b) = (s.from.max(at - REACH) - at, s.to.min(at + REACH) - at);
        let mut share = 0.0;
        for k in 0..5 {
            share += bell(a + (b - a) * (k as f64 + 0.5) / 5.0) * (b - a).max(0.0) / 5.0;
        }
        // Tongue sounds leave the lips to their neighbours.
        let counts = match is.kind {
            Vowel => 1.0,
            Pause => 1.2,
            _ if is.lips[1] > 0.3 => 1.0,
            _ => 0.45,
        };
        let w = share * counts;
        let loud = if s.phone.stress { 1.15 } else { 0.95 };
        sum[0] += w * is.lips[0] * loud;
        sum[1] += w * is.lips[1];
        sum[2] += w * is.lips[3];
        all += w;
        if is.lips[2] > 0.0 {
            let out = (s.from - at).max(at - s.to).max(0.0);
            press = press.max(is.lips[2] * smooth(1.25 - out / 0.045));
        }
    }
    let [open, round, wide] = sum.map(|v| v / all);
    Lips {
        open: (open * (1.0 - press)).clamp(0.0, 1.0),
        round: (round * (1.0 - 0.6 * press)).clamp(0.0, 1.0),
        press: press.clamp(0.0, 1.0),
        wide: wide.clamp(0.0, 1.0),
    }
}

/// What a moment of a recording is like, each from 0 to 1 as far as this voice goes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Heard {
    pub loud: f64,
    /// How much of it is hissing.
    pub hiss: f64,
    /// The mouth is wide open: its lowest tone is high.
    pub open: f64,
    /// The tongue is in front, as in "ee": its second tone is high.
    pub front: f64,
}

impl Heard {
    /// How unlike a sound this is.
    fn unlike(&self, s: &Sound) -> f64 {
        let sq = |x: f64| x * x;
        let quiet = 1.0 - self.loud;
        match s.kind {
            Pause => 3.0 * sq(self.loud),
            Hiss if s.noise.1 >= 0.3 => 2.0 * sq(1.0 - self.hiss) + 0.3 * quiet,
            Hiss => 0.5 + 0.4 * self.loud,
            Stop => 1.6 * sq((self.loud - 0.35).max(0.0)) + 0.35,
            _ => {
                let open = ((s.tones[0] - 280.0) / 430.0).clamp(0.0, 1.0);
                let front = ((s.tones[1] - 850.0) / 1350.0).clamp(0.0, 1.0);
                let dull = if s.kind == Vowel { 2.2 } else { 1.0 };
                dull * sq(quiet) + 1.6 * self.hiss + sq(self.open - open) + sq(self.front - front)
            }
        }
    }
}

/// Listen to a recording at [`RATE`], [`EARS`] times a second.
pub fn listen(x: &[f32]) -> Vec<Heard> {
    const N: usize = 1024;
    let hop = (RATE as f64 / EARS) as usize;
    let window: Vec<f64> = (0..N)
        .map(|i| 0.5 - 0.5 * (TAU * i as f64 / N as f64).cos())
        .collect();
    let bin = RATE as f64 / N as f64;
    let count = x.len().div_ceil(hop);
    let mut raw: Vec<[f64; 4]> = Vec::with_capacity(count);
    let (mut re, mut im) = (vec![0.0; N], vec![0.0; N]);
    for t in 0..count {
        let start = (t * hop + hop / 2) as i64 - (N / 2) as i64;
        for i in 0..N {
            let v = usize::try_from(start + i as i64)
                .ok()
                .and_then(|k| x.get(k));
            re[i] = f64::from(v.copied().unwrap_or(0.0)) * window[i];
            im[i] = 0.0;
        }
        fourier(&mut re, &mut im);
        // Energy, and where its middle lies, between two pitches.
        let band = |lo: f64, hi: f64| {
            let (mut e, mut m) = (1e-12, 0.0);
            for k in (lo / bin) as usize + 1..=(hi / bin) as usize {
                let p = re[k] * re[k] + im[k] * im[k];
                e += p;
                m += p * k as f64 * bin;
            }
            (e, m / e)
        };
        let (low, _) = band(80.0, 3000.0);
        let (high, _) = band(3000.0, 9000.0);
        let (_, first) = band(200.0, 1000.0);
        let (_, second) = band(800.0, 2800.0);
        raw.push([(low + high).sqrt(), high / (low + high), first, second]);
    }
    // In terms of this voice and this microphone.
    let part = |of: &mut dyn Iterator<Item = f64>, lo: f64, hi: f64| {
        let mut v: Vec<f64> = of.collect();
        v.sort_by(f64::total_cmp);
        let at = |s: f64| v.get((s * (v.len().max(1) - 1) as f64) as usize).copied();
        (at(lo).unwrap_or(0.0), at(hi).unwrap_or(1.0))
    };
    let (_, top) = part(&mut raw.iter().map(|r| r[0]), 0.0, 0.95);
    let (floor, _) = part(&mut raw.iter().map(|r| r[0]), 0.05, 0.95);
    // From 35 dB under the loudest, or just over the hum of the room, up to 5 dB under it.
    let db = |v: f64| 20.0 * (v.max(1e-9) / top.max(1e-9)).log10();
    let least = (db(floor) + 6.0).clamp(-35.0, -12.0);
    let loud: Vec<f64> = raw
        .iter()
        .map(|r| ((db(r[0]) - least) / (-5.0 - least)).clamp(0.0, 1.0))
        .collect();
    let voiced = || (raw.iter().zip(&loud)).filter(|(r, l)| **l > 0.4 && r[1] < 0.4);
    let scale = |k: usize, usual: (f64, f64)| {
        let (lo, hi) = part(&mut voiced().map(|(r, _)| r[k]), 0.08, 0.92);
        // One long "aah" is not to be stretched into all vowels.
        let mid = (lo + hi) / 2.0;
        let half = ((hi - lo) / 2.0).max((usual.1 - usual.0) / 5.0);
        (mid - half, mid + half)
    };
    let (open, front) = (scale(2, (350.0, 700.0)), scale(3, (1000.0, 2100.0)));
    let to = |v: f64, (lo, hi): (f64, f64)| ((v - lo) / (hi - lo).max(1e-9)).clamp(0.0, 1.0);
    let made: Vec<Heard> = raw
        .iter()
        .zip(&loud)
        .map(|(r, loud)| Heard {
            loud: *loud,
            hiss: smooth((r[1] - 0.25) / 0.5) * loud.min(0.3) / 0.3,
            open: to(r[2], open),
            front: to(r[3], front),
        })
        .collect();
    made
}

/// In place; the length is a power of two.
fn fourier(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut long = 2;
    while long <= n {
        let (ws, wc) = (-TAU / long as f64).sin_cos();
        for start in (0..n).step_by(long) {
            let (mut c, mut s) = (1.0, 0.0);
            for k in start..start + long / 2 {
                let o = k + long / 2;
                let (a, b) = (re[o] * c - im[o] * s, re[o] * s + im[o] * c);
                (re[o], im[o]) = (re[k] - a, im[k] - b);
                (re[k], im[k]) = (re[k] + a, im[k] + b);
                (c, s) = (c * wc - s * ws, c * ws + s * wc);
            }
        }
        long *= 2;
    }
}

/// The lips from the recording alone, at each moment that was listened to.
pub fn lips_heard(heard: &[Heard]) -> Vec<Lips> {
    let n = heard.len();
    let speaks = |t: usize| heard[t].loud > 0.35;
    let mut out: Vec<Lips> = heard
        .iter()
        .map(|h| {
            let voice = smooth(h.loud / 0.8) * (1.0 - h.hiss);
            Lips {
                open: voice * (0.18 + 0.62 * h.open) + 0.1 * h.hiss,
                round: voice * 0.85 * smooth(1.0 - h.front / 0.45) * (1.0 - 0.6 * h.open),
                press: 0.0,
                wide: voice * 0.5 * smooth((h.front - 0.5) / 0.5) + 0.25 * h.hiss,
            }
        })
        .collect();
    // A short, hiss-free hole in the voice: lips closed, or the tongue; the lips are likelier
    // to be missed.
    let mut t = 0;
    while t < n {
        if speaks(t) {
            t += 1;
            continue;
        }
        let start = t;
        while t < n && !speaks(t) {
            t += 1;
        }
        let long = t - start;
        let hissing = heard[start..t].iter().any(|h| h.hiss > 0.4);
        if start > 0 && t < n && (3..=14).contains(&long) && !hissing {
            out[start..t].iter_mut().for_each(|l| l.press = 0.7);
        }
    }
    // Lips do not jump.
    let blur = |get: fn(&Lips) -> f64| -> Vec<f64> {
        let sum = |t: usize| {
            let (lo, hi) = (t.saturating_sub(4), (t + 5).min(n));
            let w = |k: usize| 5.0 - (k as f64 - t as f64).abs();
            let all: f64 = (lo..hi).map(w).sum();
            (lo..hi).map(|k| get(&out[k]) * w(k)).sum::<f64>() / all
        };
        (0..n).map(sum).collect()
    };
    let (open, round) = (blur(|l| l.open), blur(|l| l.round));
    let (press, wide) = (blur(|l| l.press), blur(|l| l.wide));
    (0..n)
        .map(|t| Lips {
            open: (open[t] * (1.0 - press[t])).clamp(0.0, 1.0),
            round: round[t].clamp(0.0, 1.0),
            press: press[t].clamp(0.0, 1.0),
            wide: wide[t].clamp(0.0, 1.0),
        })
        .collect()
}

/// How a made voice sounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Voice {
    /// Of the voice, in Hz.
    pub pitch: f64,
    /// How large the mouth and throat are: 1 a man's, 0.85 a woman's, 0.7 a child's.
    pub size: f64,
}

pub const VOICES: &[&str] = &["man", "woman", "child", "deep", "robot"];

impl Voice {
    pub fn named(name: &str) -> Option<Self> {
        let (pitch, size) = match name {
            "man" => (115.0, 1.0),
            "woman" => (205.0, 0.86),
            "child" => (285.0, 0.74),
            "deep" => (78.0, 1.12),
            "robot" => (120.0, 1.0),
            _ => return None,
        };
        Some(Self { pitch, size })
    }
}

/// A resonance of the mouth.
#[derive(Default, Clone)]
struct Ring([f64; 2]);

impl Ring {
    fn next(&mut self, x: f64, hz: f64, wide: f64) -> f64 {
        let r = (-PI * wide / RATE as f64).exp();
        let c = -r * r;
        let b = 2.0 * r * (TAU * hz / RATE as f64).cos();
        let y = (1.0 - b - c) * x + b * self.0[0] + c * self.0[1];
        self.0 = [y, self.0[0]];
        y
    }
}

/// Says it, in one channel at [`RATE`]: a plain machine voice, made from nothing but the
/// tones of the mouth. `flat` keeps its pitch, as robots do.
pub fn speak(speech: &Speech, said: &[Said], voice: Voice, flat: bool) -> Vec<f32> {
    let end = said.last().map_or(0.0, |s| s.to) + 0.15;
    let n = crate::samples(end);
    let mut out = vec![0.0f32; n];
    let mut d = Dice::new(7);
    let pause = sound("-");
    let kind = |k: usize| &SOUNDS[said[k].phone.sound];
    // Each sentence starts high and comes down; a question goes up at its end.
    let mut phrase = vec![(0.0, end, None); said.len()];
    let mut start = 0;
    for k in 0..said.len() {
        let last = k + 1 == said.len();
        if last || said[k].phone.sound == pause {
            let of = (
                said[start].from,
                said[k].to,
                speech.lively.get(said[k].phone.word).copied().flatten(),
            );
            phrase[start..=k].fill(of);
            start = k + 1;
        }
    }
    let mut rings = vec![Ring::default(); 5];
    let mut hiss = [Ring::default(), Ring::default()];
    let (mut turn, mut k) = (0.0f64, 0usize);
    let (mut now, mut hz) = ([500.0, 1500.0, 2500.0], voice.pitch);
    let (mut buzz, mut breath, mut noise, mut noise_hz) = (0.0f64, 0.0f64, 0.0f64, 3000.0);
    let mut accent = 0.0f64;
    let dt = 1.0 / RATE as f64;
    let near = |seconds: f64| 1.0 - (-dt / seconds).exp();
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f64 * dt;
        while k + 1 < said.len() && t >= said[k].to {
            k += 1;
        }
        let Some(s) = said.get(k).filter(|s| (s.from..s.to).contains(&t)) else {
            buzz += (0.0 - buzz) * near(0.02);
            noise += (0.0 - noise) * near(0.02);
            breath = 0.0;
            let x = buzz * 0.0;
            *o = rings.iter_mut().fold(x, |x, r| r.next(x, 900.0, 200.0)) as f32;
            continue;
        };
        let is = &SOUNDS[s.phone.sound];
        let along = ((t - s.from) / (s.to - s.from).max(1e-6)).clamp(0.0, 1.0);
        // Tones move towards those of the sound that comes, from the middle of this one on.
        let next = (k + 1 < said.len())
            .then(|| kind(k + 1))
            .filter(|n| n.kind != Pause);
        let goal = match next {
            Some(n) if along > 0.55 && is.kind != Pause => {
                let u = smooth((along - 0.55) / 0.45) * 0.55;
                [0, 1, 2].map(|j| is.tones[j] + (n.tones[j] - is.tones[j]) * u)
            }
            _ => is.tones,
        };
        for j in 0..3 {
            now[j] += (goal[j] - now[j]) * near(0.014);
        }
        // How loud the voice, the breath and the noise are.
        let shut = is.kind == Stop && along < 0.6;
        let voiced = match is.kind {
            Vowel => 1.0,
            Glide => 0.75,
            Nasal => 0.45,
            Hiss if is.voiced => 0.35,
            Stop if is.voiced => 0.18,
            _ => 0.0,
        };
        let stressed = if s.phone.stress { 1.0 } else { 0.72 };
        let goal = if is.kind == Vowel {
            voiced * stressed
        } else {
            voiced
        };
        buzz += (goal - buzz) * near(0.008);
        let burst = if is.kind == Stop {
            if shut {
                0.0
            } else {
                is.noise.1 * smooth(1.0 - (along - 0.6) / 0.4)
            }
        } else {
            is.noise.1
        };
        let quick = if is.kind == Stop { 0.002 } else { 0.012 };
        noise += (burst - noise) * near(quick);
        noise_hz += (is.noise.0.max(700.0) - noise_hz) * near(0.004);
        let airy = if is.name == "HH" || (is.kind == Stop && !is.voiced && !shut) {
            0.35
        } else {
            0.015 * buzz
        };
        breath += (airy - breath) * near(0.006);
        // The melody.
        let (a, b, mark) = phrase[k];
        let through = ((t - a) / (b - a).max(0.3)).clamp(0.0, 1.0);
        let lift = if s.phone.stress && is.kind == Vowel {
            1.0
        } else {
            0.0
        };
        accent += (lift - accent) * near(0.05);
        let mut tune = 1.12 - 0.26 * through + 0.13 * accent;
        match mark {
            Some('?') => tune += 0.55 * smooth((through - 0.7) / 0.3),
            Some('!') => tune += 0.12 * accent + 0.06,
            _ => {}
        }
        let shake = 0.012 * (TAU * 5.1 * t).sin() + 0.006 * f64::from(d.noise());
        let goal = if flat {
            voice.pitch
        } else {
            voice.pitch * (tune + shake)
        };
        hz += (goal - hz) * near(0.02);
        turn = (turn + hz * dt).fract();
        // The vocal cords let go slowly and shut at once.
        let flow = |x: f64| {
            if x < 0.62 {
                x * x * (0.62 - x) * 11.0
            } else {
                0.0
            }
        };
        let step = hz * dt;
        let pulse = (flow(turn) - flow((turn - step).rem_euclid(1.0))) / step * 0.35;
        let air = f64::from(d.noise());
        let x = pulse * buzz + air * breath * 0.6;
        let muffled = is.kind == Nasal || shut;
        let widths = if muffled {
            [90.0, 260.0, 320.0, 400.0, 500.0]
        } else {
            [70.0, 100.0, 140.0, 260.0, 340.0]
        };
        let tones = [now[0], now[1], now[2], 3500.0, 4500.0];
        let mut y = x;
        for (r, (f, w)) in rings.iter_mut().zip(tones.iter().zip(widths)) {
            y = r.next(y, f / voice.size, w);
        }
        let h = hiss[0].next(air * noise, noise_hz, noise_hz * 0.28);
        let h = hiss[1].next(h, noise_hz * 1.25, noise_hz * 0.5) - h * 0.0;
        *o = (y + h * 2.2) as f32;
    }
    // Without the rumble, and as loud as other sounds.
    let (mut last, mut low) = (0.0f32, 0.0f32);
    for v in &mut out {
        low = 0.9925 * (low + *v - last);
        last = *v;
        *v = low;
    }
    let top = out.iter().fold(1e-9f32, |a, v| a.max(v.abs()));
    out.iter_mut().for_each(|v| *v *= 0.5 / top);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &Speech) -> String {
        let all = s.phones.iter().map(|p| SOUNDS[p.sound].name);
        all.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_text_becomes_sounds_with_pauses() {
        let s = read("Hello, Bob! It costs 2.5 €.");
        assert_eq!(s.words, ["Hello", "Bob", "It", "costs", "2.5"]);
        assert!(
            names(&s).starts_with("HH AH L OH UH - B AA B - IH T K"),
            "{}",
            names(&s)
        );
        assert!(!names(&s).ends_with('-'));
        assert_eq!(s.lively[..3], [Some('!'), Some('!'), None]);
        assert!((2.0..4.5).contains(&s.seconds()), "{}", s.seconds());
        let s = read("世界 yes");
        assert_eq!((s.unread.len(), s.words.len()), (1, 1));
        assert!(read(" ... ").is_empty());
    }

    #[test]
    fn lips_close_for_m_and_open_for_a() {
        let said = read("mama boo see").paced(None);
        let at = |name: &str, nth: usize| {
            let k = sound(name);
            let s = said.iter().filter(|s| s.phone.sound == k).nth(nth).unwrap();
            lips(&said, (s.from + s.to) / 2.0)
        };
        let m = at("M", 1);
        assert!(m.press > 0.95 && m.open < 0.05, "{m:?}");
        assert!(at("AE", 0).open + at("AH", 0).open > 0.5);
        assert!(at("B", 0).press > 0.95);
        assert!(at("UW", 0).round > 0.6, "{:?}", at("UW", 0));
        let see = at("IY", 0);
        assert!(see.wide > 0.35 && see.round < 0.15, "{see:?}");
        let after = lips(&said, 50.0);
        assert_eq!((after.open, after.press), (0.0, 0.0));
    }

    /// The made voice says a text; the recording is then searched for each word.
    #[test]
    fn words_are_found_in_a_recording() {
        for (text, voice) in [
            (
                "Hello my friend. The sky is blue today, so we should fly away!",
                "man",
            ),
            (
                "Please pass me the big red box. Thank you very much.",
                "woman",
            ),
        ] {
            let speech = read(text);
            let mut said = speech.paced(None);
            // It begins late and is not said evenly.
            let warp = |t: f64| 0.6 + t + 0.25 * (t * 1.7).sin();
            for s in &mut said {
                (s.from, s.to) = (warp(s.from), warp(s.to));
            }
            let sound = speak(&speech, &said, Voice::named(voice).unwrap(), false);
            assert!(sound.iter().all(|v| v.is_finite() && v.abs() <= 0.501));
            let heard = listen(&sound);
            let found = speech.aligned(&heard);
            let (want, got) = (speech.spans(&said), speech.spans(&found));
            assert_eq!(want.len(), got.len());
            let off: Vec<f64> = want
                .iter()
                .zip(&got)
                .map(|(a, b)| (a.1 - b.1).abs())
                .collect();
            let mean = off.iter().sum::<f64>() / off.len() as f64;
            let most = off.iter().copied().fold(0.0, f64::max);
            println!("{voice}: mean {mean:.3} s, most {most:.3} s");
            assert!(mean < 0.06 && most < 0.2, "{voice}: {off:.2?}");
            // Without the text: open in vowels, shut in pauses.
            let alone = lips_heard(&heard);
            let open = |s: &Said| alone[((s.from + s.to) / 2.0 * EARS) as usize].open;
            let of = |name: &str| {
                let k = super::sound(name);
                let all: Vec<f64> = said
                    .iter()
                    .filter(|s| s.phone.sound == k)
                    .map(open)
                    .collect();
                all.iter().sum::<f64>() / all.len().max(1) as f64
            };
            assert!(of("-") < 0.12, "{}", of("-"));
            assert!(
                of("IY") > 0.1 && of("AE") + of("AH") > of("IY"),
                "{} {} {}",
                of("IY"),
                of("AE"),
                of("AH")
            );
        }
    }
}
