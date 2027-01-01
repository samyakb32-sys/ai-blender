use super::*;
use std::sync::Arc;

fn cuboid(size: DVec3) -> Part {
    let h = size / 2.0;
    let points = (0..8)
        .map(|i| {
            let s = |b: i32| if i >> b & 1 == 1 { 1.0 } else { -1.0 };
            DVec3::new(s(0), s(1), s(2)) * h
        })
        .collect();
    let quads = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    let triangles = quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
        .collect();
    Part {
        points: Arc::new(points),
        triangles: Arc::new(triangles),
        form: Form::Auto,
    }
}

fn at(x: f64, y: f64, z: f64) -> Place {
    Place {
        at: DVec3::new(x, y, z),
        turn: DQuat::IDENTITY,
    }
}

fn free(part: Part, start: Place) -> Body {
    Body {
        parts: vec![part],
        motion: Motion::Free {
            held: vec![start],
            velocity: DVec3::ZERO,
            spin: DVec3::ZERO,
        },
        friction: 0.6,
        bounce: 0.0,
        density: 500.0,
        mass: None,
    }
}

fn world(bodies: Vec<Body>, frames: usize) -> World {
    World {
        bodies,
        joints: Vec::new(),
        glued: Vec::new(),
        bursts: Vec::new(),
        cloths: Vec::new(),
        softs: Vec::new(),
        gravity: DVec3::new(0.0, -9.81, 0.0),
        floor: Some(0.0),
        frames_per_second: 30.0,
        frames,
        turn_drag: 0.0,
        until_rest: false,
    }
}

fn ball_part(r: f64) -> Part {
    let mut p = cuboid(DVec3::splat(r));
    p.form = Form::Sphere;
    // Corner distance is the radius.
    p.points = Arc::new(p.points.iter().map(|q| q.normalize() * r).collect());
    p
}

#[test]
fn falls_as_gravity_says_and_stops_on_the_floor() {
    let o = run(&world(
        vec![free(cuboid(DVec3::splat(0.2)), at(0.0, 5.0, 0.0))],
        90,
    ));
    // Half a second of free fall: 1.226 m.
    let fallen = 5.0 - o.bodies[0][15].at.y;
    assert!((fallen - 0.5 * 9.81 * 0.25).abs() < 0.02, "{fallen}");
    let end = o.bodies[0].last().unwrap();
    assert!((end.at.y - 0.1).abs() < 2e-3, "{end:?}");
    assert!(o.at_rest && o.overlaps.is_empty());
}

#[test]
fn a_ball_bounces_to_the_height_its_bounce_gives() {
    let mut b = free(ball_part(0.1), at(0.0, 1.1, 0.0));
    b.bounce = 1.0;
    // The floor's own bounce is 0.5; the two average to 0.75, squared for the height.
    let o = run(&world(vec![b], 45));
    let ys: Vec<f64> = o.bodies[0].iter().map(|p| p.at.y - 0.1).collect();
    let hit = ys.iter().position(|y| *y < 0.1).unwrap();
    let top = ys[hit + 2..].iter().fold(0.0f64, |m, y| m.max(*y));
    assert!((top - 0.5625).abs() < 0.03, "{top}");
}

#[test]
fn friction_decides_whether_a_box_slides_down_a_slope() {
    // 20 degrees: it holds above a friction of 0.364.
    let tilt = DQuat::from_rotation_z(-20f64.to_radians());
    for (friction, slides) in [(0.45, false), (0.25, true)] {
        let ramp = Body {
            parts: vec![cuboid(DVec3::new(10.0, 0.2, 2.0))],
            motion: Motion::Still(Place {
                at: DVec3::ZERO,
                turn: tilt,
            }),
            friction,
            bounce: 0.0,
            density: 500.0,
            mass: None,
        };
        let mut b = free(cuboid(DVec3::splat(0.2)), at(0.0, 0.0, 0.0));
        b.friction = friction;
        if let Motion::Free { held, .. } = &mut b.motion {
            held[0] = Place {
                at: tilt * DVec3::new(-2.0, 0.2, 0.0),
                turn: tilt,
            };
        }
        let mut w = world(vec![ramp, b], 30);
        w.floor = None;
        let o = run(&w);
        let moved = (o.bodies[1][30].at - o.bodies[1][0].at).length();
        let want = 0.5 * 9.81 * (20f64.to_radians().sin() - friction * 20f64.to_radians().cos());
        if slides {
            assert!((moved - want).abs() < 0.06, "{moved} {want}");
        } else {
            assert!(moved < 0.01, "{moved}");
        }
    }
}

