//! Whether a thing can be printed: looks for what goes wrong on 3D printers before they start.
//! Lengths in millimetres, Z up, the plate at 0.

use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_protocol::{
    ErrorCode, ErrorInfo, PrintIssue, PrintIssueCode as Code, PrintProcess, PrintReport, Printer,
    PrinterOptions,
};
use glam::{DMat3, DVec2, DVec3};
use std::collections::HashMap;

/// Name, process and room: width, depth and height in millimetres, as their makers say.
const PRINTERS: [(&str, PrintProcess, [f64; 3]); 16] = {
    use PrintProcess::{Plastic, Powder, Resin};
    [
        ("bambu_a1_mini", Plastic, [180.0, 180.0, 180.0]),
        ("bambu_a1", Plastic, [256.0, 256.0, 256.0]),
        ("bambu_p1s", Plastic, [256.0, 256.0, 256.0]),
        ("bambu_x1c", Plastic, [256.0, 256.0, 256.0]),
        ("prusa_mini", Plastic, [180.0, 180.0, 180.0]),
        ("prusa_mk4s", Plastic, [250.0, 210.0, 220.0]),
        ("prusa_core_one", Plastic, [250.0, 220.0, 270.0]),
        ("prusa_xl", Plastic, [360.0, 360.0, 360.0]),
        ("ender_3", Plastic, [220.0, 220.0, 250.0]),
        ("creality_k1", Plastic, [220.0, 220.0, 250.0]),
        ("creality_k2_plus", Plastic, [350.0, 350.0, 350.0]),
        ("voron_350", Plastic, [350.0, 350.0, 350.0]),
        ("elegoo_mars_5_ultra", Resin, [153.36, 77.76, 165.0]),
        ("elegoo_saturn_4_ultra", Resin, [218.88, 122.88, 220.0]),
        ("formlabs_form_4", Resin, [200.0, 125.0, 210.0]),
        ("formlabs_fuse_1", Powder, [165.0, 165.0, 300.0]),
    ]
};

/// What a process can do.
struct Rules {
    name: String,
    process: PrintProcess,
    room: [f64; 3],
    wall: f64,
    /// Faces that look down steeper than this, from upright, need support.
    lean: f64,
    bridge: f64,
    /// Grams for a cubic centimetre.
    heavy: f64,
}

fn rules(p: &Printer) -> Result<(Rules, bool), ErrorInfo> {
    let bad = |field: &str, m: String| {
        ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/printer{field}"))
    };
    let plain = PrinterOptions::default();
    let (name, o) = match p {
        Printer::Name(n) => (Some(n), &plain),
        Printer::Of(o) => (o.name.as_ref(), o),
    };
    let known = match name {
        None => None,
        Some(n) => {
            let clean = n.to_lowercase().replace([' ', '-'], "_");
            let found = PRINTERS.iter().find(|p| p.0 == clean);
            let found = found.ok_or_else(|| {
                let all: Vec<&str> = PRINTERS.iter().map(|p| p.0).collect();
                bad("", format!("no printer named '{n}' is known")).with_hint(format!(
                    "One of {}; or say {{\"process\":\"plastic\"|\"resin\"|\"powder\",\"room_mm\":[w,d,h],\"nozzle_mm\":0.4}}.",
                    all.join(", ")
                ))
            })?;
            Some(found)
        }
    };
    let process = o
        .process
        .or(known.map(|k| k.1))
        .unwrap_or(PrintProcess::Plastic);
    let room = o
        .room_mm
        .or(known.map(|k| k.2))
        .unwrap_or([220.0, 220.0, 250.0]);
    if room.iter().any(|v| !(1.0..=1e5).contains(v)) {
        return Err(bad("/room_mm", "must be 1 to 100000 each way".into()));
    }
    let nozzle = o.nozzle_mm.unwrap_or(0.4);
    if !(0.05..=5.0).contains(&nozzle) {
        return Err(bad(
            "/nozzle_mm",
            format!("must be 0.05 to 5, got {nozzle}"),
        ));
    }
    let (wall, lean, bridge, heavy) = match process {
        // Two lines beside each other.
        PrintProcess::Plastic => (nozzle * 2.0, 45.0, 10.0, 1.24),
        PrintProcess::Resin => (0.5, 60.0, 3.0, 1.15),
        PrintProcess::Powder => (0.7, 91.0, 1e9, 1.01),
    };
    let wall = o.wall_mm.unwrap_or(wall);
    if !(0.01..=100.0).contains(&wall) {
        return Err(bad("/wall_mm", format!("must be 0.01 to 100, got {wall}")));
    }
    let name = known.map_or_else(
        || {
            let w = match process {
                PrintProcess::Plastic => "plastic",
                PrintProcess::Resin => "resin",
                PrintProcess::Powder => "powder",
            };
            w.to_owned()
        },
        |k| k.0.to_owned(),
    );
    let r = Rules {
        name,
        process,
        room,
        wall,
        lean,
        bridge,
        heavy,
    };
    Ok((r, o.turn))
}

