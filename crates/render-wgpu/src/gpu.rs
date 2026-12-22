//! Device, pipelines and GPU resource caches.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use engine3d_geometry::DrawMesh;
use engine3d_scene::Scene;
use wgpu::util::DeviceExt;

use crate::textures::{decode_png, mip_chain, SmallTexture};
use crate::AdapterSummary;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub const ID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
pub const DEPTH_OUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const SHADOW_SIZE: u32 = 2048;
/// Lights in a frame; each point or spot light among them can cast shadows.
pub const MAX_LIGHTS: usize = 16;
/// Face size of a point or spot light's cube shadow map.
pub const POINT_SHADOW_SIZE: u32 = 512;
/// Reflection probes per frame, their face size and format (linear HDR).
pub const MAX_PROBES: usize = 4;
pub const PROBE_SIZE: u32 = 128;
pub const PROBE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Joint matrices one skinned draw can read: the uniform binding is 256 x 64 bytes = 16 KiB,
/// the smallest uniform binding every adapter supports.
pub const PALETTE_JOINTS: usize = 256;
pub const PALETTE_BYTES: u64 = (PALETTE_JOINTS * 64) as u64;
/// Cache entries kept when no scene uses them any more.
const CACHE_SOFT_LIMIT: usize = 512;

/// Texture slots in bind-group order, and whether each is sRGB.
pub const SLOTS: [(&str, bool); 6] = [
    ("base_color", true),
    ("normal", false),
    ("roughness", false),
    ("metallic_roughness", false),
    ("occlusion", false),
    ("emissive", true),
];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Instance {
    pub model: [[f32; 4]; 4],
    pub normal: [[f32; 4]; 3],
    pub base_color: [f32; 4],
    pub params: [f32; 4],
    pub emissive: [f32; 4],
    pub object_id: u32,
    pub _pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct FrameUniform {
    pub view_proj: [[f32; 4]; 4],
    pub view: [[f32; 4]; 4],
    pub light_view_proj: [[f32; 4]; 4],
    pub camera_pos: [f32; 4],
    pub light_dir: [[f32; 4]; MAX_LIGHTS],
    pub light_color: [[f32; 4]; MAX_LIGHTS],
    pub env: [f32; 4],
    pub shadow: [f32; 4],
    pub counts: [u32; 4],
    pub probes: [[f32; 4]; MAX_PROBES],
    /// Point and spot light shadows: near, far, bulb radius in metres (0: hard edges),
    /// cube in the shadow array + 1 (0: no shadow).
    pub light_shadow: [[f32; 4]; MAX_LIGHTS],
    /// Spot lights: cone axis (unit, xyz) and cosine of the outer half-angle (w).
    pub light_axis: [[f32; 4]; MAX_LIGHTS],
    /// Spot lights: x = cosine of the inner half-angle.
    pub light_inner: [[f32; 4]; MAX_LIGHTS],
    /// Traced bounced light: x = pixels per texel of its image (0: off).
    pub gi: [f32; 4],
}

/// Per draw vertex: four joint indices and four weights.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct SkinVertex {
    pub joints: [u32; 4],
    pub weights: [f32; 4],
}

pub struct GpuMesh {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub index_count: u32,
    /// What was uploaded, for tracing light and to expand skin weights.
    pub draw: Arc<DrawMesh>,
}

struct GpuTexture {
    linear: wgpu::TextureView,
    srgb: wgpu::TextureView,
    small: Arc<SmallTexture>,
}

/// Joints and weights of each draw vertex of a skinned mesh.
pub fn skin_vertices(mesh: &DrawMesh, skin: &engine3d_scene::Skin) -> Vec<SkinVertex> {
    mesh.source_vertex
        .iter()
        .map(|&v| SkinVertex {
            joints: skin.joint_indices[v as usize].map(u32::from),
            weights: skin.weights[v as usize],
        })
        .collect()
}

/// One view's traced light on the GPU.
pub struct GiTextures {
    light: wgpu::TextureView,
    surface: wgpu::TextureView,
}

