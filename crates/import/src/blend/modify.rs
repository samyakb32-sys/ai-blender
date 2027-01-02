//! Modifiers. A file has only the settings, not what comes of them: that is made here, with
//! the tools of this engine.

use super::file::At;
use super::mesh::{edge, read_tag, tag, Body, Edge};
use super::nodes::{
    self,
    geo::{Cloud, Geo, Lines, Part},
};
use super::pattern::Pixels;
use super::skin::{self, Thick};
use super::{curve, form};
use engine3d_geometry::grid::{self, Look};
use engine3d_geometry::modify;
use engine3d_geometry::{bevel, csg, cut, select, subdivide, Face, Mesh};
use glam::{DMat4, DQuat, DVec2, DVec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// Most faces that rounding off may lead to; it takes fewer rounds before it goes over.
const MOST_FACES: usize = 600_000;
/// Most copies in a row.
const MOST_COPIES: i64 = 10_000;

/// What the modifiers of a thing have to know about others.
pub trait Others {
    /// The mesh of another thing as it is after its own modifiers.
    fn body(&mut self, of: &At) -> Option<Body>;
    /// From the space of `of` to that of the thing that is changed.
    fn seen(&self, of: &At) -> DMat4;
    /// The same for a bone of it.
    fn bone(&self, of: &At, name: &str) -> Option<DMat4>;
    /// The colours of a picture as they are stored.
    fn pixels(&mut self, image: &At) -> Option<Arc<Pixels>>;
    /// From the space of the thing that is changed to the world.
    fn world(&self) -> DMat4;
    /// The moment it is made for.
    fn frame(&self) -> f64;
    /// Frames of a second.
    fn fps(&self) -> f64;
    /// A number of a modifier by the name Blender's scripts have for it, if something moves it.
    fn value(&self, m: &At, name: &str, i: usize) -> Option<f64>;
    /// Whether anything moves a number of this modifier.
    fn changes(&self, m: &At) -> bool;
    /// Whether another thing moves as seen from the one that is changed.
    fn moves(&self, of: &At) -> bool;
}

/// Changes the body and says what could not be done.
pub fn apply(object: &At, body: &mut Body, others: &mut dyn Others) -> Vec<String> {
    before(object, body, others, None)
}

/// The same with only those that come before one of them.
pub fn before(
    object: &At,
    body: &mut Body,
    others: &mut dyn Others,
    stop: Option<usize>,
) -> Vec<String> {
    let mut left = Vec::new();
    for m in object.list("modifiers") {
        let Some(head) = m.sub("modifier") else {
            continue;
        };
        if stop == Some(m.id()) {
            break;
        }
        // Switched off for pictures.
        if head.n("mode") & 2 == 0 {
            continue;
        }
        let name = head.s("name");
        if let Err(why) = one(object, &m, body, others) {
            left.push(format!("modifier '{name}': {why}"));
        }
        let none = body.mesh.faces.is_empty() && body.wires.is_empty() && body.more.is_empty();
        if none && body.more.lines.p.is_empty() {
            break;
        }
    }
    if let Err(why) = ended(object, body) {
        left.push(why);
    }
    left
}

/// Copies with so few points become one mesh with the rest.
const FEW: usize = 20_000;

/// Gives lines and points that are left over a thickness, and makes few copies part of the mesh.
fn ended(object: &At, body: &mut Body) -> Result<(), String> {
    let why = Ok(());
    if body.curve == Some(true) {
        let data = object.go("data").ok_or("its curve is missing")?;
        let tube = curve::around(&data, &body.more.lines)?;
        let start = body.mesh.positions.len() as u32;
        body.mesh.colors.clear();
        body.within = false;
        body.mesh.positions.extend(tube.positions);
        body.mesh.faces.extend(tube.faces.into_iter().map(|mut f| {
            f.indices.iter_mut().for_each(|i| *i += start);
            f
        }));
    } else if body.curve.is_none() {
        body.hair = std::mem::take(&mut body.more.lines);
    }
    body.more.lines = Lines::default();
    if body.more.is_empty() {
        return why;
    }
    let small = |g: &Geo| {
        let mut n = 0;
        g.leaves(DMat4::IDENTITY, 0, &mut |g, _| n += g.main(Part::Net));
        n <= FEW
    };
    let mut g = Geo::of_body(body);
    if !g.copies.of.is_empty() && small(&g) {
        g = g.real_seen(nodes::MOST).unwrap_or(g);
        g.lines = Lines::default();
    }
    if !g.cloud.p.is_empty() {
        let balls = g.balls();
        g.copies.add(&balls);
        g.cloud = Cloud::default();
        if small(&g) {
            g = g.real_seen(nodes::MOST).unwrap_or(g);
        }
    }
    take(body, g).and(why)
}

/// The body as nodes left it.
fn take(body: &mut Body, g: Geo) -> Result<(), String> {
    let same = g.net.p.len() == body.mesh.positions.len();
    let lost = !same && !body.shapes.is_empty();
    if lost {
        body.shapes.clear();
        body.shape_names.clear();
    }
    let made = g.net.mesh();
    let colored = g.net.attrs.contains_key(nodes::geo::COLOR);
    if colored {
        body.within = false;
    }
    let as_was = same
        && made.faces.len() == body.mesh.faces.len()
        && made
            .faces
            .iter()
            .zip(&body.mesh.faces)
            .all(|f| f.0.indices == f.1.indices);
    if !as_was {
        body.creases.clear();
        body.bevels.clear();
        body.sharp.clear();
        if !body.groups.is_empty() {
            let n = g.net.p.len();
            body.weights = vec![Vec::new(); n];
            for (i, name) in body.groups.iter().enumerate() {
                let Some(a) = g.net.attrs.get(name).filter(|a| a.v.len() == n) else {
                    continue;
                };
                for (w, v) in body.weights.iter_mut().zip(&a.v) {
                    if v.x > 0.0 {
                        w.push((i as u32, v.x));
                    }
                }
            }
        }
        if body.weights.iter().all(Vec::is_empty) {
            body.weights.clear();
        }
        // What was noted of places says nothing about points that are new.
        if body.within {
            body.within = false;
            body.around = Default::default();
        }
    }
    body.mesh = made;
    if !body.within && !colored {
        body.mesh.colors.clear();
    }
    body.wires = g.net.wires;
    body.slots = g.materials;
    body.more = Geo {
        lines: g.lines,
        cloud: g.cloud,
        copies: g.copies,
        ..Geo::default()
    };
    match lost {
        true => Err("the shapes (shape keys) cannot go through it and were left out".into()),
        false => Ok(()),
    }
}

fn one<'a>(
    object: &At<'a>,
    m: &At<'a>,
    body: &mut Body,
    others: &mut dyn Others,
) -> Result<(), String> {
    match m.kind() {
        "SubsurfModifierData" => subsurf(m, body),
        "MirrorModifierData" => mirror(m, body, others),
        "ArrayModifierData" => array(m, body, others),
        "SolidifyModifierData" => solidify(m, body),
        "BevelModifierData" => bevels(m, body),
        "BooleanModifierData" => boolean(m, body, others),
        "TriangulateModifierData" => {
            let made = modify::triangulated(&body.mesh);
            made_new(body, made)
        }
        "WeldModifierData" => {
            let made = modify::weld(&body.mesh, m.f("merge_dist").max(1e-9));
            made_new(body, made)
        }
        "DecimateModifierData" if m.n("mode") == 0 => {
            let faces = body.mesh.triangle_count() as f64 * m.f("percent").clamp(0.0, 1.0);
            let made = modify::decimate(&body.mesh, faces.ceil() as usize);
            made_new(body, made)
        }
        "SmoothModifierData" => {
            let made = modify::smooth(&body.mesh, m.n("repeat").clamp(0, 200) as u32);
            made_new(body, made)
        }
        "WireframeModifierData" => {
            let mut made = modify::wire(&body.mesh, m.f("offset").abs() * 0.6);
            made.faces.iter_mut().for_each(|f| f.tag = Some(tag(0, false)));
            made_new(body, made)
        }
        "ScrewModifierData" => screw(m, body, others),
        "RemeshModifierData" => remesh(m, body),
        "SkinModifierData" => skin(m, body),
        "SimpleDeformModifierData" => form::simple(m, body, others),
        "CastModifierData" => form::cast(m, body, others),
        "DisplaceModifierData" => form::displace(m, body, others),
        "LatticeModifierData" => form::lattice(m, body, others),
        "CurveModifierData" => form::curve(m, body, others),
        "HookModifierData" => form::hook(m, body, others),
        "ShrinkwrapModifierData" => form::shrink(m, body, others),
        "WaveModifierData" => form::wave(m, body, others),
        "MaskModifierData" => {
            let made = form::mask(m, body)?;
            made_new(body, made)
        }
        "NodesModifierData" => by_nodes(object, m, body, others),
        // These say how it is shaded or moves, and are read elsewhere or change no shape.
        "ArmatureModifierData" | "EdgeSplitModifierData" | "WeightedNormalModifierData"
        | "CollisionModifierData" | "SurfaceModifierData" | "UVProjectModifierData"
        | "NormalEditModifierData" | "DataTransferModifierData" | "WeightVGEditModifierData"
        | "WeightVGMixModifierData" | "WeightVGProximityModifierData"
        | "ParticleSystemModifierData" => Ok(()),
        "MultiresModifierData" => Err("sculpted detail of several levels is not read; the \
             base shape is there. Apply it in Blender first"
            .into()),
        "ClothModifierData" | "SoftbodyModifierData" | "FluidModifierData" => {
            Err("a simulation of Blender is not read; mesh.cloth, body.soft and mesh.liquid make one here".into())
        }
        other => {
            let what = other.trim_end_matches("ModifierData");
            Err(format!("{what} is not known here and was left out; apply it in Blender first"))
        }
    }
}

