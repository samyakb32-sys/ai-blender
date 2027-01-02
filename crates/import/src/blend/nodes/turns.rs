//! Nodes that place, turn and stretch by one matrix.

use super::geo::{of3, vec, Geo, On, Part, V};
use super::{at, bit, input, turn, Col, Ctx, Maker, Node, Source, TURN};
use crate::blend::file::At;
use glam::{DMat4, DQuat};
use std::rc::Rc;

type Mats = Rc<Vec<DMat4>>;

/// As many as the longest of them has.
fn most(n: &[usize]) -> usize {
    if n.contains(&0) {
        0
    } else {
        n.iter().copied().max().unwrap_or(1)
    }
}

fn of(m: &[DMat4], i: usize) -> DMat4 {
    match m {
        [one] => *one,
        all => all.get(i).copied().unwrap_or(DMat4::IDENTITY),
    }
}

fn inverse(m: DMat4) -> DMat4 {
    match m.determinant().abs() > 1e-30 {
        true => m.inverse(),
        false => DMat4::IDENTITY,
    }
}

impl<'a> Maker<'a, '_> {
    pub(super) fn matrices(&mut self, n: &Node<'a>, name: &str, c: &Ctx) -> Mats {
        let none = || Rc::new(vec![DMat4::IDENTITY]);
        let Some(sock) = input(&n.at, name) else {
            return none();
        };
        let Source::Made(from, out) = self.source(&sock, &n.sc) else {
            return none();
        };
        if out.n("type") == TURN {
            let v = self.field(&from, &out, c);
            return Rc::new(v.iter().map(|v| DMat4::from_quat(turn(*v))).collect());
        }
        if self.deep >= super::DEEP {
            self.note("its nodes go too deep");
            return none();
        }
        self.deep += 1;
        let made = self.matrix(&from, &out, c);
        self.deep -= 1;
        made.unwrap_or_else(|| {
            self.unknown(&from);
            none()
        })
    }

    fn matrix(&mut self, n: &Node<'a>, out: &At<'a>, c: &Ctx) -> Option<Mats> {
        Some(Rc::new(match &*n.at.s("idname") {
            "FunctionNodeCombineTransform" => {
                let (to, by) = (self.get(n, "Translation", c), self.get(n, "Rotation", c));
                let size = self.get(n, "Scale", c);
                let one = |i| {
                    let (s, q, t) = (at(&size, i), turn(at(&by, i)), at(&to, i));
                    DMat4::from_scale_rotation_translation(vec(s), q, vec(t))
                };
                let n = most(&[to.len(), by.len(), size.len()]);
                (0..n).map(one).collect()
            }
            "FunctionNodeCombineMatrix" => {
                let all: Vec<Col> = (0..16)
                    .map(|k| format!("Column {} Row {}", k / 4 + 1, k % 4 + 1))
                    .map(|name| self.get(n, &name, c))
                    .collect();
                let n = most(&all.iter().map(|v| v.len()).collect::<Vec<_>>());
                let one = |i| DMat4::from_cols_array(&std::array::from_fn(|k| at(&all[k], i).x));
                (0..n).map(one).collect()
            }
            "FunctionNodeMatrixMultiply" => {
                let (a, b) = (
                    self.matrices(n, "Matrix", c),
                    self.matrices(n, "Matrix_001", c),
                );
                let n = most(&[a.len(), b.len()]);
                (0..n).map(|i| of(&a, i) * of(&b, i)).collect()
            }
            "FunctionNodeInvertMatrix" => {
                let m = self.matrices(n, "Matrix", c);
                m.iter().map(|m| inverse(*m)).collect()
            }
            "FunctionNodeTransposeMatrix" => {
                let m = self.matrices(n, "Matrix", c);
                m.iter().map(DMat4::transpose).collect()
            }
            "GeometryNodeInstanceTransform" => match c.part {
                Part::Copies => c.geo.copies.of.iter().map(|o| o.1).collect(),
                _ => vec![DMat4::IDENTITY],
            },
            "GeometryNodeObjectInfo" if out.s("name") == "Transform" => {
                let o = self.get_thing(n, "Object");
                vec![o.map_or(DMat4::IDENTITY, |o| {
                    match Self::setting(n, "transform_space") {
                        0 => self.others.world() * self.others.seen(&o),
                        _ => self.others.seen(&o),
                    }
                })]
            }
            _ => return None,
        }))
    }

    /// Values that come of a matrix.
    pub(super) fn by_matrix(
        &mut self,
        n: &Node<'a>,
        kind: &str,
        out: &str,
        c: &Ctx,
    ) -> Option<Col> {
        let name = match kind {
            "TransformPoint" | "TransformDirection" | "ProjectPoint" | "SeparateTransform" => {
                "Transform"
            }
            "SeparateMatrix" | "MatrixDeterminant" | "InvertMatrix" => "Matrix",
            _ => return None,
        };
        let m = self.matrices(n, name, c);
        let v = match kind {
            "TransformPoint" | "ProjectPoint" => self.get(n, "Vector", c),
            "TransformDirection" => self.get(n, "Direction", c),
            _ => Rc::new(vec![V::ZERO]),
        };
        let one = |i| {
            let (m, v) = (of(&m, i), vec(at(&v, i)));
            match kind {
                "TransformPoint" => of3(m.transform_point3(v)),
                "TransformDirection" => of3(m.transform_vector3(v)),
                "ProjectPoint" => of3(m.project_point3(v)),
                "MatrixDeterminant" => V::splat(m.determinant()),
                "InvertMatrix" => bit(m.determinant().abs() > 1e-30),
                "SeparateMatrix" => {
                    let k = |i: usize| out.split(' ').nth(i).and_then(|s| s.parse().ok());
                    let (x, y) = (k(1).unwrap_or(1usize), k(3).unwrap_or(1usize));
                    V::splat(m.col((x - 1).min(3))[(y - 1).min(3)])
                }
                _ => {
                    let (s, q, t) = m.to_scale_rotation_translation();
                    match out {
                        "Translation" => of3(t),
                        "Scale" => of3(s),
                        _ => DQuat::normalize(q).into(),
                    }
                }
            }
        };
        let n = most(&[m.len(), v.len()]);
        Some(Rc::new((0..n).map(one).collect()))
    }

    /// Copies, each put to where a matrix says.
    pub(super) fn put_by_matrix(&mut self, n: &Node<'a>, g: &Rc<Geo>) -> Geo {
        let c = self.ctx(g, Part::Copies, On::Copy);
        let which = self.chosen_of(n, &c);
        let m = self.matrices(n, "Transform", &c);
        self.done(&c);
        let mut out = (**g).clone();
        for i in (0..c.n).filter(|i| which[*i]) {
            out.copies.of[i].1 = of(&m, i);
        }
        out
    }
}
