//! Trees and bushes: a trunk, limbs off it, twigs off those, and leaves on the twigs. Each kind
//! is a set of numbers; chance only bends them a little, so that no two seeds look the same.

use crate::noise::{noise, random};
use crate::{par, Face, Mesh};
use glam::DVec3;
use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Oak,
    Birch,
    Pine,
    Spruce,
    Cypress,
    Willow,
    Palm,
    Bush,
}

#[derive(Debug, Clone)]
pub struct Tree {
    pub kind: Kind,
    /// Metres, about.
    pub height: f64,
    pub seed: u64,
    /// 0 (bare) to 1.
    pub leaves: f64,
    /// 0.1 (few, larger parts) to 2.
    pub detail: f64,
    /// Linear RGB. `None`: as the kind has it.
    pub leaf_color: Option<DVec3>,
    pub bark_color: Option<DVec3>,
}

/// How a part moves in the wind.
#[derive(Debug, Clone, Copy)]
struct Hold {
    /// Where its limb leaves the trunk, which limb it is and how far along (metres) this is.
    limb: u32,
    along: f32,
    /// Leaves flutter by this much more, and each has its own time.
    leaf: f32,
    own: f32,
}

/// A grown tree: its mesh stands on Y = 0 round the origin.
pub struct Grown {
    pub mesh: Mesh,
    holds: Vec<Hold>,
    height: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Leaf {
    /// Folded along the middle: length, width.
    Broad(f64, f64),
    /// Thin ones all round the twig.
    Needle(f64, f64),
}

/// The numbers of a kind. Lengths are shares of the height unless said otherwise.
struct Habit {
    height: f64,
    /// Thickness of the trunk at the foot, its length, how it winds.
    trunk: (f64, f64, f64),
    /// Limbs: how many, where the first leaves the trunk, how many leave at one height.
    limbs: (usize, f64, usize),
    /// Length of the limbs at five places from the lowest to the highest.
    crown: [f64; 5],
    /// Degrees from upright for the lowest and the highest limb.
    lean: (f64, f64),
    /// How much limbs and twigs bend up (above 0) or down as they grow.
    lift: (f64, f64),
    /// Twigs per limb, their length as a share of the limb's, their lean off it in degrees.
    twigs: (usize, f64, f64),
    /// Shoots per twig, their length as a share of the twig's. 0: leaves sit on the twigs.
    shoots: (usize, f64),
    /// Leaves on each twig or shoot; their size in metres for a tree of `height`.
    leaves: usize,
    leaf: Leaf,
    green: [f64; 3],
    bark: [f64; 3],
}

fn habit(kind: Kind) -> Habit {
    match kind {
        Kind::Oak => Habit {
            height: 9.0,
            trunk: (0.030, 0.80, 0.16),
            limbs: (24, 0.20, 1),
            crown: [0.40, 0.46, 0.40, 0.30, 0.18],
            lean: (72.0, 22.0),
            lift: (0.35, 0.1),
            twigs: (9, 0.42, 48.0),
            shoots: (5, 0.5),
            leaves: 17,
            leaf: Leaf::Broad(0.18, 0.115),
            green: [0.08, 0.165, 0.028],
            bark: [0.085, 0.058, 0.038],
        },
        Kind::Birch => Habit {
            height: 11.0,
            trunk: (0.012, 0.97, 0.05),
            limbs: (30, 0.22, 1),
            crown: [0.20, 0.24, 0.21, 0.15, 0.07],
            lean: (52.0, 26.0),
            lift: (0.1, -0.9),
            twigs: (8, 0.55, 45.0),
            shoots: (4, 0.55),
            leaves: 10,
            leaf: Leaf::Broad(0.17, 0.12),
            green: [0.14, 0.23, 0.04],
            bark: [0.62, 0.60, 0.55],
        },
        Kind::Pine => Habit {
            height: 12.0,
            trunk: (0.016, 0.99, 0.015),
            limbs: (119, 0.10, 7),
            crown: [0.25, 0.21, 0.155, 0.10, 0.03],
            lean: (98.0, 55.0),
            lift: (0.12, 0.0),
            twigs: (13, 0.40, 52.0),
            shoots: (0, 0.0),
            leaves: 27,
            leaf: Leaf::Needle(0.27, 0.043),
            green: [0.04, 0.10, 0.04],
            bark: [0.11, 0.062, 0.038],
        },
        Kind::Spruce => Habit {
            height: 16.0,
            trunk: (0.013, 0.99, 0.01),
            limbs: (196, 0.055, 7),
            crown: [0.195, 0.165, 0.122, 0.066, 0.016],
            lean: (114.0, 24.0),
            lift: (0.42, -0.25),
            twigs: (12, 0.42, 50.0),
            shoots: (0, 0.0),
            leaves: 20,
            leaf: Leaf::Needle(0.36, 0.085),
            green: [0.026, 0.066, 0.030],
            bark: [0.095, 0.06, 0.042],
        },
        Kind::Cypress => Habit {
            height: 9.0,
            trunk: (0.014, 0.97, 0.02),
            limbs: (120, 0.04, 2),
            crown: [0.17, 0.21, 0.19, 0.14, 0.07],
            lean: (26.0, 10.0),
            lift: (0.5, 0.6),
            twigs: (8, 0.36, 32.0),
            shoots: (0, 0.0),
            leaves: 34,
            leaf: Leaf::Needle(0.16, 0.034),
            green: [0.035, 0.085, 0.028],
            bark: [0.13, 0.088, 0.06],
        },
        Kind::Willow => Habit {
            height: 8.0,
            trunk: (0.036, 0.62, 0.14),
            limbs: (20, 0.34, 1),
            crown: [0.36, 0.44, 0.42, 0.34, 0.22],
            lean: (56.0, 24.0),
            lift: (-0.35, -2.6),
            twigs: (24, 1.0, 50.0),
            shoots: (0, 0.0),
            leaves: 48,
            leaf: Leaf::Broad(0.22, 0.045),
            green: [0.15, 0.23, 0.05],
            bark: [0.10, 0.076, 0.05],
        },
        Kind::Palm => Habit {
            height: 8.0,
            trunk: (0.022, 0.84, 0.0),
            limbs: (22, 1.0, 1),
            crown: [0.36; 5],
            lean: (98.0, 18.0),
            lift: (-1.5, 0.0),
            twigs: (44, 0.30, 62.0),
            shoots: (0, 0.0),
            leaves: 0,
            leaf: Leaf::Broad(0.85, 0.055),
            green: [0.075, 0.17, 0.03],
            bark: [0.20, 0.145, 0.095],
        },
        Kind::Bush => Habit {
            height: 1.2,
            trunk: (0.02, 0.08, 0.0),
            limbs: (26, 0.0, 26),
            crown: [0.62; 5],
            lean: (62.0, 4.0),
            lift: (0.2, 0.2),
            twigs: (8, 0.42, 45.0),
            shoots: (3, 0.55),
            leaves: 12,
            leaf: Leaf::Broad(0.055, 0.034),
            green: [0.075, 0.17, 0.035],
            bark: [0.10, 0.07, 0.045],
        },
    }
}

/// Repeatable chance.
struct Dice(u64, i64);

impl Dice {
    /// 0 to 1.
    fn one(&mut self) -> f64 {
        self.1 += 1;
        random([self.1, 7, 0], self.0)
    }

