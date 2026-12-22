//! Headless wgpu renderer for engine3d.
//!
//! [`GpuRenderer`] implements [`RenderBackend`]: it draws the committed scene offscreen and
//! returns PNG images of three passes:
//!
//! - `color`: 8-bit sRGB RGB, 4x MSAA where supported. Metallic-roughness PBR (GGX) with
//!   up to 16 directional, point or spot lights (the strongest sun with shadows uses a
//!   shadow map, every point or spot light with shadows its own cube shadow map), a built-in studio environment for
//!   diffuse and specular image-based light, textures, physical exposure (EV100) and
//!   ACES tone mapping.
//! - `object_id`: 16-bit greyscale, single-sampled so values are exact. 0 is background,
//!   `1..=N` are drawn nodes in scene order; [`VisibleObject`] gives the mapping.
//! - `depth`: 16-bit greyscale, view-space distance along -Z in millimetres, 0 for
//!   background, clamped at 65535 (65.5 m).
//!
//! The device is created on the first render, not at start-up, so model-only work never
//! touches a GPU. Meshes and textures are uploaded once per content hash and reused
//! across revisions; a material, light or camera edit uploads no geometry. The shadow
//! map is drawn once per frame and shared by every camera, and kept across requests
//! while no caster or light moves. Views go through a ring of in-flight slots (default
//! 2, `E3_RENDER_SLOTS` overrides) so GPU work, readback and PNG encoding (on worker
//! threads) overlap. Responses report what was reused in `RenderStats`.

mod ao;
mod bvh;
mod gi;
mod glow;
mod gpu;
mod output;
mod par;
mod prep;
mod textures;

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use engine3d_protocol::{ErrorCode, ErrorInfo, RenderStats, VisibleObject};
use engine3d_runtime::{RenderBackend, RenderJob, RenderOutput, RenderedImage};
use engine3d_scene::{Material, Pose, Scene};
use glam::DVec3;
use wgpu::util::DeviceExt;

use gpu::{CacheCounts, Gpu};
use output::{Readback, Targets};
use prep::{FrameDraw, ViewSetup};

/// Default number of views in flight.
pub const DEFAULT_SLOTS: usize = 2;
/// Linear background colour.
const BACKGROUND: [f64; 3] = [0.045, 0.05, 0.06];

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
        render(gpu, scene, job, self.slots)
    }
}

