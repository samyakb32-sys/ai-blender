//! A part of a city: a grid of streets with pavements, markings and crossings, blocks filled with
//! buildings, parks, and where trees, lamps, benches and parked cars stand.
//!
//! Everything is about the middle of the city, on y = 0, the height of the roads.

use engine3d_geometry::noise::Pattern;
use engine3d_geometry::{noise, Mesh};
use glam::{DMat4, DVec2, DVec3};

use super::buildings::{bricks, plaster};
use super::kit::{at, block, plate, put, rect, shade, turned, Kit, Paint, Picture};
use super::{make, Kind, Look};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Towers in the middle, flats and offices around.
    Downtown,
    /// Shops and flats of a few storeys, close together.
    Town,
    /// Houses with gardens.
    Suburb,
}

/// What was asked for.
#[derive(Debug, Clone)]
pub struct Ask {
    /// How many blocks across (x) and deep (z).
    pub blocks: [usize; 2],
    /// Width and depth of the ground for buildings in each block.
    pub block: Option<[f64; 2]>,
    pub style: Style,
    /// Storeys of the tallest building.
    pub floors: Option<u32>,
    /// Blocks that are parks.
    pub parks: usize,
    /// Drives on the left.
    pub left: bool,
    pub lit: bool,
    pub seed: u64,
}

/// Half a road between its kerbs: a lane and a strip to park on.
pub const HALF: f64 = 5.5;
/// From the middle of the road to the middle of a lane.
pub const LANE: f64 = 1.65;
pub const PAVEMENT: f64 = 4.0;
/// How high the pavements lie.
pub const KERB: f64 = 0.14;
/// Where cars wait, from the middle of a crossroads.
pub const STOP: f64 = 11.0;
const CORNER: f64 = 3.0;
/// No parking closer to the middle of a crossroads.
const FREE: f64 = 15.0;
const LAWN: f64 = 26.0;

/// Where the middles of the streets run.
#[derive(Debug, Clone)]
pub struct Streets {
    /// Those along z, by their x.
    pub xs: Vec<f64>,
    /// Those along x, by their z.
    pub zs: Vec<f64>,
    pub left: bool,
}

/// One of `kind`, standing at a place and facing a way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub kind: usize,
    pub at: [f64; 3],
    pub deg: f64,
    pub scale: f64,
}

#[derive(Debug)]
pub struct City {
    pub streets: Streets,
    pub ground: Kit,
    /// The buildings there are, each made once.
    pub designs: Vec<Kit>,
    pub buildings: Vec<Spot>,
    /// `kind` counts through `TREES`.
    pub trees: Vec<Spot>,
    pub lamps: Vec<Spot>,
    pub benches: Vec<Spot>,
    /// Parked cars; `kind` is any number.
    pub parked: Vec<Spot>,
    /// Middle and half size of each park.
    pub parks: Vec<[f64; 4]>,
    /// Width and depth with the pavement all around.
    pub size: [f64; 2],
    pub tallest: f64,
}

/// Kinds of trees: street tree, park tree, garden tree, bush.
pub const TREES: usize = 4;

/// Random numbers, the same for the same seed.
pub(crate) struct Dice {
    seed: u64,
    n: i64,
}

impl Dice {
    pub(crate) fn new(seed: u64, what: i64) -> Dice {
        Dice {
            seed,
            n: what << 32,
        }
    }

    /// 0 to 1.
    pub(crate) fn roll(&mut self) -> f64 {
        self.n += 1;
        noise::random([self.n & 0xffff_ffff, self.n >> 32, 7], self.seed)
    }

    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.roll()
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        ((self.roll() * n as f64) as usize).min(n.max(1) - 1)
    }
}

/// A rectangle with round corners, counter-clockwise.
fn round_rect(x0: f64, y0: f64, x1: f64, y1: f64, r: f64) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    let corners = [
        (x1, y1, 0.0),
        (x0, y1, 90.0),
        (x0, y0, 180.0),
        (x1, y0, 270.0),
    ];
    for (x, y, from) in corners {
        let (cx, cy) = (
            if x == x1 { x - r } else { x + r },
            if y == y1 { y - r } else { y + r },
        );
        for i in 0..=8 {
            let a = (from + 90.0 * f64::from(i) / 8.0_f64).to_radians();
            out.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    }
    out
}

fn disc(r: f64, n: usize) -> Vec<[f64; 2]> {
    (0..n)
        .map(|i| {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            [r * a.cos(), r * a.sin()]
        })
        .collect()
}

/// A slab seen from above, its outline as `[x, -z]`, from one height up to another.
fn slab(k: &mut Kit, paint: usize, outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>], y: [f64; 2]) {
    let deep = y[1] - y[0];
    let lie = put([0.0, (y[0] + y[1]) / 2.0, 0.0], [-90.0, 0.0, 0.0]);
    k.add(0, paint, plate(outer, holes, deep, 0.0), lie);
}

/// A flat patch `[w, d]`, thin enough to be paint.
fn patch(k: &mut Kit, paint: usize, [x, z]: [f64; 2], [w, d]: [f64; 2], y: f64) {
    k.add(0, paint, block([w, 0.02, d], 0.0), at(x, y - 0.01, z));
}

pub(crate) fn speckled(name: &'static str, c: [f64; 3], by: f64, metres: f64, bump: f64) -> Paint {
    Paint {
        picture: Some(Picture {
            kind: Pattern::Noise,
            colors: vec![shade(c, 1.0 - by), shade(c, 1.0 + by)],
            repeat: 6,
            metres: [metres; 2],
            bump,
            grain: false,
        }),
        ..Paint::new(name, c, 0.92)
    }
}

