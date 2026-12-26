//! Pictures of a video file. The program `ffmpeg` reads it, in a process of its own: there are
//! too many ways to write a video, and most of them are patented.

use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_scene::ops::{FilmPart, Reel};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

const PROGRAM: &str = "ffmpeg";
/// Longest side and most pixels of a video that is read.
const MOST_SIDE: f64 = 8192.0;
/// Most bytes of all its pictures together.
const MOST_BYTES: u64 = 1 << 30;

/// Whether a file's name says that it is a video.
pub fn is_video(path: &str) -> bool {
    let end = path.rsplit('.').next().unwrap_or_default();
    ["mp4", "mov", "m4v", "webm", "mkv", "avi"]
        .iter()
        .any(|e| end.eq_ignore_ascii_case(e))
}

/// How it is packed, by its first bytes: `ffmpeg` may not guess, for some kinds of file are lists
/// of other files.
fn packing(head: &[u8]) -> Option<&'static str> {
    match head {
        [_, _, _, _, b'f', b't', b'y', b'p', ..]
        | [_, _, _, _, b'm', b'o', b'o', b'v', ..]
        | [_, _, _, _, b'w', b'i', b'd', b'e', ..]
        | [_, _, _, _, b'm', b'd', b'a', b't', ..]
        | [_, _, _, _, b'f', b'r', b'e', b'e', ..] => Some("mov"),
        [0x1A, 0x45, 0xDF, 0xA3, ..] => Some("matroska"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'A', b'V', b'I', ..] => Some("avi"),
        _ => None,
    }
}

/// What `ffmpeg` says of a video: its size, pictures per second and, if known, seconds.
#[derive(Debug, PartialEq)]
struct Told {
    size: [f64; 2],
    /// It is large and does not say how its colours are written: as in all large ones.
    large: bool,
    fps: f64,
    long: Option<f64>,
}

fn told(text: &str) -> Option<Told> {
    let line = text.lines().find(|l| l.contains(" Video: "))?;
    let size = line.split([',', ' ']).find_map(|word| {
        let (w, h) = word.split_once('x')?;
        let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
        // A tag is written 0x31637661.
        (w > 0 && h > 0).then_some([f64::from(w), f64::from(h)])
    })?;
    let fps = line.split(',').find_map(|part| {
        let part = part.trim();
        let n = part.strip_suffix(" fps").or(part.strip_suffix(" tbr"))?;
        n.parse::<f64>().ok().filter(|f| *f > 0.0)
    });
    let long = text.lines().find_map(|l| {
        let time = l.trim().strip_prefix("Duration: ")?.split(',').next()?;
        let parts = time.split(':').map(|n| n.trim().parse::<f64>().ok());
        let parts = parts.collect::<Option<Vec<f64>>>()?;
        Some(parts.iter().fold(0.0, |all, n| all * 60.0 + n))
    });
    let named = ["bt709", "bt2020", "bt470", "smpte", "gbr", "rgb"];
    Some(Told {
        size,
        large: size[1].min(size[0]) >= 700.0 && !named.iter().any(|n| line.contains(n)),
        fps: fps.unwrap_or(30.0),
        long,
    })
}

/// Pictures per second as `ffmpeg` writes them, exactly: 29.97 is 30000/1001.
fn exact(fps: f64) -> (String, f64) {
    let ntsc = (fps * 1.001).round();
    if (fps * 1.001 - ntsc).abs() < 0.006 && (fps - fps.round()).abs() > 0.006 {
        return (format!("{}/1001", ntsc * 1000.0), ntsc / 1.001);
    }
    (format!("{fps}"), fps)
}

fn command(kind: &str) -> Command {
    let mut c = Command::new(PROGRAM);
    c.args(["-hide_banner", "-nostdin", "-protocol_whitelist", "file"]);
    c.args(["-f", kind]);
    c.stdin(Stdio::null());
    c
}

