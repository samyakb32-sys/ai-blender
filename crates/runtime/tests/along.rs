//! `mesh.sweep`, `node.move` and patterns along a path through the public request API.

use engine3d_runtime::{Config, Runtime};
use glam::{DQuat, DVec3};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn good(rt: &Runtime, ops: Value) -> Value {
    let v = run(rt, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["warnings"], json!([]));
    v
}

/// Where a node is at a frame, and how it is turned.
fn spot(rt: &Runtime, id: &str, frame: i64) -> (DVec3, DQuat) {
    let v = run(
        rt,
        json!([]),
        json!([{"kind":"inspect","nodes":[id],"frame":frame}]),
    );
    let n = &v["outputs"][0]["inspect"]["nodes"][0];
    let at = |k: &str, i: usize| n[k][i].as_f64().unwrap();
    (
        DVec3::from_array([0, 1, 2].map(|i| at("world_translation", i))),
        DQuat::from_array([0, 1, 2, 3].map(|i| at("world_rotation", i))),
    )
}

/// A cart 2 m long on four wheels of 0.3 m, with its origin on the ground.
fn cart() -> Vec<Value> {
    let mut ops = vec![
        json!({"op":"mesh.box","id":"box","size":[1,0.4,2]}),
        json!({"op":"mesh.cylinder","id":"round","radius":0.3,"height":0.1,"axis":"x"}),
        json!({"op":"node.create","id":"cart"}),
        json!({"op":"node.create","id":"bed","mesh":"box","parent":"cart","translation":[0,0.6,0]}),
    ];
    for (id, x, z) in [
        ("fl", 0.5, 0.7),
        ("fr", -0.5, 0.7),
        ("rl", 0.5, -0.7),
        ("rr", -0.5, -0.7),
    ] {
        ops.push(json!({"op":"node.create","id":id,"mesh":"round","parent":"cart","translation":[x,0.3,z]}));
    }
    ops
}

#[test]
fn drives_with_rolling_wheels_and_arrives() {
    let rt = Runtime::new(Config::default());
    let mut ops = cart();
    ops.push(
        json!({"op":"node.move","id":"cart","path":[[0,0,0],[0,0,10],[10,0,20]],"from":10,
        "speed":5,"wheels":["fl","fr","rl","rr"],"steers":["fl","fr"]}),
    );
    let v = good(&rt, json!(ops));
    let note = v["notes"][0].as_str().unwrap();
    assert!(
        note.contains("at 5.0") && note.contains("frames 10-"),
        "{note}"
    );
    let end: i64 = note
        .split("10-")
        .nth(1)
        .unwrap()
        .split(',')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(spot(&rt, "cart", 0).0.length() < 1e-9);
    let (at, turn) = spot(&rt, "cart", end);
    assert!((at - DVec3::new(10.0, 0.0, 20.0)).length() < 1e-6, "{at}");
    // It faces where it went, and has set off gently.
    assert!((turn * DVec3::Z).x > 0.5, "{turn}");
    assert!(spot(&rt, "cart", 13).0.z < 0.1);
    // A wheel turns by the way it went over its radius, forwards.
    let (a, b) = (spot(&rt, "rl", 60), spot(&rt, "rl", 61));
    let gone = (spot(&rt, "cart", 61).0 - spot(&rt, "cart", 60).0).length();
    let q = b.1 * a.1.inverse();
    let (axis, angle) = q.to_axis_angle();
    assert!((angle - gone / 0.3).abs() < 0.01, "{angle} {gone}");
    let left = spot(&rt, "cart", 60).1 * DVec3::X;
    assert!(axis.dot(left) > 0.99, "{axis}");
    // The front ones steer into the curve to the left, by a little more than the others.
    let axle = |id: &str| spot(&rt, id, 75).1 * DVec3::X;
    let turned = axle("rl").cross(axle("fl")).y;
    assert!((0.01..0.5).contains(&turned), "{turned}");
}

#[test]
fn follows_the_ground() {
    let rt = Runtime::new(Config::default());
    let mut ops = cart();
    // A slope of 15 degrees up along +Z.
    ops.push(json!({"op":"mesh.box","id":"slab","size":[40,2,80]}));
    ops.push(json!({"op":"node.create","id":"hill","mesh":"slab","rotation_euler_deg":[-15,0,0]}));
    ops.push(json!({"op":"node.move","id":"cart","path":[[-3,0,-10],[3,0,0],[0,0,10]],"to":90,"on":["hill"]}));
    good(&rt, json!(ops));
    let n = DQuat::from_rotation_x((-15f64).to_radians()) * DVec3::Y;
    for f in [0, 20, 45, 77, 90] {
        let (at, turn) = spot(&rt, "cart", f);
        assert!((at.dot(n) - 1.0).abs() < 1e-3, "{f}: {}", at.dot(n));
        assert!((turn * DVec3::Y - n).length() < 1e-3, "{f}: {turn}");
    }
}

