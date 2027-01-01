//! Rigid and soft bodies, things that break, joints, cloth, liquids and smoke, simulated frame by frame. Plain types in and out; the
//! same input gives the same motion on every machine.

mod glue;
mod hull;
pub mod liquid;
mod pressure;
mod raft;
pub mod rope;
mod shape;
pub mod smoke;
mod soft;
pub mod solid;
mod tear;

use glam::{DQuat, DVec3};
use rapier3d_f64::prelude as r;
use rapier3d_f64::prelude::PhysicsWorld;
use std::collections::{BTreeMap, HashMap};

pub use glue::{Burst, Glue, Held};
pub use shape::{Form, Part};
pub use soft::Soft;
pub use tear::Torn;

/// Where a body is: position and turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub at: DVec3,
    pub turn: DQuat,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Motion {
    /// Never moves.
    Still(Place),
    /// Follows these places, one per frame, whatever it meets.
    Led(Vec<Place>),
    /// Falls. `held` leads it as [`Motion::Led`] does, up to and with the frame it is let go
    /// at; it needs at least one place, the start.
    Free {
        held: Vec<Place>,
        /// Metres per second, on top of the motion it is let go with.
        velocity: DVec3,
        /// Radians per second about each axis.
        spin: DVec3,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    pub parts: Vec<Part>,
    pub motion: Motion,
    pub friction: f64,
    /// 0 stops dead, 1 bounces back as fast as it came.
    pub bounce: f64,
    /// Kilograms per cubic metre, if there is no mass.
    pub density: f64,
    /// Kilograms.
    pub mass: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JointKind {
    Fixed,
    /// Turns every way about a point, but bends no farther than this angle if given (radians).
    Ball {
        swing: Option<f64>,
    },
    /// Turns about an axis, between these angles in radians if given.
    Hinge {
        axis: DVec3,
        limits: Option<[f64; 2]>,
    },
    /// Slides along an axis without turning, between these distances if given.
    Slide {
        axis: DVec3,
        limits: Option<[f64; 2]>,
    },
    /// Keeps the points no farther apart than this. The other end is at `to`.
    Rope {
        to: DVec3,
        length: f64,
    },
    /// Pulls and pushes until the points are this far apart. The other end is at `to`.
    Spring {
        to: DVec3,
        length: f64,
        give: Give,
    },
    /// `at` does not count.
    Limb(Limb),
    /// Nothing holds them, but they go through each other.
    Through,
}

/// How a bone hangs on another: turned about three axes, X the way it bends, Y along itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limb {
    /// The joint in the bone's own space, and in that of the one it hangs on. Where both are
    /// turned alike it is in the middle of its reach.
    pub own: Place,
    pub up: Place,
    /// Radians to either side about each axis.
    pub most: DVec3,
    /// Radians it was turned as it let go.
    pub hold: DVec3,
    /// 0 is limp, 1 holds that pose as muscles do.
    pub firm: f64,
}

/// How something springy moves: as the first body would if the other one stood still.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Give {
    /// Swings per second.
    pub hertz: f64,
    /// 0 swings on and on, 1 comes to rest without swinging.
    pub damping: f64,
}

/// What makes a hinge turn or a slide move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drive {
    /// Back to where it was at the start.
    Back(Give),
    Motor {
        /// Radians or metres per second.
        speed: f64,
        /// Newtons, or newton metres, at most.
        force: Option<f64>,
        /// First frame it runs, and the one at which it stops.
        from: usize,
        until: usize,
    },
}

