//! Glass (`transmission`, `ior`) and traced reflections.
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

/// Mean colour of a rectangle (left, top, right, bottom) of an image.
fn mean(png: &[u8], [x0, y0, x1, y1]: [usize; 4]) -> [f64; 3] {
    let (w, _, c, v) = decode(png);
    let mut sum = [0.0; 3];
    for y in y0..y1 {
        for x in x0..x1 {
            for (k, s) in sum.iter_mut().enumerate() {
                *s += v[(y * w as usize + x) * c + k] as f64;
            }
        }
    }
    sum.map(|s| s / ((x1 - x0) * (y1 - y0)) as f64)
}

/// A striped wall behind whatever `ops` puts in front, seen from the front at 128 x 128.
fn striped(rt: &Runtime, scene: &str, ops: Value, out: Value) -> (Value, Vec<Vec<u8>>) {
    let mut all = vec![
        json!({"op": "material.create", "id": "white", "base_color": [0.8, 0.8, 0.8, 1], "roughness": 1}),
        json!({"op": "material.create", "id": "blue", "base_color": [0.05, 0.1, 0.8, 1], "roughness": 1}),
        json!({"op": "mesh.box", "id": "half", "size": [3, 6, 0.1]}),
        json!({"op": "node.create", "id": "left", "mesh": "half", "material": "white", "translation": [-1.5, 0, -1]}),
        json!({"op": "node.create", "id": "right", "mesh": "half", "material": "blue", "translation": [1.5, 0, -1]}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 4], "target": [0, 0, 0]}),
    ];
    all.extend(ops.as_array().unwrap().iter().cloned());
    apply(rt, json!({"version": 1, "scene": scene, "ops": all}));
    let mut o = json!({"camera": "cam", "size": [128, 128]});
    for (k, v) in out.as_object().unwrap() {
        o[k] = v.clone();
    }
    render(rt, scene, o)
}

fn glass(id: &str, extra: Value) -> Value {
    let mut m = json!({"op": "material.create", "id": id, "base_color": [1, 1, 1, 1],
                       "roughness": 0, "transmission": 1});
    for (k, v) in extra.as_object().unwrap() {
        m[k] = v.clone();
    }
    m
}

#[test]
fn a_thin_pane_shows_what_is_behind_it_unbent() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // `ior` 1 bends and mirrors nothing: such a pane cannot be seen at all.
    let pane = |ior: f64| {
        json!([glass("g", json!({"ior": ior})), {"op": "mesh.box", "id": "p", "size": [1.5, 1.5, 0.01]},
               {"op": "node.create", "id": "pane", "mesh": "p", "material": "g"}])
    };
    let out = json!({"preset": "none", "ao": false, "passes": ["color", "object_id"]});
    let (_, none) = striped(&rt, "none", json!([]), out.clone());
    let (_, clear) = striped(&rt, "clear", pane(1.0), out.clone());
    let (o, real) = striped(&rt, "real", pane(1.5), out);
    let (a, b) = (decode(&none[0]).3, decode(&clear[0]).3);
    let worst = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(worst <= Some(3), "invisible pane differs by {worst:?}");
    // The pane is still an object of its own for everything but the eye.
    assert_eq!(o["render"]["traced_objects"], 1);
    let ids = decode(&real[1]).3;
    assert!(ids[64 * 128 + 64] > 0 && ids[64 * 128 + 64] != ids[64 * 128 + 4]);
    // Real glass takes 4% at each side, twice.
    let at = [40, 50, 60, 78];
    let (bare, seen) = (mean(&none[0], at)[0], mean(&real[0], at)[0]);
    assert!(seen < bare - 1.0 && seen > bare * 0.9, "{bare} -> {seen}");
}

