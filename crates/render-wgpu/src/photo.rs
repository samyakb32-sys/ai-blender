//! A photo of real surroundings (HDRI): reads the file and takes the sun out of it.
//!
//! A sun in a photo is a few very bright pixels. Left there it would light the scene without
//! sharp shadows, so its light moves to a directional light and the pixels are filled in with
//! the sky next to them.

use std::io::Cursor;

use engine3d_protocol::{ErrorCode, ErrorInfo};
use glam::{DVec3, Vec3};
use image::ImageDecoder;

use crate::par;

/// Widest photo read. Twice as wide as anything this renders sharply.
const MAX_WIDTH: u32 = 16384;
/// A photo is used at most this wide.
const WIDTH: usize = 2048;
/// Angular radius (radians) within which the light of a sun is collected, and of the ring
/// around it that shows the sky without it.
const SUN: f32 = 0.05;
const RING: f32 = 0.09;

/// Radiance all around, in the units of the file. Columns go around from straight behind
/// (+Z) over the left (-X), rows from the top down in equal angles.
pub struct Photo {
    size: [usize; 2],
    data: Vec<Vec3>,
    /// Direction to the sun and its light on a surface facing it.
    pub sun: Option<(Vec3, Vec3)>,
}

/// Direction to a point of the photo; `u` and `v` go from 0 to 1.
fn direction(u: f32, v: f32) -> Vec3 {
    let (s, c) = ((u - 0.5) * std::f32::consts::TAU).sin_cos();
    let (flat, up) = (v * std::f32::consts::PI).sin_cos();
    Vec3::new(s * flat, up, -c * flat)
}

fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

