//! Cars, vans, lorries, buses and a sailing boat. Wheels are groups of their own, about their
//! hubs, so they can roll and steer.

use glam::DVec3;

use crate::kit::*;
use crate::{Look, Notes};
use engine3d_geometry::sweep;

const GLASS: [f64; 3] = [0.012, 0.016, 0.020];

struct Paints {
    body: usize,
    dark: usize,
    glass: usize,
    metal: usize,
    tyre: usize,
    front: usize,
    back: usize,
}

fn paints(k: &mut Kit, o: &Look, usual: [f64; 3]) -> Paints {
    let on = if o.lit { 1.0 } else { 0.0 };
    let gloss = Paint {
        coat: 1.0,
        ..Paint::new("body", o.color.unwrap_or(usual), 0.42)
    };
    Paints {
        body: k.paint(gloss),
        dark: k.paint(Paint::new("dark", [0.018, 0.018, 0.02], 0.65)),
        glass: k.paint(Paint {
            coat: 1.0,
            ..Paint::new("glass", GLASS, 0.05)
        }),
        metal: k.paint(Paint::metal(
            "metal",
            o.second.unwrap_or([0.62, 0.63, 0.65]),
            0.28,
        )),
        tyre: k.paint(Paint::new("tyre", [0.022, 0.022, 0.023], 0.85)),
        front: k.paint(Paint {
            coat: 1.0,
            emissive: [1.0, 0.95, 0.85].map(|v| v * (0.12 + 14.0 * on)),
            ..Paint::new("headlight", [0.75, 0.78, 0.80], 0.15)
        }),
        back: k.paint(Paint {
            coat: 1.0,
            emissive: [1.0, 0.02, 0.015].map(|v| v * (0.02 + 3.0 * on)),
            ..Paint::new("taillight", [0.40, 0.008, 0.008], 0.2)
        }),
    }
}

/// A wheel in the plane x = 0, its good side towards +x if `out` is 1.
fn wheel(k: &mut Kit, p: &Paints, name: &str, at_: [f64; 3], r: f64, wide: f64, out: f64) {
    let g = k.group(name, 0, at_);
    let h = wide / 2.0;
    let rim = r * 0.66;
    let tyre = [
        [rim, -h * 0.9],
        [r * 0.90, -h],
        [r * 0.975, -h * 0.86],
        [r, -h * 0.6],
        [r, h * 0.6],
        [r * 0.975, h * 0.86],
        [r * 0.90, h],
        [rim, h * 0.9],
        [rim, -h * 0.9],
    ];
    // The lathe turns about +Y; the axle is +X.
    let lie = put([0.0; 3], [0.0, 0.0, -90.0 * out]);
    k.add(g, p.tyre, turned(&tyre, 64), lie);
    let ring = [
        [rim * 0.86, -h * 0.8],
        [rim, -h * 0.9],
        [rim, h * 0.9],
        [rim * 1.03, h * 0.97],
        [rim * 0.95, h * 0.97],
        [rim * 0.88, h * 0.6],
        [rim * 0.86, -h * 0.8],
    ];
    k.add(g, p.metal, turned(&ring, 64), lie);
    // A dark dish behind the spokes.
    let dish = [
        [0.0, -h * 0.2],
        [rim * 0.9, -h * 0.2],
        [rim * 0.9, 0.0],
        [0.0, 0.0],
    ];
    k.add(g, p.dark, turned(&dish, 48), lie);
    let hub = [
        [0.0, 0.0],
        [rim * 0.26, 0.0],
        [rim * 0.24, h * 0.66],
        [rim * 0.16, h * 0.76],
        [0.0, h * 0.78],
    ];
    k.add(g, p.metal, turned(&hub, 32), lie);
    for a in ring_places(5) {
        for s in [-0.13, 0.13] {
            let long = rim * 0.80;
            let spoke = wedge(
                [rim * 0.13, long, h * 0.36],
                h * 0.05,
                [0.9, 0.8],
                [1.2, 1.2],
            );
            let (sin, cos) = (a + s * 0.9).sin_cos();
            let mid = rim * 0.53;
            let place = lie
                * glam::DMat4::from_rotation_translation(
                    glam::DQuat::from_rotation_y(-(a + s * 0.9))
                        * glam::DQuat::from_rotation_z(-std::f64::consts::FRAC_PI_2),
                    DVec3::new(cos * mid, h * 0.52, sin * mid),
                );
            k.add(g, p.metal, spoke, place);
        }
    }
}

/// The lower part of a car as numbers.
struct Hull {
    long: f64,
    half: f64,
    low: f64,
    /// `[z, y]` of the upper edge, z rising.
    top: Vec<[f64; 2]>,
    /// Hubs: `[z, radius of the arch]`.
    arches: Vec<[f64; 2]>,
    axle: f64,
    /// Half the width between the wheels, where the arches end inside.
    inner: f64,
    /// How far corners are rounded, seen from above.
    nose: f64,
    tail: f64,
}

impl Hull {
    /// Share of the width left near the ends.
    fn plan(&self, z: f64) -> f64 {
        let end = self.long / 2.0;
        let r = if z > 0.0 { self.nose } else { self.tail };
        let s = ((z.abs() - (end - r)) / r).clamp(0.0, 1.0);
        let round = (1.0 - s.powf(2.4)).max(0.0).powf(1.0 / 2.4);
        1.0 - (0.26 + 0.04 * (z > 0.0) as u8 as f64) * (1.0 - round)
    }
    fn upper(&self, z: f64) -> f64 {
        curve(&self.top, z)
    }
    fn lower(&self, z: f64) -> f64 {
        let end = self.long / 2.0;
        let lift = 0.10 * ((z.abs() - end + 0.35) / 0.35).clamp(0.0, 1.0).powi(2);
        let arch = self.arches.iter().filter_map(|a| {
            let d = z - a[0];
            (d.abs() < a[1]).then(|| self.axle + (a[1] * a[1] - d * d).sqrt())
        });
        arch.fold(self.low + lift, f64::max)
    }
    /// Half the width at a height.
    fn side(&self, z: f64, y: f64) -> f64 {
        let t = ((y - self.low) / (self.upper(z) - self.low)).clamp(0.0, 1.0);
        let bulge = curve(
            &[
                [0.0, 0.90],
                [0.16, 0.965],
                [0.55, 1.0],
                [0.80, 0.985],
                [1.0, 0.93],
            ],
            t,
        );
        self.half * self.plan(z) * bulge
    }
    /// Where the outside is, a hair off it.
    fn on(&self, z: f64, y: f64, sign: f64) -> [f64; 3] {
        [sign * (self.side(z, y) + 0.0005), y, z]
    }

