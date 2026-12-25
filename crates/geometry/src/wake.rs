//! The waves behind a boat: every moment its weight presses the water down, and the rings that
//! this starts add up to the wedge that follows it (Kelvin's pattern, from the exact answer of deep
//! water to a push, by the method of stationary phase). A way that turns gives a wake that turns.

use glam::DVec2;
use std::f64::consts::TAU;

const G: f64 = 9.81;
/// Seconds after which a push is forgotten, and over which it fades before that.
const LONG: f64 = 26.0;
const FADES: f64 = 8.0;
/// Seconds that churned water stays white.
const WHITE: f64 = 5.0;

pub struct Wake {
    /// Where its middle is, and its speed, at every frame from `LONG` seconds before the start.
    at: Vec<DVec2>,
    speed: Vec<DVec2>,
    before: usize,
    fps: f64,
    /// Half its length and width at the water.
    half: DVec2,
    /// Cubic metres of water it takes the place of.
    volume: f64,
}

/// A push at one moment, as seen from a later one.
#[derive(Clone)]
struct Push {
    at: DVec2,
    age: f64,
    weight: f64,
}

/// All that is needed for one moment.
#[derive(Clone)]
pub struct Moment<'a> {
    wake: &'a Wake,
    pushes: Vec<Push>,
    now: usize,
    low: DVec2,
    high: DVec2,
    most: f64,
}

impl Wake {
    /// `at`: its place at every frame. Before the first it came as it goes there. `None` if it
    /// never moves.
    pub fn new(at: &[DVec2], fps: f64, half: DVec2, volume: f64) -> Option<Wake> {
        let first = *at.get(1)? - at[0];
        let before = (LONG * fps).ceil() as usize;
        let mut all: Vec<DVec2> = (1..=before)
            .rev()
            .map(|i| at[0] - first * i as f64)
            .collect();
        all.extend(at);
        let last = all.len() - 1;
        let speed: Vec<DVec2> = (0..=last)
            .map(|i| {
                let (a, b) = (i.saturating_sub(2), (i + 2).min(last));
                (all[b] - all[a]) * fps / (b - a) as f64
            })
            .collect();
        if !speed.iter().any(|v| v.length() > 0.3) {
            return None;
        }
        Some(Wake {
            at: all,
            speed,
            before,
            fps,
            half,
            volume,
        })
    }

    /// What there is at a frame.
    pub fn moment(&self, frame: usize) -> Moment<'_> {
        let now = (frame + self.before).min(self.at.len() - 1);
        let blunt = self.blunt();
        let mut pushes = Vec::new();
        let (mut low, mut high) = (self.at[now], self.at[now]);
        for i in now.saturating_sub(self.before)..now {
            let v = self.speed[i];
            let fast = v.length();
            if fast < 0.05 {
                continue;
            }
            let age = (now - i) as f64 / self.fps;
            let wide = 4.0 + self.half.x + 0.5 * fast * age;
            low = low.min(self.at[i] - wide);
            high = high.max(self.at[i] + wide);
            // So close together that the shortest waves see one push.
            let parts = (fast / self.fps * 2.6 / blunt).ceil().clamp(1.0, 8.0);
            let fades = ((LONG - age) / FADES).clamp(0.0, 1.0) * (fast / 0.8).min(1.0);
            for p in 0..parts as usize {
                let part = p as f64 / parts;
                let age = age - part / self.fps;
                let at = self.at[i] + v * part / self.fps;
                // Bow and stern push most.
                for end in [-0.55, 0.0, 0.55] {
                    pushes.push(Push {
                        at: at + v / fast * end * self.half.x,
                        age,
                        weight: fades * self.volume / 3.0 / (self.fps * parts),
                    });
                }
            }
        }
        // The wake of a boat that has stopped goes on.
        let from = now.saturating_sub(self.before);
        let fast = self.speed[from..=now]
            .iter()
            .map(|v| v.length())
            .fold(0.0, f64::max);
        Moment {
            wake: self,
            pushes,
            now,
            low,
            high,
            // No higher than water shoots up that is stopped from its speed.
            most: (0.6 * fast * fast / (2.0 * G)).clamp(0.02, 1.5),
        }
    }

    /// Waves shorter than this take no part.
    fn blunt(&self) -> f64 {
        (0.45 * self.half.y).max(0.12)
    }
}

