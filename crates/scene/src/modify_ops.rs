//! `mesh.modify`: a list of changes to a whole mesh.

use super::super::{finite, finite3, new_id, require, suggest, Changes, Ctx};
use super::decal_ops::spread;
use super::{in_range, insert_along, OUT_OF_RANGE};
use crate::model::{Kind, MeshAsset, Node, Scene, Shapes};
use engine3d_geometry::bridge;
use engine3d_geometry::brush;
use engine3d_geometry::cut;
use engine3d_geometry::expr::{compile, Fault, Program, Setting, Var, BATCH};
use engine3d_geometry::modify::{self, Deform};
use engine3d_geometry::path::Course;
use engine3d_geometry::quads;
use engine3d_geometry::{Face, Mesh};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DMat4, DQuat, DVec3};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const MAX_STEPS: usize = 64;
/// Most faces and points a step may leave.
const MAX_FACES: usize = 2_000_000;
/// Most faces the slower steps take.
const MAX_SLOW: usize = 1_000_000;

struct Stack<'a> {
    cx: &'a Ctx,
    id: &'a str,
    others: BTreeMap<String, Arc<Mesh>>,
    /// The points the last brush put in.
    born: RefCell<Option<brush::Born>>,
}

pub fn mesh_modify(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshModify,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let source = match (&o.source, &o.node) {
        (Some(s), None) => {
            require(scene, cx, "source", s, Kind::Mesh)?;
            s.clone()
        }
        (None, Some(n)) => {
            require(scene, cx, "node", n, Kind::Node)?;
            let m = format!("node '{n}' shows no mesh");
            let bad = || {
                let hint = "node.deform bends everything below a node as one.";
                let e = cx.err(ErrorCode::InvalidValue, "node", m).with_id(&o.id);
                e.with_hint(hint)
            };
            scene.nodes[n].mesh.clone().ok_or_else(bad)?
        }
        _ => {
            let m = "give the mesh to start from as `source`, or the `node` that wears it";
            return Err(cx.err(ErrorCode::InvalidValue, "source", m).with_id(&o.id));
        }
    };
    if !(1..=MAX_STEPS).contains(&o.steps.len()) {
        let m = format!("give 1 to {MAX_STEPS} steps, got {}", o.steps.len());
        return Err(cx.err(ErrorCode::InvalidValue, "steps", m).with_id(&o.id));
    }
    let mut others = BTreeMap::new();
    for (i, s) in o.steps.iter().enumerate() {
        if let p::ModifyStep::Wrap { onto, .. } = s {
            require(scene, cx, &format!("steps/{i}/onto"), onto, Kind::Mesh)?;
            others.insert(onto.clone(), scene.meshes[onto].mesh.clone());
        }
    }
    let stack = Stack {
        cx,
        id: &o.id,
        others,
        born: RefCell::default(),
    };
    let was = scene.meshes[&source].clone();
    let shapes = was.shapes.as_ref().filter(|_| o.node.is_some());
    let skin = match &o.node {
        Some(n) => scene.nodes[n].skin.clone(),
        None => None,
    };
    let mesh;
    let mut mixes = Vec::new();
    if shapes.is_some() || skin.is_some() {
        // Where each point was before, which tells what it goes along with.
        let mut from = was.mesh.positions.clone();
        mesh = stack.run(&was.mesh, &o.steps, Some(&mut from))?;
        let there = Mesh {
            positions: from,
            ..mesh.clone()
        };
        mixes = modify::mixes(&there, &was.mesh);
    } else {
        mesh = stack.run(&was.mesh, &o.steps, None)?;
    }
    if let Some(shapes) = shapes {
        let asset = MeshAsset::shaped(mesh, mixed(shapes, &mixes));
        scene.meshes.insert(o.id.clone(), asset);
        ch.create(&o.id);
    } else {
        insert_along(scene, &o.id, mesh, None, ch);
        let redo = |m: &Mesh| stack.run(m, &o.steps, None).ok();
        super::physics_ops::carry_on(scene, cx, (&o.id, &source), redo, ch)?;
    }
    let Some(n) = &o.node else { return Ok(()) };
    let mut node = Node::clone(&scene.nodes[n]);
    node.mesh = Some(o.id.clone());
    if let Some(old) = skin {
        let mut id = format!("{}_skin", o.id);
        while scene.kind_of(&id).is_some() {
            id.push('_');
        }
        let bent = spread(&scene.skins[&old], &mixes, scene.meshes[&o.id].hash.clone());
        scene.skins.insert(id.clone(), Arc::new(bent));
        ch.create_quietly(&id);
        node.skin = Some(id);
        let worn = scene
            .nodes
            .iter()
            .any(|(i, v)| i != n && v.skin.as_ref() == Some(&old));
        if !worn {
            scene.skins.remove(&old);
            ch.delete(&old);
        }
    }
    scene.nodes.insert(n.clone(), Arc::new(node));
    ch.update(n);
    Ok(())
}

