//! `constraint.align`, `.offset`, `.attach`, `.inside` and `.mirror`, following the
//! constraints design's acceptance cases 3 to 9 and 12 (fractional frames are in the
//! scene crate's unit tests, since request frames are whole numbers).

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

const EPS: f64 = 1e-6;

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn ok(rt: &Runtime, scene: &str, ops: Value) -> Value {
    let v = run(rt, scene, ops, json!([]));
    assert_eq!(v["ok"], true, "{v:#}");
    v
}

fn err(rt: &Runtime, scene: &str, ops: Value) -> Value {
    let v = run(rt, scene, ops, json!([]));
    assert_eq!(v["ok"], false, "{v:#}");
    v["error"].clone()
}

fn report(rt: &Runtime, scene: &str, frame: Option<i64>) -> Value {
    let out = match frame {
        Some(f) => json!([{"kind":"inspect","frame":f}]),
        None => json!([{"kind":"inspect"}]),
    };
    let v = run(rt, scene, json!([]), out);
    assert_eq!(v["outputs"][0]["ok"], true, "{v:#}");
    v["outputs"][0]["inspect"].clone()
}

fn node<'a>(r: &'a Value, id: &str) -> &'a Value {
    r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no {id}"))
}

/// World origin of a node.
fn pos(rt: &Runtime, scene: &str, id: &str) -> [f64; 3] {
    let r = report(rt, scene, None);
    xyz(&node(&r, id)["world_translation"])
}

fn xyz(v: &Value) -> [f64; 3] {
    [0, 1, 2].map(|i| v[i].as_f64().unwrap())
}

fn close(a: [f64; 3], b: [f64; 3]) {
    for i in 0..3 {
        assert!((a[i] - b[i]).abs() < EPS, "{a:?} != {b:?}");
    }
}

fn all_satisfied(r: &Value) {
    for c in r["constraints"].as_array().unwrap() {
        assert_eq!(c["satisfied"], true, "{c:#}");
        assert!(c["error_m"].as_f64().unwrap() < EPS, "{c:#}");
    }
}

#[test]
fn align_faces_and_free_axes() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "a",
        json!([
            {"op":"mesh.box","id":"unit"},
            {"op":"mesh.box","id":"slab","size":[4,2,2]},
            {"op":"node.create","id":"f","mesh":"unit","translation":[9,8,7]},
            {"op":"node.create","id":"t","mesh":"slab","translation":[1,1,0]},
            {"op":"constraint.align","id":"up","node":"f","target":"t","axis":"y","face":"min","to":"max","offset":0.1},
            {"op":"constraint.align","id":"mid","node":"f","target":"t","axis":"x"}
        ]),
    );
    close(pos(&rt, "a", "f"), [1.0, 2.6, 7.0]);
    let r = report(&rt, "a", None);
    all_satisfied(&r);
    let up = r["constraints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["op"]["id"] == "up")
        .unwrap();
    assert_eq!(up["writes"], "y");
    assert_eq!(
        up["op"],
        json!({"op":"constraint.align","id":"up","node":"f","target":"t","axis":"y","face":"min","to":"max","offset":0.1})
    );

    // Z is free; X and Y are driven, and the warning names them.
    let v = ok(
        &rt,
        "a",
        json!([{"op":"node.update","id":"f","translation":[2,3,4]}]),
    );
    let w = v["warnings"][0].as_str().unwrap();
    assert!(
        w.starts_with("CONSTRAINT_MASKED: f.xy is driven by 'mid', 'up'"),
        "{w}"
    );
    close(pos(&rt, "a", "f"), [1.0, 2.6, 4.0]);
    ok(&rt, "a", json!([{"op":"constraint.delete","id":"up"}]));
    close(pos(&rt, "a", "f"), [1.0, 3.0, 4.0]);
}

#[test]
fn attach_follows_turns_and_scale_offset_does_not() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "t",
        json!([
            {"op":"node.create","id":"p","translation":[1,0,0],"rotation_euler_deg":[0,90,0],"scale":[2,1,1]},
            {"op":"node.create","id":"t","parent":"p","translation":[1,0,0]},
            {"op":"node.create","id":"a"},
            {"op":"node.create","id":"b","parent":"p"},
            {"op":"constraint.attach","id":"socket","node":"a","target":"t","point":[1,0,0]},
            {"op":"constraint.offset","id":"boom","node":"b","target":"t","offset":[1,0,0]}
        ]),
    );
    let r = report(&rt, "t", None);
    all_satisfied(&r);
    close(xyz(&node(&r, "a")["world_translation"]), [1.0, 0.0, -4.0]);
    close(xyz(&node(&r, "b")["world_translation"]), [2.0, 0.0, -2.0]);
    close(xyz(&node(&r, "b")["local_translation"]), [1.0, 0.0, 1.0]);
    // Rotation and scale are the node's own.
    let b = node(&r, "b");
    close(xyz(&b["world_scale"]), [2.0, 1.0, 1.0]);
    let a = node(&r, "a");
    close(xyz(&a["world_scale"]), [1.0, 1.0, 1.0]);
    assert!((a["world_rotation"][3].as_f64().unwrap() - 1.0).abs() < EPS);
}

