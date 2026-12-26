//! Places far wider than what is looked at, and the ground under them.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

const W: usize = 96;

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

/// The answer to a render, and the colours of the picture.
fn picture(rt: &Runtime, scene: &str, ops: Value, more: Value) -> (Value, Vec<[u8; 3]>) {
    let mut out = json!({"kind":"render","camera":"cam","size":[W,W],"preset":"none"});
    for (k, v) in more.as_object().unwrap() {
        out[k] = v.clone();
    }
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":[out]}));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    let o = v["outputs"][0].clone();
    assert_eq!(o["ok"], true, "{o}");
    let id = o["artifacts"][0]["id"].as_str().unwrap();
    let png = rt.artifact(id).unwrap().bytes.to_vec();
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let step = r.info().color_type.samples();
    let mut data = vec![0; r.output_buffer_size().unwrap()];
    r.next_frame(&mut data).unwrap();
    let all = data.chunks(step).map(|c| [c[0], c[1], c[2]]).collect();
    (o, all)
}

/// The colour in the middle of the lowest rows.
fn low(p: &[[u8; 3]]) -> [u8; 3] {
    p[W * (W - 4) + W / 2]
}

#[test]
fn the_earth_and_the_floor_have_the_colour_asked_for() {
    let Some(rt) = runtime() else { return };
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"node.create","id":"n","mesh":"b","translation":[0,0.5,0]},
        {"op":"light.sun","id":"sun","azimuth_deg":30,"elevation_deg":50},
        {"op":"camera.look_at","id":"cam","eye":[0,3,9],"target":[0,1,0],"vertical_fov_deg":50}]);
    let sky = |c: Value| json!({"preset":"sky","ground_color":c});
    let (_, grey) = picture(&rt, "g", ops, json!({"preset":"sky"}));
    let (_, blue) = picture(&rt, "g", json!([]), sky(json!([0.05, 0.2, 0.8])));
    let (g, b) = (low(&grey), low(&blue));
    assert!(g[0].abs_diff(g[2]) < 40, "{g:?}");
    assert!(b[2] > b[0].saturating_add(60), "{b:?}");
    // The sky above stays as it is.
    assert!(grey[W * 3 + 5][2].abs_diff(blue[W * 3 + 5][2]) < 12);
    let floor = |c: Value| json!({"ground":true,"ground_color":c});
    let (_, red) = picture(&rt, "g", json!([]), floor(json!([0.7, 0.05, 0.05])));
    // Beside the box: further out it fades into what is behind it.
    let r = red[W * (W * 5 / 8) + W / 3];
    assert!(r[0] > r[1].saturating_add(60), "{r:?}");
    let v = rt.apply_value(json!({"version":1,"scene":"g","ops":[],"outputs":[
        {"kind":"render","camera":"cam","ground_color":[0,2,0]}]}));
    let v = serde_json::to_value(&v).unwrap();
    assert!(v.to_string().contains("/ground_color/1"), "{v}");
}

/// A post before the camera throws the same soft shadow whether the floor ends behind it or
/// goes on to the horizon.
#[test]
fn soft_shadows_stay_clean_in_a_wide_world() {
    let Some(rt) = runtime() else { return };
    let ops = |floor: f64| {
        json!([
            {"op":"mesh.plane","id":"p","size":[floor, floor],"divisions":16},
            {"op":"mesh.box","id":"b","size":[0.5,3,0.5]},
            {"op":"node.create","id":"floor","mesh":"p"},
            {"op":"node.create","id":"post","mesh":"b","translation":[0,1.5,0]},
            {"op":"light.sun","id":"sun","azimuth_deg":60,"elevation_deg":35},
            {"op":"camera.look_at","id":"cam","eye":[0,7,9],"target":[0,0,0],"vertical_fov_deg":50}])
    };
    let high = || json!({"quality":"high"});
    let (_, small) = picture(&rt, "small", ops(60.0), high());
    let (_, wide) = picture(&rt, "wide", ops(16000.0), high());
    // Dots show as pixels unlike both of their neighbours.
    let dots = |p: &[[u8; 3]]| {
        let g = |x: usize, y: usize| i32::from(p[y * W + x][1]);
        let all = (4..W - 4).flat_map(|y| (4..W - 4).map(move |x| (x, y)));
        all.filter(|(x, y)| {
            let (a, m, b) = (g(x - 1, *y), g(*x, *y), g(x + 1, *y));
            (m - a).abs().min((m - b).abs()) > 14 && (m - a).signum() == (m - b).signum()
        })
        .count()
    };
    assert!(
        dots(&wide) <= dots(&small) + 12,
        "{} {}",
        dots(&wide),
        dots(&small)
    );
    let dark = |p: &[[u8; 3]]| {
        let most = p.iter().map(|c| c[1]).max().unwrap();
        p.iter().filter(|c| c[1] < most / 2).count()
    };
    let (a, b) = (dark(&small) as f64, dark(&wide) as f64);
    assert!(a > 60.0 && (a / b - 1.0).abs() < 0.2, "{a} {b}");
}
