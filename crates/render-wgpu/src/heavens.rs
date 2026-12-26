//! Sun, moon and stars as they are seen: in the sky (numbers for shader.wgsl) and, worked out
//! here in the same way, in mirrors, on water and through glass.

use glam::{Vec2, Vec3, Vec4};

use crate::prep::{brightest_moon, strongest_sun, RenderLight};
use crate::sky::Around;

/// What stands in the sky.
#[derive(Debug, Clone, Copy, Default)]
pub struct Heavens {
    /// Direction to the sun and its light, if it shows.
    pub sun: Option<(Vec3, Vec3)>,
    /// How much of the stars is seen.
    pub stars: f32,
    /// The light that is the moon, if that shows.
    pub moon: Option<usize>,
    /// Direction to the moon, and the share of it that is lit (0: no moon).
    pub moon_dir: Vec4,
    /// Its colour as shown, and its size.
    pub moon_color: Vec4,
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash3(p: Vec3) -> Vec3 {
    let fract = |v: Vec3| v - v.floor();
    let mut q = fract(p * Vec3::new(0.1031, 0.1030, 0.0973));
    q += q.dot(Vec3::new(q.y, q.x, q.z) + 33.33);
    fract((Vec3::new(q.x, q.x, q.y) + Vec3::new(q.y, q.x, q.x)) * Vec3::new(q.z, q.y, q.x))
}

fn soft_noise(p: Vec3) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let mut sum = 0.0;
    for k in 0..8u32 {
        let c = Vec3::new((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32);
        let w = (1.0 - u) * (1.0 - c) + u * c;
        sum += w.x * w.y * w.z * hash3(i + c + 71.0).x;
    }
    sum
}

fn stars(d: Vec3, px: f32, cells: f32, share: f32) -> Vec3 {
    let a = d.abs();
    let side = |up: bool| if up { 2.0 } else { 1.0 };
    let (uv, face) = if a.y >= a.x && a.y >= a.z {
        (Vec2::new(d.x, d.z) / a.y, 2.0 + side(d.y > 0.0))
    } else if a.z >= a.x {
        (Vec2::new(d.x, d.y) / a.z, 4.0 + side(d.z > 0.0))
    } else {
        (Vec2::new(d.y, d.z) / a.x, side(d.x > 0.0))
    };
    let at = uv * cells;
    let cell = at.floor();
    let h = hash3((cell + 200.0).extend(face * 17.0 + cells));
    if h.z > share {
        return Vec3::ZERO;
    }
    let r = hash3((cell + 500.0).extend(face * 31.0 + cells));
    let off = (at - cell - 0.2 - 0.6 * Vec2::new(h.x, h.y)) / cells * a.max_element();
    let size = (px * 0.8).max(0.0007);
    let near = (-off.length_squared() / (size * size)).exp();
    let bright = 0.1 + 0.9 * r.x.powi(4);
    Vec3::new(1.0, 0.8, 0.6).lerp(Vec3::new(0.75, 0.86, 1.0), r.y) * bright * near
}

fn night_sky(d: Vec3, px: f32) -> Vec3 {
    let clear = smoothstep(0.0, 0.25, d.y);
    let across = d.dot(Vec3::new(0.55, 0.45, -0.7).normalize());
    let band = (-across * across * 22.0).exp();
    let cloud = soft_noise(d * 5.0) * 0.6 + soft_noise(d * 13.0) * 0.4;
    let milky = band * smoothstep(0.3, 0.8, cloud);
    let mut c = stars(d, px, 15.0, 0.45) * 2.2 + stars(d, px, 45.0, 0.25 + 0.6 * milky) * 0.8;
    c += Vec3::new(0.034, 0.036, 0.048) * milky;
    c * clear + Vec3::new(0.0022, 0.0038, 0.0085) * (1.4 - 0.7 * d.y)
}

impl Heavens {
    pub fn new(lights: &[RenderLight], around: &Around, exposure: f64) -> Heavens {
        let mut out = Heavens::default();
        let photo = around.photo();
        let suns = lights.iter().filter(|l| l.is_sun());
        let suns = suns.filter_map(|l| Some((l, l.sun_dir()?)));
        // A photo shows only its own.
        let suns = suns.filter(|(_, d)| {
            photo.is_none_or(|p| p.to_sun.is_some_and(|s| s.dot(-d.as_vec3()) > 0.999_999))
        });
        if let Some((l, d)) = suns.max_by(|a, b| a.0.intensity.total_cmp(&b.0.intensity)) {
            // Half a degree wide.
            let bright = l.intensity / 6.8e-5 * exposure;
            let color = l.color.map(|c| (c * bright).min(1e6) as f32);
            out.sun = Some(((-d).as_vec3(), Vec3::from_array(color)));
        }
        if around.code() < 2.5 || photo.is_some() {
            return out;
        }
        let sun = strongest_sun(lights).and_then(RenderLight::sun_dir);
        let low = sun.map_or(0.0, |d| d.y.clamp(-1.0, 1.0).asin().to_degrees());
        // The first stars show when the sun is four degrees down.
        let dark = ((low - 4.0) / 9.0).clamp(0.0, 1.0);
        let dark = dark * dark * (3.0 - 2.0 * dark);
        out.stars = dark as f32;
        if let Some((l, m, d)) =
            brightest_moon(lights).and_then(|l| Some((l, l.moon?, l.sun_dir()?)))
        {
            out.moon = lights.iter().position(|o| std::ptr::eq(o, l));
            // Stars close to a bright moon's light are lost in it.
            out.stars *= 1.0 - 0.5 * m.lit.abs() as f32;
            out.moon_dir = (-d).as_vec3().extend(m.lit as f32);
            // As bright as grey rock in the sun, but by night no brighter than can be shown
            // with its spots.
            let shown = (4000.0 * exposure).min(0.95);
            let blue = glam::DVec3::new(0.62, 0.78, 1.0);
            let color = glam::DVec3::from_array(l.color) / blue;
            let color = color / color.max_element() * shown;
            out.moon_color = color.as_vec3().extend(m.size as f32);
        }
        out
    }

