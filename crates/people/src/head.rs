//! Skin with its colours, eyes, mouth, lashes and brows.

use crate::hair::{hairline, lock};
use crate::sheet::Sheet;
use crate::teeth;
use crate::{blend, paint, step, Beard, Body, Color, HairStyle, Look, Part};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::noise::noise;
use engine3d_geometry::{Face, Mesh};
use glam::DVec3;
use std::f64::consts::{PI, TAU};

/// The colour of each point of the skin.
fn colors(body: &Body, look: &Look, from: &[u32], points: &[DVec3]) -> Vec<[f32; 3]> {
    let d = body.data;
    let size = body.size;
    let skin = look.skin;
    let light = skin.iter().sum::<f64>() / 3.0;
    let red = |c: Color, t: f64| blend(c, [c[0] * 0.95, c[1] * 0.55, c[2] * 0.5], t);
    // Dark lips on dark skin, pink on light.
    let lip = blend(
        [skin[0] * 0.7, skin[1] * 0.45, skin[2] * 0.5],
        [0.42, 0.13, 0.12],
        light,
    );
    let (eye_l, eye_r) = (body.at("eye_l"), body.at("eye_r"));
    let far = (eye_l.x - eye_r.x).max(1e-6);
    let mouth: Vec<usize> = (0..from.len())
        .filter(|i| d.mask("lips", from[*i] as usize) > 0.5)
        .collect();
    let mid: DVec3 = mouth.iter().map(|i| points[*i]).sum::<DVec3>() / mouth.len().max(1) as f64;
    let near = |p: DVec3, q: DVec3, r: f64| (1.0 - p.distance(q) / r).clamp(0.0, 1.0);
    let head = |i: usize| {
        let bones = &d.bones;
        d.weights[i]
            .iter()
            .any(|w| bones[usize::from(w.0)] == "head" && w.1 > 0.5)
    };
    let limbs = body.limbs();
    let one = |k: usize| {
        let (i, p) = (from[k] as usize, points[k]);
        let grain = noise(p / size * 90.0, 7, None) * 0.05 + noise(p / size * 25.0, 8, None) * 0.06;
        let mut c = skin.map(|v| v * (1.0 + grain));
        if head(i) {
            let cheek = DVec3::new(
                1.2 * far * p.x.signum() * 0.62,
                mid.y.midpoint(eye_l.y),
                mid.z,
            );
            c = red(c, 0.30 * near(p, cheek, 0.6 * far));
            c = red(c, 0.25 * d.mask("ears", i));
            let nose = DVec3::new(0.0, mid.y + 0.45 * (eye_l.y - mid.y), mid.z + 0.02 * size);
            c = red(c, 0.25 * near(p, nose, 0.4 * far));
            c = blend(c, c.map(|v| v * 0.72), 0.6 * d.mask("eyelids", i));
            let over = hairline(body, p);
            if look.hair != HairStyle::Bald {
                let most = if look.hair == HairStyle::Buzz {
                    0.8
                } else {
                    1.0
                };
                c = blend(
                    c,
                    look.hair_color.map(|v| v * 0.6),
                    most * step(-0.004, 0.006, over),
                );
            }
            let chin = beard(body, p, mid, far, d.mask("lips", i), d.mask("ears", i));
            let dark = match look.beard {
                Beard::None => 0.0,
                Beard::Stubble => 0.35,
                Beard::Full => 0.8,
            };
            c = blend(c, look.hair_color.map(|v| v * 0.7), dark * chin);
            c = blend(c, lip, step(0.25, 0.8, d.mask("lips", i)));
            c = blend(
                c,
                [0.16, 0.025, 0.02],
                step(0.4, 0.7, d.mask("inside-mouth", i)),
            );
        } else if limbs(&d.weights[i]).0 > 0.9 {
            let nail = blend(skin, [0.8, 0.5, 0.45], 0.45);
            c = blend(c, nail, step(0.3, 0.7, d.mask("fingernails", i)));
        }
        paint(c)
    };
    (0..from.len()).map(one).collect()
}

