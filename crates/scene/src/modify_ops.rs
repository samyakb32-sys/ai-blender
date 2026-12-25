//! `mesh.modify`: a list of changes to a whole mesh.

use super::super::{finite, finite3, new_id, require, suggest, Changes, Ctx};
use super::{in_range, insert_along, OUT_OF_RANGE};
use crate::model::{Kind, Scene};
use engine3d_geometry::cut;
use engine3d_geometry::expr::{compile, Fault, Program, Setting, Var, BATCH};
use engine3d_geometry::modify::{self, Deform};
use engine3d_geometry::path::Course;
use engine3d_geometry::Mesh;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DQuat, DVec3};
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
}

pub fn mesh_modify(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshModify,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "source", &o.source, Kind::Mesh)?;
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
    };
    let source = scene.meshes[&o.source].mesh.clone();
    let mesh = stack.run(&source, &o.steps)?;
    insert_along(scene, &o.id, mesh, None, ch);
    let redo = |m: &Mesh| stack.run(m, &o.steps).ok();
    super::physics_ops::carry_on(scene, cx, (&o.id, &o.source), redo, ch)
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
    let var = |name| Var {
        name,
        wide: true,
        wind: [DVec3::ZERO; 2],
    };
    let setting = Setting {
        lets: &BTreeMap::new(),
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

    fn run(&self, source: &Mesh, steps: &[p::ModifyStep]) -> Result<Mesh, ErrorInfo> {
        let mut m = source.clone();
        for (i, s) in steps.iter().enumerate() {
            let place = format!("steps/{i}");
            let shade = m.smooth_deg;
            m = self.step(&m, s, &place)?;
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
            S::Move { by } => {
                let field = field("by");
                let (program, along) = match formula(by, false) {
                    Ok(p) => (p, true),
                    Err(_) => {
                        let p = formula(by, true).map_err(|f| self.bad(&field, f.message))?;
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
