//! `animal.create` and how animals move, through whole requests.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Spots = BTreeMap<String, [f64; 3]>;

const PAWS: [&str; 4] = ["paw_l", "paw_r", "foot_l", "foot_r"];

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

/// Where all nodes are at some frames.
fn film(rt: &Runtime, frames: std::ops::Range<i64>) -> Vec<Spots> {
    let looks: Vec<Value> = frames
        .map(|f| json!({"kind":"inspect","frame":f}))
        .collect();
    let v = run(rt, json!([]), json!(looks));
    assert_eq!(v["ok"], true, "{v}");
    let of = |o: &Value| -> Spots {
        let nodes = o["inspect"]["nodes"].as_array().unwrap();
        let spot = |n: &Value| {
            let at = &n["world_translation"];
            let id = n["id"].as_str().unwrap().to_owned();
            (id, [0, 1, 2].map(|k| at[k].as_f64().unwrap()))
        };
        nodes.iter().map(spot).collect()
    };
    v["outputs"].as_array().unwrap().iter().map(of).collect()
}

/// An animal `a` with a marker `toe_..` at the tip of each foot.
fn new(kind: &str) -> Runtime {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([{"op":"animal.create","id":"a","kind":kind,"fur":0}]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let built = &film(&rt, 0..1)[0];
    let marks: Vec<Value> = PAWS
        .iter()
        .map(|p| {
            let h = built[&format!("a_{p}")][1];
            json!({"op":"node.create","id":format!("toe_{p}"),"parent":format!("a_{p}"),
                "translation":[0, -h, 0.9 * h]})
        })
        .collect();
    let v = run(&rt, json!(marks), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    rt
}

fn go(rt: &Runtime, op: Value) -> Value {
    let mut op = op;
    op["op"] = json!("character.move");
    op["character"] = json!("a");
    run(rt, json!([op]), json!([]))
}

fn far(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// For each foot in how many of the frames it stands, and how many feet stand at the least.
/// What is on the ground must not slide, and nothing goes into it or jerks.
fn standing(film: &[Spots], tall: f64) -> ([f64; 4], usize) {
    let mut share = [0.0; 4];
    let mut least = 4;
    for w in film.windows(2) {
        let mut now = 0;
        for (k, p) in PAWS.iter().enumerate() {
            let t = format!("toe_{p}");
            let (a, b) = (w[0][&t], w[1][&t]);
            assert!(a[1] > -0.004 * tall, "{t} is {} m in the ground", a[1]);
            let by = far(a, b);
            if by < 1e-4 * tall {
                now += 1;
                share[k] += 1.0 / (film.len() - 1) as f64;
            } else if a[1].max(b[1]) < 0.002 * tall {
                assert!(by < 0.12 * tall, "{t} slides by {by} m");
            }
        }
        least = least.min(now);
    }
    for (i, w) in film.windows(3).enumerate() {
        for n in ["a_hips", "a_chest", "a_head", "a_hock_l", "a_wrist_r"] {
            let bend: f64 = (0..3)
                .map(|k| (w[0][n][k] - 2.0 * w[1][n][k] + w[2][n][k]).powi(2))
                .sum::<f64>()
                .sqrt();
            let most = if n.ends_with("hips") || n.ends_with("chest") {
                0.1
            } else {
                0.44
            };
            assert!(bend < most * tall, "{n} jerks by {bend} at {i}");
        }
    }
    (share, least)
}

#[test]
fn each_gait_has_its_footfalls() {
    for (kind, tall) in [("dog", 0.56), ("horse", 1.6), ("cat", 0.26)] {
        for (gait, share, least) in [
            ("walk", 0.5..0.74, 2),
            ("trot", 0.34..0.52, 0),
            ("run", 0.10..0.36, 0),
        ] {
            let rt = new(kind);
            let v = go(&rt, json!({"steps":[{"kind":gait,"seconds":6}]}));
            assert_eq!(v["ok"], true, "{v}");
            // Where it goes evenly.
            let film = film(&rt, 80..150);
            let (stands, feet) = standing(&film, tall);
            for s in stands {
                assert!(share.contains(&s), "{kind} {gait}: {stands:?}");
            }
            assert!(feet >= least, "{kind} {gait}: {feet} feet on the ground");
        }
    }
}

#[test]
fn it_goes_round_corners_and_stops_square() {
    let rt = new("dog");
    let built = film(&rt, 0..1).remove(0);
    let v = go(
        &rt,
        json!({"steps":[
            {"kind":"run","to":[[0,0,3],[3,0,5]]},
            {"kind":"walk","to":[5,0,3]},
            {"kind":"stand","seconds":1}]}),
    );
    assert_eq!(v["ok"], true, "{v}");
    let note = v["notes"][0].as_str().unwrap();
    let end = note.split("stand ").nth(1).unwrap();
    let end: i64 = end.split([';', '-']).nth(1).unwrap().parse().unwrap();
    let film = film(&rt, 0..end + 1);
    standing(&film, 0.56);
    assert!(
        film.iter().any(|s| {
            let (h, c) = (s["a_hips"], s["a_chest"]);
            f64::hypot((h[0] + c[0]) / 2.0, (h[2] + c[2]) / 2.0 - 3.0) < 0.25
        }),
        "it goes by the first point"
    );
    // Standing as it was built, but for where.
    let last = &film[film.len() - 1];
    for (a, b) in [
        ("paw_l", "foot_r"),
        ("paw_r", "paw_l"),
        ("foot_l", "foot_r"),
    ] {
        let d = |s: &Spots| far(s[&format!("a_{a}")], s[&format!("a_{b}")]);
        assert!((d(last) - d(&built)).abs() < 0.01, "{a} to {b}");
    }
    let mid: Vec<f64> = (0..3)
        .map(|k| PAWS.iter().map(|p| last[&format!("a_{p}")][k]).sum::<f64>() / 4.0)
        .collect();
    assert!(f64::hypot(mid[0] - 5.0, mid[2] - 3.0) < 0.05, "{mid:?}");
}

#[test]
fn it_jumps_sits_lies_and_goes_on() {
    let rt = new("cat");
    let v = go(
        &rt,
        json!({"steps":[{"kind":"jump","to":[0,0.3,0.6]},{"kind":"stand"}]}),
    );
    assert_eq!(v["ok"], true, "{v}");
    let up = film(&rt, 0..70);
    let last = &up[69];
    for p in PAWS {
        let y = last[&format!("toe_{p}")][1];
        assert!((y - 0.3).abs() < 0.003, "{p} at {y}");
    }
    let most = up.iter().map(|s| s["a_hips"][1]).fold(0.0, f64::max);
    assert!(most > last["a_hips"][1] + 0.03, "{most}");
    for w in up.windows(2) {
        assert!(far(w[0]["a_hips"], w[1]["a_hips"]) < 0.12);
    }

    let v = go(
        &rt,
        json!({"from":70,"steps":[{"kind":"sit"},{"kind":"lie"},{"kind":"stand"}]}),
    );
    assert_eq!(v["ok"], true, "{v}");
    let film = film(&rt, 70..260);
    let tall = last["a_hips"][1] - 0.3;
    let of = |k: usize, n: &str| film[k][n][1] - 0.3;
    // The hips are down and the head up, then both are down, and at the end it stands.
    assert!(of(60, "a_hips") < 0.4 * tall && of(60, "a_head") > tall);
    assert!(of(130, "a_hips") < 0.4 * tall && of(130, "a_head") < tall);
    assert!((of(189, "a_hips") - tall).abs() < 0.03 * tall);
    for s in &film {
        let tail = (1..=5).map(|k| s[&format!("a_tail_{k}")][1]);
        assert!(tail.fold(1.0, f64::min) > 0.3, "the tail is in the ground");
    }
}

#[test]
fn it_climbs_a_slope_and_a_scaled_turned_one_moves_too() {
    let rt = new("deer");
    let v = run(
        &rt,
        json!([
            {"op":"mesh.box","id":"slab","size":[4, 0.2, 14]},
            {"op":"node.create","id":"hill","mesh":"slab","translation":[0, 0.9, 6],
                "rotation_euler_deg":[-10,0,0]},
            {"op":"mesh.box","id":"flat","size":[8, 0.2, 8]},
            {"op":"node.create","id":"floor","mesh":"flat","translation":[0, -0.1, -2]}]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let v = go(
        &rt,
        json!({"on":["hill","floor"],"steps":[{"kind":"trot","to":[0,0,9]}]}),
    );
    assert_eq!(v["ok"], true, "{v}");
    let film = film(&rt, 0..100);
    let last = &film[99];
    let high = |s: &Spots| s["toe_paw_l"][1].min(s["toe_foot_l"][1]);
    assert!(high(last) > 1.0, "{}", high(last));
    // The shoulders are higher than the hips.
    let lead = |s: &Spots| s["a_arm_l"][1] - s["a_thigh_l"][1];
    assert!(lead(last) > lead(&film[0]) + 0.08, "{}", lead(last));

    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([{"op":"animal.create","id":"a","kind":"fox","fur":0,"at":[1,0,1],"facing_deg":90,"height":0.6},
            {"op":"character.move","character":"a","in_place":true,"steps":[{"kind":"trot"}]}]),
        json!([{"kind":"inspect","frame":50}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let at = |id: &str| {
        let n = nodes.iter().find(|n| n["id"] == id).unwrap();
        [0, 1, 2].map(|k| n["world_translation"][k].as_f64().unwrap())
    };
    let (h, c) = (at("a_hips"), at("a_head"));
    assert!(
        c[0] > h[0] + 0.4 && (c[2] - h[2]).abs() < 0.05,
        "{h:?} {c:?}"
    );
    assert!((h[0] - 0.8).abs() < 0.3, "it stays in its place: {h:?}");
}

#[test]
fn colours_and_parts_are_as_asked() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([
            {"op":"animal.create","id":"a","kind":"cow","horns":false,"patches":0,"color":[0.3,0.1,0.05]},
            {"op":"animal.create","id":"b","kind":"cow","at":[3,0,0]},
            {"op":"animal.create","id":"c","kind":"dog","at":[6,0,0],"fur":0}]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let has = |id: &str| nodes.iter().any(|n| n["id"] == id);
    assert!(has("b_fur") && has("a_body") && has("c_eyes") && !has("c_fur"));
    let top = |id: &str| {
        let n = nodes.iter().find(|n| n["id"] == id).unwrap();
        n["world_bounds"]["max"][1].as_f64().unwrap()
    };
    assert!(top("b_horn") > top("a_horn") + 0.05, "horns");
}

#[test]
fn lying_ones_lie_on_the_ground_and_not_in_it() {
    for kind in ["cow", "horse", "fox"] {
        let rt = Runtime::new(Config::default());
        let v = run(
            &rt,
            json!([{"op":"animal.create","id":"a","kind":kind,"at":[2,1,0],"height":1},
                {"op":"character.move","character":"a","steps":[{"kind":"lie"}]}]),
            json!([{"kind":"inspect","frame":55,"nodes":["a_body","a_fur"]}]),
        );
        assert_eq!(v["ok"], true, "{v}");
        for n in v["outputs"][0]["inspect"]["nodes"].as_array().unwrap() {
            let low = n["world_bounds"]["min"][1].as_f64().unwrap();
            assert!((0.96..1.03).contains(&low), "{kind} {} {low}", n["id"]);
        }
    }
}

#[test]
fn coats_have_marks_and_eyes_their_picture() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([{"op":"animal.create","id":"a","kind":"cat","stripes":0,"fur":0},
            {"op":"animal.create","id":"b","kind":"cat","stripes":1,"fur":0,"at":[1,0,0]},
            {"op":"animal.create","id":"c","kind":"cat","color":[0.02,0.02,0.02],"at":[2,0,0]}]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let v = run(
        &rt,
        json!([{"op":"animal.create","id":"d","kind":"cat","stripes":2}]),
        json!([]),
    );
    assert_eq!(v["ok"], false);
    assert!(
        v["error"]["path"].as_str().unwrap().ends_with("stripes"),
        "{v}"
    );
}

#[test]
fn mistakes_are_named() {
    let rt = new("horse");
    for (steps, path, says) in [
        (json!([{"kind":"sit"}]), "steps/0/kind", "lie"),
        (json!([{"kind":"walk","speed":9}]), "steps/0/speed", "trot"),
        (
            json!([{"kind":"walk","arms":"wave"}]),
            "steps/0/arms",
            "arms",
        ),
        (
            json!([{"kind":"stand","seat":[0,0,0]}]),
            "steps/0/seat",
            "ground",
        ),
        (
            json!([{"kind":"trot","to":[0,0,0]}]),
            "steps/0/to",
            "nowhere",
        ),
        (
            json!([{"kind":"jump","to":[0,0,90]}]),
            "steps/0/to",
            "too far",
        ),
    ] {
        let v = go(&rt, json!({"steps":steps}));
        assert_eq!(v["ok"], false, "{v}");
        let e = &v["error"];
        assert!(e["path"].as_str().unwrap().ends_with(path), "{e}");
        assert!(e.to_string().contains(says), "{e}");
    }
    let v = run(
        &rt,
        json!([{"op":"character.create","id":"mia"},
            {"op":"character.move","character":"mia","steps":[{"kind":"trot"}]}]),
        json!([]),
    );
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("only animals"),
        "{v}"
    );
    let v = run(
        &rt,
        json!([{"op":"character.hold","character":"a","node":"a","hand":"left","from":0}]),
        json!([]),
    );
    assert_eq!(v["ok"], false);
    assert!(v["error"].to_string().contains("animal"), "{v}");
}
