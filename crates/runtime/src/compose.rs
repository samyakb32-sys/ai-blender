//! Pictures laid over one another: views of the scene, files, words and colours.

use crate::plate::{finished, outside, Pic, Place, Plate, Px};
use crate::progress::Teller;
use crate::titles::{stored, Words};
use crate::{clips, merge_stats, moving, RootLoader, Runtime};
use engine3d_geometry::text::{Align, FONT};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, OutputResult};
use engine3d_scene::ops::{eased, suggest, with_below, FilmPart};
use engine3d_scene::{model::Film, AssetLoader, Kind, Scene};
use std::collections::{BTreeMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

const MOST_LAYERS: usize = 64;
/// Most pictures of a video that is a layer.
const MOST_VIDEO: usize = 1800;
/// Pictures made in one go.
const GO: usize = 12;
/// Largest side of what colours and words are drawn at.
const MOST_SIDE: f64 = 4096.0;

fn bad(path: impl Into<String>, m: impl Into<String>) -> ErrorInfo {
    ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(path)
}

/// A moment at which layers are wanted: for their own times, and in the scene.
#[derive(Clone, Copy)]
pub struct Moment {
    pub at: i64,
    pub time: f64,
}

/// One or more pictures from a file.
enum Stills {
    One(Arc<Pic>),
    /// Each with the second at which it goes.
    /// Then the frame at which they start, whether they stop at the last, and whether they go by the
    /// scene's time.
    Many(Vec<(Leaf, f64)>, i64, bool, bool),
}

/// A picture of a moving one. Those of a video would fill the memory, so they stay in their files.
enum Leaf {
    Ready(Arc<Pic>),
    File(Vec<u8>),
}

impl Leaf {
    fn pic(&self) -> Arc<Pic> {
        match self {
            Leaf::Ready(p) => p.clone(),
            Leaf::File(bytes) => Arc::new(match engine3d_import::image::read(bytes, "") {
                Ok(i) => Pic::new(
                    i.width() as usize,
                    i.height() as usize,
                    i.to_rgba8().into_raw(),
                ),
                Err(_) => Pic::new(1, 1, vec![0; 4]),
            }),
        }
    }
}

impl Stills {
    /// The number of the one shown at a moment. A file goes by the layers' own time (in a film that
    /// of the shot), a texture by the scene's.
    fn which(&self, m: Moment, fps: f64) -> usize {
        let time = if matches!(self, Stills::Many(_, _, _, true)) {
            m.time
        } else {
            m.at as f64
        };
        match self {
            Stills::One(_) => 0,
            Stills::Many(all, from, once, _) => {
                let long = all.last().map_or(1.0, |l| l.1).max(1e-6);
                let t = ((time - *from as f64) / fps).max(0.0) + 1e-6;
                let t = if *once { t.min(long) } else { t % long };
                let k = all.iter().position(|(_, end)| t < *end);
                k.unwrap_or(all.len() - 1)
            }
        }
    }

    fn pic(&self, k: usize) -> Arc<Pic> {
        match self {
            Stills::One(p) => p.clone(),
            Stills::Many(all, ..) => all[k].0.pic(),
        }
    }

    /// The one shown at a moment.
    fn at(&self, m: Moment, fps: f64) -> Arc<Pic> {
        self.pic(self.which(m, fps))
    }
}

enum Source {
    View {
        /// The render, and (with the nodes) that of the objects, so many times finer.
        look: Box<p::RenderRequest>,
        only: Option<HashSet<String>>,
        without: Option<HashSet<String>>,
        ids: Box<p::RenderRequest>,
        fine: u32,
        frame: Option<i64>,
        /// How much darker shadows on the ground are, and their colour.
        shade: Option<(f32, Option<[f32; 3]>)>,
        /// The ground's shadows are taken from a render without what `without` names: a stand-in
        /// for something in a photo has its shadow there already.
        bare: bool,
    },
    Stills(Stills),
    /// Drawn once.
    Drawn(Arc<Plate>),
    /// Several layers as one.
    Group(Box<Stack>),
}

/// Something that changes from key to key.
struct Way<const N: usize> {
    /// Each with how one gets there.
    keys: Vec<(i64, [f64; N], p::Ease)>,
}

impl<const N: usize> Way<N> {
    fn new(
        layer: &p::Layer,
        still: [f64; N],
        of: impl Fn(&p::LayerKey) -> Option<[f64; N]>,
    ) -> Self {
        let ease = layer.ease.unwrap_or(p::Ease::EaseInOut);
        let mut keys: Vec<_> = layer
            .keys
            .iter()
            .filter_map(|k| Some((k.frame, of(k)?, k.ease.unwrap_or(ease))))
            .collect();
        keys.sort_by_key(|k| k.0);
        if keys.is_empty() {
            keys.push((0, still, ease));
        }
        Self { keys }
    }

    fn at(&self, frame: i64) -> [f64; N] {
        let next = self.keys.partition_point(|k| k.0 <= frame);
        let (Some(b), Some(a)) = (
            self.keys.get(next).or(self.keys.last()),
            next.checked_sub(1)
                .map_or(self.keys.first(), |i| self.keys.get(i)),
        ) else {
            return [0.0; N];
        };
        if a.0 == b.0 {
            return a.1;
        }
        let u = (frame - a.0) as f64 / (b.0 - a.0) as f64;
        let u = eased(b.2, u);
        std::array::from_fn(|k| a.1[k] + (b.1[k] - a.1[k]) * u)
    }

    fn most(&self) -> f64 {
        self.keys.iter().map(|k| k.1[0]).fold(0.0, f64::max)
    }
}

enum Hole {
    Stills(Stills),
    Layers(Box<Stack>),
    Gradient(p::Gradient),
    Oval,
    /// Only softer edges.
    Box,
}

/// A checked layer.
struct Sheet {
    path: String,
    source: Source,
    /// Width and height it gets, in pixels, before `scale`.
    size: [f64; 2],
    fit: p::Fit,
    /// Where its middle goes, from what is at `at`: words that begin there.
    shift: [f64; 2],
    crop: Option<[f64; 4]>,
    mirror: bool,
    at: Way<2>,
    scale: Way<1>,
    turn: Way<1>,
    opacity: Way<1>,
    blend: p::Blend,
    key: Option<p::KeyLook>,
    corners: f64,
    hole: Option<(Hole, f64, bool)>,
    blur: f64,
    grade: Option<crate::Grade>,
    outline: Option<(f64, [f32; 3])>,
    shadow: Option<([f64; 2], f64, [f32; 3], f32)>,
    from: Option<i64>,
    to: Option<i64>,
    fade: i64,
}

impl Sheet {
    /// What its plate at a moment depends on.
    fn state(&self, m: Moment, fps: f64) -> u64 {
        let own = match &self.source {
            Source::View { frame, .. } => frame.map_or(m.time, |f| f as f64).to_bits(),
            Source::Stills(p) => p.which(m, fps) as u64,
            Source::Drawn(_) => 0,
            Source::Group(g) => g.state(m),
        };
        let hole = match &self.hole {
            Some((Hole::Stills(p), ..)) => p.which(m, fps) as u64,
            Some((Hole::Layers(g), ..)) => g.state(m),
            _ => 0,
        };
        let mut h = DefaultHasher::new();
        [own, hole].hash(&mut h);
        h.finish()
    }

    /// How much of it is seen then.
    fn seen(&self, frame: i64) -> f64 {
        let (after, before) = (
            self.from.map_or(i64::MAX, |f| frame.saturating_sub(f) + 1),
            self.to.map_or(i64::MAX, |t| t.saturating_sub(frame) + 1),
        );
        let near = after.min(before);
        if near <= 0 {
            return 0.0;
        }
        let fade = (near as f64 / (self.fade as f64 + 1.0)).min(1.0);
        fade * self.opacity.at(frame)[0].clamp(0.0, 1.0)
    }
}

/// Layers of one picture, checked and read.
pub struct Stack {
    sheets: Vec<Sheet>,
    size: [u32; 2],
    fps: f64,
    /// Whether colours change so slowly somewhere that steps would show.
    pub smooth: bool,
    /// The whole picture's colours.
    grade: Option<crate::Grade>,
    /// What to say about it.
    pub notes: Vec<String>,
}

impl Stack {
    /// Everything on which its picture at a moment depends, as a number.
    fn state(&self, m: Moment) -> u64 {
        let mut h = DefaultHasher::new();
        for s in &self.sheets {
            let seen = s.seen(m.at);
            seen.to_bits().hash(&mut h);
            if seen > 0.0 {
                let ([x, y], [a], [b]) = (s.at.at(m.at), s.scale.at(m.at), s.turn.at(m.at));
                [x, y, a, b].map(f64::to_bits).hash(&mut h);
                s.state(m, self.fps).hash(&mut h);
            }
        }
        h.finish()
    }

    /// All views in it that are seen at a moment, those of groups too.
    fn each_view<'a>(&'a self, m: Moment, tell: &mut impl FnMut(&'a Sheet)) {
        for s in self.sheets.iter().filter(|s| s.seen(m.at) > 0.0) {
            match &s.source {
                Source::View { .. } => tell(s),
                Source::Group(g) => g.each_view(m, tell),
                _ => {}
            }
            if let Some((Hole::Layers(g), ..)) = &s.hole {
                g.each_view(m, tell);
            }
        }
    }
}

/// A plate and its shadow.
type Made = Arc<(Plate, Option<Plate>)>;

/// What is kept from one go to the next.
#[derive(Default)]
pub struct Kept {
    views: Views,
    /// The exposure each request chose.
    exposure: BTreeMap<String, f64>,
    meters: BTreeMap<String, crate::meter::Last>,
    /// Pictures of a clip, each but a little later than the one before.
    moving: bool,
    plates: Plates,
}

impl Kept {
    /// For the pictures of a clip, or for single ones.
    pub fn for_clip(moving: bool) -> Kept {
        Kept {
            moving,
            ..Kept::default()
        }
    }
}

/// What a request showed at a time.
type Views = BTreeMap<(String, u64), View>;

/// What is kept of the layers of a picture.
#[derive(Default)]
struct Plates {
    /// The last plate of each, and of what it was made.
    own: Vec<Option<(u64, Made)>>,
    /// The same for the layers in it, and in its mask.
    within: Vec<[Plates; 2]>,
}

#[derive(Clone)]
struct View {
    pic: Arc<Pic>,
    /// Which node has which number, for a picture of the objects.
    names: Arc<Vec<(u32, String)>>,
}

fn coded(c: [f64; 3]) -> [f32; 3] {
    stored(c).map(|v| v / 255.0)
}

fn color(c: Option<[f64; 3]>, path: impl Fn() -> String) -> Result<Option<[f64; 3]>, ErrorInfo> {
    if c.is_some_and(|c| c.iter().any(|v| !(0.0..=1.0).contains(v))) {
        return Err(bad(path(), "must be linear RGB with values from 0 to 1"));
    }
    Ok(c)
}

/// A gradient's colour at a place in a box.
fn shade(g: &p::Gradient, [w, h]: [f64; 2], x: f64, y: f64) -> Px {
    let (x, y) = (x - w / 2.0, y - h / 2.0);
    let t = if g.round {
        (2.0 * x / w).hypot(2.0 * y / h) / std::f64::consts::SQRT_2
    } else {
        let (sin, cos) = g.angle.unwrap_or(0.0).to_radians().sin_cos();
        0.5 + (x * sin + y * cos) / ((w * sin).abs() + (h * cos).abs()).max(1e-9)
    };
    let t = t.clamp(0.0, 1.0) * (g.colors.len() - 1) as f64;
    let k = (t as usize).min(g.colors.len() - 2);
    let of = |k: usize| -> Px {
        let c = &g.colors[k];
        let a = c.get(3).copied().unwrap_or(1.0) as f32;
        let v = coded([c[0], c[1], c[2]]);
        [v[0] * a, v[1] * a, v[2] * a, a]
    };
    let (a, b, u) = (of(k), of(k + 1), (t - k as f64) as f32);
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * u)
}

