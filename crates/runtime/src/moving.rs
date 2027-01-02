//! Rendered frames as one moving picture.

/// The RGB (or, of see-through pictures, RGBA) pixels of a PNG this engine made.
pub fn pixels(png: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .map_err(|e| e.to_string())?;
    let mut rgb = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("the picture is too large")?
    ];
    reader.next_frame(&mut rgb).map_err(|e| e.to_string())?;
    Ok(rgb)
}

/// Width and height of a PNG.
pub fn size(png: &[u8]) -> Result<[u32; 2], String> {
    let reader = png::Decoder::new(std::io::Cursor::new(png));
    let reader = reader.read_info().map_err(|e| e.to_string())?;
    Ok([reader.info().width, reader.info().height])
}

/// A PNG of RGB or RGBA pixels.
pub fn still(pixels: &[u8], size: [u32; 2]) -> Result<Vec<u8>, String> {
    packed(pixels, size, png::Compression::default())
}

/// The same, a little larger but sooner.
pub fn hasty(pixels: &[u8], size: [u32; 2]) -> Result<Vec<u8>, String> {
    packed(pixels, size, png::Compression::Fast)
}

fn packed(pixels: &[u8], [w, h]: [u32; 2], how: png::Compression) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(match pixels.len() / (w as usize * h as usize).max(1) {
        4 => png::ColorType::Rgba,
        _ => png::ColorType::Rgb,
    });
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(how);
    let mut to = enc.write_header().map_err(|e| e.to_string())?;
    to.write_image_data(pixels).map_err(|e| e.to_string())?;
    to.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Order in which the dots of an 8 x 8 square fill up.
fn bayer(x: usize, y: usize) -> usize {
    (0..3).fold(0, |v, b| {
        let (x, y) = (x >> b & 1, y >> b & 1);
        v << 2 | (x ^ y) << 1 | y
    })
}

/// A frame of see-through pixels: a GIF has them or not, so half there is every other dot with
/// `dots`, else all there.
fn holey(w: u16, h: u16, rgba: &[u8], dots: bool) -> gif::Frame<'static> {
    let there = |(i, p): (usize, &[u8; 4])| {
        let (x, y) = (i % usize::from(w), i / usize::from(w));
        // The faintest of a shadow would be a few lost dots.
        let least = if dots { 48 + bayer(x, y) * 3 } else { 128 };
        usize::from(p[3]) >= least
    };
    let there: Vec<bool> = rgba.as_chunks().0.iter().enumerate().map(there).collect();
    // The colours are picked for what is there alone, laid out in rows (the last one filled up).
    let seen = there.iter().zip(rgba.as_chunks::<4>().0);
    let mut rgb: Vec<u8> = seen
        .filter(|(t, _)| **t)
        .flat_map(|(_, p)| [p[0], p[1], p[2]])
        .collect();
    let row = usize::from(w) * 3;
    let rows = rgb.len().div_ceil(row).max(1);
    let last = rgb.last_chunk::<3>().copied().unwrap_or_default();
    while rgb.len() < rows * row {
        rgb.extend(last);
    }
    let mut f = gif::Frame::from_rgb_speed(w, rows as u16, &rgb, 10);
    let mut colors: Vec<[u8; 3]> = f.palette.take().unwrap_or_default().as_chunks().0.to_vec();
    // One colour stands for nothing: a free one, or else the least used.
    let mut used = [0usize; 256];
    f.buffer.iter().for_each(|c| used[usize::from(*c)] += 1);
    let mut none = colors.len();
    let mut instead = 0;
    if none < 256 {
        colors.push([0; 3]);
    } else {
        none = (0..256).min_by_key(|i| used[*i]).unwrap_or(0);
        let far = |c: [u8; 3]| -> u32 {
            let d = [0, 1, 2].map(|k| u32::from(c[k].abs_diff(colors[none][k])));
            d.iter().map(|d| d * d).sum()
        };
        let others = (0..256).filter(|i| *i != none);
        instead = others.min_by_key(|i| far(colors[*i])).unwrap_or(0);
    }
    let mut seen = f.buffer.iter();
    let buffer: Vec<u8> = there
        .iter()
        .map(|t| match t.then(|| seen.next()).flatten() {
            Some(c) if usize::from(*c) == none => instead as u8,
            Some(c) => *c,
            None => none as u8,
        })
        .collect();
    gif::Frame {
        height: h,
        buffer: buffer.into(),
        palette: Some(colors.concat()),
        transparent: Some(none as u8),
        dispose: gif::DisposalMethod::Background,
        ..f
    }
}

