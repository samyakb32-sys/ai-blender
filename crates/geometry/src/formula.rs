//! Shapes that formulas give: surfaces over a grid, and tubes along a curve. The same points may
//! come several times, once for every frame; the faces between them stay.

use crate::{Face, Mesh};
use glam::{DQuat, DVec3};

/// A mesh between the points of a grid, and which of them each of its points is.
pub struct Net {
    pub mesh: Mesh,
    pub from: Vec<u32>,
}

impl Net {
    /// The points of the mesh at another time.
    pub fn at(&self, grid: &[DVec3]) -> Vec<[f32; 3]> {
        let of = |i: &u32| grid[*i as usize].as_vec3().to_array();
        self.from.iter().map(of).collect()
    }
}

/// Lays faces between `(nu + 1) * (nv + 1)` points, `u` first. What lies together at the border in
/// every frame is one: the ends of something round, and its poles.
pub fn net(frames: &[Vec<DVec3>], [nu, nv]: [usize; 2]) -> Net {
    let w = nu + 1;
    let id = |i: usize, j: usize| j * w + i;
    let first = &frames[0];
    let lo = first.iter().copied().fold(DVec3::MAX, DVec3::min);
    let hi = first.iter().copied().fold(DVec3::MIN, DVec3::max);
    let near = (hi - lo).max_element().max(1e-9) * 1e-6;
    let mut one: Vec<usize> = (0..w * (nv + 1)).collect();
    let mut join = |a: usize, b: usize| {
        if frames.iter().all(|f| f[a].distance(f[b]) <= near) {
            let (a, b) = (root(&one, a), root(&one, b));
            one[a.max(b)] = a.min(b);
        }
    };
    for j in 0..=nv {
        join(id(0, j), id(nu, j));
        for i in [0, nu].into_iter().filter(|_| j < nv) {
            join(id(i, j), id(i, j + 1));
        }
    }
    for i in 0..=nu {
        join(id(i, 0), id(i, nv));
        for j in [0, nv].into_iter().filter(|_| i < nu) {
            join(id(i, j), id(i + 1, j));
        }
    }
    let mut new = vec![u32::MAX; one.len()];
    let mut from = Vec::new();
    for (k, new) in new.iter_mut().enumerate() {
        if root(&one, k) == k {
            *new = from.len() as u32;
            from.push(k as u32);
        }
    }
    let mut faces = Vec::with_capacity(nu * nv);
    for j in 0..nv {
        for i in 0..nu {
            let mut f = Face {
                indices: Vec::with_capacity(4),
                uvs: Vec::with_capacity(4),
                tag: Some("surface".to_owned()),
            };
            for (i, j) in [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)] {
                let k = new[root(&one, id(i, j))];
                if !f.indices.contains(&k) {
                    f.indices.push(k);
                    let (u, v) = (i as f32 / nu as f32, j as f32 / nv as f32);
                    f.uvs.push([u, 1.0 - v]);
                }
            }
            if f.indices.len() > 2 {
                faces.push(f);
            }
        }
    }
    let positions = from.iter().map(|i| first[*i as usize].to_array()).collect();
    let mesh = Mesh {
        positions,
        faces,
        ..Mesh::default()
    };
    Net { mesh, from }
}

fn root(one: &[usize], mut k: usize) -> usize {
    while one[k] != k {
        k = one[k];
    }
    k
}

/// Rings of `sides` points along a curve, as a grid for [`net`]: round first, then along. `ahead`
/// is where the first ring begins; it is kept from frame to frame so that nothing spins.
pub fn rings(path: &[DVec3], radii: &[f64], sides: usize, ahead: &mut Option<DVec3>) -> Vec<DVec3> {
    let n = path.len();
    let size = path.iter().map(|p| p.distance(path[0])).fold(0.0, f64::max);
    let closed = path[0].distance(path[n - 1]) <= size * 1e-6;
    let step = |k: usize| {
        // Over what lies on one spot.
        let far = |q: &&DVec3| q.distance(path[k]) > size * 1e-9;
        let next = path[k + 1..].iter().find(far);
        let last = path[..k].iter().rev().find(far);
        match (next, last) {
            (Some(b), Some(a)) => (*b - path[k]).normalize() + (path[k] - *a).normalize(),
            (Some(b), None) => *b - path[k],
            (None, Some(a)) => path[k] - *a,
            _ => DVec3::Y,
        }
        .normalize_or(DVec3::Y)
    };
    let mut ways: Vec<DVec3> = (0..n).map(step).collect();
    if closed && n > 2 {
        let both = (ways[0] + ways[n - 1]).normalize_or(ways[0]);
        (ways[0], ways[n - 1]) = (both, both);
    }
    let start = ahead.unwrap_or_else(|| ways[0].any_orthonormal_vector());
    let start =
        (start - ways[0] * start.dot(ways[0])).normalize_or(ways[0].any_orthonormal_vector());
    *ahead = Some(start);
    let mut sides_of = vec![start];
    for k in 1..n {
        let turn = DQuat::from_rotation_arc(ways[k - 1], ways[k]);
        let s = turn * sides_of[k - 1];
        sides_of.push((s - ways[k] * s.dot(ways[k])).normalize_or(start));
    }
    // Where the ends meet, what is left of a turn is spread over all of it.
    let left = if closed {
        let last = sides_of[n - 1];
        last.cross(start).dot(ways[0]).atan2(last.dot(start))
    } else {
        0.0
    };
    let mut out = Vec::with_capacity(n * (sides + 1));
    for k in 0..n {
        let more = left * k as f64 / (n - 1) as f64;
        for i in 0..=sides {
            let a = (i % sides) as f64 / sides as f64 * std::f64::consts::TAU + more;
            let s = sides_of[k];
            let out_ = s * a.cos() + ways[k].cross(s) * a.sin();
            out.push(path[k] + out_ * radii[k].max(0.0));
        }
    }
    out
}

