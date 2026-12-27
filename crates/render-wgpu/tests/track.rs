//! `camera.track`: films made here with known cameras, and the camera found again from their
//! pictures alone.

use base64::Engine;
use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

const SIZE: [usize; 2] = [400, 224];
const FRAMES: usize = 48;

fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("track")
        .join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `None` without a GPU.
fn runtime(name: &str) -> Option<Runtime> {
    let renderer = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = renderer.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    let config = Config {
        asset_root: Some(folder(name)),
        ..Config::default()
    };
    Some(Runtime::new(config).with_renderer(renderer))
}

fn apply(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

/// A yard with a wall and things in it.
fn yard() -> Vec<Value> {
    let mut ops = vec![
        json!({"op":"light.sun","id":"sun","elevation_deg":50,"azimuth_deg":40,"shadows":true}),
        json!({"op":"mesh.plane","id":"floor_m","size":[14,14]}),
        json!({"op":"material.nodes","id":"stone","mesh":"floor_m","size":1024,
            "base_color":"mix(#3a3530, #c0b49a, smoothstep(0.35, 0.65, noise(uv * 60, 4)))"}),
        json!({"op":"node.create","id":"floor","mesh":"floor_m","material":"stone"}),
        json!({"op":"mesh.box","id":"wall_m","size":[9,3,0.3]}),
        json!({"op":"material.nodes","id":"plaster","mesh":"wall_m","size":1024,
            "base_color":"mix(#7a4a2a, #d8c49c, smoothstep(0.35, 0.65, noise(p * 5, 4)))"}),
        json!({"op":"node.create","id":"wall","mesh":"wall_m","material":"plaster","translation":[0,1.5,-3]}),
    ];
    for (i, at) in [[-1.4, 0.3, -1.0], [1.3, 0.3, -0.4], [0.2, 0.3, -1.9]]
        .iter()
        .enumerate()
    {
        let (mesh, node) = (format!("crate_m{i}"), format!("crate{i}"));
        ops.push(json!({"op":"mesh.box","id":mesh,"size":[0.6,0.6,0.6]}));
        ops.push(
            json!({"op":"node.create","id":node,"mesh":mesh,"material":"plaster","translation":at}),
        );
    }
    ops
}

/// Eye and target in each picture.
type Way = Vec<([f64; 3], [f64; 3])>;

fn camera(way: &Way) -> Vec<Value> {
    let keys: Vec<Value> = way
        .iter()
        .enumerate()
        .map(|(i, (e, t))| json!({"frame":i,"eye":e,"target":t}))
        .collect();
    vec![
        json!({"op":"camera.look_at","id":"real","eye":way[0].0,"target":way[0].1,"vertical_fov_deg":46}),
        json!({"op":"camera.move","camera":"real","keys":keys,"linear":true}),
    ]
}

fn view(camera: &str, frames: Value) -> Value {
    json!({"kind":"render","camera":camera,"size":SIZE,"inline":true,"preset":"sky","frames":frames})
}

fn files(v: &Value, i: usize) -> Vec<Vec<u8>> {
    let all = v["outputs"][i]["artifacts"].as_array();
    let all = all.unwrap_or_else(|| panic!("{v}"));
    let data = |a: &Value| {
        base64::engine::general_purpose::STANDARD
            .decode(a["data_base64"].as_str().unwrap())
            .unwrap()
    };
    all.iter().map(data).collect()
}

/// Films the yard into the runtime's asset root.
fn film(rt: &Runtime, name: &str, way: &Way) -> Vec<Vec<u8>> {
    let mut ops = yard();
    ops.extend(camera(way));
    let frames: Vec<usize> = (0..way.len()).collect();
    let v = apply(rt, json!(ops), json!([view("real", json!(frames))]));
    let all = files(&v, 0);
    for (i, png) in all.iter().enumerate() {
        // Without zeros in front: 10 comes after 9 all the same.
        std::fs::write(folder(name).join(format!("clip{i}.png")), png).unwrap();
    }
    all
}

fn pixels(png: &[u8]) -> Vec<f64> {
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut data = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut data).unwrap();
    data.truncate(info.buffer_size());
    data.into_iter().map(f64::from).collect()
}

