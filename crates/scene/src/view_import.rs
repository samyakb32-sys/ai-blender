//! Cameras and lights out of an imported file.

use crate::model::{Camera, CameraKey, Light, Scene, Track, TICKS_PER_FRAME};
use crate::ops::{MAX_TRACK_KEYS, MAX_VALUE};
use engine3d_import::document::{Document, GLightKind, GTarget};
use engine3d_protocol::Interpolation;
use glam::{DMat4, DVec3};

/// Most frames of a camera's way that are read.
const MOST_FRAMES: i64 = 10_000;

/// Nodes that hold a camera or light and nothing else: they need no node in the scene.
pub fn only_views(doc: &Document) -> Vec<bool> {
    let mut out: Vec<bool> = doc
        .nodes
        .iter()
        .map(|n| {
            (n.camera.is_some() || n.light.is_some()) && n.mesh.is_none() && n.children.is_empty()
        })
        .collect();
    for j in doc.skins.iter().flat_map(|s| &s.joints) {
        out[*j] = false;
    }
    out
}

/// Where a view looks from, and which way.
fn aim(m: &DMat4) -> Option<(DVec3, DVec3, DVec3)> {
    let eye = m.w_axis.truncate();
    let ahead = -m.z_axis.truncate();
    let up = m.y_axis.truncate();
    let fine = eye.is_finite() && eye.abs().max_element() <= MAX_VALUE;
    let ahead = ahead.try_normalize()?;
    fine.then(|| (eye, ahead, up.normalize_or(DVec3::Y)))
}

/// First and last frame of a file's animation, and frames per second.
fn span(scene: &Scene, doc: &Document) -> Option<(i64, i64, f64)> {
    let times = doc.animations.first()?.channels.iter();
    let times = times.flat_map(|c| [c.times.first(), c.times.last()]);
    let (mut a, mut b) = (f64::MAX, f64::MIN);
    for t in times.flatten().filter(|t| t.is_finite()) {
        (a, b) = (a.min(*t), b.max(*t));
    }
    let rate = f64::from(scene.fps.0) / f64::from(scene.fps.1.max(1));
    let first = (a * rate).round().clamp(-1e12, 1e12) as i64;
    let last = (b * rate).round().clamp(-1e12, 1e12) as i64;
    Some((first, last.min(first.saturating_add(MOST_FRAMES)), rate))
}

/// The way of a light through the file's animation: tracks of its place and direction.
pub fn light_way(
    scene: &Scene,
    doc: &Document,
    node: usize,
    under: &DMat4,
    light: &Light,
) -> Vec<(&'static str, Track)> {
    let Some((first, last, rate)) = span(scene, doc).filter(|_| doc.moving().contains(&node))
    else {
        return Vec::new();
    };
    let (mut place, mut way) = (Vec::new(), Vec::new());
    for f in first..=last {
        let worlds = doc.worlds(&doc.places(Some(f as f64 / rate)));
        if let Some((eye, ahead, _)) = aim(&(*under * worlds[node])) {
            place.push((f * TICKS_PER_FRAME, eye.to_array().to_vec()));
            way.push((f * TICKS_PER_FRAME, ahead.to_array().to_vec()));
        }
    }
    let has = |name: &str| light.fields().iter().any(|f| f.name == name);
    [("position", place), ("direction", way)]
        .into_iter()
        .filter(|(name, keys)| {
            let first = keys.first().map(|k| k.1.clone()).unwrap_or_default();
            let off = |v: &[f64]| v.iter().zip(&first).any(|(a, b)| (a - b).abs() > 1e-6);
            has(name) && keys.iter().any(|k| off(&k.1))
        })
        .map(|(name, keys)| {
            let interpolation = Interpolation::Linear;
            let keys = thinned(keys);
            (
                name,
                Track {
                    interpolation,
                    keys,
                },
            )
        })
        .collect()
}

/// Without the keys that lie on the straight line between their neighbours.
fn thinned(keys: Vec<(i64, Vec<f64>)>) -> Vec<(i64, Vec<f64>)> {
    let mut kept: Vec<(i64, Vec<f64>)> = Vec::new();
    for (i, (t, v)) in keys.iter().enumerate() {
        let next = keys.get(i + 1);
        let along = kept.last().zip(next).is_some_and(|(a, b)| {
            let u = (t - a.0) as f64 / (b.0 - a.0) as f64;
            let ends = a.1.iter().zip(&b.1);
            ends.zip(v)
                .all(|((a, b), v)| (a + (b - a) * u - v).abs() <= 1e-7 * (1.0 + v.abs()))
        });
        if !along {
            kept.push((*t, v.clone()));
        }
    }
    kept
}

