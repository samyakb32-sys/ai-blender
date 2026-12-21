//! Cameras and spot lights as constraint followers: `constraint.frame`, and
//! `constraint.look_at` with `camera` or `light`. Follows the five reference fits of
//! `docs/design/constraints/FRAMING.md` (both entry points, same selections) and the spot
//! rows of `ORIENTATION.md`, plus errors, warnings, inspect reports and the GLB bake.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::f64::consts::FRAC_1_SQRT_2;

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn ok(rt: &Runtime, scene: &str, ops: Value) -> Value {
    let v = run(rt, scene, ops, json!([]));
    assert_eq!(v["ok"], true, "{v:#}");
    v
}

fn err(rt: &Runtime, scene: &str, ops: Value) -> Value {
    let v = run(rt, scene, ops, json!([]));
    assert_eq!(v["ok"], false, "{v:#}");
    v["error"].clone()
}

fn inspect(rt: &Runtime, scene: &str, frame: Option<i64>) -> Value {
    let out = match frame {
        Some(f) => json!([{"kind":"inspect","frame":f}]),
        None => json!([{"kind":"inspect"}]),
    };
    let v = run(rt, scene, json!([]), out);
    assert_eq!(v["outputs"][0]["ok"], true, "{v:#}");
    v["outputs"][0]["inspect"].clone()
}

fn find<'a>(r: &'a Value, list: &str, id: &str) -> &'a Value {
    r[list]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no {list} entry {id}: {r:#}"))
}

fn arr<const N: usize>(v: &Value) -> [f64; N] {
    std::array::from_fn(|i| v[i].as_f64().unwrap())
}

fn close<const N: usize>(a: [f64; N], b: [f64; N]) {
    assert!(
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6),
        "{a:?} != {b:?}"
    );
}

fn all_satisfied(r: &Value) {
    for c in r["constraints"].as_array().unwrap() {
        assert_eq!(c["satisfied"], true, "{c:#}");
    }
}

/// A side-2 cube mesh `m`, made once per scene.
fn cube() -> Value {
    json!({"op":"mesh.box","id":"m","size":[2,2,2]})
}

/// FRAMING.md defaults for the reference fits: 90° FOV, margin 0, aspect 1, direction +Z,
/// up +Y, clips [0.05, 100]. `extra` overrides or adds fields.
fn one_shot(nodes: &[&str], extra: Value) -> Value {
    let mut o = json!({"op":"camera.frame","id":"shot","nodes":nodes,"vertical_fov_deg":90,
        "margin":0,"aspect":1,"direction":[0,0,1],"up":[0,1,0],"near":0.05,"far":100});
    for (k, v) in extra.as_object().unwrap() {
        o[k] = v.clone();
    }
    o
}

/// The same fit as a persistent constraint on camera `rig`.
fn persistent(target: &str, extra: Value) -> Vec<Value> {
    let near = extra.get("near").cloned().unwrap_or(json!(0.05));
    let far = extra.get("far").cloned().unwrap_or(json!(100));
    let mut c = json!({"op":"constraint.frame","id":"fit","camera":"rig","target":target,
        "margin":0,"aspect":1,"direction":[0,0,1],"up":[0,1,0]});
    for (k, v) in extra.as_object().unwrap() {
        if k != "near" && k != "far" {
            c[k] = v.clone();
        }
    }
    vec![
        json!({"op":"camera.look_at","id":"rig","eye":[0,0,50],"target":[0,0,0],
            "vertical_fov_deg":90,"near":near,"far":far}),
        c,
    ]
}

/// Fit `target` both ways in a fresh scene built by `setup`; return both eyes.
fn both(setup: &[Value], target: &str, extra: Value) -> ([f64; 3], [f64; 3]) {
    let rt = Runtime::new(Config::default());
    let mut ops: Vec<Value> = setup.to_vec();
    ops.push(one_shot(&[target], extra.clone()));
    ops.extend(persistent(target, extra));
    ok(&rt, "s", json!(ops));
    let r = inspect(&rt, "s", None);
    all_satisfied(&r);
    (
        arr(&find(&r, "cameras", "shot")["eye"]),
        arr(&find(&r, "cameras", "rig")["eye"]),
    )
}

