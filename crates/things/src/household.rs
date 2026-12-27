//! What stands about in kitchens, baths, cafés and streets: counters, machines, crockery, screens,
//! plants, books, fences.

use std::f64::consts::{PI, TAU};

use crate::kit::*;
use crate::{Look, Notes};
use engine3d_geometry::noise::Pattern;
use engine3d_geometry::{Face, Mesh};
use glam::{DMat4, DQuat, DVec3};

const WHITE: [f64; 3] = [0.82, 0.81, 0.78];
const STEEL: [f64; 3] = [0.60, 0.61, 0.62];
const OAK: [f64; 3] = [0.40, 0.23, 0.10];
const DARK: [f64; 3] = [0.02, 0.02, 0.022];
const LEAF: [f64; 3] = [0.045, 0.16, 0.035];

pub(crate) fn dims(o: &Look, usual: [f64; 3]) -> [f64; 3] {
    o.size.unwrap_or(usual)
}

fn glazed(name: &'static str, c: [f64; 3]) -> Paint {
    Paint {
        coat: 0.7,
        ..Paint::new(name, c, 0.35)
    }
}

pub(crate) fn clear(name: &'static str, c: [f64; 3]) -> Paint {
    Paint {
        transmission: 1.0,
        ..Paint::new(name, c, 0.02)
    }
}

/// A flat picture facing +Z, filled once by a texture.
pub(crate) fn sheet(k: &mut Kit, group: usize, paint: usize, [w, h]: [f64; 2], place: DMat4) {
    let (x, y) = (w / 2.0, h / 2.0);
    let m = Mesh {
        positions: vec![[-x, -y, 0.0], [x, -y, 0.0], [x, y, 0.0], [-x, y, 0.0]],
        faces: vec![Face {
            indices: vec![0, 1, 2, 3],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            tag: None,
        }],
        ..Mesh::default()
    };
    k.add_as_is(group, paint, m.transformed(&place));
}

pub(crate) fn screen(o: &Look) -> Paint {
    let on = if o.lit { [0.35, 0.55, 0.95] } else { [0.0; 3] };
    Paint {
        coat: 0.6,
        emissive: on,
        ..Paint::new("screen", o.second.unwrap_or([0.008, 0.009, 0.011]), 0.25)
    }
}

const SCREEN: &str =
    "a picture on its screen: material.update {id:\"{}_screen_mat\", base_color_texture, emissive_texture, emissive:[1,1,1]}";

/// A door hung at its left or right edge, `at` the middle of its front.
struct Door<'a> {
    name: &'a str,
    paint: usize,
    grip: usize,
    at: [f64; 3],
    size: [f64; 3],
    /// Hinges at -X.
    left: bool,
}

fn door(k: &mut Kit, d: &Door) {
    let [w, h, t] = d.size;
    let s = if d.left { 1.0 } else { -1.0 };
    let [x, y, z] = d.at;
    let g = k.group(d.name, 0, [x - s * w / 2.0, y, z - t]);
    k.add(
        g,
        d.paint,
        block(d.size, 0.004),
        at(s * w / 2.0, 0.0, t / 2.0),
    );
    let half = (h * 0.3).min(0.17);
    let gx = s * (w - (w * 0.12).min(0.05));
    let bar = [
        [gx, -half, t],
        [gx, -half, t + 0.03],
        [gx, half, t + 0.03],
        [gx, half, t],
    ];
    k.add(g, d.grip, pipe(&bar, 0.006, false, 10), DMat4::IDENTITY);
}

/// Opens towards the viewer.
fn opens(left: bool) -> &'static str {
    match left {
        true => "about Y to -90 degrees",
        false => "about Y to 90 degrees",
    }
}

fn stone(name: &'static str, c: [f64; 3]) -> Paint {
    Paint {
        coat: 0.4,
        picture: Some(Picture {
            kind: Pattern::Marble,
            colors: vec![shade(c, 1.1), shade(c, 0.75)],
            repeat: 2,
            metres: [1.4, 1.4],
            bump: 0.0,
            grain: false,
        }),
        ..Paint::new(name, c, 0.35)
    }
}

/// A bar or shop counter: guests stand at +Z.
pub fn counter(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [2.4, 1.05, 0.65]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or(OAK)));
    let top = k.paint(stone("top", o.second.unwrap_or([0.55, 0.53, 0.50])));
    let dark = k.paint(Paint::new("plinth", DARK, 0.6));
    let (slab, foot, over) = (0.04, 0.10, (d * 0.12).min(0.08));
    k.add(
        0,
        top,
        block([w, slab, d], 0.008),
        at(0.0, h - slab / 2.0, 0.0),
    );
    let (bw, bd) = (w - 0.04, d - over);
    k.add(
        0,
        dark,
        block([bw - 0.08, foot, bd - 0.12], 0.0),
        at(0.0, foot / 2.0, -over / 2.0),
    );
    let tall = h - slab - foot;
    k.add(
        0,
        wood,
        block([bw, tall, bd - 0.02], 0.004),
        at(0.0, foot + tall / 2.0, -over / 2.0 - 0.01),
    );
    // Upright boards on the side of the guests.
    let n = (bw / 0.11).round().max(2.0) as usize;
    let each = bw / n as f64;
    for i in 0..n {
        let x = -bw / 2.0 + each * (i as f64 + 0.5);
        let board = block([each - 0.006, tall, 0.018], 0.004);
        let z = -over / 2.0 + bd / 2.0 - 0.009;
        k.add(0, wood, board, at(x, foot + tall / 2.0, z));
    }
}

fn tap(k: &mut Kit, metal: usize, x: f64, y: f64, z: f64, big: f64) {
    let neck = [
        [x, y, z],
        [x, y + 0.20 * big, z],
        [x, y + 0.27 * big, z + 0.04 * big],
        [x, y + 0.27 * big, z + 0.12 * big],
        [x, y + 0.20 * big, z + 0.15 * big],
    ];
    k.add(
        0,
        metal,
        pipe(&neck, 0.011 * big, true, 14),
        DMat4::IDENTITY,
    );
    let foot = Mesh::cylinder(0.024 * big, 0.03 * big, 24);
    k.add(0, metal, foot, at(x, y + 0.015 * big, z));
    let lever = [
        [x + 0.01 * big, y + 0.05 * big, z],
        [x + 0.07 * big, y + 0.075 * big, z],
    ];
    k.add(
        0,
        metal,
        pipe(&lever, 0.006 * big, false, 10),
        DMat4::IDENTITY,
    );
}

/// Cupboards with a worktop, a sink and a hob; above them others on the wall, if it is that tall.
pub fn kitchen(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [2.4, 2.2, 0.62]);
    let front = k.paint(Paint {
        coat: 0.2,
        ..Paint::new("front", o.color.unwrap_or([0.30, 0.38, 0.34]), 0.5)
    });
    let top = k.paint(stone("top", o.second.unwrap_or([0.62, 0.60, 0.57])));
    let metal = k.paint(Paint::metal("metal", STEEL, 0.28));
    let dark = k.paint(Paint::new("plinth", DARK, 0.5));
    let hob = k.paint(Paint {
        coat: 1.0,
        ..Paint::new("hob", [0.012, 0.012, 0.014], 0.2)
    });
    let base = if h > 1.5 { 0.9 } else { h };
    let (slab, foot, t) = (0.038, 0.10, 0.02);
    let n = (w / 0.6).round().max(1.0) as usize;
    let each = w / n as f64;
    let z = d / 2.0 - 0.02;
    let sink = (n > 1).then(|| -w / 2.0 + each * 0.5 + each * f64::from(n > 3));
    // The worktop, open over the sink.
    let (sw, sd) = ((each * 0.78).min(0.5), d * 0.6);
    let hole = sink.map(|x| rect(x - sw / 2.0, -sd / 2.0, x + sw / 2.0, sd / 2.0));
    let slate = plate(
        &rect(-w / 2.0, -d / 2.0, w / 2.0, d / 2.0),
        &hole.into_iter().collect::<Vec<_>>(),
        slab,
        0.003,
    );
    k.add(
        0,
        top,
        slate,
        put([0.0, base - slab / 2.0, 0.0], [-90.0, 0.0, 0.0]),
    );
    if let Some(x) = sink {
        let deep = 0.17;
        let (y, s) = (base - 0.004, 0.006);
        for (size, p) in [
            ([sw, s, sd], [x, y - deep, 0.0]),
            ([s, deep, sd], [x - sw / 2.0, y - deep / 2.0, 0.0]),
            ([s, deep, sd], [x + sw / 2.0, y - deep / 2.0, 0.0]),
            ([sw, deep, s], [x, y - deep / 2.0, -sd / 2.0]),
            ([sw, deep, s], [x, y - deep / 2.0, sd / 2.0]),
        ] {
            k.add(0, metal, block(size, 0.0), at(p[0], p[1], p[2]));
        }
        tap(k, metal, x, base, -d * 0.39, 1.0);
        let x = -x;
        k.add(
            0,
            hob,
            block([each.min(0.6) * 0.96, 0.008, d * 0.8], 0.003),
            at(x, base + 0.002, 0.0),
        );
        for (a, b, r) in [
            (-1.0, 1.0, 0.09),
            (1.0, 1.0, 0.07),
            (-1.0, -1.0, 0.07),
            (1.0, -1.0, 0.09),
        ] {
            let ring = turned(
                &[[r - 0.003, 0.0], [r, 0.0], [r, 0.001], [r - 0.003, 0.001]],
                48,
            );
            k.add(
                0,
                metal,
                ring,
                at(x + a * each.min(0.6) * 0.23, base + 0.0055, b * d * 0.2),
            );
        }
    }
    k.add(
        0,
        dark,
        block([w, foot, d - 0.1], 0.0),
        at(0.0, foot / 2.0, -0.05),
    );
    // Open under the sink, so that it does not show through the bottom.
    let tall = base - slab - foot;
    for i in 0..=n {
        let x = (-w / 2.0 + each * i as f64).clamp(-w / 2.0 + 0.009, w / 2.0 - 0.009);
        k.add(
            0,
            front,
            block([0.018, tall, z + d / 2.0 - t], 0.0),
            at(x, foot + tall / 2.0, (z - t - d / 2.0) / 2.0),
        );
    }
    k.add(
        0,
        front,
        block([w, 0.018, z + d / 2.0 - t], 0.0),
        at(0.0, foot + 0.009, (z - t - d / 2.0) / 2.0),
    );
    k.add(
        0,
        front,
        block([w, tall, 0.01], 0.0),
        at(0.0, foot + tall / 2.0, -d / 2.0 + 0.005),
    );
    for i in 0..n {
        let x = -w / 2.0 + each * (i as f64 + 0.5);
        let left = i % 2 == 0;
        door(
            k,
            &Door {
                name: &format!("door_{}", i + 1),
                paint: front,
                grip: metal,
                at: [x, foot + tall / 2.0, z],
                size: [each - 0.006, tall - 0.006, t],
                left,
            },
        );
    }
    let mut last = n;
    if h > 1.5 {
        let high = (h - 1.45).max(0.2);
        let deep = d * 0.55;
        let y = h - high / 2.0;
        let back = -d / 2.0;
        k.add(
            0,
            front,
            block([w, high, deep - t], 0.0),
            at(0.0, y, back + (deep - t) / 2.0),
        );
        for i in 0..n {
            last += 1;
            let x = -w / 2.0 + each * (i as f64 + 0.5);
            door(
                k,
                &Door {
                    name: &format!("door_{last}"),
                    paint: front,
                    grip: metal,
                    at: [x, y, back + deep],
                    size: [each - 0.006, high - 0.006, t],
                    left: i % 2 == 0,
                },
            );
        }
    }
    notes.moves.push(format!(
        "worktop at y {base:.2}; `{{}}_door_1` to `_{last}` open by turning about Y, odd ones to -90 degrees, even ones to 90"
    ));
}