/// Tracks of what a file changes about one light or material over time.
pub fn changes(scene: &Scene, doc: &Document, on: GTarget) -> Vec<(&'static str, Track)> {
    let rate = f64::from(scene.fps.0) / f64::from(scene.fps.1.max(1));
    let all = doc.animations.first().map_or(&[][..], |a| &a.changes);
    let mut out = Vec::new();
    for c in all.iter().filter(|c| c.on == on) {
        let sun = matches!(on, GTarget::Light(i)
            if matches!(doc.lights[i].kind, GLightKind::Directional { .. }));
        let name = match c.what {
            "brightness" if sun => "lux",
            "brightness" => "lumens",
            name => name,
        };
        let (least, most) = match name {
            "lux" | "lumens" | "color" | "emissive" => (0.0, MAX_VALUE),
            "texture_turn_deg" => (-MAX_VALUE, MAX_VALUE),
            "texture_scale" | "texture_offset" => {
                (-crate::values::MOST_TILES, crate::values::MOST_TILES)
            }
            _ => (0.0, 1.0),
        };
        let fine = |t: &f64| t.is_finite() && t.abs() <= 1e9;
        if c.by.times.len() > MAX_TRACK_KEYS
            || !c.by.times.iter().all(fine)
            || !c.by.values.iter().flatten().all(|v| v.is_finite())
        {
            continue;
        }
        let mut keys: Vec<(i64, Vec<f64>)> = Vec::with_capacity(c.by.times.len());
        for (t, v) in c.by.times.iter().zip(&c.by.values) {
            let tick = (t * rate * TICKS_PER_FRAME as f64).round() as i64;
            let v = v.iter().map(|v| v.clamp(least, most)).collect();
            match keys.last_mut() {
                Some(last) if last.0 == tick => last.1 = v,
                _ => keys.push((tick, v)),
            }
        }
        let interpolation = if c.by.step {
            Interpolation::Step
        } else {
            Interpolation::Linear
        };
        out.push((
            name,
            Track {
                interpolation,
                keys,
            },
        ));
    }
    out
}

/// Where the pictures of a material lie, within what there can be.
pub fn place(p: &crate::model::UvPlace) -> crate::model::UvPlace {
    let most = crate::values::MOST_TILES;
    let all = [p.scale, p.offset, [p.turn_deg; 2]];
    if !all.iter().flatten().all(|v| v.is_finite()) || p.turn_deg.abs() > MAX_VALUE {
        return Default::default();
    }
    crate::model::UvPlace {
        scale: p.scale.map(|v| v.clamp(-most, most)),
        offset: p.offset.map(|v| if v.abs() > most { v % 1.0 } else { v }),
        ..*p
    }
}

