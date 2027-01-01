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

fn flag(extra: Value) -> Value {
    let mut op = json!({"op":"mesh.drape","id":"flying","node":"flag","pin_side":"-x","wind":[6,0,1],"to":20});
    op.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json!([{"op":"mesh.plane","id":"sheet","size":[1,0.6],"divisions":10},
        {"op":"node.create","id":"pole"},
        {"op":"node.create","id":"flag","mesh":"sheet","parent":"pole","translation":[0.5,2,0],"rotation_euler_deg":[90,0,0]},
        op])
}

#[test]
fn a_flag_moves_from_frame_to_frame() {
    let r = rt();
    let (v, first) = at(&r, flag(json!({})), Some(0));
    let node = |v: &Value| {
        let n = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
        n.iter().find(|n| n["id"] == "flag").unwrap().clone()
    };
    assert_eq!(node(&v)["topology"]["moves"], json!([0, 20]));
    let start = first("flag");
    assert!((start[0] - 0.5).abs() + (start[1] - 2.0).abs() + start[2].abs() < 1e-9);
    let (_, last) = at(&r, json!([]), Some(20));
    let (_, after) = at(&r, json!([]), Some(500));
    assert!(last("flag")[2].abs() > 0.02, "{:?}", last("flag"));
    assert_eq!(last("flag"), after("flag"), "it stays as it is at the end");
    let same = at(&rt(), flag(json!({})), Some(0)).0;
    assert_eq!(same["scene_hash"], v["scene_hash"]);
    let other = at(&rt(), flag(json!({"gusts":0})), Some(0)).0;
    assert_ne!(other["scene_hash"], v["scene_hash"]);
    let undone = run(&r, json!([{"op":"history.undo"}]), json!([]));
    assert_eq!(undone["ok"], true);
}

#[test]
fn a_lead_in_starts_the_flag_in_the_wind() {
    let (_, p) = at(&rt(), flag(json!({"lead_in":1})), Some(0));
    assert!(p("flag")[2].abs() > 0.02, "{:?}", p("flag"));
}

#[test]
fn a_held_flag_goes_with_its_pole() {
    let r = rt();
    let mut ops = flag(json!({}));
    let walk = json!({"op":"track.set","node":"pole","path":"translation","keys":[[0,[0,0,0]],[20,[0,0,-3]]]});
    ops.as_array_mut().unwrap().insert(3, walk);
    let v = run(&r, ops, json!([{"kind":"inspect","frame":20}]));
    let n = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let b = &n.iter().find(|n| n["id"] == "flag").unwrap()["world_bounds"];
    // The held edge is at the pole, the rest trails behind.
    assert!((b["min"][2].as_f64().unwrap() + 3.0).abs() < 0.1, "{b}");
    assert!(b["max"][2].as_f64().unwrap() > -2.8, "{b}");
}

#[test]
fn released_cloth_falls_and_smooth_copies_move_too() {
    let r = rt();
    let mut ops = flag(json!({"wind":[0,0,0],"to":60,"release":10}));
    ops.as_array_mut().unwrap().extend([
        json!({"op":"mesh.subdivide","id":"smooth","source":"flying","levels":1}),
        json!({"op":"mesh.unwrap","id":"tiled","source":"smooth"}),
        json!({"op":"node.create","id":"copy","mesh":"tiled","translation":[0.5,2,0],"rotation_euler_deg":[90,0,0]}),
    ]);
    let (v, p) = at(&r, ops, Some(60));
    assert_eq!(v["warnings"], json!([]));
    assert!(p("flag")[1] < 1.0, "{:?}", p("flag"));
    assert!((p("copy")[1] - p("flag")[1]).abs() < 0.05);
    let v = run(
        &r,
        json!([{"op":"mesh.displace","id":"rough","source":"flying","height":0.01}]),
        json!([]),
    );
    let w = v["warnings"].to_string();
    assert!(w.contains("stands still"), "{w}");
}