    fn build(&self, k: &mut Kit, p: &Paints, sill: f64) {
        let end = self.long / 2.0;
        // Even steps, and closer ones where the corners and the arches turn.
        let mut zs: Vec<f64> = (0..=36)
            .map(|i| (i as f64 / 36.0 - 0.5) * (self.long - 0.6))
            .collect();
        for i in 0..=10 {
            let (s, _) = (i as f64 / 10.0 * std::f64::consts::FRAC_PI_2).sin_cos();
            zs.extend([end - 0.3 + 0.3 * s, -end + 0.3 - 0.3 * s]);
        }
        for a in &self.arches {
            zs.retain(|z| (z - a[0]).abs() > a[1] + 0.02);
            zs.extend([a[0] - a[1] - 0.001, a[0] + a[1] + 0.001]);
            for i in 0..=16 {
                let t = i as f64 / 16.0 * std::f64::consts::PI;
                zs.push(a[0] - (a[1] - 1e-5) * t.cos());
            }
        }
        zs.sort_by(f64::total_cmp);
        zs.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
        let rows = 14;
        let deck = 8;
        let ring = |z: f64| -> Vec<DVec3> {
            let (lo, hi) = (self.lower(z), self.upper(z));
            let s = ((z.abs() - (end - 0.09)) / 0.09).clamp(0.0, 1.0);
            let pinch = 0.05 * (1.0 - (1.0 - s * s).max(0.0).sqrt());
            let round = 0.055;
            let mut right = vec![DVec3::new(
                self.side(z, lo.max(self.low + 0.02)) * 0.92,
                lo + pinch,
                z,
            )];
            for r in 0..=rows {
                let level = self.low + (hi - round - self.low) * r as f64 / rows as f64;
                let y = level.max(lo + pinch).min(hi - round - pinch);
                right.push(DVec3::new(self.side(z, y) - pinch, y, z));
            }
            let x = self.side(z, hi - round) - pinch;
            for (s, c) in quarter(4).skip(1) {
                right.push(DVec3::new(
                    x - round * (1.0 - c),
                    hi - pinch - round * (1.0 - s),
                    z,
                ));
            }
            let edge = x - round;
            for j in 1..=deck / 2 {
                let t = j as f64 / (deck / 2) as f64;
                let crown = 0.035 * (1.0 - (1.0 - t).powi(2));
                right.push(DVec3::new(edge * (1.0 - t), hi - pinch + crown, z));
            }
            let left = right
                .iter()
                .rev()
                .skip(1)
                .map(|p| DVec3::new(-p.x, p.y, p.z));
            right.iter().copied().chain(left).collect()
        };
        let rings: Vec<Vec<DVec3>> = zs.iter().map(|z| ring(*z)).collect();
        let n = rings[0].len();
        let out = loft(&rings, [0, 0], 2, |i, j| {
            let q = [rings[i][j], rings[i][(j + 1) % n]];
            let side = j.min(n - 2 - j.min(n - 2));
            usize::from(j == n - 1 || side == 0 || q[0].y.max(q[1].y) <= sill + 0.004)
        });
        for (m, paint) in out.into_iter().zip([p.body, p.dark]) {
            k.add(0, paint, m, at(0.0, 0.0, 0.0));
        }
        // Nobody sees through from one side to the other.
        for a in &self.arches {
            let (low, high) = (self.low + 0.02, self.axle + a[1] + 0.02);
            let wall = block([2.0 * self.inner, high - low, 2.0 * a[1] + 0.04], 0.0);
            k.add(0, p.dark, wall, at(0.0, (low + high) / 2.0, a[0]));
        }
    }

    /// A thin line on the side, such as the gap of a door.
    fn line(&self, k: &mut Kit, paint: usize, points: &[[f64; 2]], radius: f64) {
        for sign in [-1.0, 1.0] {
            let mut path = Vec::new();
            for w in points.windows(2) {
                let n = 8;
                path.extend((0..n).map(|i| {
                    let t = i as f64 / n as f64;
                    let q = [0, 1].map(|a| w[0][a] + (w[1][a] - w[0][a]) * t);
                    self.on(q[0], q[1], sign)
                }));
            }
            let l = points[points.len() - 1];
            path.push(self.on(l[0], l[1], sign));
            let tube = sweep::tube(&path, &vec![radius; path.len()], false, 1, 6, false);
            k.add(
                0,
                paint,
                tube.map(|t| t.mesh).unwrap_or_default(),
                at(0.0, 0.0, 0.0),
            );
        }
    }
}

/// The part with the windows, seen as rings from the bottom up.
struct Cabin {
    /// Below and at the roof's edge: front, back, half width.
    base: [f64; 3],
    roof: [f64; 3],
    low: f64,
    high: f64,
    /// Rounding of the roof's edge.
    round: f64,
    corner: f64,
    /// Where windows start and end, as shares of the height.
    glass: [f64; 2],
    /// From the front to the back as shares of the side: how long, and whether it is glass.
    side: Vec<(f64, bool)>,
    rear: bool,
    crown: f64,
}

