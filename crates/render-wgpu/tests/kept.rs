//! What a session keeps from one picture to the next must not show in the pictures.

use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn session() -> Option<Runtime> {
    let renderer = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = renderer.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(Runtime::new(Config::default()).with_renderer(renderer))
}

fn ask(rt: &Runtime, ops: &[Value], quality: Option<&str>) -> Vec<u8> {
    let outputs = quality.map_or(json!([]), |q| {
        json!([{"kind":"render","camera":"cam","size":[96,64],"quality":q,"samples":(q == "final").then_some(4),"inline":true}])
    });
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    assert!(r.ok, "{:?}", r.error);
    let Some(o) = r.outputs.first() else {
        return Vec::new();
    };
    assert!(o.ok, "{:?}", o.error);
    rt.artifact(&o.artifacts[0].id)
        .expect("stored")
        .bytes
        .to_vec()
}

#[test]
fn a_changed_scene_looks_as_if_it_were_new() {
    let Some(warm) = session() else { return };
    let mut ops = vec![
        json!({"op":"mesh.plane","id":"g","size":[12,12]}),
        json!({"op":"node.create","id":"ground","mesh":"g"}),
        // Many copies of a fine mesh share one tree; the boxes stand alone.
        json!({"op":"mesh.sphere","id":"s","radius":0.4,"segments":128,"rings":64}),
        json!({"op":"mesh.box","id":"b","size":[0.5,0.9,0.5]}),
        json!({"op":"material.create","id":"red","base_color":[0.7,0.1,0.05,1],"roughness":0.2}),
        json!({"op":"light.sun","id":"sun","azimuth_deg":40,"elevation_deg":35}),
        json!({"op":"camera.look_at","id":"cam","eye":[1,2.5,6],"target":[0,0.4,0]}),
    ];
    for i in 0..8 {
        let mesh = if i % 4 == 3 { "b" } else { "s" };
        let at = [f64::from(i % 4) - 1.5, 0.45, f64::from(i / 4) - 0.5];
        ops.push(json!({"op":"node.create","id":format!("n{i}"),"mesh":mesh,"material":"red","translation":at}));
    }
    let changes = [
        // Moved a little, moved far, another mesh, one less, one more.
        json!({"op":"node.update","id":"n1","translation":[-0.4,0.6,-0.5]}),
        json!({"op":"node.update","id":"n3","translation":[-3,0.45,-4]}),
        json!({"op":"node.update","id":"n7","mesh":"s"}),
        json!({"op":"node.delete","id":"n5"}),
        json!({"op":"node.create","id":"n9","mesh":"s","translation":[0.2,1.4,0]}),
    ];
    ask(&warm, &ops, Some("high"));
    for c in changes {
        ask(&warm, std::slice::from_ref(&c), None);
        ops.push(c);
        for q in ["high", "final"] {
            let Some(fresh) = session() else { return };
            let (kept, new) = (ask(&warm, &[], Some(q)), ask(&fresh, &ops, Some(q)));
            assert!(kept == new, "{q} after {}", ops[ops.len() - 1]);
        }
    }
}
