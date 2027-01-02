//! Runtime: sessions, transactions, history, idempotent requests, outputs and artifacts.
//!
//! One [`Runtime`] hosts many named sessions (scenes). Writes to a session are
//! serialised by its mutex; each committed batch publishes a new immutable
//! `Arc<Scene>` revision that outputs (inspect, export, render) read from.
//!
//! Rendering is pluggable through [`RenderBackend`] so model-only use never
//! initialises a GPU.

use base64::Engine as _;
use engine3d_protocol::{
    self as p, ArtifactRef, ErrorCode, ErrorInfo, Op, OutputRequest, OutputResult, Request,
    Response,
};
use engine3d_scene::ops::{FilmPart, Reel};
use engine3d_scene::{apply_op_with, finish_batch, AssetLoader, Changes, Kind, NoAssets, Scene};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

pub use engine3d_scene::{ops::suggest, TICKS_PER_FRAME};

mod around;
pub mod artifacts;
mod clips;
mod colours;
mod compose;
pub mod draft;
mod film;
mod labels;
mod lit;
mod meter;
mod moving;
mod opened;
mod plate;
pub mod progress;
mod stereo;
mod titles;
mod video;
mod web;
pub use artifacts::{Artifact, ArtifactStore};

/// Engine build identifier written into replay logs.
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Runtime limits and file-system roots.
#[derive(Debug, Clone)]
pub struct Config {
    /// Directory that `path` fields in outputs resolve under. `None` disables file writes.
    pub output_root: Option<PathBuf>,
    /// Directory that texture and import paths resolve under.
    pub asset_root: Option<PathBuf>,
    /// Undo entries kept per session.
    pub max_history: usize,
    /// Request IDs remembered per session for idempotent retries.
    pub max_request_ids: usize,
    /// Bytes of artifacts kept in memory (oldest evicted first).
    pub max_artifact_bytes: usize,
    /// Largest render size per side.
    pub max_render_size: u32,
    /// Most images one render output may produce.
    pub max_images_per_request: usize,
    /// Told every few seconds how far a film is.
    pub progress: Option<fn(&str)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            output_root: None,
            asset_root: None,
            max_history: 256,
            max_request_ids: 1024,
            max_artifact_bytes: 512 << 20,
            max_render_size: 8192,
            max_images_per_request: 1024,
            progress: None,
        }
    }
}

/// Something a renderer keeps from one picture of a clip to the next.
#[derive(Clone, Default)]
pub struct Past(Arc<std::sync::Mutex<Kept>>);

type Kept = Option<Box<dyn std::any::Any + Send>>;

impl Past {
    pub fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl std::fmt::Debug for Past {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Past")
    }
}

/// A render job after validation.
#[derive(Debug, Clone)]
pub struct RenderJob {
    /// Is told whenever a frame is begun.
    pub progress: Option<Arc<progress::Teller>>,
    /// Who is told how far one long picture is, if it is the only one.
    pub tell: Option<fn(&str)>,
    /// The first frame, if the exposure was asked for: a black picture there is a mistake, while
    /// one that gets dark later is a night that falls.
    pub exposed: Option<i64>,
    pub cameras: Vec<String>,
    pub frames: Vec<i64>,
    /// The times shown, in frames, if they lie between the `frames` (slow motion).
    pub times: Vec<f64>,
    /// Cameras that move, as they are at each frame. Those not in it stand still.
    pub moved: Vec<BTreeMap<String, engine3d_scene::model::Camera>>,
    pub size: [u32; 2],
    pub preset: String,
    /// A photo all around instead, with the bytes of its file.
    pub hdri: Option<(p::Hdri, Arc<Vec<u8>>)>,
    pub passes: Vec<String>,
    pub clouds: Option<Clouds>,
    pub haze: Option<Haze>,
    /// Fixed exposure; `None` lets the renderer choose and report it.
    pub exposure_ev100: Option<f64>,
    /// No pictures: only the exposure it would choose.
    pub only_exposure: bool,
    /// Where lights change over time: the scene with all of them at their brightest, and the
    /// same with a sun that goes up or down as it is now. The exposure is chosen by these.
    pub brightest: Option<[Arc<Scene>; 2]>,
    /// 2x2 supersampling and soft shadows (`quality: "high"`).
    pub high_quality: bool,
    /// Light paths a pixel, for pictures traced as a whole (`quality: "final"`).
    pub samples: Option<u32>,
    /// Khronos PBR Neutral instead of ACES.
    pub tonemap: Tonemap,
    /// Colour behind everything (linear), shown as set; `None` for the default.
    pub background: Option<[f64; 3]>,
    /// Nothing behind the objects: colour pictures with alpha. The floor leaves only its shadows.
    pub transparent: bool,
    /// Shadow-catching floor.
    pub ground: bool,
    /// Colour of the floor, and of the earth under the sky.
    pub ground_color: Option<[f64; 3]>,
    /// Screen-space ambient occlusion (contact shadows).
    pub ao: bool,
    /// Metal and glossy objects reflect the scene, traced. (Glass always is.)
    pub reflections: bool,
    /// Traced bounced light.
    pub bounce: bool,
    /// Where the renderer keeps what makes pictures of one clip alike. None for single pictures.
    pub past: Option<Past>,
    /// Halo around bright emissive materials.
    pub glow: bool,
    /// Rays and spots of very bright things.
    pub glare: Option<Glare>,
    /// Depth of field.
    pub focus: Option<p::Focus>,
    /// Share of a frame during which things that move smear.
    pub motion_blur: f64,
    /// Looks drawn instead of photographed.
    pub drawn: Option<Drawn>,
    /// Colours of the finished picture.
    pub grade: Option<Grade>,
    /// Light wanted at places of the scene besides the picture (with `samples` only).
    pub baked: Option<Arc<Baked>>,
}

/// Light to be found at places of a scene.
#[derive(Debug, Default)]
pub struct Baked {
    pub spots: Vec<engine3d_scene::lit::Spot>,
    /// Paths from each.
    pub samples: u32,
    /// Views from between the surfaces, at most.
    pub views: usize,
    found: Mutex<Option<engine3d_scene::lit::Found>>,
}

impl Baked {
    pub fn keep(&self, found: engine3d_scene::lit::Found) {
        *self.found.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
    }

    fn take(&self) -> Option<engine3d_scene::lit::Found> {
        self.found.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

pub use p::CloudKind;

/// Clouds in the sky.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clouds {
    pub kind: CloudKind,
    /// Share of the sky.
    pub cover: f64,
    /// Metres above the ground.
    pub height: f64,
    pub seed: u64,
    /// They shade the land.
    pub shadows: bool,
    /// Metres a second along x and z.
    pub wind: [f64; 2],
    /// How far it has blown them by now.
    pub shift: [f64; 2],
}

impl Clouds {
    /// As they are at a frame.
    fn at(self, frame: f64) -> Clouds {
        let seconds = frame / 30.0;
        Clouds {
            shift: self.wind.map(|w| w * seconds),
            ..self
        }
    }
}

/// Air that is not quite clear.
pub use p::HazeLook as Haze;

/// `GradeLook` of the protocol, with what was left out filled in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grade {
    pub exposure: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub warmth: f64,
    pub tint: f64,
    pub shadows: Option<[f64; 3]>,
    pub highlights: Option<[f64; 3]>,
    pub vignette: f64,
    pub grain: f64,
    pub sharpen: f64,
    pub fringe: f64,
}

/// `GlareLook` of the protocol, with what was left out filled in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glare {
    pub rays: u32,
    /// Share of the picture's height.
    pub length: f64,
    /// Where the first ray points, anticlockwise from the right.
    pub turn_deg: f64,
    pub spots: f64,
    pub color: [f64; 3],
    pub strength: f64,
}

fn glare_of(g: &p::Glare) -> Option<Glare> {
    let l = g.look()?;
    let flat = l.style.as_deref() == Some("anamorphic");
    Some(Glare {
        rays: l.rays?,
        length: l.length?,
        turn_deg: l.turn_deg? + if flat { 0.0 } else { 90.0 },
        spots: l.spots?,
        color: l.color?,
        strength: l.strength?,
    })
}

/// All that a request's grade sets; `None` for a style that does not exist.
fn grade_of(g: &p::Grade) -> Option<Grade> {
    let l = g.look()?;
    Some(Grade {
        exposure: l.exposure.unwrap_or(0.0),
        contrast: l.contrast.unwrap_or(1.0),
        saturation: l.saturation.unwrap_or(1.0),
        warmth: l.warmth.unwrap_or(0.0),
        tint: l.tint.unwrap_or(0.0),
        shadows: l.shadows,
        highlights: l.highlights,
        vignette: l.vignette.unwrap_or(0.0),
        grain: l.grain.unwrap_or(0.0),
        sharpen: l.sharpen.unwrap_or(0.0),
        fringe: l.fringe.unwrap_or(0.0),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawnStyle {
    Cartoon,
    Ink,
    Pencil,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    pub style: DrawnStyle,
    /// Width of the outlines in pixels.
    pub lines: f64,
    /// Linear.
    pub line_color: [f64; 3],
    /// Steps of brightness of a cartoon.
    pub bands: u32,
}

impl RenderJob {
    /// When picture `i` is, in frames.
    pub fn time(&self, i: usize) -> f64 {
        let frame = || self.frames.get(i).map_or(0.0, |f| *f as f64);
        self.times.get(i).copied().unwrap_or_else(frame)
    }
}

/// Tone mapper for the colour pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tonemap {
    /// Filmic ACES fit (default).
    #[default]
    Aces,
    /// Khronos PBR Neutral: keeps base colours as set.
    Neutral,
    /// AgX, Blender's default view transform since 4.0: photographic, desaturates
    /// highlights smoothly.
    Agx,
    /// No curve: colours as they are, cut off at white. Blender's `Standard`.
    Standard,
    /// Not to be looked at: the light as powers of two, for what has to measure it. See
    /// [`wide`]. A plain backdrop is white.
    Wide,
}

/// Linear background colour of pictures without a sky unless the request names one.
pub const BACKGROUND: [f64; 3] = [0.045, 0.05, 0.06];

/// Stops to either side of 1 that [`Tonemap::Wide`] reaches.
const WIDE_STOPS: f32 = 12.0;

/// What [`Tonemap::Wide`] shows (linear) for light of this strength.
pub fn wide(light: f32) -> f32 {
    let least = (-WIDE_STOPS).exp2();
    ((light.max(least).log2() + WIDE_STOPS) / (2.0 * WIDE_STOPS)).min(1.0)
}

/// The light that [`wide`] shows so.
pub fn unwide(shown: f32) -> f32 {
    ((shown * 2.0 - 1.0) * WIDE_STOPS).exp2()
}

/// What the renderer produced for one render output.
#[derive(Debug, Clone, Default)]
pub struct RenderOutput {
    /// In camera x frame x pass order.
    pub images: Vec<RenderedImage>,
    pub stats: p::RenderStats,
    pub warnings: Vec<String>,
}

/// Reads asset paths under the configured asset root (same rules as output paths).
struct RootLoader<'a>(&'a Path);

/// A kind of moving picture, and how many frames of the scene go by from one to the next.
struct Clip {
    name: &'static str,
    step: i64,
}

impl Clip {
    /// The file with these PNGs, its MIME type and the end of its name.
    fn make(
        &self,
        scene: &Scene,
        shots: &[&[u8]],
        size: [u32; 2],
        dots: bool,
    ) -> Result<(Vec<u8>, &'static str, &'static str), ErrorInfo> {
        let (num, den) = scene.fps;
        let seconds = self.step as f64 * f64::from(den) / f64::from(num.max(1));
        let (made, mime, end) = match self.name {
            "gif" => (moving::gif(shots, size, seconds, dots), "image/gif", "gif"),
            "apng" => (moving::apng(shots, size, seconds), "image/apng", "png"),
            _ => (video::mp4(shots, size, seconds), "video/mp4", "mp4"),
        };
        let bytes = made.map_err(|m| ErrorInfo::new(ErrorCode::Internal, m))?;
        Ok((bytes, mime, end))
    }
}

/// Longest video: half a minute at 30 pictures a second.
const MAX_VIDEO_FRAMES: usize = 900;

/// Largest asset file read.
const MAX_ASSET_BYTES: u64 = 256 << 20;

impl RootLoader<'_> {
    fn place(&self, rel: &str) -> Result<PathBuf, ErrorInfo> {
        resolve_under(self.0, rel).map_err(|mut e| {
            e.message =
                format!("asset path '{rel}' must be relative and stay inside the asset root");
            e
        })
    }
}

