//! Flat outlines with holes, pulled into closed solids: signs, letters, walls with windows.

use crate::{Face, Mesh};
use glam::{DVec2, DVec3};

/// An outline and the holes in it. Any winding; the first point is not repeated at the end.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Region {
    pub outer: Vec<DVec2>,
    pub holes: Vec<Vec<DVec2>>,
}

/// Longest outline without holes kept as one face; others are cut into triangles.
pub(crate) const MAX_CAP: usize = 64;

/// Twice the signed area.
pub fn area2(line: &[DVec2]) -> f64 {
    let n = line.len();
    (0..n)
        .map(|i| line[i].perp_dot(line[(i + 1) % n]))
        .sum::<f64>()
}

fn wound(mut line: Vec<DVec2>, ccw: bool) -> Vec<DVec2> {
    if (area2(&line) > 0.0) != ccw {
        line.reverse();
    }
    line
}

/// Points that repeat their neighbour removed.
pub fn tidy(mut line: Vec<DVec2>) -> Vec<DVec2> {
    let size = line
        .iter()
        .fold(0.0f64, |m, p| m.max((*p - line[0]).abs().max_element()));
    let near = size * 1e-9;
    line.dedup_by(|a, b| (*a - *b).length() <= near);
    while line.len() > 1 && (line[0] - line[line.len() - 1]).length() <= near {
        line.pop();
    }
    line
}

fn side(a: DVec2, b: DVec2, p: DVec2, eps: f64) -> i32 {
    let s = (b - a).perp_dot(p - a);
    (s > eps) as i32 - (s < -eps) as i32
}

/// Whether two segments touch or cross.
fn meets(a: DVec2, b: DVec2, c: DVec2, d: DVec2, eps: f64) -> bool {
    if a.min(b).cmpgt(c.max(d)).any() || c.min(d).cmpgt(a.max(b)).any() {
        return false;
    }
    side(a, b, c, eps) * side(a, b, d, eps) <= 0 && side(c, d, a, eps) * side(c, d, b, eps) <= 0
}

fn scale_eps(lines: &[&[DVec2]]) -> f64 {
    let size = lines
        .iter()
        .flat_map(|l| l.iter())
        .fold(0.0f64, |m, p| m.max(p.abs().max_element()));
    size * size * 1e-14
}

/// Where outlines cross or touch themselves or each other: (outline, point) of the first
/// segment found.
pub fn crossing(lines: &[&[DVec2]]) -> Option<(usize, usize)> {
    let eps = scale_eps(lines);
    // Sorted by their left end, so only segments that overlap in x are compared.
    let mut segs: Vec<(usize, usize, DVec2, DVec2)> = Vec::new();
    for (l, line) in lines.iter().enumerate() {
        for i in 0..line.len() {
            segs.push((l, i, line[i], line[(i + 1) % line.len()]));
        }
    }
    segs.sort_by(|a, b| a.2.x.min(a.3.x).total_cmp(&b.2.x.min(b.3.x)));
    let mut found: Option<(usize, usize)> = None;
    for (k, s) in segs.iter().enumerate() {
        let right = s.2.x.max(s.3.x);
        for t in &segs[k + 1..] {
            if t.2.x.min(t.3.x) > right {
                break;
            }
            let hit = if s.0 == t.0 && (s.3 == t.2 || t.3 == s.2) {
                // Neighbours share a point; they only clash by folding back.
                let (a, b, c) = if s.3 == t.2 {
                    (s.2, s.3, t.3)
                } else {
                    (t.2, t.3, s.3)
                };
                lines[s.0].len() > 2 && side(a, b, c, eps) == 0 && (b - a).dot(c - b) < 0.0
            } else {
                meets(s.2, s.3, t.2, t.3, eps)
            };
            if hit {
                let at = (s.0, s.1).max((t.0, t.1));
                found = Some(found.map_or(at, |f| f.min(at)));
            }
        }
    }
    found
}

