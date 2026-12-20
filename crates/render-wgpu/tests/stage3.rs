//! Stage 3 exit tests: "A four-angle request reuses geometry. A roughness edit changes
//! highlights without rebuilding meshes." Plus shadows, textures, exposure and the batch
//! queue. Each test owns its renderer so cache counters start from zero.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::io::Cursor;
use std::sync::Arc;

use base64::Engine as _;
use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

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

fn runtime() -> Option<Runtime> {
    runtime_with(3, Config::default())
}

fn apply(rt: &Runtime, req: Value) -> Value {
    let resp = serde_json::to_value(rt.apply_value(req)).unwrap();
    assert_eq!(resp["ok"], true, "request failed: {resp:#}");
    resp
}

/// Run one render output on the scene and return (output JSON, PNG bytes per image).
fn render(rt: &Runtime, scene: &str, out: Value) -> (Value, Vec<Vec<u8>>) {
    let mut out = out;
    out["kind"] = json!("render");
    let resp = apply(
        rt,
        json!({"version": 1, "scene": scene, "ops": [], "outputs": [out]}),
    );
    let o = resp["outputs"][0].clone();
    assert_eq!(o["ok"], true, "render failed: {o:#}");
    let pngs = o["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            rt.artifact(a["id"].as_str().unwrap())
                .unwrap()
                .bytes
                .to_vec()
        })
        .collect();
    (o, pngs)
}

/// Decode to (width, height, channels, samples widened to u16).
fn decode(bytes: &[u8]) -> (u32, u32, usize, Vec<u16>) {
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    let samples = match info.bit_depth {
        png::BitDepth::Sixteen => buf
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect(),
        _ => buf.iter().map(|&b| b as u16).collect(),
    };
    (info.width, info.height, info.color_type.samples(), samples)
}

fn luma(rgb: &[u16]) -> f64 {
    0.2126 * rgb[0] as f64 + 0.7152 * rgb[1] as f64 + 0.0722 * rgb[2] as f64
}

/// A unit box on a floor, lit from the side, with four cameras around it.
fn studio_scene(rt: &Runtime, scene: &str) {
    let mut ops = vec![
        json!({"op": "material.create", "id": "paint", "base_color": [0.7, 0.1, 0.1, 1],
               "metallic": 0, "roughness": 0.2}),
        json!({"op": "mesh.box", "id": "cube", "size": [1, 1, 1]}),
        json!({"op": "node.create", "id": "box", "mesh": "cube", "material": "paint",
               "translation": [0, 0.5, 0]}),
        json!({"op": "mesh.box", "id": "slab", "size": [8, 0.1, 8]}),
        json!({"op": "node.create", "id": "floor", "mesh": "slab", "translation": [0, -0.05, 0]}),
        json!({"op": "light.directional", "id": "key", "direction": [1, -1, -0.3], "lux": 10000}),
    ];
    for (i, eye) in [[0, 3, 6], [6, 3, 0], [0, 3, -6], [-6, 3, 0]]
        .iter()
        .enumerate()
    {
        ops.push(
            json!({"op": "camera.look_at", "id": format!("c{i}"), "eye": eye,
                        "target": [0, 0.4, 0], "vertical_fov_deg": 40}),
        );
    }
    ops.push(
        json!({"op": "camera.look_at", "id": "high", "eye": [3, 8, 3],
                    "target": [0, 0, 0], "vertical_fov_deg": 40}),
    );
    apply(rt, json!({"version": 1, "scene": scene, "ops": ops}));
}