impl AssetLoader for RootLoader<'_> {
    fn load(&self, rel: &str) -> Result<Vec<u8>, ErrorInfo> {
        let full = self.place(rel)?;
        let meta = std::fs::metadata(&full)
            .map_err(|e| ErrorInfo::new(ErrorCode::Io, format!("{rel}: {e}")))?;
        if meta.len() > MAX_ASSET_BYTES {
            return Err(ErrorInfo::new(
                ErrorCode::InvalidValue,
                format!(
                    "{rel} is {} bytes; assets are limited to {MAX_ASSET_BYTES}",
                    meta.len()
                ),
            ));
        }
        std::fs::read(&full).map_err(|e| ErrorInfo::new(ErrorCode::Io, format!("{rel}: {e}")))
    }

    fn list(&self, pattern: &str) -> Result<Vec<String>, ErrorInfo> {
        let bad = |m: String| ErrorInfo::new(ErrorCode::InvalidValue, m);
        let (folder, name) = pattern.rsplit_once('/').unwrap_or((".", pattern));
        let ends = name.split_once('*').filter(|(_, b)| !b.contains('*'));
        let Some((start, end)) = ends.filter(|_| !folder.contains('*')) else {
            let m = format!("'{pattern}': one * in the file's name, as clip/*.jpg");
            return Err(bad(m));
        };
        let full = resolve_under(self.0, folder).map_err(|mut e| {
            e.message = format!("asset path '{pattern}' must stay inside the asset root");
            e
        })?;
        let read = |e| ErrorInfo::new(ErrorCode::Io, format!("{folder}: {e}"));
        let mut names: Vec<String> = std::fs::read_dir(&full)
            .map_err(read)?
            .filter_map(|f| f.ok()?.file_name().into_string().ok())
            .filter(|n| {
                n.len() >= start.len() + end.len() && n.starts_with(start) && n.ends_with(end)
            })
            .collect();
        if names.is_empty() {
            return Err(ErrorInfo::new(
                ErrorCode::Io,
                format!("no file is called {pattern}"),
            ));
        }
        // 2 comes before 10.
        names.sort_by_cached_key(|n| {
            let mut key: Vec<(u64, char)> = Vec::new();
            let mut number: Option<u64> = None;
            for c in n.chars() {
                match c.to_digit(10) {
                    Some(d) => {
                        let v = number.unwrap_or(0).saturating_mul(10);
                        number = Some(v.saturating_add(u64::from(d)));
                    }
                    None => {
                        key.extend(number.take().map(|v| (v, '0')));
                        key.push((u64::MAX, c));
                    }
                }
            }
            key.extend(number.map(|v| (v, '0')));
            (key, n.clone())
        });
        let whole = |n: String| match folder {
            "." => n,
            _ => format!("{folder}/{n}"),
        };
        Ok(names.into_iter().map(whole).collect())
    }

    fn film(&self, rel: &str, part: &FilmPart) -> Option<Result<Reel, ErrorInfo>> {
        clips::is_video(rel).then(|| clips::read(&self.place(rel)?, rel, part))
    }
}

/// One rendered image.
#[derive(Debug, Clone)]
pub struct RenderedImage {
    pub camera: String,
    pub frame: i64,
    pub pass: String,
    pub png: Vec<u8>,
    pub objects: Vec<p::VisibleObject>,
}

/// The scene with a camera that sees all of it, for a scene that has none, and its name.
fn onlooker(scene: &Scene, [w, h]: [u32; 2]) -> Result<(String, Scene), ErrorInfo> {
    let mut with = scene.clone();
    let mut name = "view".to_owned();
    while with.kind_of(&name).is_some() {
        name.push('_');
    }
    let op = serde_json::json!({"op": "camera.frame", "id": name, "direction": [0.5, 0.45, 1],
        "margin": 0.1, "aspect": f64::from(w.max(1)) / f64::from(h.max(1))});
    let op: p::Op = serde_json::from_value(op)
        .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e.to_string()))?;
    engine3d_scene::apply_op(&mut with, &op, 0, &mut Changes::default()).map_err(|e| {
        let m = format!(
            "the scene has no camera, and none could be placed: {}",
            e.message
        );
        ErrorInfo::new(ErrorCode::InvalidValue, m)
            .with_path("/camera")
            .with_hint("Make one with camera.look_at or camera.frame and name it here.")
    })?;
    Ok((name, with))
}

/// The size of a render that names none.
fn usual_size(req: &p::RenderRequest) -> [u32; 2] {
    if req.panorama {
        [2048, 1024]
    } else {
        [512, 512]
    }
}

/// The named stretches of an export, in seconds.
fn clips(scene: &Scene, req: &p::ExportRequest) -> Result<Vec<engine3d_formats::Clip>, ErrorInfo> {
    let bad = |name: &str, m: String| {
        Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/clips/{name}")))
    };
    if req.animation == Some(false) {
        no_clips(req)?;
    }
    let mut out = Vec::new();
    for (name, clip) in &req.clips {
        let (from, to, nodes) = match clip {
            p::Clip::Frames([a, b]) => (*a, *b, None),
            p::Clip::Of(c) => (c.from, c.to, c.nodes.clone()),
        };
        if !(from >= 0.0 && to > from && to <= 1e7) {
            let m = format!(
                "a clip goes from one frame, 0 or later, to a later one, not {from} to {to}"
            );
            return bad(name, m);
        }
        if let Some(id) = (nodes.iter().flatten()).find(|id| !scene.nodes.contains_key(*id)) {
            return bad(name, format!("no node named '{id}'"));
        }
        let second = |f: f64| f * f64::from(scene.fps.1) / f64::from(scene.fps.0);
        out.push(engine3d_formats::Clip {
            name: name.clone(),
            from: second(from),
            to: second(to),
            nodes,
        });
    }
    Ok(out)
}

fn no_clips(req: &p::ExportRequest) -> Result<(), ErrorInfo> {
    if req.clips.is_empty() {
        return Ok(());
    }
    let m = "clips go with glb and its animation";
    Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/clips"))
}

/// Add the counts of `b` to `a`; per-view figures keep the larger value.
fn merge_stats(a: &mut p::RenderStats, b: &p::RenderStats) {
    a.images += b.images;
    a.views += b.views;
    a.mesh_uploads += b.mesh_uploads;
    a.mesh_cache_hits += b.mesh_cache_hits;
    a.texture_uploads += b.texture_uploads;
    a.texture_cache_hits += b.texture_cache_hits;
    a.draw_calls = a.draw_calls.max(b.draw_calls);
    a.instances = a.instances.max(b.instances);
    a.shadow_maps_rendered += b.shadow_maps_rendered;
    a.shadow_maps_reused += b.shadow_maps_reused;
    a.traced_objects = a.traced_objects.max(b.traced_objects);
    a.traced_paths += b.traced_paths;
    a.slots = a.slots.max(b.slots);
    a.ms += b.ms;
}

/// GPU (or other) renderer plugged into the runtime.
pub trait RenderBackend: Send + Sync {
    /// Render every camera x frame x pass. Images must come back in that order.
    fn render(&self, scene: &Scene, job: &RenderJob) -> Result<RenderOutput, ErrorInfo>;

    /// Change the colours of a finished picture (RGBA).
    fn grade(
        &self,
        _rgba: Vec<u8>,
        _size: [u32; 2],
        _grade: &Grade,
        _frame: i64,
    ) -> Result<Vec<u8>, ErrorInfo> {
        let m = "this renderer does not change colours";
        Err(ErrorInfo::new(ErrorCode::GpuUnavailable, m))
    }
}

/// One committed history entry.
struct HistoryEntry {
    /// State before the edit.
    before: Arc<Scene>,
}

/// One scene's live state.
pub struct Session {
    name: String,
    scene: Arc<Scene>,
    /// Cached `scene.state_hash()`, updated whenever `scene` changes.
    hash: String,
    revision: u64,
    undo: VecDeque<HistoryEntry>,
    redo: Vec<Arc<Scene>>,
    request_ids: HashMap<String, (blake3::Hash, Response)>,
    request_order: VecDeque<String>,
    /// Canonical JSON of every committed request, in order.
    log: Vec<String>,
}

