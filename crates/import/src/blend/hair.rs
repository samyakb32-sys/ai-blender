//! Hair, and particles that show other things. A file holds hair only where somebody has combed
//! it; otherwise it has the rules by which it grows, which are followed here. Where each hair
//! stands is left to chance in Blender too, so it is as dense, as long and as wild as there, but
//! not hair for hair the same. How the rules work was found by measuring.

use super::file::At;
use super::mesh::Body;
use super::nodes::geo::{Lines, On, MATERIAL, RADIUS};
use engine3d_geometry::modify::Skin;
use engine3d_geometry::noise::{noise, random};
use engine3d_geometry::{par, Face, Mesh};
use glam::{DMat3, DMat4, DQuat, DVec2, DVec3};
use std::f64::consts::{PI, TAU};

/// Most hairs of one system; more become fewer and thicker ones.
pub const MOST: usize = 80_000;
/// Most points of all hairs of one system.
const MOST_POINTS: usize = 1_000_000;
/// Most pieces of one hair.
const MOST_PIECES: usize = 32;
/// Most that stand in for more, before they are thinned.
const MOST_ASKED: i64 = 20_000_000;

const EDITED: i64 = 1 << 11;

/// One hair, or the place of a particle.
#[derive(Clone, Default, Debug)]
pub struct Strand {
    pub p: Vec<DVec3>,
    pub uv: DVec2,
    pub normal: DVec3,
    /// Vertex groups at its root and how much it belongs to them.
    pub groups: Vec<(u32, f64)>,
    /// A number of its own, 0 to 1.
    pub chance: f64,
}

impl Strand {
    pub fn length(&self) -> f64 {
        self.p.windows(2).map(|p| p[0].distance(p[1])).sum()
    }
}

/// The numbers of a system. `p`: the system, `s`: its settings.
pub struct Rules<'a> {
    pub p: At<'a>,
    pub s: At<'a>,
    seed: u64,
    /// How what it is on is turned.
    base: DQuat,
}

/// A number by chance, 0 to 1.
fn any(seed: u64, i: usize, what: i64) -> f64 {
    random([i as i64, what, 0], seed)
}

/// A spot by chance in a ball of radius 1.
fn ball(seed: u64, i: usize, what: i64) -> DVec3 {
    let z = any(seed, i, what) * 2.0 - 1.0;
    let (turn, far) = (any(seed, i, what + 1) * TAU, any(seed, i, what + 2).cbrt());
    let wide = (1.0 - z * z).max(0.0).sqrt();
    DVec3::new(wide * turn.cos(), wide * turn.sin(), z) * far
}

/// How far along something is that starts slowly (above 0) or fast (below).
fn bent(t: f64, shape: f64) -> f64 {
    let e = match shape > 0.0 {
        true => 1.0 + 9.0 * shape,
        false => (1.0 + shape).max(1e-3),
    };
    t.max(0.0).powf(e)
}

/// A triangle that hair grows on, in the world.
struct Patch {
    v: [u32; 3],
    uv: [DVec2; 3],
    smooth: bool,
    normal: DVec3,
}

/// What hair grows on.
pub struct Ground {
    p: Vec<DVec3>,
    soft: Vec<DVec3>,
    patches: Vec<Patch>,
    weights: Vec<Vec<(u32, f64)>>,
    /// Faces as the file counts them: of three or four corners.
    faces: Vec<[u32; 4]>,
    /// Whether some had more corners.
    many: bool,
}

impl Ground {
    pub fn new(body: &Body, world: &DMat4) -> Ground {
        let m = &body.mesh;
        let at = |p: &[f64; 3]| world.transform_point3(DVec3::from_array(*p));
        let p: Vec<DVec3> = m.positions.iter().map(at).collect();
        let side = if world.determinant() < 0.0 { -1.0 } else { 1.0 };
        let mut out = Ground {
            soft: vec![DVec3::ZERO; p.len()],
            patches: Vec::new(),
            weights: body.weights.clone(),
            faces: Vec::new(),
            many: m.faces.iter().any(|f| f.indices.len() > 4),
            p,
        };
        for f in &m.faces {
            let smooth = super::mesh::read_tag(f.tag.as_deref()).1;
            let uv = |k: usize| {
                f.uvs
                    .get(k)
                    .map_or(DVec2::ZERO, |u| DVec2::from_array(u.map(f64::from)))
            };
            let i = &f.indices;
            for k in 1..i.len().saturating_sub(1) {
                let v = [i[0], i[k], i[k + 1]];
                let [a, b, c] = v.map(|v| out.p[v as usize]);
                let wide = (b - a).cross(c - a) * side;
                for v in v {
                    out.soft[v as usize] += wide;
                }
                out.patches.push(Patch {
                    v,
                    uv: [uv(0), uv(k), uv(k + 1)],
                    smooth,
                    normal: wide.normalize_or_zero(),
                });
            }
            match i.len() {
                0..=2 => {}
                4 => out.faces.push([i[0], i[1], i[2], i[3]]),
                n => out
                    .faces
                    .extend((1..n - 1).map(|k| [i[0], i[k], i[k + 1], i[k + 1]])),
            }
        }
        for n in &mut out.soft {
            *n = n.normalize_or_zero();
        }
        out
    }

    fn same(&self, other: &Ground) -> bool {
        self.p.len() == other.p.len() && self.faces == other.faces
    }

