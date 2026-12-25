//! Shapes from outlines, letters and raw polygons, noise, texture patterns, and scattering.

use super::super::{
    attach, finite, finite3, new_id, new_id_at, require, unit01, AssetLoader, Changes, Ctx,
};
use super::{in_range, insert_along, positive, single_node, MAX_PATTERN, OUT_OF_RANGE};
use crate::eval::Pose;
use crate::model::{Kind, Scene};
use engine3d_geometry::extrude::{contains, crossing, extrude, onto, tidy, Region, Rounding};
use engine3d_geometry::noise::{self, random, Map};
use engine3d_geometry::{sweep, text, unwrap, Face, Mesh};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DQuat, DVec2, DVec3};
use std::collections::HashMap;
use std::sync::Arc;

/// Most points in one outline, before and after smoothing (and in all holes together).
const MAX_OUTLINE: usize = 4000;
const MAX_VERTICES: usize = 200_000;
const MAX_TEXT: usize = 500;
/// Most copies one scatter makes.
const MAX_SCATTER: u32 = 5000;

fn invalid(cx: &Ctx, field: &str, id: &str, message: impl Into<String>) -> ErrorInfo {
    cx.err(ErrorCode::InvalidValue, field, message).with_id(id)
}

fn within(cx: &Ctx, field: &str, v: u32, max: u32, id: &str) -> Result<u32, ErrorInfo> {
    if (1..=max).contains(&v) {
        return Ok(v);
    }
    let m = format!("{field} must be 1..={max}, got {v}");
    Err(invalid(cx, field, id, m))
}

fn store(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    m: Mesh,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    if !in_range(&m) {
        return Err(invalid(cx, "", id, OUT_OF_RANGE));
    }
    insert_along(scene, id, m, None, ch);
    Ok(())
}

/// Pull regions into a solid, with rounded edges if asked for.
fn solid(
    cx: &Ctx,
    id: &str,
    regions: &[Region],
    depth: f64,
    bevel: Option<f64>,
    segments: Option<u32>,
) -> Result<Mesh, ErrorInfo> {
    let segments = within(cx, "bevel_segments", segments.unwrap_or(3), 16, id)?;
    let round = match bevel {
        Some(w) => Some(Rounding {
            width: positive(cx, "bevel", w, id)?,
            segments,
        }),
        None => None,
    };
    extrude(regions, depth, round).map_err(|most| {
        let m = format!("the bevel is too wide for the shape: at most about {most:.3e} m fits");
        invalid(cx, "bevel", id, m)
            .with_hint("It must be under half the depth and half the thinnest part.")
    })
}

