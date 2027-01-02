//! Headless wgpu renderer for engine3d.
//!
//! [`GpuRenderer`] implements [`RenderBackend`]: it draws the committed scene offscreen and
//! returns PNG images of these passes:
//!
//! - `color`: 8-bit sRGB RGB, 4x MSAA where supported. Metallic-roughness PBR (GGX) with
//!   up to 16 directional, point, spot or area lights (up to 4 suns with shadows have a
//!   shadow map each, every other light with shadows its own cube shadow map), a built-in studio environment for
//!   diffuse and specular image-based light, textures, physical exposure (EV100) and
//!   ACES tone mapping.
//! - `object_id`: 16-bit greyscale, single-sampled so values are exact. 0 is background,
//!   `1..=N` are drawn nodes in scene order; [`VisibleObject`] gives the mapping.
//! - `depth`: 16-bit greyscale, view-space distance along -Z in millimetres, 0 for
//!   background, clamped at 65535 (65.5 m).
//! - `base_color`, `normal`, `surface`: 8-bit RGB of what stands nearest, without any light:
//!   its colour (sRGB), the way it faces (world axes, `n * 0.5 + 0.5`, with normal maps), and
//!   occlusion, roughness and metalness. Black where there is nothing.
//!
//! The device is created on the first render, not at start-up, so model-only work never
//! touches a GPU. Meshes and textures are uploaded once per content hash and reused
//! across revisions; a material, light or camera edit uploads no geometry. The shadow
//! map is drawn once per frame and shared by every camera, and kept across requests
//! while no caster or light moves. Views go through a ring of in-flight slots (default
//! 2, `E3_RENDER_SLOTS` overrides) so GPU work, readback and PNG encoding (on worker
//! threads) overlap. Responses report what was reused in `RenderStats`.

mod alpha;
mod ao;
mod area;
mod blur;
mod clouds;
mod denoise;
mod drawn;
mod exr;
mod film;
mod gi;
mod glare;
mod glow;
mod gpu;
mod grade;
mod haze;
mod heavens;
mod output;
mod photo;
mod prep;
mod shine;
mod sky;
mod textures;
mod thin;
mod volume;

use engine3d_geometry::{bvh, hair, par};

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use engine3d_protocol::{ErrorCode, ErrorInfo, RenderStats, VisibleObject};
use engine3d_runtime::BACKGROUND;
use engine3d_runtime::{
    CloudKind, DrawnStyle, RenderBackend, RenderJob, RenderOutput, RenderedImage,
};
use engine3d_scene::model::{DEFAULT_FAR, DEFAULT_NEAR};
use engine3d_scene::{Material, Pose, Scene};
use glam::{DVec3, Vec3};
use wgpu::util::DeviceExt;

use gpu::{CacheCounts, Gpu};
use output::{Readback, Targets};
use prep::{FrameDraw, ViewSetup};

/// Default number of views in flight.
pub const DEFAULT_SLOTS: usize = 2;
/// Where a camera is, and 1; or without perspective the way back to the viewer, and 0.
fn viewer(cam: &engine3d_scene::model::Camera) -> glam::DVec4 {
    match cam.ortho_height {
        Some(_) => (-cam.ahead()).extend(0.0),
        None => DVec3::from_array(cam.eye).extend(1.0),
    }
}

/// Without perspective, and unless it is to cut things open, it shows what is behind it too:
/// how far back it must be for that, and for the way to the floor.
fn step_back(
    cam: &engine3d_scene::model::Camera,
    seen: &engine3d_geometry::Aabb,
    floor: Option<f64>,
) -> f64 {
    let Some(high) = cam.ortho_height.filter(|_| cam.near == 0.0) else {
        return 0.0;
    };
    let (eye, ahead) = (DVec3::from_array(cam.eye), cam.ahead());
    if seen.is_empty() {
        return high;
    }
    let size = (seen.max - seen.min).length();
    let nearest = (seen.center() - eye).dot(ahead) - size;
    let mut back = -nearest;
    if let Some(y) = floor.filter(|_| ahead.y < -0.01) {
        let lowest = eye.y - high * 0.5 * (1.0 - ahead.y * ahead.y).max(0.0).sqrt();
        back = back.max((y - lowest) / -ahead.y + size * 0.1);
    }
    back.max(0.0)
}

/// A camera whose limits were not asked for sees all of a landscape too, and from afar tells
/// near things from those behind them.
fn see_all(
    cam: &engine3d_scene::model::Camera,
    seen: &engine3d_geometry::Aabb,
) -> engine3d_scene::model::Camera {
    let mut cam = cam.clone();
    if cam.far != DEFAULT_FAR || seen.is_empty() {
        return cam;
    }
    let (eye, ahead) = (DVec3::from_array(cam.eye), cam.ahead());
    let depth = seen.corners().map(|c| (c - eye).dot(ahead));
    let farthest = depth.into_iter().fold(0.0, f64::max) * 1.01;
    if farthest > cam.far {
        cam.far = farthest;
        let gap = (eye - eye.clamp(seen.min, seen.max)).length();
        if cam.near == DEFAULT_NEAR && gap > 100.0 {
            // Things at the edge of the picture are nearer along the line of sight.
            cam.near = (gap * 0.1).max(cam.near);
        }
    }
    cam
}

fn stand_back(cam: &engine3d_scene::model::Camera, by: f64) -> engine3d_scene::model::Camera {
    if by == 0.0 {
        return cam.clone();
    }
    // What is up in its picture stays there.
    let cam = &match cam.upright {
        true => cam.settled(),
        false => cam.clone(),
    };
    let eye = DVec3::from_array(cam.eye) - cam.ahead() * by;
    engine3d_scene::model::Camera {
        eye: eye.to_array(),
        target: (eye + cam.ahead()).to_array(),
        far: cam.far + by,
        ..cam.clone()
    }
}

/// Half the height of the picture at a depth of one metre.
fn half(cam: &engine3d_scene::model::Camera) -> f64 {
    let wide = || (cam.vertical_fov_deg.to_radians() * 0.5).tan();
    cam.ortho_height.map_or_else(wide, |m| m * 0.5)
}

/// How far the middle of the picture is off what is straight ahead, to the right and up, in
/// halves of the picture.
fn lean(cam: &engine3d_scene::model::Camera, aspect: f64) -> [f32; 2] {
    let [x, y] = cam.shifted();
    [(2.0 * x / aspect) as f32, (2.0 * y) as f32]
}

fn seen_by(cam: &engine3d_scene::model::Camera, aspect: f64) -> blur::Seen {
    let view = cam.view();
    (cam.projection(aspect) * view, -view.row(2))
}

/// How much darker a picture gets as the sun goes down, in stops: at first this share of what
/// is lost, and never more than this many.
const DIMS: (f64, f64) = (0.55, 3.6);

/// Which adapter the renderer ended up on.
#[derive(Debug, Clone)]
pub struct AdapterSummary {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
}

/// GPU renderer. Cheap to construct; the device is created on first use.
pub struct GpuRenderer {
    state: Mutex<State>,
    slots: usize,
}

enum State {
    Uninit,
    Ready(Box<Gpu>),
    Failed(String),
}

impl Default for GpuRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuRenderer {
    /// Renderer with `E3_RENDER_SLOTS` slots (1..=8), default [`DEFAULT_SLOTS`].
    pub fn new() -> Self {
        let slots = std::env::var("E3_RENDER_SLOTS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_SLOTS);
        Self::with_slots(slots)
    }

    pub fn with_slots(slots: usize) -> Self {
        Self {
            state: Mutex::new(State::Uninit),
            slots: slots.clamp(1, 8),
        }
    }

    /// Create the device now (normally done on the first render). Returns the adapter used.
    pub fn init(&self) -> Result<AdapterSummary, ErrorInfo> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let gpu = ensure(&mut st)?;
        Ok(gpu.adapter.clone())
    }

    /// The adapter in use, if the device has been created.
    pub fn adapter(&self) -> Option<AdapterSummary> {
        match &*self.state.lock().unwrap_or_else(|e| e.into_inner()) {
            State::Ready(g) => Some(g.adapter.clone()),
            _ => None,
        }
    }
}

fn ensure(st: &mut State) -> Result<&mut Gpu, ErrorInfo> {
    if let State::Uninit = st {
        *st = match Gpu::new() {
            Ok(g) => State::Ready(Box::new(g)),
            Err(msg) => State::Failed(msg),
        };
    }
    match st {
        State::Ready(g) => Ok(g),
        State::Failed(msg) => Err(ErrorInfo::new(ErrorCode::GpuUnavailable, msg.clone())
            .with_hint(
                "No usable GPU adapter. On a machine without a GPU, install a software \
                 Vulkan driver (Mesa lavapipe, package mesa-vulkan-drivers). Model, inspect \
                 and export requests still work.",
            )),
        State::Uninit => unreachable!(),
    }
}

impl RenderBackend for GpuRenderer {
    fn render(&self, scene: &Scene, job: &RenderJob) -> Result<RenderOutput, ErrorInfo> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let gpu = ensure(&mut st)?;
        if job.transparent {
            return alpha::render(scene, job, |job| render(gpu, scene, job, self.slots));
        }
        render(gpu, scene, job, self.slots)
    }

    fn grade(
        &self,
        rgba: Vec<u8>,
        [w, h]: [u32; 2],
        grade: &engine3d_runtime::Grade,
        frame: i64,
    ) -> Result<Vec<u8>, ErrorInfo> {
        let mut r = output::Readback {
            w,
            h,
            color: rgba,
            ids: vec![],
            depth: vec![],
            layers: vec![],
        };
        // Pictures from elsewhere have no tone mapper; this one leaves most of a colour alone.
        grade::apply(&mut r, grade, engine3d_runtime::Tonemap::Neutral, frame);
        Ok(r.color)
    }
}

/// A submitted view waiting for its readback.
struct Pending {
    index: usize,
    ao: Option<ao::AoParams>,
    drawn: Option<drawn::Params>,
    halo: Option<Arc<Vec<[f32; 3]>>>,
    /// Smoke and fire, and whether flames get a halo.
    veil: (Option<Arc<volume::Seen>>, bool),
    /// The sun, if glare is asked for and it stands in the picture.
    sun: Option<glare::Sun>,
    blur: (Option<blur::Lens>, Option<blur::Moves>),
    /// How far the camera stands behind its place.
    back: f32,
    /// The picture traced as a whole, to be shown instead.
    traced: Option<shine::paths::Picture>,
    submission: Option<wgpu::SubmissionIndex>,
    mapped: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    objects: Vec<VisibleObject>,
}

