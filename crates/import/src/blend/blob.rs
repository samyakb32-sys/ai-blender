//! Metaballs: balls and other soft forms that melt into each other. Each has a strength that
//! falls from its middle to nothing at its reach; where all of them together pass a threshold
//! is the surface.

use super::file::At;
use engine3d_geometry::{sculpt, Aabb, Face, Mesh};
use glam::{DMat4, DQuat, DVec3};

/// Most values of the field that are worked out for one surface.
const MOST: f64 = 3e8;

#[derive(Clone, Debug)]
pub struct Blob {
    /// From where the surface is to its own place.
    into: DMat4,
    /// Half the size of the core that it lies around evenly.
    core: DVec3,
    /// For one that is stretched: how much.
    stretch: DVec3,
    reach: f64,
    force: f64,
    around: Aabb,
}

impl Blob {
    fn at(&self, p: DVec3) -> f64 {
        let q = self.into.transform_point3(p) / self.stretch;
        let d = (q.abs() - self.core).max(DVec3::ZERO);
        let left = 1.0 - d.length_squared() / (self.reach * self.reach);
        if left > 0.0 {
            self.force * left * left * left
        } else {
            0.0
        }
    }
}

/// The forms of one thing, which stands there as seen from where the surface is.
pub fn blobs(data: &At, there: DMat4) -> Vec<Blob> {
    let mut out = Vec::new();
    for e in data.list("elems") {
        let (flag, reach) = (e.n("flag"), e.f("rad").abs());
        let [w, x, y, z] = e.v::<4>("quat");
        let turn = DQuat::from_xyzw(x, y, z, w);
        let long = turn.length();
        if flag & 8 != 0 || !(reach > 1e-9 && reach < 1e6) {
            continue;
        }
        let turn = match long > 1e-9 && long.is_finite() {
            true => turn / long,
            false => DQuat::IDENTITY,
        };
        let size = DVec3::new(e.f("expx"), e.f("expy"), e.f("expz")).abs();
        let (core, stretch) = match e.n("type") {
            4 => (size * DVec3::X, DVec3::ONE),
            5 => (size * DVec3::new(1.0, 1.0, 0.0), DVec3::ONE),
            6 => (DVec3::ZERO, size.max(DVec3::splat(1e-6))),
            7 => (size, DVec3::ONE),
            _ => (DVec3::ZERO, DVec3::ONE),
        };
        let place = DVec3::new(e.f("x"), e.f("y"), e.f("z"));
        let m = there * DMat4::from_rotation_translation(turn, place);
        let into = m.inverse();
        if !into.is_finite() || !m.is_finite() {
            continue;
        }
        let half = (core + reach) * stretch;
        let mut around = Aabb::EMPTY;
        for k in 0..8 {
            let side = DVec3::new(
                (k & 1) as f64 * 2.0 - 1.0,
                (k & 2) as f64 - 1.0,
                (k & 4) as f64 / 2.0 - 1.0,
            );
            around.include(m.transform_point3(half * side));
        }
        out.push(Blob {
            into,
            core,
            stretch,
            reach,
            force: e.f("s").abs() * if flag & 2 != 0 { -1.0 } else { 1.0 },
            around,
        });
    }
    out
}

/// The surface round them all, with squares of about that size.
pub fn skin(all: &[Blob], limit: f64, size: f64) -> Option<Mesh> {
    let mut b = Aabb::EMPTY;
    for a in all.iter().filter(|a| a.force > 0.0) {
        b = b.union(&a.around);
    }
    if b.is_empty() || limit <= 0.0 {
        return None;
    }
    let span = b.max - b.min;
    let room = span.x * span.y * span.z * all.len() as f64;
    let size = size
        .max(span.max_element() / 400.0)
        .max((room / MOST).cbrt());
    let strength = |p: DVec3| limit - all.iter().map(|a| a.at(p)).sum::<f64>();
    let (points, quads) = sculpt::level(b.min, b.max, size, &strength);
    let faces = quads
        .iter()
        .map(|q| Face {
            indices: q.to_vec(),
            uvs: Vec::new(),
            tag: Some(super::mesh::tag(0, true)),
        })
        .collect();
    Some(Mesh {
        positions: points.iter().map(DVec3::to_array).collect(),
        faces,
        colors: Vec::new(),
        smooth_deg: None,
    })
}
