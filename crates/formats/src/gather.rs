//! What the FBX and USD writers start from: the GLB exporter's result (constraints and
//! camera moves baked, everything in one tree) with the scene's own polygons, corner
//! normals, skin weights, shapes and moving points put back, which GLB has to give up.

use crate::{export_glb, GlbOptions};
use engine3d_geometry::Mesh;
use engine3d_import::document::{Document, GChannel, GLightKind, GPath, GTarget, UvPlace};
use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_scene::model::{MeshAsset, Moves, Shapes, Skin};
use engine3d_scene::{Light, Scene};
use glam::{DMat4, DQuat, DVec3};
use std::collections::BTreeSet;
use std::sync::Arc;

/// One mesh with one material and at most one skin.
pub struct Part<'a> {
    pub id: String,
    pub asset: &'a MeshAsset,
    pub mesh: Arc<Mesh>,
    pub material: Option<usize>,
    /// Other materials, and the faces each is on.
    pub others: Vec<(usize, Vec<usize>)>,
    /// One for each corner, face after face.
    pub normals: Vec<[f32; 3]>,
    pub skin: Option<&'a Skin>,
    pub shapes: Option<Arc<Shapes>>,
    pub moves: Option<Arc<Moves>>,
}

pub struct Gathered<'a> {
    pub doc: Document,
    /// One for each mesh of the document.
    pub parts: Vec<Part<'a>>,
    /// Frames per second.
    pub rate: f64,
    /// Ticks per second.
    pub ticks: f64,
    pub warnings: Vec<String>,
    /// First and last moment that anything moves, in seconds.
    pub span: Option<(f64, f64)>,
}

/// Corner normals of a mesh, face after face. Faces of fewer than three corners have none.
pub fn normals(mesh: &Mesh) -> Vec<[f32; 3]> {
    mesh.to_draw_mesh().normals
}

