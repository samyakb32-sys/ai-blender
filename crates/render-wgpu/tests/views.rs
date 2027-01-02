//! Constrained cameras and spot lights in renders: each frame is drawn with the camera
//! and lights its constraints give at that frame, images stay in camera x frame x pass
//! order, and a render narrower than a frame constraint's aspect warns.
//!
//! GPU handling as in stage2.rs: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::sync::Arc;

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn runtime() -> Option<Runtime> {
    let r = Arc::new(GpuRenderer::with_slots(2));
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(Runtime::new(Config::default()).with_renderer(r))
}

fn apply(rt: &Runtime, req: Value) -> Value {
    let resp = serde_json::to_value(rt.apply_value(req)).unwrap();
    assert_eq!(resp["ok"], true, "request failed: {resp:#}");
    resp
}

fn scene(rt: &Runtime) {
    apply(
        rt,
        json!({"version":1,"scene":"s","ops":[
            {"op":"mesh.box","id":"m","size":[2,2,2]},
            {"op":"node.create","id":"cube","mesh":"m"},
            {"op":"track.set","node":"cube","path":"translation","keys":[[0,[-20,0,0]],[30,[20,0,0]]]},
            {"op":"camera.look_at","id":"fixed","eye":[0,0,10],"target":[0,0,0],"vertical_fov_deg":40},
            {"op":"camera.look_at","id":"rig","eye":[0,0,50],"target":[0,0,0],"vertical_fov_deg":40},
            {"op":"constraint.frame","id":"fit","camera":"rig","target":"cube","direction":[0,0,1],"aspect":2},
            {"op":"light.spot","id":"spot","position":[0,6,0],"direction":[0,-1,0]},
            {"op":"constraint.look_at","id":"aim","light":"spot","target":"cube"}
        ],"outputs":[]}),
    );
}

fn cube_in(art: &Value) -> Option<[f64; 4]> {
    art["objects"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["node"] == "cube" && o["visible_pixels"].as_u64().unwrap() > 0)
        .map(|o| std::array::from_fn(|i| o["projected_bounds"][i].as_f64().unwrap()))
}

#[test]
fn framed_camera_keeps_a_moving_subject_centred_each_frame() {
    let Some(rt) = runtime() else { return };
    scene(&rt);
    let resp = apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[],"outputs":[{
            "kind":"render","cameras":["rig","fixed"],"frames":[0,30],"size":[128,64],
            "passes":["color","object_id"]}]}),
    );
    let out = &resp["outputs"][0];
    assert_eq!(out["ok"], true, "{out:#}");
    let arts = out["artifacts"].as_array().unwrap();
    let order: Vec<(String, i64, String)> = arts
        .iter()
        .map(|a| {
            (
                a["camera"].as_str().unwrap().to_owned(),
                a["frame"].as_i64().unwrap(),
                a["pass"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let want: Vec<(String, i64, String)> = [("rig", 0), ("rig", 30), ("fixed", 0), ("fixed", 30)]
        .iter()
        .flat_map(|(c, f)| ["color", "object_id"].map(|p| ((*c).to_owned(), *f, p.to_owned())))
        .collect();
    assert_eq!(order, want);
    let stats = &out["render"];
    assert_eq!(stats["images"], 8, "{stats:#}");
    assert_eq!(stats["views"], 4, "{stats:#}");
    // The framed camera sees the cube centred, fully inside, at both ends of its path.
    for a in arts[..4].iter().filter(|a| a["pass"] == "color") {
        let b = cube_in(a).unwrap_or_else(|| panic!("cube not seen: {a:#}"));
        let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        assert!((cx - 64.0).abs() < 2.0 && (cy - 32.0).abs() < 2.0, "{b:?}");
        assert!(
            b[0] >= 0.0 && b[2] <= 128.0 && b[1] >= 0.0 && b[3] <= 64.0,
            "{b:?}"
        );
    }
    // The fixed camera loses it at x = ±20.
    for a in arts[4..].iter().filter(|a| a["pass"] == "color") {
        assert!(
            cube_in(a).is_none(),
            "fixed camera should not see the cube: {a:#}"
        );
    }
    assert!(
        !out["warnings"].to_string().contains("CONSTRAINT_ASPECT"),
        "{out:#}"
    );
}

#[test]
fn narrower_render_than_the_frame_aspect_warns() {
    let Some(rt) = runtime() else { return };
    scene(&rt);
    let resp = apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[],"outputs":[{
            "kind":"render","camera":"rig","size":[64,64]}]}),
    );
    let out = &resp["outputs"][0];
    assert_eq!(out["ok"], true, "{out:#}");
    let w = out["warnings"].to_string();
    assert!(
        w.contains("CONSTRAINT_ASPECT") && w.contains("'rig'"),
        "{out:#}"
    );
}

