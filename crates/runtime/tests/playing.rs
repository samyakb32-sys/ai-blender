//! `character.play`: recorded movements on characters of all sizes.

use engine3d_runtime::{Config, Runtime};
use glam::{DQuat, DVec3, EulerRot};
use serde_json::{json, Value};

const DANCE: &str = include_str!("../../../examples/assets/dance.bvh");

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn base64(text: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(text)
}

fn person(id: &str, height: f64, more: Value) -> Value {
    let mut op = json!({"op":"character.create","id":id,"hair":"bald","height":height});
    for (k, v) in more.as_object().unwrap() {
        op[k] = v.clone();
    }
    op
}

/// Where a joint of someone is, frame by frame.
fn film(rt: &Runtime, joints: &[&str], frames: std::ops::RangeInclusive<i64>) -> Vec<Vec<DVec3>> {
    let looks: Vec<Value> = frames
        .map(|f| json!({"kind":"inspect","nodes":joints,"frame":f}))
        .collect();
    let v = run(rt, json!([]), json!(looks));
    assert_eq!(v["ok"], true, "{v}");
    let of = |o: &Value, j: &&str| {
        let nodes = o["inspect"]["nodes"].as_array().unwrap();
        let n = nodes.iter().find(|n| n["id"] == **j).unwrap();
        let at = &n["world_translation"];
        DVec3::from_array([0, 1, 2].map(|k| at[k].as_f64().unwrap()))
    };
    let all = v["outputs"].as_array().unwrap();
    all.iter()
        .map(|o| joints.iter().map(|j| of(o, j)).collect())
        .collect()
}

