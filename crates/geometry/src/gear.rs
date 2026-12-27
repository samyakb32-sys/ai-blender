//! Gear wheels with the tooth shape real ones have (involutes), so that they run in each other
//! without gaps and without cutting in.

use super::extrude::{extrude, Region, Rounding};
use super::{Face, Mesh};
use glam::{DVec2, DVec3};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

/// The teeth of a wheel. All that run in each other have the same `module` and `pressure`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Teeth {
    pub count: u32,
    /// Millimetres of diameter for each tooth, in metres: a wheel is `count * module` wide
    /// where the teeth meet.
    pub module: f64,
    /// How steep the flanks are, in radians; 20 degrees is usual.
    pub pressure: f64,
    /// How much narrower a tooth is than its gap, in modules.
    pub play: f64,
}

/// What a toothed thing is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Wheel,
    /// Teeth on the inside.
    Ring,
    /// Teeth in a straight row.
    Rack,
}

/// What is known of a mesh with teeth, so that others can run in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gear {
    pub kind: Kind,
    pub teeth: Teeth,
    pub depth: f64,
    /// How far the teeth wind round in radians for each metre along the axis (0, 1, 2: x, y,
    /// z); of a rack, how far they shift.
    pub wind: f64,
    pub axis: usize,
}

impl Gear {
    /// In the mesh: where its first tooth points, and a quarter turn on from there; the axis is
    /// their cross product.
    pub fn sides(&self) -> [DVec3; 2] {
        let [first, second] = match self.axis {
            0 => [DVec3::Z, DVec3::Y],
            1 => [DVec3::X, DVec3::Z],
            _ => return [DVec3::X, DVec3::Y],
        };
        // The teeth of a rack point to the second; round ones look the same in a mirror.
        match self.kind {
            Kind::Rack => [first, second],
            _ => [first, -second],
        }
    }
}

/// How far teeth stand out from where they meet, and how deep their gaps are, in modules.
const OUT: f64 = 1.0;
const DEEP: f64 = 1.25;

impl Teeth {
    /// Half the width of the wheel where its teeth meet those of others.
    pub fn radius(&self) -> f64 {
        f64::from(self.count) * self.module / 2.0
    }

    /// Half the angle a tooth takes up at a radius, or a gap of a ring.
    fn half(&self, r: f64, play: f64) -> f64 {
        let n = f64::from(self.count);
        let base = self.radius() * self.pressure.cos();
        let inv = |a: f64| a.tan() - a;
        let at = |r: f64| inv((base / r).min(1.0).acos());
        let mut half = PI / (2.0 * n) - play * self.module / (2.0 * self.radius());
        half += inv(self.pressure) - at(r.max(base));
        if r < base {
            // Below the circle the flanks unroll from, the corners of the others need room.
            half -= (base - r) / base * 0.35 * (1.0 - (n / 40.0).min(1.0));
        }
        half
    }

    /// The outline, counter-clockwise, with the middle of a tooth at +X. Teeth
    /// reach from the first to the second radius.
    fn line(&self, [low, high]: [f64; 2], play: f64) -> Vec<DVec2> {
        let n = f64::from(self.count);
        let base = self.radius() * self.pressure.cos();
        // A tooth that ends in a point is cut off before.
        let least = 0.12 * self.module / high;
        let mut top = high;
        while self.half(top, play) < least && top > self.radius() {
            top -= self.module * 0.02;
        }
        let mut flank: Vec<f64> = Vec::new();
        let foot = low.max(base);
        if low < base * 0.999 {
            flank.extend([low, (low + base) / 2.0]);
        }
        const STEPS: usize = 6;
        for k in 0..=STEPS {
            // Closer together near the base, where it bends most.
            let s = (k as f64 / STEPS as f64).powf(1.5);
            flank.push(foot + (top - foot) * s);
        }
        let mut out = Vec::with_capacity(self.count as usize * (flank.len() * 2 + 2));
        let at = |r: f64, a: f64| DVec2::from_angle(a) * r;
        for k in 0..self.count {
            let mid = TAU * f64::from(k) / n;
            for r in &flank {
                out.push(at(*r, mid - self.half(*r, play).max(least * 0.5)));
            }
            out.push(at(top, mid));
            for r in flank.iter().rev() {
                out.push(at(*r, mid + self.half(*r, play).max(least * 0.5)));
            }
            out.push(at(low, mid + PI / n));
        }
        out
    }

    /// A wheel; the middle of a tooth is at +X.
    pub fn wheel(&self) -> Vec<DVec2> {
        let r = self.radius();
        self.line(
            [r - DEEP * self.module, r + OUT * self.module],
            self.play / 2.0,
        )
    }

