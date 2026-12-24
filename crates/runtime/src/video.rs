//! Rendered frames as a video: AV1 pictures and Opus sound (both royalty-free) in an MP4 file.

use muxide::api::{AudioCodec, Muxer, MuxerBuilder, VideoCodec};
use rav1e::prelude::*;

/// Pictures compressed at once share the threads of the encoder; these many are read ahead.
const AHEAD: usize = 8;

/// An MP4 from PNG frames of one size shown `seconds` each.
pub fn mp4(frames: &[&[u8]], [w, h]: [u32; 2], seconds: f64) -> Result<Vec<u8>, String> {
    let mut tape = Tape::new([w, h], seconds, false)?;
    for part in frames.chunks(AHEAD) {
        let read: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = part
                .iter()
                .map(|png| s.spawn(move || crate::moving::pixels(png).map(|p| planes(&p, w, h))))
                .collect();
            jobs.into_iter().map(|j| j.join()).collect()
        });
        for planes in read {
            tape.add_planes(&planes.map_err(|_| "reading a frame failed")??)?;
        }
    }
    tape.finish(&[])
}

/// A video that is being recorded, picture by picture.
pub struct Tape {
    ctx: Context<u8>,
    mux: Muxer<Vec<u8>>,
    size: [u32; 2],
    /// A picture is shown this long.
    seconds: f64,
    sent: usize,
    done: usize,
}

impl Tape {
    pub fn new([w, h]: [u32; 2], seconds: f64, sound: bool) -> Result<Self, String> {
        let fps = 1.0 / seconds;
        let mut enc = EncoderConfig::with_speed_preset(9);
        enc.width = w as usize;
        enc.height = h as usize;
        enc.bit_depth = 8;
        enc.chroma_sampling = ChromaSampling::Cs420;
        enc.pixel_range = PixelRange::Limited;
        enc.color_description = Some(ColorDescription {
            color_primaries: ColorPrimaries::BT709,
            transfer_characteristics: TransferCharacteristics::BT709,
            matrix_coefficients: MatrixCoefficients::BT709,
        });
        enc.time_base = Rational::new(1000, (fps * 1000.0).round().max(1.0) as u64);
        // 0 is lossless, 255 the smallest file; here no loss is seen.
        enc.quantizer = 70;
        enc.max_key_frame_interval = 60;
        // Pictures come out in the order they went in, which every player takes.
        enc.low_latency = true;
        enc.speed_settings.rdo_lookahead_frames = 1;
        // Tiles are compressed side by side.
        enc.tiles = if w * h > 256 * 256 { 4 } else { 1 };
        let config = Config::new().with_encoder_config(enc);
        let ctx: Context<u8> = config.new_context().map_err(|e| e.to_string())?;
        let mut mux = MuxerBuilder::new(Vec::new()).video(VideoCodec::Av1, w, h, fps);
        if sound {
            mux = mux.audio(AudioCodec::Opus, engine3d_sound::RATE as u32, 2);
        }
        Ok(Self {
            ctx,
            mux: mux.build().map_err(|e| e.to_string())?,
            size: [w, h],
            seconds,
            sent: 0,
            done: 0,
        })
    }

    /// The next picture, as RGB.
    pub fn add(&mut self, rgb: &[u8]) -> Result<(), String> {
        let [w, h] = self.size;
        self.add_planes(&planes(rgb, w, h))
    }

    fn add_planes(&mut self, planes: &[(Vec<u8>, usize); 3]) -> Result<(), String> {
        let mut f = self.ctx.new_frame();
        for (to, (from, stride)) in f.planes.iter_mut().zip(planes) {
            to.copy_from_raw_u8(from, *stride, 1);
        }
        self.ctx.send_frame(f).map_err(|e| e.to_string())?;
        self.sent += 1;
        self.drain()
    }

    fn drain(&mut self) -> Result<(), String> {
        loop {
            match self.ctx.receive_packet() {
                Ok(p) => {
                    let key = p.frame_type == FrameType::KEY;
                    self.mux
                        .write_video(self.done as f64 * self.seconds, &p.data, key)
                        .map_err(|e| e.to_string())?;
                    self.done += 1;
                }
                Err(EncoderStatus::Encoded) => {}
                Err(EncoderStatus::NeedMoreData | EncoderStatus::LimitReached) => return Ok(()),
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    /// The file, with the sound as Opus packets.
    pub fn finish(mut self, sound: &[Vec<u8>]) -> Result<Vec<u8>, String> {
        self.ctx.flush();
        self.drain()?;
        if self.done != self.sent {
            let (done, sent) = (self.done, self.sent);
            return Err(format!("{done} of {sent} frames were compressed"));
        }
        let long = engine3d_sound::encode::PACKET as f64 / engine3d_sound::RATE as f64;
        for (i, packet) in sound.iter().enumerate() {
            self.mux
                .write_audio(i as f64 * long, packet)
                .map_err(|e| e.to_string())?;
        }
        self.mux.finish_in_place().map_err(|e| e.to_string())?;
        Ok(self.mux.into_writer())
    }
}

/// Brightness, and at half the size blueness and redness (BT.709), each with its row length.
fn planes(rgb: &[u8], w: u32, h: u32) -> [(Vec<u8>, usize); 3] {
    let (w, h) = (w as usize, h as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let at = |x: usize, y: usize| {
        let i = (y.min(h - 1) * w + x.min(w - 1)) * 3;
        [0, 1, 2].map(|k| f32::from(rgb[i + k]))
    };
    let luma = |[r, g, b]: [f32; 3]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let mut y_plane = Vec::with_capacity(w * h);
    for c in rgb.chunks_exact(3) {
        let l = luma([c[0], c[1], c[2]].map(f32::from));
        y_plane.push((16.5 + l * (219.0 / 255.0)) as u8);
    }
    let mut blue = Vec::with_capacity(cw * ch);
    let mut red = Vec::with_capacity(cw * ch);
    for y in 0..ch {
        for x in 0..cw {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| at(x * 2 + i, y * 2 + j));
            let c = [0, 1, 2].map(|k| four.iter().map(|p| p[k]).sum::<f32>() * 0.25);
            let l = luma(c);
            let half = 224.0 / 255.0;
            blue.push((128.5 + (c[2] - l) / 1.8556 * half) as u8);
            red.push((128.5 + (c[0] - l) / 1.5748 * half) as u8);
        }
    }
    [(y_plane, w), (blue, cw), (red, cw)]
}
