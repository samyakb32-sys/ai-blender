//! Layers: views, pictures, words and colours laid over one another.

use engine3d_protocol::OutputResult;
use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

const DIR: &str = env!("CARGO_TARGET_TMPDIR");

/// A red ball in front of a wide green wall.
fn stage() -> Option<Runtime> {
    let renderer = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = renderer.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    let config = Config {
        asset_root: Some(DIR.into()),
        ..Config::default()
    };
    let rt = Runtime::new(config).with_renderer(renderer);
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"material.create","id":"red","base_color":[0.8,0.02,0.02,1]},
        {"op":"material.create","id":"green","base_color":[0.02,0.6,0.02,1]},
        {"op":"mesh.sphere","id":"b","radius":0.5},
        {"op":"mesh.box","id":"w","size":[8,8,0.1]},
        {"op":"node.create","id":"group"},
        {"op":"node.create","id":"ball","mesh":"b","material":"red","parent":"group"},
        {"op":"node.create","id":"wall","mesh":"w","material":"green","translation":[0,0,-2]},
        {"op":"track.set","node":"ball","path":"translation","interpolation":"linear",
         "keys":[[0,[0,0,0]],[10,[1,0,0]]]},
        {"op":"texture.create","id":"blink","path":"compose_blink.gif"},
        {"op":"camera.look_at","id":"cam","eye":[0,0,4],"target":[0,0,0],"vertical_fov_deg":40}],
        "outputs":[]}));
    // The moving picture is made below, by whichever test comes first.
    if !r.ok {
        panic!("{r:?}");
    }
    Some(rt)
}

/// Files the layers read.
fn files() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // A noisy picture.
        let noise: Vec<u8> = (0..64u32 * 36 * 3)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        save("compose_noise.png", &noise, 64, 36);
        // A red square on a screen that is darker on one side, with grey and white parts.
        let mut screen = Vec::new();
        for y in 0..40 {
            for x in 0..40 {
                let inside = (10..30).contains(&x) && (10..30).contains(&y);
                let g = 200 - x as u8;
                screen.extend(match (inside, y) {
                    (true, 10..16) => [120, 120, 120],
                    (true, 16..20) => [240, 240, 240],
                    (true, _) => [200, 30, 30],
                    _ => [20, g, 30],
                });
            }
        }
        save("compose_screen.png", &screen, 40, 40);
        // A black ring on white paper.
        let mut ring = Vec::new();
        for y in 0..40i32 {
            for x in 0..40i32 {
                let r = f64::from((x - 20).pow(2) + (y - 20).pow(2)).sqrt();
                let v = if (8.0..14.0).contains(&r) { 10 } else { 255 };
                ring.extend([v, v, v]);
            }
        }
        save("compose_ring.png", &ring, 40, 40);
        let mut gif = Vec::new();
        let mut enc = gif::Encoder::new(&mut gif, 4, 4, &[]).unwrap();
        for c in [[255, 0, 0], [0, 0, 255]] {
            let mut f = gif::Frame::from_rgb(4, 4, &c.repeat(16));
            f.delay = 20;
            enc.write_frame(&f).unwrap();
        }
        drop(enc);
        std::fs::write(format!("{DIR}/compose_blink.gif"), gif).unwrap();
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='5' height='10' fill='blue'/></svg>";
        std::fs::write(format!("{DIR}/compose_half.svg"), svg).unwrap();
    });
}

fn save(name: &str, rgb: &[u8], w: u32, h: u32) {
    let file = std::fs::File::create(format!("{DIR}/{name}")).unwrap();
    let mut enc = png::Encoder::new(file, w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header().unwrap().write_image_data(rgb).unwrap();
}

fn compose(rt: &Runtime, mut req: Value) -> OutputResult {
    req["kind"] = json!("compose");
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[req]}));
    r.outputs.into_iter().next().expect("one output")
}

struct Seen {
    w: usize,
    n: usize,
    px: Vec<u8>,
}

impl Seen {
    fn at(&self, x: usize, y: usize) -> &[u8] {
        let i = (y * self.w + x) * self.n;
        &self.px[i..i + self.n]
    }
}

fn read(bytes: &[u8]) -> Seen {
    let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut px = vec![0; r.output_buffer_size().unwrap()];
    let i = r.next_frame(&mut px).unwrap();
    let n = i.color_type.samples();
    Seen {
        w: i.width as usize,
        n,
        px,
    }
}

