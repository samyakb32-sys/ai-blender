//! Light kept in pictures: everything that stands still gets places in a few shared pictures, a
//! renderer finds the light at each of them, and the surfaces then shine with what they would send
//! on. They are black otherwise, so no viewer lights them a second time, and keep their gloss.

use crate::eval::Pose;
use crate::model::{Kind, Light, Material, MeshAsset, Scene, TextureAsset};
use crate::ops::{corners, is_hair, placed, Pictures};
use engine3d_geometry::bake::{self, Kept, Texels};
use engine3d_geometry::{onto, Face, Mesh};
use glam::{DMat3, DVec3, Vec3};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Metres to a texel at which a picture is fine enough not to take another.
const FINE: f64 = 0.006;
/// Most triangles of one thing, and of all.
const MOST: usize = 400_000;
const ALL: usize = 3_000_000;
/// Brightest light kept, beside what shows as white: brighter things only look white too.
const WHITE: f32 = 5.0;
/// Moments at which things are looked at to see whether they move.
const LOOKS: i64 = 40;

/// A place whose light is wanted, and the ways out of the surface: as it is shaded and as it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub at: [f32; 3],
    pub normal: [f32; 3],
    pub face: [f32; 3],
}

/// Places around and from top to bottom in a [`View`].
pub const VIEW: [usize; 2] = [64, 32];

/// What is seen from one place in all directions: +x at the left edge, then +z; straight up at
/// the top. Light and how far away it comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub at: [f32; 3],
    pub light: Vec<[f32; 4]>,
}

/// What a renderer found.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// What a white matt surface would send on at each spot, and how far off that may be,
    /// squared, both times the exposure: less than nothing where nobody can look.
    /// Straight from lamps, and all the rest.
    pub light: Vec<[([f32; 3], f32); 2]>,
    /// From some places between the surfaces, for mirrors and things that move there.
    pub views: Vec<View>,
    pub exposure: f32,
}

/// One thing in a picture.
struct Item {
    node: String,
    /// Its faces in the joined mesh.
    first: usize,
    /// Turned inside out by a mirroring: corners go the other way round.
    flipped: bool,
}

struct Page {
    items: Vec<Item>,
    joined: Mesh,
    part: Vec<u32>,
    pieces: Vec<onto::Piece>,
    /// At half the size: light changes more slowly than colours.
    on: Texels,
    /// Which texels have a spot, in order.
    used: Vec<u32>,
}

/// What is to be lit.
pub struct Plan {
    /// Without the things that move, whose shadows would stay behind.
    pub scene: Scene,
    pub spots: Vec<Spot>,
    pages: Vec<Page>,
    size: usize,
    left: BTreeMap<&'static str, Vec<String>>,
}

/// The last moment at which something changes.
fn end(scene: &Scene) -> f64 {
    let tracks = scene.tracks.values().chain(scene.shape_tracks.values());
    let last = tracks.filter_map(|t| t.keys.last().map(|k| k.0)).max();
    last.unwrap_or(0) as f64 / 960.0
}

/// Nodes that are not always in the same place.
fn movers(scene: &Scene) -> BTreeSet<String> {
    let last = end(scene);
    let rest = Pose::evaluate(scene, Some(0.0)).world;
    let mut out = BTreeSet::new();
    let steps = if last > 0.0 { LOOKS } else { 0 };
    for k in 1..=steps {
        let now = Pose::evaluate(scene, Some(last * k as f64 / LOOKS as f64));
        for (id, m) in &now.world {
            if rest.get(id).is_none_or(|r| !r.abs_diff_eq(*m, 1e-5)) {
                out.insert(id.clone());
            }
        }
    }
    out
}

