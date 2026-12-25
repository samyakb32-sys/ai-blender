//! A baked thing looks like the one it stands for.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

fn pictures(rt: &Runtime, bake: bool) -> Vec<Vec<u8>> {
    let mut ops = json!([
        {"op":"node.create","id":"g","rotation_euler_deg":[0,30,0]},
        {"op":"mesh.box","id":"bx","size":[1,1,1]},
        {"op":"mesh.sphere","id":"sp","radius":0.35},
        {"op":"mesh.box","id":"in","size":[0.5,0.5,0.5]},
        {"op":"texture.create","id":"br","pattern":{"kind":"bricks"}},
        {"op":"texture.create","id":"brn","pattern":{"kind":"bricks","map":"normal"}},
        {"op":"material.create","id":"mb","base_color_texture":"br","normal_texture":"brn"},
        {"op":"material.create","id":"glow","base_color":[0,0,0,1],"emissive":[0,3,1]},
        {"op":"material.create","id":"gold","base_color":[1,0.7,0.2,1],"metallic":1,"roughness":0.2},
        {"op":"node.create","id":"b","parent":"g","mesh":"bx","material":"mb","translation":[0,0.5,0]},
        {"op":"node.create","id":"hidden","parent":"g","mesh":"in","translation":[0,0.5,0]},
        {"op":"node.create","id":"s1","parent":"g","mesh":"sp","material":"gold","translation":[0,1.3,0]},
        {"op":"node.create","id":"s2","parent":"g","mesh":"sp","material":"glow","translation":[0.8,0.4,0]},
        {"op":"light.sun","id":"sun"},
        {"op":"camera.look_at","id":"cam","eye":[0.5,1.6,4],"target":[0.2,0.8,0],"vertical_fov_deg":35}
    ]);
    if bake {
        let of = json!({"op":"node.bake","id":"light","node":"g","triangles":900,"size":512,"occlusion":false});
        ops.as_array_mut().unwrap().push(of);
    }
    let out = json!([{"kind":"render","camera":"cam","size":[256,256],"preset":"studio",
        "passes":["color","base_color","normal","surface"]}]);
    let scene = if bake { "light" } else { "full" };
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":out}));
    let v: Value = serde_json::to_value(&r).unwrap();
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

#[test]
fn a_baked_thing_looks_the_same() {
    let r = Arc::new(GpuRenderer::with_slots(2));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return;
    }
    let rt = Runtime::new(Config::default()).with_renderer(r);
    let (full, light) = (pictures(&rt, false), pictures(&rt, true));
    assert_eq!(full.len(), 4);
    for (k, (a, b)) in full.iter().zip(&light).enumerate() {
        let off: u64 = a
            .iter()
            .zip(b)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        let off = off as f64 / a.len() as f64;
        eprintln!("picture {k}: {off:.2} of 255 off");
        assert!(off < 2.5, "picture {k} is {off:.2} of 255 off");
    }
}