/// Work for an encoder thread.
struct EncodeJob {
    index: usize,
    /// Full-size readback, before ambient occlusion and downsampling.
    readback: Readback,
    ao: Option<ao::AoParams>,
    drawn: Option<drawn::Params>,
    halo: Option<Arc<Vec<[f32; 3]>>>,
    veil: (Option<Arc<volume::Seen>>, bool),
    /// The sun, if glare is asked for and it stands in the picture.
    sun: Option<glare::Sun>,
    blur: (Option<blur::Lens>, Option<blur::Moves>),
    /// How far the camera stands behind its place.
    back: f32,
    /// The picture traced as a whole, to be shown instead.
    traced: Option<shine::paths::Picture>,
    objects: Vec<VisibleObject>,
}

/// The point to be sharp, if it is named: the middle of a node and what is below it, or its
/// origin if nothing of it is drawn.
fn focus_point(
    f: &engine3d_protocol::Focus,
    scene: &Scene,
    pose: &Pose,
    drawn: &[String],
) -> Option<DVec3> {
    let Some(node) = &f.node else {
        return f.at.map(DVec3::from_array);
    };
    let below = |id: &String| {
        let mut at = Some(id);
        while let Some(id) = at {
            if id == node {
                return true;
            }
            at = scene.nodes.get(id).and_then(|n| n.parent.as_ref());
        }
        false
    };
    let b = drawn
        .iter()
        .filter(|id| below(id))
        .filter_map(|id| pose.node_bounds(scene, id))
        .fold(engine3d_geometry::Aabb::EMPTY, |a, b| a.union(&b));
    if b.is_empty() {
        return pose.world.get(node).map(|w| w.w_axis.truncate());
    }
    Some(b.center())
}

fn gpu_err(msg: impl Into<String>) -> ErrorInfo {
    ErrorInfo::new(ErrorCode::GpuUnavailable, msg)
}

