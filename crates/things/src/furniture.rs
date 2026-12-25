//! Chairs, tables, beds, cupboards and lamps.

use crate::kit::*;
use crate::{Look, Notes};
use engine3d_geometry::Mesh;

const OAK: [f64; 3] = [0.40, 0.23, 0.10];
const STEEL: [f64; 3] = [0.56, 0.57, 0.58];

/// The usual size where none was asked for.
fn dims(o: &Look, usual: [f64; 3]) -> [f64; 3] {
    o.size.unwrap_or(usual)
}

/// Legs at four corners, drawn in towards the floor.
fn legs(k: &mut Kit, wood: usize, [w, h, d]: [f64; 3], thick: f64) {
    for (x, z) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        let leg = wedge([thick, h, thick], thick * 0.12, [1.0; 2], [0.62; 2]);
        let place = at(x * (w - thick) / 2.0, h / 2.0, z * (d - thick) / 2.0);
        k.add(0, wood, leg, place);
    }
}

pub fn chair(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.46, 0.88, 0.5]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let seat = k.paint(Paint::cloth("seat", o.second.unwrap_or([0.55, 0.50, 0.42])));
    let (t, s) = (0.038, (h * 0.52).min(0.46));
    for x in [-1.0, 1.0] {
        let x = x * (w - t) / 2.0;
        let front = wedge([t, s - 0.02, t], 0.005, [1.0; 2], [0.65; 2]);
        k.add(0, wood, front, at(x, (s - 0.02) / 2.0, (d - t) / 2.0));
        // The back legs go on up, leaning.
        let z = -(d - t) / 2.0;
        let post = [
            [x, 0.0, z - 0.03],
            [x, s * 0.9, z],
            [x * 0.97, h, z - 0.085],
        ];
        k.add(0, wood, bar(&post, t * 0.8, t), at(0.0, 0.0, 0.0));
        let rail = block([t * 0.55, 0.05, d - t * 1.5], 0.004);
        k.add(0, wood, rail, at(x, s - 0.05, 0.0));
    }
    for z in [-1.0, 1.0] {
        let rail = block([w - t * 1.5, 0.05, t * 0.55], 0.004);
        k.add(0, wood, rail, at(0.0, s - 0.05, z * (d - t) / 2.0));
    }
    let board = block([w, 0.022, d - 0.01], 0.008);
    k.add(0, wood, board, at(0.0, s - 0.012, 0.005));
    let pad = cushion([w - 0.02, 0.07, d - 0.045], 0.8);
    k.add(0, seat, pad, at(0.0, s + 0.014, 0.012));
    notes.seats.push([0.0, s + 0.04, 0.0]);
    // Slats that hug the back.
    let rows = 3;
    for i in 0..rows {
        let t0 = (i as f64 + 0.75) / rows as f64;
        let y = s + (h - s) * t0;
        let lean = -(d - t) / 2.0 - 0.085 * (y - s * 0.9) / (h - s * 0.9);
        let tall = (h - s) * if i == rows - 1 { 0.22 } else { 0.13 };
        let mut slat = soft_grid([w - t * 0.9, tall, 0.016], 12);
        for p in &mut slat.positions {
            p[2] -= 0.022 * (1.0 - (2.0 * p[0] / w).powi(2));
        }
        k.add(
            0,
            wood,
            slat,
            put([0.0, y - 0.03, lean + 0.004], [-9.0, 0.0, 0.0]),
        );
    }
}

/// A bar of w x d along a line, upright at both ends.
fn bar(path: &[[f64; 3]], w: f64, d: f64) -> Mesh {
    let half = [w / 2.0, d / 2.0];
    let rings: Vec<Vec<glam::DVec3>> = path
        .iter()
        .map(|p| {
            [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0)]
                .iter()
                .map(|c| glam::DVec3::new(p[0] + c.0 * half[0], p[1], p[2] + c.1 * half[1]))
                .collect()
        })
        .collect();
    loft(&rings, [0, 0], 1, |_, _| 0).remove(0)
}

