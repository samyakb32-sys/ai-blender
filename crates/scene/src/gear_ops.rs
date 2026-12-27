//! Gears: `mesh.gear` makes them, `gears.turn` turns one and all that run in it.

use super::super::{new_id, require, Changes, Ctx, MAX_FRAME};
use super::liquid_ops::frames;
use super::motion_ops::free;
use super::physics_ops::{frames_per_second, invalid, write_steps};
use super::{positive, OUT_OF_RANGE};
use crate::eval::Pose;
use crate::model::{Kind, MeshAsset, Scene};
use engine3d_geometry::expr::{compile, Setting, Var, BATCH};
use engine3d_geometry::extrude::onto;
use engine3d_geometry::gear::{between_spokes, circle, solid, Gear, Kind as Form, Teeth};
use engine3d_protocol::{self as p, ErrorInfo, TrackPath};
use glam::{DQuat, DVec3};
use std::collections::{BTreeMap, VecDeque};
use std::f64::consts::{PI, TAU};

fn within(cx: &Ctx, field: &str, v: f64, low: f64, high: f64, id: &str) -> Result<f64, ErrorInfo> {
    if (low..=high).contains(&v) {
        return Ok(v);
    }
    let m = format!("{field} must be {low} to {high}, got {v}");
    Err(invalid(cx, field, id, m))
}

pub fn mesh_gear(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshGear,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |f: &str, m: String| invalid(cx, f, &o.id, m);
    let form = match o.kind {
        None | Some(p::GearKind::Wheel) => Form::Wheel,
        Some(p::GearKind::Ring) => Form::Ring,
        Some(p::GearKind::Rack) => Form::Rack,
    };
    let least = match form {
        Form::Wheel => 6,
        Form::Ring => 12,
        Form::Rack => 2,
    };
    if !(least..=400).contains(&o.teeth) {
        let m = format!("teeth must be {least} to 400, got {}", o.teeth);
        return Err(bad("teeth", m));
    }
    let count = f64::from(o.teeth);
    let module = match (o.module, o.radius) {
        (Some(m), None) => positive(cx, "module", m, &o.id)?,
        (None, Some(r)) if form != Form::Rack => 2.0 * positive(cx, "radius", r, &o.id)? / count,
        (None, Some(_)) => return Err(bad("radius", "a rack is straight: give module".into())),
        _ => {
            let m = "give either `module` (metres of diameter for each tooth) or `radius`";
            return Err(bad("module", m.to_owned())
                .with_hint("Gears run in each other only with the same module: a wheel of 20 teeth and module 0.01 has a radius of 0.1."));
        }
    };
    let depth = positive(cx, "depth", o.depth.unwrap_or(module * 5.0), &o.id)?;
    let pressure = within(
        cx,
        "pressure_deg",
        o.pressure_deg.unwrap_or(20.0),
        14.0,
        30.0,
        &o.id,
    )?;
    let play = within(cx, "play", o.play.unwrap_or(0.06), 0.0, 0.5, &o.id)?;
    let helix = within(
        cx,
        "helix_deg",
        o.helix_deg.unwrap_or(0.0),
        -45.0,
        45.0,
        &o.id,
    )?;
    let bevel = within(
        cx,
        "bevel",
        o.bevel.unwrap_or(module * 0.08),
        0.0,
        module,
        &o.id,
    )?;
    let teeth = Teeth {
        count: o.teeth,
        module,
        pressure: pressure.to_radians(),
        play,
    };
    for (f, on) in [("bore", o.bore.is_some()), ("spokes", o.spokes.is_some())] {
        if on && form != Form::Wheel {
            return Err(bad(f, format!("{f} is for wheels")));
        }
    }
    if o.rim.is_some() && form == Form::Wheel && o.spokes.is_none() {
        return Err(bad("rim", "a wheel has a rim only with spokes".into()));
    }
    let rim = positive(cx, "rim", o.rim.unwrap_or(module * 2.0), &o.id)?;
    let axis = match o.axis {
        Some(p::Axis::X) => 0,
        Some(p::Axis::Y) => 1,
        _ => 2,
    };
    // Laying it down on x or y mirrors it.
    let hand = if axis == 2 { 1.0 } else { -1.0 };
    let slope = helix.to_radians().tan();
    let r = teeth.radius();
    let sides = |r: f64| ((r / module * 12.0).sqrt() * 12.0).clamp(24.0, 256.0) as u32;
    let (outer, holes, wind) = match form {
        Form::Rack => {
            if helix != 0.0 {
                return Err(bad("helix_deg", "racks have straight teeth".into()));
            }
            (teeth.rack(rim), Vec::new(), 0.0)
        }
        Form::Ring => {
            let out = r + 1.25 * module + rim;
            let n = sides(out).max(o.teeth.min(256));
            (circle(out, n), vec![teeth.opening()], slope / r)
        }
        Form::Wheel => {
            let root = r - 1.25 * module;
            let bore = o.bore.unwrap_or(root * 0.25);
            let bore = within(cx, "bore", bore, 0.0, root * 0.9, &o.id)?;
            let mut holes = Vec::new();
            if bore > 0.0 {
                holes.push(circle(bore, sides(bore)));
            }
            if let Some(n) = o.spokes.filter(|n| *n > 0) {
                if !(3..=24).contains(&n) {
                    return Err(bad("spokes", format!("spokes must be 3 to 24, got {n}")));
                }
                let hub = (bore * 1.9).max(root * 0.2);
                let wide = (TAU * hub / f64::from(n) * 0.5).min(root * 0.16);
                let edge = root - rim;
                if edge < hub * 1.25 {
                    let m = "there is no room for spokes between hub and rim";
                    return Err(bad("spokes", m.to_owned())
                        .with_hint("Use more teeth, a smaller bore or a smaller rim."));
                }
                holes.extend(between_spokes(n, hub, edge, wide));
            }
            (teeth.wheel(), holes, slope / r)
        }
    };
    if (wind * depth).abs() > PI {
        let m = "the teeth would wind round more than half the wheel";
        return Err(bad("helix_deg", m.to_owned()).with_hint("Use a smaller angle or depth."));
    }
    let mesh = onto(solid(outer, holes, depth, bevel, wind * hand * depth), axis);
    if mesh.faces.is_empty() {
        return Err(bad("bore", "the holes do not fit into this wheel".into()));
    }
    if !mesh.positions.iter().all(|q| super::super::in_range(q)) {
        return Err(bad("", OUT_OF_RANGE.to_owned()));
    }
    let mut asset = MeshAsset::new(mesh);
    asset.gear = Some(Gear {
        kind: form,
        teeth,
        depth,
        wind,
        axis,
    });
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    Ok(())
}

