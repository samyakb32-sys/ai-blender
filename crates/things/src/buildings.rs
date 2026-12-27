//! Houses, blocks, towers, shops, barns and a room to furnish. Glass is dark and hides that
//! there is nothing behind it; doors are groups about their hinges.

use std::borrow::Cow;

use engine3d_geometry::noise::Pattern;
use engine3d_geometry::sweep;
use glam::DMat4;

use crate::kit::*;
use crate::{Look, Notes};

struct Paints {
    wall: usize,
    trim: usize,
    glass: usize,
    lit: usize,
    dark: usize,
}

/// A wall's picture by its colour.
pub(crate) fn plaster(name: impl Into<Cow<'static, str>>, c: [f64; 3]) -> Paint {
    Paint {
        picture: Some(Picture {
            kind: Pattern::Noise,
            colors: vec![shade(c, 0.90), shade(c, 1.06)],
            repeat: 2,
            metres: [3.0, 3.0],
            bump: 0.35,
            grain: false,
        }),
        ..Paint::new(name, c, 0.92)
    }
}

pub(crate) fn bricks(name: impl Into<Cow<'static, str>>, c: [f64; 3]) -> Paint {
    Paint {
        picture: Some(Picture {
            kind: Pattern::Bricks,
            colors: vec![shade(c, 1.15), shade(c, 0.62), [0.42, 0.39, 0.35]],
            repeat: 5,
            // Bricks of 24 by 8 cm.
            metres: [1.2, 0.8],
            bump: 0.8,
            grain: false,
        }),
        ..Paint::new(name, c, 0.9)
    }
}

pub(crate) fn shingles(c: [f64; 3]) -> Paint {
    Paint {
        picture: Some(Picture {
            kind: Pattern::Bricks,
            colors: vec![shade(c, 1.25), shade(c, 0.7), shade(c, 0.25)],
            repeat: 4,
            metres: [1.1, 1.9],
            bump: 2.0,
            grain: false,
        }),
        ..Paint::new("roof", c, 0.85)
    }
}

pub(crate) fn boards(name: impl Into<Cow<'static, str>>, c: [f64; 3], across: f64) -> Paint {
    Paint {
        picture: Some(Picture {
            kind: Pattern::Planks,
            colors: vec![shade(c, 1.2), shade(c, 0.6), shade(c, 0.12)],
            repeat: 6,
            metres: [across, 3.6],
            bump: 0.8,
            grain: false,
        }),
        ..Paint::new(name, c, 0.7)
    }
}

fn paints(k: &mut Kit, wall: Paint) -> Paints {
    Paints {
        wall: k.paint(wall),
        trim: k.paint(Paint::new("trim", [0.74, 0.73, 0.70], 0.55)),
        glass: k.paint(Paint {
            coat: 1.0,
            ..Paint::new("glass", [0.016, 0.022, 0.028], 0.05)
        }),
        lit: k.paint(Paint {
            emissive: [0.95, 0.50, 0.17],
            coat: 0.6,
            ..Paint::new("window", [0.7, 0.55, 0.35], 0.3)
        }),
        dark: k.paint(Paint::new("dark", [0.02, 0.02, 0.022], 0.6)),
    }
}

/// An opening: its left, bottom, width and height, and in how many panes.
#[derive(Clone, Copy)]
struct Window {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    panes: [usize; 2],
    sill: bool,
}

/// A wall seen from outside: x to the right, y up, its outside at z = 0.
struct Wall {
    place: DMat4,
    thick: f64,
}

impl Wall {
    /// `front`, `right`, `back` or `left` of a building of w x d.
    fn of(side: usize, w: f64, d: f64, thick: f64) -> Wall {
        let place = match side {
            0 => at(0.0, 0.0, d / 2.0),
            1 => put([w / 2.0, 0.0, 0.0], [0.0, 90.0, 0.0]),
            2 => put([0.0, 0.0, -d / 2.0], [0.0, 180.0, 0.0]),
            _ => put([-w / 2.0, 0.0, 0.0], [0.0, -90.0, 0.0]),
        };
        Wall { place, thick }
    }

    fn build(&self, k: &mut Kit, p: &Paints, outline: &[[f64; 2]], open: &[Window], o: &Look) {
        let holes: Vec<Vec<[f64; 2]>> = open
            .iter()
            .map(|w| rect(w.x, w.y, w.x + w.w, w.y + w.h))
            .collect();
        let m = plate(outline, &holes, self.thick, 0.0);
        k.add(0, p.wall, m, self.place * at(0.0, 0.0, -self.thick / 2.0));
        for (i, w) in open.iter().enumerate() {
            let key = (self.place.w_axis.x * 31.0 + self.place.w_axis.z * 17.0) as i64;
            let on = o.lit && k.chance(key * 1000 + i as i64, (w.y * 10.0) as i64) < 0.42;
            self.window(k, p, *w, on);
        }
    }

    fn window(&self, k: &mut Kit, p: &Paints, w: Window, on: bool) {
        let (cx, cy) = (w.x + w.w / 2.0, w.y + w.h / 2.0);
        let z = -(self.thick * 0.45).min(0.14);
        let pane = block([w.w, w.h, 0.02], 0.0);
        k.add(
            0,
            if on { p.lit } else { p.glass },
            pane,
            self.place * at(cx, cy, z - 0.02),
        );
        let f = (w.w.min(w.h) * 0.06).clamp(0.04, 0.09);
        let hole = |a: usize, b: usize| {
            let (pw, ph) = (w.w / w.panes[0] as f64, w.h / w.panes[1] as f64);
            let (x, y) = (-w.w / 2.0 + pw * a as f64, -w.h / 2.0 + ph * b as f64);
            let edge = |i: usize, n: usize| if i == 0 || i == n { f } else { f * 0.4 };
            rect(
                x + edge(a, w.panes[0]),
                y + edge(b, w.panes[1]),
                x + pw - edge(a + 1, w.panes[0]),
                y + ph - edge(b + 1, w.panes[1]),
            )
        };
        let mut holes = Vec::new();
        for a in 0..w.panes[0] {
            for b in 0..w.panes[1] {
                holes.push(hole(a, b));
            }
        }
        let outer = rect(-w.w / 2.0, -w.h / 2.0, w.w / 2.0, w.h / 2.0);
        k.add(
            0,
            p.trim,
            plate(&outer, &holes, 0.06, 0.0),
            self.place * at(cx, cy, z + 0.01),
        );
        if w.sill {
            let sill = block([w.w + 0.16, 0.05, 0.20], 0.008);
            k.add(0, p.trim, sill, self.place * at(cx, w.y - 0.02, 0.03));
        }
    }

