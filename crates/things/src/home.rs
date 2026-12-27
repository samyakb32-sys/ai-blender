//! Houses from floor plans, inside and out: walls painted room by room, floors, ceilings,
//! windows with real glass, doors that open, stairs, roofs. See `plan` for how plans are read.

use engine3d_geometry::{extrude, Face, Mesh};
use glam::{DMat3, DMat4, DQuat, DVec2, DVec3};

use crate::buildings::{boards, bricks, plaster, shingles};
use crate::household::clear;
use crate::kit::*;
use crate::plan::*;

/// Between a ceiling and the floor above it.
pub const SLAB: f64 = 0.25;
/// How far the foundation reaches below the floor.
pub const BASE: f64 = 0.15;
/// Free height that a stair needs above each step.
const HEAD: f64 = 2.0;

#[derive(Debug, Clone, Default)]
pub struct StairAsk {
    /// `[x, z]` from the foot to where it arrives; it turns at the points between.
    pub path: Vec<[f64; 2]>,
    pub storey: usize,
    pub wide: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct HomeAsk {
    pub rooms: Vec<RoomAsk>,
    /// None: by itself.
    pub doors: Option<Vec<DoorAsk>>,
    pub windows: Option<Vec<WindowAsk>>,
    pub stairs: Vec<StairAsk>,
    pub high: f64,
    pub wall: Option<[f64; 3]>,
    pub floor: Floor,
    pub floor_color: Option<[f64; 3]>,
    pub outside: Outside,
    pub outside_color: Option<[f64; 3]>,
    pub trim: Option<[f64; 3]>,
    pub door_color: Option<[f64; 3]>,
    pub roof: Roof,
    pub roof_deg: Option<f64>,
    pub roof_color: Option<[f64; 3]>,
    pub lamps: bool,
    pub seed: u64,
}

#[derive(Debug)]
pub struct Home {
    pub kit: Kit,
    pub plan: Plan,
    /// Name, place, lumens.
    pub lights: Vec<(String, [f64; 3], f64)>,
    pub says: Vec<String>,
}

fn up(p: DVec2, y: f64) -> DVec3 {
    DVec3::new(p.x, y, -p.y)
}

fn quad(m: &mut Mesh, q: [DVec3; 4]) {
    let base = m.positions.len() as u32;
    m.positions.extend(q.map(|p| p.to_array()));
    m.faces.push(Face {
        indices: (base..base + 4).collect(),
        uvs: Vec::new(),
        tag: None,
    });
}

/// Closed outlines filled at a height, facing up or down. One inside another is a hole; `cut`
/// is left out too, whether it lies inside or reaches over the edge.
fn flat(lines: &[Vec<DVec2>], cut: Option<[DVec2; 2]>, y: f64, above: bool) -> Mesh {
    let mut m = Mesh::default();
    let mut add = |p: &[DVec2]| {
        let base = m.positions.len() as u32;
        m.positions.extend(p.iter().map(|p| up(*p, y).to_array()));
        let mut indices: Vec<u32> = (base..base + p.len() as u32).collect();
        if !above {
            indices.reverse();
        }
        m.faces.push(Face {
            indices,
            uvs: Vec::new(),
            tag: None,
        });
    };
    if !lines.iter().all(|l| square(l)) {
        let mut all = lines.to_vec();
        all.extend(cut.map(|[a, b]| corners(a, b).to_vec()));
        if let Ok(s) = extrude::extrude(&extrude::regions(all), 1.0, None) {
            for f in s.faces.iter().filter(|f| f.tag.as_deref() == Some("front")) {
                let p: Vec<DVec2> = (f.indices.iter())
                    .map(|i| DVec3::from_array(s.positions[*i as usize]).truncate())
                    .collect();
                add(&p);
            }
        }
        return m;
    }
    let ends = cut.map_or(Vec::new(), |c| c.to_vec());
    let line = |of: fn(&DVec2) -> f64| {
        let mut v: Vec<f64> = lines.iter().flatten().chain(&ends).map(of).collect();
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        v
    };
    let (xs, ys) = (line(|p| p.x), line(|p| p.y));
    for x in xs.windows(2) {
        for y in ys.windows(2) {
            let p = DVec2::new((x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0);
            let hole = cut.is_some_and(|[a, b]| p.cmpgt(a).all() && p.cmplt(b).all());
            if !hole && lines.iter().filter(|l| inside(l, p)).count() % 2 == 1 {
                add(&corners(DVec2::new(x[0], y[0]), DVec2::new(x[1], y[1])));
            }
        }
    }
    m
}

fn corners(a: DVec2, b: DVec2) -> [DVec2; 4] {
    [a, DVec2::new(b.x, a.y), b, DVec2::new(a.x, b.y)]
}

/// Upright faces along outlines, looking to their right: outwards.
fn band(lines: &[Vec<DVec2>], y0: f64, y1: f64) -> Mesh {
    let mut m = Mesh::default();
    for (a, b) in lines.iter().flat_map(|l| edges(l)) {
        quad(&mut m, [up(a, y0), up(b, y0), up(b, y1), up(a, y1)]);
    }
    m
}

/// A wall's own axes: x along it with the room on the left, y up, z away from the room.
#[derive(Clone, Copy)]
struct Frame {
    from: DVec2,
    dir: DVec2,
    y: f64,
}

impl Frame {
    fn turn(&self) -> DQuat {
        let x = up(self.dir, 0.0);
        DQuat::from_mat3(&DMat3::from_cols(x, DVec3::Y, x.cross(DVec3::Y)))
    }
    fn place(&self) -> DMat4 {
        DMat4::from_rotation_translation(self.turn(), up(self.from, self.y))
    }
}

/// One face of a wall with holes `[x0, y0, x1, y1]`, at `z`, looking along `-z` or `+z`.
fn face(f: &Frame, z: f64, ends: [f64; 2], high: f64, holes: &[[f64; 4]], back: bool) -> Mesh {
    let mut m = Mesh::default();
    let cuts = |a: usize, lo: f64, hi: f64| {
        let mut v = vec![lo, hi];
        for h in holes {
            v.extend([h[a], h[a + 2]].iter().filter(|c| **c > lo && **c < hi));
        }
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        v
    };
    let place = f.place();
    for x in cuts(0, ends[0], ends[1]).windows(2) {
        for y in cuts(1, 0.0, high).windows(2) {
            let (p, q) = ((x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0);
            if holes
                .iter()
                .any(|h| p > h[0] && p < h[2] && q > h[1] && q < h[3])
            {
                continue;
            }
            let at = |x: f64, y: f64| place.transform_point3(DVec3::new(x, y, z));
            let mut c = [
                at(x[0], y[0]),
                at(x[1], y[0]),
                at(x[1], y[1]),
                at(x[0], y[1]),
            ];
            if back {
                c.reverse();
            }
            quad(&mut m, c);
        }
    }
    m
}

struct Paints {
    trim: usize,
    glass: usize,
    door: usize,
    brass: usize,
    outside: usize,
    stone: usize,
    cut: usize,
    white: usize,
    tread: usize,
    roof: usize,
    /// Flat roofs.
    lid: usize,
}

/// A wall indoors: smooth, with just enough to it that it does not look like paper.
fn painted(name: String, c: [f64; 3]) -> Paint {
    let mut p = plaster(name, c);
    if let Some(picture) = &mut p.picture {
        picture.colors = vec![shade(c, 0.985), shade(c, 1.01)];
        picture.metres = [1.6; 2];
        picture.bump = 0.12;
    }
    p
}

fn floor_paint(name: String, f: Floor, c: Option<[f64; 3]>) -> Paint {
    use engine3d_geometry::noise::Pattern as P;
    let tiled = |c: [f64; 3], kind: P, repeat: u32, metres: f64, rough: f64| Paint {
        picture: Some(Picture {
            kind,
            colors: vec![shade(c, 1.06), shade(c, 0.9), shade(c, 0.45)],
            repeat,
            metres: [metres; 2],
            bump: 0.5,
            grain: false,
        }),
        ..Paint::new("floor", c, rough)
    };
    let p = match f {
        Floor::Wood => Paint {
            // Satin varnish: windows show on it, but softly.
            roughness: 0.42,
            ..boards("floor", c.unwrap_or([0.36, 0.20, 0.09]), 0.9)
        },
        Floor::Tiles => tiled(c.unwrap_or([0.62, 0.61, 0.58]), P::Tiles, 4, 1.6, 0.25),
        Floor::Stone => tiled(c.unwrap_or([0.36, 0.34, 0.31]), P::Marble, 2, 2.4, 0.3),
        Floor::Concrete => plaster("floor", c.unwrap_or([0.33, 0.33, 0.32])),
        Floor::Carpet => Paint {
            picture: Some(Picture {
                kind: P::Noise,
                colors: {
                    let c = c.unwrap_or([0.30, 0.28, 0.27]);
                    vec![shade(c, 0.8), shade(c, 1.15)]
                },
                repeat: 24,
                metres: [1.0; 2],
                bump: 1.0,
                grain: false,
            }),
            ..Paint::cloth("floor", c.unwrap_or([0.30, 0.28, 0.27]))
        },
    };
    Paint {
        name: name.into(),
        ..p
    }
}

pub fn build(ask: &HomeAsk) -> Result<Home, Wrong> {
    let mut plan = Plan::new(&ask.rooms)?;
    let high = ask.high;
    let each = high + SLAB;
    let storeys = plan.outlines.len();
    let mut flights = Vec::new();
    for (i, s) in ask.stairs.iter().enumerate() {
        flights.push(Flight::new(&plan, s, high).map_err(|(f, m)| (format!("stairs/{i}{f}"), m))?);
    }
    match &ask.doors {
        Some(d) => plan.doors(d, high)?,
        None => plan.usual_doors(
            &flights.iter().map(|f| f.rooms[1]).collect::<Vec<_>>(),
            high,
        )?,
    }
    match &ask.windows {
        Some(w) => plan.windows(w, high)?,
        None => plan.usual_windows(high),
    }
    let mut k = Kit::new(ask.seed);
    let c = ask.outside_color;
    let outside = match ask.outside {
        Outside::Plaster => plaster("outside", c.unwrap_or([0.72, 0.68, 0.58])),
        Outside::Bricks => bricks("outside", c.unwrap_or([0.36, 0.14, 0.085])),
        Outside::Boards => boards("outside", c.unwrap_or([0.45, 0.47, 0.46]), 1.1),
        Outside::Concrete => plaster("outside", c.unwrap_or([0.42, 0.42, 0.41])),
    };
    let grey = [0.24, 0.24, 0.24];
    let flat_one = ask.roof_color.filter(|_| ask.roof == Roof::Flat);
    let lid = plaster("flat_roof", flat_one.unwrap_or(grey));
    let roof = shingles(ask.roof_color.unwrap_or([0.24, 0.075, 0.045]));
    let wood = match ask.floor {
        Floor::Wood => ask.floor_color.unwrap_or([0.36, 0.20, 0.09]),
        _ => [0.36, 0.20, 0.09],
    };
    let p = Paints {
        trim: k.paint(Paint::new(
            "trim",
            ask.trim.unwrap_or([0.78, 0.77, 0.74]),
            0.5,
        )),
        glass: k.paint(clear("glass", [0.97, 0.985, 0.98])),
        door: k.paint(Paint::new(
            "door",
            ask.door_color.unwrap_or([0.78, 0.77, 0.74]),
            0.45,
        )),
        brass: k.paint(Paint::metal("handle", [0.62, 0.61, 0.58], 0.3)),
        outside: k.paint(outside),
        stone: k.paint(Paint::new("stone", [0.24, 0.23, 0.21], 0.9)),
        cut: k.paint(Paint::new("cut", [0.06, 0.06, 0.065], 0.9)),
        white: k.paint(Paint::new("ceiling", [0.80, 0.79, 0.77], 0.9)),
        tread: k.paint(Paint::wood("steps", wood)),
        roof: k.paint(roof),
        lid: k.paint(lid),
    };
    let wall = ask.wall.unwrap_or([0.70, 0.68, 0.62]);
    let mut home = Home {
        kit: k,
        plan,
        lights: Vec::new(),
        says: Vec::new(),
    };
    for s in 0..storeys {
        let y = each * s as f64;
        let name = format!("floor_{s}");
        let g = home.kit.group(name, 0, [0.0, y, 0.0]);
        let lid = home.kit.group(format!("ceiling_{s}"), g, [0.0, high, 0.0]);
        let here = |i: &Flight, d: usize| i.storey + d == s;
        // What comes up through this floor and what goes up through its ceiling.
        let holes = [1, 0].map(|d| flights.iter().filter(|f| here(f, d)).collect::<Vec<_>>());
        storey(&mut home, ask, &p, s, [g, lid], wall, &holes)?;
        for f in &holes[1] {
            let rooms = [0, 1].map(|i| home.plan.rooms[f.rooms[i]].inner.clone());
            f.build(&mut home.kit, &p, g, &rooms[0]);
            f.guard(&mut home.kit, &p, lid, &rooms[1]);
        }
    }
    let top = each * storeys as f64;
    let lines: Vec<Vec<DVec2>> = (home.plan.outlines[storeys - 1].iter())
        .map(|l| moved(l, OUT))
        .collect();
    match ask.roof {
        Roof::None => {}
        Roof::Flat => parapet(&mut home.kit, &p, &lines, top),
        kind => {
            if !lines.iter().all(|l| square(l)) || lines.iter().flatten().count() > 48 {
                let m = "a pitched roof needs outer walls with right angles along x and z, and at most 48 corners: use \"flat\", or leave it out and build one";
                return Err(("roof".into(), m.into()));
            }
            pitched(&mut home.kit, &p, &lines, top, kind, ask.roof_deg);
        }
    }
    home.places();
    home.tell(ask, &flights, each);
    Ok(home)
}

/// Its walls, floors, doors and windows. `g` is its group and that of its ceiling; `holes` are
/// the stairs that arrive and those that leave.
fn storey(
    home: &mut Home,
    ask: &HomeAsk,
    p: &Paints,
    s: usize,
    [g, lid]: [usize; 2],
    wall: [f64; 3],
    holes: &[Vec<&Flight>; 2],
) -> Result<(), Wrong> {
    let Home { kit: k, plan, .. } = home;
    let high = ask.high;
    let place = DMat4::IDENTITY;
    let outer: Vec<Vec<DVec2>> = plan.outlines[s].iter().map(|l| moved(l, OUT)).collect();
    let open: Vec<Opening> = (plan.openings.iter())
        .filter(|o| o.storey == s)
        .cloned()
        .collect();
    // Where openings are along a side that starts at `from`.
    let along = |from: DVec2, dir: DVec2, keep: &dyn Fn(&Opening) -> bool| -> Vec<[f64; 4]> {
        open.iter()
            .filter(|o| {
                keep(o)
                    && dir.perp_dot(o.dir).abs() < 1e-6
                    && dir.perp_dot(o.mid - from).abs() < 5e-3
            })
            .map(|o| {
                let x = (o.mid - from).dot(dir);
                [x - o.wide / 2.0, o.from, x + o.wide / 2.0, o.to]
            })
            .collect()
    };
    let mut insets = Vec::new();
    for (i, r) in plan.rooms.iter().enumerate().filter(|(_, r)| r.storey == s) {
        let a = &ask.rooms[i];
        let w = k.paint(Paint {
            ..painted(format!("{}_wall", r.name), a.wall.unwrap_or(wall))
        });
        let kind = a.floor.unwrap_or(ask.floor);
        let c = a.floor_color.or(match a.floor {
            None => ask.floor_color,
            Some(f) => ask.floor_color.filter(|_| f == ask.floor),
        });
        let f = k.paint(floor_paint(format!("{}_floor", r.name), kind, c));
        k.alone.extend([w, f]);
        let n = r.line.len();
        for e in 0..n {
            let (from, to) = (r.line[e], r.line[(e + 1) % n]);
            let dir = (to - from).normalize_or_zero();
            let ends = [r.inner[e], r.inner[(e + 1) % n]].map(|q| (q - from).dot(dir));
            let frame = Frame { from, dir, y: 0.0 };
            let holes = along(from, dir, &|o| {
                (o.room == i || o.other == Some(i)) && {
                    let x = (o.mid - from).dot(dir);
                    x > 0.0 && x < (to - from).length()
                }
            });
            k.add(g, w, face(&frame, -HALF, ends, high, &holes, true), place);
            // Skirting, up to the casings of doors.
            let mut from = ends[0];
            let mut doors: Vec<_> = holes.iter().filter(|h| h[1] < 0.05).collect();
            doors.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let stops = doors.iter().map(|h| (h[0] - 0.07, h[2] + 0.07));
            for (to, next) in stops.chain([(ends[1], 0.0)]) {
                if to - from > 0.03 {
                    let at = at((from + to) / 2.0, 0.045, -HALF - 0.007);
                    let bar = block([to - from, 0.09, 0.014], 0.003);
                    k.add(g, p.trim, bar, frame.place() * at);
                }
                from = next;
            }
        }
        let up_here = (holes[0].iter().find(|f| f.rooms[1] == i)).map(|f| f.hole);
        k.add(
            g,
            f,
            flat(std::slice::from_ref(&r.inner), up_here, 0.0, true),
            place,
        );
        let above = (holes[1].iter()).map(|f| f.hole).find(|[a, b]| {
            let m = (*a + *b) / 2.0;
            inside(&r.inner, m)
        });
        let ceil = flat(std::slice::from_ref(&r.inner), above, 0.0, false);
        k.add(lid, p.white, ceil, place);
        insets.push(r.inner.clone());
        if ask.lamps {
            let area = area2(&r.inner) / 2.0;
            let disc = turned_soft(
                &[
                    [0.0, 0.0],
                    [0.15, 0.0],
                    [0.17, 0.03],
                    [0.17, 0.05],
                    [0.0, 0.05],
                ],
                None,
                32,
            );
            let glow = k
                .paints
                .iter()
                .position(|q| q.name == "lamp")
                .unwrap_or_else(|| {
                    k.paint(Paint {
                        emissive: [6.0, 4.9, 3.6],
                        ..Paint::new("lamp", [0.9, 0.88, 0.82], 0.4)
                    })
                });
            k.add(lid, glow, disc, at(r.middle.x, -0.05, -r.middle.y));
            let y = (high + SLAB) * s as f64 + high - 0.16;
            home.lights.push((
                format!("{}_light", r.name),
                up(r.middle, y).to_array(),
                (area * 130.0).clamp(300.0, 4000.0).round(),
            ));
        }
    }
    for line in &plan.outlines[s] {
        let o = moved(line, OUT);
        for (e, (from, to)) in edges(line).enumerate() {
            let dir = (to - from).normalize_or_zero();
            let ends = [o[e], o[(e + 1) % o.len()]].map(|q| (q - from).dot(dir));
            let frame = Frame { from, dir, y: 0.0 };
            let holes = along(from, dir, &|q| q.other.is_none());
            k.add(
                g,
                p.outside,
                face(&frame, OUT, ends, high, &holes, false),
                place,
            );
        }
    }
    // What a cut through the walls shows, once the ceiling is hidden.
    let mut lines = outer.clone();
    lines.extend(insets);
    k.add(g, p.cut, flat(&lines, None, high, true), place);
    k.add(lid, p.outside, band(&outer, 0.0, SLAB), place);
    if s == 0 {
        let wide: Vec<_> = plan.outlines[0]
            .iter()
            .map(|l| moved(l, OUT + 0.03))
            .collect();
        k.add(g, p.stone, band(&wide, -BASE, -0.01), place);
        k.add(g, p.stone, flat(&wide, None, -0.01, true), place);
        k.add(g, p.stone, flat(&wide, None, -BASE, false), place);
    } else if plan.outlines[s] != plan.outlines[s - 1] {
        k.add(g, p.outside, band(&outer, -SLAB, 0.0), place);
        k.add(
            g,
            p.white,
            flat(
                &outer,
                holes[0].first().map(|f| f.hole),
                -SLAB + 0.01,
                false,
            ),
            place,
        );
    }
    let last = s + 1 == plan.outlines.len();
    if !last && plan.outlines[s] != plan.outlines[s + 1]
        || last && matches!(ask.roof, Roof::Flat | Roof::None)
    {
        let hole = holes[1].first().map(|f| f.hole);
        k.add(lid, p.lid, flat(&outer, hole, SLAB - 0.01, true), place);
    }
    for o in &open {
        opening(k, p, g, o);
    }
    Ok(())
}

/// Lining, casings, and what is in it.
fn opening(k: &mut Kit, p: &Paints, g: usize, o: &Opening) {
    let f = Frame {
        from: o.mid,
        dir: o.dir,
        y: o.from,
    };
    let place = f.place();
    let (w, h) = (o.wide, o.to - o.from);
    let x = w / 2.0;
    let (near, far) = (-HALF, if o.other.is_some() { HALF } else { OUT });
    let v = |x: f64, y: f64, z: f64| place.transform_point3(DVec3::new(x, y, z));
    // Where the leaf or the frame stands. The lining is in two parts there: no face reaches from
    // the sunny side to the other.
    let cut = match o.leaf {
        None => OUT * 0.45,
        Some(Leaf::Open) => (near + far) / 2.0,
        Some(Leaf::Double) => near + 0.072,
        Some(_) => near + 0.059,
    };
    let (mut m, mut sill) = (Mesh::default(), Mesh::default());
    for (z, z1) in [(near, cut), (cut, far)] {
        quad(
            &mut m,
            [v(-x, 0.0, z), v(-x, h, z), v(-x, h, z1), v(-x, 0.0, z1)],
        );
        quad(
            &mut m,
            [v(x, 0.0, z1), v(x, h, z1), v(x, h, z), v(x, 0.0, z)],
        );
        quad(&mut m, [v(-x, h, z1), v(-x, h, z), v(x, h, z), v(x, h, z1)]);
        let below = if o.leaf.is_none() { &mut m } else { &mut sill };
        quad(
            below,
            [v(-x, 0.0, z), v(-x, 0.0, z1), v(x, 0.0, z1), v(x, 0.0, z)],
        );
    }
    if o.leaf.is_some() {
        k.add(g, p.tread, sill, DMat4::IDENTITY);
    }
    k.add(g, p.trim, m, DMat4::IDENTITY);
    // Boards round it, flat on both faces of the wall.
    let c = 0.07;
    let ring = |c: f64| match o.leaf {
        Some(_) => plate(
            &[
                [-x - c, 0.0],
                [-x, 0.0],
                [-x, h],
                [x, h],
                [x, 0.0],
                [x + c, 0.0],
                [x + c, h + c],
                [-x - c, h + c],
            ],
            &[],
            0.018,
            0.003,
        ),
        None => plate(
            &rect(-x - c, -c, x + c, h + c),
            &[rect(-x, 0.0, x, h)],
            0.018,
            0.003,
        ),
    };
    k.add(g, p.trim, ring(c), place * at(0.0, 0.0, near - 0.009));
    k.add(g, p.trim, ring(c), place * at(0.0, 0.0, far + 0.009));
    match o.leaf {
        None => window(k, p, g, &place, w, h, o.from),
        Some(Leaf::Open) => {}
        Some(leaf) => {
            let two = leaf == Leaf::Double;
            let glass = leaf == Leaf::Glass;
            // Flush with the wall of the room that it opens into.
            let z = near + 0.024;
            for (side, on) in [("_l", true), ("_r", two)] {
                if !on {
                    continue;
                }
                let right = side == "_r";
                let name = if two {
                    format!("{}{side}", o.name)
                } else {
                    o.name.clone()
                };
                let s = if right { -1.0 } else { 1.0 };
                let hinge = v(-x * s, 0.0, z);
                let turn = DQuat::from_rotation_y((o.open_deg * s).to_radians());
                let d = k.group_turned(name, g, hinge.to_array(), turn);
                let wide = if two { w / 2.0 } else { w };
                door(
                    k,
                    p,
                    d,
                    f.turn(),
                    [wide, h],
                    s,
                    glass || two && o.other.is_none(),
                );
                if right {
                    // Covers the gap between the two.
                    let strip = block([0.04, h - 0.03, 0.012], 0.002);
                    let shut = DMat4::from_quat(f.turn());
                    let mid = at(-wide, h / 2.0, 0.026);
                    k.add(d, p.door, strip, shut * mid);
                }
            }
            // The stop that it shuts against, touching: no light gets round its edges.
            let (t, d) = (0.022, 0.030);
            // Set into the lining, or its rounded edges would leave a groove.
            let e = 0.006;
            let mut stop = vec![[-x - e, 0.0], [-x - e, h + e], [x + e, h + e], [x + e, 0.0]];
            stop.extend([[x - t, 0.0], [x - t, h - t], [t - x, h - t], [t - x, 0.0]]);
            k.add(
                g,
                p.trim,
                plate(&stop, &[], d, 0.002),
                place * at(0.0, 0.0, cut),
            );
            if o.other.is_none() {
                let bar = block([w + 2.0 * e, 0.02, d], 0.003);
                k.add(g, p.tread, bar, place * at(0.0, 0.008, cut));
            }
            if o.other.is_none() {
                let step = block([w + 0.5, 0.12, 0.5], 0.01);
                k.add(g, p.stone, step, place * at(0.0, -0.08, OUT + 0.27));
            }
        }
    }
}

/// A leaf that hangs at its left edge, or with `s` = -1 at its right.
fn door(k: &mut Kit, p: &Paints, g: usize, turn: DQuat, [w, h]: [f64; 2], s: f64, glass: bool) {
    let gap = 0.004;
    let (w, h) = (w - 2.0 * gap, h - gap - 0.006);
    let at = |x: f64, y: f64, z: f64| DMat4::from_quat(turn) * at(x * s, y, z);
    let mid = gap + w / 2.0;
    let edge = (w * 0.16).min(0.12);
    let mut holes = Vec::new();
    if glass {
        for i in 0..3 {
            let (a, b) = (
                0.12 + i as f64 * 0.283,
                0.12 + (i + 1) as f64 * 0.283 - 0.018,
            );
            holes.push(rect(-w / 2.0 + edge, h * a, w / 2.0 - edge, h * b));
        }
    } else {
        let n = if w > 0.6 { 2 } else { 1 };
        let each = (w - 2.0 * edge + 0.07) / n as f64;
        for (a, b) in [(0.10, 0.44), (0.50, 0.94)] {
            for i in 0..n {
                let x = -w / 2.0 + edge + each * i as f64;
                holes.push(rect(x, h * a, x + each - 0.07, h * b));
            }
        }
    }
    let whole = rect(-w / 2.0, 0.0, w / 2.0, h);
    if glass {
        k.add(
            g,
            p.door,
            plate(&whole, &holes, 0.042, 0.004),
            at(mid, 0.006, 0.0),
        );
        let pane = block([w - edge, h * 0.88, 0.006], 0.0);
        k.add(g, p.glass, pane, at(mid, 0.006 + h * 0.52, 0.0));
    } else {
        // A core with a face on either side.
        k.add(
            g,
            p.door,
            block([w, h, 0.028], 0.0),
            at(mid, 0.006 + h / 2.0, 0.0),
        );
        for z in [0.0175, -0.0175] {
            k.add(
                g,
                p.door,
                plate(&whole, &holes, 0.007, 0.002),
                at(mid, 0.006, z),
            );
        }
    }
    // Handles on both faces.
    for z in [1.0, -1.0] {
        let plate = block([0.035, 0.16, 0.006], 0.002);
        k.add(g, p.brass, plate, at(w - 0.055, 1.02, z * 0.0235));
        let bar = pipe(
            &[
                [0.0, 0.0, 0.0],
                [0.0, 0.0, z * 0.045],
                [-0.11 * s, 0.0, z * 0.05],
            ],
            0.009,
            false,
            12,
        );
        k.add(g, p.brass, bar, at(w - 0.055, 1.05, z * 0.024));
    }
}

fn window(k: &mut Kit, p: &Paints, g: usize, place: &DMat4, w: f64, h: f64, sill: f64) {
    let z = OUT * 0.45;
    let n = ((w / 0.8).round().max(1.0)) as usize;
    let f = 0.05;
    let each = (w - f) / n as f64;
    let mut holes = Vec::new();
    // Tall ones have a small light above.
    let split = if h > 1.0 { h * 0.70 } else { h };
    for i in 0..n {
        let x = -w / 2.0 + f + each * i as f64;
        let x1 = x + each - f;
        if split < h {
            holes.push(rect(x, split + f / 2.0, x1, h - f));
            holes.push(rect(x, f, x1, split - f / 2.0));
        } else {
            holes.push(rect(x, f, x1, h - f));
        }
    }
    let frame = plate(&rect(-w / 2.0, 0.0, w / 2.0, h), &holes, 0.06, 0.004);
    k.add(g, p.trim, frame, *place * at(0.0, 0.0, z));
    let pane = block([w - f, h - f, 0.008], 0.0);
    k.add(g, p.glass, pane, *place * at(0.0, h / 2.0, z));
    if sill > 0.05 {
        let board = block([w + 0.2, 0.025, HALF + z + 0.06], 0.005);
        let mid = (z - 0.03 - HALF - 0.09) / 2.0;
        k.add(g, p.trim, board, *place * at(0.0, 0.0, mid));
        let out = block([w + 0.16, 0.04, OUT - z + 0.05], 0.006);
        k.add(
            g,
            p.trim,
            out,
            *place * at(0.0, -0.005, (z + OUT + 0.08) / 2.0),
        );
    }
}

/// One leg of a stair.
#[derive(Debug)]
struct Leg {
    from: DVec2,
    dir: DVec2,
    long: f64,
    /// Treads, and the height its first riser starts from.
    steps: usize,
    y: f64,
}

#[derive(Debug)]
struct Flight {
    storey: usize,
    wide: f64,
    rise: f64,
    legs: Vec<Leg>,
    /// Corners it turns in, and their height.
    turns: Vec<(DVec2, f64)>,
    hole: [DVec2; 2],
    /// Where it starts and where it arrives.
    rooms: [usize; 2],
    high: f64,
}

impl Flight {
    fn new(plan: &Plan, s: &StairAsk, high: f64) -> Result<Flight, Wrong> {
        let bad = |f: &str, m: String| Err((f.to_owned(), m));
        let w = s.wide.unwrap_or(0.9);
        let mut path: Vec<DVec2> = s.path.iter().map(|p| to_plan(*p)).collect();
        // Points on the way straight ahead change nothing.
        let mut i = 1;
        while i + 1 < path.len() {
            let [a, b] = [path[i] - path[i - 1], path[i + 1] - path[i]];
            if a.normalize_or_zero().dot(b.normalize_or_zero()) > 0.999 {
                path.remove(i);
            } else {
                i += 1;
            }
        }
        if path.len() < 2 {
            return bad("/path", "a stair needs at least two points [x, z]".into());
        }
        let n = path.len() - 1;
        let total = high + SLAB;
        let risers = (total / 0.185).ceil() as usize;
        let rise = total / risers as f64;
        let mut legs = Vec::new();
        for i in 0..n {
            let d = path[i + 1] - path[i];
            let dir = d.normalize_or_zero();
            if dir.x.abs().min(dir.y.abs()) > 1e-6 || dir == DVec2::ZERO {
                let m = format!("stairs go along x or z: part {} does not", i + 1);
                return bad("/path", m);
            }
            if i > 0 && dir.dot(legs.last().map_or(dir, |l: &Leg| l.dir)).abs() > 0.5 {
                return bad("/path", "a stair turns by 90 degrees at each point; to turn back give two points as far apart as it is wide".into());
            }
            let (a, b) = (
                if i > 0 { w / 2.0 } else { 0.0 },
                if i + 1 < n { w / 2.0 } else { 0.0 },
            );
            legs.push(Leg {
                from: path[i] + dir * a,
                dir,
                long: d.length() - a - b,
                steps: 0,
                y: 0.0,
            });
        }
        // Between corners that are as far apart as it is wide the landing goes on.
        let sum: f64 = legs.iter().map(|l| l.long.max(0.0)).sum();
        let walked = legs.iter().filter(|l| l.long > 0.02).count();
        if let Some(l) = legs.iter().find(|l| l.long < -1e-6) {
            let m = format!(
                "corners of a stair {w} m wide need {w} m between them, not {:.2}",
                l.long + w
            );
            return bad("/path", m);
        }
        let flat = n - 1 - (n - walked);
        let need = risers.saturating_sub(1 + flat).max(walked);
        let deep = sum / need as f64;
        if !(0.2..=0.6).contains(&deep) || walked == 0 {
            let m = format!(
                "{total:.2} m up take {need} steps, 0.2 to 0.6 m deep (0.27 is comfortable): the path has {sum:.2} m for them and needs {:.1} to {:.1}",
                need as f64 * 0.2,
                need as f64 * 0.6
            );
            return bad("/path", m);
        }
        // Steps go to the legs by their length.
        let mut left = need;
        let mut length = sum;
        for l in legs.iter_mut().filter(|l| l.long > 0.02) {
            let share = (left as f64 * l.long / length).round().max(1.0) as usize;
            l.steps = share.min(left);
            (left, length) = (left - l.steps, length - l.long);
        }
        let mut y = 0.0;
        let mut turns = Vec::new();
        for (i, l) in legs.iter_mut().enumerate() {
            l.y = y;
            y += rise * l.steps as f64;
            if i + 1 < n {
                // Up to the landing, unless this leg was one with it.
                if l.steps > 0 || i == 0 {
                    y += rise;
                }
                turns.push((path[i + 1], y));
            }
        }
        // Everything one would bump into the ceiling from, in one box.
        let half = |d: DVec2| d.perp().abs() * w / 2.0;
        let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
        let mut grow = |a: DVec2, b: DVec2| {
            (lo, hi) = (lo.min(a.min(b)), hi.max(a.max(b)));
        };
        for l in &legs {
            let deep = l.long / l.steps.max(1) as f64;
            let first = (0..l.steps).find(|i| l.y + rise * (*i as f64 + 1.0) > high - HEAD);
            if let Some(i) = first {
                let (a, b) = (l.from + l.dir * deep * i as f64, l.from + l.dir * l.long);
                grow(a - half(l.dir), b + half(l.dir));
            }
        }
        for (c, y) in &turns {
            if *y > high - HEAD {
                grow(*c - w / 2.0, *c + w / 2.0);
            }
        }
        let last = &legs[n - 1];
        let find = |storey: usize, p: DVec2| {
            (plan.rooms.iter()).position(|r| r.storey == storey && inside(&r.line, p))
        };
        let Some(foot) = find(s.storey, path[0] + legs[0].dir * 0.05) else {
            let m = format!(
                "[{:.2}, {:.2}], where it starts, is in no room of storey {}",
                path[0].x, -path[0].y, s.storey
            );
            return bad("/path", m);
        };
        let end = path[n];
        let Some(top) = find(s.storey + 1, end + last.dir * 0.3) else {
            let m = format!(
                "it arrives at [{:.2}, {:.2}], where storey {} has no floor to step on",
                end.x,
                -end.y,
                s.storey + 1
            );
            return bad("/path", m);
        };
        for (i, p) in path.iter().enumerate() {
            let mine = &plan.rooms[foot];
            if !inside(&mine.line, *p) && from_edges(&mine.line, *p) > 1e-6 {
                let m = format!("point {} is outside '{}'", i + 1, mine.name);
                return bad("/path", m);
            }
        }
        let above = &plan.rooms[top];
        // Along a wall it may start in it; no farther.
        for c in corners(lo, hi) {
            let out = if inside(&above.inner, c) {
                0.0
            } else {
                from_edges(&above.inner, c)
            };
            if out > w / 2.0 + 0.1 {
                let m = format!(
                    "the opening for it, from [{:.2}, {:.2}] to [{:.2}, {:.2}], reaches out of '{}' above: make that room larger or move the stair",
                    lo.x, -hi.y, hi.x, -lo.y, above.name
                );
                return bad("/path", m);
            }
        }
        if square(&above.inner) {
            let (a, b) = bounds(&above.inner);
            (lo, hi) = (lo.max(a), hi.min(b));
        } else if corners(lo, hi).iter().any(|c| !inside(&above.inner, *c)) {
            let m = format!(
                "in '{}', whose walls are slanted, it needs to keep away from the walls",
                above.name
            );
            return bad("/path", m);
        }
        Ok(Flight {
            storey: s.storey,
            wide: w,
            rise,
            legs,
            turns,
            hole: [lo, hi],
            rooms: [foot, top],
            high,
        })
    }

    fn build(&self, k: &mut Kit, p: &Paints, g: usize, room: &[DVec2]) {
        let (w, r) = (self.wide, self.rise);
        for l in &self.legs {
            if l.steps == 0 {
                continue;
            }
            let d = l.long / l.steps as f64;
            let f = Frame {
                from: l.from,
                dir: l.dir,
                y: 0.0,
            };
            // Seen from its right: the steps above, the underside below.
            let mut line = Vec::new();
            for i in 0..l.steps {
                let y = l.y + r * (i as f64 + 1.0) - 0.035;
                line.extend([[d * i as f64, y], [d * (i as f64 + 1.0), y]]);
            }
            let under = |x: f64| l.y + x / d * r - 0.22;
            line.push([l.long, under(l.long).max(0.0)]);
            if under(0.0) < 0.0 {
                line.push([(0.22 - l.y) / r * d, 0.0]);
                line.push([0.0, 0.0]);
            } else {
                line.push([0.0, under(0.0)]);
            }
            line.reverse();
            line.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6);
            let body = plate(&line, &[], w - 0.03, 0.0);
            k.add(g, p.trim, body, f.place());
            for i in 0..l.steps {
                let board = block([d + 0.025, 0.035, w], 0.006);
                let y = l.y + r * (i as f64 + 1.0) - 0.0175;
                k.add(
                    g,
                    p.tread,
                    board,
                    f.place() * at(d * (i as f64 + 0.5) - 0.0125, y, 0.0),
                );
            }
            for s in [1.0, -1.0] {
                // `+z` of the frame is on the right.
                let side = l.dir.perp() * -s * (w / 2.0 - 0.05);
                let ends = [l.from, l.from + l.dir * l.long].map(|q| q + side);
                if ends
                    .iter()
                    .any(|e| from_edges(room, *e) < 0.16 || !inside(room, *e))
                {
                    continue;
                }
                let y = |x: f64| l.y + (x / d + 1.0) * r;
                let z = s * (w / 2.0 - 0.05);
                let mut bars = Mesh::default();
                for i in 0..l.steps * 2 {
                    let x = d * (i as f64 + 0.5) / 2.0;
                    let foot = l.y + r * ((i / 2) as f64 + 1.0);
                    if foot > self.high + SLAB - 0.05 {
                        continue;
                    }
                    join(&mut bars, rod([x, foot, z], [x, y(x) + 0.80, z], 0.009, 8));
                }
                k.add(g, p.brass, bars, f.place());
                let rail = pipe(
                    &[[0.0, y(0.0) + 0.82, z], [l.long, y(l.long) + 0.82, z]],
                    0.024,
                    false,
                    14,
                );
                k.add(g, p.tread, rail, f.place());
                for (x, foot) in [(0.02, l.y), (l.long - 0.02, y(l.long) - r)] {
                    let post = block([0.05, y(x) + 0.86 - foot, 0.05], 0.005);
                    k.add(
                        g,
                        p.tread,
                        post,
                        f.place() * at(x, (y(x) + 0.86 + foot) / 2.0, z),
                    );
                }
            }
        }
        for (i, (c, y)) in self.turns.iter().enumerate() {
            // Two corners side by side are one landing.
            let next = self.turns.get(i + 1).filter(|t| (t.1 - y).abs() < 1e-6);
            let again = i > 0 && (self.turns[i - 1].1 - y).abs() < 1e-6;
            if again {
                continue;
            }
            let to = next.map_or(*c, |t| t.0);
            let (lo, hi) = (c.min(to) - w / 2.0, c.max(to) + w / 2.0);
            let (m, size) = ((lo + hi) / 2.0, hi - lo);
            let slab = block([size.x, 0.2, size.y], 0.0);
            k.add(g, p.trim, slab, at(m.x, y - 0.035 - 0.1, -m.y));
            let top = block([size.x, 0.035, size.y], 0.004);
            k.add(g, p.tread, top, at(m.x, y - 0.0175, -m.y));
        }
    }

    /// The opening's edges in the floor above, and a railing where one could fall.
    fn guard(&self, k: &mut Kit, p: &Paints, g: usize, room: &[DVec2]) {
        let [lo, hi] = self.hole;
        let mut line = corners(lo, hi).to_vec();
        // Clockwise, so that its sides look into the opening.
        line.reverse();
        k.add(g, p.trim, band(&[line], 0.0, SLAB - 0.001), DMat4::IDENTITY);
        let last = &self.legs[self.legs.len() - 1];
        let end = last.from + last.dir * last.long;
        for (a, b) in edges(&corners(lo, hi)) {
            let (dir, long) = ((b - a).normalize_or_zero(), (b - a).length());
            let out = -dir.perp();
            let mut parts = vec![(0.0, long)];
            if out.dot(last.dir) > 0.5 {
                // Where one steps off stays open.
                let x = (end - a).dot(dir);
                let free = self.wide / 2.0 + 0.02;
                parts = vec![(0.0, x - free), (x + free, long)];
            }
            for (from, to) in parts {
                let at_wall = |x: f64| from_edges(room, a + dir * x + out * 0.05) < 0.14;
                if to - from < 0.12 || at_wall((from + to) / 2.0) {
                    continue;
                }
                let f = Frame {
                    from: a + dir * from + out * 0.05,
                    dir,
                    y: SLAB,
                };
                let l = to - from;
                let n = (l / 0.11).ceil().max(1.0) as usize;
                let mut bars = Mesh::default();
                for i in 1..n {
                    let x = l * i as f64 / n as f64;
                    join(&mut bars, rod([x, 0.0, 0.0], [x, 0.92, 0.0], 0.009, 8));
                }
                k.add(g, p.brass, bars, f.place());
                let rail = pipe(&[[0.0, 0.94, 0.0], [l, 0.94, 0.0]], 0.024, false, 14);
                k.add(g, p.tread, rail, f.place());
                for x in [0.0, l] {
                    let post = block([0.05, 0.98, 0.05], 0.005);
                    k.add(g, p.tread, post, f.place() * at(x, 0.49, 0.0));
                }
            }
        }
    }
}

fn join(into: &mut Mesh, m: Mesh) {
    let base = into.positions.len() as u32;
    into.positions.extend(m.positions);
    into.faces.extend(m.faces.into_iter().map(|mut f| {
        f.indices.iter_mut().for_each(|i| *i += base);
        f
    }));
}

/// A low wall round a flat roof.
fn parapet(k: &mut Kit, p: &Paints, lines: &[Vec<DVec2>], top: f64) {
    let g = k.group("roof", 0, [0.0, top, 0.0]);
    let place = DMat4::IDENTITY;
    let inner: Vec<_> = lines.iter().map(|l| moved(l, -0.2)).collect();
    let back: Vec<Vec<DVec2>> = (inner.iter())
        .map(|l| l.iter().rev().copied().collect())
        .collect();
    k.add(g, p.outside, band(lines, 0.0, 0.35), place);
    k.add(g, p.outside, band(&back, -0.02, 0.35), place);
    // Its cover hangs over a little.
    let (a, b) = [(0.03, 1.0), (-0.23, -1.0)]
        .map(|(o, _)| lines.iter().map(|l| moved(l, o)).collect::<Vec<_>>())
        .into();
    let mut both = a.clone();
    both.extend(b.iter().cloned());
    let inner: Vec<Vec<DVec2>> = b
        .iter()
        .map(|l| l.iter().rev().copied().collect())
        .collect();
    for (y, above) in [(0.39, true), (0.34, false)] {
        k.add(g, p.trim, flat(&both, None, y, above), place);
    }
    k.add(g, p.trim, band(&a, 0.34, 0.39), place);
    k.add(g, p.trim, band(&inner, 0.34, 0.39), place);
}

/// A slanted slab over a polygon in the plan whose height above the walls is `slope` times the
/// distance from the eaves line through `eave` along `inward`.
struct Slope {
    eave: DVec2,
    inward: DVec2,
    slope: f64,
}

/// Thickness of a roof, straight up.
const THICK: f64 = 0.16;

impl Slope {
    fn high(&self, p: DVec2) -> f64 {
        (p - self.eave).dot(self.inward) * self.slope
    }

    fn sheet(&self, m: &mut Mesh, shape: &[DVec2], metres: [f64; 2]) {
        let mut shape = shape.to_vec();
        if area2(&shape) < 0.0 {
            shape.reverse();
        }
        let long = (1.0 + self.slope * self.slope).sqrt();
        let side = self.inward.perp();
        let uv = |p: DVec2| {
            [
                (p.dot(side) / metres[0]) as f32,
                (-(p - self.eave).dot(self.inward) * long / metres[1]) as f32,
            ]
        };
        let base = m.positions.len() as u32;
        let n = shape.len() as u32;
        for t in [0.0, THICK] {
            m.positions
                .extend(shape.iter().map(|p| up(*p, self.high(*p) + t).to_array()));
        }
        let mut add = |indices: Vec<u32>, uvs: Vec<[f32; 2]>| {
            m.faces.push(Face {
                indices: indices.iter().map(|i| i + base).collect(),
                uvs,
                tag: None,
            });
        };
        let flat: Vec<[f32; 2]> = shape.iter().map(|p| uv(*p)).collect();
        add((n..2 * n).collect(), flat.clone());
        add((0..n).rev().collect(), flat.iter().rev().copied().collect());
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b) = (flat[i as usize], flat[j as usize]);
            add(vec![i, j, n + j, n + i], vec![a, b, b, a]);
        }
    }
}

