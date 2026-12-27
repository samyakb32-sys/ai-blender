//! `constraint.reach` from the outside: limbs land on their marks at every frame, reports and
//! warnings say when they cannot, and a GLB holds the poses.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn ok(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let v = run(rt, scene, ops, outputs);
    assert_eq!(v["ok"], true, "{v:#}");
    v
}

fn at(rt: &Runtime, scene: &str, frame: i64) -> Value {
    let v = ok(
        rt,
        scene,
        json!([]),
        json!([{"kind":"inspect","frame":frame}]),
    );
    assert_eq!(v["outputs"][0]["ok"], true, "{v:#}");
    v["outputs"][0]["inspect"].clone()
}

fn place(report: &Value, id: &str) -> [f64; 3] {
    let n = report["nodes"].as_array().unwrap().iter();
    let n = n.filter(|n| n["id"] == id).collect::<Vec<_>>();
    let p = &n[0]["world_translation"];
    [0, 1, 2].map(|k| p[k].as_f64().unwrap())
}

fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = [0, 1, 2].map(|k| (a[k] - b[k]).powi(2));
    d.iter().sum::<f64>().sqrt()
}

/// Hips that sway over a mark on the floor, and a leg of 0.5 + 0.5 m that hangs from them.
fn leg() -> Value {
    json!([
        {"op":"node.create","id":"hips","translation":[0,0.9,0]},
        {"op":"node.create","id":"hip","parent":"hips","translation":[0.1,0,0]},
        {"op":"node.create","id":"knee","parent":"hip","translation":[0,-0.5,0]},
        {"op":"node.create","id":"foot","parent":"knee","translation":[0,-0.5,0]},
        {"op":"node.create","id":"mark","translation":[0.1,0,0]},
        {"op":"constraint.reach","id":"stand","node":"foot","target":"mark","bend":[0,0,1]},
        {"op":"track.set","node":"hips","path":"translation","keys":[[0,[0,0.9,0]],[10,[0.2,0.6,0.1]],[20,[0,0.9,0]]]}
    ])
}

#[test]
fn a_planted_foot_stays_while_the_hips_move() {
    let rt = Runtime::new(Config::default());
    let v = ok(&rt, "s", leg(), json!([]));
    assert!(v["warnings"].as_array().is_none_or(|w| w.is_empty()));
    for f in [0, 3, 10, 17] {
        let r = at(&rt, "s", f);
        assert!(apart(place(&r, "foot"), place(&r, "mark")) < 1e-6, "{r:#}");
        assert_eq!(r["constraints"][0]["satisfied"], true, "{r:#}");
        // The knee points forward, and the bones keep their length.
        assert!(place(&r, "knee")[2] > 0.1, "{r:#}");
        assert!((apart(place(&r, "knee"), place(&r, "hip")) - 0.5).abs() < 1e-9);
    }
}

#[test]
fn what_is_too_far_is_said() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "s", leg(), json!([]));
    let v = ok(
        &rt,
        "s",
        json!([{"op":"node.update","id":"mark","translation":[1.5,0.9,0]}]),
        json!([{"kind":"inspect"}]),
    );
    let said = v["warnings"].to_string();
    assert!(said.contains("CONSTRAINT_OUT_OF_REACH"), "{v:#}");
    assert!(said.contains("stand") && said.contains("0.4"), "{v:#}");
    let r = &v["outputs"][0]["inspect"];
    let c = &r["constraints"][0];
    assert_eq!(c["satisfied"], false, "{r:#}");
    assert!((c["error_m"].as_f64().unwrap() - 0.4).abs() < 1e-6, "{r:#}");
    // It stretches out towards the mark all the same.
    assert!(
        apart(place(r, "foot"), [1.1, 0.9, 0.0]) < 1e-6,
        "{:?}",
        place(r, "foot")
    );
}