fn check_gradient(g: &p::Gradient, path: &str) -> Result<(), ErrorInfo> {
    if !(2..=8).contains(&g.colors.len()) {
        return Err(bad(
            format!("{path}/colors"),
            "a gradient has 2 to 8 colors",
        ));
    }
    for (i, c) in g.colors.iter().enumerate() {
        if !matches!(c.len(), 3 | 4) || c.iter().any(|v| !(0.0..=1.0).contains(v)) {
            let m = "must be linear RGB or RGBA with values from 0 to 1";
            return Err(bad(format!("{path}/colors/{i}"), m));
        }
    }
    if g.angle.is_some_and(|a| !(-3600.0..=3600.0).contains(&a)) {
        return Err(bad(
            format!("{path}/angle"),
            "must be -3600 to 3600 degrees",
        ));
    }
    Ok(())
}

impl Runtime {
    pub(crate) fn compose(
        &self,
        scene: &Scene,
        req: &p::ComposeRequest,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        let scenes = scene.render.as_ref().and_then(|r| r.size);
        let size = req.size.or(scenes).unwrap_or([1280, 720]);
        let most = self.config.max_render_size;
        if size.iter().any(|n| !(1..=most).contains(n)) {
            return Err(bad("/size", format!("size must be 1..{most} per side")));
        }
        let (frames, clip) = self.clip_frames(
            [&req.gif, &req.apng, &req.video],
            req.frames.is_some(),
            size,
        )?;
        let frames = frames.or(req.frames.clone()).unwrap_or_else(|| vec![0]);
        if frames.is_empty()
            || (clip.is_none() && frames.len() > self.config.max_images_per_request)
        {
            let m = format!("1 to {} frames", self.config.max_images_per_request);
            return Err(bad("/frames", m));
        }
        let mut stack = self.stack(scene, &req.layers, size, "", false)?;
        stack.grade = self.graded(req.grade.as_ref(), "/grade")?;
        result.warnings.append(&mut stack.notes);
        let tell = self.config.progress.filter(|_| frames.len() > 1);
        let teller = tell.map(|t| Teller::new(t, "compose", frames.len()));
        let internal = |m: String| ErrorInfo::new(ErrorCode::Internal, m);
        let video = clip.as_ref().is_some_and(|c| c.name == "video");
        let mut kept = Kept::for_clip(clip.is_some());
        // Alpha is only for pictures that need it, and all of a moving one are alike.
        let mut raw: Vec<Vec<u8>> = Vec::new();
        let mut done: Vec<Vec<u8>> = Vec::new();
        for part in frames.chunks(GO) {
            let moments: Vec<Moment> = part
                .iter()
                .map(|f| Moment {
                    at: *f,
                    time: *f as f64,
                })
                .collect();
            let made = self.lay(scene, &stack, &moments, None, &mut kept, result)?;
            if let Some(t) = &teller {
                t.made(part.len(), "");
            }
            for mut rgba in made {
                if video {
                    for px in rgba.as_chunks_mut::<4>().0 {
                        let a = u32::from(px[3]);
                        for v in &mut px[..3] {
                            *v = ((u32::from(*v) * a + 127) / 255) as u8;
                        }
                    }
                    done.push(moving::still(&opaque(&rgba), size).map_err(internal)?);
                } else {
                    raw.push(rgba);
                }
            }
        }
        if !video {
            let is = |r: &Vec<u8>| r.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
            let all = clip.is_some() && !raw.iter().all(is);
            for r in raw {
                let whole = !all && is(&r);
                let png = if whole {
                    moving::still(&opaque(&r), size)
                } else {
                    moving::still(&r, size)
                };
                done.push(png.map_err(internal)?);
            }
        }
        let stem = req.path.as_deref().map(|p| {
            let ends = [".png", ".gif", ".mp4"];
            let cut = ends.iter().find_map(|e| p.strip_suffix(e));
            cut.unwrap_or(p)
        });
        if let Some(clip) = clip {
            let shots: Vec<&[u8]> = done.iter().map(|d| &d[..]).collect();
            let (bytes, mime, end) = clip.make(scene, &shots, size, true)?;
            let path = stem.map(|s| format!("{s}.{end}"));
            let art = self.store(bytes, mime, path.as_deref(), req.inline)?;
            result.artifacts.push(art);
            return Ok(());
        }
        for (f, png) in frames.iter().zip(done) {
            let path = stem.map(|s| match frames.len() {
                1 => format!("{s}.png"),
                _ => format!("{s}_f{f:04}.png"),
            });
            let mut art = self.store(png, "image/png", path.as_deref(), req.inline)?;
            art.frame = Some(*f);
            art.pass = Some("color".into());
            result.artifacts.push(art);
        }
        Ok(())
    }

