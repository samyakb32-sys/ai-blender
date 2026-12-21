//! Stage 1 acceptance: create two instances, move one, reject a parent cycle, undo,
//! redo and replay with identical state hashes. Plus transaction semantics.

use engine3d_protocol::ErrorCode;
use engine3d_runtime::{Config, Runtime};
use serde_json::json;

fn rt() -> Runtime {
    Runtime::new(Config::default())
}

fn apply(rt: &Runtime, v: serde_json::Value) -> engine3d_protocol::Response {
    rt.apply_value(v)
}

#[test]
fn stage1_exit_test() {
    let rt = rt();
    let r1 = apply(
        &rt,
        json!({"version":1,"scene":"s","base_revision":0,"ops":[
            {"op":"mesh.box","id":"bolt_mesh","size":[0.1,0.1,0.3]},
            {"op":"node.create","id":"bolt_a","mesh":"bolt_mesh"},
            {"op":"node.create","id":"bolt_b","mesh":"bolt_mesh","translation":[1,0,0]}
        ]}),
    );
    assert!(r1.ok, "{:?}", r1.error);
    assert_eq!(r1.revision, 1);
    assert_eq!(r1.created, ["bolt_mesh", "bolt_a", "bolt_b"]);
    let h1 = r1.scene_hash.clone();

    // Move one instance and read its bounds back.
    let r2 = apply(
        &rt,
        json!({"version":1,"scene":"s","base_revision":1,"ops":[
        {"op":"node.update","id":"bolt_b","translation":[2,0,0]}
    ],"outputs":[{"kind":"inspect","nodes":["bolt_a","bolt_b"]}]}),
    );
    assert!(r2.ok);
    assert_eq!(r2.updated, ["bolt_b"]);
    let rep = r2.outputs[0].inspect.as_ref().unwrap();
    let bb = rep.nodes[1].world_bounds.as_ref().unwrap();
    assert!((bb.min[0] - 1.95).abs() < 1e-12 && (bb.max[0] - 2.05).abs() < 1e-12);
    let ba = rep.nodes[0].world_bounds.as_ref().unwrap();
    assert!((ba.max[0] - 0.05).abs() < 1e-12, "other instance unchanged");
    let h2 = r2.scene_hash.clone();

    // Parent cycle: rejected, nothing committed.
    let r3 = apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[
            {"op":"node.update","id":"bolt_b","parent":"bolt_a"},
            {"op":"node.update","id":"bolt_a","parent":"bolt_b"}
        ]}),
    );
    assert!(!r3.ok);
    let e = r3.error.unwrap();
    assert_eq!(e.code, ErrorCode::ParentCycle);
    assert_eq!(e.op_index, Some(1));
    assert_eq!(r3.revision, 2, "failed batch is discarded as a whole");
    assert_eq!(r3.scene_hash, h2);

    // Undo returns to the earlier state under a new revision; redo returns forward.
    let u = apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[{"op":"history.undo"}]}),
    );
    assert!(u.ok);
    assert_eq!(u.revision, 3);
    assert_eq!(u.scene_hash, h1);
    assert_eq!(u.updated, ["bolt_b"]);
    let r = apply(
        &rt,
        json!({"version":1,"scene":"s","ops":[{"op":"history.redo"}]}),
    );
    assert!(r.ok);
    assert_eq!(r.revision, 4);
    assert_eq!(r.scene_hash, h2);

    // Replay the log into a fresh runtime: identical hash.
    let log = rt.session("s").lock().unwrap().log_jsonl();
    let fresh = Runtime::new(Config::default());
    let (replayed, recorded) = fresh.replay(&log).unwrap();
    assert_eq!(replayed, recorded);
    assert_eq!(replayed, h2);
}

#[test]
fn new_edit_clears_redo_and_undo_limits() {
    let rt = rt();
    apply(
        &rt,
        json!({"version":1,"ops":[{"op":"node.create","id":"a"}]}),
    );
    apply(&rt, json!({"version":1,"ops":[{"op":"history.undo"}]}));
    apply(
        &rt,
        json!({"version":1,"ops":[{"op":"node.create","id":"b"}]}),
    );
    let r = apply(&rt, json!({"version":1,"ops":[{"op":"history.redo"}]}));
    assert_eq!(r.error.unwrap().code, ErrorCode::NothingToRedo);
    apply(&rt, json!({"version":1,"ops":[{"op":"history.undo"}]}));
    let r = apply(&rt, json!({"version":1,"ops":[{"op":"history.undo"}]}));
    assert_eq!(r.error.unwrap().code, ErrorCode::NothingToUndo);
    let r = apply(
        &rt,
        json!({"version":1,"ops":[{"op":"history.undo"},{"op":"node.create","id":"c"}]}),
    );
    assert_eq!(r.error.unwrap().code, ErrorCode::HistoryNotAlone);
}

