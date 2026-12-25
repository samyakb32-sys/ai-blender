//! Clouds in the sky: heaps with flat bottoms and thin veils of ice high up.

use engine3d_runtime::{CloudKind, Clouds};
use glam::{DVec3, Vec3};

/// Radius of the earth in metres: far clouds sink towards the horizon.
const EARTH: f64 = 6_371_000.0;
/// Share of light a metre of dense cloud takes away.
const THICK: f64 = 0.028;
/// Clouds pale into the horizon over this distance.
const PALE: f64 = 26_000.0;
/// Lattice of random numbers, repeated.
const SIDE: usize = 64;
/// Places in a map of their shadows along each side.
const SHADES: usize = 512;
/// Share of the sun's light that still falls on the ground below the thickest cloud.
const LEFT: f64 = 0.1;

/// Shadows of clouds on the land: how much of the light of one lamp, the sun or the moon, gets
/// down to a place. As a map of the level y = 0, and other heights along the light.
pub struct Shade {
    /// The lamp among all.
    pub light: usize,
    /// Smallest x and z of the map, and one over its size.
    from: [f32; 2],
    per: f32,
    /// Metres the light goes aside for each metre down.
    lean: [f32; 2],
    /// Beyond the map.
    mean: f32,
    /// Rows along x.
    pub share: Vec<f32>,
}

impl Shade {
    /// Around `middle` (x and z), at least `reach` metres to all sides. Real shadows are as wide
    /// as the clouds, a kilometre and more: a valley would lie in one as a whole, or in none.
    /// Nobody can tell which cloud a shadow belongs to, so they are made to fit the land, and
    /// lie so that its middle has sun and shade is near.
    pub fn new(of: &Clouds, light: usize, to_light: DVec3, middle: [f64; 2], reach: f64) -> Shade {
        let field = Field::new(of, to_light, DVec3::ZERO, DVec3::ZERO);
        let half = (reach * 1.1).clamp(2500.0, 12_000.0);
        let from = middle.map(|m| m - half);
        let lean = [to_light.x / to_light.y, to_light.z / to_light.y];
        let texel = 2.0 * half / SHADES as f64;
        let small = (reach / 4500.0).clamp(0.06, 1.0);
        let near = (reach * 0.1).max(20.0);
        let ring = |off: [f64; 2], r: f64, n: usize| {
            let at = (0..n).map(|i| {
                let (s, c) = (i as f64 / n as f64 * std::f64::consts::TAU).sin_cos();
                field.shade(off[0] + c * r / small, off[1] + s * r / small, lean)
            });
            at.sum::<f64>() / n as f64
        };
        let tries = crate::par::map(256, |i| {
            let wide = of.height * 1.25;
            let off = [(i % 16) as f64 * 0.83 * wide, (i / 16) as f64 * 0.83 * wide];
            let lit = 0.5 * ring(off, 0.0, 1) + 0.5 * ring(off, near, 6);
            let shade = ring(off, near * 3.0, 12);
            (2.0 * lit - (shade - (1.0 - 0.6 * of.cover)).abs(), off)
        });
        let best = tries.into_iter().max_by(|a, b| a.0.total_cmp(&b.0));
        let off = best.map_or([0.0; 2], |b| b.1);
        let rows = crate::par::map(SHADES, |j| {
            (0..SHADES)
                .map(|i| {
                    let x = from[0] + (i as f64 + 0.5) * texel;
                    let z = from[1] + (j as f64 + 0.5) * texel;
                    // Where that is among the clouds.
                    let among = |v: f64, k: usize| (v - middle[k] - of.shift[k]) / small + off[k];
                    field.shade(among(x, 0), among(z, 1), lean) as f32
                })
                .collect::<Vec<_>>()
        });
        let share: Vec<f32> = rows.into_iter().flatten().collect();
        Shade {
            light,
            from: from.map(|v| v as f32),
            per: (0.5 / half) as f32,
            lean: lean.map(|v| v as f32),
            mean: share.iter().sum::<f32>() / share.len() as f32,
            share,
        }
    }

    /// For the shader: [`Self::at`] there is `cloud_share`.
    pub fn uniform(&self) -> [[f32; 4]; 2] {
        [
            [
                self.from[0],
                self.from[1],
                self.per,
                self.light as f32 + 1.0,
            ],
            [self.lean[0], self.lean[1], self.mean, SHADES as f32],
        ]
    }