pub fn fridge(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.6, 1.85, 0.65]);
    let c = o.color.unwrap_or([0.62, 0.63, 0.64]);
    let body = k.paint(Paint {
        metallic: if o.color.is_some() { 0.0 } else { 0.6 },
        coat: 0.3,
        ..Paint::new("body", c, 0.35)
    });
    let metal = k.paint(Paint::metal("metal", o.second.unwrap_or(STEEL), 0.25));
    let inside = k.paint(Paint::new("inside", WHITE, 0.4));
    let dark = k.paint(Paint::new("dark", DARK, 0.6));
    let (t, leaf, foot) = (0.04, 0.05, 0.04);
    let deep = d - leaf - 0.006;
    let z = -d / 2.0 + deep / 2.0;
    let tall = h - foot;
    k.add(
        0,
        dark,
        block([w - 0.04, foot, deep - 0.04], 0.0),
        at(0.0, foot / 2.0, z),
    );
    for x in [-1.0, 1.0] {
        k.add(
            0,
            body,
            block([t, tall, deep], 0.006),
            at(x * (w - t) / 2.0, foot + tall / 2.0, z),
        );
    }
    let split = foot + tall * 0.34;
    for y in [foot + t / 2.0, split, h - t / 2.0] {
        k.add(0, body, block([w - 0.01, t, deep], 0.006), at(0.0, y, z));
    }
    k.add(
        0,
        inside,
        block([w - t, tall - 0.01, 0.02], 0.0),
        at(0.0, foot + tall / 2.0, -d / 2.0 + 0.012),
    );
    for i in 1..4 {
        let y = split + (h - split) * f64::from(i) / 4.0;
        k.add(
            0,
            inside,
            block([w - 2.0 * t, 0.008, deep - 0.08], 0.0),
            at(0.0, y, z - 0.02),
        );
    }
    for (name, y0, y1) in [("door_1", split, h), ("door_2", foot, split)] {
        door(
            k,
            &Door {
                name,
                paint: body,
                grip: metal,
                at: [0.0, (y0 + y1) / 2.0, d / 2.0],
                size: [w, y1 - y0 - 0.008, leaf],
                left: false,
            },
        );
    }
    notes.moves.push(format!(
        "`{{}}_door_1` (above) and `{{}}_door_2` open by turning {}",
        opens(false)
    ));
}

/// A cooker with an oven.
pub fn stove(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.6, 0.9, 0.6]);
    let body = k.paint(glazed("body", o.color.unwrap_or(WHITE)));
    let metal = k.paint(Paint::metal("metal", o.second.unwrap_or(STEEL), 0.3));
    let dark = k.paint(Paint::new("dark", DARK, 0.5));
    let window = k.paint(Paint {
        coat: 1.0,
        emissive: if o.lit { [0.9, 0.38, 0.1] } else { [0.0; 3] },
        ..Paint::new("window", [0.01, 0.01, 0.011], 0.2)
    });
    let foot = h * 0.05;
    let deep = d - 0.03;
    k.add(
        0,
        dark,
        block([w - 0.05, foot, deep - 0.06], 0.0),
        at(0.0, foot / 2.0, -0.02),
    );
    k.add(
        0,
        body,
        block([w, h - foot - 0.02, deep], 0.006),
        at(0.0, (h - 0.02 + foot) / 2.0, -0.015),
    );
    k.add(
        0,
        metal,
        block([w, 0.02, deep], 0.006),
        at(0.0, h - 0.028, -0.015),
    );
    for (x, z) in [(-1.0, 1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
        let (x, z) = (x * w * 0.23, z * d * 0.21 - 0.02);
        let r = w * 0.055;
        k.add(
            0,
            dark,
            turned(
                &[
                    [0.0, 0.0],
                    [r, 0.0],
                    [r, 0.008],
                    [r * 0.8, 0.011],
                    [0.0, 0.011],
                ],
                32,
            ),
            at(x, h - 0.018, z),
        );
        for a in 0..4 {
            let q = f64::from(a) * TAU / 4.0;
            let arm = [
                [x + q.cos() * r * 0.5, h - 0.004, z + q.sin() * r * 0.5],
                [x + q.cos() * r * 2.0, h - 0.004, z + q.sin() * r * 2.0],
                [x + q.cos() * r * 2.0, h - 0.02, z + q.sin() * r * 2.0],
            ];
            k.add(0, dark, pipe(&arm, 0.004, false, 8), DMat4::IDENTITY);
        }
    }
    let front = d / 2.0 - 0.03;
    for i in 0..5 {
        let x = (f64::from(i) - 2.0) * w * 0.17;
        let knob = Mesh::cylinder(w * 0.032, 0.024, 24);
        k.add(
            0,
            metal,
            knob,
            put([x, h * 0.885, front + 0.012], [90.0, 0.0, 0.0]),
        );
    }
    // The oven's door hangs at its lower edge.
    let (dh, y) = (h * 0.62, h * 0.17);
    let g = k.group("door", 0, [0.0, y, front]);
    k.add(
        g,
        body,
        plate(
            &rect(-w * 0.47, 0.0, w * 0.47, dh),
            &[rect(-w * 0.34, dh * 0.2, w * 0.34, dh * 0.72)],
            0.026,
            0.004,
        ),
        at(0.0, 0.0, 0.013),
    );
    k.add(
        g,
        window,
        block([w * 0.7, dh * 0.54, 0.012], 0.0),
        at(0.0, dh * 0.46, 0.014),
    );
    let bar = [
        [-w * 0.36, dh * 0.87, 0.026],
        [-w * 0.36, dh * 0.87, 0.055],
        [w * 0.36, dh * 0.87, 0.055],
        [w * 0.36, dh * 0.87, 0.026],
    ];
    k.add(g, metal, pipe(&bar, 0.008, false, 12), DMat4::IDENTITY);
    notes
        .moves
        .push("`{}_door` opens by turning about X to 90 degrees".into());
}