fn remesh(m: &At, body: &mut Body) -> Result<(), String> {
    let flag = m.n("flag");
    let small = (flag & 1 != 0).then(|| m.f("threshold"));
    let squares = |look| {
        let depth = m.n("depth").clamp(1, 12) as u32;
        grid::squares(&body.mesh, look, depth, m.f("scale"), small)
    };
    let voxel = m.n("mode") == 3;
    let made = match m.n("mode") {
        0 => squares(Look::Blocks),
        1 => squares(Look::Smooth),
        2 => squares(Look::Sharp),
        _ => grid::voxels(&body.mesh, m.f("voxel_size")),
    };
    let mut made = made.map_err(|why| format!("no new squares were made: {why}"))?;
    let tag = tag(0, flag & 2 != 0);
    made.faces
        .iter_mut()
        .for_each(|f| f.tag = Some(tag.clone()));
    made_new(body, made)?;
    match voxel && m.f("adaptivity") > 0.0 {
        true => Err("where it is flat there are as many squares as elsewhere".into()),
        false => Ok(()),
    }
}

fn skin(m: &At, body: &mut Body) -> Result<(), String> {
    let mut edges: BTreeSet<Edge> = body.wires.iter().copied().collect();
    edges.extend(select::all_edges(&body.mesh));
    let edges: Vec<Edge> = edges.into_iter().collect();
    let at = |p: &[f64; 3]| DVec3::from_array(*p);
    let p: Vec<DVec3> = body.mesh.positions.iter().map(at).collect();
    let plain = Thick {
        size: DVec2::splat(0.25),
        root: false,
    };
    body.thick.resize(p.len(), plain);
    let soft = m.f("branch_smoothing").clamp(0.0, 1.0);
    let (points, faces) = skin::tubes(&p, &edges, &body.thick, soft);
    let tag = tag(0, m.n("flag") & 1 != 0);
    let face = |indices| Face {
        indices,
        uvs: Vec::new(),
        tag: Some(tag.clone()),
    };
    let made = Mesh {
        positions: points.iter().map(|p| p.to_array()).collect(),
        faces: faces.into_iter().map(face).collect(),
        ..Mesh::default()
    };
    made_new(body, made)
}

