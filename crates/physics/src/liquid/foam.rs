//! Spray, foam and bubbles on top of a liquid: flecks that the fast and torn parts of it throw
//! off. They do not push back. In the air they fly, on the surface they drift along and
//! burst after a while, below it they rise.
//!
//! The idea of telling the three apart and of letting air in where neighbours part or meet is
//! that of Ihmsen and others, "Unified Spray, Foam and Bubbles for Particle-Based Fluids"
//! (2012).

use super::{chance, pieces, Simulation};
use glam::{DVec3, Vec3};

/// A small bit of white water.
#[derive(Debug, Clone, Copy)]
pub struct Fleck {
    /// Its number: no other has it.
    pub own: u64,
    /// In the world.
    pub at: DVec3,
    /// Metres per second.
    pub velocity: DVec3,
    /// Seconds before it is gone.
    pub left: f64,
    /// In grid cells, and cells per second.
    x: Vec3,
    v: Vec3,
}

impl Fleck {
    /// One that is already gone.
    pub fn nowhere(at: DVec3) -> Self {
        Fleck {
            own: 0,
            at,
            velocity: DVec3::ZERO,
            left: 0.0,
            x: Vec3::ZERO,
            v: Vec3::ZERO,
        }
    }
}

/// A fleck, or none, in every slot. A slot is empty for two frames before its next one: one to
/// be gone where the last was, one to be ready where the next starts.
pub struct Foam {
    pub slots: Vec<Option<Fleck>>,
    empty: Vec<u8>,
    ready: Vec<usize>,
    /// 1 for as much as usual.
    amount: f64,
    most: usize,
    born: u64,
}

/// New flecks a second for every particle of liquid that is as torn and fast as can be.
const RATE: f32 = 60.0;
/// Change of the velocity around a particle from which it takes in air, per second, and from
/// which it takes in as much as it can.
const TORN: [f32; 2] = [4.0, 22.0];
/// Metres per second, likewise.
const FAST: [f32; 2] = [0.6, 2.5];
const STEPS: usize = 4;

fn ramp(x: f32, [lo, hi]: [f32; 2]) -> f32 {
    ((x - lo) / (hi - lo)).clamp(0.0, 1.0)
}

impl Foam {
    pub fn new(amount: f64, most: usize) -> Self {
        Foam {
            slots: Vec::new(),
            empty: Vec::new(),
            ready: Vec::new(),
            amount,
            most,
            born: 0,
        }
    }

    /// On to the frame the liquid has just reached.
    pub fn frame(&mut self, sim: &Simulation) {
        for (i, slot) in self.slots.iter().enumerate() {
            if slot.is_none() && self.empty[i] < 2 {
                self.empty[i] += 1;
                if self.empty[i] == 2 {
                    self.ready.push(i);
                }
            }
        }
        pieces(&mut self.slots, 1, |_, piece| {
            for slot in piece {
                if slot.as_mut().is_some_and(|f| !go_on(f, sim)) {
                    *slot = None;
                }
            }
        });
        self.start(sim);
    }

