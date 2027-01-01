//! Shapes, movement and copies by formula: `mesh.formula` and the pattern `formula`.

use super::super::{finite3, new_id, quat_from_euler_deg, require, Changes, Ctx};
use super::liquid_ops::{detail, frames, specks};
use super::physics_ops::{frames_per_second, invalid, write_track, write_tracks};
use super::{in_range, MAX_PATTERN, OUT_OF_RANGE};
use crate::model::{liquid_mesh, Kind, MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::expr::{compile, Fault, Program, Setting, Var, BATCH};
use engine3d_geometry::{formula as shapes, modify, par, sculpt, Mesh};
use engine3d_physics::Place;
use engine3d_protocol::{self as p, ErrorInfo, TrackPath};
use glam::{DMat4, DQuat, DVec3};
use std::collections::BTreeMap;

/// Points over all frames.
const MAX_KEPT: usize = 30_000_000;
/// Places a solid is asked about, over all frames.
const MAX_ASKED: usize = 400_000_000;
/// Copies times frames.
const MAX_MOVED: usize = 3_000_000;
/// Metres from the origin.
const FAR: f64 = 1e6;

type Lets = BTreeMap<String, p::Formula>;

/// Formulas of one op.
struct Book<'a> {
    cx: &'a Ctx,
    id: &'a str,
    /// In front of the names of fields.
    at: &'a str,
    lets: BTreeMap<String, String>,
    seed: u64,
}

const ALL: [(&str, bool); 6] = [
    ("p", true),
    ("n", true),
    ("u", false),
    ("v", false),
    ("i", false),
    ("t", false),
];

impl<'a> Book<'a> {
    fn new(
        cx: &'a Ctx,
        id: &'a str,
        at: &'a str,
        lets: &Lets,
        seed: Option<u32>,
    ) -> Result<Self, ErrorInfo> {
        let text = |(k, v): (&String, &p::Formula)| (k.clone(), v.text());
        let book = Self {
            cx,
            id,
            at,
            lets: lets.iter().map(text).collect(),
            seed: u64::from(seed.unwrap_or(0)),
        };
        // Steps that nothing uses are looked at too.
        let vars = ALL.map(|(name, wide)| var(name, wide));
        let program = compile(&book.setting(&book.lets, &vars), &[("", "0", false)]);
        program.map_err(|f| book.fault("", f))?;
        Ok(book)
    }

    fn setting<'b>(&self, lets: &'b BTreeMap<String, String>, vars: &'b [Var]) -> Setting<'b> {
        Setting {
            lets,
            vars,
            seed: self.seed,
            reach: None,
        }
    }

    fn fault(&self, field: &str, f: Fault) -> ErrorInfo {
        let field = if f.is_let {
            format!("{}let/{}", self.at, f.place)
        } else {
            format!("{}{field}", self.at)
        };
        invalid(self.cx, &field, self.id, f.message)
    }

    /// A formula that knows only these names, and the steps it needs.
    fn read(&self, field: &str, text: &str, names: &[&str], wide: bool) -> Result<Program, Fault> {
        let mut lets = BTreeMap::new();
        let mut todo = vec![text];
        while let Some(text) = todo.pop() {
            for word in text.split(|c: char| !c.is_alphanumeric() && c != '_') {
                if let Some(step) = self.lets.get(word) {
                    if lets.insert(word.to_owned(), step.clone()).is_none() {
                        todo.push(step);
                    }
                }
            }
        }
        let vars: Vec<Var> = names
            .iter()
            .map(|n| var(n, *n == "p" || *n == "n"))
            .collect();
        compile(&self.setting(&lets, &vars), &[(field, text, wide)])
    }

    fn formula(
        &self,
        field: &str,
        of: &p::Formula,
        names: &[&str],
        wide: bool,
    ) -> Result<Program, ErrorInfo> {
        let read = self.read(field, &of.text(), names, wide);
        read.map_err(|f| self.fault(field, f))
    }

