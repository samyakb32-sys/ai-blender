//! Offscreen targets, readback, per-object statistics and PNG encoding.

use engine3d_geometry::Aabb;
use engine3d_protocol::VisibleObject;
use engine3d_scene::{Pose, Scene};
use glam::{DMat4, DVec4};

use crate::gpu::{COLOR_FORMAT, DEPTH_FORMAT, DEPTH_OUT_FORMAT, ID_FORMAT, LAYER_FORMATS};

/// The passes that tell what surfaces are like, in the order of [`LAYER_FORMATS`].
pub const LAYERS: [&str; 3] = ["base_color", "normal", "surface"];

/// Render targets and one staging buffer for one image size: a slot of the batch queue.
pub struct Targets {
    pub w: u32,
    pub h: u32,
    /// Multisampled colour target, if MSAA is on; resolves into `color`.
    pub color_msaa: Option<wgpu::TextureView>,
    pub color_depth: wgpu::TextureView,
    color: wgpu::Texture,
    pub color_view: wgpu::TextureView,
    id: wgpu::Texture,
    pub id_view: wgpu::TextureView,
    depth_out: wgpu::Texture,
    pub depth_out_view: wgpu::TextureView,
    pub depth_view: wgpu::TextureView,
    /// Of [`LAYERS`], if one is asked for.
    layers: Vec<wgpu::Texture>,
    pub layer_views: Vec<wgpu::TextureView>,
    /// Colour, ID, depth and layer planes at their own offsets.
    staging: wgpu::Buffer,
    /// Bytes per padded row (every plane is 4 bytes per pixel).
    row: u32,
}