fn seen(rt: &Runtime, req: Value) -> Seen {
    let r = compose(rt, req);
    assert!(r.ok, "{:?}", r.error);
    read(&rt.artifact(&r.artifacts[0].id).unwrap().bytes)
}

fn near(a: &[u8], b: &[u8], by: u8) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= by)
}

/// Linear light of a stored level.
fn linear(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn rt() -> Option<Runtime> {
    files();
    stage()
}

#[test]
fn words_stand_behind_the_ball_and_in_front_of_the_wall() {
    let Some(rt) = rt() else { return };
    let view = json!({"camera":"cam"});
    let words = json!({"text":"IIIIIIIIII","letters":0.3,"color":[1,1,1]});
    let size = json!([160, 90]);
    let plain = seen(&rt, json!({"size":size,"layers":[view]}));
    let over = seen(&rt, json!({"size":size,"layers":[view, words]}));
    let cut = json!({"camera":"cam","only":["group"]});
    let behind = seen(&rt, json!({"size":size,"layers":[view, words, cut]}));
    // A single view is the render itself.
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[
        {"kind":"render","camera":"cam","size":size}]}));
    let render = read(&rt.artifact(&r.outputs[0].artifacts[0].id).unwrap().bytes);
    assert!(plain.px == render.px, "the view is changed");
    assert_eq!(plain.n, 3);
    let whites = |s: &Seen, xs: std::ops::Range<usize>| {
        xs.filter(|x| near(s.at(*x, 45), &[255, 255, 255], 2))
            .count()
    };
    // The ball is some 31 pixels wide.
    assert!(whites(&over, 68..92) > 6 && whites(&over, 20..60) > 8);
    assert_eq!(whites(&behind, 68..92), 0);
    assert_eq!(whites(&behind, 20..60), whites(&over, 20..60));
    assert_eq!(behind.at(80, 45), plain.at(80, 45));
    // Nothing of the old background is left round the ball where white is behind it.
    let full = json!({"color":[1,1,1]});
    let edge = seen(&rt, json!({"size":size,"layers":[full, cut]}));
    for y in 20..70 {
        for x in 50..110 {
            let c = edge.at(x, y);
            assert!(c[1] <= c[0].saturating_add(3), "{x} {y} {c:?}");
        }
    }
    // The other half of it.
    let rest = json!({"size":size,"layers":[{"camera":"cam","without":"ball"}]});
    let rest = seen(&rt, rest);
    assert_eq!(
        (rest.n, rest.at(80, 45)[3], rest.at(20, 45)[3]),
        (4, 0, 255)
    );
}

#[test]
fn a_picture_lies_exactly_where_it_is_put() {
    let Some(rt) = rt() else { return };
    let pic = |extra: Value| {
        let mut l = json!({"picture":"compose_noise.png"});
        for (k, v) in extra.as_object().unwrap() {
            l[k] = v.clone();
        }
        l
    };
    let file = read(&std::fs::read(format!("{DIR}/compose_noise.png")).unwrap());
    let same = seen(&rt, json!({"size":[64,36],"layers":[pic(json!({}))]}));
    assert!(same.px == file.px);
    // Half of a picture twice as large, to the right and down.
    let part = json!({"size":[128,72],"layers":[pic(json!({"wide":0.5,"at":[0.75,0.75]}))]});
    let part = seen(&rt, part);
    assert_eq!(part.n, 4);
    for (x, y) in [(0, 0), (63, 35), (10, 20)] {
        assert_eq!(&part.at(64 + x, 36 + y)[..3], file.at(x, y));
        assert_eq!(part.at(x, y)[3], 0);
    }
    let turned = |l: Value| seen(&rt, json!({"size":[64,36],"layers":[l]}));
    let mirror = turned(pic(json!({"mirror":true})));
    assert_eq!(mirror.at(3, 7), file.at(60, 7));
    let upside = turned(pic(json!({"turn":180})));
    assert_eq!(upside.at(3, 7), file.at(60, 28));
    // Clockwise: what was on top is on the right.
    let square = json!({"size":[40,40],"layers":[{"picture":"compose_screen.png","turn":90}]});
    let square = seen(&rt, square);
    assert_eq!(&square.at(27, 20)[..3], &[120, 120, 120]);
    // The right half of it, stretched over everything.
    let crop = turned(pic(json!({"crop":[0.5,0,0,0],"fit":"stretch"})));
    assert!(near(&crop.at(0, 5)[..3], file.at(32, 5), 1));
    // A square seen as a whole in a wide picture leaves room at both sides.
    let whole = |fit: &str| {
        let l = json!({"picture":"compose_ring.png","fit":fit,"wide":1,"high":1});
        seen(&rt, json!({"size":[80,40],"layers":[l]}))
    };
    assert_eq!((whole("contain").n, whole("cover").n), (4, 3));
    assert_eq!(whole("contain").at(10, 20)[3], 0);
    // A circle cut from a square.
    let round = json!({"picture":"compose_ring.png","corners":0.5});
    let round = seen(&rt, json!({"size":[40,40],"layers":[round]}));
    let solid = round.px.chunks(4).map(|p| f64::from(p[3]) / 255.0);
    let area: f64 = solid.sum();
    assert!((area - 400.0 * std::f64::consts::PI).abs() < 6.0, "{area}");
    let oval = json!({"color":[1,0,0],"mask":{"oval":true}});
    let oval = seen(&rt, json!({"size":[80,40],"layers":[oval]}));
    let area: f64 = oval.px.chunks(4).map(|p| f64::from(p[3]) / 255.0).sum();
    assert!((area - 800.0 * std::f64::consts::PI).abs() < 12.0, "{area}");
    // Drawings.
    let half = json!({"size":[64,64],"layers":[{"picture":"compose_half.svg"}]});
    let half = seen(&rt, half);
    assert_eq!(
        (half.at(10, 10), half.at(50, 10)[3]),
        (&[0, 0, 255, 255][..], 0)
    );
}

