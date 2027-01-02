//! Quick pictures that need no graphics driver.

use engine3d_protocol::{OutputResult, Request, Response};
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(ops: Value, render: Value) -> Response {
    let mut render = render;
    render["kind"] = json!("render");
    render["inline"] = json!(true);
    if render.get("quality").is_none() {
        render["quality"] = json!("draft");
    }
    let request = json!({"version": 1, "scene": "s", "ops": ops, "outputs": [render]});
    let request: Request = serde_json::from_value(request).unwrap();
    Runtime::new(Config::default()).apply(request)
}

fn picture(out: &OutputResult, k: usize) -> (u32, usize, Vec<u8>) {
    use base64::Engine;
    let data = out.artifacts[k].data_base64.as_ref().unwrap();
    let png = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap();
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut px = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut px).unwrap();
    (info.width, info.color_type.samples(), px)
}

fn at((w, n, px): &(u32, usize, Vec<u8>), x: usize, y: usize) -> &[u8] {
    &px[(y * *w as usize + x) * n..][..*n]
}

fn balls() -> Value {
    json!([
        {"op": "material.create", "id": "red", "base_color": [0.8, 0.02, 0.02, 1]},
        {"op": "material.create", "id": "blue", "base_color": [0.02, 0.05, 0.8, 1]},
        {"op": "mesh.sphere", "id": "ball", "radius": 0.5},
        {"op": "node.create", "id": "a", "mesh": "ball", "material": "red", "translation": [0, 0.5, 0]},
        {"op": "node.create", "id": "b", "mesh": "ball", "material": "blue", "translation": [0.4, 0.5, -1.5]},
        {"op": "camera.look_at", "id": "cam", "eye": [0, 0.5, 4], "target": [0, 0.5, 0], "vertical_fov_deg": 40}
    ])
}

#[test]
fn shows_what_is_in_front_without_a_renderer() {
    let r = run(balls(), json!({"camera": "cam", "size": [200, 200]}));
    let out = &r.outputs[0];
    assert!(out.ok, "{:?}", out.error);
    assert_eq!(out.render.as_ref().unwrap().adapter, "processor");
    let p = picture(out, 0);
    let (middle, side) = (at(&p, 100, 100), at(&p, 138, 100));
    assert!(middle[0] > 90 && middle[2] < 90, "red in front {middle:?}");
    assert!(side[2] > 90 && side[0] < 90, "blue beside it {side:?}");
    // As many pixels as the outline of the ball has.
    let seen = &out.artifacts[0].objects;
    assert_eq!(
        (seen.len(), seen[0].node.as_str(), seen[0].object_id),
        (2, "a", 1)
    );
    let scale = 200.0 / (2.0 * 20f64.to_radians().tan());
    let radius = scale * 0.5 / (16.0f64 - 0.25).sqrt();
    let area = std::f64::consts::PI * radius * radius;
    let n = seen[0].visible_pixels as f64;
    assert!((n / area - 1.0).abs() < 0.02, "{n} pixels, {area} expected");
    assert!(seen[1].visible_pixels > 100);
    assert!(!seen[0].clipped);
}

#[test]
fn every_size_and_time_gives_the_same_bytes_again() {
    let one = json!({"camera": "cam", "size": [131, 77], "ground": true});
    let (a, b) = (run(balls(), one.clone()), run(balls(), one));
    assert_eq!(a.outputs[0].artifacts[0].id, b.outputs[0].artifacts[0].id);
}

#[test]
fn shadows_fall_on_the_floor_and_see_through_pictures_keep_them() {
    let ops = json!([
        {"op": "mesh.box", "id": "box", "size": [1, 1, 1]},
        {"op": "node.create", "id": "a", "mesh": "box", "translation": [0, 1.5, 0]},
        {"op": "light.directional", "id": "sun", "direction": [0, -1, 0.001], "lux": 50000},
        {"op": "camera.look_at", "id": "cam", "eye": [0, 3, 8], "target": [0, 0.7, 0]}
    ]);
    let r = run(
        ops.clone(),
        json!({"camera": "cam", "size": [160, 160], "ground": true}),
    );
    let p = picture(&r.outputs[0], 0);
    let bright = |x: usize, y: usize| i32::from(at(&p, x, y)[1]);
    // Under the box, and as near to the viewer beside it.
    let low = (80..159).min_by_key(|y| bright(80, *y)).unwrap();
    assert!(bright(80, low) + 30 < bright(20, low), "{low}");
    let r = run(
        ops,
        json!({"camera": "cam", "size": [160, 160], "ground": true, "transparent": true}),
    );
    let p = picture(&r.outputs[0], 0);
    assert_eq!((p.1, at(&p, 2, 2)[3]), (4, 0));
    let shadow = at(&p, 80, low)[3];
    assert!((40..200).contains(&shadow), "{shadow}");
}