fn render(
    gpu: &mut Gpu,
    scene: &Scene,
    job: &RenderJob,
    slots: usize,
) -> Result<RenderOutput, ErrorInfo> {
    let start = Instant::now();
    let [w, h] = job.size;
    if w > gpu.max_dim || h > gpu.max_dim {
        return Err(ErrorInfo::new(
            ErrorCode::InvalidValue,
            format!("this GPU renders at most {0}x{0}", gpu.max_dim),
        )
        .with_path("/size"));
    }
    // One thing to draw for each material of a node; what is reported are nodes.
    let parted = scene.parted();
    let scene: &Scene = &parted;
    let (draw_ids, wholes) = prep::drawable_nodes(scene);
    if draw_ids.len() > u16::MAX as usize {
        return Err(ErrorInfo::new(
            ErrorCode::InvalidValue,
            format!(
                "{} drawn nodes; the 16-bit object_id pass holds at most {}",
                draw_ids.len(),
                u16::MAX
            ),
        ));
    }
    let mut cameras = Vec::with_capacity(job.cameras.len());
    for c in &job.cameras {
        cameras.push(scene.cameras.get(c).ok_or_else(|| {
            ErrorInfo::new(ErrorCode::UnknownCamera, format!("no camera named '{c}'")).with_id(c)
        })?);
    }

    // Resources: drop stale cache entries once caches grow, upload what is missing, count
    // what is reused.
    gpu.trim(scene);
    let mut counts = CacheCounts::default();
    let mesh_hashes: Vec<&str> = draw_ids
        .iter()
        .filter_map(|id| scene.nodes[id].mesh.as_ref())
        .filter(|m| scene.meshes[*m].moves.is_none())
        .map(|m| scene.meshes[m].hash.as_str())
        .collect();
    gpu.upload_meshes(scene, mesh_hashes, &mut counts)?;
    for id in &draw_ids {
        if let (Some(skin), Some(mesh)) = (
            engine3d_scene::Pose::skin_of(scene, id),
            scene.nodes[id].mesh.as_ref(),
        ) {
            if skin.joints.len() > gpu::PALETTE_JOINTS {
                return Err(ErrorInfo::new(
                    ErrorCode::InvalidValue,
                    format!(
                        "node '{id}': a skin with {} joints; the renderer draws at most {}",
                        skin.joints.len(),
                        gpu::PALETTE_JOINTS
                    ),
                )
                .with_id(id));
            }
            let hash = scene.meshes[mesh].hash.clone();
            gpu.upload_skin(&hash, skin);
        }
    }
    let default_material = Material::default();
    let mut seen_materials = std::collections::HashSet::new();
    for id in &draw_ids {
        let mat = prep::material_of(scene, id, &default_material);
        if seen_materials.insert(mat as *const Material) {
            gpu.material_bind_group(scene, mat, &mut counts)
                .map_err(|e| {
                    ErrorInfo::new(ErrorCode::InvalidValue, format!("node '{id}': {e}")).with_id(id)
                })?;
        }
    }

    // Scene extent at the first frame, to rank point lights by the light they give it.
    let extent = {
        let ids: Vec<&str> = draw_ids.iter().map(String::as_str).collect();
        let first = job.time(0);
        let pose = Pose::evaluate_nodes(scene, Some(first), &ids);
        prep::frame_draw(&scene.posed(Some(first)), &pose, &draw_ids).bounds
    };
    let photo = match &job.hdri {
        None => None,
        Some((h, bytes)) => {
            let key = blake3::hash(format!("{h:?} {}", blake3::hash(bytes)).as_bytes());
            Some(gpu.sky(key, |max| {
                let photo = match h.color {
                    Some(c) => photo::Photo::even(c),
                    None => photo::Photo::read(bytes, h.sun.unwrap_or(true))
                        .map_err(|e| e.with_path("/hdri/path"))?,
                };
                Ok(sky::SkyMap::of_photo(&photo, h, max))
            })?)
        }
    };
    let photo_sun = photo.as_ref().map(|kept| kept.sun);
    let surround = match (&photo_sun, job.preset.as_str()) {
        (Some(sun), _) => prep::Surround::Photo(sun.map(Box::new)),
        (_, "sky") => prep::Surround::Sky,
        _ => prep::Surround::Other,
    };
    // Where the pictures are taken from, first to last.
    let eyes: Vec<DVec3> = {
        let still = cameras.iter().map(|c| c.eye);
        let last = job.moved.len().saturating_sub(1);
        let moved = [0, last / 2, last]
            .into_iter()
            .filter_map(|i| job.moved.get(i));
        let moved = moved.flat_map(|m| job.cameras.iter().filter_map(|id| Some(m.get(id)?.eye)));
        still.chain(moved).map(DVec3::from_array).collect()
    };
    let (mut lights, mut warnings) = prep::lights(scene, &extent, surround.clone(), &eyes);
    // Fires are lamps that are set at every frame.
    let mut fires: Vec<(usize, &engine3d_scene::model::Volume)> = Vec::new();
    for v in scene.volumes.values().filter(|v| v.light && v.burns()) {
        if lights.len() >= gpu::MAX_LIGHTS {
            warnings.push(format!(
                "there are {} lights: the fires do not light the scene",
                lights.len()
            ));
            break;
        }
        fires.push((lights.len(), v));
        lights.push(prep::RenderLight {
            kind: prep::LightKind::Point(DVec3::ZERO),
            color: [1.0; 3],
            intensity: 0.0,
            range: None,
            radius: 0.0,
            shadows: true,
            key_lux: 0.0,
            moon: None,
            link: Default::default(),
            shape: None,
        });
    }
    let lamps: Vec<(usize, DVec3)> = lights
        .iter()
        .enumerate()
        .filter(|(_, l)| l.shadows)
        .filter_map(|(i, l)| Some((i, l.point_pos()?)))
        .collect();
    gpu.reserve_lamp_shadows(lamps.len());
    let suns: Vec<(usize, DVec3)> = lights
        .iter()
        .enumerate()
        .filter(|(_, l)| l.shadows)
        .filter_map(|(i, l)| Some((i, l.sun_dir()?)))
        .collect();
    if !suns.is_empty() {
        gpu.reserve_sun_shadows(suns.len() + gpu::FINE_MAPS);
    }
    let brightest = suns.iter().map(|s| s.0).max_by(|a, b| {
        let of = |i: usize| lights[i].intensity;
        of(*a).total_cmp(&of(*b))
    });
    let own_ground = job.ground_color.map(|c| {
        let [r, g, b] = c.map(|v| v as f32);
        [r, g, b, 1.0]
    });
    // The sky belongs to the strongest sun.
    let kept = match photo {
        Some(kept) => Some(kept),
        None => {
            let sun = prep::strongest_sun(&lights).filter(|_| job.preset == "sky");
            let moon = prep::brightest_moon(&lights);
            match sun {
                Some(sun) => {
                    let of = |l: &prep::RenderLight| (l.sun_dir(), l.color, l.intensity);
                    let of = (of(sun), moon.map(of), job.clouds, own_ground);
                    let key = blake3::hash(format!("{of:?}").as_bytes());
                    let ground = own_ground.unwrap_or(prep::GROUND_COLOR);
                    let ground = Vec3::from_slice(&ground[..3]);
                    Some(gpu.sky(key, |_| {
                        let map = sky::SkyMap::new(sun, moon, ground, job.clouds.as_ref());
                        Ok((map, None))
                    })?)
                }
                None => None,
            }
        }
    };
    if let Some(c) = job.clouds.as_ref().map(sky::closed).filter(|c| *c > 0.0) {
        // Little of the sun comes straight through.
        for l in lights.iter_mut().filter(|l| l.is_sun() || l.moon.is_some()) {
            l.intensity *= 1.0 - 0.97 * c;
            l.key_lux *= 1.0 - 0.97 * c;
        }
    }
    let overcast = job
        .clouds
        .filter(|c| c.shadows && c.kind == CloudKind::Heaps && c.cover > 0.0 && photo_sun.is_none())
        .and_then(|c| {
            let light = prep::strongest_sun(&lights).filter(|_| job.preset == "sky")?;
            let up = |l: &prep::RenderLight| l.sun_dir().map_or(0.0, |d| -d.y);
            let light = Some(light).filter(|l| up(l) > 0.05);
            let light = light.or_else(|| prep::brightest_moon(&lights).filter(|l| up(l) > 0.05))?;
            let i = lights.iter().position(|l| std::ptr::eq(l, light))?;
            // As the scene stands at rest, or the shadows would jump about while things move.
            let ids: Vec<&str> = draw_ids.iter().map(String::as_str).collect();
            let rest = Pose::evaluate_nodes(scene, None, &ids);
            let (middle, reach) = prep::spread(scene, &rest, &ids);
            Some(clouds::Shade::new(&c, i, -light.sun_dir()?, middle, reach))
        });
    let shapes = prep::shapes(scene);
    let lamp_shares: Vec<f32> = shapes
        .iter()
        .flat_map(|s| s.power.iter().copied())
        .collect();
    let lamp_shares = (!shapes.is_empty()).then(|| gpu::numbers(&gpu.device, &lamp_shares));
    let cloud_shares = (overcast.as_ref()).map(|c| gpu::numbers(&gpu.device, &c.share));
    let sky = kept.as_ref().map(|k| &k.map);
    let sky_view = kept.as_ref().map(|k| k.view.clone());
    let ev100 = job.exposure_ev100.unwrap_or_else(|| {
        let Some([all, now]) = &job.brightest else {
            return prep::auto_ev100(&lights, sky.map(|s| prep::dim_sky(s.key)));
        };
        // Lamps go on and off without the picture making up for it. A sun that sinks is made
        // up for in part, and lamps are seen by it at night, as eyes do.
        let level = |s: &Scene, dim: fn(f64) -> f64| {
            let lights = prep::lights(s, &extent, surround.clone(), &eyes).0;
            let sky = match (photo_sun, prep::strongest_sun(&lights)) {
                (Some(_), _) => sky.map(|s| s.key),
                (_, Some(sun)) if job.preset == "sky" => {
                    Some(sky::SkyMap::level_under(sun, prep::brightest_moon(&lights)))
                }
                _ => None,
            };
            prep::auto_ev100(&lights, sky.map(dim))
        };
        let (most, now) = (level(all, |lux| lux), level(now, |lux| lux));
        let night = level(all, prep::dim_sky) - most;
        let lost = (most - now).max(0.0);
        let dimmer = DIMS.1 * (1.0 - (-lost * DIMS.0 / DIMS.1).exp());
        ((now + dimmer + night) * 1000.0).round() / 1000.0
    });
    let usual = prep::auto_ev100(&lights, sky.map(|s| prep::dim_sky(s.key)));
    let exposure = prep::exposure(ev100);
    let around = match (sky, job.preset.as_str()) {
        (Some(sky), _) => sky::Around::Sky(sky),
        (_, "none") => sky::Around::None,
        (_, "flat") => sky::Around::Flat,
        _ => sky::Around::Studio,
    };
    if matches!(around, sky::Around::None) && !job.reflections && job.samples.is_none() {
        let shiny = draw_ids.iter().find(|id| {
            let of = |m: &String| scene.materials.get(m);
            let node = &scene.nodes[*id];
            let mut worn = node.material.iter().chain(node.materials.values());
            worn.any(|m| of(m).is_some_and(|m| m.metallic > 0.8 && m.roughness < 0.45))
        });
        if let Some(id) = shiny {
            warnings.push(format!(
                "'{id}' is shiny metal and with preset \"none\" mirrors nothing, so it looks black: \
                 reflections: true, quality \"final\" or another preset gives it something to mirror"
            ));
        }
    }
    let air = haze::Air::new(job.haze.as_ref());
    let ground_color = match around.photo() {
        Some(p) => p.ground.extend(1.0).to_array(),
        None => own_ground.unwrap_or(prep::GROUND_COLOR),
    };
    // The sky comes in cd/m2.
    let env = match around {
        sky::Around::Sky(_) => exposure,
        _ => prep::env_scale(&lights, exposure),
    };
    // Nothing named: the sky shows.
    let background = job.background.or(sky.is_none().then_some(BACKGROUND));
    let measured = job.tonemap == engine3d_runtime::Tonemap::Wide;
    let background = background.map(|b| if measured { [1.0; 3] } else { b });

    let (nc, nf) = (cameras.len(), job.frames.len());
    let total = nc * nf;
    let slots = slots.min(total).max(1);
    // `quality: "high"` renders at twice the size and box-filters down after readback.
    // Lines and strokes need it too.
    let ss = if (job.high_quality || job.drawn.is_some())
        && w * 2 <= gpu.max_dim
        && h * 2 <= gpu.max_dim
    {
        2
    } else {
        1
    };
    // Names of everything, for the masks of film programs.
    let called = (job.passes.iter().any(|p| p == "exr")).then(|| exr::names(scene, &draw_ids));
    let called = called.as_deref();
    let layers = job
        .passes
        .iter()
        .any(|p| output::LAYERS.contains(&p.as_str()));
    let targets: Vec<Targets> = (0..slots)
        .map(|_| Targets::new(&gpu.device, w * ss, h * ss, gpu.samples, layers))
        .collect();
    let mut stats = RenderStats {
        adapter: gpu.adapter.name.clone(),
        views: total,
        mesh_uploads: counts.mesh_uploads,
        mesh_cache_hits: counts.mesh_hits,
        texture_uploads: counts.texture_uploads,
        texture_cache_hits: counts.texture_hits,
        exposure_ev100: ev100,
        slots,
        instances: draw_ids.len(),
        ..Default::default()
    };
    if job.only_exposure {
        return Ok(RenderOutput {
            stats,
            ..RenderOutput::default()
        });
    }
    let aspect = w as f64 / h as f64;
    let bands = match job.drawn {
        Some(d) if d.style == DrawnStyle::Cartoon => d.bands,
        _ => 0,
    };
    let strands = Arc::new(if job.drawn.is_some() {
        let mut bodies: Vec<&String> = Vec::new();
        let mut one = |id| {
            let node = &scene.nodes[id];
            let mesh = node.mesh.as_ref().and_then(|m| scene.meshes.get(m));
            let tag = mesh.and_then(|m| m.mesh.faces.first()?.tag.as_deref());
            let body = node.parent.as_ref().unwrap_or(id);
            let known = bodies.iter().position(|b| *b == body);
            let body = known.unwrap_or_else(|| {
                bodies.push(body);
                bodies.len() - 1
            });
            (matches!(tag, Some("hair" | "fur")), body + 1)
        };
        std::iter::once((false, 0))
            .chain(draw_ids.iter().map(&mut one))
            .collect()
    } else {
        Vec::new()
    });
    let drawn = job.drawn.map(|d| drawn::Params {
        style: d.style,
        width: d.lines as f32 * ss as f32,
        color: d.line_color.map(|c| output::srgb_level(c as f32)),
        stroke: ((h as f32 / 110.0).max(3.0) * ss as f32).round(),
        tan_v: 0.0,
        lean: [0.0; 2],
        flat: false,
        strands,
    });
    let mut results: Vec<Option<Result<Vec<RenderedImage>, String>>> =
        (0..total).map(|_| None).collect();

    let gpu = &*gpu;
    let mut too_big = false;
    let mut behind = false;
    let outcome: Result<(), ErrorInfo> = std::thread::scope(|scope| {
        let (job_tx, job_rx) = mpsc::channel::<EncodeJob>();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let (res_tx, res_rx) = mpsc::channel();
        let workers = std::thread::available_parallelism()
            .map_or(2, |n| n.get())
            .clamp(1, 4);
        for _ in 0..workers {
            let job_rx = Arc::clone(&job_rx);
            let res_tx = res_tx.clone();
            let passes = &job.passes;
            let names = &job.cameras;
            let frames = &job.frames;
            let wholes = &wholes;
            scope.spawn(move || loop {
                let next = job_rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                let Ok(EncodeJob {
                    index,
                    mut readback,
                    ao,
                    drawn,
                    halo,
                    veil,
                    sun,
                    blur,
                    back,
                    traced,
                    mut objects,
                }) = next
                else {
                    break;
                };
                if let Some(params) = &ao {
                    ao::apply(&mut readback, params);
                }
                // What glows is known for each material of a node.
                let mut parts = Vec::new();
                if wholes.len() > objects.len() {
                    parts = readback.ids.clone();
                    for id in &mut readback.ids {
                        *id = (*id as usize)
                            .checked_sub(1)
                            .and_then(|i| wholes.get(i).copied())
                            .unwrap_or(*id);
                    }
                }
                if let Some(params) = &drawn {
                    drawn::apply(&mut readback, params);
                }
                // The floor's negative depths only feed the two above.
                for d in &mut readback.depth {
                    if *d < 0.0 {
                        *d = 0.0;
                    }
                }
                // Emission per output pixel, before downsampling merges object IDs.
                let flames = veil.0.as_deref().filter(|_| veil.1);
                let light = traced.as_ref().map(denoise::clean);
                let measured = called.and(traced.as_ref()).zip(light.clone());
                // With glare what mirrors a lamp has rays too.
                let soft = traced.as_ref().is_some_and(|t| t.soft) && halo.is_some()
                    || traced.is_some() && job.glare.is_some();
                let spread = (light.as_ref().filter(|_| soft))
                    .and_then(|l| glow::spread(l, (readback.w / ss) as usize, job.tonemap));
                let glows = halo.clone().filter(|_| traced.is_none());
                let halo = halo.filter(|_| !soft);
                let halo = (halo.is_some() || flames.is_some())
                    .then(|| {
                        let halo = halo.as_deref().map_or(&[][..], |h| h);
                        if !parts.is_empty() {
                            std::mem::swap(&mut parts, &mut readback.ids);
                        }
                        let source = glow::source(&readback, ss, halo, flames, job.tonemap);
                        if !parts.is_empty() {
                            std::mem::swap(&mut parts, &mut readback.ids);
                        }
                        source
                    })
                    .flatten();
                let mut readback = readback.downsample(ss);
                if let Some(light) = &light {
                    readback.repaint(light, job.tonemap, veil.0.as_deref());
                }
                let bright = glow::together(halo, spread);
                if let Some(source) = bright.as_ref().filter(|_| job.glow) {
                    glow::apply(&mut readback, source);
                }
                // The halo too: what is out of focus has a wide one.
                if blur.0.is_some() || blur.1.is_some() {
                    let glows = glows.as_deref().map_or(&[][..], |g| g);
                    blur::apply(&mut readback, blur.0, blur.1.as_ref(), job.tonemap, glows);
                }
                if let Some(look) = &job.glare {
                    let shape = job.focus.as_ref().map(blur::Shape::of).unwrap_or_default();
                    let depth = readback.depth.clone();
                    let dim = |i: usize| {
                        let r = blur.0.map_or(0.0, |l| l.radius(f64::from(depth[i])));
                        1.0 / (1.0 + (r as f32 / 0.004).powi(2))
                    };
                    glare::apply(
                        &mut readback,
                        bright.as_ref(),
                        sun.as_ref(),
                        look,
                        shape,
                        dim,
                    );
                }
                for d in readback
                    .depth
                    .iter_mut()
                    .filter(|d| back > 0.0 && **d > 0.0)
                {
                    *d = (*d - back).max(1e-3);
                }
                readback.count_pixels(&mut objects);
                let film = called.zip(measured).map(|(names, (picture, light))| {
                    let light = exr::light(picture, &light, veil.0.as_deref(), &readback.depth);
                    exr::file(
                        picture,
                        &light,
                        f64::from(back),
                        names,
                        (job.transparent, ev100),
                    )
                });
                let (ci, fi) = (index / nf, index % nf);
                if let Some(g) = &job.grade {
                    // Slow motion has several pictures of one frame.
                    let moment = (job.time(fi) * 960.0) as i64;
                    grade::apply(&mut readback, g, job.tonemap, moment);
                }
                let images = passes
                    .iter()
                    .enumerate()
                    .map(|(pi, pass)| {
                        Ok(RenderedImage {
                            camera: names[ci].clone(),
                            frame: frames[fi],
                            pass: pass.clone(),
                            png: match &film {
                                Some(film) if pass == "exr" => film.clone(),
                                _ => readback.encode(pass)?,
                            },
                            // Object info once per view, on its first image.
                            objects: if pi == 0 {
                                std::mem::take(&mut objects)
                            } else {
                                Vec::new()
                            },
                        })
                    })
                    .collect::<Result<Vec<_>, String>>();
                let _ = res_tx.send((index, images));
            });
        }
        drop(res_tx);

        let finish = |p: Pending, t: &Targets| -> Result<(), ErrorInfo> {
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: p.submission,
                    timeout: None,
                })
                .map_err(|e| gpu_err(format!("GPU wait failed: {e}")))?;
            p.mapped
                .recv()
                .map_err(|_| gpu_err("GPU readback was dropped"))?
                .map_err(|e| gpu_err(format!("GPU readback failed: {e}")))?;
            let readback = t.take().map_err(gpu_err)?;
            let _ = job_tx.send(EncodeJob {
                index: p.index,
                readback,
                ao: p.ao,
                drawn: p.drawn,
                halo: p.halo,
                veil: p.veil,
                sun: p.sun,
                blur: p.blur,
                back: p.back,
                traced: p.traced,
                objects: p.objects,
            });
            Ok(())
        };

        let mut pending: Vec<Option<Pending>> = (0..slots).map(|_| None).collect();
        let mut next_slot = 0;
        let too_big = &mut too_big;
        let behind = &mut behind;
        let mut run = || -> Result<(), ErrorInfo> {
            let mut passing: Vec<String> = Vec::new();
            let mut passing_materials = gpu::Passing::default();
            for (fi, &frame) in job.frames.iter().enumerate() {
                if let Some(t) = &job.progress {
                    t.next();
                }
                let time = job.time(fi);
                let moved = job.moved.get(fi);
                let cameras: Vec<&engine3d_scene::Camera> = cameras
                    .iter()
                    .zip(&job.cameras)
                    .map(|(still, id)| moved.and_then(|m| m.get(id)).unwrap_or(still))
                    .collect();
                // Moving meshes as they are now; the shapes of the last frame are let go.
                let posed = scene.posed(Some(time));
                if let std::borrow::Cow::Owned(now) = &posed {
                    let moving = draw_ids.iter().filter_map(|id| now.nodes[id].mesh.as_ref());
                    let changes =
                        |m: &&String| scene.meshes.get(*m).is_none_or(|a| a.moves.is_some());
                    let moving = moving.filter(changes);
                    let shapes: Vec<String> = moving.map(|m| now.meshes[m].hash.clone()).collect();
                    let old: Vec<_> = passing.iter().filter(|h| !shapes.contains(h)).collect();
                    gpu.meshes.borrow_mut().retain(|h, _| !old.contains(&h));
                    gpu.skin_buffers
                        .borrow_mut()
                        .retain(|k, _| !old.iter().any(|h| k.starts_with(h.as_str())));
                    let wanted = shapes.iter().map(String::as_str);
                    gpu.upload_meshes(now, wanted, &mut CacheCounts::default())?;
                    passing = shapes;
                    for id in &draw_ids {
                        let mesh = now.nodes[id].mesh.as_ref();
                        let own = mesh.filter(|m| !scene.meshes.contains_key(*m));
                        if let (Some(m), Some(skin)) = (own, Pose::skin_of(now, id)) {
                            gpu.upload_skin(&now.meshes[m].hash, skin);
                        }
                    }
                }
                // The same for pictures that move or are followed by others.
                if matches!(posed, std::borrow::Cow::Owned(_)) || !passing_materials.0.is_empty() {
                    gpu.pass_materials(&posed, &draw_ids, &mut passing_materials)?;
                }
                let whole = scene;
                let scene: &Scene = &posed;
                let mut ids: Vec<&str> = draw_ids.iter().map(String::as_str).collect();
                ids.extend(job.focus.iter().filter_map(|f| f.node.as_deref()));
                let pose = Pose::evaluate_nodes(scene, Some(time), &ids);
                let mut draw = prep::frame_draw(scene, &pose, &draw_ids);
                let mut medium = volume::Medium::new(scene.volumes.values().map(|v| &**v), frame);
                let (mut lights, mut lamps) = (lights.clone(), lamps.clone());
                for (i, v) in &fires {
                    let Some(fire) = volume::Medium::fire(v, frame) else {
                        continue;
                    };
                    let light = &mut lights[*i];
                    light.kind = prep::LightKind::Point(fire.at);
                    light.color = fire.color;
                    light.intensity = fire.power / exposure;
                    light.radius = fire.radius;
                    let far = draw.bounds.center().distance_squared(fire.at);
                    let far = if draw.bounds.is_empty() { 1.0 } else { far };
                    light.key_lux = light.intensity / far.max(fire.radius.powi(2)).max(1e-6);
                    if let Some(lamp) = lamps.iter_mut().find(|l| l.0 == *i) {
                        lamp.1 = fire.at;
                    }
                }
                stats.draw_calls = draw.batches.len() + draw.skinned.len();
                // The floor goes last in the instance buffer. The ID pass draws it as id 0
                // with negative depth, for ambient occlusion only.
                let level = prep::ground_height(&draw.bounds, &cameras);
                let ground = (job.ground && !draw.bounds.is_empty()).then(|| {
                    let floor = prep::ground_instance(scene, &draw.bounds, level, ground_color);
                    draw.instances.push(floor);
                    draw.instances.len() as u32 - 1
                });
                // Cameras without perspective stand back far enough.
                let floor = ground.map(|_| level);
                let back: Vec<f64> = cameras
                    .iter()
                    .map(|c| step_back(c, &draw.bounds, floor))
                    .collect();
                let stepped: Vec<_> = cameras
                    .iter()
                    .zip(&back)
                    .map(|(c, by)| stand_back(&see_all(c, &draw.bounds), *by))
                    .collect();
                let cameras: Vec<&engine3d_scene::Camera> = stepped.iter().collect();
                // Glass, and with `reflections` metal and glossy objects, are traced.
                let shiny = prep::mark_shiny(&mut draw, job.reflections);
                let glass = draw.instances.iter().any(|i| i.is_clear());
                stats.traced_objects = stats.traced_objects.max(shiny.len());
                let glow = Arc::new(prep::glow(&draw));
                let blurs = job.focus.is_some() || job.motion_blur > 0.0;
                let halo = (job.glow || job.glare.is_some() || blurs)
                    .then(|| prep::halo(&draw))
                    .flatten()
                    .map(Arc::new);
                // What each sun's shadow map covers, and all of them together.
                let sun_fits: Vec<_> = suns
                    .iter()
                    .map(|(_, dir)| match ground {
                        Some(_) => prep::with_ground_shadow(&draw.bounds, *dir, level),
                        None => draw.bounds,
                    })
                    .collect();
                let shadow_fit = sun_fits.iter().fold(draw.bounds, |a, b| a.union(b));
                let instances = (!draw.instances.is_empty()).then(|| {
                    gpu.device
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("instances"),
                            contents: bytemuck::cast_slice(&draw.instances),
                            usage: wgpu::BufferUsages::VERTEX,
                        })
                });
                let palettes = Palettes::new(gpu, &draw);
                let sun_maps: Vec<prep::SunMap> = (suns.iter().zip(&sun_fits))
                    .map(|(&(light, dir), fit)| {
                        let (matrix, texel) = prep::shadow_matrix(dir, fit);
                        prep::SunMap {
                            light,
                            dir,
                            matrix,
                            texel,
                            fine: false,
                        }
                    })
                    .collect();
                let r = ((draw.bounds.max - draw.bounds.min).length() * 0.5).max(1e-3);
                // Everything traced: bounced light, reflections and glass.
                let paths = job.samples.filter(|_| job.drawn.is_none());
                let traced = job.bounce || !shiny.is_empty() || medium.is_some() || paths.is_some();
                let world = if traced && !draw.bounds.is_empty() {
                    let detail = match paths {
                        Some(_) => Detail::All,
                        None if shiny.is_empty() => Detail::Light,
                        None => Detail::Mirrors,
                    };
                    let most = match paths {
                        Some(_) => gi::MOST_TRIANGLES,
                        None if job.bounce => gi::MAX_BOUNCED,
                        None => gi::MAX_TRIANGLES,
                    };
                    let eyes: Vec<_> = cameras
                        .iter()
                        .map(|cam| thin::Eye {
                            clip: cam.projection(aspect) * cam.view(),
                            pixels: f64::from(h),
                        })
                        .collect();
                    let mut tree = gpu.tree.lock().unwrap_or_else(|e| e.into_inner());
                    let mut world = |detail| {
                        let sources = gi_sources(gpu, scene, &draw_ids, &draw, detail, &eyes);
                        gi::Scene::new(sources, r as f32, most, &mut tree)
                    };
                    let world = {
                        let full = world(detail);
                        // Better with less hair than not at all.
                        match full {
                            None if detail == Detail::All => world(Detail::Mirrors),
                            full => full,
                        }
                    };
                    *too_big |= world.is_none();
                    world
                } else {
                    None
                };
                // Traced as a whole, a picture only needs the sky from the one drawn here, and what
                // is where. Halos are made from its colours, cut-outs have the finer edge.
                let bare = paths.is_some() && world.is_some() && halo.is_none() && !job.transparent;
                let casters = instances.as_ref().filter(|_| !bare);
                let sun_shadows = match casters {
                    Some(inst) => {
                        sun_shadow_pass(gpu, &sun_maps, &draw, inst, palettes.as_ref(), &mut stats)
                    }
                    None => Vec::new(),
                };
                // Lamp shadow maps cover the scene and the floor near it.
                // The traced light has the shadows of area lights in it.
                let traced_panels = job.bounce && world.is_some();
                let mapped: Vec<_> = lamps
                    .iter()
                    .copied()
                    .filter(|(i, _)| !(traced_panels && lights[*i].is_area()))
                    .map(|(i, at)| {
                        let own = if lights[i].is_area() {
                            0.0
                        } else {
                            prep::bulb_around(scene, &pose, &draw_ids, &draw, at)
                        };
                        (i, at, own)
                    })
                    .collect();
                let mut near = vec![1e-3; lights.len()];
                let planes = lamp_planes(&mapped, &shadow_fit);
                for (lamp, plane) in mapped.iter().zip(&planes) {
                    near[lamp.0] = plane.0 as f32;
                }
                let lamp_shadows = match casters {
                    Some(inst) => lamp_shadow_pass(
                        gpu,
                        &mapped,
                        &planes,
                        &draw,
                        inst,
                        palettes.as_ref(),
                        &mut stats,
                    ),
                    None => Vec::new(),
                };
                let panels: Vec<_> = lights
                    .iter()
                    .map(|l| area::Panel::new(l, exposure))
                    .collect();
                let lighting = gi::Lighting {
                    lights: &lights,
                    exposure,
                    env: env as f32,
                    air,
                    around,
                    near: &near,
                    panels: &panels,
                    shapes: &shapes,
                    clouds: overcast.as_ref(),
                };
                if let Some(m) = &mut medium {
                    m.light(&lighting, world.as_ref());
                }
                let medium = medium;
                let burning: Vec<usize> = fires.iter().map(|f| f.0).collect();
                let heavens = heavens::Heavens::new(&lights, &around, exposure);
                let (traced, near_light) = match &world {
                    Some(world) if paths.is_some() => {
                        // What is seen gets its light from paths; they end in what is known here.
                        let size = [w, h].map(|n| (n / 4).max(64));
                        let views: Vec<_> = cameras
                            .iter()
                            .map(|cam| {
                                let vp = cam.projection(aspect) * cam.view();
                                world.view(vp, size, around, Some(0), true)
                            })
                            .collect();
                        (Vec::new(), world.around(&views, &lighting))
                    }
                    Some(world) if job.bounce || glass => {
                        let clips: Vec<glam::DMat4> = cameras
                            .iter()
                            .map(|cam| cam.projection(aspect) * cam.view())
                            .collect();
                        let views = |with: Option<u32>| -> Vec<gi::View> {
                            let one = |c: &glam::DMat4| world.view(*c, [w, h], around, with, false);
                            clips.iter().map(one).collect()
                        };
                        let (images, near_light) = if job.bounce {
                            let mut held = job.past.as_ref().map(|p| p.lock());
                            let mut memory = Memory::default();
                            let memory = match held.as_mut() {
                                Some(m) => m
                                    .get_or_insert_with(|| Box::new(Memory::default()))
                                    .downcast_mut::<Memory>()
                                    .expect("only this renderer keeps something there"),
                                None => &mut memory,
                            };
                            memory.forget(&job.cameras, time);
                            // The first picture of a clip has nothing to go by: more rays for it.
                            let fresh = job.past.is_some() && memory.pictures == 0;
                            let everywhere = !shiny.is_empty();
                            let mut out = None;
                            for _ in 0..if fresh { FIRST_GOES } else { 1 } {
                                let views = views(Some(memory.pictures));
                                let old: Vec<_> =
                                    (job.cameras.iter()).map(|c| memory.views.get(c)).collect();
                                let (images, near, found) =
                                    world.solve(&views, &lighting, everywhere, &old);
                                if job.past.is_some() {
                                    let all = job.cameras.iter().zip(views).zip(&clips).zip(found);
                                    for (((name, view), clip), found) in all {
                                        let one = gi::Held::new(
                                            view,
                                            *clip,
                                            found,
                                            exposure as f32,
                                            time,
                                        );
                                        memory.views.insert(name.clone(), one);
                                    }
                                    memory.pictures += 1;
                                }
                                out = Some((images, near));
                            }
                            out.expect("at least one go")
                        } else {
                            (
                                world.glass_shadows(&views(None), &lighting),
                                gi::Around::default(),
                            )
                        };
                        let images = images
                            .iter()
                            .map(|i| gpu::GiTextures::new(&gpu.device, &gpu.queue, i))
                            .collect();
                        (images, near_light)
                    }
                    _ => (Vec::new(), gi::Around::default()),
                };
                // Where everything is when the shutter opens and when it closes.
                let shutter = (job.motion_blur > 0.0).then(|| {
                    [-0.5, 0.5].map(|end| {
                        let at = time + end * job.motion_blur;
                        let scene = whole.posed(Some(at));
                        let pose = Pose::evaluate_nodes(&scene, Some(at), &ids);
                        let views = engine3d_scene::constrain::solve_views(&scene, &pose);
                        (scene, pose, views.unwrap_or_default().cameras)
                    })
                });
                let focus = job
                    .focus
                    .as_ref()
                    .map(|f| focus_point(f, scene, &pose, &draw_ids));
                for (ci, cam) in cameras.iter().enumerate() {
                    let slot = next_slot;
                    next_slot = (next_slot + 1) % slots;
                    if let Some(p) = pending[slot].take() {
                        finish(p, &targets[slot])?;
                    }
                    let t = &targets[slot];
                    let view = cam.view();
                    let gi = traced.get(ci);
                    let view_proj = cam.projection(aspect) * view;
                    let wanted = !shiny.is_empty() || paths.is_some();
                    let tracer = world.as_ref().filter(|_| wanted).map(|world| {
                        let eye = viewer(cam).as_vec4();
                        let lens = cam.projection(aspect);
                        // Many paths share a pixel: each sees finer things than it would alone.
                        let share = if paths.is_some() {
                            0.25
                        } else {
                            1.0 / f64::from(ss)
                        };
                        let wide = (2.0 / (lens.y_axis.y * f64::from(h)) * share) as f32;
                        let pixel = if lens.w_axis.w == 1.0 {
                            (0.0, wide)
                        } else {
                            (wide, 0.0)
                        };
                        shine::Tracer::new(
                            world,
                            &lighting,
                            &near_light,
                            job.tonemap,
                            (background, job.transparent),
                            (eye, pixel),
                            shine::Beyond {
                                smoke: medium.as_ref(),
                                heavens,
                                burning: &burning,
                            },
                        )
                    });
                    let shine = tracer.as_ref().filter(|_| paths.is_none()).and_then(|t| {
                        let samples = if ss == 1 { 4 } else { 1 };
                        t.image(view_proj, [w * ss, h * ss], &shiny, samples)
                    });
                    let seen = medium.as_ref().and_then(|m| {
                        let seen = m.view(view, cam.projection(aspect), [w, h])?;
                        let shade = world.as_ref().map(|world| {
                            let camera = (view, cam.projection(aspect));
                            m.shades(camera, [w, h], &lighting, world, &burning)
                        });
                        let data = seen.with_shade(shade.as_ref());
                        let size = seen.size.map(|n| n as u32);
                        let veil = gpu::veil(&gpu.device, &gpu.queue, size, &data);
                        Some((Arc::new(seen), veil))
                    });
                    let mut sun_shadows = sun_shadows.clone();
                    let main = sun_maps.iter().find(|m| Some(m.light) == brightest);
                    if let (Some(main), Some(inst)) = (main, casters) {
                        let fine = prep::fine_maps(cam, aspect, main, &shadow_fit);
                        if !fine.is_empty() {
                            let maps = [&sun_maps[..], &fine].concat();
                            let palettes = palettes.as_ref();
                            sun_shadows =
                                sun_shadow_pass(gpu, &maps, &draw, inst, palettes, &mut stats);
                        }
                    }
                    let mut uniform = prep::frame_uniform(&ViewSetup {
                        view_proj,
                        view,
                        eye: viewer(cam),
                        lights: &lights,
                        exposure,
                        env,
                        around,
                        sun_shadows: &sun_shadows,
                        soft_shadows: job.high_quality,
                        tonemap: job.tonemap,
                        shine_at: shine.as_ref().map(|s| s.at),
                        lamp_shadows: &lamp_shadows,
                        air,
                        heavens,
                        burning: &burning,
                        gi_texel: gi.map_or(0, |_| gi::TEXEL * ss),
                        traced_panels,
                        background,
                        bare_floor: job.transparent,
                        bands,
                    });
                    if let Some(c) = &overcast {
                        uniform.clouds = c.uniform();
                    }
                    if let Some((s, _)) = &seen {
                        let pixel = |n: u32| 1.0 / (n * ss) as f32;
                        uniform.volume = [s.near, s.far, pixel(w), pixel(h)];
                    }
                    let shine =
                        shine.map(|s| gpu::float_image(&gpu.device, &gpu.queue, s.size, &s.data));
                    let frame_bg = gpu.frame_bind_group(
                        &uniform,
                        !sun_shadows.is_empty(),
                        !lamp_shadows.is_empty(),
                        gi,
                        shine.as_ref(),
                        sky_view.as_ref(),
                        seen.as_ref().map(|s| &s.1),
                        cloud_shares.as_ref(),
                        lamp_shares.as_ref(),
                    );
                    let mut enc = gpu
                        .device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                    draw_view(
                        gpu,
                        &mut enc,
                        t,
                        &frame_bg,
                        &draw,
                        instances.as_ref(),
                        palettes.as_ref(),
                        ground,
                        background,
                        medium.is_some(),
                        bare,
                        &thin::Eye {
                            clip: view_proj,
                            pixels: f64::from(h * ss),
                        },
                    );
                    t.copy_out(&mut enc);
                    let submission = gpu.queue.submit([enc.finish()]);
                    let mapped = t.start_map();
                    let mut objects =
                        output::projected_objects(scene, &pose, &draw_ids, view_proj, w, h);
                    if let Some(t) = tracer.as_ref().filter(|_| glass) {
                        let seen = t.behind_glass(view_proj, [w, h], &shiny, objects.len());
                        for (o, n) in objects.iter_mut().zip(seen) {
                            o.pixels_through_glass = n;
                        }
                    }
                    let nodes = draw_ids.len() - prep::parts_among(&draw_ids);
                    for (i, o) in objects.split_off(nodes).into_iter().enumerate() {
                        objects[wholes[nodes + i] as usize - 1].pixels_through_glass +=
                            o.pixels_through_glass;
                    }
                    let ao = (job.ao && !bare && !draw.bounds.is_empty()).then(|| ao::AoParams {
                        tan_v: half(cam) as f32,
                        lean: lean(cam, aspect),
                        flat: cam.ortho_height.is_some(),
                        aspect: aspect as f32,
                        radius: ao::radius_for((draw.bounds.max - draw.bounds.min).length() * 0.5),
                        glow: glow.clone(),
                        veil: seen.as_ref().map(|s| s.0.clone()),
                    });
                    let lens = job.focus.as_ref().map(|f| {
                        let eye = DVec3::from_array(cam.eye);
                        let ahead = match cam.upright {
                            true => cam.ahead(),
                            false => (DVec3::from_array(cam.target) - eye).normalize_or_zero(),
                        };
                        let aim = focus.flatten().unwrap_or(DVec3::from_array(cam.target));
                        let far = f.distance.map(|d| d + back[ci]);
                        let far = far.unwrap_or((aim - eye).dot(ahead));
                        *behind |= far < cam.near;
                        let focus = far.max(cam.near);
                        let f_stop = f.f_stop.unwrap_or(2.8);
                        let shape = blur::Shape::of(f);
                        match cam.ortho_height {
                            None => blur::Lens {
                                tan_v: half(cam),
                                focus,
                                shift: 0.0,
                                f_stop,
                                shape,
                            },
                            Some(high) => {
                                let tan_v = 20f64.to_radians().tan();
                                let from = high * 0.5 / tan_v;
                                blur::Lens {
                                    tan_v,
                                    focus: from,
                                    shift: from - focus,
                                    f_stop,
                                    shape,
                                }
                            }
                        }
                    });
                    let whole_picture = tracer.as_ref().zip(paths).map(|(t, samples)| {
                        let smoke = medium.as_ref().map(|m| (m, &burning[..]));
                        let open = lens.map(|l| {
                            let (radius, focus) = l.opening();
                            shine::paths::Lens {
                                radius: radius as f32,
                                focus: focus as f32,
                                shape: l.shape,
                            }
                        });
                        let mut extra = shine::paths::Extra::new(
                            t,
                            smoke,
                            u64::from(w * h) * u64::from(samples),
                        );
                        extra.count = called.is_some();
                        extra.tell = job.tell;
                        if let Some(b) = &job.baked {
                            b.keep(engine3d_scene::lit::Found {
                                light: t.sent(&extra, &b.spots, b.samples),
                                views: t.views(&extra, &b.spots, b.views),
                                exposure: exposure as f32,
                            });
                        }
                        let eye = (view, cam.projection(aspect));
                        t.picture(&extra, eye, [w, h], open, samples)
                    });
                    stats.traced_paths += whole_picture.as_ref().map_or(0, |p| p.samples as usize);
                    // Its lens is a real one.
                    let lens = lens.filter(|_| whole_picture.is_none());
                    let moves = shutter.as_ref().and_then(|ends| {
                        let [a, b] = ends;
                        let vp = |views: &std::collections::BTreeMap<
                            String,
                            engine3d_scene::model::Camera,
                        >| {
                            match views.get(&job.cameras[ci]) {
                                Some(c) => seen_by(&stand_back(c, back[ci]), aspect),
                                None => seen_by(cam, aspect),
                            }
                        };
                        let moment = |e| {
                            let (scene, pose): (&Scene, &Pose) = e;
                            blur::Moment { scene, pose }
                        };
                        // A liquid is another mesh at every frame: it cannot be followed.
                        let liquid = |id: &String| {
                            let mesh = whole.nodes[id].mesh.as_ref();
                            mesh.and_then(|m| whole.meshes.get(m)?.moves.as_ref())
                                .is_some_and(|m| !m.skins.is_empty())
                        };
                        let ids: Vec<(u32, &str)> = (1..)
                            .zip(&draw_ids)
                            .filter(|(_, id)| !liquid(id))
                            .map(|(n, id)| (n, id.as_str()))
                            .collect();
                        blur::Moves::new(
                            &moment((scene, &pose)),
                            [&moment((&a.0, &a.1)), &moment((&b.0, &b.1))],
                            &ids,
                            [seen_by(cam, aspect), vp(&a.2), vp(&b.2)],
                            [w, h],
                        )
                    });
                    pending[slot] = Some(Pending {
                        index: ci * nf + fi,
                        ao,
                        drawn: drawn.as_ref().map(|d| drawn::Params {
                            tan_v: half(cam) as f32,
                            lean: lean(cam, aspect),
                            flat: cam.ortho_height.is_some(),
                            ..d.clone()
                        }),
                        halo: halo.clone(),
                        veil: (seen.map(|s| s.0), job.glow || job.glare.is_some()),
                        sun: (job.glare.as_ref()).and(heavens.sun).and_then(|s| {
                            glare::Sun::new((view, cam.projection(aspect)), s, 0.0047)
                        }),
                        blur: (lens, moves),
                        back: back[ci] as f32,
                        traced: whole_picture,
                        submission,
                        mapped,
                        objects,
                    });
                }
            }
            // Drain in submission order.
            for k in 0..slots {
                let slot = (next_slot + k) % slots;
                if let Some(p) = pending[slot].take() {
                    finish(p, &targets[slot])?;
                }
            }
            Ok(())
        };
        let r = run();
        drop(job_tx);
        for (index, images) in res_rx {
            results[index] = Some(images);
        }
        r
    });
    outcome?;

    let mut images = Vec::with_capacity(total * job.passes.len());
    for r in results {
        let view_images = r
            .ok_or_else(|| ErrorInfo::new(ErrorCode::Internal, "a view produced no images"))?
            .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e))?;
        images.extend(view_images);
    }
    stats.images = images.len();
    stats.ms = (start.elapsed().as_secs_f64() * 1e6).round() / 1e3;
    let own = job.exposed.is_some() && job.exposed == job.frames.first().copied();
    if own && ev100 > usual + 3.0 && images.first().is_some_and(|i| black(&i.png, background)) {
        warnings.push(format!(
            "the picture is almost black: exposure_ev100 {ev100:.1} is for light far brighter than this; \
             leave it out, or try about {usual:.1}"
        ));
    }
    if behind {
        warnings.push("the focus is behind the camera or closer than its near plane, so everything is blurred".to_owned());
    }
    if too_big {
        let (most, more) = match (job.samples, job.bounce) {
            (Some(_), _) => (gi::MOST_TRIANGLES, ""),
            (_, true) => (gi::MAX_BOUNCED, ""),
            _ => (
                gi::MAX_TRIANGLES,
                " (with bounce: true up to 8 million, slower)",
            ),
        };
        warnings.push(format!(
            "no bounced light, traced reflections or real glass: the scene has more than {} million triangles{more}",
            most / 1_000_000
        ));
    }
    Ok(RenderOutput {
        images,
        stats,
        warnings,
    })
}