type Mix<'a> = &'a dyn Fn(f64, f64) -> f64;

#[test]
fn layers_mix_as_in_other_programs() {
    let Some(rt) = rt() else { return };
    let (d, s) = ([200u8, 100, 40], [120u8, 180, 60]);
    let coded = |c: [u8; 3]| c.map(linear);
    let mix = |blend: &str, opacity: f64| {
        let r = seen(
            &rt,
            json!({"size":[2,2],"layers":[{"color":coded(d)},
                {"color":coded(s),"blend":blend,"opacity":opacity}]}),
        );
        [r.px[0], r.px[1], r.px[2]]
    };
    let each = |f: &dyn Fn(f64, f64) -> f64| {
        [0, 1, 2].map(|k| {
            let v = f(f64::from(d[k]) / 255.0, f64::from(s[k]) / 255.0);
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        })
    };
    let hard = |d: f64, s: f64| {
        if s <= 0.5 {
            2.0 * d * s
        } else {
            1.0 - 2.0 * (1.0 - d) * (1.0 - s)
        }
    };
    let ways: [(&str, Mix); 9] = [
        ("normal", &|_, s| s),
        ("multiply", &|d, s| d * s),
        ("screen", &|d, s| 1.0 - (1.0 - d) * (1.0 - s)),
        ("overlay", &|d, s| hard(s, d)),
        ("hard_light", &hard),
        ("darken", &f64::min),
        ("lighten", &f64::max),
        ("add", &|d, s| d + s),
        ("difference", &|d, s| (d - s).abs()),
    ];
    for (name, f) in ways {
        assert!(
            near(&mix(name, 1.0), &each(f), 2),
            "{name} {:?}",
            mix(name, 1.0)
        );
    }
    assert!(near(&mix("normal", 0.5), &each(&|d, s| (d + s) / 2.0), 2));
    // A colour keeps the light and dark of what is below.
    let light =
        |c: [u8; 3]| 0.299 * f64::from(c[0]) + 0.587 * f64::from(c[1]) + 0.114 * f64::from(c[2]);
    let c = mix("color", 1.0);
    assert!((light(c) - light(d)).abs() < 2.0 && c[1] > c[0], "{c:?}");
    // From left to right, black to white, in even steps of what is stored.
    let g = json!({"gradient":{"colors":[[0,0,0],[1,1,1]],"angle":90}});
    let g = seen(&rt, json!({"size":[256,4],"layers":[g]}));
    for x in [0, 64, 128, 255] {
        assert!(near(g.at(x, 1), &[x as u8; 3], 1), "{x}");
    }
    let fade = json!({"gradient":{"colors":[[1,0,0,0],[1,0,0,1]]}});
    let fade = seen(&rt, json!({"size":[4,64],"layers":[fade]}));
    assert!(fade.at(1, 0)[3] < 6 && fade.at(1, 63)[3] > 249 && fade.at(1, 32)[0] == 255);
}

