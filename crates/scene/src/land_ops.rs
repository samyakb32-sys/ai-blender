//! Landscapes.

use super::super::{finite, new_id, Changes, Ctx};
use super::node_ops::material_nodes;
use super::physics_ops::{invalid, ranged};
use super::positive;
use crate::model::{MeshAsset, Scene};
use engine3d_geometry::land::{surface, Kind, Lake, Land, Level, River, Road, Shaped, Water, LIES};
use engine3d_geometry::{Face, Mesh};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, TerrainKind};
use glam::{DVec2, DVec3};
use serde_json::json;

const MAX_PLACES: usize = 100;
const MAX_POINTS: usize = 500;

pub fn mesh_terrain(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshTerrain,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |f: &str, m: String| invalid(cx, f, &o.id, m);
    let size = o.size.unwrap_or([400.0, 400.0]);
    for s in size {
        if !(1.0..=100_000.0).contains(&finite(cx, "size", s)?) {
            return Err(bad("size", format!("must be 1 to 100000 m, got {s}")));
        }
    }
    let long = size[0].max(size[1]);
    if long > 20.0 * size[0].min(size[1]) {
        return Err(bad(
            "size",
            "one side is more than 20 times the other".into(),
        ));
    }
    let (kind, share) = match o.kind {
        TerrainKind::Mountains => (Kind::Mountains, 0.28),
        TerrainKind::Hills => (Kind::Hills, 0.07),
        TerrainKind::Valley => (Kind::Valley, 0.28),
        TerrainKind::Island => (Kind::Island, 0.15),
        TerrainKind::Dunes => (Kind::Dunes, 0.045),
        TerrainKind::Canyon => (Kind::Canyon, 0.14),
    };
    let height = positive(cx, "height", o.height.unwrap_or(share * long), &o.id)?;
    if height > 2.0 * long {
        let m = format!("{height} m is more than twice the size");
        return Err(bad("height", m));
    }
    if o.closed && kind != Kind::Valley {
        return Err(bad("closed", "only a valley can be closed".into()));
    }
    let detail = o.detail.unwrap_or(256);
    if !(16..=768).contains(&detail) {
        return Err(bad("detail", format!("must be 16 to 768, got {detail}")));
    }
    let wear = ranged(cx, "wear", o.wear.unwrap_or(1.0), 3.0, &o.id)?;
    let snow = match o.snow {
        Some(s) => Some(finite(cx, "snow", s)?),
        None if matches!(kind, Kind::Mountains | Kind::Valley) => Some(0.62 * height),
        None => None,
    };
    for (f, count) in [
        ("level", o.level.len()),
        ("lakes", o.lakes.len()),
        ("rivers", o.rivers.len()),
        ("roads", o.roads.len()),
    ] {
        if count > MAX_PLACES {
            return Err(bad(f, format!("at most {MAX_PLACES}")));
        }
    }
    let on = |field: &str, at: [f64; 2]| -> Result<DVec2, ErrorInfo> {
        for k in 0..2 {
            if finite(cx, field, at[k])?.abs() > size[k] / 2.0 {
                let m = format!(
                    "[{}, {}] is off the land, which goes from {} to {} along {}",
                    at[0],
                    at[1],
                    -size[k] / 2.0,
                    size[k] / 2.0,
                    ["x", "z"][k]
                );
                return Err(bad(field, m));
            }
        }
        Ok(DVec2::from_array(at))
    };
    let mut levels = Vec::new();
    for (i, l) in o.level.iter().enumerate() {
        let f = |name: &str| format!("level/{i}/{name}");
        let height = match l.height {
            Some(h) if finite(cx, &f("height"), h)?.abs() > 4.0 * height => {
                return Err(bad(&f("height"), format!("{h} m is far off this land")));
            }
            h => h,
        };
        levels.push(Level {
            at: on(&f("at"), l.at)?,
            radius: positive(cx, &f("radius"), l.radius, &o.id)?,
            height,
        });
    }
    let way = |list: &str, i: usize, points: &[[f64; 2]]| -> Result<Vec<DVec2>, ErrorInfo> {
        let f = format!("{list}/{i}/path");
        if !(2..=MAX_POINTS).contains(&points.len()) {
            let m = format!("needs 2 to {MAX_POINTS} points, got {}", points.len());
            return Err(bad(&f, m));
        }
        let mut path = Vec::new();
        for (k, at) in points.iter().enumerate() {
            path.push(on(&format!("{f}/{k}"), *at)?);
        }
        if path.windows(2).all(|w| w[0].distance(w[1]) < 1e-6) {
            return Err(bad(&f, "all its points are at one place".into()));
        }
        Ok(path)
    };
    let cell = long / f64::from(detail);
    let mut lakes = Vec::new();
    for (i, l) in o.lakes.iter().enumerate() {
        let f = |name: &str| format!("lakes/{i}/{name}");
        for s in l.size {
            let s = positive(cx, &f("size"), s, &o.id)?;
            if s > long || s < 4.0 * cell {
                let m = format!(
                    "{s} m does not suit this land: from four of its cells of {cell:.2} m (more `detail`: smaller ones) to its size"
                );
                return Err(bad(&f("size"), m));
            }
        }
        let depth = l
            .depth
            .unwrap_or((0.05 * l.size[0].min(l.size[1])).min(20.0));
        let depth = positive(cx, &f("depth"), depth, &o.id)?;
        if depth > long / 4.0 {
            return Err(bad(
                &f("depth"),
                format!("{depth} m does not suit this land"),
            ));
        }
        let level = match l.level {
            Some(h) if finite(cx, &f("level"), h)?.abs() > 4.0 * height => {
                return Err(bad(&f("level"), format!("{h} m is far off this land")));
            }
            h => h,
        };
        lakes.push(Lake {
            at: on(&f("at"), l.at)?,
            size: DVec2::from_array(l.size),
            depth,
            level,
        });
    }
    let mut rivers = Vec::new();
    for (i, r) in o.rivers.iter().enumerate() {
        let f = |name: &str| format!("rivers/{i}/{name}");
        let path = way("rivers", i, &r.path)?;
        let width = positive(cx, &f("width"), r.width.unwrap_or(8.0), &o.id)?;
        if width > long / 4.0 || width < 2.0 * cell {
            let m = format!(
                "{width} m does not suit this land: at least two of its cells of {cell:.2} m (more `detail`: smaller ones), at most a quarter of its size"
            );
            return Err(bad(&f("width"), m));
        }
        let depth = positive(cx, &f("depth"), r.depth.unwrap_or(width / 8.0), &o.id)?;
        if depth > width {
            return Err(bad(&f("depth"), "deeper than it is wide".into()));
        }
        rivers.push(River { path, width, depth });
    }
    let water_id = format!("{}_water", o.id);
    if !(lakes.is_empty() && rivers.is_empty()) {
        new_id(scene, cx, &water_id)?;
    }
    let mut roads = Vec::new();
    for (i, r) in o.roads.iter().enumerate() {
        let f = |name: &str| format!("roads/{i}/{name}");
        let path = way("roads", i, &r.path)?;
        let width = positive(cx, &f("width"), r.width.unwrap_or(6.0), &o.id)?;
        if width > long / 4.0 || width < long / 5000.0 {
            let m = format!("{width} m does not suit a land of {long} m");
            return Err(bad(&f("width"), m));
        }
        roads.push(Road { path, width });
    }
    let road_id = format!("{}_road", o.id);
    if !roads.is_empty() {
        new_id(scene, cx, &road_id)?;
    }
    let land = Land {
        kind,
        size,
        height,
        seed: u64::from(o.seed.unwrap_or(0)) * 1000,
        detail: detail as usize,
        wear,
        closed: o.closed,
        snow,
        levels,
        lakes,
        rivers,
        roads,
    };
    let shaped = land.shape();
    let mesh = land.mesh(&shaped, o.colors != Some(false));
    let Shaped {
        field,
        ways,
        waters,
    } = shaped;
    let top = mesh.positions.iter().max_by(|a, b| a[1].total_cmp(&b[1]));
    let top = top.copied().unwrap_or_default();
    let mut note = format!(
        "{}: {} by {} m, cells of {:.2} m; highest at [{:.0}, {:.1}, {:.0}], middle {:.1} m high",
        o.id,
        size[0],
        size[1],
        field.cell,
        top[0],
        top[1],
        top[2],
        field.at(DVec2::ZERO)
    );
    for l in &land.levels {
        note += &format!("; level at [{}, {:.2}, {}]", l.at.x, field.at(l.at), l.at.y);
    }
    for w in &waters {
        note += &match w {
            Water::Lake { lake, level, .. } => {
                format!(
                    "; water of the lake at [{}, {level:.2}, {}]",
                    lake.at.x, lake.at.y
                )
            }
            Water::River { way, .. } => match (way.first(), way.last()) {
                (Some(a), Some(b)) => format!(
                    "; river from [{:.0}, {:.1}, {:.0}] to [{:.0}, {:.1}, {:.0}]",
                    a.x, a.y, a.z, b.x, b.y, b.z
                ),
                _ => String::new(),
            },
        };
    }
    ch.notes.push(note);
    let there = LIES.map(|t| mesh.faces.iter().any(|f| f.tag.as_deref() == Some(t)));
    scene.meshes.insert(o.id.clone(), MeshAsset::new(mesh));
    ch.create(&o.id);
    let grass = !matches!(kind, Kind::Dunes | Kind::Canyon);
    if o.colors != Some(false) {
        let first = if grass { "grass" } else { "sand" };
        ground_look(scene, cx, &format!("{}_mat", o.id), first, ch)?;
        for (tag, _) in LIES.iter().zip(there).filter(|t| t.1) {
            ground_look(scene, cx, &format!("{}_{tag}_mat", o.id), tag, ch)?;
        }
    }
    if !waters.is_empty() {
        let top = surface(&field, &waters);
        if top.faces.is_empty() {
            return Err(bad(
                "lakes",
                "none of the water lies above the ground".into(),
            ));
        }
        ground_look(scene, cx, &format!("{water_id}_mat"), "water", ch)?;
        scene.meshes.insert(water_id.clone(), MeshAsset::new(top));
        ch.create(&water_id);
    }
    if !land.roads.is_empty() {
        let mut strip = Mesh::default();
        for ((r, way), asked) in land.roads.iter().zip(&ways).zip(&o.roads) {
            pave(&mut strip, way, r.width, field.cell, asked.lines);
        }
        // Without lines it has no colours, for a material that brings them.
        let lines = o.roads.iter().any(|r| r.lines);
        if !lines {
            strip.colors.clear();
        }
        if o.colors != Some(false) {
            let kind = if lines { "lined road" } else { "road" };
            ground_look(scene, cx, &format!("{road_id}_mat"), kind, ch)?;
        }
        scene.meshes.insert(road_id.clone(), MeshAsset::new(strip));
        ch.create(&road_id);
    }
    Ok(())
}