#[test]
fn glass_shows_the_background_and_the_fading_floor_as_they_are() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    for tonemap in ["aces", "neutral", "agx"] {
        let shot = |with: bool| {
            let scene = format!("bg{tonemap}{with}");
            // The floor's size follows the scene's: the boxes reach further than the pane.
            let mut ops = vec![
                json!({"op": "mesh.box", "id": "b", "size": [0.4, 2.2, 0.4]}),
                json!({"op": "node.create", "id": "box", "mesh": "b", "translation": [-1.6, 1.1, 0]}),
                json!({"op": "node.create", "id": "box2", "mesh": "b", "translation": [1.6, 1.1, 0]}),
                json!({"op": "camera.look_at", "id": "cam", "eye": [0, 1, 6], "target": [0, 0.8, 0]}),
            ];
            if with {
                ops.push(glass("g", json!({"ior": 1.0})));
                ops.push(json!({"op": "mesh.box", "id": "p", "size": [2, 2, 0.01]}));
                ops.push(
                    json!({"op": "node.create", "id": "pane", "mesh": "p", "material": "g",
                                "translation": [0, 1.01, 0]}),
                );
            }
            apply(&rt, json!({"version": 1, "scene": &scene, "ops": ops}));
            render(
                &rt,
                &scene,
                json!({"camera": "cam", "size": [128, 128], "ground": true, "ao": false,
                       "tonemap": tonemap, "preset": "flat"}),
            )
            .1
            .remove(0)
        };
        let (bare, seen) = (shot(false), shot(true));
        // Sky at the top, floor fading out below it, down to the pane's foot.
        for y in (30..84).step_by(6) {
            let at = [56, y, 72, y + 4];
            let (a, b) = (mean(&bare, at), mean(&seen, at));
            for k in 0..3 {
                assert!((a[k] - b[k]).abs() < 4.0, "{tonemap} row {y}: {a:?} {b:?}");
            }
        }
    }
}

#[test]
fn a_glass_ball_turns_the_picture_round() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let ball = |ior: f64| {
        // Far enough from the wall for the light to cross over.
        let ops = json!([glass("g", json!({"ior": ior})), {"op": "mesh.sphere", "id": "s", "radius": 0.6},
                         {"op": "node.create", "id": "ball", "mesh": "s", "material": "g", "translation": [0, 0, 1]}]);
        let (_, png) = striped(&rt, &format!("ball{ior}"), ops, json!({}));
        let blue = |at| {
            let c = mean(&png[0], at);
            c[2] - c[0]
        };
        // Left and right inside the ball, half way to its edge.
        (blue([50, 60, 56, 68]), blue([72, 60, 78, 68]))
    };
    let (l, r) = ball(1.0);
    assert!(r > l + 60.0, "no bending: blue on the right, {l} {r}");
    let (l, r) = ball(1.5);
    assert!(l > r + 60.0, "a lens swaps the sides, {l} {r}");
}

/// Surfaces nearer to each other than a ray's first step off them were met in turns for ever,
/// and came out black.
#[test]
fn water_may_touch_its_glass() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let block = |name: &str, water: Value| {
        let mut ops = json!([
            glass("g", json!({})),
            glass("w", json!({"ior": 1.33})),
            {"op": "mesh.box", "id": "outer", "size": [0.5, 2, 2]},
            {"op": "node.create", "id": "a", "mesh": "outer", "material": "g", "translation": [0, 0, 0]}
        ]);
        ops.as_array_mut()
            .unwrap()
            .extend(water.as_array().unwrap().iter().cloned());
        let (_, p) = striped(&rt, name, ops, json!({"quality": "standard"}));
        mean(&p[0], [40, 50, 60, 78])
    };
    let alone = block("alone", json!([]));
    assert!(alone[1] > 100.0, "{alone:?}");
    // Just inside each other, just apart, and exactly touching.
    for (k, gap) in [-2e-5, 2e-5, 0.0].into_iter().enumerate() {
        let with = block(
            &format!("with{k}"),
            json!([
                {"op": "mesh.box", "id": "inner", "size": [0.5, 2, 0.5]},
                {"op": "node.create", "id": "b", "mesh": "inner", "material": "w",
                 "translation": [0, 0, 1.25 + gap]}
            ]),
        );
        assert!(with[1] > alone[1] * 0.85, "{gap}: {with:?} for {alone:?}");
    }
}

#[test]
fn colour_deepens_by_object_not_by_surface() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A closed slab is crossed at two surfaces, a plane at one: the same tint once each.
    let through = |name: &str, mesh: Value| {
        let mut m = mesh;
        m["id"] = json!("m");
        let ops = json!([glass("g", json!({"base_color": [0.5, 0.5, 0.5, 1], "ior": 1.0})), m,
            {"op": "node.create", "id": "pane", "mesh": "m", "material": "g",
             "rotation_euler_deg": if name == "plane" { [90, 0, 0] } else { [0, 0, 0] }}]);
        let (_, png) = striped(&rt, name, ops, json!({"tonemap": "neutral", "ao": false}));
        mean(&png[0], [48, 56, 60, 72])[0]
    };
    let slab = through("slab", json!({"op": "mesh.box", "size": [1.5, 1.5, 0.1]}));
    let plane = through("plane", json!({"op": "mesh.plane", "size": [1.5, 1.5]}));
    assert!((slab - plane).abs() < 3.0, "slab {slab}, plane {plane}");
}