impl Photo {
    /// Read a Radiance (.hdr) or OpenEXR (.exr) file. `find_sun` takes a sun out of it.
    pub fn read(bytes: &[u8], find_sun: bool) -> Result<Photo, ErrorInfo> {
        let bad = |m: String| {
            ErrorInfo::new(ErrorCode::InvalidValue, m).with_hint(
                "Use a panorama twice as wide as high, .hdr or .exr. Free ones (CC0): polyhaven.com/hdris, 1k or 2k is enough.",
            )
        };
        let format = match image::guess_format(bytes) {
            Ok(f @ (image::ImageFormat::Hdr | image::ImageFormat::OpenExr)) => f,
            _ => return Err(bad("the photo is not a .hdr or .exr file".into())),
        };
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_WIDTH);
        limits.max_image_height = Some(MAX_WIDTH / 2);
        // 16k by 8k in 16-byte pixels.
        limits.max_alloc = Some(2 << 30);
        reader.limits(limits);
        let decoder = reader
            .into_decoder()
            .map_err(|e| bad(format!("cannot read the photo: {e}")))?;
        let (w, h) = decoder.dimensions();
        if !(16..=MAX_WIDTH).contains(&w) || w != h * 2 {
            return Err(bad(format!(
                "the photo is {w}x{h}; a panorama is twice as wide as high and 16 to {MAX_WIDTH} wide"
            )));
        }
        let img = image::DynamicImage::from_decoder(decoder)
            .map_err(|e| bad(format!("cannot read the photo: {e}")))?
            .into_rgb32f();
        let clean = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1e9)
            } else {
                0.0
            }
        };
        let mut photo = Photo {
            size: [w as usize, h as usize],
            data: img
                .as_raw()
                .chunks_exact(3)
                .map(|c| Vec3::new(clean(c[0]), clean(c[1]), clean(c[2])))
                .collect(),
            sun: None,
        };
        if photo.data.iter().all(|c| *c == Vec3::ZERO) {
            return Err(bad("the photo is black".into()));
        }
        if find_sun {
            photo.sun = photo.take_sun();
        }
        while photo.size[0] > WIDTH && photo.size.iter().all(|n| n.is_multiple_of(2)) {
            photo.halve();
        }
        Ok(photo)
    }

    /// The same colour everywhere.
    pub fn even(color: [f64; 3]) -> Photo {
        let c = Vec3::from_array(color.map(|c| c as f32));
        Photo {
            size: [16, 8],
            data: vec![c; 16 * 8],
            sun: None,
        }
    }

    fn center(&self, x: usize, y: usize) -> Vec3 {
        let [w, h] = self.size;
        direction((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32)
    }

    /// Solid angle of a pixel in row `y`.
    fn area(&self, y: usize) -> f32 {
        let step = std::f32::consts::PI / self.size[1] as f32;
        ((y as f32 + 0.5) * step).sin() * step * step
    }

    /// Light on a surface facing `n`.
    fn light_on(&self, n: Vec3) -> Vec3 {
        // Few pixels do.
        let skip = (self.size[1] / 128).max(1);
        let rows = par::map(self.size[1] / skip, |j| {
            let y = j * skip;
            let mut sum = Vec3::ZERO;
            for x in (0..self.size[0]).step_by(skip) {
                sum += self.data[y * self.size[0] + x] * self.center(x, y).dot(n).max(0.0);
            }
            sum * self.area(y)
        });
        rows.iter().sum::<Vec3>() * (skip * skip) as f32
    }

    fn take_sun(&mut self) -> Option<(Vec3, Vec3)> {
        let [w, h] = self.size;
        // The brightest spot: single pixels can be noise, so look at blocks of a degree.
        let block = (w / 360).max(1);
        let spots = par::map(h / 2 / block, |j| {
            let mut best = (0.0f32, 0);
            for i in 0..w / block {
                let mut sum = 0.0;
                for k in 0..block * block {
                    sum +=
                        luminance(self.data[(j * block + k / block) * w + i * block + k % block]);
                }
                if sum > best.0 {
                    best = (sum, i);
                }
            }
            (best.0, best.1, j)
        });
        let (_, i, j) = spots.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        let middle = |k: usize| k * block + block / 2;
        let mut dir = self.center(middle(i), middle(j));
        // Pixels within an angle of `dir`.
        let near = |p: &Photo, dir: Vec3, angle: f32| -> Vec<(usize, usize, f32)> {
            let up = dir.y.clamp(-1.0, 1.0).acos();
            let row = |a: f32| (a / std::f32::consts::PI * h as f32).clamp(0.0, h as f32) as usize;
            let mut out = Vec::new();
            for y in row(up - angle)..(row(up + angle) + 1).min(h) {
                for x in 0..w {
                    let off = p.center(x, y).distance(dir);
                    if off < angle {
                        out.push((x, y, off));
                    }
                }
            }
            out
        };
        // Its middle is where the light is.
        let mut sum = Vec3::ZERO;
        for (x, y, _) in near(self, dir, SUN * 0.5) {
            sum += self.center(x, y) * (luminance(self.data[y * w + x]) * self.area(y));
        }
        dir = sum.try_normalize()?;
        let spot = near(self, dir, RING);
        let (mut around, mut area) = (Vec3::ZERO, 0.0);
        for &(x, y, off) in &spot {
            if off >= SUN {
                around += self.data[y * w + x] * self.area(y);
                area += self.area(y);
            }
        }
        let around = around / area.max(1e-12);
        let mut sun = Vec3::ZERO;
        for &(x, y, off) in &spot {
            if off < SUN {
                sun += (self.data[y * w + x] - around).max(Vec3::ZERO) * self.area(y);
            }
        }
        // It has to throw a shadow one would see; a window or a soft box is wider than this.
        let rest = luminance(self.light_on(dir)) - luminance(sun);
        if luminance(sun) < 0.4 * rest.max(1e-12) {
            return None;
        }
        for &(x, y, off) in &spot {
            if off < SUN {
                let c = &mut self.data[y * w + x];
                *c = c.min(around);
            }
        }
        Some((dir, sun))
    }

    fn halve(&mut self) {
        let [w, h] = self.size;
        let rows = par::map(h / 2, |y| {
            (0..w / 2)
                .map(|x| {
                    let at = |i: usize, j: usize| self.data[(y * 2 + j) * w + x * 2 + i];
                    (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) * 0.25
                })
                .collect::<Vec<_>>()
        });
        self.data = rows.concat();
        self.size = [w / 2, h / 2];
    }

    pub fn width(&self) -> usize {
        self.size[0]
    }

    /// Radiance from direction `d`.
    pub fn at(&self, d: Vec3) -> Vec3 {
        let [w, h] = self.size;
        let x = (d.x.atan2(-d.z) / std::f32::consts::TAU + 0.5) * w as f32 - 0.5;
        let y = d.y.clamp(-1.0, 1.0).acos() / std::f32::consts::PI * h as f32 - 0.5;
        let y = y.clamp(0.0, h as f32 - 1.0);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let at = |i: i64, j: usize| {
            let i = (x.floor() as i64 + i).rem_euclid(w as i64) as usize;
            self.data[(y as usize + j).min(h - 1) * w + i]
        };
        let across = |j| at(0, j).lerp(at(1, j), fx);
        across(0).lerp(across(1), fy)
    }
}

