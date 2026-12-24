//! Rigid bodies in a liquid: they float, bob and sink, and push it out of their way.
//!
//! The pressure is worked out for the liquid and the bodies at once (after Batty, Bertails and
//! Bridson, 2007), so that even very light ones stay calm. What they hit is left to the
//! rigid body solver, which goes on in step with the liquid.

use super::{pose, shape, stage, v, w, Motion, PhysicsWorld, Place, World};
use glam::{DMat3, DQuat, DVec3, Vec3};
use rapier3d_f64::prelude as r;
use std::sync::Arc;

/// Share of its speed against the liquid that a body loses in a second, by the eddies it makes.
const EDDIES: f64 = 0.4;

/// A surface in the space of its body.
pub(crate) struct Hull {
    pub triangles: Arc<Vec<[u32; 3]>>,
    pub points: Arc<Vec<DVec3>>,
    pub closed: bool,
}

pub(crate) struct Float {
    pub hulls: Vec<Hull>,
    /// Its number among the bodies of the world.
    body: usize,
    handle: r::RigidBodyHandle,
    area: f64,
    /// Places all over its closed surfaces, each with its share of the area, facing out.
    skin: Vec<(DVec3, DVec3)>,
    /// Everything between its sides, hollows too.
    whole: Vec<r::SharedShape>,
}

/// How a body moves, in the world.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Drift {
    pub middle: DVec3,
    pub lin: DVec3,
    pub ang: DVec3,
    /// One over its mass, and over what it takes to turn it. None if it is led.
    pub light: f64,
    pub turns: DMat3,
}

impl Drift {
    /// Of one that goes from here to there whatever pushes at it.
    pub fn between(at: Place, to: Place, time: f64) -> Drift {
        let turn = to.turn * at.turn.inverse();
        let turn = if turn.w < 0.0 { -turn } else { turn };
        let by = if time > 0.0 { 1.0 / time } else { 0.0 };
        Drift {
            middle: at.at,
            lin: (to.at - at.at) * by,
            ang: DVec3::new(turn.x, turn.y, turn.z) * (2.0 * by),
            light: 0.0,
            turns: DMat3::ZERO,
        }
    }

    pub fn at(&self, p: DVec3) -> DVec3 {
        self.lin + self.ang.cross(p - self.middle)
    }
}

pub(crate) struct Raft<'a> {
    world: &'a World,
    sim: PhysicsWorld,
    handles: Vec<r::RigidBodyHandle>,
    pub floats: Vec<Float>,
}

impl<'a> Raft<'a> {
    /// `sides`: where upright walls stand, and which way they face.
    /// `fine`: how far apart the places on their surfaces are.
    pub fn new(world: &'a World, sides: &[(DVec3, DVec3)], fine: f64) -> Self {
        let mut cache = shape::Cache::default();
        let made = stage(world, &mut cache).0;
        let mut sim = made.sim;
        for (at, way) in sides {
            let wall = r::ColliderBuilder::new(r::SharedShape::halfspace(v(*way)));
            sim.insert(r::RigidBodyBuilder::fixed().translation(v(*at)), wall);
        }
        let mut floats = Vec::new();
        for (k, (b, handle)) in world.bodies.iter().zip(&made.handles).enumerate() {
            if !matches!(b.motion, Motion::Free { .. }) {
                continue;
            }
            let hulls: Vec<Hull> = b
                .parts
                .iter()
                .map(|p| Hull {
                    triangles: p.triangles.clone(),
                    points: p.points.clone(),
                    closed: shape::closed(p),
                })
                .collect();
            let area = hulls.iter().map(|h| {
                let each = h.triangles.iter().map(|t| {
                    let [a, b, c] = t.map(|i| h.points[i as usize]);
                    (b - a).cross(c - a).length() / 2.0
                });
                each.sum::<f64>()
            });
            let area = area.sum();
            let wrap = |p: &shape::Part| {
                let form = shape::Form::Hull;
                shape::Cache::default().collider(&shape::Part { form, ..p.clone() }, true)
            };
            floats.push(Float {
                skin: hulls
                    .iter()
                    .filter(|h| h.closed)
                    .flat_map(|h| skin(h, fine))
                    .collect(),
                hulls,
                body: k,
                handle: *handle,
                area,
                whole: b.parts.iter().filter_map(wrap).collect(),
            });
        }
        Raft {
            world,
            sim,
            handles: made.handles,
            floats,
        }
    }