#[test]
fn a_pendulum_keeps_its_length_and_its_time() {
    let mut w = world(vec![free(ball_part(0.05), at(0.1, 1.0, 0.0))], 90);
    w.joints = vec![Joint {
        a: 0,
        b: None,
        at: DVec3::new(0.0, 2.0, 0.0),
        kind: JointKind::Ball { swing: None },
        drive: None,
        breaks: None,
    }];
    let o = run(&w);
    let xs: Vec<f64> = o.bodies[0].iter().map(|p| p.at.x).collect();
    for p in &o.bodies[0] {
        assert!(((p.at - DVec3::new(0.0, 2.0, 0.0)).length() - 1.005).abs() < 5e-3);
    }
    // Back on its side after one swing to and fro of 2.006 s.
    let back = (40..80).max_by(|a, b| xs[*a].total_cmp(&xs[*b])).unwrap();
    assert!((back as f64 / 30.0 - 2.006).abs() < 0.05, "{back}");
}

#[test]
fn hinges_stop_at_their_limits() {
    let door = free(cuboid(DVec3::new(1.0, 2.0, 0.05)), at(0.5, 1.5, 0.0));
    let mut w = world(vec![door], 60);
    if let Motion::Free { spin, .. } = &mut w.bodies[0].motion {
        *spin = DVec3::Y * 6.0;
    }
    w.joints = vec![Joint {
        a: 0,
        b: None,
        at: DVec3::new(0.0, 1.5, 0.0),
        kind: JointKind::Hinge {
            axis: DVec3::Y,
            limits: Some([0.0, 1.5]),
        },
        drive: None,
        breaks: None,
    }];
    let o = run(&w);
    let angles: Vec<f64> = o.bodies[0]
        .iter()
        .map(|p| {
            let x = p.turn * DVec3::X;
            (-x.z).atan2(x.x)
        })
        .collect();
    let most = angles.iter().fold(0.0f64, |m, a| m.max(*a));
    let least = angles.iter().fold(0.0f64, |m, a| m.min(*a));
    assert!((1.3..1.6).contains(&most) && least > -0.1, "{least} {most}");
    assert!(o.bodies[0].iter().all(|p| (p.at.y - 1.5).abs() < 0.01));
}

#[test]
fn led_bodies_push_and_held_ones_wait() {
    let push = Body {
        parts: vec![cuboid(DVec3::splat(0.4))],
        motion: Motion::Led(
            (0..=30)
                .map(|i| at(-1.0 + i as f64 / 30.0, 0.2, 0.0))
                .collect(),
        ),
        friction: 0.3,
        bounce: 0.0,
        density: 500.0,
        mass: None,
    };
    let mut late = free(cuboid(DVec3::splat(0.2)), at(5.0, 2.0, 0.0));
    if let Motion::Free { held, .. } = &mut late.motion {
        *held = vec![at(5.0, 2.0, 0.0); 21];
    }
    let o = run(&world(
        vec![
            push,
            free(cuboid(DVec3::splat(0.4)), at(0.0, 0.2, 0.0)),
            late,
        ],
        30,
    ));
    assert!(o.bodies[1][30].at.x > 0.38, "{:?}", o.bodies[1][30]);
    assert_eq!(o.bodies[2][20].at.y, 2.0);
    assert!(o.bodies[2][30].at.y < 1.6);
}

#[test]
fn overlaps_at_the_start_are_told() {
    let a = free(cuboid(DVec3::splat(0.4)), at(0.0, 0.2, 0.0));
    let b = free(cuboid(DVec3::splat(0.4)), at(0.0, 0.5, 0.0));
    let o = run(&world(vec![a, b], 1));
    assert_eq!(o.overlaps.len(), 1);
    assert!((o.overlaps[0].2 - 0.1).abs() < 1e-6, "{:?}", o.overlaps);
}

#[test]
fn a_thousand_steps_are_the_same_twice() {
    let stack: Vec<Body> = (0..12)
        .map(|i| {
            free(
                cuboid(DVec3::splat(0.2)),
                at((i % 3) as f64 * 0.07, 0.3 + 0.25 * i as f64, 0.0),
            )
        })
        .collect();
    let w = world(stack, 60);
    assert_eq!(run(&w), run(&w));
}

fn sheet(n: usize, side: f64, y: f64) -> Cloth {
    let m = n + 1;
    let points = (0..m * m)
        .map(|i| {
            let c = |k: usize| (k as f64 / n as f64 - 0.5) * side;
            DVec3::new(c(i % m), y, c(i / m))
        })
        .collect();
    let mut triangles = Vec::new();
    for j in 0..n {
        for i in 0..n {
            let a = (j * m + i) as u32;
            let (b, c, d) = (a + 1, a + m as u32, a + m as u32 + 1);
            triangles.extend([[a, c, b], [b, c, d]]);
        }
    }
    Cloth {
        points,
        triangles,
        pins: Vec::new(),
        weight: 0.2,
        stiffness: 0.2,
        friction: 0.5,
        thickness: 0.01,
        drag: 2.0,
        wind: DVec3::ZERO,
        led: Vec::new(),
        release: None,
        gusts: 0.0,
        air: false,
        tears: None,
    }
}

