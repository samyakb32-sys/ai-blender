//! `motion.formula`: things moved, turned, faded and lit by formulas, also of what others do.
//! What Blender does with drivers.

use super::super::in_range;
use super::super::{meant, quat_from_euler_deg, require, suggest, Changes, Ctx, MAX_FRAME};
use super::liquid_ops::frames;
use super::physics_ops::{frames_per_second, invalid, way, write_steps};
use super::OUT_OF_RANGE;
use crate::eval::Pose;
use crate::model::{Kind, Material, Scene, Track, TICKS_PER_FRAME};
use crate::values::Field;
use engine3d_geometry::expr::{compile, Program, Setting, Var, BATCH};
use engine3d_protocol::{self as p, ErrorInfo, Interpolation, TrackPath};
use glam::{DMat3, DQuat, DVec3};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Things times moments.
const MAX_WORK: usize = 4_000_000;
/// Most keys within a frame, for what spins fast.
const FINEST: usize = 16;

/// What a formula sets.
#[derive(Debug, Clone, PartialEq)]
enum Sets {
    At,
    Turn,
    Toward,
    Scale,
    Opacity,
    Weight(String),
    Value(Field),
}

/// A node others look at, over time.
struct Seen {
    /// Where it is in the world.
    at: Vec<DVec3>,
    /// Degrees it has turned about its own axes since the start.
    turn: Vec<DVec3>,
    /// Metres it has gone; backwards counts down.
    gone: Vec<f64>,
}

/// The short way from one turn to the next, in degrees about the axes of the first.
fn turned(from: DQuat, to: DQuat) -> DVec3 {
    let q = from.inverse() * to;
    let q = if q.w < 0.0 { -q } else { q };
    let (axis, angle) = q.normalize().to_axis_angle();
    axis * angle.to_degrees()
}

/// All moments of a motion, `grid` to a frame.
struct Times {
    from: i64,
    shown: usize,
    grid: usize,
}

impl Times {
    fn count(&self) -> usize {
        self.shown * self.grid + 1
    }

    fn frame(&self, k: usize) -> f64 {
        self.from as f64 + k as f64 / self.grid as f64
    }
}

fn pose(scene: &Scene, cx: &Ctx, frame: f64, ids: &[&str]) -> Result<Pose, ErrorInfo> {
    Pose::try_evaluate_nodes(scene, Some(frame), ids).map_err(|mut e| {
        e.path = Some(format!("/ops/{}", cx.index));
        e.op_index = Some(cx.index);
        e
    })
}

fn look(poses: &[Pose], id: &str) -> Seen {
    let mut out = Seen {
        at: Vec::with_capacity(poses.len()),
        turn: Vec::with_capacity(poses.len()),
        gone: Vec::with_capacity(poses.len()),
    };
    let (mut turn, mut gone) = (DVec3::ZERO, 0.0);
    for (k, p) in poses.iter().enumerate() {
        let at = p.world[id].w_axis.truncate();
        if k > 0 {
            let last = &poses[k - 1];
            let q = |p: &Pose| DQuat::from_array(p.local[id].rotation);
            turn += turned(q(last), q(p));
            let step = at - out.at[k - 1];
            let ahead = last.world[id].z_axis.truncate().normalize_or_zero();
            let back = step.dot(ahead) < -0.5 * step.length();
            gone += if back { -step.length() } else { step.length() };
        }
        out.at.push(at);
        out.turn.push(turn);
        out.gone.push(gone);
    }
    out
}

/// Names a formula may not give to what it looks at.
const TAKEN: [&str; 6] = ["t", "f", "i", "count", "start", "pi"];

fn is_name(n: &str) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(|c| c.is_ascii_alphabetic())
        && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && n.len() <= 40
}