/// Finds places for everything that can have its light kept. `Err` says why nothing can.
pub fn plan(scene: &Scene, size: usize, maps: usize, frame: f64) -> Result<Plan, String> {
    let movers = movers(scene);
    let pose = Pose::evaluate(scene, Some(frame));
    let changing = scene.changers(Kind::Material);
    let mut left: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut lit = scene.clone();
    // What goes in: the node, its mesh in the world, whether mirrored, and how large it is.
    let mut things: Vec<(String, Mesh, bool, f64, f64)> = Vec::new();
    let mut total = 0;
    for (id, node) in &scene.nodes {
        let Some(asset) = node.mesh.as_ref().and_then(|m| scene.meshes.get(m)) else {
            continue;
        };
        if asset.mesh.faces.is_empty() && asset.moves.is_none() || !scene.effectively_visible(id) {
            continue;
        }
        let bends = Pose::skin_of(scene, id).is_some_and(|s| {
            let all = s.joints.iter();
            all.into_iter().any(|j| movers.contains(j.as_str()))
        });
        let shaped = scene.shape_tracks.keys().any(|k| k.0 == *id);
        if asset.moves.is_some() || bends || shaped || movers.contains(id) {
            Arc::make_mut(lit.nodes.get_mut(id).expect("a copy of it")).mesh = None;
            left.entry("moves").or_default().push(id.clone());
            continue;
        }
        let used = node.materials.values().chain(&node.material);
        let used: Vec<&String> = used.collect();
        let any = |test: &dyn Fn(&Material) -> bool| {
            let all = used.iter().filter_map(|m| scene.materials.get(*m));
            all.into_iter().any(|m| test(m))
        };
        let film = |m: &Material| {
            let all = m.textures.values().filter_map(|t| scene.textures.get(t));
            all.into_iter().any(|t| t.film.is_some())
        };
        let count = asset.mesh.triangle_count();
        let why = if node.skin.is_some() || !node.shapes.is_empty() || is_hair(&asset.mesh) {
            Some("is a body or hair")
        } else if any(&|m| m.transmission > 0.05 || m.blends() || m.alpha_cutoff.is_some()) {
            Some("is see-through")
        } else if any(&|m| m.emissive != [0.0; 3]) {
            Some("glows by itself")
        } else if any(&film) || used.iter().any(|m| changing.contains(&m.as_str())) {
            Some("changes its look")
        } else if count > MOST || total + count > ALL {
            Some("has too many triangles")
        } else {
            None
        };
        if let Some(why) = why {
            left.entry(why).or_default().push(id.clone());
            continue;
        }
        let m = pose.world[id];
        let flipped = m.determinant() < 0.0;
        let place = |p: &[f64; 3]| m.transform_point3(DVec3::from_array(*p)).to_array();
        let faces = asset.mesh.faces.iter().map(|f| {
            let mut indices = f.indices.clone();
            if flipped {
                indices.reverse();
            }
            Face {
                indices,
                uvs: Vec::new(),
                tag: None,
            }
        });
        let mesh = Mesh {
            positions: asset.mesh.positions.iter().map(place).collect(),
            faces: faces.collect(),
            colors: Vec::new(),
            smooth_deg: asset.mesh.smooth_deg,
        };
        let b = mesh.local_bounds();
        let long = (b.max - b.min).length();
        let area: f64 = (0..mesh.faces.len()).map(|f| wide(&mesh, f)).sum();
        if area.is_nan() || area <= 0.0 || !long.is_finite() {
            continue;
        }
        total += count;
        things.push((id.clone(), mesh, flipped, long, area));
    }
    if things.is_empty() {
        let mut m = "nothing here can keep its light".to_owned();
        for (why, ids) in &left {
            m += &format!("; {} {why}", some(ids));
        }
        return Err(m);
    }
    // Small things get finer texels than walls.
    let long = things.iter().map(|t| t.3).fold(0.0, f64::max);
    let scale = |l: f64| (long / l.max(long * 0.005)).sqrt().min(6.0);
    let need: f64 = things.iter().map(|t| t.4 * scale(t.3).powi(2)).sum();
    let fits = (size as f64 * FINE).powi(2) * 0.5;
    let count = ((need / fits).ceil() as usize)
        .clamp(1, maps)
        .min(things.len());
    things.sort_by(|a, b| b.4.total_cmp(&a.4).then(a.0.cmp(&b.0)));
    let mut bins: Vec<(f64, Vec<_>)> = (0..count).map(|_| (0.0, Vec::new())).collect();
    for t in things {
        let bin = (bins.iter_mut()).min_by(|a, b| a.0.total_cmp(&b.0));
        let bin = bin.expect("at least one");
        bin.0 += t.4 * scale(t.3).powi(2);
        bin.1.push(t);
    }

    let mut pictures = Pictures::new(scene);
    let mut spots = Vec::new();
    let mut pages = Vec::new();
    for (_, things) in bins {
        let mut joined = Mesh::default();
        let (mut items, mut part, mut pieces) = (Vec::new(), Vec::new(), Vec::new());
        let mut scales = Vec::new();
        for (id, mesh, flipped, long, _) in things {
            let node = &scene.nodes[&id];
            let asset = &scene.meshes[node.mesh.as_deref().unwrap_or_default()];
            // One piece for each of its materials.
            let of: Vec<Option<&String>> = asset.mesh.faces.iter().map(|f| worn(node, f)).collect();
            let kinds: BTreeSet<Option<&String>> = of.iter().copied().collect();
            let kinds: Vec<Option<&String>> = kinds.into_iter().collect();
            let start = pieces.len() as u32;
            let m = pose.world[&id];
            let turn = DMat3::from_mat4(m).inverse().transpose();
            let drawn = corners(&asset.mesh);
            let faces = asset.mesh.to_draw_mesh().triangle_face;
            for kind in &kinds {
                let plain = Material::default();
                let material = kind.and_then(|k| scene.materials.get(k));
                let material = material.map_or(&plain, |m| &**m);
                let mut own: Vec<onto::Corner> = Vec::new();
                for (t, c) in drawn.chunks_exact(3).enumerate() {
                    if of[faces[t] as usize] != *kind {
                        continue;
                    }
                    let moved = |c: &onto::Corner| onto::Corner {
                        p: m.transform_point3(c.p.as_dvec3()).as_vec3(),
                        n: (turn * c.n.as_dvec3()).normalize_or_zero().as_vec3(),
                        ..*c
                    };
                    let mut c = [moved(&c[0]), moved(&c[1]), moved(&c[2])];
                    if flipped {
                        c.swap(1, 2);
                    }
                    own.extend(c);
                }
                pieces.push(onto::Piece {
                    paint: pictures.paint(material),
                    loose: false,
                    corners: placed(own, &material.place),
                });
            }
            let first = joined.faces.len();
            let base = joined.positions.len() as u32;
            joined.positions.extend(mesh.positions);
            for (mut f, kind) in mesh.faces.into_iter().zip(&of) {
                f.indices.iter_mut().for_each(|i| *i += base);
                joined.faces.push(f);
                let k = kinds.iter().position(|k| k == kind).unwrap_or(0);
                part.push(start + k as u32);
                scales.push(scale(long));
            }
            items.push(Item {
                node: id,
                first,
                flipped,
            });
        }
        let joined = bake::atlas_with(&joined, |f| scales[f]);
        let on = Texels::new(&joined, size / 2);
        let d = on.draw();
        let mut used = Vec::new();
        for i in 0..on.size * on.size {
            let Some((t, p, [_, _, n])) = on.place(i) else {
                continue;
            };
            let q = [0, 1, 2].map(|k| {
                let v = d.indices[t as usize * 3 + k] as usize;
                Vec3::from_array(d.positions[v])
            });
            let face = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or(n);
            used.push(i as u32);
            spots.push(Spot {
                at: p.to_array(),
                normal: n.to_array(),
                face: face.to_array(),
            });
        }
        pages.push(Page {
            items,
            joined,
            part,
            pieces,
            on,
            used,
        });
    }
    Ok(Plan {
        scene: lit,
        spots,
        pages,
        size,
        left,
    })
}

