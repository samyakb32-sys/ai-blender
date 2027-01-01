//! People, animals and creatures that go limp and fall.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use glam::{DQuat, DVec3};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn rt() -> Runtime {
    Runtime::new(Config::default())
}

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r: Response = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(r).unwrap()
}

struct Joint {
    at: DVec3,
    turn: DQuat,
    parent: Option<String>,
}

type Pose = BTreeMap<String, Joint>;

/// Where everything is at each of these frames.
fn poses(rt: &Runtime, frames: &[Option<i64>]) -> Vec<Pose> {
    let ask = frames.iter().map(|f| match f {
        Some(f) => json!({"kind":"inspect","frame":f}),
        None => json!({"kind":"inspect"}),
    });
    let v = run(rt, json!([]), ask.collect());
    let read = |o: &Value| {
        let nodes = o["inspect"]["nodes"].as_array().unwrap().iter();
        let of = |v: &Value| -> Vec<f64> { serde_json::from_value(v.clone()).unwrap() };
        nodes
            .map(|n| {
                let j = Joint {
                    at: DVec3::from_slice(&of(&n["world_translation"])),
                    turn: DQuat::from_slice(&of(&n["world_rotation"])),
                    parent: n["parent"].as_str().map(str::to_owned),
                };
                (n["id"].as_str().unwrap().to_owned(), j)
            })
            .collect()
    };
    v["outputs"].as_array().unwrap().iter().map(read).collect()
}

/// Degrees a joint is turned against the one it hangs on.
fn bent(p: &Pose, j: &str) -> DQuat {
    let up = &p[p[j].parent.as_ref().unwrap()];
    up.turn.inverse() * p[j].turn
}

fn good(v: &Value) {
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["warnings"], json!([]), "{v}");
}

#[test]
fn a_person_who_goes_limp_ends_up_lying_with_every_bone_as_long_as_before() {
    let r = rt();
    let ops = json!([{"op":"character.create","id":"tom","seed":4},
        {"op":"physics.simulate","nodes":[{"node":"tom","velocity":[0,0,1.2]}],"to":150}]);
    let v = run(&r, ops.clone(), json!([]));
    good(&v);
    let p = poses(&r, &[Some(0), Some(75), Some(140), Some(150)]);
    assert!(p[0]["tom_head"].at.y > 1.4);
    assert!(p[2]["tom_head"].at.y < 0.35, "{}", p[2]["tom_head"].at);
    assert!(p[2]["tom_hips"].at.y < 0.35);
    for pose in &p {
        for (id, j) in pose {
            let Some(up) = &j.parent else { continue };
            let long = |p: &Pose| p[id].at.distance(p[up].at);
            // The first one goes where the body goes.
            if id == "tom_hips" {
                continue;
            }
            assert!((long(pose) - long(&p[0])).abs() < 1e-6, "{id}");
            assert!(j.at.y > -0.03, "{id} is in the floor: {}", j.at);
        }
    }
    // Knees bend backwards only, elbows forwards only.
    for (j, sign) in [
        ("knee_l", 1.0),
        ("knee_r", 1.0),
        ("elbow_l", -1.0),
        ("elbow_r", -1.0),
    ] {
        let j = format!("tom_{j}");
        for pose in &p[1..] {
            let v = (bent(&p[0], &j).inverse() * bent(pose, &j)).to_scaled_axis();
            assert!(v.x * sign > -0.25, "{j}: {v}");
        }
    }
    // It lies still, and the same request gives the same fall.
    for id in p[2].keys() {
        assert!(p[2][id].at.distance(p[3][id].at) < 2e-3, "{id}");
    }
    let again = run(&rt(), ops, json!([]));
    assert_eq!(again["scene_hash"], v["scene_hash"]);
}

#[test]
fn a_fall_goes_on_from_the_movement_before() {
    let r = rt();
    let v = run(
        &r,
        json!([{"op":"character.create","id":"tom","seed":4},
            {"op":"character.move","character":"tom","steps":[{"kind":"run","to":[0,0,5]}]}]),
        json!([]),
    );
    good(&v);
    let frames = [Some(28), Some(29), Some(30), Some(31), Some(32)];
    let before = poses(&r, &frames);
    let v = run(
        &r,
        json!([{"op":"physics.simulate","nodes":[{"node":"tom","release":30}],"to":100}]),
        json!([]),
    );
    good(&v);
    let p = poses(&r, &frames);
    for k in 0..3 {
        for id in p[k].keys() {
            assert!(p[k][id].at.distance(before[k][id].at) < 1e-6, "{id}");
        }
    }
    // No jump: what ran at some speed goes on at about that speed.
    for id in ["tom_hips", "tom_head", "tom_knee_l", "tom_hand_r"] {
        let was = p[2][id].at - p[1][id].at;
        let is = p[3][id].at - p[2][id].at;
        assert!(was.distance(is) < 0.04, "{id}: {was} then {is}");
    }
    let end = poses(&r, &[Some(100)]);
    assert!(end[0]["tom_hips"].at.z > before[2]["tom_hips"].at.z + 0.2);
    assert!(end[0]["tom_head"].at.y < 0.7);
}

