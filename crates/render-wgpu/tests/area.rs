//! Area lights in renders: brightness, one-sidedness, soft shadows at both qualities, what
//! mirrors show, bounced light, and shadows through glass.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::io::Cursor;
use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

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

struct Picture {
    width: usize,
    rgb: Vec<[f64; 3]>,
}

impl Picture {
    fn at(&self, x: usize, y: usize) -> [f64; 3] {
        self.rgb[y * self.width + x]
    }
    /// Green at a place given as shares of the width and height.
    fn green(&self, x: f64, y: f64) -> f64 {
        let h = self.rgb.len() / self.width;
        self.at((x * self.width as f64) as usize, (y * h as f64) as usize)[1]
    }
}

/// Render `ops` as a new scene seen by camera `cam`, lit by its own lights only.
fn shot(rt: &Runtime, ops: Vec<Value>, look: Value) -> Picture {
    let mut out = json!({"kind": "render", "camera": "cam", "size": [160, 160],
        "preset": "none", "exposure_ev100": 6});
    out.as_object_mut()
        .unwrap()
        .extend(look.as_object().unwrap().clone());
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let scene = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let r = rt.apply_value(
        json!({"version": 1, "scene": format!("s{scene}"), "ops": ops, "outputs": [out]}),
    );
    let v = serde_json::to_value(r).unwrap();
    assert_eq!(v["ok"], true, "{v:#}");
    let o = &v["outputs"][0];
    assert_eq!(o["ok"], true, "{o:#}");
    let png = rt
        .artifact(o["artifacts"][0]["id"].as_str().unwrap())
        .unwrap();
    let mut reader = png::Decoder::new(Cursor::new(&png.bytes[..]))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let step = info.color_type.samples();
    Picture {
        width: info.width as usize,
        rgb: buf[..info.buffer_size()]
            .chunks_exact(step)
            .map(|p| [p[0] as f64, p[1] as f64, p[2] as f64])
            .collect(),
    }
}

fn floor() -> Vec<Value> {
    vec![
        json!({"op": "material.create", "id": "white", "base_color": [0.6, 0.6, 0.6, 1], "roughness": 1}),
        json!({"op": "mesh.plane", "id": "p", "size": [8, 8]}),
        json!({"op": "node.create", "id": "f", "mesh": "p", "material": "white"}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 8, 0], "target": [0, 0, 0],
               "up": [0, 0, -1], "vertical_fov_deg": 28}),
    ]
}

fn with(mut ops: Vec<Value>, more: Value) -> Vec<Value> {
    ops.extend(more.as_array().unwrap().iter().cloned());
    ops
}

/// The floor picture is 4 m wide: share of it for a place in metres.
fn on(x: f64) -> f64 {
    0.5 + x / (2.0 * 8.0 * 14f64.to_radians().tan())
}

#[test]
fn a_small_panel_is_as_bright_as_a_lamp_with_the_same_candela() {
    let Some(rt) = runtime() else { return };
    // Straight ahead a panel sends lumens / pi candela, a bulb lumens / (4 pi).
    let panel = json!([{"op": "light.area", "id": "l", "position": [0, 2, 0], "size": [0.05, 0.05], "lumens": 1000}]);
    let bulb = json!([{"op": "light.point", "id": "l", "position": [0, 2, 0], "lumens": 4000}]);
    for quality in ["standard", "high"] {
        let look = json!({"quality": quality, "bounce": false});
        let a = shot(&rt, with(floor(), panel.clone()), look.clone());
        let b = shot(&rt, with(floor(), bulb.clone()), look);
        let (a0, b0) = (a.green(0.5, 0.5), b.green(0.5, 0.5));
        assert!(b0 > 60.0 && (a0 - b0).abs() <= 2.0, "{quality}: {a0} {b0}");
        // To the side the panel is seen at an angle and gives less.
        let (a1, b1) = (a.green(on(1.7), 0.5), b.green(on(1.7), 0.5));
        assert!(a1 < b1 - 8.0, "{quality}: {a1} {b1}");
    }
}