/// A flat board cut into `n` across x, so it can be bent.
fn soft_grid([w, h, d]: [f64; 3], n: usize) -> Mesh {
    let r = (d * 0.35).min(h * 0.3);
    let rings: Vec<Vec<glam::DVec3>> = (0..=n)
        .map(|i| {
            let x = (i as f64 / n as f64 - 0.5) * w;
            let (y, z) = (h / 2.0, d / 2.0);
            [
                (-y, z - r),
                (-y, r - z),
                (r - y, -z),
                (y - r, -z),
                (y, r - z),
                (y, z - r),
                (y - r, z),
                (r - y, z),
            ]
            .map(|(y, z)| glam::DVec3::new(x, y, z))
            .to_vec()
        })
        .collect();
    let mut m = loft(&rings, [0, 0], 1, |_, _| 0).remove(0);
    if m.volume() < 0.0 {
        m.faces.iter_mut().for_each(|f| f.indices.reverse());
    }
    m
}

pub fn stool(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.36, 0.5, 0.36]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let r = w.min(d) / 2.0;
    let seat = [
        [0.0, h - 0.035],
        [r * 0.92, h - 0.035],
        [r, h - 0.025],
        [r, h - 0.008],
        [r * 0.96, h],
        [0.0, h - 0.006],
    ];
    k.add(0, wood, turned(&seat, 64), at(0.0, 0.0, 0.0));
    notes.seats.push([0.0, h, 0.0]);
    let spread = |y: f64| r * (1.0 - 0.38 * y / h);
    for (i, a) in ring_places(4).enumerate() {
        let (s, c) = (a + 0.785).sin_cos();
        let p = |y: f64| [c * spread(y), y, s * spread(y)];
        k.add(
            0,
            wood,
            rod(p(0.0), p(h - 0.03), 0.016, 16),
            at(0.0, 0.0, 0.0),
        );
        let (s2, c2) = (a + 0.785 + std::f64::consts::FRAC_PI_2).sin_cos();
        let y = h * if i % 2 == 0 { 0.30 } else { 0.38 };
        let q = [c2 * spread(y), y, s2 * spread(y)];
        k.add(0, wood, rod(p(y), q, 0.010, 12), at(0.0, 0.0, 0.0));
    }
}

/// A park bench: boards on two iron frames.
pub fn bench(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [1.6, 0.84, 0.6]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or([0.33, 0.17, 0.07])));
    let iron = k.paint(Paint::metal(
        "iron",
        o.second.unwrap_or([0.05, 0.055, 0.06]),
        0.5,
    ));
    let s = 0.44 * h / 0.84;
    let places = (w / 0.62).floor().max(1.0);
    for i in 0..places as usize {
        let x = ((i as f64 + 0.5) / places - 0.5) * (w - 0.1);
        notes.seats.push([x, s + 0.016, d * 0.05]);
    }
    for x in [-1.0, 1.0] {
        let x = x * (w / 2.0 - 0.18);
        let back = [
            [x, 0.0, -d * 0.45],
            [x, s * 0.9, -d * 0.22],
            [x, h * 0.98, -d * 0.44],
        ];
        k.add(0, iron, pipe(&back, 0.018, true, 14), at(0.0, 0.0, 0.0));
        let front = [
            [x, 0.0, d * 0.47],
            [x, s * 0.7, d * 0.36],
            [x, s - 0.03, d * 0.40],
            [x, s - 0.04, -d * 0.22],
        ];
        k.add(0, iron, pipe(&front, 0.018, true, 14), at(0.0, 0.0, 0.0));
        let arm = [
            [x, s - 0.03, d * 0.42],
            [x, s + 0.2, d * 0.44],
            [x, s + 0.23, d * 0.1],
            [x, s + 0.2, -d * 0.31],
        ];
        k.add(0, iron, pipe(&arm, 0.014, true, 14), at(0.0, 0.0, 0.0));
    }
    let n = 5;
    let deep = d * 0.66 / n as f64;
    for i in 0..n {
        let z = d * 0.40 - deep * (i as f64 + 0.5);
        k.add(
            0,
            wood,
            block([w, 0.032, deep - 0.012], 0.006),
            at(0.0, s, z),
        );
    }
    for i in 0..3 {
        let t = 0.22 + 0.3 * i as f64;
        let y = s + (h - s) * t;
        let z = -d * (0.22 + 0.22 * t) + 0.03;
        k.add(
            0,
            wood,
            block([w, 0.10, 0.028], 0.006),
            put([0.0, y, z], [-14.0, 0.0, 0.0]),
        );
    }
}