pub fn washing_machine(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.6, 0.85, 0.6]);
    let body = k.paint(glazed("body", o.color.unwrap_or(WHITE)));
    let metal = k.paint(Paint::metal("metal", o.second.unwrap_or(STEEL), 0.25));
    let dark = k.paint(Paint::new("dark", DARK, 0.4));
    let glass = k.paint(clear("glass", [0.95, 0.97, 0.98]));
    let deep = d - 0.05;
    let r = (w * 0.29).min(h * 0.24);
    let y = h * 0.46;
    let z = -0.025;
    let ring = |r: f64| -> Vec<[f64; 2]> {
        ring_places(48)
            .map(|a| [a.cos() * r, a.sin() * r])
            .collect()
    };
    let shell = plate(
        &rect(-w / 2.0, -h / 2.0, w / 2.0, h / 2.0),
        &[ring(r)
            .into_iter()
            .map(|p| [p[0], p[1] + y - h / 2.0])
            .collect()],
        0.03,
        0.006,
    );
    k.add(0, body, shell, at(0.0, h / 2.0, z + deep / 2.0 - 0.015));
    k.add(
        0,
        body,
        block([w, h, deep - 0.02], 0.008),
        at(0.0, h / 2.0, z - 0.012 - 0.17 * d),
    );
    // A drum to look into.
    let drum = [
        [r * 1.0, 0.0],
        [r * 1.0, -0.12 * d],
        [r * 0.97, -0.14 * d],
        [0.0, -0.14 * d],
        [0.0, -0.15 * d],
        [r * 1.03, -0.15 * d],
        [r * 1.03, 0.0],
    ];
    let drum: Vec<[f64; 2]> = drum.iter().rev().map(|p| [p[0], p[1]]).collect();
    k.add(
        0,
        metal,
        turned(&drum, 48),
        put([0.0, y, z + deep / 2.0 - 0.02], [90.0, 0.0, 0.0]),
    );
    let front = z + deep / 2.0;
    k.add(
        0,
        dark,
        block([w * 0.3, h * 0.055, 0.006], 0.002),
        at(w * 0.12, h * 0.92, front + 0.002),
    );
    k.add(
        0,
        metal,
        Mesh::cylinder(h * 0.035, 0.025, 32),
        put([w * 0.38, h * 0.92, front + 0.01], [90.0, 0.0, 0.0]),
    );
    k.add(
        0,
        body,
        block([w * 0.3, h * 0.08, 0.008], 0.003),
        at(-w * 0.31, h * 0.92, front + 0.002),
    );
    let g = k.group("door", 0, [-r * 1.2, y, front]);
    let rim = [
        [r * 0.78, 0.0],
        [r * 1.16, 0.0],
        [r * 1.16, 0.018],
        [r * 1.05, 0.034],
        [r * 0.82, 0.034],
        [r * 0.78, 0.02],
        [r * 0.78, 0.0],
    ];
    let place = put([r * 1.2, 0.0, 0.0], [90.0, 0.0, 0.0]);
    k.add(g, metal, turned(&rim, 64), place);
    let bowl = [
        [0.0, -0.05],
        [r * 0.5, -0.045],
        [r * 0.74, -0.02],
        [r * 0.8, 0.012],
        [r * 0.8, 0.02],
        [r * 0.7, 0.024],
        [0.0, 0.028],
    ];
    k.add(g, glass, turned_soft(&bowl, None, 48), place);
    notes
        .moves
        .push(format!("`{{}}_door` opens by turning {}", opens(true)));
}

/// An oval bowl: rings of `[share of the size, height]`, closed at both ends.
fn oval([w, d]: [f64; 2], profile: &[[f64; 2]], shift: impl Fn(f64) -> f64) -> Mesh {
    let rings: Vec<Vec<DVec3>> = profile
        .iter()
        .map(|[r, y]| {
            ring_places(56)
                .map(|a| {
                    let (s, c) = a.sin_cos();
                    // Rounder than a box, fuller than an ellipse.
                    let full = |v: f64| v.signum() * v.abs().powf(0.8);
                    DVec3::new(
                        full(c) * r * w / 2.0,
                        *y,
                        -full(s) * r * d / 2.0 + shift(*y),
                    )
                })
                .collect()
        })
        .collect();
    loft(&rings, [0, 0], 1, |_, _| 0).remove(0)
}

pub fn washbasin(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.56, 0.86, 0.46]);
    let china = k.paint(glazed("china", o.color.unwrap_or(WHITE)));
    let metal = k.paint(Paint::metal("metal", o.second.unwrap_or(STEEL), 0.15));
    let top = h * 0.93;
    let deep = h * 0.17;
    let bowl = [
        [0.25, top - deep * 1.2],
        [0.55, top - deep],
        [0.86, top - deep * 0.45],
        [0.98, top - 0.03],
        [1.0, top - 0.01],
        [0.985, top],
        [0.90, top],
        [0.86, top - 0.012],
        [0.76, top - deep * 0.5],
        [0.5, top - deep * 0.78],
        [0.1, top - deep * 0.82],
    ];
    k.add(0, china, oval([w, d], &bowl, |_| 0.0), DMat4::IDENTITY);
    let foot = [
        [0.40, 0.0],
        [0.38, h * 0.03],
        [0.26, h * 0.12],
        [0.22, h * 0.5],
        [0.27, top - deep * 1.1],
    ];
    k.add(
        0,
        china,
        oval([w, w * 0.9], &foot, |_| -d * 0.06),
        DMat4::IDENTITY,
    );
    let shelf = block([w * 0.5, 0.02, d * 0.14], 0.008);
    k.add(0, china, shelf, at(0.0, top - 0.006, -d * 0.42));
    tap(
        k,
        metal,
        0.0,
        top,
        -d * 0.42,
        (h * 0.13 / 0.27).clamp(0.05, 0.6),
    );
    notes.moves.push(format!("rim at y {top:.2}"));
}

pub fn toilet(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.38, 0.8, 0.68]);
    let china = k.paint(glazed("china", o.color.unwrap_or(WHITE)));
    let seat = k.paint(Paint {
        coat: 0.5,
        ..Paint::new("seat", o.second.unwrap_or([0.86, 0.86, 0.84]), 0.35)
    });
    let metal = k.paint(Paint::metal("metal", STEEL, 0.2));
    let s = h * 0.51;
    let (bd, z) = (d * 0.72, d * 0.14);
    let bowl = [
        [0.62, 0.0],
        [0.60, s * 0.1],
        [0.56, s * 0.35],
        [0.72, s * 0.65],
        [0.95, s * 0.92],
        [0.97, s],
        [0.74, s],
        [0.70, s * 0.9],
        [0.48, s * 0.6],
        [0.15, s * 0.5],
    ];
    k.add(0, china, oval([w, bd], &bowl, |_| z), DMat4::IDENTITY);
    let tank = d * 0.27;
    k.add(
        0,
        china,
        block([w * 0.6, s * 0.98, d * 0.3], 0.03),
        at(0.0, s * 0.49, -d * 0.33),
    );
    k.add(
        0,
        china,
        block([w * 0.98, h - s - 0.025, tank], 0.025),
        at(0.0, (h + s) / 2.0 - 0.0125, -d / 2.0 + tank / 2.0),
    );
    k.add(
        0,
        china,
        block([w, 0.028, tank + 0.012], 0.01),
        at(0.0, h - 0.014, -d / 2.0 + tank / 2.0 + 0.006),
    );
    k.add(
        0,
        metal,
        Mesh::cylinder(0.02, 0.008, 24),
        at(0.0, h + 0.003, -d / 2.0 + tank / 2.0),
    );
    let ring = [
        [0.70, s + 0.004],
        [0.98, s + 0.004],
        [1.0, s + 0.012],
        [0.97, s + 0.022],
        [0.74, s + 0.022],
        [0.70, s + 0.014],
        [0.70, s + 0.004],
    ];
    // A ring has no ends.
    let mut open = oval([w, bd], &ring, |_| z);
    let ends = open.faces.len() - 2;
    open.faces.truncate(ends);
    k.add(0, seat, open, DMat4::IDENTITY);
    let back = z - bd / 2.0 + 0.02;
    let g = k.group("lid", 0, [0.0, s + 0.024, back]);
    let lid = [
        [0.96, 0.0],
        [1.0, 0.006],
        [0.98, 0.016],
        [0.6, 0.024],
        [0.1, 0.026],
    ];
    k.add(g, seat, oval([w, bd], &lid, |_| z - back), DMat4::IDENTITY);
    notes.seats.push([0.0, s + 0.05, z]);
    notes
        .moves
        .push("`{}_lid` opens by turning about X to -95 degrees".into());
}

pub fn bathtub(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [1.7, 0.6, 0.76]);
    let china = k.paint(glazed("china", o.color.unwrap_or(WHITE)));
    let metal = k.paint(Paint::metal("metal", o.second.unwrap_or(STEEL), 0.15));
    let t = h * 0.93;
    let tub = [
        [0.74, 0.0],
        [0.78, t * 0.08],
        [0.88, t * 0.5],
        [0.95, t * 0.9],
        [0.99, t * 0.94],
        [1.0, t * 0.97],
        [0.985, t],
        [0.90, t],
        [0.875, t * 0.96],
        [0.82, t * 0.5],
        [0.72, t * 0.2],
        [0.6, t * 0.13],
        [0.1, t * 0.12],
    ];
    k.add(0, china, oval([w, d], &tub, |_| 0.0), DMat4::IDENTITY);
    let big = (h * 0.26 / 0.27).min(0.75);
    tap(k, metal, 0.0, t - 0.005, -d * 0.475, big);
    notes.moves.push(format!(
        "empty; its inside goes from y {:.2} to {t:.2}, {:.2} by {:.2} m at the rim",
        t * 0.12,
        w * 0.9,
        d * 0.9
    ));
}

pub fn television(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [1.24, 0.78, 0.24]);
    let case = k.paint(Paint::new(
        "case",
        o.color.unwrap_or([0.03, 0.03, 0.032]),
        0.4,
    ));
    let face = k.paint(screen(o));
    let foot = h * 0.09;
    let t = (d * 0.2).min(0.045);
    let tall = h - foot;
    k.add(
        0,
        case,
        block([w, tall, t], 0.006),
        at(0.0, foot + tall / 2.0, 0.0),
    );
    k.add(
        0,
        case,
        block([w * 0.6, tall * 0.5, t], 0.015),
        at(0.0, foot + tall * 0.4, -t * 0.7),
    );
    let edge = (w * 0.01).min(0.012);
    sheet(
        k,
        0,
        face,
        [w - 2.0 * edge, tall - 2.4 * edge],
        at(0.0, foot + tall / 2.0 + edge * 0.2, t / 2.0 + 0.0008),
    );
    for x in [-1.0, 1.0] {
        let x = x * w * 0.34;
        for z in [-1.0, 1.0] {
            let leg = [[x, foot + 0.01, 0.0], [x, 0.006, z * (d / 2.0 - 0.006)]];
            k.add(0, case, pipe(&leg, 0.006, false, 10), DMat4::IDENTITY);
        }
    }
    notes.moves.push(SCREEN.into());
}