#[test]
fn four_angle_request_reuses_geometry() {
    let Some(rt) = runtime() else { return };
    studio_scene(&rt, "s");
    let cams = json!(["c0", "c1", "c2", "c3"]);
    let (o, pngs) = render(&rt, "s", json!({"cameras": cams, "size": [128, 128]}));
    let r = &o["render"];
    assert_eq!(pngs.len(), 4);
    // Two distinct meshes uploaded once for all four views, one shadow map shared by them.
    assert_eq!(r["views"], 4);
    assert_eq!(r["mesh_uploads"], 2, "{r:#}");
    assert_eq!(r["shadow_maps_rendered"], 1, "{r:#}");
    assert_eq!(r["instances"], 2);
    // Box and floor have different meshes: one instanced draw each.
    assert_eq!(r["draw_calls"], 2);
    // The same box from four sides: each view differs.
    for i in 1..4 {
        assert_ne!(pngs[0], pngs[i]);
    }

    // A second request, other cameras: nothing uploaded, shadow map reused.
    let (o, _) = render(
        &rt,
        "s",
        json!({"cameras": ["high", "c1"], "size": [128, 128]}),
    );
    let r = &o["render"];
    assert_eq!(r["mesh_uploads"], 0, "{r:#}");
    assert_eq!(r["mesh_cache_hits"], 2);
    assert_eq!(r["shadow_maps_rendered"], 0, "{r:#}");
    assert_eq!(r["shadow_maps_reused"], 1);
}

#[test]
fn roughness_edit_changes_highlights_without_rebuilding_meshes() {
    let Some(rt) = runtime() else { return };
    studio_scene(&rt, "s");
    let out = json!({"camera": "c0", "size": [160, 160], "passes": ["color", "object_id"]});
    let (_, before) = render(&rt, "s", out.clone());
    let edit = apply(
        &rt,
        json!({"version": 1, "scene": "s", "ops": [
        {"op": "material.update", "id": "paint", "roughness": 0.8}]}),
    );
    assert_eq!(edit["updated"], json!(["paint"]));
    let (o, after) = render(&rt, "s", out);
    let r = &o["render"];
    assert_eq!(
        r["mesh_uploads"], 0,
        "a material edit must not rebuild meshes: {r:#}"
    );
    assert_eq!(
        r["shadow_maps_reused"], 1,
        "nor redraw the shadow map: {r:#}"
    );

    // Geometry unchanged: identical ID pass.
    assert_eq!(before[1], after[1]);
    let (w, h, _, ids) = decode(&after[1]);
    let (_, _, c, col0) = decode(&before[0]);
    let (_, _, _, col1) = decode(&after[0]);
    // Every changed pixel is on the box, or on its anti-aliased edge (1 px dilation).
    let box_id = o["artifacts"][0]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["node"] == "box")
        .unwrap()["object_id"]
        .as_u64()
        .unwrap() as u16;
    let near_box = |x: i64, y: i64| {
        (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let (sx, sy) = (x + dx, y + dy);
                sx >= 0
                    && sy >= 0
                    && sx < w as i64
                    && sy < h as i64
                    && ids[(sy as usize) * w as usize + sx as usize] == box_id
            })
        })
    };
    let mut changed = 0;
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let i = (y as usize * w as usize + x as usize) * c;
            if col0[i..i + c] != col1[i..i + c] {
                assert!(near_box(x, y), "pixel ({x},{y}) off the box changed");
                changed += 1;
            }
        }
    }
    let box_pixels = ids.iter().filter(|&&v| v == box_id).count();
    assert!(
        changed * 2 > box_pixels,
        "only {changed} of {box_pixels} box pixels changed"
    );
}

#[test]
fn shadows_darken_the_floor_and_can_be_turned_off() {
    let Some(rt) = runtime() else { return };
    studio_scene(&rt, "s");
    let out = json!({"camera": "high", "size": [128, 128], "passes": ["color", "object_id"],
                     "exposure_ev100": 11.5});
    let (_, on) = render(&rt, "s", out.clone());
    apply(
        &rt,
        json!({"version": 1, "scene": "s", "ops": [
        {"op": "light.directional", "id": "key", "direction": [1, -1, -0.3], "lux": 10000,
         "shadows": false}]}),
    );
    let (o, off) = render(&rt, "s", out);
    assert_eq!(o["render"]["shadow_maps_rendered"], 0);
    let (_, _, c, a) = decode(&on[0]);
    let (_, _, _, b) = decode(&off[0]);
    let (_, _, _, ids) = decode(&on[1]);
    let floor_id = 2;
    let mut darker = 0;
    let mut brighter = 0;
    for (p, &id) in ids.iter().enumerate() {
        if id != floor_id {
            continue;
        }
        let (la, lb) = (luma(&a[p * c..p * c + 3]), luma(&b[p * c..p * c + 3]));
        if la < lb * 0.8 {
            darker += 1;
        }
        if la > lb + 1.0 {
            brighter += 1;
        }
    }
    assert!(darker > 150, "only {darker} floor pixels in shadow");
    assert_eq!(brighter, 0, "a shadow never brightens");
}

