//! Pictures in depth: the same view as both eyes have it, put together for glasses or viewers.

use crate::moving::pixels;
use engine3d_protocol as p;
use engine3d_scene::model::Camera;
use glam::DVec3;

/// Names of the two cameras; no other can be called that.
pub const EYES: [&str; 2] = ["left eye", "right eye"];

/// Whether these cameras are one view, such as the two eyes or the sides of a panorama, and so
/// have one exposure.
pub fn together(cameras: &[String]) -> bool {
    cameras == EYES || cameras == crate::around::SIDES
}

/// The cameras of the left and the right eye. Both look the same way; each picture is shifted
/// so that what is `distance` away is at the same place in both, as on a screen there.
pub fn eyes(cam: &Camera, apart: f64, distance: f64) -> [Camera; 2] {
    let cam = cam.settled();
    let ahead = cam.ahead();
    let up = DVec3::from_array(cam.up);
    let right = ahead.cross(up).normalize_or(DVec3::X);
    let high = 2.0 * distance * (cam.vertical_fov_deg.to_radians() * 0.5).tan();
    [-0.5, 0.5].map(|side| {
        let by = right * (apart * side);
        let moved = |v: [f64; 3]| (DVec3::from_array(v) + by).to_array();
        Camera {
            eye: moved(cam.eye),
            target: moved(cam.target),
            shift: [cam.shift[0] - apart * side / high, cam.shift[1]],
            moves: Vec::new(),
            ..cam.clone()
        }
    })
}

/// The size of the whole for pictures of `size` for each eye.
pub fn size(mode: p::StereoMode, [w, h]: [u32; 2]) -> [u32; 2] {
    match mode {
        p::StereoMode::RedCyan => [w, h],
        p::StereoMode::SideBySide | p::StereoMode::CrossEyed => [w * 2, h],
        p::StereoMode::TopBottom => [w, h * 2],
    }
}

/// The two pictures, each `w` pixels wide and `h` high, as one.
pub fn join(mode: p::StereoMode, two: [&[u8]; 2], [w, h]: [u32; 2]) -> Result<Vec<u8>, String> {
    let [left, right] = two;
    let (left, right) = (pixels(left)?, pixels(right)?);
    // Three values a pixel, or four if it can be seen through.
    let deep = left.len() / (w as usize * h as usize);
    if left.len() != right.len() || !(3..=4).contains(&deep) {
        return Err("the eyes' pictures differ in kind".to_owned());
    }
    let beside = |a: &[u8], b: &[u8]| {
        let row = w as usize * deep;
        let rows = a.chunks_exact(row).zip(b.chunks_exact(row));
        rows.flat_map(|(a, b)| [a, b]).flatten().copied().collect()
    };
    Ok(match mode {
        p::StereoMode::SideBySide => beside(&left, &right),
        p::StereoMode::CrossEyed => beside(&right, &left),
        p::StereoMode::TopBottom => [left, right].concat(),
        p::StereoMode::RedCyan => {
            let mut all = right;
            for (r, l) in all.chunks_exact_mut(deep).zip(left.chunks_exact(deep)) {
                // The left eye gets the brightness of its picture, so that red and blue things
                // do not flicker between the eyes.
                let part = |k: usize, much: f32| f32::from(l[k]) * much;
                r[0] = (part(0, 0.299) + part(1, 0.587) + part(2, 0.114)).round() as u8;
                if deep == 4 {
                    r[3] = r[3].max(l[3]);
                }
            }
            all
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec4;

    fn camera() -> Camera {
        Camera {
            eye: [0.0, 1.5, 6.0],
            target: [0.0, 1.0, 0.0],
            up: [0.0, 1.0, 0.0],
            vertical_fov_deg: 40.0,
            ortho_height: None,
            near: 0.05,
            far: 100.0,
            moves: Vec::new(),
            even: false,
            gentle: false,
            filmed: false,
            shift: [0.0; 2],
            upright: false,
        }
    }

    #[test]
    fn what_is_at_the_screen_is_at_one_place_for_both_eyes() {
        for upright in [false, true] {
            let cam = Camera {
                upright,
                ..camera()
            };
            let ahead = cam.ahead();
            let [l, r] = eyes(&cam, 0.2, 5.0);
            let seen = |c: &Camera, at: DVec3| {
                let v: DVec4 = c.projection(1.5) * c.view() * at.extend(1.0);
                v.x / v.w
            };
            let at = |far: f64| DVec3::from_array(cam.eye) + ahead * far + DVec3::X * 0.7;
            assert!((seen(&l, at(5.0)) - seen(&r, at(5.0))).abs() < 1e-9);
            // Nearer: to the right for the left eye, and the other way round.
            assert!(seen(&l, at(3.0)) > seen(&r, at(3.0)) + 0.01);
            assert!(seen(&l, at(9.0)) < seen(&r, at(9.0)) - 0.01);
        }
    }
}
