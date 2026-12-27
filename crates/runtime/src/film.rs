//! Several shots as one video with sound.

use crate::compose::{opaque, Kept, Moment, Stack};
use crate::labels::Plan;
use crate::progress::Teller;
use crate::titles::{stored, Title};
use crate::{clips, moving, video, RootLoader, Runtime};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, OutputResult};
use engine3d_scene::{constrain, ops::suggest, AssetLoader, Kind, Pose, Scene};
use engine3d_sound::{encode, file, level_db, made, mix, samples, speech, tune, Stereo, RATE};
use glam::DVec3;
use std::collections::BTreeMap;

/// Longest film.
const LONGEST: f64 = 300.0;
const MOST_SHOTS: usize = 200;
const MOST_SOUNDS: usize = 200;
/// Pictures rendered in one go.
const GO: usize = 12;
/// Bytes of pictures kept while two shots melt into each other.
const MOST_KEPT: usize = 1 << 30;
/// Most frames of the scene in which hits are looked for: 20 minutes.
const MOST_SEARCHED: i64 = 36_000;
/// Most a sound of `hits` is played.
const MOST_HITS: usize = 400;

fn bad(path: impl Into<String>, m: impl Into<String>) -> ErrorInfo {
    ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(path)
}

/// Check that a number of seconds makes sense.
fn length(v: Option<f64>, path: impl Fn() -> String) -> Result<Option<f64>, ErrorInfo> {
    match v {
        Some(s) if !(0.0..=LONGEST).contains(&s) => {
            Err(bad(path(), format!("must be 0 to {LONGEST} seconds")))
        }
        _ => Ok(v),
    }
}

/// A shot with its place in the film, counted in pictures.
struct Cut {
    start: usize,
    n: usize,
    /// Pictures in which the shot before melts into it.
    melt: usize,
    /// Frames of the scene from one picture to the next.
    pace: f64,
    from: i64,
    to: i64,
    /// Pictures for which each is held.
    hold: usize,
    fade_in: f64,
    fade_out: f64,
    /// How it is rendered; `None` for a plain colour.
    look: Option<p::RenderRequest>,
    color: [f32; 3],
    titles: Vec<Title>,
    /// What is laid over its pictures.
    layers: Option<Stack>,
    /// For the whole shot, so that the words stand still.
    labels: Option<Plan>,
}

impl Cut {
    /// The frame of the scene that picture `i` of the shot shows.
    fn time(&self, i: usize) -> f64 {
        let i = i - i % self.hold;
        (self.from as f64 + i as f64 * self.pace).min(self.to as f64)
    }

    /// The picture of the shot at which `frame` is seen.
    fn picture(&self, frame: f64) -> f64 {
        (frame - self.from as f64) / self.pace
    }

    fn end(&self) -> usize {
        self.start + self.n
    }
}

/// Where the camera is and which way is right.
struct Ear {
    eye: DVec3,
    right: DVec3,
}

impl Ear {
    /// How loud something at `q` is, and on which side.
    fn hear(&self, q: DVec3) -> (f32, f32) {
        let to = q - self.eye;
        let far = to.length();
        let side = to.try_normalize().map_or(0.0, |d| d.dot(self.right));
        ((4.0 / far.max(4.0)) as f32, (side * 0.8) as f32)
    }
}

