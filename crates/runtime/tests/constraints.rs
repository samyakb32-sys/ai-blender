//! Persistent constraints (`constraint.rest`, `constraint.delete`): solving, following,
//! errors with paths, history, check and export. Cases follow the constraints design's
//! acceptance suite where it covers `rest`.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

const EPS: f64 = 1e-6;

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn ok(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let v = run(rt, scene, ops, outputs);
    assert_eq!(v["ok"], true, "{v:#}");
    v
}

fn err(rt: &Runtime, scene: &str, ops: Value) -> Value {
    let v = run(rt, scene, ops, json!([]));
    assert_eq!(v["ok"], false, "{v:#}");
    v["error"].clone()
}

/// Centre of a node's world bounds from an inspect report.
fn centre(report: &Value, id: &str) -> [f64; 3] {
    let n = report["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no node {id} in {report:#}"));
    let b = &n["world_bounds"];
    [0, 1, 2].map(|i| (b["min"][i].as_f64().unwrap() + b["max"][i].as_f64().unwrap()) / 2.0)
}

fn inspect(rt: &Runtime, scene: &str) -> Value {
    ok(rt, scene, json!([]), json!([{"kind":"inspect"}]))["outputs"][0]["inspect"].clone()
}

fn close(a: [f64; 3], b: [f64; 3]) {
    for i in 0..3 {
        assert!((a[i] - b[i]).abs() < EPS, "{a:?} != {b:?}");
    }
}

/// The dining table of the design's first case, with the lamp resting on it.
fn dining(rt: &Runtime, scene: &str) {
    ok(
        rt,
        scene,
        json!([
            {"op":"mesh.box","id":"slab","size":[1.4,0.1,1.4]},
            {"op":"mesh.box","id":"post","size":[0.3,0.7,0.3]},
            {"op":"node.create","id":"table","mesh":"slab","translation":[0,0.75,0]},
            {"op":"node.create","id":"base","mesh":"post","parent":"table","translation":[0,-0.4,0]},
            {"op":"mesh.cylinder","id":"stem","radius":0.06,"height":0.3},
            {"op":"node.create","id":"lamp","mesh":"stem"},
            {"op":"mesh.cylinder","id":"shade","radius":0.17,"top_radius":0.1,"height":0.18},
            {"op":"node.create","id":"hood","mesh":"shade","parent":"lamp","translation":[0,0.24,0]},
            {"op":"constraint.rest","id":"support","node":"lamp","target":"table"}
        ]),
        json!([]),
    );
}

#[test]
fn a_lamp_rests_on_its_table_and_follows_it() {
    let rt = Runtime::new(Config::default());
    dining(&rt, "d");
    let r = inspect(&rt, "d");
    close(centre(&r, "lamp"), [0.0, 0.95, 0.0]);
    close(centre(&r, "hood"), [0.0, 1.19, 0.0]);

    // The report shows the relation and both translations of the driven node only.
    let c = &r["constraints"][0];
    assert_eq!(
        c["op"],
        json!({"op":"constraint.rest","id":"support","node":"lamp","target":"table"})
    );
    assert_eq!(c["writes"], "xyz");
    assert_eq!(c["satisfied"], true);
    assert!(c["error_m"].as_f64().unwrap() < EPS);
    assert!(c["gap_m"].as_f64().unwrap().abs() < EPS);
    let lamp = r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "lamp")
        .unwrap();
    assert_eq!(lamp["base_translation"], json!([0.0, 0.0, 0.0]));
    assert!((lamp["local_translation"][1].as_f64().unwrap() - 0.95).abs() < EPS);
    let table = r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "table")
        .unwrap();
    assert!(table.get("base_translation").is_none());

    // A lamp checked on its own is supported: no FLOATING finding, no fix.
    let v = ok(
        &rt,
        "d",
        json!([]),
        json!([{"kind":"check","nodes":["lamp"]}]),
    );
    let issues = v["outputs"][0]["check"]["issues"].as_array().unwrap();
    assert!(
        issues
            .iter()
            .all(|i| i["code"] != "FLOATING" && i["code"] != "BELOW_FLOOR"),
        "{issues:#?}"
    );
    assert!(
        issues
            .iter()
            .all(|i| i["fix"].as_array().is_none_or(|f| f.is_empty())),
        "{issues:#?}"
    );

    // Moving and stretching the table carries the lamp.
    ok(
        &rt,
        "d",
        json!([{"op":"node.update","id":"table","translation":[2,0.75,3],"scale":[1,3,1]}]),
        json!([]),
    );
    close(centre(&inspect(&rt, "d"), "lamp"), [2.0, 1.05, 3.0]);
}