/// A gear in the scene. Its angles count round `axis`, from a line of its own.
struct Placed {
    id: String,
    gear: Gear,
    /// As large as it is in the world.
    module: f64,
    depth: f64,
    radius: f64,
    at: DVec3,
    /// Where its first tooth points, and a quarter turn on.
    first: DVec3,
    second: DVec3,
    axis: DVec3,
    /// What is turned to turn it: it, or the gear it is fixed to.
    rotor: String,
}

fn placed(scene: &Scene, pose: &Pose, id: &str) -> Option<Placed> {
    let gear = scene.meshes[scene.nodes[id].mesh.as_ref()?].gear?;
    let world = &pose.world[id];
    let [u, v] = gear.sides();
    let (u, v) = (world.transform_vector3(u), world.transform_vector3(v));
    let scale = u.length();
    let (first, second) = (u.try_normalize()?, v.try_normalize()?);
    let mut rotor = id.to_owned();
    let mut up = scene.nodes[id].parent.clone();
    while let Some(p) = up {
        let mesh = scene.nodes[&p].mesh.as_ref();
        if mesh.is_some_and(|m| scene.meshes[m].gear.is_some()) {
            rotor.clone_from(&p);
        }
        up = scene.nodes[&p].parent.clone();
    }
    let axis = first.cross(second);
    Some(Placed {
        id: id.to_owned(),
        gear,
        module: gear.teeth.module * scale,
        depth: gear.depth
            * world
                .transform_vector3(gear.sides()[0].cross(gear.sides()[1]))
                .length(),
        radius: gear.teeth.radius() * scale,
        at: world.w_axis.truncate(),
        first,
        second,
        axis: axis.try_normalize()?,
        rotor,
    })
}

