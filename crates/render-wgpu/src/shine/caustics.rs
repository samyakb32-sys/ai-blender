//! Light that glass and mirrors gather into bright spots and lines.
//!
//! Paths from the camera hardly ever find a small lamp through a glass ball. So light is sent
//! out from the lamps, at just the things that bend it, and followed to where it falls on
//! something matt; what falls near a place is its light (photon mapping, Jensen 1996). For
//! straight rays from the lamps these things are then as good as opaque.

use glam::Vec3;

use super::paths::{Dice, Glowing};
use super::{Crossed, Inside, Path, Tracer};
use crate::par;
use crate::prep::LightKind;

/// Photons all in all: at least, at most, and one for how many paths from the camera.
const PHOTONS: [u64; 2] = [1_500_000, 16_000_000];
const PATHS: u64 = 8;
/// For one lamp and one thing at least and at most, as shares of these.
const FEW: usize = 120;
const MANY: usize = 4;
/// How many should fall near a place, if spread over what the thing itself would shade.
const NEAR: f32 = 150.0;
/// Things that gather light at most, and how large in metres.
const THINGS: usize = 48;
const LARGE: f32 = 12.0;

#[derive(Clone, Copy, Default)]
struct Photon {
    pos: Vec3,
    n: Vec3,
    light: Vec3,
}

/// Light by way of one thing, in cells as wide as it is smeared.
struct Spots {
    radius: f32,
    min: Vec3,
    max: Vec3,
    photons: Vec<Photon>,
    /// Where the photons of a cell start: cells are numbered by a hash.
    start: Vec<u32>,
}

fn cell(p: Vec3, radius: f32) -> [i32; 3] {
    (p / radius).floor().as_ivec3().to_array()
}

fn number([x, y, z]: [i32; 3], size: usize) -> usize {
    let h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    (h ^ h >> 15) as usize & (size - 1)
}

impl Spots {
    fn new(mut photons: Vec<Photon>, radius: f32) -> Option<Spots> {
        if photons.is_empty() {
            return None;
        }
        let size = photons.len().next_power_of_two();
        photons.sort_by_cached_key(|p| number(cell(p.pos, radius), size));
        let mut start = vec![0u32; size + 1];
        for p in &photons {
            start[number(cell(p.pos, radius), size) + 1] += 1;
        }
        for i in 0..size {
            start[i + 1] += start[i];
        }
        let (min, max) = photons
            .iter()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(a, b), p| {
                (a.min(p.pos), b.max(p.pos))
            });
        Some(Spots {
            radius,
            min: min - radius,
            max: max + radius,
            photons,
            start,
        })
    }

    fn at(&self, pos: Vec3, n: Vec3) -> Vec3 {
        if pos.cmplt(self.min).any() || pos.cmpgt(self.max).any() {
            return Vec3::ZERO;
        }
        let r2 = self.radius * self.radius;
        let low = cell(pos - self.radius, self.radius);
        let mut seen = [usize::MAX; 27];
        let mut sum = Vec3::ZERO;
        for i in 0..27 {
            let c = [low[0] + i % 3, low[1] + i / 3 % 3, low[2] + i / 9];
            let at = number(c, self.start.len() - 1);
            // Two cells may share a number.
            let i = i as usize;
            if seen[..i].contains(&at) {
                continue;
            }
            seen[i] = at;
            for p in &self.photons[self.start[at] as usize..self.start[at + 1] as usize] {
                let d = p.pos - pos;
                let d2 = d.length_squared();
                if d2 < r2 && p.n.dot(n) > 0.5 && d.dot(n).abs() < self.radius * 0.4 {
                    sum += p.light * (1.0 - d2 / r2);
                }
            }
        }
        sum * (2.0 / (std::f32::consts::PI * r2))
    }
}

/// Gathered light everywhere.
pub struct Caustics {
    /// Photons in two halves, for the two halves of a pixel's paths: where they do not agree
    /// it is noise, which the denoiser cannot tell otherwise.
    spots: [Vec<Spots>; 2],
    /// Which objects gather it.
    pub things: Vec<bool>,
}

impl Caustics {
    /// Light that falls on a place this way, per square metre.
    pub fn at(&self, pos: Vec3, n: Vec3, half: usize) -> Vec3 {
        self.spots[half].iter().map(|s| s.at(pos, n)).sum()
    }
}

/// A direction out of a cone around an axis, given the cosine of its half angle, and the solid
/// angle of the cone.
fn within(axis: Vec3, low: f32, (u, v): (f32, f32)) -> (Vec3, f32) {
    let c = 1.0 - u * (1.0 - low);
    let r = (1.0 - c * c).max(0.0).sqrt();
    let (a, b) = axis.any_orthonormal_pair();
    let (sin, cos) = (v * std::f32::consts::TAU).sin_cos();
    let dir = (a * (cos * r) + b * (sin * r) + axis * c).normalize();
    (dir, std::f32::consts::TAU * (1.0 - low))
}