#[test]
fn screens_and_paper_are_taken_out() {
    let Some(rt) = rt() else { return };
    let l = json!({"picture":"compose_screen.png","key":true});
    let r = seen(&rt, json!({"size":[40,40],"layers":[l]}));
    for (x, y) in [(2, 2), (37, 20), (20, 36), (5, 30)] {
        assert_eq!(r.at(x, y)[3], 0, "{x} {y}");
    }
    for ((x, y), c) in [
        ((20, 25), [200, 30, 30]),
        ((20, 12), [120, 120, 120]),
        ((20, 17), [240, 240, 240]),
    ] {
        assert!(
            near(r.at(x, y), &[c[0], c[1], c[2], 255], 3),
            "{:?}",
            r.at(x, y)
        );
    }
    // The paper goes, what the ring holds does not.
    let l = json!({"picture":"compose_ring.png","key":true});
    let r = seen(&rt, json!({"size":[40,40],"layers":[l]}));
    assert_eq!(
        (r.at(1, 1)[3], r.at(20, 20)[3], r.at(9, 20)[3]),
        (0, 255, 255)
    );
    // Without the green light that the screen throws on grey.
    let l = json!({"color":[0.2,0.3,0.2]});
    let shot = json!({"camera":"cam","look":{"preset":"flat"},"key":{"color":[0.02,0.6,0.02]}});
    let r = seen(&rt, json!({"size":[64,36],"layers":[l, shot]}));
    assert!(
        r.at(32, 18)[0] > 100 && near(r.at(2, 2), r.at(60, 30), 3),
        "{:?}",
        r.at(2, 2)
    );
}

#[test]
fn shadows_and_lines_go_round_what_is_there() {
    let Some(rt) = rt() else { return };
    let base = json!({"color":[1,1,1]});
    let dot = |extra: Value| {
        let mut l = json!({"color":[1,0,0],"wide":0.2,"high":0.2});
        for (k, v) in extra.as_object().unwrap() {
            l[k] = v.clone();
        }
        seen(&rt, json!({"size":[100,100],"layers":[base, l]}))
    };
    let line = dot(json!({"outline":{"width":0.05,"color":[0,0,1]}}));
    // The square ends at 40, the line at 35.
    assert_eq!(line.at(50, 50), [255, 0, 0]);
    assert!(near(line.at(38, 50), &[0, 0, 255], 2) && line.at(32, 50) == [255; 3]);
    // Its corners are round.
    assert_eq!(line.at(35, 35), [255; 3]);
    let dark = dot(json!({"shadow":{"by":[0.1,0.1],"blur":0.0,"opacity":0.5}}));
    assert!(near(dark.at(65, 65), &[128; 3], 2) && dark.at(35, 35) == [255; 3]);
    let soft = dot(json!({"shadow":true}));
    let row: Vec<u8> = (60..70).map(|x| soft.at(x, 50)[0]).collect();
    assert!(
        row.windows(2).all(|w| w[0] <= w[1]) && row[0] < 200,
        "{row:?}"
    );
    // Out of focus: as much of it, spread.
    let blur = dot(json!({"blur":0.1}));
    let red = |s: &Seen| s.px.chunks(3).map(|p| 255.0 - f64::from(p[1])).sum::<f64>();
    let (a, b) = (red(&dot(json!({}))), red(&blur));
    assert!(
        (a - b).abs() < a * 0.03 && blur.at(38, 50)[1] < 200,
        "{a} {b}"
    );
}

