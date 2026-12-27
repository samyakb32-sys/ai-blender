//! Smoke, fire, clouds and fog.

use super::super::{finite3, new_id, unknown, Changes, Ctx};
use super::liquid_ops::{blocks, detail, frames};
use super::physics_ops::{
    floor, frames_per_second, in_the_way, invalid, poses, ranged, subtree, vector, Around,
};
use super::positive;
use crate::model::{Kind, Scene, Volume, VolumeFrame};
use engine3d_geometry::expr::{compile, Program, Setting, Var, BATCH};
use engine3d_geometry::{par, Aabb};
use engine3d_physics::smoke::{Shape, Simulation, Smoke, Source};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const MAX_CELLS: usize = 6_000_000;
/// Cells times frames.
const MAX_WORK: f64 = 2.5e8;
/// Cells kept over all frames.
const MAX_KEPT: usize = 400_000_000;
/// Cells at the sides over which everything fades out.
const EDGE: f32 = 5.0;

const VARS: [Var; 2] = {
    const fn var(name: &'static str) -> Var<'static> {
        Var {
            name,
            wide: true,
            wind: [DVec3::ZERO; 2],
        }
    }
    [var("p"), var("u")]
};

fn program(
    cx: &Ctx,
    id: &str,
    seed: Option<u32>,
    asked: &[(&str, String, bool)],
) -> Result<Program, ErrorInfo> {
    let lets = BTreeMap::new();
    let setting = Setting {
        lets: &lets,
        vars: &VARS,
        seed: seed.unwrap_or(0).into(),
        reach: None,
    };
    let asked: Vec<_> = asked.iter().map(|(n, f, w)| (*n, f.as_str(), *w)).collect();
    compile(&setting, &asked).map_err(|f| invalid(cx, &f.place, id, f.message))
}

/// A colour that is the same everywhere.
fn color(
    cx: &Ctx,
    id: &str,
    field: &str,
    c: &Option<p::Formula>,
) -> Result<Option<[f64; 3]>, ErrorInfo> {
    let Some(c) = c else { return Ok(None) };
    let fixed = program(cx, id, None, &[(field, c.text(), true)])?.constant(0);
    match fixed.filter(|c| c.cmpge(DVec3::ZERO).all() && c.cmple(DVec3::ONE).all()) {
        Some(c) => Ok(Some(c.to_array())),
        None => {
            let m = "must be one colour, each part 0 to 1";
            Err(invalid(cx, field, id, m).with_hint("e.g. [0.5,0.5,0.5] or \"#808080\"."))
        }
    }
}

/// The part of the fields that is not empty, in a byte per cell.
fn pack(frame: i64, n: [usize; 3], smoke: &[f32], fire: &[f32]) -> VolumeFrame {
    let top = |v: &[f32]| v.iter().fold(0.0f32, |m, v| m.max(*v));
    let top = [top(smoke), top(fire)];
    // What shows as at least one level.
    let level = |v: f32, top: f32| {
        if top > 1e-4 {
            ((v.max(0.0) / top).sqrt() * 255.0).round() as u8
        } else {
            0
        }
    };
    let (mut lo, mut hi) = (n, [0; 3]);
    for (i, (s, f)) in smoke.iter().zip(fire).enumerate() {
        if level(*s, top[0]) > 1 || level(*f, top[1]) > 1 {
            let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
            for a in 0..3 {
                lo[a] = lo[a].min(c[a]);
                hi[a] = hi[a].max(c[a] + 1);
            }
        }
    }
    let empty = hi[0] == 0;
    let lo = if empty { [0; 3] } else { lo };
    let size = [0, 1, 2].map(|a| hi[a] - lo[a]);
    let cut = |v: &[f32], top: f32| {
        let mut out = Vec::with_capacity(size[0] * size[1] * size[2]);
        for z in lo[2]..hi[2] {
            for y in lo[1]..hi[1] {
                let row = n[0] * (y + n[1] * z);
                out.extend(v[row + lo[0]..row + hi[0]].iter().map(|v| level(*v, top)));
            }
        }
        out
    };
    VolumeFrame {
        frame,
        lo: lo.map(|v| v as u32),
        n: size.map(|v| v as u32),
        smoke: cut(smoke, top[0]),
        fire: if top[1] > 1e-4 {
            cut(fire, top[1])
        } else {
            Vec::new()
        },
        top,
    }
}

pub fn smoke(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::VolumeSmoke,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    if o.sources.is_empty() || o.sources.len() > 64 {
        let m = format!("must name 1 to 64 sources, got {}", o.sources.len());
        return Err(
            bad("sources", m).with_hint("sources:[{\"at\":[0,0.1,0],\"radius\":0.2,\"fire\":1}].")
        );
    }
    let fps = frames_per_second(scene);
    let from = o.from.unwrap_or(0);
    let to = o.to.unwrap_or(from.saturating_add(90));
    let count = frames(cx, &o.id, from, to, 0)?;
    let detail = detail(cx, &o.id, o.detail, 16)?;
    let or = |field: &str, v: Option<f64>, or: f64, most: f64| {
        ranged(cx, field, v.unwrap_or(or), most, &o.id)
    };
    let rise = or("rise", o.rise, 1.0, 10.0)?;
    let swirl = or("swirl", o.swirl, 0.3, 1.0)?;
    let burn = or("burn", o.burn, 0.5, 10.0)?.max(0.05);
    let brightness = or("brightness", o.brightness, 1.0, 1000.0)?;
    let going = o.sources.iter().any(|s| s.from.is_none());
    let lead = or("lead_in", o.lead_in, if going { 2.0 } else { 0.0 }, 20.0)?;
    let lead = (lead * fps).round();
    let fade = match o.fade {
        Some(f) => Some(positive(cx, "fade", f, &o.id)?),
        None => None,
    };
    let wind = vector(cx, "wind", o.wind.unwrap_or([0.0; 3]), 100.0)?;
    let tint = color(cx, &o.id, "color", &o.color)?.unwrap_or([0.6; 3]);
    let fire_color = color(cx, &o.id, "fire_color", &o.fire_color)?;

    // What is in the way and what smokes, where it is at every frame.
    let moved = BTreeSet::new();
    let around = Around {
        field: "solids",
        only: o.solids.as_deref(),
        moved: &moved,
        friction: 0.0,
        bounce: 0.0,
    };
    let in_way = in_the_way(scene, cx, &around, ch)?;
    let mut all = in_way.clone();
    let mut lit: Vec<Vec<String>> = Vec::new();
    for (i, s) in o.sources.iter().enumerate() {
        let mut own = Vec::new();
        if let Some(node) = &s.node {
            let field = format!("sources/{i}/node");
            if !scene.nodes.contains_key(node) {
                return Err(unknown(scene, cx, &field, node, Kind::Node));
            }
            for n in subtree(scene, node) {
                if scene.nodes[&n].mesh.is_some() {
                    if !all.contains(&n) {
                        all.push(n.clone());
                    }
                    own.push(n);
                }
            }
            if own.is_empty() {
                let m = format!("node '{node}' has no mesh to smoke");
                return Err(invalid(cx, &field, &o.id, m));
            }
        }
        lit.push(own);
    }
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let poses = poses(scene, cx, (count > 0).then_some((from, to)), &ids)?;
    let things = blocks(scene, cx, &o.id, &all, &poses)?;

    let mut bounds = Aabb::EMPTY;
    // The largest that burns, and that smokes.
    let mut wide = [0.0f64; 2];
    let mut sources = Vec::new();
    for (i, s) in o.sources.iter().enumerate() {
        let path = |k: &str| format!("sources/{i}/{k}");
        let fire = ranged(cx, &path("fire"), s.fire.unwrap_or(0.0), 4.0, &o.id)?;
        let thin = if fire > 0.0 { 0.15 } else { 1.0 };
        let smoke = ranged(cx, &path("smoke"), s.smoke.unwrap_or(thin), 4.0, &o.id)?;
        let velocity = vector(cx, &path("velocity"), s.velocity.unwrap_or([0.0; 3]), 500.0)?;
        let start = s.from.map_or(-1e9, |f| f.saturating_sub(from) as f64);
        let stop = s.to.map_or(1e9, |f| f.saturating_sub(from) as f64);
        if stop <= start {
            return Err(bad(&path("to"), "must be after its from".to_owned()));
        }
        let shapes: Vec<(Shape, Aabb)> = match (&s.node, s.at, s.radius, s.size) {
            (Some(_), None, None, None) => things
                .iter()
                .filter(|b| lit[i].contains(&b.id))
                .map(|b| (Shape::Skin(b.solid.clone()), b.bounds))
                .collect(),
            (None, Some(at), radius, None) => {
                let at = DVec3::from_array(finite3(cx, &path("at"), at)?);
                let Some(r) = radius else {
                    return Err(bad(
                        &path("radius"),
                        "at needs a radius or a size".to_owned(),
                    ));
                };
                let r = positive(cx, &path("radius"), r, &o.id)?;
                let mut b = Aabb::EMPTY;
                b.include(at - r);
                b.include(at + r);
                vec![(Shape::Ball(at, r), b)]
            }
            (None, Some(at), None, Some(size)) => {
                let at = DVec3::from_array(finite3(cx, &path("at"), at)?);
                let size = DVec3::from_array(finite3(cx, &path("size"), size)?);
                if !size.cmpgt(DVec3::splat(1e-6)).all() {
                    return Err(bad(&path("size"), "must be above 0".to_owned()));
                }
                let mut b = Aabb::EMPTY;
                b.include(at - size / 2.0);
                b.include(at + size / 2.0);
                vec![(Shape::Box(b.min, b.max), b)]
            }
            _ => {
                let m = "name node, or at with radius or size".to_owned();
                return Err(bad(&format!("sources/{i}"), m));
            }
        };
        for (shape, b) in shapes {
            bounds = bounds.union(&b);
            let size = b.max - b.min;
            for (w, on) in wide.iter_mut().zip([fire > 0.0, smoke > 0.0]) {
                if on {
                    *w = w.max((size.x + size.z) / 2.0).max(size.min_element());
                }
            }
            sources.push(Source {
                shape,
                fire,
                smoke,
                velocity,
                frames: [start, stop],
            });
        }
    }
    if bounds.is_empty() || !(bounds.min.is_finite() && bounds.max.is_finite()) {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            "sources",
            super::super::OUT_OF_RANGE,
        ));
    }
    let lowest = things
        .iter()
        .map(|s| s.bounds.min.y)
        .fold(bounds.min.y, f64::min);
    let floor = floor(cx, o.floor, lowest)?;
    let (mut min, max) = match o.within {
        Some(r) => {
            let min = DVec3::from_array(finite3(cx, "within/min", r.min)?);
            let max = DVec3::from_array(finite3(cx, "within/max", r.max)?);
            if !(max - min).cmpgt(DVec3::splat(1e-6)).all() {
                let m = "max must be above min on every axis".to_owned();
                return Err(bad("within", m));
            }
            (min, max)
        }
        None => {
            let w = wide[0].max(wide[1]).max(1e-3);
            // About as fast as a cloud this wide goes up.
            let speed = (2.0 * 9.81 * w).sqrt() * rise.max(0.05).sqrt();
            let high = if wide[1] > 0.0 && o.sources.iter().any(|s| s.fire.is_none()) {
                w * 6.0
            } else {
                w * 1.5 + speed * burn * 1.6
            };
            let high = if rise > 0.0 { high } else { w * 1.5 };
            let mut b = bounds;
            b.min -= DVec3::new(w, w * 0.4, w);
            b.max += DVec3::new(w, high, w);
            let away = wind * (high / speed).min(6.0);
            b.include(b.min + away.min(DVec3::ZERO));
            b.include(b.max + away.max(DVec3::ZERO));
            for s in &sources {
                let to = s.velocity * 0.7;
                b.include(bounds.min + to);
                b.include(bounds.max + to);
            }
            (b.min, b.max)
        }
    };
    let cell = (max - min).max_element() / f64::from(detail);
    if let Some(y) = floor.filter(|y| *y > min.y - cell && *y < max.y) {
        min.y = min.y.max(y) - cell;
    }
    let extent = (max - min).max_element();
    if !(1e-3..=1e6).contains(&extent) {
        let m = "the space must measure 1 mm to 1000 km".to_owned();
        return Err(bad("within", m));
    }
    let world = Smoke {
        min,
        max,
        cell,
        sources,
        solids: things
            .into_iter()
            .filter(|b| in_way.contains(&b.id))
            .map(|b| b.solid)
            .collect(),
        floor,
        gravity: DVec3::NEG_Y * 9.81,
        wind,
        rise,
        swirl,
        burn,
        fade,
        seed: o.seed.unwrap_or(0),
        lead,
        frames_per_second: fps,
    };
    let size = |v: DVec3| format!("[{:.3}, {:.3}, {:.3}]", v.x, v.y, v.z);
    let space = format!("{} to {}", size(min), size(max));
    let n = Simulation::cells(&world);
    let cells: usize = n.iter().product();
    let work = cells as f64 * (count as f64 + lead);
    if cells > MAX_CELLS || work > MAX_WORK {
        let m = format!(
            "too much for one simulation: {} frames of {cells} cells over {space}",
            count as f64 + lead
        );
        return Err(bad("detail", m)
            .with_hint("Lower detail or lead_in, use fewer frames, or name a smaller within."));
    }

    // It fades out at the sides, but not at the floor.
    let bottom = floor.is_some_and(|y| y > min.y);
    let fades: Vec<f32> = (0..cells)
        .map(|i| {
            let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
            (0..3).fold(1.0f32, |f, a| {
                let low = if a == 1 && bottom { n[1] } else { c[a] };
                f.min((low.min(n[a] - 1 - c[a]) as f32 / EDGE).min(1.0))
            })
        })
        .collect();
    let mut sim = Simulation::new(&world);
    for _ in 0..lead as i64 {
        sim.frame();
    }
    let mut kept = Vec::new();
    let mut held = 0;
    for f in 0..=count {
        if f > 0 {
            sim.frame();
        }
        let (soot, flame) = sim.fields();
        let faded = |v: &[f32]| -> Vec<f32> { v.iter().zip(&fades).map(|(v, f)| v * f).collect() };
        let frame = pack(from + f, n, &faded(soot), &faded(flame));
        held += frame.smoke.len() + frame.fire.len();
        if held > MAX_KEPT {
            let m = format!("over {MAX_KEPT} cells to keep by frame {}", from + f);
            return Err(bad("to", m).with_hint("Lower detail, or use fewer frames."));
        }
        kept.push(frame);
    }
    if kept.iter().all(|f| f.n[0] == 0) {
        let m = format!("nothing shows from frame {from} to {to} in the space worked out, {space}");
        return Err(bad("sources", m)
            .with_hint("Check that they are clear of solid things, and their frames."));
    }
    let volume = Volume {
        min: min.to_array(),
        cell,
        n: n.map(|n| n as u32),
        density: match o.density {
            Some(d) => positive(cx, "density", d, &o.id)?,
            None => 6.0 / wide[1].max(cell),
        },
        glow: if wide[0] > 0.0 {
            brightness * 7.0 / wide[0].max(cell)
        } else {
            0.0
        },
        color: tint,
        fire_color,
        light: o.light != Some(false),
        frames: kept,
        hash: String::new(),
    };
    scene
        .volumes
        .insert(o.id.clone(), Arc::new(volume.sealed()));
    ch.create(&o.id);
    Ok(())
}