impl Runtime {
    pub(crate) fn film(
        &self,
        scene: &Scene,
        req: &p::FilmRequest,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        let (num, den) = scene.fps;
        let fps = f64::from(num.max(1)) / f64::from(den.max(1));
        let look = req.look.clone().unwrap_or_default();
        let scenes = scene.render.clone().unwrap_or_default();
        let mut size = req.size.or(look.size).or(scenes.size).unwrap_or([640, 360]);
        let most = self.config.max_render_size;
        if size.iter().any(|n| !(16..=most).contains(n)) {
            return Err(bad(
                "/size",
                format!("a film is 16 to {most} pixels wide and high"),
            ));
        }
        if req.draft {
            size = size.map(|n| (n / 2).max(16));
        }
        let cuts = self.cuts(scene, req, &look, size, fps, &mut result.warnings)?;
        let pictures = cuts.last().map_or(0, Cut::end);
        let seconds = pictures as f64 / fps;
        let mut report = p::FilmReport {
            seconds,
            pictures,
            shots: cuts
                .iter()
                .map(|c| p::FilmShot {
                    start: c.start as f64 / fps,
                    seconds: c.n as f64 / fps,
                    sound_db: None,
                })
                .collect(),
            sounds: vec![],
        };
        // Sounds first: a wrong one is found before minutes are spent on pictures.
        let mix = if req.sound.is_empty() {
            None
        } else {
            Some(self.sounds(scene, req, &cuts, fps, &mut report, &mut result.warnings)?)
        };
        let internal = |m: String| ErrorInfo::new(ErrorCode::Internal, m);
        let mut tape = video::Tape::new(size, 1.0 / fps, mix.is_some()).map_err(internal)?;
        let mut sheet = Sheet::new(size, cuts.len());
        // The end of the last shot, which the next one melts into.
        let mut kept: Vec<Vec<u8>> = Vec::new();
        let all: usize = cuts.iter().map(|c| c.n).sum();
        let teller = self.config.progress.map(|t| Teller::new(t, "film", all));
        for (k, cut) in cuts.iter().enumerate() {
            let next = cuts.get(k + 1).map_or(0, |c| c.melt);
            let mut old = std::mem::take(&mut kept).into_iter();
            let mut carry = Carry::default();
            let mut plates = Kept::for_clip(true);
            for first in (0..cut.n).step_by(GO) {
                let part = first..(first + GO).min(cut.n);
                let mut made = self.part(scene, cut, part.clone(), k, size, &mut carry, result)?;
                if let Some(layers) = &cut.layers {
                    let when = |i: usize| {
                        let at = (i - i % cut.hold) as i64;
                        // A plain colour shows no moment of the scene, so textures play too.
                        let time = cut.look.as_ref().map_or(at as f64, |_| cut.time(i));
                        Moment { at, time }
                    };
                    let when: Vec<Moment> = part.clone().map(when).collect();
                    let laid = self.lay(scene, layers, &when, Some(&made), &mut plates, result)?;
                    made = laid.iter().map(|p| opaque(p)).collect();
                }
                if let Some(t) = &teller {
                    t.made(part.len(), &format!(", shot {} of {}", k + 1, cuts.len()));
                }
                for (i, mut rgb) in part.zip(made) {
                    let at = i as f64 / fps;
                    let left = (cut.n - i) as f64 / fps;
                    let of = |x: f64, long: f64| if long > 0.0 { (x / long).min(1.0) } else { 1.0 };
                    // The first picture is not wholly black, nor is the last.
                    let light =
                        of(at + 0.5 / fps, cut.fade_in) * of(left - 0.5 / fps, cut.fade_out);
                    if light < 1.0 {
                        let light = (light * 256.0) as u32;
                        rgb.iter_mut()
                            .for_each(|v| *v = ((u32::from(*v) * light) >> 8) as u8);
                    }
                    for t in &cut.titles {
                        t.write(&mut rgb, size[0] as usize, at);
                    }
                    if let Some(old) = old.next() {
                        let new = ((i as f64 + 1.0) / (cut.melt as f64 + 1.0) * 256.0) as u32;
                        for (v, o) in rgb.iter_mut().zip(&old) {
                            *v = ((u32::from(*v) * new + u32::from(*o) * (256 - new)) >> 8) as u8;
                        }
                    }
                    sheet.look(k, i, cut.n, &rgb);
                    if i + next >= cut.n {
                        kept.push(rgb);
                    } else {
                        tape.add(&rgb).map_err(internal)?;
                    }
                }
            }
        }
        let packets = match &mix {
            Some(m) => encode::opus(m).map_err(internal)?,
            None => vec![],
        };
        let film = tape.finish(&packets).map_err(internal)?;
        let stem = req
            .path
            .as_deref()
            .map(|p| p.strip_suffix(".mp4").unwrap_or(p));
        let named = |end: &str| stem.map(|s| format!("{s}{end}"));
        let video = self.store(film, "video/mp4", named(".mp4").as_deref(), req.inline)?;
        result.artifacts.push(video);
        let png = sheet.png().map_err(internal)?;
        let mut shots = self.store(png, "image/png", named("_shots.png").as_deref(), req.inline)?;
        shots.pass = Some("color".into());
        result.artifacts.push(shots);
        if let Some(m) = mix.filter(|_| req.wav) {
            let bytes = file::wav_bytes(&m);
            let wav = self.store(bytes, "audio/wav", named(".wav").as_deref(), req.inline)?;
            result.artifacts.push(wav);
        }
        result.film = Some(report);
        Ok(())
    }

