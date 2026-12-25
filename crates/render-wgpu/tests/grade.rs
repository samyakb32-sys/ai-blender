//! Colours of the finished picture (`grade`).
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::io::Cursor;
use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn runtime_with(slots: usize, config: Config) -> Option<Runtime> {
    let r = Arc::new(GpuRenderer::with_slots(slots));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(Runtime::new(config).with_renderer(r))
}

fn apply(rt: &Runtime, req: Value) -> Value {
    let resp = serde_json::to_value(rt.apply_value(req)).unwrap();
    assert_eq!(resp["ok"], true, "request failed: {resp:#}");
    resp
}

/// Run one render output on the scene and return (output JSON, PNG bytes per image).
fn render(rt: &Runtime, scene: &str, out: Value) -> (Value, Vec<Vec<u8>>) {
    let mut out = out;
    out["kind"] = json!("render");
    let resp = apply(
        rt,
        json!({"version": 1, "scene": scene, "ops": [], "outputs": [out]}),
    );
    let o = resp["outputs"][0].clone();
    assert_eq!(o["ok"], true, "render failed: {o:#}");
    let pngs = o["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            rt.artifact(a["id"].as_str().unwrap())
                .unwrap()
                .bytes
                .to_vec()
                .to_vec()
        })
        .collect();
    (o, pngs)
}

/// Decode to (width, height, channels, samples widened to u16).
fn decode(bytes: &[u8]) -> (u32, u32, usize, Vec<u16>) {
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    let samples = match info.bit_depth {
        png::BitDepth::Sixteen => buf
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect(),
        _ => buf.iter().map(|&b| b as u16).collect(),
    };
    (info.width, info.height, info.color_type.samples(), samples)
}

/// Mean colour of a rectangle (left, top, right, bottom) of an image.
fn mean(png: &[u8], [x0, y0, x1, y1]: [usize; 4]) -> [f64; 3] {
    let (w, _, c, v) = decode(png);
    let mut sum = [0.0; 3];
    for y in y0..y1 {
        for x in x0..x1 {
            for (k, s) in sum.iter_mut().enumerate() {
                *s += v[(y * w as usize + x) * c + k] as f64;
            }
        }
    }
    sum.map(|s| s / ((x1 - x0) * (y1 - y0)) as f64)
}

fn picture(rt: &Runtime, grade: Value) -> Vec<Vec<u8>> {
    let mut out = json!({"camera": "cam", "size": [96, 96], "preset": "flat", "background": [0.3, 0.3, 0.3],
        "passes": ["color", "object_id"]});
    if !grade.is_null() {
        out["grade"] = grade;
    }
    render(rt, "a", out).1
}

/// The background, away from the corners and the object.
const FREE: [usize; 4] = [40, 4, 56, 14];
const BALL: [usize; 4] = [42, 42, 54, 54];

#[test]
fn every_field_does_what_it_says() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    apply(
        &rt,
        json!({"version": 1, "scene": "a", "ops": [
            {"op": "material.create", "id": "red", "base_color": [0.6, 0.1, 0.1, 1], "roughness": 1},
            {"op": "mesh.sphere", "id": "s", "radius": 0.5},
            {"op": "node.create", "id": "n", "mesh": "s", "material": "red"},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 3], "target": [0, 0, 0], "vertical_fov_deg": 30}]}),
    );
    let plain = picture(&rt, Value::Null);
    let at = |g: Value, r| mean(&picture(&rt, g)[0], r);
    let grey = mean(&plain[0], FREE);
    let red = mean(&plain[0], BALL);
    // Nothing set changes nothing.
    assert_eq!(picture(&rt, json!({}))[0], plain[0]);
    assert_eq!(picture(&rt, json!("noir"))[1], plain[1], "IDs stay");

    assert!(at(json!({"exposure": 1}), FREE)[1] > grey[1] + 25.0);
    assert!(at(json!({"exposure": -1}), FREE)[1] < grey[1] - 25.0);
    let [r, _, b] = at(json!({"warmth": 0.5}), FREE);
    assert!(r > b + 25.0, "{r} {b}");
    let [r, g, _] = at(json!({"tint": -0.5}), FREE);
    assert!(g > r + 8.0, "{r} {g}");
    let [r, g, b] = at(json!({"saturation": 0}), BALL);
    assert!((r - g).abs() < 1.0 && (g - b).abs() < 1.0 && red[0] > red[1] + 60.0);
    // Grey of 149 is above the middle, the red's green channel far below.
    let hard = json!({"contrast": 1.8});
    assert!(at(hard.clone(), FREE)[1] > grey[1] + 5.0 && at(hard, BALL)[1] < red[1] - 10.0);
    let teal = at(json!({"shadows": [0, 0.5, 0.6]}), BALL);
    assert!(teal[2] > red[2] + 2.0 && teal[0] < red[0] - 2.0, "{teal:?}");
    let dim = json!({"vignette": 1});
    assert!(at(dim.clone(), [0, 0, 6, 6])[1] < 0.4 * grey[1]);
    assert!(at(dim, [40, 0, 56, 6])[1] > 0.6 * grey[1]);
    // Grain: as bright as before, but uneven, and the same each time it is rendered.
    let film = picture(&rt, json!({"grain": 1})).remove(0);
    let top = [0, 0, 96, 14];
    let m = mean(&film, top);
    assert!((m[1] - mean(&plain[0], top)[1]).abs() < 3.0, "{m:?}");
    assert_ne!(mean(&film, [40, 4, 41, 5]), mean(&film, [41, 4, 42, 5]));
    assert_eq!(film, picture(&rt, json!({"grain": 1}))[0]);
}

#[test]
fn styles_can_be_changed_and_wrong_ones_are_refused() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    apply(
        &rt,
        json!({"version": 1, "scene": "a", "ops": [
            {"op": "mesh.sphere", "id": "s", "radius": 0.5},
            {"op": "node.create", "id": "n", "mesh": "s"},
            {"op": "render.settings", "grade": "noir"},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 3], "target": [0, 0, 0]}]}),
    );
    // The scene's own look, and one of the request instead.
    let scene = picture(&rt, Value::Null);
    assert_eq!(scene[0], picture(&rt, json!("noir"))[0]);
    let clean = json!({"style": "noir", "grain": 0, "vignette": 0});
    let clean = picture(&rt, clean);
    assert_ne!(scene[0], clean[0]);
    assert_eq!(mean(&clean[0], [0, 0, 4, 4]), mean(&clean[0], FREE));
    for (grade, path) in [
        (json!("sepia"), "/grade"),
        (json!({"style": "sepia"}), "/grade/style"),
        (json!({"contrast": 9}), "/grade/contrast"),
        (json!({"shadows": [2, 0, 0]}), "/grade/shadows"),
    ] {
        let out = json!({"kind": "render", "camera": "cam", "grade": grade});
        let req = json!({"version": 1, "scene": "a", "ops": [], "outputs": [out]});
        let r = serde_json::to_value(rt.apply_value(req)).unwrap();
        let e = &r["outputs"][0]["error"];
        assert_eq!(e["code"], "INVALID_VALUE", "{r}");
        assert!(e["path"].as_str().unwrap().ends_with(path), "{e}");
    }
}
