//! Leaves far away: a tree has thousands of them, each much smaller than a pixel. A part of them,
//! each made larger so that they cover as much as all did, looks the same from there and is drawn
//! many times faster (stochastic simplification, Cook and others 2007). Also what a view cannot see.

use crate::gpu::Vertex;
use engine3d_geometry::{Aabb, DrawMesh};
use glam::{DMat4, DVec3, Vec3};
use std::collections::HashMap;

/// Shares of the leaves that are kept, one per level.
pub const SHARES: [f64; 5] = [0.5, 0.25, 0.125, 0.0625, 0.03125];
/// The same for tracing light through a wood, where all trees are there at once.
pub const TRACED: [f64; 8] = [1.0, 0.5, 0.25, 0.125, 0.06, 0.03, 0.015, 0.008];
/// With fewer leaves than this they hide the limbs.
const BARE: f64 = 0.1;
/// Meshes with fewer loose parts stay as they are.
const FEWEST: usize = 200;
/// Wood is loose like leaves if it is shorter than this share of the whole.
const TWIG: f32 = 0.08;
/// A leaf longer than this share of the whole is none, but the dark inside of a spruce.
const HUGE: f32 = 0.25;
/// Twigs do not grow by more than this.
const LONGEST: f32 = 2.0;
/// The share of leaves of what stands outside the picture, for tracing light.
const UNSEEN: f64 = 0.06;
/// How large a leaf may become, in pixels.
const PIXELS: f64 = 1.0;

/// The loose parts of a leafy mesh, in the order in which they are kept.
pub struct Parts {
    /// Triangles of what is always drawn: trunk and limbs.
    whole: Vec<u32>,
    /// Those of the largest of them.
    trunk: Vec<u32>,
    /// Triangles of each leaf.
    leaves: Vec<Vec<u32>>,
    /// The same for twigs.
    twigs: Vec<Vec<u32>>,
    /// Side of a square as large as one part, in metres.
    pub size: f64,
}

/// Splits a mesh into its loose parts; `None` if it is not one with many small leaves.
pub fn parts(m: &DrawMesh, leaf: &[bool]) -> Option<Parts> {
    if m.indices.len() < 3 * FEWEST || !leaf.iter().any(|l| *l) {
        return None;
    }
    // Points at one place are one.
    let mut at: HashMap<[u32; 3], u32> = HashMap::with_capacity(m.positions.len());
    let mut up: Vec<u32> = Vec::with_capacity(m.positions.len());
    for (i, p) in m.positions.iter().enumerate() {
        up.push(*at.entry(p.map(f32::to_bits)).or_insert(i as u32));
    }
    fn top(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    for t in m.indices.chunks_exact(3) {
        let a = top(&mut up, t[0]);
        for k in &t[1..] {
            let b = top(&mut up, *k);
            up[b as usize] = a;
        }
    }
    let mut own: HashMap<u32, Vec<u32>> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        own.entry(top(&mut up, t[0])).or_default().extend(t);
    }
    let long = |of: &mut dyn Iterator<Item = &[f32; 3]>| {
        let (a, b) = of.fold((Vec3::MAX, Vec3::MIN), |(a, b), p| {
            (a.min(Vec3::from_array(*p)), b.max(Vec3::from_array(*p)))
        });
        (b - a).max_element()
    };
    let size = long(&mut m.positions.iter());
    let twig = TWIG * size;
    let (mut leaves, mut twigs, mut whole) = (Vec::new(), Vec::new(), Vec::new());
    // Shuffled in the same way every time.
    let mut order: Vec<(u32, Vec<u32>)> = own.into_iter().collect();
    order.sort_by_key(|(i, _)| (i.wrapping_mul(0x9e37_79b1).rotate_left(15) ^ i, *i));
    let (mut trunk, mut longest) = (Vec::new(), 0.0);
    for (i, part) in order {
        let far = long(&mut part.iter().map(|i| &m.positions[*i as usize]));
        let leaf = leaf[i as usize];
        if leaf && far < HUGE * size {
            leaves.push(part);
        } else if !leaf && far < twig {
            twigs.push(part);
        } else {
            whole.extend(&part);
            if far > longest {
                (trunk, longest) = (part, far);
            }
        }
    }
    if leaves.len() < FEWEST {
        return None;
    }
    let area = |t: &[u32]| {
        let p = |k: usize| Vec3::from_array(m.positions[t[k] as usize]);
        f64::from((p(1) - p(0)).cross(p(2) - p(0)).length()) / 2.0
    };
    let all: f64 = leaves
        .iter()
        .flat_map(|p| p.chunks_exact(3))
        .map(area)
        .sum();
    Some(Parts {
        size: (all / leaves.len() as f64).sqrt(),
        whole,
        trunk,
        leaves,
        twigs,
    })
}

