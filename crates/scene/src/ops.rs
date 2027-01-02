//! Applying protocol ops to a staged [`Scene`]. Every op validates its inputs and
//! returns a structured [`ErrorInfo`] (with a JSON pointer into the request) instead of
//! partially applying.

use crate::model::{
    Camera, Finish, Kind, Light, Material, MeshAsset, Node, Scene, TextureAsset, Track, Trs,
    TICKS_PER_FRAME,
};
use base64::Engine as _;
use engine3d_geometry::Mesh;
use engine3d_protocol::{
    self as p, Ease, ErrorCode, ErrorInfo, Interpolation, Nullable, Op, TrackPath,
};
use glam::{DQuat, DVec3};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[path = "geo_ops.rs"]
mod geo;
pub(crate) use geo::bake_ops::{corners, is_hair, placed, spots, Pictures};
pub use geo::stand_ops::measure as heights;
pub use geo::{MAX_PATTERN, MAX_SEGMENTS};
#[path = "constraint_ops.rs"]
mod constraint_ops;
#[path = "ease.rs"]
mod ease;
pub use ease::share as eased;
#[path = "shape_keys.rs"]
mod shape_keys;
#[path = "skin_ops.rs"]
mod skin_ops;
#[path = "value_ops.rs"]
mod value_ops;
pub use constraint_ops::finish_batch;

/// Maximum caller ID length.
pub const MAX_ID_LEN: usize = 128;
/// Maximum keys in one track.
pub const MAX_TRACK_KEYS: usize = 100_000;

/// Largest magnitude of any length, position, factor or angle a request may give. Far
/// beyond any real scene, and small enough that products of a few values stay finite.
pub const MAX_VALUE: f64 = 1e12;
/// Largest key frame (over ten years at 30 fps), so tick arithmetic never overflows.
pub const MAX_FRAME: i64 = 10_000_000_000;

/// IDs touched by a batch, reported in the response.
#[derive(Debug, Default, Clone)]
pub struct Changes {
    pub created: Vec<String>,
    pub updated: BTreeSet<String>,
    pub deleted: Vec<String>,
    pub warnings: Vec<String>,
    /// What the caller may want to know, though nothing is wrong.
    pub notes: Vec<String>,
    /// Created, but too many to list: the operation's note tells of them.
    quiet: BTreeSet<String>,
}

impl Changes {
    /// Like `create`, left out of the final list.
    fn create_quietly(&mut self, id: &str) {
        self.create(id);
        self.quiet.insert(id.to_owned());
    }
    /// Leaves out one that was created already.
    fn hush(&mut self, id: &str) {
        self.quiet.insert(id.to_owned());
    }
    fn create(&mut self, id: &str) {
        // Deleted earlier in this batch: the ID was there before and is there after.
        if let Some(i) = self.deleted.iter().position(|d| d == id) {
            self.deleted.remove(i);
            self.updated.insert(id.to_owned());
            return;
        }
        self.created.push(id.to_owned());
    }
    fn delete(&mut self, id: &str) {
        match self.created.iter().position(|c| c == id) {
            // Created earlier in this batch: it was never there as far as the caller knows.
            Some(i) => {
                self.created.remove(i);
                self.updated.remove(id);
            }
            None => self.deleted.push(id.to_owned()),
        }
    }
    fn update(&mut self, id: &str) {
        self.updated.insert(id.to_owned());
    }

    /// Final lists: an ID created in this batch is never also "updated"; an ID created
    /// and deleted in the same batch is not reported at all, and one deleted and created
    /// again is "updated".
    pub fn finish(self) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
        let other: BTreeSet<&String> = self.created.iter().chain(&self.deleted).collect();
        let updated = self
            .updated
            .iter()
            .filter(|u| !other.contains(u))
            .cloned()
            .collect();
        let mut created = self.created;
        created.retain(|c| !self.quiet.contains(c));
        (created, updated, self.deleted, self.warnings)
    }
}

/// Context for error paths: the op index within the request.
struct Ctx {
    index: usize,
}

impl Ctx {
    fn err(&self, code: ErrorCode, field: &str, msg: impl Into<String>) -> ErrorInfo {
        let mut e = ErrorInfo::new(code, msg).with_path(if field.is_empty() {
            format!("/ops/{}", self.index)
        } else {
            format!("/ops/{}/{field}", self.index)
        });
        e.op_index = Some(self.index);
        e
    }
}

/// Reads asset files named in ops (`texture.create` `path`). The runtime implements it
/// with its asset root; the scene crate itself does no file I/O.
pub trait AssetLoader {
    /// Bytes of the file at `path`, or a structured error (e.g. `PATH_NOT_ALLOWED`).
    fn load(&self, path: &str) -> Result<Vec<u8>, ErrorInfo>;

    /// The files that `pattern` (with one `*` in the file's name) means, in the order of the
    /// numbers in their names.
    fn list(&self, pattern: &str) -> Result<Vec<String>, ErrorInfo> {
        let m = format!("'{pattern}': files cannot be listed here; name each of them");
        Err(ErrorInfo::new(ErrorCode::InvalidValue, m))
    }

    /// The pictures of the video at `path`; nothing if it is no video by its name.
    fn film(&self, _path: &str, _part: &FilmPart) -> Option<Result<Reel, ErrorInfo>> {
        None
    }
}

/// Which pictures of a video are wanted.
#[derive(Debug, Clone)]
pub struct FilmPart {
    /// Seconds.
    pub start: f64,
    pub seconds: Option<f64>,
    /// Pictures of each second; by itself its own, at most 30.
    pub fps: Option<f64>,
    /// Most pictures.
    pub most: usize,
    /// Longest side of each, and most pixels of all together.
    pub side: u32,
    pub pixels: f64,
}

/// The pictures of a video.
#[derive(Debug)]
pub struct Reel {
    /// Files (JPEG) of one size.
    pub stills: Vec<Vec<u8>>,
    pub fps: f64,
    /// How long the video is in seconds, if it says so.
    pub long: Option<f64>,
    /// There would have been more.
    pub cut: bool,
}

/// Loader that refuses every path: only inline data is accepted.
pub struct NoAssets;

impl AssetLoader for NoAssets {
    fn load(&self, _path: &str) -> Result<Vec<u8>, ErrorInfo> {
        Err(ErrorInfo::new(
            ErrorCode::PathNotAllowed,
            "asset paths are disabled (no asset root configured)",
        )
        .with_hint("Pass the image as data_base64, or start the process with --assets <dir>."))
    }
}

/// Apply one non-history op to `scene`, refusing asset paths. See [`apply_op_with`].
pub fn apply_op(
    scene: &mut Scene,
    op: &Op,
    index: usize,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    apply_op_with(scene, op, index, ch, &NoAssets)
}