#[test]
fn layers_move_come_and_go() {
    let Some(rt) = rt() else { return };
    let frames = |layers: Value, frames: Value| -> Vec<Seen> {
        let r = compose(
            &rt,
            json!({"size":[100,40],"layers":layers,"frames":frames}),
        );
        assert!(r.ok, "{:?}", r.error);
        let get = |a: &engine3d_protocol::ArtifactRef| read(&rt.artifact(&a.id).unwrap().bytes);
        r.artifacts.iter().map(get).collect()
    };
    let middle = |s: &Seen| {
        let there = (0..100).filter(|x| s.at(*x, 20)[0] > 128);
        let all: Vec<usize> = there.collect();
        all.iter().sum::<usize>() as f64 / all.len().max(1) as f64
    };
    let black = json!({"color":[0,0,0]});
    let dot = json!({"color":[1,1,1],"wide":0.1,"high":0.25,"ease":"linear","fade":3,"to":30,
        "keys":[{"frame":0,"at":[0.2,0.5]},{"frame":10,"at":[0.8,0.5],"scale":2}]});
    let all = frames(json!([black, dot]), json!([0, 5, 10, 25, 29, 30, 31]));
    for (s, at) in all.iter().zip([19.5, 49.5, 79.5, 79.5]) {
        assert!((middle(s) - at).abs() < 0.6, "{} {at}", middle(s));
    }
    let light = |s: &Seen| s.at(80, 20)[0];
    assert!(light(&all[4]) == 128 && light(&all[5]) == 64 && light(&all[6]) == 0);
    // A view goes with the frames, unless it is told one of its own.
    let ball = json!({"camera":"cam","only":"ball"});
    let mut still = ball.clone();
    still["frame"] = json!(0);
    let red = |s: &Seen| s.at(50, 20)[0] > 100;
    let went = frames(json!([black, ball]), json!([0, 10]));
    let stays = frames(json!([black, still]), json!([0, 10]));
    assert_eq!((red(&went[0]), red(&went[1])), (true, false));
    assert!(red(&stays[1]) && stays[0].px == stays[1].px);
    // Moving pictures move, also as textures: a new one every 6 frames.
    for l in [
        json!({"picture":"compose_blink.gif"}),
        json!({"texture":"blink"}),
    ] {
        let s = frames(json!([l]), json!([0, 5, 6, 11, 12]));
        let blue: Vec<bool> = s.iter().map(|s| s.at(3, 3)[2] > 200).collect();
        assert_eq!(blue, [false, false, true, true, false]);
    }
    let gif = json!({"size":[32,16],"layers":[black, dot],"gif":{"from":0,"to":9}});
    let r = compose(&rt, gif);
    assert_eq!(r.artifacts[0].mime, "image/gif");
    let clip = json!({"size":[32,16],"layers":[dot],"video":{"from":0,"to":5}});
    let r = compose(&rt, clip);
    assert_eq!((r.ok, r.artifacts[0].mime.as_str()), (true, "video/mp4"));
}

#[test]
fn films_have_layers_too() {
    let Some(rt) = rt() else { return };
    let film = |layers: Value| {
        let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[
            {"kind":"film","size":[64,36],"shots":[
                {"color":[0,0,0],"seconds":0.4,"layers":layers},
                {"camera":"cam","from":0,"to":3}]}]}));
        r.outputs.into_iter().next().unwrap()
    };
    let r = film(
        json!([{"color":[0,1,0],"wide":0.5,"high":1,"at":[0.25,0.5]},
        {"camera":"cam","only":"ball","at":[0.75,0.5],"wide":0.5}]),
    );
    assert!(r.ok, "{:?}", r.error);
    let sheet = r.artifacts.iter().find(|a| a.mime == "image/png").unwrap();
    let sheet = read(&rt.artifact(&sheet.id).unwrap().bytes);
    let c = sheet.at(4, 18);
    assert!(c[1] > 240 && c[0] < 10, "{c:?}");
    let e = film(json!([{"picture":"nothing.png"}])).error.unwrap();
    assert_eq!(
        e.path.as_deref(),
        Some("/outputs/0/shots/0/layers/0/picture")
    );
}

#[test]
fn colours_are_changed_by_layer_and_as_a_whole() {
    let Some(rt) = rt() else { return };
    let grey = |c: &[u8]| c[0].abs_diff(c[1]) < 3 && c[1].abs_diff(c[2]) < 3;
    let view = json!({"camera":"cam","grade":{"saturation":0}});
    let ball = json!({"camera":"cam","only":"ball"});
    let r = seen(&rt, json!({"size":[64,36],"layers":[view, ball]}));
    assert!(grey(r.at(4, 4)) && !grey(r.at(32, 18)));
    let all = json!({"size":[64,36],"layers":[{"camera":"cam"}],"grade":{"saturation":0}});
    let r = seen(&rt, all);
    assert!(grey(r.at(4, 4)) && grey(r.at(32, 18)));
}

