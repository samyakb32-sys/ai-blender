//! Stage 4 geometry ops: cylinder, bevel, boolean, patterns and import.

use super::skin_ops::normalise;
use super::MAX_TRACK_KEYS;
use super::{finite, finite3, new_id, new_id_at, require, set_trs, suggest, Changes, Ctx};
use crate::model::{
    Finish, Kind, Material, MeshAsset, Moves, Node, Scene, Skin, TextureAsset, Track, Trs,
    MAX_JOINTS, TICKS_PER_FRAME,
};
use crate::ops::{attach, AssetLoader};
use base64::Engine as _;
use copy_ops::{Tree, Way};
use engine3d_geometry::bevel::{bevel, BevelError};
use engine3d_geometry::csg::{self, BoolOp, CsgError};
use engine3d_geometry::{select, Mesh};
use engine3d_import::{self as import, Format};
use engine3d_protocol::{self as p, Axis, ErrorCode, ErrorInfo, Pattern};
use engine3d_protocol::{Interpolation, TrackPath};
use glam::{DMat4, DQuat, DVec3};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

#[path = "along_ops.rs"]
pub(super) mod along_ops;
#[path = "bake_ops.rs"]
pub(super) mod bake_ops;
#[path = "beast_ops.rs"]
mod beast_ops;
#[path = "bolt_ops.rs"]
pub(super) mod bolt_ops;
#[path = "break_ops.rs"]
pub(super) mod break_ops;
#[path = "city_ops.rs"]
pub(super) mod city_ops;
#[path = "copy_ops.rs"]
pub(super) mod copy_ops;
#[path = "creature_ops.rs"]
pub(super) mod creature_ops;
#[path = "decal_ops.rs"]
pub(super) mod decal_ops;
#[path = "draw_ops.rs"]
pub(super) mod draw_ops;
#[path = "flock_ops.rs"]
pub(super) mod flock_ops;
#[path = "follow_ops.rs"]
pub(super) mod follow_ops;
#[path = "formula_ops.rs"]
pub(super) mod formula_ops;
#[path = "gear_ops.rs"]
pub mod gear_ops;
#[path = "grass_ops.rs"]
pub(super) mod grass_ops;
#[path = "hair_ops.rs"]
pub(super) mod hair_ops;
#[path = "hold_ops.rs"]
pub(super) mod hold_ops;
#[path = "land_ops.rs"]
pub mod land_ops;
#[path = "liquid_ops.rs"]
pub(super) mod liquid_ops;
#[path = "loft_ops.rs"]
pub(super) mod loft_ops;
#[path = "make_ops.rs"]
pub(super) mod make_ops;
#[path = "modify_ops.rs"]
pub(super) mod modify_ops;
#[path = "motion_ops.rs"]
pub mod motion_ops;
#[path = "move_ops.rs"]
pub(super) mod move_ops;
#[path = "node_ops.rs"]
pub(super) mod node_ops;
#[path = "ocean_ops.rs"]
pub mod ocean_ops;
#[path = "paint_ops.rs"]
pub(super) mod paint_ops;
#[path = "part_ops.rs"]
pub(super) mod part_ops;
#[path = "particle_ops.rs"]
pub(super) mod particle_ops;
#[path = "perch_ops.rs"]
mod perch_ops;
#[path = "person_ops.rs"]
pub(super) mod person_ops;
#[path = "physics_ops.rs"]
pub(super) mod physics_ops;
#[path = "play_ops.rs"]
pub(super) mod play_ops;
#[path = "roam_ops.rs"]
mod roam_ops;
#[path = "rope_ops.rs"]
pub mod rope_ops;
#[path = "shape_ops.rs"]
pub(super) mod shape_ops;
#[path = "soft_ops.rs"]
pub(super) mod soft_ops;
#[path = "speak_ops.rs"]
pub(super) mod speak_ops;
#[path = "spot_ops.rs"]
mod spot_ops;
#[path = "stand_ops.rs"]
pub mod stand_ops;
#[path = "svg_ops.rs"]
pub(super) mod svg_ops;
#[path = "swing_ops.rs"]
pub(super) mod swing_ops;
#[path = "thing_ops.rs"]
pub(super) mod thing_ops;
#[path = "track_ops.rs"]
pub(super) mod track_ops;
#[path = "tread_ops.rs"]
pub(super) mod tread_ops;
#[path = "tree_ops.rs"]
pub(super) mod tree_ops;
#[path = "view_import.rs"]
mod view_import;
#[path = "volume_ops.rs"]
pub(super) mod volume_ops;

/// Most instances one pattern may create.
pub const MAX_PATTERN: usize = 10_000;
/// Most cylinder segments.
pub const MAX_SEGMENTS: u32 = 1024;
/// Most faces the placed operands of one boolean may have together.
pub const MAX_BOOLEAN_FACES: usize = 5_000_000;
/// Boolean results kept in the process-wide geometry cache.
const CACHE_ENTRIES: usize = 64;

const OUT_OF_RANGE: &str = "the mesh would reach beyond 1e12 m";

/// Every vertex finite and within [`super::MAX_VALUE`] of the origin on each axis.
fn in_range(mesh: &Mesh) -> bool {
    mesh.positions.iter().all(|p| super::in_range(p))
}

fn axis_vec(a: Axis) -> DVec3 {
    match a {
        Axis::X => DVec3::X,
        Axis::Y => DVec3::Y,
        Axis::Z => DVec3::Z,
    }
}

pub(super) fn mesh_cylinder(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshCylinder,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let radius = positive(cx, "radius", o.radius.unwrap_or(0.5), &o.id)?;
    let height = positive(cx, "height", o.height.unwrap_or(1.0), &o.id)?;
    let segments = o.segments.unwrap_or(32);
    if !(3..=MAX_SEGMENTS).contains(&segments) {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "segments",
                format!("segments must be 3..={MAX_SEGMENTS}, got {segments}"),
            )
            .with_id(&o.id));
    }
    let rings = o.rings.unwrap_or(1);
    if !(1..=MAX_SEGMENTS).contains(&rings) {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "rings",
                format!("rings must be 1..={MAX_SEGMENTS}, got {rings}"),
            )
            .with_id(&o.id));
    }
    let mesh = match o.top_radius {
        None => Mesh::cylinder_rings(radius, height, segments, rings),
        Some(t) => {
            let t = finite(cx, "top_radius", t)?;
            if t < 0.0 {
                return Err(cx
                    .err(
                        ErrorCode::InvalidDimension,
                        "top_radius",
                        format!("top_radius must be 0 (a cone) or positive, got {t}"),
                    )
                    .with_id(&o.id));
            }
            if (t - radius).abs() < 1e-12 {
                Mesh::cylinder_rings(radius, height, segments, rings)
            } else {
                Mesh::frustum(radius, t, height, segments, rings)
            }
        }
    };
    insert_along(scene, &o.id, mesh, o.axis, ch);
    Ok(())
}

/// Store a mesh built along +Y, turned so +Y lies along `axis`.
fn insert_along(scene: &mut Scene, id: &str, mut mesh: Mesh, axis: Option<Axis>, ch: &mut Changes) {
    match axis.unwrap_or(Axis::Y) {
        Axis::Y => {}
        // Rotate +Y onto the requested axis (top cap faces +axis).
        Axis::X => mesh = mesh.transformed(&DMat4::from_rotation_z(-std::f64::consts::FRAC_PI_2)),
        Axis::Z => mesh = mesh.transformed(&DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2)),
    }
    scene.meshes.insert(id.to_owned(), MeshAsset::new(mesh));
    ch.create(id);
}