impl Cabin {
    fn build(&self, k: &mut Kit, p: &Paints) {
        let across = 10;
        let turn = 3;
        // Its points, and which of them start a cell of glass.
        let ring = |t: f64, inset: f64, y: f64| -> (Vec<DVec3>, Vec<bool>) {
            let v = [0, 1, 2].map(|i| self.base[i] + (self.roof[i] - self.base[i]) * t);
            // Sides curve in towards the roof.
            let half = v[2] + (self.base[2] - self.roof[2]) * 0.35 * (t * (1.0 - t)) * 2.0 - inset;
            let (zf, zb) = (v[0] - inset, v[1] + inset);
            let c = (self.corner - inset * 0.5).max(0.01);
            let bow = |x: f64| 0.09 * (1.0 - (x / half).powi(2));
            let (mut points, mut clear) = (Vec::new(), Vec::new());
            let edge = half - c;
            let front =
                |points: &mut Vec<DVec3>, clear: &mut Vec<bool>, s: f64, z: f64, rear: bool| {
                    for i in 0..=across {
                        let x = s * edge * (1.0 - 2.0 * i as f64 / across as f64);
                        let b = bow(x) - bow(edge);
                        points.push(DVec3::new(x, y, z + if rear { -b * 0.6 } else { b }));
                        clear.push(i < across && (!rear || self.rear));
                    }
                };
            let corner =
                |points: &mut Vec<DVec3>, clear: &mut Vec<bool>, sx: f64, sz: f64, from_z: bool| {
                    for i in 1..turn {
                        let a = i as f64 / turn as f64 * std::f64::consts::FRAC_PI_2;
                        let (s, co) = a.sin_cos();
                        // From the end round to the side, or back.
                        let (u, w) = if from_z { (s, co) } else { (co, s) };
                        let z = if sz > 0.0 { zf - c } else { zb + c };
                        points.push(DVec3::new(sx * (edge + c * u), y, z + sz * c * w));
                        clear.push(false);
                    }
                };
            let total: f64 = self.side.iter().map(|s| s.0).sum();
            let mut cells: Vec<(f64, bool)> = Vec::new();
            let mut far = 0.0;
            for (long, glass) in &self.side {
                let n = if *glass { 4 } else { 1 };
                for i in 0..n {
                    cells.push(((far + long * i as f64 / n as f64) / total, *glass));
                }
                far += long;
            }
            // From above, counter-clockwise with +z down the page: front right to left.
            front(&mut points, &mut clear, 1.0, zf, false);
            clear.pop();
            clear.push(false);
            corner(&mut points, &mut clear, -1.0, 1.0, true);
            for (s, glass) in &cells {
                points.push(DVec3::new(-half, y, (zf - c) + (zb - zf + 2.0 * c) * s));
                clear.push(*glass);
            }
            points.push(DVec3::new(-half, y, zb + c));
            clear.push(false);
            corner(&mut points, &mut clear, -1.0, -1.0, false);
            front(&mut points, &mut clear, -1.0, zb, true);
            corner(&mut points, &mut clear, 1.0, -1.0, true);
            points.push(DVec3::new(half, y, zb + c));
            // Going forwards now: a cell is named by where it starts.
            let mut ends: Vec<(f64, bool)> = Vec::new();
            for i in (0..cells.len()).rev() {
                ends.push((cells[i].0, cells[i].1));
            }
            clear.push(ends[0].1);
            for (i, (s, _)) in ends.iter().enumerate() {
                points.push(DVec3::new(half, y, (zf - c) + (zb - zf + 2.0 * c) * s));
                clear.push(ends.get(i + 1).is_some_and(|e| e.1));
            }
            corner(&mut points, &mut clear, 1.0, 1.0, false);
            (points, clear)
        };
        let tall = self.high - self.low;
        let mut ts = vec![0.0, self.glass[0]];
        ts.extend(
            (1..=5).map(|i| self.glass[0] + (self.glass[1] - self.glass[0]) * i as f64 / 5.0),
        );
        ts.push(1.0);
        let mut rings: Vec<Vec<DVec3>> = ts
            .iter()
            .map(|t| ring(*t, 0.0, self.low + tall * t).0)
            .collect();
        let clear = ring(0.0, 0.0, 0.0).1;
        for (s, c) in quarter(4).skip(1) {
            // On along the slope of the windows, then over.
            let on = 1.0 + self.round * s / tall;
            rings.push(ring(on, self.round * (1.0 - c), self.high + self.round * s).0);
        }
        // The roof: smaller and smaller rings that rise to the crown.
        let rim = rings[rings.len() - 1].clone();
        let mid = DVec3::new(0.0, 0.0, (self.roof[0] + self.roof[1]) / 2.0);
        for q in [0.85, 0.65, 0.42, 0.2] {
            let up = self.crown * (1.0 - q * q);
            let small = rim.iter().map(|p| {
                let flat = DVec3::new(p.x, 0.0, p.z);
                let at = mid + (flat - mid) * q;
                DVec3::new(at.x, p.y + up, at.z)
            });
            rings.push(small.collect());
        }
        let last = ts.len() - 2;
        let solids = loft(&rings, [0, 0], 2, |i, j| {
            usize::from((1..last).contains(&i) && clear[j])
        });
        for (mut m, paint) in solids.into_iter().zip([p.body, p.glass]) {
            // Seen from outside.
            m.faces.iter_mut().for_each(|f| f.indices.reverse());
            k.add(0, paint, m, at(0.0, 0.0, 0.0));
        }
    }
}

