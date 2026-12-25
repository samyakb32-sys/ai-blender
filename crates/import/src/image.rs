//! Pictures of any common kind as PNG, which is all the engine holds, and the packing of
//! roughness and metal into one picture (G and B), as glTF and the renderer want them.

use image::{DynamicImage, ImageFormat, RgbImage};
use std::io::Cursor;

/// Largest side read.
const MOST: u32 = 8192;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// A PNG as it is; JPEG, TGA and BMP turned into one. TGA is known by its name only.
pub fn to_png(bytes: Vec<u8>, name: &str) -> Result<Vec<u8>, String> {
    if bytes.starts_with(PNG) {
        return Ok(bytes);
    }
    encode(&read(&bytes, name)?)
}

/// Any common picture, decoded.
pub fn read(bytes: &[u8], name: &str) -> Result<DynamicImage, String> {
    let format = image::guess_format(bytes).ok().or_else(|| {
        let tga = name.to_ascii_lowercase().ends_with(".tga");
        tga.then_some(ImageFormat::Tga)
    });
    let format = format.ok_or("not a PNG, JPEG, TGA or BMP picture")?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST);
    limits.max_image_height = Some(MOST);
    reader.limits(limits);
    reader.decode().map_err(|e| format!("bad picture: {e}"))
}

pub fn encode(img: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    // Eight bits each; four numbers only where some of it is see-through.
    let img = if img.color().has_alpha() {
        DynamicImage::ImageRgba8(img.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(img.to_rgb8())
    };
    img.write_to(&mut out, ImageFormat::Png)
        .map_err(|e| format!("cannot write the picture: {e}"))?;
    Ok(out.into_inner())
}

/// One number per pixel of a picture: which channel, and `1 - it` if asked.
pub struct Channel<'a> {
    pub png: &'a [u8],
    pub channel: usize,
    pub inverted: bool,
}

/// Roughness and metal in one picture, as large as the larger of the two.
pub fn pack(rough: Option<Channel>, metal: Option<Channel>) -> Result<Vec<u8>, String> {
    let open = |c: &Option<Channel>| -> Result<_, String> {
        let Some(c) = c else { return Ok(None) };
        Ok(Some((read(c.png, "")?.to_rgba8(), c.channel, c.inverted)))
    };
    let (rough, metal) = (open(&rough)?, open(&metal)?);
    let both = [&rough, &metal];
    let size = |k: fn(&image::RgbaImage) -> u32| {
        let all = both.iter().filter_map(|c| c.as_ref().map(|c| k(&c.0)));
        all.max().unwrap_or(1)
    };
    let (w, h) = (size(|i| i.width()), size(|i| i.height()));
    let at = |c: &Option<(image::RgbaImage, usize, bool)>, x: u32, y: u32| match c {
        None => 255,
        Some((img, k, inverted)) => {
            let from = |v: u32, long: u32, own: u32| {
                (u64::from(v) * u64::from(own) / u64::from(long)) as u32
            };
            let v = img
                .get_pixel(from(x, w, img.width()), from(y, h, img.height()))
                .0[*k];
            if *inverted {
                255 - v
            } else {
                v
            }
        }
    };
    let out = RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([255, at(&rough, x, y), at(&metal, x, y)])
    });
    encode(&DynamicImage::ImageRgb8(out))
}

/// One channel of a picture, times a number, as a grey one.
pub fn grey(png: &[u8], channel: usize, by: f64) -> Result<Vec<u8>, String> {
    let img = read(png, "")?.to_rgba8();
    let out = image::GrayImage::from_fn(img.width(), img.height(), |x, y| {
        let v = f64::from(img.get_pixel(x, y).0[channel]);
        image::Luma([(v * by).round().clamp(0.0, 255.0) as u8])
    });
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageLuma8(out)
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|e| format!("cannot write the picture: {e}"))?;
    Ok(png.into_inner())
}

/// An sRGB picture times a linear colour.
pub fn tint(png: &[u8], by: [f64; 3]) -> Result<Vec<u8>, String> {
    let mut img = read(png, "")?.to_rgba8();
    let by = by.map(|b| b.clamp(0.0, 1.0));
    let tables = by.map(|b| {
        std::array::from_fn::<u8, 256, _>(|v| {
            (to_srgb(from_srgb(v as f64 / 255.0) * b) * 255.0).round() as u8
        })
    });
    for p in img.pixels_mut() {
        for k in 0..3 {
            p.0[k] = tables[k][p.0[k] as usize];
        }
    }
    let plain = img.pixels().all(|p| p.0[3] == 255);
    let img = DynamicImage::ImageRgba8(img);
    if plain {
        return encode(&DynamicImage::ImageRgb8(img.to_rgb8()));
    }
    encode(&img)
}

