//! What every thing is put together with: groups that move by themselves, paints, and solids
//! with rounded edges. Metres, Y up, the front towards +Z.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use engine3d_geometry::noise::Pattern;
use engine3d_geometry::{extrude, modify, noise, sweep, Face, Mesh};
use glam::{DMat4, DQuat, DVec2, DVec3};

/// A node of its own: a wheel, a door, a drawer.
#[derive(Debug, Clone)]
pub struct Group {
    /// Empty for the thing itself.
    pub name: String,
    pub parent: Option<usize>,
    /// Where it turns about, within its parent.
    pub at: DVec3,
    /// How it is turned there.
    pub turn: DQuat,
}

/// A repeating picture on a paint.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub kind: Pattern,
    /// The last is the joints' where it has any.
    pub colors: Vec<[f64; 3]>,
    pub repeat: u32,
    /// How much one picture covers, across and up.
    pub metres: [f64; 2],
    /// Depth of its bumps; 0: none.
    pub bump: f64,
    /// Runs along the longest side of each piece, as wood does; else upright.
    pub grain: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Paint {
    pub name: Cow<'static, str>,
    pub color: [f64; 3],
    pub roughness: f64,
    pub metallic: f64,
    pub coat: f64,
    pub sheen: [f64; 3],
    pub emissive: [f64; 3],
    pub transmission: f64,
    pub double_sided: bool,
    pub picture: Option<Picture>,
    pub gleam: Option<Gleam>,
}

/// Glow that is strongest at one height, as of a shade with a bulb in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gleam {
    /// Lowest and highest point of the solid.
    pub from: f64,
    pub to: f64,
    /// Height of the bulb and its distance from the solid.
    pub bulb: f64,
    pub off: f64,
}

/// Pixels along each side of its picture.
pub const GLEAM: u32 = 64;

impl Gleam {
    /// From top to bottom, sRGB. What gets there by many bounces only is redder.
    pub fn picture(&self) -> Vec<u8> {
        let rows = (0..GLEAM).flat_map(|i| {
            let share = (f64::from(i) + 0.5) / f64::from(GLEAM);
            let y = self.to + (self.from - self.to) * share;
            let far = ((y - self.bulb) / self.off).powi(2);
            let b = 0.12 + 0.88 * (1.0 + far).powf(-1.5);
            let c = [1.0, 1.12, 1.35].map(|k| (b.powf(k).powf(1.0 / 2.2) * 255.0) as u8);
            std::iter::repeat_n(c, GLEAM as usize)
        });
        rows.flatten().collect()
    }

    fn lay(&self, m: &mut Mesh) {
        let half = 0.5 / f64::from(GLEAM);
        for f in &mut m.faces {
            let of = |i: &u32| {
                let y = m.positions[*i as usize][1];
                let v = (self.to - y) / (self.to - self.from);
                [0.5, v.clamp(half, 1.0 - half) as f32]
            };
            f.uvs = f.indices.iter().map(of).collect();
        }
    }
}

impl Paint {
    pub fn new(name: impl Into<Cow<'static, str>>, color: [f64; 3], roughness: f64) -> Paint {
        Paint {
            name: name.into(),
            color,
            roughness,
            metallic: 0.0,
            coat: 0.0,
            sheen: [0.0; 3],
            emissive: [0.0; 3],
            transmission: 0.0,
            double_sided: false,
            picture: None,
            gleam: None,
        }
    }

    pub fn metal(name: impl Into<Cow<'static, str>>, color: [f64; 3], roughness: f64) -> Paint {
        Paint {
            metallic: 1.0,
            ..Paint::new(name, color, roughness)
        }
    }

    /// Wood of about this colour, its grain along every piece.
    pub fn wood(name: impl Into<Cow<'static, str>>, c: [f64; 3]) -> Paint {
        Paint {
            coat: 0.25,
            picture: Some(Picture {
                kind: Pattern::Wood,
                colors: vec![shade(c, 1.2), shade(c, 0.62)],
                repeat: 1,
                metres: [0.42, 1.5],
                bump: 0.0,
                grain: true,
            }),
            ..Paint::new(name, c, 0.45)
        }
    }