fn dance(rt: &Runtime, who: Value, more: Value) -> Value {
    let id = who["id"].clone();
    let mut op = json!({"op":"character.play","character":id,"data_base64":base64(DANCE)});
    for (k, v) in more.as_object().unwrap() {
        op[k] = v.clone();
    }
    let v = run(rt, json!([who, op]), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    v
}

#[test]
fn feet_stay_put_whatever_the_size() {
    for height in [1.0, 1.7, 2.3] {
        let rt = Runtime::new(Config::default());
        let who = person("mia", height, json!({"at":[1,0.25,-2],"facing_deg":90}));
        let v = dance(&rt, who, json!({"from":10}));
        assert!(
            v["notes"].to_string().contains("frames 10-250, 8.0 s"),
            "{v}"
        );
        let f = film(
            &rt,
            &[
                "mia_foot_l",
                "mia_foot_r",
                "mia_head",
                "mia_hand_l",
                "mia_hips",
            ],
            10..=250,
        );
        let leg = 0.5 * height;
        // The left foot stands from beat 9.45 to 10.5, 15 frames each, while the body turns.
        for k in 144..157 {
            assert!(
                f[k][0].distance(f[143][0]) < 0.004 * leg,
                "{height} {k}: {:?}",
                f[k][0]
            );
        }
        // Nothing sinks: an ankle is never lower than when standing.
        let low = f
            .iter()
            .flat_map(|f| [f[0].y, f[1].y])
            .fold(f64::MAX, f64::min);
        let high = f.iter().flat_map(|f| [f[0].y, f[1].y]).fold(0.0, f64::max);
        assert!(
            (low - 0.25 - 0.047 * height).abs() < 0.02 * height,
            "{height}: {low}"
        );
        assert!(high > low + 0.2 * leg);
        // Looking along +X it steps towards -Z first, its left being there.
        assert!(
            f[20][4].z < f[0][4].z - 0.05 * leg,
            "{:?} {:?}",
            f[20][4],
            f[0][4]
        );
        // Hands over the head near the end, not at the beginning.
        assert!(f[205][3].y > f[205][2].y + 0.1 * height && f[5][3].y < f[5][2].y - 0.1 * height);
        // It ends where it began.
        assert!(f[240][4].distance(f[0][4]) < 0.03 * height);
    }
}

#[test]
fn a_part_faster_and_over_again() {
    let rt = Runtime::new(Config::default());
    let more = json!({"clip":[4,6],"speed":2,"times":3,"in_place":true});
    let v = dance(&rt, person("mia", 1.7, json!({})), more);
    // Two seconds at double speed, three times: 3 x 30 frames.
    assert!(
        v["notes"]
            .to_string()
            .contains("frames 0-90, 2.0 s of the recording, 3 times"),
        "{v}"
    );
    let f = film(&rt, &["mia_hips", "mia_hand_l"], 0..=90);
    for w in f.windows(2) {
        assert!(
            w[0][0].distance(w[1][0]) < 0.06,
            "the hips jump: {:?} {:?}",
            w[0][0],
            w[1][0]
        );
        assert!(
            w[0][1].distance(w[1][1]) < 0.25,
            "the hand jumps: {:?} {:?}",
            w[0][1],
            w[1][1]
        );
    }
    assert!(f
        .iter()
        .all(|f| DVec3::new(f[0].x, 0.0, f[0].z).length() < 0.15));
}

#[test]
fn one_does_what_the_other_does() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([
            person("a", 1.7, json!({"seed":1,"sex":"female","age":30,"facing_deg":0})),
            person("b", 1.7, json!({"seed":1,"sex":"female","age":30,"at":[2,0,0]})),
            person("c", 1.0, json!({"seed":3,"sex":"male","age":6,"at":[4,0,0]})),
            {"op":"character.move","character":"a","steps":[{"kind":"walk","to":[0,0,3]},{"kind":"stand","arms":"wave"}]},
            {"op":"character.play","character":"b","source":"a"},
            {"op":"character.play","character":"c","source":"a"}
        ]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let of = |id: &str| -> Vec<String> {
        ["hips", "head", "hand_l", "hand_r", "foot_l", "knee_r"]
            .iter()
            .map(|j| format!("{id}_{j}"))
            .collect()
    };
    let get = |id: &str| {
        let names = of(id);
        film(
            &rt,
            &names.iter().map(String::as_str).collect::<Vec<_>>(),
            0..=100,
        )
    };
    let (a, b, c) = (get("a"), get("b"), get("c"));
    for (k, (a, b)) in a.iter().zip(&b).enumerate() {
        for (p, q) in a.iter().zip(b) {
            let off = (*q - *p - DVec3::X * 2.0).length();
            assert!(off < 0.015, "frame {k}: {p:?} {q:?}");
        }
    }
    // Shorter legs get less far.
    let far = c[100][0].z / a[100][0].z;
    assert!((0.4..0.75).contains(&far), "{far}");
}

struct Bvh {
    names: Vec<String>,
    parents: Vec<Option<usize>>,
    offsets: Vec<DVec3>,
    ends: Vec<Option<DVec3>>,
    /// Root place and turns in the world.
    frames: Vec<(DVec3, Vec<DQuat>)>,
}

/// Reads our own file, every joint of which turns by Z, X, Y.
fn read(text: &str) -> Bvh {
    let mut b = Bvh {
        names: vec![],
        parents: vec![],
        offsets: vec![],
        ends: vec![],
        frames: vec![],
    };
    let (tree, motion) = text.split_once("MOTION").unwrap();
    let mut open: Vec<Option<usize>> = Vec::new();
    for line in tree.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        let place = || {
            DVec3::new(
                w[1].parse().unwrap(),
                w[2].parse().unwrap(),
                w[3].parse().unwrap(),
            )
        };
        match w[0] {
            "ROOT" | "JOINT" => {
                b.parents.push(open.last().copied().flatten());
                b.names.push(w[1].to_owned());
                b.offsets.push(DVec3::ZERO);
                b.ends.push(None);
                open.push(Some(b.names.len() - 1));
            }
            "End" => open.push(None),
            "OFFSET" => match open[open.len() - 1] {
                Some(j) => b.offsets[j] = place(),
                None => b.ends[open[open.len() - 2].unwrap()] = Some(place()),
            },
            "}" => {
                open.pop();
            }
            _ => {}
        }
    }
    for line in motion.lines().skip(3) {
        let v: Vec<f64> = line
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let mut turns: Vec<DQuat> = Vec::new();
        for j in 0..b.names.len() {
            let a = &v[3 + 3 * j..];
            let own = DQuat::from_euler(
                EulerRot::ZXY,
                a[0].to_radians(),
                a[1].to_radians(),
                a[2].to_radians(),
            );
            turns.push(b.parents[j].map_or(DQuat::IDENTITY, |p| turns[p]) * own);
        }
        b.frames.push((DVec3::from_slice(&v), turns));
    }
    b
}