fn mirror_of(k: &mut Kit, p: &Paints, x: f64, y: f64, z: f64, big: f64) {
    for s in [-1.0, 1.0] {
        let arm = block([0.12 * big, 0.03, 0.04], 0.01);
        k.add(0, p.dark, arm, at(s * (x + 0.03), y - 0.03 * big, z));
        let shell = block([0.19 * big, 0.13 * big, 0.09 * big], 0.035);
        k.add(
            0,
            p.body,
            shell,
            put([s * (x + 0.13 * big), y + 0.02, z], [0.0, -10.0 * s, 0.0]),
        );
        let glass = block([0.16 * big, 0.10 * big, 0.01], 0.004);
        let at_ = [s * (x + 0.137 * big), y + 0.02, z - 0.043 * big];
        k.add(0, p.metal, glass, put(at_, [0.0, -10.0 * s, 0.0]));
    }
}

fn plate_sign(k: &mut Kit, p: &Paints, y: f64, z: f64) {
    let white = match k.paints.iter().position(|q| q.name == "plate") {
        Some(i) => i,
        None => k.paint(Paint::new("plate", [0.75, 0.75, 0.70], 0.5)),
    };
    let s = z.signum();
    k.add(0, p.dark, block([0.54, 0.13, 0.02], 0.004), at(0.0, y, z));
    k.add(
        0,
        white,
        block([0.50, 0.10, 0.02], 0.004),
        at(0.0, y, z + s * 0.006),
    );
}

fn wheels_note(notes: &mut Notes, extra: &str) {
    notes.moves.push(format!(
        "drive it with node.move, `wheels`: [\"{{}}_wheel_*\"], `steers`: [\"{{}}_wheel_f*\"]{extra}"
    ));
}

/// The usual shape stretched to the size asked for: what is made is made in the usual size, so
/// wheels are kept round by the smaller of height and length.
fn stretch(k: &mut Kit, size: Option<[f64; 3]>, usual: [f64; 3]) {
    let Some(size) = size else { return };
    let by = DVec3::from_array([0, 1, 2].map(|i| size[i] / usual[i]));
    let round = by.y.min(by.z);
    for g in &mut k.groups {
        let wheel = g.name.starts_with("wheel");
        g.at *= by;
        if wheel {
            g.at.y *= round / by.y;
        }
    }
    for ((g, _), m) in &mut k.solids {
        let wheel = k.groups[*g].name.starts_with("wheel");
        let s = if wheel {
            DVec3::new(by.x, round, round)
        } else {
            by
        };
        m.positions
            .iter_mut()
            .for_each(|p| *p = (DVec3::from_array(*p) * s).to_array());
    }
}

pub fn car(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let usual = [1.84, 1.46, 4.5];
    let p = paints(k, o, [0.42, 0.018, 0.022]);
    let (r, ax) = (0.335, 0.335);
    let (zf, zb) = (1.38, -1.32);
    let hull = Hull {
        long: 4.5,
        half: 0.90,
        low: 0.21,
        top: vec![
            [-2.25, 0.90],
            [-2.05, 0.985],
            [-1.55, 1.01],
            [-0.6, 0.965],
            [0.7, 0.945],
            [1.2, 0.90],
            [1.8, 0.79],
            [2.1, 0.695],
            [2.25, 0.60],
        ],
        arches: vec![[zb, 0.40], [zf, 0.40]],
        axle: ax,
        inner: 0.60,
        nose: 0.75,
        tail: 0.6,
    };
    hull.build(k, &p, 0.30);
    let cabin = Cabin {
        base: [1.13, -1.78, 0.80],
        roof: [0.30, -1.12, 0.62],
        low: 0.92,
        high: 1.345,
        round: 0.055,
        corner: 0.13,
        glass: [0.12, 0.93],
        side: vec![
            (0.05, false),
            (0.44, true),
            (0.035, false),
            (0.36, true),
            (0.10, false),
        ],
        rear: true,
        crown: 0.045,
    };
    cabin.build(k, &p);
    for (n, x, z) in [
        ("fl", 1.0, zf),
        ("fr", -1.0, zf),
        ("rl", 1.0, zb),
        ("rr", -1.0, zb),
    ] {
        wheel(
            k,
            &p,
            &format!("wheel_{n}"),
            [x * 0.785, ax, z],
            r,
            0.215,
            x,
        );
    }
    // Doors, handles, and the line below the windows.
    let d = 0.0035;
    hull.line(k, p.dark, &[[0.92, 0.93], [0.90, 0.62], [0.80, 0.34]], d);
    hull.line(k, p.dark, &[[-0.14, 0.94], [-0.14, 0.34]], d);
    hull.line(k, p.dark, &[[0.80, 0.34], [-0.82, 0.34]], d);
    hull.line(
        k,
        p.dark,
        &[[-1.06, 0.95], [-1.02, 0.80], [-0.86, 0.62], [-0.82, 0.34]],
        d,
    );
    for z in [0.05, -0.90] {
        for s in [-1.0, 1.0] {
            let q = hull.on(z, 0.80, s);
            k.add(
                0,
                p.body,
                block([0.03, 0.026, 0.17], 0.012),
                at(q[0] + s * 0.004, q[1], q[2]),
            );
        }
    }
    let end = 2.25;
    for s in [-1.0, 1.0] {
        // Lamps follow the corners of the body.
        let lamp = |a: f64, b: f64, lo: f64, hi: f64, z0: f64| {
            let n = 10;
            let rings: Vec<Vec<DVec3>> = (0..=n)
                .map(|i| {
                    let t = i as f64 / n as f64;
                    let x = a + (b - a) * t;
                    // The place along the length where the body is this wide.
                    let sign = z0.signum();
                    let (mut near, mut far) = (z0.abs() - 0.8, z0.abs());
                    for _ in 0..30 {
                        let m = (near + far) / 2.0;
                        if hull.side(sign * m, (lo + hi) / 2.0) > x {
                            near = m;
                        } else {
                            far = m;
                        }
                    }
                    let z = sign * (near + if sign > 0.0 { 0.012 } else { 0.034 });
                    let grow = (1.0 - (2.0 * t - 1.0).powi(6)).max(0.0).sqrt();
                    let (mid, h) = (
                        (lo + hi) / 2.0 + 0.03 * t,
                        (hi - lo) / 2.0 * (0.35 + 0.65 * grow),
                    );
                    let deep = sign * 0.05;
                    vec![
                        DVec3::new(s * x, mid - h, z - deep),
                        DVec3::new(s * x, mid - h * 0.9, z - deep * 0.1),
                        DVec3::new(s * x, mid - h * 0.4, z + deep * 0.12),
                        DVec3::new(s * x, mid + h * 0.4, z + deep * 0.04),
                        DVec3::new(s * x, mid + h * 0.9, z - deep * 0.2),
                        DVec3::new(s * x, mid + h, z - deep),
                    ]
                })
                .collect();
            let mut m = loft(&rings, [0, 0], 1, |_, _| 0).remove(0);
            if m.volume() < 0.0 {
                m.faces.iter_mut().for_each(|f| f.indices.reverse());
            }
            m
        };
        k.add(
            0,
            p.front,
            lamp(0.42, 0.80, 0.555, 0.665, end),
            at(0.0, 0.0, 0.0),
        );
        k.add(
            0,
            p.back,
            lamp(0.40, 0.83, 0.67, 0.80, -end),
            at(0.0, 0.0, 0.0),
        );
        let pipe_ = rod(
            [s * 0.52, 0.27, -end + 0.10],
            [s * 0.52, 0.27, -end - 0.02],
            0.035,
            24,
        );
        k.add(0, p.metal, pipe_, at(0.0, 0.0, 0.0));
    }
    k.add(
        0,
        p.dark,
        block([0.86, 0.09, 0.06], 0.02),
        at(0.0, 0.565, end - 0.015),
    );
    k.add(
        0,
        p.metal,
        block([0.80, 0.012, 0.06], 0.004),
        at(0.0, 0.565, end - 0.006),
    );
    k.add(
        0,
        p.dark,
        block([1.16, 0.12, 0.08], 0.03),
        at(0.0, 0.36, end - 0.03),
    );
    k.add(
        0,
        p.dark,
        block([1.20, 0.13, 0.08], 0.03),
        at(0.0, 0.34, -end + 0.03),
    );
    plate_sign(k, &p, 0.45, end + 0.003);
    plate_sign(k, &p, 0.60, -end - 0.003);
    mirror_of(k, &p, 0.79, 1.0, 0.72, 1.0);
    stretch(k, o.size, usual);
    wheels_note(notes, "");
}

