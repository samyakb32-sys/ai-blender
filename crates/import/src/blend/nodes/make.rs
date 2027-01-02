//! Nodes that make or change shapes.

use super::super::chaos;
use super::super::mesh::{edge, Body, Edge};
use super::geo::{
    of3, vec, Attr, Attrs, Cloud, Copies, Geo, Lines, Net, On, Part, ACROSS, AHEAD, COLOR as TINT,
    MATERIAL, PARTS, RADIUS, SMOOTH, TILT, UV, V,
};
use super::*;
use engine3d_geometry::{csg, subdivide, triangulate_polygon};
use glam::{DMat3, DMat4, DVec2};
use std::collections::HashSet;

const SOLID: [Part; 3] = [Part::Net, Part::Cloud, Part::Lines];

fn only_net(net: Net) -> Geo {
    Geo {
        net,
        ..Geo::default()
    }
}

fn only_lines(lines: Lines) -> Geo {
    Geo {
        lines,
        ..Geo::default()
    }
}

fn with_net(g: &Geo, net: Net) -> Geo {
    Geo {
        net,
        lines: g.lines.clone(),
        cloud: g.cloud.clone(),
        copies: g.copies.clone(),
        materials: g.materials.clone(),
    }
}

fn with_lines(g: &Geo, lines: Lines) -> Geo {
    Geo {
        lines,
        net: g.net.clone(),
        cloud: g.cloud.clone(),
        copies: g.copies.clone(),
        materials: g.materials.clone(),
    }
}

/// Values of a part for its points, as another that has points from it takes them.
fn on_points(g: &Geo, part: Part, from: &[u32], on: On) -> Attrs {
    let take = |(name, a): (&String, &Attr)| {
        let v = g.carried(part, &a.v, a.on, on, a.yes);
        let v = from.iter().map(|i| at(&v, *i as usize)).collect();
        let (on, yes) = (On::Point, a.yes);
        (name.clone(), Attr { on, v, yes })
    };
    let own = [MATERIAL, SMOOTH, UV];
    let all = g.attrs(part).iter();
    all.filter(|a| !own.contains(&a.0.as_str()))
        .map(take)
        .collect()
}

/// Stands something on a surface: its Z along the normal.
fn stand(n: DVec3) -> DQuat {
    let n = n.normalize_or(DVec3::Z);
    let x = DVec3::Y.cross(n).normalize_or(DVec3::X);
    // Lying down it is turned so that Y stays as near as it can.
    DQuat::from_mat3(&DMat3::from_cols(x, n.cross(x), n))
}

fn luck(k: [u32; 4]) -> f64 {
    chaos::random_whole(&k)
}

