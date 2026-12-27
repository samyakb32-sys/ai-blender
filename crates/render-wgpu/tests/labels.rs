//! Labels: cards beside the things, with lines that follow them.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

const W: usize = 320;
const H: usize = 180;

/// A small red box that moves down at the left, and a blue one that stands at the right.
fn stage() -> Option<Runtime> {
    let renderer = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = renderer.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    let rt = Runtime::new(Config::default()).with_renderer(renderer);
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"material.create","id":"red","base_color":[1,0,0,1]},
        {"op":"material.create","id":"blue","base_color":[0,0,1,1]},
        {"op":"mesh.box","id":"b","size":[0.6,0.6,0.6]},
        {"op":"node.create","id":"one","mesh":"b","material":"red","translation":[-1,1,0]},
        {"op":"node.create","id":"two","mesh":"b","material":"blue","translation":[1,0,0]},
        {"op":"track.set","node":"one","path":"translation","keys":[[0,[-1,1,0]],[20,[-1,-1,0]]],"interpolation":"linear"},
        {"op":"camera.look_at","id":"cam","eye":[0,0,8],"target":[0,0,0],"vertical_fov_deg":30}],
        "outputs":[]}));
    assert!(r.ok, "{r:?}");
    Some(rt)
}

fn render(rt: &Runtime, more: Value) -> engine3d_protocol::OutputResult {
    let mut req = json!({"kind":"render","camera":"cam","size":[W,H],"preset":"flat"});
    let o = req.as_object_mut().unwrap();
    if more.get("transparent").is_none() {
        o.insert("background".into(), json!([0.2, 0.2, 0.2]));
    }
    o.extend(more.as_object().unwrap().clone());
    let mut r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[req]}));
    r.outputs.remove(0)
}

fn pixels(rt: &Runtime, out: &engine3d_protocol::OutputResult, k: usize) -> Vec<[u8; 3]> {
    let png = rt.artifact(&out.artifacts[k].id).expect("stored").bytes;
    let mut reader = png::Decoder::new(std::io::Cursor::new(&png[..]))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let n = info.color_type.samples();
    buf[..info.buffer_size()]
        .chunks(n)
        .map(|c| [c[0], c[1], c[2]])
        .collect()
}

/// The corners of what looks like `is`: x from, x to, y from, y to.
fn bounds(img: &[[u8; 3]], is: impl Fn([u8; 3]) -> bool) -> Option<[usize; 4]> {
    let at: Vec<_> = (0..img.len()).filter(|i| is(img[*i])).collect();
    let (x, y) = (at.iter().map(|i| i % W), at.iter().map(|i| i / W));
    Some([x.clone().min()?, x.max()?, y.clone().min()?, y.max()?])
}

fn white(p: [u8; 3]) -> bool {
    p.iter().all(|c| *c > 245)
}

#[test]
fn a_card_stands_beside_its_thing_and_a_line_leads_to_it() {
    let Some(rt) = stage() else { return };
    let green = json!({"items":[{"text":"One","node":"one"}],"line":[0,1,0],"color":[0,0,0]});
    let out = render(&rt, json!({"labels":green}));
    assert!(out.ok && out.warnings.is_empty(), "{out:?}");
    let img = pixels(&rt, &out, 0);
    let card = bounds(&img, white).expect("a card");
    let red = bounds(&img, |p| p[0] > 120 && p[1] < 60 && p[2] < 60).expect("the box");
    // Left of the box, as high, with dark words on it.
    assert!(card[1] < red[0], "{card:?} {red:?}");
    assert!(card[2] < red[3] && card[3] > red[2], "{card:?} {red:?}");
    let dark = (card[2]..=card[3])
        .flat_map(|y| (card[0]..=card[1]).map(move |x| y * W + x))
        .filter(|i| img[*i][0] < 60)
        .count();
    assert!(dark > 30, "{dark}");
    // The line ends in the middle of the box.
    let line = bounds(&img, |p| p[1] > 180 && p[0] < 120 && p[2] < 120).expect("a line");
    let middle = (red[0] + red[1]) / 2;
    assert!(
        line[1] >= middle - 2 && line[1] <= middle + 6,
        "{line:?} {red:?}"
    );
    // Without labels nothing is written.
    let plain = pixels(&rt, &render(&rt, json!({})), 0);
    assert!(bounds(&plain, white).is_none());
}

#[test]
fn a_name_lies_on_its_place_and_goes_along() {
    let Some(rt) = stage() else { return };
    let on = json!({"items":[{"text":"A","node":"one","side":"on"},{"text":"Two","node":"two"}],
        "line":[0,1,0],"color":[0,0,0]});
    let out = render(&rt, json!({"labels":on,"frames":[0,20]}));
    assert!(out.ok && out.warnings.is_empty(), "{out:?}");
    // The box is at x -1 of 8 m away: left of the middle, first above it, then below.
    let middle = |k: usize| {
        let img = pixels(&rt, &out, k);
        let left: Vec<usize> = (0..W * H)
            .filter(|i| i % W < W / 2 && white(img[*i]))
            .collect();
        assert!(!left.is_empty());
        // No line leads to it: what is green is the rim of its card.
        let x = left.iter().map(|i| i % W);
        let (x0, x1) = (x.clone().min().unwrap(), x.max().unwrap());
        let green = |i: usize| img[i][1] > 180 && img[i][0] < 120;
        let far = |i: usize| i % W + 4 < x0 || (i % W > x1 + 4 && i % W < W / 2);
        assert!(!(0..W * H).any(|i| green(i) && far(i)));
        let y = |f: fn(usize, usize) -> usize| left.iter().map(|i| i / W).reduce(f).unwrap();
        (y(usize::min) + y(usize::max)) / 2
    };
    let (first, last) = (middle(0), middle(1));
    let step = H as f64 / (2.0 * 8.0 * 15f64.to_radians().tan());
    let want = [-1.0, 1.0].map(|d| H as f64 / 2.0 + d * step);
    assert!((first as f64 - want[0]).abs() < 4.0, "{first} {want:?}");
    assert!((last as f64 - want[1]).abs() < 4.0, "{last} {want:?}");
}

