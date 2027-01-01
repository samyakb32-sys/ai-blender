//! Curves and text as meshes.

use super::file::At;
use super::mesh::tag;
use engine3d_geometry::extrude::{self, Region, Rounding};
use engine3d_geometry::{text, Face, Mesh};
use glam::{DMat3, DVec2, DVec3};
use std::f64::consts::PI;

/// Most points along one line.
const MOST: usize = 20_000;

struct Line {
    points: Vec<DVec3>,
    /// Times the thickness, at each point.
    thick: Vec<f64>,
    closed: bool,
    material: i64,
    /// Which way it starts and ends, if its handles say so.
    ends: Option<[DVec3; 2]>,
}

fn bezier([a, b, c, d]: [DVec3; 4], t: f64) -> DVec3 {
    let u = 1.0 - t;
    a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
}

/// Points of a curve with weights between its control points.
fn nurbs(p: &[(DVec3, f64, f64)], order: usize, flag: i64, steps: usize) -> Vec<(DVec3, f64)> {
    let closed = flag & 1 != 0;
    let mut p = p.to_vec();
    if closed {
        let more: Vec<_> = p.iter().take(order - 1).copied().collect();
        p.extend(more);
    }
    let (n, k) = (p.len(), order);
    // The ends are met if there are as many equal knots there as the order.
    let ends = flag & 2 != 0 && !closed;
    let knot = |i: usize| match ends {
        true => i.clamp(k - 1, n) as f64,
        false => i as f64,
    };
    let (from, to) = (knot(k - 1), knot(n));
    let count = ((n - k + 1) * steps).clamp(1, MOST);
    let last = if closed { count } else { count + 1 };
    (0..last)
        .map(|s| {
            let t = (from + (to - from) * s as f64 / count as f64).min(to - 1e-9);
            let span = (k - 1..n).rev().find(|i| knot(*i) <= t).unwrap_or(k - 1);
            let mut d: Vec<(DVec3, f64, f64)> = (0..k)
                .map(|j| p[j + span + 1 - k])
                .map(|(q, w, r)| (q * w, w, r * w))
                .collect();
            for r in 1..k {
                for j in (r..k).rev() {
                    let i = j + span + 1 - k;
                    let (a, b) = (knot(i), knot(i + k - r));
                    let x = if b > a { (t - a) / (b - a) } else { 0.0 };
                    let (l, h) = (d[j - 1], d[j]);
                    d[j] = (
                        l.0.lerp(h.0, x),
                        l.1 + (h.1 - l.1) * x,
                        l.2 + (h.2 - l.2) * x,
                    );
                }
            }
            let (q, w, r) = d[k - 1];
            let w = if w.abs() > 1e-12 { w } else { 1.0 };
            (q / w, r / w)
        })
        .collect()
}

