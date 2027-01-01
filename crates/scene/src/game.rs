//! A scene made ready for a game engine: lighter copies of its meshes for far away and simple
//! shapes to collide with, under the names by which engines know them.

use crate::model::{MeshAsset, Node, Scene, Shapes, Skin};
use crate::ops::spots;
use engine3d_geometry::modify::{decimate, normals, triangulated};
use engine3d_geometry::{Face, Mesh};
use engine3d_physics::solid::{solids, Solid};
use engine3d_protocol as p;
use engine3d_protocol::{ErrorCode, ErrorInfo};
use glam::DVec3;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Meshes with fewer triangles get no lighter copies.
const LIGHT: usize = 120;
/// Most triangles of a mesh to collide with as it is, and of land.
const MOST: usize = 1000;
const LAND: usize = 4000;
/// An open surface this long is land, which is not rounded out.
const WIDE: f64 = 20.0;

fn bad(field: &str, m: impl Into<String>) -> ErrorInfo {
    ErrorInfo::new(ErrorCode::InvalidValue, m.into()).with_path(format!("/game/{field}"))
}

/// The scene with what the engine wants, and what there is to say about it.
pub fn ready(scene: &Scene, how: &p::GameFiles) -> Result<(Scene, Vec<String>), ErrorInfo> {
    use p::{Collision as C, GameEngine as E};
    let lods = match (&how.lods, how.engine) {
        (Some(l), _) => l.clone(),
        // These two make their own when they import.
        (None, E::Unreal | E::Godot) => Vec::new(),
        (None, _) => vec![0.5, 0.2, 0.07],
    };
    let falls = lods.windows(2).all(|w| w[1] < w[0]);
    if lods.len() > 6 || !falls || lods.iter().any(|l| !(0.001..1.0).contains(l)) {
        let m = "lods are at most 6 shares of the triangles, each smaller than the one before";
        return Err(bad("lods", m).with_hint("Such as [0.5, 0.2, 0.07]."));
    }
    let collision = how.collision.unwrap_or_default();
    if collision == C::Mesh && how.engine == E::Unreal {
        let m = "Unreal takes only rounded-out shapes from a file: pieces, hull or box";
        return Err(bad("collision", m));
    }
    let mut own: BTreeMap<String, C> = BTreeMap::new();
    for (name, c) in &how.collision_of {
        let field = format!("collision_of/{name}");
        if *c == C::Mesh && how.engine == E::Unreal {
            let m = "Unreal takes only rounded-out shapes from a file: pieces, hull or box";
            return Err(bad(&field, m));
        }
        let some = crate::ops::with_below(scene, name);
        if some.is_empty() {
            return Err(bad(&field, format!("there is no node '{name}'")));
        }
        for id in some {
            // What names it more closely counts.
            let closer = |old: &str| old.len() >= name.len() && old != name;
            let taken = how
                .collision_of
                .keys()
                .filter(|o| closer(o))
                .any(|o| crate::ops::with_below(scene, o).contains(&id));
            if !taken {
                own.insert(id, *c);
            }
        }
    }
    let drawn = |n: &Node| n.mesh.as_ref().and_then(|m| scene.meshes.get(m));
    let long = |id: &str| drawn(&scene.nodes[id]).map_or(0.0, |m| size(&m.mesh));
    let most = scene.nodes.keys().map(|id| long(id)).fold(0.0, f64::max);

    let mut out = scene.clone();
    let (mut lighter, mut shapes) = (Lighter::default(), BTreeMap::new());
    let (mut before, mut after) = (0usize, vec![0usize; lods.len()]);
    let (mut solid_count, mut moving, mut bent) = (0usize, Vec::new(), 0usize);
    let mut lands = Vec::new();
    for (id, node) in &scene.nodes {
        let Some(asset) = drawn(node) else { continue };
        if !node.visible || made_before(id) {
            continue;
        }
        let mesh_id = node.mesh.as_deref().unwrap_or_default();
        let whole = asset.mesh.triangle_count();
        let mut shown = id.clone();
        if asset.moves.is_some() {
            moving.push(id.as_str());
        } else if !lods.is_empty() {
            before += whole;
            let skin = node
                .skin
                .as_ref()
                .and_then(|s| scene.skins.get_key_value(s));
            let made = lighter.of(mesh_id, asset, skin, &lods);
            for (k, n) in after.iter_mut().enumerate() {
                *n += made.get(k).or(made.last()).map_or(whole, |m| m.triangles);
            }
            let taken = |k| scene.nodes.contains_key(&format!("{id}_LOD{k}"));
            if !made.is_empty() && !(0..=made.len()).any(taken) {
                shown = format!("{id}_LOD0");
                split(&mut out, id, &shown, made);
            }
        }
        let asked = own.get(id).copied();
        let collision = asked.unwrap_or(collision);
        if collision == C::None || asset.moves.is_some() {
            continue;
        }
        if node.skin.is_some() {
            bent += 1;
            continue;
        }
        // Pictures stuck on, screws and buttons only cost time.
        if asked.is_none() && (node.one || size(&asset.mesh) < most * 0.04) {
            continue;
        }
        // Land is walked on as it lies.
        let land = asked.is_none()
            && collision == C::Pieces
            && !asset.topology.closed_manifold
            && whole >= LIGHT
            && size(&asset.mesh) * largest(&node.local.scale) > WIDE;
        if land && how.engine == E::Unreal {
            lands.push(id.as_str());
            continue;
        }
        let collision = if land { C::Mesh } else { collision };
        let list = shapes
            .entry((mesh_id, land, collision as u8))
            .or_insert_with(|| {
                let most = if land { LAND } else { MOST };
                collide(mesh_id, &asset.mesh, collision, most, &mut out)
            });
        for (k, mesh) in list.iter().enumerate() {
            let name = match (how.engine, collision) {
                (E::Unreal, _) => format!("UCX_{shown}_{k:02}"),
                (E::Godot, C::Mesh) => format!("{id}_solid{k}-colonly"),
                (E::Godot, _) => format!("{id}_solid{k}-convcolonly"),
                (_, C::Mesh) => format!("{id}_collider{k}_mesh"),
                _ => format!("{id}_collider{k}"),
            };
            add(&mut out, id, &name, mesh, None);
            solid_count += 1;
        }
    }
    let mut told = Vec::new();
    if before > 0 {
        let steps: Vec<String> = after.iter().map(ToString::to_string).collect();
        told.push(format!(
            "game: {before} triangles, and {} in the lighter copies (_LOD1 and on)",
            steps.join(", ")
        ));
    }
    if solid_count > 0 {
        told.push(match how.engine {
            E::Unity => format!("game: {solid_count} shapes to collide with, *_collider*: give them a Mesh Collider (Convex, but not *_mesh) and take their Mesh Renderer away"),
            E::Unreal => format!("game: {solid_count} shapes to collide with, UCX_*, which Unreal takes as such"),
            E::Godot => format!("game: {solid_count} shapes to collide with, *colonly, which Godot makes into static bodies"),
            E::Other => format!("game: {solid_count} shapes to collide with, *_collider*: not to be shown"),
        });
    }
    if how.engine == E::Unreal && before > 0 {
        told.push("game: Unreal shows the lighter copies as meshes of their own; to have it make them by itself leave lods out".to_owned());
    }
    if bent > 0 && collision != C::None {
        told.push(format!("game: {bent} meshes bend with a skeleton and got no shapes to collide with; use the engine's capsules"));
    }
    if !lands.is_empty() {
        told.push(format!(
            "game: {} is land and got no shape: in Unreal set its collision to `Use Complex Collision As Simple`",
            lands.join(", ")
        ));
    }
    if !moving.is_empty() {
        told.push(format!(
            "game: {} changes shape over time and stays as it is",
            moving.join(", ")
        ));
    }
    Ok((out, told))
}

