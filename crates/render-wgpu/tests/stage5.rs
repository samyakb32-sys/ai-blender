//! Stage 5 exit tests: "Run the complete turntable example. Verify joint positions and
//! shadow deformation at sampled frames." Plus a rigid parent-child rig and a skinned,
//! animated GLB round trip through the runtime.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::io::Cursor;
use std::sync::Arc;

use base64::Engine as _;
use engine3d_protocol::Op;
use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use engine3d_scene::{apply_op, Changes, Scene};
use glam::{DVec3, DVec4};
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

fn apply(rt: &Runtime, req: Value) -> Value {
    let resp = serde_json::to_value(rt.apply_value(req)).unwrap();
    assert_eq!(resp["ok"], true, "request failed: {resp:#}");
    for o in resp["outputs"].as_array().into_iter().flatten() {
        assert_eq!(o["ok"], true, "output failed: {o:#}");
    }
    resp
}

/// Decode to (width, channels, samples widened to u16).
fn decode(bytes: &[u8]) -> (u32, usize, Vec<u16>) {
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
    (info.width, info.color_type.samples(), samples)
}

fn luma(rgb: &[u16]) -> f64 {
    0.2126 * rgb[0] as f64 + 0.7152 * rgb[1] as f64 + 0.0722 * rgb[2] as f64
}

fn quat_close(a: &Value, b: [f64; 4]) -> bool {
    let a: Vec<f64> = a
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    dot.abs() > 1.0 - 1e-6
}

fn inspect_node(rt: &Runtime, scene: &str, node: &str, frame: i64) -> Value {
    let r = apply(
        rt,
        json!({"version": 1, "scene": scene, "ops": [],
               "outputs": [{"kind": "inspect", "nodes": [node], "frame": frame}]}),
    );
    r["outputs"][0]["inspect"]["nodes"][0].clone()
}

/// The same ops applied to a CPU-side scene, for camera projection in the test.
fn cpu_scene(ops: &Value) -> Scene {
    let mut s = Scene::default();
    let mut ch = Changes::default();
    for (i, o) in ops.as_array().unwrap().iter().enumerate() {
        let op: Op = serde_json::from_value(o.clone()).unwrap();
        apply_op(&mut s, &op, i, &mut ch).unwrap();
    }
    s
}

/// World point to pixel for a square image of `size`, as the renderer projects it.
fn pixel(scene: &Scene, camera: &str, size: u32, p: DVec3) -> (usize, usize) {
    let cam = &scene.cameras[camera];
    let clip = cam.projection(1.0) * cam.view() * DVec4::new(p.x, p.y, p.z, 1.0);
    let ndc = clip.truncate() / clip.w;
    let x = (ndc.x + 1.0) * 0.5 * size as f64;
    let y = (1.0 - ndc.y) * 0.5 * size as f64;
    (x as usize, y as usize)
}