/// Closes the open ends of a tube made of [`rings`]: tagged `start` and `end`.
pub fn caps(net: &mut Net, sides: usize, rows: usize) {
    let w = sides + 1;
    let has = |k: usize| net.from.binary_search(&(k as u32)).ok();
    let ring = |j: usize| {
        (0..sides)
            .map(|i| has(j * w + i))
            .collect::<Option<Vec<_>>>()
    };
    // An end that is a point, or lies on the other one, has lost points.
    let (Some(a), Some(b)) = (ring(0), ring(rows - 1)) else {
        let only = [(ring(0), "start"), (ring(rows - 1), "end")];
        // Of a closed tube the first ring is there and the last is not, but nothing is open.
        if net.mesh.topology().boundary_edges > 0 {
            for (r, tag) in only {
                if let Some(r) = r {
                    net.mesh.faces.push(cap(&r, tag, tag == "start"));
                }
            }
        }
        return;
    };
    net.mesh.faces.push(cap(&a, "start", true));
    net.mesh.faces.push(cap(&b, "end", false));
}

fn cap(ring: &[usize], tag: &str, back: bool) -> Face {
    let n = ring.len();
    let order = (0..n).map(|k| if back { n - 1 - k } else { k });
    let uv = |k: usize| {
        let a = k as f32 / n as f32 * std::f32::consts::TAU;
        [0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()]
    };
    Face {
        indices: order.clone().map(|k| ring[k] as u32).collect(),
        uvs: order.map(uv).collect(),
        tag: Some(tag.to_owned()),
    }
}