    fn graded(&self, g: Option<&p::Grade>, path: &str) -> Result<Option<crate::Grade>, ErrorInfo> {
        let Some(g) = g else { return Ok(None) };
        let probe = p::RenderRequest {
            grade: Some(g.clone()),
            ..Default::default()
        };
        probe.check_look().map_err(|mut e| {
            let inner = e.path.as_deref().and_then(|p| p.strip_prefix("/grade"));
            e.path = Some(format!("{path}{}", inner.unwrap_or("")));
            e
        })?;
        Ok(crate::grade_of(g))
    }

    fn file(&self, path: &str, at: &str) -> Result<Vec<u8>, ErrorInfo> {
        let Some(root) = &self.config.asset_root else {
            let m = "no asset root is configured, so files cannot be read";
            return Err(ErrorInfo::new(ErrorCode::PathNotAllowed, m).with_path(at));
        };
        RootLoader(root).load(path).map_err(|e| e.with_path(at))
    }

    /// The pictures of a file or a texture, none much larger than `[w, h]`.
    fn stills(
        &self,
        scene: &Scene,
        picture: Option<&str>,
        texture: Option<&str>,
        path: &str,
        need: [f64; 2],
        play: (f64, i64),
    ) -> Result<Stills, ErrorInfo> {
        let read = |bytes: &[u8], name: &str| -> Result<Arc<Pic>, String> {
            let i = engine3d_import::image::read(bytes, name)?.to_rgba8();
            let (w, h) = (i.width() as usize, i.height() as usize);
            // Its other side may have to fill the layer.
            let by = (need[0] / w as f64).max(need[1] / h as f64);
            let pic = Pic::new(w, h, i.into_raw());
            Ok(Arc::new(pic.fitting(w as f64 * by, h as f64 * by)))
        };
        if let Some(id) = texture {
            let at = format!("{path}/texture");
            let Some(t) = scene.textures.get(id) else {
                let m = format!("no texture named '{id}'");
                let mut e = ErrorInfo::new(ErrorCode::UnknownTexture, m)
                    .with_path(at)
                    .with_id(id);
                e.candidates = suggest(id, scene.ids_of(Kind::Texture));
                return Err(e);
            };
            let fault = |m: String| bad(at.clone(), m);
            return match t.film.as_deref() {
                None => Ok(Stills::One(read(&t.bytes, "").map_err(fault)?)),
                Some(Film { stills, from, once }) => {
                    let all = stills
                        .iter()
                        .map(|(b, _, end)| Ok((Leaf::Ready(read(b, "")?), *end)));
                    let all = all.collect::<Result<Vec<_>, String>>().map_err(fault)?;
                    Ok(Stills::Many(all, *from, *once, true))
                }
            };
        }
        let name = picture.unwrap_or_default();
        let at = format!("{path}/picture");
        let (start, from) = play;
        if let Some(root) = self
            .config
            .asset_root
            .as_ref()
            .filter(|_| clips::is_video(name))
        {
            let part = FilmPart {
                start,
                seconds: None,
                fps: None,
                most: MOST_VIDEO,
                side: need[0].max(need[1]).clamp(16.0, MOST_SIDE) as u32,
                pixels: f64::INFINITY,
            };
            let full = RootLoader(root).place(name);
            let reel = full.and_then(|full| clips::read(&full, name, &part));
            let reel = reel.map_err(|e| e.with_path(&at))?;
            let end = |k: usize| (k + 1) as f64 / reel.fps;
            let all = reel.stills.into_iter().enumerate();
            let all = all.map(|(k, s)| (Leaf::File(s), end(k))).collect();
            return Ok(Stills::Many(all, from, true, false));
        }
        let bytes = self.file(name, &at)?;
        let fault = |m: String| bad(at.clone(), format!("{name}: {m}"));
        let start = bytes.iter().find(|b| !b.is_ascii_whitespace() && **b < 128);
        if start == Some(&b'<') || name.to_ascii_lowercase().ends_with(".svg") {
            let longest = need[0].max(need[1]).clamp(16.0, MOST_SIDE) as u32;
            let png = engine3d_import::svg::picture(&bytes, longest).map_err(fault)?;
            return Ok(Stills::One(read(&png, "").map_err(fault)?));
        }
        if engine3d_import::image::may_move(&bytes) {
            let most = need[0].max(need[1]).clamp(16.0, MOST_SIDE) as u32 * 2;
            let all = engine3d_import::image::moving(&bytes, most).map_err(fault)?;
            let mut end = 0.0;
            let all = all.iter().map(|(png, long)| {
                end += long;
                Ok((Leaf::Ready(read(png, "")?), end))
            });
            let all = all.collect::<Result<Vec<_>, String>>().map_err(fault)?;
            return Ok(Stills::Many(all, from, false, false));
        }
        Ok(Stills::One(read(&bytes, name).map_err(fault)?))
    }

    /// Check layers and read what they need. `path` is where `layers` are in the request.
    pub(crate) fn stack(
        &self,
        scene: &Scene,
        layers: &[p::Layer],
        size: [u32; 2],
        path: &str,
        draft: bool,
    ) -> Result<Stack, ErrorInfo> {
        if layers.is_empty() && path.is_empty() || layers.len() > MOST_LAYERS {
            let m = format!("a picture has 1 to {MOST_LAYERS} layers");
            return Err(bad(format!("{path}/layers"), m));
        }
        if path.matches("/layers/").count() > 5 {
            return Err(bad(path, "layers go into each other five deep at most"));
        }
        let (num, den) = scene.fps;
        let mut smooth = false;
        let mut notes = Vec::new();
        let mut sheets = Vec::with_capacity(layers.len());
        for (i, l) in layers.iter().enumerate() {
            smooth |= l.gradient.is_some() || l.blur.is_some() || l.shadow.is_some();
            let at = format!("{path}/layers/{i}");
            sheets.push(self.sheet(scene, l, size, at, draft, &mut notes)?);
        }
        Ok(Stack {
            sheets,
            size,
            fps: f64::from(num.max(1)) / f64::from(den.max(1)),
            smooth,
            grade: None,
            notes,
        })
    }