/// An office tower with piers and bands in front of its glass, narrower towards the top.
struct Tower {
    size: [f64; 2],
    floors: usize,
    /// How many storeys each part has, as shares, and how wide it is.
    tiers: &'static [(f64, f64)],
    /// Width and reach of the piers, height and reach of the bands.
    pier: [f64; 2],
    band: [f64; 2],
    bay: f64,
    wall: Paint,
    glass: [f64; 3],
    tank: bool,
}

const STOREY: f64 = 3.5;
const LOBBY: f64 = 5.0;

fn tower(t: &Tower, lit: bool, seed: u64) -> Kit {
    let mut kit = Kit::new(seed);
    let k = &mut kit;
    let wall = k.paint(t.wall.clone());
    let glass = k.paint(Paint {
        metallic: 0.35,
        coat: 1.0,
        ..Paint::new("glass", t.glass, 0.07)
    });
    let window = k.paint(Paint {
        emissive: [0.85, 0.54, 0.24],
        ..Paint::new("window", [0.7, 0.6, 0.45], 0.3)
    });
    let trim = k.paint(Paint::new("trim", shade(t.wall.color, 0.55), 0.7));
    let roof = k.paint(speckled("roof", [0.21, 0.205, 0.19], 0.2, 6.0, 0.0));
    let shares: f64 = t.tiers.iter().map(|x| x.0).sum();
    let mut left = t.floors;
    let mut y0 = 0.0;
    for (i, (share, wide)) in t.tiers.iter().enumerate() {
        let n = match i + 1 == t.tiers.len() {
            true => left,
            false => ((t.floors as f64 * share / shares).round() as usize).min(left),
        };
        left -= n;
        if n == 0 {
            continue;
        }
        let [w, d] = t.size.map(|s| s * wide);
        let base = if i == 0 { LOBBY - STOREY } else { 0.0 };
        let high = n as f64 * STOREY + base;
        let inset = 0.35;
        let core = [w - 2.0 * inset, high - 0.2, d - 2.0 * inset];
        k.add(
            0,
            glass,
            block(core, 0.0),
            at(0.0, y0 + high / 2.0 - 0.1, 0.0),
        );
        for side in 0..4usize {
            let (long, off) = if side % 2 == 0 { (w, d) } else { (d, w) };
            let place = put([0.0; 3], [0.0, 90.0 * side as f64, 0.0]) * at(0.0, y0, off / 2.0);
            let bays = (long / t.bay).round().max(1.0) as usize;
            let bay = long / bays as f64;
            for b in 0..=bays {
                let edge = b == 0 || b == bays;
                let [pw, out] = [t.pier[0] * if edge { 1.3 } else { 1.0 }, t.pier[1]];
                let x = (bay * b as f64 - long / 2.0).clamp((pw - long) / 2.0, (long - pw) / 2.0);
                let deep = inset + out;
                let m = block([pw, high, deep], 0.0);
                k.add(0, wall, m, place * at(x, high / 2.0, out - deep / 2.0));
            }
            for f in 0..n {
                let y = base + f as f64 * STOREY;
                let [bh, out] = t.band;
                let deep = inset + out;
                if i > 0 || f > 0 {
                    let m = block([long, bh, deep], 0.0);
                    k.add(0, wall, m, place * at(0.0, y, out - deep / 2.0));
                }
                let all = k.chance(f as i64 * 9 + side as i64, 60 + i as i64) < 0.1;
                if lit && i == 0 && f == 0 {
                    // The lobby, seen from the street.
                    let m = block([long - 1.0, LOBBY - 1.0, 0.02], 0.0);
                    k.add(0, window, m, place * at(0.0, 2.4, -inset + 0.012));
                }
                for b in 0..bays {
                    let room =
                        k.chance((b / 2) as i64 + 100 * f as i64, 71 + (4 * i + side) as i64);
                    if lit && (all || room < 0.3) && (i > 0 || f > 0) {
                        let x = bay * (b as f64 + 0.5) - long / 2.0;
                        let m = block([bay - t.pier[0], STOREY - bh, 0.02], 0.0);
                        let place = place * at(x, y + STOREY / 2.0, -inset + 0.012);
                        k.add(0, window, m, place);
                    }
                }
            }
            if i == 0 {
                // A band above the lobby, its doors, and a canopy at the front.
                let out = 0.05 + t.pier[1].max(t.band[1]);
                let m = block([long + 2.0 * out, 0.7, inset + out], 0.0);
                let middle = (out - inset) / 2.0;
                k.add(0, trim, m, place * at(0.0, LOBBY - 0.2, middle));
                let m = block([2.8, 3.0, 0.1], 0.0);
                k.add(0, trim, m, place * at(0.0, 1.5, -inset + 0.05));
                if side == 0 {
                    let m = block([5.0, 0.25, 2.2], 0.02);
                    k.add(0, trim, m, place * at(0.0, 3.4, 1.0));
                }
            }
        }
        // The roof of this part, with a low wall round it.
        let top = y0 + high;
        k.add(
            0,
            roof,
            block([w - 0.02, 0.3, d - 0.02], 0.0),
            at(0.0, top - 0.1, 0.0),
        );
        let ring = plate(
            &rect(
                -w / 2.0 - 0.15,
                -d / 2.0 - 0.15,
                w / 2.0 + 0.15,
                d / 2.0 + 0.15,
            ),
            &[rect(
                0.35 - w / 2.0,
                0.35 - d / 2.0,
                w / 2.0 - 0.35,
                d / 2.0 - 0.35,
            )],
            1.1,
            0.0,
        );
        k.add(
            0,
            wall,
            ring,
            put([0.0, top + 0.45, 0.0], [-90.0, 0.0, 0.0]),
        );
        y0 = top;
        if left == 0 {
            let m = block([w * 0.4, 3.0, d * 0.35], 0.0);
            k.add(0, trim, m, at(-w * 0.14, top + 1.5, d * 0.08));
            if t.tank {
                let (x, z) = (w * 0.24, -d * 0.2);
                let r = 1.5f64.min(w * 0.14);
                for (a, b) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                    let leg = block([0.14, 2.6, 0.14], 0.0);
                    k.add(
                        0,
                        trim,
                        leg,
                        at(x + a * r * 0.6, top + 1.3, z + b * r * 0.6),
                    );
                }
                let barrel = [[0.0, 2.5], [r, 2.5], [r, 5.6], [r * 1.06, 5.6], [0.0, 6.9]];
                k.add(0, trim, turned(&barrel, 20), at(x, top, z));
            }
            break;
        }
    }
    kit
}