    /// A door that opens outwards, hinged on its left, with a frame round it.
    #[allow(clippy::too_many_arguments)]
    fn door(
        &self,
        k: &mut Kit,
        p: &Paints,
        name: &str,
        leaf: usize,
        knob: usize,
        x: f64,
        y: f64,
        [w, h]: [f64; 2],
    ) {
        let f = 0.08;
        let outer = [
            [-w / 2.0 - f, 0.0],
            [-w / 2.0, 0.0],
            [-w / 2.0, h],
            [w / 2.0, h],
            [w / 2.0, 0.0],
            [w / 2.0 + f, 0.0],
            [w / 2.0 + f, h + f],
            [-w / 2.0 - f, h + f],
        ];
        let deep = self.thick + 0.05;
        k.add(
            0,
            p.trim,
            plate(&outer, &[], deep, 0.0),
            self.place * at(x, y, 0.025 - deep / 2.0),
        );
        // So that an open door does not show an empty house.
        k.add(
            0,
            p.dark,
            block([w, h, 0.02], 0.0),
            self.place * at(x, y + h / 2.0, -self.thick + 0.02),
        );
        // Its hinge, in the thing's own axes.
        let hinge = self
            .place
            .transform_point3(glam::DVec3::new(x - w / 2.0, y, -0.06));
        let g = k.group(name, 0, hinge.to_array());
        let turn = DMat4::from_quat(self.place.to_scale_rotation_translation().1);
        let gap = 0.004;
        let (lw, lh) = (w - 2.0 * gap, h - 2.0 * gap);
        let mut holes = Vec::new();
        for (a, b) in [(0.10, 0.44), (0.52, 0.93)] {
            for s in [0, 1] {
                let x0 = 0.12 + s as f64 * (lw / 2.0 - 0.07);
                holes.push(rect(x0, lh * a, x0 + lw / 2.0 - 0.17, lh * b));
            }
        }
        let m = plate(&rect(0.0, 0.0, lw, lh), &holes, 0.045, 0.004);
        k.add(g, leaf, m, turn * at(gap, gap, 0.0));
        let back = block([lw - 0.1, lh - 0.1, 0.018], 0.0);
        k.add(
            g,
            leaf,
            back,
            turn * at(gap + lw / 2.0, gap + lh / 2.0, -0.004),
        );
        let ball = turned_soft(
            &[
                [0.0, 0.0],
                [0.012, 0.0],
                [0.012, 0.03],
                [0.03, 0.045],
                [0.026, 0.07],
                [0.0, 0.078],
            ],
            None,
            20,
        );
        let place = turn * at(lw - 0.07, h * 0.48, 0.02) * put([0.0; 3], [90.0, 0.0, 0.0]);
        k.add(g, knob, ball, place);
    }
}

/// `n` places in the middle of equal shares of a width.
fn shares(width: f64, n: usize) -> impl Iterator<Item = f64> {
    (0..n).map(move |i| (-0.5 + (i as f64 + 0.5) / n as f64) * width)
}

/// How many fit in a length; huge buildings get larger windows, not thousands of them.
fn count(length: f64, each: f64) -> usize {
    (length / each).round().clamp(1.0, 48.0) as usize
}

/// Two slabs that meet at a ridge along x, over a building of w x d.
#[allow(clippy::too_many_arguments)]
fn gable_roof(
    k: &mut Kit,
    roof: usize,
    trim: usize,
    w: f64,
    d: f64,
    eaves: f64,
    rise: f64,
    over: f64,
) {
    let slope = rise.atan2(d / 2.0);
    let long = (d / 2.0 + over) / slope.cos();
    let t = 0.16;
    for s in [1.0, -1.0] {
        let slab = block([w + 2.0 * over * 0.7, long, t], 0.012);
        let mid = (d / 2.0 + over) / 2.0;
        let y = eaves + rise - mid * slope.tan();
        let up = t / 2.0 / slope.cos();
        let turn = if s > 0.0 { 0.0 } else { 180.0 };
        let place = put([0.0, y + up, s * mid], [0.0, turn, 0.0])
            * put([0.0; 3], [slope.to_degrees() - 90.0, 0.0, 0.0]);
        k.add_laid(0, roof, slab, place);
        // The board along the eaves and its gutter.
        let edge = eaves + rise - (d / 2.0 + over) * slope.tan();
        k.add(
            0,
            trim,
            block([w + 2.0 * over * 0.7, 0.17, 0.03], 0.004),
            at(0.0, edge + 0.06, s * (d / 2.0 + over - 0.01)),
        );
        let half = w / 2.0 + over * 0.7;
        let z = s * (d / 2.0 + over + 0.055);
        k.add(
            0,
            trim,
            rod([-half, edge + 0.09, z], [half, edge + 0.09, z], 0.055, 12),
            at(0.0, 0.0, 0.0),
        );
    }
    // Boards up the gable's edge.
    for x in [-1.0, 1.0] {
        for s in [1.0, -1.0] {
            let turn = if s > 0.0 { 0.0 } else { 180.0 };
            let mid = (d / 2.0 + over) / 2.0;
            let y = eaves + rise - mid * slope.tan();
            let place = put(
                [x * (w / 2.0 + over * 0.7 - 0.02), y - 0.05, s * mid],
                [0.0, turn, 0.0],
            ) * put([0.0; 3], [slope.to_degrees() - 90.0, 0.0, 0.0]);
            k.add(0, trim, block([0.035, long - 0.02, 0.16], 0.004), place);
        }
    }
    let half = w / 2.0 + over * 0.7;
    let top = eaves + rise + t / slope.cos() - 0.03;
    k.add(
        0,
        roof,
        rod([-half, top, 0.0], [half, top, 0.0], 0.10, 14),
        at(0.0, 0.0, 0.0),
    );
}