#[test]
fn it_shines_forwards_only_and_size_does_not_change_its_power() {
    let Some(rt) = runtime() else { return };
    let panel = |extra: Value| {
        let mut l = json!({"op": "light.area", "id": "l", "position": [0, 3, 0], "lumens": 4000});
        l.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        shot(&rt, with(floor(), json!([l])), json!({}))
    };
    let up = panel(json!({"direction": [0, 1, 0]}));
    assert_eq!(up.green(0.5, 0.5), 0.0, "nothing behind it");
    let small = panel(json!({"size": [0.2, 0.2]})).green(0.5, 0.5);
    let big = panel(json!({"size": [0.8, 0.8]})).green(0.5, 0.5);
    assert!(
        small > 50.0 && big < small && big > small * 0.93,
        "{small} {big}"
    );
    // A long strip lights a longer patch along its width: X, or Z when rolled by 90.
    let strip = panel(json!({"size": [3.5, 0.05], "position": [0, 0.8, 0], "lumens": 1500}));
    assert!(strip.green(on(1.2), 0.5) > strip.green(0.5, on(1.2)) + 20.0);
    let turned = panel(
        json!({"size": [3.5, 0.05], "position": [0, 0.8, 0], "lumens": 1500, "roll_deg": 90}),
    );
    assert!(turned.green(0.5, on(1.2)) > turned.green(on(1.2), 0.5) + 20.0);
}

#[test]
fn bigger_panels_cast_softer_shadows_at_both_qualities() {
    let Some(rt) = runtime() else { return };
    let ops = |size: f64, shadows: bool| {
        with(
            floor(),
            json!([
                {"op": "mesh.box", "id": "b", "size": [0.8, 0.05, 6]},
                {"op": "node.create", "id": "bar", "mesh": "b", "translation": [-1.2, 1, 0]},
                {"op": "light.area", "id": "l", "position": [-1.2, 3, 0], "size": [size, 0.3],
                 "lumens": 9000, "shadows": shadows}
            ]),
        )
    };
    for quality in ["standard", "high"] {
        let look = json!({"quality": quality, "bounce": quality == "high", "ao": false});
        let width = |size: f64| {
            let (dark, open) = (
                shot(&rt, ops(size, true), look.clone()),
                shot(&rt, ops(size, false), look.clone()),
            );
            // From the edge of the bar at x = -0.8 outwards.
            let share: Vec<f64> = ((on(-0.75) * 160.0) as usize..160)
                .map(|x| dark.at(x, 80)[1] / open.at(x, 80)[1])
                .collect();
            assert!(
                *share.last().unwrap() > 0.9,
                "{quality}: open floor {share:?}"
            );
            share.iter().filter(|s| **s > 0.35 && **s < 0.9).count()
        };
        let (small, big) = (width(0.05), width(1.2));
        // A pixel is 25 mm and the full soft edge 0.6 m, about half of it in this range.
        // Standard takes the panel for a disc of the same area, 0.68 m across.
        let more = if quality == "high" { 6 } else { 4 };
        assert!(big >= small + more, "{quality}: {small} {big}");
    }
}

#[test]
fn mirrors_show_the_panel_unless_something_hides_it() {
    let Some(rt) = runtime() else { return };
    // A mirror on the floor, seen from the side; the panel stands behind it, facing the camera.
    let ops = |screen: bool| {
        let mut ops = vec![
            json!({"op": "material.create", "id": "mirror", "metallic": 1, "roughness": 0}),
            json!({"op": "material.create", "id": "black", "base_color": [0, 0, 0, 1], "roughness": 1}),
            json!({"op": "mesh.plane", "id": "p", "size": [4, 4]}),
            json!({"op": "node.create", "id": "f", "mesh": "p", "material": "mirror"}),
            json!({"op": "light.area", "id": "l", "position": [0, 1, -3], "direction": [0, 0, 1],
                   "size": [1, 0.6], "lumens": 4000}),
            json!({"op": "camera.look_at", "id": "cam", "eye": [0, 1, 3], "target": [0, 0, 0],
                   "vertical_fov_deg": 40}),
        ];
        if screen {
            // In front of the right half of the panel.
            ops.push(json!({"op": "mesh.box", "id": "b", "size": [1, 1.2, 0.02]}));
            ops.push(
                json!({"op": "node.create", "id": "s", "mesh": "b", "material": "black",
                            "translation": [0.5, 1, -2.5]}),
            );
        }
        ops
    };
    let look = json!({"quality": "high"});
    let open = shot(&rt, ops(false), look.clone());
    assert!(open.green(0.5, 0.5) > 200.0);
    assert!(open.green(0.25, 0.5) < 40.0, "its edge is sharp");
    let half = shot(&rt, ops(true), look);
    assert!(half.green(0.45, 0.5) > 200.0 && half.green(0.55, 0.5) < 40.0);
    // Without tracing the highlight has the same place and shape.
    let fast = shot(&rt, ops(false), json!({}));
    assert!(fast.green(0.5, 0.5) > 200.0 && fast.green(0.25, 0.5) < 40.0);
}