/// Turns all faces round if they look the wrong way: something round shows its outside, a sheet
/// its upper side, or if it stands upright the one towards +Z. Gives twice the area.
pub fn face_out(mesh: &mut Mesh) -> f64 {
    let mut all = DVec3::ZERO;
    let (mut area, mut middle) = (0.0, DVec3::ZERO);
    let of = |f: &Face| {
        let p = |k: usize| DVec3::from_array(mesh.positions[f.indices[k] as usize]);
        let n: DVec3 = (1..f.indices.len() - 1)
            .map(|k| (p(k) - p(0)).cross(p(k + 1) - p(0)))
            .sum();
        let mid = (0..f.indices.len()).map(p).sum::<DVec3>() / f.indices.len() as f64;
        (n, mid)
    };
    let sides: Vec<_> = mesh.faces.iter().map(of).collect();
    for (n, mid) in &sides {
        all += *n;
        area += n.length();
        middle += *mid * n.length();
    }
    middle /= f64::max(area, 1e-300);
    let right = if all.length() > 0.3 * area {
        let n = all.normalize();
        let first = [n.y, n.z, n.x];
        first.into_iter().find(|v| v.abs() > 0.2).unwrap_or(1.0)
    } else {
        sides.iter().map(|(n, mid)| n.dot(*mid - middle)).sum()
    };
    if right < 0.0 {
        for f in &mut mesh.faces {
            f.indices.reverse();
            f.uvs.reverse();
        }
    }
    area
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    fn grid([nu, nv]: [usize; 2], f: impl Fn(f64, f64) -> DVec3) -> Vec<DVec3> {
        let of = |k: usize| {
            let (i, j) = (k % (nu + 1), k / (nu + 1));
            f(i as f64 / nu as f64, j as f64 / nv as f64)
        };
        (0..(nu + 1) * (nv + 1)).map(of).collect()
    }

    #[test]
    fn what_meets_is_one_and_faces_out() {
        let ball = |u: f64, v: f64| {
            let (a, b) = (u * TAU, v * PI);
            DVec3::new(b.sin() * a.cos(), b.cos(), b.sin() * a.sin())
        };
        let ring = |u: f64, v: f64| {
            let (a, b) = (u * TAU, v * TAU);
            let r = 1.0 + 0.3 * b.cos();
            DVec3::new(r * a.cos(), 0.3 * b.sin(), r * a.sin())
        };
        for (shape, volume) in [
            (&ball as &dyn Fn(f64, f64) -> DVec3, 4.0 / 3.0 * PI),
            (&ring, 2.0 * PI * PI * 0.09),
        ] {
            let n = [96, 64];
            let mut m = net(&[grid(n, shape)], n).mesh;
            face_out(&mut m);
            assert_eq!(m.topology().boundary_edges, 0);
            assert!((m.volume() / volume - 1.0).abs() < 0.01, "{}", m.volume());
        }
        // A sheet stays open and looks up; ends that part later are two from the start.
        let hill = |u: f64, v: f64| DVec3::new(u, (u * 9.0).sin() * 0.1, v);
        let mut m = net(&[grid([20, 20], hill)], [20, 20]).mesh;
        face_out(&mut m);
        assert_eq!(m.positions.len(), 441);
        assert!((0..400).all(|k| m.face_normal(k).y > 0.0));
        let open = |u: f64, v: f64| DVec3::new((u * 6.0).cos(), v, (u * 6.0).sin());
        let round = |u: f64, v: f64| DVec3::new((u * TAU).cos(), v, (u * TAU).sin());
        let both = [grid([20, 4], round), grid([20, 4], open)];
        assert_eq!(net(&both, [20, 4]).from.len(), 105);
        assert_eq!(net(&both[..1], [20, 4]).from.len(), 100);
    }

    #[test]
    fn the_language_knows_distances_and_turns() {
        use crate::expr::{compile, Setting};
        let lets = Default::default();
        let say = |text: &str| {
            let set = Setting {
                lets: &lets,
                vars: &[],
                seed: 0,
                reach: None,
            };
            let p = compile(&set, &[("x", text, true)]).unwrap_or_else(|f| panic!("{}", f.message));
            let mut room = Vec::new();
            p.run(1, &[], &[], &mut room);
            p.output(&room, 0, 0)
        };
        let one =
            |text: &str, v: f64| assert!((say(text).x - v).abs() < 1e-9, "{text} {}", say(text));
        one("box(vec3(2,0,0), vec3(0.5))", 1.5);
        one("box(vec3(0.4,0,0), vec3(0.5))", -0.1);
        one("ring(vec3(2,0,0), 1.5)", 0.5);
        one("segment(vec3(0,3,0), vec3(-1,0,0), vec3(1,0,0))", 3.0);
        one("segment(vec3(4,4,0), vec3(-1,0,0), vec3(1,0,0))", 5.0);
        one("smin(1, 5, 0.5)", 1.0);
        one("smax(1, 5, 0.5)", 5.0);
        one("smin(1, 1, 0.4)", 0.9);
        assert!(say("turn_y(vec3(0,0,1), 90)").distance(DVec3::X) < 1e-9);
        assert!(say("turn_x(vec3(0,1,0), 90)").distance(DVec3::Z) < 1e-9);
        assert!(say("turn_z(vec3(1,0,0), 90)").distance(DVec3::Y) < 1e-9);
    }

    #[test]
    fn tubes_are_closed_and_do_not_twist() {
        let sides = 12;
        let knot = |k: usize| {
            let t = k as f64 / 200.0 * TAU;
            let r = 2.0 + (3.0 * t).cos();
            DVec3::new(r * (2.0 * t).cos(), (3.0 * t).sin(), r * (2.0 * t).sin())
        };
        let line = |k: usize| DVec3::new(0.0, k as f64 * 0.01, 0.0);
        for (path, end, len) in [
            ((0..=200).map(knot).collect::<Vec<_>>(), 0.1, None),
            ((0..=200).map(line).collect(), 0.1, Some(2.0)),
            ((0..=200).map(line).collect(), 0.0, None),
        ] {
            let radii: Vec<f64> = (0..=200)
                .map(|k| if k == 200 { end } else { 0.1 })
                .collect();
            let g = rings(&path, &radii, sides, &mut None);
            let mut t = net(&[g], [sides, 200]);
            caps(&mut t, sides, 201);
            face_out(&mut t.mesh);
            assert_eq!(t.mesh.topology().boundary_edges, 0);
            assert!(t.mesh.volume() > 0.0);
            if let Some(len) = len {
                let round = 0.5 * 12.0 * (TAU / 12.0).sin() * 0.01;
                assert!((t.mesh.volume() - round * len).abs() < 1e-6);
            }
        }
    }
}
