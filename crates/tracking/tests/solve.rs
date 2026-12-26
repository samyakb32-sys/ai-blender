//! Known cameras look at known points: are they found again from the pictures alone?

use engine3d_tracking::{centred, fov_of, long_of, shown, solve, Pose, Solved, Trail};
use glam::{dvec2, DMat3, DQuat, DVec2, DVec3};

const W: f64 = 960.0;
const H: f64 = 540.0;

struct Luck(u64);

impl Luck {
    /// 0 to 1.
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as f64 / (1u64 << 31) as f64
    }
    fn within(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
    /// About 0, usually within 1.
    fn bell(&mut self) -> f64 {
        (0..12).map(|_| self.next()).sum::<f64>() - 6.0
    }
}

fn look(eye: DVec3, target: DVec3, roll: f64) -> Pose {
    let z = (eye - target).normalize();
    let x = DVec3::Y.cross(z).normalize();
    let m = DMat3::from_cols(x, z.cross(x), z);
    Pose {
        turn: (DQuat::from_rotation_z(roll) * DQuat::from_mat3(&m).inverse()).normalize(),
        eye,
    }
}

/// What a film of the points shows, with errors of `noise` pixels and some points that wander.
fn film(poses: &[Pose], points: &[DVec3], fov: f64, noise: f64, wrong: f64) -> Vec<Trail> {
    let mut luck = Luck(7);
    let long = long_of(fov);
    let mut out = Vec::new();
    for x in points {
        let bad = luck.next() < wrong;
        let drift = dvec2(luck.within(-1.5, 1.5), luck.within(-1.5, 1.5));
        let mut now: Option<Trail> = None;
        for (f, pose) in poses.iter().enumerate() {
            let at = shown(pose.local(*x), long)
                .map(|p| dvec2(p.x * H / 2.0 + W / 2.0, H / 2.0 - p.y * H / 2.0))
                .filter(|p| p.x > 5.0 && p.y > 5.0 && p.x < W - 5.0 && p.y < H - 5.0);
            // Now and then one is lost.
            let Some(p) = at.filter(|_| luck.next() > 0.01) else {
                out.extend(now.take());
                continue;
            };
            let p = p + dvec2(luck.bell(), luck.bell()) * noise;
            let t = now.get_or_insert(Trail {
                first: f,
                at: Vec::new(),
            });
            let far = t.at.len() as f64;
            t.at.push(if bad { p + drift * far } else { p });
        }
        out.extend(now);
    }
    out.retain(|t| t.at.len() > 2);
    out
}

/// The usual and the largest error of the eyes, as a share of the way they went, and of the turns
/// in degrees, after the found ones are put over the true ones.
fn compare(s: &Solved, poses: &[Pose]) -> (f64, f64, f64) {
    let back = poses[0].turn.inverse() * s.poses[0].turn;
    let mut turns: Vec<f64> = s
        .poses
        .iter()
        .zip(poses)
        .map(|(a, b)| (a.turn * back.inverse()).angle_between(b.turn).to_degrees())
        .collect();
    turns.sort_by(f64::total_cmp);
    let mid = |p: &[Pose]| p.iter().map(|p| p.eye).sum::<DVec3>() / p.len() as f64;
    let (ma, mb) = (mid(&s.poses), mid(poses));
    let (mut over, mut under) = (0.0, 0.0);
    for (a, b) in s.poses.iter().zip(poses) {
        let a = back * (a.eye - ma);
        over += a.dot(b.eye - mb);
        under += a.length_squared();
    }
    let by = over / under.max(1e-300);
    let far = poses
        .iter()
        .map(|p| p.eye.distance(poses[0].eye))
        .fold(0.0, f64::max);
    let mut eyes: Vec<f64> = s
        .poses
        .iter()
        .zip(poses)
        .map(|(a, b)| (back * (a.eye - ma) * by).distance(b.eye - mb) / far.max(1e-9))
        .collect();
    eyes.sort_by(f64::total_cmp);
    (
        eyes[eyes.len() / 2],
        eyes[eyes.len() - 1],
        turns[turns.len() - 1],
    )
}

fn room(n: usize) -> Vec<DVec3> {
    let mut l = Luck(3);
    (0..n)
        .map(|i| match i % 4 {
            0 | 1 => DVec3::new(l.within(-6.0, 6.0), 0.0, l.within(-8.0, 5.0)),
            2 => DVec3::new(l.within(-6.0, 6.0), l.within(0.0, 3.0), -8.0),
            _ => DVec3::new(l.within(-2.0, 2.0), l.within(0.0, 1.5), l.within(-4.0, 0.0)),
        })
        .collect()
}

/// A hand that shakes a little.
fn shaky(f: f64, seed: f64) -> DVec3 {
    let w = |a: f64, b: f64| (f * a + seed + b).sin();
    DVec3::new(w(0.31, 0.0), w(0.23, 1.0), w(0.17, 2.0))
}

