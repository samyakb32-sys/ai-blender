//! Teeth one by one, along the jaws of the data; what is there of teeth becomes the gums.

use crate::sheet::Sheet;
use crate::{Body, Weights};
use glam::DVec3;

/// Width, height of the crown, how thick it is at the neck and at its edge, and how pointed, in
/// millimetres; from the middle outwards.
const UPPER: [[f64; 5]; 7] = [
    [8.6, 9.6, 6.5, 2.0, 0.0],
    [6.7, 8.4, 5.8, 1.9, 0.1],
    [7.7, 9.6, 7.2, 2.6, 0.55],
    [7.0, 8.0, 8.4, 6.0, 0.3],
    [6.8, 7.6, 8.4, 6.2, 0.25],
    [10.0, 7.0, 9.6, 8.0, 0.1],
    [9.4, 6.8, 9.4, 8.0, 0.1],
];
const LOWER: [[f64; 5]; 7] = [
    [5.4, 8.6, 5.6, 1.8, 0.0],
    [6.0, 8.8, 5.8, 1.8, 0.0],
    [6.9, 9.8, 6.8, 2.4, 0.5],
    [7.1, 8.0, 7.4, 5.4, 0.3],
    [7.2, 7.6, 7.6, 5.8, 0.25],
    [11.2, 7.0, 9.2, 8.0, 0.1],
    [10.6, 6.8, 9.0, 8.0, 0.1],
];

/// Two points of the data, with their shares.
type Between = [(u32, f64); 2];

/// The front of the jaw at one angle, at its biting edge and at its root: the points of the data
/// it lies between, with their shares.
struct Cut {
    edge: Between,
    root: Between,
}

/// Where a half plane from the middle outwards meets the sheet.
fn cut(s: &Sheet, mid: DVec3, angle: f64, upper: bool) -> Option<Cut> {
    let out = DVec3::new(angle.sin(), 0.0, angle.cos());
    let side = DVec3::new(out.z, 0.0, -out.x);
    let mut met: Vec<(Between, f64, f64)> = Vec::new();
    for f in &s.faces {
        for k in 0..f.len() {
            let (a, b) = (f[k], f[(k + 1) % f.len()]);
            let (p, q) = (s.points[a as usize] - mid, s.points[b as usize] - mid);
            let (x, y) = (p.dot(side), q.dot(side));
            if a < b && (x <= 0.0) != (y <= 0.0) {
                let t = x / (x - y);
                let at = p.lerp(q, t);
                if at.dot(out) > 0.0 {
                    met.push(([(a, 1.0 - t), (b, t)], at.dot(out), at.y));
                }
            }
        }
    }
    let far = met.iter().map(|m| m.1).fold(0.0, f64::max);
    let front = || met.iter().filter(|m| m.1 > far * 0.93);
    let low = front().min_by(|a, b| a.2.total_cmp(&b.2))?.0;
    let high = front().max_by(|a, b| a.2.total_cmp(&b.2))?.0;
    let (edge, root) = if upper { (low, high) } else { (high, low) };
    Some(Cut { edge, root })
}

/// The points of the jaw a tooth hangs on, for the way it moves with the face.
pub type Hold = Vec<(u32, f64)>;

