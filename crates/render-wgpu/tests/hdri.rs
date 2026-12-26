//! A photo all around: light, background, shadows on its ground, and its errors.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

/// A Radiance file, not compressed: `w` by `w / 2` pixels of (red, green, blue, exponent).
fn hdr(w: usize, pixel: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
    let h = w / 2;
    let mut out = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {h} +X {w}\n").into_bytes();
    for y in 0..h {
        for x in 0..w {
            out.extend(pixel(x, y));
        }
    }
    out
}

fn runtime(name: &str) -> Option<Runtime> {
    let r = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    let dir = std::env::temp_dir().join(format!("e3-hdri-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Even grey; and blue-grey with a small bright sun high up on the right.
    std::fs::write(dir.join("even.hdr"), hdr(128, |_, _| [128, 128, 128, 129])).unwrap();
    let sun = |x: usize, y: usize| {
        if (190..193).contains(&x) && (34..37).contains(&y) {
            [200, 200, 180, 140]
        } else {
            [90, 110, 140, 128]
        }
    };
    std::fs::write(dir.join("sun.hdr"), hdr(256, sun)).unwrap();
    std::fs::write(dir.join("broken.hdr"), b"#?RADIANCE\n").unwrap();
    let config = Config {
        asset_root: Some(dir),
        ..Config::default()
    };
    let rt = Runtime::new(config).with_renderer(r);
    let made = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"mesh.sphere","id":"m","radius":0.5},
        {"op":"material.create","id":"white","base_color":[1,1,1,1],"roughness":1},
        {"op":"node.create","id":"ball","mesh":"m","material":"white","translation":[0,0.5,0]},
        {"op":"camera.look_at","id":"cam","eye":[0,2,4],"target":[0,0.3,0]}],"outputs":[]}));
    assert!(made.ok, "{made:?}");
    Some(rt)
}

fn render(rt: &Runtime, extra: Value) -> Result<(Vec<u8>, usize), Value> {
    let mut out = json!({"kind":"render","camera":"cam","size":[96,64]});
    out.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[out]}));
    let r = serde_json::to_value(r).unwrap();
    if r["outputs"][0]["ok"] != true {
        return Err(r["outputs"][0]["error"].clone());
    }
    let id = r["outputs"][0]["artifacts"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let png = rt.artifact(&id).unwrap().bytes;
    let mut reader = png::Decoder::new(std::io::Cursor::new(&png[..]))
        .read_info()
        .unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut rgb).unwrap();
    let n = rgb.len() / (96 * 64);
    Ok((rgb, n))
}

fn at((rgb, n): &(Vec<u8>, usize), x: usize, y: usize) -> [i32; 3] {
    let i = (y * 96 + x) * n;
    [0, 1, 2].map(|k| i32::from(rgb[i + k]))
}

#[test]
fn an_even_photo_lights_a_white_ball_like_itself() {
    let Some(rt) = runtime("even") else { return };
    for extra in [json!({}), json!({"bounce":true}), json!({"ground":true})] {
        let mut ask = json!({"hdri":{"path":"even.hdr"}});
        ask.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let p = render(&rt, ask).unwrap();
        let (ball, sky, land) = (at(&p, 48, 24), at(&p, 5, 3), at(&p, 5, 60));
        // White in even light looks like the light.
        for k in 0..3 {
            assert!((ball[k] - sky[k]).abs() < 16, "{extra} {ball:?} {sky:?}");
            assert!((land[k] - sky[k]).abs() < 6, "{extra} {land:?} {sky:?}");
        }
    }
}

