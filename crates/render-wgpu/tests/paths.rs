//! Pictures made of whole light paths (`quality: "final"`).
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

fn grey(id: &str, v: f64) -> Value {
    json!({"op": "material.create", "id": id, "base_color": [v, v, v, 1], "roughness": 1})
}

/// A room lit by one lamp in its ceiling, with `more` in it, seen from the open side.
fn room(rt: &Runtime, scene: &str, more: Value) {
    let mut ops = vec![
        grey("wall", 0.6),
        json!({"op": "mesh.box", "id": "slab", "size": [4, 0.1, 4]}),
        json!({"op": "node.create", "id": "floor", "mesh": "slab", "material": "wall", "translation": [0, -0.05, 0]}),
        json!({"op": "node.create", "id": "ceiling", "mesh": "slab", "material": "wall", "translation": [0, 3.05, 0]}),
        json!({"op": "mesh.box", "id": "back_wall", "size": [4, 3, 0.1]}),
        json!({"op": "node.create", "id": "back", "mesh": "back_wall", "material": "wall", "translation": [0, 1.5, -2.05]}),
        json!({"op": "light.area", "id": "lamp", "position": [0, 2.9, 0], "target": [0, 0, 0], "size": [0.5, 0.5], "lumens": 5000}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 1.6, 5], "target": [0, 1, 0], "vertical_fov_deg": 40}),
    ];
    ops.extend(more.as_array().unwrap().iter().cloned());
    apply(rt, json!({"version": 1, "scene": scene, "ops": ops}));
}

fn picture(quality: &str, more: Value) -> Value {
    let mut out = json!({"camera": "cam", "preset": "none", "size": [160, 120], "exposure_ev100": 8,
        "quality": quality, "tonemap": "agx"});
    let all = out.as_object_mut().unwrap();
    all.extend(more.as_object().unwrap().clone());
    out
}

/// In a closed space whose walls glow with `e` and send back a share `a` of what they get,
/// it is `e / (1 - a)` bright everywhere, however often light has to turn round for it.
#[test]
fn a_glowing_furnace_is_as_bright_as_all_its_bounces() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let furnace = |scene: &str, albedo: f64, glow: f64| {
        let ops = json!([
            {"op": "material.create", "id": "wall", "base_color": [albedo, albedo, albedo, 1],
                "roughness": 1, "emissive": [glow, glow, glow]},
            {"op": "mesh.sphere", "id": "round", "radius": 2, "segments": 64, "rings": 32},
            {"op": "node.create", "id": "ball", "mesh": "round", "material": "wall"},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 1], "target": [0, 0, -2], "vertical_fov_deg": 60}
        ]);
        apply(&rt, json!({"version": 1, "scene": scene, "ops": ops}));
        let out = json!({"camera": "cam", "preset": "none", "size": [48, 48], "quality": "final",
            "samples": 64, "tonemap": "neutral", "glow": false});
        mean(&render(&rt, scene, out).1[0], [8, 8, 40, 40])[1]
    };
    // The same light in the end: all of it from the wall itself, or most of it sent round.
    let direct = furnace("plain", 0.0, 0.3);
    let sent = furnace("round", 0.6, 0.12);
    assert!(direct > 60.0, "it glows: {direct}");
    assert!((direct - sent).abs() < 4.0, "{direct} and {sent}");
}