fn group() -> Vec<Value> {
    vec![
        cube(),
        json!({"op":"node.create","id":"g"}),
        json!({"op":"node.create","id":"a","mesh":"m","parent":"g","translation":[-2,0,0]}),
        json!({"op":"node.create","id":"b","mesh":"m","parent":"g","translation":[4,0,0]}),
        json!({"op":"node.create","id":"h","mesh":"m","parent":"g","translation":[100,0,0],"visible":false}),
    ]
}

/// Name, setup ops, target, overrides, expected eye.
type Case<'a> = (&'a str, Vec<Value>, &'a str, Value, [f64; 3]);

#[test]
fn five_reference_fits_agree_between_one_shot_and_persistent() {
    let at = |t: [f64; 3]| {
        vec![
            cube(),
            json!({"op":"node.create","id":"a","mesh":"m","translation":t}),
        ]
    };
    let cases: Vec<Case> = vec![
        ("square", at([0.0; 3]), "a", json!({}), [0.0, 0.0, 2.0]),
        (
            "wide",
            vec![
                json!({"op":"mesh.box","id":"w","size":[8,2,2]}),
                json!({"op":"node.create","id":"a","mesh":"w","translation":[3,1,-2]}),
            ],
            "a",
            json!({"aspect":2,"margin":0.25}),
            [3.0, 1.0, 1.5],
        ),
        (
            "near bound",
            at([0.0, 2.0, 0.0]),
            "a",
            json!({"near":3}),
            [0.0, 2.0, 4.0],
        ),
        (
            "group",
            group(),
            "g",
            json!({"bounds":"auto"}),
            [1.0, 0.0, 5.0],
        ),
        (
            "oblique",
            at([0.0; 3]),
            "a",
            json!({"direction":[1,0,1]}),
            [1.0 + FRAC_1_SQRT_2, 0.0, 1.0 + FRAC_1_SQRT_2],
        ),
    ];
    for (name, setup, target, extra, want) in cases {
        let (shot, rig) = both(&setup, target, extra);
        println!("{name}: one-shot {shot:?}, persistent {rig:?}");
        close(shot, want);
        close(rig, want);
    }
}

#[test]
fn a_far_clip_too_short_fails_both_ways() {
    // Near bound case with far 4.99: the far side needs 5.
    let setup = vec![
        cube(),
        json!({"op":"node.create","id":"a","mesh":"m","translation":[0,2,0]}),
    ];
    let rt = Runtime::new(Config::default());
    let mut ops = setup.clone();
    ops.push(one_shot(&["a"], json!({"near":3,"far":4.99})));
    let e = err(&rt, "s", json!(ops));
    assert_eq!(e["code"], "INVALID_VALUE", "{e:#}");
    assert_eq!(e["path"], "/ops/2/far", "{e:#}");
    assert!(e["hint"].as_str().unwrap().contains('5'), "{e:#}");

    let mut ops = setup;
    ops.extend(persistent("a", json!({"near":3,"far":4.99})));
    let e = err(&rt, "s2", json!(ops));
    assert_eq!(e["code"], "CONSTRAINT_UNREACHABLE", "{e:#}");
    assert_eq!(e["path"], "/ops/3/camera", "{e:#}");
}

