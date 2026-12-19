//! Headless wgpu renderer for engine3d.
//!
//! [`GpuRenderer`] implements [`RenderBackend`]: it draws the committed scene offscreen and
//! returns PNG images of three passes, all from one draw per view:
//!
//! - `color`: 8-bit sRGB RGB. Stage 2 shading: up to four directional lights, hemisphere
//!   ambient light, Blinn-Phong specular from roughness and metallic, ACES tone mapping.
//! - `object_id`: 16-bit greyscale. 0 is background, `1..=N` are drawn nodes in scene
//!   order; [`VisibleObject`] gives the mapping.
//! - `depth`: 16-bit greyscale, view-space distance along -Z in millimetres, 0 for
//!   background, clamped at 65535 (65.5 m).
//!
//! The device is created on the first render, not at start-up, so model-only work never
//! touches a GPU. On machines without a GPU, a software Vulkan driver such as Mesa
//! lavapipe works. Meshes are uploaded once per content hash and reused across revisions.
//!
//! Exposure is automatic in this stage: the strongest light maps to a fixed brightness,
//! so `lux` sets the ratio between lights, not the absolute exposure. Scenes without a
//! light get a default key light from above, front and left.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use bytemuck::{Pod, Zeroable};
use engine3d_geometry::Aabb;
use engine3d_protocol::{ErrorCode, ErrorInfo, VisibleObject};
use engine3d_runtime::{RenderBackend, RenderJob, RenderedImage};
use engine3d_scene::{Light, Pose, Scene};
use glam::{DMat3, DMat4, DVec3, DVec4};
use wgpu::util::DeviceExt;

const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const ID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
const DEPTH_OUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const MAX_LIGHTS: usize = 4;
/// Brightness of the strongest light after exposure, before tone mapping.
const KEY_BRIGHTNESS: f64 = 0.95;
/// Linear background colour.
const BACKGROUND: [f64; 3] = [0.045, 0.05, 0.06];
/// Mesh cache entries kept when no scene uses them any more.
const MESH_CACHE_SOFT_LIMIT: usize = 512;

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
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State::Uninit),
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
    fn render(&self, scene: &Scene, job: &RenderJob) -> Result<Vec<RenderedImage>, ErrorInfo> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let gpu = ensure(&mut st)?;
        gpu.render(scene, job)
    }
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
}

struct Gpu {
    adapter: AdapterSummary,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    frame_layout: wgpu::BindGroupLayout,
    meshes: HashMap<String, GpuMesh>,
    max_dim: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    model: [[f32; 4]; 4],
    normal: [[f32; 4]; 3],
    base_color: [f32; 4],
    params: [f32; 4],
    emissive: [f32; 4],
    object_id: u32,
    _pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    view: [[f32; 4]; 4],
    camera_pos: [f32; 4],
    light_dir: [[f32; 4]; MAX_LIGHTS],
    light_color: [[f32; 4]; MAX_LIGHTS],
    sky: [f32; 4],
    ground: [f32; 4],
    counts: [u32; 4],
}