    pub fn cloth(name: impl Into<Cow<'static, str>>, c: [f64; 3]) -> Paint {
        Paint {
            sheen: shade(c, 0.35),
            ..Paint::new(name, c, 0.9)
        }
    }
}

pub fn shade(c: [f64; 3], by: f64) -> [f64; 3] {
    c.map(|v| (v * by).clamp(0.0, 1.0))
}

pub fn at(x: f64, y: f64, z: f64) -> DMat4 {
    DMat4::from_translation(DVec3::new(x, y, z))
}

/// Turned about X, then Y, then Z, in degrees, and then moved.
pub fn put(p: [f64; 3], deg: [f64; 3]) -> DMat4 {
    let q = DQuat::from_rotation_z(deg[2].to_radians())
        * DQuat::from_rotation_y(deg[1].to_radians())
        * DQuat::from_rotation_x(deg[0].to_radians());
    DMat4::from_rotation_translation(q, DVec3::from_array(p))
}

#[derive(Debug, Default)]
pub struct Kit {
    pub groups: Vec<Group>,
    pub paints: Vec<Paint>,
    /// What each group has of each paint.
    pub solids: BTreeMap<(usize, usize), Mesh>,
    pub seed: u64,
    /// Paints whose parts are called after them alone, not after their group too.
    pub alone: Vec<usize>,
    pieces: i64,
}

impl Kit {
    pub fn new(seed: u64) -> Kit {
        Kit {
            groups: vec![Group {
                name: String::new(),
                parent: None,
                at: DVec3::ZERO,
                turn: DQuat::IDENTITY,
            }],
            seed,
            ..Kit::default()
        }
    }

    /// The same number for the same place in the same thing, 0 to 1.
    pub fn chance(&self, a: i64, b: i64) -> f64 {
        noise::random([a, b, 91], self.seed)
    }

    pub fn group(&mut self, name: impl Into<String>, parent: usize, at: [f64; 3]) -> usize {
        self.group_turned(name, parent, at, DQuat::IDENTITY)
    }

    /// One with nothing below it, that stands turned: a lid that is open.
    pub fn group_turned(
        &mut self,
        name: impl Into<String>,
        parent: usize,
        at: [f64; 3],
        turn: DQuat,
    ) -> usize {
        self.groups.push(Group {
            name: name.into(),
            parent: Some(parent),
            at: DVec3::from_array(at),
            turn,
        });
        self.groups.len() - 1
    }

    pub fn paint(&mut self, p: Paint) -> usize {
        self.paints.push(p);
        self.paints.len() - 1
    }

    /// Adds a solid to a group in one paint.
    pub fn add(&mut self, group: usize, paint: usize, solid: Mesh, place: DMat4) {
        self.add_colored(group, paint, solid, place, None);
    }

    /// The same with only `share` of its triangles, for what stands about by the hundred. `one`:
    /// nothing on it moves any more, wheels and doors are part of the rest.
    pub fn lighter(mut self, share: f64, one: bool) -> Kit {
        if one {
            let mut places: Vec<DMat4> = Vec::new();
            for g in &self.groups {
                let own = DMat4::from_rotation_translation(g.turn, g.at);
                places.push(g.parent.map_or(DMat4::IDENTITY, |p| places[p]) * own);
            }
            for ((g, paint), solid) in std::mem::take(&mut self.solids) {
                self.join(0, paint, solid.transformed(&places[g]), None);
            }
            self.groups.truncate(1);
        }
        for m in self.solids.values_mut() {
            let n: usize = m.faces.iter().map(|f| f.indices.len() - 2).sum();
            *m = modify::decimate(m, ((n as f64 * share) as usize).max(60));
        }
        self
    }

    /// The same, its picture upright along the solid's own y whichever way it is put.
    pub fn add_laid(&mut self, group: usize, paint: usize, mut solid: Mesh, place: DMat4) {
        if let Some(p) = &self.paints[paint].picture {
            lay(&mut solid, 1, p.metres, [0.0; 2]);
        }
        self.join(group, paint, solid.transformed(&place), None);
    }

    /// Keeps the texture places it comes with.
    pub fn add_as_is(&mut self, group: usize, paint: usize, solid: Mesh) {
        self.join(group, paint, solid, None);
    }

