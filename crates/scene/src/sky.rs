//! The daytime sky: sunlight scattered by air, haze and ozone around a round earth.
//!
//! Light that is scattered once is followed along each line of sight; what is scattered more
//! often comes from a table that sums the endless series (Hillaire 2020, "A Scalable and
//! Production Ready Sky and Atmosphere Rendering Technique"). Everything is in lux and cd/m2
//! for a clear day, in linear RGB.

use glam::{DVec2, DVec3};

/// Sunlight before it meets the air, in lux.
const SUNLIGHT: f64 = 128_000.0;
/// Light the ground sends back.
const GROUND: f64 = 0.3;
/// Radii in km of the earth and of the top of the air, and the height of the eye.
const EARTH: f64 = 6360.0;
const TOP: f64 = 6460.0;
const EYE: f64 = EARTH + 0.2;
/// Scattering at sea level per km. The haze is that of an ordinary clear day: it takes 5% of
/// the light that comes straight down.
const AIR: DVec3 = DVec3::new(5.802e-3, 13.558e-3, 33.1e-3);
const HAZE: f64 = 36e-3;
const HAZE_LOSS: f64 = 4e-3;
const OZONE: DVec3 = DVec3::new(0.650e-3, 1.881e-3, 0.085e-3);

const HEIGHTS: usize = 32;
const ANGLES: usize = 64;

/// What the air at a distance of `r` km from the centre of the earth does to light: scattering
/// by air, by haze, and all that is lost, per km.
fn air(r: f64) -> (DVec3, f64, DVec3) {
    let h = (r - EARTH).max(0.0);
    let air = AIR * (-h / 8.0).exp();
    let haze = (-h / 1.2).exp();
    let ozone = OZONE * (1.0 - (h - 25.0).abs() / 15.0).max(0.0);
    let lost = air + DVec3::splat((HAZE + HAZE_LOSS) * haze) + ozone;
    (air, HAZE * haze, lost)
}

/// Way to the sphere of radius `to` from `r` in the direction whose cosine with up is `mu`:
/// the near crossing for the ground, the far one for the top.
fn reach(r: f64, mu: f64, to: f64) -> Option<f64> {
    let d = r * r * (mu * mu - 1.0) + to * to;
    if d < 0.0 {
        return None;
    }
    let t = if to > r {
        -r * mu + d.sqrt()
    } else {
        -r * mu - d.sqrt()
    };
    (t > 0.0).then_some(t)
}

/// A table over height and the cosine with up, finer near the ground and near the horizon.
struct Table(Vec<DVec3>);

impl Table {
    fn new(f: impl Fn(f64, f64) -> DVec3) -> Table {
        let mut all = Vec::with_capacity(HEIGHTS * ANGLES);
        for h in 0..HEIGHTS {
            let r = EARTH + (TOP - EARTH) * (h as f64 / (HEIGHTS - 1) as f64).powi(2);
            for a in 0..ANGLES {
                let x = a as f64 / (ANGLES - 1) as f64 * 2.0 - 1.0;
                all.push(f(r, x * x.abs()));
            }
        }
        Table(all)
    }
    fn at(&self, r: f64, mu: f64) -> DVec3 {
        let h = ((r - EARTH) / (TOP - EARTH)).clamp(0.0, 1.0).sqrt() * (HEIGHTS - 1) as f64;
        let a = (mu.abs().min(1.0).sqrt().copysign(mu) * 0.5 + 0.5) * (ANGLES - 1) as f64;
        let (i, j) = ((h as usize).min(HEIGHTS - 2), (a as usize).min(ANGLES - 2));
        let (h, a) = (h - i as f64, a - j as f64);
        let row = |i: usize| self.0[i * ANGLES + j].lerp(self.0[i * ANGLES + j + 1], a);
        row(i).lerp(row(i + 1), h)
    }
}

/// Share of light that comes through the air from outside.
fn through(r: f64, mu: f64) -> DVec3 {
    let r = r.max(EARTH + 1e-3);
    if reach(r, mu, EARTH).is_some() {
        return DVec3::ZERO;
    }
    let way = reach(r, mu, TOP).unwrap_or(0.0);
    let n = 40;
    let mut lost = DVec3::ZERO;
    for i in 0..n {
        // Steps grow with the distance: the air is thickest here.
        let edge = |i: f64| way * (i / n as f64).powi(2);
        let (a, b) = (edge(i as f64), edge(i as f64 + 1.0));
        let t = 0.5 * (a + b);
        lost += air((r * r + t * t + 2.0 * r * t * mu).sqrt()).2 * (b - a);
    }
    (-lost).exp()
}

