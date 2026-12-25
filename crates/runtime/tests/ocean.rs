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
    assert_eq!(foam.keys.len(), 21);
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

/// Points of a mesh at one of its kept shapes.
fn shape(rt: &Runtime, mesh: &str, key: usize) -> Vec<[f32; 3]> {
    let s = rt.session("s").lock().unwrap().snapshot();
    let moves = s.meshes[mesh].moves.as_ref().unwrap();
    moves.keys[key].1.clone()
}

#[test]
fn waves_break_on_the_land() {
    let rt = Runtime::new(Config::default());
    let ops = |at: f64| {
        json!([
            // A slope that comes out of the water at x = 0.
            {"op":"mesh.box","id":"b","size":[160,2,160]},
            {"op":"node.create","id":"beach","mesh":"b","translation":[0,-1,0],"rotation_euler_deg":[0,0,3]},
            {"op":"mesh.ocean","id":"sea","wind":7,"heading_deg":90,"foam":1,"to":150,"detail":128,"reach":70,
             "at":[at,0,0],"shore":["beach"]},
            {"op":"node.create","id":"sea_n","mesh":"sea","material":"sea_mat"},
            {"op":"node.create","id":"foam_n","mesh":"sea_foam","material":"sea_foam_mat"}
        ])
    };
    let v = ask(&rt, ops(-8.0), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["warnings"].as_array().is_none_or(Vec::is_empty), "{v}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let mesh = &s.meshes["sea"].mesh;
    assert_eq!(mesh.colors.len(), mesh.positions.len());
    // Foam of the surf is near the land, and the edge of the water goes up and down.
    let edges: Vec<f64> = (0..=50)
        .map(|k| {
            let wet = |p: &[f32; 3]| f64::from(p[1]) > f64::from(p[0]) * 3f64.to_radians().tan();
            shape(&rt, "sea", k)
                .iter()
                .filter(|p| p[2].abs() < 6.0 && p[0].abs() < 25.0 && wet(p))
                .map(|p| f64::from(p[0]))
                .fold(f64::MIN, f64::max)
        })
        .collect();
    let most = edges.iter().fold(f64::MIN, |a, b| a.max(*b));
    let least = edges.iter().fold(f64::MAX, |a, b| a.min(*b));
    assert!(most > 1.0 && most < 15.0 && most - least > 2.0, "{edges:?}");
    let foam = shape(&rt, "sea_foam", 20);
    let near = foam.iter().filter(|p| (-25.0..6.0).contains(&p[0])).count();
    assert!(near * 2 > foam.len(), "{near} of {}", foam.len());

    // Far from any edge of land and water it says so.
    let rt = Runtime::new(Config::default());
    let v = ask(&rt, ops(-5000.0), json!([]));
    assert!(
        v["warnings"][0]
            .as_str()
            .unwrap()
            .contains("no waves break"),
        "{v}"
    );
}

#[test]
fn boats_that_go_leave_a_wake() {
    let made = |wake: f64| {
        let rt = Runtime::new(Config::default());
        let v = ask(
            &rt,
            json!([
                {"op":"mesh.box","id":"b","size":[2,1.4,6]},
                {"op":"node.create","id":"boat","mesh":"b"},
                {"op":"node.move","id":"boat","path":[[0,0,0],[0,0,20]],"to":150},
                {"op":"mesh.ocean","id":"sea","wind":2,"to":150,"detail":160,"reach":60,"floats":["boat"],"wake":wake}
            ]),
            json!([]),
        );
        assert_eq!(v["ok"], true, "{v}");
        shape(&rt, "sea", 50)
    };
    let (with, without) = (made(1.0), made(0.0));
    let apart = |from: f32, to: f32| {
        with.iter()
            .zip(&without)
            .filter(|(a, _)| (from..to).contains(&a[2]) && a[0].abs() < 8.0)
            .map(|(a, b)| (a[1] - b[1]).abs())
            .fold(0.0, f32::max)
    };
    let behind = apart(-5.0, 14.0);
    assert!((0.05..1.0).contains(&behind), "{behind}");
    assert!(apart(28.0, 50.0) < 0.2 * behind, "{}", apart(28.0, 50.0));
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
        (json!({"shore":["raft","none"]}), "shore/1"),
        (json!({"wake":9}), "wake"),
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