#[test]
fn a_walk_through_a_room_is_found_with_its_lens() {
    let mut all = Vec::new();
    for (name, fov, count, eye) in [
        (
            "past",
            48.0,
            90,
            (|u: f64| DVec3::new(-2.0 + 4.0 * u, 1.5, 4.0)) as fn(f64) -> DVec3,
        ),
        ("into", 35.0, 90, |u| {
            DVec3::new(0.3 * u, 1.6, 6.0 - 4.0 * u)
        }),
        ("round", 55.0, 150, |u| {
            let a = (u - 0.5) * 2.0;
            DVec3::new(5.0 * a.sin(), 1.8, 5.0 * a.cos() - 1.0)
        }),
    ] {
        let poses: Vec<Pose> = (0..count)
            .map(|f| {
                let u = f as f64 / (count - 1) as f64;
                let e = eye(u) + shaky(f as f64, 0.0) * 0.02;
                let to = DVec3::new(0.0, 0.8, -2.0) + shaky(f as f64, 3.0) * 0.05;
                look(e, to, 0.02 * (f as f64 * 0.2).sin())
            })
            .collect();
        let trails = film(&poses, &room(500), fov, 0.25, 0.08);
        let t = std::time::Instant::now();
        let s = solve(&trails, count, W, H, None).unwrap();
        let (usual, most, turn) = compare(&s, &poses);
        println!(
            "{name}: fov {:.2} for {fov}, miss {:.3} px, eyes {usual:.4} {most:.4}, turn {turn:.3} deg, {} points, {:?}",
            fov_of(s.long), s.miss, s.points.len(), t.elapsed()
        );
        all.push((
            (fov_of(s.long) / fov - 1.0).abs() < 0.03,
            most < 0.02,
            turn < 0.5,
            !s.turning,
        ));
    }
    assert!(
        all.iter().all(|a| *a == (true, true, true, true)),
        "{all:?}"
    );
}

#[test]
fn a_flat_floor_alone_is_enough() {
    let mut l = Luck(5);
    let points: Vec<DVec3> = (0..400)
        .map(|_| DVec3::new(l.within(-3.0, 3.0), 0.0, l.within(-3.0, 3.0)))
        .collect();
    let poses: Vec<Pose> = (0..80)
        .map(|f| {
            let u = f as f64 / 79.0;
            let eye = DVec3::new(-1.5 + 3.0 * u, 1.5 + 0.4 * u, 3.5 - 0.8 * u);
            look(eye + shaky(f as f64, 1.0) * 0.02, DVec3::ZERO, 0.0)
        })
        .collect();
    let trails = film(&poses, &points, 45.0, 0.2, 0.05);
    let s = solve(&trails, 80, W, H, Some(long_of(45.0))).unwrap();
    let (usual, most, turn) = compare(&s, &poses);
    println!(
        "flat: miss {:.3}, eyes {usual:.4} {most:.4}, turn {turn:.3}",
        s.miss
    );
    assert!(most < 0.03 && turn < 0.6 && !s.turning);
}

#[test]
fn a_camera_that_only_turns_is_known_as_one() {
    let poses: Vec<Pose> = (0..100)
        .map(|f| {
            let a = f as f64 / 99.0 * 1.0 - 0.5;
            let to = DVec3::new(a.sin(), -0.1 + 0.1 * (a * 3.0).sin(), -a.cos());
            look(DVec3::ZERO, to, 0.0)
        })
        .collect();
    let mut l = Luck(9);
    let points: Vec<DVec3> = (0..700)
        .map(|_| {
            let a = l.within(-1.4, 1.4);
            let far = l.within(3.0, 40.0);
            DVec3::new(a.sin() * far, l.within(-0.5, 0.4) * far, -a.cos() * far)
        })
        .collect();
    let trails = film(&poses, &points, 40.0, 0.2, 0.05);
    let s = solve(&trails, 100, W, H, None).unwrap();
    let (_, _, turn) = compare(&s, &poses);
    println!(
        "turns: fov {:.2} for 40, miss {:.3}, turn {turn:.3}",
        fov_of(s.long),
        s.miss
    );
    assert!(s.turning && turn < 0.4 && (fov_of(s.long) / 40.0 - 1.0).abs() < 0.03);
    // One that does not move at all.
    let still = film(&poses[..1].repeat(20), &points, 40.0, 0.2, 0.0);
    let s = solve(&still, 20, W, H, None).unwrap();
    assert!(s.turning && s.poses[19].turn.angle_between(s.poses[0].turn) < 0.003);
}

#[test]
fn too_little_to_go_by_is_said() {
    let e = solve(&[], 10, W, H, None).unwrap_err();
    assert!(e.contains("only 0 points"), "{e}");
    assert!(centred(DVec2::new(W / 2.0, 0.0), W, H).distance(dvec2(0.0, 1.0)) < 1e-12);
}
