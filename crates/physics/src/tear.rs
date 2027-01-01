//! Cloth that tears: keeps track of its points while it comes apart.
//!
//! A tear parts points and leaves the triangles as they are. So a torn sheet can be told as one
//! mesh that is torn from the start: where it still holds, its parted points lie on each other.

use super::{w, Cloth};
use glam::DVec3;
use rapier3d_f64::prelude as r;
use std::collections::HashMap;
use std::sync::Mutex;

/// How a cloth came apart.
#[derive(Debug, Clone, PartialEq)]
pub struct Torn {
    /// The triangles in the order and with the corners of the cloth's, of points as they are at
    /// the end.
    pub triangles: Vec<[u32; 3]>,
    /// The cloth's own point each point was; the first are themselves.
    pub from: Vec<u32>,
    /// The first frame at which something had torn.
    pub first: usize,
    /// Pieces at the end.
    pub pieces: usize,
}

/// What tore in a step.
#[derive(Default)]
pub struct Tears(Mutex<Vec<r::SoftBodyTearEvent>>);

impl Tears {
    fn take(&self) -> Vec<r::SoftBodyTearEvent> {
        self.0
            .lock()
            .map(|mut l| std::mem::take(&mut *l))
            .unwrap_or_default()
    }
}

impl r::EventHandler for Tears {
    fn handle_collision_event(
        &self,
        _: &r::RigidBodySet,
        _: &r::ColliderSet,
        _: r::CollisionEvent,
        _: Option<&r::ContactPair>,
    ) {
    }

    fn handle_contact_force_event(
        &self,
        _: f64,
        _: &r::RigidBodySet,
        _: &r::ColliderSet,
        _: &r::ContactPair,
        _: f64,
    ) {
    }

    fn handle_soft_body_tear_event(&self, _: &r::SoftBodySet, e: &r::SoftBodyTearEvent) {
        if let Ok(mut list) = self.0.lock() {
            list.push(e.clone());
        }
    }
}

/// A piece of a cloth: which of the cloth's points its own are.
pub struct Piece {
    pub handle: r::SoftBodyHandle,
    pub points: Vec<u32>,
}

/// A cloth in the world, whole or in pieces.
pub struct Sheet {
    pub pieces: Vec<Piece>,
    /// The point each came from, and for the cloth's own, themselves.
    parent: Vec<u32>,
    from: Vec<u32>,
    first: Option<usize>,
}

impl Sheet {
    pub fn new(handle: Option<r::SoftBodyHandle>, n: usize) -> Sheet {
        let all: Vec<u32> = (0..n as u32).collect();
        let pieces = handle.map(|handle| Piece {
            handle,
            points: all.clone(),
        });
        Sheet {
            pieces: pieces.into_iter().collect(),
            parent: all.clone(),
            from: all,
            first: None,
        }
    }

    /// The cloth's own point that a point is, or came from.
    pub fn own(&self, point: u32) -> u32 {
        self.from[point as usize]
    }

    /// Where all points are.
    pub fn places(&self, set: &r::SoftBodySet) -> Vec<DVec3> {
        let mut out = vec![DVec3::ZERO; self.parent.len()];
        for p in &self.pieces {
            let Some(s) = set.get(p.handle) else { continue };
            for (i, at) in p.points.iter().zip(s.particle_positions()) {
                out[*i as usize] = w(at);
            }
        }
        out
    }

    fn apply(&mut self, e: &r::SoftBodyTearEvent, frame: usize) {
        let Some(k) = self.pieces.iter().position(|p| p.handle == e.soft_body) else {
            return;
        };
        let mut points = std::mem::take(&mut self.pieces[k].points);
        for (copy, source) in &e.split_particles {
            let new = self.parent.len() as u32;
            let old = points[*source as usize];
            self.parent.push(old);
            self.from.push(self.from[old as usize]);
            if points.len() <= *copy as usize {
                points.resize(*copy as usize + 1, old);
            }
            points[*copy as usize] = new;
            self.first.get_or_insert(frame + 1);
        }
        if e.pieces.is_empty() {
            self.pieces[k].points = points;
            return;
        }
        self.pieces.remove(k);
        for p in &e.pieces {
            self.pieces.push(Piece {
                handle: p.soft_body,
                points: p.particles.iter().map(|i| points[*i as usize]).collect(),
            });
        }
    }

    /// The whole of it at the end, and its `frames` filled up: a point that came later was where
    /// the one was that it came from.
    pub fn finish(
        &self,
        cloth: &Cloth,
        set: &r::SoftBodySet,
        frames: &mut [Vec<DVec3>],
    ) -> Option<Torn> {
        let first = self.first?;
        for f in frames {
            for i in f.len()..self.parent.len() {
                f.push(f[self.parent[i] as usize]);
            }
        }
        let key = |t: [u32; 3]| {
            let mut k = t;
            k.sort_unstable();
            k
        };
        let mut left: HashMap<[u32; 3], Vec<[u32; 3]>> = HashMap::new();
        for p in &self.pieces {
            for t in set.get(p.handle)?.boundary() {
                let t = t.map(|i| p.points[i as usize]);
                left.entry(key(t.map(|i| self.own(i)))).or_default().push(t);
            }
        }
        let mut triangles = Vec::with_capacity(cloth.triangles.len());
        for t in &cloth.triangles {
            let now = left.get_mut(&key(*t))?.pop()?;
            let corner = |own: u32| now.into_iter().find(|i| self.own(*i) == own);
            triangles.push([corner(t[0])?, corner(t[1])?, corner(t[2])?]);
        }
        Some(Torn {
            triangles,
            from: self.from.clone(),
            first,
            pieces: self.pieces.len(),
        })
    }
}

/// Takes what tore in the last step over into the sheets.
pub fn follow(tears: &Tears, sheets: &mut [Sheet], frame: usize) {
    for e in tears.take() {
        for s in sheets.iter_mut() {
            s.apply(&e, frame);
        }
    }
}

/// How strong each edge is beside the others: threads are not all the same, so a tear is ragged.
pub fn uneven(edges: usize) -> impl Iterator<Item = (u32, f64)> {
    (0..edges as u32).map(|i| {
        // A well mixed number from the count.
        let mut h = i.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
        h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
        h ^= h >> 13;
        (i, 0.75 + 0.5 * f64::from(h) / f64::from(u32::MAX))
    })
}
