//! Modifiers that only move points: bends, lattices, curves, hooks and the like.

use super::file::At;
use super::mesh::Body;
use super::modify::Others;
use super::nodes;
use super::old::Old;
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::{modify, Mesh};
use glam::{DMat3, DMat4, DQuat, DVec3};

/// A number of a modifier at this moment: `own` in the file, `name` for what moves it.
fn num(m: &At, others: &dyn Others, own: &str, name: &str) -> f64 {
    others.value(m, name, 0).unwrap_or_else(|| m.f(own))
}

fn at(p: [f64; 3]) -> DVec3 {
    DVec3::from_array(p)
}

/// Mean normal at every point, wide corners counting more.
fn normals_of(m: &Mesh) -> Vec<DVec3> {
    let mut sums = vec![DVec3::ZERO; m.positions.len()];
    for (fi, f) in m.faces.iter().enumerate() {
        let (n, all) = (m.face_normal(fi), f.indices.len());
        let p = |i: usize| at(m.positions[f.indices[i % all] as usize]);
        for i in 0..all {
            let (a, b) = (p(i + all - 1) - p(i), p(i + 1) - p(i));
            let wide = a.normalize_or_zero().dot(b.normalize_or_zero());
            sums[f.indices[i] as usize] += n * wide.clamp(-1.0, 1.0).acos();
        }
    }
    sums.into_iter().map(|n| n.normalize_or(DVec3::Z)).collect()
}

/// How much each point belongs to the vertex group a modifier keeps to; none: to all of it.
fn share(m: &At, name: &str, inverted: bool, body: &Body) -> Option<Vec<f64>> {
    let want = m.s(name);
    if want.is_empty() {
        return None;
    }
    let g = body.groups.iter().position(|n| *n == want)? as u32;
    let of = |i: usize| {
        let all = body.weights.get(i).into_iter().flatten();
        let w = all.filter(|w| w.0 == g).map(|w| w.1).sum::<f64>();
        if inverted {
            1.0 - w
        } else {
            w
        }
    };
    Some((0..body.mesh.positions.len()).map(of).collect())
}

/// Moves every point of the mesh and of its shapes.
fn moved(body: &mut Body, to: impl Fn(DVec3) -> DVec3, part: Option<&[f64]>, whole: f64) {
    let go = |i: usize, p: DVec3| {
        let w = whole * part.map_or(1.0, |w| w[i]);
        match w == 0.0 {
            true => p,
            false => p + (to(p) - p) * w,
        }
    };
    for s in &mut body.shapes {
        for (i, (d, p)) in s.iter_mut().zip(&body.mesh.positions).enumerate() {
            let p = at(*p);
            *d = (go(i, p + at(*d)) - go(i, p)).to_array();
        }
    }
    for (i, p) in body.mesh.positions.iter_mut().enumerate() {
        *p = go(i, at(*p)).to_array();
    }
}

