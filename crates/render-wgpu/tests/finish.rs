//! Lacquer (`coat`), the sheen of cloth and light under the surface (`subsurface`).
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

/// A ball of 1 m across with a material, 128 x 128 pixels, lit as `lamps` says.
fn ball(rt: &Runtime, scene: &str, material: Value, lamps: Value, out: Value) -> Vec<u8> {
    let mut m = json!({"op": "material.create", "id": "m"});
    for (k, v) in material.as_object().unwrap() {
        m[k] = v.clone();
    }
    let mut ops = vec![
        m,
        json!({"op": "mesh.sphere", "id": "s", "radius": 0.5, "segments": 64}),
        json!({"op": "node.create", "id": "n", "mesh": "s", "material": "m"}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 3], "target": [0, 0, 0], "vertical_fov_deg": 24}),
    ];
    ops.extend(lamps.as_array().unwrap().iter().cloned());
    apply(rt, json!({"version": 1, "scene": scene, "ops": ops}));
    let mut o = json!({"camera": "cam", "size": [128, 128], "background": [0, 0, 0]});
    for (k, v) in out.as_object().unwrap() {
        o[k] = v.clone();
    }
    render(rt, scene, o).1.remove(0)
}

fn sum(c: [f64; 3]) -> f64 {
    c[0] + c[1] + c[2]
}

const MIDDLE: [usize; 4] = [56, 56, 72, 72];

#[test]
fn lacquer_adds_a_sharp_highlight_and_edges_that_mirror() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    let lamp =
        json!([{"op": "light.directional", "id": "l", "direction": [0, 0, -1], "lux": 1000}]);
    let out = json!({"preset": "none", "exposure_ev100": 9});
    let dull = json!({"base_color": [0.3, 0.02, 0.02, 1], "roughness": 0.7});
    let mut coated = dull.clone();
    coated["coat"] = json!(1);
    let a = ball(&rt, "a", dull.clone(), lamp.clone(), out.clone());
    let b = ball(&rt, "b", coated.clone(), lamp, out);
    // The lamp in the middle, and only there.
    let at = [63, 63, 65, 65];
    assert!(sum(mean(&b, at)) > sum(mean(&a, at)) + 150.0);
    let side = [80, 60, 88, 68];
    assert!((sum(mean(&b, side)) - sum(mean(&a, side))).abs() < 25.0);

    // Under an even sky the edge mirrors far more than the middle, with traced reflections too.
    for quality in ["standard", "high"] {
        let out = json!({"preset": "flat", "quality": quality});
        let a = ball(
            &rt,
            &format!("c{quality}"),
            dull.clone(),
            json!([]),
            out.clone(),
        );
        let b = ball(&rt, &format!("d{quality}"), coated.clone(), json!([]), out);
        let more = |at| sum(mean(&b, at)) - sum(mean(&a, at));
        // 14 to 30 % of the light there, 4 % in the middle.
        let edge = [15, 60, 18, 68];
        assert!(more(edge) > 25.0, "{quality}: {}", more(edge));
        assert!(
            more(edge) > 2.0 * more(MIDDLE),
            "{quality}: {}",
            more(MIDDLE)
        );
    }
}

#[test]
fn cloth_shines_at_its_edges() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    let cloth = json!({"base_color": [0.05, 0.02, 0.05, 1], "roughness": 1,
        "sheen": [0.8, 0.2, 0.2], "sheen_roughness": 0.3});
    let plain = json!({"base_color": [0.05, 0.02, 0.05, 1], "roughness": 1});
    let out = json!({"preset": "flat"});
    let a = ball(&rt, "a", plain, json!([]), out.clone());
    let b = ball(&rt, "b", cloth, json!([]), out);
    let (edge, mid) = ([17, 60, 20, 68], MIDDLE);
    let [r, g, _] = mean(&b, edge);
    assert!(r > mean(&a, edge)[0] + 30.0 && r > g + 40.0, "{r} {g}");
    assert!(mean(&b, mid)[0] < mean(&a, mid)[0] + 40.0);
}

