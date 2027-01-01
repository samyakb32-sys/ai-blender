//! What makes a room lived in and a yard used: curtains, blankets, baskets, toys, coats, boots,
//! a fire, and crates, barrels and chests.

use std::f64::consts::{PI, TAU};

use crate::household::{dims, screen, sheet};
use crate::kit::*;
use crate::{Look, Notes};
use engine3d_geometry::noise::Pattern;
use engine3d_geometry::{sweep, Face, Mesh};
use glam::{DMat4, DVec3};

const OAK: [f64; 3] = [0.40, 0.23, 0.10];
const PINE: [f64; 3] = [0.52, 0.34, 0.16];
const IRON: [f64; 3] = [0.09, 0.09, 0.095];
const LINEN: [f64; 3] = [0.62, 0.55, 0.43];
const HERE: DMat4 = DMat4::IDENTITY;

/// Cloth or a bent board: `f(u, v)`, each 0 to 1, is its middle; its front is where `u` turned
/// into `v` points. `round`: `u` 1 is `u` 0 again.
fn slab(n: [usize; 2], thick: f64, round: bool, f: impl Fn(f64, f64) -> DVec3) -> Mesh {
    let [nu, nv] = n;
    let across = if round { nu } else { nu + 1 };
    let part = |i: usize, n: usize| i as f64 / n as f64;
    let e = 1e-4;
    let mut m = Mesh::default();
    for side in [0.5, -0.5] {
        for j in 0..=nv {
            for i in 0..across {
                let (u, v) = (part(i, nu), part(j, nv));
                let (a, b) = if round {
                    (u - e, u + e)
                } else {
                    ((u - e).max(0.0), (u + e).min(1.0))
                };
                let du = f(b, v) - f(a, v);
                let dv = f(u, (v + e).min(1.0)) - f(u, (v - e).max(0.0));
                let out = du.cross(dv).normalize_or_zero();
                m.positions.push((f(u, v) + out * thick * side).to_array());
            }
        }
    }
    let at = |side: usize, i: usize, j: usize| {
        (side * across * (nv + 1) + j * across + i % across) as u32
    };
    let mut face = |indices: [u32; 4]| {
        m.faces.push(Face {
            indices: indices.to_vec(),
            uvs: Vec::new(),
            tag: None,
        });
    };
    for j in 0..nv {
        for i in 0..nu {
            let q = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            face(q.map(|(i, j)| at(0, i, j)));
            let mut back = q.map(|(i, j)| at(1, i, j));
            back.reverse();
            face(back);
        }
    }
    for i in 0..nu {
        face([at(1, i, 0), at(1, i + 1, 0), at(0, i + 1, 0), at(0, i, 0)]);
        face([
            at(0, i, nv),
            at(0, i + 1, nv),
            at(1, i + 1, nv),
            at(1, i, nv),
        ]);
    }
    if !round {
        for j in 0..nv {
            face([at(0, 0, j), at(0, 0, j + 1), at(1, 0, j + 1), at(1, 0, j)]);
            face([
                at(1, nu, j),
                at(1, nu, j + 1),
                at(0, nu, j + 1),
                at(0, nu, j),
            ]);
        }
    }
    m
}

/// A tube whose thickness changes along the way.
fn limb(path: &[[f64; 3]], radii: &[f64], sides: u32) -> Mesh {
    sweep::tube(path, radii, true, 6, sides, false)
        .map(|t| t.mesh)
        .unwrap_or_default()
}

fn egg(at: [f64; 3], r: [f64; 3], deg: [f64; 3]) -> (Mesh, DMat4) {
    let place = put(at, deg) * DMat4::from_scale(DVec3::from_array(r));
    (Mesh::uv_sphere(1.0, 32, 18), place)
}

/// Cloth with a visible weave.
fn woven(name: &'static str, c: [f64; 3], metres: f64, bump: f64) -> Paint {
    Paint {
        picture: Some(Picture {
            kind: Pattern::Cells,
            colors: vec![shade(c, 1.12), shade(c, 0.78)],
            repeat: 12,
            metres: [metres; 2],
            bump,
            grain: false,
        }),
        ..Paint::cloth(name, c)
    }
}

/// Two halves on a rod, drawn aside. They end a little above y = 0.
pub fn curtains(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [2.0, 2.3, 0.14]);
    let c = o.color.unwrap_or(LINEN);
    let cloth = k.paint(Paint::cloth("cloth", c));
    let metal = k.paint(Paint::metal("rod", o.second.unwrap_or(IRON), 0.4));
    let r = (d * 0.09).min(0.014);
    let y = h - r * 2.4;
    let bar = rod(
        [-w / 2.0 + r * 2.0, y, 0.0],
        [w / 2.0 - r * 2.0, y, 0.0],
        r,
        20,
    );
    k.add(0, metal, bar, HERE);
    let wide = w * 0.24;
    let folds = (wide / 0.15).round().clamp(2.0, 24.0);
    let low = (h * 0.006).min(0.015);
    let high = y - r * 2.6;
    for (side, name) in [(-1.0, "left"), (1.0, "right")] {
        let (ball, place) = egg([side * (w / 2.0 - r * 2.0), y, 0.0], [r * 2.0; 3], [0.0; 3]);
        k.add(0, metal, ball, place);
        k.add(
            0,
            metal,
            rod(
                [side * w * 0.47, y, 0.0],
                [side * w * 0.47, y, -d / 2.0],
                r * 0.7,
                12,
            ),
            HERE,
        );
        // It turns about its outer end, so stretching it draws it shut.
        let edge = side * w * 0.46;
        let g = k.group(name, 0, [edge, 0.0, 0.0]);
        let seed = if side < 0.0 { 3 } else { 7 };
        let drift: Vec<f64> = (0..5).map(|i| k.chance(i, seed) - 0.5).collect();
        let hang = |u: f64, v: f64| {
            // Even at the rings, freer and wider below.
            let free = (1.0 - v).powf(0.7);
            let t = u * folds * TAU;
            let slow = (u * 5.0 + drift[0] * 9.0).sin() * drift[1]
                + (u * 9.0 + v * 2.0 + drift[2] * 9.0).sin() * 0.5 * drift[3];
            let deep = d * (0.22 + 0.13 * free) * (1.0 + slow * free);
            let z = (t + slow * 1.6 * free).sin() * deep;
            let x = (u - 0.5) * wide * (1.0 + 0.08 * free) - (2.0 * t).sin() * wide * 0.065 / folds;
            DVec3::new(x - side * wide * 0.5, low + (high - low) * v, z)
        };
        let n = [folds as usize * 22, 20];
        k.add(g, cloth, slab(n, 0.003, false, hang), HERE);
        for i in 0..=folds as usize {
            let x = (i as f64 / folds - 0.5) * wide - side * wide * 0.5;
            let ring = sweep_ring(r * 1.7, r * 0.22);
            k.add(g, metal, ring, put([x, y, 0.0], [0.0, 90.0, 0.0]));
        }
    }
    notes.moves.push(format!(
        "drawn shut: node.update {{id:\"{{}}_left\", scale:[{0:.2},1,1]}} and the same for `{{}}_right`; made for a wall at z {1:.2} behind; a window sill needs 0.08 more",
        0.46 / 0.24 * 1.0,
        -d / 2.0
    ));
}

