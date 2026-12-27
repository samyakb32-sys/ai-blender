//! `node.paint` through the public request API: what gets pictures, what stays, what is refused.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn runtime() -> Runtime {
    Runtime::new(Config::default())
}

fn node<'a>(v: &'a Value, id: &str) -> &'a Value {
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array();
    let nodes = nodes.unwrap_or_else(|| panic!("{v}"));
    nodes.iter().find(|n| n["id"] == id).unwrap()
}

/// Side of the picture of a part's colour in the GLB.
fn glb(rt: &Runtime) -> Value {
    let v = run(rt, json!([]), json!([{"kind":"export","format":"glb"}]));
    assert_eq!(v["outputs"][0]["ok"], true, "{v}");
    let id = v["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    let bytes = rt.artifact(id).unwrap().bytes.to_vec();
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&bytes[20..20 + n]).unwrap()
}

#[test]
fn a_van_is_painted_and_its_glass_never_rusts() {
    let rt = runtime();
    let ops = json!([
        {"op":"model.create","id":"van","kind":"van"},
        {"op":"node.paint","node":"van","size":128,"layers":[{"kind":"rust"}]}
    ]);
    let v = run(&rt, ops, json!([{"kind":"inspect"}]));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(node(&v, "van_body")["material"], "van_body_paint");
    assert_ne!(node(&v, "van_glass")["material"], "van_glass_paint");
    assert_ne!(
        node(&v, "van_wheel_fl_tyre")["material"],
        "van_wheel_fl_tyre_paint"
    );
    // Asked for by name, it does.
    let ops = json!([{"op":"node.paint","node":"van","size":128,
        "layers":[{"kind":"rust","only":"van_glass"}]}]);
    let v = run(&rt, ops, json!([{"kind":"inspect"}]));
    assert_eq!(node(&v, "van_glass")["material"], "van_glass_paint");
    let doc = glb(&rt);
    let mats = doc["materials"].as_array().unwrap();
    let body = mats.iter().find(|m| m["name"] == "van_body_paint").unwrap();
    let look = &body["pbrMetallicRoughness"];
    assert!(look["baseColorTexture"].is_object(), "{body}");
    assert!(look["metallicRoughnessTexture"].is_object(), "{body}");
}

#[test]
fn painted_again_it_keeps_its_pictures_and_copies_stay_clean() {
    let rt = runtime();
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"material.create","id":"m","base_color":"#ffffff"},
        {"op":"node.create","id":"one","mesh":"b","material":"m"},
        {"op":"node.create","id":"two","mesh":"b","material":"m","translation":[2,0,0]}
    ]);
    assert_eq!(run(&rt, ops, json!([]))["ok"], true);
    let ops = json!([
        {"op":"node.paint","node":"one","size":64,"layers":[{"color":"#ff0000","where":"p.x > 0"}]}
    ]);
    let v = run(&rt, ops, json!([{"kind":"inspect"}]));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(node(&v, "two")["material"], "m");
    assert_eq!(node(&v, "two")["mesh"], "b");
    assert_eq!(node(&v, "one")["mesh"], "one_paint_mesh");
    let before = v["outputs"][0]["inspect"]["counts"].clone();
    let again = json!([{"op":"node.paint","node":"one","size":64,
        "layers":[{"kind":"stroke","points":[[-0.5,0,0.5]],"width":0.2,"color":"#00ff00"}]}]);
    let v = run(&rt, again, json!([{"kind":"inspect"}]));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["outputs"][0]["inspect"]["counts"], before);
    // Undone, the picture of the first time is back.
    run(&rt, json!([{"op":"history.undo"}]), json!([]));
    let v = run(
        &rt,
        json!([{"op":"history.undo"}]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(node(&v, "one")["material"], "m", "{v}");
}

#[test]
fn a_part_with_two_materials_keeps_both() {
    let rt = runtime();
    let ops = json!([
        {"op":"mesh.cylinder","id":"c","radius":0.3,"height":1},
        {"op":"material.create","id":"a","base_color":"#ff0000","roughness":0.9},
        {"op":"material.create","id":"lac","base_color":"#0000ff","roughness":0.5,"coat":1},
        {"op":"node.create","id":"n","mesh":"c","material":"a","materials":{"top":"lac"}},
        {"op":"node.paint","node":"n","size":64,"layers":[{"kind":"dust"}]}
    ]);
    let v = run(&rt, ops, json!([{"kind":"inspect"}]));
    assert_eq!(v["ok"], true, "{v}");
    let n = node(&v, "n");
    assert_eq!(n["material"], "n_paint");
    assert_eq!(n["materials"]["top"], "n_paint_2");
}

#[test]
fn what_cannot_be_painted_is_left_and_named() {
    let rt = runtime();
    let ops = json!([
        {"op":"node.create","id":"g"},
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"material.create","id":"clear","transmission":1},
        {"op":"material.create","id":"blink","emissive":[1,0,0]},
        {"op":"value.animate","id":"blink","keys":{"emissive":[[0,[0,0,0]],[30,[1,0,0]]]}},
        {"op":"node.create","id":"glass","parent":"g","mesh":"b","material":"clear"},
        {"op":"node.create","id":"lamp","parent":"g","mesh":"b","material":"blink","translation":[2,0,0]},
        {"op":"node.create","id":"block","parent":"g","mesh":"b","translation":[4,0,0]},
        {"op":"node.paint","node":"g","size":64,"layers":[{"kind":"dirt"}]}
    ]);
    let v = run(&rt, ops, json!([{"kind":"inspect"}]));
    assert_eq!(v["ok"], true, "{v}");
    let notes = v["notes"].to_string();
    assert!(
        notes.contains("left as they are: 1 glass, 1 with a look that changes"),
        "{notes}"
    );
    assert_eq!(node(&v, "block")["material"], "block_paint");
    assert_eq!(node(&v, "glass")["material"], "clear");
}

