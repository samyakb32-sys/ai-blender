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

/// How low each of them is at a frame, and where.
fn feet(rt: &Runtime, id: &str, count: usize, frame: i64) -> Vec<[f64; 3]> {
    let r = apply(
        rt,
        json!({"version":1,"scene":"s","outputs":[{"kind":"inspect","frame":frame}]}),
    );
    let nodes = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    (1..=count)
        .map(|i| {
            let own = [format!("{id}_{i}_leg_l"), format!("{id}_{i}_leg_r")];
            let legs = nodes.iter().filter(|n| own.iter().any(|o| n["id"] == **o));
            let b: Vec<_> = legs.map(|n| &n["world_bounds"]).collect();
            assert_eq!(b.len(), 2, "{id}_{i}");
            let v = |b: &Value, s: &str, k: usize| b[s][k].as_f64().unwrap();
            let mid = |k| {
                b.iter()
                    .map(|b| v(b, "min", k) + v(b, "max", k))
                    .sum::<f64>()
                    / 4.0
            };
            let low = b.iter().map(|b| v(b, "min", 1)).fold(f64::MAX, f64::min);
            [mid(0), low, mid(2)]
        })
        .collect()
}

#[test]
fn birds_come_down_to_wires_and_leave_again() {
    let rt = Runtime::new(Config::default());
    let wire = |k: f64| json!([[-7, 6.6, k], [0, 6.3, k], [7, 6.6, k]]);
    let r = good(
        &rt,
        json!([
            {"op":"mesh.tube","id":"a","path":wire(0.0),"radius":0.012},
            {"op":"mesh.tube","id":"b","path":wire(0.8),"radius":0.012},
            {"op":"node.create","id":"wire","mesh":"a"},
            {"op":"node.create","id":"wire2","mesh":"b"},
            {"op":"flock.create","id":"birds","kind":"bird","count":24,"at":[0,11,-6],
                "rest":{"on":["wire","wire2"],"from":20,"until":280},"to":360,"seed":5}
        ]),
    );
    let by = r["notes"][1].as_str().unwrap();
    assert!(by.contains("all 24 sit by frame"), "{r:#}");
    let sit = feet(&rt, "birds", 24, 275);
    for p in &sit {
        assert!((6.27..6.65).contains(&p[1]), "{p:?}");
        let off = p[2].abs().min((p[2] - 0.8).abs());
        assert!(off < 0.03, "{p:?}");
    }
    for (i, a) in sit.iter().enumerate() {
        for b in &sit[..i] {
            assert!(far(*a, *b) > 0.1, "{a:?} {b:?}");
        }
    }
    let up = feet(&rt, "birds", 24, 350);
    assert!(up.iter().zip(&sit).all(|(a, b)| far(*a, *b) > 1.0));
    // Nobody jumps.
    let all: Vec<_> = (0..=360).map(|f| at(&rt, f, one_of("birds_"))).collect();
    assert!(all.iter().all(|a| a.len() == 24));
    for (f, w) in all.windows(2).enumerate() {
        for (a, b) in w[0].iter().zip(&w[1]) {
            assert!(far(*a, *b) < 0.95, "{f} {}", far(*a, *b));
        }
    }
}

#[test]
fn pigeons_sit_on_the_ground_until_a_dog_runs_in() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"animal.create","id":"dog","kind":"dog","at":[14,0,0],"facing_deg":-90},
            {"op":"character.move","character":"dog","from":30,
                "steps":[{"kind":"run","to":[-10,0,0],"speed":6}]},
            {"op":"flock.create","id":"p","kind":"pigeon","count":20,"at":[0,8,0],"rest":{},
                "flee":["dog"],"to":150,"seed":3}
        ]),
    );
    let first = feet(&rt, "p", 20, 0);
    assert!(first.iter().all(|p| p[1].abs() < 0.03), "{first:?}");
    let still = feet(&rt, "p", 20, 40);
    for (a, b) in first.iter().zip(&still) {
        assert!(far(*a, *b) < 0.2, "{a:?} {b:?}");
    }
    let gone = feet(&rt, "p", 20, 150);
    assert!(gone.iter().all(|p| p[1] > 0.5), "{gone:?}");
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
    bad(&rt, f(json!({"kind":"bat","rest":{}})), "/ops/0/rest");
    let rest = |r: Value| f(json!({ "rest": r }));
    bad(&rt, rest(json!({"on":["nobody"]})), "/ops/0/rest/on/0");
    bad(&rt, rest(json!({"on":[]})), "/ops/0/rest/on");
    bad(&rt, rest(json!({"from":-5})), "/ops/0/rest/from");
    bad(
        &rt,
        rest(json!({"from":50,"until":50})),
        "/ops/0/rest/until",
    );
    bad(&rt, rest(json!({"spread":0})), "/ops/0/rest/spread");
    bad(&rt, rest(json!({"shy":-1})), "/ops/0/rest/shy");
    let n = json!({"version":1,"scene":"s","outputs":[{"kind":"inspect"}]});
    let r = apply(&rt, n);
    assert_eq!(r["outputs"][0]["inspect"]["counts"]["nodes"], 0, "{r:#}");
}
