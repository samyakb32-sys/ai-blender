//! Screw threads: real helical ridges with the 60 degree profile of metric screws.

use super::csg::{self, BoolOp, CsgError};
use super::sweep::lathe;
use super::{Face, Mesh};
use glam::DVec3;
use std::f64::consts::TAU;

/// A metric screw: sizes in metres, usual ones (coarse pitch, medium clearance holes, hexagon
/// heads and nuts of ISO 4032, socket heads of ISO 4762).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screw {
    pub size: f64,
    pub pitch: f64,
    /// Diameter of a hole the screw slips through.
    pub clear: f64,
    /// Diameter to drill before cutting a thread.
    pub tap: f64,
    /// Diameter and depth of the sink for a socket head.
    pub bore: [f64; 2],
    /// Diameter of a countersunk head, 90 degrees.
    pub sink: f64,
    /// Across the flats of head and nut, and the thickness of each.
    pub hex: [f64; 3],
    /// Diameter of the hole for a brass insert pressed in hot, where usual.
    pub insert: Option<f64>,
}

/// Size, pitch, clearance, tap drill, socket head sink, countersink, flats, head, nut, insert.
const SCREWS: [[f64; 11]; 12] = [
    [2.0, 0.4, 2.4, 1.6, 4.4, 2.0, 4.4, 4.0, 1.4, 1.6, 3.2],
    [2.5, 0.45, 2.9, 2.05, 5.5, 2.5, 5.5, 5.0, 1.7, 2.0, 4.0],
    [3.0, 0.5, 3.4, 2.5, 6.5, 3.0, 6.7, 5.5, 2.0, 2.4, 4.0],
    [4.0, 0.7, 4.5, 3.3, 8.0, 4.0, 9.0, 7.0, 2.8, 3.2, 5.6],
    [5.0, 0.8, 5.5, 4.2, 10.0, 5.0, 11.2, 8.0, 3.5, 4.7, 6.4],
    [6.0, 1.0, 6.6, 5.0, 11.0, 6.0, 13.4, 10.0, 4.0, 5.2, 8.0],
    [8.0, 1.25, 9.0, 6.8, 15.0, 8.0, 17.9, 13.0, 5.3, 6.8, 0.0],
    [10.0, 1.5, 11.0, 8.5, 18.0, 10.0, 22.4, 16.0, 6.4, 8.4, 0.0],
    [
        12.0, 1.75, 13.5, 10.2, 20.0, 12.0, 26.9, 18.0, 7.5, 10.8, 0.0,
    ],
    [
        16.0, 2.0, 17.5, 14.0, 26.0, 16.0, 33.6, 24.0, 10.0, 14.8, 0.0,
    ],
    [
        20.0, 2.5, 22.0, 17.5, 33.0, 20.0, 40.3, 30.0, 12.5, 18.0, 0.0,
    ],
    [
        24.0, 3.0, 26.0, 21.0, 40.0, 24.0, 50.0, 36.0, 15.0, 21.5, 0.0,
    ],
];

impl Screw {
    /// `M6`, `m2.5`.
    pub fn named(name: &str) -> Option<Screw> {
        let size: f64 = name.trim().strip_prefix(['M', 'm'])?.parse().ok()?;
        let s = SCREWS.iter().find(|s| s[0] == size)?.map(|v| v / 1000.0);
        Some(Screw {
            size: s[0],
            pitch: s[1],
            clear: s[2],
            tap: s[3],
            bore: [s[4], s[5]],
            sink: s[6],
            hex: [s[7], s[8], s[9]],
            insert: (s[10] > 0.0).then_some(s[10]),
        })
    }

    pub fn names() -> String {
        let all: Vec<String> = SCREWS.iter().map(|s| format!("M{}", s[0])).collect();
        all.join(", ")
    }
}

/// Corners round the axis for each turn.
const AROUND: usize = 48;

/// The ridge alone, along +Y, with ends beyond 0 and `length`.
fn ridge([high, low]: [f64; 2], pitch: f64, length: f64) -> Mesh {
    // In one pitch: an eighth of crest, a quarter of root, flanks between.
    let steps = [(0.0, high), (0.125, high), (0.4375, low), (0.6875, low)];
    let m = steps.len();
    let rows = m * ((length / pitch).ceil() as usize + 3);
    let mut mesh = Mesh::default();
    let mut ids = vec![[u32::MAX; AROUND]; rows + m + 1];
    for (k, row) in ids.iter_mut().enumerate() {
        for (i, id) in row.iter_mut().enumerate() {
            if k > rows && i > 0 {
                break;
            }
            let turn = i as f64 / AROUND as f64;
            let (up, r) = steps[k % m];
            let y = pitch * ((k / m) as f64 + up + turn - 1.5);
            let (s, c) = (turn * TAU).sin_cos();
            *id = mesh.positions.len() as u32;
            mesh.positions.push([r * s, y, r * c]);
        }
    }
    let at = |i: usize, k: usize| {
        if i == AROUND {
            ids[k + m][0]
        } else {
            ids[k][i]
        }
    };
    let mut face = |a: u32, b: u32, c: u32| {
        mesh.faces.push(Face {
            indices: vec![a, b, c],
            uvs: Vec::new(),
            tag: Some("thread".into()),
        });
    };
    for k in 0..rows {
        for i in 0..AROUND {
            let (a, b, c, d) = (at(i, k), at(i + 1, k), at(i + 1, k + 1), at(i, k + 1));
            face(a, b, c);
            face(a, c, d);
        }
    }
    // Each end goes round once and straight back along the axis; a point on the axis beyond
    // it sees all of that.
    let ends = [(0, -3.0 * pitch), (rows, length + 5.0 * pitch)];
    let first = (rows * AROUND + AROUND + m) as u32;
    for (e, (k, _)) in ends.iter().enumerate() {
        let mut ring: Vec<u32> = (0..AROUND).map(|i| at(i, *k)).collect();
        ring.extend((1..=m).rev().map(|j| ids[k + j][0]));
        for (j, a) in ring.iter().enumerate() {
            let b = ring[(j + 1) % ring.len()];
            let mid = first + e as u32;
            if e == 0 {
                face(mid, b, *a);
            } else {
                face(mid, *a, b);
            }
        }
    }
    for (_, y) in ends {
        mesh.positions.push([0.0, y, 0.0]);
    }
    mesh
}