    /// The small face, and where on it, that a spot of a face lies on once this was subdivided.
    /// Its corners are in the order that Blender has them, which goes along the sides of the face
    /// they came from.
    fn finer(&self, by: &Ground, face: usize, w: &[f64; 4]) -> Option<Finer> {
        let corners = |f: &[u32; 4]| if f[2] == f[3] { 3 } else { 4 };
        let first: usize = self.faces.iter().map(corners).sum();
        let of = self.faces.get(face)?;
        if self.many || first == 0 || !by.faces.len().is_multiple_of(first) {
            return None;
        }
        let mut levels = 1;
        while first << (2 * (levels - 1)) < by.faces.len() {
            levels += 1;
        }
        if first << (2 * (levels - 1)) != by.faces.len() {
            return None;
        }
        let start: usize = self.faces[..face].iter().map(corners).sum();
        // Which corner of the small face is the first along the sides, and where the spot is.
        let (mut at, mut turned, mut u, mut v);
        // The corner of a triangle it is at, and how much of that corner's part it is.
        let (mut part, mut from, mut size) = (None, DVec2::ZERO, 1.0);
        if corners(of) == 4 {
            (u, v) = (w[1] + w[2], w[2] + w[3]);
            let (k, s, t) = quarter(u, v);
            (at, turned, u, v) = (start + k, (4 - k) % 4, s, t);
        } else {
            let w = [w[0], w[1], w[2] + w[3]];
            let k = (0..3).fold(0, |a, b| if w[b] > w[a] { b } else { a });
            let (b, d) = (w[(k + 1) % 3], w[(k + 2) % 3]);
            let e = 2.0 * (b - d);
            let root = ((3.0 - e).powi(2) - 24.0 * d).max(0.0).sqrt();
            v = ((3.0 - e - root) / 2.0).clamp(0.0, 1.0);
            u = (v + e).clamp(0.0, 1.0);
            (at, turned) = (start + k, 0);
            part = Some(k);
        }
        for _ in 1..levels {
            let (k, s, t) = quarter(u, v);
            size /= 2.0;
            from += DVec2::from_array(CORNERS[k]) * size;
            (at, u, v) = (at * 4 + (k + turned) % 4, s, t);
            turned = (4 - k) % 4;
        }
        let f = by.faces.get(at)?;
        Some(Finer {
            face: [0, 1, 2, 3].map(|k| f[(k + turned) % 4]),
            w: mix4(u, v),
            sides: part.map(|k| {
                [0, 1, 2].map(|c| {
                    let at = from + DVec2::from_array(CORNERS[c]) * size;
                    let m = mix4(at.x, at.y);
                    // Of this corner, the next and the one before.
                    let (own, half, third) = (m[0], 0.5, m[2] / 3.0);
                    let w = [
                        own + (m[1] + m[3]) * half + third,
                        m[1] * half + third,
                        m[3] * half + third,
                    ];
                    DVec2::new(w[(4 - k) % 3], w[(5 - k) % 3])
                })
            }),
        })
    }

    /// How much of a vertex group there is, as a mix of points.
    fn groups(&self, v: &[u32], w: &[f64]) -> Vec<(u32, f64)> {
        let mut out: Vec<(u32, f64)> = Vec::new();
        for (v, w) in v.iter().zip(w) {
            for (g, x) in self.weights.get(*v as usize).into_iter().flatten() {
                match out.iter_mut().find(|o| o.0 == *g) {
                    Some(o) => o.1 += x * w,
                    None => out.push((*g, x * w)),
                }
            }
        }
        out
    }

    fn root(&self, patch: &Patch, w: [f64; 3], chance: f64) -> Strand {
        let mix = |p: [DVec3; 3]| p[0] * w[0] + p[1] * w[1] + p[2] * w[2];
        let normal = match patch.smooth {
            true => mix(patch.v.map(|v| self.soft[v as usize])).normalize_or(patch.normal),
            false => patch.normal,
        };
        Strand {
            p: vec![mix(patch.v.map(|v| self.p[v as usize]))],
            uv: patch.uv[0] * w[0] + patch.uv[1] * w[1] + patch.uv[2] * w[2],
            normal,
            groups: self.groups(&patch.v, &w),
            chance,
        }
    }
}

const CORNERS: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

fn mix4(u: f64, v: f64) -> [f64; 4] {
    [(1.0 - u) * (1.0 - v), u * (1.0 - v), u * v, (1.0 - u) * v]
}

/// A face of a subdivided mesh and how much of its corners a spot has.
struct Finer {
    face: [u32; 4],
    w: [f64; 4],
    /// On a triangle: where its first corners are between the first side and the last.
    sides: Option<[DVec2; 3]>,
}

/// The quarter of a square a spot is in, by the corner it has, and where it is there.
fn quarter(u: f64, v: f64) -> (usize, f64, f64) {
    let (right, up) = (u >= 0.5, v >= 0.5);
    let k = match (right, up) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) => 2,
        (false, true) => 3,
    };
    let of = |x: f64, far: bool| (x * 2.0 - f64::from(u8::from(far))).clamp(0.0, 1.0);
    (k, of(u, right), of(v, up))
}

