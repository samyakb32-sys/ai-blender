//! People of every kind: whole meshes, the height asked for, always dressed.

use engine3d_people::{person, Beard, Bottom, HairStyle, Look, Person, Shoes, Top, FACE};

fn look() -> Look {
    Look {
        sex: 0.0,
        age: 30.0,
        weight: 0.0,
        muscle: 0.0,
        features: [1.0; 3],
        height: None,
        skin: [0.5, 0.3, 0.2],
        eyes: [0.1, 0.05, 0.02],
        hair: HairStyle::Bob,
        hair_color: [0.02; 3],
        beard: Beard::None,
        top: Top::Tshirt,
        top_color: [0.5; 3],
        bottom: Bottom::Trousers,
        bottom_color: [0.1; 3],
        shoes: Shoes::Sneakers,
        shoe_color: [0.6; 3],
        seed: 5,
    }
}

fn check(who: &Person, what: &str) {
    let names: Vec<&str> = who.parts.iter().map(|p| p.name).collect();
    for must in ["face", "eyes", "mouth", "brows", "top", "bottom"] {
        assert!(names.contains(&must), "{what}: no {must}");
    }
    for p in &who.parts {
        let n = p.mesh.positions.len();
        assert!(n > 0 && p.weights.len() == n, "{what} {}", p.name);
        assert!(p.mesh.colors.is_empty() || p.mesh.colors.len() == n);
        let far = p.mesh.positions.iter().flatten().all(|v| v.abs() < 3.0);
        assert!(far, "{what} {}: a point is lost", p.name);
        for f in &p.mesh.faces {
            assert!(f.indices.len() > 2 && f.uvs.len() == f.indices.len());
            assert!(f.indices.iter().all(|i| (*i as usize) < n));
        }
        for w in &p.weights {
            let sum: f64 = w.iter().map(|w| w.1).sum();
            assert!(
                (sum - 1.0).abs() < 1e-6 && w.len() <= 4,
                "{what} {}: {w:?}",
                p.name
            );
            assert!(w.iter().all(|w| usize::from(w.0) < who.joints.len()));
        }
        for (_, by) in &p.shapes {
            assert_eq!(by.len(), n);
        }
    }
    let low = who
        .parts
        .iter()
        .flat_map(|p| &p.mesh.positions)
        .map(|p| p[1]);
    let low = low.fold(f64::MAX, f64::min);
    assert!(low.abs() < 0.004, "{what}: the feet are at {low}");
}

fn top_of(who: &Person) -> f64 {
    let face = who.parts.iter().find(|p| p.name == "face").unwrap();
    face.mesh
        .positions
        .iter()
        .map(|p| p[1])
        .fold(f64::MIN, f64::max)
}

#[test]
fn every_kind_of_person_is_whole() {
    use HairStyle as H;
    let hair = [
        H::Bald,
        H::Buzz,
        H::Short,
        H::Bob,
        H::Long,
        H::Ponytail,
        H::Bun,
        H::Curly,
    ];
    let tops = [
        Top::Tshirt,
        Top::Shirt,
        Top::Sweater,
        Top::Jacket,
        Top::Dress,
    ];
    let bottoms = [
        Bottom::Trousers,
        Bottom::Shorts,
        Bottom::Skirt,
        Bottom::LongSkirt,
    ];
    let shoes = [
        Shoes::Sneakers,
        Shoes::Boots,
        Shoes::Formal,
        Shoes::Sandals,
        Shoes::Barefoot,
    ];
    let ages = [3.0, 8.0, 14.0, 30.0, 60.0, 95.0];
    for k in 0..24 {
        let l = Look {
            sex: [0.0, 1.0, 0.5][k % 3],
            age: ages[k % 6],
            weight: [0.0, 1.0, -1.0, 0.4][k % 4],
            muscle: [0.0, -1.0, 1.0][(k / 2) % 3],
            features: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]][(k / 3) % 3],
            hair: hair[k % 8],
            beard: [Beard::None, Beard::Full, Beard::Stubble][(k / 4) % 3],
            top: tops[(k / 2) % 5],
            bottom: bottoms[(k / 2) % 4],
            shoes: shoes[k % 5],
            seed: k as u64,
            ..look()
        };
        let who = person(&l);
        check(&who, &format!("{l:?}"));
        assert!((0.7..2.2).contains(&who.height), "{l:?}: {}", who.height);
        assert!((top_of(&who) - who.height).abs() < 0.004);
        // The upper body is always under clothes, whatever they are.
        let at = |n: &str| who.joints.iter().find(|j| j.name == n).unwrap().at;
        let (low, high) = (at("hip_l").y - 0.03, at("upper_chest").y + 0.03);
        let bare = who
            .parts
            .iter()
            .filter(|p| ["face", "skin"].contains(&p.name));
        for q in bare.flat_map(|p| &p.mesh.positions) {
            let trunk = q[1] > low && q[1] < high && q[0].abs() < 0.8 * at("arm_l").x;
            assert!(!trunk, "{l:?}: bare at {q:?}");
        }
    }
}

