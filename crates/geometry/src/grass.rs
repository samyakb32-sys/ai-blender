//! Meadows: blades and flowers, thick near the eye and ever fewer, wider ones away from it, so
//! that the ground looks as full everywhere.

use crate::noise::{noise, random};
use crate::{par, Face, Mesh};
use glam::{DVec2, DVec3, Vec3};

/// Where someone looks from: grass is only needed where they see the ground.
#[derive(Debug, Clone, Copy)]
pub struct Eye {
    pub at: DVec2,
    /// Metres above the ground.
    pub high: f64,
    /// The way it looks, and half of how wide, in radians; pi is all round.
    pub ahead: DVec2,
    pub half: f64,
    /// The ground is seen from this far on.
    pub near: f64,
}

/// The ground at a place.
#[derive(Debug, Clone, Copy)]
pub struct Spot {
    pub y: f64,
    pub normal: DVec3,
    pub color: Vec3,
    /// Share of the grass that grows here, 0 to 1.
    pub grows: f64,
}

#[derive(Debug, Clone)]
pub struct Meadow {
    /// Blades of all eyes together.
    pub count: usize,
    pub radius: f64,
    pub height: f64,
    /// In a square metre, close by.
    pub flowers: f64,
    pub flower_colors: Vec<Vec3>,
    pub seed: u64,
}

/// Beyond this from the eye they thin out, metres.
const FULL: f64 = 3.5;
/// Of one blade: two at the foot, two in the middle, the tip.
const CORNERS: usize = 5;

#[derive(Clone)]
struct Stalk {
    root: DVec3,
    /// Up, bent by its own weight, as long as it is.
    up: DVec3,
    /// To its right, half its width.
    side: DVec3,
    /// How far the tip hangs over.
    over: DVec3,
    foot: Vec3,
    tip: Vec3,
    /// Way up of the ground.
    ground: DVec3,
}

#[derive(Clone)]
struct Flower {
    stalk: Stalk,
    size: f64,
    color: Vec3,
}

pub struct Grown {
    blades: Vec<Stalk>,
    flowers: Vec<Flower>,
}

fn share(e: &Eye, p: DVec2, radius: f64) -> f64 {
    let to = p - e.at;
    let far = to.length();
    if far > radius
        || far < e.near
        || (e.half < std::f64::consts::PI && e.ahead.angle_to(to).abs() > e.half)
    {
        return 0.0;
    }
    let full = FULL.max(e.high * 1.5);
    1.0 / (1.0 + (far / full).powi(2))
}

/// How many metres of full grass an eye sees: the sum of `share` over the ground.
fn weight(e: &Eye, radius: f64) -> f64 {
    let full = FULL.max(e.high * 1.5);
    let part = |r: f64| (1.0 + (r / full).powi(2)).ln();
    e.half * full * full * (part(radius) - part(e.near)).max(0.0)
}