/// Whether hardly anything can be made out in a picture.
fn black(png: &[u8], background: Option<[f64; 3]>) -> bool {
    let Ok((_, _, rgba)) = textures::decode_png(png) else {
        return false;
    };
    // The colour behind everything is there at any exposure.
    let behind = background.map(|b| {
        b.map(|c| {
            let c = c.clamp(0.0, 1.0);
            let c = if c <= 0.003_130_8 {
                12.92 * c
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            (c * 255.0).round() as i32
        })
    });
    let plain = |p: &[u8]| {
        behind.is_some_and(|b| b.iter().zip(p).all(|(b, p)| (b - i32::from(*p)).abs() <= 2))
    };
    let seen = rgba
        .chunks_exact(4)
        .filter(|p| p[0].max(p[1]).max(p[2]) > 50 && !plain(p));
    seen.count() * 4 < rgba.len() / 100
}

/// Triangles of one head of hair or lawn that light is traced through.
const MAX_TRACED_HAIR: usize = 250_000;
/// Larger meshes, hair among them, get their light from coarse cells in mirrors and behind glass.
const MAX_FINE: usize = 100_000;
/// Triangles of everything light is traced through, if leaves can be left out for that.
const MAX_TRACED_WOOD: usize = 1_500_000;

/// How much of each colour glass takes away per metre, as the exponent of e.
fn absorbs(attenuation: Option<([f64; 3], f64)>) -> Option<glam::Vec3> {
    let (color, distance) = attenuation?;
    Some(glam::DVec3::from_array(color.map(|c| -c.max(1e-4).ln() / distance)).as_vec3())
}

/// How much of what is drawn matters for tracing.
#[derive(Clone, Copy, PartialEq)]
enum Detail {
    /// Only the light it passes on.
    Light,
    /// Mirrors show it: with full textures.
    Mirrors,
    /// The camera sees it: every hair, and every leaf that is not smaller than a pixel.
    All,
}

/// Goes at the light of a clip's first picture; each later one adds its own.
const FIRST_GOES: usize = 4;

/// Frames between two pictures at most for one to go by the other.
const NEXT: f64 = 4.0;

/// Bounced light of the last picture of a clip, for each camera.
#[derive(Default)]
struct Memory {
    views: BTreeMap<String, gi::Held>,
    /// How many there were: each gets other rays.
    pictures: u32,
}

impl Memory {
    /// What is too long ago says nothing about the picture at `time`.
    fn forget(&mut self, cameras: &[String], time: f64) {
        self.views
            .retain(|c, v| cameras.contains(c) && (time - v.time).abs() <= NEXT);
    }
}

/// Everything drawn in a frame, for tracing light.
fn gi_sources(
    gpu: &Gpu,
    scene: &Scene,
    draw_ids: &[String],
    draw: &FrameDraw,
    detail: Detail,
    eyes: &[thin::Eye],
) -> Vec<gi::Source> {
    let default_material = Material::default();
    let source = |mesh: &gpu::GpuMesh, instance: gpu::Instance| {
        let id = (instance.object_id & 0xffff) as usize;
        let asset = |slot: &str| {
            let mat =
                prep::material_of(scene, draw_ids.get(id.checked_sub(1)?)?, &default_material);
            scene.textures.get(mat.textures.get(slot)?)
        };
        let texture = |slot| gpu.small_texture(&asset(slot)?.hash);
        let full = |slot| match detail {
            Detail::Light => None,
            Detail::Mirrors => gpu.full_texture(&asset(slot)?.hash),
            Detail::All => gpu.whole_texture(asset(slot)?),
        };
        let place = id
            .checked_sub(1)
            .and_then(|i| prep::material_of(scene, draw_ids.get(i)?, &default_material).into())
            .map(|m: &Material| m.place)
            .filter(|p| !p.is_plain());
        gi::Source {
            place: place.map(|p| p.matrix().map(|v| v as f32)),
            base_texture: texture("base_color"),
            emissive_texture: texture("emissive"),
            maps: gi::Maps {
                base: full("base_color"),
                normal: full("normal"),
                roughness: full("roughness"),
                metallic_roughness: full("metallic_roughness"),
                emissive: full("emissive"),
            },
            mesh: Arc::clone(&mesh.draw),
            fade: (id.checked_sub(1))
                .and_then(|i| draw.fades.get(&i).copied())
                .unwrap_or((0, 1.0)),
            absorbs: absorbs(id.checked_sub(1).and_then(|i| {
                let mat = prep::material_of(scene, draw_ids.get(i)?, &default_material);
                mat.attenuation
            })),
            instance,
            skin: None,
            fine: mesh.parts().is_none() && mesh.draw.indices.len() / 3 <= MAX_FINE,
        }
    };
    let mut out = Vec::with_capacity(draw.instances.len());
    // A wood is traced with fewer, larger leaves, so that all of it fits.
    let meshes: Vec<(usize, Arc<gpu::GpuMesh>)> = (draw.batches.iter())
        .filter_map(|b| Some((b.count as usize, gpu.mesh(&b.mesh_hash)?)))
        .collect();
    let (woods, others): (Vec<_>, Vec<_>) = meshes.iter().partition(|(_, m)| m.parts().is_some());
    let others: usize = (others.iter())
        .map(|(n, m)| n * (m.draw.indices.len() / 3))
        .sum();
    // Leaving leaves out does not help where other things take all the room.
    let room = MAX_TRACED_WOOD.saturating_sub(others).max(MAX_TRACED_HAIR);
    let level = (0..thin::TRACED.len())
        .find(|level| {
            let of = |(n, m): &&(usize, Arc<gpu::GpuMesh>)| match m.parts() {
                Some(p) if *level > 0 => n * p.count(thin::TRACED[*level]),
                _ => n * (m.draw.indices.len() / 3),
            };
            woods.iter().map(of).sum::<usize>() <= room
        })
        .unwrap_or(thin::TRACED.len() - 1);
    // What a camera sees traced has as many leaves as it can tell apart there.
    let wanted = |m: &gpu::GpuMesh, i: u32, more: usize| -> usize {
        let Some(size) = m.parts().map(|p| p.size) else {
            return 0;
        };
        let [x, y, z, _] = draw.instances[i as usize].model;
        let long = [x, y, z].map(|c| glam::Vec4::from_array(c).length());
        let size = size * f64::from(long.into_iter().fold(0.0, f32::max));
        let level = eyes.iter().map(|e| e.traced(place(draw, i), size)).min();
        (level.unwrap_or(0) + more).min(thin::TRACED.len() - 1)
    };
    let more = if detail == Detail::All {
        let total = |more: usize| -> usize {
            (draw.batches.iter())
                .filter_map(|b| Some((b, gpu.mesh(&b.mesh_hash)?)))
                .filter_map(|(b, m)| {
                    let parts = m.parts()?;
                    let of = |i| parts.count(thin::TRACED[wanted(&m, i, more)]);
                    Some((b.first..b.first + b.count).map(of).sum::<usize>())
                })
                .sum()
        };
        let room = gi::MOST_TRIANGLES.saturating_sub(others) * 9 / 10;
        let levels = 0..thin::TRACED.len() - 1;
        levels
            .into_iter()
            .find(|more| total(*more) <= room)
            .unwrap_or(thin::TRACED.len() - 1)
    } else {
        0
    };
    for b in &draw.batches {
        if let Some(m) = gpu.mesh(&b.mesh_hash) {
            let range = b.first as usize..(b.first + b.count) as usize;
            let first = out.len();
            out.extend(draw.instances[range].iter().map(|i| source(&m, *i)));
            if detail == Detail::All {
                if m.parts().is_some() {
                    for (s, i) in out[first..].iter_mut().zip(b.first..) {
                        s.mesh = m.few(wanted(&m, i, more));
                    }
                }
                continue;
            }
            if level > 0 && m.parts().is_some() {
                let few = m.few(level);
                for s in &mut out[first..] {
                    s.mesh = Arc::clone(&few);
                }
                continue;
            }
            // Thick hair is traced with fewer, wider strands.
            if m.draw.indices.len() / 3 > MAX_TRACED_HAIR {
                let node = (out.get(first)).map(|s| (s.instance.object_id & 0xffff) as usize);
                let node = node.and_then(|i| draw_ids.get(i.checked_sub(1)?));
                let mesh = node.and_then(|n| scene.meshes.get(scene.nodes[n].mesh.as_ref()?));
                let few = mesh.and_then(|m| hair::sparse(&m.mesh, MAX_TRACED_HAIR));
                if let Some(few) = few.map(|f| Arc::new(f.to_draw_mesh())) {
                    for s in &mut out[first..] {
                        s.mesh = Arc::clone(&few);
                    }
                }
            }
        }
    }
    for d in &draw.skinned {
        if let Some(m) = gpu.mesh(&d.mesh_hash) {
            let mut s = source(&m, draw.instances[d.instance as usize]);
            let palette = d
                .palette
                .iter()
                .map(glam::Mat4::from_cols_array_2d)
                .collect();
            s.skin = Some((palette, gpu::skin_vertices(&m.draw, &d.skin)));
            out.push(s);
        }
    }
    // The floor is the last instance and has no batch.
    if let Some(floor) = draw.instances.last().filter(|i| i.emissive[3] > 0.5) {
        out.push(source(&gpu.ground, *floor));
    }
    out
}

/// One frame's joint palettes in a uniform buffer, one aligned slot per skinned draw.
struct Palettes {
    bind_group: wgpu::BindGroup,
    offsets: Vec<u32>,
}

impl Palettes {
    fn new(gpu: &Gpu, draw: &FrameDraw) -> Option<Palettes> {
        if draw.skinned.is_empty() {
            return None;
        }
        let align = gpu.uniform_align.max(16);
        let mut bytes: Vec<u8> = Vec::new();
        let mut offsets = Vec::with_capacity(draw.skinned.len());
        for d in &draw.skinned {
            let off = (bytes.len() as u64).div_ceil(align) * align;
            bytes.resize(off as usize, 0);
            offsets.push(off as u32);
            bytes.extend_from_slice(bytemuck::cast_slice(&d.palette));
        }
        // Every binding reads a full palette from its offset.
        let end = *offsets.last().unwrap() as u64 + gpu::PALETTE_BYTES;
        bytes.resize(end as usize, 0);
        let buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("palettes"),
                contents: &bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            });
        Some(Palettes {
            bind_group: gpu.palette_bind_group(&buffer),
            offsets,
        })
    }
}