/// Two bodies held together at a point in the world, as they are at the start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Joint {
    pub a: usize,
    /// None: the world itself.
    pub b: Option<usize>,
    pub at: DVec3,
    pub kind: JointKind,
    /// Of a hinge or slide.
    pub drive: Option<Drive>,
    /// Newtons at which it comes apart.
    pub breaks: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cloth {
    /// In the world.
    pub points: Vec<DVec3>,
    pub triangles: Vec<[u32; 3]>,
    /// Points that are held.
    pub pins: Vec<u32>,
    /// Where the pins are at every frame, if they are led about.
    pub led: Vec<Vec<DVec3>>,
    /// The frame at which the pins let go.
    pub release: Option<usize>,
    /// Kilograms per square metre.
    pub weight: f64,
    /// 0 is silk, 1 is leather.
    pub stiffness: f64,
    pub friction: f64,
    pub thickness: f64,
    /// Share of its speed the air takes per second: more comes to rest sooner.
    pub drag: f64,
    /// Metres per second.
    pub wind: DVec3,
    /// How much the wind swirls, 0..1.
    pub gusts: f64,
    /// Whether air that stands still slows it down, as a parachute. Not needed to come to rest.
    pub air: bool,
    /// Share of its length a thread stretches before it tears. None: never.
    pub tears: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct World {
    pub bodies: Vec<Body>,
    pub joints: Vec<Joint>,
    /// What holds together until it is hit.
    pub glued: Vec<Glue>,
    pub bursts: Vec<Burst>,
    pub cloths: Vec<Cloth>,
    pub softs: Vec<Soft>,
    pub gravity: DVec3,
    /// Height of an endless floor.
    pub floor: Option<f64>,
    pub frames_per_second: f64,
    /// Frames after the first.
    pub frames: usize,
    /// Share of their turning speed bodies lose per second. Without it a ball on a level floor
    /// rolls for ever.
    pub turn_drag: f64,
    /// Stop when everything has come to rest.
    pub until_rest: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// Places of every body at every frame, the first included.
    pub bodies: Vec<Vec<Place>>,
    /// Points of every cloth at every frame.
    pub cloths: Vec<Vec<Vec<DVec3>>>,
    /// How each cloth came apart. Its points at every frame are then those of the torn one.
    pub torn: Vec<Option<Torn>>,
    /// Points of every soft body at every frame; empty if it could not be filled with cells.
    pub softs: Vec<Vec<Vec<DVec3>>>,
    /// Pairs that start inside each other, and how deep; `None` is the floor.
    pub overlaps: Vec<(usize, Option<usize>, f64)>,
    /// What each glue came to.
    pub glued: Vec<Held>,
    /// The first frame at which each joint was apart.
    pub parted: Vec<Option<usize>>,
    /// Whether everything had come to rest by the last frame.
    pub at_rest: bool,
}

fn v(p: DVec3) -> r::Vector {
    r::Vector::new(p.x, p.y, p.z)
}

fn w(p: r::Vector) -> DVec3 {
    DVec3::new(p.x, p.y, p.z)
}

fn pose(p: Place) -> r::Pose {
    r::Pose::from_parts(
        v(p.at),
        r::Rotation::from_xyzw(p.turn.x, p.turn.y, p.turn.z, p.turn.w),
    )
}

fn place(p: &r::Pose) -> Place {
    let q = p.rotation;
    Place {
        at: w(p.translation),
        turn: DQuat::from_xyzw(q.x, q.y, q.z, q.w).normalize(),
    }
}

fn between(a: Place, b: Place, t: f64) -> Place {
    Place {
        at: a.at.lerp(b.at, t),
        turn: a.turn.slerp(b.turn, t),
    }
}

/// Lets go a body that was led.
fn release(body: &mut r::RigidBody, velocity: DVec3, spin: DVec3) {
    let (lin, ang) = (body.linvel(), body.angvel());
    body.set_body_type(r::RigidBodyType::Dynamic, true);
    body.set_linvel(lin + v(velocity), true);
    body.set_angvel(ang + v(spin), true);
}

/// A world made ready, and which part of it is which.
struct Stage {
    sim: PhysicsWorld,
    /// Steps per frame.
    steps: usize,
    unit: f64,
    floor: Option<r::ColliderHandle>,
    /// The body each one moves with: several share one while they are stuck together.
    handles: Vec<r::RigidBodyHandle>,
    /// Where each is on that body.
    local: Vec<r::Pose>,
    colliders: Vec<Vec<r::ColliderHandle>>,
    of: HashMap<r::ColliderHandle, usize>,
    sleeps: bool,
    joints: Vec<Option<r::ImpulseJointHandle>>,
}

impl Stage {
    fn place(&self, i: usize) -> Place {
        place(&(*self.sim.bodies[self.handles[i]].position() * self.local[i]))
    }

    /// Those that move with a body.
    fn together(&self, h: r::RigidBodyHandle) -> Vec<usize> {
        let all = self.handles.iter().enumerate();
        all.filter(|(_, o)| **o == h).map(|(i, _)| i).collect()
    }

    /// Where the middle of one is, and its mass.
    fn weight(&self, i: usize) -> (DVec3, f64) {
        let (mut at, mut sum) = (DVec3::ZERO, 0.0);
        for c in self.colliders[i]
            .iter()
            .filter_map(|c| self.sim.colliders.get(*c))
        {
            let m = c.mass_properties();
            at += w(*c.position() * m.local_com) * m.mass();
            sum += m.mass();
        }
        (at / f64::max(sum, 1e-300), sum)
    }
}

fn stage(world: &World, cache: &mut shape::Cache) -> (Stage, glue::Glued) {
    let mut sim = PhysicsWorld {
        gravity: v(world.gravity),
        ..Default::default()
    };
    // Tolerances are set for things a metre across: scale them to what is there.
    let mut sizes: Vec<f64> = world
        .bodies
        .iter()
        .filter(|b| matches!(b.motion, Motion::Free { .. }))
        .map(|b| shape::size(&b.parts))
        .chain(world.cloths.iter().map(|c| shape::extent(&c.points) / 3.0))
        .chain(world.softs.iter().map(|s| shape::extent(&s.points)))
        .filter(|s| *s > 0.0 && s.is_finite())
        .collect();
    sizes.sort_by(f64::total_cmp);
    let unit = sizes
        .get(sizes.len() / 2)
        .copied()
        .unwrap_or(1.0)
        .clamp(1e-3, 1e3);
    let smallest = sizes.first().copied().unwrap_or(1.0);
    sim.integration_parameters.length_unit = unit;
    // Twice as stiff as usual: things in a stack sink into each other by less than can be seen.
    sim.integration_parameters
        .contact_softness
        .natural_frequency = 60.0;
    // Small things fall their own size sooner, so they need finer steps.
    let rate = if world.cloths.is_empty() {
        240.0 * (0.1 / smallest).sqrt().clamp(1.0, 3.0)
    } else {
        // Twice this gives the same folds at twice the time. A storm pulls light cloth along
        // within a hundredth of a second, which takes finer steps.
        let gale = |c: &Cloth| {
            let wind = c.wind.length() * (1.0 + 0.5 * c.gusts);
            pull_of_air(wind, 1.0 / 120.0, c.weight) / MOST_PULL
        };
        120.0 * world.cloths.iter().map(gale).fold(1.0, f64::max).min(4.0)
    };
    let steps = (rate / world.frames_per_second).ceil().max(1.0) as usize;
    sim.integration_parameters.dt = 1.0 / (world.frames_per_second * steps as f64);
    if !world.cloths.is_empty() {
        sim.integration_parameters.num_solver_iterations = 4;
    }
    if world
        .joints
        .iter()
        .any(|j| matches!(j.kind, JointKind::Limb(_)))
    {
        sim.integration_parameters.num_solver_iterations = 24;
    }

    let floor = world.floor.map(|y| {
        let c = r::ColliderBuilder::new(r::SharedShape::halfspace(r::Vector::Y))
            .friction(0.6)
            .restitution(0.5);
        sim.insert(
            r::RigidBodyBuilder::fixed().translation(r::Vector::new(0.0, y, 0.0)),
            c,
        )
        .1
    });
    // What lies on something soft must feel it move, and a slow motor or spring still pulls.
    let pulled = |j: &Joint| j.drive.is_some() || matches!(j.kind, JointKind::Spring { .. });
    let sleeps = world.softs.is_empty() && !world.joints.iter().any(pulled);
    let mut colliders = Vec::with_capacity(world.bodies.len());
    let handles: Vec<r::RigidBodyHandle> = world
        .bodies
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let free = matches!(b.motion, Motion::Free { .. });
            let (builder, start) = match &b.motion {
                Motion::Still(p) => (r::RigidBodyBuilder::fixed(), *p),
                Motion::Led(p) => (r::RigidBodyBuilder::kinematic_position_based(), p[0]),
                Motion::Free {
                    held,
                    velocity,
                    spin,
                } if held.len() == 1 => (
                    r::RigidBodyBuilder::dynamic()
                        .linvel(v(*velocity))
                        .angvel(v(*spin)),
                    held[0],
                ),
                Motion::Free { held, .. } => {
                    (r::RigidBodyBuilder::kinematic_position_based(), held[0])
                }
            };
            let body = sim.insert_body(
                builder
                    .pose(pose(start))
                    .ccd_enabled(free)
                    .can_sleep(sleeps)
                    .angular_damping(world.turn_drag)
                    .user_data(i as u128),
            );
            let shapes: Vec<r::SharedShape> = b
                .parts
                .iter()
                .filter_map(|p| cache.collider(p, free))
                .collect();
            let volume: f64 = shapes.iter().map(|s| s.mass_properties(1.0).mass()).sum();
            let density = match b.mass {
                Some(m) if volume > 0.0 => m / volume,
                _ => b.density,
            };
            let made = shapes.into_iter().map(|s| {
                let c = r::ColliderBuilder::new(s)
                    .density(if free { density } else { 0.0 })
                    .friction(b.friction)
                    .restitution(b.bounce);
                sim.insert_collider(c, Some(body))
            });
            colliders.push(made.collect::<Vec<_>>());
            body
        })
        .collect();

    let anchor = world
        .joints
        .iter()
        .any(|j| j.b.is_none())
        .then(|| sim.insert_body(r::RigidBodyBuilder::fixed()));
    let joints = world.joints.iter().map(|j| {
        let (b, a) = (j.b.map(|b| handles[b]).or(anchor)?, handles[j.a]);
        let (pa, pb) = (*sim.bodies[a].position(), *sim.bodies[b].position());
        let hangs = inertia(&mut sim, a, j);
        let mut made = joint(j, pa, pb, hangs);
        // First the side that stays, so that positive angles turn `a` about the axis.
        made.set_contacts_enabled(matches!(
            j.kind,
            JointKind::Rope { .. } | JointKind::Spring { .. }
        ));
        if let JointKind::Limb(l) = j.kind {
            let rub = flesh(&mut sim, a, world.gravity.length());
            sim.insert_impulse_joint(b, a, dry(&l, rub));
        }
        Some(sim.insert_impulse_joint(b, a, made))
    });
    let joints = joints.collect();

    let of = colliders.iter().enumerate();
    let of = of
        .flat_map(|(i, c)| c.iter().map(move |c| (*c, i)))
        .collect();
    let mut stage = Stage {
        sim,
        steps,
        unit,
        floor,
        local: vec![r::Pose::IDENTITY; handles.len()],
        handles,
        colliders,
        of,
        sleeps,
        joints,
    };
    let glued = glue::Glued::new(world, &mut stage);
    (stage, glued)
}

