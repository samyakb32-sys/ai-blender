//! `camera.track`: the camera of a real film or photo, found from its pictures.

use super::super::{attach, new_id_at, require, sun_light, upsert_id, Changes, Ctx};
use super::physics_ops::{frames_per_second, invalid};
use crate::model::{
    Camera, CameraKey, Kind, Node, Scene, TextureAsset, Trs, DEFAULT_FAR, DEFAULT_NEAR,
    TICKS_PER_FRAME,
};
use engine3d_protocol::{self as p, ErrorInfo};
use engine3d_tracking as tracking;
use glam::{DMat3, DQuat, DVec2, DVec3};
use std::sync::{Arc, Mutex, OnceLock};
use tracking::{How, Pose, Solved};

/// Longer sides of pictures are made this long for looking at them.
const MOST_PIXELS: u32 = 960;
/// Pixels in half a picture's height, for errors of places that somebody read off a picture.
const COARSE: f64 = 300.0;

/// The film's shape and how its camera moved.
struct Seen {
    wide: f64,
    high: f64,
    solved: Solved,
    /// Where each found point is in each picture.
    trails: Vec<tracking::Trail>,
}

impl Seen {
    fn point_at(&self, trail: usize, still: usize) -> Option<DVec2> {
        let at = self.trails[trail].seen(still)?;
        Some(tracking::centred(at, self.wide, self.high))
    }
}

type Answer = Result<Arc<Seen>, String>;

/// Follows a film's points and finds its camera; the last few films are kept.
fn seen(asset: &TextureAsset, long: Option<f64>) -> Answer {
    static KNOWN: OnceLock<Mutex<Vec<(String, Answer)>>> = OnceLock::new();
    let known = || {
        let all = KNOWN.get_or_init(Default::default);
        all.lock().unwrap_or_else(|e| e.into_inner())
    };
    let mut name = blake3::Hasher::new();
    let stills: Vec<Arc<Vec<u8>>> = match &asset.film {
        Some(film) => film.stills.iter().map(|s| s.0.clone()).collect(),
        None => vec![asset.bytes.clone()],
    };
    match &asset.film {
        Some(film) => film.stills.iter().for_each(|s| {
            name.update(s.1.as_bytes());
        }),
        None => {
            name.update(asset.hash.as_bytes());
        }
    }
    let film = name.finalize().to_hex().to_string();
    let name = format!("{film} {long:?}");
    if let Some(k) = known().iter().find(|k| k.0 == name) {
        return k.1.clone();
    }
    let answer = look(&stills, long).map(Arc::new);
    let mut all = known();
    all.insert(0, (name, answer.clone()));
    all.truncate(4);
    answer
}

fn look(stills: &[Arc<Vec<u8>>], long: Option<f64>) -> Result<Seen, String> {
    let read = |i: usize| {
        let (w, h, px) = engine3d_import::image::greys(&stills[i], MOST_PIXELS)?;
        Ok::<_, String>(tracking::Grey { w, h, px })
    };
    if stills.len() == 1 {
        let g = read(0)?;
        return Ok(Seen {
            wide: g.w as f64,
            high: g.h as f64,
            solved: Solved {
                poses: vec![Pose::START],
                guessed: Vec::new(),
                long: long.unwrap_or(tracking::long_of(45.0)),
                points: Vec::new(),
                miss: 0.0,
                turning: true,
            },
            trails: Vec::new(),
        });
    }
    let mut size = (0, 0);
    let trails = tracking::follow(stills.len(), |i| {
        let g = read(i)?;
        size = (g.w, g.h);
        Ok::<_, String>(g)
    })?;
    let (wide, high) = (size.0 as f64, size.1 as f64);
    if wide.min(high) < 64.0 {
        return Err("the pictures are too small: at least 64 pixels".into());
    }
    let solved = tracking::solve(&trails, stills.len(), wide, high, long)?;
    Ok(Seen {
        wide,
        high,
        solved,
        trails,
    })
}

/// Random enough, and the same each time.
struct Luck(u64);