#[test]
fn a_cloth_hangs_over_a_table() {
    let table = Body {
        parts: vec![cuboid(DVec3::new(0.8, 0.7, 0.8))],
        motion: Motion::Still(at(0.0, 0.35, 0.0)),
        friction: 0.6,
        bounce: 0.0,
        density: 500.0,
        mass: None,
    };
    let mut w = world(vec![table], 130);
    w.cloths = vec![sheet(28, 1.4, 0.75)];
    let o = run(&w);
    let end = o.cloths[0].last().unwrap();
    let on = end.iter().filter(|p| p.x.abs() < 0.38 && p.z.abs() < 0.38);
    assert!(on.clone().count() > 100);
    for p in on {
        assert!((0.695..0.73).contains(&p.y), "{p}");
    }
    // Edges hang down; corners, with more cloth, further.
    let edge = end[14];
    assert!((0.35..0.5).contains(&edge.y), "{edge}");
    assert!(end[0].y < edge.y, "{}", end[0]);
    let (most, mean) = stretch(&w.cloths[0], end);
    assert!(
        most < 0.05 && mean < 2e-3 && o.at_rest,
        "{most} {mean} {}",
        o.at_rest
    );
}

/// How much longer the most pulled edge is, and the average.
fn stretch(c: &Cloth, now: &[DVec3]) -> (f64, f64) {
    let (mut most, mut sum) = (0.0f64, 0.0);
    for t in &c.triangles {
        let len = |p: &[DVec3]| (p[t[0] as usize] - p[t[1] as usize]).length();
        let s = len(now) / len(&c.points) - 1.0;
        most = most.max(s);
        sum += s;
    }
    (most, sum / c.triangles.len() as f64)
}

#[test]
fn a_hanging_sheet_leans_in_the_wind_as_far_as_its_weight_allows() {
    let mut c = sheet(12, 1.0, 2.0);
    for p in &mut c.points {
        *p = DVec3::new(p.x, 2.0 + p.z, 0.0);
    }
    c.pins = (156..169).collect();
    c.wind = DVec3::Z * 1.3;
    let mut w = world(Vec::new(), 240);
    w.floor = None;
    w.cloths = vec![c.clone()];
    let o = run(&w);
    let end = o.cloths[0].last().unwrap();
    let d = end[162] - end[6];
    let lean = (-d.z).atan2(d.y);
    // Pressure against weight on every bit of it alike.
    let want = (1.2 * 1.3 * 1.3 / (c.weight * 9.81)).atan();
    assert!((lean - want).abs() < 0.03, "{lean} {want}");
    assert!(stretch(&c, end).0 < 0.01);
    for i in &c.pins {
        assert!((end[*i as usize] - c.points[*i as usize]).length() < 1e-6);
    }
}

/// A prism with this many sides, one across and 4 cm high.
fn disc(n: u32) -> Part {
    let ring = |y: f64| {
        (0..n).map(move |i| {
            let (s, c) = (i as f64 / n as f64 * std::f64::consts::TAU).sin_cos();
            DVec3::new(c * 0.5, y, s * 0.5)
        })
    };
    let points: Vec<DVec3> = ring(-0.02).chain(ring(0.02)).collect();
    let mut triangles = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.extend([[i, i + n, j], [j, i + n, j + n]]);
        if (1..n - 1).contains(&i) {
            triangles.extend([[0, i, i + 1], [n, n + i + 1, n + i]]);
        }
    }
    Part {
        points: Arc::new(points),
        triangles: Arc::new(triangles),
        form: Form::Auto,
    }
}

#[test]
fn discs_lie_flat_on_the_floor_and_on_each_other() {
    for n in [5, 6, 9, 24, 48, 64] {
        let tilt = DQuat::from_rotation_x(0.3);
        let mut stack: Vec<Body> = (0..4)
            .map(|i| free(disc(n), at(0.02 * i as f64, 0.021 + 0.041 * i as f64, 0.0)))
            .collect();
        stack.push(free(
            disc(n),
            Place {
                turn: tilt,
                ..at(3.0, 0.4, 0.0)
            },
        ));
        let mut w = world(stack, 150);
        w.turn_drag = 0.3;
        let o = run(&w);
        for (i, b) in o.bodies.iter().enumerate() {
            let end = b.last().unwrap();
            let want = if i < 4 { 0.02 + 0.04 * i as f64 } else { 0.02 };
            let up = end.turn * DVec3::Y;
            assert!(
                (end.at.y - want).abs() < 2e-3 && up.y.abs() > 0.9999,
                "{n} {i} {end:?}"
            );
        }
    }
}