pub fn laptop(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.32, 0.225, 0.31]);
    let case = k.paint(Paint::metal(
        "case",
        o.color.unwrap_or([0.52, 0.53, 0.55]),
        0.42,
    ));
    let keys = k.paint(Paint::new("keys", [0.03, 0.03, 0.033], 0.55));
    let face = k.paint(screen(o));
    let (t, lean) = (0.015f64.min(h * 0.08), 18.0f64);
    // Its lid leans back by `lean`, and both halves are as deep.
    let tall = (h - t) / lean.to_radians().cos();
    let back = tall * lean.to_radians().sin();
    let deep = (d - back).max(d * 0.5);
    let z = d / 2.0 - deep / 2.0;
    k.add(0, case, block([w, t, deep], 0.004), at(0.0, t / 2.0, z));
    let (cols, rows) = (14, 5);
    let (kw, kd) = (w * 0.9 / f64::from(cols), deep * 0.46 / f64::from(rows));
    for r in 0..rows {
        for c in 0..cols {
            let x = -w * 0.45 + kw * (f64::from(c) + 0.5);
            let kz = z - deep * 0.43 + kd * (f64::from(r) + 0.5);
            let bar = r == rows - 1 && (4..9).contains(&c);
            if bar && c != 6 {
                continue;
            }
            let wide = if bar { kw * 5.0 } else { kw };
            k.add(
                0,
                keys,
                Mesh::cuboid([wide - kw * 0.14, 0.0018, kd * 0.86]),
                at(x, t + 0.0006, kz),
            );
        }
    }
    k.add(
        0,
        keys,
        Mesh::cuboid([w * 0.34, 0.0008, deep * 0.3]),
        at(0.0, t + 0.0001, z + deep * 0.27),
    );
    // Shut it would lie flat on the keys, its screen down.
    let g = k.group_turned(
        "lid",
        0,
        [0.0, t, z - deep / 2.0 + 0.004],
        DQuat::from_rotation_x(-(90.0 + lean).to_radians()),
    );
    let lt = 0.006;
    k.add(
        g,
        case,
        block([w, lt, tall], 0.0028),
        at(0.0, lt / 2.0 + 0.001, tall / 2.0),
    );
    sheet(
        k,
        g,
        face,
        [w * 0.95, tall * 0.9],
        at(0.0, 0.0002, tall * 0.52) * DMat4::from_rotation_x(PI / 2.0),
    );
    notes.moves.push(format!(
        "`{{}}_lid` turns about X: -{:.0} degrees as it is, 0 shut; {SCREEN}",
        90.0 + lean
    ));
}

/// Lies on its back, the screen up and its top towards -Z.
pub fn phone(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.072, 0.0085, 0.15]);
    let case = k.paint(Paint {
        coat: 0.5,
        ..Paint::new("case", o.color.unwrap_or([0.04, 0.05, 0.07]), 0.35)
    });
    let face = k.paint(screen(o));
    let dark = k.paint(Paint::new("dark", DARK, 0.2));
    let r = w * 0.13;
    let corner = |sx: f64, sy: f64, a: f64| {
        (0..=6).map(move |i| {
            let q = a + f64::from(i) / 6.0 * PI / 2.0;
            [
                sx * (w / 2.0 - r) + r * q.cos(),
                sy * (d / 2.0 - r) + r * q.sin(),
            ]
        })
    };
    let line: Vec<[f64; 2]> = corner(1.0, 1.0, 0.0)
        .chain(corner(-1.0, 1.0, PI / 2.0))
        .chain(corner(-1.0, -1.0, PI))
        .chain(corner(1.0, -1.0, 1.5 * PI))
        .collect();
    let up = |y: f64| put([0.0, y, 0.0], [-90.0, 0.0, 0.0]);
    k.add(0, case, plate(&line, &[], h, h * 0.25), up(h / 2.0));
    sheet(k, 0, face, [w * 0.9, d * 0.92], up(h + 0.00012));
    k.add(
        0,
        dark,
        block([w * 0.3, h * 0.16, w * 0.3], 0.0006),
        at(-w * 0.25, -h * 0.02, -d * 0.36),
    );
    notes.moves.push(SCREEN.into());
}

/// A mug with a handle at +X; with a second colour, or without, something to drink in it.
pub fn cup(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.115, 0.092, 0.084]);
    let china = k.paint(glazed("china", o.color.unwrap_or(WHITE)));
    let drink = k.paint(Paint {
        coat: 0.8,
        ..Paint::new("drink", o.second.unwrap_or([0.055, 0.022, 0.008]), 0.2)
    });
    let r = (d / 2.0).min(w * 0.42);
    let t = r * 0.09;
    let line = [
        [0.0, h * 0.02],
        [r * 0.70, h * 0.02],
        [r * 0.74, 0.0],
        [r * 0.80, 0.0],
        [r * 0.90, h * 0.035],
        [r * 0.985, h * 0.12],
        [r, h * 0.2],
        [r, h * 0.975],
        [r - t * 0.3, h],
        [r - t * 0.75, h],
        [r - t, h * 0.975],
        [r - t, h * 0.2],
        [r - t * 1.5, h * 0.11],
        [r * 0.78, h * 0.07],
        [0.0, h * 0.065],
    ];
    k.add(0, china, turned(&line, 64), DMat4::IDENTITY);
    let l = h * 0.84;
    let ri = r - t * 0.9;
    k.add(
        0,
        drink,
        turned(&[[0.0, l - 0.002], [ri, l - 0.002], [ri, l], [0.0, l]], 48),
        DMat4::IDENTITY,
    );
    let out = (w - 2.0 * r).max(r * 0.3);
    let ear = [
        [r - t * 0.5, h * 0.80, 0.0],
        [r + out * 0.62, h * 0.80, 0.0],
        [r + out * 0.86, h * 0.56, 0.0],
        [r + out * 0.66, h * 0.32, 0.0],
        [r - t * 0.5, h * 0.24, 0.0],
    ];
    k.add(
        0,
        china,
        pipe(&ear, out * 0.14, true, 14),
        DMat4::from_scale(DVec3::new(1.0, 1.0, 1.5)),
    );
    notes
        .moves
        .push("hide `{}_drink` for an empty one; its handle points to +X".into());
}

pub fn glass(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.078, 0.12, 0.078]);
    let glass = k.paint(clear("glass", o.color.unwrap_or([0.97, 0.985, 0.98])));
    let r = w.min(d) / 2.0;
    let t = (r * 0.055).max(0.0008);
    let line = [
        [0.0, 0.0],
        [r * 0.78, 0.0],
        [r * 0.81, h * 0.012],
        [r, h * 0.985],
        [r - t * 0.5, h],
        [r - t, h * 0.985],
        [r * 0.82 - t, h * 0.09],
        [r * 0.74 - t, h * 0.07],
        [0.0, h * 0.065],
    ];
    k.add(0, glass, turned(&line, 72), DMat4::IDENTITY);
    if let Some(c) = o.second {
        let drink = k.paint(clear("drink", c));
        let level = 0.72;
        let gap = t * 0.15;
        let side = |y: f64| r * 0.81 + (r - r * 0.81) * (y / h) - t - gap;
        let fill = [
            [0.0, h * 0.0665],
            [r * 0.74 - t - gap, h * 0.0715],
            [side(h * 0.1), h * 0.095],
            [side(h * level), h * level],
            [0.0, h * level],
        ];
        k.add(0, drink, turned(&fill, 72), DMat4::IDENTITY);
    } else {
        notes
            .moves
            .push("empty; second_color fills it with a drink of that colour".into());
    }
}

pub fn bottle(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.075, 0.30, 0.075]);
    let glass = k.paint(clear("glass", o.color.unwrap_or([0.10, 0.36, 0.14])));
    let label = k.paint(Paint::new(
        "label",
        o.second.unwrap_or([0.80, 0.76, 0.64]),
        0.7,
    ));
    let cap = k.paint(Paint::new("cap", [0.10, 0.02, 0.025], 0.4));
    let r = w.min(d) / 2.0;
    let t = r * 0.09;
    let line = [
        [0.0, h * 0.045],
        [r * 0.6, h * 0.012],
        [r * 0.85, 0.0],
        [r * 0.96, h * 0.008],
        [r, h * 0.03],
        [r, h * 0.56],
        [r * 0.93, h * 0.63],
        [r * 0.62, h * 0.71],
        [r * 0.40, h * 0.77],
        [r * 0.36, h * 0.84],
        [r * 0.36, h * 0.94],
        [r * 0.42, h * 0.945],
        [r * 0.42, h * 0.965],
        [r * 0.36, h * 0.97],
        [r * 0.36, h * 0.985],
        [r * 0.36 - t, h * 0.985],
        [r * 0.36 - t, h * 0.80],
        [r * 0.60 - t, h * 0.70],
        [r * 0.93 - t, h * 0.62],
        [r - t, h * 0.55],
        [r - t, h * 0.05],
        [r * 0.8, h * 0.035],
        [0.0, h * 0.065],
    ];
    k.add(0, glass, turned(&line, 64), DMat4::IDENTITY);
    let a = r + 0.0005;
    k.add(
        0,
        label,
        turned(
            &[
                [a - 0.0003, h * 0.16],
                [a, h * 0.16],
                [a, h * 0.44],
                [a - 0.0003, h * 0.44],
                [a - 0.0003, h * 0.16],
            ],
            64,
        ),
        DMat4::IDENTITY,
    );
    let c = r * 0.44;
    k.add(
        0,
        cap,
        turned(
            &[
                [0.0, h * 0.9],
                [c, h * 0.9],
                [c, h * 0.995],
                [c * 0.9, h],
                [0.0, h],
            ],
            32,
        ),
        DMat4::IDENTITY,
    );
    notes
        .moves
        .push("a real label: node.decal on `{}_label`".into());
}