impl Gpu {
    fn new() -> Result<Gpu, String> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let mut adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: None,
                apply_limit_buckets: false,
            }));
        if adapter.is_err() {
            adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: true,
                compatible_surface: None,
                apply_limit_buckets: false,
            }));
        }
        let adapter = adapter.map_err(|e| format!("no GPU adapter found: {e}"))?;
        let info = adapter.get_info();
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("engine3d"),
            required_limits: limits.clone(),
            ..Default::default()
        }))
        .map_err(|e| format!("GPU device request failed on '{}': {e}", info.name))?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("engine3d forward"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("forward"),
            bind_group_layouts: &[Some(&frame_layout)],
            immediate_size: 0,
        });
        let vertex_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let instance_attrs = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
            7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
            10 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Uint32
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("forward"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &vertex_attrs,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Instance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &instance_attrs,
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                // No culling: mirrored transforms and double-sided materials both need it off.
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[
                    Some(COLOR_FORMAT.into()),
                    Some(ID_FORMAT.into()),
                    Some(DEPTH_OUT_FORMAT.into()),
                ],
            }),
            multiview_mask: None,
            cache: None,
        });

        Ok(Gpu {
            adapter: AdapterSummary {
                name: info.name.clone(),
                backend: format!("{:?}", info.backend),
                device_type: format!("{:?}", info.device_type),
                driver: format!("{} {}", info.driver, info.driver_info)
                    .trim()
                    .to_owned(),
            },
            device,
            queue,
            pipeline,
            frame_layout,
            meshes: HashMap::new(),
            max_dim: limits.max_texture_dimension_2d,
        })
    }

    fn render(&mut self, scene: &Scene, job: &RenderJob) -> Result<Vec<RenderedImage>, ErrorInfo> {
        let [w, h] = job.size;
        if w > self.max_dim || h > self.max_dim {
            return Err(ErrorInfo::new(
                ErrorCode::InvalidValue,
                format!("this GPU renders at most {0}x{0}", self.max_dim),
            )
            .with_path("/size"));
        }
        let draw_ids = drawable_nodes(scene);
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
        self.upload_meshes(scene);
        let targets = Targets::new(&self.device, w, h);
        let mut images =
            Vec::with_capacity(job.cameras.len() * job.frames.len() * job.passes.len());

        for cam_id in &job.cameras {
            let cam = scene.cameras.get(cam_id).ok_or_else(|| {
                ErrorInfo::new(
                    ErrorCode::UnknownCamera,
                    format!("no camera named '{cam_id}'"),
                )
                .with_id(cam_id)
            })?;
            let aspect = w as f64 / h as f64;
            let view = cam.view();
            let view_proj = cam.projection(aspect) * view;
            for &frame in &job.frames {
                let ids: Vec<&str> = draw_ids.iter().map(String::as_str).collect();
                let pose = Pose::evaluate_nodes(scene, Some(frame as f64), &ids);
                let (batches, instances) = build_instances(scene, &pose, &draw_ids);
                let uniform = frame_uniform(scene, view_proj, view, DVec3::from_array(cam.eye));
                let readback = self.draw(&targets, &uniform, &batches, &instances)?;

                // Every drawn node is listed, off-screen ones too, so an agent can see
                // where a missing object went.
                let mut objects =
                    visible_objects(scene, &pose, &draw_ids, &readback.ids, view_proj, w, h);
                for (pi, pass) in job.passes.iter().enumerate() {
                    let png = match pass.as_str() {
                        "color" => encode_rgb8(&readback.color, w, h),
                        "object_id" => encode_gray16(readback.ids.iter().map(|&v| v as u16), w, h),
                        "depth" => encode_gray16(
                            readback.depth.iter().map(|&d| {
                                if d > 0.0 && d.is_finite() {
                                    (d as f64 * 1000.0).round().clamp(1.0, 65535.0) as u16
                                } else {
                                    0
                                }
                            }),
                            w,
                            h,
                        ),
                        other => {
                            return Err(ErrorInfo::new(
                                ErrorCode::InvalidValue,
                                format!("unknown pass '{other}'"),
                            ))
                        }
                    }
                    .map_err(|e| ErrorInfo::new(ErrorCode::Internal, format!("PNG encode: {e}")))?;
                    images.push(RenderedImage {
                        camera: cam_id.clone(),
                        frame,
                        pass: pass.clone(),
                        png,
                        // Object info once per view, on its first image.
                        objects: if pi == 0 {
                            std::mem::take(&mut objects)
                        } else {
                            Vec::new()
                        },
                    });
                }
            }
        }
        self.trim_cache(scene);
        Ok(images)
    }

    fn upload_meshes(&mut self, scene: &Scene) {
        for asset in scene.meshes.values() {
            if self.meshes.contains_key(&asset.hash) {
                continue;
            }
            let dm = asset.mesh.to_draw_mesh();
            let verts: Vec<Vertex> = (0..dm.positions.len())
                .map(|i| Vertex {
                    position: dm.positions[i],
                    normal: dm.normals[i],
                    uv: dm.uvs[i],
                })
                .collect();
            // wgpu rejects empty buffers; a degenerate mesh still gets one dummy entry.
            let vbytes: &[u8] = if verts.is_empty() {
                &[0; std::mem::size_of::<Vertex>()]
            } else {
                bytemuck::cast_slice(&verts)
            };
            let ibytes: &[u8] = if dm.indices.is_empty() {
                &[0; 4]
            } else {
                bytemuck::cast_slice(&dm.indices)
            };
            let vertices = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh vertices"),
                    contents: vbytes,
                    usage: wgpu::BufferUsages::VERTEX,
                });
            let indices = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh indices"),
                    contents: ibytes,
                    usage: wgpu::BufferUsages::INDEX,
                });
            self.meshes.insert(
                asset.hash.clone(),
                GpuMesh {
                    vertices,
                    indices,
                    index_count: dm.indices.len() as u32,
                },
            );
        }
    }

    fn trim_cache(&mut self, scene: &Scene) {
        if self.meshes.len() <= MESH_CACHE_SOFT_LIMIT {
            return;
        }
        let live: HashSet<&str> = scene.meshes.values().map(|m| m.hash.as_str()).collect();
        self.meshes.retain(|k, _| live.contains(k.as_str()));
    }

    fn draw(
        &self,
        t: &Targets,
        uniform: &FrameUniform,
        batches: &[Batch],
        instances: &[Instance],
    ) -> Result<Readback, ErrorInfo> {
        let dev = &self.device;
        let ubuf = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("frame"),
            contents: bytemuck::bytes_of(uniform),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &self.frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ubuf.as_entire_binding(),
            }],
        });
        let ibuf = (!instances.is_empty()).then(|| {
            dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("instances"),
                contents: bytemuck::cast_slice(instances),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });

        let mut enc = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let bg = BACKGROUND;
            let attach = |view, clear| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("forward"),
                color_attachments: &[
                    attach(
                        &t.color_view,
                        wgpu::Color {
                            r: bg[0],
                            g: bg[1],
                            b: bg[2],
                            a: 1.0,
                        },
                    ),
                    attach(&t.id_view, wgpu::Color::TRANSPARENT),
                    attach(&t.depth_out_view, wgpu::Color::TRANSPARENT),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth_view,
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
            if let Some(ibuf) = &ibuf {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &bind, &[]);
                pass.set_vertex_buffer(1, ibuf.slice(..));
                for b in batches {
                    let Some(m) = self.meshes.get(&b.mesh_hash) else {
                        continue;
                    };
                    if m.index_count == 0 {
                        continue;
                    }
                    pass.set_vertex_buffer(0, m.vertices.slice(..));
                    pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..m.index_count, 0, b.first..b.first + b.count);
                }
            }
        }
        t.copy_out(&mut enc);
        self.queue.submit([enc.finish()]);
        t.read(&self.device)
            .map_err(|msg| ErrorInfo::new(ErrorCode::GpuUnavailable, msg))
    }
}

