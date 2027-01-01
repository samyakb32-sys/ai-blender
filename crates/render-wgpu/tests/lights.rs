//! Point lights: inverse-square falloff, the `range` cut-off and cube-map shadows; and the
//! right way up of traced reflections (what is below an object shows in their lower half).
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

/// Luma of the pixel at (x, y).
fn at(png: &[u8], x: u32, y: u32) -> f64 {
    let (w, _, c, v) = decode(png);
    let i = (y * w + x) as usize * c;
    luma(&v[i..i + 3])
}

/// A white floor seen straight down from 8 m above (-1, 0, 0), image right = +x, with a
/// 0.5 m box at the origin and the given point light. Only the light shines (preset none)
/// at a fixed exposure. Pixels per metre on the floor: 128 / (2 * 8 * tan(22.5 deg)).
fn floor_scene(rt: &Runtime, name: &str, light: Value) {
    apply(
        rt,
        json!({"version": 1, "scene": name, "ops": [
            {"op": "material.create", "id": "white", "base_color": [0.8, 0.8, 0.8, 1]},
            {"op": "mesh.plane", "id": "floor", "size": [12, 12]},
            {"op": "mesh.box", "id": "cube", "size": [0.5, 0.5, 0.5]},
            {"op": "node.create", "id": "f", "mesh": "floor", "material": "white"},
            {"op": "node.create", "id": "c", "mesh": "cube", "material": "white",
             "translation": [0, 0.25, 0]},
            light,
            {"op": "camera.look_at", "id": "cam", "eye": [-1, 8, 0], "target": [-1, 0, 0],
             "up": [0, 0, -1], "vertical_fov_deg": 45}
        ]}),
    );
}

fn floor_render(rt: &Runtime, name: &str) -> Vec<u8> {
    let (_, pngs) = render(
        rt,
        name,
        json!({"camera": "cam", "size": [128, 128], "preset": "none", "exposure_ev100": 5}),
    );
    pngs.into_iter().next().unwrap()
}

/// Pixel x of floor point x (metres) on the centre row.
fn px(x: f64) -> u32 {
    let per_m = 128.0 / (2.0 * 8.0 * (22.5f64).to_radians().tan());
    (64.0 + (x + 1.0) * per_m) as u32
}

#[test]
fn point_light_falls_off_with_distance_and_range_cuts_it() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Light 1.5 m above (-1, 0, 0), well away from the box.
    floor_scene(
        &rt,
        "fall",
        json!({"op": "light.point", "id": "bulb", "position": [-1, 1.5, 0],
               "lumens": 3000, "shadows": false}),
    );
    let img = floor_render(&rt, "fall");
    let (under, near, far) = (
        at(&img, px(-1.0), 64),
        at(&img, px(-2.0), 64),
        at(&img, px(-4.0), 64),
    );
    assert!(
        under > near && near > far * 1.5 && far > 2.0,
        "brightness falls with distance: {under} {near} {far}"
    );
    floor_scene(
        &rt,
        "range",
        json!({"op": "light.point", "id": "bulb", "position": [-1, 1.5, 0],
               "lumens": 3000, "shadows": false, "range": 2.0}),
    );
    let img = floor_render(&rt, "range");
    let (under_r, far_r) = (at(&img, px(-1.0), 64), at(&img, px(-4.0), 64));
    assert!(under_r > under * 0.5, "inside range still lit: {under_r}");
    assert!(far_r < 1.0, "beyond range: no light ({far_r})");
}

#[test]
fn point_light_casts_a_cube_map_shadow() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Light at x = -1, 2 m up; the box at the origin shadows the floor from x = 0.25 to
    // about 0.67. Floor x = 0.45 and x = -2.45 are the same distance from the light.
    let light = |shadows: bool| {
        json!({"op": "light.point", "id": "bulb", "position": [-1, 2, 0], "lumens": 4000,
               "shadows": shadows})
    };
    floor_scene(&rt, "sh", light(true));
    let img = floor_render(&rt, "sh");
    let (shadowed, lit) = (at(&img, px(0.45), 64), at(&img, px(-2.45), 64));
    assert!(
        shadowed < lit * 0.3,
        "box shadow on the floor: {shadowed} vs {lit}"
    );
    floor_scene(&rt, "nosh", light(false));
    let img = floor_render(&rt, "nosh");
    let (a, b) = (at(&img, px(0.45), 64), at(&img, px(-2.45), 64));
    assert!((a - b).abs() < 0.1 * b, "no shadow when off: {a} vs {b}");
}

