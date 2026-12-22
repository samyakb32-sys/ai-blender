//! Render quality options: `quality: "high"` (supersampling, soft shadows), `tonemap`
//! and `ground`. They change the picture, never the stats agents act on.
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

fn luma(rgb: &[u16]) -> f64 {
    0.2126 * rgb[0] as f64 + 0.7152 * rgb[1] as f64 + 0.0722 * rgb[2] as f64
}

/// A red box standing at y = 0 with nothing under it.
fn scene(rt: &Runtime, name: &str) {
    apply(
        rt,
        json!({"version": 1, "scene": name, "ops": [
            {"op": "material.create", "id": "red", "base_color": [0.8, 0.05, 0.04, 1]},
            {"op": "mesh.box", "id": "cube", "size": [1, 1, 1]},
            {"op": "node.create", "id": "box", "mesh": "cube", "material": "red",
             "translation": [0, 0.5, 0], "rotation_euler_deg": [0, 25, 0]},
            {"op": "camera.frame", "id": "cam", "direction": [0.3, 0.6, 1], "margin": 0.6}
        ]}),
    );
}

fn objects(o: &Value) -> Vec<(String, u64, Value)> {
    o["artifacts"][0]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["node"].as_str().unwrap().to_owned(),
                x["visible_pixels"].as_u64().unwrap(),
                x["projected_bounds"].clone(),
            )
        })
        .collect()
}

#[test]
fn high_quality_smooths_edges_and_keeps_stats() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    scene(&rt, "q");
    let (std_o, std_png) = render(&rt, "q", json!({"camera": "cam", "size": [128, 96]}));
    let (hi_o, hi_png) = render(
        &rt,
        "q",
        json!({"camera": "cam", "size": [128, 96], "quality": "high"}),
    );
    let (w, h, _, a) = decode(&std_png[0]);
    let (w2, h2, _, b) = decode(&hi_png[0]);
    assert_eq!((w, h), (w2, h2), "same output size");
    // Same objects, same projected bounds, pixel counts within edge pixels.
    let (so, ho) = (objects(&std_o), objects(&hi_o));
    assert_eq!(so.len(), ho.len());
    for (s, q) in so.iter().zip(&ho) {
        assert_eq!((&s.0, &s.2), (&q.0, &q.2));
        let diff = s.1.abs_diff(q.1) as f64 / s.1 as f64;
        assert!(diff < 0.03, "{} pixels {} vs {}", s.0, s.1, q.1);
    }
    // More distinct shades: the edges carry more coverage levels.
    let shades = |v: &[u16]| {
        v.chunks_exact(3)
            .map(|p| (p[0], p[1], p[2]))
            .collect::<std::collections::HashSet<_>>()
            .len()
    };
    assert!(shades(&b) > shades(&a), "{} vs {}", shades(&b), shades(&a));
}

#[test]
fn ground_is_drawn_lit_and_shadowed_but_is_not_an_object() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    scene(&rt, "g");
    let size = json!([96, 96]);
    let (plain, plain_png) = render(
        &rt,
        "g",
        json!({"camera": "cam", "size": size, "passes": ["color", "object_id"]}),
    );
    let (ground, ground_png) = render(
        &rt,
        "g",
        json!({"camera": "cam", "size": size, "passes": ["color", "object_id"], "ground": true}),
    );
    assert_eq!(
        objects(&plain),
        objects(&ground),
        "the floor is not an object"
    );
    assert_eq!(
        decode(&plain_png[1]).3,
        decode(&ground_png[1]).3,
        "object IDs unchanged"
    );
    // Just below the box in the image: background without ground, lit floor with it.
    let b = &objects(&plain)[0].2;
    let (x, y) = (
        ((b[0].as_f64().unwrap() + b[2].as_f64().unwrap()) / 2.0) as usize,
        (b[3].as_f64().unwrap() as usize + 4).min(95),
    );
    let px = |png: &[u8]| {
        let (w, _, c, v) = decode(png);
        let i = (y * w as usize + x) * c;
        luma(&v[i..i + 3])
    };
    let (bg, floor) = (px(&plain_png[0]), px(&ground_png[0]));
    assert!(floor > bg + 40.0, "floor {floor} vs background {bg}");
}