impl Session {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            scene: Arc::new(Scene::default()),
            hash: Scene::default().state_hash(),
            revision: 0,
            undo: VecDeque::new(),
            redo: Vec::new(),
            request_ids: HashMap::new(),
            request_order: VecDeque::new(),
            log: Vec::new(),
        }
    }

    /// Replace the current scene and refresh the cached hash; returns the previous scene.
    fn set_scene(&mut self, scene: Arc<Scene>) -> Arc<Scene> {
        self.hash = scene.state_hash();
        std::mem::replace(&mut self.scene, scene)
    }

    pub fn scene_hash(&self) -> &str {
        &self.hash
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The current immutable revision. Readers can hold it while writers continue.
    pub fn snapshot(&self) -> Arc<Scene> {
        Arc::clone(&self.scene)
    }

    /// What was done to it: one request a line, as in `log_jsonl`.
    pub fn log(&self) -> &[String] {
        &self.log
    }

    /// Replay log: a header line followed by one canonical request per line.
    pub fn log_jsonl(&self) -> String {
        let header = serde_json::json!({
            "engine3d_log": 1,
            "protocol_version": p::PROTOCOL_VERSION,
            "engine_version": ENGINE_VERSION,
            "scene": self.name,
            "revision": self.revision,
            "scene_hash": self.hash,
        });
        let mut out = header.to_string();
        out.push('\n');
        for line in &self.log {
            out.push_str(line);
            out.push('\n');
        }
        out
    }
}