pub fn house(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let floors = o.floors.unwrap_or(2).min(6) as usize;
    notes.floors = Some(floors);
    let base = 0.35;
    let [w, h, d] = o
        .size
        .unwrap_or([9.5, base + 2.75 * floors as f64 + 3.3, 8.0]);
    let rise = (d / 2.0 * 0.82).min(h * 0.5);
    let eaves = h - rise;
    let each = (eaves - base) / floors as f64;
    let p = paints(k, plaster("wall", o.color.unwrap_or([0.70, 0.60, 0.43])));
    let roof = k.paint(shingles(o.second.unwrap_or([0.24, 0.075, 0.045])));
    let stone = k.paint(Paint::new("stone", [0.24, 0.23, 0.21], 0.9));
    let red = k.paint(bricks("chimney", [0.33, 0.12, 0.075]));
    let leaf = k.paint(Paint {
        coat: 0.6,
        ..Paint::new("leaf", [0.045, 0.13, 0.12], 0.4)
    });
    let brass = k.paint(Paint::metal("brass", [0.75, 0.55, 0.25], 0.3));
    let t = 0.3;
    k.add(
        0,
        stone,
        block([w + 0.12, base, d + 0.12], 0.02),
        at(0.0, base / 2.0, 0.0),
    );
    let (ww, wh) = (1.1f64.min(w * 0.2), (each * 0.5).min(1.45));
    let door = [1.0, (each * 0.8).min(2.15)];
    for side in 0..4usize {
        let wall = Wall::of(side, w, d, t);
        let gable = side % 2 == 1;
        let long = if gable { d } else { w };
        let n = count(long, if gable { 3.0 } else { 2.5 });
        // The door takes the middle, so an even row leaves out nothing and an odd one its middle.
        let n = if side == 0 && n.is_multiple_of(2) {
            n + 1
        } else {
            n
        };
        let mut open = Vec::new();
        for f in 0..floors {
            let y = base + each * f as f64 + each * 0.30;
            for x in shares(long - 0.8, n) {
                if side == 0 && f == 0 && x.abs() < 1e-6 {
                    continue;
                }
                open.push(Window {
                    x: x - ww / 2.0,
                    y,
                    w: ww,
                    h: wh,
                    panes: [2, 2],
                    sill: true,
                });
            }
        }
        let half = long / 2.0 - if gable { t } else { 0.0 };
        let mut outline = vec![[-half, base], [half, base], [half, eaves]];
        if gable {
            let cut = rise * (1.0 - half / (d / 2.0));
            outline[2][1] += cut;
            outline.push([0.0, eaves + rise]);
            outline.push([-half, eaves + cut]);
            if rise > 2.4 {
                open.push(Window {
                    x: -0.45,
                    y: eaves + rise * 0.22,
                    w: 0.9,
                    h: 1.1,
                    panes: [2, 2],
                    sill: true,
                });
            }
        } else {
            outline.push([-half, eaves]);
        }
        if side == 0 {
            // The wall is cut for the door as well.
            let [dw, dh] = door;
            outline.splice(
                1..1,
                [
                    [-dw / 2.0, base],
                    [-dw / 2.0, base + dh],
                    [dw / 2.0, base + dh],
                    [dw / 2.0, base],
                ],
            );
        }
        wall.build(k, &p, &outline, &open, o);
        if side == 0 {
            wall.door(k, &p, "door", leaf, brass, 0.0, base, door);
            // Steps and a little roof.
            for i in 0..2 {
                let y = base * (1.0 - 0.5 * i as f64);
                let deep = 0.75 + 0.32 * i as f64;
                k.add(
                    0,
                    stone,
                    block([1.7 + 0.3 * i as f64, y, deep], 0.015),
                    at(0.0, y / 2.0, d / 2.0 + deep / 2.0),
                );
            }
            // One floor's eaves shelter the door themselves.
            if base + door[1] + 0.9 > eaves {
                continue;
            }
            let y = base + door[1] + 0.42;
            let slab = put([0.0, y, d / 2.0 + 0.42], [20.0, 0.0, 0.0]);
            k.add(0, p.trim, block([1.9, 0.06, 1.0], 0.01), slab);
            k.add_laid(
                0,
                roof,
                block([2.0, 1.05, 0.05], 0.01),
                slab * put([0.0, 0.055, 0.0], [-90.0, 0.0, 0.0]),
            );
            for x in [-0.78, 0.78] {
                let brace = [[x, y - 0.75, d / 2.0], [x, y - 0.18, d / 2.0 + 0.62]];
                k.add(
                    0,
                    p.trim,
                    rod(brace[0], brace[1], 0.03, 8),
                    at(0.0, 0.0, 0.0),
                );
            }
        }
    }
    gable_roof(k, roof, p.trim, w, d, eaves, rise, 0.45);
    let (cx, cz) = (w * 0.27, -d * 0.17);
    let top = h + 0.65;
    let foot = eaves + rise * 0.3;
    k.add(
        0,
        red,
        block([0.62, top - foot, 0.62], 0.0),
        at(cx, (top + foot) / 2.0, cz),
    );
    k.add(
        0,
        stone,
        block([0.78, 0.09, 0.78], 0.015),
        at(cx, top + 0.03, cz),
    );
    for z in [-0.15, 0.15] {
        let pot = sweep::lathe(&[[0.10, 0.0], [0.085, 0.3]], Some(0.02), false, 1, 20);
        k.add(0, red, pot.unwrap_or_default(), at(cx, top + 0.07, cz + z));
    }
    for x in [-1.0, 1.0] {
        let z = d / 2.0 + 0.06;
        // From the gutter in under the roof to the wall.
        let top = eaves - 0.42 * rise / (d / 2.0) - 0.05;
        let path = [
            [x * (w / 2.0 - 0.12), top, z + 0.42],
            [x * (w / 2.0 - 0.12), top - 0.22, z],
            [x * (w / 2.0 - 0.12), 0.05, z],
        ];
        k.add(0, p.trim, pipe(&path, 0.045, false, 12), at(0.0, 0.0, 0.0));
    }
    notes
        .moves
        .push("`{}_door` opens by turning about Y to -100 degrees; nothing is inside".into());
}