fn sweep_ring(r: f64, thick: f64) -> Mesh {
    let path: Vec<[f64; 3]> = (0..24)
        .map(|i| {
            let (s, c) = (f64::from(i) / 24.0 * TAU).sin_cos();
            [c * r, s * r, 0.0]
        })
        .collect();
    sweep::tube(&path, &[thick; 24], false, 1, 8, true)
        .map(|t| t.mesh)
        .unwrap_or_default()
}

/// Folded, for the end of a bed or the arm of a sofa.
pub fn blanket(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.52, 0.1, 0.4]);
    let c = o.color.unwrap_or([0.36, 0.10, 0.06]);
    let wool = k.paint(woven("wool", c, 0.12, 0.5));
    let hem = k.paint(Paint::cloth("hem", o.second.unwrap_or([0.7, 0.62, 0.48])));
    let layers = 4;
    let t = h / layers as f64;
    // To and fro.
    let mut line: Vec<[f64; 2]> = Vec::new();
    for i in 0..layers {
        let to = if i % 2 == 0 { 1.0 } else { -1.0 };
        let y = (i as f64 + 0.5) * t;
        let reach = w / 2.0 - t * (1.0 + 0.5 * k.chance(i as i64, 5));
        line.extend((0..8).map(|s| [to * reach * (f64::from(s) / 3.5 - 1.0), y]));
        if i + 1 < layers {
            line.extend((1..8).map(|s| {
                let a = f64::from(s) / 8.0 * PI;
                [
                    to * (reach + a.sin() * t * 0.7),
                    y + (1.0 - a.cos()) * t / 2.0,
                ]
            }));
        }
    }
    let n = line.len() - 1;
    let sag = |x: f64, y: f64, z: f64| {
        let (x, z) = (x / w, z / d);
        y - h * 0.1 * (y / h) * ((x * 7.0 + 1.0).sin() * (z * 5.0).cos() * 0.5 + 2.0 * z * z)
    };
    let at_ = |u: f64, z: f64| {
        let i = ((u * n as f64) as usize).min(n - 1);
        let s = u * n as f64 - i as f64;
        let p = [0, 1].map(|c| line[i][c] + (line[i + 1][c] - line[i][c]) * s);
        DVec3::new(p[0], sag(p[0], p[1], z), z)
    };
    let sheet = slab([n, 10], t * 0.9, false, |u, v| at_(u, (0.5 - v) * d * 0.97));
    k.add(0, wool, sheet, HERE);
    for z in [-0.49, 0.49] {
        let edge: Vec<[f64; 3]> = (0..=n)
            .map(|i| at_(i as f64 / n as f64, z * d).to_array())
            .collect();
        k.add(0, hem, pipe(&edge, t * 0.36, false, 10), HERE);
    }
    notes
        .moves
        .push("folded; one that lies over an arm or a corner: mesh.drape".into());
}

/// Of withies woven round upright rods.
/// Paper that runs over the floor and up behind.
pub fn backdrop(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [4.0, 2.5, 4.0]);
    let paint = Paint {
        double_sided: true,
        ..Paint::new("paper", o.color.unwrap_or([0.72, 0.71, 0.69]), 0.9)
    };
    let paper = k.paint(paint);
    let r = h.min(d) * 0.45;
    let mut line = vec![[0.0, d / 2.0]];
    line.extend((0..=24).map(|i| {
        let a = f64::from(i) / 24.0 * PI / 2.0;
        [r * (1.0 - a.cos()), r - d / 2.0 - r * a.sin()]
    }));
    line.push([h, -d / 2.0]);
    let mut m = Mesh::default();
    for [y, z] in &line {
        for x in [-w / 2.0, w / 2.0] {
            m.positions.push([x, *y, *z]);
        }
    }
    for i in 0..line.len() as u32 - 1 {
        let (a, b) = (2 * i, 2 * i + 2);
        m.faces.push(Face {
            indices: vec![a, a + 1, b + 1, b],
            uvs: Vec::new(),
            tag: None,
        });
    }
    k.add(0, paper, m, HERE);
}

pub fn basket(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.42, 0.34, 0.42]);
    let c = o.color.unwrap_or([0.50, 0.33, 0.16]);
    let cane = k.paint(Paint::new("cane", c, 0.6));
    let dark = k.paint(Paint::new("rods", o.second.unwrap_or(shade(c, 0.6)), 0.65));
    let body = h * 0.86;
    let rows = (body / 0.02).round().clamp(8.0, 22.0) as usize;
    let half = body / rows as f64 / 2.0;
    let stakes = 26usize;
    let r = |y: f64| 0.40 + 0.085 * (y / body).powf(0.7);
    let ring = |a: f64, y: f64, off: f64| {
        let (s, c) = a.sin_cos();
        [c * (w * r(y) + off), y, s * (d * r(y) + off)]
    };
    for a in ring_places(stakes) {
        let line: Vec<[f64; 3]> = (0..=5)
            .map(|i| ring(a, body * f64::from(i) / 5.0, 0.0))
            .collect();
        k.add(0, dark, pipe(&line, half * 0.6, false, 6), HERE);
    }
    for row in 0..rows {
        let turn = if row % 2 == 0 { 0.0 } else { PI };
        let y = (row as f64 + 0.5) * half * 2.0;
        let path: Vec<[f64; 3]> = ring_places(stakes * 4)
            .map(|a| ring(a, y, (a * stakes as f64 / 2.0 + turn).cos() * half * 1.1))
            .collect();
        let m = sweep::tube(&path, &vec![half * 1.02; path.len()], false, 1, 6, true);
        k.add(0, cane, m.map(|t| t.mesh).unwrap_or_default(), HERE);
    }
    for off in [-0.7, 0.7] {
        let path: Vec<[f64; 3]> = ring_places(64).map(|a| ring(a, body, off * half)).collect();
        let m = sweep::tube(&path, &[half * 1.3; 64], false, 1, 8, true);
        k.add(0, cane, m.map(|t| t.mesh).unwrap_or_default(), HERE);
    }
    let floor = Mesh::cylinder(0.5, half * 1.6, 48);
    let place = at(0.0, half, 0.0) * DMat4::from_scale(DVec3::new(w * 0.8, 1.0, d * 0.8));
    k.add(0, dark, floor, place);
    for side in [-1.0, 1.0] {
        let x = side * w * r(body);
        let path: Vec<[f64; 3]> = (0..=12)
            .map(|i| {
                let (s, c) = (f64::from(i) / 12.0 * PI).sin_cos();
                [
                    x,
                    body - h * 0.06 + s * (h * 0.2 - half * 1.4),
                    c * d * 0.13,
                ]
            })
            .collect();
        k.add(0, cane, pipe(&path, half * 1.3, true, 10), HERE);
    }
}