    fn sheet(
        &self,
        scene: &Scene,
        l: &p::Layer,
        size: [u32; 2],
        path: String,
        draft: bool,
        notes: &mut Vec<String>,
    ) -> Result<Sheet, ErrorInfo> {
        let at = |f: &str| format!("{path}{f}");
        let (w, h) = (f64::from(size[0]), f64::from(size[1]));
        let within = |f: &str, v: Option<f64>, lo: f64, hi: f64| match v {
            Some(v) if !(lo..=hi).contains(&v) => Err(bad(at(f), format!("must be {lo} to {hi}"))),
            _ => Ok(v),
        };
        let shown = [
            ("camera", l.camera.is_some()),
            ("picture", l.picture.is_some()),
            ("texture", l.texture.is_some()),
            ("text", l.text.is_some()),
            ("gradient", l.gradient.is_some()),
            ("layers", !l.layers.is_empty()),
            ("color", l.color.is_some() && l.text.is_none()),
        ];
        let mut some = shown.iter().filter(|s| s.1).map(|s| s.0);
        let (Some(kind), None) = (some.next(), some.next()) else {
            let n = shown.iter().filter(|s| s.1).count();
            let m = format!(
                "a layer shows one thing, this one {}",
                if n == 0 { "nothing" } else { "several" }
            );
            return Err(bad(path, m).with_hint(
                "Give one of camera, picture, texture, text, layers, gradient and color.",
            ));
        };
        let own: [(&str, bool, &str); 14] = [
            ("look", l.look.is_some(), "camera"),
            ("transparent", l.transparent, "camera"),
            ("only", l.only.is_some(), "camera"),
            ("without", l.without.is_some(), "camera"),
            ("frame", l.frame.is_some(), "camera"),
            ("letters", l.letters.is_some(), "text"),
            ("align", l.align.is_some(), "text"),
            ("font", l.font.is_some(), "text"),
            ("one_line", l.one_line, "text"),
            ("line_spacing", l.line_spacing.is_some(), "text"),
            ("baseline", l.baseline, "text"),
            ("ground_shadow", l.ground_shadow.is_some(), "camera"),
            ("fit", l.fit.is_some(), "picture"),
            ("start", l.start.is_some(), "picture"),
        ];
        for (field, there, of) in own {
            if there && of != kind && !(of == "picture" && kind == "texture") {
                let m = format!("{field} goes with {of}, but this layer shows {kind}");
                return Err(bad(at(&format!("/{field}")), m));
            }
        }
        let scale = within("/scale", l.scale, 0.001, 100.0)?.unwrap_or(1.0);
        let turn = within("/turn", l.turn, -36000.0, 36000.0)?.unwrap_or(0.0);
        let opacity = within("/opacity", l.opacity, 0.0, 1.0)?.unwrap_or(1.0);
        let spot = l.at.unwrap_or([0.5; 2]);
        let far = |v: [f64; 2]| v.iter().any(|v| !(-10.0..=10.0).contains(v));
        if far(spot) {
            return Err(bad(at("/at"), "must be shares of the picture, -10 to 10"));
        }
        if l.keys.len() > 1000 {
            return Err(bad(at("/keys"), "at most 1000 keys"));
        }
        let mut frames = HashSet::new();
        for (i, k) in l.keys.iter().enumerate() {
            let at = |f: &str| at(&format!("/keys/{i}{f}"));
            if k.frame.abs() > 1 << 40 || !frames.insert(k.frame) {
                let m = "every key has a frame of its own";
                return Err(bad(at("/frame"), m));
            }
            if k.at.is_some_and(far) {
                return Err(bad(at("/at"), "must be shares of the picture, -10 to 10"));
            }
            let ranges = [
                ("/scale", k.scale, 0.0, 100.0),
                ("/turn", k.turn, -36000.0, 36000.0),
                ("/opacity", k.opacity, 0.0, 1.0),
            ];
            for (f, v, lo, hi) in ranges {
                if v.is_some_and(|v| !(lo..=hi).contains(&v)) {
                    return Err(bad(at(f), format!("must be {lo} to {hi}")));
                }
            }
        }
        if let (Some(a), Some(b)) = (l.from, l.to) {
            if a > b {
                let m = format!("it is seen from {a} to {b}: never");
                return Err(bad(at("/from"), m));
            }
        }
        let fade = l.fade.unwrap_or(0);
        if !(0..=100_000).contains(&fade) {
            return Err(bad(at("/fade"), "must be 0 to 100000 frames"));
        }
        let scale = Way::new(l, [scale], |k| k.scale.map(|v| [v]));
        // Drawn finer when it is to grow.
        let more = scale.most().clamp(1.0, 4.0);
        let wide = within("/wide", l.wide, 0.001, 20.0)?;
        let high = within("/high", l.high, 0.001, 20.0)?;
        let mut shift = [0.0; 2];
        // Without a shape of its own a layer has that of the picture.
        let mut span = [
            wide.or(high).unwrap_or(1.0) * w,
            high.or(wide).unwrap_or(1.0) * h,
        ];
        let crop = match l.crop {
            Some(c) => {
                let whole = |a: f64, b: f64| a + b < 1.0;
                if c.iter().any(|v| !(0.0..1.0).contains(v))
                    || !whole(c[0], c[2])
                    || !whole(c[1], c[3])
                {
                    let m = "must be shares [left, top, right, bottom] that leave something";
                    return Err(bad(at("/crop"), m));
                }
                Some(c)
            }
            None => None,
        };
        // What the crop leaves of its width and height.
        let left = crop.map_or([1.0; 2], |c| [1.0 - c[0] - c[2], 1.0 - c[1] - c[3]]);
        let fit = l.fit.unwrap_or(p::Fit::Cover);
        color(l.color, || at("/color"))?;
        let source = match kind {
            "camera" => {
                let sides = [0, 1].map(|k| (span[k] / left[k]).round().max(1.0));
                self.view(scene, l, sides, &path, draft)?
            }
            "picture" | "texture" => {
                let need = [0, 1].map(|k| (span[k] / left[k] * more).min(MOST_SIDE));
                let s = self.stills(
                    scene,
                    l.picture.as_deref(),
                    l.texture.as_deref(),
                    &path,
                    need,
                    (l.start.unwrap_or(0.0), l.from.unwrap_or(0)),
                )?;
                let svg = |p: &&String| p.to_ascii_lowercase().ends_with(".svg");
                if let Some(name) = l.picture.as_ref().filter(svg) {
                    let words = self.file(name, &at("/picture"));
                    if words.is_ok_and(|b| engine3d_import::svg::has_words(&b)) {
                        notes.push(format!(
                            "{path}: the words in {name} are written in the built-in font; turn them into paths to keep their own, or use a text layer with \"font\""
                        ));
                    }
                }
                let first = s.pic(0);
                let (pw, ph) = (first.w as f64 * left[0], first.h as f64 * left[1]);
                match (wide, high) {
                    (Some(_), None) => span[1] = span[0] * ph / pw,
                    (None, Some(_)) => span[0] = span[1] * pw / ph,
                    _ => {}
                }
                Source::Stills(s)
            }
            "text" => {
                let (plate, natural, by) = self.words(l, [w, h], wide, more, &path, notes)?;
                shift = by;
                span = natural;
                Source::Drawn(Arc::new(plate))
            }
            "layers" => {
                let most = f64::from(self.config.max_render_size).min(MOST_SIDE);
                let by = (most / span[0].max(span[1])).min(more);
                let inner = span.map(|v| (v * by).round().max(1.0) as u32);
                let mut stack = self.stack(scene, &l.layers, inner, &path, draft)?;
                notes.append(&mut stack.notes);
                Source::Group(Box::new(stack))
            }
            _ => {
                let by = (MOST_SIDE / span[0].max(span[1])).min(1.0);
                let sides = span.map(|v| (v * by).round().max(1.0));
                let (pw, ph) = (sides[0] as usize, sides[1] as usize);
                let one = |x: f64, y: f64| match (&l.gradient, l.color) {
                    (Some(g), _) => shade(g, sides, x, y),
                    (_, c) => {
                        let c = coded(c.unwrap_or_default());
                        [c[0], c[1], c[2], 1.0]
                    }
                };
                if let Some(g) = &l.gradient {
                    check_gradient(g, &at("/gradient"))?;
                }
                let px = (0..pw * ph).map(|i| one((i % pw) as f64 + 0.5, (i / pw) as f64 + 0.5));
                Source::Drawn(Arc::new(Plate::of(pw, ph, px.collect())))
            }
        };
        let key = match &l.key {
            None | Some(p::Key::On(false)) => None,
            Some(k) => {
                let k = match k {
                    p::Key::With(k) => k.clone(),
                    p::Key::On(_) => p::KeyLook::default(),
                };
                if matches!(source, Source::Drawn(_)) {
                    let m = format!("takes a colour out of a picture, but this is {kind}");
                    return Err(bad(at("/key"), m));
                }
                color(k.color, || at("/key/color"))?;
                within("/key/strength", k.strength, 0.0, 1.0)?;
                within("/key/spill", k.spill, 0.0, 1.0)?;
                Some(k)
            }
        };
        let grade = self.graded(l.grade.as_ref(), &at("/grade"))?;
        if grade.is_some() && matches!(source, Source::Drawn(_)) {
            let m = format!("grade is for pictures; a {kind} has just the colours it is given");
            return Err(bad(at("/grade"), m));
        }
        let hole = match &l.mask {
            None => None,
            Some(m) => {
                let n = [
                    m.picture.is_some(),
                    m.texture.is_some(),
                    m.gradient.is_some(),
                    m.oval,
                    !m.layers.is_empty(),
                ];
                let n = n.iter().filter(|v| **v).count();
                if n > 1 || (n == 0 && m.soft.is_none()) {
                    let m = "a mask is one of picture, texture, layers, gradient and oval, or only soft";
                    return Err(bad(at("/mask"), m));
                }
                let soft = within("/mask/soft", m.soft, 0.0, 0.5)?.unwrap_or(0.0);
                let hole = if let Some(g) = &m.gradient {
                    check_gradient(g, &at("/mask/gradient"))?;
                    Hole::Gradient(g.clone())
                } else if m.oval {
                    Hole::Oval
                } else if n == 0 {
                    Hole::Box
                } else if !m.layers.is_empty() {
                    let by = (MOST_SIDE / span[0].max(span[1])).min(more);
                    let inner = span.map(|v| (v * by).round().max(1.0) as u32);
                    let mut stack = self.stack(scene, &m.layers, inner, &at("/mask"), draft)?;
                    notes.append(&mut stack.notes);
                    Hole::Layers(Box::new(stack))
                } else {
                    let (a, b) = (m.picture.as_deref(), m.texture.as_deref());
                    Hole::Stills(self.stills(scene, a, b, &at("/mask"), span, (0.0, 0))?)
                };
                Some((hole, soft, m.invert))
            }
        };
        let outline = match &l.outline {
            None => None,
            Some(o) => {
                let width = within("/outline/width", o.width, 0.0, 0.1)?.unwrap_or(0.008) * h;
                let c = color(o.color, || at("/outline/color"))?.unwrap_or([1.0; 3]);
                Some((width, coded(c)))
            }
        };
        let shadow = match &l.shadow {
            None | Some(p::LayerShadow::On(false)) => None,
            Some(s) => {
                let s = match s {
                    p::LayerShadow::With(s) => s.clone(),
                    p::LayerShadow::On(_) => p::ShadowLook::default(),
                };
                let by = s.by.unwrap_or([0.006, 0.012]);
                if by.iter().any(|v| !(-1.0..=1.0).contains(v)) {
                    return Err(bad(at("/shadow/by"), "must be -1 to 1"));
                }
                let soft = within("/shadow/blur", s.blur, 0.0, 0.2)?.unwrap_or(0.02);
                let much = within("/shadow/opacity", s.opacity, 0.0, 1.0)?.unwrap_or(0.6);
                let c = color(s.color, || at("/shadow/color"))?.unwrap_or([0.0; 3]);
                Some((by.map(|v| v * h), soft * h / 2.0, coded(c), much as f32))
            }
        };
        Ok(Sheet {
            source,
            size: span,
            fit,
            shift,
            crop,
            mirror: l.mirror,
            at: Way::new(l, spot, |k| k.at),
            scale,
            turn: Way::new(l, [turn], |k| k.turn.map(|v| [v])),
            opacity: Way::new(l, [opacity], |k| k.opacity.map(|v| [v])),
            blend: l.blend.unwrap_or(p::Blend::Normal),
            key,
            corners: within("/corners", l.corners, 0.0, 0.5)?.unwrap_or(0.0),
            hole,
            blur: within("/blur", l.blur, 0.0, 0.2)?.unwrap_or(0.0) * h / 2.0,
            grade,
            outline,
            shadow,
            from: l.from,
            to: l.to,
            fade,
            path,
        })
    }

