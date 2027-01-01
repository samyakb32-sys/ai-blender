//! How lamps send their light out: measured patterns (IES files, LM-63) and ready-made ones,
//! and lamps that go along with a node.

use glam::{DMat3, DMat4, DQuat, DVec3, Quat, Vec3};
use serde::Serialize;

use crate::model::Light;

/// Angles from straight ahead (0) to straight back (180), and how many ways round.
pub const DOWN: usize = 181;
pub const ROUND: usize = 24;

/// Which way how much light goes. 1 is what a bare bulb of the same lumens sends there.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shape {
    pub name: String,
    /// Of the numbers, which the canonical form leaves out.
    pub hash: String,
    /// `ROUND` times `DOWN` numbers.
    #[serde(skip)]
    pub power: Vec<f32>,
}

/// Names of the ready-made ones.
pub const NAMES: &[&str] = &[
    "downlight",
    "narrow",
    "flat",
    "wide",
    "up_down",
    "shade",
    "torch",
    "headlight",
];

impl Shape {
    /// Takes intensities by angle and way round, and returns their lumens too.
    fn new(name: &str, of: impl Fn(f64, f64) -> f64) -> Option<(Shape, f64)> {
        let mut power = Vec::with_capacity(ROUND * DOWN);
        let mut sum = 0.0;
        for r in 0..ROUND {
            for d in 0..DOWN {
                let v = of(d as f64, r as f64 * 360.0 / ROUND as f64).max(0.0);
                // The ring of the sphere that is nearest this angle.
                let edge = |a: f64| a.clamp(0.0, 180.0).to_radians().cos();
                let ring = edge(d as f64 - 0.5) - edge(d as f64 + 0.5);
                sum += v * ring * std::f64::consts::TAU / ROUND as f64;
                power.push(v);
            }
        }
        if !(sum.is_finite() && sum > 0.0) {
            return None;
        }
        let even = sum / (4.0 * std::f64::consts::PI);
        let power: Vec<f32> = power.iter().map(|v| (v / even) as f32).collect();
        let bytes: Vec<u8> = power.iter().flat_map(|v| v.to_le_bytes()).collect();
        let hash = blake3::hash(&bytes).to_hex()[..16].to_owned();
        let name = name.to_owned();
        Some((Shape { name, hash, power }, sum))
    }

    /// One of [`NAMES`].
    pub fn named(name: &str) -> Option<Shape> {
        let bell = |x: f64, wide: f64| (-(x / wide).powi(2)).exp();
        let end = |x: f64, from: f64, to: f64| {
            let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
            1.0 - t * t * (3.0 - 2.0 * t)
        };
        let of = |a: f64, round: f64| -> f64 {
            let c = a.to_radians().cos();
            match name {
                "downlight" => bell(a, 32.0) * end(a, 45.0, 62.0) + 0.012 * c.max(0.0),
                "narrow" => bell(a, 9.0) + 0.02 * bell(a, 30.0),
                "flat" => c,
                // As much on a floor below at 60 degrees as straight down.
                "wide" => c.max(0.35).powi(-3) * end(a, 64.0, 80.0),
                "up_down" => bell(a, 20.0) + bell(180.0 - a, 20.0) + 0.01,
                "shade" => end(a, 38.0, 56.0) + 0.8 * end(180.0 - a, 30.0, 46.0) + 0.06,
                "torch" => {
                    bell(a, 5.0)
                        + 0.16 * end(a, 12.0, 17.0)
                        + 0.05 * bell(a - 16.0, 1.6)
                        + 0.02 * end(a, 30.0, 45.0)
                }
                // Low beam: wide, and cut off above the height of the lamp.
                "headlight" => {
                    let (s, way) = (a.to_radians().sin(), round.to_radians());
                    let (side, up) = (s * way.cos(), s * way.sin());
                    let (side, up) = (side.atan2(c).to_degrees(), up.asin().to_degrees());
                    let high = if up > -1.0 {
                        end(up, -1.0, 1.5) + 0.01 * end(up, 5.0, 20.0)
                    } else {
                        0.15 + 0.85 * bell(up + 1.0, 7.0)
                    };
                    if a > 88.0 {
                        0.0
                    } else {
                        high * (bell(side, 14.0) + 0.25 * bell(side, 38.0))
                    }
                }
                _ => 0.0,
            }
        };
        Some(Shape::new(name, of)?.0)
    }

