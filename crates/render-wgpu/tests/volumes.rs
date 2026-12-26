//! Smoke, fire and fog in renders: what they hide, the light they give and take.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::io::Cursor;
use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn runtime() -> Option<Runtime> {
    let r = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(Runtime::new(Config::default()).with_renderer(r))
}

struct Picture {
    width: usize,
    rgb: Vec<[f64; 3]>,
}

impl Picture {
    fn at(&self, x: usize, y: usize) -> [f64; 3] {
        self.rgb[y * self.width + x]
    }
    /// Green at a place given as shares of the width and height.
    fn green(&self, x: f64, y: f64) -> f64 {
        let h = self.rgb.len() / self.width;
        self.at((x * self.width as f64) as usize, (y * h as f64) as usize)[1]
    }
}

/// Render `ops` as a new scene seen by camera `cam`, lit by its own lights only.
fn shot(rt: &Runtime, ops: Vec<Value>, look: Value) -> Picture {
    let mut out = json!({"kind": "render", "camera": "cam", "size": [160, 160],
        "preset": "none", "exposure_ev100": 6});
    out.as_object_mut()
        .unwrap()
        .extend(look.as_object().unwrap().clone());
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let scene = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let r = rt.apply_value(
        json!({"version": 1, "scene": format!("s{scene}"), "ops": ops, "outputs": [out]}),
    );
    let v = serde_json::to_value(r).unwrap();
    assert_eq!(v["ok"], true, "{v:#}");
    let o = &v["outputs"][0];
    assert_eq!(o["ok"], true, "{o:#}");
    let png = rt
        .artifact(o["artifacts"][0]["id"].as_str().unwrap())
        .unwrap();
    let mut reader = png::Decoder::new(Cursor::new(&png.bytes[..]))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let step = info.color_type.samples();
    Picture {
        width: info.width as usize,
        rgb: buf[..info.buffer_size()]
            .chunks_exact(step)
            .map(|p| [p[0] as f64, p[1] as f64, p[2] as f64])
            .collect(),
    }
}

fn floor() -> Vec<Value> {
    vec![
        json!({"op": "material.create", "id": "white", "base_color": [0.6, 0.6, 0.6, 1], "roughness": 1}),
        json!({"op": "mesh.plane", "id": "p", "size": [8, 8]}),
        json!({"op": "node.create", "id": "f", "mesh": "p", "material": "white"}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 8, 0], "target": [0, 0, 0],
               "up": [0, 0, -1], "vertical_fov_deg": 28}),
    ]
}

fn with(mut ops: Vec<Value>, more: Value) -> Vec<Value> {
    ops.extend(more.as_array().unwrap().iter().cloned());
    ops
}

/// The floor picture is 4 m wide: share of it for a place in metres.
fn on(x: f64) -> f64 {
    0.5 + x / (2.0 * 8.0 * 14f64.to_radians().tan())
}

const DARK: f64 = 0.0001;

fn sun() -> Value {
    json!({"op": "light.directional", "id": "sun", "direction": [0, -1, 0], "lux": 1000})
}

#[test]
fn thick_smoke_shades_the_floor_beside_what_it_hides() {
    let Some(rt) = runtime() else { return };
    // Light comes in at a slant, so the shadow falls beside the smoke.
    let slant =
        json!({"op": "light.directional", "id": "sun", "direction": [1, -1, 0], "lux": 1000});
    let smoke = json!({"op": "volume.create", "id": "v", "at": [0, 1, 0], "size": [0.8, 0.8, 0.8],
        "density": "40", "color": [0.02, 0.02, 0.02], "detail": 24});
    let look = json!({"exposure_ev100": 8});
    let clear = shot(&rt, with(floor(), json!([slant])), look.clone());
    let hazy = shot(&rt, with(floor(), json!([slant, smoke])), look);
    let (mid, shade, free) = ((0.5, 0.5), (on(1.0), 0.5), (on(-1.4), 0.5));
    assert!(hazy.green(mid.0, mid.1) < 0.35 * clear.green(mid.0, mid.1));
    assert!(hazy.green(shade.0, shade.1) < 0.5 * clear.green(shade.0, shade.1));
    let (a, b) = (hazy.green(free.0, free.1), clear.green(free.0, free.1));
    assert!((a - b).abs() < 3.0, "{a} {b}");
}