#[test]
fn group_selection_modes() {
    // `self` on a meshless root has nothing to fit.
    let rt = Runtime::new(Config::default());
    let mut ops = group();
    ops.push(one_shot(&["g"], json!({"bounds":"self"})));
    let e = err(&rt, "s", json!(ops));
    assert_eq!(e["code"], "INVALID_VALUE", "{e:#}");

    let mut ops = group();
    ops.extend(persistent("g", json!({"bounds":"self"})));
    let e = err(&rt, "s2", json!(ops));
    assert_eq!(e["code"], "CONSTRAINT_BOUNDS", "{e:#}");
    assert_eq!(e["path"], "/ops/6/target", "{e:#}");

    // With a visible mesh at the group origin, auto picks it alone; subtree spans all.
    let mut meshed = group();
    meshed[1] = json!({"op":"node.create","id":"g","mesh":"m"});
    let (shot, rig) = both(&meshed, "g", json!({"bounds":"auto"}));
    close(shot, [0.0, 0.0, 2.0]);
    close(rig, [0.0, 0.0, 2.0]);
    let (shot, rig) = both(&meshed, "g", json!({"bounds":"subtree"}));
    close(shot, [1.0, 0.0, 5.0]);
    close(rig, [1.0, 0.0, 5.0]);
}

#[test]
fn camera_frame_without_clips_keeps_its_legacy_fit() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            cube(),
            {"op":"node.create","id":"a","mesh":"m"},
            {"op":"camera.frame","id":"c","vertical_fov_deg":90,"margin":0,"direction":[0,0,1]}
        ]),
    );
    let r = inspect(&rt, "s", None);
    close(arr(&find(&r, "cameras", "c")["eye"]), [0.0, 0.0, 2.0]);
    // A lone clip needs its partner.
    let e = err(
        &rt,
        "s",
        json!([{"op":"camera.frame","id":"c","nodes":["a"],"near":0.1}]),
    );
    assert_eq!(e["code"], "INVALID_VALUE", "{e:#}");
    assert_eq!(e["path"], "/ops/0/near", "{e:#}");
}

#[test]
fn framed_camera_follows_an_animated_subject() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            cube(),
            {"op":"node.create","id":"a","mesh":"m"},
            {"op":"track.set","node":"a","path":"translation","keys":[[0,[0,0,0]],[30,[6,0,0]]]},
            {"op":"camera.look_at","id":"rig","eye":[0,0,50],"target":[0,0,0],"vertical_fov_deg":90},
            {"op":"constraint.frame","id":"fit","camera":"rig","target":"a","margin":0,"direction":[0,0,1]}
        ]),
    );
    for (f, x) in [(0, 0.0), (15, 3.0), (30, 6.0)] {
        let r = inspect(&rt, "s", Some(f));
        let cam = find(&r, "cameras", "rig");
        close(arr(&cam["eye"]), [x, 0.0, 2.0]);
        close(arr(&cam["target"]), [x, 0.0, 0.0]);
        all_satisfied(&r);
        let c = &r["constraints"][0];
        assert_eq!(c["writes"], "eye+aim", "{c:#}");
        assert_eq!(c["op"]["camera"], "rig", "{c:#}");
    }
}