/// Skinned nodes, one draw each, with the skinned pipeline already set.
fn draw_skinned(
    gpu: &Gpu,
    pass: &mut wgpu::RenderPass,
    draw: &FrameDraw,
    palettes: &Palettes,
    what: Draws,
    eye: &thin::Eye,
) {
    for (d, &offset) in draw.skinned.iter().zip(&palettes.offsets) {
        let Some(m) = gpu.mesh(&d.mesh_hash) else {
            continue;
        };
        let key = format!("{}:{}", d.mesh_hash, d.skin.weights_hash);
        let skins = gpu.skin_buffers.borrow();
        let Some(skin_buf) = skins.get(&key) else {
            continue;
        };
        let hidden = draw.instances[d.instance as usize].sets;
        if m.index_count == 0
            || !what.takes(d.clear, d.cut, hidden)
            || eye.misses(place(draw, d.instance))
        {
            continue;
        }
        if what != Draws::Solid {
            if let Some(bg) = gpu.material(&d.material_key) {
                pass.set_bind_group(1, &bg, &[]);
            }
        }
        pass.set_bind_group(2, &palettes.bind_group, &[offset]);
        pass.set_vertex_buffer(0, m.vertices.slice(..));
        pass.set_vertex_buffer(2, skin_buf.slice(..));
        pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..m.index_count, 0, d.instance..d.instance + 1);
    }
}

