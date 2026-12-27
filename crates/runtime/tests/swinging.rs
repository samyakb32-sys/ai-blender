//! `joints.swing`: chains that lag behind, swing on and come to rest; people's hair by itself.

use engine3d_runtime::{Config, Runtime};
use glam::{DQuat, DVec3};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn good(rt: &Runtime, ops: Value) -> Value {
    let v = run(rt, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    v
}

type Spot = (DVec3, DQuat);

fn film(rt: &Runtime, ids: &[&str], frames: std::ops::RangeInclusive<i64>) -> Vec<Vec<Spot>> {
    let looks: Vec<Value> = frames
        .map(|f| json!({"kind":"inspect","nodes":ids,"frame":f}))
        .collect();
    let v = run(rt, json!([]), json!(looks));
    assert_eq!(v["ok"], true, "{v}");
    let of = |o: &Value, j: &&str| {
        let nodes = o["inspect"]["nodes"].as_array().unwrap();
        let n = nodes.iter().find(|n| n["id"] == **j).unwrap();
        let at = |k: &str, i: usize| n[k][i].as_f64().unwrap();
        let t = [0, 1, 2].map(|i| at("world_translation", i));
        let q = [0, 1, 2, 3].map(|i| at("world_rotation", i));
        (DVec3::from_array(t), DQuat::from_array(q))
    };
    let all = v["outputs"].as_array().unwrap();
    all.iter()
        .map(|o| ids.iter().map(|j| of(o, j)).collect())
        .collect()
}

/// A hook that goes a metre along X in half a second, and three links on it, each `step` further.
fn chain(step: [f64; 3]) -> Vec<Value> {
    vec![
        json!({"op":"node.create","id":"hook","translation":[0,2,0]}),
        json!({"op":"node.create","id":"a","parent":"hook"}),
        json!({"op":"node.create","id":"b","parent":"a","translation":step}),
        json!({"op":"node.create","id":"c","parent":"b","translation":step}),
        json!({"op":"node.create","id":"d","parent":"c","translation":step}),
        json!({"op":"track.set","node":"hook","path":"translation",
            "keys":[[0,[0,2,0]],[15,[1,2,0]]]}),
    ]
}

#[test]
fn lags_behind_and_comes_to_rest() {
    let rt = Runtime::new(Config::default());
    let mut ops = chain([0.0, -0.2, 0.0]);
    ops.push(json!({"op":"joints.swing","nodes":["a"],"to":200}));
    let v = good(&rt, json!(ops));
    assert_eq!(v["warnings"], json!([]));
    let f = film(&rt, &["hook", "b", "c", "d"], 0..=200);
    for (k, f) in f.iter().enumerate() {
        for w in f.windows(2) {
            assert!((w[0].0.distance(w[1].0) - 0.2).abs() < 1e-3, "{k}");
        }
    }
    let ahead = |k: usize| f[k][3].0.x - f[k][0].0.x;
    assert!(ahead(0).abs() < 1e-3);
    assert!(ahead(8) < -0.1, "{}", ahead(8));
    // It swings past once the hook has stopped, then hangs still.
    let most = (15..60).map(ahead).fold(f64::MIN, f64::max);
    assert!(most > 0.05, "{most}");
    assert!(ahead(200).abs() < 2e-3, "{}", ahead(200));
    assert!((f[200][3].0.y - 1.4).abs() < 1e-3);
}

#[test]
fn a_pendulum_keeps_its_time() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"node.create","id":"hook","translation":[0,2,0]},
            {"op":"node.create","id":"a","parent":"hook"},
            {"op":"node.create","id":"b","parent":"a","translation":[0,-1,0]},
            {"op":"track.set","node":"hook","path":"translation",
                "keys":[[0,[0,2,0]],[4,[0.2,2,0]]]},
            {"op":"joints.swing","nodes":["a"],"to":240,"stiffness":0,"damping":0,"gravity":1}
        ]),
    );
    let f = film(&rt, &["hook", "b"], 5..=240);
    let x: Vec<f64> = f.iter().map(|f| f[1].0.x - f[0].0.x).collect();
    let up = |k: &usize| x[*k] <= 0.0 && x[k + 1] > 0.0;
    let at: Vec<usize> = (0..x.len() - 1).filter(up).collect();
    // A metre long: 2.006 s there and back.
    let time = (at[2] - at[0]) as f64 / 30.0 / 2.0;
    assert!((time - 2.006).abs() < 0.05, "{time} {at:?}");
}