/// One named body: its points, and triangles by them.
pub struct Body<'a> {
    pub name: &'a str,
    pub points: &'a [[f64; 3]],
    pub triangles: &'a [[u32; 3]],
}

struct Job {
    points: Vec<DVec3>,
    tris: Vec<[u32; 3]>,
    /// Which body each is of.
    of: Vec<usize>,
    solid: Bvh,
    size: f64,
}

impl Job {
    fn corners(&self, t: usize) -> [DVec3; 3] {
        self.tris[t].map(|i| self.points[i as usize])
    }
    fn up(&self, t: usize) -> DVec3 {
        let [a, b, c] = self.corners(t);
        (b - a).cross(c - a) / 2.0
    }
    fn far(&self, from: DVec3, way: DVec3, most: f64) -> Option<(f64, usize)> {
        (self.solid)
            .trace(from.as_vec3(), way.as_vec3(), most as f32, false, |_| true)
            .map(|h| (f64::from(h.t), h.tri as usize))
    }
}

/// How much area hangs over when `up` is up, as a part of all, and how much stands on the plate.
fn hanging(job: &Job, up: DVec3, lean: f64) -> (f64, f64) {
    let low = (job.points.iter().map(|p| p.dot(up))).fold(f64::MAX, f64::min);
    let (mut all, mut hangs, mut stands) = (0.0, 0.0, 0.0);
    let least = -lean.to_radians().sin() - 1e-3;
    for t in 0..job.tris.len() {
        let n = job.up(t);
        let area = n.length();
        all += area;
        if area > 0.0 && n.dot(up) / area < least {
            let high = job.corners(t).map(|p| p.dot(up) - low);
            if high.iter().all(|h| *h < 0.05) {
                stands += area;
            } else {
                hangs += area;
            }
        }
    }
    (hangs / f64::max(all, 1e-12), stands)
}