/// A joint between `b`, the side that stays, and `a`, from where they are.
fn joint(j: &Joint, a: r::Pose, b: r::Pose, hangs: f64) -> r::GenericJoint {
    use r::{JointAxesMask as Mask, JointAxis as Axis};
    if let JointKind::Limb(l) = j.kind {
        let mut g = r::GenericJointBuilder::new(Mask::LOCKED_SPHERICAL_AXES)
            .local_frame1(pose(l.up))
            .local_frame2(pose(l.own));
        // Flesh slows it down a little, muscles pull it back.
        let turn = l.firm.max(0.0).sqrt() * 4.0 * std::f64::consts::TAU;
        let slow = 3.0 + 1.6 * turn;
        for (i, axis) in [Axis::AngX, Axis::AngY, Axis::AngZ].into_iter().enumerate() {
            g = g
                .limits(axis, [-l.most[i], l.most[i]])
                .motor_position(axis, l.hold[i], turn * turn, slow)
                .motor_model(axis, r::MotorModel::AccelerationBased);
        }
        return g.build();
    }
    if j.kind == JointKind::Through {
        return r::GenericJointBuilder::new(Mask::empty()).build();
    }
    // Both sides agree on a frame turned so that X runs along the axis.
    let frame = |axis: DVec3| {
        pose(Place {
            at: j.at,
            turn: DQuat::from_rotation_arc(DVec3::X, axis.normalize_or(DVec3::X)),
        })
    };
    let made = |locked: Mask, frame: r::Pose| {
        r::GenericJointBuilder::new(locked)
            .local_frame1(b.inverse() * frame)
            .local_frame2(a.inverse() * frame)
    };
    let ends = |to: DVec3| {
        r::GenericJointBuilder::new(Mask::empty())
            .coupled_axes(Mask::LIN_AXES)
            .local_anchor1(b.inverse_transform_point(v(to)))
            .local_anchor2(a.inverse_transform_point(v(j.at)))
    };
    let (mut g, along) = match j.kind {
        JointKind::Fixed => (made(Mask::LOCKED_FIXED_AXES, frame(DVec3::X)), Axis::AngX),
        JointKind::Ball { swing } => {
            let mut g = made(Mask::LOCKED_SPHERICAL_AXES, frame(DVec3::X));
            for axis in [Axis::AngX, Axis::AngY, Axis::AngZ] {
                if let Some(most) = swing {
                    g = g.limits(axis, [-most, most]);
                }
            }
            (g, Axis::AngX)
        }
        JointKind::Hinge { axis, limits } => {
            let g = made(Mask::LOCKED_REVOLUTE_AXES, frame(axis));
            let g = limits.iter().fold(g, |g, l| g.limits(Axis::AngX, *l));
            (g, Axis::AngX)
        }
        JointKind::Slide { axis, limits } => {
            let g = made(Mask::LOCKED_PRISMATIC_AXES, frame(axis));
            let g = limits.iter().fold(g, |g, l| g.limits(Axis::LinX, *l));
            (g, Axis::LinX)
        }
        JointKind::Rope { to, length } => {
            let g = ends(to).limits(Axis::LinX, [0.0, length]);
            (g, Axis::LinX)
        }
        JointKind::Spring { to, length, give } => {
            let (stiff, slow) = give.terms(hangs);
            let g = ends(to).motor_position(Axis::LinX, length, stiff, slow);
            (g, Axis::LinX)
        }
        JointKind::Limb(_) | JointKind::Through => {
            (r::GenericJointBuilder::new(Mask::empty()), Axis::AngX)
        }
    };
    if let Some(Drive::Back(give)) = j.drive {
        let (stiff, slow) = give.terms(hangs);
        g = g.motor_position(along, 0.0, stiff, slow);
    }
    // Real newtons: the other way counts only how hard a body is to turn about its own middle.
    g.motor_model(along, r::MotorModel::ForceBased).build()
}

