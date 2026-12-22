//! CPU-side preparation of one frame: what to draw, lights, exposure and shadow frustum.

use std::collections::BTreeMap;

use bytemuck::Zeroable;
use engine3d_geometry::Aabb;
use engine3d_scene::{Light, Material, Pose, Scene};
use glam::{DMat3, DMat4, DVec3};

use crate::gpu::{
    material_key, FrameUniform, Instance, MAX_LIGHTS, POINT_SHADOW_SIZE, SHADOW_SIZE,
};

/// Illuminance of the light added to scenes that have none.
pub const DEFAULT_LUX: f64 = 10_000.0;
/// Auto exposure puts a white Lambert surface facing the key light at this level.
const AUTO_WHITE: f64 = 0.9;

/// Effectively visible nodes with a mesh, in scene order. Index + 1 is the object ID.
pub fn drawable_nodes(scene: &Scene) -> Vec<String> {
    scene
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
        .collect()
}

/// One instanced draw: `count` instances of one mesh with one texture set from `first`.
pub struct Batch {
    pub material_key: String,
    pub mesh_hash: String,
    pub first: u32,
    pub count: u32,
}

/// One skinned node, drawn on its own with its joint palette.
pub struct SkinnedDraw {
    pub material_key: String,
    pub mesh_hash: String,
    /// The skin itself, to upload its per-vertex buffer.
    pub skin: std::sync::Arc<engine3d_scene::Skin>,
    /// Index into `FrameDraw::instances`.
    pub instance: u32,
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
}

/// Linear diffuse colour (base colour x (1 - metallic)) indexed by object ID; index 0 is
/// the floor. IDs with no instance are white.
pub fn diffuse_albedo(draw: &FrameDraw) -> Vec<[f32; 3]> {
    let mut out = vec![[1.0f32; 3]; draw.object_bounds.len() + 1];
    out[0] = [0.42, 0.42, 0.43];
    for i in &draw.instances {
        let id = (i.object_id & 0xffff) as usize;
        if let Some(a) = out.get_mut(id) {
            let k = 1.0 - i.params[0].clamp(0.0, 1.0);
            *a = [
                i.base_color[0] * k,
                i.base_color[1] * k,
                i.base_color[2] * k,
            ];
        }
    }
    out
}

/// How strongly each object ID glows, 0 (not at all) to 1 (at least as
/// bright as display white), by its brightest emissive channel. Emissive colour is relative
/// to display white already: exposure does not change it.
pub fn glow(draw: &FrameDraw) -> Vec<f32> {
    let mut out = vec![0.0f32; draw.object_bounds.len() + 1];
    for i in &draw.instances {
        if let Some(g) = out.get_mut((i.object_id & 0xffff) as usize) {
            let e = i.emissive;
            *g = e[0].max(e[1]).max(e[2]).clamp(0.0, 1.0);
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
            *g = [i.emissive[0], i.emissive[1], i.emissive[2]];
            any |= g.iter().any(|&c| c > 1.0);
        }
    }
    any.then_some(out)
}

/// A reflection probe: rendered from `center`, used by the object `object_id`.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    pub center: DVec3,
    pub object_id: u32,
}