/// Plates and bowls: `[share of the radius, share of the height]` outside, then inside.
fn dish(k: &mut Kit, o: &Look, usual: [f64; 3], line: &[[f64; 2]]) {
    let [w, h, d] = dims(o, usual);
    let china = k.paint(glazed("china", o.color.unwrap_or(WHITE)));
    let r = w.max(d) / 2.0;
    let line: Vec<[f64; 2]> = line.iter().map(|p| [p[0] * r, p[1] * h]).collect();
    let place = DMat4::from_scale(DVec3::new(w / 2.0 / r, 1.0, d / 2.0 / r));
    k.add(0, china, turned(&line, 80), place);
    if let Some(c) = o.second {
        let rim = k.paint(glazed("rim", c));
        let n = line.len();
        // The band round the edge, laid over it.
        let top = (0..n).fold(0, |a, i| if line[i][1] > line[a][1] { i } else { a });
        let (x, y) = (line[top][0], line[top][1]);
        let s = r * 0.012;
        let band = [
            [x - s, y - s * 0.3],
            [x + s * 0.4, y - s * 0.6],
            [x + s * 0.6, y],
            [x, y + s * 0.4],
            [x - s, y + s * 0.2],
            [x - s, y - s * 0.3],
        ];
        k.add(0, rim, turned(&band, 80), place);
    }
}

pub fn dinner_plate(k: &mut Kit, o: &Look) {
    let line = [
        [0.0, 0.06],
        [0.52, 0.06],
        [0.55, 0.0],
        [0.60, 0.0],
        [0.64, 0.12],
        [0.78, 0.5],
        [0.985, 0.88],
        [1.0, 0.95],
        [0.985, 1.0],
        [0.80, 0.72],
        [0.69, 0.42],
        [0.62, 0.28],
        [0.0, 0.26],
    ];
    dish(k, o, [0.26, 0.024, 0.26], &line);
}

pub fn bowl(k: &mut Kit, o: &Look) {
    let line = [
        [0.0, 0.03],
        [0.42, 0.03],
        [0.44, 0.0],
        [0.50, 0.0],
        [0.54, 0.05],
        [0.76, 0.26],
        [0.91, 0.55],
        [0.985, 0.93],
        [1.0, 0.985],
        [0.985, 1.0],
        [0.955, 0.985],
        [0.88, 0.58],
        [0.73, 0.31],
        [0.48, 0.12],
        [0.0, 0.08],
    ];
    dish(k, o, [0.16, 0.07, 0.16], &line);
}

pub fn tray(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.44, 0.045, 0.32]);
    let wood = k.paint(Paint::wood("wood", o.color.unwrap_or([0.34, 0.19, 0.08])));
    let t = (h * 0.2).min(0.009);
    k.add(
        0,
        wood,
        block([w - t, t, d - t], 0.001),
        at(0.0, t / 2.0, 0.0),
    );
    for z in [-1.0, 1.0] {
        let side = block([w, h, t], t * 0.3);
        k.add(0, wood, side, at(0.0, h / 2.0, z * (d - t) / 2.0));
    }
    // Slots to carry it by.
    let (sw, sy) = (d * 0.17, h * 0.3);
    let hole = rect(-sw, sy * 0.2, sw, sy);
    for x in [-1.0, 1.0] {
        let side = plate(
            &rect(-d / 2.0 + t, -h / 2.0, d / 2.0 - t, h / 2.0),
            std::slice::from_ref(&hole),
            t,
            t * 0.2,
        );
        k.add(
            0,
            wood,
            side,
            put([x * (w - t) / 2.0, h / 2.0, 0.0], [0.0, 90.0, 0.0]),
        );
    }
}

/// A leaf: from its stem at `from` it goes out at `turn` (about Y) and `rise` (radians above
/// level), bending down by `droop`, `size` long and wide.
fn leaf(from: DVec3, turn: f64, rise: f64, droop: f64, [long, wide]: [f64; 2]) -> Mesh {
    let (n, m) = (9, 4);
    let mut out = Mesh::default();
    let mut p = DVec3::ZERO;
    let step = long / n as f64;
    for i in 0..=n {
        let t = i as f64 / n as f64;
        let a = rise - droop * t;
        if i > 0 {
            p += DVec3::new(a.cos(), a.sin(), 0.0) * step;
        }
        let up = DVec3::new(-a.sin(), a.cos(), 0.0);
        let half = wide / 2.0 * (PI * t.powf(0.72)).sin().max(0.02);
        for j in 0..=m {
            let s = j as f64 / m as f64 * 2.0 - 1.0;
            // Folded along the middle rib.
            let at = p + up * (s.abs() * half * 0.32) + DVec3::Z * (s * half);
            let at = DQuat::from_rotation_y(-turn) * at + from;
            out.positions.push(at.to_array());
        }
    }
    let row = m + 1;
    for i in 0..n {
        for j in 0..m {
            let a = (i * row + j) as u32;
            let b = a + row as u32;
            out.faces.push(Face {
                indices: vec![a, a + 1, b + 1, b],
                uvs: Vec::new(),
                tag: None,
            });
        }
    }
    out
}

fn leaves(name: &'static str, c: [f64; 3]) -> Paint {
    Paint {
        coat: 0.25,
        double_sided: true,
        ..Paint::new(name, c, 0.45)
    }
}

fn pot(k: &mut Kit, paint: usize, r: f64, h: f64) {
    let line = [
        [0.0, 0.0],
        [r * 0.68, 0.0],
        [r * 0.70, h * 0.02],
        [r * 0.90, h * 0.80],
        [r * 0.98, h * 0.81],
        [r, h * 0.83],
        [r, h * 0.98],
        [r * 0.98, h],
        [r * 0.90, h],
        [r * 0.88, h * 0.97],
        [r * 0.84, h * 0.80],
        [0.0, h * 0.79],
    ];
    k.add(0, paint, turned(&line, 56), DMat4::IDENTITY);
}

pub fn potted_plant(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.62, 0.95, 0.62]);
    let clay = k.paint(Paint::new(
        "pot",
        o.color.unwrap_or([0.50, 0.20, 0.10]),
        0.75,
    ));
    let earth = k.paint(Paint::new("earth", [0.035, 0.022, 0.014], 0.95));
    let green = k.paint(leaves("leaves", o.second.unwrap_or(LEAF)));
    let stem = k.paint(Paint::new("stems", [0.10, 0.15, 0.04], 0.6));
    let ph = h * 0.30;
    let r = (w.min(d) * 0.27).min(ph * 0.75);
    pot(k, clay, r, ph);
    let y = ph * 0.86;
    k.add(
        0,
        earth,
        turned(
            &[
                [0.0, y - 0.01],
                [r * 0.86, y - 0.01],
                [r * 0.86, y],
                [0.0, y + r * 0.06],
            ],
            40,
        ),
        DMat4::IDENTITY,
    );
    let n = 26;
    for i in 0..n {
        let some = [0, 1, 2, 3, 4, 5, 6].map(|j| k.chance(i, j));
        let c = |j: usize| some[j];
        let t = (i as f64 + 0.5) / n as f64;
        let turn = i as f64 * 2.399_963 + c(1) * 0.5;
        // The later ones stand higher and steeper.
        let rise = 0.35 + 1.0 * t;
        let long = 0.62 + 0.38 * c(2);
        let (sx, sz) = (turn.cos() * w / 2.0, turn.sin() * d / 2.0);
        let reach = (0.50 - 0.30 * t) * long;
        let foot = DVec3::new(sx * 0.10, y, sz * 0.10);
        let tip = DVec3::new(
            sx * reach,
            y + (h - y) * (0.24 + 0.50 * t) * (0.8 + 0.2 * c(3)),
            sz * reach,
        );
        let mid = (foot + tip) / 2.0 + DVec3::Y * (h - y) * 0.05 - DVec3::new(sx, 0.0, sz) * 0.06;
        let path = [foot.to_array(), mid.to_array(), tip.to_array()];
        k.add(0, stem, pipe(&path, w * 0.006, true, 6), DMat4::IDENTITY);
        let size = w.min(d) * (0.42 + 0.12 * c(4));
        let blade = leaf(tip, turn, rise * 0.8, 1.1 + 0.5 * c(5), [size, size * 0.42]);
        let bright = 0.75 + 0.5 * c(6);
        k.add_colored(0, green, blade, DMat4::IDENTITY, Some([bright as f32; 3]));
    }
}

