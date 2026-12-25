//! What shows through: `opacity`, `alpha_blend`, `node.fade`, and glass that colours with depth.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::io::Cursor;
use std::sync::Arc;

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

/// Light at the pixels of a picture's middle, as it was before the screen's curve. The neutral
/// tone mapping leaves what is not bright as it is, but for a share of black it takes off.
fn light(png: &[u8]) -> Vec<f64> {
    let (w, h, c, v) = decode(png);
    let (w, h) = (w as usize, h as usize);
    let mut out = Vec::new();
    for y in h / 4..h * 3 / 4 {
        for x in w / 4..w * 3 / 4 {
            for k in 0..3 {
                let s = f64::from(v[(y * w + x) * c + k]) / 255.0;
                out.push(if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                });
            }
        }
    }
    out
}

/// Glowing stripes behind whatever `ops` put in front, without any other light.
fn glowing(rt: &Runtime, scene: &str, ops: Value) -> Vec<f64> {
    let mut all = vec![
        json!({"op": "material.create", "id": "ma", "base_color": [0, 0, 0, 1], "roughness": 1, "emissive": [0.6, 0.3, 0.1]}),
        json!({"op": "material.create", "id": "mb", "base_color": [0, 0, 0, 1], "roughness": 1, "emissive": [0.1, 0.4, 0.6]}),
        json!({"op": "material.create", "id": "front", "base_color": [0, 0, 0, 1], "roughness": 1, "emissive": [0.3, 0.5, 0.2]}),
        json!({"op": "material.create", "id": "core", "base_color": [0, 0, 0, 1], "roughness": 1, "emissive": [0.6, 0, 0]}),
        json!({"op": "mesh.box", "id": "half", "size": [3, 6, 0.1]}),
        json!({"op": "mesh.box", "id": "pane", "size": [2.6, 2.6, 0.5]}),
        json!({"op": "mesh.sphere", "id": "ball", "radius": 0.2}),
        json!({"op": "node.create", "id": "left", "mesh": "half", "material": "ma", "translation": [-1.5, 0, -1]}),
        json!({"op": "node.create", "id": "right", "mesh": "half", "material": "mb", "translation": [1.5, 0, -1]}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 40], "target": [0, 0, 0], "vertical_fov_deg": 4}),
    ];
    all.extend(ops.as_array().unwrap().iter().cloned());
    apply(rt, json!({"version": 1, "scene": scene, "ops": all}));
    let out = json!({"camera": "cam", "size": [64, 64], "preset": "none", "ao": false, "glow": false,
                     "tonemap": "neutral", "frames": [0]});
    light(&render(rt, scene, out).1[0])
}

/// Largest difference from `a` x (1 - k) + `b` x k.
fn off(seen: &[f64], a: &[f64], b: &[f64], k: f64) -> f64 {
    let want = a.iter().zip(b).map(|(a, b)| a * (1.0 - k) + b * k);
    seen.iter()
        .zip(want)
        .map(|(s, w)| (s - w).abs())
        .fold(0.0, f64::max)
}

#[test]
fn what_has_faded_shows_its_share_and_not_its_insides() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let thing = json!({"op": "node.create", "id": "thing", "mesh": "pane", "material": "front"});
    let inside = json!({"op": "node.create", "id": "in", "mesh": "ball", "material": "core", "parent": "thing"});
    let bare = glowing(&rt, "bare", json!([]));
    let solid = glowing(&rt, "solid", json!([thing, inside]));
    for k in [0.7, 0.25] {
        let fade = json!({"op": "node.fade", "node": "thing", "opacity": k});
        let seen = glowing(&rt, &format!("fade{k}"), json!([thing, inside, fade]));
        let d = off(&seen, &bare, &solid, k);
        assert!(d < 0.02, "faded to {k}: off by {d}");
    }
    let gone = json!({"op": "node.fade", "node": "thing", "keys": [[0, 0], [10, 1]]});
    assert_eq!(glowing(&rt, "gone", json!([thing, inside, gone])), bare);
    // A material that is see-through shows both of its sides, and what is between them.
    let see = json!({"op": "material.update", "id": "front", "opacity": 0.5});
    let seen = glowing(&rt, "see", json!([thing, inside, see]));
    let twice = off(&seen[..12], &bare[..12], &solid[..12], 0.75);
    assert!(twice < 0.02, "two sides: off by {twice}");
    let middle = (16 * 32 + 16) * 3;
    assert!(seen[middle] > 0.3, "the core shows red: {}", seen[middle]);
}

#[test]
fn a_picture_with_soft_alpha_blends_softly() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let card = |alpha: &str| {
        json!([
            {"op": "material.nodes", "id": "soft", "base_color": "vec3(0,0,0)", "emissive": "vec3(0.3,0.5,0.2)",
             "roughness": "1", "alpha": alpha, "alpha_blend": true, "size": 256},
            {"op": "mesh.plane", "id": "sheet", "size": [3, 3]},
            {"op": "node.create", "id": "card", "mesh": "sheet", "material": "soft", "rotation_euler_deg": [90, 0, 0]}
        ])
    };
    let bare = glowing(&rt, "bare", json!([]));
    let solid = glowing(&rt, "solid", card("1"));
    let third = glowing(&rt, "third", card("0.3"));
    assert!(off(&third, &bare, &solid, 0.3) < 0.02);
    // From one side to the other it covers more and more, never in one step.
    let slope = glowing(&rt, "slope", card("uv.x"));
    let share = |x: usize| {
        let i = (16 * 32 + x) * 3 + 1;
        (slope[i] - bare[i]) / (solid[i] - bare[i])
    };
    let (a, b, c) = (share(2), share(9), share(14));
    assert!(
        a > 0.05 && a + 0.05 < b && b + 0.03 < c && c < 0.6,
        "{a} {b} {c}"
    );
}