#[test]
fn reflections_show_what_is_below_in_the_lower_half() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A chrome ball over a bright green slab, seen from the side: the slab must show in
    // the lower half of the ball. A cube map with flipped faces puts it at the top.
    apply(
        &rt,
        json!({"version": 1, "scene": "below", "ops": [
            {"op": "material.create", "id": "chrome", "base_color": [0.95, 0.95, 0.95, 1],
             "metallic": 1, "roughness": 0.05},
            {"op": "material.create", "id": "green", "base_color": [0.05, 0.8, 0.05, 1]},
            {"op": "mesh.sphere", "id": "ball", "radius": 0.5},
            {"op": "mesh.box", "id": "slab", "size": [3, 0.1, 3]},
            {"op": "node.create", "id": "b", "mesh": "ball", "material": "chrome"},
            {"op": "node.create", "id": "s", "mesh": "slab", "material": "green",
             "translation": [0, -0.7, 0]},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 4], "target": [0, 0, 0]}
        ]}),
    );
    let (_, pngs) = render(
        &rt,
        "below",
        json!({"camera": "cam", "size": [128, 128], "reflections": true,
               "passes": ["color", "object_id"]}),
    );
    let ids = decode(&pngs[1]).3;
    let (w, _, c, v) = decode(&pngs[0]);
    let green = |lower: bool| {
        let (mut s, mut n) = (0.0, 0.0);
        for (i, &id) in ids.iter().enumerate() {
            if id == 1 && ((i / w as usize) >= 64) == lower {
                let p = &v[i * c..i * c + 3];
                s += p[1] as f64 - (p[0] as f64 + p[2] as f64) / 2.0;
                n += 1.0;
            }
        }
        s / n
    };
    let (low, high) = (green(true), green(false));
    assert!(
        low > high + 20.0,
        "green below shows low in the ball: lower {low}, upper {high}"
    );
}

#[test]
fn spot_light_lights_only_its_cone() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Straight down from 2 m over (-1, 0, 0), 40 degree cone: lit radius 2 * tan(20) =
    // 0.73 m. Floor 0.4 m from the centre is inside, 1.2 m outside.
    floor_scene(
        &rt,
        "spot",
        json!({"op": "light.spot", "id": "s", "position": [-1, 2, 0], "angle_deg": 40,
               "blend": 0.1, "lumens": 4000, "shadows": false}),
    );
    let img = floor_render(&rt, "spot");
    let (centre, inside, outside) = (
        at(&img, px(-1.0), 64),
        at(&img, px(-1.4), 64),
        at(&img, px(-2.2), 64),
    );
    assert!(
        centre > 30.0 && inside > 30.0,
        "cone lit: {centre} {inside}"
    );
    assert!(outside < 1.0, "outside the cone: {outside}");
    // Aimed with target instead: the same cone off to the side.
    floor_scene(
        &rt,
        "aimed",
        json!({"op": "light.spot", "id": "s", "position": [-1, 2, 0], "target": [-2.5, 0, 0],
               "angle_deg": 40, "lumens": 4000, "shadows": false}),
    );
    let img = floor_render(&rt, "aimed");
    assert!(at(&img, px(-2.5), 64) > 10.0 * at(&img, px(-1.0), 64).max(0.1));
}