#[test]
fn it_is_as_bright_as_high_quality_and_the_same_each_time() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let box_ops = json!([
        grey("grey", 0.5),
        {"op": "mesh.box", "id": "block", "size": [0.8, 0.8, 0.8]},
        {"op": "node.create", "id": "cube", "mesh": "block", "material": "grey", "translation": [0.8, 0.4, 0]}
    ]);
    room(&rt, "room", box_ops);
    let (_, high) = render(&rt, "room", picture("high", json!({})));
    let (o, last) = render(&rt, "room", picture("final", json!({"samples": 32})));
    let paths = o["render"]["traced_paths"].as_u64().unwrap();
    assert!(paths > 160 * 120 * 20, "{paths} paths");
    for part in [[10, 85, 60, 115], [50, 30, 110, 60], [60, 5, 100, 12]] {
        let (a, b) = (mean(&high[0], part)[1], mean(&last[0], part)[1]);
        assert!((a - b).abs() < 6.0, "{part:?}: high {a}, final {b}");
    }
    let (_, again) = render(&rt, "room", picture("final", json!({"samples": 32})));
    assert_eq!(last[0], again[0], "paths are thrown the same way each time");
}

/// Glass takes light away around the spot into which it gathers it.
#[test]
fn a_glass_ball_gathers_light_on_the_floor() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let ball = |material: Value| {
        json!([material,
            {"op": "mesh.sphere", "id": "round", "radius": 0.4, "segments": 64, "rings": 32},
            {"op": "node.create", "id": "ball", "mesh": "round", "material": "it", "translation": [0, 0.75, 0]},
            {"op": "camera.look_at", "id": "above", "eye": [0, 1.6, 2.2], "target": [0, 0, 0], "vertical_fov_deg": 40}
        ])
    };
    let glass = json!({"op": "material.create", "id": "it", "base_color": [1, 1, 1, 1], "roughness": 0,
        "transmission": 1, "ior": 1.5});
    room(&rt, "glass", ball(glass));
    room(&rt, "solid", ball(grey("it", 0.5)));
    room(
        &rt,
        "empty",
        json!([{"op": "camera.look_at", "id": "above", "eye": [0, 1.6, 2.2],
        "target": [0, 0, 0], "vertical_fov_deg": 40}]),
    );
    let look = json!({"camera": "above", "samples": 32});
    let [glass, solid, empty] = ["glass", "solid", "empty"]
        .map(|s| render(&rt, s, picture("final", look.clone())).1.remove(0));
    // Below the ball, just in front of where it hides the floor.
    let columns = |png: &[u8], y: usize| -> Vec<f64> {
        (0..160)
            .map(|x| mean(png, [x, y, x + 1, y + 1])[1])
            .collect()
    };
    let most = |png: &[u8]| {
        (62..80)
            .flat_map(|y| columns(png, y)[70..90].to_vec())
            .fold(0.0, f64::max)
    };
    let (g, s, e) = (most(&glass), most(&solid), most(&empty));
    assert!(g > e + 25.0, "a bright spot: {g} on a floor of {e}");
    assert!(s < e + 25.0, "none under a solid ball: {s}");
}

/// Sunlight goes straight on behind a window, however large: the shadow of a thin bar is as sharp
/// and as dark as without the glass (which here mirrors nothing back into it).
#[test]
fn sun_through_a_window_stays_sharp() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let seen = |scene: &str, glass: bool| {
        let mut ops = vec![
            grey("wall", 0.5),
            json!({"op": "material.create", "id": "clear", "base_color": [1, 1, 1, 1], "roughness": 0,
                "transmission": 1, "ior": 1}),
            json!({"op": "mesh.box", "id": "slab", "size": [8, 0.1, 8]}),
            json!({"op": "node.create", "id": "floor", "mesh": "slab", "material": "wall", "translation": [0, -0.05, 0]}),
            json!({"op": "mesh.box", "id": "stick", "size": [0.06, 0.06, 6]}),
            json!({"op": "node.create", "id": "bar", "mesh": "stick", "material": "wall", "translation": [0, 0.9, 0]}),
            json!({"op": "light.sun", "id": "sun", "elevation_deg": 60, "azimuth_deg": 90}),
            json!({"op": "camera.look_at", "id": "cam", "eye": [-0.5, 0.8, 0.8], "target": [-0.5, 0, 0], "vertical_fov_deg": 40}),
        ];
        if glass {
            ops.push(json!({"op": "mesh.box", "id": "pane", "size": [7, 0.01, 7]}));
            ops.push(json!({"op": "node.create", "id": "window", "mesh": "pane", "material": "clear", "translation": [0, 1.2, 0]}));
        }
        apply(&rt, json!({"version": 1, "scene": scene, "ops": ops}));
        let look = json!({"exposure_ev100": 14, "samples": 32});
        let png = render(&rt, scene, picture("final", look)).1.remove(0);
        let row: Vec<f64> = (0..160)
            .map(|x| mean(&png, [x, 55, x + 1, 65])[1])
            .collect();
        let (low, high) = (
            row.iter().copied().fold(f64::MAX, f64::min),
            mean(&png, [5, 55, 30, 65])[1],
        );
        (low, high)
    };
    let (dark, lit) = seen("open", false);
    let (behind, through) = seen("shut", true);
    assert!(lit > dark + 60.0, "a shadow: {dark} on {lit}");
    assert!(
        (through - lit).abs() < 15.0,
        "{through} behind glass, {lit} without"
    );
    assert!(
        (behind - dark).abs() < 15.0,
        "{behind} behind glass, {dark} without"
    );
}