/// Twist, bend, taper and stretch.
pub fn simple(m: &At, body: &mut Body, others: &dyn Others) -> Result<(), String> {
    let axis = m.n("deform_axis").clamp(0, 2) as usize;
    let how = m.n("mode");
    let by = num(
        m,
        others,
        "factor",
        if how < 3 { "angle" } else { "factor" },
    );
    let lock = m.n("axis");
    let part = share(m, "vgroup_name", m.n("flag") & 1 != 0, body);
    // It happens about the origin of another thing, if it names one.
    let about = m.go("origin").map_or(DMat4::IDENTITY, |o| others.seen(&o));
    let back = about.inverse();
    let along = match how {
        2 => [2, 2, 0][axis],
        _ => axis,
    };
    let far = body
        .mesh
        .positions
        .iter()
        .map(|p| back.transform_point3(at(*p))[along]);
    let (lo, hi) = far.fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x), h.max(x)));
    let own = m.v::<2>("limit");
    let limit = [0, 1].map(|i| others.value(m, "limits", i).unwrap_or(own[i]));
    let [from, to] = limit.map(|l| lo + (hi - lo) * l.clamp(0.0, 1.0));
    if to - from < 1e-9 || by == 0.0 {
        return Ok(());
    }
    // How far along from the middle of its own space, in lengths of the part that changes.
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let rate = by / (to - from);
    let change = |p: DVec3| {
        let mut p = back.transform_point3(p);
        let was = p;
        let x = p[along].clamp(from, to);
        let t = rate * x;
        match how {
            1 => {
                let (s, c) = t.sin_cos();
                (p[u], p[v]) = (p[u] * c - p[v] * s, p[u] * s + p[v] * c);
            }
            2 => {
                // Round a middle one radius away; what is past the limits goes straight on.
                let side = [1, 0, 1][axis];
                let (s, c) = t.sin_cos();
                let (r, rest) = (1.0 / rate - p[side], p[along] - x);
                p[along] = r * s + rest * c;
                p[side] = 1.0 / rate - r * c + rest * s;
            }
            3 => (p[u], p[v]) = (p[u] * (1.0 + t), p[v] * (1.0 + t)),
            _ => {
                let wide = 1.0 + rate * (x * x - 1.0);
                (p[u], p[v], p[along]) = (p[u] * wide, p[v] * wide, p[along] + t);
            }
        }
        // What is locked stays.
        for k in (0..3).filter(|k| how > 2 && lock & (1 << k) != 0 && *k != axis) {
            p[k] = was[k];
        }
        about.transform_point3(p)
    };
    moved(body, change, part.as_deref(), 1.0);
    Ok(())
}

/// Towards a ball, a cylinder or a box.
pub fn cast(m: &At, body: &mut Body, others: &dyn Others) -> Result<(), String> {
    let flag = m.n("flag");
    let keep = [flag & 2 == 0, flag & 4 == 0, flag & 8 == 0];
    let part = share(m, "defgrp_name", flag & 64 != 0, body);
    // About the place of another thing, and if it says so, the way that is turned and scaled.
    let on = m.go("object").map_or(DMat4::IDENTITY, |o| others.seen(&o));
    let middle = on.w_axis.truncate();
    let about = match flag & 16 != 0 {
        true => on,
        false => DMat4::from_translation(middle),
    };
    let back = about.inverse();
    let kind = m.n("type");
    let (reach, given) = (
        num(m, others, "radius", "radius"),
        num(m, others, "size", "size"),
    );
    let points: Vec<DVec3> = (body.mesh.positions.iter())
        .map(|p| at(*p) - middle)
        .collect();
    let told = if flag & 32 != 0 { reach } else { given };
    let size = match told > 0.0 {
        true => told,
        false => points.iter().map(|p| p.length()).sum::<f64>() / points.len().max(1) as f64,
    };
    let half = match told > 0.0 {
        true => DVec3::splat(size),
        false => points.iter().fold(DVec3::ZERO, |a, p| a.max(p.abs())),
    };
    let change = |q: DVec3| {
        let p = back.transform_point3(q);
        let flat = match kind {
            1 => DVec3::new(p.x, p.y, 0.0),
            _ => p,
        };
        let far = match kind {
            2 => p.abs().max_element(),
            _ => flat.length(),
        };
        if far > reach && reach > 0.0 || far < 1e-9 {
            return q;
        }
        let mut to = match kind {
            2 => {
                let d = half / p.abs();
                p * d.x.min(d.y).min(d.z)
            }
            _ => flat.normalize() * size + (p - flat),
        };
        for k in 0..3 {
            if keep[k] {
                to[k] = p[k];
            }
        }
        about.transform_point3(to)
    };
    moved(
        body,
        change,
        part.as_deref(),
        num(m, others, "fac", "factor"),
    );
    Ok(())
}