/// Looks at it all. What to turn the points by comes first, where asked and where it helps.
/// `scale` is how many millimetres one metre of the scene is; `mid` what was the middle there.
pub fn check(
    bodies: &[Body],
    printer: &Printer,
    back: impl Fn(DVec3) -> [f64; 3],
) -> Result<(Option<DMat3>, PrintReport), ErrorInfo> {
    let (rules, turn) = rules(printer)?;
    let mut points = Vec::new();
    let (mut tris, mut of) = (Vec::new(), Vec::new());
    for (k, b) in bodies.iter().enumerate() {
        let first = points.len() as u32;
        points.extend(b.points.iter().map(|p| DVec3::from_array(*p)));
        tris.extend(b.triangles.iter().map(|t| t.map(|i| i + first)));
        of.resize(tris.len(), k);
    }
    let (lo, hi) =
        (points.iter()).fold((DVec3::MAX, DVec3::MIN), |(a, b), p| (a.min(*p), b.max(*p)));
    let solid: Vec<Tri> = (tris.iter())
        .map(|t| {
            let [a, b, c] = t.map(|i| points[i as usize].as_vec3());
            Tri::new(a, b, c)
        })
        .collect();
    let job = Job {
        solid: Bvh::new(&solid),
        points,
        tris,
        of,
        size: (hi - lo).length(),
    };
    let mut up = DVec3::Z;
    let (mut hangs, mut stands) = hanging(&job, up, rules.lean);
    let mut better = None;
    if let Some((way, h, s)) = best_way(&job, &rules, hangs, stands) {
        if turn {
            (up, hangs, stands) = (way, h, s);
        } else {
            better = Some((way, h));
        }
    }
    let mut issues = Vec::new();
    let mut tell =
        |code: Code, message: String, hint: &str, at: Option<DVec3>, t: Option<usize>| {
            issues.push(PrintIssue {
                code,
                message,
                hint: (!hint.is_empty()).then(|| hint.to_owned()),
                at: at.map(&back),
                node: t.map(|t| bodies[job.of[t]].name.to_owned()),
            });
        };

    // Lying as it will lie.
    let turned = glam::DQuat::from_rotation_arc(up, DVec3::Z);
    let to = DMat3::from_quat(turned);
    let (a, b) = (job.points.iter()).fold((DVec3::MAX, DVec3::MIN), |(a, b), p| {
        let q = to * *p;
        (a.min(q), b.max(q))
    });
    let size = b - a;
    let [w, d, h] = rules.room;
    let fits = size.z <= h && ((size.x <= w && size.y <= d) || (size.y <= w && size.x <= d));
    if !fits {
        let most = (h / size.z).min(
            (w / size.x)
                .min(d / size.y)
                .max((w / size.y).min(d / size.x)),
        );
        let long = (hi - lo).max_element() * most;
        tell(
            Code::TooBig,
            format!(
                "{:.1} x {:.1} x {:.1} mm does not fit in {w} x {d} x {h} mm",
                size.x, size.y, size.z
            ),
            &format!(
                "size_mm: {:.0} fits; or cut it in two (mesh.cut)",
                long.floor()
            ),
            None,
            None,
        );
    }

    let (thinnest, thin_part, where_thin) = walls(&job, rules.wall);
    if let (Some((thick, at, t)), true) = (where_thin, thin_part > 0.002) {
        tell(
            Code::ThinWall,
            format!(
                "{:.0} % of the surface has less than {:.2} mm behind it; the thinnest place is {thick:.2} mm",
                (thin_part * 100.0).max(1.0),
                rules.wall
            ),
            "Make it thicker there, or print it larger (size_mm).",
            Some(at),
            Some(t),
        );
    }

    let least = -rules.lean.to_radians().sin() - 1e-3;
    if rules.process != PrintProcess::Powder {
        let (part, at, t) = unheld(&job, up, least, &rules);
        if part > 0.01 {
            let hint = match better {
                Some((w, h)) => format!(
                    "Turned so that {} is up, {:.0} % would be left: printer.turn: true does it. Or print with supports.",
                    word(back(w * 1e3), back(DVec3::ZERO)),
                    h * 100.0
                ),
                None => "Print with supports, or slope those faces more.".into(),
            };
            tell(
                Code::Overhang,
                format!(
                    "{:.0} % of the surface hangs over more than {} degrees from upright with nothing under it",
                    part * 100.0,
                    rules.lean
                ),
                &hint,
                at,
                t,
            );
        }
        let air = starts(&job, up, a.z);
        if let Some((at, t)) = air.first() {
            tell(
                Code::StartsInAir,
                format!(
                    "{} place{} begin{} in the air: the first layer there has nothing to lie on",
                    air.len(),
                    if air.len() == 1 { "" } else { "s" },
                    if air.len() == 1 { "s" } else { "" }
                ),
                "Needs supports there, or join it to what is beside it.",
                Some(*at),
                Some(*t),
            );
        }
        if rules.process == PrintProcess::Plastic {
            let high = size.z;
            if stands < 25.0 || high > 7.0 * stands.sqrt() {
                tell(
                    Code::SmallFoot,
                    format!("only {stands:.0} mm² stand on the plate, for {high:.0} mm of height"),
                    "Print it with a brim, lay it down, or cut it flat below (mesh.cut).",
                    None,
                    None,
                );
            }
        }
    }
    let (volume, hollows) = hollows(&job);
    if let Some((at, t)) = hollows.first() {
        if rules.process != PrintProcess::Plastic {
            tell(
                Code::Trapped,
                format!(
                    "{} closed hollow{} keep{} {} inside",
                    hollows.len(),
                    if hollows.len() == 1 { "" } else { "s" },
                    if hollows.len() == 1 { "s" } else { "" },
                    if rules.process == PrintProcess::Resin {
                        "wet resin"
                    } else {
                        "powder"
                    }
                ),
                "Cut two holes of at least 3.5 mm into each.",
                Some(*at),
                Some(*t),
            );
        }
    }
    let round = |v: f64| (v * 100.0).round() / 100.0;
    let report = PrintReport {
        ok: issues.is_empty(),
        printer: rules.name.clone(),
        issues,
        overhang_percent: round(hangs * 100.0),
        thinnest_mm: thinnest.map(round),
        on_plate_mm2: round(stands),
        solid_g: round(volume.max(0.0) / 1000.0 * rules.heavy),
        turned: (up != DVec3::Z).then(|| {
            let (a, b) = (back(up * 1e3), back(DVec3::ZERO));
            let d = DVec3::from_array([0, 1, 2].map(|i| a[i] - b[i]));
            d.normalize_or_zero().to_array().map(|v| round(v) + 0.0)
        }),
    };
    Ok(((up != DVec3::Z).then_some(to), report))
}