#[test]
fn moving_a_driven_node_warns_and_changes_only_its_base() {
    let rt = Runtime::new(Config::default());
    dining(&rt, "m");
    let v = ok(
        &rt,
        "m",
        json!([{"op":"node.update","id":"lamp","translation":[1,2,3]}]),
        json!([{"kind":"inspect","nodes":["lamp"]}]),
    );
    let w = v["warnings"].as_array().unwrap();
    assert_eq!(w.len(), 1, "{v:#}");
    let w = w[0].as_str().unwrap();
    assert!(
        w.starts_with("CONSTRAINT_MASKED: lamp.xyz is driven by 'support'"),
        "{w}"
    );
    let r = &v["outputs"][0]["inspect"];
    close(centre(r, "lamp"), [0.0, 0.95, 0.0]);
    assert_eq!(r["nodes"][0]["base_translation"], json!([1.0, 2.0, 3.0]));
    // A filtered inspect lists the relations of the reported node.
    assert_eq!(r["constraints"].as_array().unwrap().len(), 1);
}

#[test]
fn slide_drives_only_the_height() {
    let rt = Runtime::new(Config::default());
    dining(&rt, "s");
    ok(
        &rt,
        "s",
        json!([
            {"op":"constraint.rest","id":"support","node":"lamp","target":"table","slide":true},
            {"op":"node.update","id":"lamp","translation":[0.3,5,0.2]}
        ]),
        json!([]),
    );
    close(centre(&inspect(&rt, "s"), "lamp"), [0.3, 0.95, 0.2]);
    // Off the edge of the top: the move fails and points at the translation.
    let e = err(
        &rt,
        "s",
        json!([{"op":"node.update","id":"lamp","translation":[5,0,0]}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_UNREACHABLE");
    assert_eq!(e["path"], "/ops/0/translation");
    assert_eq!(e["axes"], "x");
    // slide and offset do not mix.
    let e = err(
        &rt,
        "s",
        json!([{"op":"constraint.rest","id":"c","node":"lamp","target":"table","slide":true,"offset":[0,0]}]),
    );
    assert_eq!(e["path"], "/ops/0/offset");
}

#[test]
fn errors_point_at_the_field_that_caused_them() {
    let rt = Runtime::new(Config::default());
    dining(&rt, "e");
    let before = inspect(&rt, "e");

    // The lamp's centre would not be over the table (half-width 0.7).
    let e = err(
        &rt,
        "e",
        json!([{"op":"constraint.rest","id":"support","node":"lamp","target":"table","offset":[0.8,0]}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_UNREACHABLE");
    assert_eq!(e["path"], "/ops/0/offset/0");
    assert_eq!(e["constraints"], json!(["support"]));

    // With bounds "self", clearing the table's mesh leaves nothing to rest on.
    ok(
        &rt,
        "e",
        json!([{"op":"constraint.rest","id":"support","node":"lamp","target":"table","bounds":"self"}]),
        json!([]),
    );
    let e = err(
        &rt,
        "e",
        json!([
            {"op":"node.update","id":"table","mesh":null},
            {"op":"material.create","id":"paint"}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_BOUNDS");
    assert_eq!(e["path"], "/ops/0/mesh");

    // Two drivers of the same axes.
    let e = err(
        &rt,
        "e",
        json!([{"op":"constraint.rest","id":"again","node":"lamp","target":"base"}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CONFLICT");
    assert_eq!(e["path"], "/ops/0/node");
    assert_eq!(e["constraints"], json!(["again", "support"]));
    assert_eq!(e["axes"], "xyz");

    // Unknown constraint, with a suggestion.
    let settled = inspect(&rt, "e")["scene_hash"].clone();
    let e = err(&rt, "e", json!([{"op":"constraint.delete","id":"suport"}]));
    assert_eq!(e["code"], "UNKNOWN_CONSTRAINT");
    assert_eq!(e["candidates"], json!(["support"]));

    // Constraints share the ID namespace.
    let e = err(
        &rt,
        "e",
        json!([{"op":"constraint.rest","id":"lamp","node":"lamp","target":"table"}]),
    );
    assert_eq!(e["code"], "DUPLICATE_ID");

    // Failed requests change nothing: the revision count and the scene itself.
    let after = inspect(&rt, "e");
    assert_eq!(after["scene_hash"], settled);
    assert_eq!(
        after["revision"].as_u64().unwrap(),
        before["revision"].as_u64().unwrap() + 1
    );
}

#[test]
fn a_meshless_group_uses_its_subtree() {
    let rt = Runtime::new(Config::default());
    dining(&rt, "g");
    ok(
        &rt,
        "g",
        json!([
            {"op":"mesh.box","id":"cube","size":[0.2,0.2,0.2]},
            {"op":"node.create","id":"group","translation":[0,3,0]},
            {"op":"node.create","id":"a","mesh":"cube","parent":"group","translation":[-0.2,0,0]},
            {"op":"node.create","id":"b","mesh":"cube","parent":"group","translation":[0.2,0.1,0]},
            {"op":"constraint.rest","id":"stack","node":"group","target":"lamp"}
        ]),
        json!([]),
    );
    let r = inspect(&rt, "g");
    // The group's lowest box sits on the lamp's top (0.95 + 0.15), and the pair is centred.
    let a = centre(&r, "a");
    let b = centre(&r, "b");
    assert!((a[1] - 0.1 - 1.1).abs() < EPS, "{a:?}");
    assert!((b[1] - a[1] - 0.1).abs() < EPS);
    assert!(((a[0] + b[0]) / 2.0).abs() < EPS);
}

#[test]
fn loops_are_rejected_with_the_walk() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "c",
        json!([
            {"op":"mesh.box","id":"m"},
            {"op":"node.create","id":"a","mesh":"m"},
            {"op":"node.create","id":"b","mesh":"m","translation":[3,0,0]}
        ]),
        json!([]),
    );
    let e = err(
        &rt,
        "c",
        json!([
            {"op":"constraint.rest","id":"x","node":"b","target":"a"},
            {"op":"constraint.rest","id":"y","node":"a","target":"b"}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CYCLE");
    assert_eq!(e["path"], "/ops/1/target");
    assert_eq!(e["cycle"], json!(["a", "b", "a"]));

    let e = err(
        &rt,
        "c",
        json!([{"op":"constraint.rest","id":"self","node":"a","target":"a"}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CYCLE");
    assert_eq!(e["cycle"], json!(["a", "a"]));

    // Committed b-on-a, then making a a child of b closes the loop through parenting.
    ok(
        &rt,
        "c",
        json!([{"op":"constraint.rest","id":"x","node":"b","target":"a"}]),
        json!([]),
    );
    let e = err(
        &rt,
        "c",
        json!([{"op":"node.update","id":"a","parent":"b"}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CYCLE");
    assert_eq!(e["path"], "/ops/0/parent");

    // A node may rest on its own parent: the parent is solved first either way.
    ok(
        &rt,
        "c",
        json!([
            {"op":"constraint.delete","id":"x"},
            {"op":"node.update","id":"b","parent":"a"},
            {"op":"constraint.rest","id":"x","node":"b","target":"a"}
        ]),
        json!([]),
    );
    close(centre(&inspect(&rt, "c"), "b"), [0.0, 1.0, 0.0]);
}

#[test]
fn nodes_in_use_cannot_be_deleted() {
    let rt = Runtime::new(Config::default());
    dining(&rt, "x");
    for id in ["table", "lamp"] {
        let e = err(
            &rt,
            "x",
            json!([{"op":"node.delete","id":id,"recursive":true}]),
        );
        assert_eq!(e["code"], "IN_USE");
        assert_eq!(e["path"], "/ops/0/id");
        assert_eq!(e["constraints"], json!(["support"]));
        assert!(e["hint"].as_str().unwrap().contains("constraint.delete"));
    }
    // An ancestor's recursive delete also counts.
    ok(
        &rt,
        "x",
        json!([{"op":"node.create","id":"room"},{"op":"node.update","id":"lamp","parent":"room"}]),
        json!([]),
    );
    let e = err(
        &rt,
        "x",
        json!([{"op":"node.delete","id":"room","recursive":true}]),
    );
    assert_eq!(e["code"], "IN_USE");

    // Deleting the relation first exposes the authored base; then the table can go.
    let v = ok(
        &rt,
        "x",
        json!([
            {"op":"constraint.delete","id":"support"},
            {"op":"node.delete","id":"table","recursive":true}
        ]),
        json!([{"kind":"inspect","nodes":["lamp"]}]),
    );
    assert_eq!(v["deleted"], json!(["support", "table", "base"]));
    close(centre(&v["outputs"][0]["inspect"], "lamp"), [0.0, 0.0, 0.0]);
    assert!(v["outputs"][0]["inspect"].get("constraints").is_none());
}

#[test]
fn hashes_track_intent_and_history_restores_them() {
    let rt = Runtime::new(Config::default());
    let setup = json!([
        {"op":"mesh.box","id":"m"},
        {"op":"node.create","id":"a","mesh":"m"},
        {"op":"node.create","id":"b","mesh":"m","translation":[0,1,0]}
    ]);
    let h0 = ok(&rt, "h", setup.clone(), json!([]))["scene_hash"].clone();
    // b already rests on a: the pose is the same, the hash is not.
    let h1 = ok(
        &rt,
        "h",
        json!([{"op":"constraint.rest","id":"on","node":"b","target":"a"}]),
        json!([]),
    )["scene_hash"]
        .clone();
    assert_ne!(h0, h1);
    let undo = ok(&rt, "h", json!([{"op":"history.undo"}]), json!([]));
    assert_eq!(undo["scene_hash"], h0);
    let redo = ok(&rt, "h", json!([{"op":"history.redo"}]), json!([]));
    assert_eq!(redo["scene_hash"], h1);

    // Spelling out every default (and a negative zero) hashes the same.
    let mut ops = setup.as_array().unwrap().clone();
    ops.push(json!({"op":"constraint.rest","id":"on","node":"b","target":"a","offset":[0,-0.0],"gap":0,"slide":false,"bounds":"auto"}));
    let h2 = ok(&rt, "h2", Value::Array(ops), json!([]))["scene_hash"].clone();
    assert_eq!(h1, h2);
}

#[test]
fn animated_targets_are_followed_and_baked_into_glb() {
    let rt = Runtime::new(Config::default());
    dining(&rt, "a");
    ok(
        &rt,
        "a",
        json!([{"op":"track.set","node":"table","path":"translation","keys":[[0,[0,0.75,0]],[30,[2,0.75,0]]]}]),
        json!([]),
    );
    // Any frame order gives the same answers.
    for (frame, x) in [(30, 2.0), (0, 0.0), (15, 1.0), (15, 1.0)] {
        let v = ok(
            &rt,
            "a",
            json!([]),
            json!([{"kind":"inspect","frame":frame}]),
        );
        close(centre(&v["outputs"][0]["inspect"], "lamp"), [x, 0.95, 0.0]);
    }

    let v = ok(
        &rt,
        "a",
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    let out = &v["outputs"][0];
    let warnings: Vec<&str> = out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert!(
        warnings.iter().any(|w| w.starts_with("CONSTRAINT_BAKED")),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.starts_with("CONSTRAINT_SAMPLED")),
        "{warnings:?}"
    );
    let b64 = out["artifacts"][0]["data_base64"].as_str().unwrap();
    // Reimported, the lamp moves by itself, without any constraint.
    let back = ok(
        &rt,
        "back",
        json!([{"op":"scene.import","format":"glb","data_base64":b64}]),
        json!([{"kind":"inspect","frame":15}]),
    );
    let r = &back["outputs"][0]["inspect"];
    assert!(r.get("constraints").is_none());
    close(centre(r, "lamp"), [1.0, 0.95, 0.0]);
}

#[test]
fn a_frame_that_cannot_solve_fails_only_that_output() {
    let rt = Runtime::new(Config::default());
    dining(&rt, "f");
    // The lamp slides off the table's edge by frame 30.
    let v = run(
        &rt,
        "f",
        json!([
            {"op":"constraint.rest","id":"support","node":"lamp","target":"table","slide":true},
            {"op":"track.set","node":"lamp","path":"translation","keys":[[0,[0,0,0]],[30,[3,0,0]]]}
        ]),
        json!([
            {"kind":"inspect","frame":30},
            {"kind":"inspect","frame":5}
        ]),
    );
    assert_eq!(v["ok"], true, "the edit commits: the rest pose solves");
    let bad = &v["outputs"][0];
    assert_eq!(bad["ok"], false);
    assert_eq!(bad["error"]["code"], "CONSTRAINT_UNREACHABLE");
    assert_eq!(bad["error"]["path"], "/outputs/0/frame");
    assert_eq!(bad["error"]["frame"], 30.0);
    assert_eq!(v["outputs"][1]["ok"], true);
    close(
        centre(&v["outputs"][1]["inspect"], "lamp"),
        [0.5, 0.95, 0.0],
    );
    let w = v["warnings"][0].as_str().unwrap();
    assert!(w.starts_with("CONSTRAINT_MASKED: lamp.y"), "{w}");
}