#[test]
fn moving_cloth_exports_as_morph_targets() {
    let r = rt();
    let v = run(
        &r,
        flag(json!({})),
        json!([{"kind":"export","format":"glb"}, {"kind":"export","format":"glb","animation":false}]),
    );
    let glb = |i: usize| -> (Value, Vec<u8>) {
        let id = v["outputs"][i]["artifacts"][0]["id"].as_str().unwrap();
        let b = r.artifact(id).unwrap().bytes.clone();
        let n = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
        let doc = serde_json::from_slice(&b[20..20 + n]).unwrap();
        (doc, b[28 + n..].to_vec())
    };
    let (doc, _) = glb(0);
    let mesh = &doc["meshes"][0];
    let n = mesh["weights"].as_array().unwrap().len();
    assert!(n > 3);
    assert_eq!(
        mesh["primitives"][0]["targets"].as_array().unwrap().len(),
        n
    );
    let path = &doc["animations"][0]["channels"][0]["target"]["path"];
    assert_eq!(path, "weights");
    let still = glb(1).0;
    assert!(still["meshes"][0].get("weights").is_none() && still.get("animations").is_none());
}

#[test]
fn moving_cloth_that_makes_no_sense_says_why() {
    let cases = [
        (json!({"result":"settle"}), "to"),
        (json!({"to":0}), "to"),
        (json!({"to":9000}), "to"),
        (json!({"release":20}), "release"),
        (json!({"lead_in":11}), "lead_in"),
        (json!({"gusts":2}), "gusts"),
    ];
    for (extra, field) in cases {
        let v = run(&rt(), flag(extra.clone()), json!([]));
        assert_eq!(v["error"]["code"], "INVALID_VALUE", "{extra} {v}");
        assert_eq!(v["error"]["path"], format!("/ops/3/{field}"), "{v}");
    }
    let r = rt();
    run(&r, flag(json!({})), json!([]));
    let more = json!([{"op":"mesh.drape","id":"again","node":"flag","to":9}]);
    assert_eq!(run(&r, more, json!([]))["error"]["path"], "/ops/0/node");
    let skin = json!([{"op":"skin.create","id":"k","node":"flag","joints":["pole"]}]);
    assert_eq!(run(&r, skin, json!([]))["error"]["path"], "/ops/0/node");
}

