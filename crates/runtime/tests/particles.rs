//! Particles and moving cameras through the public request API.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"a","ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

fn fly(more: Value) -> Value {
    let mut op = json!({"op":"mesh.particles","id":"p","kind":"confetti","to":30,
        "source":{"at":[0,1,0]}});
    op.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    op
}

/// Bounds of the particles at a frame.
fn bounds(rt: &Runtime, frame: i64) -> [[f64; 3]; 2] {
    let r = ask(
        rt,
        json!([]),
        json!([{"kind":"inspect","frame":frame,"nodes":["n"]}]),
    );
    let b = &r["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
    assert!(b["min"].is_array(), "{r}");
    ["min", "max"].map(|k| serde_json::from_value(b[k].clone()).unwrap())
}

#[test]
fn particles_stay_on_the_table_and_fall_without_it() {
    let table = |mesh: &str| json!([{"op":"mesh.box","id":"b","size":[20,0.2,20]},{"op":"node.create","id":"t","mesh":mesh,"translation":[0,0.4,0]}]);
    let run = |hit: &str| {
        let rt = Runtime::new(Config::default());
        let mut ops = table("b");
        ops.as_array_mut().unwrap().extend([
            fly(json!({"hit":hit,"burst":50,"velocity":[0,0,0],"spread":2,"drag":0,"swirl":0,"radius":0.01})),
            json!({"op":"node.create","id":"n","mesh":"p"}),
        ]);
        let r = ask(&rt, ops, json!([]));
        assert_eq!(r["ok"], true, "{r}");
        bounds(&rt, 30)
    };
    let on = run("stick");
    assert!(on[0][1] > 0.48 && on[1][1] < 0.56, "{on:?}");
    let through = run("pass");
    assert!(through[0][1] < -1.0, "{through:?}");
}

#[test]
fn the_same_request_gives_the_same_particles_and_the_seed_others() {
    let hash = |seed: u32| {
        let ops = json!([fly(json!({"seed":seed}))]);
        let r = ask(&Runtime::new(Config::default()), ops, json!([]));
        assert_eq!(r["ok"], true, "{r}");
        r["scene_hash"].clone()
    };
    assert_eq!(hash(1), hash(1));
    assert_ne!(hash(1), hash(2));
}

#[test]
fn particles_start_on_a_moving_node_and_can_be_copies_of_a_mesh() {
    let rt = Runtime::new(Config::default());
    let r = ask(
        &rt,
        json!([
            {"op":"mesh.box","id":"b","size":[0.2,0.2,0.2]},
            {"op":"node.create","id":"cart","mesh":"b","translation":[0,1,0]},
            {"op":"track.set","node":"cart","path":"translation","keys":[[0,[0,1,0]],[30,[6,1,0]]]},
            {"op":"mesh.particles","id":"p","kind":"dust","source":{"node":"cart"},"mesh":"b","radius":0.02,
             "life":0.2,"lead_in":0,"rate":100,"to":30,"swirl":0,"spread":0,"hit":"pass"},
            {"op":"node.create","id":"n","mesh":"p"}
        ]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["outputs"][0]["ok"], true, "{r}");
    let late = bounds(&rt, 30);
    assert!(late[0][0] > 4.5 && late[1][0] < 6.2, "{late:?}");
}

#[test]
fn what_cannot_fly_is_told() {
    let rt = Runtime::new(Config::default());
    let bad = |more: Value, code: &str, path: &str| {
        let r = ask(&rt, json!([fly(more)]), json!([]));
        assert_eq!(r["error"]["code"], code, "{r}");
        assert_eq!(r["error"]["path"], path, "{r}");
    };
    let v = "INVALID_VALUE";
    bad(json!({"source":{}}), v, "/ops/0/source");
    bad(
        json!({"source":{"node":"x"}}),
        "UNKNOWN_NODE",
        "/ops/0/source/node",
    );
    bad(json!({"rate":0}), v, "/ops/0/rate");
    bad(json!({"rate":1e6}), v, "/ops/0/rate");
    bad(json!({"burst":4_000_000}), v, "/ops/0/burst");
    bad(json!({"life":-1}), "INVALID_DIMENSION", "/ops/0/life");
    bad(json!({"weight":11}), v, "/ops/0/weight");
    bad(json!({"to":0}), v, "/ops/0/to");
    bad(json!({"stop":0}), v, "/ops/0/stop");
    bad(json!({"color":"hsv(q, 1, 1)"}), v, "/ops/0/color");
    bad(json!({"hit":"die","splash":13}), v, "/ops/0/splash");
    bad(json!({"splash":3}), v, "/ops/0/splash");
    bad(json!({"mesh":"x"}), "UNKNOWN_MESH", "/ops/0/mesh");
    let r = ask(&rt, json!([{"op":"mesh.rain","id":"r"}]), json!([]));
    assert!(r.to_string().contains("use mesh.particles"), "{r}");
}

fn eye(rt: &Runtime, frame: Option<i64>) -> [f64; 3] {
    let r = ask(rt, json!([]), json!([{"kind":"inspect","frame":frame}]));
    let c = &r["outputs"][0]["inspect"]["cameras"][0];
    serde_json::from_value(c["eye"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"))
}

fn near(a: [f64; 3], b: [f64; 3]) {
    let off = (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f64::max);
    assert!(off < 2e-3, "{a:?} {b:?}");
}

#[test]
fn a_camera_goes_round_and_past_its_keys() {
    let rt = Runtime::new(Config::default());
    let look = json!({"op":"camera.look_at","id":"c","eye":[0,1,4],"target":[0,1,0]});
    let r = ask(
        &rt,
        json!([look, {"op":"camera.move","camera":"c","orbit":{"to":40}}]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["outputs"][0]["ok"], true, "{r}");
    near(eye(&rt, None), [0.0, 1.0, 4.0]);
    near(eye(&rt, Some(10)), [4.0, 1.0, 0.0]);
    near(eye(&rt, Some(20)), [0.0, 1.0, -4.0]);
    near(eye(&rt, Some(40)), [0.0, 1.0, 4.0]);
    // Keys replace the turn. What a key leaves out stays.
    let keys = json!([{"frame":0},{"frame":10,"eye":[2,1,4]},{"frame":20,"eye":[2,3,4]}]);
    let r = ask(
        &rt,
        json!([{"op":"camera.move","camera":"c","keys":keys,"linear":true}]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r}");
    near(eye(&rt, Some(5)), [1.0, 1.0, 4.0]);
    near(eye(&rt, Some(15)), [2.0, 2.0, 4.0]);
    near(eye(&rt, Some(99)), [2.0, 3.0, 4.0]);
    // Smooth: passes the keys all the same, and starts gently.
    ask(
        &rt,
        json!([{"op":"camera.move","camera":"c","keys":keys}]),
        json!([]),
    );
    near(eye(&rt, Some(10)), [2.0, 1.0, 4.0]);
    assert!(eye(&rt, Some(1))[0] < 0.1);
    // Made anew it stands still.
    ask(&rt, json!([look]), json!([]));
    near(eye(&rt, Some(10)), [0.0, 1.0, 4.0]);
}

#[test]
fn a_moving_camera_still_aims_where_its_rule_says() {
    let rt = Runtime::new(Config::default());
    let r = ask(
        &rt,
        json!([
            {"op":"node.create","id":"star","translation":[0,3,0]},
            {"op":"camera.look_at","id":"c","eye":[0,1,4],"target":[0,1,0]},
            {"op":"camera.move","camera":"c","orbit":{"to":40}},
            {"op":"constraint.look_at","id":"aim","camera":"c","target":"star"}
        ]),
        json!([{"kind":"inspect","frame":10}]),
    );
    let c = &r["outputs"][0]["inspect"]["cameras"][0];
    let get = |k: &str| serde_json::from_value(c[k].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    near(get("eye"), [4.0, 1.0, 0.0]);
    near(get("target"), [0.0, 3.0, 0.0]);
}

#[test]
fn a_camera_way_that_makes_no_sense_is_told() {
    let rt = Runtime::new(Config::default());
    let bad = |op: Value, code: &str, path: &str| {
        let look = json!({"op":"camera.look_at","id":"c","eye":[0,1,4],"target":[0,1,0]});
        let r = ask(&rt, json!([look, op]), json!([]));
        assert_eq!(r["error"]["code"], code, "{r}");
        assert_eq!(r["error"]["path"], path, "{r}");
    };
    let v = "INVALID_VALUE";
    let go = |keys: Value| json!({"op":"camera.move","camera":"c","keys":keys});
    bad(
        go(json!([{"frame":5},{"frame":5}])),
        v,
        "/ops/1/keys/1/frame",
    );
    bad(go(json!([{"frame":0,"eye":[0,1,0]}])), v, "/ops/1/keys/0");
    bad(go(json!([{"frame":i64::MIN}])), v, "/ops/1/keys/0/frame");
    bad(
        json!({"op":"camera.move","camera":"x"}),
        "UNKNOWN_CAMERA",
        "/ops/1/camera",
    );
    bad(
        json!({"op":"camera.move","camera":"c","orbit":{"from":9,"to":9}}),
        v,
        "/ops/1/orbit/to",
    );
    let follow = |more: Value| {
        let mut op = json!({"op":"camera.move","camera":"c","follow":{"node":"n","to":9}});
        for (k, v) in more.as_object().unwrap() {
            op["follow"][k] = v.clone();
        }
        op
    };
    bad(follow(json!({})), "UNKNOWN_NODE", "/ops/1/follow/node");
}

/// Eye and target of camera `c` at a frame.
fn view(rt: &Runtime, frame: i64) -> [[f64; 3]; 2] {
    let r = ask(rt, json!([]), json!([{"kind":"inspect","frame":frame}]));
    let c = &r["outputs"][0]["inspect"]["cameras"][0];
    ["eye", "target"]
        .map(|k| serde_json::from_value(c[k].clone()).unwrap_or_else(|e| panic!("{e}: {r}")))
}

#[test]
fn a_camera_follows_a_node_and_turns_with_it() {
    let rt = Runtime::new(Config::default());
    // Three metres along X with a jolt upwards on the way, then a quarter turn to the left.
    let r = ask(
        &rt,
        json!([
            {"op":"node.create","id":"car"},
            {"op":"track.set","node":"car","path":"translation",
                "keys":[[0,[0,0,0]],[29,[2.9,0,0]],[30,[3,1,0]],[31,[3,0,0]]]},
            {"op":"track.set","node":"car","path":"rotation_axis_angle_deg","keys":[[60,[0,1,0,0]],[90,[0,1,0,90]]]},
            {"op":"camera.look_at","id":"c","eye":[0,1,-4],"target":[0,1,0]},
            {"op":"camera.move","camera":"c","follow":{"node":"car","to":150,"smooth":0}}
        ]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r}");
    near(view(&rt, 30)[0], [3.0, 2.0, -4.0]);
    near(view(&rt, 150)[0], [3.0, 1.0, -4.0]);
    let follow = |turn: bool| {
        let r = ask(
            &rt,
            json!([
                {"op":"camera.look_at","id":"c","eye":[0,1,-4],"target":[0,1,0]},
                {"op":"camera.move","camera":"c","follow":{"node":"car","to":150,"turn":turn}}
            ]),
            json!([]),
        );
        assert_eq!(r["warnings"], json!([]), "{r}");
    };
    follow(true);
    let high = view(&rt, 30)[0][1];
    assert!((1.0..1.2).contains(&high), "the jolt is evened out: {high}");
    let [eye, target] = view(&rt, 150);
    let off = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3);
    assert!(
        off(eye, [-1.0, 1.0, 0.0]),
        "behind it after the turn: {eye:?}"
    );
    assert!(off(target, [3.0, 1.0, 0.0]), "{target:?}");
}

#[test]
fn a_camera_follows_a_person_by_name() {
    let rt = Runtime::new(Config::default());
    let r = ask(
        &rt,
        json!([
            {"op":"character.create","id":"ida","hair":"bald"},
            {"op":"camera.look_at","id":"c","eye":[4,1,0],"target":[0,1,0]},
            {"op":"camera.move","camera":"c","follow":{"node":"ida","to":30}},
            {"op":"character.move","character":"ida","steps":[{"kind":"walk","to":[0,0,3]},{"kind":"stand","seconds":2}]},
            {"op":"camera.move","camera":"c","follow":{"node":"ida","to":120}}
        ]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r}");
    let told = r["warnings"].as_array().unwrap();
    assert!(
        told.len() == 1 && told[0].as_str().unwrap().contains("stands still"),
        "{r}"
    );
    let z = view(&rt, 120)[1][2];
    assert!((z - 3.0).abs() < 0.08, "{z}");
}

/// Found by scripts/fuzz.py: the first ran over in a debug build, the second took half a minute.
#[test]
fn far_frames_and_thick_cloth_are_refused_at_once() {
    let rt = Runtime::new(Config::default());
    let sheet = json!([
        {"op":"mesh.plane","id":"f","divisions":10},
        {"op":"node.create","id":"sheet","mesh":"f","translation":[0,2,0]}
    ]);
    assert_eq!(ask(&rt, sheet, json!([]))["ok"], true);
    let bad = |op: Value, path: &str| {
        let r = ask(&rt, json!([op]), json!([]));
        assert_eq!(r["error"]["code"], "INVALID_VALUE", "{r}");
        assert_eq!(r["error"]["path"], path, "{r}");
    };
    bad(
        json!({"op":"physics.simulate","nodes":["sheet"],"from":i64::MIN}),
        "/ops/0/to",
    );
    bad(fly(json!({"from":i64::MIN,"to":null})), "/ops/0/to");
    bad(
        json!({"op":"mesh.drape","id":"c","node":"sheet","thickness":1e12}),
        "/ops/0/thickness",
    );
}