/// Apply one non-history op to `scene`. On error the scene may be partially modified;
/// callers apply batches to a staged clone and discard it on error.
pub fn apply_op_with(
    scene: &mut Scene,
    op: &Op,
    index: usize,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    let cx = Ctx { index };
    match op {
        Op::TextureCreate(o) => {
            new_id(scene, &cx, &o.id)?;
            let tex = texture(
                &cx,
                o,
                assets,
                f64::from(scene.fps.0) / f64::from(scene.fps.1),
                ch,
            )
            .map_err(|e| e.with_id(&o.id))?;
            scene.textures.insert(o.id.clone(), tex);
            ch.create(&o.id);
        }
        Op::MeshBox(o) => {
            new_id(scene, &cx, &o.id)?;
            let size = finite3(&cx, "size", o.size)?;
            if size.iter().any(|&s| s <= 0.0) {
                return Err(cx
                    .err(
                        ErrorCode::InvalidDimension,
                        "size",
                        "box size must be positive on every axis",
                    )
                    .with_id(&o.id));
            }
            scene
                .meshes
                .insert(o.id.clone(), MeshAsset::new(Mesh::cuboid(size)));
            ch.create(&o.id);
        }
        Op::MeshCylinder(o) => geo::mesh_cylinder(scene, &cx, o, ch)?,
        Op::MeshSphere(o) => geo::mesh_sphere(scene, &cx, o, ch)?,
        Op::MeshTorus(o) => geo::mesh_torus(scene, &cx, o, ch)?,
        Op::MeshPlane(o) => geo::mesh_plane(scene, &cx, o, ch)?,
        Op::MeshCushion(o) => geo::shape_ops::mesh_cushion(scene, &cx, o, ch)?,
        Op::MeshLathe(o) => geo::shape_ops::mesh_lathe(scene, &cx, o, ch)?,
        Op::MeshSweep(o) => geo::along_ops::mesh_sweep(scene, &cx, o, ch)?,
        Op::NodeDeform(o) => geo::modify_ops::node_deform(scene, &cx, o, ch)?,
        Op::MeshLoft(o) => geo::loft_ops::mesh_loft(scene, &cx, o, ch)?,
        Op::NodeMove(o) => geo::along_ops::node_move(scene, &cx, o, ch)?,
        Op::MeshTube(o) => geo::shape_ops::mesh_tube(scene, &cx, o, ch)?,
        Op::MeshSubdivide(o) => geo::shape_ops::mesh_subdivide(scene, &cx, o, ch)?,
        Op::MeshSculpt(o) => geo::shape_ops::mesh_sculpt(scene, &cx, o, ch)?,
        Op::MeshExtrude(o) => geo::make_ops::mesh_extrude(scene, &cx, o, ch)?,
        Op::MeshText(o) => geo::make_ops::mesh_text(scene, &cx, o, ch, assets)?,
        Op::MeshPolygons(o) => geo::make_ops::mesh_polygons(scene, &cx, o, ch)?,
        Op::MeshTerrain(o) => geo::land_ops::mesh_terrain(scene, &cx, o, ch)?,
        Op::MeshDisplace(o) => geo::make_ops::mesh_displace(scene, &cx, o, ch)?,
        Op::MeshModify(o) => geo::modify_ops::mesh_modify(scene, &cx, o, ch)?,
        Op::MeshUnwrap(o) => geo::make_ops::mesh_unwrap(scene, &cx, o, ch)?,
        Op::NodeBreak(o) => geo::break_ops::node_break(scene, &cx, o, ch)?,
        Op::PhysicsSimulate(o) => geo::physics_ops::simulate(scene, &cx, o, ch)?,
        Op::MeshDrape(o) => geo::physics_ops::drape(scene, &cx, o, ch)?,
        Op::MeshHair(o) => geo::hair_ops::hair(scene, &cx, o, ch)?,
        Op::MeshTree(o) => geo::tree_ops::tree(scene, &cx, o, ch)?,
        Op::MeshLiquid(o) => geo::liquid_ops::liquid(scene, &cx, o, ch)?,
        Op::VolumeSmoke(o) => geo::volume_ops::smoke(scene, &cx, o, ch)?,
        Op::MeshRope(o) => geo::rope_ops::mesh_rope(scene, &cx, o, ch)?,
        Op::MeshOcean(o) => geo::ocean_ops::mesh_ocean(scene, &cx, o, ch)?,
        Op::MeshGear(o) => geo::gear_ops::mesh_gear(scene, &cx, o, ch)?,
        Op::GearsTurn(o) => geo::gear_ops::gears_turn(scene, &cx, o, ch)?,
        Op::MotionFormula(o) => geo::motion_ops::motion_formula(scene, &cx, o, ch)?,
        Op::MeshFormula(o) => geo::formula_ops::mesh_formula(scene, &cx, o, ch)?,
        Op::MeshParticles(o) => geo::particle_ops::particles(scene, &cx, o, ch)?,
        Op::VolumeCreate(o) => geo::volume_ops::create(scene, &cx, o, ch)?,
        Op::LightDelete(o) => take_away(scene, &cx, &o.id, Kind::Light, ch)?,
        Op::CameraDelete(o) => take_away(scene, &cx, &o.id, Kind::Camera, ch)?,
        Op::VolumeDelete(o) => geo::volume_ops::delete(scene, &cx, o, ch)?,
        Op::NodeScatter(o) => geo::make_ops::node_scatter(scene, &cx, o, ch)?,
        Op::MeshBevel(o) => geo::mesh_bevel(scene, &cx, o, ch)?,
        Op::MeshBoolean(o) => geo::mesh_boolean(scene, &cx, o, ch)?,
        Op::MeshImport(o) => geo::mesh_import(scene, &cx, o, ch, assets)?,
        Op::SceneImport(o) => geo::scene_import(scene, &cx, o, ch, assets)?,
        Op::NodeCopy(o) => geo::copy_ops::node_copy(scene, &cx, o, ch)?,
        Op::NodePattern(o) => geo::node_pattern(scene, &cx, o, ch)?,
        Op::MeshShapes(o) => shape_keys::mesh_shapes(scene, &cx, o, ch)?,
        Op::ValueAnimate(o) => value_ops::value_animate(scene, &cx, o, ch)?,
        Op::NodeFade(o) => shape_keys::node_fade(scene, &cx, o, ch)?,
        Op::ShapeSet(o) => shape_keys::shape_set(scene, &cx, o, ch)?,
        Op::SkinCreate(o) => skin_ops::skin_create(scene, &cx, o, ch)?,
        Op::SkinDelete(o) => skin_ops::skin_delete(scene, &cx, o, ch)?,
        Op::ConstraintRest(_)
        | Op::ConstraintAlign(_)
        | Op::ConstraintOffset(_)
        | Op::ConstraintAttach(_)
        | Op::ConstraintInside(_)
        | Op::ConstraintMirror(_)
        | Op::ConstraintLookAt(_)
        | Op::ConstraintUpright(_)
        | Op::ConstraintYaw(_)
        | Op::ConstraintReach(_)
        | Op::ConstraintFrame(_)
        | Op::ConstraintLine(_)
        | Op::ConstraintCircle(_) => constraint_ops::constraint_op(scene, &cx, op, ch)?,
        Op::ConstraintDelete(o) => constraint_ops::constraint_delete(scene, &cx, o, ch)?,
        Op::MaterialCreate(o) => {
            new_id(scene, &cx, &o.id)?;
            let mut m = Material::default();
            set_material_fields(
                &cx,
                &mut m,
                o.base_color,
                o.metallic,
                o.roughness,
                o.emissive,
                (o.transmission, o.ior),
                Look {
                    opacity: o.opacity,
                    blend: o.alpha_blend,
                    cutoff: o.alpha_cutoff,
                    attenuation: (o.attenuation_color, o.attenuation_distance),
                },
                o.double_sided,
            )?;
            set_finish(
                &cx,
                &mut m.finish,
                [o.coat, o.coat_roughness, o.sheen_roughness, o.subsurface],
                o.sheen,
                o.subsurface_color,
            )?;
            set_film(
                &cx,
                &mut m.finish,
                [o.iridescence, o.film_ior, o.dispersion],
                o.film_nm,
            )?;
            for (slot, tex) in [
                ("base_color", &o.base_color_texture),
                ("normal", &o.normal_texture),
                ("roughness", &o.roughness_texture),
                ("metallic_roughness", &o.metallic_roughness_texture),
                ("occlusion", &o.occlusion_texture),
                ("emissive", &o.emissive_texture),
            ] {
                if let Some(tex) = tex {
                    require(scene, &cx, &format!("{slot}_texture"), tex, Kind::Texture)?;
                    m.textures.insert(slot.to_owned(), tex.clone());
                }
            }
            set_place(
                &cx,
                &mut m.place,
                o.texture_scale,
                o.texture_offset,
                o.texture_turn_deg,
            )?;
            scene.materials.insert(o.id.clone(), Arc::new(m));
            ch.create(&o.id);
        }
        Op::MaterialNodes(o) => geo::node_ops::material_nodes(scene, &cx, o, ch)?,
        Op::MaterialUpdate(o) => {
            let cur = scene
                .materials
                .get(&o.id)
                .ok_or_else(|| unknown(scene, &cx, "id", &o.id, Kind::Material))?;
            let mut m = (**cur).clone();
            set_material_fields(
                &cx,
                &mut m,
                o.base_color,
                o.metallic,
                o.roughness,
                o.emissive,
                (o.transmission, o.ior),
                Look {
                    opacity: o.opacity,
                    blend: o.alpha_blend,
                    cutoff: o.alpha_cutoff,
                    attenuation: (o.attenuation_color, o.attenuation_distance),
                },
                o.double_sided,
            )?;
            set_finish(
                &cx,
                &mut m.finish,
                [o.coat, o.coat_roughness, o.sheen_roughness, o.subsurface],
                o.sheen,
                o.subsurface_color,
            )?;
            set_film(
                &cx,
                &mut m.finish,
                [o.iridescence, o.film_ior, o.dispersion],
                o.film_nm,
            )?;
            for (slot, tex) in [
                ("base_color", &o.base_color_texture),
                ("normal", &o.normal_texture),
                ("roughness", &o.roughness_texture),
                ("metallic_roughness", &o.metallic_roughness_texture),
                ("occlusion", &o.occlusion_texture),
                ("emissive", &o.emissive_texture),
            ] {
                match tex {
                    Some(Nullable::Set(t)) => {
                        require(scene, &cx, &format!("{slot}_texture"), t, Kind::Texture)?;
                        m.textures.insert(slot.to_owned(), t.clone());
                    }
                    Some(Nullable::Clear(())) => {
                        m.textures.remove(slot);
                    }
                    None => {}
                }
            }
            set_place(
                &cx,
                &mut m.place,
                o.texture_scale,
                o.texture_offset,
                o.texture_turn_deg,
            )?;
            scene.materials.insert(o.id.clone(), Arc::new(m));
            ch.update(&o.id);
        }
        Op::NodeCreate(o) => {
            new_id(scene, &cx, &o.id)?;
            if let Some(mesh) = &o.mesh {
                require(scene, &cx, "mesh", mesh, Kind::Mesh)?;
            }
            if let Some(mat) = &o.material {
                require(scene, &cx, "material", mat, Kind::Material)?;
            }
            for (tag, mat) in &o.materials {
                face_material(scene, &cx, o.mesh.as_deref(), tag, mat)?;
            }
            if let Some(parent) = &o.parent {
                require(scene, &cx, "parent", parent, Kind::Node)?;
            }
            if let Some(skin) = &o.skin {
                require(scene, &cx, "skin", skin, Kind::Skin)?;
                check_skin_mesh(scene, &cx, &o.id, o.mesh.as_deref(), skin)?;
            }
            let mut local = Trs::default();
            set_trs(
                &cx,
                &mut local,
                o.translation,
                o.rotation,
                o.rotation_euler_deg,
                o.rotation_axis_angle_deg,
                o.scale,
            )?;
            let (material, materials) = if o.material.is_none() && o.materials.is_empty() {
                own_look(scene, o.mesh.as_deref())
            } else {
                (o.material.clone(), o.materials.clone())
            };
            let node = Node {
                parent: o.parent.clone(),
                children: Vec::new(),
                mesh: o.mesh.clone(),
                material,
                local,
                visible: o.visible.unwrap_or(true),
                skin: o.skin.clone(),
                shapes: Default::default(),
                materials,
                whole: None,
                one: false,
            };
            scene.nodes.insert(o.id.clone(), Arc::new(node));
            hide(scene, &o.id, &o.hide_from);
            attach(scene, &o.id, o.parent.as_deref());
            ch.create(&o.id);
            if let Some(names) = &o.children {
                gather(scene, &cx, &o.id, names.list(), ch)?;
            }
            if let Some(on) = &o.on {
                let lift = o.translation.map_or(0.0, |t| t[1]);
                let ids = [o.id.clone()];
                geo::stand_ops::settle(scene, &cx, &ids, on, Some(lift), ch)?;
            }
        }
        Op::NodeUpdate(o) => {
            let cur = scene
                .nodes
                .get(&o.id)
                .ok_or_else(|| unknown(scene, &cx, "id", &o.id, Kind::Node))?;
            let mut n = (**cur).clone();
            match &o.mesh {
                Some(Nullable::Set(m)) => {
                    require(scene, &cx, "mesh", m, Kind::Mesh)?;
                    n.mesh = Some(m.clone());
                }
                Some(Nullable::Clear(())) => n.mesh = None,
                None => {}
            }
            match &o.material {
                Some(Nullable::Set(m)) => {
                    require(scene, &cx, "material", m, Kind::Material)?;
                    n.material = Some(m.clone());
                }
                Some(Nullable::Clear(())) => n.material = None,
                None => {}
            }
            match &o.materials {
                Some(Nullable::Set(by)) => {
                    for (tag, mat) in by {
                        let Some(mat) = mat else {
                            n.materials.remove(tag);
                            continue;
                        };
                        face_material(scene, &cx, n.mesh.as_deref(), tag, mat)?;
                        n.materials.insert(tag.clone(), mat.clone());
                    }
                }
                Some(Nullable::Clear(())) => n.materials.clear(),
                None => {}
            }
            set_trs(
                &cx,
                &mut n.local,
                o.translation,
                o.rotation,
                o.rotation_euler_deg,
                o.rotation_axis_angle_deg,
                o.scale,
            )?;
            if let Some(v) = o.visible {
                n.visible = v;
            }
            match &o.skin {
                Some(Nullable::Set(sk)) => {
                    require(scene, &cx, "skin", sk, Kind::Skin)?;
                    n.skin = Some(sk.clone());
                }
                Some(Nullable::Clear(())) => n.skin = None,
                None => {}
            }
            if let Some(sk) = n.skin.clone() {
                let field = if o.skin.is_some() { "skin" } else { "mesh" };
                check_skin_mesh(scene, &cx, &o.id, n.mesh.as_deref(), &sk).map_err(|mut e| {
                    e.path = Some(format!("/ops/{}/{field}", cx.index));
                    e
                })?;
            }
            let new_parent = match &o.parent {
                Some(Nullable::Set(pid)) => {
                    require(scene, &cx, "parent", pid, Kind::Node)?;
                    if creates_cycle(scene, &o.id, pid) {
                        return Err(cx
                            .err(
                                ErrorCode::ParentCycle,
                                "parent",
                                format!(
                                    "making '{pid}' the parent of '{}' would create a cycle",
                                    o.id
                                ),
                            )
                            .with_id(&o.id)
                            .with_hint(
                                "A node cannot be parented to itself or to one of its descendants.",
                            ));
                    }
                    Some(Some(pid.clone()))
                }
                Some(Nullable::Clear(())) => Some(None),
                None => None,
            };
            let old_parent = n.parent.clone();
            hide(scene, &o.id, &o.hide_from);
            scene.nodes.insert(o.id.clone(), Arc::new(n));
            if let Some(np) = new_parent {
                if np != old_parent {
                    detach(scene, &o.id, old_parent.as_deref());
                    if let Some(node) = scene.nodes.get_mut(&o.id) {
                        Arc::make_mut(node).parent = np.clone();
                    }
                    attach(scene, &o.id, np.as_deref());
                    if let Some(op) = old_parent {
                        ch.update(&op);
                    }
                    if let Some(np) = np {
                        ch.update(&np);
                    }
                }
            }
            ch.update(&o.id);
            if let Some(on) = &o.on {
                let lift = o.translation.map_or(0.0, |t| t[1]);
                let ids = [o.id.clone()];
                geo::stand_ops::settle(scene, &cx, &ids, on, Some(lift), ch)?;
            }
        }
        Op::MeshDelete(o) => {
            if !scene.meshes.contains_key(&o.id) {
                return Err(unknown(scene, &cx, "id", &o.id, Kind::Mesh));
            }
            let nodes = scene.nodes.iter();
            let users: Vec<&str> = nodes
                .filter(|(_, n)| {
                    let was = n.whole.as_ref().map(|w| &w.mesh);
                    n.mesh.as_ref().or(was) == Some(&o.id)
                })
                .map(|(id, _)| id.as_str())
                .collect();
            if let Some(first) = users.first() {
                let more = match users.len() - 1 {
                    0 => String::new(),
                    n => format!(" and {n} more"),
                };
                return Err(cx
                    .err(
                        ErrorCode::InUse,
                        "id",
                        format!("mesh '{}' is used by node '{first}'{more}", o.id),
                    )
                    .with_id(&o.id)
                    .with_hint(
                        "Give those nodes another mesh with node.update, or delete them, first.",
                    ));
            }
            scene.meshes.remove(&o.id);
            ch.delete(&o.id);
        }
        Op::RenderSettings(o) => {
            o.fill(&p::RenderRequest::default())
                .check_look()
                .map_err(|e| {
                    let field = e.path.clone().unwrap_or_default();
                    let mut e = e.with_path(format!("/ops/{index}{field}"));
                    e.op_index = Some(index);
                    e
                })?;
            if let Some(c) = &o.camera {
                if !scene.cameras.contains_key(c) {
                    return Err(unknown(scene, &cx, "camera", c, Kind::Camera));
                }
            }
            scene.render = (**o != p::RenderSettings::default()).then(|| Arc::new((**o).clone()));
        }
        Op::NodeDelete(o) => {
            let cur = scene
                .nodes
                .get(&o.id)
                .ok_or_else(|| unknown(scene, &cx, "id", &o.id, Kind::Node))?
                .clone();
            if !cur.children.is_empty() && !o.recursive {
                return Err(cx
                    .err(ErrorCode::HasChildren, "id", format!("node '{}' has {} children", o.id, cur.children.len()))
                    .with_id(&o.id)
                    .with_hint("Pass \"recursive\": true to delete the subtree, or reparent the children first."));
            }
            // Joints of a skin cannot go while the skin exists.
            let mut subtree = vec![o.id.clone()];
            let mut k = 0;
            while k < subtree.len() {
                if let Some(n) = scene.nodes.get(&subtree[k]) {
                    subtree.extend(n.children.iter().cloned());
                }
                k += 1;
            }
            constraint_ops::check_delete(scene, &cx, &subtree)?;
            for id in &subtree {
                if let Some(skin) = scene.skins_using_joint(id).first() {
                    return Err(cx
                        .err(
                            ErrorCode::InUse,
                            "id",
                            format!("node '{id}' is a joint of skin '{skin}'"),
                        )
                        .with_id(id)
                        .with_hint(format!(
                            "Delete the skin first: {{\"op\":\"skin.delete\",\"id\":\"{skin}\"}}."
                        )));
                }
            }
            detach(scene, &o.id, cur.parent.as_deref());
            if let Some(p) = &cur.parent {
                ch.update(p);
            }
            let mut stack = vec![o.id.clone()];
            while let Some(id) = stack.pop() {
                if let Some(n) = scene.nodes.remove(&id) {
                    stack.extend(n.children.iter().cloned());
                }
                scene.tracks.retain(|(node, _), _| node != &id);
                scene.shape_tracks.retain(|(node, _), _| node != &id);
                for light in scene.carries(&id) {
                    ch.delete(light);
                }
                scene.forget(&id);
                ch.delete(&id);
            }
        }
        Op::NodeMakeUnique(o) => {
            let cur = scene
                .nodes
                .get(&o.id)
                .ok_or_else(|| unknown(scene, &cx, "id", &o.id, Kind::Node))?
                .clone();
            let Some(src_mesh) = cur.mesh.clone() else {
                return Err(cx
                    .err(
                        ErrorCode::InvalidValue,
                        "id",
                        format!("node '{}' has no mesh to copy", o.id),
                    )
                    .with_id(&o.id));
            };
            new_id_at(scene, &cx, "mesh", &o.mesh)?;
            let asset = scene.meshes[&src_mesh].clone();
            scene.meshes.insert(o.mesh.clone(), asset);
            ch.create(&o.mesh);
            let mut n = (*cur).clone();
            n.mesh = Some(o.mesh.clone());
            if let Some(mat_id) = &o.material {
                if mat_id == &o.mesh {
                    return Err(cx
                        .err(
                            ErrorCode::DuplicateId,
                            "material",
                            "mesh and material copies need different IDs",
                        )
                        .with_id(mat_id));
                }
                new_id_at(scene, &cx, "material", mat_id)?;
                let src = cur
                    .material
                    .as_ref()
                    .and_then(|m| scene.materials.get(m).cloned())
                    .unwrap_or_default();
                scene.materials.insert(mat_id.clone(), src);
                n.material = Some(mat_id.clone());
                ch.create(mat_id);
            }
            scene.nodes.insert(o.id.clone(), Arc::new(n));
            ch.update(&o.id);
        }
        Op::LightDirectional(o) => {
            let existed = upsert_id(scene, &cx, &o.id, Kind::Light)?;
            scene.values.retain(|k, _| k.0 != o.id);
            let dir = finite3(&cx, "direction", o.direction.unwrap_or([-1.0, -2.0, -1.0]))?;
            let dir = DVec3::from_array(dir);
            if dir.length() < 1e-12 {
                return Err(cx
                    .err(
                        ErrorCode::InvalidValue,
                        "direction",
                        "direction must be non-zero",
                    )
                    .with_id(&o.id));
            }
            let lux = finite(&cx, "lux", o.lux.unwrap_or(10_000.0))?;
            if lux < 0.0 {
                return Err(cx
                    .err(ErrorCode::InvalidValue, "lux", "lux must be >= 0")
                    .with_id(&o.id));
            }
            let color = light_color(&cx, o.color, o.kelvin)?;
            let light = Light::Directional {
                direction: dir.normalize().to_array(),
                lux,
                color,
                shadows: o.shadows.unwrap_or(true),
                moon: None,
            };
            scene.lights.insert(o.id.clone(), Arc::new(light));
            set_links(scene, &cx, &o.id, &o.only, &o.except)?;
            if existed {
                ch.update(&o.id)
            } else {
                ch.create(&o.id)
            }
        }
        Op::LightSun(o) => {
            let existed = upsert_id(scene, &cx, &o.id, Kind::Light)?;
            scene.values.retain(|k, _| k.0 != o.id);
            let up = finite(&cx, "elevation_deg", o.elevation_deg.unwrap_or(40.0))?;
            if !(-18.0..=90.0).contains(&up) {
                let m = "elevation_deg must be between -18 (night) and 90";
                return Err(cx
                    .err(ErrorCode::InvalidValue, "elevation_deg", m)
                    .with_id(&o.id));
            }
            let around = finite(&cx, "azimuth_deg", o.azimuth_deg.unwrap_or(45.0))?;
            let light = sun_light(up, around, o.shadows.unwrap_or(true));
            scene.lights.insert(o.id.clone(), Arc::new(light));
            set_links(scene, &cx, &o.id, &o.only, &o.except)?;
            if existed {
                ch.update(&o.id)
            } else {
                ch.create(&o.id)
            }
        }
        Op::LightMoon(o) => {
            let existed = upsert_id(scene, &cx, &o.id, Kind::Light)?;
            scene.values.retain(|k, _| k.0 != o.id);
            let within = |name: &str, v: Option<f64>, or: f64, low: f64, high: f64| {
                let v = finite(&cx, name, v.unwrap_or(or))?;
                if (low..=high).contains(&v) {
                    return Ok(v);
                }
                let m = format!("{name} must be between {low} and {high}");
                Err(cx.err(ErrorCode::InvalidValue, name, m).with_id(&o.id))
            };
            let up = within("elevation_deg", o.elevation_deg, 35.0, -18.0, 90.0)?;
            let around = finite(&cx, "azimuth_deg", o.azimuth_deg.unwrap_or(45.0))?;
            let lit = within("lit", o.lit, 1.0, -1.0, 1.0)?;
            let size = within("size", o.size, 2.0, 0.1, 40.0)?;
            let full = within("lux", o.lux, lit.abs(), 0.0, MAX_VALUE)?;
            let (lux, color) = crate::sky::moon(up, full);
            let light = Light::Directional {
                direction: crate::values::from_sky(up, around),
                lux,
                color,
                shadows: o.shadows.unwrap_or(true),
                moon: Some(crate::model::Moon {
                    lit,
                    size,
                    lux: full,
                }),
            };
            scene.lights.insert(o.id.clone(), Arc::new(light));
            set_links(scene, &cx, &o.id, &o.only, &o.except)?;
            if existed {
                ch.update(&o.id)
            } else {
                ch.create(&o.id)
            }
        }
        Op::LightPoint(o) => {
            let existed = upsert_id(scene, &cx, &o.id, Kind::Light)?;
            scene.values.retain(|k, _| k.0 != o.id);
            let position = finite3(&cx, "position", o.position)?;
            let (profile, turn, told) = light_profile(&cx, o, assets)?;
            let lumens = finite(&cx, "lumens", o.lumens.or(told).unwrap_or(800.0))?;
            if lumens < 0.0 {
                return Err(cx
                    .err(ErrorCode::InvalidValue, "lumens", "lumens must be >= 0")
                    .with_id(&o.id));
            }
            let range = match o.range {
                Some(r) => {
                    let r = finite(&cx, "range", r)?;
                    if r <= 0.0 {
                        return Err(cx
                            .err(ErrorCode::InvalidValue, "range", "range must be > 0")
                            .with_id(&o.id));
                    }
                    Some(r)
                }
                None => None,
            };
            let color = light_color(&cx, o.color, o.kelvin)?;
            let radius = light_radius(&cx, &o.id, o.radius)?;
            let light = Light::Point {
                position,
                lumens,
                color,
                range,
                radius,
                profile,
                turn,
                shadows: o.shadows.unwrap_or(true),
            };
            scene.lights.insert(o.id.clone(), Arc::new(light));
            set_parent(scene, &cx, &o.id, &o.parent)?;
            set_links(scene, &cx, &o.id, &o.only, &o.except)?;
            if existed {
                ch.update(&o.id)
            } else {
                ch.create(&o.id)
            }
        }
        Op::LightSpot(o) => {
            let existed = upsert_id(scene, &cx, &o.id, Kind::Light)?;
            scene.values.retain(|k, _| k.0 != o.id);
            let position = finite3(&cx, "position", o.position)?;
            let lumens = finite(&cx, "lumens", o.lumens.unwrap_or(800.0))?;
            if lumens < 0.0 {
                return Err(cx
                    .err(ErrorCode::InvalidValue, "lumens", "lumens must be >= 0")
                    .with_id(&o.id));
            }
            let range = match o.range {
                Some(r) => {
                    let r = finite(&cx, "range", r)?;
                    if r <= 0.0 {
                        return Err(cx
                            .err(ErrorCode::InvalidValue, "range", "range must be > 0")
                            .with_id(&o.id));
                    }
                    Some(r)
                }
                None => None,
            };
            let color = light_color(&cx, o.color, o.kelvin)?;
            let radius = light_radius(&cx, &o.id, o.radius)?;
            let dir = light_aim(&cx, &o.id, position, o.direction, o.target)?;
            let angle_deg = finite(&cx, "angle_deg", o.angle_deg.unwrap_or(45.0))?;
            if angle_deg <= 0.0 || angle_deg >= 180.0 {
                return Err(cx
                    .err(
                        ErrorCode::InvalidValue,
                        "angle_deg",
                        "angle_deg must be between 0 and 180",
                    )
                    .with_id(&o.id));
            }
            let blend = finite(&cx, "blend", o.blend.unwrap_or(0.15))?;
            if !(0.0..=1.0).contains(&blend) {
                return Err(cx
                    .err(ErrorCode::InvalidValue, "blend", "blend must be in 0..1")
                    .with_id(&o.id));
            }
            let light = Light::Spot {
                position,
                direction: dir.normalize().to_array(),
                lumens,
                color,
                range,
                radius,
                angle_deg,
                blend,
                shadows: o.shadows.unwrap_or(true),
            };
            scene.lights.insert(o.id.clone(), Arc::new(light));
            set_parent(scene, &cx, &o.id, &o.parent)?;
            set_links(scene, &cx, &o.id, &o.only, &o.except)?;
            if existed {
                ch.update(&o.id)
            } else {
                ch.create(&o.id)
            }
        }
        Op::LightArea(o) => {
            let existed = upsert_id(scene, &cx, &o.id, Kind::Light)?;
            scene.values.retain(|k, _| k.0 != o.id);
            let position = finite3(&cx, "position", o.position)?;
            let bad = |field: &str, message: &str| {
                cx.err(ErrorCode::InvalidValue, field, message)
                    .with_id(&o.id)
            };
            let lumens = finite(&cx, "lumens", o.lumens.unwrap_or(800.0))?;
            if lumens < 0.0 {
                return Err(bad("lumens", "lumens must be >= 0"));
            }
            let size = o.size.unwrap_or([1.0, 1.0]);
            for (i, v) in size.into_iter().enumerate() {
                let field = format!("size/{i}");
                if finite(&cx, &field, v)? < 1e-4 {
                    return Err(bad(&field, "width and height must be at least 0.0001 m"));
                }
            }
            let light = Light::Area {
                position,
                direction: light_aim(&cx, &o.id, position, o.direction, o.target)?
                    .normalize()
                    .to_array(),
                size,
                roll_deg: finite(&cx, "roll_deg", o.roll_deg.unwrap_or(0.0))?,
                lumens,
                color: light_color(&cx, o.color, o.kelvin)?,
                shadows: o.shadows.unwrap_or(true),
                unseen: o.reflections == Some(false),
            };
            scene.lights.insert(o.id.clone(), Arc::new(light));
            set_parent(scene, &cx, &o.id, &o.parent)?;
            set_links(scene, &cx, &o.id, &o.only, &o.except)?;
            if existed {
                ch.update(&o.id)
            } else {
                ch.create(&o.id)
            }
        }
        Op::CameraLookAt(o) => {
            let existed = upsert_id(scene, &cx, &o.id, Kind::Camera)?;
            let mut eye = finite3(&cx, "eye", o.eye)?;
            let mut target = finite3(&cx, "target", o.target)?;
            if let Some(on) = &o.on {
                let at = [eye, target].map(|v| glam::DVec2::new(v[0], v[2]));
                let [a, b] = geo::stand_ops::heights_at(scene, &cx, on, &o.id, at)?;
                let Some(a) = a else {
                    let m = format!("nothing of {} is below the eye", on.list().join(", "));
                    let e = cx.err(ErrorCode::InvalidValue, "eye", m);
                    return Err(e.with_id(&o.id));
                };
                eye[1] += a;
                target[1] += b.unwrap_or(0.0);
                ch.notes.push(format!(
                    "{}: eye at y {:.2}, target at y {:.2}",
                    o.id, eye[1], target[1]
                ));
            }
            let fov = finite(&cx, "vertical_fov_deg", o.vertical_fov_deg.unwrap_or(40.0))?;
            let near = finite(&cx, "near", o.near.unwrap_or(crate::model::DEFAULT_NEAR))?;
            let far = finite(&cx, "far", o.far.unwrap_or(crate::model::DEFAULT_FAR))?;
            let mut cam = make_camera(&cx, &o.id, eye, target, o.up, fov, near, far)?;
            if let Some(v) = o.ortho_height {
                if o.vertical_fov_deg.is_some() {
                    let m = "send ortho_height (no perspective) or vertical_fov_deg, not both";
                    let e = cx.err(ErrorCode::InvalidValue, "ortho_height", m);
                    return Err(e.with_id(&o.id));
                }
                cam.ortho_height = Some(ortho_height(&cx, &o.id, "ortho_height", v)?);
                if o.near.is_none() {
                    cam.near = 0.0;
                }
            }
            if let Some(shift) = o.shift {
                if let Some(i) = shift.iter().position(|v| !(-5.0..=5.0).contains(v)) {
                    let m = "a shift is in heights of the picture, from -5 to 5";
                    let e = cx.err(ErrorCode::InvalidValue, &format!("shift/{i}"), m);
                    return Err(e.with_id(&o.id));
                }
                cam.shift = shift;
            }
            if o.upright == Some(true) {
                cam.upright = true;
                level_enough(&cx, &cam, "upright").map_err(|e| e.with_id(&o.id))?;
            }
            scene.cameras.insert(o.id.clone(), Arc::new(cam));
            if existed {
                ch.update(&o.id)
            } else {
                ch.create(&o.id)
            }
        }
        Op::NodeDecal(o) => geo::decal_ops::node_decal(scene, &cx, o, ch, assets)?,
        Op::NodeBake(o) => geo::bake_ops::node_bake(scene, &cx, o, ch)?,
        Op::NodePaint(o) => geo::paint_ops::node_paint(scene, &cx, o, ch)?,
        Op::ModelSvg(o) => geo::svg_ops::model_svg(scene, &cx, o, ch, assets)?,
        Op::DrawingCreate(o) => geo::draw_ops::create(scene, &cx, o, ch, assets)?,
        Op::GrassCreate(o) => geo::grass_ops::grass_create(scene, &cx, o, ch)?,
        Op::PartCreate(o) => geo::part_ops::part_create(scene, &cx, o, ch, assets)?,
        Op::LightningCreate(o) => geo::bolt_ops::lightning_create(scene, &cx, o, ch)?,
        Op::FlockCreate(o) => geo::flock_ops::flock_create(scene, &cx, o, ch)?,
        Op::GroundTracks(o) => geo::tread_ops::ground_tracks(scene, &cx, o, ch)?,
        Op::ModelCreate(o) => geo::thing_ops::model_create(scene, &cx, o, ch)?,
        Op::HouseCreate(o) => geo::thing_ops::house_create(scene, &cx, o, ch)?,
        Op::CityCreate(o) => geo::city_ops::city_create(scene, &cx, o, ch)?,
        Op::AnimalCreate(o) => geo::person_ops::animal_create(scene, &cx, o, ch)?,
        Op::CreatureCreate(o) => geo::creature_ops::creature_create(scene, &cx, o, ch)?,
        Op::CharacterCreate(o) => geo::person_ops::character_create(scene, &cx, o, ch)?,
        Op::JointsSwing(o) => geo::swing_ops::joints_swing(scene, &cx, o, ch)?,
        Op::CharacterHold(o) => {
            geo::hold_ops::character_hold(scene, &cx, o, ch)?;
            geo::swing_ops::hair_follows(scene, &cx, &o.character)?;
        }
        Op::CharacterRide(o) => {
            geo::hold_ops::ride_ops::character_ride(scene, &cx, o, ch)?;
            geo::swing_ops::hair_follows(scene, &cx, &o.character)?;
        }
        Op::CharacterSpeak(o) => {
            geo::speak_ops::character_speak(scene, &cx, o, ch, assets)?;
        }
        Op::CharacterPlay(o) => {
            geo::play_ops::character_play(scene, &cx, o, ch, assets)?;
            geo::swing_ops::hair_follows(scene, &cx, &o.character)?;
        }
        Op::CharacterMove(o) => {
            geo::move_ops::character_move(scene, &cx, o, ch)?;
            geo::swing_ops::hair_follows(scene, &cx, &o.character)?;
        }
        Op::CameraMove(o) => move_camera(scene, &cx, o, ch)?,
        Op::CameraTrack(o) => geo::track_ops::camera_track(scene, &cx, o, ch)?,
        Op::CameraFrame(o) => {
            let existed = upsert_id(scene, &cx, &o.id, Kind::Camera)?;
            let (cam, warning) = frame_camera(scene, &cx, o)?;
            ch.warnings.extend(warning);
            scene.cameras.insert(o.id.clone(), Arc::new(cam));
            if existed {
                ch.update(&o.id)
            } else {
                ch.create(&o.id)
            }
        }
        Op::TrackSet(o) => {
            if !scene.nodes.contains_key(&o.node) {
                return Err(unknown(scene, &cx, "node", &o.node, Kind::Node));
            }
            let (path, track) = build_track(&cx, o, &mut ch.warnings)?;
            scene.tracks.insert((o.node.clone(), path), Arc::new(track));
            ch.update(&o.node);
        }
        Op::TrackDelete(o) => {
            let path = match o.path {
                TrackPath::RotationEulerDeg | TrackPath::RotationAxisAngleDeg => {
                    TrackPath::Rotation
                }
                p => p,
            };
            if scene.tracks.remove(&(o.node.clone(), path)).is_none() {
                return Err(cx
                    .err(
                        ErrorCode::UnknownId,
                        "path",
                        format!("node '{}' has no {:?} track", o.node, path),
                    )
                    .with_id(&o.node));
            }
            ch.update(&o.node);
        }
        Op::HistoryUndo(_) | Op::HistoryRedo(_) => {
            return Err(cx.err(
                ErrorCode::HistoryNotAlone,
                "op",
                "history ops are handled by the session",
            ));
        }
    }
    Ok(())
}