#[test]
fn a_rolling_ball_comes_to_rest() {
    let mut b = free(ball_part(0.1), at(0.0, 0.1, 0.0));
    if let Motion::Free { velocity, .. } = &mut b.motion {
        velocity.x = 1.0;
    }
    let mut w = world(vec![b], 600);
    w.turn_drag = 3.0;
    w.until_rest = true;
    let o = run(&w);
    let x = o.bodies[0].last().unwrap().at.x;
    assert!(
        o.at_rest && (0.5..1.5).contains(&x),
        "{x} {}",
        o.bodies[0].len()
    );
}

#[test]
fn a_sheet_falls_as_fast_as_the_air_lets_it() {
    let mut c = sheet(8, 1.0, 10.0);
    (c.drag, c.air) = (0.0, true);
    let mut w = world(Vec::new(), 60);
    (w.cloths, w.floor) = (vec![c], None);
    let out = run(&w);
    let mean = |f: usize| out.cloths[0][f].iter().map(|p| p.y).sum::<f64>() / 81.0;
    let speed = (mean(50) - mean(60)) * w.frames_per_second / 10.0;
    // Weight per area against 1.2 v^2.
    let want = (0.2 * 9.81 / 1.2f64).sqrt();
    assert!((speed - want).abs() < 0.03 * want, "{speed} {want}");
}

#[test]
fn held_cloth_follows_its_pins_until_they_let_go() {
    let mut c = sheet(10, 1.0, 2.0);
    c.pins = (0..11).collect();
    let start: Vec<DVec3> = c.pins.iter().map(|i| c.points[*i as usize]).collect();
    let at = |f: usize| start.iter().map(move |p| *p + DVec3::X * f as f64 * 0.02);
    c.led = (0..=60).map(|f| at(f).collect()).collect();
    c.release = Some(40);
    let mut w = world(Vec::new(), 60);
    w.cloths = vec![c];
    let out = run(&w);
    for f in [10, 40] {
        for (p, q) in out.cloths[0][f].iter().zip(at(f)) {
            assert!((*p - q).length() < 1e-9, "frame {f}: {p} {q}");
        }
    }
    let y = |f: usize| out.cloths[0][f][5].y;
    assert!(y(40) == 2.0 && y(48) < 1.9, "{} {}", y(40), y(48));
}

#[test]
fn a_fast_ball_does_not_slip_through_a_curtain() {
    let mut c = sheet(20, 1.6, 0.0);
    for p in &mut c.points {
        *p = DVec3::new(p.x, 1.5 - p.z, 0.0);
    }
    let pins = 0..21;
    c.pins = pins.collect();
    c.drag = 0.3;
    let ball = |f: usize| at(0.0, 1.2, -1.5 + f as f64 * 0.2);
    let mut w = world(
        vec![Body {
            parts: vec![ball_part(0.3)],
            motion: Motion::Led((0..=20).map(ball).collect()),
            friction: 0.5,
            bounce: 0.0,
            density: 500.0,
            mass: None,
        }],
        12,
    );
    w.cloths = vec![c];
    let out = run(&w);
    // At 6 m/s the middle of the curtain is carried along in front of the ball.
    let (p, b) = (&out.cloths[0][9], ball(9).at);
    let near = p
        .iter()
        .filter(|p| (p.truncate() - b.truncate()).length() < 0.15);
    let behind = near.clone().filter(|p| p.z < b.z).count();
    assert!(
        near.count() > 0 && behind == 0,
        "{behind} points went through"
    );
}

/// A wall of blocks standing on the floor.
fn blocks() -> Vec<Body> {
    let one = cuboid(DVec3::new(0.5, 0.5, 0.2));
    let spots = (0..24).map(|i| {
        at(
            (i % 6) as f64 * 0.5 - 1.25,
            (i / 6) as f64 * 0.5 + 0.25,
            0.0,
        )
    });
    spots.map(|p| free(one.clone(), p)).collect()
}

fn thrown(z: f64, speed: f64, density: f64) -> Body {
    Body {
        density,
        motion: Motion::Free {
            held: vec![at(0.0, 1.0, z)],
            velocity: DVec3::new(0.0, 0.0, -speed),
            spin: DVec3::ZERO,
        },
        ..free(cuboid(DVec3::splat(0.4)), at(0.0, 1.0, z))
    }
}

fn glue(n: usize, hold: f64, anchored: bool) -> Vec<Glue> {
    vec![Glue {
        bodies: (0..n).collect(),
        hold,
        anchored,
    }]
}

