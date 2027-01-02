//! What surrounds the scene: nothing, a grey, a studio, the sky, or a photo.

use engine3d_protocol::Hdri;
use engine3d_scene::sky::Sky;
use glam::{DVec3, Vec3};

use crate::clouds::Field;
use crate::par;
use crate::photo::{turned, Photo};
use crate::prep::{LightKind, RenderLight};

/// The table: the sky as it is, and below it four blurred copies side by side. In each the
/// columns go around and the rows from the zenith down, finer near the horizon.
const SHARP: [usize; 2] = [256, 128];
const BLURRED: [usize; 2] = [64, 32];
/// The sharp part where there are clouds.
const CLOUDED: [usize; 2] = [4096, 1024];
/// Sky seen from the scene, in cd/m2.
pub struct SkyMap {
    pub data: Vec<[f32; 4]>,
    /// Size of the sharp part of the table.
    sharp: [usize; 2],
    /// Lux on level ground by the sky alone.
    #[cfg(test)]
    lux: f64,
    /// Lux to expose for: midway between what faces the sun and level ground, which a low sun
    /// hardly reaches.
    pub key: f64,
    /// Set for a photo.
    pub photo: Option<PhotoPart>,
}

/// What a photo adds.
pub struct PhotoPart {
    /// Direction to the sun that was in it.
    pub to_sun: Option<Vec3>,
    /// Colour of its land, and the radiance of that where nothing keeps light off it.
    pub ground: Vec3,
    pub open: Vec3,
}

/// What light comes from around the scene.
#[derive(Clone, Copy)]
pub enum Around<'a> {
    None,
    Flat,
    Studio,
    Sky(&'a SkyMap),
}