/// A van, or with more windows and height a bus.
#[allow(clippy::too_many_lines)]
fn box_car(k: &mut Kit, o: &Look, notes: &mut Notes, bus: bool) {
    let usual = if bus {
        [2.5, 3.0, 11.0]
    } else {
        [2.0, 2.2, 5.2]
    };
    let paint = if bus {
        [0.55, 0.035, 0.02]
    } else {
        [0.62, 0.63, 0.62]
    };
    let p = paints(k, o, paint);
    let [w, h, l] = usual;
    let end = l / 2.0;
    let r = if bus { 0.48 } else { 0.35 };
    let (zf, zb) = if bus {
        (end - 2.5, -end + 3.0)
    } else {
        (end - 0.95, -end + 1.05)
    };
    let belt = if bus { 1.12 } else { 1.08 };
    let top = if bus {
        vec![[-end, belt], [end, belt]]
    } else {
        vec![
            [-end, belt],
            [end - 1.05, belt],
            [end - 0.5, belt - 0.08],
            [end - 0.1, 0.86],
            [end, 0.78],
        ]
    };
    let hull = Hull {
        long: l,
        half: w / 2.0 - 0.02,
        low: if bus { 0.30 } else { 0.24 },
        top,
        arches: vec![[zb, r + 0.07], [zf, r + 0.07]],
        axle: r,
        inner: w / 2.0 - if bus { 0.45 } else { 0.36 },
        nose: if bus { 0.35 } else { 0.55 },
        tail: 0.22,
    };
    hull.build(k, &p, if bus { 0.40 } else { 0.34 });
    let half = (w / 2.0 - 0.02) * 0.93;
    let side = if bus {
        let mut s = vec![(0.12, false)];
        for _ in 0..7 {
            s.extend([(1.3, true), (0.09, false)]);
        }
        s
    } else {
        vec![(0.06, false), (0.95, true), (0.12, false), (2.6, false)]
    };
    let nose = if bus { end - 0.02 } else { end - 0.62 };
    let cabin = Cabin {
        base: [nose, -end + 0.02, half],
        roof: if bus {
            [end - 0.12, -end + 0.08, half - 0.03]
        } else {
            [end - 1.45, -end + 0.10, half - 0.09]
        },
        low: belt - 0.08,
        high: h - 0.14,
        round: 0.10,
        corner: if bus { 0.22 } else { 0.16 },
        glass: if bus { [0.10, 0.80] } else { [0.14, 0.84] },
        side,
        rear: true,
        crown: 0.04,
    };
    cabin.build(k, &p);
    let wide = if bus { 0.30 } else { 0.225 };
    for (n, x, z) in [
        ("fl", 1.0, zf),
        ("fr", -1.0, zf),
        ("rl", 1.0, zb),
        ("rr", -1.0, zb),
    ] {
        let at_ = [x * (w / 2.0 - 0.05 - wide / 2.0), r, z];
        wheel(k, &p, &format!("wheel_{n}"), at_, r, wide, x);
    }
    let d = 0.004;
    if bus {
        // Two doors on the kerb side.
        let stripe = [[-end + 0.6, 0.86], [end - 0.6, 0.86]];
        hull.line(k, p.metal, &stripe, 0.012);
        for z in [end - 1.15, -0.2] {
            let x = -(half + 0.012);
            for dz in [-0.31, 0.31] {
                let leaf = rect(-0.30, 0.42, 0.30, 2.42);
                let hole = rect(-0.22, 0.56, 0.22, 2.32);
                let frame = plate(&leaf, &[hole], 0.03, 0.004);
                k.add(
                    0,
                    p.dark,
                    frame,
                    put([x - 0.04, 0.0, z + dz], [0.0, 90.0, 0.0]),
                );
                let pane = block([0.012, 1.78, 0.46], 0.003);
                k.add(0, p.glass, pane, at(x - 0.04, 1.44, z + dz));
            }
        }
        // Where it goes to.
        let sign = k.paint(Paint {
            emissive: [1.0, 0.45, 0.05].map(|v| v * if o.lit { 2.5 } else { 0.35 }),
            ..Paint::new("sign", [0.3, 0.14, 0.02], 0.5)
        });
        k.add(
            0,
            p.dark,
            block([1.6, 0.26, 0.08], 0.02),
            at(0.0, 2.68, end - 0.075),
        );
        for i in 0..9 {
            let c = k.chance(i, 40);
            let dash = block([0.05 + 0.08 * c, 0.11, 0.02], 0.004);
            k.add(0, sign, dash, at(-0.6 + 0.15 * i as f64, 2.68, end - 0.030));
        }
    } else {
        hull.line(
            k,
            p.dark,
            &[[end - 0.95 - 0.44, belt - 0.03], [end - 1.42, 0.36]],
            d,
        );
        let back = end - 2.45;
        hull.line(k, p.dark, &[[back, belt - 0.03], [back, 0.36]], d);
        hull.line(k, p.dark, &[[end - 1.42, 0.36], [zb + 0.45, 0.36]], d);
        hull.line(k, p.dark, &[[-end + 0.3, 0.78], [end - 1.5, 0.78]], 0.008);
        let q = hull.on(back + 0.16, 0.96, 1.0);
        for s in [-1.0, 1.0] {
            k.add(
                0,
                p.dark,
                block([0.03, 0.035, 0.2], 0.012),
                at(s * q[0], q[1], q[2]),
            );
        }
        k.add(
            0,
            p.dark,
            block([0.012, 0.36, 0.02], 0.003),
            at(0.0, 0.87, -end - 0.004),
        );
    }
    let lamp = if bus { 0.62 } else { 0.70 };
    for s in [-1.0, 1.0] {
        let x = s * (w / 2.0) * if bus { 0.70 } else { 0.66 };
        let size = if bus {
            [0.34, 0.17, 0.10]
        } else {
            [0.30, 0.20, 0.12]
        };
        let z = end - if bus { 0.02 } else { 0.05 };
        k.add(
            0,
            p.front,
            block(size, 0.05),
            put([x, lamp, z], [0.0, 13.0 * s, 0.0]),
        );
        let tall = if bus { 0.34 } else { 0.42 };
        k.add(
            0,
            p.back,
            block([0.13, tall, 0.06], 0.025),
            at(s * (w / 2.0 - 0.24), 0.90, -end - 0.004),
        );
    }
    let grille = if bus {
        [1.0, 0.16, 0.05]
    } else {
        [0.95, 0.15, 0.06]
    };
    k.add(0, p.dark, block(grille, 0.03), at(0.0, lamp, end - 0.01));
    k.add(
        0,
        p.dark,
        block([w * 0.8, 0.16, 0.10], 0.04),
        at(0.0, 0.42, end - 0.03),
    );
    k.add(
        0,
        p.dark,
        block([w * 0.8, 0.16, 0.10], 0.04),
        at(0.0, 0.42, -end + 0.03),
    );
    plate_sign(k, &p, 0.42, end + 0.022);
    plate_sign(k, &p, 0.62, -end - 0.004);
    if bus {
        mirror_of(k, &p, half - 0.02, 2.2, end + 0.02, 1.7);
    } else {
        mirror_of(k, &p, half - 0.02, belt + 0.12, end - 1.0, 1.25);
    }
    stretch(k, o.size, usual);
    let more = if bus {
        "; its doors are on the side of -X"
    } else {
        ""
    };
    wheels_note(notes, more);
}