/// A design with its width and depth, and how high it wants to be, 0 to 1.
struct Design {
    kit: Kit,
    /// From the middle of its foot: left, right, back, front.
    lot: [f64; 4],
    high: f64,
    tall: f64,
}

fn designs(a: &Ask) -> Vec<Design> {
    let limestone = [0.55, 0.49, 0.39];
    let sand = [0.50, 0.36, 0.23];
    let red = [0.36, 0.15, 0.095];
    let most = a.floors.unwrap_or(match a.style {
        Style::Downtown => 38,
        Style::Town => 6,
        Style::Suburb => 2,
    });
    let part =
        |share: f64, least: u32| ((f64::from(most) * share).round() as u32).max(least.min(most));
    let look = |kind: Kind, size, color, second, floors, n: u64| {
        make(&Look {
            kind,
            size,
            color: Some(color),
            second,
            floors: Some(floors),
            lit: a.lit,
            ceiling: false,
            front: false,
            seed: a.seed ^ (n * 7919 + 13),
        })
        .0
    };
    let mut out: Vec<(Kit, f64)> = Vec::new();
    let flats = |w: f64, floors: u32| Some([w, 3.0 * f64::from(floors) + 1.3, 13.0]);
    match a.style {
        Style::Downtown => {
            let glass = |w: f64, share: f64, tint: [f64; 3], n| {
                let f = part(share, 4);
                let size = Some([w, 3.7 * f64::from(f) + 3.0, w]);
                (look(Kind::Office, size, tint, None, f, n), share)
            };
            out.push(glass(26.0, 1.0, [0.035, 0.075, 0.095], 1));
            out.push(glass(22.0, 0.66, [0.03, 0.055, 0.045], 2));
            out.push(glass(24.0, 0.36, [0.10, 0.085, 0.06], 3));
            out.push(glass(20.0, 0.52, [0.10, 0.125, 0.14], 4));
            let mut stone = |size, share: f64, tiers, wall: Paint, pier, band, bay, tank| {
                let t = Tower {
                    size,
                    floors: part(share, 4) as usize,
                    tiers,
                    pier,
                    band,
                    bay,
                    wall,
                    glass: [0.03, 0.04, 0.05],
                    tank,
                };
                out.push((tower(&t, a.lit, a.seed ^ (out.len() as u64 * 101)), share));
            };
            const STEPS: &[(f64, f64)] = &[(0.42, 1.0), (0.26, 0.8), (0.2, 0.62), (0.12, 0.42)];
            const TWO: &[(f64, f64)] = &[(0.25, 1.0), (0.75, 0.72)];
            const ONE: &[(f64, f64)] = &[(1.0, 1.0)];
            let of = |c| plaster("wall", c);
            let brick = |c| bricks("wall", c);
            let white = [0.62, 0.61, 0.58];
            let (piers, lines) = ([0.9, 0.25], [1.0, 0.0]);
            stone(
                [27.0, 25.0],
                0.88,
                STEPS,
                of(limestone),
                piers,
                lines,
                2.7,
                false,
            );
            stone(
                [24.0, 24.0],
                0.56,
                STEPS,
                of([0.30, 0.20, 0.14]),
                piers,
                [1.1, 0.0],
                2.6,
                true,
            );
            stone(
                [26.0, 22.0],
                0.74,
                TWO,
                of(white),
                [0.35, 0.0],
                [1.3, 0.3],
                3.2,
                false,
            );
            stone(
                [30.0, 20.0],
                0.24,
                ONE,
                of(white),
                [0.3, 0.0],
                [1.4, 0.35],
                3.4,
                false,
            );
            stone(
                [20.0, 22.0],
                0.3,
                ONE,
                brick(red),
                [1.2, 0.0],
                [1.2, -0.08],
                2.8,
                true,
            );
            stone(
                [23.0, 20.0],
                0.4,
                TWO,
                of([0.42, 0.40, 0.37]),
                [0.6, 0.3],
                [0.8, 0.0],
                2.2,
                false,
            );
            stone(
                [25.0, 21.0],
                0.2,
                ONE,
                brick([0.42, 0.30, 0.19]),
                [1.4, 0.0],
                [1.3, -0.08],
                3.0,
                true,
            );
            stone(
                [22.0, 22.0],
                0.46,
                ONE,
                of([0.20, 0.21, 0.23]),
                [0.25, 0.35],
                [0.9, 0.0],
                1.6,
                false,
            );
            let f = part(0.18, 4);
            out.push((
                look(Kind::Apartments, flats(20.0, f), sand, None, f, 5),
                0.18,
            ));
            let f = part(0.14, 3).min(6);
            out.push((look(Kind::Shop, None, limestone, None, f.min(4), 6), 0.1));
        }
        Style::Town => {
            for (i, (w, share, c)) in [
                (20.0, 1.0, red),
                (17.0, 0.8, sand),
                (23.0, 0.65, [0.55, 0.50, 0.42]),
                (15.0, 0.85, [0.22, 0.12, 0.09]),
            ]
            .into_iter()
            .enumerate()
            {
                let f = part(share, 3);
                let kit = look(Kind::Apartments, flats(w, f), c, None, f, i as u64);
                out.push((kit, share));
            }
            let fronts = [
                (sand, [0.05, 0.16, 0.10], 3),
                (red, [0.10, 0.12, 0.20], 2),
                (limestone, [0.28, 0.05, 0.04], 3),
                ([0.24, 0.13, 0.10], [0.35, 0.22, 0.06], 2),
                ([0.60, 0.55, 0.48], [0.06, 0.14, 0.20], 4),
            ];
            for (i, (c, second, f)) in fronts.into_iter().enumerate() {
                let f = f.min(most);
                let kit = look(Kind::Shop, None, c, Some(second), f, 10 + i as u64);
                out.push((kit, 0.3));
            }
        }
        Style::Suburb => {
            let homes = [
                ([0.70, 0.60, 0.43], [0.24, 0.075, 0.045], 2, 9.5),
                ([0.72, 0.70, 0.66], [0.07, 0.075, 0.085], 2, 11.0),
                ([0.36, 0.44, 0.48], [0.10, 0.09, 0.085], 1, 12.0),
                ([0.62, 0.42, 0.28], [0.16, 0.085, 0.05], 2, 10.0),
                ([0.46, 0.52, 0.38], [0.12, 0.10, 0.09], 1, 11.0),
            ];
            for (i, (c, roof, f, w)) in homes.into_iter().enumerate() {
                let f = f.min(most);
                let size = Some([w, 0.35 + 2.75 * f64::from(f) + 3.3, 8.5]);
                out.push((look(Kind::House, size, c, Some(roof), f, i as u64), 0.5));
            }
        }
    }
    let measure = |(kit, high): (Kit, f64)| {
        let (mut lo, mut hi) = (DVec3::MAX, DVec3::MIN);
        for ((g, _), m) in &kit.solids {
            for p in &m.positions {
                let p = kit.groups[*g].turn * DVec3::from_array(*p) + kit.groups[*g].at;
                (lo, hi) = (lo.min(p), hi.max(p));
            }
        }
        Design {
            kit,
            lot: [-lo.x, hi.x, -lo.z, hi.z],
            high,
            tall: hi.y,
        }
    };
    out.into_iter().map(measure).collect()
}

