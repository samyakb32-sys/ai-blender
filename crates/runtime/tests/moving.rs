//! `character.move` through whole requests: where the joints are, frame by frame.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Spots = BTreeMap<String, [f64; 3]>;

const NAMES: [&str; 17] = [
    "hips", "chest", "neck", "hip_l", "knee_l", "foot_l", "toe_l", "arm_l", "elbow_l", "hand_l",
    "hip_r", "knee_r", "foot_r", "toe_r", "arm_r", "elbow_r", "hand_r",
];

/// A skeleton of someone 1.75 m tall with outstretched arms, under a node `me`.
fn rig(names: &[&str; 17], me: Value) -> Vec<Value> {
    let mut me = me;
    me["op"] = json!("node.create");
    me["id"] = json!("me");
    let mut ops = vec![me];
    let up = [
        "me", "hips", "chest", "hips", "hip_l", "knee_l", "foot_l", "chest", "arm_l", "elbow_l",
        "hips", "hip_r", "knee_r", "foot_r", "chest", "arm_r", "elbow_r",
    ];
    let at = [
        [0.0, 1.0, 0.0],
        [0.0, 0.4, 0.0],
        [0.0, 0.15, 0.0],
        [0.1, -0.05, 0.0],
        [0.0, -0.43, 0.0],
        [0.0, -0.44, 0.0],
        [0.0, -0.06, 0.12],
        [0.18, 0.05, 0.0],
        [0.28, 0.0, 0.0],
        [0.25, 0.0, 0.0],
        [-0.1, -0.05, 0.0],
        [0.0, -0.43, 0.0],
        [0.0, -0.44, 0.0],
        [0.0, -0.06, 0.12],
        [-0.18, 0.05, 0.0],
        [-0.28, 0.0, 0.0],
        [-0.25, 0.0, 0.0],
    ];
    for i in 0..17 {
        let parent = NAMES.iter().position(|n| *n == up[i]);
        let parent = parent.map_or("me", |k| names[k]);
        ops.push(json!({"op":"node.create","id":names[i],"parent":parent,"translation":at[i]}));
    }
    ops
}