impl<'a> Rules<'a> {
    pub fn new(p: At<'a>, s: At<'a>, base: DQuat) -> Rules<'a> {
        let seed = (p.n("seed") as u64).wrapping_mul(7919) + 11;
        Rules { p, s, seed, base }
    }

    /// How much of one of its vertex groups there is at a hair; 1 where it has none.
    fn part(&self, which: usize, groups: &[(u32, f64)]) -> f64 {
        let g = self.p.nth("vgroup", which) as i64;
        if g <= 0 {
            return 1.0;
        }
        let own = groups.iter().find(|w| i64::from(w.0) == g - 1);
        let w = own.map_or(0.0, |w| w.1).clamp(0.0, 1.0);
        match self.p.n("vg_neg") & (1 << which) != 0 {
            true => 1.0 - w,
            false => w,
        }
    }

    pub fn hair(&self) -> bool {
        self.s.n("type") == 2
    }

    /// Whether it grows on the mesh as its modifiers leave it, not only on what was there before.
    pub fn whole_stack(&self) -> bool {
        self.s.n("use_modifier_stack") != 0
    }

    fn kids(&self) -> i64 {
        match self.s.n("childtype") {
            0 => 0,
            _ => self.s.n("ren_child_nbr").max(0),
        }
    }

    /// `n` places over the surface, evenly and by chance.
    fn spread(&self, on: &Ground, n: usize, salt: u64) -> Vec<Strand> {
        let seed = self.seed.wrapping_add(salt);
        if self.s.n("from") == 0 && !on.p.is_empty() && salt == 0 {
            let one = |i: usize| {
                let v = match n <= on.p.len() {
                    true => i * on.p.len() / n,
                    false => i % on.p.len(),
                };
                let uv = on.patches.iter().find(|p| p.v.contains(&(v as u32)));
                let uv = uv.map_or(DVec2::ZERO, |p| {
                    (0..3)
                        .find(|k| p.v[*k] == v as u32)
                        .map_or(DVec2::ZERO, |k| p.uv[k])
                });
                Strand {
                    p: vec![on.p[v]],
                    uv,
                    normal: on.soft[v],
                    groups: on.groups(&[v as u32], &[1.0]),
                    chance: any(seed, i, 9),
                }
            };
            return (0..n).map(one).collect();
        }
        let dense = |p: &Patch, w: [f64; 3]| self.part(0, &on.groups(&p.v, &w));
        let mut sum = 0.0;
        let sums = on.patches.iter().map(|p| {
            let [a, b, c] = p.v.map(|v| on.p[v as usize]);
            let corners = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let share = corners.map(|w| dense(p, w)).iter().sum::<f64>() / 3.0;
            sum += (b - a).cross(c - a).length() * share;
            sum
        });
        let sums: Vec<f64> = sums.collect();
        if sum.is_nan() || sum <= 0.0 || sum.is_infinite() {
            return Vec::new();
        }
        par::map(n, |i| {
            let x = (i as f64 + any(seed, i, 0)) / n as f64 * sum;
            let k = sums.partition_point(|s| *s <= x).min(sums.len() - 1);
            let p = &on.patches[k];
            let mut w = [1.0, 0.0, 0.0];
            for t in 0..12 {
                let (mut a, mut b) = (any(seed, i, 20 + 3 * t), any(seed, i, 21 + 3 * t));
                if a + b > 1.0 {
                    (a, b) = (1.0 - a, 1.0 - b);
                }
                w = [1.0 - a - b, a, b];
                if any(seed, i, 22 + 3 * t) <= dense(p, w) {
                    break;
                }
            }
            on.root(p, w, any(seed, i, 9))
        })
    }

    /// How fast a particle or a hair leaves the surface, in the world.
    fn speed(&self, root: &Strand, i: usize, turn: &DQuat) -> DVec3 {
        let s = &self.s;
        let n = root.normal;
        let side = n.cross(DVec3::Z);
        let side = side.normalize_or(DVec3::X);
        // Along the surface: downhill, turned by its phase.
        let down = side.cross(n) * -1.0;
        let (sin, cos) = (s.f("tanphase") * PI).sin_cos();
        let tangent = down * cos + side * sin;
        let wild = DVec3::from_array([60, 61, 62].map(|k| any(self.seed, i, k) * 2.0 - 1.0));
        n * s.f("normfac")
            + *turn * DVec3::from_array(s.v("ob_vel"))
            + tangent * s.f("tanfac") * self.part(9, &root.groups)
            + wild * s.f("randfac")
    }

    /// The hairs that are kept, as their points: combed ones from the file, others grown.
    pub fn parents(&self, raw: &Ground, on: &Ground, world: &DMat4) -> Result<Vec<Strand>, String> {
        let s = &self.s;
        let total = self.p.n("totpart").clamp(0, MOST_ASKED) as usize;
        if self.p.n("flag") & EDITED != 0 && total > 0 {
            let all = self.p.many("particles", "ParticleData", total);
            let made = all.iter().enumerate();
            let made = made.filter_map(|(i, p)| self.combed(p, i, raw, on, world));
            let made: Vec<Strand> = made.collect();
            if !made.is_empty() {
                return Ok(made);
            }
        }
        let n = s.n("totpart").clamp(0, MOST_ASKED) as usize;
        // Without children it is these that are seen: as many as may be.
        let n = if self.kids() == 0 {
            n.min(MOST)
        } else {
            n.min(MOST / 2)
        };
        let steps = s.n("hair_step").clamp(1, 50) as usize;
        let turn = world.to_scale_rotation_translation().1;
        let time = 4.0 * Some(s.f("timetweak")).filter(|t| *t > 0.0).unwrap_or(1.0);
        let wild = s.f("brownfac");
        let mut out = self.places(raw, on, n, 0);
        if out.is_empty() {
            return Err("it grows on nothing".into());
        }
        for (i, h) in out.iter_mut().enumerate() {
            // With children it is only those that are shorter.
            let short = match s.n("childtype") {
                0 => {
                    let by = s.f("randlength").clamp(0.0, 1.0) * any(self.seed, i, 70);
                    (1.0 - by) * self.part(2, &h.groups)
                }
                _ => 1.0,
            };
            let by = time * short / steps as f64;
            let mut v = self.speed(h, i, &turn);
            let mut p = h.p[0];
            for k in 0..steps {
                if wild > 0.0 {
                    v += ball(self.seed, i, 100 + 3 * k as i64) * wild * 1.9 / steps as f64;
                }
                p += v * by;
                h.p.push(p);
            }
        }
        Ok(out)
    }

    /// Places on the mesh after its modifiers. They are spread over the mesh before them, unless
    /// the system says otherwise, and lie where those spots went.
    fn places(&self, raw: &Ground, on: &Ground, n: usize, salt: u64) -> Vec<Strand> {
        if self.whole_stack() || raw.same(on) || raw.patches.is_empty() {
            return self.spread(on, n, salt);
        }
        let mut all = self.spread(raw, n, salt);
        let skin = Mesh {
            positions: on.p.iter().map(|p| p.to_array()).collect(),
            faces: on
                .patches
                .iter()
                .map(|p| Face {
                    indices: p.v.to_vec(),
                    uvs: Vec::new(),
                    tag: None,
                })
                .collect(),
            colors: Vec::new(),
            smooth_deg: None,
        };
        let near = Skin::new(&skin);
        let soft = on.patches.iter().any(|p| p.smooth);
        let moved = par::map(all.len(), |i| {
            let p = all[i].p[0];
            let (q, n) = near.nearest(p, f64::INFINITY)?;
            let mixed = near.mix(p, DVec3::ZERO).filter(|_| soft);
            let n = mixed.map_or(n, |(v, w)| {
                let s: DVec3 = (0..3).map(|k| on.soft[v[k] as usize] * w[k]).sum();
                s.normalize_or(n)
            });
            Some((q, n))
        });
        for (h, m) in all.iter_mut().zip(moved) {
            if let Some((p, n)) = m {
                (h.p[0], h.normal) = (p, n);
            }
        }
        all
    }

    fn combed(&self, p: &At, i: usize, raw: &Ground, on: &Ground, world: &DMat4) -> Option<Strand> {
        let n = p.n("totkey").clamp(0, 10_000) as usize;
        let keys = p.many("hair", "HairKey", n);
        if keys.len() < 2 {
            return None;
        }
        let own = world.inverse();
        let w = p.v::<4>("fuv");
        // The face it stands on, after the modifiers or before them.
        let after = p.n("num_dmcache");
        let (g, f) = match usize::try_from(after) {
            Ok(k) if raw.same(on) => (on, on.faces.get(k)),
            _ => (
                raw,
                usize::try_from(p.n("num"))
                    .ok()
                    .and_then(|k| raw.faces.get(k)),
            ),
        };
        let mut w = w;
        let mut f = *f.or_else(|| g.faces.first())?;
        let mut g = g;
        // After a subdivision it stands on one of the smaller faces.
        let num = usize::try_from(p.n("num")).ok();
        let finer = num.filter(|_| !raw.same(on));
        let finer = finer.and_then(|k| raw.finer(on, k, &w));
        let moved_on = finer.is_some();
        let mut sides = None;
        if let Some(k) = finer {
            (g, f, w, sides) = (on, k.face, k.w, k.sides);
        }
        let at = |k: usize| own.transform_point3(g.p[f[k] as usize]);
        let root = (0..4).map(|k| at(k) * w[k]).sum::<DVec3>();
        // Along the first side of the face it came from.
        let along = match sides {
            Some([a, b, c]) => {
                let (b, c) = (b - a, c - a);
                let whole = b.x * c.y - c.x * b.y;
                ((at(1) - at(0)) * c.y - (at(2) - at(0)) * b.y) * whole.signum()
            }
            None => at(1) - at(0),
        };
        let y = along.normalize_or(DVec3::Y);
        let z = (at(1) - at(0)).cross(at(2) - at(0)).normalize_or(DVec3::Z);
        let frame = DMat3::from_cols(y.cross(z), y, z);
        let mut shift = DVec3::ZERO;
        if !raw.same(on) && !moved_on {
            // Where its spot of the mesh went.
            let here = world.transform_point3(root);
            let skin = on.p.iter().zip(&on.soft);
            let near = skin.min_by(|a, b| {
                a.0.distance_squared(here)
                    .total_cmp(&b.0.distance_squared(here))
            });
            let moved = near.map_or(DVec3::ZERO, |(q, n)| *n * (*q - here).dot(*n));
            shift = own.transform_vector3(moved);
        }
        let point = |k: &At| {
            let co = DVec3::from_array(k.v("co"));
            world.transform_point3(root + shift + frame * co)
        };
        let m = world.inverse().transpose();
        Some(Strand {
            p: keys.iter().map(point).collect(),
            uv: g
                .patches
                .iter()
                .find(|p| p.v[0] == f[0] && p.v[1] == f[1])
                .map_or(DVec2::ZERO, |p| {
                    p.uv[0] * w[0] + p.uv[1] * w[1] + p.uv[2] * (w[2] + w[3])
                }),
            normal: m.transform_vector3(z).normalize_or(DVec3::Z),
            groups: g.groups(&f, &w),
            chance: any(self.seed, i, 9),
        })
    }

    /// Pieces of each hair.
    fn pieces(&self) -> usize {
        1 << self.s.n("ren_step").clamp(1, 5)
    }

    /// The hairs that are seen, and how many times as thick each has to be if they are fewer
    /// than there should be.
    pub fn seen(&self, parents: Vec<Strand>, raw: &Ground, on: &Ground) -> (Vec<Strand>, f64) {
        let s = &self.s;
        let pieces = self.pieces();
        let soft = s.n("flag") & (1 << 10) != 0;
        let paths: Vec<Vec<DVec3>> =
            par::map(parents.len(), |i| along(&parents[i].p, pieces, soft));
        let each = self.kids();
        if each == 0 || parents.is_empty() {
            let asked = self.s.n("totpart").clamp(1, MOST_ASKED) as f64;
            let fewer = match self.p.n("flag") & EDITED != 0 {
                true => 1.0,
                false => (asked / parents.len().max(1) as f64).max(1.0),
            };
            let all = parents.into_iter().zip(paths);
            return (all.map(|(h, p)| Strand { p, ..h }).collect(), fewer);
        }
        let frames: Vec<Vec<[DVec3; 2]>> = par::map(paths.len(), |i| ways(&paths[i]));
        let asked = (parents.len() as i64).saturating_mul(each).min(MOST_ASKED) as usize;
        let n = asked.min(MOST);
        let all = match s.n("childtype") {
            2 => {
                let roots = self.places(raw, on, n, 977);
                let places = parents.iter().map(|p| p.p[0]).collect();
                let near = Near::new(places);
                par::map(roots.len(), |i| {
                    let close = near.four(roots[i].p[0]);
                    self.between(&roots[i], i, &close, &paths, &frames)
                })
            }
            _ => par::map(n, |i| {
                // Those left out are spread over all parents.
                let k = (i * parents.len() / n).min(parents.len() - 1);
                self.beside(&parents[k], i, &paths[k], &frames[k])
            }),
        };
        let mut all = all;
        if s.n("draw") & 256 != 0 {
            all.extend(
                parents
                    .into_iter()
                    .zip(paths)
                    .map(|(h, p)| Strand { p, ..h }),
            );
        }
        (all, asked as f64 / n.max(1) as f64)
    }

    fn beside(&self, parent: &Strand, i: usize, path: &[DVec3], frame: &[[DVec3; 2]]) -> Strand {
        let s = &self.s;
        let b = ball(self.seed, i, 200) * s.f("childrad");
        let [x, y] = frame[0];
        let z = y.cross(x);
        let off = x * b.x + y * b.y - z * b.z * s.f("childflat");
        let own = path.iter().map(|p| *p + off).collect();
        let h = Strand {
            p: own,
            chance: any(self.seed, i, 201),
            ..parent.clone()
        };
        self.styled(h, i, path, frame)
    }

    fn between(
        &self,
        root: &Strand,
        i: usize,
        close: &[(usize, f64)],
        paths: &[Vec<DVec3>],
        frames: &[Vec<[DVec3; 2]>],
    ) -> Strand {
        let sum: f64 = close.iter().map(|c| c.1).sum();
        let own = (0..paths[0].len()).map(|k| {
            let way: DVec3 = close
                .iter()
                .map(|(c, w)| (paths[*c][k] - paths[*c][0]) * *w)
                .sum();
            root.p[0] + way / sum.max(1e-12)
        });
        let h = Strand {
            p: own.collect(),
            ..root.clone()
        };
        let k = close[0].0;
        self.styled(h, i, &paths[k], &frames[k])
    }

    /// Clumps, curls, roughness and length of a child.
    fn styled(&self, mut h: Strand, i: usize, path: &[DVec3], frame: &[[DVec3; 2]]) -> Strand {
        let (s, seed) = (&self.s, self.seed);
        let last = (path.len() - 1).max(1) as f64;
        let clump = s.f("clumpfac").clamp(-1.0, 1.0) * self.part(3, &h.groups);
        let shape = s.f("clumppow");
        let kink = s.n("kink");
        let amp = s.f("kink_amp")
            * self.part(4, &h.groups)
            * (1.0 - s.f("kink_amp_random") * any(seed, i, 210));
        let freq = s.f("kink_freq") * self.part(4, &h.groups);
        let flat = s.f("kink_flat").clamp(0.0, 1.0);
        let twist = s.f("twist") * self.part(12, &h.groups) * TAU;
        let rough1 = s.f("rough1") * self.part(5, &h.groups);
        let size1 = s.f("rough1_size").max(1e-3);
        let rough2 = match any(seed, i, 211) >= s.f("rough2_thres") {
            true => s.f("rough2") * self.part(6, &h.groups),
            false => 0.0,
        };
        let size2 = s.f("rough2_size").max(1e-3);
        let end = ball(seed, i, 212) * s.f("rough_end") * self.part(7, &h.groups) * 1.3;
        let end_shape = s.f("rough_end_shape").max(1e-3);
        // Those of one parent wave together.
        let root = path[0];
        let way = |p: DVec3, seed: u64| {
            DVec3::new(
                noise(p, seed, None),
                noise(p, seed + 1, None),
                noise(p, seed + 2, None),
            )
        };
        let own = h.chance * 977.0;
        for (k, p) in h.p.iter_mut().enumerate() {
            let t = k as f64 / last;
            let (mid, [x, y]) = (path[k], frame[k]);
            let mut off = *p - mid;
            let drawn = match clump >= 0.0 {
                true => clump * bent(t, shape),
                false => -clump * bent(1.0 - t, shape),
            };
            off *= 1.0 - drawn;
            if twist != 0.0 {
                off = DQuat::from_axis_angle(x.cross(y).normalize_or(DVec3::Z), twist * t) * off;
            }
            if kink != 0 {
                let a = amp * (1.0 - drawn * s.f("kink_amp_clump"));
                let turn = freq * PI * bent(t, s.f("kink_shape"));
                let (sin, cos) = turn.sin_cos();
                let was = off;
                match kink {
                    1 => off = off * (1.0 - flat) + (x * sin - y * cos) * a,
                    2 => off *= 1.0 + a * sin,
                    3 => off = off * (1.0 - flat) - y * sin * a,
                    4 => {
                        // Three that go over and under each other.
                        let turn = turn + (i % 3) as f64 * TAU / 3.0;
                        off = off * 0.3 + x * turn.sin() * a + y * (2.0 * turn).sin() * a * 0.5;
                    }
                    _ => {}
                }
                // Between several parents it only sets in by and by.
                if s.n("childtype") == 2 {
                    off = was.lerp(off, (PI / 2.0 * (t * freq).abs().min(1.0)).sin());
                }
            }
            *p = mid + off;
            if rough1 != 0.0 {
                let here = DVec3::new(root.x, root.y + root.z, t * 0.95 + 0.5) / size1;
                *p += way(here, 31) * rough1 * 0.65 * (t * 4.0 / size1).min(1.0);
            }
            if rough2 != 0.0 {
                let here = DVec3::new(own, t * 2.0 / size2, 0.5);
                *p += way(here, 41) * rough2 * 0.6 * (t * 8.0).min(1.0);
            }
            *p += (x * end.x + y * end.y) * t.powf(end_shape);
        }
        // Cut to its length.
        let cut = match any(seed, i, 220) >= s.f("clength_thres") {
            true => s.f("clength").clamp(0.0, 1.0),
            false => 1.0,
        };
        let cut = cut
            * (1.0 - s.f("randlength").clamp(0.0, 1.0) * any(seed, i, 221))
            * self.part(2, &h.groups);
        if cut < 1.0 {
            let was = h.p.clone();
            for (k, p) in h.p.iter_mut().enumerate() {
                let x = k as f64 * cut;
                let a = (x as usize).min(was.len() - 2);
                *p = was[a].lerp(was[a + 1], x - a as f64);
            }
        }
        h
    }

    /// How thick a hair is from root to tip.
    pub fn wide(&self, t: f64) -> f64 {
        let s = &self.s;
        if !s.has("rad_root") {
            return 0.01 * (1.0 - t);
        }
        let shape = s.f("shape").clamp(-0.999, 0.999);
        let e = if shape > 0.0 {
            1.0 / (1.0 - shape)
        } else {
            1.0 + shape
        };
        let (root, tip) = (s.f("rad_root"), s.f("rad_tip"));
        let closed = s.n("shape_flag") & 1 != 0 && t >= 1.0;
        let w = tip + (root - tip) * (1.0 - t).max(0.0).powf(e);
        if closed {
            0.0
        } else {
            w * s.f("rad_scale")
        }
    }
}

