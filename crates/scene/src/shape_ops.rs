//! Smooth shapes: lathe, tube, subdivide and sculpt.

use super::super::{finite, finite3, new_id, require, Changes, Ctx, MAX_VALUE};
use super::{count, in_range, insert_along, positive, select_edges, OUT_OF_RANGE};
use crate::model::{Kind, Scene};
use engine3d_geometry::sculpt::{sculpt, Form, Part, SculptError};
use engine3d_geometry::subdivide::{faces_after, subdivide};
use engine3d_geometry::sweep::{self, SweepError};
use engine3d_geometry::Mesh;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DQuat, DVec3, EulerRot};
use std::collections::BTreeSet;

/// Most points in a profile or path.
const MAX_POINTS: usize = 1000;
/// Most faces one of these ops may make.
const MAX_FACES: usize = 2_000_000;
/// Most curve points in a lathe's outline (checking that it does not cross itself compares
/// them all).
const MAX_OUTLINE: usize = 8000;
/// Most sculpt parts, mirrored ones included.
const MAX_PARTS: usize = 256;
/// Most field evaluations for one sculpt (a few seconds on one core).
const SCULPT_BUDGET: u64 = 300_000_000;

fn invalid(cx: &Ctx, field: &str, id: &str, message: String) -> ErrorInfo {
    cx.err(ErrorCode::InvalidValue, field, message).with_id(id)
}

fn within(cx: &Ctx, field: &str, v: u32, min: u32, max: u32, id: &str) -> Result<u32, ErrorInfo> {
    if (min..=max).contains(&v) {
        return Ok(v);
    }
    let m = format!("{field} must be {min}..={max}, got {v}");
    Err(invalid(cx, field, id, m))
}

fn points(cx: &Ctx, field: &str, n: usize, id: &str) -> Result<(), ErrorInfo> {
    if (2..=MAX_POINTS).contains(&n) {
        return Ok(());
    }
    let m = format!("{field} needs 2 to {MAX_POINTS} points, got {n}");
    Err(invalid(cx, field, id, m))
}

fn not_negative(cx: &Ctx, field: &str, v: f64, id: &str) -> Result<f64, ErrorInfo> {
    let v = finite(cx, field, v)?;
    if v < 0.0 {
        let m = format!("must be 0 or more, got {v}");
        return Err(cx.err(ErrorCode::InvalidDimension, field, m).with_id(id));
    }
    Ok(v)
}

fn face_limit(cx: &Ctx, field: &str, faces: usize, id: &str) -> Result<(), ErrorInfo> {
    if faces <= MAX_FACES {
        return Ok(());
    }
    let m = format!("this would make about {faces} faces; the limit is {MAX_FACES}");
    Err(invalid(cx, field, id, m).with_hint("Use fewer steps."))
}

fn sweep_error(cx: &Ctx, e: SweepError, id: &str) -> ErrorInfo {
    let mut out = cx
        .err(ErrorCode::InvalidDimension, e.field, e.message)
        .with_id(id);
    if e.field == "wall" {
        out = out.with_hint("Use a thinner wall, or leave it out for a solid.");
    }
    out
}

fn store(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    mesh: Mesh,
    axis: Option<p::Axis>,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    if !in_range(&mesh) {
        return Err(invalid(cx, "", id, OUT_OF_RANGE.into()));
    }
    insert_along(scene, id, mesh, axis, ch);
    Ok(())
}

pub fn mesh_lathe(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshLathe,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    points(cx, "profile", o.profile.len(), &o.id)?;
    for (i, q) in o.profile.iter().enumerate() {
        for v in q {
            finite(cx, &format!("profile/{i}"), *v)?;
        }
    }
    let wall = match o.wall {
        Some(w) => Some(positive(cx, "wall", w, &o.id)?),
        None => None,
    };
    let segments = count(cx, "segments", o.segments.unwrap_or(48), 3, &o.id)?;
    let steps = within(cx, "steps", o.steps.unwrap_or(8), 1, 64, &o.id)?;
    let smooth = o.smooth.unwrap_or(true);
    let rows = o.profile.len() * if smooth { steps as usize } else { 1 };
    if rows > MAX_OUTLINE {
        let m = format!("points times steps must be at most {MAX_OUTLINE}, got {rows}");
        return Err(invalid(cx, "steps", &o.id, m));
    }
    face_limit(cx, "steps", rows * segments as usize * 2, &o.id)?;
    let mesh = sweep::lathe(&o.profile, wall, smooth, steps, segments)
        .map_err(|e| sweep_error(cx, e, &o.id))?;
    store(scene, cx, &o.id, mesh, o.axis, ch)
}

pub fn mesh_cushion(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshCushion,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let size = o.size.unwrap_or([0.45, 0.15, 0.45]);
    for v in size {
        positive(cx, "size", v, &o.id)?;
    }
    let square = finite(cx, "square", o.square.unwrap_or(0.6))?;
    if !(0.0..=1.0).contains(&square) {
        let m = format!("square must be 0 (round) to 1 (sharp corners), got {square}");
        return Err(invalid(cx, "square", &o.id, m));
    }
    let mesh = sweep::cushion(DVec3::from_array(size), square);
    store(scene, cx, &o.id, mesh, None, ch)
}