/// Out along the normal or an axis, as far as it is told. Pictures are not read.
pub fn displace(m: &At, body: &mut Body, others: &mut dyn Others) -> Result<(), String> {
    let tex = followed(m, body, others);
    let part = share(m, "defgrp_name", m.n("flag") & 1 != 0, body);
    let (far, mid) = (
        num(m, others, "strength", "strength"),
        num(m, others, "midlevel", "mid_level"),
    );
    let axis = m.n("direction");
    let n = normals_of(&body.mesh);
    // The world's axes, if it says so.
    let turned = match m.n("space") {
        1 => others.world().inverse(),
        _ => DMat4::IDENTITY,
    };
    let way = |i: usize| {
        let v = tex.as_ref().map_or((1.0, DVec3::ONE), |t| t.0[i]);
        match axis {
            0..=2 => turned.transform_vector3(DVec3::AXES[axis as usize]) * (v.0 - mid),
            3 | 5 => n[i] * (v.0 - mid),
            _ => turned.transform_vector3(v.1 - mid),
        }
    };
    for i in 0..body.mesh.positions.len() {
        let w = far * part.as_ref().map_or(1.0, |w| w[i]);
        body.mesh.positions[i] = (at(body.mesh.positions[i]) + way(i) * w).to_array();
    }
    said(tex.and_then(|t| t.1))
}

/// What a modifier's texture gives at each point, if it follows one.
fn followed(m: &At, body: &Body, others: &mut dyn Others) -> Option<(Vec<(f64, DVec3)>, Said)> {
    let t = m.go("texture")?;
    let t = Old::new(t, |i| others.pixels(i));
    let p = body.mesh.positions.iter().map(|p| at(*p));
    let to = match m.n("texmapping") {
        1 => others.world(),
        2 => m
            .go("map_object")
            .map_or(DMat4::IDENTITY, |o| others.seen(&o).inverse()),
        3 => {
            let mut uv = vec![None; body.mesh.positions.len()];
            for f in &body.mesh.faces {
                for (i, c) in f.indices.iter().zip(&f.uvs) {
                    let [u, v] = c.map(f64::from);
                    let to = DVec3::new(u * 2.0 - 1.0, 1.0 - v * 2.0, 0.0);
                    uv[*i as usize].get_or_insert(to);
                }
            }
            let v = uv.into_iter().map(|p| t.at(p.unwrap_or_default()));
            return Some((v.collect(), t.note()));
        }
        _ => DMat4::IDENTITY,
    };
    let v = p.map(|p| t.at(to.transform_point3(p))).collect();
    Some((v, t.note()))
}

type Said = Option<&'static str>;

fn said(note: Said) -> Result<(), String> {
    note.map_or(Ok(()), |n| Err(n.into()))
}