    pub fn place(&self, k: usize) -> Place {
        super::place(self.sim.bodies[self.floats[k].handle].position())
    }

    /// Whether a place is inside of one, or in its hollow.
    pub fn holds(&self, p: DVec3) -> bool {
        self.floats.iter().any(|f| {
            let at = *self.sim.bodies[f.handle].position();
            f.whole.iter().any(|s| s.contains_point(&at, v(p)))
        })
    }

    /// Where one that is held is led to by `then` (in frames).
    fn led(&self, k: usize, then: f64) -> Option<Place> {
        let Motion::Free { held, .. } = &self.world.bodies[self.floats[k].body].motion else {
            return None;
        };
        let last = held.len() - 1;
        if last == 0 || then > last as f64 + 1e-6 {
            return None;
        }
        let i = (then.max(0.0) as usize).min(last - 1);
        Some(super::between(held[i], held[i + 1], then - i as f64))
    }

    /// How each moves until `then`, and where it gets to if nothing hinders it.
    pub fn drift(&self, k: usize, now: f64, then: f64) -> (Drift, Place) {
        let b = &self.sim.bodies[self.floats[k].handle];
        let at = super::place(b.position());
        let time = (then - now) / self.world.frames_per_second;
        if let Some(to) = self.led(k, then) {
            return (Drift::between(at, to, time), to);
        }
        let m = b.mass_properties();
        let i = &m.effective_world_inv_inertia;
        let d = Drift {
            middle: w(m.world_com),
            lin: w(b.linvel()),
            ang: w(b.angvel()),
            light: m.effective_inv_mass.x,
            turns: DMat3::from_cols(
                DVec3::new(i.m11, i.m12, i.m13),
                DVec3::new(i.m12, i.m22, i.m23),
                DVec3::new(i.m13, i.m23, i.m33),
            ),
        };
        let half = d.ang * (time / 2.0);
        let turn = DQuat::from_xyzw(half.x, half.y, half.z, 1.0).normalize();
        let middle = d.middle + d.lin * time;
        let to = Place {
            at: middle + turn * (at.at - d.middle),
            turn: (turn * at.turn).normalize(),
        };
        (d, to)
    }

    /// How much the liquid slows one: `wet` is the area it touches, in square metres.
    pub fn drag(&self, k: usize, d: &Drift, wet: f64, viscosity: f64, density: f64) -> f64 {
        let area = self.floats[k].area.max(1e-300);
        let wide = self.reach(k);
        let stick = 6.0 * std::f64::consts::PI * viscosity * density * wide * d.light;
        (wet / area).min(1.0) * (EDDIES + stick)
    }

