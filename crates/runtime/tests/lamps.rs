//! Lamps like real ones: by temperature, with a pattern, and going along with a node.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &mut Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = json!({"version": 1, "scene": scene, "ops": ops, "outputs": outputs});
    serde_json::to_value(rt.apply_value(r)).unwrap()
}

fn rt(name: &str) -> (Runtime, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("e3_lamps_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let c = Config {
        output_root: Some(dir.clone()),
        asset_root: Some(dir.clone()),
        ..Config::default()
    };
    (Runtime::new(c), dir)
}

fn close(a: &Value, b: [f64; 3]) {
    for (i, b) in b.iter().enumerate() {
        assert!((a[i].as_f64().unwrap() - b).abs() < 1e-3, "{a} {b:?}");
    }
}

fn light(r: &Value, id: &str) -> Value {
    let all = r["outputs"][0]["inspect"]["lights"].as_array().unwrap();
    all.iter().find(|l| l["id"] == id).expect("light").clone()
}

fn car() -> Value {
    const H: f64 = std::f64::consts::FRAC_1_SQRT_2;
    json!([
        {"op": "mesh.box", "id": "b", "size": [1, 1, 2]},
        {"op": "node.create", "id": "car", "mesh": "b"},
        {"op": "light.spot", "id": "l", "parent": "car", "position": [0.5, 0, 1],
         "direction": [0, 0, -1], "angle_deg": 40},
        {"op": "light.point", "id": "p", "parent": "car", "position": [0, 1, 0],
         "profile": "torch", "direction": [0, 0, 1]},
        {"op": "track.set", "node": "car", "path": "translation",
         "keys": [[0, [0, 0, 0]], [30, [3, 0, 0]]]},
        {"op": "track.set", "node": "car", "path": "rotation",
         "keys": [[0, [0, 0, 0, 1]], [30, [0, H, 0, H]]]}
    ])
}

#[test]
fn a_lamp_goes_along_with_its_node() {
    let (mut rt, dir) = rt("along");
    let at = |f: i64| json!([{"kind": "inspect", "frame": f}]);
    let r = run(&mut rt, "s", car(), at(30));
    // A quarter turn about Y takes +Z to +X, and +X to -Z.
    let l = light(&r, "l");
    close(&l["position"], [4.0, 0.0, -0.5]);
    close(&l["direction"], [-1.0, 0.0, 0.0]);
    assert_eq!(l["parent"], "car");
    close(&light(&r, "p")["direction"], [1.0, 0.0, 0.0]);

    // A rule that aims it has the last word.
    let rule = json!([
        {"op": "node.create", "id": "ball", "translation": [4, 0, 5]},
        {"op": "constraint.look_at", "id": "c", "light": "l", "target": "ball"}
    ]);
    let r = run(&mut rt, "s", rule, at(30));
    assert!(r.get("error").is_none_or(Value::is_null), "{r}");
    close(&light(&r, "l")["direction"], [0.0, 0.0, 1.0]);
    run(
        &mut rt,
        "s",
        json!([{"op": "constraint.delete", "id": "c"}]),
        json!([]),
    );

    // In a file it hangs on the node.
    let out = json!([{"kind": "export", "format": "glb", "path": "s.glb"}]);
    let r = run(&mut rt, "s", json!([]), out);
    assert!(r.to_string().contains("profile"), "{r}");
    let bytes = std::fs::read(dir.join("s.glb")).unwrap();
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let g: Value = serde_json::from_slice(&bytes[20..20 + n]).unwrap();
    let nodes = g["nodes"].as_array().unwrap();
    let on = nodes.iter().find(|n| n["name"] == "car").unwrap();
    assert_eq!(on["children"].as_array().unwrap().len(), 2);
    let own = nodes.iter().find(|n| n["name"] == "l").unwrap();
    close(&own["translation"], [0.5, 0.0, 1.0]);

    // It goes when the node goes, and comes back with an undo.
    let r = run(
        &mut rt,
        "s",
        json!([{"op": "node.delete", "id": "car"}]),
        at(0),
    );
    assert!(r["outputs"][0]["inspect"]
        .get("lights")
        .is_none_or(|l| l == &json!([])));
    let gone = r["deleted"].as_array().unwrap();
    assert!(
        gone.contains(&json!("l")) && gone.contains(&json!("p")),
        "{r}"
    );
    let r = run(&mut rt, "s", json!([{"op": "history.undo"}]), at(0));
    close(&light(&r, "l")["position"], [0.5, 0.0, 1.0]);
}

#[test]
fn a_lamp_can_be_let_go_and_is_copied_along() {
    let (mut rt, _dir) = rt("free");
    let look = json!([{"kind": "inspect", "frame": 0}]);
    run(&mut rt, "s", car(), json!([]));
    let copy = json!([{"op": "node.copy", "id": "car", "to": "two", "translation": [10, 0, 0]}]);
    let r = run(&mut rt, "s", copy, look.clone());
    assert!(r.get("error").is_none_or(Value::is_null), "{r}");
    let all = r["outputs"][0]["inspect"]["lights"].as_array().unwrap();
    let on: Vec<&Value> = all.iter().filter(|l| l["parent"] == "two").collect();
    assert_eq!(on.len(), 2, "{r}");
    let free =
        json!([{"op": "light.spot", "id": "l", "position": [0, 2, 0], "direction": [0, -1, 0]}]);
    let r = run(&mut rt, "s", free, look);
    let l = light(&r, "l");
    close(&l["position"], [0.0, 2.0, 0.0]);
    assert!(l.get("parent").is_none());
}

#[test]
fn patterns_come_from_files_and_bad_ones_are_named() {
    let (mut rt, dir) = rt("files");
    let text = "IESNA:LM-63-1995\nTILT=NONE\n1 -1 1 3 1 1 2 0 0 0 1 1 10\n0 45 90\n0\n100 50 0\n";
    std::fs::write(dir.join("a.ies"), text).unwrap();
    std::fs::write(dir.join("bad.ies"), "TILT=NONE\n1 2").unwrap();
    let lamp = |more: Value| {
        let mut l = json!({"op": "light.point", "id": "l", "position": [0, 2, 0]});
        l.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json!([l])
    };
    let look = json!([{"kind": "inspect"}]);
    let r = run(&mut rt, "s", lamp(json!({"profile": "a.ies"})), look);
    close(&light(&r, "l")["direction"], [0.0, -1.0, 0.0]);
    for (more, says) in [
        (json!({"profile": "disco"}), "headlight"),
        (json!({"profile": "bad.ies"}), "fewer numbers"),
        (json!({"profile": "none.ies"}), "none.ies"),
        (json!({"direction": [0, 1, 0]}), "profile"),
        (json!({"parent": "nobody"}), "nobody"),
        (json!({"kelvin": 20}), "1000..40000"),
    ] {
        let r = run(&mut rt, "s", lamp(more), json!([]));
        assert!(r["error"].to_string().contains(says), "{says}: {r}");
    }
}
