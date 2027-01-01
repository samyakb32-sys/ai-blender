//! People who ride: `character.ride`.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn rt() -> Runtime {
    Runtime::new(Config::default())
}

fn apply(rt: &Runtime, v: Value) -> Value {
    serde_json::to_value(rt.apply_value(v)).unwrap()
}

fn good(rt: &Runtime, ops: Value) -> Value {
    let r = apply(rt, json!({"version": 1, "scene": "s", "ops": ops}));
    assert!(r.get("error").is_none_or(Value::is_null), "{}", r["error"]);
    r
}

/// Where nodes are in a frame.
fn at(rt: &Runtime, frame: i64, nodes: &[&str]) -> Vec<[f64; 3]> {
    let r = apply(
        rt,
        json!({"version": 1, "scene": "s", "outputs":
            [{"kind": "inspect", "nodes": nodes, "frame": frame}]}),
    );
    let list = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    nodes
        .iter()
        .map(|n| {
            let one = list.iter().find(|v| v["id"] == **n).unwrap();
            let t = &one["world_translation"];
            [0, 1, 2].map(|i| t[i].as_f64().unwrap())
        })
        .collect()
}

fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn mia(at: [f64; 3]) -> Value {
    json!({"op": "character.create", "id": "mia", "at": at, "bottom": "trousers"})
}

#[test]
fn a_rider_goes_along_with_a_horse_and_its_saddle() {
    let rt = rt();
    good(
        &rt,
        json!([
            {"op": "animal.create", "id": "horse", "kind": "horse"},
            {"op": "character.move", "character": "horse",
             "steps": [{"kind": "walk", "to": [0, 0, 3]}, {"kind": "run", "to": [4, 0, 10]}]},
            mia([3.0, 0.0, 0.0]),
            {"op": "character.ride", "character": "mia", "on": "horse"}
        ]),
    );
    let s = rt.session("s").lock().unwrap().snapshot();
    for n in ["horse_saddle", "horse_bridle", "horse_reins"] {
        assert!(s.nodes.contains_key(n), "{n}");
    }
    let first = at(&rt, 0, &["mia_hips", "horse_spine"]);
    assert!(first[0][1] > 1.4, "she sits up there: {first:?}");
    let far = apart(first[0], first[1]);
    for f in (0..150).step_by(7) {
        let now = at(&rt, f, &["mia_hips", "horse_spine"]);
        let d = apart(now[0], now[1]);
        assert!((d - far).abs() < 0.01, "frame {f}: {d} against {far}");
    }
    let now = at(&rt, 140, &["mia_hips"]);
    assert!(now[0][2] > 5.0, "{now:?}");
}

#[test]
fn a_cyclist_has_the_feet_on_turning_pedals_and_the_hands_on_the_bar() {
    let rt = rt();
    good(
        &rt,
        json!([
            {"op": "model.create", "id": "bike", "kind": "bicycle"},
            {"op": "node.move", "id": "bike", "path": [[0, 0, 0], [0, 0, 6], [5, 0, 11]],
             "smooth": true, "speed": 3, "wheels": ["bike_wheel_*"]},
            mia([3.0, 0.0, 0.0]),
            {"op": "character.ride", "character": "mia", "on": "bike"}
        ]),
    );
    let s = rt.session("s").lock().unwrap().snapshot();
    assert!(!s.nodes.contains_key("bike_saddle_mesh"));
    let names = [
        "bike",
        "mia_hips",
        "mia_foot_l",
        "mia_foot_r",
        "mia_hand_l",
        "bike_steering",
    ];
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    let hand = at(&rt, 0, &names);
    let hand = apart(hand[4], hand[5]);
    for f in (0..80).step_by(3) {
        let p = at(&rt, f, &names);
        for k in 0..2 {
            low[k] = low[k].min(p[2 + k][1]);
            high[k] = high[k].max(p[2 + k][1]);
        }
        let d = apart(p[4], p[5]);
        assert!((d - hand).abs() < 0.02, "frame {f}: {d} against {hand}");
    }
    for k in 0..2 {
        let d = high[k] - low[k];
        assert!((0.25..0.45).contains(&d), "the foot goes round: {d}");
    }
}

#[test]
fn getting_on_and_off_starts_and_ends_on_the_ground() {
    let rt = rt();
    good(
        &rt,
        json!([
            {"op": "animal.create", "id": "horse", "kind": "horse"},
            {"op": "character.move", "character": "horse", "from": 80,
             "steps": [{"kind": "walk", "to": [0, 0, 3]}]},
            mia([0.9, 0.0, 0.2]),
            {"op": "character.ride", "character": "mia", "on": "horse", "from": 80, "to": 190,
             "get_on": true, "get_off": true}
        ]),
    );
    let names = ["mia_hips", "mia_foot_l", "mia_foot_r"];
    let stood = at(&rt, 0, &names);
    let up = at(&rt, 80, &names);
    assert!(up[0][1] > stood[0][1] + 0.5, "{up:?}");
    assert!(
        up[1][0] > 0.2 && up[2][0] < -0.2,
        "a leg on either side: {up:?}"
    );
    let down = at(&rt, 290, &names);
    assert!((down[0][1] - stood[0][1]).abs() < 0.05, "{down:?}");
    assert!(
        down[1][1] < 0.2 && down[2][1] < 0.2 && down[2][0] > 0.2,
        "{down:?}"
    );
    // No jolts on the way.
    let mut last = at(&rt, 0, &names);
    for f in 1..290 {
        let now = at(&rt, f, &names);
        for k in 0..3 {
            let d = apart(last[k], now[k]);
            assert!(d < 0.13, "{} jumps {d} m at frame {f}", names[k]);
        }
        last = now;
    }
}

#[test]
fn a_dragon_keeps_no_spines_under_the_saddle() {
    let rt = rt();
    let count = |rt: &Runtime| {
        let s = rt.session("s").lock().unwrap().snapshot();
        let m = s.nodes["d_horn"].mesh.clone().unwrap();
        s.meshes[&m].mesh.faces.len()
    };
    good(
        &rt,
        json!([{"op": "creature.create", "id": "d", "kind": "dragon"}, mia([4.0, 0.0, 0.0])]),
    );
    let before = count(&rt);
    good(
        &rt,
        json!([{"op": "character.ride", "character": "mia", "on": "d", "hands": "left"}]),
    );
    let now = count(&rt);
    assert!(now < before && now > before / 2, "{before} to {now}");
}

#[test]
fn what_cannot_be_is_said() {
    let rt = rt();
    good(
        &rt,
        json!([{"op": "animal.create", "id": "horse", "kind": "horse"}, mia([5.0, 0.0, 0.0])]),
    );
    let bad = |op: Value, path: &str| {
        let r = apply(&rt, json!({"version": 1, "scene": "s", "ops": [op]}));
        let e = r["error"].to_string();
        assert!(e.contains(path), "{path}: {e}");
    };
    let ride = |more: Value| {
        let mut v = json!({"op": "character.ride", "character": "mia", "on": "horse"});
        for (k, x) in more.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    bad(ride(json!({"on": "mia"})), "on");
    bad(ride(json!({"on": "nobody"})), "on");
    bad(ride(json!({"get_on": true})), "from");
    bad(ride(json!({"get_on": true, "from": 100})), "get_on");
    bad(ride(json!({"from": 10, "to": 5})), "to");
    bad(ride(json!({"tack_color": [3, 0, 0]})), "tack_color");
}