/// The formulas in the order they are run, and where in the request each stands.
fn wanted(
    scene: &Scene,
    cx: &Ctx,
    o: &p::MotionFormula,
    ids: &[String],
    kind: Kind,
) -> Result<Vec<(Sets, String, String)>, ErrorInfo> {
    let first = ids[0].as_str();
    let bad = |f: &str, m: String| invalid(cx, f, first, m);
    let mut out = Vec::new();
    let parts = [
        ("at", &o.at, Sets::At),
        ("toward", &o.toward, Sets::Toward),
        ("turn", &o.turn, Sets::Turn),
        ("scale", &o.scale, Sets::Scale),
        ("opacity", &o.opacity, Sets::Opacity),
    ];
    for (name, formula, sets) in parts {
        if let Some(f) = formula {
            if kind != Kind::Node {
                let m = format!("'{first}' is a {}: {name} is for nodes", kind.name());
                return Err(bad(name, m).with_hint(
                    "Use `values`, e.g. \"values\":{\"lumens\":\"400+300*sin(t*9)\"}.",
                ));
            }
            out.push((sets, name.to_owned(), f.text()));
        }
    }
    for (name, f) in &o.weights {
        let at = format!("weights/{name}");
        for id in ids {
            let mesh = scene.nodes.get(id).and_then(|n| n.mesh.as_ref());
            let shapes = mesh.and_then(|m| scene.meshes[m].shapes.as_ref());
            if !shapes.is_some_and(|s| s.contains_key(name)) {
                let mut e = invalid(cx, &at, id, format!("'{id}' has no shape named '{name}'"))
                    .with_hint("Shapes are made with mesh.shapes.");
                if let Some(s) = shapes {
                    e.candidates = suggest(name, s.keys().map(String::as_str));
                }
                return Err(e);
            }
        }
        out.push((Sets::Weight(name.clone()), at, f.text()));
    }
    for (name, f) in &o.values {
        let at = format!("values/{name}");
        for id in ids {
            let fields = match scene.lights.get(id) {
                Some(l) => l.fields(),
                None if kind == Kind::Material => Material::fields(),
                None => {
                    let m = format!("'{id}' is a node: `values` are those of lights and materials");
                    return Err(bad(&at, m)
                        .with_hint("Name the light, or the material the node wears, in `id`."));
                }
            };
            let Some(field) = fields.iter().find(|f| f.name == name) else {
                let known: Vec<&str> = fields.iter().map(|f| f.name).collect();
                let m = format!("'{id}' has no '{name}' that can change");
                let mut e =
                    invalid(cx, &at, id, m).with_hint(format!("It has {}.", known.join(", ")));
                e.candidates = suggest(name, known);
                return Err(e);
            };
            if *id == ids[0] {
                out.push((Sets::Value(*field), at.clone(), f.text()));
            }
        }
    }
    if out.is_empty() {
        let m = match kind {
            Kind::Node => "say what the formulas set: at, turn, toward, scale, opacity or weights",
            _ => "say what the formulas set, in `values`",
        };
        return Err(bad("", m.to_owned()).with_hint(
            "e.g. {\"op\":\"motion.formula\",\"id\":\"wheel\",\"see\":{\"car\":\"car\"},\"turn\":\"vec3(deg(car_gone/0.35), 0, 0)\",\"to\":90}",
        ));
    }
    Ok(out)
}

/// The things named, all of one kind.
fn things(scene: &Scene, cx: &Ctx, names: &p::Names) -> Result<(Vec<String>, Kind), ErrorInfo> {
    let (list, many) = match names {
        p::Names::One(n) => (std::slice::from_ref(n), false),
        p::Names::Many(l) => (&l[..], true),
    };
    let mut ids: Vec<String> = Vec::new();
    for (i, n) in list.iter().enumerate() {
        let field = if many { format!("id/{i}") } else { "id".into() };
        if scene.lights.contains_key(n) || scene.materials.contains_key(n) {
            ids.push(n.clone());
            continue;
        }
        let some = meant(scene, n);
        if some.is_empty() {
            let m = format!("no node starts with '{}'", n.trim_end_matches('*'));
            return Err(invalid(cx, &field, n, m));
        }
        for id in some {
            require(scene, cx, &field, &id, Kind::Node)?;
            ids.push(id);
        }
    }
    let mut had = std::collections::BTreeSet::new();
    ids.retain(|id| had.insert(id.clone()));
    let Some(first) = ids.first() else {
        return Err(invalid(
            cx,
            "id",
            "",
            "name at least one node, light or material",
        ));
    };
    let kind = scene.kind_of(first).unwrap_or(Kind::Node);
    if let Some(other) = ids.iter().find(|id| scene.kind_of(id) != Some(kind)) {
        let m = format!("'{first}' and '{other}' are not of one kind: give each kind its own op");
        return Err(invalid(cx, "id", other, m));
    }
    Ok((ids, kind))
}

/// Nodes whose place a constraint decides cannot be moved by keys.
pub(super) fn free(scene: &Scene, cx: &Ctx, field: &str, id: &str) -> Result<(), ErrorInfo> {
    let mut rules = scene.constraints.iter();
    match rules.find(|(_, k)| k.on_node() && k.followers().contains(&id)) {
        None => Ok(()),
        Some((k, _)) => {
            let m = format!("node '{id}' is placed by the constraint '{k}'");
            let hint = format!("Delete it first: {{\"op\":\"constraint.delete\",\"id\":\"{k}\"}}.");
            Err(invalid(cx, field, id, m).with_hint(hint))
        }
    }
}