impl Luck {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// A flat place that many points lie on: its normal, how far it is along that, how many points.
type Flat = (DVec3, f64, usize);

/// The floor under the cameras. `up` is known to `loose` (radians).
fn floor(points: &[DVec3], eyes: &[DVec3], up: DVec3, loose: f64) -> Option<Flat> {
    if points.len() < 12 {
        return None;
    }
    let mut far: Vec<f64> = points.iter().map(|x| x.distance(eyes[0])).collect();
    far.sort_by(f64::total_cmp);
    let near = far[far.len() / 2] * 0.012;
    let score = |n: DVec3, d: f64| {
        if eyes.iter().any(|e| e.dot(n) < d + near * 4.0) {
            return (f64::MIN, 0);
        }
        let (mut on, mut under) = (0usize, 0usize);
        for x in points {
            let off = x.dot(n) - d;
            on += usize::from(off.abs() < near);
            under += usize::from(off < -3.0 * near);
        }
        (on as f64 - 2.5 * under as f64, on)
    };
    let mut luck = Luck(11);
    let mut best = (0.0, None);
    let mut offer = |n: DVec3, d: f64| {
        let (s, on) = score(n, d);
        if s > best.0 {
            best = (s, Some((n, d, on)));
        }
    };
    if loose < 1e-6 {
        points.iter().for_each(|x| offer(up, x.dot(up)));
    } else {
        for _ in 0..1500 {
            let [a, b, c] = std::array::from_fn(|_| points[luck.below(points.len())]);
            let n = (b - a).cross(c - a).normalize_or_zero();
            let n = if n.dot(up) < 0.0 { -n } else { n };
            if n.length_squared() > 0.5 && n.dot(up) > loose.cos() {
                offer(n, a.dot(n));
            }
        }
    }
    let (mut n, mut d, _) = best.1?;
    let mut on = 0;
    let mut within = near;
    for _ in 0..12 {
        let these: Vec<DVec3> = points
            .iter()
            .copied()
            .filter(|x| (x.dot(n) - d).abs() < within)
            .collect();
        on = these.len();
        let mid = these.iter().sum::<DVec3>() / on.max(1) as f64;
        if loose >= 1e-6 {
            let v = tracking::axes(spread(these.iter().map(|x| *x - mid)))[0].1;
            n = if v.dot(up) < 0.0 { -v } else { v };
        }
        d = mid.dot(n);
        // What stands on the floor (the foot of a wall) would tilt it: only what lies truly flat.
        let mut off: Vec<f64> = these.iter().map(|x| (x.dot(n) - d).abs()).collect();
        off.sort_by(f64::total_cmp);
        let usual = off.get(on / 2).copied().unwrap_or(near);
        within = (usual * 4.0).clamp(near * 0.05, near);
    }
    (on >= 20.max(points.len() / 14)).then_some((n, d, on))
}

fn spread(all: impl Iterator<Item = DVec3>) -> DMat3 {
    all.fold(DMat3::ZERO, |m, v| {
        m + DMat3::from_cols(v * v.x, v * v.y, v * v.z)
    })
}

/// The camera that sees a rectangle so, the lens (known or not) and by how many shares of the
/// picture's height the corners miss.
fn from_rect(
    real: &[DVec3; 4],
    at: &[DVec2; 4],
    front: DVec3,
    long: Option<f64>,
) -> (Pose, f64, f64) {
    let seen: Vec<(DVec3, DVec2)> = real.iter().copied().zip(at.iter().copied()).collect();
    let mid = real.iter().sum::<DVec3>() / 4.0;
    let span = |a: f64, b: f64| a.max(b);
    let big = span(real[0].distance(real[2]), real[1].distance(real[3]));
    let seen_big = span(at[0].distance(at[2]), at[1].distance(at[3])).max(1e-6);
    let side = (real[1] - real[0]).normalize();
    let other = front.cross(side).normalize();
    let how = |pixels: f64, rounds: usize| How {
        rounds,
        fixed_lens: true,
        turning: false,
        pixels,
    };
    let stand = |long: f64| {
        let far = long * big / seen_big;
        let mut best = (Pose::START, f64::MAX);
        for tilt in [15.0f64, 40.0, 70.0] {
            for turn in [-120.0f64, -60.0, 0.0, 60.0, 120.0, 180.0] {
                let (t, a) = (tilt.to_radians(), turn.to_radians());
                // From below (as one stands) for what lies, from in front for what is upright.
                let way = front * t.sin() - other * t.cos() * a.cos() + side * t.cos() * a.sin();
                let eye = mid + way.normalize() * far;
                let turn = looking(eye, mid, other);
                let start = Pose { turn, eye };
                let (rough, _) = tracking::stand(start, &seen, long, how(8.0, 40));
                let (fine, cost) = tracking::stand(rough, &seen, long, how(COARSE, 40));
                if cost < best.1 {
                    best = (fine, cost);
                }
            }
        }
        best
    };
    let (pose, long) = match long {
        Some(l) => (stand(l).0, l),
        None => {
            // Corners seen from straight ahead say nothing of the lens: then the usual one.
            let cost = |fov: f64| {
                let (pose, c) = stand(tracking::long_of(fov));
                (c + 0.05 * ((fov / 48.0).ln() / 0.4).powi(2), pose)
            };
            let tried = (0..18).map(|i| 12.0 * 1.14f64.powi(i));
            let best = tried
                .map(|f| (cost(f).0, f))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let mut fov = best.map_or(48.0, |b| b.1);
            let mut step = 1.07;
            let mut now = cost(fov);
            while step > 1.0005 {
                let next = [fov / step, fov * step].map(|f| (cost(f), f));
                match next.into_iter().find(|n| n.0 .0 < now.0) {
                    Some((c, f)) => (now, fov) = (c, f),
                    None => step = step.sqrt(),
                }
            }
            (now.1, tracking::long_of(fov))
        }
    };
    let miss = seen.iter().map(|(x, at)| {
        tracking::shown(pose.local(*x), long).map_or(1.0, |q| q.distance(*at) / 2.0)
    });
    let miss = miss.fold(0.0, f64::max);
    (pose, long, miss)
}

/// The turn of a camera at `eye` that looks at `to`.
fn looking(eye: DVec3, to: DVec3, up: DVec3) -> DQuat {
    let z = (eye - to).normalize_or(DVec3::Z);
    let x = up
        .cross(z)
        .try_normalize()
        .unwrap_or_else(|| z.any_orthonormal_vector());
    DQuat::from_mat3(&DMat3::from_cols(x, z.cross(x), z)).inverse()
}

/// An empty node of its own, as `marks` makes them.
fn is_mark(n: &Node) -> bool {
    n.parent.is_none() && n.mesh.is_none() && n.skin.is_none() && !n.one && n.whole.is_none()
}

/// From the film's own space to the scene's.
#[derive(Clone, Copy)]
struct Place {
    turn: DQuat,
    by: f64,
    from: DVec3,
    to: DVec3,
}

impl Place {
    fn point(&self, x: DVec3) -> DVec3 {
        self.turn * (x - self.from) * self.by + self.to
    }