/// One seat or several, with arms.
pub fn sofa(k: &mut Kit, o: &Look, notes: &mut Notes, usual: [f64; 3]) {
    let [w, h, d] = dims(o, usual);
    let c = o.color.unwrap_or([0.13, 0.23, 0.25]);
    let cloth = k.paint(Paint::cloth("cloth", c));
    let wood = k.paint(Paint::wood("legs", o.second.unwrap_or([0.22, 0.11, 0.05])));
    let foot = 0.12;
    let arm = (0.17f64).min(w * 0.2);
    let (seat, sides) = (h * 0.47, h * 0.72);
    legs(k, wood, [w - 0.1, foot, d - 0.1], 0.05);
    let base = block([w - 0.04, seat - foot - 0.14, d - 0.06], 0.03);
    k.add(
        0,
        cloth,
        base,
        at(0.0, foot + (seat - foot - 0.14) / 2.0, 0.0),
    );
    for x in [-1.0, 1.0] {
        let a = block([arm, sides - foot, d], 0.06);
        k.add(
            0,
            cloth,
            a,
            at(x * (w - arm) / 2.0, foot + (sides - foot) / 2.0, 0.0),
        );
    }
    let back = block([w - arm * 1.2, h - foot - 0.06, 0.2], 0.07);
    k.add(
        0,
        cloth,
        back,
        put(
            [0.0, foot + (h - foot) / 2.0, -d / 2.0 + 0.13],
            [-7.0, 0.0, 0.0],
        ),
    );
    let room = w - 2.0 * arm;
    let n = (room / 0.72).round().max(1.0);
    let each = room / n;
    let deep = d - 0.27;
    for i in 0..n as usize {
        let x = -room / 2.0 + each * (i as f64 + 0.5);
        notes.seats.push([x, seat + 0.075, d / 2.0 - 0.32]);
        let s = plump([each - 0.006, 0.17, deep], 0.05, 0.02);
        k.add(
            0,
            cloth,
            s,
            at(x, seat - 0.075, d / 2.0 - deep / 2.0 + 0.005),
        );
        let b = plump([each - 0.012, h - seat + 0.07, 0.16], 0.055, 0.035);
        let y = seat + (h - seat + 0.07) / 2.0 - 0.02;
        k.add(
            0,
            cloth,
            b,
            put([x, y, -d / 2.0 + 0.275], [-12.0, 0.0, 0.0]),
        );
    }
}

/// A block whose faces bulge as if stuffed.
fn plump([w, h, d]: [f64; 3], round: f64, by: f64) -> Mesh {
    let mut m = subdivided_block([w, h, d], round);
    let bump = |a: f64| (1.0 - (2.0 * a).powi(2)).clamp(0.0, 1.0);
    for p in &mut m.positions {
        let q = [p[0] / w, p[1] / h, p[2] / d];
        let out = [
            bump(q[1]) * bump(q[2]) * q[0] * 0.5,
            bump(q[0]) * bump(q[2]) * q[1] * 2.0,
            bump(q[0]) * bump(q[1]) * q[2] * 2.0,
        ];
        (0..3).for_each(|a| p[a] += out[a] * by);
    }
    m
}

/// A rounded block whose flat parts have points to bend.
fn subdivided_block(size: [f64; 3], round: f64) -> Mesh {
    // The cushion's grid pressed into a block: a superellipsoid with nearly square sides.
    let mut m = Mesh::uv_sphere(1.0, 64, 32);
    let sharp = |v: f64, e: f64| v.signum() * v.abs().powf(e);
    let e = (round / size.iter().copied().fold(f64::MAX, f64::min) * 1.1).clamp(0.12, 1.0);
    for p in &mut m.positions {
        let flat = p[0].hypot(p[2]).max(1e-9);
        let (c, s) = (p[0] / flat, p[2] / flat);
        let ring = flat.min(1.0).powf(e);
        *p = [
            size[0] / 2.0 * ring * sharp(c, e * 0.6),
            size[1] / 2.0 * sharp(p[1], e),
            size[2] / 2.0 * ring * sharp(s, e * 0.6),
        ];
    }
    m.faces
        .iter_mut()
        .for_each(|f| f.tag = Some("cloth".into()));
    m
}

pub fn table(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [1.6, 0.75, 0.9]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let t = 0.07;
    k.add(
        0,
        wood,
        block([w, 0.032, d], 0.008),
        at(0.0, h - 0.016, 0.0),
    );
    legs(k, wood, [w - 0.1, h - 0.032, d - 0.1], t);
    for s in [-1.0, 1.0] {
        let y = h - 0.032 - 0.045;
        k.add(
            0,
            wood,
            block([w - 0.24, 0.09, 0.022], 0.003),
            at(0.0, y, s * (d - 0.17) / 2.0),
        );
        k.add(
            0,
            wood,
            block([0.022, 0.09, d - 0.24], 0.003),
            at(s * (w - 0.17) / 2.0, y, 0.0),
        );
    }
}