/// An op that reads the pose (camera.frame, skin.create) while the batch so far leaves
/// the constraints unsolvable fails at that op.
fn constrained_read(cx: &Ctx, mut e: ErrorInfo) -> ErrorInfo {
    e.op_index = Some(cx.index);
    e.path = Some(format!("/ops/{}", cx.index));
    e
}

// ---------------------------------------------------------------------------
// Hierarchy helpers
// ---------------------------------------------------------------------------

fn attach(scene: &mut Scene, id: &str, parent: Option<&str>) {
    match parent {
        Some(p) => {
            if let Some(pn) = scene.nodes.get_mut(p) {
                Arc::make_mut(pn).children.push(id.to_owned());
            }
        }
        None => scene.roots.push(id.to_owned()),
    }
}

fn detach(scene: &mut Scene, id: &str, parent: Option<&str>) {
    match parent {
        Some(p) => {
            if let Some(pn) = scene.nodes.get_mut(p) {
                Arc::make_mut(pn).children.retain(|c| c != id);
            }
        }
        None => scene.roots.retain(|c| c != id),
    }
}

/// Deletes lights or cameras, with their movement.
fn take_away(
    scene: &mut Scene,
    cx: &Ctx,
    names: &p::Names,
    kind: Kind,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let mut gone: Vec<String> = Vec::new();
    for (i, name) in names.list().iter().enumerate() {
        let field = match names {
            p::Names::One(_) => "id".to_owned(),
            p::Names::Many(_) => format!("id/{i}"),
        };
        let all = scene.ids_of(kind);
        let some: Vec<String> = match name.strip_suffix('*') {
            Some(start) => (all.into_iter().filter(|id| id.starts_with(start)))
                .map(str::to_owned)
                .collect(),
            None if all.contains(&name.as_str()) => vec![name.clone()],
            None => Vec::new(),
        };
        if some.is_empty() {
            return Err(unknown(scene, cx, &field, name, kind));
        }
        gone.extend(some);
    }
    constraint_ops::check_delete(scene, cx, &gone)?;
    for id in &gone {
        let there = match kind {
            Kind::Light => scene.lights.remove(id).is_some(),
            _ => scene.cameras.remove(id).is_some(),
        };
        // Named twice.
        if !there {
            continue;
        }
        scene.links.remove(id);
        scene.carried.remove(id);
        scene.values.retain(|k, _| k.0 != *id);
        scene.tracks.retain(|k, _| k.0 != *id);
        let of = |r: &Arc<p::RenderSettings>| r.camera.as_ref() == Some(id);
        if let Some(mut r) = scene.render.take_if(|r| of(r)) {
            Arc::make_mut(&mut r).camera = None;
            scene.render = (*r != p::RenderSettings::default()).then_some(r);
        }
        ch.delete(id);
    }
    Ok(())
}

