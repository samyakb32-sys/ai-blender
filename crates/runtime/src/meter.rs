//! Exposure indoors. Outdoors it follows from the lights; behind walls only the picture tells
//! how much of the daylight gets there, and how much of their own light lamps and walls throw
//! about, so a small one is made first, as a camera does.

use engine3d_scene::model::Light;
use engine3d_scene::{Pose, Scene};
use glam::{DVec3, Vec3};

use crate::{RenderBackend, RenderJob, Tonemap};
use engine3d_protocol::{ErrorCode, ErrorInfo};

/// Meshes finer than this are plants and crowds, not walls.
const WALL: usize = 100_000;
/// Frames between two looks at how bright it is, while the camera moves.
pub const EVERY: i64 = 10;

/// Something in the way of daylight: triangles in the world, and the box around them.
struct Block {
    lo: DVec3,
    hi: DVec3,
    tris: Vec<[DVec3; 3]>,
}

fn blocks(scene: &Scene, time: f64) -> Vec<Block> {
    let pose = Pose::evaluate(scene, Some(time));
    let mut out = Vec::new();
    for (id, node) in &scene.nodes {
        if !scene.effectively_visible(id) || node.skin.is_some() {
            continue;
        }
        let Some(mesh) = node.mesh.as_ref().and_then(|m| scene.meshes.get(m)) else {
            continue;
        };
        let clear = node
            .material
            .as_ref()
            .and_then(|m| scene.materials.get(m))
            .is_some_and(|m| m.transmission > 0.3 || m.alpha_cutoff.is_some() || m.alpha_blend);
        let Some(world) = pose.world.get(id).filter(|_| !clear) else {
            continue;
        };
        if mesh.mesh.faces.len() > WALL {
            continue;
        }
        let b = mesh.mesh.transformed_bounds(world);
        // Cups and chairs are in nobody's way.
        if (b.max - b.min).max_element() < 1.5 {
            continue;
        }
        let at = |i: u32| {
            let p = mesh.mesh.positions[i as usize];
            world.transform_point3(DVec3::from_array(p))
        };
        let tris = mesh.mesh.faces.iter().flat_map(|f| {
            let i = &f.indices;
            (1..i.len().saturating_sub(1)).map(move |k| [i[0], i[k], i[k + 1]])
        });
        out.push(Block {
            lo: b.min,
            hi: b.max,
            tris: tris.map(|t| t.map(at)).collect(),
        });
    }
    out
}

impl Block {
    fn stops(&self, from: DVec3, way: DVec3) -> bool {
        let (a, b) = ((self.lo - from) / way, (self.hi - from) / way);
        let (near, far) = (a.min(b).max_element(), a.max(b).min_element());
        if far < near.max(0.0) {
            return false;
        }
        self.tris.iter().any(|[a, b, c]| {
            let (e, f) = (*b - *a, *c - *a);
            let p = way.cross(f);
            let det = e.dot(p);
            if det.abs() < 1e-12 {
                return false;
            }
            let s = from - *a;
            let u = s.dot(p) / det;
            let q = s.cross(e);
            let v = way.dot(q) / det;
            u >= 0.0 && v >= 0.0 && u + v <= 1.0 && f.dot(q) / det > 1e-3
        })
    }
}

/// Whether hardly any of the sky can be seen from each of these places.
fn indoors(scene: &Scene, time: f64, eyes: &[DVec3]) -> Vec<bool> {
    let all = blocks(scene, time);
    let ways: Vec<DVec3> = (0..40)
        .map(|i| {
            // Evenly over the upper half, none level.
            let y = 0.12 + 0.86 * (f64::from(i) + 0.5) / 40.0;
            let (s, c) = (f64::from(i) * 2.399_963).sin_cos();
            let r = (1.0 - y * y).sqrt();
            // Off the axes, or a ray could run along a wall's edge.
            DVec3::new(c * r + 1e-5, y, s * r + 2e-5)
        })
        .collect();
    eyes.iter()
        .map(|eye| {
            let above = all.iter().any(|b| {
                b.hi.y > eye.y
                    && b.lo.x < eye.x
                    && b.hi.x > eye.x
                    && b.lo.z < eye.z
                    && b.hi.z > eye.z
            });
            above && {
                let open = ways
                    .iter()
                    .filter(|w| !all.iter().any(|b| b.stops(*eye, **w)));
                open.count() <= 6
            }
        })
        .collect()
}

/// What the pictures of a clip have from those before them.
#[derive(Default)]
pub struct Last {
    /// Where the camera was and looked, and the exposure there: one that stands still keeps it.
    pub seen: Option<([DVec3; 2], f64)>,
    pub past: crate::Past,
    /// More are to come, even if only one is asked for now.
    pub clip: bool,
    /// Time spent on measuring.
    pub ms: f64,
    /// See [`crate::RenderJob::baked`].
    pub baked: Option<std::sync::Arc<crate::Baked>>,
}