/// Draw each of these shadow maps unless a layer already holds it.
fn sun_shadow_pass(
    gpu: &Gpu,
    maps: &[prep::SunMap],
    draw: &FrameDraw,
    instances: &wgpu::Buffer,
    palettes: Option<&Palettes>,
    stats: &mut RenderStats,
) -> Vec<prep::SunShadow> {
    let keys: Vec<blake3::Hash> = maps
        .iter()
        .map(|m| prep::shadow_key(m.dir, &m.matrix, draw))
        .collect();
    let mut out = Vec::with_capacity(maps.len());
    for (&map, (layer, stale)) in maps.iter().zip(gpu.sun_shadows.assign(&keys)) {
        out.push(prep::SunShadow { map, layer });
        if !stale {
            stats.shadow_maps_reused += 1;
            continue;
        }
        let mut uniform = <gpu::FrameUniform as bytemuck::Zeroable>::zeroed();
        uniform.light_view_proj = map.matrix.as_mat4().to_cols_array_2d();
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("sun shadow"),
            });
        let view = &gpu.sun_shadows.layers[layer];
        draw_shadow(gpu, &mut enc, view, &uniform, draw, instances, palettes);
        gpu.queue.submit([enc.finish()]);
        stats.shadow_maps_rendered += 1;
    }
    out
}