fn lines(c: &At, warn: &mut Vec<String>) -> Vec<Line> {
    let mut out = Vec::new();
    let fine = |n: &At| {
        let (render, own) = (c.n("resolu_ren"), n.n("resolu"));
        (if render > 0 { render } else { own }).clamp(1, 200) as usize
    };
    for n in c.list("nurb") {
        let closed = n.n("flagu") & 1 != 0;
        let (count, rows) = (n.n("pntsu").max(0) as usize, n.n("pntsv"));
        if rows > 1 {
            warn.push(
                "a curved surface (NURBS) was left out; make it a mesh in Blender first".into(),
            );
            continue;
        }
        let steps = fine(&n);
        let mut ends = None;
        let made: Vec<(DVec3, f64)> = if n.n("type") & 7 == 1 {
            let b = n.many("bezt", "BezTriple", count);
            let at =
                |b: &At, k: usize| DVec3::from_array([0, 1, 2].map(|a| b.nth("vec", k * 3 + a)));
            let mut made = Vec::new();
            let pairs = if closed {
                b.len()
            } else {
                b.len().saturating_sub(1)
            };
            if let Some((a, z)) = b.first().zip(b.last()).filter(|_| !closed) {
                ends = Some([at(a, 2) - at(a, 1), at(z, 1) - at(z, 0)]);
            }
            for i in 0..pairs {
                // One that closes starts at its last point.
                let i = if closed { (i + pairs - 1) % pairs } else { i };
                let (a, z) = (&b[i], &b[(i + 1) % b.len()]);
                let four = [at(a, 1), at(a, 2), at(z, 0), at(z, 1)];
                // Straight between corners: no points in between.
                let line = (four[3] - four[0]).normalize_or_zero();
                let off = |p: DVec3| (p - four[0]).cross(line).length();
                let straight = off(four[1]).max(off(four[2])) < 1e-6;
                let steps = if straight { 1 } else { steps };
                let (r, s) = (a.f("radius"), z.f("radius"));
                let on = |k: usize| k as f64 / steps as f64;
                made.extend((0..steps).map(|k| (bezier(four, on(k)), r + (s - r) * on(k))));
            }
            if let Some(z) = b.last().filter(|_| !closed) {
                made.push((at(z, 1), z.f("radius")));
            }
            made
        } else {
            let p = n.many("bp", "BPoint", count);
            let four = |p: &At| p.v::<4>("vec");
            let p: Vec<(DVec3, f64, f64)> = p
                .iter()
                .map(|p| (DVec3::from_slice(&four(p)[..3]), four(p)[3], p.f("radius")))
                .collect();
            let order = n.n("orderu").clamp(2, 6) as usize;
            if n.n("type") & 7 == 4 && p.len() >= order {
                nurbs(&p, order, n.n("flagu"), steps)
            } else {
                p.iter().map(|p| (p.0, p.2)).collect()
            }
        };
        let mut made: Vec<(DVec3, f64)> = made.into_iter().take(MOST).collect();
        made.dedup_by(|a, b| a.0.distance(b.0) < 1e-9);
        if closed && made.len() > 1 && made[0].0.distance(made[made.len() - 1].0) < 1e-9 {
            made.pop();
        }
        if made.len() > 1 {
            out.push(Line {
                points: made.iter().map(|p| p.0).collect(),
                thick: made.iter().map(|p| p.1).collect(),
                closed,
                material: n.n("mat_nr"),
                ends,
            });
        }
    }
    out
}

/// What runs along a curve, seen from its end: points to its side and up.
fn profile(c: &At, warn: &mut Vec<String>) -> Option<(Vec<DVec2>, bool)> {
    let (up, round) = (c.f("ext1"), c.f("ext2"));
    if let Some(o) = c.go("bevobj") {
        let shape = o.go("data").map(|d| lines(&d, warn)).unwrap_or_default();
        let scale = o.v::<3>("size");
        let l = shape.into_iter().next()?;
        let p = l
            .points
            .iter()
            .map(|p| DVec2::new(p.x * scale[0], p.y * scale[1]));
        return Some((p.collect(), l.closed));
    }
    if round > 0.0 {
        let half = 2 + 2 * c.n("bevresol").clamp(0, 32) as usize / 2;
        let half = half.max(2);
        let mut p = Vec::new();
        for (side, up) in [(0.0, up), (PI, -up)] {
            let n = half + usize::from(up != 0.0);
            for k in 0..n {
                let a = side + PI * k as f64 / half as f64;
                p.push(DVec2::from_angle(a) * round + DVec2::new(0.0, up));
            }
        }
        return Some((p, true));
    }
    (up > 0.0).then(|| (vec![DVec2::new(0.0, -up), DVec2::new(0.0, up)], false))
}

