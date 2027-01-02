//! Device, pipelines and GPU resource caches.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use bytemuck::{Pod, Zeroable};
use engine3d_geometry::DrawMesh;
use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_scene::model::{Material, TextureAsset};
use engine3d_scene::Scene;
use wgpu::util::DeviceExt;

use crate::textures::{decode_png, mip_chain, FullTexture, SmallTexture, REFLECTED, WHOLE};
use crate::AdapterSummary;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub const ID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
pub const DEPTH_OUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// Of the passes `base_color`, `normal` and `surface`.
pub const LAYER_FORMATS: [wgpu::TextureFormat; 3] = [
    COLOR_FORMAT,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba8Unorm,
];
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const SHADOW_SIZE: u32 = 2048;
/// Directional lights that cast shadows, each with a shadow map of its own.
pub const MAX_SUNS: usize = 4;
/// Finer maps of the strongest sun for what one camera sees: see `prep::fine_maps`.
pub const FINE_MAPS: usize = 3;
/// Shadow maps of directional lights in one picture.
pub const SUN_MAPS: usize = MAX_SUNS + FINE_MAPS;
/// Lights in a frame; each point or spot light among them can cast shadows.
pub const MAX_LIGHTS: usize = 128;
/// Lamps with shadows among them.
pub const MAX_LAMP_SHADOWS: usize = 16;
/// Face size of a point or spot light's cube shadow map.
pub const POINT_SHADOW_SIZE: u32 = 512;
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

/// Leaves let light through; the shader knows them by the sign of the colour.
fn vertices(dm: &DrawMesh, leaf: &[bool]) -> Vec<Vertex> {
    let side = |i: usize, c: f32| match leaf.get(i) {
        Some(true) => -c.max(1.0),
        _ => c,
    };
    (0..dm.positions.len())
        .map(|i| Vertex {
            position: dm.positions[i],
            normal: dm.normals[i],
            color: side(i, dm.colors.get(i).map_or(WHITE, |c| pack_color(*c))),
            uv: dm.uvs[i],
        })
        .collect()
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// sRGB colour, 8 bits a channel (red lowest), as a whole number: a float holds 24 bits
    /// exactly, and no vertex attribute is left to give it one of its own.
    pub color: f32,
    pub uv: [f32; 2],
}

/// `emissive[3]` of hair.
pub const STRANDS: f32 = 0.1;

/// [`Vertex::color`] of white.
pub const WHITE: f32 = 16_777_215.0;

pub fn pack_color(c: [f32; 3]) -> f32 {
    let [r, g, b] = c.map(|v| crate::output::to_srgb(v) as u32);
    (r | g << 8 | b << 16) as f32
}

/// In the place of the alpha cutoff in [`Instance::params`].
pub const BLENDS: f32 = -2.0;

/// Flags in [`Instance::sets`]: not seen by the camera, in reflections, and as a shadow.
pub const UNSEEN: u32 = 1 << 24;
pub const UNMIRRORED: u32 = 1 << 25;
pub const SHADOWLESS: u32 = 1 << 26;

