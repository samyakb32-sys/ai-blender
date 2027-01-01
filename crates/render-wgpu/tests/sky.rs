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

#[test]
fn clouds_show_behind_everything_and_in_a_mirror() {
    let Some(rt) = renderer() else { return };
    let up = look([0.0, 1.0, 0.0], [0.0, 4.0, 4.0]);
    let grey = |c: [i32; 3]| c[2] - c[0] < 25;
    let share = |s: &Shot| s.rgb.iter().filter(|c| grey(c.map(i32::from))).count() * 100 / (N * N);
    let of = |clouds: Value| {
        let extra = json!({"clouds":clouds});
        shot(&rt, json!([sun(50.0, 180.0), up]), extra)
    };
    let (clear, some, all) = (of(json!(0.0)), of(json!(0.5)), of(json!(1.0)));
    let shares = [&clear, &some, &all].map(share);
    assert!(shares[0] == 0 && shares[2] > 95, "{shares:?}");
    assert!((15..90).contains(&shares[1]), "{shares:?}");
    assert!(of(json!(true)).rgb == of(json!(0.4)).rgb && of(json!(false)).rgb == clear.rgb);
    // Half a sky of clouds leaves the sun; a closed one is exposed for its own light.
    assert_eq!(clear.ev, some.ev);
    assert!(
        all.ev < clear.ev - 0.5 && all.ev > clear.ev - 4.0,
        "{}",
        all.ev
    );
    // A mirror on the ground shows the same sky, upside down.
    let ops = json!([
        sun(50.0, 180.0),
        {"op":"material.create","id":"m","base_color":[1,1,1,1],"metallic":1,"roughness":0},
        {"op":"mesh.plane","id":"p","size":[400,400]},
        {"op":"node.create","id":"n","mesh":"p","material":"m"},
        look([0.0, 1.0, 0.0], [0.0, -2.0, 4.0])
    ]);
    for traced in [false, true] {
        let extra = json!({"clouds":0.5,"reflections":traced});
        let seen = shot(&rt, ops.clone(), extra);
        let same = (0..N * N).filter(|i| {
            let (x, y) = (i % N, i / N);
            let (a, b) = (seen.at(x, y), some.at(x, N - 1 - y));
            (0..3).all(|k| (a[k] - b[k]).abs() < 30)
        });
        let same = same.count() * 100 / (N * N);
        assert!(same > 85, "{same} of 100 are alike, traced: {traced}");
    }
}

#[test]
fn a_closed_sky_leaves_hardly_any_shadow() {
    let Some(rt) = renderer() else { return };
    let ops = json!([
        sun(35.0, 90.0),
        {"op":"material.create","id":"m","base_color":[0.6,0.6,0.6,1],"roughness":1},
        {"op":"mesh.plane","id":"p","size":[400,400]},
        {"op":"mesh.box","id":"b","size":[1,2,1]},
        {"op":"node.create","id":"n","mesh":"p","material":"m"},
        {"op":"node.create","id":"post","mesh":"b","material":"m","translation":[0,1,0]},
        look([0.0, 8.0, 0.5], [0.0, 0.0, 0.0])
    ]);
    let of = |clouds: f64| {
        let s = shot(&rt, ops.clone(), json!({"clouds":clouds}));
        // Beside the post: in its shadow, and on the side of the sun.
        [s.at(26, 48), s.at(70, 48)].map(|c| c.iter().sum::<i32>())
    };
    let (sunny, dull) = (of(0.3), of(1.0));
    assert!(sunny[1] - sunny[0] > 120, "{sunny:?}");
    assert!((dull[1] - dull[0]).abs() < 30, "{dull:?}");
    assert!((200..680).contains(&dull[1]), "{dull:?}");
}