fn run(rt: &Runtime, ops: Vec<Value>, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn step(rt: &Runtime, op: Value) -> Value {
    let mut op = op;
    op["op"] = json!("character.move");
    if op["character"].is_null() {
        op["character"] = json!("me");
    }
    run(rt, vec![op], json!([]))
}

/// Joint positions at each frame, and the notes.
fn film(rt: &Runtime, op: Value, frames: std::ops::Range<i64>) -> (Vec<Spots>, Value) {
    let v = step(rt, op);
    assert_eq!(v["ok"], true, "{v}");
    let looks: Vec<Value> = frames
        .map(|f| json!({"kind":"inspect","frame":f}))
        .collect();
    let w = run(rt, vec![], json!(looks));
    let of = |o: &Value| -> Spots {
        let nodes = o["inspect"]["nodes"].as_array().unwrap();
        let spot = |n: &Value| {
            let at = &n["world_translation"];
            let id = n["id"].as_str().unwrap().to_owned();
            (id, [0, 1, 2].map(|k| at[k].as_f64().unwrap()))
        };
        nodes.iter().map(spot).collect()
    };
    let all = w["outputs"].as_array().unwrap().iter().map(of).collect();
    (all, v)
}

fn new(names: &[&str; 17], me: Value) -> Runtime {
    let rt = Runtime::new(Config::default());
    let v = run(&rt, rig(names, me), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    rt
}

fn far(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// No foot slides or sinks in, and nothing jerks.
fn natural(film: &[Spots], names: &[&str; 17], runs: bool) {
    let (mut still, mut most) = (0, 0.0f64);
    for w in film.windows(2) {
        let slide = |t: &str| {
            let (a, b) = (w[0][t], w[1][t]);
            f64::hypot(a[0] - b[0], a[2] - b[2]) + (a[1] - b[1]).abs()
        };
        let least = slide(names[6]).min(slide(names[13]));
        still += usize::from(least < 0.004);
        most = most.max(least);
    }
    let share = still as f64 / (film.len() - 1) as f64;
    // Walking there is always a foot on the ground. The toes give a few millimetres as it rolls.
    assert!(share > if runs { 0.5 } else { 0.97 }, "{share}, {most}");
    for w in film.windows(3) {
        for n in names {
            let bend: f64 = (0..3)
                .map(|k| (w[0][*n][k] - 2.0 * w[1][*n][k] + w[2][*n][k]).powi(2))
                .sum::<f64>()
                .sqrt();
            let limit = if runs { 0.16 } else { 0.075 };
            assert!(
                bend < limit,
                "{n} jerks by {bend}: {:?}",
                w.iter().map(|s| s[*n]).collect::<Vec<_>>()
            );
        }
    }
    for s in film {
        let low = s[names[6]][1].min(s[names[13]][1]);
        assert!(low > -0.012, "a foot is {low} m in the ground");
        // The bones keep their length.
        assert!((far(s[names[4]], s[names[5]]) - 0.44).abs() < 1e-6);
        assert!((far(s[names[7]], s[names[8]]) - 0.28).abs() < 1e-6);
    }
}

#[test]
fn it_walks_round_corners_without_sliding() {
    let rt = new(&NAMES, json!({}));
    let way = json!([[0, 0, 2], [2, 0, 3], [3, 0, 1]]);
    let (film, v) = film(
        &rt,
        json!({"steps":[{"kind":"walk","to":way},{"kind":"stand","seconds":0.5}]}),
        0..180,
    );
    natural(&film, &NAMES, false);
    let end = film[film.len() - 1]["hips"];
    assert!(f64::hypot(end[0] - 3.0, end[2] - 1.0) < 0.02, "{end:?}");
    assert!((0.95..1.0).contains(&end[1]), "{end:?}");
    // It went by the points in between.
    for p in [[0.0, 2.0], [2.0, 3.0]] {
        let near = film
            .iter()
            .map(|s| f64::hypot(s["hips"][0] - p[0], s["hips"][2] - p[1]))
            .fold(9.0, f64::min);
        assert!(near < 0.08, "{near}");
    }
    let note = v["notes"][0].as_str().unwrap();
    assert!(
        note.contains("walk 0-") && note.contains("ends at [3.00, 0.00, 1.00]"),
        "{note}"
    );
    // The arms came down, and swing.
    let hand: Vec<f64> = film[40..80]
        .iter()
        .map(|s| s["hand_l"][1] - s["chest"][1])
        .collect();
    assert!(hand.iter().all(|h| *h < -0.25), "{hand:?}");
}

#[test]
fn it_runs_jumps_turns_and_sits() {
    let rt = new(&NAMES, json!({}));
    let (film, v) = film(
        &rt,
        json!({"steps":[{"kind":"walk","to":[0,0,1]},{"kind":"run","to":[0,0,8]}]}),
        0..150,
    );
    natural(&film, &NAMES, true);
    let up = film
        .iter()
        .filter(|s| s["toe_l"][1] > 0.03 && s["toe_r"][1] > 0.03)
        .count();
    assert!(up > 4, "{up} frames in the air: {v}");

    let rt = new(&NAMES, json!({}));
    let steps = json!([{"kind":"jump","height":0.5},{"kind":"sit","seat":[0,0.45,-0.45],"seconds":1},
        {"kind":"stand","face":[5,0,0],"arms":"wave","seconds":2}]);
    let (film, v) = self::film(&rt, json!({"steps":steps}), 0..220);
    let top = film[..60].iter().map(|s| s["hips"][1]).fold(0.0, f64::max);
    assert!((top - 1.0 - 0.5).abs() < 0.06, "{top}");
    let toes = film[..60].iter().map(|s| s["toe_l"][1]).fold(0.0, f64::max);
    assert!((0.4..0.75).contains(&toes), "{toes}");
    let note = v["notes"][0].as_str().unwrap().to_owned();
    let span = |k: &str| -> (usize, usize) {
        let rest = &note[note.find(k).unwrap() + k.len() + 1..];
        let rest = &rest[..rest.find([',', ';']).unwrap()];
        let (a, b) = rest.split_once('-').unwrap();
        (a.parse().unwrap(), b.parse().unwrap())
    };
    let seated = film[span("sit").1]["hips"];
    assert!(
        (seated[1] - 0.537).abs() < 0.02 && (seated[2] + 0.45).abs() < 0.02,
        "{seated:?}"
    );
    let end = &film[span("stand").1 - 15];
    // It now looks along +X, so its left is at -Z, and the right hand is up.
    assert!(end["hip_l"][2] < end["hip_r"][2] - 0.15, "{end:?}");
    assert!(end["hand_r"][1] > end["arm_r"][1] + 0.15, "{end:?}");
    assert!(end["hand_l"][1] < end["arm_l"][1] - 0.3, "{end:?}");
}

#[test]
fn it_goes_on_from_where_it_was() {
    let rt = new(&NAMES, json!({}));
    let one = json!({"steps":[{"kind":"walk","to":[0,0,4]}]});
    let v = step(&rt, one);
    assert_eq!(v["ok"], true, "{v}");
    // Turned back in the middle of a stride.
    let (film, _) = film(
        &rt,
        json!({"from":50,"steps":[{"kind":"walk","to":[0,0,0]}]}),
        0..175,
    );
    natural(&film[..50], &NAMES, false);
    for w in film.windows(2) {
        assert!(far(w[0]["hips"], w[1]["hips"]) < 0.08);
        assert!(far(w[0]["foot_l"], w[1]["foot_l"]) < 0.25);
    }
    let end = film[174]["hips"];
    assert!(end[0].abs() < 0.02 && end[2].abs() < 0.02, "{end:?}");
    // On the spot: the same, but for the way.
    let rt = new(&NAMES, json!({}));
    let (film, _) = self::film(
        &rt,
        json!({"in_place":true,"steps":[{"kind":"walk","seconds":2}]}),
        0..60,
    );
    assert!(
        film.iter().all(|s| s["hips"][2].abs() < 0.05),
        "{:?}",
        film[50]["hips"]
    );
    assert!(film.iter().any(|s| s["foot_l"][2] > 0.25));
}

#[test]
fn it_finds_its_way_in_other_skeletons() {
    let mixamo = [
        "mixamorig:Hips",
        "mixamorig:Spine",
        "mixamorig:Head",
        "mixamorig:LeftUpLeg",
        "mixamorig:LeftLeg",
        "mixamorig:LeftFoot",
        "mixamorig:LeftToeBase",
        "mixamorig:LeftArm",
        "mixamorig:LeftForeArm",
        "mixamorig:LeftHand",
        "mixamorig:RightUpLeg",
        "mixamorig:RightLeg",
        "mixamorig:RightFoot",
        "mixamorig:RightToeBase",
        "mixamorig:RightArm",
        "mixamorig:RightForeArm",
        "mixamorig:RightHand",
    ];
    let blender = [
        "spine",
        "spine.003",
        "head",
        "thigh.L",
        "shin.L",
        "foot.L",
        "toe.L",
        "upper_arm.L",
        "forearm.L",
        "hand.L",
        "thigh.R",
        "shin.R",
        "foot.R",
        "toe.R",
        "upper_arm.R",
        "forearm.R",
        "hand.R",
    ];
    let unnamed = [
        "a0", "a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9", "b0", "b1", "b2", "b3", "b4",
        "b5", "b6",
    ];
    let turned = json!({"translation":[1,0.5,1],"rotation_euler_deg":[0,90,0]});
    for (names, me) in [
        (&mixamo, json!({})),
        (&blender, turned.clone()),
        (&unnamed, json!({})),
        (&NAMES, turned),
    ] {
        let high = me["translation"][1].as_f64().unwrap_or(0.0);
        let rt = new(names, me);
        let to = json!([4, high, 2]);
        let (mut film, _) = film(&rt, json!({"steps":[{"kind":"walk","to":to}]}), 0..165);
        for s in &mut film {
            for p in s.values_mut() {
                p[1] -= high;
            }
        }
        natural(&film, names, false);
        let end = film[164][names[0]];
        assert!(far(end, [4.0, end[1], 2.0]) < 0.02, "{names:?} {end:?}");
        assert!(film[70][names[9]][1] < 1.0, "the arm of {names:?} hangs");
    }
}

#[test]
fn it_climbs_stairs() {
    let rt = new(&NAMES, json!({}));
    let mut ops = vec![
        json!({"op":"node.create","id":"stairs"}),
        json!({"op":"mesh.box","id":"b","size":[2,1,0.32]}),
    ];
    for i in 0..6 {
        let y = f64::from(i) * 0.17 - 0.5;
        let z = f64::from(i) * 0.32 + 0.3;
        ops.push(json!({"op":"node.create","id":format!("s{i}"),"parent":"stairs","mesh":"b","translation":[0,y,z]}));
    }
    ops.push(json!({"op":"mesh.box","id":"t","size":[2,1,2]}));
    ops.push(json!({"op":"node.create","id":"top","parent":"stairs","mesh":"t","translation":[0,0.35,3.06]}));
    ops.push(json!({"op":"node.create","id":"low","parent":"stairs","mesh":"t","translation":[0,-0.5,-0.86]}));
    assert_eq!(run(&rt, ops, json!([]))["ok"], true);
    let (film, v) = film(
        &rt,
        json!({"on":["stairs"],"steps":[{"kind":"walk","to":[0,0.85,3]}]}),
        0..110,
    );
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v}");
    let end = &film[109];
    assert!((end["foot_l"][1] - 0.85 - 0.08).abs() < 0.03, "{end:?}");
    for s in &film {
        for t in ["toe_l", "toe_r"] {
            let [_, y, z] = s[t];
            let stair = ((z - 0.14) / 0.32).floor().clamp(0.0, 5.0) * 0.17;
            assert!(y > stair - 0.03, "{t} is inside a stair: {y} at {z}");
        }
    }
}

#[test]
fn what_it_cannot_do_it_says() {
    let rt = new(&NAMES, json!({}));
    let ops = vec![
        json!({"op":"mesh.box","id":"b"}),
        json!({"op":"node.create","id":"box","mesh":"b"}),
    ];
    assert_eq!(run(&rt, ops, json!([]))["ok"], true);
    let go = json!({"kind":"walk","to":[0,0,3]});
    for (op, code, path, says) in [
        (json!({"steps":[]}), "INVALID_VALUE", "/ops/0/steps", "1 to"),
        (
            json!({"character":"box","steps":[go]}),
            "INVALID_VALUE",
            "/ops/0/character",
            "two feet",
        ),
        (
            json!({"character":"mee","steps":[go]}),
            "UNKNOWN_NODE",
            "/ops/0/character",
            "mee",
        ),
        (
            json!({"steps":[{"kind":"walk","to":[0,0,3],"speed":9}]}),
            "INVALID_VALUE",
            "/ops/0/steps/0/speed",
            "m/s",
        ),
        (
            json!({"steps":[{"kind":"walk","to":[0,0,0]}]}),
            "INVALID_VALUE",
            "/ops/0/steps/0/to",
            "already",
        ),
        (
            json!({"steps":[go,{"kind":"sit","seat":[0,0.4,0]}]}),
            "INVALID_VALUE",
            "/ops/0/steps/1/seat",
            "too far",
        ),
        (
            json!({"steps":[{"kind":"stand","to":[0,0,1]}]}),
            "INVALID_VALUE",
            "/ops/0/steps/0/to",
            "no to",
        ),
        (
            json!({"steps":[{"kind":"walk","to":[0,0,900]}]}),
            "INVALID_VALUE",
            "/ops/0/steps",
            "frames",
        ),
        (
            json!({"steps":[{"kind":"walk","to":[90000,0,0]}]}),
            "INVALID_VALUE",
            "/ops/0/steps",
            "frames",
        ),
        (
            json!({"steps":[go],"on":["me"]}),
            "INVALID_VALUE",
            "/ops/0/on/0",
            "itself",
        ),
        (
            json!({"steps":[go],"joints":{"left_foot":"hips"}}),
            "INVALID_VALUE",
            "/ops/0/joints/left_foot",
            "two joints",
        ),
    ] {
        let v = step(&rt, op);
        assert_eq!(v["ok"], false, "{says}");
        let e = &v["error"];
        assert_eq!(
            (e["code"].as_str(), e["path"].as_str()),
            (Some(code), Some(path)),
            "{v}"
        );
        assert!(e["message"].as_str().unwrap().contains(says), "{v}");
    }
    let odd = new(&NAMES, json!({"scale":[1,2,1]}));
    let v = step(&odd, json!({"steps":[go]}));
    assert!(
        v["error"]["message"].as_str().unwrap().contains("unevenly"),
        "{v}"
    );
    let v = step(
        &rt,
        json!({"steps":[{"kind":"sit","seat":[0,0.45,-0.45],"face":[5,0,0]}]}),
    );
    assert!(
        v["warnings"][0].as_str().unwrap().contains("sideways"),
        "{v}"
    );
    let v = run(
        &rt,
        vec![json!({"op":"history.undo"})],
        json!([{"kind":"inspect","frame":60}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let hips = v["outputs"][0]["inspect"]["nodes"]
        .as_array()
        .unwrap()
        .iter();
    let hips = hips
        .filter(|n| n["id"] == "hips")
        .map(|n| n["world_translation"][1].as_f64());
    assert_eq!(hips.collect::<Vec<_>>(), [Some(1.0)], "undo puts it back");
    let held = vec![
        json!({"op":"node.create","id":"spot","translation":[0.1,0.1,0]}),
        json!({"op":"constraint.reach","id":"ik","node":"foot_l","target":"spot","bend":[0,0,1]}),
    ];
    assert_eq!(run(&rt, held, json!([]))["ok"], true);
    let v = step(&rt, json!({"steps":[go]}));
    assert!(
        v["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("constraint.delete"),
        "{v}"
    );
}