pub fn mesh_extrude(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshExtrude,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let depth = positive(cx, "depth", o.depth, &o.id)?;
    let steps = within(cx, "steps", o.steps.unwrap_or(8), 64, &o.id)?;
    let smooth = o.smooth.unwrap_or(false);
    let mut total = 0;
    let mut line = |field: &str, pts: &[[f64; 2]]| -> Result<Vec<DVec2>, ErrorInfo> {
        for (i, v) in pts.iter().flatten().enumerate() {
            finite(cx, &format!("{field}/{}", i / 2), *v)?;
        }
        total += pts.len() * if smooth { steps as usize } else { 1 };
        if total > MAX_OUTLINE {
            let m = format!(
                "outline and holes may have {MAX_OUTLINE} points together, this has {total}"
            );
            return Err(invalid(cx, field, &o.id, m));
        }
        let mut l: Vec<DVec2> = pts.iter().map(|p| DVec2::from_array(*p)).collect();
        if smooth && l.len() >= 3 {
            l = sweep::outline(&l, steps).unwrap_or_default();
        }
        let l = if l.is_empty() { l } else { tidy(l) };
        if l.len() < 3 {
            return Err(invalid(
                cx,
                field,
                &o.id,
                "needs at least 3 different points",
            ));
        }
        Ok(l)
    };
    let outer = line("outline", &o.outline)?;
    let mut holes = Vec::new();
    for (i, h) in o.holes.iter().flatten().enumerate() {
        holes.push(line(&format!("holes/{i}"), h)?);
    }
    let name = |l: usize| match l {
        0 => "outline".to_owned(),
        l => format!("holes/{}", l - 1),
    };
    let lines: Vec<&[DVec2]> = std::iter::once(&outer)
        .chain(&holes)
        .map(|l| &l[..])
        .collect();
    if let Some((l, i)) = crossing(&lines) {
        let at = lines[l][i];
        let m = format!("the lines touch or cross near [{:.4}, {:.4}]", at.x, at.y);
        return Err(invalid(cx, &name(l), &o.id, m)
            .with_hint("Give the corners in order round the shape; holes must keep clear of it and of each other."));
    }
    for (i, h) in holes.iter().enumerate() {
        let other = |(j, g): (usize, &Vec<DVec2>)| j != i && contains(g, h[0]);
        let m = if !contains(&outer, h[0]) {
            "the hole lies outside the outline"
        } else if holes.iter().enumerate().any(other) {
            "the hole lies inside another hole"
        } else {
            continue;
        };
        return Err(invalid(cx, &name(i + 1), &o.id, m));
    }
    let axis = match o.axis {
        Some(p::Axis::X) => 0,
        Some(p::Axis::Y) => 1,
        _ => 2,
    };
    let m = solid(
        cx,
        &o.id,
        &[Region { outer, holes }],
        depth,
        o.bevel,
        o.bevel_segments,
    )?;
    let m = onto(m, axis);
    store(scene, cx, &o.id, m, ch)
}

pub fn mesh_text(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshText,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    if o.text.chars().count() > MAX_TEXT {
        let m = format!("text may have at most {MAX_TEXT} characters");
        return Err(invalid(cx, "text", &o.id, m));
    }
    let size = positive(cx, "size", o.size.unwrap_or(0.1), &o.id)?;
    let depth = positive(cx, "depth", o.depth.unwrap_or(size / 5.0), &o.id)?;
    let spacing = positive(cx, "line_spacing", o.line_spacing.unwrap_or(1.0), &o.id)?;
    let steps = within(cx, "steps", o.steps.unwrap_or(6), 32, &o.id)?;
    let own = match &o.font {
        Some(path) => Some(assets.load(path).map_err(|mut e| {
            e.path = Some(format!("/ops/{}/font", cx.index));
            e.op_index = Some(cx.index);
            e
        })?),
        None => None,
    };
    let align = match o.align {
        Some(p::TextAlign::Left) => text::Align::Left,
        Some(p::TextAlign::Right) => text::Align::Right,
        _ => text::Align::Center,
    };
    let font = own.as_deref().unwrap_or(text::FONT);
    let regions = text::text(&o.text, font, size, align, spacing, steps).map_err(|e| match e {
        text::TextError::BadFont(m) => {
            invalid(cx, "font", &o.id, format!("not a usable font file: {m}"))
        }
        text::TextError::Missing(c) => invalid(
            cx,
            "text",
            &o.id,
            format!("the font has no letters for: {c}"),
        )
        .with_hint("Leave them out, or give a `font` file that has them."),
        text::TextError::Blank => invalid(cx, "text", &o.id, "there is nothing to show"),
    })?;
    let m = solid(cx, &o.id, &regions, depth, o.bevel, o.bevel_segments)?;
    store(scene, cx, &o.id, m, ch)
}