const RUB: f64 = 0.06;

/// Makes a bone turn as calmly as one that is not much thinner than long, which keeps chains of
/// light and heavy ones steady, and tells the pull its joint takes to move at all.
fn flesh(sim: &mut PhysicsWorld, h: r::RigidBodyHandle, gravity: f64) -> f64 {
    let Some(body) = sim.bodies.get_mut(h) else {
        return 0.0;
    };
    body.recompute_mass_properties_from_colliders(&sim.colliders);
    let own = body.mass_properties().local_mprops;
    let (mass, about) = (own.mass(), w(own.principal_inertia()));
    let long = (6.0 * about.max_element() / mass.max(1e-12)).sqrt();
    let more = r::MassProperties::new(
        own.local_com,
        0.0,
        v(DVec3::splat(about.max_element() * 0.5)),
    );
    body.set_additional_mass_properties(more, true);
    mass * gravity * long * RUB
}

/// What a joint rubs, whatever way it turns.
fn dry(l: &Limb, rub: f64) -> r::GenericJoint {
    use r::{JointAxesMask as Mask, JointAxis as Axis};
    let mut g = r::GenericJointBuilder::new(Mask::empty())
        .local_frame1(pose(l.up))
        .local_frame2(pose(l.own));
    for axis in [Axis::AngX, Axis::AngY, Axis::AngZ] {
        g = g
            .motor_velocity(axis, 0.0, 1e6)
            .motor_max_force(axis, rub)
            .motor_model(axis, r::MotorModel::ForceBased);
    }
    let mut g = g.build();
    g.set_contacts_enabled(false);
    g
}

