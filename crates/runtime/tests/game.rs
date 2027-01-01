//! Files for game engines: lighter copies, shapes to collide with, and their names.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn run(rt: &Runtime, ops: Value, output: Value) -> Value {
    let all = json!({"version": 1, "scene": "s", "ops": ops, "outputs": [output]});
    serde_json::to_value(rt.apply_value(all)).unwrap()
}

/// The nodes of a GLB: their parent's name and the triangles of their mesh.
fn nodes(rt: &Runtime, reply: &Value) -> BTreeMap<String, (String, usize)> {
    assert_eq!(reply["outputs"][0]["ok"], true, "{reply}");
    let id = reply["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    let bytes = rt.artifact(id).unwrap().bytes.clone();
    let long = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let g: Value = serde_json::from_slice(&bytes[20..20 + long]).unwrap();
    let all = g["nodes"].as_array().unwrap();
    let name = |n: &Value| n["name"].as_str().unwrap_or("").to_owned();
    let mut up = vec![String::new(); all.len()];
    for n in all {
        for c in n["children"].as_array().into_iter().flatten() {
            up[c.as_u64().unwrap() as usize] = name(n);
        }
    }
    let triangles = |n: &Value| {
        let Some(m) = n["mesh"].as_u64() else {
            return 0;
        };
        let parts = g["meshes"][m as usize]["primitives"].as_array().unwrap();
        let count = |p: &Value| {
            let a = p["indices"].as_u64().unwrap() as usize;
            g["accessors"][a]["count"].as_u64().unwrap() as usize / 3
        };
        parts.iter().map(count).sum()
    };
    let both = all.iter().zip(up);
    both.map(|(n, up)| (name(n), (up, triangles(n)))).collect()
}

fn room() -> Value {
    json!([
        {"op": "mesh.sphere", "id": "ball", "radius": 0.5, "segments": 48, "rings": 24},
        {"op": "mesh.box", "id": "box", "size": [1, 1, 1]},
        {"op": "node.create", "id": "a", "mesh": "ball"},
        {"op": "node.create", "id": "b", "mesh": "ball", "translation": [2, 0, 0]},
        {"op": "node.create", "id": "crate", "mesh": "box", "translation": [4, 0, 0]}
    ])
}

fn export(game: Value) -> Value {
    json!({"kind": "export", "format": "glb", "game": game})
}

#[test]
fn unity_gets_levels_and_colliders() {
    let rt = Runtime::new(Config::default());
    let r = run(&rt, room(), export(json!("unity")));
    let n = nodes(&rt, &r);
    let full = n["a_LOD0"].1;
    for (k, share) in [(1, 0.5), (2, 0.2), (3, 0.07)] {
        let (up, t) = &n[&format!("b_LOD{k}")];
        assert_eq!(up, "b");
        let part = *t as f64 / full as f64;
        assert!((part - share).abs() < 0.02, "level {k}: {part}");
    }
    // A box has nothing to spare, and its shape is itself.
    assert!(!n.contains_key("crate_LOD0"));
    assert_eq!(n["crate_collider0"], ("crate".into(), 12));
    assert_eq!(n["a"].1, 0);
    assert!((20..=60).contains(&n["a_collider0"].1));
    // The scene stays as it was.
    let again = run(&rt, json!([]), json!({"kind": "export", "format": "glb"}));
    assert_eq!(nodes(&rt, &again).len(), 3);
}

#[test]
fn every_engine_gets_its_names() {
    let rt = Runtime::new(Config::default());
    let r = run(&rt, room(), export(json!("unreal")));
    let n = nodes(&rt, &r);
    assert!(n.contains_key("UCX_a_00") && !n.contains_key("a_LOD0"));
    let r = run(
        &rt,
        json!([]),
        export(json!({"engine": "unreal", "lods": [0.4]})),
    );
    let n = nodes(&rt, &r);
    assert!(n.contains_key("UCX_a_LOD0_00") && n.contains_key("a_LOD1"));
    let r = run(&rt, json!([]), export(json!("godot")));
    assert!(nodes(&rt, &r).contains_key("a_solid0-convcolonly"));
    let whole = json!({"engine": "godot", "collision": "mesh"});
    let r = run(&rt, json!([]), export(whole));
    assert!(nodes(&rt, &r)["a_solid0-colonly"].1 <= 1000);
    let r = run(
        &rt,
        json!([]),
        export(json!({"lods": [], "collision": "none"})),
    );
    assert_eq!(nodes(&rt, &r).len(), 3);
}

#[test]
fn land_is_walked_on_as_it_lies() {
    let rt = Runtime::new(Config::default());
    let land = json!([
        {"op": "mesh.terrain", "id": "hills", "kind": "hills", "size": [200, 200]},
        {"op": "node.create", "id": "land", "mesh": "hills"}
    ]);
    let r = run(&rt, land, export(json!("godot")));
    let t = nodes(&rt, &r)["land_solid0-colonly"].1;
    assert!((3000..=4000).contains(&t), "{t}");
    let r = run(&rt, json!([]), export(json!("unreal")));
    let told = r["outputs"][0]["warnings"].to_string();
    assert!(told.contains("land is land"), "{told}");
}

#[test]
fn people_keep_their_bones_in_every_level() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op": "character.create", "id": "mia"},
        {"op": "character.move", "character": "mia", "steps": [{"kind": "walk", "to": [0, 0, 2]}]}
    ]);
    let out = json!({"kind": "export", "format": "glb", "inline": true, "game": {"lods": [0.2]}});
    let r = run(&rt, ops, out);
    let file = &r["outputs"][0]["artifacts"][0]["data_base64"];
    // Read back, both levels are in the same place in the middle of the walk.
    let back = json!([{"op": "scene.import", "data_base64": file, "format": "glb"}]);
    let all = json!({"version": 1, "scene": "back", "ops": back, "outputs": [
        {"kind": "inspect", "frame": 20, "nodes": ["mia_bottom_LOD0", "mia_bottom_LOD1"]}]});
    let r = serde_json::to_value(rt.apply_value(all)).unwrap();
    assert_eq!(r["ok"], true, "{}", r["error"]);
    let both = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let edge = |n: &Value, side: &str, k: usize| n["world_bounds"][side][k].as_f64().unwrap();
    assert!(edge(&both[0], "max", 2) > 0.5, "has not walked");
    for side in ["min", "max"] {
        for k in 0..3 {
            let (a, b) = (edge(&both[0], side, k), edge(&both[1], side, k));
            assert!((a - b).abs() < 0.01, "{side} {k}: {a} {b}");
        }
    }
}