#[test]
fn frosted_glass_blurs() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let edge = |rough: f64| {
        let ops = json!([glass("g", json!({"roughness": rough})),
            {"op": "mesh.box", "id": "p", "size": [1.5, 1.5, 0.02]},
            {"op": "node.create", "id": "pane", "mesh": "p", "material": "g"}]);
        let (_, png) = striped(&rt, &format!("r{rough}"), ops, json!({}));
        mean(&png[0], [58, 56, 62, 72])[0] - mean(&png[0], [66, 56, 70, 72])[0]
    };
    let (sharp, soft) = (edge(0.0), edge(0.5));
    assert!(sharp > 60.0 && soft < sharp * 0.6, "{sharp} -> {soft}");
}

#[test]
fn glass_casts_a_tinted_shadow_and_lets_lamps_through() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    for (light, bounce) in [("sun", false), ("sun", true), ("lamp", false)] {
        // A sheet high over a white floor, looked at from below it.
        let floor = |material: Value| {
            let scene = format!("{light}{bounce}{}", material["id"]);
            let lamp = if light == "sun" {
                json!({"op": "light.directional", "id": "l", "direction": [0, -1, 0]})
            } else {
                json!({"op": "light.point", "id": "l", "position": [0, 4, 0], "lumens": 8000})
            };
            apply(
                &rt,
                json!({"version": 1, "scene": &scene, "ops": [
                    material,
                    {"op": "material.create", "id": "white", "base_color": [0.8, 0.8, 0.8, 1], "roughness": 1},
                    {"op": "mesh.box", "id": "f", "size": [6, 0.1, 6]},
                    {"op": "mesh.box", "id": "s", "size": [1.5, 0.05, 1.5]},
                    {"op": "node.create", "id": "floor", "mesh": "f", "material": "white"},
                    {"op": "node.create", "id": "sheet", "mesh": "s", "material": material["id"],
                     "translation": [0, 2, 0]},
                    lamp,
                    {"op": "camera.look_at", "id": "cam", "eye": [0, 1.4, 3], "target": [0, 0, 0]}
                ]}),
            );
            let (_, png) = render(
                &rt,
                &scene,
                json!({"camera": "cam", "size": [96, 96], "preset": "none", "ao": false,
                       "bounce": bounce, "exposure_ev100": if light == "sun" { 14 } else { 7 }}),
            );
            mean(&png[0], [44, 46, 52, 50])
        };
        let clear = floor(glass("clear", json!({})));
        let red = floor(glass("red", json!({"base_color": [0.9, 0.05, 0.05, 1]})));
        let solid = floor(json!({"op": "material.create", "id": "solid"}));
        let what =
            format!("{light} bounce {bounce}: clear {clear:?}, red {red:?}, solid {solid:?}");
        assert!(clear[1] > solid[1] + 60.0, "{what}");
        assert!(red[0] > red[1] + 50.0 && red[0] > solid[0] + 50.0, "{what}");
    }
}

#[test]
fn mirrors_show_each_other_and_only_what_is_really_there() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A long mirror along the floor's edge. A red box stands behind its left end only, on
    // the camera's side; the mirror's right end must not show it.
    apply(
        &rt,
        json!({"version": 1, "scene": "m", "ops": [
            {"op": "material.create", "id": "mirror", "base_color": [1, 1, 1, 1], "metallic": 1, "roughness": 0},
            {"op": "material.create", "id": "red", "base_color": [0.9, 0.02, 0.02, 1]},
            {"op": "mesh.box", "id": "long", "size": [4, 1, 0.1]},
            {"op": "mesh.box", "id": "cube", "size": [0.8, 1, 0.1]},
            {"op": "node.create", "id": "front", "mesh": "long", "material": "mirror"},
            {"op": "node.create", "id": "target", "mesh": "cube", "material": "red", "translation": [-1.2, 0, 1]},
            {"op": "light.directional", "id": "l", "direction": [0, -0.3, 1]},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 2.5, 4], "target": [0, 0, 0]}
        ]}),
    );
    let shot = |on: bool| {
        render(
            &rt,
            "m",
            json!({"camera": "cam", "size": [160, 96], "reflections": on, "passes": ["color", "object_id"]}),
        )
        .1
    };
    let (off, on) = (shot(false), shot(true));
    let ids = decode(&on[1]).3;
    assert_eq!(decode(&off[1]).3, ids, "IDs unchanged");
    let red = |png: &[u8], right: bool| {
        let (w, _, c, v) = decode(png);
        let own = ids[40 * 160 + 80];
        (0..ids.len())
            .filter(|i| ids[*i] == own && (i % w as usize >= 80) == right)
            .filter(|i| v[i * c] > v[i * c + 1] + 60)
            .count()
    };
    assert_eq!(red(&off[0], false), 0);
    assert!(red(&on[0], false) > 100, "{}", red(&on[0], false));
    assert_eq!(red(&on[0], true), 0, "nothing red on the right");
}