/// A vase of flowers.
pub fn vase(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [0.30, 0.48, 0.30]);
    let china = k.paint(glazed("china", o.color.unwrap_or([0.62, 0.70, 0.74])));
    let petal = k.paint(Paint {
        double_sided: true,
        sheen: [0.08; 3],
        ..Paint::new("petals", o.second.unwrap_or([0.80, 0.16, 0.20]), 0.6)
    });
    let heart = k.paint(Paint::new("hearts", [0.70, 0.42, 0.05], 0.85));
    let green = k.paint(leaves("leaves", LEAF));
    let vh = h * 0.46;
    let r = (w.min(d) * 0.26).min(vh * 0.45);
    let line = [
        [r * 0.55, 0.0],
        [r * 0.75, vh * 0.05],
        [r, vh * 0.34],
        [r * 0.78, vh * 0.66],
        [r * 0.44, vh * 0.86],
        [r * 0.46, vh * 0.94],
        [r * 0.58, vh],
    ];
    k.add(
        0,
        china,
        turned_soft(&line, Some(r * 0.06), 56),
        DMat4::IDENTITY,
    );
    let n = 7;
    for i in 0..n {
        let some = [0, 1, 2, 3, 4, 5, 6].map(|j| k.chance(i, j));
        let c = |j: usize| some[j];
        let out = if i == 0 { 0.1 } else { 0.55 + 0.2 * c(1) };
        let turn = i as f64 * TAU / 6.0 + c(2) * 0.4;
        let flower = w.min(d) * 0.15;
        let at_ = DVec3::new(
            turn.cos() * out * w * 0.5,
            h - flower * 0.35 - (h - vh) * if i == 0 { 0.0 } else { 0.10 + 0.3 * c(3) },
            turn.sin() * out * d * 0.5,
        );
        let neck = DVec3::new(at_.x * 0.18, vh, at_.z * 0.18);
        let foot = DVec3::new(-at_.x * 0.2, vh * 0.15, -at_.z * 0.2);
        let path = [foot.to_array(), neck.to_array(), at_.to_array()];
        k.add(0, green, pipe(&path, w * 0.008, true, 8), DMat4::IDENTITY);
        let way = (at_ - neck).normalize() + DVec3::Y * 0.5;
        let q = DQuat::from_rotation_arc(DVec3::Y, way.normalize());
        let tone = 0.85 + 0.3 * c(4);
        for ring in 0..2 {
            let many = 8 - ring * 2;
            for p in 0..many {
                let a = (f64::from(p) + 0.5 * f64::from(ring)) / f64::from(many) * TAU;
                let long = flower * (1.0 - 0.3 * f64::from(ring));
                let from = DVec3::Y * flower * 0.05 * f64::from(ring);
                let one = leaf(
                    from,
                    a,
                    0.35 + 0.45 * f64::from(ring),
                    0.45,
                    [long, long * 0.6],
                );
                let place = DMat4::from_rotation_translation(q, at_);
                k.add_colored(0, petal, one, place, Some([tone as f32; 3]));
            }
        }
        k.add(
            0,
            heart,
            Mesh::uv_sphere(1.0, 16, 8),
            DMat4::from_scale_rotation_translation(
                DVec3::new(0.27, 0.16, 0.27) * flower,
                q,
                at_ + q * DVec3::Y * flower * 0.12,
            ),
        );
        let side = neck.lerp(at_, 0.35);
        let blade = leaf(side, turn + 1.2, 0.7, 1.0, [w * 0.30, w * 0.085]);
        k.add(0, green, blade, DMat4::IDENTITY);
    }
}

/// Lies on its back cover, its spine at -X.
pub fn book(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.15, 0.03, 0.22]);
    let cover = k.paint(Paint {
        coat: 0.3,
        ..Paint::new("cover", o.color.unwrap_or([0.09, 0.17, 0.30]), 0.5)
    });
    let pages = k.paint(Paint::new("pages", [0.80, 0.76, 0.66], 0.9));
    let gold = o
        .second
        .map(|c| k.paint(Paint::new("bands", c, 0.4)))
        .unwrap_or(cover);
    let t = (h * 0.1).min(0.0028);
    for y in [t / 2.0, h - t / 2.0] {
        k.add(0, cover, block([w, t, d], t * 0.3), at(0.0, y, 0.0));
    }
    // A rounded back.
    let line: Vec<[f64; 2]> = (0..=10)
        .map(|i| {
            let a = PI / 2.0 + f64::from(i) / 10.0 * PI;
            [a.cos() * h * 0.16, a.sin() * h / 2.0]
        })
        .collect();
    k.add(
        0,
        cover,
        plate(&line, &[], d, 0.0),
        at(-w / 2.0, h / 2.0, 0.0),
    );
    if gold != cover {
        for z in [-0.36, -0.28, 0.36] {
            let band: Vec<[f64; 2]> = line.iter().map(|p| [p[0] * 1.06, p[1] * 1.004]).collect();
            k.add(
                0,
                gold,
                plate(&band, &[], d * 0.012, 0.0),
                at(-w / 2.0, h / 2.0, z * d),
            );
        }
    }
    let edge = (w * 0.025).min(0.004);
    let block_ = [w - edge - 0.001, h - 2.0 * t, d - 2.0 * edge];
    k.add(0, pages, block(block_, 0.0), at(-edge / 2.0, h / 2.0, 0.0));
    notes
        .moves
        .push("a title: node.decal on `{}_cover` from top".into());
}

/// Hangs with its back at z = -depth / 2 and its lower edge at y = 0.
pub fn picture(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.7, 0.5, 0.03]);
    let frame = k.paint(Paint::wood("frame", o.color.unwrap_or([0.14, 0.08, 0.04])));
    let card = k.paint(Paint::new("card", [0.80, 0.79, 0.75], 0.9));
    let art = k.paint(Paint::new(
        "picture",
        o.second.unwrap_or([0.18, 0.30, 0.38]),
        0.7,
    ));
    let f = (w.min(h) * 0.055).min(0.05);
    let (x, y) = (w / 2.0, h / 2.0);
    let ring = plate(
        &rect(-x, -y, x, y),
        &[rect(-x + f, -y + f, x - f, y - f)],
        d,
        (d * 0.15).min(f * 0.3),
    );
    k.add(0, frame, ring, at(0.0, y, 0.0));
    k.add(
        0,
        card,
        block([w - f, h - f, d * 0.3], 0.0),
        at(0.0, y, -d * 0.25),
    );
    let m = f + w.min(h) * 0.09;
    let size = [w - 2.0 * m, h - 2.0 * m];
    sheet(k, 0, art, size, at(0.0, y, -d * 0.1 + d * 0.03));
    notes.moves.push(format!(
        "your own picture ({:.2} by {:.2} m): material.update {{id:\"{{}}_picture_mat\", base_color:[1,1,1,1], base_color_texture}}",
        size[0], size[1]
    ));
}

/// A wall clock facing +Z, at ten past ten.
pub fn clock(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.32, 0.32, 0.05]);
    let case = k.paint(Paint {
        coat: 0.4,
        ..Paint::new("case", o.color.unwrap_or([0.03, 0.03, 0.035]), 0.4)
    });
    let face = k.paint(Paint::new(
        "face",
        o.second.unwrap_or([0.85, 0.84, 0.80]),
        0.6,
    ));
    let black = k.paint(Paint::new("marks", DARK, 0.5));
    let red = k.paint(Paint::new("red", [0.65, 0.03, 0.02], 0.4));
    let r = w.min(h) / 2.0;
    let flat = |z: f64| {
        DMat4::from_translation(DVec3::new(0.0, h / 2.0, z)) * DMat4::from_rotation_x(PI / 2.0)
    };
    let rim = [
        [0.0, 0.0],
        [r * 0.97, 0.0],
        [r, d * 0.1],
        [r, d * 0.9],
        [r * 0.98, d],
        [r * 0.93, d],
        [r * 0.91, d * 0.9],
        [r * 0.91, d * 0.42],
        [0.0, d * 0.42],
    ];
    k.add(0, case, turned(&rim, 80), flat(-d / 2.0));
    let f = d * 0.44;
    k.add(
        0,
        face,
        turned(
            &[
                [0.0, f - 0.001],
                [r * 0.909, f - 0.001],
                [r * 0.909, f],
                [0.0, f],
            ],
            80,
        ),
        flat(-d / 2.0),
    );
    let z = -d / 2.0 + f;
    for i in 0..60 {
        let hour = i % 5 == 0;
        let (long, wide) = match (hour, i % 15 == 0) {
            (_, true) => (0.15, 0.036),
            (true, _) => (0.11, 0.022),
            _ => (0.035, 0.009),
        };
        let a = -f64::from(i) / 60.0 * TAU;
        let place = DMat4::from_translation(DVec3::new(0.0, h / 2.0, z))
            * DMat4::from_rotation_z(a)
            * at(0.0, r * (0.87 - long / 2.0), 0.0);
        k.add(
            0,
            black,
            Mesh::cuboid([r * wide, r * long, d * 0.02]),
            place,
        );
    }
    let time = [(10.0 + 10.0 / 60.0) / 12.0, 10.0 / 60.0, 35.0 / 60.0];
    for (i, (name, long, wide, paint)) in [
        ("hour", 0.50, 0.05, black),
        ("minute", 0.76, 0.036, black),
        ("second", 0.80, 0.012, red),
    ]
    .into_iter()
    .enumerate()
    {
        let g = k.group_turned(
            name,
            0,
            [0.0, h / 2.0, z + d * (0.05 + 0.05 * i as f64)],
            DQuat::from_rotation_z(-time[i] * TAU),
        );
        let hand = block([r * wide, r * (long + 0.14), d * 0.03], 0.0);
        k.add(g, paint, hand, at(0.0, r * (long - 0.14) / 2.0, 0.0));
        let hub = Mesh::cylinder(r * (0.05 - 0.008 * i as f64), d * 0.035, 24);
        k.add(g, paint, hub, put([0.0; 3], [90.0, 0.0, 0.0]));
    }
    notes.moves.push("`{}_hour`, `{}_minute`, `{}_second` turn about Z: 0 is twelve, minus 30 degrees an hour, minus 6 a minute (now ten past ten)".into());
}