/// What four points in a row count for a spot `t` of the way from the second to the third.
fn four(kind: i64, t: f64) -> [f64; 4] {
    let (t2, t3) = (t * t, t * t * t);
    let round = |c: f64| {
        [
            c * (2.0 * t2 - t3 - t),
            (2.0 - c) * t3 + (c - 3.0) * t2 + 1.0,
            (c - 2.0) * t3 + (3.0 - 2.0 * c) * t2 + c * t,
            c * (t3 - t2),
        ]
    };
    match kind {
        0 => [0.0, 1.0 - t, t, 0.0],
        1 => round(0.71),
        3 => round(0.5),
        _ => [
            (1.0 - t).powi(3) / 6.0,
            (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0,
            (3.0 * (t2 + t - t3) + 1.0) / 6.0,
            t3 / 6.0,
        ],
    }
}

/// A cage of points: what is between them goes along with them.
pub fn lattice(m: &At, body: &mut Body, others: &dyn Others) -> Result<(), String> {
    let gone = || "it has no lattice".to_owned();
    let cage = m.go("object").ok_or_else(gone)?;
    let l = cage
        .go("data")
        .filter(|d| d.kind() == "Lattice")
        .ok_or_else(gone)?;
    let n = ["pntsu", "pntsv", "pntsw"].map(|k| l.n(k).clamp(1, 64) as usize);
    let first = at(["fu", "fv", "fw"].map(|k| l.f(k)));
    let step = at(["du", "dv", "dw"].map(|k| l.f(k)));
    let kind = ["typeu", "typev", "typew"].map(|k| l.n(k));
    let points = l.many("def", "BPoint", n[0] * n[1] * n[2]);
    if points.len() != n[0] * n[1] * n[2] {
        return Err(gone());
    }
    let off: Vec<DVec3> = (points.iter().enumerate())
        .map(|(i, p)| {
            let c = [i % n[0], i / n[0] % n[1], i / n[0] / n[1]].map(|c| c as f64);
            at(p.v::<3>("vec")) - (first + step * at(c))
        })
        .collect();
    let part = share(m, "name", m.n("flag") & 1 != 0, body);
    let about = others.seen(&cage);
    let back = about.inverse();
    let change = |p: DVec3| {
        let q = back.transform_point3(p);
        let rows: [[(usize, f64); 4]; 3] = std::array::from_fn(|k| {
            let x = match n[k] > 1 {
                true => (q[k] - first[k]) / step[k],
                false => 0.0,
            };
            let x = if x.is_finite() {
                x.clamp(-1e6, 1e6)
            } else {
                0.0
            };
            let w = four(kind[k], x - x.floor());
            std::array::from_fn(|i| {
                let j = x.floor() as i64 + i as i64 - 1;
                (j.clamp(0, n[k] as i64 - 1) as usize, w[i])
            })
        });
        let mut d = DVec3::ZERO;
        for (w, c) in rows[2] {
            for (v, b) in rows[1] {
                for (u, a) in rows[0] {
                    d += off[u + n[0] * (v + n[1] * w)] * (a * b * c);
                }
            }
        }
        p + about.transform_vector3(d)
    };
    moved(
        body,
        change,
        part.as_deref(),
        num(m, others, "strength", "strength"),
    );
    Ok(())
}

/// Along a curve.
pub fn curve(m: &At, body: &mut Body, others: &dyn Others) -> Result<(), String> {
    let gone = || "it has no curve to follow".to_owned();
    let rail = m.go("object").ok_or_else(gone)?;
    let data = rail
        .go("data")
        .filter(|d| d.kind() == "Curve")
        .ok_or_else(gone)?;
    let (mut points, ways, closed) = super::curve::path(&data).ok_or_else(gone)?;
    let mut ways: Vec<DQuat> = (ways.iter())
        .map(|w| {
            // Ahead, to the left, up.
            let (up, ahead) = (w.y_axis, w.z_axis);
            DQuat::from_mat3(&DMat3::from_cols(ahead, up.cross(ahead), up))
        })
        .collect();
    let mut thick = match data.n("flag") & 4096 != 0 {
        true => super::curve::thick(&data),
        false => Vec::new(),
    };
    thick.resize(points.len(), 1.0);
    if closed {
        thick.push(thick[0]);
        points.push(points[0]);
        ways.push(ways[0]);
    }
    let mut far = vec![0.0];
    for w in points.windows(2) {
        far.push(far[far.len() - 1] + w[0].distance(w[1]));
    }
    let long = far[far.len() - 1];
    if long <= 0.0 {
        return Err(gone());
    }
    let part = share(m, "name", m.n("flag") & 1 != 0, body);
    let about = others.seen(&rail);
    let back = about.inverse();
    let axis = m.n("defaxis").clamp(1, 6) as usize - 1;
    // Along the curve, to its left, up.
    let turned = |p: DVec3| match axis {
        0 => p,
        1 => DVec3::new(p.y, p.z, p.x),
        2 => DVec3::new(p.z, p.x, p.y),
        3 => DVec3::new(-p.x, -p.z, -p.y),
        4 => DVec3::new(-p.y, -p.x, -p.z),
        _ => DVec3::new(-p.z, -p.y, -p.x),
    };
    let all = body
        .mesh
        .positions
        .iter()
        .map(|p| turned(back.transform_point3(at(*p))).x);
    let (lo, hi) = all.fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x), h.max(x)));
    let flag = data.n("flag");
    let (bounds, stretch) = (flag & 64 == 0, flag & 128 != 0);
    let change = |p: DVec3| {
        let q = turned(back.transform_point3(p));
        let x = match (stretch, bounds) {
            (true, true) => (q.x - lo) / (hi - lo).max(1e-12) * long,
            (true, false) => q.x * long,
            (false, true) => q.x - lo,
            (false, false) => q.x,
        };
        let s = if closed {
            x.rem_euclid(long)
        } else {
            x.clamp(0.0, long)
        };
        let i = far.partition_point(|f| *f <= s).clamp(1, far.len() - 1);
        let t = (s - far[i - 1]) / (far[i] - far[i - 1]).max(1e-12);
        let way = ways[i - 1].slerp(ways[i], t);
        let spot = points[i - 1].lerp(points[i], t);
        let wide = thick[i - 1] + (thick[i] - thick[i - 1]) * t;
        // Straight on past its ends.
        let rest = if closed { 0.0 } else { x - s };
        let ahead = (points[i] - points[i - 1]).normalize_or_zero() * rest;
        about.transform_point3(spot + ahead + way * DVec3::new(0.0, q.y * wide, q.z * wide))
    };
    moved(body, change, part.as_deref(), 1.0);
    Ok(())
}