#[test]
fn normal_maps_lean_the_same_way_seen_directly_and_in_a_mirror() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // glTF: red leans the surface towards +u, green up the image (towards -v).
    for (rgb, bright) in [
        ([210u8, 128, 218], [1.0, 0.0]),
        ([128, 210, 218], [0.0, -1.0]),
    ] {
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 2, 2);
            e.set_color(png::ColorType::Rgb);
            e.write_header()
                .unwrap()
                .write_image_data(&rgb.repeat(4))
                .unwrap();
        }
        let tex = base64(&png);
        let shot = |k: usize, side: f64| {
            let scene = format!("n{}{k}{}", rgb[0], side > 0.0);
            // u runs along +X of the plane, v along +Z.
            let from = [bright[0] * side, 1.0, bright[1] * side];
            apply(
                &rt,
                json!({"version": 1, "scene": &scene, "ops": [
                    {"op": "texture.create", "id": "t", "data_base64": tex},
                    {"op": "material.create", "id": "bumpy", "normal_texture": "t", "roughness": 1},
                    {"op": "material.create", "id": "mirror", "base_color": [1, 1, 1, 1], "metallic": 1, "roughness": 0},
                    {"op": "mesh.plane", "id": "p", "size": [2, 2]},
                    {"op": "node.create", "id": "n", "mesh": "p", "material": "bumpy"},
                    {"op": "node.create", "id": "m", "mesh": "p", "material": "mirror",
                     "translation": [0, 1, -1], "rotation_euler_deg": [90, 0, 0]},
                    {"op": "light.directional", "id": "l", "shadows": false,
                     "direction": from.map(|v: f64| -v)},
                    {"op": "camera.look_at", "id": "cam", "eye": [0, 1.2, 2.5], "target": [0, 0.4, 0]}
                ]}),
            );
            let (_, png) = render(
                &rt,
                &scene,
                json!({"camera": "cam", "size": [96, 96], "preset": "none", "reflections": true,
                       "ao": false, "exposure_ev100": 14}),
            );
            // The plane itself, and its image in the mirror above.
            (
                mean(&png[0], [44, 66, 52, 72]),
                mean(&png[0], [44, 40, 52, 44]),
            )
        };
        let (lit, dark) = (shot(0, 1.0), shot(1, -1.0));
        assert!(
            lit.0[1] > dark.0[1] + 50.0,
            "direct {rgb:?}: {lit:?} {dark:?}"
        );
        assert!(
            lit.1[1] > dark.1[1] + 50.0,
            "mirrored {rgb:?}: {lit:?} {dark:?}"
        );
        assert!((lit.0[1] - lit.1[1]).abs() < 12.0, "{rgb:?}: {lit:?}");
    }
}

fn base64(data: &[u8]) -> String {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    data.chunks(3)
        .flat_map(|c| {
            let v = c.iter().fold(0u32, |v, b| v << 8 | *b as u32) << (8 * (3 - c.len()));
            (0..4).map(move |k| {
                if k <= c.len() {
                    SET[(v >> (18 - 6 * k) & 63) as usize] as char
                } else {
                    '='
                }
            })
        })
        .collect()
}