/// A flat roof with a raised edge.
fn flat_roof(k: &mut Kit, wall: usize, cap: usize, [w, h, d]: [f64; 3], edge: f64) {
    let t = 0.3;
    k.add(
        0,
        cap,
        block([w - 0.1, 0.1, d - 0.1], 0.0),
        at(0.0, h - 0.05, 0.0),
    );
    for (sx, sz) in [(0.0, 1.0), (0.0, -1.0), (1.0, 0.0), (-1.0, 0.0f64)] {
        let long = if sx == 0.0 {
            [w, edge, t]
        } else {
            [t, edge, d - 2.0 * t]
        };
        let x = sx * (w - t) / 2.0;
        let z = sz * (d - t) / 2.0;
        k.add(0, wall, block(long, 0.0), at(x, h + edge / 2.0, z));
        let rim = if sx == 0.0 {
            [w + 0.1, 0.08, t + 0.1]
        } else {
            [t + 0.1, 0.08, d - 2.0 * t]
        };
        k.add(0, cap, block(rim, 0.01), at(x, h + edge + 0.03, z));
    }
}

pub fn apartments(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let floors = o.floors.unwrap_or(5).min(40) as usize;
    notes.floors = Some(floors);
    let [w, h, d] = o.size.unwrap_or([18.0, 3.0 * floors as f64 + 1.3, 12.0]);
    let edge = 0.9f64.min(h * 0.1);
    let top = h - edge;
    let each = (top - 0.4) / floors as f64;
    let p = paints(k, bricks("wall", o.color.unwrap_or([0.36, 0.15, 0.095])));
    let slab = k.paint(Paint::new(
        "concrete",
        o.second.unwrap_or([0.46, 0.45, 0.42]),
        0.85,
    ));
    let leaf = k.paint(Paint::new("leaf", [0.05, 0.055, 0.06], 0.45));
    let steel = k.paint(Paint::metal("metal", [0.16, 0.17, 0.18], 0.5));
    let t = 0.3;
    k.add(
        0,
        slab,
        block([w + 0.1, 0.4, d + 0.1], 0.02),
        at(0.0, 0.2, 0.0),
    );
    for side in 0..4usize {
        let wall = Wall::of(side, w, d, t);
        let gable = side % 2 == 1;
        let long = if gable { d } else { w };
        let n = count(long, if gable { 4.0 } else { 3.0 });
        let mut open = Vec::new();
        for f in 0..floors {
            let y = 0.4 + each * f as f64;
            for (i, x) in shares(long - 0.6, n).enumerate() {
                let entrance = side == 0 && f == 0 && i == n / 2;
                let balcony = side.is_multiple_of(2) && f > 0 && i % 2 == 1;
                if entrance {
                    continue;
                }
                if balcony {
                    let win = Window {
                        x: x - 1.0,
                        y: y + 0.12,
                        w: 2.0,
                        h: each * 0.76,
                        panes: [2, 1],
                        sill: false,
                    };
                    open.push(win);
                    let deep = 1.3;
                    k.add(
                        0,
                        slab,
                        block([2.7, 0.16, deep], 0.015),
                        wall.place * at(x, y + 0.02, deep / 2.0),
                    );
                    if floors > 9 {
                        // Panels: a tower's thousands of bars would be nothing but weight.
                        let front = block([2.6, 0.85, 0.03], 0.0);
                        k.add(0, steel, front, wall.place * at(x, y + 0.53, deep - 0.06));
                        for s in [-1.3, 1.3] {
                            let side = block([0.03, 0.85, deep - 0.06], 0.0);
                            k.add(
                                0,
                                steel,
                                side,
                                wall.place * at(x + s, y + 0.53, deep / 2.0 - 0.03),
                            );
                        }
                    } else {
                        railing(k, steel, &wall.place, x, y + 0.10, 2.6, deep - 0.06);
                    }
                } else {
                    let h = (each * 0.5).min(1.6);
                    open.push(Window {
                        x: x - 0.75,
                        y: y + each * 0.32,
                        w: 1.5,
                        h,
                        panes: [2, 1],
                        sill: true,
                    });
                }
            }
        }
        let half = long / 2.0 - if gable { t } else { 0.0 };
        let mut outline = rect(-half, 0.4, half, top);
        let mid = shares(long - 0.6, n).nth(n / 2).unwrap_or(0.0);
        let (dw, dh) = (1.1, (each * 0.76).min(2.2));
        if side == 0 {
            outline.splice(
                1..1,
                [
                    [mid - dw / 2.0, 0.4],
                    [mid - dw / 2.0, 0.4 + dh],
                    [mid + dw / 2.0, 0.4 + dh],
                    [mid + dw / 2.0, 0.4],
                ],
            );
        }
        wall.build(k, &p, &outline, &open, o);
        if side == 0 {
            wall.door(k, &p, "door", leaf, steel, mid, 0.4, [dw, dh]);
            k.add(
                0,
                slab,
                block([2.6, 0.14, 1.4], 0.02),
                at(mid, 0.4 + dh + 0.3, d / 2.0 + 0.7),
            );
            for i in 0..2 {
                let y = 0.4 * (1.0 - 0.5 * i as f64);
                let deep = 1.2 + 0.32 * i as f64;
                k.add(
                    0,
                    slab,
                    block([2.2, y, deep], 0.015),
                    at(mid, y / 2.0, d / 2.0 + deep / 2.0),
                );
            }
        }
        for f in 1..=floors {
            let y = 0.4 + each * f as f64;
            k.add(
                0,
                slab,
                block([long + 0.06, 0.16, 0.05], 0.006),
                wall.place * at(0.0, y - 0.05, 0.01),
            );
        }
    }
    flat_roof(k, p.wall, slab, [w, top, d], edge);
    k.add(
        0,
        p.wall,
        block([3.2, 2.4, 3.6], 0.0),
        at(-w * 0.18, top + 1.2, -d * 0.1),
    );
    k.add(
        0,
        slab,
        block([3.5, 0.14, 3.9], 0.02),
        at(-w * 0.18, top + 2.45, -d * 0.1),
    );
    notes
        .moves
        .push("`{}_door` opens by turning about Y to -100 degrees; nothing is inside".into());
}