pub struct Runtime {
    config: Config,
    sessions: Mutex<BTreeMap<String, Arc<Mutex<Session>>>>,
    artifacts: Mutex<ArtifactStore>,
    renderer: Option<Arc<dyn RenderBackend>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Runtime {
    pub fn new(config: Config) -> Self {
        let max = config.max_artifact_bytes;
        Self {
            config,
            sessions: Mutex::new(BTreeMap::new()),
            artifacts: Mutex::new(ArtifactStore::new(max)),
            renderer: None,
        }
    }

    pub fn with_renderer(mut self, r: Arc<dyn RenderBackend>) -> Self {
        self.renderer = Some(r);
        self
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn session(&self, name: &str) -> Arc<Mutex<Session>> {
        Arc::clone(
            lock(&self.sessions)
                .entry(name.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(Session::new(name)))),
        )
    }

    /// Drop a session and its history. Returns whether it existed.
    pub fn close_session(&self, name: &str) -> bool {
        lock(&self.sessions).remove(name).is_some()
    }

    pub fn session_names(&self) -> Vec<String> {
        lock(&self.sessions).keys().cloned().collect()
    }

    pub fn artifact(&self, id: &str) -> Option<Artifact> {
        lock(&self.artifacts).get(id)
    }

    /// Apply a request given as JSON text. Never panics on bad input: malformed requests
    /// produce `ok: false` responses with a structured error.
    pub fn apply_json(&self, text: &str) -> Response {
        let start = Instant::now();
        let value: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                return self.early_error(
                    "default",
                    None,
                    ErrorInfo::new(ErrorCode::InvalidJson, e.to_string()),
                    start,
                );
            }
        };
        self.apply_value(value)
    }

    /// Apply a request given as a parsed JSON value.
    pub fn apply_value(&self, value: Value) -> Response {
        let start = Instant::now();
        let scene = value
            .get("scene")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned();
        let rid = value
            .get("request_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        match parse_request(value) {
            Ok(req) => self.apply(req),
            Err(e) => self.early_error(&scene, rid, e, start),
        }
    }

    fn early_error(
        &self,
        scene: &str,
        request_id: Option<String>,
        error: ErrorInfo,
        start: Instant,
    ) -> Response {
        let (revision, scene_hash) = match lock(&self.sessions).get(scene) {
            Some(s) => {
                let s = lock(s);
                (s.revision, s.hash.clone())
            }
            None => (0, Scene::default().state_hash()),
        };
        Response {
            ok: false,
            scene: scene.to_owned(),
            revision,
            request_id,
            scene_hash,
            created: vec![],
            updated: vec![],
            deleted: vec![],
            outputs: vec![],
            warnings: vec![],
            notes: vec![],
            error: Some(error),
            elapsed_ms: start.elapsed().as_secs_f64() * 1e3,
        }
    }

    /// Apply a typed request.
    pub fn apply(&self, req: Request) -> Response {
        let start = Instant::now();
        let session = self.session(&req.scene);
        let mut s = lock(&session);
        let canonical = serde_json::to_string(&req).unwrap_or_default();
        let payload_hash = blake3::hash(canonical.as_bytes());

        // Idempotent retries are checked before the base revision.
        if let Some(rid) = &req.request_id {
            if let Some((h, resp)) = s.request_ids.get(rid) {
                if *h == payload_hash {
                    return resp.clone();
                }
                let mut e = ErrorInfo::new(
                    ErrorCode::RequestIdReused,
                    format!("request_id '{rid}' was already used with a different payload"),
                );
                e.hint = Some("Use a new request_id for a different request.".into());
                return finish(&s, &req, Changes::default(), vec![], Err(e), start);
            }
        }

        let resp = self.apply_locked(&mut s, &req, &canonical, start);
        // A failed request changed nothing, so its ID stays free: the caller can correct the
        // request, or send it again once the scene allows it, under the same ID.
        if let (Some(rid), true) = (&req.request_id, resp.ok) {
            s.request_ids
                .insert(rid.clone(), (payload_hash, resp.clone()));
            s.request_order.push_back(rid.clone());
            while s.request_order.len() > self.config.max_request_ids {
                if let Some(old) = s.request_order.pop_front() {
                    s.request_ids.remove(&old);
                }
            }
        }
        resp
    }

    fn apply_locked(
        &self,
        s: &mut Session,
        req: &Request,
        canonical: &str,
        start: Instant,
    ) -> Response {
        if req.version != p::PROTOCOL_VERSION {
            let e = ErrorInfo::new(
                ErrorCode::UnsupportedVersion,
                format!(
                    "protocol version {} is not supported; use {}",
                    req.version,
                    p::PROTOCOL_VERSION
                ),
            )
            .with_path("/version");
            return finish(s, req, Changes::default(), vec![], Err(e), start);
        }
        if let Some(base) = req.base_revision {
            if base != s.revision {
                let mut e = ErrorInfo::new(
                    ErrorCode::RevisionConflict,
                    format!(
                        "request is based on revision {base} but the scene is at revision {}",
                        s.revision
                    ),
                )
                .with_path("/base_revision")
                .with_hint("Inspect the current state and resubmit against the current revision.");
                e.current_revision = Some(s.revision);
                return finish(s, req, Changes::default(), vec![], Err(e), start);
            }
        }

        // Edits.
        let mut changes = Changes::default();
        let has_history = req.ops.iter().any(Op::is_history);
        if has_history {
            if req.ops.len() != 1 {
                let idx = req.ops.iter().position(Op::is_history).unwrap_or(0);
                let mut e = ErrorInfo::new(
                    ErrorCode::HistoryNotAlone,
                    "history.undo and history.redo must be the only op in their request",
                )
                .with_path(format!("/ops/{idx}"));
                e.op_index = Some(idx);
                return finish(s, req, changes, vec![], Err(e), start);
            }
            let result = match &req.ops[0] {
                Op::HistoryUndo(_) => undo(s),
                _ => redo(s),
            };
            match result {
                Ok(ch) => {
                    changes = ch;
                    s.revision += 1;
                    s.log.push(canonical.to_owned());
                }
                Err(e) => return finish(s, req, changes, vec![], Err(e), start),
            }
        } else if !req.ops.is_empty() {
            let mut staged = (*s.scene).clone();
            let root_loader;
            let loader: &dyn AssetLoader = match &self.config.asset_root {
                Some(root) => {
                    root_loader = RootLoader(root);
                    &root_loader
                }
                None => &NoAssets,
            };
            for (i, op) in req.ops.iter().enumerate() {
                if let Err(e) = apply_op_with(&mut staged, op, i, &mut changes, loader) {
                    return finish(s, req, Changes::default(), vec![], Err(e), start);
                }
            }
            if let Err(e) = finish_batch(&s.scene, &staged, &req.ops, &mut changes) {
                return finish(s, req, Changes::default(), vec![], Err(e), start);
            }
            let before = s.set_scene(Arc::new(staged));
            s.undo.push_back(HistoryEntry { before });
            while s.undo.len() > self.config.max_history {
                s.undo.pop_front();
            }
            s.redo.clear();
            s.revision += 1;
            s.log.push(canonical.to_owned());
        }

        // Outputs run against the committed snapshot and fail independently.
        let snapshot = s.snapshot();
        let hash = s.hash.clone();
        let outputs = req
            .outputs
            .iter()
            .enumerate()
            .map(|(i, o)| self.run_output(&snapshot, s.revision, &hash, i, o))
            .collect();
        finish(s, req, changes, outputs, Ok(()), start)
    }

    fn run_output(
        &self,
        scene: &Arc<Scene>,
        revision: u64,
        hash: &str,
        index: usize,
        out: &OutputRequest,
    ) -> OutputResult {
        let mut result = OutputResult {
            ok: true,
            kind: out.kind().to_owned(),
            inspect: None,
            check: None,
            artifacts: vec![],
            render: None,
            film: None,
            shape: None,
            error: None,
            warnings: vec![],
        };
        let r = match out {
            OutputRequest::Inspect(req) => {
                engine3d_scene::inspect(scene, revision, hash, req).map(|rep| {
                    result.inspect = Some(rep);
                })
            }
            OutputRequest::Check(req) => engine3d_scene::check(scene, req).map(|rep| {
                result.check = Some(rep);
            }),
            OutputRequest::Export(req) => self.export(scene, req, &mut result),
            OutputRequest::Render(req) => self.render(scene, req, &mut result),
            OutputRequest::Film(req) => self.film(scene, req, &mut result),
            OutputRequest::Compose(req) => self.compose(scene, req, &mut result),
        };
        if let Err(mut e) = r {
            e.path = Some(format!(
                "/outputs/{index}{}",
                e.path.take().unwrap_or_default()
            ));
            result.ok = false;
            result.error = Some(e);
        }
        result
    }

    fn export(
        &self,
        scene: &Scene,
        req: &p::ExportRequest,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        use engine3d_formats::still::Kind;
        // A name without an ending gets the one of its format: no program opens it else.
        let bare = req.path.as_deref().filter(|p| {
            let name = p.rsplit(['/', '\\']).next().unwrap_or(p);
            !name.is_empty() && !name.contains('.')
        });
        let ending = serde_json::to_value(req.format).ok();
        if let (Some(path), Some(Value::String(ending))) = (bare, ending) {
            let named = p::ExportRequest {
                path: Some(format!("{path}.{ending}")),
                ..req.clone()
            };
            return self.export(scene, &named, result);
        }
        let plays = matches!(
            req.format,
            p::ExportFormat::Glb
                | p::ExportFormat::Fbx
                | p::ExportFormat::Blend
                | p::ExportFormat::Usda
                | p::ExportFormat::Usdz
        );
        if req.game.is_some() && !plays {
            let m = "game goes with glb, fbx, blend, usda and usdz";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/game"));
        }
        let prints = matches!(req.format, p::ExportFormat::Stl | p::ExportFormat::ThreeMf);
        if req.printer.is_some() && !prints {
            let m = "printer goes with stl and 3mf";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/printer"));
        }
        let draws = matches!(req.format, p::ExportFormat::Drawing | p::ExportFormat::Dxf);
        if req.drawing.is_some() && !draws {
            let m = "drawing goes with the formats drawing (an SVG) and dxf";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/drawing"));
        }
        if req.page.is_some() && req.format != p::ExportFormat::Html {
            let m = "page goes with html";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/page"));
        }
        let still = match req.format {
            p::ExportFormat::Stl => Some((Kind::Stl, "model/stl")),
            p::ExportFormat::ThreeMf => Some((Kind::ThreeMf, "model/3mf")),
            p::ExportFormat::Obj => Some((Kind::Obj, "model/obj")),
            p::ExportFormat::Ply => Some((Kind::Ply, "application/octet-stream")),
            p::ExportFormat::Step => Some((Kind::Step, "model/step")),
            p::ExportFormat::Drawing => Some((Kind::Drawing, "image/svg+xml")),
            p::ExportFormat::Dxf => Some((Kind::Dxf, "image/vnd.dxf")),
            _ => None,
        };
        if let Some((kind, mime)) = still {
            return self.export_still(scene, req, kind, mime, result);
        }
        if req.format == p::ExportFormat::Svg {
            return self.export_layout(scene, req, result);
        }
        let only = [
            (req.mesh.is_some(), "mesh"),
            (req.frame.is_some(), "frame"),
            (req.size_mm.is_some(), "size_mm"),
            (req.solid, "solid"),
            (req.detail.is_some(), "detail"),
        ];
        if let Some((_, name)) = only.iter().find(|o| o.0) {
            let m = match *name {
                "mesh" => {
                    "mesh goes with svg; for other formats name nodes, or leave it out".into()
                }
                _ => format!("{name} goes with stl, 3mf, step, drawing, dxf, obj and ply"),
            };
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/{name}")));
        }
        let picked = match &req.nodes {
            None => None,
            Some(ids) => {
                if let Some(k) = ids.iter().position(|id| !scene.nodes.contains_key(id)) {
                    let m = format!("no node named '{}'", ids[k]);
                    return Err(
                        ErrorInfo::new(ErrorCode::UnknownNode, m).with_path(format!("/nodes/{k}"))
                    );
                }
                Some(scene.only(ids))
            }
        };
        let scene = picked.as_ref().unwrap_or(scene);
        let gamed = match &req.game {
            None => None,
            Some(g) => {
                let (made, told) = engine3d_scene::game::ready(scene, &g.files())?;
                result.warnings.extend(told);
                Some(made)
            }
        };
        let scene = gamed.as_ref().unwrap_or(scene);
        let page = req.format == p::ExportFormat::Html;
        if req.baked_light.as_ref().is_some_and(|b| b.how().is_some()) {
            let m = match req.format {
                p::ExportFormat::Glb | p::ExportFormat::Html if req.game.is_none() => None,
                p::ExportFormat::Glb | p::ExportFormat::Html => Some(
                    "baked_light does not go with `game`: the lighter copies would be lit apart",
                ),
                _ => Some("baked_light goes with glb and html"),
            };
            if let Some(m) = m {
                return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/baked_light"));
            }
        }
        if req.format != p::ExportFormat::Glb && !page {
            return self.export_other(scene, req, result);
        }
        if page && req.sidecar {
            let m = "the sidecar goes with glb; other formats have none";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/sidecar"));
        }
        let looks = if page {
            Some(web::page(
                scene,
                req.page.as_ref(),
                stem(req.path.as_deref()),
            )?)
        } else {
            None
        };
        // Last, as it takes the longest.
        let lit = match req.baked_light.as_ref().and_then(|b| b.how()) {
            None => None,
            Some(how) => Some(self.lit(scene, req, &how, result)?),
        };
        let scene = lit.as_ref().map_or(scene, |l| &l.0);
        let clips = clips(scene, req)?;
        let out = engine3d_formats::export_glb(
            scene,
            engine3d_formats::GlbOptions {
                animation: req.animation.unwrap_or(true),
                clips,
            },
        )?;
        let mut warnings = out.warnings;
        if let Some(looks) = looks {
            let looks = match &lit {
                Some((_, found)) => web::lit(looks, found),
                None => looks,
            };
            let bytes = engine3d_formats::web::page(&out.bytes, &looks)
                .map_err(|m| ErrorInfo::new(ErrorCode::Internal, m))?;
            web::weigh(&mut warnings, bytes.len());
            result.warnings.extend(warnings);
            let art = self.store(bytes, "text/html", req.path.as_deref(), req.inline)?;
            result.artifacts.push(art);
            return Ok(());
        }
        result.warnings.extend(warnings);
        for (id, c) in &scene.cameras {
            if c.shifted() != [0.0; 2] {
                result.warnings.push(format!(
                    "camera '{id}' has a shifted lens, which glTF has no word for: engine3d and its web pages read it back, other programs show the picture unshifted (blend, fbx and usdz keep it)"
                ));
            }
        }
        let art = self.store(
            out.bytes,
            "model/gltf-binary",
            req.path.as_deref(),
            req.inline,
        )?;
        result.artifacts.push(art);
        if req.sidecar {
            let mut side = out.sidecar;
            side["scene_hash"] = Value::String(scene.state_hash());
            let path = req.path.as_deref().map(|p| {
                let stem = p.strip_suffix(".glb").unwrap_or(p);
                format!("{stem}.sidecar.json")
            });
            let bytes = serde_json::to_vec_pretty(&side).unwrap_or_default();
            let art = self.store(bytes, "application/json", path.as_deref(), req.inline)?;
            result.artifacts.push(art);
        }
        Ok(())
    }

    /// The layout of one mesh, as a drawing.
    fn export_layout(
        &self,
        scene: &Scene,
        req: &p::ExportRequest,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        let bad = |field: &str, m: &str| {
            Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/{field}")))
        };
        let other = [
            (req.frame.is_some(), "frame"),
            (req.nodes.is_some(), "nodes"),
            (req.solid, "solid"),
            (req.detail.is_some(), "detail"),
            (req.sidecar, "sidecar"),
            (!req.clips.is_empty(), "clips"),
            (req.animation == Some(true), "animation"),
        ];
        if let Some((_, name)) = other.iter().find(|o| o.0) {
            return bad(
                name,
                "svg draws how the textures of one mesh lie: mesh, size_mm",
            );
        }
        let Some(mesh) = &req.mesh else {
            return bad("mesh", "svg needs the mesh to draw");
        };
        let out = engine3d_formats::layout::svg(scene, mesh, req.size_mm)?;
        let art = self.store(
            out.into_bytes(),
            "image/svg+xml",
            req.path.as_deref(),
            req.inline,
        )?;
        result.artifacts.push(art);
        Ok(())
    }

    /// One moment as plain shapes.
    fn export_still(
        &self,
        scene: &Scene,
        req: &p::ExportRequest,
        kind: engine3d_formats::still::Kind,
        mime: &str,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        for (set, name) in [
            (!req.clips.is_empty(), "clips"),
            (req.sidecar, "sidecar"),
            (req.animation == Some(true), "animation"),
            (req.mesh.is_some(), "mesh"),
        ] {
            if set {
                let m = format!("this format holds one moment, and no {name}");
                return Err(
                    ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/{name}"))
                );
            }
        }
        let options = engine3d_formats::still::Options {
            frame: req.frame,
            nodes: req.nodes.clone(),
            size_mm: req.size_mm,
            solid: req.solid,
            detail: req.detail,
            drawing: req.drawing.clone().unwrap_or_default(),
            printer: req.printer.clone(),
        };
        let (out, shape) =
            engine3d_formats::still::export(scene, kind, &options, stem(req.path.as_deref()))?;
        result.shape = Some(shape);
        self.store_files(out, mime, req, result)
    }

    /// FBX and USD.
    fn export_other(
        &self,
        scene: &Scene,
        req: &p::ExportRequest,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        no_clips(req)?;
        if req.sidecar {
            let m = "the sidecar goes with glb; other formats have none";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/sidecar"));
        }
        let animation = req.animation.unwrap_or(true);
        let path = req.path.as_deref();
        let stem = stem(path);
        let (out, mime) = match req.format {
            p::ExportFormat::Fbx => (
                engine3d_formats::fbx::export(scene, animation)?,
                "application/octet-stream",
            ),
            p::ExportFormat::Blend => (
                engine3d_formats::blend::export(scene, animation)?,
                "application/x-blender",
            ),
            p::ExportFormat::Usda => (
                engine3d_formats::usd::export(scene, animation, false, stem)?,
                "model/vnd.usda",
            ),
            _ => (
                engine3d_formats::usd::export(scene, animation, true, stem)?,
                "model/vnd.usdz+zip",
            ),
        };
        self.store_files(out, mime, req, result)
    }

    /// A file and what lies beside it.
    fn store_files(
        &self,
        out: engine3d_formats::Files,
        mime: &str,
        req: &p::ExportRequest,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        let path = req.path.as_deref();
        result.warnings.extend(out.warnings);
        let art = self.store(out.bytes, mime, path, req.inline)?;
        result.artifacts.push(art);
        // Pictures go where the file looks for them.
        let folder = path.and_then(|p| p.rfind(['/', '\\']).map(|i| &p[..=i]));
        for (name, bytes) in out.beside {
            let to = path.map(|_| format!("{}{name}", folder.unwrap_or("")));
            let mime = match name.rsplit('.').next() {
                Some("mtl") => "model/mtl",
                Some("jpg") => "image/jpeg",
                _ => "image/png",
            };
            let art = self.store(bytes, mime, to.as_deref(), req.inline)?;
            result.artifacts.push(art);
        }
        Ok(())
    }

    fn render(
        &self,
        scene: &Scene,
        req: &p::RenderRequest,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        let filled;
        let req = match &scene.render {
            Some(settings) => {
                filled = settings.fill(req);
                &filled
            }
            None => req,
        };
        let size = req.size.unwrap_or(usual_size(req));
        let other = req.frames.is_some() || req.passes.is_some();
        // What both eyes' pictures make together.
        let whole = req
            .stereo
            .as_ref()
            .map(|s| s.look().mode.unwrap_or_default());
        let size = whole.map_or(size, |mode| stereo::size(mode, size));
        let (moving, clip) = self.clip_frames([&req.gif, &req.apng, &req.video], other, size)?;
        let frames = moving.or(req.frames.clone()).unwrap_or_else(|| vec![0]);
        let out = self.pictures(scene, req, &frames, &[], &mut Default::default(), result)?;
        result.render = Some(out.stats);
        result.warnings.extend(out.warnings);
        if let Some(clip) = clip {
            let mut names: Vec<String> = out.images.iter().map(|i| i.camera.clone()).collect();
            names.dedup();
            for camera in &names {
                let shots = out.images.iter().filter(|i| i.camera == *camera);
                let shots: Vec<&[u8]> = shots.map(|i| &i.png[..]).collect();
                // Shadows on nothing are half see-through, which a GIF can only dot.
                let dots = req.ground.unwrap_or(false);
                let (bytes, mime, ending) = clip.make(scene, &shots, size, dots)?;
                let path = req
                    .path
                    .as_ref()
                    .map(|prefix| format!("{prefix}_{camera}.{ending}"));
                let mut art = self.store(bytes, mime, path.as_deref(), req.inline)?;
                art.camera = Some(camera.clone());
                result.artifacts.push(art);
            }
            return Ok(());
        }
        for img in out.images {
            let path = req.path.as_ref().map(|prefix| {
                let what = match img.pass.as_str() {
                    "exr" => ".exr".to_owned(),
                    pass => format!("_{pass}.png"),
                };
                format!("{prefix}_{}_f{:04}{what}", img.camera, img.frame)
            });
            let mime = match img.pass.as_str() {
                "exr" => "image/x-exr",
                _ => "image/png",
            };
            let mut art = self.store(img.png, mime, path.as_deref(), req.inline)?;
            art.camera = Some(img.camera);
            art.frame = Some(img.frame);
            art.pass = Some(img.pass);
            art.objects = img.objects;
            result.artifacts.push(art);
        }
        Ok(())
    }

    /// The frames of a moving picture, given as one of `gif`, `apng` and `video`, and which.
    fn clip_frames(
        &self,
        ranges: [&Option<p::GifRange>; 3],
        other: bool,
        size: [u32; 2],
    ) -> Result<(Option<Vec<i64>>, Option<Clip>), ErrorInfo> {
        // (field, step, most pictures)
        let most = self.config.max_images_per_request;
        let kinds = [
            ("gif", 3, most),
            ("apng", 3, most),
            ("video", 1, most.max(MAX_VIDEO_FRAMES)),
        ];
        let mut clips = kinds
            .iter()
            .zip(ranges)
            .filter_map(|((name, step, most), r)| Some((*name, r.as_ref()?, *step, *most)));
        let Some((name, g, step, most)) = clips.next() else {
            return Ok((None, None));
        };
        if let Some((two, ..)) = clips.next() {
            let m = format!("a render makes {name} or {two}; add a second output for the other");
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/{two}")));
        }
        let step = i64::from(g.step.unwrap_or(step));
        let bad = |field: &str, m: String| {
            ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/{name}{field}"))
        };
        if other {
            let m = format!(
                "{name} replaces frames, and shows colours only: leave frames and passes out"
            );
            return Err(bad("", m));
        }
        if name == "video" && size.iter().any(|n| *n < 16) {
            let m = "a video is at least 16 pixels wide and high";
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/size"));
        }
        if step == 0 {
            return Err(bad("/step", "step must be at least 1".into()));
        }
        let last = g.to.checked_sub(g.from).filter(|n| *n >= 0);
        let n = last.map(|n| n / step + 1);
        let most = most as i64;
        let Some(n) = n.filter(|n| *n <= most) else {
            let m = format!(
                "from {} to {} in steps of {step} is not 1..{most} frames",
                g.from, g.to
            );
            return Err(bad("", m));
        };
        let frames = (0..n).map(|i| g.from + i * step).collect();
        Ok((Some(frames), Some(Clip { name, step })))
    }

    /// Render `req` at `frames`, or at `times` close to them. `req` has the scene's settings
    /// filled in.
    fn pictures(
        &self,
        scene: &Scene,
        req: &p::RenderRequest,
        frames: &[i64],
        times: &[f64],
        last: &mut meter::Last,
        result: &mut OutputResult,
    ) -> Result<RenderOutput, ErrorInfo> {
        let time = |j: usize| times.get(j).copied().unwrap_or(frames[j] as f64);
        let mut cameras: Vec<String> = req.cameras.clone().unwrap_or_default();
        if let Some(c) = &req.camera {
            cameras.insert(0, c.clone());
        }
        if let (true, 1, Some(only)) = (
            cameras.is_empty(),
            scene.cameras.len(),
            scene.cameras.keys().next(),
        ) {
            cameras.push(only.clone());
        }
        let mut seen = None;
        if cameras.is_empty() && scene.cameras.is_empty() {
            let (name, with) = onlooker(scene, req.size.unwrap_or(usual_size(req)))?;
            cameras.push(name);
            seen = Some(with);
        }
        let scene = seen.as_ref().unwrap_or(scene);
        if cameras.is_empty() {
            return Err(ErrorInfo::new(
                ErrorCode::InvalidValue,
                "render needs `camera` or `cameras`",
            )
            .with_path("/camera")
            .with_hint("Name one here, or set a default with render.settings."));
        }
        for (i, c) in cameras.iter().enumerate() {
            if !scene.cameras.contains_key(c) {
                let mut e =
                    ErrorInfo::new(ErrorCode::UnknownCamera, format!("no camera named '{c}'"))
                        .with_path(match (&req.camera, i) {
                            (Some(_), 0) => "/camera".to_owned(),
                            (Some(_), i) => format!("/cameras/{}", i - 1),
                            (None, i) => format!("/cameras/{i}"),
                        })
                        .with_id(c)
                        .with_hint("Create it with camera.look_at first; cameras in a file come in with scene.import lights_and_cameras: true.");
                e.candidates = engine3d_scene::ops::suggest(c, scene.ids_of(Kind::Camera));
                return Err(e);
            }
        }
        let at: Vec<f64> = (0..frames.len()).map(time).collect();
        let left = opened::without_cut_away(scene, &cameras, &at);
        let scene = left.as_ref().unwrap_or(scene);
        let size = req.size.unwrap_or(usual_size(req));
        let max = self.config.max_render_size;
        if size[0] == 0 || size[1] == 0 || size[0] > max || size[1] > max {
            return Err(ErrorInfo::new(
                ErrorCode::InvalidValue,
                format!("size must be 1..{max} per side"),
            )
            .with_path("/size"));
        }
        let passes = req
            .passes
            .clone()
            .unwrap_or_else(|| vec!["color".to_owned()]);
        for (i, pass) in passes.iter().enumerate() {
            let known = [
                "color",
                "object_id",
                "depth",
                "base_color",
                "normal",
                "surface",
                "exr",
            ];
            if !known.contains(&pass.as_str()) {
                return Err(ErrorInfo::new(
                    ErrorCode::InvalidValue,
                    format!("unknown pass '{pass}'"),
                )
                .with_path(format!("/passes/{i}"))
                .with_hint(
                    "Passes are color, object_id, depth, base_color, normal, surface and exr.",
                ));
            }
        }
        if let Some(i) = passes.iter().position(|p| p == "exr") {
            let (wrong, hint) = if req.quality.as_deref() != Some("final") {
                (
                    "needs \"quality\": \"final\"",
                    "It holds light as it was traced, which only \"final\" does.",
                )
            } else if req.drawn.is_some() {
                (
                    "does not go with `drawn`",
                    "Ask for the drawn picture on its own.",
                )
            } else if req.panorama {
                (
                    "does not go with `panorama`",
                    "Ask for the panorama on its own.",
                )
            } else {
                ("", "")
            };
            if !wrong.is_empty() {
                let m = format!("the pass 'exr' {wrong}");
                return Err(ErrorInfo::new(ErrorCode::InvalidValue, m)
                    .with_path(format!("/passes/{i}"))
                    .with_hint(hint));
            }
            let left: Vec<&str> = [
                ("glow", req.glow == Some(true)),
                ("glare", req.glare.is_some()),
                ("grade", req.grade.is_some()),
                ("labels", req.labels.is_some()),
                ("motion_blur", req.motion_blur.is_some_and(|m| m > 0.0)),
            ]
            .iter()
            .filter_map(|(name, is)| is.then_some(*name))
            .collect();
            if !left.is_empty() {
                result.warnings.push(format!(
                    "the .exr file has the light without {}, which {} added to the finished picture",
                    left.join(", "),
                    if left.len() == 1 { "is" } else { "are" }
                ));
            }
        }
        let usual = if req.clouds.is_some() {
            "sky"
        } else {
            "studio"
        };
        let preset = req.preset.clone().unwrap_or_else(|| usual.to_owned());
        req.check_look()?;
        if let Some(node) = req.focus.as_ref().and_then(|f| f.node.as_ref()) {
            if !scene.nodes.contains_key(node) {
                let m = format!("no node named '{node}'");
                return Err(ErrorInfo::new(ErrorCode::UnknownNode, m)
                    .with_path("/focus/node")
                    .with_id(node));
            }
        }
        let whole = req.quality.as_deref() == Some("final");
        let high_quality = whole || req.quality.as_deref() == Some("high");
        let tonemap = match req.tonemap.as_deref() {
            Some("neutral") => Tonemap::Neutral,
            Some("agx") => Tonemap::Agx,
            Some("standard") => Tonemap::Standard,
            _ => Tonemap::Aces,
        };
        // Checked before solving, so an oversized request is refused without solving
        // every frame first.
        let count = cameras.len() * frames.len() * passes.len();
        if count == 0 || count > self.config.max_images_per_request {
            return Err(ErrorInfo::new(
                ErrorCode::InvalidValue,
                format!(
                    "a render may produce 1..{} images, this one asks for {count}",
                    self.config.max_images_per_request
                ),
            ));
        }
        if req.panorama {
            return self.all_around(scene, req, &cameras, frames, times, size, result);
        }
        if let Some(s) = &req.stereo {
            return self.both_eyes(scene, req, s.look(), &cameras, frames, times, size, result);
        }
        // Every frame must solve before anything is rendered, so a failed frame leaves
        // no partial set of images. Constrained cameras and spot lights are kept per frame.
        let aims = engine3d_scene::constrain::has_views(scene);
        let mut views = Vec::new();
        let mut short: Vec<(String, i64, usize)> = Vec::new();
        if aims || !scene.constraints.is_empty() {
            for (j, &f) in frames.iter().enumerate() {
                let at = |mut e: ErrorInfo| {
                    e.path = Some(if req.frames.is_some() {
                        format!("/frames/{j}")
                    } else {
                        String::new()
                    });
                    e.frame = Some(time(j));
                    e
                };
                let pose = engine3d_scene::Pose::try_evaluate_nodes(scene, Some(time(j)), &[])
                    .map_err(at)?;
                for line in engine3d_scene::constrain::out_of_reach(scene, &pose) {
                    let same = |l: &str| l.split(" stops").next().map(str::to_owned);
                    match short.iter_mut().find(|s| same(&s.0) == same(&line)) {
                        Some(s) => s.2 += 1,
                        None => short.push((line, f, 1)),
                    }
                }
                if aims {
                    views.push(
                        engine3d_scene::constrain::solve_views(scene, &pose)
                            .map_err(|e| at(e.info))?,
                    );
                }
            }
        }
        for (line, first, n) in short {
            let more = if n > 1 {
                format!(" and {} more", n - 1)
            } else {
                String::new()
            };
            result
                .warnings
                .push(format!("{line} (frame {first}{more})"));
        }
        // A framed camera fits its subject at the constraint's aspect; a narrower image cuts
        // the sides off.
        let image_aspect = size[0] as f64 / size[1] as f64;
        for c in scene.constraints.values() {
            if let engine3d_scene::model::Rule::Frame { aspect, .. } = c.rule {
                if !c.on_node() && cameras.contains(&c.node) && image_aspect < aspect - 1e-6 {
                    result.warnings.push(format!(
                        "CONSTRAINT_ASPECT: camera '{}' is framed for aspect {aspect} but the image is {}x{} (aspect {image_aspect:.4}), so the subject may be cut off at the sides. Render at a wider size or resend the frame constraint with \"aspect\": {image_aspect:.4}.",
                        c.node, size[0], size[1]
                    ));
                }
            }
        }
        if req.quality.as_deref() == Some("draft") {
            let mut out = draft::pictures(scene, req, &cameras, frames, times, &views, size)?;
            if let Some(l) = &req.labels {
                let times: Vec<f64> = (0..frames.len()).map(time).collect();
                Self::label(scene, l, &times, &mut out, result)?;
            }
            return Ok(out);
        }
        let Some(renderer) = &self.renderer else {
            return Err(ErrorInfo::new(ErrorCode::GpuUnavailable, "this runtime has no renderer")
                .with_hint("Ask for \"quality\": \"draft\", which needs no graphics driver, or start the process with rendering enabled (the CLI enables it unless --no-gpu is given)."));
        };
        let hdri = match &req.hdri {
            None => None,
            Some(h) if h.color.is_some() => Some((h.clone(), Arc::new(Vec::new()))),
            Some(h) => {
                let at = |e: ErrorInfo| e.with_path("/hdri/path");
                let Some(root) = &self.config.asset_root else {
                    return Err(at(ErrorInfo::new(
                        ErrorCode::InvalidValue,
                        "no asset root is configured, so the photo cannot be read",
                    )));
                };
                Some((
                    h.clone(),
                    Arc::new(RootLoader(root).load(&h.path).map_err(at)?),
                ))
            }
        };
        let drawn = req.drawn.as_ref().map(|d| {
            let l = d.look();
            let style = match l.style.as_deref() {
                Some("ink") => DrawnStyle::Ink,
                Some("pencil") => DrawnStyle::Pencil,
                _ => DrawnStyle::Cartoon,
            };
            let grey = if style == DrawnStyle::Pencil {
                0.045
            } else {
                0.006
            };
            Drawn {
                style,
                lines: l.lines.unwrap_or((size[1] as f64 / 320.0).clamp(1.0, 32.0)),
                line_color: l.line_color.unwrap_or([grey; 3]),
                bands: l.bands.unwrap_or(3),
            }
        });
        // Traced light darkens corners and contacts by itself.
        let bounce = whole || req.bounce.unwrap_or(high_quality);
        // Layers and films say themselves how far they are.
        let tell = self.config.progress;
        let alone = tell.filter(|_| times.is_empty() && frames.len() == 1);
        let tell = tell.filter(|_| times.is_empty() && frames.len() > 1);
        // Something to see through is made of two pictures.
        let all = frames.len() * (1 + usize::from(req.transparent));
        let mut job = RenderJob {
            progress: tell.map(|t| Arc::new(progress::Teller::new(t, "render", all))),
            tell: alone,
            exposed: req.exposure_ev100.as_ref().and(frames.first().copied()),
            cameras,
            frames: frames.to_vec(),
            times: times.to_vec(),
            moved: vec![],
            size,
            preset,
            hdri,
            passes,
            clouds: req.clouds.map(|c| {
                let l = c.look();
                let kind = l.kind.unwrap_or_default();
                let high = match kind {
                    CloudKind::Heaps => 1400.0,
                    CloudKind::Wisps => 8000.0,
                };
                Clouds {
                    kind,
                    cover: l.cover.unwrap_or(0.4),
                    height: l.height.unwrap_or(high),
                    seed: l.seed.unwrap_or(1),
                    shadows: l.shadows.unwrap_or(false),
                    wind: l.wind.unwrap_or([0.0; 2]),
                    shift: [0.0; 2],
                }
            }),
            haze: req.haze.map(|h| h.look()),
            exposure_ev100: (req.exposure_ev100.as_ref()).map(|e| e.at(time(0))),
            only_exposure: false,
            brightest: None,
            high_quality,
            samples: whole.then(|| req.samples.unwrap_or(64)),
            tonemap,
            background: req.background,
            transparent: req.transparent,
            ground: req.ground.unwrap_or(false),
            ground_color: req.ground_color,
            ao: req.ao.unwrap_or(high_quality && !bounce && drawn.is_none()),
            reflections: req.reflections.unwrap_or(high_quality),
            bounce,
            glow: req.glow.unwrap_or(high_quality),
            glare: req.glare.as_ref().and_then(glare_of),
            focus: req.focus.clone(),
            motion_blur: req.motion_blur.unwrap_or(0.0),
            drawn,
            grade: req.grade.as_ref().and_then(grade_of),
            past: None,
            baked: None,
        };
        let apart = |j: usize| (job.time(j) - job.time(j - 1)).abs();
        if last.clip || frames.len() > 1 && (1..frames.len()).all(|j| apart(j) <= 4.0) {
            job.past = Some(last.past.clone());
        }
        job.clouds = job.clouds.map(|c| c.at(job.time(0)));
        let drifts = job.clouds.is_some_and(|c| c.wind != [0.0; 2]) && job.frames.len() > 1;
        if drifts {
            views.resize_with(job.frames.len(), Default::default);
        }
        let evs = {
            let seen = |j: usize| match views.get(j) {
                Some(v) => v.apply(scene),
                None => scene.clone(),
            };
            let eye = |j: usize| -> Option<[glam::DVec3; 2]> {
                let name = &job.cameras[0];
                let moved = views.get(j).and_then(|v| v.cameras.get(name));
                let c = moved.or(scene.cameras.get(name).map(|c| &**c))?;
                c.ortho_height
                    .is_none()
                    .then(|| [c.eye, c.target].map(glam::DVec3::from_array))
            };
            let eyes: Option<Vec<_>> = (0..frames.len()).map(eye).collect();
            match eyes {
                Some(e) => meter::read(renderer.as_ref(), &seen, &job, &e, last)?,
                None => None,
            }
        };
        let keyed = match &req.exposure_ev100 {
            Some(e @ p::Exposure::Keys(_)) => {
                Some((0..frames.len()).map(|j| e.at(time(j))).collect::<Vec<_>>())
            }
            _ => None,
        };
        if let Some(meter::Read { evs, day }) = &evs {
            if job.cameras.len() > 1 && !stereo::together(&job.cameras) {
                return self.one_by_one(scene, req, &job.cameras, frames, times, result);
            }
            // Behind walls all light but the sun's own patches is bounced light.
            if *day {
                job.bounce = req.bounce.unwrap_or(true);
                job.ao &= !job.bounce;
            }
            job.exposure_ev100 = Some(evs[0]);
        }
        job.baked = last.baked.clone();
        if job.baked.is_some() {
            job.tell = self.config.progress;
        }
        let evs = keyed.or(evs.map(|e| e.evs));
        let steady = evs.as_ref().is_none_or(|e| e.iter().all(|v| *v == e[0]));
        if !steady && views.is_empty() {
            views.resize_with(frames.len(), Default::default);
        }
        let mut out = if steady && views.iter().all(|v| v.lights.is_empty()) && !drifts {
            let moved = views.into_iter().map(|v| v.cameras).collect();
            renderer.render(scene, &RenderJob { moved, ..job })?
        } else {
            // One render per frame, each with its frame's cameras and lights.
            let changes = !scene.changers(engine3d_scene::Kind::Light).is_empty();
            let brightest = changes.then(|| Arc::new(scene.brightest(None)));
            let mut all: Option<RenderOutput> = None;
            // Each image's place in the frame list, so a repeated frame keeps its slot.
            let mut slot: Vec<usize> = Vec::new();
            for (j, (&f, v)) in job.frames.iter().zip(&views).enumerate() {
                let one = RenderJob {
                    frames: vec![f],
                    times: vec![job.time(j)],
                    clouds: job.clouds.map(|c| c.at(job.time(j))),
                    exposure_ev100: evs.as_ref().map_or(job.exposure_ev100, |e| Some(e[j])),
                    brightest: brightest.clone().map(|b| {
                        let ticks = Scene::frame_to_ticks(job.time(j));
                        [b, Arc::new(scene.brightest(Some(ticks)))]
                    }),
                    ..job.clone()
                };
                let out = renderer.render(&v.apply(scene), &one)?;
                slot.extend(std::iter::repeat_n(j, out.images.len()));
                all = Some(match all {
                    None => out,
                    Some(mut a) => {
                        merge_stats(&mut a.stats, &out.stats);
                        a.images.extend(out.images);
                        for w in out.warnings {
                            if !a.warnings.contains(&w) {
                                a.warnings.push(w);
                            }
                        }
                        a
                    }
                });
            }
            let mut all = all.expect("at least one frame");
            // Back to camera x frame x pass order (the sort is stable, so passes keep theirs).
            let rank = |c: &str| job.cameras.iter().position(|x| x == c);
            let mut tagged: Vec<_> = slot.into_iter().zip(all.images).collect();
            tagged.sort_by_key(|(j, i)| (rank(&i.camera), *j));
            all.images = tagged.into_iter().map(|(_, i)| i).collect();
            all
        };
        out.stats.ms += std::mem::take(&mut last.ms);
        if let Some(l) = &req.labels {
            let times: Vec<f64> = (0..frames.len()).map(time).collect();
            Self::label(scene, l, &times, &mut out, result)?;
        }
        Ok(out)
    }

    /// Cameras of which each needs its own exposure.
    #[allow(clippy::too_many_arguments)]
    fn one_by_one(
        &self,
        scene: &Scene,
        req: &p::RenderRequest,
        cameras: &[String],
        frames: &[i64],
        times: &[f64],
        result: &mut OutputResult,
    ) -> Result<RenderOutput, ErrorInfo> {
        let mut all: Option<RenderOutput> = None;
        for c in cameras {
            let one = p::RenderRequest {
                camera: Some(c.clone()),
                cameras: None,
                ..req.clone()
            };
            let out = self.pictures(scene, &one, frames, times, &mut Default::default(), result)?;
            all = Some(match all {
                None => out,
                Some(mut a) => {
                    merge_stats(&mut a.stats, &out.stats);
                    a.images.extend(out.images);
                    a.warnings.extend(out.warnings);
                    a
                }
            });
        }
        Ok(all.unwrap_or_default())
    }

    /// Write `labels` on the colour pictures of `out`, those of each camera in the order of `times`.
    fn label(
        scene: &Scene,
        labels: &p::Labels,
        times: &[f64],
        out: &mut RenderOutput,
        result: &mut OutputResult,
    ) -> Result<(), ErrorInfo> {
        let internal = |m: String| ErrorInfo::new(ErrorCode::Internal, m);
        let mut plan: Option<(String, labels::Plan)> = None;
        let mut nth = 0;
        for i in out.images.iter_mut().filter(|i| i.pass == "color") {
            if plan.as_ref().is_none_or(|p| p.0 != i.camera) {
                let size = moving::size(&i.png).map_err(internal)?;
                let notes = &mut result.warnings;
                let new = labels::Plan::new(scene, labels, &i.camera, times, size, notes)?;
                plan = Some((i.camera.clone(), new));
                nth = 0;
            }
            if let (Some((_, plan)), Some(t)) = (&plan, times.get(nth)) {
                let mut pixels = moving::pixels(&i.png).map_err(internal)?;
                plan.write(scene, &i.camera, *t, &mut pixels)?;
                i.png = moving::still(&pixels, plan.size()).map_err(internal)?;
            }
            nth += 1;
        }
        Ok(())
    }

    /// `pictures` of everything around `cameras`.
    #[allow(clippy::too_many_arguments)]
    fn all_around(
        &self,
        scene: &Scene,
        req: &p::RenderRequest,
        cameras: &[String],
        frames: &[i64],
        times: &[f64],
        size: [u32; 2],
        result: &mut OutputResult,
    ) -> Result<RenderOutput, ErrorInfo> {
        let n = around::side_size(size[0]);
        let names = around::SIDES.map(str::to_owned);
        let mut six = p::RenderRequest {
            panorama: false,
            camera: None,
            cameras: Some(names.to_vec()),
            size: Some([n, n]),
            ..req.clone()
        };
        if let Some(mut l) = req.grade.as_ref().and_then(|g| g.look()) {
            // These belong to the edges of a picture.
            (l.vignette, l.fringe) = (Some(0.0), Some(0.0));
            six.grade = Some(p::Grade::With(Box::new(l)));
        }
        let mut out = RenderOutput::default();
        for camera in cameras {
            for (j, frame) in frames.iter().enumerate() {
                let time = times.get(j).copied().unwrap_or(*frame as f64);
                let pose = engine3d_scene::Pose::try_evaluate_nodes(scene, Some(time), &[])?;
                let views = engine3d_scene::constrain::solve_views(scene, &pose);
                let views = views.map_err(|e| e.info)?;
                let cam = views.cameras.get(camera.as_str());
                let cam = cam.unwrap_or(&scene.cameras[camera.as_str()]);
                let mut with = scene.clone();
                for (name, side) in names.iter().zip(around::sides(cam)) {
                    with.cameras.insert(name.clone(), Arc::new(side));
                }
                let mut notes = OutputResult {
                    warnings: vec![],
                    ..result.clone()
                };
                let one = self.pictures(
                    &with,
                    &six,
                    &[*frame],
                    &[time],
                    &mut Default::default(),
                    &mut notes,
                )?;
                for w in notes.warnings {
                    if !result.warnings.contains(&w) {
                        result.warnings.push(w);
                    }
                }
                for w in one.warnings {
                    if !out.warnings.contains(&w) {
                        out.warnings.push(w);
                    }
                }
                let sides: Vec<&[u8]> = one.images.iter().map(|i| &i.png[..]).collect();
                let png = around::join(cam, &sides, n, size)
                    .map_err(|m| ErrorInfo::new(ErrorCode::Internal, m))?;
                let made = out.images.len();
                if made == 0 {
                    out.stats = one.stats;
                } else {
                    merge_stats(&mut out.stats, &one.stats);
                }
                out.images.push(RenderedImage {
                    camera: camera.clone(),
                    frame: *frame,
                    pass: "color".to_owned(),
                    png,
                    objects: vec![],
                });
                out.stats.images = made + 1;
            }
        }
        Ok(out)
    }

    /// `pictures` for two eyes.
    #[allow(clippy::too_many_arguments)]
    fn both_eyes(
        &self,
        scene: &Scene,
        req: &p::RenderRequest,
        how: p::StereoLook,
        cameras: &[String],
        frames: &[i64],
        times: &[f64],
        size: [u32; 2],
        result: &mut OutputResult,
    ) -> Result<RenderOutput, ErrorInfo> {
        let names = stereo::EYES.map(str::to_owned);
        let two = p::RenderRequest {
            stereo: None,
            camera: None,
            cameras: Some(names.to_vec()),
            size: Some(size),
            ..req.clone()
        };
        let mode = how.mode.unwrap_or_default();
        let mut out = RenderOutput::default();
        for camera in cameras {
            if scene.cameras[camera.as_str()].ortho_height.is_some() {
                let m = format!("camera '{camera}' has no perspective, so both eyes see the same");
                return Err(ErrorInfo::new(ErrorCode::InvalidValue, m).with_path("/stereo"));
            }
            let mut last = meter::Last {
                clip: frames.len() > 1,
                ..Default::default()
            };
            // The same for a whole clip: depth that changes by itself tires the eyes.
            let mut first: Option<[f64; 2]> = None;
            for (j, frame) in frames.iter().enumerate() {
                let time = times.get(j).copied().unwrap_or(*frame as f64);
                let pose = engine3d_scene::Pose::try_evaluate_nodes(scene, Some(time), &[])?;
                let views = engine3d_scene::constrain::solve_views(scene, &pose);
                let views = views.map_err(|e| e.info)?;
                let cam = views.cameras.get(camera.as_str());
                let cam = cam.unwrap_or(&scene.cameras[camera.as_str()]);
                let [apart, distance] = *first.get_or_insert_with(|| {
                    let way =
                        glam::DVec3::from_array(cam.target) - glam::DVec3::from_array(cam.eye);
                    let far = how.distance.unwrap_or(way.dot(cam.ahead()).max(1e-6));
                    [how.eyes.unwrap_or(far / 30.0), far]
                });
                let mut with = scene.clone();
                for (name, eye) in names.iter().zip(stereo::eyes(cam, apart, distance)) {
                    with.cameras.insert(name.clone(), Arc::new(eye));
                }
                let mut notes = OutputResult {
                    warnings: vec![],
                    ..result.clone()
                };
                let one = self.pictures(&with, &two, &[*frame], &[time], &mut last, &mut notes)?;
                for w in notes.warnings {
                    if !result.warnings.contains(&w) {
                        result.warnings.push(w);
                    }
                }
                for w in one.warnings {
                    if !out.warnings.contains(&w) {
                        out.warnings.push(w);
                    }
                }
                let internal = |m: String| ErrorInfo::new(ErrorCode::Internal, m);
                let [left, right] = &one.images[..] else {
                    return Err(internal("not two pictures for two eyes".to_owned()));
                };
                let all = stereo::join(mode, [&left.png, &right.png], size);
                let png = moving::still(&all.map_err(internal)?, stereo::size(mode, size));
                let made = out.images.len();
                if made == 0 {
                    out.stats = one.stats;
                } else {
                    merge_stats(&mut out.stats, &one.stats);
                }
                out.images.push(RenderedImage {
                    camera: camera.clone(),
                    frame: *frame,
                    pass: "color".to_owned(),
                    png: png.map_err(internal)?,
                    objects: vec![],
                });
                out.stats.images = made + 1;
            }
        }
        Ok(out)
    }

    /// Keep bytes in the artifact store and optionally write them under the output root.
    fn store(
        &self,
        bytes: Vec<u8>,
        mime: &str,
        path: Option<&str>,
        inline: bool,
    ) -> Result<ArtifactRef, ErrorInfo> {
        let written = match path {
            Some(rel) => {
                let full = self.resolve_output(rel)?;
                if let Some(dir) = full.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| ErrorInfo::new(ErrorCode::Io, e.to_string()))?;
                }
                std::fs::write(&full, &bytes).map_err(|e| {
                    ErrorInfo::new(ErrorCode::Io, format!("{}: {e}", full.display()))
                })?;
                Some(full.display().to_string())
            }
            None => None,
        };
        let data_base64 = inline.then(|| base64::engine::general_purpose::STANDARD.encode(&bytes));
        let len = bytes.len();
        let id = lock(&self.artifacts).insert(bytes, mime);
        Ok(ArtifactRef {
            id,
            mime: mime.to_owned(),
            bytes: len,
            path: written,
            data_base64,
            camera: None,
            frame: None,
            pass: None,
            objects: vec![],
        })
    }

    /// Resolve a relative output path, refusing anything that escapes the output root.
    pub fn resolve_output(&self, rel: &str) -> Result<PathBuf, ErrorInfo> {
        let Some(root) = &self.config.output_root else {
            return Err(ErrorInfo::new(ErrorCode::PathNotAllowed, "file output is disabled (no output root configured)")
                .with_hint("Omit `path` to keep the artifact in memory, or start the process with --out <dir>."));
        };
        resolve_under(root, rel)
    }

    /// Rebuild a session from a replay log produced by [`Session::log_jsonl`].
    /// Returns the replayed session's final scene hash and the hash recorded in the log header.
    pub fn replay(&self, log: &str) -> Result<(String, String), ErrorInfo> {
        let mut lines = log.lines().filter(|l| !l.trim().is_empty());
        let header: Value = lines
            .next()
            .and_then(|l| serde_json::from_str(l).ok())
            .ok_or_else(|| ErrorInfo::new(ErrorCode::InvalidRequest, "replay log has no header"))?;
        let recorded = header["scene_hash"].as_str().unwrap_or_default().to_owned();
        let scene = header["scene"].as_str().unwrap_or("default").to_owned();
        for (i, line) in lines.enumerate() {
            let resp = self.apply_json(line);
            if !resp.ok {
                let mut e = resp
                    .error
                    .unwrap_or_else(|| ErrorInfo::new(ErrorCode::Internal, "replay failed"));
                e.message = format!("log line {}: {}", i + 2, e.message);
                return Err(e);
            }
        }
        let session = self.session(&scene);
        let hash = lock(&session).hash.clone();
        Ok((hash, recorded))
    }
}