#[test]
fn mistakes_are_explained() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "s", leg(), json!([]));
    for (op, code, path) in [
        (
            json!({"op":"constraint.reach","id":"stand","node":"foot","target":"mark"}),
            "CONSTRAINT_UNSUPPORTED",
            "/ops/0/bend",
        ),
        (
            json!({"op":"constraint.reach","id":"stand","node":"foot","target":"mark","bones":7,"bend":[0,0,1]}),
            "INVALID_VALUE",
            "/ops/0/bones",
        ),
        (
            json!({"op":"constraint.reach","id":"stand","node":"foot","target":"knee","bend":[0,0,1]}),
            "CONSTRAINT_CYCLE",
            "/ops/0/target",
        ),
        (
            json!({"op":"constraint.reach","id":"two","node":"foot","target":"hips","bend":[0,0,1]}),
            "CONSTRAINT_CONFLICT",
            "/ops/0/node",
        ),
        (
            json!({"op":"node.delete","id":"knee","recursive":true}),
            "IN_USE",
            "/ops/0/id",
        ),
        (
            json!({"op":"node.delete","id":"mark"}),
            "IN_USE",
            "/ops/0/id",
        ),
    ] {
        let v = run(&rt, "s", json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{op}\n{v:#}");
        assert_eq!(v["error"]["code"], code, "{op}\n{v:#}");
        assert_eq!(v["error"]["path"], path, "{op}\n{v:#}");
        assert!(v["error"]["hint"].is_string(), "{op}\n{v:#}");
    }
}

#[test]
fn undo_and_redo_hold_the_chain() {
    let rt = Runtime::new(Config::default());
    let before = ok(&rt, "s", leg(), json!([]))["scene_hash"].clone();
    let after = ok(
        &rt,
        "s",
        json!([{"op":"constraint.delete","id":"stand"}]),
        json!([]),
    )["scene_hash"]
        .clone();
    assert_ne!(before, after);
    // Without the rule the leg hangs as it was built.
    assert!(apart(place(&at(&rt, "s", 10), "foot"), [0.3, -0.4, 0.1]) < 1e-9);
    let v = ok(&rt, "s", json!([{"op":"history.undo"}]), json!([]));
    assert_eq!(v["scene_hash"], before);
    let v = ok(&rt, "s", json!([{"op":"history.redo"}]), json!([]));
    assert_eq!(v["scene_hash"], after);
}

#[test]
fn a_glb_holds_the_poses() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "s", leg(), json!([]));
    let v = ok(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"export","format":"glb","animation":true}]),
    );
    let id = v["outputs"][0]["artifacts"][0]["id"].as_str().unwrap();
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(&*rt.artifact(id).unwrap().bytes);
    let v = ok(
        &rt,
        "t",
        json!([{"op":"scene.import","format":"glb","data_base64":data}]),
        json!([{"kind":"inspect"}]),
    );
    let names = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let name = |end: &str| {
        let mut ids = names.iter().map(|n| n["id"].as_str().unwrap());
        ids.find(|n| n.ends_with(end)).unwrap().to_owned()
    };
    let (foot, knee) = (name("foot"), name("knee"));
    for f in [0, 5, 10, 13] {
        let (a, b) = (at(&rt, "s", f), at(&rt, "t", f));
        assert!(apart(place(&a, "foot"), place(&b, &foot)) < 1e-5);
        assert!(apart(place(&a, "knee"), place(&b, &knee)) < 1e-5);
    }
}

#[test]
fn a_part_that_hangs_on_a_leg_is_written_alone() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "s", leg(), json!([]));
    ok(
        &rt,
        "s",
        json!([
            {"op":"mesh.box","id":"pad","size":[0.1,0.1,0.1]},
            {"op":"node.create","id":"kneepad","mesh":"pad"},
            {"op":"constraint.attach","id":"strap","node":"kneepad","target":"knee"}
        ]),
        json!([]),
    );
    // The rule of the leg needs the foot too, though nobody asked for it.
    let v = ok(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true,"nodes":["kneepad"]}]),
    );
    assert!(v["outputs"][0]["error"].is_null(), "{v:#}");
}
