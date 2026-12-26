//! `character.create` through whole requests.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn rt() -> Runtime {
    Runtime::new(Config::default())
}

fn spot(rt: &Runtime, node: &str, frame: i64) -> [f64; 3] {
    let v = run(
        rt,
        json!([]),
        json!([{"kind":"inspect","nodes":[node],"frame":frame}]),
    );
    let n = &v["outputs"][0]["inspect"]["nodes"][0];
    let m = n["world_translation"]
        .as_array()
        .unwrap_or_else(|| panic!("{v}"));
    [0, 1, 2].map(|k| m[k].as_f64().unwrap())
}

#[test]
fn a_person_walks_where_told() {
    let rt = rt();
    // A name full of words that also name joints.
    let v = run(
        &rt,
        json!([
            {"op":"character.create","id":"left_foot_man","sex":"male","height":1.8,"at":[1,0.5,2],"facing_deg":90},
            {"op":"character.move","character":"left_foot_man","steps":[{"kind":"walk","to":[4,0.5,2]}]}
        ]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let foot = spot(&rt, "left_foot_man_foot_l", 0);
    let other = spot(&rt, "left_foot_man_foot_r", 0);
    // Facing +X, the left foot is on the side of -Z.
    assert!(foot[2] < other[2] - 0.05, "{foot:?} {other:?}");
    assert!(
        (foot[1] - 0.5 - 0.1).abs() < 0.05,
        "the ankle is a little over the ground: {foot:?}"
    );
    let end = spot(&rt, "left_foot_man_hips", 400);
    assert!(
        (end[0] - 4.0).abs() < 0.1 && (end[2] - 2.0).abs() < 0.1,
        "{end:?}"
    );
}

#[test]
fn a_face_moves_as_one() {
    let rt = rt();
    let ops = json!([
        {"op":"character.create","id":"mia","face":{"smile":0.5}},
        {"op":"shape.set","node":"mia","weights":{"open":1},"keys":{"blink_l":[[0,0],[5,1]]}}
    ]);
    let v = run(&rt, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    let v = run(
        &rt,
        json!([]),
        json!([{"kind":"inspect","nodes":["mia_mouth","mia_brows","mia_face"],"frame":5}]),
    );
    let text = v.to_string();
    assert_eq!(text.matches("\"open\":1.0").count(), 3, "{text}");
    let v = run(
        &rt,
        json!([{"op":"shape.set","node":"mia","weights":{"opne":1}}]),
        json!([]),
    );
    let e = &v["error"];
    assert_eq!(e["code"], "INVALID_VALUE", "{v}");
    assert_eq!(e["path"], "/ops/0/weights/opne", "{v}");
}

#[test]
fn what_is_left_out_differs_from_person_to_person() {
    let rt = rt();
    let one = |id: &str, more: Value| {
        let mut op = json!({"op":"character.create","id":id});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(v["ok"], true, "{v}");
        v["scene"]["hash"]
            .as_str()
            .or(v["scene_hash"].as_str())
            .unwrap_or("")
            .to_owned()
    };
    one("a", json!({}));
    one("b", json!({}));
    one("c", json!({"seed":7}));
    let tall = |id: &str| spot(&rt, &format!("{id}_head"), 0)[1];
    assert!((tall("a") - tall("b")).abs() > 1e-6 && (tall("a") - tall("c")).abs() > 1e-6);
}

#[test]
fn mistakes_are_named() {
    let rt = rt();
    for (more, path) in [
        (json!({"age":2}), "/ops/0/age"),
        (json!({"height":3}), "/ops/0/height"),
        (json!({"weight":1.5}), "/ops/0/weight"),
        (json!({"sex":2}), "/ops/0/sex"),
        (json!({"skin":1.2}), "/ops/0/skin"),
        (json!({"top_color":[2,0,0]}), "/ops/0/top_color"),
        (json!({"face":{"grin":1}}), "/ops/0/face/grin"),
        (json!({"top":"dress","bottom":"trousers"}), "/ops/0/bottom"),
    ] {
        let mut op = json!({"op":"character.create","id":"x"});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(v["error"]["path"], path, "{v}");
    }
    let v = run(&rt, json!([{"op":"person.create","id":"x"}]), json!([]));
    assert!(v.to_string().contains("character.create"), "{v}");
}

#[test]
fn a_person_goes_out_and_comes_back() {
    for format in ["glb", "fbx", "usdz"] {
        let rt = rt();
        let v = run(
            &rt,
            json!([{"op":"character.create","id":"mia","hair":"buzz"}]),
            json!([{"kind":"export","format":format,"inline":true}]),
        );
        assert_eq!(v["ok"], true, "{format}: {v}");
    }
}

#[test]
fn hair_skin_and_eyes_have_pictures_that_files_hold_once() {
    let r = rt();
    let ops = json!([{"op":"character.create","id":"a","hair":"short"},
        {"op":"character.create","id":"b","at":[1,0,0],"hair":"curly"}]);
    let v = run(&r, ops, json!([{"kind":"export","format":"glb"}]));
    assert_eq!(v["ok"], true, "{v}");
    let id = v["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    let bytes = r.artifact(id).unwrap().bytes.clone();
    let long = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&bytes[20..20 + long]).unwrap();
    let images = doc["images"].as_array().unwrap().len();
    // Hairs and their bumps, pores twice, one or two colours of eyes, and two for each kind of
    // cloth, of which there are at most five.
    assert!((9..=16).contains(&images), "{images}");
    // Changing a material does not ask for its pictures again, and they can be reused.
    let ops = json!([{"op":"material.update","id":"a_face_mat","subsurface":0},
        {"op":"material.create","id":"wig","base_color_texture":"a_hair_color","alpha_cutoff":0.5}]);
    let v = run(&r, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    // A picture that is there already is not overwritten.
    let v = run(
        &rt(),
        json!([{"op":"texture.create","id":"c_eyes_color","pattern":{"kind":"checker"}},
            {"op":"character.create","id":"c"}]),
        json!([]),
    );
    assert_eq!(v["error"]["code"], "DUPLICATE_ID", "{v}");
    assert_eq!(v["error"]["op_index"], 1, "{v}");
}

/// Named things instead of points: it finds the front of the chair, the seat and the faces.
#[test]
fn a_person_finds_things_by_name() {
    let rt = rt();
    let v = run(
        &rt,
        json!([
            {"op":"model.create","id":"chair","kind":"chair","at":[3,0,1],"facing_deg":90},
            {"op":"model.create","id":"desk","kind":"table","at":[0,0,-3]},
            {"op":"character.create","id":"ann","sex":"female","height":1.7,"at":[0,0,0]},
            {"op":"character.create","id":"bob","sex":"male","height":1.8,"at":[6,0,1],"facing_deg":-90},
            {"op":"character.create","id":"cat","sex":"female","height":1.6,"at":[0,0,3]},
            {"op":"character.move","character":"ann","steps":[
                {"kind":"stand","seconds":0.5,"look":"bob"},
                {"kind":"sit","seat":"chair","look":"bob","seconds":2}]},
            {"op":"character.move","character":"cat","steps":[
                {"kind":"walk","to":"desk"},{"kind":"stand","face":"bob"}]}
        ]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert!(
        v["warnings"].as_array().is_none_or(Vec::is_empty),
        "{}",
        v["warnings"]
    );
    let said = v["notes"].to_string();
    assert!(said.contains("frames stand 0-15, walk 15-"), "{said}");
    // From behind the chair, round it, onto it.
    let way: Vec<[f64; 3]> = (0..400)
        .step_by(5)
        .map(|f| spot(&rt, "ann_hips", f))
        .collect();
    let low = way.iter().min_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
    assert!(
        (low[0] - 3.0).abs() < 0.2 && (low[2] - 1.0).abs() < 0.08,
        "{low:?}"
    );
    assert!(low[1] < 0.7, "{low:?}");
    let through =
        |q: &&[f64; 3]| q[1] > 0.8 && (q[0] - 2.85).abs() < 0.2 && (q[2] - 1.0).abs() < 0.2;
    assert_eq!(way.iter().find(through), None);
    // Up to the table, not into it.
    let end = spot(&rt, "cat_hips", 400);
    assert!(
        end[0].abs() < 0.1 && end[2] > -2.6 && end[2] < -1.8,
        "{end:?}"
    );
    let v = run(
        &rt,
        json!([{"op":"character.move","character":"bob","steps":[
            {"kind":"sit","seat":"chair"},{"kind":"stand","look":"charlie"}]}]),
        json!([]),
    );
    assert_eq!(v["error"]["code"], "UNKNOWN_NODE", "{v}");
    assert_eq!(v["error"]["path"], "/ops/0/steps/1/look");
    let v = run(
        &rt,
        json!([{"op":"character.move","character":"bob","steps":[
            {"kind":"sit","seat":"desk"},{"kind":"walk","speed":90}]}]),
        json!([]),
    );
    assert!(
        v["error"]["path"]
            .as_str()
            .is_some_and(|p| p.starts_with("/ops/0/steps/")),
        "{v}"
    );
}
