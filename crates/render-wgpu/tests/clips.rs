//! Videos as pictures, layers and sound. They are read by `ffmpeg`; without it these tests only
//! check what is said then.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("clips")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn runtime(dir: &std::path::Path) -> Runtime {
    let config = Config {
        output_root: Some(dir.to_owned()),
        asset_root: Some(dir.to_owned()),
        ..Default::default()
    };
    Runtime::new(config).with_renderer(std::sync::Arc::new(GpuRenderer::with_slots(1)))
}

fn apply(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let req = json!({"version":1,"scene":"main","ops":ops,"outputs":outputs});
    serde_json::to_value(rt.apply_value(req)).unwrap()
}

fn can_read() -> bool {
    let there = std::process::Command::new("ffmpeg")
        .arg("-version")
        .output();
    if there.is_err() {
        eprintln!("skipped: ffmpeg is not installed");
    }
    there.is_ok()
}

/// Reds, greens and blues that change with time, and a tone.
fn make(rt: &Runtime) {
    let part = |c: [f64; 3]| json!({"color":c,"seconds":1});
    let film = json!([{"kind":"film","path":"clip","size":[192,108],"shots":[
        part([0.5,0.02,0.02]), part([0.02,0.4,0.02]), part([0.02,0.02,0.6])],
        "sound":[{"tune":"A4:4","bpm":60,"instrument":"organ"}]}]);
    let v = apply(rt, json!([]), film);
    assert_eq!(v["outputs"][0]["ok"], json!(true), "{v}");
}

fn middle(dir: &std::path::Path, name: &str) -> [u8; 3] {
    let i = image::open(dir.join(name)).unwrap().to_rgb8();
    i.get_pixel(i.width() / 2, i.height() / 2).0
}

/// Which of red, green and blue it is.
fn hue(c: [u8; 3]) -> usize {
    (0..3).max_by_key(|k| c[*k]).unwrap()
}

#[test]
fn a_video_is_a_texture_a_layer_and_a_sound() {
    if !can_read() {
        return;
    }
    let d = dir("all");
    let rt = runtime(&d);
    make(&rt);
    let v = apply(
        &rt,
        json!([
            {"op":"texture.create","id":"all","path":"clip.mp4"},
            {"op":"texture.create","id":"end","path":"clip.mp4","start":2.0,"seconds":0.5,"fps":10,"pixels":96}]),
        json!([{"kind":"compose","path":"t","size":[96,54],"frames":[10,45,80],"layers":[{"texture":"all"}]},
            {"kind":"compose","path":"p","size":[96,54],"frames":[10,45,80,500],"layers":[{"picture":"clip.mp4"}]},
            {"kind":"compose","path":"s","size":[96,54],"frames":[20,30],"layers":[{"picture":"clip.mp4","start":1.5,"from":15}]},
            {"kind":"compose","path":"e","size":[96,54],"layers":[{"texture":"end"}]}]),
    );
    assert_eq!(v["warnings"], json!([]), "{v}");
    let note = v["notes"][0].as_str().unwrap();
    assert!(
        note.contains("90 pictures of 192x108, 30 a second, 3.00 s: frames 0 to 89"),
        "{note}"
    );
    let note = v["notes"][1].as_str().unwrap();
    assert!(note.contains("5 pictures of 96x54, 10 a second"), "{note}");
    for (k, f) in ["0010", "0045", "0080"].iter().enumerate() {
        for of in ["t", "p"] {
            assert_eq!(hue(middle(&d, &format!("{of}_f{f}.png"))), k, "{of} {f}");
        }
    }
    // A layer stays at its last picture, and starts when it is first seen.
    assert_eq!(hue(middle(&d, "p_f0500.png")), 2);
    assert_eq!(hue(middle(&d, "s_f0020.png")), 1);
    assert_eq!(hue(middle(&d, "s_f0030.png")), 2);
    assert_eq!(hue(middle(&d, "e.png")), 2);
    // The colours are those that went in.
    let want = [0.5f64, 0.02, 0.02].map(|v| {
        let v = if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        v * 255.0
    });
    let got = middle(&d, "p_f0010.png");
    for k in 0..3 {
        assert!(
            (f64::from(got[k]) - want[k]).abs() < 6.0,
            "{got:?} {want:?}"
        );
    }

    // In a film it plays too, with its sound.
    let v = apply(
        &rt,
        json!([]),
        json!([{"kind":"film","path":"again","size":[192,108],"shots":[
            {"color":[0,0,0],"seconds":3,"layers":[{"picture":"clip.mp4"}]},
            {"color":[0,0,0],"seconds":3,"layers":[{"texture":"all"}]}],
            "sound":[{"file":"clip.mp4","skip":0.5}]}]),
    );
    assert_eq!(v["outputs"][0]["ok"], json!(true), "{v}");
    let v = apply(
        &rt,
        json!([]),
        json!([{"kind":"compose","path":"a","size":[96,54],"frames":[10,45,80,100,135,170],
            "layers":[{"picture":"again.mp4"}]}]),
    );
    assert_eq!(v["outputs"][0]["ok"], json!(true), "{v}");
    for (k, f) in ["0010", "0045", "0080", "0100", "0135", "0170"]
        .iter()
        .enumerate()
    {
        assert_eq!(hue(middle(&d, &format!("a_f{f}.png"))), k % 3, "{f}");
    }
}