    /// New ones where the liquid is torn.
    fn start(&mut self, sim: &Simulation) {
        let of = sim.of;
        let fps = of.frames_per_second as f32;
        let cell = of.cell as f32;
        // Fewer as it gets full, so that no place takes all of them.
        let alive = self.slots.iter().flatten().count();
        let room = 1.0 - alive as f32 / self.most as f32;
        let by = RATE * self.amount as f32 / fps * room.max(0.0);
        let mut wish = vec![0.0f32; sim.particles.len()];
        pieces(&mut wish, 1, |start, piece| {
            for (o, w) in piece.iter_mut().enumerate() {
                let p = &sim.particles[start + o];
                let torn = p.c.iter().map(|c| c.length_squared()).sum::<f32>().sqrt();
                let air = ramp(torn, TORN) * ramp(p.v.length() * cell, FAST);
                if air > 0.0 && open(sim, p.at) {
                    *w = air * by;
                }
            }
        });
        for (k, w) in wish.into_iter().enumerate().filter(|w| w.1 > 0.0) {
            let new =
                w.floor() + f32::from(u8::from(chance(k, 1000 + sim.now as usize) < w.fract()));
            for _ in 0..new as usize {
                let own = self.born as usize;
                let r = |i: usize| chance(own, i);
                let p = &sim.particles[k];
                let by = Vec3::new(r(1), r(2), r(3)) - 0.5;
                let x = p.at + by;
                let v = p.v * (0.85 + 0.35 * r(4)) + by * p.v.length() * 0.35;
                let fleck = Fleck {
                    own: self.born,
                    at: of.min + x.as_dvec3() * of.cell,
                    velocity: v.as_dvec3() * of.cell,
                    // Most burst soon, a few stay.
                    left: 0.5 + 3.0 * f64::from(r(5)).powi(2),
                    x,
                    v,
                };
                self.born += 1;
                if sim.walls.room.sample(x) < 0.05 {
                    continue;
                }
                match self.ready.pop() {
                    Some(i) => {
                        self.slots[i] = Some(fleck);
                        self.empty[i] = 0;
                    }
                    None if self.slots.len() < self.most => {
                        self.slots.push(Some(fleck));
                        self.empty.push(0);
                    }
                    None => return,
                }
            }
        }
    }
}

/// Whether there is air beside a place in the liquid.
fn open(sim: &Simulation, x: Vec3) -> bool {
    let free = |by: Vec3| {
        let there = x + by * 1.6;
        sim.depth.sample(there - 0.5) > 0.1 && sim.walls.room.sample(there) > 0.0
    };
    free(Vec3::Y) || [Vec3::X, Vec3::Z].iter().any(|a| free(*a) || free(-*a))
}

/// Moves a fleck by a frame. Whether it goes on.
fn go_on(f: &mut Fleck, sim: &Simulation) -> bool {
    let of = sim.of;
    let dt = (1.0 / of.frames_per_second) as f32 / STEPS as f32;
    let gravity = (of.gravity / of.cell).as_vec3();
    let up = -gravity.normalize_or(Vec3::NEG_Y);
    let size = Vec3::new(sim.n[0] as f32, sim.n[1] as f32, sim.n[2] as f32);
    for _ in 0..STEPS {
        let depth = sim.depth.sample(f.x - 0.5);
        let mut lift = 0.0;
        if depth > 0.35 {
            // Spray.
            f.v = f.v * (1.0 - 0.4 * dt) + gravity * dt;
            f.left -= f64::from(dt) * 0.5;
        } else {
            let water = sim.velocity(f.x);
            let above = sim.depth.sample(f.x + up - 0.5);
            if above > 0.0 {
                // Foam: it lies on the liquid.
                f.v = water;
                lift = (0.1 - depth).clamp(-0.2, 0.2);
                f.left -= f64::from(dt);
            } else {
                // A bubble: it is slow to rise and dragged along.
                let to = water + up * (0.3 / of.cell as f32);
                f.v += (to - f.v) * (12.0 * dt).min(1.0);
                f.left -= f64::from(dt) * 0.3;
            }
        }
        let count = (f.v.length() * dt / 0.4).ceil().clamp(1.0, 20.0);
        let step = (f.v * (dt / count)).clamp_length_max(0.5);
        for _ in 0..count as usize {
            f.x += step;
            let room = sim.walls.room.sample(f.x);
            if room < 0.05 {
                let n = sim.walls.room.slope(f.x);
                f.x += n * (0.06 - room).min(0.6);
                f.v -= n * f.v.dot(n).min(0.0);
                f.v *= 0.8;
                if depth > 0.35 {
                    // A drop on something dry is soon gone.
                    f.left = f.left.min(0.15);
                }
                break;
            }
        }
        f.x += up * lift;
        if f.left <= 0.0 || !f.x.is_finite() || !(f.x.cmpgt(Vec3::ZERO) & f.x.cmplt(size)).all() {
            return false;
        }
    }
    f.at = of.min + f.x.as_dvec3() * of.cell;
    f.velocity = f.v.as_dvec3() * of.cell;
    true
}