/// A direction by the nearest axis of the scene.
fn word(a: [f64; 3], b: [f64; 3]) -> String {
    let d = DVec3::from_array([0, 1, 2].map(|i| a[i] - b[i])).normalize_or_zero();
    for (v, n) in [
        (DVec3::X, "+X"),
        (-DVec3::X, "-X"),
        (DVec3::Y, "+Y"),
        (-DVec3::Y, "-Y"),
        (DVec3::Z, "+Z"),
        (-DVec3::Z, "-Z"),
    ] {
        if d.dot(v) > 0.999 {
            return n.into();
        }
    }
    format!("[{:.2}, {:.2}, {:.2}]", d.x, d.y, d.z)
}

/// Another side up with much less hanging over, if there is one: along the axes, and with each
/// of the large flat sides on the plate.
fn best_way(job: &Job, r: &Rules, hangs: f64, stands: f64) -> Option<(DVec3, f64, f64)> {
    if r.process == PrintProcess::Powder || hangs < 0.01 {
        return None;
    }
    let mut flat: HashMap<[i64; 3], f64> = HashMap::new();
    for t in 0..job.tris.len() {
        let n = job.up(t);
        let area = n.length();
        if area > 0.0 {
            let key = (n / area * 200.0).to_array().map(|v| v.round() as i64);
            *flat.entry(key).or_default() += area;
        }
    }
    let mut flat: Vec<([i64; 3], f64)> = flat.into_iter().collect();
    flat.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let axes = [DVec3::X, -DVec3::X, DVec3::Y, -DVec3::Y, -DVec3::Z].into_iter();
    let sides = flat.iter().take(12);
    let sides = sides.map(|(k, _)| -DVec3::from_array(k.map(|v| v as f64)).normalize());
    let mut best: Option<(DVec3, f64, f64)> = None;
    for way in axes.chain(sides) {
        let (h, s) = hanging(job, way, r.lean);
        let firm = s > 25.0 || s >= stands;
        if firm && h < hangs * 0.7 - 0.005 && best.is_none_or(|b| h < b.1 - 1e-6) {
            best = Some((way, h, s));
        }
    }
    best
}

/// The thinnest place, what part of the surface is thinner than `wall`, and where it is worst.
type Thin = (Option<f64>, f64, Option<(f64, DVec3, usize)>);