fn moved(o: &Outcome, n: usize) -> usize {
    let far = |b: &Vec<Place>| b[0].at.distance(b[b.len() - 1].at) > 0.1;
    o.bodies[..n].iter().filter(|b| far(b)).count()
}

#[test]
fn a_wall_holds_until_it_is_hit_hard_enough() {
    let hit = |speed: f64, hold: f64| {
        let mut all = blocks();
        all.push(thrown(1.5, speed, 2000.0));
        let mut w = world(all, 60);
        w.glued = glue(24, hold, true);
        run(&w)
    };
    // 128 kg at 2 m/s bring 256 J, at 12 m/s 9216 J; each crack is a tenth of a square metre.
    let soft = hit(2.0, 3000.0);
    assert_eq!(soft.glued[0].parts, 1);
    assert_eq!(soft.glued[0].anchors, 6);
    assert_eq!((soft.glued[0].broke, moved(&soft, 24)), (None, 0));
    let hole = hit(12.0, 3000.0);
    let out = moved(&hole, 24);
    assert!(
        hole.glued[0].broke.is_some_and(|f| (3..12).contains(&f)),
        "{:?}",
        hole.glued
    );
    assert!((2..20).contains(&out), "{out} of 24 moved");
    let all = hit(12.0, 30.0);
    assert!(moved(&all, 24) > out);
    // What is thrown goes through, slower.
    let end = all.bodies[24].last().unwrap().at.z;
    assert!(end < -0.5, "{end}");
}

#[test]
fn glued_things_fall_as_one_and_break_on_the_floor() {
    let drop = |height: f64, hold: f64| {
        let mut all = blocks();
        for b in &mut all {
            let Motion::Free { held, .. } = &mut b.motion else {
                continue;
            };
            held[0].at.y += height;
        }
        let mut w = world(all, 90);
        w.glued = glue(24, hold, false);
        run(&w)
    };
    let whole = drop(1.0, 1e9);
    assert_eq!(whole.glued[0].broke, None);
    for f in 0..=90 {
        let gap = whole.bodies[0][f].at.distance(whole.bodies[23][f].at);
        assert!(
            (gap - (2.5f64 * 2.5 + 1.5 * 1.5).sqrt()).abs() < 1e-6,
            "{gap}"
        );
    }
    let broken = drop(3.0, 100.0);
    // 3 m take 23.5 frames.
    assert!(
        broken.glued[0]
            .broke
            .is_some_and(|f| (23..=25).contains(&f)),
        "{:?}",
        broken.glued
    );
    assert!(broken.bodies[..24].iter().all(|b| b[90].at.y > 0.05));
    assert_eq!(broken, drop(3.0, 100.0));
}

#[test]
fn a_burst_throws_things_outwards() {
    let mut w = world(blocks(), 40);
    w.glued = glue(24, 200.0, false);
    w.bursts = vec![Burst {
        at: DVec3::new(0.0, 0.5, 0.5),
        frame: 10,
        speed: 15.0,
        radius: 3.0,
    }];
    let o = run(&w);
    assert_eq!(o.glued[0].broke, Some(11));
    assert!(o.bodies.iter().all(|b| b[10].at.distance(b[0].at) < 1e-3));
    let near = o.bodies[2].last().unwrap().at.z;
    assert!(near < -1.0, "{near}");
}

#[test]
fn breaking_gives_no_energy() {
    for (hold, seed) in [(30.0, 0.0), (300.0, 0.03), (2000.0, 0.07)] {
        let mut all = blocks();
        let mut ball = thrown(1.5, 12.0, 2000.0);
        if let Motion::Free { held, .. } = &mut ball.motion {
            held[0].at.x = seed;
        }
        all.push(ball);
        let mut w = world(all, 12);
        w.glued = glue(24, hold, true);
        w.gravity = DVec3::ZERO;
        let o = run(&w);
        let energy = |f: usize| -> f64 {
            let of = |(i, b): (usize, &Vec<Place>)| {
                let mass = if i == 24 { 128.0 } else { 25.0 };
                let v = (b[f + 1].at - b[f].at) * w.frames_per_second;
                mass * v.length_squared() / 2.0
            };
            o.bodies.iter().enumerate().map(of).sum()
        };
        let list: Vec<i64> = (0..12).map(|f| energy(f) as i64).collect();
        assert!((1..12).all(|f| energy(f) <= energy(0) * 1.001), "{list:?}");
    }
}

fn joint(kind: JointKind, at: DVec3) -> Joint {
    Joint {
        a: 0,
        b: None,
        at,
        kind,
        drive: None,
        breaks: None,
    }
}