/// Fine detail of a kind of ground over 10 m; the mesh brings the colour.
pub(super) fn ground_look(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    kind: &str,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    // One that is there already is what is wanted.
    if new_id(scene, cx, id).is_err() {
        return Ok(());
    }
    let mut m = match kind {
        // A light breeze on it.
        "water" => json!({
            "base_color": "1",
            "roughness": "0.05",
            "height": "0.004*noise(uv*vec3(9,14,1)) + 0.0015*noise(uv*vec3(26,34,1) + 3)",
        }),
        "road" | "lined road" => json!({
            "base_color": format!(
                "{}*(1 + 0.7*(noise(uv*vec3(90,90,1), 3) - 0.5))",
                if kind == "road" { 0.05 } else { 0.9 }
            ),
            "roughness": "0.9",
            "height": "0.004*noise(uv*vec3(110,110,1), 2)",
        }),
        // Tufts and blades, with earth between them.
        "grass" => json!({
            "let": {
                "tufts": "noise(uv*vec3(60,60,1), 3)",
                "blades": "noise(uv*vec3(230,190,1) + 5, 3)",
            },
            "base_color": "vec3(0.83, 0.83, 0.77)*(1 + 0.9*(tufts - 0.5) + 1.4*(blades - 0.5))",
            "roughness": "0.95",
            "height": "0.035*tufts + 0.03*blades",
        }),
        // Ripples of the wind, here and there blown away.
        "sand" => json!({
            "let": {
                "bend": "noise(uv*vec3(5,5,1), 3)",
                "waves": "0.5 + 0.5*sin(6.2832*(70*uv.x + 1.6*bend + 0.35*noise(uv*vec3(17,17,1) + 2)))",
                "there": "smoothstep(0.35, 0.6, noise(uv*vec3(3,3,1) + 9, 3))",
                "grains": "noise(uv*vec3(250,250,1) + 4, 2)",
            },
            "base_color": "0.8*(1 + 0.08*(waves - 0.5)*there + 0.4*(grains - 0.5))",
            "roughness": "0.95",
            "height": "0.012*pow(waves, 1.4)*there + 0.006*grains + 0.02*bend",
        }),
        // Blocks with cracks between them, worn and pitted.
        "rock" => json!({
            "let": {
                "w": "uv*vec3(1,1,1) + 0.02*noise(uv*vec3(8,8,1), 3)",
                "big": "smoothstep(0, 0.12, cells(w*vec3(7,5,1)).y)",
                "small": "smoothstep(0, 0.16, cells(w*vec3(24,17,1) + 3).y)",
                "worn": "ridged(uv*vec3(12,12,1), 5)",
                "pits": "noise(uv*vec3(120,120,1), 3)",
            },
            "base_color": "0.89*(0.45 + 0.3*big + 0.15*small + 0.25*worn + 0.9*(pits - 0.5))",
            "roughness": "0.88",
            "height": "0.16*big + 0.05*small + 0.12*worn + 0.02*pits",
        }),
        // Lumpy, with wet places between.
        "mud" => json!({
            "let": {
                "lumps": "noise(uv*vec3(28,28,1), 4)",
                "grit": "noise(uv*vec3(170,170,1) + 2, 2)",
            },
            "base_color": "1 + 0.7*(lumps - 0.5) + 0.4*(grit - 0.5)",
            "roughness": "0.35 + 0.5*smoothstep(0.35, 0.6, lumps)",
            "height": "0.05*lumps + 0.006*grit",
        }),
        "snow" => json!({
            "let": {
                "drift": "noise(uv*vec3(4,7,1), 4)",
                "crust": "noise(uv*vec3(160,160,1), 3)",
            },
            "base_color": "0.9*(1 + 0.12*(crust - 0.5))",
            "roughness": "0.6 + 0.3*crust",
            "height": "0.12*drift + 0.006*crust",
        }),
        _ => json!({
            "let": {
                "w": "uv + 0.004*noise(uv*vec3(60,60,1))",
                "big": "cells(w*vec3(75,75,1))",
                "small": "cells(w*vec3(170,170,1) + 3)",
                "stone": "smoothstep(0, 0.35, big.y)",
                "grit": "smoothstep(0, 0.4, small.y)",
            },
            "base_color": "1.22*(0.45 + 0.5*stone + 0.25*grit + 0.7*(big.z - 0.5)*stone)",
            "roughness": "0.75",
            "height": "0.05*stone + 0.015*grit",
        }),
    };
    m["id"] = json!(id);
    m["tile"] = json!(10);
    let m: p::MaterialNodes = serde_json::from_value(m)
        .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e.to_string()))?;
    material_nodes(scene, cx, &m, ch)
}

