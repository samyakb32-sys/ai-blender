//! Rooms by day: the camera sets its own brightness indoors, daylight comes through the windows
//! and is spread about by the walls, and no sun gets through what is shut.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::io::Cursor;
use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn runtime() -> Option<Runtime> {
    let r = Arc::new(GpuRenderer::with_slots(4));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(Runtime::new(Config::default()).with_renderer(r))
}

fn apply(rt: &Runtime, req: Value) -> Value {
    let resp = serde_json::to_value(rt.apply_value(req)).unwrap();
    assert_eq!(resp["ok"], true, "request failed: {resp:#}");
    resp
}

struct Shot {
    ev: f64,
    /// Linear brightness of each pixel, as shown.
    pixels: Vec<f64>,
}

impl Shot {
    fn mean(&self) -> f64 {
        self.pixels.iter().sum::<f64>() / self.pixels.len() as f64
    }
}

fn shots(rt: &Runtime, scene: &str, more: Value) -> Vec<Shot> {
    let mut out =
        json!({"kind":"render","camera":"in","size":[120,90],"preset":"sky","ground":true});
    for (k, v) in more.as_object().unwrap() {
        out[k] = v.clone();
    }
    let r = apply(
        rt,
        json!({"version":1,"scene":scene,"ops":[],"outputs":[out]}),
    );
    let o = &r["outputs"][0];
    assert_eq!(o["ok"], true, "render failed: {o:#}");
    let ev = o["render"]["exposure_ev100"].as_f64().unwrap_or(f64::NAN);
    let all = o["artifacts"].as_array().unwrap().iter();
    all.map(|a| {
        let bytes = rt.artifact(a["id"].as_str().unwrap()).unwrap().bytes;
        let mut reader = png::Decoder::new(Cursor::new(&bytes[..]))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        let n = info.color_type.samples();
        let linear = |b: u8| (f64::from(b) / 255.0).powf(2.2);
        let light =
            |p: &[u8]| 0.2126 * linear(p[0]) + 0.7152 * linear(p[1]) + 0.0722 * linear(p[2]);
        Shot {
            ev,
            pixels: buf.chunks_exact(n).map(light).collect(),
        }
    })
    .collect()
}

/// One room, 5 by 4 m, with the windows asked for, and a camera in it and one outside.
fn room(rt: &Runtime, scene: &str, windows: Value) {
    apply(
        rt,
        json!({"version":1,"scene":scene,"ops":[
            {"op":"house.create","id":"h","rooms":[{"name":"r","from":[0,0],"to":[5,4]}],
                "windows":windows},
            {"op":"light.sun","id":"sun","elevation_deg":40,"azimuth_deg":35},
            {"op":"camera.look_at","id":"in","eye":[0.6,1.5,0.6],"target":[4.4,1.1,3.4],
                "vertical_fov_deg":60},
            {"op":"camera.look_at","id":"out","eye":[-4,3,12],"target":[2.5,1.4,2],
                "vertical_fov_deg":40}]}),
    );
}

#[test]
fn a_room_by_day_is_neither_black_nor_burnt_out() {
    let Some(rt) = runtime() else { return };
    let windows = json!([{"room":"r","side":"front","count":2}]);
    room(&rt, "s", windows);
    let inside = &shots(&rt, "s", json!({}))[0];
    let outside = &shots(&rt, "s", json!({"camera":"out"}))[0];
    // Four stops or so darker than the street, and shown as bright.
    assert!(
        (3.0..9.0).contains(&(outside.ev - inside.ev)),
        "{} {}",
        outside.ev,
        inside.ev
    );
    assert!((0.1..0.75).contains(&inside.mean()), "{}", inside.mean());
    // Walls get the light that others pass on: hardly anything is black.
    let black = inside.pixels.iter().filter(|p| **p < 0.004).count();
    assert!(black * 50 < inside.pixels.len(), "{black}");
    // What is asked for is what is used, and its bounced light with it.
    let asked = &shots(&rt, "s", json!({"exposure_ev100": inside.ev}))[0];
    assert!((asked.mean() - inside.mean()).abs() < 0.02 * inside.mean());
    let without = &shots(
        &rt,
        "s",
        json!({"exposure_ev100": inside.ev, "bounce": false}),
    )[0];
    assert!(without.mean() != inside.mean());
}

