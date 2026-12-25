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

#[test]
fn a_video_holds_every_frame_at_the_scenes_speed() {
    let renderer = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = renderer.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return;
    }
    let rt = Runtime::new(Config::default()).with_renderer(renderer);
    let ask = |out: serde_json::Value| {
        rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[out]}))
    };
    let made = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"node.create","id":"n","mesh":"b"},
        {"op":"track.set","node":"n","path":"translation","keys":[[0,[-1,0,0]],[30,[1,0,0]]]},
        {"op":"camera.look_at","id":"cam","eye":[0,0,6],"target":[0,0,0]}],"outputs":[]}));
    assert!(made.ok, "{made:?}");
    // An odd size too.
    for size in [[64, 48], [51, 33]] {
        let r = ask(json!({"kind":"render","camera":"cam","size":size,"video":{"from":0,"to":19}}));
        assert!(r.outputs[0].ok, "{:?}", r.outputs[0].error);
        let art = &r.outputs[0].artifacts;
        assert_eq!((art.len(), art[0].mime.as_str()), (1, "video/mp4"));
        let bytes = rt.artifact(&art[0].id).expect("stored").bytes;
        let find = |tag: &[u8]| bytes.windows(4).position(|w| w == tag);
        let number = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap());
        assert_eq!(find(b"ftyp"), Some(4));
        assert!(find(b"av01").is_some());
        // Sample sizes: version, common size, count.
        assert_eq!(number(find(b"stsz").unwrap() + 12), 20);
        // Media header, version 0: units a second, then length.
        let head = find(b"mdhd").unwrap() + 16;
        let seconds = f64::from(number(head + 4)) / f64::from(number(head));
        assert!((seconds - 20.0 / 30.0).abs() < 0.01, "{seconds}");
    }
    for (out, path) in [
        (json!({"video":{"from":5,"to":2}}), "/outputs/0/video"),
        (
            json!({"video":{"from":0,"to":5},"gif":{"from":0,"to":5}}),
            "/outputs/0/video",
        ),
        (
            json!({"video":{"from":0,"to":5},"apng":{"from":0,"to":5}}),
            "/outputs/0/video",
        ),
        (json!({"video":{"from":0,"to":5000}}), "/outputs/0/video"),
        (
            json!({"video":{"from":0,"to":5},"size":[8,8]}),
            "/outputs/0/size",
        ),
    ] {
        let mut full = json!({"kind":"render","camera":"cam"});
        full.as_object_mut()
            .unwrap()
            .extend(out.as_object().unwrap().clone());
        let e = ask(full).outputs[0].error.clone().unwrap();
        assert_eq!(e.path.as_deref(), Some(path), "{e:?}");
    }
}
