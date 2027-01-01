//! For a feast: balloons, a present, a cake, and a guitar.

use std::f64::consts::{PI, TAU};

use crate::household::dims;
use crate::kit::*;
use crate::{Look, Notes};
use engine3d_geometry::{sweep, Mesh};
use glam::{DMat4, DVec3};

const HERE: DMat4 = DMat4::IDENTITY;

pub fn balloons(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.95, 2.1, 0.95]);
    let first = o.color.unwrap_or([0.72, 0.02, 0.025]);
    let second = o.second.unwrap_or([0.02, 0.17, 0.62]);
    let colors = [
        ("balloon_1", first),
        ("balloon_2", second),
        ("balloon_3", [0.85, 0.50, 0.02]),
        ("balloon_4", [0.03, 0.42, 0.16]),
        ("balloon_5", [0.45, 0.06, 0.42]),
        ("balloon_6", first),
        ("balloon_7", second),
    ];
    let string = k.paint(Paint::new("strings", [0.75, 0.75, 0.75], 0.6));
    let weight = k.paint(Paint {
        coat: 0.6,
        ..Paint::new("weight", shade(first, 0.7), 0.4)
    });
    let (rx, ry, rz) = (w * 0.165, h * 0.095, d * 0.165);
    let low = h * 0.05;
    let foot = [
        [0.0, 0.0],
        [0.05, 0.0],
        [0.05, 0.5],
        [0.035, 1.0],
        [0.0, 1.0],
    ]
    .map(|p| [p[0] * w.min(d), p[1] * low]);
    k.add(0, weight, turned(&foot, 24), HERE);
    for (i, (name, c)) in colors.into_iter().enumerate() {
        let rubber = k.paint(Paint {
            coat: 1.0,
            sheen: shade(c, 0.5),
            ..Paint::new(name, c, 0.3)
        });
        // One in the middle on top, the others in a ring at two heights.
        let (x, y, z) = if i == 0 {
            (0.0, h - ry, 0.0)
        } else {
            let a = (i as f64 - 1.0) / 6.0 * TAU + 0.3 * (k.chance(i as i64, 1) - 0.5);
            let y = h * if i % 2 == 0 { 0.80 } else { 0.69 };
            (a.sin() * w * 0.32, y, a.cos() * d * 0.32)
        };
        let g = k.group(name, 0, [0.0, low, 0.0]);
        let shape: Vec<[f64; 2]> = (0..=32)
            .map(|j| {
                let a = f64::from(j) / 32.0 * PI;
                // Round above, drawn to the knot below.
                let pull = 1.0 - 0.14 * ((1.0 + a.cos()) / 2.0).powi(2);
                [
                    a.sin().max(0.0) * pull,
                    -a.cos() * (1.0 + 0.10 * (1.0 + a.cos()) / 2.0),
                ]
            })
            .collect();
        let out = DVec3::new(x, (y - low) * 2.2, z).normalize();
        let lean = glam::DQuat::from_rotation_arc(DVec3::Y, out);
        let place = DMat4::from_scale_rotation_translation(
            DVec3::new(rx, ry, rz),
            lean,
            DVec3::new(x, y - low, z),
        );
        k.add(g, rubber, turned(&shape, 40), place);
        let knot = [
            [0.0, -1.02],
            [0.09, -1.17],
            [0.07, -1.19],
            [0.03, -1.09],
            [0.0, -1.08],
        ];
        k.add(g, rubber, turned(&knot, 16), place);
        let end = place.transform_point3(DVec3::new(0.0, -1.1, 0.0));
        let bend = DVec3::new(end.x * 0.3, end.y * 0.55, end.z * 0.3);
        let line = [[0.0; 3], bend.to_array(), end.to_array()];
        k.add(g, string, pipe(&line, 0.0016 * (h / 2.1), true, 6), HERE);
    }
    notes.moves.push(
        "each balloon is a node `{}_balloon_1` to `_7` that sways about the weight: turn it a few degrees \
         about X and Z with `motion.formula`, e.g. 3*noise(t)"
            .into(),
    );
}