#[test]
fn a_bigger_bulb_casts_softer_shadows_in_high_quality_only() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Bulb 1.6 m up at x = -1.2: the top edge of the box throws its shadow's far edge on the
    // floor at about x = 0.86, well away from the box, while the shadow starts at its foot.
    let shot = |name: &str, light: Value, quality: &str| {
        floor_scene(&rt, name, light);
        let (_, pngs) = render(
            &rt,
            name,
            json!({"camera": "cam", "size": [256, 256], "preset": "none", "exposure_ev100": 5,
                   "quality": quality, "ao": false, "bounce": false}),
        );
        pngs.into_iter().next().unwrap()
    };
    let bulb = |extra: Value| {
        let mut l = json!({"op": "light.point", "id": "bulb", "position": [-1.2, 1.6, 0],
                           "lumens": 4000});
        l.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        l
    };
    let open = shot("open", bulb(json!({"shadows": false})), "high");
    // Pixels on the centre row, right of the box, that are partly in shadow.
    let edge = |png: &[u8]| {
        let share: Vec<f64> = (2 * px(0.3)..2 * px(1.6))
            .map(|x| at(png, x, 128) / at(&open, x, 128))
            .collect();
        assert!(share.iter().any(|&v| v < 0.1), "there is a shadow");
        share.iter().filter(|&&v| v > 0.1 && v < 0.9).count()
    };
    let hard = edge(&shot("hard", bulb(json!({"radius": 0})), "high"));
    let small = edge(&shot("small", bulb(json!({})), "high"));
    let big_png = shot("big", bulb(json!({"radius": 0.4})), "high");
    let big = edge(&big_png);
    // A pixel is 26 mm: the edge of a 3 cm bulb is still about as thin as a hard one here.
    assert!(
        hard <= 4 && small <= 4 && big >= 10,
        "penumbra grows with the bulb: {hard} {small} {big}"
    );
    // Open floor stays fully lit: a wide filter must not make it shadow itself.
    for x in [-3.5, -2.4, -1.2, 2.2] {
        let (a, b) = (at(&big_png, 2 * px(x), 128), at(&open, 2 * px(x), 128));
        assert!(
            (a - b).abs() <= 0.02 * b + 1.0,
            "lit floor at {x}: {a} vs {b}"
        );
    }
    // Standard quality ignores the size.
    assert_eq!(
        shot("std", bulb(json!({"radius": 0.4})), "standard"),
        shot("std0", bulb(json!({"radius": 0})), "standard")
    );
    // Bad sizes are refused.
    let r =
        rt.apply_value(json!({"version": 1, "scene": "std", "ops": [bulb(json!({"radius": -1}))]}));
    let r = serde_json::to_value(&r).unwrap();
    assert_eq!(r["error"]["code"], "INVALID_VALUE", "{r}");
}

#[test]
fn reflections_show_surfaces_lit_from_the_right_side() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A mirror ball over a wide white floor, lit from straight above by a sun: the lower
    // half of the ball reflects the lit floor, nearly as bright as the floor itself.
    apply(
        &rt,
        json!({"version": 1, "scene": "lit", "ops": [
            {"op": "material.create", "id": "white", "base_color": [0.6, 0.6, 0.6, 1]},
            {"op": "material.create", "id": "chrome", "base_color": [0.95, 0.95, 0.95, 1],
             "metallic": 1, "roughness": 0.05},
            {"op": "mesh.plane", "id": "floor", "size": [40, 40]},
            {"op": "mesh.sphere", "id": "ball", "radius": 0.5},
            {"op": "node.create", "id": "f", "mesh": "floor", "material": "white"},
            {"op": "node.create", "id": "b", "mesh": "ball", "material": "chrome",
             "translation": [0, 2, 0]},
            {"op": "light.directional", "id": "sun", "direction": [0, -1, 0]},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 2, 5], "target": [0, 2, 0]}
        ]}),
    );
    let (_, pngs) = render(
        &rt,
        "lit",
        json!({"camera": "cam", "size": [128, 128], "preset": "none", "reflections": true}),
    );
    // The ball spans about 17 pixels each way from the centre: halfway down it reflects the
    // floor a few metres off, clear of its own shadow.
    let (ball, floor) = (at(&pngs[0], 64, 72), at(&pngs[0], 64, 124));
    assert!(
        ball > 0.7 * floor,
        "reflected floor {ball}, floor itself {floor}"
    );
}