/// Whether a picture without daylight is lit by lamps that burn steadily.
fn lamps_only(scene: &Scene, job: &RenderJob) -> bool {
    let mut all = scene.lights.values();
    let night = all.any(|l| matches!(**l, Light::Directional { moon: Some(_), .. }));
    // Other skies bring a sun along, and the studio its own light.
    (job.preset == "none" || job.preset == "sky" && night)
        && job.hdri.is_none()
        && scene.volumes.is_empty()
        && scene.changers(engine3d_scene::Kind::Light).is_empty()
        && scene
            .lights
            .values()
            .any(|l| !matches!(**l, Light::Directional { .. }))
}

/// Exposures, and whether it is day.
pub struct Read {
    pub evs: Vec<f64>,
    pub day: bool,
}

/// The exposure at each picture of `job` if its camera is indoors at any of them: what was
/// asked for, or what is measured. By lamplight what it looks at counts, as rooms are often
/// seen from where a wall was left out. `eyes`: where the camera is and looks at each.
pub fn read(
    renderer: &dyn RenderBackend,
    scene: &dyn Fn(usize) -> Scene,
    job: &RenderJob,
    eyes: &[[DVec3; 2]],
    last: &mut Last,
) -> Result<Option<Read>, ErrorInfo> {
    let n = eyes.len();
    let photo = |h: &(engine3d_protocol::Hdri, _)| h.0.color.is_none();
    let day = job.hdri.as_ref().is_some_and(photo) || {
        let s = scene(0);
        s.lights
            .values()
            .any(|l| matches!(**l, Light::Directional { moon: None, .. }))
    };
    if n == 0 || !day && (job.exposure_ev100.is_some() || !lamps_only(&scene(0), job)) {
        return Ok(None);
    }
    let still = eyes.iter().all(|e| *e == eyes[0]);
    let mut keys: Vec<usize> = Vec::new();
    for j in 0..n {
        let since = keys.last().map(|k| job.time(j) - job.time(*k));
        if since.is_none_or(|s| !still && s >= EVERY as f64) {
            keys.push(j);
        }
    }
    if !still && keys.last() != Some(&(n - 1)) {
        keys.push(n - 1);
    }
    let mut inside = Vec::new();
    for k in &keys {
        let [eye, target] = eyes[*k];
        let spot = if day {
            eye
        } else {
            // Not in the wall that it looks at.
            target + (eye - target).clamp_length_max(0.4)
        };
        inside.extend(indoors(&scene(*k), job.time(*k), &[spot]));
    }
    if !inside.contains(&true) {
        return Ok(None);
    }
    if let Some(asked) = job.exposure_ev100 {
        let evs = vec![asked; n];
        return Ok(Some(Read { evs, day }));
    }
    let mut evs = Vec::new();
    for (k, inside) in keys.iter().zip(inside) {
        let ev = match &last.seen {
            Some((at, ev)) if *at == eyes[*k] => *ev,
            _ => {
                let start = std::time::Instant::now();
                let ev = measure(renderer, &scene(*k), job, *k, (inside, day))?;
                last.ms += (start.elapsed().as_secs_f64() * 1e6).round() / 1e3;
                ev
            }
        };
        last.seen = Some((eyes[*k], ev));
        evs.push(ev);
    }
    let all = (0..n).map(|j| {
        let i = keys.partition_point(|k| *k <= j).clamp(1, keys.len()) - 1;
        let Some(next) = keys.get(i + 1) else {
            return evs[i];
        };
        let span = job.time(*next) - job.time(keys[i]);
        let t = (job.time(j) - job.time(keys[i])) / span.max(1e-9);
        evs[i] + (evs[i + 1] - evs[i]) * t.clamp(0.0, 1.0)
    });
    let evs = all.collect();
    Ok(Some(Read { evs, day }))
}

/// What picture `j` needs: rendered small, once, and then looked at brighter and darker until it
/// is neither black nor burnt out.
fn measure(
    renderer: &dyn RenderBackend,
    scene: &Scene,
    job: &RenderJob,
    j: usize,
    (inside, day): (bool, bool),
) -> Result<f64, ErrorInfo> {
    let [w, h] = job.size.map(f64::from);
    let by = 96.0 / w.max(h);
    let small = RenderJob {
        frames: vec![job.frames[j]],
        times: vec![job.time(j)],
        moved: job.moved.get(j).cloned().into_iter().collect(),
        size: [w, h].map(|v| ((v * by).round() as u32).max(8)),
        passes: vec!["color".into()],
        high_quality: false,
        samples: job.samples.map(|_| 8),
        tonemap: Tonemap::Wide,
        transparent: false,
        ao: false,
        reflections: false,
        bounce: if day { inside } else { job.bounce },
        glow: false,
        glare: None,
        focus: None,
        motion_blur: 0.0,
        drawn: None,
        grade: None,
        progress: None,
        tell: None,
        past: None,
        ..job.clone()
    };
    let only = RenderJob {
        only_exposure: true,
        ..small.clone()
    };
    let outdoors = renderer.render(scene, &only)?.stats.exposure_ev100;
    if !inside {
        return Ok(outdoors);
    }
    // Daylight in a room is some thirty times weaker than outside it. Lamps are all there is.
    let (first, least, most) = if day {
        (5.0, 13.0, 0.0)
    } else {
        (-1.5, 3.0, 7.0)
    };
    let wanted = if day {
        by_daylight(scene, job)
    } else {
        EVENING
    };
    // What is burnt tells only that it is too bright, not by how much.
    let near = if day { 0.7 } else { 0.25 };
    let mut ev = outdoors - first;
    let one = RenderJob {
        exposure_ev100: Some(ev),
        ..small
    };
    let Some(image) = renderer.render(scene, &one)?.images.into_iter().next() else {
        return Ok(ev);
    };
    let behind = job.background.unwrap_or(crate::BACKGROUND);
    let seen = light_in(&image.png, behind)?;
    let (from, mut done) = (ev, ev);
    for _ in 0..if day { 5 } else { 8 } {
        let step = off(&seen, (from - ev).exp2(), wanted);
        done = (ev + step).clamp(outdoors - least, outdoors + most);
        if step.abs() < near || (done - ev).abs() < 0.05 {
            break;
        }
        ev = done;
    }
    Ok((done * 100.0).round() / 100.0)
}