/// Bends everything below a node as one.
pub fn node_deform(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodeDeform,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    use p::ModifyStep as S;
    require(scene, cx, "node", &o.node, Kind::Node)?;
    let bad = |field: &str, text: String| {
        let e = cx.err(ErrorCode::InvalidValue, field, text);
        e.with_id(&o.node)
    };
    if !(1..=MAX_STEPS).contains(&o.steps.len()) {
        let text = format!("give 1 to {MAX_STEPS} steps, got {}", o.steps.len());
        return Err(bad("steps", text));
    }
    for (i, s) in o.steps.iter().enumerate() {
        let whole = matches!(
            s,
            S::Bend { .. }
                | S::Twist { .. }
                | S::Taper { .. }
                | S::Lattice { .. }
                | S::Pull { .. }
                | S::Move { .. }
                | S::Follow { .. }
        );
        if !whole {
            let text = "several parts together can bend, twist, taper, lattice, pull, move and \
                        follow; other steps are for one mesh: mesh.modify";
            return Err(bad(&format!("steps/{i}/kind"), text.into()));
        }
    }
    // All parts in one mesh, each face with the number of its part before its tag.
    let mut parts: Vec<(String, Arc<MeshAsset>, DMat4)> = Vec::new();
    let mut todo = vec![(o.node.clone(), DMat4::IDENTITY)];
    while let Some((id, place)) = todo.pop() {
        let node = &scene.nodes[&id];
        for c in node.children.iter().rev() {
            todo.push((c.clone(), place * scene.nodes[c].local.matrix()));
        }
        let Some(mesh) = &node.mesh else { continue };
        let asset = scene.meshes[mesh].clone();
        if node.skin.is_some() || asset.shapes.is_some() || asset.moves.is_some() {
            let text = format!(
                "'{id}' has joints, named shapes or a mesh that moves: bend its mesh alone \
                 with mesh.modify"
            );
            return Err(bad("node", text));
        }
        if place.determinant().abs() < 1e-18 {
            return Err(bad("node", format!("'{id}' is scaled to nothing")));
        }
        parts.push((id, Arc::new(asset), place));
    }
    if parts.is_empty() {
        return Err(bad("node", "nothing below this node shows a mesh".into()));
    }
    let mut all = Mesh::default();
    let colored = parts.iter().any(|p| !p.1.mesh.colors.is_empty());
    for (k, (_, asset, place)) in parts.iter().enumerate() {
        let (m, first) = (&asset.mesh, all.positions.len() as u32);
        let to = |p: &[f64; 3]| place.transform_point3(DVec3::from_array(*p)).to_array();
        all.positions.extend(m.positions.iter().map(to));
        if colored {
            all.colors.extend(&m.colors);
            all.colors.resize(all.positions.len(), [1.0; 3]);
        }
        all.faces.extend(m.faces.iter().map(|f| Face {
            indices: f.indices.iter().map(|i| i + first).collect(),
            uvs: f.uvs.clone(),
            tag: Some(format!("{k}:{}", f.tag.as_deref().unwrap_or(""))),
        }));
    }
    let stack = Stack {
        cx,
        id: &o.node,
        others: BTreeMap::new(),
        born: RefCell::default(),
    };
    let all = stack.run(&all, &o.steps, None)?;
    let mut made: Vec<(Mesh, BTreeMap<u32, u32>)> = vec![Default::default(); parts.len()];
    for f in &all.faces {
        let tag = f.tag.as_deref().unwrap_or("");
        let (k, tag) = tag.split_once(':').unwrap_or(("0", tag));
        let (m, ids) = &mut made[k.parse::<usize>().unwrap_or(0)];
        let mut own = |i: &u32| {
            *ids.entry(*i).or_insert_with(|| {
                m.positions.push(all.positions[*i as usize]);
                m.colors.extend(all.colors.get(*i as usize));
                m.positions.len() as u32 - 1
            })
        };
        let indices = f.indices.iter().map(&mut own).collect();
        m.faces.push(Face {
            indices,
            uvs: f.uvs.clone(),
            tag: (!tag.is_empty()).then(|| tag.to_owned()),
        });
    }
    for ((id, asset, place), (mut m, _)) in parts.into_iter().zip(made) {
        let back = place.inverse();
        for p in &mut m.positions {
            *p = back.transform_point3(DVec3::from_array(*p)).to_array();
        }
        if asset.mesh.colors.is_empty() {
            m.colors.clear();
        }
        m.smooth_deg = asset.mesh.smooth_deg;
        let mut name = format!("{id}_deformed");
        while scene.kind_of(&name).is_some() {
            name.push('_');
        }
        scene.meshes.insert(name.clone(), MeshAsset::new(m));
        ch.create_quietly(&name);
        let mut node = Node::clone(&scene.nodes[&id]);
        node.mesh = Some(name);
        scene.nodes.insert(id.clone(), Arc::new(node));
        ch.update(&id);
    }
    Ok(())
}

/// The named shapes on a mesh whose points are these mixes of the old one's.
fn mixed(shapes: &Shapes, mixes: &[Option<modify::Mix>]) -> Shapes {
    let one = |by: &Vec<[f32; 3]>| {
        let of = |m: &Option<modify::Mix>| {
            let Some((of, share)) = m else {
                return [0.0; 3];
            };
            let at = |k: usize| DVec3::from_array(by[of[k] as usize].map(f64::from));
            let sum: DVec3 = (0..3).map(|k| at(k) * share[k]).sum();
            sum.as_vec3().to_array()
        };
        mixes.iter().map(of).collect()
    };
    let all = shapes.iter().map(|(name, by)| (name.clone(), one(by)));
    all.collect()
}

/// Runs a formula of `p` and `n` for every point.
fn work_out(program: &Program, at: &[DVec3], n: &[DVec3]) -> Vec<DVec3> {
    let mut room = Vec::new();
    let mut out = Vec::with_capacity(at.len());
    for (p, n) in at.chunks(BATCH).zip(n.chunks(BATCH)) {
        program.run(p.len(), &[p.to_vec(), n.to_vec()], &[], &mut room);
        out.extend((0..p.len()).map(|i| program.output(&room, 0, i)));
    }
    out
}

fn formula(text: &str, wide: bool) -> Result<Program, Fault> {
    formula_with(&BTreeMap::new(), text, wide)
}

