//! CPU-side preparation of one frame: what to draw, lights, exposure and shadow frustum.

use std::collections::{BTreeMap, HashMap};

use bytemuck::Zeroable;
use engine3d_geometry::Aabb;
use engine3d_scene::{Light, Material, Pose, Scene};
use glam::{DMat3, DMat4, DVec3};

use crate::gpu::{
    material_key, FrameUniform, Instance, FINE_MAPS, MAX_LAMP_SHADOWS, MAX_LIGHTS, MAX_SUNS,
    SHADOW_SIZE,
};

/// Illuminance of the light added to scenes that have none.
pub const DEFAULT_LUX: f64 = 10_000.0;
/// Auto exposure puts a white Lambert surface facing the key light at this level.
const AUTO_WHITE: f64 = 0.9;

/// Effectively visible nodes with a mesh, in scene order. Index + 1 is the object ID. The parts of nodes with several materials ([`Scene::parted`]) last,
/// and for each the number of the node it is of.
pub fn drawable_nodes(scene: &Scene) -> (Vec<String>, Vec<u32>) {
    let mut out: Vec<String> = scene
        .nodes_in_order()
        .into_iter()
        .filter(|id| {
            let n = &scene.nodes[*id];
            n.mesh
                .as_ref()
                .is_some_and(|m| scene.meshes.contains_key(m))
                && scene.effectively_visible(id)
        })
        .map(str::to_owned)
        .collect();
    out.sort_by_key(|id| id.contains('\n'));
    let nodes: HashMap<&str, u32> = out.iter().map(String::as_str).zip(1..).collect();
    let whole = |id: &String| nodes[id.split('\n').next().unwrap_or(id)];
    let wholes = out.iter().map(whole).collect();
    (out, wholes)
}

/// How many of these are parts of nodes.
pub fn parts_among(draw_ids: &[String]) -> usize {
    (draw_ids.iter().rev())
        .take_while(|id| id.contains('\n'))
        .count()
}

/// One instanced draw: `count` instances of one mesh with one texture set from `first`.
pub struct Batch {
    pub material_key: String,
    pub mesh_hash: String,
    pub first: u32,
    pub count: u32,
    /// Glass: casts no solid shadow.
    pub clear: bool,
    /// Full of holes: so is its shadow.
    pub cut: bool,
    /// Flags of [`Instance::sets`].
    pub hidden: u32,
}

/// One skinned node, drawn on its own with its joint palette.
pub struct SkinnedDraw {
    pub material_key: String,
    pub mesh_hash: String,
    /// The skin itself, to upload its per-vertex buffer.
    pub skin: std::sync::Arc<engine3d_scene::Skin>,
    /// Index into `FrameDraw::instances`.
    pub instance: u32,
    /// Glass: casts no solid shadow.
    pub clear: bool,
    /// Full of holes: so is its shadow.
    pub cut: bool,
    /// Mesh-local joint matrices: inverse(mesh_world) * joint_world * inverse_bind.
    pub palette: Vec<[[f32; 4]; 4]>,
}

/// Instances of one frame, grouped into batches, plus the drawn world bounds.
pub struct FrameDraw {
    pub batches: Vec<Batch>,
    pub skinned: Vec<SkinnedDraw>,
    pub instances: Vec<Instance>,
    pub bounds: Aabb,
    /// World bounds of each drawn node, indexed by object ID - 1.
    pub object_bounds: Vec<Aabb>,
    /// Of those that have faded, by the same index: a number for all that fade together, from
    /// 1, and how solid these still are.
    pub fades: BTreeMap<usize, (u32, f32)>,
}

/// How strongly each object ID glows, 0 (not at all) to 1 (at least as
/// bright as display white), by its brightest emissive channel. Emissive colour is relative
/// to display white already: exposure does not change it.
pub fn glow(draw: &FrameDraw) -> Vec<f32> {
    let mut out = vec![0.0f32; draw.object_bounds.len() + 1];
    for i in &draw.instances {
        if let Some(g) = out.get_mut((i.object_id & 0xffff) as usize) {
            let e = i.shines();
            *g = e[0].max(e[1]).max(e[2]).clamp(0.0, 1.0);
            // What shows in glass lies elsewhere: no occlusion there either.
            if i.is_clear() {
                *g = 1.0;
            }
        }
    }
    out
}

/// Emissive colour of each object ID, for the halo round it. `None` when no object is
/// brighter than display white, so nothing glows.
pub fn halo(draw: &FrameDraw) -> Option<Vec<[f32; 3]>> {
    let mut out = vec![[0.0f32; 3]; draw.object_bounds.len() + 1];
    let mut any = false;
    for i in &draw.instances {
        if let Some(g) = out.get_mut((i.object_id & 0xffff) as usize) {
            *g = i.shines();
            any |= g.iter().any(|&c| c > 1.0);
        }
    }
    any.then_some(out)
}

/// Mark the metal and glossy objects whose reflections are traced (with `reflections`) and those
/// that blend or have light under the surface, which always are, and return their bounds and
/// those of the glass.
pub fn mark_shiny(draw: &mut FrameDraw, reflections: bool) -> Vec<(u32, Aabb)> {
    let mut out = Vec::new();
    for i in &mut draw.instances {
        let id = i.object_id & 0xffff;
        let Some(bounds) = draw.object_bounds.get((id as usize).wrapping_sub(1)) else {
            continue;
        };
        let [coat, coat_rough, _] = i.coat();
        let shiny = is_shiny(i.params[0], i.params[1]) || coat > 0.0 && is_shiny(0.0, coat_rough);
        if reflections && shiny || i.normal[2][3] > 0.0 || i.blends() {
            i.object_id |= crate::gpu::SHINY;
        }
        if i.object_id > 0xffff && !bounds.is_empty() {
            out.push((id, *bounds));
        }
    }
    out
}

/// Whether reflections in a surface show what is around it.
pub fn is_shiny(metallic: f32, roughness: f32) -> bool {
    roughness <= if metallic < 0.5 { 0.3 } else { 0.45 }
}

/// View-projection and view of cube face `f` seen from `center`, with these depth planes.
pub fn cube_face(center: DVec3, f: usize, near: f64, far: f64) -> (DMat4, DMat4) {
    let (dir, up) = [
        (DVec3::X, DVec3::NEG_Y),
        (DVec3::NEG_X, DVec3::NEG_Y),
        (DVec3::Y, DVec3::Z),
        (DVec3::NEG_Y, DVec3::NEG_Z),
        (DVec3::Z, DVec3::NEG_Y),
        (DVec3::NEG_Z, DVec3::NEG_Y),
    ][f];
    let view = DMat4::look_at_rh(center, center + dir, up);
    let proj = DMat4::from_scale(DVec3::new(1.0, -1.0, 1.0))
        * DMat4::perspective_rh(std::f64::consts::FRAC_PI_2, 1.0, near, far);
    (proj * view, view)
}

pub fn material_of<'a>(scene: &'a Scene, node: &str, default: &'a Material) -> &'a Material {
    scene.nodes[node]
        .material
        .as_ref()
        .and_then(|m| scene.materials.get(m))
        .map(|m| &**m)
        .unwrap_or(default)
}

