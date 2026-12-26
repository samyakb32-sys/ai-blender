//! Materials by formula through the public request API.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"a","ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

/// Pixels of a texture in the scene's GLB, by name of the material and slot.
fn texture(rt: &Runtime, slot: &[&str]) -> (u32, Vec<u8>) {
    use base64::Engine as _;
    let r = ask(
        rt,
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    assert_eq!(r["outputs"][0]["ok"], true, "{r}");
    let text = r["outputs"][0]["artifacts"][0]["data_base64"]
        .as_str()
        .unwrap();
    let glb = base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap();
    let long = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&glb[20..20 + long]).unwrap();
    let mut at = &doc["materials"][0];
    for s in slot {
        at = &at[*s];
    }
    let image = &doc["textures"][at["index"].as_u64().unwrap() as usize]["source"];
    let view = &doc["images"][image.as_u64().unwrap() as usize]["bufferView"];
    let view = &doc["bufferViews"][view.as_u64().unwrap() as usize];
    let from = 28 + long + view["byteOffset"].as_u64().unwrap_or(0) as usize;
    let png = &glb[from..from + view["byteLength"].as_u64().unwrap() as usize];
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut out = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut out).unwrap();
    (info.width, out)
}

fn cube() -> Value {
    json!({"op":"mesh.box","id":"m","size":[1,1,1]})
}

fn node() -> Value {
    json!({"op":"node.create","id":"n","mesh":"m","material":"mat"})
}

#[test]
fn a_formula_paints_the_place_on_the_mesh() {
    let rt = Runtime::new(Config::default());
    let nodes = json!({"op":"material.nodes","id":"mat","mesh":"m","size":128,
        "let":{"top":"n.y > 0.5"},
        "base_color":"top ? #ff0000 : #0000ff","roughness":"top ? 1 : 0.2","metallic":0.5,
        "height":"p.x * 0.5","emissive":"rgb(0, top * 6, 0)"});
    let r = ask(&rt, json!([cube(), nodes, node()]), json!([]));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["warnings"], json!([]));
    let made = r["created"].as_array().unwrap();
    for id in ["mat", "mat_color", "mat_surface", "mat_normal", "mat_glow"] {
        assert!(made.contains(&json!(id)), "{id} {r}");
    }
    let (n, c) = texture(&rt, &["pbrMetallicRoughness", "baseColorTexture"]);
    let (_, s) = texture(&rt, &["pbrMetallicRoughness", "metallicRoughnessTexture"]);
    assert_eq!(n, 128);
    let count = |want: [u8; 3]| c.chunks(3).filter(|c| **c == want).count();
    let (red, blue) = (count([255, 0, 0]), count([0, 0, 255]));
    // One side of six is red.
    assert!(
        red > 1000 && (blue as f64 / red as f64 - 5.0).abs() < 1.0,
        "{red} {blue}"
    );
    for (c, s) in c.chunks(3).zip(s.chunks(3)) {
        if c == [255, 0, 0] {
            assert_eq!(s, [255, 255, 128]);
        } else if c == [0, 0, 255] {
            assert_eq!(s, [255, 51, 128]);
        }
    }
    let (_, h) = texture(&rt, &["normalTexture"]);
    let tilted = h.chunks(3).filter(|h| h[2] < 250).count();
    let flat = h.chunks(3).filter(|h| h[2] == 255).count();
    assert!(
        tilted > flat,
        "four sides of six rise with x: {tilted} {flat}"
    );
}

