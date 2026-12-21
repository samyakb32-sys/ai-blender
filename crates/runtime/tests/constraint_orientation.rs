//! `constraint.look_at`, `.upright` and `.yaw` on nodes, following the acceptance table of
//! `docs/design/constraints/ORIENTATION.md` (the node cases; spot lights come with
//! cameras), plus the combinations with translation rules and the GLB bake.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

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

fn node<'a>(r: &'a Value, id: &str) -> &'a Value {
    r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no node {id}"))
}

fn arr<const N: usize>(v: &Value) -> [f64; N] {
    std::array::from_fn(|i| v[i].as_f64().unwrap())
}

/// Rotate `v` by quaternion `q` (XYZW).
fn rot(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let [x, y, z, w] = q;
    let u = [x, y, z];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let t = cross(u, v).map(|c| 2.0 * c);
    let c = cross(u, t);
    [0, 1, 2].map(|i| v[i] + w * t[i] + c[i])
}

fn close<const N: usize>(a: [f64; N], b: [f64; N]) {
    assert!(
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6),
        "{a:?} != {b:?}"
    );
}

/// World forward (-Z) and top (+Y) of a node.
fn frame(r: &Value, id: &str) -> ([f64; 3], [f64; 3]) {
    let q = arr::<4>(&node(r, id)["world_rotation"]);
    (rot(q, [0.0, 0.0, -1.0]), rot(q, [0.0, 1.0, 0.0]))
}

fn all_satisfied(r: &Value) {
    for c in r["constraints"].as_array().unwrap() {
        assert_eq!(c["satisfied"], true, "{c:#}");
        assert!(c["error_rad"].as_f64().unwrap_or(0.0) < 1e-6, "{c:#}");
    }
}

#[test]
fn look_at_aims_forward_and_keeps_the_top_up() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"eye"},
            {"op":"node.create","id":"ball","translation":[2,0,0]},
            {"op":"constraint.look_at","id":"aim","node":"eye","target":"ball"}
        ]),
    );
    let r = inspect(&rt, "s", None);
    let (f, u) = frame(&r, "eye");
    close(f, [1.0, 0.0, 0.0]);
    close(u, [0.0, 1.0, 0.0]);
    // Yaw -90 degrees about +Y.
    let s = (PI / 4.0).sin();
    close(
        arr::<4>(&node(&r, "eye")["world_rotation"]),
        [0.0, -s, 0.0, s],
    );
    let c = &r["constraints"][0];
    assert_eq!(c["writes"], "rotation");
    assert_eq!(
        c["op"],
        json!({"op":"constraint.look_at","id":"aim","node":"eye","target":"ball"})
    );
    all_satisfied(&r);
    assert_eq!(
        node(&r, "eye")["base_rotation"],
        json!([0.0, 0.0, 0.0, 1.0])
    );
    assert!(node(&r, "eye").get("base_translation").is_none());

    // The target moves; the aim follows. Translating the follower is not masked.
    let v = ok(
        &rt,
        "s",
        json!([
            {"op":"node.update","id":"ball","translation":[0,2,-2]},
            {"op":"node.update","id":"eye","translation":[0,0,0.5]}
        ]),
    );
    assert_eq!(v["warnings"], json!([]));
    let r = inspect(&rt, "s", None);
    let (f, _) = frame(&r, "eye");
    let n = (4.0f64 + 6.25).sqrt();
    close(f, [0.0, 2.0 / n, -2.5 / n]);
    all_satisfied(&r);

    // Editing its rotation is masked and warns.
    let v = ok(
        &rt,
        "s",
        json!([{"op":"node.update","id":"eye","rotation_euler_deg":[0,45,0]}]),
    );
    let w = v["warnings"][0].as_str().unwrap();
    assert!(
        w.starts_with("CONSTRAINT_MASKED: eye.rotation is driven by 'aim'"),
        "{w}"
    );
    // Deleting the rule brings the authored rotation back.
    ok(&rt, "s", json!([{"op":"constraint.delete","id":"aim"}]));
    let (f, _) = frame(&inspect(&rt, "s", None), "eye");
    close(f, [-FRAC_1_SQRT_2, 0.0, -FRAC_1_SQRT_2]);
}

