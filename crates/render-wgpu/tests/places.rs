//! Where pictures lie on a surface, and pictures that move, in the renders.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

const W: usize = 64;

fn runtime() -> Option<Runtime> {
    let r = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(Runtime::new(Config::default()).with_renderer(r))
}

type Seen = Vec<[u8; 3]>;

fn pictures(rt: &Runtime, scene: &str, ops: Value, more: Value) -> Vec<Seen> {
    let mut out = json!({"kind":"render","camera":"cam","size":[W,W],"preset":"flat"});
    for (k, v) in more.as_object().unwrap() {
        out[k] = v.clone();
    }
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":[out]}));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    let o = &v["outputs"][0];
    assert_eq!(o["ok"], true, "{o}");
    let read = |a: &Value| {
        let png = rt.artifact(a["id"].as_str().unwrap()).unwrap();
        let png = png.bytes.to_vec();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let step = r.info().color_type.samples();
        let mut data = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut data).unwrap();
        data.chunks(step).map(|c| [c[0], c[1], c[2]]).collect()
    };
    o["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(read)
        .collect()
}

/// Left half red, right half blue, on a card that fills the view.
fn card(look: Value) -> Value {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 64 64'><rect width='64' height='64' fill='#0000ff'/><rect width='32' height='64' fill='#ff0000'/></svg>";
    let mut m = json!({"op":"material.create","id":"m","base_color_texture":"t","roughness":1});
    for (k, v) in look.as_object().unwrap() {
        m[k] = v.clone();
    }
    json!([
        {"op":"texture.create","id":"t","svg":svg,"pixels":64},
        {"op":"mesh.box","id":"b","size":[2,2,0.1]},
        m,
        {"op":"node.create","id":"n","mesh":"b","material":"m"},
        {"op":"camera.look_at","id":"cam","eye":[0,0,5.7],"target":[0,0,0],"vertical_fov_deg":20}])
}

/// `r` or `b` at a place of the picture, from the left and top, 0 to 1.
fn at(p: &Seen, x: f64, y: f64) -> char {
    let to = |v: f64| (v * W as f64) as usize;
    let [r, _, b] = p[to(y) * W + to(x)];
    assert!(r.abs_diff(b) > 40, "{r} {b} at {x} {y}");
    if r > b {
        'r'
    } else {
        'b'
    }
}

fn row(p: &Seen, places: &[f64]) -> String {
    places.iter().map(|x| at(p, *x, 0.5)).collect()
}

#[test]
fn pictures_repeat_shift_and_turn() {
    let Some(rt) = runtime() else { return };
    let quarters = [0.1, 0.4, 0.6, 0.9];
    for (i, (look, want)) in [
        (json!({}), "rrbb"),
        (json!({"texture_scale":2}), "rbrb"),
        (json!({"texture_offset":[0.5,0]}), "bbrr"),
        (json!({"texture_offset":[0.25,0]}), "brrb"),
        (json!({"texture_turn_deg":180}), "bbrr"),
        (json!({"texture_scale":[-1,1]}), "bbrr"),
    ]
    .into_iter()
    .enumerate()
    {
        for quality in ["standard", "high"] {
            let more = json!({"quality":quality});
            let p = pictures(&rt, &format!("s{i}{quality}"), card(look.clone()), more);
            assert_eq!(row(&p[0], &quarters), want, "{look} {quality}");
        }
    }
    // Anticlockwise: what was on the left is at the bottom.
    let p = pictures(&rt, "turn", card(json!({"texture_turn_deg":90})), json!({}));
    assert_eq!((at(&p[0], 0.5, 0.2), at(&p[0], 0.5, 0.8)), ('b', 'r'));
}

#[test]
fn a_mirror_shows_the_picture_where_it_lies() {
    let Some(rt) = runtime() else { return };
    // The card stands behind the camera; a mirror before it shows it the other way round.
    let seen = |name: &str, look: Value| {
        let mut ops = card(look).as_array().unwrap().clone();
        ops.extend([
            json!({"op":"material.create","id":"glass","base_color":[1,1,1,1],"metallic":1,"roughness":0}),
            json!({"op":"node.create","id":"mirror","mesh":"b","material":"glass","translation":[0,0,-6],"scale":[3,3,1]}),
            json!({"op":"node.update","id":"n","translation":[0,0,0],"rotation_euler_deg":[0,180,0]}),
        ]);
        ops[4] = json!({"op":"camera.look_at","id":"cam","eye":[0,0,-0.5],"target":[0,0,-6],"vertical_fov_deg":8});
        let p = pictures(&rt, name, json!(ops), json!({"quality":"high"}));
        row(&p[0], &[0.1, 0.4, 0.6, 0.9])
    };
    let plain = seen("m0", json!({}));
    let moved = seen("m1", json!({"texture_offset":[0.5,0]}));
    let other: String = plain
        .chars()
        .map(|c| if c == 'r' { 'b' } else { 'r' })
        .collect();
    assert_eq!(moved, other);
    assert!(plain == "rrbb" || plain == "bbrr", "{plain}");
}

#[test]
fn frames_scroll_and_play() {
    let Some(rt) = runtime() else { return };
    let mut ops = card(json!({})).as_array().unwrap().clone();
    ops.push(
        json!({"op":"value.animate","id":"m","keys":{"texture_offset":[[0,[0,0]],[20,[1,0]]]}}),
    );
    let all = pictures(&rt, "scroll", json!(ops), json!({"frames":[0,5,10,20]}));
    let rows: Vec<String> = all.iter().map(|p| row(p, &[0.1, 0.4, 0.6, 0.9])).collect();
    assert_eq!(rows, ["rrbb", "brrb", "bbrr", "rrbb"]);
    // The same picture alone, and after others, is the same.
    let alone = pictures(&rt, "scroll", json!([]), json!({"frames":[10]}));
    assert!(alone[0] == all[2]);

    // A GIF made here, of that very scroll, on another card.
    let out = json!({"kind":"render","camera":"cam","size":[W,W],"preset":"flat","gif":{"from":0,"to":19,"step":5}});
    let v = rt.apply_value(json!({"version":1,"scene":"scroll","ops":[],"outputs":[out]}));
    let v = serde_json::to_value(&v).unwrap();
    let id = v["outputs"][0]["artifacts"].as_array().unwrap();
    let id = id.iter().find(|a| a.to_string().contains("gif")).unwrap();
    let gif = rt.artifact(id["id"].as_str().unwrap()).unwrap();
    let gif = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &*gif.bytes);
    let mut ops = card(json!({})).as_array().unwrap().clone();
    ops[0] = json!({"op":"texture.create","id":"t","data_base64":gif,"fps":10});
    let all = pictures(&rt, "play", json!(ops), json!({"frames":[0,3,6,11,12]}));
    let rows: Vec<String> = all.iter().map(|p| row(p, &[0.1, 0.4, 0.6, 0.9])).collect();
    assert_eq!(rows, ["rrbb", "brrb", "bbrr", "rbbr", "rrbb"]);
}
