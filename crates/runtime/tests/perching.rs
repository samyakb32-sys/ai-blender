//! Landing on things and staying there: `perch` in `character.move`.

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

/// The frame it lands in, from the notes.
fn landed(r: &Value) -> i64 {
    let notes = r["notes"].to_string();
    let rest = notes.split("lands at frame ").nth(1).expect(&notes);
    rest.split(',').next().unwrap().parse().unwrap()
}

fn branch(turn: f64) -> Value {
    json!([
        {"op": "mesh.cylinder", "id": "br", "radius": 0.02, "height": 2},
        {"op": "node.create", "id": "tree", "translation": [0, 1.6, 3],
         "rotation_euler_deg": [0, turn, 0]},
        {"op": "node.create", "id": "branch", "mesh": "br", "parent": "tree",
         "rotation_euler_deg": [0, 0, 90]},
        {"op": "creature.create", "id": "b", "kind": "bird", "height": 0.6}
    ])
}

#[test]
fn a_bird_lands_on_a_branch_closes_its_toes_and_flies_off() {
    let rt = rt();
    good(&rt, branch(0.0));
    let r = good(
        &rt,
        json!([{"op": "character.move", "character": "b", "steps": [
            {"kind": "perch", "seat": "branch", "seconds": 2},
            {"kind": "fly", "to": [[1, 3, 8]]}]}]),
    );
    let land = landed(&r);
    let toes = ["b_toe_l", "b_toe_r"];
    for f in [land + 12, land + 40, land + 58] {
        for q in at(&rt, f, &toes) {
            assert!(q[1] > 1.6 && q[1] < 1.66, "on top: {q:?} in {f}");
            assert!((q[2] - 3.0).abs() < 0.02, "over the branch: {q:?} in {f}");
        }
    }
    // The toes bend down once it sits, as they did not on the way.
    let turn = |frame: i64, n: &str| -> Vec<f64> {
        let r = apply(
            &rt,
            json!({"version": 1, "scene": "s", "outputs":
                [{"kind": "inspect", "nodes": [n], "frame": frame}]}),
        );
        let q = &r["outputs"][0]["inspect"]["nodes"][0]["world_rotation"];
        (0..4).map(|i| q[i].as_f64().unwrap()).collect()
    };
    let bent = |frame: i64| {
        let (a, b) = (turn(frame, "b_toe_l"), turn(frame, "b_grip_1_l"));
        let dot: f64 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
        2.0 * dot.abs().min(1.0).acos().to_degrees()
    };
    assert!(bent(land + 30) > 40.0, "{}", bent(land + 30));
    // And up again.
    let far = at(&rt, land + 200, &["b_hips"]);
    assert!(far[0][1] > 2.8 && far[0][2] > 7.0, "{far:?}");
    // No leaps anywhere.
    let mut was = at(&rt, 0, &["b_head"])[0];
    let mut step = 0.0;
    for f in 1..land + 100 {
        let now = at(&rt, f, &["b_head"])[0];
        let d = apart(was, now);
        assert!((d - step).abs() < 0.05, "frame {f}: {step} then {d}");
        (was, step) = (now, d);
    }
}

#[test]
fn it_sits_across_whatever_way_the_branch_goes() {
    let rt = rt();
    good(&rt, branch(50.0));
    let r = good(
        &rt,
        json!([{"op": "character.move", "character": "b",
                "steps": [{"kind": "perch", "seat": "branch"}]}]),
    );
    let t = at(&rt, landed(&r) + 30, &["b_toe_l", "b_toe_r"]);
    let d = [t[0][0] - t[1][0], t[0][2] - t[1][2]];
    let (s, c) = 50.0f64.to_radians().sin_cos();
    // Along the branch, and across it.
    let along = [c * d[0] - s * d[1], s * d[0] + c * d[1]];
    assert!(along[1].abs() < 0.03, "{along:?}");
    assert!(along[0].abs() > 0.03, "{along:?}");
}

