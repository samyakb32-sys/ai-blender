//! Moon, stars and dusk in pictures.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

const W: usize = 160;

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

/// The brightness of the pixels of a look at the southern sky above a white floor.
fn sky(rt: &Runtime, scene: &str, lights: Value, look_up: f64) -> Vec<f64> {
    let mut ops = json!([
        {"op":"mesh.box","id":"b","size":[40,0.2,40]},
        {"op":"node.create","id":"floor","mesh":"b"},
        {"op":"camera.look_at","id":"cam","eye":[0,2,15],"target":[0,2.0 + look_up,-15],
         "vertical_fov_deg":30}]);
    let all = ops.as_array_mut().unwrap();
    all.extend(lights.as_array().unwrap().clone());
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":[
        {"kind":"render","camera":"cam","size":[W,W],"preset":"sky"}]}));
    brightness(rt, r)
}

fn brightness(rt: &Runtime, r: engine3d_protocol::Response) -> Vec<f64> {
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    let id = v["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    let png = rt.artifact(id).unwrap().bytes.to_vec();
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let step = r.info().color_type.samples();
    let mut data = vec![0; r.output_buffer_size().unwrap()];
    r.next_frame(&mut data).unwrap();
    let sum = |c: &[u8]| c[..3].iter().map(|v| f64::from(*v)).sum::<f64>() / 3.0;
    data.chunks(step).map(sum).collect()
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

/// Where the bright pixels have their middle across the picture, and how many there are.
fn disc(px: &[f64]) -> (f64, usize) {
    let on: Vec<usize> = (0..px.len()).filter(|i| px[*i] > 180.0).collect();
    let x = on.iter().map(|i| (i % W) as f64).sum::<f64>() / on.len().max(1) as f64;
    (x, on.len())
}

/// Straight ahead, half way up.
fn moon(more: Value) -> Value {
    let mut m =
        json!({"op":"light.moon","id":"moon","elevation_deg":30,"azimuth_deg":180,"size":12});
    for (k, v) in more.as_object().unwrap() {
        m[k] = v.clone();
    }
    json!([m])
}

const UP: f64 = 17.32;

#[test]
fn the_moon_stands_where_it_was_put_and_is_as_big_as_it_should_be() {
    let Some(rt) = runtime() else { return };
    let (x, full) = disc(&sky(&rt, "full", moon(json!({})), UP));
    assert!((x - W as f64 / 2.0).abs() < 2.0, "{x}");
    // 12 x 0.533 degrees of 30 in 160 pixels, on a flat picture.
    let r = 12.0 * 0.00465 / 15f64.to_radians().tan() * (W as f64 / 2.0);
    let whole = std::f64::consts::PI * r * r;
    assert!((full as f64 / whole - 1.0).abs() < 0.12, "{full} {whole}");
    // Half as wide, a quarter as big.
    let (_, small) = disc(&sky(&rt, "small", moon(json!({"size":6})), UP));
    assert!(
        (small as f64 / full as f64 - 0.25).abs() < 0.06,
        "{small} {full}"
    );
    let (x, _) = disc(&sky(&rt, "east", moon(json!({"azimuth_deg":175})), UP));
    assert!(x > W as f64 / 2.0 + 10.0, "+X is to the right: {x}");
}

#[test]
fn a_part_of_the_moon_is_lit_on_the_side_asked_for() {
    let Some(rt) = runtime() else { return };
    let (_, full) = disc(&sky(&rt, "full", moon(json!({})), UP));
    let (right, half) = disc(&sky(&rt, "right", moon(json!({"lit":0.5})), UP));
    let (left, _) = disc(&sky(&rt, "left", moon(json!({"lit":-0.5})), UP));
    let share = half as f64 / full as f64;
    assert!((0.35..0.6).contains(&share), "{share}");
    assert!(right > 83.0 && left < 77.0, "{left} {right}");
    let (_, thin) = disc(&sky(&rt, "thin", moon(json!({"lit":0.1})), UP));
    assert!(thin * 4 < full, "{thin} {full}");
}

#[test]
fn stars_come_out_when_the_sun_is_far_down() {
    let Some(rt) = runtime() else { return };
    let sun = |up: f64| json!([{"op":"light.sun","id":"s","elevation_deg":up,"azimuth_deg":0}]);
    // Points that stand out from what is beside them.
    let points = |px: &[f64]| {
        let lone = |i: &usize| px[*i] > px[*i - 2].max(px[*i + 2]) + 25.0;
        (2..px.len() - 2).filter(lone).count()
    };
    let night = sky(&rt, "night", sun(-16.0), UP);
    let dusk = sky(&rt, "dusk", sun(-3.0), UP);
    let day = sky(&rt, "day", sun(30.0), UP);
    assert!(points(&night) > 15, "{}", points(&night));
    assert_eq!(points(&dusk) + points(&day), 0);
    assert!(mean(&night) < 40.0, "{}", mean(&night));
}

#[test]
fn the_later_the_darker_and_moonlight_helps() {
    let Some(rt) = runtime() else { return };
    // Straight at the floor.
    let floor = |name: &str, lights: Value| mean(&sky(&rt, name, lights, -6.0)[W * W / 2..]);
    let sun = |up: f64| json!([{"op":"light.sun","id":"s","elevation_deg":up,"azimuth_deg":0}]);
    let day = floor("a", sun(40.0));
    let dusk = floor("b", sun(-6.0));
    let night = floor("c", sun(-15.0));
    let moonlit = floor("d", moon(json!({"elevation_deg":60,"azimuth_deg":20})));
    assert!(
        day > dusk + 20.0 && dusk > night + 20.0,
        "{day} {dusk} {night}"
    );
    assert!(
        moonlit > night + 20.0 && moonlit < day - 20.0,
        "{night} {moonlit} {day}"
    );
    // Below the horizon it gives none.
    let set = floor("e", moon(json!({"elevation_deg":-5})));
    assert!(set < 25.0, "{set}");
}

#[test]
fn a_mirror_shows_the_moon_behind_the_camera() {
    let Some(rt) = runtime() else { return };
    let seen = |scene: &str, azimuth: f64, size: f64| {
        let ops = json!([
            {"op":"mesh.box","id":"b","size":[size,size,0.1]},
            {"op":"material.create","id":"m","base_color":[1,1,1,1],"metallic":1,"roughness":0},
            {"op":"node.create","id":"mirror","mesh":"b","material":"m","translation":[0,2,-5]},
            {"op":"light.moon","id":"moon","elevation_deg":8,"azimuth_deg":azimuth,"size":5},
            {"op":"camera.look_at","id":"cam","eye":[0,2,5],"target":[0,3.4,-5],
             "vertical_fov_deg":30}]);
        let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":[
            {"kind":"render","camera":"cam","size":[W,W],"preset":"sky","quality":"high"}]}));
        disc(&brightness(&rt, r))
    };
    let (at, whole) = seen("a", 180.0, 0.1);
    let (mirrored, seen) = seen("b", 0.0, 20.0);
    assert!(whole > 60, "{whole}");
    assert!((at - mirrored).abs() < 2.0, "{at} {mirrored}");
    assert!(
        (seen as f64 / whole as f64 - 1.0).abs() < 0.35,
        "{seen} {whole}"
    );
}
