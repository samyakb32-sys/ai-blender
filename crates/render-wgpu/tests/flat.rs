//! Pictures without perspective, and pictures of everything around.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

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

struct Seen {
    w: usize,
    px: Vec<[u8; 3]>,
    png: Vec<u8>,
}

impl Seen {
    /// At a share of the width and height.
    fn at(&self, x: f64, y: f64) -> [u8; 3] {
        let h = self.px.len() / self.w;
        self.px[(y * h as f64) as usize * self.w + (x * self.w as f64) as usize]
    }
}

fn apply(rt: &Runtime, scene: &str, ops: Value, out: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":[out]}));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    v["outputs"][0].clone()
}

fn pictures(rt: &Runtime, scene: &str, ops: Value, out: Value) -> Vec<Seen> {
    let mut all = json!({"kind":"render","preset":"flat"});
    for (k, v) in out.as_object().unwrap() {
        all[k] = v.clone();
    }
    let o = apply(rt, scene, ops, all);
    assert_eq!(o["ok"], true, "{o}");
    let read = |a: &Value| {
        let png = rt.artifact(a["id"].as_str().unwrap()).unwrap();
        let png = png.bytes.to_vec();
        let mut r = png::Decoder::new(std::io::Cursor::new(&png))
            .read_info()
            .unwrap();
        let step = r.info().color_type.samples();
        let w = r.info().width as usize;
        let mut data = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut data).unwrap();
        let px = data.chunks(step);
        let px = px.map(|c| [c[0], c[1 % step], c[2 % step]]).collect();
        Seen { w, px, png }
    };
    let arts = o["artifacts"].as_array().unwrap();
    arts.iter().map(read).collect()
}

fn off(a: &Seen, b: &Seen) -> f64 {
    let one = |(a, b): (&[u8; 3], &[u8; 3])| -> u32 {
        (0..3).map(|k| u32::from(a[k].abs_diff(b[k]))).sum()
    };
    let sum: u32 = a.px.iter().zip(&b.px).map(one).sum();
    f64::from(sum) / (a.px.len() * 3) as f64
}

fn box_of(id: &str, size: [f64; 3], at: [f64; 3], color: [f64; 3]) -> Vec<Value> {
    let [r, g, b] = color;
    vec![
        json!({"op":"mesh.box","id":format!("{id}_mesh"),"size":size}),
        json!({"op":"material.create","id":format!("{id}_mat"),"base_color":[r,g,b,1],"roughness":1}),
        json!({"op":"node.create","id":id,"mesh":format!("{id}_mesh"),"material":format!("{id}_mat"),"translation":at}),
    ]
}

/// A camera without perspective shows what one with a tiny angle shows from very far away, in
/// every kind of picture.
#[test]
fn like_a_camera_that_is_very_far_away() {
    let Some(rt) = runtime() else { return };
    let mut ops = box_of("a", [0.6, 1.4, 0.6], [0.2, 0.7, -0.8], [0.8, 0.1, 0.05]);
    ops.extend(box_of("b", [0.5; 3], [1.0, 0.25, 0.4], [0.1, 0.3, 0.8]));
    let (way, far, high) = ([4.0, 2.5, 5.0f64], 300.0, 3.0);
    let long = way.iter().map(|v| v * v).sum::<f64>().sqrt();
    let from = |d: f64| [0, 1, 2].map(|k| way[k] / long * d);
    ops.extend([
        json!({"op":"mesh.sphere","id":"s","radius":0.4}),
        json!({"op":"material.create","id":"glass","transmission":1,"roughness":0}),
        json!({"op":"node.create","id":"g","mesh":"s","material":"glass","translation":[-0.6,0.4,0.6]}),
        json!({"op":"light.sun","id":"sun","elevation_deg":45,"azimuth_deg":-60}),
        json!({"op":"camera.look_at","id":"flat","eye":from(6.0),"target":[0,0,0],"ortho_height":high}),
        json!({"op":"camera.look_at","id":"far","eye":from(far),"target":[0,0,0],"near":far-20.0,"far":far+60.0,
            "vertical_fov_deg":(high/2.0/far).atan().to_degrees()*2.0}),
    ]);
    let mut ops = Value::Array(ops);
    for more in [
        json!({"preset":"sky"}),
        json!({"quality":"high"}),
        json!({"ao":true}),
        json!({"drawn":"cartoon"}),
        json!({"preset":"sky","transparent":true}),
        json!({"passes":["normal"]}),
    ] {
        let mut out = json!({"cameras":["flat","far"],"size":[160,120],"ground":true});
        for (k, v) in more.as_object().unwrap() {
            out[k] = v.clone();
        }
        let got = pictures(&rt, "far", ops.take(), out);
        ops = json!([]);
        let d = off(&got[0], &got[1]);
        assert!(d < 2.0, "{more}: {d}");
    }
}