/// Gables or hips over every largest rectangle of the outline: where they meet, each ends
/// under the other, as roofs do.
fn pitched(k: &mut Kit, p: &Paints, lines: &[Vec<DVec2>], top: f64, kind: Roof, deg: Option<f64>) {
    let g = k.group("roof", 0, [0.0, top, 0.0]);
    let place = DMat4::IDENTITY;
    let hip = kind == Roof::Hip;
    let slope = deg
        .unwrap_or(if hip { 28.0 } else { 36.0 })
        .to_radians()
        .tan();
    let over = 0.45;
    let metres = k.paints[p.roof]
        .picture
        .as_ref()
        .map_or([1.0; 2], |q| q.metres);
    let mut skin = Mesh::default();
    let mut ridges: Vec<[DVec3; 2]> = Vec::new();
    let sides: Vec<(DVec2, DVec2, bool, bool)> = (lines.iter())
        .flat_map(|l| {
            let n = l.len();
            (0..n).map(move |i| {
                let [z, a, b, c] = [n - 1, 0, 1, 2].map(|o| l[(i + o) % n]);
                let turn = |p: DVec2, q: DVec2, r: DVec2| (q - p).perp_dot(r - q) > 0.0;
                (a, b, turn(z, a, b), turn(a, b, c))
            })
        })
        .collect();
    let mut fascia = Vec::new();
    for [lo, hi] in rectangles(lines) {
        let size = hi - lo;
        let along_x = size.x >= size.y;
        let deep = size.min_element();
        let c = corners(lo, hi);
        let mid = (lo + hi) / 2.0;
        // The ridge's ends.
        let run = (size.max_element() - if hip { deep } else { 0.0 }) / 2.0;
        let axis = if along_x { DVec2::X } else { DVec2::Y };
        let ends = [mid - axis * run, mid + axis * run];
        for i in 0..4 {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            let dir = (b - a).normalize_or_zero();
            let inward = dir.perp();
            let eaves = dir.dot(axis).abs() > 0.5;
            // The parts of this side that are the house's own.
            let own = sides.iter().filter_map(|&(q, r, s, t)| {
                let same =
                    (r - q).normalize_or_zero().dot(dir) > 0.5 && (q - a).dot(inward).abs() < 1e-6;
                let from = (q - a).dot(dir).max(0.0);
                let to = (r - a).dot(dir).min((b - a).length());
                let ends = [from <= 1e-6 && s, to >= (b - a).length() - 1e-6 && t];
                (same && to - from > 1e-6).then_some((from, to, ends))
            });
            let own: Vec<(f64, f64, [bool; 2])> = own.collect();
            let plane = Slope {
                eave: a,
                inward,
                slope,
            };
            let near = |q: DVec2| {
                if (ends[0] - q).length() < (ends[1] - q).length() {
                    ends[0]
                } else {
                    ends[1]
                }
            };
            if hip || eaves {
                let mut shape = vec![a, b, near(b)];
                if (near(a) - near(b)).length() > 1e-6 {
                    shape.push(near(a));
                }
                if !hip {
                    // Over the gables, where they are outer walls.
                    let free = |q: DVec2, out: DVec2| {
                        sides.iter().any(|&(e, f, ..)| {
                            (f - e).normalize_or_zero().perp_dot(out).abs() > 0.5
                                && away(e, f, q + dir.perp() * deep * 0.25) < 1e-6
                        })
                    };
                    let (fa, fb) = (free(a, dir), free(b, dir));
                    let (oa, ob) = (dir * -0.3 * f64::from(fa), dir * 0.3 * f64::from(fb));
                    shape = vec![a + oa, b + ob, near(b) + ob, near(a) + oa];
                    if i < 2 {
                        ridges.push([near(a) + oa, near(b) + ob].map(|q| up(q, plane.high(q))));
                    }
                }
                plane.sheet(&mut skin, &shape, metres);
                for (from, to, free) in own {
                    // Past a corner by as much as there, at an inner corner straight on.
                    let past = |f: bool| match (f, hip) {
                        (true, true) => over,
                        (true, false) => 0.3,
                        _ => 0.0,
                    };
                    let (e, f) = (a + dir * from, a + dir * to);
                    let out = -inward * over;
                    let (g, h) = (e - dir * past(free[0]) + out, f + dir * past(free[1]) + out);
                    let (e2, f2) = match hip {
                        true => (e, f),
                        false => (e - dir * past(free[0]), f + dir * past(free[1])),
                    };
                    plane.sheet(&mut skin, &[e2, g, h, f2], metres);
                    fascia.push((g, h, plane.high(g)));
                }
                if hip {
                    ridges.push([up(a, 0.0), up(near(a), slope * deep / 2.0)]);
                }
            } else {
                // The triangle under the roof.
                let f = Frame {
                    from: (a + b) / 2.0,
                    dir,
                    y: 0.0,
                };
                let half = deep / 2.0;
                let line = [[-half, 0.0], [half, 0.0], [0.0, half * slope]];
                let place = f.place() * at(0.0, 0.0, -0.1);
                k.add(g, p.outside, plate(&line, &[], 0.2, 0.0), place);
            }
        }
        if hip && run > 1e-6 {
            ridges.push(ends.map(|q| up(q, slope * deep / 2.0)));
        }
    }
    k.add_as_is(g, p.roof, skin);
    for (a, b, y) in fascia {
        let f = Frame {
            from: a,
            dir: (b - a).normalize_or_zero(),
            y,
        };
        let long = (b - a).length();
        k.add(
            g,
            p.trim,
            block([long, 0.18, 0.025], 0.003),
            f.place() * at(long / 2.0, 0.07, 0.012),
        );
        let gutter = rod([-0.03, 0.10, 0.075], [long + 0.03, 0.10, 0.075], 0.05, 12);
        k.add(g, p.trim, gutter, f.place());
    }
    for [a, b] in ridges {
        let lift = DVec3::Y * (THICK - 0.02);
        let cap = rod((a + lift).to_array(), (b + lift).to_array(), 0.075, 12);
        k.add(g, p.roof, cap, place);
    }
}