/// How far the first body turned about Y since the start.
fn yaw(o: &Outcome) -> Vec<f64> {
    let turned = |p: &Place| {
        let x = p.turn * DVec3::X;
        (-x.z).atan2(x.x)
    };
    o.bodies[0].iter().map(turned).collect()
}

#[test]
fn a_motor_turns_a_hinge_at_its_speed_while_it_runs() {
    let wheel = free(cuboid(DVec3::new(1.0, 0.1, 1.0)), at(0.0, 1.0, 0.0));
    let mut w = world(vec![wheel], 60);
    let hinge = JointKind::Hinge {
        axis: DVec3::Y,
        limits: None,
    };
    let run_with = |w: &mut World, force| {
        let mut j = joint(hinge, DVec3::Y);
        j.drive = Some(Drive::Motor {
            speed: 2.0,
            force,
            from: 15,
            until: 45,
        });
        w.joints = vec![j];
        yaw(&run(w))
    };
    let a = run_with(&mut w, None);
    assert!(a[15].abs() < 1e-3, "{}", a[15]);
    let speed = (a[40] - a[20]) * 30.0 / 20.0;
    assert!((speed - 2.0).abs() < 0.02, "{speed}");
    // 50 kg, 8.3 kg m2: 5 N m reach 0.6 rad/s in a second.
    let b = run_with(&mut w, Some(5.0));
    let inertia = 50.0 * 2.0 / 12.0;
    let want = 0.5 * 5.0 / inertia;
    assert!((b[45] - want).abs() < 0.02, "{} {want}", b[45]);
}

#[test]
fn a_slide_goes_along_its_axis_and_stops_at_the_end() {
    let block = free(cuboid(DVec3::splat(0.4)), at(0.0, 2.0, 0.0));
    let mut w = world(vec![block], 60);
    let axis = DVec3::new(1.0, -1.0, 0.0);
    w.joints = vec![joint(
        JointKind::Slide {
            axis,
            limits: Some([0.0, 1.2]),
        },
        DVec3::Y * 2.0,
    )];
    let o = run(&w);
    for p in &o.bodies[0] {
        let d = p.at - DVec3::Y * 2.0;
        assert!((d - axis.normalize() * d.dot(axis.normalize())).length() < 5e-3);
        assert!(p.turn.dot(DQuat::IDENTITY).abs() > 0.9999);
    }
    let far = (o.bodies[0][60].at - DVec3::Y * 2.0).length();
    assert!((far - 1.2).abs() < 0.01, "{far}");
}

#[test]
fn a_ball_joint_bends_only_so_far() {
    // A rod held at its left end falls until it hangs, or as far as it may.
    let rod = free(cuboid(DVec3::new(1.0, 0.05, 0.05)), at(0.5, 3.0, 0.0));
    let mut w = world(vec![rod], 90);
    for (swing, most) in [(None, 1.4), (Some(0.5), 0.5)] {
        w.joints = vec![joint(JointKind::Ball { swing }, DVec3::Y * 3.0)];
        let o = run(&w);
        let low = o.bodies[0].iter().map(|p| (p.turn * DVec3::X).y);
        let low = low.fold(0.0f64, f64::min);
        let bent = (-low).clamp(0.0, 1.0).asin();
        match swing {
            None => assert!(bent > most, "{bent}"),
            Some(s) => assert!((bent - s).abs() < 0.06, "{bent}"),
        }
    }
}

#[test]
fn ropes_hold_springs_swing_and_both_break() {
    let ball = |y: f64| {
        let mut b = free(ball_part(0.1), at(0.0, y, 0.0));
        b.mass = Some(10.0);
        b
    };
    let to = DVec3::Y * 5.0;
    let rope = JointKind::Rope { to, length: 1.0 };
    // Slack at first: it falls, then hangs.
    let mut w = world(vec![ball(4.5)], 120);
    w.joints = vec![joint(rope, DVec3::Y * 4.5)];
    let o = run(&w);
    let ys: Vec<f64> = o.bodies[0].iter().map(|p| p.at.y).collect();
    let fallen = 0.5 * 9.81 * 0.04;
    assert!((4.5 - ys[6] - fallen).abs() < 0.03, "{}", ys[6]);
    assert!(ys.iter().all(|y| *y > 3.97));
    assert!((ys[120] - 4.0).abs() < 0.01, "{}", ys[120]);

    // A spring of 1 Hz gives g / (2 pi)^2 = 0.2485 m, and swings once a second.
    let give = Give {
        hertz: 1.0,
        damping: 0.05,
    };
    let spring = JointKind::Spring {
        to,
        length: 1.0,
        give,
    };
    let mut w = world(vec![ball(4.0)], 300);
    w.joints = vec![joint(spring, DVec3::Y * 4.0)];
    let o = run(&w);
    let ys: Vec<f64> = o.bodies[0].iter().map(|p| p.at.y).collect();
    let low = (0..30).min_by(|a, b| ys[*a].total_cmp(&ys[*b])).unwrap();
    assert!((14..=16).contains(&low), "{low}");
    let last = ys[270..].iter().sum::<f64>() / 31.0;
    assert!((4.0 - last - 0.2485).abs() < 0.02, "{last}");

    // It weighs 98 N.
    for kind in [
        JointKind::Fixed,
        JointKind::Ball { swing: None },
        rope,
        JointKind::Slide {
            axis: DVec3::X,
            limits: None,
        },
    ] {
        for (most, holds) in [(110.0, true), (88.0, false)] {
            let mut w = world(vec![ball(4.0)], 30);
            let mut j = joint(kind, DVec3::Y * 4.0);
            j.breaks = Some(most);
            w.joints = vec![j];
            let o = run(&w);
            assert_eq!(o.parted[0].is_none(), holds, "{kind:?} {most}");
            let fell = 4.0 - o.bodies[0][30].at.y;
            assert!(
                if holds { fell < 0.02 } else { fell > 2.0 },
                "{kind:?} {fell}"
            );
        }
    }
}