    /// Check the shots and lay them one after the other.
    fn cuts(
        &self,
        scene: &Scene,
        req: &p::FilmRequest,
        look: &p::RenderSettings,
        size: [u32; 2],
        fps: f64,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<Cut>, ErrorInfo> {
        if req.shots.is_empty() || req.shots.len() > MOST_SHOTS {
            return Err(bad("/shots", format!("a film has 1 to {MOST_SHOTS} shots")));
        }
        let mut cuts: Vec<Cut> = Vec::new();
        for (k, shot) in req.shots.iter().enumerate() {
            let at = |field: &str| format!("/shots/{k}{field}");
            let to = shot.to.unwrap_or(shot.from);
            // Beyond this, times are no longer exact.
            let far = 1i64 << 40;
            if to < shot.from || shot.from.abs() > far || to.abs() > far {
                let m = format!("frames {} to {to} are none that can be shown", shot.from);
                return Err(bad(at("/to"), m));
            }
            let frames = (to - shot.from + 1) as f64;
            let still = shot.color.is_some() || shot.to.is_none();
            let usual = if still { 3.0 } else { frames / fps };
            let seconds = shot.seconds.unwrap_or(usual);
            let n = (seconds * fps).round();
            let start = cuts.last().map_or(0, Cut::end);
            if !(n >= 1.0 && start as f64 + n <= LONGEST * fps) {
                let m = format!("the film would last more than {LONGEST} s, or this shot no time");
                return Err(bad(at("/seconds"), m)
                    .with_hint("Make several films, or give the shot fewer frames or `seconds`."));
            }
            let n = n as usize;
            let melt = length(shot.dissolve, || at("/dissolve"))?.unwrap_or(0.0);
            let melt = (melt * fps).round() as usize;
            if melt > 0 {
                let Some(before) = cuts.last() else {
                    let m = "there is no shot before the first to dissolve from";
                    return Err(bad(at("/dissolve"), m).with_hint("Use fade_in."));
                };
                // Three pictures at a time would melt together otherwise.
                let room = (before.n - before.melt).min(n);
                if melt > room {
                    let room = room as f64 / fps;
                    let m =
                        format!("only {room:.2} s of this shot or the one before are left for it");
                    return Err(bad(at("/dissolve"), m));
                }
                if melt * size[0] as usize * size[1] as usize * 3 > MOST_KEPT {
                    return Err(bad(
                        at("/dissolve"),
                        "is too long for pictures of this size",
                    ));
                }
            }
            if shot.color.is_some() && (shot.camera.is_some() || shot.to.is_some()) {
                let m = "a shot shows a color or the scene: leave out color, or camera and to";
                return Err(bad(at("/color"), m));
            }
            if shot
                .color
                .is_some_and(|c| c.iter().any(|v| !(0.0..=1.0).contains(v)))
            {
                let m = "must be linear RGB with values from 0 to 1";
                return Err(bad(at("/color"), m));
            }
            let own = shot.look.clone().unwrap_or_default();
            if own.size.is_some() || own.camera.is_some() {
                let field = if own.size.is_some() { "size" } else { "camera" };
                let m = format!("{field} is not part of a shot's look");
                let hint = "size is the film's, camera the shot's own field.";
                return Err(bad(at(&format!("/look/{field}")), m).with_hint(hint));
            }
            let request = match shot.color {
                Some(_) => None,
                None => {
                    let mut r = own.request();
                    r.camera.clone_from(&shot.camera);
                    let mut r = look.fill(&r);
                    if let Some(s) = &scene.render {
                        r = s.fill(&r);
                    }
                    r.size = Some(size);
                    if req.draft {
                        r.quality = Some("standard".into());
                        (r.samples, r.bounce, r.motion_blur) = (None, None, None);
                    }
                    let Some(camera) = &r.camera else {
                        let m = "this shot names no camera, and the scene has no default";
                        return Err(bad(at("/camera"), m));
                    };
                    if !scene.cameras.contains_key(camera) {
                        let m = format!("no camera named '{camera}'");
                        let mut e = ErrorInfo::new(ErrorCode::UnknownCamera, m)
                            .with_path(at("/camera"))
                            .with_id(camera);
                        e.candidates = suggest(camera, scene.ids_of(Kind::Camera));
                        return Err(e);
                    }
                    r.check_look().map_err(|e| self.in_look(e, k))?;
                    Some(r)
                }
            };
            let titles = shot.titles.iter().enumerate().map(|(i, t)| {
                Title::new(t, size, n as f64 / fps)
                    .map_err(|(field, m)| bad(at(&format!("/titles/{i}{field}")), m))
            });
            let layers = if shot.layers.is_empty() {
                None
            } else {
                let path = format!("/shots/{k}");
                let mut all = self.stack(scene, &shot.layers, size, &path, req.draft)?;
                warnings.append(&mut all.notes);
                Some(all)
            };
            let mut request = request;
            let labels = request.as_mut().and_then(|r| r.labels.take());
            let labels = match (labels, request.as_ref().and_then(|r| r.camera.as_deref())) {
                (Some(l), Some(camera)) => {
                    let times = [0.0, 0.25, 0.5, 0.75, 1.0].map(|u| {
                        let long = (to - shot.from) as f64;
                        shot.from as f64 + long * u
                    });
                    let plan = Plan::new(scene, &l, camera, &times, size, warnings);
                    Some(plan.map_err(|e| self.in_look(e, k))?)
                }
                _ => None,
            };
            cuts.push(Cut {
                start: start - melt,
                n,
                melt,
                pace: frames / n as f64,
                from: shot.from,
                to,
                hold: if req.draft { 3 } else { 1 },
                fade_in: length(shot.fade_in, || at("/fade_in"))?.unwrap_or(0.0),
                fade_out: length(shot.fade_out, || at("/fade_out"))?.unwrap_or(0.0),
                look: request,
                color: stored(shot.color.unwrap_or([0.0; 3])),
                titles: titles.collect::<Result<_, _>>()?,
                layers,
                labels,
            });
        }
        Ok(cuts)
    }

    /// An error about a render, as one about shot `k`.
    #[allow(clippy::unused_self)]
    fn in_look(&self, mut e: ErrorInfo, k: usize) -> ErrorInfo {
        e.path = Some(match e.path.as_deref() {
            Some("/camera") => format!("/shots/{k}/camera"),
            Some(p) if p.len() > 1 => format!("/shots/{k}/look{p}"),
            _ => format!("/shots/{k}"),
        });
        e
    }

    /// The pictures `part` of a shot, as RGB. The first go chooses the exposure of all.
    #[allow(clippy::too_many_arguments)]
    fn part(
        &self,
        scene: &Scene,
        cut: &Cut,
        part: std::ops::Range<usize>,
        k: usize,
        size: [u32; 2],
        carry: &mut Carry,
        result: &mut OutputResult,
    ) -> Result<Vec<Vec<u8>>, ErrorInfo> {
        let Some(look) = &cut.look else {
            let c = cut.color.map(|v| (v + 0.5) as u8);
            let one = c.repeat((size[0] * size[1]) as usize);
            return Ok(part.map(|_| one.clone()).collect());
        };
        let mut look = look.clone();
        let chosen = carry.exposure.map(p::Exposure::One);
        look.exposure_ev100 = look.exposure_ev100.or(chosen);
        let shown: Vec<f64> = part.map(|i| cut.time(i)).collect();
        // A still is rendered once.
        let mut times = shown.clone();
        times.dedup();
        if let Some((t, rgb)) = carry.last.as_ref().filter(|l| times == [l.0]) {
            debug_assert_eq!(*t, times[0]);
            return Ok(vec![rgb.clone(); shown.len()]);
        }
        let frames: Vec<i64> = times.iter().map(|t| t.round() as i64).collect();
        carry.meter.clip = cut.from != cut.to;
        let mut own = OutputResult {
            warnings: vec![],
            ..result.clone()
        };
        let out = self
            .pictures(scene, &look, &frames, &times, &mut carry.meter, &mut own)
            .map_err(|e| self.in_look(e, k))?;
        if carry.meter.seen.is_none() {
            carry.exposure = Some(out.stats.exposure_ev100);
        }
        for w in own.warnings.into_iter().chain(out.warnings) {
            if !result.warnings.contains(&w) && result.warnings.len() < 40 {
                result.warnings.push(w);
            }
        }
        match &mut result.render {
            Some(all) => crate::merge_stats(all, &out.stats),
            None => result.render = Some(out.stats),
        }
        let read: Vec<_> = std::thread::scope(|s| {
            let jobs = out
                .images
                .iter()
                .map(|i| s.spawn(|| moving::pixels(&i.png)));
            let jobs: Vec<_> = jobs.collect();
            jobs.into_iter().map(|j| j.join()).collect()
        });
        let mut made = Vec::with_capacity(times.len());
        for rgb in read {
            let rgb = rgb.unwrap_or_else(|_| Err("reading a picture failed".into()));
            made.push(rgb.map_err(|m| ErrorInfo::new(ErrorCode::Internal, m))?);
        }
        if let (Some(plan), Some(camera)) = (&cut.labels, &look.camera) {
            for (rgb, t) in made.iter_mut().zip(&times) {
                plan.write(scene, camera, *t, rgb)?;
            }
        }
        if made.len() == shown.len() {
            return Ok(made);
        }
        carry.last = times.last().copied().zip(made.last().cloned());
        let which = |t: &f64| times.iter().position(|x| x == t).unwrap_or(0);
        Ok(shown.iter().map(|t| made[which(t)].clone()).collect())
    }

    /// Everything that is heard, mixed.
    fn sounds(
        &self,
        scene: &Scene,
        req: &p::FilmRequest,
        cuts: &[Cut],
        fps: f64,
        report: &mut p::FilmReport,
        warnings: &mut Vec<String>,
    ) -> Result<Stereo, ErrorInfo> {
        if req.sound.len() > MOST_SOUNDS {
            return Err(bad(
                "/sound",
                format!("a film has at most {MOST_SOUNDS} sounds"),
            ));
        }
        // All of it is checked before any is made.
        for (i, s) in req.sound.iter().enumerate() {
            check_sound(scene, s, cuts).map_err(|mut e| {
                e.path = Some(format!("/sound/{i}{}", e.path.unwrap_or_default()));
                e
            })?;
        }
        let pictures = cuts.last().map_or(0, Cut::end);
        let whole = samples(pictures as f64 / fps);
        let mut out: Stereo = [vec![0.0; whole], vec![0.0; whole]];
        let mut files: BTreeMap<&str, Stereo> = BTreeMap::new();
        for (i, s) in req.sound.iter().enumerate() {
            let at = |field: &str| format!("/sound/{i}{field}");
            let tell = |e: ErrorInfo| match e.path {
                Some(_) => e,
                None => e.with_path(at("")),
            };
            let shot = s.shot.map(|k| &cuts[k]);
            // Where it starts: (second, loudness, side).
            let mut starts: Vec<(f64, f32, f32)> = Vec::new();
            if s.hits.is_empty() {
                let base = shot.map_or(0.0, |c| c.start as f64 / fps);
                let when = match s.frame {
                    None => base + s.at.unwrap_or(0.0),
                    Some(f) => {
                        let shows = |c: &&Cut| c.look.is_some() && (c.from..=c.to).contains(&f);
                        let c = match shot {
                            Some(c) => Some(c).filter(shows),
                            None => cuts.iter().find(shows),
                        };
                        let Some(c) = c else {
                            let m = format!("frame {f} is not seen in the film, or in that shot");
                            return Err(bad(at("/frame"), m));
                        };
                        (c.start as f64 + c.picture(f as f64)) / fps
                    }
                };
                starts.push((when, 1.0, 0.0));
            } else {
                let seen = || {
                    cuts.iter()
                        .filter(|c| c.look.is_some() && shot.is_none_or(|s| s.start == c.start))
                };
                let frames: i64 = seen().map(|c| c.to - c.from + 1).sum();
                if frames > MOST_SEARCHED {
                    let m = format!(
                        "the shots go through {frames} frames; hits are looked for in at most \
                         {MOST_SEARCHED}"
                    );
                    return Err(
                        bad(at("/hits"), m).with_hint("Name one `shot`, or place it by `frame`.")
                    );
                }
                for c in seen() {
                    starts.extend(landings(scene, &s.hits, c, fps).map_err(tell)?);
                }
                thin(&mut starts);
                if starts.is_empty() {
                    let names = s.hits.join(", ");
                    warnings.push(format!(
                        "sound {i}: nothing of `hits` ({names}) lands or hits anything in the \
                         shots, so it is never heard"
                    ));
                }
            }
            let end = shot.map_or(whole, |c| samples(c.end() as f64 / fps));
            let path = match &s.node {
                Some(node) => Some(heard_from(scene, node, cuts).map_err(tell)?),
                None => None,
            };
            if let Some((when, ..)) = starts.iter().find(|x| samples(x.0) >= whole) {
                let long = whole as f64 / RATE as f64;
                warnings.push(format!(
                    "sound {i} starts at {when:.2} s, but the film ends at {long:.2} s"
                ));
            }
            // A few that differ a little: no two steps sound the same.
            let mut waves: Vec<Stereo> = Vec::new();
            for (k, start) in starts.iter().take(6).enumerate() {
                let room = end.saturating_sub(samples(start.0));
                let wave = self.wave(s, room, (i * 31 + k) as u64, &mut files);
                waves.push(wave.map_err(|mut e| {
                    e.path = Some(at(&e.path.unwrap_or_default()));
                    e
                })?);
            }
            let goes_on = s
                .make
                .as_deref()
                .is_some_and(|m| made::LASTING.contains(&m));
            let usual = if goes_on { (0.15, 0.4) } else { (0.0, 0.01) };
            for (k, (when, gain, pan)) in starts.iter().enumerate() {
                let wave = &waves[k % waves.len()];
                let how = mix::Laid {
                    start: samples(*when),
                    gain: gain * s.volume.unwrap_or(1.0) as f32,
                    pan: if s.hits.is_empty() {
                        s.pan.unwrap_or(0.0) as f32
                    } else {
                        *pan
                    },
                    fade_in: samples(s.fade_in.unwrap_or(usual.0)),
                    fade_out: samples(s.fade_out.unwrap_or(usual.1)),
                    path: path.as_deref().map(|p| (p, (RATE as f64 / fps) as f32)),
                };
                mix::lay(&mut out, [&wave[0], &wave[1]], &how);
            }
            let round = |v: f64| (v * 1000.0).round() / 1000.0;
            report
                .sounds
                .push(starts.iter().map(|x| round(x.0)).collect());
        }
        let by = mix::limit(&mut out);
        if by > 6.0 {
            warnings.push(format!(
                "together the sounds were {by:.0} dB too loud at one moment and were turned down \
                 there; lower `volume`"
            ));
        }
        for (shot, c) in report.shots.iter_mut().zip(cuts) {
            let part = samples(c.start as f64 / fps)..samples(c.end() as f64 / fps).min(whole);
            let db = level_db(&[&out[0][part.clone()], &out[1][part]]);
            shot.sound_db = Some((db * 10.0).round() / 10.0).filter(|d| *d > -100.0);
        }
        let loudest = report.shots.iter().filter_map(|s| s.sound_db);
        let loudest = loudest.fold(f64::MIN, f64::max);
        if (-100.0..-27.0).contains(&loudest) {
            warnings.push(format!(
                "the film is quiet: {loudest} dB in its loudest shot, where films usually have -23 to -14; raise `volume` (2 is 6 dB more). What comes from a `node` gets weaker the further it is from the camera"
            ));
        }
        Ok(out)
    }

    /// What one sound sounds like, for at most `room` samples.
    fn wave<'a>(
        &self,
        s: &'a p::Sound,
        room: usize,
        seed: u64,
        files: &mut BTreeMap<&'a str, Stereo>,
    ) -> Result<Stereo, ErrorInfo> {
        // Words last that long and then die away.
        let more = if s.say.is_some() { 0.2 } else { 0.0 };
        let most = s.seconds.map_or(room, |x| samples(x + more).min(room));
        let pitch = s.pitch.unwrap_or(1.0);
        // So much has to be made for it to last after its pitch is changed.
        let need = (most as f64 * pitch).ceil() as usize;
        let mut wave: Stereo = if let Some(kind) = &s.make {
            match made::once(kind, seed) {
                Some(one) => [one.clone(), one],
                None => made::lasting(kind, need, seed).unwrap_or_default(),
            }
        } else if let Some(notes) = &s.tune {
            let t = tune::read(notes).map_err(|m| bad("/tune", m))?;
            let bpm = s.bpm.unwrap_or(100.0);
            let long = samples(t.beats * 60.0 / bpm + 1.5);
            let n = if s.again { need } else { need.min(long) };
            let how = s.instrument.as_deref().unwrap_or("piano");
            tune::play(&t, how, bpm, n, s.again, seed)
        } else if let Some(text) = &s.say {
            let words = speech::read(text);
            let name = s.voice.as_deref().unwrap_or("man");
            let voice = speech::Voice::named(name).unwrap_or(speech::Voice {
                pitch: 115.0,
                size: 1.0,
            });
            let one = speech::speak(&words, &words.paced(s.seconds), voice, name == "robot");
            [one.clone(), one]
        } else {
            let name = s.file.as_deref().unwrap_or_default();
            if !files.contains_key(name) {
                let Some(root) = &self.config.asset_root else {
                    let m = "no asset root is configured, so the file cannot be read";
                    return Err(bad("/file", m));
                };
                let root = RootLoader(root);
                let bytes = if clips::is_video(name) {
                    root.place(name).and_then(|full| clips::sound(&full, name))
                } else {
                    root.load(name)
                };
                let bytes = bytes.map_err(|e| e.with_path("/file"))?;
                let read = file::read(&bytes).map_err(|m| bad("/file", format!("{name}: {m}")))?;
                files.insert(name, read);
            }
            let whole = &files[name];
            let skip = samples(s.skip.unwrap_or(0.0));
            if skip >= whole[0].len() {
                let long = whole[0].len() as f64 / RATE as f64;
                return Err(bad("/skip", format!("{name} is only {long:.2} s long")));
            }
            whole.each_ref().map(|side| {
                let side = &side[skip..];
                let n = if s.again { need } else { need.min(side.len()) };
                side.iter().copied().cycle().take(n).collect()
            })
        };
        if (pitch - 1.0).abs() > 1e-9 {
            wave = wave.map(|side| file::resample(&side, pitch));
        }
        // From a place in the scene it comes as one sound.
        if s.node.is_some() || !s.hits.is_empty() {
            let [l, r] = &wave;
            let one: Vec<f32> = l.iter().zip(r).map(|(a, b)| (a + b) * 0.5).collect();
            wave = [one.clone(), one];
        }
        wave.iter_mut().for_each(|side| side.truncate(most));
        Ok(wave)
    }
}