    pub fn add_colored(
        &mut self,
        group: usize,
        paint: usize,
        mut solid: Mesh,
        place: DMat4,
        color: Option<[f32; 3]>,
    ) {
        self.pieces += 1;
        let picture = self.paints[paint].picture.as_ref();
        if let Some(p) = picture.filter(|p| p.grain) {
            let b = solid.local_bounds();
            let s = (b.max - b.min).to_array();
            let long = (0..3).fold(0, |a, k| if s[k] > s[a] + 1e-9 { k } else { a });
            // No two boards from the same place of the tree.
            let off = [self.pieces, 1].map(|k| noise::random([k, 5, 17], self.seed));
            lay(&mut solid, long, p.metres, off);
        }
        let mut solid = solid.transformed(&place);
        match picture {
            Some(p) if !p.grain => lay(&mut solid, 1, p.metres, [0.0; 2]),
            Some(_) => {}
            None => solid.faces.iter_mut().for_each(|f| f.uvs.clear()),
        }
        if let Some(g) = self.paints[paint].gleam {
            g.lay(&mut solid);
        }
        self.join(group, paint, solid, color);
    }

    fn join(&mut self, group: usize, paint: usize, solid: Mesh, color: Option<[f32; 3]>) {
        let into = self.solids.entry((group, paint)).or_default();
        let base = into.positions.len() as u32;
        if let Some(c) = color {
            into.colors.resize(into.positions.len(), [1.0; 3]);
            into.colors.extend(vec![c; solid.positions.len()]);
        }
        into.positions.extend(solid.positions);
        into.faces.extend(solid.faces.into_iter().map(|mut f| {
            f.indices.iter_mut().for_each(|i| *i += base);
            f
        }));
    }
}

/// Texture places by projection, `up` along the picture's height.
fn lay(m: &mut Mesh, up: usize, metres: [f64; 2], off: [f64; 2]) {
    let normals: Vec<DVec3> = (0..m.faces.len()).map(|i| m.face_normal(i)).collect();
    for (f, n) in m.faces.iter_mut().zip(normals) {
        let a = n.abs().to_array();
        let flat = (0..3).fold(0, |b, k| if a[k] > a[b] + 1e-9 { k } else { b });
        let others = [(flat + 1) % 3, (flat + 2) % 3];
        let (u, v) = if others[0] == up {
            (others[1], others[0])
        } else {
            (others[0], others[1])
        };
        f.uvs = f
            .indices
            .iter()
            .map(|i| {
                let p = m.positions[*i as usize];
                let u = p[u] / metres[0] + off[0];
                [u as f32, (off[1] - p[v] / metres[1]) as f32]
            })
            .collect();
    }
}

/// A box with rounded edges and corners.
pub fn block(size: [f64; 3], round: f64) -> Mesh {
    soft_block(size, round, if round > 0.03 { 4 } else { 2 })
}

pub fn soft_block(size: [f64; 3], round: f64, steps: usize) -> Mesh {
    let h = size.map(|s| s.max(1e-4) / 2.0);
    let r = round.min(h[0].min(h[1]).min(h[2]) * 0.98);
    if r < 1e-5 {
        return Mesh::cuboid(h.map(|v| v * 2.0));
    }
    // Along each side: the arc of one corner, then that of the other.
    let line: Vec<(f64, f64)> = (0..=steps)
        .map(|k| {
            (
                -1.0,
                -(((steps - k) as f64 / steps as f64) * PI / 4.0).tan(),
            )
        })
        .chain((0..=steps).map(|k| (1.0, ((k as f64 / steps as f64) * PI / 4.0).tan())))
        .collect();
    let n = line.len();
    let mut m = Mesh::default();
    let mut known: BTreeMap<[usize; 3], u32> = BTreeMap::new();
    for (axis, name) in ["x", "y", "z"].iter().enumerate() {
        for side in [0, n - 1] {
            for i in 0..n - 1 {
                for j in 0..n - 1 {
                    let mut quad = [[i, j], [i + 1, j], [i + 1, j + 1], [i, j + 1]].map(|q| {
                        let mut k = [0; 3];
                        k[axis] = side;
                        k[(axis + 1) % 3] = q[0];
                        k[(axis + 2) % 3] = q[1];
                        *known.entry(k).or_insert_with(|| {
                            let part = k.map(|k| line[k]);
                            let out = DVec3::new(part[0].1, part[1].1, part[2].1).normalize();
                            let p = [0, 1, 2].map(|a| part[a].0 * (h[a] - r) + out[a] * r);
                            m.positions.push(p);
                            m.positions.len() as u32 - 1
                        })
                    });
                    if side == 0 {
                        quad.reverse();
                    }
                    let flat = i == steps && j == steps;
                    m.faces.push(Face {
                        indices: quad.to_vec(),
                        uvs: Vec::new(),
                        tag: Some(if flat {
                            name.to_string()
                        } else {
                            "bevel".into()
                        }),
                    });
                }
            }
        }
    }
    m
}