/// Takes a mesh with other points: weights go over from the nearest old point, shapes are lost.
fn made_new(body: &mut Body, made: Mesh) -> Result<(), String> {
    let same = made.positions.len() == body.mesh.positions.len()
        && made.faces.len() == body.mesh.faces.len();
    if !same && !body.thick.is_empty() {
        let from = nearest(&body.mesh.positions, &made.positions);
        body.thick = from.iter().map(|i| body.thick[*i]).collect();
    }
    if !same && !body.weights.is_empty() {
        let from = nearest(&body.mesh.positions, &made.positions);
        body.weights = from.iter().map(|i| body.weights[*i].clone()).collect();
    }
    let lost = !same && !body.shapes.is_empty();
    if lost {
        body.shapes.clear();
        body.shape_names.clear();
    }
    if !same {
        body.wires.clear();
        body.creases.clear();
        body.bevels.clear();
        body.sharp.clear();
    }
    body.mesh = made;
    match lost {
        true => Err("the shapes (shape keys) cannot go through it and were left out".into()),
        false => Ok(()),
    }
}

/// For each point the nearest of others.
pub fn nearest(old: &[[f64; 3]], new: &[[f64; 3]]) -> Vec<usize> {
    let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for p in old {
        (lo, hi) = (lo.min(DVec3::from_array(*p)), hi.max(DVec3::from_array(*p)));
    }
    let n = (old.len() as f64).sqrt().ceil().max(1.0);
    let size = ((hi - lo).max_element() / n).max(1e-9);
    let cell = |p: DVec3| ((p - lo) / size).floor().as_i64vec3().to_array();
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for (i, p) in old.iter().enumerate() {
        grid.entry(cell(DVec3::from_array(*p))).or_default().push(i);
    }
    let far = |p: DVec3, i: usize| p.distance_squared(DVec3::from_array(old[i]));
    let find = |p: &[f64; 3]| {
        let p = DVec3::from_array(*p);
        let c = cell(p);
        let mut best = (f64::MAX, usize::MAX);
        for r in 0..4i64 {
            for k in 0..(2 * r + 1).pow(3) {
                let w = 2 * r + 1;
                let d = [k % w - r, k / w % w - r, k / (w * w) - r];
                if d.iter().all(|d| d.abs() < r) {
                    continue;
                }
                let c = [0, 1, 2].map(|a| c[a] + d[a]);
                for &i in grid.get(&c).into_iter().flatten() {
                    best = if far(p, i) < best.0 {
                        (far(p, i), i)
                    } else {
                        best
                    };
                }
            }
            if best.1 != usize::MAX && best.0.sqrt() <= r as f64 * size {
                break;
            }
        }
        if best.1 == usize::MAX {
            best = (0..old.len())
                .map(|i| (far(p, i), i))
                .fold(best, |a, b| if b.0 < a.0 { b } else { a });
        }
        best.1
    };
    new.iter().map(find).collect()
}

fn subsurf(m: &At, body: &mut Body) -> Result<(), String> {
    let want = m.n("renderLevels").clamp(0, 11) as u32;
    let mut levels = want;
    while levels > 0 && subdivide::faces_after(&body.mesh, levels) > MOST_FACES {
        levels -= 1;
    }
    if levels == 0 {
        return match want {
            0 => Ok(()),
            _ => Err("rounding it off would make too many faces".into()),
        };
    }
    let simple = m.n("subdivType") == 1;
    let seams = without_walls(body);
    // Simple: the same faces, nothing rounded off.
    let mut sharp = match simple {
        true => select::all_edges(&body.mesh),
        false if m.n("flags") & 16 != 0 => body.creases.clone(),
        false => BTreeSet::new(),
    };
    // Where a wall was, the surface stays pinched.
    sharp.extend(seams);
    let run = |mesh: &Mesh| {
        let made = match simple {
            // Or told to stay with the points of the last round.
            true => subdivide::subdivide(mesh, levels, &sharp),
            _ if m.n("flags") & 64 != 0 => subdivide::subdivide(mesh, levels, &sharp),
            false => subdivide::subdivide_fully(mesh, levels, &sharp),
        };
        made.map_err(|_| {
            "three or more faces share an edge, so it cannot be rounded off".to_owned()
        })
    };
    let made = run(&body.mesh)?;
    // Everything else goes the way of the points: as points of the same mesh.
    let carry = |of: &dyn Fn(usize) -> [f64; 3]| -> Result<Vec<[f64; 3]>, String> {
        let mut other = body.mesh.clone();
        other.colors = Vec::new();
        (0..other.positions.len()).for_each(|i| other.positions[i] = of(i));
        Ok(run(&other)?.positions)
    };
    let mut shapes = Vec::new();
    for s in &body.shapes {
        shapes.push(carry(&|i| s[i])?);
    }
    if !body.weights.is_empty() {
        let mut out = vec![Vec::new(); made.positions.len()];
        for three in (0..body.groups.len() as u32).collect::<Vec<_>>().chunks(3) {
            let of = |i: usize, g: Option<&u32>| {
                let list: &Vec<(u32, f64)> = &body.weights[i];
                let found = g.and_then(|g| list.iter().find(|w| w.0 == *g));
                found.map_or(0.0, |w| w.1)
            };
            let used = |i: usize| three.iter().any(|g| of(i, Some(g)) > 0.0);
            if !(0..body.weights.len()).any(used) {
                continue;
            }
            let w = carry(&|i| [0, 1, 2].map(|k| of(i, three.get(k))))?;
            for (o, w) in out.iter_mut().zip(&w) {
                let list = three.iter().zip(w).filter(|w| *w.1 > 1e-4);
                o.extend(list.map(|(g, w)| (*g, *w)));
            }
        }
        body.weights = out;
    }
    body.shapes = shapes;
    body.creases.clear();
    body.bevels.clear();
    body.sharp.clear();
    body.mesh = made;
    Ok(())
}