/// A threaded rod from 0 to `length` along +Y; right-handed. `play` makes it that much thinner
/// (thicker below 0) all round. With `cutter` it is what a threaded hole is cut with: reaching a
/// little beyond both ends, and wider at its start so that a screw finds in.
pub fn rod(size: f64, pitch: f64, length: f64, play: f64, cutter: bool) -> Result<Mesh, CsgError> {
    let kernel = csg::default_kernel().ok_or(CsgError::NoKernel)?;
    let high = size / 2.0 - play;
    // Roots of screws are cut deeper than crests of nuts reach.
    let low = high - pitch * if cutter { 0.5413 } else { 0.6134 };
    let raw = ridge([high, low], pitch, length);
    let over = if cutter { 1e-6 } else { 0.0 };
    let (a, b) = (-over, length + over);
    let wide = high * 1.01;
    let lead = (high - low).min(length * 0.4);
    let trim = if cutter {
        vec![[0.0, a], [wide, a], [wide, b], [0.0, b]]
    } else {
        let end = low + (high - low - lead).max(0.0);
        let side = end + lead;
        vec![
            [0.0, a],
            [end, a],
            [side, a + lead],
            [side, b - lead],
            [end, b],
            [0.0, b],
        ]
    };
    let solid = |profile: &[[f64; 2]]| {
        lathe(profile, None, false, 1, AROUND as u32)
            .map_err(|_| CsgError::Kernel("the thread is too small".into()))
    };
    let of = |mesh| csg::Operand {
        mesh,
        tag: Some("thread"),
    };
    let trim = solid(&trim)?;
    let out = csg::boolean(kernel, BoolOp::Intersection, of(&raw), &[of(&trim)])?;
    if !cutter {
        return Ok(out);
    }
    let mouth = solid(&[
        [0.0, a],
        [wide, a],
        [low * 0.99, a + wide - low * 0.99],
        [0.0, a + wide],
    ])?;
    csg::boolean(kernel, BoolOp::Union, of(&out), &[of(&mouth)])
}

/// A six-sided block from 0 to `length` along +Y, `flats` wide.
pub fn hexagon(flats: f64, length: f64) -> Mesh {
    let r = flats / 3f64.sqrt();
    Mesh::cylinder_rings(r, length, 6, 1)
        .transformed(&glam::DMat4::from_translation(DVec3::Y * (length / 2.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rods_are_closed_and_as_thick_as_real_ones() {
        for (name, play, cutter) in [("M3", 0.0, false), ("M8", 1e-4, true), ("M8", 0.0, false)] {
            let s = Screw::named(name).unwrap();
            let rod = rod(s.size, s.pitch, 0.02, play, cutter).unwrap();
            assert!(rod.topology().closed_manifold, "{name}");
            let b = rod.local_bounds();
            assert!((b.max.y - 0.02).abs() < 2e-6 && b.min.y.abs() < 2e-6);
            let thick = b.max.x - b.min.x;
            assert!((thick - s.size).abs() < 4e-4, "{name} {thick}");
            // For CAD files the ridges stay as they are: none is a piece of a cylinder.
            let solid = crate::brep::of(&rod, |_| 0).unwrap();
            let flat = |s: &crate::brep::Surface| matches!(s, crate::brep::Surface::Plane { .. });
            assert!(solid.faces.iter().all(|f| flat(&f.surface)));
            // Between the cylinders of its roots and its crests.
            let v = rod.volume() / (std::f64::consts::PI * 0.02);
            let (r, low) = (s.size / 2.0, s.size / 2.0 - s.pitch * 0.6134);
            assert!(v < r * r && v > low * low, "{name} {v}");
        }
    }

    #[test]
    fn a_turn_to_the_right_screws_it_in() {
        // On a right-handed thread the crest climbs when going round the axis by the right hand.
        let m = ridge([1.0, 0.8], 0.5, 2.0);
        let crest: Vec<_> = m.positions.iter().take(AROUND).collect();
        let (a, b) = (DVec3::from(*crest[0]), DVec3::from(*crest[1]));
        let round = a.cross(b - a).y;
        assert!(round > 0.0 && b.y > a.y);
    }

    #[test]
    fn names() {
        assert_eq!(Screw::named("m2.5").unwrap().pitch, 0.45e-3);
        assert!(Screw::named("M7").is_none() && Screw::named("6").is_none());
    }
}