    /// The scene as a layer shows it.
    fn view(
        &self,
        scene: &Scene,
        l: &p::Layer,
        sides: [f64; 2],
        path: &str,
        draft: bool,
    ) -> Result<Source, ErrorInfo> {
        let camera = l.camera.as_deref().unwrap_or_default();
        if !scene.cameras.contains_key(camera) {
            let m = format!("no camera named '{camera}'");
            let mut e = ErrorInfo::new(ErrorCode::UnknownCamera, m)
                .with_path(format!("{path}/camera"))
                .with_id(camera);
            e.candidates = suggest(camera, scene.ids_of(Kind::Camera));
            return Err(e);
        }
        let most = self.config.max_render_size;
        if sides.iter().any(|v| *v > f64::from(most)) {
            let m = format!("the layer would be more than {most} pixels wide or high");
            return Err(bad(format!("{path}/wide"), m));
        }
        let own = l.look.clone().unwrap_or_default();
        for (field, there) in [
            ("size", own.size.is_some()),
            ("camera", own.camera.is_some()),
        ] {
            if there {
                let m = format!("{field} is not part of a layer's look");
                let hint = "camera, wide and high are fields of the layer.";
                return Err(bad(format!("{path}/look/{field}"), m).with_hint(hint));
            }
        }
        let size = sides.map(|v| v as u32);
        let mut look = own.request();
        look.camera = Some(camera.to_owned());
        look.transparent = l.transparent;
        look.size = Some(size);
        if let Some(s) = &scene.render {
            look = s.fill(&look);
        }
        if draft {
            look.quality = Some("standard".into());
            (look.samples, look.bounce, look.motion_blur) = (None, None, None);
        }
        look.check_look().map_err(|e| in_look(e, path))?;
        let shade = match &l.ground_shadow {
            None => None,
            Some(s) => {
                let at = |f: &str| format!("{path}/ground_shadow{f}");
                if !l.transparent || look.ground != Some(true) {
                    let hint = "\"transparent\":true,\"look\":{\"ground\":true}";
                    let m =
                        "is about shadows on what is below: it goes with transparent and ground";
                    return Err(bad(at(""), m).with_hint(hint));
                }
                let much = s.strength.unwrap_or(1.0);
                if !(0.0..=10.0).contains(&much) {
                    return Err(bad(at("/strength"), "must be 0 to 10"));
                }
                Some((much as f32, color(s.color, || at("/color"))?.map(coded)))
            }
        };
        let nodes = |names: &Option<p::Names>, field: &str| {
            let Some(names) = names else { return Ok(None) };
            let mut all = HashSet::new();
            for (i, name) in names.list().iter().enumerate() {
                let some = with_below(scene, name);
                if some.is_empty() {
                    let m = format!("no node named '{name}'");
                    let mut e = ErrorInfo::new(ErrorCode::UnknownNode, m)
                        .with_path(format!("{path}/{}", names.field(i).replace("on", field)))
                        .with_id(name);
                    e.candidates = suggest(name, scene.ids_of(Kind::Node));
                    return Err(e);
                }
                all.extend(some);
            }
            Ok(Some(all))
        };
        let fine = (1..=3).rev().find(|k| size.iter().all(|v| v * k <= most));
        let fine = fine.unwrap_or(1);
        let ids = p::RenderRequest {
            camera: look.camera.clone(),
            size: Some(size.map(|v| v * fine)),
            passes: Some(vec!["object_id".into()]),
            preset: Some("none".into()),
            ..Default::default()
        };
        Ok(Source::View {
            only: nodes(&l.only, "only")?,
            without: nodes(&l.without, "without")?,
            bare: l.without.is_some() && l.transparent && look.ground == Some(true),
            look: Box::new(look),
            ids: Box::new(ids),
            fine,
            frame: l.frame,
            shade,
        })
    }