    /// `v` more or less by up to this share.
    fn about(&mut self, v: f64, share: f64) -> f64 {
        v * (1.0 + (self.one() * 2.0 - 1.0) * share)
    }

    fn way(&mut self) -> DVec3 {
        let (z, a) = (self.one() * 2.0 - 1.0, self.one() * TAU);
        let r = (1.0 - z * z).max(0.0).sqrt();
        DVec3::new(r * a.cos(), z, r * a.sin())
    }
}

/// A grown piece of wood: points, and the radius at each.
struct Stick {
    points: Vec<DVec3>,
    radii: Vec<f64>,
}

impl Stick {
    fn length(&self) -> f64 {
        self.points.windows(2).map(|w| w[0].distance(w[1])).sum()
    }

    /// Place, direction and radius at a share of the way.
    fn at(&self, t: f64) -> (DVec3, DVec3, f64) {
        let last = self.points.len() - 1;
        let x = t.clamp(0.0, 1.0) * last as f64;
        let i = (x as usize).min(last - 1);
        let f = x - i as f64;
        let (a, b) = (self.points[i], self.points[i + 1]);
        let r = self.radii[i] + (self.radii[i + 1] - self.radii[i]) * f;
        (a.lerp(b, f), (b - a).try_normalize().unwrap_or(DVec3::Y), r)
    }
}

struct Shoot {
    start: DVec3,
    dir: DVec3,
    length: f64,
    steps: usize,
    radius: (f64, f64),
    /// Bends to all sides, and up or down.
    winds: f64,
    lift: f64,
}

fn grow_stick(d: &mut Dice, s: &Shoot) -> Stick {
    let step = s.length / s.steps as f64;
    let mut dir = s.dir;
    let mut points = vec![s.start];
    for k in 0..s.steps {
        dir = (dir + d.way() * s.winds + DVec3::Y * (s.lift / s.steps as f64))
            .try_normalize()
            .unwrap_or(s.dir);
        points.push(points[k] + dir * step);
    }
    let radii = (0..=s.steps)
        .map(|k| {
            let t = k as f64 / s.steps as f64;
            s.radius.0 + (s.radius.1 - s.radius.0) * t.powf(0.8)
        })
        .collect();
    Stick { points, radii }
}

/// Turned away from `along` by `deg`, at `spin` round it.
fn aside(along: DVec3, deg: f64, spin: f64) -> DVec3 {
    let (a, b) = along.any_orthonormal_pair();
    let (s, c) = deg.to_radians().sin_cos();
    along * c + (a * spin.cos() + b * spin.sin()) * s
}

#[derive(Default, Clone)]
struct Parts {
    mesh: Mesh,
    holds: Vec<Hold>,
}

impl Parts {
    fn push(&mut self, p: DVec3, color: DVec3, hold: Hold) -> u32 {
        self.mesh.positions.push(p.to_array());
        self.mesh.colors.push(color.as_vec3().to_array());
        self.holds.push(hold);
        self.mesh.positions.len() as u32 - 1
    }