/// How a gear turns: radians about its own axis (metres for a rack) for each radian of the
/// driver, and how far it is put right at the start so that teeth meet gaps.
#[derive(Debug, Clone, Copy)]
struct Goes {
    speed: f64,
    shift: f64,
}

/// How one gear drives another it touches.
enum Fit {
    Apart,
    /// Speed of the second for each of the first, and how far the second must turn on.
    Runs(Goes),
    /// Close, but not right.
    Off(String),
}

/// The nearest to zero of the values that are `every` apart.
fn nearest(v: f64, every: f64) -> f64 {
    v - (v / every).round() * every
}

fn fit(a: &Placed, b: &Placed, turned: f64) -> Fit {
    let (ka, kb) = (a.gear.kind, b.gear.kind);
    let along = a.axis.dot(b.axis);
    if along.abs() < 0.9995 || a.rotor == b.rotor {
        return Fit::Apart;
    }
    let sign = along.signum();
    let apart = b.at - a.at;
    let rise = apart.dot(a.axis);
    if rise.abs() >= (a.depth + b.depth) / 2.0 {
        return Fit::Apart;
    }
    let flat = apart - a.axis * rise;
    let m = a.module.max(b.module);
    let quarter = a.axis.cross(a.first);
    let angle = |v: DVec3| v.dot(quarter).atan2(v.dot(a.first));
    let same = (a.module - b.module).abs() < m * 0.01
        && (a.gear.teeth.pressure - b.gear.teeth.pressure).abs() < 1e-3;
    let unlike = || {
        let of = |g: &Placed| format!("{:.4}", g.module);
        let m = format!(
            "'{}' and '{}' touch but have different teeth (module {} and {}, pressure_deg {:.0} and {:.0}): they need the same",
            a.id, b.id, of(a), of(b),
            a.gear.teeth.pressure.to_degrees(), b.gear.teeth.pressure.to_degrees()
        );
        Fit::Off(m)
    };
    if ka == Form::Rack || kb == Form::Rack {
        let (rack, wheel) = if ka == Form::Rack { (a, b) } else { (b, a) };
        if wheel.gear.kind != Form::Wheel {
            return Fit::Apart;
        }
        let d = wheel.at - rack.at;
        let (x, y) = (d.dot(rack.first), d.dot(rack.second));
        let pitch = PI * rack.module;
        let long = f64::from(rack.gear.teeth.count) * pitch;
        let off = y - wheel.radius;
        if x < -pitch || x > long || off.abs() > 1.6 * m {
            return Fit::Apart;
        }
        if !same {
            return unlike();
        }
        if off.abs() > 0.2 * m {
            return Fit::Off(format!(
                "'{}' is {:.4} m from the row of teeth of '{}': put its middle {:.4} m from there",
                wheel.id, y, rack.id, wheel.radius
            ));
        }
        // The wheel's angle about the rack's axis from the line down to the rack.
        let round = rack.axis.dot(wheel.axis).signum();
        let down = -rack.second;
        let side = rack.axis.cross(down);
        let extra = if ka == Form::Wheel {
            turned * round
        } else {
            0.0
        };
        let tooth = wheel.first.dot(side).atan2(wheel.first.dot(down)) + extra;
        let slid = if ka == Form::Rack { turned } else { 0.0 };
        // `side` is the rack's own first way.
        let rate = wheel.radius * round;
        let gap = x + wheel.radius * tooth - pitch / 2.0 - slid;
        return if ka == Form::Wheel {
            Fit::Runs(Goes {
                speed: rate,
                shift: nearest(gap, pitch),
            })
        } else {
            Fit::Runs(Goes {
                speed: 1.0 / rate,
                shift: nearest(-gap, pitch) / rate,
            })
        };
    }
    let inside = ka == Form::Ring || kb == Form::Ring;
    if ka == kb && inside {
        return Fit::Apart;
    }
    let want = match (ka, kb) {
        (Form::Ring, _) => a.radius - b.radius,
        (_, Form::Ring) => b.radius - a.radius,
        _ => a.radius + b.radius,
    };
    let off = flat.length() - want;
    if want <= 0.0 || off.abs() > 1.6 * m {
        return Fit::Apart;
    }
    if !same {
        return unlike();
    }
    if off.abs() > 0.2 * m {
        return Fit::Off(format!(
            "'{}' and '{}' are {:.4} m apart: their teeth meet at {want:.4} m",
            a.id,
            b.id,
            flat.length()
        ));
    }
    // Teeth that wind must wind against each other, or the same way in a ring.
    let slope = |g: &Placed| g.gear.wind * g.gear.teeth.radius();
    let should = if inside { slope(a) } else { -slope(a) };
    if (should - slope(b)).abs() > 0.01 {
        return Fit::Off(format!(
            "the teeth of '{}' and '{}' wind the wrong way for each other: helix_deg must be {}",
            a.id,
            b.id,
            if inside {
                "the same"
            } else {
                "of opposite sign"
            }
        ));
    }
    let (na, nb) = (f64::from(a.gear.teeth.count), f64::from(b.gear.teeth.count));
    // Angles about the axis of `a`, in the middle plane of `b`.
    let scale = a.gear.teeth.radius() / a.radius;
    let ta = turned + a.gear.wind * scale * rise;
    let tb = angle(b.first - a.axis * b.first.dot(a.axis));
    let mut to = angle(flat);
    if inside && ka != Form::Ring {
        // The wheel sits off the ring's middle on the other side.
        to += PI;
    }
    let (goal, ratio) = if inside {
        (to + (ta - to) * na / nb, na / nb)
    } else {
        (to + PI - (ta - to) * na / nb - PI / nb, -na / nb)
    };
    Fit::Runs(Goes {
        speed: ratio * sign,
        shift: nearest(goal - tb, TAU / nb) * sign,
    })
}

