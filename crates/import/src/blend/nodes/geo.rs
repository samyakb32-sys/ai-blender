//! What geometry nodes work on: a mesh, lines, loose points and copies, each with values that
//! belong to its points, edges, faces and so on.

use super::super::file::Place;
use super::super::mesh::{edge, read_tag, tag, Body, Edge};
use engine3d_geometry::{Face, Mesh};
use glam::{DMat4, DVec3, DVec4};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// A number in all four, a vector, a colour or a turn.
pub type V = DVec4;

pub const MATERIAL: &str = "material_index";
pub const SMOOTH: &str = ".smooth";
pub const UV: &str = "UVMap";
pub const COLOR: &str = ".color";
/// Where points were at the start, for materials that go by it.
pub const PLACE: &str = ".place";
pub const RADIUS: &str = "radius";
pub const TILT: &str = "tilt";
/// The ways in which lines that were bent start and end.
pub const AHEAD: &str = "\u{1}ahead";
pub const ACROSS: &str = "\u{1}across";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum On {
    Point,
    Edge,
    Face,
    Corner,
    Curve,
    Copy,
}

impl On {
    /// As the nodes number them.
    pub fn of(n: i64) -> On {
        match n {
            1 => On::Edge,
            2 => On::Face,
            3 => On::Corner,
            4 => On::Curve,
            5 => On::Copy,
            _ => On::Point,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Attr {
    pub on: On,
    pub v: Vec<V>,
    /// Yes or no, which has no middle.
    pub yes: bool,
}

pub type Attrs = BTreeMap<String, Attr>;

#[derive(Clone, Default, Debug)]
pub struct Net {
    pub p: Vec<DVec3>,
    pub faces: Vec<Vec<u32>>,
    /// Edges of no face.
    pub wires: Vec<Edge>,
    pub attrs: Attrs,
}

#[derive(Clone, Default, Debug)]
pub struct Lines {
    pub p: Vec<DVec3>,
    /// How many points each has.
    pub n: Vec<usize>,
    pub closed: Vec<bool>,
    pub attrs: Attrs,
}

#[derive(Clone, Default, Debug)]
pub struct Cloud {
    pub p: Vec<DVec3>,
    pub attrs: Attrs,
}

#[derive(Clone, Default, Debug)]
pub struct Copies {
    pub of: Vec<(Rc<Geo>, DMat4)>,
    pub attrs: Attrs,
}

#[derive(Clone, Default, Debug)]
pub struct Geo {
    pub net: Net,
    pub lines: Lines,
    pub cloud: Cloud,
    pub copies: Copies,
    /// What the numbers of its materials stand for.
    pub materials: Vec<Option<Place>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Net,
    Lines,
    Cloud,
    Copies,
}

pub const PARTS: [Part; 4] = [Part::Net, Part::Lines, Part::Cloud, Part::Copies];

/// None of the old ones.
pub const NEW: u32 = u32::MAX;

pub fn vec(v: V) -> DVec3 {
    v.truncate()
}

pub fn of3(v: DVec3) -> V {
    v.extend(0.0)
}

fn taken(v: &[V], from: &[u32]) -> Vec<V> {
    let at = |i: &u32| v.get(*i as usize).copied().unwrap_or(V::ZERO);
    from.iter().map(at).collect()
}

/// Puts the values of one behind those of another. `had` and `has`: how many of each there are.
fn behind(a: &mut Attrs, b: &Attrs, had: &dyn Fn(On) -> usize, has: &dyn Fn(On) -> usize) {
    for (name, b) in b {
        let a = a.entry(name.clone()).or_insert_with(|| Attr {
            on: b.on,
            v: Vec::new(),
            yes: b.yes,
        });
        if a.on == b.on {
            a.v.resize(had(a.on), V::ZERO);
            a.v.extend(&b.v);
        }
    }
    for a in a.values_mut() {
        a.v.resize(had(a.on) + has(a.on), V::ZERO);
    }
}

impl Net {
    pub fn corners(&self) -> usize {
        self.faces.iter().map(Vec::len).sum()
    }

    /// All edges: those of the faces in the order they come, then the loose ones.
    pub fn edges(&self) -> (Vec<Edge>, HashMap<Edge, u32>) {
        let mut out = Vec::new();
        let mut at = HashMap::new();
        let mut add = |e: Edge| {
            at.entry(e).or_insert_with(|| {
                out.push(e);
                out.len() as u32 - 1
            });
        };
        for f in &self.faces {
            for (i, &a) in f.iter().enumerate() {
                add(edge(a, f[(i + 1) % f.len()]));
            }
        }
        for w in &self.wires {
            add(edge(w.0, w.1));
        }
        (out, at)
    }

    pub fn count(&self, on: On) -> usize {
        match on {
            On::Point => self.p.len(),
            On::Edge => self.edges().0.len(),
            On::Face => self.faces.len(),
            On::Corner => self.corners(),
            _ => 0,
        }
    }

    /// The area of a face times its normal.
    pub fn wide(&self, f: &[u32]) -> DVec3 {
        let at = |i: u32| self.p[i as usize];
        let o = at(f[0]);
        let pair = |w: &[u32]| (at(w[0]) - o).cross(at(w[1]) - o);
        f[1..].windows(2).map(pair).sum::<DVec3>() * 0.5
    }

    pub fn middle(&self, f: &[u32]) -> DVec3 {
        f.iter().map(|i| self.p[*i as usize]).sum::<DVec3>() / f.len().max(1) as f64
    }

    pub fn normals(&self, on: On) -> Vec<DVec3> {
        let faces: Vec<DVec3> = self
            .faces
            .iter()
            .map(|f| self.wide(f).normalize_or(DVec3::Z))
            .collect();
        if on == On::Face {
            return faces;
        }
        if on == On::Corner {
            // Flat faces have their own.
            let points = self.normals(On::Point);
            let smooth = self.attrs.get(SMOOTH);
            let mut out = Vec::new();
            for (i, f) in self.faces.iter().enumerate() {
                let round = smooth.is_some_and(|s| s.v[i].x > 0.5);
                out.extend(f.iter().map(|p| match round {
                    true => points[*p as usize],
                    false => faces[i],
                }));
            }
            return out;
        }
        // At a point each face counts by its angle there.
        let mut out = vec![DVec3::ZERO; self.p.len()];
        for (f, n) in self.faces.iter().zip(&faces) {
            for (i, &p) in f.iter().enumerate() {
                let at = |k: usize| self.p[f[k % f.len()] as usize];
                let (a, b) = (at(i + 1) - at(i), at(i + f.len() - 1) - at(i));
                out[p as usize] += *n * a.angle_between(b).max(0.0);
            }
        }
        for (n, p) in out.iter_mut().zip(&self.p) {
            *n = n.normalize_or(p.normalize_or(DVec3::Z));
        }
        if on == On::Edge {
            let ends = |e: &Edge| out[e.0 as usize] + out[e.1 as usize];
            let (edges, _) = self.edges();
            return edges
                .iter()
                .map(|e| ends(e).normalize_or(DVec3::Z))
                .collect();
        }
        out
    }

    /// Calls `f` with each pair of two that touch.
    fn touch(&self, from: On, to: On, mut f: impl FnMut(usize, usize)) {
        let (edges, at) = match from == On::Edge || to == On::Edge {
            true => self.edges(),
            false => Default::default(),
        };
        match (from, to) {
            (On::Point, On::Edge) | (On::Edge, On::Point) => {
                for (k, e) in edges.iter().enumerate() {
                    for p in [e.0 as usize, e.1 as usize] {
                        if from == On::Edge {
                            f(k, p);
                        } else {
                            f(p, k);
                        }
                    }
                }
                return;
            }
            _ => {}
        }
        let mut c = 0;
        for (i, face) in self.faces.iter().enumerate() {
            let n = face.len();
            for (k, &p) in face.iter().enumerate() {
                let p = p as usize;
                let e = |k: usize| at[&edge(face[k % n], face[(k + 1) % n])] as usize;
                let corner = c + k;
                match (from, to) {
                    (On::Point, On::Face) => f(p, i),
                    (On::Point, On::Corner) => f(p, corner),
                    (On::Edge, On::Face) => f(e(k), i),
                    (On::Edge, On::Corner) => {
                        f(e(k), corner);
                        f(e(k + n - 1), corner);
                    }
                    (On::Face, On::Point) => f(i, p),
                    (On::Face, On::Edge) => f(i, e(k)),
                    (On::Face, On::Corner) => f(i, corner),
                    (On::Corner, On::Point) => f(corner, p),
                    (On::Corner, On::Face) => f(corner, i),
                    (On::Corner, On::Edge) => {
                        f(corner, e(k));
                        f(corner, e(k + n - 1));
                    }
                    _ => {}
                }
            }
            c += n;
        }
    }

    pub fn carried(&self, v: &[V], from: On, to: On, yes: bool) -> Vec<V> {
        if from == to {
            return v.to_vec();
        }
        let n = self.count(to);
        let mut sum = vec![V::ZERO; n];
        let mut count = vec![0.0; n];
        self.touch(from, to, |a, b| {
            sum[b] += v.get(a).copied().unwrap_or(V::ZERO);
            count[b] += 1.0;
        });
        // Of a face all points have to be, of a point any face.
        let all = from == On::Point || from == On::Corner && to == On::Face;
        for (s, c) in sum.iter_mut().zip(count) {
            if c > 0.0 {
                *s /= c;
            }
            if yes {
                let on = if all { s.x > 1.0 - 1e-9 } else { s.x > 0.0 };
                *s = V::splat(f64::from(u8::from(on)));
            }
        }
        sum
    }

    /// Another mesh of points, faces and corners of this one. Loose edges keep what those
    /// between the same points had.
    pub fn made_of(
        &self,
        points: &[u32],
        faces: Vec<Vec<u32>>,
        (of, corners): (&[u32], &[u32]),
        wires: Vec<Edge>,
    ) -> Net {
        let p = |i: &u32| self.p.get(*i as usize).copied().unwrap_or(DVec3::ZERO);
        let mut out = Net {
            p: points.iter().map(p).collect(),
            faces,
            wires,
            attrs: Attrs::new(),
        };
        let edges = self.attrs.values().any(|a| a.on == On::Edge).then(|| {
            let (_, at) = self.edges();
            let (new, _) = out.edges();
            let old = |e: &Edge| {
                let (a, b) = (points[e.0 as usize], points[e.1 as usize]);
                at.get(&edge(a, b)).copied().unwrap_or(NEW)
            };
            new.iter().map(old).collect::<Vec<_>>()
        });
        for (name, a) in &self.attrs {
            let from = match a.on {
                On::Point => points,
                On::Face => of,
                On::Corner => corners,
                _ => edges.as_deref().unwrap_or(&[]),
            };
            let v = taken(&a.v, from);
            out.attrs.insert(name.clone(), Attr { v, ..a.clone() });
        }
        out
    }

    /// Without the points, edges and faces that are not kept.
    pub fn kept(
        &self,
        points: &dyn Fn(usize) -> bool,
        edges: &dyn Fn(Edge) -> bool,
        faces: &dyn Fn(usize) -> bool,
    ) -> Net {
        let (mut of, mut new) = (Vec::new(), vec![NEW; self.p.len()]);
        for (i, n) in new.iter_mut().enumerate().filter(|(i, _)| points(*i)) {
            *n = of.len() as u32;
            of.push(i as u32);
        }
        let there = |e: &Edge| {
            new[e.0 as usize] != NEW && new[e.1 as usize] != NEW && edges(edge(e.0, e.1))
        };
        let (mut left, mut src, mut corners) = (Vec::new(), Vec::new(), Vec::new());
        let mut c = 0u32;
        for (i, f) in self.faces.iter().enumerate() {
            let whole = (0..f.len()).all(|k| there(&(f[k], f[(k + 1) % f.len()])));
            if whole && faces(i) {
                left.push(f.iter().map(|p| new[*p as usize]).collect::<Vec<_>>());
                src.push(i as u32);
                corners.extend(c..c + f.len() as u32);
            }
            c += f.len() as u32;
        }
        let (all, _) = self.edges();
        let now = |e: &Edge| edge(new[e.0 as usize], new[e.1 as usize]);
        let bare = Net {
            faces: left,
            ..Net::default()
        };
        let (_, used) = bare.edges();
        let wires = all.iter().filter(|e| there(e)).map(now);
        let wires = wires.filter(|e| !used.contains_key(e)).collect();
        self.made_of(&of, bare.faces, (&src, &corners), wires)
    }

    pub fn add(&mut self, b: &Net) {
        let n = self.p.len() as u32;
        let had = [On::Point, On::Edge, On::Face, On::Corner].map(|o| self.count(o));
        let has = [On::Point, On::Edge, On::Face, On::Corner].map(|o| b.count(o));
        let of = |c: [usize; 4]| move |o: On| c.get(o as usize).copied().unwrap_or(0);
        // Edges are numbered anew when loose ones are no longer last.
        let old = (!self.wires.is_empty() && !b.faces.is_empty()).then(|| {
            let mut all = self.edges().0;
            all.extend(b.edges().0.iter().map(|e| (e.0 + n, e.1 + n)));
            all
        });
        behind(&mut self.attrs, &b.attrs, &of(had), &of(has));
        self.p.extend(&b.p);
        let moved = |f: &Vec<u32>| f.iter().map(|i| i + n).collect();
        self.faces.extend(b.faces.iter().map(moved));
        self.wires
            .extend(b.wires.iter().map(|e| (e.0 + n, e.1 + n)));
        if let Some(old) = old.filter(|_| self.attrs.values().any(|a| a.on == On::Edge)) {
            let (_, now) = self.edges();
            for a in self.attrs.values_mut().filter(|a| a.on == On::Edge) {
                let mut v = vec![V::ZERO; now.len()];
                for (e, o) in old.iter().zip(&a.v) {
                    v[now[e] as usize] = *o;
                }
                a.v = v;
            }
        }
    }

    pub fn turned(&mut self, m: &DMat4) {
        for p in &mut self.p {
            *p = m.transform_point3(*p);
        }
    }

    /// For the tools of this engine: with its materials and shading as tags.
    pub fn mesh(&self) -> Mesh {
        let (m, s) = (self.attrs.get(MATERIAL), self.attrs.get(SMOOTH));
        let uv = self.attrs.get(UV).filter(|a| a.on == On::Corner);
        let mut c = 0;
        let face = |(i, f): (usize, &Vec<u32>)| {
            let n = |a: Option<&Attr>| a.and_then(|a| a.v.get(i)).map_or(0.0, |v| v.x);
            let uvs: &[V] = match uv {
                Some(a) => &a.v[c..c + f.len()],
                None => &[],
            };
            let uvs = uvs.iter().map(|v| [v.x as f32, 1.0 - v.y as f32]);
            c += f.len();
            Face {
                indices: f.clone(),
                uvs: uvs.collect(),
                tag: Some(tag(n(m) as i64, n(s) > 0.5)),
            }
        };
        let faces = self.faces.iter().enumerate().map(face).collect();
        let color = self.attrs.get(COLOR).or_else(|| self.attrs.get(PLACE));
        let color = color.filter(|a| a.on == On::Point);
        Mesh {
            positions: self.p.iter().map(|p| p.to_array()).collect(),
            faces,
            colors: color.map_or_else(Vec::new, |a| {
                a.v.iter().map(|v| vec(*v).as_vec3().to_array()).collect()
            }),
            smooth_deg: None,
        }
    }

    pub fn of_mesh(m: &Mesh) -> Net {
        let mut attrs = Attrs::new();
        let tags: Vec<_> = m.faces.iter().map(|f| read_tag(f.tag.as_deref())).collect();
        let put = |on, v, yes| Attr { on, v, yes };
        let number = |t: &(usize, bool)| V::splat(t.0 as f64);
        let round = |t: &(usize, bool)| V::splat(f64::from(u8::from(t.1)));
        attrs.insert(
            MATERIAL.into(),
            put(On::Face, tags.iter().map(number).collect(), false),
        );
        attrs.insert(
            SMOOTH.into(),
            put(On::Face, tags.iter().map(round).collect(), true),
        );
        if m.faces.iter().any(|f| f.uvs.len() == f.indices.len()) {
            let of = |f: &Face| {
                let uv = f.uvs.clone();
                (0..f.indices.len()).map(move |i| {
                    let [u, v] = uv.get(i).copied().unwrap_or_default();
                    V::new(u.into(), 1.0 - f64::from(v), 0.0, 0.0)
                })
            };
            let v = m.faces.iter().flat_map(of).collect();
            attrs.insert(UV.into(), put(On::Corner, v, false));
        }
        if m.colors.len() == m.positions.len() && !m.colors.is_empty() {
            let v = m.colors.iter().map(|c| {
                let [r, g, b] = c.map(f64::from);
                V::new(r, g, b, 1.0)
            });
            attrs.insert(COLOR.into(), put(On::Point, v.collect(), false));
        }
        Net {
            p: m.positions.iter().map(|p| DVec3::from_array(*p)).collect(),
            faces: m.faces.iter().map(|f| f.indices.clone()).collect(),
            wires: Vec::new(),
            attrs,
        }
    }

    /// What a tool of this engine made of it; its other values are taken from the nearest points.
    pub fn after(&self, m: &Mesh) -> Net {
        let mut out = Net::of_mesh(m);
        if out.p.is_empty() || self.p.is_empty() {
            return out;
        }
        let own = |n: &String| [MATERIAL, SMOOTH, UV, COLOR, PLACE].contains(&n.as_str());
        let rest: Vec<_> = self.attrs.iter().filter(|a| !own(a.0)).collect();
        if rest.is_empty() {
            return out;
        }
        let old: Vec<_> = self.p.iter().map(|p| p.to_array()).collect();
        let near = super::super::modify::nearest(&old, &m.positions);
        for (name, a) in rest {
            let v = self.carried(&a.v, a.on, On::Point, a.yes);
            let v = near.iter().map(|i| v[*i]).collect();
            let yes = a.yes;
            out.attrs.insert(
                name.clone(),
                Attr {
                    on: On::Point,
                    v,
                    yes,
                },
            );
        }
        out
    }
}

impl Lines {
    /// From where to where the points of each are.
    pub fn spans(&self) -> Vec<(usize, usize)> {
        let mut at = 0;
        let next = |n: &usize| {
            at += n;
            (at - n, at)
        };
        self.n.iter().map(next).collect()
    }

    pub fn count(&self, on: On) -> usize {
        match on {
            On::Point => self.p.len(),
            On::Curve => self.n.len(),
            _ => 0,
        }
    }

    pub fn carried(&self, v: &[V], from: On, to: On, yes: bool) -> Vec<V> {
        let at = |i: usize| v.get(i).copied().unwrap_or(V::ZERO);
        match (from, to) {
            (On::Point, On::Curve) => {
                let one = |(a, b): (usize, usize)| {
                    let m = (a..b).map(at).sum::<V>() / (b - a).max(1) as f64;
                    match yes {
                        true => V::splat(f64::from(u8::from(m.x > 1.0 - 1e-9))),
                        false => m,
                    }
                };
                self.spans().into_iter().map(one).collect()
            }
            (On::Curve, On::Point) => {
                let n = self.n.iter().enumerate();
                n.flat_map(|(i, n)| std::iter::repeat_n(at(i), *n))
                    .collect()
            }
            _ => v.to_vec(),
        }
    }

    /// Another set of lines: how many points each has, the line each is from, and for every
    /// point those it lies between and how far.
    pub fn made_of(&self, n: Vec<usize>, of: &[u32], points: &[(u32, u32, f64)]) -> Lines {
        let mix = |v: &dyn Fn(u32) -> V| -> Vec<V> {
            points
                .iter()
                .map(|(a, b, t)| v(*a).lerp(v(*b), *t))
                .collect()
        };
        let p = mix(&|i| of3(self.p[i as usize]));
        let attrs = self.attrs.iter().map(|(name, a)| {
            let v = match a.on {
                On::Point => mix(&|i| a.v.get(i as usize).copied().unwrap_or(V::ZERO)),
                _ => taken(&a.v, of),
            };
            (name.clone(), Attr { v, ..a.clone() })
        });
        Lines {
            p: p.into_iter().map(vec).collect(),
            closed: of.iter().map(|i| self.closed[*i as usize]).collect(),
            n,
            attrs: attrs.collect(),
        }
    }

    pub fn add(&mut self, b: &Lines) {
        let (had, has) = ((self.p.len(), self.n.len()), (b.p.len(), b.n.len()));
        let of = |c: (usize, usize)| move |o: On| if o == On::Point { c.0 } else { c.1 };
        behind(&mut self.attrs, &b.attrs, &of(had), &of(has));
        if let Some(r) = self
            .attrs
            .get_mut(RADIUS)
            .filter(|_| had.0 > 0 || has.0 > 0)
        {
            // Where none said how thick it is, it is 1.
            let (a, b) = r.v.split_at_mut(had.0);
            for part in [a, b] {
                if part.iter().all(|v| *v == V::ZERO) {
                    part.fill(V::ONE);
                }
            }
        }
        self.p.extend(&b.p);
        self.n.extend(&b.n);
        self.closed.extend(&b.closed);
    }

    /// The steps of one: from point to point, back to the first if it closes.
    pub fn steps(&self, i: usize) -> Vec<(usize, usize)> {
        let (a, b) = self.spans()[i];
        steps((a, b), self.closed[i])
    }

    /// The ways in which a line starts and ends, if they are known.
    pub fn ends(&self, (a, b): (usize, usize)) -> Option<[DVec3; 2]> {
        let v = &self.attrs.get(AHEAD)?.v;
        let ends = [vec(*v.get(a)?), vec(*v.get(b.checked_sub(1)?)?)];
        (b - a > 1 && ends.iter().all(|e| *e != DVec3::ZERO)).then_some(ends)
    }

    /// Ahead, and across: as little turned on the way as can be.
    pub fn ways(&self) -> (Vec<DVec3>, Vec<DVec3>) {
        let (mut t, mut n) = (Vec::new(), Vec::new());
        for (i, (a, b)) in self.spans().into_iter().enumerate() {
            let tilt = self.attrs.get(TILT).filter(|t| t.on == On::Point);
            let tilt = tilt.map_or_else(Vec::new, |t| t.v[a..b].iter().map(|v| v.x).collect());
            let (p, ends) = (&self.p[a..b], self.ends((a, b)));
            for f in super::super::curve::ways(p, tilt, self.closed[i], ends) {
                t.push(f.z_axis);
                n.push(f.x_axis);
            }
        }
        (t, n)
    }
}

pub fn steps((a, b): (usize, usize), closed: bool) -> Vec<(usize, usize)> {
    let mut s: Vec<_> = (a..b.max(a + 1) - 1).map(|i| (i, i + 1)).collect();
    if closed && b - a > 1 {
        s.push((b - 1, a));
    }
    s
}

impl Cloud {
    pub fn made_of(&self, from: &[u32]) -> Cloud {
        let attrs = self.attrs.iter().map(|(n, a)| {
            let v = taken(&a.v, from);
            (n.clone(), Attr { v, ..a.clone() })
        });
        Cloud {
            p: from.iter().map(|i| self.p[*i as usize]).collect(),
            attrs: attrs.collect(),
        }
    }

    pub fn add(&mut self, b: &Cloud) {
        let (had, has) = (self.p.len(), b.p.len());
        behind(&mut self.attrs, &b.attrs, &|_| had, &|_| has);
        self.p.extend(&b.p);
    }
}

impl Copies {
    pub fn made_of(&self, from: &[u32]) -> Copies {
        let attrs = self.attrs.iter().map(|(n, a)| {
            let v = taken(&a.v, from);
            (n.clone(), Attr { v, ..a.clone() })
        });
        Copies {
            of: from.iter().map(|i| self.of[*i as usize].clone()).collect(),
            attrs: attrs.collect(),
        }
    }

    pub fn add(&mut self, b: &Copies) {
        let (had, has) = (self.of.len(), b.of.len());
        behind(&mut self.attrs, &b.attrs, &|_| had, &|_| has);
        self.of.extend(b.of.iter().cloned());
    }
}

impl Geo {
    pub fn is_empty(&self) -> bool {
        PARTS.iter().all(|p| self.main(*p) == 0)
    }

    /// How many points, or copies, a part has.
    pub fn main(&self, part: Part) -> usize {
        match part {
            Part::Net => self.net.p.len(),
            Part::Lines => self.lines.p.len(),
            Part::Cloud => self.cloud.p.len(),
            Part::Copies => self.copies.of.len(),
        }
    }

    pub fn count(&self, part: Part, on: On) -> usize {
        match (part, on) {
            (Part::Net, on) => self.net.count(on),
            (Part::Lines, on) => self.lines.count(on),
            (Part::Cloud, On::Point) => self.cloud.p.len(),
            (Part::Copies, On::Copy) => self.copies.of.len(),
            _ => 0,
        }
    }

    pub fn attrs(&self, part: Part) -> &Attrs {
        match part {
            Part::Net => &self.net.attrs,
            Part::Lines => &self.lines.attrs,
            Part::Cloud => &self.cloud.attrs,
            Part::Copies => &self.copies.attrs,
        }
    }

    pub fn attrs_mut(&mut self, part: Part) -> &mut Attrs {
        match part {
            Part::Net => &mut self.net.attrs,
            Part::Lines => &mut self.lines.attrs,
            Part::Cloud => &mut self.cloud.attrs,
            Part::Copies => &mut self.copies.attrs,
        }
    }

    pub fn carried(&self, part: Part, v: &[V], from: On, to: On, yes: bool) -> Vec<V> {
        match part {
            Part::Net => self.net.carried(v, from, to, yes),
            Part::Lines => self.lines.carried(v, from, to, yes),
            _ => v.to_vec(),
        }
    }

    /// The number of a material here.
    pub fn material(&mut self, m: Option<Place>) -> usize {
        // Without any, all is made of the first.
        if self.materials.is_empty() && !(self.net.faces.is_empty() && self.lines.n.is_empty()) {
            self.materials.push(None);
        }
        let old = self.materials.iter().position(|o| *o == m);
        old.unwrap_or_else(|| {
            self.materials.push(m);
            self.materials.len() - 1
        })
    }

    pub fn add(&mut self, b: &Geo) {
        // Its materials by their new numbers.
        let used = !b.net.faces.is_empty() || !b.lines.n.is_empty();
        let mut b = std::borrow::Cow::Borrowed(b);
        if used {
            let old = match b.materials.is_empty() {
                true => vec![None],
                false => b.materials.clone(),
            };
            let new: Vec<usize> = old.iter().map(|m| self.material(*m)).collect();
            if new.iter().enumerate().any(|(i, n)| i != *n) {
                let b = b.to_mut();
                let n = b.net.faces.len();
                let l = b.lines.n.len();
                for (attrs, n, on) in [
                    (&mut b.net.attrs, n, On::Face),
                    (&mut b.lines.attrs, l, On::Curve),
                ] {
                    let a = attrs.entry(MATERIAL.into()).or_insert_with(|| Attr {
                        on,
                        v: vec![V::ZERO; n],
                        yes: false,
                    });
                    for v in &mut a.v {
                        let i = (v.x.max(0.0) as usize).min(new.len() - 1);
                        *v = V::splat(new[i] as f64);
                    }
                }
            }
        } else if self.materials.is_empty() {
            self.materials.clone_from(&b.materials);
        }
        self.net.add(&b.net);
        self.lines.add(&b.lines);
        self.cloud.add(&b.cloud);
        self.copies.add(&b.copies);
    }

    pub fn turned(&mut self, m: &DMat4) {
        self.net.turned(m);
        let points = self.lines.p.iter_mut().chain(&mut self.cloud.p);
        points.for_each(|p| *p = m.transform_point3(*p));
        if let Some(a) = self.lines.attrs.get_mut(AHEAD) {
            a.v.iter_mut()
                .for_each(|v| *v = of3(m.transform_vector3(vec(*v))));
        }
        self.copies.of.iter_mut().for_each(|c| c.1 = *m * c.1);
    }

    /// Calls `f` with everything that the copies are of, and where it is.
    pub fn leaves(&self, at: DMat4, deep: usize, f: &mut dyn FnMut(&Rc<Geo>, DMat4)) {
        for (g, m) in &self.copies.of {
            f(g, at * *m);
            if deep < 16 {
                g.leaves(at * *m, deep + 1, f);
            }
        }
    }

    /// The same for what is looked at: a copy that is mirrored shows its outer side as well.
    pub fn real_seen(&self, most: usize) -> Option<Geo> {
        let mut g = self.clone();
        for (c, m) in &mut g.copies.of {
            let mut inner = c.real_seen(most)?;
            if m.determinant() < 0.0 {
                inner.net = super::solids::flipped(&inner.net, &|_| true);
            }
            *c = Rc::new(inner);
        }
        g.real(most)
    }

    /// The copies as shapes of their own. `most` points, or nothing.
    pub fn real(&self, most: usize) -> Option<Geo> {
        let mut out = Geo {
            copies: Copies::default(),
            ..self.clone()
        };
        let mut n = 0;
        self.leaves(DMat4::IDENTITY, 0, &mut |g, _| {
            n += g.net.p.len() + g.lines.p.len() + g.cloud.p.len();
        });
        if n > most {
            return None;
        }
        let mut all: Vec<Geo> = Vec::new();
        for (i, (g, m)) in self.copies.of.iter().enumerate() {
            let mut g = g.real(most)?;
            g.turned(m);
            // What a copy has belongs to all of it.
            for (name, a) in &self.copies.attrs {
                let Some(v) = a.v.get(i) else { continue };
                for part in [Part::Net, Part::Lines, Part::Cloud] {
                    let n = g.main(part);
                    if n > 0 && !g.attrs(part).contains_key(name) {
                        let (on, v, yes) = (On::Point, vec![*v; n], a.yes);
                        g.attrs_mut(part).insert(name.clone(), Attr { on, v, yes });
                    }
                }
            }
            all.push(g);
        }
        // Two and two, or many small ones take long.
        while all.len() > 1 {
            let mut next = Vec::with_capacity(all.len().div_ceil(2));
            let mut old = all.into_iter();
            while let Some(mut a) = old.next() {
                if let Some(b) = old.next() {
                    a.add(&b);
                }
                next.push(a);
            }
            all = next;
        }
        if let Some(g) = all.pop() {
            out.add(&g);
        }
        Some(out)
    }

    /// Its loose points as they are seen: small balls.
    pub fn balls(&self) -> Copies {
        let mut ball = super::solids::ball(1.0, 3);
        let (on, v, yes) = (On::Face, vec![V::ONE; ball.faces.len()], true);
        ball.attrs.insert(SMOOTH.into(), Attr { on, v, yes });
        let ball = Rc::new(Geo {
            net: ball,
            materials: self.materials.iter().take(1).copied().collect(),
            ..Geo::default()
        });
        let thick = self.cloud.attrs.get(RADIUS);
        let one = |(i, p): (usize, &DVec3)| {
            let r = thick.and_then(|t| t.v.get(i)).map_or(0.01, |v| v.x);
            let m = DMat4::from_scale_rotation_translation(DVec3::splat(r), Default::default(), *p);
            (ball.clone(), m)
        };
        let thick = self.cloud.p.iter().enumerate().map(one);
        Copies {
            of: thick.collect(),
            attrs: Attrs::new(),
        }
    }

    pub fn of_body(b: &Body) -> Geo {
        let mut net = Net::of_mesh(&b.mesh);
        net.wires = b.wires.iter().map(|e| edge(e.0, e.1)).collect();
        if b.within {
            if let Some(at) = net.attrs.remove(COLOR) {
                net.attrs.insert(PLACE.into(), at);
            }
        }
        for (i, g) in b.groups.iter().enumerate() {
            let of = |w: &Vec<(u32, f64)>| {
                let own = w.iter().find(|w| w.0 == i as u32);
                V::splat(own.map_or(0.0, |w| w.1))
            };
            if !b.weights.is_empty() {
                let (on, v, yes) = (On::Point, b.weights.iter().map(of).collect(), false);
                net.attrs.insert(g.clone(), Attr { on, v, yes });
            }
        }
        Geo {
            net,
            materials: b.slots.clone(),
            ..b.more.clone()
        }
    }
}