    fn face(&mut self, indices: Vec<u32>, tag: &str) {
        self.mesh.faces.push(Face {
            indices,
            uvs: Vec::new(),
            tag: Some(tag.to_owned()),
        });
    }

    /// A tube along the stick, closed at the tip.
    fn wood(
        &mut self,
        stick: &Stick,
        sides: u32,
        hold: impl Fn(f64) -> Hold,
        color: impl Fn(DVec3, f64) -> DVec3,
        swell: impl Fn(usize, f64) -> f64,
    ) {
        let last = stick.points.len() - 1;
        let first = self.mesh.positions.len() as u32;
        let mut side = DVec3::ZERO;
        let mut along = 0.0;
        for j in 0..=last {
            let p = stick.points[j];
            let (from, to) = (
                stick.points[j.saturating_sub(1)],
                stick.points[(j + 1).min(last)],
            );
            let way = (to - from).try_normalize().unwrap_or(DVec3::Y);
            side = (side - way * side.dot(way))
                .try_normalize()
                .unwrap_or_else(|| way.any_orthonormal_vector());
            let up = way.cross(side);
            along += p
                .distance(from)
                .min(p.distance(stick.points[j.saturating_sub(1)]));
            for k in 0..sides {
                let a = f64::from(k) / f64::from(sides) * TAU;
                let out = side * a.cos() + up * a.sin();
                let q = p + out * (stick.radii[j] * swell(j, a));
                self.push(q, color(q, along), hold(along));
            }
        }
        for j in 0..last as u32 {
            for k in 0..sides {
                let at = |j: u32, k: u32| first + j * sides + k % sides;
                self.face(
                    vec![at(j, k), at(j, k + 1), at(j + 1, k + 1), at(j + 1, k)],
                    "bark",
                );
            }
        }
        let tip = first + last as u32 * sides;
        self.face((tip..tip + sides).collect(), "bark");
    }

    /// One leaf from `p` along `dir`, its face towards `up`.
    fn broad(&mut self, p: DVec3, dir: DVec3, up: DVec3, size: (f64, f64), c: DVec3, hold: Hold) {
        let side = dir
            .cross(up)
            .try_normalize()
            .unwrap_or_else(|| dir.any_orthonormal_vector());
        let up = side.cross(dir);
        let (l, w) = size;
        let still = Hold { leaf: 0.0, ..hold };
        let a = self.push(p, c * 0.75, still);
        let half = Hold {
            leaf: hold.leaf * 0.5,
            ..hold
        };
        let mid = p + dir * (l * 0.45) + up * (w * 0.18);
        let b = self.push(mid - side * (w * 0.5), c, half);
        let e = self.push(mid + side * (w * 0.5), c, half);
        let t = self.push(p + dir * l - up * (l * 0.12), c * 1.1, hold);
        self.face(vec![a, e, t], "leaf");
        self.face(vec![a, t, b], "leaf");
    }