    /// The opening of a ring with teeth on its inside; the middle of a gap is at +X.
    pub fn opening(&self) -> Vec<DVec2> {
        let r = self.radius();
        let base = r * self.pressure.cos();
        let low = (r - OUT * self.module).max(base);
        self.line([low, r + DEEP * self.module], -self.play / 2.0)
    }

    /// A straight row of teeth that point to +Y and meet others at y = 0, the middle of the
    /// first of `count` at x = 0; `body` metres thick below the teeth.
    pub fn rack(&self, body: f64) -> Vec<DVec2> {
        let (m, pitch) = (self.module, PI * self.module);
        let slope = self.pressure.tan();
        let half = |y: f64| pitch / 4.0 - self.play * m / 4.0 - y * slope;
        let (top, low) = (OUT * m, -DEEP * m);
        let mut out = vec![
            DVec2::new(-pitch / 2.0, low - body),
            DVec2::new((f64::from(self.count) - 0.5) * pitch, low - body),
        ];
        out.push(DVec2::new(out[1].x, low));
        for k in (0..self.count).rev() {
            let x = f64::from(k) * pitch;
            for (side, y) in [(1.0, low), (1.0, top), (-1.0, top), (-1.0, low)] {
                out.push(DVec2::new(x + side * half(y), y));
            }
        }
        out.push(DVec2::new(-pitch / 2.0, low));
        out
    }
}

/// A circle, as smooth as its size asks for.
pub fn circle(r: f64, sides: u32) -> Vec<DVec2> {
    let at = |k: u32| DVec2::from_angle(TAU * f64::from(k) / f64::from(sides)) * r;
    (0..sides).map(at).collect()
}

/// Openings between `n` spokes, from the hub at `r0` to the rim at `r1`, spokes `wide` metres wide.
pub fn between_spokes(n: u32, r0: f64, r1: f64, wide: f64) -> Vec<Vec<DVec2>> {
    let part = TAU / f64::from(n);
    let round = (r1 - r0).min(r0 * part) * 0.16;
    let one = |k: u32| {
        let mid = part * (f64::from(k) + 0.5);
        // Half the angle that is open at a radius.
        let open = |r: f64| part / 2.0 - (wide / 2.0 / r).min(1.0).asin();
        let mut out = Vec::new();
        let steps = (48 / n).clamp(3, 16);
        for (r, dir) in [(r1, 1.0), (r0, -1.0)] {
            let a = open(r) - round / r;
            for s in 0..=steps {
                let t = f64::from(s) / f64::from(steps) * 2.0 - 1.0;
                out.push(DVec2::from_angle(mid + dir * t * a) * r);
            }
            // The corner, cut off.
            let inner = r - dir * round;
            out.push(DVec2::from_angle(mid + dir * open(inner)) * inner);
            let next = if dir > 0.0 { r0 + round } else { r1 - round };
            out.push(DVec2::from_angle(mid + dir * open(next)) * next);
        }
        out
    };
    (0..n).map(one).collect()
}

/// A solid of this outline from z = -depth/2 to depth/2, with small bevels if they fit. With
/// `twist` radians the teeth, farther out than `from`, wind from one end to the other.
pub fn solid(
    outer: Vec<DVec2>,
    holes: Vec<Vec<DVec2>>,
    depth: f64,
    bevel: f64,
    twist: f64,
) -> Mesh {
    let region = [Region { outer, holes }];
    if twist == 0.0 {
        let mut width = bevel.min(depth * 0.2);
        for _ in 0..4 {
            let round = Rounding { width, segments: 1 };
            if let Ok(m) = extrude(&region, depth, Some(round)) {
                return m;
            }
            width *= 0.5;
        }
    }
    let flat = extrude(&region, depth, None).unwrap_or_default();
    if twist == 0.0 {
        return flat;
    }
    wound(flat, depth, twist)
}