#[test]
fn look_at_under_a_turned_parent_solves_the_local_rotation() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"p","rotation_euler_deg":[0,90,0],"scale":[2,2,2]},
            {"op":"node.create","id":"c","parent":"p"},
            {"op":"node.create","id":"t","translation":[0,0,-2]},
            {"op":"constraint.look_at","id":"aim","node":"c","target":"t"}
        ]),
    );
    let r = inspect(&rt, "s", None);
    close(
        arr::<4>(&node(&r, "c")["world_rotation"]),
        [0.0, 0.0, 0.0, 1.0],
    );
    let s = (PI / 4.0).sin();
    close(
        arr::<4>(&node(&r, "c")["local_rotation"]),
        [0.0, -s, 0.0, s],
    );
    all_satisfied(&r);

    // A parent with unequal scale cannot carry an exact world rotation.
    let e = err(
        &rt,
        "s",
        json!([{"op":"node.update","id":"p","scale":[2,1,1]}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_UNSUPPORTED");
    assert_eq!(e["path"], "/ops/0/scale");
}

#[test]
fn upright_follows_a_scaled_ramp_and_keeps_heading() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"ramp","scale":[2,1,1]},
            {"op":"node.create","id":"post","translation":[3,0,0]},
            {"op":"constraint.upright","id":"stand","node":"post","target":"ramp","normal":[1,1,0]}
        ]),
    );
    let r = inspect(&rt, "s", None);
    let (f, u) = frame(&r, "post");
    let k = 5f64.sqrt();
    close(u, [1.0 / k, 2.0 / k, 0.0]);
    close(f, [0.0, 0.0, -1.0]);
    assert_eq!(r["constraints"][0]["writes"], "tilt");
    all_satisfied(&r);
    // Without yaw, the authored heading still applies and is not masked.
    let v = ok(
        &rt,
        "s",
        json!([{"op":"node.update","id":"post","rotation_euler_deg":[0,90,0]}]),
    );
    assert_eq!(v["warnings"], json!([]));
    let (f, u) = frame(&inspect(&rt, "s", None), "post");
    close(u, [1.0 / k, 2.0 / k, 0.0]);
    // Old forward -X projected flat against the new top.
    let p: [f64; 3] = [-1.0 + 1.0 / 5.0, 2.0 / 5.0, 0.0];
    let n = (p[0] * p[0] + p[1] * p[1]).sqrt();
    close(f, [p[0] / n, p[1] / n, 0.0]);
}

#[test]
fn chairs_yaw_to_face_the_table() {
    let rt = Runtime::new(Config::default());
    let mut ops = vec![json!({"op":"node.create","id":"table"})];
    let seats = [
        ("a", [2.0, 0.0, 0.0], 90.0f64),
        ("b", [0.0, 0.0, -2.0], 180.0),
        ("c", [-2.0, 0.0, 0.0], -90.0),
        ("d", [0.0, 0.0, 2.0], 0.0),
    ];
    for (id, p, _) in seats {
        ops.push(json!({"op":"node.create","id":id,"translation":p}));
        ops.push(
            json!({"op":"constraint.yaw","id":format!("face_{id}"),"node":id,"target":"table"}),
        );
    }
    ok(&rt, "s", Value::Array(ops));
    let r = inspect(&rt, "s", None);
    for (id, _, deg) in seats {
        let (f, u) = frame(&r, id);
        let a = deg.to_radians();
        // Forward is -Z turned by `deg` about +Y.
        close(f, [-a.sin(), 0.0, -a.cos()]);
        close(u, [0.0, 1.0, 0.0]);
    }
    all_satisfied(&r);
}

