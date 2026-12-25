//! Air that is not quite clear: what is far away pales into the colour of the horizon.

use engine3d_runtime::Haze;
use glam::{Vec3, Vec4};

use crate::sky::Around;

/// As `frame.haze` and `frame.haze_tint` in shader.wgsl.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Air {
    /// Share of light that a metre takes away at y = 0.
    pub takes: f32,
    /// One over the height in metres that thins it to a third (0: as thick everywhere).
    pub thins: f32,
    /// Its colour (w 1), or none: that of the horizon.
    pub tint: Vec4,
}

impl Air {
    pub fn new(h: Option<&Haze>) -> Air {
        h.map_or(Air::default(), |h| Air {
            // At the visibility a black hill has a fiftieth of the contrast left.
            takes: (3.912 / h.visibility) as f32,
            thins: h.top.map_or(0.0, |t| 1.0 / t as f32),
            tint: h.color.map_or(Vec4::ZERO, |c| {
                Vec3::from_array(c.map(|v| v as f32)).extend(1.0)
            }),
        })
    }

    pub fn is_there(&self) -> bool {
        self.takes > 0.0
    }

    /// Share of light that gets from `far` metres along `dir` to `org`: `through_air`.
    pub fn through(&self, org: Vec3, dir: Vec3, far: f32) -> f32 {
        if self.takes == 0.0 {
            return 1.0;
        }
        let far = if far.is_infinite() && dir.y < 0.0 {
            // The land that goes on below the horizon.
            (org.y / -dir.y).max(0.0) + if org.y <= 0.0 { 1e9 } else { 0.0 }
        } else {
            far
        };
        if far.is_infinite() && self.thins == 0.0 {
            // Even haze ends before the sky, which has its own.
            return 1.0;
        }
        if self.thins == 0.0 {
            return (-self.takes * far).exp();
        }
        // How thick it is at a height, and below y = 0 not without end.
        let thick = |y: f32| (-self.thins * y).min(3.0).exp();
        let rise = self.thins * dir.y;
        let length = if far.is_infinite() {
            thick(org.y) / rise.max(1e-6)
        } else if (rise * far).abs() < 1e-2 {
            far * thick(org.y + dir.y * far * 0.5)
        } else {
            (thick(org.y) - thick(org.y + dir.y * far)) / rise
        };
        (-self.takes * length).exp()
    }

    /// Its light, seen in direction `dir`: `air_light`.
    pub fn light(&self, around: &Around, dir: Vec3) -> Vec3 {
        let flat = Vec3::new(dir.x, 0.0, dir.z).normalize_or(Vec3::X);
        let c = around.light((flat + Vec3::Y * 0.004).normalize(), 0.0);
        if self.tint.w > 0.0 {
            let bright = c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
            return self.tint.truncate() * bright;
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinner_with_height_and_with_nearness() {
        let mut h = Haze {
            visibility: 1000.0,
            top: None,
            color: None,
        };
        let even = Air::new(Some(&h));
        let eye = Vec3::new(0.0, 2.0, 0.0);
        assert!((even.through(eye, Vec3::X, 1000.0) - 0.02).abs() < 1e-3);
        assert_eq!(even.through(eye, Vec3::X, f32::INFINITY), 1.0);
        let down = Vec3::new(1.0, -0.01, 0.0).normalize();
        assert!((even.through(eye, down, f32::INFINITY) - 0.457).abs() < 0.01);
        assert_eq!(Air::new(None).through(eye, Vec3::X, 1e4), 1.0);
        h.top = Some(20.0);
        let low = Air::new(Some(&h));
        let up = Vec3::new(0.3, 1.0, 0.0).normalize();
        assert!(low.through(eye, up, 500.0) > 0.85);
        assert!(low.through(eye, Vec3::X, 1000.0) < 0.05);
        assert!(low.through(eye, up, f32::INFINITY) > 0.85);
        assert!(low.through(eye, Vec3::X, f32::INFINITY) < 1e-6);
        // Both ways the same.
        let (a, b) = (Vec3::new(0.0, 50.0, 0.0), Vec3::new(200.0, 3.0, 40.0));
        let (d, l) = ((b - a).normalize(), (b - a).length());
        assert!((low.through(a, d, l) - low.through(b, -d, l)).abs() < 1e-4);
    }
}