impl Moment<'_> {
    pub fn reaches(&self, p: DVec2) -> bool {
        p.cmpge(self.low).all() && p.cmple(self.high).all()
    }

    /// Metres above the water without it, for a net with cells of this size.
    pub fn up(&self, p: DVec2, cell: f64) -> f64 {
        let blunt = self.wake.blunt().max(0.8 * cell);
        let mut sum = 0.0;
        for s in &self.pushes {
            let r2 = (p - s.at).length_squared().max(1e-4);
            // Radians per metre of what gets there now.
            let k = G * s.age * s.age / (4.0 * r2);
            let soft = k * blunt;
            if soft > 4.0 {
                continue;
            }
            let r = r2.sqrt();
            let turn = G * s.age / (2.0 * r);
            sum -= s.weight * k * turn / r * (-0.5 * soft * soft).exp() * (k * r).sin();
        }
        let up = sum * std::f64::consts::SQRT_2 / TAU;
        self.most * (up / self.most).tanh()
    }

    /// How white the water is that it has churned, 0 to 1.
    pub fn white(&self, p: DVec2) -> f64 {
        let w = self.wake;
        let half = w.half;
        let back = ((WHITE * 2.2 * w.fps) as usize).min(self.now);
        let mut most: f64 = 0.0;
        for i in (self.now - back..=self.now).step_by(2) {
            let v = w.speed[i];
            let fast = v.length();
            let d = p - w.at[i];
            if fast < 0.5 || d.length_squared() > (half.x + half.y + 4.0 + fast * 2.0).powi(2) {
                continue;
            }
            let way = v / fast;
            let (along, side) = (d.dot(way), d.perp_dot(way).abs());
            let age = (self.now - i) as f64 / w.fps;
            let much = (fast / 4.0).min(1.0);
            let reach = 1.5 * fast / w.fps + 0.15;
            // Behind the stern it widens and wears off.
            if (along + half.x * 0.95).abs() < reach {
                let wide = half.y * 0.75 + 0.22 * age.sqrt() * fast.sqrt();
                let in_it = (1.25 - side / wide).clamp(0.0, 1.0);
                most = most.max(much * in_it * (-age / WHITE).exp());
            }
            // The bow throws it aside.
            if age < 1.6 && (along - half.x * 0.8).abs() < reach {
                let out = half.y * (0.35 + 0.65 * (age * fast / half.x).min(1.0))
                    + 0.3 * age * fast.sqrt();
                let thick = 0.12 + 0.3 * age;
                let in_it = (1.0 - (side - out).abs() / thick).clamp(0.0, 1.0);
                most = most.max(much * in_it * (1.0 - age / 1.6));
            }
        }
        most
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wake_is_a_wedge_of_the_right_waves() {
        let (fps, fast) = (30.0, 4.0);
        let way: Vec<DVec2> = (0..=60)
            .map(|f| DVec2::new(0.0, fast * f64::from(f) / fps))
            .collect();
        let wake = Wake::new(&way, fps, DVec2::new(3.0, 1.0), 2.0).unwrap();
        let m = wake.moment(60);
        let bow = 8.0;
        // Nothing ahead of it or outside the wedge of 19.5 degrees, waves inside.
        let most = |x: f64, from: f64, to: f64| {
            (0..80)
                .map(|i| from + (to - from) * f64::from(i) / 80.0)
                .map(|y| m.up(DVec2::new(x, bow - y), 0.1).abs())
                .fold(0.0, f64::max)
        };
        let inside = most(6.0, 14.0, 28.0);
        assert!((0.02..0.6).contains(&inside), "{inside}");
        assert!(
            most(0.0, -20.0, -6.0) < 0.15 * inside,
            "{}",
            most(0.0, -20.0, -6.0)
        );
        assert!(
            most(16.0, 14.0, 28.0) < 0.3 * inside,
            "{}",
            most(16.0, 14.0, 28.0)
        );
        // Crests right behind it are 2 pi v^2 / g apart: 10.25 m.
        let up: Vec<f64> = (0..400)
            .map(|i| m.up(DVec2::new(0.0, bow - 8.0 - f64::from(i) * 0.1), 0.1))
            .collect();
        let tops: Vec<usize> = (1..399)
            .filter(|i| up[*i] > up[i - 1] && up[*i] >= up[i + 1] && up[*i] > 0.0)
            .collect();
        let apart = (tops[2] - tops[0]) as f64 * 0.05;
        assert!((apart - 10.25).abs() < 1.2, "{apart}");
        assert!(m.white(DVec2::new(0.0, 0.0)) > 0.2);
        assert_eq!(m.white(DVec2::new(9.0, 0.0)), 0.0);
        assert!(Wake::new(&[DVec2::ZERO; 5], fps, DVec2::ONE, 1.0).is_none());
    }
}