pub fn mesh_polygons(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshPolygons,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let n = o.vertices.len();
    if n > MAX_VERTICES || o.faces.len() > 2 * MAX_VERTICES {
        let m = format!("at most {MAX_VERTICES} vertices and twice as many faces");
        return Err(invalid(cx, "vertices", &o.id, m));
    }
    for (i, v) in o.vertices.iter().enumerate() {
        finite3(cx, &format!("vertices/{i}"), *v)?;
    }
    if o.faces.is_empty() {
        return Err(invalid(cx, "faces", &o.id, "give at least one face"));
    }
    if o.tags.as_ref().is_some_and(|t| t.len() != o.faces.len()) {
        return Err(invalid(cx, "tags", &o.id, "give one tag per face"));
    }
    let mut faces = Vec::with_capacity(o.faces.len());
    for (i, f) in o.faces.iter().enumerate() {
        let field = format!("faces/{i}");
        if let Some(v) = f.iter().find(|&&v| v as usize >= n) {
            let m = format!(
                "there is no vertex {v}: they are numbered 0 to {}",
                n.max(1) - 1
            );
            return Err(invalid(cx, &field, &o.id, m));
        }
        let mut seen = f.clone();
        seen.sort_unstable();
        seen.dedup();
        if f.len() < 3 || f.len() > 1000 || seen.len() != f.len() {
            let m = "a face needs 3 to 1000 different vertices";
            return Err(invalid(cx, &field, &o.id, m));
        }
        faces.push(Face {
            indices: f.clone(),
            uvs: Vec::new(),
            tag: o.tags.as_ref().map(|t| t[i].clone()),
        });
    }
    let mut colors = Vec::new();
    if let Some(c) = &o.colors {
        if c.len() != n {
            return Err(invalid(cx, "colors", &o.id, "give one colour per vertex"));
        }
        for (i, c) in c.iter().enumerate() {
            for v in c {
                unit01(cx, &format!("colors/{i}"), *v)?;
            }
            colors.push(c.map(|v| v as f32));
        }
    }
    let m = Mesh {
        positions: o.vertices.clone(),
        faces,
        colors,
        smooth_deg: None,
    };
    store(scene, cx, &o.id, noise::unwrap(&m, 1.0), ch)?;
    let made = &scene.meshes[&o.id];
    if made.volume.is_some_and(|v| v < 0.0) {
        ch.warnings.push(format!(
            "mesh '{}' is inside out: list each face's vertices counter-clockwise seen from outside",
            o.id
        ));
    }
    Ok(())
}

pub fn mesh_displace(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshDisplace,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "source", &o.source, Kind::Mesh)?;
    let height = positive(cx, "height", o.height, &o.id)?;
    let src = &scene.meshes[&o.source];
    let b = src.local_bounds;
    let long = if b.is_empty() {
        1.0
    } else {
        (b.max - b.min).max_element()
    };
    let scale = positive(
        cx,
        "scale",
        o.scale.unwrap_or((long / 3.0).max(1e-9)),
        &o.id,
    )?;
    if long / scale > 1e6 {
        let m = "scale is more than a million times smaller than the mesh";
        return Err(invalid(cx, "scale", &o.id, m));
    }
    let detail = within(cx, "detail", o.detail.unwrap_or(4), 8, &o.id)?;
    let m = noise::displace(
        &src.mesh,
        height,
        scale,
        detail,
        o.kind == Some(p::NoiseKind::Ridged),
        o.along == Some(p::DisplaceAlong::Up),
        o.seed.unwrap_or(0).into(),
    );
    if src.mesh.positions.len() < 50 {
        ch.warnings.push(format!(
            "mesh '{}' has only {} points to move, so little of the noise shows: give the source more (mesh.plane divisions, mesh.subdivide)",
            o.id,
            src.mesh.positions.len()
        ));
    }
    super::physics_ops::warn_still(scene, &o.id, &o.source, ch);
    store(scene, cx, &o.id, m, ch)
}

const MAX_LAID_OUT: usize = 200_000;