#[test]
fn complete_turntable_example_runs_and_rotates() {
    let Some(rt) = runtime() else { return };
    let req: Value = serde_json::from_str(include_str!("../../../docs/design/turntable.json"))
        .expect("turntable.json parses");
    let resp = apply(&rt, req.clone());
    let outs = resp["outputs"].as_array().unwrap();
    assert_eq!(outs.len(), 3);
    assert_eq!(outs[0]["kind"], "inspect");
    let arts = outs[1]["artifacts"].as_array().unwrap();
    assert_eq!(arts.len(), 8, "4 frames x (color, object_id)");
    let frames: Vec<i64> = arts
        .iter()
        .step_by(2)
        .map(|a| a["frame"].as_i64().unwrap())
        .collect();
    assert_eq!(frames, [0, 15, 30, 45]);
    // The case is seen from a different side each frame: its projected bounds change.
    let bounds: Vec<Value> = arts
        .iter()
        .step_by(2)
        .map(|a| {
            a["objects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["node"] == "case")
                .unwrap()["projected_bounds"]
                .clone()
        })
        .collect();
    assert_ne!(bounds[0], bounds[1]);
    assert_ne!(bounds[1], bounds[2]);

    // Sampled rotations: slerp through the keys, quarter turn every 30 frames.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let (s8, c8) = (22.5f64.to_radians().sin(), 22.5f64.to_radians().cos());
    for (frame, q) in [
        (0, [0.0, 0.0, 0.0, 1.0]),
        (15, [0.0, s8, 0.0, c8]),
        (30, [0.0, h, 0.0, h]),
        (60, [0.0, 1.0, 0.0, 0.0]),
        (120, [0.0, 0.0, 0.0, 1.0]),
    ] {
        let n = inspect_node(&rt, "product", "case", frame);
        assert!(
            quat_close(&n["world_rotation"], q),
            "frame {frame}: {}",
            n["world_rotation"]
        );
        assert_eq!(n["world_translation"], json!([0.0, 0.5, 0.0]));
    }

    // The exported animated GLB imports back with the same rotation at frame 45.
    let glb = &outs[2]["artifacts"][0];
    assert_eq!(glb["mime"], "model/gltf-binary");
    let bytes = rt.artifact(glb["id"].as_str().unwrap()).unwrap().bytes;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes[..]);
    apply(
        &rt,
        json!({"version": 1, "scene": "back", "ops": [
            {"op": "scene.import", "format": "glb", "data_base64": b64}]}),
    );
    let a = inspect_node(&rt, "product", "case", 45);
    let b = inspect_node(&rt, "back", "case", 45);
    let q: Vec<f64> = a["world_rotation"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(quat_close(&b["world_rotation"], [q[0], q[1], q[2], q[3]]));
}

#[test]
fn rigid_parent_child_rig_follows_its_parent() {
    let Some(rt) = runtime() else { return };
    let ops = json!([
        {"op": "mesh.box", "id": "cube", "size": [0.4, 0.4, 0.4]},
        {"op": "node.create", "id": "hip", "translation": [0, 1, 0]},
        {"op": "node.create", "id": "leg", "parent": "hip", "mesh": "cube",
         "translation": [1, 0, 0]},
        {"op": "track.set", "node": "hip", "path": "rotation_euler_deg",
         "keys": [[0, [0, 0, 0]], [30, [0, 90, 0]]]},
        {"op": "camera.look_at", "id": "top", "eye": [0, 6, 0.01], "target": [0, 1, 0],
         "vertical_fov_deg": 40}
    ]);
    apply(&rt, json!({"version": 1, "scene": "rig", "ops": ops}));
    let s = cpu_scene(&ops);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    for (frame, at) in [
        (0, DVec3::new(1.0, 1.0, 0.0)),
        (15, DVec3::new(h, 1.0, -h)),
        (30, DVec3::new(0.0, 1.0, -1.0)),
    ] {
        let n = inspect_node(&rt, "rig", "leg", frame);
        let t: Vec<f64> = n["world_translation"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert!(
            (DVec3::new(t[0], t[1], t[2]) - at).length() < 1e-9,
            "frame {frame}: {t:?}"
        );
        // The object-ID pass shows the leg where the CPU says it is.
        let r = apply(
            &rt,
            json!({"version": 1, "scene": "rig", "ops": [], "outputs": [{"kind": "render",
                   "camera": "top", "frames": [frame], "size": [128, 128],
                   "passes": ["object_id"]}]}),
        );
        let art = &r["outputs"][0]["artifacts"][0];
        let (w, c, ids) = decode(&rt.artifact(art["id"].as_str().unwrap()).unwrap().bytes);
        let (x, y) = pixel(&s, "top", 128, at + DVec3::Y * 0.2);
        assert_eq!(
            ids[(y * w as usize + x) * c],
            1,
            "frame {frame}: leg at ({x},{y})"
        );
    }
}

/// Two-joint arm on a floor. The light shines down and towards -Z, so at rest the
/// forearm's shadow runs along x = 0 from z = -1 to z = -2; bent 90 degrees about Z, the
/// forearm points along -X and its shadow runs along z = -1 from x = 0 to x = -1.
fn arm_ops() -> Value {
    json!([
        {"op": "mesh.cylinder", "id": "tube", "radius": 0.12, "height": 2, "segments": 24,
         "rings": 24},
        {"op": "mesh.box", "id": "slab", "size": [8, 0.1, 8]},
        {"op": "node.create", "id": "floor", "mesh": "slab", "translation": [0, -0.05, 0]},
        {"op": "node.create", "id": "shoulder"},
        {"op": "node.create", "id": "elbow", "parent": "shoulder", "translation": [0, 1, 0]},
        {"op": "node.create", "id": "arm", "mesh": "tube", "translation": [0, 1, 0]},
        {"op": "skin.create", "id": "arm_skin", "node": "arm", "joints": ["shoulder", "elbow"]},
        {"op": "track.set", "node": "elbow", "path": "rotation_euler_deg",
         "keys": [[0, [0, 0, 0]], [30, [0, 0, 90]]]},
        {"op": "light.directional", "id": "sun", "direction": [0, -1, -1], "lux": 20000,
         "shadows": true},
        {"op": "camera.look_at", "id": "cam", "eye": [2.5, 5, 3], "target": [-0.5, 0, -1],
         "vertical_fov_deg": 40}
    ])
}

#[test]
fn skinned_joints_and_shadow_deform_at_sampled_frames() {
    let Some(rt) = runtime() else { return };
    let ops = arm_ops();
    apply(&rt, json!({"version": 1, "scene": "arm", "ops": ops}));
    let s = cpu_scene(&ops);

    // Joint positions and the deformed bounds at rest, halfway and full bend.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    for (frame, angle, min_x) in [
        (0, 0.0f64, -0.12),
        (15, 45.0, -(h + 0.12 * h)),
        (30, 90.0, -1.0),
    ] {
        let e = inspect_node(&rt, "arm", "elbow", frame);
        assert_eq!(e["world_translation"], json!([0.0, 1.0, 0.0]));
        let half = (angle / 2.0).to_radians();
        assert!(
            quat_close(&e["world_rotation"], [0.0, 0.0, half.sin(), half.cos()]),
            "frame {frame}: {}",
            e["world_rotation"]
        );
        let a = inspect_node(&rt, "arm", "arm", frame);
        let got = a["world_bounds"]["min"][0].as_f64().unwrap();
        assert!(
            (got - min_x).abs() < 0.02,
            "frame {frame}: min x {got}, expected {min_x}"
        );
    }

    let size = 384u32;
    let r = apply(
        &rt,
        json!({"version": 1, "scene": "arm", "ops": [], "outputs": [{"kind": "render",
               "camera": "cam", "frames": [0, 15, 30], "size": [size, size],
               "passes": ["color", "object_id"], "exposure_ev100": 13}]}),
    );
    let arts = r["outputs"][0]["artifacts"].as_array().unwrap();
    let image = |k: usize| decode(&rt.artifact(arts[k].as_str_id()).unwrap().bytes);
    let (floor_id, arm_id) = (1u16, 2u16);

    // Floor points under the shadow at exactly one of the sampled frames.
    let rest_only = DVec3::new(0.0, 0.0, -1.6);
    let half_only = DVec3::new(-0.495, 0.0, -1.495);
    let bent_only = DVec3::new(-0.6, 0.0, -1.0);
    let always = DVec3::new(0.0, 0.0, -0.5); // under the upper arm, which never moves
    let lit = DVec3::new(1.5, 0.0, -1.0);
    // Forearm tip, in the object-ID pass.
    let tips = [
        DVec3::new(0.0, 1.9, 0.0),
        DVec3::new(-0.9 * h, 1.0 + 0.9 * h, 0.0),
        DVec3::new(-0.9, 1.0, 0.0),
    ];
    for (k, frame) in [0usize, 15, 30].into_iter().enumerate() {
        let (w, c, color) = image(2 * k);
        let (_, ci, ids) = image(2 * k + 1);
        let at = |p: DVec3| {
            let (x, y) = pixel(&s, "cam", size, p);
            y * w as usize + x
        };
        let floor_luma = |p: DVec3| {
            let i = at(p);
            assert_eq!(ids[i * ci], floor_id, "frame {frame}: {p} is not floor");
            luma(&color[i * c..i * c + 3])
        };
        let reference = floor_luma(lit);
        let shadowed = |p: DVec3| floor_luma(p) < reference * 0.85;
        assert!(shadowed(always), "frame {frame}: upper-arm shadow missing");
        assert_eq!(shadowed(rest_only), k == 0, "frame {frame}: rest shadow");
        assert_eq!(shadowed(half_only), k == 1, "frame {frame}: halfway shadow");
        assert_eq!(shadowed(bent_only), k == 2, "frame {frame}: bent shadow");
        for (j, tip) in tips.iter().enumerate() {
            assert_eq!(
                ids[at(*tip) * ci] == arm_id,
                j == k,
                "frame {frame}: tip of pose {j} at {tip}"
            );
        }
    }
}

trait ArtifactId {
    fn as_str_id(&self) -> &str;
}

impl ArtifactId for Value {
    fn as_str_id(&self) -> &str {
        self["id"].as_str().unwrap()
    }
}