/// The glass part of [`Instance::object_id`].
fn glass_bits(m: &Material) -> u32 {
    let through = (m.transmission * (1.0 - m.metallic) * 255.0).round() as u32;
    if through == 0 {
        return 0;
    }
    let r = (m.ior - 1.0) / (m.ior + 1.0);
    through << 24 | ((r * r * 255.0).round() as u32) << 17
}

/// The fourth numbers of [`Instance::normal`].
fn finish_bits(m: &Material) -> [f32; 3] {
    let f = &m.finish;
    let byte = |v: f64| (v * 255.0).round() as u32;
    let coat = if f.coat > 0.0 {
        byte(f.coat).max(1) | byte(f.coat_roughness) << 8
    } else {
        0
    };
    let sheen = crate::gpu::pack_color(f.sheen.map(|v| v as f32));
    let rough = if sheen > 0.0 {
        byte(f.sheen_roughness)
    } else {
        0
    };
    // Metal lets nothing in, and glass is traced as such.
    let under = if m.transmission > 0.0 || m.metallic > 0.5 {
        0.0
    } else {
        f.subsurface as f32
    };
    [(coat | rough << 16) as f32, sheen, under]
}

/// [`Instance::under`].
fn under_bits(m: &Material) -> u32 {
    let c = m.finish.subsurface_color.unwrap_or_else(|| {
        let c = [m.base_color[0], m.base_color[1], m.base_color[2]];
        let most = c.iter().copied().fold(1e-6, f64::max);
        c.map(|v| v / most)
    });
    let c = c.map(|v| (v * 255.0).round() as u32);
    let film = ((m.finish.film_ior - 1.0) * 100.0)
        .round()
        .clamp(0.0, 200.0) as u32;
    c[0] | c[1] << 8 | c[2] << 16 | film << 24
}

/// [`Instance::film`].
fn film_bits(m: &Material) -> u32 {
    let f = &m.finish;
    let byte = |v: f64| v.round().clamp(0.0, 255.0) as u32;
    let mut out = 0;
    if f.iridescence > 0.0 {
        out |= byte(f.iridescence * 255.0).max(1);
        out |= byte(f.film_nm[0] / 4.0) << 8 | byte(f.film_nm[1] / 4.0) << 16;
    }
    if f.dispersion > 0.0 && m.transmission > 0.0 && m.ior > 1.0 {
        out |= byte(f.dispersion * 50.0).max(1) << 24;
    }
    out
}

pub fn frame_draw(scene: &Scene, pose: &Pose, draw_ids: &[String]) -> FrameDraw {
    let default_material = Material::default();
    // Group by (texture set, mesh) so each group is one instanced draw; BTreeMap keeps the
    // order stable.
    let mut groups: BTreeMap<(String, &str, bool, bool, u32), Vec<Instance>> = BTreeMap::new();
    let linked = link_groups(scene);
    let mut skinned: Vec<(SkinnedDraw, Instance)> = Vec::new();
    let mut bounds = Aabb::EMPTY;
    let mut object_bounds = Vec::with_capacity(draw_ids.len());
    let mut fades = BTreeMap::new();
    for (i, id) in draw_ids.iter().enumerate() {
        let node = &scene.nodes[id];
        let asset = &scene.meshes[node.mesh.as_deref().unwrap_or_default()];
        let mat = material_of(scene, id, &default_material);
        let world = pose.world.get(id).copied().unwrap_or(DMat4::IDENTITY);
        let skin = Pose::skin_of(scene, id)
            .filter(|s| s.joints.len() <= crate::gpu::PALETTE_JOINTS)
            .and_then(|_| scene.skins.get(node.skin.as_deref()?).cloned());
        let b = if skin.is_some() {
            pose.node_bounds(scene, id).unwrap_or(Aabb::EMPTY)
        } else {
            asset.mesh.transformed_bounds(&world)
        };
        if !b.is_empty() {
            bounds = bounds.union(&b);
        }
        object_bounds.push(b);
        let m3 = DMat3::from_mat4(world);
        let det = m3.determinant();
        let nm = if det.abs() > 1e-300 {
            m3.inverse().transpose()
        } else {
            DMat3::IDENTITY
        };
        let mut c = mat.base_color;
        let fade = scene.faded(id, pose.ticks);
        if let Some(f) = fade {
            if f.whole * f.own < 0.004 {
                continue;
            }
            c[3] *= f.own;
            let with = scene.fades.keys().position(|n| n == f.with);
            fades.insert(i, (with.unwrap_or(0) as u32 + 1, f.whole as f32));
        }
        let e = mat.emissive;
        // Particles shine in their own colours: see the shader.
        let tag = asset.mesh.faces.first().and_then(|f| f.tag.as_deref());
        let own = tag == Some(engine3d_geometry::particles::TAG);
        let (tinted, tint) = if own && !asset.mesh.colors.is_empty() {
            let mut sum = [0.0; 3];
            for c in &asset.mesh.colors {
                sum = [0, 1, 2].map(|k| sum[k] + f64::from(c[k]));
            }
            let part = |k: usize| (sum[k] / asset.mesh.colors.len() as f64 * 255.0) as u32;
            (0.25, part(0) | part(1) << 8 | part(2) << 16)
        } else {
            // Round in truth: see `Instance::edge`.
            let strands = matches!(tag, Some("hair" | "fur"));
            (if strands { crate::gpu::STRANDS } else { 0.0 }, !0)
        };
        let key = (material_key(scene, mat), asset.hash.as_str());
        let [coat, sheen, under] = finish_bits(mat);
        let hidden = scene.hidden_from(id).iter().fold(0, |b, h| {
            b | match h {
                engine3d_protocol::HideFrom::Camera => crate::gpu::UNSEEN,
                engine3d_protocol::HideFrom::Reflections => crate::gpu::UNMIRRORED,
                engine3d_protocol::HideFrom::Shadows => crate::gpu::SHADOWLESS,
            }
        });
        let sets = hidden | link_bits(scene, &linked, Some(id));
        let instance = Instance {
            model: world.as_mat4().to_cols_array_2d(),
            normal: [
                nm.x_axis.as_vec3().extend(coat).to_array(),
                nm.y_axis.as_vec3().extend(sheen).to_array(),
                nm.z_axis.as_vec3().extend(under).to_array(),
            ],
            base_color: [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32],
            params: [
                mat.metallic as f32,
                mat.roughness as f32,
                if det < 0.0 { -1.0 } else { 1.0 },
                match mat.alpha_cutoff {
                    _ if fade.is_some() || mat.blends() => crate::gpu::BLENDS,
                    Some(a) => a as f32,
                    None => -1.0,
                },
            ],
            emissive: [e[0] as f32, e[1] as f32, e[2] as f32, tinted],
            object_id: (i as u32 + 1) | glass_bits(mat),
            film: film_bits(mat),
            sets,
            ior: mat.ior as f32,
            tint,
            under: under_bits(mat),
        };
        let (clear, cut) = (instance.is_clear(), instance.params[3] > 0.0);
        match skin {
            Some(skin) => {
                let inv = if det.abs() > 1e-300 {
                    world.inverse()
                } else {
                    DMat4::IDENTITY
                };
                let palette = pose
                    .skin_matrices(&skin)
                    .iter()
                    .map(|m| (inv * *m).as_mat4().to_cols_array_2d())
                    .collect();
                skinned.push((
                    SkinnedDraw {
                        material_key: key.0,
                        mesh_hash: asset.hash.clone(),
                        skin,
                        instance: 0,
                        clear,
                        cut,
                        palette,
                    },
                    instance,
                ));
            }
            None => groups
                .entry((key.0, key.1, clear, cut, hidden))
                .or_default()
                .push(instance),
        }
    }
    let mut batches = Vec::with_capacity(groups.len());
    let mut instances = Vec::with_capacity(draw_ids.len());
    for ((material_key, hash, clear, cut, hidden), list) in groups {
        batches.push(Batch {
            material_key,
            mesh_hash: hash.to_owned(),
            clear,
            cut,
            hidden,
            first: instances.len() as u32,
            count: list.len() as u32,
        });
        instances.extend(list);
    }
    let skinned = skinned
        .into_iter()
        .map(|(mut d, inst)| {
            d.instance = instances.len() as u32;
            instances.push(inst);
            d
        })
        .collect();
    FrameDraw {
        batches,
        skinned,
        instances,
        bounds,
        object_bounds,
        fades,
    }
}