#[test]
fn idempotent_request_ids() {
    let rt = rt();
    let req = json!({"version":1,"request_id":"r1","base_revision":0,"ops":[{"op":"node.create","id":"a"}]});
    let a = apply(&rt, req.clone());
    // Retry is answered from the record, even though base_revision is now stale.
    let b = apply(&rt, req);
    assert_eq!(a, b);
    assert_eq!(b.revision, 1);
    let c = apply(
        &rt,
        json!({"version":1,"request_id":"r1","ops":[{"op":"node.create","id":"z"}]}),
    );
    assert_eq!(c.error.unwrap().code, ErrorCode::RequestIdReused);
}

#[test]
fn stale_base_revision_conflicts() {
    let rt = rt();
    apply(
        &rt,
        json!({"version":1,"ops":[{"op":"node.create","id":"a"}]}),
    );
    let r = apply(
        &rt,
        json!({"version":1,"base_revision":0,"ops":[{"op":"node.create","id":"b"}]}),
    );
    let e = r.error.unwrap();
    assert_eq!(e.code, ErrorCode::RevisionConflict);
    assert_eq!(e.current_revision, Some(1));
}

#[test]
fn malformed_input_gets_structured_errors() {
    let rt = rt();
    let r = rt.apply_json("{not json");
    assert_eq!(r.error.unwrap().code, ErrorCode::InvalidJson);
    let r = apply(&rt, json!({"version":2,"ops":[]}));
    assert_eq!(r.error.unwrap().code, ErrorCode::UnsupportedVersion);
    let r = apply(
        &rt,
        json!({"version":1,"ops":[{"op":"node.create","id":"a"},{"op":"mesh.teapot","id":"s"}]}),
    );
    let e = r.error.unwrap();
    assert_eq!(e.code, ErrorCode::InvalidOp);
    assert_eq!(e.path.as_deref(), Some("/ops/1"));
    let r = apply(
        &rt,
        json!({"version":1,"ops":[{"op":"node.create","id":"n","mesh":"body"}]}),
    );
    let e = r.error.unwrap();
    assert_eq!(
        (e.code, e.path.as_deref()),
        (ErrorCode::UnknownMesh, Some("/ops/0/mesh"))
    );
    assert_eq!(r.revision, 0);
}

#[test]
fn outputs_fail_independently_and_export_paths_are_confined() {
    let dir = std::env::temp_dir().join(format!("engine3d-test-{}", std::process::id()));
    let rt = Runtime::new(Config {
        output_root: Some(dir.clone()),
        ..Config::default()
    });
    let r = apply(
        &rt,
        json!({"version":1,"ops":[{"op":"mesh.box","id":"m"},{"op":"node.create","id":"n","mesh":"m"}],
        "outputs":[
            {"kind":"export","format":"glb","path":"../escape.glb"},
            {"kind":"render","camera":"nope"},
            {"kind":"export","format":"glb","path":"ok/box.glb"}
        ]}),
    );
    assert!(r.ok, "edit committed even though some outputs failed");
    assert_eq!(r.revision, 1);
    assert_eq!(
        r.outputs[0].error.as_ref().unwrap().code,
        ErrorCode::PathNotAllowed
    );
    assert_eq!(
        r.outputs[1].error.as_ref().unwrap().code,
        ErrorCode::UnknownCamera
    );
    assert!(r.outputs[2].ok);
    let art = &r.outputs[2].artifacts[0];
    assert!(dir.join("ok/box.glb").exists());
    assert_eq!(rt.artifact(&art.id).unwrap().bytes.len(), art.bytes);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn turntable_fixture_commits_without_renderer() {
    let rt = rt();
    let text = include_str!("../../../docs/design/turntable.json");
    let r = rt.apply_json(text);
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(
        r.created,
        ["copper", "body", "case", "slab", "floor", "key", "hero"]
    );
    assert!(r.outputs[0].ok, "inspect");
    assert_eq!(
        r.outputs[1].error.as_ref().unwrap().code,
        ErrorCode::GpuUnavailable
    );
    assert!(r.outputs[2].ok, "export");
}

#[test]
fn closing_a_session_frees_it() {
    let rt = rt();
    apply(
        &rt,
        json!({"version":1,"scene":"tmp","ops":[{"op":"node.create","id":"a"}]}),
    );
    assert!(rt.close_session("tmp"));
    assert!(!rt.close_session("tmp"));
    let r = apply(
        &rt,
        json!({"version":1,"scene":"tmp","outputs":[{"kind":"inspect"}]}),
    );
    assert_eq!(r.revision, 0, "a closed scene starts again from revision 0");
}