fn count(cx: &Ctx, field: &str, v: u32, min: u32, id: &str) -> Result<u32, ErrorInfo> {
    if !(min..=MAX_SEGMENTS).contains(&v) {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                field,
                format!("{field} must be {min}..={MAX_SEGMENTS}, got {v}"),
            )
            .with_id(id));
    }
    Ok(v)
}

pub(super) fn mesh_sphere(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshSphere,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let radius = positive(cx, "radius", o.radius.unwrap_or(0.5), &o.id)?;
    let segments = count(cx, "segments", o.segments.unwrap_or(48), 3, &o.id)?;
    let rings = count(cx, "rings", o.rings.unwrap_or(24), 2, &o.id)?;
    insert_along(
        scene,
        &o.id,
        Mesh::uv_sphere(radius, segments, rings),
        None,
        ch,
    );
    Ok(())
}

pub(super) fn mesh_torus(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshTorus,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let radius = positive(cx, "radius", o.radius.unwrap_or(0.5), &o.id)?;
    let tube = positive(cx, "tube", o.tube.unwrap_or(0.15), &o.id)?;
    if tube >= radius {
        return Err(cx
            .err(
                ErrorCode::InvalidDimension,
                "tube",
                format!("tube ({tube}) must be smaller than radius ({radius}), or the ring intersects itself"),
            )
            .with_id(&o.id));
    }
    let segments = count(cx, "segments", o.segments.unwrap_or(48), 3, &o.id)?;
    let sides = count(cx, "sides", o.sides.unwrap_or(24), 3, &o.id)?;
    let mesh = Mesh::torus(radius, tube, segments, sides);
    insert_along(scene, &o.id, mesh, o.axis, ch);
    Ok(())
}

pub(super) fn mesh_plane(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshPlane,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let size = o.size.unwrap_or([1.0, 1.0]);
    let size = [
        positive(cx, "size", size[0], &o.id)?,
        positive(cx, "size", size[1], &o.id)?,
    ];
    let divisions = count(cx, "divisions", o.divisions.unwrap_or(1), 1, &o.id)?;
    insert_along(scene, &o.id, Mesh::plane(size, divisions), None, ch);
    Ok(())
}

fn positive(cx: &Ctx, field: &str, v: f64, id: &str) -> Result<f64, ErrorInfo> {
    let v = finite(cx, field, v)?;
    if v <= 0.0 {
        return Err(cx
            .err(
                ErrorCode::InvalidDimension,
                field,
                format!("{field} must be positive, got {v}"),
            )
            .with_id(id));
    }
    Ok(v)
}

/// Resolve an edge selector against `mesh`, with `field` as the error path.
pub(super) fn select_edges(
    cx: &Ctx,
    field: &str,
    mesh: &Mesh,
    tags: &[String],
    sel: &p::EdgeSelector,
) -> Result<BTreeSet<select::Edge>, ErrorInfo> {
    let check = |tag: &str, f: &str| -> Result<(), ErrorInfo> {
        if tags.iter().any(|t| t == tag) {
            return Ok(());
        }
        let mut e = cx.err(
            ErrorCode::UnknownTag,
            f,
            format!("no face has the tag '{tag}'"),
        );
        e.candidates = suggest(tag, tags.iter().map(String::as_str));
        if e.candidates.is_empty() {
            e.candidates = tags.to_vec();
        }
        Err(e.with_hint(format!("The mesh's face tags are: {}.", tags.join(", "))))
    };
    Ok(match sel {
        p::EdgeSelector::Tag(t) if t == "all" => select::all_edges(mesh),
        p::EdgeSelector::Tag(t) if t == "convex" || t == "concave" => {
            select::sharp(mesh, t == "concave")
        }
        p::EdgeSelector::Tag(t) => {
            check(t, field)?;
            select::around_tag(mesh, t)
        }
        p::EdgeSelector::Between { between } => {
            check(&between[0], &format!("{field}/between/0"))?;
            check(&between[1], &format!("{field}/between/1"))?;
            select::between(mesh, &between[0], &between[1])
        }
        p::EdgeSelector::Parallel { parallel } => select::parallel(mesh, axis_vec(*parallel)),
        p::EdgeSelector::Any(list) => {
            let mut out = BTreeSet::new();
            for (i, s) in list.iter().enumerate() {
                // A pair of tags inside a list is the edge between them.
                let pair = match s {
                    p::EdgeSelector::Any(l) => match &l[..] {
                        [p::EdgeSelector::Tag(a), p::EdgeSelector::Tag(b)] => {
                            Some(p::EdgeSelector::Between {
                                between: [a.clone(), b.clone()],
                            })
                        }
                        _ => None,
                    },
                    _ => None,
                };
                let s = pair.as_ref().unwrap_or(s);
                out.extend(select_edges(cx, &format!("{field}/{i}"), mesh, tags, s)?);
            }
            out
        }
    })
}

pub(super) fn mesh_bevel(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshBevel,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "source", &o.source, Kind::Mesh)?;
    let width = positive(cx, "width", o.width, &o.id)?;
    let segments = o.segments.unwrap_or(1);
    if !(1..=16).contains(&segments) {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "segments",
                "segments must be 1..=16",
            )
            .with_id(&o.id));
    }
    let src = scene.meshes[&o.source].clone();
    let edges = select_edges(cx, "edges", &src.mesh, &src.tags, &o.edges)?;
    if edges.is_empty() {
        return Err(cx
            .err(
                ErrorCode::EmptySelection,
                "edges",
                "the edge selector matched no edges",
            )
            .with_id(&o.source)
            .with_hint(format!(
                "Face tags on '{}': {}.",
                o.source,
                src.tags.join(", ")
            )));
    }
    let out = bevel(&src.mesh, &edges, width, segments).map_err(|e| {
        let code = match e {
            BevelError::TooWide { .. } => ErrorCode::InvalidDimension,
            BevelError::NoneSharp => ErrorCode::EmptySelection,
            BevelError::TooMany { .. } => ErrorCode::InvalidValue,
            _ => ErrorCode::UnsupportedGeometry,
        };
        let field = match e {
            BevelError::TooWide { .. } => "width",
            BevelError::NoneSharp => "edges",
            BevelError::TooMany { .. } => "segments",
            _ => "source",
        };
        cx.err(code, field, e.to_string()).with_id(&o.source)
    })?;
    if !src.mesh.colors.is_empty() {
        ch.warnings.push(lost_colors(&o.id, "bevel"));
    }
    physics_ops::warn_still(scene, &o.id, &o.source, ch);
    let mut out = out;
    out.smooth_deg = src.mesh.smooth_deg;
    scene.meshes.insert(o.id.clone(), MeshAsset::new(out));
    ch.create(&o.id);
    Ok(())
}

fn lost_colors(id: &str, op: &str) -> String {
    format!("mesh '{id}': a {op} does not keep the colours of a sculpt's parts; it is white")
}