#[test]
fn clouds_shade_the_land_and_drift() {
    let Some(rt) = renderer() else { return };
    // From 2 km up: farther than cameras see by default, but land is there.
    let ops = json!([
        sun(50.0, 90.0),
        {"op":"material.create","id":"m","base_color":[0.3,0.3,0.3,1],"roughness":1},
        {"op":"mesh.plane","id":"p","size":[1600,1600]},
        {"op":"node.create","id":"n","mesh":"p","material":"m"},
        look([0.0, 2000.0, 0.5], [0.0, 0.0, 0.0])
    ]);
    let of = |clouds: Value, extra: Value| {
        let mut out = json!({"clouds":clouds,"exposure_ev100":14.5});
        out.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        shot(&rt, ops.clone(), out)
    };
    let sum = |s: &Shot, x: usize, y: usize| s.at(x, y).iter().sum::<i32>();
    let plain = of(json!({"cover":0.4}), json!({}));
    let shaded = of(json!({"cover":0.4,"shadows":true}), json!({}));
    let places: Vec<(usize, usize)> = (0..144)
        .map(|i| (12 + i % 12 * 6, 12 + i / 12 * 6))
        .collect();
    let share: Vec<f64> = (places.iter())
        .map(|&(x, y)| f64::from(sum(&shaded, x, y)) / f64::from(sum(&plain, x, y)))
        .collect();
    let dark = share.iter().filter(|s| **s < 0.7).count();
    let light = share.iter().filter(|s| **s > 0.93).count();
    assert!(dark > 14 && light > 14, "{dark} dark, {light} light");
    assert!(share.iter().all(|s| *s < 1.04 && *s > 0.1), "{share:?}");
    // Bounced light knows of them.
    let traced = of(json!({"cover":0.4,"shadows":true}), json!({"bounce":true}));
    let apart = places
        .iter()
        .filter(|&&(x, y)| (sum(&traced, x, y) - sum(&shaded, x, y)).abs() > 60);
    assert!(apart.count() < 14);
    // Wind: other land lies in the shade after two seconds.
    let wind = json!({"cover":0.4,"shadows":true,"wind":[150,0]});
    let start = of(wind.clone(), json!({"frames":[0]}));
    let later = of(wind, json!({"frames":[60]}));
    let moved = |a: &Shot, b: &Shot| {
        let far = places
            .iter()
            .filter(|&&(x, y)| (sum(a, x, y) - sum(b, x, y)).abs() > 60);
        far.count()
    };
    assert_eq!(moved(&start, &shaded), 0);
    assert!(moved(&start, &later) > 14, "{}", moved(&start, &later));
}

#[test]
fn small_things_in_a_big_land_have_sharp_shadows() {
    let Some(rt) = renderer() else { return };
    // Three pales 40 cm wide and as far apart, on land of a kilometre.
    let mut ops = json!([
        sun(45.0, 180.0),
        {"op":"material.create","id":"m","base_color":[0.6,0.6,0.6,1],"roughness":1},
        {"op":"mesh.plane","id":"p","size":[1000,1000]},
        {"op":"mesh.box","id":"b","size":[0.4,3,0.4]},
        {"op":"node.create","id":"n","mesh":"p","material":"m"},
        look([0.0, 9.0, 4.0], [0.0, 0.0, 2.0])
    ]);
    for (i, x) in [-0.8, 0.0, 0.8].iter().enumerate() {
        let pale = json!({"op":"node.create","id":format!("pale{i}"),"mesh":"b","material":"m",
                          "translation":[x,1.5,0]});
        ops.as_array_mut().unwrap().push(pale);
    }
    for quality in ["standard", "high"] {
        let s = shot(&rt, ops.clone(), json!({"quality":quality}));
        // Along a line across the shadows, which fall towards the camera or away from it.
        let changes = (20..76).map(|y| {
            let row: Vec<i32> = (0..N).map(|x| s.at(x, y).iter().sum()).collect();
            let (lo, hi) = (row.iter().min().unwrap(), row.iter().max().unwrap());
            if hi - lo < 150 {
                return 0;
            }
            let dark: Vec<bool> = row.iter().map(|v| v * 2 < lo + hi).collect();
            dark.windows(2).filter(|w| w[0] != w[1]).count()
        });
        let rows = changes.filter(|n| *n == 6).count();
        assert!(rows > 12, "{quality}: {rows} rows show three shadows");
    }
}