/// Where it stands on its line of sight does not show; only `near` cuts things open.
#[test]
fn stands_anywhere_and_cuts_only_when_asked() {
    let Some(rt) = runtime() else { return };
    let mut ops = box_of("low", [2.0, 1.0, 2.0], [0.0, 0.5, 0.0], [0.0, 0.0, 1.0]);
    ops.extend(box_of(
        "roof",
        [2.0, 0.2, 2.0],
        [0.0, 2.0, 0.0],
        [1.0, 0.0, 0.0],
    ));
    let plan = |id: &str, y: f64, more: Value| {
        let mut c = json!({"op":"camera.look_at","id":id,"eye":[0,y,0],"target":[0,y-1.0,0],"up":[0,0,-1],"ortho_height":3});
        for (k, v) in more.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    };
    ops.push(plan("above", 9.0, json!({})));
    ops.push(plan("inside", 1.5, json!({})));
    ops.push(plan("cut", 9.0, json!({"near":7.5})));
    let out = json!({"cameras":["above","inside","cut"],"size":[64,64],"ground":true});
    let got = pictures(&rt, "cut", Value::Array(ops), out);
    assert!(off(&got[0], &got[1]) < 0.5, "{}", off(&got[0], &got[1]));
    let [r, _, b] = got[0].at(0.5, 0.5);
    assert!(r > b, "the roof is on top");
    let [r, _, b] = got[2].at(0.5, 0.5);
    assert!(b > r, "below the cut");
    // Depth is from its own place.
    let out = json!({"cameras":["above"],"size":[64,64],"passes":["depth"]});
    let depth = &pictures(&rt, "cut", json!([]), out)[0];
    let mm = u16::from_be_bytes([depth.at(0.5, 0.5)[0], depth.at(0.5, 0.5)[0]]);
    // The bytes of 6900 mm: only the first is looked at.
    assert_eq!(mm >> 8, 6900 >> 8);
}