pub fn create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::VolumeCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    let at = DVec3::from_array(finite3(cx, "at", o.at)?);
    let size = DVec3::from_array(finite3(cx, "size", o.size)?);
    if !(size.min_element() > 1e-6 && size.max_element() <= 1e6) {
        let m = "every side must be more than 0 and at most 1000 km".to_owned();
        return Err(bad("size", m));
    }
    let detail = detail(cx, &o.id, o.detail, 8)?;
    let tint = color(cx, &o.id, "color", &o.color)?.unwrap_or([1.0; 3]);
    let fire_color = color(cx, &o.id, "fire_color", &o.fire_color)?;
    let fire = o.fire.as_ref().map_or("0".to_owned(), p::Formula::text);
    let asked = [("density", o.density.text(), false), ("fire", fire, false)];
    let program = program(cx, &o.id, o.seed, &asked)?;
    let cell = size.max_element() / f64::from(detail);
    let n = (size / cell)
        .to_array()
        .map(|v| (v.round() as usize).max(1));
    let min = at - DVec3::new(n[0] as f64, n[1] as f64, n[2] as f64) * cell * 0.5;
    let cells: usize = n.iter().product();
    let parts = par::map(cells.div_ceil(BATCH), |k| {
        let from = k * BATCH;
        let to = (from + BATCH).min(cells);
        let place = |i: usize| {
            let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
            let c = DVec3::new(c[0] as f64, c[1] as f64, c[2] as f64) + 0.5;
            min + c * cell - at
        };
        let p: Vec<DVec3> = (from..to).map(place).collect();
        let u = p.iter().map(|p| *p / (size * 0.5)).collect();
        let mut room = Vec::new();
        program.run(to - from, &[p, u], &[], &mut room);
        let get = |out: usize| -> Vec<f32> {
            (0..to - from)
                .map(|i| program.output(&room, out, i).x.clamp(0.0, 1e6) as f32)
                .collect()
        };
        (get(0), get(1))
    });
    let thick: Vec<f32> = parts.iter().flat_map(|p| p.0.iter().copied()).collect();
    let fire: Vec<f32> = parts.iter().flat_map(|p| p.1.iter().copied()).collect();
    let frame = pack(0, n, &thick, &fire);
    if frame.n[0] == 0 {
        let m = "is 0 everywhere in the box".to_owned();
        return Err(bad("density", m)
            .with_hint("e.g. \"smoothstep(0.1, 0.5, noise(p * 3, 6) + 0.6 - length(u)) * 30\"."));
    }
    let volume = Volume {
        min: min.to_array(),
        cell,
        n: n.map(|n| n as u32),
        density: 1.0,
        glow: 1.0,
        color: tint,
        fire_color,
        light: o.light != Some(false),
        frames: vec![frame],
        hash: String::new(),
    };
    scene
        .volumes
        .insert(o.id.clone(), Arc::new(volume.sealed()));
    ch.create(&o.id);
    Ok(())
}

pub fn delete(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::VolumeDelete,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    if scene.volumes.remove(&o.id).is_none() {
        return Err(unknown(scene, cx, "id", &o.id, Kind::Volume));
    }
    ch.delete(&o.id);
    Ok(())
}