/// Flag in [`Instance::object_id`].
pub const SHINY: u32 = 1 << 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Instance {
    pub model: [[f32; 4]; 4],
    /// The fourth numbers hold the finish. First: coat, its roughness and that of the sheen, 8
    /// bits each as a whole number. Second: colour of the sheen, sRGB in the same way. Third:
    /// how far light travels under the surface, in metres.
    pub normal: [[f32; 4]; 3],
    pub base_color: [f32; 4],
    pub params: [f32; 4],
    pub emissive: [f32; 4],
    /// Bits 0..16: object ID. Bit 16 ([`SHINY`]): has traced reflections. Glass: bits 17..24
    /// hold its reflectance seen face on and 24..32 the share of light it lets through, both
    /// x 255.
    pub object_id: u32,
    /// Share of a thin film, its thickness on top and below in 4 nanometres, and how much
    /// more glass bends blue than red x 50: 8 bits each.
    pub film: u32,
    /// Bits 0..24: which groups of lights shine on it ([`crate::prep::Link`]). Above: what it
    /// is hidden from ([`UNSEEN`] and so on).
    pub sets: u32,
    /// How far red, green and blue travel under the surface in proportion, and the refractive
    /// index of the film, (it - 1) x 100: 8 bits each.
    pub under: u32,
    pub ior: f32,
    /// The mean colour of a mesh that shines in its own colours, else white: 8 bits each.
    pub tint: u32,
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
    /// Directional lights: w = layer of the shadow map + 1 (0: no shadow).
    /// Point and spot light shadows: near, far, bulb radius in metres (0: hard edges),
    /// cube in the shadow array + 1 (0: no shadow).
    pub light_shadow: [[f32; 4]; MAX_LIGHTS],
    /// Spot lights: cone axis (unit, xyz) and cosine of the outer half-angle (w). Area
    /// lights: from the centre to the middle of the right edge.
    pub light_axis: [[f32; 4]; MAX_LIGHTS],
    /// Spot lights: x = cosine of the inner half-angle. Area lights: from the centre to the
    /// middle of the top edge.
    pub light_inner: [[f32; 4]; MAX_LIGHTS],
    /// Traced light: x = pixels per texel of the bounced light image (0: off); y = 1 with a
    /// traced reflection and glass image, whose corner is at pixel (z, w).
    pub gi: [f32; 4],
    /// Colour behind everything (linear), shown as it is.
    pub background: [f32; 4],
    /// Per shadow map of a directional light (which one is in `light_shadow`): world to map;
    /// size of a texel and depth range in metres, least share of that range between a caster
    /// and what it shades, layer.
    pub sun_view_proj: [[[f32; 4]; 4]; SUN_MAPS],
    pub sun_size: [[f32; 4]; SUN_MAPS],
    /// From the corners of the picture to directions from the camera.
    pub rays: [[f32; 4]; 4],
    /// The disc of the sun in the sky: direction to it and radiance times exposure.
    pub disc_dir: [f32; 4],
    pub disc_color: [f32; 4],
    /// x: how much of the stars is seen; y: how far apart traced places are without perspective.
    pub night: [f32; 4],
    /// Direction to the moon, and the share of it that is lit (0: no moon).
    pub moon_dir: [f32; 4],
    /// Its colour as shown, and its size beside the real one.
    pub moon_color: [f32; 4],
    /// Smoke and fire: nearest and farthest depth, and one over the size of the picture in
    /// pixels (0: none).
    pub volume: [f32; 4],
    /// Shadows of clouds (`clouds::Shade::uniform`).
    pub clouds: [[f32; 4]; 2],
    /// Hazy air (`haze::Air`): share of light a metre takes, one over the height that thins it.
    pub haze: [f32; 4],
    /// Its colour (w 1), or that of the horizon.
    pub haze_tint: [f32; 4],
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
    /// Which points belong to leaves; empty if none do.
    pub leaf: Vec<bool>,
    thin: OnceLock<Option<Thin>>,
    /// For tracing light: its loose parts, and copies with a share of the leaves.
    parts: OnceLock<Option<crate::thin::Parts>>,
    few: Mutex<HashMap<usize, Arc<DrawMesh>>>,
}

impl GpuMesh {
    /// Its leaves apart from its wood, if it has many.
    pub fn parts(&self) -> Option<&crate::thin::Parts> {
        let make = || crate::thin::parts(&self.draw, &self.leaf);
        self.parts.get_or_init(make).as_ref()
    }

    /// With this one of the shares of [`crate::thin::TRACED`] of its leaves.
    pub fn few(&self, level: usize) -> Arc<DrawMesh> {
        let Some(parts) = self.parts().filter(|_| level > 0) else {
            return Arc::clone(&self.draw);
        };
        let mut few = self.few.lock().expect("no one stops while making it");
        let make = || Arc::new(parts.few(&self.draw, crate::thin::TRACED[level]));
        Arc::clone(few.entry(level).or_insert_with(make))
    }
}

/// A leafy mesh with fewer and fewer, larger and larger leaves ([`crate::thin`]).
pub struct Thin {
    /// Side of a leaf in metres.
    pub size: f64,
    pub levels: Vec<ThinLevel>,
}

pub struct ThinLevel {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub index_count: u32,
}

struct GpuTexture {
    linear: wgpu::TextureView,
    srgb: wgpu::TextureView,
    small: Arc<SmallTexture>,
    full: Arc<FullTexture>,
    /// The same with every texel, if larger than that and once asked for.
    whole: std::cell::OnceCell<Arc<FullTexture>>,
}

impl Instance {
    /// Share of the coat, its roughness and that of the sheen.
    pub fn coat(&self) -> [f32; 3] {
        let v = self.normal[0][3] as u32;
        [0, 8, 16].map(|k| (v >> k & 255) as f32 / 255.0)
    }

    pub fn sheen(&self) -> [f32; 3] {
        let v = self.normal[1][3] as u32;
        [0, 8, 16].map(|k| crate::output::from_srgb((v >> k & 255) as u8))
    }

    /// How far each colour travels under the surface, in metres (0: it does not).
    pub fn under(&self) -> [f32; 3] {
        [0, 8, 16].map(|k| (self.under >> k & 255) as f32 / 255.0 * self.normal[2][3])
    }

