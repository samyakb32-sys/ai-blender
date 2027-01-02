//! STEP, the format in which CAD programs hand solids to each other: exact surfaces, trimmed
//! by their edges, in assemblies with names and colours.

mod face;
mod file;
mod shape;

use crate::document::{Document, Finish, GMaterial, GMesh, GNode, GPrim, UvPlace};
use engine3d_geometry::{Face, Mesh};
use file::{File, V};
use glam::{DMat3, DMat4, DQuat, DVec3};
use shape::{full_knots, Curve, Frame, Sheet, Spline, Spun, Surface};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Parts of parts, that deep, and so many of them.
const DEEP: usize = 64;
const MOST: usize = 100_000;

/// The faces that one of the file became, and its colour.
type Painted = (Vec<Vec<u32>>, Option<[f64; 4]>);

/// How long a file's units are, in metres and radians.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Units {
    long: f64,
    turn: f64,
}

/// What did not come along.
#[derive(Default)]
struct Lost {
    kinds: BTreeMap<String, usize>,
    faces: usize,
    rough: usize,
    open: usize,
}

struct Reader<'a> {
    file: &'a File,
    lost: Lost,
    colors: HashMap<u64, [f64; 4]>,
    materials: Vec<[f64; 4]>,
}

pub fn parse(bytes: &[u8]) -> Result<Document, String> {
    let (file, broken) = file::read(bytes)?;
    let mut r = Reader {
        file: &file,
        lost: Lost::default(),
        colors: HashMap::new(),
        materials: Vec::new(),
    };
    r.read_colors();
    let mut doc = r.scene();
    let mut say = |n: usize, text: &str| {
        if n > 0 {
            doc.warnings.push(format!("{n} {text}"));
        }
    };
    say(broken, "record(s) of the file could not be read");
    say(r.lost.faces, "face(s) could not be made and are missing");
    say(
        r.lost.rough,
        "face(s) did not fit their edges and may have flaws",
    );
    say(r.lost.open, "solid(s) came out with openings");
    for (kind, n) in &r.lost.kinds {
        say(*n, &format!("of `{kind}`, which is not read, left out"));
    }
    if doc.meshes.is_empty() {
        let tiles = [
            "TRIANGULATED_FACE",
            "COMPLEX_TRIANGULATED_FACE",
            "TESSELLATED_SOLID",
        ];
        return Err(if tiles.iter().any(|k| file.all(k).next().is_some()) {
            "it holds only triangles (a tessellated STEP file), not solids".into()
        } else {
            "it holds no solids or surfaces".into()
        });
    }
    Ok(doc)
}

