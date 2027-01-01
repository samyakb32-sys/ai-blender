//! Lists of lamps, hidden things, films and dispersion outside the renderer: what is refused,
//! copied, taken back and carried by files.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version": 1, "scene": scene, "ops": ops, "outputs": outputs}));
    serde_json::to_value(&r).unwrap()
}

fn done(rt: &Runtime, scene: &str, ops: Value) -> String {
    let r = run(rt, scene, ops, json!([]));
    assert_eq!(r["ok"], true, "{r}");
    r["scene_hash"].as_str().unwrap().to_owned()
}

fn start() -> Value {
    json!([
        {"op": "mesh.box", "id": "box", "size": [1, 1, 1]},
        {"op": "node.create", "id": "group"},
        {"op": "node.create", "id": "a", "mesh": "box", "parent": "group"},
        {"op": "node.create", "id": "b", "mesh": "box", "translation": [2, 0, 0]},
        {"op": "light.point", "id": "lamp", "position": [0, 3, 0]}
    ])
}

fn lamp(links: Value) -> Value {
    let mut l = json!({"op": "light.point", "id": "lamp", "position": [0, 3, 0]});
    for (k, v) in links.as_object().unwrap() {
        l[k] = v.clone();
    }
    l
}

#[test]
fn what_is_taken_back_leaves_no_trace() {
    let rt = Runtime::new(Config::default());
    let plain = done(&rt, "s", start());
    let listed = done(
        &rt,
        "s",
        json!([lamp(json!({"only": "group", "except": ["b"]}))]),
    );
    assert_ne!(plain, listed);
    // The lamp sent again without a list is for all.
    assert_eq!(plain, done(&rt, "s", json!([lamp(json!({}))])));
    let hidden = done(
        &rt,
        "s",
        json!([{"op": "node.update", "id": "a", "hide_from": ["camera", "shadows"]}]),
    );
    assert_ne!(plain, hidden);
    // Something else changes: it stays hidden.
    let r = done(
        &rt,
        "s",
        json!([{"op": "node.update", "id": "a", "visible": true}]),
    );
    assert_eq!(r, hidden);
    let shown = json!([{"op": "node.update", "id": "a", "hide_from": []}]);
    assert_eq!(plain, done(&rt, "s", shown));

    // Gone nodes are in no list, gone lamps have none.
    let without = |scene: &str, ops: Value| {
        done(&rt, scene, start());
        done(&rt, scene, ops)
    };
    let plain = without(
        "t",
        json!([{"op": "node.delete", "id": "b"}, lamp(json!({}))]),
    );
    let listed = without(
        "u",
        json!([lamp(json!({"except": "b"})), {"op": "node.delete", "id": "b"}, lamp(json!({}))]),
    );
    assert_eq!(plain, listed);
    let gone = json!({"op": "light.delete", "id": "lamp"});
    let plain = without("v", json!([gone]));
    assert_eq!(
        plain,
        without("w", json!([lamp(json!({"only": "a"})), gone]))
    );
}

#[test]
fn a_lamp_whose_things_are_gone_lights_nothing_else() {
    let rt = Runtime::new(Config::default());
    done(&rt, "s", start());
    let all = done(&rt, "s", json!([{"op": "node.delete", "id": "b"}]));
    done(&rt, "t", start());
    let none = done(
        &rt,
        "t",
        json!([lamp(json!({"only": "b"})), {"op": "node.delete", "id": "b"}]),
    );
    assert_ne!(all, none);
}

#[test]
fn copies_are_lit_and_hidden_like_the_first() {
    let rt = Runtime::new(Config::default());
    let make = |scene: &str, before: bool| {
        done(&rt, scene, start());
        let marks = |ids: &[&str]| {
            let mut ops = vec![lamp(json!({"only": ids}))];
            let hide = |id: &&str| json!({"op": "node.update", "id": id, "hide_from": ["camera"]});
            ops.extend(ids.iter().map(hide));
            json!(ops)
        };
        let copy = json!([{"op": "node.copy", "id": "a", "to": "a2", "by": [0, 0, 3]}]);
        if before {
            done(&rt, scene, marks(&["a"]));
            done(&rt, scene, copy)
        } else {
            done(&rt, scene, copy);
            done(&rt, scene, marks(&["a", "a2"]))
        }
    };
    assert_eq!(make("s", true), make("t", false));
}

