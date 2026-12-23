//! What surrounds the scene: nothing, a grey, a studio, or the sky.

use engine3d_scene::sky::Sky;
use glam::{DVec3, Vec3};

use crate::par;
use crate::prep::RenderLight;

/// The table: the sky as it is, and below it four blurred copies side by side. In each the
/// columns go around and the rows from the zenith down, finer near the horizon.
pub const SIZE: [usize; 2] = [256, 160];
const SHARP: [usize; 2] = [256, 128];
const BLURRED: [usize; 2] = [64, 32];
/// Sky seen from the scene, in cd/m2.
pub struct SkyMap {
    pub data: Vec<[f32; 4]>,
    /// Lux on level ground by the sky alone.
    #[cfg(test)]
    lux: f64,
    /// Lux to expose for: midway between what faces the sun and level ground, which a low sun
    /// hardly reaches.
    pub key: f64,
}

/// What light comes from around the scene.
#[derive(Clone, Copy)]
pub enum Around<'a> {
    None,
    Flat,
    Studio,
    Sky(&'a SkyMap),
}

impl Around<'_> {
    /// Its number in the shader.
    pub fn code(&self) -> f32 {
        match self {
            Around::None => 0.0,
            Around::Flat => 1.0,
            Around::Studio => 2.0,
            Around::Sky(_) => 3.0,
        }
    }

    /// Radiance from direction `d`, blurred for `rough` (1: diffuse), in cd/m2 for the sky and
    /// relative for the others: `environment` in shader.wgsl.
    pub fn light(&self, d: Vec3, rough: f32) -> Vec3 {
        match self {
            Around::None => Vec3::ZERO,
            Around::Flat => Vec3::splat(0.5),
            Around::Studio => studio(d, rough),
            Around::Sky(map) => map.at(d, rough),
        }
    }

    /// As [`Self::light`] for one of many rays that together see all directions. A little
    /// blurred, so that few rays do for the bright sky next to the sun.
    pub fn sample(&self, d: Vec3) -> Vec3 {
        match self {
            Around::Sky(map) => map.at(d, 0.25),
            _ => self.light(d, 1.0),
        }
    }
}

fn studio(d: Vec3, rough: f32) -> Vec3 {
    let edge = 0.05 + rough * 0.6;
    let sky = Vec3::new(0.55, 0.57, 0.6).lerp(Vec3::new(0.8, 0.82, 0.85), d.y.clamp(0.0, 1.0));
    let t = ((d.y + edge) / (2.0 * edge)).clamp(0.0, 1.0);
    let mut c = Vec3::new(0.32, 0.31, 0.3).lerp(sky, t * t * (3.0 - 2.0 * t));
    for (dir, radius2, power) in [
        (Vec3::new(0.3, 1.0, 0.4), 0.06, 7.0),
        (Vec3::new(-1.0, 0.3, 0.2), 0.03, 4.0),
        (Vec3::new(1.0, 0.25, -0.3), 0.03, 3.0),
        (Vec3::new(0.0, 0.2, 1.0), 0.08, 1.5),
    ] {
        let w: f32 = radius2 + rough * rough * 0.9;
        c += power * (radius2 / w) * ((d.dot(dir.normalize()) - 1.0) / w).exp();
    }
    c
}

/// Row (0 to 1 from the zenith down) of a height in radians, and back.
fn row(height: f32) -> f32 {
    0.5 - 0.5
        * (height.abs() / std::f32::consts::FRAC_PI_2)
            .sqrt()
            .copysign(height)
}
fn height(row: f32) -> f32 {
    let t = 1.0 - 2.0 * row;
    t * t.abs() * std::f32::consts::FRAC_PI_2
}

/// Direction to the middle of a texel, and the solid angle it covers.
fn texel(size: [usize; 2], x: usize, y: usize) -> (Vec3, f32) {
    let turn = std::f32::consts::TAU / size[0] as f32;
    let at = |y: f32| height(y / size[1] as f32);
    let (s, c) = ((x as f32 + 0.5) * turn - std::f32::consts::PI).sin_cos();
    let (up, flat) = at(y as f32 + 0.5).sin_cos();
    let area = (at(y as f32).sin() - at(y as f32 + 1.0).sin()) * turn;
    (Vec3::new(c * flat, up, s * flat), area)
}