#[test]
fn every_lamp_casts_its_own_shadow() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Seven lamps in a ring round the box, more than the four lights there once were. Each
    // must throw a shadow outwards on the far side of the box; the first is a spot light.
    let n = 7;
    let place = |k: usize, r: f64| {
        let a = std::f64::consts::TAU * k as f64 / n as f64;
        (r * a.cos(), r * a.sin())
    };
    let lamp = |k: usize, shadows: bool| {
        let (x, z) = place(k, 1.0);
        let mut l = json!({"op": "light.point", "id": format!("l{k}"), "position": [x, 1.2, z],
                           "lumens": 1500, "shadows": shadows});
        if k == 0 {
            l["op"] = json!("light.spot");
            l["target"] = json!([0, 0, 0]);
            l["angle_deg"] = json!(120);
        }
        l
    };
    let shot = |lamps: Vec<Value>| {
        let mut ops = lamps;
        ops.push(
            json!({"op": "camera.look_at", "id": "cam", "eye": [0, 8, 0],
                        "target": [0, 0, 0], "up": [0, 0, -1], "vertical_fov_deg": 45}),
        );
        apply(&rt, json!({"version": 1, "scene": "ring", "ops": ops}));
        render(
            &rt,
            "ring",
            json!({"camera": "cam", "size": [256, 256], "preset": "none", "exposure_ev100": 8.5}),
        )
    };
    floor_scene(&rt, "ring", lamp(0, true));
    let (first, all) = shot((0..n).map(|k| lamp(k, true)).collect());
    assert_eq!(first["warnings"].as_array().map_or(0, Vec::len), 0);
    assert_eq!(first["render"]["shadow_maps_rendered"], n, "{first:#}");
    // Pixel of the floor point 0.5 m past the box, away from lamp k.
    let pixel = |k: usize| {
        let (x, z) = place(k, -0.5);
        let per_m = 256.0 / (2.0 * 8.0 * 22.5f64.to_radians().tan());
        ((128.0 + x * per_m) as u32, (128.0 + z * per_m) as u32)
    };
    for k in 0..n {
        // Turning off one lamp's shadow brightens the floor behind the box, and only that
        // lamp's map is affected: the others are reused.
        let (out, png) = shot((0..n).map(|i| lamp(i, i != k)).collect());
        let (x, y) = pixel(k);
        let (with, without) = (at(&all[0], x, y), at(&png[0], x, y));
        assert!(without > with + 3.0, "lamp {k}: {with} -> {without}");
        assert!(out["render"]["shadow_maps_rendered"].as_u64().unwrap() < 2);
    }
    // Moving one lamp draws one map.
    let mut moved: Vec<Value> = (0..n).map(|k| lamp(k, true)).collect();
    shot(moved.clone());
    moved[3]["position"] = json!([0.3, 1.5, 1.1]);
    let (out, _) = shot(moved);
    assert_eq!(out["render"]["shadow_maps_rendered"], 1);
    assert_eq!(out["render"]["shadow_maps_reused"], n - 1);
}

#[test]
fn soft_shadows_reach_the_surface_right_under_what_casts_them() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // A shelf 6.5 cm deep over a wall, lit from above and to the side. Just below it the wall
    // is in its shadow, whatever the size of the bulb.
    apply(
        &rt,
        json!({"version": 1, "scene": "shelf", "ops": [
            {"op": "material.create", "id": "white", "base_color": [0.8, 0.8, 0.8, 1]},
            {"op": "mesh.box", "id": "wall", "size": [2, 2, 0.1]},
            {"op": "mesh.box", "id": "shelf", "size": [2, 0.06, 0.065]},
            {"op": "node.create", "id": "w", "mesh": "wall", "material": "white",
             "translation": [0, 0, -0.05]},
            {"op": "node.create", "id": "s", "mesh": "shelf", "material": "white",
             "translation": [0, 0.3, 0.0325]},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 2], "target": [0, 0, 0],
             "vertical_fov_deg": 45}
        ]}),
    );
    let row = |y: f64| (64.0 - y * 64.0 / (2.0 * 22.5f64.to_radians().tan())) as u32;
    for radius in [0.0, 0.03, 0.05, 0.1, 0.2] {
        apply(
            &rt,
            json!({"version": 1, "scene": "shelf", "ops": [
                {"op": "light.point", "id": "l", "position": [-0.9, 1.5, 0.465],
                 "lumens": 700, "radius": radius}
            ]}),
        );
        let (_, png) = render(
            &rt,
            "shelf",
            json!({"camera": "cam", "size": [128, 128], "preset": "none", "exposure_ev100": 3,
                   "quality": "high", "ao": false, "bounce": false}),
        );
        let (under, below) = (at(&png[0], 64, row(0.22)), at(&png[0], 64, row(-0.3)));
        assert!(
            under < 0.2 * below,
            "radius {radius}: under the shelf {under}, open wall {below}"
        );
    }
}

