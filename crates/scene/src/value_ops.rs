//! `value.animate`: lights and materials that change over time.

use super::ease::{self, Keys};
use super::{suggest, Changes, Ctx, MAX_FRAME, MAX_TRACK_KEYS};
use crate::model::{Kind, Material, Scene, Track, TICKS_PER_FRAME};
use crate::values::Field;
use engine3d_protocol::{self as p, Ease, ErrorCode, ErrorInfo, Interpolation, Level};
use std::sync::Arc;

pub(super) fn value_animate(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::ValueAnimate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let light = scene.lights.get(&o.id).cloned();
    let fields = match (&light, scene.materials.contains_key(&o.id)) {
        (Some(l), _) => l.fields(),
        (None, true) => Material::fields(),
        _ => return Err(neither(scene, cx, &o.id)),
    };
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.id);
    if o.keys.is_empty() && o.flicker.is_none() {
        let known: Vec<&str> = fields.iter().map(|f| f.name).collect();
        let m = format!(
            "say what changes, for example keys: {{\"{}\": [[0,...],[30,...]]}}",
            known[0]
        );
        return Err(bad("keys", m).with_hint(format!("'{}' has {}.", o.id, known.join(", "))));
    }
    let way = o.interpolation.unwrap_or(Ease::Linear);
    if way == Ease::Slerp {
        let m = "slerp applies to rotation tracks only".to_owned();
        return Err(bad("interpolation", m));
    }
    for (name, list) in &o.keys {
        let at = format!("keys/{name}");
        // Where it points at, for one that stays where it is.
        let aimed = light
            .as_ref()
            .and_then(|l| l.aim())
            .filter(|_| name == "target");
        if let Some((from, _)) = aimed {
            let slot = |f: &str| (o.id.clone(), f.to_owned());
            if o.keys.contains_key("position") || scene.values.contains_key(&slot("position")) {
                let m = format!("'{}' moves; give direction instead of target", o.id);
                return Err(bad(&at, m));
            }
            let mut keys = list.clone();
            for (i, k) in keys.iter_mut().enumerate() {
                if let Level::Some(v) = &mut k.1 {
                    for (v, f) in v.iter_mut().zip(from) {
                        *v -= f;
                    }
                    if v.iter().all(|v| v.abs() < 1e-9) {
                        let m = "the target is where the light is".to_owned();
                        return Err(bad(&format!("{at}/{i}/1"), m));
                    }
                }
            }
            let turned = p::ValueAnimate {
                keys: [("direction".to_owned(), keys)].into(),
                flicker: None,
                ..o.clone()
            };
            value_animate(scene, cx, &turned, ch).map_err(|mut e| {
                e.path = e.path.map(|p| p.replace("keys/direction", "keys/target"));
                e
            })?;
            continue;
        }
        let Some(field) = fields.iter().find(|f| f.name == name) else {
            let what = if light.is_some() { "light" } else { "material" };
            let m = format!("the {what} '{}' has no '{name}' that can change", o.id);
            let known: Vec<&str> = fields.iter().map(|f| f.name).collect();
            let mut e = bad(&at, m).with_hint(format!("It has {}.", known.join(", ")));
            e.candidates = suggest(name, known);
            return Err(e);
        };
        let slot = (o.id.clone(), name.clone());
        if list.is_empty() {
            scene.values.remove(&slot);
            continue;
        }
        let keys = read(cx, &o.id, &at, field, list)?;
        let mut keys = ease::eased(cx, &at, keys, way, |_| 1)?;
        // Elastic and overshoot go beyond the keys; not beyond what there is.
        let [low, high] = field.range;
        for v in keys.iter_mut().flat_map(|k| &mut k.1) {
            *v = v.clamp(low, high);
        }
        let interpolation = ease::stored(way, false);
        let keys = ease::repeated(cx, keys, o.repeat, interpolation)?;
        scene.values.insert(
            slot,
            Arc::new(Track {
                interpolation,
                keys,
            }),
        );
    }
    if o.keys.keys().any(|k| k.starts_with("texture_")) {
        let bare = |m: &Arc<Material>| m.textures.is_empty();
        if scene.materials.get(&o.id).is_some_and(bare) {
            ch.warnings.push(format!(
                "value.animate: material '{}' has no picture to move yet; give it base_color_texture",
                o.id
            ));
        }
    }
    if let Some(f) = &o.flicker {
        flicker(scene, cx, &o.id, f)?;
    }
    ch.update(&o.id);
    Ok(())
}

fn neither(scene: &Scene, cx: &Ctx, id: &str) -> ErrorInfo {
    let e = |code, m: String| cx.err(code, "id", m).with_id(id);
    if let Some(kind) = scene.kind_of(id) {
        let hint = match kind {
            Kind::Node => "Move nodes with track.set or node.move, fade them with node.fade. For a colour or a glow name the material of the node.",
            Kind::Camera => "Move and zoom cameras with camera.move.",
            _ => "Name a light or a material.",
        };
        let m = format!("'{id}' is a {}, not a light or a material", kind.name());
        return e(ErrorCode::WrongKind, m).with_hint(hint);
    }
    let known = scene.lights.keys().chain(scene.materials.keys());
    let mut out = e(
        ErrorCode::UnknownId,
        format!("there is no light or material '{id}'"),
    );
    out.candidates = suggest(id, known.map(String::as_str));
    out
}

