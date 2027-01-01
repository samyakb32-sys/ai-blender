//! What one rides, flies and camps with: bicycle, aeroplanes, helicopter, balloon, rocket, tent.

use std::f64::consts::{PI, TAU};

use crate::kit::*;
use crate::{Look, Notes};
use engine3d_geometry::noise::Pattern;
use engine3d_geometry::{sweep, Mesh};
use glam::{DMat4, DVec3};

const HERE: DMat4 = DMat4::IDENTITY;
const WHITE: [f64; 3] = [0.80, 0.81, 0.82];
const STEEL: [f64; 3] = [0.62, 0.63, 0.65];
const RUBBER: [f64; 3] = [0.018, 0.018, 0.02];
const PANE: [f64; 3] = [0.012, 0.016, 0.022];

/// Everything is made in its usual size and stretched from there.
fn fit(k: &mut Kit, notes: &mut Notes, o: &Look, usual: [f64; 3]) {
    let Some(size) = o.size else { return };
    let by = [0, 1, 2].map(|a| size[a] / usual[a]);
    let scale = |p: &mut [f64; 3]| (0..3).for_each(|a| p[a] *= by[a]);
    for g in &mut k.groups {
        g.at *= DVec3::from_array(by);
    }
    for m in k.solids.values_mut() {
        m.positions.iter_mut().for_each(scale);
    }
    notes.seats.iter_mut().for_each(scale);
    if let Some(l) = &mut notes.light {
        scale(&mut l.0);
    }
}

/// Turned the right side out.
fn outward(mut meshes: Vec<Mesh>) -> Vec<Mesh> {
    let volume: f64 = meshes
        .iter()
        .flat_map(|m| {
            m.faces.iter().flat_map(move |f| {
                let p = |i: u32| DVec3::from_array(m.positions[i as usize]);
                let a = p(f.indices[0]);
                f.indices[1..]
                    .windows(2)
                    .map(move |w| a.dot(p(w[0]).cross(p(w[1]))))
            })
        })
        .sum();
    if volume < 0.0 {
        for f in meshes.iter_mut().flat_map(|m| &mut m.faces) {
            f.indices.reverse();
        }
    }
    meshes
}

/// A body along Z through `[z, half width, half height, height of its middle]`, a smooth line
/// through them; `look(z, angle)` names the paint, angle 0 at the top and 1 at the bottom.
fn hull(
    shape: &[[f64; 4]],
    rows: usize,
    kinds: usize,
    look: impl Fn(f64, f64) -> usize,
) -> Vec<Mesh> {
    const AROUND: usize = 48;
    let of = |a: usize, z: f64| {
        let line: Vec<[f64; 2]> = shape.iter().map(|s| [s[0], s[a]]).collect();
        curve(&line, z)
    };
    let (from, to) = (shape[0][0], shape[shape.len() - 1][0]);
    // Closer at both ends, where it curves most.
    let z = |i: usize| {
        let t = i as f64 / rows as f64;
        from + (to - from) * (0.5 - 0.5 * (t * PI).cos())
    };
    let rings: Vec<Vec<DVec3>> = (0..=rows)
        .map(|i| {
            let (w, h, y) = (of(1, z(i)), of(2, z(i)), of(3, z(i)));
            (0..AROUND)
                .map(|j| {
                    let (s, c) = (j as f64 / AROUND as f64 * TAU).sin_cos();
                    DVec3::new(s * w, y + c * h, z(i))
                })
                .collect()
        })
        .collect();
    outward(loft(&rings, [0, 0], kinds, |i, j| {
        let a = (j as f64 + 0.5) / AROUND as f64 * 2.0;
        look((z(i) + z(i + 1)) / 2.0, a.min(2.0 - a))
    }))
}

/// A wing or a blade from `root` to `tip`, the middle of its front edge at both, `chords` deep
/// towards -Z and `thick` of that high; `up` is the way out of its upper side.
fn wing(root: DVec3, tip: DVec3, chords: [f64; 2], thick: f64, up: DVec3) -> Mesh {
    const HALF: usize = 12;
    let ring = |at: DVec3, chord: f64| -> Vec<DVec3> {
        (0..2 * HALF)
            .map(|i| {
                let a = i as f64 / HALF as f64 * PI;
                let t = 0.5 - 0.5 * a.cos();
                // Blunt in front, sharp behind.
                let h = thick * chord * 1.48 * t.sqrt() * (1.0 - t) * (1.0 + 0.45 * t);
                let side = if i <= HALF { 1.0 } else { -0.6 };
                at - DVec3::Z * (chord * t) + up * (h * side)
            })
            .collect()
    };
    let end = tip + (tip - root).normalize_or_zero() * (thick * chords[1] * 0.4);
    let back = DVec3::Z * (chords[1] * 0.12);
    let rings = [
        ring(root, chords[0]),
        ring(tip, chords[1]),
        ring(end - back, chords[1] * 0.72),
    ];
    outward(loft(&rings, [0, 0], 1, |_, _| 0)).remove(0)
}

/// A ring about the X axis.
fn hoop(radius: f64, thick: f64) -> (Mesh, DMat4) {
    (
        Mesh::torus(radius, thick, 72, 14),
        put([0.0; 3], [0.0, 0.0, 90.0]),
    )
}

/// A disc about the X axis.
fn disc(radius: f64, wide: f64, x: f64) -> (Mesh, DMat4) {
    (
        Mesh::cylinder(radius, wide, 32),
        put([x, 0.0, 0.0], [0.0, 0.0, 90.0]),
    )
}