#[test]
fn yaw_keeps_tilt_and_combines_with_a_resting_slide() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"mesh.box","id":"m"},
            {"op":"mesh.box","id":"slab","size":[10,1,10]},
            {"op":"node.create","id":"floor","mesh":"slab","translation":[0,-0.5,0]},
            {"op":"node.create","id":"table","translation":[0,0,0]},
            {"op":"node.create","id":"chair","mesh":"m","translation":[3,5,0],"rotation_euler_deg":[10,0,0]},
            {"op":"constraint.rest","id":"on_floor","node":"chair","target":"floor","slide":true},
            {"op":"constraint.yaw","id":"face","node":"chair","target":"table"}
        ]),
    );
    let r = inspect(&rt, "s", None);
    let (f, u) = frame(&r, "chair");
    // Heading faces -X (toward the table); the 10 degree tilt is kept.
    let flat = (f[0] * f[0] + f[2] * f[2]).sqrt();
    close([f[0] / flat, f[2] / flat], [-1.0, 0.0]);
    assert!((u[1] - 10f64.to_radians().cos()).abs() < 1e-6, "{u:?}");
    all_satisfied(&r);
    // The turned box rests on the floor.
    let b = &node(&r, "chair")["world_bounds"];
    assert!(b["min"][1].as_f64().unwrap().abs() < 1e-6, "{b}");
}