/// Whether `p` lies inside a closed outline.
pub fn contains(line: &[DVec2], p: DVec2) -> bool {
    let n = line.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (line[i], line[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

/// Triangles over a counter-clockwise outline with clockwise holes, as indices into all
/// points in order. Uses every point, so the result joins on to walls without gaps.
pub(crate) fn fill(outer: &[DVec2], holes: &[Vec<DVec2>]) -> Vec<[u32; 3]> {
    let mut pts = outer.to_vec();
    let mut ring: Vec<u32> = (0..outer.len() as u32).collect();
    let mut rings: Vec<Vec<u32>> = Vec::new();
    for h in holes {
        let first = pts.len() as u32;
        pts.extend(h);
        rings.push((first..pts.len() as u32).collect());
    }
    let mut all: Vec<&[DVec2]> = vec![outer];
    all.extend(holes.iter().map(|h| &h[..]));
    let eps = scale_eps(&all);
    let at = |i: u32| pts[i as usize];
    // Join each hole to the outline by a cut to and fro, rightmost first.
    let right = |r: &Vec<u32>| r.iter().map(|&i| at(i).x).fold(f64::MIN, f64::max);
    rings.sort_by(|a, b| right(b).total_cmp(&right(a)));
    for k in 0..rings.len() {
        let hole = &rings[k];
        let start = (0..hole.len())
            .max_by(|&a, &b| at(hole[a]).x.total_cmp(&at(hole[b]).x))
            .unwrap_or(0);
        let h = at(hole[start]);
        let mut near: Vec<usize> = (0..ring.len()).collect();
        near.sort_by(|&a, &b| {
            let d = |i: usize| (at(ring[i]) - h).length_squared();
            d(a).total_cmp(&d(b))
        });
        let clear = |j: usize| {
            let p = at(ring[j]);
            let m = ring.len();
            // The cut must leave the outline towards its inside.
            let (before, after) = (at(ring[(j + m - 1) % m]), at(ring[(j + 1) % m]));
            let (s, t) = (side(before, p, h, eps) > 0, side(p, after, h, eps) > 0);
            let open = if side(before, p, after, eps) >= 0 {
                s && t
            } else {
                s || t
            };
            open && std::iter::once(&ring).chain(&rings[k..]).all(|r| {
                (0..r.len()).all(|i| {
                    let (a, b) = (at(r[i]), at(r[(i + 1) % r.len()]));
                    a == p || b == p || a == h || b == h || !meets(p, h, a, b, eps)
                })
            })
        };
        let j = near.iter().copied().find(|&j| clear(j)).unwrap_or(near[0]);
        let mut cut: Vec<u32> = Vec::with_capacity(hole.len() + 2);
        cut.extend(&hole[start..]);
        cut.extend(&hole[..=start]);
        cut.push(ring[j]);
        ring.splice(j + 1..j + 1, cut);
    }
    // Clip ears, moving on after each one so they do not all fan out from one point.
    let mut out = Vec::with_capacity(ring.len());
    let (mut i, mut idle) = (0, 0);
    while ring.len() > 3 && idle <= ring.len() {
        let m = ring.len();
        i %= m;
        let [a, b, c] = [ring[(i + m - 1) % m], ring[i], ring[(i + 1) % m]];
        let [pa, pb, pc] = [a, b, c].map(at);
        let ear = side(pa, pb, pc, eps) > 0
            && !ring.iter().any(|&q| {
                let p = at(q);
                p != pa
                    && p != pb
                    && p != pc
                    && side(pa, pb, p, eps) >= 0
                    && side(pb, pc, p, eps) >= 0
                    && side(pc, pa, p, eps) >= 0
            });
        if ear {
            out.push([a, b, c]);
            ring.remove(i);
            idle = 0;
        } else {
            idle += 1;
        }
        i += 1;
    }
    for k in 1..ring.len().saturating_sub(1) {
        out.push([ring[0], ring[k], ring[k + 1]]);
    }
    out
}

/// An outline moved `by` towards its left, the solid's side. Edges that shrink to nothing on
/// the way go: with each point comes the number of the point it has become one with (its own
/// if none). `None` if less than a triangle is left.
fn inset(line: &[DVec2], by: f64) -> Option<(Vec<DVec2>, Vec<usize>)> {
    let n = line.len();
    let mut at = line.to_vec();
    let mut owner: Vec<usize> = (0..n).collect();
    if by <= 0.0 {
        return Some((at, owner));
    }
    // Points left, each with the direction of the edge after it.
    let mut ring: Vec<(usize, DVec2)> = (0..n)
        .map(|i| (i, (line[(i + 1) % n] - line[i]).normalize()))
        .collect();
    let mut left = by;
    loop {
        let m = ring.len();
        if m < 3 {
            return None;
        }
        // Straight on from both edges, less far at needle points.
        let speed: Vec<DVec2> = (0..m)
            .map(|k| {
                let (a, b) = (ring[(k + m - 1) % m].1.perp(), ring[k].1.perp());
                (a + b) / (1.0 + a.dot(b)).max(0.1)
            })
            .collect();
        let (mut first, mut gone) = (left, None);
        for k in 0..m {
            let j = (k + 1) % m;
            let closing = (speed[k] - speed[j]).dot(ring[k].1);
            let long = (at[ring[j].0] - at[ring[k].0]).dot(ring[k].1).max(0.0);
            if closing > 1e-12 && long / closing < first {
                (first, gone) = (long / closing, Some(k));
            }
        }
        for (r, v) in ring.iter().zip(&speed) {
            at[r.0] += *v * first;
        }
        left -= first;
        let Some(k) = gone else { break };
        // The edge after `k` is gone: its two points go on as one.
        let j = (k + 1) % m;
        let (keep, lost) = (ring[k].0, ring[j].0);
        ring[k].1 = ring[j].1;
        ring.remove(j);
        for o in &mut owner {
            if *o == lost {
                *o = keep;
            }
        }
    }
    for i in 0..n {
        at[i] = at[owner[i]];
    }
    Some((at, owner))
}

/// Shapes made larger all round by `by`; holes that close are gone. `None` if one vanishes.
pub fn grown(regions: &[Region], by: f64) -> Option<Vec<Region>> {
    let moved = |line: &Vec<DVec2>, ccw: bool| {
        let line = inset(&wound(tidy(line.clone()), ccw), by)?;
        Some(kept(&line).iter().map(|i| line.0[*i]).collect::<Vec<_>>())
    };
    let one = |r: &Region| {
        Some(Region {
            outer: wound(moved(&r.outer, false)?, true),
            holes: r.holes.iter().filter_map(|h| moved(h, true)).collect(),
        })
    };
    regions.iter().map(one).collect()
}

/// The points of a moved outline that are left, in order.
fn kept(line: &(Vec<DVec2>, Vec<usize>)) -> Vec<usize> {
    let mut out: Vec<usize> = line.1.clone();
    out.dedup();
    while out.len() > 1 && out[0] == out[out.len() - 1] {
        out.pop();
    }
    out
}

/// Rounded edges for [`extrude`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rounding {
    pub width: f64,
    pub segments: u32,
}

/// Whether edges this wide fit on the outlines.
fn fits(regions: &[Region], width: f64) -> bool {
    let line = |l: &Vec<DVec2>, ccw| {
        let l = inset(&wound(l.clone(), ccw), width)?;
        let l: Vec<DVec2> = kept(&l).into_iter().map(|i| l.0[i]).collect();
        ((area2(&l) > 0.0) == ccw).then_some(l)
    };
    regions.iter().all(|r| {
        let Some(outer) = line(&r.outer, true) else {
            return false;
        };
        let holes: Option<Vec<_>> = r.holes.iter().map(|h| line(h, false)).collect();
        holes.is_some_and(|holes| {
            let refs: Vec<&[DVec2]> = std::iter::once(&outer)
                .chain(&holes)
                .map(|l| &l[..])
                .collect();
            // Wide enough, one outline can pass another and be clear of it again.
            let nested = holes.iter().enumerate().all(|(i, h)| {
                let mut others = holes.iter().enumerate().filter(|(j, _)| *j != i);
                contains(&outer, h[0]) && !others.any(|(_, g)| contains(g, h[0]))
            });
            nested && crossing(&refs).is_none()
        })
    })
}

/// Pull regions into solids from z = -depth/2 to depth/2. Outlines must not cross. Faces are
/// tagged `front` (+Z), `back`, `side`, `hole` and, with rounded edges, `bevel`. If the
/// rounding does not fit, the error is about the widest that does.
pub fn extrude(regions: &[Region], depth: f64, round: Option<Rounding>) -> Result<Mesh, f64> {
    let half = depth / 2.0;
    // Outlines from front to back: how far in, and where.
    let mut levels = vec![(0.0, half), (0.0, -half)];
    if let Some(r) = round {
        if r.width >= half || !fits(regions, r.width) {
            let (mut lo, mut hi) = (0.0, r.width.min(half));
            for _ in 0..12 {
                let mid = (lo + hi) / 2.0;
                if fits(regions, mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return Err(lo * 0.99);
        }
        let front: Vec<(f64, f64)> = (0..=r.segments)
            .map(|s| {
                let (sin, cos) =
                    (s as f64 / r.segments as f64 * std::f64::consts::FRAC_PI_2).sin_cos();
                let cos = if s == r.segments { 0.0 } else { cos };
                (r.width * (1.0 - sin), half - r.width * (1.0 - cos))
            })
            .collect();
        levels = front.clone();
        levels.extend(front.iter().rev().map(|(i, z)| (*i, -z)));
    }
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut faces = Vec::new();
    let (mut lo, mut hi) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
    for p in regions.iter().flat_map(|r| &r.outer) {
        (lo, hi) = (lo.min(*p), hi.max(*p));
    }
    // One texture over the longest side, evenly in both directions.
    let size = (hi - lo).max_element().max(1e-300);
    for r in regions {
        let mut lines = vec![wound(r.outer.clone(), true)];
        lines.extend(r.holes.iter().map(|h| wound(h.clone(), false)));
        // Vertex numbers of every outline point on every level.
        let mut ids: Vec<Vec<Vec<u32>>> = Vec::with_capacity(levels.len());
        let mut ends = (Vec::new(), Vec::new());
        for (k, (by, z)) in levels.iter().enumerate() {
            let mut on_level = Vec::with_capacity(lines.len());
            for l in &lines {
                let moved = inset(l, *by).ok_or(0.0)?;
                let mut id = vec![0; l.len()];
                let left = kept(&moved);
                for &i in &left {
                    id[i] = positions.len() as u32;
                    positions.push([moved.0[i].x, moved.0[i].y, *z]);
                }
                on_level.push(moved.1.iter().map(|&o| id[o]).collect::<Vec<u32>>());
                if k == 0 {
                    ends.0
                        .push(left.iter().map(|&i| moved.0[i]).collect::<Vec<_>>());
                    ends.1.push(left);
                }
            }
            ids.push(on_level);
        }
        let (cap_lines, left) = ends;
        let flat: Vec<DVec2> = cap_lines.iter().flatten().copied().collect();
        let number = |level: usize| -> Vec<u32> {
            let lines = left.iter().zip(&ids[level]);
            lines.flat_map(|(l, id)| l.iter().map(|&i| id[i])).collect()
        };
        let (front, back) = (number(0), number(levels.len() - 1));
        let mut cap = |line: Vec<u32>| {
            let uv = |i: &u32, flip: bool| {
                let p = (flat[*i as usize] - lo) / size;
                let u = if flip { 1.0 - p.x } else { p.x };
                [u as f32, 1.0 - p.y as f32]
            };
            faces.push(Face {
                uvs: line.iter().map(|i| uv(i, false)).collect(),
                indices: line.iter().map(|i| front[*i as usize]).collect(),
                tag: Some("front".into()),
            });
            faces.push(Face {
                uvs: line.iter().rev().map(|i| uv(i, true)).collect(),
                indices: line.iter().rev().map(|i| back[*i as usize]).collect(),
                tag: Some("back".into()),
            });
        };
        if lines.len() == 1 && flat.len() <= MAX_CAP {
            cap((0..flat.len() as u32).collect());
        } else {
            for t in fill(&cap_lines[0], &cap_lines[1..]) {
                cap(t.to_vec());
            }
        }
        let middle = levels.len() / 2 - 1;
        let mut down = 0.0;
        for (k, pair) in levels.windows(2).enumerate() {
            let next_down = down + (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1) / size;
            let (v0, v1) = (down as f32, next_down as f32);
            down = next_down;
            for (l, line) in lines.iter().enumerate() {
                let m = line.len();
                let (upper, lower) = (&ids[k][l], &ids[k + 1][l]);
                let mut along = 0.0;
                for i in 0..m {
                    let j = (i + 1) % m;
                    let next = along + (line[j] - line[i]).length() / size;
                    let (u0, u1) = (along as f32, next as f32);
                    let tag = match (k == middle, l) {
                        (false, _) => "bevel",
                        (_, 0) => "side",
                        _ => "hole",
                    };
                    let mut corners = vec![
                        (lower[i], [u0, v1]),
                        (lower[j], [u1, v1]),
                        (upper[j], [u1, v0]),
                        (upper[i], [u0, v0]),
                    ];
                    corners.dedup_by_key(|c| c.0);
                    if corners.len() > 2 {
                        faces.push(Face {
                            indices: corners.iter().map(|c| c.0).collect(),
                            uvs: corners.iter().map(|c| c.1).collect(),
                            tag: Some(tag.into()),
                        });
                    }
                    along = next;
                }
            }
        }
    }
    Ok(Mesh {
        positions,
        faces,
        colors: Vec::new(),
        smooth_deg: None,
    })
}

/// Sort loose outlines into regions: one inside an odd number of others is a hole.
pub fn regions(lines: Vec<Vec<DVec2>>) -> Vec<Region> {
    let boxes: Vec<(DVec2, DVec2)> = lines
        .iter()
        .map(|l| {
            l.iter()
                .fold((l[0], l[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
        })
        .collect();
    let inside: Vec<Vec<usize>> = (0..lines.len())
        .map(|i| {
            let p = lines[i][0];
            let near = |j: usize| p.cmpge(boxes[j].0).all() && p.cmple(boxes[j].1).all();
            (0..lines.len())
                .filter(|&j| j != i && near(j) && contains(&lines[j], p))
                .collect()
        })
        .collect();
    let mut out: Vec<(usize, Region)> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if inside[i].len().is_multiple_of(2) {
            let r = Region {
                outer: l.clone(),
                holes: Vec::new(),
            };
            out.push((i, r));
        }
    }
    for (i, l) in lines.iter().enumerate() {
        if !inside[i].len().is_multiple_of(2) {
            // The deepest outline around it.
            let owner = out
                .iter_mut()
                .filter(|(j, _)| inside[i].contains(j))
                .max_by_key(|(j, _)| inside[*j].len());
            if let Some((_, r)) = owner {
                r.holes.push(l.clone());
            }
        }
    }
    out.into_iter().map(|(_, r)| r).collect()
}

/// Lay a mesh made in the XY plane down on another: outline points become `[x, z]` seen from
/// +Y, or `[z, y]` seen from +X. Keeps faces outward and renames the end caps.
pub fn onto(mut mesh: Mesh, axis: usize) -> Mesh {
    if axis == 2 {
        return mesh;
    }
    let (front, back) = [("right", "left"), ("top", "bottom")][axis];
    for p in &mut mesh.positions {
        let q = DVec3::from_array(*p);
        *p = if axis == 1 {
            [q.x, q.z, q.y]
        } else {
            [q.z, q.y, q.x]
        };
    }
    for f in &mut mesh.faces {
        f.indices.reverse();
        f.uvs.reverse();
        match f.tag.as_deref() {
            Some("front") => f.tag = Some(front.into()),
            Some("back") => f.tag = Some(back.into()),
            _ => {}
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(at: [f64; 2], half: f64) -> Vec<DVec2> {
        [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]]
            .map(|c| DVec2::from_array(at) + DVec2::from_array(c) * half)
            .to_vec()
    }

    #[test]
    fn a_plate_with_holes_is_closed_and_exact() {
        // Nine holes: three share a height, so cuts run through lined-up corners.
        let holes: Vec<_> = (0..9)
            .map(|i| square([(i % 3) as f64 - 1.0, (i / 3) as f64 - 1.0], 0.2))
            .collect();
        let r = Region {
            outer: square([0.0, 0.0], 2.0),
            holes,
        };
        for axis in 0..3 {
            let m = onto(extrude(std::slice::from_ref(&r), 0.5, None).unwrap(), axis);
            let t = m.topology();
            assert!(t.closed_manifold);
            assert_eq!(t.genus, Some(9));
            assert!((m.volume() - (16.0 - 9.0 * 0.16) * 0.5).abs() < 1e-9);
        }
    }

    #[test]
    fn rounded_edges_fit_or_say_what_would() {
        let r = [Region {
            outer: square([0.0, 0.0], 1.0),
            holes: vec![square([0.0, 0.0], 0.5)],
        }];
        let round = |width| Some(Rounding { width, segments: 1 });
        let m = extrude(&r, 0.4, round(0.1)).unwrap();
        assert!(m.topology().closed_manifold);
        let round3 = Rounding {
            width: 0.1,
            segments: 3,
        };
        let d = extrude(&r, 0.4, Some(round3)).unwrap().to_draw_mesh();
        let front = d
            .positions
            .iter()
            .zip(&d.normals)
            .filter(|(p, _)| p[2] == 0.2);
        assert!(front.clone().count() > 8 && front.clone().all(|(_, n)| n[2] > 0.9999));
        // Two chamfers on each of the outer and the inner square.
        let cut = |side: f64, grow: f64| {
            let far = side + grow * 0.2;
            (side * side - (side * side + side * far + far * far) / 3.0).abs() * 0.1
        };
        let want = 3.0 * 0.4 - 2.0 * cut(2.0, -1.0) - 2.0 * cut(1.0, 1.0);
        assert!((m.volume() - want).abs() < 1e-9, "{} {want}", m.volume());
        let most = extrude(&r, 2.0, round(0.4)).map(|_| ()).unwrap_err();
        assert!((0.24..0.25).contains(&most), "{most}");
        assert!(extrude(&r, 2.0, round(most)).is_ok());
    }

    #[test]
    fn crossings_are_found_and_neighbours_are_not() {
        let s = square([0.0, 0.0], 1.0);
        assert_eq!(crossing(&[&s]), None);
        let bow = [[0., 0.], [1., 1.], [1., 0.], [0., 1.]].map(DVec2::from_array);
        assert!(crossing(&[&bow]).is_some());
        assert!(crossing(&[&s, &square([1.0, 0.0], 0.5)]).is_some());
        assert_eq!(crossing(&[&s, &square([0.0, 0.0], 0.5)]), None);
        let fold = [[0., 0.], [2., 0.], [1., 0.], [1., 1.]].map(DVec2::from_array);
        assert!(crossing(&[&fold]).is_some());
    }

    #[test]
    fn nested_outlines_become_regions() {
        let r = regions(vec![
            square([0., 0.], 0.5),
            square([0., 0.], 3.0),
            square([0., 0.], 2.0),
        ]);
        assert_eq!(r.len(), 2);
        assert_eq!(r.iter().map(|r| r.holes.len()).sum::<usize>(), 1);
    }
}