#[test]
fn quick_and_final_pictures_of_a_room_agree() {
    let Some(rt) = runtime() else { return };
    room(&rt, "s", json!([{"room":"r","side":"front","count":2}]));
    let quick = &shots(&rt, "s", json!({"exposure_ev100":8.0,"tonemap":"neutral"}))[0];
    let last = &shots(
        &rt,
        "s",
        json!({"exposure_ev100":8.0,"tonemap":"neutral","quality":"final","samples":32}),
    )[0];
    let by = quick.mean() / last.mean();
    assert!((0.7..1.4).contains(&by), "{} {}", quick.mean(), last.mean());
}

#[test]
fn no_sun_gets_into_a_shut_room() {
    let Some(rt) = runtime() else { return };
    // A front door, closed, and no window.
    room(&rt, "s", json!([]));
    let dark = json!({"exposure_ev100":8.0,"tonemap":"neutral","preset":"none","bounce":false});
    let shot = &shots(&rt, "s", dark)[0];
    let lit = shot.pixels.iter().filter(|p| **p > 0.02).count();
    assert!(
        lit * 500 < shot.pixels.len(),
        "{lit} of {}",
        shot.pixels.len()
    );
}

#[test]
fn a_camera_that_walks_in_adapts() {
    let Some(rt) = runtime() else { return };
    room(&rt, "s", json!([{"room":"r","side":"front","count":2}]));
    apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[
            {"op":"camera.move","camera":"in","keys":[
                {"frame":0,"eye":[2.5,1.5,14],"target":[2.5,1.4,2]},
                {"frame":40,"eye":[2.5,1.5,2.6],"target":[2.5,1.4,0]}]}]}),
    );
    let all = shots(&rt, "s", json!({"frames":[0,40]}));
    assert_eq!(all.len(), 2);
    for s in &all {
        assert!((0.06..0.8).contains(&s.mean()), "{}", s.mean());
    }
}

/// Mean change of brightness from each picture to the next, in small blocks, beside the mean.
fn flicker(all: &[Shot]) -> f64 {
    let blocks = |s: &Shot| -> Vec<f64> {
        let mut sums = vec![0.0; 12 * 9];
        for (i, p) in s.pixels.iter().enumerate() {
            sums[(i / 120 / 10) * 12 + i % 120 / 10] += p / 100.0;
        }
        sums
    };
    let small: Vec<Vec<f64>> = all.iter().map(blocks).collect();
    let steps = small.windows(2).map(|w| {
        let by = w[0].iter().zip(&w[1]).map(|(a, b)| (a - b).abs());
        by.sum::<f64>() / w[0].iter().sum::<f64>()
    });
    steps.sum::<f64>() / (all.len() - 1) as f64
}

#[test]
fn a_clip_in_a_room_does_not_flicker() {
    let Some(rt) = runtime() else { return };
    room(&rt, "s", json!([{"room":"r","side":"front","count":2}]));
    apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[
            {"op":"camera.move","camera":"in","linear":true,"keys":[
                {"frame":0,"eye":[0.6,1.5,0.6],"target":[4.4,1.1,3.4]},
                {"frame":7,"eye":[0.628,1.5,0.6],"target":[4.428,1.1,3.4]}]}]}),
    );
    let frames = json!([0, 1, 2, 3, 4, 5, 6, 7]);
    let all = shots(&rt, "s", json!({"frames":frames,"exposure_ev100":8.0}));
    let by = flicker(&all);
    assert!(by < 0.02, "{by}");
    // A clip begins anew: what was rendered before leaves no trace.
    let again = shots(&rt, "s", json!({"frames":frames,"exposure_ev100":8.0}));
    for (a, b) in all.iter().zip(&again) {
        assert!(a.pixels == b.pixels);
    }
}

