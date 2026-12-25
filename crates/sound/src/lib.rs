//! Sound for films: noises made from scratch ([`made`]), tunes played by simple instruments
//! ([`tune`]), sound files ([`file`]), and putting them together ([`mix`], [`encode`]).
//!
//! Everything is stereo or mono `f32` at [`RATE`], full scale 1, and comes out the same on
//! every run.

pub mod encode;
pub mod file;
pub mod made;
pub mod mix;
pub mod speech;
mod spell;
pub mod tune;

/// Samples a second, everywhere.
pub const RATE: usize = 48_000;

/// Left and right.
pub type Stereo = [Vec<f32>; 2];

/// Samples in this many seconds.
pub fn samples(seconds: f64) -> usize {
    (seconds.max(0.0) * RATE as f64).round() as usize
}

/// A row of random numbers that is the same for the same seed.
#[derive(Debug, Clone)]
pub(crate) struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Self {
        // Seeds that lie close together must not sound alike.
        let mut d = Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d);
        for _ in 0..4 {
            d.unit();
        }
        d
    }

    /// 0 to 1.
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    /// -1 to 1.
    pub fn noise(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }

    pub fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}

/// Lets low, high or middle tones through; `f` in Hz may change from sample to sample.
#[derive(Debug, Clone, Default)]
pub(crate) struct Filter {
    a: f32,
    b: f32,
}

impl Filter {
    /// (low, middle, high) of `x` round `f`; `q` above 1 rings.
    pub fn split(&mut self, x: f32, f: f32, q: f32) -> [f32; 3] {
        let g = (std::f32::consts::PI * f.clamp(5.0, 20_000.0) / RATE as f32).tan();
        let k = 1.0 / q;
        let v1 = (self.a + g * (x - self.b)) / (1.0 + g * (g + k));
        let v2 = self.b + g * v1;
        self.a = 2.0 * v1 - self.a;
        self.b = 2.0 * v2 - self.b;
        [v2, v1 * k, x - k * v1 - v2]
    }

    pub fn low(&mut self, x: f32, f: f32) -> f32 {
        self.split(x, f, 0.707)[0]
    }

    pub fn band(&mut self, x: f32, f: f32, q: f32) -> f32 {
        self.split(x, f, q)[1]
    }

    pub fn high(&mut self, x: f32, f: f32) -> f32 {
        self.split(x, f, 0.707)[2]
    }
}

/// Loudest sample.
pub fn peak(a: &[f32]) -> f32 {
    a.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// Loudness as the root of the mean square, in dB below full scale; silence is -120.
pub fn level_db(s: &[&[f32]]) -> f64 {
    let n: usize = s.iter().map(|c| c.len()).sum();
    let sum: f64 = s
        .iter()
        .flat_map(|c| c.iter())
        .map(|v| f64::from(*v).powi(2))
        .sum();
    (10.0 * (sum / n.max(1) as f64).max(1e-12).log10()).max(-120.0)
}