/// The nodes a name stands for: `chair_*` for all that start so, any other for itself.
pub(crate) fn meant(scene: &Scene, name: &str) -> Vec<String> {
    match name.strip_suffix('*') {
        Some(start) if !scene.nodes.contains_key(name) => scene
            .nodes_in_order()
            .into_iter()
            .filter(|id| id.starts_with(start))
            .map(str::to_owned)
            .collect(),
        _ => vec![name.to_owned()],
    }
}

/// The nodes a name stands for, with all that is below them; none if there is no such node.
pub fn with_below(scene: &Scene, name: &str) -> Vec<String> {
    let there = |n: &String| scene.nodes.contains_key(n);
    let some = meant(scene, name).into_iter().filter(there);
    some.flat_map(|n| geo::physics_ops::subtree(scene, &n))
        .collect()
}

/// Puts nodes below the group `id`, each where it is in the world.
fn gather(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    names: &[String],
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let up = |scene: &Scene, id: &str| -> Vec<String> {
        let above = |n: &String| scene.nodes[n].parent.clone();
        std::iter::successors(scene.nodes[id].parent.clone(), above).collect()
    };
    let world = |scene: &Scene, id: Option<&str>| {
        id.map_or(glam::DMat4::IDENTITY, |id| {
            let all = up(scene, id);
            all.iter().fold(scene.nodes[id].local.matrix(), |m, a| {
                scene.nodes[a].local.matrix() * m
            })
        })
    };
    let mut all: Vec<(usize, String)> = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let field = format!("children/{i}");
        let mut some = meant(scene, name);
        some.retain(|n| n != id && !all.iter().any(|a| a.1 == *n));
        if some.is_empty() && name.ends_with('*') {
            let m = format!(
                "no node's name starts with '{}'",
                name.trim_end_matches('*')
            );
            return Err(cx.err(ErrorCode::UnknownNode, &field, m).with_id(id));
        }
        for n in &some {
            require(scene, cx, &field, n, Kind::Node)?;
        }
        all.extend(some.into_iter().map(|n| (i, n)));
    }
    let mine = up(scene, id);
    let listed: std::collections::BTreeSet<String> = all.iter().map(|a| a.1.clone()).collect();
    let here = world(scene, Some(id)).inverse();
    for (i, n) in all {
        // What is below another of them comes along with that.
        if up(scene, &n).iter().any(|a| listed.contains(a)) {
            continue;
        }
        let bad = |code, m: String| cx.err(code, &format!("children/{i}"), m).with_id(id);
        if mine.contains(&n) {
            let m = format!("'{n}' is above '{id}', so it cannot be below it as well");
            return Err(bad(ErrorCode::ParentCycle, m));
        }
        let old = scene.nodes[&n].parent.clone();
        let by = here * world(scene, old.as_deref());
        if !by.abs_diff_eq(glam::DMat4::IDENTITY, 1e-12) {
            if scene.tracks.keys().any(|k| k.0 == n) {
                let m =
                    format!("'{n}' moves by keys of its own, which count from what it is below");
                return Err(bad(ErrorCode::InvalidValue, m).with_hint(
                    "Give the group no translation, rotation or scale; move it afterwards.",
                ));
            }
            let (s, r, t) = (by * scene.nodes[&n].local.matrix()).to_scale_rotation_translation();
            let node = Arc::make_mut(scene.nodes.get_mut(&n).expect("just required"));
            node.local = Trs {
                translation: t.to_array(),
                rotation: r.normalize().to_array(),
                scale: s.to_array(),
            };
        }
        detach(scene, &n, old.as_deref());
        Arc::make_mut(scene.nodes.get_mut(&n).expect("just required")).parent = Some(id.to_owned());
        attach(scene, &n, Some(id));
        ch.update(&n);
    }
    Ok(())
}

/// True if `new_parent` is `id` or a descendant of it.
fn creates_cycle(scene: &Scene, id: &str, new_parent: &str) -> bool {
    let mut cur = Some(new_parent);
    while let Some(c) = cur {
        if c == id {
            return true;
        }
        cur = scene.nodes.get(c).and_then(|n| n.parent.as_deref());
    }
    false
}

// ---------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------

fn valid_id(cx: &Ctx, field: &str, id: &str) -> Result<(), ErrorInfo> {
    if id.is_empty() || id.len() > MAX_ID_LEN || id.chars().any(char::is_control) {
        return Err(cx
            .err(ErrorCode::InvalidValue, field, format!("invalid ID {id:?}"))
            .with_hint(format!(
                "IDs are 1..{MAX_ID_LEN} characters without control characters."
            )));
    }
    Ok(())
}

const SHARED_IDS: &str = "All kinds share their IDs: a mesh, its material and the node that shows it need three names, such as cup_mesh, cup_mat and cup.";

fn new_id(scene: &Scene, cx: &Ctx, id: &str) -> Result<(), ErrorInfo> {
    new_id_at(scene, cx, "id", id)
}

fn new_id_at(scene: &Scene, cx: &Ctx, field: &str, id: &str) -> Result<(), ErrorInfo> {
    valid_id(cx, field, id)?;
    if let Some(k) = scene.kind_of(id) {
        return Err(cx
            .err(
                ErrorCode::DuplicateId,
                field,
                format!("ID '{id}' is already used by a {}", k.name()),
            )
            .with_id(id)
            .with_hint(if k == Kind::Mesh {
                "All kinds share their IDs: a mesh, its material and the node that shows it need three names, such as cup_mesh, cup_mat and cup. Meshes are not edited in place: make one under a new ID and set it with node.update, or scale the node."
            } else {
                SHARED_IDS
            }));
    }
    Ok(())
}

/// An upright camera cannot look up or down steeply.
fn level_enough(cx: &Ctx, cam: &Camera, field: &str) -> Result<(), ErrorInfo> {
    let up = DVec3::from_array(cam.up).normalize_or(DVec3::Y);
    let way = DVec3::from_array(cam.target) - DVec3::from_array(cam.eye);
    let rise = way.dot(up);
    if cam.upright && rise.abs() > (way - up * rise).length() * Camera::STEEPEST {
        let m = "an upright camera cannot look up or down by more than 71 degrees";
        return Err(cx
            .err(ErrorCode::InvalidValue, field, m)
            .with_hint("Stand further away, or leave `upright` out."));
    }
    Ok(())
}

/// For ops that create or replace (lights, cameras): returns whether it existed.
/// Validate and build a look-at camera (shared by `camera.look_at` and `camera.frame`).
#[allow(clippy::too_many_arguments)]
fn make_camera(
    cx: &Ctx,
    id: &str,
    eye: [f64; 3],
    target: [f64; 3],
    up: Option<[f64; 3]>,
    fov: f64,
    near: f64,
    far: f64,
) -> Result<Camera, ErrorInfo> {
    let up = finite3(cx, "up", up.unwrap_or([0.0, 1.0, 0.0]))?;
    let fwd = DVec3::from_array(target) - DVec3::from_array(eye);
    if fwd.length() < 1e-9 {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "target",
                "eye and target must differ",
            )
            .with_id(id));
    }
    if fwd.normalize().cross(DVec3::from_array(up)).length() < 1e-6 {
        return Err(cx
            .err(ErrorCode::InvalidValue, "up", "up is parallel to the view direction")
            .with_id(id)
            .with_hint("Pick an up vector that is not parallel to the view direction, e.g. [0,0,-1] for a top view."));
    }
    if !(0.1..=179.0).contains(&fov) {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "vertical_fov_deg",
                "field of view must be within 0.1..179 degrees",
            )
            .with_id(id));
    }
    if near <= 0.0 || far <= near {
        return Err(cx
            .err(ErrorCode::InvalidValue, "near", "need 0 < near < far")
            .with_id(id));
    }
    Ok(Camera {
        eye,
        target,
        up,
        vertical_fov_deg: fov,
        ortho_height: None,
        near,
        far,
        moves: Vec::new(),
        even: false,
        gentle: false,
        filmed: false,
        shift: [0.0; 2],
        upright: false,
    })
}

/// The height of a picture without perspective.
fn ortho_height(cx: &Ctx, id: &str, field: &str, v: f64) -> Result<f64, ErrorInfo> {
    let v = finite(cx, field, v)?;
    if !(1e-6..=1e9).contains(&v) {
        let m = format!("the height of the picture in metres must be above 0, got {v}");
        return Err(cx.err(ErrorCode::InvalidValue, field, m).with_id(id));
    }
    Ok(v)
}