/// How much of a beard grows at a place of the face.
pub(crate) fn beard(body: &Body, p: DVec3, mouth: DVec3, far: f64, lips: f64, ears: f64) -> f64 {
    let eye = body.at("eye_l");
    let face = eye.y - mouth.y;
    let up = (p.y - mouth.y) / face;
    let side = p.x.abs() / far;
    // From the ears down along the jaw, over the lip and round the chin.
    let edge = if side < 0.42 {
        0.33
    } else {
        0.05 + 0.75 * step(0.75, 1.2, side)
    };
    let top = step(edge + 0.08, edge - 0.08, up);
    let low = step(-1.75, -1.35, up);
    let front = step(-0.095, -0.075, (p.z - mouth.z) / body.size);
    top * low * front * (1.0 - step(0.1, 0.4, lips)) * (1.0 - step(0.1, 0.4, ears))
}

/// The middle of the lips.
pub(crate) fn mouth(body: &Body) -> DVec3 {
    let d = body.data;
    let of = d.group("body").flat_map(|k| d.faces[k]).map(|i| i as usize);
    let of: Vec<usize> = of.filter(|i| d.mask("lips", *i) > 0.5).collect();
    of.iter().map(|i| body.points[*i]).sum::<DVec3>() / of.len().max(1) as f64
}

