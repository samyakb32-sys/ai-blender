//! Files for film programs: light before tone mapping, distances, and masks of every object.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use exr::prelude::{AnyChannels, FlatSamples, Image, Layer, ReadChannels, ReadLayers};
use serde_json::{json, Value};

type Picture = Image<Layer<AnyChannels<FlatSamples>>>;

fn runtime_with(slots: usize, config: Config) -> Option<Runtime> {
    let r = Arc::new(GpuRenderer::with_slots(slots));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(Runtime::new(config).with_renderer(r))
}

fn apply(rt: &Runtime, req: Value) -> Value {
    let resp = serde_json::to_value(rt.apply_value(req)).unwrap();
    assert_eq!(resp["ok"], true, "request failed: {resp:#}");
    resp
}

#[test]
fn a_film_file_has_light_distance_and_masks() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let ball = |id: &str, mat: &str, x: f64| json!({"op": "node.create", "id": id, "mesh": "m", "material": mat, "translation": [x, 0, 0]});
    let render = |quality: &str, more: Value| {
        let mut out = json!({"kind": "render", "size": [120, 60], "quality": quality, "samples": 16,
            "passes": ["exr"], "exposure_ev100": 8, "tonemap": "neutral"});
        out.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        out
    };
    let resp = apply(
        &rt,
        json!({"version": 1, "scene": "s", "ops": [
            {"op": "mesh.sphere", "id": "m", "radius": 0.5},
            {"op": "material.create", "id": "red", "base_color": [0.8, 0.05, 0.05], "roughness": 1},
            {"op": "material.create", "id": "hot", "base_color": [1, 1, 1], "emissive": [50, 50, 50]},
            ball("left", "red", -1.0), ball("right", "hot", 1.0),
            {"op": "light.directional", "id": "sun", "direction": [0, 0, -1], "lux": 2000},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 6], "target": [0, 0, 0], "vertical_fov_deg": 28},
        ], "outputs": [
            render("final", json!({"grade": "noir"})), render("high", json!({})),
            render("final", json!({"panorama": true})), render("final", json!({"transparent": true})),
        ]}),
    );
    let out = &resp["outputs"];
    assert_eq!(out[0]["ok"], true, "{out:#}");
    let warned = out[0]["warnings"].to_string();
    assert!(warned.contains("without grade"), "{warned}");
    for wrong in [1, 2] {
        assert_eq!(
            out[wrong]["error"]["path"],
            "/outputs/".to_owned() + &wrong.to_string() + "/passes/0"
        );
    }

    let file = |o: &Value| {
        let a = &o["artifacts"][0];
        assert_eq!(a["mime"], "image/x-exr");
        let bytes = rt
            .artifact(a["id"].as_str().unwrap())
            .unwrap()
            .bytes
            .to_vec();
        exr::prelude::read()
            .no_deep_data()
            .largest_resolution_level()
            .all_channels()
            .first_valid_layer()
            .all_attributes()
            .from_buffered(std::io::Cursor::new(bytes))
            .unwrap()
    };
    let image = file(&out[0]);
    let value = |image: &Picture, name: &str, x: usize, y: usize| {
        let all = &image.layer_data.channel_data.list;
        let c = all.iter().find(|c| c.name.to_string() == name);
        c.unwrap_or_else(|| panic!("no {name}"))
            .sample_data
            .value_by_flat_index(y * 120 + x)
            .to_f32()
    };
    // The picture is 6 m wide at the balls; they are at thirds of it.
    let (left, right, between) = ((40, 30), (80, 30), (60, 2));
    let at = |name: &str, p: (usize, usize)| value(&image, name, p.0, p.1);
    assert!(
        at("R", right) > 2.0,
        "a lamp is brighter than white: {}",
        at("R", right)
    );
    let (r, g) = (at("R", left), at("G", left));
    assert!(r > 4.0 * g && g > 0.0, "{r} {g}");
    assert!((at("albedo.R", left) - 0.8).abs() < 0.01);
    assert!(at("normal.Z", left) > 0.9);
    assert!(
        (at("depth.Z", left) - 5.5).abs() < 0.02,
        "{}",
        at("depth.Z", left)
    );
    assert!((at("position.Z", left) - 0.5).abs() < 0.02);
    assert_eq!(at("depth.Z", between), 1e10);
    assert_eq!(at("A", between), 1.0);
    let open = file(&out[3]);
    assert_eq!(value(&open, "A", 60, 2), 0.0);
    assert_eq!(value(&open, "A", 40, 30), 1.0);

    // The masks name what is there, by the numbers in the list of names.
    let words = &image.layer_data.attributes.other;
    let list = |kind: &str| {
        let text = |v: &exr::prelude::AttributeValue| match v {
            exr::prelude::AttributeValue::Text(t) => t.to_string(),
            _ => String::new(),
        };
        let key = words
            .iter()
            .find(|(k, v)| k.to_string().ends_with("/name") && text(v) == kind);
        let key = key
            .expect("is named")
            .0
            .to_string()
            .replace("/name", "/manifest");
        let m = words.iter().find(|(k, _)| k.to_string() == key).unwrap();
        serde_json::from_str::<Value>(&text(m.1)).unwrap()
    };
    for (kind, name) in [
        ("CryptoObject", "left"),
        ("CryptoAsset", "left"),
        ("CryptoMaterial", "red"),
    ] {
        let id = list(kind)[name].as_str().unwrap().to_owned();
        let id = f32::from_bits(u32::from_str_radix(&id, 16).unwrap());
        assert_eq!(at(&format!("{kind}00.R"), left), id, "{kind}");
        assert_eq!(at(&format!("{kind}00.G"), left), 1.0);
        assert_eq!(at(&format!("{kind}00.G"), between), 0.0);
        // Its share of the picture is that of a disc 20 pixels wide.
        let whole: f32 = (0..60 * 120)
            .flat_map(|i| [("00.R", "00.G"), ("00.B", "00.A")].map(|n| (i, n)))
            .filter(|(i, n)| at(&format!("{kind}{}", n.0), (i % 120, i / 120)) == id)
            .map(|(i, n)| at(&format!("{kind}{}", n.1), (i % 120, i / 120)))
            .sum();
        assert!((whole - 319.0).abs() < 25.0, "{whole}");
    }
}
