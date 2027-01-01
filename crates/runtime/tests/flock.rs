//! `flock.create` through the public request API.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn apply(rt: &Runtime, req: Value) -> Value {
    serde_json::to_value(rt.apply_value(req)).unwrap()
}

fn good(rt: &Runtime, ops: Value) -> Value {
    let r = apply(rt, json!({"version":1,"scene":"s","ops":ops}));
    assert_eq!(r["ok"], true, "{r:#}");
    r
}

fn bad(rt: &Runtime, op: Value, path: &str) {
    let r = apply(rt, json!({"version":1,"scene":"s","ops":[op]}));
    assert_eq!(r["ok"], false, "{op}");
    assert_eq!(r["error"]["path"], path, "{r:#}");
}

/// Middles of the nodes whose names `which` takes, at a frame.
fn at(rt: &Runtime, frame: i64, which: impl Fn(&str) -> bool) -> Vec<[f64; 3]> {
    let r = apply(
        rt,
        json!({"version":1,"scene":"s","outputs":[{"kind":"inspect","frame":frame}]}),
    );
    let nodes = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    nodes
        .iter()
        .filter(|n| which(n["id"].as_str().unwrap()) && n["world_bounds"].is_object())
        .map(|n| {
            let v = |side: &str, k: usize| n["world_bounds"][side][k].as_f64().unwrap();
            [0, 1, 2].map(|k| (v("min", k) + v("max", k)) / 2.0)
        })
        .collect()
}

fn far(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

fn one_of(prefix: &str) -> impl Fn(&str) -> bool + '_ {
    move |id| {
        id.strip_prefix(prefix)
            .is_some_and(|n| n.parse::<u32>().is_ok())
    }
}

#[test]
fn fish_stay_in_their_tank_and_flee() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"flock.create","id":"fish","kind":"fish","count":40,"at":[0,1,0],
                "within":[3,1.6,2],"size":0.1,"to":90},
            {"op":"flock.create","id":"fish2","kind":"fish","count":40,"at":[0,1,0],
                "within":[3,1.6,2],"size":0.1,"to":90,"avoid":[],"seed":2}
        ]),
    );
    for f in [0, 45, 90] {
        let all = at(&rt, f, one_of("fish_"));
        assert_eq!(all.len(), 40);
        for p in all {
            assert!(
                p[0].abs() < 1.65 && (p[1] - 1.0).abs() < 0.9 && p[2].abs() < 1.15,
                "{p:?}"
            );
        }
    }
    // The same place without and with something to be afraid of.
    good(
        &rt,
        json!([
            {"op":"mesh.sphere","id":"b","radius":0.1},
            {"op":"node.create","id":"shark","mesh":"b","translation":[-4,1,0]},
            {"op":"track.set","node":"shark","path":"translation","keys":[[0,[-3,1,0]],[90,[3,1,0]]]},
            {"op":"flock.create","id":"shy","kind":"fish","count":40,"at":[0,1,0],
                "within":[3,1.6,2],"size":0.1,"to":90,"avoid":[],"flee":["shark"]}
        ]),
    );
    for f in [30, 45, 60] {
        let shark = at(&rt, f, |id| id == "shark")[0];
        let near = at(&rt, f, one_of("shy_"))
            .into_iter()
            .map(|p| far(p, shark))
            .fold(f64::MAX, f64::min);
        assert!(near > 0.2, "{f} {near}");
    }
}

#[test]
fn a_flock_follows_and_one_of_your_own_flies() {
    let rt = Runtime::new(Config::default());
    let r = good(
        &rt,
        json!([
            {"op":"mesh.box","id":"b","size":[1,0.2,2]},
            {"op":"node.create","id":"boat","mesh":"b"},
            {"op":"track.set","node":"boat","path":"translation","keys":[[0,[0,0,0]],[120,[20,0,0]]]},
            {"op":"flock.create","id":"gulls","kind":"gull","count":12,"follow":"boat","to":120},
            {"op":"node.create","id":"drone","mesh":"b","translation":[50,0,50],"scale":[0.2,0.2,0.2]},
            {"op":"node.create","id":"rotor","mesh":"b","parent":"drone","translation":[0,0.2,0]},
            {"op":"flock.create","id":"swarm","node":"drone","count":5,"path":[[0,20,0],[30,20,0]],
                "order":"line","to":120}
        ]),
    );
    assert!(
        r["notes"][0].as_str().unwrap().contains("gulls_12"),
        "{r:#}"
    );
    for f in [0, 60, 120] {
        let boat = at(&rt, f, |id| id == "boat")[0];
        for p in at(&rt, f, one_of("gulls_")) {
            assert!(far(p, [boat[0], 4.0, boat[2]]) < 16.0, "{f} {p:?} {boat:?}");
        }
    }
    let all = at(&rt, 119, |id| {
        id.starts_with("swarm_") && id.ends_with("_it")
    });
    assert_eq!(all.len(), 5);
    assert!((all[0][0] - 30.0).abs() < 1.5, "{all:?}");
    assert!(all.windows(2).all(|w| w[0][0] > w[1][0]), "{all:?}");
    // The parts come along, and the first stays where it was.
    assert_eq!(at(&rt, 60, |id| id.contains("rotor")).len(), 6);
    assert!(far(at(&rt, 60, |id| id == "drone")[0], [50.0, 0.0, 50.0]) < 0.1);
    // Gone with its root.
    good(
        &rt,
        json!([{"op":"node.delete","id":"swarm","recursive":true}]),
    );
    assert!(at(&rt, 0, |id| id.starts_with("swarm")).is_empty());
}

#[test]
fn mistakes_are_named() {
    let rt = Runtime::new(Config::default());
    let f = |more: Value| {
        let mut op = json!({"op":"flock.create","id":"f","kind":"bird"});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        op
    };
    bad(&rt, f(json!({"count":0})), "/ops/0/count");
    bad(&rt, f(json!({"kind":null})), "/ops/0/kind");
    bad(&rt, f(json!({"follow":"nobody"})), "/ops/0/follow");
    bad(&rt, f(json!({"flee":["nobody"]})), "/ops/0/flee/0");
    bad(&rt, f(json!({"path":[[0,0,0]]})), "/ops/0/path");
    bad(&rt, f(json!({"path":[[0,0,0],[0,0,0]]})), "/ops/0/path/1");
    bad(
        &rt,
        f(json!({"path":[[0,0,0],[9,0,0]],"within":[9,9,9]})),
        "/ops/0/path",
    );
    bad(&rt, f(json!({"within":[9,0.1,9]})), "/ops/0/within");
    bad(&rt, f(json!({"count":600,"to":900})), "/ops/0/to");
    bad(&rt, f(json!({"to":-5})), "/ops/0/to");
    bad(&rt, f(json!({"colors":[]})), "/ops/0/colors");
    bad(&rt, f(json!({"speed":0})), "/ops/0/speed");
    let n = json!({"version":1,"scene":"s","outputs":[{"kind":"inspect"}]});
    let r = apply(&rt, n);
    assert_eq!(r["outputs"][0]["inspect"]["counts"]["nodes"], 0, "{r:#}");
}