#[test]
fn gravity_and_wind() {
    let rt = Runtime::new(Config::default());
    let mut ops = chain([0.0, 0.0, 0.2]);
    ops.push(
        json!({"op":"joints.swing","nodes":["a"],"gravity":1,"stiffness":0.05,"limit_deg":180}),
    );
    good(&rt, json!(ops));
    let f = film(&rt, &["hook", "d"], 0..=0);
    let d = f[0][1].0 - f[0][0].0;
    assert!(d.y < -0.45, "{d}");
    // Without `gravity` it keeps its shape; the wind takes it along, more or less with the gusts.
    let rt = Runtime::new(Config::default());
    let mut ops = chain([0.0, -0.2, 0.0]);
    ops.pop();
    ops.push(json!({"op":"joints.swing","nodes":["a"],"wind":[0,0,8],"to":60}));
    let v = good(&rt, json!(ops));
    assert_eq!(v["warnings"], json!([]));
    let f = film(&rt, &["d"], 0..=60);
    let z: Vec<f64> = f.iter().map(|f| f[0].0.z).collect();
    let (lo, hi) = z
        .iter()
        .fold((f64::MAX, f64::MIN), |a, v| (a.0.min(*v), a.1.max(*v)));
    assert!(lo > 0.05 && hi - lo > 0.02, "{lo} {hi}");
}

#[test]
fn hair_goes_along_by_itself() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"character.create","id":"mia","sex":"female","hair":"long","seed":3,"top":"tshirt"},
            {"op":"character.create","id":"ann","sex":"female","hair":"ponytail","seed":4,"at":[2,0,0]},
        ]),
    );
    let ids = [
        "mia_head",
        "mia_hair_4_1",
        "mia_hair_4_3",
        "ann_head",
        "ann_hair_1_4",
    ];
    let seen = |f: &[Spot], head: usize, k: usize| f[head].1.inverse() * (f[k].0 - f[head].0);
    let before = film(&rt, &ids, 0..=0).remove(0);
    let steps = json!([{"kind":"stand","seconds":1},{"kind":"run","to":[0,0,4]},{"kind":"stand","seconds":4}]);
    let v = good(
        &rt,
        json!([
            {"op":"character.move","character":"mia","steps":steps},
            {"op":"character.move","character":"ann","steps":[{"kind":"stand","seconds":1},{"kind":"jump"},{"kind":"stand","seconds":4}]}
        ]),
    );
    assert_eq!(v["warnings"], json!([]));
    let f = film(&rt, &ids, 0..=190);
    // Standing, it hangs as it was made.
    let same = seen(&f[5], 0, 2).distance(seen(&before, 0, 2));
    assert!(same < 0.03, "{same}");
    let most = |head: usize, k: usize| {
        let d = |f: &Vec<Spot>| seen(f, head, k).distance(seen(&before, head, k));
        f.iter().map(d).fold(0.0, f64::max)
    };
    assert!(most(0, 2) > 0.05, "{}", most(0, 2));
    assert!(most(3, 4) > 0.08, "{}", most(3, 4));
    // Where it grows from stays on the head.
    assert!(most(0, 1) < 1e-3);
    // Done twice it is the same.
    good(&rt, json!([{"op":"joints.swing","character":"mia"}]));
    let again = film(&rt, &ids, 60..=60).remove(0);
    assert!(again[2].0.distance(f[60][2].0) < 1e-3);
}