#[test]
fn tonemaps_keep_hue_and_bad_values_are_rejected() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    scene(&rt, "t");
    let mean = |png: &[u8], obj: &Value| {
        // Mean colour over the box's projected bounds centre region.
        let (w, _, c, v) = decode(png);
        let b: Vec<usize> = obj
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap() as usize)
            .collect();
        let (cx, cy) = ((b[0] + b[2]) / 2, (b[1] + b[3]) / 2);
        let mut s = [0.0; 3];
        for y in cy - 2..cy + 2 {
            for x in cx - 2..cx + 2 {
                for k in 0..3 {
                    s[k] += v[(y * w as usize + x) * c + k] as f64;
                }
            }
        }
        s
    };
    let (ao, a) = render(&rt, "t", json!({"camera": "cam", "size": [96, 96]}));
    let (_, n) = render(
        &rt,
        "t",
        json!({"camera": "cam", "size": [96, 96], "tonemap": "neutral"}),
    );
    let bounds = &objects(&ao)[0].2;
    let (ca, cn) = (mean(&a[0], bounds), mean(&n[0], bounds));
    // Red stays red under both; neutral keeps it more saturated than ACES.
    let sat = |c: [f64; 3]| c[0] / (c[1] + c[2] + 1.0);
    assert!(sat(cn) > sat(ca), "neutral {cn:?} vs aces {ca:?}");
    // AgX keeps the hue (red dominant) but desaturates more than either, like Blender.
    let (_, x) = render(
        &rt,
        "t",
        json!({"camera": "cam", "size": [96, 96], "tonemap": "agx"}),
    );
    let cx = mean(&x[0], bounds);
    assert!(cx[0] > cx[1] && cx[0] > cx[2], "agx keeps red {cx:?}");
    assert!(
        sat(cx) < sat(ca),
        "agx {cx:?} less saturated than aces {ca:?}"
    );

    for (field, value) in [("quality", "ultra"), ("tonemap", "filmic")] {
        let mut out = json!({"kind": "render", "camera": "cam"});
        out[field] = json!(value);
        let resp = serde_json::to_value(
            rt.apply_value(json!({"version": 1, "scene": "t", "ops": [], "outputs": [out]})),
        )
        .unwrap();
        let err = &resp["outputs"][0]["error"];
        assert_eq!(err["code"], "INVALID_VALUE", "{resp:#}");
        assert_eq!(err["path"], format!("/outputs/0/{field}"), "{resp:#}");
    }
}

