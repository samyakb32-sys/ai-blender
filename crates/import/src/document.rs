//! What a file of any scene format holds, in one form: metres, Y up, times in seconds, UVs
//! from the top left. Readers fill it, the scene takes it in, and writers write it.

use crate::{Imported, Welder};
use engine3d_geometry::{Face, Mesh};
use glam::{DMat4, DQuat, DVec3};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default)]
pub struct Document {
    pub skins: Vec<GSkin>,
    pub animations: Vec<GAnimation>,
    pub meshes: Vec<GMesh>,
    pub materials: Vec<GMaterial>,
    /// PNG bytes per image; `None` where the image was skipped.
    pub images: Vec<GImage>,
    pub cameras: Vec<GCamera>,
    pub lights: Vec<GLight>,
    pub nodes: Vec<GNode>,
    pub roots: Vec<usize>,
    pub warnings: Vec<String>,
    /// How the file's own program would show it: settings that are no part of a scene here.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GMesh {
    pub name: Option<String>,
    /// Names of the morph targets, and how much each is on.
    pub shapes: Vec<(String, f64)>,
    pub primitives: Vec<GPrim>,
}

#[derive(Debug, Clone)]
pub struct GPrim {
    pub mesh: Mesh,
    pub material: Option<usize>,
    /// Other materials, of the faces with these tags.
    pub by_tag: Vec<(String, usize)>,
    /// Per mesh vertex (after welding): `(joint slot in the node's skin, weight)` pairs
    /// with non-zero weight, if the primitive has JOINTS_0 and WEIGHTS_0.
    pub skin_weights: Option<Vec<Vec<(u32, f64)>>>,
    /// Offsets of the welded vertices, for each morph target.
    pub shapes: Vec<Vec<[f32; 3]>>,
    /// The normals the file has at the corners of each face, or none.
    pub normals: Vec<crate::shade::Corners>,
    /// The points at some times, for a mesh whose points the file moves one by one.
    pub moves: Vec<(f64, Vec<[f32; 3]>)>,
}

#[derive(Debug, Clone, Default)]
pub struct GSkin {
    pub name: Option<String>,
    /// Node indices.
    pub joints: Vec<usize>,
    /// Column-major, one per joint (identity when the file has none).
    pub inverse_bind: Vec<[f64; 16]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GPath {
    Translation,
    Rotation,
    Scale,
    /// One value per morph target.
    Weights,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GChannel {
    pub node: usize,
    pub path: GPath,
    /// True for STEP, false for LINEAR (and CUBICSPLINE, read as linear).
    pub step: bool,
    /// Key times in seconds.
    pub times: Vec<f64>,
    /// 3 or 4 values per key.
    pub values: Vec<Vec<f64>>,
}

#[derive(Debug, Clone, Default)]
pub struct GAnimation {
    pub name: Option<String>,
    pub channels: Vec<GChannel>,
    pub changes: Vec<GChange>,
}

/// A light or a material by its place in the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GTarget {
    Light(usize),
    Material(usize),
}

/// How a number or colour of a light or material changes.
#[derive(Debug, Clone, PartialEq)]
pub struct GChange {
    pub on: GTarget,
    /// `brightness` (lumens or lux) or `color` of a light; `base_color`, `metallic`,
    /// `roughness`, `emissive`, `transmission`, `texture_offset`, `texture_scale` or
    /// `texture_turn_deg` of a material.
    pub what: &'static str,
    /// Its keys; the node and path in it mean nothing.
    pub by: GChannel,
}

/// Where the pictures of a material lie on the surface. Coordinates run to the right and down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvPlace {
    /// How often they repeat, across and down.
    pub scale: [f64; 2],
    /// Moved to the right and down, in widths of a picture.
    pub offset: [f64; 2],
    /// Turned anticlockwise about the middle.
    pub turn_deg: f64,
}

impl Default for UvPlace {
    fn default() -> Self {
        Self {
            scale: [1.0; 2],
            offset: [0.0; 2],
            turn_deg: 0.0,
        }
    }
}

impl UvPlace {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// How far the middle goes when the coordinates are turned about the corner instead.
    fn swing(&self) -> [f64; 2] {
        let (s, c) = (-self.turn_deg).to_radians().sin_cos();
        let [x, y] = self.scale.map(|v| v * 0.5);
        [x - (c * x + s * y), y - (c * y - s * x)]
    }