pub fn mesh_tube(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshTube,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    points(cx, "path", o.path.len(), &o.id)?;
    for (i, q) in o.path.iter().enumerate() {
        finite3(cx, &format!("path/{i}"), *q)?;
    }
    let radii = match &o.radius {
        p::TubeRadius::One(r) => vec![positive(cx, "radius", *r, &o.id)?; o.path.len()],
        p::TubeRadius::PerPoint(r) => {
            if r.len() != o.path.len() {
                let m = format!(
                    "radius has {} values for {} path points; give one each, or a single number",
                    r.len(),
                    o.path.len()
                );
                return Err(invalid(cx, "radius", &o.id, m));
            }
            for (i, r) in r.iter().enumerate() {
                not_negative(cx, &format!("radius/{i}"), *r, &o.id)?;
            }
            r.clone()
        }
    };
    let sides = count(cx, "sides", o.sides.unwrap_or(16), 3, &o.id)?;
    let steps = within(cx, "steps", o.steps.unwrap_or(8), 1, 64, &o.id)?;
    let smooth = o.smooth.unwrap_or(true);
    let rows = o.path.len() * if smooth { steps as usize } else { 1 } + sides as usize;
    face_limit(cx, "steps", rows * sides as usize, &o.id)?;
    let round = o.ends != Some(p::TubeEnds::Flat);
    let tube = sweep::tube(&o.path, &radii, smooth, steps, sides, round)
        .map_err(|e| sweep_error(cx, e, &o.id))?;
    if let Some(i) = tube.folds_at {
        ch.warnings.push(format!(
            "tube '{}' folds into itself near path point {i}: the bend there is tighter than \
             its radius. Use a smaller radius or spread the points out",
            o.id
        ));
    }
    store(scene, cx, &o.id, tube.mesh, None, ch)
}

pub fn mesh_subdivide(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshSubdivide,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "source", &o.source, Kind::Mesh)?;
    let levels = within(cx, "levels", o.levels.unwrap_or(2), 1, 6, &o.id)?;
    let src = scene.meshes[&o.source].clone();
    face_limit(cx, "levels", faces_after(&src.mesh, levels), &o.id)?;
    let sharp = match &o.sharp {
        Some(s) => {
            let e = select_edges(cx, "sharp", &src.mesh, &src.tags, s)?;
            if e.is_empty() {
                let m = "the selector matches no edges";
                return Err(cx.err(ErrorCode::EmptySelection, "sharp", m).with_id(&o.id));
            }
            e
        }
        None => BTreeSet::new(),
    };
    let mesh = subdivide(&src.mesh, levels, &sharp).map_err(|_| {
        cx.err(
            ErrorCode::UnsupportedGeometry,
            "source",
            "an edge of the source is shared by more than two faces, or its faces point in different directions",
        )
        .with_id(&o.source)
    })?;
    store(scene, cx, &o.id, mesh, None, ch)?;
    let redo = |m: &Mesh| subdivide(m, levels, &sharp).ok();
    super::physics_ops::carry_on(scene, cx, (&o.id, &o.source), redo, ch)
}