/// The teeth of one jaw, and what each of their points holds on to; `s` becomes the gums.
pub fn row(body: &Body, s: &mut Sheet, upper: bool) -> (Sheet, Vec<Hold>) {
    let mm = body.size / 1000.0;
    let (mut lo, mut hi) = (DVec3::MAX, DVec3::MIN);
    for p in &s.points {
        (lo, hi) = (lo.min(*p), hi.max(*p));
    }
    let mid = DVec3::new((lo.x + hi.x) / 2.0, 0.0, lo.z - 1.0 * mm);
    let at = |of: &Between| -> DVec3 { of.iter().map(|(i, w)| s.points[*i as usize] * *w).sum() };
    let mut teeth = Sheet::default();
    let mut holds: Vec<Hold> = Vec::new();
    for side in [1.0, -1.0] {
        let angles = (0..=88).map(|a| f64::from(a).to_radians() * side);
        let line: Vec<(Cut, f64)> = angles
            .filter_map(|a| Some((cut(s, mid, a, upper)?, a)))
            .collect();
        let mut far = vec![0.0; line.len()];
        for k in 1..line.len() {
            far[k] = far[k - 1] + at(&line[k].0.edge).distance(at(&line[k - 1].0.edge));
        }
        let Some(long) = far.last().copied().filter(|l| *l > 0.0) else {
            continue;
        };
        let kinds = if upper { &UPPER } else { &LOWER };
        let all: f64 = kinds.iter().map(|k| k[0]).sum();
        let fit = long / all;
        let mut from = 0.0;
        for (n, [wide, high, deep, thin, point]) in kinds.iter().enumerate() {
            let goal = (from + wide / 2.0) * fit;
            from += wide;
            let k = far.partition_point(|f| *f < goal).min(line.len() - 1);
            let (c, _) = &line[k];
            let near = |j: usize| at(&line[j.min(line.len() - 1)].0.edge);
            let along = near(k + 3) - near(k.saturating_sub(3));
            let along = DVec3::new(along.x, 0.0, along.z).normalize_or(DVec3::X);
            let out = DVec3::new(-along.z, 0.0, along.x) * side;
            // The line is known at whole degrees; from there on along the jaw.
            let on = along * (goal - far[k]);
            let (edge, root) = (at(&c.edge) + on, at(&c.root) + on);
            let up = (root - edge).y.signum();
            let height = (root - edge).y.abs();
            // A hair narrower than its place, so that a line shows between two.
            let half = wide * fit / 2.0 - 0.13 * mm;
            // Side teeth of the upper jaw that stand next to the middle ones are a little shorter.
            let short = if upper && n == 1 { 0.8 } else { 0.0 };
            // From the biting edge up: height, width, thickness.
            let rings = [
                (0.0, 0.84, thin * 0.62),
                (0.45, 0.95, thin * 1.0),
                (high * 0.3, 1.0, thin + (deep - thin) * 0.42),
                (high * 0.7, 0.93, thin + (deep - thin) * 0.85),
                (high * 1.15, 0.80, deep * 0.98),
            ];
            const ROUND: usize = 12;
            let first = teeth.points.len() as u32;
            let mut put = |p: DVec3, share: f64| {
                let mut hold: Hold = Vec::new();
                hold.extend(c.edge.iter().map(|(i, w)| (*i, w * (1.0 - share))));
                hold.extend(c.root.iter().map(|(i, w)| (*i, w * share)));
                let of: Vec<(&Weights, f64)> = hold
                    .iter()
                    .map(|(i, w)| (&s.weights[*i as usize], *w))
                    .collect();
                teeth.weights.push(crate::sheet::mix(&of));
                teeth.points.push(p);
                holds.push(hold);
            };
            for (r, (h, w, d)) in rings.iter().enumerate() {
                let d = d * mm;
                // The front of the crown bulges a little and leans in at the neck.
                let bulge = [-0.5, -0.1, 0.35, 0.2, -0.9][r] * mm;
                for j in 0..ROUND {
                    let a = std::f64::consts::TAU * j as f64 / ROUND as f64;
                    let square = |v: f64| v.signum() * v.abs().powf(0.62);
                    let (x, z) = (square(a.cos()) * half * w, square(a.sin()));
                    let tip = if r < 2 {
                        point * x.abs() * (1.0 - r as f64 * 0.35)
                    } else {
                        0.0
                    };
                    let y = (h + short) * mm + tip;
                    let share = (y / height).clamp(0.0, 1.0);
                    let base = edge.lerp(root, share);
                    let front = bulge - d * (1.0 - z) / 2.0;
                    let level = edge.y + up * y;
                    put(
                        DVec3::new(base.x, level, base.z) + along * x + out * front,
                        share,
                    );
                }
            }
            let middle = |r: usize| -> DVec3 {
                let from = first as usize + r * ROUND;
                teeth.points[from..from + ROUND].iter().sum::<DVec3>() / ROUND as f64
            };
            let cap = teeth.points.len() as u32;
            let mut tip = middle(0);
            tip.y -= up * (0.12 - point * 0.9).max(-0.6) * mm;
            let hold = holds[first as usize].clone();
            let weights = teeth.weights[first as usize].clone();
            teeth.points.push(tip);
            teeth.weights.push(weights);
            holds.push(hold);
            // Seen from outside, counter-clockwise.
            let flip = (along.cross(out).y * up) > 0.0;
            let mut face = |mut f: Vec<u32>| {
                if flip {
                    f.reverse();
                }
                teeth.uvs.push(vec![[0.0; 2]; f.len()]);
                // Teeth at the back are in the shade of the cheeks, and yellower.
                let back = n as f64 / 6.0;
                let c = crate::blend([0.68, 0.63, 0.54], [0.50, 0.44, 0.34], back);
                teeth.paint.push(crate::paint(c));
                teeth.faces.push(f);
            };
            let n = ROUND as u32;
            for r in 0..rings.len() as u32 - 1 {
                for j in 0..n {
                    let (a, b) = (first + r * n + j, first + r * n + (j + 1) % n);
                    face(vec![a, b, b + n, a + n]);
                }
            }
            for j in 0..n {
                face(vec![first + (j + 1) % n, first + j, cap]);
            }
        }
    }
    // The gums begin where the crowns end, and lie just before their necks.
    let (top, low) = if upper { (hi.y, lo.y) } else { (lo.y, hi.y) };
    let gums = 7.2 * mm;
    for p in &mut s.points {
        let from_root = (top - p.y).abs();
        let share = (from_root / (top - low).abs()).clamp(0.0, 1.0);
        p.y = top + (p.y - top).signum() * from_root.min(gums + 0.1 * from_root);
        let flat = DVec3::new(p.x - mid.x, 0.0, p.z - mid.z).normalize_or_zero();
        *p += flat * (0.5 - 1.6 * share) * mm;
    }
    s.paint.fill([0.40, 0.125, 0.115]);
    (teeth, holds)
}
