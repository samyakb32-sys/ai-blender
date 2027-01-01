//! `creature.create` and how such creatures move, through whole requests.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Spots = BTreeMap<String, [f64; 3]>;

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

/// Where all nodes are at some frames.
fn film(rt: &Runtime, frames: impl Iterator<Item = i64>) -> Vec<Spots> {
    let looks: Vec<Value> = frames
        .map(|f| json!({"kind":"inspect","frame":f}))
        .collect();
    let v = run(rt, json!([]), json!(looks));
    assert_eq!(v["ok"], true, "{v}");
    let of = |o: &Value| -> Spots {
        let nodes = o["inspect"]["nodes"].as_array().unwrap();
        let spot = |n: &Value| {
            let at = &n["world_translation"];
            let id = n["id"].as_str().unwrap().to_owned();
            (id, [0, 1, 2].map(|k| at[k].as_f64().unwrap()))
        };
        nodes.iter().map(spot).collect()
    };
    v["outputs"].as_array().unwrap().iter().map(of).collect()
}

fn new(mut fields: Value) -> Runtime {
    let rt = Runtime::new(Config::default());
    fields["op"] = json!("creature.create");
    fields["id"] = json!("c");
    let v = run(&rt, json!([fields]), json!([]));
    assert_eq!(v["ok"], true, "{fields}: {v}");
    rt
}

fn go(rt: &Runtime, steps: Value) -> Value {
    let op = json!({"op":"character.move","character":"c","steps":steps});
    run(rt, json!([op]), json!([]))
}

