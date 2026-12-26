//! Copies of whole groups: `node.copy`, and patterns and scatters of nodes with parts.

use engine3d_runtime::{Config, Runtime};
use glam::DVec3;
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn good(rt: &Runtime, ops: Value) -> Value {
    let v = run(rt, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["warnings"], json!([]), "{v}");
    v
}

/// The box around a node's own mesh at a frame.
fn bounds(rt: &Runtime, id: &str, frame: i64) -> [DVec3; 2] {
    let v = run(
        rt,
        json!([]),
        json!([{"kind":"inspect","nodes":[id],"frame":frame}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let b = &v["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
    ["min", "max"].map(|k| DVec3::from_array([0, 1, 2].map(|i| b[k][i].as_f64().unwrap())))
}

fn near(a: [DVec3; 2], b: [DVec3; 2]) {
    let off = (a[0] - b[0]).length().max((a[1] - b[1]).length());
    assert!(off < 1e-4, "{a:?} is not {b:?}");
}

/// A post with an arm that swings to +X and a lamp in its hand.
fn post() -> Value {
    json!([
        {"op":"mesh.box","id":"m_post","size":[0.2,2,0.2]},
        {"op":"mesh.box","id":"m_arm","size":[1,0.1,0.3]},
        {"op":"node.create","id":"post","mesh":"m_post","translation":[1,1,0]},
        {"op":"node.create","id":"post_arm","mesh":"m_arm","parent":"post","translation":[0.5,0.8,0.1]},
        {"op":"node.create","id":"flag","mesh":"m_arm","parent":"post_arm","translation":[0.4,0.3,0],"scale":[0.2,1,1]},
        {"op":"light.point","id":"post_light","position":[2,1.7,0],"lumens":500},
        {"op":"track.set","node":"post_arm","path":"rotation_euler_deg","keys":[[0,[0,0,0]],[30,[0,40,10]]]}
    ])
}

#[test]
fn a_copy_has_every_part_and_moves_the_same() {
    let rt = Runtime::new(Config::default());
    good(&rt, post());
    let v = good(
        &rt,
        json!([{"op":"node.copy","id":"post","to":"twin","by":[0,0,3]}]),
    );
    assert!(v["notes"][0].as_str().unwrap().contains("2 parts"), "{v}");
    let by = DVec3::new(0.0, 0.0, 3.0);
    for (a, b) in [
        ("post", "twin"),
        ("post_arm", "twin_arm"),
        ("flag", "twin_flag"),
    ] {
        for f in [0, 17, 30] {
            near(bounds(&rt, a, f).map(|p| p + by), bounds(&rt, b, f));
        }
    }
    let v = run(&rt, json!([]), json!([{"kind":"inspect"}]));
    let lights = v["outputs"][0]["inspect"]["lights"].to_string();
    assert!(lights.contains("twin_light"), "{lights}");
    // The copy is on its own: the first may go.
    good(
        &rt,
        json!([{"op":"node.delete","id":"post","recursive":true}]),
    );
    bounds(&rt, "twin_flag", 30);
}

#[test]
fn a_mirror_image_is_exact_with_all_its_parts_and_motion() {
    let rt = Runtime::new(Config::default());
    let mut ops = post();
    let all = ops.as_array_mut().unwrap();
    all[2]["rotation_euler_deg"] = json!([10, 25, -5]);
    all.push(json!({"op":"track.set","node":"post","path":"translation","keys":[[0,[1,1,0]],[30,[2,1,1]]]}));
    all.push(json!({"op":"node.copy","id":"post","to":"other","mirror":"x","plane":0.5}));
    good(&rt, ops);
    let seen = |[a, b]: [DVec3; 2]| {
        [
            DVec3::new(1.0 - b.x, a.y, a.z),
            DVec3::new(1.0 - a.x, b.y, b.z),
        ]
    };
    for (a, b) in [
        ("post", "other"),
        ("post_arm", "other_arm"),
        ("flag", "other_flag"),
    ] {
        for f in [0, 11, 30] {
            near(seen(bounds(&rt, a, f)), bounds(&rt, b, f));
        }
    }
}

#[test]
fn a_copied_person_walks_on_its_own() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"character.create","id":"mia","seed":3},
            {"op":"node.copy","id":"mia","to":"zoe","translation":[2,0,0]},
            {"op":"character.move","id":"zoe","steps":[{"kind":"walk","to":[2,0,3]}]}
        ]),
    );
    let place = |id: &str, f: i64| {
        let v = run(
            &rt,
            json!([]),
            json!([{"kind":"inspect","nodes":[format!("{id}_head")],"frame":f}]),
        );
        let t = &v["outputs"][0]["inspect"]["nodes"][0]["world_translation"];
        DVec3::from_array([0, 1, 2].map(|i| t[i].as_f64().unwrap()))
    };
    assert!((place("zoe", 0) - place("mia", 0) - DVec3::X * 2.0).length() < 0.1);
    let (zoe, mia) = (place("zoe", 200), place("mia", 200));
    assert!(zoe.z > 2.5 && mia.z.abs() < 0.3, "{zoe} {mia}");
}

