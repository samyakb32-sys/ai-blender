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

#[test]
fn a_shifted_lens_goes_through_every_file() {
    let rt = Runtime::new(Config::default());
    let cams = json!([
        {"op": "mesh.box", "id": "box", "size": [1, 1, 1]},
        {"op": "node.create", "id": "a", "mesh": "box"},
        {"op": "camera.look_at", "id": "side", "eye": [3, 1.7, 8], "target": [0, 1, 0], "shift": [0.3, -0.2]},
        {"op": "camera.look_at", "id": "up", "eye": [3, 1.7, 8], "target": [0, 4, 0], "upright": true}]);
    let shifts = |r: &Value| -> Vec<[f64; 2]> {
        let list = r["outputs"][0]["inspect"]["cameras"].as_array().unwrap();
        let of = |c: &Value| [0, 1].map(|i| c["shift"][i].as_f64().unwrap());
        list.iter().map(of).collect()
    };
    let r = run(&rt, "s", cams, json!([{"kind": "inspect"}]));
    assert_eq!(r["ok"], true, "{r}");
    let was = shifts(&r);
    // 2.3 m up over 8.54 m, as a share of the height seen there.
    let rise = 2.3 / 73f64.sqrt() / (2.0 * 25f64.to_radians().tan());
    assert!(
        (was[0][0] - 0.3).abs() < 1e-9 && (was[1][1] - rise).abs() < 0.2,
        "{was:?}"
    );
    for format in ["glb", "blend", "fbx", "usda"] {
        let out = json!([{"kind": "export", "format": format, "inline": true}]);
        let r = run(&rt, "s", json!([]), out);
        let art = &r["outputs"][0]["artifacts"][0];
        assert!(art["data_base64"].is_string(), "{format}: {r}");
        let told = r["outputs"][0]["warnings"].to_string();
        assert_eq!(told.contains("shifted lens"), format == "glb", "{told}");
        let name = format!("from_{format}");
        let ops = json!([{"op": "scene.import", "format": format, "data_base64": art["data_base64"], "lights_and_cameras": true}]);
        let r = run(&rt, &name, ops, json!([{"kind": "inspect"}]));
        assert_eq!(r["ok"], true, "{format}: {r}");
        for (a, b) in shifts(&r).iter().zip(&was) {
            let off = (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
            assert!(off < 1e-4, "{format}: {a:?} {b:?}");
        }
    }
}

#[test]
fn an_upright_camera_cannot_look_almost_straight_up() {
    let rt = Runtime::new(Config::default());
    let cam = |target: Value, more: Value| {
        let mut c = json!({"op": "camera.look_at", "id": "c", "eye": [0, 1, 0], "target": target});
        for (k, v) in more.as_object().unwrap() {
            c[k] = v.clone();
        }
        run(&rt, "u", json!([c]), json!([]))
    };
    let r = cam(json!([0, 9, 1]), json!({"upright": true}));
    assert_eq!(r["error"]["code"], "INVALID_VALUE", "{r}");
    let r = cam(json!([0, 1, 9]), json!({"shift": [7, 0]}));
    assert_eq!(r["error"]["path"], "/ops/0/shift/0", "{r}");
    assert_eq!(cam(json!([0, 2, 1]), json!({"upright": true}))["ok"], true);
}