#[test]
fn words_stand_still_while_the_line_follows() {
    let Some(rt) = stage() else { return };
    let green = json!({"items":[{"text":"One","node":"one"},{"text":"Two","node":"two","from":15}],"line":[0,1,0]});
    let out = render(&rt, json!({"labels":green,"frames":[0,10,20]}));
    assert!(out.ok, "{out:?}");
    let all: Vec<_> = (0..3).map(|k| pixels(&rt, &out, k)).collect();
    let left = |img: &[[u8; 3]]| {
        let mut half = img.to_vec();
        for (i, p) in half.iter_mut().enumerate() {
            if i % W > W / 2 {
                *p = [0; 3];
            }
        }
        half
    };
    let cards: Vec<_> = all.iter().map(|i| bounds(&left(i), white)).collect();
    assert!(cards[0].is_some() && cards[0] == cards[2], "{cards:?}");
    let is_line = |p: [u8; 3]| p[1] > 180 && p[0] < 120 && p[2] < 120;
    let line = |k: usize| bounds(&left(&all[k]), is_line).expect("a line");
    // It leads up at first and down at the end.
    assert!(line(0)[2] + 30 < line(1)[2] && line(1)[3] + 30 < line(2)[3]);
    // The second one comes later.
    let right = |k: usize| {
        let half = all[k].iter().enumerate();
        half.filter(|(i, p)| i % W > W / 2 && white(**p)).count()
    };
    assert_eq!(right(0), 0);
    assert!(right(2) > 100);
}

#[test]
fn things_in_a_line_get_their_cards_above_and_below() {
    let Some(rt) = stage() else { return };
    let places = [-1.6, -0.5, 0.6, 1.7];
    let items: Vec<Value> = (places.iter().enumerate())
        .map(|(i, x)| json!({"text":format!("Part {i}"),"at":[x,0,0]}))
        .collect();
    let rows = |labels: Value| {
        let out = render(&rt, json!({"labels":labels,"frames":[0]}));
        assert!(out.ok && out.warnings.is_empty(), "{out:?}");
        let img = pixels(&rt, &out, 0);
        let whites = |from: usize, to: usize| {
            let part = &img[from * W..to * W];
            part.iter().filter(|p| white(**p)).count()
        };
        [whites(0, H * 2 / 5), whites(H * 3 / 5, H)]
    };
    let [above, below] = rows(json!(items));
    assert!(above > 300 && below > 300, "{above} {below}");
    // All on one side when asked.
    let mut top = items.clone();
    for l in &mut top {
        l["side"] = json!("top");
    }
    let [above, below] = rows(json!({"items":top,"line":[0,1,0]}));
    assert!(above > 600 && below == 0, "{above} {below}");
}

#[test]
fn a_transparent_picture_keeps_its_cards() {
    let Some(rt) = stage() else { return };
    let out = render(
        &rt,
        json!({"labels":[{"text":"One","node":"one"}],"transparent":true}),
    );
    assert!(out.ok, "{out:?}");
    let png = rt.artifact(&out.artifacts[0].id).expect("stored").bytes;
    let mut reader = png::Decoder::new(std::io::Cursor::new(&png[..]))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut buf).unwrap();
    let solid = buf
        .chunks(4)
        .filter(|p| p[3] == 255 && p[0] > 245 && p[1] > 245);
    assert!(solid.count() > 100);
}

#[test]
fn wrong_labels_say_what_is_wrong() {
    let Some(rt) = stage() else { return };
    for (labels, path) in [
        (json!([{"text":"One","node":"onee"}]), "/labels/0/node"),
        (json!([{"text":"One"}]), "/labels/0"),
        (json!([{"text":" ","node":"one"}]), "/labels/0/text"),
        (
            json!([{"text":"One","node":"one","side":"over"}]),
            "/labels/0/side",
        ),
        (
            json!({"items":[{"text":"One","node":"one"}],"size":2}),
            "/labels/size",
        ),
    ] {
        let out = render(&rt, json!({"labels":labels}));
        let e = out.error.expect("an error");
        let at = e.path.clone().unwrap_or_default();
        assert!(at.ends_with(path), "{path}: {e:?}");
    }
    let out = render(
        &rt,
        json!({"labels":[{"text":"One","node":"one"}],"panorama":true,"size":[64,32]}),
    );
    assert!(out.error.expect("an error").message.contains("panorama"));
    // Out of the picture: left out, and said.
    let out = render(&rt, json!({"labels":[{"text":"Far","at":[0,0,90]}]}));
    assert!(out.ok && out.warnings[0].contains("Far"), "{out:?}");
}