pub fn gears_turn(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::GearsTurn,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    require(scene, cx, "id", &o.id, Kind::Node)?;
    let from = o.from.unwrap_or(0);
    if from.abs() > MAX_FRAME {
        return Err(invalid(cx, "from", &o.id, "is too far away"));
    }
    let to = o.to.unwrap_or(from.saturating_add(120));
    let shown = frames(cx, &o.id, from, to, 1)? as usize;
    let gears: Vec<&str> = scene
        .nodes_in_order()
        .into_iter()
        .filter(|id| {
            let mesh = scene.nodes[*id].mesh.as_ref();
            mesh.is_some_and(|m| scene.meshes[m].gear.is_some())
        })
        .collect();
    let pose = Pose::try_evaluate_nodes(scene, Some(from as f64), &gears).map_err(|mut e| {
        e.path = Some(format!("/ops/{}", cx.index));
        e.op_index = Some(cx.index);
        e
    })?;
    let all: Vec<Placed> = gears
        .iter()
        .filter_map(|id| placed(scene, &pose, id))
        .collect();
    let Some(driver) = all.iter().position(|g| g.id == o.id) else {
        let m = format!("'{}' has no teeth", o.id);
        return Err(invalid(cx, "id", &o.id, m)
            .with_hint("Name a node that shows a mesh made with mesh.gear."));
    };
    if all[driver].gear.kind == Form::Rack {
        let m = "a rack does not turn: name a wheel that runs on it";
        return Err(invalid(cx, "id", &o.id, m));
    }

    // From gear to gear.
    let mut goes: BTreeMap<usize, Goes> = BTreeMap::new();
    let mut todo = VecDeque::from([(
        driver,
        Goes {
            speed: 1.0,
            shift: 0.0,
        },
    )]);
    let mut off: Vec<String> = Vec::new();
    while let Some((k, how)) = todo.pop_front() {
        if goes.contains_key(&k) {
            continue;
        }
        goes.insert(k, how);
        let me = &all[k];
        for (j, other) in all.iter().enumerate() {
            let next = if j == k {
                continue;
            } else if other.rotor == me.rotor {
                // Fixed to each other: they turn as one, if about the same line.
                let along = me.axis.dot(other.axis);
                let d = other.at - me.at;
                let beside = (d - me.axis * d.dot(me.axis)).length();
                if along.abs() < 0.9995 || beside > me.module * 0.2 {
                    let m = format!(
                        "'{}' is fixed to '{}' but not on the same axle",
                        other.id, me.id
                    );
                    if !off.contains(&m) {
                        off.push(m);
                    }
                    continue;
                }
                let s = along.signum();
                Goes {
                    speed: how.speed * s,
                    shift: how.shift * s,
                }
            } else {
                match fit(me, other, how.shift) {
                    Fit::Apart => continue,
                    Fit::Off(m) => {
                        if !goes.contains_key(&j) {
                            off.push(m);
                        }
                        continue;
                    }
                    Fit::Runs(g) => Goes {
                        speed: g.speed * how.speed,
                        shift: g.shift,
                    },
                }
            };
            let Some(old) = goes.get(&j) else {
                todo.push_back((j, next));
                continue;
            };
            if (old.speed - next.speed).abs() > 1e-6 * old.speed.abs().max(1.0) {
                let m = format!(
                    "the gears are locked: '{}' would have to turn two ways at once, as '{}' and another gear drive it",
                    other.id, me.id
                );
                return Err(invalid(cx, "id", &other.id, m)
                    .with_hint("A closed ring of wheels turns only with an even number of them; wheels fixed to each other need the same ratio both ways."));
            }
            let pitch = match other.gear.kind {
                Form::Rack => PI * other.module,
                _ => TAU / f64::from(other.gear.teeth.count),
            };
            let late = nearest(old.shift - next.shift, pitch) / pitch;
            if late.abs() > 0.08 {
                let m = format!(
                    "the teeth of '{}' and '{}' do not meet right ({:.0} % of a tooth off) because both are driven already: move one a little round the other",
                    me.id, other.id, late.abs() * 100.0
                );
                off.push(m);
            }
        }
    }
    // Said once for each pair.
    let mut said = std::collections::BTreeSet::new();
    for m in off {
        if said.insert(m.clone()) {
            ch.warnings.push(format!("gears.turn: {m}"));
        }
    }
    if goes.len() == 1 && all.len() > 1 && said.is_empty() {
        let me = &all[driver];
        ch.warnings.push(format!(
            "gears.turn: no other gear runs in '{}' (radius {:.4} m): two wheels meet where their middles are both radii apart, with parallel axes",
            me.id, me.radius
        ));
    }

    // How far the driver has turned, in degrees.
    let fps = frames_per_second(scene);
    let turns = turning(cx, o, shown, from, fps)?;
    for (k, how) in goes.iter().filter(|g| all[*g.0].gear.kind == Form::Rack) {
        let rack = &all[*k];
        let pitch = PI * rack.module;
        let long = f64::from(rack.gear.teeth.count) * pitch;
        for j in goes.keys() {
            if !matches!(fit(rack, &all[*j], 0.0), Fit::Runs(_)) {
                continue;
            }
            let x = (all[*j].at - rack.at).dot(rack.first) + pitch / 2.0;
            let left = |t: &f64| {
                let x = x - how.shift - how.speed * t.to_radians();
                x < -0.1 * pitch || x > long + 0.1 * pitch
            };
            if let Some(at) = turns.iter().step_by(16).position(left) {
                ch.warnings.push(format!(
                    "gears.turn: the row of teeth of '{}' ends: '{}' has run off it at frame {}. More teeth, a shorter time, or to and fro with turn: \"90*sin(t*2)\"",
                    rack.id, all[*j].id, from + at as i64
                ));
            }
        }
    }
    let mut done = std::collections::BTreeSet::new();
    let plan: Vec<(String, bool, DVec3, Goes)> = goes
        .iter()
        .filter(|(k, _)| done.insert(all[**k].rotor.clone()))
        .map(|(k, how)| {
            let g = &all[*k];
            let rack = g.gear.kind == Form::Rack;
            (
                g.rotor.clone(),
                rack,
                if rack { g.first } else { g.axis },
                *how,
            )
        })
        .collect();
    for (id, rack, way, how) in plan {
        free(scene, cx, "id", &id)?;
        let node = &scene.nodes[&id];
        let own = &pose.local[&id];
        let up = node.parent.as_ref().map(|q| pose.world[q]);
        let way = up.map_or(way, |m| m.inverse().transform_vector3(way));
        let grid = 16;
        if rack {
            let start = DVec3::from_array(own.translation);
            let places: Vec<Vec<f64>> = turns
                .iter()
                .step_by(grid)
                .map(|t| start + way * (how.shift + how.speed * t.to_radians()))
                .map(|p| p.to_array().to_vec())
                .collect();
            write_steps(scene, &id, TrackPath::Translation, (from, 1), &places, 1e-6);
        } else {
            let Some(way) = way.try_normalize() else {
                continue;
            };
            let start = DQuat::from_array(own.rotation);
            let angles: Vec<f64> = turns
                .iter()
                .map(|t| how.shift + how.speed * t.to_radians())
                .collect();
            let most = angles.windows(2).map(|w| (w[1] - w[0]).abs());
            let most = most.fold(0.0, f64::max).to_degrees() * grid as f64;
            if most > 170.0 * grid as f64 {
                ch.warnings.push(format!(
                    "gears.turn: '{id}' turns {most:.0} degrees in a frame, too fast to be shown"
                ));
            }
            let mut keep = 1;
            while keep < grid && most / keep as f64 > 90.0 {
                keep *= 2;
            }
            let mut last = start;
            let values: Vec<Vec<f64>> = angles
                .iter()
                .step_by(grid / keep)
                .map(|a| {
                    let q = (DQuat::from_axis_angle(way, *a) * start).normalize();
                    last = if last.dot(q) < 0.0 { -q } else { q };
                    last.to_array().to_vec()
                })
                .collect();
            write_steps(scene, &id, TrackPath::Rotation, (from, keep), &values, 1e-7);
        }
        ch.update(&id);
    }
    Ok(())
}