    /// Points a formula gave.
    fn check(&self, field: &str, points: &[DVec3]) -> Result<(), ErrorInfo> {
        match points.iter().find(|p| p.abs().max_element() > FAR) {
            Some(p) => {
                let m = format!(
                    "gives places as far as {:.3e} m away",
                    p.abs().max_element()
                );
                Err(invalid(self.cx, &format!("{}{field}", self.at), self.id, m))
            }
            None => Ok(()),
        }
    }
}

fn var(name: &str, wide: bool) -> Var<'static> {
    let name = ALL.iter().find(|v| v.0 == name).map_or("", |v| v.0);
    Var {
        name,
        wide,
        wind: [DVec3::ZERO; 2],
    }
}

/// What a formula gives for `n` places; `vars` are its names in order, for one place.
fn work<const N: usize>(
    program: &Program,
    n: usize,
    vars: impl Fn(usize) -> [DVec3; N] + Sync,
) -> Vec<DVec3> {
    let parts = par::map(n.div_ceil(BATCH), |b| {
        let first = b * BATCH;
        let count = BATCH.min(n - first);
        let mut of: Vec<Vec<DVec3>> = vec![Vec::with_capacity(count); N];
        for k in first..first + count {
            for (of, v) in of.iter_mut().zip(vars(k)) {
                of.push(v);
            }
        }
        let mut room = Vec::new();
        program.run(count, &of, &[], &mut room);
        (0..count)
            .map(|k| program.output(&room, 0, k))
            .collect::<Vec<_>>()
    });
    parts.concat()
}

fn splat(v: f64) -> DVec3 {
    DVec3::splat(v)
}