pub fn round_table(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [1.1, 0.75, 1.1]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let r = w.min(d) / 2.0;
    let top = [
        [0.0, h - 0.034],
        [r - 0.03, h - 0.034],
        [r - 0.004, h - 0.022],
        [r, h - 0.010],
        [r - 0.006, h],
        [0.0, h],
    ];
    k.add(0, wood, turned(&top, 96), at(0.0, 0.0, 0.0));
    let foot = [
        [r * 0.55, 0.0],
        [r * 0.55, 0.018],
        [r * 0.40, 0.045],
        [r * 0.13, 0.085],
        [r * 0.09, h * 0.3],
        [r * 0.15, h * 0.48],
        [r * 0.09, h * 0.7],
        [r * 0.16, h * 0.92],
        [r * 0.3, h - 0.034],
    ];
    k.add(0, wood, turned_soft(&foot, None, 64), at(0.0, 0.0, 0.0));
}

/// A drawer that pulls out: its front at z = 0.
#[allow(clippy::too_many_arguments)]
fn drawer(k: &mut Kit, name: String, wood: usize, metal: usize, p: [f64; 3], [w, h, d]: [f64; 3]) {
    let g = k.group(name, 0, p);
    k.add(g, wood, block([w, h, 0.02], 0.004), at(0.0, 0.0, -0.01));
    let (t, tall, deep) = (0.012, h * 0.7, d - 0.03);
    for x in [-1.0, 1.0] {
        let side = block([t, tall, deep], 0.0);
        k.add(
            g,
            wood,
            side,
            at(x * (w / 2.0 - 0.02), -h * 0.08, -0.02 - deep / 2.0),
        );
    }
    let floor = block([w - 0.045, t, deep], 0.0);
    k.add(
        g,
        wood,
        floor,
        at(0.0, -h * 0.08 - tall / 2.0 + t / 2.0, -0.02 - deep / 2.0),
    );
    let back = block([w - 0.045, tall, t], 0.0);
    k.add(g, wood, back, at(0.0, -h * 0.08, -0.02 - deep));
    let half = (w * 0.16).min(0.075);
    let grip = [
        [-half, 0.0, 0.0],
        [-half, 0.0, 0.022],
        [half, 0.0, 0.022],
        [half, 0.0, 0.0],
    ];
    k.add(
        g,
        metal,
        pipe(&grip, 0.005, false, 10),
        at(0.0, h * 0.1, 0.0),
    );
}

pub fn desk(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [1.4, 0.75, 0.7]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let metal = k.paint(Paint::metal("metal", o.second.unwrap_or(STEEL), 0.3));
    k.add(0, wood, block([w, 0.03, d], 0.006), at(0.0, h - 0.015, 0.0));
    let side = (w * 0.3).min(0.42);
    let tall = h - 0.03;
    for x in [w / 2.0 - 0.03, w / 2.0 - side + 0.01, -w / 2.0 + 0.03] {
        k.add(
            0,
            wood,
            block([0.022, tall, d - 0.04], 0.002),
            at(x, tall / 2.0, 0.0),
        );
    }
    let x = w / 2.0 - side / 2.0 - 0.01;
    let inner = side - 0.045;
    k.add(
        0,
        wood,
        block([inner, tall - 0.06, 0.015], 0.0),
        at(x, tall / 2.0 + 0.03, -d / 2.0 + 0.04),
    );
    k.add(
        0,
        wood,
        block([w - 0.08, tall * 0.5, 0.018], 0.002),
        at(0.0, tall * 0.72, -d / 2.0 + 0.06),
    );
    k.add(
        0,
        wood,
        block([inner, 0.018, d - 0.06], 0.0),
        at(x, 0.05, 0.0),
    );
    let rows = [0.24, 0.24, 0.42];
    let mut y = tall - 0.005;
    for (i, share) in rows.iter().enumerate() {
        let high = share * (tall - 0.07) * 1.1;
        let size = [inner - 0.004, high - 0.006, d - 0.12];
        let p = [x, y - high / 2.0, d / 2.0 - 0.02];
        drawer(k, format!("drawer_{}", i + 1), wood, metal, p, size);
        y -= high;
    }
    notes
        .moves
        .push("`{}_drawer_1` to `_3` pull out along +Z".into());
}