/// Its back is at z = -depth / 2; the board's top is at y = height.
pub fn wall_shelf(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.9, 0.2, 0.22]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let iron = k.paint(Paint::metal("iron", o.second.unwrap_or(IRON), 0.5));
    let t = (h * 0.16).min(0.04);
    k.add(
        0,
        wood,
        block([w, t, d], t * 0.12),
        at(0.0, h - t / 2.0, 0.0),
    );
    let wide = (w * 0.04).min(0.035);
    let thin = 0.006f64.min(t * 0.3);
    let (top, back) = (h - t, -d / 2.0);
    for x in [-0.34, 0.34].map(|s| s * w) {
        k.add(
            0,
            iron,
            block([wide, top, thin], thin * 0.3),
            at(x, top / 2.0, back + thin / 2.0),
        );
        k.add(
            0,
            iron,
            block([wide, thin, d * 0.86], thin * 0.3),
            at(x, top - thin / 2.0, back + d * 0.43),
        );
        let (y, z) = (h * 0.1, back + d * 0.76);
        let line: Vec<[f64; 3]> = (0..=10)
            .map(|i| {
                let (s, c) = (f64::from(i) / 10.0 * PI / 2.0).sin_cos();
                [x, y + (top - thin - y) * s, z - (z - back - thin) * c]
            })
            .collect();
        k.add(0, iron, pipe(&line, wide * 0.18, false, 10), HERE);
    }
    notes.moves.push(format!(
        "hangs on a wall behind it; its top is {h:.2} above `at`: things stand on it with `on: \"{{}}_wood\"`"
    ));
}

/// A stand with two coats, a scarf and a hat.
pub fn coat_rack(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.62, 1.8, 0.62]);
    let wood = k.paint(Paint::wood("wood", o.second.unwrap_or([0.16, 0.08, 0.04])));
    let c = o.color.unwrap_or([0.06, 0.10, 0.17]);
    let one = k.paint(Paint::cloth("coat", c));
    let two = k.paint(Paint::cloth("jacket", [0.45, 0.24, 0.08]));
    let wool = k.paint(woven("scarf", [0.45, 0.05, 0.04], 0.08, 0.5));
    let felt = k.paint(Paint::cloth("hat", [0.13, 0.11, 0.09]));
    let button = k.paint(Paint::new("buttons", [0.03, 0.025, 0.02], 0.3));
    let r = w.min(d);
    let post = [
        [0.0, 0.03],
        [0.026, 0.03],
        [0.03, 0.12],
        [0.02, 0.2],
        [0.018, h - 0.12],
        [0.024, h - 0.08],
        [0.012, h - 0.04],
        [0.022, h - 0.02],
        [0.012, h],
        [0.0, h],
    ];
    k.add(0, wood, turned(&post, 28), HERE);
    for a in ring_places(4).map(|a| a + PI / 4.0) {
        let (s, c) = a.sin_cos();
        let q = |far: f64, y: f64| [c * far * r, y, s * far * r];
        let foot = [q(0.0, 0.16), q(0.2, 0.13), q(0.38, 0.05), q(0.47, 0.018)];
        k.add(0, wood, limb(&foot, &[0.022, 0.02, 0.017, 0.016], 14), HERE);
        let y = h - 0.2;
        let hook = [
            q(0.0, y),
            q(0.1, y + 0.0),
            q(0.17, y + 0.05),
            q(0.19, y + 0.12),
        ];
        k.add(0, wood, limb(&hook, &[0.013, 0.012, 0.01, 0.009], 12), HERE);
        let (knob, place) = egg(q(0.19, y + 0.125), [0.015; 3], [0.0; 3]);
        k.add(0, wood, knob, place);
    }
    let hang = h - 0.13;
    for (paint, a, long, seed) in [(one, 45.0f64, 0.6 * h, 1), (two, 225.0, 0.42 * h, 4)] {
        let (s, c) = a.to_radians().sin_cos();
        let place = put([c * r * 0.235, hang, s * r * 0.235], [0.0, 90.0 - a, 0.0]);
        garment(k, (paint, button), place, long, seed);
    }
    // Over a hook, its ends hanging side by side.
    let (s, c) = 135.0f64.to_radians().sin_cos();
    let place = put([c * r * 0.18, hang, s * r * 0.18], [0.0, -45.0, 0.0]);
    let scarf = slab([24, 6], 0.012, false, |u, v| {
        let t = (u - 0.5) * 2.0;
        let long = if t < 0.0 { 0.62 } else { 0.5 };
        let bend = (t.abs() * 9.0).min(PI / 2.0);
        let down = (t.abs() - 0.17).max(0.0) * long * 1.1;
        let wide = 0.05 + 0.03 * t.abs();
        DVec3::new(
            (v - 0.5) * 2.0 * wide + (t * 3.0).sin() * 0.01,
            0.012 - (1.0 - bend.cos()) * 0.02 - down,
            t.signum() * bend.sin() * 0.022 + ((v * 9.0 + t).sin() * 0.008) * t.abs(),
        )
    });
    k.add(0, wool, scarf, place);
    let (s, c) = 315.0f64.to_radians().sin_cos();
    let brim = [
        [0.155, 0.0],
        [0.15, -0.004],
        [0.1, 0.004],
        [0.092, 0.03],
        [0.086, 0.09],
        [0.06, 0.112],
        [0.0, 0.1],
    ];
    let hat = turned_soft(&brim, Some(0.003), 48);
    k.add(
        0,
        felt,
        hat,
        put([c * r * 0.2, h - 0.12, s * r * 0.2], [-12.0, 45.0, 0.0]),
    );
    notes.moves.push("`color` is the longer coat's; the others: material.update `{}_jacket_mat`, `{}_scarf_mat`, `{}_hat_mat`".into());
}

/// A coat hung up by its collar, from y = 0 down, its front towards +Z.
fn garment(k: &mut Kit, (cloth, button): (usize, usize), place: DMat4, long: f64, seed: i64) {
    let lean = k.chance(seed, 2) - 0.5;
    let wide = [
        [0.0, 0.055],
        [0.05, 0.075],
        [0.11, 0.16],
        [0.3, 0.165],
        [1.0, 0.2],
    ];
    let deep = [
        [0.0, 0.045],
        [0.05, 0.05],
        [0.11, 0.06],
        [0.3, 0.075],
        [1.0, 0.1],
    ];
    let f = |u: f64, v: f64| {
        let t = 1.0 - v;
        let a = -u * TAU;
        let (s, c) = a.sin_cos();
        let fold = ((a * 7.0 + lean * 5.0).sin() * 0.6 + (a * 4.0 + t * 2.0).sin() * 0.4)
            * 0.022
            * t.powf(0.8)
            * (long / 0.8);
        let (rx, rz) = (curve(&wide, t) + fold, curve(&deep, t) + fold);
        DVec3::new(c * rx + lean * 0.05 * t, -t * long, -s * rz + t * 0.02)
    };
    k.add(0, cloth, slab([72, 24], 0.006, true, f), place);
    let collar = slab([40, 4], 0.008, true, |u, v| {
        let (s, c) = (-u * TAU).sin_cos();
        let r = 1.05 + 0.28 * v;
        DVec3::new(c * 0.062 * r, -0.012 - v * 0.035, -s * 0.052 * r)
    });
    // It folds outwards, so it runs down.
    let mut collar = collar;
    collar.faces.iter_mut().for_each(|f| f.indices.reverse());
    k.add(0, cloth, collar, place);
    for side in [-1.0, 1.0] {
        let y = -long * 0.1;
        let arm = (long * 0.62).min(0.6);
        let line = [
            [side * 0.09, y + 0.012, 0.0],
            [side * 0.15, y - 0.03, 0.004],
            [side * 0.182, y - arm * 0.25, 0.012],
            [side * 0.2, y - arm * 0.6, 0.03],
            [side * 0.185, y - arm, 0.055],
        ];
        k.add(
            0,
            cloth,
            limb(&line, &[0.036, 0.048, 0.05, 0.046, 0.042], 20),
            place,
        );
    }
    for i in 0..5 {
        let t = 0.2 + 0.62 * f64::from(i) / 4.0;
        // On the surface at the front.
        let p = f(0.25, 1.0 - t);
        let p = if p.z > 0.0 { p } else { f(0.75, 1.0 - t) };
        let b = Mesh::cylinder(0.011, 0.006, 16);
        let spot = put([p.x, p.y, p.z + 0.004], [90.0, 0.0, 0.0]);
        k.add(0, button, b, place * spot);
    }
}