/// Instance transforms of a pattern, in the parent (or result) frame.
fn pattern_matrices(cx: &Ctx, field: &str, pat: &Pattern) -> Result<Vec<DMat4>, ErrorInfo> {
    let too_many = |n: usize| {
        cx.err(
            ErrorCode::InvalidValue,
            field,
            format!("pattern has {n} instances; the limit is {MAX_PATTERN}"),
        )
    };
    match pat {
        Pattern::Linear { count, step } => {
            let step = DVec3::from_array(finite3(cx, &format!("{field}/step"), *step)?);
            let n = *count as usize;
            if n == 0 || n > MAX_PATTERN {
                return Err(if n == 0 {
                    cx.err(
                        ErrorCode::InvalidValue,
                        &format!("{field}/count"),
                        "count must be at least 1",
                    )
                } else {
                    too_many(n)
                });
            }
            Ok((0..n)
                .map(|i| DMat4::from_translation(step * i as f64))
                .collect())
        }
        Pattern::Grid {
            count,
            spacing,
            centered,
        } => {
            let spacing = DVec3::from_array(finite3(cx, &format!("{field}/spacing"), *spacing)?);
            if count.contains(&0) {
                return Err(cx.err(
                    ErrorCode::InvalidValue,
                    &format!("{field}/count"),
                    "every count must be at least 1",
                ));
            }
            let n = count
                .iter()
                .fold(1usize, |n, &c| n.saturating_mul(c as usize));
            if n > MAX_PATTERN {
                return Err(too_many(n));
            }
            let c = DVec3::new(count[0] as f64, count[1] as f64, count[2] as f64);
            let origin = if centered.unwrap_or(true) {
                -(c - 1.0) * 0.5 * spacing
            } else {
                DVec3::ZERO
            };
            let mut out = Vec::with_capacity(n);
            // X fastest, then Z, then Y: row-major on the ground plane, then layers.
            for y in 0..count[1] {
                for z in 0..count[2] {
                    for x in 0..count[0] {
                        let o = origin + DVec3::new(x as f64, y as f64, z as f64) * spacing;
                        out.push(DMat4::from_translation(o));
                    }
                }
            }
            Ok(out)
        }
        Pattern::Radial {
            count,
            axis,
            center,
            total_deg,
        } => {
            let n = *count as usize;
            if n == 0 || n > MAX_PATTERN {
                return Err(if n == 0 {
                    cx.err(
                        ErrorCode::InvalidValue,
                        &format!("{field}/count"),
                        "count must be at least 1",
                    )
                } else {
                    too_many(n)
                });
            }
            let total = finite(
                cx,
                &format!("{field}/total_deg"),
                total_deg.unwrap_or(360.0),
            )?;
            let c = DVec3::from_array(finite3(
                cx,
                &format!("{field}/center"),
                center.unwrap_or([0.0; 3]),
            )?);
            let ax = axis_vec(axis.unwrap_or(Axis::Y));
            // A full turn spreads copies evenly; a partial arc puts the last copy on its end.
            let full = (total.abs() - 360.0).abs() < 1e-9;
            let step = if full || n == 1 {
                total / n as f64
            } else {
                total / (n - 1) as f64
            };
            Ok((0..n)
                .map(|i| {
                    DMat4::from_translation(c)
                        * DMat4::from_axis_angle(ax, (step * i as f64).to_radians())
                        * DMat4::from_translation(-c)
                })
                .collect())
        }
        Pattern::Formula(of) => {
            if of.from.is_some() || of.to.is_some() {
                let m = "only copies made by node.pattern can move";
                return Err(cx.err(ErrorCode::InvalidValue, &format!("{field}/to"), m));
            }
            Ok(formula_ops::swarm(cx, "", field, of, 0, 30.0)?.first())
        }
        Pattern::Path {
            path,
            smooth,
            count,
            spacing,
            turn,
        } => along_ops::spots(cx, field, path, *smooth, *count, *spacing, *turn),
    }
}

fn operand_matrix(cx: &Ctx, field: &str, o: &p::Operand) -> Result<DMat4, ErrorInfo> {
    let mut trs = Trs::default();
    set_trs(
        cx,
        &mut trs,
        o.translation,
        o.rotation,
        o.rotation_euler_deg,
        o.rotation_axis_angle_deg,
        o.scale,
    )
    .map_err(|e| prefix_path(e, cx, field))?;
    Ok(trs.matrix())
}

/// Rewrite `/ops/i/x` to `/ops/i/{field}/x` for errors from shared helpers.
fn prefix_path(mut e: ErrorInfo, cx: &Ctx, field: &str) -> ErrorInfo {
    let head = format!("/ops/{}/", cx.index);
    if let Some(path) = &e.path {
        if let Some(rest) = path.strip_prefix(&head) {
            e.path = Some(format!("{head}{field}/{rest}"));
        }
    }
    e
}

/// What the operands of one boolean may still use, checked before copies are made.
struct Budget {
    operands: usize,
    faces: usize,
}

impl Budget {
    fn take(&mut self, n: usize, faces_each: usize) -> Result<(), String> {
        self.operands = self
            .operands
            .checked_sub(n)
            .ok_or(format!("too many operands; the limit is {MAX_PATTERN}"))?;
        self.faces = self
            .faces
            .checked_sub(n.saturating_mul(faces_each))
            .ok_or(format!(
                "the operands have too many faces together; the limit is {MAX_BOOLEAN_FACES}"
            ))?;
        Ok(())
    }
}

struct Placed {
    mesh: Mesh,
    tag: Option<String>,
}

fn place(
    scene: &Scene,
    cx: &Ctx,
    field: &str,
    o: &p::Operand,
    key: &mut blake3::Hasher,
    budget: &mut Budget,
) -> Result<Vec<Placed>, ErrorInfo> {
    require(scene, cx, &format!("{field}/mesh"), &o.mesh, Kind::Mesh)?;
    let asset = &scene.meshes[&o.mesh];
    let m = operand_matrix(cx, field, o)?;
    let instances = match &o.pattern {
        Some(pat) => pattern_matrices(cx, &format!("{field}/pattern"), pat)?,
        None => vec![DMat4::IDENTITY],
    };
    if !asset.topology.closed_manifold {
        return Err(cx
            .err(
                ErrorCode::UnsupportedGeometry,
                &format!("{field}/mesh"),
                format!("mesh '{}' is not closed; booleans need solids", o.mesh),
            )
            .with_id(&o.mesh)
            .with_hint(format!(
                "It has {} open edges (see inspect topology).",
                asset.topology.boundary_edges
            )));
    }
    budget
        .take(instances.len(), asset.mesh.faces.len())
        .map_err(|m| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.mesh))?;
    key.update(asset.hash.as_bytes());
    key.update(o.tag.as_deref().unwrap_or("\0").as_bytes());
    let mut out = Vec::with_capacity(instances.len());
    for p in instances {
        let world = p * m;
        for v in world.to_cols_array() {
            key.update(&v.to_le_bytes());
        }
        let mesh = asset.mesh.transformed(&world);
        if !in_range(&mesh) {
            return Err(cx
                .err(ErrorCode::InvalidValue, field, OUT_OF_RANGE)
                .with_id(&o.mesh));
        }
        out.push(Placed {
            mesh,
            tag: o.tag.clone(),
        });
    }
    Ok(out)
}

type Cache = Mutex<(VecDeque<String>, HashMap<String, MeshAsset>)>;