pub fn cabinet(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [1.0, 0.85, 0.45]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let metal = k.paint(Paint::metal("metal", o.second.unwrap_or(STEEL), 0.3));
    let foot = 0.1;
    legs(k, wood, [w - 0.06, foot, d - 0.06], 0.045);
    carcass(k, wood, [w, h, d], foot);
    let (cols, rows) = (
        (w / 0.75).round().max(1.0),
        ((h - foot) / 0.25).round().max(1.0),
    );
    let (inw, inh) = ((w - 0.05) / cols, (h - foot - 0.05) / rows);
    let mut n = 0;
    for r in 0..rows as usize {
        for c in 0..cols as usize {
            n += 1;
            let x = -w / 2.0 + 0.025 + inw * (c as f64 + 0.5);
            let y = h - 0.025 - inh * (r as f64 + 0.5);
            let size = [inw - 0.006, inh - 0.006, d - 0.05];
            let name = format!("drawer_{n}");
            drawer(k, name, wood, metal, [x, y, d / 2.0], size);
        }
    }
    notes
        .moves
        .push(format!("`{{}}_drawer_1` to `_{n}` pull out along +Z"));
}

/// A box open to the front, `foot` above the floor.
fn carcass(k: &mut Kit, wood: usize, [w, h, d]: [f64; 3], foot: f64) {
    let t = 0.022;
    let mid = (h + foot) / 2.0;
    for x in [-1.0, 1.0] {
        let side = block([t, h - foot, d], 0.003);
        k.add(0, wood, side, at(x * (w - t) / 2.0, mid, 0.0));
    }
    for y in [foot + t / 2.0, h - t / 2.0] {
        k.add(0, wood, block([w, t, d + 0.004], 0.003), at(0.0, y, 0.0));
    }
    k.add(
        0,
        wood,
        block([w - t, h - foot - t, 0.01], 0.0),
        at(0.0, mid, -d / 2.0 + 0.006),
    );
}

pub fn wardrobe(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [1.2, 2.0, 0.6]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let metal = k.paint(Paint::metal("metal", o.second.unwrap_or(STEEL), 0.3));
    carcass(k, wood, [w, h, d], 0.06);
    k.add(
        0,
        wood,
        block([w - 0.06, 0.06, d - 0.06], 0.0),
        at(0.0, 0.03, -0.01),
    );
    k.add(
        0,
        wood,
        block([w - 0.044, 0.02, d - 0.03], 0.0),
        at(0.0, h * 0.85, 0.0),
    );
    let rail = rod(
        [-w / 2.0 + 0.02, h * 0.8, 0.0],
        [w / 2.0 - 0.02, h * 0.8, 0.0],
        0.012,
        16,
    );
    k.add(0, metal, rail, at(0.0, 0.0, 0.0));
    let tall = h - 0.06 - 0.012;
    for (name, s) in [("door_l", 1.0), ("door_r", -1.0)] {
        let leaf = w / 2.0 - 0.003;
        let g = k.group(
            name,
            0,
            [s * (w / 2.0 - 0.002), 0.06 + 0.006 + tall / 2.0, d / 2.0],
        );
        // A frame round a sunk panel.
        let hole = rect(
            -leaf / 2.0 + 0.08,
            -tall / 2.0 + 0.09,
            leaf / 2.0 - 0.08,
            tall / 2.0 - 0.09,
        );
        let outer = rect(-leaf / 2.0, -tall / 2.0, leaf / 2.0, tall / 2.0);
        let x = -s * leaf / 2.0;
        k.add(
            g,
            wood,
            plate(&outer, &[hole], 0.024, 0.004),
            at(x, 0.0, 0.014),
        );
        let panel = block([leaf - 0.14, tall - 0.16, 0.01], 0.0);
        k.add(g, wood, panel, at(x, 0.0, 0.010));
        let grip = rod([0.0, -0.09, 0.0], [0.0, 0.09, 0.0], 0.007, 12);
        k.add(g, metal, grip, at(-s * (leaf - 0.04), 0.0, 0.052));
        for y in [-0.07, 0.07] {
            let pin = rod([0.0, y, 0.02], [0.0, y, 0.052], 0.004, 8);
            k.add(g, metal, pin, at(-s * (leaf - 0.04), 0.0, 0.0));
        }
    }
    notes
        .moves
        .push("`{}_door_l` opens by turning about Y to -100 degrees, `{}_door_r` to 100".into());
}