/// Join `rel` under `root`, rejecting absolute paths and `..` components.
pub fn resolve_under(root: &Path, rel: &str) -> Result<PathBuf, ErrorInfo> {
    let rel_path = Path::new(rel);
    let ok = !rel.is_empty()
        && rel_path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !ok {
        return Err(ErrorInfo::new(
            ErrorCode::PathNotAllowed,
            format!("path '{rel}' must be relative and stay inside the output root"),
        )
        .with_path("/path"));
    }
    Ok(root.join(rel_path))
}

fn undo(s: &mut Session) -> Result<Changes, ErrorInfo> {
    let entry = s.undo.pop_back().ok_or_else(|| {
        ErrorInfo::new(ErrorCode::NothingToUndo, "there is no edit to undo").with_path("/ops/0")
    })?;
    let after = s.set_scene(entry.before);
    let ch = diff(&after, &s.scene);
    s.redo.push(after);
    Ok(ch)
}

fn redo(s: &mut Session) -> Result<Changes, ErrorInfo> {
    let next = s.redo.pop().ok_or_else(|| {
        ErrorInfo::new(ErrorCode::NothingToRedo, "there is no undone edit to redo")
            .with_path("/ops/0")
    })?;
    let before = s.set_scene(next);
    let ch = diff(&before, &s.scene);
    s.undo.push_back(HistoryEntry { before });
    Ok(ch)
}