fn apart(a: &[u8], b: &[u8]) -> f64 {
    let (a, b) = (pixels(a), pixels(b));
    assert_eq!(a.len(), b.len());
    let sum: f64 = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).sum();
    sum / a.len() as f64
}

/// Where a place is seen, as a share of the picture from its top left corner.
fn seen(p: [f64; 3], (eye, target): ([f64; 3], [f64; 3])) -> [f64; 2] {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |a: [f64; 3]| a.map(|v| v / dot(a, a).sqrt());
    let z = unit(sub(eye, target));
    let x = unit([z[2], 0.0, -z[0]]);
    let y = [
        z[1] * x[2] - z[2] * x[1],
        z[2] * x[0] - z[0] * x[2],
        z[0] * x[1] - z[1] * x[0],
    ];
    let d = sub(p, eye);
    let f = 1.0 / (23f64.to_radians().tan() * -dot(d, z));
    let wide = SIZE[0] as f64 / SIZE[1] as f64;
    [0.5 + dot(d, x) * f / wide / 2.0, 0.5 - dot(d, y) * f / 2.0]
}

fn on_foot() -> Way {
    (0..FRAMES)
        .map(|f| {
            let u = f as f64 / (FRAMES - 1) as f64;
            let shake = |a: f64, b: f64| (f as f64 * a + b).sin() * 0.02;
            (
                [
                    -1.2 + 2.2 * u + shake(0.5, 0.0),
                    1.6 + shake(0.4, 1.0),
                    4.4 - 0.8 * u,
                ],
                [0.1 * u + shake(0.3, 2.0), 0.5 + shake(0.45, 3.0), -0.6],
            )
        })
        .collect()
}

fn clip(rt: &Runtime, op: Value) -> Value {
    let texture = json!({"op":"texture.create","id":"clip","frames":["clip*.png"],"fps":30});
    // The second time it is there already.
    let v = apply(rt, json!([texture, op]), json!([]));
    if v["error"]["code"] == json!("DUPLICATE_ID") {
        return apply(rt, json!([op]), json!([]));
    }
    v
}

fn corners(at: ([f64; 3], [f64; 3])) -> [[f64; 2]; 4] {
    [
        [-0.8, 0.0, 0.6],
        [0.8, 0.0, 0.6],
        [0.8, 0.0, -0.6],
        [-0.8, 0.0, -0.6],
    ]
    .map(|p| seen(p, at))
}