/// What a joint's spring has to move: the mass of a body, or its inertia about a hinge.
fn inertia(sim: &mut PhysicsWorld, h: r::RigidBodyHandle, j: &Joint) -> f64 {
    let Some(body) = sim.bodies.get_mut(h) else {
        return 1.0;
    };
    body.recompute_mass_properties_from_colliders(&sim.colliders);
    let own = body.mass_properties().clone();
    let mass = own.local_mprops.mass();
    let JointKind::Hinge { axis, .. } = j.kind else {
        return mass.max(1e-9);
    };
    let axis = axis.normalize_or(DVec3::X);
    let pose = *body.position();
    let off = (w(pose * own.local_mprops.local_com) - j.at).cross(axis);
    // The axis as the body's own main directions see it.
    let main = (pose.rotation * own.local_mprops.principal_inertia_local_frame).inverse();
    let seen = w(main * v(axis));
    let about = w(own.local_mprops.principal_inertia());
    ((seen * seen).dot(about) + mass * off.length_squared()).max(1e-12)
}

impl Give {
    /// Pull per metre and per metre a second, for this mass; or by angle, for this inertia.
    fn terms(self, mass: f64) -> (f64, f64) {
        let turn = self.hertz * std::f64::consts::TAU;
        (turn * turn * mass, 2.0 * self.damping * turn * mass)
    }
}

impl Stage {
    /// Turn motors on and off.
    fn drive(&mut self, world: &World, frame: usize) {
        for (j, h) in world.joints.iter().zip(self.joints.clone()) {
            let Some(Drive::Motor {
                speed,
                force,
                from,
                until,
            }) = j.drive
            else {
                continue;
            };
            let on = frame == from;
            if !on && frame != until {
                continue;
            }
            let axis = match j.kind {
                JointKind::Slide { .. } => r::JointAxis::LinX,
                _ => r::JointAxis::AngX,
            };
            let turns = inertia(&mut self.sim, self.handles[j.a], j);
            if let Some(made) = h.and_then(|h| self.sim.impulse_joints.get_mut(h, true)) {
                // Up to speed at once, unless the force is too small.
                let (speed, firm) = if on { (speed, 1e6 * turns) } else { (0.0, 0.0) };
                made.data.set_motor_velocity(axis, speed, firm);
                made.data
                    .set_motor_max_force(axis, force.unwrap_or(f64::MAX));
            }
        }
    }

    /// Take joints apart that are pulled too hard.
    fn part(&mut self, world: &World, long: f64, frame: usize, out: &mut Outcome) {
        for (i, j) in world.joints.iter().enumerate() {
            let (Some(most), Some(h)) = (j.breaks, self.joints[i]) else {
                continue;
            };
            let Some(made) = self.sim.impulse_joints.get(h) else {
                continue;
            };
            // What holds the points together, along the three axes of the joint.
            let pull = |k: usize| match j.kind {
                JointKind::Rope { .. } if k == 0 => made.data.limits[0].impulse,
                JointKind::Spring { .. } if k == 0 => made.data.motors[0].impulse,
                JointKind::Rope { .. } | JointKind::Spring { .. } => 0.0,
                JointKind::Slide { .. } if k == 0 => {
                    made.data.limits[0].impulse + made.data.motors[0].impulse
                }
                _ => made.impulses[k],
            };
            let pull = DVec3::new(pull(0), pull(1), pull(2)).length();
            if pull * self.sim.integration_parameters.num_solver_iterations as f64 > most * long {
                self.sim.impulse_joints.remove(h, true);
                self.joints[i] = None;
                out.parted[i] = Some(frame + 1);
            }
        }
    }
}