    /// Places on the surface of one, in the world, each with its area, facing out.
    pub fn skin(&self, k: usize) -> impl Iterator<Item = (DVec3, DVec3)> + '_ {
        let at = self.place(k);
        let skin = self.floats[k].skin.iter();
        skin.map(move |(p, n)| (at.at + at.turn * *p, at.turn * *n))
    }

    /// Half as wide as one is, or so.
    pub fn reach(&self, k: usize) -> f64 {
        (self.floats[k].area / (4.0 * std::f64::consts::PI)).sqrt()
    }

    /// Steps of the rigid body solver from `now` to `then`.
    pub fn steps(&self, now: f64, then: f64) -> f64 {
        let time = (then - now) / self.world.frames_per_second;
        (time * 240.0).ceil().max(1.0)
    }

    /// Goes on from `now` to `then`, in frames. The liquid changes their speeds by that much on
    /// the way, along and about.
    pub fn advance(&mut self, now: f64, then: f64, pushes: &[Option<(DVec3, DVec3)>]) {
        let count = self.steps(now, then);
        let fps = self.world.frames_per_second;
        self.sim.integration_parameters.dt = (then - now) / fps / count;
        for k in 0..count as usize {
            for (f, s) in self.floats.iter().zip(pushes) {
                if let Some((lin, ang)) = s {
                    let b = &mut self.sim.bodies[f.handle];
                    let (l, a) = (b.linvel() + v(*lin / count), b.angvel() + v(*ang / count));
                    b.set_linvel(l, true);
                    b.set_angvel(a, true);
                }
            }
            let t = now + (then - now) * (k + 1) as f64 / count;
            for (i, (b, h)) in self.world.bodies.iter().zip(&self.handles).enumerate() {
                match &b.motion {
                    Motion::Still(_) => {}
                    Motion::Led(p) => {
                        let i = (t as usize).min(p.len() - 1);
                        let to = super::between(p[i], p[(i + 1).min(p.len() - 1)], t - i as f64);
                        self.sim.bodies[*h].set_next_kinematic_position(pose(to));
                    }
                    Motion::Free { .. } => {
                        let own = self.floats.iter().position(|f| f.body == i);
                        if let Some(to) = own.and_then(|k| self.led(k, t)) {
                            self.sim.bodies[*h].set_next_kinematic_position(pose(to));
                        }
                    }
                }
            }
            self.sim.step();
        }
    }

    /// Lets go what is held until this frame.
    pub fn let_go(&mut self, frame: usize) {
        for f in &self.floats {
            let Motion::Free {
                held,
                velocity,
                spin,
            } = &self.world.bodies[f.body].motion
            else {
                continue;
            };
            if held.len() > 1 && held.len() == frame + 1 {
                super::release(&mut self.sim.bodies[f.handle], *velocity, *spin);
            }
        }
    }

    /// Fastest of them, in metres per second.
    pub fn fastest(&self) -> f64 {
        let each = self.floats.iter().enumerate().map(|(k, f)| {
            let b = &self.sim.bodies[f.handle];
            w(b.linvel()).length() + w(b.angvel()).length() * self.reach(k)
        });
        each.fold(0.0, f64::max)
    }
}

/// Places spread over a surface, no further apart than `fine` where that takes few enough.
fn skin(h: &Hull, fine: f64) -> Vec<(DVec3, DVec3)> {
    let mut out = Vec::new();
    for t in h.triangles.iter() {
        let [a, b, c] = t.map(|i| h.points[i as usize]);
        let whole = (b - a).cross(c - a) / 2.0;
        let long = a.distance(b).max(b.distance(c)).max(c.distance(a));
        let n = (long / fine).ceil().clamp(1.0, 24.0) as usize;
        let one = whole / (n * n) as f64;
        let at = |i: f64, j: f64| a + (b - a) * (i / n as f64) + (c - a) * (j / n as f64);
        for i in 0..n {
            for j in 0..n - i {
                let (x, y) = (i as f64, j as f64);
                out.push((at(x + 1.0 / 3.0, y + 1.0 / 3.0), one));
                if i + j + 1 < n {
                    out.push((at(x + 2.0 / 3.0, y + 2.0 / 3.0), one));
                }
            }
        }
    }
    out
}

/// What a wet cell feels of a body: how much of its volume the body takes a second when it
/// moves along and turns about each axis.
pub(crate) struct Feel {
    pub cell: usize,
    pub row: usize,
    pub body: usize,
    pub lin: DVec3,
    pub ang: DVec3,
}

/// A body in cells: lengths in cells, and the liquid weighs one per cell.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Small {
    pub middle: Vec3,
    pub lin: DVec3,
    pub ang: DVec3,
    pub light: f64,
    pub turns: DMat3,
}