impl<'a> Around<'a> {
    pub fn photo(&self) -> Option<&'a PhotoPart> {
        match self {
            Around::Sky(map) => map.photo.as_ref(),
            _ => None,
        }
    }

    /// Its number in the shader.
    pub fn code(&self) -> f32 {
        match self {
            Around::None => 0.0,
            Around::Flat => 1.0,
            Around::Studio => 2.0,
            Around::Sky(_) => 3.0,
        }
    }

    /// Angular radius of suns: a large lamp in a studio; in the open little more than the real
    /// one's 0.0047, or shadows of trees and houses would be blurs.
    pub fn sun_width(&self) -> f32 {
        match self {
            Around::Sky(_) => 0.007,
            _ => 0.02,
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

    /// How much of the sky no cloud hides.
    pub fn open(&self, d: Vec3) -> f32 {
        match self {
            Around::Sky(map) => map.open(d),
            _ => 1.0,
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

/// `y.atan2(x)` to a hundred-thousandth, asked for every ray that meets nothing.
pub(crate) fn angle(y: f32, x: f32) -> f32 {
    let (a, b) = (x.abs(), y.abs());
    let t = a.min(b) / a.max(b).max(f32::MIN_POSITIVE);
    let q = t * t;
    // Abramowitz and Stegun, 4.4.49.
    let c = [
        0.002_866_225_7,
        -0.016_165_737,
        0.042_909_61,
        -0.075_289_64,
        0.106_562_64,
        -0.142_089,
        0.199_935_51,
        -0.333_331_45,
        1.0,
    ];
    let r = t * c.iter().fold(0.0, |sum, k| sum * q + k);
    let r = if b > a {
        std::f32::consts::FRAC_PI_2 - r
    } else {
        r
    };
    let r = if x < 0.0 { std::f32::consts::PI - r } else { r };
    r.copysign(y)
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

/// Fill in the four blurred copies below the `sharp` table.
fn blur(data: &mut [[f32; 4]], sharp: [usize; 2]) {
    // Each copy averages a small version of the sky over the lobe of its roughness.
    let by = [sharp[0] / BLURRED[0], sharp[1] / BLURRED[1]];
    let small = BLURRED[0] * BLURRED[1];
    let from: Vec<(Vec3, f32, Vec3)> = (0..small)
        .map(|i| {
            let (x, y) = (i % BLURRED[0], i / BLURRED[0]);
            let mut sum = Vec3::ZERO;
            let mut areas = 0.0;
            for k in 0..by[0] * by[1] {
                let (x, y) = (x * by[0] + k % by[0], y * by[1] + k / by[0]);
                let area = texel(sharp, x, y).1;
                sum += Vec3::from_slice(&data[y * sharp[0] + x][..3]) * area;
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
            data[(sharp[1] + y) * sharp[0] + x] = c.extend(1.0).to_array();
        }
    }
}

/// How much brighter the sky is than on a clear day, for a sun that is.
fn scale(sun: &RenderLight, to_sun: DVec3, sky: &Sky) -> f64 {
    if to_sun.y > 0.0 {
        (sun.intensity / sky.sunlight.max_element().max(1.0)).min(10.0)
    } else {
        1.0
    }
}

/// How far the clouds hide the sun: 1 where they leave no gap.
pub fn closed(of: &engine3d_runtime::Clouds) -> f64 {
    let heaps = of.kind == engine3d_runtime::CloudKind::Heaps;
    f64::from(u8::from(heaps)) * ((of.cover - 0.9) / 0.08).clamp(0.0, 1.0)
}

/// The light to expose for, and the lux of the sky on level ground.
fn key(sun: &RenderLight, to_sun: DVec3, skylight: DVec3) -> (f64, f64) {
    let lux = skylight.dot(DVec3::new(0.2126, 0.7152, 0.0722));
    let level = lux + sun.intensity * to_sun.y.max(0.0);
    ((level * sun.intensity.max(level)).sqrt(), lux)
}

impl SkyMap {
    /// The sky around `sun`, made brighter or darker as that light is. The ground below is
    /// `ground` (its colour), lit by both.
    /// Moonlight makes a sky as sunlight does, only that much darker.
    pub fn new(
        sun: &RenderLight,
        moon: Option<&RenderLight>,
        ground: Vec3,
        clouds: Option<&engine3d_runtime::Clouds>,
    ) -> SkyMap {
        let to_sun = -sun.sun_dir().unwrap_or(DVec3::NEG_Y);
        let sky = Sky::new(to_sun);
        let scale = scale(sun, to_sun, &sky);
        let night = moon.map(|m| {
            let to_moon = -m.sun_dir().unwrap_or(DVec3::NEG_Y);
            let sky = Sky::new(to_moon);
            // The eye sees it blue, and dimmer than what the moon shines on.
            let scale = self::scale(m, to_moon, &sky) * DVec3::new(0.3, 0.42, 0.6);
            (sky, scale)
        });
        let falls = |l: &RenderLight| {
            let up = -l.sun_dir().map_or(0.0, |d| d.y);
            DVec3::from_array(l.color) * (l.intensity * up.max(0.0))
        };
        let direct = falls(sun) + moon.map_or(DVec3::ZERO, falls);
        let skylight = night
            .as_ref()
            .map_or(DVec3::ZERO, |(sky, scale)| sky.skylight * *scale);
        let skylight = skylight + sky.skylight * scale;
        let below = ground * ((direct + skylight) / std::f64::consts::PI).as_vec3();
        let mut data = vec![[0.0; 4]; SHARP[0] * (SHARP[1] + BLURRED[1])];
        let sharp = par::map(SHARP[1] / 2 + 1, |y| {
            (0..SHARP[0])
                .map(|x| {
                    let (d, _) = texel(SHARP, x, y.min(SHARP[1] / 2 - 1));
                    let d = d.as_dvec3();
                    let more = night.as_ref().map(|(sky, scale)| sky.radiance(d) * *scale);
                    (sky.radiance(d) * scale + more.unwrap_or(DVec3::ZERO)).as_vec3()
                })
                .collect::<Vec<_>>()
        });
        for y in 0..SHARP[1] {
            for x in 0..SHARP[0] {
                let seen = sharp[y.min(SHARP[1] / 2)][x];
                // The ground gets lost in the haze towards the horizon.
                let deep = (-height((y as f32 + 0.5) / SHARP[1] as f32) / 0.03).clamp(0.0, 1.0);
                let c = seen.lerp(below, deep * deep * (3.0 - 2.0 * deep));
                data[y * SHARP[0] + x] = c.extend(1.0).to_array();
            }
        }
        let mut sharp = SHARP;
        if let Some(of) = clouds.filter(|c| c.cover > 0.0) {
            let whole = |l: &RenderLight| DVec3::from_array(l.color) * l.intensity;
            // Lit by whichever is up. A sun just below the ground still reaches them.
            let after = (1.0 + to_sun.y * 12.0).clamp(0.0, 1.0);
            let (dir, shines) = match moon {
                Some(m) if to_sun.y < -0.08 => {
                    (-m.sun_dir().unwrap_or(DVec3::NEG_Y), whole(m) * 0.5)
                }
                _ => (to_sun, whole(sun) * after),
            };
            let field = Field::new(of, dir.normalize(), shines, skylight);
            let clear = SkyMap {
                data,
                sharp,
                #[cfg(test)]
                lux: 0.0,
                key: 0.0,
                photo: None,
            };
            sharp = CLOUDED;
            let closed = closed(of) as f32;
            let rows = par::map(sharp[1], |y| {
                (0..sharp[0])
                    .map(|x| {
                        let (d, _) = texel(sharp, x, y);
                        let c = field.seen(d.as_dvec3());
                        // The sun and the moon shine as bright as they are set, so no cloud
                        // stands before them, but where all is closed.
                        let near = [Some(to_sun), moon.map(|_| dir)];
                        let near = near.into_iter().flatten().map(|s| s.as_vec3().dot(d));
                        let off = near.fold(-1.0, f32::max).clamp(-1.0, 1.0).acos();
                        let t = ((off - 0.02) / 0.1).clamp(0.0, 1.0);
                        let there = (t * t * (3.0 - 2.0 * t)).max(closed);
                        let through = 1.0 - (1.0 - c.clear as f32) * there;
                        let seen = clear.level(d, 0) * through + c.light.as_vec3() * there;
                        seen.extend(through).to_array()
                    })
                    .collect::<Vec<_>>()
            });
            data = rows.into_iter().flatten().collect();
            data.resize(sharp[0] * (sharp[1] + BLURRED[1]), [0.0; 4]);
        }
        blur(&mut data, sharp);
        let (key, _lux) = key(sun, to_sun, sky.skylight * scale);
        let key = key.max(moon.map_or(0.0, |m| m.intensity));
        let mut map = SkyMap {
            data,
            sharp,
            #[cfg(test)]
            lux: _lux,
            key,
            photo: None,
        };
        if let Some(closed) = clouds.map(closed).filter(|c| *c > 0.0) {
            // No sun to expose for, only what comes down through the clouds.
            let up = map.at(Vec3::Y, 1.0).dot(Vec3::new(0.2126, 0.7152, 0.0722));
            let lux = f64::from(up) * std::f64::consts::PI;
            map.key = key * (1.0 - closed) + lux * closed;
        }
        map
    }

    /// Lux on level ground under such a sun: unlike the [`key`](Self::key) it never rises
    /// while the sun sinks.
    pub fn level_under(sun: &RenderLight, moon: Option<&RenderLight>) -> f64 {
        let to_sun = -sun.sun_dir().unwrap_or(DVec3::NEG_Y);
        let sky = Sky::new(to_sun);
        let lux = key(sun, to_sun, sky.skylight * scale(sun, to_sun, &sky)).1;
        let level = lux + sun.intensity * to_sun.y.max(0.0);
        level.max(moon.map_or(0.0, |m| m.intensity))
    }

    /// A photo all around, as `h` places it, and the sun that was taken out of it.
    pub fn of_photo(photo: &Photo, h: &Hdri, max: usize) -> (SkyMap, Option<RenderLight>) {
        let turn = h.turn_deg.unwrap_or(0.0);
        let wide = photo
            .width()
            .next_multiple_of(BLURRED[0])
            .clamp(SHARP[0], max);
        // Blocks of it make up a texel of the blurred copies.
        let wide = (wide / BLURRED[0]).next_power_of_two() * BLURRED[0];
        let sharp = [wide, wide / 2];
        let rows = par::map(sharp[1], |y| {
            (0..sharp[0])
                .map(|x| photo.at(turned(texel(sharp, x, y).0, -turn)))
                .collect::<Vec<_>>()
        });
        let weigh = Vec3::new(0.2126, 0.7152, 0.0722);
        let mut sky = 0.0f64;
        for (y, row) in rows.iter().enumerate().take(sharp[1] / 2) {
            for (x, c) in row.iter().enumerate() {
                let (d, area) = texel(sharp, x, y);
                sky += f64::from(c.dot(weigh) * d.y * area);
            }
        }
        let sun = photo.sun.map(|(d, c)| (turned(d, turn), c));
        let sunlight = |c: Vec3| f64::from(c.dot(weigh));
        let on_ground = sun.map_or(0.0, |(d, c)| sunlight(c) * f64::from(d.y.max(0.0)));
        let lux = h.lux.unwrap_or(match (h.color, sun) {
            // A watt has 683 lumens.
            (Some(_), _) => sky * 683.0,
            (_, Some(_)) => 50_000.0,
            _ => 1000.0,
        });
        let scale = lux / (sky + on_ground).max(1e-9);
        let mut data = vec![[0.0; 4]; sharp[0] * (sharp[1] + BLURRED[1])];
        for (to, c) in data.iter_mut().zip(rows.iter().flatten()) {
            *to = (*c * scale as f32).extend(1.0).to_array();
        }
        blur(&mut data, sharp);
        let light = sun.map(|(d, c)| {
            // The strength of a light is that of its strongest colour.
            let top = f64::from(c.max_element());
            RenderLight {
                kind: LightKind::Directional(-d.as_dvec3().normalize()),
                color: (c.as_dvec3() / top).to_array(),
                intensity: top * scale,
                range: None,
                radius: 0.0,
                shadows: true,
                key_lux: top * scale,
                moon: None,
                link: Default::default(),
                shape: None,
            }
        });
        let facing = sun.map_or(0.0, |(_, c)| sunlight(c) * scale);
        let mut map = SkyMap {
            data,
            sharp,
            #[cfg(test)]
            lux: sky * scale,
            key: (lux * facing.max(lux)).sqrt(),
            photo: Some(PhotoPart {
                to_sun: sun.map(|(d, _)| d),
                ground: Vec3::ZERO,
                open: Vec3::ZERO,
            }),
        };
        // The land in the photo: what it sends up of the light that falls on it.
        let sunlight = sun.map_or(Vec3::ZERO, |(d, c)| c * (d.y.max(0.0) * scale as f32));
        let light_on_it = map.at(Vec3::Y, 1.0) + sunlight / std::f32::consts::PI;
        let ground = (map.at(Vec3::NEG_Y, 1.0) / light_on_it.max(Vec3::splat(1e-9)))
            .clamp(Vec3::splat(0.05), Vec3::splat(0.8));
        if let Some(p) = &mut map.photo {
            p.ground = ground;
            p.open = ground * light_on_it;
        }
        (map, light)
    }

    pub fn size(&self) -> [usize; 2] {
        [self.sharp[0], self.sharp[1] + BLURRED[1]]
    }

    /// How much of the sky no cloud hides.
    fn open(&self, d: Vec3) -> f32 {
        self.whole(d, 0).w
    }

    fn level(&self, d: Vec3, level: usize) -> Vec3 {
        self.whole(d, level).truncate()
    }

    fn whole(&self, d: Vec3, level: usize) -> glam::Vec4 {
        self.found(SkyMap::place(d), level)
    }

    /// Where a direction is, both ways from 0 to 1.
    fn place(d: Vec3) -> (f32, f32) {
        let flat = (d.x * d.x + d.z * d.z).sqrt();
        let u = angle(d.z, d.x) / std::f32::consts::TAU + 0.5;
        (u, row(angle(d.y, flat)))
    }

    fn found(&self, (u, v): (f32, f32), level: usize) -> glam::Vec4 {
        let (size, x0, y0) = match level {
            0 => (self.sharp, 0, 0),
            n => (BLURRED, (n - 1) * BLURRED[0], self.sharp[1]),
        };
        let x = u * size[0] as f32 - 0.5;
        let y = (v * size[1] as f32 - 0.5).clamp(0.0, size[1] as f32 - 1.0);
        // The places on both sides, which are neighbours across the seam too.
        let left = x as i32 - i32::from(x < 0.0);
        let (fx, fy) = (x - left as f32, y - y as usize as f32);
        let round = |i: i32| match i {
            i if i < 0 => size[0] - 1,
            i if i as usize >= size[0] => 0,
            i => i as usize,
        };
        let (left, right) = (round(left), round(left + 1));
        let across = |j: usize| {
            let row = (y0 + (y as usize + j).min(size[1] - 1)) * self.sharp[0] + x0;
            let at = |i| glam::Vec4::from_array(self.data[row + i]);
            at(left).lerp(at(right), fx)
        };
        across(0).lerp(across(1), fy)
    }

    pub fn at(&self, d: Vec3, rough: f32) -> Vec3 {
        let l = rough.clamp(0.0, 1.0) * 4.0;
        let i = (l as usize).min(3);
        let at = SkyMap::place(d);
        let [a, b] = [i, i + 1].map(|i| self.found(at, i).truncate());
        a.lerp(b, l - i as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_are_as_the_library_has_them() {
        for i in 0..100_000 {
            let t = i as f32 * std::f32::consts::TAU / 1e5;
            let r = 10f32.powi(i % 9 - 4);
            let (y, x) = (t.sin() * r, t.cos() * r);
            let off = (angle(y, x) - y.atan2(x)).abs();
            assert!(off < 2e-6, "{y} {x}: {off}");
        }
        assert_eq!(angle(0.0, 0.0), 0.0);
        assert_eq!(angle(1.0, 0.0), std::f32::consts::FRAC_PI_2);
    }

    fn map(lux: f64) -> SkyMap {
        let sun = RenderLight {
            kind: LightKind::Directional(DVec3::new(-0.5, -0.7, -0.5).normalize()),
            color: [1.0; 3],
            intensity: lux,
            range: None,
            radius: 0.0,
            shadows: true,
            key_lux: lux,
            moon: None,
            link: Default::default(),
            shape: None,
        };
        SkyMap::new(&sun, None, Vec3::splat(0.4), None)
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
