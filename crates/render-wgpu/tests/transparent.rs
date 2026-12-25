//! Pictures with nothing behind the objects: laid over a colour they are the picture with that
//! colour as its background, and the floor leaves its shadows.

use base64::Engine;
use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

const SIZE: [usize; 2] = [120, 80];

/// `None` without a GPU.
fn runtime() -> Option<Runtime> {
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

fn ops(material: Value) -> Value {
    json!([
        {"op":"mesh.sphere","id":"s","radius":0.5},
        material,
        {"op":"node.create","id":"ball","mesh":"s","material":"m","translation":[0,0.5,0]},
        {"op":"light.sun","id":"sun","elevation_deg":45,"azimuth_deg":300},
        {"op":"camera.look_at","id":"c","eye":[0,1.6,4],"target":[0,0.4,0],"vertical_fov_deg":30}])
}

fn red() -> Value {
    json!({"op":"material.create","id":"m","base_color":[0.8,0.1,0.05,1]})
}

fn outputs(ops: Value, outputs: Value) -> Option<Value> {
    let rt = runtime()?;
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    Some(serde_json::to_value(&r).unwrap())
}

fn view(more: Value) -> Value {
    let mut v = json!({"kind":"render","camera":"c","size":SIZE,"inline":true});
    for (k, x) in more.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// Channels and values of picture `i`.
fn picture(v: &Value, i: usize) -> (usize, Vec<u8>) {
    let data = &v["outputs"][i]["artifacts"][0]["data_base64"];
    let data = data
        .as_str()
        .unwrap_or_else(|| panic!("{}", v["outputs"][i]));
    let png = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap();
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut data = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut data).unwrap();
    data.truncate(info.buffer_size());
    (info.color_type.samples(), data)
}

fn linear(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn shown(l: f64) -> f64 {
    let c = if l <= 0.0031308 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    c * 255.0
}

#[test]
fn over_a_colour_it_is_the_picture_with_that_background() {
    let glass = json!({"op":"material.create","id":"m","base_color":[1,1,1,1],"transmission":1,"roughness":0});
    let back = [0.05, 0.25, 0.6];
    for (material, look, most) in [
        (red(), json!({}), 3.0),
        (red(), json!({"quality":"high","tonemap":"agx"}), 3.0),
        (red(), json!({"preset":"sky"}), 3.0),
        (red(), json!({"drawn":"cartoon"}), 3.0),
        (
            red(),
            json!({"motion_blur":0.5,"focus":{"distance":2.0,"f_stop":0.5}}),
            40.0,
        ),
        (glass, json!({}), 20.0),
    ] {
        let (mut a, mut b) = (view(look.clone()), view(look.clone()));
        a["transparent"] = json!(true);
        b["background"] = json!(back);
        let Some(v) = outputs(ops(material), json!([a, b])) else {
            return;
        };
        let ((n, clear), (m, plain)) = (picture(&v, 0), picture(&v, 1));
        assert_eq!((n, m), (4, 3), "{look}");
        // The corner is empty, and most of the picture.
        assert_eq!(&clear[..4], [0; 4], "{look}");
        let (mut worst, mut sum) = (0.0f64, 0.0);
        for (c, p) in clear.chunks_exact(4).zip(plain.chunks_exact(3)) {
            let k = f64::from(c[3]) / 255.0;
            for i in 0..3 {
                let over = shown(linear(c[i]) * k + back[i] * (1.0 - k));
                let off = (over - f64::from(p[i])).abs();
                worst = worst.max(off);
                sum += off;
            }
        }
        let mean = sum / plain.len() as f64;
        assert!(worst <= most && mean < 1.0, "{look}: {worst} {mean}");
    }
}

#[test]
fn the_floor_leaves_only_its_shadows() {
    let lamp = json!({"op":"light.point","id":"sun","position":[-1.5,2,1],"lumens":2000});
    for (light, look) in [
        (None, json!({})),
        (None, json!({"quality":"high"})),
        (None, json!({"preset":"sky"})),
        (Some(lamp), json!({"preset":"none"})),
    ] {
        let mut ops = ops(red());
        if let Some(l) = light {
            ops[3] = l;
        }
        let mut a = view(look.clone());
        a["transparent"] = json!(true);
        let mut b = a.clone();
        b["ground"] = json!(true);
        let Some(v) = outputs(ops, json!([a, b])) else {
            return;
        };
        let (without, with) = (picture(&v, 0).1, picture(&v, 1).1);
        let mut dark = 0;
        let row = SIZE[0] * 4;
        for (a, b) in without.chunks_exact(4).zip(with.chunks_exact(4)) {
            if a[3] == 0 && b[3] > 60 {
                dark += 1;
                assert!(b[..3].iter().all(|c| *c < 12), "a shadow is black: {b:?}");
            }
        }
        assert!(dark > 60, "{look}: {dark}");
        // Open floor in front is not there.
        let front = &with[(SIZE[1] - 3) * row + 40..][..4];
        assert!(front[3] <= 6, "{look}: {front:?}");
    }
}

#[test]
fn a_grade_works_on_the_objects_alone() {
    let mut a = view(json!({"transparent":true,"grade":{"exposure":-1,"vignette":1,"sharpen":1}}));
    let b = view(json!({"transparent":true}));
    a["passes"] = json!(["object_id", "color"]);
    let Some(v) = outputs(ops(red()), json!([a, b])) else {
        return;
    };
    let files = v["outputs"][0]["artifacts"].as_array().unwrap();
    let names: Vec<&str> = files.iter().map(|a| a["pass"].as_str().unwrap()).collect();
    assert_eq!(names, ["object_id", "color"]);
    let graded = json!({"outputs":[{"artifacts":[files[1]]}]});
    let (graded, plain) = (picture(&graded, 0).1, picture(&v, 1).1);
    let sum = |p: &[u8], k: usize| -> u64 {
        p.chunks_exact(4)
            .filter(|p| p[3] == 255)
            .map(|p| u64::from(p[k]))
            .sum()
    };
    assert!(sum(&graded, 0) < sum(&plain, 0) * 9 / 10);
    // What was see-through is as before.
    let same = graded
        .chunks_exact(4)
        .zip(plain.chunks_exact(4))
        .all(|(a, b)| a[3] == b[3]);
    assert!(same);
}

/// Frames of an animated PNG or a GIF: what each block says, and the pixels laid together.
#[test]
fn moving_pictures_are_see_through_too() {
    let Some(rt) = runtime() else { return };
    let mut all = ops(red());
    let keys = json!({"op":"track.set","node":"ball","path":"translation","keys":[[0,[-0.4,0.5,0]],[9,[0.4,0.5,0]]]});
    all.as_array_mut().unwrap().push(keys);
    let more = |v: Value| {
        let mut a = view(v);
        a["transparent"] = json!(true);
        a
    };
    let out = json!([
        more(json!({"apng":{"from":0,"to":9},"ground":true})),
        more(json!({"gif":{"from":0,"to":9}})),
        more(json!({"frames":[0,3,6,9],"ground":true})),
        more(json!({"frames":[0,3,6,9]}))
    ]);
    let r = rt.apply_value(json!({"version":1,"scene":"m","ops":all,"outputs":out}));
    let v = serde_json::to_value(&r).unwrap();
    let bytes = |i: usize, k: usize| {
        assert_eq!(v["outputs"][i]["ok"], true, "{v}");
        let id = v["outputs"][i]["artifacts"][k]["id"].as_str().unwrap();
        rt.artifact(id).unwrap().bytes.to_vec()
    };
    let read = |png: Vec<u8>| {
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut data = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut data).unwrap();
        data
    };
    // The animated PNG has every frame exactly.
    assert_eq!(v["outputs"][0]["artifacts"][0]["mime"], "image/apng");
    let mut r = png::Decoder::new(std::io::Cursor::new(bytes(0, 0)))
        .read_info()
        .unwrap();
    let a = *r.info().animation_control().unwrap();
    assert_eq!((a.num_frames, a.num_plays), (4, 0));
    let mut canvas = vec![0u8; SIZE[0] * SIZE[1] * 4];
    let mut data = vec![0; r.output_buffer_size().unwrap()];
    for k in 0..4 {
        r.next_frame(&mut data).unwrap();
        let f = *r.info().frame_control().unwrap();
        assert_eq!((f.delay_num, f.delay_den), (100, 1000));
        for y in 0..f.height as usize {
            let w = f.width as usize * 4;
            let to = ((y + f.y_offset as usize) * SIZE[0] + f.x_offset as usize) * 4;
            canvas[to..to + w].copy_from_slice(&data[y * w..(y + 1) * w]);
        }
        assert!(canvas == read(bytes(2, k)), "frame {k}");
    }
    // The GIF has them with hard edges.
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let gif = bytes(1, 0);
    let mut r = options.read_info(&gif[..]).unwrap();
    for k in 0..4 {
        let f = r.read_next_frame().unwrap().unwrap();
        assert_eq!(f.dispose, gif::DisposalMethod::Background);
        let own = read(bytes(3, k));
        let (mut n, mut sum, mut far) = (0, 0, 0);
        for (a, b) in f.buffer.chunks_exact(4).zip(own.chunks_exact(4)) {
            assert_eq!(a[3] == 255, b[3] >= 128, "frame {k}");
            if a[3] == 255 {
                let off = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
                n += 1;
                sum += u32::from(off);
                far += u32::from(off > 24);
            }
        }
        // 256 colours a frame: close on average, and only a few of the rare ones are not.
        assert!(n > 500, "{n}");
        assert!(sum < 4 * n && far * 200 < n, "{sum} {far} of {n}");
    }
}

#[test]
fn what_cannot_be_see_through_is_named() {
    let Some(rt) = runtime() else { return };
    for (more, at) in [
        (json!({"background":[0,0,0]}), "background"),
        (json!({"video":{"from":0,"to":9}}), "video"),
        (json!({"drawn":"pencil"}), "drawn"),
    ] {
        let mut a = view(more.clone());
        a["transparent"] = json!(true);
        let r = rt.apply_value(json!({"version":1,"scene":at,"ops":ops(red()),"outputs":[a]}));
        let v = serde_json::to_value(&r).unwrap();
        let path = &v["outputs"][0]["error"]["path"];
        assert_eq!(path, &json!(format!("/outputs/0/{at}")), "{more}: {v}");
    }
}
