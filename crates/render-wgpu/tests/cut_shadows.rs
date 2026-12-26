//! Shadows have the holes that a picture cuts into what casts them.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

/// A window in the right half of a sheet.
const HALF: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'><rect width='50' height='100' fill='#fff'/><rect x='50' width='50' height='100' fill='#fff' fill-opacity='0.4'/></svg>";

/// Brightness of the floor under the left and the right half of the sheet.
fn under(rt: &Runtime, scene: &str, ops: Value) -> [u8; 2] {
    // From below the sheet, so that only its shadow is in view.
    let out =
        json!([{"kind":"render","camera":"cam","size":[64,32],"preset":"none","exposure_ev100":8}]);
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":out}));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["outputs"][0]["ok"], true, "{v}");
    assert!(v["outputs"][0]["warnings"].is_null(), "{v}");
    let id = v["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    let png = rt.artifact(id).unwrap().bytes.to_vec();
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut data = vec![0; r.output_buffer_size().unwrap()];
    r.next_frame(&mut data).unwrap();
    [16, 48].map(|x| data[(16 * 64 + x) * 3])
}

fn sheet(light: Value) -> Value {
    json!([
        {"op":"texture.create","id":"t","svg":HALF,"pixels":64},
        {"op":"material.create","id":"cut","base_color_texture":"t","alpha_cutoff":0.5},
        {"op":"mesh.plane","id":"p","size":[2,2]},
        {"op":"mesh.plane","id":"f","size":[9,9]},
        {"op":"node.create","id":"floor","mesh":"f"},
        {"op":"node.create","id":"sheet","mesh":"p","material":"cut","translation":[0,2,0]},
        light,
        {"op":"camera.look_at","id":"cam","eye":[0,1.5,0],"target":[0,0,0.001],"up":[0,0,-1],"vertical_fov_deg":40}
    ])
}

#[test]
fn light_falls_through_the_holes() {
    let r = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return;
    }
    let rt = Runtime::new(Config::default()).with_renderer(r);
    let sun = json!({"op":"light.directional","id":"sun","direction":[0,-1,0.001],"lux":1500,"shadows":true});
    let lamp =
        json!({"op":"light.point","id":"lamp","position":[0,5,0],"lumens":150000,"shadows":true});
    for (name, light) in [("sun", sun), ("lamp", lamp)] {
        let [dark, bright] = under(&rt, name, sheet(light));
        assert!(dark < 8 && bright > 60, "{name}: {dark} {bright}");
        // The shadow kept from last time is no longer right.
        let less = json!([{"op":"material.update","id":"cut","alpha_cutoff":0.3}]);
        let both = under(&rt, name, less);
        assert!(both[0] < 8 && both[1] < 8, "{name}: {both:?}");
        // The same on a joint.
        let bent = json!([
            {"op":"material.update","id":"cut","alpha_cutoff":0.5},
            {"op":"node.create","id":"joint"},
            {"op":"skin.create","id":"skin","node":"sheet","joints":["joint"]}
        ]);
        let [dark, bright] = under(&rt, name, bent);
        assert!(
            dark < 8 && bright > 60,
            "{name}, on a joint: {dark} {bright}"
        );
    }
}

/// A sheet that casts shadows does not lie in its own, whichever of its sides the light meets.
#[test]
fn both_sides_of_a_sheet_are_lit_alike() {
    let r = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return;
    }
    let rt = Runtime::new(Config::default()).with_renderer(r);
    let sun = json!({"op":"light.directional","id":"sun","direction":[0,-1,0.2],"lux":300,"shadows":true});
    let lamp =
        json!({"op":"light.point","id":"lamp","position":[0,5,0],"lumens":60000,"shadows":true});
    for (name, light) in [("sun", sun), ("lamp", lamp)] {
        let ops = json!([
            {"op":"material.create","id":"cloth","base_color":[0.5,0.5,0.5,1],"double_sided":true},
            {"op":"mesh.plane","id":"p","size":[1,1]},
            {"op":"node.create","id":"up","mesh":"p","material":"cloth","translation":[-0.6,0.5,0]},
            {"op":"node.create","id":"down","mesh":"p","material":"cloth","translation":[0.6,0.5,0],
             "rotation_euler_deg":[180,0,0]},
            light,
            {"op":"camera.look_at","id":"cam","eye":[0,2.5,0],"target":[0,0.5,0.001],"up":[0,0,-1],
             "vertical_fov_deg":32}
        ]);
        let [front, back] = under(&rt, name, ops);
        assert!(
            front > 60 && front.abs_diff(back) < 4,
            "{name}: {front} {back}"
        );
    }
}
