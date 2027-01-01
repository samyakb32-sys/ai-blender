//! Lights, sun and materials that change over time, in pictures.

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

/// The answer to a render, and the mean colour of each of its pictures.
fn means(rt: &Runtime, scene: &str, ops: Value, more: Value) -> (Value, Vec<[f64; 3]>) {
    let mut out = json!({"kind":"render","camera":"cam","size":[W,W]});
    for (k, v) in more.as_object().unwrap() {
        out[k] = v.clone();
    }
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":[out]}));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    let o = v["outputs"][0].clone();
    assert_eq!(o["ok"], true, "{o}");
    let mean = |a: &Value| {
        let png = rt.artifact(a["id"].as_str().unwrap()).unwrap();
        let png = png.bytes.to_vec();
        let mut r = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let step = r.info().color_type.samples();
        let mut data = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut data).unwrap();
        let sum = data
            .chunks(step)
            .fold([0.0; 3], |s, c| [0, 1, 2].map(|i| s[i] + f64::from(c[i])));
        sum.map(|v| v / (W * W) as f64)
    };
    let all = o["artifacts"].as_array().unwrap().iter().map(mean);
    let all = all.collect();
    (o, all)
}

fn wall() -> Vec<Value> {
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[6,6,0.2]},
        {"op":"material.create","id":"m","base_color":[0.6,0.6,0.6,1],"roughness":1},
        {"op":"node.create","id":"wall","mesh":"b","material":"m"},
        {"op":"camera.look_at","id":"cam","eye":[0,0,6],"target":[0,0,0],"vertical_fov_deg":30}]);
    ops.as_array().unwrap().clone()
}

#[test]
fn a_lamp_goes_on_and_changes_its_colour() {
    let Some(rt) = runtime() else { return };
    let mut ops = wall();
    ops.extend([
        json!({"op":"light.point","id":"lamp","position":[0,0,3],"lumens":0}),
        json!({"op":"value.animate","id":"lamp","keys":{
            "lumens":[[0,0],[10,800]],"color":[[10,[1,1,1]],[20,[1,0,0]]]}}),
    ]);
    let more = json!({"preset":"none","frames":[0,5,10,20]});
    let (_, m) = means(&rt, "s", json!(ops), more.clone());
    assert!(m[0][0] < 5.0, "dark before: {m:?}");
    assert!(m[1][0] > 40.0 && m[2][0] > m[1][0] + 25.0, "{m:?}");
    assert!((m[2][0] - m[2][2]).abs() < 4.0, "white: {m:?}");
    assert!(m[3][0] > 100.0 && m[3][2] < 40.0, "red: {m:?}");
    // One picture alone is as bright as the same one among others.
    let (_, one) = means(&rt, "s", json!([]), json!({"preset":"none","frames":[5]}));
    assert!((one[0][0] - m[1][0]).abs() < 1.0, "{one:?} {m:?}");
    // Path-traced as well as by the fast way.
    let more = json!({"preset":"none","frames":[0,10],"quality":"high"});
    let (_, h) = means(&rt, "s", json!([]), more);
    assert!(h[0][0] < 5.0 && h[1][0] > 60.0, "{h:?}");
}

#[test]
fn a_material_changes_its_colour_and_begins_to_glow() {
    let Some(rt) = runtime() else { return };
    let mut ops = wall();
    ops.extend([
        json!({"op":"light.directional","id":"d","direction":[0,0,-1],"lux":3000}),
        json!({"op":"value.animate","id":"m","keys":{"base_color":[[0,[0.6,0,0]],[10,[0,0,0.6]]]}}),
    ]);
    let more = json!({"preset":"none","frames":[0,10]});
    let (_, m) = means(&rt, "s", json!(ops), more);
    assert!(m[0][0] > 60.0 && m[0][2] < 30.0, "{m:?}");
    assert!(m[1][2] > 60.0 && m[1][0] < 30.0, "{m:?}");
    let mut ops = wall();
    ops.extend([
        json!({"op":"material.update","id":"m","base_color":[0,0,0,1]}),
        json!({"op":"value.animate","id":"m","keys":{"emissive":[[0,0],[10,[0,1,0]]]}}),
    ]);
    let more = json!({"preset":"none","frames":[0,10]});
    let (_, m) = means(&rt, "g", json!(ops), more);
    assert!(m[0][1] < 60.0 && m[1][1] > m[0][1] + 60.0, "{m:?}");
}

#[test]
fn something_solid_fades_to_what_is_behind_it() {
    let Some(rt) = runtime() else { return };
    let mut ops = wall();
    ops.extend([
        json!({"op":"material.create","id":"black","base_color":[0,0,0,1],"roughness":1}),
        json!({"op":"node.create","id":"front","mesh":"b","material":"black","translation":[0,0,2]}),
        json!({"op":"light.directional","id":"d","direction":[0,0,-1],"lux":3000,"shadows":false}),
        json!({"op":"value.animate","id":"black","keys":{"opacity":[[0,1],[10,0]]}}),
    ]);
    let more = json!({"preset":"none","frames":[0,5,10]});
    let (_, m) = means(&rt, "s", json!(ops), more);
    assert!(
        m[1][0] > m[0][0] + 25.0 && m[2][0] > m[1][0] + 15.0,
        "{m:?}"
    );
}

#[test]
fn the_sun_sets_and_a_lamp_shows_at_night() {
    let Some(rt) = runtime() else { return };
    let mut ops = wall();
    ops.extend([
        json!({"op":"light.sun","id":"sun","elevation_deg":40,"azimuth_deg":20}),
        json!({"op":"value.animate","id":"sun","keys":{"elevation_deg":[[0,40],[60,-16]]}}),
        json!({"op":"light.point","id":"lamp","position":[0,0,3],"lumens":0}),
        json!({"op":"value.animate","id":"lamp","keys":{"lumens":[[60,0],[62,900]]}}),
    ]);
    let more = json!({"preset":"sky","frames":[0,40,48,60,62]});
    let (o, m) = means(&rt, "s", json!(ops), more);
    let light = |i: usize| m[i].iter().sum::<f64>();
    // Darker and darker, but dusk is still seen.
    assert!(
        light(0) > light(1) && light(1) > light(2) && light(2) > light(3),
        "{m:?}"
    );
    assert!(light(1) > 90.0 && light(3) < 20.0, "{m:?}");
    assert!(light(4) > 120.0, "the lamp lights the night: {m:?}");
    assert!(m[1][0] > m[1][2], "warm light when it is low: {m:?}");
    assert!(o["warnings"].is_null(), "{o}");
}

#[test]
fn a_black_picture_is_told_of_if_its_exposure_was_asked_for() {
    let Some(rt) = runtime() else { return };
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},{"op":"node.create","id":"n","mesh":"b"},
        {"op":"light.point","id":"l","position":[1,2,2],"lumens":800},
        {"op":"camera.look_at","id":"cam","eye":[2,2,3],"target":[0,0,0]}]);
    let told = |ev: f64| {
        let out = json!([{"kind":"render","camera":"cam","size":[64,64],"preset":"none","exposure_ev100":ev}]);
        let req = json!({"version":1,"scene":format!("e{ev}"),"ops":ops,"outputs":out});
        let v = serde_json::to_value(rt.apply_value(req)).unwrap();
        assert!(v["ok"].as_bool().unwrap(), "{v}");
        v["outputs"][0]["warnings"]
            .to_string()
            .contains("almost black")
    };
    assert!(told(14.0) && !told(3.0));
}
