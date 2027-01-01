//! Lights and materials that change over time, as animation channels of a GLB
//! (`KHR_animation_pointer`; lights that move get ordinary ones).

use engine3d_scene::model::{Kind, Light, Material};
use engine3d_scene::{Scene, TICKS_PER_FRAME};
use glam::DQuat;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Most moments of one light or material.
const MOST: usize = 20_000;

pub struct Channel {
    pub target: Value,
    pub kind: &'static str,
    pub width: usize,
    pub times: Vec<f32>,
    pub values: Vec<f32>,
    pub step: bool,
}

/// A material with everything it has at some time: what the file must make room for.
pub fn widest(scene: &Scene, id: &str) -> Option<Material> {
    let (ticks, _) = moments(scene, id)?;
    let all = ticks
        .iter()
        .filter_map(|t| scene.material_at(id, *t as f64));
    all.reduce(|mut a, b| {
        a.emissive = [0, 1, 2].map(|k| a.emissive[k].max(b.emissive[k]));
        a.transmission = a.transmission.max(b.transmission);
        a.base_color[3] = a.base_color[3].min(b.base_color[3]);
        a
    })
}

/// Whether the pictures of a material move over it.
pub fn pictures_move(scene: &Scene, id: &str) -> bool {
    let has = |m: &Material| !m.textures.is_empty();
    scene.materials.get(id).is_some_and(|m| has(m))
        && scene.changing(id).any(|(n, _)| n.starts_with("texture_"))
}

/// The moments that say how something changes, and whether it jumps between them.
fn moments(scene: &Scene, id: &str) -> Option<(Vec<i64>, bool)> {
    let jumps = |t: &engine3d_scene::model::Track| {
        t.interpolation == engine3d_protocol::Interpolation::Step
    };
    let step = scene.changing(id).all(|(_, t)| jumps(t));
    let mut ticks: BTreeSet<i64> = BTreeSet::new();
    for (name, t) in scene.changing(id) {
        let own = t.keys.iter().map(|k| k.0);
        ticks.extend(own.clone().filter(|t| *t > 0));
        // The time of a file starts at 0.
        ticks.extend(own.clone().find(|t| *t <= 0).map(|_| 0));
        if jumps(t) && !step {
            ticks.extend(own.clone().map(|t| t - 1).filter(|t| *t >= 0));
        }
        // These do not run straight from key to key.
        let bent = matches!(
            name,
            "elevation_deg" | "azimuth_deg" | "direction" | "texture_turn_deg"
        );
        if bent && !jumps(t) {
            let (a, b) = (own.clone().next()?.max(0), own.clone().next_back()?);
            let every = ((b - a) / MOST as i64).max(TICKS_PER_FRAME);
            ticks.extend((a..b).step_by(every as usize));
        }
    }
    (!ticks.is_empty()).then(|| (ticks.into_iter().collect(), step))
}

/// How much of a light's colour belongs to its strength: files have colours up to 1.
pub fn over(l: &Light) -> f64 {
    l.color().into_iter().fold(1.0, f64::max)
}

/// Brightness as the file has it: lux, or candela.
fn strength(l: &Light) -> f64 {
    let pi = std::f64::consts::PI;
    match l {
        Light::Directional { lux, .. } => *lux,
        Light::Area { lumens, .. } => lumens / pi,
        _ => l.brightness() / (4.0 * pi),
    }
}