pub fn mesh_formula(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshFormula,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |f: &str, m: String| invalid(cx, f, &o.id, m);
    let book = Book::new(cx, &o.id, "", &o.lets, o.seed)?;
    let kinds = [&o.surface, &o.curve, &o.solid, &o.r#move];
    if kinds.iter().filter(|k| k.is_some()).count() != 1 {
        let m = "give one of surface, curve, solid, or source with move".to_owned();
        return Err(bad("", m)
            .with_hint("e.g. \"surface\":\"vec3(u*4-2, 0.3*sin(u*12+t*2), v*4-2)\", or \"solid\":\"length(p)-0.5\""));
    }
    if o.source.is_some() != o.r#move.is_some() {
        let m = "source and move go together: the mesh, and where its points go".to_owned();
        let f = if o.source.is_some() { "source" } else { "move" };
        return Err(bad(f, m));
    }
    for (f, on, with) in [
        ("radius", o.radius.is_some(), o.curve.is_some()),
        ("size", o.size.is_some(), o.solid.is_some()),
        ("at", o.at.is_some(), o.solid.is_some()),
        ("detail", o.detail.is_some(), o.solid.is_some()),
        (
            "steps",
            o.steps.is_some(),
            o.surface.is_some() || o.curve.is_some(),
        ),
    ] {
        if on && !with {
            let of = match f {
                "radius" => "a curve",
                "steps" => "a surface or a curve",
                _ => "a solid",
            };
            return Err(bad(f, format!("only for {of}")));
        }
    }
    let play = o.from.is_some() || o.to.is_some();
    let from = o.from.unwrap_or(0);
    let to = o.to.unwrap_or(from.saturating_add(120));
    let shown = if play {
        frames(cx, &o.id, from, to, 1)? as usize
    } else {
        0
    };
    let fps = frames_per_second(scene);
    let time = |f: usize| splat(f as f64 / fps);
    let key = |f: usize| (from + f as i64) * TICKS_PER_FRAME;
    let kept = |f: &str, n: usize| match n * (shown + 1) > MAX_KEPT {
        true => Err(
            bad(f, format!("{n} points over {shown} frames are too many"))
                .with_hint("Use fewer frames, or a coarser shape."),
        ),
        false => Ok(()),
    };

    let mut mesh;
    // The points of the mesh at every frame, and for each its `u` and `v`.
    let mut film: Vec<Vec<[f32; 3]>> = Vec::new();
    let mut places: Vec<[f64; 2]> = Vec::new();
    if let Some(solid) = &o.solid {
        let program = book.formula("solid", solid, &["p", "t"], false)?;
        let size = DVec3::from_array(finite3(cx, "size", o.size.unwrap_or([2.0; 3]))?);
        if size.min_element() <= 0.0 || size.max_element() > 10_000.0 {
            return Err(bad(
                "size",
                "must be above 0 and at most 10000 m each way".into(),
            ));
        }
        let at = DVec3::from_array(finite3(cx, "at", o.at.unwrap_or([0.0; 3]))?);
        let detail = detail(cx, &o.id, o.detail, 8)?;
        let cell = size.max_element() / f64::from(detail);
        let n = (size / cell).to_array().map(|v| v.ceil() as usize + 3);
        let all: usize = n.iter().product();
        if all * (shown + 1) > MAX_ASKED {
            let m = format!("{all} cells over {shown} frames are too many");
            return Err(bad("detail", m).with_hint("Lower detail, or use fewer frames."));
        }
        let half = DVec3::from_array(n.map(|v| (v - 1) as f64)) * cell * 0.5;
        let lo = at - half;
        let place = |k: usize| {
            let c = [k % n[0], k / n[0] % n[1], k / n[0] / n[1]].map(|v| v as f64);
            lo + DVec3::from_array(c) * cell
        };
        let mut keys = Vec::new();
        let mut skins = Vec::new();
        let (mut cut, mut count, mut thin) = (false, 0, false);
        for f in 0..=shown {
            let mut values: Vec<f64> = work(&program, all, |k| [place(k), time(f)])
                .into_iter()
                .map(|v| v.x)
                .collect();
            // Flat walls where the box ends.
            for (k, v) in values.iter_mut().enumerate() {
                let q = (place(k) - at).abs() - size * 0.5;
                let wall = q.max_element();
                cut |= *v < 0.0 && wall > 0.0;
                if wall > -cell {
                    *v = v.max(wall);
                }
            }
            if f == 0 {
                thin = lone(&values, n);
            }
            let (points, quads) = sculpt::surface(lo, cell, n, values);
            count += points.len();
            if count > MAX_KEPT {
                let m = format!("over {MAX_KEPT} points by frame {}", from + f as i64);
                return Err(bad("detail", m).with_hint("Lower detail, or use fewer frames."));
            }
            let small = |v: DVec3| v.as_vec3().to_array();
            keys.push((key(f), points.into_iter().map(small).collect::<Vec<_>>()));
            skins.push(quads);
        }
        let Some(first) = skins.iter().position(|s| !s.is_empty()) else {
            let m = "is nowhere below 0 in the box looked at, so there is nothing".to_owned();
            return Err(bad("solid", m).with_hint(
                "Inside is where the formula is negative, e.g. \"length(p)-0.5\"; size and at say where to look.",
            ));
        };
        if thin {
            ch.warnings.push(format!(
                "mesh.formula '{}': much of it is thinner than two cells ({cell:.3} m each) and comes out ragged or with holes; make it thicker{}, or the box tighter",
                o.id,
                if detail < 200 { ", raise detail (up to 200)" } else { "" }
            ));
        }
        if cut {
            ch.notes.push(format!(
                "mesh.formula '{}': it goes on past the box of size {:?} and is cut off flat there",
                o.id,
                size.to_array()
            ));
        }
        let spot = keys[first].1[0];
        specks(&mut keys, &mut skins, spot, (cell * 1e-3) as f32);
        mesh = liquid_mesh(&keys[0].1, &skins[0]);
        for f in &mut mesh.faces {
            f.tag = Some("surface".into());
        }
        if play {
            if o.color.is_some() {
                let m = "a solid that changes has other points at every frame, so they cannot be coloured".to_owned();
                return Err(bad("color", m).with_hint("Give its node a material instead."));
            }
            let asset = MeshAsset::moving(mesh, Moves { keys, skins });
            scene.meshes.insert(o.id.clone(), asset);
            ch.create(&o.id);
            return Ok(());
        }
    } else if let Some(by) = &o.r#move {
        let source = o.source.as_deref().unwrap_or_default();
        require(scene, cx, "source", source, Kind::Mesh)?;
        mesh = scene.meshes[source].mesh.as_ref().clone();
        kept("source", mesh.positions.len())?;
        let names = ["p", "n", "t"];
        let (program, along) = match book.read("move", &by.text(), &names, false) {
            Ok(p) => (p, true),
            Err(_) => (book.formula("move", by, &names, true)?, false),
        };
        let at: Vec<DVec3> = mesh
            .positions
            .iter()
            .map(|p| DVec3::from_array(*p))
            .collect();
        let n = modify::normals(&mesh);
        for f in 0..=shown {
            let by = work(&program, at.len(), |k| [at[k], n[k], time(f)]);
            book.check("move", &by)?;
            let to = |k: usize| at[k] + if along { n[k] * by[k].x } else { by[k] };
            film.push((0..at.len()).map(|k| to(k).as_vec3().to_array()).collect());
        }
        places = vec![[0.0; 2]; at.len()];
    } else {
        let most = |k: usize| {
            if k == 1 && o.curve.is_some() {
                256
            } else {
                2000
            }
        };
        let steps = match (&o.steps, o.curve.is_some()) {
            (None, true) => [200, 12],
            (None, false) => [64, 64],
            (Some(p::Counts::One(n)), true) => [*n, 12],
            (Some(p::Counts::One(n)), false) => [*n, *n],
            (Some(p::Counts::Two(n)), _) => *n,
        }
        .map(|n| n as usize);
        let least = if o.curve.is_some() { [2, 3] } else { [1, 1] };
        for k in 0..2 {
            if !(least[k]..=most(k)).contains(&steps[k]) {
                let m = format!(
                    "number {} must be {} to {}, got {}",
                    k + 1,
                    least[k],
                    most(k),
                    steps[k]
                );
                return Err(bad("steps", m));
            }
        }
        // Across, then along: round a tube is across.
        let (net_size, grids) = if let Some(curve) = &o.curve {
            let [along, sides] = steps;
            kept("steps", (along + 1) * (sides + 1))?;
            let way = book.formula("curve", curve, &["u", "t"], true)?;
            let radius = o.radius.clone().unwrap_or(p::Formula::Number(0.02));
            let radius = book.formula("radius", &radius, &["u", "t"], false)?;
            let mut ahead = None;
            let mut grids = Vec::new();
            for f in 0..=shown {
                let at = |k: usize| [splat(k as f64 / along as f64), time(f)];
                let path = work(&way, along + 1, at);
                book.check("curve", &path)?;
                let radii = work(&radius, along + 1, at);
                book.check("radius", &radii)?;
                let radii: Vec<f64> = radii.iter().map(|r| r.x).collect();
                grids.push(shapes::rings(&path, &radii, sides, &mut ahead));
            }
            ([sides, along], grids)
        } else {
            let [nu, nv] = steps;
            kept("steps", (nu + 1) * (nv + 1))?;
            let surface = o.surface.as_ref().expect("the only one left");
            let program = book.formula("surface", surface, &["u", "v", "t"], true)?;
            let grid = |f: usize| {
                let points = work(&program, (nu + 1) * (nv + 1), |k| {
                    let u = (k % (nu + 1)) as f64 / nu as f64;
                    let v = (k / (nu + 1)) as f64 / nv as f64;
                    [splat(u), splat(v), time(f)]
                });
                book.check("surface", &points).map(|()| points)
            };
            let grids = (0..=shown).map(grid).collect::<Result<Vec<_>, _>>()?;
            (steps, grids)
        };
        let mut net = shapes::net(&grids, net_size);
        if o.curve.is_some() {
            shapes::caps(&mut net, net_size[0], net_size[1] + 1);
        }
        if shapes::face_out(&mut net.mesh) < 1e-12 {
            let f = if o.curve.is_some() {
                "curve"
            } else {
                "surface"
            };
            let m = "what this gives has no area: a point or a line".to_owned();
            return Err(bad(f, m).with_hint(
                "Give a vec3 that goes one way with u and another with v, e.g. \"vec3(u, 0, v)\".",
            ));
        }
        film = grids.iter().map(|g| net.at(g)).collect();
        let w = net_size[0] + 1;
        let share = |i: &u32| {
            let i = *i as usize;
            let (a, b) = (
                (i % w) as f64 / net_size[0] as f64,
                (i / w) as f64 / net_size[1] as f64,
            );
            // Along a tube is `u`.
            if o.curve.is_some() {
                [b, a]
            } else {
                [a, b]
            }
        };
        places = net.from.iter().map(share).collect();
        mesh = net.mesh;
    }
    if let Some(first) = film.first() {
        mesh.positions = first.iter().map(|p| p.map(f64::from)).collect();
    }
    if !in_range(&mesh) {
        return Err(bad("", OUT_OF_RANGE.into()));
    }
    if let Some(color) = &o.color {
        let names: &[&str] = if places.is_empty() || o.source.is_some() {
            &["p", "n"]
        } else {
            &["p", "n", "u", "v"]
        };
        let program = book.formula("color", color, names, true)?;
        let n = modify::normals(&mesh);
        let c = work(&program, mesh.positions.len(), |k| {
            let [u, v] = places.get(k).copied().unwrap_or_default();
            [
                DVec3::from_array(mesh.positions[k]),
                n[k],
                splat(u),
                splat(v),
            ]
        });
        mesh.colors = c
            .iter()
            .map(|c| c.clamp(DVec3::ZERO, DVec3::ONE).as_vec3().to_array())
            .collect();
    }
    note_open(&mesh, o, ch);
    let asset = if play {
        let keys = film.into_iter().enumerate().map(|(f, s)| (key(f), s));
        let keys = keys.collect();
        let skins = Vec::new();
        MeshAsset::moving(mesh, Moves { keys, skins })
    } else {
        MeshAsset::new(mesh)
    };
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    Ok(())
}

