//! `node.break` and things that hold together in `physics.simulate`, through whole requests.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> (Response, Value) {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    let v = serde_json::to_value(&r).unwrap();
    (r, v)
}

fn new() -> Runtime {
    Runtime::new(Config::default())
}

fn block(at: [f64; 3], size: [f64; 3], cut: Value) -> Value {
    let mut cut = cut;
    cut["op"] = json!("node.break");
    cut["id"] = json!("n");
    json!([{"op":"mesh.box","id":"m","size":[1,1,1]},{"op":"material.create","id":"red"},
        {"op":"node.create","id":"n","mesh":"m","translation":at,"scale":size}, cut])
}

fn and(ops: Value, more: Value) -> Value {
    let mut all = ops.as_array().unwrap().clone();
    all.extend(more.as_array().unwrap().iter().cloned());
    json!(all)
}

/// Height and width of every node with a mesh at a frame.
fn shown(rt: &Runtime, frame: i64) -> Vec<(String, f64, f64)> {
    let (r, v) = run(rt, json!([]), json!([{"kind":"inspect","frame":frame}]));
    assert!(r.ok, "{v}");
    let nodes = v["outputs"][0]["inspect"]["nodes"]
        .as_array()
        .unwrap()
        .clone();
    let with = nodes.iter().filter(|n| n["mesh"].is_string());
    with.map(|n| {
        let b = &n["world_bounds"];
        let at = |e: &str, k: usize| b[e][k].as_f64().unwrap();
        let wide = (0..3)
            .map(|k| at("max", k) - at("min", k))
            .fold(0.0, f64::max);
        let id = n["id"].as_str().unwrap().to_owned();
        (id, (at("min", 1) + at("max", 1)) / 2.0, wide)
    })
    .collect()
}

#[test]
fn pieces_fit_together_and_fill_what_was_stretched() {
    let rt = new();
    let ops = block(
        [1.0, 2.0, 3.0],
        [3.0, 2.0, 0.2],
        json!({"pieces":25,"around":[1,2,3.1]}),
    );
    let (r, v) = run(&rt, ops, json!([{"kind":"inspect"}]));
    assert!(r.ok, "{v}");
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let pieces = nodes.iter().filter(|n| n["mesh"].is_string());
    let (mut count, mut volume) = (0, 0.0);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for n in pieces {
        count += 1;
        assert_eq!(n["topology"]["closed_manifold"], true, "{n}");
        volume += n["topology"]["volume"].as_f64().unwrap();
        for k in 0..3 {
            lo[k] = f64::min(lo[k], n["world_bounds"]["min"][k].as_f64().unwrap());
            hi[k] = f64::max(hi[k], n["world_bounds"]["max"][k].as_f64().unwrap());
        }
    }
    assert_eq!(count, 25);
    assert!((volume - 1.2).abs() < 1e-6, "{volume}");
    for (k, (a, b)) in [(-0.5, 2.5), (1.0, 3.0), (2.9, 3.1)]
        .into_iter()
        .enumerate()
    {
        assert!(
            (lo[k] - a).abs() < 1e-6 && (hi[k] - b).abs() < 1e-6,
            "{lo:?} {hi:?}"
        );
    }
    // The mesh it had is still needed.
    let (_, v) = run(&rt, json!([{"op":"mesh.delete","id":"m"}]), json!([]));
    assert_eq!(v["error"]["code"], "IN_USE", "{v}");
}

#[test]
fn it_is_whole_until_it_lands_and_can_be_dropped_again() {
    for inside in [json!({"pieces":12}), json!({"pieces":12,"inside":"red"})] {
        let rt = new();
        let ops = block([0.0, 2.0, 0.0], [0.4, 0.4, 0.4], inside);
        let first = ops.clone();
        let drop = |strength: f64| json!([{"op":"physics.simulate","nodes":[{"node":"n","strength":strength,"mass":60}],"to":50}]);
        let (r, v) = run(&rt, and(ops, drop(0.5)), json!([]));
        assert!(r.ok && r.warnings.is_empty(), "{v}");
        // 1.8 m take 18 frames.
        for (frame, whole) in [(0, true), (17, true), (20, false), (50, false)] {
            for (id, _, wide) in shown(&rt, frame) {
                assert_eq!(
                    wide > 1e-3,
                    (id == "whole_n") == whole,
                    "{id} at {frame}: {wide}"
                );
            }
        }
        let end = shown(&rt, 50);
        assert!(end.iter().all(|n| n.1 > -0.01 && n.1 < 0.5), "{end:?}");
        // Once more, and too strong: it stays whole.
        let (r, v) = run(&rt, drop(1e6), json!([]));
        assert!(r.ok && r.warnings.len() == 1, "{v}");
        assert!(r.warnings[0].contains("did not break"), "{v}");
        let end = shown(&rt, 50);
        let n = end.iter().find(|n| n.0 == "whole_n").unwrap();
        assert!((n.1 - 0.2).abs() < 0.01 && n.2 > 0.39, "{n:?}");
        // A heap needs no keyframes.
        let settle = json!([{"op":"physics.simulate","nodes":[{"node":"n","strength":0.5}],"result":"settle"}]);
        let rt = new();
        let (r, v) = run(&rt, and(first, settle), json!([]));
        assert!(r.ok, "{v}");
        let end = shown(&rt, 0);
        assert!(
            end.iter()
                .all(|n| n.0 != "whole_n" && n.1 < 0.5 && n.2 > 1e-3),
            "{end:?}"
        );
    }
}