#[test]
fn its_light_bounces_and_is_tinted_by_glass() {
    let Some(rt) = runtime() else { return };
    // A red wall beside the floor, lit by a panel that cannot reach the floor itself.
    let wall = with(
        floor(),
        json!([
            {"op": "material.create", "id": "red", "base_color": [0.8, 0.02, 0.02, 1], "roughness": 1},
            {"op": "mesh.box", "id": "b", "size": [0.1, 3, 6]},
            {"op": "node.create", "id": "w", "mesh": "b", "material": "red", "translation": [-1.5, 1.5, 0]},
            {"op": "light.area", "id": "l", "position": [1.5, 0.01, 0], "direction": [-1, 0.02, 0],
             "size": [2, 0.01], "lumens": 9000}
        ]),
    );
    let p = shot(&rt, wall, json!({"quality": "high", "exposure_ev100": 4}));
    let c = p.at((on(-0.8) * 160.0) as usize, 80);
    assert!(c[0] > 30.0 && c[0] > c[1] * 1.3, "red from the wall: {c:?}");
    let pane = |quality: &str| {
        let ops = with(
            floor(),
            json!([
                {"op": "material.create", "id": "green", "base_color": [0.1, 0.9, 0.2, 1],
                 "transmission": 1, "roughness": 0},
                {"op": "mesh.plane", "id": "q", "size": [1, 1]},
                {"op": "node.create", "id": "pane", "mesh": "q", "material": "green", "translation": [1.2, 1, 0]},
                {"op": "light.area", "id": "l", "position": [1.2, 1.6, 0], "size": [0.2, 0.2], "lumens": 1500}
            ]),
        );
        shot(
            &rt,
            ops,
            json!({"quality": quality, "bounce": quality == "high"}),
        )
    };
    for quality in ["standard", "high"] {
        // Beside the pane as the camera sees it, but in its shadow, which is larger.
        let p = pane(quality);
        let c = p.at((on(0.3) * 160.0) as usize, 80);
        assert!(c[1] > c[0] * 1.8 && c[1] > 25.0, "{quality}: {c:?}");
    }
}

#[test]
fn a_soft_shadow_seen_in_a_mirror_has_no_grain() {
    let Some(rt) = runtime() else { return };
    // A floor with the wide soft shadow of a bar, dark in the picture too, in a mirror
    // that stands at the back.
    let ops = json!([
        {"op": "material.create", "id": "mirror", "metallic": 1, "roughness": 0},
        {"op": "material.create", "id": "dark", "base_color": [0.02, 0.02, 0.02, 1], "roughness": 1},
        {"op": "mesh.plane", "id": "p", "size": [8, 8]},
        {"op": "node.create", "id": "f", "mesh": "p", "material": "dark"},
        {"op": "mesh.box", "id": "m", "size": [6, 3, 0.1]},
        {"op": "node.create", "id": "back", "mesh": "m", "material": "mirror", "translation": [0, 1.5, -2]},
        {"op": "mesh.box", "id": "b", "size": [0.5, 0.05, 6]},
        {"op": "node.create", "id": "bar", "mesh": "b", "material": "dark", "translation": [0, 1.6, 1]},
        {"op": "light.area", "id": "l", "position": [0, 3, 0], "size": [1.5, 1.5], "lumens": 280},
        {"op": "camera.look_at", "id": "cam", "eye": [0, 1.2, 1.5], "target": [0, 0.5, -2],
         "vertical_fov_deg": 20}
    ]);
    let look = json!({"quality": "high", "exposure_ev100": 0});
    let p = shot(&rt, with(vec![], ops), look);
    let (mut grain, mut light, mut lit) = (0.0, 0.0, Vec::new());
    for y in 60..100 {
        for x in 2..158 {
            let g = |x: usize, y: usize| p.at(x, y)[1];
            let around = (g(x - 1, y) + g(x + 1, y) + g(x, y - 1) + g(x, y + 1)) / 4.0;
            grain += (g(x, y) - around).abs();
            light += g(x, y);
            lit.push(g(x, y));
        }
    }
    let (grain, light) = (grain / lit.len() as f64, light / lit.len() as f64);
    let most = lit.iter().copied().fold(0.0, f64::max);
    let least = lit.iter().copied().fold(255.0, f64::min);
    println!("grain {grain}, mean {light}, {least} to {most}");
    assert!(most > least + 40.0, "no shadow in view: {least} to {most}");
    assert!(grain < 0.02 * light, "grain {grain} of {light}");
}

