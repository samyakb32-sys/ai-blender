//! Texture decoding and CPU mipmap generation.

/// Decode a PNG to tightly packed RGBA8. Grey, grey-alpha, RGB, palette and 16-bit
/// images are converted.
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(|e| format!("PNG decode: {e}"))?;
    let size = reader
        .output_buffer_size()
        .ok_or("PNG too large to decode")?;
    let mut buf = vec![0; size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("PNG decode: {e}"))?;
    buf.truncate(info.buffer_size());
    let (w, h) = (info.width, info.height);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return Err("PNG palette was not expanded".into()),
    };
    Ok((w, h, rgba))
}

/// Full mip chain down to 1x1 with a 2x2 box filter (odd edges clamp). Values are
/// averaged as stored, so sRGB mips are slightly darker than a linear-space filter
/// would make them.
pub fn mip_chain(rgba: &[u8], w: u32, h: u32) -> Vec<(u32, u32, Vec<u8>)> {
    let mut out = vec![(w, h, rgba.to_vec())];
    while let Some((pw, ph, prev)) = out.last().filter(|(pw, ph, _)| *pw > 1 || *ph > 1) {
        let (pw, ph) = (*pw as usize, *ph as usize);
        let (nw, nh) = ((pw / 2).max(1), (ph / 2).max(1));
        let mut next = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (2 * x + dx).min(pw - 1);
                        let sy = (2 * y + dy).min(ph - 1);
                        sum += prev[(sy * pw + sx) * 4 + c] as u32;
                    }
                    next[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        out.push((nw as u32, nh as u32, next));
    }
    out
}

/// A texture shrunk to at most 64 texels a side, linear RGBA: enough for the light a surface
/// sends on.
pub struct SmallTexture {
    w: usize,
    h: usize,
    texels: Vec<[f32; 4]>,
}

impl SmallTexture {
    /// From sRGB RGBA8.
    pub fn new(rgba: &[u8], w: u32, h: u32) -> SmallTexture {
        let (w, h) = (w as usize, h as usize);
        let (nw, nh) = (w.clamp(1, 64), h.clamp(1, 64));
        let lut = crate::output::srgb_lut();
        let texels = (0..nw * nh)
            .map(|i| {
                let (x, y) = (i % nw, i / nw);
                let mut sum = [0.0f32; 4];
                let mut n = 0.0;
                for sy in y * h / nh..((y + 1) * h / nh) {
                    for sx in x * w / nw..((x + 1) * w / nw) {
                        let p = &rgba[(sy * w + sx) * 4..];
                        for c in 0..3 {
                            sum[c] += lut[p[c] as usize];
                        }
                        sum[3] += p[3] as f32 / 255.0;
                        n += 1.0;
                    }
                }
                sum.map(|c| c / n)
            })
            .collect();
        SmallTexture {
            w: nw,
            h: nh,
            texels,
        }
    }

    /// Nearest texel at a repeating UV.
    pub fn at(&self, uv: [f32; 2]) -> [f32; 4] {
        let k = |v: f32, n: usize| ((v.rem_euclid(1.0) * n as f32) as usize).min(n - 1);
        self.texels[k(uv[1], self.h) * self.w + k(uv[0], self.w)]
    }
}

/// Most texels a side of what reflections are traced with, and of what whole pictures are.
pub const REFLECTED: u32 = 1024;
pub const WHOLE: u32 = 16_384;

/// A texture for tracing: 8-bit RGBA.
pub struct FullTexture {
    /// Each half as large as the one before.
    levels: Vec<Level>,
}

struct Level {
    w: usize,
    h: usize,
    texels: Vec<u8>,
}

impl FullTexture {
    /// From a full mip chain, without what has more texels a side than `most`.
    pub fn new(chain: &[(u32, u32, Vec<u8>)], most: u32) -> FullTexture {
        let levels = chain
            .iter()
            .filter(|(w, h, _)| *w <= most && *h <= most)
            .map(|(w, h, texels)| Level {
                w: *w as usize,
                h: *h as usize,
                texels: texels.clone(),
            })
            .collect();
        FullTexture { levels }
    }

    /// The level whose texels are as large as this share of the picture, in parts.
    pub fn level(&self, share: f32) -> f32 {
        let texels = share * self.levels[0].w.max(self.levels[0].h) as f32;
        let last = (self.levels.len() - 1) as f32;
        texels.max(1.0).log2().clamp(0.0, last)
    }

    /// Values as stored, 0 to 1, or decoded from sRGB (alpha is linear), at a repeating UV.
    pub fn at(&self, uv: [f32; 2], srgb: bool, level: f32) -> [f32; 4] {
        let (low, part) = (level as usize, level.fract());
        let a = self.levels[low].at(uv, srgb);
        if part < 1e-3 {
            return a;
        }
        let b = self.levels[low + 1].at(uv, srgb);
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
    }
}

impl Level {
    fn at(&self, uv: [f32; 2], srgb: bool) -> [f32; 4] {
        static LUT: std::sync::LazyLock<Vec<f32>> =
            std::sync::LazyLock::new(crate::output::srgb_lut);
        let axis = |v: f32, n: usize| {
            let p = v.rem_euclid(1.0) * n as f32 + n as f32 - 0.5;
            let i = p as usize;
            (i % n, (i + 1) % n, p.fract())
        };
        let (x0, x1, fx) = axis(uv[0], self.w);
        let (y0, y1, fy) = axis(uv[1], self.h);
        let mut out = [0.0; 4];
        for (x, y, k) in [
            (x0, y0, (1.0 - fx) * (1.0 - fy)),
            (x1, y0, fx * (1.0 - fy)),
            (x0, y1, (1.0 - fx) * fy),
            (x1, y1, fx * fy),
        ] {
            for (c, o) in out.iter_mut().enumerate() {
                let v = self.texels[(y * self.w + x) * 4 + c];
                *o += k * if srgb && c < 3 {
                    LUT[v as usize]
                } else {
                    v as f32 / 255.0
                };
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_chain_reaches_one_pixel() {
        let chain = mip_chain(&[255u8; 5 * 3 * 4], 5, 3);
        let sizes: Vec<(u32, u32)> = chain.iter().map(|(w, h, _)| (*w, *h)).collect();
        assert_eq!(sizes, [(5, 3), (2, 1), (1, 1)]);
        assert!(chain
            .iter()
            .all(|(w, h, d)| d.len() == (*w * *h * 4) as usize));
        assert!(chain[2].2.iter().all(|&v| v == 255));
    }
}
