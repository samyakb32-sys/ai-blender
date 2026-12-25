//! The perspective fit shared by `camera.frame` (one shot) and `constraint.frame`
//! (persistent), following `docs/design/constraints/FRAMING.md`. Both take the same world
//! boxes and parameters and give the same eye. The arithmetic keeps the order of the
//! original `camera.frame`, so scenes made before this module hash the same.

use crate::model::Scene;
use engine3d_geometry::Aabb;
use engine3d_protocol::BoundsMode;
use glam::{DVec2, DVec3};

/// How the near and far clip distances are chosen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Clip {
    /// Picked from the fit (the original `camera.frame` behaviour).
    Auto,
    /// Given: the camera backs off until `near` clears the subject, and the subject must
    /// end before `far`.
    Fixed { near: f64, far: f64 },
}

#[derive(Debug, Clone, Copy)]
pub struct FitParams {
    /// From the subject toward the eye (any length above 1e-9).
    pub direction: DVec3,
    pub up: DVec3,
    pub fov_deg: f64,
    /// No perspective: the height of the picture is found instead of the distance.
    pub ortho: bool,
    /// Width / height the fit must hold for.
    pub aspect: f64,
    /// Padding fraction, 0..=4.
    pub margin: f64,
    pub clip: Clip,
}

#[derive(Debug, Clone, Copy)]
pub struct Fit {
    pub eye: DVec3,
    pub center: DVec3,
    pub near: f64,
    pub far: f64,
    /// Metres from the bottom to the top of the picture, without perspective.
    pub ortho_height: Option<f64>,
    /// Distance from the eye to the closest corner, along the view.
    pub nearest_depth: f64,
    pub farthest_depth: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FitError {
    /// `direction` is (nearly) zero.
    Direction,
    /// `up` is parallel to `direction`.
    Up,
    /// No box to fit.
    Empty,
    /// The subject is deeper than `far` allows.
    TooDeep { required_far: f64 },
}

/// Camera frame for a direction: `(back, right, up)`, with `back` pointing at the eye.
pub fn basis(direction: DVec3, up: DVec3) -> Result<(DVec3, DVec3, DVec3), FitError> {
    if direction.length() < 1e-9 {
        return Err(FitError::Direction);
    }
    let back = direction.normalize();
    let right = up.cross(back);
    if right.length() < 1e-6 {
        return Err(FitError::Up);
    }
    let right = right.normalize();
    Ok((back, right, back.cross(right)))
}

/// Nodes whose meshes a fit uses: each root's box set by `mode`, visible ones only,
/// each node once.
pub fn select<'a>(scene: &'a Scene, roots: &[&'a str], mode: BoundsMode) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for root in roots {
        for n in crate::constrain::box_nodes(scene, root, mode) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out.retain(|id| scene.effectively_visible(id));
    out
}

/// Fit `boxes` in view. Every corner of every box (not of their union) must be inside
/// the padded view, so empty corners of a union do not push the camera back.
pub fn fit(boxes: &[Aabb], p: &FitParams) -> Result<Fit, FitError> {
    let (back, right, cam_up) = basis(p.direction, p.up)?;
    let Some(first) = boxes.first() else {
        return Err(FitError::Empty);
    };
    let mut all = *first;
    for b in &boxes[1..] {
        all = all.union(b);
    }
    let margin = 1.0 + p.margin;
    let mut center = (all.min + all.max) * 0.5;
    let tan_v = (p.fov_deg.to_radians() * 0.5).tan() / margin;
    let tan_h = tan_v * p.aspect;
    // Camera at center + back * d. A point at offset q from the centre has depth
    // d - q.back and must satisfy |q.right| <= depth * tan_h and |q.up| <= depth * tan_v.
    let mut d: f64 = 0.0;
    let (mut low, mut top) = (DVec2::MAX, DVec2::MIN);
    let mut nearest = f64::INFINITY;
    let mut farthest = f64::NEG_INFINITY;
    for b in boxes {
        for k in 0..8 {
            let corner = DVec3::new(
                if k & 1 == 0 { b.min.x } else { b.max.x },
                if k & 2 == 0 { b.min.y } else { b.max.y },
                if k & 4 == 0 { b.min.z } else { b.max.z },
            );
            let q = corner - center;
            let z = q.dot(back);
            if p.ortho {
                let at = DVec2::new(q.dot(right), q.dot(cam_up));
                (low, top) = (low.min(at), top.max(at));
            } else {
                d = d.max(q.dot(right).abs() / tan_h + z);
                d = d.max(q.dot(cam_up).abs() / tan_v + z);
            }
            nearest = nearest.min(-z);
            farthest = farthest.max(-z);
        }
    }
    let radius = (all.max - all.min).length() * 0.5;
    let mut high = 0.0;
    let mut d = d.max(radius * 1e-3).max(1e-3);
    if p.ortho {
        // Well outside; how far does not show.
        d = radius.max(1.0) - nearest;
        let size = (top - low) * margin;
        high = (size.x / p.aspect).max(size.y).max(radius * 1e-3).max(1e-3);
        // What is seen goes in the middle of the picture, wherever the middle of the box is.
        let mid = (low + top) * 0.5;
        center += right * mid.x + cam_up * mid.y;
    }
    let (near, far) = match p.clip {
        Clip::Auto => {
            let near_depth = d + nearest;
            (
                (near_depth * 0.5).clamp(1e-3, 0.05),
                (d + radius * 2.0 + 1.0).max(1000.0),
            )
        }
        Clip::Fixed { near, far } => {
            d = d.max(near - nearest);
            let required_far = d + farthest;
            if required_far > far + 1e-6 {
                return Err(FitError::TooDeep { required_far });
            }
            (near, far)
        }
    };
    Ok(Fit {
        eye: center + back * d,
        center,
        near,
        far,
        ortho_height: p.ortho.then_some(high),
        nearest_depth: d + nearest,
        farthest_depth: d + farthest,
    })
}