fn glossy(name: &'static str, c: [f64; 3]) -> Paint {
    Paint {
        coat: 1.0,
        ..Paint::new(name, c, 0.35)
    }
}

pub fn bicycle(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let frame = k.paint(glossy("frame", o.color.unwrap_or([0.02, 0.16, 0.20])));
    let leather = k.paint(Paint::new(
        "saddle",
        o.second.unwrap_or([0.16, 0.06, 0.025]),
        0.5,
    ));
    let chrome = k.paint(Paint::metal("chrome", STEEL, 0.2));
    let tyre = k.paint(Paint::new("tyre", RUBBER, 0.8));
    let (r, front, back) = (0.34, 0.53, -0.52);
    let foot = [0.0, 0.29, -0.09];
    let seat = [0.0, 0.80, -0.24];
    let (top, low) = ([0.0, 0.84, 0.335], [0.0, 0.70, 0.385]);
    // The handlebars, the fork and the front wheel turn together, about the leaning steering tube.
    let steer = k.group("steering", 0, low);
    let from = |p: [f64; 3]| [p[0] - low[0], p[1] - low[1], p[2] - low[2]];
    for (name, parent, z) in [("wheel_front", steer, front), ("wheel_back", 0, back)] {
        let at = if parent == 0 {
            [0.0, r, z]
        } else {
            from([0.0, r, z])
        };
        let g = k.group(name, parent, at);
        let (m, p) = hoop(r - 0.019, 0.019);
        k.add(g, tyre, m, p);
        let (m, p) = hoop(r - 0.043, 0.011);
        k.add(g, chrome, m, p);
        let (m, p) = disc(0.017, 0.085, 0.0);
        k.add(g, chrome, m, p);
        for i in 0..28 {
            let a = f64::from(i) / 28.0 * TAU;
            let side = if i % 2 == 0 { 0.03 } else { -0.03 };
            let b = a + if i % 4 < 2 { 0.5 } else { -0.5 };
            let hub = [side, 0.016 * b.cos(), 0.016 * b.sin()];
            let rim = [0.0, (r - 0.05) * a.cos(), (r - 0.05) * a.sin()];
            k.add(g, chrome, rod(hub, rim, 0.0012, 5), HERE);
        }
        if parent == 0 {
            let (m, p) = disc(0.035, 0.006, 0.045);
            k.add(g, chrome, m, p);
        }
    }
    let tube = |k: &mut Kit, a: [f64; 3], b: [f64; 3], r: f64| {
        k.add(0, frame, rod(a, b, r, 16), HERE);
    };
    tube(k, foot, seat, 0.0145);
    tube(k, foot, low, 0.0165);
    tube(k, [0.0, 0.775, -0.232], [0.0, 0.805, 0.35], 0.014);
    tube(k, low, top, 0.02);
    let (m, p) = disc(0.022, 0.07, 0.0);
    k.add(0, frame, m, at(foot[0], foot[1], foot[2]) * p);
    for s in [-1.0, 1.0] {
        let axle = [s * 0.055, r, back];
        tube(k, [s * 0.02, foot[1], foot[2]], axle, 0.0085);
        tube(k, [s * 0.016, 0.76, -0.228], axle, 0.007);
        let fork = [
            [s * 0.03, 0.0, 0.0],
            [s * 0.05, -0.08, 0.03],
            from([s * 0.05, r, front]),
        ];
        k.add(steer, frame, pipe(&fork, 0.0095, true, 12), HERE);
    }
    k.add(
        steer,
        frame,
        rod([-0.045, 0.0, 0.0], [0.045, 0.0, 0.0], 0.013, 12),
        HERE,
    );
    // Handlebars with their stem, grips and brake levers.
    let head = from([0.0, 0.93, 0.31]);
    k.add(steer, chrome, rod(from(top), head, 0.0125, 12), HERE);
    let clamp = [0.0, head[1] + 0.02, head[2] + 0.05];
    k.add(steer, chrome, rod(head, clamp, 0.012, 12), HERE);
    for s in [-1.0, 1.0] {
        let p = |x: f64, y: f64, z: f64| [s * x, clamp[1] + y, clamp[2] + z];
        let bar = [
            p(0.0, 0.0, 0.0),
            p(0.1, 0.005, 0.0),
            p(0.2, 0.04, -0.03),
            p(0.29, 0.05, -0.12),
        ];
        k.add(steer, chrome, pipe(&bar, 0.011, true, 12), HERE);
        let grip = [p(0.222, 0.045, -0.05), p(0.292, 0.05, -0.125)];
        k.add(steer, leather, rod(grip[0], grip[1], 0.0165, 14), HERE);
        let lever = [
            p(0.19, 0.03, -0.01),
            p(0.23, 0.01, -0.02),
            p(0.275, 0.015, -0.08),
        ];
        k.add(steer, chrome, pipe(&lever, 0.0045, true, 8), HERE);
    }
    k.add(0, chrome, rod(seat, [0.0, 0.93, -0.275], 0.012, 12), HERE);
    // Wide behind, a nose in front.
    let saddle = hull(
        &[
            [-0.14, 0.03, 0.01, 0.955],
            [-0.115, 0.075, 0.026, 0.955],
            [-0.05, 0.068, 0.026, 0.95],
            [0.05, 0.026, 0.022, 0.948],
            [0.125, 0.017, 0.016, 0.948],
            [0.14, 0.004, 0.005, 0.946],
        ],
        24,
        1,
        |_, _| 0,
    );
    for m in saddle {
        k.add(0, leather, m, at(0.0, 0.0, -0.27));
    }
    let crank = k.group("pedals", 0, foot);
    let (m, p) = disc(0.088, 0.004, 0.045);
    k.add(crank, chrome, m, p);
    for s in [-1.0, 1.0] {
        let end = [s * 0.07, -s * 0.02, s * 0.168];
        k.add(
            crank,
            chrome,
            rod([s * 0.055, 0.0, 0.0], end, 0.0085, 10),
            HERE,
        );
        k.add(
            crank,
            tyre,
            block([0.09, 0.02, 0.065], 0.006),
            at(s * 0.115, end[1], end[2]),
        );
    }
    for s in [-1.0, 1.0] {
        let a = [0.045, foot[1] + s * 0.088, foot[2]];
        k.add(
            0,
            tyre,
            rod(a, [0.045, r + s * 0.035, back], 0.0035, 6),
            HERE,
        );
    }
    notes.seats.push([0.0, 0.975, -0.3]);
    notes.moves.push(
        "move it with node.move, `wheels`: [\"{}_wheel_*\"] (the bar steers by itself), then put somebody on it with character.ride; `{}_steering` turns about Y, `{}_pedals` about X; \
         it has no stand: it keeps upright by itself"
            .into(),
    );
    fit(k, notes, o, [0.6, 1.0, 1.75]);
}