pub fn gift(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.3, 0.3, 0.3]);
    let paper = k.paint(Paint {
        coat: 0.5,
        ..Paint::new("paper", o.color.unwrap_or([0.55, 0.02, 0.03]), 0.4)
    });
    let satin = o.second.unwrap_or([0.86, 0.62, 0.20]);
    let ribbon = k.paint(Paint {
        sheen: shade(satin, 0.6),
        double_sided: true,
        ..Paint::new("ribbon", satin, 0.35)
    });
    let s = w.min(d);
    let (box_h, lid_h) = (h * 0.62, h * 0.18);
    let (round, band) = (s * 0.012, s * 0.13);
    let t = s * 0.006;
    k.add(
        0,
        paper,
        block([w * 0.95, box_h, d * 0.95], round),
        at(0.0, box_h / 2.0, 0.0),
    );
    for size in [
        [w * 0.95 + t, box_h - t, band],
        [band, box_h - t, d * 0.95 + t],
    ] {
        k.add(0, ribbon, block(size, t * 0.3), at(0.0, box_h / 2.0, 0.0));
    }
    let lid = k.group("lid", 0, [0.0, box_h, 0.0]);
    k.add(
        lid,
        paper,
        block([w, lid_h, d], round),
        at(0.0, lid_h * 0.3, 0.0),
    );
    for size in [[w + t, lid_h + t, band], [band, lid_h + t, d + t]] {
        k.add(lid, ribbon, block(size, t * 0.3), at(0.0, lid_h * 0.3, 0.0));
    }
    // The bow: loops of ribbon, two ends, and the knot.
    let top = lid_h * 0.8 + t;
    let rise = h - box_h - top;
    let wide = band * 0.8;
    let strip = |line: &[DVec3], across: DVec3, wide: &dyn Fn(f64) -> f64| {
        let n = line.len() as u32 - 1;
        let mut m = Mesh::default();
        for (i, p) in line.iter().enumerate() {
            let half = across * wide(i as f64 / f64::from(n)) / 2.0;
            m.positions.push((*p - half).to_array());
            m.positions.push((*p + half).to_array());
        }
        for i in 0..n {
            m.faces.push(engine3d_geometry::Face {
                indices: vec![2 * i, 2 * i + 1, 2 * i + 3, 2 * i + 2],
                uvs: Vec::new(),
                tag: None,
            });
        }
        m
    };
    for (i, (deg, long, high)) in [
        (20.0, 0.36, 0.95),
        (200.0, 0.36, 0.95),
        (80.0, 0.30, 0.80),
        (260.0, 0.30, 0.80),
        (140.0, 0.27, 1.0),
        (320.0, 0.27, 1.0),
    ]
    .into_iter()
    .enumerate()
    {
        let (sin, cos) = f64::to_radians(deg).sin_cos();
        let (out, across) = (DVec3::new(cos, 0.0, sin), DVec3::new(-sin, 0.0, cos));
        let line: Vec<DVec3> = (0..=28)
            .map(|j| {
                let a = f64::from(j) / 28.0 * TAU;
                let far = (1.0 - a.cos()) / 2.0;
                let y = rise * high * (0.10 + 0.5 * far - 0.42 * a.sin() * far.sqrt());
                out * (far * long * s) + DVec3::Y * (top + y.max(t * f64::from(i as u32 % 2)))
            })
            .collect();
        let m = strip(&line, across, &|u| {
            wide * (0.45 + 0.55 * (u * PI).sin().powf(0.6))
        });
        k.add(lid, ribbon, m, HERE);
    }
    for deg in [50.0, 232.0] {
        let (sin, cos) = f64::to_radians(deg).sin_cos();
        let (out, across) = (DVec3::new(cos, 0.0, sin), DVec3::new(-sin, 0.0, cos));
        let line: Vec<DVec3> = (0..=16)
            .map(|j| {
                let u = f64::from(j) / 16.0;
                let y = rise * 0.10 * (u * 9.0).sin().abs() * (1.0 - u * 0.4);
                out * (u * 0.46 * s) + DVec3::Y * (top + t + y)
            })
            .collect();
        k.add(lid, ribbon, strip(&line, across, &|_| wide * 0.8), HERE);
    }
    let knot = soft_block([band * 0.62, rise * 0.35, band * 0.62], band * 0.2, 4);
    k.add(lid, ribbon, knot, at(0.0, top + rise * 0.18, 0.0));
    notes
        .moves
        .push("`{}_lid` comes off: lift it along Y".into());
}