/// IDs created, updated and deleted going from `a` to `b`.
fn diff(a: &Scene, b: &Scene) -> Changes {
    let mut ch = Changes::default();
    fn cmp<V>(
        ch: &mut Changes,
        a: &BTreeMap<String, V>,
        b: &BTreeMap<String, V>,
        same: impl Fn(&V, &V) -> bool,
    ) {
        for (k, va) in a {
            match b.get(k) {
                None => ch.deleted.push(k.clone()),
                Some(vb) if !same(va, vb) => {
                    ch.updated.insert(k.clone());
                }
                _ => {}
            }
        }
        for k in b.keys() {
            if !a.contains_key(k) {
                ch.created.push(k.clone());
            }
        }
    }
    cmp(&mut ch, &a.meshes, &b.meshes, |x, y| x.hash == y.hash);
    cmp(&mut ch, &a.textures, &b.textures, |x, y| {
        x.hash == y.hash && x.film == y.film
    });
    cmp(&mut ch, &a.materials, &b.materials, |x, y| {
        Arc::ptr_eq(x, y) || x == y
    });
    cmp(&mut ch, &a.nodes, &b.nodes, |x, y| {
        Arc::ptr_eq(x, y) || x == y
    });
    cmp(&mut ch, &a.lights, &b.lights, |x, y| {
        Arc::ptr_eq(x, y) || x == y
    });
    cmp(&mut ch, &a.cameras, &b.cameras, |x, y| {
        Arc::ptr_eq(x, y) || x == y
    });
    cmp(&mut ch, &a.skins, &b.skins, |x, y| {
        Arc::ptr_eq(x, y) || x == y
    });
    cmp(&mut ch, &a.constraints, &b.constraints, |x, y| {
        Arc::ptr_eq(x, y) || x == y
    });
    cmp(&mut ch, &a.volumes, &b.volumes, |x, y| x.hash == y.hash);
    for (key, t) in a.tracks.iter().chain(b.tracks.iter()) {
        let same = matches!((a.tracks.get(key), b.tracks.get(key)), (Some(x), Some(y)) if Arc::ptr_eq(x, y) || x == y);
        if !same && b.nodes.contains_key(&key.0) && a.nodes.contains_key(&key.0) {
            ch.updated.insert(key.0.clone());
        }
        let _ = t;
    }
    for key in a.shape_tracks.keys().chain(b.shape_tracks.keys()) {
        let same = a.shape_tracks.get(key) == b.shape_tracks.get(key);
        if !same && b.nodes.contains_key(&key.0) && a.nodes.contains_key(&key.0) {
            ch.updated.insert(key.0.clone());
        }
    }
    for key in a.values.keys().chain(b.values.keys()) {
        let same = a.values.get(key) == b.values.get(key);
        let has = |s: &Scene| s.lights.contains_key(&key.0) || s.materials.contains_key(&key.0);
        if !same && has(a) && has(b) {
            ch.updated.insert(key.0.clone());
        }
    }
    for key in a.links.keys().chain(b.links.keys()) {
        let same = a.links.get(key) == b.links.get(key);
        if !same && b.lights.contains_key(key) && a.lights.contains_key(key) {
            ch.updated.insert(key.clone());
        }
    }
    for key in a.carried.keys().chain(b.carried.keys()) {
        let same = a.carried.get(key) == b.carried.get(key);
        if !same && b.lights.contains_key(key) && a.lights.contains_key(key) {
            ch.updated.insert(key.clone());
        }
    }
    for key in a.hides.keys().chain(b.hides.keys()) {
        let same = a.hides.get(key) == b.hides.get(key);
        if !same && b.nodes.contains_key(key) && a.nodes.contains_key(key) {
            ch.updated.insert(key.clone());
        }
    }
    for key in a.fades.keys().chain(b.fades.keys()) {
        let same = a.fades.get(key) == b.fades.get(key);
        if !same && b.nodes.contains_key(key) && a.nodes.contains_key(key) {
            ch.updated.insert(key.clone());
        }
    }
    ch
}