fn formula_with(lets: &BTreeMap<String, String>, text: &str, wide: bool) -> Result<Program, Fault> {
    let var = |name| Var {
        name,
        wide: true,
        wind: [DVec3::ZERO; 2],
    };
    let setting = Setting {
        lets,
        vars: &[var("p"), var("n")],
        seed: 0,
        reach: None,
    };
    compile(&setting, &[("formula", text, wide)])
}

/// Axis and whether it is the positive side.
fn side(s: p::Side) -> (usize, bool) {
    match s {
        p::Side::PlusX => (0, true),
        p::Side::MinusX => (0, false),
        p::Side::PlusY => (1, true),
        p::Side::MinusY => (1, false),
        p::Side::PlusZ => (2, true),
        p::Side::MinusZ => (2, false),
    }
}

fn unit(axis: usize) -> DVec3 {
    [DVec3::X, DVec3::Y, DVec3::Z][axis]
}

impl Stack<'_> {
    fn bad(&self, field: &str, message: impl Into<String>) -> ErrorInfo {
        self.cx
            .err(ErrorCode::InvalidValue, field, message)
            .with_id(self.id)
    }

    fn positive(&self, field: &str, v: f64) -> Result<f64, ErrorInfo> {
        let v = finite(self.cx, field, v)?;
        if v > 0.0 {
            return Ok(v);
        }
        Err(self.bad(field, format!("must be above 0, got {v}")))
    }

    fn whole(&self, field: &str, v: u32, least: u32, most: u32) -> Result<u32, ErrorInfo> {
        if (least..=most).contains(&v) {
            return Ok(v);
        }
        Err(self.bad(field, format!("must be {least}..={most}, got {v}")))
    }

    /// `from`, if asked for, goes in as the points of the source and comes out as where on it
    /// each point of the result has its origin.
    fn run(
        &self,
        source: &Mesh,
        steps: &[p::ModifyStep],
        mut from: Option<&mut Vec<[f64; 3]>>,
    ) -> Result<Mesh, ErrorInfo> {
        let mut m = source.clone();
        for (i, s) in steps.iter().enumerate() {
            let place = format!("steps/{i}");
            let shade = m.smooth_deg;
            let before = std::mem::take(&mut m);
            m = self.step(&before, s, &place)?;
            let born = self.born.take();
            if let Some(from) = from.as_deref_mut() {
                let points = |m: &Mesh| m.faces.iter().map(|f| f.indices.len()).sum::<usize>();
                if let Some(born) = born {
                    for (a, b, t) in born {
                        let at = |i: u32| DVec3::from_array(from[i as usize]);
                        let mid = at(a).lerp(at(b), t).to_array();
                        from.push(mid);
                    }
                } else if from.len() != m.positions.len() || points(&before) != points(&m) {
                    let mixes = modify::mixes(&m, &before);
                    *from = mixes.iter().map(|x| modify::blend(from, x)).collect();
                }
            }
            m.smooth_deg = m.smooth_deg.or(shade);
            if m.faces.is_empty() {
                return Err(self.bad(&place, "nothing is left of the mesh after this step"));
            }
            let b = m.local_bounds();
            if (b.max - b.min).max_element() < 1e-9 {
                let text = "all points of the mesh are in one spot after this step";
                return Err(self.bad(&place, text));
            }
            if m.faces.len().max(m.positions.len()) > MAX_FACES {
                let text = format!("this makes more than {MAX_FACES} faces");
                return Err(self.bad(&place, text));
            }
            if !in_range(&m) {
                return Err(self.bad(&place, OUT_OF_RANGE));
            }
        }
        Ok(m)
    }

    /// Where a deformation starts and ends.
    fn span(
        &self,
        m: &Mesh,
        place: &str,
        axis: usize,
        from: Option<f64>,
        to: Option<f64>,
    ) -> Result<(f64, f64), ErrorInfo> {
        let b = m.local_bounds();
        let a = finite(
            self.cx,
            &format!("{place}/from"),
            from.unwrap_or(b.min[axis]),
        )?;
        let z = finite(self.cx, &format!("{place}/to"), to.unwrap_or(b.max[axis]))?;
        let least = (b.max - b.min).max_element() * 1e-6;
        if z - a > least.max(1e-9) {
            return Ok((a, z));
        }
        let text = format!(
            "nothing lies between {a} and {z}: along this axis the mesh runs from {} to {}",
            b.min[axis], b.max[axis]
        );
        Err(self.bad(place, text))
    }

    fn turn(&self, field: &str, deg: f64) -> Result<f64, ErrorInfo> {
        let deg = finite(self.cx, field, deg)?;
        if deg.abs() <= 3600.0 {
            return Ok(deg);
        }
        Err(self.bad(field, format!("must be -3600 to 3600, got {deg}")))
    }

    fn step(&self, m: &Mesh, s: &p::ModifyStep, place: &str) -> Result<Mesh, ErrorInfo> {
        use p::ModifyStep as S;
        let field = |f: &str| format!("{place}/{f}");
        let slow = || {
            let n = m.faces.len();
            if n <= MAX_SLOW {
                return Ok(());
            }
            Err(self.bad(
                place,
                format!("this step takes at most {MAX_SLOW} faces, not {n}"),
            ))
        };
        Ok(match s {
            S::Mirror { keep, at } => {
                let at = finite(self.cx, &field("at"), at.unwrap_or(0.0))?;
                let (axis, positive) = side(*keep);
                let out = modify::mirror(m, axis, at, positive);
                if out.faces.is_empty() {
                    let b = m.local_bounds();
                    let text = format!(
                        "nothing lies on that side of {at}: the mesh runs from {} to {}",
                        b.min[axis], b.max[axis]
                    );
                    return Err(self.bad(&field("keep"), text));
                }
                out
            }
            S::Bend {
                axis,
                toward,
                deg,
                from,
                to,
            } => {
                let axis = axis.index();
                let (across, positive) = side(*toward);
                if across == axis {
                    let text = "it cannot bend towards the axis it runs along: name another side";
                    return Err(self.bad(&field("toward"), text));
                }
                let deg = self.turn(&field("deg"), *deg)?;
                let span = self.span(m, place, axis, *from, *to)?;
                modify::deform(m, axis, span, Deform::Bend(deg, across, positive))
            }
            S::Twist {
                axis,
                deg,
                from,
                to,
            } => {
                let deg = self.turn(&field("deg"), *deg)?;
                let span = self.span(m, place, axis.index(), *from, *to)?;
                modify::deform(m, axis.index(), span, Deform::Twist(deg))
            }
            S::Taper {
                axis,
                scale,
                from,
                to,
            } => {
                let scale = finite(self.cx, &field("scale"), *scale)?;
                if scale < 0.0 {
                    let text = format!("must be 0 or more, got {scale}");
                    return Err(self.bad(&field("scale"), text));
                }
                let span = self.span(m, place, axis.index(), *from, *to)?;
                let out = modify::deform(m, axis.index(), span, Deform::Taper(scale));
                if scale > 0.0 {
                    out
                } else {
                    // What ends in a point is one point.
                    modify::weld(&out, near(&out))
                }
            }
            S::Lattice { grid, moves } => {
                if grid.iter().any(|n| !(2..=12).contains(n)) {
                    return Err(self.bad(&field("grid"), format!("2 to 12 each, got {grid:?}")));
                }
                if moves.is_empty() || moves.len() > 1000 {
                    return Err(self.bad(&field("moves"), "give 1 to 1000 moves"));
                }
                slow()?;
                let b = m.local_bounds();
                let n = grid.map(|n| n as usize);
                let index = |i: usize| [i % n[0], i / n[0] % n[1], i / n[0] / n[1]];
                let rest: Vec<DVec3> = (0..n.iter().product())
                    .map(|i| {
                        let q = index(i);
                        let part = |k: usize| q[k] as f64 / (n[k] - 1) as f64;
                        b.min + (b.max - b.min) * DVec3::new(part(0), part(1), part(2))
                    })
                    .collect();
                let mut cage = rest.clone();
                for (i, v) in moves.iter().enumerate() {
                    let name = |f: &str| field(&format!("moves/{i}/{f}"));
                    for (k, a) in v.at.iter().enumerate() {
                        if a.is_some_and(|a| a >= grid[k]) {
                            let text = format!(
                                "the cage has points 0 to {} along {}, got {}",
                                grid[k] - 1,
                                ["x", "y", "z"][k],
                                a.unwrap_or(0)
                            );
                            return Err(self.bad(&name("at"), text));
                        }
                    }
                    if v.by.is_none() && v.scale.is_none() {
                        return Err(self.bad(&field(&format!("moves/{i}")), "give `by` or `scale`"));
                    }
                    let by = DVec3::from_array(v.by.unwrap_or_default());
                    let scale = DVec3::from_array(v.scale.unwrap_or([1.0; 3]));
                    for k in 0..3 {
                        finite(self.cx, &name("by"), by[k])?;
                        finite(self.cx, &name("scale"), scale[k])?;
                    }
                    let meant = |i: &usize| {
                        let q = index(*i);
                        (0..3).all(|k| v.at[k].is_none_or(|a| a as usize == q[k]))
                    };
                    let those: Vec<usize> = (0..cage.len()).filter(meant).collect();
                    let sum: DVec3 = those.iter().map(|i| cage[*i]).sum();
                    let middle = sum / those.len() as f64;
                    for i in those {
                        cage[i] = middle + (cage[i] - middle) * scale + by;
                    }
                }
                let off: Vec<DVec3> = cage.iter().zip(&rest).map(|(a, b)| *a - *b).collect();
                modify::lattice(m, n, &off)
            }
            S::Shell { thickness, place } => {
                let thick = self.positive(&field("thickness"), *thickness)?;
                let place = match place {
                    None | Some(p::ShellPlace::Inside) => -1.0,
                    Some(p::ShellPlace::Outside) => 1.0,
                    Some(p::ShellPlace::Middle) => 0.0,
                };
                modify::shell(m, thick, place)
            }
            S::Wire { thickness } => {
                modify::wire(m, self.positive(&field("thickness"), *thickness)?)
            }
            S::Extrude {
                faces,
                depth,
                inset,
                each,
            } => {
                let picked = self.faces(m, faces, &field("faces"))?;
                let depth = finite(self.cx, &field("depth"), depth.unwrap_or(0.0))?;
                let inset = finite(self.cx, &field("inset"), inset.unwrap_or(0.0))?;
                if inset < 0.0 {
                    let text = format!("must be 0 or more, got {inset}");
                    return Err(self.bad(&field("inset"), text));
                }
                if depth == 0.0 && inset == 0.0 {
                    return Err(self.bad(place, "give a depth, an inset or both"));
                }
                modify::extrude_faces(m, &picked, inset, depth, each.unwrap_or(false)).map_err(
                    |f| {
                        let f = &m.faces[f];
                        let tag = f.tag.as_deref().unwrap_or("untagged");
                        let text = format!("too wide for a face there ({tag}): it would close up");
                        self.bad(&field("inset"), text)
                            .with_hint("It must be under half the width of what is drawn in.")
                    },
                )?
            }
            S::Cut {
                keep,
                at,
                across,
                open,
            } => {
                let (way, name) = match (keep, across) {
                    (p::CutKeep::One(_), Some(_)) => {
                        let text = "is for keep \"both\"; else `keep` tells the way";
                        return Err(self.bad(&field("across"), text));
                    }
                    (p::CutKeep::One(w), None) => (*w, "keep"),
                    (_, w) => (w.unwrap_or(p::CutWay::Side(p::Side::PlusY)), "across"),
                };
                let normal = match way {
                    p::CutWay::Side(s) => {
                        let (axis, positive) = side(s);
                        unit(axis) * if positive { 1.0 } else { -1.0 }
                    }
                    p::CutWay::Way(w) => {
                        let w = DVec3::from_array(finite3(self.cx, &field(name), w)?);
                        w.try_normalize()
                            .ok_or_else(|| self.bad(&field(name), "a direction cannot be zero"))?
                    }
                };
                let on = match (at, way) {
                    (Some(p::CutAt::Point(at)), _) => {
                        DVec3::from_array(finite3(self.cx, &field("at"), *at)?)
                    }
                    // A place on the axis, whichever side of it stays.
                    (Some(p::CutAt::Along(at)), p::CutWay::Side(_)) => {
                        normal.abs() * finite(self.cx, &field("at"), *at)?
                    }
                    (Some(p::CutAt::Along(at)), _) => normal * finite(self.cx, &field("at"), *at)?,
                    (None, _) => DVec3::ZERO,
                };
                if matches!(keep, p::CutKeep::Both(_)) {
                    if open.is_some() {
                        let text = "nothing is opened with keep \"both\"";
                        return Err(self.bad(&field("open"), text));
                    }
                    cut::split(m, on, normal)
                } else {
                    let out = cut::keep(m, on, normal, !open.unwrap_or(false));
                    out.ok_or_else(|| {
                        let b = m.local_bounds();
                        let text = format!(
                            "nothing lies on that side of the cut: the mesh runs from {} to {}",
                            b.min, b.max
                        );
                        self.bad(&field("keep"), text)
                    })?
                }
            }
            S::Fill => cut::fill_openings(m),
            S::Bridge {
                between,
                path,
                bow,
                middle,
                soft,
            } => {
                slow()?;
                let mut ends = [(); 2].map(|()| bridge::End::Faces(Default::default()));
                for (i, (to, e)) in ends.iter_mut().zip(between).enumerate() {
                    let here = field(&format!("between/{i}"));
                    *to = match e {
                        p::BridgeEnd::Faces(f) => bridge::End::Faces(self.faces(m, f, &here)?),
                        p::BridgeEnd::Spot { at, radius } => {
                            let at = finite3(self.cx, &format!("{here}/at"), *at)?;
                            let at = DVec3::from_array(at);
                            match radius {
                                None => bridge::End::Opening(at),
                                Some(r) => {
                                    let r = self.positive(&format!("{here}/radius"), *r)?;
                                    bridge::End::Round(at, r)
                                }
                            }
                        }
                    };
                }
                if path.len() > 100 {
                    return Err(self.bad(&field("path"), "give up to 100 places"));
                }
                let mut way = Vec::new();
                for (i, at) in path.iter().enumerate() {
                    let at = finite3(self.cx, &field(&format!("path/{i}")), *at)?;
                    way.push(DVec3::from_array(at));
                }
                let within = |name: &str, v: Option<f64>, or: Option<f64>, lo: f64, hi: f64| {
                    let Some(v) = v else { return Ok(or) };
                    let v = finite(self.cx, &field(name), v)?;
                    if (lo..=hi).contains(&v) {
                        return Ok(Some(v));
                    }
                    Err(self.bad(&field(name), format!("must be {lo} to {hi}, got {v}")))
                };
                let how = bridge::Bridge {
                    path: way,
                    bow: within("bow", *bow, None, 0.0, 10.0)?,
                    middle: within("middle", *middle, Some(1.0), 0.05, 20.0)?.unwrap_or(1.0),
                    soft: within("soft", *soft, Some(0.0), 0.0, 1e6)?.unwrap_or(0.0),
                };
                bridge::bridge(m, &ends, &how).map_err(|(end, text)| {
                    let end = end.map(|i| field(&format!("between/{i}")));
                    self.bad(end.as_deref().unwrap_or(place), text)
                })?
            }
            S::Pull {
                at,
                by,
                scale,
                reach,
            } => {
                let at = DVec3::from_array(finite3(self.cx, &field("at"), *at)?);
                if by.is_none() && scale.is_none() {
                    return Err(self.bad(place, "give `by`, `scale` or both"));
                }
                let by = finite3(self.cx, &field("by"), by.unwrap_or_default())?;
                let scale = finite(self.cx, &field("scale"), scale.unwrap_or(1.0))?;
                if !(0.0..=100.0).contains(&scale) {
                    let text = format!("must be 0 to 100, got {scale}");
                    return Err(self.bad(&field("scale"), text));
                }
                let reach = self.positive(&field("reach"), *reach)?;
                let out = cut::pull(m, at, DVec3::from_array(by), scale, reach);
                out.ok_or_else(|| {
                    let text = format!("no point of the mesh is within {reach} m of {at}");
                    self.bad(&field("reach"), text).with_hint(
                        "Reach farther, or give the mesh more points there: \
                         {\"kind\":\"cut\",\"keep\":\"both\",..} or mesh.subdivide first.",
                    )
                })?
            }
            S::Follow {
                axis,
                path,
                smooth,
                stretch,
            } => {
                let field = field("path");
                if path.len() > 1000 {
                    return Err(self.bad(&field, "must have at most 1000 points"));
                }
                for (i, p) in path.iter().enumerate() {
                    finite3(self.cx, &format!("{field}/{i}"), *p)?;
                }
                let way = Course::new(path, smooth.unwrap_or(true), 16);
                let way = way.filter(|w| w.length() > 1e-9);
                let way = way.ok_or_else(|| self.bad(&field, "needs two different points"))?;
                cut::follow(m, axis.index(), &way, stretch.unwrap_or(true))
            }
            S::Delete { faces } => modify::without(m, &self.faces(m, faces, &field("faces"))?),
            S::Shade { smooth_deg } => {
                let deg = finite(self.cx, &field("smooth_deg"), *smooth_deg)?;
                if !(0.0..=180.0).contains(&deg) {
                    let text = format!("must be 0 (every facet shows) to 180 (none), got {deg}");
                    return Err(self.bad(&field("smooth_deg"), text));
                }
                let mut out = m.clone();
                out.smooth_deg = Some(deg as f32);
                out
            }
            S::Tag { faces, name } => {
                let word = !name.is_empty() && name.len() <= 128;
                if !word || name == "all" || name.chars().any(char::is_control) {
                    let text = "a tag is a name of 1 to 128 characters, not \"all\"";
                    return Err(self.bad(&field("name"), text));
                }
                let mut out = m.clone();
                for i in self.faces(m, faces, &field("faces"))? {
                    out.faces[i].tag = Some(name.clone());
                }
                out
            }
            S::Repeat {
                count,
                step,
                axis,
                center,
                total_deg,
            } => {
                let count = self.whole(&field("count"), *count, 1, 100_000)?;
                if m.faces
                    .len()
                    .max(m.positions.len())
                    .saturating_mul(count as usize)
                    > MAX_FACES
                {
                    let text = format!("this makes more than {MAX_FACES} faces");
                    return Err(self.bad(&field("count"), text));
                }
                if let Some(step) = step {
                    if axis.is_some() || center.is_some() || total_deg.is_some() {
                        let text = "give a step, or an axis to go round, not both";
                        return Err(self.bad(&field("step"), text));
                    }
                    let step = DVec3::from_array(finite3(self.cx, &field("step"), *step)?);
                    modify::repeat(m, count, |i, p| p + step * f64::from(i))
                } else {
                    let Some(axis) = axis else {
                        return Err(
                            self.bad(place, "give a step [x, y, z], or an axis to go round")
                        );
                    };
                    let c = finite3(self.cx, &field("center"), center.unwrap_or_default())?;
                    let c = DVec3::from_array(c);
                    let total = self.turn(&field("total_deg"), total_deg.unwrap_or(360.0))?;
                    let gaps = if total.abs() >= 360.0 {
                        count
                    } else {
                        count - 1
                    };
                    let each = total.to_radians() / f64::from(gaps.max(1));
                    let axis = unit(axis.index());
                    modify::repeat(m, count, |i, p| {
                        c + DQuat::from_axis_angle(axis, each * f64::from(i)) * (p - c)
                    })
                }
            }
            S::Move { by, lets } => {
                let lets = lets.iter().map(|(k, v)| (k.clone(), v.text())).collect();
                let field = field("by");
                let (program, along) = match formula_with(&lets, by, false) {
                    Ok(p) => (p, true),
                    Err(_) => {
                        let p = formula_with(&lets, by, true)
                            .map_err(|f| self.bad(&field, f.message))?;
                        (p, false)
                    }
                };
                let at: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from_array(*p)).collect();
                let normals = modify::normals(m);
                let by = work_out(&program, &at, &normals);
                let mut out = m.clone();
                for (i, p) in out.positions.iter_mut().enumerate() {
                    let d = if along { normals[i] * by[i].x } else { by[i] };
                    *p = (at[i] + d).to_array();
                }
                out
            }
            S::Brush(b) => {
                slow()?;
                self.brush(m, b, place)?
            }
            S::Smooth { rounds } => {
                let rounds = self.whole(&field("rounds"), rounds.unwrap_or(10), 1, 200)?;
                slow()?;
                modify::smooth(m, rounds)
            }
            S::Decimate { ratio, triangles } => {
                slow()?;
                let target = match (ratio, triangles) {
                    (Some(r), None) if *r > 0.0 && *r <= 1.0 => {
                        (m.triangle_count() as f64 * r).ceil() as usize
                    }
                    (Some(r), None) => {
                        let text = format!("must be above 0 and at most 1, got {r}");
                        return Err(self.bad(&field("ratio"), text));
                    }
                    (None, Some(n)) => self.whole(&field("triangles"), *n, 4, u32::MAX)? as usize,
                    _ => return Err(self.bad(place, "give either a ratio or triangles")),
                };
                modify::decimate(m, target)
            }
            S::Remesh { detail } => {
                let detail = self.whole(&field("detail"), detail.unwrap_or(64), 8, 200)?;
                slow()?;
                if m.topology().boundary_edges > 0 {
                    return Err(self
                        .bad(place, "the mesh is open, so it has no inside to lay a skin round")
                        .with_hint("Add {\"kind\":\"shell\",\"thickness\":..} before it, or close the holes."));
                }
                modify::remesh(m, detail).ok_or_else(|| {
                    self.bad(
                        &field("detail"),
                        "too coarse for the thin parts of this mesh",
                    )
                    .with_hint("Use a higher detail.")
                })?
            }
            S::Quads {
                faces,
                crease_deg,
                symmetric,
            } => {
                let count = self.whole(&field("faces"), faces.unwrap_or(4000), 50, 100_000)?;
                let crease = finite(self.cx, &field("crease_deg"), crease_deg.unwrap_or(40.0))?;
                if !(5.0..=180.0).contains(&crease) {
                    let text = format!("crease_deg must be 5 to 180, got {crease}");
                    return Err(self.bad(&field("crease_deg"), text));
                }
                slow()?;
                let none = || self.bad(place, "the mesh has no surface to lay a skin on");
                let count = count as usize;
                let Some(axis) = symmetric.map(|a| a.index()) else {
                    return quads::quads(m, count, crease).ok_or_else(none);
                };
                let half = modify::half(m, axis, 0.0, true);
                let b = m.local_bounds();
                if half.faces.is_empty() || b.min[axis] > (b.max[axis] - b.min[axis]) * 0.1 {
                    let text = format!(
                        "the mesh does not lie on both sides of 0 along that axis: it runs from {} to {}",
                        b.min[axis], b.max[axis]
                    );
                    return Err(self
                        .bad(&field("symmetric"), text)
                        .with_hint("Move it there first, or leave symmetric out."));
                }
                let half = quads::quads(&half, count.div_ceil(2), crease).ok_or_else(none)?;
                modify::mirror(&half, axis, 0.0, true)
            }
            S::Weld { distance } => {
                let d = distance.unwrap_or_else(|| near(m));
                modify::weld(m, self.positive(&field("distance"), d)?.max(1e-12))
            }
            S::Wrap {
                onto,
                offset,
                reach,
            } => {
                let off = finite(self.cx, &field("offset"), offset.unwrap_or(0.0))?;
                let reach = match reach {
                    Some(r) => self.positive(&field("reach"), *r)?,
                    None => f64::INFINITY,
                };
                slow()?;
                modify::wrap(m, &self.others[onto], off, reach)
            }
        })
    }

    fn brush(&self, m: &Mesh, o: &p::BrushStep, place: &str) -> Result<Mesh, ErrorInfo> {
        use brush::{Brush as B, Trouble};
        use p::BrushKind as K;
        let field = |f: &str| format!("{place}/{f}");
        let b = m.local_bounds();
        let whole = (b.max - b.min).max_element();
        let kind = match o.brush {
            K::Clay => B::Clay,
            K::Crease => B::Crease,
            K::Inflate => B::Inflate,
            K::Flatten => B::Flatten,
            K::Smooth => B::Smooth,
            K::Pinch => B::Pinch,
            K::Scales => B::Scales,
            K::Pores => B::Pores,
            K::Wrinkles => B::Wrinkles,
            K::Cracks => B::Cracks,
            K::Dents => B::Dents,
            K::Lumps => B::Lumps,
        };
        let size = self.positive(&field("size"), o.size.unwrap_or(whole / 10.0))?;
        let mut paths = match &o.points {
            None => None,
            Some(p::BrushPaths::One(l)) => Some(vec![l.clone()]),
            Some(p::BrushPaths::Many(l)) => Some(l.clone()),
        };
        if paths.is_none() && matches!(kind, B::Clay | B::Crease | B::Flatten | B::Pinch) {
            let text = "this brush needs a stroke: points it goes through, near the surface";
            return Err(self.bad(&field("points"), text));
        }
        if let Some(paths) = &paths {
            let one = matches!(o.points, Some(p::BrushPaths::One(_)));
            if paths.is_empty() || paths.len() > 1000 {
                return Err(self.bad(&field("points"), "give 1 to 1000 strokes"));
            }
            for (k, l) in paths.iter().enumerate() {
                let here = match one {
                    true => field("points"),
                    false => format!("{place}/points/{k}"),
                };
                if l.is_empty() || l.len() > 1000 {
                    return Err(self.bad(&here, "a stroke has 1 to 1000 points"));
                }
                for (i, p) in l.iter().enumerate() {
                    finite3(self.cx, &format!("{here}/{i}"), *p)?;
                }
            }
        }
        let levels = matches!(kind, B::Flatten | B::Smooth | B::Pinch);
        if levels && o.height.is_some() {
            let text = "this brush has a strength (0 to 1), not a height";
            return Err(self.bad(&field("height"), text));
        }
        if !levels && o.strength.is_some() {
            let text = "this brush has a height in metres, not a strength";
            return Err(self.bad(&field("strength"), text));
        }
        let strength = finite(self.cx, &field("strength"), o.strength.unwrap_or(0.7))?;
        if !(0.0..=1.0).contains(&strength) {
            let text = format!("must be 0 to 1, got {strength}");
            return Err(self.bad(&field("strength"), text));
        }
        if o.grain.is_some() && !kind.is_pattern() {
            let text = "is for patterns: scales, pores, wrinkles, cracks, dents, lumps";
            return Err(self.bad(&field("grain"), text));
        }
        let usual = match paths {
            Some(_) => (whole / 30.0).min(size / 2.0),
            None => whole / 30.0,
        };
        let grain = self.positive(&field("grain"), o.grain.unwrap_or(usual))?;
        let height = o.height.unwrap_or(match kind {
            B::Crease => -size / 2.0,
            k if k.is_pattern() => grain / 4.0,
            _ => size / 3.0,
        });
        let height = finite(self.cx, &field("height"), height)?;
        let mut fine = if paths.is_some() {
            size / 7.0
        } else {
            whole / 60.0
        };
        if kind.is_pattern() {
            fine = fine.min(grain / 5.0);
        }
        let fine = self.positive(&field("fine"), o.fine.unwrap_or(fine))?;
        if let Some(axis) = o.mirror {
            let Some(paths) = &mut paths else {
                let text = "needs points: all over the mesh there is no other side";
                return Err(self.bad(&field("mirror"), text));
            };
            let mut other = paths.clone();
            for p in other.iter_mut().flatten() {
                p[axis.index()] *= -1.0;
            }
            paths.extend(other);
        }
        if o.around_axis.is_some() && o.around.is_none() {
            return Err(self.bad(&field("around_axis"), "say how often with `around`"));
        }
        if let Some(n) = o.around {
            let n = self.whole(&field("around"), n, 2, 1000)?;
            let Some(paths) = &mut paths else {
                return Err(self.bad(&field("around"), "needs points to repeat"));
            };
            let axis = unit(o.around_axis.map_or(1, |a| a.index()));
            let one = paths.clone();
            for k in 1..n {
                let turn = std::f64::consts::TAU * f64::from(k) / f64::from(n);
                let q = DQuat::from_axis_angle(axis, turn);
                let turned = |p: &p::Vec3| (q * DVec3::from_array(*p)).to_array();
                paths.extend(one.iter().map(|l| l.iter().map(turned).collect()));
            }
        }
        let picked = match &o.faces {
            Some(f) => Some(self.faces(m, f, &field("faces"))?),
            None => None,
        };
        let free = picked.as_ref().map(|p| |i: usize| p.contains(&i));
        let free = free.as_ref().map(|f| f as &dyn Fn(usize) -> bool);
        let work = brush::Work {
            brush: kind,
            size,
            height,
            strength,
            grain,
            taper: o.taper.unwrap_or(!kind.is_pattern()),
            fine,
            seed: o.seed.unwrap_or(1),
        };
        let done = brush::work(m, paths.as_deref(), &work, free, MAX_SLOW);
        let (mesh, born) = done.map_err(|t| match t {
            Trouble::Far(k, i, d) => {
                let at = match &o.points {
                    Some(p::BrushPaths::One(l)) => format!("points/{}", i % l.len().max(1)),
                    Some(p::BrushPaths::Many(l)) => format!("points/{}/{i}", k % l.len().max(1)),
                    None => "points".to_owned(),
                };
                let text = format!(
                    "this point is {} m away from the surface",
                    (d * 1e3).round() / 1e3
                );
                let hint = format!(
                    "Points are in the mesh's own coordinates; it reaches from {} to {}.",
                    b.min, b.max
                );
                self.bad(&field(&at), text).with_hint(hint)
            }
            Trouble::TooFine => {
                let text =
                    format!("this makes more than {MAX_SLOW} triangles, with sides of {fine} m");
                let hint = match (kind.is_pattern(), paths.is_some()) {
                    (true, _) => "Use a larger grain, or a larger `fine`.",
                    (_, true) => "Use a larger `fine`, a larger size or fewer strokes.",
                    _ => "Use a larger `fine`.",
                };
                self.bad(place, text).with_hint(hint)
            }
            Trouble::TooLong => {
                let text = "the strokes are too long for a brush of this size";
                self.bad(&field("size"), text)
            }
        })?;
        self.born.replace(Some(born));
        Ok(mesh)
    }

    fn faces(
        &self,
        m: &Mesh,
        by: &p::FaceSelector,
        field: &str,
    ) -> Result<BTreeSet<usize>, ErrorInfo> {
        let all = 0..m.faces.len();
        let out: BTreeSet<usize> = match by {
            p::FaceSelector::Tag(t) if t == "all" => all.collect(),
            p::FaceSelector::Tag(t) => {
                let tags = m.tags();
                if !tags.contains(t) {
                    let text = format!("no face has the tag '{t}'");
                    let mut e = self.cx.err(ErrorCode::UnknownTag, field, text);
                    e.candidates = suggest(t, tags.iter().map(String::as_str));
                    let hint = format!("The mesh's face tags are: {}.", tags.join(", "));
                    return Err(e.with_id(self.id).with_hint(hint));
                }
                all.filter(|&i| m.faces[i].tag.as_ref() == Some(t))
                    .collect()
            }
            p::FaceSelector::Facing { facing, within_deg } => {
                let (axis, positive) = side(*facing);
                let off = format!("{field}/within_deg");
                let off = finite(self.cx, &off, within_deg.unwrap_or(30.0))?;
                let way = unit(axis) * if positive { 1.0 } else { -1.0 };
                let least = off.clamp(0.0, 180.0).to_radians().cos() - 1e-9;
                all.filter(|&i| m.face_normal(i).dot(way) >= least)
                    .collect()
            }
            p::FaceSelector::Where { formula: text } => {
                let program = formula(text, false)
                    .map_err(|f| self.bad(&format!("{field}/where"), f.message))?;
                let middle = |i: usize| {
                    let f = &m.faces[i].indices;
                    let sum: DVec3 = f
                        .iter()
                        .map(|&i| DVec3::from_array(m.positions[i as usize]))
                        .sum();
                    sum / f.len() as f64
                };
                let at: Vec<DVec3> = all.clone().map(middle).collect();
                let n: Vec<DVec3> = all.clone().map(|i| m.face_normal(i)).collect();
                let v = work_out(&program, &at, &n);
                all.filter(|&i| v[i].x > 0.0).collect()
            }
            p::FaceSelector::Any(list) => {
                let mut out = BTreeSet::new();
                for (i, s) in list.iter().enumerate() {
                    out.extend(self.faces(m, s, &format!("{field}/{i}"))?);
                }
                out
            }
        };
        if out.is_empty() {
            let e = self
                .cx
                .err(ErrorCode::EmptySelection, field, "this selects no faces");
            return Err(e.with_id(self.id));
        }
        Ok(out)
    }
}

/// Points this close are one.
fn near(m: &Mesh) -> f64 {
    let b = m.local_bounds();
    if b.is_empty() {
        return 1e-9;
    }
    ((b.max - b.min).max_element() * 1e-6).max(1e-9)
}