/// `camera.move`: keys of a camera's way.
fn move_camera(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CameraMove,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let Some(old) = scene.cameras.get(&o.camera) else {
        return Err(unknown(scene, cx, "camera", &o.camera, Kind::Camera));
    };
    let mut cam = Camera::clone(old);
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.camera);
    if o.orbit.is_some() && !o.keys.is_empty() {
        return Err(bad("orbit", "send keys or an orbit, not both".into()));
    }
    if o.follow.is_some() && (o.orbit.is_some() || !o.keys.is_empty()) {
        let m = "send follow alone, without keys or an orbit";
        return Err(bad("follow", m.into()));
    }
    if o.keys.len() > 1000 {
        return Err(bad("keys", "at most 1000 keys".into()));
    }
    let mut keys: Vec<crate::model::CameraKey> = Vec::new();
    let far = |f: i64| f.unsigned_abs() > 1_000_000;
    if let Some(orbit) = &o.orbit {
        let from = orbit.from.unwrap_or(0);
        let degrees = finite(cx, "orbit/degrees", orbit.degrees.unwrap_or(360.0))?;
        if degrees.abs() > 36_000.0 || degrees == 0.0 {
            let m = format!("must be up to 36000 either way and not 0, got {degrees}");
            return Err(bad("orbit/degrees", m));
        }
        if orbit.to <= from || far(from) || far(orbit.to) {
            return Err(bad("orbit/to", format!("must be after from ({from})")));
        }
        let (eye, target) = (DVec3::from_array(cam.eye), DVec3::from_array(cam.target));
        let axis = DVec3::from_array(cam.up).normalize_or(DVec3::Y);
        // As many as keep the curve within a thousandth of the circle.
        let steps = (degrees.abs() / 10.0).ceil().max(2.0) as i64;
        for k in 0..=steps {
            let t = k as f64 / steps as f64;
            let turn = DQuat::from_axis_angle(axis, (degrees * t).to_radians());
            keys.push(crate::model::CameraKey {
                ticks: ((from as f64 + (orbit.to - from) as f64 * t)
                    * crate::model::TICKS_PER_FRAME as f64)
                    .round() as i64,
                eye: (target + turn * (eye - target)).to_array(),
                target: cam.target,
                vertical_fov_deg: cam.vertical_fov_deg,
                ortho_height: cam.ortho_height,
                up: None,
            });
        }
    }
    if let Some(f) = &o.follow {
        keys = geo::follow_ops::keys(scene, cx, &cam, o, f, ch)?;
    }
    let mut now = (cam.eye, cam.target, cam.vertical_fov_deg, cam.ortho_height);
    for (i, k) in o.keys.iter().enumerate() {
        let field = |f: &str| format!("keys/{i}/{f}");
        if far(k.frame) || (i > 0 && k.frame <= o.keys[i - 1].frame) {
            return Err(bad(
                &field("frame"),
                "frames must rise from key to key".into(),
            ));
        }
        if let Some(v) = k.eye {
            now.0 = finite3(cx, &field("eye"), v)?;
        }
        if let Some(v) = k.target {
            now.1 = finite3(cx, &field("target"), v)?;
        }
        if let Some(v) = k.vertical_fov_deg {
            if cam.ortho_height.is_some() {
                let m = format!(
                    "'{}' has no perspective, so no angle; use ortho_height",
                    o.camera
                );
                return Err(bad(&field("vertical_fov_deg"), m));
            }
            now.2 = finite(cx, &field("vertical_fov_deg"), v)?;
        }
        if let Some(v) = k.ortho_height {
            if cam.ortho_height.is_none() {
                let m = format!("'{}' has perspective; give it ortho_height first", o.camera);
                return Err(bad(&field("ortho_height"), m));
            }
            now.3 = Some(ortho_height(cx, &o.camera, &field("ortho_height"), v)?);
        }
        // The same checks as for a camera that stands still.
        make_camera(
            cx,
            &o.camera,
            now.0,
            now.1,
            Some(cam.up),
            now.2,
            // 0 without perspective.
            cam.near.max(f64::MIN_POSITIVE),
            cam.far,
        )
        .and_then(|k| {
            let k = Camera {
                upright: cam.upright,
                ..k
            };
            level_enough(cx, &k, "target").map_err(|e| e.with_id(&o.camera))
        })
        .map_err(|mut e| {
            e.message = format!("key {i} (frame {}): {}", k.frame, e.message);
            e.path = Some(format!("/ops/{}/keys/{i}", cx.index));
            e
        })?;
        keys.push(crate::model::CameraKey {
            ticks: k.frame * crate::model::TICKS_PER_FRAME,
            eye: now.0,
            target: now.1,
            vertical_fov_deg: now.2,
            ortho_height: now.3,
            up: None,
        });
    }
    cam.moves = keys;
    // A turn runs evenly, so that it can go round and round.
    cam.even = o.linear == Some(true) && !cam.moves.is_empty();
    cam.gentle = !o.keys.is_empty() && !cam.even && !cam.moves.is_empty();
    scene.cameras.insert(o.camera.clone(), Arc::new(cam));
    ch.update(&o.camera);
    Ok(())
}

/// `camera.frame`: aim at the centre of the subject's bounds and back off along
/// `direction` until every corner of every node's world box is inside the view.
fn frame_camera(
    scene: &Scene,
    cx: &Ctx,
    o: &p::CameraFrame,
) -> Result<(Camera, Option<String>), ErrorInfo> {
    use crate::framing::{self, Clip, FitError, FitParams};
    let fov = finite(cx, "vertical_fov_deg", o.vertical_fov_deg.unwrap_or(40.0))?;
    if !(1.0..=170.0).contains(&fov) {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "vertical_fov_deg",
                "field of view must be within 1..170 degrees",
            )
            .with_id(&o.id));
    }
    let aspect = finite(cx, "aspect", o.aspect.unwrap_or(1.0))?;
    if !(0.05..=20.0).contains(&aspect) {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "aspect",
                "aspect (width / height) must be within 0.05..20",
            )
            .with_id(&o.id));
    }
    let padding = finite(cx, "margin", o.margin.unwrap_or(0.15))?;
    if !(0.0..=4.0).contains(&padding) {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "margin",
                "margin is a padding fraction within 0..4, e.g. 0.1 for 10%",
            )
            .with_id(&o.id));
    }
    let clip = match (o.near, o.far) {
        (None, None) => Clip::Auto,
        (Some(_), None) | (None, Some(_)) => {
            let (given, missing) = if o.near.is_some() {
                ("near", "far")
            } else {
                ("far", "near")
            };
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    given,
                    format!("{given} needs {missing}: give both clip distances, or neither"),
                )
                .with_id(&o.id));
        }
        (Some(n), Some(f)) => {
            let near = finite(cx, "near", n)?;
            let far = finite(cx, "far", f)?;
            if near <= 0.0 {
                return Err(cx
                    .err(ErrorCode::InvalidValue, "near", "near must be above 0")
                    .with_id(&o.id));
            }
            if far <= near {
                return Err(cx
                    .err(ErrorCode::InvalidValue, "far", "far must be beyond near")
                    .with_id(&o.id));
            }
            Clip::Fixed { near, far }
        }
    };
    let bad = |field: &str, m: &str| Err(cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.id));
    if o.view.is_some() && o.direction.is_some() {
        return bad("view", "send a view or a direction, not both");
    }
    let ortho = o
        .ortho
        .unwrap_or(o.view.is_some() && o.vertical_fov_deg.is_none());
    if ortho && o.vertical_fov_deg.is_some() {
        let m = "without perspective there is no angle of view; leave vertical_fov_deg out";
        return bad("vertical_fov_deg", m);
    }
    let (from, top) = match o.view {
        None => ([0.0, 0.5, 1.0], [0.0, 1.0, 0.0]),
        Some(v) => match v {
            p::CameraView::Isometric => ([1.0, 1.0, 1.0], [0.0, 1.0, 0.0]),
            p::CameraView::Front => ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            p::CameraView::Back => ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            p::CameraView::Right => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            p::CameraView::Left => ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            p::CameraView::Top => ([0.0, 1.0, 0.0], [0.0, 0.0, -1.0]),
            p::CameraView::Bottom => ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        },
    };
    let dir = DVec3::from_array(finite3(cx, "direction", o.direction.unwrap_or(from))?);
    let up = DVec3::from_array(finite3(cx, "up", o.up.unwrap_or(top))?);
    let params = FitParams {
        direction: dir,
        up,
        fov_deg: fov,
        ortho,
        aspect,
        margin: padding,
        clip,
    };
    match framing::basis(dir, up) {
        Err(FitError::Direction) => {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    "direction",
                    "direction must be non-zero",
                )
                .with_id(&o.id))
        }
        Err(_) => {
            return Err(cx
                .err(ErrorCode::InvalidValue, "up", "up is parallel to direction")
                .with_id(&o.id)
                .with_hint("Pick an up vector that is not parallel to direction, e.g. [0,0,-1] for a top view."))
        }
        Ok(_) => {}
    }

    // Which nodes: each listed one with its box set (default: its subtree), or every
    // visible node.
    let ids: Vec<&str> = match &o.nodes {
        Some(list) => {
            let mut roots = Vec::with_capacity(list.len());
            for (i, id) in list.iter().enumerate() {
                if !scene.nodes.contains_key(id) {
                    let mut e = unknown(scene, cx, "nodes", id, Kind::Node);
                    e.path = Some(format!("/ops/{}/nodes/{i}", cx.index));
                    return Err(e);
                }
                roots.push(id.as_str());
            }
            framing::select(scene, &roots, o.bounds.unwrap_or(p::BoundsMode::Subtree))
        }
        None => {
            let mut all = scene.nodes_in_order();
            all.retain(|id| scene.effectively_visible(id));
            all
        }
    };
    let pose = crate::eval::Pose::try_evaluate_nodes(scene, o.frame.map(|f| f as f64), &ids)
        .map_err(|e| constrained_read(cx, e))?;
    let boxes: Vec<_> = ids
        .iter()
        .filter_map(|id| pose.node_bounds(scene, id))
        .filter(|b| !b.is_empty())
        .collect();
    let fit = match framing::fit(&boxes, &params) {
        Ok(f) => f,
        Err(FitError::TooDeep { required_far }) => {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    "far",
                    format!("the subject reaches {required_far:.4} m from the camera, beyond far"),
                )
                .with_id(&o.id)
                .with_hint(format!("Set far to at least {:.4}, or leave near and far out.", required_far)))
        }
        Err(_) => {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    "nodes",
                    "nothing visible with a mesh to frame",
                )
                .with_id(&o.id)
                .with_hint("Add a mesh node first, or list nodes that have meshes (bounds \"subtree\" includes their children)."))
        }
    };
    let warning = (clip == Clip::Auto && fit.nearest_depth < 1e-3).then(|| {
        format!(
            "FRAME_NEAR: camera '{}' is {:.2e} m from the closest part of the subject, closer than any near clip; use explicit near and far",
            o.id, fit.nearest_depth
        )
    });
    let mut cam = make_camera(
        cx,
        &o.id,
        fit.eye.to_array(),
        fit.center.to_array(),
        Some(up.to_array()),
        fov,
        fit.near,
        fit.far,
    )?;
    cam.ortho_height = fit.ortho_height;
    if ortho && o.near.is_none() {
        cam.near = 0.0;
    }
    if let Some(cut) = o.cut {
        let cut = finite(cx, "cut", cut)?;
        // The axis it looks along.
        let k = match o.view {
            Some(p::CameraView::Left | p::CameraView::Right) => 0,
            Some(p::CameraView::Top | p::CameraView::Bottom) => 1,
            Some(p::CameraView::Front | p::CameraView::Back) => 2,
            _ => {
                let m = "a cut needs a view: front, back, left, right, top or bottom";
                return bad("cut", m);
            }
        };
        if !ortho || o.near.is_some() {
            return bad("cut", "a cut does not go with near or with perspective");
        }
        let deep = (cut - cam.eye[k]) * cam.ahead().to_array()[k];
        if deep >= fit.farthest_depth - 1e-9 {
            let m = format!("nothing lies beyond {cut}");
            return bad("cut", &m);
        }
        cam.near = deep.max(0.0);
    }
    Ok((cam, warning))
}

/// The sun `up` degrees high, as strong and as red as it is there.
pub(crate) fn sun_light(up: f64, around: f64, shadows: bool) -> Light {
    let (lux, color) = crate::sky::sun(up);
    Light::Directional {
        direction: crate::values::from_sky(up, around),
        lux,
        color,
        shadows,
        moon: None,
    }
}

fn upsert_id(scene: &Scene, cx: &Ctx, id: &str, kind: Kind) -> Result<bool, ErrorInfo> {
    valid_id(cx, "id", id)?;
    match scene.kind_of(id) {
        None => Ok(false),
        Some(k) if k == kind => Ok(true),
        Some(k) => Err(cx
            .err(
                ErrorCode::DuplicateId,
                "id",
                format!("ID '{id}' is already used by a {}", k.name()),
            )
            .with_id(id)
            .with_hint(SHARED_IDS)),
    }
}

/// A skinned node's mesh must have the content the skin's weights were made for.
fn check_skin_mesh(
    scene: &Scene,
    cx: &Ctx,
    node: &str,
    mesh: Option<&str>,
    skin: &str,
) -> Result<(), ErrorInfo> {
    let want = &scene.skins[skin].mesh_hash;
    let ok = mesh
        .and_then(|m| scene.meshes.get(m))
        .is_some_and(|m| &m.hash == want);
    if ok {
        return Ok(());
    }
    Err(cx
        .err(
            ErrorCode::InvalidValue,
            "skin",
            format!("skin '{skin}' was made for a different mesh than node '{node}' has"),
        )
        .with_id(node)
        .with_hint(
            "A skin's weights belong to one mesh; create a skin for this mesh with skin.create.",
        ))
}

