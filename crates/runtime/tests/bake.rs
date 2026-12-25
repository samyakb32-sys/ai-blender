//! `node.bake` through the public request API: one mesh, one material, moving as the parts did.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn runtime() -> Runtime {
    Runtime::new(Config::default())
}

fn node<'a>(v: &'a Value, output: usize, id: &str) -> Option<&'a Value> {
    let nodes = v["outputs"][output]["inspect"]["nodes"].as_array();
    nodes
        .unwrap_or_else(|| panic!("{v}"))
        .iter()
        .find(|n| n["id"] == id)
}

fn bounds(n: &Value) -> [f64; 6] {
    let at = |k: &str, i: usize| n["world_bounds"][k][i].as_f64().unwrap();
    [0, 1, 2, 3, 4, 5].map(|i| at(if i < 3 { "min" } else { "max" }, i % 3))
}

#[track_caller]
fn near(a: [f64; 6], b: [f64; 6], within: f64) {
    let far = a.iter().zip(b).any(|(a, b)| (a - b).abs() > within);
    assert!(!far, "{a:?} is not {b:?}");
}

#[test]
fn parts_become_one_mesh_where_they_stood() {
    let ops = json!([
        {"op":"model.create","id":"seat","kind":"armchair","at":[2,0,1],"facing_deg":30},
        {"op":"node.create","id":"around","scale":[2,2,2]},
        {"op":"node.update","id":"seat","parent":"around"}
    ]);
    let look = json!([{"kind":"inspect"}]);
    let rt = runtime();
    let before = run(&rt, ops, look.clone());
    assert_eq!(before["ok"], true, "{before}");
    let after = run(
        &rt,
        json!([{"op":"node.bake","id":"light","node":"seat","triangles":900,"size":128}]),
        look,
    );
    assert_eq!(after["ok"], true, "{after}");
    let light = node(&after, 0, "light").unwrap();
    assert_eq!(light["parent"], "seat");
    assert!(light["topology"]["triangles"].as_u64().unwrap() <= 900);
    let whole = |v: &Value| bounds(&v["outputs"][0]["inspect"]);
    near(whole(&before), whole(&after), 0.03);
    // The parts are gone, and what only they used with them.
    assert!(node(&before, 0, "seat_cloth").is_some());
    assert!(node(&after, 0, "seat_cloth").is_none());
    let counts = &after["outputs"][0]["inspect"]["counts"];
    assert_eq!(
        (&counts["meshes"], &counts["materials"]),
        (&json!(1), &json!(1))
    );
}

#[test]
fn a_baked_person_walks_and_talks_like_the_other() {
    let act = |id: &str| {
        json!([
            {"op":"character.move","character":id,"steps":[{"kind":"walk","to":[0,0,2]}]},
            {"op":"character.speak","character":id,"text":"Hello"}
        ])
    };
    let mut boxes = Vec::new();
    for bake in [false, true] {
        let rt = runtime();
        let mut ops = vec![json!({"op":"character.create","id":"mia","hair":"short","seed":4})];
        if bake {
            let of = json!({"op":"node.bake","id":"light","node":"mia","triangles":9000,"size":64});
            ops.push(of);
        }
        ops.extend(act("mia").as_array().unwrap().clone());
        let v = run(
            &rt,
            json!(ops),
            json!([{"kind":"inspect","frame":20},{"kind":"inspect","frame":33},{"kind":"export","format":"glb"}]),
        );
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(v["outputs"][2]["ok"], true, "{v}");
        if bake {
            let n = node(&v, 0, "light").unwrap();
            assert!(n["topology"]["triangles"].as_u64().unwrap() <= 9050);
            assert!(node(&v, 0, "mia_top").is_none());
            assert_eq!(v["outputs"][0]["inspect"]["counts"]["skins"], 1);
        }
        boxes.push([0, 1].map(|i| bounds(&v["outputs"][i]["inspect"])));
    }
    for (a, b) in boxes[0].iter().zip(boxes[1]) {
        near(*a, b, 0.02);
    }
}

#[test]
fn turning_wheels_go_on_turning_and_kept_parts_stay() {
    let rt = runtime();
    let v = run(
        &rt,
        json!([
            {"op":"node.create","id":"cart"},
            {"op":"mesh.box","id":"b","size":[1,0.4,2]},
            {"op":"mesh.box","id":"w","size":[0.1,0.2,1]},
            {"op":"node.create","id":"body","parent":"cart","mesh":"b","translation":[0,1,0]},
            {"op":"node.create","id":"wheel","parent":"cart","mesh":"w","translation":[0.6,0.6,0]},
            {"op":"track.set","node":"wheel","path":"rotation","keys":[
                {"frame":0,"value":[0,0,0,1]},{"frame":10,"value":[1,0,0,1]}]},
            {"op":"node.bake","id":"light","node":"cart","keep":true,"size":64}
        ]),
        json!([{"kind":"inspect","frame":0},{"kind":"inspect","frame":10}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    for (i, low, deep) in [(0, 0.5, 0.5), (1, 0.1, 0.1)] {
        let light = bounds(node(&v, i, "light").unwrap());
        assert!((light[1] - low).abs() < 1e-3, "{light:?}");
        // The kept wheel is where it was.
        let wheel = bounds(node(&v, i, "wheel").unwrap());
        near(wheel, [0.55, low, -deep, 0.65, 1.2 - low, deep], 1e-3);
    }
}

#[test]
fn what_cannot_be_baked_is_said() {
    let rt = runtime();
    let v = run(
        &rt,
        json!([
            {"op":"node.create","id":"empty"},
            {"op":"mesh.box","id":"b","size":[1,1,1]},
            {"op":"node.create","id":"n","mesh":"b"}
        ]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    for (more, code, at) in [
        (json!({"node":"empty"}), "INVALID_VALUE", "/ops/0/node"),
        (json!({"node":"none"}), "UNKNOWN_NODE", "/ops/0/node"),
        (
            json!({"node":"n","size":32}),
            "INVALID_VALUE",
            "/ops/0/size",
        ),
        (
            json!({"node":"n","triangles":3}),
            "INVALID_VALUE",
            "/ops/0/triangles",
        ),
        (json!({"node":"n","id":"n"}), "DUPLICATE_ID", "/ops/0/id"),
    ] {
        let mut op = json!({"op":"node.bake","id":"x"});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(
            (&v["error"]["code"], &v["error"]["path"]),
            (&json!(code), &json!(at)),
            "{v}"
        );
    }
}
