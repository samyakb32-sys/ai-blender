//! Rendered frames as one moving picture.

/// The RGB pixels of a PNG this engine made.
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

/// A GIF that repeats for ever, from PNG frames of one size shown `seconds` each.
pub fn gif(frames: &[&[u8]], [w, h]: [u32; 2], seconds: f64) -> Result<Vec<u8>, String> {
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
        let mut f = gif::Frame::from_rgb_speed(w, h, &rgb, 10);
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