/// Sideways, up and ahead at each point of a line, without twisting on the way.
fn frames(l: &Line, flat: bool) -> Vec<DMat3> {
    let n = l.points.len();
    let way = |i: usize| {
        let told = match (l.ends, i) {
            (Some(e), 0) => e[0],
            (Some(e), i) if i + 1 == n => e[1],
            _ => DVec3::ZERO,
        };
        if told.length() > 1e-9 {
            return told.normalize();
        }
        let before = if i > 0 {
            i - 1
        } else if l.closed {
            n - 1
        } else {
            0
        };
        let after = if i + 1 < n {
            i + 1
        } else if l.closed {
            0
        } else {
            n - 1
        };
        let (a, b, c) = (l.points[before], l.points[i], l.points[after]);
        let d = (b - a).normalize_or_zero() + (c - b).normalize_or_zero();
        d.normalize_or((c - a).normalize_or(DVec3::X))
    };
    // One that closes is begun at its last point.
    let begin = if l.closed { n - 1 } else { 0 };
    let first = way(begin);
    let up = if flat || first.z.abs() < 0.95 {
        DVec3::Z
    } else {
        DVec3::Y
    };
    let mut up = up.reject_from_normalized(first).normalize_or(DVec3::Y);
    let mut before = first;
    let mut frames = Vec::new();
    for i in 0..n {
        let d = way((begin + i) % n);
        up = glam::DQuat::from_rotation_arc(before, d) * up;
        up = up.reject_from_normalized(d).normalize_or(up);
        before = d;
        frames.push(DMat3::from_cols(up.cross(d), up, d));
    }
    if l.closed {
        // What it has turned when it comes back is spread over the way.
        let back = glam::DQuat::from_rotation_arc(before, first) * up;
        let f = frames[0];
        let over = back.dot(f.x_axis).atan2(back.dot(f.y_axis));
        for (i, f) in frames.iter_mut().enumerate() {
            let turn = glam::DQuat::from_axis_angle(f.z_axis, over * (i + 1) as f64 / n as f64);
            *f = DMat3::from_quat(turn) * *f;
        }
        frames.rotate_left(1);
    }
    frames
}

/// A profile drawn along a line without twisting on the way.
fn along(l: &Line, profile: &[DVec2], ring: bool, flat: bool, caps: bool, mesh: &mut Mesh) {
    let n = l.points.len();
    let (start, m) = (mesh.positions.len() as u32, profile.len() as u32);
    let frames = frames(l, flat);
    let mut far = vec![0.0; n + 1];
    for i in 0..n {
        far[i + 1] = far[i] + l.points[i].distance(l.points[(i + 1) % n]);
    }
    for (i, f) in frames.iter().enumerate() {
        // Corners are as wide as the rest.
        let next = l.points[(i + 1) % n] - l.points[i];
        let turn = next.normalize_or(f.z_axis).dot(f.z_axis).clamp(0.4, 1.0);
        let wide = if i + 1 < n || l.closed {
            1.0 / turn
        } else {
            1.0
        };
        for p in profile {
            let q = DVec3::new(p.x * if flat { wide } else { 1.0 }, p.y, 0.0) * l.thick[i];
            mesh.positions.push((l.points[i] + *f * q).to_array());
        }
    }
    let rows = if l.closed { n } else { n - 1 } as u32;
    let sides = if ring { m } else { m - 1 };
    let t = Some(tag(l.material, true));
    for i in 0..rows {
        for k in 0..sides {
            let (j, h) = ((i + 1) % n as u32, (k + 1) % m);
            let at = |i: u32, k: u32| start + i * m + k;
            let (u, v) = (
                |i: u32| far[i as usize] as f32,
                |k: u32| k as f32 / sides as f32,
            );
            mesh.faces.push(Face {
                indices: vec![at(i, k), at(i, h), at(j, h), at(j, k)],
                uvs: vec![
                    [u(i), v(k)],
                    [u(i), v(k + 1)],
                    [u(i + 1), v(k + 1)],
                    [u(i + 1), v(k)],
                ],
                tag: t.clone(),
            });
        }
    }
    if caps && ring && !l.closed {
        let flat = Some(tag(l.material, false));
        let uvs: Vec<[f32; 2]> = profile.iter().map(|p| [p.x as f32, p.y as f32]).collect();
        let last = start + (n as u32 - 1) * m;
        mesh.faces.push(Face {
            indices: (0..m).rev().map(|k| start + k).collect(),
            uvs: uvs.iter().rev().copied().collect(),
            tag: flat.clone(),
        });
        mesh.faces.push(Face {
            indices: (last..last + m).collect(),
            uvs,
            tag: flat,
        });
    }
}