pub fn rug(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [2.0, 0.014, 1.4]);
    let c = o.color.unwrap_or([0.33, 0.07, 0.05]);
    let second = o.second.unwrap_or([0.60, 0.50, 0.34]);
    let wool = k.paint(Paint {
        picture: Some(Picture {
            kind: Pattern::Cells,
            colors: vec![shade(c, 1.15), shade(c, 0.7)],
            repeat: 10,
            metres: [0.5, 0.5],
            bump: 0.6,
            grain: false,
        }),
        ..Paint::cloth("wool", c)
    });
    let band = k.paint(Paint::cloth("band", second));
    k.add(
        0,
        wool,
        block([w, h * 0.92, d], h * 0.3),
        at(0.0, h * 0.46, 0.0),
    );
    let flat = |y: f64| put([0.0, y, 0.0], [-90.0, 0.0, 0.0]);
    let edge = w.min(d);
    for (a, b) in [(0.05, 0.085), (0.115, 0.125)] {
        let (a, b) = (a * edge, b * edge);
        let ring = plate(
            &rect(-w / 2.0 + a, -d / 2.0 + a, w / 2.0 - a, d / 2.0 - a),
            &[rect(-w / 2.0 + b, -d / 2.0 + b, w / 2.0 - b, d / 2.0 - b)],
            h * 0.2,
            0.0,
        );
        k.add(0, band, ring, flat(h * 0.9));
    }
    // Lozenges along the middle.
    let n = ((w / d) * 1.6).round().clamp(1.0, 12.0);
    let r = (d * 0.17).min((w - 0.3 * edge) / n / 2.0 * 0.9);
    for i in 0..n as usize {
        let x = (i as f64 + 0.5 - n / 2.0) * (w - 0.3 * edge) / n;
        let line = |r: f64| vec![[x + r, 0.0], [x, r * 1.35], [x - r, 0.0], [x, -r * 1.35]];
        k.add(
            0,
            band,
            plate(&line(r), &[line(r * 0.72)], h * 0.2, 0.0),
            flat(h * 0.9),
        );
        k.add(
            0,
            band,
            plate(&line(r * 0.38), &[], h * 0.2, 0.0),
            flat(h * 0.9),
        );
    }
    // Fringes at the short ends.
    let n = (d / 0.018).clamp(8.0, 160.0) as i64;
    for s in [-1.0, 1.0] {
        for i in 0..n {
            let z = -d / 2.0 + d * (i as f64 + 0.5) / n as f64;
            let bend = (k.chance(i, s as i64) - 0.5) * 0.012;
            let from = s * w / 2.0;
            let line = [
                [from - s * 0.01, h * 0.4, z],
                [from + s * 0.045, h * 0.18, z + bend],
            ];
            k.add(0, band, pipe(&line, h * 0.13, false, 5), DMat4::IDENTITY);
        }
    }
}

/// Lies flat.
pub fn pillow(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.45, 0.16, 0.45]);
    let cloth = k.paint(Paint::cloth("cloth", o.color.unwrap_or([0.62, 0.36, 0.12])));
    let seam = k.paint(Paint::cloth(
        "seam",
        o.second
            .unwrap_or_else(|| shade(o.color.unwrap_or([0.62, 0.36, 0.12]), 0.6)),
    ));
    k.add(0, cloth, cushion([w, h, d], 0.72), at(0.0, h / 2.0, 0.0));
    let line: Vec<[f64; 3]> = (0..=72)
        .map(|i| {
            let (s, c) = (f64::from(i) / 72.0 * TAU).sin_cos();
            // The outline of the cushion, nearly square.
            let r = (c.abs().powf(7.0) + s.abs().powf(7.0)).powf(-1.0 / 7.0);
            [c * r * w * 0.492, h / 2.0, s * r * d * 0.492]
        })
        .collect();
    k.add(0, seam, pipe(&line, h * 0.028, false, 8), DMat4::IDENTITY);
    notes.moves.push(format!(
        "leans on a back rest behind it: node.update {{id:\"{{}}\", rotation_euler_deg:[72,0,0]}}, {:.2} m higher",
        d * 0.45
    ));
}

/// Its cord ends at the ceiling, at y = height.
pub fn pendant_lamp(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.42, 1.2, 0.42]);
    let shade_ = k.paint(Paint {
        coat: 0.3,
        ..Paint::new("shade", o.color.unwrap_or([0.05, 0.13, 0.12]), 0.4)
    });
    let inside = k.paint(Paint {
        double_sided: true,
        emissive: if o.lit { [2.6, 1.7, 0.9] } else { [0.0; 3] },
        ..Paint::new("inside", [0.85, 0.82, 0.74], 0.6)
    });
    let brass = k.paint(Paint::metal(
        "brass",
        o.second.unwrap_or([0.75, 0.55, 0.25]),
        0.3,
    ));
    let bulb = k.paint(Paint {
        emissive: if o.lit { [14.0, 9.5, 5.0] } else { [0.0; 3] },
        ..Paint::new("bulb", [0.9, 0.88, 0.8], 0.3)
    });
    let r = w.min(d) / 2.0;
    let tall = (r * 1.05).min(h * 0.6);
    let bell = |r: f64, up: f64| {
        [
            [r, up],
            [r * 0.985, tall * 0.12 + up],
            [r * 0.86, tall * 0.44 + up],
            [r * 0.56, tall * 0.76 + up],
            [r * 0.18, tall * 0.96 + up],
        ]
    };
    k.add(
        0,
        shade_,
        turned_soft(&bell(r, 0.0), Some(0.004), 72),
        DMat4::IDENTITY,
    );
    k.add(
        0,
        inside,
        turned_soft(&bell(r - 0.0055, 0.0), Some(0.0008), 72),
        DMat4::IDENTITY,
    );
    let cap = [
        [r * 0.2, tall * 0.9],
        [r * 0.2, tall * 1.02],
        [r * 0.08, tall * 1.12],
        [0.004, tall * 1.2],
    ];
    k.add(0, brass, turned(&cap, 32), DMat4::IDENTITY);
    let top = (h - 0.03).max(tall * 1.2);
    k.add(
        0,
        brass,
        turned(
            &[
                [0.05, top + 0.03],
                [0.05, top + 0.018],
                [0.02, top],
                [0.0, top],
            ]
            .into_iter()
            .rev()
            .collect::<Vec<_>>(),
            32,
        ),
        DMat4::IDENTITY,
    );
    let cord = k.paint(Paint::new("cord", DARK, 0.7));
    k.add(
        0,
        cord,
        rod([0.0, tall * 1.1, 0.0], [0.0, top + 0.01, 0.0], 0.0035, 8),
        DMat4::IDENTITY,
    );
    let y = tall * 0.42;
    k.add(0, bulb, Mesh::uv_sphere(r * 0.2, 24, 12), at(0.0, y, 0.0));
    k.add(
        0,
        brass,
        Mesh::cylinder(r * 0.1, tall * 0.45, 20),
        at(0.0, y + r * 0.17 + tall * 0.225, 0.0),
    );
    notes.light = Some(([0.0, y, 0.0], 800.0, r * 0.2));
    notes.moves.push(format!(
        "hangs from y {:.2} above `at`: under a ceiling at 2.7 put it at y {:.2}",
        h,
        2.7 - h
    ));
}

pub fn bin(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.3, 0.42, 0.3]);
    let steel = k.paint(match o.color {
        Some(c) => glazed("body", c),
        None => Paint::metal("body", STEEL, 0.32),
    });
    let dark = k.paint(Paint::new("dark", o.second.unwrap_or(DARK), 0.5));
    let r = w.min(d) / 2.0;
    let y = h * 0.86;
    let side = [
        [r * 0.93, h * 0.05],
        [r * 0.95, h * 0.05],
        [r * 0.95, y],
        [r * 0.93, y],
        [r * 0.93, h * 0.05],
    ];
    k.add(0, steel, turned(&side, 64), DMat4::IDENTITY);
    let base = [
        [0.0, 0.0],
        [r * 0.95, 0.0],
        [r * 0.98, h * 0.01],
        [r * 0.98, h * 0.06],
        [0.0, h * 0.065],
    ];
    k.add(0, dark, turned(&base, 64), DMat4::IDENTITY);
    k.add(
        0,
        dark,
        block([r * 0.5, h * 0.025, r * 0.35], 0.004),
        at(0.0, h * 0.03, r * 1.02),
    );
    let g = k.group("lid", 0, [0.0, y, -r * 0.96]);
    let lid = [
        [0.0, 0.002],
        [r * 0.97, 0.002],
        [r * 0.98, h * 0.03],
        [r * 0.8, h * 0.09],
        [r * 0.4, h * 0.128],
        [0.0, h * 0.14],
    ];
    k.add(g, steel, turned(&lid, 64), at(0.0, 0.0, r * 0.96));
    notes
        .moves
        .push("`{}_lid` opens by turning about X to -80 degrees".into());
}

