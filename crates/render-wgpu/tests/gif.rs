//! Moving pictures from rendered frames.

use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::json;

#[test]
fn a_gif_holds_every_frame_and_plays_at_the_scenes_speed() {
    let renderer = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = renderer.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return;
    }
    let rt = Runtime::new(Config::default()).with_renderer(renderer);
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"node.create","id":"n","mesh":"b"},
        {"op":"track.set","node":"n","path":"translation","keys":[[0,[-1,0,0]],[30,[1,0,0]]]},
        {"op":"camera.look_at","id":"cam","eye":[0,0,6],"target":[0,0,0]}],
        "outputs":[{"kind":"render","camera":"cam","size":[48,32],"gif":{"from":0,"to":27},"inline":true}]}));
    assert!(r.ok, "{:?}", r.error);
    let art = &r.outputs[0].artifacts;
    assert_eq!((art.len(), art[0].mime.as_str()), (1, "image/gif"));
    let bytes = rt.artifact(&art[0].id).expect("stored").bytes;
    assert_eq!(&bytes[..6], b"GIF89a");
    assert_eq!(bytes[6..10], [48, 0, 32, 0]);
    // One control block per frame, a tenth of a second each.
    let blocks: Vec<&[u8]> = bytes
        .windows(8)
        .filter(|w| w[..3] == [0x21, 0xf9, 4] && w[7] == 0)
        .collect();
    assert_eq!(blocks.len(), 10);
    assert!(blocks.iter().all(|b| b[4..6] == [10, 0]));
    let bad = rt.apply_value(json!({"version":1,"scene":"s","ops":[],
        "outputs":[{"kind":"render","camera":"cam","gif":{"from":5,"to":2}}]}));
    assert_eq!(
        bad.outputs[0].error.as_ref().unwrap().path.as_deref(),
        Some("/outputs/0/gif")
    );
}