/// `E3_GEOMETRY_CACHE=off` disables the boolean result cache (benchmarks use it so
/// repeated identical trials measure the boolean, not a cache hit).
fn cache_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !matches!(
            std::env::var("E3_GEOMETRY_CACHE").as_deref(),
            Ok("off" | "0")
        )
    })
}

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(super) fn mesh_boolean(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshBoolean,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let kernel = csg::default_kernel().ok_or_else(|| {
        cx.err(
            ErrorCode::NotImplemented,
            "",
            "this build has no boolean kernel",
        )
        .with_hint("Build engine3d with the manifold or boolmesh feature.")
    })?;
    let op = match o.operation {
        p::BooleanOp::Union => BoolOp::Union,
        p::BooleanOp::Difference => BoolOp::Difference,
        p::BooleanOp::Intersection => BoolOp::Intersection,
    };
    if o.tools.is_empty() && !(op == BoolOp::Union && o.base.pattern.is_some()) {
        return Err(cx.err(ErrorCode::InvalidValue, "tools", "give at least one tool"));
    }
    // Cache key: kernel, operator version, operation and every placed input.
    let mut key = blake3::Hasher::new();
    key.update(format!("bool/1/{}/{}/{:?}", kernel.name(), kernel.version(), op).as_bytes());
    let mut budget = Budget {
        operands: MAX_PATTERN,
        faces: MAX_BOOLEAN_FACES,
    };
    let mut base = place(scene, cx, "base", &o.base, &mut key, &mut budget)?;
    if base.len() > 1 && op != BoolOp::Union {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            "base/pattern",
            "only a union may pattern its base",
        ));
    }
    let mut tools = Vec::new();
    for (i, t) in o.tools.iter().enumerate() {
        let field = format!("tools/{i}");
        tools.extend(place(scene, cx, &field, t, &mut key, &mut budget)?);
    }
    if base.iter().chain(&tools).any(|t| !t.mesh.colors.is_empty()) {
        ch.warnings.push(lost_colors(&o.id, "boolean"));
    }
    let key = key.finalize().to_hex().to_string();
    if let Some(hit) = cache_enabled()
        .then(|| cache().lock().ok().and_then(|c| c.1.get(&key).cloned()))
        .flatten()
    {
        scene.meshes.insert(o.id.clone(), hit);
        ch.create(&o.id);
        return Ok(());
    }
    // A patterned base becomes extra tools (union only, checked above).
    let first = base.remove(0);
    tools.splice(0..0, base);
    let tool_ops: Vec<csg::Operand> = tools
        .iter()
        .map(|t| csg::Operand {
            mesh: &t.mesh,
            tag: t.tag.as_deref(),
        })
        .collect();
    let result = csg::boolean(
        kernel,
        op,
        csg::Operand {
            mesh: &first.mesh,
            tag: first.tag.as_deref(),
        },
        &tool_ops,
    )
    .map_err(|e| match e {
        CsgError::Empty => cx
            .err(ErrorCode::EmptyResult, "", "the boolean result is empty")
            .with_id(&o.id)
            .with_hint("Check that the operands overlap (inspect their world bounds)."),
        CsgError::NotClosed { .. } | CsgError::Kernel(_) | CsgError::NoKernel => cx
            .err(ErrorCode::UnsupportedGeometry, "", e.to_string())
            .with_id(&o.id),
    })?;
    let mut result = result;
    result.smooth_deg = first.mesh.smooth_deg;
    let asset = MeshAsset::new(result);
    if let Some(mut c) = cache_enabled().then(|| cache().lock().ok()).flatten() {
        if c.0.len() >= CACHE_ENTRIES {
            if let Some(old) = c.0.pop_front() {
                c.1.remove(&old);
            }
        }
        c.0.push_back(key.clone());
        c.1.insert(key, asset.clone());
    }
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    Ok(())
}

/// A node that can be copied by itself: without children or a skin.
pub(super) fn node_pattern(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodePattern,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let tree = Tree::of(scene, cx, &o.id)?;
    if let Pattern::Formula(of) = &o.pattern {
        return node_swarm(scene, cx, o, of, &tree, ch);
    }
    let mats = pattern_matrices(cx, "pattern", &o.pattern)?;
    tree.room_for(cx, "pattern", mats.len())?;
    let prefix = o.prefix.clone().unwrap_or_else(|| o.id.clone());
    let mut all = vec![o.id.clone()];
    let mut first = None;
    for (i, m) in mats.iter().enumerate() {
        if i == 0 && *m == DMat4::IDENTITY {
            continue; // the original
        }
        let way = Way {
            at: *m,
            turn: m.to_scale_rotation_translation().1,
            scale: DVec3::ONE,
            flip: None,
        };
        if i == 0 && matches!(o.pattern, Pattern::Path { .. }) {
            // The original goes to the beginning of the path, once the others are made.
            first = Some(way);
            continue;
        }
        let id = format!("{prefix}_{i}");
        tree.copy(scene, cx, ("prefix", &id), &way, ch)?;
        all.push(id);
    }
    if let Some(way) = first {
        tree.shift(scene, cx, "pattern", &way)?;
        ch.update(&o.id);
    }
    if let Some(on) = &o.on {
        stand_ops::settle(scene, cx, &all, on, Some(0.0), ch)?;
        ch.update(&o.id);
    }
    Ok(())
}

/// Copies placed, turned and sized by formulas, and moved by them; the node is the first.
fn node_swarm(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodePattern,
    of: &p::FormulaPattern,
    tree: &Tree,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let play = of.from.is_some() || of.to.is_some();
    let from = of.from.unwrap_or(0);
    let to = of.to.unwrap_or(from.saturating_add(120));
    let shown = if play {
        if o.on.is_some() {
            let m = "copies that move by a formula cannot be stood on something as well";
            return Err(cx.err(ErrorCode::InvalidValue, "on", m).with_id(&o.id));
        }
        liquid_ops::frames(cx, &o.id, from, to, 1)? as usize
    } else {
        0
    };
    let fps = physics_ops::frames_per_second(scene);
    let swarm = formula_ops::swarm(cx, &o.id, "pattern", of, shown, fps)?;
    let prefix = o.prefix.clone().unwrap_or_else(|| o.id.clone());
    tree.room_for(cx, "pattern/count", of.count as usize)?;
    let old = tree.root.local;
    let t = DVec3::from_array(old.translation);
    let r = DQuat::from_array(old.rotation);
    let s = DVec3::from_array(old.scale);
    let mut all = Vec::new();
    let mut first = None;
    for i in 0..of.count as usize {
        let id = if i == 0 {
            o.id.clone()
        } else {
            format!("{prefix}_{i}")
        };
        let place = Trs {
            translation: (t + swarm.at[0][i]).to_array(),
            rotation: (swarm.turn[0][i] * r).normalize().to_array(),
            scale: (s * swarm.scale[0][i]).to_array(),
        };
        let way = Way::between(&old, &place);
        if i == 0 {
            first = Some(way);
        } else {
            tree.copy(scene, cx, ("prefix", &id), &way, ch)?;
        }
        all.push(id);
    }
    if let Some(way) = first {
        tree.shift(scene, cx, "pattern", &way)?;
        ch.update(&o.id);
    }
    for (i, id) in all.iter().enumerate() {
        if play {
            swarm.play(scene, (id, i), from, (t, r, s));
        }
    }
    if let Some(on) = &o.on {
        stand_ops::settle(scene, cx, &all, on, Some(0.0), ch)?;
        ch.update(&o.id);
    }
    Ok(())
}

/// Bytes of an import source plus a loader for files it references.
fn source_bytes(
    cx: &Ctx,
    path: &Option<String>,
    data: &Option<String>,
    assets: &dyn AssetLoader,
    id: Option<&str>,
) -> Result<Vec<u8>, ErrorInfo> {
    let tag = |e: ErrorInfo| match id {
        Some(id) => e.with_id(id),
        None => e,
    };
    match (path, data) {
        (Some(path), None) => assets.load(path).map_err(|mut e| {
            e.path = Some(format!("/ops/{}/path", cx.index));
            e.op_index = Some(cx.index);
            e
        }),
        (None, Some(d)) => base64::engine::general_purpose::STANDARD
            .decode(d.trim())
            .map_err(|e| {
                tag(cx.err(
                    ErrorCode::InvalidValue,
                    "data_base64",
                    format!("bad base64: {e}"),
                ))
            }),
        _ => Err(tag(cx.err(
            ErrorCode::InvalidValue,
            "",
            "give exactly one of `path` or `data_base64`",
        ))),
    }
}

