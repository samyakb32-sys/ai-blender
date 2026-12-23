//! Hair, fur and grass through the public request API.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"a","ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

fn ball() -> Value {
    json!({"op":"mesh.sphere","id":"ball","radius":0.5})
}

fn size(rt: &Runtime, frame: i64) -> Value {
    let r = ask(
        rt,
        json!([]),
        json!([{"kind":"inspect","frame":frame,"nodes":["n"]}]),
    );
    r["outputs"][0]["inspect"]["nodes"][0]["world_bounds"].clone()
}

#[test]
fn hair_grows_hangs_and_goes_into_the_file() {
    let rt = Runtime::new(Config::default());
    let hair = json!({"op":"mesh.hair","id":"fur","source":"ball","count":3000,"length":0.4,"droop":1,"density":"n.y > 0","segments":8});
    let node = json!({"op":"node.create","id":"n","mesh":"fur"});
    let glb = json!([{"kind":"export","format":"glb","inline":true}]);
    let r = ask(&rt, json!([ball(), hair, node]), glb.clone());
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
    let b = size(&rt, 0);
    let (lo, hi) = (&b["min"][1], &b["max"][1]);
    assert!(
        lo.as_f64().unwrap() < 0.0,
        "hangs below where it grows: {b}"
    );
    assert!((0.5..0.9).contains(&hi.as_f64().unwrap()), "{b}");
    // The same request makes the same hair.
    let again = Runtime::new(Config::default());
    let hair = json!({"op":"mesh.hair","id":"fur","source":"ball","count":3000,"length":0.4,"droop":1,"density":"n.y > 0","segments":8});
    let node = json!({"op":"node.create","id":"n","mesh":"fur"});
    let s = ask(&again, json!([ball(), hair, node]), glb);
    assert_eq!(r["scene_hash"], s["scene_hash"]);
}

#[test]
fn wind_moves_it_between_the_frames_named() {
    let rt = Runtime::new(Config::default());
    let hair = json!({"op":"mesh.hair","id":"fur","source":"ball","count":500,"length":0.3,"wind":[6,0,0],"to":30});
    let node = json!({"op":"node.create","id":"n","mesh":"fur"});
    let r = ask(&rt, json!([ball(), hair, node]), json!([]));
    assert_eq!(r["ok"], true, "{r}");
    let (a, b, c) = (size(&rt, 0), size(&rt, 10), size(&rt, 30));
    assert_ne!(a, b);
    assert_ne!(b, c);
    assert_eq!(c, size(&rt, 90));
    let x = |b: &Value, k: &str| b[k][0].as_f64().unwrap();
    assert!(
        x(&b, "max") + x(&b, "min") > 0.03,
        "leans with the wind: {b}"
    );
}

#[test]
fn what_cannot_grow_is_told() {
    let rt = Runtime::new(Config::default());
    for (path, says, more) in [
        ("/ops/1/source", "no mesh", json!({"source":"q"})),
        ("/ops/1/count", "1 to 100000", json!({"count":0})),
        (
            "/ops/1/count",
            "points",
            json!({"count":100000,"segments":20}),
        ),
        ("/ops/1/length", "more than 0", json!({"length":0})),
        ("/ops/1/length", "no 'x'", json!({"length":"x"})),
        ("/ops/1/density", "no strand grows", json!({"density":0})),
        ("/ops/1/segments", "2 to 32", json!({"segments":1})),
        ("/ops/1/droop", "0 to 1", json!({"droop":2})),
        ("/ops/1/wind", "are for wind", json!({"to":30})),
        ("/ops/1/to", "after from", json!({"wind":[1,0,0],"to":0})),
    ] {
        let mut op = json!({"op":"mesh.hair","id":"h","source":"ball","count":100,"length":0.1});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let r = ask(&rt, json!([ball(), op]), json!([]));
        assert_eq!(r["error"]["path"], path, "{r}");
        let m = r["error"]["message"].as_str().unwrap();
        assert!(m.contains(says), "{m}");
    }
    let thin = json!({"op":"mesh.hair","id":"h","source":"ball","count":5000,"length":0.1,"density":"0.01"});
    let r = ask(&rt, json!([ball(), thin]), json!([]));
    assert!(r["warnings"].to_string().contains("found a place"), "{r}");
}
