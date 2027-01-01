//! Changes to whole meshes with a plane, a hand or a path: cut in two, close openings, pull at a
//! place, lay along a way.

use crate::extrude::{area2, contains, fill, MAX_CAP};
use crate::modify::{borders, compact, slice, SLICE_DEG};
use crate::path::Course;
use crate::{Face, Mesh};
use glam::{DMat3, DVec2, DVec3};
use std::collections::BTreeMap;

fn at(m: &Mesh, i: u32) -> DVec3 {
    DVec3::from_array(m.positions[i as usize])
}

fn near(m: &Mesh) -> f64 {
    let b = m.local_bounds();
    if b.is_empty() {
        return 1e-9;
    }
    ((b.max - b.min).max_element() * 1e-6).max(1e-9)
}

/// New edges where the plane through `on` crosses the mesh; all of it stays.
pub fn split(m: &Mesh, on: DVec3, normal: DVec3) -> Mesh {
    // Turned so that the plane stands across X.
    let (u, v) = normal.any_orthonormal_pair();
    let turn = DMat3::from_cols(normal, u, v).transpose();
    let back = turn.transpose();
    let mut out = m.clone();
    for p in &mut out.positions {
        *p = (turn * (DVec3::from_array(*p) - on)).to_array();
    }
    slice(&mut out, 0, 0.0, near(m));
    for (i, p) in out.positions.iter_mut().enumerate() {
        *p = match m.positions.get(i) {
            Some(old) => *old,
            None => (back * DVec3::from_array(*p) + on).to_array(),
        };
    }
    out
}

/// The part of the mesh the normal points to. `close` lays a lid, tagged `cut`, over what it
/// cut open. None if nothing lies on that side.
pub fn keep(m: &Mesh, on: DVec3, normal: DVec3, close: bool) -> Option<Mesh> {
    let near = near(m);
    let off = |p: DVec3| (p - on).dot(normal);
    let used = m.faces.iter().flat_map(|f| &f.indices);
    let (lo, hi) = used.fold((f64::MAX, f64::MIN), |(lo, hi), i| {
        let d = off(at(m, *i));
        (lo.min(d), hi.max(d))
    });
    if hi <= near {
        return None;
    }
    if lo >= -near {
        return Some(m.clone());
    }
    let mut out = split(m, on, normal);
    let far: Vec<bool> = (0..out.positions.len() as u32)
        .map(|i| off(at(&out, i)) > near)
        .collect();
    out.faces
        .retain(|f| f.indices.iter().any(|&i| far[i as usize]));
    compact(&mut out);
    if close {
        let edge: Vec<bool> = (0..out.positions.len() as u32)
            .map(|i| off(at(&out, i)).abs() <= near * 2.0)
            .collect();
        let lines = openings(&out, |a, b| edge[a as usize] && edge[b as usize]);
        lids(&mut out, lines, -normal, "cut");
    }
    Some(out)
}

/// A lid, tagged `fill`, over every opening.
pub fn fill_openings(m: &Mesh) -> Mesh {
    let mut out = m.clone();
    for line in openings(m, |_, _| true) {
        let mid = line.iter().map(|i| at(m, *i)).sum::<DVec3>() / line.len() as f64;
        let n = line.len();
        let normal: DVec3 = (0..n)
            .map(|k| (at(m, line[k]) - mid).cross(at(m, line[(k + 1) % n]) - mid))
            .sum();
        lids(&mut out, vec![line], normal.normalize_or(DVec3::Y), "fill");
    }
    out
}

/// Closed lines along open borders, the way round a lid over them goes.
fn openings(m: &Mesh, on: impl Fn(u32, u32) -> bool) -> Vec<Vec<u32>> {
    let all = (0..m.faces.len()).collect();
    let edges = borders(m, &all);
    lines((edges.into_iter()).filter_map(|(a, b, _)| on(a, b).then_some((b, a))))
}

