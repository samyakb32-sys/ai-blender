//! `character.hold`: hands that take things, carry them and put them down.

use engine3d_runtime::{Config, Runtime};
use glam::{DQuat, DVec3};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn good(rt: &Runtime, ops: Value) -> Value {
    let v = run(rt, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    v
}

type Spot = (DVec3, DQuat);

fn film(rt: &Runtime, ids: &[&str], frames: std::ops::RangeInclusive<i64>) -> Vec<Vec<Spot>> {
    let looks: Vec<Value> = frames
        .map(|f| json!({"kind":"inspect","nodes":ids,"frame":f}))
        .collect();
    let v = run(rt, json!([]), json!(looks));
    assert_eq!(v["ok"], true, "{v}");
    let of = |o: &Value, j: &&str| {
        let nodes = o["inspect"]["nodes"].as_array().unwrap();
        let n = nodes.iter().find(|n| n["id"] == **j).unwrap();
        let at = |k: &str, i: usize| n[k][i].as_f64().unwrap();
        let t = [0, 1, 2].map(|i| at("world_translation", i));
        let q = [0, 1, 2, 3].map(|i| at("world_rotation", i));
        (DVec3::from_array(t), DQuat::from_array(q))
    };
    let all = v["outputs"].as_array().unwrap();
    all.iter()
        .map(|o| ids.iter().map(|j| of(o, j)).collect())
        .collect()
}

fn person(id: &str, height: f64) -> Value {
    json!({"op":"character.create","id":id,"hair":"bald","seed":4,"age":30,"sex":"female","height":height})
}

fn cup(at: [f64; 3]) -> [Value; 2] {
    [
        json!({"op":"mesh.cylinder","id":"cup_m","radius":0.04,"height":0.12}),
        json!({"op":"node.create","id":"cup","mesh":"cup_m","translation":at}),
    ]
}

/// Where a thing is, seen from the hand.
fn seen(hand: &Spot, thing: &Spot) -> Spot {
    let back = hand.1.inverse();
    (back * (thing.0 - hand.0), back * thing.1)
}

#[test]
fn takes_carries_and_puts_down() {
    let rt = Runtime::new(Config::default());
    let [m, n] = cup([-0.15, 0.81, 0.45]);
    let v = good(
        &rt,
        json!([person("mia", 1.7), m, n,
            {"op":"character.move","character":"mia","steps":[
                {"kind":"stand","seconds":2},{"kind":"walk","to":[0,0,3]},{"kind":"stand","seconds":3}]},
            {"op":"character.hold","character":"mia","node":"cup","from":30,"to":200,"put":[-0.1,0.9,3.4]}
        ]),
    );
    assert_eq!(v["warnings"], json!([]), "{v}");
    let ids = [
        "cup",
        "mia_hand_r",
        "mia_index_3_r",
        "mia_ring_3_r",
        "mia_thumb_3_r",
        "mia_foot_l",
        "mia_foot_r",
        "mia_head",
    ];
    let f = film(&rt, &ids, 0..=240);
    // Nothing happens to it before it is taken, nor after it was put down.
    for (k, now) in f.iter().enumerate().take(31) {
        assert!(
            now[0].0.distance(DVec3::new(-0.15, 0.81, 0.45)) < 1e-6,
            "{k}"
        );
    }
    for (k, now) in f.iter().enumerate().skip(200) {
        assert!(
            now[0].0.distance(DVec3::new(-0.1, 0.96, 3.4)) < 1e-4,
            "{k}: {:?}",
            now[0].0
        );
    }
    // In between it is fixed in the hand and stays upright.
    let held = seen(&f[30][1], &f[30][0]);
    for (k, at) in f.iter().enumerate().take(201).skip(30) {
        let now = seen(&at[1], &at[0]);
        assert!(
            now.0.distance(held.0) < 2e-3,
            "{k}: {:?} {:?}",
            now.0,
            held.0
        );
        assert!(now.1.angle_between(held.1) < 0.01, "{k}");
        assert!((at[0].1 * DVec3::Y).y > 0.9999, "{k}");
    }
    // Fingers lie around it: near the side, not in it.
    for (j, name) in ids.iter().enumerate().take(5).skip(2) {
        let d = f[60][j].0 - f[60][0].0;
        let far = d.x.hypot(d.z);
        assert!((0.04..0.075).contains(&far), "{name}: {far}");
    }
    // The thumb is on the other side of the finger.
    let from = |j: usize| (f[60][j].0 - f[60][0].0) * DVec3::new(1.0, 0.0, 1.0);
    assert!(from(2).normalize().dot(from(4).normalize()) < 0.5);
    // Reaching out does not move the feet.
    for k in 0..=50 {
        for j in [5, 6] {
            assert!(f[k][j].0.distance(f[0][j].0) < 2e-3, "{k}");
        }
    }
    // Carried in front, and the hand is let go at the end.
    let d = f[100][0].0 - f[100][7].0;
    assert!(d.z > 0.1 && d.y < -0.2, "{d}");
    assert!(f[225][1].0.distance(f[225][0].0) > 0.3);
}

#[test]
fn lifts_a_box_off_the_floor_with_both_hands() {
    for height in [1.1, 1.75, 2.1] {
        let rt = Runtime::new(Config::default());
        let s = height / 1.75;
        let at = [0.0, 0.14 * s, 0.4 * s];
        let v = good(
            &rt,
            json!([person("mia", height),
                {"op":"mesh.box","id":"b_m","size":[0.36*s,0.28*s,0.24*s]},
                {"op":"node.create","id":"b","mesh":"b_m","translation":at},
                {"op":"character.hold","character":"mia","node":"b","hand":"both","from":30}]),
        );
        assert_eq!(v["warnings"], json!([]), "{height}: {v}");
        let f = film(
            &rt,
            &["b", "mia_hand_l", "mia_hand_r", "mia_foot_l", "mia_hips"],
            0..=60,
        );
        for (k, now) in f.iter().enumerate().skip(30) {
            let l = now[1].0 - now[0].0;
            let r = now[2].0 - now[0].0;
            for (x, name) in [(l.x, "left"), (-r.x, "right")] {
                let gap = x - 0.18 * s;
                assert!((0.0..0.04 * s).contains(&gap), "{height} {k} {name}: {gap}");
            }
        }
        assert!(f[30][0].0.distance(DVec3::from_array(at)) < 1e-6);
        assert!(f[60][0].0.y > 0.5 * height, "{}", f[60][0].0);
        // The knees gave way, then stand straight again; the foot stayed.
        assert!(f[30][4].0.y < f[0][4].0.y - 0.08 * s);
        assert!((f[60][4].0.y - f[0][4].0.y).abs() < 1e-3);
        assert!(f.iter().all(|k| k[3].0.distance(f[0][3].0) < 3e-3 * s));
    }
}

#[test]
fn what_is_far_away_is_simply_in_the_hand() {
    let rt = Runtime::new(Config::default());
    let [m, n] = cup([5.0, 1.0, 5.0]);
    let v = good(
        &rt,
        json!([person("mia", 1.7), m, n,
            {"op":"mesh.cylinder","id":"stick_m","radius":0.015,"height":0.9},
            {"op":"node.create","id":"stick","mesh":"stick_m"},
            {"op":"character.move","character":"mia","steps":[{"kind":"walk","to":[0,0,2]}]},
            {"op":"character.hold","character":"mia","node":"cup","carry":"up","hand":"left"},
            {"op":"character.hold","character":"mia","node":"stick","carry":"side","grip":[0,0.4,0]}]),
    );
    assert!(
        v["warnings"][0].as_str().unwrap().contains("out of reach"),
        "{v}"
    );
    let f = film(
        &rt,
        &["cup", "stick", "mia_head", "mia_hand_l", "mia_hand_r"],
        0..=40,
    );
    for (k, f) in f.iter().enumerate() {
        assert!(f[0].0.y > f[2].0.y, "{k}: not overhead");
        assert!(f[0].0.distance(f[3].0) < 0.15, "{k}");
        let grip = f[1].0 + f[1].1 * DVec3::Y * 0.4;
        assert!(
            grip.distance(f[4].0) < 0.12,
            "{k}: {}",
            grip.distance(f[4].0)
        );
    }
    // The other hand went on swinging with the stick.
    let swing = f.iter().map(|f| f[4].0.z - f[2].0.z);
    let (lo, hi) = swing.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    assert!(hi - lo > 0.15, "{lo} {hi}");
}

#[test]
fn from_one_hand_to_another() {
    let rt = Runtime::new(Config::default());
    let [m, n] = cup([-0.15, 0.95, 0.4]);
    good(
        &rt,
        json!([person("a", 1.7), person("b", 1.7), m, n,
            {"op":"node.update","id":"b","translation":[0,0,1.0],"rotation_euler_deg":[0,180,0]},
            {"op":"character.hold","character":"a","node":"cup","from":30},
            {"op":"character.hold","character":"b","node":"cup","from":90}]),
    );
    let f = film(&rt, &["cup", "a_hand_r", "b_hand_r"], 0..=130);
    assert!(f[60][0].0.distance(f[60][1].0) < 0.16);
    assert!(f[120][0].0.distance(f[120][2].0) < 0.16);
    for w in f.windows(2) {
        assert!(w[0][0].0.distance(w[1][0].0) < 0.06);
    }
}

#[test]
fn mistakes_are_named() {
    let rt = Runtime::new(Config::default());
    let [m, n] = cup([0.0, 1.0, 0.4]);
    good(
        &rt,
        json!([person("mia", 1.7), person("leo", 1.2), m, n, {"op":"node.create","id":"nothing"}]),
    );
    for (op, path) in [
        (json!({"node":"cup","to":100}), "/ops/0/to"),
        (json!({"node":"cup","put":[0,1,0.4]}), "/ops/0/put"),
        (json!({"node":"cup","to":20,"put":[0,1,0.4]}), "/ops/0/to"),
        (json!({"node":"cup","to":100,"put":[0,1,4]}), "/ops/0/put"),
        (
            json!({"node":"cup","to":100,"put":[0,1e300,4]}),
            "/ops/0/put",
        ),
        (json!({"node":"none"}), "/ops/0/node"),
        (json!({"node":"nothing"}), "/ops/0/node"),
        (json!({"node":"leo"}), "/ops/0/node"),
        (json!({"node":"mia_head"}), "/ops/0/node"),
        (json!({"node":"cup","from":9999999}), "/ops/0/from"),
        (
            json!({"node":"cup","joints":{"right_hand":"cup"}}),
            "/ops/0/joints/right_hand",
        ),
    ] {
        let mut full = json!({"op":"character.hold","character":"mia"});
        for (k, v) in op.as_object().unwrap() {
            full[k] = v.clone();
        }
        let v = run(&rt, json!([full]), json!([]));
        assert_eq!(v["error"]["path"], path, "{v}");
    }
}

fn table(top: f64) -> [Value; 2] {
    [
        json!({"op":"mesh.box","id":"table_m","size":[1.2,0.04,0.8]}),
        json!({"op":"node.create","id":"table","mesh":"table_m","translation":[0,top-0.02,0.62]}),
    ]
}

fn sits(seconds: f64) -> Value {
    json!({"op":"character.move","character":"mia","steps":[
        {"kind":"sit","seat":[0,0.45,-0.05],"seconds":seconds}]})
}

#[test]
fn who_sits_at_a_table_has_the_hands_on_it() {
    let hands = ["mia_hand_l", "mia_hand_r", "mia_elbow_l", "mia_elbow_r"];
    let rt = Runtime::new(Config::default());
    good(&rt, json!([person("mia", 1.7), sits(3.0)]));
    let lap = film(&rt, &hands, 80..=80);
    assert!(lap[0][0].0.y < 0.74, "{:?}", lap[0]);
    let rt = Runtime::new(Config::default());
    let [m, n] = table(0.74);
    good(&rt, json!([person("mia", 1.7), m, n, sits(3.0)]));
    let f = film(&rt, &hands, 0..=80);
    for spot in &f[80] {
        let over = spot.0.z > 0.22;
        assert!(!over || (0.75..0.9).contains(&spot.0.y), "{:?}", f[80]);
    }
    assert!(f[80][..2].iter().all(|h| h.0.z > 0.22), "{:?}", f[80]);
    for w in f.windows(2) {
        let most = (0..4)
            .map(|k| w[0][k].0.distance(w[1][k].0))
            .fold(0.0, f64::max);
        assert!(most < 0.09, "{most}");
    }
}

#[test]
fn sips_at_a_table_and_puts_the_cup_back() {
    let rt = Runtime::new(Config::default());
    let [m, n] = table(0.74);
    let [cm, cn] = cup([-0.15, 0.8, 0.42]);
    let v = good(
        &rt,
        json!([person("mia", 1.7), m, n, cm, cn, sits(8.0),
            {"op":"character.hold","character":"mia","node":"cup","from":60,"to":200,"put":[-0.15,0.74,0.42],
             "bring":[{"at":"mouth","from":100,"to":115},{"at":"mouth","from":150,"to":155,"tilt_deg":60}]}]),
    );
    assert_eq!(v["warnings"], json!([]), "{v}");
    let ids = ["cup", "mia_head", "mia_hand_r", "mia_hand_l", "mia_elbow_r"];
    let f = film(&rt, &ids, 60..=230);
    let at = |k: usize| &f[k - 60];
    let up = |k: usize| (at(k)[0].1 * DVec3::Y).y;
    let far = |k: usize| at(k)[0].0.distance(at(k)[1].0);
    for k in [100, 108, 115, 150, 155] {
        assert!(far(k) < 0.24, "{k}: {}", far(k));
        // In front of the face.
        assert!(at(k)[0].0.z > at(k)[1].0.z + 0.08, "{k}");
    }
    assert!((up(108) - 30f64.to_radians().cos()).abs() < 1e-3);
    assert!((up(152) - 60f64.to_radians().cos()).abs() < 1e-3);
    for k in [80, 180, 230] {
        assert!(up(k) > 0.999, "{k}: {}", up(k));
        assert!(far(k) > 0.3, "{k}: {}", far(k));
    }
    assert!(at(230)[0].0.distance(DVec3::new(-0.15, 0.8, 0.42)) < 1e-3);
    for (k, now) in f.iter().enumerate() {
        // Neither the cup nor the arms go into the table.
        assert!(now[0].0.y > 0.799, "{k}: {}", now[0].0);
        for spot in &now[2..] {
            assert!(spot.0.z < 0.22 || spot.0.y > 0.75, "{k}: {:?}", now);
        }
    }
    for w in f.windows(2) {
        assert!(w[0][0].0.distance(w[1][0].0) < 0.06);
    }
}

#[test]
fn a_phone_stays_at_the_ear_on_the_way() {
    for (hand, side) in [("right", -1.0), ("left", 1.0)] {
        let rt = Runtime::new(Config::default());
        good(
            &rt,
            json!([person("mia", 1.7),
                {"op":"mesh.box","id":"phone_m","size":[0.07,0.008,0.15]},
                {"op":"node.create","id":"phone","mesh":"phone_m","translation":[0,1,5]},
                {"op":"character.move","character":"mia","steps":[{"kind":"walk","to":[0,0,3]}]},
                {"op":"character.hold","character":"mia","node":"phone","hand":hand,"carry":"ear"}]),
        );
        let f = film(
            &rt,
            &["phone", "mia_head", &format!("mia_hand_{}", &hand[..1])],
            0..=60,
        );
        for (k, now) in f.iter().enumerate() {
            let own = seen(&now[1], &now[0]).0;
            let off = now[0].0 - now[1].0;
            assert!((0.06..0.16).contains(&(off.x * side)), "{hand} {k}: {off}");
            assert!(own.length() < 0.2, "{hand} {k}: {own}");
            assert!(now[2].0.distance(now[0].0) < 0.17, "{hand} {k}");
            // Upright, its flat side to the head.
            assert!((now[0].1 * DVec3::Y).x.abs() > 0.9, "{hand} {k}");
        }
    }
}

#[test]
fn a_bite_in_a_scene_without_other_motion_is_seen_to_its_end() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([person("mia", 1.7),
            {"op":"mesh.sphere","id":"apple_m","radius":0.038},
            {"op":"node.create","id":"apple","mesh":"apple_m","translation":[-0.12,1.0,0.35]},
            {"op":"character.hold","character":"mia","node":"apple","from":10,
             "bring":[{"at":"mouth","from":50,"to":60,"tilt_deg":0}]}]),
    );
    let f = film(&rt, &["apple", "mia_head", "mia_hand_r"], 40..=100);
    let far = |k: usize| f[k - 40][0].0.distance(f[k - 40][1].0);
    assert!(far(55) < 0.2, "{}", far(55));
    assert!(far(100) > 0.3, "{}", far(100));
    // The hand comes from below.
    assert!(f[15][2].0.y < f[15][0].0.y - 0.02, "{:?}", f[15]);
}