/// The camera of a node, with its way through the file's animation. `under` is the world
/// matrix of the node the file is put below.
pub fn camera(scene: &Scene, doc: &Document, node: usize, under: &DMat4) -> Option<Camera> {
    let lens = &doc.cameras[doc.nodes[node].camera?];
    let world = |time: Option<f64>| {
        let worlds = doc.worlds(&doc.places(time));
        aim(&(*under * worlds[node]))
    };
    let (eye, ahead, up) = world(None)?;
    // A picture without perspective is as much larger as what it shows.
    let size = under.transform_vector3(DVec3::Y).length();
    let or = |v: f64, or: f64| if v.is_finite() { v } else { or };
    let mut near = or(lens.near, 0.05).clamp(1e-6, 1e9);
    if lens.ortho_height.is_some() && near <= 1e-3 {
        near = 0.0;
    }
    let mut cam = Camera {
        eye: eye.to_array(),
        target: (eye + ahead).to_array(),
        // Straight up, unless it is rolled or looks along it.
        up: if up.dot(DVec3::Y) > 0.0
            && ahead.cross(DVec3::Y).dot(up).abs() < 1e-4
            && ahead.cross(DVec3::Y).length() > 1e-3
        {
            [0.0, 1.0, 0.0]
        } else {
            up.to_array()
        },
        vertical_fov_deg: or(lens.fov_y_deg, 40.0).clamp(0.1, 179.0),
        ortho_height: lens
            .ortho_height
            .map(|v| or(v * size, 1.0).clamp(1e-6, 1e9)),
        near,
        far: or(lens.far, 1000.0).clamp((near * 2.0).max(1e-3), MAX_VALUE),
        moves: Vec::new(),
        even: false,
        gentle: false,
        filmed: false,
        shift: lens.shift.map(|v| or(v, 0.0).clamp(-10.0, 10.0)),
        upright: false,
    };
    // Its way, frame by frame, if it or anything above it moves.
    if !doc.moving().contains(&node) {
        return Some(cam);
    }
    let (first, last, rate) = span(scene, doc)?;
    for f in first..=last {
        let Some((eye, ahead, _)) = world(Some(f as f64 / rate)) else {
            continue;
        };
        cam.moves.push(CameraKey {
            ticks: f * TICKS_PER_FRAME,
            eye: eye.to_array(),
            target: (eye + ahead).to_array(),
            vertical_fov_deg: cam.vertical_fov_deg,
            ortho_height: cam.ortho_height,
            up: None,
        });
    }
    // Straight on between keys that all lie on one line in time.
    let near = |a: [f64; 3], b: [f64; 3]| {
        DVec3::from_array(a).distance(DVec3::from_array(b)) <= 1e-7 * (1.0 + eye.length())
    };
    let mut kept: Vec<CameraKey> = Vec::new();
    for (i, k) in cam.moves.iter().enumerate() {
        let next = cam.moves.get(i + 1);
        let along = kept.last().zip(next).is_some_and(|(a, b)| {
            let u = (k.ticks - a.ticks) as f64 / (b.ticks - a.ticks) as f64;
            let mid = |a: [f64; 3], b: [f64; 3]| {
                DVec3::from_array(a)
                    .lerp(DVec3::from_array(b), u)
                    .to_array()
            };
            near(mid(a.eye, b.eye), k.eye) && near(mid(a.target, b.target), k.target)
        });
        if !along {
            kept.push(k.clone());
        }
    }
    let still = kept
        .iter()
        .all(|k| near(k.eye, kept[0].eye) && near(k.target, kept[0].target));
    cam.moves = if still { Vec::new() } else { kept };
    cam.even = !cam.moves.is_empty();
    Some(cam)
}

/// The light of a node, where it stands at rest.
pub fn light(doc: &Document, node: usize, world: &DMat4) -> Option<Light> {
    let l = &doc.lights[doc.nodes[node].light?];
    let (eye, ahead, up) = aim(world)?;
    let fine = |v: f64, most: f64| {
        if v.is_finite() {
            v.clamp(0.0, most)
        } else {
            0.0
        }
    };
    let color = l.color.map(|c| fine(c, MAX_VALUE));
    let some = |v: Option<f64>| v.filter(|v| *v > 0.0 && *v <= MAX_VALUE);
    let (position, direction) = (eye.to_array(), ahead.to_array());
    let (range, radius, shadows) = (some(l.range), some(l.radius), l.shadows);
    Some(match l.kind {
        GLightKind::Directional { lux } => Light::Directional {
            direction,
            lux: fine(lux, MAX_VALUE),
            color,
            shadows,
            moon: None,
        },
        GLightKind::Point { lumens } => Light::Point {
            position,
            lumens: fine(lumens, MAX_VALUE),
            color,
            range,
            radius,
            profile: None,
            turn: None,
            shadows,
        },
        GLightKind::Spot {
            lumens,
            angle_deg,
            blend,
        } => Light::Spot {
            position,
            direction,
            lumens: fine(lumens, MAX_VALUE),
            color,
            range,
            radius,
            angle_deg: fine(angle_deg, 179.0).max(0.1),
            blend: fine(blend, 1.0),
            shadows,
        },
        GLightKind::Area { lumens, size } => {
            let mut light = Light::Area {
                position,
                direction,
                size: size.map(|s| fine(s, 1e6).max(1e-4)),
                roll_deg: 0.0,
                lumens: fine(lumens, MAX_VALUE),
                color,
                shadows,
                unseen: false,
            };
            // How far it is turned from where it would stand by itself.
            let own = light.rotation() * DVec3::Y;
            let roll = own.angle_between(up).to_degrees();
            let way = own.cross(up).dot(-ahead);
            if let Light::Area { roll_deg, .. } = &mut light {
                if roll > 1e-4 && roll.is_finite() {
                    *roll_deg = if way < 0.0 { -roll } else { roll };
                }
            }
            light
        }
    })
}