/// Points that hang on another thing and go where it goes.
pub fn hook(m: &At, body: &mut Body, others: &dyn Others) -> Result<(), String> {
    let on = m.go("object").ok_or("it hangs on nothing")?;
    let bone = m.s("subtarget");
    let now = match bone.is_empty() {
        true => others.seen(&on),
        false => others.bone(&on, &bone).ok_or("its bone is not there")?,
    };
    let rest = DMat4::from_cols_array(&m.v::<16>("parentinv"));
    let to = now * rest;
    let n = body.mesh.positions.len();
    let mut part = share(m, "name", m.n("flag") & 2 != 0, body);
    if part.is_none() {
        let mut list = vec![0.0; n];
        for i in m.numbers("indexar", "int") {
            if let Some(w) = list.get_mut(i as usize) {
                *w = 1.0;
            }
        }
        part = Some(list);
    }
    let (middle, reach, kind) = (
        at(m.v::<3>("cent")),
        num(m, others, "falloff", "falloff_radius"),
        m.n("falloff_type"),
    );
    if kind != 0 && reach > 0.0 {
        for (w, p) in part.iter_mut().flatten().zip(&body.mesh.positions) {
            *w *= fade(kind, 1.0 - at(*p).distance(middle) / reach);
        }
    }
    moved(
        body,
        |p| to.transform_point3(p),
        part.as_deref(),
        num(m, others, "force", "strength"),
    );
    Ok(())
}

/// How much is left: `x` is 1 in the middle and 0 at the rim.
fn fade(kind: i64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    match kind {
        2 => x * x,
        3 => x * x * (3.0 - 2.0 * x),
        4 => x.sqrt(),
        6 => 1.0,
        7 => (2.0 * x - x * x).max(0.0).sqrt(),
        8 => x * (2.0 - x),
        _ => x,
    }
}