#[test]
fn wrong_lists_and_numbers_name_their_field() {
    let rt = Runtime::new(Config::default());
    done(&rt, "s", start());
    let m = |field: &str, value: Value| json!({"op": "material.create", "id": "m", field: value});
    for (op, path) in [
        (lamp(json!({"only": ["a", "nobody"]})), "/ops/0/only/1"),
        (lamp(json!({"except": "nobody"})), "/ops/0/except"),
        (lamp(json!({"only": "zz*"})), "/ops/0/only"),
        (m("iridescence", json!(1.2)), "/ops/0/iridescence"),
        (m("film_nm", json!([300, 1200])), "/ops/0/film_nm"),
        (m("film_ior", json!(0.5)), "/ops/0/film_ior"),
        (m("dispersion", json!(-1)), "/ops/0/dispersion"),
    ] {
        let r = run(&rt, "s", json!([op]), json!([]));
        assert_eq!(r["error"]["path"], path, "{op}: {r}");
    }
    let r = run(
        &rt,
        "s",
        json!([{"op": "node.update", "id": "a", "hide_from": ["mirror"]}]),
        json!([]),
    );
    assert_eq!(r["ok"], false, "{r}");
    // One name for many.
    done(&rt, "s", json!([lamp(json!({"only": ["g*", "b"]}))]));
}

#[test]
fn films_and_dispersion_go_through_files() {
    let rt = Runtime::new(Config::default());
    let mut ops = start().as_array().unwrap().clone();
    ops.extend([
        json!({"op": "material.create", "id": "bubble", "transmission": 1, "ior": 1, "roughness": 0,
               "iridescence": 0.8, "film_nm": [150, 480], "film_ior": 1.4}),
        json!({"op": "material.create", "id": "gem", "transmission": 1, "ior": 2.4, "dispersion": 0.36}),
        json!({"op": "node.update", "id": "a", "material": "bubble"}),
        json!({"op": "node.update", "id": "b", "material": "gem"}),
    ]);
    done(&rt, "s", json!(ops));
    done(&rt, "s", json!([lamp(json!({"only": "a"}))]));
    for format in ["glb", "fbx"] {
        let out = run(
            &rt,
            "s",
            json!([]),
            json!([{"kind": "export", "format": format, "inline": true}]),
        );
        assert_eq!(out["ok"], true, "{out}");
        let told = out["outputs"][0]["warnings"].to_string();
        assert!(told.contains("what a light is for"), "{format}: {out}");
        let data = out["outputs"][0]["artifacts"][0]["data_base64"].clone();
        let back = format!("back_{format}");
        let r = run(
            &rt,
            &back,
            json!([{"op": "scene.import", "data_base64": data, "format": format}]),
            json!([{"kind": "export", "format": "glb", "inline": true}]),
        );
        assert_eq!(r["ok"], true, "{format}: {r}");
        let glb = r["outputs"][0]["artifacts"][0]["data_base64"]
            .as_str()
            .unwrap();
        let doc = document(glb);
        let has = |name: &str| {
            let all = doc["materials"].as_array().unwrap().iter();
            all.map(|m| m["extensions"][name].clone())
                .find(|e| !e.is_null())
                .unwrap_or_else(|| panic!("{format}: no {name} in {}", doc["materials"]))
        };
        let film = has("KHR_materials_iridescence");
        let near = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-3;
        assert!(near(&film["iridescenceFactor"], 0.8), "{film}");
        assert!(near(&film["iridescenceIor"], 1.4), "{film}");
        assert!(near(&film["iridescenceThicknessMaximum"], 480.0), "{film}");
        let gem = has("KHR_materials_dispersion");
        assert!(near(&gem["dispersion"], 0.36), "{gem}");
    }
}

/// The JSON in a GLB file.
fn document(base64: &str) -> Value {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let bytes = STANDARD.decode(base64).unwrap();
    let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&bytes[20..20 + len]).unwrap()
}

#[test]
fn lights_and_cameras_can_go() {
    let rt = Runtime::new(Config::default());
    let empty = done(&rt, "e", json!([]));
    let r = |ops: Value| run(&rt, "s", ops, json!([]));
    let more = json!([
        {"op": "light.sun", "id": "sun"},
        {"op": "light.point", "id": "lamp_1", "position": [0, 1, 0]},
        {"op": "light.point", "id": "lamp_2", "position": [1, 1, 0]},
        {"op": "value.animate", "id": "lamp_2", "keys": {"lumens": [[0, 0], [30, 800]]}},
        {"op": "camera.look_at", "id": "cam", "eye": [0, 1, 5], "target": [0, 0, 0]},
        {"op": "camera.move", "camera": "cam", "orbit": {"to": 90}},
        {"op": "render.settings", "camera": "cam"}
    ]);
    done(&rt, "s", more);
    let bad = r(json!([{"op": "light.delete", "id": ["sun", "lamp_3"]}]));
    assert_eq!(bad["error"]["path"], "/ops/0/id/1", "{bad}");
    let bad = r(json!([{"op": "light.delete", "id": "cam"}]));
    assert_eq!(bad["ok"], false, "{bad}");
    let gone = r(
        json!([{"op": "light.delete", "id": ["lamp_*", "lamp_1", "sun"]},
        {"op": "camera.delete", "id": "cam"}]),
    );
    assert_eq!(
        gone["deleted"],
        json!(["lamp_1", "lamp_2", "sun", "cam"]),
        "{gone}"
    );
    assert_eq!(gone["scene_hash"], empty.as_str());
}
