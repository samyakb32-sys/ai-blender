//! Pictures that repeat, move and turn on a surface, and moving pictures.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn good(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let v = ask(rt, scene, ops, outputs);
    assert_eq!(v["ok"], true, "{v}");
    for o in v["outputs"].as_array().unwrap() {
        assert_eq!(o["ok"], true, "{o}");
    }
    v
}

fn new() -> Runtime {
    Runtime::new(Config::default())
}

fn one(color: Value) -> Vec<Value> {
    vec![
        json!({"op":"texture.create","id":"t","pattern":{"kind":"checker","repeat":2}}),
        json!({"op":"mesh.box","id":"b","size":[1,1,1]}),
        color,
        json!({"op":"node.create","id":"n","mesh":"b","material":"m"}),
    ]
}

fn scene_of(rt: &Runtime, name: &str) -> std::sync::Arc<engine3d_scene::Scene> {
    let s = rt.session(name);
    let s = s.lock().unwrap();
    s.snapshot()
}

/// A GIF of `n` pictures, each `hundredths` of a second long.
fn gif(n: u8, hundredths: u16) -> String {
    let mut out = Vec::new();
    let mut e = gif::Encoder::new(&mut out, 4, 2, &[]).unwrap();
    for i in 0..n {
        let mut rgb: Vec<u8> = [i * 40, 100, 0].repeat(8);
        let mut f = gif::Frame::from_rgb(4, 2, &rgb);
        rgb.clear();
        f.delay = hundredths;
        e.write_frame(&f).unwrap();
    }
    drop(e);
    base64::engine::general_purpose::STANDARD.encode(out)
}

fn base64_of(v: &Value) -> String {
    let data = &v["outputs"][0]["artifacts"][0]["data_base64"];
    data.as_str().unwrap_or_else(|| panic!("{v}")).to_owned()
}

/// `material.texture_offset` and so on of the one material at a frame.
fn places(rt: &Runtime, scene: &str, frame: f64) -> Vec<f64> {
    let s = scene_of(rt, scene);
    let s = s.posed(Some(frame));
    let p = s.materials.values().next().unwrap().place;
    vec![p.scale[0], p.scale[1], p.offset[0], p.offset[1], p.turn_deg]
}