pub fn cake(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.32, 0.30, 0.32]);
    let icing = k.paint(Paint {
        coat: 0.3,
        ..Paint::new("icing", o.color.unwrap_or([0.86, 0.79, 0.70]), 0.5)
    });
    let glaze = k.paint(Paint {
        coat: 1.0,
        ..Paint::new("glaze", o.second.unwrap_or([0.10, 0.032, 0.014]), 0.25)
    });
    let berry = k.paint(Paint {
        coat: 0.8,
        ..Paint::new("berries", [0.48, 0.008, 0.012], 0.3)
    });
    let china = k.paint(Paint {
        coat: 1.0,
        ..Paint::new("stand", [0.74, 0.75, 0.76], 0.2)
    });
    let sticks = [[0.10, 0.34, 0.62], [0.75, 0.22, 0.32], [0.80, 0.62, 0.12]];
    let candles: Vec<usize> = sticks
        .iter()
        .enumerate()
        .map(|(i, c)| k.paint(Paint::new(format!("candle_{}", i + 1), *c, 0.45)))
        .collect();
    let wick = k.paint(Paint::new("wicks", [0.02; 3], 0.9));
    // Everything for a width and depth of 1, drawn to the asked ones.
    let size = DMat4::from_scale(DVec3::new(w, h, d));
    let stand = [
        [0.0, 0.0],
        [0.24, 0.0],
        [0.22, 0.02],
        [0.07, 0.05],
        [0.06, 0.11],
        [0.20, 0.135],
        [0.49, 0.14],
        [0.5, 0.155],
        [0.48, 0.16],
        [0.0, 0.155],
    ];
    k.add(0, china, turned(&stand, 64), size);
    let tier = |r: f64, y0: f64, y1: f64| {
        let e = 0.022;
        let mut p = vec![[0.0, y0], [r, y0]];
        p.extend(quarter(6).map(|(s, c)| [r - e + e * c, y1 - e + e * s]));
        p.push([0.0, y1]);
        p
    };
    let tiers = [(0.415, 0.155, 0.44), (0.27, 0.44, 0.66)];
    for (n, (r, y0, y1)) in tiers.into_iter().enumerate() {
        k.add(0, icing, turned(&tier(r, y0, y1), 72), size);
        // Beads of cream round its foot.
        let beads = (r * 74.0).round() as usize;
        for a in ring_places(beads) {
            let bead = put([0.0; 3], [0.0; 3])
                * at(
                    w * (r + 0.008) * a.sin(),
                    h * (y0 + 0.018),
                    d * (r + 0.008) * a.cos(),
                )
                * DMat4::from_scale(DVec3::new(w * 0.037, h * 0.036, d * 0.037));
            k.add(0, icing, Mesh::uv_sphere(0.5, 12, 8), bead);
        }
        // The glaze: a lid that runs down in drops of different length.
        let drops = (r * 40.0).round();
        let around = 180usize;
        let long = |a: f64| {
            let at = a / TAU * drops;
            let which = at.floor() as i64;
            let near = (at.fract() * TAU).cos() * -0.5 + 0.5;
            let deep = 0.25 + 0.75 * k.chance(which, 20 + n as i64);
            0.022 + (y1 - y0) * 0.52 * deep * near.powf(1.5)
        };
        let g = 0.008;
        let rings: Vec<Vec<DVec3>> = (0..=14)
            .map(|i| {
                ring_places(around)
                    .map(|a| {
                        let run = long(a);
                        let (rr, y) = match i {
                            0 => (r * 0.5, y1 + g),
                            1..=6 => {
                                let (s, c) = (f64::from(i - 1) / 5.0 * PI / 2.0).sin_cos();
                                let e = 0.022 + g;
                                (r - 0.022 + e * s, y1 - 0.022 + e * c)
                            }
                            7..=12 => {
                                let u = f64::from(i - 6) / 6.0;
                                let swell = 1.0 + 0.9 * u * u;
                                (r + g * swell, y1 - 0.022 - run * u)
                            }
                            13 => (r + g * 0.9, y1 - 0.026 - run * 1.07),
                            _ => (r - 0.004, y1 - 0.024 - run * 1.05),
                        };
                        DVec3::new(rr * a.sin(), y, rr * a.cos())
                    })
                    .collect()
            })
            .collect();
        let mut coat = loft(&rings, [0, 1], 2, |_, _| 0);
        k.add(0, glaze, coat.remove(0), size);
    }
    for (i, a) in ring_places(10).enumerate() {
        let r = 0.345;
        let b = at(w * r * a.sin(), h * 0.475, d * r * a.cos())
            * DMat4::from_scale(DVec3::new(w * 0.085, h * 0.085, d * 0.085));
        k.add(
            0,
            berry,
            Mesh::uv_sphere(0.5, 20, 12),
            b * at(0.0, 0.06 * k.chance(i as i64, 3), 0.0),
        );
    }
    let fire = k.paint(Paint {
        emissive: if o.lit { [26.0, 13.0, 3.6] } else { [0.0; 3] },
        ..Paint::new("flames", [0.0; 3], 1.0)
    });
    for (i, a) in ring_places(6).enumerate() {
        let (x, z) = (w * 0.17 * a.sin(), d * 0.17 * a.cos());
        let (low, top) = (h * 0.65, h * 0.87);
        let thick = w.min(d) * 0.012;
        k.add(
            0,
            candles[i % 3],
            rod([x, low, z], [x, top, z], thick, 16),
            HERE,
        );
        k.add(
            0,
            wick,
            rod([x, top, z], [x, top + h * 0.022, z], thick * 0.14, 6),
            HERE,
        );
        if o.lit {
            let f = thick * 0.85;
            let high = h * 0.1;
            let drop = [
                [0.0, 0.0],
                [f * 0.7, high * 0.1],
                [f, high * 0.28],
                [f * 0.7, high * 0.55],
                [f * 0.26, high * 0.82],
                [0.0, high],
            ];
            k.add(
                0,
                fire,
                turned_soft(&drop, None, 16),
                at(x, top + h * 0.015, z),
            );
        }
    }
    if o.lit {
        notes.light = Some(([0.0, h * 1.0, 0.0], 60.0, w * 0.15));
        notes.moves.push(
            "flickers with value.animate {id:\"{}_light\", flicker}; out: `lit: false`".into(),
        );
    }
}

