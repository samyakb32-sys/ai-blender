//! Meshes that change shape are drawn in the shape of each frame.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn images(rt: &Runtime, frames: Value, extra: Value) -> Vec<Vec<u8>> {
    let mut out = json!({"kind":"render","camera":"cam","size":[96,96],"frames":frames});
    out.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[out]}));
    let r = serde_json::to_value(r).unwrap();
    assert_eq!(r["outputs"][0]["ok"], true, "{r}");
    let made = r["outputs"][0]["artifacts"].as_array().unwrap().iter();
    made.map(|a| {
        rt.artifact(a["id"].as_str().unwrap())
            .unwrap()
            .bytes
            .to_vec()
    })
    .collect()
}

#[test]
fn each_frame_shows_the_cloth_as_it_is_then() {
    let r = Arc::new(GpuRenderer::with_slots(2));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return;
    }
    let rt = Runtime::new(Config::default()).with_renderer(r);
    let made = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"mesh.plane","id":"sheet","size":[1,1],"divisions":10},
        {"op":"node.create","id":"cloth","mesh":"sheet","translation":[0,1.2,0]},
        {"op":"mesh.sphere","id":"ball_m","radius":0.3},
        {"op":"node.create","id":"ball","mesh":"ball_m","translation":[0,0.3,0]},
        {"op":"mesh.drape","id":"falling","node":"cloth","to":30},
        {"op":"light.directional","id":"sun","direction":[-1,-2,-1],"lux":50000},
        {"op":"camera.look_at","id":"cam","eye":[2,1.5,2.5],"target":[0,0.6,0]}],"outputs":[]}));
    assert!(made.ok, "{made:?}");
    for extra in [json!({}), json!({"bounce":true})] {
        let all = images(&rt, json!([0, 15, 30]), extra.clone());
        assert!(all[0] != all[1] && all[1] != all[2]);
        assert_eq!(images(&rt, json!([15]), extra.clone())[0], all[1]);
        assert_eq!(images(&rt, json!([30, 0]), extra), [&*all[2], &*all[0]]);
    }
}

/// Shape keys, alone and under a skin: every frame shows its own weights, whichever frames
/// are drawn with it.
#[test]
fn each_frame_shows_the_shapes_that_are_on_then() {
    let r = Arc::new(GpuRenderer::with_slots(2));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return;
    }
    let rt = Runtime::new(Config::default()).with_renderer(r);
    let made = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"mesh.sphere","id":"ball","radius":0.4},
        {"op":"mesh.shapes","id":"face","source":"ball","shapes":{
            "tall":[{"at":[0,0,0],"radius":9,"scale":[1,1.8,1]}]}},
        {"op":"node.create","id":"free","mesh":"face","translation":[-0.6,0,0]},
        {"op":"node.create","id":"bound","mesh":"face","translation":[0.6,0,0]},
        {"op":"node.create","id":"joint","translation":[0.6,0,0]},
        {"op":"skin.create","id":"sk","node":"bound","joints":["joint"]},
        {"op":"light.directional","id":"sun","direction":[-1,-2,-1],"lux":50000},
        {"op":"camera.look_at","id":"cam","eye":[0,0,4],"target":[0,0,0]}],"outputs":[]}));
    assert!(made.ok, "{made:?}");
    let still = images(&rt, json!([0]), json!({}));
    for node in ["free", "bound"] {
        let set = rt.apply_value(json!({"version":1,"scene":"s","outputs":[],"ops":[
            {"op":"shape.set","node":node,"keys":{"tall":[[0,0],[10,1]]}}]}));
        assert!(set.ok, "{set:?}");
        for extra in [json!({}), json!({"bounce":true})] {
            let all = images(&rt, json!([0, 5, 10]), extra.clone());
            assert!(all[0] != all[1] && all[1] != all[2], "{node}");
            assert_eq!(images(&rt, json!([5]), extra.clone())[0], all[1], "{node}");
            assert_eq!(images(&rt, json!([10, 0]), extra), [&*all[2], &*all[0]]);
        }
        assert_eq!(images(&rt, json!([0]), json!({})), still, "{node}");
        let off = rt.apply_value(json!({"version":1,"scene":"s","outputs":[],"ops":[
            {"op":"shape.set","node":node,"keys":{"tall":[]}}]}));
        assert!(off.ok, "{off:?}");
    }
}