#[test]
fn mirror_chains_in_dependency_order_not_op_order() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "m",
        json!([
            {"op":"node.create","id":"a","translation":[3,4,5]},
            {"op":"node.create","id":"b"},
            {"op":"node.create","id":"c"},
            {"op":"constraint.offset","id":"above","node":"c","target":"b","offset":[0,1,0]},
            {"op":"constraint.mirror","id":"pair","node":"b","target":"a","axis":"x","plane":1}
        ]),
    );
    close(pos(&rt, "m", "b"), [-1.0, 4.0, 5.0]);
    close(pos(&rt, "m", "c"), [-1.0, 5.0, 5.0]);
    ok(
        &rt,
        "m",
        json!([{"op":"node.update","id":"a","translation":[2,4,5]}]),
    );
    close(pos(&rt, "m", "c"), [0.0, 5.0, 5.0]);
}

#[test]
fn inside_clamps_and_fails_when_too_tight() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "i",
        json!([
            {"op":"mesh.box","id":"unit"},
            {"op":"mesh.box","id":"crate","size":[4,4,4]},
            {"op":"node.create","id":"bin","mesh":"crate"},
            {"op":"node.create","id":"ball","mesh":"unit","translation":[3,-3,0]},
            {"op":"constraint.inside","id":"limit","node":"ball","target":"bin","margin":0.25}
        ]),
    );
    close(pos(&rt, "i", "ball"), [1.25, -1.25, 0.0]);
    let r = report(&rt, "i", None);
    all_satisfied(&r);
    assert!((r["constraints"][0]["gap_m"].as_f64().unwrap() - 0.25).abs() < EPS);

    // Inside the walls the base still places it, without a warning.
    let v = ok(
        &rt,
        "i",
        json!([{"op":"node.update","id":"ball","translation":[0.5,0,0]}]),
    );
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v:#}");
    close(pos(&rt, "i", "ball"), [0.5, 0.0, 0.0]);
    // Pushed back in: a warning that says which axes.
    let v = ok(
        &rt,
        "i",
        json!([{"op":"node.update","id":"ball","translation":[9,0,0]}]),
    );
    let w = v["warnings"][0].as_str().unwrap();
    assert!(
        w.contains("clamped by 'limit'") && w.contains("(x moved back)"),
        "{w}"
    );

    let e = err(
        &rt,
        "i",
        json!([{"op":"constraint.inside","id":"limit","node":"ball","target":"bin","margin":1.6}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_UNREACHABLE");
    assert_eq!(e["path"], "/ops/0/margin");
    let msg = e["message"].as_str().unwrap();
    assert!(msg.contains("4.2000") && msg.contains("4.0000"), "{msg}");

    let e = err(
        &rt,
        "i",
        json!([{"op":"constraint.inside","id":"limit","node":"ball","target":"bin","margin":-1}]),
    );
    assert_eq!(e["code"], "INVALID_VALUE");
}

#[test]
fn inside_follows_an_animated_base() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "n",
        json!([
            {"op":"mesh.box","id":"unit"},
            {"op":"mesh.box","id":"crate","size":[3,3,3]},
            {"op":"node.create","id":"bin","mesh":"crate"},
            {"op":"node.create","id":"ball","mesh":"unit"},
            {"op":"track.set","node":"ball","path":"translation","keys":[[0,[-2,0,0]],[4,[2,0,0]]]},
            {"op":"constraint.inside","id":"limit","node":"ball","target":"bin"}
        ]),
    );
    for (frame, x) in [(4, 1.0), (0, -1.0), (2, 0.0), (1, -1.0)] {
        let r = report(&rt, "n", Some(frame));
        close(xyz(&node(&r, "ball")["world_translation"]), [x, 0.0, 0.0]);
    }
    ok(&rt, "n", json!([{"op":"constraint.delete","id":"limit"}]));
    let r = report(&rt, "n", Some(4));
    close(xyz(&node(&r, "ball")["world_translation"]), [2.0, 0.0, 0.0]);
}