/// The sky with the sun in one place.
pub struct Sky {
    /// Unit direction to the sun.
    pub sun: DVec3,
    /// Lux on a surface that faces the sun, by its light alone.
    pub sunlight: DVec3,
    /// Lux on level ground by the sky alone.
    pub skylight: DVec3,
    through: Table,
    /// Light that has been scattered twice or more.
    often: Table,
}

impl Sky {
    pub fn new(sun: DVec3) -> Sky {
        let sun = sun.normalize_or(DVec3::Y);
        let table = Table::new(through);
        let often = Table::new(|r, mu| many(&table, r, mu));
        let mut sky = Sky {
            sun,
            sunlight: through(EYE, sun.y) * SUNLIGHT,
            skylight: DVec3::ZERO,
            through: table,
            often,
        };
        let (rings, turns) = (12, 24);
        for i in 0..rings {
            let s = (i as f64 + 0.5) / rings as f64;
            let (up, out) = ((1.0 - s).sqrt(), s.sqrt());
            for k in 0..turns {
                let (y, x) = ((k as f64 + 0.5) / turns as f64 * std::f64::consts::TAU).sin_cos();
                sky.skylight += sky.radiance(DVec3::new(out * x, up, out * y));
            }
        }
        sky.skylight *= std::f64::consts::PI / (rings * turns) as f64;
        sky
    }

    /// Radiance of the sky in a direction, in cd/m2, without the disc of the sun. Below the
    /// horizon: that of the horizon.
    pub fn radiance(&self, dir: DVec3) -> DVec3 {
        let flat = DVec2::new(dir.x, dir.z);
        let up = dir.y.max(1e-3);
        let flat = flat.normalize_or(DVec2::X) * (1.0 - up * up).max(0.0).sqrt();
        let dir = DVec3::new(flat.x, up, flat.y);
        let cos = dir.dot(self.sun);
        let pi = std::f64::consts::PI;
        let by_air = 3.0 / (16.0 * pi) * (1.0 + cos * cos);
        // Haze throws most of its light forward: Cornette-Shanks.
        let g: f64 = 0.8;
        let by_haze = 3.0 / (8.0 * pi) * (1.0 - g * g) * (1.0 + cos * cos)
            / ((2.0 + g * g) * (1.0 + g * g - 2.0 * g * cos).powf(1.5));
        let way = reach(EYE, up, TOP).unwrap_or(0.0);
        let n = 32;
        let (mut sum, mut left) = (DVec3::ZERO, DVec3::ONE);
        for i in 0..n {
            let edge = |i: f64| way * (i / n as f64).powi(2);
            let (a, b) = (edge(i as f64), edge(i as f64 + 1.0));
            let p = DVec3::Y * EYE + dir * (0.5 * (a + b));
            let r = p.length();
            let mu = p.dot(self.sun) / r;
            let (air, haze, lost) = air(r);
            let light = self.through.at(r, mu) * (air * by_air + DVec3::splat(haze * by_haze))
                + self.often.at(r, mu) * (air + DVec3::splat(haze));
            let pass = (-lost * (b - a)).exp();
            sum += left * light * (DVec3::ONE - pass) / lost.max(DVec3::splat(1e-12));
            left *= pass;
        }
        sum * SUNLIGHT
    }
}