#[test]
fn a_road_far_away_lies_on_its_ground_without_gaps() {
    // Two strips seen from 400 m: one 5 cm above the ground, one as far below it.
    let Some(r) = renderer() else { return };
    for quality in ["standard", "high"] {
        let s = shot(
            &r,
            json!([
                {"op":"material.create","id":"red","base_color":[1,0,0,1],"roughness":1},
                {"op":"material.create","id":"green","base_color":[0,1,0,1],"roughness":1},
                {"op":"mesh.plane","id":"g","size":[500,500],"divisions":90},
                {"op":"mesh.plane","id":"r","size":[60,480],"divisions":70},
                {"op":"node.create","id":"ground","mesh":"g","material":"green"},
                {"op":"node.create","id":"road","mesh":"r","material":"red","translation":[-40,0.05,0]},
                {"op":"node.create","id":"pipe","mesh":"r","material":"red","translation":[40,-0.05,0]},
                sun(50.0, 30.0),
                look([0.0, 300.0, 300.0], [0.0, 0.0, 0.0])
            ]),
            json!({"quality":quality}),
        );
        for y in (N * 4 / 10..N * 7 / 10).step_by(2) {
            let [red, green, _] = s.at(N / 2 - 6, y);
            assert!(
                red > green + 40,
                "{quality}: a gap in row {y}: {red} {green}"
            );
            let [red, green, _] = s.at(N / 2 + 6, y);
            assert!(
                green > red + 40,
                "{quality}: seen through in row {y}: {red} {green}"
            );
        }
    }
}

#[test]
fn far_things_pale_in_haze() {
    let Some(rt) = renderer() else { return };
    // Two black walls that look equally large, one ten times as far away.
    let ops = |eye_y: f64| {
        json!([
            sun(40.0, 180.0),
            {"op":"material.create","id":"m","base_color":[0,0,0,1],"roughness":1},
            {"op":"mesh.box","id":"near","size":[20,40,1]},
            {"op":"mesh.box","id":"far","size":[200,400,1]},
            {"op":"node.create","id":"a","mesh":"near","material":"m","translation":[-12,0,-60]},
            {"op":"node.create","id":"b","mesh":"far","material":"m","translation":[120,0,-600]},
            look([0.0, eye_y, 0.0], [0.0, eye_y, -10.0])
        ])
    };
    let sum = |c: [i32; 3]| c.iter().sum::<i32>();
    let (left, right) = ((24, 46), (72, 46));
    let of = |eye_y: f64, extra: Value| {
        let s = shot(&rt, ops(eye_y), extra);
        [left, right].map(|(x, y)| sum(s.at(x, y)))
    };
    let clear = of(2.0, json!({}));
    let mist = of(2.0, json!({"haze":1000}));
    let fog = of(2.0, json!({"haze":100}));
    assert!((clear[0] - clear[1]).abs() < 20, "{clear:?}");
    assert!(
        mist[0] > clear[0] + 20 && mist[1] > mist[0] + 150,
        "{mist:?}"
    );
    assert!(fog[1] > 400 && (fog[1] - fog[0]).abs() < 90, "{fog:?}");
    // Ground fog 3 m deep hides nothing for an eye far above it.
    let low = json!({"haze":{"visibility":100,"top":3}});
    let (within, above) = (of(2.0, low.clone()), of(60.0, low));
    assert!(
        within[1] > 350 && above[1] < within[1] - 200,
        "{within:?} {above:?}"
    );
    // Red dust.
    let dust = json!({"haze":{"visibility":300,"color":[1,0.2,0.05]}});
    let s = shot(&rt, ops(2.0), dust);
    let c = s.at(right.0, right.1);
    assert!(c[0] > c[2] + 80, "{c:?}");
}

#[test]
fn mistakes_with_clouds_and_haze_are_named() {
    let rt = Runtime::new(Config::default());
    for (extra, path) in [
        (json!({"clouds":2}), "clouds"),
        (json!({"clouds":0.3,"preset":"studio"}), "clouds"),
        (json!({"clouds":{"cover":-1}}), "clouds/cover"),
        (json!({"clouds":{"height":9}}), "clouds/height"),
        (json!({"clouds":{"wind":[2000,0]}}), "clouds/wind"),
        (json!({"haze":0}), "haze"),
        (json!({"haze":{"visibility":0}}), "haze/visibility"),
        (json!({"haze":{"visibility":50,"top":0}}), "haze/top"),
        (
            json!({"haze":{"visibility":50,"color":[2,0,0]}}),
            "haze/color",
        ),
    ] {
        let mut out = json!({"kind":"render","camera":"cam"});
        let more = extra.as_object().unwrap().clone();
        out.as_object_mut().unwrap().extend(more);
        let ops = json!([look([0.0, 1.0, 5.0], [0.0; 3])]);
        let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":[out]}));
        let r = serde_json::to_value(r).unwrap();
        let text = r.to_string();
        assert!(text.contains(&format!("/outputs/0/{path}\"")), "{text}");
    }
}