/// Closed lines from edges that lead from one point to the next.
pub(crate) fn lines(edges: impl Iterator<Item = (u32, u32)>) -> Vec<Vec<u32>> {
    let mut next: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (a, b) in edges {
        next.entry(a).or_default().push(b);
    }
    let mut lines = Vec::new();
    while let Some((&first, _)) = next.iter().next() {
        let mut line = vec![first];
        let mut here = first;
        while let Some(ways) = next.get_mut(&here) {
            let to = ways.pop().unwrap_or(first);
            if ways.is_empty() {
                next.remove(&here);
            }
            // A place it comes through twice closes a line of its own.
            if let Some(k) = line.iter().position(|i| *i == to) {
                let one = line.split_off(k);
                if one.len() > 2 {
                    lines.push(one);
                }
                if line.is_empty() {
                    break;
                }
            }
            line.push(to);
            here = to;
        }
    }
    lines
}

/// Flat lids that face `normal`; lines within others are holes in them.
fn lids(m: &mut Mesh, lines: Vec<Vec<u32>>, normal: DVec3, tag: &str) {
    let (u, v) = normal.any_orthonormal_pair();
    let flat = |i: u32| {
        let p = at(m, i);
        DVec2::new(p.dot(u), p.dot(v))
    };
    let mut lines: Vec<(Vec<u32>, Vec<DVec2>)> = lines
        .into_iter()
        .map(|l| {
            let p = l.iter().map(|i| flat(*i)).collect();
            (l, p)
        })
        .collect();
    let inside: Vec<Vec<usize>> = (0..lines.len())
        .map(|i| {
            (0..lines.len())
                .filter(|&j| j != i && contains(&lines[j].1, lines[i].1[0]))
                .collect()
        })
        .collect();
    let hole = |i: usize| inside[i].len() % 2 == 1;
    for (i, (l, p)) in lines.iter_mut().enumerate() {
        // Outlines go round one way and holes the other, also where the mesh is wound wrongly.
        if (area2(p) > 0.0) == hole(i) {
            l.reverse();
            p.reverse();
        }
    }
    let all = lines.iter().flat_map(|l| &l.1);
    let (lo, hi) = all.fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(lo, hi), p| {
        (lo.min(*p), hi.max(*p))
    });
    let size = (hi - lo).max_element().max(1e-300);
    let uv = |p: DVec2| [((p.x - lo.x) / size) as f32, ((hi.y - p.y) / size) as f32];
    let mut lid = |indices: Vec<u32>, uvs| {
        m.faces.push(Face {
            indices,
            uvs,
            tag: Some(tag.to_owned()),
        });
    };
    for i in (0..lines.len()).filter(|i| !hole(*i)) {
        let holes: Vec<usize> = (0..lines.len())
            .filter(|&k| {
                let deepest = inside[k].iter().max_by_key(|j| inside[**j].len());
                hole(k) && deepest == Some(&i)
            })
            .collect();
        let (line, flat) = &lines[i];
        if holes.is_empty() && line.len() <= MAX_CAP {
            lid(line.clone(), flat.iter().map(|p| uv(*p)).collect());
            continue;
        }
        let mut ids = line.clone();
        let mut pts = flat.clone();
        for k in &holes {
            ids.extend(&lines[*k].0);
            pts.extend(&lines[*k].1);
        }
        let holes: Vec<Vec<DVec2>> = holes.iter().map(|k| lines[*k].1.clone()).collect();
        for t in fill(flat, &holes) {
            lid(
                t.map(|i| ids[i as usize]).to_vec(),
                t.map(|i| uv(pts[i as usize])).to_vec(),
            );
        }
    }
}

/// Moves what lies round a place by `by` and makes it `scale` times as large, less and less out
/// to `reach`. None if there is no point so near.
pub fn pull(m: &Mesh, place: DVec3, by: DVec3, scale: f64, reach: f64) -> Option<Mesh> {
    let mut out = m.clone();
    let mut any = false;
    for p in &mut out.positions {
        let from = DVec3::from_array(*p) - place;
        let t = from.length_squared() / (reach * reach);
        if t < 1.0 {
            any = true;
            let part = (1.0 - t) * (1.0 - t);
            *p = (place + from * (1.0 + (scale - 1.0) * part) + by * part).to_array();
        }
    }
    any.then_some(out)
}