#[test]
fn rows_and_scatters_take_the_parts_along() {
    let rt = Runtime::new(Config::default());
    let mut ops = post();
    ops.as_array_mut().unwrap().extend([
        json!({"op":"node.pattern","id":"post","prefix":"p","pattern":{"kind":"linear","count":3,"step":[0,0,2]}}),
        json!({"op":"mesh.plane","id":"m_ground","size":[40,40]}),
        json!({"op":"node.create","id":"ground","mesh":"m_ground","translation":[0,-1,0]}),
        json!({"op":"mesh.sphere","id":"m_cap","radius":0.3}),
        json!({"op":"node.create","id":"fungus"}),
        json!({"op":"node.create","id":"fungus_cap","mesh":"m_cap","parent":"fungus","translation":[0,0.1,0]}),
        json!({"op":"node.scatter","id":"fungus","on":"ground","count":12,"scale":[0.5,2],"min_distance":1.5}),
    ]);
    good(&rt, ops);
    near(
        bounds(&rt, "flag", 30).map(|p| p + DVec3::Z * 4.0),
        bounds(&rt, "p_2_flag", 30),
    );
    // Each stands on the ground by its lowest part, whatever its size.
    for i in 1..12 {
        let [low, high] = bounds(&rt, &format!("fungus_{i}_cap"), 0);
        assert!((low.y + 1.0).abs() < 1e-3, "{low} {high}");
    }
    let [low, _] = bounds(&rt, "fungus_cap", 0);
    assert!((low.y + 1.0).abs() < 1e-3, "{low}");
}

#[test]
fn says_what_is_wrong() {
    let rt = Runtime::new(Config::default());
    good(&rt, post());
    let bad = |op: Value, field: &str| {
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{v}");
        let path = v["error"]["path"].as_str().unwrap().to_owned();
        assert_eq!(path, format!("/ops/0/{field}"), "{v}");
        v["error"]["message"].as_str().unwrap().to_owned()
    };
    bad(json!({"op":"node.copy","id":"pots","to":"x"}), "id");
    bad(json!({"op":"node.copy","id":"post","to":"flag"}), "to");
    bad(
        json!({"op":"node.copy","id":"post","to":"x","plane":2}),
        "plane",
    );
    let m = bad(
        json!({"op":"node.copy","id":"post","to":"x","by":[1,0,0],"translation":[1,0,0]}),
        "by",
    );
    assert!(m.contains("not both"), "{m}");
    let m = bad(
        json!({"op":"node.pattern","id":"post","pattern":{"kind":"grid","count":[100,1,100],"spacing":[3,3,3],"centered":false}}),
        "pattern",
    );
    assert!(m.contains("limit") || m.contains("nodes"), "{m}");
    // One lying exactly on the other is made, with a word about it.
    let v = run(
        &rt,
        json!([{"op":"node.copy","id":"post","to":"x"}]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert!(
        v["warnings"][0].as_str().unwrap().contains("exactly on"),
        "{v}"
    );
}

#[test]
fn a_group_takes_nodes_where_they_are() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([
            {"op":"model.create","id":"table","kind":"round_table","at":[1,0,0]},
            {"op":"model.create","id":"chair_a","kind":"chair","at":[0,0,0],"facing_deg":90},
            {"op":"model.create","id":"chair_b","kind":"chair","at":[2,0,0],"facing_deg":-90},
            {"op":"node.create","id":"set","translation":[1,0,0],"rotation_euler_deg":[0,30,0],
             "children":["table","chair_*"]},
            {"op":"node.copy","id":"set","to":"far","by":[5,0,0]},
        ]),
        json!([{"kind":"inspect","nodes":["chair_b","far_*"]}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let at = |id: &str| {
        let n = nodes
            .iter()
            .find(|n| n["id"] == id)
            .unwrap_or_else(|| panic!("{id}: {v}"));
        [0, 1, 2].map(|i| n["world_translation"][i].as_f64().unwrap())
    };
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9);
    assert!(near(at("chair_b"), [2.0, 0.0, 0.0]), "{:?}", at("chair_b"));
    assert!(
        near(at("far_chair_b"), [7.0, 0.0, 0.0]),
        "{:?}",
        at("far_chair_b")
    );
    // The parts of a chair stay with the chair.
    let seat = nodes
        .iter()
        .find(|n| n["id"] == "far_chair_a_seat")
        .unwrap();
    assert_eq!(seat["parent"], "far_chair_a");
    for (children, code) in [
        (json!(["no_*"]), "UNKNOWN_NODE"),
        (json!("nobody"), "UNKNOWN_NODE"),
    ] {
        let v = run(
            &rt,
            json!([{"op":"node.create","id":"g","children":children}]),
            json!([]),
        );
        assert_eq!(v["error"]["code"], code, "{v}");
    }
    let v = run(
        &rt,
        json!([]),
        json!([{"kind":"inspect","nodes":["far_*","zzz*"]}]),
    );
    assert_eq!(v["outputs"][0]["error"]["code"], "UNKNOWN_NODE", "{v}");
}