fn far(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// Nothing jumps from one frame to the next.
fn smooth(film: &[Spots], names: &[&str], most: f64) {
    for (i, w) in film.windows(3).enumerate() {
        for n in names {
            let bend: f64 = (0..3)
                .map(|k| (w[0][*n][k] - 2.0 * w[1][*n][k] + w[2][*n][k]).powi(2))
                .sum::<f64>()
                .sqrt();
            assert!(bend < most, "{n} jerks by {bend} at {i}");
        }
    }
}

#[test]
fn each_kind_stands_on_the_ground_as_high_as_asked() {
    for kind in [
        "dragon", "wyvern", "dinosaur", "lizard", "alien", "troll", "spider", "serpent", "bird",
        "owl", "griffin",
    ] {
        let rt = new(json!({"kind":kind,"height":1.5,"horns":0,"spikes":0,"wings":0,"ears":0}));
        let v = run(
            &rt,
            json!([]),
            json!([{"kind":"inspect","nodes":["c_body"]}]),
        );
        let b = &v["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
        let (low, high) = (b["min"][1].as_f64(), b["max"][1].as_f64());
        let (Some(low), Some(high)) = (low, high) else {
            panic!("{kind}: {v}")
        };
        assert!(low.abs() < 0.03, "{kind} stands at {low}");
        assert!((high - 1.5).abs() < 0.05, "{kind} is {high} m high");
    }
}

#[test]
fn a_creature_is_put_together_as_asked() {
    let rt = new(
        json!({"kind":"troll","arms":4,"eyes":3,"horns":3,"tail":0.8,"wings":0.6,
        "color":"#8040a0","suit_color":[0.1,0.1,0.1],"limbs":[
        {"name":"trunk","on":"head","points":[[0,0,0.1,0.08],[0,-0.2,0.4,0.06],[0,-0.5,0.5,0.03]]},
        {"name":"feeler","on":"head","mirror":true,"points":[[0.05,0.1,0.1,0.03],[0.3,0.4,0,0.02]]}]}),
    );
    let at = &film(&rt, 0..1)[0];
    for j in [
        "c_hand_l",
        "c_palm_2_r",
        "c_tail_1",
        "c_wing_1_l",
        "c_trunk_1",
        "c_feeler_1_l",
    ] {
        assert!(at.contains_key(j), "{j}: {:?}", at.keys());
    }
    // One that hangs in the air is told of.
    let far = Runtime::new(Config::default());
    let v = run(
        &far,
        json!([{"op":"creature.create","id":"c","skin":"fur","limbs":[
        {"name":"tusk","points":[[0,2,0,0.03],[0,2.3,0,0.02]]}]}]),
        json!([]),
    );
    assert!(
        v["warnings"].to_string().contains("limb 'tusk' begins"),
        "{v}"
    );
    assert!(film(&far, 0..1)[0].contains_key("c_fur"));
    let rt = new(json!({"legs":6,"wings":1}));
    let at = &film(&rt, 0..1)[0];
    assert!(at.contains_key("c_leg_3_l") && !at.contains_key("c_leg_4_l"));
    // The same words make the same creature.
    let hash = |rt: &Runtime| run(rt, json!([]), json!([]))["scene_hash"].clone();
    assert_eq!(hash(&rt), hash(&new(json!({"legs":6,"wings":1}))));
}

#[test]
fn feet_of_many_legs_do_not_slide() {
    for (kind, legs) in [("spider", 8), ("dragon", 6)] {
        let rt = new(json!({"kind":kind,"legs":legs,"wings":0,"height":1}));
        let v = go(
            &rt,
            json!([{"kind":"walk","to":[[0,0,2],[1.5,0,3]]},{"kind":"stand","face":[1.5,0,-9]}]),
        );
        assert_eq!(v["ok"], true, "{v}");
        let note = v["notes"].to_string();
        let last: i64 = {
            let k = note.find("stand ").unwrap();
            let s: String = note[k..]
                .chars()
                .skip_while(|c| *c != '-')
                .skip(1)
                .collect();
            let n: String = s.chars().take_while(char::is_ascii_digit).collect();
            n.parse().unwrap()
        };
        let film = film(&rt, 0..=last);
        let mut least = 99;
        for w in film.windows(2) {
            let mut held = 0;
            for k in 1..=legs / 2 {
                for s in ["l", "r"] {
                    let t = format!("c_leg_{k}_tip_{s}");
                    let (a, b) = (w[0][&t], w[1][&t]);
                    assert!(a[1] > -0.01, "{t} is {} m in the ground", a[1]);
                    held += usize::from(far(a, b) < 2e-3);
                }
            }
            least = least.min(held);
        }
        assert!(least * 2 >= legs - 2, "{kind}: only {least} feet hold it");
        smooth(&film, &["c_hips", "c_head"], 0.03);
        let end = &film[film.len() - 1];
        let mid =
            |p: &str| (end[&format!("c_leg_1_{p}l")][0] + end[&format!("c_leg_1_{p}r")][0]) / 2.0;
        assert!(
            (mid("tip_") - 1.5).abs() < 0.15,
            "{kind} ends at {}",
            mid("tip_")
        );
    }
}

#[test]
fn a_snake_goes_where_its_neck_went() {
    let rt = new(json!({"kind":"serpent"}));
    let v = go(&rt, json!([{"kind":"walk","to":[[0,0,2],[2,0,4]]}]));
    assert_eq!(v["ok"], true, "{v}");
    let film = film(&rt, (0..=140).step_by(2));
    // The way of the third joint of its tail is that of the tenth, a while later.
    let way: Vec<[f64; 3]> = film.iter().map(|f| f["c_tail_12"]).collect();
    for f in &film[40..] {
        let q = f["c_tail_18"];
        let near = way.windows(2).map(|w| {
            let d: Vec<f64> = (0..3).map(|k| w[1][k] - w[0][k]).collect();
            let l: f64 = d.iter().map(|x| x * x).sum::<f64>().max(1e-12);
            let t = (0..3).map(|k| (q[k] - w[0][k]) * d[k]).sum::<f64>() / l;
            let t = t.clamp(0.0, 1.0);
            far(q, [0, 1, 2].map(|k| w[0][k] + d[k] * t))
        });
        let near = near.fold(f64::INFINITY, f64::min);
        let back = far(q, way[0]) < 0.6 || q[2] < way[0][2] + 0.1;
        assert!(near < 0.05 || back, "it cuts its corners by {near}");
    }
    smooth(&film, &["c_head", "c_hips", "c_tail_20"], 0.06);
}

#[test]
fn it_takes_off_flies_and_lands() {
    for (kind, legs) in [
        ("dragon", 4),
        ("wyvern", 2),
        ("spider", 8),
        ("serpent", 0),
        ("bird", 2),
        ("griffin", 4),
    ] {
        let rt = new(json!({"kind":kind,"wings":1.2,"height":2}));
        let built = film(&rt, 0..1).remove(0);
        let v = go(
            &rt,
            json!([{"kind":"walk","seconds":1},{"kind":"fly","to":[[3,4,12],[8,0,20]]},
                   {"kind":"stand","seconds":1}]),
        );
        assert_eq!(v["ok"], true, "{kind}: {v}");
        let note = v["notes"].to_string();
        let k = note.find("stand ").unwrap() + 6;
        let begin: String = note[k..].chars().take_while(char::is_ascii_digit).collect();
        let lands: i64 = begin.parse().unwrap();
        let film = film(&rt, 0..=lands + 20);
        let high = film.iter().map(|f| f["c_hips"][1]).fold(0.0, f64::max);
        assert!(high > 3.8 + built["c_hips"][1], "{kind} got up to {high}");
        let end = &film[film.len() - 1];
        let hips = built["c_hips"][1];
        assert!(
            (end["c_hips"][1] - hips).abs() < 0.12,
            "{kind}: {:?}",
            end["c_hips"]
        );
        assert!(
            far(end["c_hips"], [8.0, hips, 20.0]) < 2.2,
            "{kind}: {:?}",
            end["c_hips"]
        );
        // Its wings are as they were, and beat in between.
        let open = |f: &Spots| far(f["c_wing_tip_1_l"], f["c_wing_tip_1_r"]);
        assert!((open(end) - open(&built)).abs() < 0.05, "{kind}");
        let rel = |f: &Spots| f["c_wing_tip_1_l"][1] - f["c_wing_l"][1];
        let turns = film
            .windows(3)
            .filter(|w| rel(&w[1]) < rel(&w[0]) && rel(&w[1]) < rel(&w[2]))
            .count();
        assert!(
            (2..15).contains(&turns),
            "{kind} beats {turns} times ({legs} legs)"
        );
        smooth(&film, &["c_hips", "c_chest"], 0.035);
    }
}

#[test]
fn two_and_four_legs_walk_like_the_others() {
    for kind in ["alien", "troll", "dinosaur", "dragon", "wyvern", "lizard"] {
        let rt = new(json!({"kind":kind,"height":1.5}));
        let v = go(
            &rt,
            json!([{"kind":"walk","seconds":2},{"kind":"run","seconds":1.5}]),
        );
        assert_eq!(v["ok"], true, "{kind}: {v}");
        let film = film(&rt, (0..100).step_by(3));
        let (a, b) = (film[0]["c_hips"], film[33]["c_hips"]);
        assert!(b[2] - a[2] > 1.0, "{kind} went {}", b[2] - a[2]);
        assert!((b[1] - a[1]).abs() < 0.35 * a[1], "{kind}: {a:?} {b:?}");
    }
}

#[test]
fn on_hills_they_keep_to_the_ground() {
    for (kind, low) in [("spider", "tip_"), ("serpent", "tail_"), ("dragon", "")] {
        let rt = Runtime::new(Config::default());
        let steps = if kind == "dragon" {
            json!([{"kind":"fly","to":[[-2,6,10],[8,0,18]]},{"kind":"walk","seconds":1}])
        } else {
            json!([{"kind":"walk","to":[[-3,0,8],[-5,0,2]]}])
        };
        let v = run(
            &rt,
            json!([
            {"op":"mesh.terrain","id":"ground","kind":"hills","size":[90,90],"height":5,"seed":4},
            {"op":"node.create","id":"land","mesh":"ground"},
            {"op":"creature.create","id":"c","kind":kind,"height":1,"at":[2,0,6],"facing_deg":-90,"on":"land"},
            {"op":"character.move","character":"c","on":"land","steps":steps}]),
            json!([]),
        );
        assert_eq!(v["ok"], true, "{v}");
        assert!(
            v["warnings"].as_array().is_none_or(Vec::is_empty),
            "{kind}: {v}"
        );
        let spots = film(&rt, (0..=240).step_by(20));
        let names: Vec<&String> = spots[0]
            .keys()
            .filter(|n| !low.is_empty() && n.contains(low))
            .collect();
        let (mut at, mut high) = (Vec::new(), Vec::new());
        for f in &spots {
            for n in &names {
                at.push([f[*n][0], f[*n][2]]);
                high.push(f[*n][1]);
            }
        }
        if kind == "dragon" {
            let hips = spots[12]["c_hips"];
            at.push([hips[0], hips[2]]);
            high.push(hips[1] - spots[0]["c_hips"][1] + v_height(&rt, [2.0, 6.0]));
        }
        let v = run(
            &rt,
            json!([]),
            json!([{"kind":"inspect","heights":{"on":"land","at":at}}]),
        );
        let ground = v["outputs"][0]["inspect"]["heights"]
            .as_array()
            .unwrap_or_else(|| panic!("{v}"));
        for (g, h) in ground.iter().zip(&high) {
            let above = h - g.as_f64().unwrap();
            assert!(
                (-0.06..0.35).contains(&above),
                "{kind} is {above} m above the ground"
            );
        }
    }
}

/// The height of the land at a place.
fn v_height(rt: &Runtime, at: [f64; 2]) -> f64 {
    let v = run(
        rt,
        json!([]),
        json!([{"kind":"inspect","heights":{"on":"land","at":[at]}}]),
    );
    v["outputs"][0]["inspect"]["heights"][0].as_f64().unwrap()
}

/// The box round one part: lowest and highest corner.
fn span(rt: &Runtime, node: &str) -> [[f64; 3]; 2] {
    let v = run(rt, json!([]), json!([{"kind":"inspect","nodes":[node]}]));
    let b = &v["outputs"][0]["inspect"]["nodes"][0]["world_bounds"];
    ["min", "max"].map(|e| {
        [0, 1, 2].map(|k| {
            b[e][k]
                .as_f64()
                .unwrap_or_else(|| panic!("no bounds of {node}: {v}"))
        })
    })
}

#[test]
fn birds_wear_feathers_and_fold_their_wings() {
    for kind in ["bird", "owl", "griffin"] {
        let wide = |open: f64| {
            let rt = new(json!({"kind":kind,"height":1,"wings_open":open}));
            let [low, high] = span(&rt, "c_feathers");
            assert!(low[1] > -0.01, "{kind}'s feathers hang to {}", low[1]);
            assert!((low[0] + high[0]).abs() < 0.06, "{kind} is lopsided");
            high[0] - low[0]
        };
        let (shut, open) = (wide(0.0), wide(1.0));
        assert!(open > 3.0 * shut, "{kind}: {shut} m shut, {open} m open");
    }
    // Any creature can have them; without, there are none.
    let rt = new(json!({"kind":"dragon","wing_kind":"feathers"}));
    let at = &film(&rt, 0..1)[0];
    assert!(at.contains_key("c_feathers") && !at.contains_key("c_wings"));
    let at = &film(&new(json!({"kind":"dragon"})), 0..1)[0];
    assert!(!at.contains_key("c_feathers"));
    let at = &film(
        &new(json!({"kind":"bird","fur":0,"wings":0,"tail_feathers":0})),
        0..1,
    )[0];
    assert!(!at.contains_key("c_feathers"), "{:?}", at.keys());
}

#[test]
fn mistakes_are_named() {
    let rt = Runtime::new(Config::default());
    for (fields, path) in [
        (json!({"legs":3}), "legs"),
        (json!({"arms":3,"legs":2}), "arms"),
        (json!({"height":-1}), "height"),
        (json!({"eyes":40}), "eyes"),
        (json!({"wings":9}), "wings"),
        (json!({"kind":"bird","beak":9}), "beak"),
        (json!({"tail_feathers":-1}), "tail_feathers"),
        (
            json!({"limbs":[{"name":"x","on":"nose","points":[[0,1,0,0.1],[0,2,0,0.1]]}]}),
            "limbs/0/on",
        ),
        (
            json!({"limbs":[{"name":"x","on":"head","points":[[0,1,0,0.1]]}]}),
            "limbs/0/points",
        ),
    ] {
        let mut op = fields.clone();
        op["op"] = json!("creature.create");
        op["id"] = json!("c");
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{fields}");
        let at = v["error"]["path"].as_str().unwrap_or("");
        assert!(at.starts_with(&format!("/ops/0/{path}")), "{fields}: {v}");
    }
    let rt = new(json!({"kind":"troll"}));
    let v = go(&rt, json!([{"kind":"stand"},{"kind":"fly","to":[0,3,9]}]));
    assert_eq!(v["error"]["path"], "/ops/0/steps/1/kind", "{v}");
    let rt = new(json!({"kind":"spider"}));
    let v = go(&rt, json!([{"kind":"jump"}]));
    assert_eq!(v["error"]["path"], "/ops/0/steps/0/kind", "{v}");
    let rt = new(json!({"kind":"dragon"}));
    let v = go(
        &rt,
        json!([{"kind":"walk"},{"kind":"fly","to":[0,3,9]},{"kind":"walk","speed":900}]),
    );
    assert_eq!(v["error"]["path"], "/ops/0/steps/2/speed", "{v}");
}

#[test]
fn a_camera_goes_along_by_name_alone() {
    let rt = Runtime::new(Config::default());
    let keys = |follow: Value| {
        let v = run(
            &rt,
            json!([{"op":"mesh.box","id":"m"},{"op":"node.create","id":"n","mesh":"m"},
              {"op":"node.move","id":"n","path":[[0,0,0],[0,0,9]],"to":60},
              {"op":"camera.look_at","id":"cam","eye":[3,1,0],"target":[0,0,0]},
              {"op":"camera.move","camera":"cam","follow":follow},
              {"op":"node.delete","id":"n"},{"op":"mesh.delete","id":"m"}]),
            json!([]),
        );
        assert_eq!(v["ok"], true, "{v}");
        v["scene_hash"].clone()
    };
    // As long as it moves, which is until frame 60.
    assert_eq!(keys(json!("n")), keys(json!({"node":"n","to":60})));
    assert_ne!(keys(json!("n")), keys(json!({"node":"n","to":30})));
    let op = json!({"op":"camera.move","camera":"cam","follow":"nobody"});
    let v = run(&rt, json!([op]), json!([]));
    assert_eq!(v["error"]["path"], "/ops/0/follow/node", "{v}");
}
