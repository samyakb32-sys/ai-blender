//! Ropes, chains and coil springs between things that may move.

use super::super::{finite3, new_id, require, Changes, Ctx};
use super::liquid_ops::frames;
use super::physics_ops::{
    floor, frames_per_second, gravity, invalid, poses, ranged, thinned, vector, Poses,
};
use super::{positive, OUT_OF_RANGE};
use crate::model::{Kind, MeshAsset, Moves, Scene, TICKS_PER_FRAME};
use engine3d_geometry::sweep::tube;
use engine3d_geometry::Mesh;
use engine3d_physics::rope::{hang, Rope};
use engine3d_protocol::{self as p, ErrorInfo, RopeLook};
use glam::DVec3;

/// Pieces a rope bends between, at most.
const PIECES: usize = 60;
/// Drawn rings for each piece.
const FINE: usize = 3;
/// Corners over all frames.
const MAX_KEPT: usize = 10_000_000;
const MAX_CORNERS: usize = 60_000;

/// Where one end is at every frame.
fn end(
    cx: &Ctx,
    field: &str,
    e: &p::RopeEnd,
    poses: &Poses,
    frames: usize,
) -> Result<Vec<DVec3>, ErrorInfo> {
    let (node, at) = match e {
        p::RopeEnd::At(at) => return Ok(vec![DVec3::from_array(finite3(cx, field, *at)?)]),
        p::RopeEnd::On(on) => (&on.node, on.at),
    };
    let world = |k: usize| poses.at(k).world[node];
    let local = match at {
        None => DVec3::ZERO,
        Some(at) => {
            let at = finite3(cx, &format!("{field}/at"), at)?;
            world(0).inverse().transform_point3(DVec3::from_array(at))
        }
    };
    let way: Vec<DVec3> = (0..=frames)
        .map(|k| world(k).transform_point3(local))
        .collect();
    if way.iter().all(|p| p.is_finite() && p.length() < 1e6) {
        return Ok(way);
    }
    let m = format!("node '{node}' is scaled to nothing, or out of reach");
    Err(invalid(cx, &format!("{field}/node"), node, m))
}

/// A straight rope, chain or spring along X, from 0 to its length.
fn straight(look: RopeLook, length: f64, radius: f64, rings: usize, coil: (usize, f64)) -> Mesh {
    let made = |path: &[[f64; 3]], smooth, sides, round| {
        let t = tube(path, &vec![radius; path.len()], smooth, 1, sides, round);
        t.map(|t| t.mesh).unwrap_or_default()
    };
    match look {
        RopeLook::Rope => {
            let path: Vec<[f64; 3]> = (0..rings)
                .map(|i| [length * i as f64 / (rings - 1) as f64, 0.0, 0.0])
                .collect();
            made(&path, false, 10, true)
        }
        RopeLook::Chain => {
            let links = links(length, radius);
            let pitch = length / links as f64;
            // The wires of two links touch where they hang in each other.
            let bow = 2.1 * radius;
            let reach = (pitch / 2.0 + radius - bow).max(0.0);
            let one: Vec<[f64; 3]> = (0..=18)
                .map(|i| {
                    let (half, step) = ((i % 18) / 9, (i % 18) % 9);
                    let a = (half as f64 + step as f64 / 8.0 - 0.5) * std::f64::consts::PI;
                    let end = if half == 0 { reach } else { -reach };
                    [a.cos() * bow + end, a.sin() * bow, 0.0]
                })
                .collect();
            let link = made(&one, true, 6, false);
            let mut all = Mesh::default();
            for k in 0..links {
                let (from, mid) = (all.positions.len() as u32, (k as f64 + 0.5) * pitch);
                all.positions.extend(link.positions.iter().map(|p| {
                    let (y, z) = if k % 2 == 0 {
                        (p[1], p[2])
                    } else {
                        (-p[2], p[1])
                    };
                    [p[0] + mid, y, z]
                }));
                all.faces.extend(link.faces.iter().map(|f| {
                    let mut f = f.clone();
                    f.indices.iter_mut().for_each(|v| *v += from);
                    f
                }));
            }
            all
        }
        RopeLook::Spring => {
            let (turns, wide) = coil;
            let n = turns * 16;
            // Its first and last half turn draw in to the middle.
            let path: Vec<[f64; 3]> = (0..=n)
                .map(|i| {
                    let t = i as f64 / n as f64;
                    let a = t * turns as f64 * std::f64::consts::TAU;
                    let near = (t.min(1.0 - t) * turns as f64 * 2.0).min(1.0);
                    let r = wide * near * near * (3.0 - 2.0 * near);
                    [t * length, r * a.cos(), r * a.sin()]
                })
                .collect();
            made(&path, true, 8, true)
        }
    }
}

fn links(length: f64, radius: f64) -> usize {
    (length / (6.0 * radius)).round().max(1.0) as usize
}