/// A pair of rubber boots, their toes towards +Z.
pub fn boots(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.27, 0.32, 0.29]);
    let rubber = k.paint(Paint {
        coat: 0.6,
        ..Paint::new("rubber", o.color.unwrap_or([0.72, 0.42, 0.03]), 0.35)
    });
    let sole = k.paint(Paint::new(
        "sole",
        o.second.unwrap_or([0.05, 0.04, 0.03]),
        0.8,
    ));
    let scale = DMat4::from_scale(DVec3::new(w / 0.27, h / 0.32, d / 0.29));
    // Along the foot: half its width, its top.
    let wide = [
        [-0.12, 0.002],
        [-0.115, 0.018],
        [-0.1, 0.034],
        [-0.05, 0.039],
        [0.05, 0.047],
        [0.105, 0.043],
        [0.135, 0.032],
        [0.149, 0.018],
        [0.155, 0.002],
    ];
    let tall = [
        [-0.12, 0.07],
        [-0.1, 0.13],
        [-0.04, 0.14],
        [0.02, 0.105],
        [0.08, 0.078],
        [0.13, 0.063],
        [0.147, 0.05],
        [0.155, 0.026],
    ];
    let foot = |grow: f64, low: f64, top: Option<f64>| {
        let rings: Vec<Vec<DVec3>> = (0..=22)
            .map(|i| {
                let e = (f64::from(i) / 22.0 * PI).cos();
                let z = 0.0175 - 0.1375 * e;
                let (r, t) = (curve(&wide, z) + grow, top.unwrap_or(curve(&tall, z)));
                let mid = (low + t) / 2.0;
                ring_places(28)
                    .map(|a| {
                        let (s, c) = a.sin_cos();
                        let pull = |v: f64, p: f64| v.signum() * v.abs().powf(p);
                        let flat = if s < 0.0 || top.is_some() { 0.45 } else { 0.9 };
                        DVec3::new(
                            pull(c, 0.8) * r,
                            mid + pull(s, flat) * (t - mid),
                            z * (1.0 + grow * 5.0),
                        )
                    })
                    .collect()
            })
            .collect();
        loft(&rings, [0, 0], 1, |_, _| 0).remove(0)
    };
    let shaft = [
        [0.036, 0.06],
        [0.04, 0.12],
        [0.045, 0.2],
        [0.052, 0.3],
        [0.054, 0.32],
    ];
    for (side, name) in [(-1.0, "left"), (1.0, "right")] {
        let g = k.group(name, 0, [side * w * 0.26, 0.0, 0.0]);
        let place = scale * put([0.0; 3], [0.0, side * 5.0, 0.0]);
        k.add(g, rubber, foot(0.0, 0.012, None), place);
        k.add(g, sole, foot(0.005, 0.0, Some(0.022)), place);
        let mut m = turned_soft(&shaft, Some(0.004), 40);
        // The leg goes up from the heel.
        for p in &mut m.positions {
            p[2] = p[2] * 1.12 - 0.062;
        }
        k.add(g, rubber, m, place);
        let rim = sweep_ring(0.053, 0.0045).transformed(&put([0.0; 3], [90.0, 0.0, 0.0]));
        let to = at(0.0, 0.312, -0.062) * DMat4::from_scale(DVec3::new(1.0, 1.0, 1.12));
        k.add(g, rubber, rim, place * to);
    }
    notes
        .moves
        .push("one of them alone: hide or move `{}_left`, `{}_right`".into());
}

/// A teddy bear that sits.
pub fn teddy(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.27, 0.35, 0.25]);
    let c = o.color.unwrap_or([0.42, 0.22, 0.08]);
    let plush = k.paint(Paint {
        sheen: shade(c, 0.6),
        ..woven("plush", c, 0.07, 0.8)
    });
    let pale = k.paint(woven("pale", o.second.unwrap_or(shade(c, 1.9)), 0.07, 0.6));
    let black = k.paint(Paint {
        coat: 1.0,
        ..Paint::new("eyes", [0.01; 3], 0.2)
    });
    let red = k.paint(Paint::cloth("bow", [0.5, 0.03, 0.03]));
    let scale = DMat4::from_scale(DVec3::new(w / 0.27, h / 0.35, d / 0.25));
    let mut parts = vec![
        (
            plush,
            egg([0.0, 0.115, -0.03], [0.078, 0.098, 0.07], [-6.0, 0.0, 0.0]),
        ),
        (
            pale,
            egg([0.0, 0.112, -0.003], [0.055, 0.07, 0.052], [-6.0, 0.0, 0.0]),
        ),
        (
            plush,
            egg([0.0, 0.252, -0.012], [0.076, 0.07, 0.068], [0.0; 3]),
        ),
        (
            pale,
            egg([0.0, 0.236, 0.045], [0.033, 0.026, 0.028], [0.0; 3]),
        ),
        (
            black,
            egg([0.0, 0.249, 0.069], [0.012, 0.008, 0.007], [0.0; 3]),
        ),
        (
            red,
            egg([0.0, 0.184, 0.042], [0.009, 0.01, 0.008], [0.0; 3]),
        ),
    ];
    for s in [-1.0, 1.0] {
        parts.extend([
            (
                plush,
                egg(
                    [s * 0.056, 0.312, -0.018],
                    [0.029, 0.029, 0.014],
                    [0.0, s * 18.0, 0.0],
                ),
            ),
            (
                pale,
                egg(
                    [s * 0.057, 0.311, -0.009],
                    [0.019, 0.019, 0.009],
                    [0.0, s * 18.0, 0.0],
                ),
            ),
            (black, egg([s * 0.027, 0.268, 0.049], [0.0075; 3], [0.0; 3])),
            (
                plush,
                egg(
                    [s * 0.09, 0.135, 0.01],
                    [0.027, 0.066, 0.028],
                    [-32.0, 0.0, s * 26.0],
                ),
            ),
            (
                plush,
                egg(
                    [s * 0.066, 0.04, 0.05],
                    [0.036, 0.038, 0.07],
                    [0.0, s * 17.0, 0.0],
                ),
            ),
            (
                pale,
                egg(
                    [s * 0.086, 0.045, 0.113],
                    [0.027, 0.029, 0.008],
                    [0.0, s * 17.0, 0.0],
                ),
            ),
            (
                red,
                egg(
                    [s * 0.026, 0.184, 0.038],
                    [0.024, 0.014, 0.008],
                    [0.0, 0.0, s * 14.0],
                ),
            ),
        ]);
    }
    for (paint, (m, place)) in parts {
        k.add(0, paint, m, scale * place);
    }
    let smile: Vec<[f64; 3]> = (0..=8)
        .map(|i| {
            let a = (f64::from(i) / 8.0 - 0.5) * 1.7;
            [
                a.sin() * 0.017,
                0.241 - a.cos() * 0.016,
                0.0665 - a * a * 0.006,
            ]
        })
        .collect();
    k.add(0, black, pipe(&smile, 0.0013, false, 6), scale);
    notes
        .moves
        .push("sits: put it on a bed or shelf with `on`".into());
}

