//! Sound files: WAV, MP3 and Ogg Vorbis, brought to [`RATE`].

use crate::{Stereo, RATE};

/// Longest sound kept from a file, in seconds.
pub const LONGEST: usize = 600;

/// Read a sound file, whichever of the three it is. Mono is heard on both sides.
pub fn read(bytes: &[u8]) -> Result<Stereo, String> {
    // The readers are other people's; a damaged file must not end the program.
    let made = std::panic::catch_unwind(|| {
        if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
            wav(bytes)
        } else if bytes.starts_with(b"OggS") {
            ogg(bytes)
        } else if nanomp3::detect(bytes) {
            mp3(bytes)
        } else {
            Err("it is not a WAV, MP3 or Ogg Vorbis file".to_owned())
        }
    });
    let (channels, rate, all) = made.map_err(|_| "the file is damaged".to_owned())??;
    if channels == 0 || all.len() < channels {
        return Err("there is no sound in it".into());
    }
    if !(1000..=768_000).contains(&rate) {
        return Err(format!(
            "it has {rate} samples a second, which cannot be right"
        ));
    }
    let frames = all.len() / channels;
    if frames / rate as usize > LONGEST {
        return Err(format!("it is longer than {} minutes", LONGEST / 60));
    }
    let side = |c: usize| -> Vec<f32> {
        let c = c.min(channels - 1);
        let clean = |v: f32| {
            if v.is_finite() {
                v.clamp(-8.0, 8.0)
            } else {
                0.0
            }
        };
        let one = all
            .chunks_exact(channels)
            .map(|f| clean(f[c]))
            .collect::<Vec<_>>();
        resample(&one, f64::from(rate) / RATE as f64)
    };
    Ok(if channels == 1 {
        let one = side(0);
        [one.clone(), one]
    } else {
        [side(0), side(1)]
    })
}

/// (channels, samples a second, all channels in turn).
type Raw = (usize, u32, Vec<f32>);

fn wav(b: &[u8]) -> Result<Raw, String> {
    let u16_at = |b: &[u8], i: usize| b.get(i..i + 2).map(|v| u16::from_le_bytes([v[0], v[1]]));
    let u32_at = |b: &[u8], i: usize| {
        b.get(i..i + 4)
            .map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
    };
    let (mut at, mut format) = (12, None);
    while let (Some(id), Some(size)) = (b.get(at..at + 4), u32_at(b, at + 4)) {
        let start = at + 8;
        // A recorder that was cut off leaves a size that is too large.
        let end = start.saturating_add(size as usize).min(b.len());
        let part = &b[start.min(end)..end];
        match id {
            b"fmt " => {
                let get = |i| u16_at(part, i).ok_or("the WAV header is cut off");
                let mut kind = get(0)?;
                if kind == 0xfffe {
                    kind = get(24)?;
                }
                let rate = u32_at(part, 4).ok_or("the WAV header is cut off")?;
                format = Some((kind, get(2)? as usize, rate, get(14)?));
            }
            b"data" => {
                let (kind, channels, rate, bits) = format.ok_or("the WAV file has no format")?;
                let whole =
                    |n: usize, f: &dyn Fn(&[u8]) -> f32| part.chunks_exact(n).map(f).collect();
                let all: Vec<f32> = match (kind, bits) {
                    (1, 8) => whole(1, &|v| (f32::from(v[0]) - 128.0) / 128.0),
                    (1, 16) => whole(2, &|v| {
                        f32::from(i16::from_le_bytes([v[0], v[1]])) / 32768.0
                    }),
                    (1, 24) => whole(3, &|v| {
                        (i32::from_le_bytes([0, v[0], v[1], v[2]]) >> 8) as f32 / 8_388_608.0
                    }),
                    (1, 32) => whole(4, &|v| {
                        i32::from_le_bytes([v[0], v[1], v[2], v[3]]) as f32 / 2_147_483_648.0
                    }),
                    (3, 32) => whole(4, &|v| f32::from_le_bytes([v[0], v[1], v[2], v[3]])),
                    (3, 64) => whole(8, &|v| {
                        let v: [u8; 8] = v.try_into().unwrap_or_default();
                        f64::from_le_bytes(v) as f32
                    }),
                    _ => {
                        return Err(format!(
                            "this kind of WAV (format {kind}, {bits} bits) is not read; save it as \
                             16-bit PCM"
                        ))
                    }
                };
                return Ok((channels, rate, all));
            }
            _ => {}
        }
        at = end + (size as usize & 1);
    }
    Err("the WAV file has no sound in it".into())
}

fn mp3(b: &[u8]) -> Result<Raw, String> {
    let mut r =
        nanomp3::Reader::<_, f32>::new(std::io::Cursor::new(b)).map_err(|e| e.to_string())?;
    let rate = r.sample_rate();
    let channels = r.channels().map_or(0, |c| c as usize);
    let (mut all, mut buf) = (Vec::new(), vec![0.0f32; 8192]);
    let most = (LONGEST + 1) * rate as usize * channels.max(1);
    while all.len() <= most {
        let n = r.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        all.extend_from_slice(&buf[..n]);
    }
    Ok((channels, rate, all))
}

