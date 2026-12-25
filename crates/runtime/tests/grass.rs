//! `grass.create`: meadows round a camera.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops}));
    serde_json::to_value(&r).unwrap()
}

fn land() -> Vec<Value> {
    json!([{"op":"mesh.terrain","id":"hills","kind":"hills","size":[120,120],"height":6,"detail":96,
            "level":[{"at":[0,0],"radius":12}],
            "roads":[{"path":[[-50,0],[50,0]],"width":4}]},
        {"op":"material.create","id":"white","base_color":[1,1,1,1]},
        {"op":"node.create","id":"ground","mesh":"hills","material":"white"},
        {"op":"node.create","id":"way","mesh":"hills_road","material":"white"},
        {"op":"camera.look_at","id":"cam","eye":[0,1.5,10],"target":[0,0.5,-10],"on":"ground"}])
    .as_array()
    .unwrap()
    .clone()
}

fn with(more: Value) -> Value {
    let mut ops = land();
    ops.extend(more.as_array().unwrap().clone());
    json!(ops)
}

#[test]
fn grass_grows_before_the_camera_and_not_on_the_road() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        with(json!([{"op":"mesh.box","id":"b","size":[3,3,3]},
            {"op":"node.create","id":"hut","mesh":"b","translation":[4,0,5]},
            {"op":"grass.create","id":"meadow","on":"ground","flowers":10,"count":30000,"avoid":["hut"]}])),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["notes"].to_string().contains("camera 'cam'"), "{v}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let m = &s.meshes["meadow_mesh"].mesh;
    assert!(m.positions.len() > 50_000, "{}", m.positions.len());
    let mut beyond = 0;
    for q in &m.positions {
        assert!(q[2] < 10.5, "behind the camera: {q:?}");
        // Blades lean over the edge of the road a little.
        assert!(q[2].abs() > 1.6 || q[0].abs() > 12.0, "on the road: {q:?}");
        assert!(
            (q[0] - 4.0).abs() > 1.3 || (q[2] - 5.0).abs() > 1.3,
            "{q:?}"
        );
        beyond += usize::from(q[2] < -2.0);
    }
    assert!(beyond > 5000, "{beyond}");
    assert!(s.materials["meadow_mat"].double_sided);
}

#[test]
fn it_sways_and_follows_a_camera_that_moves() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        with(
            json!([{"op":"camera.move","camera":"cam","keys":[{"frame":0},{"frame":60,"eye":[40,6,10],"target":[40,5,-10]}]},
            {"op":"grass.create","id":"meadow","on":"ground","count":20000,"radius":15,"wind":[4,0,0],"to":30}]),
        ),
    );
    assert_eq!(v["ok"], true, "{v}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let asset = &s.meshes["meadow_mesh"];
    let near = |x: f64| {
        let all = asset.mesh.positions.iter();
        all.filter(|q| (q[0] - x).abs() < 4.0).count()
    };
    let all = [near(0.0), near(20.0), near(40.0)];
    assert!(all.iter().all(|n| *n > 500), "{all:?}");
    assert_eq!(asset.moves.as_ref().unwrap().keys.len(), 11);
}

#[test]
fn what_cannot_grow_says_why() {
    let rt = Runtime::new(Config::default());
    let grass = |more: Value| {
        let mut op =
            json!({"op":"grass.create","id":"meadow","on":"ground","view":"cam","count":500});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        op
    };
    for (more, path, word) in [
        (json!({"on":"hills"}), "/on", "'ground' shows it"),
        (json!({"at":[0,0]}), "/at", "not both"),
        (json!({"view":"eye"}), "/view", "eye"),
        (json!({"count":0}), "/count", "1 to 300000"),
        (json!({"height":0}), "/height", "0.01"),
        (json!({"avoid":["ground"]}), "/avoid/0", "ground itself"),
        (json!({"color":[2,0,0]}), "/color", "0 to 1"),
        (json!({"to":20}), "/wind", "for wind"),
    ] {
        let v = ask(&rt, with(json!([grass(more.clone())])));
        assert_eq!(v["ok"], false, "{more}: {v}");
        let e = &v["error"];
        assert!(e["path"].as_str().unwrap().ends_with(path), "{more}: {v}");
        assert!(e.to_string().contains(word), "{more}: {v}");
    }
    // Sand: only when told its colour.
    let sand = |more: Value| {
        ask(
            &rt,
            json!([{"op":"mesh.terrain","id":"d","kind":"dunes","size":[60,60],"detail":48},
                {"op":"node.create","id":"ground","mesh":"d"},
                {"op":"camera.look_at","id":"cam","eye":[0,2,10],"target":[0,0,-10],"on":"ground"},
                grass(more)]),
        )
    };
    let v = sand(json!({}));
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("green"),
        "{v}"
    );
    let v = sand(json!({"color":[0.3,0.28,0.1]}));
    assert_eq!(v["ok"], true, "{v}");
}