/// Wooden bricks, some built up.
pub fn toy_blocks(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.34, 0.16, 0.24]);
    let mut colors = [
        [0.62, 0.04, 0.03],
        [0.02, 0.16, 0.46],
        [0.80, 0.48, 0.02],
        [0.04, 0.30, 0.09],
        [0.72, 0.62, 0.46],
    ];
    if let Some(c) = o.color {
        colors[0] = c;
    }
    if let Some(c) = o.second {
        colors[1] = c;
    }
    let names = ["red", "blue", "yellow", "green", "plain"];
    let paints: Vec<usize> = (names.iter().zip(colors))
        .map(|(n, c)| {
            k.paint(Paint {
                coat: 0.4,
                ..Paint::new(*n, c, 0.45)
            })
        })
        .collect();
    let a = h / 3.2;
    let round = a * 0.06;
    let cube = || block([a; 3], round);
    // A tower with a roof beside a gate, and what fell over.
    let (x, z) = (-w * 0.2, -d * 0.12);
    let mut put_ = |paint: usize, m: Mesh, p: [f64; 3], turn: f64| {
        k.add(0, paints[paint], m, put(p, [0.0, turn, 0.0]));
    };
    put_(1, cube(), [x, a * 0.5, z], 8.0);
    put_(2, cube(), [x + a * 0.05, a * 1.5, z], -6.0);
    put_(0, roof(a), [x + a * 0.05, a * 2.0, z], -6.0);
    let gate = x + a * 2.1;
    for (s, c) in [(-0.75, 4), (0.75, 3)] {
        put_(c, cube(), [gate + s * a, a * 0.5, z], 0.0);
    }
    put_(
        0,
        block([a * 2.5, a * 0.5, a], round),
        [gate, a * 1.25, z],
        1.5,
    );
    put_(2, roof(a), [gate, a * 1.5, z], 2.0);
    put_(3, cube(), [x - a * 0.3, a * 0.5, d * 0.3], 33.0);
    put_(
        4,
        Mesh::cylinder(a * 0.45, a, 32),
        [x + a * 1.5, a * 0.5, d * 0.24],
        0.0,
    );
    put_(
        1,
        block([a * 2.0, a * 0.5, a], round),
        [w * 0.3, a * 0.25, d * 0.27],
        -24.0,
    );
}

/// A prism with its lower side at y = 0.
fn roof(a: f64) -> Mesh {
    let h = a / 2.0;
    plate(&[[-h, 0.0], [h, 0.0], [0.0, a * 0.9]], &[], a, a * 0.04)
}

/// Its back is at z = -depth / 2, against a wall.
pub fn fireplace(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [1.5, 1.15, 0.46]);
    let c = o.color.unwrap_or([0.72, 0.70, 0.65]);
    let stone = k.paint(Paint {
        coat: 0.15,
        ..Paint::new("stone", c, 0.6)
    });
    let slate = k.paint(Paint::new(
        "slate",
        o.second.unwrap_or([0.05, 0.052, 0.058]),
        0.55,
    ));
    let bricks = k.paint(Paint {
        picture: Some(Picture {
            kind: Pattern::Bricks,
            colors: vec![
                [0.055, 0.03, 0.022],
                [0.09, 0.045, 0.03],
                [0.02, 0.018, 0.017],
            ],
            repeat: 4,
            metres: [0.5, 0.5],
            bump: 1.0,
            grain: false,
        }),
        ..Paint::new("bricks", [0.06, 0.035, 0.025], 0.95)
    });
    let bark = k.paint(Paint::new("logs", [0.055, 0.032, 0.02], 0.95));
    let ember = k.paint(Paint {
        emissive: if o.lit { [9.0, 1.7, 0.18] } else { [0.0; 3] },
        ..Paint::new("embers", [0.05, 0.035, 0.03], 0.95)
    });
    let iron = k.paint(Paint::metal("iron", IRON, 0.6));
    let foot = h * 0.045;
    k.add(
        0,
        slate,
        block([w, foot, d], foot * 0.15),
        at(0.0, foot / 2.0, 0.0),
    );
    let deep = d * 0.62;
    let z = -d / 2.0 + deep / 2.0;
    let top = h * 0.05;
    let leg = w * 0.16;
    let beam = h * 0.2;
    let (ow, oh) = (w * 0.9 - 2.0 * leg, h - foot - top - beam);
    for s in [-1.0, 1.0] {
        let x = s * (w * 0.45 - leg / 2.0);
        k.add(
            0,
            stone,
            block([leg, h - foot - top, deep], 0.004),
            at(x, foot + (h - foot - top) / 2.0, z),
        );
        k.add(
            0,
            stone,
            block([leg * 0.66, oh * 0.8, 0.03], 0.01),
            at(x, foot + oh * 0.52, z + deep / 2.0),
        );
        k.add(
            0,
            stone,
            block([leg * 1.1, foot * 2.0, deep * 1.06], 0.006),
            at(x, foot * 2.0, z + deep * 0.03),
        );
    }
    k.add(
        0,
        stone,
        block([ow + 0.02, beam, deep], 0.004),
        at(0.0, h - top - beam / 2.0, z),
    );
    k.add(
        0,
        stone,
        block([ow * 0.9, beam * 0.5, 0.03], 0.01),
        at(0.0, h - top - beam * 0.5, z + deep / 2.0),
    );
    k.add(
        0,
        stone,
        block([w * 0.95, top * 0.6, deep * 1.12], 0.008),
        at(0.0, h - top * 1.2, z + deep * 0.06),
    );
    k.add(
        0,
        stone,
        block([w, top, deep * 1.2], 0.008),
        at(0.0, h - top / 2.0, z + deep * 0.1),
    );
    // The fire's own room.
    let (bz, t) = (-d / 2.0, 0.02);
    k.add(
        0,
        bricks,
        Mesh::cuboid([ow + 0.02, oh + 0.02, t]),
        at(0.0, foot + oh / 2.0, bz + t / 2.0),
    );
    for s in [-1.0, 1.0] {
        k.add(
            0,
            bricks,
            Mesh::cuboid([t, oh + 0.01, deep * 0.97]),
            at(s * (ow / 2.0 - t / 2.0 + 0.004), foot + oh / 2.0, z),
        );
    }
    let mid = z + deep * 0.02;
    let r = (oh * 0.075).min(deep * 0.16);
    let long = (ow * 0.62).min(oh * 1.3);
    let y = foot + r * 1.3;
    for s in [-0.36, 0.36] {
        k.add(
            0,
            iron,
            block([0.018, r * 0.5, deep * 0.6], 0.004),
            at(s * long, foot + r * 0.9, mid),
        );
        k.add(
            0,
            iron,
            rod(
                [s * long, foot, mid + deep * 0.3],
                [s * long, foot + r * 3.4, mid + deep * 0.3],
                0.009,
                12,
            ),
            HERE,
        );
    }
    for (i, (p, deg)) in [
        ([0.0, y + r, mid - r * 1.1], [0.0, 3.0, 90.0]),
        ([0.0, y + r, mid + r * 1.2], [0.0, -5.0, 90.0]),
        ([0.0, y + r * 2.5, mid], [0.0, 22.0, 84.0]),
    ]
    .into_iter()
    .enumerate()
    {
        let n = 20;
        let rough: Vec<f64> = (0..n * 9)
            .map(|a| k.chance(a as i64, 40 + i as i64))
            .collect();
        let rings: Vec<Vec<DVec3>> = (0..9)
            .map(|j| {
                let y = (j as f64 / 8.0 - 0.5) * long * (1.0 - 0.12 * i as f64);
                ring_places(n)
                    .enumerate()
                    .map(|(q, a)| {
                        let (s, c) = a.sin_cos();
                        let r = r * (0.88 + 0.16 * rough[j * n + q]);
                        DVec3::new(c * r, y, -s * r)
                    })
                    .collect()
            })
            .collect();
        k.add(
            0,
            bark,
            loft(&rings, [0, 0], 1, |_, _| 0).remove(0),
            put(p, deg),
        );
    }
    for i in 0..46 {
        let q = |s: i64| k.chance(i, s) - 0.5;
        let s = r * (0.35 + 0.5 * k.chance(i, 63));
        let p = [q(60) * long * 0.95, foot + s * 0.4, mid + q(61) * r * 4.4];
        let deg = [q(64) * 90.0, q(65) * 180.0, q(66) * 90.0];
        k.add(0, ember, block([s, s * 0.7, s * 0.9], s * 0.2), put(p, deg));
    }
    if o.lit {
        notes.light = Some(([0.0, y + r * 5.0, mid + r], 700.0, r * 1.4));
    }
    notes.moves.push(format!(
        "flames: volume.smoke with sources [{{at:[0,{:.2},{:.2}], radius:{:.2}, fire:1}}] added to `at`; the shelf on top is {h:.2} high",
        y + r * 2.0,
        mid,
        long * 0.22
    ));
}