#[test]
fn skirts_go_along_and_keep_the_legs_in() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"character.create","id":"mia","sex":"female","hair":"buzz","height":1.58,"seed":3,"top":"dress"},
            {"op":"character.create","id":"ann","sex":"female","hair":"buzz","height":1.58,"seed":4,"at":[3,0,0],"bottom":"long_skirt"},
        ]),
    );
    for (who, long) in [("mia", 2), ("ann", 4)] {
        let x = if who == "mia" { 0.0 } else { 3.0 };
        let mut ids: Vec<String> = [
            "hips", "hip_l", "knee_l", "foot_l", "hip_r", "knee_r", "foot_r",
        ]
        .iter()
        .map(|n| format!("{who}_{n}"))
        .collect();
        let chain = |c: usize, j: usize| format!("{who}_skirt_{c}_{j}");
        for c in 1..=12 {
            ids.extend((1..=long).map(|j| chain(c, j)));
        }
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let before = film(&rt, &ids, 0..=0).remove(0);
        good(
            &rt,
            json!([{"op":"character.move","character":who,"steps":[
                {"kind":"run","to":[x,0,3]},{"kind":"walk","to":[x + 1.0,0,2]},{"kind":"stand","seconds":3},
                {"kind":"sit","seat":[x + 1.0,0.45,1.6],"seconds":3}]}]),
        );
        let f = film(&rt, &ids, 0..=330);
        let last = 7 + long - 1;
        let own = |f: &[Spot], k: usize| f[0].1.inverse() * (f[k].0 - f[0].0);
        let away = |f: &[Spot]| own(f, last).distance(own(&before, last));
        let most = f.iter().map(|f| away(f)).fold(0.0, f64::max);
        assert!(most > 0.1, "{who} {most}");
        // Never within a leg, below where the chains begin.
        let within = |f: &[Spot]| {
            let mut near = f64::MAX;
            for (a, b) in [(1, 2), (2, 3), (4, 5), (5, 6)] {
                let (a, d) = (f[a].0, f[b].0 - f[a].0);
                for (_, q) in f[7..].iter().enumerate().filter(|q| q.0 % long > 0) {
                    let q = q.0;
                    let t = ((q - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
                    near = near.min(q.distance(a + d * t));
                }
            }
            near
        };
        let least = f.iter().map(|f| within(f)).fold(f64::MAX, f64::min);
        assert!(least > 0.045, "{who} {least} {}", within(&before));
        // Upright and long at rest it hangs as made; on a chair the front lies on the lap.
        let (k, calm) = (150..260)
            .map(|k| (k, away(&f[k])))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert!(calm < 0.03, "{who} {k} {calm}");
        let lap = f[320][last].0.y - f[320][0].0.y;
        assert!(lap > own(&before, last).y + 0.1, "{who} {lap}");
    }
    // Again, and with wind.
    let ids = ["ann_skirt_4_4", "ann_hips"];
    let calm = film(&rt, &ids, 200..=200).remove(0);
    good(&rt, json!([{"op":"joints.swing","character":"ann"}]));
    let again = film(&rt, &ids, 200..=200).remove(0);
    assert!(again[0].0.distance(calm[0].0) < 1e-3);
    good(
        &rt,
        json!([{"op":"joints.swing","character":"ann","wind":[8,0,0]}]),
    );
    let wind = film(&rt, &ids, 200..=200).remove(0);
    assert!(
        wind[0].0.x > calm[0].0.x + 0.05,
        "{} {}",
        wind[0].0,
        calm[0].0
    );
}

#[test]
fn mistakes_are_named() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([{"op":"character.create","id":"leo","hair":"buzz","seed":1},{"op":"node.create","id":"a"}]),
    );
    for (op, path) in [
        (json!({}), "/ops/0/nodes"),
        (json!({"nodes":[]}), "/ops/0/nodes"),
        (json!({"nodes":["a"],"character":"leo"}), "/ops/0/nodes"),
        (json!({"nodes":["a","none"]}), "/ops/0/nodes/1"),
        (json!({"character":"leo"}), "/ops/0/character"),
        (json!({"nodes":["a"],"stiffness":2}), "/ops/0/stiffness"),
        (json!({"nodes":["a"],"wind":[1e9,0,0]}), "/ops/0/wind"),
        (json!({"nodes":["a"],"from":10,"to":5}), "/ops/0/to"),
        (json!({"nodes":["a"],"to":900000}), "/ops/0/to"),
        (json!({"nodes":["a"],"from":9000000}), "/ops/0/from"),
    ] {
        let mut full = json!({"op":"joints.swing"});
        for (k, v) in op.as_object().unwrap() {
            full[k] = v.clone();
        }
        let v = run(&rt, json!([full]), json!([]));
        assert_eq!(v["error"]["path"], path, "{v}");
    }
    let v = good(&rt, json!([{"op":"joints.swing","nodes":["a"]}]));
    assert!(v["warnings"][0].as_str().unwrap().contains("hangs still"));
}