    /// Share of the light at a place.
    pub fn at(&self, p: Vec3) -> f32 {
        let u = (p.x - self.lean[0] * p.y - self.from[0]) * self.per;
        let v = (p.z - self.lean[1] * p.y - self.from[1]) * self.per;
        let edge = u.min(v).min(1.0 - u).min(1.0 - v);
        if edge.is_nan() || edge <= 0.0 {
            return self.mean;
        }
        let (x, y) = (u * SHADES as f32 - 0.5, v * SHADES as f32 - 0.5);
        let last = SHADES as f32 - 1.0;
        let at = |i: f32, j: f32| {
            self.share[j.clamp(0.0, last) as usize * SHADES + i.clamp(0.0, last) as usize]
        };
        let (i, j) = (x.floor(), y.floor());
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let row = |j: f32| mix(at(i, j), at(i + 1.0, j), x - i);
        let own = mix(row(j), row(j + 1.0), y - j);
        mix(self.mean, own, (edge * 20.0).min(1.0))
    }
}

/// Light that comes from clouds in some direction, and the share of the light behind them that
/// gets through.
#[derive(Clone, Copy)]
pub struct Seen {
    pub light: DVec3,
    pub clear: f64,
}

pub struct Field {
    of: Clouds,
    lattice: Vec<f32>,
    to_sun: DVec3,
    /// Of the sun and of the whole sky, in lux.
    sunlight: DVec3,
    skylight: DVec3,
    /// From what share of the slow noise up there is cloud.
    from: f64,
}

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Henyey-Greenstein: how light goes on in a cloud, mostly ahead. 1 on average.
fn ahead(cos: f64, g: f64) -> f64 {
    (1.0 - g * g) / (1.0 + g * g - 2.0 * g * cos).powf(1.5)
}

impl Field {
    /// `to_sun`: where the light on them comes from, with its lux and that of the sky.
    pub fn new(of: &Clouds, to_sun: DVec3, sunlight: DVec3, skylight: DVec3) -> Field {
        let mut state = of.seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x51_7cc1_b727_220a;
        let lattice = (0..SIDE * SIDE * SIDE)
            .map(|_| {
                // splitmix64
                state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
            })
            .collect();
        let mut f = Field {
            of: *of,
            lattice,
            to_sun,
            sunlight,
            skylight,
            from: 0.0,
        };
        // The height of the noise that leaves the asked share of the sky below it.
        let mut all: Vec<f64> = (0..4096)
            .map(|i| f.slow((i % 64) as f64 * 0.77, (i / 64) as f64 * 0.77))
            .collect();
        all.sort_by(f64::total_cmp);
        let at = ((1.0 - of.cover) * 4095.0) as usize;
        f.from = all[at.min(4095)];
        f
    }

    fn noise(&self, p: DVec3) -> f64 {
        let i = p.floor();
        let f = p - i;
        let f = f * f * (DVec3::splat(3.0) - 2.0 * f);
        let w = |v: f64| (v as i64).rem_euclid(SIDE as i64) as usize;
        let (x, y, z) = (w(i.x), w(i.y), w(i.z));
        let n = |v: usize| (v + 1) % SIDE;
        let at = |x: usize, y: usize, z: usize| f64::from(self.lattice[(z * SIDE + y) * SIDE + x]);
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let row = |y: usize, z: usize| mix(at(x, y, z), at(n(x), y, z), f.x);
        let flat = |z: usize| mix(row(y, z), row(n(y), z), f.y);
        mix(flat(z), flat(n(z)), f.z)
    }

    /// Noise of ever finer detail, about 0 to 1.
    fn rough(&self, mut p: DVec3, octaves: usize) -> f64 {
        let (mut sum, mut all, mut size) = (0.0, 0.0, 1.0);
        for _ in 0..octaves {
            sum += self.noise(p) * size;
            all += size;
            size *= 0.5;
            // Turned a little, so that the lattices do not line up.
            p = DVec3::new(
                1.6 * p.x + 1.2 * p.z + 7.3,
                2.03 * p.y + 3.1,
                1.6 * p.z - 1.2 * p.x + 1.7,
            );
        }
        sum / all
    }

