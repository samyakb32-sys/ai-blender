//! Smoke, fire, clouds and fog through the public request API.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"a","ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

fn cloud() -> Value {
    json!({"op":"volume.create","id":"cloud","at":[0,1,0],"size":[2,1,1],"density":"3 * smoothstep(0.5, 0.2, length(u))","detail":16})
}

fn fire() -> Value {
    json!({"op":"volume.smoke","id":"fire","sources":[{"at":[0,0.1,0],"radius":0.2,"fire":1}],"to":4,"detail":16,"lead_in":0.2})
}

#[test]
fn volumes_are_listed_deleted_and_not_in_the_file() {
    let rt = Runtime::new(Config::default());
    let look = json!([{"kind":"inspect"},{"kind":"export","format":"glb","inline":true}]);
    let r = ask(&rt, json!([cloud(), fire()]), look);
    assert_eq!(r["ok"], true, "{r}");
    let i = &r["outputs"][0]["inspect"];
    assert_eq!(i["counts"]["volumes"], 2, "{i}");
    let list = i["volumes"].as_array().unwrap();
    assert_eq!(list.len(), 2, "{i}");
    assert!(
        r.to_string().contains("glTF has none: cloud, fire"),
        "the file's limits are told: {r}"
    );
    let gone = ask(
        &rt,
        json!([{"op":"volume.delete","id":"cloud"}]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(gone["ok"], true, "{gone}");
    assert_eq!(gone["outputs"][0]["inspect"]["counts"]["volumes"], 1);
    assert_ne!(gone["scene_hash"], r["scene_hash"]);
}

#[test]
fn the_same_request_gives_the_same_smoke() {
    let hash = || {
        let r = ask(&Runtime::new(Config::default()), json!([fire()]), json!([]));
        assert_eq!(r["ok"], true, "{r}");
        r["scene_hash"].clone()
    };
    assert_eq!(hash(), hash());
}

#[test]
fn what_cannot_burn_is_told() {
    let rt = Runtime::new(Config::default());
    let bad = |op: Value, code: &str| {
        let r = ask(&rt, json!([op]), json!([]));
        assert_eq!(r["error"]["code"], code, "{r}");
    };
    bad(
        json!({"op":"volume.smoke","id":"v","sources":[{"at":[0,1,0],"fire":1}]}),
        "INVALID_VALUE",
    );
    bad(
        json!({"op":"volume.smoke","id":"v","sources":[]}),
        "INVALID_VALUE",
    );
    bad(
        json!({"op":"volume.smoke","id":"v","sources":[{"node":"nobody","fire":1}]}),
        "UNKNOWN_NODE",
    );
    bad(
        json!({"op":"volume.create","id":"v","at":[0,1,0],"size":[1,1,1],"density":"smoke("}),
        "INVALID_VALUE",
    );
    bad(json!({"op":"volume.delete","id":"v"}), "UNKNOWN_ID");
    // An ID in use by something else.
    let r = ask(&rt, json!([cloud()]), json!([]));
    assert_eq!(r["ok"], true, "{r}");
    let mesh = json!({"op":"mesh.box","id":"cloud","size":[1,1,1]});
    let r = ask(&rt, json!([mesh]), json!([]));
    assert_eq!(r["ok"], false, "{r}");
}
