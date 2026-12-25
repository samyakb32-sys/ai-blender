//! Cameras without perspective: views, sizes, moves, and files.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

/// A box 2 wide, 1 high and 4 deep that stands off the middle.
fn thing() -> Vec<Value> {
    vec![
        json!({"op":"mesh.box","id":"b","size":[2,1,4]}),
        json!({"op":"node.create","id":"n","mesh":"b","translation":[5,0.5,-3]}),
    ]
}

fn cameras(rt: &Runtime, scene: &str, ops: Vec<Value>, frame: i64) -> Vec<Value> {
    let out = json!([{"kind":"inspect","frame":frame}]);
    let v = ask(rt, scene, Value::Array(ops), out);
    assert_eq!(v["ok"], true, "{v}");
    let all = &v["outputs"][0]["inspect"]["cameras"];
    all.as_array().unwrap_or_else(|| panic!("{v}")).clone()
}

fn near(a: &Value, b: f64) {
    let a = a.as_f64().unwrap_or(f64::NAN);
    assert!((a - b).abs() < 1e-6, "{a} is not {b}");
}

fn three(a: &Value, b: [f64; 3]) {
    (0..3).for_each(|k| near(&a[k], b[k]));
}

#[test]
fn views_fit_what_they_show() {
    let rt = Runtime::new(Config::default());
    // View, way to the camera, up, width and height of the thing in it.
    let s = 0.5f64.sqrt();
    let t = 6f64.sqrt();
    let views = [
        ("front", [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], 2.0, 1.0),
        ("back", [0.0, 0.0, -1.0], [0.0, 1.0, 0.0], 2.0, 1.0),
        ("right", [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 4.0, 1.0),
        ("left", [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 4.0, 1.0),
        ("top", [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], 2.0, 4.0),
        ("bottom", [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], 2.0, 4.0),
        (
            "isometric",
            [1.0 / 3f64.sqrt(); 3],
            [-1.0 / t, 2.0 / t, -1.0 / t],
            6.0 * s,
            (2.0 + 2.0 + 4.0) / t,
        ),
    ];
    let mut ops = thing();
    for (v, ..) in &views {
        ops.push(json!({"op":"camera.frame","id":v,"view":v,"aspect":1.5,"margin":0}));
    }
    let got = cameras(&rt, "v", ops, 0);
    for (id, way, up, w, h) in views {
        let c = got.iter().find(|c| c["id"] == id).unwrap();
        near(&c["ortho_height"], h.max(w / 1.5));
        three(&c["up"], up);
        let part = |k: usize| c["eye"][k].as_f64().unwrap() - c["target"][k].as_f64().unwrap();
        let d = [part(0), part(1), part(2)];
        let long = d.iter().map(|v| v * v).sum::<f64>().sqrt();
        three(&json!(d.map(|v| v / long)), way);
        // The middle of the thing is in the middle of the picture.
        let mid = [5.0, 0.5, -3.0];
        let t = [0, 1, 2].map(|k| c["target"][k].as_f64().unwrap() - mid[k]);
        let along: f64 = (0..3).map(|k| t[k] * way[k]).sum();
        three(&json!([0, 1, 2].map(|k| t[k] - way[k] * along)), [0.0; 3]);
    }
}

#[test]
fn says_what_does_not_go_together() {
    let rt = Runtime::new(Config::default());
    let look = |more: Value| {
        let mut c = json!({"op":"camera.look_at","id":"c","eye":[0,0,5],"target":[0,0,0]});
        for (k, v) in more.as_object().unwrap() {
            c[k] = v.clone();
        }
        vec![c]
    };
    let flat = look(json!({"ortho_height":4}));
    let moved = |k: Value| json!({"op":"camera.move","camera":"c","keys":[{"frame":0},k]});
    let frame = |more: Value| {
        let mut c = json!({"op":"camera.frame","id":"c"});
        for (k, v) in more.as_object().unwrap() {
            c[k] = v.clone();
        }
        [thing(), vec![c]].concat()
    };
    for (ops, path) in [
        (look(json!({"ortho_height":0})), "/ops/0/ortho_height"),
        (
            look(json!({"ortho_height":2,"vertical_fov_deg":30})),
            "/ops/0/ortho_height",
        ),
        (
            [
                flat.clone(),
                vec![moved(json!({"frame":9,"vertical_fov_deg":30}))],
            ]
            .concat(),
            "/ops/1/keys/1/vertical_fov_deg",
        ),
        (
            [
                look(json!({})),
                vec![moved(json!({"frame":9,"ortho_height":3}))],
            ]
            .concat(),
            "/ops/1/keys/1/ortho_height",
        ),
        (
            frame(json!({"view":"top","direction":[0,1,0]})),
            "/ops/2/view",
        ),
        (
            frame(json!({"ortho":true,"vertical_fov_deg":30})),
            "/ops/2/vertical_fov_deg",
        ),
    ] {
        let v = ask(&rt, "bad", Value::Array(ops), json!([]));
        assert_eq!(v["ok"], false, "{v}");
        assert_eq!(v["error"]["path"], path, "{v}");
    }
    // A view with an angle has perspective.
    let ops = frame(json!({"view":"front","vertical_fov_deg":30}));
    let c = &cameras(&rt, "wide", ops, 0)[0];
    assert!(c["ortho_height"].is_null(), "{c}");
}

/// It zooms by its height, keeps framing what moves, and goes into files and back.
#[test]
fn moves_and_files() {
    let rt = Runtime::new(Config::default());
    let mut ops = thing();
    ops.extend([
        json!({"op":"camera.look_at","id":"plan","eye":[0,5,0],"target":[0,0,0],"up":[0,0,-1],"ortho_height":4,"near":2}),
        json!({"op":"camera.look_at","id":"zoom","eye":[0,1,5],"target":[0,1,0],"ortho_height":4}),
        json!({"op":"camera.move","camera":"zoom","keys":[{"frame":0},{"frame":30,"ortho_height":1}]}),
    ]);
    let at = |ops, f| cameras(&rt, "m", ops, f)[1]["ortho_height"].clone();
    near(&at(ops, 0), 4.0);
    near(&at(vec![], 15), 2.5);
    near(&at(vec![], 60), 1.0);
    for format in ["glb", "fbx", "usdz"] {
        let out = json!([{"kind":"export","format":format,"inline":true}]);
        let v = ask(&rt, "m", json!([]), out);
        let o = &v["outputs"][0];
        assert_eq!(o["ok"], true, "{o}");
        let notes = o["warnings"].to_string();
        assert!(notes.contains("camera 'zoom' zooms"), "{format}: {notes}");
        let data = o["artifacts"][0]["data_base64"].as_str().unwrap();
        assert!(base64::engine::general_purpose::STANDARD
            .decode(data)
            .is_ok());
        let load = json!({"op":"scene.import","format":format,"data_base64":data,"prefix":"","lights_and_cameras":true});
        let got = cameras(&rt, &format!("in {format}"), vec![load], 0);
        assert_eq!(got.len(), 2, "{format}");
        near(&got[0]["ortho_height"], 4.0);
        three(&got[0]["eye"], [0.0, 5.0, 0.0]);
        three(&got[0]["up"], [0.0, 0.0, -1.0]);
        near(&got[1]["ortho_height"], 4.0);
    }
}

/// `cut` is a place in the scene, not a distance from the camera.
#[test]
fn plans_and_sections_are_cut_at_a_place() {
    let rt = Runtime::new(Config::default());
    let frame = |more: Value| {
        let mut c = json!({"op":"camera.frame","id":"c"});
        for (k, v) in more.as_object().unwrap() {
            c[k] = v.clone();
        }
        Value::Array([thing(), vec![c]].concat())
    };
    // The box is at x 4 to 6, y 0 to 1, z -5 to -1.
    for (view, axis, cut) in [
        ("top", 1, 0.4),
        ("bottom", 1, 0.4),
        ("front", 2, -2.0),
        ("back", 2, -2.0),
        ("left", 0, 4.5),
        ("right", 0, 4.5),
    ] {
        let scene = format!("cut {view}");
        let v = ask(
            &rt,
            &scene,
            frame(json!({"view":view,"cut":cut})),
            json!([]),
        );
        assert_eq!(v["ok"], true, "{v}");
        let s = rt.session(&scene).lock().unwrap().snapshot();
        let c = &s.cameras["c"];
        let to = c.eye[axis] + c.ahead().to_array()[axis] * c.near;
        assert!((to - cut).abs() < 1e-9, "{view}: {to}");
    }
    // Above it all, nothing is cut.
    let v = ask(
        &rt,
        "over",
        frame(json!({"view":"top","cut":99})),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let s = rt.session("over").lock().unwrap().snapshot();
    assert_eq!(s.cameras["c"].near, 0.0);
    for more in [
        json!({"view":"top","cut":0}),
        json!({"view":"isometric","cut":1}),
        json!({"cut":1}),
        json!({"view":"top","cut":1,"vertical_fov_deg":30}),
    ] {
        let v = ask(&rt, "no", frame(more.clone()), json!([]));
        assert_eq!(v["error"]["path"], "/ops/2/cut", "{more}: {v}");
    }
}