#[test]
fn what_the_found_camera_sees_is_the_film() {
    let Some(rt) = runtime("walk") else { return };
    let way = on_foot();
    let real = film(&rt, "walk", &way);
    // Where things are is known from four places on the floor, in a later picture.
    let k = 20;
    let v = clip(
        &rt,
        json!({"op":"camera.track","id":"found","texture":"clip","frame":k,
            "rect":{"corners":corners(way[k]),"size":[1.6,1.2]},
            "marks":{"there":seen([1.0, 0.0, 1.0], way[k]), "on_wall":seen([0.0, 1.8, -2.85], way[k])}}),
    );
    assert_eq!(v["ok"], json!(true), "{v}");
    assert_eq!(v["warnings"], json!([]), "{v}");
    let frames = json!([0, 11, 30, FRAMES - 1]);
    let v = apply(
        &rt,
        json!([]),
        json!([view("found", frames), {"kind":"inspect","nodes":["there","on_wall"]}]),
    );
    let found = files(&v, 0);
    for (k, png) in [0, 11, 30, FRAMES - 1].into_iter().zip(&found) {
        let next = if k == 0 { 1 } else { k - 1 };
        let (off, step) = (apart(png, &real[k]), apart(&real[next], &real[k]));
        println!("picture {k}: {off:.2}, the next one {step:.2}");
        assert!(off < step * 0.35, "picture {k}: {off} against {step}");
    }
    let nodes = v["outputs"][1]["inspect"]["nodes"].as_array().unwrap();
    let place = |id: &str| -> Vec<f64> {
        let n = nodes.iter().find(|n| n["id"] == json!(id)).unwrap();
        let at = &n["world_translation"];
        (0..3).map(|i| at[i].as_f64().unwrap()).collect()
    };
    let (there, wall) = (place("there"), place("on_wall"));
    println!("{there:?} {wall:?}");
    // Something that hangs on a mark is seen, and marks move when the camera is found anew.
    let ops = json!([
        {"op":"mesh.sphere","id":"ball_m","radius":0.4},
        {"op":"node.create","id":"ball","mesh":"ball_m","parent":"there"}]);
    let v = apply(&rt, ops, json!([view("found", json!([0]))]));
    assert!(apart(&files(&v, 0)[0], &found[0]) > 1.0);
    // The film's floor does not go down with something that reaches below it.
    let floor = |ops: Value| {
        let mut out = view("found", json!([0]));
        out["ground"] = json!(true);
        let v = apply(&rt, ops, json!([out]));
        files(&v, 0)[0].clone()
    };
    let bare = floor(json!([
        {"op":"node.update","id":"floor","visible":false},
        {"op":"node.update","id":"ball","translation":[0,0.4,0]}]));
    let deep = floor(json!([
        {"op":"node.create","id":"deep","mesh":"ball_m","translation":[0.5,-3,0]}]));
    let off = apart(&bare, &deep);
    assert!(off < 0.5, "{off}");
    let v = clip(
        &rt,
        json!({"op":"camera.track","id":"found","texture":"clip","marks":{"there":[0.5,0.9]}}),
    );
    assert_eq!(v["updated"], json!(["found", "there"]), "{v}");
    assert!((there[0] - 1.0).hypot(there[2] - 1.0) < 0.02 && there[1] == 0.0);
    assert!((wall[1] - 1.8).hypot(wall[0]).hypot(wall[2] + 2.85) < 0.06);

    // The sun from a stick a metre high and its shadow; and a mark behind which things are seen.
    let lights = |id: &str| -> Vec<f64> {
        let v = apply(&rt, json!([]), json!([{"kind":"inspect","nodes":[id]}]));
        let all = v["outputs"][0]["inspect"]["lights"].as_array().unwrap();
        assert_eq!((all.len(), &all[0]["id"]), (1, &json!(id)), "{v}");
        let d = &all[0]["direction"];
        (0..3).map(|i| d[i].as_f64().unwrap()).collect()
    };
    let d = lights("sun");
    let tip = [1.0 - d[0] / d[1], 0.0, 1.0 - d[2] / d[1]];
    let op = json!({"op":"camera.track","id":"found","texture":"clip","frame":k,
        "rect":{"corners":corners(way[k]),"size":[1.6,1.2]},
        "marks":{"behind":seen([1.3, 0.3, -0.1], way[k])},"marks_on":"floor",
        "sun":{"id":"film_sun","foot":seen([1.0, 0.0, 1.0], way[k]),
            "top":seen([1.0, 1.0, 1.0], way[k]),"tip":seen(tip, way[k])}});
    let v = clip(&rt, op.clone());
    assert_eq!(v["ok"], json!(true), "{v}");
    let made = lights("film_sun");
    let same: f64 = d.iter().zip(&made).map(|(a, b)| a * b).sum();
    println!(
        "the sun is {:.2} degrees off",
        same.min(1.0).acos().to_degrees()
    );
    assert!(same > 0.9995, "{d:?} {made:?}");
    let v = apply(
        &rt,
        json!([]),
        json!([{"kind":"inspect","nodes":["behind"]}]),
    );
    let y = &v["outputs"][0]["inspect"]["nodes"][0]["world_translation"][1];
    assert_eq!(y.as_f64(), Some(0.0), "{v}");
    // A shadow towards the camera's sky is none.
    let mut wrong = op;
    wrong["sun"]["tip"] = json!([0.5, 0.01]);
    let v = clip(&rt, wrong);
    assert_eq!(v["error"]["path"], json!("/ops/0/sun/tip"), "{v}");
}