/// Wheels below an aeroplane, `n` side by side.
fn gear(k: &mut Kit, [metal, tyre]: [usize; 2], top: [f64; 3], r: f64, n: usize) {
    let [x, y, z] = top;
    k.add(0, metal, rod([x, y, z], [x, r, z], r * 0.22, 12), HERE);
    for i in 0..n {
        let dx = (i as f64 - (n as f64 - 1.0) / 2.0) * r * 1.1;
        let soft = [
            [0.0, -r * 0.3],
            [r * 0.82, -r * 0.3],
            [r * 0.97, -r * 0.16],
            [r, 0.0],
            [r * 0.97, r * 0.16],
            [r * 0.82, r * 0.3],
            [0.0, r * 0.3],
        ];
        let place = put([x + dx, r, z], [0.0, 0.0, 90.0]);
        k.add(0, tyre, turned(&soft, 32), place);
        k.add(0, metal, Mesh::cylinder(r * 0.5, r * 0.64, 24), place);
    }
}

pub fn airplane(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let skin = k.paint(glossy("body", o.color.unwrap_or(WHITE)));
    let tail = k.paint(glossy("tail", o.second.unwrap_or([0.01, 0.07, 0.30])));
    let pane = k.paint(Paint {
        emissive: if o.lit { [1.6, 1.15, 0.6] } else { [0.0; 3] },
        ..Paint::new("windows", PANE, 0.08)
    });
    let front = k.paint(Paint::new("cockpit", PANE, 0.08));
    let wings = k.paint(Paint::new("wings", [0.55, 0.57, 0.59], 0.4));
    let metal = k.paint(Paint::metal("metal", STEEL, 0.3));
    let tyre = k.paint(Paint::new("tyre", RUBBER, 0.8));
    let dark = k.paint(Paint::metal("fan", [0.10, 0.10, 0.11], 0.4));
    let mid = 3.7;
    let body = hull(
        &[
            [-18.4, 0.10, 0.12, 5.0],
            [-15.0, 0.80, 0.86, 4.62],
            [-10.0, 1.60, 1.66, 4.0],
            [-6.0, 1.93, 1.98, 3.74],
            [0.0, 1.95, 2.0, mid],
            [13.0, 1.95, 2.0, mid],
            [15.6, 1.68, 1.72, 3.56],
            [17.3, 1.02, 1.02, 3.28],
            [18.1, 0.50, 0.48, 3.12],
            [18.4, 0.05, 0.05, 3.08],
        ],
        90,
        2,
        |z, a| usize::from((15.75..16.75).contains(&z) && (0.17..0.40).contains(&a)),
    );
    for (m, p) in body.into_iter().zip([skin, front]) {
        k.add(0, p, m, HERE);
    }
    for s in [-1.0, 1.0] {
        for i in 0..38 {
            let z = 12.2 - 0.56 * f64::from(i);
            // Doors stand between them.
            if (10..12).contains(&i) {
                continue;
            }
            let x = s * if z < -6.0 {
                1.93 - (-6.0 - z) * 0.045
            } else {
                1.935
            };
            k.add(
                0,
                pane,
                soft_block([0.05, 0.36, 0.24], 0.1, 2),
                at(x, 4.15, z),
            );
        }
        for z in [13.4, 6.3, -9.2] {
            let x = s * if z < -6.0 { 1.72 } else { 1.90 };
            k.add(
                0,
                wings,
                block([0.09, 1.75, 0.05], 0.01),
                at(x, 3.95, z - 0.45),
            );
            k.add(
                0,
                wings,
                block([0.09, 1.75, 0.05], 0.01),
                at(x, 3.95, z + 0.45),
            );
        }
        let (root, tip) = (
            DVec3::new(s * 0.9, 2.5, 5.0),
            DVec3::new(s * 16.6, 4.1, -3.9),
        );
        k.add(0, wings, wing(root, tip, [7.2, 1.6], 0.12, DVec3::Y), HERE);
        let up = tip + DVec3::new(s * 0.5, 1.9, -1.5);
        let out = DVec3::new(-s, 0.2, 0.0).normalize();
        k.add(
            0,
            tail,
            wing(tip - DVec3::Y * 0.05, up, [1.5, 0.7], 0.09, out),
            HERE,
        );
        let (root, tip) = (
            DVec3::new(s * 0.4, 5.0, -13.4),
            DVec3::new(s * 6.2, 5.6, -17.0),
        );
        k.add(0, wings, wing(root, tip, [3.6, 1.5], 0.10, DVec3::Y), HERE);
        // The engine hangs in front of the wing.
        let place = put([s * 5.6, 1.75, 3.6], [90.0, 0.0, 0.0]);
        let shell = [
            [0.78, 1.55],
            [0.92, 1.85],
            [1.02, 1.80],
            [1.10, 1.4],
            [1.12, 0.4],
            [0.98, -1.2],
            [0.80, -1.9],
            [0.76, -1.9],
            [0.76, 1.2],
            [0.78, 1.55],
        ];
        k.add(0, skin, turned(&shell, 48), place);
        let core = [
            [0.0, -2.7],
            [0.12, -2.6],
            [0.5, -1.7],
            [0.6, -0.5],
            [0.6, 0.6],
            [0.0, 0.7],
        ];
        k.add(0, metal, turned(&core, 32), place);
        k.add(
            0,
            wings,
            block([0.22, 0.9, 3.0], 0.08),
            at(s * 5.6, 2.75, 2.5),
        );
        let name = if s > 0.0 { "fan_left" } else { "fan_right" };
        let fan = k.group(name, 0, [s * 5.6, 1.75, 4.75]);
        let cone = [[0.0, 0.45], [0.16, 0.2], [0.24, 0.0], [0.0, -0.05]];
        k.add(
            fan,
            metal,
            turned(&cone, 24),
            put([0.0; 3], [90.0, 0.0, 0.0]),
        );
        for i in 0..22 {
            let turn = put([0.0; 3], [0.0, 0.0, f64::from(i) * 360.0 / 22.0]);
            let blade = put([0.0, 0.47, 0.0], [0.0, 48.0, 0.0]);
            k.add(fan, dark, block([0.22, 0.58, 0.02], 0.008), turn * blade);
        }
        gear(k, [metal, tyre], [s * 2.6, 2.6, -1.2], 0.55, 2);
    }
    gear(k, [metal, tyre], [0.0, 2.1, 13.2], 0.4, 2);
    let (root, tip) = (DVec3::new(0.0, 5.0, -11.3), DVec3::new(0.0, 11.5, -16.4));
    k.add(0, tail, wing(root, tip, [5.6, 2.1], 0.09, DVec3::X), HERE);
    notes.moves.push(
        "fly it with node.move (`at` is the ground below its wheels); `{}_fan_left` and `{}_fan_right` turn about Z"
            .into(),
    );
    fit(k, notes, o, [34.2, 11.6, 36.9]);
}