/// Whether its name says that it is a lighter copy or a shape to collide with already.
fn made_before(id: &str) -> bool {
    let lod = id.rsplit_once("_LOD");
    lod.is_some_and(|(_, k)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
        || ["UCX_", "UBX_", "USP_", "UCP_"]
            .iter()
            .any(|s| id.starts_with(s))
        || id.ends_with("-colonly")
        || id.ends_with("-convcolonly")
}

fn largest(v: &[f64; 3]) -> f64 {
    v.iter().fold(0.0, |a, v| a.max(v.abs()))
}

fn size(m: &Mesh) -> f64 {
    let b = m.local_bounds();
    (b.max - b.min).length()
}

/// A lighter copy: its mesh and the skin that goes with it.
struct Copy {
    name: String,
    asset: MeshAsset,
    skin: Option<(String, Arc<Skin>)>,
    triangles: usize,
}

/// Lighter copies made so far, by mesh and skin: what many nodes show is made once.
#[derive(Default)]
struct Lighter(BTreeMap<(String, Option<String>), Vec<Copy>>);

impl Lighter {
    fn of(
        &mut self,
        id: &str,
        asset: &MeshAsset,
        skin: Option<(&String, &Arc<Skin>)>,
        lods: &[f64],
    ) -> &[Copy] {
        let key = (id.to_owned(), skin.map(|s| s.0.clone()));
        self.0
            .entry(key)
            .or_insert_with(|| lighter(id, asset, skin, lods))
    }
}

fn lighter(
    id: &str,
    asset: &MeshAsset,
    skin: Option<(&String, &Arc<Skin>)>,
    lods: &[f64],
) -> Vec<Copy> {
    let whole = asset.mesh.triangle_count();
    let mut out: Vec<Copy> = Vec::new();
    if whole < LIGHT {
        return out;
    }
    let full = triangulated(&asset.mesh);
    let mut from = full.clone();
    for share in lods {
        let target = ((whole as f64 * share) as usize).max(12);
        let low = decimate(&from, target);
        let last = out.last().map_or(whole, |c| c.triangles);
        // Where nothing more can go without holes, a copy would only take room.
        if low.faces.is_empty() || low.faces.len() * 10 > last * 9 {
            break;
        }
        let k = out.len() + 1;
        from = low.clone();
        let triangles = low.faces.len();
        let (asset, skin) = follow(&full, asset, skin, low, k);
        out.push(Copy {
            name: format!("{id}_LOD{k}"),
            asset,
            skin,
            triangles,
        });
    }
    out
}

/// What bends and shapes the full mesh, for the points of the lighter one.
fn follow(
    full: &Mesh,
    asset: &MeshAsset,
    skin: Option<(&String, &Arc<Skin>)>,
    low: Mesh,
    k: usize,
) -> (MeshAsset, Option<(String, Arc<Skin>)>) {
    if skin.is_none() && asset.shapes.is_none() {
        return (MeshAsset::new(low), None);
    }
    let ways = normals(&low);
    let places: Vec<(DVec3, DVec3)> = low
        .positions
        .iter()
        .map(|p| DVec3::from_array(*p))
        .zip(ways)
        .collect();
    let on = spots(full, &places);
    let asset = match &asset.shapes {
        None => MeshAsset::new(low),
        Some(all) => {
            let of = |by: &Vec<[f32; 3]>| {
                let one = |(of, share): &([usize; 3], [f64; 3])| {
                    let at = |k: usize| glam::Vec3::from_array(by[of[k]]).as_dvec3() * share[k];
                    (at(0) + at(1) + at(2)).as_vec3().to_array()
                };
                on.iter().map(one).collect()
            };
            let shapes: Shapes = all.iter().map(|(n, by)| (n.clone(), of(by))).collect();
            MeshAsset::shaped(low, shapes)
        }
    };
    let skin = skin.map(|(name, s)| {
        let (mut slots, mut shares) = (Vec::new(), Vec::new());
        for (of, share) in &on {
            let mut sum: BTreeMap<u16, f64> = BTreeMap::new();
            for k in 0..3 {
                for (j, w) in s.joint_indices[of[k]].iter().zip(s.weights[of[k]]) {
                    *sum.entry(*j).or_default() += f64::from(w) * share[k];
                }
            }
            let mut all: Vec<(u16, f64)> = sum.into_iter().filter(|w| w.1 > 0.0).collect();
            all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            all.truncate(4);
            let whole: f64 = all.iter().map(|w| w.1).sum();
            let (mut slot, mut weight) = ([0u16; 4], [0f32; 4]);
            for (k, (j, w)) in all.into_iter().enumerate() {
                (slot[k], weight[k]) = (j, (w / whole) as f32);
            }
            slots.push(slot);
            shares.push(weight);
        }
        let (joints, binds) = (s.joints.clone(), s.inverse_bind.clone());
        let made = Skin::new(asset.hash.clone(), joints, binds, slots, shares);
        (format!("{name}_LOD{k}"), Arc::new(made))
    });
    (asset, skin)
}

/// Turns a node with a mesh into one with the mesh and its lighter copies below it.
fn split(out: &mut Scene, id: &str, first: &str, copies: &[Copy]) {
    let Some(node) = out.nodes.get_mut(id) else {
        return;
    };
    let n = Arc::make_mut(node);
    let part = Node {
        parent: Some(id.to_owned()),
        children: Vec::new(),
        local: Default::default(),
        whole: None,
        ..n.clone()
    };
    (n.mesh, n.material, n.skin) = (None, None, None);
    n.materials.clear();
    n.shapes.clear();
    let names: Vec<String> = std::iter::once(first.to_owned())
        .chain((1..=copies.len()).map(|k| format!("{id}_LOD{k}")))
        .collect();
    // Before what was below it, where engines look for them.
    n.children.splice(0..0, names.iter().cloned());
    for c in copies {
        out.meshes
            .entry(c.name.clone())
            .or_insert_with(|| c.asset.clone());
        if let Some((name, skin)) = &c.skin {
            out.skins.insert(name.clone(), skin.clone());
        }
    }
    let keys: Vec<(String, _)> = out
        .shape_tracks
        .iter()
        .filter(|(k, _)| k.0 == id)
        .map(|(k, t)| (k.1.clone(), t.clone()))
        .collect();
    out.shape_tracks.retain(|k, _| k.0 != id);
    for (k, name) in names.into_iter().enumerate() {
        for (shape, track) in &keys {
            out.shape_tracks
                .insert((name.clone(), shape.clone()), track.clone());
        }
        let mut one = part.clone();
        if let Some(c) = k.checked_sub(1).and_then(|k| copies.get(k)) {
            one.mesh = Some(c.name.clone());
            one.skin = c.skin.as_ref().map(|s| s.0.clone());
        }
        out.nodes.insert(name, Arc::new(one));
    }
}

fn add(out: &mut Scene, parent: &str, name: &str, mesh: &str, material: Option<String>) {
    let node = Node {
        parent: Some(parent.to_owned()),
        children: Vec::new(),
        mesh: Some(mesh.to_owned()),
        material,
        materials: BTreeMap::new(),
        local: Default::default(),
        visible: true,
        skin: None,
        shapes: BTreeMap::new(),
        whole: None,
        one: false,
    };
    out.nodes.insert(name.to_owned(), Arc::new(node));
    if let Some(n) = out.nodes.get_mut(parent) {
        Arc::make_mut(n).children.push(name.to_owned());
    }
}

/// Meshes to collide with in place of one; their names.
fn collide(id: &str, mesh: &Mesh, how: p::Collision, most: usize, out: &mut Scene) -> Vec<String> {
    let full = triangulated(mesh);
    let made: Vec<Mesh> = if how == p::Collision::Mesh {
        vec![match full.faces.len() > most {
            true => decimate(&full, most),
            false => full,
        }]
    } else {
        let points: Vec<DVec3> = full
            .positions
            .iter()
            .map(|p| DVec3::from_array(*p))
            .collect();
        let corner = |f: &Face| [f.indices[0], f.indices[1], f.indices[2]];
        let triangles: Vec<[u32; 3]> = full.faces.iter().map(corner).collect();
        let how = match how {
            p::Collision::Box => Solid::Box,
            p::Collision::Hull => Solid::Hull,
            _ => Solid::Pieces,
        };
        let shape = |(points, triangles): (Vec<DVec3>, Vec<[u32; 3]>)| Mesh {
            positions: points.iter().map(DVec3::to_array).collect(),
            faces: triangles
                .iter()
                .map(|t| Face {
                    indices: t.to_vec(),
                    uvs: Vec::new(),
                    tag: None,
                })
                .collect(),
            colors: Vec::new(),
            smooth_deg: Some(0.0),
        };
        solids(&points, &triangles, how)
            .into_iter()
            .map(shape)
            .collect()
    };
    let mut names = Vec::new();
    for (k, mut m) in made.into_iter().enumerate() {
        m.colors.clear();
        for f in &mut m.faces {
            f.tag = None;
            f.uvs.clear();
        }
        let name = format!("{id}_solid{k}");
        out.meshes.insert(name.clone(), MeshAsset::new(m));
        names.push(name);
    }
    names
}