#[test]
fn glass_takes_more_colour_the_thicker_it_is() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let block = |deep: f64| {
        json!([
            {"op": "material.create", "id": "g", "base_color": [1, 1, 1, 1], "roughness": 0, "transmission": 1,
             "ior": 1, "attenuation_color": [0.8, 0.4, 0.6], "attenuation_distance": 0.25},
            {"op": "mesh.box", "id": "b", "size": [3, 3, deep]},
            {"op": "node.create", "id": "block", "mesh": "b", "material": "g"}
        ])
    };
    // What neutral tone mapping takes off dark colours.
    let shown = |c: [f64; 3]| {
        let x = c[0].min(c[1]).min(c[2]);
        c.map(|c| c - if x < 0.08 { x - 6.25 * x * x } else { 0.04 })
    };
    for (scene, deep) in [("one", 0.25), ("two", 0.5), ("none", 0.001)] {
        let seen = glowing(&rt, scene, block(deep));
        let k = [0.8f64, 0.4, 0.6].map(|c| c.powf(deep / 0.25));
        let want = shown([0.6 * k[0], 0.3 * k[1], 0.1 * k[2]]);
        for (i, s) in seen.iter().enumerate().take(12) {
            let want = want[i % 3];
            assert!((s - want).abs() < 0.006, "{deep} m, {i}: {s} for {want}");
        }
    }
}

/// How much of the sun gets through to the floor, from the light there with, without and
/// behind a solid thing.
#[test]
fn shadows_are_as_faint_as_what_casts_them() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let floor = |scene: &str, lid: Value| {
        let mut ops = vec![
            json!({"op": "mesh.plane", "id": "f", "size": [20, 20]}),
            json!({"op": "mesh.box", "id": "l", "size": [6, 0.1, 6]}),
            json!({"op": "mesh.box", "id": "l2", "size": [6, 0.1, 6]}),
            json!({"op": "node.create", "id": "floor", "mesh": "f"}),
            json!({"op": "light.directional", "id": "sun", "direction": [0, -1, 0.001], "lux": 20000}),
            json!({"op": "camera.look_at", "id": "cam", "eye": [0, 1.5, 2], "target": [0, 0, 0], "vertical_fov_deg": 10}),
        ];
        ops.extend(lid.as_array().unwrap().iter().cloned());
        apply(&rt, json!({"version": 1, "scene": scene, "ops": ops}));
        let out = json!({"camera": "cam", "size": [32, 32], "preset": "none", "ao": false, "tonemap": "neutral",
                         "exposure_ev100": 13, "frames": [0]});
        let all = light(&render(&rt, scene, out).1[0]);
        all.iter().sum::<f64>() / all.len() as f64
    };
    let lid = |extra: Value| {
        let mut all = vec![
            json!({"op": "node.create", "id": "lid", "mesh": "l", "translation": [0, 3, 0]}),
            json!({"op": "node.create", "id": "lid2", "mesh": "l2", "parent": "lid", "translation": [0, 0.5, 0]}),
        ];
        all.push(extra);
        json!(all)
    };
    let open = floor("open", json!([]));
    let shut = floor(
        "shut",
        lid(json!({"op": "node.fade", "node": "lid", "opacity": 1})),
    );
    assert!(shut < open * 0.3, "{open} {shut}");
    let half = floor(
        "half",
        lid(json!({"op": "node.fade", "node": "lid", "opacity": 0.5})),
    );
    let share = (half - shut) / (open - shut);
    assert!(
        (share - 0.5).abs() < 0.08,
        "half gone, it lets {share} through"
    );
}

/// The soft edge of a picture is the average over each pixel, as in a picture eight times as large.
#[test]
fn the_edge_of_a_sticker_is_clean() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let dot = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><circle cx='4.5' cy='4.5' r='4' fill='#fff'/></svg>";
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"material.create","id":"m","base_color":[0.7,0.02,0.02,1],"roughness":0.5},
        {"op":"node.create","id":"n","mesh":"b","material":"m","rotation_euler_deg":[0,20,0]},
        {"op":"node.decal","id":"d","node":"n","svg":dot,"width":0.8},
        {"op":"light.sun","id":"sun","elevation_deg":45,"azimuth_deg":30},
        {"op":"camera.look_at","id":"c","eye":[0,0.3,4],"target":[0,0,0],"vertical_fov_deg":18}
    ]);
    apply(&rt, json!({"version":1,"scene":"s","ops":ops}));
    // Green tells white from red.
    let [small, large] = [72, 576].map(|size| {
        let out = json!({"camera":"c","size":[size,size],"quality":"high"});
        let (_, _, c, v) = decode(&render(&rt, "s", out).1[0]);
        v.into_iter().skip(1).step_by(c).collect::<Vec<u16>>()
    });
    let mut off = 0;
    for y in 0..72 {
        for x in 0..72 {
            let mut sum = 0;
            for k in 0..64 {
                sum += u32::from(large[(y * 8 + k / 8) * 576 + x * 8 + k % 8]);
            }
            let own = f64::from(small[y * 72 + x]);
            off += usize::from((own - f64::from(sum) / 64.0).abs() > 60.0);
        }
    }
    assert!(off < 12, "{off} pixels are far off");
}