#[test]
fn the_outline_of_glass_has_no_specks() {
    let Some(rt) = runtime() else { return };
    // A tumbler on a table by a window, in a small picture and in one with nine times the
    // pixels: averaged, that shows what the small one should.
    let ops = json!([
        {"op": "material.create", "id": "wood", "base_color": [0.4, 0.25, 0.15, 1], "roughness": 0.8},
        {"op": "material.create", "id": "clear", "transmission": 1, "roughness": 0, "ior": 1.5},
        {"op": "mesh.plane", "id": "p", "size": [2, 2]},
        {"op": "node.create", "id": "table", "mesh": "p", "material": "wood"},
        {"op": "mesh.lathe", "id": "t", "segments": 128, "profile": [[0, 0], [0.03, 0], [0.03, 0],
            [0.036, 0.12], [0.036, 0.12], [0.034, 0.12], [0.034, 0.12], [0.028, 0.01], [0.028, 0.01], [0, 0.01]]},
        {"op": "node.create", "id": "glass", "mesh": "t", "material": "clear"},
        {"op": "light.area", "id": "l", "position": [-0.8, 0.5, 0.1], "target": [0, 0.05, 0],
         "size": [0.7, 0.9], "lumens": 3000},
        {"op": "camera.look_at", "id": "cam", "eye": [0, 0.17, 0.4], "target": [0, 0.055, 0],
         "vertical_fov_deg": 22}
    ]);
    let look =
        |n: u32| json!({"size": [n, n], "bounce": false, "exposure_ev100": 9, "preset": "studio"});
    let small = shot(&rt, with(vec![], ops.clone()), look(160));
    let big = shot(&rt, with(vec![], ops), look(480));
    let mut specks = 0;
    for y in 0..160 {
        for x in 0..160 {
            let sum = (0..9).map(|k| big.at(x * 3 + k % 3, y * 3 + k / 3)[1]);
            specks += ((small.at(x, y)[1] - sum.sum::<f64>() / 9.0).abs() > 25.0) as u32;
        }
    }
    println!("{specks} specks");
    assert!(specks <= 10, "{specks} specks");
}

#[test]
fn the_background_is_shown_as_set_also_through_glass() {
    let Some(rt) = runtime() else { return };
    let ops = vec![
        json!({"op": "material.create", "id": "clear", "base_color": [1, 1, 1, 1], "transmission": 1, "roughness": 0}),
        json!({"op": "mesh.box", "id": "b", "size": [1, 1, 0.1]}),
        json!({"op": "node.create", "id": "pane", "mesh": "b", "material": "clear"}),
        json!({"op": "light.point", "id": "l", "position": [3, 3, 3], "lumens": 800}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 3], "target": [0, 0, 0]}),
    ];
    let srgb = |c: f64| 255.0 * (1.055 * c.powf(1.0 / 2.4) - 0.055);
    // Tone mapper, exposure and quality change nothing.
    for (tonemap, ev, quality) in [
        ("aces", 6, "standard"),
        ("agx", 12, "standard"),
        ("neutral", 2, "high"),
    ] {
        for bg in [[0.0; 3], [0.2, 0.4, 0.1], [1.0; 3]] {
            let look = json!({"background": bg, "tonemap": tonemap, "exposure_ev100": ev, "quality": quality});
            let p = shot(&rt, ops.clone(), look);
            for (k, c) in bg.iter().enumerate() {
                let want = if *c > 0.0 { srgb(*c) } else { 0.0 };
                assert!(
                    (p.at(5, 5)[k] - want).abs() < 1.5,
                    "{bg:?} {tonemap}: {:?}",
                    p.at(5, 5)
                );
            }
            // A pane reflects 8% and passes the rest.
            let (seen, want) = (p.at(80, 80)[1], p.at(5, 5)[1]);
            assert!(
                (seen - want).abs() < 22.0,
                "{bg:?} {tonemap}: {seen} for {want}"
            );
        }
    }
    let r = rt.apply_value(
        json!({"version": 1, "scene": "bad", "ops": ops, "outputs": [
        {"kind": "render", "camera": "cam", "background": [0, 2, 0]}]}),
    );
    let v = serde_json::to_value(r).unwrap();
    assert_eq!(
        v["outputs"][0]["error"]["path"], "/outputs/0/background/1",
        "{v:#}"
    );
}