/// Where the parts of a layout are.
fn places(id: &str, m: &Mesh) -> Option<String> {
    let l = unwrap::layout(m)?;
    let n = l.islands.len();
    let mut out = format!(
        "{id}: {n} part{} in a picture {:.3} m wide, at worst {:.2} times too large or small. In a 1000 x 1000 drawing (y down) they are at x, y, width, height:",
        if n == 1 { "" } else { "s" },
        l.metres,
        l.stretch
    );
    for (name, i) in unwrap::names(m, &l).iter().zip(&l.islands).take(16) {
        let (at, size) = (i.min * 1000.0, (i.max - i.min) * 1000.0);
        out += &format!(
            " {name} {:.0} {:.0} {:.0} {:.0};",
            at.x, at.y, size.x, size.y
        );
    }
    if n > 16 {
        out += &format!(" and {} smaller ones", n - 16);
    }
    Some(out.trim_end_matches(';').to_owned())
}

pub fn mesh_unwrap(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshUnwrap,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "source", &o.source, Kind::Mesh)?;
    let src = &scene.meshes[&o.source];
    let flat = o.islands || o.seams.is_some() || o.angle_deg.is_some() || o.stretch.is_some();
    let m = if flat {
        if o.tile.is_some() {
            let m = "tile repeats a picture over the surface, islands gives every part its own place: one of them";
            return Err(invalid(cx, "tile", &o.id, m));
        }
        let angle_deg = o.angle_deg.unwrap_or(66.0);
        if !(1.0..=180.0).contains(&angle_deg) {
            let m = format!("must be 1 to 180, got {angle_deg}");
            return Err(invalid(cx, "angle_deg", &o.id, &m));
        }
        let stretch = o.stretch.unwrap_or(1.5);
        if !(1.05..=10.0).contains(&stretch) {
            let m = format!("must be 1.05 to 10, got {stretch}");
            return Err(invalid(cx, "stretch", &o.id, &m));
        }
        if src.mesh.faces.len() > MAX_LAID_OUT {
            let m = format!(
                "{} faces are too many to lay out (at most {MAX_LAID_OUT}); node.bake lays out large things by itself",
                src.mesh.faces.len()
            );
            return Err(invalid(cx, "source", &o.id, &m));
        }
        let at = match &o.seams {
            Some(s) => super::select_edges(cx, "seams", &src.mesh, &src.tags, s)?,
            None => Default::default(),
        };
        let m = unwrap::islands(
            &src.mesh,
            &unwrap::Seams {
                at,
                angle_deg,
                stretch,
            },
        );
        ch.notes.extend(places(&o.id, &m));
        m
    } else {
        let tile = positive(cx, "tile", o.tile.unwrap_or(1.0), &o.id)?;
        let b = src.local_bounds;
        if !b.is_empty() && b.min.abs().max(b.max.abs()).max_element() / tile > 1e6 {
            let m = "tile is more than a million times smaller than the mesh";
            return Err(invalid(cx, "tile", &o.id, m));
        }
        noise::unwrap(&src.mesh, tile)
    };
    store(scene, cx, &o.id, m, ch)?;
    // Its points stay where they are.
    let redo = |m: &Mesh| Some(m.clone());
    super::physics_ops::carry_on(scene, cx, (&o.id, &o.source), redo, ch)
}

