//! Stage 2 exit tests: correctly framed, depth-tested images from the persistent runtime.
//!
//! These need a GPU adapter (a software one such as Mesa lavapipe is enough). Without one
//! each test prints `SKIPPED` and passes, unless `E3_REQUIRE_GPU=1` is set, in which case
//! it fails. CI sets that variable so a missing driver cannot pass silently.

use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn renderer() -> Option<Arc<GpuRenderer>> {
    static R: OnceLock<Option<Arc<GpuRenderer>>> = OnceLock::new();
    R.get_or_init(|| {
        let r = Arc::new(GpuRenderer::new());
        match r.init() {
            Ok(a) => {
                eprintln!("GPU adapter: {} ({}, {})", a.name, a.backend, a.device_type);
                Some(r)
            }
            Err(e) => {
                if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
                    panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
                }
                eprintln!("SKIPPED: no GPU adapter ({})", e.message);
                None
            }
        }
    })
    .clone()
}

fn runtime() -> Option<Runtime> {
    Some(Runtime::new(Config::default()).with_renderer(renderer()?))
}

/// Apply a request and return the response as JSON, asserting it committed.
fn apply(rt: &Runtime, req: Value) -> Value {
    let resp = serde_json::to_value(rt.apply_value(req)).unwrap();
    assert_eq!(resp["ok"], true, "request failed: {resp:#}");
    resp
}

struct Image {
    w: u32,
    h: u32,
    /// One value per channel per pixel (8- or 16-bit samples widened to u16).
    samples: Vec<u16>,
    channels: usize,
}

impl Image {
    fn at(&self, x: u32, y: u32) -> &[u16] {
        let i = (y * self.w + x) as usize * self.channels;
        &self.samples[i..i + self.channels]
    }
}

fn decode(png_bytes: &[u8]) -> Image {
    let mut reader = png::Decoder::new(Cursor::new(png_bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    let channels = info.color_type.samples();
    let samples = match info.bit_depth {
        png::BitDepth::Sixteen => buf
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect(),
        png::BitDepth::Eight => buf.iter().map(|&b| b as u16).collect(),
        d => panic!("unexpected bit depth {d:?}"),
    };
    Image {
        w: info.width,
        h: info.height,
        samples,
        channels,
    }
}

/// Render one view and return `(color, object_id, depth, objects)`.
fn render(rt: &Runtime, scene: &str, camera: &str, size: [u32; 2]) -> (Image, Image, Image, Value) {
    let resp = apply(
        rt,
        json!({"version": 1, "scene": scene, "ops": [], "outputs": [{
            "kind": "render", "camera": camera, "size": size,
            "passes": ["color", "object_id", "depth"]
        }]}),
    );
    let out = &resp["outputs"][0];
    assert_eq!(out["ok"], true, "render failed: {out:#}");
    let arts = out["artifacts"].as_array().unwrap();
    assert_eq!(arts.len(), 3);
    let img = |i: usize| {
        let art = rt.artifact(arts[i]["id"].as_str().unwrap()).unwrap();
        assert_eq!(art.mime, "image/png");
        decode(&art.bytes)
    };
    (img(0), img(1), img(2), arts[0]["objects"].clone())
}

fn object<'a>(objects: &'a Value, node: &str) -> &'a Value {
    objects
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["node"] == node)
        .unwrap_or_else(|| panic!("{node} missing from {objects:#}"))
}

/// A unit box at the origin seen from 5 m down +Z.
fn unit_box_scene(rt: &Runtime, scene: &str) {
    apply(
        rt,
        json!({"version": 1, "scene": scene, "ops": [
            {"op": "mesh.box", "id": "cube", "size": [1, 1, 1]},
            {"op": "node.create", "id": "box", "mesh": "cube"},
            {"op": "camera.look_at", "id": "front", "eye": [0, 0, 5], "target": [0, 0, 0],
             "vertical_fov_deg": 40, "near": 0.1, "far": 100},
            {"op": "camera.look_at", "id": "away", "eye": [0, 0, 5], "target": [0, 0, 10],
             "vertical_fov_deg": 40, "near": 0.1, "far": 100}
        ]}),
    );
}

