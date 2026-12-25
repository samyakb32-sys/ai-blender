//! Sparks, rain, snow and other small things that fly.

use super::super::{finite3, new_id, require, unknown, Changes, Ctx};
use super::liquid_ops::{blocks, frames, Block};
use super::physics_ops::{
    floor, frames_per_second, in_the_way, invalid, poses, ranged, subtree, vector, Around,
};
use super::positive;
use crate::model::{Kind, MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::expr::{compile, Setting, Var};
use engine3d_geometry::noise::random;
use engine3d_geometry::par;
use engine3d_geometry::particles::{Flight, Hit, Look, Particle, Simulation};
use engine3d_protocol::{self as p, ErrorInfo, ParticleKind};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet};

/// Particles in the air at once.
const MAX_ALIVE: usize = 50_000;
/// Corners kept over all frames.
const MAX_KEPT: usize = 30_000_000;
/// Particles times steps.
const MAX_WORK: f64 = 1e8;

/// What a kind is like where nothing else is said.
struct Usual {
    rate: f64,
    burst: u32,
    life: f64,
    radius: f64,
    vary: f64,
    velocity: [f64; 3],
    spread: f64,
    weight: f64,
    drag: f64,
    swirl: f64,
    hit: p::ParticleHit,
    shape: p::ParticleShape,
    trail: f64,
    color: &'static str,
    /// Has been going on for a life already at the first frame.
    ever: bool,
    /// Share of the life over which it gets smaller, at the end.
    fades: f64,
}

fn usual(kind: ParticleKind) -> Usual {
    use p::{ParticleHit as H, ParticleShape as S};
    let sparks = Usual {
        rate: 120.0,
        burst: 0,
        life: 1.2,
        radius: 0.004,
        vary: 0.5,
        velocity: [0.0, 3.0, 0.0],
        spread: 1.5,
        weight: 1.0,
        drag: 0.6,
        swirl: 0.0,
        hit: H::Bounce,
        shape: S::Streak,
        trail: 0.04,
        color: "mix(#ff4a08, #ffd890, along * along)",
        ever: false,
        fades: 0.4,
    };
    match kind {
        ParticleKind::Sparks => sparks,
        ParticleKind::Embers => Usual {
            rate: 30.0,
            life: 2.5,
            velocity: [0.0, 1.0, 0.0],
            spread: 0.4,
            weight: -0.2,
            drag: 2.0,
            swirl: 0.8,
            hit: H::Die,
            trail: 0.03,
            ever: true,
            ..sparks
        },
        ParticleKind::Rain => Usual {
            rate: 1500.0,
            life: 2.0,
            radius: 0.0015,
            vary: 0.4,
            velocity: [0.0, -7.0, 0.0],
            spread: 0.2,
            drag: 1.3,
            hit: H::Die,
            trail: 0.025,
            color: "1",
            ever: true,
            fades: 0.0,
            ..sparks
        },
        ParticleKind::Snow => Usual {
            rate: 150.0,
            life: 8.0,
            radius: 0.012,
            velocity: [0.0, -1.0, 0.0],
            spread: 0.2,
            drag: 10.0,
            swirl: 0.4,
            hit: H::Stick,
            shape: S::Ball,
            color: "1",
            ever: true,
            fades: 0.15,
            ..sparks
        },
        ParticleKind::Dust => Usual {
            rate: 40.0,
            life: 6.0,
            radius: 0.002,
            velocity: [0.0; 3],
            spread: 0.05,
            weight: 0.0,
            drag: 5.0,
            swirl: 0.1,
            hit: H::Die,
            shape: S::Ball,
            color: "1",
            ever: true,
            fades: 0.3,
            ..sparks
        },
        ParticleKind::Confetti => Usual {
            rate: 0.0,
            burst: 300,
            life: 6.0,
            radius: 0.02,
            vary: 0.3,
            velocity: [0.0, 6.0, 0.0],
            spread: 3.0,
            drag: 4.0,
            swirl: 0.5,
            hit: H::Stick,
            shape: S::Flake,
            color: "hsv(particle, 0.85, 1)",
            fades: 0.1,
            ..sparks
        },
    }
}

/// Where new ones start.
enum From {
    Box(DVec3, DVec3),
    Ball(DVec3, f64),
    /// Which of the blocks, and the area up to and with each of its triangles.
    Skin(Vec<(usize, Vec<f64>)>, f64),
}