/// Bars and a hand rail round three sides of a balcony.
fn railing(k: &mut Kit, paint: usize, place: &DMat4, x: f64, y: f64, w: f64, d: f64) {
    let tall = 0.95;
    let mut bars = Vec::new();
    let n = 16;
    for i in 0..=n {
        bars.push([x - w / 2.0 + w * i as f64 / n as f64, d]);
    }
    for i in 1..8 {
        for s in [-1.0, 1.0] {
            bars.push([x + s * w / 2.0, d * i as f64 / 8.0]);
        }
    }
    for [bx, bz] in bars {
        k.add(
            0,
            paint,
            block([0.018, tall, 0.018], 0.0),
            *place * at(bx, y + tall / 2.0, bz),
        );
    }
    for [size, spot] in [
        [[w + 0.05, 0.04, 0.05], [x, y + tall, d]],
        [[0.05, 0.04, d], [x - w / 2.0, y + tall, d / 2.0]],
        [[0.05, 0.04, d], [x + w / 2.0, y + tall, d / 2.0]],
    ] {
        k.add(
            0,
            paint,
            block(size, 0.008),
            *place * at(spot[0], spot[1], spot[2]),
        );
    }
}

/// A tower of glass and steel.
pub fn office(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let floors = o.floors.unwrap_or(20) as usize;
    notes.floors = Some(floors);
    let [w, h, d] = o.size.unwrap_or([24.0, 3.7 * floors as f64 + 3.0, 24.0]);
    let tint = o.color.unwrap_or([0.035, 0.075, 0.095]);
    let glass = k.paint(Paint {
        metallic: 0.55,
        coat: 1.0,
        ..Paint::new("glass", tint, 0.06)
    });
    let lit = k.paint(Paint {
        emissive: [0.8, 0.52, 0.24],
        ..Paint::new("window", [0.7, 0.6, 0.45], 0.3)
    });
    let frame = k.paint(Paint::metal(
        "frame",
        o.second.unwrap_or([0.42, 0.44, 0.46]),
        0.4,
    ));
    let stone = k.paint(Paint::new("stone", [0.30, 0.30, 0.29], 0.6));
    let lobby = (h * 0.12).min(5.0);
    let edge = 1.4f64.min(h * 0.05);
    let each = (h - lobby - edge) / floors.max(2) as f64 * floors.max(2) as f64 / floors as f64;
    k.add(
        0,
        stone,
        block([w + 2.0, 0.3, d + 2.0], 0.03),
        at(0.0, 0.15, 0.0),
    );
    k.add(
        0,
        glass,
        block([w - 3.0, lobby - 0.3, d - 3.0], 0.0),
        at(0.0, lobby / 2.0 + 0.15, 0.0),
    );
    k.add(
        0,
        glass,
        block([w, h - lobby, d], 0.0),
        at(0.0, (h + lobby) / 2.0, 0.0),
    );
    k.add(
        0,
        stone,
        block([w + 0.1, 0.5, d + 0.1], 0.02),
        at(0.0, lobby + 0.1, 0.0),
    );
    for side in 0..4usize {
        let long = if side.is_multiple_of(2) { w } else { d };
        let wall = Wall::of(side, w, d, 0.3).place;
        let n = count(long, 1.6);
        let bay = long / n as f64;
        for i in 0..=n {
            let x = -long / 2.0 + bay * i as f64;
            let fin = block([0.07, h - lobby - 0.1, 0.22], 0.0);
            k.add(0, frame, fin, wall * at(x, (h + lobby) / 2.0, 0.08));
            if i.is_multiple_of(4) {
                let most = (long / 2.0 - 0.45).max(0.0);
                let x = x.clamp(-most, most);
                k.add(
                    0,
                    stone,
                    block([0.7, lobby, 0.7], 0.03),
                    wall * at(x, lobby / 2.0, -0.5),
                );
            }
        }
        if o.lit {
            // The lobby, seen from the street.
            let pane = block([long - 3.4, lobby - 0.7, 0.02], 0.0);
            k.add(0, lit, pane, wall * at(0.0, lobby / 2.0 + 0.1, -1.485));
        }
        for f in 0..floors {
            let y = lobby + each * f as f64;
            k.add(
                0,
                frame,
                block([long, 0.55, 0.06], 0.0),
                wall * at(0.0, y + 0.35, 0.02),
            );
            if !o.lit {
                continue;
            }
            // Rooms are lit by twos and threes, whole floors now and then.
            let all = k.chance(f as i64 * 7 + side as i64, 60) < 0.12;
            for i in 0..n {
                let room = k.chance((i / 2) as i64 + 100 * f as i64, 61 + side as i64);
                if all || room < 0.34 {
                    let x = -long / 2.0 + bay * (i as f64 + 0.5);
                    let pane = block([bay - 0.07, each - 0.55, 0.02], 0.0);
                    k.add(
                        0,
                        lit,
                        pane,
                        wall * at(x, y + 0.62 + (each - 0.55) / 2.0, 0.025),
                    );
                }
            }
        }
        k.add(
            0,
            frame,
            block([long + 0.2, 0.3, 0.3], 0.02),
            wall * at(0.0, h - 0.1, 0.0),
        );
        let door = block([3.0, 2.6, 0.12], 0.01);
        if side == 0 {
            k.add(0, frame, door, at(0.0, 1.6, d / 2.0 - 1.5));
            for x in [-0.72, 0.72] {
                k.add(
                    0,
                    glass,
                    block([1.36, 2.4, 0.05], 0.0),
                    at(x, 1.55, d / 2.0 - 1.42),
                );
            }
        }
    }
    let gravel = k.paint(super::city::speckled(
        "roof",
        [0.21, 0.205, 0.19],
        0.2,
        6.0,
        0.0,
    ));
    let flat = block([w - 0.3, 0.06, d - 0.3], 0.0);
    k.add(0, gravel, flat, at(0.0, h, 0.0));
    for (x, z, s, tall) in [(-0.2, 0.1, 0.32, 2.6), (0.24, -0.2, 0.18, 1.8)] {
        k.add(
            0,
            frame,
            block([w * s, tall, d * s], 0.03),
            at(w * x, h + tall / 2.0, d * z),
        );
    }
    let mast = rod(
        [-w * 0.2, h + 2.5, d * 0.1],
        [-w * 0.2, h + 9.0, d * 0.1],
        0.09,
        10,
    );
    k.add(0, frame, mast, at(0.0, 0.0, 0.0));
}