pub fn from_srgb(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

pub fn to_srgb(v: f64) -> f64 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Most pictures of a moving one, and most pixels of all of them together.
pub const MOST_FRAMES: usize = 600;
const MOST_PIXELS: f64 = 160e6;

/// A picture that follows others: PNG bytes, and how many seconds it stays.
pub type Still = (Vec<u8>, f64);

/// Whether a file may hold several pictures.
pub fn may_move(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF8") || is_apng(bytes)
}

/// Whether an `acTL` chunk comes before the pixels.
fn is_apng(bytes: &[u8]) -> bool {
    let mut at = PNG.len();
    while bytes.starts_with(PNG) {
        let Some(head) = bytes.get(at..at + 8) else {
            return false;
        };
        match &head[4..] {
            b"acTL" => return true,
            b"IDAT" => return false,
            _ => {}
        }
        let long = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        at = match at.checked_add(12).and_then(|a| a.checked_add(long)) {
            Some(next) => next,
            None => return false,
        };
    }
    false
}

/// The pictures of an animated GIF or PNG, none more than `most` pixels on a side.
pub fn moving(bytes: &[u8], most: u32) -> Result<Vec<Still>, String> {
    use image::AnimationDecoder;
    let bad = |e: image::ImageError| format!("bad moving picture: {e}");
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MOST);
    limits.max_image_height = Some(MOST);
    let frames = || -> Result<image::Frames<'_>, String> {
        if bytes.starts_with(PNG) {
            let d = image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), limits.clone());
            return Ok(d.map_err(bad)?.apng().map_err(bad)?.into_frames());
        }
        let mut d = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(bad)?;
        image::ImageDecoder::set_limits(&mut d, limits.clone()).map_err(bad)?;
        Ok(d.into_frames())
    };
    // How many there are says how large each may be.
    let mut count = 0usize;
    for f in frames()? {
        f.map_err(bad)?;
        count += 1;
        if count > MOST_FRAMES {
            return Err(format!(
                "more than {MOST_FRAMES} pictures: use a shorter one"
            ));
        }
    }
    let mut out = Vec::with_capacity(count);
    for f in frames()? {
        let f = f.map_err(bad)?;
        let (a, b) = f.delay().numer_denom_ms();
        let ms = f64::from(a) / f64::from(b.max(1));
        // As browsers do: no time given means ten a second.
        let seconds = if ms < 11.0 { 0.1 } else { ms / 1000.0 };
        let img = fitting(DynamicImage::ImageRgba8(f.into_buffer()), most, count);
        out.push((plainest(&img)?, seconds));
    }
    if out.is_empty() {
        return Err("no pictures in it".into());
    }
    Ok(out)
}

/// Pictures from files, all made as large as the first, each to stay `seconds`.
pub fn sequence(
    files: &[(Vec<u8>, String)],
    most: u32,
    seconds: f64,
) -> Result<Vec<Still>, String> {
    let mut size = None;
    let mut out = Vec::with_capacity(files.len());
    for (bytes, name) in files {
        let img = read(bytes, name).map_err(|e| format!("'{name}': {e}"))?;
        let img = match size {
            None => fitting(img, most, files.len()),
            Some((w, h)) if (img.width(), img.height()) != (w, h) => {
                img.resize_exact(w, h, image::imageops::FilterType::Triangle)
            }
            Some(_) => img,
        };
        size = Some((img.width(), img.height()));
        out.push((plainest(&img)?, seconds));
    }
    Ok(out)
}

/// Made smaller if it is too large for one of `count`.
fn fitting(img: DynamicImage, most: u32, count: usize) -> DynamicImage {
    let (w, h) = (f64::from(img.width()), f64::from(img.height()));
    let room = (MOST_PIXELS / count.max(1) as f64 / (w * h)).sqrt();
    let by = room.min(f64::from(most) / w.max(h));
    if by >= 1.0 {
        return img;
    }
    let to = |v: f64| ((v * by) as u32).max(1);
    img.resize_exact(to(w), to(h), image::imageops::FilterType::Triangle)
}

/// Without alpha if it is solid all over.
fn plainest(img: &DynamicImage) -> Result<Vec<u8>, String> {
    let rgba = img.to_rgba8();
    if rgba.pixels().all(|p| p.0[3] == 255) {
        return encode(&DynamicImage::ImageRgb8(img.to_rgb8()));
    }
    encode(&DynamicImage::ImageRgba8(rgba))
}