fn ogg(b: &[u8]) -> Result<Raw, String> {
    let says = |e: lewton::VorbisError| format!("not an Ogg Vorbis file this can read ({e})");
    let mut r = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(b)).map_err(says)?;
    let (channels, rate) = (
        r.ident_hdr.audio_channels as usize,
        r.ident_hdr.audio_sample_rate,
    );
    let mut all = Vec::new();
    let most = (LONGEST + 1) * rate as usize * channels.max(1);
    while all.len() <= most {
        let Some(p) = r.read_dec_packet_itl().map_err(says)? else {
            break;
        };
        all.extend(p.iter().map(|v| f32::from(*v) / 32768.0));
    }
    Ok((channels, rate, all))
}

/// Read `a` at `step` of its samples for each one that comes out, without the false tones
/// that skipping samples makes.
pub fn resample(a: &[f32], step: f64) -> Vec<f32> {
    if (step - 1.0).abs() < 1e-9 || a.is_empty() {
        return a.to_vec();
    }
    const WIDE: isize = 12;
    const FINE: usize = 256;
    // Tones the new rate cannot hold are left out.
    let cut = (1.0 / step).min(1.0);
    let reach = (WIDE as f64 / cut).ceil() as isize;
    let kernel: Vec<f32> = (0..=(reach as usize + 1) * FINE)
        .map(|i| {
            let x = i as f64 / FINE as f64;
            let w = x * cut / WIDE as f64;
            if w >= 1.0 {
                return 0.0;
            }
            let y = std::f64::consts::PI * x * cut;
            let sinc = if y < 1e-9 { 1.0 } else { y.sin() / y };
            (sinc * cut * (0.5 + 0.5 * (std::f64::consts::PI * w).cos())) as f32
        })
        .collect();
    let n = (a.len() as f64 / step).ceil() as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let mid = x.floor() as isize;
            let from = (mid - reach + 1).max(0);
            let to = (mid + reach).min(a.len() as isize - 1);
            (from..=to)
                .map(|k| {
                    let d = (x - k as f64).abs() * FINE as f64;
                    let (j, part) = (d as usize, d.fract() as f32);
                    let w = kernel.get(j).map_or(0.0, |v| {
                        v + (kernel.get(j + 1).copied().unwrap_or(0.0) - v) * part
                    });
                    a[k as usize] * w
                })
                .sum()
        })
        .collect()
}

/// A 16-bit stereo WAV file.
pub fn wav_bytes([l, r]: &Stereo) -> Vec<u8> {
    let size = (l.len() * 4) as u32;
    let mut out = Vec::with_capacity(44 + size as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    for v in [1u16, 2] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(RATE as u32).to_le_bytes());
    out.extend_from_slice(&(RATE as u32 * 4).to_le_bytes());
    for v in [4u16, 16] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    for (a, b) in l.iter().zip(r) {
        for v in [a, b] {
            let v = (v * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples;
    use std::f32::consts::TAU;

    #[test]
    fn a_wav_comes_back_as_it_was_and_damage_is_an_error() {
        let tone: Vec<f32> = (0..4800)
            .map(|i| (TAU * 440.0 * i as f32 / 48e3).sin() * 0.5)
            .collect();
        let quiet: Vec<f32> = tone.iter().map(|v| v * 0.5).collect();
        let bytes = wav_bytes(&[tone.clone(), quiet]);
        let [l, r] = read(&bytes).unwrap();
        assert_eq!(l.len(), 4800);
        assert!(l.iter().zip(&tone).all(|(a, b)| (a - b).abs() < 1e-4));
        assert!((crate::peak(&r) - 0.25).abs() < 1e-3);
        for cut in [0, 3, 11, 13, 20, 30, 43] {
            assert!(read(&bytes[..cut]).is_err(), "{cut}");
        }
        // Cut off in the middle, what is there is played.
        assert_eq!(read(&bytes[..44 + 400]).unwrap()[0].len(), 100);
        assert!(read(b"hello, this is not a sound at all").is_err());
        let mut dice = crate::Dice::new(5);
        for head in [
            &b"OggS"[..],
            b"\xff\xfb\x90\x00",
            b"ID3\x04",
            b"RIFF\0\0\0\0WAVEfmt ",
        ] {
            let junk = (0..3000).map(|_| (dice.unit() * 256.0) as u8);
            let _ = read(&head.iter().copied().chain(junk).collect::<Vec<_>>());
        }
    }

    #[test]
    fn another_rate_keeps_the_pitch_and_makes_no_false_tones() {
        // 1000 Hz at 44100 a second, and one of 15 kHz read at double speed: too high to hear.
        let tone = |hz: f32, rate: f32| -> Vec<f32> {
            (0..rate as usize)
                .map(|i| (TAU * hz * i as f32 / rate).sin())
                .collect()
        };
        let up = resample(&tone(1000.0, 44_100.0), 44_100.0 / RATE as f64);
        assert_eq!(up.len(), samples(1.0));
        let want = tone(1000.0, RATE as f32);
        let middle = 1000..47_000;
        let worst = middle
            .clone()
            .map(|i| (up[i] - want[i]).abs())
            .fold(0.0, f32::max);
        assert!(worst < 0.01, "{worst}");
        let gone = resample(&tone(15_000.0, 48_000.0), 2.0);
        assert!(crate::peak(&gone[500..23_000]) < 0.01);
    }
}