#[test]
fn height_and_build_are_as_asked() {
    for h in [0.9, 1.6, 2.2] {
        let who = person(&Look {
            height: Some(h),
            ..look()
        });
        assert!((who.height - h).abs() < 1e-9 && (top_of(&who) - h).abs() < 0.004);
    }
    let wide = |w: f64| {
        let who = person(&Look {
            weight: w,
            height: Some(1.7),
            ..look()
        });
        let top = who.parts.iter().find(|p| p.name == "bottom").unwrap();
        let hips = who.joints[0].at.y;
        let waist = top.mesh.positions.iter().filter(|p| p[1] > hips - 0.05);
        waist.map(|p| p[0]).fold(f64::MIN, f64::max)
    };
    assert!(wide(1.0) > wide(0.0) + 0.008 && wide(0.0) > wide(-1.0) + 0.008);
    let tall = |sex, age| person(&Look { sex, age, ..look() }).height;
    assert!(tall(1.0, 30.0) > tall(0.0, 30.0) + 0.05);
    assert!(tall(0.0, 6.0) < tall(0.0, 12.0) && tall(0.0, 12.0) < tall(0.0, 25.0));
}

#[test]
fn the_same_numbers_give_the_same_person() {
    let (a, b) = (person(&look()), person(&look()));
    for (a, b) in a.parts.iter().zip(&b.parts) {
        assert_eq!(a.mesh, b.mesh);
        assert_eq!(a.weights, b.weights);
    }
}

#[test]
fn face_shapes_move_what_they_should() {
    let who = person(&look());
    let face = who.parts.iter().find(|p| p.name == "face").unwrap();
    let names: Vec<&str> = face.shapes.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(names, FACE);
    let at = |n: &str| who.joints.iter().find(|j| j.name == n).unwrap().at;
    let moved = |name: &str| {
        let by = &face.shapes.iter().find(|s| s.0 == name).unwrap().1;
        let far = |k: &usize| glam::Vec3::from_array(by[*k]).length();
        let most = (0..by.len())
            .max_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap();
        (face.mesh.positions[most], by[most])
    };
    let (p, by) = moved("blink_l");
    assert!(
        p[0] > 0.01 && by[1] < -0.002,
        "the left lid comes down: {p:?} {by:?}"
    );
    let (p, by) = moved("open");
    assert!(
        p[1] < at("head").y + 0.02 && by[1] < -0.005,
        "the jaw drops: {p:?} {by:?}"
    );
    let (_, by) = moved("brows_up");
    assert!(by[1] > 0.002);
}

/// Points of a part that belong to the trunk, not the arms: how far round, height, distance from
/// the middle.
fn trunk(who: &Person, name: &str) -> Vec<(usize, f64, f64)> {
    let p = who.parts.iter().find(|p| p.name == name).unwrap();
    let hips = who.joints.iter().find(|j| j.name == "hips").unwrap().at;
    let arm = |j: u8| {
        let mut at = Some(usize::from(j));
        while let Some(k) = at {
            if who.joints[k].name.starts_with("arm_") {
                return true;
            }
            at = who.joints[k].parent;
        }
        false
    };
    let points = p.mesh.positions.iter().zip(&p.weights);
    let points = points.filter(|(_, w)| w.iter().all(|w| w.1 < 0.1 || !arm(w.0)));
    let of = points.map(|(q, _)| {
        let (x, z) = (q[0] - hips.x, q[2] - hips.z);
        let turn = z.atan2(x) / std::f64::consts::TAU + 0.5;
        ((turn * 24.0) as usize % 24, q[1], x.hypot(z))
    });
    of.collect()
}

#[test]
fn trousers_stay_under_the_top_and_cloth_has_threads() {
    for (sex, weight, age) in [(0.0, 0.0, 30.0), (1.0, 0.9, 50.0), (0.5, -0.8, 9.0)] {
        for top in [Top::Tshirt, Top::Shirt, Top::Sweater, Top::Jacket] {
            let who = person(&Look {
                sex,
                weight,
                age,
                top,
                ..look()
            });
            let (over, under) = (trunk(&who, "top"), trunk(&who, "bottom"));
            let hem = over.iter().map(|p| p.1).fold(f64::MAX, f64::min);
            for k in 0..24 {
                let far = |of: &[(usize, f64, f64)], lo: f64, hi: f64| {
                    let of = of.iter().filter(|p| p.0 == k && p.1 > lo && p.1 < hi);
                    of.map(|p| p.2).fold(0.0, f64::max)
                };
                let (a, b) = (hem + 0.012, hem + 0.04);
                let (outer, inner) = (far(&over, a - 0.008, b + 0.008), far(&under, a, b));
                assert!(
                    outer > inner,
                    "{top:?} {sex} {k}: {inner} pokes out of {outer}"
                );
            }
            for name in ["top", "bottom"] {
                let p = who.parts.iter().find(|p| p.name == name).unwrap();
                assert!(matches!(p.surface, engine3d_people::Surface::Cloth(_)));
                // No face runs back across the whole picture where the ends of it meet.
                let wide = p.mesh.faces.iter().map(|f| {
                    let u = f.uvs.iter().map(|u| u[0]);
                    u.clone().fold(f32::MIN, f32::max) - u.fold(f32::MAX, f32::min)
                });
                assert!(wide.fold(0.0, f32::max) < 4.0);
            }
        }
    }
}