/// Everything about one block: its middle and half the ground for buildings.
struct Plot {
    c: DVec2,
    h: DVec2,
    /// 0 in the middle of the city, 1 at its corners.
    far: f64,
}

pub fn city(a: &Ask) -> City {
    let [bw, bd] = a.block.unwrap_or(match a.style {
        Style::Downtown => [88.0, 62.0],
        Style::Town => [76.0, 46.0],
        Style::Suburb => [92.0, 58.0],
    });
    let own = HALF + PAVEMENT;
    let line = |n: usize, s: f64| -> Vec<f64> {
        let step = s + 2.0 * own;
        let from = -(n as f64) / 2.0 * step;
        (0..=n).map(|i| from + i as f64 * step).collect()
    };
    let streets = Streets {
        xs: line(a.blocks[0], bw),
        zs: line(a.blocks[1], bd),
        left: a.left,
    };
    let half = DVec2::new(*streets.xs.last().unwrap(), *streets.zs.last().unwrap());
    let mut plots = Vec::new();
    for j in 0..a.blocks[1] {
        for i in 0..a.blocks[0] {
            let c = DVec2::new(
                (streets.xs[i] + streets.xs[i + 1]) / 2.0,
                (streets.zs[j] + streets.zs[j + 1]) / 2.0,
            );
            let far = (c / half.max(DVec2::splat(1.0))).length() / 2f64.sqrt() * 1.4;
            let h = DVec2::new(bw, bd) / 2.0;
            let far = far.min(1.0);
            plots.push(Plot { c, h, far });
        }
    }

    let mut out = City {
        streets,
        ground: Kit::new(a.seed),
        designs: Vec::new(),
        buildings: Vec::new(),
        trees: Vec::new(),
        lamps: Vec::new(),
        benches: Vec::new(),
        parked: Vec::new(),
        parks: Vec::new(),
        size: [2.0 * (half.x + own), 2.0 * (half.y + own)],
        tallest: 0.0,
    };
    // The first park is in the middle, the others anywhere.
    let mut order: Vec<usize> = (0..plots.len()).collect();
    let mut dice = Dice::new(a.seed, 1);
    let rank: Vec<f64> = plots.iter().map(|_| dice.roll()).collect();
    let middle = |i: &usize| (plots[*i].far * 1e6).round() as i64;
    order.sort_by(|x, y| rank[*x].total_cmp(&rank[*y]));
    if let Some(first) = (0..plots.len()).min_by_key(middle) {
        order.retain(|i| *i != first);
        order.insert(0, first);
    }
    let green: Vec<usize> = order.into_iter().take(a.parks).collect();

    let all = designs(a);
    let mut dice = Dice::new(a.seed, 2);
    let paints = roads(&mut out, half);
    // How often each design stands already: the rarer the better.
    let mut count = vec![0u32; all.len()];
    for (i, p) in plots.iter().enumerate() {
        if green.contains(&i) {
            park(&mut out, &paints, p, &mut dice);
        } else {
            fill(&mut out, &paints, p, &all, a.style, &mut dice, &mut count);
        }
    }
    out.tallest = (out.buildings.iter())
        .map(|b| all[b.kind].tall)
        .fold(0.0, f64::max);
    out.designs = all.into_iter().map(|d| d.kit).collect();
    street_things(&mut out, a, &mut dice);
    out
}

/// The paints of the ground that the blocks use too.
struct Grounds {
    paving: usize,
    kerb: usize,
    grass: usize,
    path: usize,
    yard: usize,
}