    /// Words as a plate `more` times finer than the picture, their size in the picture and
    /// how far their middle is from `at`.
    fn words(
        &self,
        l: &p::Layer,
        [w, h]: [f64; 2],
        wide: Option<f64>,
        more: f64,
        path: &str,
        notes: &mut Vec<String>,
    ) -> Result<(Plate, [f64; 2], [f64; 2]), ErrorInfo> {
        let words = l.text.as_deref().unwrap_or_default();
        if words.chars().count() > 2000 {
            return Err(bad(format!("{path}/text"), "is longer than 2000 letters"));
        }
        let letters = l.letters.unwrap_or(0.1);
        if !(0.005..=2.0).contains(&letters) {
            let m = "must be 0.005 to 2 of the picture's height";
            return Err(bad(format!("{path}/letters"), m));
        }
        let own = l.font.as_deref();
        let own = own.map(|f| self.file(f, &format!("{path}/font")));
        let own = own.transpose()?;
        let font = own.as_deref().unwrap_or(FONT);
        let align = match l.align {
            Some(p::TextAlign::Left) => Align::Left,
            Some(p::TextAlign::Right) => Align::Right,
            _ => Align::Center,
        };
        let more = more.min(MOST_SIDE / w.max(h)).max(1.0);
        let line = l.line_spacing.unwrap_or(1.0);
        if !(0.2..=5.0).contains(&line) {
            return Err(bad(format!("{path}/line_spacing"), "must be 0.2 to 5"));
        }
        let laid = Words {
            text: words,
            size: letters * h * more,
            wide: wide.unwrap_or(0.9) * w * more,
            high: h * more * 1.1,
            align,
            font,
            line,
            whole: l.one_line,
        };
        let laid = laid.laid();
        let laid = laid.map_err(|(field, m)| bad(format!("{path}{field}"), m))?;
        let start: String = words.chars().take(24).collect();
        let [asked, got] = laid.lines;
        let small = laid.size / (h * more);
        if small < letters * 0.97 {
            notes.push(format!(
                "{path}: \"{start}\" did not fit, so its letters are {small:.3} high instead of {letters}"
            ));
        } else if got > asked {
            notes.push(format!(
                "{path}: \"{start}\" was broken into {got} lines; \"one_line\":true makes its letters smaller instead, \"wide\" gives it more room"
            ));
        }
        let lines = &laid.outlines;
        let all = || lines.iter().flatten();
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for q in all() {
            for (k, v) in [q.x, q.y].into_iter().enumerate() {
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
            }
        }
        // Whole pixels between them, one to spare.
        let side = |k: usize| (hi[k] - lo[k]).ceil() as usize + 2;
        let (pw, ph) = (side(0), side(1));
        let spare = [
            (pw as f64 - (hi[0] - lo[0])) / 2.0,
            (ph as f64 - (hi[1] - lo[1])) / 2.0,
        ];
        let mut sum = vec![0.0f32; (pw + 2) * ph];
        for line in lines {
            for (i, a) in line.iter().enumerate() {
                let b = line[(i + 1) % line.len()];
                let on = |q: glam::DVec2| [q.x - lo[0] + spare[0], hi[1] - q.y + spare[1]];
                crate::titles::draw(&mut sum, pw, ph, on(*a), on(b));
            }
        }
        let c = coded(l.color.unwrap_or([1.0; 3]));
        let mut px = Vec::with_capacity(pw * ph);
        for row in sum.chunks_exact(pw + 2) {
            let mut all = 0.0f32;
            for v in &row[..pw] {
                all += v;
                let a = all.abs().min(1.0);
                px.push([c[0] * a, c[1] * a, c[2] * a, a]);
            }
        }
        let size = [pw as f64 / more, ph as f64 / more];
        let shift = match align {
            Align::Left => size[0] / 2.0,
            Align::Center => 0.0,
            Align::Right => -size[0] / 2.0,
        };
        let down = match l.baseline {
            true => (ph as f64 / 2.0 - (hi[1] - laid.base + spare[1])) / more,
            false => 0.0,
        };
        Ok((Plate::of(pw, ph, px), size, [shift, down]))
    }

