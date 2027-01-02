//! `part.create`: solid parts from steps.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::f64::consts::PI;

fn go(rt: &Runtime, op: Value) -> Value {
    let id = op["id"].clone();
    let req = json!({"version": 1, "scene": "s", "ops": [op],
        "outputs": [{"kind": "inspect", "nodes": [id]}]});
    serde_json::to_value(rt.apply_value(req)).unwrap()
}

fn make(steps: Value) -> Value {
    let rt = Runtime::new(Config::default());
    let r = go(&rt, json!({"op": "part.create", "id": "p", "steps": steps}));
    assert_eq!(r["ok"], true, "{r}");
    let m = r["outputs"][0]["inspect"]["nodes"][0]["topology"].clone();
    assert_eq!(m["closed_manifold"], true, "{r}");
    m
}

fn wrong(steps: Value) -> (String, String) {
    let rt = Runtime::new(Config::default());
    let r = go(&rt, json!({"op": "part.create", "id": "p", "steps": steps}));
    let e = &r["error"];
    assert_eq!(r["ok"], false, "{r}");
    let of = |k: &str| e[k].as_str().unwrap_or_default().to_owned();
    (of("path"), format!("{} {}", of("message"), of("hint")))
}

fn volume(m: &Value) -> f64 {
    m["volume"].as_f64().unwrap()
}

/// Of a circle with 48 corners.
fn disc(r: f64) -> f64 {
    24.0 * r * r * (PI / 24.0).sin()
}

fn near(a: f64, b: f64) {
    assert!((a / b - 1.0).abs() < 1e-3, "{a} for {b}");
}

#[test]
fn a_mug_in_three_steps() {
    let m = make(json!([
        {"add": "cylinder", "radius": 0.04, "to": [0, 0.09, 0]},
        {"add": "tube", "radius": 0.005, "path": [[0.038, 0.073, 0], [0.063, 0.045, 0], [0.038, 0.017, 0]]},
        {"cut": "cylinder", "radius": 0.036, "from": [0, 0.005, 0], "to": [0, 0.1, 0]}]));
    let cup = disc(0.04) * 0.09 - disc(0.036) * 0.085;
    assert!(volume(&m) > cup * 1.02 && volume(&m) < cup * 1.15, "{m}");
}

#[test]
fn holes_for_screws_have_their_sizes() {
    let block = 0.04 * 0.01 * 0.04;
    let drill = |head: Value, from: [f64; 3], to: [f64; 3]| {
        let mut s = json!({"cut": "hole", "screw": "M5", "from": from, "to": to});
        s["head"] = head;
        block
            - volume(&make(
                json!([{"add": "box", "size": [0.04, 0.01, 0.04]}, s]),
            ))
    };
    let (up, down) = ([0.0, 0.005, 0.0], [0.0, -0.005, 0.0]);
    near(drill(json!("plain"), up, down), disc(0.00275) * 0.01);
    near(drill(json!("tap"), up, [0.0; 3]), disc(0.0021) * 0.005);
    near(drill(json!("insert"), up, down), disc(0.0032) * 0.01);
    near(
        drill(json!("counterbore"), up, down),
        disc(0.005) * 0.005 + disc(0.00275) * 0.005,
    );
    let (r, w) = (0.00275f64, 0.0056f64);
    let cone = (w * w + w * r + r * r) / 3.0 * (w - r) * disc(1.0);
    near(
        drill(json!("countersink"), down, up),
        cone + disc(r) * (0.01 - (w - r)),
    );
}

#[test]
fn a_bolt_goes_into_its_nut() {
    let nut = |with: bool| {
        let mut steps = json!([
            {"add": "hex", "screw": "M8", "head": "nut", "from": [0, 0, 0]},
            {"cut": "thread", "screw": "M8", "from": [0, -0.001, 0], "to": [0, 0.008, 0]}]);
        if with {
            // What of a screw in the same turn is inside the nut.
            let bolt = json!({"keep": "thread", "screw": "M8", "from": [0, -0.001, 0], "to": [0, 0.02, 0]});
            steps.as_array_mut().unwrap().push(bolt);
        }
        let rt = Runtime::new(Config::default());
        go(&rt, json!({"op": "part.create", "id": "n", "steps": steps}))
    };
    assert_eq!(nut(false)["ok"], true);
    // They do not touch: nothing is left.
    let both = nut(true);
    assert_eq!(both["error"]["code"], "EMPTY_RESULT", "{both}");
    assert_eq!(both["error"]["path"], "/ops/0/steps/2");
    let bolt = make(json!([
        {"add": "hex", "screw": "M8", "to": [0, 0.0053, 0]},
        {"add": "thread", "screw": "M8", "to": [0, -0.03, 0]}]));
    assert!(volume(&bolt) > 0.0053 * 0.013 * 0.013 * 0.86);
}