/// Pairs that start inside each other. Looked for in a world of its own: the search uses up
/// what the first real step needs.
fn overlaps(world: &World, cache: &mut shape::Cache) -> Vec<(usize, Option<usize>, f64)> {
    let (
        Stage {
            mut sim, floor, of, ..
        },
        _,
    ) = stage(world, cache);
    let mut out: Vec<(usize, Option<usize>, f64)> = Vec::new();
    sim.detect_collisions(&(), &());
    let owner = |c: r::ColliderHandle| {
        if Some(c) == floor {
            return Some(None);
        }
        of.get(&c).copied().map(Some)
    };
    for pair in sim.contact_pairs() {
        let (Some(a), Some(b)) = (owner(pair.collider1), owner(pair.collider2)) else {
            continue;
        };
        let deep = pair.manifolds().iter().flat_map(|m| &m.points);
        let deep = deep.fold(0.0f64, |d, p| d.max(-p.dist));
        let (first, second) = match (a, b) {
            (Some(a), b) => (a, b),
            (None, Some(b)) => (b, None),
            (None, None) => continue,
        };
        if deep > 0.0 {
            out.push((first, second, deep));
        }
    }
    out.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(b.2.total_cmp(&a.2)));
    out.dedup_by_key(|o| (o.0, o.1));
    out
}

/// Run a world. Bodies without a usable shape stay at their first place.
pub fn run(world: &World) -> Outcome {
    let mut cache = shape::Cache::default();
    let overlaps = overlaps(world, &mut cache);
    let (mut stage, mut glued) = stage(world, &mut cache);
    let (steps, unit) = (stage.steps, stage.unit);
    let tears = tear::Tears::default();
    let mut cloth_handles = Vec::new();
    for c in &world.cloths {
        let handle = insert_cloth(&mut stage.sim, c);
        cloth_handles.push(tear::Sheet::new(handle, c.points.len()));
    }

    let mut softs = soft::Softs::new(&world.softs);

    let mut out = Outcome {
        bodies: vec![Vec::with_capacity(world.frames + 1); world.bodies.len()],
        cloths: vec![Vec::new(); world.cloths.len()],
        torn: vec![None; world.cloths.len()],
        softs: vec![Vec::new(); world.softs.len()],
        overlaps,
        glued: Vec::new(),
        parted: vec![None; world.joints.len()],
        at_rest: false,
    };
    let record = |stage: &Stage, sheets: &[tear::Sheet], softs: &soft::Softs, out: &mut Outcome| {
        let sim = &stage.sim;
        for (i, o) in out.bodies.iter_mut().enumerate() {
            o.push(stage.place(i));
        }
        for (s, o) in sheets.iter().zip(&mut out.cloths) {
            o.push(s.places(&sim.soft_bodies));
        }
        for (s, o) in softs.list.iter().zip(&mut out.softs) {
            o.extend(s.as_ref().map(soft::Jelly::points));
        }
    };
    record(&stage, &cloth_handles, &softs, &mut out);
    let tearing = world.cloths.iter().any(|c| c.tears.is_some());
    let mut calm = 0;
    let mut lying = lying(world);
    let long = 1.0 / (world.frames_per_second * steps as f64);
    let draped: Vec<f64> = world
        .cloths
        .iter()
        .map(|c| shape::extent(&c.points) * 1e-3)
        .chain(world.softs.iter().map(|s| shape::extent(&s.points) * 3e-4))
        .collect();
    // Bodies stuck to another go where that one is led.
    let leads: Vec<usize> = (0..world.bodies.len())
        .filter(|i| stage.handles[..*i].iter().all(|h| *h != stage.handles[*i]))
        .collect();
    for frame in 0..world.frames {
        for &i in &leads {
            let (b, h) = (&world.bodies[i], stage.handles[i]);
            if let Motion::Free {
                held,
                velocity,
                spin,
            } = &b.motion
            {
                if held.len() > 1 && held.len() == frame + 1 {
                    release(&mut stage.sim.bodies[h], *velocity, *spin);
                }
            }
        }
        for (c, h) in world.cloths.iter().zip(&cloth_handles) {
            if c.release != Some(frame) {
                continue;
            }
            for piece in &h.pieces {
                let Some(s) = stage.sim.soft_bodies.get_mut(piece.handle) else {
                    continue;
                };
                for (i, point) in piece.points.iter().enumerate() {
                    if c.pins.contains(&h.own(*point)) {
                        s.set_particle_pinned(i, false);
                    }
                }
            }
        }
        for (s, j) in world.softs.iter().zip(&mut softs.list) {
            if let Some(j) = j.as_mut().filter(|_| s.release == Some(frame)) {
                j.let_go(s);
            }
        }
        glued.burst(world, &mut stage, frame);
        stage.drive(world, frame);
        for step in 1..=steps {
            let t = step as f64 / steps as f64;
            let time = (frame as f64 + t) / world.frames_per_second;
            for &i in &leads {
                let (b, h) = (&world.bodies[i], stage.handles[i]);
                let led = match &b.motion {
                    Motion::Led(p) => p,
                    Motion::Free { held, .. } => held,
                    Motion::Still(_) => continue,
                };
                if let Some([from, to]) = led.get(frame..frame + 2) {
                    let next = pose(between(*from, *to, t)) * stage.local[i].inverse();
                    stage.sim.bodies[h].set_next_kinematic_position(next);
                }
            }
            for (c, h) in world.cloths.iter().zip(&cloth_handles) {
                let led: HashMap<u32, r::Vector> = match c.led.get(frame..frame + 2) {
                    Some([from, to]) => {
                        let ways = from.iter().zip(to).map(|(a, b)| v(a.lerp(*b, t)));
                        c.pins.iter().copied().zip(ways).collect()
                    }
                    _ => HashMap::new(),
                };
                for piece in &h.pieces {
                    let Some(s) = stage.sim.soft_bodies.get_mut(piece.handle) else {
                        continue;
                    };
                    if !led.is_empty() {
                        for (i, point) in piece.points.iter().enumerate() {
                            if let Some(to) = led.get(&h.own(*point)) {
                                s.set_particle_kinematic_target(i, *to);
                            }
                        }
                    }
                    blow(c, s, time, long);
                }
            }
            let now = (frame, (step - 1) as f64 / steps as f64, t);
            softs.advance(&mut stage.sim, &world.softs, long, now);
            let before = (!world.glued.is_empty()).then(|| glue::speeds(&stage.sim));
            if tearing {
                stage.sim.step_with_events(&(), &tears);
                tear::follow(&tears, &mut cloth_handles, frame);
            } else {
                stage.sim.step();
            }
            stage.part(world, long, frame, &mut out);
            if let Some(before) = before {
                glued.after(world, &mut stage, &before, frame);
            }
        }
        record(&stage, &cloth_handles, &softs, &mut out);
        for (bones, slow) in &mut lying {
            ease(&mut stage, &out, world, bones, slow);
        }
        // Nothing has moved for a third of a second: it is over.
        calm = if still(&out, 1e-4 * unit, &draped) {
            calm + 1
        } else {
            0
        };
        out.at_rest = calm as f64 >= world.frames_per_second / 3.0
            && !world.joints.iter().any(|j| waits(j, frame));
        if world.until_rest && out.at_rest {
            break;
        }
    }
    out.glued = glued.held();
    for (k, s) in cloth_handles.iter().enumerate() {
        out.torn[k] = s.finish(&world.cloths[k], &stage.sim.soft_bodies, &mut out.cloths[k]);
    }
    out
}