/// A computer's screen on its stand, facing +Z.
pub fn monitor(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.62, 0.46, 0.2]);
    let case = k.paint(Paint::new(
        "case",
        o.color.unwrap_or([0.03, 0.03, 0.033]),
        0.45,
    ));
    let metal = k.paint(Paint::metal(
        "stand",
        o.second.unwrap_or([0.55, 0.56, 0.58]),
        0.35,
    ));
    let glow = k.paint(screen(o));
    let tall = (w * 0.585).min(h * 0.86);
    let t = (d * 0.12).min(0.024);
    let y = h - tall / 2.0;
    k.add(0, case, block([w, tall, t], t * 0.25), at(0.0, y, 0.0));
    let e = (w * 0.014).min(0.01);
    let size = [w - 2.0 * e, tall - 2.6 * e];
    sheet(k, 0, glow, size, at(0.0, y + e * 0.3, t / 2.0 + 0.0006));
    k.add(
        0,
        case,
        block([w * 0.4, tall * 0.45, t], t * 0.4),
        at(0.0, y, -t * 0.7),
    );
    let neck = [
        [0.0, 0.01, -d * 0.3],
        [0.0, h * 0.2, -d * 0.27],
        [0.0, y, -t * 1.3],
    ];
    k.add(
        0,
        metal,
        limb(&neck, &[w * 0.03, w * 0.026, w * 0.026], 20),
        HERE,
    );
    k.add(
        0,
        metal,
        block([w * 0.4, 0.01, d], 0.003),
        at(0.0, 0.005, 0.0),
    );
    notes.moves.push(format!(
        "your own picture ({:.2} by {:.2} m): material.update {{id:\"{{}}_screen_mat\", emissive:[1,1,1], emissive_texture}}",
        size[0], size[1]
    ));
}

pub fn candle(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.11, 0.2, 0.11]);
    let r = w.min(d) / 2.0;
    let wax = k.paint(Paint {
        emissive: if o.lit { [0.16, 0.07, 0.02] } else { [0.0; 3] },
        ..Paint::new("wax", o.color.unwrap_or([0.80, 0.74, 0.60]), 0.45)
    });
    let brass = k.paint(Paint::metal(
        "holder",
        o.second.unwrap_or([0.72, 0.50, 0.20]),
        0.3,
    ));
    let black = k.paint(Paint::new("wick", [0.01; 3], 0.9));
    let plate_ = [
        [0.0, 0.0],
        [r * 0.7, 0.0],
        [r, h * 0.05],
        [r * 0.97, h * 0.06],
        [r * 0.68, h * 0.02],
        [r * 0.36, h * 0.02],
        [r * 0.34, h * 0.13],
        [r * 0.38, h * 0.14],
        [r * 0.3, h * 0.145],
        [0.0, h * 0.1],
    ];
    k.add(0, brass, turned(&plate_, 48), HERE);
    let handle: Vec<[f64; 3]> = (0..=12)
        .map(|i| {
            let (s, c) = (f64::from(i) / 12.0 * TAU * 0.86 + 0.45).sin_cos();
            [r * 1.05 - c * r * 0.24, h * 0.07 + s * r * 0.24, 0.0]
        })
        .collect();
    k.add(0, brass, pipe(&handle, r * 0.045, true, 10), HERE);
    let flame = if o.lit { h * 0.2 } else { h * 0.03 };
    let top = h - flame - h * 0.02;
    let c = r * 0.27;
    let body = [
        [0.0, h * 0.04],
        [c, h * 0.04],
        [c, top - c * 0.1],
        [c * 0.9, top],
        [c * 0.5, top - c * 0.25],
        [0.0, top - c * 0.3],
    ];
    k.add(0, wax, turned(&body, 40), HERE);
    for i in 0..5 {
        let a = k.chance(i, 1) * TAU;
        let long = h * (0.06 + 0.3 * k.chance(i, 2));
        let (s, co) = a.sin_cos();
        let q = |y: f64| [co * c * 0.95, y, s * c * 0.95];
        let run = [q(top - c * 0.12), q(top - long * 0.6), q(top - long)];
        k.add(0, wax, limb(&run, &[c * 0.12, c * 0.13, c * 0.2], 10), HERE);
    }
    k.add(
        0,
        black,
        rod(
            [0.0, top - c * 0.4, 0.0],
            [0.0, top + h * 0.03, 0.0],
            c * 0.08,
            8,
        ),
        HERE,
    );
    if o.lit {
        let fire = k.paint(Paint {
            emissive: [26.0, 13.0, 3.6],
            ..Paint::new("flame", [0.0; 3], 1.0)
        });
        let f = c * 0.42;
        let drop = [
            [0.0, 0.0],
            [f * 0.7, flame * 0.1],
            [f, flame * 0.28],
            [f * 0.72, flame * 0.55],
            [f * 0.28, flame * 0.82],
            [0.0, flame],
        ];
        k.add(
            0,
            fire,
            turned_soft(&drop, None, 24),
            at(0.0, top + h * 0.02, 0.0),
        );
        notes.light = Some(([0.0, top + h * 0.02 + flame * 0.35, 0.0], 14.0, f));
    }
    notes
        .moves
        .push("flickers with value.animate {id:\"{}_light\", flicker}; out: `lit: false`".into());
}