#[test]
fn wrong_sips_are_named() {
    let rt = Runtime::new(Config::default());
    let [m, n] = cup([0.0, 1.0, 0.4]);
    good(&rt, json!([person("mia", 1.7), m, n]));
    let at = |at: &str, from: i64, to: i64| json!({"at":at,"from":from,"to":to});
    for (op, path) in [
        (json!({"bring":[at("mouth", 5, 40)]}), "bring/0/from"),
        (json!({"bring":[at("mouth", 40, 30)]}), "bring/0/to"),
        (json!({"bring":[at("mouth", 40, i64::MAX)]}), "from"),
        (
            json!({"bring":[at("mouth", 40, 50), at("mouth", 60, 70)]}),
            "bring/1/from",
        ),
        (
            json!({"bring":[at("mouth", 40, 90)],"to":100,"put":[0,1,0.4]}),
            "bring/0/to",
        ),
        (json!({"bring":[at("ear", 40, 50)],"hand":"both"}), "hand"),
        (
            json!({"bring":[at("ear", 40, 50)],"carry":"mouth"}),
            "bring",
        ),
        (
            json!({"bring":[{"at":"mouth","from":40,"to":50,"tilt_deg":200}]}),
            "bring/0/tilt_deg",
        ),
    ] {
        let mut o = json!({"op":"character.hold","character":"mia","node":"cup"});
        o.as_object_mut()
            .unwrap()
            .extend(op.as_object().unwrap().clone());
        let v = run(&rt, json!([o]), json!([]));
        assert_eq!(v["ok"], false, "{op}");
        assert_eq!(v["error"]["path"], format!("/ops/0/{path}"), "{op}: {v}");
    }
}