const ASPHALT: [f32; 3] = [0.05, 0.05, 0.054];
const PAINT: [f32; 3] = [0.72, 0.72, 0.7];

/// The surface of a road along its middle. Its picture is as long as the road is wide.
fn pave(out: &mut Mesh, way: &[DVec3], width: f64, cell: f64, lines: bool) {
    if lines {
        return pave_lined(out, way, width, cell);
    }
    let start = out.positions.len() as u32;
    let lift = (0.01 * width).max(0.02 * cell);
    let mut long = 0.0;
    let mut at = Vec::with_capacity(way.len());
    for (i, p) in way.iter().enumerate() {
        let (a, b) = (way[i.saturating_sub(1)], way[(i + 1).min(way.len() - 1)]);
        let side = DVec3::new(-(b.z - a.z), 0.0, b.x - a.x);
        let side = side.try_normalize().unwrap_or(DVec3::X) * width / 2.0;
        if i > 0 {
            long += p.distance(way[i - 1]);
        }
        at.push((long / width) as f32);
        let up = DVec3::Y * lift;
        out.positions.push((*p - side + up).to_array());
        out.positions.push((*p + side + up).to_array());
    }
    out.colors.resize(out.positions.len(), ASPHALT);
    for i in 0..way.len().saturating_sub(1) {
        let k = start + 2 * i as u32;
        out.faces.push(Face {
            indices: vec![k, k + 1, k + 3, k + 2],
            uvs: vec![
                [0.0, at[i]],
                [1.0, at[i]],
                [1.0, at[i + 1]],
                [0.0, at[i + 1]],
            ],
            tag: None,
        });
    }
}