/// The bones of each limp body, and how many frames it has hardly moved.
fn lying(world: &World) -> Vec<(Vec<usize>, usize)> {
    let mut root: Vec<usize> = (0..world.bodies.len()).collect();
    let ends = |j: &Joint| Some((j.a, j.b.filter(|_| matches!(j.kind, JointKind::Limb(_)))?));
    for (a, b) in world.joints.iter().filter_map(ends) {
        let (from, to) = (root[a], root[b]);
        for r in root.iter_mut().filter(|r| **r == from) {
            *r = to;
        }
    }
    let mut all: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, r) in root.iter().enumerate() {
        all.entry(*r).or_default().push(i);
    }
    let bodies = all.into_values().filter(|b| b.len() > 1);
    bodies.map(|b| (b, 0)).collect()
}

/// A heap of bones creeps on for long: what hardly moves any more is slowed until it lies.
fn ease(stage: &mut Stage, out: &Outcome, world: &World, bones: &[usize], slow: &mut usize) {
    let fps = world.frames_per_second;
    let near = bones
        .iter()
        .all(|i| match (&out.bodies[*i][..], &world.bodies[*i].motion) {
            ([.., a, b], Motion::Free { held, .. }) => {
                out.bodies[*i].len() > held.len() + 1
                    && (a.at - b.at).length() * fps < 0.2
                    && a.turn.angle_between(b.turn) * fps < 1.0
            }
            _ => false,
        });
    *slow = if near { *slow + 1 } else { 0 };
    let drag = (*slow as f64 / fps * 15.0).min(15.0);
    for i in bones {
        let body = &mut stage.sim.bodies[stage.handles[*i]];
        body.set_linear_damping(drag);
        body.set_angular_damping(drag + world.turn_drag);
    }
}

/// Whether a joint's motor will still start.
fn waits(j: &Joint, frame: usize) -> bool {
    matches!(j.drive, Some(Drive::Motor { from, .. }) if from > frame)
}

/// Whether nothing moved more than `near` in the last frame, and no cloth or soft body more than its own.
fn still(out: &Outcome, near: f64, draped: &[f64]) -> bool {
    let bodies = out.bodies.iter().all(|b| {
        let [.., a, b] = &b[..] else { return true };
        (a.at - b.at).length() <= near && a.turn.dot(b.turn).abs() > 1.0 - 1e-8
    });
    bodies
        && out
            .cloths
            .iter()
            .chain(&out.softs)
            .zip(draped)
            .all(|(c, near)| {
                let [.., a, b] = &c[..] else { return true };
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (*a - *b).length() <= *near)
            })
}