impl GiTextures {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, image: &crate::gi::Image) -> Self {
        let upload = |data: &[[f32; 4]]| {
            device
                .create_texture_with_data(
                    queue,
                    &wgpu::TextureDescriptor {
                        label: Some("bounced light"),
                        size: wgpu::Extent3d {
                            width: image.width,
                            height: image.height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba32Float,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    bytemuck::cast_slice(data),
                )
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        Self {
            light: upload(&image.light),
            surface: upload(&image.surface),
        }
    }
}

/// Per-call counters reported in `RenderStats`.
#[derive(Default)]
pub struct CacheCounts {
    pub mesh_uploads: usize,
    pub mesh_hits: usize,
    pub texture_uploads: usize,
    pub texture_hits: usize,
}

pub struct Gpu {
    pub adapter: AdapterSummary,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub color_pipeline: wgpu::RenderPipeline,
    pub id_pipeline: wgpu::RenderPipeline,
    pub shadow_pipeline: wgpu::RenderPipeline,
    /// Skinned variants: an extra per-vertex buffer (joints, weights) and the joint palette
    /// in bind group 2 with a dynamic offset per draw.
    pub color_skin_pipeline: wgpu::RenderPipeline,
    pub id_skin_pipeline: wgpu::RenderPipeline,
    pub shadow_skin_pipeline: wgpu::RenderPipeline,
    /// Reflection probe faces: linear HDR, single-sampled.
    pub probe_pipeline: wgpu::RenderPipeline,
    pub probe_skin_pipeline: wgpu::RenderPipeline,
    /// Per probe: the cube view for shading and its six face views to render into.
    pub probe_cubes: Vec<wgpu::TextureView>,
    pub probe_faces: Vec<[wgpu::TextureView; 6]>,
    pub probe_depth: wgpu::TextureView,
    /// Empty cube (alpha 0) bound while probes are off or being rendered.
    probe_dummy: wgpu::TextureView,
    probe_sampler: wgpu::Sampler,
    pub palette_layout: wgpu::BindGroupLayout,
    /// Skin vertex buffers by `mesh hash:weights hash`.
    pub skin_buffers: HashMap<String, wgpu::Buffer>,
    pub uniform_align: u64,
    pub frame_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    material_sampler: wgpu::Sampler,
    shadow_sampler: wgpu::Sampler,
    /// Reads raw depths from the cube shadow map.
    depth_sampler: wgpu::Sampler,
    pub shadow_view: wgpu::TextureView,
    /// Dummy shadow map bound when the shadow map is being written.
    pub shadow_dummy_view: wgpu::TextureView,
    /// Point and spot light shadow maps, and an empty one bound while they are drawn.
    pub lamp_shadows: LampShadows,
    lamp_shadows_dummy: LampShadows,
    white: GpuTexture,
    flat_normal: GpuTexture,
    pub meshes: HashMap<String, GpuMesh>,
    textures: HashMap<String, GpuTexture>,
    materials: HashMap<String, wgpu::BindGroup>,
    /// Key of the scene state the shadow map currently holds.
    shadow_key: std::sync::Mutex<Option<blake3::Hash>>,
    pub max_dim: u32,
    pub samples: u32,
    /// Unit floor quad (x, z in -1..1 at y = 0, normal +Y) for `ground: true`.
    pub ground: GpuMesh,
    gi_dummy: GiTextures,
}

/// Cube shadow maps of point and spot lights, in one array.
pub struct LampShadows {
    cubes: wgpu::TextureView,
    /// Per cube: its six faces, for drawing.
    pub faces: Vec<[wgpu::TextureView; 6]>,
    /// Per cube: key of the light and casters it holds.
    keys: std::sync::Mutex<Vec<Option<blake3::Hash>>>,
}

impl LampShadows {
    fn new(device: &wgpu::Device, size: u32, count: usize) -> LampShadows {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lamp shadows"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6 * count as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::CubeArray),
        });
        let face = |layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        LampShadows {
            cubes: texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::CubeArray),
                ..Default::default()
            }),
            faces: (0..count as u32)
                .map(|c| std::array::from_fn(|f| face(c * 6 + f as u32)))
                .collect(),
            keys: std::sync::Mutex::new(vec![None; count]),
        }
    }

    /// Give each key a cube: the one that already holds it, else one no key here holds.
    /// Returns (cube, needs drawing) per key; the cubes count as drawn from now on.
    pub fn assign(&self, wanted: &[blake3::Hash]) -> Vec<(usize, bool)> {
        assign_cubes(
            &mut self.keys.lock().unwrap_or_else(|e| e.into_inner()),
            wanted,
        )
    }
}