#[test]
fn what_shows_through_glass_is_counted_apart_from_what_is_in_front() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let ops = json!([glass("g", json!({})), {"op": "mesh.box", "id": "p", "size": [1.5, 1.5, 0.01]},
        {"op": "node.create", "id": "pane", "mesh": "p", "material": "g"},
        {"op": "mesh.sphere", "id": "s", "radius": 0.3},
        {"op": "node.create", "id": "ball", "mesh": "s", "translation": [0, 0, -0.5]},
        // Hidden by the wall, glass or not.
        {"op": "node.create", "id": "lost", "mesh": "s", "translation": [0, 0, -3]}]);
    let (a, _) = striped(&rt, "seen", ops.clone(), json!({}));
    let (b, _) = striped(&rt, "seen_high", ops, json!({"quality": "high"}));
    let of = |o: &Value, n: &str| {
        let all = o["artifacts"][0]["objects"].as_array().unwrap();
        let o = all.iter().find(|x| x["node"] == n).unwrap();
        let through = o
            .get("pixels_through_glass")
            .map_or(0, |v| v.as_u64().unwrap());
        (o["visible_pixels"].as_u64().unwrap(), through)
    };
    let (front, through) = of(&a, "ball");
    // A disc of radius 0.3 at 4.5 m, in 128 pixels over a field of view of the default lens.
    assert_eq!(front, 0);
    let pane = of(&a, "pane");
    assert_eq!(pane.1, 0);
    assert!(
        through > 200 && through < pane.0 / 4,
        "{through} of {pane:?}"
    );
    assert_eq!(of(&b, "ball").1, through);
    assert_eq!(of(&a, "lost"), (0, 0));
    // The walls show beside the pane and through it.
    let left = of(&a, "left");
    assert!(left.0 > 0 && left.1 > 0);
    let sum = left.1 + of(&a, "right").1 + through;
    assert!(sum.abs_diff(pane.0) * 20 < pane.0, "{sum} of {}", pane.0);
}

/// A small thing in a large room: what lights it differs from one side of it to the other, and
/// that is the same with a pane of glass before it.
#[test]
fn small_things_are_lit_the_same_seen_through_glass() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    for (scene, under) in [("solid", 0.0), ("soft", 0.02)] {
        let color = |c: [f64; 3]| json!([c[0], c[1], c[2], 1.0]);
        apply(
            &rt,
            json!({"version": 1, "scene": scene, "ops": [
                {"op": "material.create", "id": "grey", "base_color": color([0.6; 3]), "roughness": 1},
                {"op": "material.create", "id": "red", "base_color": color([0.8, 0.05, 0.03]), "roughness": 1},
                {"op": "material.create", "id": "thing_m", "base_color": color([0.7; 3]), "roughness": 1, "subsurface": under},
                {"op": "mesh.plane", "id": "floor_m", "size": [6, 6]},
                {"op": "node.create", "id": "floor", "mesh": "floor_m", "material": "grey"},
                {"op": "mesh.box", "id": "wall_m", "size": [6, 3, 0.1]},
                {"op": "node.create", "id": "wall", "mesh": "wall_m", "material": "grey", "translation": [0, 1.5, -3]},
                {"op": "mesh.box", "id": "side_m", "size": [0.02, 0.2, 0.2]},
                {"op": "node.create", "id": "side", "mesh": "side_m", "material": "red", "translation": [-0.09, 0.1, 0]},
                {"op": "mesh.sphere", "id": "thing_mesh", "radius": 0.05, "segments": 48, "rings": 24},
                {"op": "node.create", "id": "thing", "mesh": "thing_mesh", "material": "thing_m", "translation": [0, 0.06, 0]},
                {"op": "light.sun", "id": "sun", "elevation_deg": 60, "azimuth_deg": 60},
                {"op": "camera.look_at", "id": "cam", "eye": [0, 0.08, 0.6], "target": [0, 0.06, 0], "vertical_fov_deg": 12}
            ]}),
        );
        let out = json!({"kind": "render", "camera": "cam", "size": [384, 384], "quality": "high",
            "ground": false, "preset": "sky"});
        let (_, bare) = render(&rt, scene, out.clone());
        apply(
            &rt,
            json!({"version": 1, "scene": scene, "ops": [
                {"op": "material.create", "id": "clear", "base_color": color([1.0; 3]), "roughness": 0, "transmission": 1, "ior": 1.0},
                {"op": "mesh.plane", "id": "pane_m", "size": [0.5, 0.5]},
                {"op": "node.create", "id": "pane", "mesh": "pane_m", "material": "clear", "translation": [0, 0.08, 0.3], "rotation_euler_deg": [90, 0, 0]}
            ]}),
        );
        let (_, behind) = render(&rt, scene, out);
        // Across the ball, from its red side to its other one, high up and low down.
        for y in [120, 192, 248] {
            for x in [96, 128, 160, 192, 224, 256] {
                let at = [x, y, x + 24, y + 24];
                let (a, b) = (mean(&bare[0], at), mean(&behind[0], at));
                for c in 0..3 {
                    assert!(
                        (a[c] - b[c]).abs() < 5.0,
                        "{scene} at {x}, {y}: {a:.0?} bare, {b:.0?} behind glass"
                    );
                }
            }
        }
    }
}