/// Like `block`, its top or bottom end drawn in: legs, trapezes.
pub fn wedge(size: [f64; 3], round: f64, top: [f64; 2], bottom: [f64; 2]) -> Mesh {
    let mut m = block(size, round);
    for p in &mut m.positions {
        let t = (p[1] / size[1] + 0.5).clamp(0.0, 1.0);
        p[0] *= bottom[0] + (top[0] - bottom[0]) * t;
        p[2] *= bottom[1] + (top[1] - bottom[1]) * t;
    }
    m
}

/// Turned on a lathe from `[radius, height]` points, straight between them.
pub fn turned(profile: &[[f64; 2]], segments: u32) -> Mesh {
    sweep::lathe(profile, None, false, 1, segments).unwrap_or_default()
}

pub fn turned_soft(profile: &[[f64; 2]], wall: Option<f64>, segments: u32) -> Mesh {
    sweep::lathe(profile, wall, true, 5, segments).unwrap_or_default()
}

pub fn rod(from: [f64; 3], to: [f64; 3], radius: f64, sides: u32) -> Mesh {
    pipe(&[from, to], radius, false, sides)
}

pub fn pipe(path: &[[f64; 3]], radius: f64, smooth: bool, sides: u32) -> Mesh {
    sweep::tube(path, &vec![radius; path.len()], smooth, 5, sides, false)
        .map(|t| t.mesh)
        .unwrap_or_default()
}

pub fn cushion(size: [f64; 3], square: f64) -> Mesh {
    sweep::cushion(DVec3::from_array(size), square)
}

/// An outline with holes, pulled to a depth about z = 0.
pub fn plate(outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>], depth: f64, round: f64) -> Mesh {
    let line = |l: &[[f64; 2]]| -> Vec<DVec2> { l.iter().map(|p| DVec2::from_array(*p)).collect() };
    let mut lines = vec![line(outer)];
    lines.extend(holes.iter().map(|h| line(h)));
    let r = extrude::regions(lines);
    let by = (round > 0.0).then_some(extrude::Rounding {
        width: round,
        segments: 2,
    });
    extrude::extrude(&r, depth, by)
        .or_else(|_| extrude::extrude(&r, depth, None))
        .unwrap_or_default()
}