#[test]
fn a_sculpt_keeps_its_colours_in_every_renderer_and_through_glb() {
    let Some(rt) = runtime() else { return };
    let ops = vec![
        json!({"op": "material.create", "id": "white", "base_color": [1, 1, 1, 1], "roughness": 1}),
        json!({"op": "mesh.sculpt", "id": "m", "color": [0.8, 0.02, 0.02], "detail": 32, "parts": [
            {"at": [-0.4, 0, 0], "radius": 0.3},
            {"at": [0.4, 0, 0], "radius": 0.3, "color": [0.02, 0.8, 0.02]},
            {"at": [-0.4, 0, 0.3], "radius": 0.12, "color": [0.02, 0.02, 0.8], "paint": true}]}),
        json!({"op": "node.create", "id": "n", "mesh": "m", "material": "white"}),
        json!({"op": "light.point", "id": "l", "position": [0, 0, 4], "lumens": 8000}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 3], "target": [0, 0, 0]}),
    ];
    let check = |p: &Picture, what: &str| {
        // Which channel wins at the painted spot, above it, and on the other ball.
        for (x, y, want) in [(53, 80, 2), (53, 62, 0), (107, 80, 1)] {
            let c = p.at(x, y);
            let top = (0..3).max_by(|a, b| c[*a].total_cmp(&c[*b])).unwrap();
            assert!(top == want && c[top] > 40.0, "{what} ({x}, {y}): {c:?}");
        }
    };
    let direct = shot(&rt, ops.clone(), json!({}));
    check(&direct, "drawn");
    // Traced: seen through a pane that neither bends nor mirrors.
    let pane = with(
        ops.clone(),
        json!([{"op": "material.create", "id": "g", "base_color": [1, 1, 1, 1], "transmission": 1, "roughness": 0, "ior": 1},
               {"op": "mesh.box", "id": "p", "size": [4, 4, 0.01]},
               {"op": "node.create", "id": "pane", "mesh": "p", "material": "g", "translation": [0, 0, 1]}]),
    );
    let traced = shot(&rt, pane, json!({}));
    check(&traced, "traced");
    let (a, b) = (direct.at(107, 80), traced.at(107, 80));
    assert!((a[1] - b[1]).abs() < 4.0, "{a:?} {b:?}");
    let glb = |scene: &str, ops: Value| {
        let r = rt.apply_value(json!({"version": 1, "scene": scene, "ops": ops,
            "outputs": [{"kind": "export", "format": "glb", "inline": true}]}));
        serde_json::to_value(r).unwrap()["outputs"][0]["artifacts"][0]["data_base64"].clone()
    };
    let data = glb("out", json!(ops));
    let back = vec![
        json!({"op": "scene.import", "format": "glb", "data_base64": data}),
        json!({"op": "light.point", "id": "lamp", "position": [0, 0, 4], "lumens": 8000}),
        json!({"op": "camera.look_at", "id": "eye", "eye": [0, 0, 3], "target": [0, 0, 0]}),
    ];
    check(&shot(&rt, back, json!({"camera": "eye"})), "imported");
}

#[test]
fn a_scene_keeps_its_look() {
    let Some(rt) = runtime() else { return };
    let run = |ops: Value, out: Value| {
        let r =
            rt.apply_value(json!({"version": 1, "scene": "look", "ops": ops, "outputs": [out]}));
        serde_json::to_value(r).unwrap()
    };
    let base = json!([{"op": "mesh.box", "id": "b"}, {"op": "node.create", "id": "n", "mesh": "b"},
        {"op": "camera.look_at", "id": "cam", "eye": [0, 1, 4], "target": [0, 0, 0]}]);
    let plain = json!({"kind": "render", "camera": "cam", "size": [64, 48]});
    let first = run(base, plain.clone());
    // Everything left out of the request comes from the scene; what is given wins.
    let look = json!({"op": "render.settings", "camera": "cam", "size": [64, 48], "preset": "none",
                      "background": [1, 1, 1], "tonemap": "agx", "exposure_ev100": 9});
    let saved = run(json!([look]), json!({"kind": "render"}));
    let art = |v: &Value| v["outputs"][0]["artifacts"][0]["id"].clone();
    assert_eq!(saved["outputs"][0]["ok"], true, "{saved:#}");
    assert_eq!(saved["outputs"][0]["render"]["exposure_ev100"], 9.0);
    let full = json!({"kind": "render", "camera": "cam", "size": [64, 48], "preset": "none",
                      "background": [1, 1, 1], "tonemap": "agx", "exposure_ev100": 9});
    let cleared = run(json!([{"op": "render.settings"}]), full);
    let bytes = |v: &Value| {
        rt.artifact(art(v).as_str().unwrap())
            .unwrap()
            .bytes
            .to_vec()
    };
    assert!(bytes(&saved) == bytes(&cleared));
    assert_eq!(cleared["scene_hash"], first["scene_hash"]);
    assert!(bytes(&run(json!([]), plain)) == bytes(&first));
    // Mistakes are found where they are made.
    for (field, value, code) in [
        ("camera", json!("nope"), "UNKNOWN_CAMERA"),
        ("tonemap", json!("film"), "INVALID_VALUE"),
        ("size", json!([0, 5]), "INVALID_VALUE"),
    ] {
        let mut op = json!({"op": "render.settings"});
        op[field] = value;
        let e = run(json!([op]), json!({"kind": "inspect"}));
        assert_eq!(e["error"]["code"], code, "{e:#}");
        assert_eq!(e["error"]["path"], format!("/ops/0/{field}"));
    }
}