/// A wave as smooth as a sine, from plain arithmetic, which is the same on every machine.
fn wave(turns: f64) -> f64 {
    let half = (turns * 2.0).floor();
    let u = turns * 2.0 - half;
    let up = 4.0 * u * (1.0 - u);
    if half.rem_euclid(2.0) == 0.0 {
        up
    } else {
        -up
    }
}

/// The share of its speed against the air that a sheet of `weight` loses in `long` seconds.
fn pull_of_air(speed: f64, long: f64, weight: f64) -> f64 {
    1.2 * speed * long / weight
}

/// Most of that a step can have: with more, cloth would be thrown to and fro, ever faster.
const MOST_PULL: f64 = 0.6;

/// Push of the wind on each point of a cloth, by the way its faces look, for a step of `long`
/// seconds.
fn blow(c: &Cloth, s: &mut r::SoftBody, time: f64, long: f64) {
    if c.wind == DVec3::ZERO && !c.air {
        return;
    }
    // Swirls drift with the wind: seen from one place it turns to and fro and swells.
    let strength = c.wind.length();
    let along = c.wind.normalize_or_zero();
    let size = shape::extent(&c.points).max(1e-6);
    let (side, up) = along.any_orthonormal_pair();
    let swirl = |p: DVec3| {
        if c.gusts == 0.0 || strength == 0.0 {
            return DVec3::ZERO;
        }
        let gone = (strength * time - p.dot(along)) / size;
        let (a, b) = (p.dot(side) / size, p.dot(up) / size);
        let turn = wave(gone * 0.9 + 0.2 * b) + 0.6 * wave(gone * 1.7 + 0.3 * a + 0.37);
        let rise = wave(gone * 0.7 + 0.3 * a + 0.61) + 0.5 * wave(gone * 1.9 + 0.2 * b + 0.13);
        let swell = wave(gone * 0.31 + 0.2);
        (side * turn * 0.4 + up * rise * 0.25 + along * swell * 0.35) * strength * c.gusts
    };
    let n = s.num_particles();
    let at: Vec<DVec3> = s.particle_positions().map(w).collect();
    let speed: Vec<DVec3> = s.particle_velocities().map(w).collect();
    let mut force = vec![DVec3::ZERO; n];
    for t in s.boundary() {
        let [a, b, d] = t.map(|i| i as usize);
        let area = (at[b] - at[a]).cross(at[d] - at[a]) / 2.0;
        let middle = (at[a] + at[b] + at[d]) / 3.0;
        let flow = c.wind + swirl(middle) - (speed[a] + speed[b] + speed[d]) / 3.0;
        // Pressure of moving air on a plate: density times speed squared.
        let most = MOST_PULL / pull_of_air(flow.length(), long, c.weight).max(MOST_PULL);
        let push = area.normalize_or_zero() * flow.dot(area) * flow.length() * 1.2 * most;
        for i in [a, b, d] {
            force[i] += push / 3.0;
        }
    }
    s.reset_forces(false);
    for (i, f) in force.into_iter().enumerate() {
        s.add_particle_force(i, v(f), true);
    }
}

fn insert_cloth(sim: &mut PhysicsWorld, c: &Cloth) -> Option<r::SoftBodyHandle> {
    let points: Vec<r::Vector> = c.points.iter().map(|p| v(*p)).collect();
    let mut masses = vec![0.0; points.len()];
    for t in &c.triangles {
        let [a, b, d] = t.map(|i| c.points[i as usize]);
        let area = (b - a).cross(d - a).length() / 2.0;
        for i in t {
            masses[*i as usize] += area * c.weight / 3.0;
        }
    }
    let least = masses.iter().sum::<f64>() / masses.len().max(1) as f64 * 1e-3;
    for m in &mut masses {
        *m = m.max(least);
    }
    let bend = 1.0 + 25.0 * c.stiffness * c.stiffness;
    let material = r::SoftBodyMaterial {
        tear_strain: c.tears,
        // A jolt of a single step tears nothing.
        tear_smoothing: if c.tears.is_some() { 0.004 } else { 0.0 },
        edge_softness: r::SpringCoefficients::new(1000.0, 1.0),
        bend_softness: r::SpringCoefficients::new(bend, 1.0),
        ..Default::default()
    };
    let builder = r::SoftBodyBuilder::trimesh(points, c.triangles.clone())?;
    let threads = builder.edges.len() + builder.bend_edges.len();
    let threads = if c.tears.is_some() { threads } else { 0 };
    let builder = builder
        .edge_tear_resistance(tear::uneven(threads))
        // On, it would hold the sheet's first shape, as jelly does.
        .shape_matching(false)
        .masses(masses)
        .material(material)
        .pinned_particles(c.pins.iter().copied())
        .particle_radius(c.thickness / 2.0)
        .self_contacts(true)
        .linear_damping(c.drag)
        .surface_collider(r::ColliderBuilder::ball(1.0).friction(c.friction));
    Some(sim.insert_soft_body(builder))
}

#[cfg(test)]
mod tests;