/// Light of one colour from everywhere, as bright as the same world is in Blender: what is 0.1
/// there is 0.1 in the picture, behind the ball, in a mirror and on white.
#[test]
fn an_even_colour_is_a_photo_too() {
    let Some(rt) = runtime("colour") else { return };
    let world = json!({"hdri":{"color":[0.1,0.2,0.4]},"exposure_ev100":9.15,"tonemap":"standard"});
    let shown = [89, 124, 170];
    let made = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"material.create","id":"mirror","base_color":[1,1,1,1],"roughness":0,"metallic":1}],
        "outputs":[]}));
    assert!(made.ok, "{made:?}");
    for (material, quality) in [
        ("white", "standard"),
        ("mirror", "high"),
        ("white", "final"),
    ] {
        let set = rt.apply_value(json!({"version":1,"scene":"s","ops":[
            {"op":"node.update","id":"ball","material":material}],"outputs":[]}));
        assert!(set.ok, "{set:?}");
        let mut ask = world.clone();
        ask["quality"] = json!(quality);
        let p = render(&rt, ask).unwrap();
        let (ball, sky) = (at(&p, 48, 24), at(&p, 5, 3));
        for k in 0..3 {
            let far = (ball[k] - shown[k]).abs();
            assert!((sky[k] - shown[k]).abs() < 3, "{quality} {sky:?}");
            assert!(far < 12, "{quality} {material} {ball:?}");
        }
    }
}

#[test]
fn the_sun_of_a_photo_throws_a_shadow_on_its_ground() {
    let Some(rt) = runtime("sun") else { return };
    let ask = |h: Value| render(&rt, json!({"hdri":h,"ground":true})).unwrap();
    let sunny = ask(json!({"path":"sun.hdr"}));
    // The sun is on the right, so the shadow falls to the left.
    let (left, right) = (at(&sunny, 30, 38), at(&sunny, 66, 38));
    assert!(left[0] < right[0] - 40, "{left:?} {right:?}");
    // Turned round, to the right.
    let turned = ask(json!({"path":"sun.hdr","turn_deg":180}));
    let (left, right) = (at(&turned, 30, 38), at(&turned, 66, 38));
    assert!(right[0] < left[0] - 40, "{left:?} {right:?}");
    let soft = ask(json!({"path":"sun.hdr","sun":false}));
    assert!((at(&soft, 30, 38)[0] - at(&soft, 66, 38)[0]).abs() < 12);
}

#[test]
fn a_photo_that_cannot_be_used_says_why() {
    let Some(rt) = runtime("errors") else { return };
    for (ask, code, path) in [
        (
            json!({"hdri":{"path":"none.hdr"}}),
            "IO",
            "/outputs/0/hdri/path",
        ),
        (
            json!({"hdri":{"path":"broken.hdr"}}),
            "INVALID_VALUE",
            "/outputs/0/hdri/path",
        ),
        (
            json!({"hdri":{"path":"even.hdr"},"preset":"sky"}),
            "INVALID_VALUE",
            "/outputs/0/hdri",
        ),
        (
            json!({"hdri":{"path":"even.hdr","lux":0}}),
            "INVALID_VALUE",
            "/outputs/0/hdri/lux",
        ),
        (
            json!({"hdri":{"path":"even.hdr","color":[1,1,1]}}),
            "INVALID_VALUE",
            "/outputs/0/hdri",
        ),
        (
            json!({"hdri":{"color":[0,0,0]}}),
            "INVALID_VALUE",
            "/outputs/0/hdri/color",
        ),
    ] {
        let e = render(&rt, ask).unwrap_err();
        assert_eq!(
            (e["code"].as_str(), e["path"].as_str()),
            (Some(code), Some(path)),
            "{e}"
        );
    }
    assert!(render(&rt, json!({"hdri":{"path":"../even.hdr"}})).is_err());
    let set = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"render.settings","hdri":{"path":"even.hdr"}}],"outputs":[]}));
    assert!(set.ok, "{set:?}");
    let own = render(&rt, json!({})).unwrap();
    assert_eq!(
        own,
        render(&rt, json!({"hdri":{"path":"even.hdr"}})).unwrap()
    );
    // A preset in the request wins over the photo of the scene.
    assert!(own != render(&rt, json!({"preset":"studio"})).unwrap());
}