/// A sheet is seen from one side only.
fn note_open(mesh: &Mesh, o: &p::MeshFormula, ch: &mut Changes) {
    if o.surface.is_some() && mesh.topology().boundary_edges > 0 {
        ch.notes.push(format!(
            "mesh.formula '{}': an open surface; give its material double_sided:true to see both sides",
            o.id
        ));
    }
}

/// Where copies stand and how they are turned and sized, at every frame.
pub struct Swarm {
    pub at: Vec<Vec<DVec3>>,
    pub turn: Vec<Vec<DQuat>>,
    pub scale: Vec<Vec<DVec3>>,
}

/// The pattern `formula`. `shown` frames follow the first.
pub fn swarm(
    cx: &Ctx,
    id: &str,
    field: &str,
    of: &p::FormulaPattern,
    shown: usize,
    fps: f64,
) -> Result<Swarm, ErrorInfo> {
    let n = of.count as usize;
    let prefix = format!("{field}/");
    let bad = |f: &str, m: String| invalid(cx, &format!("{prefix}{f}"), id, m);
    if n == 0 || n > MAX_PATTERN {
        return Err(bad("count", format!("must be 1 to {MAX_PATTERN}, got {n}")));
    }
    if n * (shown + 1) > MAX_MOVED {
        let m = format!("{n} copies over {shown} frames are too many");
        return Err(bad("count", m).with_hint("Use fewer copies or frames."));
    }
    if of.at.is_none() && of.turn.is_none() && of.scale.is_none() {
        let m = "give at least one of at, turn and scale".to_owned();
        return Err(bad("at", m)
            .with_hint("e.g. \"at\":\"vec3(cos(i*0.4), i*0.05, sin(i*0.4))\"; i counts the copies from 0, u goes from 0 to 1, t is seconds"));
    }
    let book = Book::new(cx, id, &prefix, &of.lets, of.seed)?;
    let names = ["i", "u", "t"];
    let all = |f: &str, text: &Option<p::Formula>, or: f64| -> Result<Vec<Vec<DVec3>>, ErrorInfo> {
        let Some(text) = text else {
            return Ok(vec![vec![splat(or); n]; shown + 1]);
        };
        let program = book.formula(f, text, &names, true)?;
        let frame = |k: usize| {
            let v = work(&program, n, |i| {
                let u = i as f64 / (n - 1).max(1) as f64;
                [splat(i as f64), splat(u), splat(k as f64 / fps)]
            });
            book.check(f, &v).map(|()| v)
        };
        (0..=shown).map(frame).collect()
    };
    let turned = |v: Vec<DVec3>| {
        let turn = |e: DVec3| quat_from_euler_deg(e.to_array());
        v.into_iter().map(turn).collect()
    };
    // Something of no size has no place either.
    let size = |v: DVec3| {
        let least = |s: f64| if s.abs() < 1e-5 { 1e-5 } else { s };
        DVec3::from_array(v.to_array().map(least))
    };
    let sized = |v: Vec<DVec3>| v.into_iter().map(size).collect();
    Ok(Swarm {
        at: all("at", &of.at, 0.0)?,
        turn: all("turn", &of.turn, 0.0)?
            .into_iter()
            .map(turned)
            .collect(),
        scale: all("scale", &of.scale, 1.0)?
            .into_iter()
            .map(sized)
            .collect(),
    })
}