#[test]
fn ao_darkens_the_contact_and_leaves_ids_and_depth_exact() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    scene(&rt, "ao");
    let base = json!({"camera": "cam", "size": [96, 96], "ground": true,
                      "passes": ["color", "object_id", "depth"]});
    let mut with = base.clone();
    with["ao"] = json!(true);
    let (off, off_png) = render(&rt, "ao", base);
    let (on, on_png) = render(&rt, "ao", with);
    assert_eq!(objects(&off), objects(&on), "stats unchanged");
    assert_eq!(
        decode(&off_png[1]).3,
        decode(&on_png[1]).3,
        "object IDs exact"
    );
    let (d_off, d_on) = (decode(&off_png[2]).3, decode(&on_png[2]).3);
    assert_eq!(d_off, d_on, "depth exact (the floor stays 0)");

    let (w, _, c, a) = decode(&off_png[0]);
    let b = decode(&on_png[0]).3;
    let w = w as usize;
    // Darkening only, and only on drawn pixels (floor or box), never on background.
    let mut darker = 0;
    for i in 0..a.len() / c {
        let (la, lb) = (luma(&a[i * c..i * c + 3]), luma(&b[i * c..i * c + 3]));
        assert!(lb <= la + 1.0, "ao never brightens (pixel {i})");
        if lb < la - 3.0 {
            darker += 1;
        }
    }
    assert!(darker > 30, "some pixels darken: {darker}");
    // The strongest darkening on the floor (id 0) lies right next to the box.
    let ids = decode(&on_png[1]).3;
    let (mut best, mut at) = (0.0, 0);
    for i in 0..a.len() / c {
        let drop = luma(&a[i * c..i * c + 3]) - luma(&b[i * c..i * c + 3]);
        if ids[i] == 0 && drop > best {
            (best, at) = (drop, i);
        }
    }
    assert!(best > 4.0, "floor darkens by {best}");
    let (x, y) = ((at % w) as i64, (at / w) as i64);
    let near_box = (-4..=4).any(|dy| {
        (-4..=4).any(|dx| {
            let (xx, yy) = (x + dx, y + dy);
            (0..w as i64).contains(&xx)
                && (0..96).contains(&yy)
                && ids[(yy * w as i64 + xx) as usize] != 0
        })
    });
    assert!(near_box, "darkest floor pixel ({x},{y}) is beside the box");
    // Far floor corner unchanged.
    let j = (95 * w + 2) * c;
    assert!((luma(&a[j..j + 3]) - luma(&b[j..j + 3])).abs() <= 1.0);
}

#[test]
fn high_quality_shadows_soften_with_distance_from_the_caster() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A slab seen from above, lit at an angle, at two heights over the floor. The higher
    // it is, the wider its shadow's penumbra (contact-hardening); at `standard` the filter
    // width is fixed.
    let penumbra = |height: f64, quality: &str| -> usize {
        let scene = format!("pcss_{height}_{quality}");
        apply(
            &rt,
            json!({"version": 1, "scene": scene, "ops": [
                {"op": "mesh.box", "id": "slab", "size": [0.6, 0.05, 0.6]},
                {"op": "node.create", "id": "s", "mesh": "slab", "translation": [0, height, 0]},
                {"op": "mesh.box", "id": "foot", "size": [0.02, 0.02, 0.02]},
                {"op": "node.create", "id": "f", "mesh": "foot", "translation": [3, 0.01, 3]},
                {"op": "light.directional", "id": "sun", "direction": [1, -1.5, 0]},
                {"op": "camera.look_at", "id": "cam", "eye": [0.8, 6, 0.01], "target": [0.8, 0, 0]}
            ]}),
        );
        let (_, png) = render(
            &rt,
            &scene,
            json!({"camera": "cam", "size": [160, 160], "ground": true, "quality": quality,
                   "ao": false, "passes": ["color", "object_id"]}),
        );
        let (_, _, c, v) = decode(&png[0]);
        let ids = decode(&png[1]).3;
        let l: Vec<f64> = (0..v.len() / c)
            .map(|i| luma(&v[i * c..i * c + 3]))
            .collect();
        let floor: Vec<f64> = (0..l.len())
            .filter(|&i| ids[i] == 0)
            .map(|i| l[i])
            .collect();
        let lit = floor.iter().cloned().fold(0.0, f64::max);
        let dark = floor.iter().cloned().fold(f64::MAX, f64::min);
        let (lo, hi) = (dark + 0.15 * (lit - dark), lit - 0.15 * (lit - dark));
        // Partial-shadow floor pixels near the shadow (the floor fades out far away).
        floor.iter().filter(|&&x| x > lo && x < hi).count()
    };
    let (low, high) = (penumbra(0.15, "high"), penumbra(1.2, "high"));
    assert!(
        high > low * 2,
        "penumbra grows with height: {low} -> {high}"
    );
}