pub fn shop(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let floors = o.floors.unwrap_or(2).min(8) as usize;
    notes.floors = Some(floors);
    let ground = 3.6;
    let [w, h, d] = o
        .size
        .unwrap_or([8.0, ground + 3.0 * (floors as f64 - 1.0) + 0.8, 9.0]);
    let edge = 0.6f64.min(h * 0.1);
    let top = h - edge;
    let ground = if floors == 1 {
        top
    } else {
        ground.min(top * 0.6)
    };
    let p = paints(k, bricks("wall", o.color.unwrap_or([0.45, 0.28, 0.17])));
    let c = o.second.unwrap_or([0.05, 0.16, 0.10]);
    let front = k.paint(Paint {
        coat: 0.5,
        ..Paint::new("front", c, 0.45)
    });
    let brass = k.paint(Paint::metal("metal", [0.75, 0.55, 0.25], 0.3));
    let awning = k.paint(Paint {
        double_sided: true,
        picture: Some(Picture {
            kind: Pattern::Stripes,
            colors: vec![[0.75, 0.72, 0.66], shade(c, 1.3)],
            repeat: 2,
            metres: [1.2, 1.2],
            bump: 0.0,
            grain: false,
        }),
        ..Paint::new("awning", c, 0.85)
    });
    let t = 0.3;
    for side in 0..4usize {
        let wall = Wall::of(side, w, d, t);
        let gable = side % 2 == 1;
        let long = if gable { d } else { w };
        let mut open = Vec::new();
        let from = if side == 0 { ground } else { 0.0 };
        for f in 0..floors {
            let y = if f == 0 {
                0.0
            } else {
                ground + (top - ground) / (floors - 1) as f64 * (f - 1) as f64
            };
            let each = if f == 0 {
                ground
            } else {
                (top - ground) / (floors - 1) as f64
            };
            if f == 0 && side != 2 {
                continue;
            }
            let n = count(long, 2.4);
            for x in shares(long - 0.8, n) {
                let win = Window {
                    x: x - 0.5,
                    y: y + each * 0.28,
                    w: 1.0,
                    h: each * 0.55,
                    panes: [1, 2],
                    sill: true,
                };
                open.push(win);
            }
        }
        let half = long / 2.0 - if gable { t } else { 0.0 };
        if top > from + 0.05 {
            wall.build(k, &p, &rect(-half, from, half, top), &open, o);
        }
    }
    // The shop front: posts, a door in the middle and a window on each side.
    let wall = Wall::of(0, w, d, t);
    let fascia = 0.62;
    let clear = ground - fascia - 0.25;
    let door = [1.05, clear.min(2.25)];
    let bay = (w - 0.36 * 2.0 - door[0] - 0.36) / 2.0;
    k.add(
        0,
        front,
        block([w, 0.25, t + 0.1], 0.01),
        wall.place * at(0.0, ground - 0.125, -t / 2.0 + 0.05),
    );
    k.add(
        0,
        front,
        block([w, fascia, t], 0.01),
        wall.place * at(0.0, ground - 0.25 - fascia / 2.0, -t / 2.0),
    );
    for s in [-1.0, 1.0] {
        let x = s * (w - 0.36) / 2.0;
        k.add(
            0,
            front,
            block([0.36, clear, t + 0.06], 0.012),
            wall.place * at(x, clear / 2.0, -t / 2.0 + 0.03),
        );
        let x = s * (door[0] / 2.0 + 0.09);
        k.add(
            0,
            front,
            block([0.18, clear, t], 0.01),
            wall.place * at(x, clear / 2.0, -t / 2.0),
        );
        let x = s * (door[0] / 2.0 + 0.18 + bay / 2.0);
        k.add(
            0,
            front,
            block([bay, 0.55, t], 0.01),
            wall.place * at(x, 0.275, -t / 2.0),
        );
        let win = Window {
            x: x - bay / 2.0,
            y: 0.55,
            w: bay,
            h: clear - 0.55,
            panes: [2, 1],
            sill: false,
        };
        let own = Wall {
            place: wall.place,
            thick: t,
        };
        own.window(k, &p, win, o.lit);
    }
    if clear > door[1] + 0.12 {
        let win = Window {
            x: -door[0] / 2.0,
            y: door[1] + 0.08,
            w: door[0],
            h: clear - door[1] - 0.08,
            panes: [1, 1],
            sill: false,
        };
        wall.window(k, &p, win, o.lit);
    }
    wall.door(k, &p, "door", front, brass, 0.0, 0.0, [door[0], door[1]]);
    // Letters are up to the caller: `mesh.text`.
    k.add(
        0,
        p.trim,
        block([w * 0.72, fascia * 0.62, 0.03], 0.006),
        at(0.0, ground - 0.25 - fascia / 2.0, d / 2.0 + 0.012),
    );
    let y = ground - 0.25 - fascia;
    let slope = put([0.0, y - 0.13, d / 2.0 + 0.62], [17.0, 0.0, 0.0]);
    k.add_laid(
        0,
        awning,
        block([w - 0.3, 1.3, 0.02], 0.0),
        slope * put([0.0; 3], [-90.0, 0.0, 0.0]),
    );
    let hang = at(0.0, y - 0.13 - 0.19 - 0.12, d / 2.0 + 0.62 + 0.62);
    k.add_laid(0, awning, block([w - 0.3, 0.24, 0.012], 0.0), hang);
    let stone = k.paint(Paint::new("stone", [0.42, 0.41, 0.38], 0.85));
    flat_roof(k, p.wall, stone, [w, top, d], edge);
    k.add(
        0,
        stone,
        block([w + 0.3, 0.16, 0.35], 0.03),
        at(0.0, top, d / 2.0 + 0.06),
    );
    notes.moves.push("`{}_door` opens by turning about Y to -100 degrees; the board for a sign is the front of `{}_trim`".into());
}