#[test]
fn wrong_layers_are_refused_where_they_are_wrong() {
    let rt = runtime();
    let ops =
        json!([{"op":"mesh.box","id":"b","size":[1,1,1]},{"op":"node.create","id":"n","mesh":"b"}]);
    assert_eq!(run(&rt, ops, json!([]))["ok"], true);
    for (layer, path) in [
        (json!({"kind":"rust","amount":2}), "/ops/0/layers/0/amount"),
        (json!({}), "/ops/0/layers/0/color"),
        (
            json!({"kind":"band","color":"#ff0000"}),
            "/ops/0/layers/0/from",
        ),
        (
            json!({"kind":"stroke","color":"#ff0000"}),
            "/ops/0/layers/0/points",
        ),
        (json!({"kind":"dust","width":1}), "/ops/0/layers/0/points"),
        (json!({"color":"nois(p)"}), "/ops/0/layers/0/color"),
        (
            json!({"kind":"dust","where":"p.x >"}),
            "/ops/0/layers/0/where",
        ),
        (json!({"kind":"dust","only":"door"}), "/ops/0/layers/0/only"),
    ] {
        let op = json!([{"op":"node.paint","node":"n","layers":[layer]}]);
        let v = run(&rt, op, json!([]));
        assert_eq!(v["error"]["path"], path, "{v}");
    }
}

/// New UVs change a mesh's hash, by which a skin knows it.
#[test]
fn a_painted_person_still_walks() {
    let look = json!([{"kind":"inspect","frame":30}]);
    let boxes = [
        json!([]),
        json!([{"op":"node.paint","node":"mia","size":64,"layers":[{"kind":"mud"}]}]),
        json!([{"op":"material.nodes","id":"mia_bottom_mat","mesh":"mia_bottom_mesh","size":64,
            "base_color":"noise(p * 9)"}]),
        // Two people of the same clothes, one of them dirty.
        json!([{"op":"node.copy","id":"mia","to":"eve","by":[2,0,0]},
            {"op":"node.paint","node":"mia","size":64,"layers":[{"kind":"mud"}]}]),
    ]
    .map(|more| {
        let rt = runtime();
        let ops = json!([
            {"op":"character.create","id":"mia","bottom":"trousers"},
            {"op":"character.move","character":"mia","steps":[{"kind":"walk","to":[0,0,2]}]}
        ]);
        let v = run(&rt, ops, json!([]));
        assert_eq!(v["ok"], true, "{v}");
        let v = run(&rt, more, look.clone());
        assert_eq!(v["ok"], true, "{v}");
        let b = &node(&v, "mia_bottom")["world_bounds"];
        [b["min"][2].as_f64().unwrap(), b["max"][2].as_f64().unwrap()]
    });
    let rt = runtime();
    let ops = json!([{"op":"character.create","id":"mia"},
        {"op":"node.paint","node":"mia","size":64,"layers":[{"kind":"mud","amount":0.3}]}]);
    let v = run(&rt, ops, json!([{"kind":"inspect"}]));
    assert_eq!(node(&v, "mia_shoes")["material"], "mia_shoes_paint");
    // No mud gets up there.
    assert_eq!(node(&v, "mia_face")["material"], "mia_face_mat", "{v}");
    assert!(boxes[0][0] > 0.2, "{boxes:?}");
    for b in &boxes {
        let far = b.iter().zip(boxes[0]).any(|(a, b)| (a - b).abs() > 1e-4);
        assert!(!far, "{boxes:?}");
    }
}