impl Home {
    /// An empty group in the middle of every room, unless something else has its name.
    fn places(&mut self) {
        let floors: Vec<usize> = (0..self.plan.outlines.len())
            .filter_map(|s| {
                let name = format!("floor_{s}");
                self.kit.groups.iter().position(|g| g.name == name)
            })
            .collect();
        for r in &self.plan.rooms {
            let taken = self.kit.groups.iter().any(|g| g.name == r.name)
                || self.kit.paints.iter().any(|p| p.name == r.name);
            if let (false, Some(g)) = (taken, floors.get(r.storey)) {
                self.kit
                    .group(r.name.clone(), *g, [r.middle.x, 0.0, -r.middle.y]);
            }
        }
    }

    fn tell(&mut self, ask: &HomeAsk, flights: &[Flight], each: f64) {
        let plan = &self.plan;
        let shown = |p: DVec2, y: f64| format!("[{:.2}, {y:.2}, {:.2}]", p.x + 0.0, -p.y + 0.0);
        let mut rooms = Vec::new();
        for r in &plan.rooms {
            let (lo, hi) = bounds(&r.inner);
            let s = hi - lo;
            rooms.push(format!(
                "{} {:.2} x {:.2} m, {:.1} m2, middle {}",
                r.name,
                s.x,
                s.y,
                area2(&r.inner).abs() / 2.0,
                shown(r.middle, each * r.storey as f64)
            ));
        }
        self.says.push(format!(
            "free floor of the rooms (x, z), in the house's own places: {}",
            rooms.join("; ")
        ));
        self.says.push("each room is an empty node `{}_ROOM` on the floor in its middle: `parent` for its furniture, and its name on a plan: render labels {node:\"{}_ROOM\", text, side:\"on\"}".into());
        let doors: Vec<String> = (plan.openings.iter())
            .filter(|o| o.leaf.is_some())
            .map(|o| {
                let other = o.other.map_or("outside", |t| &plan.rooms[t].name);
                format!(
                    "{} ({}-{other}) {}",
                    o.name,
                    plan.rooms[o.room].name,
                    shown(o.mid, each * o.storey as f64)
                )
            })
            .collect();
        if !doors.is_empty() {
            self.says.push(format!("doors: {}", doors.join("; ")));
        }
        let some = plan
            .openings
            .iter()
            .any(|o| !matches!(o.leaf, None | Some(Leaf::Open)));
        if some {
            self.says.push("a door is a node `{}_NAME` that opens into the first room named by turning about Y to 90 degrees (double doors: `_l` to 90, `_r` to -90)".into());
        }
        for f in flights {
            let l = &f.legs[f.legs.len() - 1];
            let end = l.from + l.dir * l.long;
            let foot = &f.legs[0];
            let steps: usize = f.legs.iter().map(|l| l.steps).sum();
            let mut way = vec![shown(foot.from, each * f.storey as f64)];
            way.extend(
                f.turns
                    .iter()
                    .map(|(c, y)| shown(*c, each * f.storey as f64 + y)),
            );
            way.push(shown(end + l.dir * 0.3, each * (f.storey + 1) as f64));
            self.says.push(format!(
                "stair of {steps} steps, {:.2} m deep: to go up, character.move on `{{}}` to {}",
                l.long / l.steps.max(1) as f64,
                way.join(", ")
            ));
        }
        let hide = match (ask.roof, plan.outlines.len()) {
            (Roof::None, 1) => "`{}_ceiling_0`".to_owned(),
            (Roof::None, n) => format!(
                "`{{}}_ceiling_0`, `{{}}_floor_1`{}",
                if n > 2 { " ..." } else { "" }
            ),
            (_, 1) => "`{}_roof` and `{}_ceiling_0`".to_owned(),
            (_, n) => format!(
                "`{{}}_roof`, `{{}}_ceiling_0`, `{{}}_floor_1`{}",
                if n > 2 { " ..." } else { "" }
            ),
        };
        self.says.push(format!(
            "to look in from above: camera.frame {{id, view:\"top\", cut:1.4}}, or hide {hide} (node.update visible:false)"
        ));
        let ways: Vec<(usize, usize)> = flights.iter().map(|f| (f.rooms[0], f.rooms[1])).collect();
        let shut = plan.shut(&ways);
        if !shut.is_empty() {
            self.says
                .push(format!("no door leads into {}", shut.join(", ")));
        }
    }
}