    fn pose(&self, p: &Pose) -> Pose {
        Pose {
            turn: (p.turn * self.turn.inverse()).normalize(),
            eye: self.point(p.eye),
        }
    }
}

/// Where the floor is hit.
fn on_floor(eye: DVec3, way: DVec3) -> Option<DVec3> {
    (way.y < -1e-3 && eye.y > 0.0).then(|| eye - way * (eye.y / way.y))
}

/// What a place in the picture shows, in the scene: the floor, or what the points near it say.
fn place(pose: &Pose, long: f64, at: DVec2, points: &[(DVec2, DVec3)]) -> Option<(DVec3, bool)> {
    let way = pose.ray(at, long);
    let floor = on_floor(pose.eye, way);
    let mut near: Vec<(f64, DVec3)> = points
        .iter()
        .map(|(q, x)| (q.distance(at), *x))
        .filter(|n| n.0 < 0.25)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(8);
    if near.len() < 3 {
        return floor.map(|x| (x, true));
    }
    // Where the ray goes through the flat thing they lie on, if they do; else as far as they are.
    let mid = near.iter().map(|n| n.1).sum::<DVec3>() / near.len() as f64;
    let [(thin, n), (wide, _), _] = tracking::axes(spread(near.iter().map(|x| x.1 - mid)));
    let slant = way.dot(n);
    let mut far: Vec<f64> = near.iter().map(|x| (x.1 - pose.eye).dot(way)).collect();
    far.sort_by(f64::total_cmp);
    let usual = far[far.len() / 2];
    let flat = near.len() >= 5 && thin < wide * 0.05 && slant.abs() > 0.1;
    let far = Some((mid - pose.eye).dot(n) / slant)
        .filter(|d| flat && *d > usual * 0.7 && *d < usual * 1.4)
        .unwrap_or(usual);
    let there = pose.eye + way * far;
    // Points just above the floor mean the floor.
    let low = near.iter().filter(|x| x.1.y < 0.015 * usual).count();
    if let Some(x) = floor.filter(|x| low * 2 > near.len() || x.distance(pose.eye) < far) {
        return Some((x, true));
    }
    Some((there, false))
}

pub fn camera_track(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CameraTrack,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let existed = upsert_id(scene, cx, &o.id, Kind::Camera)?;
    require(scene, cx, "texture", &o.texture, Kind::Texture)?;
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    let between = |field: &str, v: Option<f64>, a: f64, b: f64| match v {
        Some(v) if !(a..=b).contains(&v) => Err(bad(field, format!("must be {a} to {b}, got {v}"))),
        v => Ok(v),
    };
    let lens = between("vertical_fov_deg", o.vertical_fov_deg, 5.0, 140.0)?;
    let height = between("height", o.height, 0.01, 10_000.0)?;
    let look = |field: &str, v: [f64; 2]| {
        if v.iter().all(|v| (-1.0..=2.0).contains(v)) {
            return Ok(DVec2::from_array(v));
        }
        let m = "is a share of the picture from its top left corner: 0 to 1";
        Err(bad(field, m.into()))
    };
    for (i, k) in o.marks.keys().enumerate() {
        // From an earlier try: it moves.
        if !scene.nodes.get(k).is_some_and(|n| is_mark(n)) {
            new_id_at(scene, cx, &format!("marks/{k}"), k)?;
        }
        if *k == o.id || i >= 200 {
            let m = "at most 200, none called as the camera";
            return Err(bad("marks", m.into()));
        }
    }
    let sun = o.sun.as_ref();
    let sun = sun.map(|s| (s, s.id.clone().unwrap_or_else(|| "sun".into())));
    if let Some((_, id)) = &sun {
        if scene.kind_of(id) != Some(Kind::Light) {
            new_id_at(scene, cx, "sun/id", id)?;
        }
        if *id == o.id || o.marks.contains_key(id) {
            let m = "is the camera's or a mark's name: give the light another id";
            return Err(bad("sun/id", m.into()));
        }
    }
    if o.rect.is_some() && (o.height.is_some() || o.length.is_some()) {
        let field = if o.height.is_some() {
            "height"
        } else {
            "length"
        };
        return Err(bad(
            field,
            "rect says how large everything is already".into(),
        ));
    }
    if o.rect.is_some() && (o.horizon.is_some() || !o.upright.is_empty()) {
        let field = if o.horizon.is_some() {
            "horizon"
        } else {
            "upright"
        };
        return Err(bad(field, "rect says what is up already".into()));
    }
    if o.length.is_some() && o.height.is_some() {
        return Err(bad("length", "send height or length, not both".into()));
    }

    let asset = scene.textures[&o.texture].clone();
    let film = asset.film.as_ref();
    let from = film.map_or(0, |f| f.from);
    let fps = frames_per_second(scene);
    let count = film.map_or(1, |f| f.stills.len());
    let whole = film.and_then(|f| f.stills.last()).map_or(0.0, |s| s.2);
    let still_at = |frame: i64| {
        let t = (frame - from) as f64 / fps;
        film.map_or(0, |f| {
            f.stills.partition_point(|s| s.2 <= t + 1e-6).min(count - 1)
        })
    };
    let frames = ((whole * fps - 1e-6).ceil() as i64).max(1);
    let frame = o.frame.unwrap_or(from);
    if count > 1 && !(from..from + frames).contains(&frame) {
        let m = format!("the film goes from frame {from} to {}", from + frames - 1);
        return Err(bad("frame", m));
    }
    let hint = still_at(frame);
    let wrong = |m: String| {
        bad("texture", m).with_hint(
            "It takes one shot without cuts in which most of what is seen stands still, sharp and \
             with some detail.",
        )
    };
    let mut all = seen(&asset, lens.map(tracking::long_of)).map_err(wrong)?;
    let (wide, high) = (all.wide, all.high);
    let seen_at = |v: DVec2| {
        let px = DVec2::new(v.x * wide, v.y * high);
        tracking::centred(px, wide, high)
    };

    // What the user said about one picture.
    let rect = match &o.rect {
        None => None,
        Some(r) => {
            for (k, v) in r.size.iter().enumerate() {
                between(&format!("rect/size/{k}"), Some(*v), 0.001, 10_000.0)?;
            }
            let mut at = [DVec2::ZERO; 4];
            for (k, c) in r.corners.iter().enumerate() {
                at[k] = seen_at(look(&format!("rect/corners/{k}"), *c)?);
            }
            let turn = |k: usize| {
                let (a, b, c) = (at[k], at[(k + 1) % 4], at[(k + 2) % 4]);
                (b - a).perp_dot(c - b)
            };
            let turns = [0, 1, 2, 3].map(turn);
            if turns.iter().any(|t| *t < 1e-5) {
                let m = "are not in the order near left, near right, far right, far left \
                         (upright: bottom left, bottom right, top right, top left)";
                return Err(bad("rect/corners", m.into()));
            }
            let [w, d] = [r.size[0] / 2.0, r.size[1]];
            let (real, front) = if r.upright == Some(true) {
                let real = [[-w, 0.0], [w, 0.0], [w, d], [-w, d]];
                (real.map(|v| DVec3::new(v[0], v[1], 0.0)), DVec3::Z)
            } else {
                let d = d / 2.0;
                let real = [[-w, d], [w, d], [w, -d], [-w, -d]];
                (real.map(|v| DVec3::new(v[0], 0.0, v[1])), DVec3::Y)
            };
            Some((real, at, front))
        }
    };
    // A camera that stands still shows nothing of its lens; a rectangle does.
    let start = all.solved.poses[0].turn;
    let turned = all.solved.poses.iter().map(|q| q.turn.angle_between(start));
    let stands = all.solved.turning && turned.fold(0.0, f64::max) < 0.05;
    let mut unsure = stands && lens.is_none();
    if unsure {
        let long = match &rect {
            Some((real, at, front)) => {
                unsure = false;
                from_rect(real, at, *front, None).1
            }
            None => tracking::long_of(45.0),
        };
        if count > 1 {
            all = seen(&asset, Some(long)).map_err(wrong)?;
        } else {
            let mut one = all.solved.clone();
            one.long = long;
            all = Arc::new(Seen {
                wide,
                high,
                solved: one,
                trails: Vec::new(),
            });
        }
    }
    let solved = &all.solved;
    let long = solved.long;
    let own = solved.poses[hint];
    let turning = solved.turning;
    let points: Vec<DVec3> = solved.points.iter().map(|v| v.1).collect();
    let eyes: Vec<DVec3> = solved.poses.iter().map(|q| q.eye).collect();
    // Points in the picture that the user speaks of.
    let here: Vec<(DVec2, DVec3)> = solved
        .points
        .iter()
        .filter(|_| !turning)
        .filter_map(|(t, x)| Some((all.point_at(*t, hint)?, *x)))
        .collect();

    let mut notes = Vec::new();
    let mut floor_said = String::new();
    let mut put = if let Some((real, at, front)) = &rect {
        let (pose, _, miss) = from_rect(real, at, *front, Some(long));
        if miss > 0.08 {
            let m = format!(
                "no camera sees a rectangle of that size with these corners (they are {:.0} % of the picture's height off)",
                miss * 100.0
            );
            return Err(bad("rect/corners", m)
                .with_hint("Are size and order right: left to right first, then near to far?"));
        }
        if miss > 0.015 {
            ch.warnings.push(format!(
                "camera.track: the corners of rect fit only to {:.1} % of the picture's height; look at them again",
                miss * 100.0
            ));
        }
        let mut by = 1.0;
        if !turning {
            // The rectangle's plane is known in the scene, and in the film's space by its points.
            let mid = at.iter().sum::<DVec2>() / 4.0;
            let inside = |q: DVec2| {
                (0..4).all(|k| {
                    let (a, b) = (
                        mid + (at[k] - mid) * 1.3,
                        mid + (at[(k + 1) % 4] - mid) * 1.3,
                    );
                    (b - a).perp_dot(q - a) > 0.0
                })
            };
            let mut ratios: Vec<f64> = here
                .iter()
                .filter(|(q, _)| inside(*q))
                .filter_map(|(q, x)| {
                    let way = pose.ray(*q, long);
                    let far = (real[0] - pose.eye).dot(*front) / way.dot(*front);
                    (far > 0.0).then_some(far / x.distance(own.eye))
                })
                .collect();
            ratios.sort_by(f64::total_cmp);
            if ratios.len() < 4 {
                let m = "too few points could be followed on it to know its distance: choose something with more detail, or another frame";
                return Err(bad("rect", m.into()));
            }
            by = ratios[ratios.len() / 2];
        }
        floor_said.push_str("place and size from rect");
        Place {
            turn: (pose.turn.inverse() * own.turn).normalize(),
            by,
            from: own.eye,
            to: pose.eye,
        }
    } else {
        // What is up.
        let ups = solved.poses.iter().map(|q| q.turn.inverse() * DVec3::Y);
        let usual = ups.sum::<DVec3>().normalize_or(DVec3::Y);
        let (up, loose, known) = if let Some(h) = &o.horizon {
            let [a, b] = [look("horizon/0", h[0])?, look("horizon/1", h[1])?];
            if a.distance(b) < 0.05 {
                return Err(bad(
                    "horizon",
                    "the two places are too near each other".into(),
                ));
            }
            let n = own.ray(seen_at(a), long).cross(own.ray(seen_at(b), long));
            let n = n.normalize_or(usual);
            (if n.dot(usual) < 0.0 { -n } else { n }, 0.0, true)
        } else if !o.upright.is_empty() {
            let mut m = DMat3::ZERO;
            for (i, l) in o.upright.iter().enumerate() {
                let field = |k: usize| format!("upright/{i}/{k}");
                let [a, b] = [look(&field(0), l[0])?, look(&field(1), l[1])?];
                if a.distance(b) < 0.02 {
                    let m = "the line is too short to tell its direction";
                    return Err(bad(&format!("upright/{i}"), m.into()));
                }
                let n = own.ray(seen_at(a), long).cross(own.ray(seen_at(b), long));
                m += spread(std::iter::once(n.normalize_or_zero()));
            }
            // One line, or lines that all go through one place, leave room: as level as can be.
            let level = own.turn.inverse() * DVec3::X;
            m += spread(std::iter::once(level * 0.05));
            let up = tracking::axes(m)[0].1;
            (if up.dot(usual) < 0.0 { -up } else { up }, 0.0, true)
        } else {
            // People hold cameras level: what is to the right is at right angles to up.
            let rights = solved.poses.iter().map(|q| q.turn.inverse() * DVec3::X);
            let [(thin, a), (next, _), _] = tracking::axes(spread(rights));
            let sure = next > 0.03 * count as f64 && next > thin * 8.0;
            if sure {
                (if a.dot(usual) < 0.0 { -a } else { a }, 0.25, true)
            } else {
                (usual, 1.2, false)
            }
        };
        let flat = if turning {
            None
        } else {
            floor(&points, &eyes, up, loose)
        };
        let up = flat.map_or(up, |f| f.0);
        let turn = {
            let first = solved.poses[0];
            let ahead = first.turn.inverse() * DVec3::NEG_Z;
            let top = first.turn.inverse() * DVec3::Y;
            let along = |v: DVec3| v - up * v.dot(up);
            let ahead = if along(ahead).length() > 0.2 {
                along(ahead)
            } else {
                along(top)
            };
            let z = -ahead.normalize_or(up.any_orthonormal_vector());
            DQuat::from_mat3(&DMat3::from_cols(up.cross(z), up, z)).inverse()
        };
        let high = height.unwrap_or(1.5);
        let (by, to) = match flat {
            Some((n, d, on)) => {
                floor_said = format!("the floor is where {on} points lie flat");
                (high / (eyes[0].dot(n) - d), high)
            }
            None if turning => {
                if !known {
                    floor_said.push_str("what is up was guessed (the picture is level)");
                    ch.warnings.push(
                        "camera.track: the camera does not go anywhere, so the floor cannot be seen from its motion: how far it looks up or down is a guess. Send `rect` (four corners of something of known size), or `horizon` or `upright`".into(),
                    );
                } else {
                    floor_said.push_str("the floor is taken to be level");
                }
                (1.0, high)
            }
            None => {
                let mut far: Vec<f64> = points.iter().map(|x| x.distance(eyes[0])).collect();
                far.sort_by(f64::total_cmp);
                floor_said.push_str("no floor was found: its height and all sizes are a guess");
                ch.warnings.push(
                    "camera.track: no floor was found among the points, so size and height are a guess. Send `rect`, or `length` with `horizon` or `upright`".into(),
                );
                (
                    4.0 / far.get(far.len() / 2).map_or(1.0, |v| v.max(1e-9)),
                    high,
                )
            }
        };
        Place {
            turn,
            by,
            from: eyes[0],
            to: DVec3::new(0.0, to, 0.0),
        }
    };
    let scale = |put: &mut Place, by: f64| {
        put.by *= by;
        put.to *= by;
    };
    let shown_now = |put: &Place| -> Vec<(DVec2, DVec3)> {
        here.iter().map(|(q, x)| (*q, put.point(*x))).collect()
    };
    if let Some(l) = &o.length {
        between("length/metres", Some(l.metres), 0.001, 10_000.0)?;
        let (pose, near) = (put.pose(&own), shown_now(&put));
        let mut ends = [DVec3::ZERO; 2];
        for (end, (field, v)) in ends.iter_mut().zip([("from", l.from), ("to", l.to)]) {
            let field = format!("length/{field}");
            let at = seen_at(look(&field, v)?);
            let Some((x, _)) = place(&pose, long, at, &near) else {
                return Err(bad(&field, "nothing is known of what is there: neither the floor nor a point that could be followed".into()));
            };
            *end = x;
        }
        let far = ends[0].distance(ends[1]);
        if far < 1e-6 {
            return Err(bad("length", "both ends are at the same place".into()));
        }
        scale(&mut put, l.metres / far);
        floor_said.push_str(", size from length");
    } else if rect.is_none() {
        floor_said.push_str(&format!(
            ", size from height {:.2} m",
            height.unwrap_or(1.5)
        ));
    }
    if rect.is_none() {
        // The origin is where the first picture's middle meets the floor.
        let first = put.pose(&solved.poses[0]);
        let ahead = first.turn.inverse() * DVec3::NEG_Z;
        let hit = on_floor(first.eye, ahead).filter(|x| x.distance(first.eye) < first.eye.y * 12.0);
        let hit = hit.unwrap_or_else(|| {
            let flat = DVec3::new(ahead.x, 0.0, ahead.z).normalize_or(DVec3::NEG_Z);
            first.eye.with_y(0.0) + flat * first.eye.y * 3.0
        });
        put.to -= hit.with_y(0.0);
    }

    // The camera.
    let fov = tracking::fov_of(long).clamp(1.0, 170.0);
    let as_key = |still: usize, ticks: i64| {
        let q = put.pose(&solved.poses[still]);
        let ahead = q.turn.inverse() * DVec3::NEG_Z;
        let far = on_floor(q.eye, ahead).map_or(5.0, |x| x.distance(q.eye));
        CameraKey {
            ticks,
            eye: q.eye.to_array(),
            target: (q.eye + ahead * far.clamp(0.5, 20.0)).to_array(),
            vertical_fov_deg: fov,
            ortho_height: None,
            up: Some((q.turn.inverse() * DVec3::Y).to_array()),
        }
    };
    let first = as_key(0, 0);
    let mut moves: Vec<CameraKey> = Vec::new();
    if count > 1 {
        moves.extend((0..frames).map(|f| as_key(still_at(from + f), (from + f) * TICKS_PER_FRAME)));
    }
    if first
        .eye
        .iter()
        .chain(&first.target)
        .any(|v| !v.is_finite() || v.abs() > 1e6)
    {
        return Err(wrong("the camera's way makes no sense".into()));
    }
    let camera = Camera {
        eye: first.eye,
        target: first.target,
        up: first.up.unwrap_or([0.0, 1.0, 0.0]),
        vertical_fov_deg: fov,
        ortho_height: None,
        near: DEFAULT_NEAR,
        far: DEFAULT_FAR,
        even: !moves.is_empty(),
        gentle: false,
        filmed: true,
        shift: [0.0; 2],
        upright: false,
        moves,
    };

    let went: f64 = eyes.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() * put.by;
    let way = match (count, turning) {
        (1, _) => "from one photo".to_owned(),
        (_, true) if stands => "it stands still".to_owned(),
        (_, true) => "it stands and only turns".to_owned(),
        _ => format!("it goes {went:.2} m"),
    };
    let sharp = if count > 1 {
        let n = points.len();
        format!("; {n} points, usually {:.2} pixels off", solved.miss)
    } else {
        String::new()
    };
    let frames_said = if count > 1 {
        format!("frames {from} to {}, ", from + frames - 1)
    } else {
        String::new()
    };
    let lens_said = if unsure { " (a guess)" } else { "" };
    notes.push(format!(
        "{}: {frames_said}{way}; vertical_fov_deg {fov:.1}{lens_said}{sharp}; {floor_said}; first eye at [{:.2}, {:.2}, {:.2}]. Lay it over {} with compose, size in its shape {}:{}, layers [{{\"texture\":\"{}\"}}, {{\"camera\":\"{}\",\"transparent\":true,\"look\":{{\"ground\":true}}}}]",
        o.id,
        first.eye[0], first.eye[1], first.eye[2],
        if count > 1 { "the film" } else { "the photo" },
        asset.width, asset.height, o.texture, o.id,
    ));
    if solved.miss > 1.5 {
        ch.warnings.push(format!(
            "camera.track: points are usually {:.1} pixels off, so things may slide; is much of the picture moving by itself, or the lens a fisheye?",
            solved.miss
        ));
    }
    if !solved.guessed.is_empty() {
        let g: Vec<String> = solved
            .guessed
            .iter()
            .take(8)
            .map(ToString::to_string)
            .collect();
        ch.warnings.push(format!(
            "camera.track: {} pictures show too little to go by and were filled in from those beside them: {}",
            solved.guessed.len(),
            g.join(", ")
        ));
    }

    let (pose, near) = (put.pose(&own), shown_now(&put));
    for (name, v) in &o.marks {
        let field = format!("marks/{name}");
        let at = seen_at(look(&field, *v)?);
        let floor = o.marks_on == Some(p::MarksOn::Floor);
        let found = match floor {
            true => on_floor(pose.eye, pose.ray(at, long)).map(|x| (x, true)),
            false => place(&pose, long, at, &near),
        };
        let found = found.filter(|x| x.0.length() < 1e5);
        let Some((x, flat)) = found else {
            if floor {
                return Err(bad(
                    &field,
                    "is not on the floor: it is above the horizon".into(),
                ));
            }
            return Err(bad(&field, "nothing is known of what is there: neither the floor nor a point that could be followed".into()));
        };
        let on = match flat {
            true => "on the floor",
            false if o.marks_on.is_none() && x.y.abs() < 0.5 => {
                "on what is seen there (\"marks_on\":\"floor\" if that is the floor)"
            }
            false => "on what is seen there",
        };
        notes.push(format!(
            "{name} at [{:.3}, {:.3}, {:.3}], {on}",
            x.x, x.y, x.z
        ));
        let local = Trs {
            translation: x.to_array(),
            ..Trs::default()
        };
        if let Some(n) = scene.nodes.get_mut(name) {
            Arc::make_mut(n).local = local;
            ch.update(name);
            continue;
        }
        let node = Node {
            parent: None,
            children: Vec::new(),
            mesh: None,
            material: None,
            local,
            visible: true,
            skin: None,
            shapes: Default::default(),
            materials: Default::default(),
            whole: None,
            one: false,
        };
        scene.nodes.insert(name.clone(), Arc::new(node));
        attach(scene, name, None);
        ch.create(name);
    }
    if let Some((s, id)) = sun {
        let ray = |field: &str, v: [f64; 2]| -> Result<DVec3, ErrorInfo> {
            Ok(pose.ray(seen_at(look(field, v)?), long))
        };
        let floor = |field: &str, v: [f64; 2]| {
            on_floor(pose.eye, ray(field, v)?)
                .filter(|x| x.length() < 1e5)
                .ok_or_else(|| bad(field, "is not on the floor".into()))
        };
        let (foot, tip) = (floor("sun/foot", s.foot)?, floor("sun/tip", s.tip)?);
        // Where the way to its upper end passes the upright line through its foot.
        let way = ray("sun/top", s.top)?;
        let (flat, to) = (way.with_y(0.0), (foot - pose.eye).with_y(0.0));
        let far = to.dot(flat) / flat.length_squared().max(1e-12);
        let tall = pose.eye.y + way.y * far;
        let shade = (foot - tip).with_y(0.0);
        if tall <= 1e-3 || far <= 0.0 {
            let m = "is not above the foot: top is the upper end of what stands there";
            return Err(bad("sun/top", m.into()));
        }
        if shade.length() < 0.01 * tall {
            let m = "is at the foot itself: tip is where the shadow of the upper end is";
            return Err(bad("sun/tip", m.into()));
        }
        let up = tall.atan2(shade.length()).to_degrees();
        let around = shade.x.atan2(shade.z).to_degrees();
        notes.push(format!(
            "{id}: the sun is {up:.1} degrees high at azimuth_deg {around:.1}; what throws the shadow is {tall:.2} m tall"
        ));
        scene.values.retain(|k, _| k.0 != id);
        let there = scene.lights.contains_key(&id);
        let light = Arc::new(sun_light(up, around, true));
        scene.lights.insert(id.clone(), light);
        if there {
            ch.update(&id);
        } else {
            ch.create(&id);
        }
    }
    ch.notes.extend(notes);
    scene.cameras.insert(o.id.clone(), Arc::new(camera));
    if existed {
        ch.update(&o.id);
    } else {
        ch.create(&o.id);
    }
    Ok(())
}