impl<'a> Maker<'a, '_> {
    fn whole(&mut self, n: &Node<'a>, name: &str) -> usize {
        self.one(n, name).x.clamp(0.0, 10_000_000.0) as usize
    }

    fn number(&mut self, n: &Node<'a>, name: &str) -> f64 {
        self.one(n, name).x
    }

    fn vector(&mut self, n: &Node<'a>, name: &str) -> DVec3 {
        vec(self.one(n, name))
    }

    /// A turn, which in older files is told as three angles.
    fn spin(&mut self, n: &Node<'a>, name: &str, c: &Ctx) -> Col {
        let v = self.get(n, name, c);
        match input(&n.at, name) {
            Some(s) if s.n("type") == VECTOR => {
                Rc::new(v.iter().map(|v| euler(vec(*v)).into()).collect())
            }
            _ => v,
        }
    }

    pub(super) fn chosen_of(&mut self, n: &Node<'a>, c: &Ctx) -> Vec<bool> {
        let v = match input(&n.at, "Selection") {
            Some(_) => self.get(n, "Selection", c),
            None => Rc::new(vec![V::ONE]),
        };
        (0..c.n).map(|i| yes(at(&v, i))).collect()
    }

    /// Does the same to a shape and to everything its copies are of.
    fn inside(
        &mut self,
        g: &Rc<Geo>,
        done: &mut HashMap<*const Geo, Rc<Geo>>,
        f: &mut dyn FnMut(&mut Self, &Rc<Geo>) -> Geo,
    ) -> Rc<Geo> {
        if let Some(g) = done.get(&Rc::as_ptr(g)) {
            return g.clone();
        }
        let mut made = f(self, g);
        // Only what was there: new copies are not gone into.
        let old: HashSet<*const Geo> = g.copies.of.iter().map(|c| Rc::as_ptr(&c.0)).collect();
        for c in &mut made.copies.of {
            if old.contains(&Rc::as_ptr(&c.0)) {
                c.0 = self.inside(&c.0, done, f);
            }
        }
        let made = Rc::new(made);
        done.insert(Rc::as_ptr(g), made.clone());
        made
    }

    fn all_in(
        &mut self,
        n: &Node<'a>,
        name: &str,
        f: &mut dyn FnMut(&mut Self, &Rc<Geo>) -> Geo,
    ) -> Geo {
        let g = self.get_shape(n, name);
        (*self.inside(&g, &mut HashMap::new(), f)).clone()
    }

    /// The names by which what primitives mark is asked for.
    fn named_marks(n: &Node<'a>, g: &mut Geo) {
        for (from, to) in [
            ("Top", "Top"),
            ("Side", "Side"),
            ("Bottom", "Bottom"),
            (UV, "UV Map"),
        ] {
            let there = n.at.list("outputs").iter().any(|s| s.s("name") == to);
            for part in [Part::Net, Part::Lines] {
                let attrs = g.attrs_mut(part);
                let a = match from == UV {
                    true => attrs.get(from).cloned(),
                    false => attrs.remove(from),
                };
                if let Some(a) = a.filter(|_| there) {
                    attrs.insert(Self::mark(n, to), a);
                }
            }
        }
    }

    /// The name of the first input that is a shape.
    fn first_in(n: &Node<'a>) -> String {
        let all = n.at.list("inputs");
        let first = all.iter().find(|s| s.n("type") == GEOMETRY);
        first.map_or_else(String::new, |s| s.s("identifier"))
    }

    pub(super) fn make(&mut self, n: &Node<'a>) -> Made {
        let kind = n.at.s("idname");
        let kind = kind
            .strip_prefix("GeometryNode")
            .unwrap_or(&kind)
            .to_owned();
        let first = Self::first_in(n);
        let made = self
            .ready(n, &kind)
            .or_else(|| self.values(n, &kind, &first))
            .or_else(|| self.meshes(n, &kind, &first))
            .or_else(|| self.curves(n, &kind, &first))
            .or_else(|| self.copied(n, &kind, &first));
        if let Some(mut made) = made {
            for (_, g) in &mut made {
                Self::named_marks(n, g);
            }
            return made;
        }
        self.unknown(n);
        vec![("", (*self.get_shape(n, &first)).clone())]
    }

    /// Those that start from nothing.
    fn ready(&mut self, n: &Node<'a>, kind: &str) -> Option<Made> {
        let fill = Self::setting(n, "fill_type");
        let g = match kind {
            "MeshGrid" => {
                let size = [self.number(n, "Size X"), self.number(n, "Size Y")];
                let (x, y) = (self.whole(n, "Vertices X"), self.whole(n, "Vertices Y"));
                if x.saturating_mul(y) > MOST {
                    self.note("a grid has too many points");
                    return Some(vec![("", Geo::default())]);
                }
                only_net(solids::grid(DVec2::from_array(size), x, y))
            }
            "MeshCube" => {
                let many = ["Vertices X", "Vertices Y", "Vertices Z"].map(|k| self.whole(n, k));
                if many.contains(&0) {
                    return Some(vec![("", Geo::default())]);
                }
                only_net(solids::cuboid(self.vector(n, "Size"), many))
            }
            "MeshCircle" => {
                let (r, k) = (self.number(n, "Radius"), self.whole(n, "Vertices"));
                only_net(solids::circle(r, k.min(100_000), fill))
            }
            "MeshCylinder" | "MeshCone" => {
                let (low, high) = match kind {
                    "MeshCylinder" => {
                        let r = self.number(n, "Radius");
                        (r, r)
                    }
                    _ => (
                        self.number(n, "Radius Bottom"),
                        self.number(n, "Radius Top"),
                    ),
                };
                let many = ["Vertices", "Side Segments", "Fill Segments"]
                    .map(|k| self.whole(n, k).min(4_096));
                // Without a fill there is no number for its rings.
                let many = [many[0], many[1], many[2].max(1)];
                let deep = self.number(n, "Depth");
                let mut net = solids::cone(low, high, deep, many, fill);
                if kind == "MeshCylinder" {
                    // It stands around its middle, a cone on its floor.
                    net.turned(&DMat4::from_translation(DVec3::NEG_Z * deep / 2.0));
                }
                only_net(net)
            }
            "MeshUVSphere" => {
                let (a, b) = (self.whole(n, "Segments"), self.whole(n, "Rings"));
                only_net(solids::globe(
                    self.number(n, "Radius"),
                    a.min(4_096),
                    b.min(2_048),
                ))
            }
            "MeshIcoSphere" => {
                let k = self.whole(n, "Subdivisions");
                only_net(solids::ball(self.number(n, "Radius"), k))
            }
            "MeshLine" => {
                let start = self.vector(n, "Start Location");
                let by = self.vector(n, "Offset");
                let (mut many, mut step) = (self.whole(n, "Count"), by);
                if Self::setting(n, "mode") == 0 {
                    // To an end instead.
                    let all = by - start;
                    if Self::setting(n, "count_mode") == 1 {
                        let part = self.number(n, "Resolution").max(1e-6);
                        many = (all.length() / part) as usize + 1;
                        step = all.normalize_or_zero() * part;
                    } else {
                        step = all / many.saturating_sub(1).max(1) as f64;
                    }
                }
                let many = many.min(MOST);
                only_net(Net {
                    p: (0..many).map(|i| start + step * i as f64).collect(),
                    wires: (1..many as u32).map(|i| (i - 1, i)).collect(),
                    ..Net::default()
                })
            }
            "Points" => {
                let many = self.whole(n, "Count").min(MOST);
                let c = Ctx {
                    id: self.fresh(),
                    geo: Rc::new(Geo {
                        cloud: Cloud {
                            p: vec![DVec3::ZERO; many],
                            ..Cloud::default()
                        },
                        ..Geo::default()
                    }),
                    part: Part::Cloud,
                    on: On::Point,
                    n: many,
                };
                let (p, r) = (self.get(n, "Position", &c), self.get(n, "Radius", &c));
                self.done(&c);
                let mut g = Geo::default();
                g.cloud.p = (0..many).map(|i| vec(at(&p, i))).collect();
                let r = (0..many).map(|i| at(&r, i)).collect();
                Self::put(&mut g, Part::Cloud, RADIUS, (On::Point, r), false);
                g
            }
            "CurvePrimitiveLine" => {
                let a = self.vector(n, "Start");
                let b = match Self::setting(n, "mode") {
                    1 => {
                        let way = self.vector(n, "Direction").normalize_or_zero();
                        a + way * self.number(n, "Length")
                    }
                    _ => self.vector(n, "End"),
                };
                only_lines(lines::one(vec![a, b], false))
            }
            "CurvePrimitiveCircle" => {
                let k = self.whole(n, "Resolution").clamp(3, 100_000);
                if Self::setting(n, "mode") == 0 {
                    let p = ["Point 1", "Point 2", "Point 3"].map(|k| self.vector(n, k));
                    let (mid, r, up) = lines::through(p[0], p[1], p[2])?;
                    let x = (p[0] - mid).normalize_or_zero();
                    let mut l = lines::circle(r, k);
                    let m = DMat3::from_cols(x, up.cross(x), up);
                    l.p.iter_mut().for_each(|p| *p = mid + m * *p);
                    only_lines(l)
                } else {
                    only_lines(lines::circle(self.number(n, "Radius"), k))
                }
            }
            "CurveArc" => {
                let k = self.whole(n, "Resolution").clamp(2, 100_000);
                let (flip, mid) = (self.one(n, "Invert Arc"), self.one(n, "Connect Center"));
                let (center, r, from, sweep, x, y) = if Self::setting(n, "mode") == 0 {
                    let p = ["Start", "Middle", "End"].map(|k| self.vector(n, k));
                    let Some((mid, r, up)) = lines::through(p[0], p[1], p[2]) else {
                        return Some(vec![("", only_lines(lines::one(p.to_vec(), false)))]);
                    };
                    let x = (p[0] - mid).normalize_or_zero();
                    let y = up.cross(x);
                    let to = (p[2] - mid).dot(y).atan2((p[2] - mid).dot(x));
                    let all = std::f64::consts::TAU;
                    let to = to.rem_euclid(all);
                    (mid, r, 0.0, if yes(flip) { to - all } else { to }, x, y)
                } else {
                    let (a, s) = (self.number(n, "Start Angle"), self.number(n, "Sweep Angle"));
                    let all = std::f64::consts::TAU;
                    let s = if yes(flip) { s - all * s.signum() } else { s };
                    (
                        DVec3::ZERO,
                        self.number(n, "Radius"),
                        a,
                        s,
                        DVec3::X,
                        DVec3::Y,
                    )
                };
                let on = |i: usize| {
                    let (s, c) = (from + sweep * i as f64 / (k - 1) as f64).sin_cos();
                    center + (x * c + y * s) * r
                };
                let mut p: Vec<DVec3> = (0..k).map(on).collect();
                if yes(mid) {
                    p.push(center);
                }
                only_lines(lines::one(p, yes(mid)))
            }
            "CurvePrimitiveBezierSegment" => {
                let k = self.whole(n, "Resolution").clamp(1, 100_000);
                let [a, mut b, mut c, d] =
                    ["Start", "Start Handle", "End Handle", "End"].map(|k| self.vector(n, k));
                if Self::setting(n, "mode") == 1 {
                    (b, c) = (a + b, d + c);
                }
                only_lines(lines::bent([a, b, c, d], k))
            }
            "CurveQuadraticBezier" => {
                let k = self.whole(n, "Resolution").clamp(3, 100_000);
                let p = ["Start", "Middle", "End"].map(|k| self.vector(n, k));
                only_lines(lines::bent_once(p, k))
            }
            "CurvePrimitiveQuadrilateral" => {
                let get = |me: &mut Self, k: &str| me.number(n, k);
                let at = |x: f64, y: f64| DVec3::new(x, y, 0.0);
                let p = match Self::setting(n, "mode") {
                    0 => {
                        let (x, y) = (get(self, "Width") / 2.0, get(self, "Height") / 2.0);
                        vec![at(x, y), at(-x, y), at(-x, -y), at(x, -y)]
                    }
                    1 => {
                        let (x, y) = (get(self, "Width") / 2.0, get(self, "Height") / 2.0);
                        let o = get(self, "Offset") / 2.0;
                        vec![at(x + o, y), at(-x + o, y), at(-x - o, -y), at(x - o, -y)]
                    }
                    2 => {
                        let (a, b) = (
                            get(self, "Bottom Width") / 2.0,
                            get(self, "Top Width") / 2.0,
                        );
                        let (y, o) = (get(self, "Height") / 2.0, get(self, "Offset"));
                        vec![at(b + o, y), at(-b + o, y), at(-a, -y), at(a, -y)]
                    }
                    3 => {
                        let x = get(self, "Width") / 2.0;
                        let (a, b) = (get(self, "Bottom Height"), get(self, "Top Height"));
                        vec![at(0.0, -a), at(x, 0.0), at(0.0, b), at(-x, 0.0)]
                    }
                    _ => ["Point 1", "Point 2", "Point 3", "Point 4"]
                        .map(|k| self.vector(n, k))
                        .to_vec(),
                };
                only_lines(lines::one(p, true))
            }
            "CurveSpiral" => {
                let k = self.whole(n, "Resolution").clamp(1, 100_000);
                let r = (self.number(n, "Start Radius"), self.number(n, "End Radius"));
                let (t, h) = (self.number(n, "Rotations"), self.number(n, "Height"));
                only_lines(lines::spiral(k, t, r, h, yes(self.one(n, "Reverse"))))
            }
            "CurveStar" => {
                let k = self.whole(n, "Points").clamp(3, 100_000);
                let r = [
                    self.number(n, "Outer Radius"),
                    self.number(n, "Inner Radius"),
                ];
                let twist = self.number(n, "Twist");
                let on = |i: usize| {
                    let inner = i % 2;
                    let a = std::f64::consts::PI * i as f64 / k as f64;
                    let a = a + if inner == 1 { twist } else { 0.0 };
                    (DVec2::from_angle(a) * r[inner]).extend(0.0)
                };
                let mut g = only_lines(lines::one((0..k * 2).map(on).collect(), true));
                let out = (0..k * 2).map(|i| bit(i % 2 == 0)).collect();
                let name = Self::mark(n, "Outer Points");
                Self::put(&mut g, Part::Lines, &name, (On::Point, out), true);
                g
            }
            _ => return None,
        };
        Some(vec![("", g)])
    }

    /// Nodes that set values of a shape.
    fn values(&mut self, n: &Node<'a>, kind: &str, first: &str) -> Option<Made> {
        let g = match kind {
            "SetPosition" => {
                let g = self.get_shape(n, first);
                let mut out = (*g).clone();
                for part in PARTS {
                    if g.main(part) == 0 {
                        continue;
                    }
                    let on = if part == Part::Copies {
                        On::Copy
                    } else {
                        On::Point
                    };
                    let c = self.ctx(&g, part, on);
                    let which = self.chosen_of(n, &c);
                    let was = self.places(&c);
                    let p = self.get_or(n, "Position", &c, |_| was.clone());
                    let by = self.get(n, "Offset", &c);
                    self.done(&c);
                    for i in (0..c.n).filter(|i| which[*i]) {
                        let q = vec(at(&p, i) + at(&by, i));
                        match part {
                            Part::Net => out.net.p[i] = q,
                            Part::Lines => {
                                out.lines.p[i] = q;
                                out.lines.attrs.remove(AHEAD);
                            }
                            Part::Cloud => out.cloud.p[i] = q,
                            Part::Copies => out.copies.of[i].1.w_axis = q.extend(1.0),
                        }
                    }
                }
                out
            }
            "Transform" => {
                let mut g = (*self.get_shape(n, first)).clone();
                if input(&n.at, "Mode").is_some() && self.choice(n, "Mode", "mode") == 1 {
                    let none = self.ctx(&Rc::default(), Part::Cloud, On::Point);
                    let m = self.matrices(n, "Transform", &none);
                    g.turned(&m.first().copied().unwrap_or_default());
                    return Some(vec![("", g)]);
                }
                let none = Ctx {
                    id: 0,
                    geo: Rc::default(),
                    part: Part::Cloud,
                    on: On::Point,
                    n: 1,
                };
                let q = turn(at(&self.spin(n, "Rotation", &none), 0));
                let (s, t) = (self.vector(n, "Scale"), self.vector(n, "Translation"));
                let m = DMat4::from_scale_rotation_translation(s, q, t);
                g.turned(&m);
                g
            }
            "SetID" | "SetCurveRadius" | "SetPointRadius" | "SetCurveTilt" | "SetMaterialIndex"
            | "SetShadeSmooth" | "SetSplineCyclic" => {
                let (name, value, parts, on, unset) = match kind {
                    "SetID" => ("id", "ID", &PARTS[..], On::Point, 0.0),
                    "SetCurveRadius" => (RADIUS, "Radius", &[Part::Lines][..], On::Point, 1.0),
                    "SetPointRadius" => (RADIUS, "Radius", &[Part::Cloud][..], On::Point, 0.01),
                    "SetCurveTilt" => (TILT, "Tilt", &[Part::Lines][..], On::Point, 0.0),
                    "SetSplineCyclic" => ("", "Cyclic", &[Part::Lines][..], On::Curve, 0.0),
                    "SetShadeSmooth" => (SMOOTH, "Shade Smooth", &[Part::Net][..], On::Face, 1.0),
                    _ => (MATERIAL, "Material Index", &[Part::Net][..], On::Face, 0.0),
                };
                if kind == "SetShadeSmooth" && n.at.n("custom1") == 1 {
                    // Of edges: where it is hard is found by the angle when it is shaded.
                    self.note("shading set for single edges is not read");
                    return Some(vec![("", (*self.get_shape(n, first)).clone())]);
                }
                self.all_in(n, first, &mut |me, g| {
                    let mut out = (**g).clone();
                    for part in parts.iter().copied() {
                        let on = if part == Part::Copies { On::Copy } else { on };
                        let c = me.ctx(g, part, on);
                        if c.n == 0 {
                            continue;
                        }
                        let (which, v) = (me.chosen_of(n, &c), me.get(n, value, &c));
                        let was = me.attr(&c, name);
                        me.done(&c);
                        let old = |i: usize| match &was {
                            Some(w) => at(w, i),
                            None => V::splat(unset),
                        };
                        let now = |i: usize| if which[i] { at(&v, i) } else { old(i) };
                        if kind == "SetSplineCyclic" {
                            for i in (0..c.n).filter(|i| which[*i]) {
                                out.lines.closed[i] = yes(at(&v, i));
                            }
                            continue;
                        }
                        let v = (0..c.n).map(now).collect();
                        Self::put(&mut out, part, name, (on, v), kind == "SetShadeSmooth");
                    }
                    out
                })
            }
            "SetMaterial" => {
                let m = self.get_thing(n, "Material").map(|m| Self::place(&m));
                self.all_in(n, first, &mut |me, g| {
                    let mut out = (**g).clone();
                    if g.net.faces.is_empty() && g.lines.n.is_empty() {
                        if !g.cloud.p.is_empty() {
                            out.materials = vec![m];
                        }
                        return out;
                    }
                    let parts = [(Part::Net, On::Face), (Part::Lines, On::Curve)];
                    let which = parts.map(|(part, on)| {
                        let c = me.ctx(g, part, on);
                        let w = me.chosen_of(n, &c);
                        me.done(&c);
                        w
                    });
                    if which.iter().flatten().all(|w| *w) {
                        // All of it: the others are not needed any more.
                        out.materials = vec![m];
                    }
                    let own = V::splat(out.material(m) as f64);
                    for ((part, on), which) in parts.into_iter().zip(which) {
                        if which.is_empty() {
                            continue;
                        }
                        let was = g.attrs(part).get(MATERIAL).cloned();
                        let old = |i: usize| was.as_ref().map_or(V::ZERO, |w| at(&w.v, i));
                        let v = which.iter().enumerate();
                        let v = v.map(|(i, w)| if *w { own } else { old(i) }).collect();
                        Self::put(&mut out, part, MATERIAL, (on, v), false);
                    }
                    out
                })
            }
            "ReplaceMaterial" => {
                let old = self.get_thing(n, "Old").map(|m| Self::place(&m));
                let new = self.get_thing(n, "New").map(|m| Self::place(&m));
                self.all_in(n, first, &mut |_, g| {
                    let mut out = (**g).clone();
                    for m in &mut out.materials {
                        if *m == old {
                            *m = new;
                        }
                    }
                    out
                })
            }
            "StoreNamedAttribute" => {
                let name = self.text(n, "Name");
                let on = On::of(Self::setting(n, "domain"));
                let kind = Self::setting(n, "data_type");
                let name = match (kind, on) {
                    // Places on pictures and colours are known by what they are.
                    (49, On::Corner) => UV.to_owned(),
                    (47 | 17, On::Point | On::Corner | On::Copy) => TINT.to_owned(),
                    _ if name == "position" => return self.stored_position(n, first, on),
                    _ => name,
                };
                let value = n.at.list("inputs");
                let value = value.iter().filter(|s| s.n("flag") & 8 == 0);
                let value = value.map(|s| s.s("identifier"));
                let value = value.filter(|s| s.starts_with("Value")).collect::<Vec<_>>();
                let value = value.first()?.clone();
                self.all_in(n, first, &mut |me, g| {
                    let mut out = (**g).clone();
                    let on = if name == TINT && on != On::Copy {
                        On::Point
                    } else {
                        on
                    };
                    let parts: &[Part] = match on {
                        On::Point => &SOLID,
                        On::Copy => &[Part::Copies],
                        On::Curve => &[Part::Lines],
                        _ => &[Part::Net],
                    };
                    for part in parts.iter().copied() {
                        let c = me.ctx(g, part, on);
                        if c.n == 0 {
                            continue;
                        }
                        let (which, v) = (me.chosen_of(n, &c), me.get(n, &value, &c));
                        let was = me.attr(&c, &name);
                        me.done(&c);
                        let old = |i: usize| was.as_ref().map_or(V::ZERO, |w| at(w, i));
                        let now = |(i, w): (usize, &bool)| if *w { at(&v, i) } else { old(i) };
                        let v: Vec<V> = which.iter().enumerate().map(now).collect();
                        if name == "sharp_face" {
                            let v = v.iter().map(|v| bit(!yes(*v))).collect();
                            Self::put(&mut out, part, SMOOTH, (on, v), true);
                            continue;
                        }
                        Self::put(&mut out, part, &name, (on, v), kind == 50);
                    }
                    out
                })
            }
            "RemoveAttribute" => {
                let name = self.text(n, "Name");
                self.all_in(n, first, &mut |_, g| {
                    let mut out = (**g).clone();
                    for part in PARTS {
                        out.attrs_mut(part).remove(&name);
                    }
                    out
                })
            }
            "CaptureAttribute" => {
                let g = self.get_shape(n, first);
                let on = On::of(Self::setting(n, "domain"));
                let mut out = (*g).clone();
                let outputs = n.at.list("outputs");
                let outputs: Vec<At> = outputs
                    .into_iter()
                    .filter(|s| s.n("flag") & 8 == 0)
                    .collect();
                for part in PARTS {
                    let on = match (part, on) {
                        (Part::Copies, On::Copy) => On::Copy,
                        (Part::Copies, _) | (_, On::Copy) => continue,
                        (Part::Net, On::Curve) => continue,
                        (Part::Lines, On::Edge | On::Face | On::Corner) => continue,
                        (Part::Cloud, on) if on != On::Point => continue,
                        (_, on) => on,
                    };
                    let c = self.ctx(&g, part, on);
                    if c.n == 0 {
                        continue;
                    }
                    for s in n.at.list("inputs") {
                        if s.s("name") == "Selection"
                            || s.n("type") == GEOMETRY
                            || s.n("flag") & 8 != 0
                            || !is_field(s.n("type"))
                        {
                            continue;
                        }
                        let (id, name) = (s.s("identifier"), s.s("name"));
                        let v = self.col(&s, &n.sc, &c);
                        // In older files the output has another name.
                        let to = outputs.iter().find(|o| o.s("identifier") == id);
                        let to = to.or_else(|| outputs.iter().find(|o| o.s("name") == name));
                        let to = to.or_else(|| outputs.iter().find(|o| is_field(o.n("type"))));
                        let Some(to) = to else { continue };
                        let v = (0..c.n).map(|i| at(&v, i)).collect();
                        let name = Self::mark(n, &to.s("identifier"));
                        Self::put(&mut out, part, &name, (on, v), to.n("type") == YES);
                    }
                    self.done(&c);
                }
                out
            }
            // What these set is not kept here, or changes nothing that is seen.
            "SetSplineResolution"
            | "CurveSplineType"
            | "SetGeometryName"
            | "SetCurveNormal"
            | "SetMeshNormal"
            | "CurveSetHandles"
            | "ToolSetFaceSet"
            | "ToolSetSelection"
            | "SetNURBSOrder"
            | "SetNURBSWeight"
            | "PointsSetType"
            | "GizmoTransform"
            | "Bake"
            | "Warning"
            | "SetGeometryBundle" => {
                match kind {
                    "CurveSplineType" if Self::setting(n, "spline_type") != 1 => {
                        self.note("lines that are made smooth within the nodes stay as they are");
                    }
                    "SetCurveNormal" if self.choice(n, "Mode", "mode") != 0 => {
                        self.note("which side of a line is up was worked out without a twist");
                    }
                    "CurveSetHandles" => self.note("handles set within the nodes are not read"),
                    _ => {}
                }
                (*self.get_shape(n, first)).clone()
            }
            _ => return None,
        };
        Some(vec![("", g)])
    }

    fn stored_position(&mut self, n: &Node<'a>, first: &str, on: On) -> Option<Made> {
        let g = self.get_shape(n, first);
        let mut out = (*g).clone();
        if on == On::Point {
            for part in SOLID.into_iter().filter(|p| g.main(*p) > 0) {
                let c = self.ctx(&g, part, on);
                let (which, v) = (self.chosen_of(n, &c), self.get(n, "Value", &c));
                self.done(&c);
                let p = match part {
                    Part::Net => &mut out.net.p,
                    Part::Lines => &mut out.lines.p,
                    _ => &mut out.cloud.p,
                };
                for i in (0..c.n).filter(|i| which[*i]) {
                    p[i] = vec(at(&v, i));
                }
            }
        }
        Some(vec![("", out)])
    }

    /// Nodes that change meshes.
    fn meshes(&mut self, n: &Node<'a>, kind: &str, first: &str) -> Option<Made> {
        let store = n.at.go("storage");
        let g = match kind {
            "DeleteGeometry" | "SeparateGeometry" => {
                let (on, how) = match kind {
                    "DeleteGeometry" => (Self::setting(n, "domain"), Self::setting(n, "mode")),
                    _ => (Self::setting(n, "domain"), 0),
                };
                // Of both only the domain is kept in the node itself in some files.
                let on = if store.is_some() {
                    on
                } else {
                    n.at.n("custom1")
                };
                let on = On::of(on);
                let g = self.get_shape(n, first);
                let mut made = [(*g).clone(), (*g).clone()];
                for part in PARTS {
                    let fits = match on {
                        On::Point => part != Part::Copies,
                        On::Curve => part == Part::Lines,
                        On::Copy => part == Part::Copies,
                        _ => part == Part::Net,
                    };
                    if !fits || g.main(part) == 0 {
                        continue;
                    }
                    let c = self.ctx(&g, part, on);
                    let which = self.chosen_of(n, &c);
                    self.done(&c);
                    for (k, out) in made.iter_mut().enumerate() {
                        // First what was chosen, then the rest.
                        let keep: Vec<bool> = which.iter().map(|w| *w == (k == 0)).collect();
                        remain(&g, part, on, how, &keep, out);
                    }
                }
                let [chosen, rest] = made;
                return Some(match kind {
                    "DeleteGeometry" => vec![("", rest)],
                    _ => vec![("Selection", chosen), ("Inverted", rest)],
                });
            }
            "SeparateComponents" => {
                let g = self.get_shape(n, first);
                let materials = || g.materials.clone();
                return Some(vec![
                    (
                        "Mesh",
                        Geo {
                            net: g.net.clone(),
                            materials: materials(),
                            ..Geo::default()
                        },
                    ),
                    (
                        "Curve",
                        Geo {
                            lines: g.lines.clone(),
                            materials: materials(),
                            ..Geo::default()
                        },
                    ),
                    (
                        "Point Cloud",
                        Geo {
                            cloud: g.cloud.clone(),
                            ..Geo::default()
                        },
                    ),
                    (
                        "Instances",
                        Geo {
                            copies: g.copies.clone(),
                            ..Geo::default()
                        },
                    ),
                    ("Volume", Geo::default()),
                    ("Grease Pencil", Geo::default()),
                ]);
            }
            "ExtrudeMesh" => {
                let how = Self::setting(n, "mode");
                let each = yes(self.one(n, "Individual"));
                self.all_in(n, first, &mut |me, g| {
                    let on = [On::Point, On::Edge, On::Face][how.clamp(0, 2) as usize];
                    let c = me.ctx(g, Part::Net, on);
                    if c.n == 0 {
                        return (**g).clone();
                    }
                    let which = me.chosen_of(n, &c);
                    let by = me.get_or(n, "Offset", &c, |_| {
                        let n = g.net.normals(on).into_iter().map(of3);
                        Rc::new(n.collect())
                    });
                    let much = me.get(n, "Offset Scale", &c);
                    me.done(&c);
                    let by = |i: usize| vec(at(&by, i)) * at(&much, i).x;
                    let net = match on {
                        On::Point => solids::drawn_points(&g.net, &which, &by),
                        On::Edge => {
                            let mut sum = vec![(DVec3::ZERO, 0.0); g.net.p.len()];
                            let (edges, _) = g.net.edges();
                            for (i, e) in edges.iter().enumerate().filter(|e| which[e.0]) {
                                for p in [e.0, e.1] {
                                    sum[p as usize].0 += by(i);
                                    sum[p as usize].1 += 1.0;
                                }
                            }
                            let by = |p: usize| sum[p].0 / f64::max(sum[p].1, 1.0);
                            solids::drawn_edges(&g.net, &which, &by)
                        }
                        _ => {
                            let mut sum = vec![(DVec3::ZERO, 0.0); g.net.p.len()];
                            for (i, f) in g.net.faces.iter().enumerate().filter(|f| which[f.0]) {
                                for p in f {
                                    sum[*p as usize].0 += by(i);
                                    sum[*p as usize].1 += 1.0;
                                }
                            }
                            let shared = |p: usize| sum[p].0 / f64::max(sum[p].1, 1.0);
                            let pull = solids::Pull {
                                which: &which,
                                by: if each { &by } else { &shared },
                                each,
                            };
                            solids::extruded(&g.net, &pull)
                        }
                    };
                    with_net(g, net)
                })
            }
            "FlipFaces" | "Triangulate" => self.all_in(n, first, &mut |me, g| {
                let c = me.ctx(g, Part::Net, On::Face);
                let which = me.chosen_of(n, &c);
                me.done(&c);
                let net = match kind {
                    "FlipFaces" => solids::flipped(&g.net, &|i| which[i]),
                    _ => solids::triangulated(&g.net, &|i| which[i]),
                };
                with_net(g, net)
            }),
            "SplitEdges" => self.all_in(n, first, &mut |me, g| {
                let c = me.ctx(g, Part::Net, On::Edge);
                let which = me.chosen_of(n, &c);
                me.done(&c);
                with_net(g, solids::split(&g.net, &which))
            }),
            "DualMesh" => {
                let keep = yes(self.one(n, "Keep Boundaries"));
                self.all_in(n, first, &mut |_, g| {
                    let mut net = solids::dual(&g.net, keep);
                    if let Some(m) = g.net.attrs.get(MATERIAL).and_then(|m| m.v.first()) {
                        let (on, yes) = (On::Face, false);
                        let v = vec![*m; net.faces.len()];
                        net.attrs.insert(MATERIAL.into(), Attr { on, v, yes });
                    }
                    with_net(g, net)
                })
            }
            "SubdivideMesh" => {
                let level = self.whole(n, "Level").min(11);
                self.all_in(n, first, &mut |me, g| {
                    let mut net = g.net.clone();
                    for _ in 0..level {
                        if net.corners() * 4 > MOST {
                            me.note("dividing a mesh stopped before it got too fine");
                            break;
                        }
                        net = solids::subdivided(&net);
                    }
                    with_net(g, net)
                })
            }
            "SubdivisionSurface" => {
                let level = self.whole(n, "Level").min(11) as u32;
                self.all_in(n, first, &mut |me, g| {
                    if g.net.faces.is_empty() || level == 0 {
                        return (**g).clone();
                    }
                    let c = me.ctx(g, Part::Net, On::Edge);
                    let hard = me.get(n, "Edge Crease", &c);
                    me.done(&c);
                    let (edges, _) = g.net.edges();
                    let sharp = edges.iter().enumerate();
                    let sharp = sharp.filter(|e| at(&hard, e.0).x > 0.5).map(|e| *e.1);
                    let sharp = sharp.collect();
                    let mut mesh = g.net.mesh();
                    mesh.colors.clear();
                    let mut level = level;
                    while level > 0 && subdivide::faces_after(&mesh, level) > MOST / 4 {
                        me.note("rounding a mesh off stopped before it got too fine");
                        level -= 1;
                    }
                    let limit = match input(&n.at, "Limit Surface") {
                        Some(_) => yes(me.one(n, "Limit Surface")),
                        None => false,
                    };
                    let made = match limit {
                        true => subdivide::subdivide_fully(&mesh, level, &sharp),
                        false => subdivide::subdivide(&mesh, level, &sharp),
                    };
                    match made {
                        Ok(m) => with_net(g, g.net.after(&m)),
                        Err(_) => {
                            me.note(
                                "three or more faces share an edge, so it cannot be rounded off",
                            );
                            (**g).clone()
                        }
                    }
                })
            }
            "MergeByDistance" => {
                let near = self.number(n, "Distance");
                self.all_in(n, first, &mut |me, g| {
                    let mut out = (**g).clone();
                    let c = me.ctx(g, Part::Net, On::Point);
                    let which = me.chosen_of(n, &c);
                    me.done(&c);
                    if c.n > 0 {
                        let to = solids::close(&g.net.p, near, &|i| which[i]);
                        let mut net = g.net.clone();
                        net.p = solids::amid(&g.net.p, &to);
                        out.net = solids::joined(&net, &to);
                    }
                    let c = me.ctx(g, Part::Cloud, On::Point);
                    let which = me.chosen_of(n, &c);
                    me.done(&c);
                    if c.n > 0 {
                        let to = solids::close(&g.cloud.p, near, &|i| which[i]);
                        let left = (0..c.n as u32).filter(|i| to[*i as usize] == *i);
                        let mut cloud = g.cloud.clone();
                        cloud.p = solids::amid(&g.cloud.p, &to);
                        out.cloud = cloud.made_of(&left.collect::<Vec<_>>());
                    }
                    out
                })
            }
            "ScaleElements" => {
                let on = if n.at.n("custom1") == 1 {
                    On::Edge
                } else {
                    On::Face
                };
                let one_way = match input(&n.at, "Scale Mode") {
                    Some(_) => self.choice(n, "Scale Mode", "") == 1,
                    None => n.at.n("custom2") == 1,
                };
                self.all_in(n, first, &mut |me, g| {
                    let c = me.ctx(g, Part::Net, on);
                    let which = me.chosen_of(n, &c);
                    let s = me.get(n, "Scale", &c);
                    let mid = me.get_or(n, "Center", &c, |me| me.places(&c));
                    let axis = me.get(n, "Axis", &c);
                    me.done(&c);
                    let mut net = g.net.clone();
                    for (all, points) in solids::pieces(&g.net, &which, on) {
                        let mean =
                            |v: &Col| all.iter().map(|i| at(v, *i)).sum::<V>() / all.len() as f64;
                        let (s, o) = (mean(&s).x, vec(mean(&mid)));
                        let way = vec(mean(&axis)).normalize_or_zero();
                        for p in points {
                            let d = g.net.p[p as usize] - o;
                            net.p[p as usize] = match one_way {
                                true => o + d + way * d.dot(way) * (s - 1.0),
                                false => o + d * s,
                            };
                        }
                    }
                    with_net(g, net)
                })
            }
            "ConvexHull" => {
                let g = self.get_shape(n, first);
                let g = self.real(&g);
                let p: Vec<DVec3> = [&g.net.p, &g.lines.p, &g.cloud.p]
                    .into_iter()
                    .flatten()
                    .copied()
                    .collect();
                let mut out = only_net(solids::hull(&p).unwrap_or_default());
                out.materials = g.materials.iter().take(1).copied().collect();
                out
            }
            "BoundBox" => {
                let g = self.get_shape(n, first);
                match solids::bounds(&g, false) {
                    Some((low, high)) => {
                        let mut net = solids::cuboid(high - low, [2; 3]);
                        net.turned(&DMat4::from_translation((low + high) / 2.0));
                        only_net(net)
                    }
                    None => Geo::default(),
                }
            }
            "MeshBoolean" => return Some(vec![("", self.cut(n))]),
            "DistributePointsOnFaces" => self.all_in(n, first, &mut |me, g| me.scattered(n, g)),
            "MeshToPoints" => {
                let on = match Self::setting(n, "mode") {
                    1 => On::Edge,
                    2 => On::Face,
                    3 => On::Corner,
                    _ => On::Point,
                };
                self.all_in(n, first, &mut |me, g| me.as_points(n, g, (Part::Net, on)))
            }
            "PointsToVertices" => self.all_in(n, first, &mut |me, g| {
                let c = me.ctx(g, Part::Cloud, On::Point);
                let which = me.chosen_of(n, &c);
                me.done(&c);
                let from = (0..c.n as u32).filter(|i| which[*i as usize]);
                let left = g.cloud.made_of(&from.collect::<Vec<_>>());
                let mut out = with_net(g, Net::default());
                out.net.p = left.p;
                out.net.attrs = left.attrs;
                out.cloud = Cloud::default();
                out
            }),
            "DuplicateElements" => return Some(vec![("", self.again(n, first))]),
            _ => return None,
        };
        Some(vec![("", g)])
    }

    fn real(&mut self, g: &Rc<Geo>) -> Geo {
        if g.copies.of.is_empty() {
            return (**g).clone();
        }
        g.real(MOST).unwrap_or_else(|| {
            self.note("the copies are too many to become one mesh; they were left out");
            Geo {
                copies: Copies::default(),
                ..(**g).clone()
            }
        })
    }

    fn cut(&mut self, n: &Node<'a>) -> Geo {
        let op = match n.at.n("custom1") {
            0 => csg::BoolOp::Intersection,
            1 => csg::BoolOp::Union,
            _ => csg::BoolOp::Difference,
        };
        let mut all = Vec::new();
        if op == csg::BoolOp::Difference {
            let g = self.get_shape(n, "Mesh 1");
            all.push(self.real(&g));
        }
        for g in self.get_shapes(n, "Mesh 2") {
            // Each copy is a solid of its own.
            let mut apart = Vec::new();
            g.leaves(DMat4::IDENTITY, 0, &mut |g, m| {
                if !g.net.faces.is_empty() {
                    let mut g = only_net(g.net.clone());
                    g.turned(&m);
                    if m.determinant() < 0.0 {
                        g.net = solids::flipped(&g.net, &|_| true);
                    }
                    apart.push(g);
                }
            });
            if !g.net.faces.is_empty() {
                all.push(Geo {
                    net: g.net.clone(),
                    materials: g.materials.clone(),
                    ..Geo::default()
                });
            }
            all.extend(apart);
        }
        // All by the same numbers for materials.
        let mut whole = Geo::default();
        let mut meshes = Vec::new();
        for g in &all {
            let before = whole.net.faces.len();
            whole.add(&only(g));
            let mut m = whole.net.mesh();
            m.faces.drain(..before);
            m.colors.clear();
            meshes.push(m);
        }
        let empty = Geo {
            materials: whole.materials.clone(),
            ..Geo::default()
        };
        if meshes.is_empty() {
            return empty;
        }
        let Some(kernel) = csg::default_kernel() else {
            self.note("this build has no booleans");
            return whole;
        };
        let part = |mesh| csg::Operand { mesh, tag: None };
        let tools: Vec<_> = meshes[1..].iter().map(part).collect();
        if tools.is_empty() || meshes[0].faces.is_empty() {
            return match meshes[0].faces.is_empty() {
                true => empty,
                false => whole,
            };
        }
        match csg::boolean(kernel, op, part(&meshes[0]), &tools) {
            Ok(m) => Geo {
                net: whole.net.after(&m),
                ..empty
            },
            Err(csg::CsgError::Empty) => empty,
            Err(csg::CsgError::NotClosed { .. }) => {
                self.note("a boolean needs closed meshes, and one of these has openings");
                all.swap_remove(0)
            }
            Err(e) => {
                self.note(format!("a boolean failed: {e}"));
                all.swap_remove(0)
            }
        }
    }

    /// Points by chance over faces, as dense as is told.
    fn scattered(&mut self, n: &Node<'a>, g: &Rc<Geo>) -> Geo {
        let mut out = Geo {
            copies: g.copies.clone(),
            ..Geo::default()
        };
        let net = &g.net;
        if net.faces.is_empty() {
            return out;
        }
        let apart = n.at.n("custom1") == 1;
        let c = self.ctx(g, Part::Net, On::Face);
        let which = self.chosen_of(n, &c);
        self.done(&c);
        let c = self.ctx(g, Part::Net, On::Corner);
        let (dense, factor, near) = match apart {
            true => {
                let most = self.number(n, "Density Max");
                let f = self.get(n, "Density Factor", &c);
                (
                    Rc::new(vec![V::splat(most)]),
                    f,
                    self.number(n, "Distance Min"),
                )
            }
            false => (self.get(n, "Density", &c), Rc::new(vec![V::ONE]), 0.0),
        };
        self.done(&c);
        let seed = self.number(n, "Seed") as i64 as u32;
        // Every point: its face, its corners and how they are mixed.
        let mut all: Vec<(u32, [u32; 3], DVec3)> = Vec::new();
        let (mut t, mut first) = (0u32, 0u32);
        for (i, f) in net.faces.iter().enumerate() {
            let p: Vec<DVec3> = f.iter().map(|i| net.p[*i as usize]).collect();
            if which[i] {
                for k in triangulate_polygon(&p, net.wide(f).normalize_or_zero()) {
                    t += 1;
                    let [a, b, c] = k.map(|k| p[k as usize]);
                    let corners = k.map(|k| first + k);
                    let area = (b - a).cross(c - a).length() / 2.0;
                    let d = corners
                        .iter()
                        .map(|c| at(&dense, *c as usize).x)
                        .sum::<f64>()
                        / 3.0;
                    let want = area * d.max(0.0);
                    let many =
                        want.floor() + f64::from(u8::from(luck([seed, t, 1, 0]) < want.fract()));
                    if all.len() as f64 + many > MOST as f64 {
                        self.note("so many points are spread that the rest was left out");
                        break;
                    }
                    for j in 0..many as u32 {
                        let (mut u, mut v) = (luck([seed, t, 2, j]), luck([seed, t, 3, j]));
                        if u + v > 1.0 {
                            (u, v) = (1.0 - u, 1.0 - v);
                        }
                        all.push((i as u32, corners, DVec3::new(1.0 - u - v, u, v)));
                    }
                }
            }
            first += f.len() as u32;
        }
        let who: Vec<u32> = net.faces.iter().flatten().copied().collect();
        let place = |a: &(u32, [u32; 3], DVec3)| -> DVec3 {
            (0..3)
                .map(|k| net.p[who[a.1[k] as usize] as usize] * a.2[k])
                .sum()
        };
        if apart {
            // In an order by chance, so that none is favoured.
            let mut order: Vec<usize> = (0..all.len()).collect();
            let key = |i: &usize| (luck([seed, *i as u32, 4, 0]) * 1e15) as u64;
            order.sort_by_cached_key(key);
            let places: Vec<DVec3> = order.iter().map(|i| place(&all[*i])).collect();
            let to = solids::close(&places, near.max(0.0), &|_| near > 0.0);
            let mut keep = vec![false; all.len()];
            for (k, i) in order.iter().enumerate() {
                let f: f64 = (0..3)
                    .map(|c| at(&factor, all[*i].1[c] as usize).x * all[*i].2[c])
                    .sum();
                keep[*i] = to[k] as usize == k && luck([seed, *i as u32, 5, 0]) <= f;
            }
            let mut i = 0;
            all.retain(|_| {
                i += 1;
                keep[i - 1]
            });
        }
        out.cloud.p = all.iter().map(place).collect();
        for (name, a) in &net.attrs {
            if [MATERIAL, SMOOTH].contains(&name.as_str()) {
                continue;
            }
            let v = net.carried(&a.v, a.on, On::Corner, a.yes);
            let mix = |p: &(u32, [u32; 3], DVec3)| {
                let m: V = (0..3).map(|k| at(&v, p.1[k] as usize) * p.2[k]).sum();
                if a.yes {
                    bit(m.x > 0.5)
                } else {
                    m
                }
            };
            let v = all.iter().map(mix).collect();
            let (on, yes) = (On::Point, a.yes);
            out.cloud.attrs.insert(name.clone(), Attr { on, v, yes });
        }
        let normals = net.normals(On::Corner);
        let normal = |p: &(u32, [u32; 3], DVec3)| -> DVec3 {
            let n: DVec3 = (0..3).map(|k| normals[p.1[k] as usize] * p.2[k]).sum();
            n.normalize_or(DVec3::Z)
        };
        let n3: Vec<DVec3> = all.iter().map(normal).collect();
        let euler_out = n.at.list("outputs");
        let euler_out = euler_out
            .iter()
            .any(|s| s.s("name") == "Rotation" && s.n("type") == VECTOR);
        let spins = n3.iter().map(|n| {
            let q = stand(*n);
            if euler_out {
                of3(to_euler(q))
            } else {
                q.into()
            }
        });
        let spins = spins.collect();
        let id = all
            .iter()
            .enumerate()
            .map(|(k, p)| V::splat((luck([seed, p.0, k as u32, 6]) * 2e9).floor()));
        let on = On::Point;
        let id: Vec<V> = id.collect();
        let many = all.len();
        let cloud = Part::Cloud;
        Self::put(&mut out, cloud, "id", (on, id), false);
        Self::put(
            &mut out,
            cloud,
            RADIUS,
            (on, vec![V::splat(0.05); many]),
            false,
        );
        let n3 = n3.into_iter().map(of3).collect();
        Self::put(&mut out, cloud, &Self::mark(n, "Normal"), (on, n3), false);
        Self::put(
            &mut out,
            cloud,
            &Self::mark(n, "Rotation"),
            (on, spins),
            false,
        );
        self.note("points spread over faces are as dense as in Blender, but at other places");
        out
    }

    fn as_points(&mut self, n: &Node<'a>, g: &Rc<Geo>, (part, on): (Part, On)) -> Geo {
        let c = self.ctx(g, part, on);
        let which = self.chosen_of(n, &c);
        let p = self.get_or(n, "Position", &c, |me| me.places(&c));
        let r = self.get(n, "Radius", &c);
        self.done(&c);
        let from = (0..c.n as u32).filter(|i| which[*i as usize]);
        let from: Vec<u32> = from.collect();
        let mut out = match part {
            Part::Copies => Geo::default(),
            _ => Geo {
                copies: g.copies.clone(),
                ..Geo::default()
            },
        };
        out.cloud.p = from.iter().map(|i| vec(at(&p, *i as usize))).collect();
        out.cloud.attrs = on_points(g, part, &from, on);
        let r = from.iter().map(|i| at(&r, *i as usize)).collect();
        Self::put(&mut out, Part::Cloud, RADIUS, (On::Point, r), false);
        out
    }

    /// The same once more, and once more.
    fn again(&mut self, n: &Node<'a>, first: &str) -> Geo {
        let on = On::of(Self::setting(n, "domain"));
        let g = self.get_shape(n, first);
        let name = Self::mark(n, "Duplicate Index");
        let mut out = Geo {
            materials: g.materials.clone(),
            ..Geo::default()
        };
        for part in PARTS {
            let fits = match (part, on) {
                (Part::Copies, on) => on == On::Copy,
                (Part::Lines, on) => matches!(on, On::Curve | On::Point),
                (Part::Cloud, on) => on == On::Point,
                (_, on) => matches!(on, On::Point | On::Edge | On::Face),
            };
            if !fits || g.main(part) == 0 {
                continue;
            }
            let c = self.ctx(&g, part, on);
            let which = self.chosen_of(n, &c);
            let many = self.get(n, "Amount", &c);
            self.done(&c);
            let (mut from, mut number) = (Vec::new(), Vec::new());
            for i in (0..c.n).filter(|i| which[*i]) {
                for k in 0..at(&many, i).x.max(0.0) as usize {
                    if from.len() < MOST {
                        from.push(i as u32);
                        number.push(V::splat(k as f64));
                    }
                }
            }
            let (to, to_on) = match (part, on) {
                (Part::Copies, _) => {
                    out.copies = g.copies.made_of(&from);
                    (Part::Copies, On::Copy)
                }
                (Part::Lines, On::Curve) => {
                    let spans = g.lines.spans();
                    let mut points = Vec::new();
                    for i in &from {
                        let (a, b) = spans[*i as usize];
                        points.extend((a..b).map(|k| (k as u32, k as u32, 0.0)));
                    }
                    let n = from.iter().map(|i| g.lines.n[*i as usize]).collect();
                    out.lines = g.lines.made_of(n, &from, &points);
                    (Part::Lines, On::Curve)
                }
                (Part::Net, On::Face | On::Edge) => {
                    let (edges, _) = g.net.edges();
                    let mut start = vec![0u32];
                    for f in &g.net.faces {
                        start.push(start[start.len() - 1] + f.len() as u32);
                    }
                    let (mut points, mut faces, mut wires) = (Vec::new(), Vec::new(), Vec::new());
                    let mut corners = Vec::new();
                    for i in &from {
                        let i = *i as usize;
                        let now = points.len() as u32;
                        if on == On::Face {
                            let f = &g.net.faces[i];
                            points.extend(f);
                            faces.push((now..now + f.len() as u32).collect());
                            corners.extend(start[i]..start[i + 1]);
                        } else {
                            points.extend([edges[i].0, edges[i].1]);
                            wires.push((now, now + 1));
                        }
                    }
                    let of: &[u32] = if on == On::Face { &from } else { &[] };
                    out.net = g.net.made_of(&points, faces, (of, &corners), wires);
                    (Part::Net, on)
                }
                _ => {
                    let p = match part {
                        Part::Net => &g.net.p,
                        Part::Lines => &g.lines.p,
                        _ => &g.cloud.p,
                    };
                    let cloud = Cloud {
                        p: from.iter().map(|i| p[*i as usize]).collect(),
                        attrs: on_points(&g, part, &from, On::Point),
                    };
                    out.cloud.add(&cloud);
                    (Part::Cloud, On::Point)
                }
            };
            Self::put(&mut out, to, &name, (to_on, number), false);
        }
        out
    }

    /// Nodes that change curves.
    fn curves(&mut self, n: &Node<'a>, kind: &str, first: &str) -> Option<Made> {
        let g = match kind {
            "ResampleCurve" | "CurveToPoints" => {
                let how = self.choice(n, "Mode", "mode");
                self.all_in(n, first, &mut |me, g| {
                    let c = me.ctx(g, Part::Lines, On::Curve);
                    let which = me.chosen_of(n, &c);
                    let (many, part) = (me.get(n, "Count", &c), me.get(n, "Length", &c));
                    me.done(&c);
                    let many = |i: usize, long: f64| match how {
                        _ if !which[i] => None,
                        0 => Some(at(&many, i).x.max(1.0) as usize),
                        1 => {
                            let parts = (long / at(&part, i).x.max(1e-6)).floor();
                            let more = if g.lines.closed[i] { 0.0 } else { 1.0 };
                            Some((parts + more).clamp(1.0, 1e6) as usize)
                        }
                        _ => None,
                    };
                    if kind == "ResampleCurve" {
                        let mut l = lines::resampled(&g.lines, &many);
                        l.attrs.remove(AHEAD);
                        return with_lines(g, l);
                    }
                    // The ways are those of the line as it was, and not of the points left.
                    let mut l = lines::resampled(&lines::marked(&g.lines, true), &many);
                    let mut way = |name: &str| -> Vec<DVec3> {
                        let v = l.attrs.remove(name).map_or(Vec::new(), |a| a.v);
                        v.into_iter().map(|v| vec(v).normalize_or_zero()).collect()
                    };
                    let (ahead, across) = (way(AHEAD), way(ACROSS));
                    let spins: Vec<V> = match me.old_turns(n) {
                        true => {
                            let all = lines::turns(&ahead, &across).into_iter();
                            all.map(|q| of3(to_euler(turn(q)))).collect()
                        }
                        false => lines::turns(&ahead, &across),
                    };
                    let from: Vec<u32> = (0..l.p.len() as u32).collect();
                    let whole = only_lines(l);
                    let mut out = Geo {
                        copies: g.copies.clone(),
                        ..Geo::default()
                    };
                    out.cloud.p.clone_from(&whole.lines.p);
                    out.cloud.attrs = on_points(&whole, Part::Lines, &from, On::Point);
                    for (name, v) in [
                        ("Tangent", ahead.into_iter().map(of3).collect()),
                        ("Normal", across.into_iter().map(of3).collect()),
                        ("Rotation", spins),
                    ] {
                        let name = Self::mark(n, name);
                        Self::put(&mut out, Part::Cloud, &name, (On::Point, v), false);
                    }
                    out
                })
            }
            "CurveToMesh" => {
                let shape = self.get_shape(n, "Profile Curve");
                let none = match input(&n.at, "Profile Curve") {
                    Some(s) => !n.sc.tree.links.contains_key(&s.id()),
                    None => true,
                };
                let caps = yes(self.one(n, "Fill Caps"));
                self.all_in(n, first, &mut |me, g| {
                    let c = me.ctx(g, Part::Lines, On::Point);
                    // Where there is a scale it takes the place of the lines' own radius.
                    let scale = match input(&n.at, "Scale") {
                        Some(_) => Some(me.get(n, "Scale", &c)),
                        None => g.lines.attrs.get(RADIUS).map(|a| Rc::new(a.v.clone())),
                    };
                    me.done(&c);
                    let shape = (!none).then_some(&shape.lines);
                    let net = lines::tubes(&g.lines, shape, scale.as_ref().map(|s| &s[..]), caps);
                    let mut out = with_lines(g, Lines::default());
                    out.net = net;
                    out
                })
            }
            "ReverseCurve" => self.all_in(n, first, &mut |me, g| {
                let c = me.ctx(g, Part::Lines, On::Curve);
                let which = me.chosen_of(n, &c);
                me.done(&c);
                with_lines(g, lines::reversed(&g.lines, &|i| which[i]))
            }),
            "SubdivideCurve" => self.all_in(n, first, &mut |me, g| {
                let c = me.ctx(g, Part::Lines, On::Point);
                let cuts = me.get(n, "Cuts", &c);
                me.done(&c);
                let cuts = |i: usize| at(&cuts, i).x.max(0.0) as usize;
                with_lines(g, lines::subdivided(&g.lines, &cuts))
            }),
            "TrimCurve" => {
                let by_length = Self::setting(n, "mode") == 1;
                let names = match by_length {
                    true => ["Start_001", "End_001"],
                    false => ["Start", "End"],
                };
                self.all_in(n, first, &mut |me, g| {
                    let c = me.ctx(g, Part::Lines, On::Curve);
                    let which = me.chosen_of(n, &c);
                    let [a, b] = names.map(|k| me.get(n, k, &c));
                    me.done(&c);
                    let part = |i: usize, long: f64| {
                        let s = if by_length { 1.0 } else { long };
                        which[i].then(|| (at(&a, i).x * s, at(&b, i).x * s))
                    };
                    with_lines(g, lines::trimmed(&lines::marked(&g.lines, false), &part))
                })
            }
            "FilletCurve" => {
                let poly = self.choice(n, "Mode", "mode") == 1;
                let limit = yes(self.one(n, "Limit Radius"));
                self.all_in(n, first, &mut |me, g| {
                    let c = me.ctx(g, Part::Lines, On::Point);
                    let (r, k) = (me.get(n, "Radius", &c), me.get(n, "Count", &c));
                    me.done(&c);
                    let parts = |i: usize| poly.then(|| at(&k, i).x.max(1.0) as usize);
                    let l = lines::rounded(&g.lines, &|i| at(&r, i).x, &parts, limit);
                    with_lines(g, l)
                })
            }
            "FillCurve" => {
                let plain = self.choice(n, "Mode", "mode") == 1;
                self.all_in(n, first, &mut |_, g| {
                    let mut out = with_lines(g, Lines::default());
                    out.net = lines::filled(&g.lines, plain);
                    out
                })
            }
            "MeshToCurve" => self.all_in(n, first, &mut |me, g| {
                let c = me.ctx(g, Part::Net, On::Edge);
                let which = me.chosen_of(n, &c);
                me.done(&c);
                let mut out = with_net(g, Net::default());
                out.lines = lines::of_edges(&g.net, &which);
                out
            }),
            "PointsToCurves" => self.all_in(n, first, &mut |me, g| {
                let c = me.ctx(g, Part::Cloud, On::Point);
                let (of, w) = (me.get(n, "Curve Group ID", &c), me.get(n, "Weight", &c));
                me.done(&c);
                let mut order: Vec<u32> = (0..c.n as u32).collect();
                let key = |i: &u32| (at(&of, *i as usize).x, at(&w, *i as usize).x);
                order.sort_by(|a, b| {
                    let (a, b) = (key(a), key(b));
                    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
                });
                let p = g.cloud.made_of(&order);
                let mut out = Geo {
                    copies: g.copies.clone(),
                    ..Geo::default()
                };
                out.lines.p = p.p;
                out.lines.attrs = p.attrs;
                let mut last = f64::NAN;
                for i in &order {
                    let now = key(i).0;
                    if now != last {
                        out.lines.n.push(0);
                        out.lines.closed.push(false);
                        last = now;
                    }
                    if let Some(n) = out.lines.n.last_mut() {
                        *n += 1;
                    }
                }
                out
            }),
            _ => return None,
        };
        Some(vec![("", g)])
    }

    fn old_turns(&self, n: &Node<'a>) -> bool {
        let all = n.at.list("outputs");
        let turn = all.iter().find(|s| s.s("name") == "Rotation");
        turn.is_some_and(|s| s.n("type") == VECTOR)
    }

    /// Nodes about copies and other things.
    fn copied(&mut self, n: &Node<'a>, kind: &str, first: &str) -> Option<Made> {
        let g = match kind {
            "JoinGeometry" => {
                let mut out = Geo::default();
                for g in self.get_shapes(n, first) {
                    out.add(&g);
                }
                out
            }
            "InstanceOnPoints" => {
                let of = self.get_shape(n, "Instance");
                self.all_in(n, first, &mut |me, g| me.on_points(n, g, &of))
            }
            "RealizeInstances" => {
                let g = self.get_shape(n, first);
                let all = match input(&n.at, "Realize All") {
                    Some(_) => yes(self.one(n, "Realize All")),
                    None => true,
                };
                if !all {
                    self.note("all copies were made real, not only some");
                }
                self.real(&g)
            }
            "GeometryToInstance" => {
                let g = self.get_shape(n, first);
                let mut out = Geo::default();
                out.copies.of.push((g, DMat4::IDENTITY));
                out
            }
            "RotateInstances" | "ScaleInstances" | "TranslateInstances" => {
                let g = self.get_shape(n, first);
                let c = self.ctx(&g, Part::Copies, On::Copy);
                let which = self.chosen_of(n, &c);
                let own = self.get(n, "Local Space", &c);
                let (by, mid) = match kind {
                    "RotateInstances" => {
                        (self.spin(n, "Rotation", &c), self.get(n, "Pivot Point", &c))
                    }
                    "ScaleInstances" => (self.get(n, "Scale", &c), self.get(n, "Center", &c)),
                    _ => (self.get(n, "Translation", &c), Rc::new(vec![V::ZERO])),
                };
                self.done(&c);
                let mut out = (*g).clone();
                for i in (0..c.n).filter(|i| which[*i]) {
                    let (by, mid) = (at(&by, i), DMat4::from_translation(vec(at(&mid, i))));
                    let m = match kind {
                        "RotateInstances" => DMat4::from_quat(turn(by)),
                        "ScaleInstances" => DMat4::from_scale(vec(by)),
                        _ => DMat4::from_translation(vec(by)),
                    };
                    let m = mid * m * mid.inverse();
                    let was = out.copies.of[i].1;
                    out.copies.of[i].1 = if yes(at(&own, i)) { was * m } else { m * was };
                }
                out
            }
            "StringToCurves" => return Some(self.written(n)),
            "SetInstanceTransform" => {
                let g = self.get_shape(n, first);
                self.put_by_matrix(n, &g)
            }
            "InstancesToPoints" => {
                let g = self.get_shape(n, first);
                self.as_points(n, &g, (Part::Copies, On::Copy))
            }
            "SplitToInstances" => {
                let on = On::of(n.at.n("custom1"));
                let g = self.get_shape(n, first);
                let mut out = Geo::default();
                let mut names = Vec::new();
                for part in SOLID {
                    let fits = on == On::Point || part == Self::part(&g, on);
                    if !fits || g.main(part) == 0 {
                        continue;
                    }
                    let c = self.ctx(&g, part, on);
                    let which = self.chosen_of(n, &c);
                    let of = self.get(n, "Group ID", &c);
                    self.done(&c);
                    let key = |i: usize| at(&of, i).x as i64;
                    let all: BTreeSet<i64> = (0..c.n).filter(|i| which[*i]).map(key).collect();
                    for k in all.into_iter().take(20_000) {
                        let keep: Vec<bool> = (0..c.n).map(|i| which[i] && key(i) == k).collect();
                        let mut one = Geo {
                            materials: g.materials.clone(),
                            ..Geo::default()
                        };
                        remain(&g, part, on, 0, &keep, &mut one);
                        out.copies.of.push((Rc::new(one), DMat4::IDENTITY));
                        names.push(V::splat(k as f64));
                    }
                }
                let name = Self::mark(n, "Group ID");
                Self::put(&mut out, Part::Copies, &name, (On::Copy, names), false);
                out
            }
            "ObjectInfo" => {
                let Some(o) = self.get_thing(n, "Object") else {
                    return Some(vec![("Geometry", Geo::default())]);
                };
                let Some(g) = self.object(&o) else {
                    return Some(vec![("Geometry", Geo::default())]);
                };
                let relative = Self::setting(n, "transform_space") == 1;
                let m = match relative {
                    true => self.others.seen(&o),
                    false => DMat4::IDENTITY,
                };
                if yes(self.one(n, "As Instance")) {
                    let mut out = Geo::default();
                    out.copies.of.push((g, m));
                    out
                } else {
                    let mut g = (*g).clone();
                    if relative {
                        g.turned(&m);
                        if m.determinant() < 0.0 {
                            g.net = solids::flipped(&g.net, &|_| true);
                        }
                    }
                    g
                }
            }
            "CollectionInfo" => self.collection(n),
            "ForeachGeometryElementOutput" => return Some(self.for_each(n)),
            "SortElements" => {
                let on = On::of(Self::setting(n, "domain").max(n.at.n("custom1")));
                let g = self.get_shape(n, first);
                self.sorted(n, &g, on)
            }
            _ => return None,
        };
        Some(vec![("", g)])
    }

    /// Puts the elements of a shape in another order.
    fn sorted(&mut self, n: &Node<'a>, g: &Rc<Geo>, on: On) -> Geo {
        let mut out = (**g).clone();
        for part in PARTS {
            let fits = match part {
                Part::Copies => on == On::Copy,
                Part::Lines => on == On::Curve,
                Part::Cloud => on == On::Point,
                Part::Net => on == On::Point || on == On::Face,
            };
            if !fits || g.main(part) == 0 {
                continue;
            }
            let c = self.ctx(g, part, on);
            let which = self.chosen_of(n, &c);
            let (of, w) = (self.get(n, "Group ID", &c), self.get(n, "Sort Weight", &c));
            self.done(&c);
            let places: Vec<u32> = (0..c.n as u32).filter(|i| which[*i as usize]).collect();
            let mut by = places.clone();
            let key = |i: &u32| (at(&of, *i as usize).x, at(&w, *i as usize).x);
            by.sort_by(|a, b| {
                let (a, b) = (key(a), key(b));
                a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
            });
            let mut order: Vec<u32> = (0..c.n as u32).collect();
            for (to, from) in places.iter().zip(by) {
                order[*to as usize] = from;
            }
            match part {
                Part::Cloud => out.cloud = g.cloud.made_of(&order),
                Part::Copies => out.copies = g.copies.made_of(&order),
                Part::Lines => {
                    let spans = g.lines.spans();
                    let spans = order.iter().map(|i| spans[*i as usize]);
                    let points: Vec<_> = spans.clone().flat_map(|(a, b)| a..b).collect();
                    let points: Vec<_> =
                        points.iter().map(|i| (*i as u32, *i as u32, 0.0)).collect();
                    let n = spans.map(|(a, b)| b - a).collect();
                    out.lines = g.lines.made_of(n, &order, &points);
                }
                Part::Net => {
                    let net = &g.net;
                    let mut starts = vec![0u32];
                    for f in &net.faces {
                        starts.push(starts[starts.len() - 1] + f.len() as u32);
                    }
                    let all: Vec<u32> = (0..net.faces.len() as u32).collect();
                    let (points, faces) = match on {
                        On::Point => (order, all),
                        _ => ((0..net.p.len() as u32).collect(), order),
                    };
                    let mut to = vec![0u32; net.p.len()];
                    for (i, p) in points.iter().enumerate() {
                        to[*p as usize] = i as u32;
                    }
                    let moved = |i: &u32| to[*i as usize];
                    let made = faces
                        .iter()
                        .map(|f| net.faces[*f as usize].iter().map(moved).collect());
                    let corners: Vec<u32> = faces
                        .iter()
                        .flat_map(|f| starts[*f as usize]..starts[*f as usize + 1])
                        .collect();
                    let wires = net.wires.iter().map(|w| edge(moved(&w.0), moved(&w.1)));
                    let (made, wires) = (made.collect(), wires.collect());
                    out.net = net.made_of(&points, made, (&faces, &corners), wires);
                }
            }
        }
        out
    }

    /// A zone that is gone through once for each element of a shape.
    fn for_each(&mut self, n: &Node<'a>) -> Made {
        let Some(begin) = Self::start(&n.sc, &n.at, "GeometryNodeForeachGeometryElementInput")
        else {
            return vec![("", Geo::default())];
        };
        let begin = Node {
            at: begin,
            sc: n.sc.clone(),
        };
        let on = On::of(Self::setting(n, "domain"));
        let g = self.get_shape(&begin, "Geometry");
        let (mut out, mut made) = ((*g).clone(), Geo::default());
        let mut rounds = 0;
        for part in PARTS {
            let fits = match part {
                Part::Copies => on == On::Copy,
                Part::Lines => on == On::Point || on == On::Curve,
                Part::Cloud => on == On::Point,
                Part::Net => !matches!(on, On::Copy | On::Curve),
            };
            if !fits || g.main(part) == 0 {
                continue;
            }
            let c = self.ctx(&g, part, on);
            let which = self.chosen_of(&begin, &c);
            let given = begin
                .at
                .list("inputs")
                .into_iter()
                .filter(|s| s.s("identifier").starts_with("Input_") && is_field(s.n("type")));
            let given: Vec<_> = given.map(|s| (s, self.col(&s, &begin.sc, &c))).collect();
            self.done(&c);
            let main =
                n.at.list("inputs")
                    .into_iter()
                    .filter(|s| s.s("identifier").starts_with("Main_") && is_field(s.n("type")));
            let mut main: Vec<_> = main.map(|s| (s, vec![V::ZERO; c.n])).collect();
            for i in (0..c.n).filter(|i| which[*i]) {
                rounds += 1;
                if rounds > EACH {
                    self.note(format!(
                        "a zone for each element was done for the first {EACH} only"
                    ));
                    break;
                }
                let sc = self.round(&n.sc, &n.at, i as i64);
                let mut one: HashMap<String, V> = HashMap::new();
                one.insert("Index".into(), V::splat(i as f64));
                for (s, v) in &given {
                    one.insert(s.s("identifier"), at(v, i));
                }
                self.each.insert(sc.id, one);
                let element = alone(&g, part, on, i);
                let key = (begin.at.id(), sc.id);
                self.shapes
                    .insert(key, Rc::new(vec![("Element".into(), Rc::new(element))]));
                let end = Node { at: n.at, sc };
                for (s, v) in &mut main {
                    v[i] = self.one(&end, &s.s("identifier"));
                }
                let shapes = n.at.list("inputs").into_iter().find(|s| {
                    s.s("identifier").starts_with("Generation_") && s.n("type") == GEOMETRY
                });
                if let Some(s) = shapes {
                    let own = self.shape(&s, &end.sc);
                    let mut own = (*own).clone();
                    self.generated(n, &end, &mut own);
                    made.add(&own);
                }
            }
            for (s, v) in main {
                let name = Self::mark(n, &s.s("identifier"));
                Self::put(&mut out, part, &name, (on, v), s.n("type") == YES);
            }
        }
        vec![("Geometry", out), ("Generation_0", made)]
    }

    /// Keeps the values that come with what one round has made.
    fn generated(&mut self, n: &Node<'a>, end: &Node<'a>, own: &mut Geo) {
        let all =
            n.at.list("inputs")
                .into_iter()
                .filter(|s| s.s("identifier").starts_with("Generation_") && is_field(s.n("type")));
        let g = Rc::new(own.clone());
        for s in all {
            for part in PARTS.into_iter().filter(|p| g.main(*p) > 0) {
                let on = if part == Part::Copies {
                    On::Copy
                } else {
                    On::Point
                };
                let c = self.ctx(&g, part, on);
                let v = self.col(&s, &end.sc, &c);
                self.done(&c);
                let v = (0..c.n).map(|i| at(&v, i)).collect();
                let name = Self::mark(n, &s.s("identifier"));
                Self::put(own, part, &name, (on, v), s.n("type") == YES);
            }
        }
    }

    fn on_points(&mut self, n: &Node<'a>, g: &Rc<Geo>, of: &Rc<Geo>) -> Geo {
        let mut out = Geo {
            copies: g.copies.clone(),
            ..Geo::default()
        };
        let pick_any = yes(self.one(n, "Pick Instance"));
        for part in SOLID {
            if g.main(part) == 0 {
                continue;
            }
            let c = self.ctx(g, part, On::Point);
            let which = self.chosen_of(n, &c);
            let p = self.places(&c);
            let (q, s) = (self.spin(n, "Rotation", &c), self.get(n, "Scale", &c));
            let index = self.get_or(n, "Instance Index", &c, |me| match pick_any {
                true => me.own_order(&c),
                false => Rc::new(vec![V::ZERO]),
            });
            self.done(&c);
            let mut made = Copies::default();
            let mut from = Vec::new();
            for i in (0..c.n).filter(|i| which[*i]) {
                if of.is_empty() || made.of.len() >= MOST / 8 {
                    break;
                }
                let m = DMat4::from_scale_rotation_translation(
                    vec(at(&s, i)),
                    turn(at(&q, i)),
                    vec(at(&p, i)),
                );
                let n = of.copies.of.len();
                let one = match pick_any {
                    true if n == 0 => continue,
                    true => {
                        let k = (at(&index, i).x as i64).rem_euclid(n as i64) as usize;
                        let (g, own) = &of.copies.of[k];
                        (g.clone(), m * *own)
                    }
                    false => (of.clone(), m),
                };
                made.of.push(one);
                from.push(i as u32);
            }
            for (name, mut a) in on_points(g, part, &from, On::Point) {
                if name != RADIUS {
                    a.on = On::Copy;
                    made.attrs.insert(name, a);
                }
            }
            out.copies.add(&made);
        }
        out
    }

    /// Where nothing is said which one, it is one after the other.
    fn own_order(&mut self, c: &Ctx) -> Col {
        match self.attr(c, "id") {
            Some(v) => v,
            None => Rc::new((0..c.n).map(|i| V::splat(i as f64)).collect()),
        }
    }

    /// The shape of another object.
    fn object(&mut self, o: &At<'a>) -> Option<Rc<Geo>> {
        if o.id() == self.object.id() {
            self.note("an object that takes itself was left out");
            return None;
        }
        if !matches!(o.n("type"), 1..=3) {
            return None;
        }
        let key = (o.id(), usize::MAX);
        if let Some(all) = self.shapes.get(&key) {
            return all.first().map(|a| a.1.clone());
        }
        let b: Body = self.others.body(o)?;
        let g = Rc::new(Geo::of_body(&b));
        self.shapes
            .insert(key, Rc::new(vec![(String::new(), g.clone())]));
        Some(g)
    }

    fn collection(&mut self, n: &Node<'a>) -> Geo {
        let Some(c) = self.get_thing(n, "Collection") else {
            return Geo::default();
        };
        let relative = Self::setting(n, "transform_space") == 1;
        let apart = yes(self.one(n, "Separate Children"));
        let reset = yes(self.one(n, "Reset Children"));
        let back = match relative {
            true => self.others.world().inverse(),
            false => DMat4::from_translation(-DVec3::from_array(c.v("dupli_ofs"))),
        };
        let world = self.others.world();
        let mut all: Vec<(String, Rc<Geo>, DMat4)> = Vec::new();
        for o in c.list("gobject").into_iter().filter_map(|g| g.go("ob")) {
            let g = self.object(&o).unwrap_or_default();
            let m = world * self.others.seen(&o);
            let m = if apart && reset {
                DMat4::IDENTITY
            } else {
                back * m
            };
            all.push((o.name(), g, m));
        }
        for c in c
            .list("children")
            .into_iter()
            .filter_map(|k| k.go("collection"))
        {
            let mut inner = Geo::default();
            self.gathered(&c, &world, 0, &mut inner);
            let m = if apart && reset {
                DMat4::IDENTITY
            } else {
                back
            };
            all.push((c.name(), Rc::new(inner), m));
        }
        let mut out = Geo::default();
        if apart {
            all.sort_by_key(|a| a.0.to_lowercase());
            out.copies.of = all.into_iter().map(|a| (a.1, a.2)).collect();
        } else {
            let mut inner = Geo::default();
            inner.copies.of = all.into_iter().map(|a| (a.1, a.2)).collect();
            out.copies.of.push((Rc::new(inner), DMat4::IDENTITY));
        }
        out
    }

    fn gathered(&mut self, c: &At<'a>, world: &DMat4, deep: usize, out: &mut Geo) {
        for o in c.list("gobject").into_iter().filter_map(|g| g.go("ob")) {
            if let Some(g) = self.object(&o) {
                let m = *world * self.others.seen(&o);
                out.copies.of.push((g, m));
            }
        }
        if deep < 16 {
            for c in c
                .list("children")
                .into_iter()
                .filter_map(|k| k.go("collection"))
            {
                self.gathered(&c, world, deep + 1, out);
            }
        }
    }

    /// The middle of an arc or a circle through points, its radius and normal.
    pub(super) fn get_center(&mut self, n: &Node<'a>, out: &str) -> V {
        let names = match &*n.at.s("idname") {
            "GeometryNodeCurveArc" => ["Start", "Middle", "End"],
            _ => ["Point 1", "Point 2", "Point 3"],
        };
        let p = names.map(|k| self.vector(n, k));
        match (lines::through(p[0], p[1], p[2]), out) {
            (Some(c), "Center") => of3(c.0),
            (Some(c), "Radius") => V::splat(c.1),
            (Some(c), _) => of3(c.2),
            (None, _) => V::ZERO,
        }
    }
}