pub fn guitar(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = dims(o, [0.38, 1.02, 0.12]);
    let by = DMat4::from_scale(DVec3::new(w / 0.38, h / 1.02, d / 0.12));
    let top = k.paint(Paint {
        coat: 1.0,
        ..Paint::wood("top", o.color.unwrap_or([0.62, 0.34, 0.11]))
    });
    let side = o.second.unwrap_or([0.16, 0.055, 0.022]);
    let sides = k.paint(Paint {
        coat: 1.0,
        ..Paint::wood("sides", side)
    });
    let ebony = k.paint(Paint::new("fingerboard", [0.025, 0.017, 0.013], 0.45));
    let bone = k.paint(Paint::new("bone", [0.78, 0.74, 0.64], 0.4));
    let metal = k.paint(Paint::metal("metal", [0.72, 0.70, 0.66], 0.22));
    let hollow = k.paint(Paint::new("inside", [0.012, 0.008, 0.005], 0.9));
    // Half its width up the body: a wide hip, a waist, and shoulders.
    let half = [
        [0.0, 0.0],
        [0.012, 0.075],
        [0.05, 0.145],
        [0.12, 0.187],
        [0.19, 0.178],
        [0.265, 0.132],
        [0.33, 0.126],
        [0.40, 0.142],
        [0.455, 0.118],
        [0.48, 0.072],
        [0.49, 0.0],
    ];
    let n = 56;
    let right: Vec<[f64; 2]> = (0..=n)
        .map(|i| {
            let y = 0.49 * (0.5 - 0.5 * (f64::from(i) / f64::from(n) * PI).cos());
            [curve(&half, y), y]
        })
        .collect();
    let outline = |grow: f64| -> Vec<[f64; 2]> {
        let g = |p: &[f64; 2], s: f64| [s * p[0] * grow, 0.245 + (p[1] - 0.245) * grow];
        let mut all: Vec<[f64; 2]> = right.iter().map(|p| g(p, 1.0)).collect();
        all.extend(right[1..right.len() - 1].iter().rev().map(|p| g(p, -1.0)));
        all
    };
    let hole: Vec<[f64; 2]> = ring_places(48)
        .map(|a| [0.048 * a.cos(), 0.335 + 0.048 * a.sin()])
        .collect();
    k.add(
        0,
        sides,
        plate(&outline(1.0), &[], 0.092, 0.004),
        by * at(0.0, 0.0, -0.008),
    );
    k.add(
        0,
        hollow,
        plate(&hole, &[], 0.002, 0.0),
        by * at(0.0, 0.0, 0.0395),
    );
    k.add(
        0,
        top,
        plate(&outline(0.985), &[hole], 0.006, 0.002),
        by * at(0.0, 0.0, 0.0415),
    );
    for (r, p, thick) in [
        (0.053, ebony, 0.0016),
        (0.058, bone, 0.0008),
        (0.062, ebony, 0.0012),
    ] {
        let line: Vec<[f64; 3]> = (0..=48)
            .map(|i| {
                let (s, c) = (f64::from(i) / 48.0 * TAU).sin_cos();
                [r * c, 0.335 + r * s, 0.0445]
            })
            .collect();
        k.add(0, p, pipe(&line, thick, false, 6), by);
    }
    // Neck, fingerboard with frets, and head.
    let (front, nut) = (0.0515, 0.86);
    let neck = sweep::tube(
        &[[0.0, 0.42, 0.034], [0.0, 0.50, 0.036], [0.0, nut, 0.038]],
        &[0.022, 0.0225, 0.020],
        false,
        1,
        24,
        false,
    );
    let flat = DMat4::from_translation(DVec3::new(0.0, 0.0, 0.018))
        * DMat4::from_scale(DVec3::new(1.15, 1.0, 0.62));
    k.add(
        0,
        sides,
        neck.map(|t| t.mesh).unwrap_or_default(),
        by * flat,
    );
    let board = [
        [-0.028, 0.385],
        [0.028, 0.385],
        [0.0235, nut],
        [-0.0235, nut],
    ];
    k.add(
        0,
        ebony,
        plate(&board, &[], 0.007, 0.001),
        by * at(0.0, 0.0, front - 0.0035),
    );
    let bridge = 0.17;
    let length = nut - bridge;
    for i in 1..=19 {
        let y = bridge + length * 0.5f64.powf(f64::from(i) / 12.0);
        let x = 0.0235 + (0.028 - 0.0235) * (nut - y) / (nut - 0.385);
        k.add(0, metal, rod([-x, y, front], [x, y, front], 0.0009, 6), by);
        if matches!(i, 3 | 5 | 7 | 9 | 12 | 15) {
            let y = y + length * 0.5f64.powf(f64::from(i) / 12.0) * 0.03;
            k.add(
                0,
                bone,
                Mesh::uv_sphere(0.0034, 12, 8),
                by * at(0.0, y, front - 0.0026),
            );
        }
    }
    k.add(
        0,
        bone,
        block([0.048, 0.005, 0.011], 0.001),
        by * at(0.0, nut, front - 0.002),
    );
    k.add(
        0,
        ebony,
        block([0.16, 0.028, 0.009], 0.003),
        by * at(0.0, bridge - 0.004, 0.048),
    );
    k.add(
        0,
        bone,
        block([0.074, 0.0026, 0.006], 0.001),
        by * at(0.0, bridge, 0.0545),
    );
    let head = [
        [-0.023, nut],
        [0.023, nut],
        [0.036, nut + 0.03],
        [0.038, nut + 0.15],
        [0.012, nut + 0.158],
        [0.0, nut + 0.152],
        [-0.012, nut + 0.158],
        [-0.038, nut + 0.15],
        [-0.036, nut + 0.03],
    ];
    k.add(
        0,
        sides,
        plate(&head, &[], 0.014, 0.003),
        by * at(0.0, 0.0, front - 0.010),
    );
    for i in 0..6 {
        let x = (f64::from(i) - 2.5) * 0.0073;
        let s = f64::signum(x);
        // The outer strings go to the lowest pegs.
        let row = if i < 3 {
            f64::from(i)
        } else {
            f64::from(5 - i)
        };
        let peg = [s * 0.024, nut + 0.045 + row * 0.04, front + 0.005];
        let line = [
            [x * 1.45, bridge - 0.012, 0.0525],
            [x * 1.45, bridge, 0.058],
            [x, nut, front + 0.0045],
            peg,
        ];
        let thick = 0.00055 - 0.00007 * f64::from(i);
        k.add(0, metal, pipe(&line, thick, false, 6), by);
        k.add(
            0,
            bone,
            Mesh::uv_sphere(0.003, 12, 8),
            by * at(x * 1.45, bridge - 0.013, 0.0525),
        );
        k.add(
            0,
            metal,
            rod(
                [peg[0], peg[1], front - 0.004],
                [peg[0], peg[1], front + 0.009],
                0.003,
                12,
            ),
            by,
        );
        k.add(
            0,
            metal,
            rod(
                [s * 0.03, peg[1], front - 0.011],
                [s * 0.052, peg[1], front - 0.011],
                0.002,
                8,
            ),
            by,
        );
        k.add(
            0,
            bone,
            soft_block([0.012, 0.016, 0.007], 0.003, 3),
            by * at(s * 0.056, peg[1], front - 0.011),
        );
    }
    notes.moves.push(
        "stands upright, strings towards +Z: lean it on a wall with `facing_deg` and a parent node turned about X, or lay it down"
            .into(),
    );
}