#[test]
fn what_makes_no_sense_is_refused() {
    let rt = Runtime::new(Config::default());
    let first = run(&rt, room(), json!({"kind": "inspect"}));
    assert_eq!(first["ok"], true);
    for (out, path) in [
        (export(json!({"lods": [0.2, 0.5]})), "lods"),
        (export(json!({"lods": [1.5]})), "lods"),
        (
            export(json!({"engine": "unreal", "collision": "mesh"})),
            "collision",
        ),
        (
            json!({"kind": "export", "format": "stl", "game": "unity"}),
            "game",
        ),
        (
            json!({"kind": "export", "format": "html", "game": "unity"}),
            "game",
        ),
    ] {
        let r = run(&rt, json!([]), out);
        let e = &r["outputs"][0]["error"];
        assert_eq!(e["code"], "INVALID_VALUE", "{r}");
        assert!(e["path"].as_str().unwrap().ends_with(path), "{e}");
    }
}

#[test]
fn some_nodes_collide_in_their_own_way() {
    let rt = Runtime::new(Config::default());
    let own =
        json!({"lods": [], "collision": "box", "collision_of": {"a": "mesh", "cra*": "none"}});
    let r = run(&rt, room(), export(own));
    let n = nodes(&rt, &r);
    assert!(n.contains_key("a_collider0_mesh") && !n.contains_key("crate_collider0"));
    assert_eq!(n["b_collider0"].1, 12);
    let wrong = export(json!({"collision_of": {"door": "hull"}}));
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[wrong]}));
    let v = serde_json::to_value(&r).unwrap();
    assert!(v.to_string().contains("there is no node 'door'"), "{v}");
}
