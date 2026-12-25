//! What surfaces are like without light: base_color, normal and surface.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

const PASSES: [&str; 4] = ["object_id", "base_color", "normal", "surface"];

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

/// The pixels of each pass, as bytes, 64 x 64.
fn layers(rt: &Runtime, ops: Value, out: Value) -> Vec<Vec<u8>> {
    let mut o = json!({"kind":"render","camera":"cam","size":[64,64],"passes":PASSES});
    o.as_object_mut()
        .unwrap()
        .extend(out.as_object().unwrap().clone());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":[o]}));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["outputs"][0]["ok"], true, "{v}");
    let all = v["outputs"][0]["artifacts"].as_array().unwrap();
    let decode = |a: &Value| {
        let png = rt
            .artifact(a["id"].as_str().unwrap())
            .unwrap()
            .bytes
            .to_vec();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut data = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut data).unwrap();
        data
    };
    all.iter().map(decode).collect()
}

fn at(layer: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * 64 + x) * 3;
    [layer[i], layer[i + 1], layer[i + 2]]
}

#[track_caller]
fn near(a: [u8; 3], b: [u8; 3]) {
    let far = a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 1);
    assert!(!far, "{a:?} is not {b:?}");
}

/// A red box, a bent grey post beside it and a floor, seen from the front.
fn ops() -> Value {
    json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"mesh.box","id":"p","size":[0.4,2,0.4]},
        {"op":"material.create","id":"red","base_color":[1,0.2,0,1],"roughness":0.25,"metallic":1},
        {"op":"node.create","id":"box","mesh":"b","material":"red","translation":[-0.6,0.5,0]},
        {"op":"node.create","id":"foot","translation":[0.9,0,0]},
        {"op":"node.create","id":"post","mesh":"p","translation":[0.9,1,0]},
        {"op":"skin.create","id":"skin","node":"post","joints":["foot"]},
        {"op":"node.update","id":"foot","rotation_euler_deg":[0,45,0]},
        {"op":"camera.look_at","id":"cam","eye":[0,1,5],"target":[0,1,0],"vertical_fov_deg":40}])
}

#[test]
fn they_tell_colour_direction_and_finish() {
    let Some(rt) = runtime() else { return };
    // Light, exposure and tone change none of it.
    let plain = layers(&rt, ops(), json!({"ground":true}));
    let other =
        json!({"ground":true,"preset":"sky","tonemap":"agx","exposure_ev100":3,"drawn":"ink"});
    let mut again = ops();
    again.as_array_mut().unwrap().clear();
    for (a, b) in plain.iter().zip(layers(&rt, again, other)).skip(1) {
        let off = a
            .iter()
            .zip(&b)
            .filter(|(a, b)| a.abs_diff(**b) > 1)
            .count();
        // Twice as fine in between: a few pixels at edges choose another side.
        assert!(off < a.len() / 50, "{off} of {}", a.len());
    }
    let [ids, base, normal, surface] = <[_; 4]>::try_from(plain).unwrap();
    // In front of the box, which faces +z.
    assert_eq!(ids[(44 * 64 + 22) * 2 + 1], 1);
    near(at(&base, 22, 44), [255, 124, 0]);
    near(at(&normal, 22, 44), [128, 128, 255]);
    near(at(&surface, 22, 44), [255, 64, 255]);
    // The post was turned by its joint: one side faces +x and +z.
    near(at(&normal, 50, 30), [218, 128, 218]);
    // The floor faces up; above there is nothing.
    near(at(&normal, 4, 62), [128, 255, 128]);
    for l in [&base, &normal, &surface] {
        assert_eq!(at(l, 32, 2), [0; 3]);
    }
}

#[test]
fn a_finer_picture_never_mixes_objects() {
    let Some(rt) = runtime() else { return };
    let all = layers(
        &rt,
        ops(),
        json!({"quality":"high","transparent":true,"ground":true}),
    );
    for i in 0..64 * 64 {
        let id = all[0][i * 2 + 1];
        let (base, normal) = (at(&all[1], i % 64, i / 64), at(&all[2], i % 64, i / 64));
        // The floor holds only shadows here, and is no thing.
        match id {
            1 => near(base, [255, 124, 0]),
            2 => assert!(base[0] == base[1] && base[0] > 200, "{base:?}"),
            _ => assert_eq!((base, normal), ([0; 3], [0; 3])),
        }
        if id > 0 {
            let n = normal.map(|v| f32::from(v) / 127.5 - 1.0);
            let len = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((len - 1.0).abs() < 0.02, "{normal:?}");
        }
    }
}