/// A submitted view waiting for its readback.
struct Pending {
    index: usize,
    ao: Option<ao::AoParams>,
    halo: Option<Arc<Vec<[f32; 3]>>>,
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
    halo: Option<Arc<Vec<[f32; 3]>>>,
    objects: Vec<VisibleObject>,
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
    let draw_ids = prep::drawable_nodes(scene);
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
        .map(|m| scene.meshes[m].hash.as_str())
        .collect();
    gpu.upload_meshes(scene, mesh_hashes, &mut counts);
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
            gpu.material_bind_group(scene, &mat.textures, &mut counts)
                .map_err(|e| {
                    ErrorInfo::new(ErrorCode::InvalidValue, format!("node '{id}': {e}")).with_id(id)
                })?;
        }
    }

    // Scene extent at the first frame, to rank point lights by the light they give it.
    let extent = {
        let ids: Vec<&str> = draw_ids.iter().map(String::as_str).collect();
        let first = job.frames.first().copied().unwrap_or(0);
        let pose = Pose::evaluate_nodes(scene, Some(first as f64), &ids);
        prep::frame_draw(scene, &pose, &draw_ids).bounds
    };
    let (lights, mut warnings) = prep::lights(scene, &extent);
    let lamps: Vec<(usize, DVec3)> = lights
        .iter()
        .enumerate()
        .filter(|(_, l)| l.shadows)
        .filter_map(|(i, l)| Some((i, l.point_pos()?)))
        .collect();
    gpu.reserve_lamp_shadows(lamps.len());
    let ev100 = job
        .exposure_ev100
        .unwrap_or_else(|| prep::auto_ev100(&lights));
    let exposure = prep::exposure(ev100);
    let preset = match job.preset.as_str() {
        "none" => 0,
        "flat" => 1,
        _ => 2,
    };
    let shadow_dir = lights[0].sun_dir().filter(|_| lights[0].shadows);

    let (nc, nf) = (cameras.len(), job.frames.len());
    let total = nc * nf;
    let slots = slots.min(total).max(1);
    // `quality: "high"` renders at twice the size and box-filters down after readback.
    let ss = if job.high_quality && w * 2 <= gpu.max_dim && h * 2 <= gpu.max_dim {
        2
    } else {
        1
    };
    let targets: Vec<Targets> = (0..slots)
        .map(|_| Targets::new(&gpu.device, w * ss, h * ss, gpu.samples))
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
    let aspect = w as f64 / h as f64;
    let mut results: Vec<Option<Result<Vec<RenderedImage>, String>>> =
        (0..total).map(|_| None).collect();

    let gpu = &*gpu;
    let mut too_big = false;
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
            scope.spawn(move || loop {
                let next = job_rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                let Ok(EncodeJob {
                    index,
                    mut readback,
                    ao,
                    halo,
                    mut objects,
                }) = next
                else {
                    break;
                };
                if let Some(params) = &ao {
                    ao::apply(&mut readback, params);
                }
                // The floor's negative depths only feed ambient occlusion.
                for d in &mut readback.depth {
                    if *d < 0.0 {
                        *d = 0.0;
                    }
                }
                // Emission per output pixel, before downsampling merges object IDs.
                let halo = halo.and_then(|h| glow::source(&readback, ss, &h, job.tonemap));
                let mut readback = readback.downsample(ss);
                if let Some(source) = halo {
                    glow::apply(&mut readback, source);
                }
                readback.count_pixels(&mut objects);
                let (ci, fi) = (index / nf, index % nf);
                let images = passes
                    .iter()
                    .enumerate()
                    .map(|(pi, pass)| {
                        Ok(RenderedImage {
                            camera: names[ci].clone(),
                            frame: frames[fi],
                            pass: pass.clone(),
                            png: readback.encode(pass)?,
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
                halo: p.halo,
                objects: p.objects,
            });
            Ok(())
        };

        let mut pending: Vec<Option<Pending>> = (0..slots).map(|_| None).collect();
        let mut next_slot = 0;
        let too_big = &mut too_big;
        let mut run = || -> Result<(), ErrorInfo> {
            for (fi, &frame) in job.frames.iter().enumerate() {
                let ids: Vec<&str> = draw_ids.iter().map(String::as_str).collect();
                let pose = Pose::evaluate_nodes(scene, Some(frame as f64), &ids);
                let mut draw = prep::frame_draw(scene, &pose, &draw_ids);
                stats.draw_calls = draw.batches.len() + draw.skinned.len();
                // The floor goes last in the instance buffer. The ID pass draws it as id 0
                // with negative depth, for ambient occlusion only.
                let ground = (job.ground && !draw.bounds.is_empty()).then(|| {
                    draw.instances.push(prep::ground_instance(&draw.bounds));
                    draw.instances.len() as u32 - 1
                });
                // Glossy objects get a reflection probe (marks their instances).
                let probes = if job.reflections {
                    prep::assign_probes(&mut draw)
                } else {
                    Vec::new()
                };
                stats.reflection_probes = stats.reflection_probes.max(probes.len());
                let glow = Arc::new(prep::glow(&draw));
                let halo = job.glow.then(|| prep::halo(&draw)).flatten().map(Arc::new);
                let shadow_fit = match (ground, shadow_dir) {
                    (Some(_), Some(dir)) => prep::with_ground_shadow(
                        &draw.bounds,
                        dir,
                        prep::ground_height(&draw.bounds),
                    ),
                    _ => draw.bounds,
                };
                let instances = (!draw.instances.is_empty()).then(|| {
                    gpu.device
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("instances"),
                            contents: bytemuck::cast_slice(&draw.instances),
                            usage: wgpu::BufferUsages::VERTEX,
                        })
                });
                let palettes = Palettes::new(gpu, &draw);
                let shadow = match (shadow_dir, &instances) {
                    (Some(dir), Some(inst)) => Some(shadow_pass(
                        gpu,
                        dir,
                        &shadow_fit,
                        &draw,
                        inst,
                        palettes.as_ref(),
                        &mut stats,
                    )?),
                    _ => None,
                };
                // Lamp shadow maps cover the scene and the floor near it.
                let lamp_shadows = match &instances {
                    Some(inst) => lamp_shadow_pass(
                        gpu,
                        &lamps,
                        &shadow_fit,
                        &draw,
                        inst,
                        palettes.as_ref(),
                        &mut stats,
                    ),
                    None => Vec::new(),
                };
                let shadow_view = if shadow.is_some() {
                    &gpu.shadow_view
                } else {
                    &gpu.shadow_dummy_view
                };
                let r = ((draw.bounds.max - draw.bounds.min).length() * 0.5).max(1e-3);
                let probe_far = r * 40.0 + 10.0;
                // Bounced light for every image drawn below: probe faces, then cameras.
                let traced = (job.bounce && !draw.bounds.is_empty())
                    .then(|| {
                        let world =
                            gi::Scene::new(gi_sources(gpu, scene, &draw_ids, &draw), r as f32);
                        if world.is_none() {
                            *too_big = true;
                        }
                        world
                    })
                    .flatten()
                    .map(|world| {
                        let mut views = Vec::new();
                        for p in &probes {
                            for f in 0..6 {
                                let vp = prep::probe_face(p.center, f, probe_far).0;
                                let size = [gpu::PROBE_SIZE; 2];
                                views.push(world.view(vp, size, p.object_id, preset));
                            }
                        }
                        for cam in &cameras {
                            let vp = cam.projection(aspect) * cam.view();
                            views.push(world.view(vp, [w, h], 0, preset));
                        }
                        let mut near = vec![1e-3; lights.len()];
                        for s in &lamp_shadows {
                            near[s.light] = s.near as f32;
                        }
                        let lighting = gi::Lighting {
                            lights: &lights,
                            exposure,
                            env: prep::env_scale(&lights, exposure) as f32,
                            preset,
                            near: &near,
                        };
                        world
                            .solve(&views, &lighting)
                            .iter()
                            .map(|i| gpu::GiTextures::new(&gpu.device, &gpu.queue, i))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if let (false, Some(inst)) = (probes.is_empty(), &instances) {
                    let mut enc =
                        gpu.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("probes"),
                            });
                    for (k, probe) in probes.iter().enumerate() {
                        for f in 0..6 {
                            let (view_proj, view) = prep::probe_face(probe.center, f, probe_far);
                            let gi = traced.get(k * 6 + f);
                            let uniform = prep::frame_uniform(&ViewSetup {
                                view_proj,
                                view,
                                eye: probe.center,
                                lights: &lights,
                                exposure,
                                preset,
                                shadow,
                                soft_shadows: false,
                                tonemap: job.tonemap,
                                probes: &[],
                                probe_face_of: Some(probe.object_id),
                                lamp_shadows: &lamp_shadows,
                                gi_texel: gi.map_or(0, |_| gi::TEXEL),
                            });
                            let bg = gpu.frame_bind_group(
                                &uniform,
                                shadow_view,
                                false,
                                !lamp_shadows.is_empty(),
                                gi,
                            );
                            draw_probe_face(
                                gpu,
                                &mut enc,
                                &gpu.probe_faces[k][f],
                                &bg,
                                &draw,
                                inst,
                                palettes.as_ref(),
                                ground,
                            );
                        }
                    }
                    gpu.queue.submit([enc.finish()]);
                }
                for (ci, cam) in cameras.iter().enumerate() {
                    let slot = next_slot;
                    next_slot = (next_slot + 1) % slots;
                    if let Some(p) = pending[slot].take() {
                        finish(p, &targets[slot])?;
                    }
                    let t = &targets[slot];
                    let view = cam.view();
                    let gi = traced.get(probes.len() * 6 + ci);
                    let view_proj = cam.projection(aspect) * view;
                    let uniform = prep::frame_uniform(&ViewSetup {
                        view_proj,
                        view,
                        eye: DVec3::from_array(cam.eye),
                        lights: &lights,
                        exposure,
                        preset,
                        shadow,
                        soft_shadows: job.high_quality,
                        tonemap: job.tonemap,
                        probes: &probes,
                        probe_face_of: None,
                        lamp_shadows: &lamp_shadows,
                        gi_texel: gi.map_or(0, |_| gi::TEXEL * ss),
                    });
                    let frame_bg = gpu.frame_bind_group(
                        &uniform,
                        shadow_view,
                        !probes.is_empty(),
                        !lamp_shadows.is_empty(),
                        gi,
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
                    );
                    t.copy_out(&mut enc);
                    let submission = gpu.queue.submit([enc.finish()]);
                    let mapped = t.start_map();
                    let objects =
                        output::projected_objects(scene, &pose, &draw_ids, view_proj, w, h);
                    let ao = (job.ao && !draw.bounds.is_empty()).then(|| ao::AoParams {
                        tan_v: (cam.vertical_fov_deg.to_radians() * 0.5).tan() as f32,
                        aspect: aspect as f32,
                        radius: ao::radius_for((draw.bounds.max - draw.bounds.min).length() * 0.5),
                        glow: glow.clone(),
                    });
                    pending[slot] = Some(Pending {
                        index: ci * nf + fi,
                        ao,
                        halo: halo.clone(),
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
    if shadow_dir.is_some() && scene.materials.values().any(|m| m.alpha_cutoff.is_some()) {
        warnings.push(
            "alpha-masked materials cast shadows as if opaque (the shadow pass ignores alpha)"
                .to_owned(),
        );
    }
    if too_big {
        warnings.push(format!(
            "no bounced light: the scene has more than {} million triangles",
            gi::MAX_TRIANGLES / 1_000_000
        ));
    }
    Ok(RenderOutput {
        images,
        stats,
        warnings,
    })
}

/// Everything drawn in a frame, for tracing bounced light.
fn gi_sources(gpu: &Gpu, scene: &Scene, draw_ids: &[String], draw: &FrameDraw) -> Vec<gi::Source> {
    let default_material = Material::default();
    let source = |mesh: &gpu::GpuMesh, instance: gpu::Instance| {
        let id = (instance.object_id & 0xffff) as usize;
        let texture = |slot: &str| {
            let mat =
                prep::material_of(scene, draw_ids.get(id.checked_sub(1)?)?, &default_material);
            gpu.small_texture(&scene.textures.get(mat.textures.get(slot)?)?.hash)
        };
        gi::Source {
            base_texture: texture("base_color"),
            emissive_texture: texture("emissive"),
            mesh: Arc::clone(&mesh.draw),
            instance,
            skin: None,
        }
    };
    let mut out = Vec::with_capacity(draw.instances.len());
    for b in &draw.batches {
        if let Some(m) = gpu.meshes.get(&b.mesh_hash) {
            let range = b.first as usize..(b.first + b.count) as usize;
            out.extend(draw.instances[range].iter().map(|i| source(m, *i)));
        }
    }
    for d in &draw.skinned {
        if let Some(m) = gpu.meshes.get(&d.mesh_hash) {
            let mut s = source(m, draw.instances[d.instance as usize]);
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
    materials: bool,
) {
    for (d, &offset) in draw.skinned.iter().zip(&palettes.offsets) {
        let Some(m) = gpu.meshes.get(&d.mesh_hash) else {
            continue;
        };
        let key = format!("{}:{}", d.mesh_hash, d.skin.weights_hash);
        let Some(skin_buf) = gpu.skin_buffers.get(&key) else {
            continue;
        };
        if m.index_count == 0 {
            continue;
        }
        if materials {
            if let Some(bg) = gpu.material(&d.material_key) {
                pass.set_bind_group(1, bg, &[]);
            }
        }
        pass.set_bind_group(2, &palettes.bind_group, &[offset]);
        pass.set_vertex_buffer(0, m.vertices.slice(..));
        pass.set_vertex_buffer(2, skin_buf.slice(..));
        pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..m.index_count, 0, d.instance..d.instance + 1);
    }
}

/// Draw the shadow map for this frame unless the cached one is still valid.
/// Returns the light matrix and texel size for shading.
fn shadow_pass(
    gpu: &Gpu,
    dir: DVec3,
    fit: &engine3d_geometry::Aabb,
    draw: &FrameDraw,
    instances: &wgpu::Buffer,
    palettes: Option<&Palettes>,
    stats: &mut RenderStats,
) -> Result<(glam::DMat4, f64), ErrorInfo> {
    let (matrix, texel) = prep::shadow_matrix(dir, fit);
    let key = prep::shadow_key(dir, &matrix, draw);
    if gpu.shadow_key_matches(&key) {
        stats.shadow_maps_reused += 1;
        return Ok((matrix, texel));
    }
    let mut uniform = <gpu::FrameUniform as bytemuck::Zeroable>::zeroed();
    uniform.light_view_proj = matrix.as_mat4().to_cols_array_2d();
    let bg = gpu.frame_bind_group(&uniform, &gpu.shadow_dummy_view, false, false, None);
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("shadow"),
        });
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &gpu.shadow_view,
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
        draw_batches(gpu, &mut pass, draw, false);
        if let Some(p) = palettes {
            pass.set_pipeline(&gpu.shadow_skin_pipeline);
            pass.set_bind_group(0, &bg, &[]);
            draw_skinned(gpu, &mut pass, draw, p, false);
        }
    }
    gpu.queue.submit([enc.finish()]);
    gpu.set_shadow_key(key);
    stats.shadow_maps_rendered += 1;
    Ok((matrix, texel))
}

/// Draw the cube shadow map (six faces of depth seen from the light) of each lamp, given as
/// (light, position), unless a cube already holds it.
fn lamp_shadow_pass(
    gpu: &Gpu,
    lamps: &[(usize, DVec3)],
    fit: &engine3d_geometry::Aabb,
    draw: &FrameDraw,
    instances: &wgpu::Buffer,
    palettes: Option<&Palettes>,
    stats: &mut RenderStats,
) -> Vec<prep::LampShadow> {
    let planes: Vec<(f64, f64)> = lamps
        .iter()
        .map(|(_, pos)| prep::point_shadow_planes(*pos, fit))
        .collect();
    let keys: Vec<blake3::Hash> = lamps
        .iter()
        .zip(&planes)
        .map(|((_, pos), (near, far))| {
            prep::shadow_key(*pos, &prep::cube_face(*pos, 0, *near, *far).0, draw)
        })
        .collect();
    let mut out = Vec::with_capacity(lamps.len());
    for ((&(light, pos), &(near, far)), (cube, stale)) in lamps
        .iter()
        .zip(&planes)
        .zip(gpu.lamp_shadows.assign(&keys))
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
            let bg = gpu.frame_bind_group(&uniform, &gpu.shadow_dummy_view, false, false, None);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lamp shadow face"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: face,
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
            draw_batches(gpu, &mut pass, draw, false);
            if let Some(p) = palettes {
                pass.set_pipeline(&gpu.shadow_skin_pipeline);
                pass.set_bind_group(0, &bg, &[]);
                draw_skinned(gpu, &mut pass, draw, p, false);
            }
        }
        gpu.queue.submit([enc.finish()]);
        stats.shadow_maps_rendered += 1;
    }
    out
}

fn draw_batches(gpu: &Gpu, pass: &mut wgpu::RenderPass, draw: &FrameDraw, materials: bool) {
    for b in &draw.batches {
        let Some(m) = gpu.meshes.get(&b.mesh_hash) else {
            continue;
        };
        if m.index_count == 0 {
            continue;
        }
        if materials {
            if let Some(bg) = gpu.material(&b.material_key) {
                pass.set_bind_group(1, bg, &[]);
            }
        }
        pass.set_vertex_buffer(0, m.vertices.slice(..));
        pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..m.index_count, 0, b.first..b.first + b.count);
    }
}