#[test]
fn what_is_no_video_is_said() {
    let d = dir("bad");
    let rt = runtime(&d);
    std::fs::write(d.join("list.mp4"), "#EXTM3U\n/etc/hostname\n").unwrap();
    std::fs::write(d.join("empty.webm"), b"").unwrap();
    let one = |ops: Value| {
        let v = apply(&rt, json!([ops]), json!([]));
        let e = &v["error"];
        (
            e["path"].as_str().unwrap().to_owned(),
            e["message"].as_str().unwrap().to_owned(),
        )
    };
    let of = |path: &str| one(json!({"op":"texture.create","id":"t","path":path}));
    assert!(of("list.mp4").1.contains("no video in MP4"));
    assert!(of("empty.webm").1.contains("no video in MP4"));
    assert_eq!(of("none.mov").0, "/ops/0/path");
    assert!(of("../x.mp4").1.contains("inside the asset root"));
    let e = one(json!({"op":"texture.create","id":"t","svg":"<svg/>","start":1}));
    assert_eq!(e.0, "/ops/0/start");
    let e = one(json!({"op":"texture.create","id":"t","path":"list.mp4","seconds":0}));
    assert_eq!(e.0, "/ops/0/seconds");
    std::fs::write(
        d.join("broken.mp4"),
        b"\0\0\0\x20ftypisomnothing that follows",
    )
    .unwrap();
    let e = of("broken.mp4");
    let wanted = if can_read() {
        "damaged"
    } else {
        "not installed"
    };
    assert!(e.1.contains(wanted), "{e:?}");
    if can_read() {
        make(&rt);
        let e = one(json!({"op":"texture.create","id":"t","path":"clip.mp4","start":3.5}));
        assert!(e.1.contains("s long, so nothing starts at 3.5 s"), "{e:?}");
        // Cut off in its middle.
        let whole = std::fs::read(d.join("clip.mp4")).unwrap();
        for part in 1..8 {
            std::fs::write(d.join("cut.mp4"), &whole[..whole.len() * part / 8]).unwrap();
            let v = apply(
                &rt,
                json!([{"op":"texture.create","id":format!("t{part}"),"path":"cut.mp4"}]),
                json!([]),
            );
            assert!(
                v["ok"] == json!(true) || v["error"]["path"] == json!("/ops/0/path"),
                "{v}"
            );
        }
    }
}