pub fn small_plane(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let skin = k.paint(glossy("body", o.color.unwrap_or(WHITE)));
    let trim = k.paint(glossy("trim", o.second.unwrap_or([0.42, 0.015, 0.02])));
    let pane = k.paint(Paint {
        coat: 1.0,
        ..Paint::new("windows", [0.02, 0.03, 0.04], 0.05)
    });
    let metal = k.paint(Paint::metal("metal", STEEL, 0.25));
    let tyre = k.paint(Paint::new("tyre", RUBBER, 0.8));
    let body = hull(
        &[
            [-4.3, 0.05, 0.12, 1.62],
            [-3.0, 0.22, 0.30, 1.52],
            [-1.2, 0.50, 0.58, 1.42],
            [-0.3, 0.58, 0.72, 1.44],
            [0.7, 0.58, 0.72, 1.44],
            [1.25, 0.55, 0.52, 1.26],
            [2.5, 0.46, 0.42, 1.20],
            [2.95, 0.30, 0.28, 1.20],
            [3.0, 0.05, 0.05, 1.20],
        ],
        80,
        3,
        |z, a| {
            // The windscreen, the side windows with posts between them, and a stripe below.
            let side = (0.17..0.46).contains(&a) && (-0.75..0.62).contains(&z);
            let post = (-0.12..0.0).contains(&z);
            let screen = (0.68..1.22).contains(&z) && a < 0.45;
            if (side && !post) || screen {
                1
            } else if (0.5..0.6).contains(&a) {
                2
            } else {
                0
            }
        },
    );
    for (m, p) in body.into_iter().zip([skin, pane, trim]) {
        k.add(0, p, m, HERE);
    }
    for s in [-1.0, 1.0] {
        let (root, tip) = (
            DVec3::new(s * 0.02, 2.16, 0.95),
            DVec3::new(s * 5.35, 2.32, 0.78),
        );
        k.add(0, skin, wing(root, tip, [1.6, 1.15], 0.13, DVec3::Y), HERE);
        let (a, b) = (
            root + (tip - root) * 0.94,
            tip + DVec3::new(s * 0.01, 0.0, 0.012),
        );
        k.add(0, trim, wing(a, b, [1.2, 1.18], 0.137, DVec3::Y), HERE);
        let brace = [[s * 0.53, 1.05, 0.35], [s * 2.6, 2.2, 0.35]];
        k.add(0, skin, rod(brace[0], brace[1], 0.035, 12), HERE);
        let (root, tip) = (
            DVec3::new(s * 0.05, 1.62, -3.3),
            DVec3::new(s * 1.7, 1.66, -3.55),
        );
        k.add(0, skin, wing(root, tip, [1.0, 0.68], 0.1, DVec3::Y), HERE);
        let leg = [
            [s * 0.45, 0.95, -0.1],
            [s * 0.95, 0.5, -0.12],
            [s * 1.15, 0.2, -0.12],
        ];
        k.add(0, metal, pipe(&leg, 0.035, true, 10), HERE);
        gear(k, [metal, tyre], [s * 1.22, 0.24, -0.12], 0.2, 1);
    }
    gear(k, [metal, tyre], [0.0, 0.9, 2.1], 0.18, 1);
    let (root, tip) = (DVec3::new(0.0, 1.68, -2.7), DVec3::new(0.0, 2.72, -3.75));
    k.add(0, trim, wing(root, tip, [1.55, 0.72], 0.1, DVec3::X), HERE);
    let g = k.group("propeller", 0, [0.0, 1.2, 3.03]);
    let cone = [
        [0.0, 0.30],
        [0.08, 0.24],
        [0.15, 0.1],
        [0.17, 0.0],
        [0.0, -0.03],
    ];
    k.add(
        g,
        trim,
        turned_soft(&cone, None, 32),
        put([0.0; 3], [90.0, 0.0, 0.0]),
    );
    for turn in [0.0, 180.0] {
        let root = DVec3::new(-0.05, 0.08, 0.06);
        let m = wing(
            root,
            DVec3::new(-0.05, 0.92, 0.06),
            [0.15, 0.1],
            0.16,
            DVec3::X,
        );
        // Set at an angle, as a screw.
        let twist = put([0.0; 3], [0.0, 0.0, turn]) * put([0.0; 3], [0.0, 62.0, 0.0]);
        k.add(g, metal, m, twist);
    }
    notes.moves.push(
        "fly it with node.move; `{}_propeller` turns about Z (motion.formula or track.set rotation)"
            .into(),
    );
    fit(k, notes, o, [10.9, 2.75, 7.6]);
}

