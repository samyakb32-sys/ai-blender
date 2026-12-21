//! Point lights: inverse-square falloff, the `range` cut-off and cube-map shadows; and
//! the cube-map face layout they share with reflection probes (what is below an object
//! shows in the lower half of its reflection).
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

fn luma(rgb: &[u16]) -> f64 {
    0.2126 * rgb[0] as f64 + 0.7152 * rgb[1] as f64 + 0.0722 * rgb[2] as f64
}

/// Luma of the pixel at (x, y).
fn at(png: &[u8], x: u32, y: u32) -> f64 {
    let (w, _, c, v) = decode(png);
    let i = (y * w + x) as usize * c;
    luma(&v[i..i + 3])
}

/// A white floor seen straight down from 8 m above (-1, 0, 0), image right = +x, with a
/// 0.5 m box at the origin and the given point light. Only the light shines (preset none)
/// at a fixed exposure. Pixels per metre on the floor: 128 / (2 * 8 * tan(22.5 deg)).
fn floor_scene(rt: &Runtime, name: &str, light: Value) {
    apply(
        rt,
        json!({"version": 1, "scene": name, "ops": [
            {"op": "material.create", "id": "white", "base_color": [0.8, 0.8, 0.8, 1]},
            {"op": "mesh.plane", "id": "floor", "size": [12, 12]},
            {"op": "mesh.box", "id": "cube", "size": [0.5, 0.5, 0.5]},
            {"op": "node.create", "id": "f", "mesh": "floor", "material": "white"},
            {"op": "node.create", "id": "c", "mesh": "cube", "material": "white",
             "translation": [0, 0.25, 0]},
            light,
            {"op": "camera.look_at", "id": "cam", "eye": [-1, 8, 0], "target": [-1, 0, 0],
             "up": [0, 0, -1], "vertical_fov_deg": 45}
        ]}),
    );
}

fn floor_render(rt: &Runtime, name: &str) -> Vec<u8> {
    let (_, pngs) = render(
        rt,
        name,
        json!({"camera": "cam", "size": [128, 128], "preset": "none", "exposure_ev100": 5}),
    );
    pngs.into_iter().next().unwrap()
}

/// Pixel x of floor point x (metres) on the centre row.
fn px(x: f64) -> u32 {
    let per_m = 128.0 / (2.0 * 8.0 * (22.5f64).to_radians().tan());
    (64.0 + (x + 1.0) * per_m) as u32
}

#[test]
fn point_light_falls_off_with_distance_and_range_cuts_it() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Light 1.5 m above (-1, 0, 0), well away from the box.
    floor_scene(
        &rt,
        "fall",
        json!({"op": "light.point", "id": "bulb", "position": [-1, 1.5, 0],
               "lumens": 3000, "shadows": false}),
    );
    let img = floor_render(&rt, "fall");
    let (under, near, far) = (
        at(&img, px(-1.0), 64),
        at(&img, px(-2.0), 64),
        at(&img, px(-4.0), 64),
    );
    assert!(
        under > near && near > far * 1.5 && far > 2.0,
        "brightness falls with distance: {under} {near} {far}"
    );
    floor_scene(
        &rt,
        "range",
        json!({"op": "light.point", "id": "bulb", "position": [-1, 1.5, 0],
               "lumens": 3000, "shadows": false, "range": 2.0}),
    );
    let img = floor_render(&rt, "range");
    let (under_r, far_r) = (at(&img, px(-1.0), 64), at(&img, px(-4.0), 64));
    assert!(under_r > under * 0.5, "inside range still lit: {under_r}");
    assert!(far_r < 1.0, "beyond range: no light ({far_r})");
}