/// Different lists of nodes that lights are for, in a stable order: see [`Link::group`].
fn link_groups(scene: &Scene) -> Vec<&engine3d_scene::model::Links> {
    let mut out: Vec<&engine3d_scene::model::Links> = Vec::new();
    for l in scene.links.values() {
        if !out.contains(&&**l) {
            out.push(l);
        }
    }
    out
}

/// The groups of lights that shine on a node: bits of [`Instance::sets`].
fn link_bits(scene: &Scene, groups: &[&engine3d_scene::model::Links], node: Option<&str>) -> u32 {
    // What stuck to a node goes by that: its parts are named after it.
    let node = node.map(|n| n.split('\n').next().unwrap_or(n));
    (groups.iter().enumerate())
        .filter(|(_, l)| scene.linked(l, node))
        .fold(0, |b, (i, _)| b | 1 << i)
}

/// What a light is for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Link {
    /// 0: everything; else the number from 1 of the bit things it shines on have in
    /// [`Instance::sets`].
    pub group: u8,
    /// Only for some things, so not for smoke and floors.
    pub only: bool,
}

impl Link {
    pub fn on(self, sets: u32) -> bool {
        self.group == 0 || sets >> (self.group - 1) & 1 == 1
    }
}

/// A light ready for the shader.
#[derive(Clone, Copy, Debug)]
pub struct RenderLight {
    pub kind: LightKind,
    pub color: [f64; 3],
    /// Lux for a directional light, candela for a point light, cd/m2 for an area light.
    pub intensity: f64,
    /// Point lights: cut-off distance in metres.
    pub range: Option<f64>,
    /// Point and spot lights: bulb radius in metres, for soft shadows. Area lights: that of
    /// a disc as big.
    pub radius: f64,
    pub shadows: bool,
    /// Illuminance it gives the scene, in lux: for a point light, at the scene's centre
    /// (no closer than a quarter of the scene's radius). Ranks lights and sets exposure.
    pub key_lux: f64,
    /// Set for the moon.
    pub moon: Option<engine3d_scene::model::Moon>,
    pub link: Link,
    /// Which way how much of its light goes.
    pub shape: Option<Shaped>,
}

/// One of the [`shapes`] and the turn from the world to the lamp's own frame.
#[derive(Clone, Copy, Debug)]
pub struct Shaped {
    pub which: u16,
    pub turn: glam::Quat,
}