impl Swarm {
    /// Where the copies stand at first, as transforms.
    pub fn first(&self) -> Vec<DMat4> {
        let of = |i: usize| {
            DMat4::from_scale_rotation_translation(self.scale[0][i], self.turn[0][i], self.at[0][i])
        };
        (0..self.at[0].len()).map(of).collect()
    }

    /// Makes a copy move that stands at `t`, `r`, `s` without the pattern.
    pub fn play(
        &self,
        scene: &mut Scene,
        (id, i): (&str, usize),
        from: i64,
        (t, r, s): (DVec3, DQuat, DVec3),
    ) {
        let place = |f: usize| Place {
            at: t + self.at[f][i],
            turn: (self.turn[f][i] * r).normalize(),
        };
        let places: Vec<Place> = (0..self.at.len()).map(place).collect();
        write_tracks(scene, id, from, &places, 1.0);
        let sizes: Vec<Vec<f64>> = self
            .scale
            .iter()
            .map(|v| (v[i] * s).to_array().to_vec())
            .collect();
        write_track(scene, id, TrackPath::Scale, from, &sizes, 1e-6);
    }
}

/// Whether a good part of what is inside is one cell thick.
fn lone(values: &[f64], n: [usize; 3]) -> bool {
    let steps = [1, n[0], n[0] * n[1]];
    let (mut all, mut thin) = (0usize, 0usize);
    for (k, v) in values.iter().enumerate() {
        if *v >= 0.0 {
            continue;
        }
        all += 1;
        let out = |j: Option<usize>| j.and_then(|j| values.get(j)).is_none_or(|v| *v >= 0.0);
        let alone = steps
            .iter()
            .any(|s| out(k.checked_sub(*s)) && out(Some(k + s)));
        thin += usize::from(alone);
    }
    thin * 3 > all
}