#[test]
fn upright_with_yaw_builds_the_frame_from_both() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"wall"},
            {"op":"node.create","id":"mark","translation":[5,0,0]},
            {"op":"node.create","id":"sign"},
            {"op":"constraint.upright","id":"stand","node":"sign","target":"wall","normal":[0,0,1]},
            {"op":"constraint.yaw","id":"face","node":"sign","target":"mark"}
        ]),
    );
    let r = inspect(&rt, "s", None);
    let q = arr::<4>(&node(&r, "sign")["world_rotation"]);
    close(rot(q, [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
    close(rot(q, [0.0, 0.0, -1.0]), [1.0, 0.0, 0.0]);
    close(rot(q, [1.0, 0.0, 0.0]), [0.0, -1.0, 0.0]);
    all_satisfied(&r);
    // Both rotation parts are now driven, so a rotation edit is masked.
    let v = ok(
        &rt,
        "s",
        json!([{"op":"node.update","id":"sign","rotation_euler_deg":[0,30,0]}]),
    );
    assert!(v["warnings"][0]
        .as_str()
        .unwrap()
        .starts_with("CONSTRAINT_MASKED: sign.rotation"));
}

#[test]
fn orientation_errors_point_at_their_cause() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"mesh.box","id":"m"},
            {"op":"node.create","id":"head","mesh":"m"},
            {"op":"node.create","id":"nose","mesh":"m","parent":"head","translation":[0,0,-1]},
            {"op":"node.create","id":"t","mesh":"m","translation":[0,0,-5]},
            {"op":"node.create","id":"post"},
            {"op":"constraint.upright","id":"stand","node":"post","target":"t"}
        ]),
    );
    // Aiming at its own child is a loop.
    let e = err(
        &rt,
        "s",
        json!([{"op":"constraint.look_at","id":"aim","node":"head","target":"nose"}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CYCLE");
    assert_eq!(e["path"], "/ops/0/target");
    // Full aim on top of an upright drives the tilt twice.
    let e = err(
        &rt,
        "s",
        json!([{"op":"constraint.look_at","id":"aim","node":"post","target":"t"}]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CONFLICT");
    assert_eq!(e["path"], "/ops/0/node");
    assert_eq!(e["axes"], "tilt");
    // Aim plus a box rule on the same node is rejected as a loop, at the later op.
    let e = err(
        &rt,
        "s",
        json!([
            {"op":"constraint.look_at","id":"aim","node":"head","target":"t"},
            {"op":"constraint.rest","id":"on","node":"head","target":"t"}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CYCLE");
    assert_eq!(e["path"], "/ops/1/node");
    assert_eq!(e["cycle"], json!(["head", "head"]));
    // So is yaw with a rule that moves the node across the floor.
    let e = err(
        &rt,
        "s",
        json!([
            {"op":"constraint.yaw","id":"face","node":"head","target":"t"},
            {"op":"constraint.align","id":"line","node":"head","target":"t","axis":"x"}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CYCLE");
    // Aiming along the up direction has no roll.
    let e = err(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"sky","translation":[0,9,0]},
            {"op":"constraint.look_at","id":"aim","node":"head","target":"sky"}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_UNREACHABLE");
    assert_eq!(e["path"], "/ops/1/up");
    // Zero vectors are invalid values.
    let e = err(
        &rt,
        "s",
        json!([{"op":"constraint.upright","id":"u2","node":"head","target":"t","normal":[0,0,0]}]),
    );
    assert_eq!(e["code"], "INVALID_VALUE");
    assert_eq!(e["path"], "/ops/0/normal");
}

#[test]
fn an_aim_that_passes_through_the_node_fails_only_that_frame() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"eye"},
            {"op":"node.create","id":"ball","translation":[-1,0,0]},
            {"op":"track.set","node":"ball","path":"translation","keys":[[0,[-1,0,0]],[30,[1,0,0]]]},
            {"op":"constraint.look_at","id":"aim","node":"eye","target":"ball"}
        ]),
        json!([{"kind":"inspect","frame":15},{"kind":"inspect","frame":10}]),
    );
    assert_eq!(v["ok"], true, "{v:#}");
    let bad = &v["outputs"][0];
    assert_eq!(bad["error"]["code"], "CONSTRAINT_UNREACHABLE", "{bad:#}");
    assert_eq!(bad["error"]["path"], "/outputs/0/frame");
    assert_eq!(v["outputs"][1]["ok"], true);
}

/// Decode a float accessor from a GLB.
fn accessor(gltf: &Value, bin: &[u8], i: usize) -> Vec<f32> {
    let a = &gltf["accessors"][i];
    let view = &gltf["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    let width = match a["type"].as_str().unwrap() {
        "SCALAR" => 1,
        "VEC3" => 3,
        "VEC4" => 4,
        t => panic!("{t}"),
    };
    let n = a["count"].as_u64().unwrap() as usize * width;
    (0..n)
        .map(|k| {
            let o = start + 4 * k;
            f32::from_le_bytes(bin[o..o + 4].try_into().unwrap())
        })
        .collect()
}

#[test]
fn turning_motion_is_baked_into_glb_rotation_channels() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "s",
        json!([
            {"op":"node.create","id":"eye"},
            {"op":"node.create","id":"ball","translation":[0,0,-2]},
            {"op":"track.set","node":"ball","path":"translation","keys":[[0,[0,0,-2]],[30,[2,0,0]]]},
            {"op":"constraint.look_at","id":"aim","node":"eye","target":"ball"}
        ]),
    );
    let r = inspect(&rt, "s", Some(15));
    let (f, _) = frame(&r, "eye");
    close(f, [FRAC_1_SQRT_2, 0.0, -FRAC_1_SQRT_2]);

    let v = run(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    let out = &v["outputs"][0];
    let sampled = out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w.as_str().unwrap().starts_with("CONSTRAINT_SAMPLED"))
        .unwrap();
    assert!(
        sampled.as_str().unwrap().contains("'eye' (rotation)"),
        "{sampled}"
    );
    let glb = base64::engine::general_purpose::STANDARD
        .decode(out["artifacts"][0]["data_base64"].as_str().unwrap())
        .unwrap();
    let jlen = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let gltf: Value = serde_json::from_slice(&glb[20..20 + jlen]).unwrap();
    let bin = &glb[20 + jlen + 8..];
    let eye = gltf["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["name"] == "eye")
        .unwrap();
    let anim = &gltf["animations"][0];
    let ch: Vec<&Value> = anim["channels"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["target"]["node"] == eye)
        .collect();
    assert_eq!(ch.len(), 1, "only a rotation channel: eye is not moved");
    assert_eq!(ch[0]["target"]["path"], "rotation");
    let s = &anim["samplers"][ch[0]["sampler"].as_u64().unwrap() as usize];
    let times = accessor(&gltf, bin, s["input"].as_u64().unwrap() as usize);
    let q = accessor(&gltf, bin, s["output"].as_u64().unwrap() as usize);
    assert_eq!(times.len(), 31);
    for k in 1..31 {
        let dot: f32 = (0..4).map(|i| q[4 * k + i] * q[4 * (k - 1) + i]).sum();
        assert!(dot >= 0.0, "keys {} and {k} flip sign", k - 1);
    }
    let mid = [15 * 4, 15 * 4 + 1, 15 * 4 + 2, 15 * 4 + 3].map(|i| q[i] as f64);
    let f = rot(mid, [0.0, 0.0, -1.0]);
    assert!((f[0] - FRAC_1_SQRT_2).abs() < 1e-5 && (f[2] + FRAC_1_SQRT_2).abs() < 1e-5);
}