/// Both ways along a street, for each piece between two crossroads: its ends, where it lies
/// across, and whether it runs along x.
fn pieces(s: &Streets) -> Vec<([f64; 2], f64, bool)> {
    let mut out = Vec::new();
    for z in &s.zs {
        out.extend(s.xs.windows(2).map(|w| ([w[0], w[1]], *z, true)));
    }
    for x in &s.xs {
        out.extend(s.zs.windows(2).map(|w| ([w[0], w[1]], *x, false)));
    }
    out
}

fn roads(out: &mut City, half: DVec2) -> Grounds {
    let s = out.streets.clone();
    let k = &mut out.ground;
    let asphalt = k.paint(speckled("asphalt", [0.078, 0.078, 0.080], 0.22, 9.0, 0.25));
    let paving = k.paint(Paint {
        picture: Some(Picture {
            kind: Pattern::Tiles,
            colors: vec![[0.36, 0.35, 0.33], [0.29, 0.285, 0.27], [0.16, 0.155, 0.15]],
            repeat: 5,
            metres: [3.0; 2],
            bump: 0.3,
            grain: false,
        }),
        ..Paint::new("paving", [0.33, 0.32, 0.30], 0.88)
    });
    let kerb = k.paint(Paint::new("kerb", [0.40, 0.39, 0.37], 0.85));
    let grass = k.paint(speckled("grass", [0.075, 0.135, 0.032], 0.35, 7.0, 0.8));
    let path = k.paint(speckled("path", [0.42, 0.36, 0.27], 0.12, 5.0, 0.3));
    let yard = k.paint(speckled("yard", [0.27, 0.265, 0.25], 0.14, 8.0, 0.2));
    let paint = k.paint(Paint::new("line", [0.62, 0.62, 0.60], 0.7));

    let edge = half + DVec2::splat(HALF);
    let rim = DVec2::splat(0.3);
    let own = HALF + PAVEMENT;
    let r = rect(-edge.x, -edge.y, edge.x, edge.y);
    slab(k, asphalt, &r, &[], [-0.3, 0.0]);
    // Pavements round the blocks and round the whole.
    for x in s.xs.windows(2) {
        for z in s.zs.windows(2) {
            let (x0, x1) = (x[0] + HALF, x[1] - HALF);
            let (y0, y1) = (-z[1] + HALF, -z[0] - HALF);
            let outer = round_rect(x0, y0, x1, y1, CORNER);
            let inner = round_rect(x0 + 0.3, y0 + 0.3, x1 - 0.3, y1 - 0.3, CORNER - 0.3);
            slab(k, kerb, &outer, std::slice::from_ref(&inner), [-0.05, KERB]);
            slab(k, paving, &inner, &[], [-0.05, KERB]);
        }
    }
    let a0 = round_rect(-edge.x, -edge.y, edge.x, edge.y, CORNER);
    let b = edge + rim;
    let a1 = round_rect(-b.x, -b.y, b.x, b.y, CORNER + 0.3);
    slab(k, kerb, &a1, std::slice::from_ref(&a0), [-0.3, KERB]);
    let c = half + DVec2::splat(own);
    let a2 = round_rect(-c.x, -c.y, c.x, c.y, CORNER + PAVEMENT);
    slab(k, paving, &a2, &[a1], [-0.3, KERB]);
    let d = c + DVec2::splat(LAWN);
    let a3 = round_rect(-d.x, -d.y, d.x, d.y, LAWN);
    slab(k, grass, &a3, &[a2], [-0.3, KERB - 0.03]);

    // Paint on the roads: the line in the middle, crossings, where to stop, bays to park in.
    let near = if s.left { -1.0 } else { 1.0 };
    let y = 0.012;
    for ([from, to], across, along_x) in pieces(&s) {
        let mark = |k: &mut Kit, u: f64, v: f64, long: f64, wide: f64| {
            let (c, size) = match along_x {
                true => ([u, across + v], [long, wide]),
                false => ([across - v, u], [wide, long]),
            };
            patch(k, paint, c, size, y);
        };
        let (f, t) = (from + STOP, to - STOP);
        let n = ((t - f) / 6.0).floor().max(1.0);
        for i in 0..n as usize {
            let u = f + (t - f) * (i as f64 + 0.5) / n;
            mark(k, u, 0.0, 3.0, 0.12);
        }
        for (end, way) in [(from, 1.0), (to, -1.0)] {
            // Who arrives here drives towards `-way` along the street.
            mark(
                k,
                end + way * (STOP - 0.35),
                -way * near * (HALF / 2.0),
                0.35,
                HALF - 0.3,
            );
            for i in 0..11 {
                let v = (i as f64 - 5.0) * 0.98;
                mark(k, end + way * 8.6, v, 2.8, 0.5);
            }
        }
        let bays = ((to - from - 2.0 * FREE) / 5.8).floor();
        if bays >= 1.0 {
            let first = (from + to) / 2.0 - bays * 5.8 / 2.0;
            for side in [-1.0, 1.0] {
                for i in 0..=bays as usize {
                    let u = first + 5.8 * i as f64;
                    mark(k, u, side * (HALF - 1.05), 0.1, 2.1);
                }
            }
        }
    }
    signals(k, &s);
    Grounds {
        paving,
        kerb,
        grass,
        path,
        yard,
    }
}

/// How many streets meet there.
pub(crate) fn arms(s: &Streets, i: usize, j: usize) -> usize {
    let inner = |n: usize, k: usize| if k == 0 || k + 1 == n { 1 } else { 2 };
    inner(s.xs.len(), i) + inner(s.zs.len(), j)
}

