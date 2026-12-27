//! Paint changes only what it should.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

const PASSES: [&str; 4] = ["color", "base_color", "normal", "surface"];

fn pictures(rt: &Runtime, scene: &str, layers: Option<Value>) -> Vec<Vec<u8>> {
    let mut ops = json!([
        {"op":"node.create","id":"g","rotation_euler_deg":[0,30,0]},
        {"op":"mesh.box","id":"bx","size":[1,1,1]},
        {"op":"mesh.sphere","id":"sp","radius":0.35},
        {"op":"texture.create","id":"br","pattern":{"kind":"bricks"}},
        {"op":"texture.create","id":"brn","pattern":{"kind":"bricks","map":"normal"}},
        {"op":"material.create","id":"mb","base_color_texture":"br","normal_texture":"brn"},
        {"op":"material.create","id":"glow","base_color":[0,0,0,1],"emissive":[0,3,1]},
        {"op":"material.create","id":"gold","base_color":[1,0.7,0.2,1],"metallic":1,"roughness":0.2},
        {"op":"node.create","id":"b","parent":"g","mesh":"bx","material":"mb","translation":[0,0.5,0],"scale":[-1,1,1]},
        {"op":"node.create","id":"s1","parent":"g","mesh":"sp","material":"gold","translation":[0,1.3,0]},
        {"op":"node.create","id":"s2","parent":"g","mesh":"sp","material":"glow","translation":[0.8,0.4,0]},
        {"op":"light.sun","id":"sun"},
        {"op":"camera.look_at","id":"cam","eye":[0.5,1.6,4],"target":[0.2,0.8,0],"vertical_fov_deg":35}
    ]);
    if let Some(l) = layers {
        let op = json!({"op":"node.paint","node":"g","size":1024,"layers":l});
        ops.as_array_mut().unwrap().push(op);
    }
    let out = json!([{"kind":"render","camera":"cam","size":[256,256],"preset":"studio","passes":PASSES}]);
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":out}));
    let v: Value = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["outputs"][0]["ok"], true, "{v}");
    let all = v["outputs"][0]["artifacts"].as_array().unwrap();
    let decode = |a: &Value| {
        let png = rt.artifact(a["id"].as_str().unwrap()).unwrap();
        let png = png.bytes.to_vec();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut data = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut data).unwrap();
        data
    };
    all.iter().map(decode).collect()
}

/// Mean difference in steps of 255.
fn off(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / a.len() as f64
}

#[test]
fn thin_paint_changes_nothing_and_a_colour_only_the_colour() {
    let r = Arc::new(GpuRenderer::with_slots(2));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return;
    }
    let rt = Runtime::new(Config::default()).with_renderer(r);
    let bare = pictures(&rt, "bare", None);
    let clear = pictures(
        &rt,
        "clear",
        Some(json!([{"color":"#ff0000","opacity":0.01}])),
    );
    for (k, name) in PASSES.iter().enumerate() {
        let d = off(&bare[k], &clear[k]);
        println!("{name}: {d:.2}");
        assert!(d < 1.5, "{name} differs by {d:.2}");
    }
    let red = pictures(
        &rt,
        "red",
        Some(json!([{"color":"#ff0000","roughness":0.5}])),
    );
    let d = PASSES
        .iter()
        .enumerate()
        .map(|(k, _)| off(&bare[k], &red[k]));
    let d: Vec<f64> = d.collect();
    println!("{d:?}");
    assert!(d[0] > 5.0 && d[1] > 10.0, "{d:?}");
    assert!(d[2] < 1.5, "the bumps are gone: {d:?}");
}