pub fn bookcase(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.9, 1.9, 0.3]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let books = k.paint(Paint::new("books", [1.0; 3], 0.7));
    let paper = k.paint(Paint::new("paper", [0.78, 0.73, 0.62], 0.95));
    carcass(k, wood, [w, h, d], 0.0);
    k.add(
        0,
        wood,
        block([w - 0.044, 0.07, 0.018], 0.0),
        at(0.0, 0.035, d / 2.0 - 0.02),
    );
    let rows = ((h - 0.1) / 0.36).round().max(1.0);
    let each = (h - 0.09) / rows;
    let covers: [[f32; 3]; 8] = [
        [0.30, 0.03, 0.03],
        [0.03, 0.09, 0.20],
        [0.05, 0.15, 0.07],
        [0.45, 0.28, 0.08],
        [0.55, 0.50, 0.42],
        [0.10, 0.05, 0.04],
        [0.05, 0.05, 0.06],
        [0.35, 0.13, 0.05],
    ];
    for r in 0..rows as usize {
        let y = 0.07 + each * r as f64;
        k.add(
            0,
            wood,
            block([w - 0.044, 0.02, d - 0.02], 0.002),
            at(0.0, y + 0.01, 0.0),
        );
        let y = y + 0.02;
        let (mut x, end) = (-w / 2.0 + 0.026, w / 2.0 - 0.03);
        let mut i = 0;
        let room = each - 0.05;
        // Some of a shelf stays free.
        let full = end - (end - x) * 0.45 * k.chance(r as i64, 1).powi(2);
        while x < full {
            i += 1;
            let c = |b| k.chance(r as i64 * 100 + i, b);
            let thick = 0.016 + 0.03 * c(2);
            let tall = room * (0.68 + 0.3 * c(3));
            let deep = (d * (0.55 + 0.2 * c(4))).min(d - 0.05);
            if x + thick > end {
                break;
            }
            let color = covers[(c(5) * 7.99) as usize].map(|v| v * (0.7 + 0.6 * c(6) as f32));
            // The last ones lean against the rest.
            let lean = if x + thick * 2.0 > full && full < end - 0.08 {
                9.0
            } else {
                0.0
            };
            let place = put(
                [
                    x + thick / 2.0 + lean * 0.0025,
                    y + tall / 2.0,
                    d / 2.0 - 0.03 - deep / 2.0,
                ],
                [0.0, 0.0, lean],
            );
            k.add_colored(0, books, cover([thick, tall, deep]), place, Some(color));
            let pages = block([thick - 0.005, tall - 0.008, deep - 0.006], 0.0);
            k.add(0, paper, pages, place);
            x += thick + 0.0015;
        }
    }
}

/// The two boards and the spine of a book.
fn cover([w, h, d]: [f64; 3]) -> Mesh {
    let (a, b) = (w / 2.0, d / 2.0);
    let t = 0.0022;
    let line = [
        [-a, -b],
        [-a + t, -b],
        [-a + t, b - 0.003],
        [a - t, b - 0.003],
        [a - t, -b],
        [a, -b],
        [a, b - 0.002],
        [a * 0.6, b],
        [-a * 0.6, b],
        [-a, b - 0.002],
    ];
    engine3d_geometry::extrude::onto(plate(&line, &[], h, 0.0), 1)
}