#[test]
fn agx_shows_colours_as_blender_does() {
    let Some(rt) = runtime() else { return };
    // Linear light, and what Blender 4.0.2 makes of it in 8 bits.
    for (light, want) in [
        ([0.473, 0.178, 0.005], [173.2, 112.3, 10.9]),
        ([0.18, 0.18, 0.18], [117.6, 117.6, 117.6]),
        ([0.02, 0.02, 0.02], [31.9, 31.9, 31.9]),
        ([1.0, 1.0, 1.0], [196.6, 196.6, 196.6]),
        ([0.05, 0.3, 0.1], [71.8, 142.1, 88.6]),
        ([0.1, 0.15, 0.6], [92.2, 120.0, 183.1]),
        ([1.5, 0.3, 0.1], [222.8, 147.8, 118.8]),
        ([0.6, 0.05, 0.05], [189.4, 70.6, 62.6]),
    ] {
        let ops = vec![
            json!({"op": "material.create", "id": "m", "base_color": [0, 0, 0, 1], "roughness": 1, "emissive": light}),
            json!({"op": "mesh.box", "id": "b", "size": [4, 4, 0.1]}),
            json!({"op": "node.create", "id": "n", "mesh": "b", "material": "m"}),
            json!({"op": "light.point", "id": "l", "position": [0, 0, -9], "lumens": 1}),
            json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 3], "target": [0, 0, 0]}),
        ];
        let c = shot(&rt, ops, json!({"tonemap": "agx"})).at(80, 80);
        for k in 0..3 {
            // The darkest channel of a strong colour is where the fit is worst.
            let near = if want[k] < 20.0 { 10.0 } else { 7.0 };
            assert!(
                (c[k] - want[k]).abs() < near,
                "{light:?}: {c:?}, not {want:?}"
            );
        }
    }
}

#[test]
fn a_light_can_be_left_out_of_reflections() {
    let Some(rt) = runtime() else { return };
    // A mirror on the floor shows the panel above it; the matt floor around is lit by it.
    let scene = |reflections: bool| {
        let mut ops = floor();
        ops.extend([
            json!({"op":"material.create","id":"chrome","base_color":[0.9,0.9,0.9,1],"metallic":1,"roughness":0.05}),
            json!({"op":"mesh.plane","id":"q","size":[3,3]}),
            json!({"op":"node.create","id":"m","mesh":"q","material":"chrome","translation":[0,0.01,0]}),
            json!({"op":"camera.look_at","id":"cam","eye":[0,3,5],"target":[0,0,0],"vertical_fov_deg":60}),
            json!({"op":"light.area","id":"w","position":[0,3,-4],"direction":[0,-0.6,0.8],"size":[3,3],
                   "lumens":4000,"reflections":reflections}),
        ]);
        ops
    };
    for look in [
        json!({}),
        json!({"quality":"high"}),
        json!({"quality":"final","samples":16}),
    ] {
        let (with, without) = (
            shot(&rt, scene(true), look.clone()),
            shot(&rt, scene(false), look.clone()),
        );
        let mirror = [with.green(0.5, 0.5), without.green(0.5, 0.5)];
        assert!(mirror[0] > mirror[1] + 60.0, "{look}: {mirror:?}");
        let matt = [with.green(0.05, 0.6), without.green(0.05, 0.6)];
        assert!(
            matt[1] > 20.0 && (matt[0] - matt[1]).abs() < 12.0,
            "{look}: {matt:?}"
        );
    }
}