fn read(
    cx: &Ctx,
    id: &str,
    at: &str,
    field: &Field,
    list: &[(i64, Level)],
) -> Result<Keys, ErrorInfo> {
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(id);
    if list.len() > MAX_TRACK_KEYS {
        return Err(bad(at, format!("at most {MAX_TRACK_KEYS} keys")));
    }
    let mut keys: Keys = Vec::with_capacity(list.len());
    for (i, (frame, level)) in list.iter().enumerate() {
        let value = match level {
            // One number for a colour is a grey.
            Level::One(v)
                if matches!(field.name, "color" | "base_color" | "emissive" | "sheen") =>
            {
                let width = keys.first().map_or(3, |k: &(i64, Vec<f64>)| k.1.len());
                let mut grey = vec![*v; width];
                grey[3..].fill(1.0);
                grey
            }
            Level::One(v) if field.name == "texture_scale" => vec![*v; 2],
            Level::One(v) => vec![*v],
            Level::Some(v) => v.clone(),
        };
        let place = format!("{at}/{i}/1");
        let width = keys.first().map_or(value.len(), |k| k.1.len());
        if !field.width.contains(&value.len()) || value.len() != width {
            let n = if i > 0 { width } else { field.width[0] };
            let what = if n == 1 { "a number" } else { "a list of" };
            let n = if n == 1 {
                String::new()
            } else {
                format!(" {n}")
            };
            let m = format!("{} takes {what}{n}, got {}", field.name, value.len());
            return Err(bad(&place, m));
        }
        let [low, high] = field.range;
        if let Some(v) = value.iter().find(|v| !(low..=high).contains(*v)) {
            let m = format!("{} must be within {low}..{high}, got {v}", field.name);
            return Err(bad(&place, m));
        }
        if field.name == "direction" && value.iter().all(|v| v.abs() < 1e-9) {
            return Err(bad(&place, "a direction must not be zero".to_owned()));
        }
        if frame.abs() > MAX_FRAME || keys.last().is_some_and(|k| k.0 >= frame * TICKS_PER_FRAME) {
            let m = format!("key frames must rise, within -{MAX_FRAME}..{MAX_FRAME}");
            return Err(bad(&format!("{at}/{i}/0"), m));
        }
        keys.push((frame * TICKS_PER_FRAME, value));
    }
    Ok(keys)
}

/// A number from 0 to 1 for each step, the same for the same seed.
fn dice(seed: u64, i: u64) -> f64 {
    let mut z = (seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ i).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

fn flicker(scene: &mut Scene, cx: &Ctx, id: &str, f: &p::Flicker) -> Result<(), ErrorInfo> {
    let bad = |field: &str, m: &str| {
        cx.err(ErrorCode::InvalidValue, &format!("flicker/{field}"), m)
            .with_id(id)
    };
    let (from, to) = (f.from.unwrap_or(0), f.to);
    if from.abs() > MAX_FRAME || to.abs() > MAX_FRAME || to <= from {
        return Err(bad("to", "it must end after it starts"));
    }
    let amount = f.amount.unwrap_or(0.3);
    if !(0.0..=1.0).contains(&amount) {
        return Err(bad("amount", "amount goes from 0 (steady) to 1"));
    }
    let speed = f.speed.unwrap_or(8.0);
    if !(0.01..=1000.0).contains(&speed) {
        return Err(bad("speed", "speed is changes per second, 0.01 to 1000"));
    }
    let (name, level) = match (scene.lights.get(id), scene.materials.get(id)) {
        (Some(l), _) => {
            let lux = matches!(**l, crate::model::Light::Directional { .. });
            (if lux { "lux" } else { "lumens" }, vec![l.brightness()])
        }
        (_, Some(m)) => ("emissive", m.emissive.to_vec()),
        _ => return Ok(()),
    };
    if level.iter().all(|v| *v == 0.0) {
        let m = "there is no light here to waver: give the material an emissive colour, or the light some lumens";
        return Err(bad("amount", m));
    }
    let rate = f64::from(scene.fps.0) / f64::from(scene.fps.1.max(1));
    let step = ((rate / speed * TICKS_PER_FRAME as f64).round() as i64).max(1);
    let (start, end) = (from * TICKS_PER_FRAME, to * TICKS_PER_FRAME);
    let count = (end - start) / step;
    if count + 2 > MAX_TRACK_KEYS as i64 {
        return Err(bad(
            "to",
            "this makes too many keys: a shorter stretch or a lower speed",
        ));
    }
    let mut keys: Keys = vec![(start, level.clone())];
    for i in 1..=count {
        let t = start + i * step;
        if t >= end {
            break;
        }
        // Mostly near what it is, now and then far below: a flame ducks more than it leaps.
        let (a, b) = (
            dice(f.seed.unwrap_or(0), 2 * i as u64),
            dice(f.seed.unwrap_or(0), 2 * i as u64 + 1),
        );
        let off = if b < 0.65 { -a * a } else { 0.5 * a };
        keys.push((t, level.iter().map(|v| v * (1.0 + amount * off)).collect()));
    }
    keys.push((end, level));
    let track = Track {
        interpolation: Interpolation::Linear,
        keys,
    };
    let slot = (id.to_owned(), name.to_owned());
    scene.values.insert(slot, Arc::new(track));
    Ok(())
}