impl SkyMap {
    /// The sky around `sun`, made brighter or darker as that light is. The ground below is
    /// `ground` (its colour), lit by both.
    pub fn new(sun: &RenderLight, ground: Vec3) -> SkyMap {
        let to_sun = -sun.sun_dir().unwrap_or(DVec3::NEG_Y);
        let sky = Sky::new(to_sun);
        let clear = sky.sunlight.max_element();
        let scale = if to_sun.y > 0.0 {
            (sun.intensity / clear.max(1.0)).min(10.0)
        } else {
            1.0
        };
        let direct = DVec3::from_array(sun.color) * (sun.intensity * to_sun.y.max(0.0));
        let below = ground * ((direct + sky.skylight * scale) / std::f64::consts::PI).as_vec3();
        let mut data = vec![[0.0; 4]; SIZE[0] * SIZE[1]];
        let sharp = par::map(SHARP[1] / 2 + 1, |y| {
            (0..SHARP[0])
                .map(|x| {
                    let (d, _) = texel(SHARP, x, y.min(SHARP[1] / 2 - 1));
                    (sky.radiance(d.as_dvec3()) * scale).as_vec3()
                })
                .collect::<Vec<_>>()
        });
        for y in 0..SHARP[1] {
            for x in 0..SHARP[0] {
                let seen = sharp[y.min(SHARP[1] / 2)][x];
                // The ground gets lost in the haze towards the horizon.
                let deep = (-height((y as f32 + 0.5) / SHARP[1] as f32) / 0.03).clamp(0.0, 1.0);
                let c = seen.lerp(below, deep * deep * (3.0 - 2.0 * deep));
                data[y * SIZE[0] + x] = c.extend(1.0).to_array();
            }
        }
        // Each copy averages a small version of the sky over the lobe of its roughness.
        let (by, small) = (SHARP[0] / BLURRED[0], BLURRED[0] * BLURRED[1]);
        let from: Vec<(Vec3, f32, Vec3)> = (0..small)
            .map(|i| {
                let (x, y) = (i % BLURRED[0], i / BLURRED[0]);
                let mut sum = Vec3::ZERO;
                let mut areas = 0.0;
                for k in 0..by * by {
                    let (x, y) = (x * by + k % by, y * by + k / by);
                    let area = texel(SHARP, x, y).1;
                    sum += Vec3::from_slice(&data[y * SIZE[0] + x][..3]) * area;
                    areas += area;
                }
                (texel(BLURRED, x, y).0, areas, sum)
            })
            .collect();
        for level in 0..4 {
            let rough = (level + 1) as f32 * 0.25;
            let mut done = par::map(small, |i| {
                let (d, _) = texel(BLURRED, i % BLURRED[0], i / BLURRED[0]);
                let (mut sum, mut all) = (Vec3::ZERO, 0.0);
                for (dir, area, light) in &from {
                    let cos = d.dot(*dir);
                    if cos <= 0.0 {
                        continue;
                    }
                    let w = if level == 3 {
                        cos
                    } else {
                        // GGX seen along the normal; the half vector is half as far off.
                        let a2 = rough.powi(4);
                        let h2 = 0.5 * (1.0 + cos);
                        cos * (a2 / (h2 * (a2 - 1.0) + 1.0)).powi(2)
                    };
                    sum += *light * w;
                    all += w * area;
                }
                sum / all.max(1e-12)
            });
            // Around the poles every column means the same direction.
            for row in [0, BLURRED[1] - 1] {
                let row = &mut done[row * BLURRED[0]..][..BLURRED[0]];
                let mean = row.iter().sum::<Vec3>() / BLURRED[0] as f32;
                row.fill(mean);
            }
            for (i, c) in done.iter().enumerate() {
                let (x, y) = (i % BLURRED[0] + level * BLURRED[0], i / BLURRED[0]);
                data[(SHARP[1] + y) * SIZE[0] + x] = c.extend(1.0).to_array();
            }
        }
        let lux = (sky.skylight * scale).dot(DVec3::new(0.2126, 0.7152, 0.0722));
        let level = lux + sun.intensity * to_sun.y.max(0.0);
        SkyMap {
            data,
            #[cfg(test)]
            lux,
            key: (level * sun.intensity.max(level)).sqrt(),
        }
    }

    fn level(&self, d: Vec3, level: usize) -> Vec3 {
        let (size, x0, y0) = match level {
            0 => (SHARP, 0, 0),
            n => (BLURRED, (n - 1) * BLURRED[0], SHARP[1]),
        };
        let flat = (d.x * d.x + d.z * d.z).sqrt();
        let u = d.z.atan2(d.x) / std::f32::consts::TAU + 0.5;
        let x = u * size[0] as f32 - 0.5;
        let y = (row(d.y.atan2(flat)) * size[1] as f32 - 0.5).clamp(0.0, size[1] as f32 - 1.0);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let at = |i: usize, j: usize| {
            let i = (x.floor() as i64 + i as i64).rem_euclid(size[0] as i64) as usize;
            let j = (y as usize + j).min(size[1] - 1);
            Vec3::from_slice(&self.data[(y0 + j) * SIZE[0] + x0 + i][..3])
        };
        let across = |j| at(0, j).lerp(at(1, j), fx);
        across(0).lerp(across(1), fy)
    }

    pub fn at(&self, d: Vec3, rough: f32) -> Vec3 {
        let l = rough.clamp(0.0, 1.0) * 4.0;
        let i = (l as usize).min(3);
        self.level(d, i).lerp(self.level(d, i + 1), l - i as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prep::LightKind;

    fn map(lux: f64) -> SkyMap {
        let sun = RenderLight {
            kind: LightKind::Directional(DVec3::new(-0.5, -0.7, -0.5).normalize()),
            color: [1.0; 3],
            intensity: lux,
            range: None,
            radius: 0.0,
            shadows: true,
            key_lux: lux,
        };
        SkyMap::new(&sun, Vec3::splat(0.4))
    }

    #[test]
    fn the_blurred_sky_lights_level_ground_as_the_sky_does() {
        let m = map(100_000.0);
        let up = m.at(Vec3::Y, 1.0) * std::f32::consts::PI;
        let lux = up.dot(Vec3::new(0.2126, 0.7152, 0.0722)) as f64;
        assert!((lux / m.lux - 1.0).abs() < 0.03, "{lux} {}", m.lux);
        // A tenth of the sun, a tenth of the sky.
        assert!((map(10_000.0).lux * 10.0 / m.lux - 1.0).abs() < 1e-9);
    }

    #[test]
    fn it_goes_around_without_a_seam() {
        let m = map(100_000.0);
        for rough in [0.0, 0.25, 0.6, 1.0] {
            for y in [-0.5, 0.0, 0.3, 0.999] {
                let a = m.at(Vec3::new(-1.0, y, 1e-4).normalize(), rough);
                let b = m.at(Vec3::new(-1.0, y, -1e-4).normalize(), rough);
                assert!(
                    (a - b).abs().max_element() < 0.02 * a.max_element(),
                    "{a} {b}"
                );
            }
        }
        assert!((height(row(0.3)) - 0.3).abs() < 1e-5 && (height(row(-1.2)) + 1.2).abs() < 1e-5);
    }
}