#[test]
fn point_light_casts_a_cube_map_shadow() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Light at x = -1, 2 m up; the box at the origin shadows the floor from x = 0.25 to
    // about 0.67. Floor x = 0.45 and x = -2.45 are the same distance from the light.
    let light = |shadows: bool| {
        json!({"op": "light.point", "id": "bulb", "position": [-1, 2, 0], "lumens": 4000,
               "shadows": shadows})
    };
    floor_scene(&rt, "sh", light(true));
    let img = floor_render(&rt, "sh");
    let (shadowed, lit) = (at(&img, px(0.45), 64), at(&img, px(-2.45), 64));
    assert!(
        shadowed < lit * 0.3,
        "box shadow on the floor: {shadowed} vs {lit}"
    );
    floor_scene(&rt, "nosh", light(false));
    let img = floor_render(&rt, "nosh");
    let (a, b) = (at(&img, px(0.45), 64), at(&img, px(-2.45), 64));
    assert!((a - b).abs() < 0.1 * b, "no shadow when off: {a} vs {b}");
}

#[test]
fn reflections_show_what_is_below_in_the_lower_half() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A chrome ball over a bright green slab, seen from the side: the slab must show in
    // the lower half of the ball. A cube map with flipped faces puts it at the top.
    apply(
        &rt,
        json!({"version": 1, "scene": "below", "ops": [
            {"op": "material.create", "id": "chrome", "base_color": [0.95, 0.95, 0.95, 1],
             "metallic": 1, "roughness": 0.05},
            {"op": "material.create", "id": "green", "base_color": [0.05, 0.8, 0.05, 1]},
            {"op": "mesh.sphere", "id": "ball", "radius": 0.5},
            {"op": "mesh.box", "id": "slab", "size": [3, 0.1, 3]},
            {"op": "node.create", "id": "b", "mesh": "ball", "material": "chrome"},
            {"op": "node.create", "id": "s", "mesh": "slab", "material": "green",
             "translation": [0, -0.7, 0]},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 4], "target": [0, 0, 0]}
        ]}),
    );
    let (_, pngs) = render(
        &rt,
        "below",
        json!({"camera": "cam", "size": [128, 128], "reflections": true,
               "passes": ["color", "object_id"]}),
    );
    let ids = decode(&pngs[1]).3;
    let (w, _, c, v) = decode(&pngs[0]);
    let green = |lower: bool| {
        let (mut s, mut n) = (0.0, 0.0);
        for (i, &id) in ids.iter().enumerate() {
            if id == 1 && ((i / w as usize) >= 64) == lower {
                let p = &v[i * c..i * c + 3];
                s += p[1] as f64 - (p[0] as f64 + p[2] as f64) / 2.0;
                n += 1.0;
            }
        }
        s / n
    };
    let (low, high) = (green(true), green(false));
    assert!(
        low > high + 20.0,
        "green below shows low in the ball: lower {low}, upper {high}"
    );
}

#[test]
fn spot_light_lights_only_its_cone() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Straight down from 2 m over (-1, 0, 0), 40 degree cone: lit radius 2 * tan(20) =
    // 0.73 m. Floor 0.4 m from the centre is inside, 1.2 m outside.
    floor_scene(
        &rt,
        "spot",
        json!({"op": "light.spot", "id": "s", "position": [-1, 2, 0], "angle_deg": 40,
               "blend": 0.1, "lumens": 4000, "shadows": false}),
    );
    let img = floor_render(&rt, "spot");
    let (centre, inside, outside) = (
        at(&img, px(-1.0), 64),
        at(&img, px(-1.4), 64),
        at(&img, px(-2.2), 64),
    );
    assert!(
        centre > 30.0 && inside > 30.0,
        "cone lit: {centre} {inside}"
    );
    assert!(outside < 1.0, "outside the cone: {outside}");
    // Aimed with target instead: the same cone off to the side.
    floor_scene(
        &rt,
        "aimed",
        json!({"op": "light.spot", "id": "s", "position": [-1, 2, 0], "target": [-2.5, 0, 0],
               "angle_deg": 40, "lumens": 4000, "shadows": false}),
    );
    let img = floor_render(&rt, "aimed");
    assert!(at(&img, px(-2.5), 64) > 10.0 * at(&img, px(-1.0), 64).max(0.1));
}
