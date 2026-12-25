//! `mesh.terrain`, and `node.scatter` over it, through whole requests.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops}));
    serde_json::to_value(&r).unwrap()
}

#[test]
fn a_valley_with_a_road_a_house_place_and_trees_that_keep_off_it() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([
            {"op":"mesh.terrain","id":"land","kind":"valley","size":[300,300],"detail":96,
             "level":[{"at":[-30,40],"radius":12,"height":3}],
             "roads":[{"path":[[0,140],[10,0],[0,-140]],"width":8}]},
            {"op":"node.create","id":"land_n","mesh":"land"},
            {"op":"node.create","id":"road","mesh":"land_road"},
            {"op":"mesh.box","id":"b","size":[1,4,1]},
            {"op":"node.create","id":"tree","mesh":"b"},
            {"op":"node.scatter","id":"tree","on":"land_n","count":400,"between_y":[0.5,30],
             "avoid":["road"],"clear":2,"groves":40}
        ]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let note = v["notes"][0].as_str().unwrap();
    assert!(note.contains("level at [-30, 3.00, 40]"), "{note}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let land = &s.meshes["land"].mesh;
    assert_eq!(land.positions.len(), 97 * 97);
    assert_eq!(land.colors.len(), land.positions.len());
    // Along the road's middle, by its two sides.
    let road = &s.meshes["land_road"].mesh.positions;
    let mut placed = 0;
    for (id, n) in &s.nodes {
        if !id.starts_with("tree") {
            continue;
        }
        placed += 1;
        let [x, y, z] = n.local.translation;
        assert!((0.4..32.1).contains(&y), "{id} {y}");
        let near = road
            .chunks_exact(2)
            .map(|p| [(p[0][0] + p[1][0]) / 2.0, (p[0][2] + p[1][2]) / 2.0])
            .map(|m| (m[0] - x).hypot(m[1] - z))
            .fold(f64::MAX, f64::min);
        assert!(
            near > 5.5,
            "{id} stands {near} m from the middle of the road"
        );
    }
    assert!(placed > 200, "{placed}");
}

#[test]
fn an_island_lies_in_the_sea_and_colours_can_be_left_out() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([{"op":"mesh.terrain","id":"i","kind":"island","detail":64,"colors":false}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let m = &s.meshes["i"].mesh;
    assert!(m.colors.is_empty());
    let half = 200.0;
    for p in &m.positions {
        let edge = p[0].abs().max(p[2].abs()) > half - 0.01;
        assert!(!edge || p[1] < 0.0, "the sea is all round it: {p:?}");
    }
}

#[test]
fn what_cannot_be_is_said() {
    let rt = Runtime::new(Config::default());
    for (more, at) in [
        (json!({"size":[0.1,5]}), "size"),
        (json!({"size":[10,900]}), "size"),
        (json!({"height":-1}), "height"),
        (json!({"height":9000}), "height"),
        (json!({"detail":2000}), "detail"),
        (json!({"wear":9}), "wear"),
        (json!({"level":[{"at":[500,0],"radius":5}]}), "level/0/at"),
        (json!({"level":[{"at":[0,0],"radius":0}]}), "level/0/radius"),
        (json!({"roads":[{"path":[[0,0]]}]}), "roads/0/path"),
        (json!({"roads":[{"path":[[0,0],[0,0]]}]}), "roads/0/path"),
        (
            json!({"roads":[{"path":[[0,0],[0,900]]}]}),
            "roads/0/path/1",
        ),
        (
            json!({"roads":[{"path":[[0,0],[0,90]],"width":300}]}),
            "roads/0/width",
        ),
    ] {
        let mut op = json!({"op":"mesh.terrain","id":"l","kind":"hills"});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = ask(&rt, json!([op]));
        assert_eq!(v["error"]["path"], format!("/ops/0/{at}"), "{v}");
    }
    for (more, at) in [
        (json!({"between_y":[5,1]}), "between_y"),
        (json!({"between_y":[50,60]}), "on"),
        (json!({"groves":0}), "groves"),
        (json!({"clear":-1}), "clear"),
        (json!({"avoid":["none"]}), "avoid/0"),
        (json!({"avoid":["p"]}), "avoid/0"),
        (json!({"avoid":["t"]}), "avoid/0"),
    ] {
        let mut op = json!({"op":"node.scatter","id":"t","on":"p","count":3});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = ask(
            &rt,
            json!([
                {"op":"mesh.plane","id":"m","size":[9,9]},
                {"op":"node.create","id":"p","mesh":"m"},
                {"op":"node.create","id":"t","mesh":"m"},
                op
            ]),
        );
        assert_eq!(v["error"]["path"], format!("/ops/3/{at}"), "{v}");
    }
}