/// The same movement of a skeleton whose joints were built turned any way, along Z.
fn scrambled(b: &Bvh, odd: bool) -> String {
    let odd: Vec<DQuat> = (0..b.names.len())
        .map(|j| {
            if !odd {
                return DQuat::IDENTITY;
            }
            let t = j as f64;
            DQuat::from_euler(EulerRot::XYZ, 1.0 + 1.7 * t, 0.4 - 0.9 * t, 2.3 * t)
        })
        .collect();
    // Z up in the file would be another test; the unit differs instead.
    let inch = 1.0 / 2.54;
    let mut out = String::from("HIERARCHY\n");
    fn write(b: &Bvh, odd: &[DQuat], j: usize, inch: f64, out: &mut String) {
        let kind = if j == 0 { "ROOT" } else { "JOINT" };
        let at = b.parents[j].map_or(DVec3::ZERO, |p| odd[p].inverse() * b.offsets[j] * inch);
        let moves = if j == 0 {
            "6 Xposition Yposition Zposition"
        } else {
            "3"
        };
        out.push_str(&format!(
            "{kind} {} {{\r\nOFFSET {} {} {}\r\nCHANNELS {moves} Yrotation Xrotation Zrotation\r\n",
            b.names[j], at.x, at.y, at.z
        ));
        for k in 0..b.names.len() {
            if b.parents[k] == Some(j) {
                write(b, odd, k, inch, out);
            }
        }
        if let Some(e) = b.ends[j] {
            let e = odd[j].inverse() * e * inch;
            out.push_str(&format!(
                "End Site\r\n{{\r\nOFFSET {} {} {}\r\n}}\r\n",
                e.x, e.y, e.z
            ));
        }
        out.push_str("}\r\n");
    }
    write(b, &odd, 0, inch, &mut out);
    out.push_str(&format!(
        "MOTION\r\nFrames: {}\r\nFrame Time: 0.0333333\r\n",
        b.frames.len()
    ));
    for (at, turns) in &b.frames {
        let at = *at * inch;
        out.push_str(&format!("{} {} {}", at.x, at.y, at.z));
        for j in 0..turns.len() {
            let world = |k: usize| turns[k] * odd[k];
            let own = b.parents[j].map_or(DQuat::IDENTITY, world).inverse() * world(j);
            let (y, x, z) = own.to_euler(EulerRot::YXZ);
            out.push_str(&format!(
                " {} {} {}",
                y.to_degrees(),
                x.to_degrees(),
                z.to_degrees()
            ));
        }
        out.push_str("\r\n");
    }
    out
}

#[test]
fn it_does_not_matter_how_the_skeleton_was_built() {
    let text = scrambled(&read(DANCE), true);
    let film_of = |data: &str| {
        let rt = Runtime::new(Config::default());
        let v = run(
            &rt,
            json!([person("mia", 1.7, json!({})), {"op":"character.play","character":"mia","data_base64":base64(data)}]),
            json!([]),
        );
        assert_eq!(v["ok"], true, "{v}");
        film(
            &rt,
            &[
                "mia_hips",
                "mia_head",
                "mia_hand_l",
                "mia_hand_r",
                "mia_foot_l",
                "mia_knee_r",
            ],
            0..=240,
        )
    };
    let (a, b) = (film_of(DANCE), film_of(&text));
    for (k, (a, b)) in a.iter().zip(&b).enumerate() {
        for (j, (p, q)) in a.iter().zip(b).enumerate() {
            // It is measured from a moment of the dance, which leans a little.
            assert!(p.distance(*q) < 0.09, "frame {k}, joint {j}: {p:?} {q:?}");
        }
    }
}