#[test]
fn reflections_show_the_scene_in_metal_and_leave_ids_exact() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A chrome ball with a red wall to its right (+X), seen from the front.
    apply(
        &rt,
        json!({"version": 1, "scene": "refl", "ops": [
            {"op": "material.create", "id": "chrome", "base_color": [0.95, 0.95, 0.95, 1],
             "metallic": 1, "roughness": 0.05},
            {"op": "material.create", "id": "red", "base_color": [0.9, 0.02, 0.02, 1]},
            {"op": "mesh.sphere", "id": "ball", "radius": 0.5},
            {"op": "mesh.box", "id": "wall", "size": [0.1, 2, 2]},
            {"op": "node.create", "id": "b", "mesh": "ball", "material": "chrome"},
            {"op": "node.create", "id": "w", "mesh": "wall", "material": "red",
             "translation": [1.2, 0, 0]},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 4], "target": [0, 0, 0]}
        ]}),
    );
    let out = |on: bool| {
        render(
            &rt,
            "refl",
            json!({"camera": "cam", "size": [128, 128], "reflections": on,
                   "passes": ["color", "object_id"]}),
        )
    };
    let ((off_o, off), (on_o, on)) = (out(false), out(true));
    assert_eq!(objects(&off_o), objects(&on_o), "stats unchanged");
    assert_eq!(decode(&off[1]).3, decode(&on[1]).3, "object IDs exact");
    assert_eq!(on_o["render"]["reflection_probes"], 1, "{on_o:#}");
    // Redness of the ball's right half (facing the wall) and left half.
    let ids = decode(&on[1]).3;
    let red = |png: &[u8], right: bool| {
        let (w, _, c, v) = decode(png);
        let (mut s, mut n) = (0.0, 0.0);
        for i in 0..ids.len() {
            let x = i % w as usize;
            if ids[i] == 1 && (x >= 64) == right {
                let p = &v[i * c..i * c + 3];
                s += p[0] as f64 - (p[1] as f64 + p[2] as f64) / 2.0;
                n += 1.0;
            }
        }
        s / n
    };
    let (off_r, on_r, on_l) = (red(&off[0], true), red(&on[0], true), red(&on[0], false));
    assert!(
        on_r > off_r + 15.0,
        "the wall shows in the ball: {off_r} -> {on_r}"
    );
    assert!(
        on_r > on_l + 15.0,
        "on the side facing it: right {on_r}, left {on_l}"
    );
}

#[test]
fn bounce_tints_surfaces_facing_a_lit_colour_and_leaves_ids_exact() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A white box with a bright red wall to its right (+X), sun from the front.
    apply(
        &rt,
        json!({"version": 1, "scene": "bounce", "ops": [
            {"op": "material.create", "id": "white", "base_color": [0.85, 0.85, 0.85, 1]},
            {"op": "material.create", "id": "red", "base_color": [0.9, 0.02, 0.02, 1]},
            {"op": "mesh.box", "id": "cube", "size": [1, 1, 1]},
            {"op": "mesh.box", "id": "wall", "size": [0.1, 2, 2]},
            {"op": "node.create", "id": "c", "mesh": "cube", "material": "white",
             "rotation_euler_deg": [0, 35, 0]},
            {"op": "node.create", "id": "w", "mesh": "wall", "material": "red",
             "translation": [0.9, 0, 0]},
            {"op": "camera.look_at", "id": "cam", "eye": [-1, 1, 4], "target": [0, 0, 0]}
        ]}),
    );
    let out = |on: bool| {
        render(
            &rt,
            "bounce",
            json!({"camera": "cam", "size": [128, 128], "bounce": on, "ao": false,
                   "passes": ["color", "object_id", "depth"]}),
        )
    };
    let ((off_o, off), (on_o, on)) = (out(false), out(true));
    assert_eq!(objects(&off_o), objects(&on_o), "stats unchanged");
    assert_eq!(decode(&off[1]).3, decode(&on[1]).3, "object IDs exact");
    assert_eq!(decode(&off[2]).3, decode(&on[2]).3, "depth exact");
    // Redness of the box: the right half faces the wall.
    let ids = decode(&on[1]).3;
    let red = |png: &[u8]| {
        let (w, _, c, v) = decode(png);
        let x0 = (0..ids.len())
            .filter(|&i| ids[i] == 1)
            .map(|i| i % w as usize)
            .max()
            .unwrap();
        let (mut s, mut n) = (0.0, 0.0);
        for i in 0..ids.len() {
            if ids[i] == 1 && i % w as usize + 12 > x0 {
                let p = &v[i * c..i * c + 3];
                s += p[0] as f64 - (p[1] as f64 + p[2] as f64) / 2.0;
                n += 1.0;
            }
        }
        s / n
    };
    let (r_off, r_on) = (red(&off[0]), red(&on[0]));
    assert!(
        r_off.abs() < 4.0,
        "white box is grey without bounce: {r_off}"
    );
    assert!(
        r_on > r_off + 6.0,
        "the red wall tints the box: {r_off} -> {r_on}"
    );
}