pub fn van(k: &mut Kit, o: &Look, notes: &mut Notes) {
    box_car(k, o, notes, false);
}

pub fn bus(k: &mut Kit, o: &Look, notes: &mut Notes) {
    box_car(k, o, notes, true);
}

/// A lorry with a box.
pub fn truck(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let usual = [2.5, 3.6, 8.2];
    let p = paints(k, o, [0.05, 0.13, 0.32]);
    let load = k.paint(Paint::new("box", [0.72, 0.72, 0.70], 0.5));
    let end = 4.1;
    let r = 0.50;
    let (zf, zb) = (end - 1.25, -end + 2.0);
    let hull = Hull {
        long: 2.0,
        half: 1.2,
        low: 0.42,
        top: vec![[-1.0, 1.55], [1.0, 1.55]],
        arches: vec![[-0.25, r + 0.08]],
        axle: r,
        inner: 0.82,
        nose: 0.35,
        tail: 0.12,
    };
    // The cab is made about its own middle and pushed to the front.
    let mut cab = Kit::new(k.seed);
    cab.paints = k.paints.clone();
    hull.build(&mut cab, &p, 0.60);
    Cabin {
        base: [0.98, -0.98, 1.12],
        roof: [0.72, -0.94, 1.06],
        low: 1.48,
        high: 2.62,
        round: 0.13,
        corner: 0.2,
        glass: [0.08, 0.78],
        side: vec![(0.10, false), (0.85, true), (0.62, false)],
        rear: false,
        crown: 0.05,
    }
    .build(&mut cab, &p);
    hull.line(&mut cab, p.dark, &[[0.60, 1.50], [0.60, 0.72]], 0.005);
    hull.line(&mut cab, p.dark, &[[-0.62, 1.50], [-0.62, 1.02]], 0.005);
    let front = 1.0;
    cab.add(
        0,
        p.dark,
        block([1.5, 0.42, 0.06], 0.04),
        at(0.0, 1.18, front),
    );
    for i in 0..3 {
        cab.add(
            0,
            p.metal,
            block([1.4, 0.03, 0.06], 0.008),
            at(0.0, 1.05 + 0.12 * i as f64, front + 0.012),
        );
    }
    cab.add(
        0,
        p.dark,
        block([2.3, 0.34, 0.22], 0.06),
        at(0.0, 0.56, front - 0.02),
    );
    for s in [-1.0, 1.0] {
        cab.add(
            0,
            p.front,
            block([0.34, 0.18, 0.06], 0.04),
            at(s * 0.88, 0.60, front + 0.085),
        );
        let step = block([0.10, 0.05, 0.5], 0.01);
        cab.add(0, p.metal, step, at(s * 1.13, 0.72, 0.55));
    }
    mirror_of(&mut cab, &p, 1.10, 1.95, 0.80, 2.0);
    plate_sign(&mut cab, &p, 0.46, front + 0.10);
    let shift = at(0.0, 0.0, end - 1.0);
    k.paints = cab.paints;
    for ((_, paint), m) in cab.solids {
        k.solids.insert((0, paint), m.transformed(&shift));
    }
    // The frame, the box and what hangs below it.
    for s in [-1.0, 1.0] {
        k.add(
            0,
            p.dark,
            block([0.09, 0.24, 7.6], 0.01),
            at(s * 0.42, 0.88, -0.2),
        );
        k.add(
            0,
            p.metal,
            block([0.05, 0.40, 2.1], 0.02),
            at(s * 1.18, 0.72, 0.35),
        );
        k.add(
            0,
            p.back,
            block([0.32, 0.13, 0.05], 0.02),
            at(s * 0.95, 0.80, -end + 0.03),
        );
    }
    let tank = turned(
        &[
            [0.0, 0.0],
            [0.27, 0.0],
            [0.30, 0.03],
            [0.30, 0.87],
            [0.27, 0.9],
            [0.0, 0.9],
        ],
        40,
    );
    k.add(0, p.metal, tank, put([0.78, 0.72, 0.75], [90.0, 0.0, 0.0]));
    let long = 5.95;
    let z = -end + long / 2.0;
    k.add(
        0,
        load,
        block([2.46, 2.52, long], 0.025),
        at(0.0, 1.05 + 1.26, z),
    );
    k.add(
        0,
        p.metal,
        block([2.5, 0.10, long + 0.03], 0.015),
        at(0.0, 1.06, z),
    );
    for x in [-1.215, 1.215] {
        for zz in [z - long / 2.0 + 0.015, z + long / 2.0 - 0.015] {
            k.add(0, p.metal, block([0.07, 2.5, 0.07], 0.012), at(x, 2.31, zz));
        }
    }
    for x in [-0.62, -0.10, 0.10, 0.62] {
        let bar = rod([x, 1.15, -end - 0.03], [x, 3.5, -end - 0.03], 0.016, 12);
        k.add(0, p.metal, bar, at(0.0, 0.0, 0.0));
    }
    k.add(
        0,
        p.dark,
        block([0.012, 2.4, 0.012], 0.002),
        at(0.0, 2.32, -end - 0.004),
    );
    k.add(
        0,
        p.dark,
        block([2.3, 0.12, 0.08], 0.02),
        at(0.0, 0.58, -end + 0.10),
    );
    plate_sign(k, &p, 0.80, -end - 0.01);
    for (n, x, z) in [
        ("fl", 1.0, zf),
        ("fr", -1.0, zf),
        ("rl", 1.0, zb),
        ("rr", -1.0, zb),
        ("rl_2", 1.0, zb - 1.12),
        ("rr_2", -1.0, zb - 1.12),
    ] {
        wheel(k, &p, &format!("wheel_{n}"), [x * 1.05, r, z], r, 0.30, x);
    }
    stretch(k, o.size, usual);
    wheels_note(notes, "");
}