/// What is the same for a whole shot.
#[derive(Default)]
struct Carry {
    /// Chosen for its first pictures, or it would flicker.
    exposure: Option<f64>,
    /// Indoors it is measured anew where the camera moves.
    meter: crate::meter::Last,
    /// The last picture of a still, and its time.
    last: Option<(f64, Vec<u8>)>,
}

/// Check what can be checked before anything is made.
fn check_sound(scene: &Scene, s: &p::Sound, cuts: &[Cut]) -> Result<(), ErrorInfo> {
    let given = [
        s.make.is_some(),
        s.tune.is_some(),
        s.say.is_some(),
        s.file.is_some(),
    ];
    if given.iter().filter(|g| **g).count() != 1 {
        let m = "a sound is one of make, tune, say and file";
        return Err(bad("", m).with_hint(
            "e.g. {\"make\":\"wind\"}, {\"tune\":\"C4 E4 G4:2\"} or {\"file\":\"voice.mp3\"}.",
        ));
    }
    let known = |field: &str, v: &str, all: &[&str]| {
        if all.contains(&v) {
            return Ok(());
        }
        let m = format!("unknown {field} '{v}'");
        let mut e = bad(format!("/{field}"), m).with_hint(format!("Known: {}.", all.join(", ")));
        e.candidates = suggest(v, all.iter().copied());
        Err(e)
    };
    let goes_on = s
        .make
        .as_deref()
        .is_some_and(|m| made::LASTING.contains(&m));
    if let Some(m) = &s.make {
        known("make", m, &[made::ONCE, made::LASTING].concat())?;
        if s.again && !goes_on {
            return Err(bad(
                "/loop",
                "only a tune or a file is looped; use `hits` or more sounds",
            ));
        }
    }
    if let Some(t) = &s.tune {
        let t = tune::read(t).map_err(|m| bad("/tune", m))?;
        let bpm = s.bpm.unwrap_or(100.0);
        if !(10.0..=600.0).contains(&bpm) {
            return Err(bad("/bpm", "must be 10 to 600"));
        }
        if t.beats * 60.0 / bpm > tune::LONGEST {
            return Err(bad("/tune", format!("lasts more than {} s", tune::LONGEST)));
        }
    } else if s.instrument.is_some() || s.bpm.is_some() {
        let field = if s.bpm.is_some() {
            "/bpm"
        } else {
            "/instrument"
        };
        return Err(bad(field, "belongs to a tune"));
    }
    if let Some(text) = &s.say {
        let words = speech::read(text);
        if words.is_empty() {
            let m = "none of the words can be read";
            return Err(bad("/say", m).with_hint("Latin letters and Devanagari are read."));
        }
        let long = s.seconds.unwrap_or_else(|| words.seconds());
        if !(0.1..=speech::LONGEST).contains(&long) {
            let m = format!("takes {long:.0} s; must be 0.1 to {}", speech::LONGEST);
            return Err(bad("/say", m));
        }
        if s.again {
            return Err(bad("/loop", "only a tune or a file is looped"));
        }
    } else if s.voice.is_some() {
        return Err(bad("/voice", "belongs to `say`"));
    }
    if let Some(v) = &s.voice {
        known("voice", v, speech::VOICES)?;
    }
    if let Some(i) = &s.instrument {
        known("instrument", i, tune::INSTRUMENTS)?;
    }
    if s.skip.is_some() && s.file.is_none() {
        return Err(bad("/skip", "belongs to a file"));
    }
    for (v, field) in [
        (s.skip, "/skip"),
        (s.at, "/at"),
        (s.seconds, "/seconds"),
        (s.fade_in, "/fade_in"),
        (s.fade_out, "/fade_out"),
    ] {
        length(v, || field.to_owned())?;
    }
    for (v, field, a, b) in [
        (s.volume, "/volume", 0.0, 10.0),
        (s.pan, "/pan", -1.0, 1.0),
        (s.pitch, "/pitch", 0.25, 4.0),
    ] {
        if v.is_some_and(|v| !(a..=b).contains(&v)) {
            return Err(bad(field, format!("must be {a} to {b}")));
        }
    }
    if s.shot.is_some_and(|k| k >= cuts.len()) {
        let last = cuts.len() - 1;
        return Err(bad("/shot", format!("the shots are 0 to {last}")));
    }
    let times = [s.at.is_some(), s.frame.is_some(), !s.hits.is_empty()];
    if times.iter().filter(|g| **g).count() > 1 {
        return Err(bad(
            "",
            "at, frame and hits all say when it starts; send one",
        ));
    }
    if !s.hits.is_empty() && (s.node.is_some() || s.pan.is_some()) {
        let field = if s.node.is_some() { "/node" } else { "/pan" };
        return Err(bad(field, "sounds of `hits` come from where they happen"));
    }
    if s.node.is_some() && s.pan.is_some() {
        return Err(bad("/pan", "the side comes from `node`"));
    }
    if !s.hits.is_empty() && goes_on && s.seconds.is_none() {
        return Err(bad("/seconds", "say how long it goes on after each hit"));
    }
    if let Some(n) = s.node.as_ref().filter(|n| !scene.nodes.contains_key(*n)) {
        return Err(no_node(scene, n, "/node".into()));
    }
    for (i, n) in s.hits.iter().enumerate() {
        if named(scene, n).next().is_none() {
            return Err(no_node(scene, n, format!("/hits/{i}")));
        }
    }
    Ok(())
}