#[test]
fn light_under_the_surface_keeps_its_amount_and_softens() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    let base = json!({"base_color": [0.6, 0.6, 0.6, 1], "roughness": 0.6});
    let mut wax = base.clone();
    wax["subsurface"] = json!(0.15);
    wax["subsurface_color"] = json!([1, 0.3, 0.1]);
    // In even light nothing is gained or lost.
    let flat = json!({"preset": "flat"});
    let a = ball(&rt, "a", base.clone(), json!([]), flat.clone());
    let b = ball(&rt, "b", wax.clone(), json!([]), flat);
    let all = [40, 40, 88, 88];
    for (x, y) in mean(&a, all).into_iter().zip(mean(&b, all)) {
        assert!((x - y).abs() < 8.0, "{x} {y}");
    }
    // From the side: red light gets round into the dark half, blue hardly.
    let lamp =
        json!([{"op": "light.directional", "id": "l", "direction": [-1, 0, 0], "lux": 1000}]);
    let out = json!({"preset": "none", "exposure_ev100": 8});
    let a = ball(&rt, "c", base, lamp.clone(), out.clone());
    let b = ball(&rt, "d", wax, lamp, out);
    let dark = [52, 60, 58, 68];
    let (hard, soft) = (mean(&a, dark), mean(&b, dark));
    assert!(hard[0] < 3.0, "{hard:?}");
    assert!(
        soft[0] > 25.0 && soft[0] > 5.0 * soft[1] && soft[2] < 1.0,
        "{soft:?}"
    );
}

#[test]
fn thin_things_glow_with_a_light_behind() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    let ops = |under: f64| {
        json!([
            {"op": "material.create", "id": "m", "base_color": [0.7, 0.5, 0.3, 1], "roughness": 0.6, "subsurface": under},
            {"op": "mesh.box", "id": "leaf", "size": [1, 1, 0.01]},
            {"op": "node.create", "id": "n", "mesh": "leaf", "material": "m"},
            {"op": "light.point", "id": "l", "position": [0, 0, -1], "lumens": 4000},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 3], "target": [0, 0, 0], "vertical_fov_deg": 12}])
    };
    let mut seen = Vec::new();
    for (scene, under) in [("a", 0.0), ("b", 0.002), ("c", 0.03)] {
        apply(
            &rt,
            json!({"version": 1, "scene": scene, "ops": ops(under)}),
        );
        let out =
            json!({"camera": "cam", "size": [128, 128], "preset": "none", "exposure_ev100": 8});
        seen.push(sum(mean(&render(&rt, scene, out).1[0], MIDDLE)));
    }
    assert!(
        seen[0] < 5.0 && seen[1] < 60.0 && seen[2] > 120.0,
        "{seen:?}"
    );
}

/// Lit from behind, a leaf glows green, lit from the front it looks like any other sheet, and
/// what a leaf stands in the shadow of leaves it dark.
#[test]
fn light_shines_through_leaves() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    let sheet = |id: &str, x: f64, tag: &str| {
        json!({"op":"mesh.polygons","id":id,"faces":[[0,1,2,3]],"tags":[tag],
            "vertices":[[x-0.4,0.6,0],[x+0.4,0.6,0],[x+0.4,1.4,0],[x-0.4,1.4,0]]})
    };
    let look = |scene: &str, front: bool, wall: bool| {
        let mut ops = vec![
            sheet("leaf_m", -0.5, "leaf"),
            sheet("card_m", 0.5, "card"),
            json!({"op":"material.create","id":"green","base_color":[0.15,0.4,0.1,1],"roughness":1}),
            json!({"op":"node.create","id":"leaf","mesh":"leaf_m","material":"green"}),
            json!({"op":"node.create","id":"card","mesh":"card_m","material":"green"}),
            json!({"op":"light.directional","id":"sun","direction":[0,-0.3,if front { -1 } else { 1 }],"lux":5,"shadows":true}),
            json!({"op":"camera.look_at","id":"cam","eye":[0,1,3],"target":[0,1,0],"vertical_fov_deg":40}),
        ];
        if wall {
            ops.push(json!({"op":"mesh.box","id":"wall_m","size":[3,3,0.1]}));
            ops.push(
                json!({"op":"node.create","id":"wall","mesh":"wall_m","translation":[0,1.2,-0.8]}),
            );
        }
        apply(&rt, json!({"version":1,"scene":scene,"ops":ops}));
        let shot = json!({"camera":"cam","size":[200,100],"exposure_ev100":1.5});
        let (_, png) = render(&rt, scene, shot);
        // The sheets are 37 pixels wide, 23 left and right of the middle.
        (
            mean(&png[0], [68, 40, 88, 60]),
            mean(&png[0], [112, 40, 132, 60]),
        )
    };
    let (leaf, card) = look("behind", false, false);
    assert!(leaf[1] > card[1] + 30.0, "{leaf:?} {card:?}");
    assert!(
        leaf[1] > leaf[0] + 15.0 && leaf[1] > leaf[2] + 30.0,
        "{leaf:?}"
    );
    let (leaf, card) = look("front", true, false);
    assert!((leaf[1] - card[1]).abs() < 2.0, "{leaf:?} {card:?}");
    let (leaf, card) = look("shade", false, true);
    assert!((leaf[1] - card[1]).abs() < 2.0, "{leaf:?} {card:?}");
}