    /// The light it gives off, on average over the mesh.
    pub fn shines(&self) -> [f32; 3] {
        let share = |k: usize| (self.tint >> (8 * k) & 255) as f32 / 255.0;
        [0, 1, 2].map(|k| self.emissive[k] * share(k))
    }

    /// Share of white light it mirrors at its very edge: strips of hair stand for round hairs.
    pub fn edge(&self) -> f32 {
        if (self.emissive[3] - STRANDS).abs() < 0.05 {
            0.15
        } else {
            1.0
        }
    }

    /// Share of light that goes through, as the shader sees it.
    /// The thin film on it.
    pub fn film(&self) -> Option<crate::film::Film> {
        let [share, a, b, _] = self.film.to_le_bytes();
        (share > 0).then(|| crate::film::Film {
            share: f32::from(share) / 255.0,
            nm: [a, b].map(|v| f32::from(v) * 4.0),
            ior: 1.0 + f32::from(self.under.to_le_bytes()[3]) / 100.0,
        })
    }

    /// How much more it bends blue than red.
    pub fn dispersion(&self) -> f32 {
        f32::from(self.film.to_le_bytes()[3]) / 50.0
    }

    pub fn transmission(&self) -> f32 {
        (self.object_id >> 24) as f32 / 255.0
    }

    /// Lets most light through: casts no solid shadow and does not stop bounced light.
    pub fn is_clear(&self) -> bool {
        self.transmission() > 0.5 || self.blends()
    }