fn no_program(e: &std::io::Error, name: &str) -> ErrorInfo {
    if e.kind() != std::io::ErrorKind::NotFound {
        return ErrorInfo::new(ErrorCode::Io, format!("{name}: {PROGRAM}: {e}"));
    }
    let m = format!("{name}: videos are read with the program {PROGRAM}, which is not installed");
    ErrorInfo::new(ErrorCode::Io, m).with_hint(
        "Install it (apt-get install ffmpeg, brew install ffmpeg, winget install ffmpeg), or give \
         the pictures: {\"frames\":[\"clip/*.jpg\"],\"fps\":30}.",
    )
}

/// How a file is packed, or that it is no video.
fn kind_of(full: &Path, name: &str) -> Result<&'static str, ErrorInfo> {
    let io = |e: std::io::Error| ErrorInfo::new(ErrorCode::Io, format!("{name}: {e}"));
    let mut head = Vec::new();
    let file = std::fs::File::open(full).map_err(io)?;
    file.take(16).read_to_end(&mut head).map_err(io)?;
    packing(&head).ok_or_else(|| {
        let m = format!("{name}: this is no video in MP4, MOV, WebM, MKV or AVI");
        ErrorInfo::new(ErrorCode::InvalidValue, m)
    })
}

/// The first `most` bytes that a command writes, what it says of errors, and whether it ended
/// well.
fn heard(mut c: Command, most: u64, name: &str) -> Result<(Vec<u8>, String, bool), ErrorInfo> {
    let io = |e: std::io::Error| ErrorInfo::new(ErrorCode::Io, format!("{name}: {e}"));
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| no_program(&e, name))?;
    let errors = child.stderr.take();
    let words = std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Some(mut e) = errors {
            // What is too much is read too, or the program would wait.
            let _ = e.by_ref().take(4096).read_to_end(&mut all);
            let _ = std::io::copy(&mut e, &mut std::io::sink());
        }
        String::from_utf8_lossy(&all).into_owned()
    });
    let mut bytes = Vec::new();
    let got = match child.stdout.take() {
        Some(o) => o.take(most).read_to_end(&mut bytes),
        None => Ok(0),
    };
    // It ends by itself, or as nobody listens any more.
    let end = child.wait().map_err(io)?;
    let words = words.join().unwrap_or_default();
    got.map_err(io)?;
    // `[mov @ 0x55d9faa1cd80] what is wrong`
    let first = words.lines().next().unwrap_or_default();
    let first = first.rsplit_once("] ").map_or(first, |(_, m)| m).to_owned();
    Ok((bytes, first, end.success()))
}

/// The sound of the video `full` as a WAV file.
pub fn sound(full: &Path, name: &str) -> Result<Vec<u8>, ErrorInfo> {
    let mut c = command(kind_of(full, name)?);
    c.args(["-v", "error", "-i"]).arg(full);
    c.args(["-vn", "-sn", "-dn", "-ac", "2", "-ar", "48000"]);
    c.args(["-f", "wav", "-bitexact", "-"]);
    let (mut bytes, why, well) = heard(c, MOST_BYTES, name)?;
    if !well || bytes.len() < 48 {
        let m = format!("{name}: no sound can be read from it ({why})");
        return Err(ErrorInfo::new(ErrorCode::InvalidValue, m));
    }
    // Written in one go, the sizes at its start are not known yet.
    let all = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&(all - 8).to_le_bytes());
    if let Some(k) = bytes[..200.min(bytes.len())]
        .windows(4)
        .position(|w| w == b"data")
    {
        bytes[k + 4..k + 8].copy_from_slice(&(all - k as u32 - 8).to_le_bytes());
    }
    Ok(bytes)
}