/// The same with lines painted on it, for a road 6 m wide 12 cm, with dashes of 3 m.
fn pave_lined(out: &mut Mesh, way: &[DVec3], width: f64, cell: f64) {
    let k = width / 6.0;
    let (paint, dash, every, edge) = (0.12 * k, 3.0 * k, 7.5 * k, width / 2.0);
    let up = DVec3::Y * (0.01 * width).max(0.02 * cell);
    // Places along it: middle, half the way across, metres from its start.
    let mut at: Vec<(DVec3, DVec3, f64)> = Vec::new();
    let mut long = 0.0;
    for (i, p) in way.iter().enumerate() {
        let (a, b) = (way[i.saturating_sub(1)], way[(i + 1).min(way.len() - 1)]);
        let side = DVec3::new(-(b.z - a.z), 0.0, b.x - a.x);
        let side = side.try_normalize().unwrap_or(DVec3::X);
        if let Some(&(q, s, from)) = at.last().filter(|_| i > 0) {
            long += p.distance(way[i - 1]);
            // Where dashes begin and end in between.
            let first = (from / every).floor() as i64;
            for n in first..=(long / every) as i64 {
                for cut in [n as f64 * every, n as f64 * every + dash] {
                    if cut > from + 1e-6 * k && cut < long - 1e-6 * k {
                        let t = (cut - from) / (long - from);
                        let s = s.lerp(side, t).try_normalize().unwrap_or(side);
                        at.push((q.lerp(*p, t), s, cut));
                    }
                }
            }
        }
        at.push((*p, side, long));
    }
    let bounds = [
        -edge,
        -edge + 2.0 * paint,
        -edge + 3.0 * paint,
        -paint / 2.0,
        paint / 2.0,
        edge - 3.0 * paint,
        edge - 2.0 * paint,
        edge,
    ];
    for (n, across) in bounds.windows(2).enumerate() {
        for w in at.windows(2) {
            let middle = (w[0].2 + w[1].2) / 2.0;
            let painted = match n {
                1 | 5 => true,
                3 => middle.rem_euclid(every) < dash,
                _ => false,
            };
            let start = out.positions.len() as u32;
            let mut uvs = Vec::with_capacity(4);
            for (e, a) in [(0, 0), (0, 1), (1, 1), (1, 0)] {
                let (p, side, far) = w[e];
                out.positions.push((p + side * across[a] + up).to_array());
                uvs.push([(across[a] / width + 0.5) as f32, (far / width) as f32]);
            }
            let color = if painted { PAINT } else { ASPHALT };
            out.colors.resize(out.positions.len(), color);
            out.faces.push(Face {
                indices: vec![start, start + 1, start + 2, start + 3],
                uvs,
                tag: None,
            });
        }
    }
}