#[test]
fn a_fire_lights_what_is_near_it() {
    let Some(rt) = runtime() else { return };
    let night =
        json!({"op": "light.directional", "id": "sun", "direction": [0, -1, 0], "lux": DARK});
    let fire = json!({"op": "volume.smoke", "id": "v", "detail": 20, "to": 0, "lead_in": 0.5,
        "sources": [{"at": [0, 0.15, 0], "radius": 0.2, "fire": 1, "smoke": 0}]});
    let far = ((on(1.0) * 160.0) as usize, 80);
    let night_only = with(floor(), json!([night]));
    let burning = with(floor(), json!([night, fire]));
    let dark = shot(&rt, night_only, json!({})).at(far.0, far.1);
    let picture = shot(&rt, burning.clone(), json!({}));
    let lit = picture.at(far.0, far.1);
    assert!(dark[0] < 5.0, "{dark:?}");
    assert!(lit[0] > 20.0, "{lit:?}");
    assert!(lit[0] > lit[2] + 10.0, "firelight is warm: {lit:?}");
    // Flames are as bright as the picture needs, whatever the exposure.
    let other = shot(&rt, burning, json!({"exposure_ev100": 9})).at(far.0, far.1);
    assert!((lit[0] - other[0]).abs() < 2.0, "{lit:?} {other:?}");
    // The flame itself is the brightest thing.
    assert!(picture.at(80, 80)[0] > 1.5 * lit[0]);
}

#[test]
fn smoke_shows_before_an_empty_background() {
    let Some(rt) = runtime() else { return };
    let fog = json!({"op": "volume.create", "id": "v", "at": [0, 1, 0], "size": [1, 1, 1],
        "density": "20", "detail": 16});
    let cam = json!({"op": "camera.look_at", "id": "cam", "eye": [0, 1, 5], "target": [0, 1, 0],
        "vertical_fov_deg": 28});
    let look = json!({"background": [0, 0, 0], "exposure_ev100": 8});
    let p = shot(&rt, vec![cam, fog, sun()], look);
    assert!(p.green(0.5, 0.35) > 60.0, "{}", p.green(0.5, 0.35));
    assert!(p.green(0.05, 0.05) < 2.0);
}

#[test]
fn flames_show_in_mirrors_and_through_glass() {
    let Some(rt) = runtime() else { return };
    let base = json!([
        {"op": "light.directional", "id": "sun", "direction": [0, -1, 0], "lux": DARK},
        {"op": "camera.look_at", "id": "cam", "eye": [0, 1, 3], "target": [0, 1, 0],
            "vertical_fov_deg": 30},
        {"op": "mesh.box", "id": "b", "size": [6, 6, 0.1]}]);
    let fire = |z: f64| {
        json!({"op": "volume.smoke", "id": "v", "detail": 20, "to": 0, "lead_in": 0.5,
            "sources": [{"at": [0, 0.5, z], "radius": 0.5, "fire": 1, "smoke": 0}]})
    };
    let mirror = json!([
        {"op": "material.create", "id": "m", "base_color": [1, 1, 1, 1], "metallic": 1,
            "roughness": 0},
        {"op": "node.create", "id": "wall", "mesh": "b", "material": "m",
            "translation": [0, 1, -1]}]);
    let glass = json!([
        {"op": "material.create", "id": "g", "base_color": [1, 1, 1, 1], "roughness": 0,
            "transmission": 1},
        {"op": "node.create", "id": "pane", "mesh": "b", "material": "g",
            "translation": [0, 1, 1]}]);
    let red = |more: &Value, fire: Option<Value>, look: Value| {
        let mut ops = base.as_array().unwrap().clone();
        ops.extend(more.as_array().unwrap().clone());
        ops.extend(fire);
        shot(&rt, ops, look).at(80, 80)[0]
    };
    for look in [
        json!({"quality": "high"}),
        json!({"quality": "final", "samples": 16}),
    ] {
        let free = red(&json!([]), Some(fire(-1.0)), look.clone());
        let through = red(&glass, Some(fire(-1.0)), look.clone());
        assert!(free > 100.0 && through > 0.7 * free, "{free} {through}");
        // The fire is behind the camera.
        let dark = red(&mirror, None, look.clone());
        let seen = red(&mirror, Some(fire(5.0)), look.clone());
        assert!(seen > dark + 80.0, "{look}: {dark} {seen}");
    }
}