fn import_format(
    cx: &Ctx,
    format: &Option<String>,
    path: &Option<String>,
    fallback: Option<Format>,
) -> Result<Format, ErrorInfo> {
    if let Some(f) = format {
        return Format::parse(f).ok_or_else(|| {
            cx.err(
                ErrorCode::InvalidValue,
                "format",
                format!("unknown format {f:?}"),
            )
            .with_hint(if f.eq_ignore_ascii_case("svg") {
                "A drawing becomes solids with model.svg."
            } else if f.eq_ignore_ascii_case("dxf") {
                "A DXF becomes a solid with part.create: {\"add\":\"drawing\",\"file\":\"plate.dxf\",\"height\":0.003}."
            } else {
                "Use obj, stl, ply, 3mf, gltf, glb, fbx, usd (also usda, usdc, usdz), blend, step or bvh."
            })
        });
    }
    let flat = |p: &str| p.to_ascii_lowercase().ends_with(".dxf");
    let fallback = fallback.filter(|_| !path.as_deref().is_some_and(flat));
    path.as_deref()
        .and_then(Format::from_path)
        .or(fallback)
        .ok_or_else(|| {
            cx.err(
                ErrorCode::InvalidValue,
                "format",
                "cannot tell the format; set `format`",
            )
            .with_hint(
                "obj, stl, ply, 3mf, gltf, glb, fbx, usd, blend, step or bvh; for an SVG use model.svg, for a DXF part.create with the shape `drawing`.",
            )
        })
}

fn relative_loader<'a>(
    assets: &'a dyn AssetLoader,
    path: &Option<String>,
) -> impl Fn(&str) -> Result<Vec<u8>, String> + 'a {
    let dir = path
        .as_deref()
        .and_then(|p| p.rsplit_once('/').map(|(d, _)| d.to_owned()));
    let inline = path.is_none();
    move |uri: &str| {
        if inline {
            return Err(format!(
                "'{uri}' is another file; a file given inline must hold all it needs"
            ));
        }
        let full = match &dir {
            Some(d) => format!("{d}/{uri}"),
            None => uri.to_owned(),
        };
        assets.load(&full).map_err(|e| e.message)
    }
}

pub(super) fn mesh_import(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshImport,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let format = import_format(cx, &o.format, &o.path, None)?;
    let scale = match (format, o.scale) {
        (Format::Stl, None) => {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    "scale",
                    "STL files have no units; give `scale` (metres per file unit)",
                )
                .with_id(&o.id)
                .with_hint("For example 0.001 when the file is in millimetres."))
        }
        (_, s) => positive(cx, "scale", s.unwrap_or(1.0), &o.id)?,
    };
    let m = import::unit_matrix(scale, o.up == Some(Axis::Z));
    if o.up == Some(Axis::X) {
        return Err(cx.err(ErrorCode::InvalidValue, "up", "up must be y or z"));
    }
    let bytes = source_bytes(cx, &o.path, &o.data_base64, assets, Some(&o.id))?;
    let loader = relative_loader(assets, &o.path);
    let name = o.path.as_deref().unwrap_or("");
    let parsed = match format {
        Format::Obj => import::obj::parse(&bytes, &m),
        Format::Stl => import::stl::parse(&bytes, &m),
        Format::Ply => import::ply::parse(&bytes, &m),
        // The file itself says how large it is, and Z is up unless told otherwise.
        Format::ThreeMf => {
            import::threemf::parse(&bytes, o.scale, o.up.is_none_or(|a| a == Axis::Z))
        }
        _ => import::read_scene(format, &bytes, name, &loader)
            .map(|d| import::document::flatten(&d, &m)),
    }
    .map_err(|e| {
        let field = if o.path.is_some() {
            "path"
        } else {
            "data_base64"
        };
        cx.err(
            ErrorCode::InvalidValue,
            field,
            format!("{} import failed: {e}", format.name()),
        )
        .with_id(&o.id)
    })?;
    if !in_range(&parsed.mesh) {
        return Err(cx
            .err(ErrorCode::InvalidValue, "scale", OUT_OF_RANGE)
            .with_id(&o.id));
    }
    if parsed.mesh.faces.is_empty() {
        return Err(cx
            .err(ErrorCode::EmptyResult, "", "the file has no faces")
            .with_id(&o.id));
    }
    ch.warnings.extend(
        parsed
            .warnings
            .into_iter()
            .map(|w| format!("mesh.import '{}': {w}", o.id)),
    );
    scene
        .meshes
        .insert(o.id.clone(), MeshAsset::new(parsed.mesh));
    ch.create(&o.id);
    Ok(())
}

/// A name from a file as an ID part of at most `room` bytes: control characters dropped,
/// the end cut if it does not fit, and `unnamed` when nothing is left.
fn usable_name(name: &str, room: usize) -> String {
    let mut out = String::new();
    for c in name.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > room {
            break;
        }
        out.push(c);
    }
    if out.is_empty() {
        out.push_str("unnamed");
    }
    out
}