pub fn barn(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = o.size.unwrap_or([9.0, 8.2, 13.0]);
    let p = paints(
        k,
        boards("wall", o.color.unwrap_or([0.34, 0.035, 0.025]), 1.5),
    );
    let roof = k.paint(shingles(o.second.unwrap_or([0.11, 0.115, 0.12])));
    let stone = k.paint(Paint::new("stone", [0.27, 0.26, 0.24], 0.95));
    let iron = k.paint(Paint::metal("metal", [0.06, 0.06, 0.065], 0.6));
    let base = 0.3;
    k.add(
        0,
        stone,
        block([w + 0.1, base, d + 0.1], 0.02),
        at(0.0, base / 2.0, 0.0),
    );
    let (eaves, knee) = (h * 0.47, h * 0.80);
    let kx = w * 0.30;
    let t = 0.2;
    let tall = (eaves - base) * 0.88;
    let door = w * 0.42;
    for side in 0..4usize {
        let wall = Wall::of(side, w, d, t);
        if side % 2 == 1 {
            let half = d / 2.0 - t;
            let open: Vec<Window> = shares(d - 1.0, count(d, 3.4))
                .map(|x| Window {
                    x: x - 0.5,
                    y: base + eaves * 0.36,
                    w: 1.0,
                    h: 0.95,
                    panes: [2, 2],
                    sill: true,
                })
                .collect();
            wall.build(k, &p, &rect(-half, base, half, eaves), &open, o);
            continue;
        }
        let half = w / 2.0;
        let mut outline = vec![
            [-half, base],
            [half, base],
            [half, eaves],
            [kx, knee],
            [0.0, h - 0.1],
            [-kx, knee],
            [-half, eaves],
        ];
        if side == 0 {
            outline.splice(
                1..1,
                [
                    [-door / 2.0, base],
                    [-door / 2.0, base + tall],
                    [door / 2.0, base + tall],
                    [door / 2.0, base],
                ],
            );
        }
        let hatch = Window {
            x: -0.55,
            y: knee - 1.15,
            w: 1.1,
            h: 1.2,
            panes: [2, 2],
            sill: true,
        };
        wall.build(k, &p, &outline, &[hatch], o);
    }
    k.add(
        0,
        p.dark,
        block([door, tall, 0.02], 0.0),
        at(0.0, base + tall / 2.0, d / 2.0 - t + 0.02),
    );
    let f = 0.16;
    let frame = [
        [-door / 2.0 - f, base],
        [-door / 2.0, base],
        [-door / 2.0, base + tall],
        [door / 2.0, base + tall],
        [door / 2.0, base],
        [door / 2.0 + f, base],
        [door / 2.0 + f, base + tall + f],
        [-door / 2.0 - f, base + tall + f],
    ];
    k.add(
        0,
        p.trim,
        plate(&frame, &[], 0.05, 0.0),
        at(0.0, 0.0, d / 2.0 + 0.02),
    );
    for (name, s) in [("door_l", -1.0), ("door_r", 1.0)] {
        let g = k.group(name, 0, [s * door / 2.0, base, d / 2.0]);
        let lw = door / 2.0 - 0.01;
        let x = -s * lw / 2.0;
        k.add(
            g,
            p.wall,
            block([lw, tall - 0.02, 0.05], 0.0),
            at(x, tall / 2.0, 0.0),
        );
        let b = 0.14;
        let hole = rect(-lw / 2.0 + b, -tall / 2.0 + b, lw / 2.0 - b, tall / 2.0 - b);
        let outer = rect(-lw / 2.0, -tall / 2.0 + 0.01, lw / 2.0, tall / 2.0 - 0.01);
        k.add(
            g,
            p.trim,
            plate(&outer, &[hole], 0.03, 0.0),
            at(x, tall / 2.0, 0.04),
        );
        let (dx, dy) = (lw - 2.0 * b, tall - 2.0 * b);
        let slant = dy.atan2(dx).to_degrees();
        for q in [-1.0, 1.0] {
            let bar = block([dx.hypot(dy) - 0.04, b, 0.026 + 0.001 * q], 0.0);
            k.add(
                g,
                p.trim,
                bar,
                put([x, tall / 2.0, 0.036], [0.0, 0.0, q * slant]),
            );
        }
        let hold = pipe(
            &[
                [0.0, -0.12, 0.05],
                [0.0, -0.12, 0.11],
                [0.0, 0.12, 0.11],
                [0.0, 0.12, 0.05],
            ],
            0.012,
            false,
            10,
        );
        k.add(g, iron, hold, at(-s * (lw - 0.07), tall * 0.45, 0.0));
    }
    // Four slabs, the ridge along z.
    let over = 0.35;
    for s in [-1.0, 1.0] {
        let low = [
            w / 2.0 + over,
            eaves - over * (knee - eaves) / (w / 2.0 - kx),
        ];
        for (a, b) in [([kx, knee], low), ([0.0, h - 0.1], [kx, knee])] {
            let (dx, dy) = (b[0] - a[0], a[1] - b[1]);
            let long = dx.hypot(dy) + 0.10;
            let slab = block([d + 2.0 * over, long, 0.14], 0.01);
            let turn = 90.0 * s;
            let up = 0.07;
            let n = [dy / (long - 0.10) * up, dx / (long - 0.10) * up];
            let place = put(
                [
                    s * ((a[0] + b[0]) / 2.0 + n[0]),
                    (a[1] + b[1]) / 2.0 + n[1],
                    0.0,
                ],
                [0.0, turn, 0.0],
            ) * put([0.0; 3], [dy.atan2(dx).to_degrees() - 90.0, 0.0, 0.0]);
            k.add_laid(0, roof, slab, place);
            for z in [-1.0, 1.0] {
                let edge = put(
                    [
                        s * (a[0] + b[0]) / 2.0,
                        (a[1] + b[1]) / 2.0 - 0.06,
                        z * (d / 2.0 + over - 0.03),
                    ],
                    [0.0, turn, 0.0],
                ) * put([0.0; 3], [dy.atan2(dx).to_degrees() - 90.0, 0.0, 0.0]);
                k.add(0, p.trim, block([0.04, long - 0.08, 0.18], 0.004), edge);
            }
        }
        for z in [-1.0, 1.0] {
            let post = block([0.18, eaves - base, 0.18], 0.004);
            k.add(
                0,
                p.trim,
                post,
                at(
                    s * (w / 2.0 - 0.06),
                    (eaves + base) / 2.0,
                    z * (d / 2.0 - 0.06),
                ),
            );
        }
    }
    k.add(
        0,
        roof,
        rod(
            [0.0, h + 0.03, -d / 2.0 - over],
            [0.0, h + 0.03, d / 2.0 + over],
            0.10,
            12,
        ),
        at(0.0, 0.0, 0.0),
    );
    notes.moves.push("`{}_door_l` opens by turning about Y to -110 degrees, `{}_door_r` to 110; nothing is inside".into());
}

