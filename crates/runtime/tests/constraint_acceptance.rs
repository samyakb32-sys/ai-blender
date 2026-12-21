//! SPEC.md §6 acceptance cases that ran correctly but had no test: 10 (follow.json seek
//! order), 11 (frame-only failure), 14 (follow.json GLB bake) and the mesh-clear part of
//! 15. Also the small gaps fixed after the review in `docs/design/constraints/GAPS.md`:
//! canonical `start_deg`, the baked-sample budget, and inspect camera `up` and `base`.
//! The render half of case 10 (the aspect warning) is in `render-wgpu/tests/views.rs`.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

/// Eye distance for follow.json: a 2 x 1 x 1 box, 60° FOV, margin 0.2, aspect 1.
const FOLLOW_Z: f64 = 2.5784609691;

fn load(rel: &str) -> Value {
    let path = format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

fn apply(rt: &Runtime, req: Value) -> Value {
    serde_json::to_value(rt.apply_value(req)).unwrap()
}

/// follow.json with its own outputs replaced.
fn follow(outputs: Value) -> Value {
    let mut req = load("docs/design/constraints/follow.json");
    req["outputs"] = outputs;
    req
}

fn camera(inspect: &Value, id: &str) -> Value {
    inspect["cameras"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no camera {id}: {inspect:#}"))
        .clone()
}

fn arr(v: &Value) -> [f64; 3] {
    std::array::from_fn(|i| v[i].as_f64().unwrap())
}

fn close(a: [f64; 3], b: [f64; 3], tol: f64) {
    assert!(
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= tol),
        "{a:?} != {b:?}"
    );
}

#[test]
fn case10_follow_is_the_same_in_any_seek_order() {
    let rt = Runtime::new(Config::default());
    let frames = [60, 0, 30, 30];
    let outputs: Vec<Value> = frames
        .iter()
        .map(|f| json!({"kind":"inspect","frame":f}))
        .collect();
    let v = apply(&rt, follow(json!(outputs)));
    assert_eq!(v["ok"], true, "{v:#}");
    let mut seen = Vec::new();
    for (i, x) in [2.0, -2.0, 0.0, 0.0].iter().enumerate() {
        let out = &v["outputs"][i];
        assert_eq!(out["ok"], true, "{out:#}");
        let cam = camera(&out["inspect"], "cam");
        close(arr(&cam["eye"]), [*x, 0.5, FOLLOW_Z], 1e-9);
        close(arr(&cam["target"]), [*x, 0.5, 0.0], 1e-9);
        seen.push(cam);
    }
    // Repeated samples are identical, not just close.
    assert_eq!(seen[2], seen[3]);
}

#[test]
fn case11_an_unreachable_frame_fails_only_that_output() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op":"mesh.box","id":"m","size":[0.1,0.1,0.1]},
        {"op":"node.create","id":"marker","mesh":"m","translation":[0,0,-1]},
        {"op":"track.set","node":"marker","path":"translation","keys":[[0,[0,0,-1]],[2,[0,0,1]]]},
        {"op":"camera.look_at","id":"cam","eye":[0,0,0],"target":[0,0,-1]},
        {"op":"constraint.look_at","id":"aim","camera":"cam","target":"marker"}
    ]);
    let v = apply(
        &rt,
        json!({"version":1,"scene":"c11","ops":ops,"outputs":[
            {"kind":"inspect"},
            {"kind":"render","camera":"cam","frames":[0,1,2],"size":[64,64]},
            {"kind":"inspect","frame":2}
        ]}),
    );
    // The commit succeeds even though frame 1 cannot be solved.
    assert_eq!(v["ok"], true, "{v:#}");
    assert_eq!(v["outputs"][0]["ok"], true);
    let bad = &v["outputs"][1];
    assert_eq!(bad["ok"], false, "{bad:#}");
    assert_eq!(bad["error"]["code"], "CONSTRAINT_UNREACHABLE");
    assert_eq!(bad["error"]["path"], "/outputs/1/frames/1");
    assert_eq!(bad["error"]["frame"], 1.0);
    assert!(bad["artifacts"].as_array().is_none_or(|a| a.is_empty()));
    // At frame 2 the marker is behind the start, so the camera looks along +Z.
    let cam = camera(&v["outputs"][2]["inspect"], "cam");
    close(arr(&cam["eye"]), [0.0, 0.0, 0.0], 1e-12);
    close(arr(&cam["target"]), [0.0, 0.0, 1.0], 1e-12);

    // An up along the view direction at rest is rejected at the op's field.
    let v = apply(
        &rt,
        json!({"version":1,"scene":"c11up","ops":[
            {"op":"mesh.box","id":"m","size":[0.1,0.1,0.1]},
            {"op":"node.create","id":"marker","mesh":"m","translation":[0,0,-1]},
            {"op":"camera.look_at","id":"cam","eye":[0,0,0],"target":[0,0,-1]},
            {"op":"constraint.look_at","id":"aim","camera":"cam","target":"marker","up":[0,0,1]}
        ]}),
    );
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["code"], "CONSTRAINT_UNREACHABLE", "{v:#}");
    assert_eq!(v["error"]["path"], "/ops/3/up", "{v:#}");
}

