//! Area lights: rectangles that glow evenly from their front.
//!
//! What a surface sends back from an unblocked rectangle has a closed form: exact for a matt
//! surface (Lambert's formula for a polygon), and very near for a rough mirror (linearly
//! transformed cosines, Heitz et al. 2016, with a table made by `scripts/ltc_table.py`).
//! shader.wgsl does the same sums for what the camera sees; this is for surfaces that traced
//! rays meet. How much of the rectangle is hidden is found by casting rays at it.

use glam::{Mat3, Vec3};

use crate::prep::{LightKind, RenderLight};

/// Cells per side of the table.
pub const TABLE: usize = 32;
static DATA: &[u8] = include_bytes!("ltc.bin");

/// Six numbers of a table cell.
fn cell(i: usize, j: usize) -> [f32; 6] {
    let at = (j * TABLE + i) * 24;
    std::array::from_fn(|k| {
        f32::from_le_bytes(DATA[at + k * 4..at + k * 4 + 4].try_into().unwrap())
    })
}

/// The table as an image for the shader: the matrices, and below them the totals.
pub fn table() -> Vec<[f32; 4]> {
    let cells = (0..TABLE * TABLE).map(|k| cell(k % TABLE, k / TABLE));
    cells
        .clone()
        .map(|c| [c[0], c[1], c[2], c[3]])
        .chain(cells.map(|c| [c[4], c[5], 0.0, 0.0]))
        .collect()
}

/// The table between its cells.
fn look_up(rough: f32, n_dot_v: f32) -> [f32; 6] {
    let last = (TABLE - 1) as f32;
    let x = rough.clamp(0.0, 1.0) * last;
    let y = (1.0 - n_dot_v.clamp(0.0, 1.0)).sqrt() * last;
    let (i, j) = ((x as usize).min(TABLE - 2), (y as usize).min(TABLE - 2));
    let (u, v) = (x - i as f32, y - j as f32);
    let c = [
        cell(i, j),
        cell(i + 1, j),
        cell(i, j + 1),
        cell(i + 1, j + 1),
    ];
    std::array::from_fn(|k| {
        let a = c[0][k] + (c[1][k] - c[0][k]) * u;
        let b = c[2][k] + (c[3][k] - c[2][k]) * u;
        a + (b - a) * v
    })
}

/// A rectangle of light.
#[derive(Clone, Copy, Debug)]
pub struct Panel {
    pub center: Vec3,
    /// From the centre to the middle of the right and the top edge.
    pub x: Vec3,
    pub y: Vec3,
    /// The way it shines.
    pub front: Vec3,
    /// Radiance, exposure applied.
    pub light: Vec3,
    /// Shiny things do not show it.
    pub unseen: bool,
}

impl Panel {
    pub fn new(l: &RenderLight, exposure: f64) -> Option<Panel> {
        let LightKind::Area { pos, x, y, unseen } = l.kind else {
            return None;
        };
        Some(Panel {
            center: pos.as_vec3(),
            x: x.as_vec3(),
            y: y.as_vec3(),
            // Seen from behind, x runs right and y up.
            front: y.cross(x).normalize().as_vec3(),
            light: glam::DVec3::from_array(l.color).as_vec3() * (l.intensity * exposure) as f32,
            unseen,
        })
    }

    /// Whether any of it can shine on a surface at `pos` facing `n`.
    pub fn reaches(&self, pos: Vec3, n: Vec3) -> bool {
        let to = self.center - pos;
        to.dot(self.front) < -1e-6 && to.dot(n) + self.x.dot(n).abs() + self.y.dot(n).abs() > 0.0
    }

    /// Place on the rectangle for two numbers in 0..1.
    pub fn at(&self, (u, v): (f32, f32)) -> Vec3 {
        self.center + self.x * (u * 2.0 - 1.0) + self.y * (v * 2.0 - 1.0)
    }

    /// Distance along a ray at which it meets the front.
    pub fn hit(&self, org: Vec3, dir: Vec3) -> Option<f32> {
        let facing = dir.dot(self.front);
        if self.unseen || facing >= -1e-6 {
            return None;
        }
        let t = (self.center - org).dot(self.front) / facing;
        let p = org + dir * t - self.center;
        let inside = |a: Vec3| p.dot(a).abs() <= a.length_squared();
        (t > 0.0 && inside(self.x) && inside(self.y)).then_some(t)
    }