    /// All views that `stack` shows at these moments, each rendered once.
    fn views(
        &self,
        scene: &Scene,
        stack: &Stack,
        moments: &[Moment],
        kept: &mut Kept,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        type Hidden<'a> = Option<&'a HashSet<String>>;
        type Want<'a> = (&'a p::RenderRequest, &'a str, Vec<f64>, Hidden<'a>);
        let mut wanted: BTreeMap<String, Want> = BTreeMap::new();
        let mut used = HashSet::new();
        for m in moments {
            stack.each_view(*m, &mut |s| {
                let Source::View {
                    look,
                    only,
                    without,
                    ids,
                    frame,
                    shade,
                    bare,
                    ..
                } = &s.source
                else {
                    return;
                };
                let cut = only.is_some() || without.is_some() || shade.is_some();
                let hidden = without.as_ref().filter(|_| *bare);
                let all = [
                    Some((look, None)),
                    cut.then_some((ids, None)),
                    hidden.map(|h| (look, Some(h))),
                ];
                for (r, hidden) in all.into_iter().flatten() {
                    let time = frame.map_or(m.time, |f| f as f64);
                    let key = (name_without(r, hidden), time.to_bits());
                    if !used.insert(key.clone()) || kept.views.contains_key(&key) {
                        continue;
                    }
                    let all = wanted.entry(key.0);
                    all.or_insert((r, &s.path, vec![], hidden)).2.push(time);
                }
            });
        }
        kept.views.retain(|k, _| used.contains(k));
        for (name, (request, path, times, hidden)) in wanted {
            let less = hidden.map(|h| without_nodes(scene, h));
            let scene = less.as_ref().unwrap_or(scene);
            let mut request = request.clone();
            let chosen = kept.exposure.get(&name).copied().map(p::Exposure::One);
            request.exposure_ev100 = request.exposure_ev100.or(chosen);
            let frames: Vec<i64> = times.iter().map(|t| t.round() as i64).collect();
            let mut own = OutputResult {
                warnings: vec![],
                ..result.clone()
            };
            let ids = request.passes.is_some();
            let mut meter = kept.meters.remove(&name).unwrap_or_default();
            meter.clip = kept.moving;
            let out = self
                .pictures(scene, &request, &frames, &times, &mut meter, &mut own)
                .map_err(|e| in_look(e, path))?;
            let measured = meter.seen.is_some();
            kept.meters.insert(name.clone(), meter);
            if !ids && !measured {
                kept.exposure.insert(name.clone(), out.stats.exposure_ev100);
            }
            for w in own.warnings.into_iter().chain(out.warnings) {
                if !ids && !result.warnings.contains(&w) && result.warnings.len() < 40 {
                    result.warnings.push(w);
                }
            }
            match &mut result.render {
                Some(all) => merge_stats(all, &out.stats),
                None => result.render = Some(out.stats),
            }
            for (t, img) in times.iter().zip(out.images) {
                let internal = |m: String| ErrorInfo::new(ErrorCode::Internal, m);
                let [w, h] = moving::size(&img.png).map_err(internal)?;
                let (w, h) = (w as usize, h as usize);
                let bytes = moving::pixels(&img.png).map_err(internal)?;
                let names = img.objects.into_iter().map(|o| (o.object_id, o.node));
                let view = View {
                    // Numbers of 16 bits stay two bytes for each pixel.
                    pic: Arc::new(if ids {
                        Pic { w, h, rgba: bytes }
                    } else {
                        Pic::new(w, h, bytes)
                    }),
                    names: Arc::new(names.collect()),
                };
                kept.views.insert((name.clone(), t.to_bits()), view);
            }
        }
        Ok(())
    }

    /// The layers at each moment, over the pictures `under` (RGB) if there are any, as RGBA.
    pub(crate) fn lay(
        &self,
        scene: &Scene,
        stack: &Stack,
        moments: &[Moment],
        under: Option<&[Vec<u8>]>,
        kept: &mut Kept,
        result: &mut OutputResult,
    ) -> Result<Vec<Vec<u8>>, ErrorInfo> {
        self.views(scene, stack, moments, kept, result)?;
        self.laid(stack, moments, under, &kept.views, &mut kept.plates)
    }

    /// The same when all views are there.
    fn laid(
        &self,
        stack: &Stack,
        moments: &[Moment],
        under: Option<&[Vec<u8>]>,
        views: &Views,
        plates: &mut Plates,
    ) -> Result<Vec<Vec<u8>>, ErrorInfo> {
        plates.own.resize_with(stack.sheets.len(), || None);
        plates
            .within
            .resize_with(stack.sheets.len(), Default::default);
        let (w, h) = (stack.size[0] as usize, stack.size[1] as usize);
        let mut out = Vec::with_capacity(moments.len());
        for (i, m) in moments.iter().enumerate() {
            let mut onto: Vec<Px> = match under {
                Some(all) => {
                    let one = |c: &[u8; 3]| {
                        let v = c.map(|v| f32::from(v) / 255.0);
                        [v[0], v[1], v[2], 1.0]
                    };
                    all[i].as_chunks::<3>().0.iter().map(one).collect()
                }
                None => vec![[0.0; 4]; w * h],
            };
            for (k, s) in stack.sheets.iter().enumerate() {
                let much = s.seen(m.at) as f32;
                let scale = s.scale.at(m.at)[0];
                if much <= 0.0 || scale <= 0.0 {
                    continue;
                }
                let made = self.plate(stack, *m, k, views, plates, scale)?;
                let (plate, shadow) = &*made;
                let turn = s.turn.at(m.at)[0].to_radians();
                let spot = s.at.at(m.at);
                let (sin, cos) = turn.sin_cos();
                let (dx, dy) = (s.shift[0] * scale, s.shift[1] * scale);
                let mid = [
                    spot[0] * w as f64 + dx * cos - dy * sin,
                    spot[1] * h as f64 + dx * sin + dy * cos,
                ];
                let own = |p: &Plate, k: usize| (if k == 0 { p.w } else { p.h } - 2 * p.pad) as f64;
                let shown = shown_size(s, own(plate, 0), own(plate, 1));
                let mut by = [0, 1].map(|k| shown[k] / own(plate, k) * scale);
                if s.mirror {
                    by[0] = -by[0];
                }
                if let (Some(dark), Some((off, _, _, a))) = (shadow, &s.shadow) {
                    let mid = [mid[0] + off[0] * scale, mid[1] + off[1] * scale];
                    let place = Place { mid, by, turn };
                    dark.draw(&mut onto, w, &place, much * a, p::Blend::Normal);
                }
                plate.draw(&mut onto, w, &Place { mid, by, turn }, much, s.blend);
            }
            let mut rgba = finished(&onto, w, stack.smooth);
            if let Some(g) = &stack.grade {
                rgba = self.graded_pixels(rgba, stack.size, g, m.at, "/grade")?;
            }
            out.push(rgba);
        }
        Ok(out)
    }

    fn graded_pixels(
        &self,
        rgba: Vec<u8>,
        size: [u32; 2],
        g: &crate::Grade,
        frame: i64,
        path: &str,
    ) -> Result<Vec<u8>, ErrorInfo> {
        let Some(r) = &self.renderer else {
            let m = "this runtime has no renderer, which changes the colours";
            return Err(ErrorInfo::new(ErrorCode::GpuUnavailable, m).with_path(path));
        };
        r.grade(rgba, size, g, frame).map_err(|e| e.with_path(path))
    }

    /// Layer `k` at a moment, ready to be laid down.
    fn plate(
        &self,
        stack: &Stack,
        m: Moment,
        k: usize,
        views: &Views,
        plates: &mut Plates,
        scale: f64,
    ) -> Result<Made, ErrorInfo> {
        let s = &stack.sheets[k];
        let still = s.state(m, stack.fps);
        // The picture that several layers make.
        let group = |g: &Stack, plates: &mut Plates| -> Result<Pic, ErrorInfo> {
            let made = self.laid(g, &[m], None, views, plates)?.pop();
            let [w, h] = g.size.map(|v| v as usize);
            Ok(Pic::new(w, h, made.unwrap_or_default()))
        };
        if let Some((of, made)) = plates.own[k].take() {
            if of == still {
                // It may be shown smaller than before.
                let mut made = made;
                let less = less(s, &made.0, scale);
                let all = Arc::make_mut(&mut made);
                all.0.ready(less);
                if let Some(d) = &mut all.1 {
                    d.ready(less);
                }
                plates.own[k] = Some((still, made.clone()));
                return Ok(made);
            }
        }
        let mut plate = match &s.source {
            Source::Drawn(p) => (**p).clone(),
            _ => {
                let mut pic = match &s.source {
                    Source::View {
                        look,
                        only,
                        without,
                        ids,
                        fine,
                        frame,
                        shade,
                        bare,
                    } => {
                        let time = frame.map_or(m.time, |f| f as f64).to_bits();
                        let hidden = without.as_ref().filter(|_| *bare);
                        let get = |r: &p::RenderRequest, hidden: Option<&HashSet<String>>| {
                            let v = views.get(&(name_without(r, hidden), time));
                            v.ok_or_else(|| {
                                ErrorInfo::new(ErrorCode::Internal, "a view was not rendered")
                            })
                        };
                        let mut pic = (*get(look, None)?.pic).clone();
                        if let Some(h) = hidden {
                            let some =
                                part_of(get(ids, None)?, *fine as usize, &None, &None, false);
                            pic.on_ground_as(&get(look, Some(h))?.pic, &some);
                        }
                        if let Some((much, color)) = shade {
                            let some =
                                part_of(get(ids, None)?, *fine as usize, &None, &None, false);
                            pic.shade(&some, *much, *color);
                        }
                        if only.is_some() || without.is_some() {
                            let part = part_of(
                                get(ids, None)?,
                                *fine as usize,
                                only,
                                without,
                                only.is_none(),
                            );
                            pic.cut_out(&part);
                        }
                        pic
                    }
                    Source::Stills(all) => Arc::unwrap_or_clone(all.at(m, stack.fps)),
                    Source::Group(g) => group(g, &mut plates.within[k][0])?,
                    Source::Drawn(_) => unreachable!("drawn above"),
                };
                if let Some(g) = &s.grade {
                    let size = [pic.w as u32, pic.h as u32];
                    let at = format!("{}/grade", s.path);
                    pic.rgba = self.graded_pixels(pic.rgba, size, g, m.at, &at)?;
                }
                if let Some(c) = s.crop {
                    pic = pic.cropped(c);
                }
                if let (Source::Stills(_), p::Fit::Cover) = (&s.source, s.fit) {
                    pic = covering(&pic, s.size);
                }
                if let Some(k) = &s.key {
                    let c = k.color.map_or_else(|| pic.rim(), coded);
                    let v = |v: Option<f64>, usual: f64| v.unwrap_or(usual) as f32;
                    pic.key_out(c, v(k.strength, 0.5), v(k.spill, 1.0));
                }
                Plate::from_pic(&pic)
            }
        };
        let own = [plate.w as f64, plate.h as f64];
        let shown = shown_size(s, own[0], own[1]);
        // Its pixels for one of the picture.
        let fine = (own[0] / shown[0]).max(own[1] / shown[1]);
        if s.blur > 0.0 {
            plate = plate.blurred(s.blur * fine, !matches!(s.source, Source::Drawn(_)));
        }
        if s.hole.is_some() || s.corners > 0.0 {
            let mask = match &s.hole {
                Some((Hole::Stills(p), ..)) => Some(p.at(m, stack.fps)),
                Some((Hole::Layers(g), ..)) => Some(Arc::new(group(g, &mut plates.within[k][1])?)),
                _ => None,
            };
            hole(s, &mut plate, own, mask);
        }
        if let Some((width, c)) = s.outline.filter(|o| o.0 > 0.0) {
            plate = plate.outlined(width * fine, c);
        }
        let mut dark = s.shadow.map(|(_, soft, c, _)| plate.shadow(soft * fine, c));
        let less = less(s, &plate, scale);
        plate.ready(less);
        if let Some(d) = &mut dark {
            d.ready(less);
        }
        let made = Arc::new((plate, dark));
        plates.own[k] = Some((still, made.clone()));
        Ok(made)
    }
}