#[test]
fn camera_look_at_tracks_a_node() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"ball"},
            {"op":"track.set","node":"ball","path":"translation","keys":[[0,[-2,0,0]],[30,[2,1,0]]]},
            {"op":"camera.look_at","id":"c","eye":[0,1,8],"target":[0,0,0]},
            {"op":"constraint.look_at","id":"aim","camera":"c","target":"ball"}
        ]),
    );
    let r = inspect(&rt, "s", Some(30));
    let cam = find(&r, "cameras", "c");
    close(arr(&cam["eye"]), [0.0, 1.0, 8.0]);
    close(arr(&cam["target"]), [2.0, 1.0, 0.0]);
    all_satisfied(&r);
    assert_eq!(r["constraints"][0]["writes"], "aim");
    assert_eq!(r["constraints"][0]["error_rad"], 0.0);

    // Re-aiming the camera by hand is masked.
    let v = ok(
        &rt,
        "s",
        json!([{"op":"camera.look_at","id":"c","eye":[0,1,8],"target":[5,0,0]}]),
    );
    let w = v["warnings"].to_string();
    assert!(
        w.contains("CONSTRAINT_MASKED") && w.contains("'aim'"),
        "{v:#}"
    );

    // A target at the eye has no direction.
    let e = err(
        &rt,
        "s",
        json!([{"op":"node.create","id":"at_eye","translation":[0,1,8]},
               {"op":"constraint.look_at","id":"aim","camera":"c","target":"at_eye"}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_UNREACHABLE", "{e:#}");
    assert_eq!(e["path"], "/ops/1/target", "{e:#}");
}

#[test]
fn spot_aims_and_point_or_directional_are_refused() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"t"},
            {"op":"light.spot","id":"spot","position":[0,2,0],"direction":[1,0,0]},
            {"op":"light.point","id":"bulb","position":[0,2,0]},
            {"op":"light.directional","id":"sun","direction":[0,-1,0]},
            {"op":"constraint.look_at","id":"aim","light":"spot","target":"t"}
        ]),
    );
    let r = inspect(&rt, "s", None);
    let spot = find(&r, "lights", "spot");
    assert_eq!(spot["kind"], "spot");
    close(arr(&spot["direction"]), [0.0, -1.0, 0.0]);
    close(arr(&spot["position"]), [0.0, 2.0, 0.0]);
    assert_eq!(r["constraints"][0]["writes"], "direction");
    all_satisfied(&r);
    assert_eq!(find(&r, "lights", "bulb")["kind"], "point");
    assert!(find(&r, "lights", "bulb").get("direction").is_none());

    for light in ["bulb", "sun"] {
        let e = err(
            &rt,
            "s",
            json!([{"op":"constraint.look_at","id":"aim2","light":light,"target":"t"}]),
        );
        assert_eq!(e["code"], "WRONG_KIND", "{e:#}");
        assert_eq!(e["path"], "/ops/0/light", "{e:#}");
    }
    // Turning the aimed spot into a point light is blamed on that op.
    let e = err(
        &rt,
        "s",
        json!([{"op":"node.create","id":"x"},
               {"op":"light.point","id":"spot","position":[0,2,0]}]),
    );
    assert_eq!(e["code"], "WRONG_KIND", "{e:#}");
    assert_eq!(e["path"], "/ops/1", "{e:#}");
}