/// The paints of the lenses: for those who drive along x, then along z; red, yellow, green.
pub const LENSES: [[&str; 3]; 2] = [
    ["x_red", "x_yellow", "x_green"],
    ["z_red", "z_yellow", "z_green"],
];
pub const LENS_COLORS: [[f64; 3]; 3] = [[0.75, 0.02, 0.01], [0.80, 0.42, 0.01], [0.01, 0.50, 0.07]];

fn signals(k: &mut Kit, s: &Streets) {
    let crossings: Vec<(usize, usize)> = (0..s.xs.len())
        .flat_map(|i| (0..s.zs.len()).map(move |j| (i, j)))
        .filter(|(i, j)| arms(s, *i, *j) > 2)
        .collect();
    if crossings.is_empty() {
        return;
    }
    let case = k.paint(Paint::new("case", [0.025, 0.035, 0.03], 0.45));
    let pole = k.paint(Paint::metal("pole", [0.36, 0.37, 0.38], 0.5));
    let lens = LENSES.map(|names| {
        let mut i = 0;
        names.map(|n| {
            i += 1;
            k.paint(Paint {
                coat: 0.8,
                ..Paint::new(n, shade(LENS_COLORS[i - 1], 0.22), 0.3)
            })
        })
    });
    let near = if s.left { -1.0 } else { 1.0 };
    for (i, j) in crossings {
        let c = DVec3::new(s.xs[i], 0.0, s.zs[j]);
        for d in 0..4usize {
            let to = way(d);
            // Someone comes from there.
            let there = match d {
                0 => i > 0,
                1 => j > 0,
                2 => i + 1 < s.xs.len(),
                _ => j + 1 < s.zs.len(),
            };
            if !there {
                continue;
            }
            let right = DVec3::new(-to.y, 0.0, to.x) * near;
            let ahead = DVec3::new(to.x, 0.0, to.y);
            let foot = c - ahead * (STOP - 0.7) + right * (HALF + 0.55) + DVec3::Y * KERB;
            // It looks at who comes: its own +Z against their way.
            let turn = f64::atan2(-ahead.x, -ahead.z);
            let place = DMat4::from_translation(foot) * DMat4::from_rotation_y(turn);
            let tube = Mesh::cylinder(0.06, 3.6, 14);
            k.add(0, pole, tube, place * at(0.0, 1.8, -0.14));
            // One beside the road, one over it on an arm.
            let arm = block([3.6, 0.09, 0.09], 0.0);
            let tall = Mesh::cylinder(0.075, 5.6, 14);
            k.add(0, pole, tall, place * at(0.0, 2.8, -0.14));
            // Towards the middle of the road; its own +X is where their right is.
            let over = -near;
            k.add(0, pole, arm, place * at(over * 1.8, 5.5, -0.14));
            for (x, y) in [(0.0, 3.0), (over * 3.5, 5.35)] {
                k.add(
                    0,
                    case,
                    block([0.34, 0.98, 0.18], 0.03),
                    place * at(x, y, 0.0),
                );
                for (n, l) in lens[d % 2].iter().enumerate() {
                    let r = 0.115;
                    let dome = [[0.0, 0.0], [r, 0.0], [r * 0.8, r * 0.2], [0.0, r * 0.3]];
                    let ly = y + (1.0 - n as f64) * 0.3;
                    let face = place * put([x, ly, 0.09], [90.0, 0.0, 0.0]);
                    k.add(0, *l, turned(&dome, 16), face);
                    let hood = block([0.3, 0.015, 0.14], 0.0);
                    k.add(0, case, hood, place * at(x, ly + 0.135, 0.15));
                }
            }
        }
    }
}

/// The four ways to drive: +x, +z, -x, -z, as `[x, z]`.
pub(crate) fn way(d: usize) -> DVec2 {
    [DVec2::X, DVec2::Y, DVec2::NEG_X, DVec2::NEG_Y][d % 4]
}

fn spot(kind: usize, x: f64, y: f64, z: f64, deg: f64) -> Spot {
    Spot {
        kind,
        at: [x, y, z],
        deg,
        scale: 1.0,
    }
}