pub fn bed(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [1.6, 1.0, 2.1]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let white = k.paint(Paint::cloth("linen", [0.80, 0.79, 0.76]));
    let cover = k.paint(Paint::cloth(
        "cover",
        o.second.unwrap_or([0.18, 0.27, 0.36]),
    ));
    let (rail, low) = (0.2, 0.14);
    let z = d / 2.0;
    k.add(
        0,
        wood,
        block([w, h - 0.05, 0.05], 0.015),
        at(0.0, (h + 0.05) / 2.0, -z + 0.025),
    );
    k.add(
        0,
        wood,
        block([w, rail + 0.04, 0.04], 0.01),
        at(0.0, low + rail / 2.0 + 0.02, z - 0.02),
    );
    for x in [-1.0, 1.0] {
        let side = block([0.035, rail, d - 0.06], 0.006);
        k.add(
            0,
            wood,
            side,
            at(x * (w - 0.035) / 2.0, low + rail / 2.0, 0.0),
        );
        for (s, tall) in [(-1.0, 0.3), (1.0, low + 0.1)] {
            let leg = wedge([0.07, tall, 0.06], 0.008, [1.0; 2], [0.7; 2]);
            k.add(
                0,
                wood,
                leg,
                at(x * (w / 2.0 - 0.05), tall / 2.0, s * (z - 0.05)),
            );
        }
    }
    let (mw, ml) = (w - 0.08, d - 0.11);
    let top = low + rail + 0.12;
    k.add(
        0,
        white,
        block([mw, 0.24, ml], 0.06),
        at(0.0, top - 0.12, 0.0),
    );
    // The duvet: over the sides, folded back below the pillows.
    let long = ml * 0.72;
    let mut duvet = plump_sheet([mw + 0.05, 0.10, long], 0.17);
    for p in &mut duvet.positions {
        let wave = (p[0] * 7.0 + p[2] * 3.0).sin() * (p[2] * 5.5 - p[0] * 2.0).cos();
        if p[1] > 0.0 {
            p[1] += 0.012 * wave;
        }
    }
    let dz = z - 0.05 - long / 2.0;
    k.add(0, cover, duvet, at(0.0, top + 0.02, dz));
    let fold = plump_sheet([mw + 0.055, 0.075, 0.30], 0.17);
    k.add(0, white, fold, at(0.0, top + 0.062, dz - long / 2.0 + 0.13));
    let n = if w > 1.25 { 2 } else { 1 };
    for i in 0..n {
        let x = if n == 1 {
            0.0
        } else {
            (i as f64 - 0.5) * mw * 0.48
        };
        let p = cushion([(mw / n as f64 * 0.86).min(0.75), 0.17, 0.46], 0.75);
        k.add(
            0,
            white,
            p,
            put(
                [x, top + 0.085, -z + 0.32],
                [14.0, 4.0 * (i as f64 - 0.4), 0.0],
            ),
        );
    }
}

/// A thick sheet whose long sides hang down by `drop`.
fn plump_sheet([w, h, d]: [f64; 3], drop: f64) -> Mesh {
    let (n, m) = (28, 28);
    let r = 0.07;
    let flat = w / 2.0 - r;
    let quarter = r * std::f64::consts::FRAC_PI_2;
    let long = flat + quarter + drop;
    // Along the width as a line that bends over the edge of the bed.
    let line = |s: f64, off: f64| {
        let a = s.abs();
        let (x, y, nx, ny) = if a < flat {
            (a, 0.0, 0.0, 1.0)
        } else if a < flat + quarter {
            let t = (a - flat) / r;
            (flat + r * t.sin(), r * t.cos() - r, t.sin(), t.cos())
        } else {
            (w / 2.0, -r - (a - flat - quarter), 1.0, 0.0)
        };
        [s.signum() * (x + nx * off), y + ny * off]
    };
    let rings: Vec<Vec<glam::DVec3>> = (0..=m)
        .map(|i| {
            let v = i as f64 / m as f64 * 2.0 - 1.0;
            let puff = (1.0 - v.abs().powi(10)).max(0.0).sqrt();
            let mut ring = Vec::new();
            for (side, k) in (0..=n)
                .map(|k| (1.0, k))
                .chain((1..n).rev().map(|k| (0.0, k)))
            {
                let u = k as f64 / n as f64 * 2.0 - 1.0;
                let edge = (1.0 - u.abs().powi(14)).max(0.0).sqrt();
                let off = 0.004 + side * h * 0.6 * puff.max(0.12) * edge.max(0.12);
                let p = line(u * long, off);
                ring.push(glam::DVec3::new(p[0], p[1], v * d / 2.0));
            }
            ring
        })
        .collect();
    let mut m = loft(&rings, [0, 0], 1, |_, _| 0).remove(0);
    if m.volume() < 0.0 {
        m.faces.iter_mut().for_each(|f| f.indices.reverse());
    }
    m.faces
        .iter_mut()
        .for_each(|f| f.tag = Some("cloth".into()));
    m
}

/// Glow of a lamp's shade and bulb.
fn glow(o: &Look, by: f64) -> [f64; 3] {
    if o.lit {
        [1.0, 0.62, 0.30].map(|v| v * by)
    } else {
        [0.0; 3]
    }
}