/// A small sailing boat; y = 0 is the water.
pub fn sailboat(k: &mut Kit, o: &Look, notes: &mut Notes) {
    let usual = [2.3, 8.4, 6.6];
    let gloss = Paint {
        coat: 1.0,
        ..Paint::new("body", o.color.unwrap_or([0.72, 0.73, 0.72]), 0.35)
    };
    let body = k.paint(gloss);
    let wood = k.paint(Paint::wood("deck", [0.42, 0.24, 0.11]));
    let metal = k.paint(Paint::metal("metal", [0.62, 0.63, 0.65], 0.3));
    let sail = k.paint(Paint {
        double_sided: true,
        ..Paint::new("sail", o.second.unwrap_or([0.80, 0.78, 0.72]), 0.85)
    });
    let rope = k.paint(Paint::new("rope", [0.05, 0.05, 0.055], 0.7));
    let stripe = k.paint(Paint::new("bottom", [0.20, 0.03, 0.03], 0.6));
    let (half, end) = (1.15, 3.3);
    let wide = |t: f64| {
        curve(
            &[
                [-1.0, 0.70],
                [-0.4, 0.98],
                [0.0, 1.0],
                [0.5, 0.80],
                [0.85, 0.36],
                [1.0, 0.03],
            ],
            t,
        )
    };
    let deck = |t: f64| 0.62 + 0.16 * (t.max(-0.4) + 0.4).powi(2);
    let keel = |t: f64| {
        curve(
            &[
                [-1.0, 0.05],
                [-0.6, -0.22],
                [0.1, -0.42],
                [0.7, -0.22],
                [0.93, 0.15],
                [1.0, 0.55],
            ],
            t,
        )
    };
    let n = 40;
    let rows = 12;
    let rings: Vec<Vec<DVec3>> = (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64 * 2.0 - 1.0;
            let (b, y0, y1) = (half * wide(t), keel(t), deck(t));
            let right: Vec<DVec3> = (0..=rows)
                .map(|j| {
                    let u = j as f64 / rows as f64;
                    let x = b * (u * std::f64::consts::FRAC_PI_2).sin().powf(0.75);
                    DVec3::new(x, y0 + (y1 - y0) * u.powf(1.7), t * end)
                })
                .collect();
            let left = right
                .iter()
                .rev()
                .take(rows)
                .map(|p| DVec3::new(-p.x, p.y, p.z));
            let left: Vec<DVec3> = left.collect();
            right.into_iter().chain(left).collect()
        })
        .collect();
    let m = rings[0].len();
    let skin = loft(&rings, [0, 0], 3, |i, j| {
        if j == rows {
            return 1;
        }
        let y = rings[i][j].y.max(rings[i][(j + 1) % m].y);
        if y < 0.09 {
            2
        } else {
            0
        }
    });
    for (m, paint) in skin.into_iter().zip([body, wood, stripe]) {
        k.add(0, paint, m, at(0.0, 0.0, 0.0));
    }
    // A rail, the cabin and the cockpit's edge.
    for s in [-1.0, 1.0] {
        let path: Vec<[f64; 3]> = (0..=24)
            .map(|i| {
                let t = i as f64 / 24.0 * 1.99 - 1.0;
                [s * half * wide(t), deck(t) + 0.012, t * end]
            })
            .collect();
        k.add(0, wood, pipe(&path, 0.022, false, 10), at(0.0, 0.0, 0.0));
    }
    let glass = k.paint(Paint {
        coat: 1.0,
        ..Paint::new("glass", GLASS, 0.05)
    });
    k.add(
        0,
        body,
        wedge([1.25, 0.42, 1.9], 0.09, [0.86, 0.90], [1.0; 2]),
        at(0.0, 0.88, 0.75),
    );
    for s in [-1.0, 1.0] {
        for z in [0.35, 0.85, 1.3] {
            let port = block([0.03, 0.13, 0.32], 0.012);
            k.add(
                0,
                glass,
                port,
                put([s * 0.585, 0.90, z], [0.0, 0.0, 12.0 * s]),
            );
        }
    }
    let well = [rect(-0.62, -1.15, 0.62, 1.15)];
    let rim = engine3d_geometry::extrude::onto(
        plate(&rect(-0.68, -1.21, 0.68, 1.21), &well, 0.16, 0.01),
        1,
    );
    k.add(0, wood, rim, at(0.0, 0.70, -1.55));
    let inside = k.paint(Paint::new("inside", [0.10, 0.06, 0.035], 0.8));
    k.add(
        0,
        inside,
        block([1.24, 0.02, 2.3], 0.0),
        at(0.0, 0.648, -1.55),
    );
    for s in [-1.0, 1.0] {
        k.add(
            0,
            wood,
            block([0.30, 0.03, 2.2], 0.005),
            at(s * 0.45, 0.70, -1.55),
        );
    }
    k.add(
        0,
        metal,
        rod([0.0, 0.7, 1.05], [0.0, 8.35, 0.95], 0.045, 16),
        at(0.0, 0.0, 0.0),
    );
    let g = k.group("boom", 0, [0.0, 1.45, 1.0]);
    k.add(
        g,
        metal,
        rod([0.0, 0.0, -0.05], [0.0, -0.02, -3.2], 0.035, 14),
        at(0.0, 0.0, 0.0),
    );
    // Sails with a belly.
    let cloth = |foot: [DVec3; 2], head: DVec3, belly: f64, roach: f64| {
        let (nu, nv) = (16, 24);
        let mut s = engine3d_geometry::Mesh::default();
        for j in 0..=nv {
            let v = j as f64 / nv as f64;
            for i in 0..=nu {
                let u = i as f64 / nu as f64;
                let a = foot[0].lerp(head, v);
                let b = foot[1].lerp(head, v) + DVec3::Z * roach * (v * (1.0 - v)) * -4.0;
                let deep = belly
                    * (u * (1.0 - u) * 4.0)
                    * (1.0 - v).powf(0.6)
                    * (0.35 + 0.65 * (v * 4.0).min(1.0));
                s.positions
                    .push((a.lerp(b, u) + DVec3::X * deep).to_array());
            }
        }
        for j in 0..nv {
            for i in 0..nu {
                let c = |i: usize, j: usize| (j * (nu + 1) + i) as u32;
                s.faces.push(engine3d_geometry::Face {
                    indices: vec![c(i, j), c(i + 1, j), c(i + 1, j + 1), c(i, j + 1)],
                    uvs: Vec::new(),
                    tag: Some("cloth".into()),
                });
            }
        }
        s
    };
    let main = cloth(
        [DVec3::new(0.0, 0.08, -0.06), DVec3::new(0.0, 0.06, -3.1)],
        DVec3::new(0.0, 6.7, -0.10),
        0.30,
        0.28,
    );
    k.add(g, sail, main, at(0.0, 0.0, 0.0));
    let jib = cloth(
        [DVec3::new(0.0, 1.0, 3.12), DVec3::new(0.25, 1.15, 0.85)],
        DVec3::new(0.0, 6.9, 1.02),
        0.26,
        -0.05,
    );
    k.add(0, sail, jib, at(0.0, 0.0, 0.0));
    let mut stays = vec![
        [[0.0, 0.95, 3.2], [0.0, 7.0, 1.0]],
        [[0.0, 0.7, -3.25], [0.0, 8.3, 0.95]],
    ];
    for s in [-1.0, 1.0] {
        stays.push([[s * 1.10, 0.68, 0.85], [0.0, 6.9, 0.97]]);
    }
    for [a, b] in stays {
        k.add(0, rope, rod(a, b, 0.008, 6), at(0.0, 0.0, 0.0));
    }
    stretch(k, o.size, usual);
    notes
        .moves
        .push("y = 0 is the waterline; `{}_boom` swings the main sail about Y".into());
}