/// The turn that brings the side of a thing towards a place, its own up as far up as it goes.
fn aimed(way: DVec3, side: DVec3) -> Option<DQuat> {
    let z = way.try_normalize()?;
    let up = if z.y.abs() > 0.9999 {
        DVec3::Z
    } else {
        DVec3::Y
    };
    let x = up.cross(z).normalize();
    let to = DMat3::from_cols(x, z.cross(x), z);
    let up = if side.y.abs() > 0.5 {
        DVec3::Z
    } else {
        DVec3::Y
    };
    let own = DMat3::from_cols(up.cross(side), up, side);
    Some(DQuat::from_mat3(&(to * own.transpose())).normalize())
}

/// How it all is at every moment: for each thing and formula a value for every moment.
struct Film {
    values: Vec<Vec<DVec3>>,
}

struct Job<'a> {
    program: &'a Program,
    outputs: usize,
    /// Number of names.
    vars: usize,
    see: Vec<&'a str>,
}

impl Job<'_> {
    fn run(
        &self,
        scene: &Scene,
        cx: &Ctx,
        ids: &[String],
        node: bool,
        times: &Times,
    ) -> Result<Film, ErrorInfo> {
        let n = times.count();
        let fps = frames_per_second(scene);
        let parents: Vec<Option<&str>> = ids
            .iter()
            .map(|id| scene.nodes.get(id).and_then(|n| n.parent.as_deref()))
            .collect();
        let mut poses = Vec::new();
        if !self.see.is_empty() {
            let mut need: Vec<&str> = self.see.clone();
            need.extend(parents.iter().flatten());
            for k in 0..n {
                poses.push(pose(scene, cx, times.frame(k), &need)?);
            }
        }
        let seen: Vec<Seen> = self.see.iter().map(|id| look(&poses, id)).collect();
        let begin = match node {
            true => {
                let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                Some(pose(scene, cx, times.from as f64, &ids)?)
            }
            false => None,
        };
        let mut values = Vec::with_capacity(ids.len() * self.outputs);
        let mut room = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            let own = begin.as_ref().map(|p| &p.local[id]);
            let start = own.map_or(DVec3::ZERO, |l| DVec3::from_array(l.translation));
            let mut out: Vec<Vec<DVec3>> = vec![Vec::with_capacity(n); self.outputs];
            for first in (0..n).step_by(BATCH) {
                let moments = first..(first + BATCH).min(n);
                let count = moments.len();
                let mut of: Vec<Vec<DVec3>> = vec![Vec::with_capacity(count); self.vars];
                for k in moments {
                    let frame = times.frame(k);
                    let mut row = vec![
                        DVec3::splat((k as f64 / times.grid as f64) / fps),
                        DVec3::splat(frame),
                        DVec3::splat(i as f64),
                        DVec3::splat(ids.len() as f64),
                        start,
                    ];
                    // Places as the parent sees them, as `at` is.
                    let into = parents[i].map(|p| poses.get(k).map(|q| q.world[p].inverse()));
                    for s in &seen {
                        let at = match into.flatten() {
                            Some(m) => m.transform_point3(s.at[k]),
                            None => s.at[k],
                        };
                        row.extend([at, s.turn[k], DVec3::splat(s.gone[k])]);
                    }
                    for (of, v) in of.iter_mut().zip(row) {
                        of.push(v);
                    }
                }
                self.program.run(count, &of, &[], &mut room);
                for (j, out) in out.iter_mut().enumerate() {
                    out.extend((0..count).map(|k| self.program.output(&room, j, k)));
                }
            }
            values.extend(out);
        }
        Ok(Film { values })
    }
}

