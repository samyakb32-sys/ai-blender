//! `mesh.ocean` through whole requests.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

/// World bounds of a node at a frame.
fn middle(v: &Value, id: &str, frame: usize) -> [f64; 3] {
    let nodes = v["outputs"][frame]["inspect"]["nodes"].as_array().unwrap();
    let b = &nodes.iter().find(|n| n["id"] == id).unwrap()["world_bounds"];
    [0, 1, 2].map(|k| (b["min"][k].as_f64().unwrap() + b["max"][k].as_f64().unwrap()) / 2.0)
}

fn sea() -> Value {
    json!([
        {"op":"mesh.box","id":"b","size":[2,1,4]},
        {"op":"node.create","id":"raft","mesh":"b"},
        {"op":"node.create","id":"turned","rotation_euler_deg":[0,90,0],"translation":[5,1,0]},
        {"op":"node.create","id":"other","mesh":"b","parent":"turned","translation":[0,-1,6]},
        {"op":"node.create","id":"goes","mesh":"b","translation":[-20,0,0]},
        {"op":"node.move","id":"goes","path":[[-20,0,0],[-20,0,30]],"to":60},
        {"op":"mesh.ocean","id":"sea","wind":12,"heading_deg":90,"foam":3,"to":60,"detail":64,"reach":100,
         "floats":["raft","other","goes"]},
        {"op":"node.create","id":"sea_n","mesh":"sea"},
        {"op":"node.create","id":"foam_n","mesh":"sea_foam"}
    ])
}

#[test]
fn things_ride_the_waves_and_keep_their_way() {
    let rt = Runtime::new(Config::default());
    let at = |f: i64| json!({"kind":"inspect","frame":f});
    let v = ask(&rt, sea(), json!([at(0), at(20), at(40), at(60)]));
    assert_eq!(v["ok"], true, "{v}");
    for f in 0..4 {
        let raft = middle(&v, "raft", f);
        assert!(
            raft[1].abs() < 4.0 && raft[0].hypot(raft[2]) < 4.0,
            "{raft:?}"
        );
        let goes = middle(&v, "goes", f);
        assert!(
            (goes[2] - 10.0 * f as f64).abs() < 5.0,
            "it still moves on: {goes:?}"
        );
        // Its place under a turned parent is worked out in the world.
        let other = middle(&v, "other", f);
        assert!(
            (other[0] - 11.0).abs() < 4.0 && other[2].abs() < 4.0,
            "{other:?}"
        );
    }
    let heights: Vec<f64> = (0..4).map(|f| middle(&v, "raft", f)[1]).collect();
    let most = heights.iter().fold(f64::MIN, |a, b| a.max(*b));
    let least = heights.iter().fold(f64::MAX, |a, b| a.min(*b));
    assert!(most - least > 0.3, "it heaves: {heights:?}");

    // The water is where the raft is, at every kept shape.
    let s = rt.session("s").lock().unwrap().snapshot();
    let moves = s.meshes["sea"].moves.as_ref().unwrap();
    assert_eq!(moves.keys.len(), 21);
    for (key, frame) in [(0, 0), (20, 3)] {
        let raft = middle(&v, "raft", frame);
        let near: Vec<f64> = moves.keys[key]
            .1
            .iter()
            .map(|p| p.map(f64::from))
            .filter(|p| (p[0] - raft[0]).abs() < 1.0 && (p[2] - raft[2]).abs() < 2.0)
            .map(|p| p[1])
            .collect();
        let mean = near.iter().sum::<f64>() / near.len() as f64;
        assert!((mean - raft[1]).abs() < 0.15, "{mean} {raft:?}");
    }
    let foam = s.meshes["sea_foam"].moves.as_ref().unwrap();
    assert_eq!(foam.keys.len(), 61);
    let again = Runtime::new(Config::default());
    let w = ask(&again, sea(), json!([]));
    assert_eq!(v["scene_hash"], w["scene_hash"], "the same every time");
}

#[test]
fn a_still_sea_and_one_that_starts_again() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([
            {"op":"mesh.ocean","id":"still","wind":3,"detail":64},
            {"op":"mesh.ocean","id":"round","wind":3,"detail":48,"reach":60,"from":10,"to":100,"repeat":true}
        ]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let s = rt.session("s").lock().unwrap().snapshot();
    assert!(s.meshes["still"].moves.is_none());
    let keys = &s.meshes["round"].moves.as_ref().unwrap().keys;
    let (a, b) = (&keys[0].1, &keys[keys.len() - 1].1);
    let far = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max);
    assert!(a.iter().zip(b).all(|(a, b)| far(a, b) < 2e-3));
}

#[test]
fn what_cannot_be_is_said() {
    let rt = Runtime::new(Config::default());
    for (more, at) in [
        (json!({"wind":0}), "wind"),
        (json!({"wind":4,"height":5}), "height"),
        (json!({"detail":10}), "detail"),
        (json!({"repeat":true}), "repeat"),
        (json!({"floats":["raft"]}), "floats"),
        (json!({"floats":["raft","raft"],"to":9}), "floats/1"),
        (json!({"floats":["raft","mast"],"to":9}), "floats/1"),
        (json!({"floats":["none"],"to":9}), "floats/0"),
        (json!({"floats":["empty"],"to":9}), "floats/0"),
        (json!({"to":1000,"detail":512}), "to"),
        (json!({"at":[1e9,0,0]}), "at"),
    ] {
        let mut op = json!({"op":"mesh.ocean","id":"sea"});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let ops = json!([
            {"op":"mesh.box","id":"b"},
            {"op":"node.create","id":"raft","mesh":"b"},
            {"op":"node.create","id":"mast","mesh":"b","parent":"raft"},
            {"op":"node.create","id":"empty"},
            op
        ]);
        let v = ask(&rt, ops, json!([]));
        assert_eq!(v["error"]["path"], format!("/ops/4/{at}"), "{v}");
    }
}