/// How light a room should be: one of light walls, somewhat darker than out in the sun, and by
/// lamplight darker again.
const DAY: f64 = 0.20;
const EVENING: f64 = 0.10;
/// Rooms below this are seen as in the evening.
const DIM: f64 = 0.14;

/// The same for a room with a sun outside: a low one leaves it as dark as it makes the evening.
fn by_daylight(scene: &Scene, job: &RenderJob) -> f64 {
    let suns = scene.lights.values().filter_map(|l| match **l {
        Light::Directional {
            moon: None, lux, ..
        } => Some(lux),
        _ => None,
    });
    let lux = suns.fold(0.0, f64::max);
    // Below 50 it is no sun but a number without a meaning.
    if job.hdri.is_some() || lux < 50.0 {
        return DAY;
    }
    let share = (lux / 500.0).ln() / (20_000f64 / 500.0).ln();
    EVENING * (DAY / EVENING).powf(share.clamp(0.0, 1.0))
}

/// A pixel: the light in it, or how bright a plain backdrop is there, whatever the exposure.
enum Dot {
    Light(Vec3),
    Behind(f64),
}

/// What a picture made with [`Tonemap::Wide`] tells.
fn light_in(png: &[u8], behind: [f64; 3]) -> Result<Vec<Dot>, ErrorInfo> {
    let bad = |m| ErrorInfo::new(ErrorCode::Internal, m);
    let rgba = engine3d_import::image::read(png, "")
        .map_err(bad)?
        .to_rgba8();
    let light: Vec<f32> = (0..=255).map(|v| crate::unwide(from_srgb(v))).collect();
    let behind = luminance(Vec3::from_array(behind.map(|v| v as f32)));
    Ok(rgba
        .chunks_exact(4)
        .map(|p| match [p[0], p[1], p[2]] {
            [255, 255, 255] => Dot::Behind(behind),
            c => Dot::Light(Vec3::from_array(c.map(|v| light[v as usize]))),
        })
        .collect())
}

/// By how many stops a picture would be too bright with `more` times the light. Windows are left
/// out: they may burn out.
fn off(seen: &[Dot], more: f64, wanted: f64) -> f64 {
    let mut all: Vec<f64> = seen
        .iter()
        .map(|d| match d {
            Dot::Light(c) => luminance(neutral(*c * more as f32)),
            Dot::Behind(v) => *v,
        })
        .collect();
    all.sort_by(f64::total_cmp);
    // By lamplight or a low sun windows hardly count: a tenth of the picture may be near white, no more.
    let high = all.get(all.len() * 9 / 10).copied().unwrap_or(0.0);
    let most = if wanted < DIM {
        (high / 0.55).log2()
    } else {
        f64::NEG_INFINITY
    };
    let burnt = all.iter().filter(|v| **v > 0.80).count() as f64 / all.len().max(1) as f64;
    if burnt > 0.6 {
        return 3.0;
    }
    let kept: Vec<f64> = all.into_iter().filter(|v| *v <= 0.80).collect();
    let mean = kept.iter().map(|v| (v + 0.002).ln()).sum::<f64>() / kept.len().max(1) as f64;
    (mean.exp() / wanted).log2().max(most)
}

fn luminance(c: Vec3) -> f64 {
    f64::from(c.dot(Vec3::new(0.2126, 0.7152, 0.0722)))
}

fn from_srgb(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// [`Tonemap::Neutral`], by which the brightness of rooms was chosen.
fn neutral(c: Vec3) -> Vec3 {
    let (start, x) = (0.76, c.min_element());
    let c = c - if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
    let peak = c.max_element();
    if peak < start {
        return c.max(Vec3::ZERO);
    }
    let d = 1.0 - start;
    let new = 1.0 - d * d / (peak + d - start);
    let g = 1.0 - 1.0 / (0.15 * (peak - new) + 1.0);
    (c * (new / peak)).lerp(Vec3::splat(new), g)
}