pub(super) fn scene_import(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::SceneImport,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    let format = import_format(cx, &o.format, &o.path, Some(Format::Glb))?;
    let simple = format.one_mesh();
    for (name, given) in [("scale", o.scale.is_some()), ("up", o.up.is_some())] {
        if given && !simple {
            let text = format!("{} files say this themselves", format.name());
            let e = cx.err(ErrorCode::InvalidValue, name, text);
            return Err(e.with_hint("Leave it out; to make things larger or turn them, import under a `parent` node with a scale or rotation."));
        }
    }
    if let Some(s) = o.scale {
        if finite(cx, "scale", s)? <= 0.0 {
            let text = format!("scale must be positive, got {s}");
            return Err(cx.err(ErrorCode::InvalidDimension, "scale", text));
        }
    }
    if o.up == Some(Axis::X) {
        return Err(cx.err(ErrorCode::InvalidValue, "up", "up must be y or z"));
    }
    if format == Format::Stl && o.scale.is_none() {
        let text = "STL files have no units; give `scale` (metres per file unit)";
        let e = cx.err(ErrorCode::InvalidValue, "scale", text);
        return Err(e.with_hint("For example 0.001 when the file is in millimetres."));
    }
    if let Some(parent) = &o.parent {
        require(scene, cx, "parent", parent, Kind::Node)?;
    }
    let bytes = source_bytes(cx, &o.path, &o.data_base64, assets, None)?;
    let loader = relative_loader(assets, &o.path);
    let name = o.path.as_deref().unwrap_or("");
    let doc = if simple {
        let z_up = o.up.map(|a| a == Axis::Z);
        import::read_things(format, &bytes, name, &loader, o.scale, z_up)
    } else {
        import::read_scene(format, &bytes, name, &loader)
    };
    let doc = doc.map_err(|e| {
        let field = if o.path.is_some() {
            "path"
        } else {
            "data_base64"
        };
        cx.err(
            ErrorCode::InvalidValue,
            field,
            format!("{} import failed: {e}", format.name()),
        )
    })?;
    let sidecar: Option<p::Sidecar> = match (&o.sidecar, &o.sidecar_path) {
        (Some(_), Some(_)) => {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                "sidecar_path",
                "give `sidecar` or `sidecar_path`, not both",
            ))
        }
        (Some(s), None) => Some(s.clone()),
        (None, Some(path)) => {
            let bytes = assets.load(path).map_err(|mut e| {
                e.path = Some(format!("/ops/{}/sidecar_path", cx.index));
                e.op_index = Some(cx.index);
                e
            })?;
            Some(serde_json::from_slice(&bytes).map_err(|e| {
                cx.err(
                    ErrorCode::InvalidValue,
                    "sidecar_path",
                    format!("not a sidecar: {e}"),
                )
            })?)
        }
        (None, None) => None,
    };
    let mut side_node: HashMap<usize, String> = HashMap::new();
    let mut side_skin: HashMap<usize, String> = HashMap::new();
    let mut side_warnings = Vec::new();
    if let Some(sc) = &sidecar {
        let field = if o.sidecar.is_some() {
            "sidecar"
        } else {
            "sidecar_path"
        };
        if sc.engine3d_sidecar != 1 {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                field,
                format!(
                    "sidecar version {} (this engine reads 1)",
                    sc.engine3d_sidecar
                ),
            ));
        }
        for (k, n) in sc.nodes.iter().enumerate() {
            if n.gltf_node >= doc.nodes.len() {
                return Err(cx.err(
                    ErrorCode::InvalidValue,
                    &format!("{field}/nodes/{k}/gltf_node"),
                    format!("the file has {} nodes", doc.nodes.len()),
                ));
            }
            side_node.insert(n.gltf_node, n.id.clone());
        }
        for (k, sk) in sc.skins.iter().enumerate() {
            if sk.gltf_skin >= doc.skins.len() {
                return Err(cx.err(
                    ErrorCode::InvalidValue,
                    &format!("{field}/skins/{k}/gltf_skin"),
                    format!("the file has {} skins", doc.skins.len()),
                ));
            }
            side_skin.insert(sk.gltf_skin, sk.id.clone());
        }
        if let Some([num, den]) = sc.fps {
            if (num, den) != scene.fps {
                side_warnings.push(format!(
                    "sidecar frame rate {num}/{den} differs from the scene's {}/{}; key times are kept in seconds",
                    scene.fps.0, scene.fps.1
                ));
            }
        }
        if let Some(u) = sc.unit_scale {
            if (u - 1.0).abs() > 1e-9 {
                side_warnings.push(format!(
                    "sidecar unit_scale {u}: the source scene was not in metres; the GLB is read as metres"
                ));
            }
        }
        side_warnings.extend(
            sc.dropped
                .iter()
                .map(|d| format!("dropped by the writer: {d}")),
        );
    }
    let prefix = o.prefix.clone().unwrap_or_default();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    // The next number to try for each repeated name, so many equal names stay fast.
    let mut next: HashMap<String, usize> = HashMap::new();
    let mut fresh = |scene: &Scene, base: String| -> Result<String, ErrorInfo> {
        let named = |suffix: &str| {
            let room = super::MAX_ID_LEN.saturating_sub(prefix.len() + suffix.len());
            format!("{prefix}{}{suffix}", usable_name(&base, room))
        };
        let mut id = named("");
        let k = next.entry(id.clone()).or_insert(2);
        while scene.kind_of(&id).is_some() || taken.contains(&id) {
            id = named(&format!("_{k}"));
            *k += 1;
        }
        new_id_at(scene, cx, "prefix", &id)?;
        taken.insert(id.clone());
        Ok(id)
    };
    let mut warnings: Vec<String> = doc.warnings.clone();
    warnings.extend(side_warnings);

    let mut tex_ids: Vec<Option<String>> = Vec::new();
    for (i, im) in doc.images.iter().enumerate() {
        let Some(png) = &im.png else {
            tex_ids.push(None);
            continue;
        };
        match TextureAsset::from_png(png.clone()) {
            Ok(t) => {
                let id = fresh(
                    scene,
                    im.name.clone().unwrap_or_else(|| format!("image{i}")),
                )?;
                scene.textures.insert(id.clone(), t);
                ch.create(&id);
                tex_ids.push(Some(id));
            }
            Err(e) => {
                warnings.push(format!("image {i}: {e}; skipped"));
                tex_ids.push(None);
            }
        }
    }
    let mut mat_ids = Vec::new();
    for (i, gm) in doc.materials.iter().enumerate() {
        let id = fresh(
            scene,
            gm.name.clone().unwrap_or_else(|| format!("material{i}")),
        )?;
        let clamp = |v: f64| v.clamp(0.0, 1.0);
        let mut m = Material {
            base_color: gm.base_color.map(clamp),
            metallic: clamp(gm.metallic),
            roughness: clamp(gm.roughness),
            emissive: gm.emissive.map(|e| e.clamp(0.0, super::MAX_VALUE)),
            alpha_cutoff: gm.alpha_cutoff.map(clamp),
            alpha_blend: gm.alpha_blend,
            attenuation: gm
                .attenuation
                .filter(|a| a.1 > 0.0 && a.1.is_finite() && a.0 != [1.0; 3])
                .map(|(c, d)| (c.map(clamp), d.clamp(1e-5, 1e6))),
            transmission: clamp(gm.transmission),
            ior: gm.ior.clamp(1.0, 4.0),
            finish: Finish {
                coat: clamp(gm.finish.coat),
                coat_roughness: clamp(gm.finish.coat_roughness),
                sheen: gm.finish.sheen.map(clamp),
                sheen_roughness: clamp(gm.finish.sheen_roughness),
                subsurface: clamp(gm.finish.subsurface),
                subsurface_color: gm.finish.subsurface_color.map(|c| c.map(clamp)),
                iridescence: clamp(gm.finish.iridescence),
                film_nm: gm.finish.film_nm.map(|v| v.clamp(0.0, 1000.0)),
                film_ior: gm.finish.film_ior.clamp(1.0, 3.0),
                dispersion: gm.finish.dispersion.clamp(0.0, 5.0),
            },
            double_sided: gm.double_sided,
            place: view_import::place(&gm.place),
            ..Material::default()
        };
        for (slot, img) in &gm.textures {
            if let Some(Some(t)) = tex_ids.get(*img) {
                m.textures.insert(slot.clone(), t.clone());
            }
        }
        scene.materials.insert(id.clone(), Arc::new(m));
        let on = import::document::GTarget::Material(i);
        for (name, track) in view_import::changes(scene, &doc, on) {
            let slot = (id.clone(), name.to_owned());
            scene.values.insert(slot, Arc::new(track));
        }
        ch.create(&id);
        mat_ids.push(id);
    }
    let mut prim_ids: Vec<Vec<(String, Option<String>)>> = Vec::new();
    // Other materials, by mesh and tag.
    let mut by_tag: HashMap<String, std::collections::BTreeMap<String, String>> = HashMap::new();
    let mut prim_weights: HashMap<String, &Vec<Vec<(u32, f64)>>> = HashMap::new();
    for (i, gm) in doc.meshes.iter().enumerate() {
        let base = gm.name.clone().unwrap_or_else(|| format!("mesh{i}"));
        let mut list = Vec::new();
        for (j, pr) in gm.primitives.iter().enumerate() {
            if pr.mesh.faces.is_empty() {
                continue;
            }
            if !in_range(&pr.mesh) {
                return Err(cx.err(
                    ErrorCode::InvalidValue,
                    if o.path.is_some() {
                        "path"
                    } else {
                        "data_base64"
                    },
                    format!("mesh {i} ('{base}'): {OUT_OF_RANGE}"),
                ));
            }
            let id = fresh(
                scene,
                if gm.primitives.len() > 1 {
                    format!("{base}_{j}")
                } else {
                    base.clone()
                },
            )?;
            let asset = if !pr.moves.is_empty() {
                let rate = TICKS_PER_FRAME as f64 * scene.fps.0 as f64 / scene.fps.1 as f64;
                let mut keys: Vec<(i64, Vec<[f32; 3]>)> = Vec::with_capacity(pr.moves.len());
                for (t, points) in &pr.moves {
                    let tick = (t.clamp(-1e9, 1e9) * rate).round() as i64;
                    if keys.last().is_none_or(|k| k.0 < tick) {
                        keys.push((tick, points.clone()));
                    }
                }
                if keys
                    .iter()
                    .any(|k| k.1.iter().any(|p| !super::in_range(&p.map(f64::from))))
                {
                    return Err(cx.err(
                        ErrorCode::InvalidValue,
                        if o.path.is_some() {
                            "path"
                        } else {
                            "data_base64"
                        },
                        format!("mesh {i} ('{base}'): {OUT_OF_RANGE}"),
                    ));
                }
                let skins = Vec::new();
                MeshAsset::moving(pr.mesh.clone(), Moves { keys, skins })
            } else if pr.shapes.is_empty() {
                MeshAsset::new(pr.mesh.clone())
            } else {
                let names = gm.shapes.iter().map(|s| s.0.clone());
                MeshAsset::shaped(pr.mesh.clone(), names.zip(pr.shapes.clone()).collect())
            };
            scene.meshes.insert(id.clone(), asset);
            ch.create(&id);
            if let Some(w) = &pr.skin_weights {
                prim_weights.insert(id.clone(), w);
            }
            let named = pr.by_tag.iter();
            let named = named.map(|(t, m)| (t.clone(), mat_ids[*m].clone()));
            by_tag.insert(id.clone(), named.collect());
            list.push((id, pr.material.map(|m| mat_ids[m].clone())));
        }
        prim_ids.push(list);
    }
    // Nodes, parents first.
    let mut node_ids: Vec<Option<String>> = vec![None; doc.nodes.len()];
    // (scene node, glTF skin, mesh id) for every skinned primitive.
    let mut skinned: Vec<(String, usize, String)> = Vec::new();
    let views = o.lights_and_cameras == Some(true);
    if views {
        ch.notes
            .extend(doc.notes.iter().map(|n| format!("scene.import: {n}")));
    }
    let apart = if views {
        view_import::only_views(&doc)
    } else {
        vec![false; doc.nodes.len()]
    };
    if !views && !(doc.cameras.is_empty() && doc.lights.is_empty()) {
        warnings.push(format!(
            "{} camera(s) and {} light(s) of the file left out; \"lights_and_cameras\": true \
             brings them in",
            doc.cameras.len(),
            doc.lights.len()
        ));
    }
    let mut stack: Vec<(usize, Option<String>)> = doc
        .roots
        .iter()
        .rev()
        .map(|&r| (r, o.parent.clone()))
        .collect();
    while let Some((i, parent)) = stack.pop() {
        let g = &doc.nodes[i];
        if apart[i] {
            continue;
        }
        let base = side_node
            .get(&i)
            .cloned()
            .or_else(|| g.name.clone())
            .unwrap_or_else(|| format!("node{i}"));
        if !super::in_range(&g.translation) || !super::in_range(&g.scale) {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                if o.path.is_some() {
                    "path"
                } else {
                    "data_base64"
                },
                format!("node {i} ('{base}') is placed or scaled beyond 1e12"),
            ));
        }
        let id = fresh(scene, base)?;
        let prims: &[(String, Option<String>)] =
            g.mesh.map(|m| prim_ids[m].as_slice()).unwrap_or(&[]);
        let s = DVec3::from_array(g.scale);
        if s.x == 0.0 || s.y == 0.0 || s.z == 0.0 {
            warnings.push(format!(
                "node '{id}' has a zero scale component; set to 1e-6"
            ));
        }
        let node = Node {
            parent: parent.clone(),
            children: Vec::new(),
            mesh: prims.first().map(|p| p.0.clone()),
            material: prims.first().and_then(|p| p.1.clone()),
            local: Trs {
                translation: g.translation,
                rotation: g.rotation,
                scale: g.scale.map(|v| if v == 0.0 { 1e-6 } else { v }),
            },
            visible: true,
            skin: None,
            shapes: Default::default(),
            materials: (prims.first().and_then(|p| by_tag.get(&p.0)).cloned()).unwrap_or_default(),
            whole: None,
            one: false,
        };
        scene.nodes.insert(id.clone(), Arc::new(node));
        attach(scene, &id, parent.as_deref());
        ch.create(&id);
        node_ids[i] = Some(id.clone());
        if let (Some(sk), Some((mesh, _))) = (g.skin, prims.first()) {
            skinned.push((id.clone(), sk, mesh.clone()));
        }
        // Extra primitives (other materials) become child nodes.
        for (mesh, mat) in prims.iter().skip(1) {
            let cid = fresh(scene, format!("{id}_{mesh}"))?;
            let child = Node {
                parent: Some(id.clone()),
                children: Vec::new(),
                mesh: Some(mesh.clone()),
                material: mat.clone(),
                local: Trs::default(),
                visible: true,
                skin: None,
                shapes: Default::default(),
                materials: by_tag.get(mesh).cloned().unwrap_or_default(),
                whole: None,
                one: false,
            };
            scene.nodes.insert(cid.clone(), Arc::new(child));
            attach(scene, &cid, Some(&id));
            ch.create(&cid);
            if let Some(sk) = g.skin {
                skinned.push((cid.clone(), sk, mesh.clone()));
            }
        }
        for &c in g.children.iter().rev() {
            stack.push((c, Some(id.clone())));
        }
    }

    if views {
        let under = match &o.parent {
            Some(p) => crate::Pose::try_evaluate_nodes(scene, None, &[p])?.world[p],
            None => DMat4::IDENTITY,
        };
        // Lights cannot move here: they stand where the animation starts.
        let channels = doc.animations.iter().flat_map(|a| &a.channels);
        let start = channels.filter_map(|c| c.times.first().copied());
        let start = start.min_by(f64::total_cmp);
        let worlds = doc.worlds(&doc.places(start));
        let mut hung = vec![false; doc.nodes.len()];
        let mut stack = doc.roots.clone();
        while let Some(i) = stack.pop() {
            hung[i] = true;
            stack.extend(&doc.nodes[i].children);
        }
        let moving = doc.moving();
        for (i, g) in doc.nodes.iter().enumerate().filter(|(i, _)| hung[*i]) {
            let base = || {
                let own = side_node.get(&i).cloned().or_else(|| g.name.clone());
                own.unwrap_or_else(|| format!("view{i}"))
            };
            if let Some(cam) = view_import::camera(scene, &doc, i, &under) {
                let id = fresh(scene, base())?;
                scene.cameras.insert(id.clone(), Arc::new(cam));
                ch.create(&id);
            }
            if let Some(light) = view_import::light(&doc, i, &(under * worlds[i])) {
                let id = fresh(scene, base())?;
                let mut tracks = Vec::new();
                if moving.contains(&i) {
                    tracks = view_import::light_way(scene, &doc, i, &under, &light);
                }
                if let Some(l) = g.light {
                    let on = import::document::GTarget::Light(l);
                    tracks.extend(view_import::changes(scene, &doc, on));
                }
                for (name, track) in tracks {
                    let slot = (id.clone(), name.to_owned());
                    scene.values.insert(slot, Arc::new(track));
                }
                scene.lights.insert(id.clone(), Arc::new(light));
                ch.create(&id);
            }
        }
    }

    // How much each shape is on: the node's own word, else its mesh's.
    let mut in_shape: HashMap<usize, Vec<String>> = HashMap::new();
    for (i, g) in doc.nodes.iter().enumerate() {
        let shapes = g.mesh.map(|m| &doc.meshes[m].shapes);
        let (Some(id), Some(shapes)) = (&node_ids[i], shapes.filter(|s| !s.is_empty())) else {
            continue;
        };
        let mut users = vec![id.clone()];
        let made = |c: &&String| {
            let mesh = scene.nodes[*c].mesh.as_ref();
            !node_ids.contains(&Some((*c).clone()))
                && mesh.is_some_and(|m| prim_ids[g.mesh.unwrap_or(0)].iter().any(|p| p.0 == *m))
        };
        users.extend(scene.nodes[id].children.iter().filter(made).cloned());
        let weights: std::collections::BTreeMap<String, f64> = shapes
            .iter()
            .enumerate()
            .map(|(k, (name, w))| {
                let own = g.weights.as_ref().and_then(|o| o.get(k)).copied();
                (name.clone(), own.unwrap_or(*w).clamp(-2.0, 2.0))
            })
            .filter(|(_, w)| *w != 0.0)
            .collect();
        if !weights.is_empty() {
            for id in &users {
                let mut node = Node::clone(&scene.nodes[id]);
                node.shapes = weights.clone();
                scene.nodes.insert(id.clone(), Arc::new(node));
            }
        }
        in_shape.insert(i, users);
    }

    // Skins: one per skinned primitive (glTF shares a skin across primitives and
    // nodes; a scene skin belongs to one mesh).
    for (node_id, sk, mesh_id) in skinned {
        let gs = &doc.skins[sk];
        let Some(weights) = prim_weights.get(&mesh_id) else {
            warnings.push(format!(
                "node '{node_id}' has a skin but its mesh has no JOINTS_0/WEIGHTS_0; not skinned"
            ));
            continue;
        };
        let joints: Option<Vec<String>> = gs.joints.iter().map(|&j| node_ids[j].clone()).collect();
        let Some(joints) = joints else {
            warnings.push(format!(
                "node '{node_id}': a joint of its skin is not under a scene root; not skinned"
            ));
            continue;
        };
        if joints.len() > MAX_JOINTS {
            warnings.push(format!(
                "node '{node_id}': skin has {} joints (limit {MAX_JOINTS}); not skinned",
                joints.len()
            ));
            continue;
        }
        if !gs.inverse_bind.iter().all(|m| super::in_range(m)) {
            warnings.push(format!(
                "node '{node_id}': its skin has numbers beyond any use; not skinned"
            ));
            continue;
        }
        let (mut ji, mut ws, mut bad, mut dropped) = (Vec::new(), Vec::new(), 0usize, false);
        for entry in weights.iter() {
            let ok = entry
                .iter()
                .all(|(j, w)| (*j as usize) < joints.len() && w.is_finite());
            match ok.then(|| normalise(entry)).flatten() {
                Some((j, w, d)) => {
                    ji.push(j);
                    ws.push(w);
                    dropped |= d;
                }
                None => {
                    bad += 1;
                    ji.push([0; 4]);
                    ws.push([1.0, 0.0, 0.0, 0.0]);
                }
            }
        }
        if bad > 0 {
            warnings.push(format!(
                "node '{node_id}': {bad} vertex weight set(s) were empty or invalid; bound to the first joint"
            ));
        }
        if dropped {
            warnings.push(format!("node '{node_id}': influences beyond 4 dropped"));
        }
        let base = match side_skin.get(&sk) {
            Some(id) => id.clone(),
            None => gs
                .name
                .clone()
                .map_or_else(|| format!("{node_id}_skin"), |n| format!("{n}_{node_id}")),
        };
        let id = fresh(scene, base)?;
        let hash = scene.meshes[&mesh_id].hash.clone();
        scene.skins.insert(
            id.clone(),
            Arc::new(Skin::new(hash, joints, gs.inverse_bind.clone(), ji, ws)),
        );
        ch.create(&id);
        let mut node = (*scene.nodes[&node_id]).clone();
        node.skin = Some(id);
        scene.nodes.insert(node_id, Arc::new(node));
    }

    // Animations: the scene has one timeline, so only the first clip is imported.
    if doc.animations.len() > 1 {
        warnings.push(format!(
            "{} animations in the file; only the first ('{}') is imported",
            doc.animations.len(),
            doc.animations[0].name.as_deref().unwrap_or("unnamed")
        ));
    }
    if let Some(anim) = doc.animations.first() {
        let (num, den) = scene.fps;
        let ticks_per_second = TICKS_PER_FRAME as f64 * num as f64 / den as f64;
        for c in &anim.channels {
            let Some(node) = node_ids[c.node].clone() else {
                continue;
            };
            if c.path == import::gltf::GPath::Weights {
                let ok = c.times.len() <= MAX_TRACK_KEYS
                    && c.times.iter().all(|t| t.is_finite() && t.abs() <= 1e9);
                let mesh = doc.nodes[c.node].mesh.filter(|_| ok);
                let shapes = mesh.map_or(&[][..], |m| &doc.meshes[m].shapes);
                for (k, (name, _)) in shapes.iter().enumerate() {
                    let mut keys: Vec<(i64, Vec<f64>)> = Vec::with_capacity(c.times.len());
                    for (t, v) in c.times.iter().zip(&c.values) {
                        let tick = (t * ticks_per_second).round() as i64;
                        let v = vec![v[k].clamp(-2.0, 2.0)];
                        match keys.last_mut() {
                            Some(last) if last.0 == tick => last.1 = v,
                            _ => keys.push((tick, v)),
                        }
                    }
                    let interpolation = if c.step {
                        Interpolation::Step
                    } else {
                        Interpolation::Linear
                    };
                    let track = Arc::new(Track {
                        interpolation,
                        keys,
                    });
                    for id in in_shape.get(&c.node).into_iter().flatten() {
                        let slot = (id.clone(), name.clone());
                        scene.shape_tracks.insert(slot, track.clone());
                    }
                }
                continue;
            }
            let path = match c.path {
                import::gltf::GPath::Weights => unreachable!("handled above"),
                import::gltf::GPath::Translation => TrackPath::Translation,
                import::gltf::GPath::Rotation => TrackPath::Rotation,
                import::gltf::GPath::Scale => TrackPath::Scale,
            };
            if c.times.len() > MAX_TRACK_KEYS
                || c.times.iter().any(|t| !t.is_finite() || t.abs() > 1e9)
                || c.values.iter().any(|v| !super::in_range(v))
            {
                warnings.push(format!(
                    "animation channel {node}/{path:?} has too many or non-finite keys; skipped"
                ));
                continue;
            }
            let mut keys: Vec<(i64, Vec<f64>)> = Vec::with_capacity(c.times.len());
            let mut merged = 0;
            let mut prev: Option<DQuat> = None;
            for (t, v) in c.times.iter().zip(&c.values) {
                let tick = (t * ticks_per_second).round() as i64;
                let mut v = v.clone();
                if path == TrackPath::Rotation {
                    let mut q = DQuat::from_slice(&v);
                    q = if q.length_squared() > 1e-12 {
                        q.normalize()
                    } else {
                        DQuat::IDENTITY
                    };
                    // Keep consecutive keys in the same hemisphere: shortest-path slerp.
                    if prev.is_some_and(|p| p.dot(q) < 0.0) {
                        q = -q;
                    }
                    prev = Some(q);
                    v = q.to_array().to_vec();
                }
                match keys.last_mut() {
                    Some(last) if last.0 == tick => {
                        last.1 = v;
                        merged += 1;
                    }
                    _ => keys.push((tick, v)),
                }
            }
            if merged > 0 {
                warnings.push(format!(
                    "animation channel {node}/{path:?}: {merged} key(s) closer than one tick merged"
                ));
            }
            let interpolation = if c.step {
                Interpolation::Step
            } else if path == TrackPath::Rotation {
                Interpolation::Slerp
            } else {
                Interpolation::Linear
            };
            scene.tracks.insert(
                (node, path),
                Arc::new(Track {
                    interpolation,
                    keys,
                }),
            );
        }
    }
    ch.warnings
        .extend(warnings.into_iter().map(|w| format!("scene.import: {w}")));
    Ok(())
}