/// `Arm.L` for `Arm.R` and the other way round.
fn other_side(name: &str) -> String {
    for (a, b) in [
        ("L", "R"),
        ("l", "r"),
        ("Left", "Right"),
        ("left", "right"),
        ("LEFT", "RIGHT"),
    ] {
        for (a, b) in [(a, b), (b, a)] {
            for sep in [".", "_", "-", " "] {
                if let Some(s) = name.strip_suffix(&format!("{sep}{a}")) {
                    return format!("{s}{sep}{b}");
                }
                if let Some(s) = name.strip_prefix(&format!("{a}{sep}")) {
                    return format!("{b}{sep}{s}");
                }
            }
            if let Some(s) = name.strip_prefix(a).filter(|_| a.len() > 1) {
                return format!("{b}{s}");
            }
        }
    }
    name.to_owned()
}

/// Turns the edges round an axis, like a lathe, and along it, like a screw.
fn screw(m: &At, body: &mut Body, others: &mut dyn Others) -> Result<(), String> {
    let steps = m.n("render_steps").clamp(1, 1024) as usize;
    let rounds = m.n("iter").clamp(1, 1000) as usize;
    let (angle, rise, flag) = (m.f("angle"), m.f("screw_ofs"), m.n("flag"));
    let axis = m.n("axis").clamp(0, 2) as usize;
    let about = m.go("ob_axis").map_or(DMat4::IDENTITY, |o| others.seen(&o));
    let back = about.inverse();
    let closed =
        rise.abs() < 1e-9 && (angle.abs() - std::f64::consts::TAU).abs() < 1e-5 && rounds == 1;
    let rows = if closed { steps } else { steps * rounds + 1 };

    // Every edge once, with the material of a face it is on.
    let mut lines: BTreeMap<Edge, usize> = body.wires.iter().map(|e| (*e, 0)).collect();
    for f in &body.mesh.faces {
        let n = f.indices.len();
        let slot = read_tag(f.tag.as_deref()).0;
        for i in 0..n {
            lines
                .entry(edge(f.indices[i], f.indices[(i + 1) % n]))
                .or_insert(slot);
        }
    }
    let np = body.mesh.positions.len();
    if np * rows > MOST_FACES || lines.len() * rows > MOST_FACES {
        return Err("it would make too many faces and was left out".into());
    }
    let points: Vec<DVec3> = (body.mesh.positions.iter())
        .map(|p| back.transform_point3(DVec3::from_array(*p)))
        .collect();
    let out = |p: DVec3| {
        let along = p[axis];
        ((p.length_squared() - along * along).max(0.0).sqrt(), along)
    };

    // Outlines one after the other, each edge going on from the last.
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); np];
    let ends: Vec<(Edge, usize)> = lines.into_iter().collect();
    for (i, (e, _)) in ends.iter().enumerate() {
        at[e.0 as usize].push(i);
        at[e.1 as usize].push(i);
    }
    let mut done = vec![false; ends.len()];
    let mut ways: Vec<(u32, u32, usize)> = Vec::new();
    let starts = (0..np).filter(|p| at[*p].len() == 1).chain(0..np);
    for start in starts {
        let from = ways.len();
        let mut p = start;
        while let Some(i) = at[p].iter().copied().find(|i| !done[*i]) {
            done[i] = true;
            let (e, slot) = ends[i];
            let q = if e.0 as usize == p { e.1 } else { e.0 };
            ways.push((p as u32, q, slot));
            p = q as usize;
        }
        // The outside is where the solid it goes round is not.
        let inside: f64 = (ways[from..].iter())
            .map(|(a, b, _)| {
                let ((r, y), (s, z)) = (out(points[*a as usize]), out(points[*b as usize]));
                (r * r + r * s + s * s) * (z - y)
            })
            .sum();
        let flat = inside.abs() < 1e-12;
        let turned = if flag & 2 != 0 {
            (flat || inside > 0.0) == (flag & 1 == 0)
        } else {
            // As the edges were drawn.
            let (a, b, _) = ways.get(from).copied().unwrap_or_default();
            (a > b) != (flag & 1 != 0)
        };
        if turned {
            ways[from..].iter_mut().for_each(|w| *w = (w.1, w.0, w.2));
        }
    }

    // Points on the axis, or as near to it as is asked for, stay one.
    let step = angle / steps as f64;
    let near = if flag & 256 != 0 {
        m.f("merge_dist")
    } else {
        0.0
    };
    let one: Vec<bool> = (points.iter())
        .map(|p| rise.abs() < 1e-9 && out(*p).0 <= near.max(1e-9))
        .collect();
    let turn: Vec<DMat4> = (0..rows)
        .map(|k| {
            let up = DVec3::AXES[axis] * rise * k as f64 / steps as f64;
            let q = DQuat::from_axis_angle(DVec3::AXES[axis], step * k as f64);
            about * DMat4::from_rotation_translation(q, up) * back
        })
        .collect();
    let mut index = vec![vec![0u32; np]; rows];
    let mut source = Vec::new();
    for (k, row) in index.iter_mut().enumerate() {
        for (i, to) in row.iter_mut().enumerate() {
            if k > 0 && one[i] {
                *to = i as u32;
            } else {
                *to = source.len() as u32;
                source.push((k, i));
            }
        }
    }
    let old = &body.mesh;
    let smooth = flag & 32 != 0;
    let mut made = Mesh {
        positions: source
            .iter()
            .map(|(k, i)| {
                turn[*k]
                    .transform_point3(DVec3::from_array(old.positions[*i]))
                    .to_array()
            })
            .collect(),
        ..Mesh::default()
    };
    if old.colors.len() == np {
        made.colors = source.iter().map(|(_, i)| old.colors[*i]).collect();
    }
    for k in 0..if closed { rows } else { rows - 1 } {
        let next = (k + 1) % rows;
        for (a, b, slot) in &ways {
            let (a, b) = (*a as usize, *b as usize);
            let mut face = vec![index[k][a], index[k][b], index[next][b], index[next][a]];
            face.dedup();
            if face.len() > 1 && face[0] == face[face.len() - 1] {
                face.pop();
            }
            if face.len() > 2 {
                made.faces.push(Face {
                    uvs: vec![[0.0; 2]; face.len()],
                    indices: face,
                    tag: Some(tag(*slot as i64, smooth)),
                });
            }
        }
    }
    for shape in &mut body.shapes {
        let moved = |(k, i): &(usize, usize)| {
            turn[*k]
                .transform_vector3(DVec3::from_array(shape[*i]))
                .to_array()
        };
        *shape = source.iter().map(moved).collect();
    }
    if !body.weights.is_empty() {
        body.weights = source
            .iter()
            .map(|(_, i)| body.weights[*i].clone())
            .collect();
    }
    body.wires.clear();
    body.creases.clear();
    body.bevels.clear();
    body.sharp.clear();
    body.mesh = made;
    Ok(())
}