/// Turn a direction of the photo into one of the scene: `turn_deg` moves the middle of the
/// photo from -Z towards +X.
pub fn turned(d: Vec3, turn_deg: f64) -> Vec3 {
    glam::DQuat::from_axis_angle(DVec3::NEG_Y, turn_deg.to_radians())
        .mul_vec3(d.as_dvec3())
        .as_vec3()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A .hdr file of `w` by `w / 2` pixels.
    fn file(w: u32, color: impl Fn(Vec3) -> Vec3) -> Vec<u8> {
        let h = w / 2;
        let pixels: Vec<image::Rgb<f32>> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let at = |v: u32, n: u32| (v as f32 + 0.5) / n as f32;
                image::Rgb(color(direction(at(x, w), at(y, h))).to_array())
            })
            .collect();
        let mut out = Vec::new();
        image::codecs::hdr::HdrEncoder::new(&mut out)
            .encode(&pixels, w as usize, h as usize)
            .unwrap();
        out
    }

    #[test]
    fn a_sun_comes_out_with_its_light() {
        let to_sun = Vec3::new(0.4, 0.6, -0.5).normalize();
        let bytes = file(512, |d| {
            if d.distance(to_sun) < 0.02 {
                Vec3::new(4000.0, 3600.0, 3000.0)
            } else {
                Vec3::new(0.4, 0.6, 1.0)
            }
        });
        let photo = Photo::read(&bytes, true).unwrap();
        let (dir, light) = photo.sun.expect("a sun");
        // Under a pixel off.
        assert!(dir.distance(to_sun) < 0.008, "{dir}");
        // A disc of 0.02 radians.
        let expected = 4000.0 * std::f32::consts::PI * 0.02 * 0.02;
        assert!((light.x / expected - 1.0).abs() < 0.1, "{light} {expected}");
        // Sky where it was.
        assert!(photo.at(to_sun).distance(Vec3::new(0.4, 0.6, 1.0)) < 0.02);
        assert!(Photo::read(&bytes, false).unwrap().at(to_sun).x > 3000.0);
    }

    #[test]
    fn a_window_or_soft_box_is_no_sun() {
        let wide = |d: Vec3| {
            Vec3::splat(if d.distance(Vec3::new(0.0, 0.6, -0.8)) < 0.3 {
                50.0
            } else {
                0.2
            })
        };
        assert!(Photo::read(&file(256, wide), true).unwrap().sun.is_none());
        let even = Photo::read(&file(256, |_| Vec3::ONE), true).unwrap();
        assert!(even.sun.is_none());
        // Light on a surface under an even sky is pi times its radiance.
        assert!((even.light_on(Vec3::Y).x / std::f32::consts::PI - 1.0).abs() < 0.01);
    }

    #[test]
    fn its_middle_is_ahead_and_turns_to_the_right() {
        let bytes = file(256, |d| Vec3::splat(d.dot(Vec3::NEG_Z).max(0.1)));
        let photo = Photo::read(&bytes, true).unwrap();
        assert!(photo.at(Vec3::NEG_Z).x > 0.98);
        assert!(turned(Vec3::NEG_Z, 90.0).distance(Vec3::X) < 1e-6);
        // More right in the photo is more to the right of a camera that looks along -Z.
        assert!(direction(0.75, 0.5).distance(Vec3::X) < 1e-6);
    }

    #[test]
    fn what_is_no_panorama_is_refused() {
        let good = file(64, |_| Vec3::ONE);
        for bytes in [&b"no picture"[..], &good[..good.len() / 2], &[]] {
            assert!(Photo::read(bytes, true).is_err());
        }
        let square = {
            let mut out = Vec::new();
            let one = [image::Rgb([1.0f32; 3]); 32 * 32];
            image::codecs::hdr::HdrEncoder::new(&mut out)
                .encode(&one, 32, 32)
                .unwrap();
            out
        };
        let e = Photo::read(&square, true).err().unwrap();
        assert!(e.message.contains("32x32"), "{}", e.message);
        assert!(Photo::read(&file(64, |_| Vec3::ZERO), true).is_err());
    }

    /// Damaged files are refused or read, never a crash.
    #[test]
    fn damaged_files_do_no_harm() {
        let hdr = file(64, |d| d.abs());
        let mut exr = Vec::new();
        let picture = image::load_from_memory(&hdr).unwrap();
        picture
            .write_to(&mut Cursor::new(&mut exr), image::ImageFormat::OpenExr)
            .unwrap();
        assert!(Photo::read(&exr, true).is_ok());
        let mut seed = 7u64;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for round in 0..1500 {
            let mut bytes = if round % 2 == 0 {
                hdr.clone()
            } else {
                exr.clone()
            };
            // Most damage to the header, where the sizes are.
            for _ in 0..1 + next(4) {
                let reach = if next(3) > 0 { 400 } else { bytes.len() };
                let i = next(reach.min(bytes.len()));
                bytes[i] = next(256) as u8;
            }
            if next(8) == 0 {
                bytes.truncate(next(bytes.len()));
            }
            let _ = Photo::read(&bytes, true);
        }
    }
}
