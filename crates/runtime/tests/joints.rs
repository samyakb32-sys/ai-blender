//! Joints with springs, motors, limits and a breaking pull, through whole requests.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn simulate(joint: Value, to: i64) -> (Response, Value) {
    let rt = Runtime::new(Config::default());
    let mut joint = joint;
    joint["a"] = json!("n");
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"mesh.box","id":"m","size":[0.4,0.4,0.4]},
        {"op":"node.create","id":"n","mesh":"m","translation":[0,2,0]},
        {"op":"node.create","id":"side","mesh":"m","translation":[2,2,0]},
        {"op":"physics.simulate","nodes":[{"node":"n","mass":10}],"joints":[joint],"from":10,"to":to}],
        "outputs":[{"kind":"inspect","nodes":["n"],"frame":to}]}));
    let v = serde_json::to_value(&r).unwrap();
    (r, v)
}

/// Where the box is at the last frame.
fn place(v: &Value) -> [f64; 3] {
    let n = &v["outputs"][0]["inspect"]["nodes"][0];
    serde_json::from_value(n["world_translation"].clone())
        .unwrap_or_else(|_| panic!("{}", v["outputs"][0]))
}

#[test]
fn a_lift_starts_and_stops_when_told() {
    let joint =
        json!({"kind":"slide","at":[0,2,0],"motor":{"speed":0.5,"from":40},"limits":[0,0.6]});
    let y = |to| {
        let (r, v) = simulate(joint.clone(), to);
        assert!(r.ok && r.warnings.is_empty(), "{v}");
        place(&v)[1]
    };
    // It waits on its lower stop, rises half a metre a second, and stays at the upper one.
    assert!((y(40) - 2.0).abs() < 0.01, "{}", y(40));
    assert!((y(70) - 2.5).abs() < 0.02, "{}", y(70));
    assert!((y(120) - 2.6).abs() < 0.01, "{}", y(120));
}

#[test]
fn ropes_and_springs_hang_from_where_they_are_told() {
    let rope = json!({"kind":"rope","at":[0,2.2,0],"to":[0,3,0],"length":1.2});
    let (r, v) = simulate(rope, 100);
    assert!(r.ok && r.warnings.is_empty(), "{v}");
    assert!((place(&v)[1] - 1.6).abs() < 0.01, "{v}");
    let spring = json!({"kind":"spring","b":"side","at":[0,2.2,0],"to":[0,3,0],
        "spring":{"hertz":1.5,"damping":1}});
    let (r, v) = simulate(spring, 200);
    assert!(r.ok && r.warnings.is_empty(), "{v}");
    let sag = 9.81 / (1.5f64 * std::f64::consts::TAU).powi(2);
    assert!((place(&v)[1] - (2.0 - sag)).abs() < 0.01, "{v}");
}

#[test]
fn a_joint_that_breaks_is_told() {
    let hang = |n: f64| json!({"kind":"ball","at":[0,2.2,0],"breaks":n});
    let (r, v) = simulate(hang(60.0), 40);
    assert!(r.ok && r.warnings.len() == 1, "{v}");
    assert!(r.warnings[0].contains("came apart at frame 1"), "{v}");
    assert!(place(&v)[1] < 0.5, "{v}");
    let (r, v) = simulate(hang(200.0), 40);
    assert!(r.warnings[0].contains("held"), "{v}");
    assert!((place(&v)[1] - 2.0).abs() < 0.01, "{v}");
}

#[test]
fn what_does_not_fit_says_what_would() {
    let at = [0, 2, 0];
    for (joint, code, path, says) in [
        (
            json!({"kind":"ball","at":at,"limits_deg":[-10,10]}),
            "INVALID_VALUE",
            "limits_deg",
            "swing_deg",
        ),
        (
            json!({"kind":"hinge","at":at,"limits":[-1,1]}),
            "INVALID_VALUE",
            "limits",
            "limits_deg",
        ),
        (
            json!({"kind":"slide","at":at,"limits":[0.1,1]}),
            "INVALID_VALUE",
            "limits",
            "starts at 0",
        ),
        (
            json!({"kind":"fixed","at":at,"motor":{"speed":1}}),
            "INVALID_VALUE",
            "motor",
            "hinge or slide",
        ),
        (
            json!({"kind":"hinge","at":at,"motor":{"speed":1},"spring":{}}),
            "INVALID_VALUE",
            "motor",
            "not both",
        ),
        (
            json!({"kind":"hinge","at":at,"motor":{"speed":1,"from":20,"to":15}}),
            "INVALID_VALUE",
            "motor/to",
            "after frame 20",
        ),
        (
            json!({"kind":"rope","at":at}),
            "INVALID_VALUE",
            "to",
            "other end",
        ),
        (
            json!({"kind":"rope","at":at,"to":[0,4,0],"length":1}),
            "INVALID_VALUE",
            "length",
            "too short",
        ),
        (
            json!({"kind":"spring","at":at,"to":[0,4,0],"spring":{"hertz":0}}),
            "INVALID_VALUE",
            "spring/hertz",
            "0.01",
        ),
        (
            json!({"kind":"ball","at":at,"breaks":0}),
            "INVALID_VALUE",
            "breaks",
            "",
        ),
    ] {
        let (r, v) = simulate(joint.clone(), 20);
        assert!(!r.ok, "{joint}");
        let e = &v["error"];
        assert_eq!(e["code"], code, "{joint} {v}");
        assert_eq!(e["path"], format!("/ops/3/joints/0/{path}"), "{v}");
        assert!(e["message"].as_str().unwrap().contains(says), "{v}");
    }
}