    /// Where the heaps are: `x` and `z` in their usual size.
    fn slow(&self, x: f64, z: f64) -> f64 {
        self.rough(DVec3::new(x, 5.5, z), 3)
    }

    /// Height of the layer.
    fn deep(&self) -> f64 {
        self.of.height * 0.55 + 200.0
    }

    /// Density of the heaps at `p` (y from the bottom of the layer), 0 to 1.
    fn dense(&self, p: DVec3, detail: usize) -> f64 {
        self.dense_of(p, self.slow_at(p), detail)
    }

    fn slow_at(&self, p: DVec3) -> f64 {
        let wide = self.of.height * 1.25;
        self.slow(p.x / wide, p.z / wide)
    }

    /// As [`Self::dense`], with the slow noise there.
    fn dense_of(&self, p: DVec3, slow: f64, detail: usize) -> f64 {
        let up = p.y / self.deep();
        if !(0.0..=1.0).contains(&up) {
            return 0.0;
        }
        let wide = self.of.height * 1.25;
        // Heaps grow higher in their middles.
        let more = (slow - self.from) / (1.0 - self.from).max(0.2);
        let full = smooth(0.55, 1.0, self.of.cover) * 0.3;
        let body = ((more * 2.4).max(0.0).sqrt() * 0.9 + full - up) * smooth(0.0, 0.07, up);
        if more <= 0.0 && full == 0.0 || body <= 0.0 {
            return 0.0;
        }
        let fine = wide * 0.16;
        let holes = self.rough(p / fine, detail);
        ((body - (holes - 0.2).max(0.0) * 0.85) * 3.0).clamp(0.0, 1.0)
    }

    /// Distance to the layer `up` metres over the ground in direction `d`.
    fn reach(d: DVec3, up: f64) -> f64 {
        let r = EARTH * d.y;
        (r * r + 2.0 * EARTH * up + up * up).sqrt() - r
    }

    pub fn seen(&self, d: DVec3) -> Seen {
        let none = Seen {
            light: DVec3::ZERO,
            clear: 1.0,
        };
        if d.y <= 0.0 {
            return none;
        }
        match self.of.kind {
            CloudKind::Heaps => self.heaps(d),
            CloudKind::Wisps => self.wisps(d),
        }
        .unwrap_or(none)
    }

    /// Share of the light that gets down to `x`, `z` on the ground through the heaps, for light
    /// that goes `lean` metres aside for each metre down.
    fn shade(&self, x: f64, z: f64, lean: [f64; 2]) -> f64 {
        let steps = 20;
        let step = self.deep() / steps as f64;
        let mut thick = 0.0;
        for i in 0..steps {
            let up = (i as f64 + 0.5) * step;
            let high = self.of.height + up;
            let p = DVec3::new(x + lean[0] * high, up, z + lean[1] * high);
            thick += self.dense(p, 3);
        }
        // A low sun goes through more of a cloud, but between more of its lobes too.
        let far = step * (1.0 + lean[0].hypot(lean[1]).min(2.0));
        LEFT + (1.0 - LEFT) * (-thick * far * THICK).exp()
    }