fn no_node(scene: &Scene, name: &str, path: String) -> ErrorInfo {
    let m = format!("no node named '{name}'");
    let mut e = ErrorInfo::new(ErrorCode::UnknownNode, m)
        .with_path(path)
        .with_id(name);
    e.candidates = suggest(name, scene.ids_of(Kind::Node));
    e
}

/// The nodes a name stands for: itself, or with a `*` all that start so.
fn named<'a>(scene: &'a Scene, name: &'a str) -> impl Iterator<Item = &'a str> {
    let own = scene.nodes.contains_key(name);
    let start = name.strip_suffix('*').filter(|_| !own);
    let ids = scene.nodes.keys().map(String::as_str);
    ids.filter(move |id| *id == name || start.is_some_and(|s| id.starts_with(s)))
}

/// Where nodes and the camera are at a time of the scene.
fn places(
    scene: &Scene,
    nodes: &[&str],
    camera: &str,
    time: f64,
) -> Result<(Vec<DVec3>, Ear), ErrorInfo> {
    // Cameras that follow something need all of it.
    let views = constrain::has_views(scene);
    let ids: &[&str] = if views { &[] } else { nodes };
    let pose = Pose::try_evaluate_nodes(scene, Some(time), ids)?;
    let pose = if views && nodes.iter().any(|n| !pose.world.contains_key(*n)) {
        Pose::evaluate(scene, Some(time))
    } else {
        pose
    };
    let moved = if views {
        constrain::solve_views(scene, &pose).map_err(|e| e.info)?
    } else {
        constrain::Views::default()
    };
    let c = moved.cameras.get(camera).unwrap_or(&scene.cameras[camera]);
    let eye = DVec3::from_array(c.eye);
    let ahead = DVec3::from_array(c.target) - eye;
    let ear = Ear {
        eye,
        right: ahead.cross(DVec3::from_array(c.up)).normalize_or_zero(),
    };
    let at = |n: &&str| {
        pose.world
            .get(*n)
            .map_or(DVec3::ZERO, |m| m.w_axis.truncate())
    };
    Ok((nodes.iter().map(at).collect(), ear))
}