    fn join(&mut self, o: Parts) {
        let first = self.mesh.positions.len() as u32;
        self.mesh.positions.extend(o.mesh.positions);
        self.mesh.colors.extend(o.mesh.colors);
        self.holds.extend(o.holds);
        self.mesh
            .faces
            .extend(o.mesh.faces.into_iter().map(|mut f| {
                for i in &mut f.indices {
                    *i += first;
                }
                f
            }));
    }
}

/// How high a tree of this kind is when nothing is said.
pub fn usual_height(kind: Kind) -> f64 {
    habit(kind).height
}

/// Dark marks on birch bark, furrows on the others.
fn bark(kind: Kind, base: DVec3, p: DVec3, scale: f64, seed: u64) -> DVec3 {
    let q = p / scale;
    if kind == Kind::Birch {
        let mark = noise(DVec3::new(q.x * 4.0, q.y * 4.5, q.z * 4.0), seed, None);
        let low = (1.0 - p.y / (0.9 * scale)).clamp(0.0, 1.0);
        let dark = ((mark - 0.22 + low * 0.3) * 9.0).clamp(0.0, 1.0);
        return base * (1.0 - dark * 0.9);
    }
    let n = noise(DVec3::new(q.x * 7.0, q.y * 1.6, q.z * 7.0), seed, None);
    base * (1.0 + 0.55 * n)
}

/// With less detail than this an evergreen is one ragged surface.
const FAR: f64 = 0.1;

/// Ragged skirts one over the other, some hundred triangles: an evergreen from afar, and the
/// dark inside of a dense one. `wide`: share of the length of its limbs.
fn boughs(out: &mut Parts, h: &Habit, of: &Tree, wide: f64, color: DVec3) {
    let mut d = Dice(of.seed ^ 0x5b0f, 0);
    let (rows, sides) = (if h.limbs.1 < 0.05 { 8 } else { 7 }, 9u32);
    let size = of.height;
    let long = |t: f64| {
        let x = t.clamp(0.0, 1.0) * 4.0;
        let k = (x as usize).min(3);
        // Limbs that stand up reach less far out.
        let lean = (h.lean.0 + (h.lean.1 - h.lean.0) * t).to_radians().sin();
        let long = h.crown[k] + (h.crown[k + 1] - h.crown[k]) * (x - k as f64);
        1.15 * long * lean * size * wide
    };
    let hang = h.lean.0 > 90.0;
    let ring = |out: &mut Parts, d: &mut Dice, row: usize, y: f64, r: f64, tips: bool| -> u32 {
        let first = out.mesh.positions.len() as u32;
        let turn = d.one() * TAU;
        for k in 0..sides * 2 {
            // Tips and gaps between them by turns.
            let tip = tips && k % 2 == 0;
            let r = d.about(if tips && !tip { r * 0.62 } else { r }, 0.16);
            let a = turn + (f64::from(k) + (d.one() - 0.5) * 0.5) / f64::from(sides * 2) * TAU;
            let down = if tip && hang { 0.16 * r } else { 0.0 };
            let y = (d.about(y, 0.012) - down).max(0.0);
            let light = if tip { 1.35 } else { 0.7 };
            let hold = Hold {
                limb: row as u32,
                along: r as f32,
                leaf: 0.0,
                own: 0.0,
            };
            let p = DVec3::new(a.cos() * r, y, a.sin() * r);
            out.push(p, color * d.about(light, 0.2), hold);
        }
        first
    };
    let up = |t: f64| (h.limbs.1 + (1.0 - h.limbs.1) * t) * size;
    let n = sides * 2;
    let mut above: Option<u32> = None;
    for row in 0..rows {
        // Rows are closer together at the top.
        let at = |k: usize| 1.0 - (1.0 - k as f64 / rows as f64).powf(1.25);
        let (low, high) = (at(row), at(row + 1));
        let r = long(low);
        let foot = ring(out, &mut d, row, up(low), r, true);
        if let Some(from) = above {
            // The dark side of these boughs, seen from below.
            for k in 0..n {
                let l = (k + 1) % n;
                out.face(vec![from + k, from + l, foot + l], "leaf");
                out.face(vec![from + k, foot + l, foot + k], "leaf");
            }
        }
        let y = up(high);
        if row + 1 == rows {
            let hold = Hold {
                limb: row as u32,
                along: 0.0,
                leaf: 0.0,
                own: 0.0,
            };
            let top = out.push(DVec3::Y * (size * 0.995), color, hold);
            for k in 0..n {
                out.face(vec![foot + k, foot + (k + 1) % n, top], "leaf");
            }
        } else {
            let neck = ring(out, &mut d, row, y, long(high) * 0.42, false);
            for k in 0..n {
                let l = (k + 1) % n;
                out.face(vec![foot + k, foot + l, neck + l], "leaf");
                out.face(vec![foot + k, neck + l, neck + k], "leaf");
            }
            above = Some(neck);
        }
    }
}

pub fn grow(of: &Tree) -> Grown {
    let h = habit(of.kind);
    let size = of.height;
    let scale = size / h.height;
    let seed = of.seed;
    let mut d = Dice(seed, 0);
    let bark_base = of.bark_color.unwrap_or(DVec3::from_array(h.bark));
    let green = of.leaf_color.unwrap_or(DVec3::from_array(h.green));
    // Shared among limbs, twigs, shoots and leaves, so that all together are that many.
    let levels = if h.shoots.0 > 0 { 4.0 } else { 3.0 };
    let share = of.detail.powf(1.0 / levels);
    let many = |n: usize, least: usize| ((n as f64 * share).round() as usize).max(least);

    // The trunk.
    let steps = match of.kind {
        Kind::Palm => 44,
        // Enough corners for the marks on its bark.
        Kind::Birch => many(110, 10),
        _ => many(24, 6),
    };
    let sides = many(if of.kind == Kind::Birch { 20 } else { 12 }, 5) as u32;
    let trunk_r = h.trunk.0 * size;
    let mut trunk = grow_stick(
        &mut d,
        &Shoot {
            start: DVec3::ZERO,
            dir: DVec3::Y,
            length: h.trunk.1 * size,
            steps,
            radius: (
                trunk_r,
                trunk_r
                    * match of.kind {
                        Kind::Palm => 0.62,
                        Kind::Bush => 1.0,
                        _ => 0.08,
                    },
            ),
            winds: h.trunk.2 * (18.0 / steps as f64).sqrt(),
            lift: h.trunk.2 * 6.0,
        },
    );
    if of.kind == Kind::Palm {
        // It leans at the foot and rights itself.
        let a = d.one() * TAU;
        let far = size * d.about(0.13, 0.6);
        let out = DVec3::new(a.cos(), 0.0, a.sin());
        for (k, p) in trunk.points.iter_mut().enumerate() {
            let t = k as f64 / steps as f64;
            *p += out * (far * (1.0 - (1.0 - t).powi(2)));
        }
    }
    let kind = of.kind;
    let mut all = Parts::default();
    all.wood(
        &trunk,
        sides,
        |_| Hold {
            limb: u32::MAX,
            along: 0.0,
            leaf: 0.0,
            own: 0.0,
        },
        |p, _| bark(kind, bark_base, p, scale, seed),
        |j, a| {
            if kind == Kind::Palm {
                return 1.0 + if j % 2 == 0 { 0.09 } else { -0.02 };
            }
            // Wider where it stands, with roots showing.
            let y = trunk.points[j].y / size;
            let foot = (-y / 0.035).exp();
            1.0 + foot * (0.45 + 0.35 * (a * 5.0 + seed as f64).sin()) + 0.05 * (a * 3.0).sin()
        },
    );

    let evergreen = matches!(kind, Kind::Pine | Kind::Spruce | Kind::Cypress);
    let far = evergreen && of.detail < FAR;
    if of.leaves > 0.0 && (far || kind == Kind::Spruce) {
        let (wide, color) = if far {
            (1.0, green * 0.8)
        } else {
            (0.5, green * 0.35)
        };
        boughs(&mut all, &h, of, wide, color);
        if far {
            return Grown {
                mesh: all.mesh,
                holds: all.holds,
                height: size,
            };
        }
    }

    let young = if kind == Kind::Spruce { 0.72 } else { 0.0 };
    // Each limb grows by itself, with its own chance.
    let n = many(h.limbs.0, 3);
    let limbs = par::map(n, |i| {
        let mut d = Dice(seed ^ (0x51ed_270b * (i as u64 + 1)), 0);
        let row = i / h.limbs.2;
        let rows = n.div_ceil(h.limbs.2);
        let mut t = if rows > 1 {
            row as f64 / (rows - 1) as f64
        } else {
            i as f64 / (n - 1).max(1) as f64
        };
        if h.limbs.2 == 1 && kind != Kind::Palm {
            t = (t + (d.one() - 0.5) / n as f64).clamp(0.0, 1.0);
        }
        let x = t * 4.0;
        let k = (x as usize).min(3);
        let long = h.crown[k] + (h.crown[k + 1] - h.crown[k]) * (x - k as f64);
        let long = d.about(long * size, if kind == Kind::Palm { 0.08 } else { 0.2 });
        let up = h.limbs.1 + (1.0 - h.limbs.1) * t;
        let (start, dir, thick) = trunk.at(if rows > 1 && kind != Kind::Palm {
            up
        } else {
            1.0
        });
        // One after the other a golden angle on, those of one height evenly round it.
        let spin = if h.limbs.2 == 1 || rows == 1 {
            i as f64 * 2.399_963 + d.one() * 0.5
        } else {
            (i % h.limbs.2) as f64 / h.limbs.2 as f64 * TAU + row as f64 * 0.7 + d.one() * 0.3
        };
        let lean = h.lean.0 + (h.lean.1 - h.lean.0) * t;
        let dir = aside(
            dir.lerp(DVec3::Y, 0.6).normalize(),
            d.about(lean, 0.12),
            spin,
        );
        let limb_r = (thick * 0.62).min(long * 0.024).max(long * 0.006);
        let limb = grow_stick(
            &mut d,
            &Shoot {
                start,
                dir,
                length: long,
                steps: if kind == Kind::Palm { 12 } else { many(8, 4) },
                radius: (limb_r, limb_r * 0.2),
                winds: match kind {
                    Kind::Palm => 0.0,
                    Kind::Pine | Kind::Spruce => 0.05,
                    Kind::Cypress => 0.08,
                    _ => 0.17,
                },
                lift: h.lift.0,
            },
        );
        let base = i as u32;
        let hold = |along: f64| Hold {
            limb: base,
            along: along as f32,
            leaf: 0.0,
            own: 0.0,
        };
        let mut out = Parts::default();
        let palm = kind == Kind::Palm;
        let stem = if palm { green * 1.5 } else { bark_base };
        out.wood(
            &limb,
            many(6, 3) as u32,
            hold,
            |p, _| {
                if palm {
                    stem
                } else {
                    bark(kind, stem, p, scale, seed)
                }
            },
            |_, _| 1.0,
        );
        // Leaves inside are older and darker, and each tree and leaf is a little different.
        let tint = |d: &mut Dice, p: DVec3| {
            let v = d.about(1.0, 0.28);
            let warm = 1.0 + (noise(p / (0.35 * size), seed ^ 5, None)) * 0.35;
            green * DVec3::new(v * warm, v, v * 0.9)
        };
        let big = scale / of.detail.sqrt();
        if palm {
            if of.leaves <= 0.0 {
                return out;
            }
            let pairs = many(h.twigs.0, 8);
            let Leaf::Broad(l, w) = h.leaf else {
                return out;
            };
            for j in 0..pairs * 2 {
                let t = 0.10 + 0.90 * ((j / 2) as f64 + 0.5) / pairs as f64;
                if d.one() > of.leaves {
                    continue;
                }
                let (p, along, _) = limb.at(t);
                let side = along
                    .cross(DVec3::Y)
                    .try_normalize()
                    .unwrap_or_else(|| along.any_orthonormal_vector());
                let hand = if j % 2 == 0 { 1.0 } else { -1.0 };
                let up = if side.cross(along).y > 0.0 {
                    side.cross(along)
                } else {
                    -side.cross(along)
                };
                let way = (side * hand + along * (0.55 + 0.9 * t) + up * d.about(0.22, 0.8)
                    - DVec3::Y * 0.25)
                    .normalize();
                // Longest a third of the way out.
                let long = l * (1.0 - ((t - 0.35) / 0.75).powi(2)).max(0.12);
                let c = tint(&mut d, p);
                let held = Hold {
                    leaf: 0.12,
                    own: d.one() as f32,
                    ..hold(t * long)
                };
                out.broad(p, way, up, (d.about(long, 0.1) * scale, w * big), c, held);
            }
            return out;
        }
        let limb_len = limb.length();
        let bush = kind == Kind::Bush;
        let twigs = many(h.twigs.0, 2);
        for j in 0..=twigs {
            // The last goes on where the limb ends.
            let end = j == twigs;
            let t = if end {
                0.98
            } else {
                let from = if bush { 0.3 } else { 0.22 };
                from + (1.0 - from) * (j as f64 + d.one() * 0.8) / twigs as f64
            };
            let (p, along, thick) = limb.at(t);
            let lean = if end { 8.0 } else { d.about(h.twigs.2, 0.25) };
            // Pine limbs are flat: twigs to the left and right.
            let dir = if matches!(kind, Kind::Pine | Kind::Spruce) {
                let side = along.cross(DVec3::Y).normalize_or_zero();
                let hand = if j % 2 == 0 { 1.0 } else { -1.0 };
                let (s, c) = lean.to_radians().sin_cos();
                (along * c + side * (hand * s)).normalize_or(along)
            } else {
                aside(along, lean, j as f64 * 2.399_963 + d.one())
            };
            let falls = kind == Kind::Willow;
            let long = limb_len * h.twigs.1 * if falls { 1.0 } else { 1.15 - 0.65 * t };
            let mut long = d.about(long, 0.25);
            if falls {
                // Not into the ground.
                long = long.min(p.y * 0.8).max(limb_len * 0.2);
            }
            let r = (thick * 0.7).min(long * 0.016).max(long * 0.003);
            let twig = grow_stick(
                &mut d,
                &Shoot {
                    start: p,
                    dir,
                    length: long,
                    steps: if falls { many(9, 5) } else { many(5, 3) },
                    radius: (r, r * 0.25),
                    winds: match kind {
                        Kind::Pine | Kind::Spruce | Kind::Willow => 0.06,
                        _ => 0.2,
                    },
                    lift: h.lift.1,
                },
            );
            let far = limb_len * t;
            let wood = |p: DVec3| bark(kind, bark_base * 0.8, p, scale, seed);
            let round = |_: usize, _: f64| 1.0;
            out.wood(
                &twig,
                many(4, 3) as u32,
                |a| hold(far + a),
                |p, _| wood(p),
                round,
            );
            let shoots = if h.shoots.0 == 0 {
                Vec::new()
            } else {
                let n = many(h.shoots.0, 1);
                (0..=n)
                    .map(|k| {
                        let end = k == n;
                        let t = if end {
                            0.95
                        } else {
                            0.2 + 0.75 * (k as f64 + d.one()) / n as f64
                        };
                        let (p, along, r) = twig.at(t);
                        let lean = if end { 10.0 } else { d.about(50.0, 0.3) };
                        let dir = aside(along, lean, k as f64 * 2.399_963 + d.one());
                        let long = d.about(long * h.shoots.1, 0.3);
                        let s = grow_stick(
                            &mut d,
                            &Shoot {
                                start: p,
                                dir,
                                length: long,
                                steps: 3,
                                radius: (r * 0.7, r * 0.25),
                                winds: 0.22,
                                lift: h.lift.1,
                            },
                        );
                        out.wood(&s, 3, |a| hold(far + t * long + a), |p, _| wood(p), round);
                        s
                    })
                    .collect()
            };
            let on: Vec<&Stick> = if shoots.is_empty() {
                vec![&twig]
            } else {
                shoots.iter().collect()
            };
            for stick in on {
                let n = many(h.leaves, 3);
                for k in 0..n {
                    if d.one() > of.leaves {
                        continue;
                    }
                    let t = 0.12 + 0.88 * (k as f64 + d.one()) / n as f64;
                    let (p, along, _) = stick.at(t);
                    let c = tint(&mut d, p);
                    let held = Hold {
                        leaf: 1.0,
                        own: d.one() as f32,
                        ..hold(far + t * long)
                    };
                    match h.leaf {
                        Leaf::Broad(l, w) => {
                            let spin = k as f64 * 2.399_963 + d.one();
                            let lean = if falls { 28.0 } else { d.about(55.0, 0.4) };
                            let dir = aside(along, lean, spin);
                            let dir = (dir - DVec3::Y * 0.25).normalize_or(dir);
                            let up = (DVec3::Y + d.way() * 0.7).normalize_or(DVec3::Y);
                            let s = d.about(big, 0.25);
                            out.broad(p, dir, up, (l * s, w * s), c, held);
                        }
                        Leaf::Needle(l, w) => {
                            let dir = aside(along, d.about(48.0, 0.3), k as f64 * 2.399_963);
                            let side = dir.cross(d.way()).normalize_or(along);
                            // Shorter towards the top, which so ends in a point.
                            let l = l * (1.0 - young * up.powi(3));
                            let (l, w) = (d.about(l * scale, 0.25), w * big);
                            let still = Hold { leaf: 0.0, ..held };
                            let a = out.push(p - side * (w * 0.5), c * 0.7, still);
                            let b = out.push(p + side * (w * 0.5), c * 0.7, still);
                            let e = out.push(p + dir * l, c * 1.25, Hold { leaf: 0.4, ..held });
                            out.face(vec![a, b, e], "leaf");
                        }
                    }
                }
            }
        }
        out
    });
    for l in limbs {
        all.join(l);
    }
    if kind == Kind::Spruce {
        // The lowest boughs lie on the ground.
        let points = &mut all.mesh.positions;
        points.iter_mut().for_each(|p| p[1] = p[1].max(0.0));
    }
    Grown {
        mesh: all.mesh,
        holds: all.holds,
        height: size,
    }
}

impl Grown {
    /// Keeps only the faces that carry (`true`) or do not carry the tag `leaf`.
    pub fn keep(&mut self, leaves: bool) {
        self.mesh
            .faces
            .retain(|f| (f.tag.as_deref() == Some("leaf")) == leaves);
        let mut to = vec![u32::MAX; self.mesh.positions.len()];
        let (mut positions, mut colors, mut holds) = (Vec::new(), Vec::new(), Vec::new());
        for i in self.mesh.faces.iter_mut().flat_map(|f| &mut f.indices) {
            let old = *i as usize;
            if to[old] == u32::MAX {
                to[old] = positions.len() as u32;
                positions.push(self.mesh.positions[old]);
                colors.push(self.mesh.colors[old]);
                holds.push(self.holds[old]);
            }
            *i = to[old];
        }
        self.mesh.positions = positions;
        self.mesh.colors = colors;
        self.holds = holds;
    }

