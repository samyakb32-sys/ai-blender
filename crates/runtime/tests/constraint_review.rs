//! Regressions found by the review of the whole constraint diff (see
//! `docs/design/constraints/GAPS.md`, "Review fixes"). Each test reproduces one finding.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn apply(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn fresh(ops: Value) -> Value {
    apply(
        &Runtime::new(Config::default()),
        ops,
        json!([{"kind":"inspect"}]),
    )
}

fn x_of(r: &Value, id: &str) -> f64 {
    let n = r["outputs"][0]["inspect"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap();
    n["world_translation"][0].as_f64().unwrap()
}

fn all_satisfied(r: &Value) {
    for c in r["outputs"][0]["inspect"]["constraints"]
        .as_array()
        .unwrap()
    {
        assert_eq!(c["satisfied"], true, "{c:#}");
    }
}

/// A sliding rest checks "centre over the target" where the ring and the row put the
/// node, not at its base translation.
#[test]
fn sliding_rest_sees_where_other_rules_moved_the_node() {
    let floor = json!([
        {"op":"mesh.box","id":"floorm","size":[4,0.1,4]},
        {"op":"mesh.box","id":"cm","size":[0.4,0.8,0.4]},
        {"op":"node.create","id":"floor","mesh":"floorm"},
        {"op":"node.create","id":"table"},
        {"op":"node.create","id":"a","mesh":"cm","translation":[10,5,0]},
        {"op":"node.create","id":"b","mesh":"cm","translation":[10,5,0]},
        {"op":"constraint.rest","id":"ra","node":"a","target":"floor","slide":true}
    ]);
    let with = |extra: Value| {
        let mut ops = floor.as_array().unwrap().clone();
        ops.push(extra);
        fresh(json!(ops))
    };
    // Ring of radius 1: base x = 10 is off the floor, the ring puts it at x = 1.
    let r = with(
        json!({"op":"constraint.circle","id":"ring","nodes":["a","b"],"target":"table","radius":1}),
    );
    assert_eq!(r["ok"], true, "{r:#}");
    assert!((x_of(&r, "a") - 1.0).abs() < 1e-9);
    all_satisfied(&r);
    // Ring of radius 3 puts it beside the floor: refused, not left floating.
    let r = with(
        json!({"op":"constraint.circle","id":"ring","nodes":["a","b"],"target":"table","radius":3}),
    );
    assert_eq!(r["ok"], false, "{r:#}");
    assert_eq!(r["error"]["code"], "CONSTRAINT_UNREACHABLE");
    // Box rules whose IDs sort after the rest place it too (`line`, `align`).
    let r = with(
        json!({"op":"constraint.align","id":"zz","node":"a","target":"table","axis":"x",
                        "bounds":"subtree"}),
    );
    assert_eq!(r["error"]["code"], "CONSTRAINT_BOUNDS", "{r:#}"); // the table has no mesh
    let r = with(json!({"op":"constraint.align","id":"zz","node":"a","target":"floor","axis":"x"}));
    assert_eq!(r["ok"], true, "{r:#}");
    assert!(x_of(&r, "a").abs() < 1e-9);
    all_satisfied(&r);
    let r = with(json!({"op":"constraint.line","id":"zz","nodes":["a","b"],"target":"table"}));
    assert_eq!(r["ok"], true, "{r:#}");
    assert!((x_of(&r, "a") + 0.2).abs() < 1e-9);
    all_satisfied(&r);
    // A box rule on x (align) that moves it off the floor is refused too.
    let r = with(
        json!({"op":"constraint.align","id":"ax","node":"a","target":"b","axis":"x","offset":5}),
    );
    assert_eq!(r["ok"], false, "{r:#}");
    assert_eq!(r["error"]["code"], "CONSTRAINT_UNREACHABLE");
}

/// A height set by a constraint is on purpose: reported, but not as something to fix.
#[test]
fn a_hovering_node_is_not_a_warning() {
    let severity = |hover: bool| {
        let mut ops = json!([
            {"op":"mesh.box","id":"m"},
            {"op":"node.create","id":"car","mesh":"m","translation":[0,0.5,0]},
            {"op":"node.create","id":"drone","translation":[0,3,0]},
            {"op":"node.create","id":"hull","mesh":"m","parent":"drone"}
        ]);
        if hover {
            ops.as_array_mut().unwrap().push(json!(
                {"op":"constraint.offset","id":"h","node":"drone","target":"car","offset":[0,3,0]}));
        }
        let r = apply(
            &Runtime::new(Config::default()),
            ops,
            json!([{"kind":"check"}]),
        );
        let issues = r["outputs"][0]["check"]["issues"].as_array().unwrap();
        let i = issues.iter().find(|i| i["code"] == "FLOATING").unwrap();
        i["severity"].clone()
    };
    assert_eq!(severity(false), "warning");
    assert_eq!(severity(true), "info");
}

#[test]
fn upright_accepts_a_tiny_even_scale() {
    let r = fresh(json!([
        {"op":"mesh.box","id":"m","size":[1,1,1]},
        {"op":"node.create","id":"t","mesh":"m","scale":[0.00005,0.00005,0.00005],"rotation_euler_deg":[30,0,0]},
        {"op":"node.create","id":"a","mesh":"m","translation":[3,0,0]},
        {"op":"constraint.upright","id":"u","node":"a","target":"t"}
    ]));
    assert_eq!(r["ok"], true, "{r:#}");
    all_satisfied(&r);
}

#[test]
fn start_deg_just_below_zero_is_stored_as_zero() {
    let ring = |start: f64| {
        let r = fresh(json!([
            {"op":"mesh.box","id":"m","size":[1,1,1]},
            {"op":"node.create","id":"t","mesh":"m"},
            {"op":"node.create","id":"a","mesh":"m"},
            {"op":"node.create","id":"b","mesh":"m"},
            {"op":"constraint.circle","id":"c","nodes":["a","b"],"target":"t","radius":2,"start_deg":start}
        ]));
        assert_eq!(r["ok"], true, "{r:#}");
        r["scene_hash"].clone()
    };
    assert_eq!(ring(-1e-14), ring(0.0));
}

/// An edit that breaks an existing constraint is blamed on that edit's field.
#[test]
fn breaking_edits_are_blamed_on_their_field() {
    let rt = Runtime::new(Config::default());
    let setup = apply(
        &rt,
        json!([
            {"op":"mesh.box","id":"big","size":[1.2,1.2,1.2]},
            {"op":"mesh.box","id":"b","size":[1,1,1]},
            {"op":"mesh.box","id":"tiny","size":[0.2,0.2,0.2]},
            {"op":"node.create","id":"t","mesh":"big"},
            {"op":"node.create","id":"n","mesh":"b"},
            {"op":"node.create","id":"s","mesh":"b","translation":[0,2,0]},
            {"op":"constraint.inside","id":"c","node":"n","target":"t"},
            {"op":"constraint.rest","id":"r","node":"s","target":"t","offset":[0.4,0]}
        ]),
        json!([]),
    );
    assert_eq!(setup["ok"], true, "{setup:#}");
    for (op, path) in [
        (
            json!({"op":"node.update","id":"t","scale":[0.5,0.5,0.5]}),
            "/ops/0/scale",
        ),
        (
            json!({"op":"node.update","id":"t","mesh":"tiny"}),
            "/ops/0/mesh",
        ),
    ] {
        let r = apply(&rt, json!([op]), json!([]));
        assert_eq!(r["ok"], false, "{op}: {r:#}");
        assert_eq!(r["error"]["path"], path, "{op}: {r:#}");
    }
}

#[test]
fn overflowing_positions_are_not_called_singular() {
    let r = fresh(json!([
        {"op":"mesh.box","id":"m","size":[1,1,1]},
        {"op":"node.create","id":"t","mesh":"m","translation":[1e308,0,0]},
        {"op":"node.create","id":"n","mesh":"m"},
        {"op":"constraint.offset","id":"o","node":"n","target":"t","offset":[1e308,0,0]}
    ]));
    assert_eq!(r["ok"], false);
    // Refused where it is given, before any solve.
    assert_eq!(r["error"]["code"], "INVALID_VALUE", "{r:#}");
    assert_eq!(r["error"]["path"], "/ops/1/translation");
}

#[test]
fn huge_key_ranges_report_the_frame_limit() {
    let r = apply(
        &Runtime::new(Config::default()),
        json!([
            {"op":"mesh.box","id":"m","size":[1,1,1]},
            {"op":"node.create","id":"t","mesh":"m"},
            {"op":"node.create","id":"f","mesh":"m"},
            {"op":"track.set","node":"t","path":"translation","keys":[[0,[0,0,0]],[10_000_000_000i64,[1,0,0]]]},
            {"op":"constraint.offset","id":"k","node":"f","target":"t","offset":[0,2,0]}
        ]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    let e = &r["outputs"][0]["error"];
    assert_eq!(e["code"], "CONSTRAINT_BAKE_LIMIT", "{r:#}");
    let msg = e["message"].as_str().unwrap();
    assert!(msg.contains("frames") && msg.contains("10000"), "{msg}");
    assert!(!msg.contains("channel samples"), "{msg}");
}