    /// `offset`, `rotation` (radians) and `scale` as glTF has them (KHR_texture_transform).
    pub fn to_gltf(&self) -> ([f64; 2], f64, [f64; 2]) {
        let k = self.swing();
        let offset = [0, 1].map(|i| k[i] - self.offset[i]);
        (offset, -self.turn_deg.to_radians(), self.scale)
    }

    pub fn from_gltf(offset: [f64; 2], rotation: f64, scale: [f64; 2]) -> Self {
        let mut out = Self {
            scale,
            offset: [0.0; 2],
            turn_deg: -rotation.to_degrees() + 0.0,
        };
        let k = out.swing();
        out.offset = [0, 1].map(|i| k[i] - offset[i] + 0.0);
        out
    }

    /// From a shift, turn (radians, anticlockwise) and scale of coordinates that count from the
    /// bottom up, made in the order scale, turn, shift.
    pub fn from_bottom(shift: [f64; 2], turn: f64, scale: [f64; 2]) -> Self {
        let (s, c) = turn.sin_cos();
        let offset = [shift[0] - s * scale[1], 1.0 - shift[1] - c * scale[1]];
        Self::from_gltf(offset, turn, scale)
    }

    /// The opposite.
    pub fn to_bottom(&self) -> ([f64; 2], f64, [f64; 2]) {
        let ([x, y], turn, scale) = self.to_gltf();
        let (s, c) = turn.sin_cos();
        ([x + s * scale[1], 1.0 - c * scale[1] - y], turn, scale)
    }

    /// `[a, b, c, d, x, y]`: the coordinates in the picture are `a u + c v + x` and
    /// `b u + d v + y`.
    pub fn matrix(&self) -> [f64; 6] {
        let ([x, y], r, [su, sv]) = self.to_gltf();
        let (s, c) = r.sin_cos();
        [c * su, -s * su, s * sv, c * sv, x, y]
    }

    /// The coordinates in the picture of a place on the surface.
    pub fn at(&self, uv: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d, x, y] = self.matrix();
        let [u, v] = uv;
        [a * u + c * v + x, b * u + d * v + y]
    }
}

/// What a surface has besides colour and gloss.
#[derive(Debug, Clone, PartialEq)]
pub struct Finish {
    /// Share of a layer of clear lacquer on top, and its roughness.
    pub coat: f64,
    pub coat_roughness: f64,
    /// Colour of the light at the edges of cloth, and how widely it spreads.
    pub sheen: [f64; 3],
    pub sheen_roughness: f64,
    /// How far light travels under the surface, in metres, and the colours in proportion
    /// (`None`: as the base colour).
    pub subsurface: f64,
    pub subsurface_color: Option<[f64; 3]>,
    /// Share of a film as thin as light is long, its least and most thickness in nanometres,
    /// and its refractive index.
    pub iridescence: f64,
    pub film_nm: [f64; 2],
    pub film_ior: f64,
    /// How much more glass bends blue than red: 20 over the Abbe number.
    pub dispersion: f64,
}

/// Thickness and refractive index of a film nobody described: soap water.
pub const FILM_NM: [f64; 2] = [200.0, 650.0];
pub const FILM_IOR: f64 = 1.33;

impl Default for Finish {
    fn default() -> Self {
        Finish {
            coat: 0.0,
            coat_roughness: 0.03,
            sheen: [0.0; 3],
            sheen_roughness: 0.4,
            subsurface: 0.0,
            subsurface_color: None,
            iridescence: 0.0,
            film_nm: FILM_NM,
            film_ior: FILM_IOR,
            dispersion: 0.0,
        }
    }
}

impl Finish {
    /// All of it as numbers, for files that have no fields of their own for it.
    pub fn numbers(&self) -> [f64; 16] {
        let (s, c) = (self.sheen, self.subsurface_color.unwrap_or([1.0; 3]));
        let own = f64::from(u8::from(self.subsurface_color.is_some()));
        [
            self.coat,
            self.coat_roughness,
            s[0],
            s[1],
            s[2],
            self.sheen_roughness,
            self.subsurface,
            own,
            c[0],
            c[1],
            c[2],
            self.iridescence,
            self.film_nm[0],
            self.film_nm[1],
            self.film_ior,
            self.dispersion,
        ]
    }