/// Brightness of a screen's colour.
fn linear(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Z up to Y up.
fn upright(p: DVec3) -> DVec3 {
    DVec3::new(p.x, p.z, -p.y)
}

/// The solids of one shape, each with its name.
struct Body {
    name: String,
    mesh: GMesh,
}

/// Points and edges of one body, made once however many faces they belong to.
struct Work {
    points: Vec<DVec3>,
    corners: HashMap<u64, u32>,
    edges: HashMap<u64, Option<Vec<u32>>>,
    units: Units,
    size: f64,
    tol: f64,
}

impl<'a> Reader<'a> {
    fn lose(&mut self, kind: &str) {
        *self.lost.kinds.entry(kind.to_owned()).or_default() += 1;
    }

    // ---- units, places and colours

    fn units(&self, shape: u64) -> Units {
        let mut out = Units {
            long: 0.001,
            turn: 1.0,
        };
        let context = (self.file.records.get(&shape))
            .and_then(|r| r.iter().find_map(|(_, v)| v.get(2)?.id()));
        let units = context.and_then(|c| self.file.part(c, "GLOBAL_UNIT_ASSIGNED_CONTEXT"));
        for u in units.and_then(|u| u.first()).into_iter().flat_map(V::refs) {
            let size = self.unit(u, 0);
            if self.file.is(u, "LENGTH_UNIT") {
                out.long = size.unwrap_or(out.long);
            } else if self.file.is(u, "PLANE_ANGLE_UNIT") {
                out.turn = size.unwrap_or(out.turn);
            }
        }
        out
    }

    fn unit(&self, id: u64, deep: usize) -> Option<f64> {
        if let Some(v) = self.file.part(id, "SI_UNIT") {
            let ten = match v.first()?.word() {
                "EXA" => 18,
                "PETA" => 15,
                "TERA" => 12,
                "GIGA" => 9,
                "MEGA" => 6,
                "KILO" => 3,
                "HECTO" => 2,
                "DECA" => 1,
                "DECI" => -1,
                "CENTI" => -2,
                "MILLI" => -3,
                "MICRO" => -6,
                "NANO" => -9,
                "PICO" => -12,
                _ => 0,
            };
            return Some(10f64.powi(ten));
        }
        let by = self.file.part(id, "CONVERSION_BASED_UNIT")?.get(1)?.id()?;
        let (_, v) = self.file.first(by)?;
        let size = v.first()?.num()?;
        let of = (deep < 8).then(|| self.unit(v.get(1)?.id()?, deep + 1));
        Some(size * of.flatten()?).filter(|s| *s > 0.0 && s.is_finite())
    }

    fn triple(v: &V) -> Option<DVec3> {
        let l = v.list();
        let at = |k: usize| l.get(k).map_or(Some(0.0), V::num);
        let p = DVec3::new(at(0)?, at(1)?, at(2)?);
        (!l.is_empty() && p.is_finite()).then_some(p)
    }

    fn point(&self, id: u64, u: Units) -> Option<DVec3> {
        let v = self.file.part(id, "CARTESIAN_POINT")?;
        Some(Self::triple(v.get(1)?)? * u.long)
    }

    fn way(&self, v: Option<&V>) -> Option<DVec3> {
        let d = self.file.part(v?.id()?, "DIRECTION")?;
        Self::triple(d.get(1)?)
    }

    fn vector(&self, id: u64, u: Units) -> Option<DVec3> {
        let v = self.file.part(id, "VECTOR")?;
        let d = self.way(v.get(1))?.try_normalize()?;
        Some(d * v.get(2)?.num()? * u.long)
    }

    fn frame(&self, id: u64, u: Units) -> Option<Frame> {
        if let Some(v) = self.file.part(id, "AXIS2_PLACEMENT_3D") {
            let o = self.point(v.get(1)?.id()?, u)?;
            return Some(Frame::new(o, self.way(v.get(2)), self.way(v.get(3))));
        }
        let v = self.file.part(id, "AXIS1_PLACEMENT")?;
        let o = self.point(v.get(1)?.id()?, u)?;
        Some(Frame::new(o, self.way(v.get(2)), None))
    }

    /// The colours things have by themselves, by their numbers.
    fn read_colors(&mut self) {
        for kind in ["STYLED_ITEM", "OVER_RIDING_STYLED_ITEM"] {
            for (_, v) in self.file.all(kind) {
                let (Some(styles), Some(item)) = (v.get(1), v.get(2).and_then(V::id)) else {
                    continue;
                };
                let (mut color, mut clear) = (None, 0.0);
                let mut next: Vec<u64> = styles.refs().collect();
                let mut seen = BTreeSet::new();
                while let Some(id) = next.pop().filter(|_| seen.len() < 200) {
                    let Some((kind, v)) = self.file.first(id).filter(|_| seen.insert(id)) else {
                        continue;
                    };
                    match kind {
                        "COLOUR_RGB" => {
                            let at = |k: usize| v.get(k).and_then(V::num).map(linear);
                            if let (Some(r), Some(g), Some(b)) = (at(1), at(2), at(3)) {
                                color = Some([r, g, b]);
                            }
                        }
                        "DRAUGHTING_PRE_DEFINED_COLOUR" => {
                            color = Some(match v.first().map_or("", V::text) {
                                "red" => [1.0, 0.0, 0.0],
                                "green" => [0.0, 1.0, 0.0],
                                "blue" => [0.0, 0.0, 1.0],
                                "yellow" => [1.0, 1.0, 0.0],
                                "magenta" => [1.0, 0.0, 1.0],
                                "cyan" => [0.0, 1.0, 1.0],
                                "black" => [0.0; 3],
                                _ => [1.0; 3],
                            });
                        }
                        "SURFACE_STYLE_TRANSPARENT" => {
                            clear = v.first().and_then(V::num).unwrap_or(0.0);
                        }
                        // Colours of lines and points.
                        "CURVE_STYLE" | "POINT_STYLE" | "SURFACE_STYLE_BOUNDARY" => {}
                        _ => {
                            next.extend(v.iter().flat_map(|v| {
                                v.id().into_iter().chain(v.refs()).collect::<Vec<_>>()
                            }))
                        }
                    }
                }
                if let Some([r, g, b]) = color {
                    let alpha = (1.0 - clear).clamp(0.0, 1.0);
                    self.colors.insert(item, [r, g, b, alpha]);
                }
            }
        }
    }

    fn material(&mut self, c: [f64; 4]) -> usize {
        let at = self.materials.iter().position(|m| *m == c);
        at.unwrap_or_else(|| {
            self.materials.push(c);
            self.materials.len() - 1
        })
    }

    // ---- curves and surfaces

    /// Degree, closed knots and weights of a curve or of one way of a surface.
    fn knots(v: &[V], times: usize, values: usize) -> Option<(Vec<f64>, Vec<f64>)> {
        let all = |k: usize| {
            v.get(k)?
                .list()
                .iter()
                .map(V::num)
                .collect::<Option<Vec<_>>>()
        };
        Some((all(values)?, all(times)?))
    }

    /// Knots for the kinds that name none.
    fn usual(&self, id: u64, degree: usize, points: usize) -> Option<(Vec<f64>, Vec<f64>)> {
        let p = degree;
        let (kind, n) = (self.file.records.get(&id)?, points);
        let has = |s: &str| kind.iter().any(|(k, _)| k.starts_with(s));
        let (inner, times): (usize, f64) = if has("BEZIER") {
            if (n - 1) % p != 0 {
                return None;
            }
            ((n - 1) / p - 1, p as f64)
        } else if has("QUASI_UNIFORM") {
            (n - p - 1, 1.0)
        } else if has("UNIFORM") {
            let all = (0..n + p + 1).map(|k| k as f64).collect();
            return Some((all, vec![1.0; n + p + 1]));
        } else {
            return None;
        };
        let values = (0..inner + 2).map(|k| k as f64).collect();
        let mut count = vec![times; inner + 2];
        let end = (p + 1) as f64;
        (count[0], count[inner + 1]) = (end, end);
        Some((values, count))
    }

    fn curve(&mut self, id: u64, u: Units, deep: usize) -> Option<Curve> {
        let file = self.file;
        if deep > 16 {
            return None;
        }
        if let Some(c) = self.spline(id, u) {
            return Some(c);
        }
        let (kind, v) = file.first(id)?;
        let at = |k: usize| v.get(k).and_then(V::num);
        let frame = || self.frame(v.get(1)?.id()?, u);
        let good = |x: Option<f64>| x.map(|x| x * u.long).filter(|x| *x > 0.0);
        Some(match kind {
            "LINE" => {
                let dir = self.vector(v.get(2)?.id()?, u)?;
                let p = self.point(v.get(1)?.id()?, u)?;
                (dir.length_squared() > 0.0).then_some(Curve::Line { at: p, dir })?
            }
            "CIRCLE" => {
                let a = good(at(2))?;
                Curve::Oval {
                    f: frame()?,
                    a,
                    b: a,
                }
            }
            "ELLIPSE" => Curve::Oval {
                f: frame()?,
                a: good(at(2))?,
                b: good(at(3))?,
            },
            "HYPERBOLA" => Curve::Hyperbola {
                f: frame()?,
                a: good(at(2))?,
                b: good(at(3))?,
            },
            "PARABOLA" => Curve::Parabola {
                f: frame()?,
                focal: good(at(2))?,
            },
            "POLYLINE" => {
                let p: Option<Vec<DVec3>> = v.get(1)?.refs().map(|i| self.point(i, u)).collect();
                let p = p.filter(|p| p.len() > 1)?;
                let n = p.len();
                let values: Vec<f64> = (0..n).map(|k| k as f64).collect();
                let mut times = vec![1.0; n];
                (times[0], times[n - 1]) = (2.0, 2.0);
                Curve::Spline(Spline::new(1, full_knots(&values, &times, 1, n)?, &p, &[])?)
            }
            "TRIMMED_CURVE" | "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" => {
                return self.curve(v.get(1)?.id()?, u, deep + 1)
            }
            _ => {
                let kind = kind.to_owned();
                self.lose(&kind);
                return None;
            }
        })
    }

    fn spline(&self, id: u64, u: Units) -> Option<Curve> {
        // Alone it says all of itself; among others, each kind only what it adds.
        let known = self.file.part(id, "B_SPLINE_CURVE_WITH_KNOTS");
        let base = self.file.part(id, "B_SPLINE_CURVE");
        let (v, skip) = match (base, known) {
            (Some(b), _) => (b, 0),
            (None, Some(k)) => (k, 1),
            _ => {
                let plain = ["BEZIER_CURVE", "UNIFORM_CURVE", "QUASI_UNIFORM_CURVE"];
                (plain.iter().find_map(|k| self.file.part(id, k))?, 1)
            }
        };
        let degree = v.get(skip)?.num()? as usize;
        let p: Option<Vec<DVec3>> = (v.get(skip + 1)?.refs())
            .map(|i| self.point(i, u))
            .collect();
        let p = p?;
        if degree < 1 || p.len() <= degree {
            return None;
        }
        let (values, times) = match known {
            Some(k) => {
                let from = if base.is_some() { 0 } else { 6 };
                Self::knots(k, from, from + 1)?
            }
            None => self.usual(id, degree, p.len())?,
        };
        let w: Vec<f64> = (self.file.part(id, "RATIONAL_B_SPLINE_CURVE"))
            .and_then(|r| r.first()?.list().iter().map(V::num).collect())
            .unwrap_or_default();
        let knots = full_knots(&values, &times, degree, p.len())?;
        Some(Curve::Spline(Spline::new(degree, knots, &p, &w)?))
    }

    fn sheet(&self, id: u64, u: Units) -> Option<Surface> {
        let known = self.file.part(id, "B_SPLINE_SURFACE_WITH_KNOTS");
        let base = self.file.part(id, "B_SPLINE_SURFACE");
        let (v, skip) = match (base, known) {
            (Some(b), _) => (b, 0),
            (None, Some(k)) => (k, 1),
            _ => {
                let plain = ["BEZIER_SURFACE", "UNIFORM_SURFACE", "QUASI_UNIFORM_SURFACE"];
                (plain.iter().find_map(|k| self.file.part(id, k))?, 1)
            }
        };
        let degree = [
            v.get(skip)?.num()? as usize,
            v.get(skip + 1)?.num()? as usize,
        ];
        let rows: Option<Vec<Vec<DVec3>>> = (v.get(skip + 2)?.list().iter())
            .map(|r| r.refs().map(|i| self.point(i, u)).collect())
            .collect();
        let rows = rows?;
        let sizes = [rows.len(), rows.first()?.len()];
        if (0..2).any(|k| degree[k] < 1 || sizes[k] <= degree[k]) {
            return None;
        }
        let knots = |k: usize| -> Option<Vec<f64>> {
            let (values, times) = match known {
                Some(n) => {
                    let from = if base.is_some() { 0 } else { 8 };
                    Self::knots(n, from + k, from + 2 + k)?
                }
                None => self.usual(id, degree[k], sizes[k])?,
            };
            full_knots(&values, &times, degree[k], sizes[k])
        };
        let w: Vec<Vec<f64>> = (self.file.part(id, "RATIONAL_B_SPLINE_SURFACE"))
            .and_then(|r| {
                (r.first()?.list().iter())
                    .map(|r| r.list().iter().map(V::num).collect())
                    .collect()
            })
            .unwrap_or_default();
        let sheet = Sheet::new(degree, [knots(0)?, knots(1)?], &rows, &w)?;
        Some(Surface::Sheet(Box::new(sheet)))
    }

    fn surface(&mut self, id: u64, u: Units, deep: usize) -> Option<Surface> {
        let file = self.file;
        if deep > 16 {
            return None;
        }
        if let Some(s) = self.sheet(id, u) {
            return Some(s);
        }
        let (kind, v) = file.first(id)?;
        let next = v.get(1)?.id()?;
        let at = |k: usize| v.get(k).and_then(V::num).map(|x| x * u.long);
        let round = |k: usize| at(k).filter(|r| *r > 0.0);
        Some(match kind {
            "PLANE" => Surface::Plane(self.frame(next, u)?),
            "CYLINDRICAL_SURFACE" => Surface::Cylinder(self.frame(next, u)?, round(2)?),
            "CONICAL_SURFACE" => {
                let half = v.get(3)?.num()? * u.turn;
                Surface::Cone(self.frame(next, u)?, at(2)?, half.tan())
            }
            "SPHERICAL_SURFACE" => Surface::Ball(self.frame(next, u)?, round(2)?),
            "TOROIDAL_SURFACE" | "DEGENERATE_TOROIDAL_SURFACE" => {
                Surface::Ring(self.frame(next, u)?, at(2)?, round(3)?)
            }
            "SURFACE_OF_LINEAR_EXTRUSION" => {
                let dir = self.vector(v.get(2)?.id()?, u)?;
                let c = self.curve(next, u, deep + 1)?;
                (dir.length_squared() > 0.0).then_some(Surface::Drawn(c, dir))?
            }
            "SURFACE_OF_REVOLUTION" => {
                let axis = self.frame(v.get(2)?.id()?, u)?;
                let c = self.curve(next, u, deep + 1)?;
                Surface::Spun(Box::new(Spun::new(axis.o, axis.z, c)))
            }
            "OFFSET_SURFACE" => {
                let of = self.surface(next, u, deep + 1)?;
                Surface::Off(Box::new(of), at(2)?)
            }
            "RECTANGULAR_TRIMMED_SURFACE" | "CURVE_BOUNDED_SURFACE" => {
                return self.surface(next, u, deep + 1)
            }
            _ => {
                let kind = kind.to_owned();
                self.lose(&kind);
                return None;
            }
        })
    }

    // ---- faces

    fn corner(&self, w: &mut Work, id: u64) -> Option<u32> {
        if let Some(k) = w.corners.get(&id) {
            return Some(*k);
        }
        let p = match self.file.part(id, "VERTEX_POINT") {
            Some(v) => self.point(v.get(1)?.id()?, w.units)?,
            None => self.point(id, w.units)?,
        };
        w.points.push(p);
        let k = w.points.len() as u32 - 1;
        w.corners.insert(id, k);
        Some(k)
    }

    /// The points of an edge from its first corner to its last.
    fn edge(&mut self, w: &mut Work, id: u64) -> Option<Vec<u32>> {
        if let Some(e) = w.edges.get(&id) {
            return e.clone();
        }
        let made = self.make_edge(w, id);
        w.edges.insert(id, made.clone());
        made
    }

    fn make_edge(&mut self, w: &mut Work, id: u64) -> Option<Vec<u32>> {
        let v = self.file.part(id, "EDGE_CURVE")?;
        let (a, b) = (
            self.corner(w, v.get(1)?.id()?)?,
            self.corner(w, v.get(2)?.id()?)?,
        );
        let along = v.get(4).is_none_or(V::yes);
        let (p, q) = (w.points[a as usize], w.points[b as usize]);
        let Some(c) = self.curve(v.get(3)?.id()?, w.units, 0) else {
            return Some(vec![a, b]);
        };
        let (mut s, mut t) = (c.find(p), c.find(q));
        let shut = a == b || (p - q).length() < w.size * 1e-9;
        if let Some(round) = c.period() {
            let way = if along { 1.0 } else { -1.0 };
            let gap = ((t - s) * way).rem_euclid(round);
            // All the way round, or hardly at all.
            let gap = if shut {
                round
            } else if gap < round * 1e-9 {
                gap + round
            } else {
                gap
            };
            if let Some((lo, hi)) = c.ends() {
                // Over its seam in two parts.
                let to = s + way * gap;
                let over = if along {
                    to > hi + 1e-9 * round
                } else {
                    to < lo - 1e-9 * round
                };
                let end = if along { hi } else { lo };
                if over && (s - end).abs() > 1e-9 * round {
                    let other = if along { lo } else { hi };
                    let mut all = c.points(s, end, w.tol);
                    all.pop();
                    all.extend(c.points(other, other + (to - end), w.tol));
                    return Some(Self::keep(w, a, b, &all));
                }
                if over {
                    s = if along { lo } else { hi };
                }
            }
            t = s + way * gap;
        } else if shut {
            (s, t) = c.ends()?;
            if !along {
                (s, t) = (t, s);
            }
        }
        let all = c.points(s, t, w.tol);
        Some(Self::keep(w, a, b, &all))
    }

    fn keep(w: &mut Work, a: u32, b: u32, all: &[DVec3]) -> Vec<u32> {
        let mut out = vec![a];
        for p in &all[1..all.len().max(2) - 1] {
            w.points.push(*p);
            out.push(w.points.len() as u32 - 1);
        }
        out.push(b);
        out
    }

    /// The points around a loop, each once.
    fn ring(&mut self, w: &mut Work, id: u64) -> Option<Vec<u32>> {
        let file = self.file;
        if let Some(v) = file.part(id, "POLY_LOOP") {
            return v.get(1)?.refs().map(|p| self.corner(w, p)).collect();
        }
        if let Some(v) = file.part(id, "VERTEX_LOOP") {
            return Some(vec![self.corner(w, v.get(1)?.id()?)?]);
        }
        let mut out = Vec::new();
        for o in file.part(id, "EDGE_LOOP")?.get(1)?.refs() {
            let (e, along) = match file.part(o, "ORIENTED_EDGE") {
                Some(v) => (v.get(3)?.id()?, v.get(4).is_none_or(V::yes)),
                None => (o, true),
            };
            let mut e = self.edge(w, e)?;
            if !along {
                e.reverse();
            }
            e.pop();
            out.extend(e);
        }
        Some(out)
    }

    /// Adds a face to the mesh.
    fn face(&mut self, w: &mut Work, id: u64, turn: bool, out: &mut Vec<Vec<u32>>) -> Option<()> {
        let file = self.file;
        if let Some(v) = file.part(id, "ORIENTED_FACE") {
            let along = v.get(3).is_none_or(V::yes);
            return self.face(w, v.get(2)?.id()?, turn == along, out);
        }
        let v = (file.part(id, "ADVANCED_FACE"))
            .or_else(|| file.part(id, "FACE_SURFACE"))
            .or_else(|| file.part(id, "FACE"))?;
        let bounds = v.get(1)?;
        let mut loops = Vec::new();
        for b in bounds.refs() {
            let (_, v) = file.first(b)?;
            let mut l = self.ring(w, v.get(1)?.id()?)?;
            if !v.get(2).is_none_or(V::yes) {
                l.reverse();
            }
            loops.push(l);
        }
        let (surface, same) = match v.get(2).and_then(V::id) {
            Some(s) => (self.surface(s, w.units, 0)?, v.get(3).is_none_or(V::yes)),
            // Flat, as its own corners say.
            None => {
                let l = loops.first()?;
                let at = |k: usize| w.points[l[k % l.len()] as usize];
                let up = (0..l.len()).map(|k| (at(k) - at(0)).cross(at(k + 1) - at(0)));
                let f = Frame::new(at(0), up.sum::<DVec3>().try_normalize(), None);
                (Surface::Plane(f), true)
            }
        };
        let before = w.points.len();
        let done = face::mesh(&mut w.points, &surface, same, &loops, w.size, w.tol);
        let Some(done) = done.filter(|d| !d.faces.is_empty()) else {
            w.points.truncate(before);
            return None;
        };
        self.lost.rough += usize::from(done.rough);
        for mut f in done.faces {
            if turn {
                f.reverse();
            }
            out.push(f);
        }
        Some(())
    }

    /// The faces of a shell, each turned if its shell is.
    fn shell(&self, id: u64, turn: bool, out: &mut Vec<(u64, bool)>) -> Option<()> {
        let file = self.file;
        for kind in ["ORIENTED_CLOSED_SHELL", "ORIENTED_OPEN_SHELL"] {
            if let Some(v) = file.part(id, kind) {
                let along = v.get(3).is_none_or(V::yes);
                let of = v.get(2)?.id().filter(|i| *i != id)?;
                return self.shell(of, turn == along, out);
            }
        }
        for kind in ["CLOSED_SHELL", "OPEN_SHELL", "CONNECTED_FACE_SET"] {
            if let Some(v) = file.part(id, kind) {
                out.extend(v.get(1)?.refs().map(|f| (f, turn)));
                return Some(());
            }
        }
        None
    }

    /// Longest side of a box around what the faces are made of, in metres.
    fn size(&self, faces: &[(u64, bool)], u: Units) -> f64 {
        let (mut lo, mut hi) = (DVec3::MAX, DVec3::MIN);
        let mut add = |p: DVec3, r: f64| {
            lo = lo.min(p - r);
            hi = hi.max(p + r);
        };
        let mut seen = BTreeSet::new();
        let mut next: Vec<u64> = faces.iter().map(|f| f.0).collect();
        while let Some(id) = next.pop() {
            let Some(r) = self.file.records.get(&id).filter(|_| seen.insert(id)) else {
                continue;
            };
            for (kind, v) in r {
                match kind.as_str() {
                    "VERTEX_POINT" | "POLY_LOOP" => {
                        let all = v.iter().flat_map(|v| v.id().into_iter().chain(v.refs()));
                        all.filter_map(|i| self.point(i, u))
                            .for_each(|p| add(p, 0.0));
                    }
                    "CIRCLE" | "SPHERICAL_SURFACE" => {
                        let f = v.get(1).and_then(V::id).and_then(|i| self.frame(i, u));
                        if let (Some(f), Some(r)) = (f, v.get(2).and_then(V::num)) {
                            add(f.o, r * u.long);
                        }
                    }
                    "PCURVE" | "PLANE" | "CYLINDRICAL_SURFACE" | "CONICAL_SURFACE" => {}
                    "CARTESIAN_POINT" => {
                        // Of splines; those of lines and frames are not followed.
                        if let Some(p) = self.point(id, u) {
                            add(p, 0.0);
                        }
                    }
                    "LINE" | "DIRECTION" | "VECTOR" | "AXIS2_PLACEMENT_3D" | "ELLIPSE"
                    | "TOROIDAL_SURFACE" | "AXIS1_PLACEMENT" => {}
                    _ => {
                        for v in v {
                            next.extend(v.id());
                            next.extend(v.refs());
                            next.extend(v.list().iter().flat_map(|l| l.refs()));
                        }
                    }
                }
            }
        }
        let size = (hi - lo).max_element();
        if size.is_finite() && size > 0.0 {
            size
        } else {
            1.0
        }
    }

    /// A solid, or some surfaces, as one mesh.
    fn body(&mut self, id: u64, u: Units) -> Option<Body> {
        let file = self.file;
        let (kind, v) = file.first(id)?;
        let mut faces = Vec::new();
        let solid = match kind {
            "MANIFOLD_SOLID_BREP" | "FACETED_BREP" => {
                self.shell(v.get(1)?.id()?, false, &mut faces)?;
                true
            }
            "BREP_WITH_VOIDS" => {
                self.shell(v.get(1)?.id()?, false, &mut faces)?;
                for s in v.get(2)?.refs() {
                    self.shell(s, false, &mut faces);
                }
                true
            }
            "SHELL_BASED_SURFACE_MODEL" | "FACE_BASED_SURFACE_MODEL" => {
                for s in v.get(1)?.refs() {
                    self.shell(s, false, &mut faces);
                }
                false
            }
            "AXIS2_PLACEMENT_3D" | "MAPPED_ITEM" => return None,
            _ => {
                let kind = kind.to_owned();
                self.lose(&kind);
                return None;
            }
        };
        let size = self.size(&faces, u);
        let mut w = Work {
            points: Vec::new(),
            corners: HashMap::new(),
            edges: HashMap::new(),
            units: u,
            size,
            tol: size * 1e-4,
        };
        let own = self.colors.get(&id).copied();
        let mut mesh = Mesh::default();
        let mut tags: BTreeMap<String, usize> = BTreeMap::new();
        // The colour of most faces is that of the whole.
        let mut of: Vec<Painted> = Vec::new();
        for (f, turn) in faces {
            let mut made = Vec::new();
            if self.face(&mut w, f, turn, &mut made).is_none() {
                self.lost.faces += 1;
                continue;
            }
            of.push((made, self.colors.get(&f).copied().or(own)));
        }
        let first = own.or_else(|| of.iter().find_map(|f| f.1));
        for (made, color) in of {
            let tag = match color {
                Some(c) if Some(c) != first => {
                    let m = self.material(c);
                    let tag = format!("color_{}", m + 1);
                    tags.insert(tag.clone(), m);
                    Some(tag)
                }
                _ => None,
            };
            mesh.faces.extend(made.into_iter().map(|f| Face {
                uvs: vec![[0.0; 2]; f.len()],
                indices: f,
                tag: tag.clone(),
            }));
        }
        if mesh.faces.is_empty() {
            return None;
        }
        pack(&mut mesh, &w.points);
        if solid {
            if !mesh.topology().closed_manifold {
                let near = engine3d_geometry::modify::weld(&mesh, size * 1e-6);
                if near.topology().closed_manifold {
                    mesh = near;
                } else {
                    self.lost.open += 1;
                }
            }
            crate::turn_out(&mut mesh);
        }
        let material = first.map(|c| self.material(c));
        let name = v.first().map_or("", V::text).trim().to_owned();
        let prim = GPrim {
            mesh,
            material,
            by_tag: tags.into_iter().collect(),
            skin_weights: None,
            normals: Vec::new(),
            shapes: Vec::new(),
            moves: Vec::new(),
        };
        Some(Body {
            name,
            mesh: GMesh {
                name: None,
                shapes: Vec::new(),
                primitives: vec![prim],
            },
        })
    }

    // ---- products

    /// Everything as a tree of parts.
    fn scene(&mut self) -> Document {
        let file = self.file;
        let mut doc = Document::default();
        let mut tree = Tree::read(file);
        // What is drawn and belongs to no product.
        for kind in [
            "MANIFOLD_SOLID_BREP",
            "BREP_WITH_VOIDS",
            "FACETED_BREP",
            "SHELL_BASED_SURFACE_MODEL",
        ] {
            tree.loose.extend(file.all(kind).map(|s| s.0));
        }
        let roots = tree.roots.clone();
        let mut made = HashMap::new();
        for r in roots {
            if let Some(n) = self.part(&mut doc, &mut tree, &mut made, r, 0) {
                doc.roots.push(n);
            }
        }
        let loose: Vec<u64> = tree.loose.iter().copied().collect();
        for id in loose {
            let inside = |v: &[V]| v.get(1).is_some_and(|i| i.refs().any(|i| i == id));
            let shape = (file.records.iter()).find(|(_, r)| {
                r.iter()
                    .any(|(k, v)| k.ends_with("REPRESENTATION") && inside(v))
            });
            let units = self.units(shape.map_or(0, |s| *s.0));
            if let Some(b) = self.body(id, units) {
                doc.meshes.push(b.mesh);
                doc.nodes
                    .push(node(&b.name, Some(doc.meshes.len() - 1), DMat4::IDENTITY));
                doc.roots.push(doc.nodes.len() - 1);
            }
        }
        for c in &self.materials {
            let [r, g, b, a] = *c;
            doc.materials.push(GMaterial {
                name: None,
                base_color: [r, g, b, a],
                metallic: 0.0,
                roughness: 0.5,
                emissive: [0.0; 3],
                alpha_cutoff: None,
                alpha_blend: a < 1.0,
                attenuation: None,
                transmission: 0.0,
                ior: 1.5,
                finish: Finish::default(),
                double_sided: true,
                textures: Vec::new(),
                place: UvPlace::default(),
            });
        }
        doc
    }

    fn part(
        &mut self,
        doc: &mut Document,
        tree: &mut Tree,
        made: &mut HashMap<u64, Vec<(String, usize)>>,
        product: u64,
        deep: usize,
    ) -> Option<usize> {
        if deep > DEEP || doc.nodes.len() > MOST {
            return None;
        }
        if !made.contains_key(&product) {
            let mut all = Vec::new();
            for shape in tree.shapes.get(&product).cloned().unwrap_or_default() {
                let units = self.units(shape);
                for item in tree.items(self.file, shape) {
                    if !tree.loose.remove(&item) && made.values().flatten().count() > MOST {
                        continue;
                    }
                    if let Some(b) = self.body(item, units) {
                        doc.meshes.push(b.mesh);
                        all.push((b.name, doc.meshes.len() - 1));
                    }
                }
            }
            made.insert(product, all);
        }
        let bodies = made[&product].clone();
        let name = tree.name(self.file, product);
        let mut children = Vec::new();
        let only = if let [(_, m)] = &bodies[..] {
            Some(*m)
        } else {
            None
        };
        if only.is_none() {
            for (k, (own, m)) in bodies.iter().enumerate() {
                let own = if own.is_empty() {
                    format!("{name} {}", k + 1)
                } else {
                    own.clone()
                };
                doc.nodes.push(node(&own, Some(*m), DMat4::IDENTITY));
                children.push(doc.nodes.len() - 1);
            }
        }
        for c in tree.children.get(&product).cloned().unwrap_or_default() {
            let Some(n) = self.part(doc, tree, made, c.product, deep + 1) else {
                continue;
            };
            let place = self.place(tree, &c).unwrap_or(DMat4::IDENTITY);
            let named = doc.nodes[n].name.take().filter(|n| !n.is_empty());
            let moved = node(&named.unwrap_or(c.name), None, place);
            let n = &mut doc.nodes[n];
            n.name = moved.name;
            (n.translation, n.rotation, n.scale) = (moved.translation, moved.rotation, moved.scale);
            children.push(doc.nodes.len() - 1);
        }
        if only.is_none() && children.is_empty() {
            return None;
        }
        let mut n = node(&name, only, DMat4::IDENTITY);
        n.children = children;
        doc.nodes.push(n);
        Some(doc.nodes.len() - 1)
    }

    /// Where a part sits in the one it belongs to, in metres and with Y up.
    fn place(&self, tree: &Tree, c: &Child) -> Option<DMat4> {
        let (from, to, how) = tree.places.get(&c.link)?;
        let own = tree.shapes.get(&c.product).is_some_and(|s| s.contains(to));
        let v = self.file.part(*how, "ITEM_DEFINED_TRANSFORMATION")?;
        let (mut a, mut b) = (v.get(2)?.id()?, v.get(3)?.id()?);
        let (mut of_a, mut of_b) = (*from, *to);
        // Some programs name the larger one first.
        if own && !tree.shapes[&c.product].contains(from) {
            (a, b) = (b, a);
            (of_a, of_b) = (of_b, of_a);
        }
        let matrix = |id: u64, shape: u64| {
            let f = self.frame(id, self.units(shape))?;
            let turn = DMat3::from_cols(upright(f.x), upright(f.y), upright(f.z));
            Some(DMat4::from_mat3_translation(turn, upright(f.o)))
        };
        // Frames of parts that lie with Y up: both turned the same way.
        Some(matrix(b, of_b)? * matrix(a, of_a)?.inverse())
    }
}

fn node(name: &str, mesh: Option<usize>, place: DMat4) -> GNode {
    let (scale, rotation, translation) = place.to_scale_rotation_translation();
    let tidy = |v: DVec3| v.map(|x| if x.abs() < 1e-12 { 0.0 } else { x });
    let rotation: DQuat = if (rotation.w.abs() - 1.0).abs() < 1e-14 {
        DQuat::IDENTITY
    } else {
        rotation.normalize()
    };
    GNode {
        name: Some(name.trim().to_owned()).filter(|n| !n.is_empty()),
        mesh,
        translation: tidy(translation).to_array(),
        rotation: rotation.to_array(),
        scale: scale
            .map(|s| if (s - 1.0).abs() < 1e-9 { 1.0 } else { s })
            .to_array(),
        ..GNode::default()
    }
}

/// Gives a mesh the points it uses, with Y up.
fn pack(mesh: &mut Mesh, points: &[DVec3]) {
    let mut number = vec![u32::MAX; points.len()];
    for f in &mut mesh.faces {
        for i in &mut f.indices {
            let n = &mut number[*i as usize];
            if *n == u32::MAX {
                *n = mesh.positions.len() as u32;
                let p = upright(points[*i as usize]);
                mesh.positions.push(p.to_array());
            }
            *i = *n;
        }
    }
}

#[derive(Clone)]
struct Child {
    product: u64,
    name: String,
    /// The record that says it belongs there.
    link: u64,
}

/// What the file says of its products, by the numbers of their definitions.
#[derive(Default)]
struct Tree {
    shapes: HashMap<u64, Vec<u64>>,
    children: HashMap<u64, Vec<Child>>,
    roots: Vec<u64>,
    /// For each link: the two shapes and how the first lies in the second.
    places: HashMap<u64, (u64, u64, u64)>,
    loose: BTreeSet<u64>,
}

impl Tree {
    fn read(file: &File) -> Tree {
        let mut t = Tree::default();
        // Shapes that stand for the same thing.
        let mut same: HashMap<u64, Vec<u64>> = HashMap::new();
        let ties = [
            "SHAPE_REPRESENTATION_RELATIONSHIP",
            "REPRESENTATION_RELATIONSHIP",
        ];
        for (id, v) in ties.iter().flat_map(|k| file.all(k)) {
            if file.is(id, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") {
                continue;
            }
            let pair = (v.get(2).and_then(V::id), v.get(3).and_then(V::id));
            if let (Some(a), Some(b)) = pair {
                same.entry(a).or_default().push(b);
                same.entry(b).or_default().push(a);
            }
        }
        let definition = |id: u64| file.part(id, "PRODUCT_DEFINITION_SHAPE")?.get(2)?.id();
        for (_, v) in file.all("SHAPE_DEFINITION_REPRESENTATION") {
            let of = v.first().and_then(V::id).and_then(definition);
            let (Some(of), Some(shape)) = (of, v.get(1).and_then(V::id)) else {
                continue;
            };
            if !file.is(of, "PRODUCT_DEFINITION") {
                continue;
            }
            let all = t.shapes.entry(of).or_default();
            let mut next = vec![shape];
            while let Some(s) = next.pop() {
                if !all.contains(&s) {
                    all.push(s);
                    next.extend(same.get(&s).into_iter().flatten());
                }
            }
        }
        let mut below = BTreeSet::new();
        for (id, v) in file.all("NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
            let pair = (v.get(3).and_then(V::id), v.get(4).and_then(V::id));
            if let (Some(a), Some(b)) = pair {
                let name = v.get(1).map_or("", V::text).to_owned();
                let child = Child {
                    product: b,
                    name,
                    link: id,
                };
                t.children.entry(a).or_default().push(child);
                below.insert(b);
            }
        }
        for (_, v) in file.all("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
            let link = v.get(1).and_then(V::id).and_then(definition);
            let (Some(how), Some(link)) = (v.first().and_then(V::id), link) else {
                continue;
            };
            let r = (file.part(how, "REPRESENTATION_RELATIONSHIP"))
                .and_then(|r| Some((r.get(2)?.id()?, r.get(3)?.id()?)));
            let by = file.part(how, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION");
            let by = by.and_then(|b| b.first()?.id());
            if let (Some((a, b)), Some(by)) = (r, by) {
                t.places.insert(link, (a, b, by));
            }
        }
        t.roots = (file.all("PRODUCT_DEFINITION").map(|p| p.0))
            .filter(|p| !below.contains(p))
            .collect();
        t
    }

    /// Solids and surfaces of a shape.
    fn items(&self, file: &File, shape: u64) -> Vec<u64> {
        let items = file.records.get(&shape).and_then(|r| {
            (r.iter()).find_map(|(_, v)| v.get(1).map(|v| v.refs().collect::<Vec<u64>>()))
        });
        items.unwrap_or_default()
    }

    fn name(&self, file: &File, product: u64) -> String {
        let found = || {
            let (_, d) = file.first(product)?;
            let (_, f) = file.first(d.get(2)?.id()?)?;
            let p = file.part(f.get(2)?.id()?, "PRODUCT")?;
            let named = [p.get(1)?.text().trim(), p.first()?.text().trim()];
            named.into_iter().find(|n| !n.is_empty()).map(str::to_owned)
        };
        found().unwrap_or_else(|| "part".to_owned())
    }
}