#[test]
fn a_lens_blurs_what_is_behind_and_textures_stay_sharp() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let more = json!([
        {"op": "light.area", "id": "front", "position": [0, 2, 4.5], "target": [0, 1, 0], "size": [0.5, 0.5], "lumens": 6000},
        {"op": "texture.create", "id": "checks", "pattern": {"kind": "checker", "repeat": 6,
            "colors": [[0.05, 0.05, 0.05], [0.9, 0.9, 0.9]]}},
        {"op": "material.create", "id": "checked", "base_color": [1, 1, 1, 1], "base_color_texture": "checks", "roughness": 1},
        {"op": "mesh.plane", "id": "card", "size": [1, 1]},
        {"op": "node.create", "id": "near", "mesh": "card", "material": "checked", "translation": [-0.6, 1, 1.5],
            "rotation_euler_deg": [90, 0, 0]},
        {"op": "node.create", "id": "far", "mesh": "card", "material": "checked", "translation": [0.8, 1, -1.8],
            "rotation_euler_deg": [90, 0, 0]}
    ]);
    room(&rt, "cards", more);
    let look = |more: Value| render(&rt, "cards", picture("final", more)).1.remove(0);
    let sharp = look(json!({"samples": 32}));
    let deep = look(json!({"samples": 32, "focus": {"node": "near", "f_stop": 0.1}}));
    let contrast = |png: &[u8], [x0, y0, x1, y1]: [usize; 4]| {
        let v: Vec<f64> = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| mean(png, [x, y, x + 1, y + 1])[1])
            .collect();
        let m = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|v| (v - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    };
    let (near, far) = ([34, 50, 70, 86], [90, 45, 108, 63]);
    assert!(contrast(&sharp, near) > 30.0, "{}", contrast(&sharp, near));
    assert!(contrast(&deep, near) > 0.8 * contrast(&sharp, near));
    let (a, b) = (contrast(&sharp, far), contrast(&deep, far));
    assert!(a > 15.0 && b < 0.4 * a, "far: {a}, then {b}");
}

#[test]
fn what_it_cannot_do_is_said() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    room(&rt, "said", json!([]));
    for (out, path) in [
        (picture("high", json!({"samples": 64})), "/samples"),
        (picture("final", json!({"samples": 2})), "/samples"),
        (picture("final", json!({"drawn": {}})), "/quality"),
        (picture("best", json!({})), "/quality"),
    ] {
        let mut out = out;
        out["kind"] = json!("render");
        let req = json!({"version": 1, "scene": "said", "ops": [], "outputs": [out]});
        let v = serde_json::to_value(rt.apply_value(req)).unwrap();
        let text = v.to_string();
        assert!(
            text.contains(path) && text.contains("INVALID_VALUE"),
            "{text}"
        );
    }
}