fn park(out: &mut City, g: &Grounds, p: &Plot, dice: &mut Dice) {
    let k = &mut out.ground;
    let (cx, cy) = (p.c.x, -p.c.y);
    let y = KERB + 0.03;
    let (hx, hy) = (p.h.x, p.h.y);
    let moved = |l: Vec<[f64; 2]>| -> Vec<[f64; 2]> {
        l.into_iter().map(|[x, y]| [x + cx, y + cy]).collect()
    };
    // Lawns in four quarters round a place in the middle, paths of 3.2 m between.
    let r = (hx.min(hy) * 0.36).min(11.0);
    let w = 1.6;
    for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0f64)] {
        let from = (w / r).asin();
        let mut l = vec![[hx - 1.0, w], [hx - 1.0, hy - 1.0], [w, hy - 1.0]];
        for i in 0..=10 {
            let a = std::f64::consts::FRAC_PI_2
                - from
                - (std::f64::consts::FRAC_PI_2 - 2.0 * from) * f64::from(i) / 10.0;
            l.push([r * a.cos(), r * a.sin()]);
        }
        let mut l: Vec<[f64; 2]> = l.into_iter().map(|[x, y]| [x * sx, y * sy]).collect();
        if sx * sy < 0.0 {
            l.reverse();
        }
        slab(k, g.grass, &moved(l), &[], [KERB - 0.05, y + 0.03]);
    }
    let whole = rect(-hx, -hy, hx, hy);
    slab(k, g.path, &moved(whole), &[], [KERB - 0.06, y]);
    // A fountain.
    let b = (r * 0.42).min(4.2);
    let basin = moved(disc(b, 48));
    slab(
        k,
        g.kerb,
        &basin,
        &[moved(disc(b - 0.35, 48))],
        [KERB, KERB + 0.55],
    );
    let water = match k.paints.iter().position(|p| p.name == "water") {
        Some(i) => i,
        None => k.paint(Paint {
            coat: 1.0,
            ..Paint::new("water", [0.025, 0.085, 0.10], 0.04)
        }),
    };
    slab(
        k,
        water,
        &moved(disc(b - 0.33, 48)),
        &[],
        [KERB, KERB + 0.42],
    );
    let cup = [
        [0.0, 0.0],
        [0.5, 0.0],
        [0.22, 0.4],
        [0.18, 1.2],
        [b * 0.36, 1.55],
        [b * 0.38, 1.65],
        [b * 0.32, 1.62],
        [0.12, 1.45],
        [0.09, 2.1],
        [0.0, 2.25],
    ];
    k.add(0, g.kerb, turned(&cup, 36), at(cx, KERB, p.c.y));

    let n = ((hx * hy) / 45.0) as usize;
    let mut taken: Vec<DVec2> = Vec::new();
    for _ in 0..n * 6 {
        let q = DVec2::new(
            dice.between(3.0 - hx, hx - 3.0),
            dice.between(3.0 - hy, hy - 3.0),
        );
        let clear = q.x.abs() > 4.0 && q.y.abs() > 4.0 && q.length() > r + 2.5;
        if !clear || taken.iter().any(|t| t.distance(q) < 6.0) || taken.len() >= n {
            continue;
        }
        taken.push(q);
        let kind = if dice.roll() < 0.2 {
            3
        } else {
            1 + dice.below(2)
        };
        out.trees.push(Spot {
            scale: dice.between(0.85, 1.2),
            ..spot(
                kind,
                p.c.x + q.x,
                KERB + 0.05,
                p.c.y + q.y,
                dice.between(0.0, 360.0),
            )
        });
    }
    for i in 0..8 {
        let a = (f64::from(i) * 45.0 + 22.5).to_radians();
        let q = DVec2::new(a.cos(), a.sin()) * (r - 1.0);
        let deg = f64::atan2(-q.x, -q.y).to_degrees();
        out.benches.push(spot(0, p.c.x + q.x, y, p.c.y + q.y, deg));
    }
    for i in 0..4 {
        let a = (f64::from(i) * 90.0 + 45.0).to_radians();
        let q = DVec2::new(a.cos(), a.sin()) * (r - 0.6);
        let deg = f64::atan2(-q.x, -q.y).to_degrees();
        out.lamps.push(spot(0, p.c.x + q.x, y, p.c.y + q.y, deg));
    }
    out.parks.push([p.c.x, p.c.y, hx, hy]);
}

/// Lines up buildings along the front and the back of a block.
fn fill(
    out: &mut City,
    g: &Grounds,
    p: &Plot,
    all: &[Design],
    style: Style,
    dice: &mut Dice,
    count: &mut [u32],
) {
    let whole = DVec2::from_array(out.size) / 2.0;
    let k = &mut out.ground;
    let floor = if style == Style::Suburb {
        g.grass
    } else {
        g.yard
    };
    let y = KERB + 0.025;
    let r = rect(p.c.x - p.h.x, -p.c.y - p.h.y, p.c.x + p.h.x, -p.c.y + p.h.y);
    slab(k, floor, &r, &[], [KERB - 0.05, y]);
    let (gap, setback) = match style {
        Style::Downtown => (2.5, 0.6),
        Style::Town => (0.12, 0.5),
        Style::Suburb => (8.0, 8.0),
    };
    let length = 2.0 * p.h.x;
    let mut before = usize::MAX;
    for front in [true, false] {
        // Which ones, until the row is full.
        let mut row: Vec<usize> = Vec::new();
        let mut used = 0.0;
        loop {
            let wide = |i: usize| all[i].lot[0] + all[i].lot[1];
            let fits = |i: &usize| {
                let d = &all[*i];
                let deep = d.lot[2] + d.lot[3] + setback;
                used + wide(*i) + if row.is_empty() { 0.0 } else { gap } <= length
                    && deep <= p.h.y + 2.0
            };
            // Tall ones in the middle of the city, now and then one further out, no two alike side
            // by side.
            let x = p.c.x - p.h.x + used + 12.0;
            let off = DVec2::new(x, p.c.y).abs() / whole;
            let far = (off.length() * 0.95).min(1.0);
            let stray = if dice.roll() < 0.12 { 0.35 } else { 0.0 };
            let want = (1.0 - far).powf(0.8) * dice.between(0.6, 1.25) + stray;
            let score = |i: &usize| (all[*i].high - want).abs() + 0.05 * f64::from(count[*i]);
            let mut can: Vec<usize> = (0..all.len()).filter(fits).collect();
            if can.len() > 1 {
                can.retain(|i| Some(i) != row.last() && *i != before);
            }
            if can.is_empty() {
                break;
            }
            can.sort_by(|a, b| score(a).total_cmp(&score(b)));
            let among = match style {
                Style::Downtown => can.len().min(3),
                _ => can.len(),
            };
            let pick = can[dice.below(among)];
            used += wide(pick) + if row.is_empty() { 0.0 } else { gap };
            row.push(pick);
            count[pick] += 1;
            before = pick;
        }
        if row.is_empty() {
            continue;
        }
        let spare = (length - used) / row.len() as f64;
        let mut x = -p.h.x + spare / 2.0;
        for i in row {
            let d = &all[i];
            let (l, r) = if front {
                (d.lot[0], d.lot[1])
            } else {
                (d.lot[1], d.lot[0])
            };
            let sign = if front { 1.0 } else { -1.0 };
            let set = setback
                + if style == Style::Suburb {
                    dice.between(-1.5, 1.5)
                } else {
                    0.0
                };
            let z = sign * (p.h.y - set - d.lot[3]);
            let at = [p.c.x + x + l, y, p.c.y + z];
            out.buildings
                .push(spot(i, at[0], y, at[2], if front { 0.0 } else { 180.0 }));
            if style == Style::Suburb {
                garden(out, g, p, at, sign, [l, r, set], dice);
            }
            x += l + r + gap + spare;
        }
    }
    if style != Style::Suburb {
        // The yard in the middle.
        for _ in 0..(p.h.x / 7.0) as usize {
            let q = DVec2::new(
                dice.between(4.0 - p.h.x, p.h.x - 4.0),
                dice.between(-1.5, 1.5),
            );
            let deep = 5.0;
            let blocked = out.buildings.iter().any(|b| {
                let d = &all[b.kind];
                let c = p.c + q - DVec2::new(b.at[0], b.at[2]);
                c.x.abs() < d.lot[0].max(d.lot[1]) + deep
                    && c.y.abs() < d.lot[2].max(d.lot[3]) + deep
            });
            if !blocked {
                let deg = dice.between(0.0, 360.0);
                out.trees.push(spot(1, p.c.x + q.x, y, p.c.y + q.y, deg));
            }
        }
    }
}