#[test]
fn every_format_keeps_where_pictures_lie() {
    let rt = new();
    let looks = [
        json!({"texture_scale":3}),
        json!({"texture_scale":[4,2],"texture_offset":[0.25,-0.5]}),
        json!({"texture_turn_deg":90,"texture_scale":[4,2]}),
        json!({"texture_scale":[-1,1]}),
        json!({"texture_turn_deg":30,"texture_scale":2,"texture_offset":[0.1,0.2]}),
    ];
    for (i, look) in looks.iter().enumerate() {
        let mut m = json!({"op":"material.create","id":"m","base_color_texture":"t"});
        for (k, v) in look.as_object().unwrap() {
            m[k] = v.clone();
        }
        let from = format!("from{i}");
        good(&rt, &from, json!(one(m)), json!([]));
        let was = scene_of(&rt, &from).materials["m"].place;
        for format in ["glb", "fbx", "usdz", "blend"] {
            let v = good(
                &rt,
                &from,
                json!([]),
                json!([{"kind":"export","format":format,"inline":true}]),
            );
            let to = format!("{format}{i}");
            let ops = json!([{"op":"scene.import","prefix":"q_","format":format,"data_base64":base64_of(&v)}]);
            good(&rt, &to, ops, json!([]));
            let scene = scene_of(&rt, &to);
            let is = scene.materials.values().find(|m| !m.textures.is_empty());
            let is = is.unwrap().place;
            // The same place can be said in two ways; and whole pictures do not count.
            for uv in [[0.0, 0.0], [1.0, 0.0], [0.3, 0.8]] {
                let (a, b) = (was.at(uv), is.at(uv));
                let (o, p) = (was.at([0.0; 2]), is.at([0.0; 2]));
                for k in 0..2 {
                    let d = (a[k] - o[k]) - (b[k] - p[k]);
                    assert!(d.abs() < 1e-5, "{format} {look}: {was:?} {is:?}");
                    let d = a[k] - b[k];
                    assert!(
                        (d - d.round()).abs() < 1e-5,
                        "{format} {look}: {was:?} {is:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_scrolling_picture_scrolls_in_files_that_can_hold_it() {
    let rt = new();
    let mut ops = one(json!({"op":"material.create","id":"m","base_color_texture":"t"}));
    ops.push(json!({"op":"value.animate","id":"m","keys":{
        "texture_offset":[[0,[0,0]],[30,[2,1]]],"texture_scale":[[0,1],[30,3]]}}));
    good(&rt, "a", json!(ops), json!([]));
    assert_eq!(places(&rt, "a", 15.0), [2.0, 2.0, 1.0, 0.5, 0.0]);
    for format in ["glb", "blend"] {
        let out = json!([{"kind":"export","format":format,"inline":true}]);
        let v = good(&rt, "a", json!([]), out);
        let ops = json!([{"op":"scene.import","prefix":"q_","format":format,"data_base64":base64_of(&v)}]);
        good(&rt, format, ops, json!([]));
        for frame in [0.0, 7.0, 15.0, 30.0] {
            let (a, b) = (places(&rt, "a", frame), places(&rt, format, frame));
            let near = a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-5);
            assert!(near, "{format} {frame}: {a:?} {b:?}");
        }
    }
}

#[test]
fn a_gif_shows_the_picture_of_its_time() {
    let rt = new();
    let m = json!({"op":"material.create","id":"m","base_color_texture":"g"});
    let mut ops = one(m);
    ops[0] = json!({"op":"texture.create","id":"g","data_base64":gif(5, 10),"from":30});
    ops.push(json!({"op":"texture.create","id":"h","data_base64":gif(5, 10),"fps":30,"once":true}));
    good(&rt, "s", json!(ops), json!([]));
    let scene = scene_of(&rt, "s");
    let film = scene.textures["g"].film.clone().unwrap();
    assert_eq!(film.stills.len(), 5);
    let shown = |id: &str, frame: f64| {
        let now = scene.posed(Some(frame));
        let hash = &now.textures[id].hash;
        film.stills.iter().position(|s| s.1 == *hash).unwrap()
    };
    // Ten a second are three frames each.
    let g: Vec<usize> = [0.0, 30.0, 32.0, 33.0, 44.9, 45.0]
        .map(|f| shown("g", f))
        .into();
    assert_eq!(g, [0, 0, 0, 1, 4, 0]);
    let h: Vec<usize> = [0.0, 1.0, 4.0, 5.0, 100.0].map(|f| shown("h", f)).into();
    assert_eq!(h, [0, 1, 4, 4, 4]);
    // The time it starts at is part of the scene.
    let v = good(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    assert!(
        v["outputs"][0].to_string().contains("moving picture"),
        "{v}"
    );
}

#[test]
fn an_obj_has_the_places_in_its_coordinates() {
    let rt = new();
    let look =
        json!({"op":"material.create","id":"m","base_color_texture":"t","texture_scale":[3,1]});
    let v = good(
        &rt,
        "o",
        json!(one(look)),
        json!([{"kind":"export","format":"obj","inline":true}]),
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_of(&v))
        .unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let across = text.lines().filter_map(|l| l.strip_prefix("vt "));
    let across = across.map(|l| l.split(' ').next().unwrap().parse::<f64>().unwrap());
    let (lo, hi) = across.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    assert_eq!(hi - lo, 3.0);
}

#[test]
fn what_cannot_be_is_refused() {
    let rt = new();
    let m = |k: &str, v: Value| {
        let mut m = json!({"op":"material.create","id":"m"});
        m[k] = v;
        m
    };
    let t = |more: Value| {
        let mut t = json!({"op":"texture.create","id":"t"});
        for (k, v) in more.as_object().unwrap() {
            t[k] = v.clone();
        }
        t
    };
    let still = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 1 1'><rect width='1' height='1'/></svg>";
    for op in [
        m("texture_scale", json!(0)),
        m("texture_scale", json!([1, 1e9])),
        m("texture_offset", json!([1e9, 0])),
        t(json!({"svg":still,"fps":10})),
        t(json!({"data_base64":gif(3, 10),"fps":0})),
        t(json!({"frames":[]})),
        t(json!({"frames":["a.png"],"svg":still})),
        t(json!({"data_base64":base64::engine::general_purpose::STANDARD.encode("GIF89a???")})),
    ] {
        let v = ask(&rt, "bad", json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{op}");
        assert_eq!(v["error"]["code"], "INVALID_VALUE", "{op}: {v}");
    }
    // A picture that repeats less than whole times is fine.
    good(
        &rt,
        "ok",
        json!([m("texture_scale", json!(0.5))]),
        json!([]),
    );
}