    /// Reads an IES file, and returns the lumens it says too.
    pub fn read(name: &str, text: &str) -> Result<(Shape, f64), String> {
        let at = text.find("TILT=").ok_or("no line starts with TILT=")?;
        let (tilt, rest) = text[at + 5..].split_once('\n').ok_or("it ends at TILT=")?;
        let mut numbers = rest
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|w| !w.is_empty())
            .map(|w| w.parse::<f64>().ok().filter(|v| v.is_finite()));
        let mut next = || -> Result<f64, String> {
            let v = numbers.next().ok_or("it has fewer numbers than it says")?;
            v.ok_or_else(|| "one of its numbers cannot be read".to_owned())
        };
        let count = |v: f64, what: &str, most: f64| -> Result<usize, String> {
            if v.fract() == 0.0 && (1.0..=most).contains(&v) {
                Ok(v as usize)
            } else {
                Err(format!("it says {v} {what}"))
            }
        };
        if tilt.trim().eq_ignore_ascii_case("INCLUDE") {
            next()?;
            for _ in 0..2 * count(next()?, "angles of tilt", 1000.0)? {
                next()?;
            }
        }
        let (_, _, times) = (next()?, next()?, next()?);
        let down = count(next()?, "vertical angles", 2000.0)?;
        let round = count(next()?, "horizontal angles", 2000.0)?;
        let kind = next()?;
        if kind != 1.0 {
            return Err(format!(
                "its angles are of photometric type {}; only type C, that of rooms and streets, is read",
                if kind == 2.0 { "B" } else { "A" }
            ));
        }
        for _ in 0..4 {
            next()?; // units, width, length, height
        }
        let (ballast, more, _watts) = (next()?, next()?, next()?);
        let times = times * ballast * if more > 0.0 { more } else { 1.0 };
        let mut list = |n: usize| (0..n).map(|_| next()).collect::<Result<Vec<f64>, String>>();
        let (downs, rounds) = (list(down)?, list(round)?);
        for l in [&downs, &rounds] {
            if l.windows(2).any(|w| w[1] <= w[0]) {
                return Err("its angles do not rise".into());
            }
        }
        let power = list(down * round)?;
        let last = rounds[round - 1];
        let between = |list: &[f64], v: f64| {
            let i = list
                .partition_point(|x| *x <= v)
                .clamp(1, list.len().max(2) - 1);
            if list.len() < 2 {
                return (0, 0, 0.0);
            }
            let t = (v - list[i - 1]) / (list[i] - list[i - 1]);
            (i - 1, i, t.clamp(0.0, 1.0))
        };
        let of = |a: f64, r: f64| -> f64 {
            if a < downs[0] - 1e-6 || a > downs[down - 1] + 1e-6 {
                return 0.0;
            }
            // Files leave out what mirrors the rest.
            let r = if last <= 0.0 {
                0.0
            } else if last <= 90.0 {
                let r = r % 180.0;
                r.min(180.0 - r)
            } else if last <= 180.0 {
                r.min(360.0 - r)
            } else {
                r
            };
            let ((a0, a1, s), (r0, r1, t)) = (between(&downs, a), between(&rounds, r));
            let v = |r: usize, a: usize| power[r * down + a];
            (v(r0, a0) * (1.0 - s) + v(r0, a1) * s) * (1.0 - t)
                + (v(r1, a0) * (1.0 - s) + v(r1, a1) * s) * t
        };
        let (shape, lumens) = Shape::new(name, of).ok_or("it gives no light")?;
        Ok((shape, lumens * times))
    }

    /// What goes the way `v`, a unit vector in the lamp's own frame: -Y is straight ahead.
    pub fn at(&self, v: Vec3) -> f32 {
        let a = (-v.y).clamp(-1.0, 1.0).acos().to_degrees();
        let r = v.z.atan2(v.x).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        let r = r * ROUND as f32;
        let (a0, r0) = ((a as usize).min(DOWN - 2), r as usize % ROUND);
        let (s, t) = (a - a0 as f32, (r - r.floor()).clamp(0.0, 1.0));
        let r1 = (r0 + 1) % ROUND;
        let p = |r: usize, a: usize| self.power[r * DOWN + a];
        let one = |r: usize| p(r, a0) * (1.0 - s) + p(r, a0 + 1) * s;
        one(r0) * (1.0 - t) + one(r1) * t
    }
}

