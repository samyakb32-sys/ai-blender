//! Nodes that give numbers.

use super::super::chaos;
use super::super::file::At;
use super::super::mesh::edge;
use super::super::pattern;
use super::geo::{of3, steps, vec, Geo, On, Part, MATERIAL, RADIUS, SMOOTH, TILT, V};
use super::solids::Finder;
use super::*;
use glam::{DMat3, DVec2};
use std::collections::BTreeMap;

/// Numbers that stay what they are, as a file of whole numbers would hash them.
fn chance(k: &[i64]) -> f64 {
    chaos::random_whole(&k.iter().map(|v| *v as i32 as u32).collect::<Vec<_>>())
}

fn col(v: impl Iterator<Item = V>) -> Col {
    Rc::new(v.collect())
}

/// Each from what comes in at the same place.
fn each<const N: usize>(of: [Col; N], f: impl Fn([V; N]) -> V) -> Col {
    let n = of.iter().map(|c| c.len()).max().unwrap_or(1);
    let n = if of.iter().any(|c| c.is_empty()) {
        0
    } else {
        n
    };
    let all = (0..n).map(|i| {
        let v = f(std::array::from_fn(|k| at(&of[k], i)));
        if v.is_finite() {
            v
        } else {
            V::ZERO
        }
    });
    Rc::new(all.collect())
}

fn axis(i: i64) -> DVec3 {
    [DVec3::X, DVec3::Y, DVec3::Z][i.clamp(0, 2) as usize]
}

/// Turns something on so that its axis points along `to`, by `much` of the way.
fn aligned(q: DQuat, own: i64, pivot: i64, to: DVec3, much: f64) -> DQuat {
    let (to, own) = (to.normalize_or_zero(), axis(own));
    if to == DVec3::ZERO {
        return q;
    }
    let now = q * own;
    if pivot == 0 {
        let mut round = now.cross(to);
        if round.length() < 1e-6 {
            // Opposite: about any other axis.
            round = now.cross(DVec3::X);
            if round.length() < 1e-6 {
                round = now.cross(DVec3::Y);
            }
        }
        let by = now.angle_between(to) * much;
        return DQuat::from_axis_angle(round.normalize(), by) * q;
    }
    let about = axis(pivot - 1);
    if about == own {
        return q;
    }
    let here = q.inverse() * to;
    let flat = here.reject_from_normalized(about);
    if flat.length() < 1e-9 {
        return q;
    }
    let by = own.cross(flat).dot(about).atan2(own.dot(flat));
    q * DQuat::from_axis_angle(about, by * much)
}

fn compared(op: i64, a: f64, b: f64, near: f64) -> bool {
    match op {
        0 => a < b,
        1 => a <= b,
        2 => a > b,
        3 => a >= b,
        4 => (a - b).abs() <= near,
        5 => (a - b).abs() > near,
        6 => a > b,
        _ => a < b,
    }
}

fn whole(op: i64, a: i64, b: i64, c: i64) -> i64 {
    fn gcd(a: i64, b: i64) -> i64 {
        if b == 0 {
            a.abs()
        } else {
            gcd(b, a % b)
        }
    }
    let over = |f: fn(f64) -> f64| {
        if b == 0 {
            0
        } else {
            f(a as f64 / b as f64) as i64
        }
    };
    let v = match op {
        0 => a.saturating_add(b),
        1 => a.saturating_sub(b),
        2 => a.saturating_mul(b),
        3 => over(f64::trunc),
        4 => a.saturating_mul(b).saturating_add(c),
        5 => (a as f64).powf(b as f64) as i64,
        6 if b != 0 => a.rem_euclid(b) + if b < 0 && a.rem_euclid(b) != 0 { b } else { 0 },
        7 => a.abs(),
        8 => a.min(b),
        9 => a.max(b),
        10 => gcd(a, b),
        11 if a != 0 && b != 0 => (a / gcd(a, b)).saturating_mul(b).abs(),
        12 => -a,
        13 => a.signum(),
        14 => over(f64::floor),
        15 => over(f64::ceil),
        16 => over(f64::round),
        17 if b != 0 => a % b,
        _ => 0,
    };
    i64::from(v.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
}

/// For each group, its members.
fn groups(of: &[V], n: usize) -> Vec<Vec<usize>> {
    let mut all: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        all.entry(at(of, i).x as i64).or_default().push(i);
    }
    all.into_values().collect()
}

fn middle(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    match n {
        0 => 0.0,
        _ if n % 2 == 1 => v[n / 2],
        _ => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    }
}

/// Says something about many numbers.
fn told(what: &str, v: &[V]) -> V {
    let n = v.len() as f64;
    if v.is_empty() {
        return V::ZERO;
    }
    let sum: V = v.iter().sum();
    let low = || v.iter().fold(V::INFINITY, |a, b| a.min(*b));
    let high = || v.iter().fold(V::NEG_INFINITY, |a, b| a.max(*b));
    let spread = || {
        let m = sum / n;
        v.iter().map(|v| (*v - m) * (*v - m)).sum::<V>() / n
    };
    match what {
        "Mean" => sum / n,
        "Sum" | "Total" => sum,
        "Min" => low(),
        "Max" => high(),
        "Range" => high() - low(),
        "Variance" => spread(),
        "Standard Deviation" => V::from_array(spread().to_array().map(f64::sqrt)),
        _ => V::from_array([0, 1, 2, 3].map(|k| {
            let mut one: Vec<f64> = v.iter().map(|v| v[k]).collect();
            middle(&mut one)
        })),
    }
}

/// How far along its line each point is, and how long each line is.
pub fn along(g: &Geo) -> (Vec<f64>, Vec<f64>) {
    let l = &g.lines;
    let (mut far, mut long) = (vec![0.0; l.p.len()], Vec::new());
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        let mut sum = 0.0;
        for (p, q) in steps((a, b), l.closed[i]) {
            sum += l.p[p].distance(l.p[q]);
            if q > p {
                far[q] = sum;
            }
        }
        long.push(sum);
    }
    (far, long)
}