const VARS: [Var; 2] = [
    Var {
        name: "particle",
        wide: false,
        wind: [DVec3::ZERO; 2],
    },
    Var {
        name: "along",
        wide: false,
        wind: [DVec3::ZERO; 2],
    },
];

/// The triangles of a block at a frame.
fn at(b: &Block, frame: usize) -> &[DVec3] {
    &b.solid.points[frame.min(b.solid.points.len() - 1)]
}

fn tree(blocks: &[&Block], frame: usize) -> Bvh {
    let mut tris = Vec::new();
    for b in blocks {
        let points = at(b, frame);
        tris.extend(b.solid.triangles.iter().map(|t| {
            let [a, b, c] = t.map(|i| points[i as usize].as_vec3());
            Tri {
                v0: a,
                e1: b - a,
                e2: c - a,
            }
        }));
    }
    Bvh::new(&tris)
}

/// The way out of triangle `tri` of the blocks one after the other.
fn normal(blocks: &[&Block], frame: usize, mut tri: usize) -> DVec3 {
    for b in blocks {
        if let Some(t) = b.solid.triangles.get(tri) {
            let points = at(b, frame);
            let [a, b, c] = t.map(|i| points[i as usize]);
            return (b - a).cross(c - a).normalize_or(DVec3::Y);
        }
        tri -= b.solid.triangles.len();
    }
    DVec3::Y
}

/// The points of every slot at every frame. Where a slot is empty, it is a point where the last
/// one was, or where the next will be.
pub(super) fn film(
    kept: &[Vec<Option<Particle>>],
    look: &Look,
    seed: u64,
    size: impl Fn(&Particle) -> f64 + Sync,
) -> Vec<Vec<[f32; 3]>> {
    let slots = kept.last().map_or(0, Vec::len);
    let points = look.points().len();
    let one = |f: usize, k: usize| kept.get(f)?.get(k).copied().flatten().map(|p| p.at);
    let rest: Vec<Vec<DVec3>> = (0..slots)
        .map(|k| {
            let first = (0..kept.len()).find_map(|f| one(f, k));
            let mut last = first.unwrap_or(DVec3::ZERO);
            (0..kept.len())
                .map(|f| {
                    last = one(f, k).or_else(|| one(f + 1, k)).unwrap_or(last);
                    last
                })
                .collect()
        })
        .collect();
    par::map(kept.len(), |f| {
        let mut out = Vec::with_capacity(slots * points);
        for (k, still) in rest.iter().enumerate() {
            match kept[f].get(k).copied().flatten() {
                Some(p) => look.place(&p, size(&p), seed, &mut out),
                None => out.extend(std::iter::repeat_n(still[f].as_vec3().to_array(), points)),
            }
        }
        out
    })
}