/// SPEC §6 case 10, render half: a 256 x 512 render of follow.json warns
/// CONSTRAINT_ASPECT and leaves the solved pose as it was.
#[test]
fn follow_json_tall_render_warns_and_keeps_the_pose() {
    let Some(rt) = runtime() else { return };
    let path = format!(
        "{}/../../docs/design/constraints/follow.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut req: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    req["outputs"] = json!([
        {"kind":"inspect","frame":30},
        {"kind":"render","camera":"cam","frames":[30],"size":[256,512]},
        {"kind":"inspect","frame":30}
    ]);
    let resp = apply(&rt, req);
    let out = &resp["outputs"][1];
    assert_eq!(out["ok"], true, "{out:#}");
    assert!(
        out["warnings"].to_string().contains("CONSTRAINT_ASPECT"),
        "{out:#}"
    );
    assert_eq!(
        resp["outputs"][0]["inspect"]["cameras"],
        resp["outputs"][2]["inspect"]["cameras"]
    );
}

/// A repeated frame keeps its place in camera x frame x pass order when per-frame
/// renders are merged (it used to be grouped with the first copy of that frame).
#[test]
fn repeated_frames_keep_their_order() {
    let Some(rt) = runtime() else { return };
    scene(&rt);
    let resp = apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[],"outputs":[{
            "kind":"render","cameras":["rig","fixed"],"frames":[0,5,0],"passes":["color","depth"],"size":[32,32]}]}),
    );
    let out = &resp["outputs"][0];
    assert_eq!(out["ok"], true, "{out:#}");
    let got: Vec<(String, i64, String)> = out["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["camera"].as_str().unwrap().to_owned(),
                a["frame"].as_i64().unwrap(),
                a["pass"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let mut want = Vec::new();
    for c in ["rig", "fixed"] {
        for f in [0, 5, 0] {
            for p in ["color", "depth"] {
                want.push((c.to_owned(), f, p.to_owned()));
            }
        }
    }
    assert_eq!(got, want);
}

/// Without a camera there is one for the picture alone. The only one of a scene needs no name;
/// of two, one has to be named.
#[test]
fn a_lone_camera_is_taken_without_its_name() {
    let Some(rt) = runtime() else { return };
    let eye = |id: &str| json!({"op":"camera.look_at","id":id,"eye":[0,0,10],"target":[0,0,0]});
    let picture = json!({"kind":"render","size":[64,64]});
    let ask = |ops: Value| {
        let all = json!({"version":1,"scene":"lone","ops":ops,"outputs":[picture]});
        serde_json::to_value(rt.apply_value(all)).unwrap()["outputs"][0].clone()
    };
    let none = ask(json!([{"op":"mesh.box","id":"m","size":[1,1,1]},
        {"op":"node.create","id":"cube","mesh":"m"}]));
    assert_eq!(none["artifacts"][0]["camera"], "view", "{none:#}");
    assert!(cube_in(&none["artifacts"][0]).is_some(), "{none:#}");
    let one = ask(json!([eye("only")]));
    assert_eq!(one["ok"], true, "{one:#}");
    assert!(cube_in(&one["artifacts"][0]).is_some(), "{one:#}");
    let two = ask(json!([eye("other")]));
    assert_eq!(two["error"]["path"], "/outputs/0/camera", "{two:#}");
}