/// The different ways in which the scene's lamps send their light out.
pub fn shapes(scene: &Scene) -> Vec<std::sync::Arc<engine3d_scene::lamp::Shape>> {
    let mut out: Vec<std::sync::Arc<engine3d_scene::lamp::Shape>> = Vec::new();
    for l in scene.lights.values() {
        if let Light::Point {
            profile: Some(s), ..
        } = &**l
        {
            if !out.iter().any(|o| o.hash == s.hash) {
                out.push(s.clone());
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    /// Unit direction the light travels.
    Directional(DVec3),
    /// Position in world space.
    Point(DVec3),
    /// Position, unit direction of the cone's axis, and cosines of the outer and inner
    /// half-angles.
    Spot {
        pos: DVec3,
        dir: DVec3,
        cos_outer: f64,
        cos_inner: f64,
    },
    /// A rectangle: its centre, and the way from there to its right and top edge. Shines
    /// along `y` x `x`. One `unseen` lights things without showing in shiny ones.
    Area {
        pos: DVec3,
        x: DVec3,
        y: DVec3,
        unseen: bool,
    },
}

impl RenderLight {
    /// Whether it is one of those that make the day.
    pub fn is_sun(&self) -> bool {
        self.moon.is_none() && self.sun_dir().is_some()
    }

    pub fn sun_dir(&self) -> Option<DVec3> {
        match self.kind {
            LightKind::Directional(d) => Some(d),
            _ => None,
        }
    }
    /// Position of a point, spot or area light (these cast shadows through cube maps).
    pub fn point_pos(&self) -> Option<DVec3> {
        match self.kind {
            LightKind::Point(p)
            | LightKind::Spot { pos: p, .. }
            | LightKind::Area { pos: p, .. } => Some(p),
            LightKind::Directional(_) => None,
        }
    }
    pub fn is_area(&self) -> bool {
        matches!(self.kind, LightKind::Area { .. })
    }
}

/// Bulb radius of a point or spot light that does not set one: a household bulb.
const BULB_RADIUS: f64 = 0.03;

/// What surrounds the scene, as far as its lights go.
#[derive(Clone)]
pub enum Surround {
    /// Brings the sun of a clear day along if the scene has none.
    Sky,
    /// A photo, with the sun that was in it.
    Photo(Option<Box<RenderLight>>),
    Other,
}

/// Lights in shader order, at most `MAX_LIGHTS` by `key_lux`, except that the strongest
/// directional light with shadows goes first (it is never left out). `bounds` is the
/// scene's extent, to rank point lights; where there are too many of them, those near the `eyes`
/// are kept and have the shadows. Scenes without lights get a default key light
/// from above, front and left, casting shadows; under a `sky` one without a sun gets that of a
/// clear day.
pub fn lights(
    scene: &Scene,
    bounds: &Aabb,
    surround: Surround,
    eyes: &[DVec3],
) -> (Vec<RenderLight>, Vec<String>) {
    let mut warnings = Vec::new();
    let (center, radius) = if bounds.is_empty() {
        (DVec3::ZERO, 1.0)
    } else {
        (
            bounds.center(),
            ((bounds.max - bounds.min).length() * 0.5).max(1e-3),
        )
    };
    let shapes = shapes(scene);
    let groups = link_groups(scene);
    let link = |id: &String| {
        scene.links.get(id).map_or(Link::default(), |l| Link {
            group: groups.iter().position(|g| **g == **l).unwrap_or(0) as u8 + 1,
            only: l.only.is_some(),
        })
    };
    let mut all: Vec<RenderLight> = scene
        .lights
        .iter()
        .map(|(id, l)| match &**l {
            Light::Directional {
                direction,
                lux,
                color,
                shadows,
                moon,
            } => RenderLight {
                kind: LightKind::Directional(
                    DVec3::from_array(*direction).normalize_or(DVec3::NEG_Y),
                ),
                color: *color,
                intensity: *lux,
                range: None,
                radius: 0.0,
                shadows: *shadows,
                // By moonlight pictures stay dark.
                key_lux: if moon.is_some() { lux * MOONLIT } else { *lux },
                moon: *moon,
                link: link(id),
                shape: None,
            },
            Light::Point {
                position,
                lumens,
                color,
                range,
                radius: bulb,
                profile,
                turn,
                shadows,
            } => {
                let pos = DVec3::from_array(*position);
                let cd = lumens / (4.0 * std::f64::consts::PI);
                let shape = profile.as_ref().map(|p| Shaped {
                    which: shapes.iter().position(|s| s.hash == p.hash).unwrap_or(0) as u16,
                    turn: engine3d_scene::lamp::into_own(turn.unwrap_or([0.0, 0.0, 0.0, 1.0])),
                });
                // What goes to the middle of the scene.
                let share = profile.as_ref().zip(shape).map_or(1.0, |(p, s)| {
                    let to = (center - pos).normalize_or(DVec3::NEG_Y).as_vec3();
                    f64::from(p.at(s.turn * to)).max(0.2)
                });
                let d2 = pos.distance_squared(center).max((0.25 * radius).powi(2));
                RenderLight {
                    kind: LightKind::Point(pos),
                    color: *color,
                    intensity: cd,
                    range: *range,
                    radius: bulb.unwrap_or(BULB_RADIUS),
                    shadows: *shadows,
                    key_lux: cd * share / d2,
                    moon: None,
                    link: link(id),
                    shape,
                }
            }
            Light::Spot {
                position,
                direction,
                lumens,
                color,
                range,
                radius: bulb,
                angle_deg,
                blend,
                shadows,
            } => {
                let pos = DVec3::from_array(*position);
                let cd = lumens / (4.0 * std::f64::consts::PI);
                let d2 = pos.distance_squared(center).max((0.25 * radius).powi(2));
                let outer = (angle_deg * 0.5).to_radians();
                RenderLight {
                    kind: LightKind::Spot {
                        pos,
                        dir: DVec3::from_array(*direction).normalize_or(DVec3::NEG_Y),
                        cos_outer: outer.cos(),
                        cos_inner: (outer * (1.0 - blend)).cos(),
                    },
                    color: *color,
                    intensity: cd,
                    range: *range,
                    radius: bulb.unwrap_or(BULB_RADIUS),
                    shadows: *shadows,
                    key_lux: cd / d2,
                    moon: None,
                    link: link(id),
                    shape: None,
                }
            }
            Light::Area {
                position,
                direction: _,
                size: [w, h],
                roll_deg: _,
                lumens,
                color,
                shadows,
                unseen,
            } => {
                let pos = DVec3::from_array(*position);
                let d2 = pos.distance_squared(center).max((0.25 * radius).powi(2));
                let turn = l.rotation();
                RenderLight {
                    kind: LightKind::Area {
                        pos,
                        x: turn * DVec3::X * (w * 0.5),
                        y: turn * DVec3::Y * (h * 0.5),
                        unseen: *unseen,
                    },
                    color: *color,
                    intensity: lumens / (std::f64::consts::PI * w * h),
                    range: None,
                    radius: (w * h / std::f64::consts::PI).sqrt(),
                    shadows: *shadows,
                    // Of a disc as big, seen face on.
                    key_lux: lumens / (std::f64::consts::PI * d2 + w * h),
                    moon: None,
                    link: link(id),
                    shape: None,
                }
            }
        })
        .collect();
    // One that has gone out is still the light of the scene, and its sun still that of the sky.
    let changes = !scene.values.is_empty();
    let out = all.iter().any(|l| l.intensity <= 0.0);
    let dark = changes && out;
    all.retain(|l| {
        let below = matches!(surround, Surround::Sky) && l.sun_dir().is_some_and(|d| d.y >= 0.0);
        l.intensity > 0.0 || (changes || below) && l.sun_dir().is_some()
    });
    if let Surround::Photo(sun) = &surround {
        all.extend(sun.as_deref().copied());
    }
    if matches!(surround, Surround::Sky) && !all.iter().any(RenderLight::is_sun) {
        // With a moon alone it is night.
        let night = all.iter().any(|l| l.moon.is_some());
        let dir = if night {
            DVec3::from_array([0.0, 0.4, 1.0]).normalize()
        } else {
            DVec3::new(0.45, -0.8, -0.4).normalize()
        };
        let (lux, color) = engine3d_scene::sky::sun((-dir.y).asin().to_degrees());
        all.push(RenderLight {
            kind: LightKind::Directional(dir),
            color,
            intensity: lux,
            range: None,
            radius: 0.0,
            shadows: true,
            key_lux: lux,
            moon: None,
            link: Default::default(),
            shape: None,
        });
    }
    all.sort_by(|a, b| b.key_lux.total_cmp(&a.key_lux));
    if let Some(i) = all.iter().position(|l| l.shadows && l.sun_dir().is_some()) {
        let caster = all.remove(i);
        all.insert(0, caster);
    }
    // What a lamp gives where the cameras are, or near them.
    let seen = |l: &RenderLight| {
        let Some(pos) = l.point_pos() else {
            return f64::INFINITY;
        };
        let near = |e: &DVec3| e.distance_squared(pos).max(25.0);
        let d2 = eyes.iter().map(near).fold(f64::INFINITY, f64::min);
        if d2.is_finite() {
            // An area light is as strong as it is large.
            let of = match l.kind {
                LightKind::Area { .. } => l.radius * l.radius * std::f64::consts::PI,
                _ => 1.0,
            };
            l.intensity * of / d2
        } else {
            l.key_lux
        }
    };
    // The first `most` of those that count, by what is seen of them, as they stand.
    let best = |all: &[RenderLight], most: usize, counts: fn(&RenderLight) -> bool| {
        let mut order: Vec<usize> = (0..all.len()).filter(|i| counts(&all[*i])).collect();
        order.sort_by(|a, b| seen(&all[*b]).total_cmp(&seen(&all[*a])));
        order.truncate(most);
        order
    };
    if all.len() > MAX_LIGHTS {
        warnings.push(format!(
            "{} lights; the renderer uses {MAX_LIGHTS}, the sun and the strongest near the cameras",
            all.len()
        ));
        let keep = best(&all, MAX_LIGHTS, |_| true);
        let mut i = 0;
        all.retain(|_| {
            i += 1;
            keep.contains(&(i - 1))
        });
    }
    let lamp = |l: &RenderLight| l.shadows && l.point_pos().is_some();
    let lamps = all.iter().filter(|l| lamp(l)).count();
    if lamps > MAX_LAMP_SHADOWS {
        warnings.push(format!(
            "{lamps} lamps with shadows; only the {MAX_LAMP_SHADOWS} strongest near the cameras cast them"
        ));
        let keep = best(&all, MAX_LAMP_SHADOWS, lamp);
        for (i, l) in all.iter_mut().enumerate() {
            l.shadows &= !lamp(l) || keep.contains(&i);
        }
    }
    if all.is_empty() && !dark && !matches!(surround, Surround::Photo(_)) {
        all.push(RenderLight {
            kind: LightKind::Directional(DVec3::new(0.45, -0.8, -0.4).normalize()),
            color: [1.0, 0.98, 0.95],
            intensity: DEFAULT_LUX,
            range: None,
            radius: 0.0,
            shadows: true,
            key_lux: DEFAULT_LUX,
            moon: None,
            link: Default::default(),
            shape: None,
        });
    }
    let suns = all
        .iter_mut()
        .filter(|l| l.shadows && l.sun_dir().is_some());
    let mut left = 0;
    for l in suns.skip(MAX_SUNS) {
        l.shadows = false;
        left += 1;
    }
    if left > 0 {
        warnings.push(format!(
            "the {MAX_SUNS} strongest directional lights with shadows cast them; {left} more do \
             not. Turn their shadows off to silence this"
        ));
    }
    (all, warnings)
}

/// A directional light's shadow map: what it is to show.
#[derive(Clone, Copy)]
pub struct SunMap {
    /// Index of the light.
    pub light: usize,
    pub dir: DVec3,
    pub matrix: DMat4,
    /// Metres.
    pub texel: f64,
    /// Shows a part of the scene only, on top of the map of all of it.
    pub fine: bool,
}

/// One that is drawn, and in which layer.
#[derive(Clone, Copy)]
pub struct SunShadow {
    pub map: SunMap,
    pub layer: usize,
}

/// In a landscape one texel of `whole`, the map of all there is, is half a metre: shadows of
/// cars and people are a blur. So up to three finer ones, finest first: of what is right before
/// the camera, of what is within a sixth of the scene, and of what it looks at. In a smaller scene
/// one is enough, of what it looks at: a small thing on a wide floor.
pub fn fine_maps(
    cam: &engine3d_scene::Camera,
    aspect: f64,
    whole: &SunMap,
    all: &Aabb,
) -> Vec<SunMap> {
    let reach = (all.max - all.min).length() * 0.5;
    if all.is_empty() {
        return Vec::new();
    }
    // Steps, so that the texels stay where they are while things move a little.
    let step = |r: f64| 2f64.powf((r.log2() * 4.0).ceil() / 4.0);
    let (eye, ahead) = (DVec3::from_array(cam.eye), cam.ahead());
    let away = (DVec3::from_array(cam.target) - eye).length();
    let [aside, rise] = cam.shifted();
    let wide = (1.0 + aspect * aspect).sqrt() + 2.0 * aside.hypot(rise);
    let mut balls: Vec<(DVec3, f64)> = Vec::new();
    if let Some(high) = cam.ortho_height {
        let near = eye + ahead * (all.center() - eye).dot(ahead);
        balls.push((near, step(high * 0.5 * wide * 1.6)));
    } else {
        // Half of the picture's diagonal at one metre.
        let t = (cam.vertical_fov_deg.to_radians() * 0.5).tan() * wide;
        balls.push((eye + ahead * away, step(away * t * 1.3)));
        // Something small before an endless sea: even steps from one to the other.
        let first = (away * t * 1.3).max(reach / 1000.0);
        let even = (reach / first).cbrt();
        let sizes = match first * 36.0 * 6.0 < reach {
            true => [first * even, first * even * even],
            false => [reach / 36.0, reach / 6.0],
        };
        let small = reach < 20.0;
        for r in sizes.map(step).into_iter().filter(|_| !small) {
            // The ball around the pyramid that is seen, eye and all.
            balls.push((eye + ahead * (r / t.max(1.0)), r));
        }
    }
    balls.retain(|(c, r)| {
        let outside = *c - c.clamp(all.min, all.max);
        *r < reach / 3.0 && *r > reach / 5000.0 && outside.length() < *r
    });
    balls.sort_by(|a, b| a.1.total_cmp(&b.1));
    balls.dedup_by(|b, a| b.1 < a.1 * 1.5 && b.0.distance(a.0) < a.1 * 0.3);
    let up = if whole.dir.y.abs() > 0.99 {
        DVec3::Z
    } else {
        DVec3::Y
    };
    let view = DMat4::look_at_rh(DVec3::ZERO, whole.dir, up);
    // Whatever stands between here and the sun casts its shadow here.
    let deep = all.corners().map(|c| view.transform_point3(c).z);
    let near = -deep.iter().copied().fold(f64::NEG_INFINITY, f64::max) - 1.0;
    let far = -deep.iter().copied().fold(f64::INFINITY, f64::min) + 1.0;
    let map = |(at, r): (DVec3, f64)| {
        let texel = 2.0 * r / SHADOW_SIZE as f64;
        let c = (view.transform_point3(at) / texel).round() * texel;
        let proj = DMat4::orthographic_rh(c.x - r, c.x + r, c.y - r, c.y + r, near, far);
        SunMap {
            matrix: proj * view,
            texel,
            fine: true,
            ..*whole
        }
    };
    balls.into_iter().take(FINE_MAPS).map(map).collect()
}

/// Near and far planes of a point light's cube shadow map: far reaches the farthest
/// corner of `bounds`.
pub fn point_shadow_planes(pos: DVec3, bounds: &Aabb) -> (f64, f64) {
    let far = bounds
        .corners()
        .iter()
        .map(|c| c.distance(pos))
        .fold(0.0, f64::max)
        * 1.05
        + 1e-3;
    let radius = ((bounds.max - bounds.min).length() * 0.5).max(1e-3);
    ((0.005 * radius).clamp(1e-3, 0.5).min(far * 0.5), far)
}

/// How far a lamp at `pos` shines unhindered because it is inside a solid that glows: a bulb
/// modelled round its light must not keep the light in. 0 if there is none. Lamp shades,
/// which are open or hollow, are not round it in this sense and do cast shadows.
pub fn bulb_around(
    scene: &Scene,
    pose: &Pose,
    ids: &[String],
    draw: &FrameDraw,
    pos: DVec3,
) -> f64 {
    let mut reach = 0.0f64;
    for (id, b) in ids.iter().zip(&draw.object_bounds) {
        if b.is_empty() || pos.cmplt(b.min).any() || pos.cmpgt(b.max).any() {
            continue;
        }
        let node = &scene.nodes[id];
        let glows = material_of(scene, id, &Material::default()).emissive;
        if node.skin.is_some() || glows.iter().all(|e| *e <= 0.0) {
            continue;
        }
        let mesh = &scene.meshes[node.mesh.as_deref().unwrap_or_default()].mesh;
        let world = pose.world.get(id).copied().unwrap_or(DMat4::IDENTITY);
        let at =
            |i: u32| world.transform_point3(DVec3::from_array(mesh.positions[i as usize])) - pos;
        // The solid angle of all faces: all round if the lamp is inside, else none.
        let mut angle = 0.0;
        for f in &mesh.faces {
            let a = at(f.indices[0]);
            for k in 2..f.indices.len() {
                let (b, c) = (at(f.indices[k - 1]), at(f.indices[k]));
                let (la, lb, lc) = (a.length(), b.length(), c.length());
                let below = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
                angle += 2.0 * a.dot(b.cross(c)).atan2(below);
            }
        }
        if angle.abs() > 2.0 * std::f64::consts::PI && mesh.topology().closed_manifold {
            let far = (0..mesh.positions.len() as u32).map(|i| at(i).length());
            reach = far.fold(reach, f64::max);
        }
    }
    reach * 1.01
}

/// Auto exposure (EV100, rounded to 3 decimals so passing it back reproduces the image):
/// a white Lambert surface facing the strongest light renders at `AUTO_WHITE`.
/// Outdoors `sky` ([`crate::sky::SkyMap::key`]) stands for the sun.
pub fn auto_ev100(lights: &[RenderLight], sky: Option<f64>) -> f64 {
    let key = lights
        .iter()
        .filter(|l| sky.is_none() || l.sun_dir().is_none())
        .map(|l| l.key_lux)
        .fold(sky.unwrap_or(0.0).max(1.0), f64::max);
    // L = E / pi, exposure = 1 / (1.2 * 2^EV)  =>  2^EV = E / (1.2 * pi * AUTO_WHITE)
    let ev = (key / (1.2 * std::f64::consts::PI * AUTO_WHITE)).log2();
    (ev * 1000.0).round() / 1000.0
}

/// The light to expose for under a sky that gives `lux`: dusk and night stay darker than day,
/// by up to two stops.
pub fn dim_sky(lux: f64) -> f64 {
    let lux = lux.max(1.0);
    let lost = (300.0 / lux).log2().max(0.0);
    lux * (2.2 * (1.0 - (-lost / 5.0).exp())).exp2()
}

/// How much brighter moonlight counts than it is when a picture is exposed: two stops.
const MOONLIT: f64 = 4.0;

/// The moon of the sky, if it is up.
pub fn brightest_moon(lights: &[RenderLight]) -> Option<&RenderLight> {
    let up = |l: &&RenderLight| l.moon.is_some() && l.sun_dir().is_some_and(|d| d.y < 0.0);
    let moons = lights.iter().filter(up);
    moons.max_by(|a, b| a.intensity.total_cmp(&b.intensity))
}

/// The one that the sky belongs to.
pub fn strongest_sun(lights: &[RenderLight]) -> Option<&RenderLight> {
    let suns = lights.iter().filter(|l| l.is_sun());
    suns.max_by(|a, b| a.intensity.total_cmp(&b.intensity))
}

/// The middle of all things on the ground, x and z, and how far they reach from there.
pub fn spread(scene: &Scene, pose: &Pose, ids: &[&str]) -> ([f64; 2], f64) {
    let all: Vec<Aabb> = (ids.iter())
        .filter_map(|id| pose.node_bounds(scene, id))
        .filter(|b| !b.is_empty())
        .collect();
    let mut whole = Aabb::EMPTY;
    all.iter().for_each(|b| whole = whole.union(b));
    if whole.is_empty() {
        return ([0.0; 2], 0.0);
    }
    // Not the land itself, and the one in the middle, so that far mountains do not count.
    let size = |b: &Aabb| (b.max.x - b.min.x).max(b.max.z - b.min.z);
    let small: Vec<&Aabb> = (all.iter())
        .filter(|b| size(b) < 0.3 * size(&whole))
        .collect();
    let middle = [DVec3::X, DVec3::Z].map(|axis| {
        let mut at: Vec<f64> = small.iter().map(|b| b.center().dot(axis)).collect();
        at.sort_by(f64::total_cmp);
        let half = at.get(at.len() / 2).copied();
        half.unwrap_or(whole.center().dot(axis))
    });
    (middle, size(&whole) * 0.5)
}

pub fn exposure(ev100: f64) -> f64 {
    1.0 / (1.2 * 2f64.powf(ev100))
}

/// Light-space orthographic projection covering `bounds`, plus texel size in metres.
pub fn shadow_matrix(dir: DVec3, bounds: &Aabb) -> (DMat4, f64) {
    let center = bounds.center();
    let radius = ((bounds.max - bounds.min).length() * 0.5).max(1e-3);
    let up = if dir.y.abs() > 0.99 {
        DVec3::Z
    } else {
        DVec3::Y
    };
    let view = DMat4::look_at_rh(center - dir * radius * 2.0, center, up);
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = DVec3::splat(f64::NEG_INFINITY);
    for c in bounds.corners() {
        let p = view.transform_point3(c);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    // A little margin so PCF taps at the edge stay inside the map.
    let pad = (hi - lo).max_element() * 0.02 + 1e-3;
    let (l, r, b, t) = (lo.x - pad, hi.x + pad, lo.y - pad, hi.y + pad);
    // View space looks down -Z: near/far are distances.
    let near = (-hi.z - pad).max(1e-4);
    let far = -lo.z + pad;
    let proj = DMat4::orthographic_rh(l, r, b, t, near, far);
    (proj * view, (r - l).max(t - b) / SHADOW_SIZE as f64)
}

/// Height of the `ground: true` floor: y = 0, or under the lowest object if it is lower. That of
/// a real film stays where it is.
pub fn ground_height(bounds: &Aabb, cameras: &[&engine3d_scene::Camera]) -> f64 {
    if cameras.iter().any(|c| c.filmed) {
        return 0.0;
    }
    bounds.min.y.min(0.0)
}

/// Colour of the floor, and of the ground under the sky.
pub const GROUND_COLOR: [f32; 4] = [0.42, 0.42, 0.43, 1.0];

/// The floor instance: a quad six times the subject's radius around it, object ID 0
/// (background), this colour and `emissive.w = 1` so the shader fades its edge into the background.
pub fn ground_instance(scene: &Scene, bounds: &Aabb, y: f64, color: [f32; 4]) -> Instance {
    let c = bounds.center();
    let r = ((bounds.max - bounds.min).length() * 0.5).max(0.5) * 6.0;
    let model = DMat4::from_scale_rotation_translation(
        DVec3::new(r, 1.0, r),
        glam::DQuat::IDENTITY,
        DVec3::new(c.x, y, c.z),
    );
    let nm = DMat3::from_mat4(model).inverse().transpose();
    Instance {
        model: model.as_mat4().to_cols_array_2d(),
        normal: [
            nm.x_axis.as_vec3().extend(0.0).to_array(),
            nm.y_axis.as_vec3().extend(0.0).to_array(),
            nm.z_axis.as_vec3().extend(0.0).to_array(),
        ],
        base_color: color,
        params: [0.0, 0.85, 1.0, -1.0],
        emissive: [0.0, 0.0, 0.0, 1.0],
        object_id: 0,
        film: 0,
        sets: link_bits(scene, &link_groups(scene), None),
        ior: 1.5,
        tint: !0,
        under: 0,
    }
}

/// `bounds` grown by the shadow it casts along `dir` onto the floor at `floor_y`, so the
/// shadow map covers the shadow on the ground too.
pub fn with_ground_shadow(bounds: &Aabb, dir: DVec3, floor_y: f64) -> Aabb {
    let mut out = *bounds;
    if dir.y < -1e-3 {
        for c in bounds.corners() {
            let t = (c.y - floor_y) / -dir.y;
            let p = c + dir * t;
            out = out.union(&Aabb { min: p, max: p });
        }
    }
    out
}

/// Inputs for one view's uniform.
/// A lamp's cube shadow map.
#[derive(Clone, Copy, Debug)]
pub struct LampShadow {
    /// Index into the frame's lights.
    pub light: usize,
    /// Index into the array of cubes.
    pub cube: usize,
    pub near: f64,
    pub far: f64,
}

pub struct ViewSetup<'a> {
    pub view_proj: DMat4,
    pub view: DMat4,
    /// Where the eye is, and 1. Without perspective: the way towards the viewer, and 0.
    pub eye: glam::DVec4,
    pub lights: &'a [RenderLight],
    pub exposure: f64,
    /// Factor for the light from around, and what is there.
    pub env: f64,
    pub around: crate::sky::Around<'a>,
    /// Shadow maps of directional lights in use.
    pub sun_shadows: &'a [SunShadow],
    pub air: crate::haze::Air,
    /// The lights that stand for flames.
    pub burning: &'a [usize],
    /// Sun, moon and stars.
    pub heavens: crate::heavens::Heavens,
    /// Corner of the image of traced reflections and glass, if there is one.
    pub shine_at: Option<[u32; 2]>,
    /// 16-tap Poisson shadow filter instead of 3x3 (`quality: "high"`).
    pub soft_shadows: bool,
    /// Tone mapper.
    pub tonemap: engine3d_runtime::Tonemap,
    /// Cube shadow maps in use.
    pub lamp_shadows: &'a [LampShadow],
    /// Rendered pixels per texel of the traced bounced light (0: none).
    pub gi_texel: u32,
    /// The traced light includes the shadows of area lights.
    pub traced_panels: bool,
    /// Steps of brightness of a cartoon (0: smooth).
    pub bands: u32,
    /// Colour behind everything (linear), unless the sky shows there.
    pub background: Option<[f64; 3]>,
    /// The floor shows only the shadows on it.
    pub bare_floor: bool,
}

/// Environment luminance follows the key light: 0.3 of a white surface's luminance under it,
/// so the surround fills shadows without flattening the key.
pub fn env_scale(lights: &[RenderLight], exposure: f64) -> f64 {
    let key = lights.iter().map(|l| l.key_lux).fold(0.0, f64::max);
    0.3 * key / std::f64::consts::PI * exposure
}

pub fn frame_uniform(v: &ViewSetup) -> FrameUniform {
    let mut u = FrameUniform::zeroed();
    u.counts[1] = v.bands;
    // Depth from 1 at the camera to 0 far away (see the pipelines).
    let turned = DMat4::from_cols_array_2d(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0, 1.0],
    ]);
    u.view_proj = (turned * v.view_proj).as_mat4().to_cols_array_2d();
    u.view = v.view.as_mat4().to_cols_array_2d();
    u.camera_pos = v.eye.as_vec4().to_array();
    for (i, l) in v.lights.iter().enumerate() {
        u.light_dir[i] = match l.kind {
            LightKind::Directional(d) => {
                u.light_inner[i][1] = 2.0 * f32::from(v.heavens.moon == Some(i));
                d.as_vec3().extend(0.0).to_array()
            }
            LightKind::Point(p) => {
                u.light_inner[i][1] = f32::from(v.burning.contains(&i));
                if let Some(s) = l.shape {
                    u.light_axis[i] = s.turn.to_array();
                    u.light_inner[i][0] = f32::from(s.which) + 1.0;
                }
                p.as_vec3().extend(1.0).to_array()
            }
            LightKind::Spot {
                pos,
                dir,
                cos_outer,
                cos_inner,
            } => {
                u.light_axis[i] = dir.as_vec3().extend(cos_outer as f32).to_array();
                u.light_inner[i][0] = cos_inner as f32;
                pos.as_vec3().extend(2.0).to_array()
            }
            LightKind::Area { pos, x, y, unseen } => {
                u.light_axis[i] = x.as_vec3().extend(0.0).to_array();
                u.light_inner[i] = y.as_vec3().extend(f32::from(unseen)).to_array();
                pos.as_vec3().extend(3.0).to_array()
            }
        };
        u.light_inner[i][3] += 2.0 * f32::from(l.link.group);
        let s = l.intensity * v.exposure;
        u.light_color[i] = [
            (l.color[0] * s) as f32,
            (l.color[1] * s) as f32,
            (l.color[2] * s) as f32,
            l.range.unwrap_or(0.0) as f32,
        ];
    }
    if v.traced_panels {
        let traced = v.lights.iter().enumerate();
        for (k, (i, _)) in traced.filter(|(_, l)| l.is_area() && l.shadows).enumerate() {
            u.light_color[i][3] = k as f32 + 1.0;
        }
    }
    u.haze = [v.air.takes, v.air.thins, 0.0, 0.0];
    u.haze_tint = v.air.tint.to_array();
    u.gi[0] = v.gi_texel as f32;
    if v.eye.w == 0.0 {
        // As at 40 degrees where the picture is as high.
        let high = 2.0 / (v.view_proj * v.view.inverse()).y_axis.y;
        u.night[1] = (high * 0.0137) as f32;
    }
    if let Some([r, g, b]) = v.background.map(|b| b.map(|c| c as f32)) {
        u.background = [r, g, b, if v.bare_floor { 2.0 } else { 1.0 }];
    } else {
        let mut turn = v.view;
        turn.w_axis = glam::DVec4::W;
        let rays = if v.eye.w == 0.0 {
            // The same everywhere in the picture.
            let ahead = (-v.eye.truncate()).extend(1.0);
            DMat4::from_cols(
                glam::DVec4::ZERO,
                glam::DVec4::ZERO,
                glam::DVec4::ZERO,
                ahead,
            )
        } else {
            (v.view_proj * v.view.inverse() * turn).inverse()
        };
        u.rays = rays.as_mat4().to_cols_array_2d();
        let photo = v.around.photo();
        u.disc_dir[3] = f32::from(photo.is_some());
        if let Some((to, light)) = v.heavens.sun {
            u.disc_dir = to.extend(u.disc_dir[3]).to_array();
            u.disc_color = light.extend(0.0).to_array();
        }
        u.night[0] = v.heavens.stars;
        u.moon_dir = v.heavens.moon_dir.to_array();
        u.moon_color = v.heavens.moon_color.to_array();
    }
    if let Some([x, y]) = v.shine_at {
        u.gi[1..].copy_from_slice(&[1.0, x as f32, y as f32]);
    }
    u.env = [
        v.env as f32,
        v.around.code(),
        match v.tonemap {
            engine3d_runtime::Tonemap::Aces => 0.0,
            engine3d_runtime::Tonemap::Neutral => 1.0,
            engine3d_runtime::Tonemap::Agx => 2.0,
            engine3d_runtime::Tonemap::Standard => 3.0,
            engine3d_runtime::Tonemap::Wide => 4.0,
        },
        0.0,
    ];
    let soft = if v.soft_shadows { 1.0 } else { 0.0 };
    u.shadow = [
        1.0 / SHADOW_SIZE as f32,
        v.around.sun_width().tan(),
        0.0,
        soft,
    ];
    for (i, SunShadow { map: s, layer }) in v.sun_shadows.iter().enumerate() {
        let of = &mut u.light_shadow[s.light];
        if !s.fine {
            of[3] = i as f32 + 1.0;
        } else {
            if of[1] == 0.0 {
                of[0] = i as f32;
            }
            of[1] += 1.0;
        }
        u.sun_view_proj[i] = s.matrix.as_mat4().to_cols_array_2d();
        // Depth range of the orthographic shadow map in metres (its z row scales by
        // 1 / (far - near)), for contact-hardening penumbrae.
        let m = &s.matrix;
        let zrow = DVec3::new(m.x_axis.z, m.y_axis.z, m.z_axis.z);
        let range = 1.0 / zrow.length().max(1e-12);
        let least = if s.fine { 3.0 * s.texel / range } else { 5e-4 };
        u.sun_size[i] = [s.texel as f32, range as f32, least as f32, *layer as f32];
    }
    u.counts[0] = v.lights.len() as u32;
    for s in v.lamp_shadows {
        let light = &v.lights[s.light];
        let radius = if v.soft_shadows || light.is_area() {
            light.radius
        } else {
            0.0
        };
        u.light_shadow[s.light] = [
            s.near as f32,
            s.far as f32,
            radius as f32,
            s.cube as f32 + 1.0,
        ];
    }
    u
}

/// Cache key for the shadow map: light direction, the map's matrix and every caster's
/// mesh and transform. Equal keys mean the stored map is still valid.
pub fn shadow_key(dir: DVec3, matrix: &DMat4, draw: &FrameDraw) -> blake3::Hash {
    let mut h = blake3::Hasher::new();
    h.update(bytemuck::cast_slice(&dir.to_array()));
    h.update(bytemuck::cast_slice(&matrix.to_cols_array()));
    let throws = |hidden: u32| hidden & crate::gpu::SHADOWLESS == 0;
    for b in (draw.batches.iter()).filter(|b| !b.clear && throws(b.hidden)) {
        h.update(b.mesh_hash.as_bytes());
        for inst in &draw.instances[b.first as usize..(b.first + b.count) as usize] {
            h.update(bytemuck::cast_slice(&inst.model));
            if b.cut {
                h.update(bytemuck::cast_slice(&[inst.base_color[3], inst.params[3]]));
            }
        }
        if b.cut {
            h.update(b.material_key.as_bytes());
        }
    }
    // Skinned casters: their pose is in the palette.
    let sets = |d: &SkinnedDraw| draw.instances[d.instance as usize].sets;
    for d in (draw.skinned.iter()).filter(|d| !d.clear && throws(sets(d))) {
        h.update(d.mesh_hash.as_bytes());
        h.update(d.skin.weights_hash.as_bytes());
        h.update(bytemuck::cast_slice(
            &draw.instances[d.instance as usize].model,
        ));
        h.update(bytemuck::cast_slice(&d.palette));
        if d.cut {
            let inst = &draw.instances[d.instance as usize];
            h.update(bytemuck::cast_slice(&[inst.base_color[3], inst.params[3]]));
            h.update(d.material_key.as_bytes());
        }
    }
    h.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finer_shadow_maps_only_where_a_scene_is_big() {
        let cam = |eye: [f64; 3], target: [f64; 3]| engine3d_scene::Camera {
            eye,
            target,
            up: [0.0, 1.0, 0.0],
            vertical_fov_deg: 45.0,
            near: 0.05,
            far: 1000.0,
            ortho_height: None,
            moves: Default::default(),
            even: false,
            gentle: false,
            filmed: false,
            shift: [0.0; 2],
            upright: false,
        };
        let dir = DVec3::new(-1.0, -1.0, -0.4).normalize();
        let maps = |half: f64, c: &engine3d_scene::Camera| {
            let all = Aabb {
                min: DVec3::new(-half, 0.0, -half),
                max: DVec3::new(half, half * 0.3, half),
            };
            let (matrix, texel) = shadow_matrix(dir, &all);
            let whole = SunMap {
                light: 0,
                dir,
                matrix,
                texel,
                fine: false,
            };
            (fine_maps(c, 1.6, &whole, &all), texel)
        };
        let near = cam([0.0, 2.0, 10.0], [0.0, 1.0, 0.0]);
        assert!(maps(5.0, &near).0.is_empty());
        // A nut on a table: one map, of the nut.
        let (nut, table) = maps(2.0, &cam([0.0, 0.3, 0.4], [0.0, 0.0, 0.0]));
        assert!(nut.len() == 1 && nut[0].texel < table / 3.0);
        for (c, looks_at) in [
            (near, DVec3::Y),
            // From afar through a long lens.
            (
                engine3d_scene::Camera {
                    vertical_fov_deg: 3.0,
                    ..cam([0.0, 40.0, 280.0], [60.0, 2.0, -100.0])
                },
                DVec3::new(60.0, 2.0, -100.0),
            ),
            (
                engine3d_scene::Camera {
                    ortho_height: Some(12.0),
                    ..cam([200.0, 200.0, 200.0], [0.0, 0.0, 0.0])
                },
                DVec3::ZERO,
            ),
        ] {
            let (fine, coarse) = maps(300.0, &c);
            assert!((1..=3).contains(&fine.len()));
            assert!(fine.windows(2).all(|w| w[0].texel <= w[1].texel));
            // What it looks at: in one whose texels are no larger than a pixel of 600.
            let away = (looks_at - DVec3::from_array(c.eye)).length();
            let high = c
                .ortho_height
                .unwrap_or(2.0 * away * (c.vertical_fov_deg / 2.0).to_radians().tan());
            let holds = |m: &&SunMap| {
                let p = m.matrix.project_point3(looks_at);
                p.x.abs() < 0.9 && p.y.abs() < 0.9 && (0.0..1.0).contains(&p.z)
            };
            let best = fine.iter().find(holds).expect("a map of what is looked at");
            assert!(
                best.texel < high / 600.0 && best.texel < coarse / 3.0,
                "{} {coarse}",
                best.texel
            );
            // Whatever shades it is in there too.
            let high_up = best.matrix.project_point3(looks_at - dir * 80.0);
            assert!((0.0..1.0).contains(&high_up.z));
        }
    }

    #[test]
    fn shadow_matrix_maps_bounds_into_clip_volume() {
        let b = Aabb {
            min: DVec3::new(-6.0, -0.1, -6.0),
            max: DVec3::new(6.0, 1.0, 6.0),
        };
        let (m, texel) = shadow_matrix(DVec3::new(-1.0, -2.0, -1.0).normalize(), &b);
        for c in b.corners() {
            let p = m.project_point3(c);
            assert!(p.x.abs() <= 1.0 && p.y.abs() <= 1.0, "{p}");
            assert!((0.0..=1.0).contains(&p.z), "{p}");
        }
        assert!(texel > 0.0 && texel < 0.02);
    }

    #[test]
    fn auto_exposure_tracks_the_key_light() {
        let l = |lux| RenderLight {
            kind: LightKind::Directional(DVec3::NEG_Y),
            color: [1.0; 3],
            intensity: lux,
            range: None,
            radius: 0.0,
            shadows: false,
            key_lux: lux,
            moon: None,
            link: Default::default(),
            shape: None,
        };
        let ev = auto_ev100(&[l(12_000.0)], None);
        let white = 12_000.0 / std::f64::consts::PI * exposure(ev);
        assert!((white - AUTO_WHITE).abs() < 1e-3, "{white}");
        assert!((auto_ev100(&[l(24_000.0)], None) - ev - 1.0).abs() < 2e-3);
    }
}
