//! `baked_light`: files whose still things carry their light.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::sync::Arc;

use base64::Engine;
use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn runtime() -> Option<Runtime> {
    let r = Arc::new(GpuRenderer::with_slots(2));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(Runtime::new(Config::default()).with_renderer(r))
}

fn apply(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let all = json!({"version": 1, "scene": scene, "ops": ops, "outputs": outputs});
    serde_json::to_value(rt.apply_value(all)).unwrap()
}

/// A corner with a red wall, a block that throws a shadow, and a ball that moves.
fn corner() -> Value {
    json!([
        {"op": "material.create", "id": "white", "base_color": [0.8, 0.8, 0.8, 1], "roughness": 1},
        {"op": "material.create", "id": "red", "base_color": [0.7, 0.05, 0.03, 1], "roughness": 1},
        {"op": "mesh.box", "id": "floor_m", "size": [4, 0.1, 4]},
        {"op": "mesh.box", "id": "wall_m", "size": [0.1, 2, 4]},
        {"op": "mesh.box", "id": "block_m", "size": [0.6, 0.8, 0.6]},
        {"op": "mesh.sphere", "id": "ball_m", "radius": 0.2},
        {"op": "node.create", "id": "floor", "mesh": "floor_m", "material": "white", "translation": [0, -0.05, 0]},
        {"op": "node.create", "id": "wall", "mesh": "wall_m", "material": "red", "translation": [-2.05, 1, 0]},
        {"op": "node.create", "id": "block", "mesh": "block_m", "material": "white", "translation": [0.3, 0.4, 0]},
        {"op": "node.create", "id": "ball", "mesh": "ball_m", "material": "white", "translation": [1.4, 0.2, 1.4]},
        {"op": "node.move", "id": "ball", "path": [[1.4, 0.2, 1.4], [1.4, 0.2, -1.4]], "to": 30},
        {"op": "light.point", "id": "lamp", "position": [0.8, 2.2, 1.2], "lumens": 1500, "radius": 0.15, "shadows": true},
        {"op": "camera.look_at", "id": "cam", "eye": [3.2, 2.6, 3.6], "target": [-0.4, 0.3, -0.2]}
    ])
}

fn shot(exposure: Option<f64>) -> Value {
    json!({"kind": "render", "camera": "cam", "size": [96, 72], "quality": "final", "samples": 32,
        "preset": "none", "tonemap": "standard", "exposure_ev100": exposure, "inline": true})
}

fn picture(reply: &Value) -> Vec<[f64; 3]> {
    assert_eq!(reply["ok"], true, "{reply:#}");
    let art = reply["outputs"][0]["artifacts"][0]["data_base64"].as_str();
    let png = base64::engine::general_purpose::STANDARD
        .decode(art.expect("the picture itself"))
        .unwrap();
    let rgb = image::load_from_memory(&png).unwrap().to_rgb8();
    let light = |v: u8| (f64::from(v) / 255.0).powf(2.2);
    rgb.pixels().map(|p| p.0.map(light)).collect()
}

fn mean(all: &[[f64; 3]], x: std::ops::Range<usize>, y: std::ops::Range<usize>) -> [f64; 3] {
    let n = (x.len() * y.len()) as f64;
    let mut sum = [0.0; 3];
    for (x, y) in y.flat_map(|y| x.clone().map(move |x| (x, y))) {
        (0..3).for_each(|k| sum[k] += all[y * 96 + x][k] / n);
    }
    sum
}