/// The turn of a lamp that shines `ahead`, its top up if it can be, turned about that way.
pub fn stand(ahead: DVec3, turn_deg: f64) -> DQuat {
    let back = -ahead.normalize_or(DVec3::NEG_Y);
    let top = DVec3::Y - back * back.y;
    let top = if top.length() < 1e-3 {
        (DVec3::Z - back * back.z).normalize()
    } else {
        top.normalize()
    };
    let q = DQuat::from_mat3(&DMat3::from_cols(back.cross(top), back, top));
    (DQuat::from_axis_angle(-back, turn_deg.to_radians()) * q).normalize()
}

/// As the renderer wants it: from the world to the lamp's own frame.
pub fn into_own(turn: [f64; 4]) -> Quat {
    DQuat::from_array(turn).inverse().as_quat()
}

impl Light {
    /// The lamp as it stands where its node does.
    pub fn moved(&self, by: &DMat4) -> Light {
        let mut out = self.clone();
        let place = |p: &mut [f64; 3]| *p = by.transform_point3((*p).into()).to_array();
        let way = |d: &mut [f64; 3]| {
            let old = DVec3::from_array(*d);
            *d = by.transform_vector3(old).normalize_or(old).to_array();
        };
        let turn = by.to_scale_rotation_translation().1;
        match &mut out {
            Light::Directional { direction, .. } => way(direction),
            Light::Point {
                position,
                turn: own,
                ..
            } => {
                place(position);
                if let Some(q) = own {
                    *q = (turn * DQuat::from_array(*q)).normalize().to_array();
                }
            }
            Light::Spot {
                position,
                direction,
                ..
            } => {
                place(position);
                way(direction);
            }
            Light::Area {
                position,
                direction,
                ..
            } => {
                place(position);
                way(direction);
            }
        }
        // Its sides go along too.
        let right = by.transform_vector3(self.rotation() * DVec3::X);
        if let Light::Area { roll_deg, .. } = &mut out {
            *roll_deg = 0.0;
        }
        let level = out.rotation().inverse() * right;
        if let Light::Area { roll_deg, .. } = &mut out {
            *roll_deg = level.y.atan2(level.x).to_degrees();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_keep_their_lumens_and_point_ahead() {
        for name in NAMES {
            let s = Shape::named(name).unwrap();
            let mut sum = 0.0;
            let n = 20_000;
            for i in 0..n {
                let y = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
                let (r, w) = ((1.0 - y * y).sqrt(), i as f32 * 2.399_963);
                sum += s.at(Vec3::new(r * w.cos(), y, r * w.sin())) / n as f32;
            }
            assert!((sum - 1.0).abs() < 0.03, "{name} {sum}");
            assert!(s.at(Vec3::NEG_Y) > s.at(Vec3::X), "{name}");
        }
        // The top of a lamp that shines ahead is up: headlights leave the sky dark.
        let s = Shape::named("headlight").unwrap();
        let own = stand(DVec3::Z, 0.0).inverse().as_quat();
        let see = |y: f32| s.at(own * Vec3::new(0.0, y, 1.0).normalize());
        assert!(
            see(-0.05) > 20.0 * see(0.08),
            "{} {}",
            see(-0.05),
            see(0.08)
        );
    }

    #[test]
    fn reads_ies() {
        let text = "IESNA:LM-63-2002\n[TEST] x\nTILT=NONE\n1 1000 2 3 2 1 2 0 0 0\n1 1 10\n0 45 90\n0 90\n100 50 0\n100 100 0\n";
        let (s, lumens) = Shape::read("x", text).unwrap();
        let of = |x: f32, y: f32, z: f32| s.at(Vec3::new(x, y, z).normalize());
        let down = of(0.0, -1.0, 0.0);
        assert!((of(1.0, -1.0, 0.0) / down - 0.5).abs() < 0.02);
        assert!((of(0.0, -1.0, 1.0) / down - 1.0).abs() < 0.02);
        assert!((of(0.0, -1.0, -1.0) / down - 1.0).abs() < 0.02);
        assert!(of(0.0, 1.0, 0.0) == 0.0);
        // Candela are as in the file, doubled by its factor.
        let candela = f64::from(down) * lumens / (4.0 * std::f64::consts::PI);
        assert!((candela - 200.0).abs() < 1.0, "{candela}");
        for bad in [
            "",
            "TILT=NONE\n1 2",
            "TILT=NONE\n1 1000 1 2 1 2 1 0 0 0 1 1 9 0 90 0 1 1",
        ] {
            assert!(Shape::read("x", bad).is_err());
        }
    }
}