pub fn motion_formula(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MotionFormula,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let (ids, kind) = things(scene, cx, &o.id)?;
    let first = ids[0].as_str();
    let list = wanted(scene, cx, o, &ids, kind)?;
    let from = o.from.unwrap_or(0);
    if from.abs() > MAX_FRAME {
        return Err(invalid(cx, "from", first, "is too far away"));
    }
    let to = o.to.unwrap_or(from.saturating_add(120));
    let shown = frames(cx, first, from, to, 1)? as usize;
    let moves = |s: &Sets| matches!(s, Sets::At | Sets::Turn | Sets::Toward | Sets::Scale);
    if list.iter().any(|l| moves(&l.0)) {
        for id in &ids {
            free(scene, cx, "id", id)?;
        }
    }
    if o.forward.is_some() && o.toward.is_none() {
        let m = "forward is the side that points `toward` a place";
        return Err(invalid(cx, "forward", first, m));
    }

    // What they look at.
    let mut names: Vec<String> = TAKEN[..5].iter().map(|n| (*n).to_owned()).collect();
    let mut see = Vec::new();
    for (name, id) in &o.see {
        let field = format!("see/{name}");
        let taken = TAKEN.contains(&name.as_str()) || o.lets.contains_key(name);
        if !is_name(name) || taken {
            let m = if taken {
                format!("'{name}' already means something else")
            } else {
                format!("'{name}' is no name for a formula: use letters, digits and _")
            };
            return Err(invalid(cx, &field, first, m));
        }
        require(scene, cx, &field, id, Kind::Node)?;
        let below = |n: &String| super::physics_ops::subtree(scene, n).contains(id);
        if list.iter().any(|l| moves(&l.0)) && ids.iter().any(below) {
            let m = format!("'{id}' moves along with what this op moves");
            return Err(invalid(cx, &field, id, m)
                .with_hint("Look at something that moves by itself, or at its parent."));
        }
        names.extend([name.clone(), format!("{name}_turn"), format!("{name}_gone")]);
        see.push(id.as_str());
    }
    let vars: Vec<Var> = names
        .iter()
        .enumerate()
        .map(|(k, name)| Var {
            name,
            wide: k == 4 || k >= 5 && (k - 5) % 3 < 2,
            wind: [DVec3::ZERO; 2],
        })
        .collect();
    let lets: BTreeMap<String, String> =
        o.lets.iter().map(|(k, v)| (k.clone(), v.text())).collect();
    let setting = Setting {
        lets: &lets,
        vars: &vars,
        seed: u64::from(o.seed.unwrap_or(0)),
        reach: None,
    };
    let outputs: Vec<(&str, &str, bool)> = list
        .iter()
        .map(|(sets, name, text)| {
            let wide = match sets {
                Sets::Opacity | Sets::Weight(_) => false,
                Sets::Value(f) => f.width[1] > 1,
                _ => true,
            };
            (name.as_str(), text.as_str(), wide)
        })
        .collect();
    let program = compile(&setting, &outputs).map_err(|f| {
        let field = match f.is_let {
            true => format!("let/{}", f.place),
            false => f.place,
        };
        invalid(cx, &field, first, f.message)
    })?;

    let job = Job {
        program: &program,
        outputs: list.len(),
        vars: vars.len(),
        see,
    };
    let turn = list.iter().position(|l| l.0 == Sets::Turn);
    let toward = list.iter().position(|l| l.0 == Sets::Toward);
    let spins = turn.is_some() || !job.see.is_empty();
    let mut times = Times {
        from,
        shown,
        grid: if spins { 4 } else { 1 },
    };
    let node = kind == Kind::Node;
    let work = |t: &Times| ids.len().max(job.see.len()) * t.count();
    if work(&times) > MAX_WORK {
        let m = format!("{} things over {shown} frames are too many", ids.len());
        return Err(invalid(cx, "to", first, m).with_hint("Give fewer frames or things."));
    }
    let mut film = job.run(scene, cx, &ids, node, &times)?;
    // Most degrees from one moment to the next.
    let fastest = |film: &Film| {
        let Some(j) = turn else { return 0.0 };
        let mine = film.values.iter().skip(j).step_by(list.len());
        let steps = mine.flat_map(|v| v.windows(2).map(|w| (w[1] - w[0]).abs().max_element()));
        steps.fold(0.0, f64::max)
    };
    let mut most = fastest(&film);
    while most > 90.0 && times.grid < FINEST && work(&times) * 2 <= MAX_WORK {
        times.grid *= 2;
        film = job.run(scene, cx, &ids, node, &times)?;
        most = fastest(&film);
    }
    if most > 180.0 {
        ch.warnings.push(format!(
            "motion.formula: '{first}' turns up to {:.0} degrees in a frame, too fast to be told apart; turn is in degrees: use deg(...) only on radians",
            most * times.grid as f64
        ));
    }
    // As few keys as show the turning.
    let mut keep = 1;
    while keep < times.grid && most * (times.grid / keep) as f64 > 90.0 {
        keep *= 2;
    }
    let every = times.grid / keep;
    let rough = |v: &[DVec3]| -> Vec<DVec3> { v.iter().step_by(every).copied().collect() };

    let begin = match node {
        true => {
            let names: Vec<&str> = ids.iter().map(String::as_str).collect();
            Some(pose(scene, cx, from as f64, &names)?)
        }
        false => None,
    };
    let side = way(o.forward.unwrap_or(p::Side::PlusZ));
    for (i, id) in ids.iter().enumerate() {
        let of = |j: usize| rough(&film.values[i * list.len() + j]);
        for (j, (sets, field, _)) in list.iter().enumerate() {
            let values = of(j);
            let far = |v: &DVec3| !in_range_of(*v);
            if values.iter().any(far) {
                return Err(invalid(cx, field, id, OUT_OF_RANGE));
            }
            let own = begin.as_ref().map(|p| p.local[id]);
            let mut put = |path, values: Vec<Vec<f64>>, near| {
                write_steps(scene, id, path, (from, keep), &values, near);
            };
            let list3 = |v: &[DVec3]| v.iter().map(|v| v.to_array().to_vec()).collect::<Vec<_>>();
            match sets {
                Sets::At => put(TrackPath::Translation, list3(&values), 1e-6),
                Sets::Scale => {
                    let start = own.map_or(DVec3::ONE, |l| DVec3::from_array(l.scale));
                    let some = |v: f64| if v.abs() < 1e-6 { 1e-6 } else { v };
                    let values: Vec<DVec3> = values
                        .iter()
                        .map(|v| DVec3::from_array((*v * start).to_array().map(some)))
                        .collect();
                    put(TrackPath::Scale, list3(&values), 1e-6);
                }
                // Both in one, where both are given.
                Sets::Toward if turn.is_some() => {}
                Sets::Turn | Sets::Toward => {
                    let rest = own.map_or(DQuat::IDENTITY, |l| DQuat::from_array(l.rotation));
                    let start = own_place(begin.as_ref(), id);
                    let at = list.iter().position(|l| l.0 == Sets::At).map(of);
                    let aims = toward.map(of);
                    let mut last = rest;
                    let mut base = rest;
                    let turns = values.iter().enumerate().map(|(k, v)| {
                        if let Some(aims) = &aims {
                            let here = at.as_ref().map_or(start, |a| a[k]);
                            // Right on the place it keeps looking where it did.
                            base = aimed(aims[k] - here, side).unwrap_or(base);
                        }
                        let q = match sets {
                            Sets::Turn => base * quat_from_euler_deg(v.to_array()),
                            _ => base,
                        }
                        .normalize();
                        last = if last.dot(q) < 0.0 { -q } else { q };
                        last.to_array().to_vec()
                    });
                    let turns: Vec<Vec<f64>> = turns.collect();
                    put(TrackPath::Rotation, turns, 1e-6);
                }
                Sets::Opacity => {
                    let t = single(&values, (from, keep), |v| vec![v.x.clamp(0.0, 1.0)]);
                    scene.fades.insert(id.clone(), Arc::new(t));
                }
                Sets::Weight(name) => {
                    let t = single(&values, (from, keep), |v| vec![v.x.clamp(-2.0, 2.0)]);
                    let slot = (id.clone(), name.clone());
                    scene.shape_tracks.insert(slot, Arc::new(t));
                }
                Sets::Value(f) => {
                    let [low, high] = f.range;
                    let t = single(&values, (from, keep), |v| {
                        let v = v.to_array().map(|v| v.clamp(low, high));
                        v[..f.width[0]].to_vec()
                    });
                    if f.name == "direction" && t.keys.iter().any(|k| k.1.iter().all(|v| *v == 0.0))
                    {
                        return Err(invalid(cx, field, id, "a direction must not be zero"));
                    }
                    let slot = (id.clone(), f.name.to_owned());
                    scene.values.insert(slot, Arc::new(t));
                }
            }
        }
        ch.update(id);
    }
    Ok(())
}

fn own_place(begin: Option<&Pose>, id: &str) -> DVec3 {
    begin.map_or(DVec3::ZERO, |p| DVec3::from_array(p.local[id].translation))
}

fn in_range_of(v: DVec3) -> bool {
    in_range(&v.to_array())
}

/// A track of `keep` keys to a frame, without those on a straight line.
fn single(values: &[DVec3], (from, keep): (i64, usize), of: impl Fn(DVec3) -> Vec<f64>) -> Track {
    let step = TICKS_PER_FRAME / keep as i64;
    let mut keys: Vec<(i64, Vec<f64>)> = Vec::new();
    for (k, v) in values.iter().enumerate() {
        let v = of(*v);
        // The same three times: the one in the middle says nothing.
        if let [.., a, b] = &keys[..] {
            if a.1 == v && b.1 == v {
                keys.pop();
            }
        }
        keys.push((from * TICKS_PER_FRAME + k as i64 * step, v));
    }
    Track {
        interpolation: Interpolation::Linear,
        keys,
    }
}