#[test]
fn a_train_keeps_together_and_a_bike_leans() {
    let rt = Runtime::new(Config::default());
    let ring: Vec<[f64; 3]> = (0..9)
        .map(|i| f64::from(i % 8) * std::f64::consts::FRAC_PI_4)
        .map(|a| [10.0 * a.sin(), 0.0, 10.0 * a.cos()])
        .collect();
    let go = |id: &str, more: Value| {
        let mut o = json!({"op":"node.move","id":id,"path":ring,"speed":8,"laps":2});
        o.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        o
    };
    good(
        &rt,
        json!([
            {"op":"node.create","id":"engine"}, {"op":"node.create","id":"wagon"},
            {"op":"node.create","id":"bike"},
            go("engine", json!({})), go("wagon", json!({"offset":-3})), go("bike", json!({"lean":1})),
        ]),
    );
    for f in [0, 100, 300] {
        let (a, b) = (spot(&rt, "engine", f).0, spot(&rt, "wagon", f).0);
        assert!(((a - b).length() - 3.0).abs() < 0.03, "{f}: {a} {b}");
    }
    // Going round to the left: over to the middle of the ring, by atan(v2 / r g).
    let (at, turn) = spot(&rt, "bike", 100);
    let up = turn * DVec3::Y;
    assert!(up.dot(at.normalize()) < 0.0, "{at} {up}");
    let angle = up.y.acos().to_degrees();
    let right = (8.0f64 * 8.0 / 98.1).atan().to_degrees();
    assert!((angle - right).abs() < 2.0, "{angle} {right}");
}

#[test]
fn copies_stand_along_a_path() {
    let rt = Runtime::new(Config::default());
    let v = good(
        &rt,
        json!([
            {"op":"mesh.box","id":"m","size":[0.1,1,0.1]},
            {"op":"node.create","id":"post","mesh":"m","translation":[2,0.5,0]},
            {"op":"node.pattern","id":"post","pattern":{"kind":"path","path":[[0,0,0],[10,0,0]],"spacing":2.5}},
        ]),
    );
    let made = v["created"].as_array().unwrap();
    assert_eq!(made.len(), 6, "{v}");
    // Two metres to the left of a path along +X is towards -Z.
    assert!((spot(&rt, "post", 0).0 - DVec3::new(0.0, 0.5, -2.0)).length() < 1e-9);
    assert!((spot(&rt, "post_4", 0).0 - DVec3::new(10.0, 0.5, -2.0)).length() < 1e-9);
}

#[test]
fn sweeps_and_says_what_is_wrong() {
    let rt = Runtime::new(Config::default());
    let bar = json!([[-0.1, 0], [0.1, 0], [0.1, 0.1], [-0.1, 0.1]]);
    let frame = json!([[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 0]]);
    good(
        &rt,
        json!([{"op":"mesh.sweep","id":"frame","outline":bar,"path":frame,"smooth":false,"up":[0,0,1]},
            {"op":"node.create","id":"n","mesh":"frame"}]),
    );
    let one = [[0, 0, 0], [0, 0, 5]];
    for (op, path) in [
        (
            json!({"op":"mesh.sweep","id":"a","outline":bar,"path":frame,"smooth":false}),
            "/ops/0/up",
        ),
        (
            json!({"op":"mesh.sweep","id":"a","outline":bar,"path":one,"sizes":[1]}),
            "/ops/0/sizes",
        ),
        (
            json!({"op":"mesh.sweep","id":"a","outline":bar,"path":one,"dash":[1,0]}),
            "/ops/0/dash",
        ),
        (
            json!({"op":"node.move","id":"n","path":one}),
            "/ops/0/speed",
        ),
        (
            json!({"op":"node.move","id":"n","path":one,"to":0}),
            "/ops/0/to",
        ),
        (
            json!({"op":"node.move","id":"n","path":one,"to":9,"laps":2}),
            "/ops/0/laps",
        ),
        (
            json!({"op":"node.move","id":"n","path":[[0,0,0]],"to":9}),
            "/ops/0/path",
        ),
        (
            json!({"op":"node.move","id":"n","path":one,"to":9,"wheels":["n"]}),
            "/ops/0/wheels/0",
        ),
        (
            json!({"op":"node.move","id":"n","path":one,"to":9,"on":["n"]}),
            "/ops/0/on/0",
        ),
        (
            json!({"op":"node.move","id":"n","path":one,"speed":0.001}),
            "/ops/0/path",
        ),
        (
            json!({"op":"node.pattern","id":"n","pattern":{"kind":"path","path":one}}),
            "/ops/0/pattern/count",
        ),
    ] {
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{op}");
        assert_eq!(v["error"]["path"], path, "{v}");
    }
}