/// The names other programs and libraries give to the same joints.
#[test]
fn it_knows_the_joints_by_many_names() {
    let ours = [
        "Shoulder", "Elbow", "Wrist", "Hip", "Knee", "Ankle", "Toe", "Collar",
    ];
    let styles: [(&str, &str, [&str; 8]); 5] = [
        (
            "mixamorig:Left",
            "mixamorig:Right",
            [
                "Arm", "ForeArm", "Hand", "UpLeg", "Leg", "Foot", "ToeBase", "Shoulder",
            ],
        ),
        (
            "l",
            "r",
            [
                "humerus", "radius", "wrist", "femur", "tibia", "foot", "toes", "clavicle",
            ],
        ),
        (
            "L",
            "R",
            [
                "UpArm", "LowArm", "Hand", "Thigh", "Shin", "Foot", "Toe", "Collar",
            ],
        ),
        (
            "Bip01_L_",
            "Bip01_R_",
            [
                "UpperArm", "Forearm", "Hand", "Thigh", "Calf", "Foot", "Toe0", "Clavicle",
            ],
        ),
        // Names that say nothing: found by where the joints are.
        ("a", "b", ["1", "2", "3", "4", "5", "6", "7", "8"]),
    ];
    let film_of = |b: &Bvh| {
        let rt = Runtime::new(Config::default());
        let v = run(
            &rt,
            json!([person("mia", 1.7, json!({})),
                {"op":"character.play","character":"mia","data_base64":base64(&scrambled(b, false))}]),
            json!([]),
        );
        assert_eq!(v["ok"], true, "{:?}: {v}", b.names);
        film(
            &rt,
            &[
                "mia_hips",
                "mia_hand_l",
                "mia_hand_r",
                "mia_foot_l",
                "mia_knee_r",
            ],
            0..=60,
        )
    };
    let mut b = read(DANCE);
    b.frames.truncate(61);
    let right = film_of(&b);
    for (l, r, names) in styles {
        for away in [false, true] {
            if away && l == "a" {
                continue;
            }
            let mut b = Bvh {
                names: b.names.clone(),
                parents: b.parents.clone(),
                offsets: b.offsets.clone(),
                ends: b.ends.clone(),
                frames: b.frames.clone(),
            };
            for n in &mut b.names {
                for (own, theirs) in ours.iter().zip(names) {
                    if let Some(s) = n.strip_suffix(own) {
                        *n = format!("{}{theirs}", if s == "Left" { l } else { r });
                        break;
                    }
                }
            }
            if away {
                // Built, and dancing, with the back to us.
                let q = DQuat::from_rotation_y(std::f64::consts::PI);
                b.offsets.iter_mut().for_each(|o| *o = q * *o);
                b.ends.iter_mut().flatten().for_each(|o| *o = q * *o);
                for (at, turns) in &mut b.frames {
                    *at = q * *at;
                    turns.iter_mut().for_each(|t| *t = q * *t * q.inverse());
                }
            }
            for (k, (p, q)) in right.iter().zip(film_of(&b)).enumerate() {
                for (p, q) in p.iter().zip(q) {
                    assert!(p.distance(q) < 0.02, "{l} {away} {k}: {p:?} {q:?}");
                }
            }
        }
    }
}

#[test]
fn a_recording_comes_in_as_a_skeleton_too() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([{"op":"scene.import","format":"bvh","data_base64":base64(DANCE),"prefix":"d_"}]),
        json!([{"kind":"inspect","nodes":["d_Hips","d_LeftToe_end"],"frame":0}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["warnings"].to_string().contains("read as 0.01 m"), "{v}");
    let at = &v["outputs"][0]["inspect"]["nodes"][0]["world_translation"];
    assert!((at[1].as_f64().unwrap() - 0.848).abs() < 0.01, "{at}");
}

#[test]
fn mistakes_are_named() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([
            person("mia", 1.7, json!({})),
            person("leo", 1.2, json!({"at":[1,0,0]}))
        ]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let data = base64(DANCE);
    for (op, path) in [
        (json!({"data_base64":data,"speed":0}), "/ops/0/speed"),
        (json!({"data_base64":data,"times":0}), "/ops/0/times"),
        (json!({"data_base64":data,"times":900}), "/ops/0/times"),
        (json!({"data_base64":data,"clip":[7,3]}), "/ops/0/clip"),
        (json!({"data_base64":data,"clip":[9,10]}), "/ops/0/clip"),
        (json!({"data_base64":data,"source":"leo"}), "/ops/0/source"),
        (
            json!({"data_base64":data,"source_joints":{"left_foot":"nose"}}),
            "/ops/0/source_joints/left_foot",
        ),
        (
            json!({"data_base64":base64("HIERARCHY\nROOT a\n{\n")}),
            "/ops/0/data_base64",
        ),
        (json!({"source":"leo"}), "/ops/0/source"),
        (json!({"source":"mia_hips"}), "/ops/0/source"),
        (json!({"path":"none.bvh"}), "/ops/0/path"),
        (json!({}), "/ops/0"),
    ] {
        let mut full = json!({"op":"character.play","character":"mia"});
        for (k, v) in op.as_object().unwrap() {
            full[k] = v.clone();
        }
        let v = run(&rt, json!([full]), json!([]));
        assert_eq!(v["error"]["path"], path, "{v}");
    }
}