/// Mean colour of a whole picture.
fn mean_rgb(png: &[u8]) -> [f64; 3] {
    let (_, _, c, v) = decode(png);
    let n = (v.len() / c) as f64;
    [0, 1, 2].map(|k| v.iter().skip(k).step_by(c).map(|&x| x as f64).sum::<f64>() / n)
}

#[test]
fn bounce_sees_surfaces_outside_the_picture() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // The camera sees only white floor; a red wall stands beside it, out of view.
    apply(
        &rt,
        json!({"version": 1, "scene": "off", "ops": [
            {"op": "material.create", "id": "white", "base_color": [0.8, 0.8, 0.8, 1]},
            {"op": "material.create", "id": "red", "base_color": [0.9, 0.02, 0.02, 1]},
            {"op": "mesh.box", "id": "floor", "size": [6, 0.1, 6]},
            {"op": "mesh.box", "id": "wall", "size": [0.1, 2, 4]},
            {"op": "node.create", "id": "f", "mesh": "floor", "material": "white"},
            {"op": "node.create", "id": "w", "mesh": "wall", "material": "red",
             "translation": [1, 1.05, 0]},
            {"op": "camera.look_at", "id": "cam", "eye": [0.3, 1, 0.4], "target": [0.3, 0, 0],
             "vertical_fov_deg": 30}
        ]}),
    );
    let red = |on: bool| {
        let (out, png) = render(
            &rt,
            "off",
            json!({"camera": "cam", "size": [64, 64], "bounce": on, "ao": false,
                   "passes": ["color"]}),
        );
        let seen = objects(&out);
        assert!(
            !seen.iter().any(|(id, pixels, _)| id == "w" && *pixels > 0),
            "the wall is out of view: {seen:?}"
        );
        let [r, g, b] = mean_rgb(&png[0]);
        r - (g + b) / 2.0
    };
    let (off, on) = (red(false), red(true));
    assert!(on > off + 5.0, "the wall tints the floor: {off} -> {on}");
}