/// Checks one of a node's `materials`.
fn face_material(
    scene: &Scene,
    cx: &Ctx,
    mesh: Option<&str>,
    tag: &str,
    material: &str,
) -> Result<(), ErrorInfo> {
    let field = format!("materials/{}", tag.replace('~', "~0").replace('/', "~1"));
    require(scene, cx, &field, material, Kind::Material)?;
    let Some(asset) = mesh.and_then(|m| scene.meshes.get(m)) else {
        let text = "materials by face need a mesh";
        return Err(cx.err(ErrorCode::InvalidValue, "materials", text));
    };
    if asset.tags.iter().any(|t| t == tag) {
        return Ok(());
    }
    let text = format!("the mesh has no face with the tag '{tag}'");
    let mut e = cx.err(ErrorCode::UnknownTag, &field, text);
    e.candidates = suggest(tag, asset.tags.iter().map(String::as_str));
    let hint = "mesh.modify with a \"tag\" step names faces";
    Err(e.with_hint(match asset.tags.is_empty() {
        true => format!("It has no tags. {hint}."),
        false => format!("Its face tags are: {}. {hint}.", asset.tags.join(", ")),
    }))
}

fn require(scene: &Scene, cx: &Ctx, field: &str, id: &str, kind: Kind) -> Result<(), ErrorInfo> {
    match scene.kind_of(id) {
        Some(k) if k == kind => Ok(()),
        Some(k) => {
            let m = format!("'{id}' is a {}, not a {}", k.name(), kind.name());
            let mut e = cx.err(ErrorCode::WrongKind, field, m).with_id(id);
            if (k, kind) == (Kind::Mesh, Kind::Node) {
                let shows = |n: &&String| scene.nodes[*n].mesh.as_deref() == Some(id);
                let all: Vec<String> = scene.nodes.keys().filter(shows).take(3).cloned().collect();
                e = match all.first() {
                    Some(n) => e.with_hint(format!("The node '{n}' shows it.")),
                    None => e.with_hint("No node shows it yet: node.create gives it one."),
                };
                e.candidates = all;
            }
            Err(e)
        }
        None => Err(unknown(scene, cx, field, id, kind)),
    }
}

fn unknown(scene: &Scene, cx: &Ctx, field: &str, id: &str, kind: Kind) -> ErrorInfo {
    let code = match kind {
        Kind::Mesh => ErrorCode::UnknownMesh,
        Kind::Texture => ErrorCode::UnknownTexture,
        Kind::Material => ErrorCode::UnknownMaterial,
        Kind::Node => ErrorCode::UnknownNode,
        Kind::Camera => ErrorCode::UnknownCamera,
        Kind::Light | Kind::Skin => ErrorCode::UnknownId,
        Kind::Constraint => ErrorCode::UnknownConstraint,
        Kind::Volume => ErrorCode::UnknownId,
    };
    let mut e = cx
        .err(code, field, format!("no {} named '{id}'", kind.name()))
        .with_id(id)
        .with_hint(format!("Create the {} before referencing it.", kind.name()));
    e.candidates = suggest(id, scene.ids_of(kind));
    e
}

/// Up to three IDs within a small edit distance of `id`.
pub fn suggest<'a>(id: &str, pool: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut scored: Vec<(usize, &str)> = pool
        .into_iter()
        .map(|c| (levenshtein(id, c), c))
        .filter(|(d, c)| *d <= 2.max(id.len() / 3) || c.contains(id) || id.contains(*c))
        .collect();
    scored.sort();
    scored
        .into_iter()
        .take(3)
        .map(|(_, c)| c.to_owned())
        .collect()
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != *cb))
                .min(prev[j + 1] + 1)
                .min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

const OUT_OF_RANGE: &str = "numbers must be finite and at most 1e12 in size";

/// Every value finite and within [`MAX_VALUE`].
fn in_range(v: &[f64]) -> bool {
    v.iter().all(|x| x.abs() <= MAX_VALUE)
}

fn finite(cx: &Ctx, field: &str, v: f64) -> Result<f64, ErrorInfo> {
    finite3(cx, field, [v, 0.0, 0.0]).map(|v| v[0])
}

fn finite3(cx: &Ctx, field: &str, v: [f64; 3]) -> Result<[f64; 3], ErrorInfo> {
    if in_range(&v) {
        Ok(v)
    } else {
        Err(cx.err(ErrorCode::InvalidValue, field, OUT_OF_RANGE))
    }
}

/// Where a spot or area light points: `direction`, or towards `target`, or down.
fn light_aim(
    cx: &Ctx,
    id: &str,
    position: [f64; 3],
    direction: Option<[f64; 3]>,
    target: Option<[f64; 3]>,
) -> Result<DVec3, ErrorInfo> {
    let (field, dir) = match (direction, target) {
        (Some(_), Some(_)) => {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    "target",
                    "give direction or target, not both",
                )
                .with_id(id))
        }
        (Some(d), None) => ("direction", DVec3::from_array(finite3(cx, "direction", d)?)),
        (None, Some(t)) => (
            "target",
            DVec3::from_array(finite3(cx, "target", t)?) - DVec3::from_array(position),
        ),
        (None, None) => ("direction", DVec3::NEG_Y),
    };
    if dir.length() < 1e-12 {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                field,
                "the light must point somewhere: direction is zero or target equals position",
            )
            .with_id(id));
    }
    Ok(dir)
}

/// A point or spot light's bulb radius: finite and not negative, if given.
fn light_radius(cx: &Ctx, id: &str, radius: Option<f64>) -> Result<Option<f64>, ErrorInfo> {
    let Some(r) = radius else {
        return Ok(None);
    };
    let r = finite(cx, "radius", r)?;
    if r < 0.0 {
        return Err(cx
            .err(ErrorCode::InvalidValue, "radius", "radius must be >= 0")
            .with_id(id));
    }
    Ok(Some(r))
}

fn non_negative3(cx: &Ctx, field: &str, v: [f64; 3]) -> Result<[f64; 3], ErrorInfo> {
    let v = finite3(cx, field, v)?;
    if v.iter().any(|&x| x < 0.0) {
        return Err(cx.err(ErrorCode::InvalidValue, field, "values must be >= 0"));
    }
    Ok(v)
}

fn unit01(cx: &Ctx, field: &str, v: f64) -> Result<f64, ErrorInfo> {
    let v = finite(cx, field, v)?;
    if !(0.0..=1.0).contains(&v) {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            field,
            format!("{field} must be within 0..1, got {v}"),
        ));
    }
    Ok(v)
}

/// How light gets through, apart from glass itself.
#[derive(Default)]
struct Look {
    opacity: Option<f64>,
    blend: Option<bool>,
    cutoff: Option<f64>,
    attenuation: (Option<[f64; 3]>, Option<f64>),
}

#[allow(clippy::too_many_arguments)]
fn set_material_fields(
    cx: &Ctx,
    m: &mut Material,
    base_color: Option<[f64; 4]>,
    metallic: Option<f64>,
    roughness: Option<f64>,
    emissive: Option<[f64; 3]>,
    (transmission, ior): (Option<f64>, Option<f64>),
    look: Look,
    double_sided: Option<bool>,
) -> Result<(), ErrorInfo> {
    if let Some(c) = base_color {
        for (k, v) in c.iter().enumerate() {
            unit01(cx, &format!("base_color/{k}"), *v)?;
        }
        m.base_color = c;
    }
    if let Some(v) = metallic {
        m.metallic = unit01(cx, "metallic", v)?;
    }
    if let Some(v) = roughness {
        m.roughness = unit01(cx, "roughness", v)?;
    }
    if let Some(e) = emissive {
        m.emissive = non_negative3(cx, "emissive", e)?;
    }
    if let Some(t) = transmission {
        m.transmission = unit01(cx, "transmission", t)?;
    }
    if let Some(i) = ior {
        if !(1.0..=4.0).contains(&i) {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                "ior",
                format!("ior must be within 1..4 (water 1.33, glass 1.5, diamond 2.4), got {i}"),
            ));
        }
        m.ior = i;
    }
    if let Some(o) = look.opacity {
        m.base_color[3] = unit01(cx, "opacity", o)?;
    }
    if let Some(b) = look.blend {
        m.alpha_blend = b;
        if b {
            m.alpha_cutoff = None;
        }
    }
    if let Some(a) = look.cutoff {
        if look.blend == Some(true) {
            let m = "alpha_cutoff cuts holes, alpha_blend blends: give one of them";
            return Err(cx.err(ErrorCode::InvalidValue, "alpha_cutoff", m));
        }
        m.alpha_cutoff = Some(unit01(cx, "alpha_cutoff", a)?);
        m.alpha_blend = false;
    }
    let (color, distance) = look.attenuation;
    if color.is_some() || distance.is_some() {
        let had = m.attenuation.unwrap_or(([1.0; 3], 0.1));
        let color = color.unwrap_or(had.0);
        for (k, v) in color.iter().enumerate() {
            unit01(cx, &format!("attenuation_color/{k}"), *v)?;
        }
        let distance = distance.unwrap_or(had.1);
        if !(1e-5..=1e6).contains(&distance) {
            let m = format!("attenuation_distance is in metres, above 0, got {distance}");
            return Err(cx.err(ErrorCode::InvalidValue, "attenuation_distance", m));
        }
        m.attenuation = (color != [1.0; 3]).then_some((color, distance));
    }
    if let Some(d) = double_sided {
        m.double_sided = d;
    }
    Ok(())
}

/// A picture from a file, a formula, a drawing or several files.
fn texture(
    cx: &Ctx,
    o: &p::TextureCreate,
    assets: &dyn AssetLoader,
    scene_fps: f64,
    ch: &mut Changes,
) -> Result<TextureAsset, ErrorInfo> {
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m);
    let from_svg = |bytes: &[u8], field: &str| geo::decal_ops::svg_png(cx, field, bytes, o.pixels);
    let load = |field: &str, path: &str| {
        assets.load(path).map_err(|mut e| {
            e.path = Some(format!("/ops/{}/{field}", cx.index));
            e.op_index = Some(cx.index);
            e
        })
    };
    let fps = match o.fps {
        Some(f) if !(0.01..=1000.0).contains(&f) => {
            return Err(bad("fps", "fps must be between 0.01 and 1000".into()));
        }
        fps => fps,
    };
    let from = o.from.unwrap_or(0);
    if from.abs() > MAX_FRAME {
        return Err(bad(
            "from",
            format!("from must be within -{MAX_FRAME}..{MAX_FRAME}"),
        ));
    }
    let most = o
        .pixels
        .unwrap_or(1024)
        .clamp(1, crate::model::MAX_TEXTURE_SIZE);
    let film = |field: &str, mut stills: Vec<engine3d_import::image::Still>| {
        if let Some(fps) = fps {
            stills.iter_mut().for_each(|s| s.1 = 1.0 / fps);
        }
        TextureAsset::from_stills(stills, from, o.once.unwrap_or(false)).map_err(|m| bad(field, m))
    };
    let only = [&o.data_base64, &o.svg].iter().all(|v| v.is_none())
        && o.pattern.is_none()
        && o.frames.is_none();
    let part = FilmPart {
        start: o.start.unwrap_or(0.0),
        seconds: o.seconds,
        fps,
        most: engine3d_import::image::MOST_FRAMES,
        side: most,
        pixels: engine3d_import::image::MOST_PIXELS,
    };
    if !(0.0..=1e6).contains(&part.start) {
        return Err(bad("start", "start must be 0 or more".into()));
    }
    if part.seconds.is_some_and(|s| !(s > 0.0 && s <= 1e6)) {
        return Err(bad("seconds", "seconds must be more than 0".into()));
    }
    if let Some(reel) = o
        .path
        .as_ref()
        .filter(|_| only)
        .and_then(|path| assets.film(path, &part))
    {
        let name = o.path.as_deref().unwrap_or_default();
        let reel = reel.map_err(|mut e| {
            e.path = Some(format!("/ops/{}/path", cx.index));
            e.op_index = Some(cx.index);
            e
        })?;
        let count = reel.stills.len();
        let (each, shown) = (1.0 / reel.fps, count as f64 / reel.fps);
        let files: Vec<_> = reel
            .stills
            .into_iter()
            .map(|b| (b, name.to_owned()))
            .collect();
        let stills = engine3d_import::image::sequence(&files, most, each);
        let stills = stills.map_err(|m| bad("path", m))?;
        let asset = TextureAsset::from_stills(stills, from, o.once.unwrap_or(false));
        let asset = asset.map_err(|m| bad("path", m))?;
        let mut note = format!(
            "{}: {count} pictures of {}x{}, {:.4} a second, {shown:.2} s: frames {from} to {}",
            o.id,
            asset.width,
            asset.height,
            reel.fps,
            from + (shown * scene_fps).round() as i64 - 1,
        )
        .replace(".0000 a second", " a second");
        if let (true, Some(long)) = (reel.cut, reel.long) {
            note += &format!(
                ". The video is {long:.1} s long; start and seconds take another part of it"
            );
        }
        ch.notes.push(note);
        return Ok(asset);
    }
    for (field, there) in [
        ("start", o.start.is_some()),
        ("seconds", o.seconds.is_some()),
    ] {
        if there {
            return Err(bad(field, format!("{field} is for a video in `path`")));
        }
    }
    let (field, name, bytes) = match (&o.path, &o.data_base64, &o.pattern, &o.svg, &o.frames) {
        (None, None, None, Some(svg), None) => ("svg", "", from_svg(svg.as_bytes(), "svg")?),
        (Some(path), None, None, None, None) => ("path", path.as_str(), load("path", path)?),
        (None, None, Some(p), None, None) => {
            ("pattern", "", geo::make_ops::pattern_png(cx, &o.id, p)?)
        }
        (None, Some(data), None, None, None) => {
            let read = base64::engine::general_purpose::STANDARD.decode(data.trim());
            let bytes = read.map_err(|e| bad("data_base64", format!("bad base64: {e}")))?;
            ("data_base64", "", bytes)
        }
        (None, None, None, None, Some(paths)) => {
            let many = engine3d_import::image::MOST_FRAMES;
            let mut named = Vec::new();
            for (i, path) in paths.iter().enumerate().take(many + 1) {
                if path.contains('*') {
                    named.extend(assets.list(path).map_err(|mut e| {
                        e.path = Some(format!("/ops/{}/frames/{i}", cx.index));
                        e.op_index = Some(cx.index);
                        e
                    })?);
                } else {
                    named.push(path.clone());
                }
            }
            let paths = named;
            if paths.is_empty() || paths.len() > many {
                let m = format!("frames takes 1 to {many} files, got {}", paths.len());
                return Err(bad("frames", m));
            }
            let mut files = Vec::with_capacity(paths.len());
            for (i, path) in paths.iter().enumerate() {
                files.push((load(&format!("frames/{i}"), path)?, path.clone()));
            }
            let stills = engine3d_import::image::sequence(&files, most, 1.0 / fps.unwrap_or(12.0));
            return film("frames", stills.map_err(|m| bad("frames", m))?);
        }
        _ => {
            let m = "texture.create needs exactly one of `pattern`, `svg`, `path`, `data_base64` or `frames`";
            return Err(bad("", m.into()));
        }
    };
    if engine3d_import::image::may_move(&bytes) {
        let stills = engine3d_import::image::moving(&bytes, most).map_err(|m| bad(field, m))?;
        return film(field, stills);
    }
    if let Some(f) = [
        ("fps", fps.is_some()),
        ("from", o.from.is_some()),
        ("once", o.once.is_some()),
    ]
    .iter()
    .find(|f| f.1)
    {
        return Err(bad(f.0, "this picture does not move".into())
            .with_hint("Give a video, an animated GIF or PNG, or several files in `frames`."));
    }
    let bytes = if geo::decal_ops::is_svg(&bytes) {
        from_svg(&bytes, field)?
    } else {
        engine3d_import::image::to_png(bytes, name).map_err(|m| bad(field, m))?
    };
    TextureAsset::from_png(bytes).map_err(|m| bad(field, m))
}