/// `lights` and `materials` are their places in the file, `nodes` those of the lights' nodes,
/// `aimed` the lights whose turn is written elsewhere.
pub fn channels(
    scene: &Scene,
    aimed: &BTreeSet<&str>,
    lights: &BTreeMap<&str, usize>,
    nodes: &BTreeMap<&str, usize>,
    materials: &BTreeMap<&str, usize>,
    warnings: &mut Vec<String>,
) -> Vec<Channel> {
    let mut out = Vec::new();
    let mut lost: BTreeSet<String> = BTreeSet::new();
    let mut add = |target: Value, step: bool, keys: Vec<(i64, Vec<f64>)>| {
        let Some(first) = keys.first().map(|k| k.1.clone()) else {
            return;
        };
        if keys.iter().all(|k| k.1 == first) {
            return;
        }
        let mut c = Channel {
            target,
            kind: ["SCALAR", "VEC2", "VEC3", "VEC4"][first.len() - 1],
            width: first.len(),
            times: Vec::new(),
            values: Vec::new(),
            step,
        };
        for (t, v) in keys {
            let t = scene.ticks_to_seconds(t) as f32;
            // Closer together than the times of a file can tell.
            if c.times.last().is_some_and(|l| *l >= t) {
                c.values.truncate(c.values.len() - c.width);
            } else {
                c.times.push(t);
            }
            c.values.extend(v.iter().map(|v| *v as f32));
        }
        out.push(c);
    };
    let pointer = |p: String| json!({"path": "pointer", "extensions": {"KHR_animation_pointer": {"pointer": p}}});
    for id in scene.changers(Kind::Light) {
        let (Some(&at), Some(&node), Some((ticks, step))) =
            (lights.get(id), nodes.get(id), moments(scene, id))
        else {
            continue;
        };
        let over = scene.lights.get(id).map_or(1.0, |l| over(l));
        let all: Vec<(i64, Light)> = ticks
            .into_iter()
            .filter_map(|t| Some((t, scene.light_at(id, t as f64)?)))
            .collect();
        let keys = |of: &dyn Fn(&Light) -> Vec<f64>| -> Vec<(i64, Vec<f64>)> {
            all.iter().map(|(t, l)| (*t, of(l))).collect()
        };
        let base = format!("/extensions/KHR_lights_punctual/lights/{at}");
        add(
            pointer(format!("{base}/intensity")),
            step,
            keys(&|l| vec![strength(l) * over]),
        );
        add(
            pointer(format!("{base}/color")),
            step,
            keys(&|l| l.color().map(|c| c / over).to_vec()),
        );
        if !aimed.contains(id) {
            let place = keys(&|l| l.position().unwrap_or_default().to_vec());
            add(json!({"node": node, "path": "translation"}), step, place);
            let mut turn = keys(&|l| l.rotation().to_array().to_vec());
            for i in 1..turn.len() {
                let (a, b) = (
                    DQuat::from_slice(&turn[i - 1].1),
                    DQuat::from_slice(&turn[i].1),
                );
                if a.dot(b) < 0.0 {
                    turn[i].1.iter_mut().for_each(|v| *v = -*v);
                }
            }
            add(json!({"node": node, "path": "rotation"}), step, turn);
        }
        for (name, _) in scene.changing(id) {
            if matches!(name, "range" | "radius" | "angle_deg" | "blend" | "size") {
                lost.insert(format!("{id}.{name}"));
            }
        }
    }
    for id in scene.changers(Kind::Material) {
        let (Some(&at), Some((ticks, step)), Some(wide)) =
            (materials.get(id), moments(scene, id), widest(scene, id))
        else {
            continue;
        };
        let all: Vec<(i64, Material)> = ticks
            .into_iter()
            .filter_map(|t| Some((t, scene.material_at(id, t as f64)?)))
            .collect();
        let keys = |of: &dyn Fn(&Material) -> Vec<f64>| -> Vec<(i64, Vec<f64>)> {
            all.iter().map(|(t, m)| (*t, of(m))).collect()
        };
        let base = format!("/materials/{at}");
        let pbr = format!("{base}/pbrMetallicRoughness");
        let glow = wide.emissive.iter().copied().fold(1.0, f64::max);
        let glass = format!("{base}/extensions/KHR_materials_transmission/transmissionFactor");
        for (p, k) in [
            (
                format!("{pbr}/baseColorFactor"),
                keys(&|m| m.base_color.to_vec()),
            ),
            (format!("{pbr}/metallicFactor"), keys(&|m| vec![m.metallic])),
            (
                format!("{pbr}/roughnessFactor"),
                keys(&|m| vec![m.roughness]),
            ),
            (
                format!("{base}/emissiveFactor"),
                keys(&|m| m.emissive.map(|e| e / glow).to_vec()),
            ),
            (glass, keys(&|m| vec![m.transmission])),
        ] {
            add(pointer(p), step, k);
        }
        if pictures_move(scene, id) {
            for slot in wide.textures.keys() {
                let Some(slot) = (match slot.as_str() {
                    "base_color" => Some("pbrMetallicRoughness/baseColorTexture"),
                    "metallic_roughness" => Some("pbrMetallicRoughness/metallicRoughnessTexture"),
                    "normal" => Some("normalTexture"),
                    "occlusion" => Some("occlusionTexture"),
                    "emissive" => Some("emissiveTexture"),
                    _ => None,
                }) else {
                    continue;
                };
                let base = format!("{base}/{slot}/extensions/KHR_texture_transform");
                for (part, k) in [
                    ("offset", keys(&|m| m.place.to_gltf().0.to_vec())),
                    ("rotation", keys(&|m| vec![m.place.to_gltf().1])),
                    ("scale", keys(&|m| m.place.to_gltf().2.to_vec())),
                ] {
                    add(pointer(format!("{base}/{part}")), step, k);
                }
            }
        }
        for (name, _) in scene.changing(id) {
            if matches!(
                name,
                "ior"
                    | "coat"
                    | "coat_roughness"
                    | "sheen"
                    | "sheen_roughness"
                    | "iridescence"
                    | "film_nm"
                    | "film_ior"
                    | "dispersion"
            ) {
                lost.insert(format!("{id}.{name}"));
            }
        }
    }
    if !lost.is_empty() {
        let lost: Vec<String> = lost.into_iter().collect();
        warnings.push(format!(
            "these change over time here, but not in the file: {}",
            lost.join(", ")
        ));
    }
    out
}