/// Depth of everything that casts a shadow, seen through `uniform.light_view_proj`.
fn draw_shadow(
    gpu: &Gpu,
    enc: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    uniform: &gpu::FrameUniform,
    draw: &FrameDraw,
    instances: &wgpu::Buffer,
    palettes: Option<&Palettes>,
) {
    let bg = gpu.frame_bind_group(uniform, false, false, None, None, None, None, None, None);
    let eye = thin::Eye {
        clip: glam::Mat4::from_cols_array_2d(&uniform.light_view_proj).as_dmat4(),
        pixels: view.texture().height() as f64,
    };
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("shadow"),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&gpu.shadow_pipeline);
    pass.set_bind_group(0, &bg, &[]);
    pass.set_vertex_buffer(1, instances.slice(..));
    draw_batches(gpu, &mut pass, draw, Draws::Solid, &eye);
    if draw.batches.iter().any(|b| b.cut) {
        pass.set_pipeline(&gpu.shadow_cut_pipeline);
        pass.set_bind_group(0, &bg, &[]);
        draw_batches(gpu, &mut pass, draw, Draws::Cut, &eye);
    }
    if let Some(p) = palettes {
        pass.set_pipeline(&gpu.shadow_skin_pipeline);
        pass.set_bind_group(0, &bg, &[]);
        draw_skinned(gpu, &mut pass, draw, p, Draws::Solid, &eye);
        if draw.skinned.iter().any(|d| d.cut) {
            pass.set_pipeline(&gpu.shadow_cut_skin_pipeline);
            pass.set_bind_group(0, &bg, &[]);
            draw_skinned(gpu, &mut pass, draw, p, Draws::Cut, &eye);
        }
    }
}