/// Only its mesh.
fn only(g: &Geo) -> Geo {
    Geo {
        net: g.net.clone(),
        materials: g.materials.clone(),
        ..Geo::default()
    }
}

/// Puts what is kept of a part into `out`. `how`: 0 all goes, 1 points stay, 2 edges stay too.
/// One element of a shape by itself.
fn alone(g: &Geo, part: Part, on: On, i: usize) -> Geo {
    let mut out = Geo {
        materials: g.materials.clone(),
        ..Geo::default()
    };
    if part == Part::Net && on == On::Face {
        // By itself at once: a shape may have many.
        let f = &g.net.faces[i];
        let first: usize = g.net.faces[..i].iter().map(Vec::len).sum();
        let corners: Vec<u32> = (first..first + f.len()).map(|k| k as u32).collect();
        let own = vec![(0..f.len() as u32).collect()];
        out.net = g.net.made_of(f, own, (&[i as u32], &corners), Vec::new());
        return out;
    }
    let mut keep = vec![false; g.count(part, on)];
    keep[i] = true;
    remain(g, part, on, 0, &keep, &mut out);
    out
}

fn remain(g: &Geo, part: Part, on: On, how: i64, keep: &[bool], out: &mut Geo) {
    let chosen = || {
        let all = keep.iter().enumerate().filter(|k| *k.1);
        all.map(|k| k.0 as u32).collect::<Vec<_>>()
    };
    match part {
        Part::Cloud => out.cloud = g.cloud.made_of(&chosen()),
        Part::Copies => out.copies = g.copies.made_of(&chosen()),
        Part::Lines if on == On::Curve => out.lines = lines::kept(&g.lines, &|i| keep[i]),
        Part::Lines => out.lines = lines::without(&g.lines, &|i| !keep[i]),
        Part::Net => {
            let net = &g.net;
            let (edges, at) = net.edges();
            let all = |_: usize| true;
            let any = |_: Edge| true;
            out.net = match (on, how) {
                (On::Point, 0) => net.kept(&|i| keep[i], &any, &all),
                (On::Edge, 0) => {
                    let mut used = vec![false; net.p.len()];
                    for (e, _) in edges.iter().zip(keep).filter(|e| *e.1) {
                        used[e.0 as usize] = true;
                        used[e.1 as usize] = true;
                    }
                    net.kept(&|i| used[i], &|e| keep[at[&e] as usize], &all)
                }
                (_, 0) => {
                    let mut used = vec![false; net.p.len()];
                    let mut sides = BTreeSet::new();
                    for (f, _) in net.faces.iter().zip(keep).filter(|f| *f.1) {
                        for (k, a) in f.iter().enumerate() {
                            used[*a as usize] = true;
                            sides.insert(edge(*a, f[(k + 1) % f.len()]));
                        }
                    }
                    net.kept(&|i| used[i], &|e| sides.contains(&e), &|i| keep[i])
                }
                (_, 1) => {
                    let v: Vec<V> = keep.iter().map(|k| bit(*k)).collect();
                    let e: Vec<bool> = match on {
                        On::Edge => keep.to_vec(),
                        On::Point => edges
                            .iter()
                            .map(|e| keep[e.0 as usize] && keep[e.1 as usize])
                            .collect(),
                        _ => {
                            let e = net.carried(&v, on, On::Edge, true);
                            e.iter().map(|v| yes(*v)).collect()
                        }
                    };
                    let f = |i: usize| on != On::Face || keep[i];
                    net.kept(&all, &|e2| e[at[&e2] as usize], &f)
                }
                _ => {
                    let v: Vec<V> = keep.iter().map(|k| bit(*k)).collect();
                    let f = net.carried(&v, on, On::Face, true);
                    net.kept(&all, &any, &|i| yes(f[i]))
                }
            };
        }
    }
}