/// A curve through points with the way it goes and a side that turns with it no more than it must.
struct Line {
    at: Vec<(DVec3, DVec3, DVec3)>,
}

impl Line {
    fn through(p: &[DVec3], fine: usize, side: DVec3) -> Line {
        let n = p.len() - 1;
        let get = |i: isize| {
            // Past its ends it goes on as it came.
            if i < 0 {
                p[0] * 2.0 - p[1]
            } else if i as usize > n {
                p[n] * 2.0 - p[n - 1]
            } else {
                p[i as usize]
            }
        };
        let mut at: Vec<(DVec3, DVec3, DVec3)> = Vec::with_capacity(n * fine + 1);
        for k in 0..=n * fine {
            let i = (k / fine).min(n - 1);
            let t = (k - i * fine) as f64 / fine as f64;
            let i = i as isize;
            let [a, b, c, d] = [get(i - 1), get(i), get(i + 1), get(i + 2)];
            let (c1, c2, c3) = (
                c - a,
                a * 2.0 - b * 5.0 + c * 4.0 - d,
                b * 3.0 - a - c * 3.0 + d,
            );
            let here = b + (c1 + (c2 + c3 * t) * t) * t / 2.0;
            let way = (c1 + (c2 * 2.0 + c3 * 3.0 * t) * t).try_normalize();
            let way = way.unwrap_or(at.last().map_or(DVec3::X, |l| l.1));
            let last = at.last().map_or(side, |l| l.2);
            let across = (last - way * last.dot(way)).try_normalize();
            let across = across.unwrap_or_else(|| way.any_orthonormal_vector());
            at.push((here, way, across));
        }
        Line { at }
    }

    /// Where a point of the straight one goes: `x` along it as a share, `off` past that.
    fn bend(&self, x: f64, off: DVec3) -> DVec3 {
        let k = x.clamp(0.0, 1.0) * (self.at.len() - 1) as f64;
        let i = (k as usize).min(self.at.len() - 2);
        let t = k - i as f64;
        let (a, b) = (self.at[i], self.at[i + 1]);
        let way = a.1.lerp(b.1, t).try_normalize().unwrap_or(a.1);
        let side = a.2.lerp(b.2, t);
        let side = (side - way * side.dot(way))
            .try_normalize()
            .unwrap_or_else(|| way.any_orthonormal_vector());
        a.0.lerp(b.0, t) + way * off.x + side * off.y + way.cross(side) * off.z
    }
}