#[test]
fn the_same_id_again_changes_only_what_is_named() {
    let rt = Runtime::new(Config::default());
    let first = json!({"op":"material.nodes","id":"mat","mesh":"m","size":64,"base_color":"p + 0.5","roughness":0.3});
    let r = ask(&rt, json!([cube(), first, node()]), json!([]));
    assert_eq!(r["ok"], true, "{r}");
    let (_, before) = texture(&rt, &["pbrMetallicRoughness", "baseColorTexture"]);
    let again = json!({"op":"material.nodes","id":"mat","mesh":"m","size":64,"height":"noise(p * 5) * 0.1"});
    let r = ask(&rt, json!([again]), json!([]));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["created"], json!(["mat_normal"]));
    let (_, after) = texture(&rt, &["pbrMetallicRoughness", "baseColorTexture"]);
    assert_eq!(before, after);
    // Numbers only: no picture at all.
    let plain = json!({"op":"material.nodes","id":"mat","base_color":"#ffffff * 0.5","height":0});
    let r = ask(
        &rt,
        json!([plain]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    assert_eq!(r["ok"], true, "{r}");
    let r = ask(&rt, json!([{"op":"history.undo"}]), json!([]));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(
        texture(&rt, &["pbrMetallicRoughness", "baseColorTexture"]).1,
        before
    );
}

#[test]
fn mistakes_and_seams_are_told() {
    let rt = Runtime::new(Config::default());
    for (path, says, more) in [
        ("/ops/1/base_color", "nothing to work out", json!({})),
        ("/ops/1/base_color", "no 'foo'", json!({"base_color":"foo"})),
        (
            "/ops/1/let/a",
            "needs itself",
            json!({"let":{"a":"a"},"base_color":"a"}),
        ),
        (
            "/ops/1/let/uv",
            "cannot be a name",
            json!({"let":{"uv":"1"},"base_color":"1"}),
        ),
        ("/ops/1/roughness", "take a part", json!({"roughness":"p"})),
        (
            "/ops/1/base_color",
            "name the mesh",
            json!({"base_color":"edge(0.1)"}),
        ),
        (
            "/ops/1/mesh",
            "no mesh named",
            json!({"base_color":"1","mesh":"q"}),
        ),
        (
            "/ops/1/size",
            "64 to 2048",
            json!({"base_color":"1","size":5000}),
        ),
        (
            "/ops/1/tile",
            "in metres",
            json!({"base_color":"1","mesh":"m","tile":2}),
        ),
        (
            "/ops/1/ior",
            "within 1..4",
            json!({"base_color":"1","ior":9}),
        ),
    ] {
        let mut op = json!({"op":"material.nodes","id":"mat"});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let r = ask(&rt, json!([cube(), op]), json!([]));
        assert_eq!(r["error"]["path"], path, "{r}");
        let m = r["error"]["message"].as_str().unwrap();
        assert!(m.to_lowercase().contains(says), "{m}");
    }
    let seam = json!({"op":"material.nodes","id":"mat","size":64,"base_color":"noise(uv * 2.5)","roughness":"noise(uv * 3)"});
    let r = ask(&rt, json!([seam]), json!([]));
    let w = r["warnings"].to_string();
    assert!(w.contains("base_color will show a seam"), "{r}");
    // A spot whose edges are the same all round fits next to itself.
    let spot = json!({"op":"material.nodes","id":"mat","size":64,"base_color":"smoothstep(0.1,0.4,length(uv-vec3(0.5,0.5,0)))"});
    let r = ask(&rt, json!([spot]), json!([]));
    assert_eq!(r["warnings"], json!([]));
}

#[test]
fn roughness_alone_keeps_the_metal_painted_before() {
    let rt = Runtime::new(Config::default());
    let first = json!({"op":"material.nodes","id":"mat","mesh":"m","size":64,
        "metallic":"step(0, p.x)","roughness":"0.5 + p.y * 0.5"});
    let r = ask(&rt, json!([cube(), first, node()]), json!([]));
    assert_eq!(r["ok"], true, "{r}");
    let slot = ["pbrMetallicRoughness", "metallicRoughnessTexture"];
    let (_, before) = texture(&rt, &slot);
    let r = ask(
        &rt,
        json!([{"op":"material.nodes","id":"mat","mesh":"m","size":64,"roughness":"0.2 + p.y * 0.1"}]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r}");
    let (_, after) = texture(&rt, &slot);
    let step = after.len() / (64 * 64);
    let part = |a: &[u8], c: usize| -> Vec<u8> { a.chunks_exact(step).map(|p| p[c]).collect() };
    assert_eq!(part(&before, 2), part(&after, 2), "metal is kept");
    assert_ne!(part(&before, 1), part(&after, 1), "roughness is new");
}