fn assign_cubes(held: &mut [Option<blake3::Hash>], wanted: &[blake3::Hash]) -> Vec<(usize, bool)> {
    let mut taken = vec![false; held.len()];
    let kept: Vec<Option<usize>> = wanted
        .iter()
        .map(|k| {
            let c = (0..held.len()).find(|&c| !taken[c] && held[c] == Some(*k))?;
            taken[c] = true;
            Some(c)
        })
        .collect();
    kept.into_iter()
        .zip(wanted)
        .map(|(kept, k)| match kept {
            Some(c) => (c, false),
            None => {
                let c = taken
                    .iter()
                    .position(|t| !t)
                    .expect("a cube for every lamp");
                taken[c] = true;
                held[c] = Some(*k);
                (c, true)
            }
        })
        .collect()
}

impl Gpu {
    pub fn new() -> Result<Gpu, String> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let request = |fallback| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: fallback,
                compatible_surface: None,
                apply_limit_buckets: false,
            }))
        };
        let adapter = request(false)
            .or_else(|_| request(true))
            .map_err(|e| format!("no GPU adapter found: {e}"))?;
        let info = adapter.get_info();
        let flags = adapter.get_downlevel_capabilities().flags;
        if !flags.contains(wgpu::DownlevelFlags::CUBE_ARRAY_TEXTURES) {
            return Err(format!(
                "GPU '{}' has no cube array textures, which lamp shadows need",
                info.name
            ));
        }
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("engine3d"),
            required_limits: limits.clone(),
            ..Default::default()
        }))
        .map_err(|e| format!("GPU device request failed on '{}': {e}", info.name))?;
        let x4 = |f| {
            adapter
                .get_texture_format_features(f)
                .flags
                .sample_count_supported(4)
        };
        let samples = if x4(COLOR_FORMAT) && x4(DEPTH_FORMAT) {
            4
        } else {
            1
        };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("engine3d forward"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let texture = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding, kind| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(kind),
            count: None,
        };
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let cube = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: float,
                view_dimension: wgpu::TextureViewDimension::Cube,
                multisampled: false,
            },
            count: None,
        };
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                uniform(0),
                texture(1, wgpu::TextureSampleType::Depth),
                sampler(2, wgpu::SamplerBindingType::Comparison),
                cube(3),
                cube(4),
                cube(5),
                cube(6),
                sampler(7, wgpu::SamplerBindingType::Filtering),
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::CubeArray,
                        multisampled: false,
                    },
                    count: None,
                },
                sampler(9, wgpu::SamplerBindingType::NonFiltering),
                texture(10, wgpu::TextureSampleType::Float { filterable: false }),
                texture(11, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material"),
            entries: &[
                texture(0, float),
                texture(1, float),
                texture(2, float),
                texture(3, float),
                texture(4, float),
                texture(5, float),
                sampler(6, wgpu::SamplerBindingType::Filtering),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("forward"),
            bind_group_layouts: &[Some(&frame_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow"),
            bind_group_layouts: &[Some(&frame_layout)],
            immediate_size: 0,
        });
        let palette_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("palette"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(PALETTE_BYTES),
                },
                count: None,
            }],
        });
        let skin_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("forward skinned"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&material_layout),
                Some(&palette_layout),
            ],
            immediate_size: 0,
        });
        let shadow_skin_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow skinned"),
            bind_group_layouts: &[Some(&frame_layout), None, Some(&palette_layout)],
            immediate_size: 0,
        });
        let vertex_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
        let instance_attrs = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
            7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
            10 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Uint32
        ];
        let skin_attrs = wgpu::vertex_attr_array![14 => Uint32x4, 15 => Float32x4];
        let vertex_buffer = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &vertex_attrs,
        };
        let instance_buffer = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Instance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &instance_attrs,
        };
        let skin_buffer = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<SkinVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &skin_attrs,
        };
        let plain_buffers = [Some(vertex_buffer.clone()), Some(instance_buffer.clone())];
        let skin_buffers = [
            Some(vertex_buffer),
            Some(instance_buffer),
            Some(skin_buffer),
        ];
        // No culling: mirrored transforms and double-sided materials both need it off.
        let primitive = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            ..Default::default()
        };
        let depth = |bias| {
            Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias,
            })
        };
        let pipeline = |label,
                        layout: &wgpu::PipelineLayout,
                        vs,
                        fs: Option<(&str, &[Option<wgpu::ColorTargetState>])>,
                        count,
                        bias| {
            let buffers: &[Option<wgpu::VertexBufferLayout>] =
                if vs == "vs_skin" || vs == "vs_shadow_skin" {
                    &skin_buffers
                } else {
                    &plain_buffers
                };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive,
                depth_stencil: depth(bias),
                multisample: wgpu::MultisampleState {
                    count,
                    ..Default::default()
                },
                fragment: fs.map(|(entry, targets)| wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let color_pipeline = pipeline(
            "color",
            &layout,
            "vs_main",
            Some(("fs_main", &[Some(COLOR_FORMAT.into())])),
            samples,
            Default::default(),
        );
        let id_pipeline = pipeline(
            "ids",
            &layout,
            "vs_main",
            Some((
                "fs_ids",
                &[Some(ID_FORMAT.into()), Some(DEPTH_OUT_FORMAT.into())],
            )),
            1,
            Default::default(),
        );
        let shadow_pipeline = pipeline(
            "shadow",
            &shadow_layout,
            "vs_shadow",
            None,
            1,
            wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 2.0,
                clamp: 0.0,
            },
        );

        let color_skin_pipeline = pipeline(
            "color skinned",
            &skin_layout,
            "vs_skin",
            Some(("fs_main", &[Some(COLOR_FORMAT.into())])),
            samples,
            Default::default(),
        );
        let id_skin_pipeline = pipeline(
            "ids skinned",
            &skin_layout,
            "vs_skin",
            Some((
                "fs_ids",
                &[Some(ID_FORMAT.into()), Some(DEPTH_OUT_FORMAT.into())],
            )),
            1,
            Default::default(),
        );
        let shadow_skin_pipeline = pipeline(
            "shadow skinned",
            &shadow_skin_layout,
            "vs_shadow_skin",
            None,
            1,
            wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 2.0,
                clamp: 0.0,
            },
        );

        let probe_pipeline = pipeline(
            "probe",
            &layout,
            "vs_main",
            Some(("fs_probe", &[Some(PROBE_FORMAT.into())])),
            1,
            Default::default(),
        );
        let probe_skin_pipeline = pipeline(
            "probe skinned",
            &skin_layout,
            "vs_skin",
            Some(("fs_probe", &[Some(PROBE_FORMAT.into())])),
            1,
            Default::default(),
        );
        let cube_tex = |size| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("reflection probe"),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 6,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: PROBE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: Some(wgpu::TextureViewDimension::Cube),
            })
        };
        let cube_view = |t: &wgpu::Texture| {
            t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            })
        };
        let mut probe_cubes = Vec::new();
        let mut probe_faces = Vec::new();
        for _ in 0..MAX_PROBES {
            let t = cube_tex(PROBE_SIZE);
            probe_cubes.push(cube_view(&t));
            probe_faces.push(std::array::from_fn(|f| {
                t.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: f as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            }));
        }
        let dummy = cube_tex(1);
        // Clear the dummy to transparent once so it reads as "nothing drawn".
        {
            let mut enc = device.create_command_encoder(&Default::default());
            for f in 0..6 {
                let v = dummy.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: f,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("probe dummy clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &v,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            queue.submit([enc.finish()]);
        }
        let probe_dummy = cube_view(&dummy);
        let probe_depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("probe depth"),
                size: wgpu::Extent3d {
                    width: PROBE_SIZE,
                    height: PROBE_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let probe_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("probe"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let material_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let depth_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow depth"),
            ..Default::default()
        });
        let shadow_tex = |size| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shadow map"),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let shadow_view = shadow_tex(SHADOW_SIZE).create_view(&Default::default());
        let shadow_dummy_view = shadow_tex(1).create_view(&Default::default());
        let lamp_shadows = LampShadows::new(&device, POINT_SHADOW_SIZE, 1);
        let lamp_shadows_dummy = LampShadows::new(&device, 1, 1);

        let ground = {
            let v = |x: f32, z: f32| Vertex {
                position: [x, 0.0, z],
                normal: [0.0, 1.0, 0.0],
                uv: [(x + 1.0) * 0.5, (z + 1.0) * 0.5],
            };
            let verts = [v(-1.0, -1.0), v(-1.0, 1.0), v(1.0, 1.0), v(1.0, -1.0)];
            let idx: [u32; 6] = [0, 1, 2, 0, 2, 3];
            GpuMesh {
                vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("ground vertices"),
                    contents: bytemuck::cast_slice(&verts),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
                indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("ground indices"),
                    contents: bytemuck::cast_slice(&idx),
                    usage: wgpu::BufferUsages::INDEX,
                }),
                index_count: 6,
                draw: Arc::new(DrawMesh {
                    positions: verts.iter().map(|v| v.position).collect(),
                    normals: verts.iter().map(|v| v.normal).collect(),
                    uvs: verts.iter().map(|v| v.uv).collect(),
                    indices: idx.to_vec(),
                    triangle_face: Vec::new(),
                    source_vertex: Vec::new(),
                }),
            }
        };
        let gi_dummy = GiTextures::new(
            &device,
            &queue,
            &crate::gi::Image {
                width: 1,
                height: 1,
                light: vec![[0.0; 4]],
                surface: vec![[0.0; 4]],
            },
        );
        let mut gpu = Gpu {
            adapter: AdapterSummary {
                name: info.name.clone(),
                backend: format!("{:?}", info.backend),
                device_type: format!("{:?}", info.device_type),
                driver: format!("{} {}", info.driver, info.driver_info)
                    .trim()
                    .to_owned(),
            },
            white: upload_mips(&device, &queue, &[255; 4], 1, 1),
            flat_normal: upload_mips(&device, &queue, &[128, 128, 255, 255], 1, 1),
            device,
            queue,
            color_pipeline,
            id_pipeline,
            shadow_pipeline,
            color_skin_pipeline,
            id_skin_pipeline,
            shadow_skin_pipeline,
            probe_pipeline,
            probe_skin_pipeline,
            probe_cubes,
            probe_faces,
            probe_depth,
            probe_dummy,
            probe_sampler,
            palette_layout,
            skin_buffers: HashMap::new(),
            uniform_align: limits.min_uniform_buffer_offset_alignment as u64,
            frame_layout,
            material_layout,
            material_sampler,
            shadow_sampler,
            depth_sampler,
            shadow_view,
            shadow_dummy_view,
            lamp_shadows,
            lamp_shadows_dummy,
            meshes: HashMap::new(),
            textures: HashMap::new(),
            materials: HashMap::new(),
            shadow_key: std::sync::Mutex::new(None),
            max_dim: limits.max_texture_dimension_2d,
            samples,
            ground,
            gi_dummy,
        };
        // Warm the default material so the first draw does not pay for it.
        gpu.material_bind_group(
            &Scene::default(),
            &BTreeMap::new(),
            &mut CacheCounts::default(),
        )
        .map_err(|e| format!("default material: {e}"))?;
        Ok(gpu)
    }

    pub fn frame_bind_group(
        &self,
        uniform: &FrameUniform,
        shadow: &wgpu::TextureView,
        probes: bool,
        lamp_shadows: bool,
        gi: Option<&GiTextures>,
    ) -> wgpu::BindGroup {
        let gi = gi.unwrap_or(&self.gi_dummy);
        let probe = |i: usize| {
            wgpu::BindingResource::TextureView(if probes {
                &self.probe_cubes[i]
            } else {
                &self.probe_dummy
            })
        };
        let buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("frame"),
                contents: bytemuck::bytes_of(uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &self.frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(shadow),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: probe(0),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: probe(1),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: probe(2),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: probe(3),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(&self.probe_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(if lamp_shadows {
                        &self.lamp_shadows.cubes
                    } else {
                        &self.lamp_shadows_dummy.cubes
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Sampler(&self.depth_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(&gi.light),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(&gi.surface),
                },
            ],
        })
    }

    /// Small copy of a cached texture.
    pub fn small_texture(&self, hash: &str) -> Option<Arc<SmallTexture>> {
        self.textures.get(hash).map(|t| Arc::clone(&t.small))
    }

    /// Upload every mesh drawn nodes use that is not cached yet.
    pub fn upload_meshes<'a>(
        &mut self,
        scene: &Scene,
        hashes: impl IntoIterator<Item = &'a str>,
        counts: &mut CacheCounts,
    ) {
        let wanted: HashSet<&str> = hashes.into_iter().collect();
        for asset in scene.meshes.values() {
            if !wanted.contains(asset.hash.as_str()) {
                continue;
            }
            if self.meshes.contains_key(&asset.hash) {
                counts.mesh_hits += 1;
                continue;
            }
            counts.mesh_uploads += 1;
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
                    draw: Arc::new(dm),
                },
            );
        }
    }

    /// Upload the per-draw-vertex joints and weights of `skin` on `mesh_hash` (the mesh
    /// must be uploaded already). Returns the cache key.
    pub fn upload_skin(&mut self, mesh_hash: &str, skin: &engine3d_scene::Skin) -> String {
        let key = format!("{mesh_hash}:{}", skin.weights_hash);
        if self.skin_buffers.contains_key(&key) {
            return key;
        }
        let Some(mesh) = self.meshes.get(mesh_hash) else {
            return key;
        };
        let mut data = skin_vertices(&mesh.draw, skin);
        if data.is_empty() {
            data.push(SkinVertex::zeroed());
        }
        let buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("skin vertices"),
                contents: bytemuck::cast_slice(&data),
                usage: wgpu::BufferUsages::VERTEX,
            });
        self.skin_buffers.insert(key.clone(), buf);
        key
    }

    /// Bind group over a frame's palette buffer; draws pick their palette by dynamic offset.
    pub fn palette_bind_group(&self, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("palette"),
            layout: &self.palette_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(PALETTE_BYTES),
                }),
            }],
        })
    }

    /// Bind group for a material's texture set (`slot -> texture ID`), uploading
    /// textures on first use. Keyed by texture content, so identical sets share one.
    pub fn material_bind_group(
        &mut self,
        scene: &Scene,
        slots: &BTreeMap<String, String>,
        counts: &mut CacheCounts,
    ) -> Result<String, String> {
        let key = material_key(scene, slots);
        if self.materials.contains_key(&key) {
            // Every texture of a cached set is itself cached.
            counts.texture_hits += SLOTS
                .iter()
                .filter(|(slot, _)| {
                    slots
                        .get(*slot)
                        .is_some_and(|id| scene.textures.contains_key(id))
                })
                .count();
            return Ok(key);
        }
        for (slot, _) in SLOTS {
            let Some(tex) = slots.get(slot).and_then(|id| scene.textures.get(id)) else {
                continue;
            };
            if self.textures.contains_key(&tex.hash) {
                counts.texture_hits += 1;
                continue;
            }
            counts.texture_uploads += 1;
            let (w, h, rgba) = decode_png(&tex.bytes)?;
            let gt = upload_mips(&self.device, &self.queue, &rgba, w, h);
            self.textures.insert(tex.hash.clone(), gt);
        }
        let mut views: Vec<&wgpu::TextureView> = Vec::with_capacity(SLOTS.len());
        for (slot, srgb) in SLOTS {
            let gt = match slots.get(slot).and_then(|id| scene.textures.get(id)) {
                Some(tex) => &self.textures[&tex.hash],
                None if slot == "normal" => &self.flat_normal,
                None => &self.white,
            };
            views.push(if srgb { &gt.srgb } else { &gt.linear });
        }
        let mut entries: Vec<wgpu::BindGroupEntry> = views
            .iter()
            .enumerate()
            .map(|(i, v)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: wgpu::BindingResource::TextureView(v),
            })
            .collect();
        entries.push(wgpu::BindGroupEntry {
            binding: 6,
            resource: wgpu::BindingResource::Sampler(&self.material_sampler),
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material"),
            layout: &self.material_layout,
            entries: &entries,
        });
        self.materials.insert(key.clone(), bg);
        Ok(key)
    }

    pub fn shadow_key_matches(&self, key: &blake3::Hash) -> bool {
        *self.shadow_key.lock().unwrap_or_else(|e| e.into_inner()) == Some(*key)
    }

    pub fn set_shadow_key(&self, key: blake3::Hash) {
        *self.shadow_key.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
    }

    /// Make room for the shadow maps of `count` lamps.
    pub fn reserve_lamp_shadows(&mut self, count: usize) {
        if count > self.lamp_shadows.faces.len() {
            self.lamp_shadows = LampShadows::new(&self.device, POINT_SHADOW_SIZE, count);
        }
    }

    pub fn material(&self, key: &str) -> Option<&wgpu::BindGroup> {
        self.materials.get(key)
    }

    /// Drop cached resources the current scene no longer uses, once caches grow large.
    pub fn trim(&mut self, scene: &Scene) {
        if self.meshes.len() > CACHE_SOFT_LIMIT {
            let live: HashSet<&str> = scene.meshes.values().map(|m| m.hash.as_str()).collect();
            self.meshes.retain(|k, _| live.contains(k.as_str()));
        }
        if self.skin_buffers.len() > CACHE_SOFT_LIMIT {
            let live: HashSet<&str> = scene
                .skins
                .values()
                .map(|s| s.weights_hash.as_str())
                .collect();
            self.skin_buffers
                .retain(|k, _| k.split(':').nth(1).is_some_and(|w| live.contains(w)));
        }
        if self.textures.len() > CACHE_SOFT_LIMIT || self.materials.len() > CACHE_SOFT_LIMIT {
            let live: HashSet<&str> = scene.textures.values().map(|t| t.hash.as_str()).collect();
            self.textures.retain(|k, _| live.contains(k.as_str()));
            let keys: HashSet<String> = scene
                .materials
                .values()
                .map(|m| material_key(scene, &m.textures))
                .collect();
            self.materials
                .retain(|k, _| k.is_empty() || keys.contains(k));
        }
    }
}