#[test]
fn every_sun_casts_its_own_shadow() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    // Five suns from the sides, four of which may cast shadows.
    let sun = |k: usize, shadows: bool| {
        let x = if k.is_multiple_of(2) { 1.0 } else { -1.0 };
        json!({"op": "light.directional", "id": format!("s{k}"), "direction": [x, -1, 0],
               "lux": 100 - k, "shadows": shadows})
    };
    let shot = |name: &str, suns: Vec<Value>, look: Value| {
        floor_scene(&rt, name, suns[0].clone());
        apply(&rt, json!({"version": 1, "scene": name, "ops": &suns[1..]}));
        let mut o =
            json!({"camera": "cam", "size": [128, 128], "preset": "none", "exposure_ev100": 7});
        o.as_object_mut()
            .unwrap()
            .extend(look.as_object().unwrap().clone());
        render(&rt, name, o)
    };
    let maps = |o: &Value| {
        let n = |k: &str| o["render"][k].as_u64().unwrap();
        n("shadow_maps_rendered") + n("shadow_maps_reused")
    };
    // The floor beside the cube (0.25 to 0.75 m off) is lit by one of the two suns only,
    // the same in every way of drawing it.
    for (i, look) in [
        json!({}),
        json!({"quality": "high", "bounce": false, "ao": false}),
        json!({"bounce": true}),
    ]
    .into_iter()
    .enumerate()
    {
        let (o, two) = shot(
            &format!("two{i}"),
            vec![sun(0, true), sun(1, true)],
            look.clone(),
        );
        assert_eq!(o["warnings"].as_array().map_or(0, Vec::len), 0, "{o:#}");
        assert_eq!(maps(&o), 2);
        let (_, one) = shot(&format!("one{i}"), vec![sun(0, true), sun(1, false)], look);
        let open = at(&two[0], px(-2.0), 64);
        for x in [-0.5, 0.5] {
            let v = at(&two[0], px(x), 64);
            assert!(v < 0.85 * open, "look {i}, x {x}: {v} beside {open}");
        }
        let v = at(&one[0], px(-0.5), 64);
        assert!(v > 0.95 * open, "look {i}: {v} beside {open}");
    }
    let all: Vec<Value> = (0..5).map(|k| sun(k, true)).collect();
    let (o, _) = shot("five", all, json!({}));
    assert_eq!(maps(&o), 4);
    let w = o["warnings"][0].as_str().unwrap();
    assert!(w.contains("4 strongest"), "{w}");
}

/// A lamp inside a glowing ball lights the floor as if the ball were not there; inside a
/// glowing shade that is open below it still does not shine through the shade.
#[test]
fn a_glowing_bulb_lets_its_lamp_shine() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let shot = |name: &str, round: Value, quality: &str| {
        let mut ops = json!([
            {"op": "mesh.box", "id": "slab", "size": [6, 0.1, 6]},
            {"op": "node.create", "id": "floor", "mesh": "slab"},
            {"op": "light.point", "id": "lamp", "position": [0, 1, 0], "lumens": 800},
            {"op": "material.create", "id": "glow", "base_color": [0, 0, 0, 1], "emissive": [0.01, 0.01, 0.01]},
            {"op": "camera.look_at", "id": "cam", "eye": [2.5, 0.8, 0], "target": [1.2, 0, 0]}
        ]);
        ops.as_array_mut()
            .unwrap()
            .extend(round.as_array().unwrap().iter().cloned());
        apply(&rt, json!({"version": 1, "scene": name, "ops": ops}));
        let look = json!({"camera": "cam", "size": [64, 64], "preset": "none", "exposure_ev100": 5, "quality": quality});
        let (w, h, n, px) = decode(&render(&rt, name, look).1[0]);
        px[(h / 2 * w + w / 2) as usize * n] as f64
    };
    let ball = json!([
        {"op": "mesh.sphere", "id": "ball", "radius": 0.08},
        {"op": "node.create", "id": "bulb", "mesh": "ball", "material": "glow", "translation": [0.02, 1, 0]}]);
    let shade = json!([
        {"op": "mesh.lathe", "id": "cone", "profile": [[0.2, 0], [0.12, 0.3]], "wall": 0.01},
        {"op": "node.create", "id": "shade", "mesh": "cone", "material": "glow", "translation": [0, 0.8, 0]}]);
    for q in ["standard", "high"] {
        let bare = shot(&format!("bare_{q}"), json!([]), q);
        let bulb = shot(&format!("bulb_{q}"), ball.clone(), q);
        let shaded = shot(&format!("shade_{q}"), shade.clone(), q);
        assert!(bare > 60.0, "{bare}");
        assert!((bulb - bare).abs() <= 3.0, "{q}: {bulb} {bare}");
        assert!(shaded < bare * 0.5, "{q}: {shaded} {bare}");
    }
}