    /// The light `sky` from direction `d` with sun, moon and stars in it: `fs_sky`. `px`: how
    /// wide a pixel is; `open`: how much of the sky no cloud hides; `sun`: whether it shows.
    pub fn seen(&self, sky: Vec3, d: Vec3, px: f32, open: f32, sun: bool) -> Vec3 {
        if d.y <= 0.0 {
            return sky;
        }
        let mut more = Vec3::ZERO;
        if self.stars > 0.0 {
            more = night_sky(d, px) * self.stars * open;
        }
        if self.moon_dir.w != 0.0 && open > 0.02 {
            let m = self.moon_dir.truncate();
            let side = Vec3::new(0.0, 1.0, 0.0001).cross(m).normalize_or_zero();
            let radius = 0.00465 * self.moon_color.w;
            let color = self.moon_color.truncate();
            let p = Vec2::new(-d.dot(side), d.dot(m.cross(side))) / radius;
            let away = if d.dot(m) > 0.0 { p.length() } else { 1e6 };
            let cover = 1.0 - smoothstep(-px, px, (away - 1.0) * radius);
            let lit = self.moon_dir.w.abs();
            if cover > 0.0 {
                let n = p.extend((1.0 - away * away).max(0.0).sqrt());
                let turn = (2.0 * lit - 1.0).clamp(-1.0, 1.0).acos() * self.moon_dir.w.signum();
                let light = n.dot(Vec3::new(turn.sin(), 0.0, turn.cos()));
                let day = smoothstep(-0.02, 0.18 + 0.25 * (1.0 - lit), light);
                let spots = soft_noise(n * 1.7 + 3.0) * 0.6
                    + soft_noise(n * 4.0) * 0.28
                    + soft_noise(n * 11.0) * 0.12;
                let rock = 1.0 - 0.55 * smoothstep(0.42, 0.62, spots);
                more = more.lerp(color * (rock * day).max(0.012 + 0.043 * lit), cover);
            }
            let glow = 0.06 * lit / (1.0 + away * away * 0.4);
            more += color * glow * (1.0 - cover);
        }
        let mut c = sky + more;
        if let Some((to, light)) = self.sun.filter(|_| sun) {
            let off = (d - to).length();
            c = c.lerp(light, (1.0 - smoothstep(-px, px, off - 0.00465)) * open);
        }
        c
    }
}