#[test]
fn wrong_layers_are_refused_where_they_are_wrong() {
    let Some(rt) = rt() else { return };
    for (layer, path) in [
        (json!({}), ""),
        (json!({"camera":"cam","text":"a"}), ""),
        (json!({"camera":"came"}), "/camera"),
        (json!({"camera":"cam","only":["ball","bell"]}), "/only/1"),
        (json!({"camera":"cam","without":"bell"}), "/without"),
        (json!({"camera":"cam","look":{"size":[4,4]}}), "/look/size"),
        (
            json!({"camera":"cam","look":{"quality":"good"}}),
            "/look/quality",
        ),
        (json!({"camera":"cam","wide":21}), "/wide"),
        (json!({"camera":"cam","fit":"cover"}), "/fit"),
        (json!({"text":" "}), "/text"),
        (json!({"text":"a","letters":9}), "/letters"),
        (json!({"text":"a","only":"ball"}), "/only"),
        (json!({"text":"a","font":"compose_ring.png"}), "/font"),
        (json!({"text":"a","key":true}), "/key"),
        (json!({"color":[2,0,0]}), "/color"),
        (json!({"color":[1,0,0],"grade":"noir"}), "/grade"),
        (json!({"camera":"cam","grade":"noire"}), "/grade"),
        (json!({"picture":"../x.png"}), "/picture"),
        (
            json!({"picture":"compose_half.svg","opacity":2}),
            "/opacity",
        ),
        (json!({"texture":"blnk"}), "/texture"),
        (json!({"gradient":{"colors":[[0,0,0]]}}), "/gradient/colors"),
        (
            json!({"gradient":{"colors":[[0,0,0],[0,0]]}}),
            "/gradient/colors/1",
        ),
        (json!({"color":[1,0,0],"mask":{}}), "/mask"),
        (
            json!({"color":[1,0,0],"mask":{"oval":true,"soft":3}}),
            "/mask/soft",
        ),
        (json!({"color":[1,0,0],"crop":[0.5,0,0.5,0]}), "/crop"),
        (json!({"color":[1,0,0],"from":3,"to":2}), "/from"),
        (
            json!({"color":[1,0,0],"keys":[{"frame":1},{"frame":1}]}),
            "/keys/1/frame",
        ),
        (json!({"color":[1,0,0],"at":[0.5,99]}), "/at"),
    ] {
        let e = compose(&rt, json!({"size":[64,36],"layers":[layer]})).error;
        let e = e.unwrap_or_else(|| panic!("{layer} was taken"));
        let full = format!("/outputs/0/layers/0{path}");
        assert_eq!(e.path.as_deref(), Some(&full[..]), "{layer} {}", e.message);
    }
    for (req, path) in [
        (json!({"layers":[]}), "/layers"),
        (json!({"layers":[{"color":[1,0,0]}],"size":[0,4]}), "/size"),
        (json!({"layers":[{"color":[1,0,0]}],"frames":[]}), "/frames"),
        (json!({"layers":[{"color":[1,0,0]}],"grade":"x"}), "/grade"),
        (
            json!({"layers":[{"color":[1,0,0]}],"gif":{"from":4,"to":1}}),
            "/gif",
        ),
    ] {
        let e = compose(&rt, req.clone()).error;
        let e = e.unwrap_or_else(|| panic!("{req} was taken"));
        assert_eq!(e.path.as_deref(), Some(&format!("/outputs/0{path}")[..]));
    }
}