/// Flat shapes with holes, from -`up` to `up`, their edges rounded outwards by `round`.
fn solid(regions: &[Region], c: &At, material: i64, mesh: &mut Mesh) -> Result<(), String> {
    let (up, round) = (c.f("ext1").abs(), c.f("ext2").abs());
    let deep = 2.0 * (up + round);
    if deep <= 0.0 {
        // Without a thickness: only the front.
        let made =
            extrude::extrude(regions, 1.0, None).map_err(|_| "its outline cannot be filled")?;
        let front = |f: &&Face| f.tag.as_deref() == Some("front");
        let start = mesh.positions.len() as u32;
        mesh.positions
            .extend(made.positions.iter().map(|p| [p[0], p[1], 0.0]));
        mesh.faces
            .extend(made.faces.iter().filter(front).map(|f| Face {
                indices: f.indices.iter().map(|i| i + start).collect(),
                uvs: f.uvs.clone(),
                tag: Some(tag(material, false)),
            }));
        return Ok(());
    }
    let segments = 2 + c.n("bevresol").clamp(0, 16) as u32;
    let rounding = (round > 0.0).then_some(Rounding {
        width: round,
        segments,
    });
    // Its edges bulge out beyond the outline.
    let larger = match round > 0.0 {
        true => extrude::grown(regions, round),
        false => None,
    };
    let regions = larger.as_deref().unwrap_or(regions);
    let made = extrude::extrude(regions, deep, rounding)
        .or_else(|_| extrude::extrude(regions, deep, None))
        .map_err(|_| "its outline cannot be filled")?;
    let b = made.local_bounds();
    let start = mesh.positions.len() as u32;
    let mid = (b.min.z + b.max.z) / 2.0;
    mesh.positions
        .extend(made.positions.iter().map(|p| [p[0], p[1], p[2] - mid]));
    mesh.faces.extend(made.faces.iter().map(|f| Face {
        indices: f.indices.iter().map(|i| i + start).collect(),
        uvs: f.uvs.clone(),
        tag: Some(tag(material, f.tag.as_deref() == Some("side"))),
    }));
    Ok(())
}

/// The first line of a curve, for things that go along it: its points, which ways are
/// sideways, up and ahead there, and whether it closes.
pub fn path(c: &At) -> Option<(Vec<DVec3>, Vec<DMat3>, bool)> {
    let l = lines(c, &mut Vec::new()).into_iter().next()?;
    let ways = frames(&l, c.n("flag") & 1 == 0);
    (l.points.len() > 1).then_some((l.points, ways, l.closed))
}

/// How thick it is at each point of `path`.
pub fn thick(c: &At) -> Vec<f64> {
    let l = lines(c, &mut Vec::new()).into_iter().next();
    l.map_or_else(Vec::new, |l| l.thick)
}

pub fn curve(c: &At, warn: &mut Vec<String>) -> Result<Mesh, String> {
    let flag = c.n("flag");
    let lines = lines(c, warn);
    let flat = flag & 1 == 0;
    let filled = flat && flag & 6 != 0;
    let mut mesh = Mesh::default();
    let mut left = Vec::new();
    for l in lines {
        if filled && l.closed && l.points.len() > 2 {
            left.push(l);
        } else if let Some((p, ring)) = profile(c, warn) {
            along(&l, &p, ring, flat, flag & (1 << 14) != 0, &mut mesh);
        }
    }
    if !left.is_empty() {
        let material = left[0].material;
        let outlines = left
            .iter()
            .map(|l| extrude::tidy(l.points.iter().map(|p| p.truncate()).collect()));
        let regions = extrude::regions(outlines.filter(|l| l.len() > 2).collect());
        solid(&regions, c, material, &mut mesh)?;
    }
    if c.go("taperobj").is_some() {
        warn.push("its taper is not known here; it is as thick everywhere".into());
    }
    mesh.colors.clear();
    Ok(mesh)
}