/// Every lamp of a long row lights the floor below it, and those nearest the camera have shadows.
#[test]
fn a_street_of_lamps() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let mut ops = vec![
        json!({"op": "mesh.plane", "id": "p", "size": [200, 20]}),
        json!({"op": "node.create", "id": "floor", "mesh": "p"}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 100, 0.01], "target": [0, 0, 0],
               "vertical_fov_deg": 90}),
    ];
    for i in 0..60 {
        ops.push(
            json!({"op": "light.point", "id": format!("l{i:02}"), "lumens": 20000, "range": 12,
                        "position": [f64::from(i) * 3.0 - 88.5, 3, 0]}),
        );
    }
    apply(&rt, json!({"version": 1, "scene": "row", "ops": ops}));
    let look = json!({"camera": "cam", "size": [256, 256], "preset": "none", "exposure_ev100": 9});
    let (o, png) = render(&rt, "row", look);
    let lit: Vec<f64> = (0..60)
        .map(|i| {
            at(
                &png[0],
                (128.0 + (f64::from(i) * 3.0 - 88.5) * 1.28) as u32,
                128,
            )
        })
        .collect();
    let most = lit.iter().copied().fold(0.0, f64::max);
    for (i, v) in lit.iter().enumerate() {
        assert!(
            *v > 0.6 * most && most > 0.1,
            "below lamp {i}: {v}, at most {most}"
        );
    }
    let says = o["warnings"].to_string();
    assert!(
        says.contains("60 lamps with shadows; only the 16"),
        "{says}"
    );
}

#[test]
fn a_profile_sends_the_light_where_it_says_in_quick_and_traced_pictures() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let count = std::cell::Cell::new(0);
    let name = || format!("shape{}", count.get());
    let lamp = |more: Value| {
        count.set(count.get() + 1);
        let mut l = json!({"op": "light.point", "id": "bulb", "position": [-1, 1.5, 0],
               "lumens": 300, "shadows": false});
        let more = more.as_object().unwrap().clone();
        l.as_object_mut().unwrap().extend(more);
        floor_scene(&rt, &name(), l);
        floor_render(&rt, &name())
    };
    let bare = lamp(json!({}));
    let beam = lamp(json!({"profile": "narrow"}));
    let (under, aside) = (px(-1.0), px(-3.0));
    assert!(at(&beam, under, 64) > 1.5 * at(&bare, under, 64));
    assert!(at(&beam, aside, 64) < 0.3 * at(&bare, aside, 64));
    // Turned to the left it lights the left.
    let left = lamp(json!({"profile": "narrow", "target": [-3, 0, 0]}));
    assert!(at(&left, aside, 64) > 1.5 * at(&bare, aside, 64));
    assert!(at(&left, px(1.0), 64) < 0.3 * at(&bare, px(1.0), 64));
    // Every pattern looks the same traced.
    for kind in ["downlight", "up_down", "headlight"] {
        let quick = lamp(json!({"profile": kind, "direction": [-1, -1, 0.3]}));
        let out = json!({"camera": "cam", "size": [128, 128], "preset": "none",
            "exposure_ev100": 5, "quality": "final", "samples": 32});
        let (_, traced) = render(&rt, &name(), out);
        for (x, y) in [
            (px(-2.5), 52),
            (px(-3.5), 40),
            (px(-1.0), 90),
            (px(-4.0), 64),
        ] {
            let (a, b) = (at(&quick, x, y), at(&traced[0], x, y));
            assert!((a - b).abs() < 14.0, "{kind} at {x} {y}: {a} {b}");
        }
    }
}