/// Grass where `ground` gives a place for it.
pub fn grow(of: &Meadow, eyes: &[Eye], ground: impl Fn(DVec2) -> Option<Spot> + Sync) -> Grown {
    let sums: Vec<f64> = eyes
        .iter()
        .scan(0.0, |sum, e| {
            *sum += weight(e, of.radius);
            Some(*sum)
        })
        .collect();
    let whole = sums.last().copied().unwrap_or(0.0);
    let mut out = Grown {
        blades: Vec::new(),
        flowers: Vec::new(),
    };
    if whole.is_nan() || whole <= 0.0 {
        return out;
    }
    // Where try `i` falls, how wide things are there and how near the edge it is.
    let place = |i: usize, salt: u64| -> Option<(DVec2, f64, f64)> {
        let r = |s: i64| random([i as i64, s, 1], of.seed ^ salt);
        let k = sums
            .partition_point(|s| *s < r(0) * whole)
            .min(eyes.len() - 1);
        let e = &eyes[k];
        let full = FULL.max(e.high * 1.5);
        let part = |r: f64| (1.0 + (r / full).powi(2)).ln();
        let (a, b) = (part(e.near), part(of.radius));
        let far = full * ((a + (b - a) * r(1)).exp() - 1.0).max(0.0).sqrt();
        let turn = e.half * (2.0 * r(2) - 1.0);
        let p = e.at + DVec2::from_angle(turn).rotate(e.ahead) * far;
        // As thick as the eye that needs most, not once for every eye.
        let all: Vec<f64> = eyes.iter().map(|e| share(e, p, of.radius)).collect();
        let most = all.iter().fold(0.0f64, |a, b| a.max(*b));
        if most <= 0.0 || r(3) * all.iter().sum::<f64>() > most {
            return None;
        }
        let near = eyes
            .iter()
            .map(|e| e.at.distance(p))
            .fold(f64::MAX, f64::min);
        let edge = ((of.radius - near) / (of.radius * 0.3)).clamp(0.0, 1.0);
        Some((p, most.powf(-0.5), edge))
    };
    // Fewer blades are wider: together they cover the same.
    let thick = of.count as f64 / whole;
    let wide = (0.9 / (thick * of.height)).clamp(0.02 * of.height, 0.1 * of.height);
    let made = par::map(of.count, |i| {
        let (p, scale, edge) = place(i, 0x67a5)?;
        let s = ground(p)?;
        let r = |k: i64| random([i as i64, k, 2], of.seed);
        if r(8) > s.grows {
            return None;
        }
        // Tufts and lower places.
        let tuft = noise(DVec3::new(p.x, 0.0, p.y) * 0.9, of.seed ^ 5, None);
        let tall = of.height * (0.55 + 0.6 * r(0)) * (1.0 + 0.35 * tuft) * (0.25 + 0.75 * edge);
        let turn = DVec2::from_angle(r(1) * std::f64::consts::TAU);
        let lean = DVec3::new(turn.x, 0.0, turn.y);
        let up = (DVec3::Y + s.normal * 0.4 + lean * (0.15 + 0.45 * r(2))).normalize() * tall;
        let face = DVec2::from_angle(r(3) * std::f64::consts::TAU);
        let side = DVec3::new(face.x, 0.0, face.y) * (wide * scale / 2.0 * (0.7 + 0.6 * r(4)));
        // Mostly fresh, here and there dry.
        let dry = (r(5) as f32 - 0.86).max(0.0) * 4.0;
        let light = 0.8 + 0.5 * r(6) as f32;
        let tip = (s.color * light * Vec3::new(1.25, 1.3, 1.0)).lerp(
            Vec3::new(0.42, 0.33, 0.12) * (s.color.y * 4.0).min(1.0),
            dry,
        );
        Some(Stalk {
            root: DVec3::new(p.x, s.y - 0.02 * tall, p.y),
            up,
            side,
            over: (lean - DVec3::Y * 0.45) * (tall * 0.4 * r(7)),
            foot: s.color * 0.5,
            tip,
            ground: s.normal,
        })
    });
    out.blades = made.into_iter().flatten().collect();
    if of.flowers > 0.0 && !of.flower_colors.is_empty() {
        let many = (of.flowers * 2.0 * whole).min(of.count as f64 / 4.0) as usize;
        let made = par::map(many, |i| {
            let (p, scale, edge) = place(i, 0xf10e)?;
            let r = |k: i64| random([i as i64, k, 3], of.seed);
            let q = DVec3::new(p.x, 0.0, p.y);
            // In patches, each mostly of one kind.
            if noise(q * 0.35, of.seed ^ 6, None) < 0.8 * r(0) - 0.4 {
                return None;
            }
            let s = ground(p)?;
            if r(7) > s.grows {
                return None;
            }
            let kinds = of.flower_colors.len();
            let one = noise(q * 0.2, of.seed ^ 7, None) * 0.9 + 0.5 + 0.35 * (r(1) - 0.5);
            let color = of.flower_colors[((one * kinds as f64).max(0.0) as usize).min(kinds - 1)];
            let tall = of.height * (1.05 + 0.4 * r(2)) * (0.25 + 0.75 * edge);
            let turn = DVec2::from_angle(r(3) * std::f64::consts::TAU);
            let lean = DVec3::new(turn.x, 0.0, turn.y);
            Some(Flower {
                stalk: Stalk {
                    root: DVec3::new(p.x, s.y, p.y),
                    up: (DVec3::Y + lean * 0.2 * r(4)).normalize() * tall,
                    side: lean.cross(DVec3::Y) * (0.0012 * scale),
                    over: lean * (tall * (0.1 + 0.15 * r(9))),
                    foot: s.color * 0.5,
                    tip: s.color,
                    ground: s.normal,
                },
                size: (0.015 + 0.012 * r(5)).min(of.height * 0.3) * scale.powf(0.8),
                color: color * (0.85 + 0.15 * r(6) as f32),
            })
        });
        out.flowers = made.into_iter().flatten().collect();
    }
    out
}