pub fn helicopter(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let skin = k.paint(glossy("body", o.color.unwrap_or([0.50, 0.02, 0.015])));
    let trim = k.paint(glossy("trim", o.second.unwrap_or(WHITE)));
    let pane = k.paint(Paint {
        coat: 1.0,
        ..Paint::new("windows", [0.02, 0.028, 0.036], 0.05)
    });
    let metal = k.paint(Paint::metal("metal", STEEL, 0.3));
    let dark = k.paint(Paint::new("blades", [0.03, 0.03, 0.033], 0.5));
    let body = hull(
        &[
            [-2.1, 0.16, 0.18, 1.72],
            [-1.5, 0.42, 0.48, 1.56],
            [-0.8, 0.72, 0.78, 1.40],
            [0.2, 0.82, 0.88, 1.34],
            [1.2, 0.78, 0.80, 1.24],
            [1.9, 0.56, 0.56, 1.08],
            [2.3, 0.26, 0.26, 0.96],
            [2.4, 0.03, 0.03, 0.94],
        ],
        72,
        3,
        |z, a| {
            let bubble = z > 0.95 && a < 0.62 && !(z < 1.04 || (a < 0.022 && z < 2.1));
            let side = (-0.55..0.82).contains(&z) && (0.24..0.56).contains(&a);
            if bubble || (side && !(0.08..0.2).contains(&z)) {
                1
            } else if (0.66..0.74).contains(&a) {
                2
            } else {
                0
            }
        },
    );
    for (m, p) in body.into_iter().zip([skin, pane, trim]) {
        k.add(0, p, m, HERE);
    }
    let boom = sweep::tube(
        &[[0.0, 1.72, -1.9], [0.0, 1.86, -4.0], [0.0, 1.98, -6.1]],
        &[0.19, 0.13, 0.08],
        true,
        6,
        24,
        true,
    );
    k.add(0, skin, boom.map(|t| t.mesh).unwrap_or_default(), HERE);
    let (root, tip) = (DVec3::new(0.0, 1.5, -5.35), DVec3::new(0.0, 2.95, -6.0));
    k.add(0, trim, wing(root, tip, [0.85, 0.5], 0.1, DVec3::X), HERE);
    // Engine housing, mast and rotor.
    let housing = hull(
        &[
            [-1.7, 0.15, 0.10, 2.02],
            [-1.3, 0.34, 0.26, 2.10],
            [-0.2, 0.36, 0.28, 2.20],
            [0.5, 0.22, 0.14, 2.16],
            [0.7, 0.03, 0.03, 2.10],
        ],
        30,
        1,
        |_, _| 0,
    );
    for m in housing {
        k.add(0, trim, m, HERE);
    }
    k.add(
        0,
        metal,
        rod([0.0, 2.3, -0.1], [0.0, 2.95, -0.1], 0.06, 16),
        HERE,
    );
    let rotor = k.group("rotor", 0, [0.0, 2.95, -0.1]);
    k.add(rotor, metal, Mesh::cylinder(0.17, 0.12, 24), HERE);
    for i in 0..4 {
        let turn = put([0.0; 3], [0.0, 45.0 + 90.0 * f64::from(i), 0.0]);
        let (a, b) = (DVec3::new(0.35, 0.02, 0.1), DVec3::new(4.85, -0.05, 0.1));
        k.add(rotor, dark, wing(a, b, [0.27, 0.24], 0.1, DVec3::Y), turn);
        k.add(
            rotor,
            metal,
            rod([0.0, 0.0, 0.0], [0.5, 0.01, 0.0], 0.035, 10),
            turn,
        );
    }
    let small = k.group("tail_rotor", 0, [0.2, 2.0, -6.0]);
    k.add(
        small,
        metal,
        rod([-0.16, 0.0, 0.0], [0.05, 0.0, 0.0], 0.03, 10),
        HERE,
    );
    for turn in [0.0, 180.0] {
        let m = wing(
            DVec3::new(0.02, 0.05, 0.06),
            DVec3::new(0.02, 0.78, 0.06),
            [0.14, 0.12],
            0.12,
            DVec3::X,
        );
        k.add(small, dark, m, put([0.0; 3], [turn, 0.0, 0.0]));
    }
    for s in [-1.0, 1.0] {
        let skid = [
            [s * 1.0, 0.04, -1.7],
            [s * 1.0, 0.04, 0.0],
            [s * 1.0, 0.04, 1.6],
            [s * 1.0, 0.12, 1.95],
            [s * 1.0, 0.32, 2.15],
        ];
        k.add(0, metal, pipe(&skid, 0.04, true, 12), HERE);
        for z in [-0.9, 1.0] {
            let leg = [[s * 0.35, 0.58, z], [s * 0.8, 0.42, z], [s * 1.0, 0.05, z]];
            k.add(0, metal, pipe(&leg, 0.035, true, 10), HERE);
        }
        k.add(
            0,
            metal,
            rod([s * 0.755, 1.2, 0.0], [s * 0.86, 1.2, 0.0], 0.02, 8),
            HERE,
        );
    }
    notes
        .moves
        .push("`{}_rotor` turns about Y, `{}_tail_rotor` about X; fly it with node.move".into());
    fit(k, notes, o, [7.0, 3.05, 9.8]);
}

