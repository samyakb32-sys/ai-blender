//! Pictures of everything around a camera (360 degrees), put together from six ordinary ones.

use crate::moving::pixels;
use engine3d_scene::model::Camera;
use glam::DVec3;
use std::f64::consts::{PI, TAU};

/// Half the angle of a side in degrees. Sides overlap by twice what is above 45, where one
/// fades into the next: glow and the like end at the edge of a picture.
const HALF: f64 = 50.0;

/// Names of the six cameras.
pub const SIDES: [&str; 6] = ["0", "1", "2", "3", "4", "5"];

/// The way ahead at eye level, to the right and up.
fn level(cam: &Camera) -> [DVec3; 3] {
    let up = DVec3::from_array(cam.up).normalize_or(DVec3::Y);
    let ahead = cam.ahead();
    // Straight up or down: what is at the top of its picture is ahead.
    let flat = (ahead - up * ahead.dot(up)).try_normalize();
    let ahead = flat.unwrap_or_else(|| up.any_orthonormal_vector());
    [ahead, ahead.cross(up), up]
}

/// Which way each of the six looks, and what is up in it.
fn ways(cam: &Camera) -> [(DVec3, DVec3); 6] {
    let [ahead, right, up] = level(cam);
    [
        (ahead, up),
        (right, up),
        (-ahead, up),
        (-right, up),
        (up, -ahead),
        (-up, ahead),
    ]
}

/// The six cameras.
pub fn sides(cam: &Camera) -> [Camera; 6] {
    let eye = DVec3::from_array(cam.eye);
    ways(cam).map(|(to, up)| Camera {
        target: (eye + to).to_array(),
        up: up.to_array(),
        vertical_fov_deg: HALF * 2.0,
        ortho_height: None,
        shift: [0.0; 2],
        upright: false,
        moves: Vec::new(),
        ..cam.clone()
    })
}

/// Pixels on a side for a picture so wide: as fine in the middle, where a side is coarsest.
pub fn side_size(wide: u32) -> u32 {
    (f64::from(wide) * HALF.to_radians().tan() / PI).ceil() as u32 + 2
}

/// One picture twice as wide as high out of those of the six `sides`, `n` pixels wide each.
/// Its middle is the way ahead, its middle row eye level.
pub fn join(cam: &Camera, six: &[&[u8]], n: u32, [w, h]: [u32; 2]) -> Result<Vec<u8>, String> {
    let ways = ways(cam);
    let six: Vec<Vec<u8>> = six.iter().map(|p| pixels(p)).collect::<Result<_, _>>()?;
    let n = n as usize;
    let depth = six.first().ok_or("no sides")?.len() / (n * n);
    let tan = HALF.to_radians().tan();
    // Where the side next to it begins.
    let full = (90.0 - HALF).to_radians().tan() / tan;
    let mut out = Vec::with_capacity((w * h) as usize * depth);
    let [ahead, right, up] = level(cam);
    for y in 0..h {
        let (rise, along) = ((0.5 - (f64::from(y) + 0.5) / f64::from(h)) * PI).sin_cos();
        for x in 0..w {
            let (side, front) = (((f64::from(x) + 0.5) / f64::from(w) - 0.5) * TAU).sin_cos();
            let dir = (ahead * front + right * side) * along + up * rise;
            let mut sum = [0.0; 4];
            let mut all = 0.0;
            for ((to, top), px) in ways.iter().zip(&six) {
                let deep = dir.dot(*to) * tan;
                if deep <= 0.0 {
                    continue;
                }
                let at = [dir.dot(to.cross(*top)) / deep, dir.dot(*top) / deep];
                let fade = |v: f64| ((1.0 - v.abs()) / (1.0 - full)).clamp(0.0, 1.0);
                let share = fade(at[0]) * fade(at[1]);
                if share <= 0.0 {
                    continue;
                }
                all += share;
                let place = |v: f64| {
                    let v = ((v * 0.5 + 0.5) * n as f64 - 0.5).clamp(0.0, (n - 1) as f64);
                    let i = (v as usize).min(n - 2);
                    (i, v - i as f64)
                };
                let ((i, fx), (j, fy)) = (place(at[0]), place(-at[1]));
                for (di, dj, f) in [
                    (0, 0, (1.0 - fx) * (1.0 - fy)),
                    (1, 0, fx * (1.0 - fy)),
                    (0, 1, (1.0 - fx) * fy),
                    (1, 1, fx * fy),
                ] {
                    let p = &px[((j + dj) * n + i + di) * depth..][..depth];
                    let there = if depth == 4 {
                        f64::from(p[3]) / 255.0
                    } else {
                        1.0
                    };
                    for k in 0..3 {
                        sum[k] += f64::from(p[k]) * share * f * there;
                    }
                    sum[3] += share * f * there;
                }
            }
            let seen = if sum[3] > 0.0 { sum[3] } else { 1.0 };
            out.extend([0, 1, 2].map(|k| (sum[k] / seen).round() as u8));
            if depth == 4 {
                out.push((sum[3] / all * 255.0).round() as u8);
            }
        }
    }
    write(&out, [w, h], depth)
}

/// A PNG with the note by which viewers know that it is all around.
fn write(px: &[u8], [w, h]: [u32; 2], depth: usize) -> Result<Vec<u8>, String> {
    let text = |e: png::EncodingError| e.to_string();
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(match depth {
        4 => png::ColorType::Rgba,
        _ => png::ColorType::Rgb,
    });
    enc.set_depth(png::BitDepth::Eight);
    let note = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:GPano=\"http://ns.google.com/photos/1.0/panorama/\" GPano:ProjectionType=\"equirectangular\" GPano:UsePanoramaViewer=\"True\" GPano:FullPanoWidthPixels=\"{w}\" GPano:FullPanoHeightPixels=\"{h}\" GPano:CroppedAreaImageWidthPixels=\"{w}\" GPano:CroppedAreaImageHeightPixels=\"{h}\" GPano:CroppedAreaLeftPixels=\"0\" GPano:CroppedAreaTopPixels=\"0\"/></rdf:RDF></x:xmpmeta>"
    );
    enc.add_itxt_chunk("XML:com.adobe.xmp".to_owned(), note)
        .map_err(text)?;
    let mut enc = enc.write_header().map_err(text)?;
    enc.write_image_data(px).map_err(text)?;
    enc.finish().map_err(text)?;
    Ok(out)
}