/// Six boxes around the camera come out where they are, and the picture closes at its sides.
#[test]
fn everything_around() {
    let Some(rt) = runtime() else { return };
    let mut ops = Vec::new();
    let sides = [
        // Name, place, colour, where in the picture.
        ("ahead", [0.0, 0.0, -4.0], [1.0, 0.0, 0.0], (0.5, 0.5)),
        ("right", [4.0, 0.0, 0.0], [0.0, 1.0, 0.0], (0.75, 0.5)),
        ("left", [-4.0, 0.0, 0.0], [0.0, 0.0, 1.0], (0.25, 0.5)),
        ("over", [0.0, 4.0, 0.0], [1.0, 1.0, 0.0], (0.3, 0.02)),
        ("under", [0.0, -4.0, 0.0], [0.0, 1.0, 1.0], (0.6, 0.98)),
        ("behind", [0.0, 0.0, 4.0], [1.0, 0.0, 1.0], (0.999, 0.5)),
    ];
    for (id, at, color, _) in sides {
        ops.extend(box_of(id, [2.0; 3], at, color));
    }
    // It looks up a little; the picture is level all the same.
    ops.push(json!({"op":"camera.look_at","id":"cam","eye":[0,0,0],"target":[0,1,-4]}));
    let out = json!({"camera":"cam","panorama":true,"size":[256,128]});
    let got = &pictures(&rt, "around", Value::Array(ops), out)[0];
    assert_eq!((got.w, got.px.len()), (256, 256 * 128));
    let like = |[r, g, b]: [u8; 3], want: [f64; 3], id: &str| {
        for (v, w) in [r, g, b].into_iter().zip(want) {
            assert!((v > 90) == (w > 0.5), "{id}: {r} {g} {b}");
        }
    };
    for (id, _, color, (x, y)) in sides {
        like(got.at(x, y), color, id);
    }
    like(got.at(0.001, 0.5), [1.0, 0.0, 1.0], "behind, from the left");
    // Viewers know it by its note.
    let note = b"equirectangular";
    assert!(got.png.windows(note.len()).any(|w| w == note));
    // A clip of it.
    let clip = json!({"kind":"render","camera":"cam","panorama":true,"size":[64,32],"gif":{"from":0,"to":3}});
    let o = apply(&rt, "around", json!([]), clip);
    assert_eq!(o["artifacts"][0]["mime"], "image/gif", "{o}");
    // What does not go with it.
    for (more, path) in [
        (json!({"size":[100,100]}), "/outputs/0/size"),
        (json!({"passes":["depth"]}), "/outputs/0/passes"),
        (json!({"focus":{"distance":1}}), "/outputs/0/focus"),
        (json!({"drawn":"ink"}), "/outputs/0/drawn"),
    ] {
        let mut out = json!({"kind":"render","camera":"cam","panorama":true});
        for (k, v) in more.as_object().unwrap() {
            out[k] = v.clone();
        }
        let o = apply(&rt, "around", json!([]), out);
        assert_eq!(o["error"]["path"], path, "{o}");
    }
}

/// A roof above a plan is cut away: it throws no shadow and takes no light, but a wall that is
/// cut through does.
#[test]
fn what_is_cut_away_throws_no_shadow() {
    let Some(rt) = runtime() else { return };
    let base = |roof: bool| {
        let mut ops = [
            box_of("floor", [6.0, 0.2, 6.0], [0.0, -0.1, 0.0], [0.6; 3]),
            box_of("wall", [0.2, 3.0, 4.0], [-1.5, 1.5, 0.0], [0.6; 3]),
        ]
        .concat();
        if roof {
            ops.extend(box_of("roof", [7.0, 0.2, 7.0], [0.0, 3.2, 0.0], [0.6; 3]));
        }
        ops.extend([
            json!({"op":"light.sun","id":"sun","elevation_deg":50,"azimuth_deg":-90}),
            json!({"op":"camera.frame","id":"plan","view":"top","cut":1.4,"nodes":["floor"]}),
            json!({"op":"camera.frame","id":"above","view":"top","nodes":["floor"]}),
        ]);
        Value::Array(ops)
    };
    let look = |cameras: Value| json!({"cameras":cameras,"size":[96,96],"ground":false});
    let open = pictures(&rt, "open", base(false), look(json!(["plan"])));
    let shut = pictures(&rt, "shut", base(true), look(json!(["plan"])));
    assert!(off(&open[0], &shut[0]) < 0.5, "{}", off(&open[0], &shut[0]));
    // Lit on one side of the wall, dark on the other.
    let (lit, dark) = (shut[0].at(0.12, 0.5)[0], shut[0].at(0.4, 0.5)[0]);
    assert!(lit > dark + 40 || dark > lit + 40, "{lit} {dark}");
    // A camera that cuts nothing still sees the roof, also beside one that does.
    let both = pictures(&rt, "shut", json!([]), look(json!(["above", "plan"])));
    assert!(off(&both[0], &both[1]) > 5.0);
}