#[test]
fn framing_matches_projection() {
    let Some(rt) = runtime() else { return };
    unit_box_scene(&rt, "framing");
    let (color, ids, depth, objects) = render(&rt, "framing", "front", [64, 64]);
    assert_eq!((color.w, color.h, color.channels), (64, 64, 3));
    assert_eq!((ids.channels, depth.channels), (1, 1));

    // Front face at z = 0.5 is 4.5 m away: half-size 0.5 / (4.5 * tan 20°) of the half-image.
    let half = 0.5 / (4.5 * 20f64.to_radians().tan()) * 32.0;
    let o = object(&objects, "box");
    assert_eq!(o["object_id"], 1);
    assert_eq!(o["clipped"], false);
    let b: Vec<f64> = o["projected_bounds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    for (got, want) in b
        .iter()
        .zip([32.0 - half, 32.0 - half, 32.0 + half, 32.0 + half])
    {
        assert!(
            (got - want).abs() < 1e-3,
            "bounds {b:?}, expected ±{half} around 32"
        );
    }
    let pixels = o["visible_pixels"].as_u64().unwrap() as f64;
    let area = (2.0 * half).powi(2);
    assert!(
        (pixels - area).abs() < area * 0.1,
        "{pixels} pixels, expected about {area}"
    );

    // Centre is the box, corners are background, in every pass.
    assert_eq!(ids.at(32, 32), [1]);
    assert_eq!(ids.at(0, 0), [0]);
    assert_eq!(depth.at(0, 0), [0]);
    let d = depth.at(32, 32)[0] as i32;
    assert!((d - 4500).abs() <= 2, "centre depth {d} mm, expected 4500");
    assert_ne!(color.at(32, 32), color.at(0, 0));
}

#[test]
fn odd_sizes_keep_aspect_and_rows() {
    let Some(rt) = runtime() else { return };
    unit_box_scene(&rt, "odd");
    // 37 x 23: rows are padded to 256 bytes on the GPU and must be unpadded exactly.
    let (color, ids, depth, objects) = render(&rt, "odd", "front", [37, 23]);
    for img in [&color, &ids, &depth] {
        assert_eq!((img.w, img.h), (37, 23));
    }
    // Vertical FOV is fixed, so the box spans the same fraction of the height and is
    // square in pixels; the centre pixel is the box.
    let o = object(&objects, "box");
    let b: Vec<f64> = o["projected_bounds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
    assert!(
        (bw - bh).abs() < 1e-6,
        "box should be square in pixels: {b:?}"
    );
    assert!(((b[0] + b[2]) / 2.0 - 18.5).abs() < 1e-6);
    assert_eq!(ids.at(18, 11), [1]);
    // Pixel count from the ID pass agrees with the ID image itself.
    let counted = ids.samples.iter().filter(|&&v| v == 1).count() as u64;
    assert_eq!(o["visible_pixels"].as_u64().unwrap(), counted);
}

#[test]
fn nearer_object_occludes_farther_one() {
    let Some(rt) = runtime() else { return };
    apply(
        &rt,
        json!({"version": 1, "scene": "occl", "ops": [
            {"op": "mesh.box", "id": "small", "size": [1, 1, 1]},
            {"op": "mesh.box", "id": "wide", "size": [3, 3, 1]},
            // Created first so it gets object ID 1, though it is drawn in another batch.
            {"op": "node.create", "id": "front", "mesh": "small", "translation": [0, 0, 1.5]},
            {"op": "node.create", "id": "back", "mesh": "wide"},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 6], "target": [0, 0, 0],
             "vertical_fov_deg": 50}
        ]}),
    );
    let (_, ids, depth, objects) = render(&rt, "occl", "cam", [96, 96]);
    assert_eq!(object(&objects, "front")["object_id"], 1);
    assert_eq!(object(&objects, "back")["object_id"], 2);
    assert_eq!(ids.at(48, 48), [1], "the nearer box covers the centre");
    let d = depth.at(48, 48)[0] as i32;
    assert!(
        (d - 4000).abs() <= 2,
        "centre depth {d} mm, expected 4000 (front face of the near box)"
    );
    // Next to the small box the wide box shows through, at its own depth.
    assert_eq!(ids.at(48, 20), [2]);
    let d = depth.at(48, 20)[0] as i32;
    assert!(
        d > 5400 && d < 5600,
        "wide box depth {d} mm, expected about 5500"
    );

    let back_hidden = object(&objects, "back")["visible_pixels"].as_u64().unwrap();
    apply(
        &rt,
        json!({"version": 1, "scene": "occl", "ops": [
        {"op": "node.update", "id": "front", "visible": false}]}),
    );
    let (_, ids2, _, objects2) = render(&rt, "occl", "cam", [96, 96]);
    let back_alone = object(&objects2, "back")["visible_pixels"]
        .as_u64()
        .unwrap();
    assert!(
        back_hidden > 0 && back_hidden < back_alone,
        "{back_hidden} vs {back_alone}"
    );
    assert_eq!(
        ids2.at(48, 48),
        [1],
        "hidden node not drawn; IDs are reassigned densely"
    );
    assert!(objects2
        .as_array()
        .unwrap()
        .iter()
        .all(|o| o["node"] != "front"));
}

#[test]
fn object_behind_camera_is_not_drawn() {
    let Some(rt) = runtime() else { return };
    unit_box_scene(&rt, "behind");
    let (_, ids, depth, objects) = render(&rt, "behind", "away", [32, 32]);
    assert!(ids.samples.iter().all(|&v| v == 0));
    assert!(depth.samples.iter().all(|&v| v == 0));
    let o = object(&objects, "box");
    assert_eq!(o["visible_pixels"], 0);
    assert_eq!(o["clipped"], true);
}

#[test]
fn animated_frames_and_repeat_renders_are_deterministic() {
    let Some(rt) = runtime() else { return };
    let fixture = include_str!("../../../docs/design/turntable.json");
    let resp = apply(&rt, serde_json::from_str(fixture).unwrap());
    let render = resp["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "render")
        .unwrap();
    assert_eq!(render["ok"], true, "{render:#}");
    let arts = render["artifacts"].as_array().unwrap();
    // Fixture asks for 4 frames x [color, object_id], in camera x frame x pass order.
    assert_eq!(arts.len(), 8);
    let frames: Vec<i64> = arts
        .iter()
        .step_by(2)
        .map(|a| a["frame"].as_i64().unwrap())
        .collect();
    assert_eq!(frames, [0, 15, 30, 45]);
    // The case turns, so its silhouette changes between frames 0 and 15.
    let px = |i: usize| {
        object(&arts[i]["objects"], "case")["visible_pixels"]
            .as_u64()
            .unwrap()
    };
    assert_ne!(px(0), px(2));
    // Same scene, same view: byte-identical PNGs.
    let again = apply(
        &rt,
        json!({"version": 1, "scene": resp["scene"], "ops": [], "outputs": [
        {"kind": "render", "camera": "hero", "frames": [0], "size": [512, 512]}]}),
    );
    assert_eq!(again["outputs"][0]["ok"], true, "{again:#}");
    assert_eq!(
        again["outputs"][0]["artifacts"][0]["id"], arts[0]["id"],
        "content-addressed IDs match"
    );
}