#[test]
fn a_wall_that_is_hit_does_not_move_before_it_breaks() {
    let rt = new();
    let ops = and(
        block([0.0, 0.5, 0.0], [1.0, 1.0, 0.1], json!({"pieces":20})),
        json!([{"op":"mesh.sphere","id":"bm","radius":0.15},
            {"op":"node.create","id":"ball","mesh":"bm","translation":[0,0.6,1.5]},
            {"op":"physics.simulate","nodes":[{"node":"n","strength":2,"anchored":true},
                {"node":"ball","density":7000,"velocity":[0,1,-12]}],"to":20}]),
    );
    let (r, v) = run(&rt, ops, json!([]));
    assert!(r.ok && r.warnings.is_empty(), "{v}");
    let place = |frame: i64| {
        let ask = json!([{"kind":"inspect","nodes":["whole_n"],"frame":frame}]);
        run(&rt, json!([]), ask).1["outputs"][0]["inspect"]["nodes"][0]["world_translation"].clone()
    };
    assert!(place(0).is_array(), "{}", place(0));
    let end = shown(&rt, 20);
    assert!(
        end.iter().any(|n| n.0 == "whole_n" && n.2 < 1e-3),
        "{end:?}"
    );
    for f in 0..=20 {
        let (a, b) = (place(0), place(f));
        for k in 0..3 {
            assert!(
                (a[k].as_f64().unwrap() - b[k].as_f64().unwrap()).abs() < 1e-6,
                "{f}: {b}"
            );
        }
    }
}

#[test]
fn bricks_hold_until_a_burst() {
    let rt = new();
    let mut ops = vec![json!({"op":"mesh.box","id":"m","size":[0.4,0.2,0.2]})];
    for i in 0..12 {
        let at = [f64::from(i % 3) * 0.4, f64::from(i / 3) * 0.2 + 0.1, 0.0];
        ops.push(json!({"op":"node.create","id":format!("brick{i}"),"mesh":"m","translation":at}));
    }
    ops.push(
        json!({"op":"physics.simulate","nodes":[{"node":"brick*","strength":1}],"to":30,
        "bursts":[{"at":[0.4,0.2,0.5],"frame":10,"speed":12,"radius":2}]}),
    );
    let (r, v) = run(&rt, json!(ops), json!([]));
    assert!(r.ok && r.warnings.is_empty(), "{v}");
    let (a, b, c) = (shown(&rt, 0), shown(&rt, 10), shown(&rt, 20));
    let moved = |x: &[(String, f64, f64)], y: &[(String, f64, f64)]| {
        x.iter()
            .zip(y)
            .filter(|(a, b)| (a.1 - b.1).abs() > 0.02)
            .count()
    };
    assert_eq!(moved(&a, &b), 0);
    assert!(moved(&a, &c) > 6, "{c:?}");
}

#[test]
fn what_cannot_break_says_why() {
    let cut = || block([0.0, 1.0, 0.0], [1.0; 3], json!({"pieces":4}));
    let fall = |n: Value| json!([{"op":"physics.simulate","nodes":[n],"to":5}]);
    let plain = json!([{"op":"mesh.box","id":"m"},{"op":"node.create","id":"n","mesh":"m"}]);
    let sheet = json!([{"op":"mesh.plane","id":"m"},{"op":"node.create","id":"n","mesh":"m"}]);
    let jointed = json!([{"op":"physics.simulate","nodes":[{"node":"n","strength":1}],"to":5,
        "joints":[{"kind":"ball","a":"n_1","at":[0,2,0]}]}]);
    let again = json!([{"op":"node.break","id":"n"}]);
    let few = json!([{"op":"node.break","id":"n","pieces":1}]);
    for (ops, code, path, says) in [
        (
            and(sheet, again.clone()),
            "UNSUPPORTED_GEOMETRY",
            "/ops/2/id",
            "closed",
        ),
        (
            and(plain.clone(), few),
            "INVALID_VALUE",
            "/ops/2/pieces",
            "2 to 500",
        ),
        (and(cut(), again), "INVALID_VALUE", "/ops/4/id", "no mesh"),
        (
            and(plain, fall(json!({"node":"n","strength":1}))),
            "INVALID_VALUE",
            "/ops/2/nodes/0/node",
            "one piece",
        ),
        (
            and(cut(), fall(json!({"node":"n","strength":0}))),
            "INVALID_DIMENSION",
            "/ops/4/nodes/0/strength",
            "",
        ),
        (
            and(cut(), fall(json!({"node":"n","anchored":true}))),
            "INVALID_VALUE",
            "/ops/4/nodes/0/anchored",
            "strength",
        ),
        (
            and(cut(), fall(json!({"node":"n","strength":1,"soft":"jelly"}))),
            "INVALID_VALUE",
            "/ops/4/nodes/0/strength",
            "",
        ),
        (
            and(cut(), jointed),
            "INVALID_VALUE",
            "/ops/4/joints/0/a",
            "strength",
        ),
    ] {
        let (r, v) = run(&new(), ops, json!([]));
        assert!(!r.ok, "{says}");
        let e = &v["error"];
        assert_eq!(
            (e["code"].as_str(), e["path"].as_str()),
            (Some(code), Some(path)),
            "{v}"
        );
        assert!(e["message"].as_str().unwrap().contains(says), "{v}");
    }
}