#[test]
fn layers_go_together_as_one() {
    let Some(rt) = rt() else { return };
    let size = json!([200, 100]);
    let black = json!({"color":[0,0,0]});
    // Half as wide and high as the picture, in its middle: places in it count from its own edges.
    let mut group = json!({"wide":0.5,"high":0.5,"layers":[
        {"color":[1,0,0]},
        {"color":[0,1,0],"at":[0,0.5],"wide":0.5}]});
    let s = seen(&rt, json!({"size":size,"layers":[black, group]}));
    assert!(near(s.at(48, 50), &[0, 0, 0], 1), "{:?}", s.at(48, 50));
    assert!(near(s.at(60, 50), &[0, 255, 0], 1));
    assert!(near(s.at(80, 50), &[255, 0, 0], 1) && near(s.at(148, 28), &[255, 0, 0], 1));
    assert!(near(s.at(100, 22), &[0, 0, 0], 1) && near(s.at(152, 50), &[0, 0, 0], 1));
    // Half seen as one, nothing of one shines through the other.
    group["opacity"] = json!(0.5);
    let s = seen(&rt, json!({"size":size,"layers":[black, group]}));
    let (a, b) = (s.at(60, 50), s.at(80, 50));
    assert!(near(&a[..1], &[0], 1) && a[1] > 100 && near(&b[1..], &[0, 0], 1));
    // A group moves as one.
    let moves = json!({"layers":[{"color":[1,1,1],"wide":0.2,"high":0.5}],
        "keys":[{"frame":0,"at":[0.2,0.5]},{"frame":10,"at":[0.8,0.5]}],"ease":"linear"});
    let r = compose(
        &rt,
        json!({"size":size,"layers":[black, moves],"frames":[0,5,10]}),
    );
    assert!(r.ok, "{:?}", r.error);
    for (a, x) in r.artifacts.iter().zip([40, 100, 160]) {
        let s = read(&rt.artifact(&a.id).unwrap().bytes);
        assert!(
            s.at(x, 50)[0] > 250 && s.at((x + 80) % 200, 50)[0] < 5,
            "{x}"
        );
    }
    // A picture inside of letters.
    let words = json!({"layers":[{"text":"HHH","letters":0.8}]});
    let view = json!({"camera":"cam","mask":words});
    let s = seen(&rt, json!({"size":size,"layers":[{"color":[1,1,1]}, view]}));
    let plain = seen(&rt, json!({"size":size,"layers":[{"camera":"cam"}]}));
    let (mut inside, mut outside) = (0, 0);
    for x in 0..200 {
        inside += usize::from(s.at(x, 50) == plain.at(x, 50));
        outside += usize::from(near(s.at(x, 50), &[255, 255, 255], 0));
    }
    assert!(inside > 60 && outside > 40, "{inside} {outside}");
    // Six in each other are too many, and a mistake deep inside is said where it is.
    let mut deep = json!({"color":[1,1,1]});
    for _ in 0..6 {
        deep = json!({"layers":[deep]});
    }
    let e = compose(&rt, json!({"size":size,"layers":[deep]})).error;
    assert!(e.unwrap().message.contains("five"));
    let wrong = json!({"layers":[black, {"picture":"nothing.png"}]});
    let e = compose(&rt, json!({"size":size,"layers":[black, wrong]}))
        .error
        .unwrap();
    assert_eq!(
        e.path.as_deref(),
        Some("/outputs/0/layers/1/layers/1/picture")
    );
}

#[test]
fn words_stand_on_one_line() {
    let Some(rt) = rt() else { return };
    let size = json!([400, 100]);
    let rows = |words: &str, more: Value| {
        let mut l = json!({"text":words,"letters":0.4,"at":[0.5,0.6]});
        l.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let r = compose(&rt, json!({"size":size,"layers":[{"color":[0,0,0]}, l]}));
        assert!(r.ok, "{:?}", r.error);
        let s = read(&rt.artifact(&r.artifacts[0].id).unwrap().bytes);
        let lit = |y: &usize| (0..400).any(|x| s.at(x, *y)[0] > 128);
        let rows: Vec<usize> = (0..100).filter(lit).collect();
        (rows[0], *rows.last().unwrap(), r.warnings)
    };
    // By their middle they stand differently, by their line they do not.
    let base = json!({"baseline":true});
    let (x, h) = (rows("xx", base.clone()), rows("HH", base.clone()));
    assert!(
        x.1.abs_diff(h.1) <= 1 && x.1.abs_diff(59) <= 1,
        "{x:?} {h:?}"
    );
    assert!(rows("xgx", base).1 > h.1 + 4);
    assert!(rows("xx", json!({})).1 + 3 < rows("HH", json!({})).1);
    // Broken by itself, or made smaller where one line is asked for; both are said.
    let long = "wide words that are far too long";
    let broken = rows(long, json!({}));
    let one = rows(long, json!({"one_line":true}));
    assert!(
        broken.1 - broken.0 > one.1 - one.0 + 10,
        "{broken:?} {one:?}"
    );
    assert!(
        broken.2.len() == 1 && one.2.len() == 1,
        "{broken:?} {one:?}"
    );
    assert!(one.2[0].contains("smaller") || one.2[0].contains("instead"));
    let lines = |far: f64| rows("H\nH", json!({"letters":0.25,"line_spacing":far}));
    let tight = lines(0.8);
    let loose = lines(1.2);
    assert!(
        tight.1 - tight.0 + 8 < loose.1 - loose.0,
        "{tight:?} {loose:?}"
    );
}