/// Degrees of the driver at sixteen moments of every frame.
fn turning(
    cx: &Ctx,
    o: &p::GearsTurn,
    shown: usize,
    from: i64,
    fps: f64,
) -> Result<Vec<f64>, ErrorInfo> {
    let n = shown * 16 + 1;
    let time = |k: usize| k as f64 / 16.0 / fps;
    let formula = match (o.rpm, &o.turn) {
        (Some(v), None) => {
            if v.is_nan() || v.abs() > 1e6 {
                return Err(invalid(cx, "rpm", &o.id, OUT_OF_RANGE));
            }
            return Ok((0..n).map(|k| v * 6.0 * time(k)).collect());
        }
        (None, Some(f)) => f.text(),
        _ => {
            let m = "give either `rpm` (turns a minute) or `turn` (degrees, as a formula of t)";
            return Err(invalid(cx, "rpm", &o.id, m));
        }
    };
    let var = |name| Var {
        name,
        wide: false,
        wind: [DVec3::ZERO; 2],
    };
    let setting = Setting {
        lets: &BTreeMap::new(),
        vars: &[var("t"), var("f")],
        seed: 0,
        reach: None,
    };
    let program = compile(&setting, &[("turn", &formula, false)])
        .map_err(|f| invalid(cx, "turn", &o.id, f.message))?;
    let mut out = Vec::with_capacity(n);
    let mut room = Vec::new();
    for first in (0..n).step_by(BATCH) {
        let some = first..(first + BATCH).min(n);
        let count = some.len();
        let t = some.clone().map(|k| DVec3::splat(time(k))).collect();
        let f = some.map(|k| DVec3::splat(from as f64 + k as f64 / 16.0));
        program.run(count, &[t, f.collect()], &[], &mut room);
        out.extend((0..count).map(|k| program.output(&room, 0, k).x));
    }
    if !super::super::in_range(&out) {
        return Err(invalid(cx, "turn", &o.id, OUT_OF_RANGE));
    }
    Ok(out)
}