    /// Back from [`Finish::numbers`]; what is missing stays as it is.
    pub fn set(&mut self, get: impl Fn(usize) -> Option<f64>) {
        let mut n = self.numbers();
        for (k, v) in n.iter_mut().enumerate() {
            *v = get(k).filter(|v| v.is_finite()).unwrap_or(*v);
        }
        *self = Finish {
            coat: n[0],
            coat_roughness: n[1],
            sheen: [n[2], n[3], n[4]],
            sheen_roughness: n[5],
            subsurface: n[6],
            subsurface_color: (n[7] > 0.5).then_some([n[8], n[9], n[10]]),
            iridescence: n[11],
            film_nm: [n[12], n[13]],
            film_ior: n[14],
            dispersion: n[15],
        };
    }
}

#[derive(Debug, Clone)]
pub struct GMaterial {
    pub name: Option<String>,
    pub base_color: [f64; 4],
    pub metallic: f64,
    pub roughness: f64,
    pub emissive: [f64; 3],
    pub alpha_cutoff: Option<f64>,
    /// The alpha of the colour's picture blends.
    pub alpha_blend: bool,
    /// Colour that white light has after so many metres inside.
    pub attenuation: Option<([f64; 3], f64)>,
    pub transmission: f64,
    pub ior: f64,
    pub finish: Finish,
    pub double_sided: bool,
    /// (engine slot name, image index)
    pub textures: Vec<(String, usize)>,
    pub place: UvPlace,
}

