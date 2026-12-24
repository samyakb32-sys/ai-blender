//! Opus, which is royalty-free and what MP4 files with AV1 pictures carry.

use crate::{Stereo, RATE};

/// Samples in a packet: 20 ms.
pub const PACKET: usize = RATE / 50;

/// Bits a second: no loss is heard.
const BITS: u32 = 160_000;

/// The sound as Opus packets of [`PACKET`] samples each.
pub fn opus([l, r]: &Stereo) -> Result<Vec<Vec<u8>>, String> {
    let mut enc = ropus::Encoder::builder(
        RATE as u32,
        ropus::Channels::Stereo,
        ropus::Application::Audio,
    )
    .bitrate(ropus::Bitrate::Bits(BITS))
    .vbr(true)
    .complexity(9)
    .build()
    .map_err(|e| format!("the sound could not be compressed: {e:?}"))?;
    let mut buf = vec![0u8; 4000];
    // A packet more, for the part the encoder keeps back.
    (0..(l.len() + enc.lookahead() as usize).div_ceil(PACKET))
        .map(|k| {
            let at = |s: &[f32], i: usize| s.get(k * PACKET + i).copied().unwrap_or(0.0);
            let pcm: Vec<f32> = (0..PACKET).flat_map(|i| [at(l, i), at(r, i)]).collect();
            let n = enc
                .encode_float(&pcm, &mut buf)
                .map_err(|e| format!("the sound could not be compressed: {e:?}"))?;
            Ok(buf[..n].to_vec())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{level_db, samples};

    #[test]
    fn a_tone_is_heard_again_after_packing() {
        let tone = |hz: f32| -> Vec<f32> {
            let w = std::f32::consts::TAU * hz / RATE as f32;
            (0..samples(1.0))
                .map(|i| (i as f32 * w).sin() * 0.4)
                .collect()
        };
        let both = [tone(440.0), tone(660.0)];
        let packets = opus(&both).unwrap();
        assert_eq!(packets.len(), 51);
        let mut dec = ropus::Decoder::new(RATE as u32, ropus::Channels::Stereo).unwrap();
        let mut heard = [Vec::new(), Vec::new()];
        for p in &packets {
            let mut pcm = vec![0.0f32; PACKET * 2];
            let n = dec
                .decode_float(p, &mut pcm, ropus::DecodeMode::Normal)
                .unwrap();
            for f in pcm[..n * 2].chunks_exact(2) {
                heard[0].push(f[0]);
                heard[1].push(f[1]);
            }
        }
        // 312 samples later, as the file says.
        for (a, b) in both.iter().zip(&heard) {
            let rest: Vec<f32> = (4800..43_200).map(|i| a[i] - b[i + 312]).collect();
            let db = level_db(&[&rest]) - level_db(&[a]);
            assert!(db < -20.0, "{db}");
        }
    }
}