/// Light scattered at least twice that arrives at a point from all sides together, per lux of
/// sunlight.
fn many(sunlight: &Table, r: f64, mu: f64) -> DVec3 {
    let r = r.clamp(EARTH + 1e-2, TOP - 1e-2);
    let sun = DVec3::new((1.0 - mu * mu).max(0.0).sqrt(), mu, 0.0);
    let start = DVec3::Y * r;
    let even = 0.25 / std::f64::consts::PI;
    let (mut second, mut again) = (DVec3::ZERO, DVec3::ZERO);
    let (rings, turns, n) = (8, 4, 16);
    for i in 0..rings {
        let y = (i as f64 + 0.5) / rings as f64 * 2.0 - 1.0;
        let out = (1.0 - y * y).sqrt();
        for k in 0..turns {
            // Half a turn is enough: the other half mirrors it.
            let (z, x) = ((k as f64 + 0.5) / turns as f64 * std::f64::consts::PI).sin_cos();
            let dir = DVec3::new(out * x, y, out * z);
            let floor = reach(r, y, EARTH);
            let way = floor.or(reach(r, y, TOP)).unwrap_or(0.0);
            let mut left = DVec3::ONE;
            for s in 0..n {
                let p = start + dir * ((s as f64 + 0.5) / n as f64 * way);
                let h = p.length();
                let (air, haze, lost) = air(h);
                let scatter = air + DVec3::splat(haze);
                let pass = (-lost * (way / n as f64)).exp();
                let here = left * scatter * (DVec3::ONE - pass) / lost.max(DVec3::splat(1e-12));
                second += here * sunlight.at(h, p.dot(sun) / h) * even;
                again += here;
                left *= pass;
            }
            if floor.is_some() {
                let up = (start + dir * way).normalize().dot(sun);
                let lit = sunlight.at(EARTH, up) * up.max(0.0);
                second += left * lit * (GROUND / std::f64::consts::PI);
            }
        }
    }
    let count = (rings * turns) as f64;
    (second / count) / (DVec3::ONE - again / count)
}

/// Lux and linear colour (brightest channel 1) of the sun at this height above the horizon on
/// a clear day, rounded to three digits.
pub fn sun(elevation_deg: f64) -> (f64, [f64; 3]) {
    let light = through(EYE, elevation_deg.to_radians().sin()) * SUNLIGHT;
    let most = light.max_element();
    if most <= 0.0 {
        return (0.0, [1.0, 0.4, 0.1]);
    }
    let round = |v: f64| format!("{v:.2e}").parse().unwrap_or(v);
    // The renderer multiplies colour by lux.
    (round(most), (light / most).to_array().map(round))
}

/// Lux and colour of a moon at this height that gives `lux` high up. The eye takes its light for
/// blue.
pub fn moon(elevation_deg: f64, lux: f64) -> (f64, [f64; 3]) {
    let (low, color) = sun(elevation_deg);
    let (high, white) = sun(90.0);
    let blue = [0.62, 0.78, 1.0];
    let color = [0, 1, 2].map(|k| color[k] / white[k] * blue[k]);
    let most = color.iter().copied().fold(1e-9, f64::max);
    (lux * low / high * most, color.map(|c| c / most))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(deg: f64) -> Sky {
        let (s, c) = deg.to_radians().sin_cos();
        Sky::new(DVec3::new(0.0, s, c))
    }

    fn lum(c: DVec3) -> f64 {
        c.dot(DVec3::new(0.2126, 0.7152, 0.0722))
    }

    /// Typical figures for clear days, with room for how clear: direct light at 60, 30 and 10
    /// degrees, and that of the sky on level ground.
    #[test]
    fn a_clear_day_is_as_bright_as_usual() {
        for (deg, sun, sky) in [
            (60.0, 85e3..115e3, 9e3..20e3),
            (30.0, 65e3..100e3, 7e3..15e3),
            (10.0, 25e3..60e3, 3e3..9e3),
        ] {
            let s = at(deg);
            let (a, b) = (lum(s.sunlight), lum(s.skylight));
            assert!(sun.contains(&a), "{deg}: sun {a}");
            assert!(sky.contains(&b), "{deg}: sky {b}");
        }
    }

    #[test]
    fn noon_is_blue_and_a_low_sun_is_red() {
        let noon = at(60.0).radiance(DVec3::new(0.0, 0.8, -0.6));
        assert!(noon.z > 2.0 * noon.x, "{noon}");
        let s = at(2.0);
        let glow = s.radiance(DVec3::new(0.0, 0.03, 1.0));
        assert!(glow.x > 1.5 * glow.z, "{glow}");
        assert!(s.sunlight.x > 4.0 * s.sunlight.z, "{}", s.sunlight);
        // After sunset there is light without a sun, and it fades.
        let (late, later) = (at(-3.0), at(-6.0));
        assert_eq!(late.sunlight, DVec3::ZERO);
        let (a, b) = (lum(late.skylight), lum(later.skylight));
        assert!(a > 20.0 && b < a * 0.5, "{a} {b}");
    }

    #[test]
    fn the_sun_op_is_rounded() {
        let (lux, color) = sun(45.0);
        assert_eq!(lux % 100.0, 0.0);
        assert!(color[0] == 1.0 && color[2] < 0.95, "{color:?}");
        assert_eq!(sun(-1.0).0, 0.0);
    }
}