/// Finds the hairs that stand nearest to a spot.
struct Near {
    p: Vec<DVec3>,
    low: DVec3,
    step: f64,
    cells: std::collections::HashMap<[i64; 3], Vec<u32>>,
}

impl Near {
    fn new(p: Vec<DVec3>) -> Near {
        let low = p.iter().fold(DVec3::INFINITY, |a, b| a.min(*b));
        let high = p.iter().fold(DVec3::NEG_INFINITY, |a, b| a.max(*b));
        let size = (high - low).max(DVec3::splat(1e-9));
        // About two to a cell on a surface.
        let area = size.x * size.y + size.y * size.z + size.z * size.x;
        let step = (2.0 * area / p.len() as f64)
            .sqrt()
            .max(size.max_element() / 500.0)
            .max(1e-9);
        let mut out = Near {
            p: Vec::new(),
            low,
            step,
            cells: Default::default(),
        };
        for (i, q) in p.iter().enumerate() {
            out.cells.entry(out.cell(*q)).or_default().push(i as u32);
        }
        out.p = p;
        out
    }

    fn cell(&self, p: DVec3) -> [i64; 3] {
        ((p - self.low) / self.step)
            .to_array()
            .map(|v| v.floor() as i64)
    }

    /// Up to four, the nearest first, and how much each counts.
    fn four(&self, p: DVec3) -> Vec<(usize, f64)> {
        let c = self.cell(p);
        let mut found: Vec<(f64, usize)> = Vec::new();
        let most = 4.min(self.p.len());
        let mut r = 1;
        loop {
            found.clear();
            for x in -r..=r {
                for y in -r..=r {
                    for z in -r..=r {
                        let at = [c[0] + x, c[1] + y, c[2] + z];
                        let here = self.cells.get(&at).into_iter().flatten();
                        found.extend(here.map(|i| (self.p[*i as usize].distance(p), *i as usize)));
                    }
                }
            }
            if found.len() >= most {
                break;
            }
            if r > 6 {
                found = (0..self.p.len())
                    .map(|i| (self.p[i].distance(p), i))
                    .collect();
                break;
            }
            r *= 2;
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        found.truncate(4);
        // One as far away as the last has no say.
        let far = found.last().map_or(1.0, |f| f.0).max(1e-9) * 1.0001;
        let alone = found.len() == 1;
        let w = |d: f64| {
            if alone {
                1.0
            } else {
                (1.0 - d / far).max(0.0).powi(2) + 1e-9
            }
        };
        found.into_iter().map(|(d, i)| (i, w(d))).collect()
    }
}

/// A smooth way through the points of a hair, as so many pieces of the same share.
fn along(p: &[DVec3], pieces: usize, soft: bool) -> Vec<DVec3> {
    let n = p.len();
    if n < 2 {
        return vec![p.first().copied().unwrap_or_default(); pieces + 1];
    }
    let at = |i: isize| match i {
        i if i < 0 => p[0] * 2.0 - p[1],
        i if i as usize >= n => p[n - 1] * 2.0 - p[n - 2],
        i => p[i as usize],
    };
    let one = |k: usize| {
        let x = k as f64 / pieces as f64 * (n - 1) as f64;
        let i = (x as usize).min(n - 2);
        let t = x - i as f64;
        let [a, b, c, d] = [-1, 0, 1, 2].map(|o| at(i as isize + o));
        let (t2, t3) = (t * t, t * t * t);
        if soft {
            (a * (1.0 - 3.0 * t + 3.0 * t2 - t3)
                + b * (4.0 - 6.0 * t2 + 3.0 * t3)
                + c * (1.0 + 3.0 * t + 3.0 * t2 - 3.0 * t3)
                + d * t3)
                / 6.0
        } else {
            (b * 2.0
                + (c - a) * t
                + (a * 2.0 - b * 5.0 + c * 4.0 - d) * t2
                + (b * 3.0 - a - c * 3.0 + d) * t3)
                * 0.5
        }
    };
    (0..=pieces).map(one).collect()
}

/// Two ways across a hair at each of its points, turned as little as can be on the way.
fn ways(p: &[DVec3]) -> Vec<[DVec3; 2]> {
    let n = p.len();
    let ahead = |i: usize| {
        let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
        (p[b] - p[a]).normalize_or_zero()
    };
    let mut t = ahead(0);
    if t == DVec3::ZERO {
        t = DVec3::Z;
    }
    let side = if t.x.abs() > 0.9 { DVec3::Y } else { DVec3::X };
    let mut x = (side - t * side.dot(t)).normalize_or(DVec3::X);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let now = ahead(i);
        if now != DVec3::ZERO {
            x = (DQuat::from_rotation_arc(t, now) * x).normalize_or(x);
            t = now;
        }
        out.push([x, t.cross(x)]);
    }
    out
}