/// The pictures of the video `full`, which is called `name`, as JPEG files.
pub fn read(full: &Path, name: &str, part: &FilmPart) -> Result<Reel, ErrorInfo> {
    let bad = |m: String| ErrorInfo::new(ErrorCode::InvalidValue, format!("{name}: {m}"));
    let kind = kind_of(full, name)?;
    let out = command(kind).arg("-i").arg(full).output();
    let out = out.map_err(|e| no_program(&e, name))?;
    let said = String::from_utf8_lossy(&out.stderr);
    let t = told(&said)
        .ok_or_else(|| bad("no pictures can be read from it: it is damaged or cut short".into()))?;
    if t.size.iter().any(|s| *s > MOST_SIDE) {
        return Err(bad(format!("sides are limited to {MOST_SIDE} pixels")));
    }
    if let Some(long) = t.long.filter(|l| part.start >= *l) {
        return Err(bad(format!(
            "it is {long:.2} s long, so nothing starts at {} s",
            part.start
        )));
    }
    let (rate, fps) = exact(part.fps.unwrap_or(t.fps.min(30.0)));
    let left = t.long.map(|l| l - part.start);
    let wanted = part.seconds.or(left);
    let count = wanted.map_or(part.most as f64, |s| (s * fps).ceil());
    let count = count.clamp(1.0, part.most as f64);
    let [w, h] = t.size;
    let by = (part.pixels / count / (w * h)).sqrt();
    let by = by.min(f64::from(part.side) / w.max(h)).min(1.0);
    let mut c = command(kind);
    c.args(["-v", "error"]);
    if part.start > 0.0 {
        c.args(["-ss", &part.start.to_string()]);
    }
    c.arg("-i").arg(full);
    if let Some(s) = part.seconds {
        c.args(["-t", &s.to_string()]);
    }
    let even = |side: &str| format!("max(2\\,2*round({side}*{by:.6}/2))");
    let sieve = format!(
        "fps={rate},scale=w={}:h={}:flags=area:in_color_matrix={}:out_color_matrix=bt601:out_range=pc",
        even("iw"),
        even("ih"),
        if t.large { "bt709" } else { "auto" },
    );
    c.args(["-an", "-sn", "-dn", "-vf", &sieve]);
    c.args(["-frames:v", &(count as usize).to_string()]);
    c.args(["-f", "image2pipe", "-c:v", "mjpeg", "-q:v", "2"]);
    c.args(["-pix_fmt", "yuvj444p", "-"]);
    let (bytes, why, well) = heard(c, MOST_BYTES, name)?;
    if bytes.len() as u64 >= MOST_BYTES {
        return Err(bad("too much for one go: take a shorter part".into()));
    }
    let stills = apart(&bytes);
    if stills.is_empty() {
        return Err(bad(format!("no pictures can be read from it ({why})")));
    }
    if !well {
        return Err(bad(format!("it is damaged: {why}")));
    }
    let shown = stills.len() as f64 / fps;
    Ok(Reel {
        cut: part.seconds.or(left).is_some_and(|w| w > shown + 1.5 / fps)
            && stills.len() >= part.most,
        long: t.long,
        fps,
        stills,
    })
}

/// JPEG files that follow one another. Their pixels never hold the end's sign.
fn apart(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while let Some(k) = bytes[at..].windows(2).position(|w| w == [0xFF, 0xD9]) {
        at += k + 2;
        out.push(bytes[start..at].to_vec());
        start = at;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ffmpeg_says_is_understood() {
        let text = "Input #0, mov,mp4,m4a, from 'a, 3x4 fps.mp4':\n  Duration: 00:01:02.50, start: 0.0\n  \
            Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709), \
            1920x1080 [SAR 1:1 DAR 16:9], 4500 kb/s, 29.97 fps, 30k tbn (default)\n";
        let t = told(text).unwrap();
        assert_eq!(t.size, [1920.0, 1080.0]);
        assert_eq!((t.fps, t.long, t.large), (29.97, Some(62.5), false));
        assert_eq!(
            told("Duration: N/A\nStream #0:0: Audio: aac, 44100 Hz"),
            None
        );
    }

    #[test]
    fn rates_are_exact() {
        assert_eq!(exact(30.0), ("30".into(), 30.0));
        assert_eq!(exact(29.97).0, "30000/1001");
        assert_eq!(exact(23.98).0, "24000/1001");
        assert_eq!(exact(23.976).0, "24000/1001");
        assert_eq!(exact(25.0).0, "25");
        assert_eq!(exact(12.5).0, "12.5");
    }

    #[test]
    fn lists_of_other_files_are_no_videos() {
        for head in [
            &b"#EXTM3U\nfile"[..],
            b"ffconcat version",
            b"",
            b"\x89PNG\r\n\x1a\n",
        ] {
            assert_eq!(packing(head), None);
        }
        assert_eq!(packing(b"\0\0\0\x20ftypisom"), Some("mov"));
    }
}