/// Decoded GLB: (glTF JSON, binary chunk).
fn glb(out: &Value) -> (Value, Vec<u8>) {
    assert_eq!(out["ok"], true, "{out:#}");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(out["artifacts"][0]["data_base64"].as_str().unwrap())
        .unwrap();
    let jlen = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let gltf = serde_json::from_slice(&bytes[20..20 + jlen]).unwrap();
    (gltf, bytes[20 + jlen + 8..].to_vec())
}

fn floats(gltf: &Value, bin: &[u8], acc: usize) -> Vec<f32> {
    let a = &gltf["accessors"][acc];
    let view = &gltf["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
    let off = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    let width = match a["type"].as_str().unwrap() {
        "SCALAR" => 1,
        "VEC3" => 3,
        _ => 4,
    };
    let n = a["count"].as_u64().unwrap() as usize * width;
    (0..n)
        .map(|i| f32::from_le_bytes(bin[off + 4 * i..off + 4 * i + 4].try_into().unwrap()))
        .collect()
}

#[test]
fn case14_follow_bakes_the_camera_at_every_frame() {
    let rt = Runtime::new(Config::default());
    let v = apply(
        &rt,
        follow(json!([
            {"kind":"export","format":"glb","inline":true},
            {"kind":"export","format":"glb","inline":true,"animation":false}
        ])),
    );
    let (gltf, bin) = glb(&v["outputs"][0]);
    let cam = gltf["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["name"] == "cam" && n.get("camera").is_some())
        .unwrap();
    let anim = &gltf["animations"][0];
    let channel = |path: &str| {
        let ch = anim["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["target"]["node"] == cam && c["target"]["path"] == path)
            .unwrap_or_else(|| panic!("no camera {path} channel"));
        let s = &anim["samplers"][ch["sampler"].as_u64().unwrap() as usize];
        (
            floats(&gltf, &bin, s["input"].as_u64().unwrap() as usize),
            floats(&gltf, &bin, s["output"].as_u64().unwrap() as usize),
        )
    };
    let (t, pos) = channel("translation");
    let (tr, rot) = channel("rotation");
    assert_eq!(t.len(), 61, "61 ticks from 0 through 2 s");
    assert_eq!(t, tr);
    for (f, time) in t.iter().enumerate() {
        assert!((*time as f64 - f as f64 / 30.0).abs() < 1e-6);
        // The car moves from x = -2 to 2 over 60 frames; the camera keeps it centred.
        let x = -2.0 + 4.0 * f as f64 / 60.0;
        let p = [
            pos[3 * f] as f64,
            pos[3 * f + 1] as f64,
            pos[3 * f + 2] as f64,
        ];
        close(p, [x, 0.5, FOLLOW_Z], 1e-5);
        // Looking along -Z with +Y up is the identity rotation (either sign).
        let w = rot[4 * f + 3].abs() as f64;
        assert!(
            (w - 1.0).abs() < 1e-6,
            "frame {f}: {:?}",
            &rot[4 * f..4 * f + 4]
        );
    }

    // Without animation: no channels, and the camera sits at its solved rest pose.
    let (still, _) = glb(&v["outputs"][1]);
    assert!(still.get("animations").is_none());
    let node = &still["nodes"][cam];
    close(arr(&node["translation"]), [-2.0, 0.5, FOLLOW_Z], 1e-5);

    // A last key at 10000 frames is over the bake limit: that export alone fails.
    let mut req = follow(json!([
        {"kind":"inspect"},
        {"kind":"export","format":"glb","inline":true}
    ]));
    req["ops"][2]["keys"][1][0] = json!(10000);
    let v = apply(&Runtime::new(Config::default()), req);
    assert_eq!(v["ok"], true, "{v:#}");
    assert_eq!(v["outputs"][0]["ok"], true);
    let bad = &v["outputs"][1];
    assert_eq!(bad["error"]["code"], "CONSTRAINT_BAKE_LIMIT", "{bad:#}");
    assert!(bad["artifacts"].as_array().is_none_or(|a| a.is_empty()));
}

#[test]
fn bake_limit_counts_channel_samples() {
    // 120 nodes on a ring around a target animated over 9000 frames: under the frame
    // limit, but 120 x 9001 samples is over the 1,000,000-sample budget.
    let rt = Runtime::new(Config::default());
    let mut ops = vec![
        json!({"op":"mesh.box","id":"m","size":[0.1,0.1,0.1]}),
        json!({"op":"node.create","id":"t","mesh":"m"}),
        json!({"op":"track.set","node":"t","path":"translation","keys":[[0,[0,0,0]],[9000,[1,0,0]]]}),
    ];
    let names: Vec<String> = (0..120).map(|i| format!("n{i}")).collect();
    for n in &names {
        ops.push(json!({"op":"node.create","id":n,"mesh":"m"}));
    }
    ops.push(json!({"op":"constraint.circle","id":"ring","nodes":names,"target":"t","radius":5}));
    let v = apply(
        &rt,
        json!({"version":1,"scene":"budget","ops":ops,"outputs":[
            {"kind":"export","format":"glb","inline":true},
            {"kind":"export","format":"glb","inline":true,"animation":false}
        ]}),
    );
    assert_eq!(v["ok"], true, "{v:#}");
    let bad = &v["outputs"][0];
    assert_eq!(bad["error"]["code"], "CONSTRAINT_BAKE_LIMIT", "{bad:#}");
    assert_eq!(bad["error"]["path"], "/outputs/0/animation");
    assert!(bad["error"]["message"]
        .as_str()
        .unwrap()
        .contains("channel samples"));
    assert_eq!(v["outputs"][1]["ok"], true);
}

#[test]
fn case15_clearing_a_target_mesh() {
    let dining = load("docs/design/constraints/dining.json");
    let clear = |bounds: Option<&str>| {
        let rt = Runtime::new(Config::default());
        let mut ops = dining["ops"].as_array().unwrap().clone();
        if let Some(b) = bounds {
            let rest = ops.iter_mut().find(|o| o["id"] == "support").unwrap();
            rest["bounds"] = json!(b);
        }
        let setup = apply(&rt, json!({"version":1,"scene":"d","ops":ops}));
        assert_eq!(setup["ok"], true, "{setup:#}");
        let before = setup["scene_hash"].clone();
        let v = apply(
            &rt,
            json!({"version":1,"scene":"d","ops":[
                {"op":"node.update","id":"table","mesh":null},
                {"op":"material.create","id":"unrelated","base_color":[1,0,0,1]}
            ]}),
        );
        let after = apply(&rt, json!({"version":1,"scene":"d","ops":[]}))["scene_hash"].clone();
        (v, before, after)
    };
    // The spec's reading: with the table's own box, clearing its mesh leaves no box.
    // Nothing from the failed request is kept.
    let (v, before, after) = clear(Some("self"));
    assert_eq!(v["ok"], false, "{v:#}");
    assert_eq!(v["error"]["code"], "CONSTRAINT_BOUNDS");
    assert_eq!(v["error"]["path"], "/ops/0/mesh");
    assert_eq!(before, after);
    // The default (CONSTRAINTS.md decision 1): a meshless table uses its subtree, so the
    // lamp rests on the table's post instead and the request succeeds.
    let (v, _, _) = clear(None);
    assert_eq!(v["ok"], true, "{v:#}");
}

#[test]
fn start_deg_is_stored_in_one_form() {
    let hash = |start: f64| {
        let rt = Runtime::new(Config::default());
        let v = apply(
            &rt,
            json!({"version":1,"scene":"ring","ops":[
                {"op":"mesh.box","id":"m","size":[1,1,1]},
                {"op":"node.create","id":"t","mesh":"m"},
                {"op":"node.create","id":"a","mesh":"m"},
                {"op":"node.create","id":"b","mesh":"m"},
                {"op":"constraint.circle","id":"c","nodes":["a","b"],"target":"t","radius":2,"start_deg":start}
            ]}),
        );
        assert_eq!(v["ok"], true, "{v:#}");
        v["scene_hash"].clone()
    };
    assert_eq!(hash(10.0), hash(370.0));
    assert_eq!(hash(10.0), hash(-350.0));
    assert_ne!(hash(10.0), hash(20.0));
}

#[test]
fn inspect_reports_camera_up_and_authored_base() {
    let rt = Runtime::new(Config::default());
    let v = apply(
        &rt,
        json!({"version":1,"scene":"cams","ops":[
            {"op":"mesh.box","id":"m","size":[1,1,1]},
            {"op":"node.create","id":"box","mesh":"m","translation":[3,0,0]},
            {"op":"camera.look_at","id":"free","eye":[0,2,5],"target":[0,0,0],"up":[0,1,0]},
            {"op":"camera.look_at","id":"aimed","eye":[0,0,5],"target":[0,0,0]},
            {"op":"constraint.look_at","id":"aim","camera":"aimed","target":"box"}
        ],"outputs":[{"kind":"inspect"}]}),
    );
    assert_eq!(v["ok"], true, "{v:#}");
    let r = &v["outputs"][0]["inspect"];
    // An unconstrained camera has no base; its up is made square to the view.
    let free = camera(r, "free");
    assert!(free.get("base").is_none(), "{free:#}");
    let s = (1.0_f64 / 29.0).sqrt();
    close(arr(&free["up"]), [0.0, 5.0 * s, -2.0 * s], 1e-9);
    // A constrained camera shows the solved aim and what the agent authored.
    let aimed = camera(r, "aimed");
    close(arr(&aimed["target"]), [3.0, 0.0, 0.0], 1e-9);
    close(arr(&aimed["up"]), [0.0, 1.0, 0.0], 1e-9);
    close(arr(&aimed["base"]["target"]), [0.0, 0.0, 0.0], 1e-12);
    close(arr(&aimed["base"]["eye"]), [0.0, 0.0, 5.0], 1e-12);
    close(arr(&aimed["base"]["up"]), [0.0, 1.0, 0.0], 1e-12);
}

/// Skinned nodes (CONSTRAINTS.md decision 21): a skinned mesh is drawn from its joints,
/// so its own origin means nothing on screen. Every rule that moves or reads that origin
/// refuses it; `constraint.frame` fits the deformed vertices, so it may target one.
#[test]
fn skinned_nodes_are_refused_except_for_framing() {
    let arm = json!([
        {"op":"mesh.cylinder","id":"tube","radius":0.1,"height":2,"segments":12,"rings":8},
        {"op":"node.create","id":"base","translation":[1,0,0]},
        {"op":"node.create","id":"shoulder","parent":"base"},
        {"op":"node.create","id":"elbow","parent":"shoulder","translation":[0,1,0]},
        {"op":"node.create","id":"arm","mesh":"tube","parent":"base","translation":[0,1,0]},
        {"op":"skin.create","id":"arm_skin","node":"arm","joints":["shoulder","elbow"]},
        {"op":"mesh.box","id":"m","size":[1,1,1]},
        {"op":"node.create","id":"p","mesh":"m","translation":[3,0,0]},
        {"op":"node.create","id":"q","mesh":"m","translation":[5,0,0]},
        {"op":"camera.look_at","id":"cam","eye":[0,0,9],"target":[0,0,0]},
        {"op":"light.spot","id":"spot","position":[0,5,0],"direction":[0,-1,0]}
    ]);
    let with = |op: Value| {
        let mut ops = arm.as_array().unwrap().clone();
        ops.push(op);
        let rt = Runtime::new(Config::default());
        apply(&rt, json!({"version":1,"scene":"s","ops":ops}))
    };
    let refused = [
        (
            json!({"op":"constraint.offset","id":"k","node":"arm","target":"p","offset":[1,0,0]}),
            "/ops/11/node",
        ),
        (
            json!({"op":"constraint.look_at","id":"k","node":"p","target":"arm"}),
            "/ops/11/target",
        ),
        (
            json!({"op":"constraint.circle","id":"k","nodes":["q","arm"],"target":"p","radius":2}),
            "/ops/11/nodes/1",
        ),
        (
            json!({"op":"constraint.look_at","id":"k","camera":"cam","target":"arm"}),
            "/ops/11/target",
        ),
        (
            json!({"op":"constraint.look_at","id":"k","light":"spot","target":"arm"}),
            "/ops/11/target",
        ),
    ];
    for (op, path) in refused {
        let v = with(op.clone());
        assert_eq!(v["ok"], false, "{op}: {v:#}");
        assert_eq!(v["error"]["code"], "CONSTRAINT_UNSUPPORTED", "{op}");
        assert_eq!(v["error"]["path"], path, "{op}");
        assert!(
            v["error"]["message"].as_str().unwrap().contains("skinned"),
            "{op}: {v:#}"
        );
    }
    // A point rule says why, without talking about boxes.
    let v = with(json!({"op":"constraint.attach","id":"k","node":"arm","target":"p"}));
    assert!(
        !v["error"]["message"].as_str().unwrap().contains("box"),
        "{v:#}"
    );

    // Framing measures the skinned mesh as drawn, so it is allowed.
    let v = with(
        json!({"op":"constraint.frame","id":"k","camera":"cam","target":"arm","direction":[0,0,1]}),
    );
    assert_eq!(v["ok"], true, "{v:#}");
}