pub fn mesh_rope(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshRope,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let look = o.look.unwrap_or_default();
    let bad = |f: &str, m: &str| Err(invalid(cx, f, &o.id, m));
    let coils = o.coils.is_some() || o.coil_radius.is_some();
    if look != RopeLook::Spring && coils {
        let f = if o.coils.is_some() {
            "coils"
        } else {
            "coil_radius"
        };
        return bad(f, "is for look \"spring\"");
    }
    if look == RopeLook::Spring {
        let hangs = [
            ("length", o.length.is_some()),
            ("wind", o.wind.is_some()),
            ("weight", o.weight.is_some()),
        ];
        if let Some((f, _)) = hangs.iter().find(|h| h.1) {
            return bad(f, "a spring is always straight between its ends");
        }
        if o.b.is_none() {
            return bad("b", "a spring needs both ends");
        }
    }
    let ends = [("a", Some(&o.a)), ("b", o.b.as_ref())];
    let mut ids = Vec::new();
    for (f, e) in ends {
        if let Some(p::RopeEnd::On(on)) = e {
            require(scene, cx, &format!("{f}/node"), &on.node, Kind::Node)?;
            ids.push(on.node.as_str());
        }
    }
    let play = o.to.is_some() || o.from.is_some();
    let from = o.from.unwrap_or(0);
    let to = o.to.unwrap_or(from.saturating_add(120));
    let shown = if play {
        frames(cx, &o.id, from, to, 1)? as usize
    } else {
        0
    };
    let poses = poses(scene, cx, play.then_some((from, to)), &ids)?;
    let a = end(cx, "a", &o.a, &poses, shown)?;
    let b = match &o.b {
        Some(b) => Some(end(cx, "b", b, &poses, shown)?),
        None => None,
    };
    let far = |k: usize| {
        let at = |w: &[DVec3]| w[k.min(w.len() - 1)];
        b.as_ref().map_or(0.0, |b| (at(b) - at(&a)).length())
    };
    if b.is_some() && far(0) < 1e-6 && o.length.is_none() {
        return bad("b", "both ends are at one place; give it a length");
    }
    if b.is_none() && o.length.is_none() {
        return bad("length", "a rope with one end needs a length");
    }
    let length = positive(cx, "length", o.length.unwrap_or(far(0)), &o.id)?;
    if length > 1e4 {
        return bad("length", "must be at most 10000");
    }
    let usual = if look == RopeLook::Rope { 0.01 } else { 0.004 };
    let radius = positive(cx, "radius", o.radius.unwrap_or(usual), &o.id)?;
    if radius > length / 4.0 {
        return bad("radius", "must be at most a quarter of the length");
    }
    let wide = positive(
        cx,
        "coil_radius",
        o.coil_radius.unwrap_or(radius * 6.0),
        &o.id,
    )?;
    // As close as in a spring at rest, usually.
    let turns = o
        .coils
        .unwrap_or(((length / (radius * 5.0)) as u32).clamp(3, 60));
    if !(1..=300).contains(&turns) {
        return bad("coils", "must be from 1 to 300");
    }
    // Hemp weighs about 900 kg a cubic metre, a chain as much as its wire: 2.6 times its length.
    let round = std::f64::consts::PI * radius * radius;
    let usual = match look {
        RopeLook::Chain => round * 7850.0 * 2.6,
        _ => round * 900.0,
    };
    let weight = positive(cx, "weight", o.weight.unwrap_or(usual), &o.id)?;
    let wind = vector(cx, "wind", o.wind.unwrap_or([0.0; 3]), 60.0)?;
    let gusts = ranged(cx, "gusts", o.gusts.unwrap_or(0.5), 1.0, &o.id)?;
    let pull = gravity(cx, o.gravity)?;
    let lowest = a.iter().chain(b.iter().flatten());
    let lowest = lowest.fold(f64::MAX, |l, p| l.min(p.y));
    let floor = floor(cx, o.floor, lowest)?;

    let pieces = ((length / (radius * 5.0)) as usize).clamp(8, PIECES);
    let rings = pieces * FINE + 1;
    if look == RopeLook::Chain && links(length, radius) > 500 {
        let m = format!(
            "a chain of {length:.2} m with this wire has {} links, at most 500 are made",
            links(length, radius)
        );
        return Err(invalid(cx, "radius", &o.id, m).with_hint("Use a thicker wire (radius)."));
    }
    let mut mesh = straight(look, length, radius, rings, (turns as usize, wide));
    let corners = mesh.positions.len();
    if corners == 0 {
        return bad("", "nothing can be made of these numbers");
    }
    if corners > MAX_CORNERS || corners * (shown + 1) > MAX_KEPT {
        let m = format!("{corners} corners over {shown} frames are too many");
        return Err(invalid(cx, "to", &o.id, m).with_hint("Use fewer frames, coils or links."));
    }
    let (lines, over) = if look == RopeLook::Spring {
        let way = b.as_ref().unwrap_or(&a);
        let at = |w: &[DVec3], k: usize| w[k.min(w.len() - 1)];
        let one = |k| vec![at(&a, k), at(way, k)];
        ((0..=shown).map(one).collect(), 0.0)
    } else {
        hang(&Rope {
            first: a,
            last: b,
            length,
            pieces,
            radius,
            bend: match look {
                RopeLook::Chain => 0.0,
                _ => radius * 8.0,
            },
            weight,
            gravity: pull,
            floor,
            wind,
            gusts: if play { gusts } else { 0.0 },
            frames_per_second: frames_per_second(scene),
            frames: shown,
        })
    };
    if over > length * 1e-3 && o.length.is_some() {
        ch.warnings.push(format!(
            "mesh.rope '{}': its ends get {:.3} m farther apart than its length of {length} m; it is stretched there",
            o.id, over
        ));
    }
    // Links stay whole: each goes as a whole with its middle.
    let count = links(length, radius);
    let each = corners / count.max(1);
    let places: Vec<(f64, DVec3)> = mesh
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let p = DVec3::from_array(*p);
            let x = match look {
                RopeLook::Chain => ((i / each) as f64 + 0.5) / count as f64,
                _ => (p.x / length).clamp(0.0, 1.0),
            };
            (x, DVec3::new(p.x - x * length, p.y, p.z))
        })
        .collect();
    let mut side = DVec3::ZERO;
    let mut keys = Vec::with_capacity(lines.len());
    for (k, line) in lines.iter().enumerate() {
        if side == DVec3::ZERO {
            let way = (line[1] - line[0]).try_normalize().unwrap_or(DVec3::X);
            side = way.any_orthonormal_vector();
        }
        let bent = Line::through(line, FINE, side);
        side = bent.at[0].2;
        let shape: Vec<DVec3> = places.iter().map(|(x, off)| bent.bend(*x, *off)).collect();
        if !shape.iter().all(|p| p.is_finite() && p.length() < 1e7) {
            return bad("", OUT_OF_RANGE);
        }
        if k == 0 {
            mesh.positions = shape.iter().map(|p| p.to_array()).collect();
        }
        let shape = shape.iter().map(|p| p.as_vec3().to_array()).collect();
        keys.push(((from + k as i64) * TICKS_PER_FRAME, shape));
    }
    let keys = thinned(keys, (radius * 0.1) as f32);
    let asset = if play {
        let skins = Vec::new();
        MeshAsset::moving(mesh, Moves { keys, skins })
    } else {
        MeshAsset::new(mesh)
    };
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    Ok(())
}