/// Loudness and side of `node` for every picture of the film.
fn heard_from(scene: &Scene, node: &str, cuts: &[Cut]) -> Result<Vec<(f32, f32)>, ErrorInfo> {
    let mut path: Vec<(f32, f32)> = Vec::new();
    for c in cuts {
        // The later of two shots that melt together is heard.
        path.truncate(c.start);
        for i in 0..c.n {
            path.push(match c.look.as_ref().and_then(|l| l.camera.as_ref()) {
                Some(camera) => {
                    let (at, ear) = places(scene, &[node], camera, c.time(i))?;
                    ear.hear(at[0])
                }
                None => path.last().copied().unwrap_or((1.0, 0.0)),
            });
        }
    }
    Ok(path)
}

/// Speed that must be lost from one frame to the next to be a hit, in m/s.
const HARD: f64 = 0.9;
/// Slowest thing whose coming to rest is heard, in m/s.
const SOFT: f64 = 0.4;

/// When nodes land or hit something in a shot: (second of the film, loudness, side). The
/// loudness is the speed that is lost, until [`thin`] weighs them.
fn landings(
    scene: &Scene,
    hits: &[String],
    cut: &Cut,
    fps: f64,
) -> Result<Vec<(f64, f32, f32)>, ErrorInfo> {
    let Some(camera) = cut.look.as_ref().and_then(|l| l.camera.as_ref()) else {
        return Ok(vec![]);
    };
    let mut nodes: Vec<&str> = hits.iter().flat_map(|h| named(scene, h)).collect();
    nodes.sort_unstable();
    nodes.dedup();
    const BEFORE: i64 = 6;
    let frames = (cut.from - BEFORE)..=(cut.to + 2);
    let mut places_at = Vec::new();
    for f in frames {
        places_at.push(places(scene, &nodes, camera, f as f64)?);
    }
    let mut out = Vec::new();
    for n in 0..nodes.len() {
        let q: Vec<DVec3> = places_at.iter().map(|p| p.0[n]).collect();
        let mut last: Option<(usize, usize)> = None;
        for (k, loss) in lost_speed(&q, fps) {
            if k < BEFORE as usize || k > BEFORE as usize + (cut.to - cut.from) as usize {
                continue;
            }
            // One landing, not three in a row.
            if let Some((i, was)) = last.filter(|l| ((k - l.1) as f64) < 0.12 * fps) {
                let old: &mut (f64, f32, f32) = &mut out[i];
                old.1 = old.1.max(loss as f32);
                last = Some((i, was.max(k)));
                continue;
            }
            last = Some((out.len(), k));
            let picture = cut.picture((cut.from + k as i64 - BEFORE) as f64);
            let (near, side) = places_at[k].1.hear(q[k]);
            let when = (cut.start as f64 + picture) / fps;
            out.push((when, loss as f32 * near * near, side));
        }
    }
    Ok(out)
}

