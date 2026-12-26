//! Floor plans: which walls rooms share, where the outside is, where doors and windows go.
//! Plan points are `(x, -z)`, so that an outline that runs counter-clockwise seen from above
//! does so on paper too. Rooms are given up to the middle of their inner walls.

use glam::DVec2;

/// Half an inner wall; also how far an outer wall reaches in from the line rooms are given by.
pub const HALF: f64 = 0.06;
/// The rest of an outer wall, outside that line.
pub const OUT: f64 = 0.24;
/// From a corner to the first opening, as wide as its casing.
const EDGE: f64 = HALF + 0.07;
const NEAR: f64 = 1e-3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Front,
    Right,
    Back,
    Left,
}

impl Side {
    fn of(out: DVec2) -> Side {
        match (out.x.abs() > out.y.abs(), out.x > 0.0, out.y > 0.0) {
            (true, true, _) => Side::Right,
            (true, false, _) => Side::Left,
            (false, _, true) => Side::Back,
            (false, _, false) => Side::Front,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Side::Front => "front",
            Side::Right => "right",
            Side::Back => "back",
            Side::Left => "left",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Leaf {
    #[default]
    Panels,
    Glass,
    Double,
    /// No leaf, just the way through.
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Floor {
    #[default]
    Wood,
    Tiles,
    Stone,
    Concrete,
    Carpet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Outside {
    #[default]
    Plaster,
    Bricks,
    Boards,
    Concrete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Roof {
    #[default]
    Gable,
    Hip,
    Flat,
    None,
}

#[derive(Debug, Clone, Default)]
pub struct RoomAsk {
    pub name: String,
    pub storey: usize,
    /// `[x, z]`, either way round.
    pub corners: Vec<[f64; 2]>,
    pub wall: Option<[f64; 3]>,
    pub floor: Option<Floor>,
    pub floor_color: Option<[f64; 3]>,
}

#[derive(Debug, Clone, Default)]
pub struct DoorAsk {
    pub name: Option<String>,
    /// Two rooms, or one and `outside`.
    pub between: Option<[String; 2]>,
    pub at: Option<[f64; 2]>,
    pub storey: usize,
    pub side: Option<Side>,
    pub wide: Option<f64>,
    pub high: Option<f64>,
    pub leaf: Leaf,
    pub open_deg: f64,
}

#[derive(Debug, Clone, Default)]
pub struct WindowAsk {
    pub room: Option<String>,
    pub at: Option<[f64; 2]>,
    pub storey: usize,
    pub side: Option<Side>,
    pub count: Option<u32>,
    pub wide: Option<f64>,
    pub high: Option<f64>,
    pub sill: Option<f64>,
}

/// What was wrong, and with which field.
pub type Wrong = (String, String);

/// A stretch of one side of a room with the same thing behind it all along.
#[derive(Debug, Clone)]
pub struct Run {
    pub room: usize,
    pub other: Option<usize>,
    /// The room is on the left of the way from `a` to `b`.
    pub a: DVec2,
    pub b: DVec2,
}

impl Run {
    pub fn long(&self) -> f64 {
        (self.b - self.a).length()
    }
    pub fn dir(&self) -> DVec2 {
        (self.b - self.a).normalize_or_zero()
    }
    /// Away from the room.
    pub fn out(&self) -> DVec2 {
        -self.dir().perp()
    }
}

/// A hole in a wall. It opens into `room`.
#[derive(Debug, Clone)]
pub struct Opening {
    pub name: String,
    pub storey: usize,
    pub room: usize,
    pub other: Option<usize>,
    pub mid: DVec2,
    pub dir: DVec2,
    pub wide: f64,
    pub from: f64,
    pub to: f64,
    /// A door's; windows have none.
    pub leaf: Option<Leaf>,
    pub open_deg: f64,
}

#[derive(Debug, Clone)]
pub struct Room {
    pub name: String,
    pub storey: usize,
    pub line: Vec<DVec2>,
    /// What one can stand on.
    pub inner: Vec<DVec2>,
    /// The point farthest from its walls, and how far that is.
    pub middle: DVec2,
    pub free: f64,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub rooms: Vec<Room>,
    pub runs: Vec<Run>,
    /// Per storey, the outer walls' line; holes are courtyards and run clockwise.
    pub outlines: Vec<Vec<Vec<DVec2>>>,
    pub openings: Vec<Opening>,
}

pub fn to_plan(p: [f64; 2]) -> DVec2 {
    DVec2::new(p[0], -p[1])
}

pub fn area2(line: &[DVec2]) -> f64 {
    engine3d_geometry::extrude::area2(line)
}

pub fn inside(line: &[DVec2], p: DVec2) -> bool {
    engine3d_geometry::extrude::contains(line, p)
}

/// Distance from a point to a segment.
pub fn away(a: DVec2, b: DVec2, p: DVec2) -> f64 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_squared().max(1e-18)).clamp(0.0, 1.0);
    (a + d * t - p).length()
}

pub fn edges(line: &[DVec2]) -> impl Iterator<Item = (DVec2, DVec2)> + '_ {
    (0..line.len()).map(|i| (line[i], line[(i + 1) % line.len()]))
}

pub fn from_edges(line: &[DVec2], p: DVec2) -> f64 {
    edges(line).fold(f64::MAX, |m, (a, b)| m.min(away(a, b, p)))
}

/// Points in the middle of a straight side removed.
fn straight(line: &[DVec2]) -> Vec<DVec2> {
    let n = line.len();
    (0..n)
        .filter(|&i| {
            let (a, b, c) = (line[(i + n - 1) % n], line[i], line[(i + 1) % n]);
            let (d, e) = ((b - a).normalize_or_zero(), (c - b).normalize_or_zero());
            d.perp_dot(e).abs() > 1e-6 || d.dot(e) < 0.0
        })
        .map(|i| line[i])
        .collect()
}

/// Every side moved to its right by `by`: outwards for one that runs counter-clockwise.
pub fn moved(line: &[DVec2], by: f64) -> Vec<DVec2> {
    let n = line.len();
    (0..n)
        .map(|i| {
            let d = (line[i] - line[(i + n - 1) % n]).normalize_or_zero();
            let e = (line[(i + 1) % n] - line[i]).normalize_or_zero();
            let (p, q) = (-d.perp(), -e.perp());
            line[i] + (p + q) / (1.0 + p.dot(q)).max(0.15) * by
        })
        .collect()
}

pub fn square(line: &[DVec2]) -> bool {
    edges(line).all(|(a, b)| {
        let d = (b - a).abs();
        d.x.min(d.y) < 1e-6
    })
}

/// The point of a room that is farthest from its walls; of several the most central.
fn middle(line: &[DVec2]) -> (DVec2, f64) {
    let (lo, hi) = bounds(line);
    let centre = (lo + hi) / 2.0;
    let mut best = (centre, f64::MIN, f64::MAX);
    const N: usize = 32;
    for i in 0..=N {
        for j in 0..=N {
            let p = lo + (hi - lo) * DVec2::new(i as f64, j as f64) / N as f64;
            if !inside(line, p) {
                continue;
            }
            let (free, far) = (from_edges(line, p), (p - centre).length());
            if free > best.1 + 1e-6 || (free > best.1 - 1e-6 && far < best.2) {
                best = (p, free, far);
            }
        }
    }
    (best.0, best.1.max(0.0))
}

pub fn bounds(line: &[DVec2]) -> (DVec2, DVec2) {
    line.iter().fold((DVec2::MAX, DVec2::MIN), |(lo, hi), p| {
        (lo.min(*p), hi.max(*p))
    })
}

fn is_hall(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "hall", "corridor", "landing", "entr", "foyer", "lobby", "passage",
    ]
    .iter()
    .any(|w| n.contains(w))
}

impl Plan {
    /// Rooms and what is between them.
    pub fn new(asks: &[RoomAsk]) -> Result<Plan, Wrong> {
        let mut plan = Plan::default();
        for (i, r) in asks.iter().enumerate() {
            let bad = |m: String| Err((format!("rooms/{i}"), m));
            if asks[..i].iter().any(|q| q.name == r.name) || r.name == "outside" {
                return bad(format!("the name '{}' is taken", r.name));
            }
            let all: Vec<DVec2> = r.corners.iter().map(|p| to_plan(*p)).collect();
            let mut line = engine3d_geometry::extrude::tidy(all);
            if line.len() >= 3 {
                line = straight(&line);
            }
            if line.len() < 3 || area2(&line).abs() < 1.0 {
                return bad(format!(
                    "'{}' is smaller than half a square metre: rooms are given in metres",
                    r.name
                ));
            }
            if engine3d_geometry::extrude::crossing(&[&line]).is_some() {
                return bad(format!("the walls of '{}' cross each other", r.name));
            }
            if area2(&line) < 0.0 {
                line.reverse();
            }
            let inner = moved(&line, -HALF);
            let (middle, free) = middle(&inner);
            if free < 0.25 || area2(&inner) <= 0.0 {
                return bad(format!("'{}' is too narrow to stand in", r.name));
            }
            plan.rooms.push(Room {
                name: r.name.clone(),
                storey: r.storey,
                line,
                inner,
                middle,
                free,
            });
        }
        let storeys = plan.rooms.iter().map(|r| r.storey + 1).max().unwrap_or(0);
        for s in 0..storeys {
            if !plan.rooms.iter().any(|r| r.storey == s) {
                return Err(("rooms".into(), format!("no room has storey {s}")));
            }
        }
        for i in 0..plan.rooms.len() {
            plan.divide(i)?;
        }
        for s in 0..storeys {
            let loops = plan.trace(s);
            plan.outlines.push(loops);
        }
        Ok(plan)
    }

    /// Cuts a room's sides where what is behind them changes.
    fn divide(&mut self, i: usize) -> Result<(), Wrong> {
        let room = &self.rooms[i];
        let with: Vec<(usize, &Room)> = (self.rooms.iter().enumerate())
            .filter(|(j, r)| *j != i && r.storey == room.storey)
            .collect();
        let mut runs: Vec<Run> = Vec::new();
        for (a, b) in edges(&room.line) {
            let (long, dir) = ((b - a).length(), (b - a).normalize_or_zero());
            let mut cuts = vec![0.0, long];
            for (_, r) in &with {
                for (c, d) in edges(&r.line) {
                    if away(a, b, c) < NEAR {
                        cuts.push((c - a).dot(dir));
                    }
                    // Where a side of the other goes across this one.
                    let (p, q) = (dir.perp_dot(c - a), dir.perp_dot(d - a));
                    if p * q < 0.0 {
                        cuts.push((c + (d - c) * (p / (p - q)) - a).dot(dir));
                    }
                }
            }
            cuts.retain(|c| (0.0..=long).contains(c));
            cuts.sort_by(f64::total_cmp);
            cuts.dedup_by(|a, b| (*a - *b).abs() < NEAR);
            let first = runs.len();
            for w in cuts.windows(2) {
                if w[1] - w[0] < NEAR {
                    continue;
                }
                let m = a + dir * (w[0] + w[1]) / 2.0;
                let at = |off: f64| {
                    let p = m - dir.perp() * off;
                    with.iter().find(|(_, r)| inside(&r.line, p))
                };
                if let Some((j, r)) = at(-0.01) {
                    return Err((
                        format!("rooms/{}", i.max(*j)),
                        format!(
                            "'{}' and '{}' lie over each other near [{:.2}, {:.2}]",
                            room.name, r.name, m.x, -m.y
                        ),
                    ));
                }
                let other = at(0.01).map(|(j, _)| *j);
                if other.is_none() {
                    if let Some((j, r)) = at(0.15).or(at(0.3)).or(at(0.45)) {
                        let gap = from_edges(&r.line, m);
                        return Err((
                            format!("rooms/{}", i.max(*j)),
                            format!(
                                "'{}' and '{}' are {gap:.2} m apart near [{:.2}, {:.2}]: rooms that share a wall touch (the wall is added by itself), others keep 0.5 m",
                                room.name, r.name, m.x, -m.y
                            ),
                        ));
                    }
                }
                let (from, to) = (a + dir * w[0], a + dir * w[1]);
                match runs[first..].last_mut() {
                    Some(l) if l.other == other => l.b = to,
                    _ => runs.push(Run {
                        room: i,
                        other,
                        a: from,
                        b: to,
                    }),
                }
            }
        }
        self.runs.extend(runs);
        Ok(())
    }

    /// Joins the stretches with nothing behind them to outlines.
    fn trace(&self, storey: usize) -> Vec<Vec<DVec2>> {
        let mut left: Vec<&Run> = self
            .runs
            .iter()
            .filter(|r| r.other.is_none() && self.rooms[r.room].storey == storey)
            .collect();
        let mut out = Vec::new();
        while let Some(first) = left.pop() {
            let mut line = vec![first.a];
            let (mut end, mut dir) = (first.b, first.dir());
            while (end - first.a).length() > 2.0 * NEAR {
                line.push(end);
                // Where rooms touch at a corner only: stay with the same one.
                let turn = |r: &Run| dir.perp_dot(r.dir()).atan2(dir.dot(r.dir()));
                let next = (0..left.len())
                    .filter(|&i| (left[i].a - end).length() <= 2.0 * NEAR)
                    .max_by(|&i, &j| turn(left[i]).total_cmp(&turn(left[j])));
                let Some(i) = next else { break };
                let run = left.swap_remove(i);
                (end, dir) = (run.b, run.dir());
            }
            let line = straight(&line);
            if line.len() > 2 {
                out.push(line);
            }
        }
        out
    }

    pub fn room(&self, name: &str) -> Option<usize> {
        self.rooms.iter().position(|r| r.name == name)
    }

    fn need(&self, field: &str, name: &str) -> Result<usize, Wrong> {
        self.room(name).ok_or_else(|| {
            let all: Vec<&str> = self.rooms.iter().map(|r| r.name.as_str()).collect();
            let m = format!("no room is called '{name}'; there are {}", all.join(", "));
            (field.to_owned(), m)
        })
    }

    /// The stretch a point is meant to be on, and how far along.
    fn nearest(&self, field: &str, p: [f64; 2], storey: usize) -> Result<(Run, f64), Wrong> {
        let q = to_plan(p);
        let runs = self.runs.iter();
        let best = runs
            .filter(|r| self.rooms[r.room].storey == storey)
            .map(|r| (away(r.a, r.b, q), r))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((far, r)) if far <= 0.6 => Ok((r.clone(), (q - r.a).dot(r.dir()))),
            Some((far, _)) => Err((
                format!("{field}/at"),
                format!(
                    "[{}, {}] is {far:.2} m from the nearest wall of storey {storey}",
                    p[0], p[1]
                ),
            )),
            None => Err((
                format!("{field}/storey"),
                format!("no room has storey {storey}"),
            )),
        }
    }

    fn overlap(&self, o: &Opening) -> Option<&Opening> {
        self.openings.iter().find(|q| {
            let d = q.mid - o.mid;
            q.storey == o.storey
                && o.dir.perp_dot(q.dir).abs() < 1e-6
                && o.dir.perp_dot(d).abs() < 2.0 * NEAR
                && d.dot(o.dir).abs() < (q.wide + o.wide) / 2.0 + 0.12
                && q.from < o.to
                && o.from < q.to
        })
    }

    pub fn doors(&mut self, asks: &[DoorAsk], high: f64) -> Result<(), Wrong> {
        for (i, d) in asks.iter().enumerate() {
            let field = format!("doors/{i}");
            let name = d.name.clone().unwrap_or(format!("door_{}", i + 1));
            let (run, at) = match (&d.between, d.at) {
                (Some([a, b]), at) => {
                    let (a, b) = if a == "outside" { (b, a) } else { (a, b) };
                    let field = format!("{field}/between");
                    let one = self.need(&field, a)?;
                    let two = match b.as_str() {
                        "outside" => None,
                        n => Some(self.need(&field, n)?),
                    };
                    let q = at.map(to_plan);
                    let fits = self.runs.iter().filter(|r| {
                        r.room == one
                            && r.other == two
                            && d.side.is_none_or(|s| Side::of(r.out()) == s)
                    });
                    let best = fits.max_by(|r, s| match q {
                        Some(q) => away(s.a, s.b, q).total_cmp(&away(r.a, r.b, q)),
                        // A way in is at the front if nothing else is said.
                        None => {
                            let rank = |r: &Run| {
                                let ahead = two.is_none() && Side::of(r.out()) == Side::Front;
                                r.long() + if ahead && r.long() > 1.2 { 1e3 } else { 0.0 }
                            };
                            rank(r).total_cmp(&rank(s))
                        }
                    });
                    let Some(run) = best.cloned() else {
                        let on = d.side.map_or("", |s| s.name());
                        let m = match two {
                            Some(t) if self.rooms[one].storey != self.rooms[t].storey => {
                                format!("'{a}' and '{b}' are on different storeys: use `stairs`")
                            }
                            Some(_) => format!("'{a}' and '{b}' have no wall in common"),
                            None => format!("'{a}' has no outer {on} wall"),
                        };
                        return Err((field, m));
                    };
                    let at = q.map_or(run.long() / 2.0, |q| (q - run.a).dot(run.dir()));
                    (run, at)
                }
                (None, Some(p)) => self.nearest(&field, p, d.storey)?,
                (None, None) => {
                    let m = "a door needs `between`, such as [\"hall\", \"kitchen\"] or [\"hall\", \"outside\"], or a point `at` on a wall";
                    return Err((field, m.into()));
                }
            };
            let usual = if d.leaf == Leaf::Double { 1.6 } else { 0.9 };
            self.place(
                &field,
                &run,
                at,
                d.wide,
                usual,
                Opening {
                    name,
                    storey: self.rooms[run.room].storey,
                    room: run.room,
                    other: run.other,
                    mid: run.a,
                    dir: run.dir(),
                    wide: 0.0,
                    from: 0.0,
                    to: d.high.unwrap_or(2.05f64.min(high - 0.12)),
                    leaf: Some(d.leaf),
                    open_deg: d.open_deg,
                },
                high,
                d.at.is_some(),
            )?;
        }
        Ok(())
    }

    /// Puts an opening on a stretch: narrower than usual if need be, but never than asked for.
    #[allow(clippy::too_many_arguments)]
    fn place(
        &mut self,
        field: &str,
        run: &Run,
        at: f64,
        asked: Option<f64>,
        usual: f64,
        mut o: Opening,
        high: f64,
        fixed: bool,
    ) -> Result<(), Wrong> {
        let room = run.long() - 2.0 * EDGE;
        o.wide = asked.unwrap_or(usual.min(room));
        let what = format!("{} ({:.2} m wide)", o.name, o.wide);
        let least = if o.leaf.is_some() { 0.55 } else { 0.2 };
        let there = match run.other {
            Some(t) => format!(
                "the wall between '{}' and '{}'",
                self.rooms[run.room].name, self.rooms[t].name
            ),
            None => format!("this outer wall of '{}'", self.rooms[run.room].name),
        };
        if o.wide > room + 1e-9 || o.wide < least {
            let m = format!(
                "{what} does not fit: {there} is {:.2} m long and leaves {:.2} m between its corners",
                run.long(),
                room.max(0.0)
            );
            return Err((field.to_owned(), m));
        }
        if o.to > high - 0.05 || o.to - o.from < 0.2 {
            let m = format!(
                "{} goes from {:.2} to {:.2} m, in a wall of {high:.2} m",
                o.name, o.from, o.to
            );
            return Err((field.to_owned(), m));
        }
        let (lo, hi) = (EDGE + o.wide / 2.0, run.long() - EDGE - o.wide / 2.0);
        if fixed && (at < lo - 0.3 || at > hi + 0.3) {
            let (p, q) = (run.a + run.dir() * lo, run.a + run.dir() * hi);
            let m = format!(
                "{what} would be in the corner of {there}: its middle can be from [{:.2}, {:.2}] to [{:.2}, {:.2}]",
                p.x, -p.y, q.x, -q.y
            );
            return Err((format!("{field}/at"), m));
        }
        o.mid = run.a + run.dir() * at.clamp(lo, hi);
        if !fixed && self.overlap(&o).is_some() {
            // Aside as far as it takes.
            let steps = ((hi - lo).max(0.0) / 0.05).ceil() as usize;
            let free = (1..=steps)
                .flat_map(|k| [1.0, -1.0].map(|s| at.clamp(lo, hi) + s * 0.05 * k as f64))
                .filter(|t| (lo..=hi).contains(t))
                .find(|t| {
                    let mid = run.a + run.dir() * *t;
                    self.overlap(&Opening { mid, ..o.clone() }).is_none()
                });
            if let Some(t) = free {
                o.mid = run.a + run.dir() * t;
            }
        }
        if let Some(q) = self.overlap(&o) {
            let m = format!(
                "{} and {} are in the same place, near [{:.2}, {:.2}]",
                o.name, q.name, q.mid.x, -q.mid.y
            );
            return Err((field.to_owned(), m));
        }
        self.openings.push(o);
        Ok(())
    }

    pub fn windows(&mut self, asks: &[WindowAsk], high: f64) -> Result<(), Wrong> {
        let mut n = 0;
        for (i, w) in asks.iter().enumerate() {
            let field = format!("windows/{i}");
            let mut spots: Vec<(Run, f64, bool)> = Vec::new();
            match (w.at, &w.room) {
                (Some(p), _) => {
                    let (run, at) = self.nearest(&field, p, w.storey)?;
                    spots.push((run, at, true));
                }
                (None, Some(name)) => {
                    let room = self.need(&format!("{field}/room"), name)?;
                    let runs = self.runs.iter().filter(|r| {
                        r.room == room
                            && r.other.is_none()
                            && w.side.is_none_or(|s| Side::of(r.out()) == s)
                    });
                    let Some(run) = runs.max_by(|r, s| r.long().total_cmp(&s.long())) else {
                        let on = w.side.map_or(String::new(), |s| format!("{} ", s.name()));
                        let m = format!("'{name}' has no outer {on}wall");
                        return Err((field, m));
                    };
                    let count = w.count.unwrap_or(1).max(1);
                    let each = (run.long() - 2.0 * EDGE) / f64::from(count);
                    for k in 0..count {
                        let at = EDGE + each * (f64::from(k) + 0.5);
                        spots.push((run.clone(), at, false));
                    }
                }
                (None, None) => {
                    return Err((field, "a window needs a `room` or a point `at`".into()))
                }
            }
            let sill = w.sill.unwrap_or(0.9f64.min(high * 0.35));
            let top = w
                .high
                .map_or(2.1f64.min(high - 0.2).max(sill + 0.5), |h| sill + h);
            for (run, at, fixed) in spots {
                if run.other.is_some() {
                    let m = "windows go into outer walls; between rooms use a door of kind `open`";
                    return Err((format!("{field}/at"), m.into()));
                }
                n += 1;
                let each = run.long() / f64::from(w.count.unwrap_or(1).max(1));
                let o = self.window(&run, n, sill, top);
                self.place(
                    &field,
                    &run,
                    at,
                    w.wide,
                    1.3f64.min(each * 0.7),
                    o,
                    high,
                    fixed,
                )?;
            }
        }
        Ok(())
    }

    fn window(&self, run: &Run, n: usize, from: f64, to: f64) -> Opening {
        Opening {
            name: format!("window_{n}"),
            storey: self.rooms[run.room].storey,
            room: run.room,
            other: None,
            mid: run.a,
            dir: run.dir(),
            wide: 0.0,
            from,
            to,
            leaf: None,
            open_deg: 0.0,
        }
    }

    /// A way in at the front and one door into every room, by way of halls where there are any.
    /// `tops`: rooms that stairs come up in.
    pub fn usual_doors(&mut self, tops: &[usize], high: f64) -> Result<(), Wrong> {
        let front = self
            .runs
            .iter()
            .filter(|r| {
                r.other.is_none() && self.rooms[r.room].storey == 0 && r.long() > 0.7 + 2.0 * EDGE
            })
            .max_by(|r, s| {
                let rank = |r: &Run| {
                    let ahead = Side::of(r.out()) == Side::Front;
                    let hall = is_hall(&self.rooms[r.room].name);
                    r.long() + if hall { 2e3 } else { 0.0 } + if ahead { 1e3 } else { 0.0 }
                };
                rank(r).total_cmp(&rank(s))
            })
            .cloned();
        let mut asks = Vec::new();
        let mut known: Vec<usize> = tops.to_vec();
        if let Some(r) = front {
            known.push(r.room);
            asks.push(DoorAsk {
                name: Some("front_door".into()),
                between: Some([self.rooms[r.room].name.clone(), "outside".into()]),
                side: Some(Side::of(r.out())),
                ..DoorAsk::default()
            });
        }
        loop {
            // From a hall if one is known already, then by the longest wall in common.
            let next = self
                .runs
                .iter()
                .filter(|r| {
                    known.contains(&r.room)
                        && r.other.is_some_and(|t| !known.contains(&t))
                        && r.long() > 0.6 + 2.0 * EDGE
                })
                .max_by(|r, s| {
                    let rank = |r: &Run| {
                        let other = r.other.is_some_and(|t| is_hall(&self.rooms[t].name));
                        let hall = is_hall(&self.rooms[r.room].name);
                        r.long() + if other { 2e3 } else { 0.0 } + if hall { 1e3 } else { 0.0 }
                    };
                    rank(r).total_cmp(&rank(s))
                });
            let Some((r, t)) = next.and_then(|r| Some((r, r.other?))) else {
                break;
            };
            // Into the room that it leads to.
            asks.push(DoorAsk {
                name: Some(format!("{}_door", self.rooms[t].name)),
                between: Some([self.rooms[t].name.clone(), self.rooms[r.room].name.clone()]),
                ..DoorAsk::default()
            });
            known.push(t);
        }
        self.doors(&asks, high)
    }

    /// Windows in every outer wall that has room for them.
    pub fn usual_windows(&mut self, high: f64) {
        let mut n = 0;
        for run in self.runs.clone() {
            let room = &self.rooms[run.room];
            let clear = run.long() - 2.0 * EDGE;
            if run.other.is_some() || clear < 0.8 {
                continue;
            }
            let name = room.name.to_lowercase();
            let wet = ["bath", "wc", "toilet", "shower"]
                .iter()
                .any(|w| name.contains(w));
            let count = if wet {
                1
            } else {
                (clear / 2.6).round().max(1.0) as usize
            };
            let each = clear / count as f64;
            let wide = if wet { 0.7 } else { 1.3f64.min(each * 0.62) };
            let top = 2.1f64.min(high - 0.2);
            let sill = if wet {
                top - 0.6
            } else {
                0.9f64.min(high * 0.35)
            };
            for k in 0..count {
                n += 1;
                let o = self.window(&run, n, sill, top);
                let at = EDGE + each * (k as f64 + 0.5);
                // Beside a door in the middle there may still be room on both sides.
                let one = self.place(
                    "windows",
                    &run,
                    at,
                    Some(wide),
                    wide,
                    o.clone(),
                    high,
                    false,
                );
                if one.is_err() && count == 1 {
                    for at in [0.18, 0.82].map(|s| EDGE + clear * s) {
                        let w = (clear * 0.3).min(wide);
                        let mut o = o.clone();
                        o.name = format!("window_{n}");
                        if self
                            .place("windows", &run, at, Some(w), w, o, high, false)
                            .is_ok()
                        {
                            n += 1;
                        }
                    }
                }
            }
        }
    }

    /// Rooms that no door or stair leads to from outside.
    pub fn shut(&self, stairs: &[(usize, usize)]) -> Vec<&str> {
        let mut known: Vec<bool> = vec![false; self.rooms.len()];
        for o in &self.openings {
            if o.leaf.is_some() && o.other.is_none() {
                known[o.room] = true;
            }
        }
        loop {
            let before = known.iter().filter(|k| **k).count();
            let doors = self.openings.iter().filter(|o| o.leaf.is_some());
            let ways = doors.filter_map(|o| Some((o.room, o.other?)));
            for (a, b) in ways.chain(stairs.iter().copied()) {
                let any = known[a] || known[b];
                (known[a], known[b]) = (any, any);
            }
            if known.iter().filter(|k| **k).count() == before {
                break;
            }
        }
        let rooms = self.rooms.iter().zip(known);
        rooms
            .filter(|(_, k)| !k)
            .map(|(r, _)| &r.name[..])
            .collect()
    }
}

/// The largest rectangles in outlines with right angles only: `[low, high]` corners.
pub fn rectangles(lines: &[Vec<DVec2>]) -> Vec<[DVec2; 2]> {
    let mut xs: Vec<f64> = lines.iter().flatten().map(|p| p.x).collect();
    let mut ys: Vec<f64> = lines.iter().flatten().map(|p| p.y).collect();
    for v in [&mut xs, &mut ys] {
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    }
    let (nx, ny) = (xs.len() - 1, ys.len() - 1);
    let full = |i: usize, j: usize| {
        let p = DVec2::new((xs[i] + xs[i + 1]) / 2.0, (ys[j] + ys[j + 1]) / 2.0);
        lines.iter().filter(|l| inside(l, p)).count() % 2 == 1
    };
    let cells: Vec<Vec<bool>> = (0..nx)
        .map(|i| (0..ny).map(|j| full(i, j)).collect())
        .collect();
    let mut out: Vec<[usize; 4]> = Vec::new();
    for i in 0..nx {
        for j in i..nx {
            // Rows that are full from column i to j.
            let row = |k: usize| (i..=j).all(|c| cells[c][k]);
            let mut k = 0;
            while k < ny {
                if !row(k) {
                    k += 1;
                    continue;
                }
                let from = k;
                while k < ny && row(k) {
                    k += 1;
                }
                let wider = |c: usize| (from..k).all(|r| cells[c][r]);
                if (i == 0 || !wider(i - 1)) && (j + 1 == nx || !wider(j + 1)) {
                    out.push([i, j + 1, from, k]);
                }
            }
        }
    }
    out.iter()
        .map(|r| {
            [
                DVec2::new(xs[r[0]], ys[r[2]]),
                DVec2::new(xs[r[1]], ys[r[3]]),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(name: &str, storey: usize, a: [f64; 2], b: [f64; 2]) -> RoomAsk {
        RoomAsk {
            name: name.into(),
            storey,
            corners: vec![a, [b[0], a[1]], b, [a[0], b[1]]],
            ..RoomAsk::default()
        }
    }

    #[test]
    fn rooms_share_their_walls() {
        let p = Plan::new(&[
            rect("hall", 0, [0.0, 0.0], [2.0, 6.0]),
            rect("a", 0, [2.0, 0.0], [6.0, 3.0]),
            rect("b", 0, [2.0, 3.0], [6.0, 6.0]),
        ])
        .unwrap();
        // The hall's right side is two stretches, its three others look outside.
        let hall: Vec<_> = p.runs.iter().filter(|r| r.room == 0).collect();
        assert_eq!(hall.len(), 5);
        assert_eq!(hall.iter().filter(|r| r.other.is_none()).count(), 3);
        assert_eq!(p.outlines[0].len(), 1);
        assert_eq!(p.outlines[0][0].len(), 4);
        assert!((area2(&p.outlines[0][0]) / 2.0 - 36.0).abs() < 1e-9);
        assert_eq!(rectangles(&p.outlines[0]).len(), 1);
    }

    #[test]
    fn gaps_and_overlaps_are_named() {
        let a = rect("a", 0, [0.0, 0.0], [3.0, 3.0]);
        for (b, word) in [
            (rect("b", 0, [2.9, 0.0], [6.0, 3.0]), "over each other"),
            (rect("b", 0, [1.0, -1.0], [2.0, 5.0]), "over each other"),
            (rect("b", 0, [3.1, 0.0], [6.0, 3.0]), "0.10 m apart"),
            (rect("a", 0, [3.0, 0.0], [6.0, 3.0]), "taken"),
            (rect("b", 0, [3.0, 0.0], [3.2, 3.0]), "narrow"),
            (rect("b", 2, [3.0, 0.0], [6.0, 3.0]), "storey 1"),
        ] {
            let e = Plan::new(&[a.clone(), b]).unwrap_err();
            assert!(e.1.contains(word), "{e:?}");
        }
        // The same place one storey up is no overlap.
        assert!(Plan::new(&[a, rect("b", 1, [0.0, 0.0], [3.0, 3.0])]).is_ok());
    }

    #[test]
    fn an_angle_has_two_largest_rectangles_and_a_courtyard_four() {
        let l = Plan::new(&[
            rect("a", 0, [0.0, 0.0], [8.0, 4.0]),
            rect("b", 0, [0.0, 4.0], [4.0, 9.0]),
        ])
        .unwrap();
        assert_eq!(l.outlines[0][0].len(), 6);
        assert_eq!(rectangles(&l.outlines[0]).len(), 2);
        let ring = Plan::new(&[
            rect("n", 0, [0.0, 0.0], [9.0, 3.0]),
            rect("s", 0, [0.0, 6.0], [9.0, 9.0]),
            rect("w", 0, [0.0, 3.0], [3.0, 6.0]),
            rect("e", 0, [6.0, 3.0], [9.0, 6.0]),
        ])
        .unwrap();
        assert_eq!(ring.outlines[0].len(), 2);
        assert_eq!(rectangles(&ring.outlines[0]).len(), 4);
    }

    #[test]
    fn every_room_gets_a_door_by_itself() {
        let mut p = Plan::new(&[
            rect("living", 0, [0.0, 0.0], [5.0, 4.0]),
            rect("hall", 0, [5.0, 0.0], [7.0, 8.0]),
            rect("kitchen", 0, [0.0, 4.0], [5.0, 8.0]),
            rect("bath", 0, [7.0, 0.0], [9.0, 3.0]),
        ])
        .unwrap();
        p.usual_doors(&[], 2.6).unwrap();
        p.usual_windows(2.6);
        assert!(p.shut(&[]).is_empty());
        let front = &p.openings[0];
        assert_eq!((front.name.as_str(), front.room), ("front_door", 1));
        assert!((front.mid - to_plan([6.0, 8.0])).length() < 1e-9);
        // All by way of the hall.
        for o in &p.openings[1..4] {
            assert_eq!(o.other, Some(1), "{o:?}");
        }
        for (i, o) in p.openings.iter().enumerate() {
            let rest = Plan {
                openings: p.openings[i + 1..].to_vec(),
                ..Plan::default()
            };
            assert!(rest.overlap(o).is_none(), "{o:?}");
        }
    }
}