#[test]
fn the_floor_and_the_lens_are_found_without_help() {
    let Some(rt) = runtime("alone") else { return };
    let way = on_foot();
    film(&rt, "alone", &way);
    let v = clip(
        &rt,
        json!({"op":"camera.track","id":"found","texture":"clip","height":way[0].0[1],
            "marks":{"a":seen([0.0, 0.0, 0.0], way[0]), "b":seen([1.0, 0.0, 1.0], way[0])}}),
    );
    assert_eq!(
        (&v["ok"], &v["warnings"]),
        (&json!(true), &json!([])),
        "{v}"
    );
    let note = v["notes"][0].as_str().unwrap();
    assert!(
        note.contains("vertical_fov_deg 4") && note.contains("lie flat"),
        "{note}"
    );
    let v = apply(
        &rt,
        json!([]),
        json!([{"kind":"inspect"}, {"kind":"inspect","nodes":["a","b"]}]),
    );
    let inspect = &v["outputs"][0]["inspect"];
    let cams = inspect["cameras"].as_array().unwrap();
    let cam = cams.iter().find(|c| c["id"] == json!("found")).unwrap();
    let fov = cam["vertical_fov_deg"].as_f64().unwrap();
    assert!((fov - 46.0).abs() < 0.7, "{fov}");
    let inspect = &v["outputs"][1]["inspect"];
    // Lengths come from the height.
    let at = |id: &str, i: usize| {
        let nodes = inspect["nodes"].as_array().unwrap();
        let n = nodes.iter().find(|n| n["id"] == json!(id)).unwrap();
        n["world_translation"][i].as_f64().unwrap()
    };
    let far = (at("a", 0) - at("b", 0)).hypot(at("a", 2) - at("b", 2));
    assert!((far - 2f64.sqrt()).abs() < 0.03, "{far}");
    assert_eq!(at("a", 1), 0.0);
}

#[test]
fn a_camera_on_a_tripod_and_a_photo_are_found_too() {
    let Some(rt) = runtime("turns") else { return };
    let way: Way = (0..FRAMES)
        .map(|f| {
            let a = (f as f64 / (FRAMES - 1) as f64 - 0.5) * 0.7;
            (
                [0.3, 1.5, 4.0],
                [0.3 + a.sin() * 5.0, 0.6, 4.0 - a.cos() * 5.0],
            )
        })
        .collect();
    let real = film(&rt, "turns", &way);
    let v = clip(
        &rt,
        json!({"op":"camera.track","id":"found","texture":"clip"}),
    );
    assert_eq!(v["ok"], json!(true), "{v}");
    // Turning about shows what is up: it looks down by as much as it does.
    assert_eq!(v["warnings"], json!([]), "{v}");
    let v = apply(&rt, json!([]), json!([{"kind":"inspect"}]));
    let cams = v["outputs"][0]["inspect"]["cameras"].as_array().unwrap();
    let cam = cams.iter().find(|c| c["id"] == json!("found")).unwrap();
    let up = cam["up"][2].as_f64().unwrap().asin().to_degrees();
    let real_up = (0.9f64 / 5.0).atan().to_degrees();
    println!("looks down by {:.2}, really {real_up:.2}", -up);
    assert!((-up - real_up).abs() < 0.6);
    let k = FRAMES / 2;
    let hint = json!({"corners":corners(way[k]),"size":[1.6,1.2]});
    let v = clip(
        &rt,
        json!({"op":"camera.track","id":"found","texture":"clip","frame":k,"rect":hint}),
    );
    assert_eq!((&v["error"], &v["ok"]), (&Value::Null, &json!(true)), "{v}");
    assert!(
        v["notes"][0].as_str().unwrap().contains("only turns"),
        "{v}"
    );
    let frames = json!([0, FRAMES - 1]);
    let v = apply(&rt, json!([]), json!([view("found", frames)]));
    for (k, png) in [0, FRAMES - 1].into_iter().zip(&files(&v, 0)) {
        let next = if k == 0 { 1 } else { k - 1 };
        let (off, step) = (apart(png, &real[k]), apart(&real[next], &real[k]));
        println!("turning, picture {k}: {off:.2}, the next one {step:.2}");
        assert!(off < step * 0.5, "picture {k}: {off} against {step}");
    }

    // One picture alone shows neither what is up nor the lens; the rectangle shows both.
    let ops = json!([
        {"op":"texture.create","id":"alone","path":"clip0.png"},
        {"op":"camera.track","id":"guess","texture":"alone"}]);
    let v = apply(&rt, ops, json!([]));
    let warning = v["warnings"][0].as_str().unwrap();
    assert!(warning.contains("horizon"), "{warning}");
    let hint = json!({"corners":corners(way[0]),"size":[1.6,1.2]});
    let ops = json!([
        {"op":"texture.create","id":"photo","path":"clip0.png"},
        {"op":"camera.track","id":"snap","texture":"photo","rect":hint}]);
    let v = apply(&rt, ops, json!([view("snap", json!([0]))]));
    assert_eq!(
        (&v["error"], &v["warnings"]),
        (&Value::Null, &json!([])),
        "{v}"
    );
    let off = apart(&files(&v, 0)[0], &real[0]);
    println!("photo: {off:.2}");
    assert!(off < 3.0, "{off}");
}