#[test]
fn a_closed_room_keeps_outside_light_out_and_a_lamp_material_lights_it() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let mut ops = vec![
        json!({"op": "material.create", "id": "white", "base_color": [0.8, 0.8, 0.8, 1]}),
        json!({"op": "mesh.box", "id": "slab", "size": [4.4, 0.2, 4.4]}),
        json!({"op": "mesh.box", "id": "side", "size": [0.2, 4.4, 4.4]}),
        json!({"op": "mesh.box", "id": "end", "size": [4.4, 4.4, 0.2]}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 1.8], "target": [0, 0, 0]}),
    ];
    for (id, mesh, at) in [
        ("bottom", "slab", [0.0, -2.1, 0.0]),
        ("top", "slab", [0.0, 2.1, 0.0]),
        ("left", "side", [-2.1, 0.0, 0.0]),
        ("right", "side", [2.1, 0.0, 0.0]),
        ("back", "end", [0.0, 0.0, -2.1]),
        ("front", "end", [0.0, 0.0, 2.1]),
    ] {
        ops.push(
            json!({"op": "node.create", "id": id, "mesh": mesh, "material": "white",
                        "translation": at}),
        );
    }
    apply(&rt, json!({"version": 1, "scene": "room", "ops": ops}));
    let level = |on: bool| {
        let (_, png) = render(
            &rt,
            "room",
            json!({"camera": "cam", "size": [64, 64], "bounce": on, "ao": false,
                   "passes": ["color"]}),
        );
        mean_rgb(&png[0])[1]
    };
    let (open, closed) = (level(false), level(true));
    assert!(open > 30.0, "without tracing, light leaks in: {open}");
    assert!(closed < 3.0, "a closed room is dark: {closed}");
    // A glowing panel behind the camera, with no light of its own kind in the scene.
    apply(
        &rt,
        json!({"version": 1, "scene": "room", "ops": [
            {"op": "material.create", "id": "lamp", "emissive": [4, 4, 4]},
            {"op": "mesh.box", "id": "panel", "size": [1, 1, 0.05]},
            {"op": "node.create", "id": "p", "mesh": "panel", "material": "lamp",
             "translation": [0, 0, 1.95]}
        ]}),
    );
    let lit = level(true);
    assert!(lit > 40.0, "the panel lights the room: {closed} -> {lit}");
}

#[test]
fn glow_puts_a_tinted_halo_round_an_emitter_and_leaves_ids_exact() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A small orange lamp in front of a grey wall. `dim` does not glow.
    let build = |name: &str, emissive: Value| {
        apply(
            &rt,
            json!({"version": 1, "scene": name, "ops": [
                {"op": "material.create", "id": "grey", "base_color": [0.3, 0.3, 0.3, 1]},
                {"op": "material.create", "id": "hot", "base_color": [0, 0, 0, 1],
                 "emissive": emissive},
                {"op": "mesh.box", "id": "wall", "size": [6, 6, 0.1]},
                {"op": "mesh.sphere", "id": "ball", "radius": 0.15},
                {"op": "node.create", "id": "w", "mesh": "wall", "material": "grey"},
                {"op": "node.create", "id": "b", "mesh": "ball", "material": "hot",
                 "translation": [0, 0, 1]},
                {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 5], "target": [0, 0, 0]}
            ]}),
        )
    };
    let shot = |name: &str, extra: Value| {
        let mut out = json!({"camera": "cam", "size": [128, 128], "preset": "none",
            "passes": ["color", "object_id", "depth"]});
        out.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        render(&rt, name, out)
    };
    build("glow", json!([8, 3.2, 0.8]));
    let (off_o, off) = shot("glow", json!({"quality": "high", "glow": false}));
    let (on_o, on) = shot("glow", json!({"quality": "high"}));
    assert_eq!(objects(&off_o), objects(&on_o), "stats unchanged");
    assert_eq!(off[1], on[1], "object IDs exact");
    assert_eq!(off[2], on[2], "depth exact");
    let (_, _, c, a) = decode(&off[0]);
    let b = decode(&on[0]).3;
    let gain = |x: usize, k: usize| {
        let i = (64 * 128 + x) * c + k;
        b[i] as i32 - a[i] as i32
    };
    // The ball ends about 7 pixels from the centre.
    let (near, far) = (gain(76, 0), gain(110, 0));
    assert!(near >= 10 && near > 2 * far && far >= 0, "{near} {far}");
    assert!(gain(76, 0) > gain(76, 2), "the halo is orange");
    // Off with standard quality; without emitters it changes nothing.
    let plain = shot("glow", json!({}));
    assert_eq!(plain.1, shot("glow", json!({"glow": false})).1);
    build("dark", json!([0, 0, 0]));
    assert_eq!(
        shot("dark", json!({"glow": true})).1,
        shot("dark", json!({"glow": false})).1
    );
}