    /// Where every corner is in a wind (m/s) at a time in seconds.
    pub fn blown(&self, wind: DVec3, time: f64) -> Vec<[f64; 3]> {
        let speed = wind.length();
        let way = wind.normalize_or_zero();
        let across = way.cross(DVec3::Y);
        // Up to a storm of 25 m/s it bends more and more.
        let force = (speed / 12.0).min(2.0);
        let h = self.height;
        let slow = 1.5 / h.max(1.0).sqrt();
        let gust = |phase: f64| {
            let t = time * (0.35 + speed * 0.05) + phase;
            0.75 + 0.6 * noise(DVec3::new(t, phase * 3.0, 0.5), 23, None)
        };
        let whole = gust(0.0);
        let sway = (time * TAU * slow * 0.5).sin() * 0.25;
        par::map(self.mesh.positions.len(), |i| {
            let p = DVec3::from_array(self.mesh.positions[i]);
            let hold = &self.holds[i];
            let up = (p.y / h).clamp(0.0, 1.5);
            let mut q = p + way * (h * 0.045 * force * up.powf(1.8) * (whole + sway));
            if hold.limb != u32::MAX {
                let own = random([i64::from(hold.limb), 3, 0], 29);
                let a = f64::from(hold.along);
                let reach = a * (a / (h * 0.3)).min(1.5);
                let beat = time * TAU * slow * (1.2 + own) + own * 40.0;
                q += way * (reach * 0.16 * force * gust(own * 9.0));
                q +=
                    (DVec3::Y * beat.sin() + across * (beat * 0.8).cos()) * (reach * 0.045 * force);
                if hold.leaf > 0.0 {
                    let own = f64::from(hold.own);
                    let beat = time * TAU * (1.6 + 1.8 * own) + own * 60.0;
                    let far = f64::from(hold.leaf) * 0.004 * h.min(12.0) * force.sqrt();
                    q += (DVec3::Y * beat.sin() + across * (beat * 1.3).cos()) * far;
                }
            }
            q.to_array()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Kind; 8] = [
        Kind::Oak,
        Kind::Birch,
        Kind::Pine,
        Kind::Spruce,
        Kind::Cypress,
        Kind::Willow,
        Kind::Palm,
        Kind::Bush,
    ];

    fn plain(kind: Kind) -> Tree {
        Tree {
            kind,
            height: usual_height(kind),
            seed: 1,
            leaves: 1.0,
            detail: 1.0,
            leaf_color: None,
            bark_color: None,
        }
    }

    #[test]
    fn every_kind_is_as_high_as_asked_and_stands_on_the_ground() {
        for kind in ALL {
            for (height, seed) in [(usual_height(kind), 1), (3.0, 2), (20.0, 3)] {
                let t = grow(&Tree {
                    height,
                    seed,
                    ..plain(kind)
                });
                let b = t.mesh.local_bounds();
                assert!(
                    b.max.y > height * 0.75 && b.max.y < height * 1.25,
                    "{kind:?} {height}: {}",
                    b.max.y
                );
                assert!(b.min.y > -0.05 * height, "{kind:?} {}", b.min.y);
                let n = t.mesh.positions.len();
                assert!((3_000..250_000).contains(&n), "{kind:?} {n}");
                assert_eq!(n, t.mesh.colors.len());
                assert!(t.mesh.positions.iter().flatten().all(|v| v.is_finite()));
                let used = t.mesh.faces.iter().flat_map(|f| &f.indices);
                assert!(used.max().is_some_and(|i| (*i as usize) < n));
            }
        }
    }

    #[test]
    fn evergreens_far_away_are_a_few_hundred_triangles() {
        for kind in [Kind::Pine, Kind::Spruce, Kind::Cypress] {
            let far = grow(&Tree {
                detail: 0.05,
                ..plain(kind)
            });
            let near = grow(&plain(kind)).mesh.local_bounds();
            let b = far.mesh.local_bounds();
            let n = far.mesh.triangle_count();
            assert!((150..900).contains(&n), "{kind:?} {n}");
            assert!((b.max.y / near.max.y - 1.0).abs() < 0.1);
            let wide = (b.max.x - b.min.x) / (near.max.x - near.min.x);
            assert!((0.6..1.25).contains(&wide), "{kind:?} {wide}");
        }
    }

    #[test]
    fn seeds_differ_and_repeat_and_bare_trees_have_no_leaves() {
        let t = plain(Kind::Oak);
        assert_eq!(grow(&t).mesh, grow(&t).mesh);
        assert_ne!(
            grow(&t).mesh,
            grow(&Tree {
                seed: 2,
                ..t.clone()
            })
            .mesh
        );
        let leaves = |t: &Tree| {
            let m = grow(t).mesh;
            m.faces
                .iter()
                .filter(|f| f.tag.as_deref() == Some("leaf"))
                .count()
        };
        let full = leaves(&t);
        let half = leaves(&Tree {
            leaves: 0.5,
            ..t.clone()
        });
        assert!(
            half * 10 > full * 4 && half * 10 < full * 6,
            "{half} {full}"
        );
        assert_eq!(leaves(&Tree { leaves: 0.0, ..t }), 0);
    }

    #[test]
    fn wind_bends_the_top_and_leaves_the_foot() {
        let t = grow(&plain(Kind::Birch));
        let q = t.blown(DVec3::new(8.0, 0.0, 0.0), 1.0);
        let mut top = (0.0, 0.0);
        for (p, q) in t.mesh.positions.iter().zip(&q) {
            let far = DVec3::from_array(*p).distance(DVec3::from_array(*q));
            if p[1] < 0.2 {
                assert!(far < 0.01, "{far}");
            }
            if p[1] > top.0 {
                top = (p[1], q[0] - p[0]);
            }
        }
        assert!(top.1 > 0.1 && top.1 < 2.5, "{top:?}");
    }

    #[test]
    fn wood_and_leaves_apart_are_the_whole() {
        let whole = grow(&plain(Kind::Bush));
        let part = |leaves| {
            let mut t = grow(&plain(Kind::Bush));
            t.keep(leaves);
            t.mesh.positions.len()
        };
        assert_eq!(part(true) + part(false), whole.mesh.positions.len());
    }
}
