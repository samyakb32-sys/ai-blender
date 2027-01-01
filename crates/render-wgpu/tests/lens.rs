//! Lamps for some things only, things hidden from the camera, mirrors or shadows, films that
//! shimmer, glass that spreads colours, and the shapes of lenses.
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

/// The largest of the colours less the smallest.
fn colour([r, g, b]: [f64; 3]) -> f64 {
    r.max(g).max(b) - r.min(g).min(b)
}

/// Two white balls side by side in front of a white wall.
fn balls(rt: &Runtime, scene: &str, more: Value) {
    let ball = |id: &str, x: f64| json!({"op": "node.create", "id": id, "mesh": "ball", "material": "white", "translation": [x, 0, 0]});
    let mut ops = vec![
        json!({"op": "mesh.sphere", "id": "ball", "radius": 0.4, "segments": 48}),
        json!({"op": "mesh.box", "id": "slab", "size": [6, 6, 0.1]}),
        json!({"op": "material.create", "id": "white", "base_color": [0.6, 0.6, 0.6, 1], "roughness": 0.9}),
        ball("left", -0.6),
        ball("right", 0.6),
        json!({"op": "node.create", "id": "wall", "mesh": "slab", "material": "white", "translation": [0, 0, -1]}),
        json!({"op": "camera.look_at", "id": "cam", "eye": [0, 0, 6], "target": [0, 0, 0], "vertical_fov_deg": 24}),
    ];
    ops.extend(more.as_array().unwrap().iter().cloned());
    apply(rt, json!({"version": 1, "scene": scene, "ops": ops}));
}

fn picture(rt: &Runtime, scene: &str, out: Value) -> Vec<u8> {
    let mut o = json!({"camera": "cam", "size": [128, 128], "background": [0, 0, 0],
        "preset": "none", "exposure_ev100": 6});
    for (k, v) in out.as_object().unwrap() {
        o[k] = v.clone();
    }
    render(rt, scene, o).1.remove(0)
}

const LEFT: [usize; 4] = [28, 58, 40, 70];
const RIGHT: [usize; 4] = [88, 58, 100, 70];
const WALL: [usize; 4] = [58, 20, 70, 32];

/// At each quality: quick, traced and followed path by path.
fn each_quality(mut f: impl FnMut(Value)) {
    f(json!({}));
    f(json!({"quality": "high", "bounce": true}));
    f(json!({"quality": "final", "samples": 16}));
}

#[test]
fn a_lamp_lights_what_it_is_for() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    let lamp = |links: Value| {
        let mut l = json!({"op": "light.directional", "id": "red", "direction": [0, 0, -1],
            "lux": 400, "color": [1, 0, 0]});
        for (k, v) in links.as_object().unwrap() {
            l[k] = v.clone();
        }
        l
    };
    let white = json!({"op": "light.directional", "id": "white_light", "direction": [0.2, -0.3, -1], "lux": 100});
    balls(
        &rt,
        "s",
        json!([white, lamp(json!({})),
            {"op": "node.create", "id": "both", "children": ["left", "right"]}]),
    );
    let red = |png: &[u8], at| {
        let [r, g, _] = mean(png, at);
        r > g * 1.3
    };
    each_quality(|q| {
        // Kept from picture to picture: a change of the lists has to show.
        for (links, want) in [
            (json!({}), [true, true, true]),
            (json!({"only": "left"}), [true, false, false]),
            (json!({"only": "both"}), [true, true, false]),
            (
                json!({"only": "both", "except": "left"}),
                [false, true, false],
            ),
            (json!({"except": ["wall"]}), [true, true, false]),
        ] {
            apply(
                &rt,
                json!({"version": 1, "scene": "s", "ops": [lamp(links.clone())]}),
            );
            let png = picture(&rt, "s", q.clone());
            let got = [LEFT, RIGHT, WALL].map(|at| red(&png, at));
            assert_eq!(got, want, "{links} at {q}");
        }
    });
}