/// A wooden box of boards.
pub fn crate_(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.6, 0.6, 0.6]);
    let c = o.color.unwrap_or(PINE);
    let wood = k.paint(Paint::wood("boards", c));
    let frame = k.paint(Paint::wood("frame", o.second.unwrap_or(shade(c, 0.75))));
    let t = w.min(h).min(d) * 0.035;
    let beam = w.min(h).min(d) * 0.14;
    let half = [w / 2.0, h / 2.0, d / 2.0];
    let middle = at(0.0, half[1], 0.0);
    // Each side as if it lay in front: across, up, how far it is.
    let sides = [
        (w, h, half[2], [0.0, 0.0, 0.0]),
        (w, h, half[2], [0.0, 180.0, 0.0]),
        (d, h, half[0], [0.0, 90.0, 0.0]),
        (d, h, half[0], [0.0, -90.0, 0.0]),
        (w, d, half[1], [-90.0, 0.0, 0.0]),
        (w, d, half[1], [90.0, 0.0, 0.0]),
    ];
    for (i, (a, b, far, deg)) in sides.into_iter().enumerate() {
        let turn = middle * put([0.0; 3], deg);
        let n = (b / (beam * 1.1)).round().clamp(3.0, 9.0);
        let (inner, high) = (a - 2.0 * t, b - 2.0 * t);
        for j in 0..n as usize {
            let y = ((j as f64 + 0.5) / n - 0.5) * high;
            let board = block([inner, high / n * 0.955, t], t * 0.2);
            k.add(0, wood, board, turn * at(0.0, y, far - t * 1.5));
        }
        // The four at the sides leave room for each other.
        let a = if i > 1 && i < 4 { a - 2.0 * t } else { a };
        if i > 3 {
            continue;
        }
        for s in [-1.0, 1.0] {
            k.add(
                0,
                frame,
                block([beam, b, t], t * 0.2),
                turn * at(s * (a - beam) / 2.0, 0.0, far - t / 2.0),
            );
            let across = block([a - 2.0 * beam, beam, t], t * 0.2);
            k.add(
                0,
                frame,
                across,
                turn * at(0.0, s * (b - beam) / 2.0, far - t / 2.0),
            );
        }
        let (x, y) = (a - 2.0 * beam, b - 2.0 * beam);
        let angle = y.atan2(x);
        // As long as fits between the beams.
        let long = (x - beam * angle.sin()) / angle.cos().max(0.2);
        let long = long.min((y - beam * angle.cos()) / angle.sin().max(0.2));
        let brace = block([long, beam * 0.9, t * 0.9], t * 0.2);
        k.add(
            0,
            frame,
            brace,
            turn * at(0.0, 0.0, far - t * 0.55) * DMat4::from_rotation_z(angle),
        );
    }
}

pub fn barrel(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.62, 0.88, 0.62]);
    let c = o.color.unwrap_or([0.33, 0.17, 0.07]);
    let wood = k.paint(Paint::wood("staves", c));
    let iron = k.paint(Paint::metal("hoops", o.second.unwrap_or(IRON), 0.55));
    let r = |t: f64| 0.4 + 0.1 * (1.0 - (2.0 * t - 1.0).powi(2));
    let staves = 22;
    let thick = w.min(d) * 0.045;
    for i in 0..staves {
        let from = i as f64 / staves as f64 * TAU;
        let wide = TAU / staves as f64;
        let m = slab([3, 12], thick, false, |u, v| {
            let a = -(from + wide * (0.02 + 0.96 * u));
            let (s, c) = a.sin_cos();
            // Rounded at the joints.
            let out = r(v) - 0.006 * (2.0 * u - 1.0).powi(4);
            DVec3::new(
                c * (w * out - thick / 2.0),
                v * h,
                -s * (d * out - thick / 2.0),
            )
        });
        k.add(0, wood, m, HERE);
    }
    for t in [0.06, 0.24, 0.76, 0.94] {
        let tall = 0.045;
        let m = slab([64, 2], 0.004, true, |u, v| {
            let t = t + (v - 0.5) * tall;
            let (s, c) = (-u * TAU).sin_cos();
            DVec3::new(c * (w * r(t) + 0.002), t * h, -s * (d * r(t) + 0.002))
        });
        k.add(0, iron, m, HERE);
    }
    for (y, up) in [(0.035, -1.0), (0.965, 1.0)] {
        let n = 6;
        let (rx, rz) = (w * r(y) - thick, d * r(y) - thick);
        for i in 0..n {
            let z = ((i as f64 + 0.5) / n as f64 - 0.5) * 2.0 * rz;
            let half = rz / n as f64 * 0.98;
            let far = ((z.abs() - half).max(0.0) / rz).min(1.0);
            let x = rx * (1.0 - far * far).sqrt();
            // The outer ones follow the rim.
            let near = rx * (1.0 - ((z.abs() + half) / rz).min(1.0).powi(2)).sqrt();
            let (a, b) = if z > 0.0 { (x, near) } else { (near, x) };
            // Turned over when it is laid down, so its z runs the other way.
            let line = [
                [-b, -z - half],
                [b, -z - half],
                [a, -z + half],
                [-a, -z + half],
            ];
            let m = plate(&line, &[], 0.018f64.min(h * 0.03), 0.0);
            k.add(
                0,
                wood,
                m,
                put([0.0, y * h - up * 0.004, 0.0], [-90.0, 0.0, 0.0]),
            );
        }
    }
}