/// Onto the surface of another thing.
pub fn shrink(m: &At, body: &mut Body, others: &mut dyn Others) -> Result<(), String> {
    let on = m.go("target").ok_or("it has nothing to lie on")?;
    let place = others.seen(&on);
    let mut skin: Mesh = others.body(&on).ok_or("what it lies on has no mesh")?.mesh;
    // What projects does so in its own space, the others measure in that of the target.
    let (kind, back) = (m.n("shrinkType"), place.inverse());
    if kind == 1 {
        for p in &mut skin.positions {
            *p = place.transform_point3(at(*p)).to_array();
        }
    }
    if skin.faces.is_empty() {
        return Err("what it lies on has no faces".into());
    }
    let (off, opts) = (num(m, others, "keepDist", "offset"), m.n("shrinkOpts"));
    let part = share(m, "vgroup_name", opts & 32 != 0, body);
    let mode = m.n("shrinkMode");
    let n = body.mesh.positions.len();
    let normals = normals_of(&body.mesh);
    let soft = normals_of(&skin);
    let near = modify::Skin::new(&skin);
    let tree = (kind == 1).then(|| {
        let flat = modify::triangulated(&skin);
        let c = |i: u32| at(flat.positions[i as usize]).as_vec3();
        let tris = flat
            .faces
            .iter()
            .map(|f| Tri::new(c(f.indices[0]), c(f.indices[1]), c(f.indices[2])));
        Bvh::new(&tris.collect::<Vec<_>>())
    });
    let mut new = Vec::with_capacity(n);
    for (i, p) in body.mesh.positions.iter().enumerate() {
        let p = at(*p);
        let to = match (kind, &tree) {
            (1, Some(tree)) => {
                let axes = m.n("projAxis");
                let pick = |k: usize| if axes & (1 << k) != 0 { 1.0 } else { 0.0 };
                let way = match axes & 7 {
                    0 => normals[i],
                    _ => DVec3::new(pick(0), pick(1), pick(2)).normalize(),
                };
                let limit = match m.f("projLimit") {
                    l if l > 0.0 => l,
                    _ => 1e9,
                };
                let ray = |way: DVec3| {
                    let hit =
                        tree.trace(p.as_vec3(), way.as_vec3(), limit as f32, false, |_| true)?;
                    Some((f64::from(hit.t), way))
                };
                let ahead = ray(way).filter(|_| opts & 1 != 0);
                let behind = ray(-way).filter(|_| opts & 2 != 0);
                let hits = ahead.into_iter().chain(behind);
                let best = hits.min_by(|a, b| a.0.total_cmp(&b.0));
                best.map(|(t, way)| p + way * (t - off))
            }
            (2, _) => {
                let p = back.transform_point3(p);
                let all = skin.positions.iter().map(|q| at(*q));
                let best =
                    all.min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)));
                best.map(|q| place.transform_point3(q + (p - q).normalize_or_zero() * off))
            }
            _ => {
                let p = back.transform_point3(p);
                let spot = near.nearest(p, f64::INFINITY);
                spot.map(|(q, face)| {
                    let smooth = near.mix(p, DVec3::ZERO).map_or(face, |(of, w)| {
                        let n: DVec3 = (0..3).map(|k| soft[of[k] as usize] * w[k]).sum();
                        n.normalize_or(face)
                    });
                    let out = (p - q).dot(smooth) >= 0.0;
                    let d = (p - q).length();
                    let (side, far) = match out {
                        true => ((p - q).normalize_or(smooth), d),
                        false => ((q - p).normalize_or(smooth), -d),
                    };
                    let to = match mode {
                        1 if far <= -off => p,
                        1 => q - side * off,
                        2 if far >= off => p,
                        2 | 3 => q + side * off,
                        4 => q + smooth * off,
                        _ if out => q + side * off,
                        _ => q - side * off,
                    };
                    place.transform_point3(to)
                })
            }
        };
        let w = part.as_ref().map_or(1.0, |w| w[i]);
        new.push((p + (to.unwrap_or(p) - p) * w).to_array());
    }
    body.mesh.positions = new;
    match kind {
        3 => Err("the way it looks for the surface is not known here; each point went to the nearest spot, which is close to it".into()),
        _ => Ok(()),
    }
}