/// A way to the door, a drive with a car perhaps, and trees round a house.
fn garden(
    out: &mut City,
    g: &Grounds,
    p: &Plot,
    house: [f64; 3],
    sign: f64,
    [l, r, set]: [f64; 3],
    dice: &mut Dice,
) {
    let y = KERB + 0.045;
    let edge = p.c.y + sign * p.h.y;
    let k = &mut out.ground;
    let front = edge - sign * set;
    let mid = (edge + front) / 2.0;
    patch(k, g.paving, [house[0], mid], [1.3, set], y);
    let x = house[0] + r + 2.0;
    let long = set + 5.0;
    patch(k, g.yard, [x, edge - sign * long / 2.0], [2.9, long], y);
    if dice.roll() < 0.6 {
        let deg = if sign > 0.0 { 0.0 } else { 180.0 };
        let kind = dice.below(1000);
        out.parked
            .push(spot(kind, x, y, edge - sign * (long - 3.0), deg));
    }
    let mut tree = |kind: usize, x: f64, z: f64, dice: &mut Dice| {
        out.trees.push(Spot {
            scale: dice.between(0.75, 1.15),
            ..spot(kind, x, KERB + 0.02, z, dice.between(0.0, 360.0))
        });
    };
    if dice.roll() < 0.7 {
        let z = edge - sign * dice.between(2.5, 4.0);
        tree(2, house[0] - l * dice.between(0.5, 1.0), z, dice);
    }
    if dice.roll() < 0.75 {
        let z = edge - sign * (p.h.y - dice.between(3.0, 6.0));
        tree(1, house[0] + dice.between(-l, r), z, dice);
    }
    for side in [-1.0, 1.0] {
        for i in 0..3 {
            if dice.roll() < 0.6 {
                let x = house[0] + side * (1.9 + 1.1 * f64::from(i));
                tree(3, x, front + sign * 0.75, dice);
            }
        }
    }
}

/// Lamps, trees, benches and parked cars along the streets.
fn street_things(out: &mut City, a: &Ask, dice: &mut Dice) {
    let s = out.streets.clone();
    let near = if s.left { -1.0 } else { 1.0 };
    for ([from, to], across, along_x) in pieces(&s) {
        // A place `u` along the street and `v` to its +z (or -x) side, and which way it looks:
        // 0 along the street, 90 to its middle.
        let place = |u: f64, v: f64| match along_x {
            true => [u, across + v],
            false => [across - v, u],
        };
        let inward = |v: f64| {
            let to = match along_x {
                true => DVec2::new(0.0, -v.signum()),
                false => DVec2::new(v.signum(), 0.0),
            };
            f64::atan2(to.x, to.y).to_degrees()
        };
        for side in [-1.0, 1.0f64] {
            let v = side * (HALF + 0.75);
            let n = ((to - from - 2.0 * 13.0) / 9.5).floor().max(1.0);
            for i in 0..=n as usize {
                let u = from + 13.0 + (to - from - 26.0) * i as f64 / n;
                let [x, z] = place(u, v);
                // The other side is shifted by one, so that lamps do not face lamps.
                let lamp = (i + usize::from(side > 0.0)) % 3 == 0;
                if lamp {
                    out.lamps.push(spot(0, x, KERB, z, inward(v)));
                } else if a.style != Style::Downtown || i % 3 != 2 || dice.roll() < 0.6 {
                    out.trees.push(Spot {
                        scale: dice.between(0.85, 1.1),
                        ..spot(0, x, KERB, z, dice.between(0.0, 360.0))
                    });
                }
            }
            let bays = ((to - from - 2.0 * FREE) / 5.8).floor();
            let first = (from + to) / 2.0 - bays * 5.8 / 2.0;
            let share = if a.style == Style::Suburb { 0.12 } else { 0.62 };
            for i in 0..bays.max(0.0) as usize {
                if dice.roll() >= share {
                    continue;
                }
                let u = first + 5.8 * (i as f64 + 0.5) + dice.between(-0.25, 0.25);
                let v = side * (HALF - 1.12);
                let [x, z] = place(u, v);
                // Along the lane beside it.
                let forward = side * near;
                let to = match along_x {
                    true => DVec2::new(forward, 0.0),
                    false => DVec2::new(0.0, forward),
                };
                let deg = f64::atan2(to.x, to.y).to_degrees() + dice.between(-1.2, 1.2);
                out.parked.push(spot(dice.below(1000), x, 0.0, z, deg));
            }
        }
    }
}