#[test]
fn follower_fields_and_conflicts() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"t"},
            {"op":"node.create","id":"n"},
            {"op":"camera.look_at","id":"c","eye":[0,0,5],"target":[0,0,0]}
        ]),
    );
    let e = err(
        &rt,
        "s",
        json!([{"op":"constraint.look_at","id":"a","target":"t"}]),
    );
    assert_eq!(e["code"], "INVALID_VALUE", "{e:#}");
    assert_eq!(e["path"], "/ops/0/node", "{e:#}");
    let e = err(
        &rt,
        "s",
        json!([{"op":"constraint.look_at","id":"a","camera":"c","node":"n","target":"t"}]),
    );
    assert_eq!(e["code"], "INVALID_VALUE", "{e:#}");
    assert_eq!(e["path"], "/ops/0/node", "{e:#}");
    // A camera given as a node, and a node given as a camera, are the wrong kind of thing.
    let e = err(
        &rt,
        "s",
        json!([{"op":"constraint.look_at","id":"a","camera":"n","target":"t"}]),
    );
    assert_eq!(e["code"], "WRONG_KIND", "{e:#}");
    assert_eq!(e["path"], "/ops/0/camera", "{e:#}");
    let e = err(
        &rt,
        "s",
        json!([{"op":"constraint.look_at","id":"a","node":"c","target":"t"}]),
    );
    assert_eq!(e["code"], "WRONG_KIND", "a camera named as node: {e:#}");
    // Two aims on one camera conflict.
    let e = err(
        &rt,
        "s",
        json!([
            {"op":"constraint.look_at","id":"a","camera":"c","target":"t"},
            {"op":"constraint.frame","id":"b","camera":"c","target":"t"}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CONFLICT", "{e:#}");
    assert_eq!(e["constraints"], json!(["a", "b"]), "{e:#}");
    assert_eq!(e["path"], "/ops/1/camera", "{e:#}");
}

#[test]
fn aimed_spot_and_framed_camera_are_baked_into_glb() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            cube(),
            {"op":"node.create","id":"a","mesh":"m"},
            {"op":"track.set","node":"a","path":"translation","keys":[[0,[-3,0,0]],[30,[3,0,0]]]},
            {"op":"light.spot","id":"spot","position":[0,4,0],"direction":[0,-1,0]},
            {"op":"constraint.look_at","id":"aim","light":"spot","target":"a"},
            {"op":"camera.look_at","id":"rig","eye":[0,0,50],"target":[0,0,0],"vertical_fov_deg":90},
            {"op":"constraint.frame","id":"fit","camera":"rig","target":"a","margin":0,"direction":[0,0,1]}
        ]),
    );
    let v = run(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    let out = &v["outputs"][0];
    assert_eq!(out["ok"], true, "{v:#}");
    let glb = base64::engine::general_purpose::STANDARD
        .decode(out["artifacts"][0]["data_base64"].as_str().unwrap())
        .unwrap();
    let jlen = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let gltf: Value = serde_json::from_slice(&glb[20..20 + jlen]).unwrap();
    let bin = &glb[20 + jlen + 8..];
    let index = |name: &str| {
        gltf["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|n| {
                n["name"] == name && (n.get("camera").is_some() || n.get("extensions").is_some())
            })
            .unwrap()
    };
    // The rest pose ignores tracks, so the cube sits at the origin and the camera fits it.
    let rig = &gltf["nodes"][index("rig")];
    close(arr::<3>(&rig["translation"]), [0.0, 0.0, 2.0]);
    let anim = &gltf["animations"][0];
    let floats = |acc: usize| -> Vec<f32> {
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
    };
    let channel = |node: usize, path: &str| -> (Vec<f32>, Vec<f32>) {
        let ch = anim["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["target"]["node"] == node && c["target"]["path"] == path)
            .unwrap_or_else(|| panic!("no {path} channel for node {node}"));
        let s = &anim["samplers"][ch["sampler"].as_u64().unwrap() as usize];
        (
            floats(s["input"].as_u64().unwrap() as usize),
            floats(s["output"].as_u64().unwrap() as usize),
        )
    };
    // The spot turns at every frame 0..=30: 31 keys, forward (-Z) toward the cube.
    let (times, q) = channel(index("spot"), "rotation");
    assert_eq!(times.len(), 31);
    assert_eq!(q.len(), 31 * 4);
    let fwd = |k: usize| {
        let [x, y, z, w] = [q[4 * k], q[4 * k + 1], q[4 * k + 2], q[4 * k + 3]].map(f64::from);
        // Rotate -Z by (x, y, z, w).
        [
            -(2.0 * (x * z + w * y)),
            -(2.0 * (y * z - w * x)),
            -(1.0 - 2.0 * (x * x + y * y)),
        ]
    };
    for (k, x) in [(0, -3.0), (15, 0.0), (30, 3.0)] {
        let d = [x, -4.0, 0.0f64];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let got = fwd(k);
        assert!(
            (0..3).all(|i| (got[i] - d[i] / len).abs() < 1e-5),
            "frame {k}: {got:?}"
        );
    }
    // The framed camera slides along with the cube.
    let (times, t) = channel(index("rig"), "translation");
    assert_eq!(times.len(), 31);
    for (k, x) in [(0, -3.0f32), (30, 3.0)] {
        assert!(
            (t[3 * k] - x).abs() < 1e-5 && (t[3 * k + 2] - 2.0).abs() < 1e-5,
            "{t:?}"
        );
    }
    let sampled = out["warnings"].to_string();
    assert!(sampled.contains("'spot' (rotation)"), "{sampled}");
}