#[test]
fn things_hide_from_the_camera_mirrors_or_shadows() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    // The ball's shadow falls beside it, and a mirror below shows it once more.
    balls(
        &rt,
        "s",
        json!([
            {"op": "mesh.box", "id": "plate", "size": [3, 0.05, 1.6]},
            {"op": "material.create", "id": "mirror", "base_color": [0.95, 0.95, 0.95, 1], "metallic": 1, "roughness": 0},
            {"op": "material.create", "id": "green", "base_color": [0, 0.7, 0, 1], "roughness": 0.9},
            {"op": "node.create", "id": "floor", "mesh": "plate", "material": "mirror", "translation": [0, -0.75, 0.2], "rotation_euler_deg": [12, 0, 0]},
            {"op": "node.update", "id": "left", "material": "green"},
            {"op": "node.delete", "id": "right"},
            {"op": "light.directional", "id": "l", "direction": [1, 0, -1], "lux": 400}
        ]),
    );
    let green = |png: &[u8], at| {
        let [r, g, _] = mean(png, at);
        g > r * 1.5 && g > 4.0
    };
    // Where the ball is, where the mirror shows it, and its shadow.
    let (shown, shade) = ([28, 110, 38, 115], [70, 58, 78, 70]);
    each_quality(|q| {
        let traced = q.get("quality").is_some();
        for hide in ["", "camera", "reflections", "shadows"] {
            let from: Vec<&str> = [hide].into_iter().filter(|h| !h.is_empty()).collect();
            apply(
                &rt,
                json!({"version": 1, "scene": "s", "ops": [
                    {"op": "node.update", "id": "left", "hide_from": from}]}),
            );
            let png = picture(&rt, "s", q.clone());
            assert_eq!(green(&png, LEFT), hide != "camera", "{hide} at {q}");
            if traced {
                let want = hide != "reflections";
                assert_eq!(green(&png, shown), want, "mirrored: {hide} at {q}");
            }
            let dark = sum(mean(&png, shade)) < 0.6 * sum(mean(&png, WALL));
            assert_eq!(dark, hide != "shadows", "shadow: {hide} at {q}");
        }
    });
}

fn sum(c: [f64; 3]) -> f64 {
    c[0] + c[1] + c[2]
}

#[test]
fn a_film_shimmers_alike_at_every_quality() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    let ball = |op: &str, film: f64| {
        json!([
            {"op": op, "id": "m", "base_color": [0.7, 0.7, 0.7, 1], "metallic": 1,
             "roughness": 0.4, "iridescence": film, "film_nm": 280, "film_ior": 1.6},
            {"op": "node.update", "id": "left", "material": "m"},
            {"op": "light.directional", "id": "l", "direction": [0, 0, -1], "lux": 60}
        ])
    };
    balls(&rt, "s", ball("material.create", 0.0));
    each_quality(|q| {
        let mut seen = Vec::new();
        for film in [0.0, 1.0] {
            apply(
                &rt,
                json!({"version": 1, "scene": "s", "ops": ball("material.update", film)}),
            );
            seen.push(mean(&picture(&rt, "s", q.clone()), LEFT));
        }
        assert!(colour(seen[0]) < 6.0, "{seen:?} at {q}");
        assert!(colour(seen[1]) > 15.0, "{seen:?} at {q}");
    });
}

#[test]
fn a_prism_spreads_the_colours() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    let glass = |op: &str, dispersion: f64| json!({"op": op, "id": "g", "transmission": 1, "roughness": 0, "ior": 1.6, "dispersion": dispersion});
    apply(
        &rt,
        json!({"version": 1, "scene": "s", "ops": [
            glass("material.create", 0.0),
            {"op": "mesh.extrude", "id": "wedge", "outline": [[-0.2, -0.115], [0.2, -0.115], [0, 0.231]], "depth": 0.25},
            {"op": "mesh.box", "id": "slab", "size": [5, 0.1, 4]},
            {"op": "material.create", "id": "paper", "base_color": [0.75, 0.75, 0.75, 1], "roughness": 0.9},
            {"op": "node.create", "id": "table", "mesh": "slab", "material": "paper", "translation": [0.5, -0.05, 0]},
            {"op": "node.create", "id": "prism", "mesh": "wedge", "material": "g", "translation": [0, 0.126, 0], "rotation_euler_deg": [-90, 0, 0]},
            {"op": "light.spot", "id": "beam", "position": [-2.76, 0.13, 1.10], "target": [0, 0.02, -0.07], "lumens": 150000, "angle_deg": 2.2, "radius": 0.002},
            {"op": "camera.look_at", "id": "cam", "eye": [0.35, 1.75, 1.75], "target": [0.35, 0, 0.12], "vertical_fov_deg": 34}
        ]}),
    );
    let mut most = Vec::new();
    for dispersion in [0.0, 2.5] {
        apply(
            &rt,
            json!({"version": 1, "scene": "s", "ops": [glass("material.update", dispersion)]}),
        );
        let png = picture(
            &rt,
            "s",
            json!({"quality": "final", "samples": 16, "size": [180, 120], "exposure_ev100": 3.5}),
        );
        // Down a line across the beam, far behind the prism.
        let line: Vec<_> = (40..118)
            .map(|y| mean(&png, [158, y, 166, y + 2]))
            .collect();
        let peak = |k: usize| {
            (0..line.len())
                .max_by(|a, b| line[*a][k].total_cmp(&line[*b][k]))
                .unwrap() as i64
        };
        // Blue is bent more than red.
        most.push((peak(2) - peak(0), line[peak(2) as usize]));
    }
    assert!(most[0].0.abs() <= 1, "{most:?}");
    assert!(most[1].0 >= 6 && colour(most[1].1) > 60.0, "{most:?}");
}