impl Parts {
    /// Triangles when only a share of the leaves is left, for [`Parts::few`].
    pub fn count(&self, share: f64) -> usize {
        let kept = |p: &[Vec<u32>]| -> usize {
            let count = (p.len() as f64 * share).ceil() as usize;
            p[..count].iter().map(Vec::len).sum()
        };
        let wood = if share < BARE {
            &self.trunk
        } else {
            &self.whole
        };
        let twigs = if share < BARE { 0 } else { kept(&self.twigs) };
        (wood.len() + kept(&self.leaves) + twigs) / 3
    }

    /// The mesh with a share of its leaves, for light: with very few of them also without limbs.
    pub fn few(&self, m: &DrawMesh, share: f64) -> DrawMesh {
        let mut out = DrawMesh::default();
        let mut add = |part: &[u32], by: f32| {
            let first = out.positions.len();
            let mut now: HashMap<u32, u32> = HashMap::new();
            for i in part {
                let at = *now.entry(*i).or_insert_with(|| {
                    let k = *i as usize;
                    out.positions.push(m.positions[k]);
                    out.normals.push(m.normals[k]);
                    out.uvs.push(m.uvs[k]);
                    out.colors.extend(m.colors.get(k));
                    out.source_vertex.push(m.source_vertex[k]);
                    out.positions.len() as u32 - 1
                });
                out.indices.push(at);
            }
            out.triangle_face
                .resize(out.indices.len() / 3, m.triangle_face[0]);
            let own = &mut out.positions[first..];
            let sum: Vec3 = own.iter().map(|p| Vec3::from_array(*p)).sum();
            let mid = sum / own.len().max(1) as f32;
            for p in own {
                *p = (mid + (Vec3::from_array(*p) - mid) * by).to_array();
            }
        };
        let bare = share < BARE;
        add(if bare { &self.trunk } else { &self.whole }, 1.0);
        for (parts, most) in [(&self.leaves, f32::MAX), (&self.twigs, LONGEST)] {
            if bare && most == LONGEST {
                continue;
            }
            let count = (parts.len() as f64 * share).ceil() as usize;
            let by = (parts.len() as f64 / count.max(1) as f64).sqrt() as f32;
            for part in &parts[..count] {
                add(part, by.min(most));
            }
        }
        out
    }

    /// Points and triangles with only a share of the leaves, larger by as much as there are fewer.
    pub fn level(&self, all: &[Vertex], share: f64) -> (Vec<Vertex>, Vec<u32>) {
        let mut out = Vec::new();
        let mut indices = Vec::new();
        let mut now: HashMap<u32, u32> = HashMap::new();
        let mut take = |i: u32, out: &mut Vec<Vertex>| {
            *now.entry(i).or_insert_with(|| {
                out.push(all[i as usize]);
                out.len() as u32 - 1
            })
        };
        for i in &self.whole {
            indices.push(take(*i, &mut out));
        }
        for (parts, most) in [(&self.leaves, f32::MAX), (&self.twigs, LONGEST)] {
            let count = (parts.len() as f64 * share).ceil() as usize;
            let by = (parts.len() as f64 / count.max(1) as f64).sqrt() as f32;
            let by = by.min(most);
            for part in &parts[..count] {
                let first = out.len();
                for i in part {
                    indices.push(take(*i, &mut out));
                }
                let own = &mut out[first..];
                let sum: Vec3 = own.iter().map(|v| Vec3::from_array(v.position)).sum();
                let mid = sum / own.len().max(1) as f32;
                for v in own {
                    v.position = (mid + (Vec3::from_array(v.position) - mid) * by).to_array();
                }
            }
        }
        (out, indices)
    }
}