fn set_place(
    cx: &Ctx,
    place: &mut crate::model::UvPlace,
    scale: Option<p::Each>,
    offset: Option<[f64; 2]>,
    turn_deg: Option<f64>,
) -> Result<(), ErrorInfo> {
    const MOST: f64 = crate::values::MOST_TILES;
    let pair = |field: &str, v: [f64; 2]| {
        if v.iter().all(|v| v.abs() <= MOST) {
            return Ok(v);
        }
        let m = format!("{field} must be within -{MOST}..{MOST}");
        Err(cx.err(ErrorCode::InvalidValue, field, m))
    };
    if let Some(v) = scale {
        let v = match v {
            p::Each::Both(v) => [v; 2],
            p::Each::Two(v) => v,
        };
        if v.contains(&0.0) {
            let m = "a picture that repeats 0 times cannot be seen; 1 shows it once";
            return Err(cx.err(ErrorCode::InvalidValue, "texture_scale", m));
        }
        place.scale = pair("texture_scale", v)?;
    }
    if let Some(v) = offset {
        place.offset = pair("texture_offset", v)?;
    }
    if let Some(v) = turn_deg {
        place.turn_deg = finite(cx, "texture_turn_deg", v)?;
    }
    Ok(())
}

fn set_finish(
    cx: &Ctx,
    f: &mut Finish,
    [coat, coat_roughness, sheen_roughness, subsurface]: [Option<f64>; 4],
    sheen: Option<[f64; 3]>,
    subsurface_color: Option<[f64; 3]>,
) -> Result<(), ErrorInfo> {
    for (field, v, to) in [
        ("coat", coat, &mut f.coat),
        ("coat_roughness", coat_roughness, &mut f.coat_roughness),
        ("sheen_roughness", sheen_roughness, &mut f.sheen_roughness),
        ("subsurface", subsurface, &mut f.subsurface),
    ] {
        if let Some(v) = v {
            *to = unit01(cx, field, v)?;
        }
    }
    let color = |field: &str, c: [f64; 3]| -> Result<[f64; 3], ErrorInfo> {
        for (k, v) in c.iter().enumerate() {
            unit01(cx, &format!("{field}/{k}"), *v)?;
        }
        Ok(c)
    };
    if let Some(c) = sheen {
        f.sheen = color("sheen", c)?;
    }
    if let Some(c) = subsurface_color {
        f.subsurface_color = Some(color("subsurface_color", c)?);
    }
    Ok(())
}

/// The colour of a light, from a temperature, a tint or both.
fn light_color(
    cx: &Ctx,
    color: Option<[f64; 3]>,
    kelvin: Option<f64>,
) -> Result<[f64; 3], ErrorInfo> {
    let color = non_negative3(cx, "color", color.unwrap_or([1.0; 3]))?;
    let Some(k) = kelvin else {
        return Ok(color);
    };
    if !(1000.0..=40000.0).contains(&k) {
        let m = format!("kelvin must be within 1000..40000, got {k}");
        return Err(cx
            .err(ErrorCode::InvalidValue, "kelvin", m)
            .with_hint("2700 is a warm bulb, 4500 neutral, 6500 daylight."));
    }
    // White is 6500, as on screens.
    let [body, white] = [k, 6500.0].map(engine3d_geometry::expr::blackbody);
    let own = body / white;
    // As bright as white: the lumens stay what they say.
    let bright = own.dot(glam::DVec3::new(0.2126, 0.7152, 0.0722));
    Ok((glam::DVec3::from_array(color) * own / bright).to_array())
}

/// The node a light goes along with.
fn set_parent(
    scene: &mut Scene,
    cx: &Ctx,
    light: &str,
    parent: &Option<String>,
) -> Result<(), ErrorInfo> {
    scene.carried.remove(light);
    if let Some(node) = parent {
        require(scene, cx, "parent", node, Kind::Node)?;
        scene.carried.insert(light.to_owned(), node.clone());
    }
    Ok(())
}

type Profiled = (
    Option<Arc<crate::lamp::Shape>>,
    Option<[f64; 4]>,
    Option<f64>,
);

/// Which way a bulb's light goes, how it stands, and the lumens its file says.
fn light_profile(
    cx: &Ctx,
    o: &p::LightPoint,
    assets: &dyn AssetLoader,
) -> Result<Profiled, ErrorInfo> {
    use crate::lamp::{stand, Shape, NAMES};
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.id);
    let Some(name) = &o.profile else {
        let given = [
            ("direction", o.direction.is_some()),
            ("target", o.target.is_some()),
            ("turn_deg", o.turn_deg.is_some()),
        ];
        if let Some((field, _)) = given.iter().find(|g| g.1) {
            let m = format!("a bare bulb shines every way alike, so {field} needs a profile");
            return Err(bad(field, m)
                .with_hint("light.spot makes a cone; profile \"downlight\" a real lamp."));
        }
        return Ok((None, None, None));
    };
    let aim = light_aim(cx, &o.id, o.position, o.direction, o.target)?;
    let turn = stand(aim, finite(cx, "turn_deg", o.turn_deg.unwrap_or(0.0))?);
    let turn = Some(turn.to_array());
    if let Some(shape) = NAMES
        .contains(&name.as_str())
        .then(|| Shape::named(name))
        .flatten()
    {
        return Ok((Some(Arc::new(shape)), turn, None));
    }
    if !name.to_ascii_lowercase().ends_with(".ies") {
        let m = format!(
            "no profile '{name}'; there are {}, or a path to an .ies file",
            NAMES.join(", ")
        );
        return Err(bad("profile", m));
    }
    let bytes = assets.load(name).map_err(|mut e| {
        e.path = Some(format!("/ops/{}/profile", cx.index));
        e.op_index = Some(cx.index);
        e
    })?;
    let (shape, lumens) = Shape::read(name, &String::from_utf8_lossy(&bytes))
        .map_err(|m| bad("profile", format!("'{name}' cannot be read: {m}")))?;
    Ok((Some(Arc::new(shape)), turn, Some(lumens)))
}

/// Most different lists of nodes that lights are for: one bit each for everything drawn.
pub const MOST_LINKS: usize = 24;

/// The nodes a light is for.
fn set_links(
    scene: &mut Scene,
    cx: &Ctx,
    light: &str,
    only: &Option<p::Names>,
    except: &Option<p::Names>,
) -> Result<(), ErrorInfo> {
    scene.links.remove(light);
    let all = |field: &str, names: &p::Names| -> Result<BTreeSet<String>, ErrorInfo> {
        let mut out = BTreeSet::new();
        for (i, name) in names.list().iter().enumerate() {
            let field = match names {
                p::Names::One(_) => field.to_owned(),
                p::Names::Many(_) => format!("{field}/{i}"),
            };
            let some = meant(scene, name);
            if some.is_empty() {
                let m = format!("no node's name fits '{name}'");
                return Err(cx.err(ErrorCode::UnknownNode, &field, m).with_id(light));
            }
            for n in some {
                require(scene, cx, &field, &n, Kind::Node)?;
                out.insert(n);
            }
        }
        Ok(out)
    };
    let links = crate::model::Links {
        only: only.as_ref().map(|n| all("only", n)).transpose()?,
        except: (except.as_ref().map(|n| all("except", n)).transpose()?).unwrap_or_default(),
    };
    if links.only.is_none() && links.except.is_empty() {
        return Ok(());
    }
    let mut kinds: Vec<&crate::model::Links> = scene.links.values().map(|l| &**l).collect();
    kinds.push(&links);
    let kinds = (0..kinds.len()).filter(|&i| !kinds[..i].contains(&kinds[i]));
    if kinds.count() > MOST_LINKS {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                if only.is_some() { "only" } else { "except" },
                format!("lights can have {MOST_LINKS} different lists of nodes at most"),
            )
            .with_id(light)
            .with_hint("Lights with the same list count once."));
    }
    scene.links.insert(light.to_owned(), Arc::new(links));
    Ok(())
}

/// Who does not see a node from now on.
fn hide(scene: &mut Scene, node: &str, from: &Option<Vec<p::HideFrom>>) {
    match from.as_deref() {
        None => {}
        Some([]) => {
            scene.hides.remove(node);
        }
        Some(from) => {
            (scene.hides).insert(node.to_owned(), from.iter().copied().collect());
        }
    }
}

/// Soap colours and rainbows.
fn set_film(
    cx: &Ctx,
    f: &mut Finish,
    [iridescence, film_ior, dispersion]: [Option<f64>; 3],
    film_nm: Option<p::Each>,
) -> Result<(), ErrorInfo> {
    let within = |field: &str, v: f64, least: f64, most: f64| {
        if v >= least && v <= most {
            return Ok(v);
        }
        Err(cx.err(
            ErrorCode::InvalidValue,
            field,
            format!("must be {least} to {most}, got {v}"),
        ))
    };
    if let Some(v) = iridescence {
        f.iridescence = unit01(cx, "iridescence", v)?;
    }
    if let Some(v) = film_ior {
        f.film_ior = within("film_ior", v, 1.0, 3.0)?;
    }
    if let Some(v) = dispersion {
        f.dispersion = within("dispersion", v, 0.0, 5.0)?;
    }
    if let Some(v) = film_nm {
        let v = match v {
            p::Each::Both(v) => [v; 2],
            p::Each::Two(v) => v,
        };
        for v in v {
            within("film_nm", v, 0.0, 1000.0)?;
        }
        f.film_nm = v;
    }
    Ok(())
}

fn quat_from_input(cx: &Ctx, field: &str, q: [f64; 4]) -> Result<DQuat, ErrorInfo> {
    let in_range = in_range(&q);
    let q = DQuat::from_array(q);
    if !in_range || q.length() < 1e-9 {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                field,
                "rotation must be a finite, non-zero XYZW quaternion",
            )
            .with_hint("Identity is [0,0,0,1]."));
    }
    Ok(q.normalize())
}

/// `[axis_x, axis_y, axis_z, degrees]` to a quaternion; the axis is normalised and must be
/// finite and non-zero.
fn quat_from_axis_angle_input(cx: &Ctx, field: &str, v: [f64; 4]) -> Result<DQuat, ErrorInfo> {
    let axis = DVec3::new(v[0], v[1], v[2]);
    if !in_range(&v) || axis.length() < 1e-9 {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                field,
                "axis-angle must be [axis_x, axis_y, axis_z, degrees] with a finite, non-zero axis",
            )
            .with_hint("A quarter turn about Y is [0,1,0,90]."));
    }
    Ok(DQuat::from_axis_angle(axis.normalize(), v[3].to_radians()))
}

/// Rotation applied X first, then Y, then Z (extrinsic), i.e. `Rz * Ry * Rx`.
pub fn quat_from_euler_deg(e: [f64; 3]) -> DQuat {
    DQuat::from_rotation_z(e[2].to_radians())
        * DQuat::from_rotation_y(e[1].to_radians())
        * DQuat::from_rotation_x(e[0].to_radians())
}

fn set_trs(
    cx: &Ctx,
    trs: &mut Trs,
    translation: Option<[f64; 3]>,
    rotation: Option<[f64; 4]>,
    euler: Option<[f64; 3]>,
    axis_angle: Option<[f64; 4]>,
    scale: Option<[f64; 3]>,
) -> Result<(), ErrorInfo> {
    if let Some(t) = translation {
        trs.translation = finite3(cx, "translation", t)?;
    }
    let given = [rotation.is_some(), euler.is_some(), axis_angle.is_some()];
    if given.iter().filter(|g| **g).count() > 1 {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            "rotation",
            "give one of rotation, rotation_euler_deg or rotation_axis_angle_deg",
        ));
    }
    if let Some(q) = rotation {
        trs.rotation = quat_from_input(cx, "rotation", q)?.to_array();
    }
    if let Some(e) = euler {
        trs.rotation = quat_from_euler_deg(finite3(cx, "rotation_euler_deg", e)?).to_array();
    }
    if let Some(v) = axis_angle {
        trs.rotation = quat_from_axis_angle_input(cx, "rotation_axis_angle_deg", v)?.to_array();
    }
    // -0 is 0, so the scene hash sees the same rotation as a comparison does.
    trs.rotation = trs.rotation.map(|v| v + 0.0);
    trs.translation = trs.translation.map(|v| v + 0.0);
    if let Some(s) = scale {
        let s = finite3(cx, "scale", s)?;
        if s.contains(&0.0) {
            return Err(cx
                .err(
                    ErrorCode::InvalidDimension,
                    "scale",
                    "scale components must be non-zero",
                )
                .with_hint("Use visible: false to hide a node instead of scaling it to zero."));
        }
        trs.scale = s;
    }
    Ok(())
}