#[test]
fn lamps_out_of_focus_have_the_shape_of_the_lens() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    apply(
        &rt,
        json!({"version": 1, "scene": "s", "ops": [
            {"op": "mesh.sphere", "id": "dot", "radius": 0.02, "segments": 16},
            {"op": "material.create", "id": "glow", "base_color": [0, 0, 0, 1], "emissive": [40, 40, 40]},
            {"op": "node.create", "id": "far", "mesh": "dot", "material": "glow", "translation": [0, 0, -3]},
            {"op": "camera.look_at", "id": "cam", "eye": [0, 0, 1], "target": [0, 0, 0], "vertical_fov_deg": 24}
        ]}),
    );
    // Width and height of what is bright.
    let size = |lens: Value| {
        let mut focus = json!({"distance": 1, "f_stop": 0.7});
        for (k, v) in lens.as_object().unwrap() {
            focus[k] = v.clone();
        }
        let png = picture(
            &rt,
            "s",
            json!({"focus": focus, "glow": false, "exposure_ev100": 2}),
        );
        let (w, h, c, v) = decode(&png);
        let (mut lo, mut hi) = ([w, h], [0, 0]);
        for y in 0..h {
            for x in 0..w {
                if v[(y * w + x) as usize * c] > 60 {
                    lo = [lo[0].min(x), lo[1].min(y)];
                    hi = [hi[0].max(x + 1), hi[1].max(y + 1)];
                }
            }
        }
        [0, 1].map(|i| f64::from(hi[i].saturating_sub(lo[i])))
    };
    let round = size(json!({}));
    assert!(
        (round[0] - round[1]).abs() <= 2.0 && round[0] > 10.0,
        "{round:?}"
    );
    // A film lens for wide screens makes them narrow.
    let oval = size(json!({"squeeze": 2}));
    assert!(oval[1] > 1.5 * oval[0], "{oval:?}");
    // Three corners: not as high as wide, or the other way round.
    let three = size(json!({"blades": 3}));
    assert!(
        (three[0] - three[1]).abs() >= 3.0,
        "{three:?} not {round:?}"
    );
}

#[test]
fn stars_and_streaks_come_from_bright_lamps() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    balls(
        &rt,
        "s",
        json!([
            {"op": "node.delete", "id": "wall"},
            {"op": "node.delete", "id": "left"},
            {"op": "mesh.sphere", "id": "dot", "radius": 0.05, "segments": 16},
            {"op": "material.create", "id": "glow", "base_color": [0, 0, 0, 1], "emissive": [60, 60, 60]},
            {"op": "node.create", "id": "bulb", "mesh": "dot", "material": "glow"}
        ]),
    );
    let at = |glare: Value, area| {
        let mut out = json!({"glow": false, "exposure_ev100": 3});
        if !glare.is_null() {
            out["glare"] = glare;
        }
        sum(mean(&picture(&rt, "s", out), area))
    };
    // Far to the side of the lamp, and as far above it.
    let (side, above) = ([20, 63, 40, 65], [63, 20, 65, 40]);
    assert!(at(json!(null), side) < 1.0);
    let [a, b] = [side, above].map(|p| at(json!("anamorphic"), p));
    assert!(a > 6.0 && a > 4.0 * b, "{a} beside, {b} above");
    let four = json!({"style": "star", "rays": 4, "turn_deg": 0, "length": 1});
    let [a, b] = [side, above].map(|p| at(four.clone(), p));
    assert!(a > 3.0 && b > 3.0, "{a} beside, {b} above");
}