#[test]
fn one_on_a_shoulder_goes_along() {
    let rt = rt();
    good(
        &rt,
        json!([
            {"op": "character.create", "id": "tom", "bottom": "trousers"},
            {"op": "character.move", "character": "tom",
             "steps": [{"kind": "walk", "to": [0, 0, 3]}]},
            {"op": "creature.create", "id": "b", "kind": "bird", "height": 0.28},
            {"op": "character.move", "character": "b", "steps":
                [{"kind": "perch", "seat": "tom_shoulder_l", "speed": 0, "seconds": 3}]}
        ]),
    );
    let both = ["b_hips", "tom_shoulder_l", "tom_head"];
    let first = at(&rt, 0, &both);
    assert!(first[0][1] > first[1][1], "{first:?}");
    assert!(first[0][0] > 0.08, "beside the head: {first:?}");
    let far = apart(first[0], first[1]);
    for f in (0..90).step_by(6) {
        let now = at(&rt, f, &both);
        let d = apart(now[0], now[1]);
        assert!((d - far).abs() < 0.03, "frame {f}: {d} against {far}");
    }
}

#[test]
fn a_ring_is_sat_on_where_it_is_not_in_its_hole() {
    let rt = rt();
    good(
        &rt,
        json!([
            {"op": "mesh.torus", "id": "ring", "radius": 0.3, "tube": 0.03},
            {"op": "node.create", "id": "hoop", "mesh": "ring", "translation": [0, 1, 2]},
            {"op": "creature.create", "id": "b", "kind": "bird", "height": 0.5}
        ]),
    );
    let r = good(
        &rt,
        json!([{"op": "character.move", "character": "b", "steps": [
            {"kind": "perch", "seat": "hoop", "seconds": 1}]}]),
    );
    for q in at(&rt, landed(&r) + 20, &["b_toe_l", "b_toe_r"]) {
        let out = q[0].hypot(q[2] - 2.0);
        assert!((out - 0.3).abs() < 0.05 && q[1] > 1.0, "{q:?}");
    }
}

#[test]
fn a_dragon_stands_on_a_round_rock_and_walks_on_later() {
    let rt = rt();
    let r = good(
        &rt,
        json!([
            {"op": "mesh.sphere", "id": "r", "radius": 1.5},
            {"op": "node.create", "id": "rock", "mesh": "r", "translation": [0, 0.5, 9]},
            {"op": "creature.create", "id": "d", "kind": "dragon", "height": 1.6},
            {"op": "character.move", "character": "d", "steps": [
                {"kind": "perch", "seat": "rock"},
                {"kind": "fly", "to": [[0, 0, 16]]},
                {"kind": "walk", "seconds": 1}]}
        ]),
    );
    let hips = at(&rt, landed(&r) + 30, &["d_hips", "d_chest"]);
    let middle = (hips[0][2] + hips[1][2]) / 2.0;
    assert!((middle - 9.0).abs() < 0.35, "{hips:?}");
    assert!(hips[0][1] > 2.4, "{hips:?}");
}

#[test]
fn a_house_is_flown_over() {
    let rt = rt();
    let r = good(
        &rt,
        json!([
            {"op": "mesh.box", "id": "m", "size": [6, 6, 6]},
            {"op": "node.create", "id": "house", "mesh": "m", "translation": [0, 3, 8]},
            {"op": "creature.create", "id": "b", "kind": "bird", "height": 0.6},
            {"op": "character.move", "character": "b",
             "steps": [{"kind": "perch", "seat": "house"}]}
        ]),
    );
    for f in 0..landed(&r) {
        let [x, y, z] = at(&rt, f, &["b_hips"])[0];
        assert!(
            y > 6.0 || z < 5.0 || x.abs() > 3.0,
            "through it in {f}: {x} {y} {z}"
        );
    }
}

#[test]
fn what_cannot_be_is_said() {
    let rt = rt();
    good(&rt, branch(0.0));
    good(
        &rt,
        json!([{"op": "character.create", "id": "tom", "bottom": "trousers"}]),
    );
    for (who, step) in [
        ("b", json!({"kind": "perch"})),
        ("b", json!({"kind": "perch", "seat": "b"})),
        ("b", json!({"kind": "perch", "seat": "nowhere"})),
        ("b", json!({"kind": "perch", "seat": "branch", "height": 2})),
        ("b", json!({"kind": "perch", "to": [[0, 1, 0], [1, 1, 0]]})),
        ("tom", json!({"kind": "perch", "seat": "branch"})),
    ] {
        let r = apply(
            &rt,
            json!({"version": 1, "scene": "s", "ops":
                [{"op": "character.move", "character": who, "steps": [step]}]}),
        );
        assert!(!r["error"].is_null(), "{who} {step}");
        let path = r["error"]["path"].as_str().unwrap_or_default();
        assert!(path.contains("steps/0"), "{}", r["error"]);
    }
}