fn shade_and_bulb(k: &mut Kit, o: &Look, notes: &mut Notes, r: f64, y: f64, tall: f64) {
    let c = o.color.unwrap_or([0.80, 0.72, 0.58]);
    let shade = k.paint(Paint {
        // Cloth lets warm light through best.
        emissive: if o.lit { [1.15, 0.55, 0.19] } else { [0.0; 3] },
        double_sided: true,
        gleam: o.lit.then_some(Gleam {
            from: y,
            to: y + tall,
            bulb: y + tall * 0.45,
            off: r * 0.8,
        }),
        ..Paint::cloth("shade", c)
    });
    let bulb = k.paint(Paint {
        emissive: glow(o, 9.0),
        ..Paint::new("bulb", [0.9, 0.88, 0.8], 0.3)
    });
    let profile = [[r, y], [r * 0.72, y + tall]];
    let s = engine3d_geometry::sweep::lathe(&profile, Some(0.003), false, 1, 64);
    k.add(0, shade, s.unwrap_or_default(), at(0.0, 0.0, 0.0));
    k.add(
        0,
        bulb,
        Mesh::uv_sphere(0.03, 24, 12),
        at(0.0, y + tall * 0.45, 0.0),
    );
    notes.light = Some(([0.0, y + tall * 0.45, 0.0], 700.0, 0.04));
}

pub fn table_lamp(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, _] = dims(o, [0.3, 0.48, 0.3]);
    let foot = Paint {
        coat: 0.8,
        ..Paint::new("foot", o.second.unwrap_or([0.08, 0.20, 0.22]), 0.35)
    };
    let foot = k.paint(foot);
    let r = w / 2.0;
    let body = [
        [r * 0.55, 0.0],
        [r * 0.55, h * 0.03],
        [r * 0.30, h * 0.07],
        [r * 0.62, h * 0.24],
        [r * 0.40, h * 0.42],
        [r * 0.10, h * 0.50],
        [r * 0.08, h * 0.70],
    ];
    k.add(0, foot, turned_soft(&body, None, 48), at(0.0, 0.0, 0.0));
    shade_and_bulb(k, o, notes, r, h * 0.56, h * 0.44);
}

pub fn floor_lamp(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, _] = dims(o, [0.44, 1.6, 0.44]);
    let metal = k.paint(Paint::metal(
        "metal",
        o.second.unwrap_or([0.62, 0.44, 0.20]),
        0.28,
    ));
    let r = w / 2.0;
    let foot = [
        [0.0, 0.0],
        [r * 0.7, 0.0],
        [r * 0.7, 0.012],
        [r * 0.6, 0.022],
        [0.0, 0.026],
    ];
    k.add(0, metal, turned(&foot, 64), at(0.0, 0.0, 0.0));
    k.add(
        0,
        metal,
        rod([0.0, 0.02, 0.0], [0.0, h * 0.86, 0.0], 0.011, 20),
        at(0.0, 0.0, 0.0),
    );
    shade_and_bulb(k, o, notes, r, h - w * 0.62, w * 0.62);
}

pub fn street_lamp(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [_, h, reach] = dims(o, [0.4, 5.5, 1.5]);
    let metal = k.paint(Paint::metal(
        "metal",
        o.color.unwrap_or([0.09, 0.11, 0.11]),
        0.45,
    ));
    let glass = k.paint(Paint {
        emissive: glow(o, 14.0),
        ..Paint::new("glass", [0.85, 0.84, 0.78], 0.25)
    });
    let foot = [
        [0.17, 0.0],
        [0.17, 0.05],
        [0.12, 0.10],
        [0.105, 0.7],
        [0.075, 0.85],
        [0.065, h * 0.5],
        [0.045, h * 0.86],
    ];
    let post = engine3d_geometry::sweep::lathe(&foot, None, false, 1, 32).unwrap_or_default();
    k.add(0, metal, post, at(0.0, 0.0, 0.0));
    let arm = [
        [0.0, h * 0.85, 0.0],
        [0.0, h * 0.95, reach * 0.06],
        [0.0, h, reach * 0.35],
        [0.0, h, reach * 0.82],
    ];
    k.add(0, metal, pipe(&arm, 0.035, true, 16), at(0.0, 0.0, 0.0));
    k.add(
        0,
        metal,
        wedge([0.24, 0.10, 0.62], 0.035, [0.7, 0.85], [1.0; 2]),
        at(0.0, h - 0.01, reach),
    );
    k.add(
        0,
        glass,
        block([0.19, 0.03, 0.5], 0.012),
        at(0.0, h - 0.063, reach),
    );
    notes.light = Some(([0.0, h - 0.14, reach], 6000.0, 0.1));
}