/// Bytes of the PNG a pattern describes.
pub fn pattern_png(cx: &Ctx, id: &str, o: &p::TexturePattern) -> Result<Vec<u8>, ErrorInfo> {
    use noise::Pattern as P;
    let kind = match o.kind {
        p::PatternKind::Checker => P::Checker,
        p::PatternKind::Stripes => P::Stripes,
        p::PatternKind::Dots => P::Dots,
        p::PatternKind::Tiles => P::Tiles,
        p::PatternKind::Bricks => P::Bricks,
        p::PatternKind::Wood => P::Wood,
        p::PatternKind::Planks => P::Planks,
        p::PatternKind::Marble => P::Marble,
        p::PatternKind::Noise => P::Noise,
        p::PatternKind::Cells => P::Cells,
    };
    let few = matches!(kind, P::Wood | P::Marble | P::Noise | P::Cells);
    let repeat = o.repeat.unwrap_or(if few { 1 } else { 4 });
    let repeat = within(cx, "pattern/repeat", repeat, 64, id)?;
    if matches!(kind, P::Checker) && repeat % 2 == 1 {
        let m = format!("a checker needs an even repeat to tile, got {repeat}");
        return Err(invalid(cx, "pattern/repeat", id, m));
    }
    let size = o.size.unwrap_or(1024);
    if !(16..=4096).contains(&size) {
        let m = format!("size must be 16..=4096, got {size}");
        return Err(invalid(cx, "pattern/size", id, m));
    }
    let colors = o
        .colors
        .clone()
        .unwrap_or_else(|| noise::default_colors(kind));
    let least = 2 + noise::has_joints(kind) as usize;
    if !(least..=8).contains(&colors.len()) {
        let m = format!(
            "this pattern needs {least} to 8 colours, got {}",
            colors.len()
        );
        return Err(invalid(cx, "pattern/colors", id, m));
    }
    for (i, v) in colors.iter().flatten().enumerate() {
        unit01(cx, &format!("pattern/colors/{}", i / 3), *v)?;
    }
    let map = match o.map {
        Some(p::PatternMap::Normal) => {
            let s = finite(cx, "pattern/strength", o.strength.unwrap_or(1.0))?;
            if !(0.0..=20.0).contains(&s) {
                let m = format!("strength must be 0 to 20, got {s}");
                return Err(invalid(cx, "pattern/strength", id, m));
            }
            Map::Normal(s)
        }
        Some(p::PatternMap::Roughness) => {
            let [a, b] = o.roughness.unwrap_or([0.4, 0.9]);
            let v = |v| unit01(cx, "pattern/roughness", v);
            Map::Roughness(v(a)?, v(b)?)
        }
        _ => Map::Color,
    };
    let rgb = noise::picture(kind, map, &colors, repeat, o.seed.unwrap_or(0).into(), size);
    Ok(noise::picture_png(&rgb, size))
}

/// Ground kept free: the triangles of some nodes seen from above, by square of a grid.
pub(super) struct Kept {
    tris: Vec<[DVec2; 3]>,
    squares: HashMap<[i64; 2], Vec<u32>>,
    side: f64,
    clear: f64,
}