/// Bent by wind: how far the tip goes.
fn sway(root: DVec3, long: f64, wind: DVec3, time: f64, own: f64) -> DVec3 {
    let speed = wind.length();
    if speed <= 0.0 {
        return DVec3::ZERO;
    }
    // Gusts a few metres long travel with the wind; each blade quivers on its own.
    let gust = noise((root - wind * time) * 0.45, 11, None) * 0.5 + 0.5;
    let quiver = (time * (5.0 + 3.0 * own) + own * 50.0).sin() * 0.15;
    let bend = (speed * 0.14 * (0.2 + gust) * (1.0 + quiver)).min(1.2);
    let way = wind / speed;
    way * (long * bend.sin()) - DVec3::Y * (long * (1.0 - bend.cos()))
}

impl Stalk {
    fn corners(&self, blow: DVec3) -> [DVec3; CORNERS] {
        let middle = self.root + self.up * 0.5 + blow * 0.3 + self.over * 0.15;
        let tip = self.root + self.up + blow + self.over;
        [
            self.root - self.side,
            self.root + self.side,
            middle + self.side * 0.8,
            middle - self.side * 0.8,
            tip,
        ]
    }
}

const PETALS: usize = 6;

/// Takes a tag, the corners and the way up of the ground.
type AddFace<'a> = dyn FnMut(&str, Vec<u32>, Option<DVec3>) + 'a;

impl Grown {
    pub fn count(&self) -> usize {
        self.blades.len()
    }

    pub fn flowers(&self) -> usize {
        self.flowers.len()
    }

    /// All corners at a time in seconds, in a wind in m/s.
    pub fn points(&self, wind: DVec3, time: f64) -> Vec<[f64; 3]> {
        let blow = |s: &Stalk, i: usize| {
            let own = random([i as i64, 0, 4], 13);
            sway(s.root, s.up.length(), wind, time, own)
        };
        let mut out = par::map(self.blades.len(), |i| {
            let s = &self.blades[i];
            s.corners(blow(s, i)).map(|p| p.to_array())
        })
        .concat();
        let heads = par::map(self.flowers.len(), |i| {
            let f = &self.flowers[i];
            let all = f.stalk.corners(blow(&f.stalk, i));
            let head = all[4];
            // It looks up and to the side it leans to.
            let side =
                DVec3::new(f.stalk.over.x, 0.0, f.stalk.over.z) * (4.5 / f.stalk.up.length());
            let up = ((all[4] - all[2]).normalize_or(DVec3::Y) + side).normalize_or(DVec3::Y);
            let (a, b) = up.any_orthonormal_pair();
            let mut out = all.to_vec();
            out.push(head);
            for k in 0..PETALS * 2 {
                let turn = k as f64 / (PETALS * 2) as f64 * std::f64::consts::TAU;
                let (far, high) = if k % 2 == 0 { (1.0, 0.25) } else { (0.5, 0.1) };
                let q = (a * turn.cos() + b * turn.sin()) * far + up * high;
                out.push(head + q * f.size);
            }
            // The heart.
            for k in 0..4 {
                let (sin, cos) = (k as f64 * std::f64::consts::FRAC_PI_2).sin_cos();
                out.push(head + ((a * cos + b * sin) * 0.3 + up * 0.14) * f.size);
            }
            out.push(head + up * (0.28 * f.size));
            out.iter().map(|p| p.to_array()).collect::<Vec<_>>()
        });
        out.extend(heads.concat());
        out
    }

