//! Landscapes.

use super::super::{finite, new_id, Changes, Ctx};
use super::physics_ops::{invalid, ranged};
use super::positive;
use crate::model::{MeshAsset, Scene};
use engine3d_geometry::land::{Kind, Land, Level, Road};
use engine3d_geometry::{Face, Mesh};
use engine3d_protocol::{self as p, ErrorInfo, TerrainKind};
use glam::{DVec2, DVec3};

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
    if o.level.len() > MAX_PLACES || o.roads.len() > MAX_PLACES {
        let f = if o.level.len() > MAX_PLACES {
            "level"
        } else {
            "roads"
        };
        return Err(bad(f, format!("at most {MAX_PLACES}")));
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
    let mut roads = Vec::new();
    for (i, r) in o.roads.iter().enumerate() {
        let f = |name: &str| format!("roads/{i}/{name}");
        if !(2..=MAX_POINTS).contains(&r.path.len()) {
            let m = format!("needs 2 to {MAX_POINTS} points, got {}", r.path.len());
            return Err(bad(&f("path"), m));
        }
        let mut path = Vec::new();
        for (k, at) in r.path.iter().enumerate() {
            path.push(on(&f(&format!("path/{k}")), *at)?);
        }
        if path.windows(2).all(|w| w[0].distance(w[1]) < 1e-6) {
            return Err(bad(&f("path"), "all its points are at one place".into()));
        }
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
        snow,
        levels,
        roads,
    };
    let (field, ways) = land.field();
    let mesh = land.mesh(&field, o.colors != Some(false));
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
    ch.notes.push(note);
    scene.meshes.insert(o.id.clone(), MeshAsset::new(mesh));
    ch.create(&o.id);
    if !land.roads.is_empty() {
        let mut strip = Mesh::default();
        for (r, way) in land.roads.iter().zip(&ways) {
            pave(&mut strip, way, r.width, field.cell);
        }
        scene.meshes.insert(road_id.clone(), MeshAsset::new(strip));
        ch.create(&road_id);
    }
    Ok(())
}

/// The surface of a road along its middle. Its picture is as long as the road is wide.
fn pave(out: &mut Mesh, way: &[DVec3], width: f64, cell: f64) {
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