impl Targets {
    pub fn new(dev: &wgpu::Device, w: u32, h: u32, samples: u32, layers: bool) -> Targets {
        let tex = |label, format, usage, count| {
            dev.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let out = attach | wgpu::TextureUsages::COPY_SRC;
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let color = tex("color", COLOR_FORMAT, out, 1);
        let id = tex("object_id", ID_FORMAT, out, 1);
        let depth_out = tex("depth_out", DEPTH_OUT_FORMAT, out, 1);
        let color_msaa =
            (samples > 1).then(|| view(&tex("color msaa", COLOR_FORMAT, attach, samples)));
        let color_depth = view(&tex("color depth", DEPTH_FORMAT, attach, samples));
        let depth_view = view(&tex("id depth", DEPTH_FORMAT, attach, 1));
        let layers: Vec<_> = LAYER_FORMATS
            .iter()
            .filter(|_| layers)
            .map(|f| tex("layer", *f, out, 1))
            .collect();
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let row = (w * 4).div_ceil(align) * align;
        let staging = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: row as u64 * h as u64 * (3 + layers.len() as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Targets {
            w,
            h,
            color_msaa,
            color_depth,
            color_view: view(&color),
            id_view: view(&id),
            depth_out_view: view(&depth_out),
            depth_view,
            layer_views: layers.iter().map(view).collect(),
            layers,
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

    pub fn copy_out(&self, enc: &mut wgpu::CommandEncoder) {
        for (i, tex) in [&self.color, &self.id, &self.depth_out]
            .into_iter()
            .chain(&self.layers)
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

    /// Start mapping the staging buffer after its copy was submitted. The receiver
    /// yields once the GPU is done and the map completed.
    pub fn start_map(&self) -> std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
        rx
    }

    /// Copy the mapped planes out (unpadding rows) and unmap.
    pub fn take(&self) -> Result<Readback, String> {
        let data = self
            .staging
            .slice(..)
            .get_mapped_range()
            .map_err(|e| format!("GPU readback failed: {e}"))?;
        let tight = (self.w * 4) as usize;
        let mut planes: Vec<Vec<u8>> = vec![Vec::new(); 3 + self.layers.len()];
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
        let layers = planes.split_off(3);
        let [color, ids, depth] = <[_; 3]>::try_from(planes).unwrap_or_default();
        Ok(Readback {
            w: self.w,
            h: self.h,
            color,
            ids: bytemuck::pod_collect_to_vec(&ids),
            depth: bytemuck::pod_collect_to_vec(&depth),
            layers,
        })
    }
}

/// Linear value of every 8-bit sRGB level.
pub fn srgb_lut() -> Vec<f32> {
    (0..256)
        .map(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect()
}

/// sRGB encoding of a linear value, 0..255 and not yet rounded.
pub fn srgb_level(l: f32) -> f32 {
    let c = if l <= 0.0031308 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    c.clamp(0.0, 1.0) * 255.0
}

pub fn from_srgb(v: u8) -> f32 {
    let c = f32::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn to_srgb(l: f32) -> u8 {
    (srgb_level(l) + 0.5) as u8
}

pub struct Readback {
    pub w: u32,
    pub h: u32,
    /// RGBA8, tightly packed rows.
    pub color: Vec<u8>,
    pub ids: Vec<u32>,
    pub depth: Vec<f32>,
    /// RGBA8 of each of [`LAYERS`], or none. A: whether there is something.
    pub layers: Vec<Vec<u8>>,
}

impl Readback {
    pub fn encode(&self, pass: &str) -> Result<Vec<u8>, String> {
        let (w, h) = (self.w, self.h);
        match pass {
            "color" => encode_rgb8(&self.color, w, h),
            "rgba" => encode(
                &self.color,
                w,
                h,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
            ),
            "object_id" => encode_gray16(self.ids.iter().map(|&v| v as u16), w, h),
            "depth" => encode_gray16(
                self.depth.iter().map(|&d| {
                    if d > 0.0 && d.is_finite() {
                        (d as f64 * 1000.0).round().clamp(1.0, 65535.0) as u16
                    } else {
                        0
                    }
                }),
                w,
                h,
            ),
            "exr" => {
                return Err(
                    "no light was traced: the scene is empty or has too many triangles".to_owned(),
                )
            }
            other => {
                let i = LAYERS.iter().position(|l| *l == other);
                let layer = i.and_then(|i| self.layers.get(i));
                let layer = layer.ok_or_else(|| format!("unknown pass '{other}'"))?;
                encode_rgb8(layer, w, h)
            }
        }
        .map_err(|e| format!("PNG encode: {e}"))
    }

    /// Box-filter an image rendered `f` times larger in each direction down to its output
    /// size. Colour is averaged in linear light. Each output pixel's object ID is the ID
    /// covering most of its samples (ties: the nearest), and its depth that object's
    /// nearest sample, so ID and depth stay exact values, never blends.
    pub fn downsample(self, f: u32) -> Readback {
        if f <= 1 {
            return self;
        }
        let (w, h) = (self.w / f, self.h / f);
        // A few rows at a time, by all threads.
        const ROWS: u32 = 16;
        let mut parts: Vec<(u32, Option<Readback>)> =
            (0..h).step_by(ROWS as usize).map(|y| (y, None)).collect();
        engine3d_geometry::par::for_each(&mut parts, |(y, part)| {
            *part = Some(self.smaller_rows(f, *y..(*y + ROWS).min(h)));
        });
        let mut out = Readback {
            w,
            h,
            color: Vec::with_capacity((w * h * 4) as usize),
            ids: Vec::with_capacity((w * h) as usize),
            depth: Vec::with_capacity((w * h) as usize),
            layers: vec![Vec::with_capacity((w * h * 4) as usize); self.layers.len()],
        };
        for part in parts.into_iter().filter_map(|p| p.1) {
            out.color.extend(part.color);
            out.ids.extend(part.ids);
            out.depth.extend(part.depth);
            for (all, some) in out.layers.iter_mut().zip(part.layers) {
                all.extend(some);
            }
        }
        out
    }

    /// Some of the rows of [`Self::downsample`].
    fn smaller_rows(&self, f: u32, ys: std::ops::Range<u32>) -> Readback {
        let (w, h) = (self.w / f, ys.end - ys.start);
        let lut = srgb_lut();
        let n = (f * f) as f32;
        let mut color = Vec::with_capacity((w * h * 4) as usize);
        let mut ids = Vec::with_capacity((w * h) as usize);
        let mut depth = Vec::with_capacity((w * h) as usize);
        let mut layers: Vec<Vec<u8>> =
            vec![Vec::with_capacity(color.capacity()); self.layers.len()];
        let mut samples: Vec<(u32, f32)> = Vec::with_capacity((f * f) as usize);
        for y in ys {
            for x in 0..w {
                let mut sum = [0f32; 4];
                samples.clear();
                for sy in 0..f {
                    for sx in 0..f {
                        let i = ((y * f + sy) * self.w + x * f + sx) as usize;
                        for (c, s) in sum.iter_mut().enumerate() {
                            *s += if c < 3 {
                                lut[self.color[i * 4 + c] as usize]
                            } else {
                                self.color[i * 4 + c] as f32 / 255.0
                            };
                        }
                        samples.push((self.ids[i], self.depth[i]));
                    }
                }
                color.extend_from_slice(&[
                    to_srgb(sum[0] / n),
                    to_srgb(sum[1] / n),
                    to_srgb(sum[2] / n),
                    (sum[3] / n * 255.0 + 0.5) as u8,
                ]);
                // Majority ID; ties go to the nearest sample (background counts as far).
                let near = |d: f32| if d > 0.0 { d } else { f32::INFINITY };
                let mut best = (0usize, f32::INFINITY, 0u32, 0f32);
                for &(id, _) in samples.iter() {
                    let count = samples.iter().filter(|s| s.0 == id).count();
                    let d = samples
                        .iter()
                        .filter(|s| s.0 == id)
                        .map(|s| near(s.1))
                        .fold(f32::INFINITY, f32::min);
                    if count > best.0 || (count == best.0 && d < best.1) {
                        let raw = samples
                            .iter()
                            .filter(|s| s.0 == id)
                            .map(|s| s.1)
                            .find(|&v| near(v) == d)
                            .unwrap_or(0.0);
                        best = (count, d, id, raw);
                    }
                    if count == samples.len() {
                        break;
                    }
                }
                ids.push(best.2);
                depth.push(best.3);
                for (k, (layer, out)) in self.layers.iter().zip(&mut layers).enumerate() {
                    // The mean of that object alone.
                    let mut sum = [0f32; 4];
                    for (i, s) in samples.iter().enumerate() {
                        let (sx, sy) = (i as u32 % f, i as u32 / f);
                        let at = (((y * f + sy) * self.w + x * f + sx) * 4) as usize;
                        if s.0 == best.2 && layer[at + 3] > 0 {
                            for (c, sum) in sum.iter_mut().enumerate() {
                                let v = layer[at + c];
                                *sum += match k {
                                    0 if c < 3 => lut[v as usize],
                                    _ => f32::from(v) / 255.0,
                                };
                            }
                        }
                    }
                    let [r, g, b, n] = sum;
                    let mean = [r, g, b].map(|v| v / n.max(1.0));
                    let rgb = match k {
                        0 => mean.map(to_srgb),
                        // A direction again.
                        1 if n > 0.0 => {
                            let v = glam::Vec3::from(mean) * 2.0 - 1.0;
                            let v = v.normalize_or_zero() * 0.5 + 0.5;
                            v.to_array().map(|v| (v * 255.0 + 0.5) as u8)
                        }
                        _ => mean.map(|v| (v * 255.0 + 0.5) as u8),
                    };
                    out.extend([rgb[0], rgb[1], rgb[2], if n > 0.0 { 255 } else { 0 }]);
                }
            }
        }
        Readback {
            w,
            h,
            color,
            ids,
            depth,
            layers,
        }
    }

    /// Puts a traced picture in place of the colours, where it has any. `veil`: light of smoke
    /// before it, and the share that comes through, for each pixel and depth.
    pub fn repaint(
        &mut self,
        light: &[Option<glam::Vec3>],
        tonemap: engine3d_runtime::Tonemap,
        veil: Option<&crate::volume::Seen>,
    ) {
        let (w, h, depth) = (self.w, self.h, &self.depth);
        let row = w as usize;
        let mut rows: Vec<_> = self.color.chunks_mut(row * 4).enumerate().collect();
        engine3d_geometry::par::for_each(&mut rows, |(y, colors)| {
            let light = light[*y * row..].iter();
            for (x, (c, out)) in light.zip(colors.chunks_exact_mut(4)).enumerate() {
                let Some(mut c) = *c else { continue };
                if let Some(v) = veil {
                    let part = |k: usize, n: u32| (k as f32 + 0.5) / n as f32;
                    let s = v.at(part(x, w), part(*y, h), depth[*y * row + x]);
                    c = c * s[3] + glam::Vec3::from_slice(&s);
                }
                let c = crate::glow::displayed(tonemap, c).to_array().map(to_srgb);
                out[..3].copy_from_slice(&c);
            }
        });
    }

    /// Fill in visible pixel counts from the ID plane.
    pub fn count_pixels(&self, objects: &mut [VisibleObject]) {
        let mut counts = vec![0u64; objects.len() + 1];
        for &v in &self.ids {
            if let Some(c) = counts.get_mut(v as usize) {
                *c += 1;
            }
        }
        for (i, o) in objects.iter_mut().enumerate() {
            o.visible_pixels = counts[i + 1];
        }
    }
}

/// Per drawn node: projected world bounds; pixel counts are filled in after readback.
pub fn projected_objects(
    scene: &Scene,
    pose: &Pose,
    draw_ids: &[String],
    view_proj: DMat4,
    w: u32,
    h: u32,
) -> Vec<VisibleObject> {
    draw_ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let bounds = pose.node_bounds(scene, id).unwrap_or(Aabb::EMPTY);
            let (projected_bounds, clipped) = project_bounds(&bounds, view_proj, w, h);
            VisibleObject {
                node: id.clone(),
                object_id: i as u32 + 1,
                visible_pixels: 0,
                pixels_through_glass: 0,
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
