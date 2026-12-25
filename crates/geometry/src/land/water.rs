//! Lakes and rivers: beds sunk into the ground, shores that slope up from them, and the surface of
//! the water.

use super::{layers, nearest, step, Field};
use crate::{Face, Mesh};
use glam::{DVec2, DVec3};

/// A lake with a shore that winds about an ellipse.
#[derive(Debug, Clone)]
pub struct Lake {
    pub at: DVec2,
    /// Metres across along x and z.
    pub size: DVec2,
    pub depth: f64,
    /// Height of the water; if not given, that of the low ground round it.
    pub level: Option<f64>,
}

/// A river from its source down.
#[derive(Debug, Clone)]
pub struct River {
    pub path: Vec<DVec2>,
    pub width: f64,
    pub depth: f64,
}

/// A lake or river as it came to lie in the land.
#[derive(Debug, Clone)]
pub enum Water {
    Lake { lake: Lake, level: f64, seed: u64 },
    River { way: Vec<DVec3>, river: River },
}

/// How a strand rises.
const SLOPE: f64 = 0.17;

/// How far outside the shore of a lake a place is, below 0 on the water.
fn off(lake: &Lake, seed: u64, p: DVec2) -> f64 {
    let half = lake.size / 2.0;
    let q = (p - lake.at) / half;
    let r = q.length();
    let Some(dir) = q.try_normalize() else {
        return -half.min_element();
    };
    // Bays and points, large and small.
    let wind = 1.0 + 0.34 * layers(dir * 0.9, seed, 2) + 0.12 * layers(dir * 3.5, seed + 3, 3);
    // Metres along the way from the middle, less where that meets the shore at a slant.
    let along = (dir * half).length();
    let slant = (half.min_element() / along).sqrt();
    (r - wind) * along * slant
}

impl Water {
    /// How far outside its shore a place is (below 0 on the water), and how high the water is there.
    pub fn off(&self, p: DVec2) -> (f64, f64) {
        match self {
            Water::Lake { lake, level, seed } => (off(lake, *seed, p), *level),
            Water::River { way, river } => {
                let (far, y) = nearest(way, p);
                (far - river.width / 2.0, y)
            }
        }
    }

    /// Metres of its deepest place, and from the shore to where it is as deep.
    fn bed(&self) -> (f64, f64) {
        match self {
            Water::Lake { lake, .. } => (lake.depth, 0.35 * lake.size.min_element()),
            Water::River { river, .. } => (river.depth, 0.5 * river.width),
        }
    }

    /// How wide the bare strand along it is, about.
    pub fn strand(&self) -> f64 {
        self.bed().1.sqrt().max(0.4)
    }

    /// Sinks its bed into the ground and slopes its shores.
    fn sink(&self, f: &mut Field, others: &[Water]) {
        let (deep, wide) = self.bed();
        for i in 0..f.h.len() {
            let p = f.place(i);
            let (d, level) = self.off(p);
            let shared = others.iter().any(|w| w.off(p).0 < 0.0);
            if d > 0.0 && shared {
                // A shore does not fill other water.
                continue;
            }
            if d <= 0.0 {
                // As the strand goes on, so that the waterline is even, then down.
                let flat = (SLOPE * -d).min(0.5 * deep);
                let bed = level - flat - (deep - flat) * step(0.0, wide, -d);
                f.h[i] = if shared { f.h[i].min(bed) } else { bed };
                continue;
            }
            // A strand, then up or down to the ground around, no steeper than a bank.
            let strand = level + (SLOPE * d).min(0.5 * deep);
            let reach = (1.5 * (f.h[i] - strand).abs()).max(0.6 * wide);
            // Where the ground beyond is lower, a dam as wide as a few steps holds the water.
            let dam = if f.h[i] < strand {
                (0.3 * wide).min(4.0) + 1.5 * f.cell
            } else {
                0.0
            };
            f.h[i] = strand + (f.h[i] - strand) * step(dam, dam + reach, d);
        }
    }
}