/// What a pass looks through, to leave out what is outside and to know how large things appear.
#[derive(Clone, Copy)]
pub struct Eye {
    /// World to clip space.
    pub clip: DMat4,
    /// Pixels from the bottom to the top of the picture.
    pub pixels: f64,
}

impl Eye {
    /// Whether nothing within these bounds can appear.
    pub fn misses(&self, b: &Aabb) -> bool {
        if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
            return false;
        }
        let q = [0, 1, 2, 3, 4, 5, 6, 7].map(|k| {
            let pick = |bit: usize, a: f64, b: f64| if k >> bit & 1 == 0 { a } else { b };
            let p = DVec3::new(
                pick(0, b.min.x, b.max.x),
                pick(1, b.min.y, b.max.y),
                pick(2, b.min.z, b.max.z),
            );
            self.clip * p.extend(1.0)
        });
        // A little more than the picture: the card rounds.
        let edge = |w: f64| w * 1.001 + 1e-6;
        q.iter().all(|q| q.w < -1e-9)
            || q.iter().all(|q| q.x > edge(q.w))
            || q.iter().all(|q| q.x < -edge(q.w))
            || q.iter().all(|q| q.y > edge(q.w))
            || q.iter().all(|q| q.y < -edge(q.w))
    }

    /// Which level of a leafy mesh does for something within these bounds: `size` is that of its
    /// leaves in the world. 0 is all of them.
    pub fn level(&self, b: &Aabb, size: f64) -> usize {
        let share = self.share(b, size);
        SHARES.iter().take_while(|s| **s >= share).count()
    }

    /// The same as an index of [`TRACED`]. What it does not see still throws shadows.
    pub fn traced(&self, b: &Aabb, size: f64) -> usize {
        let share = if self.misses(b) {
            UNSEEN
        } else {
            self.share(b, size)
        };
        let enough = TRACED.iter().take_while(|s| **s >= share).count();
        enough.saturating_sub(1)
    }

    /// The share of leaves of this size that has to be there.
    fn share(&self, b: &Aabb, size: f64) -> f64 {
        let (up, w) = (self.clip.row(1).truncate(), self.clip.row(3));
        let mid = b.center();
        let near = w.truncate().dot(mid) + w.w - w.truncate().length() * (b.max - mid).length();
        if near <= 0.0 || !near.is_finite() {
            return 1.0;
        }
        let leaf = size * up.length() * self.pixels / 2.0 / near;
        (leaf / PIXELS).powi(2).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eye() -> Eye {
        let p = DMat4::perspective_rh(1.0, 1.0, 0.1, 1000.0);
        let v = DMat4::look_at_rh(DVec3::new(0.0, 0.0, 10.0), DVec3::ZERO, DVec3::Y);
        Eye {
            clip: p * v,
            pixels: 400.0,
        }
    }

    fn cube(at: [f64; 3], r: f64) -> Aabb {
        Aabb {
            min: DVec3::from_array(at) - r,
            max: DVec3::from_array(at) + r,
        }
    }

    #[test]
    fn only_what_is_outside_is_left_out() {
        let e = eye();
        for at in [
            [0.0; 3],
            [5.0, 5.0, 0.0],
            [0.0, 0.0, 9.95],
            [0.0, 0.0, -900.0],
        ] {
            assert!(!e.misses(&cube(at, 0.5)), "{at:?}");
        }
        for at in [[9.0, 0.0, 0.0], [0.0, -9.0, 0.0], [0.0, 0.0, 12.0]] {
            assert!(e.misses(&cube(at, 0.5)), "{at:?}");
        }
        // Round about the camera: every corner is outside, yet it is seen.
        assert!(!e.misses(&cube([0.0, 0.0, 10.0], 50.0)));
        assert!(!e.misses(&Aabb::EMPTY));
    }

    #[test]
    fn fewer_leaves_the_farther_away() {
        let e = eye();
        let at = |z: f64| e.level(&cube([0.0, 0.0, z], 2.0), 0.1);
        assert_eq!(at(0.0), 0);
        let far: Vec<usize> = [-40.0, -90.0, -200.0, -400.0, -900.0].map(at).to_vec();
        assert!(far.windows(2).all(|w| w[0] <= w[1]), "{far:?}");
        assert!(far[0] <= 1 && far[4] == SHARES.len(), "{far:?}");
        assert_eq!(at(9.0), 0, "right before the camera");
    }

    #[test]
    fn they_cover_as_much_as_all_did() {
        let m = engine3d_geometry::DrawMesh {
            positions: (0..1000)
                .flat_map(|i| {
                    let (x, y) = ((i % 40) as f32, (i / 40) as f32);
                    [[x, y, 0.0], [x + 0.5, y, 0.0], [x, y + 0.5, 0.0]]
                })
                .collect(),
            indices: (0..3000).collect(),
            ..Default::default()
        };
        let p = parts(&m, &vec![true; 3000]).unwrap();
        assert_eq!(p.leaves.len(), 1000);
        assert!(parts(&m, &vec![false; 3000]).is_none());
        let all: Vec<Vertex> = m
            .positions
            .iter()
            .map(|p| Vertex {
                position: *p,
                ..bytemuck::Zeroable::zeroed()
            })
            .collect();
        let area = |v: &[Vertex], i: &[u32]| -> f32 {
            let p = |i: u32| Vec3::from_array(v[i as usize].position);
            i.chunks_exact(3)
                .map(|t| (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() / 2.0)
                .sum()
        };
        let whole = area(&all, &m.indices);
        for share in SHARES {
            let (v, i) = p.level(&all, share);
            assert_eq!(i.len(), 3 * (1000.0 * share).ceil() as usize);
            assert!((area(&v, &i) / whole - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn light_is_traced_through_a_few_large_leaves_and_the_trunk() {
        use engine3d_geometry::tree::{grow, usual_height, Kind, Tree};
        let kind = Kind::Spruce;
        let m = grow(&Tree {
            kind,
            height: usual_height(kind),
            seed: 1,
            leaves: 1.0,
            detail: 0.5,
            leaf_color: None,
            bark_color: None,
        });
        let green: Vec<bool> = (m.mesh.faces.iter())
            .map(|f| f.tag.as_deref() == Some("leaf"))
            .collect();
        let d = m.mesh.to_draw_mesh();
        let mut leaf = vec![false; d.positions.len()];
        for (t, f) in d.indices.chunks_exact(3).zip(&d.triangle_face) {
            t.iter()
                .for_each(|i| leaf[*i as usize] = green[*f as usize]);
        }
        let p = parts(&d, &leaf).unwrap();
        let high = |m: &DrawMesh| m.positions.iter().fold(0.0f32, |a, p| a.max(p[1]));
        let mut last = usize::MAX;
        for share in TRACED {
            let few = p.few(&d, share);
            let n = few.indices.len() / 3;
            assert_eq!(n, p.count(share));
            assert!(n < last && few.triangle_face.len() == n, "{share}: {n}");
            assert!((high(&few) / high(&d) - 1.0).abs() < 0.08, "{share}");
            last = n;
        }
        assert!(last < 1500, "{last}");
    }
}
