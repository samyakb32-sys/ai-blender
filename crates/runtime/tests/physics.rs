//! Falling bodies and cloth through the runtime.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn rt() -> Runtime {
    Runtime::new(Config::default())
}

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r: Response = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

/// Ops, then where each node is at a frame.
fn at(rt: &Runtime, ops: Value, frame: Option<i64>) -> (Value, impl Fn(&str) -> [f64; 3]) {
    let mut ask = json!({"kind":"inspect"});
    if let Some(f) = frame {
        ask["frame"] = json!(f);
    }
    let v = run(rt, ops, json!([ask]));
    assert_eq!(v["ok"], true, "{v}");
    let nodes = v["outputs"][0]["inspect"]["nodes"].clone();
    let find = move |id: &str| {
        let n = nodes.as_array().unwrap().iter().find(|n| n["id"] == id);
        let b = &n.unwrap_or_else(|| panic!("{id}"))["world_bounds"];
        let c = |k: usize| (b["min"][k].as_f64().unwrap() + b["max"][k].as_f64().unwrap()) / 2.0;
        [c(0), c(1), c(2)]
    };
    (v, find)
}

fn cube(size: f64) -> Value {
    json!({"op":"mesh.box","id":"cube","size":[size,size,size]})
}

#[test]
fn a_box_falls_on_a_table_and_stays_there_in_every_form() {
    let r = rt();
    let ops = json!([cube(0.2),{"op":"mesh.box","id":"top","size":[1,0.1,1]},
        {"op":"node.create","id":"table","mesh":"top","translation":[0,0.95,0]},
        {"op":"node.create","id":"a","mesh":"cube","translation":[0.1,2,0]},
        {"op":"node.create","id":"lid","mesh":"cube","parent":"a","translation":[0,0.2,0]},
        {"op":"physics.simulate","nodes":["a"],"to":60}]);
    let (v, find) = at(&r, ops.clone(), Some(60));
    assert_eq!(v["warnings"], json!([]), "{v}");
    assert!((find("a")[1] - 1.1).abs() < 2e-3);
    assert!((find("lid")[1] - 1.3).abs() < 3e-3, "children come along");
    let (_, find) = at(&r, json!([]), Some(0));
    assert_eq!(find("a")[1], 2.0);
    // The same request gives the same scene, and undo takes all of it back.
    let again = run(&rt(), ops.clone(), json!([]));
    assert_eq!(again["scene_hash"], v["scene_hash"]);
    // Other outputs take it as any animation.
    let keys = run(&r, json!([]), json!([{"kind":"export","format":"glb"}]));
    assert_eq!(keys["outputs"][0]["ok"], true, "{keys}");
    let undone = run(&r, json!([{"op":"history.undo"}]), json!([]));
    assert_eq!(undone["ok"], true);
}

#[test]
fn parents_that_are_turned_moved_and_scaled_do_not_matter() {
    let (_, find) = at(
        &rt(),
        json!([cube(0.1),
            {"op":"node.create","id":"group","translation":[3,1,2],"rotation_euler_deg":[30,40,10],"scale":[2,2,2]},
            {"op":"node.create","id":"a","mesh":"cube","parent":"group","translation":[0.2,0.3,0]},
            {"op":"node.create","id":"mirrored","mesh":"cube","translation":[-2,1,0],"scale":[-3,1,2]},
            {"op":"physics.simulate","nodes":["a","mirrored"],"to":120}]),
        Some(120),
    );
    assert!((find("a")[1] - 0.1).abs() < 2e-3, "{:?}", find("a"));
    assert!((find("mirrored")[1] - 0.05).abs() < 2e-3);
    assert!((find("mirrored")[0] + 2.0).abs() < 0.05);
}

#[test]
fn a_mirrored_node_starts_as_it_was_written() {
    let r = rt();
    let ops = json!([cube(0.1),
        {"op":"node.create","id":"m","mesh":"cube","translation":[0,1,0],"scale":[1,-3,1],"rotation_euler_deg":[20,30,40]}]);
    let (_, before) = at(&r, ops, None);
    let (_, after) = at(
        &r,
        json!([{"op":"physics.simulate","nodes":["m"],"to":10}]),
        Some(0),
    );
    let (a, b) = (before("m"), after("m"));
    assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-9), "{a:?} {b:?}");
}