#[test]
fn a_springy_hinge_comes_back() {
    let door = free(cuboid(DVec3::new(1.0, 2.0, 0.05)), at(0.5, 1.5, 0.0));
    let mut w = world(vec![door], 150);
    if let Motion::Free { spin, .. } = &mut w.bodies[0].motion {
        *spin = DVec3::Y * 3.0;
    }
    let mut j = joint(
        JointKind::Hinge {
            axis: DVec3::Y,
            limits: None,
        },
        DVec3::Y * 1.5,
    );
    j.drive = Some(Drive::Back(Give {
        hertz: 0.5,
        damping: 0.6,
    }));
    w.joints = vec![j];
    let a = yaw(&run(&w));
    let most = a.iter().fold(0.0f64, |m, x| m.max(*x));
    // Held at its edge it keeps a quarter of its spin; from there it is a damped swing.
    let top = (0..60).max_by(|x, y| a[*x].total_cmp(&a[*y])).unwrap();
    assert!((8..=11).contains(&top), "{top}");
    assert!(
        (most - 0.119).abs() < 0.005 && a[150].abs() < 1e-3,
        "{most} {}",
        a[150]
    );
}

#[test]
fn a_slow_lift_does_not_fall_asleep() {
    let lift = free(cuboid(DVec3::new(1.0, 0.1, 1.0)), at(0.0, 1.0, 0.0));
    let mut w = world(vec![lift], 240);
    let mut j = joint(
        JointKind::Slide {
            axis: DVec3::Y,
            limits: None,
        },
        DVec3::Y,
    );
    j.drive = Some(Drive::Motor {
        speed: 0.05,
        force: None,
        from: 0,
        until: usize::MAX,
    });
    w.joints = vec![j];
    let up = run(&w).bodies[0][240].at.y - 1.0;
    assert!((up - 0.4).abs() < 0.005, "{up}");
}

/// A wheel turned on a lathe, on its side: rings of points at these radii and heights, and a
/// point in the middle of each end.
fn wheel(rings: &[(f64, f64)], n: u32, middles: bool) -> Part {
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for (r, z) in rings {
        for i in 0..n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            points.push(DVec3::new(r * a.cos(), *z, -r * a.sin()));
        }
    }
    let m = rings.len() as u32;
    for k in 0..m - 1 {
        for i in 0..n {
            let (a, b) = (k * n + i, k * n + (i + 1) % n);
            triangles.push([a, b, b + n]);
            triangles.push([a, b + n, a + n]);
        }
    }
    let last = (m - 1) * n;
    if middles {
        let c = points.len() as u32;
        points.push(DVec3::Y * rings[0].1);
        points.push(DVec3::Y * rings[rings.len() - 1].1);
        for i in 0..n {
            triangles.push([c, (i + 1) % n, i]);
            triangles.push([c + 1, last + i, last + (i + 1) % n]);
        }
    } else {
        for i in 1..n - 1 {
            triangles.push([0, i + 1, i]);
            triangles.push([last, last + i, last + i + 1]);
        }
    }
    Part {
        points: Arc::new(points),
        triangles: Arc::new(triangles),
        form: Form::Auto,
    }
}