fn mirror(m: &At, body: &mut Body, others: &mut dyn Others) -> Result<(), String> {
    let flag = m.n("flag");
    let near = match flag & 128 {
        0 => m.f("tolerance").max(1e-9),
        _ => 0.0,
    };
    let about = m
        .go("mirror_ob")
        .map_or(DMat4::IDENTITY, |o| others.seen(&o));
    for axis in 0..3 {
        if flag & (8 << axis) == 0 {
            continue;
        }
        if flag & (256 << axis) != 0 {
            // Cut in half first.
            let keep = if flag & (2048 << axis) != 0 {
                -1.0
            } else {
                1.0
            };
            let n = about
                .transform_vector3(DVec3::AXES[axis])
                .normalize_or_zero()
                * keep;
            let at = about.transform_point3(DVec3::ZERO);
            let Some(made) = cut::keep(&body.mesh, at, n, false) else {
                return Err("nothing of it is on the side that stays".into());
            };
            let _ = made_new(body, made);
        }
        let mut flip = DVec3::ONE;
        flip[axis] = -1.0;
        let over = about * DMat4::from_scale(flip) * about.inverse();
        let n = body.mesh.positions.len() as u32;
        // Points on the plane are shared.
        let mut to = Vec::new();
        let mut next = n;
        for p in &mut body.mesh.positions {
            let at = DVec3::from_array(*p);
            let gap = over.transform_point3(at).distance(at);
            if near > 0.0 && gap <= near {
                *p = ((over.transform_point3(at) + at) / 2.0).to_array();
                to.push(None);
            } else {
                to.push(Some(next));
                next += 1;
            }
        }
        let new: Vec<usize> = (0..n as usize).filter(|i| to[*i].is_some()).collect();
        let turned = |v: &[f64; 3]| over.transform_vector3(DVec3::from_array(*v)).to_array();
        let points: Vec<_> = new
            .iter()
            .map(|i| {
                over.transform_point3(DVec3::from_array(body.mesh.positions[*i]))
                    .to_array()
            })
            .collect();
        body.mesh.positions.extend(points);
        if !body.mesh.colors.is_empty() {
            let c: Vec<_> = new.iter().map(|i| body.mesh.colors[*i]).collect();
            body.mesh.colors.extend(c);
        }
        for s in &mut body.shapes {
            let more: Vec<_> = new.iter().map(|i| turned(&s[*i])).collect();
            s.extend(more);
        }
        if !body.weights.is_empty() {
            let place = |name: &String| body.groups.iter().position(|g| *g == other_side(name));
            let swap: Vec<u32> = (0..body.groups.len())
                .map(|g| if flag & 64 != 0 { place(&body.groups[g]).unwrap_or(g) } else { g } as u32)
                .collect();
            let of = |i: &usize| {
                let list = body.weights[*i].iter();
                list.map(|w| (*swap.get(w.0 as usize).unwrap_or(&w.0), w.1))
                    .collect::<Vec<_>>()
            };
            let more: Vec<_> = new.iter().map(of).collect();
            body.weights.extend(more);
        }
        let map = |i: u32| to[i as usize].unwrap_or(i);
        let uv = |u: &[f32; 2]| {
            let u0 = if flag & 2 != 0 { 1.0 - u[0] } else { u[0] };
            let u1 = if flag & 4 != 0 { 1.0 - u[1] } else { u[1] };
            [u0, u1]
        };
        let faces: Vec<Face> = body
            .mesh
            .faces
            .iter()
            // A face that lies in the plane would lie on itself.
            .filter(|f| f.indices.iter().any(|i| to[*i as usize].is_some()))
            .map(|f| Face {
                indices: f.indices.iter().rev().map(|i| map(*i)).collect(),
                uvs: f.uvs.iter().rev().map(uv).collect(),
                tag: f.tag.clone(),
            })
            .collect();
        body.mesh.faces.extend(faces);
        let both = |e: &BTreeSet<Edge>| {
            e.iter()
                .map(|(a, b)| edge(map(*a), map(*b)))
                .collect::<Vec<_>>()
        };
        let (creases, sharp) = (both(&body.creases), both(&body.sharp));
        let lines = body.wires.iter().map(|(a, b)| edge(map(*a), map(*b)));
        let lines: BTreeSet<Edge> = lines.chain(body.wires.iter().copied()).collect();
        body.wires = lines.into_iter().collect();
        if !body.thick.is_empty() {
            let more: Vec<_> = new.iter().map(|i| body.thick[*i]).collect();
            body.thick.extend(more);
        }
        body.creases.extend(creases);
        body.sharp.extend(sharp);
        let more: Vec<_> = body
            .bevels
            .iter()
            .map(|((a, b), w)| (edge(map(*a), map(*b)), *w))
            .collect();
        body.bevels.extend(more);
    }
    Ok(())
}