fn walls(job: &Job, wall: f64) -> Thin {
    let all: f64 = (0..job.tris.len()).map(|t| job.up(t).length()).sum();
    // Evenly over the surface, always at the same places.
    let step = all / 20_000.0;
    let (mut due, mut least, mut thin, mut n) = (step / 2.0, None::<f64>, 0usize, 0usize);
    let mut worst: Option<(f64, DVec3, usize)> = None;
    let tiny = job.size * 1e-5;
    for t in 0..job.tris.len() {
        let up = job.up(t);
        let area = up.length();
        if area <= 0.0 {
            continue;
        }
        let normal = up / area;
        let [a, b, c] = job.corners(t);
        let mut k = 0u32;
        due -= area;
        while due < 0.0 {
            due += step;
            k += 1;
            n += 1;
            // A spread that repeats nowhere.
            let (mut u, mut v) = (
                (0.5 + f64::from(k) * 0.754_877_67).fract(),
                (0.5 + f64::from(k) * 0.569_840_29).fract(),
            );
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            let p = a + (b - a) * u + (c - a) * v;
            let Some((far, o)) = job.far(p - normal * tiny, -normal, job.size * 2.0) else {
                continue;
            };
            // Only what looks the other way is a wall; beside an edge it is a slope.
            let other = job.up(o).normalize_or_zero();
            if other.dot(normal) > -0.7 || o == t {
                continue;
            }
            let far = far + tiny;
            least = Some(least.map_or(far, |l| l.min(far)));
            if far < wall * 0.99 {
                thin += 1;
                if worst.is_none_or(|w| far < w.0) {
                    worst = Some((far, p, t));
                }
            }
        }
    }
    (least, thin as f64 / n.max(1) as f64, worst)
}

/// Which part of the surface hangs over and is no short bridge, and the middle of the largest
/// triangle of it.
fn unheld(job: &Job, up: DVec3, least: f64, r: &Rules) -> (f64, Option<DVec3>, Option<usize>) {
    let low = (job.points.iter().map(|p| p.dot(up))).fold(f64::MAX, f64::min);
    let side = up.any_orthonormal_vector();
    let other = up.cross(side);
    let (mut all, mut hangs) = (0.0, 0.0);
    let mut big: Option<(f64, DVec3, usize)> = None;
    for t in 0..job.tris.len() {
        let n = job.up(t);
        let area = n.length();
        all += area;
        if area <= 0.0 || n.dot(up) / area >= least {
            continue;
        }
        let p = job.corners(t);
        if p.iter().all(|p| p.dot(up) - low < 0.05) {
            continue;
        }
        let mid = (p[0] + p[1] + p[2]) / 3.0;
        // Flat and held on two sides near by: the thread is drawn across.
        let below = mid - up * 0.05;
        let held = n.dot(up) / area < -0.98
            && [side, other, side + other, side - other].iter().any(|d| {
                let d = d.normalize();
                let a = job.far(below, d, r.bridge);
                let b = job.far(below, -d, r.bridge);
                matches!((a, b), (Some(a), Some(b)) if a.0 + b.0 <= r.bridge)
            });
        if held {
            continue;
        }
        hangs += area;
        if big.is_none_or(|b| area > b.0) {
            big = Some((area, mid, t));
        }
    }
    (
        hangs / f64::max(all, 1e-12),
        big.map(|b| b.1),
        big.map(|b| b.2),
    )
}

/// Same points as one, by a fine grid: bodies come with corners of their own.
fn joined(job: &Job) -> Vec<u32> {
    let cell = job.size * 1e-7;
    let mut known: HashMap<[i64; 3], u32> = HashMap::new();
    (job.points.iter().enumerate())
        .map(|(k, p)| {
            let key = (*p / cell).to_array().map(|v| v.round() as i64);
            *known.entry(key).or_insert(k as u32)
        })
        .collect()
}

fn root(up: &mut [u32], mut i: u32) -> u32 {
    while up[i as usize] != i {
        up[i as usize] = up[up[i as usize] as usize];
        i = up[i as usize];
    }
    i
}