/// With a round lid that opens.
pub fn chest(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.8, 0.55, 0.5]);
    let c = o.color.unwrap_or([0.26, 0.12, 0.045]);
    let wood = k.paint(Paint::wood("wood", c));
    let iron = k.paint(Paint::metal(
        "iron",
        o.second.unwrap_or([0.5, 0.36, 0.14]),
        0.4,
    ));
    let dark = k.paint(Paint::new("keyhole", [0.01; 3], 0.6));
    let rise = (d * 0.42).min(h * 0.5);
    let low = h - rise;
    let t = w.min(d) * 0.045;
    let planks = 3;
    for i in 0..planks {
        let tall = (low - t) / planks as f64;
        let y = t + (i as f64 + 0.5) * tall;
        for s in [-1.0, 1.0] {
            k.add(
                0,
                wood,
                block([w, tall * 0.985, t], t * 0.12),
                at(0.0, y, s * (d - t) / 2.0),
            );
            k.add(
                0,
                wood,
                block([t, tall * 0.985, d - 2.0 * t], t * 0.12),
                at(s * (w - t) / 2.0, y, 0.0),
            );
        }
    }
    k.add(0, wood, block([w, t, d], t * 0.15), at(0.0, t / 2.0, 0.0));
    // Lined, so that no light comes through the joints.
    let thick = t * 0.3;
    let (y, tall) = ((low + t) / 2.0, low - t);
    for s in [-1.0, 1.0] {
        let front = Mesh::cuboid([w - 2.0 * t, tall, thick]);
        k.add(0, wood, front, at(0.0, y, s * (d / 2.0 - t * 0.9)));
        let side = Mesh::cuboid([thick, tall, d - 2.0 * t]);
        k.add(0, wood, side, at(s * (w / 2.0 - t * 0.9), y, 0.0));
    }
    let lid = k.group("lid", 0, [0.0, low, -d / 2.0]);
    let back = d / 2.0;
    let arch = |u: f64, grow: f64| {
        let (s, c) = ((1.0 - u) * PI).sin_cos();
        DVec3::new(
            0.0,
            s * (rise - t / 2.0) + grow * s,
            back + c * (d / 2.0 - t / 2.0 + grow),
        )
    };
    let boards = 7;
    for i in 0..boards {
        let m = slab([4, 1], t, false, |u, v| {
            let p = arch((i as f64 + 0.01 + 0.98 * u) / boards as f64, 0.0);
            DVec3::new((v - 0.5) * w, p.y, p.z)
        });
        k.add(lid, wood, m, HERE);
    }
    let lining = slab([28, 1], thick, false, |u, v| {
        let p = arch(u, -t * 0.4);
        DVec3::new((v - 0.5) * (w - 2.0 * t), p.y, p.z)
    });
    k.add(lid, wood, lining, HERE);
    let line: Vec<[f64; 2]> = (0..=24)
        .map(|i| {
            let (s, c) = (f64::from(i) / 24.0 * PI).sin_cos();
            [c * (d / 2.0 - t * 0.9), s * (rise - t * 0.9)]
        })
        .collect();
    for s in [-1.0, 1.0] {
        let place = put([s * (w / 2.0 - t * 0.5), 0.0, back], [0.0, 90.0, 0.0]);
        k.add(lid, wood, plate(&line, &[], t * 0.98, 0.0), place);
    }
    let strap = w * 0.07;
    let thin = 0.005f64.min(t * 0.3);
    for x in [-0.42, 0.0, 0.42] {
        let m = slab([32, 1], thin, false, |u, v| {
            let p = arch(u, t / 2.0 + thin / 2.0);
            DVec3::new(x * w + (v - 0.5) * strap, p.y, p.z)
        });
        k.add(lid, iron, m, HERE);
        for s in [-1.0, 1.0] {
            k.add(
                0,
                iron,
                block([strap, low, thin], thin * 0.3),
                at(x * w, low / 2.0, s * (d / 2.0 + thin / 2.0)),
            );
            for j in 0..3 {
                let y = low * (0.16 + 0.34 * f64::from(j));
                let (nail, place) = egg(
                    [x * w, y, s * (d / 2.0 + thin)],
                    [strap * 0.16; 3],
                    [0.0; 3],
                );
                k.add(0, iron, nail, place);
            }
        }
    }
    let lock = strap * 1.5;
    k.add(
        0,
        iron,
        block([lock, lock * 1.2, 0.014], 0.004),
        at(0.0, low - lock * 0.7, d / 2.0 + 0.009),
    );
    k.add(
        0,
        dark,
        Mesh::cylinder(lock * 0.12, 0.004, 16),
        put([0.0, low - lock * 0.62, d / 2.0 + 0.016], [90.0, 0.0, 0.0]),
    );
    k.add(
        0,
        dark,
        Mesh::cuboid([lock * 0.09, lock * 0.35, 0.004]),
        at(0.0, low - lock * 0.8, d / 2.0 + 0.016),
    );
    notes.moves.push(
        "open: node.update {id:\"{}_lid\", rotation_euler_deg:[-100,0,0]}; it is hollow".into(),
    );
}

pub fn traffic_cone(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.36, 0.7, 0.36]);
    let orange = k.paint(Paint::new(
        "plastic",
        o.color.unwrap_or([0.85, 0.13, 0.01]),
        0.45,
    ));
    let white = k.paint(Paint::new(
        "bands",
        o.second.unwrap_or([0.85, 0.85, 0.83]),
        0.35,
    ));
    let foot = h * 0.045;
    k.add(
        0,
        orange,
        block([w, foot, d], foot * 0.35),
        at(0.0, foot / 2.0, 0.0),
    );
    let s = w.min(d);
    let r = |y: f64| s * (0.375 - 0.31 * (y - foot) / (h - foot));
    let line = [
        [r(foot) * 1.12, foot * 0.9],
        [r(foot * 1.4), foot * 1.4],
        [r(h) + 0.002, h - 0.004],
        [r(h), h],
    ];
    k.add(0, orange, turned_soft(&line, Some(0.004), 56), HERE);
    for (a, b) in [(0.32, 0.50), (0.62, 0.76)] {
        let (a, b) = (a * h, b * h);
        let m = slab([56, 1], 0.002, true, |u, v| {
            let y = a + (b - a) * v;
            let (s, c) = (-u * TAU).sin_cos();
            DVec3::new(c * (r(y) + 0.0022), y, -s * (r(y) + 0.0022))
        });
        k.add(0, white, m, HERE);
    }
}

/// Upright; lean it with a turn about X.
pub fn ladder(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.46, 2.6, 0.07]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(PINE)));
    let rungs = k.paint(Paint::wood(
        "rungs",
        o.second.or(o.color).unwrap_or(shade(PINE, 0.85)),
    ));
    let t = (w * 0.09).min(0.04);
    for s in [-1.0, 1.0] {
        k.add(
            0,
            wood,
            block([t, h, d], t * 0.2),
            at(s * (w - t) / 2.0, h / 2.0, 0.0),
        );
    }
    let n = (h / 0.28).round().clamp(2.0, 60.0);
    for i in 0..n as usize {
        let y = h * (i as f64 + 0.5) / n;
        let x = w / 2.0 - t * 0.4;
        k.add(
            0,
            rungs,
            rod([-x, y, 0.0], [x, y, 0.0], (d * 0.24).min(0.017), 14),
            HERE,
        );
    }
    let lean = 15.0f64.to_radians();
    notes.moves.push(format!(
        "leans on a wall behind it: node.update {{id:\"{{}}\", rotation_euler_deg:[-15,0,0]}}, its foot {:.2} m in front of the wall",
        h * lean.sin() + d / 2.0
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Six times the volume inside; below 0 where faces look inwards.
    fn volume(m: &Mesh) -> f64 {
        let p = |i: u32| DVec3::from_array(m.positions[i as usize]);
        let of = |f: &Face| -> f64 {
            (1..f.indices.len() - 1)
                .map(|k| p(f.indices[0]).dot(p(f.indices[k]).cross(p(f.indices[k + 1]))))
                .sum()
        };
        m.faces.iter().map(of).sum()
    }

    #[test]
    fn slabs_are_closed_and_look_outwards() {
        let flat = slab([4, 3], 0.1, false, |u, v| DVec3::new(u, v, 0.0));
        assert!((volume(&flat) / 6.0 - 0.1).abs() < 1e-6);
        let ring = slab([64, 3], 0.02, true, |u, v| {
            let (s, c) = (-u * TAU).sin_cos();
            DVec3::new(c, v, -s)
        });
        let want = TAU * 0.02;
        assert!((volume(&ring) / 6.0 / want - 1.0).abs() < 0.01);
        // Every edge is met by two faces, once each way.
        for m in [flat, ring] {
            let mut edges = std::collections::BTreeMap::new();
            for f in &m.faces {
                for (k, a) in f.indices.iter().enumerate() {
                    let b = f.indices[(k + 1) % f.indices.len()];
                    *edges.entry((*a, b)).or_insert(0) += 1;
                }
            }
            assert!(edges
                .iter()
                .all(|(e, n)| *n == 1 && edges.contains_key(&(e.1, e.0))));
        }
    }
}