#[test]
fn shoes_go_round_every_foot() {
    let kinds = [Shoes::Sneakers, Shoes::Boots, Shoes::Formal, Shoes::Sandals];
    for (k, (sex, age, weight)) in [
        (0.0, 30.0, 0.0),
        (1.0, 45.0, 1.0),
        (0.5, 4.0, 0.3),
        (0.0, 90.0, -1.0),
    ]
    .into_iter()
    .enumerate()
    {
        for shoes in kinds {
            let who = person(&Look {
                sex,
                age,
                weight,
                shoes,
                bottom: Bottom::Shorts,
                seed: k as u64,
                ..look()
            });
            let what = format!("{shoes:?} at {age}");
            let of = |n: &str| who.parts.iter().find(|p| p.name == n).unwrap();
            let at = |n: &str| who.joints.iter().find(|j| j.name == n).unwrap().at;
            let shoe = &of("shoes").mesh;
            let ends = |side: f64, k: usize| {
                let on = shoe.positions.iter().filter(|p| p[0] * side > 0.0);
                on.fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                    (lo.min(p[k]), hi.max(p[k]))
                })
            };
            // The soles stand on the floor and are as long as the foot, or a little longer.
            for side in [1.0, -1.0] {
                assert!(ends(side, 1).0.abs() < 0.002, "{what}: {:?}", ends(side, 1));
                let (back, front) = ends(side, 2);
                let foot = at("toe_l").z - at("foot_l").z;
                assert!((1.6..3.2).contains(&((front - back) / foot)), "{what}");
            }
            let (l, r) = (ends(1.0, 0), ends(-1.0, 0));
            assert!((l.1 + r.0).abs() < 0.004, "{what}: {l:?} {r:?}");
            // Closed from below, with the surface to the outside.
            let down = shoe.faces.iter().filter(|f| {
                let p = |k: usize| glam::DVec3::from(shoe.positions[f.indices[k] as usize]);
                let n = (p(1) - p(0)).cross(p(2) - p(0));
                p(0).y < 0.001 && p(1).y < 0.001 && p(2).y < 0.001 && n.y > 1e-9
            });
            assert_eq!(down.count(), 0, "{what}: soles seen from inside");
            // Bare feet only in sandals, and then on the bed of the shoe.
            let skin = &of("skin").mesh.positions;
            let low = skin.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
            if shoes == Shoes::Sandals {
                assert!((0.008..0.022).contains(&low), "{what}: {low}");
            } else {
                assert!(low > 0.022, "{what}: {low}");
            }
        }
    }
}

#[test]
fn people_are_as_tall_as_people_of_their_age() {
    let mean = |age: f64, sex: f64| {
        let all = (0..12).map(|seed| {
            let who = person(&Look {
                age,
                sex,
                seed,
                shoes: Shoes::Barefoot,
                hair: HairStyle::Bald,
                ..look()
            });
            top_of(&who)
        });
        all.sum::<f64>() / 12.0
    };
    // Growth charts and surveys, metres.
    for (age, sex, tall) in [
        (4.0, 0.0, 1.02),
        (8.0, 1.0, 1.28),
        (13.0, 0.0, 1.56),
        (20.0, 0.0, 1.64),
        (36.0, 0.0, 1.64),
        (20.0, 1.0, 1.77),
        (50.0, 1.0, 1.77),
        (80.0, 0.0, 1.615),
    ] {
        let is = mean(age, sex);
        assert!((is - tall).abs() < 0.03, "{age} {sex}: {is}, not {tall}");
    }
}

#[test]
fn a_bob_is_cut_even() {
    for seed in 0..4 {
        let who = person(&Look { seed, ..look() });
        let neck = who.joints.iter().find(|j| j.name == "neck").unwrap().at.y;
        let hair = who.parts.iter().find(|p| p.name == "hair").unwrap();
        let low = hair.mesh.positions.iter().map(|p| p[1]);
        let low = low.fold(f64::MAX, f64::min);
        assert!((low - neck - 0.03).abs() < 0.02, "{seed}: {low} {neck}");
    }
}