/// As few points as do for these hairs: straight ones need only their ends.
pub fn simpler(all: &mut [Strand], fine: f64, least: usize) {
    let Some(pieces) = all.first().map(|h| h.p.len() - 1) else {
        return;
    };
    let some = all.iter().step_by((all.len() / 500).max(1));
    let some: Vec<&Strand> = some.collect();
    let off = |k: usize| {
        let by = pieces / k;
        let one = |h: &&Strand| {
            (0..=pieces)
                .map(|i| {
                    let a = (i / by).min(k - 1);
                    let t = (i - a * by) as f64 / by as f64;
                    h.p[a * by].lerp(h.p[(a + 1) * by], t).distance(h.p[i])
                })
                .fold(0.0, f64::max)
        };
        let mut d: Vec<f64> = some.iter().map(one).collect();
        d.sort_by(f64::total_cmp);
        d.get(d.len() * 9 / 10).copied().unwrap_or(0.0)
    };
    // Few enough points for all of them together, however much they curl.
    let most = (MOST_POINTS / all.len().max(1)).clamp(2, MOST_PIECES + 1) - 1;
    let fits = |k: &usize| pieces % k == 0;
    let mut use_ = pieces;
    for k in (1..=pieces).filter(fits) {
        if k >= least.min(pieces) && (off(k) <= fine || k * 2 > most) {
            use_ = k;
            break;
        }
    }
    let by = pieces / use_;
    if by > 1 {
        for h in all {
            h.p = h.p.iter().step_by(by).copied().collect();
        }
    }
}