pub fn hot_air_balloon(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let glow = |c: [f64; 3]| if o.lit { shade(c, 0.35) } else { [0.0; 3] };
    let (a, b) = (
        o.color.unwrap_or([0.62, 0.03, 0.02]),
        o.second.unwrap_or([0.85, 0.42, 0.03]),
    );
    let cloth = |name, c| Paint {
        double_sided: true,
        emissive: glow(c),
        ..Paint::new(name, c, 0.55)
    };
    let first = k.paint(cloth("cloth", a));
    let second = k.paint(cloth("panels", b));
    let cane = k.paint(Paint {
        picture: Some(Picture {
            kind: Pattern::Bricks,
            colors: vec![[0.44, 0.26, 0.10], [0.33, 0.19, 0.07], [0.12, 0.06, 0.02]],
            repeat: 6,
            metres: [0.4, 0.4],
            bump: 0.01,
            grain: false,
        }),
        ..Paint::new("basket", [0.38, 0.22, 0.09], 0.75)
    });
    let leather = k.paint(Paint::new("rim", [0.10, 0.04, 0.015], 0.5));
    let metal = k.paint(Paint::metal("metal", STEEL, 0.3));
    let rope = k.paint(Paint::new("ropes", [0.10, 0.09, 0.08], 0.8));
    const GORES: usize = 20;
    const FINE: usize = 6;
    let wide = [
        [4.6, 1.3],
        [6.5, 2.75],
        [9.0, 4.75],
        [12.0, 6.5],
        [15.0, 7.3],
        [17.5, 6.95],
        [19.5, 5.6],
        [21.0, 3.4],
        [21.7, 1.5],
        [21.95, 0.02],
    ];
    let rows = 44;
    let n = GORES * FINE;
    let rings: Vec<Vec<DVec3>> = (0..=rows)
        .map(|i| {
            let t = f64::from(i) / f64::from(rows);
            let y = 4.6 + 17.35 * (t * PI / 2.0).sin();
            let r = curve(&wide, y);
            (0..n)
                .map(|j| {
                    // The cloth bulges between its seams.
                    let bulge = (j as f64 / FINE as f64 * PI).sin().abs();
                    let (s, c) = (j as f64 / n as f64 * TAU).sin_cos();
                    let r = r * (1.0 + 0.035 * bulge);
                    DVec3::new(r * s, y, r * c)
                })
                .collect()
        })
        .collect();
    let gores = outward(loft(&rings, [2, 1], 3, |i, j| {
        usize::from((j / FINE) % 2 == 1) ^ usize::from((18..24).contains(&i))
    }));
    for (m, p) in gores.into_iter().zip([first, second]) {
        k.add(0, p, m, HERE);
    }
    let (half, high) = (0.72, 1.15);
    for (size, p) in [
        ([1.5, 0.08, 1.5], [0.0, 0.04, 0.0]),
        ([1.5, high, 0.07], [0.0, high / 2.0, half]),
        ([1.5, high, 0.07], [0.0, high / 2.0, -half]),
        ([0.07, high, 1.5], [half, high / 2.0, 0.0]),
        ([0.07, high, 1.5], [-half, high / 2.0, 0.0]),
    ] {
        k.add(0, cane, block(size, 0.03), at(p[0], p[1], p[2]));
    }
    for s in [-1.0, 1.0] {
        let (along, across) = ([1.56, 0.12, 0.13], [0.13, 0.12, 1.56]);
        k.add(0, leather, block(along, 0.05), at(0.0, high, s * half));
        k.add(0, leather, block(across, 0.05), at(s * half, high, 0.0));
        for z in [-1.0, 1.0] {
            let pole = [[s * half, high, z * half], [s * 0.5, 2.35, z * 0.5]];
            k.add(0, leather, rod(pole[0], pole[1], 0.03, 10), HERE);
            for c in [-0.22, 0.22] {
                let a = (s * z).signum() * c + (s * 1.0f64).atan2(z);
                let end = [1.32 * a.sin(), 4.62, 1.32 * a.cos()];
                k.add(0, rope, rod(pole[1], end, 0.012, 6), HERE);
            }
        }
        k.add(
            0,
            metal,
            rod([s * 0.5, 2.35, -0.5], [s * 0.5, 2.35, 0.5], 0.025, 10),
            HERE,
        );
        k.add(
            0,
            metal,
            rod([-0.5, 2.35, s * 0.5], [0.5, 2.35, s * 0.5], 0.025, 10),
            HERE,
        );
        k.add(
            0,
            metal,
            rod([-0.5, 2.35, s * 0.15], [0.5, 2.35, s * 0.15], 0.02, 8),
            HERE,
        );
        let place = at(s * 0.17, 2.52, 0.0);
        k.add(0, metal, Mesh::cylinder(0.13, 0.34, 24), place);
        if o.lit {
            let fire = k.paint(Paint {
                emissive: [22.0, 9.0, 2.2],
                ..Paint::new("flame", [0.0; 3], 1.0)
            });
            let drop = [[0.0, 0.0], [0.1, 0.1], [0.13, 0.4], [0.08, 1.0], [0.0, 1.7]];
            k.add(
                0,
                fire,
                turned_soft(&drop, None, 20),
                at(s * 0.17, 2.7, 0.0),
            );
        }
    }
    if o.lit {
        notes.light = Some(([0.0, 4.2, 0.0], 60000.0, 0.3));
    }
    notes.moves.push(
        "let it rise and drift with node.move; `lit: true` burns its flame and lets the cloth glow"
            .into(),
    );
    fit(k, notes, o, [14.9, 22.0, 14.9]);
}