#[test]
fn a_lamp_switched_on_in_a_clip_is_followed_at_once() {
    let Some(rt) = runtime() else { return };
    room(&rt, "s", json!([]));
    apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[
            {"op":"light.point","id":"lamp","position":[2.5,2.2,2],"lumens":800},
            {"op":"value.animate","id":"lamp","interpolation":"linear",
                "keys":{"lumens":[[0,1],[4,1],[5,800],[9,800]]}}]}),
    );
    let look =
        json!({"frames":[0,1,2,3,4,5,6,7],"exposure_ev100":5.5,"preset":"none","bounce":true});
    let all = shots(&rt, "s", look);
    let alone = &shots(
        &rt,
        "s",
        json!({"frames":[5],"exposure_ev100":5.5,"preset":"none","bounce":true}),
    )[0];
    assert!(all[4].mean() < 0.2 * all[5].mean());
    let by = all[5].mean() / alone.mean();
    assert!((0.95..1.05).contains(&by), "{by}");
}

#[test]
fn exposure_can_change_in_a_clip() {
    let Some(rt) = runtime() else { return };
    room(&rt, "s", json!([{"room":"r","side":"front","count":2}]));
    let keyed = shots(
        &rt,
        "s",
        json!({"frames":[0,10,20],"exposure_ev100":[[0,10],[20,8]]}),
    );
    let fixed = &shots(&rt, "s", json!({"frames":[20],"exposure_ev100":8}))[0];
    assert!(keyed[0].mean() < keyed[1].mean() && keyed[1].mean() < keyed[2].mean());
    let by = keyed[2].mean() / fixed.mean();
    assert!((0.97..1.03).contains(&by), "{by}");
    for wrong in [json!([]), json!([[5, 8], [5, 9]]), json!([[0, 50]])] {
        let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[
            {"kind":"render","camera":"in","exposure_ev100":wrong}]}));
        let v = serde_json::to_value(&r).unwrap();
        assert!(v.to_string().contains("exposure_ev100"), "{v}");
        assert!(v["ok"] == false || v["outputs"][0]["ok"] == false, "{v}");
    }
}

#[test]
fn a_room_by_lamplight_is_neither_dark_nor_burnt_out() {
    let Some(rt) = runtime() else { return };
    room(&rt, "s", json!([{"room":"r","side":"front","count":2}]));
    let lamp = |lumens: f64| {
        let ops = json!([{"op":"light.point","id":"lamp","parent":"h","position":[2.5,2.2,2],
            "lumens":lumens,"kelvin":2700}]);
        apply(&rt, json!({"version":1,"scene":"s","ops":ops}));
    };
    let gone = json!([{"op":"light.delete","id":"sun"}]);
    apply(&rt, json!({"version":1,"scene":"s","ops":gone}));
    let mut evs = Vec::new();
    for (lumens, bounce) in [(800.0, true), (800.0, false), (3200.0, true)] {
        lamp(lumens);
        let more = json!({"preset":"none","ground":false,"bounce":bounce});
        let s = &shots(&rt, "s", more)[0];
        assert!(
            (0.05..0.5).contains(&s.mean()),
            "{lumens} {bounce} {}",
            s.mean()
        );
        let burnt = s.pixels.iter().filter(|p| **p > 0.9).count();
        assert!(burnt * 8 < s.pixels.len(), "{lumens} {bounce} {burnt}");
        evs.push(s.ev);
    }
    // Four times the light, two stops.
    assert!((evs[2] - evs[0] - 2.0).abs() < 0.4, "{evs:?}");
}