#[test]
fn a_file_with_its_light_looks_as_the_scene_does() {
    let Some(rt) = runtime() else { return };
    let bake = json!({"kind": "export", "format": "glb",
        "baked_light": {"size": 256, "samples": 32, "preset": "none"}});
    let all = apply(&rt, "a", corner(), json!([bake]));
    assert_eq!(all["ok"], true, "{all:#}");
    let told = all["outputs"][0]["warnings"].to_string();
    assert!(told.contains("3 things keep their light"), "{told}");
    assert!(told.contains("ball moves"), "{told}");

    let id = all["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    let bytes = rt.artifact(id).unwrap().bytes.clone();
    let long = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let g: Value = serde_json::from_slice(&bytes[20..20 + long]).unwrap();
    let lit = |m: &&Value| m["emissiveTexture"].is_object();
    let lit: Vec<&Value> = g["materials"]
        .as_array()
        .unwrap()
        .iter()
        .filter(lit)
        .collect();
    assert!(lit.len() >= 2, "red and white: {}", g["materials"]);
    for m in lit {
        let base = &m["pbrMetallicRoughness"]["baseColorFactor"];
        assert_eq!(
            base[0].as_f64().unwrap() + base[1].as_f64().unwrap(),
            0.0,
            "{m}"
        );
    }

    // Read again and drawn with no lamp to speak of: the light is in the file.
    let glb = base64::engine::general_purpose::STANDARD.encode(&*bytes);
    let read = json!([
        {"op": "scene.import", "format": "glb", "data_base64": glb, "lights_and_cameras": true},
        {"op": "light.delete", "id": "lamp"}
    ]);
    let after = picture(&apply(&rt, "b", read, json!([shot(Some(25.0))])));
    // At the brightness it was found at, which the lamp's light in the file tells.
    let cd = g["extensions"]["KHR_lights_punctual"]["lights"][0]["intensity"]
        .as_f64()
        .unwrap();
    let exposure = cd / (1500.0 / (4.0 * std::f64::consts::PI));
    let ev = (1.0 / (1.2 * exposure)).log2();
    let before = picture(&apply(&rt, "a", json!([]), json!([shot(Some(ev))])));
    // Floor in the light, floor in the shadow of the block, and the wall.
    for (name, x, y) in [
        ("lit", 22..32, 46..52),
        ("shade", 65..68, 41..43),
        ("wall", 16..24, 20..30),
    ] {
        let (a, b) = (mean(&before, x.clone(), y.clone()), mean(&after, x, y));
        for k in 0..3 {
            let off = (a[k] - b[k]).abs();
            assert!(off < 0.02 + 0.15 * a[k], "{name}: {a:?} and baked {b:?}");
        }
    }
}

#[test]
fn a_page_gets_the_light_and_what_is_seen_from_within() {
    let Some(rt) = runtime() else { return };
    let page = json!({"kind": "export", "format": "html", "page": {"camera": "cam"},
        "baked_light": {"size": 256, "samples": 4, "preset": "none"}});
    let all = apply(&rt, "a", corner(), json!([page]));
    assert_eq!(all["ok"], true, "{all:#}");
    let id = all["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    let text = String::from_utf8(rt.artifact(id).unwrap().bytes.to_vec()).unwrap();
    assert!(text.contains(r#""views":{"at":[["#), "no views");
    assert!(text.contains(r#""exposure":1.0"#), "no exposure");
}

#[test]
fn what_cannot_be_baked_is_told_apart() {
    let Some(rt) = runtime() else { return };
    let ask = |scene: &str, output: Value| {
        let all = apply(&rt, scene, corner(), json!([output]));
        all["outputs"][0]["error"].clone()
    };
    for (output, path, says) in [
        (
            json!({"kind": "export", "format": "fbx", "baked_light": true}),
            "/baked_light",
            "glb and html",
        ),
        (
            json!({"kind": "export", "format": "glb", "baked_light": true, "game": "unity"}),
            "/baked_light",
            "game",
        ),
        (
            json!({"kind": "export", "format": "glb", "baked_light": {"size": 10}}),
            "/baked_light/size",
            "256",
        ),
        (
            json!({"kind": "export", "format": "glb", "baked_light": {"samples": 1}}),
            "/baked_light/samples",
            "4 to",
        ),
        (
            json!({"kind": "export", "format": "glb", "baked_light": true, "nodes": ["ball"]}),
            "/baked_light",
            "ball moves",
        ),
    ] {
        let e = ask(&format!("{path}{says}"), output);
        assert!(e["path"].as_str().unwrap_or("").ends_with(path), "{e}");
        assert!(e["message"].as_str().unwrap().contains(says), "{e}");
    }
}