/// Puts lakes, then rivers, into the ground.
pub fn flood(f: &mut Field, lakes: &[Lake], rivers: &[River], seed: u64) -> Vec<Water> {
    let mut all: Vec<Water> = Vec::new();
    for (k, lake) in lakes.iter().enumerate() {
        let seed = seed + 300 + 10 * k as u64;
        let level = lake.level.unwrap_or_else(|| {
            // Where a fifth of its shore is lower, so that hardly any of it needs a dam.
            let mut round: Vec<f64> = (0..f.h.len())
                .filter(|i| off(lake, seed, f.place(*i)).abs() < 1.5 * f.cell)
                .map(|i| f.h[i])
                .collect();
            round.sort_by(f64::total_cmp);
            let low = round.get(round.len() / 5).copied();
            low.unwrap_or_else(|| f.at(lake.at))
        });
        let lake = lake.clone();
        let water = Water::Lake { lake, level, seed };
        water.sink(f, &all);
        all.push(water);
    }
    for river in rivers {
        let mut way = f.winding(&river.path, river.width);
        // In a lake it lies as high as that; elsewhere a little below the ground, and never uphill.
        let pool = |p: DVec2| {
            let on = |w: &Water| {
                Some(w.off(p)).filter(|o| o.0 <= 0.0 && matches!(w, Water::Lake { .. }))
            };
            all.iter().find_map(on).map(|o| o.1)
        };
        let pools: Vec<Option<f64>> = way.iter().map(|p| pool(*p)).collect();
        let cut = 0.05 * river.width;
        // The lowest ground across it.
        let bank = |k: usize| {
            let (a, b) = (way[k.saturating_sub(1)], way[(k + 1).min(way.len() - 1)]);
            let side = (b - a).perp().try_normalize().unwrap_or(DVec2::X) * river.width;
            let across = [-0.5, 0.0, 0.5].map(|t| f.at(way[k] + side * t));
            across.into_iter().fold(f64::MAX, f64::min) - cut
        };
        let mut y: Vec<f64> = (pools.iter().enumerate())
            .map(|(k, pool)| pool.unwrap_or_else(|| bank(k)))
            .collect();
        for _ in 0..12 {
            let old = y.clone();
            for k in 1..y.len().saturating_sub(1) {
                if pools[k].is_none() {
                    y[k] = (old[k - 1] + old[k] * 2.0 + old[k + 1]) / 4.0;
                }
            }
            for k in 1..y.len() {
                if pools[k].is_none() {
                    y[k] = y[k].min(y[k - 1]);
                }
            }
        }
        // Not below the lake it runs into.
        for k in (1..y.len()).rev() {
            if pools[k - 1].is_none() {
                y[k - 1] = y[k - 1].max(y[k]);
            }
        }
        // Only what lies between lakes, with a little under their shores.
        let keep =
            |k: usize| (k.saturating_sub(2)..(k + 3).min(way.len())).any(|j| pools[j].is_none());
        let from = (0..way.len()).find(|k| keep(*k)).unwrap_or(0);
        let to = (0..way.len()).rfind(|k| keep(*k)).unwrap_or(0);
        way = way[from..=to].to_vec();
        let way: Vec<DVec3> = (way.iter().zip(&y[from..]))
            .map(|(p, y)| DVec3::new(p.x, *y, p.y))
            .collect();
        let river = river.clone();
        let water = Water::River { way, river };
        water.sink(f, &all);
        all.push(water);
    }
    all
}

const DEEP: DVec3 = DVec3::new(0.012, 0.04, 0.042);
const SHALLOW: DVec3 = DVec3::new(0.10, 0.115, 0.06);

fn tint(depth: f64) -> [f32; 3] {
    let c = SHALLOW.lerp(DEEP, step(0.0, 1.0, (depth / 3.0).max(0.0).sqrt()));
    c.as_vec3().to_array()
}

/// The surface of all of it, coloured by depth; a picture on it covers 10 m, and on a river its
/// second side runs down with the water.
pub fn surface(f: &Field, waters: &[Water]) -> Mesh {
    let mut out = Mesh {
        smooth_deg: Some(180.0),
        ..Mesh::default()
    };
    for w in waters {
        match w {
            Water::Lake { level, .. } => lake_top(&mut out, f, w, *level),
            Water::River { way, river } => river_top(&mut out, f, way, river),
        }
    }
    out
}

fn lake_top(out: &mut Mesh, f: &Field, w: &Water, level: f64) {
    let [nx, nz] = f.n;
    let near: Vec<bool> = (0..f.h.len())
        .map(|i| w.off(f.place(i)).0 < 2.0 * f.cell)
        .collect();
    let mut own = vec![u32::MAX; f.h.len()];
    for z in 0..nz - 1 {
        for x in 0..nx - 1 {
            let i = z * nx + x;
            let corners = [i, i + nx, i + nx + 1, i + 1];
            let wet = corners.iter().any(|i| near[*i] && f.h[*i] < level);
            if !wet {
                continue;
            }
            let mut face = Face {
                indices: Vec::with_capacity(4),
                uvs: Vec::with_capacity(4),
                tag: None,
            };
            for i in corners {
                let p = f.place(i);
                if own[i] == u32::MAX {
                    own[i] = out.positions.len() as u32;
                    out.positions.push([p.x, level, p.y]);
                    out.colors.push(tint(level - f.h[i]));
                }
                face.indices.push(own[i]);
                face.uvs.push([(p.x / 10.0) as f32, (p.y / 10.0) as f32]);
            }
            out.faces.push(face);
        }
    }
}

fn river_top(out: &mut Mesh, f: &Field, way: &[DVec3], river: &River) {
    // As wide as the bed and a little into its banks.
    let half = river.width / 2.0 + 0.5 * f.cell;
    const ACROSS: usize = 6;
    let start = out.positions.len() as u32;
    let mut uv = Vec::with_capacity(way.len() * (ACROSS + 1));
    let mut long = 0.0;
    for (k, p) in way.iter().enumerate() {
        let (a, b) = (way[k.saturating_sub(1)], way[(k + 1).min(way.len() - 1)]);
        let side = DVec3::new(-(b.z - a.z), 0.0, b.x - a.x);
        let side = side.try_normalize().unwrap_or(DVec3::X);
        if k > 0 {
            long += p.distance(way[k - 1]);
        }
        for n in 0..=ACROSS {
            let across = (2.0 * n as f64 / ACROSS as f64 - 1.0) * half;
            let q = *p + side * across;
            let depth = p.y - f.at(DVec2::new(q.x, q.z));
            out.positions.push(q.to_array());
            out.colors.push(tint(depth));
            uv.push([(-across / 10.0) as f32, (long / 10.0) as f32]);
        }
    }
    let row = ACROSS as u32 + 1;
    for k in 0..way.len().saturating_sub(1) as u32 {
        for n in 0..ACROSS as u32 {
            let i = k * row + n;
            let corners = [i, i + 1, i + row + 1, i + row];
            out.faces.push(Face {
                uvs: corners.iter().map(|i| uv[*i as usize]).collect(),
                indices: corners.iter().map(|i| start + i).collect(),
                tag: None,
            });
        }
    }
}