    /// Share of a clamped cosine lobe about z that it fills, after `m` turns the directions
    /// to it from `pos` into the lobe's frame.
    fn share(&self, pos: Vec3, m: Mat3) -> f32 {
        let c = self.center - pos;
        if c.dot(self.front) >= 0.0 {
            return 0.0;
        }
        // This way round it is anticlockwise for those it shines on.
        let corners = [
            c - self.x - self.y,
            c - self.x + self.y,
            c + self.x + self.y,
            c + self.x - self.y,
        ]
        .map(|p| m * p);
        // The part above the horizon.
        let mut above = [Vec3::ZERO; 5];
        let mut n = 0;
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            if a.z > 0.0 {
                above[n] = a;
                n += 1;
            }
            if (a.z > 0.0) != (b.z > 0.0) {
                above[n] = a + (b - a) * (a.z / (a.z - b.z));
                n += 1;
            }
        }
        if n < 3 {
            return 0.0;
        }
        let mut sum = 0.0;
        for k in 0..n {
            let (a, b) = (
                above[k].normalize_or_zero(),
                above[(k + 1) % n].normalize_or_zero(),
            );
            let across = a.cross(b);
            let s = across.length();
            sum += across.z * if s > 1e-6 { s.atan2(a.dot(b)) / s } else { 1.0 };
        }
        (sum * std::f32::consts::FRAC_1_PI * 0.5).abs()
    }

    /// Irradiance over pi of a surface facing `n`: times its colour, the light it scatters.
    pub fn diffuse(&self, pos: Vec3, n: Vec3) -> Vec3 {
        let (t, b) = n.any_orthonormal_pair();
        self.light * self.share(pos, Mat3::from_cols(t, b, n).transpose())
    }

    /// Light mirrored towards `v` by a surface of this roughness and reflectance, and the
    /// share of light at this angle that goes into the mirror image, not the matt part.
    pub fn mirrored(&self, pos: Vec3, n: Vec3, v: Vec3, rough: f32, f0: Vec3) -> (Vec3, Vec3) {
        let n_dot_v = n.dot(v).max(1e-4);
        let c = look_up(rough, n_dot_v);
        let t = (v - n * n.dot(v)).normalize_or(n.any_orthonormal_vector());
        let frame = Mat3::from_cols(t, n.cross(t), n).transpose();
        let m = Mat3::from_cols(
            Vec3::new(c[0], 0.0, c[2]),
            Vec3::Y,
            Vec3::new(c[1], 0.0, c[3]),
        );
        let fresnel = f0 + (Vec3::ONE - f0) * (c[5] / c[4].max(1e-4));
        let share = match self.unseen {
            true => 0.0,
            false => self.share(pos, m * frame),
        };
        (self.light * fresnel * (c[4] * share), fresnel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(center: Vec3, x: Vec3, y: Vec3) -> Panel {
        Panel {
            center,
            x,
            y,
            front: y.cross(x).normalize(),
            light: Vec3::ONE,
            unseen: false,
        }
    }

    /// Sum over small tiles of the panel of `f(direction, distance)` x solid angle.
    fn tiles(p: &Panel, pos: Vec3, f: impl Fn(Vec3) -> f32) -> f32 {
        let n = 500;
        let area = p.x.length() * p.y.length() * 4.0 / (n * n) as f32;
        let mut sum = 0.0f64;
        for k in 0..n * n {
            let at = |i: usize| (i as f32 + 0.5) / n as f32;
            let to = p.at((at(k % n), at(k / n))) - pos;
            let d = to.normalize();
            let facing = -d.dot(p.front);
            if facing > 0.0 {
                sum += (f(d) * facing / to.length_squared() * area) as f64;
            }
        }
        sum as f32
    }

    #[test]
    fn closed_forms_match_adding_up_small_pieces() {
        let pi = std::f32::consts::PI;
        let down = panel(Vec3::new(0.3, 1.0, 0.2), Vec3::X * 0.5, Vec3::Z * 0.8);
        assert!(down.front.y.abs() > 0.99);
        // Turned to face the origin, partly below its horizon.
        let down = if down.front.y < 0.0 {
            down
        } else {
            panel(down.center, down.x, -down.y)
        };
        let side = panel(Vec3::new(1.0, 0.1, 0.0), Vec3::Z * -0.5, Vec3::Y * 0.6);
        let side = if side.front.x < 0.0 {
            side
        } else {
            panel(side.center, side.x, -side.y)
        };
        for (name, p) in [("above", down), ("beside", side)] {
            let want = tiles(&p, Vec3::ZERO, |d| d.y.max(0.0) / pi);
            let got = p.diffuse(Vec3::ZERO, Vec3::Y).x;
            assert!(
                (got - want).abs() < 0.002 * want.max(0.05),
                "{name}: {got} for {want}"
            );
            assert!(p.reaches(Vec3::ZERO, Vec3::Y));
            for (rough, tolerance) in [(0.2, 0.15), (0.4, 0.15), (0.7, 0.1), (1.0, 0.05)] {
                for v in [Vec3::new(-0.2, 1.0, 0.1), Vec3::new(-1.0, 0.8, 0.2)] {
                    let v = v.normalize();
                    let a2 = f32::powi(rough, 4);
                    let want = tiles(&p, Vec3::ZERO, |d| {
                        let (nl, nv) = (d.y, v.y);
                        if nl <= 0.0 {
                            return 0.0;
                        }
                        let h = (d + v).normalize();
                        let dd = h.y * h.y * (a2 - 1.0) + 1.0;
                        let vis = 0.5
                            / (nl * (nv * nv * (1.0 - a2) + a2).sqrt()
                                + nv * (nl * nl * (1.0 - a2) + a2).sqrt());
                        a2 / (pi * dd * dd) * vis * nl
                    });
                    let got = p.mirrored(Vec3::ZERO, Vec3::Y, v, rough, Vec3::ONE).0.x;
                    assert!(
                        (got - want).abs() < tolerance * want + 0.01,
                        "{name} rough {rough} v {v}: {got} for {want}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_ray_meets_only_the_front() {
        let p = panel(Vec3::Y, Vec3::X, Vec3::Z);
        let from = |y: f32| p.hit(Vec3::new(0.5, y, 0.5), Vec3::Y * (1.0 - y).signum());
        assert_eq!(from(1.0 + p.front.y), Some(1.0));
        assert_eq!(from(1.0 - p.front.y), None);
        assert!(p
            .hit(Vec3::new(1.5, 1.0 + p.front.y, 0.0), Vec3::Y * -p.front.y)
            .is_none());
    }
}