fn array(m: &At, body: &mut Body, others: &mut dyn Others) -> Result<(), String> {
    let b = body.mesh.local_bounds();
    let kind = m.n("offset_type");
    let mut by = DVec3::ZERO;
    if kind & 1 != 0 {
        by += DVec3::from_array(m.v("offset"));
    }
    if kind & 2 != 0 {
        by += DVec3::from_array(m.v("scale")) * (b.max - b.min);
    }
    let mut step = DMat4::from_translation(by);
    if let Some(o) = m.go("offset_ob").filter(|_| kind & 4 != 0) {
        step *= others.seen(&o);
    }
    let count = match m.n("fit_type") {
        0 => m.n("count"),
        1 if by.length() > 1e-9 => (m.f("length") / by.length() + 1e-6).floor() as i64 + 1,
        _ => return Err("copies along a curve are not known here; give a number of them".into()),
    };
    let count = count.clamp(1, MOST_COPIES);
    if body.mesh.faces.len() as i64 * count > MOST_FACES as i64 * 4 {
        return Err(format!("{count} copies would make too many faces"));
    }
    let mut at = vec![DMat4::IDENTITY];
    for i in 1..count as usize {
        at.push(at[i - 1] * step);
    }
    let uv = m.v::<2>("uv_offset");
    let one = body.clone();
    let n = one.mesh.positions.len() as u32;
    body.mesh = modify::repeat(&one.mesh, count as u32, |c, p| {
        at[c as usize].transform_point3(p)
    });
    for (i, f) in body.mesh.faces.iter_mut().enumerate() {
        let c = (i / one.mesh.faces.len()) as f64;
        for u in &mut f.uvs {
            *u = [u[0] + (uv[0] * c) as f32, u[1] - (uv[1] * c) as f32];
        }
    }
    for c in 1..count as u32 {
        body.weights.extend(one.weights.iter().cloned());
        for (s, o) in body.shapes.iter_mut().zip(&one.shapes) {
            let turned = |v: &[f64; 3]| at[c as usize].transform_vector3(DVec3::from_array(*v));
            s.extend(o.iter().map(|v| turned(v).to_array()));
        }
        let on = |e: &Edge| (e.0 + c * n, e.1 + c * n);
        body.creases.extend(one.creases.iter().map(on));
        body.sharp.extend(one.sharp.iter().map(on));
        body.bevels
            .extend(one.bevels.iter().map(|(e, w)| (on(e), *w)));
    }
    if m.n("flags") & 1 != 0 {
        let made = modify::weld(&body.mesh, m.f("merge_dist").max(1e-9));
        made_new(body, made)?;
    }
    match m.go("start_cap").or_else(|| m.go("end_cap")) {
        Some(_) => Err("the things at its ends were left out".into()),
        None => Ok(()),
    }
}