fn finish(
    s: &Session,
    req: &Request,
    changes: Changes,
    outputs: Vec<OutputResult>,
    result: Result<(), ErrorInfo>,
    start: Instant,
) -> Response {
    let notes = changes.notes.clone();
    let (created, updated, deleted, warnings) = changes.finish();
    let error = result.err();
    Response {
        ok: error.is_none(),
        scene: s.name.clone(),
        revision: s.revision,
        request_id: req.request_id.clone(),
        scene_hash: s.hash.clone(),
        created,
        updated,
        deleted,
        outputs,
        warnings,
        notes,
        error,
        elapsed_ms: start.elapsed().as_secs_f64() * 1e3,
    }
}

/// The field of a refused op that `message` is about: without it, the op is accepted or
/// fails in another way.
fn field_at_fault(op: &Value, message: &str) -> Option<String> {
    if message.starts_with("missing field") {
        return None;
    }
    let keys = op.as_object()?.keys().filter(|k| *k != "op");
    keys.take(32)
        .find(|k| {
            let mut rest = op.clone();
            if let Some(o) = rest.as_object_mut() {
                o.remove(*k);
            }
            serde_json::from_value::<Op>(rest).map_or_else(|e| e.to_string() != message, |_| true)
        })
        .cloned()
}

/// Parse a request, attributing errors to the exact op or output that failed.
/// For an op by a name there is none of: says so in `message`, and gives the names like it. All
/// of them only where none is.
fn unknown_op(op: &str, hint: String, message: &mut String) -> String {
    let signatures = p::op_signatures();
    let names = || signatures.iter().map(|(n, _)| &**n);
    if names().any(|n| n == op) {
        return hint; // the op is fine: it is a word inside it that is not
    }
    *message = format!("there is no op `{op}`");
    if hint.starts_with("There is no") {
        return hint;
    }
    let mut like = suggest(op, names());
    if like.is_empty() {
        let family = |n: &&str| n.split('.').next() == op.split('.').next();
        like = names().filter(family).map(str::to_owned).collect();
    }
    if like.is_empty() {
        like = names().map(str::to_owned).collect();
    }
    format!("There is: {}.", like.join(", "))
}