#[test]
fn two_eyes_make_one_picture() {
    let Some(rt) = runtime_with(2, Config::default()) else {
        return;
    };
    apply(
        &rt,
        json!({"version": 1, "scene": "two", "ops": [
            {"op": "mesh.box", "id": "m", "size": [0.5, 3, 0.1]},
            {"op": "material.create", "id": "white", "base_color": "#ffffff"},
            {"op": "node.create", "id": "near", "mesh": "m", "material": "white", "translation": [-0.5, 0, 2]},
            {"op": "node.create", "id": "far", "mesh": "m", "material": "white", "translation": [0.5, 0, -2]},
            {"op": "light.sun", "id": "sun"},
            {"op": "camera.look_at", "id": "c", "eye": [0, 0, 5], "target": [0, 0, 0]}], "outputs": []}),
    );
    let picture = |stereo: Value| {
        let out =
            json!({"camera": "c", "size": [96, 64], "stereo": stereo, "background": [0, 0, 0]});
        let (_, png) = render(&rt, "two", out);
        image::load_from_memory(&png[0]).unwrap().to_rgb8()
    };
    let sizes = [
        ("red_cyan", (96, 64)),
        ("side_by_side", (192, 64)),
        ("cross_eyed", (192, 64)),
        ("top_bottom", (96, 128)),
    ];
    let pics = sizes.map(|(mode, size)| {
        let p = picture(json!({"mode": mode}));
        assert_eq!(p.dimensions(), size, "{mode}");
        p
    });
    // The first bright pixel of a row from `x0`.
    let edge = |p: &image::RgbImage, x0: u32, y: u32| {
        (0..96).find(|x| p.get_pixel(x0 + x, y)[1] > 60).unwrap() as i32
    };
    // What is near is further right for the left eye.
    let (beside, over) = (&pics[1], &pics[3]);
    let (l, r) = (edge(beside, 0, 32), edge(beside, 96, 32));
    assert!(l > r, "{l} {r}");
    assert_eq!((edge(&pics[2], 96, 32), edge(&pics[2], 0, 32)), (l, r));
    assert_eq!((edge(over, 0, 32), edge(over, 0, 96)), (l, r));
    // For glasses: red from the left eye, the rest from the right one.
    let edges = |k: usize| (0..96).find(|x| pics[0].get_pixel(*x, 32)[k] > 60).unwrap() as i32;
    assert_eq!((edges(1), edges(2)), (r, r));
    assert!(edges(0) > r, "{} {r}", edges(0));

    for more in [
        json!({"passes": ["color", "depth"]}),
        json!({"panorama": true}),
        json!({"stereo": {"eyes": -1}}),
    ] {
        let mut out = json!({"kind": "render", "camera": "c", "size": [96, 64], "stereo": true});
        for (k, v) in more.as_object().unwrap() {
            out[k] = v.clone();
        }
        let r = rt.apply_value(json!({"version": 1, "scene": "two", "ops": [], "outputs": [out]}));
        let r = serde_json::to_value(r).unwrap();
        assert!(r.to_string().contains("\"error\""), "{more}: {r}");
    }
}

/// A tall thing with straight sides, seen from below: they stay upright and side by side.
#[test]
fn upright_cameras_keep_walls_upright() {
    let Some(rt) = runtime_with(1, Config::default()) else {
        return;
    };
    apply(
        &rt,
        json!({"version": 1, "scene": "tall", "ops": [
            {"op": "mesh.box", "id": "m", "size": [2, 12, 2]},
            {"op": "material.create", "id": "white", "base_color": "#ffffff", "emissive": [1, 1, 1]},
            {"op": "node.create", "id": "tower", "mesh": "m", "material": "white", "translation": [0, 6, 0]},
            {"op": "camera.look_at", "id": "plain", "eye": [0, 1, 8], "target": [0, 5, 0], "vertical_fov_deg": 50},
            {"op": "camera.look_at", "id": "upright", "eye": [0, 1, 8], "target": [0, 5, 0], "vertical_fov_deg": 50, "upright": true}], "outputs": []}),
    );
    for quality in ["standard", "high", "final"] {
        let width = |camera: &str, y: u32| {
            let mut out = json!({"camera": camera, "size": [120, 90], "quality": quality, "background": [0, 0, 0]});
            if quality == "final" {
                out["samples"] = json!(4);
            }
            let (_, png) = render(&rt, "tall", out);
            let p = image::load_from_memory(&png[0]).unwrap().to_rgb8();
            (0..120).filter(|x| p.get_pixel(*x, y)[1] > 100).count() as i32
        };
        let (low, high) = (width("upright", 80), width("upright", 20));
        assert!((low - high).abs() <= 1, "{quality}: {low} {high}");
        let (low, high) = (width("plain", 80), width("plain", 20));
        assert!(low > high + 2, "{quality}: {low} {high}");
    }
}