pub fn words(c: &At, warn: &mut Vec<String>) -> Result<Mesh, String> {
    let body = c.text("str");
    if body.trim().is_empty() {
        return Ok(Mesh::default());
    }
    let own = c
        .go("vfont")
        .and_then(|f| f.go("packedfile"))
        .and_then(|p| p.bytes("data"));
    let side = match c.n("spacemode") {
        1 => text::Align::Center,
        2 => text::Align::Right,
        _ => text::Align::Left,
    };
    // Capitals of the font that comes with Blender are 0.682 of its size.
    const CAPITAL: f64 = 0.682;
    let size = c.f("fsize").max(1e-6);
    let line = c.f("linedist").clamp(0.1, 10.0);
    let run = |font: &[u8]| {
        text::text(
            &body,
            font,
            size * CAPITAL,
            side,
            line,
            c.n("resolu").clamp(2, 12) as u32,
        )
    };
    let mut regions = match own.map(run) {
        Some(Ok(r)) => r,
        _ => {
            if c.go("vfont")
                .is_some_and(|f| !f.s("name").contains("builtin"))
            {
                warn.push(
                    "its font is not in the file; it is set in the font of this engine".into(),
                );
            }
            run(text::FONT).map_err(|e| format!("its text cannot be set: {e:?}"))?
        }
    };
    // Blender writes down where the middle of the words is and how far they reach.
    let (mid, half) = (c.v::<3>("loc"), c.v::<3>("size"));
    let all = || regions.iter().flat_map(|r| &r.outer);
    let (lo, hi) = all().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(l, h), p| {
        (l.min(*p), h.max(*p))
    });
    let round = c.f("ext2").abs();
    let want = DVec2::new(half[0] - round, half[1] - round) * 2.0;
    let by = want / (hi - lo);
    let near = |r: f64| (0.6..1.7).contains(&r);
    let known = c.n("texflag") & 1 != 0 && near(by.x) && near(by.y);
    let (scale, to) = if known {
        (by, DVec2::new(mid[0], mid[1]))
    } else {
        // From its first line: capitals stand on the line.
        let x = match side {
            text::Align::Left => (hi.x - lo.x) / 2.0,
            text::Align::Center => 0.0,
            text::Align::Right => (lo.x - hi.x) / 2.0,
        };
        let y = size * CAPITAL - (hi.y - lo.y) / 2.0;
        (DVec2::ONE, DVec2::new(x + c.f("xof"), y + c.f("yof")))
    };
    for r in &mut regions {
        for p in r.outer.iter_mut().chain(r.holes.iter_mut().flatten()) {
            *p = (*p - (lo + hi) / 2.0) * scale + to;
        }
    }
    let material = c
        .many("strinfo", "CharInfo", 1)
        .first()
        .map_or(0, |i| (i.n("mat_nr") - 1).max(0));
    let mut mesh = Mesh::default();
    solid(&regions, c, material, &mut mesh)?;
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circle_of_weights_is_round() {
        // A quarter: three points, the middle one weighing half the root of two.
        let p = |x, y, w| (DVec3::new(x, y, 0.0), w, 1.0);
        let q = [
            p(1.0, 0.0, 1.0),
            p(1.0, 1.0, 0.5f64.sqrt()),
            p(0.0, 1.0, 1.0),
        ];
        let line = nurbs(&q, 3, 2, 8);
        assert_eq!(line.len(), 9);
        assert!(line.iter().all(|p| (p.0.length() - 1.0).abs() < 1e-6));
        assert!(line[8].0.distance(DVec3::Y) < 1e-4);
    }
}