#[test]
fn stand_ins_hide_and_shadows_are_tuned() {
    let Some(rt) = rt() else { return };
    let ops = json!([
        {"op":"mesh.box","id":"post_m","size":[0.4,2,0.4]},
        {"op":"node.update","id":"wall","visible":false},
        {"op":"node.create","id":"post","mesh":"post_m","translation":[0,0.5,1.2]},
        {"op":"light.sun","id":"sun","elevation_deg":45,"azimuth_deg":20}]);
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":[]}));
    assert!(r.ok, "{:?}", r.error);
    let look = json!({"ground":true});
    let shot = |more: Value| {
        let mut l = json!({"camera":"cam","transparent":true,"without":"post","look":look});
        l.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        seen(
            &rt,
            json!({"size":[160,90],"layers":[{"color":[1,1,1]}, l]}),
        )
    };
    let s = shot(json!({}));
    // The post is a hole in the ball, with clean edges: white, red or shadow, nothing of the post.
    assert!(
        near(s.at(80, 45), &[255, 255, 255], 1),
        "{:?}",
        s.at(80, 45)
    );
    let red = |s: &Seen, x: usize| s.at(x, 45)[0] > s.at(x, 45)[1].saturating_add(40);
    assert!((60..100).filter(|x| red(&s, *x)).count() > 8);
    // The ball's shadow is there, that of the post is not: the photo has it already.
    assert!(s.at(66, 58)[0] < 200 || s.at(94, 58)[0] < 200);
    assert!(
        near(s.at(68, 66), &[255, 255, 255], 1),
        "{:?}",
        s.at(68, 66)
    );
    // Its shadows: darker, and blue.
    let (weak, strong) = (
        json!({"strength":0.3}),
        json!({"strength":3,"color":[0,0,1]}),
    );
    let weak = shot(json!({"ground_shadow":weak}));
    let strong = shot(json!({"ground_shadow":strong}));
    let mut dark = 0;
    for i in 58 * 160..69 * 160 {
        let at = |s: &Seen| s.at(i % 160, i / 160).to_vec();
        let (a, b, c) = (at(&s), at(&weak), at(&strong));
        if a[0] < 200 && a[0].abs_diff(a[1]) < 6 {
            dark += 1;
            assert!(
                b[0] > a[0] && c[0] < a[0] && c[2] > 200,
                "{a:?} {b:?} {c:?}"
            );
        }
    }
    assert!(dark > 15, "{dark}");
    let l = json!({"camera":"cam","ground_shadow":{"strength":2}});
    let e = compose(&rt, json!({"size":[32,32],"layers":[l]}))
        .error
        .unwrap();
    assert!(e.path.unwrap().contains("ground_shadow"));
}

#[test]
fn nothing_is_seen_through_the_wheels_of_a_car() {
    let Some(rt) = rt() else { return };
    for (kind, long) in [("car", 4.5), ("van", 5.2), ("bus", 11.0), ("truck", 8.2)] {
        let ops = json!([
            {"op":"model.create","id":kind,"kind":kind,"at":[0,0,0],"facing_deg":90},
            {"op":"camera.look_at","id":"side","eye":[0,1,20],"target":[0,1,0],"vertical_fov_deg":14}]);
        let own = json!({"version":1,"scene":kind,"ops":ops,"outputs":[{"kind":"compose",
            "size":[960,240],"layers":[{"camera":"side","transparent":true}]}]});
        let r = rt.apply_value(own).outputs.into_iter().next().unwrap();
        assert!(r.ok, "{:?}", r.error);
        let s = read(&rt.artifact(&r.artifacts[0].id).unwrap().bytes);
        // Pixels to the metre where the near side is; from the axles up to the doors.
        let by = 120.0 / (18.8 * 7f64.to_radians().tan());
        let row = |y: f64| (120.0 + (1.0 - y) * by) as usize;
        let half = (long / 2.0 - 0.5) * by;
        let mut open = 0;
        for y in row(0.75)..row(0.42) {
            for x in (480.0 - half) as usize..(480.0 + half) as usize {
                open += usize::from(s.at(x, y)[3] < 128);
            }
        }
        println!("{kind}: {open}");
        // Below the bed of a truck one does see through.
        assert!(open == 0 || kind == "truck", "{kind}: {open}");
    }
}