/// Floor and three walls, open to the front, for furniture and people.
pub fn room(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let [w, h, d] = o.size.unwrap_or([5.0, 2.7, 4.0]);
    let wall = k.paint(plaster("wall", o.color.unwrap_or([0.62, 0.60, 0.54])));
    let floor = k.paint(Paint {
        coat: 0.3,
        ..boards("floor", o.second.unwrap_or([0.36, 0.20, 0.09]), 0.9)
    });
    let trim = k.paint(Paint::new("trim", [0.78, 0.77, 0.74], 0.5));
    let brass = k.paint(Paint::metal("brass", [0.75, 0.55, 0.25], 0.3));
    let dark = k.paint(Paint::new("dark", [0.02, 0.02, 0.022], 0.6));
    let p = Paints {
        wall,
        trim,
        glass: dark,
        lit: dark,
        dark,
    };
    let t = 0.14;
    // The floor's top is y = 0.
    k.add_laid(
        0,
        floor,
        block([w + 2.0 * t, d + t, 0.12], 0.0),
        put([0.0, -0.06, -t / 2.0], [-90.0, 0.0, 0.0]),
    );
    let skirting = |k: &mut Kit, from: [f64; 2], to: [f64; 2]| {
        let (dx, dz) = (to[0] - from[0], to[1] - from[1]);
        let long = dx.hypot(dz);
        let mid = [(from[0] + to[0]) / 2.0, 0.05, (from[1] + to[1]) / 2.0];
        k.add(
            0,
            trim,
            block([long, 0.10, 0.016], 0.004),
            put(mid, [0.0, -dz.atan2(dx).to_degrees(), 0.0]),
        );
    };
    // The back wall, with nothing in the way of pictures and shelves.
    k.add(
        0,
        wall,
        block([w + 2.0 * t, h, t], 0.0),
        at(0.0, h / 2.0, -d / 2.0 - t / 2.0),
    );
    skirting(k, [-w / 2.0, -d / 2.0 + 0.008], [w / 2.0, -d / 2.0 + 0.008]);
    // On the left a window that lets the light in, on the right a door.
    let (ww, wh) = ((d * 0.42).min(1.7), h * 0.52);
    let y0 = h * 0.32;
    let hole = rect(-ww / 2.0, y0, ww / 2.0, y0 + wh);
    let side = plate(&rect(-d / 2.0, 0.0, d / 2.0, h), &[hole], t, 0.0);
    k.add(
        0,
        wall,
        side,
        put([-w / 2.0 - t / 2.0, 0.0, 0.0], [0.0, 90.0, 0.0]),
    );
    let f = 0.05;
    let mut holes = Vec::new();
    for a in 0..2 {
        for b in 0..2 {
            let (x, y) = (-ww / 2.0 + a as f64 * ww / 2.0, y0 + b as f64 * wh / 2.0);
            holes.push(rect(
                x + f * 0.7,
                y + f * 0.7,
                x + ww / 2.0 - f * 0.7,
                y + wh / 2.0 - f * 0.7,
            ));
        }
    }
    let bars = plate(&rect(-ww / 2.0, y0, ww / 2.0, y0 + wh), &holes, 0.05, 0.004);
    k.add(
        0,
        trim,
        bars,
        put([-w / 2.0 - t * 0.6, 0.0, 0.0], [0.0, 90.0, 0.0]),
    );
    let rim = plate(
        &rect(-ww / 2.0 - 0.07, y0 - 0.07, ww / 2.0 + 0.07, y0 + wh + 0.07),
        &[rect(-ww / 2.0, y0, ww / 2.0, y0 + wh)],
        0.02,
        0.003,
    );
    k.add(
        0,
        trim,
        rim,
        put([-w / 2.0 + 0.008, 0.0, 0.0], [0.0, 90.0, 0.0]),
    );
    k.add(
        0,
        trim,
        block([0.16, 0.03, ww + 0.2], 0.006),
        at(-w / 2.0 + 0.05, y0 - 0.02, 0.0),
    );
    skirting(k, [-w / 2.0 + 0.008, -d / 2.0], [-w / 2.0 + 0.008, d / 2.0]);
    let door = [0.86, (h * 0.78).min(2.05)];
    let x = (d / 2.0 - 1.0).max(0.0);
    let own = Wall {
        place: put([w / 2.0, 0.0, 0.0], [0.0, -90.0, 0.0]),
        thick: t,
    };
    let mut line = rect(-d / 2.0, 0.0, d / 2.0, h);
    let q = -x * 0.35;
    line.splice(
        1..1,
        [
            [q - 0.43, 0.0],
            [q - 0.43, door[1]],
            [q + 0.43, door[1]],
            [q + 0.43, 0.0],
        ],
    );
    k.add(
        0,
        wall,
        plate(&line, &[], t, 0.0),
        own.place * at(0.0, 0.0, -t / 2.0),
    );
    own.door(k, &p, "door", trim, brass, q, 0.0, door);
    skirting(k, [w / 2.0 - 0.008, -d / 2.0], [w / 2.0 - 0.008, q - 0.52]);
    skirting(k, [w / 2.0 - 0.008, q + 0.52], [w / 2.0 - 0.008, d / 2.0]);
    if o.ceiling {
        let g = k.group("ceiling", 0, [0.0, h, 0.0]);
        let white = k.paint(Paint::new("ceiling", [0.80, 0.79, 0.77], 0.9));
        let lid = block([w + 2.0 * t, 0.12, d + 2.0 * t], 0.0);
        k.add(g, white, lid, at(0.0, 0.06, 0.0));
    }
    if o.front {
        let g = k.group("front", 0, [0.0, 0.0, d / 2.0]);
        k.add(
            g,
            wall,
            block([w + 2.0 * t, h, t], 0.0),
            at(0.0, h / 2.0, t / 2.0),
        );
        let base = block([w, 0.10, 0.016], 0.004);
        k.add(g, trim, base, at(0.0, 0.05, -0.008));
    }
    let above = match o.ceiling {
        true => "its ceiling is `{}_ceiling`",
        false => "no ceiling",
    };
    let ahead = match o.front {
        true => "its front wall is `{}_front`: hide it to look in from +Z",
        false => "open at the front (+Z)",
    };
    notes.moves.push(format!("the floor is y = 0; {above}, and {ahead}; on the side of -X a window {ww:.2} m wide and {wh:.2} m high from y = {y0:.2} m, centred at z = 0; `{{}}_door` on the side of +X opens into the room by turning about Y to -90 degrees"));
}