/// Colour pass (MSAA, resolved) and exact ID/depth pass for one view.
/// One face of a reflection probe: everything but the probe's own object (the shader
/// discards it), plus the floor, in linear HDR on a transparent background.
#[allow(clippy::too_many_arguments)]
fn draw_probe_face(
    gpu: &Gpu,
    enc: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    frame_bg: &wgpu::BindGroup,
    draw: &FrameDraw,
    instances: &wgpu::Buffer,
    palettes: Option<&Palettes>,
    ground: Option<u32>,
) {
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("probe face"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &gpu.probe_depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&gpu.probe_pipeline);
    pass.set_bind_group(0, frame_bg, &[]);
    pass.set_vertex_buffer(1, instances.slice(..));
    draw_batches(gpu, &mut pass, draw, true);
    if let Some(p) = palettes {
        pass.set_pipeline(&gpu.probe_skin_pipeline);
        pass.set_bind_group(0, frame_bg, &[]);
        draw_skinned(gpu, &mut pass, draw, p, true);
    }
    if let Some(g) = ground {
        pass.set_pipeline(&gpu.probe_pipeline);
        pass.set_bind_group(0, frame_bg, &[]);
        if let Some(bg) = gpu.material("") {
            pass.set_bind_group(1, bg, &[]);
        }
        pass.set_vertex_buffer(0, gpu.ground.vertices.slice(..));
        pass.set_index_buffer(gpu.ground.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..gpu.ground.index_count, 0, g..g + 1);
    }
}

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
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        })
    };
    let bg = BACKGROUND;
    let bg = wgpu::Color {
        r: bg[0],
        g: bg[1],
        b: bg[2],
        a: 1.0,
    };
    let color_attachment = match &t.color_msaa {
        Some(msaa) => clear(msaa, Some(&t.color_view), bg),
        None => clear(&t.color_view, None, bg),
    };
    let passes: [(
        &wgpu::RenderPipeline,
        &wgpu::RenderPipeline,
        Vec<Option<wgpu::RenderPassColorAttachment>>,
        &wgpu::TextureView,
    ); 2] = [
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
    for (pipeline, skin_pipeline, attachments, depth_view) in passes {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &attachments,
            depth_stencil_attachment: depth(depth_view),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some(inst) = instances {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, frame_bg, &[]);
            pass.set_vertex_buffer(1, inst.slice(..));
            draw_batches(gpu, &mut pass, draw, true);
            if let Some(p) = palettes {
                pass.set_pipeline(skin_pipeline);
                pass.set_bind_group(0, frame_bg, &[]);
                draw_skinned(gpu, &mut pass, draw, p, true);
            }
            if let Some(g) = ground {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, frame_bg, &[]);
                if let Some(bg) = gpu.material("") {
                    pass.set_bind_group(1, bg, &[]);
                }
                pass.set_vertex_buffer(0, gpu.ground.vertices.slice(..));
                pass.set_index_buffer(gpu.ground.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..gpu.ground.index_count, 0, g..g + 1);
            }
        }
    }
}