pub fn gather(scene: &Scene, animation: bool) -> Result<Gathered<'_>, ErrorInfo> {
    let mut lean = scene.clone();
    let mut warnings = Vec::new();
    if !scene.volumes.is_empty() {
        let names: Vec<&str> = scene.volumes.keys().map(String::as_str).collect();
        warnings.push(format!(
            "smoke and fire are not in the file: {}",
            names.join(", ")
        ));
        lean.volumes.clear();
    }
    for (id, asset) in &scene.meshes {
        if asset.moves.is_some() || asset.shapes.is_some() {
            let shapes = asset.shapes.clone();
            let plain = MeshAsset {
                moves: None,
                shapes,
                ..asset.clone()
            };
            lean.meshes.insert(id.clone(), plain);
        }
    }
    let glb = export_glb(
        &lean,
        GlbOptions {
            animation,
            ..Default::default()
        },
    )?;
    let own = |w: String| w.replace("; glTF keeps no editable", "; the file keeps no editable");
    warnings.extend(glb.warnings.into_iter().map(own));
    let broken = |e: String| ErrorInfo::new(ErrorCode::Internal, format!("export: {e}"));
    let none: engine3d_import::gltf::Loader = &|_| Err("inside".into());
    let mut doc = engine3d_import::gltf::parse(&glb.bytes, true, none).map_err(broken)?;
    doc.warnings.clear();

    let mut skins: Vec<Option<&Skin>> = vec![None; doc.meshes.len()];
    for n in &doc.nodes {
        if let (Some(m), Some(s)) = (n.mesh, n.skin) {
            let id = doc.skins[s].name.as_deref().unwrap_or("");
            skins[m] = scene.skins.get(id).map(|s| &**s);
        }
    }
    let mut parts = Vec::with_capacity(doc.meshes.len());
    for (m, skin) in doc.meshes.iter().zip(skins) {
        let id = m.name.clone().unwrap_or_default();
        let asset = scene.meshes.get(&id);
        let asset = asset.ok_or_else(|| broken(format!("mesh '{id}' was lost")))?;
        let mut others: Vec<(usize, Vec<usize>)> = Vec::new();
        for (tag, k) in m.primitives.iter().flat_map(|p| &p.by_tag) {
            let of = |f: &(usize, &engine3d_geometry::Face)| f.1.tag.as_ref() == Some(tag);
            let faces = asset.mesh.faces.iter().enumerate().filter(of).map(|f| f.0);
            match others.iter_mut().find(|o| o.0 == *k) {
                Some(o) => o.1.extend(faces),
                None => others.push((*k, faces.collect())),
            }
        }
        others.iter_mut().for_each(|o| o.1.sort_unstable());
        parts.push(Part {
            others,
            normals: normals(&asset.mesh),
            mesh: asset.mesh.clone(),
            material: m.primitives.first().and_then(|p| p.material),
            skin,
            shapes: asset.shapes.clone(),
            moves: asset.moves.clone().filter(|_| animation),
            asset,
            id,
        });
    }
    // GLB knows no area lights, and says nothing about the size of the others.
    for l in &mut doc.lights {
        let Some(own) = l.name.as_ref().and_then(|n| scene.lights.get(n)) else {
            continue;
        };
        match own.as_ref() {
            Light::Area { size, lumens, .. } => {
                l.kind = GLightKind::Area {
                    lumens: *lumens,
                    size: *size,
                }
            }
            Light::Point { radius, .. } | Light::Spot { radius, .. } => l.radius = *radius,
            Light::Directional { .. } => {}
        }
        let (Light::Directional { shadows, .. }
        | Light::Point { shadows, .. }
        | Light::Spot { shadows, .. }
        | Light::Area { shadows, .. }) = own.as_ref();
        l.shadows = *shadows;
    }
    // What an area light was written as shines four times as far round.
    let areas: Vec<bool> = doc
        .lights
        .iter()
        .map(|l| matches!(l.kind, GLightKind::Area { .. }))
        .collect();
    for c in doc.animations.iter_mut().flat_map(|a| &mut a.changes) {
        if matches!(c.on, GTarget::Light(i) if areas[i]) && c.what == "brightness" {
            c.by.values.iter_mut().flatten().for_each(|v| *v /= 4.0);
        }
    }

    let rate = f64::from(scene.fps.0) / f64::from(scene.fps.1.max(1));
    let mut span: Option<(f64, f64)> = None;
    let mut wider = |t: f64| {
        let (a, b) = span.unwrap_or((t, t));
        span = Some((a.min(t), b.max(t)));
    };
    let changes = doc.animations.iter().flat_map(|a| &a.changes);
    let channels = doc.animations.iter().flat_map(|a| &a.channels);
    for c in channels.chain(changes.map(|c| &c.by)) {
        [c.times.first(), c.times.last()]
            .into_iter()
            .flatten()
            .for_each(|t| wider(*t));
    }
    for m in parts.iter().filter_map(|p| p.moves.as_ref()) {
        for k in [m.keys.first(), m.keys.last()].into_iter().flatten() {
            wider(scene.ticks_to_seconds(k.0));
        }
    }
    Ok(Gathered {
        doc,
        parts,
        rate,
        ticks: 1.0 / scene.ticks_to_seconds(1),
        warnings,
        span,
    })
}