pub fn mesh_sculpt(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshSculpt,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let detail = within(cx, "detail", o.detail.unwrap_or(64), 8, 256, &o.id)?;
    if let Some(b) = o.blend {
        not_negative(cx, "blend", b, &o.id)?;
    }
    if o.parts.is_empty() || o.parts.len() > MAX_PARTS {
        let m = format!("give 1 to {MAX_PARTS} parts, got {}", o.parts.len());
        return Err(invalid(cx, "parts", &o.id, m));
    }
    let shade = |field: &str, c: [f64; 3]| {
        if c.iter().all(|v| (0.0..=1.0).contains(v)) {
            return Ok(c.map(|v| v as f32));
        }
        let m = "color must be linear RGB with values from 0 to 1".to_owned();
        Err(invalid(cx, field, &o.id, m))
    };
    let base = o.color.map_or(Ok([1.0; 3]), |c| shade("color", c))?;
    if o.parts[0].paint {
        let m = "the first part has nothing before it to paint".to_owned();
        return Err(invalid(cx, "parts/0/paint", &o.id, m));
    }
    if o.parts[0].carve {
        let m = "the first part has nothing before it to carve".to_owned();
        return Err(invalid(cx, "parts/0/carve", &o.id, m));
    }
    let mut parts: Vec<Part> = Vec::new();
    for (i, q) in o.parts.iter().enumerate() {
        let field = |f: &str| format!("parts/{i}/{f}");
        let at = DVec3::from_array(finite3(cx, &field("at"), q.at)?);
        let radius = match q.radius {
            p::PartRadius::One(r) => DVec3::splat(positive(cx, &field("radius"), r, &o.id)?),
            p::PartRadius::Axes(r) => {
                for v in r {
                    positive(cx, &field("radius"), v, &o.id)?;
                }
                DVec3::from_array(r)
            }
        };
        let form = match (q.to, &q.radius) {
            (Some(to), p::PartRadius::One(r)) => {
                if q.rotation_euler_deg.is_some() {
                    let m = "a limb points from `at` to `to`; it takes no rotation".to_owned();
                    return Err(invalid(cx, &field("rotation_euler_deg"), &o.id, m));
                }
                let to = DVec3::from_array(finite3(cx, &field("to"), to)?);
                let end = not_negative(cx, &field("to_radius"), q.to_radius.unwrap_or(*r), &o.id)?;
                Form::Limb(at, *r, to, end)
            }
            (Some(_), p::PartRadius::Axes(_)) => {
                let m = "a limb (with `to`) takes one radius, and `to_radius` for its other end";
                return Err(invalid(cx, &field("radius"), &o.id, m.to_owned()));
            }
            (None, _) => {
                if q.to_radius.is_some() {
                    let m = "to_radius needs `to`, the other end of the limb".to_owned();
                    return Err(invalid(cx, &field("to_radius"), &o.id, m));
                }
                let e = finite3(
                    cx,
                    &field("rotation_euler_deg"),
                    q.rotation_euler_deg.unwrap_or_default(),
                )?
                .map(f64::to_radians);
                Form::Ellipsoid(
                    at,
                    radius,
                    DQuat::from_euler(EulerRot::XYZ, e[0], e[1], e[2]),
                )
            }
        };
        let blend = match q.blend.or(o.blend.filter(|_| !q.paint)) {
            Some(b) => not_negative(cx, &field("blend"), b, &o.id)?,
            None if q.paint => 0.0,
            None => form.thinnest() * 0.5,
        };
        if q.paint && (q.carve || q.color.is_none()) {
            let m = "paint colours the surface: give it a color, and not carve".to_owned();
            return Err(invalid(cx, &field("paint"), &o.id, m));
        }
        let color = q.color.map(|c| shade(&field("color"), c)).transpose()?;
        let part = Part {
            color,
            paint: q.paint,
            form,
            blend,
            carve: q.carve,
            twin: None,
            chain: None,
        };
        let chain = parts.last().and_then(|last| part.follows(last));
        parts.push(Part { chain, ..part });
        if let Some(axis) = o.mirror.map(p::Axis::index) {
            let other = form.mirrored(axis);
            let (a, b) = (form.bounds(), other.bounds());
            let size = (a.max - a.min).max_element();
            let on_plane = match form {
                Form::Ellipsoid(c, _, _) => c[axis].abs() <= size * 1e-9,
                Form::Limb(a, _, b, _) => a[axis].abs().max(b[axis].abs()) <= size * 1e-9,
            };
            let same = (a.min - b.min)
                .abs()
                .max((a.max - b.max).abs())
                .max_element();
            if !(on_plane && same <= size * 1e-9) {
                parts[i].twin = Some(other);
            }
        }
    }
    let reach = parts.iter().fold(0.0f64, |m, q| {
        let b = q
            .twin
            .iter()
            .fold(q.form.bounds(), |b, t| b.union(&t.bounds()));
        m.max(b.min.abs().max(b.max.abs()).max_element())
            .max(q.blend)
    });
    if reach > MAX_VALUE {
        return Err(invalid(cx, "parts", &o.id, OUT_OF_RANGE.into()));
    }
    let s = sculpt(&parts, base, detail, SCULPT_BUDGET).map_err(|e| match e {
        SculptError::Empty => cx
            .err(ErrorCode::EmptyResult, "parts", "nothing is left of the shape")
            .with_id(&o.id)
            .with_hint("The carved parts remove everything, or it is thinner than a grid cell: raise detail."),
        SculptError::TooBig(n) => invalid(
            cx,
            "detail",
            &o.id,
            format!("this needs {n} distance samples; the limit is {SCULPT_BUDGET}"),
        )
        .with_hint("Lower detail, or split the shape into several meshes."),
        SculptError::TooCoarse => cx
            .err(
                ErrorCode::UnsupportedGeometry,
                "detail",
                "some walls or gaps are thinner than a grid cell",
            )
            .with_id(&o.id)
            .with_hint("Raise detail, or use a larger blend."),
    })?;
    let thin: BTreeSet<usize> = parts
        .iter()
        .enumerate()
        .filter(|(_, q)| q.form.thinnest() < s.cell)
        .map(|(i, _)| i)
        .collect();
    if !thin.is_empty() {
        ch.warnings.push(format!(
            "sculpt '{}': parts {thin:?} are thinner than the {:.2} mm grid and may be lost or \
             broken; raise detail (now {detail})",
            o.id,
            s.cell * 1000.0
        ));
    }
    if s.pieces > 1 {
        ch.warnings.push(format!(
            "sculpt '{}' has {} separate surfaces: some parts do not touch, or a carved part \
             is a closed hole inside",
            o.id, s.pieces
        ));
    }
    store(scene, cx, &o.id, s.mesh, None, ch)
}