/// Where a photon starts: from, direction, and its light times the number sent.
type Start = (Vec3, Vec3, Vec3);

impl Tracer<'_> {
    pub fn caustics(&self, glowing: Option<&Glowing>, paths: u64) -> Option<Caustics> {
        let scene = self.scene();
        let mut found: Vec<(usize, Vec3, f32)> = Vec::new();
        for (i, o) in scene.objects.iter().enumerate() {
            let m = &o.source.instance;
            let glass = m.transmission() > 0.5 && !o.thin;
            let mirror = m.params[0] > 0.6 && m.params[1] < 0.25;
            let (lo, hi) = o.bounds();
            let radius = (hi - lo).length() * 0.5;
            let large = radius >= LARGE || radius <= 0.0;
            if (mirror || glass && !scene.plates(i)) && !large && !o.ground {
                found.push((i, (lo + hi) * 0.5, radius));
            }
        }
        found.sort_by(|a, b| b.2.total_cmp(&a.2));
        found.truncate(THINGS);
        let lamps: Vec<Option<usize>> = (0..self.light.lights.len())
            .filter(|&i| self.light.lights[i].shadows)
            .map(Some)
            .chain(glowing.map(|_| None))
            .collect();
        if found.is_empty() || lamps.is_empty() {
            return None;
        }
        let all = (paths / PATHS).clamp(PHOTONS[0], PHOTONS[1]) as usize;
        let each = (all / (found.len() * lamps.len())).clamp(all / FEW, all / MANY);
        let mut things = vec![false; scene.objects.len()];
        let mut spots = [Vec::new(), Vec::new()];
        for &(thing, center, radius) in &found {
            things[thing] = true;
            let mut all = [Vec::new(), Vec::new()];
            for (k, lamp) in lamps.iter().enumerate() {
                let link = lamp.map_or(Default::default(), |i| self.light.lights[i].link);
                if !link.on(scene.objects[thing].source.instance.sets) {
                    continue;
                }
                let parts = 256;
                let n = each / parts;
                let seed = (thing * 64 + k) as u32 | 0x4000_0000;
                let found = par::map(parts, |part| {
                    (part * n..(part + 1) * n)
                        .filter_map(|i| {
                            let mut dice = Dice::half(seed, i as u32);
                            let (org, dir, light) =
                                self.start(*lamp, glowing, (center, radius), &mut dice)?;
                            let light = light / (n * parts) as f32;
                            let (p, tri) = self.photon(org, dir, light, thing as u32, &mut dice)?;
                            if !link.on(self.sets(tri)) {
                                return None;
                            }
                            Some((i, p))
                        })
                        .collect::<Vec<_>>()
                });
                for (i, mut p) in found.into_iter().flatten() {
                    p.light *= 2.0;
                    all[i & 1].push(p);
                }
            }
            let sent = (each * lamps.len().min(2)) as f32;
            let wide = radius * 2.0 * (NEAR / sent).sqrt();
            for (spots, all) in spots.iter_mut().zip(all) {
                spots.extend(Spots::new(all, wide.max(radius * 0.02)));
            }
        }
        Some(Caustics { spots, things })
    }

    fn start(
        &self,
        lamp: Option<usize>,
        glowing: Option<&Glowing>,
        (center, radius): (Vec3, f32),
        dice: &mut Dice,
    ) -> Option<Start> {
        // Every direction from a point to the ball around the thing.
        let aim = |from: Vec3, (u, v): (f32, f32)| {
            let to = center - from;
            let d2 = to.length_squared();
            let low = if d2 > radius * radius * 1.0001 {
                (1.0 - radius * radius / d2).sqrt()
            } else {
                -1.0
            };
            within(to.normalize_or(Vec3::Y), low, (u, v))
        };
        let Some(i) = lamp else {
            let g = glowing?;
            let (tri, share) = g.pick(dice.one());
            let t = &self.scene.tris[tri as usize];
            let (a, c) = dice.two();
            let r = a.sqrt();
            let (u, v) = (r * (1.0 - c), r * c);
            let across = t.e1.cross(t.e2);
            let from = t.v0 + t.e1 * u + t.e2 * v;
            let (dir, angle) = aim(from, dice.two());
            let k = across.dot(dir).abs() * 0.5 * angle / share.max(1e-12);
            // It shines from both sides: start on the one it leaves.
            let side = across.normalize_or_zero();
            let from = from + side * side.dot(dir).signum() * self.scene.skin(from);
            return Some((from, dir, self.glow_at(tri, u, v) * k));
        };
        let place = dice.two();
        let way = dice.two();
        if let Some(l) = self.light.panel(i) {
            let from = l.at(place);
            let (dir, angle) = aim(from, way);
            let k = dir.dot(l.front);
            let area = l.x.length() * l.y.length() * 4.0;
            let from = from + l.front * self.scene.skin(from);
            return (k > 0.0).then(|| (from, dir, l.light * (k * area * angle)));
        }
        match self.light.lights[i].kind {
            LightKind::Directional(_) => {
                let l = self.light.arriving(i, center, place);
                let (a, b) = l.dir.any_orthonormal_pair();
                let (sin, cos) = (way.1 * std::f32::consts::TAU).sin_cos();
                let r = way.0.sqrt() * radius;
                let at = center + a * (cos * r) + b * (sin * r);
                let l2 = self.light.arriving(i, at, place);
                let area = std::f32::consts::PI * radius * radius;
                let far = (self.scene.radius * 4.0).max(radius * 2.0);
                Some((at + l.dir * far, -l.dir, l2.light * area))
            }
            LightKind::Point(p) | LightKind::Spot { pos: p, .. } => {
                let p = p.as_vec3();
                let (mut dir, mut angle) = aim(p, way);
                if let LightKind::Spot {
                    dir: axis,
                    cos_outer,
                    ..
                } = self.light.lights[i].kind
                {
                    // Of a narrow beam, not where it does not shine.
                    let own = within(axis.as_vec3(), cos_outer as f32, way);
                    if own.1 < angle {
                        (dir, angle) = own;
                    }
                }
                // What a place a metre away would get, and the lamp's own reach at the thing.
                let far = (center - p).length().max(radius);
                let l = self.light.arriving(i, p + dir * far, (0.0, 0.0));
                let size = self.light.lights[i].radius as f32;
                let near = far - l.max;
                let (a, b) = dir.any_orthonormal_pair();
                let (sin, cos) = (place.1 * std::f32::consts::TAU).sin_cos();
                let r = place.0.sqrt() * size;
                let from = p + a * (cos * r) + b * (sin * r) + dir * near.max(0.0);
                Some((from, dir, l.light * (far * far * angle)))
            }
            LightKind::Area { .. } => None,
        }
    }

    /// Follows light from a lamp by way of one thing to where it falls on something matt.
    fn photon(
        &self,
        mut org: Vec3,
        mut dir: Vec3,
        mut light: Vec3,
        thing: u32,
        dice: &mut Dice,
    ) -> Option<(Photon, u32)> {
        let mut p = Path {
            weight: 0.0,
            depth: 0,
            straight: false,
            inside: Inside::default(),
            turn: (0.0, 0.0),
            rough: 0.0,
            split: false,
            crossed: Crossed::default(),
            whole: 0,
            gone: 0,
            panels: false,
            wave: 0.0,
        };
        if light.max_element() <= 0.0 {
            return None;
        }
        let whole = light.max_element();
        let mut met = false;
        for _ in 0..40 {
            let (h, s) = self.meet(org, dir, &p).ok()?;
            if let Some(k) = p
                .inside
                .object()
                .and_then(|o| self.scene.objects[o as usize].source.absorbs)
            {
                light *= (-k * h.t).exp();
            }
            p.crossed = p.crossed.and((s.object, s.front), h.t);
            let left = s.solid * if s.fade.0 > 0 { s.fade.1 } else { 1.0 };
            let o = self.scene.object(h.tri);
            let sheet = o.thin && s.glass > 0.5;
            if sheet || left < 1.0 && dice.one() >= left {
                if sheet {
                    let f = super::fresnel(-s.n.dot(dir), 1.0 / s.ior);
                    light *= s.base * ((1.0 - f) / (1.0 + f));
                }
                (org, p) = self.across(&s, dir, p);
                continue;
            }
            // Others that gather light have their own photons.
            if !met && s.object != thing {
                return None;
            }
            let turn = dice.two();
            if s.glass > 0.5 {
                p.turn = turn;
                let mut g = self.bend(&s, dir, &p);
                if dice.one() < g.f {
                    light *= g.shine / g.f;
                    dir = s.mirror(dir, s.facet(turn));
                    org = s.pos + s.geo * self.scene.skin(s.pos);
                    p.crossed = Crossed::default();
                } else {
                    let chance = 1.0 - g.f;
                    if s.dispersion > 0.0 && p.wave == 0.0 && s.front {
                        let (c, wave) = crate::film::hue(dice.one());
                        light *= c;
                        p.wave = wave;
                        g = self.bend(&s, dir, &p);
                    }
                    light *= g.tint * (Vec3::ONE - g.shine) * (s.glass / chance.max(1e-6));
                    p.inside = g.inside;
                    dir = g.through;
                    (org, p) = self.across(&s, dir, p);
                }
            } else if s.metallic > 0.6 && s.rough < 0.25 {
                light *= s.f0();
                dir = s.mirror(dir, s.facet(turn));
                org = s.pos + s.geo * self.scene.skin(s.pos);
                p.crossed = Crossed::default();
            } else {
                return met.then_some((
                    Photon {
                        pos: s.pos,
                        n: s.n,
                        light,
                    },
                    s.at.0,
                ));
            }
            met = true;
            let on = (light.max_element() / whole).min(1.0);
            if on < 0.1 {
                if dice.one() >= on * 10.0 {
                    return None;
                }
                light /= on * 10.0;
            }
        }
        None
    }
}