impl Kept {
    pub(super) fn new(
        scene: &Scene,
        pose: &Pose,
        nodes: &[String],
        views: Vec<[DVec2; 3]>,
        clear: f64,
    ) -> Kept {
        let mut tris = views;
        for id in nodes {
            let Some(m) = &scene.nodes[id].mesh else {
                continue;
            };
            let mesh = &scene.meshes[m].mesh;
            let on = |i: u32| {
                let p = DVec3::from_array(mesh.positions[i as usize]);
                let p = pose.world[id].transform_point3(p);
                DVec2::new(p.x, p.z)
            };
            for t in super::physics_ops::triangles(mesh) {
                let t = t.map(on);
                if t.iter().all(|p| p.is_finite()) {
                    tris.push(t);
                }
            }
        }
        let all = tris.iter().flatten();
        let (a, b) = all.fold((DVec2::MAX, DVec2::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
        let side = if tris.is_empty() {
            1.0
        } else {
            ((b - a).max_element() / 200.0).max(clear).max(1e-6)
        };
        let mut squares: HashMap<[i64; 2], Vec<u32>> = HashMap::new();
        for (k, t) in tris.iter().enumerate() {
            let low = (t[0].min(t[1]).min(t[2]) - clear) / side;
            let high = (t[0].max(t[1]).max(t[2]) + clear) / side;
            for x in low.x.floor() as i64..=high.x.floor() as i64 {
                for z in low.y.floor() as i64..=high.y.floor() as i64 {
                    squares.entry([x, z]).or_default().push(k as u32);
                }
            }
        }
        Kept {
            tris,
            squares,
            side,
            clear,
        }
    }

    pub(super) fn holds(&self, p: DVec2) -> bool {
        let at = (p / self.side).floor();
        let Some(near) = self.squares.get(&[at.x as i64, at.y as i64]) else {
            return false;
        };
        near.iter().any(|k| {
            let t = &self.tris[*k as usize];
            let side = |k: usize| (t[(k + 1) % 3] - t[k]).perp_dot(p - t[k]);
            let s = [side(0), side(1), side(2)];
            let inside = s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0);
            let flat = (t[1] - t[0]).perp_dot(t[2] - t[0]).abs() < 1e-12;
            (inside && !flat)
                || (0..3).any(|k| {
                    let along = t[(k + 1) % 3] - t[k];
                    let far = (p - t[k]).dot(along) / along.length_squared().max(1e-18);
                    (p - t[k] - along * far.clamp(0.0, 1.0)).length() <= self.clear
                })
        })
    }
}

/// The ground a camera needs free for things that reach `wide` from their middle: what it sees up
/// to a third of the way to what it looks at, from there on narrower. What stands behind that stays.
fn view(cam: &crate::model::Camera, wide: f64) -> Vec<[DVec2; 3]> {
    let flat = |p: [f64; 3]| DVec2::new(p[0], p[2]);
    let (eye, to) = (flat(cam.eye), flat(cam.target));
    let long = (to - eye).length();
    let ahead = (to - eye).try_normalize().unwrap_or(DVec2::X);
    let side = ahead.perp();
    // For a picture of 16 by 9.
    let half = match cam.ortho_height {
        Some(h) => h / 2.0,
        None => (cam.vertical_fov_deg.to_radians() / 2.0).tan() * long / 3.0,
    } * 16.0
        / 9.0;
    let at = |far: f64, across: f64| [-1.0, 1.0].map(|s| eye + ahead * far + side * across * s);
    let rows = [
        at(-wide, wide),
        at(0.0, wide),
        at(long / 3.0, half + wide),
        at(long, wide),
    ];
    let quads = rows.windows(2);
    quads
        .flat_map(|w| [[w[0][0], w[0][1], w[1][1]], [w[0][0], w[1][1], w[1][0]]])
        .collect()
}

pub fn node_scatter(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodeScatter,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let src = single_node(scene, cx, &o.id, "scatters")?;
    require(scene, cx, "on", &o.on, Kind::Node)?;
    let count = within(
        cx,
        "count",
        o.count,
        MAX_SCATTER.min(MAX_PATTERN as u32),
        &o.id,
    )?;
    let Some(mesh) = scene.nodes[&o.on].mesh.clone() else {
        let m = format!("node '{}' has no mesh to spread over", o.on);
        return Err(invalid(cx, "on", &o.id, m));
    };
    // Its place must not depend on what is moved here.
    let mut up = Some(o.on.as_str());
    while let Some(n) = up {
        if n == o.id {
            let m = format!("node '{}' is, or belongs to, the node being spread", o.on);
            return Err(invalid(cx, "on", &o.id, m));
        }
        up = scene.nodes[n].parent.as_deref();
    }
    let [small, large] = o.scale.unwrap_or([1.0, 1.0]);
    let small = positive(cx, "scale", small, &o.id)?;
    let large = positive(cx, "scale", large, &o.id)?;
    if small > large {
        return Err(invalid(cx, "scale", &o.id, "give the smaller size first"));
    }
    let slope = finite(cx, "max_slope_deg", o.max_slope_deg.unwrap_or(60.0))?;
    if !(0.0..=180.0).contains(&slope) {
        let m = format!("max_slope_deg must be 0 to 180, got {slope}");
        return Err(invalid(cx, "max_slope_deg", &o.id, m));
    }
    let gap = finite(cx, "min_distance", o.min_distance.unwrap_or(0.0))?;
    if gap < 0.0 {
        return Err(invalid(cx, "min_distance", &o.id, "must be 0 or more"));
    }
    let between = match o.between_y {
        Some([a, b]) => {
            let (a, b) = (finite(cx, "between_y", a)?, finite(cx, "between_y", b)?);
            if a >= b {
                return Err(invalid(
                    cx,
                    "between_y",
                    &o.id,
                    "give the lower height first",
                ));
            }
            a..=b
        }
        None => f64::MIN..=f64::MAX,
    };
    let groves = match o.groves {
        Some(g) => Some(positive(cx, "groves", g, &o.id)?),
        None => None,
    };
    let sink = finite(cx, "sink", o.sink.unwrap_or(0.0))?;
    let clear = finite(cx, "clear", o.clear.unwrap_or(1.0))?;
    if clear < 0.0 {
        return Err(invalid(cx, "clear", &o.id, "must be 0 or more"));
    }
    let mut avoid = Vec::new();
    let mut cameras = Vec::new();
    for (i, a) in o.avoid.iter().enumerate() {
        let field = format!("avoid/{i}");
        if let Some(cam) = scene.cameras.get(a) {
            cameras.push(cam.clone());
            continue;
        }
        require(scene, cx, &field, a, Kind::Node)?;
        let below = super::physics_ops::subtree(scene, a);
        if below.contains(&o.id) {
            let m = format!("'{a}' is what is spread, or holds it");
            return Err(invalid(cx, &field, &o.id, m));
        }
        if below.contains(&o.on) {
            let m = format!("'{a}' is the ground itself, or holds it: nothing would be left");
            return Err(invalid(cx, &field, &o.id, m));
        }
        avoid.extend(below);
    }
    let ids: Vec<&str> = [Some(o.on.as_str()), src.parent.as_deref()]
        .into_iter()
        .flatten()
        .chain(avoid.iter().map(String::as_str))
        .collect();
    let pose = Pose::try_evaluate_nodes(scene, None, &ids).map_err(|mut e| {
        e.path = Some(format!("/ops/{}/on", cx.index));
        e.op_index = Some(cx.index);
        e
    })?;
    // The surface in the world, by area.
    let world = pose.world[&o.on];
    let draw = scene.meshes[&mesh].mesh.transformed(&world).to_draw_mesh();
    let level = slope.to_radians().cos() - 1e-9;
    let mut tris: Vec<([DVec3; 3], DVec3, f64)> = Vec::new();
    let mut area = 0.0;
    for t in draw.indices.chunks_exact(3) {
        let q = [0, 1, 2].map(|k| glam::Vec3::from_array(draw.positions[t[k] as usize]).as_dvec3());
        let n = (q[1] - q[0]).cross(q[2] - q[0]);
        let a = n.length() / 2.0;
        let (low, high) = (
            q[0].y.min(q[1].y).min(q[2].y),
            q[0].y.max(q[1].y).max(q[2].y),
        );
        let on = high >= *between.start() && low <= *between.end();
        if on && a > 0.0 && a.is_finite() && n.normalize().y >= level {
            area += a;
            tris.push((q, n.normalize(), area));
        }
    }
    if tris.is_empty() || !area.is_finite() {
        let m = format!(
            "node '{}' has no surface less steep than {slope} degrees{}",
            o.on,
            if o.between_y.is_some() {
                " between these heights"
            } else {
                ""
            }
        );
        return Err(
            invalid(cx, "on", &o.id, m).with_hint("Raise max_slope_deg, or widen between_y.")
        );
    }
    // How far a large one reaches to its sides.
    let wide = src.mesh.as_ref().map_or(0.0, |m| {
        let by = DVec3::from_array(src.local.scale).abs().max_element() * large;
        let far = |p: &[f64; 3]| p[0].hypot(p[2]);
        let points = &scene.meshes[m].mesh.positions;
        points.iter().map(far).fold(0.0, f64::max) * by
    });
    let views = cameras.iter().flat_map(|c| view(c, wide)).collect();
    let kept = Kept::new(scene, &pose, &avoid, views, clear);
    let to_parent = src
        .parent
        .as_ref()
        .map_or(glam::DMat4::IDENTITY, |p| pose.world[p].inverse());
    let (_, parent_turn, _) = to_parent.to_scale_rotation_translation();
    let base = DVec3::from_array(src.local.scale);
    let turn = DQuat::from_array(src.local.rotation);
    // How far the turned node reaches below its origin.
    let low = src
        .mesh
        .as_ref()
        .map(|m| {
            let points = &scene.meshes[m].mesh.positions;
            let y = |p: &[f64; 3]| (turn * (DVec3::from_array(*p) * base)).y;
            points.iter().map(y).fold(f64::INFINITY, f64::min)
        })
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let seed = o.seed.unwrap_or(0) as u64;
    let prefix = o.prefix.clone().unwrap_or_else(|| o.id.clone());
    let cell = |p: DVec3| (p / gap).floor().to_array().map(|v| v as i64);
    let mut taken: HashMap<[i64; 3], Vec<DVec3>> = HashMap::new();
    let mut placed = 0;
    let mut tries = 0i64;
    while placed < count && tries < count as i64 * 30 {
        tries += 1;
        let r = |k: i64| random([tries, k, 0], seed);
        let at = tris
            .partition_point(|t| t.2 < r(0) * area)
            .min(tris.len() - 1);
        let (q, n, _) = &tris[at];
        let (s, v) = (r(1).sqrt(), r(2));
        let p = q[0] * (1.0 - s) + q[1] * (s * (1.0 - v)) + q[2] * (s * v);
        if !between.contains(&p.y) {
            continue;
        }
        if groves.is_some_and(|g| noise::noise(p / g, seed ^ 0x9e0, None) < 0.08) {
            continue;
        }
        if kept.holds(DVec2::new(p.x, p.z)) {
            continue;
        }
        if gap > 0.0 {
            let c = cell(p);
            let near = (0..27).any(|k| {
                let c = [c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1];
                taken
                    .get(&c)
                    .is_some_and(|l| l.iter().any(|t| (*t - p).length() < gap))
            });
            if near {
                continue;
            }
            taken.entry(c).or_default().push(p);
        }
        let size = small + (large - small) * r(3);
        let spin = if o.spin.unwrap_or(true) { r(4) } else { 0.0 };
        let up = if o.align.unwrap_or(false) {
            *n
        } else {
            DVec3::Y
        };
        let stand = DQuat::from_rotation_arc(DVec3::Y, up)
            * DQuat::from_rotation_y(spin * std::f64::consts::TAU);
        let origin = p - up * (low * size + sink);
        let mut node = (*src).clone();
        node.local.translation = finite3(cx, "on", to_parent.transform_point3(origin).to_array())?;
        node.local.rotation = (parent_turn * stand * turn).normalize().to_array();
        node.local.scale = finite3(cx, "scale", (base * size).to_array())?;
        if placed == 0 {
            scene.nodes.insert(o.id.clone(), Arc::new(node));
            ch.update(&o.id);
        } else {
            let id = format!("{prefix}_{placed}");
            new_id_at(scene, cx, "prefix", &id)?;
            node.children = Vec::new();
            scene.nodes.insert(id.clone(), Arc::new(node));
            attach(scene, &id, src.parent.as_deref());
            ch.create(&id);
        }
        placed += 1;
    }
    if placed < count {
        ch.warnings.push(format!(
            "node.scatter '{}': only {placed} of {count} found room (min_distance {gap}{}{}{})",
            o.id,
            if o.between_y.is_some() {
                ", between_y"
            } else {
                ""
            },
            if o.avoid.is_empty() { "" } else { ", avoid" },
            if o.groves.is_some() { ", groves" } else { "" }
        ));
    }
    Ok(())
}