#[test]
fn rules_on_different_axes_combine_and_on_the_same_axis_conflict() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "w",
        json!([
            {"op":"mesh.box","id":"board","size":[0.8,0.04,0.3]},
            {"op":"mesh.box","id":"book","size":[0.1,0.24,0.18]},
            {"op":"node.create","id":"shelf","mesh":"board","translation":[0,0.02,0]},
            {"op":"node.create","id":"a","mesh":"book","translation":[0.2,1,0]},
            {"op":"constraint.rest","id":"on","node":"a","target":"shelf","slide":true}
        ]),
    );
    let e = err(
        &rt,
        "w",
        json!([
            {"op":"node.update","id":"shelf","translation":[1,0.02,0]},
            {"op":"constraint.align","id":"edge","node":"a","target":"shelf","axis":"y"}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CONFLICT");
    assert_eq!(e["path"], "/ops/1/axis");
    assert_eq!(e["constraints"], json!(["edge", "on"]));
    assert_eq!(e["axes"], "y");
    // The failed request left the shelf where it was.
    close(pos(&rt, "w", "shelf"), [0.0, 0.02, 0.0]);

    ok(
        &rt,
        "w",
        json!([{"op":"constraint.align","id":"edge","node":"a","target":"shelf","axis":"x","face":"min","to":"min"}]),
    );
    let r = report(&rt, "w", None);
    all_satisfied(&r);
    let a = node(&r, "a")["world_bounds"].clone();
    assert!((a["min"][0].as_f64().unwrap() + 0.4).abs() < EPS);
    assert!((a["min"][1].as_f64().unwrap() - 0.04).abs() < EPS);
}

#[test]
fn offset_cycles_and_deletes() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "c",
        json!([{"op":"node.create","id":"a","translation":[0,0,5]},{"op":"node.create","id":"b","translation":[7,7,7]}]),
    );
    let e = err(
        &rt,
        "c",
        json!([
            {"op":"constraint.offset","id":"x","node":"b","target":"a","offset":[1,0,0]},
            {"op":"constraint.offset","id":"y","node":"a","target":"b","offset":[1,0,0]}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CYCLE");
    assert_eq!(e["path"], "/ops/1/target");
    assert_eq!(e["cycle"], json!(["a", "b", "a"]));
    assert_eq!(e["constraints"], json!(["x", "y"]));

    ok(
        &rt,
        "c",
        json!([{"op":"constraint.offset","id":"x","node":"b","target":"a","offset":[1,0,0]}]),
    );
    close(pos(&rt, "c", "b"), [1.0, 0.0, 5.0]);
    let e = err(
        &rt,
        "c",
        json!([{"op":"node.update","id":"a","parent":"b"}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CYCLE");
    assert_eq!(e["path"], "/ops/0/parent");
    for id in ["a", "b"] {
        let e = err(&rt, "c", json!([{"op":"node.delete","id":id}]));
        assert_eq!(e["code"], "IN_USE");
        assert_eq!(e["path"], "/ops/0/id");
    }
    ok(
        &rt,
        "c",
        json!([{"op":"constraint.delete","id":"x"},{"op":"node.delete","id":"a"}]),
    );
    close(pos(&rt, "c", "b"), [7.0, 7.0, 7.0]);
}

#[test]
fn bad_values_are_errors_with_paths() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "v",
        json!([{"op":"node.create","id":"a"},{"op":"node.create","id":"b"}]),
    );
    for (op, path, code) in [
        (
            json!({"op":"constraint.offset","id":"c","node":"a","target":"b"}),
            "/ops/0",
            "INVALID_OP",
        ),
        (
            json!({"op":"constraint.align","id":"c","node":"a","target":"b","axis":"w"}),
            "/ops/0/axis",
            "INVALID_OP",
        ),
        (
            json!({"op":"constraint.attach","id":"c","node":"a","target":"nope"}),
            "/ops/0/target",
            "UNKNOWN_NODE",
        ),
        (
            // Point rules need no mesh, but box rules do.
            json!({"op":"constraint.align","id":"c","node":"a","target":"b","axis":"x"}),
            "/ops/0/target",
            "CONSTRAINT_BOUNDS",
        ),
    ] {
        let v = run(&rt, "v", json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{v:#}");
        let e = &v["error"];
        assert_eq!(e["code"], code, "{e:#}");
        assert_eq!(e["path"], path, "{e:#}");
    }
}
