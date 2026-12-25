//! Pictures that look drawn (`drawn`): outlines, cartoon bands, ink and pencil.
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

/// A red ball and a grey box in front of a plain background.
fn scene(rt: &Runtime, name: &str) {
    apply(
        rt,
        json!({"version": 1, "scene": name, "ops": [
            {"op": "material.create", "id": "red", "base_color": [0.7, 0.05, 0.05, 1], "roughness": 0.9},
            {"op": "material.create", "id": "grey", "base_color": [0.5, 0.5, 0.5, 1], "roughness": 0.9},
            {"op": "mesh.sphere", "id": "s", "radius": 0.5, "segments": 64},
            {"op": "mesh.box", "id": "b", "size": [0.8, 0.8, 0.8]},
            {"op": "node.create", "id": "ball", "mesh": "s", "material": "red", "translation": [-0.7, 0, 0]},
            {"op": "node.create", "id": "box", "mesh": "b", "material": "grey", "translation": [0.7, 0, 0], "rotation_euler_deg": [0, 45, 0]},
            {"op": "light.directional", "id": "l", "direction": [-1, -0.2, -0.2], "lux": 1000},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 5], "target": [0, 0, 0], "vertical_fov_deg": 28}]}),
    );
}

const SIZE: usize = 256;

fn picture(rt: &Runtime, name: &str, drawn: Value) -> Vec<Vec<u8>> {
    let mut out = json!({"camera": "cam", "size": [SIZE, SIZE], "background": [0.3, 0.3, 0.3],
        "passes": ["color", "object_id", "depth"]});
    out["drawn"] = drawn;
    render(rt, name, out).1
}

/// Share of the pixels in a rectangle whose brightest channel is below `most`.
fn dark(png: &[u8], [x0, y0, x1, y1]: [usize; 4], most: u16) -> f64 {
    let (w, _, c, v) = decode(png);
    let at = |x: usize, y: usize| &v[(y * w as usize + x) * c..][..3];
    let all = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y)));
    let n = all.filter(|(x, y)| at(*x, *y).iter().all(|v| *v < most));
    n.count() as f64 / ((x1 - x0) * (y1 - y0)) as f64
}

#[test]
fn lines_go_around_things_and_along_sharp_edges_only() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    scene(&rt, "a");
    let look = |lines: f64| json!({"lines": lines, "bands": 1});
    let bare = picture(&rt, "a", look(0.0));
    let thin = picture(&rt, "a", look(2.0));
    let thick = picture(&rt, "a", look(6.0));
    let all = [0, 0, SIZE, SIZE];
    assert_eq!(dark(&bare[0], all, 40), 0.0);
    let (a, b) = (dark(&thin[0], all, 40), dark(&thick[0], all, 40));
    assert!(a > 0.01 && a < 0.05 && b > 2.0 * a, "{a} {b}");
    // The ball: 0.5 m at 5 m, 51 pixels; nothing within it.
    let x = 128 - (0.7 / 5.0 / 14f64.to_radians().tan() * 128.0) as usize;
    assert_eq!(dark(&thick[0], [x - 30, 98, x + 30, 158], 40), 0.0);
    // The box turned by 45 degrees: one edge upright in its middle.
    let x = 256 - x;
    let middle = dark(&thin[0], [x - 12, 108, x + 12, 148], 90);
    assert!(middle > 0.02 && middle < 0.15, "{middle}");
    assert_eq!(dark(&bare[0], [x - 12, 108, x + 12, 148], 90), 0.0);
    // What is where stays exact.
    assert_eq!((&thin[1], &thin[2]), (&bare[1], &bare[2]));
    assert_eq!((&thin[1], &thin[2]), (&thick[1], &thick[2]));
}

#[test]
fn cartoons_have_few_steps_of_light() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    scene(&rt, "a");
    let x = 128 - (0.7 / 5.0 / 14f64.to_radians().tan() * 128.0) as usize;
    let steps = |bands: u32| {
        let png = &picture(&rt, "a", json!({"lines": 0, "bands": bands}))[0];
        let (w, _, c, v) = decode(png);
        let mut seen = std::collections::BTreeMap::new();
        for y in 85..171 {
            for x in x - 30..x + 30 {
                let red = v[(y * w as usize + x) * c];
                *seen.entry(red / 4).or_insert(0) += 1;
            }
        }
        let most: usize = seen.values().sum();
        // Those that cover a good part of it, and how much they do together.
        let big: Vec<usize> = seen.into_values().filter(|n| *n * 25 > most).collect();
        (big.len(), big.iter().sum::<usize>() as f64 / most as f64)
    };
    for bands in [1, 2, 3] {
        let (n, share) = steps(bands);
        assert!(
            n <= bands as usize + 1 && share > 0.9,
            "{bands}: {n} {share}"
        );
    }
    assert!(steps(3).0 >= 2);
}

#[test]
fn ink_is_black_on_white_and_denser_in_the_dark() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    scene(&rt, "a");
    let x = 128 - (0.7 / 5.0 / 14f64.to_radians().tan() * 128.0) as usize;
    for style in ["ink", "pencil"] {
        let png = &picture(&rt, "a", json!(style))[0];
        let (_, _, c, v) = decode(png);
        let colour = |p: &[u16]| p[0].abs_diff(p[2]) > 12;
        assert!(!v.chunks(c).any(colour), "{style} has colours");
        let paper = mean(png, [2, 2, 40, 40]);
        assert!(paper[0] > 240.0, "{style}: {paper:?}");
        // The light comes from the right.
        let (lit, dark) = ([x + 5, 98, x + 35, 158], [x - 40, 98, x - 15, 158]);
        let (lit, dark) = (mean(png, lit)[0], mean(png, dark)[0]);
        assert!(dark < lit - 15.0, "{style}: {dark} {lit}");
    }
}

#[test]
fn wrong_values_name_the_field() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    scene(&rt, "a");
    for (drawn, path) in [
        (json!("oil"), "/drawn"),
        (json!({"style": "oil"}), "/drawn/style"),
        (json!({"bands": 9}), "/drawn/bands"),
        (json!({"lines": -1}), "/drawn/lines"),
        (json!({"line_color": [2, 0, 0]}), "/drawn/line_color"),
    ] {
        let out = json!({"kind": "render", "camera": "cam", "drawn": drawn});
        let req = json!({"version": 1, "scene": "a", "ops": [], "outputs": [out]});
        let r = serde_json::to_value(rt.apply_value(req)).unwrap();
        let e = &r["outputs"][0]["error"];
        let e = if e.is_null() { &r["error"] } else { e };
        assert_eq!(e["code"], "INVALID_VALUE", "{r}");
        assert!(e["path"].as_str().unwrap().ends_with(path), "{e}");
    }
}