    pub fn mesh(&self, wind: DVec3) -> Mesh {
        let mut faces = Vec::with_capacity(self.blades.len() * 2 + self.flowers.len() * 18);
        let mut colors = Vec::new();
        let mut at = 0u32;
        let mut face = |tag: &str, indices: Vec<u32>, up: Option<DVec3>| {
            // On level ground: none.
            let up = up.filter(|n| n.y < 0.995);
            faces.push(Face {
                uvs: up.map_or(Vec::new(), |n| {
                    vec![[n.x as f32, n.z as f32]; indices.len()]
                }),
                indices,
                tag: Some(tag.to_owned()),
            });
        };
        let mut stalk = |s: &Stalk, at: u32, face: &mut AddFace| {
            face("grass", vec![at, at + 1, at + 2, at + 3], Some(s.ground));
            face("grass", vec![at + 3, at + 2, at + 4], Some(s.ground));
            let middle = s.foot.lerp(s.tip, 0.6);
            colors.extend([s.foot, s.foot, middle, middle, s.tip].map(|c| c.min(Vec3::ONE)));
        };
        for s in &self.blades {
            stalk(s, at, &mut face);
            at += CORNERS as u32;
        }
        let mut heads = Vec::new();
        for f in &self.flowers {
            stalk(&f.stalk, at, &mut face);
            heads.push(f);
            at += CORNERS as u32;
            let round = (PETALS * 2) as u32;
            for k in 0..PETALS as u32 {
                let (tip, side) = (2 * k, 2 * k + 1);
                let before = (2 * k + round - 1) % round;
                face(
                    "petal",
                    vec![at, at + 1 + before, at + 1 + tip, at + 1 + side],
                    None,
                );
            }
            let heart = at + 1 + round;
            for k in 0..4 {
                face(
                    "heart",
                    vec![heart + k, heart + (k + 1) % 4, heart + 4],
                    None,
                );
            }
            at = heart + 5;
        }
        // Colours of the heads go between those of the stalks.
        let mut all = Vec::with_capacity(at as usize);
        let split = self.blades.len() * CORNERS;
        all.extend(colors[..split].iter().map(|c| c.to_array()));
        for (f, s) in heads.iter().zip(colors[split..].chunks_exact(CORNERS)) {
            all.extend(s.iter().map(|c| c.to_array()));
            all.push((f.color * 0.75).to_array());
            all.extend(vec![f.color.to_array(); PETALS * 2]);
            // Yellow, or dark in a yellow flower.
            let yellow = f.color.x > 0.5 && f.color.y > 0.35 && f.color.z < 0.3;
            let heart = if yellow {
                [0.35, 0.14, 0.02]
            } else {
                [0.85, 0.55, 0.04]
            };
            all.extend([heart; 5]);
        }
        Mesh {
            positions: self.points(wind, 0.0),
            faces,
            colors: all,
            smooth_deg: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eye(half: f64) -> Eye {
        Eye {
            at: DVec2::new(10.0, 5.0),
            high: 1.6,
            ahead: DVec2::X,
            half,
            near: 0.3,
        }
    }

    fn meadow() -> Meadow {
        Meadow {
            count: 20_000,
            radius: 40.0,
            height: 0.2,
            flowers: 10.0,
            flower_colors: vec![Vec3::ONE, Vec3::new(0.9, 0.6, 0.1)],
            seed: 3,
        }
    }

    fn flat(p: DVec2) -> Option<Spot> {
        (p.y < 12.0).then_some(Spot {
            y: 2.0,
            normal: DVec3::Y,
            color: Vec3::new(0.1, 0.2, 0.05),
            grows: 1.0,
        })
    }

    #[test]
    fn grass_is_thick_near_the_eye_and_only_where_it_looks_and_may_grow() {
        let g = grow(&meadow(), &[eye(0.6)], flat);
        assert!(g.count() > 15_000, "{}", g.count());
        let m = g.mesh(DVec3::ZERO);
        assert_eq!(m.positions.len(), m.colors.len());
        assert_eq!(m.positions.len(), g.count() * 5 + g.flowers() * 23);
        assert!(m
            .faces
            .iter()
            .all(|f| f.indices.iter().all(|i| (*i as usize) < m.positions.len())));
        let far = |b: &Stalk| (DVec2::new(b.root.x, b.root.z) - DVec2::new(10.0, 5.0)).length();
        let many = |a: f64, b: f64| {
            let all = g
                .blades
                .iter()
                .filter(|s| far(s) >= a && far(s) < b)
                .count();
            all as f64 / (0.6 * (b * b - a * a))
        };
        let (near, mid, away) = (many(0.4, 2.0), many(8.0, 10.0), many(28.0, 32.0));
        assert!(near > 4.0 * mid && mid > 5.0 * away, "{near} {mid} {away}");
        for b in &g.blades {
            let to = DVec2::new(b.root.x - 10.0, b.root.z - 5.0);
            assert!(to.angle_to(DVec2::X).abs() < 0.61 && b.root.z < 12.0);
            assert!((b.root.y - 2.0).abs() < 0.02 && b.up.y > 0.0);
        }
        assert!(g.flowers() > 50, "{}", g.flowers());
        // Eyes at the same place do not double it.
        let two = grow(&meadow(), &[eye(0.6), eye(0.6)], flat);
        assert!((two.count() as f64 / g.count() as f64 - 0.5).abs() < 0.1);
    }

    #[test]
    fn wind_bends_the_tips_and_leaves_the_roots() {
        let g = grow(&meadow(), &[eye(std::f64::consts::PI)], flat);
        let (still, blown) = (g.points(DVec3::ZERO, 0.0), g.points(DVec3::X * 4.0, 1.0));
        let mut moved = 0.0;
        for (a, b) in still
            .chunks_exact(5)
            .zip(blown.chunks_exact(5))
            .take(g.count())
        {
            assert_eq!(a[0], b[0]);
            moved += b[4][0] - a[4][0];
        }
        let mean = moved / g.count() as f64;
        assert!(mean > 0.02 && mean < 0.2, "{mean}");
    }
}