#[test]
fn stiff_ones_keep_their_pose_and_settled_ones_have_no_keys() {
    let far = |firm: f64| {
        let r = rt();
        let v = run(
            &r,
            json!([{"op":"animal.create","id":"rex","kind":"fox","at":[0,0.8,0]},
                {"op":"physics.simulate","nodes":[{"node":"rex","firmness":firm,"spin_deg":[0,0,90]}],"to":90}]),
            json!([]),
        );
        good(&v);
        let p = poses(&r, &[Some(0), Some(90)]);
        let joints = p[0].iter().filter(|(_, j)| j.parent.is_some());
        joints
            .map(|(id, _)| bent(&p[0], id).angle_between(bent(&p[1], id)))
            .sum::<f64>()
    };
    let (limp, stiff) = (far(0.0), far(1.0));
    assert!(stiff < 0.6 * limp, "{stiff} against {limp}");

    let r = rt();
    let v = run(
        &r,
        json!([{"op":"creature.create","id":"smok","kind":"dragon","at":[0,0.4,0]},
            {"op":"physics.simulate","nodes":["smok"],"result":"settle"}]),
        json!([{"kind":"inspect"}]),
    );
    good(&v);
    assert_eq!(
        v["outputs"][0]["inspect"]["counts"]["tracks"], 0,
        "{}",
        v["outputs"][0]["inspect"]["counts"]
    );
    let p = poses(&r, &[None]);
    assert!(p[0]["smok_head"].at.y < 1.0, "{}", p[0]["smok_head"].at);
}

#[test]
fn limp_ones_are_hit_hung_up_and_carry_what_they_wear() {
    let r = rt();
    let v = run(
        &r,
        json!([{"op":"character.create","id":"tom","at":[0,1.5,0]},
            {"op":"mesh.box","id":"cube","size":[0.3,0.2,0.3]},
            {"op":"node.create","id":"box","mesh":"cube","parent":"tom_head","translation":[0,0.35,0]},
            {"op":"mesh.sphere","id":"ball","radius":0.3},
            {"op":"node.create","id":"b","mesh":"ball","translation":[-2,2.4,0]},
            {"op":"physics.simulate","nodes":["tom",{"node":"b","velocity":[8,1,0],"mass":15}],
             "joints":[{"kind":"ball","a":"tom_hand_l","at":[0.35,2.3,0]}],"to":120}]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let p = poses(&r, &[Some(0), Some(20), Some(120)]);
    // It hangs by the hand, which has not gone anywhere.
    let hand = |k: usize| p[k]["tom_hand_l"].at;
    assert!(hand(2).distance(hand(0)) < 0.3, "{} {}", hand(0), hand(2));
    assert!(p[2]["tom_foot_l"].at.y > 0.2 && p[2]["tom_hips"].at.y < hand(2).y);
    // Pushed by the ball, which bounces off.
    assert!(p[1]["tom_hips"].at.x > 0.05, "{}", p[1]["tom_hips"].at);
    let box_off =
        |k: usize| p[k]["tom_head"].turn.inverse() * (p[k]["box"].at - p[k]["tom_head"].at);
    assert!(box_off(2).distance(box_off(0)) < 1e-6);
}

#[test]
fn what_cannot_go_limp_is_said() {
    let r = rt();
    let one = json!({"op":"character.create","id":"tom"});
    let walk =
        json!({"op":"character.move","character":"tom","steps":[{"kind":"walk","to":[0,0,2]}]});
    for (ops, path, says) in [
        (
            json!([one, {"op":"physics.simulate","nodes":[{"node":"tom","shape":"box"}],"to":9}]),
            "/ops/1/nodes/0/shape",
            "joints",
        ),
        (
            json!([one, {"op":"physics.simulate","nodes":[{"node":"tom","firmness":2}],"to":9}]),
            "/ops/1/nodes/0/firmness",
            "0, limp, to 1",
        ),
        (
            json!([one, walk, {"op":"physics.simulate","nodes":["tom"],"result":"settle"}]),
            "/ops/2/nodes/0",
            "keyframes",
        ),
        (
            json!([one, {"op":"physics.simulate","nodes":["tom_skin"],"to":9}]),
            "/ops/1/nodes/0",
            "bends with",
        ),
        (
            json!([one, {"op":"mesh.liquid","id":"w","pour":[{"at":[0,1.3,0],"radius":0.02,"to":3}],"floats":["tom"],"to":4}]),
            "/ops/1/floats/0",
            "one piece",
        ),
        (
            json!([one, {"op":"physics.simulate","nodes":[{"node":"tom","release":40}],"to":9}]),
            "/ops/1/nodes/0/release",
            "release",
        ),
    ] {
        let v = run(&r, ops, json!([]));
        assert_eq!(v["ok"], false, "{v}");
        assert_eq!(v["error"]["path"], path, "{v}");
        assert!(
            v["error"]["message"].as_str().unwrap().contains(says),
            "{v}"
        );
    }
}