#[test]
fn what_makes_no_sense_is_said() {
    let Some(rt) = runtime("wrong") else { return };
    let way: Way = on_foot().into_iter().take(4).collect();
    let all = film(&rt, "wrong", &way);
    // A cut: the last picture shows something else.
    let mut ops = yard();
    ops.truncate(1);
    ops.push(json!({"op":"camera.look_at","id":"up","eye":[0,1,0],"target":[0,9,0.1]}));
    let v = {
        let r = rt.apply_value(
            json!({"version":1,"scene":"other","ops":ops,"outputs":[view("up", json!([0]))]}),
        );
        serde_json::to_value(&r).unwrap()
    };
    let sky = &files(&v, 0)[0];
    std::fs::write(folder("wrong").join("cut0.png"), &all[0]).unwrap();
    std::fs::write(folder("wrong").join("cut1.png"), sky).unwrap();
    let texture = json!({"op":"texture.create","id":"clip","frames":["clip*.png"],"fps":30});
    let photo = json!({"op":"texture.create","id":"photo","path":"clip0.png"});
    let cut = json!({"op":"texture.create","id":"cut","frames":["cut*.png"]});
    let good = corners(way[0]);
    let crossed = [good[0], good[2], good[1], good[3]];
    let long = json!({"corners":good,"size":[0.1,9]});
    for (op, path, words) in [
        (json!({"texture":"cut"}), "/ops/3/texture", "a cut"),
        (
            json!({"texture":"clip","frame":99}),
            "/ops/3/frame",
            "goes from frame 0 to 3",
        ),
        (
            json!({"texture":"photo","height":-1}),
            "/ops/3/height",
            "must be",
        ),
        (
            json!({"texture":"photo","height":1,"rect":{"corners":good,"size":[1,1]}}),
            "/ops/3/height",
            "already",
        ),
        (
            json!({"texture":"photo","rect":{"corners":crossed,"size":[1,1]}}),
            "/ops/3/rect/corners",
            "order",
        ),
        (
            json!({"texture":"photo","vertical_fov_deg":46,"rect":long}),
            "/ops/3/rect/corners",
            "no camera",
        ),
        (
            json!({"texture":"photo","horizon":[[0.2,0.4],[0.2,0.4]]}),
            "/ops/3/horizon",
            "too near",
        ),
        (
            json!({"texture":"photo","marks":{"up":[0.5,0.01]}}),
            "/ops/3/marks/up",
            "nothing is known",
        ),
        (
            json!({"texture":"photo","marks":{"sun":[0.5,0.9]}}),
            "/ops/3/marks/sun",
            "already used",
        ),
    ] {
        let mut op = op;
        op["op"] = json!("camera.track");
        op["id"] = json!("found");
        let v = apply(&rt, json!([texture, photo, cut, op]), json!([]));
        let e = &v["error"];
        assert_eq!(e["path"], json!(path), "{op}: {v}");
        assert!(e["message"].as_str().unwrap().contains(words), "{op}: {e}");
    }
    for (pattern, words) in [
        ("nothing*.png", "no file"),
        ("*/*.png", "one *"),
        ("../*.png", "inside"),
    ] {
        let v = apply(
            &rt,
            json!([{"op":"texture.create","id":"x","frames":[pattern]}]),
            json!([]),
        );
        assert_eq!(v["error"]["path"], json!("/ops/0/frames/0"), "{v}");
        assert!(
            v["error"]["message"].as_str().unwrap().contains(words),
            "{v}"
        );
    }
}