    /// Shows what is behind it, as far as its alpha lets it. Such a surface is traced whole.
    pub fn blends(&self) -> bool {
        self.params[3] == BLENDS
    }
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

/// A number of 0 or more in 16 bits.
fn half_float(v: f32) -> u16 {
    let v = v.clamp(0.0, 65504.0);
    if v < 6.2e-5 {
        return (v * 16_777_216.0) as u16;
    }
    ((v.to_bits() >> 13) - (112 << 10)) as u16
}

/// Smoke and fire for the shader, layer after layer (volume.rs).
pub fn veil(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    [width, height]: [u32; 2],
    data: &[[f32; 4]],
) -> wgpu::TextureView {
    let half: Vec<[u16; 4]> = data.iter().map(|v| v.map(half_float)).collect();
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("smoke"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: data.len() as u32 / (width * height),
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(&half),
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Numbers for the shader to read.
pub fn numbers(device: &wgpu::Device, data: &[f32]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("numbers"),
        contents: bytemuck::cast_slice(data),
        usage: wgpu::BufferUsages::STORAGE,
    })
}

/// Upload RGBA floats as a texture.
pub fn float_image(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    [width, height]: [u32; 2],
    data: &[[f32; 4]],
) -> wgpu::TextureView {
    float_images(device, queue, [width, height], data)
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// Texture with as many layers of this size as `data` fills.
fn float_images(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    [width, height]: [u32; 2],
    data: &[[f32; 4]],
) -> wgpu::Texture {
    device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("traced light"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: data.len() as u32 / (width * height),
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
}

/// One view's traced light on the GPU: bounced light, the surface each of its texels belongs
/// to, and the share of the lamps' light that glass lets through to it.
pub struct GiTextures {
    light: wgpu::TextureView,
    surface: wgpu::TextureView,
    through: wgpu::TextureView,
    /// A layer for each area light with shadows.
    panels: wgpu::TextureView,
}

impl GiTextures {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, image: &crate::gi::Image) -> Self {
        let size = [image.width, image.height];
        Self {
            light: float_image(device, queue, size, &image.light),
            surface: float_image(device, queue, size, &image.surface),
            through: if image.through.is_empty() {
                float_image(device, queue, [1, 1], &[[1.0; 4]])
            } else {
                float_image(device, queue, size, &image.through)
            },
            panels: {
                let t = if image.panels.is_empty() {
                    float_images(device, queue, [1, 1], &[[1.0; 4]])
                } else {
                    float_images(device, queue, size, &image.panels)
                };
                t.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2Array),
                    ..Default::default()
                })
            },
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

/// A sky, and the sun that was in it if it is a photo.
/// Keys of texture sets, and hashes of textures, that only some frames use.
pub type Passing = (HashSet<String>, HashSet<String>);

type SkyAndSun = (crate::sky::SkyMap, Option<crate::prep::RenderLight>);

/// A sky or photo that was worked out, for the pictures that follow.
pub struct KeptSky {
    key: blake3::Hash,
    pub map: crate::sky::SkyMap,
    /// The sun that was in a photo.
    pub sun: Option<crate::prep::RenderLight>,
    pub view: wgpu::TextureView,
}

pub struct Gpu {
    /// The last one used.
    sky: Option<Arc<KeptSky>>,
    /// The ray tree of the last traced scene.
    pub tree: std::sync::Mutex<Option<crate::gi::Tree>>,
    pub adapter: AdapterSummary,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub color_pipeline: wgpu::RenderPipeline,
    /// Fills what is left of the picture.
    pub sky_pipeline: wgpu::RenderPipeline,
    pub id_pipeline: wgpu::RenderPipeline,
    pub layers_pipeline: wgpu::RenderPipeline,
    pub layers_skin_pipeline: wgpu::RenderPipeline,
    pub shadow_pipeline: wgpu::RenderPipeline,
    /// Skinned variants: an extra per-vertex buffer (joints, weights) and the joint palette
    /// in bind group 2 with a dynamic offset per draw.
    pub color_skin_pipeline: wgpu::RenderPipeline,
    pub id_skin_pipeline: wgpu::RenderPipeline,
    pub shadow_skin_pipeline: wgpu::RenderPipeline,
    /// For casters with holes cut into them by a picture.
    pub shadow_cut_pipeline: wgpu::RenderPipeline,
    pub shadow_cut_skin_pipeline: wgpu::RenderPipeline,
    pub palette_layout: wgpu::BindGroupLayout,
    /// Skin vertex buffers by `mesh hash:weights hash`.
    pub skin_buffers: std::cell::RefCell<HashMap<String, wgpu::Buffer>>,
    pub uniform_align: u64,
    pub frame_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    material_sampler: wgpu::Sampler,
    shadow_sampler: wgpu::Sampler,
    /// Reads raw depths from the cube shadow map.
    depth_sampler: wgpu::Sampler,
    /// Shadow maps of directional lights, and an empty one bound while they are drawn.
    pub sun_shadows: SunShadows,
    sun_shadows_dummy: SunShadows,
    /// Point and spot light shadow maps, and an empty one bound while they are drawn.
    pub lamp_shadows: LampShadows,
    lamp_shadows_dummy: LampShadows,
    white: GpuTexture,
    flat_normal: GpuTexture,
    /// Shared, because moving meshes come and go while frames are drawn.
    pub meshes: RefCell<HashMap<String, Arc<GpuMesh>>>,
    textures: RefCell<HashMap<String, GpuTexture>>,
    materials: RefCell<HashMap<String, wgpu::BindGroup>>,
    pub max_dim: u32,
    pub samples: u32,
    /// Unit floor quad (x, z in -1..1 at y = 0, normal +Y) for `ground: true`.
    pub ground: GpuMesh,
    gi_dummy: GiTextures,
    shine_dummy: wgpu::TextureView,
    smooth_sampler: wgpu::Sampler,
    veil_dummy: wgpu::TextureView,
    clouds_dummy: wgpu::Buffer,
    /// How surfaces mirror area lights (`area::table`).
    area_table: wgpu::TextureView,
}

/// Shadow maps of directional lights, in one array.
pub struct SunShadows {
    all: wgpu::TextureView,
    /// Each by itself, for drawing.
    pub layers: Vec<wgpu::TextureView>,
    /// Key of the light and casters each holds.
    keys: std::sync::Mutex<Vec<Option<blake3::Hash>>>,
}

impl SunShadows {
    fn new(device: &wgpu::Device, size: u32, count: usize) -> SunShadows {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sun shadows"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: count as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
        });
        let layer = |i| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        SunShadows {
            all: texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            }),
            layers: (0..count as u32).map(layer).collect(),
            keys: std::sync::Mutex::new(vec![None; count]),
        }
    }

    /// As [`LampShadows::assign`], with layers for cubes.
    pub fn assign(&self, wanted: &[blake3::Hash]) -> Vec<(usize, bool)> {
        assign_cubes(
            &mut self.keys.lock().unwrap_or_else(|e| e.into_inner()),
            wanted,
        )
    }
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
        let limits = wgpu::Limits {
            // Big meshes need more than the quarter of a gigabyte that is promised everywhere.
            max_buffer_size: adapter.limits().max_buffer_size,
            ..wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits())
        };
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
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                uniform(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                sampler(2, wgpu::SamplerBindingType::Comparison),
                texture(3, wgpu::TextureSampleType::Float { filterable: false }),
                texture(4, wgpu::TextureSampleType::Float { filterable: false }),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                texture(6, wgpu::TextureSampleType::Float { filterable: false }),
                texture(7, wgpu::TextureSampleType::Float { filterable: false }),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: float,
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                sampler(13, wgpu::SamplerBindingType::Filtering),
                wgpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 15,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                },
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
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(32),
                    },
                    count: None,
                },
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
        let vertex_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4, 2 => Float32x2];
        let instance_attrs = wgpu::vertex_attr_array![
            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
            7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
            10 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Uint32x4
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
        // What a camera sees has its depth from 1 before it to 0 far away: with floating numbers
        // that is as fine at a kilometre as at a metre. Shadow maps have it the other way round.
        let depth = |vs: &str, bias| {
            let nearer = if vs.starts_with("vs_shadow") {
                wgpu::CompareFunction::Less
            } else {
                wgpu::CompareFunction::Greater
            };
            Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(nearer),
                stencil: Default::default(),
                bias,
            })
        };
        let pipeline = |label,
                        layout: &wgpu::PipelineLayout,
                        vs: &str,
                        fs: Option<(&str, &[Option<wgpu::ColorTargetState>])>,
                        count,
                        bias| {
            let buffers: &[Option<wgpu::VertexBufferLayout>] = if vs.ends_with("_skin") {
                &skin_buffers
            } else if vs == "vs_sky" {
                &[]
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
                depth_stencil: depth(vs, bias),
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
        let sky_pipeline = pipeline(
            "sky",
            &shadow_layout,
            "vs_sky",
            Some(("fs_sky", &[Some(COLOR_FORMAT.into())])),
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
                slope_scale: 0.5,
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
        let layers_pipeline = pipeline(
            "layers",
            &layout,
            "vs_main",
            Some(("fs_layers", &LAYER_FORMATS.map(|f| Some(f.into())))),
            1,
            Default::default(),
        );
        let layers_skin_pipeline = pipeline(
            "layers",
            &skin_layout,
            "vs_skin",
            Some(("fs_layers", &LAYER_FORMATS.map(|f| Some(f.into())))),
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
                slope_scale: 0.5,
                clamp: 0.0,
            },
        );

        let cut_bias = wgpu::DepthBiasState {
            constant: 2,
            slope_scale: 0.5,
            clamp: 0.0,
        };
        let holes = Some(("fs_shadow_cut", &[] as &[_]));
        let shadow_cut_pipeline =
            pipeline("shadow cut", &layout, "vs_shadow_cut", holes, 1, cut_bias);
        let shadow_cut_skin_pipeline = pipeline(
            "shadow cut skinned",
            &skin_layout,
            "vs_shadow_cut_skin",
            holes,
            1,
            cut_bias,
        );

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
        let smooth_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("smoke"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let clouds_dummy = numbers(&device, &[1.0; 4]);
        let veil_dummy = veil(&device, &queue, [1, 1], &[[1.0; 4]]);
        let sun_shadows = SunShadows::new(&device, SHADOW_SIZE, 1);
        let sun_shadows_dummy = SunShadows::new(&device, 1, 1);
        let lamp_shadows = LampShadows::new(&device, POINT_SHADOW_SIZE, 1);
        let lamp_shadows_dummy = LampShadows::new(&device, 1, 1);

        let ground = {
            let v = |x: f32, z: f32| Vertex {
                position: [x, 0.0, z],
                color: WHITE,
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
                    colors: Vec::new(),
                    indices: idx.to_vec(),
                    triangle_face: Vec::new(),
                    source_vertex: Vec::new(),
                }),
                leaf: Vec::new(),
                thin: OnceLock::new(),
                parts: OnceLock::new(),
                few: Default::default(),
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
                through: Vec::new(),
                panels: Vec::new(),
            },
        );
        let shine_dummy = float_image(&device, &queue, [1, 1], &[[0.0; 4]]);
        let n = crate::area::TABLE as u32;
        let area_table = float_image(&device, &queue, [n, n * 2], &crate::area::table());
        let gpu = Gpu {
            sky: None,
            tree: Default::default(),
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
            sky_pipeline,
            id_pipeline,
            layers_pipeline,
            layers_skin_pipeline,
            shadow_pipeline,
            color_skin_pipeline,
            id_skin_pipeline,
            shadow_skin_pipeline,
            shadow_cut_pipeline,
            shadow_cut_skin_pipeline,
            palette_layout,
            skin_buffers: Default::default(),
            uniform_align: limits.min_uniform_buffer_offset_alignment as u64,
            frame_layout,
            material_layout,
            material_sampler,
            shadow_sampler,
            depth_sampler,
            sun_shadows,
            sun_shadows_dummy,
            lamp_shadows,
            lamp_shadows_dummy,
            meshes: RefCell::default(),
            textures: RefCell::default(),
            materials: RefCell::default(),
            max_dim: limits.max_texture_dimension_2d,
            samples,
            ground,
            gi_dummy,
            shine_dummy,
            smooth_sampler,
            veil_dummy,
            clouds_dummy,
            area_table,
        };
        // Warm the default material so the first draw does not pay for it.
        gpu.material_bind_group(
            &Scene::default(),
            &Material::default(),
            &mut CacheCounts::default(),
        )
        .map_err(|e| format!("default material: {e}"))?;
        Ok(gpu)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn frame_bind_group(
        &self,
        uniform: &FrameUniform,
        sun_shadows: bool,
        lamp_shadows: bool,
        gi: Option<&GiTextures>,
        shine: Option<&wgpu::TextureView>,
        sky: Option<&wgpu::TextureView>,
        veil: Option<&wgpu::TextureView>,
        clouds: Option<&wgpu::Buffer>,
        lamps: Option<&wgpu::Buffer>,
    ) -> wgpu::BindGroup {
        let gi = gi.unwrap_or(&self.gi_dummy);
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
                    resource: wgpu::BindingResource::TextureView(if sun_shadows {
                        &self.sun_shadows.all
                    } else {
                        &self.sun_shadows_dummy.all
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(
                        shine.unwrap_or(&self.shine_dummy),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&gi.through),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&gi.panels),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&self.area_table),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(sky.unwrap_or(&self.shine_dummy)),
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
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::TextureView(veil.unwrap_or(&self.veil_dummy)),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::Sampler(&self.smooth_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: clouds.unwrap_or(&self.clouds_dummy).as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 15,
                    resource: lamps.unwrap_or(&self.clouds_dummy).as_entire_binding(),
                },
            ],
        })
    }

    /// Small copy of a cached texture.
    pub fn small_texture(&self, hash: &str) -> Option<Arc<SmallTexture>> {
        self.textures
            .borrow()
            .get(hash)
            .map(|t| Arc::clone(&t.small))
    }

    /// Detailed copy of a cached texture.
    pub fn full_texture(&self, hash: &str) -> Option<Arc<FullTexture>> {
        self.textures
            .borrow()
            .get(hash)
            .map(|t| Arc::clone(&t.full))
    }

    /// The same with every texel, which takes much memory.
    pub fn whole_texture(&self, tex: &TextureAsset) -> Option<Arc<FullTexture>> {
        let known = self.textures.borrow();
        let t = known.get(&tex.hash)?;
        if tex.width.max(tex.height) <= REFLECTED {
            return Some(Arc::clone(&t.full));
        }
        let make = || {
            let read = decode_png(&tex.bytes).ok();
            read.map_or_else(
                || Arc::clone(&t.full),
                |(w, h, rgba)| Arc::new(FullTexture::new(&mip_chain(&rgba, w, h), WHOLE)),
            )
        };
        Some(Arc::clone(t.whole.get_or_init(make)))
    }

    pub fn mesh(&self, hash: &str) -> Option<Arc<GpuMesh>> {
        self.meshes.borrow().get(hash).cloned()
    }

    /// The mesh with fewer leaves for when it is far away, made when first asked for.
    pub fn thin<'a>(&self, m: &'a GpuMesh) -> Option<&'a Thin> {
        let make = || {
            let parts = m.parts()?;
            let all = vertices(&m.draw, &m.leaf);
            let buffer = |contents: &[u8], usage| {
                let label = Some("few leaves");
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label,
                        contents,
                        usage,
                    })
            };
            let level = |share: &f64| {
                let (v, i) = parts.level(&all, *share);
                ThinLevel {
                    vertices: buffer(bytemuck::cast_slice(&v), wgpu::BufferUsages::VERTEX),
                    indices: buffer(bytemuck::cast_slice(&i), wgpu::BufferUsages::INDEX),
                    index_count: i.len() as u32,
                }
            };
            Some(Thin {
                size: parts.size,
                levels: crate::thin::SHARES.iter().map(level).collect(),
            })
        };
        m.thin.get_or_init(make).as_ref()
    }

    /// Upload every mesh drawn nodes use that is not cached yet.
    pub fn upload_meshes<'a>(
        &self,
        scene: &Scene,
        hashes: impl IntoIterator<Item = &'a str>,
        counts: &mut CacheCounts,
    ) -> Result<(), ErrorInfo> {
        let wanted: HashSet<&str> = hashes.into_iter().collect();
        for (id, asset) in &scene.meshes {
            if !wanted.contains(asset.hash.as_str()) {
                continue;
            }
            if self.meshes.borrow().contains_key(&asset.hash) {
                counts.mesh_hits += 1;
                continue;
            }
            counts.mesh_uploads += 1;
            let dm = asset.mesh.to_draw_mesh();
            let mut leaf = vec![false; dm.positions.len()];
            for (t, f) in dm.indices.chunks_exact(3).zip(&dm.triangle_face) {
                if asset.mesh.faces[*f as usize].tag.as_deref() == Some("leaf") {
                    t.iter().for_each(|i| leaf[*i as usize] = true);
                }
            }
            if !leaf.contains(&true) {
                leaf = Vec::new();
            }
            let verts = vertices(&dm, &leaf);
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
            let (need, most) = (
                vbytes.len().max(ibytes.len()) as u64,
                self.device.limits().max_buffer_size,
            );
            if need > most {
                return Err(ErrorInfo::new(
                    ErrorCode::GpuUnavailable,
                    format!(
                        "mesh '{id}' is too large for this graphics card: {} MB of points, and {} MB are possible",
                        need >> 20,
                        most >> 20
                    ),
                )
                .with_id(id)
                .with_hint("Make it lighter with mesh.modify (kind \"decimate\"), or split it into several meshes."));
            }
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
            self.meshes.borrow_mut().insert(
                asset.hash.clone(),
                Arc::new(GpuMesh {
                    vertices,
                    indices,
                    index_count: dm.indices.len() as u32,
                    draw: Arc::new(dm),
                    leaf,
                    thin: OnceLock::new(),
                    parts: OnceLock::new(),
                    few: Default::default(),
                }),
            );
        }
        Ok(())
    }

    /// Upload the per-draw-vertex joints and weights of `skin` on `mesh_hash` (the mesh
    /// must be uploaded already). Returns the cache key.
    pub fn upload_skin(&self, mesh_hash: &str, skin: &engine3d_scene::Skin) -> String {
        let key = format!("{mesh_hash}:{}", skin.weights_hash);
        if self.skin_buffers.borrow().contains_key(&key) {
            return key;
        }
        let Some(mesh) = self.mesh(mesh_hash) else {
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
        self.skin_buffers.borrow_mut().insert(key.clone(), buf);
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

    /// Bind group for a material's textures and where they lie, uploading textures on first
    /// use. Keyed by content, so identical sets share one.
    pub fn material_bind_group(
        &self,
        scene: &Scene,
        material: &Material,
        counts: &mut CacheCounts,
    ) -> Result<String, String> {
        let slots = &material.textures;
        let key = material_key(scene, material);
        let mut textures = self.textures.borrow_mut();
        if self.materials.borrow().contains_key(&key) {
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
            if textures.contains_key(&tex.hash) {
                counts.texture_hits += 1;
                continue;
            }
            counts.texture_uploads += 1;
            let (w, h, rgba) = decode_png(&tex.bytes)?;
            let gt = upload_mips(&self.device, &self.queue, &rgba, w, h);
            textures.insert(tex.hash.clone(), gt);
        }
        let mut views: Vec<&wgpu::TextureView> = Vec::with_capacity(SLOTS.len());
        for (slot, srgb) in SLOTS {
            let gt = match slots.get(slot).and_then(|id| scene.textures.get(id)) {
                Some(tex) => &textures[&tex.hash],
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
        let [a, b, c, d, x, y] = material.place.matrix().map(|v| v as f32);
        let place = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("texture place"),
                contents: bytemuck::cast_slice(&[a, b, c, d, x, y, 0.0, 0.0]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        entries.push(wgpu::BindGroupEntry {
            binding: 7,
            resource: place.as_entire_binding(),
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material"),
            layout: &self.material_layout,
            entries: &entries,
        });
        self.materials.borrow_mut().insert(key.clone(), bg);
        Ok(key)
    }

    /// Makes the texture sets that only this moment of `ids` needs, and lets go of those that
    /// only the moment before (`passing`) needed.
    pub fn pass_materials(
        &self,
        now: &Scene,
        ids: &[String],
        passing: &mut Passing,
    ) -> Result<(), ErrorInfo> {
        let plain = Material::default();
        let mut used = Passing::default();
        for id in ids {
            let mat = crate::prep::material_of(now, id, &plain);
            let key = material_key(now, mat);
            if used.0.contains(&key)
                || self.materials.borrow().contains_key(&key) && !passing.0.contains(&key)
            {
                continue;
            }
            for t in mat.textures.values().filter_map(|t| now.textures.get(t)) {
                if !self.textures.borrow().contains_key(&t.hash) || passing.1.contains(&t.hash) {
                    used.1.insert(t.hash.clone());
                }
            }
            let mut counts = CacheCounts::default();
            self.material_bind_group(now, mat, &mut counts)
                .map_err(|e| {
                    ErrorInfo::new(ErrorCode::InvalidValue, format!("node '{id}': {e}")).with_id(id)
                })?;
            used.0.insert(key);
        }
        let old = std::mem::replace(passing, used);
        self.materials
            .borrow_mut()
            .retain(|k, _| !old.0.contains(k) || passing.0.contains(k));
        self.textures
            .borrow_mut()
            .retain(|k, _| !old.1.contains(k) || passing.1.contains(k));
        Ok(())
    }

    /// Make room for the shadow maps of `count` directional lights.
    pub fn reserve_sun_shadows(&mut self, count: usize) {
        if count > self.sun_shadows.layers.len() {
            self.sun_shadows = SunShadows::new(&self.device, SHADOW_SIZE, count);
        }
    }

    /// Make room for the shadow maps of `count` lamps.
    pub fn reserve_lamp_shadows(&mut self, count: usize) {
        if count > self.lamp_shadows.faces.len() {
            self.lamp_shadows = LampShadows::new(&self.device, POINT_SHADOW_SIZE, count);
        }
    }

    pub fn material(&self, key: &str) -> Option<wgpu::BindGroup> {
        self.materials.borrow().get(key).cloned()
    }

    /// The sky of `key`, made if it is not the last one.
    pub fn sky(
        &mut self,
        key: blake3::Hash,
        make: impl FnOnce(usize) -> Result<SkyAndSun, engine3d_protocol::ErrorInfo>,
    ) -> Result<Arc<KeptSky>, engine3d_protocol::ErrorInfo> {
        if let Some(kept) = self.sky.as_ref().filter(|k| k.key == key) {
            return Ok(Arc::clone(kept));
        }
        let (map, sun) = make(self.max_dim as usize)?;
        let size = map.size().map(|n| n as u32);
        let view = float_image(&self.device, &self.queue, size, &map.data);
        let kept = Arc::new(KeptSky {
            key,
            map,
            sun,
            view,
        });
        self.sky = Some(Arc::clone(&kept));
        Ok(kept)
    }

    /// Drop cached resources the current scene no longer uses, once caches grow large.
    pub fn trim(&mut self, scene: &Scene) {
        if self.meshes.borrow().len() > CACHE_SOFT_LIMIT {
            let live: HashSet<&str> = scene.meshes.values().map(|m| m.hash.as_str()).collect();
            self.meshes
                .borrow_mut()
                .retain(|k, _| live.contains(k.as_str()));
        }
        if self.skin_buffers.borrow().len() > CACHE_SOFT_LIMIT {
            let live: HashSet<&str> = scene
                .skins
                .values()
                .map(|s| s.weights_hash.as_str())
                .collect();
            self.skin_buffers
                .borrow_mut()
                .retain(|k, _| k.split(':').nth(1).is_some_and(|w| live.contains(w)));
        }
        if self.textures.borrow().len() > CACHE_SOFT_LIMIT
            || self.materials.borrow().len() > CACHE_SOFT_LIMIT
        {
            let live: HashSet<&str> = scene.textures.values().map(|t| t.hash.as_str()).collect();
            self.textures
                .borrow_mut()
                .retain(|k, _| live.contains(k.as_str()));
            let keys: HashSet<String> = scene
                .materials
                .values()
                .map(|m| material_key(scene, m))
                .collect();
            self.materials
                .borrow_mut()
                .retain(|k, _| k.is_empty() || keys.contains(k));
        }
    }
}

/// Cache key of a texture set: slot names with texture content hashes, and where they lie.
/// Empty when the material has no textures.
pub fn material_key(scene: &Scene, material: &Material) -> String {
    let slots = &material.textures;
    let mut key = String::new();
    for (slot, _) in SLOTS {
        if let Some(tex) = slots.get(slot).and_then(|id| scene.textures.get(id)) {
            key.push_str(slot);
            key.push('=');
            key.push_str(&tex.hash);
            key.push(';');
        }
    }
    if !key.is_empty() && !material.place.is_plain() {
        for v in material.place.matrix() {
            key.push_str(&format!("{:x},", (v as f32).to_bits()));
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

fn views(tex: &wgpu::Texture, small: SmallTexture, full: FullTexture) -> GpuTexture {
    GpuTexture {
        small: Arc::new(small),
        full: Arc::new(full),
        whole: std::cell::OnceCell::new(),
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
    views(
        &tex,
        SmallTexture::new(rgba, w, h),
        FullTexture::new(&chain, REFLECTED),
    )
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