pub fn particles(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshParticles,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    let us = usual(o.kind);
    let or = |field: &str, v: Option<f64>, or: f64, most: f64| {
        ranged(cx, field, v.unwrap_or(or), most, &o.id)
    };
    let fps = frames_per_second(scene);
    let from = o.from.unwrap_or(0);
    let to = o.to.unwrap_or(from.saturating_add(90));
    let count = frames(cx, &o.id, from, to, 1)?;
    // A burst alone is a burst: no stream with it but the one asked for.
    let rate = or(
        "rate",
        o.rate,
        if o.burst.is_some() { 0.0 } else { us.rate },
        1e6,
    )?;
    let burst = o
        .burst
        .unwrap_or(if o.rate.is_some() { 0 } else { us.burst }) as usize;
    let life = positive(cx, "life", o.life.unwrap_or(us.life), &o.id)?.min(1e4);
    if rate == 0.0 && burst == 0 {
        return Err(bad("rate", "rate and burst are 0: nothing flies".into()));
    }
    let lead = or(
        "lead_in",
        o.lead_in,
        if us.ever { life.min(15.0) } else { 0.0 },
        60.0,
    )?;
    let lead = (lead * fps).round() as i64;
    let stop = match o.stop {
        Some(s) if s <= from => return Err(bad("stop", format!("must be after from ({from})"))),
        Some(s) => (s - from) as f64 / fps,
        None => 1e12,
    };
    let radius = positive(cx, "radius", o.radius.unwrap_or(us.radius), &o.id)?;
    let vary = or("vary", o.vary, us.vary, 1.0)? * 0.95;
    let weight = o.weight.unwrap_or(us.weight);
    if !(-10.0..=10.0).contains(&weight) {
        return Err(bad("weight", format!("must be -10 to 10, got {weight}")));
    }
    let of = Flight {
        rate,
        burst,
        start: [-(lead as f64) / fps, stop],
        life,
        vary: 0.4,
        velocity: vector(cx, "velocity", o.velocity.unwrap_or(us.velocity), 1000.0)?,
        outward: or("outward", o.outward, 0.0, 1000.0)?,
        spread: or("spread", o.spread, us.spread, 1000.0)?,
        gravity: DVec3::NEG_Y * (9.81 * weight),
        drag: or("drag", o.drag, us.drag, 1000.0)?,
        wind: vector(cx, "wind", o.wind.unwrap_or([0.0; 3]), 200.0)?,
        swirl: or("swirl", o.swirl, us.swirl, 100.0)?,
        hit: match o.hit.unwrap_or(us.hit) {
            p::ParticleHit::Die => Hit::Die,
            p::ParticleHit::Bounce => Hit::Bounce,
            p::ParticleHit::Stick => Hit::Stick,
            p::ParticleHit::Pass => Hit::Pass,
        },
        splash: 0,
        radius,
        seed: o.seed.unwrap_or(0).into(),
        frames_per_second: fps,
    };
    let splash = o.splash.unwrap_or(0);
    if splash > 12 {
        return Err(bad("splash", format!("must be 0 to 12, got {splash}")));
    }
    if splash > 0 && of.hit != Hit::Die {
        let m = "is for particles that end where they hit; send hit \"die\"".to_owned();
        return Err(bad("splash", m));
    }
    let of = Flight {
        splash: splash as usize,
        ..of
    };
    let trail = or("trail", o.trail, us.trail, 10.0)?;
    let look = match (&o.mesh, o.shape) {
        (Some(_), Some(_)) => {
            let m = "is for particles without a mesh; send mesh or shape".to_owned();
            return Err(bad("shape", m));
        }
        (Some(id), None) => {
            require(scene, cx, "mesh", id, Kind::Mesh)?;
            let asset = &scene.meshes[id];
            let b = asset.local_bounds;
            let long = (b.max - b.min).max_element();
            if b.is_empty() || !(long > 0.0 && long.is_finite()) {
                return Err(bad("mesh", format!("mesh '{id}' is empty")));
            }
            // Round its middle.
            let mut mesh = asset.mesh.as_ref().clone();
            let middle = (b.min + b.max) / 2.0;
            for p in &mut mesh.positions {
                *p = (DVec3::from_array(*p) - middle).to_array();
            }
            Look::Copy(Box::new(mesh), 2.0 / long)
        }
        (None, shape) => match shape.unwrap_or(us.shape) {
            p::ParticleShape::Streak => Look::Streak(trail),
            p::ParticleShape::Ball => Look::Ball,
            p::ParticleShape::Flake => Look::Flake,
        },
    };
    let along = look.points();
    let points = along.len();
    // As many as are there at once, with the rest a slot takes.
    let least = (rate * life.min((count + lead) as f64 / fps) * 0.5) as usize + burst;
    // What splashes is there for a quarter of a second.
    let least = least + (f64::from(splash) * rate * 0.25) as usize;
    let most = MAX_ALIVE.min(MAX_KEPT / (points * (count as usize + 1)));
    if least > most {
        let m = format!(
            "about {least} particles at once over {count} frames are too many, at most {most} fit"
        );
        return Err(bad(if burst > most { "burst" } else { "rate" }, m)
            .with_hint("Fewer and larger ones, a shorter life or fewer frames."));
    }
    let work = least as f64 * (count + lead) as f64;
    if work > MAX_WORK {
        return Err(bad("life", "too many particles for so many frames".into())
            .with_hint("Lower rate, life or lead_in."));
    }
    let lets = BTreeMap::new();
    let setting = Setting {
        lets: &lets,
        vars: &VARS,
        seed: of.seed,
        reach: None,
    };
    let text = o
        .color
        .as_ref()
        .map_or(us.color.to_owned(), p::Formula::text);
    let program =
        compile(&setting, &[("color", &text, true)]).map_err(|f| bad(&f.place, f.message))?;

    // What is in the way, and where they come from.
    let moved = BTreeSet::new();
    let around = Around {
        field: "solids",
        only: o.solids.as_deref(),
        moved: &moved,
        friction: 0.0,
        bounce: 0.0,
    };
    let in_way = if of.hit == Hit::Pass {
        Vec::new()
    } else {
        in_the_way(scene, cx, &around, ch)?
    };
    let s = &o.source;
    let mut all = in_way.clone();
    let mut own = Vec::new();
    if let Some(node) = &s.node {
        if !scene.nodes.contains_key(node) {
            return Err(unknown(scene, cx, "source/node", node, Kind::Node));
        }
        own = subtree(scene, node);
        own.retain(|n| scene.nodes[n].mesh.is_some());
        if own.is_empty() {
            return Err(bad(
                "source/node",
                format!("node '{node}' has no mesh to start from"),
            ));
        }
        all.extend(own.iter().filter(|n| !in_way.contains(n)).cloned());
    }
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let poses = poses(scene, cx, Some((from, to)), &ids)?;
    let things = blocks(scene, cx, &o.id, &all, &poses)?;
    let start = match (s.at, s.radius, s.size, &s.node) {
        (Some(at), radius, None, None) => {
            let at = DVec3::from_array(finite3(cx, "source/at", at)?);
            From::Ball(at, or("source/radius", radius, 0.0, 1e6)?)
        }
        (Some(at), None, Some(size), None) => {
            let at = DVec3::from_array(finite3(cx, "source/at", at)?);
            let size = DVec3::from_array(finite3(cx, "source/size", size)?);
            if size.min_element() < 0.0 {
                return Err(bad("source/size", "must not be below 0".into()));
            }
            From::Box(at - size / 2.0, at + size / 2.0)
        }
        (None, None, None, Some(node)) => {
            let mut sum = 0.0;
            let mut skins = Vec::new();
            for (k, b) in things
                .iter()
                .enumerate()
                .filter(|(_, b)| own.contains(&b.id))
            {
                let points = at(b, 0);
                let up_to = b.solid.triangles.iter().map(|t| {
                    let [a, b, c] = t.map(|i| points[i as usize]);
                    sum += (b - a).cross(c - a).length() / 2.0;
                    sum
                });
                skins.push((k, up_to.collect()));
            }
            if !(sum > 0.0 && sum.is_finite()) {
                return Err(bad("source/node", format!("node '{node}' has no surface")));
            }
            From::Skin(skins, sum)
        }
        _ => {
            let m = "name at (a point), at with radius or size, or node".to_owned();
            return Err(bad("source", m).with_hint(
                "e.g. {\"at\":[0,3,0],\"size\":[6,0.2,6]} above the scene for rain or snow.",
            ));
        }
    };
    if matches!(o.kind, ParticleKind::Rain | ParticleKind::Snow)
        && matches!(start, From::Ball(_, r) if r < radius * 10.0)
    {
        ch.warnings.push(format!(
            "mesh.particles '{}': all of it falls from one point; source {{at, size:[6,0.2,6]}} spreads it out",
            o.id
        ));
    }
    let lowest = things
        .iter()
        .map(|s| s.bounds.min.y)
        .fold(f64::INFINITY, f64::min);
    let ground = if of.hit == Hit::Pass {
        None
    } else {
        floor(cx, o.floor, lowest)?
    };

    let solid: Vec<&Block> = things.iter().filter(|b| in_way.contains(&b.id)).collect();
    let (moving, still): (Vec<&Block>, Vec<&Block>) = solid.into_iter().partition(|b| b.moves);
    let still_tree = tree(&still, 0);
    let mut sim = Simulation::new(&of, -(lead as f64) / fps, most);
    // Particles of every kept frame, slot by slot.
    let mut kept: Vec<Vec<Option<Particle>>> = Vec::with_capacity(count as usize + 1);
    let mut moving_tree = tree(&moving, 0);
    for f in -lead..=count {
        let frame = f.max(0) as usize;
        if f > 0 && !moving.is_empty() {
            moving_tree = tree(&moving, frame);
        }
        let begin = |own: u64, _: f64| -> (DVec3, DVec3) {
            let r = |k: i64| random([own as i64, k, 79], of.seed);
            match &start {
                From::Box(lo, hi) => (
                    *lo + (*hi - *lo) * DVec3::new(r(0), r(1), r(2)),
                    DVec3::ZERO,
                ),
                From::Ball(at, radius) => {
                    let z = r(0) * 2.0 - 1.0;
                    let turn = r(1) * std::f64::consts::TAU;
                    let flat = (1.0 - z * z).max(0.0).sqrt();
                    let way = DVec3::new(flat * turn.cos(), z, flat * turn.sin());
                    (*at + way * (radius * r(2).cbrt()), DVec3::ZERO)
                }
                From::Skin(skins, sum) => {
                    let mark = r(0) * sum;
                    let last = |s: &(usize, Vec<f64>)| s.1.last().is_some_and(|l| *l > mark);
                    let (k, up_to) = skins.iter().find(|s| last(s)).unwrap_or(&skins[0]);
                    let tri = up_to.partition_point(|a| *a <= mark).min(up_to.len() - 1);
                    let b = &things[*k];
                    let points = at(b, frame);
                    let [a, b, c] = b.solid.triangles[tri].map(|i| points[i as usize]);
                    let (mut u, mut v) = (r(1), r(2));
                    if u + v > 1.0 {
                        (u, v) = (1.0 - u, 1.0 - v);
                    }
                    let out = (b - a).cross(c - a).normalize_or(DVec3::Y);
                    (a + (b - a) * u + (c - a) * v, out)
                }
            }
        };
        let meets = |a: DVec3, b: DVec3| -> Option<(f64, DVec3)> {
            let way = (b - a).as_vec3();
            let mut best: Option<(f64, DVec3)> = None;
            for (tree, blocks) in [(&still_tree, &still), (&moving_tree, &moving)] {
                let far = best.map_or(1.0, |b| b.0 as f32);
                if let Some(h) = tree.trace(a.as_vec3(), way, far, false, |_| true) {
                    best = Some((f64::from(h.t), normal(blocks, frame, h.tri as usize)));
                }
            }
            if let Some(y) = ground {
                if b.y < y && a.y > y {
                    let t = (a.y - y) / (a.y - b.y);
                    if best.is_none_or(|b| t < b.0) {
                        best = Some((t, DVec3::Y));
                    }
                }
            }
            best
        };
        if f > -lead {
            sim.frame(&begin, &meets);
        }
        if f == 0 {
            sim.burst(&begin);
        }
        if f >= 0 {
            kept.push(sim.slots.clone());
        }
    }
    let slots = sim.slots.len();
    if slots == 0 {
        return Err(
            bad("rate", "no particle starts before the last frame".into())
                .with_hint("A higher rate, or more frames."),
        );
    }
    if sim.full {
        ch.warnings.push(format!(
            "mesh.particles '{}': only {most} fit at once, so some did not start",
            o.id
        ));
    }

    let fades = us.fades;
    let shapes = film(&kept, &look, of.seed, |p| {
        let size = radius * (1.0 - vary * random([p.own as i64, 5, 80], of.seed));
        let left = 1.0 - p.age / p.life;
        let size = if p.splashed { size * 0.9 } else { size };
        size * if left < fades { left / fades } else { 1.0 }
    });
    if !shapes.iter().flatten().flatten().all(|v| v.abs() < 1e9) {
        return Err(bad("velocity", "particles fly beyond 1e9 m".into()));
    }
    let mut mesh = look.mesh(slots);
    let vars = |k: usize| {
        let own = random([k as i64, 6, 80], of.seed);
        vec![
            vec![DVec3::splat(own); points],
            along.iter().map(|a| DVec3::splat(*a)).collect(),
        ]
    };
    let mut room = Vec::new();
    for k in 0..slots {
        // Few enough at a time for the formula.
        let vars = vars(k);
        for first in (0..points).step_by(engine3d_geometry::expr::BATCH) {
            let n = (points - first).min(engine3d_geometry::expr::BATCH);
            let part: Vec<Vec<DVec3>> = vars.iter().map(|v| v[first..first + n].to_vec()).collect();
            program.run(n, &part, &[], &mut room);
            mesh.colors.extend((0..n).map(|j| {
                let c = program.output(&room, 0, j);
                c.clamp(DVec3::ZERO, DVec3::ONE).as_vec3().to_array()
            }));
        }
    }
    mesh.positions = shapes[0].iter().map(|p| p.map(f64::from)).collect();
    let keys = shapes
        .into_iter()
        .enumerate()
        .map(|(f, s)| ((from + f as i64) * TICKS_PER_FRAME, s))
        .collect();
    let asset = MeshAsset::moving(
        mesh,
        Moves {
            keys,
            skins: Vec::new(),
        },
    );
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    Ok(())
}
