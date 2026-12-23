//! Camera blur and particles in renders.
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

/// A black wall 10 m away and a small white square 2 m away, which moves with `track`.
fn scene(track: Value) -> Vec<Value> {
    let mut ops = vec![
        json!({"op": "material.create", "id": "shine", "base_color": [0, 0, 0, 1], "emissive": [0.8, 0.8, 0.8]}),
        json!({"op": "material.create", "id": "dim", "base_color": [0, 0, 0, 1], "roughness": 1}),
        json!({"op": "mesh.box", "id": "wall", "size": [40, 40, 0.1]}),
        json!({"op": "mesh.box", "id": "card", "size": [0.4, 0.4, 0.01]}),
        json!({"op": "node.create", "id": "w", "mesh": "wall", "material": "dim", "translation": [0, 0, -10]}),
        json!({"op": "node.create", "id": "c", "mesh": "card", "material": "shine", "translation": [0, 0, -2]}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 0], "target": [0, 0, -1], "vertical_fov_deg": 40}),
    ];
    ops.extend(track.as_array().unwrap().iter().cloned());
    ops
}

/// Width over which the right edge of the card fades, in pixels, along the middle row.
fn edge(p: &Picture) -> usize {
    let row = (80..160).map(|x| p.at(x, 80)[1]);
    let (top, low) = (p.at(80, 80)[1], p.at(159, 80)[1]);
    let off = (top - low) * 0.08;
    assert!(off > 5.0, "{top} {low}");
    row.filter(|v| *v > low + off && *v < top - off).count()
}

#[test]
fn what_is_off_the_focus_is_blurred_the_more_the_wider_the_lens() {
    let Some(rt) = runtime() else { return };
    let focus = |f: Value| edge(&shot(&rt, scene(json!([])), json!({"focus": f})));
    assert!(edge(&shot(&rt, scene(json!([])), json!({}))) <= 1);
    assert!(focus(json!({"node": "c", "f_stop": 0.5})) <= 1);
    assert!(focus(json!({"distance": 2, "f_stop": 0.5})) <= 1);
    assert!(focus(json!({"at": [3, 0, -2], "f_stop": 0.5})) <= 1);
    let (a, b) = (
        focus(json!({"node": "w", "f_stop": 0.4})),
        focus(json!({"node": "w", "f_stop": 0.1})),
    );
    assert!(a >= 3 && b >= 2 * a, "{a} {b}");
}

#[test]
fn what_moves_smears_and_the_rest_does_not() {
    let Some(rt) = runtime() else { return };
    // 0.1 m a frame: 11 pixels, so half that with the shutter open half the time.
    let go = json!([{"op": "track.set", "node": "c", "path": "translation",
        "keys": [[0, [-1, 0, -2]], [20, [1, 0, -2]]]}]);
    let at = |blur: f64| {
        let look = json!({"motion_blur": blur, "frames": [10]});
        edge(&shot(&rt, scene(go.clone()), look))
    };
    assert!(at(0.0) <= 1);
    let (half, whole) = (at(0.5), at(1.0));
    assert!(
        (3..=7).contains(&half) && (8..=13).contains(&whole),
        "{half} {whole}"
    );
    let still = shot(
        &rt,
        scene(json!([])),
        json!({"motion_blur": 1, "frames": [10]}),
    );
    assert!(edge(&still) <= 1);
}

#[test]
fn a_moving_camera_smears_the_scene() {
    let Some(rt) = runtime() else { return };
    let go = json!([{"op": "camera.move", "camera": "cam", "linear": true, "keys": [
        {"frame": 0, "eye": [-1, 0, 0], "target": [-1, 0, -1]},
        {"frame": 20, "eye": [1, 0, 0], "target": [1, 0, -1]}]}]);
    let look = |blur: f64| json!({"motion_blur": blur, "frames": [10]});
    assert!(edge(&shot(&rt, scene(go.clone()), look(0.0))) <= 1);
    let wide = edge(&shot(&rt, scene(go), look(1.0)));
    assert!((8..=13).contains(&wide), "{wide}");
}

#[test]
fn particles_shine_in_their_own_colours() {
    let Some(rt) = runtime() else { return };
    let sparks = json!([
        {"op": "mesh.particles", "id": "p", "kind": "sparks", "source": {"at": [0, 0.35, -1.6]}, "color": [0.1, 1, 0.1],
         "shape": "ball", "radius": 0.02, "velocity": [0, 0, 0], "spread": 0.6, "burst": 300, "to": 20, "weight": 0},
        {"op": "material.create", "id": "hot", "base_color": [0, 0, 0, 1], "emissive": [0.8, 0.8, 0.8]},
        {"op": "node.create", "id": "n", "mesh": "p", "material": "hot"}]);
    let p = shot(&rt, scene(sparks), json!({"frames": [6]}));
    let green = p
        .rgb
        .iter()
        .filter(|c| c[1] > 100.0 && c[0] < 0.6 * c[1])
        .count();
    assert!(green > 100, "{green}");
}

#[test]
fn a_focus_that_is_nowhere_is_told() {
    let Some(rt) = runtime() else { return };
    let ask = |look: Value| {
        let mut out = json!({"kind": "render", "camera": "cam", "size": [32, 32]});
        out.as_object_mut()
            .unwrap()
            .extend(look.as_object().unwrap().clone());
        let r = rt.apply_value(json!({"version": 1, "scene": look.to_string().replace(|c: char| !c.is_ascii_alphanumeric(), "_"), "ops": scene(json!([])), "outputs": [out]}));
        let v = serde_json::to_value(r).unwrap();
        let e = &v["outputs"][0]["error"];
        (e["code"].clone(), e["path"].clone())
    };
    let bad = |look: Value, code: &str, path: &str| {
        assert_eq!(ask(look), (json!(code), json!(format!("/outputs/0{path}"))));
    };
    bad(
        json!({"focus": {"node": "x"}}),
        "UNKNOWN_NODE",
        "/focus/node",
    );
    bad(
        json!({"focus": {"f_stop": 0}}),
        "INVALID_VALUE",
        "/focus/f_stop",
    );
    bad(
        json!({"focus": {"node": "c", "distance": 1}}),
        "INVALID_VALUE",
        "/focus",
    );
    bad(json!({"motion_blur": 9}), "INVALID_VALUE", "/motion_blur");
}