#[test]
fn a_turned_wheel_just_above_a_wide_floor_does_not_touch_it() {
    let plain = vec![(0.24, -0.085), (0.24, 0.085)];
    let round = vec![(0.19, -0.085), (0.24, -0.05), (0.24, 0.05), (0.19, 0.085)];
    for rings in [plain, round] {
        for middles in [false, true] {
            for (wide, deep) in [(5.0, 0.001), (20.0, 0.02), (80.0, 0.002), (200.0, 1.0)] {
                let floor = Body {
                    motion: Motion::Still(at(0.0, -deep / 2.0, 0.0)),
                    ..free(cuboid(DVec3::new(wide, deep, wide)), at(0.0, 0.0, 0.0))
                };
                let up = Place {
                    turn: DQuat::from_rotation_x(90f64.to_radians()),
                    ..at(0.0, 0.242, 0.0)
                };
                let one = free(wheel(&rings, 48, middles), up);
                let mut w = world(vec![one, floor], 5);
                w.floor = None;
                let o = run(&w);
                assert_eq!(o.overlaps, [], "{wide} {deep}");
                let y = o.bodies[0][5].at.y;
                assert!((y - 0.24).abs() < 1e-3, "{wide} {deep} {y}");
            }
        }
    }
}

/// A sheet on edge, held at two sides, that a heavy ball flies through.
fn hit(tears: Option<f64>) -> (World, Outcome) {
    let mut c = sheet(16, 1.0, 0.0);
    for p in &mut c.points {
        *p = DVec3::new(p.x, 1.0 + p.z, 0.0);
    }
    c.pins = (0..17 * 17)
        .filter(|i| i % 17 == 0 || i % 17 == 16)
        .collect();
    c.tears = tears;
    let ball = Body {
        parts: vec![ball_part(0.15)],
        motion: Motion::Led(
            (0..=30)
                .map(|f| at(0.0, 1.0, 1.0 - f64::from(f) / 10.0))
                .collect(),
        ),
        friction: 0.3,
        bounce: 0.0,
        density: 1000.0,
        mass: None,
    };
    let mut w = world(vec![ball], 30);
    w.cloths = vec![c];
    let out = run(&w);
    (w, out)
}

#[test]
fn cloth_that_tears_stays_one_mesh_from_the_start() {
    let (w, out) = hit(Some(0.15));
    let torn = out.torn[0].as_ref().expect("the ball goes through");
    let c = &w.cloths[0];
    let n = c.points.len();
    assert!(torn.from.len() > n && torn.first > 3, "{}", torn.first);
    assert!(torn
        .from
        .iter()
        .take(n)
        .enumerate()
        .all(|(i, k)| *k == i as u32));
    // The same triangles, each with the corners it had.
    assert_eq!(torn.triangles.len(), c.triangles.len());
    for (now, was) in torn.triangles.iter().zip(&c.triangles) {
        assert_eq!(now.map(|i| torn.from[i as usize]), *was);
    }
    for f in &out.cloths[0] {
        assert_eq!(f.len(), torn.from.len());
        assert!(f.iter().all(|p| p.is_finite() && p.length() < 6.0));
    }
    // Until it tears, parted points lie on each other; at the end they do not.
    let apart = |f: &[DVec3]| {
        let far = |(i, k): (usize, &u32)| (f[i] - f[*k as usize]).length();
        torn.from.iter().enumerate().map(far).fold(0.0, f64::max)
    };
    assert_eq!(apart(&out.cloths[0][torn.first - 1]), 0.0);
    assert!(apart(out.cloths[0].last().unwrap()) > 0.05);
    // Held points stay where they are held.
    for i in &c.pins {
        let end = out.cloths[0].last().unwrap()[*i as usize];
        assert!((end - c.points[*i as usize]).length() < 1e-3, "{end}");
    }
    assert_eq!(hit(Some(0.15)).1.torn, out.torn);
}

#[test]
fn cloth_that_does_not_tear_keeps_its_points() {
    let (w, out) = hit(None);
    assert_eq!(out.torn, vec![None]);
    assert!(out.cloths[0]
        .iter()
        .all(|f| f.len() == w.cloths[0].points.len()));
}

#[test]
fn light_cloth_holds_out_in_a_storm() {
    for wind in [14.0, 30.0, 60.0] {
        let mut c = sheet(12, 1.0, 0.0);
        for p in &mut c.points {
            *p = DVec3::new(p.x + 0.5, 2.0 + p.z, 0.0);
        }
        c.pins = (0..13).map(|j| j * 13).collect();
        (c.wind, c.gusts, c.air) = (DVec3::new(wind, 0.0, 2.0), 1.0, true);
        let mut w = world(Vec::new(), 40);
        w.cloths = vec![c];
        let out = run(&w);
        for p in out.cloths[0].iter().flatten() {
            let far = (*p - DVec3::new(0.0, 2.0, 0.0)).length();
            assert!(far < 1.5, "in a wind of {wind} m/s a point is {far} m away");
        }
    }
}