fn solidify(m: &At, body: &mut Body) -> Result<(), String> {
    let (thick, place, flag) = (m.f("offset"), m.f("offset_fac"), m.n("flag"));
    if thick == 0.0 {
        return Ok(());
    }
    let n = body.mesh.positions.len();
    // How far each point goes for one of thickness: along the mean normal, or further at
    // corners so that all walls are as thick.
    let ways: Vec<DVec3> = if flag & 2 != 0 {
        let s = modify::shell(&body.mesh, 1.0, -1.0);
        let at = |i: usize| DVec3::from_array(s.positions[i]);
        (0..n).map(|i| at(i) - at(i + n)).collect()
    } else {
        modify::normals(&body.mesh)
    };
    let (mut out, mut inn) = (thick * (place + 1.0) / 2.0, thick * (place - 1.0) / 2.0);
    // A thickness below nothing turns it over.
    let over = thick < 0.0;
    if over {
        std::mem::swap(&mut out, &mut inn);
    }
    let rim_only = flag & 64 != 0;
    let old = body.mesh.clone();
    let mut borders: BTreeMap<Edge, Vec<(u32, u32, usize)>> = BTreeMap::new();
    for (i, f) in old.faces.iter().enumerate() {
        for (k, &a) in f.indices.iter().enumerate() {
            let b = f.indices[(k + 1) % f.indices.len()];
            borders.entry(edge(a, b)).or_default().push((a, b, i));
        }
    }
    for (i, way) in ways.iter().enumerate().take(n) {
        let p = DVec3::from_array(old.positions[i]);
        body.mesh.positions[i] = (p + *way * out).to_array();
        body.mesh.positions.push((p + *way * inn).to_array());
    }
    let more = body.mesh.colors.clone();
    body.mesh.colors.extend(more);
    let more = body.weights.clone();
    body.weights.extend(more);
    for s in &mut body.shapes {
        let more = s.clone();
        s.extend(more);
    }
    let shifted = |t: &Option<String>, by: i64| {
        let (slot, smooth) = read_tag(t.as_deref());
        Some(tag(slot as i64 + by, smooth))
    };
    let mut faces = if rim_only {
        Vec::new()
    } else {
        old.faces.clone()
    };
    if !rim_only {
        faces.extend(old.faces.iter().map(|f| Face {
            indices: f.indices.iter().rev().map(|i| i + n as u32).collect(),
            uvs: f.uvs.iter().rev().copied().collect(),
            tag: shifted(&f.tag, m.n("mat_ofs")),
        }));
    }
    if flag & 1 != 0 {
        for (a, b, i) in borders.values().filter(|b| b.len() == 1).map(|b| b[0]) {
            let f = &old.faces[i];
            let uv = |v: u32| {
                let k = f.indices.iter().position(|i| *i == v);
                k.and_then(|k| f.uvs.get(k)).copied().unwrap_or([0.0; 2])
            };
            let k = n as u32;
            let (slot, _) = read_tag(f.tag.as_deref());
            faces.push(Face {
                indices: vec![b, a, a + k, b + k],
                uvs: vec![uv(b), uv(a), uv(a), uv(b)],
                tag: Some(tag(slot as i64 + m.n("mat_ofs_rim"), false)),
            });
            body.sharp.insert(edge(a, b));
            body.sharp.insert(edge(a + k, b + k));
        }
    }
    let k = n as u32;
    let both: Vec<_> = body.creases.iter().map(|e| (e.0 + k, e.1 + k)).collect();
    body.creases.extend(both);
    if flag & 32 != 0 {
        for f in &mut faces {
            f.indices.reverse();
            f.uvs.reverse();
        }
    }
    body.mesh.faces = faces;
    Ok(())
}

/// Takes out faces inside a body, as a mirrored half leaves one in the middle: all their edges
/// have two others already. Nobody sees them, and nothing can be rounded off with them there.
/// Gives back their edges.
fn without_walls(body: &mut Body) -> BTreeSet<Edge> {
    let all = select::edge_faces(&body.mesh);
    if all.values().all(|f| f.len() < 3) {
        return BTreeSet::new();
    }
    let round = |f: &Face| -> Vec<Edge> {
        let n = f.indices.len();
        (0..n)
            .map(|k| edge(f.indices[k], f.indices[(k + 1) % n]))
            .collect()
    };
    let wall = |f: &Face| {
        round(f)
            .iter()
            .all(|e| all.get(e).is_some_and(|f| f.len() == 3))
    };
    let (walls, rest): (Vec<Face>, Vec<Face>) = std::mem::take(&mut body.mesh.faces)
        .into_iter()
        .partition(wall);
    body.mesh.faces = rest;
    walls.iter().flat_map(round).collect()
}

