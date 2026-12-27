//! Materials worked out by formula and baked into textures.

use super::super::{new_id, require, set_material_fields, Changes, Ctx, Look};
use super::physics_ops::invalid;
use super::positive;
use crate::model::{Kind, MeshAsset, Moves, Node, Scene, Skin, TextureAsset};
use engine3d_geometry::bake::{self, Kept, Texels};
use engine3d_geometry::expr::{self, Setting};
use engine3d_geometry::{onto, Mesh};
use engine3d_protocol::{self as p, ErrorInfo};
use glam::Vec3;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The texture slots, the end of each texture's name, and what goes in.
pub(super) type Slot = (&'static str, &'static str);
pub(super) const COLOR: Slot = ("base_color", "color");
pub(super) const SURFACE: Slot = ("metallic_roughness", "surface");
pub(super) const GLOW: Slot = ("emissive", "glow");
pub(super) const BUMPS: Slot = ("normal", "normal");

/// The mesh with other UVs. Its points, motion and shapes stay.
pub(super) fn with_uvs(old: &MeshAsset, mesh: Mesh) -> MeshAsset {
    match (&old.moves, &old.shapes) {
        (Some(m), _) => MeshAsset::moving(mesh, Moves::clone(m)),
        (_, Some(s)) => MeshAsset::shaped(mesh, BTreeMap::clone(s)),
        _ => MeshAsset::new(mesh),
    }
}

/// The mesh has other UVs now and with them another hash: what bends it by joints goes on
/// bending it. `was` is the hash it had.
pub(super) fn keep_skins(scene: &mut Scene, mesh: &str, was: &str, ch: &mut Changes) {
    let Some(now) = scene.meshes.get(mesh).map(|m| m.hash.clone()) else {
        return;
    };
    let fits = |id: &String| scene.skins.get(id).is_some_and(|s| s.mesh_hash == was);
    let mut worn: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, n) in &scene.nodes {
        if let (Some(m), Some(s)) = (&n.mesh, &n.skin) {
            if m == mesh && fits(s) {
                worn.entry(s.clone()).or_default().push(id.clone());
            }
        }
    }
    for (id, nodes) in worn {
        let mut skin = Skin::clone(&scene.skins[&id]);
        skin.mesh_hash.clone_from(&now);
        let users = scene.nodes.values();
        if users.filter(|n| n.skin.as_ref() == Some(&id)).count() == nodes.len() {
            scene.skins.insert(id.clone(), Arc::new(skin));
            ch.update(&id);
            continue;
        }
        // Others wear it on the mesh as it was.
        let mut own = format!("{mesh}_skin");
        while scene.kind_of(&own).is_some() {
            own.push('_');
        }
        ch.create_quietly(&own);
        scene.skins.insert(own.clone(), Arc::new(skin));
        for n in nodes {
            let mut node = Node::clone(&scene.nodes[&n]);
            node.skin = Some(own.clone());
            scene.nodes.insert(n, Arc::new(node));
        }
    }
}

