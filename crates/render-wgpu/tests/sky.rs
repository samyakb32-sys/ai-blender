//! `preset: "sky"`: what is seen of it and what it lights.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::io::Cursor;
use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

const N: usize = 96;

struct Shot {
    rgb: Vec<[u8; 3]>,
    ev: f64,
}

impl Shot {
    fn at(&self, x: usize, y: usize) -> [i32; 3] {
        self.rgb[y * N + x].map(i32::from)
    }
}

fn renderer() -> Option<Arc<GpuRenderer>> {
    let r = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(r)
}

/// A picture of a fresh scene with these ops, under the sky.
fn shot(r: &Arc<GpuRenderer>, ops: Value, extra: Value) -> Shot {
    let rt = Runtime::new(Config::default()).with_renderer(r.clone());
    let mut out = json!({"kind":"render","camera":"cam","size":[N,N],"preset":"sky"});
    out.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":[out]}));
    let r = serde_json::to_value(r).unwrap();
    assert_eq!(r["outputs"][0]["ok"], true, "{r}");
    let o = &r["outputs"][0];
    let png = rt
        .artifact(o["artifacts"][0]["id"].as_str().unwrap())
        .unwrap();
    let mut d = png::Decoder::new(Cursor::new(&png.bytes[..]))
        .read_info()
        .unwrap();
    let mut buf = vec![0; d.output_buffer_size().unwrap()];
    let info = d.next_frame(&mut buf).unwrap();
    let n = info.color_type.samples();
    Shot {
        rgb: buf[..info.buffer_size()]
            .chunks(n)
            .map(|p| [p[0], p[1], p[2]])
            .collect(),
        ev: o["render"]["exposure_ev100"].as_f64().unwrap(),
    }
}

fn sun(up: f64, around: f64) -> Value {
    json!({"op":"light.sun","id":"sun","elevation_deg":up,"azimuth_deg":around})
}

fn look(eye: [f64; 3], target: [f64; 3]) -> Value {
    json!({"op":"camera.look_at","id":"cam","eye":eye,"target":target,"vertical_fov_deg":40})
}

#[test]
fn the_sky_shows_behind_everything() {
    let Some(rt) = renderer() else { return };
    let away = look([0.0, 1.0, 5.0], [0.0, 1.5, 0.0]);
    let noon = shot(&rt, json!([sun(50.0, 0.0), away]), json!({}));
    let [r, _, b] = noon.at(48, 2);
    assert!(b > r + 40, "{:?}", noon.at(48, 2));
    // Ground below the horizon: grey, not blue.
    let [r, _, b] = noon.at(48, 93);
    assert!((b - r).abs() < 15 && r > 100, "{:?}", noon.at(48, 93));
    // Low and in front of the camera: a white disc in an orange sky.
    let at = [0.0, 1.0 + 5.0 * 5f64.to_radians().tan(), 0.0];
    let low = shot(
        &rt,
        json!([sun(5.0, 180.0), look([0.0, 1.0, 5.0], at)]),
        json!({}),
    );
    let mid = low.at(48, 48);
    assert!(mid[0] > 245 && mid[1] > 200, "{mid:?}");
    let [r, _, b] = low.at(4, 52);
    assert!(r > b + 20, "{:?}", low.at(4, 52));
    // A colour named is the one shown.
    let own = shot(
        &rt,
        json!([sun(50.0, 0.0), away]),
        json!({"background":[0,1,0]}),
    );
    assert_eq!(own.at(48, 2), [0, 255, 0]);
}

#[test]
fn the_sky_lights_what_the_sun_does_not() {
    let Some(rt) = renderer() else { return };
    // The side of a white box away from the sun gets the light of the sky only.
    let ops = json!([
        sun(40.0, 180.0),
        {"op":"mesh.box","id":"m","size":[2,2,2]},
        {"op":"material.create","id":"white","base_color":[0.8,0.8,0.8,1],"roughness":1},
        {"op":"node.create","id":"box","mesh":"m","material":"white","translation":[0,3,0]},
        look([0.0, 4.0, 6.0], [0.0, 3.0, 0.0])
    ]);
    for extra in [json!({}), json!({"bounce":true})] {
        let s = shot(&rt, ops.clone(), extra);
        let [r, _, b] = s.at(48, 60);
        assert!(r > 30 && b > r, "{:?}", s.at(48, 60));
    }
    // As much more sky as there is more sun: with the exposure to match, the same picture.
    let with = |lux: f64| {
        let mut o = ops.clone();
        o[0] = json!({"op":"light.directional","id":"sun","direction":[0,-1,1],"lux":lux});
        shot(&rt, o, json!({}))
    };
    let (a, b) = (with(1000.0), with(64_000.0));
    assert!((b.ev - a.ev - 6.0).abs() < 0.01);
    let off = a.rgb.iter().flatten().zip(b.rgb.iter().flatten());
    assert!(off.map(|(a, b)| a.abs_diff(*b)).max().unwrap() <= 1);
}

#[test]
fn a_sky_needs_no_sun_of_its_own() {
    let Some(rt) = renderer() else { return };
    let cam = look([0.0, 1.0, 5.0], [0.0, 1.5, 0.0]);
    let lamp = json!({"op":"light.point","id":"lamp","position":[0,2,0]});
    let none = shot(&rt, json!([cam]), json!({}));
    let with = shot(&rt, json!([cam, lamp]), json!({}));
    assert!(none.at(48, 2)[2] > none.at(48, 2)[0] + 40);
    assert_eq!(none.at(48, 2), with.at(48, 2));
    assert!((14.0..16.0).contains(&none.ev), "{}", none.ev);
}

#[test]
fn the_floor_goes_over_into_the_ground() {
    let Some(rt) = renderer() else { return };
    let s = shot(
        &rt,
        json!([
            sun(60.0, 30.0),
            {"op":"mesh.box","id":"m","size":[0.2,0.2,0.2]},
            {"op":"node.create","id":"box","mesh":"m","translation":[0,0.1,0]},
            look([0.0, 3.0, 12.0], [0.0, 0.0, 0.0])
        ]),
        json!({"ground":true}),
    );
    // Straight down the picture beside the box, from below the horizon on: no edge.
    for y in 20..N - 1 {
        let (a, b) = (s.at(20, y), s.at(20, y + 1));
        assert!((0..3).all(|k| (a[k] - b[k]).abs() <= 6), "{y}: {a:?} {b:?}");
    }
}