/// Lays what runs along `axis` along a way, from its beginning. `stretch`: from end to end of
/// it; else it keeps its length, and goes straight on past the end.
pub fn follow(m: &Mesh, axis: usize, way: &Course, stretch: bool) -> Mesh {
    let b = m.local_bounds();
    let (lo, long) = (b.min[axis], (b.max[axis] - b.min[axis]).max(1e-12));
    let mid = b.center();
    let total = way.length();
    let gain = if stretch { total / long } else { 1.0 };
    // What is up on it: +Y, or +Z on something that stands.
    let (along, up) = if axis == 1 {
        (DVec3::Y, DVec3::Z)
    } else {
        (DVec3::AXES[axis], DVec3::Y)
    };
    let across = along.cross(up);
    // Frames close together, and as many slices as it turns.
    const FRAMES: usize = 512;
    let end = long * gain;
    let reach = total / FRAMES as f64;
    let ways: Vec<DVec3> = (0..=FRAMES)
        .map(|i| way.way(end * i as f64 / FRAMES as f64, reach))
        .collect();
    let steep = ways.iter().any(|w| w.y.abs() > 0.97);
    let start = if ways[0].dot(up).abs() < 0.97 {
        up
    } else {
        // It rises: what was up on it leans back.
        -along * ways[0].dot(up).signum()
    };
    let mut ups: Vec<DVec3> = Vec::with_capacity(ways.len());
    for w in &ways {
        // Upright all the way, or turning no more than it must.
        let old = match ups.last() {
            Some(u) if steep || axis == 1 => *u,
            _ => start,
        };
        let u = (old - *w * old.dot(*w)).normalize_or_zero();
        ups.push(if u == DVec3::ZERO {
            w.any_orthonormal_vector()
        } else {
            u
        });
    }
    let turns: f64 = ways.windows(2).map(|w| w[0].angle_between(w[1])).sum();
    let slices = ((turns.to_degrees() / SLICE_DEG).ceil() as usize).clamp(1, 480);
    let mut out = m.clone();
    if slices > 1 {
        let step = long / slices as f64;
        let coarse = m.faces.iter().any(|f| {
            let each = f.indices.iter().map(|i| m.positions[*i as usize][axis]);
            let (l, h) = each.fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
            h - l > step * 1.5
        });
        if coarse {
            for i in 1..slices {
                slice(&mut out, axis, lo + step * i as f64, near(m));
            }
        }
    }
    for p in &mut out.positions {
        let q = DVec3::from_array(*p);
        let share = ((q[axis] - lo) / long).clamp(0.0, 1.0);
        let k = share * FRAMES as f64;
        let i = (k as usize).min(FRAMES - 1);
        let t = k - i as f64;
        let w = ways[i].lerp(ways[i + 1], t).normalize_or(ways[i]);
        let u = ups[i].lerp(ups[i + 1], t);
        let u = (u - w * u.dot(w)).normalize_or(ups[i]);
        let off = q - mid;
        *p = (way.at((q[axis] - lo) * gain) + u * off.dot(up) + w.cross(u) * off.dot(across))
            .to_array();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(m: &Mesh, volume: f64, off: f64) {
        let t = m.topology();
        assert!(t.closed_manifold, "{t:?}");
        assert!(
            (m.volume() - volume).abs() <= off,
            "{} {volume}",
            m.volume()
        );
    }

    #[test]
    fn a_cut_leaves_a_closed_part() {
        let cube = Mesh::cuboid([1.0; 3]);
        let k = |on: DVec3, n: DVec3| keep(&cube, on, n.normalize(), true);
        solid(&k(DVec3::Y * 0.2, DVec3::Y).unwrap(), 0.3, 1e-9);
        solid(&k(DVec3::ZERO, DVec3::ONE).unwrap(), 0.5, 1e-9);
        // Only a corner: a sixth of a cube of 0.3.
        let n = DVec3::ONE.normalize();
        let tip = k(DVec3::splat(0.5) - DVec3::X * 0.3, n).unwrap();
        solid(&tip, 0.027 / 6.0, 1e-9);
        assert_eq!(tip.tags(), ["cut", "front", "right", "top"]);
        assert!(k(DVec3::Y * 0.5, DVec3::Y).is_none());
        assert_eq!(k(DVec3::Y * -0.5, DVec3::Y).unwrap(), cube);
        let open = keep(&cube, DVec3::ZERO, DVec3::X, false).unwrap();
        assert_eq!(open.topology().boundary_edges, 4);
    }

    #[test]
    fn a_cut_through_a_tube_and_a_ring_has_the_right_lids() {
        // A wall of a hollow ball: a ring with a hole.
        let ball = Mesh::uv_sphere(1.0, 48, 24);
        let hollow = crate::modify::shell(&ball, 0.2, -1.0);
        let whole = hollow.volume();
        solid(
            &keep(&hollow, DVec3::ZERO, DVec3::Y, true).unwrap(),
            whole / 2.0,
            1e-6,
        );
        // Two lids that do not touch.
        let ring = Mesh::torus(1.0, 0.25, 48, 24);
        let half = keep(&ring, DVec3::ZERO, DVec3::X, true).unwrap();
        solid(&half, ring.volume() / 2.0, 1e-6);
        assert_eq!(
            half.faces
                .iter()
                .filter(|f| f.tag.as_deref() == Some("cut"))
                .count(),
            2
        );
    }

    #[test]
    fn a_split_adds_edges_and_no_shape() {
        let cube = Mesh::cuboid([1.0; 3]);
        let out = split(&cube, DVec3::Y * 0.1, DVec3::Y);
        assert_eq!((out.faces.len(), out.positions.len()), (10, 12));
        solid(&out, 1.0, 1e-12);
    }

    #[test]
    fn openings_are_closed() {
        let mut cup = Mesh::cuboid([1.0; 3]);
        // Two openings that do not meet.
        cup.faces
            .retain(|f| !matches!(f.tag.as_deref(), Some("top" | "bottom")));
        solid(&fill_openings(&cup), 1.0, 1e-9);
        let closed = Mesh::cuboid([1.0; 3]);
        assert_eq!(fill_openings(&closed), closed);
    }

    #[test]
    fn a_pull_moves_what_is_near() {
        let ball = Mesh::uv_sphere(1.0, 32, 16);
        let out = pull(&ball, DVec3::Y, DVec3::Y * 0.5, 1.0, 0.8).unwrap();
        let b = out.local_bounds();
        assert!((b.max.y - 1.5).abs() < 1e-9 && (b.min.y + 1.0).abs() < 1e-9);
        solid(&out, out.volume(), 0.0);
        let still = ball.positions.iter().zip(&out.positions);
        assert!(still.filter(|(a, _)| a[1] < 0.6).all(|(a, b)| a == b));
        assert!(pull(&ball, DVec3::Y * 5.0, DVec3::Y, 1.0, 0.5).is_none());
    }

    #[test]
    fn a_bar_follows_a_way() {
        // A quarter of a ring of radius 2, from (0, 0, 2) to (2, 0, 0).
        let path: Vec<[f64; 3]> = (0..=12)
            .map(|i| {
                let a = f64::from(i) / 12.0 * std::f64::consts::FRAC_PI_2;
                [2.0 * a.sin(), 0.0, 2.0 * a.cos()]
            })
            .collect();
        let way = Course::new(&path, true, 8).unwrap();
        let bar = Mesh::cuboid([1.0, 0.1, 0.3]);
        let out = follow(&bar, 0, &way, true);
        solid(&out, 0.03 * std::f64::consts::PI, 2e-4);
        let b = out.local_bounds();
        assert!(
            (b.max.x - 2.15).abs() < 1e-3 && (b.max.y - 0.05).abs() < 1e-6,
            "{b:?}"
        );
        // As long as it was: 1 m of it is half a radian.
        let out = follow(&bar, 0, &way, false);
        solid(&out, 0.03, 1e-4);
        let b = out.local_bounds();
        assert!((b.max.x - 2.15 * 0.5f64.sin()).abs() < 2e-3, "{b:?}");
        // Upward: the pole's front stays in front, and nothing is turned inside out.
        let up = Course::new(&[[0.0; 3], [0.0, 2.0, 0.0], [1.0, 3.0, 0.0]], true, 8).unwrap();
        for (axis, size) in [
            (1, [0.1, 1.0, 0.3]),
            (0, [1.0, 0.1, 0.3]),
            (2, [0.1, 0.3, 1.0]),
        ] {
            let out = follow(&Mesh::cuboid(size), axis, &up, true);
            solid(&out, 0.03 * up.length(), 3e-4);
        }
    }
}