/// Offscreen render targets and their readback buffers for one image size.
struct Targets {
    w: u32,
    h: u32,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    id: wgpu::Texture,
    id_view: wgpu::TextureView,
    depth_out: wgpu::Texture,
    depth_out_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    /// One staging buffer for all three targets; each lives at its own offset.
    staging: wgpu::Buffer,
    /// Bytes per padded row (all targets are 4 bytes per pixel).
    row: u32,
}

impl Targets {
    fn new(dev: &wgpu::Device, w: u32, h: u32) -> Targets {
        let tex = |label, format, usage| {
            dev.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let out = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let color = tex("color", COLOR_FORMAT, out);
        let id = tex("object_id", ID_FORMAT, out);
        let depth_out = tex("depth_out", DEPTH_OUT_FORMAT, out);
        let depth = tex(
            "depth",
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let row = (w * 4).div_ceil(align) * align;
        let staging = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: row as u64 * h as u64 * 3,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Targets {
            w,
            h,
            color_view: color.create_view(&Default::default()),
            id_view: id.create_view(&Default::default()),
            depth_out_view: depth_out.create_view(&Default::default()),
            depth_view: depth.create_view(&Default::default()),
            color,
            id,
            depth_out,
            staging,
            row,
        }
    }

    fn plane(&self) -> u64 {
        self.row as u64 * self.h as u64
    }

    fn copy_out(&self, enc: &mut wgpu::CommandEncoder) {
        for (i, tex) in [&self.color, &self.id, &self.depth_out]
            .into_iter()
            .enumerate()
        {
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: i as u64 * self.plane(),
                        bytes_per_row: Some(self.row),
                        rows_per_image: Some(self.h),
                    },
                },
                wgpu::Extent3d {
                    width: self.w,
                    height: self.h,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn read(&self, dev: &wgpu::Device) -> Result<Readback, String> {
        let slice = self.staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        dev.poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("GPU wait failed: {e}"))?;
        rx.recv()
            .map_err(|_| "GPU readback was dropped".to_owned())?
            .map_err(|e| format!("GPU readback failed: {e}"))?;
        let data = slice
            .get_mapped_range()
            .map_err(|e| format!("GPU readback failed: {e}"))?;
        let tight = (self.w * 4) as usize;
        let mut planes: [Vec<u8>; 3] = Default::default();
        for (i, out) in planes.iter_mut().enumerate() {
            out.reserve(tight * self.h as usize);
            let base = i * self.plane() as usize;
            for y in 0..self.h as usize {
                let start = base + y * self.row as usize;
                out.extend_from_slice(&data[start..start + tight]);
            }
        }
        drop(data);
        self.staging.unmap();
        let [color, ids, depth] = planes;
        Ok(Readback {
            color,
            ids: bytemuck::pod_collect_to_vec(&ids),
            depth: bytemuck::pod_collect_to_vec(&depth),
        })
    }
}

struct Readback {
    /// RGBA8, tightly packed rows.
    color: Vec<u8>,
    ids: Vec<u32>,
    depth: Vec<f32>,
}

/// One instanced draw: `count` instances of one mesh from `first`.
struct Batch {
    mesh_hash: String,
    first: u32,
    count: u32,
}

/// Effectively visible nodes with a mesh, in scene order. Index + 1 is the object ID.
fn drawable_nodes(scene: &Scene) -> Vec<String> {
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

fn build_instances(scene: &Scene, pose: &Pose, draw_ids: &[String]) -> (Vec<Batch>, Vec<Instance>) {
    let default_material = engine3d_scene::Material::default();
    // Group by mesh so each mesh is one instanced draw; BTreeMap keeps the order stable.
    let mut groups: BTreeMap<&str, Vec<Instance>> = BTreeMap::new();
    for (i, id) in draw_ids.iter().enumerate() {
        let node = &scene.nodes[id];
        let asset = &scene.meshes[node.mesh.as_deref().unwrap_or_default()];
        let mat = node
            .material
            .as_ref()
            .and_then(|m| scene.materials.get(m))
            .map(|m| &**m)
            .unwrap_or(&default_material);
        let world = pose.world.get(id).copied().unwrap_or(DMat4::IDENTITY);
        let m3 = DMat3::from_mat4(world);
        let det = m3.determinant();
        let nm = if det.abs() > 1e-300 {
            m3.inverse().transpose()
        } else {
            DMat3::IDENTITY
        };
        let c = mat.base_color;
        let e = mat.emissive;
        groups
            .entry(asset.hash.as_str())
            .or_default()
            .push(Instance {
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
                    0.0,
                ],
                emissive: [e[0] as f32, e[1] as f32, e[2] as f32, 0.0],
                object_id: i as u32 + 1,
                _pad: [0; 3],
            });
    }
    let mut batches = Vec::with_capacity(groups.len());
    let mut instances = Vec::with_capacity(draw_ids.len());
    for (hash, list) in groups {
        batches.push(Batch {
            mesh_hash: hash.to_owned(),
            first: instances.len() as u32,
            count: list.len() as u32,
        });
        instances.extend(list);
    }
    (batches, instances)
}

fn frame_uniform(scene: &Scene, view_proj: DMat4, view: DMat4, eye: DVec3) -> FrameUniform {
    let mut lights: Vec<(DVec3, [f64; 3], f64)> = scene
        .lights
        .values()
        .map(|l| match &**l {
            Light::Directional {
                direction,
                lux,
                color,
                ..
            } => (
                DVec3::from_array(*direction).normalize_or(DVec3::NEG_Y),
                *color,
                *lux,
            ),
        })
        .filter(|(_, _, lux)| *lux > 0.0)
        .collect();
    // Keep the strongest lights if there are more than the shader handles.
    lights.sort_by(|a, b| b.2.total_cmp(&a.2));
    lights.truncate(MAX_LIGHTS);
    if lights.is_empty() {
        lights.push((
            DVec3::new(0.45, -0.8, -0.4).normalize(),
            [1.0, 0.98, 0.95],
            1.0,
        ));
    }
    let exposure = KEY_BRIGHTNESS / lights[0].2;
    let mut u = FrameUniform::zeroed();
    u.view_proj = view_proj.as_mat4().to_cols_array_2d();
    u.view = view.as_mat4().to_cols_array_2d();
    u.camera_pos = eye.as_vec3().extend(1.0).to_array();
    for (i, (dir, color, lux)) in lights.iter().enumerate() {
        u.light_dir[i] = dir.as_vec3().extend(0.0).to_array();
        let s = lux * exposure;
        u.light_color[i] = [
            (color[0] * s) as f32,
            (color[1] * s) as f32,
            (color[2] * s) as f32,
            0.0,
        ];
    }
    u.sky = [0.55, 0.6, 0.68, 0.0];
    u.ground = [0.12, 0.11, 0.10, 0.0];
    u.counts = [lights.len() as u32, 0, 0, 0];
    u
}

/// Per drawn node: visible pixel count from the ID buffer and projected world bounds.
fn visible_objects(
    scene: &Scene,
    pose: &Pose,
    draw_ids: &[String],
    ids: &[u32],
    view_proj: DMat4,
    w: u32,
    h: u32,
) -> Vec<VisibleObject> {
    let mut counts = vec![0u64; draw_ids.len() + 1];
    for &v in ids {
        if let Some(c) = counts.get_mut(v as usize) {
            *c += 1;
        }
    }
    draw_ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let bounds = pose.node_bounds(scene, id).unwrap_or(Aabb::EMPTY);
            let (projected_bounds, clipped) = project_bounds(&bounds, view_proj, w, h);
            VisibleObject {
                node: id.clone(),
                object_id: i as u32 + 1,
                visible_pixels: counts[i + 1],
                projected_bounds,
                clipped,
            }
        })
        .collect()
}