    fn heaps(&self, d: DVec3) -> Option<Seen> {
        let (low, high) = (self.of.height, self.of.height + self.deep());
        let (from, to) = (Self::reach(d, low), Self::reach(d, high));
        let shown = ((-from / PALE).exp() - 0.04) / 0.96;
        if shown <= 0.0 {
            return None;
        }
        // Height over the curved ground.
        let place = |t: f64| {
            let p = d * t;
            let sinks = (p.x * p.x + p.z * p.z) / (2.0 * EARTH);
            let [x, z] = self.of.shift;
            DVec3::new(p.x - x, p.y + sinks - low, p.z - z)
        };
        let steps = ((to - from) / (self.deep() / 48.0)).clamp(48.0, 140.0) as usize;
        let step = (to - from) / steps as f64;
        // Between the steps noise, not bands.
        let jitter = {
            let v = (d.x * 12.9898 + d.y * 78.233 + d.z * 37.719).sin() * 43758.5453;
            v - v.floor()
        };
        let cos = d.dot(self.to_sun);
        let (mut light, mut clear) = (DVec3::ZERO, 1.0);
        // The cloud lets some light through many times over: brighter and more even.
        let tosses = [(1.0, 1.0, 0.72), (0.55, 0.32, 0.4), (0.4, 0.09, 0.1)];
        let tosses = tosses.map(|(much, thin, g)| {
            let lobe = 0.75 * ahead(cos, g) + 0.25 * ahead(cos, -0.25 * g);
            (much * lobe.min(6.0), thin)
        });
        // The slow noise only at every fourth step, and straight between.
        let slow = |i: usize| self.slow_at(place(from + (i * 4) as f64 * step));
        let mut near = [slow(0), slow(1)];
        // Light that went to and fro in the cloud is white, and closed clouds let the more of the
        // sun's light down the more of it they hold between them.
        let weigh = DVec3::new(0.2126, 0.7152, 0.0722);
        let pale = self
            .skylight
            .lerp(DVec3::splat(self.skylight.dot(weigh)), 0.6);
        let through =
            DVec3::splat(self.sunlight.dot(weigh)) * (0.03 + 0.17 * self.of.cover.powi(3));
        for i in 0..steps {
            if i % 4 == 0 && i > 0 {
                near = [near[1], slow(i / 4 + 1)];
            }
            let p = place(from + (i as f64 + 0.3 + 0.4 * jitter) * step);
            let k = ((i % 4) as f64 + 0.3 + 0.4 * jitter) / 4.0;
            let dense = self.dense_of(p, near[0] + (near[1] - near[0]) * k, 4);
            if dense <= 0.0 {
                continue;
            }
            let mut above = 0.0;
            let mut far = 0.0;
            for k in 0..5 {
                let long = self.deep() * 0.035 * f64::from(1 << k);
                above += self.dense(p + self.to_sun * (far + long * 0.5), 2) * long;
                far += long;
            }
            let above = above * THICK;
            let sun: f64 = tosses
                .iter()
                .map(|(much, thin)| much * (-above * thin).exp())
                .sum();
            // Thin edges are darker: light goes on ahead there.
            let powder = 1.0 - 0.6 * (-2.0 * dense * THICK * self.deep() * 0.2).exp();
            let up = (p.y / self.deep()).clamp(0.0, 1.0);
            let around = pale * (0.45 + 0.75 * up) + through;
            let c = (self.sunlight * (sun * powder * 0.8) + around) / std::f64::consts::PI;
            let keeps = (-dense * THICK * step).exp();
            light += c * (clear * (1.0 - keeps));
            clear *= keeps;
            if clear < 0.01 {
                clear = 0.0;
                break;
            }
        }
        Some(Seen {
            light: light * shown,
            clear: 1.0 - (1.0 - clear) * shown,
        })
    }

