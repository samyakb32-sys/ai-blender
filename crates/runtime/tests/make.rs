//! Outlines, letters, raw polygons, noise, patterns, scattering and moving pictures through
//! the runtime.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Response {
    rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}))
}

fn nodes(r: &Response) -> Vec<Value> {
    let v = serde_json::to_value(r).unwrap();
    assert!(r.ok, "{v}");
    let mut n = v["outputs"][0]["inspect"]["nodes"]
        .as_array()
        .unwrap()
        .clone();
    n.sort_by_key(|n| n["id"].as_str().unwrap().to_owned());
    n
}

fn wall() -> Value {
    json!({"op":"mesh.extrude","id":"wall","outline":[[-2,0],[2,0],[2,2.5],[-2,2.5]],
        "holes":[[[-0.5,1],[0.5,1],[0.5,2],[-0.5,2]]],"depth":0.2})
}

#[test]
fn outlines_and_letters_are_solids_that_work_in_other_ops() {
    let rt = Runtime::new(Config::default());
    let r = run(
        &rt,
        json!([wall(),
            {"op":"mesh.bevel","id":"soft","source":"wall","edges":{"between":["front","hole"]},"width":0.02},
            {"op":"mesh.text","id":"word","text":"Go!","size":0.3,"depth":0.3},
            {"op":"mesh.boolean","id":"cut","operation":"difference","base":"wall",
             "tools":[{"mesh":"word","translation":[0,0.5,0.1]}]},
            {"op":"mesh.extrude","id":"disc","smooth":true,"outline":[[1,0],[0,1],[-1,0],[0,-1]],"depth":1,"axis":"y"},
            {"op":"node.create","id":"a","mesh":"wall"},{"op":"node.create","id":"b","mesh":"soft"},
            {"op":"node.create","id":"c","mesh":"word"},{"op":"node.create","id":"d","mesh":"cut"},
            {"op":"node.create","id":"e","mesh":"disc"}]),
        json!([{"kind":"inspect"}]),
    );
    let n = nodes(&r);
    for n in &n {
        assert_eq!(n["topology"]["closed_manifold"], true, "{n}");
    }
    let volume = |i: usize| {
        n[i]["topology"]["volume"]
            .as_f64()
            .or(n[i]["volume"].as_f64())
            .unwrap()
    };
    assert!((volume(0) - 1.8).abs() < 1e-9);
    assert!(volume(1) < 1.8 && volume(3) < 1.8 - 0.01);
    assert!(
        (volume(4) - std::f64::consts::PI).abs() < 0.03,
        "a round disc"
    );
}

#[test]
fn mistakes_name_the_field() {
    let rt = Runtime::new(Config::default());
    let square = json!([[0, 0], [1, 0], [1, 1], [0, 1]]);
    for (op, path) in [
        (
            json!({"op":"mesh.extrude","id":"a","outline":[[0,0],[1,1],[1,0],[0,1]],"depth":1}),
            "/ops/0/outline",
        ),
        (
            json!({"op":"mesh.extrude","id":"a","outline":square,"holes":[[[2,2],[3,2],[3,3]]],"depth":1}),
            "/ops/0/holes/0",
        ),
        (
            json!({"op":"mesh.extrude","id":"a","outline":square,"holes":[[[0,0],[0.5,0.2],[0.2,0.5]]],"depth":1}),
            "/ops/0/holes/0",
        ),
        (
            json!({"op":"mesh.extrude","id":"a","outline":[[0,0],[1,0]],"depth":1}),
            "/ops/0/outline",
        ),
        (
            json!({"op":"mesh.text","id":"a","text":"\u{4e2d}"}),
            "/ops/0/text",
        ),
        (
            json!({"op":"mesh.polygons","id":"a","vertices":[[0,0,0],[1,0,0],[0,1,0]],"faces":[[0,1,3]]}),
            "/ops/0/faces/0",
        ),
        (
            json!({"op":"texture.create","id":"a","pattern":{"kind":"bricks","colors":[[0,0,0],[1,1,1]]}}),
            "/ops/0/pattern/colors",
        ),
        (
            json!({"op":"texture.create","id":"a","pattern":{"kind":"checker","repeat":3}}),
            "/ops/0/pattern/repeat",
        ),
    ] {
        let r = run(&rt, json!([op]), json!([]));
        assert_eq!(r.error.unwrap().path.as_deref(), Some(path));
    }
    let hint = run(&rt, json!([{"op":"mesh.terrain","id":"a"}]), json!([]));
    assert!(hint.error.unwrap().hint.unwrap().contains("mesh.displace"));
}

#[test]
fn scattered_copies_stand_on_the_surface_apart_from_each_other() {
    let rt = Runtime::new(Config::default());
    let ops = json!([{"op":"mesh.plane","id":"flat","size":[10,10],"divisions":40},
        {"op":"mesh.displace","id":"hills","source":"flat","height":1,"scale":4,"along":"up"},
        {"op":"mesh.box","id":"box","size":[0.1,0.4,0.1]},
        {"op":"node.create","id":"land","mesh":"hills","translation":[5,2,0]},
        {"op":"node.create","id":"group","translation":[0,0,3],"rotation_euler_deg":[0,90,0]},
        {"op":"node.create","id":"post","mesh":"box","parent":"group"},
        {"op":"node.scatter","id":"post","on":"land","count":60,"min_distance":0.6,"seed":3}]);
    let r = run(
        &rt,
        ops.clone(),
        json!([{"kind":"inspect"},{"kind":"check"}]),
    );
    let all = nodes(&r);
    let at: Vec<[f64; 3]> = all
        .iter()
        .filter(|n| n["id"].as_str().unwrap().starts_with("post"))
        .map(|n| {
            let b = &n["world_bounds"];
            let v = |k: &str, i: usize| b[k][i].as_f64().unwrap();
            [
                (v("min", 0) + v("max", 0)) / 2.0,
                v("min", 1),
                (v("min", 2) + v("max", 2)) / 2.0,
            ]
        })
        .collect();
    assert_eq!(at.len(), 60);
    for (i, a) in at.iter().enumerate() {
        assert!((0.0..=10.0).contains(&a[0]) && (-5.0..=5.0).contains(&a[2]));
        assert!((2.0..=3.0).contains(&a[1]), "{a:?}");
        for b in &at[..i] {
            let d: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
            assert!(d.sqrt() > 0.6 - 1e-6);
        }
    }
    let v = serde_json::to_value(&r).unwrap();
    let issues = v["outputs"][1]["check"]["issues"].as_array().unwrap();
    let clash = issues.iter().find(|i| i["code"] == "INTERSECTING");
    assert_eq!(clash, None, "posts on a hill are fine");
    // The same request gives the same scene.
    let again = Runtime::new(Config::default());
    assert_eq!(run(&again, ops, json!([])).scene_hash, r.scene_hash);
}

#[test]
fn patterns_are_png_textures() {
    let rt = Runtime::new(Config::default());
    for kind in [
        "checker", "stripes", "dots", "tiles", "bricks", "wood", "planks", "marble", "noise",
        "cells",
    ] {
        for map in ["color", "normal", "roughness"] {
            let id = format!("{kind}_{map}");
            let r = run(
                &rt,
                json!([{"op":"texture.create","id":id,"pattern":{"kind":kind,"map":map,"size":64}}]),
                json!([]),
            );
            assert!(r.ok, "{:?}", r.error);
        }
    }
}