/// Lines as hairs with the same number of points each, how wide they are there, and the number of
/// the material most of them have.
pub fn of_lines(of: &Lines) -> (Vec<Strand>, Vec<Vec<f64>>, usize) {
    let (thick, uv) = (of.attrs.get(RADIUS), of.attrs.get("surface_uv_coordinate"));
    let material = of.attrs.get(MATERIAL).and_then(|m| m.v.first());
    let spans: Vec<(usize, usize)> = of.spans();
    let most = (MOST_POINTS / spans.len().clamp(1, MOST)).clamp(1, 200);
    let pieces = of.n.iter().enumerate();
    let pieces = pieces.map(|(i, n)| (*n).max(1) - 1 + usize::from(of.closed[i]));
    let pieces = pieces.max().unwrap_or(1).clamp(1, most);
    let (mut all, mut wide) = (Vec::new(), Vec::new());
    for (i, (a, b)) in spans
        .into_iter()
        .enumerate()
        .filter(|s| s.1 .1 - s.1 .0 > 1)
    {
        let n = b - a;
        let steps = n - 1 + usize::from(of.closed[i]);
        let spot = |k: usize| {
            let x = k as f64 / pieces as f64 * steps as f64;
            let j = (x as usize).min(steps - 1);
            (a + j, a + (j + 1) % n, x - j as f64)
        };
        let r = |k: usize| thick.and_then(|t| t.v.get(k)).map_or(0.005, |v| v.x);
        let uv = uv.and_then(|u| u.v.get(if u.on == On::Curve { i } else { a }));
        let p = (0..=pieces).map(|k| {
            let (a, b, t) = spot(k);
            of.p[a].lerp(of.p[b], t)
        });
        all.push(Strand {
            p: p.collect(),
            uv: uv.map_or(DVec2::ZERO, |u| DVec2::new(u.x, u.y)),
            normal: DVec3::Z,
            groups: Vec::new(),
            chance: any(5, i, 9),
        });
        let r = (0..=pieces).map(|k| {
            let (a, b, t) = spot(k);
            2.0 * (r(a) + (r(b) - r(a)) * t)
        });
        wide.push(r.collect());
    }
    (all, wide, material.map_or(0, |m| m.x.max(0.0) as usize))
}