#[test]
fn things_settle_into_a_bowl() {
    let r = rt();
    let mut ops = json!([
        {"op":"mesh.lathe","id":"bowl_m","profile":[[0,0],[0.1,0],[0.2,0.08],[0.22,0.16]],"wall":0.01,"segments":32},
        {"op":"node.create","id":"bowl","mesh":"bowl_m"},{"op":"mesh.sphere","id":"ball","radius":0.05}]);
    for i in 0..5 {
        let x = 0.05 * (f64::from(i) * 2.4).cos();
        let op = json!({"op":"node.create","id":format!("fruit_{i}"),"mesh":"ball","translation":[x,0.3+0.12*f64::from(i),0.02]});
        ops.as_array_mut().unwrap().push(op);
    }
    ops.as_array_mut()
        .unwrap()
        .push(json!({"op":"physics.simulate","nodes":["fruit*"],"result":"settle"}));
    let (v, find) = at(&r, ops, None);
    assert_eq!(v["warnings"], json!([]), "{v}");
    for i in 0..5 {
        let p = find(&format!("fruit_{i}"));
        assert!(
            p[0].hypot(p[2]) < 0.18 && (0.05..0.25).contains(&p[1]),
            "{p:?}"
        );
    }
    // Placed, not animated.
    let gone = run(
        &r,
        json!([{"op":"track.delete","node":"fruit_0","path":"translation"}]),
        json!([]),
    );
    assert_eq!(gone["error"]["code"], "UNKNOWN_ID");
}

#[test]
fn keyframes_push_and_release_waits() {
    let (_, find) = at(
        &rt(),
        json!([cube(0.4),{"op":"node.create","id":"pusher","mesh":"cube","translation":[-1,0.2,0]},
            {"op":"track.set","node":"pusher","path":"translation","keys":[[0,[-1,0.2,0]],[30,[0,0.2,0]]]},
            {"op":"node.create","id":"a","mesh":"cube","translation":[0,0.2,0]},
            {"op":"node.create","id":"late","mesh":"cube","translation":[4,2,0]},
            {"op":"physics.simulate","nodes":["a",{"node":"late","release":35}],"to":40}]),
        Some(34),
    );
    assert!(find("a")[0] > 0.35, "{:?}", find("a"));
    assert_eq!(find("late")[1], 2.0);
}

#[test]
fn a_chain_hangs_from_its_first_link() {
    let mut ops = json!([{"op":"mesh.sphere","id":"bead","radius":0.05}]);
    let mut joints = Vec::new();
    for i in 0..6 {
        let x = 0.12 * f64::from(i) + 0.06;
        ops.as_array_mut().unwrap().push(
            json!({"op":"node.create","id":format!("bead_{i}"),"mesh":"bead","translation":[x,2,0]}),
        );
        let mut j = json!({"kind":"ball","a":format!("bead_{i}"),"at":[x-0.06,2,0]});
        if i > 0 {
            j["b"] = json!(format!("bead_{}", i - 1));
        }
        joints.push(j);
    }
    ops.as_array_mut()
        .unwrap()
        .push(json!({"op":"physics.simulate","nodes":["bead*"],"joints":joints,"to":200}));
    let (_, find) = at(&rt(), ops, Some(100));
    let p = find("bead_5");
    assert!(
        (p[0].hypot(p[1] - 2.0) - 0.66).abs() < 0.03 || p[1] > 1.4,
        "{p:?}"
    );
    assert!(p[1] < 1.9 && p[0].hypot(p[1] - 2.0) < 0.68, "{p:?}");
}