/// Cache key of a texture set: slot names with texture content hashes. Empty when the
/// material has no textures.
pub fn material_key(scene: &Scene, slots: &BTreeMap<String, String>) -> String {
    let mut key = String::new();
    for (slot, _) in SLOTS {
        if let Some(tex) = slots.get(slot).and_then(|id| scene.textures.get(id)) {
            key.push_str(slot);
            key.push('=');
            key.push_str(&tex.hash);
            key.push(';');
        }
    }
    key
}

fn texture_desc(w: u32, h: u32, mips: u32) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some("material texture"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
        texture_binding_view_dimension: None,
    }
}

fn views(tex: &wgpu::Texture, small: SmallTexture) -> GpuTexture {
    GpuTexture {
        small: Arc::new(small),
        linear: tex.create_view(&Default::default()),
        srgb: tex.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
            ..Default::default()
        }),
    }
}

fn upload_mips(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    rgba: &[u8],
    w: u32,
    h: u32,
) -> GpuTexture {
    let chain = mip_chain(rgba, w, h);
    let tex = device.create_texture(&texture_desc(w, h, chain.len() as u32));
    for (level, (mw, mh, data)) in chain.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mw * 4),
                rows_per_image: Some(*mh),
            },
            wgpu::Extent3d {
                width: *mw,
                height: *mh,
                depth_or_array_layers: 1,
            },
        );
    }
    views(&tex, SmallTexture::new(rgba, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lamps_keep_their_shadow_cubes_when_others_change() {
        let k = |s: &str| blake3::hash(s.as_bytes());
        let mut held = vec![None; 3];
        let first = assign_cubes(&mut held, &[k("a"), k("b"), k("c")]);
        assert_eq!(first, [(0, true), (1, true), (2, true)]);
        // One lamp moved and the order changed: only that one is drawn, in the free cube.
        let next = assign_cubes(&mut held, &[k("c"), k("b2"), k("a")]);
        assert_eq!(next, [(2, false), (1, true), (0, false)]);
        // Two lamps in the same place each get a cube of their own.
        let same = assign_cubes(&mut held, &[k("a"), k("a")]);
        assert_eq!(same[0], (0, false));
        assert!(same[1].0 != 0 && same[1].1);
    }
}
