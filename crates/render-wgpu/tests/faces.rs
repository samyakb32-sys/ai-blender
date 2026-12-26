//! One object whose faces have materials of their own.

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

/// A ball, red above and green below, that shines by itself or not.
fn ball(shines: bool, split: bool) -> Value {
    let mat = |id: &str, c: [f64; 3]| match shines {
        true => json!({"op":"material.create","id":id,"base_color":[0,0,0,1],"emissive":c}),
        false => json!({"op":"material.create","id":id,"base_color":[0.5,0.5,0.5,1]}),
    };
    let by = match split {
        true => json!({"cap":"red"}),
        false => json!({}),
    };
    json!([
        {"op":"mesh.sphere","id":"s","radius":1,"segments":24,"rings":12},
        {"op":"mesh.modify","id":"m","source":"s","steps":[
            {"kind":"cut","keep":"both","at":0},{"kind":"tag","faces":{"where":"p.y"},"name":"cap"}]},
        mat("red", [1.0, 0.0, 0.0]), mat("green", [0.0, 1.0, 0.0]),
        {"op":"node.create","id":"ball","mesh":"m","material":"green","materials":by},
        {"op":"light.directional","id":"sun","direction":[-1,-1,-2],"lux":3000},
        {"op":"camera.look_at","id":"cam","eye":[0,0,6],"target":[0,0,0],"vertical_fov_deg":24}])
}

#[test]
fn each_part_has_its_colour_and_it_is_one_object() {
    let Some(rt) = runtime() else { return };
    for (scene, more) in [("a", json!({})), ("b", json!({"quality":"high"}))] {
        let (o, p) = picture(&rt, scene, ball(true, true), more);
        let at = |x: usize, y: usize| p[y * W + x];
        let (up, down) = (at(W / 2, W / 4), at(W / 2, 3 * W / 4));
        assert!(up[0] > 100 && up[1] < 60, "{scene}: {up:?}");
        assert!(down[1] > 100 && down[0] < 60, "{scene}: {down:?}");
        let seen = o["artifacts"][0]["objects"].as_array().unwrap();
        assert_eq!(seen.len(), 1, "{o}");
        assert_eq!(seen[0]["node"], "ball", "{o}");
        let n = seen[0]["visible_pixels"].as_u64().unwrap() as f64;
        let share = n / (W * W) as f64;
        assert!((0.4..0.75).contains(&share), "{share}");
    }
}

#[test]
fn no_seam_shows_where_two_like_materials_meet() {
    let Some(rt) = runtime() else { return };
    let (_, one) = picture(&rt, "one", ball(false, false), json!({}));
    let (_, two) = picture(&rt, "two", ball(false, true), json!({}));
    let far = |(a, b): (&[u8; 3], &[u8; 3])| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap();
    let most = one.iter().zip(&two).map(far).max().unwrap();
    assert!(most <= 2, "{most}");
}

#[test]
fn glass_and_solid_faces_on_one_object() {
    let Some(rt) = runtime() else { return };
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"mesh.plane","id":"p","size":[9,9]},
        {"op":"material.create","id":"glow","base_color":[0,0,0,1],"emissive":[0,0,1]},
        {"op":"material.create","id":"clear","base_color":[1,1,1,0],"alpha_blend":true},
        {"op":"material.create","id":"red","base_color":[0,0,0,1],"emissive":[1,0,0]},
        {"op":"node.create","id":"back","mesh":"p","material":"glow","translation":[0,0,-3],"rotation_euler_deg":[90,0,0]},
        {"op":"node.create","id":"case","mesh":"b","material":"red","materials":{"front":"clear","back":"clear"},"scale":[2,2,1]},
        {"op":"camera.look_at","id":"cam","eye":[0,0,6],"target":[0,0,0],"vertical_fov_deg":24}]);
    let (_, p) = picture(&rt, "s", ops, json!({}));
    // Straight through the middle; the walls are red.
    let mid = p[W / 2 * W + W / 2];
    assert!(mid[2] > 100 && mid[0] < 60, "{mid:?}");
    assert!(p.iter().any(|c| c[0] > 100 && c[2] < 60));
}

/// Neon in two colours: each part has a halo of its own colour, whatever is drawn first.
#[test]
fn every_material_of_an_object_glows_in_its_own_colour() {
    let Some(rt) = runtime() else { return };
    let ops = json!([
        {"op":"drawing.create","id":"neon","glow":6,"shake":0,"line_width":0.06,"strokes":[
            {"points":[[-0.6,-0.5],[-0.6,0.5]],"color":[1,0.05,0.05]},
            {"points":[[0.6,-0.5],[0.6,0.5]],"color":[0.05,0.1,1]}]},
        {"op":"camera.look_at","id":"cam","eye":[0,0,4],"target":[0,0,0],"vertical_fov_deg":30}]);
    let (_, px) = picture(&rt, "neon", ops, json!({"background":[0,0,0],"glow":true}));
    // Just outside each line.
    let at = |x: f64| {
        let k = (W as f64 / 2.0) * (1.0 + x / (4.0 * 15f64.to_radians().tan()));
        px[W / 2 * W + k as usize].map(i32::from)
    };
    let (red, blue) = (at(-0.7), at(0.7));
    assert!(red[0] > red[2] + 30, "{red:?}");
    assert!(blue[2] > blue[0] + 30, "{blue:?}");
}

/// A line that has not been drawn, and one that is wiped away, leave nothing.
#[test]
fn a_drawing_shows_what_is_drawn_so_far() {
    let Some(rt) = runtime() else { return };
    let mut ops = json!([
        {"op":"drawing.create","id":"d","glow":0.8,"shake":0,"line_width":0.1,"from":0,"to":20,"strokes":[
            {"points":[[-1,0],[1,0]],"color":[1,1,1],"erase":30}]},
        {"op":"camera.look_at","id":"cam","eye":[0,0,4],"target":[0,0,0],"vertical_fov_deg":30}]);
    for (frame, left, right) in [
        (0, false, false),
        (10, true, false),
        (20, true, true),
        (36, false, true),
        (42, false, false),
    ] {
        let look = json!({"background":[0,0,0],"frames":[frame]});
        let (_, px) = picture(&rt, "wipe", ops, look);
        ops = json!([]);
        let lit = |x: usize| px[W / 2 * W + x][0] > 100;
        assert_eq!((lit(W / 4), lit(W * 3 / 4)), (left, right), "{frame}");
    }
}