/// The places in a row, one a frame, at which something is stopped or thrown back: (index,
/// m/s lost).
fn lost_speed(q: &[DVec3], fps: f64) -> Vec<(usize, f64)> {
    let v: Vec<DVec3> = q.windows(2).map(|w| (w[1] - w[0]) * fps).collect();
    let fall = DVec3::Y * (9.81 / fps);
    let recent = (0.27 * fps).ceil() as usize;
    let mut out = Vec::new();
    for k in 1..v.len() {
        let (before, after) = (v[k - 1], v[k]);
        let turn = after - before;
        // What only falls has no push from anything.
        let push = turn.length().min((turn + fall).length());
        if push > HARD && after.length() < before.length() * 1.05 {
            out.push((k, push));
            continue;
        }
        // Put down softly, as a foot is: it came down, and most of its speed is gone.
        let last = &v[k.saturating_sub(recent)..k];
        let peak = last.iter().map(|v| v.length()).fold(0.0, f64::max);
        let down = last.iter().rev().take(4).any(|v| v.y < -0.15);
        let limit = peak * 0.4;
        if down && peak > SOFT && after.length() < limit && before.length() >= limit {
            out.push((k, peak * 0.5));
        }
    }
    out
}

/// Weigh landings against the hardest, and drop those nobody could tell apart.
fn thin(hits: &mut Vec<(f64, f32, f32)>) {
    hits.sort_by(|a, b| b.1.total_cmp(&a.1));
    let most = hits.first().map_or(1.0, |h| h.1).max(1e-6);
    let mut kept: Vec<(f64, f32, f32)> = Vec::new();
    for h in hits.iter() {
        let close = kept.iter().filter(|k| (k.0 - h.0).abs() < 0.03).count();
        if close < 3 && kept.len() < MOST_HITS {
            kept.push((h.0, (h.1 / most).sqrt().max(0.12), h.2));
        }
    }
    kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    *hits = kept;
}