impl Gathered<'_> {
    /// How something of a light or material changes, if it does.
    pub fn change(&self, on: GTarget, what: &str) -> Option<&GChannel> {
        let all = &self.doc.animations.first()?.changes;
        all.iter()
            .find(|c| c.on == on && c.what == what)
            .map(|c| &c.by)
    }

    /// How see-through a material is over time, if that changes: its alpha, less by what it
    /// transmits, of which at most `most` counts.
    pub fn solid(&self, m: usize, most: f64) -> Option<GChannel> {
        let on = GTarget::Material(m);
        let (color, clear) = (
            self.change(on, "base_color"),
            self.change(on, "transmission"),
        );
        let own = &self.doc.materials[m];
        let mut out = color.or(clear)?.clone();
        out.values = (out.times.iter())
            .map(|t| {
                let alpha = color.map_or(own.base_color[3], |c| c.at(*t)[3]);
                let clear = clear.map_or(own.transmission, |c| c.at(*t)[0]);
                vec![alpha.clamp(0.0, 1.0) * (1.0 - clear.min(most))]
            })
            .collect();
        out.values
            .iter()
            .any(|v| *v != out.values[0])
            .then_some(out)
    }

    /// How the place of a material's pictures changes, counted from the bottom up:
    /// `translation`, `turn` (degrees) and `scale`.
    pub fn places(&self, m: usize) -> Vec<(&'static str, GChannel)> {
        let on = GTarget::Material(m);
        let [offset, scale, turn] =
            ["texture_offset", "texture_scale", "texture_turn_deg"].map(|w| self.change(on, w));
        let Some(first) = offset.or(scale).or(turn) else {
            return Vec::new();
        };
        // All three were read with the same times.
        let own = self.doc.materials[m].place;
        let at = |t: f64| {
            let two = |c: Option<&GChannel>, or: [f64; 2]| {
                c.map_or(or, |c| {
                    let v = c.at(t);
                    [v[0], v[1]]
                })
            };
            let place = UvPlace {
                scale: two(scale, own.scale),
                offset: two(offset, own.offset),
                turn_deg: turn.map_or(own.turn_deg, |c| c.at(t)[0]),
            };
            place.to_bottom()
        };
        let all: Vec<_> = first.times.iter().map(|t| at(*t)).collect();
        let with = |values: Vec<Vec<f64>>| GChannel {
            values,
            ..first.clone()
        };
        let mut out = vec![
            (
                "translation",
                with(all.iter().map(|p| p.0.to_vec()).collect()),
            ),
            (
                "turn",
                with(all.iter().map(|p| vec![p.1.to_degrees()]).collect()),
            ),
            ("scale", with(all.iter().map(|p| p.2.to_vec()).collect())),
        ];
        out.retain(|(_, c)| c.values.iter().any(|v| *v != c.values[0]));
        out
    }

    pub fn channel(&self, node: usize, path: GPath) -> Option<&GChannel> {
        let all = &self.doc.animations.first()?.channels;
        all.iter()
            .find(|c| c.node == node && c.path == path && !c.times.is_empty())
    }

    pub fn joints(&self) -> BTreeSet<usize> {
        let all = self.doc.skins.iter().flat_map(|s| &s.joints);
        all.copied().collect()
    }

    /// Every frame of the span, in seconds; at most `most` of them.
    pub fn frames(&self, most: usize) -> Vec<f64> {
        let Some((a, b)) = self.span else {
            return Vec::new();
        };
        let (a, b) = (
            (a * self.rate).round() as i64,
            (b * self.rate).round() as i64,
        );
        (a..=b).take(most).map(|f| f as f64 / self.rate).collect()
    }

    /// The moments between keys at which a turn is written, so that programs that go
    /// another way between them end up on the same.
    pub fn moments(&self, c: &GChannel) -> Vec<f64> {
        let mut out: Vec<f64> = Vec::with_capacity(c.times.len());
        for (i, t) in c.times.iter().enumerate() {
            if let Some(last) = out.last().copied().filter(|_| !c.step) {
                let same = c.values[i]
                    .iter()
                    .zip(&c.values[i - 1])
                    .all(|(a, b)| (a - b).abs() < 1e-9);
                let mut f = (last * self.rate + 1e-3).floor() + 1.0;
                while !same && f / self.rate < t - 1e-6 {
                    out.push(f / self.rate);
                    f += 1.0;
                }
            }
            out.push(*t);
        }
        out
    }
}

/// Where a skinned mesh was when its joints were bound, from the first joint that has a
/// place, and where the joint was.
pub fn bound(worlds: &[DMat4], joints: &[usize], inverse: &[[f64; 16]]) -> DMat4 {
    let first = joints.first().zip(inverse.first());
    let m = first.map(|(j, ib)| worlds[*j] * DMat4::from_cols_array(ib));
    m.filter(|m| m.is_finite() && m.determinant().abs() > 1e-18)
        .unwrap_or(DMat4::IDENTITY)
}

pub fn parts_of(m: &DMat4) -> (DVec3, DQuat, DVec3) {
    let (s, r, t) = m.to_scale_rotation_translation();
    let r = if r.is_finite() && r.length_squared() > 1e-12 {
        r.normalize()
    } else {
        DQuat::IDENTITY
    };
    (t, r, s)
}