impl<'a> Maker<'a, '_> {
    fn index(&mut self, c: &Ctx) -> Col {
        col((0..c.n).map(|i| V::splat(i as f64)))
    }

    /// The number a point keeps, or its place in the row.
    fn own_id(&mut self, c: &Ctx) -> Col {
        match self.attr(c, "id") {
            Some(v) => v,
            None => self.index(c),
        }
    }

    pub(super) fn places(&mut self, c: &Ctx) -> Col {
        let g = &c.geo;
        let p: Vec<V> = match c.part {
            Part::Net => g.net.p.iter().map(|p| of3(*p)).collect(),
            Part::Lines => g.lines.p.iter().map(|p| of3(*p)).collect(),
            Part::Cloud => g.cloud.p.iter().map(|p| of3(*p)).collect(),
            Part::Copies => return col(g.copies.of.iter().map(|o| o.1.w_axis)),
        };
        if c.on == On::Point {
            return Rc::new(p);
        }
        Rc::new(g.carried(c.part, &p, On::Point, c.on, false))
    }

    fn normal(&mut self, c: &Ctx, smooth: bool) -> Col {
        let g = &c.geo;
        match c.part {
            Part::Net => {
                let n = if c.on == On::Corner && !smooth {
                    let f = g.net.normals(On::Face).into_iter().map(of3);
                    return Rc::new(g.net.carried(&f.collect::<Vec<_>>(), On::Face, c.on, false));
                } else {
                    g.net.normals(c.on)
                };
                col(n.into_iter().map(of3))
            }
            Part::Lines => {
                let n: Vec<V> = g.lines.ways().1.into_iter().map(of3).collect();
                Rc::new(g.carried(c.part, &n, On::Point, c.on, false))
            }
            _ => Rc::new(vec![of3(DVec3::Z)]),
        }
    }

    /// Values for every point, edge, face and so on of a shape.
    pub(super) fn on(
        &mut self,
        n: &Node<'a>,
        name: &str,
        geo: &Rc<Geo>,
        part: Part,
        on: On,
    ) -> Col {
        let c = self.ctx(geo, part, on);
        let v = self.get(n, name, &c);
        self.done(&c);
        v
    }

    /// The part of a shape that values are asked of: its mesh, or what else there is.
    pub(super) fn part(geo: &Geo, on: On) -> Part {
        match on {
            On::Copy => Part::Copies,
            On::Curve => Part::Lines,
            On::Edge | On::Face | On::Corner => Part::Net,
            On::Point => [Part::Net, Part::Cloud, Part::Lines]
                .into_iter()
                .find(|p| geo.main(*p) > 0)
                .unwrap_or(Part::Net),
        }
    }

    pub(super) fn field(&mut self, n: &Node<'a>, out: &At<'a>, c: &Ctx) -> Col {
        let kind = n.at.s("idname");
        let name = out.s("name");
        let kind = kind
            .strip_prefix("GeometryNode")
            .or(kind.strip_prefix("FunctionNode"))
            .unwrap_or(&kind)
            .to_owned();
        if kind.starts_with("ShaderNode") {
            return self.woven(n, out, c);
        }
        if let Some(v) = self.told_by(n, &kind, &name, c) {
            return v;
        }
        if let Some(v) = self.by_words(n, &kind, &name) {
            return v;
        }
        if let Some(v) = self.by_matrix(n, &kind, &name, c) {
            return v;
        }
        if let Some(v) = self.reckoned(n, &kind, &name, out, c) {
            return v;
        }
        if let Some(v) = self.asked(n, &kind, &name, out, c) {
            return v;
        }
        // What a node that makes a shape has left on it. It may lie on a line that became a mesh.
        // Values that are kept may share a name.
        let by_id = matches!(&*kind, "CaptureAttribute" | "ForeachGeometryElementOutput");
        let id = if by_id { out.s("identifier") } else { name };
        let mark = Self::mark(n, &id);
        if n.at.list("outputs").iter().any(|s| s.n("type") == GEOMETRY) {
            if c.id != 0 && self.attr(c, &mark).is_none() {
                // Where it leads to something else than this shape it has still to be made.
                let first = n.at.list("outputs");
                let first = first.iter().find(|s| s.n("type") == GEOMETRY);
                if let Some(s) = first {
                    let from = Source::Made(n.clone(), *s);
                    self.shaped(from);
                }
            }
            return self
                .attr(c, &mark)
                .unwrap_or_else(|| Rc::new(vec![V::ZERO]));
        }
        self.unknown(n);
        Rc::new(vec![V::ZERO])
    }

    /// Nodes that materials have as well.
    fn woven(&mut self, n: &Node<'a>, out: &At<'a>, c: &Ctx) -> Col {
        let kind = n.at.s("idname");
        let mut given: HashMap<usize, pattern::Given> = HashMap::new();
        let mut cols = Vec::new();
        for s in n.at.list("inputs") {
            if s.n("flag") & 8 != 0 {
                continue;
            }
            let free = kind.starts_with("ShaderNodeTex") && s.s("name") == "Vector";
            let v = match free && !n.sc.tree.links.contains_key(&s.id()) {
                true => self.places(c),
                false => self.col(&s, &n.sc, c),
            };
            if let [one] = v[..] {
                given.insert(s.id(), pattern::Given::Is(vec(one)));
            } else {
                given.insert(s.id(), pattern::Given::Column(cols.len()));
                cols.push(v);
            }
        }
        let (program, step, notes) = pattern::alone(&n.sc.tree, &n.at, out, given);
        for note in notes {
            self.note(note);
        }
        let color = out.n("type") == COLOR;
        let end = |v: DVec3| {
            if color {
                v.extend(1.0)
            } else {
                v.extend(v.x)
            }
        };
        if let Some(v) = program.always(step) {
            return Rc::new(vec![end(v)]);
        }
        let n = cols.iter().map(|c| c.len()).min().unwrap_or(1);
        let plain: Vec<&[V]> = cols.iter().map(|c| &c[..]).collect();
        let blocks = n.div_ceil(512);
        let made = engine3d_geometry::par::map(blocks, |b| {
            let (mut room, mut now) = (Vec::new(), vec![DVec3::ZERO; plain.len()]);
            let one = |i: usize| {
                for (v, c) in now.iter_mut().zip(&plain) {
                    *v = vec(c[i]);
                }
                program.given(&now, &mut room);
                end(room[step])
            };
            (b * 512..((b + 1) * 512).min(n))
                .map(one)
                .collect::<Vec<_>>()
        });
        Rc::new(made.concat())
    }

    /// What is so about a place of the shape.
    fn told_by(&mut self, n: &Node<'a>, kind: &str, out: &str, c: &Ctx) -> Option<Col> {
        let net = c.part == Part::Net;
        let g = c.geo.clone();
        let zero = || Rc::new(vec![V::ZERO]);
        let on = |v: Vec<V>, from: On| Rc::new(g.net.carried(&v, from, c.on, false));
        let line = |v: Vec<V>, from: On| Rc::new(g.lines.carried(&v, from, c.on, false));
        let number = |v: f64| V::splat(v);
        Some(match kind {
            "InputPosition" => self.places(c),
            "InputNormal" => self.normal(c, out != "True Normal"),
            "InputIndex" => self.index(c),
            "InputID" => self.own_id(c),
            "InputRadius" => match self.attr(c, RADIUS) {
                Some(v) => v,
                None => Rc::new(vec![V::ONE]),
            },
            "InputMaterialIndex" => self.attr(c, MATERIAL).unwrap_or_else(zero),
            "InputShadeSmooth" => self.attr(c, SMOOTH).unwrap_or_else(zero),
            "InputEdgeSmooth" => Rc::new(vec![V::ONE]),
            "InputCurveTilt" => self.attr(c, TILT).unwrap_or_else(zero),
            "InputTangent" => match c.part {
                Part::Lines => line(g.lines.ways().0.into_iter().map(of3).collect(), On::Point),
                _ => zero(),
            },
            "InputSplineCyclic" => {
                line(g.lines.closed.iter().map(|b| bit(*b)).collect(), On::Curve)
            }
            "InputSplineResolution" => Rc::new(vec![number(12.0)]),
            "InputNamedAttribute" => {
                let name = self.text(n, "Name");
                let v = self.attr(c, &name).or_else(|| match &*name {
                    "position" => Some(self.places(c)),
                    "sharp_face" => self.attr(c, SMOOTH).map(|v| each([v], |[v]| V::ONE - v)),
                    "Color" | "Col" | "Attribute" => self.attr(c, COLOR_OF),
                    "UVMap" | "UVTex" => self.attr(c, super::geo::UV),
                    _ => None,
                });
                match out {
                    "Exists" => Rc::new(vec![bit(v.is_some())]),
                    _ => {
                        if v.is_none() && c.n > 0 && c.id != 0 {
                            self.note(format!("there are no values named '{name}'"));
                        }
                        v.unwrap_or_else(zero)
                    }
                }
            }
            "InputInstanceRotation" => col(g.copies.of.iter().map(|o| {
                let (_, q, _) = o.1.to_scale_rotation_translation();
                V::from(q)
            }))
            .then_kind(n, out),
            "InputInstanceScale" => {
                let size = |m: &glam::DMat4| m.to_scale_rotation_translation().0;
                col(g.copies.of.iter().map(|o| of3(size(&o.1))))
            }
            "InputSceneTime" => {
                let f = self.others.frame();
                let v = if out == "Seconds" {
                    f / self.others.fps()
                } else {
                    f
                };
                Rc::new(vec![number(v)])
            }
            "IsViewport" => zero(),
            "InputMeshEdgeVertices" if net => {
                let (e, _) = g.net.edges();
                let of = |e: &super::super::mesh::Edge| match out {
                    "Vertex Index 1" => number(e.0.into()),
                    "Vertex Index 2" => number(e.1.into()),
                    "Position 1" => of3(g.net.p[e.0 as usize]),
                    _ => of3(g.net.p[e.1 as usize]),
                };
                on(e.iter().map(of).collect(), On::Edge)
            }
            "InputMeshEdgeNeighbors" if net => {
                let (e, at) = g.net.edges();
                let mut v = vec![V::ZERO; e.len()];
                for f in &g.net.faces {
                    for (k, a) in f.iter().enumerate() {
                        let e = super::super::mesh::edge(*a, f[(k + 1) % f.len()]);
                        v[at[&e] as usize] += V::ONE;
                    }
                }
                on(v, On::Edge)
            }
            "InputMeshEdgeAngle" if net => {
                let (e, at) = g.net.edges();
                let normals = g.net.normals(On::Face);
                let mut two = vec![[usize::MAX; 2]; e.len()];
                for (i, f) in g.net.faces.iter().enumerate() {
                    for (k, a) in f.iter().enumerate() {
                        let e = super::super::mesh::edge(*a, f[(k + 1) % f.len()]);
                        let t = &mut two[at[&e] as usize];
                        t[usize::from(t[0] != usize::MAX)] = i;
                    }
                }
                let v = two.iter().map(|[a, b]| {
                    if *b == usize::MAX {
                        return V::ZERO;
                    }
                    let by = normals[*a].angle_between(normals[*b]);
                    let over = g.net.middle(&g.net.faces[*b]) - g.net.middle(&g.net.faces[*a]);
                    let hollow = out.starts_with("Signed") && over.dot(normals[*a]) > 0.0;
                    number(if hollow { -by } else { by })
                });
                on(v.collect(), On::Edge)
            }
            "InputMeshFaceArea" if net => {
                let v = g.net.faces.iter().map(|f| number(g.net.wide(f).length()));
                on(v.collect(), On::Face)
            }
            "InputMeshFaceNeighbors" if net => {
                let v = match out {
                    "Vertex Count" => g.net.faces.iter().map(|f| number(f.len() as f64)).collect(),
                    _ => {
                        let mut many: HashMap<_, Vec<usize>> = HashMap::new();
                        for (i, f) in g.net.faces.iter().enumerate() {
                            for (k, a) in f.iter().enumerate() {
                                let e = super::super::mesh::edge(*a, f[(k + 1) % f.len()]);
                                many.entry(e).or_default().push(i);
                            }
                        }
                        let mut v = vec![V::ZERO; g.net.faces.len()];
                        for f in many.values() {
                            f.iter().for_each(|i| v[*i] += number(f.len() as f64 - 1.0));
                        }
                        v
                    }
                };
                on(v, On::Face)
            }
            "InputMeshFaceIsPlanar" if net => {
                let near = self.get(n, "Threshold", c);
                let v = g.net.faces.iter().enumerate().map(|(i, f)| {
                    let (m, w) = (g.net.middle(f), g.net.wide(f).normalize_or_zero());
                    let off = |p: &u32| (g.net.p[*p as usize] - m).dot(w);
                    let low = f.iter().map(off).fold(f64::MAX, f64::min);
                    let high = f.iter().map(off).fold(f64::MIN, f64::max);
                    bit(high - low <= at(&near, i).x)
                });
                Rc::new(g.net.carried(&v.collect::<Vec<_>>(), On::Face, c.on, true))
            }
            "InputMeshVertexNeighbors" if net => {
                let mut v = vec![V::ZERO; g.net.p.len()];
                if out == "Vertex Count" {
                    for e in g.net.edges().0 {
                        v[e.0 as usize] += V::ONE;
                        v[e.1 as usize] += V::ONE;
                    }
                } else {
                    let all = g.net.faces.iter().flatten();
                    all.for_each(|p| v[*p as usize] += V::ONE);
                }
                on(v, On::Point)
            }
            "InputMeshIsland" if net => {
                let (of, many) = super::solids::islands(&g.net);
                match out {
                    "Island Count" => Rc::new(vec![number(many as f64)]),
                    _ => on(of.iter().map(|i| number(*i as f64)).collect(), On::Point),
                }
            }
            "SplineParameter" => {
                let (far, long) = along(&g);
                let l = &g.lines;
                if c.on == On::Curve {
                    let sum: f64 = long.iter().sum();
                    let mut before = 0.0;
                    let v = long.iter().enumerate().map(|(i, d)| {
                        before += d;
                        number(match out {
                            "Factor" if sum > 0.0 => (before - d) / sum,
                            "Length" => before - d,
                            "Index" => i as f64,
                            _ => 0.0,
                        })
                    });
                    return Some(Rc::new(v.collect()));
                }
                let mut v = vec![V::ZERO; l.p.len()];
                for (i, (a, b)) in l.spans().into_iter().enumerate() {
                    for k in a..b {
                        v[k] = number(match out {
                            "Factor" if long[i] > 0.0 => far[k] / long[i],
                            "Factor" => 0.0,
                            "Length" => far[k],
                            _ => (k - a) as f64,
                        });
                    }
                }
                Rc::new(v)
            }
            "SplineLength" => {
                let v = match out {
                    "Length" => along(&g).1.into_iter().map(number).collect(),
                    _ => g.lines.n.iter().map(|n| number(*n as f64)).collect(),
                };
                line(v, On::Curve)
            }
            "CurveEndpointSelection" => {
                let on = self.ctx(&g, Part::Lines, On::Curve);
                let (a, b) = (self.get(n, "Start Size", &on), self.get(n, "End Size", &on));
                self.done(&on);
                let mut v = Vec::new();
                for (i, n) in g.lines.n.iter().enumerate() {
                    let (a, b) = (at(&a, i).x as usize, at(&b, i).x as usize);
                    v.extend((0..*n).map(|k| bit(k < a || k + b >= *n)));
                }
                Rc::new(g.carried(Part::Lines, &v, On::Point, c.on, true))
            }
            "CurveOfPoint" => {
                let i = self.get_or(n, "Point Index", c, |me| me.index(c));
                let spans = g.lines.spans();
                each([i], |[i]| {
                    let i = i.x.max(0.0) as usize;
                    let k = spans.partition_point(|s| s.1 <= i);
                    number(match out {
                        "Curve Index" => k as f64,
                        _ => i as f64 - spans.get(k).map_or(0.0, |s| s.0 as f64),
                    })
                })
            }
            "MaterialSelection" => {
                let m = self.get_thing(n, "Material").map(|m| Self::place(&m));
                let of = self.attr(c, MATERIAL).unwrap_or_else(zero);
                each([of], |[i]| {
                    let own = g.materials.get(i.x.max(0.0) as usize).copied().flatten();
                    bit(own == m)
                })
            }
            "InputMeshEdgeVertices"
            | "InputMeshEdgeNeighbors"
            | "InputMeshEdgeAngle"
            | "InputMeshFaceArea"
            | "InputMeshFaceNeighbors"
            | "InputMeshFaceIsPlanar"
            | "InputMeshVertexNeighbors"
            | "InputMeshIsland" => zero(),
            _ => return None,
        })
    }

    /// Plain reckoning.
    fn reckoned(
        &mut self,
        n: &Node<'a>,
        kind: &str,
        out: &str,
        sock: &At<'a>,
        c: &Ctx,
    ) -> Option<Col> {
        macro_rules! get {
            ($name:expr) => {
                self.get(n, $name, c)
            };
        }
        let store = n.at.go("storage");
        let one = |v: V| Rc::new(vec![v]);
        let op = n.at.n("custom1");
        Some(match kind {
            "InputBool" => one(bit(Self::setting(n, "boolean") != 0)),
            "InputInt" => one(V::splat(Self::setting(n, "integer") as f64)),
            "InputVector" | "InputIntVector" => one(of3(
                store.map_or(DVec3::ZERO, |s| DVec3::from_array(s.v("vector")))
            )),
            "InputColor" => one(store.map_or(V::ONE, |s| V::from_array(s.v("color")))),
            "InputRotation" => {
                let v = store.map_or(DVec3::ZERO, |s| DVec3::from_array(s.v("rotation_euler")));
                one(euler(v).into())
            }
            "RandomValue" => {
                let id = self.get_or(n, "ID", c, |me| match c.id {
                    0 => Rc::new(vec![V::ZERO]),
                    _ => me.own_id(c),
                });
                let seed = get!("Seed");
                let whole = |v: V| v.x as i64;
                match Self::setting(n, "data_type") {
                    11 => each([get!("Min"), get!("Max"), id, seed], |[a, b, i, s]| {
                        if n.at.version() >= 500 {
                            let k = [whole(i), whole(s)].map(|v| v as i32 as u32);
                            let many = (b.x - a.x).abs() as u64 + 1;
                            let r = u64::from(chaos::hash(&k)) % many;
                            return V::splat(a.x.min(b.x) + r as f64);
                        }
                        let r = chance(&[whole(i), whole(s)]);
                        V::splat((r * (b.x - a.x + 1.0) + a.x).floor().min(b.x.max(a.x)))
                    }),
                    50 => each([get!("Probability"), id, seed], |[p, i, s]| {
                        bit(chance(&[whole(i), whole(s)]) <= p.x)
                    }),
                    48 => each([get!("Min"), get!("Max"), id, seed], |[a, b, i, s]| {
                        let r = [0, 1, 2].map(|k| chance(&[whole(s), whole(i), k]));
                        of3(vec(a) + (vec(b) - vec(a)) * DVec3::from_array(r))
                    }),
                    _ => each([get!("Min"), get!("Max"), id, seed], |[a, b, i, s]| {
                        V::splat(a.x + (b.x - a.x) * chance(&[whole(s), whole(i)]))
                    }),
                }
            }
            "HashValue" => {
                let v = get!("Value");
                let kind = input(&n.at, "Value").map_or(WHOLE, |s| s.n("type"));
                each([v, get!("Seed")], |[v, s]| {
                    let b = |v: f64| (v as f32).to_bits();
                    let first = match kind {
                        WHOLE | YES => chaos::hash(&[v.x as i64 as u32]),
                        VECTOR => chaos::hash(&[b(v.x), b(v.y), b(v.z)]),
                        NUMBER => chaos::hash(&[b(v.x)]),
                        _ => chaos::hash(&[b(v.x), b(v.y), b(v.z), b(v.w)]),
                    };
                    V::splat(f64::from(chaos::hash(&[first, s.x as i64 as u32]) as i32))
                })
            }
            "Compare" => {
                let s = store?;
                let (op, how, of) = (s.n("operation"), s.n("mode"), s.n("data_type"));
                let (a, b) = (get!("A"), get!("B"));
                let near = match input(&n.at, "Epsilon") {
                    Some(s) => self.col(&s, &n.sc, c),
                    None => one(V::ZERO),
                };
                let (third, angle) = match of == VECTOR {
                    true => (get!("C"), get!("Angle")),
                    false => (one(V::ZERO), one(V::ZERO)),
                };
                each([a, b, near, third, angle], |[a, b, e, c, angle]| {
                    let e = e.x;
                    bit(match of {
                        VECTOR => {
                            let (a, b) = (vec(a), vec(b));
                            match how {
                                1 => compared(op, a.length(), b.length(), e),
                                2 => compared(op, a.element_sum() / 3.0, b.element_sum() / 3.0, e),
                                3 => compared(op, a.dot(b), c.x, e),
                                4 => compared(op, a.angle_between(b), angle.x, e),
                                _ if op == 5 => (0..3).any(|k| compared(op, a[k], b[k], e)),
                                _ => (0..3).all(|k| compared(op, a[k], b[k], e)),
                            }
                        }
                        COLOR if op > 5 => {
                            let l = |v: V| turned_into(v, COLOR, NUMBER).x;
                            compared(op, l(a), l(b), e)
                        }
                        COLOR if op == 5 => (0..3).any(|k| compared(op, a[k], b[k], e)),
                        COLOR => (0..3).all(|k| compared(op, a[k], b[k], e)),
                        TURN => {
                            compared(op, 2.0 * turn(a).dot(turn(b)).abs().min(1.0).acos(), 0.0, e)
                        }
                        _ => compared(op, a.x, b.x, e),
                    })
                })
            }
            "BooleanMath" => {
                let two = (op != 2).then(|| get!("Boolean_001"));
                let two = two.unwrap_or_else(|| one(V::ZERO));
                each([get!("Boolean"), two], |[a, b]| {
                    let (a, b) = (yes(a), yes(b));
                    bit(match op {
                        0 => a && b,
                        1 => a || b,
                        2 => !a,
                        3 => !(a && b),
                        4 => !(a || b),
                        5 => a == b,
                        6 => a != b,
                        7 => !a || b,
                        _ => a && !b,
                    })
                })
            }
            "IntegerMath" => {
                let all = [get!("Value"), get!("Value_001"), get!("Value_002")];
                each(all, |[a, b, c]| {
                    V::splat(whole(op, a.x as i64, b.x as i64, c.x as i64) as f64)
                })
            }
            "FloatToInt" => each([get!("Float")], |[v]| {
                V::splat(match op {
                    0 => v.x.round(),
                    1 => v.x.floor(),
                    2 => v.x.ceil(),
                    _ => v.x.trunc(),
                })
            }),
            "GetVectorComponent" => each([get!("Vector"), get!("Index")], |[v, i]| {
                V::splat(v[(i.x.max(0.0) as usize).min(2)])
            }),
            "CombineColor" => {
                let all = [get!("Red"), get!("Green"), get!("Blue"), get!("Alpha")];
                let how = Self::setting(n, "mode");
                each(all, |[r, g, b, a]| {
                    pattern::color_from(how, DVec3::new(r.x, g.x, b.x)).extend(a.x)
                })
            }
            "SeparateColor" => {
                let how = Self::setting(n, "mode");
                let which = match &*sock.s("identifier") {
                    "Red" => 0,
                    "Green" => 1,
                    "Blue" => 2,
                    _ => 3,
                };
                each([get!("Color")], |[c]| {
                    V::splat(match which {
                        3 => c.w,
                        k => pattern::color_to(how, vec(c))[k],
                    })
                })
            }
            "EulerToRotation" => get!("Euler").map(|v| euler(vec(v)).into()),
            "RotationToEuler" => get!("Rotation").map(|v| of3(to_euler(turn(v)))),
            "AxisAngleToRotation" => each([get!("Axis"), get!("Angle")], |[a, by]| {
                let a = vec(a).normalize_or(DVec3::Z);
                DQuat::from_axis_angle(a, by.x).into()
            }),
            "AxesToRotation" => {
                let (first, second) = (n.at.n("custom1"), n.at.n("custom2"));
                let all = [get!("Primary Axis"), get!("Secondary Axis")];
                each(all, |[a, b]| {
                    let a = vec(a).normalize_or(axis(first));
                    let b = vec(b).reject_from_normalized(a);
                    let b = b.normalize_or(a.any_orthonormal_vector());
                    let (i, j) = (first.clamp(0, 2) as usize, second.clamp(0, 2) as usize);
                    if i == j {
                        return DQuat::IDENTITY.into();
                    }
                    let mut m = [DVec3::ZERO; 3];
                    (m[i], m[j]) = (a, b);
                    let k = 3 - i - j;
                    m[k] = m[(k + 1) % 3].cross(m[(k + 2) % 3]);
                    DQuat::from_mat3(&DMat3::from_cols(m[0], m[1], m[2])).into()
                })
            }
            "QuaternionToRotation" => {
                let all = [get!("X"), get!("Y"), get!("Z"), get!("W")];
                each(all, |[x, y, z, w]| turn(V::new(x.x, y.x, z.x, w.x)).into())
            }
            "RotationToQuaternion" => {
                let k = "XYZW".find(out).unwrap_or(3);
                get!("Rotation").map(|v| V::splat(V::from(turn(v))[k]))
            }
            "RotationToAxisAngle" => get!("Rotation").map(|v| {
                let (a, by) = turn(v).to_axis_angle();
                if out == "Axis" {
                    of3(a)
                } else {
                    V::splat(by)
                }
            }),
            "InvertRotation" => get!("Rotation").map(|v| turn(v).inverse().into()),
            "RotateRotation" => each([get!("Rotation"), get!("Rotate By")], |[a, b]| {
                let (a, b) = (turn(a), turn(b));
                if op == 1 { a * b } else { b * a }.into()
            }),
            "RotateVector" => each([get!("Vector"), get!("Rotation")], |[v, q]| {
                of3(turn(q) * vec(v))
            }),
            "RotateEuler" => {
                // How it is told, and whether about the axes of the thing.
                let (how, own) = (op, n.at.n("custom2") == 1);
                let by = match how {
                    1 => each([get!("Axis"), get!("Angle")], |[a, by]| {
                        DQuat::from_axis_angle(vec(a).normalize_or(DVec3::Z), by.x).into()
                    }),
                    _ => get!("Rotate By").map(|v| euler(vec(v)).into()),
                };
                each([get!("Rotation"), by], |[a, b]| {
                    let (a, b) = (euler(vec(a)), turn(b));
                    of3(to_euler(if own { a * b } else { b * a }))
                })
            }
            "AlignEulerToVector" | "AlignRotationToVector" => {
                let (own, pivot) = (n.at.n("custom1"), n.at.n("custom2"));
                let plain = kind == "AlignEulerToVector";
                let all = [get!("Rotation"), get!("Factor"), get!("Vector")];
                each(all, |[q, much, to]| {
                    let q = if plain { euler(vec(q)) } else { turn(q) };
                    let q = aligned(q, own, pivot, vec(to), much.x);
                    if plain {
                        of3(to_euler(q))
                    } else {
                        q.into()
                    }
                })
            }
            "Switch" => {
                let s = get!("Switch");
                match s[..] {
                    [v] if yes(v) => get!("True"),
                    [_] => get!("False"),
                    _ => each(
                        [s, get!("False"), get!("True")],
                        |[s, a, b]| {
                            if yes(s) {
                                b
                            } else {
                                a
                            }
                        },
                    ),
                }
            }
            "IndexSwitch" => {
                let i = get!("Index");
                let all = n.at.list("inputs");
                let all = all
                    .iter()
                    .filter(|s| s.s("identifier").starts_with("Item_"));
                let all: Vec<Col> = all
                    .copied()
                    .collect::<Vec<_>>()
                    .iter()
                    .map(|s| self.col(s, &n.sc, c))
                    .collect();
                let many = all.iter().map(|c| c.len()).chain([i.len()]).max();
                let pick = |k: usize| {
                    let i = at(&i, k).x;
                    let own = (i >= 0.0).then(|| all.get(i as usize)).flatten();
                    own.map_or(V::ZERO, |v| at(v, k))
                };
                col((0..many.unwrap_or(1)).map(pick))
            }
            "MenuSwitch" => {
                let m = input(&n.at, "Menu")?;
                let m = format!("Item_{}", self.menu(&m, &n.sc));
                match sock.s("identifier") {
                    s if s.starts_with("Item_") => one(bit(s == m)),
                    _ => get!(&m),
                }
            }
            "ForeachGeometryElementInput" => {
                let id = sock.s("identifier");
                let known = self.each.get(&n.sc.id).and_then(|e| e.get(&*id));
                one(known.copied().unwrap_or(V::ZERO))
            }
            "RepeatInput" => one(V::splat(n.sc.round.as_ref().map_or(0, |r| r.0) as f64)),
            _ => return None,
        })
    }

    /// What has to look at other places, or other shapes.
    fn asked(
        &mut self,
        n: &Node<'a>,
        kind: &str,
        out: &str,
        sock: &At<'a>,
        c: &Ctx,
    ) -> Option<Col> {
        let one = |v: V| Rc::new(vec![v]);
        let zero = || Rc::new(vec![V::ZERO]);
        // The same shape by another of its parts.
        let other = |me: &mut Self, on: i64| {
            let on = On::of(on);
            let part = match (c.part, on) {
                (Part::Lines, On::Point) | (Part::Cloud, On::Point) => c.part,
                (Part::Lines, On::Curve) => c.part,
                (Part::Copies, _) => Part::Copies,
                _ => Self::part(&c.geo, on),
            };
            me.ctx(&c.geo, part, on)
        };
        Some(match kind {
            "FieldAtIndex" => {
                let d = other(self, n.at.n("custom1"));
                let v = self.get(n, "Value", &d);
                self.done(&d);
                let i = self.get(n, "Index", c);
                let (v, many) = (v, d.n);
                each([i], |[i]| match i.x >= 0.0 && (i.x as usize) < many {
                    true => at(&v, i.x as usize),
                    false => V::ZERO,
                })
            }
            "CornersOfFace" | "CornersOfVertex" | "CornersOfEdge" | "EdgesOfVertex" => {
                let g = c.geo.clone();
                let (edges, at) = g.net.edges();
                let mut of: Vec<Vec<u32>> = Vec::new();
                let mut put = |i: u32, v: u32| {
                    of.resize(of.len().max(i as usize + 1), Vec::new());
                    of[i as usize].push(v);
                };
                let mut k = 0;
                for (i, f) in g.net.faces.iter().enumerate() {
                    for (j, a) in f.iter().enumerate() {
                        match kind {
                            "CornersOfFace" => put(i as u32, k),
                            "CornersOfVertex" => put(*a, k),
                            "CornersOfEdge" => put(at[&edge(*a, f[(j + 1) % f.len()])], k),
                            _ => {}
                        }
                        k += 1;
                    }
                }
                if kind == "EdgesOfVertex" {
                    for (i, e) in edges.iter().enumerate() {
                        put(e.0, i as u32);
                        put(e.1, i as u32);
                    }
                }
                let on = if kind == "EdgesOfVertex" {
                    On::Edge
                } else {
                    On::Corner
                };
                let d = self.ctx(&g, Part::Net, on);
                let heavy = self.get(n, "Weights", &d);
                self.done(&d);
                for all in &mut of {
                    let w = |i: &u32| super::at(&heavy, *i as usize).x;
                    all.sort_by(|a, b| w(a).total_cmp(&w(b)));
                }
                let name = format!("{} Index", kind.rsplit("Of").next().unwrap_or(""));
                let which = self.get_or(n, &name, c, |me| me.index(c));
                let nth = self.get(n, "Sort Index", c);
                let total = out == "Total";
                each([which, nth], |[i, k]| {
                    let all = match i.x >= 0.0 {
                        true => of.get(i.x as usize).map_or(&[][..], |v| &v[..]),
                        false => &[],
                    };
                    V::splat(match all.len() {
                        n if total => n as f64,
                        0 => 0.0,
                        n => f64::from(all[(k.x as i64).rem_euclid(n as i64) as usize]),
                    })
                })
            }
            "EdgesOfCorner" | "FaceOfCorner" | "VertexOfCorner" | "OffsetCornerInFace" => {
                let g = c.geo.clone();
                let (_, at) = g.net.edges();
                // Which face, and where in it.
                let faces = g.net.faces.iter().enumerate();
                let all: Vec<(usize, usize)> = faces
                    .flat_map(|(i, f)| (0..f.len()).map(move |j| (i, j)))
                    .collect();
                let which = self.get_or(n, "Corner Index", c, |me| me.index(c));
                let by = self.get(n, "Offset", c);
                each([which, by], |[i, by]| {
                    let Some(&(k, j)) = (i.x >= 0.0).then(|| all.get(i.x as usize)).flatten()
                    else {
                        return V::ZERO;
                    };
                    let f = &g.net.faces[k];
                    let n = f.len();
                    let first = i.x - j as f64;
                    let to = (j as i64 + by.x as i64).rem_euclid(n as i64);
                    V::splat(match (kind, out) {
                        ("EdgesOfCorner", "Next Edge Index") => {
                            f64::from(at[&edge(f[j], f[(j + 1) % n])])
                        }
                        ("EdgesOfCorner", _) => f64::from(at[&edge(f[(j + n - 1) % n], f[j])]),
                        ("FaceOfCorner", "Face Index") => k as f64,
                        ("FaceOfCorner", _) => j as f64,
                        ("VertexOfCorner", _) => f64::from(f[j]),
                        _ => first + to as f64,
                    })
                })
            }
            "FieldOnDomain" => {
                let d = other(self, n.at.n("custom1"));
                let v = self.get(n, "Value", &d);
                self.done(&d);
                if v.len() == 1 || d.part != c.part {
                    return Some(v);
                }
                let bits = sock.n("type") == YES;
                Rc::new(c.geo.carried(c.part, &v, d.on, c.on, bits))
            }
            "AccumulateField" | "FieldAverage" | "FieldMinAndMax" | "FieldVariance" => {
                let d = match kind {
                    "AccumulateField" => other(self, Self::setting(n, "domain")),
                    _ => other(self, n.at.n("custom2")),
                };
                let name = ["Value", "Value Vector", "Value Float", "Value Int"];
                let name = name.iter().find(|k| input(&n.at, k).is_some())?;
                let v = self.get(n, name, &d);
                let g = self.get(n, "Group Index", &d);
                self.done(&d);
                let mut made = vec![V::ZERO; d.n];
                for g in groups(&g, d.n) {
                    if kind == "AccumulateField" && !out.starts_with("Total") {
                        let mut sum = V::ZERO;
                        for i in g {
                            if out.starts_with("Leading") {
                                sum += at(&v, i);
                                made[i] = sum;
                            } else {
                                made[i] = sum;
                                sum += at(&v, i);
                            }
                        }
                        continue;
                    }
                    let all: Vec<V> = g.iter().map(|i| at(&v, *i)).collect();
                    let t = told(out, &all);
                    g.iter().for_each(|i| made[*i] = t);
                }
                if d.on == c.on || d.part != c.part {
                    return Some(Rc::new(made));
                }
                Rc::new(c.geo.carried(c.part, &made, d.on, c.on, false))
            }
            "BlurAttribute" => {
                let mut v = self.get(n, "Value", c).to_vec();
                let much = self.get(n, "Weight", c);
                let rounds = self.one(n, "Iterations").x.clamp(0.0, 1000.0) as usize;
                if v.len() < 2 {
                    return Some(Rc::new(v));
                }
                let next = super::solids::next_to(c);
                for _ in 0..rounds {
                    let old = v.clone();
                    for (i, near) in next.iter().enumerate() {
                        let w = at(&much, i).x.clamp(0.0, 1.0);
                        let sum: V = near.iter().map(|k| old[*k as usize]).sum();
                        v[i] = (old[i] + sum * w) / (1.0 + near.len() as f64 * w);
                    }
                }
                Rc::new(v)
            }
            "AttributeStatistic" => {
                let g = self.get_shape(n, "Geometry");
                let on = On::of(n.at.n("custom2"));
                let d = self.ctx(&g, Self::part(&g, on), on);
                let (v, s) = (self.get(n, "Attribute", &d), self.get(n, "Selection", &d));
                self.done(&d);
                let all = (0..d.n).filter(|i| yes(at(&s, *i))).map(|i| at(&v, i));
                one(told(out, &all.collect::<Vec<_>>()))
            }
            "AttributeDomainSize" => {
                let g = self.get_shape(n, "Geometry");
                let part = match n.at.n("custom1") {
                    1 => Part::Cloud,
                    2 => Part::Copies,
                    4 => Part::Lines,
                    _ => Part::Net,
                };
                one(V::splat(match out {
                    "Point Count" => g.main(part),
                    "Edge Count" => g.count(part, On::Edge),
                    "Face Count" => g.count(part, On::Face),
                    "Face Corner Count" => g.count(part, On::Corner),
                    "Spline Count" => g.count(part, On::Curve),
                    _ => g.copies.of.len(),
                } as f64))
            }
            "CurveLength" => {
                let g = self.get_shape(n, "Curve");
                one(V::splat(along(&g).1.iter().sum()))
            }
            "BoundBox" => {
                let g = self.get_shape(n, "Geometry");
                let (low, high) = super::solids::bounds(&g, false)?;
                one(of3(if out == "Min" { low } else { high }))
            }
            "ObjectInfo" => {
                let Some(o) = self.get_thing(n, "Object") else {
                    return Some(match out {
                        "Scale" => one(V::ONE),
                        "Rotation" => one(DQuat::IDENTITY.into()),
                        _ => zero(),
                    });
                };
                let m = match Self::setting(n, "transform_space") {
                    0 => self.others.world() * self.others.seen(&o),
                    _ => self.others.seen(&o),
                };
                let (s, q, t) = m.to_scale_rotation_translation();
                one(match out {
                    "Location" => of3(t),
                    "Scale" => of3(s),
                    "Rotation" if sock.n("type") == TURN => q.into(),
                    "Rotation" => of3(to_euler(q)),
                    _ => V::ZERO,
                })
            }
            "SampleIndex" => {
                let g = self.get_shape(n, "Geometry");
                let on = On::of(Self::setting(n, "domain"));
                let d = self.ctx(&g, Self::part(&g, on), on);
                let v = self.get(n, "Value", &d);
                self.done(&d);
                let hold = Self::setting(n, "clamp") != 0;
                let i = self.get(n, "Index", c);
                let last = d.n as f64 - 1.0;
                each([i], |[i]| match (hold, i.x >= 0.0 && i.x <= last) {
                    (_, true) => at(&v, i.x as usize),
                    (true, _) if last >= 0.0 => at(&v, i.x.clamp(0.0, last) as usize),
                    _ => V::ZERO,
                })
            }
            "SampleNearest" => {
                let g = self.get_shape(n, "Geometry");
                let on = On::of(n.at.n("custom2"));
                let d = self.ctx(&g, Self::part(&g, on), on);
                let p = self.places(&d);
                let from = self.get_or(n, "Sample Position", c, |me| me.places(c));
                let find = Finder::points(p.iter().map(|p| vec(*p)).collect());
                each([from], |[p]| {
                    V::splat(find.nearest(vec(p)).map_or(0.0, |f| f.0 as f64))
                })
            }
            "IndexOfNearest" => {
                let p = self.get_or(n, "Position", c, |me| me.places(c));
                let g = self.get(n, "Group ID", c);
                let mut made = vec![V::splat(if out == "Index" { -1.0 } else { 0.0 }); c.n];
                for g in groups(&g, c.n) {
                    let find = Finder::points(g.iter().map(|i| vec(at(&p, *i))).collect());
                    for (k, i) in g.iter().enumerate() {
                        if let Some(f) = find.nearest_but(vec(at(&p, *i)), k) {
                            made[*i] = V::splat(if out == "Index" { g[f.0] as f64 } else { 1.0 });
                        }
                    }
                }
                Rc::new(made)
            }
            "Proximity" => {
                let name = ["Target", "Geometry"];
                let name = name.iter().find(|k| input(&n.at, k).is_some())?;
                let g = self.get_shape(n, name);
                let from = ["Source Position", "Sample Position"];
                let from = from.iter().find(|k| input(&n.at, k).is_some())?;
                let from = self.get_or(n, from, c, |me| me.places(c));
                let find = match Self::setting(n, "target_element") {
                    0 => Finder::points(g.net.p.iter().chain(&g.cloud.p).copied().collect()),
                    1 => Finder::edges(&g.net),
                    _ => Finder::faces(&g.net),
                };
                each([from], |[p]| {
                    let p = vec(p);
                    let Some((_, q)) = find.nearest(p) else {
                        return V::ZERO;
                    };
                    match out {
                        "Position" => of3(q),
                        "Is Valid" => V::ONE,
                        _ => V::splat(p.distance(q)),
                    }
                })
            }
            "Raycast" | "SampleNearestSurface" => {
                let name = ["Target Geometry", "Mesh"];
                let name = name.iter().find(|k| input(&n.at, k).is_some())?;
                let g = self.get_shape(n, name);
                let from = ["Source Position", "Sample Position"];
                let from = from.iter().find(|k| input(&n.at, k).is_some())?;
                let from = self.get_or(n, from, c, |me| me.places(c));
                let find = Finder::faces(&g.net);
                let hits: Vec<Option<super::solids::Hit>> = if kind == "Raycast" {
                    let (way, far) = (
                        self.get(n, "Ray Direction", c),
                        self.get(n, "Ray Length", c),
                    );
                    let many = from.len().max(way.len()).max(far.len());
                    (0..many)
                        .map(|i| {
                            let way = vec(at(&way, i)).normalize_or_zero();
                            find.ray(vec(at(&from, i)), way, at(&far, i).x)
                        })
                        .collect()
                } else {
                    from.iter().map(|p| find.on_face(vec(*p))).collect()
                };
                match out {
                    "Is Hit" | "Is Valid" => col(hits.iter().map(|h| bit(h.is_some()))),
                    "Hit Position" => col(hits
                        .iter()
                        .map(|h| of3(h.as_ref().map_or(DVec3::ZERO, |h| h.at)))),
                    "Hit Distance" => col(hits
                        .iter()
                        .map(|h| V::splat(h.as_ref().map_or(0.0, |h| h.far)))),
                    "Hit Normal" => col(hits.iter().map(|h| {
                        let of = |h: &super::solids::Hit| {
                            g.net.wide(&g.net.faces[h.face]).normalize_or_zero()
                        };
                        of3(h.as_ref().map_or(DVec3::ZERO, of))
                    })),
                    _ => {
                        // Where values belong to the points they are mixed between them.
                        let name = ["Attribute", "Value"];
                        let name = name.iter().find(|k| input(&n.at, k).is_some())?;
                        let v = self.on(n, name, &g, Part::Net, On::Corner);
                        let plain = Self::setting(n, "mapping") == 1 && kind == "Raycast";
                        col(hits.iter().map(|h| match h {
                            Some(h) if plain => at(&v, h.corners[0]),
                            Some(h) => (0..3).map(|k| at(&v, h.corners[k]) * h.mix[k]).sum(),
                            None => V::ZERO,
                        }))
                    }
                }
            }
            "SampleCurve" => self.sampled(n, out, c)?,
            "CurveArc" | "CurvePrimitiveCircle" if out != "Curve" => {
                let g = self.get_center(n, out);
                one(g)
            }
            "OffsetPointInCurve" => {
                let i = self.get_or(n, "Point Index", c, |me| me.index(c));
                let by = self.get(n, "Offset", c);
                let spans = c.geo.lines.spans();
                let closed = c.geo.lines.closed.clone();
                each([i, by], |[i, by]| {
                    let i = i.x.max(0.0) as usize;
                    let k = spans.partition_point(|s| s.1 <= i);
                    let Some((a, b)) = spans.get(k).copied() else {
                        return V::ZERO;
                    };
                    let (a, b) = (a as i64, b as i64);
                    let to = i as i64 + by.x as i64;
                    let (to, fits) = match closed[k] {
                        true => (a + (to - a).rem_euclid(b - a), true),
                        false => (to.clamp(a, b - 1), to >= a && to < b),
                    };
                    match out {
                        "Point Index" => V::splat(to as f64),
                        _ => bit(fits),
                    }
                })
            }
            "PointsOfCurve" => {
                let i = self.get_or(n, "Curve Index", c, |me| me.index(c));
                let k = self.get(n, "Sort Index", c);
                let spans = c.geo.lines.spans();
                each([i, k], |[i, k]| {
                    let Some((a, b)) = spans.get(i.x.max(0.0) as usize) else {
                        return V::ZERO;
                    };
                    let many = (b - a) as i64;
                    V::splat(match out {
                        "Total" => many as f64,
                        _ => *a as f64 + (k.x as i64).rem_euclid(many.max(1)) as f64,
                    })
                })
            }
            "ImageInfo" | "ImageTexture" => {
                self.note("a picture in geometry nodes is not read");
                one(V::splat(0.5))
            }
            _ => return None,
        })
    }

    /// Along a curve: by a share of its length, or by a length.
    fn sampled(&mut self, n: &Node<'a>, out: &str, c: &Ctx) -> Option<Col> {
        let name = ["Curves", "Curve"];
        let name = name.iter().find(|k| input(&n.at, k).is_some())?;
        let g = self.get_shape(n, name);
        let l = &g.lines;
        if l.n.is_empty() {
            return Some(Rc::new(vec![V::ZERO]));
        }
        let by_length = Self::setting(n, "mode") == 1;
        let all = Self::setting(n, "use_all_curves") != 0;
        let t = self.get(n, if by_length { "Length" } else { "Factor" }, c);
        let which = match all {
            true => Rc::new(vec![V::ZERO]),
            false => self.get(n, "Curve Index", c),
        };
        let (_, long) = along(&g);
        let sum: f64 = long.iter().sum();
        let (ahead, across) = l.ways();
        let v = match out {
            "Value" => {
                let v = self.on(n, "Value", &g, Part::Lines, On::Point);
                (0..l.p.len()).map(|i| at(&v, i)).collect()
            }
            "Tangent" => ahead.iter().map(|v| of3(*v)).collect::<Vec<_>>(),
            "Normal" => across.iter().map(|v| of3(*v)).collect(),
            _ => l.p.iter().map(|v| of3(*v)).collect(),
        };
        let whole = matches!(out, "Tangent" | "Normal");
        let spans = l.spans();
        Some(each([t, which], |[t, k]| {
            let mut k = (k.x.max(0.0) as usize).min(l.n.len() - 1);
            let end = if all { sum } else { long[k] };
            let mut far = if by_length { t.x } else { t.x * end }.clamp(0.0, end);
            if all {
                k = 0;
                while k + 1 < long.len() && far > long[k] {
                    far -= long[k];
                    k += 1;
                }
            }
            let (a, b) = super::lines::at_length(&l.p, spans[k], l.closed[k], far);
            let m = v[a.0].lerp(v[a.1], b);
            if whole {
                of3(vec(m).normalize_or_zero())
            } else {
                m
            }
        }))
    }
}

const COLOR_OF: &str = super::geo::COLOR;

/// Small things done to whole columns.
trait Column {
    fn map(&self, f: impl Fn(V) -> V) -> Col;
    fn then_kind(self, n: &Node, out: &str) -> Col;
}

impl Column for Col {
    fn map(&self, f: impl Fn(V) -> V) -> Col {
        Rc::new(self.iter().map(|v| f(*v)).collect())
    }

    /// Turns were vectors in older files.
    fn then_kind(self, n: &Node, out: &str) -> Col {
        let all = n.at.list("outputs");
        match all.iter().find(|s| s.s("name") == out) {
            Some(s) if s.n("type") == VECTOR => self.map(|v| of3(to_euler(turn(v)))),
            _ => self,
        }
    }
}

/// A place on a flat shape.
pub(super) fn flat(p: DVec3) -> DVec2 {
    p.truncate()
}