/// Walls in steps from end to end, every one turned a little further.
fn wound(flat: Mesh, depth: f64, twist: f64) -> Mesh {
    let steps = ((twist.abs() / 0.06).ceil() as usize).clamp(2, 48);
    let mut out = Mesh::default();
    let half = depth / 2.0;
    let turned = |p: [f64; 3], z: f64| {
        let q = DVec2::from_angle(twist * z / depth).rotate(DVec2::new(p[0], p[1]));
        [q.x, q.y, z]
    };
    out.positions = flat.positions.iter().map(|p| turned(*p, p[2])).collect();
    // Points between, for each one at the back.
    let mut between: HashMap<u32, Vec<u32>> = HashMap::new();
    for f in &flat.faces {
        let wall = matches!(f.tag.as_deref(), Some("side" | "hole")) && f.indices.len() == 4;
        if !wall {
            out.faces.push(f.clone());
            continue;
        }
        // Back, back, front, front.
        let mut line = |back: u32, front: u32| -> Vec<u32> {
            let known = between.entry(back).or_insert_with(|| {
                let p = flat.positions[back as usize];
                let mut all = vec![back];
                for k in 1..steps {
                    all.push(out.positions.len() as u32);
                    let z = -half + depth * k as f64 / steps as f64;
                    out.positions.push(turned(p, z));
                }
                all.push(front);
                all
            });
            known.clone()
        };
        let (a, b) = (
            line(f.indices[0], f.indices[3]),
            line(f.indices[1], f.indices[2]),
        );
        let mix = |i: usize, j: usize, k: usize| {
            let t = k as f32 / steps as f32;
            [0, 1].map(|c| f.uvs[i][c] + (f.uvs[j][c] - f.uvs[i][c]) * t)
        };
        for k in 0..steps {
            let uvs = match f.uvs.len() {
                4 => vec![
                    mix(0, 3, k),
                    mix(1, 2, k),
                    mix(1, 2, k + 1),
                    mix(0, 3, k + 1),
                ],
                _ => vec![],
            };
            out.faces.push(Face {
                indices: vec![a[k], b[k], b[k + 1], a[k + 1]],
                uvs,
                tag: f.tag.clone(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::Area;

    fn placed(line: &[DVec2], turn: f64, at: DVec2) -> Vec<DVec2> {
        let r = DVec2::from_angle(turn);
        line.iter().map(|p| r.rotate(*p) + at).collect()
    }

    fn teeth(count: u32) -> Teeth {
        Teeth {
            count,
            module: 1.0,
            pressure: 20f64.to_radians(),
            play: 0.08,
        }
    }

    fn area(line: Vec<DVec2>) -> Area {
        Area::new(vec![line], false)
    }

    #[test]
    fn wheels_run_in_each_other_without_cutting_in() {
        for (na, nb) in [(20, 20), (12, 40), (9, 30), (24, 60)] {
            let (a, b) = (teeth(na), teeth(nb));
            let (wa, wb) = (a.wheel(), b.wheel());
            let far = a.radius() + b.radius();
            let mut most: f64 = 0.0;
            for k in 0..12 {
                let ta = TAU / f64::from(na) * f64::from(k) / 12.0;
                let tb = PI - ta * f64::from(na) / f64::from(nb) + PI / f64::from(nb);
                let x = placed(&wa, ta, DVec2::ZERO);
                let y = placed(&wb, tb, DVec2::new(far, 0.0));
                most = most.max(area(x).common(&area(y)).size());
                // They do touch: a little closer they cut in.
                let near = placed(&wb, tb, DVec2::new(far - 0.25, 0.0));
                let x = placed(&wa, ta, DVec2::ZERO);
                assert!(area(x).common(&area(near)).size() > 0.01, "{na} {nb}");
            }
            println!("{na} {nb}: {most:.4}");
            assert!(most < 0.02, "{na} and {nb} teeth cut in by {most}");
        }
    }

    #[test]
    fn a_wheel_runs_inside_a_ring() {
        for (na, nb) in [(16, 48), (20, 60)] {
            let (a, b) = (teeth(na), teeth(nb));
            let far = b.radius() - a.radius();
            for k in 0..12 {
                let ta = TAU / f64::from(na) * f64::from(k) / 12.0;
                let tb = ta * f64::from(na) / f64::from(nb);
                let x = placed(&a.wheel(), ta, DVec2::new(far, 0.0));
                let whole = area(x.clone()).size();
                let y = placed(&b.opening(), tb, DVec2::ZERO);
                let inside = area(x).common(&area(y)).size();
                assert!(whole - inside < 0.02, "{na} {nb}: {}", whole - inside);
            }
        }
    }

    #[test]
    fn solids_are_closed_straight_and_wound() {
        let t = teeth(24);
        for twist in [0.0, 0.3] {
            let holes = [vec![circle(2.0, 32)], between_spokes(5, 3.5, 8.5, 1.5)].concat();
            let m = solid(t.wheel(), holes, 4.0, 0.06, twist);
            let top = m.topology();
            assert!(top.closed_manifold, "{twist}: {top:?}");
            assert_eq!(top.genus, Some(6));
        }
        let ring = solid(circle(29.0, 96), vec![teeth(48).opening()], 4.0, 0.06, 0.0);
        assert!(ring.topology().closed_manifold);
        let rack = solid(teeth(10).rack(1.5), vec![], 4.0, 0.06, 0.0);
        assert!(rack.topology().closed_manifold);
    }
}