#[test]
fn kelvin_changes_the_colour_and_not_the_brightness() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let see = |k: f64| {
        let light = json!({"op": "light.point", "id": "bulb", "position": [-1, 1.5, 0],
               "lumens": 150, "kelvin": k, "shadows": false});
        let name = format!("kelvin{k}");
        floor_scene(&rt, &name, light);
        let out = json!({"camera": "cam", "size": [128, 128], "preset": "none",
            "exposure_ev100": 1, "tonemap": "neutral"});
        let (_, pngs) = render(&rt, &name, out);
        let (w, _, c, v) = decode(&pngs[0]);
        let i = (64 * w + px(-2.0)) as usize * c;
        // This tone curve takes 0.04 off, and leaves the middle alone.
        let lin = |v: u16| (f64::from(v) / 255.0).powf(2.2) + 0.04;
        [lin(v[i]), lin(v[i + 1]), lin(v[i + 2])]
    };
    let bright = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let (warm, white, cool) = (see(2700.0), see(6500.0), see(12000.0));
    assert!((white[0] / white[2] - 1.0).abs() < 0.03, "{white:?}");
    assert!(
        warm[0] > 2.0 * warm[2] && cool[2] > 1.2 * cool[0],
        "{warm:?} {cool:?}"
    );
    for c in [warm, cool] {
        assert!(
            (bright(c) / bright(white) - 1.0).abs() < 0.05,
            "{c:?} {white:?}"
        );
    }
}

#[test]
fn a_lamp_on_a_moving_node_lights_where_it_is() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let light = json!({"op": "light.point", "id": "bulb", "parent": "f2",
        "position": [0, 1, 0], "lumens": 200, "profile": "downlight"});
    floor_scene(
        &rt,
        "ride",
        json!({"op": "node.create", "id": "f2", "translation": [-4, 0, 0]}),
    );
    let ops = json!([light, {"op": "track.set", "node": "f2", "path": "translation",
        "keys": [[0, [-4, 0, 0]], [30, [-1.5, 0, 0]]]}]);
    apply(&rt, json!({"version": 1, "scene": "ride", "ops": ops}));
    let out = json!({"camera": "cam", "size": [128, 128], "preset": "none",
        "exposure_ev100": 5, "frames": [0, 30]});
    let (_, two) = render(&rt, "ride", out);
    let (l, r) = (px(-4.0), px(-1.5));
    assert!(at(&two[0], l, 64) > 20.0 + 5.0 * at(&two[0], r, 64));
    assert!(at(&two[1], r, 64) > 20.0 + 5.0 * at(&two[1], l, 64));
}

#[test]
fn grooves_catch_no_light_from_behind() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    for (k, lamp) in [
        json!({"op": "light.area", "id": "l", "position": [0, -0.1, 0], "direction": [1, 0, 0],
            "size": [0.15, 0.15], "lumens": 4000}),
        json!({"op": "light.point", "id": "l", "position": [-2, -0.2, 0], "lumens": 4000, "shadows": false}),
        json!({"op": "light.directional", "id": "l", "direction": [1, 0.1, 0], "lux": 900, "shadows": false}),
    ]
    .into_iter()
    .enumerate()
    {
        let scene = format!("s{k}");
        let ops = json!([
            {"op": "texture.create", "id": "grooves", "pattern": {"kind": "planks", "repeat": 8, "map": "normal", "strength": 3}},
            {"op": "material.create", "id": "wood", "base_color": "#ffffff", "normal_texture": "grooves"},
            {"op": "mesh.plane", "id": "floor", "size": [3, 3]},
            {"op": "node.create", "id": "f", "mesh": "floor", "material": "wood"},
            lamp,
            {"op": "camera.look_at", "id": "cam", "eye": [0, 4, 0], "target": [0, 0, 0],
                "up": [0, 0, -1], "vertical_fov_deg": 30}]);
        apply(&rt, json!({"version": 1, "scene": scene, "ops": ops}));
        let out = json!({"camera": "cam", "size": [96, 96], "preset": "none", "exposure_ev100": 3});
        let (_, p) = render(&rt, &scene, out);
        let (.., v) = decode(&p[0]);
        let most = v.chunks(4).map(|c| c[0]).max();
        assert!(most < Some(3), "lamp {k}: {most:?}");
    }
}