pub fn rocket(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let skin = k.paint(glossy("body", o.color.unwrap_or(WHITE)));
    let trim = k.paint(glossy("fins", o.second.unwrap_or([0.55, 0.025, 0.015])));
    let metal = k.paint(Paint::metal("metal", STEEL, 0.3));
    let dark = k.paint(Paint::metal("nozzle", [0.14, 0.13, 0.13], 0.45));
    let pane = k.paint(Paint {
        emissive: if o.lit { [1.8, 1.2, 0.6] } else { [0.0; 3] },
        ..Paint::new("windows", PANE, 0.06)
    });
    let shape = [
        [1.55, 0.78],
        [2.6, 1.12],
        [4.4, 1.34],
        [6.2, 1.30],
        [8.0, 1.02],
        [9.6, 0.60],
        [10.9, 0.18],
        [11.3, 0.0],
    ];
    let part = |from: f64, to: f64, more: f64| -> Vec<[f64; 2]> {
        (0..=24)
            .map(|i| {
                let y = from + (to - from) * f64::from(i) / 24.0;
                [(curve(&shape, y) + more).max(0.0), y]
            })
            .collect()
    };
    let mut body = vec![[0.0, 1.55]];
    body.extend(part(1.55, 8.3, 0.0));
    k.add(0, skin, turned(&body, 64), HERE);
    let mut nose = vec![[0.0, 8.28]];
    nose.extend(part(8.28, 11.3, 0.012));
    k.add(0, trim, turned(&nose, 64), HERE);
    k.add(
        0,
        metal,
        rod([0.0, 11.2, 0.0], [0.0, 12.0, 0.0], 0.03, 10),
        HERE,
    );
    for y in [2.7, 5.1] {
        let band = [
            [0.0, y],
            [curve(&shape, y) + 0.025, y],
            [curve(&shape, y + 0.16) + 0.025, y + 0.16],
            [0.0, y + 0.16],
        ];
        k.add(0, trim, turned(&band, 64), HERE);
    }
    let bell = [
        [0.30, 1.6],
        [0.34, 1.35],
        [0.52, 1.0],
        [0.66, 0.72],
        [0.62, 0.72],
        [0.48, 1.0],
        [0.0, 1.4],
    ];
    k.add(0, dark, turned(&bell, 48), HERE);
    for i in 0..3 {
        // A fin is also a leg.
        let fin = [
            [0.72, 1.7],
            [1.05, 2.9],
            [1.32, 2.5],
            [1.75, 1.55],
            [1.88, 0.5],
            [1.86, 0.0],
            [1.66, 0.0],
            [1.55, 0.6],
            [1.2, 1.25],
        ];
        let turn = put([0.0; 3], [0.0, 30.0 + 120.0 * f64::from(i), 0.0]);
        k.add(0, trim, plate(&fin, &[], 0.11, 0.035), turn);
    }
    for y in [6.5, 7.6] {
        let r = curve(&shape, y);
        let lean = ((curve(&shape, y - 0.1) - curve(&shape, y + 0.1)) / 0.2).atan();
        let place = put([0.0, y, r - 0.02], [90.0 - lean.to_degrees(), 0.0, 0.0]);
        let s = if y < 7.0 { 1.0 } else { 0.72 };
        let frame = [
            [0.0, -0.1],
            [0.36 * s, -0.1],
            [0.36 * s, 0.05],
            [0.27 * s, 0.07],
            [0.0, 0.03],
        ];
        k.add(0, metal, turned(&frame, 40), place);
        let glass = [
            [0.0, 0.0],
            [0.27 * s, 0.0],
            [0.27 * s, 0.05],
            [0.14 * s, 0.075],
            [0.0, 0.085],
        ];
        k.add(0, pane, turned(&glass, 40), place);
    }
    if o.lit {
        let fire = k.paint(Paint {
            emissive: [30.0, 13.0, 3.0],
            ..Paint::new("flame", [0.0; 3], 1.0)
        });
        let drop = [
            [0.0, 0.95],
            [0.45, 0.9],
            [0.55, 0.4],
            [0.36, -1.0],
            [0.12, -2.2],
            [0.0, -2.6],
        ];
        k.add(0, fire, turned_soft(&drop, None, 32), HERE);
        notes.light = Some(([0.0, -0.4, 0.0], 200_000.0, 0.5));
    }
    notes.moves.push(
        "lift it off with node.move or track.set; `lit: true` burns its engine, the flame reaches below its feet: start it above the ground"
            .into(),
    );
    fit(k, notes, o, [3.6, 12.0, 3.6]);
}