#[test]
fn what_cannot_fall_says_why() {
    let base = json!([cube(0.2),{"op":"node.create","id":"a","mesh":"cube","translation":[0,1,0]},
        {"op":"node.create","id":"kid","mesh":"cube","parent":"a","translation":[0,0.3,0]},
        {"op":"node.create","id":"empty"},{"op":"node.create","id":"b","mesh":"cube"},
        {"op":"node.create","id":"on_b","mesh":"cube"},
        {"op":"node.create","id":"wide","scale":[1,2,1]},
        {"op":"node.create","id":"in_wide","mesh":"cube","parent":"wide"},
        {"op":"constraint.rest","id":"c","node":"on_b","target":"b"}]);
    let cases = [
        (json!({"nodes":["a","kid"]}), "/nodes/1", "INVALID_VALUE"),
        (json!({"nodes":["a","a"]}), "/nodes/1", "INVALID_VALUE"),
        (json!({"nodes":[]}), "/nodes", "INVALID_VALUE"),
        (json!({"nodes":["empty"]}), "/nodes/0", "INVALID_VALUE"),
        (json!({"nodes":["brick*"]}), "/nodes/0", "UNKNOWN_NODE"),
        (
            json!({"nodes":[{"node":"nope"}]}),
            "/nodes/0/node",
            "UNKNOWN_NODE",
        ),
        (json!({"nodes":["on_b"]}), "/nodes/0", "INVALID_VALUE"),
        (json!({"nodes":["in_wide"]}), "/nodes/0", "INVALID_VALUE"),
        (
            json!({"nodes":[{"node":"a","mass":0}]}),
            "/nodes/0/mass",
            "INVALID_DIMENSION",
        ),
        (
            json!({"nodes":[{"node":"a","release":900}]}),
            "/nodes/0/release",
            "INVALID_VALUE",
        ),
        (json!({"nodes":["a"],"to":0}), "/to", "INVALID_VALUE"),
        (
            json!({"nodes":["a"],"obstacles":["kid"]}),
            "/obstacles/0",
            "INVALID_VALUE",
        ),
        (
            json!({"nodes":["a"],"joints":[{"kind":"ball","a":"b","at":[0,0,0]}]}),
            "/joints/0/a",
            "INVALID_VALUE",
        ),
        (
            json!({"nodes":["a"],"joints":[{"kind":"fixed","a":"a","b":"kid","at":[0,0,0]}]}),
            "/joints/0/b",
            "INVALID_VALUE",
        ),
    ];
    let r = rt();
    assert_eq!(run(&r, base, json!([]))["ok"], true);
    for (mut op, path, code) in cases {
        op["op"] = json!("physics.simulate");
        let v = run(&r, json!([op]), json!([]));
        assert_eq!(v["error"]["code"], code, "{op} {v}");
        assert_eq!(v["error"]["path"], format!("/ops/0{path}"), "{op} {v}");
    }
}

#[test]
fn starting_inside_something_is_told() {
    let v = run(
        &rt(),
        json!([cube(0.4),{"op":"node.create","id":"a","mesh":"cube","translation":[0,0.2,0]},
            {"op":"node.create","id":"b","mesh":"cube","translation":[0,0.5,0]},
            {"op":"physics.simulate","nodes":["a","b"],"to":5}]),
        json!([]),
    );
    let w = v["warnings"][0].as_str().unwrap();
    assert!(w.contains("0.100 m inside"), "{w}");
}

#[test]
fn a_sheet_drapes_and_a_curtain_hangs() {
    let r = rt();
    let v = run(
        &r,
        json!([{"op":"mesh.box","id":"block","size":[0.5,0.5,0.5]},
            {"op":"node.create","id":"stand","mesh":"block","translation":[0,0.25,0]},
            {"op":"mesh.plane","id":"sheet","size":[1,1],"divisions":14},
            {"op":"node.create","id":"cloth","mesh":"sheet","translation":[0,0.55,0]},
            {"op":"mesh.drape","id":"draped","node":"cloth"},
            {"op":"node.create","id":"curtain","mesh":"sheet","translation":[3,1.5,0],"rotation_euler_deg":[90,0,0]},
            {"op":"mesh.drape","id":"hung","node":"curtain","pin_side":"+y","wind":[0,0,2],"seconds":3}]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let n = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let get = |id: &str| n.iter().find(|n| n["id"] == id).unwrap()["world_bounds"].clone();
    let f = |v: &Value| v.as_f64().unwrap();
    let c = get("cloth");
    assert!((0.5..0.53).contains(&f(&c["max"][1])), "{c}");
    assert!((0.0..0.3).contains(&f(&c["min"][1])), "{c}");
    let h = get("curtain");
    assert!((f(&h["max"][1]) - 2.0).abs() < 1e-6, "{h}");
    assert!(f(&h["max"][2]) > 0.3, "the wind lifts it: {h}");
    let mut op = json!({"op":"mesh.drape","id":"x","node":"cloth","pin_side":"+y"});
    op["pin_side"] = json!("up");
    assert_eq!(run(&r, json!([op]), json!([]))["ok"], false);
    let v = run(
        &r,
        json!([{"op":"mesh.drape","id":"x","node":"stand","floor":false,"over":[]}]),
        json!([]),
    );
    assert_eq!(v["error"]["path"], "/ops/0/node", "{v}");
}