fn bevels(m: &At, body: &mut Body) -> Result<(), String> {
    if m.n("affect_type") == 0 {
        return Err("bevels of points only are not known here".into());
    }
    without_walls(body);
    let limit = m.n("lim_flags");
    let sharp = |least: f64| -> BTreeSet<Edge> {
        let mesh = &body.mesh;
        let turn = |f: &[u32]| {
            mesh.face_normal(f[0] as usize)
                .angle_between(mesh.face_normal(f[1] as usize))
        };
        let all = select::edge_faces(mesh);
        let two = all.iter().filter(|(_, f)| f.len() == 2 && turn(f) > least);
        two.map(|(e, _)| *e).collect()
    };
    let edges = if limit & 16 != 0 {
        body.bevels.keys().copied().collect()
    } else if limit & 32 != 0 {
        return Err("bevels of a vertex group are not known here".into());
    } else if limit & 8 != 0 {
        sharp(m.f("bevel_angle").max(1e-3) - 1e-4)
    } else {
        sharp(1e-3)
    };
    if edges.is_empty() {
        return Ok(());
    }
    let weight = if limit & 16 != 0 {
        body.bevels.values().copied().fold(0.0, f64::max)
    } else {
        1.0
    };
    // As wide a strip as asked for between faces that meet squarely.
    let mut width = m.f("value")
        * weight
        * match m.n("val_flags") {
            1 => std::f64::consts::FRAC_1_SQRT_2,
            2 => std::f64::consts::SQRT_2,
            3 => return Err("a bevel in percent is not known here".into()),
            _ => 1.0,
        };
    let segments = m.n("res").clamp(1, 32) as u32;
    let straight = (m.f("profile") - 0.5).abs() > 0.3;
    for round in 0..5 {
        let Ok(mut made) = bevel::bevel(
            &body.mesh,
            &edges,
            width,
            if straight { 1 } else { segments },
        ) else {
            width *= 0.6;
            continue;
        };
        // The new faces get the material of the ones they are between.
        let whole: Vec<Option<String>> = body.mesh.faces.iter().map(|f| f.tag.clone()).collect();
        let (slot, smooth) = read_tag(whole.first().and_then(|t| t.as_deref()));
        let one = whole.iter().all(|t| *t == whole[0]);
        let near = (!one).then(|| {
            let centre = |f: &Face, m: &Mesh| {
                let sum: DVec3 = f
                    .indices
                    .iter()
                    .map(|i| DVec3::from_array(m.positions[*i as usize]))
                    .sum();
                (sum / f.indices.len() as f64).to_array()
            };
            let of: Vec<_> = body
                .mesh
                .faces
                .iter()
                .map(|f| centre(f, &body.mesh))
                .collect();
            let at: Vec<_> = made.faces.iter().map(|f| centre(f, &made)).collect();
            nearest(&of, &at)
        });
        for (i, f) in made.faces.iter_mut().enumerate() {
            if f.tag.as_deref() != Some("bevel") {
                continue;
            }
            f.tag = match (&near, m.n("mat")) {
                (_, k) if k >= 0 => Some(tag(k, smooth)),
                (Some(near), _) => whole[near[i]].clone(),
                _ => Some(tag(slot as i64, smooth)),
            };
        }
        let lost = made_new(body, made);
        return match round {
            0 => lost,
            _ => Err(format!("its bevel is {width:.3} wide; more does not fit")),
        };
    }
    Err("this bevel cannot be made: the mesh is open, or there is no room for it".into())
}

fn boolean(m: &At, body: &mut Body, others: &mut dyn Others) -> Result<(), String> {
    let op = match m.n("operation") {
        0 => csg::BoolOp::Intersection,
        1 => csg::BoolOp::Union,
        _ => csg::BoolOp::Difference,
    };
    let mut with: Vec<At> = m.go("object").into_iter().collect();
    if let (Some(c), 4) = (m.go("collection"), m.n("flag") & 4) {
        let all = c.list("gobject").into_iter().filter_map(|o| o.go("ob"));
        with = all.filter(|o| o.n("type") == 1).collect();
    }
    let mut tools = Vec::new();
    for o in &with {
        let to = others.seen(o);
        let Some(mut b) = others.body(o) else {
            continue;
        };
        for p in &mut b.mesh.positions {
            *p = to.transform_point3(DVec3::from_array(*p)).to_array();
        }
        if to.determinant() < 0.0 {
            for f in &mut b.mesh.faces {
                f.indices.reverse();
                f.uvs.reverse();
            }
        }
        b.mesh.colors.clear();
        tools.push(b.mesh);
    }
    if tools.is_empty() {
        return Err("the thing it cuts with is not there".into());
    }
    let kernel = csg::default_kernel().ok_or("this build has no booleans")?;
    body.mesh.colors.clear();
    let whole = |mesh| csg::Operand { mesh, tag: None };
    let tools: Vec<_> = tools.iter().map(whole).collect();
    match csg::boolean(kernel, op, whole(&body.mesh), &tools) {
        Ok(made) => made_new(body, made),
        Err(csg::CsgError::Empty) => {
            body.mesh.faces.clear();
            Ok(())
        }
        Err(csg::CsgError::NotClosed { .. }) => {
            Err("a boolean needs closed meshes, and one of these has openings".into())
        }
        Err(e) => Err(format!("the boolean failed: {e:?}")),
    }
}

/// Groups of nodes. The one that comes with Blender for smooth shading up to an angle is known.
fn by_nodes<'a>(
    object: &At<'a>,
    m: &At<'a>,
    body: &mut Body,
    others: &mut dyn Others,
) -> Result<(), String> {
    let name = m.go("node_group").map(|g| g.name()).unwrap_or_default();
    if name.contains("Smooth by Angle") || name.contains("Auto Smooth") {
        let set = m.sub("settings").and_then(|s| s.go("properties"));
        let inputs = set
            .and_then(|s| s.sub("data"))
            .map(|d| d.list("group"))
            .unwrap_or_default();
        // The angle is the first number with a point among the inputs.
        let angle = inputs.iter().find(|p| p.n("type") == 2 || p.n("type") == 8);
        let angle = angle
            .and_then(|p| p.sub("data"))
            .map_or(std::f64::consts::FRAC_PI_6, |d| match d.n("val") {
                v if v != 0 => f64::from(f32::from_bits(v as u32)),
                _ => std::f64::consts::FRAC_PI_6,
            });
        body.smooth_by = Some(angle.to_degrees().clamp(0.0, 180.0));
        return Ok(());
    }
    if body.curve == Some(false) {
        // The nodes get the line and not what the curve makes of it.
        body.mesh = Mesh::default();
        body.curve = Some(true);
    }
    let (made, notes) = nodes::run(object, m, Geo::of_body(body), others)
        .map_err(|e| format!("the geometry nodes '{name}' were left out: {e}"))?;
    take(body, made)?;
    match notes.is_empty() {
        true => Ok(()),
        false => Err(notes.into_iter().collect::<Vec<_>>().join("; ")),
    }
}