pub fn tent(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let c = o.color.unwrap_or([0.55, 0.16, 0.02]);
    let cloth = |name, c: [f64; 3]| Paint {
        double_sided: true,
        emissive: if o.lit { shade(c, 0.5) } else { [0.0; 3] },
        ..Paint::new(name, c, 0.75)
    };
    let skin = k.paint(cloth("cloth", c));
    let sheet = k.paint(cloth("groundsheet", o.second.unwrap_or([0.05, 0.07, 0.09])));
    let pole = k.paint(Paint::metal("poles", STEEL, 0.3));
    let rope = k.paint(Paint::new("ropes", [0.60, 0.58, 0.50], 0.8));
    let (w, h, d) = (1.0, 1.25, 1.15);
    // Each side sags a little between ridge and ground.
    let (nu, nv) = (20usize, 12usize);
    let side = |s: f64| {
        let mut m = Mesh::default();
        for i in 0..=nu {
            for j in 0..=nv {
                let (u, v) = (i as f64 / nu as f64 * 2.0 - 1.0, j as f64 / nv as f64);
                let sag = 0.07 * (v * PI).sin() * (1.0 - 0.6 * u * u);
                let ridge = 0.035 * (1.0 - u * u) * (1.0 - v);
                let (x, y) = (v * w - sag * h, (1.0 - v) * h - sag * w - ridge);
                m.positions.push([s * x, y, u * (d + 0.12 * (1.0 - v))]);
            }
        }
        for i in 0..nu {
            for j in 0..nv {
                let at = |i: usize, j: usize| (i * (nv + 1) + j) as u32;
                let mut quad = vec![at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)];
                if s > 0.0 {
                    quad.reverse();
                }
                m.faces.push(engine3d_geometry::Face {
                    indices: quad,
                    uvs: Vec::new(),
                    tag: None,
                });
            }
        }
        m
    };
    let wall = |points: &[[f64; 3]]| {
        let mut m = Mesh::default();
        m.positions.extend_from_slice(points);
        m.faces.push(engine3d_geometry::Face {
            indices: (0..points.len() as u32).collect(),
            uvs: Vec::new(),
            tag: None,
        });
        m
    };
    for s in [-1.0, 1.0] {
        k.add(0, skin, side(s), HERE);
        // The door's two halves are tied back.
        let flap = [
            [0.0, h - 0.02, d],
            [s * 0.16, h * 0.62, d + 0.03],
            [s * 0.47, h * 0.34, d + 0.05],
            [s * 0.44, 0.02, d + 0.01],
            [s * (w - 0.03), 0.02, d],
        ];
        for t in flap[1..].windows(2) {
            k.add(0, skin, wall(&[flap[0], t[0], t[1]]), HERE);
        }
        k.add(
            0,
            rope,
            rod(flap[2], [s * 0.53, h * 0.35, d + 0.06], 0.012, 8),
            HERE,
        );
        let z = s * (d + 0.02);
        k.add(
            0,
            pole,
            rod([0.0, 0.0, z], [0.0, h + 0.05, z], 0.014, 12),
            HERE,
        );
        let peg = [0.0, 0.02, s * (d + 0.75)];
        k.add(0, rope, rod([0.0, h, z], peg, 0.005, 6), HERE);
        k.add(
            0,
            pole,
            rod(
                [0.0, 0.09, peg[2] + s * 0.03],
                [0.0, -0.05, peg[2]],
                0.007,
                8,
            ),
            HERE,
        );
        for z in [-0.75, 0.0, 0.75] {
            let (a, b) = ([s * (w - 0.02), 0.05, z * d], [s * (w + 0.14), 0.02, z * d]);
            k.add(0, rope, rod(a, b, 0.005, 6), HERE);
            k.add(
                0,
                pole,
                rod([b[0] + s * 0.02, 0.07, b[2]], [b[0], -0.04, b[2]], 0.006, 8),
                HERE,
            );
        }
    }
    let back = [
        [-w + 0.03, 0.01, -d],
        [w - 0.03, 0.01, -d],
        [0.0, h - 0.02, -d],
    ];
    k.add(0, skin, wall(&back), HERE);
    k.add(
        0,
        sheet,
        block([2.0 * w - 0.06, 0.02, 2.0 * d], 0.006),
        at(0.0, 0.01, 0.0),
    );
    if o.lit {
        notes.light = Some(([0.0, h * 0.6, 0.0], 350.0, 0.05));
    }
    notes
        .moves
        .push("`lit: true` hangs a lamp in it that shines through the cloth".into());
    fit(k, notes, o, [2.3, 1.3, 3.85]);
}