pub fn fence(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [2.4, 1.0, 0.09]);
    let wood = k.paint(Paint {
        coat: 0.05,
        ..Paint::wood("wood", o.color.unwrap_or([0.72, 0.70, 0.65]))
    });
    let post = d * 0.95;
    let posts = (w / 2.4).ceil().max(1.0) as usize;
    let gap = (w - post) / posts as f64;
    for i in 0..=posts {
        let x = -w / 2.0 + post / 2.0 + gap * i as f64;
        k.add(
            0,
            wood,
            block([post, h * 0.96, post], 0.006),
            at(x, h * 0.48, 0.0),
        );
        k.add(
            0,
            wood,
            wedge(
                [post * 1.2, h * 0.04, post * 1.2],
                0.002,
                [0.2; 2],
                [1.0; 2],
            ),
            at(x, h * 0.98, 0.0),
        );
    }
    for y in [0.24, 0.76] {
        k.add(
            0,
            wood,
            block([w - post, h * 0.075, d * 0.35], 0.004),
            at(0.0, y * h, -d * 0.05),
        );
    }
    let n = ((w - post) / 0.125).round().max(2.0) as usize;
    let each = (w - post) / n as f64;
    let wide = each * 0.62;
    for i in 0..n {
        let x = -w / 2.0 + post / 2.0 + each * (i as f64 + 0.5);
        let near = (0..=posts)
            .any(|p| (x - (-w / 2.0 + post / 2.0 + gap * p as f64)).abs() < (post + wide) / 2.0);
        if near {
            continue;
        }
        let top = h * 0.93;
        let line = [
            [-wide / 2.0, h * 0.06],
            [wide / 2.0, h * 0.06],
            [wide / 2.0, top - wide * 0.55],
            [0.0, top],
            [-wide / 2.0, top - wide * 0.55],
        ];
        let deep = (d * 0.22).min(0.02);
        k.add(
            0,
            wood,
            plate(&line, &[], deep, 0.002),
            at(x, 0.0, d * 0.125 + deep / 2.0),
        );
    }
    notes
        .moves
        .push("runs along X; a longer one: size [12,1,0.09]".into());
}

pub fn traffic_light(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.36, 3.4, 0.4]);
    let case = k.paint(Paint::new(
        "case",
        o.color.unwrap_or([0.025, 0.035, 0.03]),
        0.45,
    ));
    let pole = k.paint(Paint::metal(
        "pole",
        o.second.unwrap_or([0.36, 0.37, 0.38]),
        0.5,
    ));
    let tall = (w * 2.75).min(h * 0.6);
    let r = (w * 0.31).min(tall * 0.12);
    let y = h - tall / 2.0;
    let pr = (w * 0.16).min(0.07);
    k.add(
        0,
        pole,
        Mesh::cylinder(pr, h - tall * 0.1, 28),
        at(0.0, (h - tall * 0.1) / 2.0, -d * 0.28),
    );
    k.add(
        0,
        pole,
        turned(
            &[
                [0.0, 0.0],
                [pr * 2.0, 0.0],
                [pr * 2.0, 0.02],
                [pr * 1.1, 0.06],
                [0.0, 0.06],
            ],
            32,
        ),
        at(0.0, 0.0, -d * 0.28),
    );
    let deep = d * 0.42;
    k.add(
        0,
        case,
        block([w, tall, deep], w * 0.08),
        at(0.0, y, deep / 2.0 - d * 0.18),
    );
    let front = deep - d * 0.18;
    let colors = [
        ("red", [0.75, 0.02, 0.01]),
        ("yellow", [0.80, 0.42, 0.01]),
        ("green", [0.01, 0.50, 0.07]),
    ];
    for (i, (name, c)) in colors.into_iter().enumerate() {
        // Lit: green. Dark lenses still have their colour.
        let on = o.lit && i == 2;
        let lens = k.paint(Paint {
            coat: 0.8,
            emissive: if on { c.map(|v| v * 9.0) } else { [0.0; 3] },
            ..Paint::new(name, shade(c, if on { 1.0 } else { 0.22 }), 0.3)
        });
        let ly = y + (1.0 - i as f64) * tall * 0.31;
        let dome = [[0.0, 0.0], [r, 0.0], [r * 0.8, r * 0.14], [0.0, r * 0.24]];
        k.add(
            0,
            lens,
            turned_soft(&dome, None, 40),
            put([0.0, ly, front - 0.001], [90.0, 0.0, 0.0]),
        );
        // The hood over it.
        let hood: Vec<Vec<DVec3>> = [0.0, 1.0]
            .map(|t| {
                let out = t * d * 0.3;
                let ring = |r: f64, back: bool| {
                    let turn = move |j: i32| {
                        let j = if back { 20 - j } else { j };
                        let a = (-20.0 + f64::from(j) * 11.0f64).to_radians();
                        let cut = if t > 0.5 {
                            0.35 + 0.65 * a.sin().max(0.0)
                        } else {
                            1.0
                        };
                        DVec3::new(a.cos() * r, ly + a.sin() * r, front + out * cut)
                    };
                    (0..=20).map(turn).collect::<Vec<_>>()
                };
                let mut all = ring(r * 1.16, false);
                all.extend(ring(r * 1.10, true));
                all
            })
            .into();
        k.add(
            0,
            case,
            loft(&hood, [0, 0], 1, |_, _| 0).remove(0),
            DMat4::IDENTITY,
        );
    }
    notes.moves.push("lenses have the materials `{}_red_mat`, `{}_yellow_mat`, `{}_green_mat`: switch with value.animate {id, keys:{emissive:[[0,[7,0.2,0.1]],[60,[0,0,0]]]}}".into());
}

/// A sunshade on a pole.
pub fn parasol(k: &mut Kit, o: &Look) {
    let [w, h, d] = dims(o, [2.6, 2.5, 2.6]);
    let c = o.color.unwrap_or([0.62, 0.12, 0.08]);
    let cloth = k.paint(Paint {
        double_sided: true,
        ..Paint::cloth("cloth", c)
    });
    let other = k.paint(Paint {
        double_sided: true,
        ..Paint::cloth("stripes", o.second.unwrap_or([0.80, 0.77, 0.68]))
    });
    let wood = k.paint(Paint::wood("pole", [0.42, 0.26, 0.12]));
    let foot = k.paint(Paint::new("foot", [0.32, 0.32, 0.31], 0.85));
    let r = w.max(d) / 2.0;
    let place = DMat4::from_scale(DVec3::new(w / 2.0 / r, 1.0, d / 2.0 / r));
    let low = h * 0.79;
    let peak = h * 0.965;
    let pr = (r * 0.02).max(0.004);
    k.add(
        0,
        wood,
        rod([0.0, 0.02, 0.0], [0.0, h, 0.0], pr, 20),
        DMat4::IDENTITY,
    );
    let fr = r * 0.2;
    let line = [
        [0.0, 0.0],
        [fr, 0.0],
        [fr, h * 0.016],
        [fr * 0.9, h * 0.024],
        [pr * 2.0, h * 0.034],
        [pr * 1.6, h * 0.09],
        [0.0, h * 0.09],
    ];
    k.add(0, foot, turned(&line, 48), DMat4::IDENTITY);
    let sides = 8;
    let at_ = |a: f64, t: f64, up: f64| {
        // Between the ribs the cloth sags inwards.
        let part = (a * f64::from(sides) / TAU).rem_euclid(1.0);
        let sag = 1.0 - 0.055 * (PI * part).sin() * t;
        let y = peak - (peak - low) * (0.72 * t + 0.28 * t * t) - 0.02 * h * (PI * part).sin() * t;
        DVec3::new(a.cos() * r * t * sag, y + up, a.sin() * r * t * sag)
    };
    let (many, rows) = (sides as usize * 6, 8);
    let paint_of = |j: usize| {
        if (j / 6).is_multiple_of(2) {
            cloth
        } else {
            other
        }
    };
    for side in 0..sides as usize {
        let mut m = Mesh::default();
        for i in 0..=rows + 1 {
            for j in 0..=6 {
                let a = (side * 6 + j) as f64 / many as f64 * TAU;
                // The last row hangs down as an edge.
                let p = match i > rows {
                    true => {
                        let wave = 0.75 + 0.25 * (j as f64 / 6.0 * TAU * 2.0).cos();
                        at_(a, 1.0, 0.0) - DVec3::Y * h * 0.055 * wave
                    }
                    false => at_(a, (i as f64 / rows as f64).max(0.012), 0.0),
                };
                m.positions.push(p.to_array());
            }
        }
        for i in 0..=rows as u32 {
            for j in 0..6u32 {
                let a = i * 7 + j;
                m.faces.push(Face {
                    indices: vec![a, a + 1, a + 8, a + 7],
                    uvs: Vec::new(),
                    tag: None,
                });
            }
        }
        k.add(0, paint_of(side * 6), m, place);
        let a = side as f64 / f64::from(sides) * TAU;
        let rib: Vec<[f64; 3]> = (0..=6)
            .map(|i| (at_(a, f64::from(i) / 6.0 * 0.99, -0.008 * h)).to_array())
            .collect();
        k.add(0, wood, pipe(&rib, pr * 0.35, false, 6), place);
        let hub = [a.cos() * pr, h * 0.72, a.sin() * pr];
        let strut = [hub, at_(a, 0.5, -0.01 * h).to_array()];
        k.add(0, wood, pipe(&strut, pr * 0.3, false, 6), place);
    }
    k.add(
        0,
        wood,
        Mesh::cylinder(pr * 1.9, h * 0.03, 20),
        at(0.0, h * 0.72, 0.0),
    );
    k.add(
        0,
        wood,
        Mesh::uv_sphere(pr * 1.7, 20, 10),
        at(0.0, h - pr * 1.7, 0.0),
    );
}