/// An animated PNG that repeats for ever, from PNG frames of one size shown `seconds` each.
pub fn apng(frames: &[&[u8]], [w, h]: [u32; 2], seconds: f64) -> Result<Vec<u8>, String> {
    let text = |e: png::EncodingError| e.to_string();
    let mut out = Vec::new();
    let mut last = pixels(frames.first().ok_or("no frames")?)?;
    let n = last.len() / (w as usize * h as usize);
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(match n {
        4 => png::ColorType::Rgba,
        _ => png::ColorType::Rgb,
    });
    enc.set_depth(png::BitDepth::Eight);
    enc.set_animated(frames.len() as u32, 0).map_err(text)?;
    let ms = (seconds * 1000.0).round().clamp(1.0, 65535.0) as u16;
    enc.set_frame_delay(ms, 1000).map_err(text)?;
    enc.set_blend_op(png::BlendOp::Source).map_err(text)?;
    enc.set_dispose_op(png::DisposeOp::None).map_err(text)?;
    let mut enc = enc.write_header().map_err(text)?;
    enc.write_image_data(&last).map_err(text)?;
    let line = w as usize * n;
    for f in &frames[1..] {
        let now = pixels(f)?;
        // Only the rectangle that changes, one pixel at least.
        let rows = now.chunks_exact(line).zip(last.chunks_exact(line));
        let (mut lo, mut hi) = ([w as usize - 1, h as usize - 1], [0, 0]);
        for (y, (a, b)) in rows.enumerate() {
            let other = |(a, b): (&[u8], &[u8])| a != b;
            let first = a.chunks_exact(n).zip(b.chunks_exact(n)).position(other);
            let Some(first) = first else { continue };
            let end = a.chunks_exact(n).zip(b.chunks_exact(n)).rposition(other);
            lo = [lo[0].min(first), lo[1].min(y)];
            hi = [hi[0].max(end.unwrap_or(first)), y];
        }
        if lo[1] > hi[1] {
            (lo, hi) = ([0, 0], [0, 0]);
        }
        let part: Vec<u8> = (lo[1]..=hi[1])
            .flat_map(|y| &now[y * line + lo[0] * n..y * line + (hi[0] + 1) * n])
            .copied()
            .collect();
        enc.reset_frame_position().map_err(text)?;
        let size = [0, 1].map(|k| (hi[k] - lo[k] + 1) as u32);
        enc.set_frame_dimension(size[0], size[1]).map_err(text)?;
        enc.set_frame_position(lo[0] as u32, lo[1] as u32)
            .map_err(text)?;
        enc.write_image_data(&part).map_err(text)?;
        last = now;
    }
    enc.finish().map_err(text)?;
    Ok(out)
}

/// A GIF that repeats for ever, from PNG frames of one size shown `seconds` each. `dots`: see
/// [`holey`].
pub fn gif(
    frames: &[&[u8]],
    [w, h]: [u32; 2],
    seconds: f64,
    dots: bool,
) -> Result<Vec<u8>, String> {
    let side =
        |v: u32| u16::try_from(v).map_err(|_| "a GIF is at most 65535 pixels wide".to_owned());
    let (w, h) = (side(w)?, side(h)?);
    let mut out = Vec::new();
    let mut enc = gif::Encoder::new(&mut out, w, h, &[]).map_err(|e| e.to_string())?;
    enc.set_repeat(gif::Repeat::Infinite)
        .map_err(|e| e.to_string())?;
    // Times are whole hundredths; carrying the rest over keeps the overall speed right.
    let end = |i: usize| (i as f64 * seconds * 100.0).round();
    let one = |i: usize, png: &[u8]| -> Result<gif::Frame<'static>, String> {
        let rgb = pixels(png)?;
        let all = usize::from(w) * usize::from(h);
        let mut f = if rgb.len() == all * 4 {
            holey(w, h, &rgb, dots)
        } else {
            gif::Frame::from_rgb_speed(w, h, &rgb, 10)
        };
        f.delay = (end(i + 1) - end(i)).clamp(2.0, 65535.0) as u16;
        Ok(f)
    };
    // Picking each frame's 256 colours is the slow part.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for (k, part) in frames.chunks(threads).enumerate() {
        let made: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = part
                .iter()
                .enumerate()
                .map(|(i, f)| s.spawn(move || one(k * threads + i, f)))
                .collect();
            jobs.into_iter().map(|j| j.join()).collect()
        });
        for f in made {
            let f = f.map_err(|_| "making the GIF failed")??;
            enc.write_frame(&f).map_err(|e| e.to_string())?;
        }
    }
    drop(enc);
    Ok(out)
}
