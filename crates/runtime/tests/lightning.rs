//! `lightning.create`: where it goes, and when it is there.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(ops: Value, outputs: Value) -> Value {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

#[test]
fn it_is_there_only_when_it_strikes() {
    let bolt = json!({"op":"lightning.create","id":"b","from":[2,40,-30],"to":[5,0,-28],"strikes":[10,40]});
    let at = |frame: i64| {
        let r = run(
            json!([bolt]),
            json!([{"kind":"inspect","nodes":["b"],"frame":frame}]),
        );
        assert_eq!(r["ok"], true, "{r}");
        let b = &r["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
        let v = |end: &str| b[end][1].as_f64().unwrap();
        (v("min"), v("max"))
    };
    for frame in [10, 15, 41] {
        let (low, high) = at(frame);
        assert!(low < 0.5 && high > 39.5, "{frame}: {low} {high}");
    }
    for frame in [0, 9, 21, 30, 60] {
        let (low, high) = at(frame);
        assert!(high - low < 0.01, "{frame}: {low} {high}");
    }
}

#[test]
fn the_same_seed_is_the_same_bolt_and_mistakes_are_named() {
    let hash = |seed: u32| {
        let op = json!({"op":"lightning.create","id":"b","from":[0,9,0],"to":[0,0,0],"seed":seed});
        run(json!([op]), json!([]))["scene_hash"].clone()
    };
    assert_eq!(hash(3), hash(3));
    assert_ne!(hash(3), hash(4));
    for (field, value) in [
        ("strikes", json!([5, 9])),
        ("to", json!([0, 9, 0])),
        ("forks", json!(900)),
        ("jag", json!(2)),
        ("color", json!([-1, 0, 0])),
    ] {
        let mut op = json!({"op":"lightning.create","id":"b","from":[0,9,0],"to":[0,0,0]});
        op[field] = value;
        let r = run(json!([op]), json!([]));
        let path = r["error"]["path"].as_str().unwrap_or("");
        assert!(path.starts_with(&format!("/ops/0/{field}")), "{r}");
    }
}