#[derive(Debug, Clone, Default)]
pub struct GImage {
    pub name: Option<String>,
    pub png: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct GNode {
    pub name: Option<String>,
    pub mesh: Option<usize>,
    pub skin: Option<usize>,
    pub children: Vec<usize>,
    pub translation: [f64; 3],
    pub rotation: [f64; 4],
    pub scale: [f64; 3],
    /// Morph weights, if the node has its own.
    pub weights: Option<Vec<f64>>,
    /// Looks along the node's -Z, with +Y up.
    pub camera: Option<usize>,
    /// Shines along the node's -Z. A rectangle's width runs along X, its height along Y.
    pub light: Option<usize>,
}

/// A camera, in general with perspective.
#[derive(Debug, Clone, Default)]
pub struct GCamera {
    pub name: Option<String>,
    pub fov_y_deg: f64,
    /// Without perspective: metres from the bottom of the picture to its top.
    pub ortho_height: Option<f64>,
    /// Shift of the lens to the right and up, in heights of the picture.
    pub shift: [f64; 2],
    pub near: f64,
    pub far: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GLightKind {
    Directional {
        lux: f64,
    },
    Point {
        lumens: f64,
    },
    /// The full cone, and how soft its edge is (0..1).
    Spot {
        lumens: f64,
        angle_deg: f64,
        blend: f64,
    },
    Area {
        lumens: f64,
        size: [f64; 2],
    },
}

#[derive(Debug, Clone)]
pub struct GLight {
    pub name: Option<String>,
    pub color: [f64; 3],
    pub range: Option<f64>,
    pub radius: Option<f64>,
    pub shadows: bool,
    pub kind: GLightKind,
}

impl GNode {
    pub fn matrix(&self) -> DMat4 {
        DMat4::from_scale_rotation_translation(
            DVec3::from_array(self.scale),
            DQuat::from_array(self.rotation),
            DVec3::from_array(self.translation),
        )
    }
}

/// A node's place at a time.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub translation: DVec3,
    pub rotation: DQuat,
    pub scale: DVec3,
}

impl Place {
    pub fn matrix(&self) -> DMat4 {
        DMat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

impl GChannel {
    /// The value at a time: straight lines between keys, the short way round for rotations.
    pub fn at(&self, t: f64) -> Vec<f64> {
        let next = self.times.partition_point(|k| *k <= t);
        if next == 0 || next == self.times.len() || self.step {
            return self.values[next.saturating_sub(1)].clone();
        }
        let (a, b) = (&self.values[next - 1], &self.values[next]);
        let long = self.times[next] - self.times[next - 1];
        let u = (t - self.times[next - 1]) / long;
        if self.path == GPath::Rotation {
            let (a, b) = (DQuat::from_slice(a), DQuat::from_slice(b));
            return a.slerp(b, u).normalize().to_array().to_vec();
        }
        a.iter().zip(b).map(|(a, b)| a + (b - a) * u).collect()
    }
}

/// The name of a mesh written below its own node.
pub const GEOMETRY: &str = "geometry";

impl Document {
    /// Where every node is within its parent. `None` is at rest, without any animation.
    pub fn places(&self, time: Option<f64>) -> Vec<Place> {
        let rest = |n: &GNode| Place {
            translation: DVec3::from_array(n.translation),
            rotation: DQuat::from_array(n.rotation),
            scale: DVec3::from_array(n.scale),
        };
        let mut out: Vec<Place> = self.nodes.iter().map(rest).collect();
        let (Some(t), Some(anim)) = (time, self.animations.first()) else {
            return out;
        };
        for c in anim.channels.iter().filter(|c| !c.times.is_empty()) {
            let (v, place) = (c.at(t), &mut out[c.node]);
            match c.path {
                GPath::Translation => place.translation = DVec3::from_slice(&v),
                GPath::Rotation => place.rotation = DQuat::from_slice(&v),
                GPath::Scale => place.scale = DVec3::from_slice(&v),
                GPath::Weights => {}
            }
        }
        out
    }

    /// The world matrix of every node that hangs from a root; others stay in their parent.
    pub fn worlds(&self, places: &[Place]) -> Vec<DMat4> {
        let mut out: Vec<DMat4> = places.iter().map(Place::matrix).collect();
        let mut stack: Vec<usize> = self.roots.clone();
        while let Some(i) = stack.pop() {
            for &c in &self.nodes[i].children {
                out[c] = out[i] * out[c];
                stack.push(c);
            }
        }
        out
    }

    /// Puts animations of different things together into the first: some programs write one
    /// for each object. Those that move what an earlier one does stay apart.
    pub fn merge_animations(&mut self) {
        let mut all = std::mem::take(&mut self.animations).into_iter();
        let Some(mut first) = all.next() else { return };
        for mut a in all {
            // What both say in the same words counts once.
            a.channels.retain(|c| !first.channels.contains(c));
            let taken: BTreeSet<usize> = first.channels.iter().map(|c| c.node).collect();
            if a.channels.iter().any(|c| taken.contains(&c.node)) {
                self.animations.push(a);
            } else {
                first.channels.append(&mut a.channels);
            }
        }
        self.animations.insert(0, first);
    }

    /// Takes a scale off every node and puts it into the points instead. Nothing moves.
    pub fn bake_scale(&mut self, by: f64) {
        let mut roots = vec![false; self.nodes.len()];
        for r in &self.roots {
            roots[*r] = true;
        }
        for (n, root) in self.nodes.iter_mut().zip(&roots) {
            if *root {
                n.scale = n.scale.map(|s| s / by);
            } else {
                n.translation = n.translation.map(|t| t * by);
            }
        }
        for c in self.animations.iter_mut().flat_map(|a| &mut a.channels) {
            let k = match (c.path, roots[c.node]) {
                (GPath::Translation, false) => by,
                (GPath::Scale, true) => 1.0 / by,
                _ => continue,
            };
            c.values.iter_mut().flatten().for_each(|v| *v *= k);
        }
        for s in &mut self.skins {
            for m in &mut s.inverse_bind {
                (12..15).for_each(|i| m[i] *= by);
            }
        }
        for p in self.meshes.iter_mut().flat_map(|m| &mut m.primitives) {
            p.mesh.positions.iter_mut().flatten().for_each(|v| *v *= by);
            let moved = p.moves.iter_mut().map(|m| &mut m.1);
            for v in p.shapes.iter_mut().chain(moved).flatten().flatten() {
                *v *= by as f32;
            }
        }
    }

    /// Puts meshes that stand unmoved below a node of their own, as [`GEOMETRY`], on that
    /// node. Formats where a joint or a mesh may not hold the other are written so.
    pub fn fold_geometry(&mut self) {
        let joints: BTreeSet<usize> = self.skins.iter().flat_map(|s| s.joints.clone()).collect();
        let own_way = |c: &GChannel| c.path != GPath::Weights;
        let channels = self.animations.iter().flat_map(|a| &a.channels);
        let moved: BTreeSet<usize> = channels.filter(|c| own_way(c)).map(|c| c.node).collect();
        for i in 0..self.nodes.len() {
            let node = &self.nodes[i];
            if node.mesh.is_some() || node.camera.is_some() || node.light.is_some() {
                continue;
            }
            let below = node.children.iter().copied().find(|c| {
                let n = &self.nodes[*c];
                n.name.as_deref() == Some(GEOMETRY)
                    && n.mesh.is_some()
                    && n.children.is_empty()
                    && n.matrix().abs_diff_eq(DMat4::IDENTITY, 1e-9)
                    && !moved.contains(c)
                    && !joints.contains(c)
            });
            let Some(c) = below else { continue };
            let n = self.nodes[c].clone();
            let node = &mut self.nodes[i];
            (node.mesh, node.skin, node.weights) = (n.mesh, n.skin, n.weights);
            node.children.retain(|k| *k != c);
            self.nodes[c].mesh = None;
            let channels = self.animations.iter_mut().flat_map(|a| &mut a.channels);
            channels.filter(|t| t.node == c).for_each(|t| t.node = i);
        }
    }

    /// Meshes called as a node is get names of their own, so the nodes keep theirs.
    pub fn name_meshes(&mut self) {
        let nodes: BTreeSet<&str> = self
            .nodes
            .iter()
            .filter_map(|n| n.name.as_deref())
            .collect();
        for m in &mut self.meshes {
            if let Some(n) = m.name.as_mut().filter(|n| nodes.contains(&***n)) {
                n.push_str("_mesh");
            }
        }
    }

    /// Gives each mesh the angle up to which its normals show it smooth.
    pub fn shade(&mut self) {
        for p in self.meshes.iter_mut().flat_map(|m| &mut m.primitives) {
            if p.normals.iter().any(|n| !n.is_empty()) {
                p.mesh.smooth_deg = crate::shade::smooth_deg(&p.mesh, &p.normals);
            }
            p.normals = Vec::new();
        }
    }

    /// Is every index in range, and does every node hang from one place at most?
    pub fn check(&self) -> Result<(), String> {
        let mut seen = vec![false; self.nodes.len()];
        let mut stack: Vec<usize> = self.roots.clone();
        while let Some(i) = stack.pop() {
            let node = self
                .nodes
                .get(i)
                .ok_or("a node that is not there is named")?;
            if std::mem::replace(&mut seen[i], true) {
                return Err(format!("node {i} hangs from two places, or from itself"));
            }
            stack.extend(&node.children);
        }
        Ok(())
    }

    /// Texture places, colours, offsets and weights that are not numbers become nothing.
    /// Points have to be numbers.
    pub fn clean(&mut self) -> Result<(), String> {
        let mut bad = 0usize;
        let mut fix = |v: &mut f32| {
            if !v.is_finite() {
                *v = 0.0;
                bad += 1;
            }
        };
        for m in &mut self.meshes {
            for p in &mut m.primitives {
                let points = p.mesh.positions.iter().flatten();
                if !points.clone().all(|v| v.is_finite()) {
                    let name = m.name.as_deref().unwrap_or("");
                    return Err(format!("mesh '{name}' has a point that is not a number"));
                }
                let uvs = p.mesh.faces.iter_mut().flat_map(|f| &mut f.uvs);
                uvs.flatten().for_each(&mut fix);
                p.mesh.colors.iter_mut().flatten().for_each(&mut fix);
                let moves = p.moves.iter_mut().map(|m| &mut m.1);
                let all = p.shapes.iter_mut().chain(moves);
                all.flatten().flatten().for_each(&mut fix);
                let weights = p.skin_weights.iter_mut().flatten();
                weights.for_each(|w| w.retain(|w| w.1.is_finite()));
            }
        }
        for w in self.nodes.iter_mut().filter_map(|n| n.weights.as_mut()) {
            for w in w.iter_mut().filter(|w| !w.is_finite()) {
                *w = 0.0;
                bad += 1;
            }
        }
        // A key that is no number is no key.
        let mut lost = 0;
        for a in &mut self.animations {
            for c in &mut a.channels {
                let good = |(t, v): (&f64, &Vec<f64>)| {
                    t.is_finite() && v.iter().all(|v| v.is_finite() && v.abs() < 1e30)
                };
                let fine: Vec<bool> = c.times.iter().zip(&c.values).map(good).collect();
                let n = c.times.len();
                let mut k = fine.iter();
                c.times.retain(|_| *k.next().unwrap_or(&false));
                let mut k = fine.iter();
                c.values.retain(|_| *k.next().unwrap_or(&false));
                lost += n - c.times.len();
            }
            a.channels.retain(|c| !c.times.is_empty());
        }
        if lost > 0 {
            let s = format!("{lost} animation keys that are not numbers were left out");
            self.warnings.push(s);
        }
        if bad > 0 {
            let s = format!("{bad} values that are not numbers were read as 0");
            self.warnings.push(s);
        }
        Ok(())
    }

    /// The nodes that move, or hang from one that does.
    pub fn moving(&self) -> BTreeSet<usize> {
        let channels = self.animations.first().map_or(&[][..], |a| &a.channels);
        let own = channels.iter().filter(|c| c.path != GPath::Weights);
        let mut stack: Vec<usize> = own.map(|c| c.node).collect();
        let mut out = BTreeSet::new();
        while let Some(i) = stack.pop() {
            if out.insert(i) {
                stack.extend(&self.nodes[i].children);
            }
        }
        out
    }
}

/// Names for shapes: at most 32 letters, none empty or twice.
pub fn shape_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut used = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (i, name) in names.enumerate() {
        let mut name: String = name.chars().filter(|c| !c.is_control()).take(32).collect();
        if name.is_empty() || !used.insert(name.clone()) {
            name = format!("{name}shape{i}");
            used.insert(name.clone());
        }
        out.push(name);
    }
    out
}

/// Merge every drawn primitive into one mesh in world space (transformed by `m`).
pub fn flatten(doc: &Document, m: &DMat4) -> Imported {
    let mut weld = Welder::default();
    let mut faces: Vec<Face> = Vec::new();
    let mut colors: Vec<[f32; 3]> = Vec::new();
    let mut stack: Vec<(usize, DMat4)> = doc.roots.iter().map(|&r| (r, *m)).collect();
    while let Some((i, parent)) = stack.pop() {
        let node = &doc.nodes[i];
        let world = parent * node.matrix();
        if let Some(mi) = node.mesh {
            let flip = world.determinant() < 0.0;
            for p in &doc.meshes[mi].primitives {
                for f in &p.mesh.faces {
                    let mut corners: Vec<([f64; 3], [f32; 2])> = f
                        .indices
                        .iter()
                        .zip(&f.uvs)
                        .map(|(&v, uv)| {
                            (
                                world
                                    .transform_point3(DVec3::from_array(
                                        p.mesh.positions[v as usize],
                                    ))
                                    .to_array(),
                                *uv,
                            )
                        })
                        .collect();
                    if flip {
                        corners.reverse();
                    }
                    weld.face(&mut faces, &corners, f.tag.as_deref());
                    if !p.mesh.colors.is_empty() {
                        for &v in &f.indices {
                            let at = DVec3::from_array(p.mesh.positions[v as usize]);
                            let i = weld.index(world.transform_point3(at).to_array()) as usize;
                            if i >= colors.len() {
                                colors.resize(i + 1, [1.0; 3]);
                            }
                            colors[i] = p.mesh.colors[v as usize];
                        }
                    }
                }
            }
        }
        stack.extend(node.children.iter().map(|&c| (c, world)));
    }
    // White where a primitive has no colours, if another has.
    colors.resize(weld.positions.len(), [1.0; 3]);
    if colors.iter().all(|c| *c == [1.0; 3]) {
        colors.clear();
    }
    let mut mesh = Mesh {
        positions: weld.positions,
        faces,
        colors,
        smooth_deg: None,
    };
    let mut degs = doc.meshes.iter().flat_map(|m| &m.primitives);
    if let Some(d) = degs.next().map(|p| p.mesh.smooth_deg) {
        mesh.smooth_deg = d.filter(|_| degs.all(|p| p.mesh.smooth_deg == d));
    }
    let mut warnings = doc.warnings.clone();
    if doc.materials.len() > 1 {
        warnings.push("mesh.import merges all primitives into one mesh and drops materials; use scene.import to keep them".into());
    }
    if doc.meshes.iter().any(|m| !m.shapes.is_empty()) {
        warnings.push("mesh.import leaves out the shapes (morph targets) of the file; use scene.import to keep them".into());
    }
    crate::check_solid(&mut mesh, &mut warnings);
    Imported { mesh, warnings }
}