/// Pixel-space bounds `[xmin, ymin, xmax, ymax]` (y down) of an AABB's corners. Corners
/// behind the near plane are skipped and mark the result clipped.
fn project_bounds(b: &Aabb, view_proj: DMat4, w: u32, h: u32) -> ([f64; 4], bool) {
    if b.is_empty() {
        return ([0.0; 4], true);
    }
    let (wf, hf) = (w as f64, h as f64);
    let mut out = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let mut clipped = false;
    let mut any = false;
    for c in b.corners() {
        let p: DVec4 = view_proj * c.extend(1.0);
        if p.w <= 1e-9 || p.z < 0.0 {
            clipped = true;
            continue;
        }
        any = true;
        let x = (p.x / p.w * 0.5 + 0.5) * wf;
        let y = (0.5 - p.y / p.w * 0.5) * hf;
        out[0] = out[0].min(x);
        out[1] = out[1].min(y);
        out[2] = out[2].max(x);
        out[3] = out[3].max(y);
    }
    if !any {
        return ([0.0; 4], true);
    }
    if out[0] < 0.0 || out[1] < 0.0 || out[2] > wf || out[3] > hf {
        clipped = true;
    }
    (out.map(|v| (v * 1000.0).round() / 1000.0), clipped)
}

fn encode_rgb8(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, png::EncodingError> {
    let rgb: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    encode(&rgb, w, h, png::ColorType::Rgb, png::BitDepth::Eight)
}

fn encode_gray16(
    values: impl Iterator<Item = u16>,
    w: u32,
    h: u32,
) -> Result<Vec<u8>, png::EncodingError> {
    // PNG stores 16-bit samples big-endian.
    let bytes: Vec<u8> = values.flat_map(u16::to_be_bytes).collect();
    encode(
        &bytes,
        w,
        h,
        png::ColorType::Grayscale,
        png::BitDepth::Sixteen,
    )
}

fn encode(
    data: &[u8],
    w: u32,
    h: u32,
    color: png::ColorType,
    depth: png::BitDepth,
) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(depth);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header()?;
        writer.write_image_data(data)?;
        writer.finish()?;
    }
    Ok(out)
}