/// Give up to `MAX_PROBES` of the glossiest, largest objects a reflection probe, and mark
/// their instances with the slot (object ID bits 16 and up: slot + 1).
pub fn assign_probes(draw: &mut FrameDraw) -> Vec<Probe> {
    let mut candidates: Vec<(f64, u32)> = draw
        .instances
        .iter()
        .filter(|i| i.object_id > 0 && i.emissive[3] == 0.0)
        .filter_map(|i| {
            let (metal, rough) = (i.params[0] as f64, i.params[1] as f64);
            if rough >= 0.45 || (metal < 0.5 && rough > 0.3) {
                return None;
            }
            let b = draw.object_bounds.get(i.object_id as usize - 1)?;
            let size = (b.max - b.min).length();
            Some((size * (0.5 + metal) * (1.0 - rough), i.object_id))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    candidates.truncate(crate::gpu::MAX_PROBES);
    let probes: Vec<Probe> = candidates
        .iter()
        .map(|&(_, id)| Probe {
            center: draw.object_bounds[id as usize - 1].center(),
            object_id: id,
        })
        .collect();
    for inst in &mut draw.instances {
        if let Some(slot) = probes.iter().position(|p| p.object_id == inst.object_id) {
            inst.object_id |= (slot as u32 + 1) << 16;
        }
    }
    probes
}

/// View-projection and eye for face `f` of a cube probe at `center` (wgpu/Vulkan cube
/// face order +X, -X, +Y, -Y, +Z, -Z), with the classic OpenGL face up vectors. wgpu
/// stores clip-space +y in the top row where OpenGL stores it in the bottom one, so the
/// projection flips y to match the cube's texel layout.
pub fn probe_face(center: DVec3, f: usize, far: f64) -> (DMat4, DMat4) {
    cube_face(center, f, 0.005, far)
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

pub fn frame_draw(scene: &Scene, pose: &Pose, draw_ids: &[String]) -> FrameDraw {
    let default_material = Material::default();
    // Group by (texture set, mesh) so each group is one instanced draw; BTreeMap keeps the
    // order stable.
    let mut groups: BTreeMap<(String, &str), Vec<Instance>> = BTreeMap::new();
    let mut skinned: Vec<(SkinnedDraw, Instance)> = Vec::new();
    let mut bounds = Aabb::EMPTY;
    let mut object_bounds = Vec::with_capacity(draw_ids.len());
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
        let c = mat.base_color;
        let e = mat.emissive;
        let key = (material_key(scene, &mat.textures), asset.hash.as_str());
        let instance = Instance {
            model: world.as_mat4().to_cols_array_2d(),
            normal: [
                nm.x_axis.as_vec3().extend(0.0).to_array(),
                nm.y_axis.as_vec3().extend(0.0).to_array(),
                nm.z_axis.as_vec3().extend(0.0).to_array(),
            ],
            base_color: [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32],
            params: [
                mat.metallic as f32,
                mat.roughness as f32,
                if det < 0.0 { -1.0 } else { 1.0 },
                mat.alpha_cutoff.map_or(-1.0, |a| a as f32),
            ],
            emissive: [e[0] as f32, e[1] as f32, e[2] as f32, 0.0],
            object_id: i as u32 + 1,
            _pad: [0; 3],
        };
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
                        palette,
                    },
                    instance,
                ));
            }
            None => groups.entry(key).or_default().push(instance),
        }
    }
    let mut batches = Vec::with_capacity(groups.len());
    let mut instances = Vec::with_capacity(draw_ids.len());
    for ((material_key, hash), list) in groups {
        batches.push(Batch {
            material_key,
            mesh_hash: hash.to_owned(),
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
    }
}

/// A light ready for the shader.
#[derive(Clone, Copy, Debug)]
pub struct RenderLight {
    pub kind: LightKind,
    pub color: [f64; 3],
    /// Lux for a directional light, candela for a point light.
    pub intensity: f64,
    /// Point lights: cut-off distance in metres.
    pub range: Option<f64>,
    /// Point and spot lights: bulb radius in metres, for soft shadows.
    pub radius: f64,
    pub shadows: bool,
    /// Illuminance it gives the scene, in lux: for a point light, at the scene's centre
    /// (no closer than a quarter of the scene's radius). Ranks lights and sets exposure.
    pub key_lux: f64,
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
}

impl RenderLight {
    pub fn sun_dir(&self) -> Option<DVec3> {
        match self.kind {
            LightKind::Directional(d) => Some(d),
            LightKind::Point(_) | LightKind::Spot { .. } => None,
        }
    }
    /// Position of a point or spot light (they share the cube shadow map).
    pub fn point_pos(&self) -> Option<DVec3> {
        match self.kind {
            LightKind::Point(p) | LightKind::Spot { pos: p, .. } => Some(p),
            LightKind::Directional(_) => None,
        }
    }
}

/// Bulb radius of a point or spot light that does not set one: a household bulb.
const BULB_RADIUS: f64 = 0.03;

/// Lights in shader order, at most four by `key_lux`, except that the strongest
/// directional light with shadows goes first (it owns the shadow map). `bounds` is the
/// scene's extent, to rank point lights. Scenes without lights get a default key light
/// from above, front and left, casting shadows.
pub fn lights(scene: &Scene, bounds: &Aabb) -> (Vec<RenderLight>, Vec<String>) {
    let mut warnings = Vec::new();
    let (center, radius) = if bounds.is_empty() {
        (DVec3::ZERO, 1.0)
    } else {
        (
            bounds.center(),
            ((bounds.max - bounds.min).length() * 0.5).max(1e-3),
        )
    };
    let mut all: Vec<RenderLight> = scene
        .lights
        .values()
        .map(|l| match &**l {
            Light::Directional {
                direction,
                lux,
                color,
                shadows,
            } => RenderLight {
                kind: LightKind::Directional(
                    DVec3::from_array(*direction).normalize_or(DVec3::NEG_Y),
                ),
                color: *color,
                intensity: *lux,
                range: None,
                radius: 0.0,
                shadows: *shadows,
                key_lux: *lux,
            },
            Light::Point {
                position,
                lumens,
                color,
                range,
                radius: bulb,
                shadows,
            } => {
                let pos = DVec3::from_array(*position);
                let cd = lumens / (4.0 * std::f64::consts::PI);
                let d2 = pos.distance_squared(center).max((0.25 * radius).powi(2));
                RenderLight {
                    kind: LightKind::Point(pos),
                    color: *color,
                    intensity: cd,
                    range: *range,
                    radius: bulb.unwrap_or(BULB_RADIUS),
                    shadows: *shadows,
                    key_lux: cd / d2,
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
                }
            }
        })
        .filter(|l| l.intensity > 0.0)
        .collect();
    all.sort_by(|a, b| b.key_lux.total_cmp(&a.key_lux));
    if let Some(i) = all.iter().position(|l| l.shadows && l.sun_dir().is_some()) {
        let caster = all.remove(i);
        all.insert(0, caster);
    }
    if all.len() > MAX_LIGHTS {
        warnings.push(format!(
            "{} lights; the renderer uses the {MAX_LIGHTS} strongest (sun shadow caster first)",
            all.len()
        ));
        all.truncate(MAX_LIGHTS);
    }
    if all.is_empty() {
        all.push(RenderLight {
            kind: LightKind::Directional(DVec3::new(0.45, -0.8, -0.4).normalize()),
            color: [1.0, 0.98, 0.95],
            intensity: DEFAULT_LUX,
            range: None,
            radius: 0.0,
            shadows: true,
            key_lux: DEFAULT_LUX,
        });
    }
    if all
        .iter()
        .filter(|l| l.shadows && l.point_pos().is_some())
        .count()
        > 1
    {
        warnings.push(
            "only the strongest point or spot light with shadows casts them; turn shadows off \
             on the others to silence this"
                .into(),
        );
    }
    (all, warnings)
}

/// Index of the point or spot light that gets the cube shadow map.
pub fn point_shadow_light(lights: &[RenderLight]) -> Option<usize> {
    lights
        .iter()
        .position(|l| l.shadows && l.point_pos().is_some())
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

/// Auto exposure (EV100, rounded to 3 decimals so passing it back reproduces the image):
/// a white Lambert surface facing the strongest light renders at `AUTO_WHITE`.
pub fn auto_ev100(lights: &[RenderLight]) -> f64 {
    let key = lights.iter().map(|l| l.key_lux).fold(1.0, f64::max);
    // L = E / pi, exposure = 1 / (1.2 * 2^EV)  =>  2^EV = E / (1.2 * pi * AUTO_WHITE)
    let ev = (key / (1.2 * std::f64::consts::PI * AUTO_WHITE)).log2();
    (ev * 1000.0).round() / 1000.0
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

/// Height of the `ground: true` floor: y = 0, or under the lowest object if it is lower.
pub fn ground_height(bounds: &Aabb) -> f64 {
    bounds.min.y.min(0.0)
}

/// The floor instance: a quad six times the subject's radius around it, object ID 0
/// (background) and `emissive.w = 1` so the shader fades its edge into the background.
pub fn ground_instance(bounds: &Aabb) -> Instance {
    let c = bounds.center();
    let r = ((bounds.max - bounds.min).length() * 0.5).max(0.5) * 6.0;
    let y = ground_height(bounds);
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
        base_color: [0.42, 0.42, 0.43, 1.0],
        params: [0.0, 0.85, 1.0, -1.0],
        emissive: [0.0, 0.0, 0.0, 1.0],
        object_id: 0,
        _pad: [0; 3],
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
pub struct ViewSetup<'a> {
    pub view_proj: DMat4,
    pub view: DMat4,
    pub eye: DVec3,
    pub lights: &'a [RenderLight],
    pub exposure: f64,
    /// 0 none, 1 flat, 2 studio.
    pub preset: u32,
    pub shadow: Option<(DMat4, f64)>,
    /// Reflection probes in use for this view (empty: none).
    pub probes: &'a [Probe],
    /// Rendering a probe face that leaves out this object ID.
    pub probe_face_of: Option<u32>,
    /// 16-tap Poisson shadow filter instead of 3x3 (`quality: "high"`).
    pub soft_shadows: bool,
    /// Tone mapper.
    pub tonemap: engine3d_runtime::Tonemap,
    /// Cube shadow map in use: (index into `lights`, near, far).
    pub point_shadow: Option<(usize, f64, f64)>,
}

pub fn frame_uniform(v: &ViewSetup) -> FrameUniform {
    let mut u = FrameUniform::zeroed();
    u.view_proj = v.view_proj.as_mat4().to_cols_array_2d();
    u.view = v.view.as_mat4().to_cols_array_2d();
    u.camera_pos = v.eye.as_vec3().extend(1.0).to_array();
    for (i, l) in v.lights.iter().enumerate() {
        u.light_dir[i] = match l.kind {
            LightKind::Directional(d) => d.as_vec3().extend(0.0).to_array(),
            LightKind::Point(p) => p.as_vec3().extend(1.0).to_array(),
            LightKind::Spot {
                pos,
                dir,
                cos_outer,
                cos_inner,
            } => {
                u.light_axis[i] = dir.as_vec3().extend(cos_outer as f32).to_array();
                u.light_inner[i] = cos_inner as f32;
                pos.as_vec3().extend(2.0).to_array()
            }
        };
        let s = l.intensity * v.exposure;
        u.light_color[i] = [
            (l.color[0] * s) as f32,
            (l.color[1] * s) as f32,
            (l.color[2] * s) as f32,
            l.range.unwrap_or(0.0) as f32,
        ];
    }
    // Environment luminance follows the key light: 0.3 of a white surface's luminance
    // under it, so the surround fills shadows without flattening the key.
    let key = v.lights.iter().map(|l| l.key_lux).fold(0.0, f64::max);
    let env = 0.3 * key / std::f64::consts::PI * v.exposure;
    u.env = [
        env as f32,
        v.preset as f32,
        match v.tonemap {
            engine3d_runtime::Tonemap::Aces => 0.0,
            engine3d_runtime::Tonemap::Neutral => 1.0,
            engine3d_runtime::Tonemap::Agx => 2.0,
        },
        0.0,
    ];
    if let Some((m, texel)) = v.shadow {
        u.light_view_proj = m.as_mat4().to_cols_array_2d();
        let soft = if v.soft_shadows { 1.0 } else { 0.0 };
        u.shadow = [1.0 / SHADOW_SIZE as f32, texel as f32, 1.0, soft];
        // Depth range of the orthographic shadow map in metres (its z row scales by
        // 1 / (far - near)), for contact-hardening penumbrae.
        let zrow = DVec3::new(m.x_axis.z, m.y_axis.z, m.z_axis.z);
        u.env[3] = (1.0 / zrow.length().max(1e-12)) as f32;
    }
    u.counts = [
        v.lights.len() as u32,
        v.probe_face_of.unwrap_or(0),
        v.probe_face_of.is_some() as u32,
        v.point_shadow.map_or(0, |(i, ..)| i as u32 + 1),
    ];
    if let Some((i, near, far)) = v.point_shadow {
        let radius = if v.soft_shadows {
            v.lights[i].radius
        } else {
            0.0
        };
        u.point_shadow = [
            near as f32,
            far as f32,
            POINT_SHADOW_SIZE as f32,
            radius as f32,
        ];
    }
    for (k, p) in v.probes.iter().enumerate() {
        u.probes[k] = [p.center.x as f32, p.center.y as f32, p.center.z as f32, 1.0];
    }
    u
}

/// Cache key for the shadow map: light direction, the map's matrix and every caster's
/// mesh and transform. Equal keys mean the stored map is still valid.
pub fn shadow_key(dir: DVec3, matrix: &DMat4, draw: &FrameDraw) -> blake3::Hash {
    let mut h = blake3::Hasher::new();
    h.update(bytemuck::cast_slice(&dir.to_array()));
    h.update(bytemuck::cast_slice(&matrix.to_cols_array()));
    for b in &draw.batches {
        h.update(b.mesh_hash.as_bytes());
        for inst in &draw.instances[b.first as usize..(b.first + b.count) as usize] {
            h.update(bytemuck::cast_slice(&inst.model));
        }
    }
    // Skinned casters: their pose is in the palette.
    for d in &draw.skinned {
        h.update(d.mesh_hash.as_bytes());
        h.update(d.skin.weights_hash.as_bytes());
        h.update(bytemuck::cast_slice(
            &draw.instances[d.instance as usize].model,
        ));
        h.update(bytemuck::cast_slice(&d.palette));
    }
    h.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        };
        let ev = auto_ev100(&[l(12_000.0)]);
        let white = 12_000.0 / std::f64::consts::PI * exposure(ev);
        assert!((white - AUTO_WHITE).abs() < 1e-3, "{white}");
        assert!((auto_ev100(&[l(24_000.0)]) - ev - 1.0).abs() < 2e-3);
    }
}