    fn wisps(&self, d: DVec3) -> Option<Seen> {
        let t = Self::reach(d, self.of.height);
        let shown = (-t / (PALE * 3.0)).exp();
        if shown < 0.01 {
            return None;
        }
        let shift = DVec3::new(self.of.shift[0], 0.0, self.of.shift[1]);
        let p = (d * t - shift) / (self.of.height * 0.55);
        // Drawn out by the wind up there, which itself bends.
        let bend = self.rough(DVec3::new(p.x * 0.5, 2.5, p.z * 0.5), 2) * 2.4;
        let (along, across) = (p.x * 0.9 + p.z * 0.43, p.z * 0.9 - p.x * 0.43 + bend);
        let more = self.slow(along * 0.5, across * 0.8) - self.from;
        let there = smooth(-0.12, 0.28, more);
        let hairs = self.rough(DVec3::new(along * 1.1, 9.5, across * 7.0), 6);
        let puffs = self.rough(DVec3::new(along * 3.0, 4.5, across * 4.0), 5);
        let dense = there * smooth(0.3, 0.8, hairs * 0.65 + puffs * 0.35) * 1.9;
        let keeps = (-dense).exp();
        let cos = d.dot(self.to_sun);
        let sun = 0.35 + 0.16 * ahead(cos, 0.7).min(6.0);
        let c = (self.sunlight * sun + self.skylight * 0.9) / std::f64::consts::PI;
        Some(Seen {
            light: c * ((1.0 - keeps) * shown),
            clear: 1.0 - (1.0 - keeps) * shown,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(cover: f64, kind: CloudKind) -> Field {
        sky(cover, kind, 3)
    }

    fn sky(cover: f64, kind: CloudKind, seed: u64) -> Field {
        let of = Clouds {
            kind,
            cover,
            height: 1500.0,
            seed,
            shadows: true,
            wind: [0.0; 2],
            shift: [0.0; 2],
        };
        let to_sun = DVec3::new(0.5, 0.7, 0.3).normalize();
        Field::new(&of, to_sun, DVec3::splat(1e5), DVec3::splat(1.5e4))
    }

    fn covered(f: &Field) -> f64 {
        let n = 900;
        let over = (0..n).filter(|i| {
            let (a, r) = (*i as f64 * 2.399_963, (*i as f64 / n as f64).sqrt() * 1.2);
            let d = DVec3::new(a.cos() * r, 1.0, a.sin() * r).normalize();
            f.seen(d).clear < 0.6
        });
        over.count() as f64 / n as f64
    }

    #[test]
    fn more_cover_is_more_cloud() {
        // One sky has only a few clouds overhead: the mean of many.
        let mean = |c| {
            let of = |seed| covered(&sky(c, CloudKind::Heaps, seed));
            (0..24).map(of).sum::<f64>() / 24.0
        };
        let of = [0.2, 0.5, 0.95].map(mean);
        for (is, asked) in of.iter().zip([0.2, 0.5, 0.95]) {
            assert!((is - asked).abs() < 0.13, "{of:?}");
        }
    }

    #[test]
    fn their_shadows_fit_the_land_and_leave_its_middle_in_the_sun() {
        for (seed, reach) in [(1, 300.0), (2, 1500.0), (3, 6000.0), (4, 5.0)] {
            let of = field(0.4, CloudKind::Heaps).of;
            let of = Clouds { seed, ..of };
            let to_sun = DVec3::new(0.5, 0.7, 0.3).normalize();
            let middle = [900.0, -400.0];
            let s = Shade::new(&of, 0, to_sun, middle, reach);
            let at = |x: f64, z: f64| s.at(DVec3::new(middle[0] + x, 0.0, middle[1] + z).as_vec3());
            assert!(at(0.0, 0.0) > 0.8, "{seed}: {}", at(0.0, 0.0));
            // Light and shade within the land.
            let n = 40;
            let wide = reach.max(100.0);
            let all = (0..n * n).map(|i| {
                let v = |k: i32| (f64::from(k) / f64::from(n - 1) * 2.0 - 1.0) * wide;
                at(v(i % n), v(i / n))
            });
            let dark = all.filter(|v| *v < 0.4).count() as f64 / f64::from(n * n);
            assert!((0.08..0.75).contains(&dark), "{seed}: {dark}");
            // Along the light it is the same shade.
            let p = Vec3::new(1000.0, 0.0, 0.0);
            let up = p + to_sun.as_vec3() * 80.0;
            assert!((s.at(p) - s.at(up)).abs() < 1e-3);
            // The wind takes them along.
            let blown = Clouds {
                shift: [120.0, 50.0],
                ..of
            };
            let b = Shade::new(&blown, 0, to_sun, middle, reach);
            let q = Vec3::new(middle[0] as f32, 0.0, middle[1] as f32 + 200.0);
            let there = b.at(q + Vec3::new(120.0, 0.0, 50.0));
            if reach > 1000.0 {
                assert!((there - s.at(q)).abs() < 0.15, "{there} {}", s.at(q));
            }
        }
    }

    #[test]
    fn nothing_below_the_horizon_and_light_within_bounds() {
        for kind in [CloudKind::Heaps, CloudKind::Wisps] {
            let f = field(0.6, kind);
            assert!(f.seen(DVec3::new(0.6, -0.1, 0.8).normalize()).clear == 1.0);
            for i in 0..500 {
                let a = f64::from(i) * 0.7;
                let d = DVec3::new(a.cos(), 0.002 * f64::from(i), a.sin()).normalize();
                let s = f.seen(d);
                assert!((0.0..=1.0).contains(&s.clear) && s.light.is_finite());
                assert!(s.light.min_element() >= 0.0 && s.light.max_element() < 4e5);
            }
        }
    }
}