/// The nearest and farthest that throws a shadow, for each lamp.
fn lamp_planes(lamps: &[(usize, DVec3, f64)], fit: &engine3d_geometry::Aabb) -> Vec<(f64, f64)> {
    let planes = |(_, pos, own): &(usize, DVec3, f64)| {
        let (near, far) = prep::point_shadow_planes(*pos, fit);
        (near.max(*own).min(far * 0.5), far)
    };
    lamps.iter().map(planes).collect()
}

/// Draw the cube shadow map (six faces of depth seen from the light) of each lamp, given as
/// (light, position, distance up to which nothing is in its way), unless a cube already holds it.
fn lamp_shadow_pass(
    gpu: &Gpu,
    lamps: &[(usize, DVec3, f64)],
    planes: &[(f64, f64)],
    draw: &FrameDraw,
    instances: &wgpu::Buffer,
    palettes: Option<&Palettes>,
    stats: &mut RenderStats,
) -> Vec<prep::LampShadow> {
    let keys: Vec<blake3::Hash> = lamps
        .iter()
        .zip(planes)
        .map(|((_, pos, _), (near, far))| {
            prep::shadow_key(*pos, &prep::cube_face(*pos, 0, *near, *far).0, draw)
        })
        .collect();
    let mut out = Vec::with_capacity(lamps.len());
    for ((&(light, pos, _), &(near, far)), (cube, stale)) in
        lamps.iter().zip(planes).zip(gpu.lamp_shadows.assign(&keys))
    {
        let s = prep::LampShadow {
            light,
            cube,
            near,
            far,
        };
        out.push(s);
        if !stale {
            stats.shadow_maps_reused += 1;
            continue;
        }
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lamp shadow"),
            });
        for (f, face) in gpu.lamp_shadows.faces[s.cube].iter().enumerate() {
            let mut uniform = <gpu::FrameUniform as bytemuck::Zeroable>::zeroed();
            uniform.light_view_proj = prep::cube_face(pos, f, s.near, s.far)
                .0
                .as_mat4()
                .to_cols_array_2d();
            draw_shadow(gpu, &mut enc, face, &uniform, draw, instances, palettes);
        }
        gpu.queue.submit([enc.finish()]);
        stats.shadow_maps_rendered += 1;
    }
    out
}

/// Which things a pass draws.
#[derive(Clone, Copy, PartialEq)]
enum Draws {
    /// All of them, with their materials.
    All,
    /// Casters of shadows without holes, without materials.
    Solid,
    /// Casters whose picture cuts holes into them, with their materials.
    Cut,
}

impl Draws {
    fn takes(self, clear: bool, cut: bool, hidden: u32) -> bool {
        let throws = !clear && hidden & gpu::SHADOWLESS == 0;
        match self {
            Draws::All => hidden & gpu::UNSEEN == 0,
            Draws::Solid => throws && !cut,
            Draws::Cut => throws && cut,
        }
    }
}

/// The world bounds of an instance.
fn place(draw: &FrameDraw, instance: u32) -> &engine3d_geometry::Aabb {
    let id = draw.instances[instance as usize].object_id & 0xffff;
    &draw.object_bounds[id as usize - 1]
}

fn draw_batches(
    gpu: &Gpu,
    pass: &mut wgpu::RenderPass,
    draw: &FrameDraw,
    what: Draws,
    eye: &thin::Eye,
) {
    for b in &draw.batches {
        let Some(m) = gpu.mesh(&b.mesh_hash) else {
            continue;
        };
        if m.index_count == 0 || !what.takes(b.clear, b.cut, b.hidden) {
            continue;
        }
        if what != Draws::Solid {
            if let Some(bg) = gpu.material(&b.material_key) {
                pass.set_bind_group(1, &bg, &[]);
            }
        }
        // Runs of neighbours that are seen, by how many of their leaves are drawn.
        let mut runs: BTreeMap<usize, Vec<std::ops::Range<u32>>> = BTreeMap::new();
        let leafy = !m.leaf.is_empty();
        for i in b.first..b.first + b.count {
            let bounds = place(draw, i);
            if eye.misses(bounds) {
                continue;
            }
            let level = match leafy.then(|| gpu.thin(&m)).flatten() {
                Some(thin) => {
                    let [x, y, z, _] = draw.instances[i as usize].model;
                    let long = [x, y, z].map(|c| glam::Vec4::from_array(c).length());
                    let long = long.into_iter().fold(0.0, f32::max);
                    eye.level(bounds, thin.size * f64::from(long))
                }
                None => 0,
            };
            let runs = runs.entry(level).or_default();
            match runs.last_mut() {
                Some(r) if r.end == i => r.end += 1,
                _ => runs.push(i..i + 1),
            }
        }
        for (level, runs) in runs {
            let thin = level
                .checked_sub(1)
                .and_then(|l| gpu.thin(&m)?.levels.get(l));
            let (vertices, indices, count) = match thin {
                Some(t) => (&t.vertices, &t.indices, t.index_count),
                None => (&m.vertices, &m.indices, m.index_count),
            };
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            for r in runs {
                pass.draw_indexed(0..count, 0, r);
            }
        }
    }
}

/// Colour pass (MSAA, resolved) and exact ID/depth pass for one view.
#[allow(clippy::too_many_arguments)]
fn draw_view(
    gpu: &Gpu,
    enc: &mut wgpu::CommandEncoder,
    t: &Targets,
    frame_bg: &wgpu::BindGroup,
    draw: &FrameDraw,
    instances: Option<&wgpu::Buffer>,
    palettes: Option<&Palettes>,
    ground: Option<u32>,
    background: Option<[f64; 3]>,
    // Smoke shows where there is nothing behind it.
    smoke: bool,
    // No things in the colours.
    bare: bool,
    eye: &thin::Eye,
) {
    let clear = |view, resolve, value| {
        Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: resolve,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(value),
                // The multisampled target only feeds the resolve.
                store: if resolve.is_some() {
                    wgpu::StoreOp::Discard
                } else {
                    wgpu::StoreOp::Store
                },
            },
        })
    };
    let depth = |view| {
        Some(wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        })
    };
    let [r, g, b] = background.unwrap_or_default();
    let bg = wgpu::Color { r, g, b, a: 1.0 };
    let color_attachment = match &t.color_msaa {
        Some(msaa) => clear(msaa, Some(&t.color_view), bg),
        None => clear(&t.color_view, None, bg),
    };
    let mut passes: Vec<(
        &wgpu::RenderPipeline,
        &wgpu::RenderPipeline,
        Vec<Option<wgpu::RenderPassColorAttachment>>,
        &wgpu::TextureView,
    )> = vec![
        (
            &gpu.color_pipeline,
            &gpu.color_skin_pipeline,
            vec![color_attachment],
            &t.color_depth,
        ),
        (
            &gpu.id_pipeline,
            &gpu.id_skin_pipeline,
            vec![
                clear(&t.id_view, None, wgpu::Color::TRANSPARENT),
                clear(&t.depth_out_view, None, wgpu::Color::TRANSPARENT),
            ],
            &t.depth_view,
        ),
    ];
    if !t.layer_views.is_empty() {
        let own = |v| clear(v, None, wgpu::Color::TRANSPARENT);
        let views = t.layer_views.iter().map(own).collect();
        let pipelines = (&gpu.layers_pipeline, &gpu.layers_skin_pipeline);
        passes.push((pipelines.0, pipelines.1, views, &t.depth_view));
    }
    for (pipeline, skin_pipeline, attachments, depth_view) in passes {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &attachments,
            depth_stencil_attachment: depth(depth_view),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let colors = std::ptr::eq(pipeline, &gpu.color_pipeline);
        if let Some(inst) = instances.filter(|_| !(bare && colors)) {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, frame_bg, &[]);
            pass.set_vertex_buffer(1, inst.slice(..));
            draw_batches(gpu, &mut pass, draw, Draws::All, eye);
            if let Some(p) = palettes {
                pass.set_pipeline(skin_pipeline);
                pass.set_bind_group(0, frame_bg, &[]);
                draw_skinned(gpu, &mut pass, draw, p, Draws::All, eye);
            }
            if let Some(g) = ground {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, frame_bg, &[]);
                if let Some(bg) = gpu.material("") {
                    pass.set_bind_group(1, &bg, &[]);
                }
                pass.set_vertex_buffer(0, gpu.ground.vertices.slice(..));
                pass.set_index_buffer(gpu.ground.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..gpu.ground.index_count, 0, g..g + 1);
            }
        }
        if (smoke || background.is_none()) && colors {
            pass.set_pipeline(&gpu.sky_pipeline);
            pass.set_bind_group(0, frame_bg, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