fn parse_request(mut value: Value) -> Result<Request, ErrorInfo> {
    if !value.is_object() {
        return Err(ErrorInfo::new(
            ErrorCode::InvalidRequest,
            "a request must be a JSON object",
        ));
    }
    if let Some(v) = value.get("version") {
        if v.as_u64() != Some(u64::from(p::PROTOCOL_VERSION)) {
            return Err(ErrorInfo::new(
                ErrorCode::UnsupportedVersion,
                format!(
                    "protocol version {v} is not supported; use {}",
                    p::PROTOCOL_VERSION
                ),
            )
            .with_path("/version"));
        }
    }
    for (field, is_op) in [("ops", true), ("outputs", false)] {
        if let Some(Value::Array(items)) = value.get_mut(field) {
            items.iter_mut().for_each(colours::understand);
            for (i, item) in items.iter().enumerate() {
                let r = if is_op {
                    serde_json::from_value::<Op>(item.clone()).map(|_| ())
                } else {
                    serde_json::from_value::<OutputRequest>(item.clone()).map(|_| ())
                };
                if let Err(e) = r {
                    let mut path = format!("/{field}/{i}");
                    let mut message = e.to_string();
                    if let Some(f) = is_op.then(|| field_at_fault(item, &message)).flatten() {
                        if !message.contains(&format!("`{f}`")) {
                            message = format!("`{f}`: {message}");
                        }
                        path = format!("{path}/{f}");
                    }
                    let mut err = ErrorInfo::new(ErrorCode::InvalidOp, message).with_path(path);
                    err.hint = Some(if is_op {
                        err.op_index = Some(i);
                        let hint = p::op_parse_hint(item);
                        match item["op"].as_str() {
                            Some(op) if err.message.starts_with("unknown variant `") => {
                                unknown_op(op, hint, &mut err.message)
                            }
                            _ => hint,
                        }
                    } else {
                        "Outputs: {\"kind\":\"inspect\",\"nodes\"?,\"frame\"?}, \
                         {\"kind\":\"render\",\"camera\":\"cam\",\"frames\"?,\"size\"?}, \
                         {\"kind\":\"film\",\"shots\":[{\"camera\":\"cam\",\"from\":0,\"to\":90}],\"sound\"?,\"path\"?}, \
                         {\"kind\":\"export\",\"format\":\"glb|html|fbx|blend|usdz|usda|stl|3mf|step|drawing|dxf|obj|ply|svg\",\"path\"?}, {\"kind\":\"check\"}."
                            .into()
                    });
                    return Err(err);
                }
            }
        }
    }
    serde_json::from_value(value)
        .map_err(|e| ErrorInfo::new(ErrorCode::InvalidRequest, e.to_string()))
}

/// Name of the file without its end; `scene` when there is none.
fn stem(path: Option<&str>) -> &str {
    let name = path.and_then(|p| p.rsplit(['/', '\\']).next());
    let name = name.unwrap_or("");
    match name.rsplit_once('.').map_or(name, |s| s.0) {
        "" => "scene",
        s => s,
    }
}
