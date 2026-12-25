//! How far a place is from the head and shoulders.

use crate::{Body, Part};
use glam::DVec3;
use std::collections::HashMap;

const CELL: f64 = 0.03;

/// Points of a surface with the way out, in a grid.
pub(crate) struct Near {
    points: Vec<(DVec3, DVec3)>,
    grid: HashMap<[i64; 3], Vec<u32>>,
}

fn cell(p: DVec3) -> [i64; 3] {
    (p / CELL).to_array().map(|v| v.floor() as i64)
}

impl Near {
    /// The ears count only where hair is to lie over them.
    pub fn new(body: &Body, clothes: &[Part], ears: bool) -> Near {
        // Finer than the skin itself, or hair lies in steps.
        let (mut skin, _) = body.sheet("body", |k| {
            let f = body.data.faces[k].map(|i| i as usize);
            let ear = f.iter().any(|i| body.data.mask("ears", *i) > 0.3);
            (ears || !ear)
                && f.iter()
                    .any(|i| body.points[*i].y > body.at("upper_chest").y)
        });
        skin.split();
        skin.smooth(1);
        let low = body.at("chest").y;
        let mut points: Vec<(DVec3, DVec3)> = Vec::new();
        let mut add = |p: DVec3, n: DVec3| {
            if p.y > low {
                points.push((p, n));
            }
        };
        let out = skin.normals();
        skin.points.iter().zip(&out).for_each(|(p, n)| add(*p, *n));
        for part in clothes.iter().filter(|c| c.name == "top") {
            let s = crate::Sheet {
                points: part
                    .mesh
                    .positions
                    .iter()
                    .map(|p| DVec3::from_array(*p))
                    .collect(),
                faces: part.mesh.faces.iter().map(|f| f.indices.clone()).collect(),
                ..Default::default()
            };
            s.points
                .iter()
                .zip(s.normals())
                .for_each(|(p, n)| add(*p, n));
        }
        let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
        for (i, (p, _)) in points.iter().enumerate() {
            grid.entry(cell(*p)).or_default().push(i as u32);
        }
        Near { points, grid }
    }

    /// The nearest point of the surface with the way out, within a few centimetres.
    pub fn find(&self, p: DVec3) -> Option<(DVec3, DVec3)> {
        let at = cell(p);
        let mut best: Option<(f64, u32)> = None;
        for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    let c = [at[0] + x, at[1] + y, at[2] + z];
                    for i in self.grid.get(&c).into_iter().flatten() {
                        let d = self.points[*i as usize].0.distance_squared(p);
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, *i));
                        }
                    }
                }
            }
        }
        best.map(|b| self.points[b.1 as usize])
    }

    /// Moves a point out until it is this far from the surface.
    pub fn clear(&self, p: DVec3, gap: f64) -> DVec3 {
        match self.find(p) {
            Some((q, n)) => p + n * (gap - (p - q).dot(n)).clamp(0.0, 0.05),
            None => p,
        }
    }
}