/// Hairs as thin tubes of three sides, as this engine makes its own. `wide`: across, at a hair
/// and a share of its length. All of them have as many points.
pub fn tubes(all: &[Strand], wide: &(dyn Fn(usize, usize) -> f64 + Sync), skin: bool) -> Mesh {
    let Some(rings) = all.first().map(|h| h.p.len()) else {
        return Mesh::default();
    };
    // Seen from all sides a tube of three sides is on average as wide as a round one that is
    // less thick.
    const ROUND: f64 = 2.0 * PI / (3.0 * 1.732_050_807_568_877_2);
    let rows = par::map(all.len(), |i| {
        let h = &all[i];
        let w = ways(&h.p);
        let turn = h.chance * TAU;
        let most = wide(i, 0).abs();
        let mut out = Vec::with_capacity(rings * 3);
        for (k, p) in h.p.iter().enumerate() {
            let r = (wide(i, k) / 2.0).max(most * 0.01) * ROUND;
            for c in 0..3 {
                let (sin, cos) = (turn + f64::from(c) * TAU / 3.0).sin_cos();
                out.push((*p + (w[k][0] * cos + w[k][1] * sin) * r).to_array());
            }
        }
        out
    });
    let mut faces = Vec::with_capacity(all.len() * (rings - 1) * 3);
    for (i, h) in all.iter().enumerate() {
        let uv = [h.uv.x as f32, h.uv.y as f32];
        for j in 0..rings - 1 {
            for k in 0..3 {
                let at = |j: usize, k: usize| ((i * rings + j) * 3 + k % 3) as u32;
                faces.push(Face {
                    indices: vec![at(j, k), at(j, k + 1), at(j + 1, k + 1), at(j + 1, k)],
                    uvs: if skin { vec![uv; 4] } else { Vec::new() },
                    tag: Some("hair".into()),
                });
            }
        }
    }
    Mesh {
        positions: rows.concat(),
        faces,
        colors: Vec::new(),
        smooth_deg: None,
    }
}

/// How a thing stands that a hair shows, in the world: at its root, as long as it. `own`: where
/// the thing itself stands.
pub fn copy(r: &Rules, h: &Strand, i: usize, own: &DMat4, whole: bool) -> DMat4 {
    let s = &r.s;
    let (size, turn, at) = own.to_scale_rotation_translation();
    let big = s.f("size")
        * (1.0 - s.f("randsize").clamp(0.0, 1.0) * any(r.seed, i, 300))
        * r.part(8, &h.groups)
        * h.length();
    let way = (h.p[h.p.len() - 1] - h.p[0]).normalize_or(h.normal);
    let draw = s.n("draw");
    let (flag, mode) = (s.n("flag"), s.n("rotmode"));
    let q = match flag & (1 << 9) != 0 && mode != 0 && mode != 2 {
        true => r.turned(h, i, way),
        false => lying(way),
    };
    stood(h.p[0], q, big, (size, turn, at), draw, whole)
}

/// X ahead and Z to the world's X.
fn lying(way: DVec3) -> DQuat {
    let side = if way.x.abs() > 0.999 {
        DVec3::Y
    } else {
        DVec3::X
    };
    let z = (side - way * side.dot(way)).normalize_or(DVec3::Z);
    DQuat::from_mat3(&DMat3::from_cols(way, z.cross(way), z))
}

fn stood(
    at: DVec3,
    q: DQuat,
    big: f64,
    (size, turn, own): (DVec3, DQuat, DVec3),
    draw: i64,
    whole: bool,
) -> DMat4 {
    if whole {
        let m = DMat4::from_scale_rotation_translation(size, turn, own);
        return DMat4::from_scale_rotation_translation(DVec3::splat(big), q, at) * m;
    }
    let q = match draw & 128 != 0 {
        true => q * turn,
        false => {
            let m = DMat3::from_quat(q);
            DQuat::from_mat3(&DMat3::from_cols(-m.y_axis, m.x_axis, m.z_axis))
        }
    };
    let at = if draw & 2 != 0 { at + own } else { at };
    DMat4::from_scale_rotation_translation(size * big, q, at)
}