/// Makes room: the inside of the cheeks would come through them when the mouth opens wide, and
/// the upper teeth lie too deep to show.
pub(crate) fn fit_mouth(body: &mut Body) {
    let d = body.data;
    let size = body.size;
    let mid = mouth(body);
    let of = |g: &str| -> Vec<usize> {
        let mut all: Vec<usize> = d
            .group(g)
            .flat_map(|k| d.faces[k])
            .map(|i| i as usize)
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    for i in of("body") {
        let p = &mut body.points[i];
        let deep = step(0.004, 0.016, (mid.z - p.z) / size);
        let inside = step(0.5, 0.9, d.mask("inside-mouth", i));
        p.x *= 1.0 - 0.30 * deep * inside;
        // The roof goes up, clear of the teeth.
        let above = step(-0.002, 0.004, (p.y - mid.y) / size);
        let behind = step(0.002, 0.007, (mid.z - p.z) / size);
        p.y += 0.006 * size * above * behind * inside;
        p.z -= 0.009 * size * above * step(0.0, 0.004, (mid.z - p.z) / size) * inside;
    }
    for (row, down) in [("upper_teeth", 0.0105), ("lower_teeth", 0.002)] {
        for i in of(row) {
            let p = &mut body.points[i];
            p.x *= 0.92;
            p.y -= down * size;
            p.z += 0.002 * size;
        }
    }
}

fn part(name: &'static str, mesh: (Mesh, Vec<crate::Weights>), roughness: f64) -> Part {
    Part {
        name,
        mesh: mesh.0,
        weights: mesh.1,
        shapes: Vec::new(),
        color: [1.0; 3],
        roughness,
        double_sided: false,
    }
}

/// An eyeball, looking ahead, coloured ring by ring.
fn eye(center: DVec3, r: f64, iris: Color, bone: u8, out: &mut Sheet) {
    const AROUND: usize = 28;
    // Up to an angle from the front, degrees.
    let rings: [f64; 13] = [
        0.0, 4.0, 9.5, 13.0, 17.0, 21.0, 24.5, 27.0, 40.0, 55.0, 72.0, 90.0, 112.0,
    ];
    let first = out.points.len() as u32;
    for (k, a) in rings.iter().enumerate() {
        let (s, c) = a.to_radians().sin_cos();
        for i in 0..AROUND {
            let t = i as f64 / AROUND as f64 * TAU;
            // The iris is flatter and lies a little deeper than a ball would have it.
            let deep = if k < 6 { 0.985 } else { 1.0 };
            let p = DVec3::new(s * t.cos(), s * t.sin(), c * deep) * r;
            out.points.push(center + p);
            out.weights.push(vec![(bone, 1.0)]);
        }
    }
    for k in 0..rings.len() - 1 {
        for i in 0..AROUND {
            let j = (i + 1) % AROUND;
            let id = |k: usize, i: usize| first + (k * AROUND + i) as u32;
            let mut f = vec![id(k, i), id(k + 1, i), id(k + 1, j), id(k, j)];
            if k == 0 {
                f.remove(3);
            }
            let up = (i as f64 / AROUND as f64 * TAU).sin();
            let ray =
                0.75 + 0.5 * noise(DVec3::new(i as f64 * 1.7, center.x * 50.0, 0.0), 3, None).abs();
            let c = match k {
                0 | 1 => [0.004; 3],
                2..=4 => iris.map(|v| v * ray * (1.15 - 0.3 * up) * (0.8 + 0.12 * k as f64)),
                5 => iris.map(|v| v * 0.55),
                6 => iris.map(|v| v * 0.25 + 0.03),
                _ => [0.72, 0.68, 0.65].map(|v| v * (0.95 - 0.12 * up - 0.02 * (k as f64 - 7.0))),
            };
            out.uvs.push(vec![[0.0; 2]; f.len()]);
            out.faces.push(f);
            out.paint.push(paint(c));
        }
    }
}

pub(crate) fn parts(body: &Body, look: &Look, out: &mut Vec<Part>) {
    let d = body.data;
    // Skin, where no cloth covers it.
    let limbs = body.limbs();
    let (sleeve, leg) = (look.top.sleeve(), look.bottom.leg());
    let shoe = look
        .shoes
        .height()
        .map(|h| body.at("foot_l").y + h * body.size);
    let seen = |i: u32| {
        let (p, w) = (body.points[i as usize], &d.weights[i as usize]);
        let (arm, legs) = limbs(w);
        if arm > 0.5 {
            return body.along_arm(p) > sleeve - 0.08;
        }
        if legs > 0.5 {
            return body.along_leg(p) > leg - 0.1
                && shoe.is_none_or(|s| p.y > s - 0.02 * body.size);
        }
        p.y > body.at("upper_chest").y
    };
    // Cloth always lies between the face with its shapes and the bare arms and legs.
    let limb = |k: usize| {
        let (arm, leg) = limbs(&d.weights[d.faces[k][0] as usize]);
        arm > 0.5 || leg > 0.5
    };
    let bare = |k: usize| d.faces[k].iter().any(|i| seen(*i));
    let face = body.sheet("body", |k| bare(k) && !limb(k));
    let rest = body.sheet("body", |k| bare(k) && limb(k));
    for (name, (skin, from)) in [("face", &face), ("skin", &rest)] {
        if skin.faces.is_empty() {
            continue;
        }
        let faces = skin.faces.iter().zip(&skin.uvs).map(|(f, uv)| Face {
            indices: f.clone(),
            uvs: uv.clone(),
            tag: Some("skin".to_owned()),
        });
        let mesh = Mesh {
            positions: skin.points.iter().map(|p| p.to_array()).collect(),
            faces: faces.collect(),
            colors: colors(body, look, from, &skin.points),
            smooth_deg: None,
        };
        let mut p = part(name, (mesh, skin.weights.clone()), 0.5);
        if name == "face" {
            p.shapes = body.shapes(from);
        }
        out.push(p);
    }

    let mut eyes = Sheet::default();
    let head = d.bones.iter().position(|b| b == "head").unwrap_or(0) as u8;
    for (group, name) in [("eye_l", "eye_l"), ("eye_r", "eye_r")] {
        let c = body.at(name);
        let all = d.group(group).flat_map(|k| d.faces[k]);
        let r = all
            .map(|i| body.points[i as usize].distance(c))
            .fold(0.0, f64::max);
        eye(c, r, look.eyes, head, &mut eyes);
    }
    out.push(part("eyes", eyes.mesh("eye"), 0.12));

    // Teeth and tongue; that lies on the floor of the mouth and goes with the lower teeth.
    let mut inner = Sheet::default();
    let mut shapes = body.shapes(&[]);
    for row in ["upper_teeth", "lower_teeth", "tongue"] {
        let (mut s, from) = body.sheet(row, |_| true);
        let own = body.shapes(&from);
        if row == "tongue" {
            s.paint.fill([0.36, 0.09, 0.085]);
            for p in &mut s.points {
                *p += DVec3::new(0.0, -0.014, -0.008) * body.size;
            }
        }
        for ((_, all), (_, own)) in shapes.iter_mut().zip(own) {
            if row == "tongue" {
                let low = &all[all.len() / 2..];
                let mean = [0, 1, 2]
                    .map(|a| low.iter().map(|d| d[a]).sum::<f32>() / low.len().max(1) as f32);
                all.extend(own.iter().map(|_| mean));
            } else {
                all.extend(own);
            }
        }
        if row != "tongue" {
            // The teeth go with the part of the jaw they stand in.
            let (teeth, holds) = teeth::row(body, &mut s, row == "upper_teeth");
            for (_, all) in &mut shapes {
                let start = all.len() - s.points.len();
                let of = |hold: &teeth::Hold| {
                    let each = hold
                        .iter()
                        .map(|(i, w)| (all[start + *i as usize], *w as f32));
                    each.fold([0.0; 3], |sum, (d, w)| [0, 1, 2].map(|k| sum[k] + d[k] * w))
                };
                let more: Vec<[f32; 3]> = holds.iter().map(of).collect();
                all.extend(more);
            }
            s.join(teeth);
        }
        inner.join(s);
    }
    let mut teeth = part("mouth", keep(&inner, "mouth"), 0.75);
    teeth.shapes = shapes;
    teeth.double_sided = true;
    out.push(teeth);

    brows(body, look, &face.0, out);
}

/// As a mesh with the points in the order they have.
fn keep(s: &Sheet, tag: &str) -> (Mesh, Vec<crate::Weights>) {
    let mut colors = vec![[1.0; 3]; s.points.len()];
    let faces = s.faces.iter().enumerate().map(|(k, f)| {
        f.iter().for_each(|i| colors[*i as usize] = s.paint[k]);
        Face {
            indices: f.clone(),
            uvs: s.uvs[k].clone(),
            tag: Some(tag.to_owned()),
        }
    });
    let faces = faces.collect();
    let positions = s.points.iter().map(|p| p.to_array()).collect();
    (
        Mesh {
            positions,
            faces,
            colors,
            smooth_deg: None,
        },
        s.weights.clone(),
    )
}

/// Brows, hair by hair, and lashes.
fn brows(body: &Body, look: &Look, skin: &Sheet, out: &mut Vec<Part>) {
    let d = body.data;
    let size = body.size;
    let mut tris = Vec::new();
    for f in &skin.faces {
        let p = |k: usize| skin.points[f[k] as usize].as_vec3();
        for k in 1..f.len() - 1 {
            tris.push(Tri {
                v0: p(0),
                e1: p(k) - p(0),
                e2: p(k + 1) - p(0),
            });
        }
    }
    let bvh = Bvh::new(&tris);
    let mut s = Sheet::default();
    let dark = blend(look.hair_color, [0.02, 0.013, 0.01], 0.35);
    let color = if look.age > 70.0 {
        look.hair_color
    } else {
        dark
    };
    let head = d.bones.iter().position(|b| b == "head").unwrap_or(0) as u8;
    let thick = (0.75 + 0.5 * look.sex) * (0.6 + 0.4 * step(8.0, 18.0, look.age));
    for side in [1.0, -1.0] {
        let e = body.at(if side > 0.0 { "eye_l" } else { "eye_r" });
        let on_face = |x: f64, y: f64| {
            let from = DVec3::new(e.x + x * side * size, e.y + y * size, e.z + 0.1 * size);
            let hit = bvh.trace(from.as_vec3(), glam::Vec3::NEG_Z, 0.3, false, |_| true);
            hit.map(|h| from - DVec3::Z * f64::from(h.t))
        };
        const HAIRS: usize = 110;
        for k in 0..HAIRS {
            let rnd =
                |n: i64| engine3d_geometry::noise::random([k as i64, n, side as i64], look.seed);
            let t = (k as f64 + rnd(1)) / HAIRS as f64;
            // From near the nose, up to the arch, and down to the temple.
            let x = -0.0145 + 0.040 * t;
            let arch = 0.0165 + 0.0055 * (PI * (0.15 + 0.72 * t)).sin();
            let wide = 0.0042 * thick * (1.0 - 0.75 * t) * step(-0.05, 0.12, t);
            let y = arch + wide * (rnd(2) - 0.5) * 1.6;
            let long = 0.0075 * (1.0 - 0.35 * t);
            let turn = (62.0 - 75.0 * t + 14.0 * (rnd(3) - 0.5)).to_radians();
            let path: Vec<DVec3> = (0..3)
                .filter_map(|i| {
                    let l = long * i as f64 / 2.0;
                    on_face(x + l * turn.cos(), y + l * turn.sin() * 0.6)
                        .map(|p| p + DVec3::Z * (0.0004 + 0.0004 * i as f64) * size)
                })
                .collect();
            if path.len() == 3 {
                let c = paint(color.map(|v| v * (0.8 + 0.4 * rnd(4))));
                let w = [0.00055, 0.0005, 0.0001].map(|w| w * size * thick);
                lock(&mut s, &path, &w, |_| DVec3::Z, c, |_| vec![(head, 1.0)]);
            }
        }
    }
    let mut shapes = body.shapes(&[]);
    // The brows follow the skin under them.
    let (whole, from) = body.sheet("body", |_| true);
    let eye = body.at("eye_l");
    let near: Vec<usize> = (0..whole.points.len())
        .filter(|i| {
            whole.points[*i].y > eye.y - 0.02 * size && whole.points[*i].z > eye.z - 0.03 * size
        })
        .collect();
    let mut under = Vec::with_capacity(s.points.len());
    for p in &s.points {
        let mut at: Vec<(f64, usize)> = near
            .iter()
            .map(|i| (whole.points[*i].distance_squared(*p), *i))
            .collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        at.truncate(4);
        let sum: f64 = at.iter().map(|a| 1.0 / (a.0 + 1e-7)).sum();
        under.push(
            at.iter()
                .map(|a| (from[a.1], 1.0 / (a.0 + 1e-7) / sum))
                .collect::<Vec<_>>(),
        );
    }
    // The upper ones; the lower ones hardly show.
    let (lashes, lash_from) = body.sheet("lashes", |k| {
        let f = d.faces[k].map(|i| body.points[i as usize]);
        let mid = (f[0] + f[1] + f[2] + f[3]) / 4.0;
        mid.y > eye.y + 0.0015 * size
    });
    for (name, by) in &mut shapes {
        let of = d.shape(&format!("face-{name}"));
        for u in &under {
            by.push([0, 1, 2].map(|k| {
                u.iter()
                    .map(|(i, w)| f64::from(of[*i as usize][k]) * w * size)
                    .sum::<f64>() as f32
            }));
        }
        by.extend(
            lash_from
                .iter()
                .map(|i| of[*i as usize].map(|v| v * size as f32)),
        );
    }
    let mut lashes = lashes;
    lashes.paint.fill(paint(color.map(|v| v * 0.4)));
    s.join(lashes);
    let mut p = part("brows", keep(&s, "hair"), 0.6);
    p.shapes = shapes;
    p.double_sided = true;
    out.push(p);
}
