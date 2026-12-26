//! Pictures with nothing behind the objects.
//!
//! The scene is rendered before black and before a lighter grey, and what differs is what shows
//! through. Edges, glass, smoke, blur and shadows on the floor need no rules of their own.

use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_runtime::{RenderJob, RenderOutput};
use engine3d_scene::Scene;

use crate::output::{from_srgb, srgb_lut, Readback};
use crate::{grade, par};

/// The lighter one, linear. White is the most exact, but light added to it (glow) or spread
/// before tone mapping (blur, traced glass) needs room above.
fn lighter(scene: &Scene, job: &RenderJob) -> f32 {
    let room = job.focus.is_some()
        || job.motion_blur > 0.0
        || !scene.volumes.is_empty()
        || !scene.values.is_empty()
        || scene.materials.values().any(|m| {
            m.transmission > 0.0
                || m.alpha_blend
                || (job.glow && m.emissive.iter().any(|e| *e > 0.0))
        });
    if room {
        // A level of the picture, so that where nothing is comes out as nothing.
        from_srgb(188)
    } else {
        1.0
    }
}

pub fn render(
    scene: &Scene,
    job: &RenderJob,
    mut one: impl FnMut(&RenderJob) -> Result<RenderOutput, ErrorInfo>,
) -> Result<RenderOutput, ErrorInfo> {
    let light = lighter(scene, job);
    let mut before = |c: f32, passes: Vec<String>| {
        one(&RenderJob {
            background: Some([f64::from(c); 3]),
            passes,
            // Works on the colours of the objects, so it comes last.
            grade: None,
            ..job.clone()
        })
    };
    let mut out = before(0.0, job.passes.clone())?;
    if !job.passes.iter().any(|p| p == "color") {
        return Ok(out);
    }
    let other = before(light, vec!["color".to_owned()])?;
    out.stats.ms += other.stats.ms;
    let colors: Vec<usize> = (0..out.images.len())
        .filter(|i| out.images[*i].pass == "color")
        .collect();
    let frames = job.frames.len().max(1);
    let one = |k: usize| {
        let mut r = join(&out.images[colors[k]].png, &other.images[k].png, light)?;
        if let Some(g) = &job.grade {
            spread(&mut r);
            let moment = (job.time(k % frames) * 960.0) as i64;
            grade::apply(&mut r, g, job.tonemap, moment);
        }
        r.encode("rgba")
    };
    let made = par::map(colors.len(), |k| Some(one(k)));
    for (i, png) in colors.into_iter().zip(made.into_iter().flatten()) {
        out.images[i].png = png.map_err(|e| ErrorInfo::new(ErrorCode::Internal, e))?;
    }
    Ok(out)
}

fn decode(png: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .map_err(|e| e.to_string())?;
    let mut data = vec![0; r.output_buffer_size().ok_or("too large a picture")?];
    let info = r.next_frame(&mut data).map_err(|e| e.to_string())?;
    data.truncate(info.buffer_size());
    Ok((info.width, info.height, data))
}

/// Backgrounds, as numbers in a file, over which a see-through pixel should look right.
const OVER: [f32; 3] = [0.2, 0.5, 0.8];

fn decoded(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn encoded(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// The picture that, laid over others, looks as if the scene had been rendered in front of them,
/// from one before black and one before `light`.
///
/// Laid over as pictures are everywhere (browsers, paint programs, `compose`): by the numbers in
/// the files, not by the light they stand for. With shares of light shadows came out too dark.
fn join(dark: &[u8], bright: &[u8], light: f32) -> Result<Readback, String> {
    let (w, h, dark) = decode(dark)?;
    let (_, _, bright) = decode(bright)?;
    let lut = srgb_lut();
    let behind = OVER.map(decoded);
    let middle = OVER.iter().sum::<f32>() / 3.0;
    let spread: f32 = OVER.iter().map(|v| (v - middle).powi(2)).sum();
    let mut color = Vec::with_capacity(dark.len() / 3 * 4);
    for (d, b) in dark.chunks_exact(3).zip(bright.chunks_exact(3)) {
        if d == b {
            color.extend([d[0], d[1], d[2], 255]);
            continue;
        }
        let own = [d[0], d[1], d[2]].map(|v| lut[v as usize]);
        let through: f32 = b
            .iter()
            .zip(own)
            .map(|(b, o)| (lut[*b as usize] - o) / light)
            .sum::<f32>()
            / 3.0;
        let through = through.clamp(0.0, 1.0);
        // The line nearest to how it looks over darker and lighter ones: what it adds itself,
        // and the share of what is behind.
        let looks = own.map(|o| behind.map(|b| encoded(o + through * b)));
        let mean = looks.map(|l| l.iter().sum::<f32>() / 3.0);
        let slope = looks.iter().flat_map(|l| l.iter().zip(OVER));
        let slope: f32 = slope.map(|(l, v)| l * (v - middle)).sum::<f32>() / (3.0 * spread);
        let slope = slope.clamp(0.0, 1.0);
        let adds = mean.map(|m| (m - slope * middle).max(0.0));
        // What shines needs some cover to be shown at all.
        let most = adds.iter().fold(0.0, |a: f32, b| a.max(*b));
        let cover = (1.0 - slope).max(most).min(1.0);
        let cover8 = (cover * 255.0).round();
        if cover8 <= 0.0 {
            color.extend([0; 4]);
            continue;
        }
        let [r, g, b] = adds.map(|v| ((v / cover).min(1.0) * 255.0).round() as u8);
        color.extend([r, g, b, cover8 as u8]);
    }
    Ok(Readback {
        layers: Vec::new(),
        w,
        h,
        color,
        ids: Vec::new(),
        depth: Vec::new(),
    })
}

/// Gives the empty pixels round an object its colours, for steps that look at neighbours.
fn spread(r: &mut Readback) {
    let (w, h) = (r.w as usize, r.h as usize);
    let mut known: Vec<bool> = r.color.chunks_exact(4).map(|p| p[3] > 0).collect();
    for _ in 0..4 {
        let mut new = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if known[y * w + x] {
                    continue;
                }
                let (mut sum, mut n) = ([0u32; 3], 0);
                for v in y.saturating_sub(1)..(y + 2).min(h) {
                    for u in x.saturating_sub(1)..(x + 2).min(w) {
                        let i = v * w + u;
                        if known[i] {
                            (0..3).for_each(|k| sum[k] += u32::from(r.color[i * 4 + k]));
                            n += 1;
                        }
                    }
                }
                if n > 0 {
                    new.push((y * w + x, sum.map(|s| (s / n) as u8)));
                }
            }
        }
        for (i, c) in new {
            r.color[i * 4..i * 4 + 3].copy_from_slice(&c);
            known[i] = true;
        }
    }
}