/// 16x16 checker PNG with 8 px cells: red, blue / blue, red. Cells are large enough
/// that linear filtering leaves their centres pure.
fn checker_png() -> Vec<u8> {
    let mut data = Vec::with_capacity(16 * 16 * 3);
    for y in 0..16 {
        for x in 0..16 {
            let red = (x < 8) == (y < 8);
            data.extend_from_slice(if red { &[255, 0, 0] } else { &[0, 0, 255] });
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 16, 16);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&data).unwrap();
    }
    out
}

#[test]
fn textures_load_from_the_asset_root_or_inline_and_are_cached() {
    let dir = std::env::temp_dir().join(format!("e3-stage3-tex-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("tex")).unwrap();
    std::fs::write(dir.join("tex/checker.png"), checker_png()).unwrap();
    std::fs::write(dir.join("tex/not.png"), b"hello").unwrap();
    let config = Config {
        asset_root: Some(dir.clone()),
        ..Config::default()
    };
    let Some(rt) = runtime_with(3, config) else {
        return;
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(checker_png());
    apply(
        &rt,
        json!({"version": 1, "scene": "t", "ops": [
            {"op": "texture.create", "id": "checker", "path": "tex/checker.png"},
            {"op": "texture.create", "id": "inline", "data_base64": b64},
            {"op": "material.create", "id": "m", "base_color_texture": "checker", "roughness": 0.9},
            {"op": "mesh.box", "id": "cube", "size": [1, 1, 1]},
            {"op": "node.create", "id": "box", "mesh": "cube", "material": "m"},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 2.2], "target": [0, 0, 0],
             "vertical_fov_deg": 40},
            {"op": "light.directional", "id": "key", "direction": [0, 0, -1], "lux": 10000,
             "shadows": false}
        ]}),
    );
    let out = json!({"camera": "cam", "size": [64, 64], "preset": "flat"});
    let (o, pngs) = render(&rt, "t", out.clone());
    assert_eq!(o["render"]["texture_uploads"], 1, "{:#}", o["render"]);
    let (w, _, c, px) = decode(&pngs[0]);
    let at = |x: u32, y: u32| {
        let i = (y * w + x) as usize * c;
        [px[i], px[i + 1], px[i + 2]]
    };
    // Front face fills the middle; its UV quadrants are the checker cells.
    let (tl, tr) = (at(24, 24), at(40, 24));
    assert!(
        tl[0] > 2 * tl[2] && tr[2] > 2 * tr[0],
        "expected red and blue: {tl:?} {tr:?}"
    );

    // Same image content inline: identical texture, so it hits the cache.
    apply(
        &rt,
        json!({"version": 1, "scene": "t", "ops": [
        {"op": "material.update", "id": "m", "base_color_texture": "inline"}]}),
    );
    let (o, pngs2) = render(&rt, "t", out.clone());
    assert_eq!(o["render"]["texture_uploads"], 0);
    assert_eq!(pngs[0], pngs2[0]);
    // null clears the slot: plain grey.
    apply(
        &rt,
        json!({"version": 1, "scene": "t", "ops": [
        {"op": "material.update", "id": "m", "base_color_texture": null}]}),
    );
    let (_, pngs3) = render(&rt, "t", out);
    let (_, _, _, px3) = decode(&pngs3[0]);
    let i = (24 * w + 24) as usize * c;
    assert!(
        (px3[i] as i32 - px3[i + 2] as i32).abs() < 4,
        "grey after clearing"
    );

    // Structured errors.
    let bad = |op: Value| {
        serde_json::to_value(rt.apply_value(json!({
        "version": 1, "scene": "t", "ops": [op]})))
        .unwrap()
    };
    let e = bad(json!({"op": "material.create", "id": "m2", "base_color_texture": "chekcer"}));
    assert_eq!(e["error"]["code"], "UNKNOWN_TEXTURE");
    assert_eq!(e["error"]["path"], "/ops/0/base_color_texture");
    assert_eq!(e["error"]["candidates"], json!(["checker"]));
    let e = bad(json!({"op": "texture.create", "id": "x", "path": "../etc/passwd"}));
    assert_eq!(e["error"]["code"], "PATH_NOT_ALLOWED");
    let e = bad(json!({"op": "texture.create", "id": "x", "path": "tex/not.png"}));
    assert_eq!(e["error"]["code"], "INVALID_VALUE");
    assert_eq!(e["error"]["path"], "/ops/0/path");
    let e = bad(json!({"op": "texture.create", "id": "x"}));
    assert_eq!(e["error"]["code"], "INVALID_VALUE");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn exposure_is_reported_and_reproducible() {
    let Some(rt) = runtime() else { return };
    studio_scene(&rt, "s");
    let (o, auto) = render(&rt, "s", json!({"camera": "c0", "size": [64, 64]}));
    let ev = o["render"]["exposure_ev100"].as_f64().unwrap();
    assert!(ev > 8.0 && ev < 14.0, "{ev}");
    let (_, fixed) = render(
        &rt,
        "s",
        json!({"camera": "c0", "size": [64, 64], "exposure_ev100": ev}),
    );
    assert_eq!(
        auto[0], fixed[0],
        "passing the reported EV back reproduces the image"
    );
    let (_, darker) = render(
        &rt,
        "s",
        json!({"camera": "c0", "size": [64, 64], "exposure_ev100": ev + 1.0}),
    );
    let mean = |png: &[u8]| {
        let (_, _, c, px) = decode(png);
        px.chunks(c).map(luma).sum::<f64>() / (px.len() / c) as f64
    };
    assert!(mean(&darker[0]) < mean(&auto[0]) * 0.9);

    let e = serde_json::to_value(rt.apply_value(json!({"version": 1, "scene": "s", "ops": [],
        "outputs": [{"kind": "render", "camera": "c0", "preset": "neon"}]})))
    .unwrap();
    assert_eq!(e["outputs"][0]["error"]["code"], "INVALID_VALUE");
    assert_eq!(e["outputs"][0]["error"]["path"], "/outputs/0/preset");
}

#[test]
fn batch_queue_slots_do_not_change_results() {
    let mut outputs = Vec::new();
    for slots in [1, 3] {
        let Some(rt) = runtime_with(slots, Config::default()) else {
            return;
        };
        studio_scene(&rt, "s");
        apply(
            &rt,
            json!({"version": 1, "scene": "s", "ops": [
            {"op": "track.set", "node": "box", "path": "rotation_euler_deg",
             "keys": [[0, [0, 0, 0]], [10, [0, 90, 0]]]}]}),
        );
        let (o, pngs) = render(
            &rt,
            "s",
            json!({"cameras": ["c0", "c1", "c2"], "frames": [0, 5],
            "size": [96, 64], "passes": ["color", "depth"]}),
        );
        assert_eq!(o["render"]["slots"], slots);
        // Order: camera x frame x pass.
        let order: Vec<(String, i64, String)> = o["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a["camera"].as_str().unwrap().to_owned(),
                    a["frame"].as_i64().unwrap(),
                    a["pass"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(order[0], ("c0".into(), 0, "color".into()));
        assert_eq!(order[1], ("c0".into(), 0, "depth".into()));
        assert_eq!(order[2], ("c0".into(), 5, "color".into()));
        assert_eq!(order[11], ("c2".into(), 5, "depth".into()));
        // Moving box: one shadow map per frame, shared by the three cameras.
        assert_eq!(o["render"]["shadow_maps_rendered"], 2);
        outputs.push(pngs);
    }
    assert_eq!(outputs[0], outputs[1]);
}