pub fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[f64; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// Skin over rings of equally many points; `look` says in which of the returned meshes the
/// piece from ring `i` and point `j` on belongs. Rings run counter-clockwise seen from where
/// the last one is. The ends are closed, in the meshes `ends` names.
pub fn loft(
    rings: &[Vec<DVec3>],
    ends: [usize; 2],
    kinds: usize,
    look: impl Fn(usize, usize) -> usize,
) -> Vec<Mesh> {
    let n = rings[0].len();
    let mut out = vec![Mesh::default(); kinds];
    let mut known: Vec<BTreeMap<(usize, usize), u32>> = vec![BTreeMap::new(); kinds];
    let mut face = |kind: usize, corners: &[(usize, usize)]| {
        let mut idx: Vec<u32> = Vec::new();
        for c in corners {
            let p = rings[c.0][c.1];
            let i = *known[kind].entry(*c).or_insert_with(|| {
                out[kind].positions.push(p.to_array());
                out[kind].positions.len() as u32 - 1
            });
            let same = |o: &u32| {
                DVec3::from_array(out[kind].positions[*o as usize]).distance_squared(p) < 1e-10
            };
            if !idx.iter().any(same) {
                idx.push(i);
            }
        }
        if idx.len() > 2 {
            out[kind].faces.push(Face {
                indices: idx,
                uvs: Vec::new(),
                tag: None,
            });
        }
    };
    for i in 0..rings.len() - 1 {
        for j in 0..n {
            let k = (j + 1) % n;
            face(look(i, j), &[(i, j), (i, k), (i + 1, k), (i + 1, j)]);
        }
    }
    let last = rings.len() - 1;
    face(ends[0], &(0..n).rev().map(|j| (0, j)).collect::<Vec<_>>());
    face(ends[1], &(0..n).map(|j| (last, j)).collect::<Vec<_>>());
    out
}

/// A smooth line through points `[x, y]` with rising x, flat beyond its ends.
pub fn curve(points: &[[f64; 2]], x: f64) -> f64 {
    let n = points.len();
    if x <= points[0][0] {
        return points[0][1];
    }
    if x >= points[n - 1][0] {
        return points[n - 1][1];
    }
    let i = points.windows(2).position(|w| x < w[1][0]).unwrap_or(n - 2);
    let rise = |a: usize, b: usize| (points[b][1] - points[a][1]) / (points[b][0] - points[a][0]);
    // Slopes that never overshoot.
    let slope = |k: usize| {
        if k == 0 || k == n - 1 {
            return if k == 0 {
                rise(0, 1)
            } else {
                rise(n - 2, n - 1)
            };
        }
        let (a, b) = (rise(k - 1, k), rise(k, k + 1));
        if a * b <= 0.0 {
            0.0
        } else {
            2.0 * a * b / (a + b)
        }
    };
    let (p, q) = (points[i], points[i + 1]);
    let h = q[0] - p[0];
    let t = (x - p[0]) / h;
    let (t2, t3) = (t * t, t * t * t);
    p[1] * (2.0 * t3 - 3.0 * t2 + 1.0)
        + slope(i) * h * (t3 - 2.0 * t2 + t)
        + q[1] * (3.0 * t2 - 2.0 * t3)
        + slope(i + 1) * h * (t3 - t2)
}

/// Points on a quarter turn from 0 to 90 degrees, both ends included.
pub fn quarter(steps: usize) -> impl Iterator<Item = (f64, f64)> {
    (0..=steps).map(move |k| (k as f64 / steps as f64 * FRAC_PI_2).sin_cos())
}

pub fn ring_places(count: usize) -> impl Iterator<Item = f64> {
    (0..count).map(move |k| k as f64 / count as f64 * TAU)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shade_glows_most_where_its_bulb_is() {
        let g = Gleam {
            from: 1.3,
            to: 1.6,
            bulb: 1.4,
            off: 0.1,
        };
        let png = g.picture();
        let row = |i: u32| {
            let at = (i * GLEAM * 3) as usize;
            [png[at], png[at + 1], png[at + 2]].map(i32::from)
        };
        assert_eq!(png.len() as u32, GLEAM * GLEAM * 3);
        // A third of the way up from the bottom.
        let (top, bulb) = (row(0), row(GLEAM * 2 / 3));
        assert!(bulb[0] > 250 && top[0] < 130, "{top:?} {bulb:?}");
        // Redder at the edge.
        assert!(top[0] - top[2] > bulb[0] - bulb[2] + 10);
        let mut kit = Kit::new(1);
        let shade = kit.paint(Paint {
            gleam: Some(g),
            ..Paint::cloth("shade", [0.8; 3])
        });
        kit.add(0, shade, block([0.2, 0.3, 0.2], 0.0), at(0.0, 1.45, 0.0));
        for f in &kit.solids[&(0, shade)].faces {
            for (i, uv) in f.indices.iter().zip(&f.uvs) {
                let y = kit.solids[&(0, shade)].positions[*i as usize][1];
                assert!((f64::from(uv[1]) - (1.6 - y) / 0.3).abs() < 0.01);
            }
            assert_eq!(f.uvs.len(), f.indices.len());
        }
    }
}