fn wide(mesh: &Mesh, face: usize) -> f64 {
    let at = |v: u32| DVec3::from_array(mesh.positions[v as usize]);
    let f = &mesh.faces[face].indices;
    let fan = f.windows(2).skip(1);
    fan.map(|w| (at(w[0]) - at(f[0])).cross(at(w[1]) - at(f[0])))
        .sum::<DVec3>()
        .length()
        / 2.0
}

/// The material of a face.
fn worn<'a>(node: &'a crate::model::Node, face: &Face) -> Option<&'a String> {
    let named = face.tag.as_ref().and_then(|t| node.materials.get(t));
    named.or(node.material.as_ref())
}

fn some(ids: &[String]) -> String {
    match ids.len() {
        n if n > 4 => format!("{} and {} more", ids[..3].join(", "), n - 3),
        _ => ids.join(", "),
    }
}

impl Plan {
    /// The scene that shines with the light found.
    pub fn finish(self, scene: &Scene, found: &Found) -> Result<(Scene, Vec<String>), String> {
        let mut out = scene.clone();
        let light = &found.light;
        let mut told = Vec::new();
        let free = |out: &Scene, mut id: String| {
            while out.kind_of(&id).is_some() {
                id.push('_');
            }
            id
        };
        let n = self.size;
        let mut next = 0;
        let (mut count, mut finest, mut coarsest) = (0, f32::INFINITY, 0.0f32);
        for (k, page) in self.pages.iter().enumerate() {
            let own = &light[next..next + page.used.len()];
            let places = &self.spots[next..next + page.used.len()];
            next += page.used.len();
            let found = spread(page, places, own);
            let long = {
                let b = page.joined.local_bounds();
                (b.max - b.min).length() as f32
            };
            let how = onto::How {
                size: n,
                reach: long * 2e-4,
                over: 0.0,
                shade: 0.0,
            };
            let maps = onto::bake(&page.joined, &page.part, &page.pieces, &how);
            let texel = page.on.texel() / 2.0;
            (finest, coarsest) = (finest.min(texel), coarsest.max(texel));
            let half = page.on.size;
            let at = |i: usize| -> Vec3 {
                // Between the four places around it.
                let to = |v: usize| {
                    let v = (v as f32 + 0.5) / 2.0 - 0.5;
                    let low = v.floor().max(0.0);
                    let high = (low as usize + 1).min(half - 1);
                    (low as usize, high, (v - low).clamp(0.0, 1.0))
                };
                let ((x, x2, u), (y, y2, v)) = (to(i % n), to(i / n));
                let row = |y: usize| found[y * half + x].lerp(found[y * half + x2], u);
                row(y).lerp(row(y2), v)
            };
            let shine: Vec<Vec3> = (0..n * n)
                .map(|i| maps.color[i] * (0.96 * (1.0 - maps.surface[i].z)) * at(i))
                .collect();
            // Nearly all of it fits in what the picture can hold.
            let mut all: Vec<f32> = shine.iter().step_by(7).map(|c| c.max_element()).collect();
            all.sort_by(f32::total_cmp);
            let most = all[(all.len() - 1) * 999 / 1000].clamp(1e-3, WHITE);
            let bytes: Vec<u8> = shine
                .iter()
                .flat_map(|c| (*c / most).to_array())
                .map(byte)
                .collect();
            let jpeg = engine3d_import::image::jpeg(&bytes, n as u32, 96)?;
            let light_id = free(&out, format!("light_{k}"));
            let asset = TextureAsset {
                hash: blake3::hash(&jpeg).to_hex()[..32].to_owned(),
                bytes: Arc::new(jpeg),
                width: n as u32,
                height: n as u32,
                mime: "image/jpeg",
                film: None,
            };
            out.textures.insert(light_id.clone(), asset);

            // Each material once more for this picture.
            let mut made: BTreeMap<Option<String>, String> = BTreeMap::new();
            let mut more: BTreeMap<&str, String> = BTreeMap::new();
            for item in &page.items {
                let node = scene.nodes[&item.node].clone();
                let mesh_id = node.mesh.clone().unwrap_or_default();
                let mut mesh = Mesh::clone(&scene.meshes[&mesh_id].mesh);
                let painted = !mesh.colors.is_empty();
                mesh.colors.clear();
                for (f, with) in mesh.faces.iter_mut().zip(&page.joined.faces[item.first..]) {
                    f.uvs.clone_from(&with.uvs);
                    if item.flipped {
                        f.uvs.reverse();
                    }
                }
                let mut wear = |id: Option<&String>, out: &mut Scene| -> Result<String, String> {
                    let key = id.cloned();
                    if let Some(m) = made.get(&key) {
                        return Ok(m.clone());
                    }
                    let old = id.and_then(|m| scene.materials.get(m));
                    let old = old.map(|m| Material::clone(m)).unwrap_or_default();
                    let mut new = old.clone();
                    new.place = Default::default();
                    new.textures = BTreeMap::from([("emissive".to_owned(), light_id.clone())]);
                    new.emissive = [f64::from(most); 3];
                    new.finish.sheen = [0.0; 3];
                    new.finish.subsurface = 0.0;
                    let metal = old.metallic as f32;
                    let mut extra = |slot: &str, what: &'static str, out: &mut Scene| {
                        let id = match more.get(what) {
                            Some(id) => id.clone(),
                            None => {
                                let png = match what {
                                    "normal" => bake::png(&maps.normal, None, n, Kept::Signed),
                                    "surface" => bake::png(&maps.surface, None, n, Kept::Plain),
                                    _ => {
                                        let c =
                                            (0..n * n).map(|i| maps.color[i] * maps.surface[i].z);
                                        bake::png(&c.collect::<Vec<_>>(), None, n, Kept::Color)
                                    }
                                };
                                let id = free(out, format!("{what}_{k}"));
                                out.textures
                                    .insert(id.clone(), TextureAsset::from_png(png)?);
                                more.insert(what, id.clone());
                                id
                            }
                        };
                        new.textures.insert(slot.to_owned(), id);
                        Ok::<(), String>(())
                    };
                    let has = |s: &str| old.textures.contains_key(s);
                    if has("normal") {
                        extra("normal", "normal", out)?;
                    }
                    let rough = has("metallic_roughness") || has("roughness");
                    if rough {
                        extra("metallic_roughness", "surface", out)?;
                    }
                    let tinted = metal > 0.0 && (has("base_color") || painted || rough);
                    if tinted {
                        extra("base_color", "metal", out)?;
                    }
                    if rough {
                        (new.metallic, new.roughness) = (1.0, 1.0);
                    }
                    let [r, g, b, _] = old.base_color;
                    let c = [r, g, b].map(|v| v * old.metallic);
                    new.base_color = match tinted {
                        true => [1.0; 4],
                        false => [c[0], c[1], c[2], 1.0],
                    };
                    let name = id.map_or("plain", |s| s.as_str());
                    let name = free(out, format!("{name}_lit{k}"));
                    out.materials.insert(name.clone(), Arc::new(new));
                    made.insert(key, name.clone());
                    Ok(name)
                };
                let mut new = crate::model::Node::clone(&node);
                new.material = Some(wear(node.material.as_ref(), &mut out)?);
                for m in new.materials.values_mut() {
                    *m = wear(Some(&*m), &mut out)?;
                }
                let id = free(&out, format!("{}_lit", item.node));
                out.meshes.insert(id.clone(), MeshAsset::new(mesh));
                new.mesh = Some(id);
                out.nodes.insert(item.node.clone(), Arc::new(new));
                count += 1;
            }
        }
        // Glow is told beside what shows as white, so the lamps for what moves are too: then the
        // file looks right in any viewer, without setting how bright it is.
        let dim = f64::from(found.exposure);
        for l in out.lights.values_mut() {
            match Arc::make_mut(l) {
                Light::Directional { lux, .. } => *lux *= dim,
                Light::Point { lumens, .. }
                | Light::Spot { lumens, .. }
                | Light::Area { lumens, .. } => *lumens *= dim,
            }
        }
        for ((id, what), track) in &mut out.values {
            if scene.lights.contains_key(id) && matches!(what.as_str(), "lux" | "lumens") {
                let all = Arc::make_mut(track).keys.iter_mut();
                all.for_each(|(_, v)| v.iter_mut().for_each(|v| *v *= dim));
            }
        }
        // What nothing uses any more would only make the file larger.
        let used: BTreeSet<String> = out.nodes.values().filter_map(|n| n.mesh.clone()).collect();
        out.meshes.retain(|id, _| used.contains(id));
        let of = |n: &Arc<crate::model::Node>| -> Vec<String> {
            n.materials.values().chain(&n.material).cloned().collect()
        };
        let used: BTreeSet<String> = out.nodes.values().flat_map(of).collect();
        out.materials.retain(|id, _| used.contains(id));
        let of = |m: &Arc<Material>| -> Vec<String> { m.textures.values().cloned().collect() };
        let used: BTreeSet<String> = out.materials.values().flat_map(of).collect();
        out.textures.retain(|id, _| used.contains(id));
        told.push(format!(
            "baked_light: {count} things keep their light in {} picture{} of {n} x {n}, a texel {:.1} to {:.1} mm wide",
            self.pages.len(),
            if self.pages.len() == 1 { "" } else { "s" },
            finest * 1000.0,
            coarsest * 1000.0
        ));
        for (why, ids) in &self.left {
            told.push(format!(
                "baked_light: {} {why}: lit by the viewer instead",
                some(ids)
            ));
        }
        let changes = scene.changers(Kind::Light);
        if !changes.is_empty() {
            let ids: Vec<String> = changes.iter().map(|s| (*s).to_owned()).collect();
            told.push(format!(
                "baked_light: {} changes over time, its light on still things does not",
                some(&ids)
            ));
        }
        Ok((out, told))
    }
}

/// The light at every texel: without grain, and beyond the edges what is beside them.
fn spread(page: &Page, spots: &[Spot], light: &[[([f32; 3], f32); 2]]) -> Vec<Vec3> {
    let n = page.on.size;
    let mut both = [
        vec![(Vec3::ZERO, 0.0); n * n],
        vec![(Vec3::ZERO, 0.0); n * n],
    ];
    let mut places = vec![None; n * n];
    for ((i, s), found) in page.used.iter().zip(spots).zip(light) {
        if found[0].1 < 0.0 {
            continue;
        }
        for (all, (c, off)) in both.iter_mut().zip(found) {
            all[*i as usize] = (Vec3::from_array(*c), *off);
        }
        places[*i as usize] = Some((Vec3::from_array(s.at), Vec3::from_array(s.normal)));
    }
    let [near, rest] = &mut both;
    bake::calm(near, &places, &page.on, false);
    bake::calm(rest, &places, &page.on, true);
    let mut map: Vec<Vec3> = near.iter().zip(&*rest).map(|(a, b)| a.0 + b.0).collect();
    let known = places.iter().map(Option::is_some).collect();
    bake::fill(&mut map, known, n, 24);
    map
}

fn byte(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let v = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round() as u8
}