/// An error about a render, as one about a layer.
fn in_look(mut e: ErrorInfo, path: &str) -> ErrorInfo {
    e.path = Some(match e.path.as_deref() {
        Some("/camera") => format!("{path}/camera"),
        Some(p) if p.len() > 1 => format!("{path}/look{p}"),
        _ => path.to_owned(),
    });
    e
}

pub fn opaque(rgba: &[u8]) -> Vec<u8> {
    let px = rgba.as_chunks::<4>().0.iter();
    px.flat_map(|p| [p[0], p[1], p[2]]).collect()
}

/// Requests that look the same are the same.
fn name_of(r: &p::RenderRequest) -> String {
    serde_json::to_string(r).unwrap_or_default()
}

fn name_without(r: &p::RenderRequest, hidden: Option<&HashSet<String>>) -> String {
    let mut names: Vec<&String> = hidden.into_iter().flatten().collect();
    names.sort();
    names.iter().fold(name_of(r), |all, n| all + "|" + n)
}

fn without_nodes(scene: &Scene, hidden: &HashSet<String>) -> Scene {
    let mut less = scene.clone();
    for id in hidden {
        if let Some(n) = less.nodes.get_mut(id) {
            Arc::make_mut(n).visible = false;
        }
    }
    less
}

/// The size at which a picture of `w` x `h` is seen before `scale`.
fn shown_size(s: &Sheet, w: f64, h: f64) -> [f64; 2] {
    if let (Source::Stills(_), p::Fit::Contain) = (&s.source, s.fit) {
        let by = (s.size[0] / w).min(s.size[1] / h);
        return [w * by, h * by];
    }
    s.size
}

/// How many times smaller than itself a plate is shown.
fn less(s: &Sheet, p: &Plate, scale: f64) -> f64 {
    let (w, h) = ((p.w - 2 * p.pad) as f64, (p.h - 2 * p.pad) as f64);
    let shown = shown_size(s, w, h);
    (w / shown[0]).max(h / shown[1]) / scale
}

/// The middle of a picture that has the shape of `[w, h]`.
fn covering(p: &Pic, [w, h]: [f64; 2]) -> Pic {
    let (pw, ph) = (p.w as f64, p.h as f64);
    let by = (w / pw).max(h / ph);
    let off = |shown: f64, all: f64| ((1.0 - shown / by / all) / 2.0).max(0.0);
    let (x, y) = (off(w, pw), off(h, ph));
    p.cropped([x, y, x, y])
}

/// How much of each pixel the nodes cover that are meant, with or without where `nothing` is.
fn part_of(
    ids: &View,
    fine: usize,
    only: &Option<HashSet<String>>,
    without: &Option<HashSet<String>>,
    nothing: bool,
) -> Vec<f32> {
    let meant = |n: &String| {
        only.as_ref().is_none_or(|o| o.contains(n))
            && !without.as_ref().is_some_and(|w| w.contains(n))
    };
    let mut there = vec![false; 1 << 16];
    there[0] = nothing;
    for (id, name) in ids.names.iter() {
        if let Some(t) = there.get_mut(*id as usize) {
            *t = meant(name);
        }
    }
    let (w, h) = (ids.pic.w / fine, ids.pic.h / fine);
    let px = ids.pic.rgba.as_chunks::<2>().0;
    engine3d_geometry::par::map(h, |y| {
        let one = |x: usize| {
            let mut n = 0;
            for j in 0..fine {
                let row = (y * fine + j) * ids.pic.w + x * fine;
                n += px[row..row + fine]
                    .iter()
                    .filter(|v| there[usize::from(u16::from_be_bytes(**v))])
                    .count();
            }
            n as f32 / (fine * fine) as f32
        };
        (0..w).map(one).collect::<Vec<f32>>()
    })
    .concat()
}

/// Leaves of a plate what its mask and its round corners let through. `own` is its size without
/// what a blur has added.
fn hole(s: &Sheet, plate: &mut Plate, own: [f64; 2], mask: Option<Arc<Pic>>) {
    let (w, h) = (own[0] as usize, own[1] as usize);
    let short = own[0].min(own[1]);
    // Pixels need not be square.
    let shown = shown_size(s, own[0], own[1]);
    let by = [shown[0] / own[0], shown[1] / own[1]];
    let half = [shown[0] / 2.0, shown[1] / 2.0];
    let seen = shown[0].min(shown[1]);
    let round = (s.corners * seen) as f32;
    let hf = half.map(|v| v as f32);
    let from_middle = |x: usize, y: usize| {
        let a = (x as f64 + 0.5) * by[0] - half[0];
        let b = (y as f64 + 0.5) * by[1] - half[1];
        (a as f32, b as f32)
    };
    let px = by[0].max(by[1]) as f32;
    let corner = |x: usize, y: usize| {
        let (a, b) = from_middle(x, y);
        (0.5 - outside(a, b, hf, round) / px).clamp(0.0, 1.0)
    };
    let Some((hole, soft, invert)) = &s.hole else {
        plate.masked(corner);
        return;
    };
    let turned = |v: f32| if *invert { 1.0 - v } else { v };
    // From nothing at the edge to all of it `soft` further in.
    let faded = |d: f32| {
        let long = (*soft * seen) as f32;
        if long <= px {
            (0.5 - d / px).clamp(0.0, 1.0)
        } else {
            let t = (-d / long).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
    };
    let map = match hole {
        Hole::Stills(_) | Hole::Layers(_) => mask.map(|p| p.as_mask(w, h)),
        Hole::Gradient(g) => {
            let one = |i: usize| {
                let c = shade(g, own, (i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
                0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
            };
            Some((0..w * h).map(one).collect())
        }
        Hole::Oval | Hole::Box => None,
    };
    let map = map.map(|m: Vec<f32>| {
        let sigma = *soft * short / 2.0;
        if sigma < 0.3 {
            return m;
        }
        let mut px: Vec<Px> = m.iter().map(|v| [*v; 4]).collect();
        crate::plate::soften(&mut px, w, h, sigma);
        px.iter().map(|p| p[0]).collect()
    });
    let of = |x: usize, y: usize| {
        let (a, b) = from_middle(x, y);
        match (&map, hole) {
            (Some(m), _) => turned(m[y * w + x]) * if round > 0.0 { corner(x, y) } else { 1.0 },
            (_, Hole::Oval) => {
                // Near its edge, the distance to it.
                let (u, v) = (a / hf[0], b / hf[1]);
                let len = u.hypot(v);
                let steep = (u / hf[0]).hypot(v / hf[1]) / len.max(1e-6);
                turned(faded((len - 1.0) / steep.max(1e-6)))
            }
            _ => turned(faded(outside(a, b, hf, round))),
        }
    };
    plate.masked(of);
}