/// Where a node's mesh reaches to at a frame: its lowest and highest corner.
fn span(rt: &Runtime, id: &str, frame: i64) -> ([f64; 3], [f64; 3]) {
    let v = run(
        rt,
        json!([]),
        json!([{"kind":"inspect","nodes":[id],"frame":frame}]),
    );
    let b = &v["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
    let c = |s: &str| [0, 1, 2].map(|k| b[s][k].as_f64().unwrap());
    (c("min"), c("max"))
}

#[test]
fn soft_things_squash_and_come_back_and_clay_does_not() {
    let r = rt();
    let ops = json!([cube(0.2),
        {"op":"node.create","id":"jelly","mesh":"cube","translation":[0,0.5,0]},
        {"op":"node.create","id":"clay","mesh":"cube","translation":[1,0.8,0]},
        {"op":"node.create","id":"hard","mesh":"cube","translation":[2,0.5,0]},
        {"op":"physics.simulate","nodes":[{"node":"jelly","soft":"jelly","detail":6},
            {"node":"clay","soft":"clay","detail":6},"hard"],"to":75}]);
    let v = run(&r, ops.clone(), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["warnings"], json!([]), "{v}");
    assert!(v["created"].to_string().contains("jelly_soft"), "{v}");
    let tall = |id: &str, f: i64| {
        let (a, b) = span(&r, id, f);
        b[1] - a[1]
    };
    // It hits the floor a quarter of a second on.
    let least = (7..16).map(|f| tall("jelly", f)).fold(1.0, f64::min);
    assert!(least < 0.16, "{least}");
    let end = tall("jelly", 75);
    assert!((0.17..0.205).contains(&end), "{end}");
    assert!(tall("clay", 75) < 0.17, "{}", tall("clay", 75));
    for id in ["jelly", "clay", "hard"] {
        let low = span(&r, id, 75).0[1];
        assert!(low.abs() < 0.006, "{id}: {low}");
    }
    // The same on every run, and other outputs take it.
    let again = run(&rt(), ops, json!([]));
    assert_eq!(again["scene_hash"], v["scene_hash"]);
    let glb = run(&r, json!([]), json!([{"kind":"export","format":"glb"}]));
    assert_eq!(glb["outputs"][0]["ok"], true, "{glb}");
}

#[test]
fn hard_things_lie_on_soft_ones_and_pinned_sides_stay() {
    let r = rt();
    let ops = json!([cube(0.1),{"op":"mesh.box","id":"slab","size":[0.5,0.16,0.5]},
        {"op":"node.create","id":"pad","mesh":"slab","translation":[0,0.08,0]},
        {"op":"node.create","id":"brick","mesh":"cube","translation":[0,0.35,0]},
        {"op":"node.create","id":"tail","mesh":"slab","translation":[3,1,0],"scale":[1,0.5,0.2]},
        {"op":"physics.simulate","nodes":[{"node":"pad","soft":"cushion","detail":8},
            {"node":"brick","density":1500},
            {"node":"tail","soft":"rubber","firmness":20,"pin_side":"-x","detail":8}],"to":60}]);
    let v = run(&r, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    let (low, _) = span(&r, "brick", 60);
    assert!((0.08..0.155).contains(&low[1]), "it sinks in: {low:?}");
    let (a, b) = span(&r, "tail", 60);
    assert!((a[0] - 2.75).abs() < 0.03, "held at its left: {a:?}");
    assert!(a[1] < 0.94 && b[1] > 1.02, "the rest hangs: {a:?} {b:?}");
    // At rest the mesh is a still one.
    let r = rt();
    let settled = run(
        &r,
        json!([cube(0.2),{"op":"node.create","id":"a","mesh":"cube","translation":[0,0.3,0]},
            {"op":"physics.simulate","nodes":[{"node":"a","soft":"jelly","detail":5}],"result":"settle"}]),
        json!([]),
    );
    assert_eq!(settled["ok"], true, "{settled}");
    let (a, b) = span(&r, "a", 0);
    assert!(a[1].abs() < 0.006 && b[1] < 0.2, "{a:?} {b:?}");
}

#[test]
fn soft_things_that_cannot_be_say_why() {
    let scene = || {
        vec![
            cube(0.2),
            json!({"op":"mesh.plane","id":"sheet","size":[1,1]}),
            json!({"op":"node.create","id":"a","mesh":"cube","translation":[0,1,0]}),
            json!({"op":"node.create","id":"b","mesh":"cube","translation":[1,1,0]}),
            json!({"op":"node.create","id":"open","mesh":"sheet"}),
            json!({"op":"node.create","id":"both","mesh":"cube","translation":[2,1,0]}),
            json!({"op":"node.create","id":"part","mesh":"cube","parent":"both","translation":[0,0.3,0]}),
        ]
    };
    for (nodes, path, says) in [
        (
            json!([{"node":"open","soft":"jelly"}]),
            "nodes/0/node",
            "closed",
        ),
        (
            json!([{"node":"both","soft":"jelly"}]),
            "nodes/0/node",
            "part",
        ),
        (
            json!(["b",{"node":"a","firmness":2}]),
            "nodes/1/firmness",
            "soft",
        ),
        (
            json!([{"node":"a","soft":"clay","bounce":1}]),
            "nodes/0/bounce",
            "material",
        ),
        (
            json!([{"node":"a","soft":"clay","detail":99}]),
            "nodes/0/detail",
            "4 to 24",
        ),
        (
            json!([{"node":"a","soft":"clay","firmness":0}]),
            "nodes/0/firmness",
            "0.05",
        ),
        (
            json!([{"node":"a","soft":"clay","release":900}]),
            "nodes/0/release",
            "0 to 30",
        ),
    ] {
        let mut ops = scene();
        ops.push(json!({"op":"physics.simulate","nodes":nodes,"to":30}));
        let v = run(&rt(), json!(ops), json!([]));
        let e = &v["error"];
        assert_eq!(e["path"], format!("/ops/7/{path}"), "{v}");
        assert!(e.to_string().contains(says), "{e}");
    }
    let mut ops = scene();
    ops.push(
        json!({"op":"physics.simulate","nodes":[{"node":"a","soft":"jelly"},"b"],
        "joints":[{"kind":"ball","a":"b","b":"a","at":[0.5,1,0]}],"to":30}),
    );
    let v = run(&rt(), json!(ops), json!([]));
    assert_eq!(v["error"]["path"], "/ops/7/joints/0/b", "{v}");
}

fn person(steps: Value) -> Vec<Value> {
    let mut ops = vec![json!({"op":"character.create","id":"ida","seed":3,"hair":"bald"})];
    if !steps.is_null() {
        ops.push(json!({"op":"character.move","character":"ida","steps":steps}));
    }
    ops
}

#[test]
fn a_walking_person_pushes_what_is_in_the_way() {
    let rt = rt();
    let mut ops = person(json!([{"kind":"walk","to":[0,0,2]}]));
    ops.push(cube(0.3));
    for (id, x) in [("hit", 0.0), ("missed", 1.5)] {
        ops.push(json!({"op":"node.create","id":id,"mesh":"cube","translation":[x,0.1501,0.8]}));
    }
    ops.push(json!({"op":"physics.simulate","nodes":["hit","missed"],"to":90}));
    let (v, p) = at(&rt, json!(ops), Some(90));
    assert_eq!(
        v["warnings"],
        json!([]),
        "a person is in the way without a word"
    );
    assert!(
        p("hit")[2] > 1.3,
        "carried along by the feet: {:?}",
        p("hit")
    );
    assert!((p("missed")[2] - 0.8).abs() < 1e-3, "{:?}", p("missed"));
}

#[test]
fn a_blanket_lies_on_a_person() {
    let rt = rt();
    let mut ops = person(Value::Null);
    ops.extend([
        json!({"op":"mesh.plane","id":"sheet","size":[1.2,1.2],"divisions":30}),
        json!({"op":"node.create","id":"blanket","mesh":"sheet","translation":[0,2.1,0]}),
        json!({"op":"mesh.drape","id":"lying","node":"blanket"}),
    ]);
    let v = run(
        &rt,
        json!(ops),
        json!([{"kind":"inspect","nodes":["blanket","ida_eyes"]}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let node = |id: &str| {
        let all = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
        all.iter().find(|n| n["id"] == id).unwrap().clone()
    };
    let (lo, hi) = (
        &node("blanket")["world_bounds"]["min"],
        &node("blanket")["world_bounds"]["max"],
    );
    let eyes = node("ida_eyes")["world_bounds"]["max"][1].as_f64().unwrap();
    let (lo, hi) = (lo[1].as_f64().unwrap(), hi[1].as_f64().unwrap());
    assert!(
        hi > eyes + 0.05 && hi < eyes + 0.25,
        "on the head: {hi} over {eyes}"
    );
    assert!(lo > 0.3, "not on the floor: {lo}");
}

#[test]
fn snow_stays_on_a_person() {
    // Flakes that stay where they land: all rest on the head or the shoulders.
    let rt = rt();
    let mut ops = person(Value::Null);
    ops.extend([
        json!({"op":"mesh.particles","id":"snow","kind":"snow","source":{"at":[0,2.2,0.05],"size":[0.06,0.05,0.06]},
            "rate":300,"velocity":[0,-2,0],"spread":0,"swirl":0,"hit":"stick","life":20,"to":60}),
        json!({"op":"node.create","id":"snow_n","mesh":"snow"}),
    ]);
    let v = run(
        &rt,
        json!(ops),
        json!([{"kind":"inspect","nodes":["snow_n"],"frame":60}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let low = &v["outputs"][0]["inspect"]["nodes"][0]["world_bounds"]["min"][1];
    assert!(low.as_f64().unwrap() > 1.0, "{low}");
}

#[test]
fn cloth_tears_and_its_files_still_play() {
    let rt = rt();
    let scene = |tear: Value| {
        json!([
            {"op":"mesh.plane","id":"m","size":[1,1],"divisions":14},
            {"op":"node.create","id":"flag","mesh":"m","translation":[0,1,0],"rotation_euler_deg":[90,0,0]},
            {"op":"mesh.sphere","id":"ball_m","radius":0.15},
            {"op":"node.create","id":"ball","mesh":"ball_m","translation":[0,1,1]},
            {"op":"node.move","id":"ball","path":[[0,1,1],[0,1,-1.5]],"from":0,"to":15},
            {"op":"mesh.drape","id":"torn","node":"flag","to":20,"gusts":0,"tear":tear,
             "pins":[[-0.5,1.5,0],[0.5,1.5,0],[-0.5,0.5,0],[0.5,0.5,0]]}])
    };
    let r = run(
        &rt,
        scene(json!(0.1)),
        json!([{"kind":"inspect"}, {"kind":"export","format":"glb"}]),
    );
    assert_eq!(r["ok"], true, "{r}");
    let told = r["outputs"][0]["warnings"].to_string() + &r["warnings"].to_string();
    assert!(told.contains("the cloth tore from frame"), "{r}");
    for bad in [0.0, 3.0] {
        let r = run(&self::rt(), scene(json!(bad)), json!([]));
        assert_eq!(r["error"]["code"], "INVALID_VALUE", "{r}");
        assert_eq!(r["error"]["path"], "/ops/5/tear", "{r}");
    }
}