/// Lowest places that are not on the plate.
fn starts(job: &Job, up: DVec3, low: f64) -> Vec<(DVec3, usize)> {
    let id = joined(job);
    let high: Vec<f64> = job.points.iter().map(|p| p.dot(up)).collect();
    let even = job.size * 1e-5;
    let mut group: Vec<u32> = (0..job.points.len() as u32).collect();
    let edges = || {
        job.tris.iter().flat_map(|t| {
            let t = t.map(|i| id[i as usize]);
            [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
        })
    };
    for (a, b) in edges() {
        if (high[a as usize] - high[b as usize]).abs() < even {
            let (a, b) = (root(&mut group, a), root(&mut group, b));
            group[a as usize] = b;
        }
    }
    let mut lowest = vec![true; job.points.len()];
    for (a, b) in edges() {
        let (ha, hb) = (high[a as usize], high[b as usize]);
        if (ha - hb).abs() >= even {
            let top = root(&mut group, if ha > hb { a } else { b });
            lowest[top as usize] = false;
        }
    }
    let mut down = vec![0.0; job.points.len()];
    let mut one = vec![usize::MAX; job.points.len()];
    for (k, t) in job.tris.iter().enumerate() {
        let n = job.up(k).dot(up);
        for i in t {
            let g = root(&mut group, id[*i as usize]) as usize;
            down[g] += n;
            one[g] = k;
        }
    }
    (0..job.points.len())
        .filter(|g| one[*g] != usize::MAX && lowest[*g] && down[*g] < 0.0)
        .filter(|g| high[*g] - low > 0.05)
        // Inside another body it is part of that.
        .filter(|g| {
            let p = job.points[*g] - up * even * 4.0;
            !inside(job, p)
        })
        .map(|g| (job.points[g], one[g]))
        .collect()
}

/// By whether the nearest wall is seen from behind, on most of three ways out.
fn inside(job: &Job, p: DVec3) -> bool {
    let ways = [
        DVec3::new(0.31, 0.21, 0.93),
        DVec3::new(-0.83, 0.43, 0.35),
        DVec3::new(0.25, -0.91, 0.33),
    ];
    let hits = ways.iter().filter(|w| {
        let w = w.normalize();
        job.far(p, w, job.size * 2.0)
            .is_some_and(|(_, t)| job.up(t).dot(w) > 0.0)
    });
    hits.count() >= 2
}

/// How much there is, and every closed hollow.
fn hollows(job: &Job) -> (f64, Vec<(DVec3, usize)>) {
    let id = joined(job);
    let mut up: Vec<u32> = (0..job.points.len() as u32).collect();
    for t in &job.tris {
        let t = t.map(|i| id[i as usize]);
        for (a, b) in [(t[0], t[1]), (t[1], t[2])] {
            let (a, b) = (root(&mut up, a), root(&mut up, b));
            up[a as usize] = b;
        }
    }
    let mut each: std::collections::BTreeMap<u32, (f64, usize)> = Default::default();
    for (k, t) in job.tris.iter().enumerate() {
        let [a, b, c] = job.corners(k);
        let e = each
            .entry(root(&mut up, id[t[0] as usize]))
            .or_insert((0.0, k));
        e.0 += a.dot(b.cross(c)) / 6.0;
    }
    let all = each.values().map(|e| e.0).sum();
    let out = (each.values())
        .filter(|e| e.0 < -1e-3)
        .map(|e| (job.corners(e.1)[0], e.1))
        .collect();
    (all, out)
}

/// The middle below, after turning: what to take off every point.
pub fn middle(points: impl Iterator<Item = DVec3>) -> DVec3 {
    let (a, b) = points.fold((DVec3::MAX, DVec3::MIN), |(a, b), p| (a.min(p), b.max(p)));
    let m = (DVec2::new(a.x, a.y) + DVec2::new(b.x, b.y)) / 2.0;
    DVec3::new(m.x, m.y, a.z)
}