/// How many spans of at most 90 degrees a turn of `deg` between two keys `ticks` apart
/// needs. Refused when they would not fit between the keys or in the track, which also
/// stops a mistyped angle from filling memory.
fn turn_pieces(
    cx: &Ctx,
    k: usize,
    deg: f64,
    ticks: i64,
    keys_so_far: usize,
) -> Result<i64, ErrorInfo> {
    let pieces = (deg / 90.0).ceil().max(1.0) as i64;
    if pieces > ticks || pieces > (MAX_TRACK_KEYS - keys_so_far.min(MAX_TRACK_KEYS)) as i64 {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                &format!("keys/{k}/1"),
                format!("a turn of {deg} degrees since the previous key is too large to animate"),
            )
            .with_hint(format!(
                "Turns are stored as steps of 90 degrees: at most one per tick (1/{TICKS_PER_FRAME} frame) and {MAX_TRACK_KEYS} per track."
            )));
    }
    Ok(pieces)
}

/// Validate and normalise a `track.set` into a stored track.
fn build_track(
    cx: &Ctx,
    o: &p::TrackSet,
    warnings: &mut Vec<String>,
) -> Result<(TrackPath, Track), ErrorInfo> {
    if o.keys.is_empty() {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            "keys",
            "a track needs at least one key",
        ));
    }
    if o.keys.len() > MAX_TRACK_KEYS {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            "keys",
            format!("at most {MAX_TRACK_KEYS} keys"),
        ));
    }
    let width = match o.path {
        TrackPath::Rotation | TrackPath::RotationAxisAngleDeg => 4,
        _ => 3,
    };
    let is_rot = matches!(
        o.path,
        TrackPath::Rotation | TrackPath::RotationEulerDeg | TrackPath::RotationAxisAngleDeg
    );
    let way = o
        .interpolation
        .unwrap_or(if is_rot { Ease::Slerp } else { Ease::Linear });
    if way == Ease::Slerp && !is_rot {
        return Err(cx.err(
            ErrorCode::InvalidValue,
            "interpolation",
            "slerp applies to rotation tracks only",
        ));
    }
    if way == Ease::Linear && is_rot {
        warnings.push(format!(
            "track {}/{:?}: linear rotation treated as slerp",
            o.node, o.path
        ));
    }
    let interpolation = ease::stored(way, is_rot);
    let curved = ease::curved(way);

    let mut prev_frame = i64::MIN;
    for (k, (frame, value)) in o.keys.iter().enumerate() {
        if *frame <= prev_frame {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                &format!("keys/{k}/0"),
                "key frames must be strictly increasing",
            ));
        }
        if !(-MAX_FRAME..=MAX_FRAME).contains(frame) {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                &format!("keys/{k}/0"),
                format!("key frames must be within -{MAX_FRAME}..{MAX_FRAME}"),
            ));
        }
        prev_frame = *frame;
        if value.len() != width {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                &format!("keys/{k}/1"),
                format!("expected {width} values, got {}", value.len()),
            ));
        }
        if !in_range(value) {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                &format!("keys/{k}/1"),
                OUT_OF_RANGE,
            ));
        }
        if o.path == TrackPath::Scale && value.contains(&0.0) {
            return Err(cx.err(
                ErrorCode::InvalidDimension,
                &format!("keys/{k}/1"),
                "scale components must be non-zero",
            ));
        }
    }

    let mut keys: Vec<(i64, Vec<f64>)> = Vec::with_capacity(o.keys.len());
    let path = match o.path {
        TrackPath::Translation | TrackPath::Scale => {
            keys.extend(o.keys.iter().map(|(f, v)| (f * TICKS_PER_FRAME, v.clone())));
            keys = ease::eased(cx, "keys", keys, way, |_| 1)?;
            if curved && o.path == TrackPath::Scale {
                // Going too far must not turn anything inside out.
                for c in 0..3 {
                    let least = o.keys.iter().map(|k| k.1[c]).fold(f64::INFINITY, f64::min);
                    if least > 0.0 {
                        keys.iter_mut()
                            .for_each(|k| k.1[c] = k.1[c].max(least.min(1e-3)));
                    }
                }
            }
            o.path
        }
        TrackPath::Rotation => {
            for (k, (f, v)) in o.keys.iter().enumerate() {
                let q = quat_from_input(cx, &format!("keys/{k}/1"), [v[0], v[1], v[2], v[3]])?;
                let t1 = f * TICKS_PER_FRAME;
                if let Some((t0, was)) = keys.last().filter(|_| curved).cloned() {
                    let was = DQuat::from_slice(&was);
                    keys.extend(eased_turn(was, q, t0, t1, way));
                }
                keys.push((t1, q.to_array().to_vec()));
            }
            TrackPath::Rotation
        }
        TrackPath::RotationEulerDeg if curved => {
            let angles = o.keys.iter();
            let angles = angles.map(|(f, v)| (f * TICKS_PER_FRAME, v.clone()));
            let least = curve_pieces(cx, o, way, |a, b| {
                (0..3).map(|c| (b[c] - a[c]).abs()).fold(0.0, f64::max)
            })?;
            let angles = ease::eased(cx, "keys", angles.collect(), way, |k| least[k])?;
            keys.extend(angles.iter().map(|(t, v)| {
                let q = quat_from_euler_deg([v[0], v[1], v[2]]);
                (*t, q.to_array().to_vec())
            }));
            TrackPath::Rotation
        }
        TrackPath::RotationEulerDeg => {
            // Insert keys so no span turns more than 90 degrees on any axis, then convert.
            for (k, (f, v)) in o.keys.iter().enumerate() {
                let t1 = f * TICKS_PER_FRAME;
                if k > 0 && interpolation != Interpolation::Step {
                    let (f0, v0) = &o.keys[k - 1];
                    let t0 = f0 * TICKS_PER_FRAME;
                    let span = (0..3).map(|a| (v[a] - v0[a]).abs()).fold(0.0, f64::max);
                    let pieces = turn_pieces(cx, k, span, t1 - t0, keys.len())?;
                    for s in 1..pieces {
                        let t = t0 + ((t1 - t0) as i128 * s as i128 / pieces as i128) as i64;
                        let u = (t - t0) as f64 / (t1 - t0) as f64;
                        let e = [0, 1, 2].map(|a| v0[a] + (v[a] - v0[a]) * u);
                        keys.push((t, quat_from_euler_deg(e).to_array().to_vec()));
                    }
                }
                keys.push((
                    t1,
                    quat_from_euler_deg([v[0], v[1], v[2]]).to_array().to_vec(),
                ));
            }
            TrackPath::Rotation
        }
        TrackPath::RotationAxisAngleDeg if curved => {
            let mut axes = Vec::with_capacity(o.keys.len());
            for (k, (_, v)) in o.keys.iter().enumerate() {
                let field = format!("keys/{k}/1");
                quat_from_axis_angle_input(cx, &field, [v[0], v[1], v[2], v[3]])?;
                axes.push(DVec3::new(v[0], v[1], v[2]).normalize());
            }
            let turned = |axis: DVec3, deg: f64| {
                let q = DQuat::from_axis_angle(axis, deg.to_radians());
                q.to_array().to_vec()
            };
            let least = curve_pieces(cx, o, way, |a, b| (b[3] - a[3]).abs())?;
            let deg = |k: usize| (o.keys[k].0 * TICKS_PER_FRAME, vec![o.keys[k].1[3]]);
            let same = |k: usize| axes[k].dot(axes[k - 1]) > 1.0 - 1e-12;
            if (1..axes.len()).all(same) {
                let angles = (0..axes.len()).map(deg).collect();
                let angles = ease::eased(cx, "keys", angles, way, |k| least[k])?;
                keys.extend(angles.iter().map(|(t, v)| (*t, turned(axes[0], v[0]))));
            } else {
                // Each stretch by itself: about its axis, or the short way to the next one.
                for k in 0..axes.len() {
                    let (t1, v) = deg(k);
                    if k > 0 && same(k) {
                        let pair = vec![deg(k - 1), deg(k)];
                        let mid = ease::eased(cx, "keys", pair, way, |_| least[k - 1])?;
                        let mid = &mid[1..mid.len() - 1];
                        keys.extend(mid.iter().map(|(t, v)| (*t, turned(axes[k], v[0]))));
                    } else if let Some((t0, was)) = keys.last().cloned() {
                        let (a, b) = (DQuat::from_slice(&was), turned(axes[k], v[0]));
                        keys.extend(eased_turn(a, DQuat::from_slice(&b), t0, t1, way));
                    }
                    keys.push((t1, turned(axes[k], v[0])));
                }
            }
            TrackPath::Rotation
        }
        TrackPath::RotationAxisAngleDeg => {
            let mut prev: Option<(i64, DVec3, f64)> = None;
            for (k, (f, v)) in o.keys.iter().enumerate() {
                let field = format!("keys/{k}/1");
                let q = quat_from_axis_angle_input(cx, &field, [v[0], v[1], v[2], v[3]])?;
                let (t1, axis) = (
                    f * TICKS_PER_FRAME,
                    DVec3::new(v[0], v[1], v[2]).normalize(),
                );
                // Same axis: interpolate the angle itself (so 720 degrees spins twice),
                // in pieces of at most 90 degrees that slerp reproduces exactly.
                if let Some((t0, a0, deg0)) = prev {
                    if interpolation != Interpolation::Step && a0.dot(axis) > 1.0 - 1e-12 {
                        let pieces = turn_pieces(cx, k, (v[3] - deg0).abs(), t1 - t0, keys.len())?;
                        for s in 1..pieces {
                            let t = t0 + ((t1 - t0) as i128 * s as i128 / pieces as i128) as i64;
                            let u = (t - t0) as f64 / (t1 - t0) as f64;
                            let d = deg0 + (v[3] - deg0) * u;
                            keys.push((
                                t,
                                DQuat::from_axis_angle(axis, d.to_radians())
                                    .to_array()
                                    .to_vec(),
                            ));
                        }
                    }
                }
                keys.push((t1, q.to_array().to_vec()));
                prev = Some((t1, axis, v[3]));
            }
            TrackPath::Rotation
        }
    };

    if keys.len() > MAX_TRACK_KEYS {
        let m = format!("curves are stored with a key per frame: more than {MAX_TRACK_KEYS}");
        return Err(cx.err(ErrorCode::InvalidValue, "keys", m));
    }
    if path == TrackPath::Rotation {
        // Make signs continuous so every interpolator (ours, glTF viewers) takes the same path.
        for i in 1..keys.len() {
            let a = DQuat::from_slice(&keys[i - 1].1);
            let b = DQuat::from_slice(&keys[i].1);
            let d = a.dot(b);
            if d < 0.0 {
                keys[i].1 = (-b).to_array().to_vec();
            }
            if d.abs() < 1e-6 && interpolation == Interpolation::Slerp {
                warnings.push(format!(
                    "track {}/rotation: keys at ticks {} and {} are 180 degrees apart; the turn direction is ambiguous. Add a key in between.",
                    o.node, keys[i - 1].0, keys[i].0
                ));
            }
        }
    }
    let mut keys = ease::repeated(cx, keys, o.repeat, interpolation)?;
    if path == TrackPath::Rotation && o.repeat.is_some() {
        for i in 1..keys.len() {
            if DQuat::from_slice(&keys[i - 1].1).dot(DQuat::from_slice(&keys[i].1)) < 0.0 {
                keys[i].1.iter_mut().for_each(|v| *v = -*v);
            }
        }
    }
    Ok((
        path,
        Track {
            interpolation,
            keys,
        },
    ))
}

/// What lies between two turns on the short way from one to the other.
fn eased_turn(
    a: DQuat,
    b: DQuat,
    from: i64,
    to: i64,
    way: Ease,
) -> impl Iterator<Item = (i64, Vec<f64>)> {
    let b = if a.dot(b) < 0.0 { -b } else { b };
    let still = a.dot(b) > 1.0 - 1e-15;
    ease::between(from, to, 24)
        .filter(move |_| !still)
        .map(move |(t, u)| {
            let q = a.slerp(b, ease::share(way, u)).normalize();
            (t, q.to_array().to_vec())
        })
}

/// Pieces for each stretch of an eased turn, so that none of them turns by much more than 90
/// degrees where it goes fastest.
fn curve_pieces(
    cx: &Ctx,
    o: &p::TrackSet,
    way: Ease,
    turn: impl Fn(&[f64], &[f64]) -> f64,
) -> Result<Vec<i64>, ErrorInfo> {
    let fastest = if way == Ease::Elastic { 20.0 } else { 6.0 };
    let pairs = o.keys.windows(2).enumerate();
    pairs
        .map(|(k, w)| {
            let deg = turn(&w[0].1, &w[1].1) * fastest;
            turn_pieces(cx, k + 1, deg, (w[1].0 - w[0].0) * TICKS_PER_FRAME, 0)
        })
        .collect()
}

/// The materials that carry a mesh's name: `MESH_mat`, and `MESH_TAG_mat` for faces with a tag.
/// Lands and seas are made with them.
fn own_look(scene: &Scene, mesh: Option<&str>) -> (Option<String>, BTreeMap<String, String>) {
    let Some((id, asset)) = mesh.and_then(|m| Some((m, scene.meshes.get(m)?))) else {
        return Default::default();
    };
    let there = |m: &String| scene.materials.contains_key(m);
    let main = Some(format!("{id}_mat")).filter(there);
    let tagged = asset
        .tags
        .iter()
        .map(|t| (t.clone(), format!("{id}_{t}_mat")));
    (main, tagged.filter(|t| there(&t.1)).collect())
}