#[test]
fn glass_shows_what_is_behind() {
    let mut ops = balls();
    let more = [
        json!({"op": "material.create", "id": "glass", "base_color": [1, 1, 1, 1], "transmission": 1, "roughness": 0}),
        json!({"op": "mesh.box", "id": "pane", "size": [3, 3, 0.02]}),
        json!({"op": "node.create", "id": "w", "mesh": "pane", "material": "glass", "translation": [0, 0.5, 2]}),
    ];
    ops.as_array_mut().unwrap().extend(more);
    let r = run(ops, json!({"camera": "cam", "size": [200, 200]}));
    let p = picture(&r.outputs[0], 0);
    let middle = at(&p, 100, 100);
    assert!(middle[0] > middle[2] + 40, "{middle:?}");
    let a = &r.outputs[0].artifacts[0].objects[0];
    assert!(
        a.visible_pixels == 0 && a.pixels_through_glass > 1000,
        "{a:?}"
    );
}

#[test]
fn things_around_and_behind_the_camera_are_cut_off() {
    // Inside a room, whose walls go on behind the viewer.
    let ops = json!([
        {"op": "mesh.box", "id": "room", "size": [4, 3, 6]},
        {"op": "material.create", "id": "wall", "base_color": [0.9, 0.9, 0.1, 1], "double_sided": true},
        {"op": "node.create", "id": "r", "mesh": "room", "material": "wall"},
        {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 2], "target": [0, 0, 0]}
    ]);
    let r = run(ops, json!({"camera": "cam", "size": [90, 60]}));
    let seen = &r.outputs[0].artifacts[0].objects[0];
    assert_eq!(seen.visible_pixels, 90 * 60);
    assert!(seen.clipped);
}

#[test]
fn says_what_it_leaves_out_and_refuses_other_passes() {
    let mut ops = balls();
    let lamp = json!({"op": "light.point", "id": "l", "position": [0, 2, 0], "lumens": 800});
    ops.as_array_mut().unwrap().push(lamp);
    let r = run(
        ops.clone(),
        json!({"camera": "cam", "size": [32, 32], "grade": "noir"}),
    );
    let told = r.outputs[0].warnings.join(" ");
    assert!(told.contains("lamps") && told.contains("grading"), "{told}");
    let r = run(ops, json!({"camera": "cam", "passes": ["color", "depth"]}));
    let e = r.outputs[0].error.as_ref().unwrap();
    assert!(e.path.as_deref().unwrap().ends_with("/passes/1"), "{e:?}");
}

#[test]
fn a_moving_scene_as_a_gif() {
    let mut ops = balls();
    let keys = json!({"op": "track.set", "node": "a", "path": "translation", "keys": [[0, [0, 0.5, 0]], [30, [0, 2.5, 0]]]});
    ops.as_array_mut().unwrap().push(keys);
    let r = run(
        ops,
        json!({"camera": "cam", "size": [64, 64], "gif": {"from": 0, "to": 30, "step": 10}}),
    );
    let out = &r.outputs[0];
    assert!(out.ok, "{:?} {:?}", out.error, r.error);
    assert_eq!(out.artifacts[0].mime, "image/gif");
}

#[test]
fn a_scene_without_a_camera_is_seen_whole() {
    let req = json!({"version": 1, "ops": [
        {"op": "part.create", "id": "view", "steps": [{"add": "box", "size": [3, 1, 1]}]}],
        "outputs": [{"kind": "render", "quality": "draft", "size": [120, 60]}]});
    let r = serde_json::to_value(Runtime::new(Config::default()).apply_value(req)).unwrap();
    let a = &r["outputs"][0]["artifacts"][0];
    assert_eq!(a["camera"], "view_", "{r}");
    let b: Vec<f64> = serde_json::from_value(a["objects"][0]["projected_bounds"].clone()).unwrap();
    assert!(b[0] > 1.0 && b[2] < 119.0 && b[2] - b[0] > 60.0, "{b:?}");

    let empty = json!({"version": 1, "ops": [],
        "outputs": [{"kind": "render", "quality": "draft"}]});
    let r = serde_json::to_value(Runtime::new(Config::default()).apply_value(empty)).unwrap();
    assert_eq!(r["outputs"][0]["error"]["path"], "/outputs/0/camera", "{r}");
}