#[test]
fn rounding_rows_and_other_meshes() {
    let one = volume(&make(json!([{"add": "box", "size": [0.1, 0.02, 0.05]}])));
    let round = volume(&make(
        json!([{"add": "box", "size": [0.1, 0.02, 0.05]}, {"round": 0.004}]),
    ));
    assert!(round < one && round > one * 0.95);
    let own = volume(&make(
        json!([{"add": "box", "size": [0.1, 0.02, 0.05], "round": 0.004}]),
    ));
    near(round, own);
    let row = json!({"kind": "linear", "count": 4, "step": [0, 0, 0.1]});
    let four = make(
        json!([{"add": "box", "size": [0.1, 0.02, 0.05], "pattern": row},
        {"cut": "box", "from": [-1, 0, -1], "to": [1, 1, 1]}]),
    );
    near(volume(&four), one * 2.0);

    let rt = Runtime::new(Config::default());
    let r = go(
        &rt,
        json!({"op": "mesh.gear", "id": "cog", "teeth": 20, "radius": 0.02, "depth": 0.005}),
    );
    assert!(r["error"].is_null() || r["ok"] == true, "{r}");
    let r = go(
        &rt,
        json!({"op": "part.create", "id": "wheel", "color": [0.5, 0.5, 0.5],
        "steps": [{"add": "cog"}, {"cut": "hole", "radius": 0.003, "from": [0, 0.003, 0], "to": [0, -0.003, 0]}]}),
    );
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn replace_keeps_place_and_look() {
    let rt = Runtime::new(Config::default());
    let op = |w: f64| json!({"op": "part.create", "id": "p", "steps": [{"add": "box", "size": [w, 1, 1]}]});
    let mut first = op(1.0);
    first["color"] = json!([1, 0, 0]);
    first["at"] = json!([0, 5, 0]);
    assert_eq!(go(&rt, first)["ok"], true);
    let again = go(&rt, op(2.0));
    assert_eq!(again["error"]["code"], "DUPLICATE_ID");
    let mut next = op(2.0);
    next["replace"] = json!(true);
    let r = go(&rt, next);
    assert_eq!(r["ok"], true, "{r}");
    let n = &r["outputs"][0]["inspect"]["nodes"][0];
    assert_eq!(r["updated"], json!(["p", "p_mesh"]), "{r}");
    assert_eq!(n["world_bounds"]["max"], json!([1.0, 5.5, 0.5]), "{n}");
}

#[test]
fn says_which_step_is_wrong() {
    let base = json!({"add": "box", "size": [1, 1, 1]});
    for (step, path, says) in [
        (json!({"add": "blob"}), "/ops/0/steps/1/add", "blob"),
        (
            json!({"add": "hole", "screw": "M5", "to": [0, 1, 0]}),
            "/ops/0/steps/1/add",
            "cut",
        ),
        (
            json!({"cut": "hole", "screw": "M7", "to": [0, 1, 0]}),
            "/ops/0/steps/1/screw",
            "M8",
        ),
        (
            json!({"cut": "cylinder", "to": [0, 1, 0]}),
            "/ops/0/steps/1/radius",
            "radius",
        ),
        (
            json!({"cut": "cylinder", "radius": 1}),
            "/ops/0/steps/1/to",
            "height",
        ),
        (
            json!({"add": "box", "cut": "box"}),
            "/ops/0/steps/1",
            "one thing",
        ),
        (
            json!({"cut": "box", "size": [2, 2, 2]}),
            "/ops/0/steps/1",
            "empty",
        ),
        (json!({"round": 0.8}), "/ops/0/steps/1/width", ""),
    ] {
        let (p, m) = wrong(json!([base, step]));
        assert_eq!(p, path, "{step}: {m}");
        assert!(m.contains(says), "{m}");
    }
    assert!(wrong(json!([{"cut": "box", "size": [1, 1, 1]}]))
        .1
        .contains("first step"));
    assert!(wrong(json!([])).1.contains("steps"));
}