/// Keeps or drops what belongs to a vertex group.
pub fn mask(m: &At, body: &mut Body) -> Result<Mesh, String> {
    if m.n("mode") != 0 {
        return Err("hiding by selected bones is not known here".into());
    }
    let flag = m.n("flag");
    let Some(part) = share(m, "vgroup", false, body) else {
        return Ok(body.mesh.clone());
    };
    let (edge, turned) = (m.f("threshold"), flag & 1 != 0);
    let there = |i: &u32| (part[*i as usize] > edge) != turned;
    let gone = body.mesh.faces.iter().enumerate();
    let gone = gone.filter(|(_, f)| !f.indices.iter().all(there));
    Ok(modify::without(&body.mesh, &gone.map(|f| f.0).collect()))
}

/// Ripples that run out from a place as time goes on.
pub fn wave(m: &At, body: &mut Body, others: &mut dyn Others) -> Result<(), String> {
    let tex = followed(m, body, others);
    let flag = m.n("flag");
    let on = |bit: i64| flag & (1 << bit) != 0;
    let of = |own: &str, name: &str| num(m, others, own, name);
    let part = share(m, "defgrp_name", on(8), body);
    let begin = m
        .go("objectcenter")
        .map_or(DVec3::ZERO, |o| others.seen(&o).w_axis.truncate());
    let (x, y) = match m.go("objectcenter").is_some() {
        true => (begin.x, begin.y),
        false => (
            of("startx", "start_position_x"),
            of("starty", "start_position_y"),
        ),
    };
    let (wide, narrow) = (of("width", "width"), of("narrow", "narrowness"));
    let (life, damp) = (of("lifetime", "lifetime"), of("damp", "damping_time"));
    let reach = of("falloff", "falloff_radius");
    let time = others.frame() - of("timeoffs", "time_offset");
    let mut high = of("height", "height");
    if life != 0.0 && time > life {
        high *= match time - life {
            over if over < damp => 1.0 - (over / damp).sqrt(),
            _ => 0.0,
        };
    }
    let (way, least) = (
        time * of("speed", "speed"),
        (-(wide * narrow).powi(2)).exp(),
    );
    let n = normals_of(&body.mesh);
    for (i, p) in body.mesh.positions.iter_mut().enumerate() {
        let (dx, dy) = (p[0] - x, p[1] - y);
        let far = match (on(1), on(2)) {
            (true, true) => dx.hypot(dy),
            (true, false) => dx,
            (false, true) => dy,
            _ => continue,
        };
        let mut a = far - way;
        if on(3) {
            // They come again and again, but only where the first has been.
            a = (a - wide) % (2.0 * wide) + wide;
        }
        if !(a > -wide && a < wide) {
            continue;
        }
        let mut up = high * ((-(a * narrow).powi(2)).exp() - least);
        up *= part.as_ref().map_or(1.0, |w| w[i]);
        up *= tex.as_ref().map_or(1.0, |t| t.0[i].0);
        if reach > 0.0 {
            up *= (1.0 - dx.hypot(dy) / reach).max(0.0);
        }
        match on(4) {
            true => {
                for k in (0..3).filter(|k| on(5 + *k as i64)) {
                    p[k] += n[i][k] * up;
                }
            }
            false => p[2] += up,
        }
    }
    said(tex.and_then(|t| t.1))
}

/// Whether what a thing's modifiers do to its points may be another at another time.
pub fn alive(object: &At, others: &dyn Others) -> bool {
    object.list("modifiers").iter().any(|m| {
        let on = m.sub("modifier").is_some_and(|h| h.n("mode") & 2 != 0);
        let by = match m.kind() {
            "WaveModifierData" => return on,
            "SimpleDeformModifierData" => "origin",
            "CastModifierData"
            | "LatticeModifierData"
            | "CurveModifierData"
            | "HookModifierData" => "object",
            "ShrinkwrapModifierData" => "target",
            "DisplaceModifierData" => "",
            "NodesModifierData" => {
                return on
                    && (nodes::goes_on(m)
                        || others.changes(m)
                        || nodes::things(m).iter().any(|o| others.moves(o)))
            }
            _ => return false,
        };
        on && (others.changes(m) || !by.is_empty() && m.go(by).is_some_and(|o| others.moves(&o)))
    })
}