/// A few pictures of every shot side by side, to look the film over at a glance.
struct Sheet {
    size: [usize; 2],
    /// Size of one of them, how many of a shot, and how many in a row.
    cell: [usize; 2],
    each: usize,
    row: usize,
    rgb: Vec<u8>,
}

impl Sheet {
    fn new([w, h]: [u32; 2], shots: usize) -> Self {
        let each = if shots <= 4 { 3 } else { 1 };
        let cells = shots * each;
        let row = if each == 3 {
            3
        } else {
            (cells as f64).sqrt().ceil() as usize
        };
        let (w, h) = (w as usize, h as usize);
        let cw = (1600 / row).clamp(16, 480).min(w);
        let ch = (h * cw / w).clamp(1, 960);
        let rows = cells.div_ceil(row);
        Self {
            size: [w, h],
            cell: [cw, ch],
            each,
            row,
            rgb: vec![0; cw * row * ch * rows * 3],
        }
    }

    /// Keep picture `i` of the `n` of shot `k` if it is one of those shown.
    fn look(&mut self, k: usize, i: usize, n: usize, rgb: &[u8]) {
        let [cw, ch] = self.cell;
        let [w, h] = self.size;
        for j in 0..self.each {
            // At a sixth, the middle and five sixths, or only the middle.
            if (2 * j + 1) * n / (2 * self.each) != i {
                continue;
            }
            let cell = k * self.each + j;
            let (left, top) = (cell % self.row * cw, cell / self.row * ch);
            for y in 0..ch {
                let (y0, y1) = (y * h / ch, ((y + 1) * h / ch).max(y * h / ch + 1).min(h));
                for x in 0..cw {
                    let (x0, x1) = (x * w / cw, ((x + 1) * w / cw).max(x * w / cw + 1).min(w));
                    let mut sum = [0u32; 3];
                    for b in y0..y1 {
                        for c in rgb[(b * w + x0) * 3..(b * w + x1) * 3].chunks_exact(3) {
                            (0..3).for_each(|e| sum[e] += u32::from(c[e]));
                        }
                    }
                    let n = ((y1 - y0) * (x1 - x0)).max(1) as u32;
                    let to = ((top + y) * cw * self.row + left + x) * 3;
                    (0..3).for_each(|e| self.rgb[to + e] = (sum[e] / n) as u8);
                }
            }
        }
    }

    fn png(&self) -> Result<Vec<u8>, String> {
        let wide = self.cell[0] * self.row;
        let high = self.rgb.len() / 3 / wide.max(1);
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, wide as u32, high as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&self.rgb).map_err(|e| e.to_string())?;
        w.finish().map_err(|e| e.to_string())?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landings_are_found_and_free_flight_is_silent() {
        let fps = 30.0;
        // A ball dropped from 2 m that bounces: it lands after 0.64 s, then again.
        let (mut y, mut v, mut q) = (2.0f64, 0.0f64, vec![]);
        for _ in 0..80 {
            q.push(DVec3::new(0.0, y, 0.0));
            for _ in 0..100 {
                v -= 9.81 / 3000.0;
                y += v / 3000.0;
                if y < 0.0 && v < 0.0 {
                    v *= -0.6;
                }
            }
        }
        let hits = lost_speed(&q, fps);
        let first = hits[0].0 as f64 / fps;
        assert!((first - 0.64).abs() < 0.05, "{hits:?}");
        assert!(hits.iter().all(|h| h.0 >= 18), "{hits:?}");
        // The top of its flight is no landing: from 0.8 s to 1.3 s it is in the air.
        assert!(!hits.iter().any(|h| (24..38).contains(&h.0)), "{hits:?}");
        // Neither is a swing, nor a start.
        let swing: Vec<_> = (0..90)
            .map(|i| {
                let a = (f64::from(i) * 0.12).cos();
                DVec3::new(a.sin(), 1.0 - a.cos(), 0.0)
            })
            .collect();
        assert_eq!(lost_speed(&swing, fps), []);
        let start: Vec<_> = (0..30)
            .map(|i| DVec3::X * f64::from((i - 10).max(0)) * 0.1)
            .collect();
        assert_eq!(lost_speed(&start, fps), []);
    }
}