pub fn material_nodes(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MaterialNodes,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    let old = scene.materials.get(&o.id).cloned();
    if old.is_none() {
        new_id(scene, cx, &o.id)?;
    }
    let mut made = old.as_deref().cloned().unwrap_or_default();
    let glass = (o.transmission, o.ior);
    set_material_fields(
        cx,
        &mut made,
        None,
        None,
        None,
        None,
        glass,
        Look::default(),
        None,
    )?;
    let size = o.size.unwrap_or(1024);
    if !(64..=2048).contains(&size) {
        return Err(bad("size", format!("must be 64 to 2048, got {size}")));
    }
    let tile = positive(cx, "tile", o.tile.unwrap_or(1.0), &o.id)?;
    if o.mesh.is_some() && o.tile.is_some() {
        let m = "tile is for a picture that repeats; on a mesh all is in metres".to_owned();
        return Err(bad("tile", m));
    }

    // The mesh, laid out flat.
    let mut flat = None;
    let mut reach = None;
    if let Some(id) = &o.mesh {
        require(scene, cx, "mesh", id, Kind::Mesh)?;
        let asset = &scene.meshes[id];
        if asset.moves.as_ref().is_some_and(|m| !m.skins.is_empty()) {
            let m = format!("mesh '{id}' is a liquid: another mesh at every frame");
            return Err(bad("mesh", m)
                .with_hint("Leave mesh out, or use material.create; a liquid has no UVs."));
        }
        let b = asset.local_bounds;
        if b.is_empty() || (b.max - b.min).max_element() <= 0.0 {
            return Err(bad("mesh", format!("mesh '{id}' has no surface")));
        }
        reach = Some((b.max - b.min).max_element() * 0.03);
        flat = Some((id.clone(), bake::atlas(&asset.mesh)));
    }

    let lets: BTreeMap<String, String> =
        o.lets.iter().map(|(k, v)| (k.clone(), v.text())).collect();
    let vars = bake::vars(o.mesh.is_some());
    for name in lets.keys() {
        let word = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.starts_with(|c: char| c.is_ascii_digit());
        if !word || name.is_empty() || vars.iter().any(|v| v.name == name) || name == "pi" {
            let m = format!(
                "'{name}' cannot be a name: use letters, digits and _, but not p, n, uv or pi"
            );
            return Err(bad(&format!("let/{name}"), m));
        }
    }
    let asked: Vec<(&str, String, bool)> = [
        ("base_color", &o.base_color, true),
        ("roughness", &o.roughness, false),
        ("metallic", &o.metallic, false),
        ("emissive", &o.emissive, true),
        ("height", &o.height, false),
        ("alpha", &o.alpha, false),
    ]
    .into_iter()
    .filter_map(|(n, f, wide)| Some((n, f.as_ref()?.text(), wide)))
    .collect();
    if asked.is_empty() {
        let m =
            "nothing to work out: name base_color, roughness, metallic, emissive, height or alpha";
        return Err(bad("base_color", m.to_owned()));
    }
    let outputs: Vec<(&str, &str, bool)> =
        asked.iter().map(|(n, f, w)| (*n, f.as_str(), *w)).collect();
    let setting = Setting {
        lets: &lets,
        vars: &vars,
        seed: u64::from(o.seed.unwrap_or(0)),
        reach,
    };
    let program = expr::compile(&setting, &outputs).map_err(|f| {
        let at = if f.is_let { "let/" } else { "" };
        bad(&format!("{at}{}", f.place), f.message)
    })?;
    let n = size as usize;
    let texels = flat.as_ref().map(|(_, m)| Texels::new(m, n));
    let on = texels.as_ref();
    let mut maps: Vec<Option<Vec<Vec3>>> = bake::paint(&program, asked.len(), n, on)
        .into_iter()
        .map(Some)
        .collect();
    if o.mesh.is_none() {
        let seams: Vec<&str> = (0..asked.len())
            .filter(|&k| !program.tiles[k])
            .filter(|&k| maps[k].as_ref().is_some_and(|m| shows_a_seam(m, n)))
            .map(|k| asked[k].0)
            .collect();
        if !seams.is_empty() {
            ch.warnings.push(format!(
                "material.nodes '{}': {} will show a seam where the picture repeats: multiply uv by whole numbers, or name the mesh",
                o.id,
                seams.join(", ")
            ));
        }
    }
    let mut take = |name: &str| -> Option<(Value, usize)> {
        let k = asked.iter().position(|a| a.0 == name)?;
        Some(match program.constant(k) {
            Some(v) => (Value::Same(v.as_vec3()), k),
            None => (Value::Map(maps[k].take()?), k),
        })
    };
    let mut files: Vec<(Slot, Option<Vec<u8>>)> = Vec::new();
    let spread = |mut m: Vec<Vec3>| {
        if let Some(t) = on {
            bake::spread(&mut m, t);
        }
        m
    };

    let alpha = take("alpha").map(|a| spread(a.0.map(n)));
    if let Some((color, _)) = take("base_color") {
        match (color, &alpha) {
            (Value::Same(c), None) => {
                let c = c.clamp(Vec3::ZERO, Vec3::ONE).as_dvec3();
                made.base_color = [c.x, c.y, c.z, 1.0];
                files.push((COLOR, None));
            }
            (color, _) => {
                let m = spread(color.map(n));
                let png = bake::png(&m, alpha.as_deref(), n, Kept::Color);
                made.base_color = [1.0; 4];
                files.push((COLOR, Some(png)));
            }
        }
    } else if let Some(a) = &alpha {
        if made.textures.contains_key(COLOR.0) {
            let m = "holes are kept in the colour's picture: name base_color too".to_owned();
            return Err(bad("alpha", m));
        }
        let white = vec![Vec3::ONE; n * n];
        files.push((COLOR, Some(bake::png(&white, Some(a), n, Kept::Color))));
    }
    if let Some(a) = &alpha {
        let least = if o.alpha_blend == Some(true) {
            0.01
        } else {
            0.5
        };
        if a.iter().all(|v| v.x < least) {
            ch.warnings.push(format!(
                "material.nodes '{}': alpha is below {least} everywhere, so nothing will show (uv and p have three numbers: length(uv - vec3(0.5,0.5,0)))",
                o.id
            ));
        }
        made.alpha_blend = o.alpha_blend == Some(true);
        made.alpha_cutoff = (!made.alpha_blend).then_some(0.5);
        made.double_sided = true;
    }
    let unit = |v: Vec3| f64::from(v.x.clamp(0.0, 1.0));
    match (take("roughness"), take("metallic")) {
        (None, None) => {}
        (r, m) => {
            // One picture holds both. The one not named keeps its number.
            let had = made
                .textures
                .get(SURFACE.0)
                .filter(|_| r.is_none() || m.is_none());
            let had = match had.and_then(|t| scene.textures.get(t)) {
                Some(t) => {
                    let read = onto::Picture::read(&t.bytes);
                    let missing = if r.is_none() { "roughness" } else { "metallic" };
                    let why = "is in the same picture, which cannot be read: name it as well";
                    Some(
                        read.map_err(|_| bad(missing, format!("{missing} {why}")))?
                            .square(n),
                    )
                }
                None => None,
            };
            let kept = |channel: usize, all: f64| match &had {
                Some(p) => {
                    let v = |t: &Vec3| Vec3::splat(t[channel] * all as f32);
                    Value::Map(p.iter().map(v).collect())
                }
                None => Value::Same(Vec3::splat(all as f32)),
            };
            let r = r.map_or_else(|| kept(1, made.roughness), |v| v.0);
            let m = m.map_or_else(|| kept(2, made.metallic), |v| v.0);
            if let (Value::Same(r), Value::Same(m)) = (&r, &m) {
                (made.roughness, made.metallic) = (unit(*r), unit(*m));
                files.push((SURFACE, None));
            } else {
                let (r, m) = (r.map(n), m.map(n));
                let both = r.iter().zip(&m).map(|(r, m)| Vec3::new(1.0, r.x, m.x));
                let both = spread(both.collect());
                (made.roughness, made.metallic) = (1.0, 1.0);
                files.push((SURFACE, Some(bake::png(&both, None, n, Kept::Plain))));
            }
            made.textures.remove("roughness");
        }
    }
    match take("emissive") {
        None => {}
        Some((Value::Same(c), _)) => {
            made.emissive = c.max(Vec3::ZERO).as_dvec3().to_array();
            files.push((GLOW, None));
        }
        Some((Value::Map(m), _)) => {
            let m = spread(m);
            let most = m.iter().fold(0.0f32, |a, v| a.max(v.max_element()));
            made.emissive = [f64::from(most); 3];
            let part: Vec<Vec3> = m.iter().map(|v| *v / most.max(1e-30)).collect();
            let png = (most > 0.0).then(|| bake::png(&part, None, n, Kept::Color));
            files.push((GLOW, png));
        }
    }
    match take("height") {
        None => {}
        Some((Value::Same(_), _)) => files.push((BUMPS, None)),
        Some((Value::Map(m), _)) => {
            let m = spread(bake::normals(&m, n, on, tile));
            files.push((BUMPS, Some(bake::png(&m, None, n, Kept::Signed))));
        }
    }

    if o.mesh.is_some() && !made.place.is_plain() && files.iter().any(|f| f.1.is_some()) {
        made.place = Default::default();
        ch.warnings.push(format!(
            "material.nodes '{}': pictures made for a mesh lie exactly on it, so texture_scale, texture_offset and texture_turn_deg were set back",
            o.id
        ));
    }
    for ((slot, end), png) in files {
        let id = format!("{}_{end}", o.id);
        let own = made.textures.get(slot) == Some(&id);
        made.textures.remove(slot);
        let Some(png) = png else {
            continue;
        };
        if !own {
            super::super::new_id_at(scene, cx, "id", &id)?;
            ch.create(&id);
        } else {
            ch.update(&id);
        }
        let tex = TextureAsset::from_png(png).map_err(|m| bad(slot, m))?;
        scene.textures.insert(id.clone(), tex);
        made.textures.insert(slot.to_owned(), id);
    }
    if let Some((id, mesh)) = flat {
        // Pictures that lay on the old UVs no longer fit.
        let other: Vec<&str> = scene
            .nodes
            .values()
            .filter(|v| v.mesh.as_deref() == Some(id.as_str()))
            .flat_map(|v| v.material.iter().chain(v.materials.values()))
            .map(String::as_str)
            .filter(|m| {
                *m != o.id
                    && scene
                        .materials
                        .get(*m)
                        .is_some_and(|m| !m.textures.is_empty())
            })
            .collect();
        let asset = with_uvs(&scene.meshes[&id], mesh);
        if asset.hash != scene.meshes[&id].hash {
            if let Some(m) = other.first() {
                ch.warnings.push(format!(
                    "material.nodes '{}' gave mesh '{id}' new UVs, so the textures of material '{m}' lie differently on it now",
                    o.id
                ));
            }
            let was = scene.meshes[&id].hash.clone();
            scene.meshes.insert(id.clone(), asset);
            keep_skins(scene, &id, &was, ch);
            ch.update(&id);
        }
    }
    if old.is_some() {
        ch.update(&o.id);
    } else {
        ch.create(&o.id);
    }
    scene.materials.insert(o.id.clone(), Arc::new(made));
    Ok(())
}

/// A map, or one value for all of it.
enum Value {
    Same(Vec3),
    Map(Vec<Vec3>),
}

impl Value {
    fn map(self, n: usize) -> Vec<Vec3> {
        match self {
            Value::Same(v) => vec![v; n * n],
            Value::Map(m) => m,
        }
    }
}

/// Whether a picture of `n` x `n` changes more from its last row or column to its first than
/// between any two others.
fn shows_a_seam(m: &[Vec3], n: usize) -> bool {
    let step = |a: usize, b: usize| (m[a] - m[b]).abs().max_element();
    [(1, n), (n, 1)].into_iter().any(|(along, across)| {
        let most = |k: usize| {
            let next = (k + 1) % n;
            (0..n)
                .map(|i| step(k * along + i * across, next * along + i * across))
                .fold(0.0, f32::max)
        };
        let inside = (0..n - 1).map(most).fold(0.0, f32::max);
        most(n - 1) > inside * 1.5 + 0.004
    })
}