impl Rules<'_> {
    /// How a particle is turned by the settings for that.
    fn turned(&self, h: &Strand, i: usize, way: DVec3) -> DQuat {
        let s = &self.s;
        let o = self.base;
        let mode = s.n("rotmode");
        let axis = match mode {
            1 | 9 => h.normal,
            2 => way,
            3 => DVec3::X,
            4 => DVec3::Y,
            5 => DVec3::Z,
            6 => o * DVec3::X,
            7 => o * DVec3::Y,
            8 => o * DVec3::Z,
            _ => return DQuat::IDENTITY,
        };
        let mut q = DQuat::from_rotation_arc(DVec3::X, axis.normalize_or(DVec3::X));
        let wild = s.f("randrotfac") * self.part(10, &h.groups);
        if wild > 0.0 && mode != 2 {
            let about = ball(self.seed, i, 310).normalize_or(DVec3::Z);
            q = DQuat::from_axis_angle(about, wild * PI * any(self.seed, i, 313)) * q;
        }
        let phase = s.f("phasefac") + s.f("randphasefac") * any(self.seed, i, 314);
        DQuat::from_axis_angle(q * DVec3::X, phase * PI) * q
    }
}

/// One that flies: when it starts and ends, and where it is then.
pub struct Flight {
    pub root: Strand,
    pub from: f64,
    pub to: f64,
    v: DVec3,
    i: usize,
}

impl Rules<'_> {
    /// Those a system that throws things lets go, in the order they start.
    pub fn flights(&self, raw: &Ground, on: &Ground, world: &DMat4, most: usize) -> Vec<Flight> {
        let s = &self.s;
        let n = s.n("totpart").clamp(0, MOST_ASKED) as usize;
        let turn = world.to_scale_rotation_translation().1;
        let (from, to) = (s.f("sta"), s.f("end"));
        let mut roots = self.places(raw, on, n.min(most), 0);
        // Not one side after the other.
        let mut order: Vec<usize> = (0..roots.len()).collect();
        if s.n("flag") & 128 != 0 {
            order.sort_by(|a, b| any(self.seed, *a, 320).total_cmp(&any(self.seed, *b, 320)));
        }
        let count = roots.len().max(1) as f64;
        let one = |(k, i): (usize, usize)| {
            let root = std::mem::take(&mut roots[i]);
            let start = from + (to - from) * k as f64 / count;
            let life =
                s.f("lifetime") * (1.0 - s.f("randlife").clamp(0.0, 1.0) * any(self.seed, i, 321));
            Flight {
                v: self.speed(&root, i, &turn),
                from: start,
                to: start + life.max(0.1),
                root,
                i,
            }
        };
        order.into_iter().enumerate().map(one).collect()
    }

    /// Whether those it throws stay where they start.
    pub fn stays(&self) -> bool {
        self.s.n("phystype") == 0
    }

    /// How fast something is after a time, and how far it came. The air holds it back by the
    /// square of how fast and how big it is; damping takes its share with every frame.
    fn carried(&self, start: DVec3, t: f64, g: DVec3, big: f64) -> (DVec3, DVec3) {
        let s = &self.s;
        let mass = Some(s.f("mass")).filter(|m| *m > 0.0).unwrap_or(1.0);
        let drag = s.f("dragfac") * big * big / mass;
        let keeps = 1.0 - s.f("dampfac").clamp(0.0, 1.0);
        if drag <= 1e-9 && keeps == 1.0 {
            return (start + g * t, start * t + g * t * t / 2.0);
        }
        let (mut v, mut p, mut left) = (start, DVec3::ZERO, t.min(400.0));
        while left > 1e-9 {
            let d = left.min(0.04);
            let half = v + (g - v * v.length() * drag) * d / 2.0;
            p += half * d;
            v = (v + (g - half * half.length() * drag) * d) * keeps.powf(d / 0.04);
            left -= d;
        }
        // Too strong for steps like these: it hangs in the air.
        match v.is_finite() && p.is_finite() {
            true => (v, p),
            false => (DVec3::ZERO, DVec3::ZERO),
        }
    }

    /// How the thing it shows stands at a frame.
    pub fn flown(&self, f: &Flight, frame: f64, gravity: DVec3, own: &DMat4, whole: bool) -> DMat4 {
        let s = &self.s;
        let t = (frame - f.from).max(0.0)
            * 0.04
            * Some(s.f("timetweak")).filter(|t| *t > 0.0).unwrap_or(1.0);
        let weight = s
            .go("effector_weights")
            .map_or(1.0, |w| w.f("global_gravity"));
        let g = gravity * weight + DVec3::from_array(s.v("acc"));
        let h = &f.root;
        let big = s.f("size")
            * (1.0 - s.f("randsize").clamp(0.0, 1.0) * any(self.seed, f.i, 300))
            * self.part(8, &h.groups);
        let spins = s.n("flag");
        let (v, p) = match self.stays() {
            true => (f.v, DVec3::ZERO),
            false => self.carried(f.v, t, g, big),
        };
        let mut q = match self.stays() {
            true => DQuat::from_rotation_arc(DVec3::X, h.normal.normalize_or(DVec3::X)),
            false => DQuat::IDENTITY,
        };
        if spins & (1 << 9) != 0 {
            q = self.turned(h, f.i, f.v);
        }
        // Without this it stays turned as it started.
        if spins & (1 << 14) != 0 && !self.stays() {
            let how = s.n("avemode");
            if matches!(how, 1 | 3 | 4) {
                let (a, b) = (f.v.try_normalize(), v.try_normalize());
                if let (Some(a), Some(b)) = (a, b) {
                    q = DQuat::from_rotation_arc(a, b) * q;
                }
            }
            let about = match how {
                1 => v,
                2 => ball(self.seed, f.i, 330),
                3 => v.cross(DVec3::Z),
                4 => v.cross(DVec3::Z).cross(v),
                5 => DVec3::X,
                6 => DVec3::Y,
                7 => DVec3::Z,
                _ => DVec3::ZERO,
            };
            if let Some(about) = about.try_normalize() {
                q = DQuat::from_axis_angle(about, s.f("avefac") * t) * q;
            }
        }
        stood(
            h.p[0] + p,
            q,
            big,
            own.to_scale_rotation_translation(),
            s.n("draw"),
            whole,
        )
    }

    /// Which of several things each shows.
    pub fn pick(&self, i: usize, counts: &[usize]) -> usize {
        let n = counts.len().max(1);
        if self.s.n("draw") & 1024 != 0 {
            return ((any(self.seed, i, 340) * n as f64) as usize).min(n - 1);
        }
        let all: usize = counts.iter().sum();
        let mut k = i % all.max(1);
        for (j, c) in counts.iter().enumerate() {
            if k < *c {
                return j;
            }
            k -= c;
        }
        0
    }
}
