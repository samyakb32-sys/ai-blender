//! `city.create` through whole requests.

use std::collections::BTreeMap;

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

/// From street to street along x, by default.
const STEP: f64 = 107.0;

type Spot = ([f64; 3], [f64; 4]);
type Nodes = BTreeMap<String, Spot>;

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn new(mut fields: Value) -> (Runtime, Value) {
    let rt = Runtime::new(Config::default());
    fields["op"] = json!("city.create");
    fields["id"] = json!("c");
    let v = run(&rt, json!([fields]), json!([]));
    assert_eq!(v["ok"], true, "{fields}: {v}");
    (rt, v)
}

/// Where everything is and how it is turned.
fn at(rt: &Runtime, frame: i64) -> Nodes {
    let v = run(rt, json!([]), json!([{"kind":"inspect","frame":frame}]));
    let of = |n: &Value| {
        let get = |f: &str, k: usize| n[f][k].as_f64().unwrap();
        let spot = [0, 1, 2].map(|k| get("world_translation", k));
        let turn = [0, 1, 2, 3].map(|k| get("world_rotation", k));
        (n["id"].as_str().unwrap().to_owned(), (spot, turn))
    };
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    nodes.iter().map(of).collect()
}

/// Those called `c_WHAT_NUMBER`.
fn those<'a>(all: &'a Nodes, what: &str) -> Vec<(&'a str, &'a Spot)> {
    let own = format!("c_{what}_");
    all.iter()
        .filter(|(id, _)| (id.strip_prefix(&own)).is_some_and(|n| n.parse::<u32>().is_ok()))
        .map(|(id, n)| (id.as_str(), n))
        .collect()
}

fn far(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

/// Where the own +Z of something points.
fn ahead(q: &[f64; 4]) -> [f64; 2] {
    let [x, y, z, w] = *q;
    [2.0 * (x * z + w * y), 1.0 - 2.0 * (x * x + y * y)]
}

#[test]
fn cars_drive_on_their_side_and_keep_apart() {
    for (side, sign) in [("right", 1.0), ("left", -1.0)] {
        let ask = json!({"blocks":[2,2],"drive_on":side,"cars":24,"to":90,"seed":5});
        let (rt, v) = new(ask);
        assert!(
            v["notes"][0].as_str().unwrap().contains("cars drive"),
            "{v}"
        );
        let film: Vec<Nodes> = (0..=90).step_by(15).map(|f| at(&rt, f)).collect();
        let count = those(&film[0], "car").len();
        assert!(count >= 18, "{count} cars");
        let mut moved = 0;
        for (id, (from, _)) in those(&film[0], "car") {
            let gone = far(from, &film[6][id].0);
            // Not beyond 60 km/h.
            assert!(gone < 50.0, "{id} went {gone} m");
            moved += usize::from(gone > 3.0);
            // Its wheels turn as it goes.
            let wheel = format!("{id}_wheel_rl");
            let turned = (0..6).any(|i| film[i][&wheel].1 != film[i + 1][&wheel].1);
            assert!(
                turned || gone < 0.5,
                "{wheel} stands still, {id} went {gone} m"
            );
        }
        assert!(moved * 2 > count, "only {moved} of {count} move");
        for now in &film {
            let all: Vec<_> = (those(now, "car").into_iter())
                .chain(those(now, "parked"))
                .collect();
            for (i, (a, (p, _))) in all.iter().enumerate() {
                for (b, (q, _)) in &all[i + 1..] {
                    // Side by side they are 1.9 m wide.
                    assert!(far(p, q) > 1.95, "{a} and {b} meet");
                }
            }
            // On a stretch along z (streets at -107, 0 and 107) the middle of the
            // road is on the other side of the car.
            for (id, (p, q)) in those(now, "car") {
                let d = ahead(q);
                if d[1].abs() < 0.999 || p[1].abs() > 1e-6 {
                    continue;
                }
                let street = [-1.0, 0.0, 1.0]
                    .map(|k| k * STEP)
                    .into_iter()
                    .min_by(|a, b| (a - p[0]).abs().total_cmp(&(b - p[0]).abs()))
                    .unwrap();
                // Someone who looks along +z has their right at -x.
                let off = (p[0] - street) * -d[1] * sign;
                assert!(
                    (off - 1.65).abs() < 0.3,
                    "{id} drives {off} m off the middle"
                );
            }
        }
    }
}

#[test]
fn nothing_stands_on_the_road_and_styles_differ() {
    let mut tallest = Vec::new();
    for style in ["downtown", "town", "suburb"] {
        let ask = json!({"blocks":[2,1],"style":style,"cars":0,"to":0,"seed":3});
        let (rt, v) = new(ask);
        let note = v["notes"][0].as_str().unwrap();
        let after = |what: &str| -> Vec<f64> {
            let rest = &note[note.find(what).unwrap() + what.len()..];
            rest.split([',', ' '])
                .filter(|w| !w.is_empty())
                .map_while(|w| w.parse().ok())
                .collect()
        };
        let (xs, zs) = (after("along z at x "), after("along x at z "));
        assert_eq!((xs.len(), zs.len()), (3, 2), "{note}");
        tallest.push(after("tallest ")[0]);
        let all = at(&rt, 0);
        for what in ["building", "tree", "bench", "lamp"] {
            let list = those(&all, what);
            assert!(!list.is_empty() || what == "bench", "{style}: no {what}");
            for (id, (p, _)) in list {
                let near = |v: &[f64], x: f64| v.iter().any(|s| (s - x).abs() < 5.5);
                assert!(
                    !near(&xs, p[0]) && !near(&zs, p[2]),
                    "{style}: {id} at {p:?}"
                );
            }
        }
    }
    assert!(
        tallest[0] > 2.0 * tallest[1] && tallest[1] > tallest[2],
        "{tallest:?}"
    );
}

#[test]
fn people_walk_from_the_first_frame_and_lamps_are_lit() {
    let (rt, v) = new(json!({"blocks":[1,1],"people":7,"cars":3,"to":60,"lit":true}));
    assert_eq!(v["created"], json!(["c"]), "the note tells of the rest");
    let (a, b, c) = (at(&rt, 0), at(&rt, 1), at(&rt, 60));
    for n in 1..=7 {
        let hips = format!("c_person_{n}_hips");
        let first = far(&a[&hips].0, &b[&hips].0) * 30.0;
        assert!(
            (0.6..2.2).contains(&first),
            "{hips} sets off at {first} m/s"
        );
        let gone = far(&a[&hips].0, &c[&hips].0);
        assert!((1.2..3.2).contains(&gone), "{hips} went {gone} m");
    }
    let v = run(&rt, json!([]), json!([{"kind":"inspect"}]));
    let lights = v["outputs"][0]["inspect"]["counts"]["lights"].as_u64();
    assert_eq!(lights, Some(those(&a, "lamp").len() as u64));
    // One step takes it all back.
    let v = run(
        &rt,
        json!([{"op":"history.undo"}]),
        json!([{"kind":"inspect"}]),
    );
    let counts = &v["outputs"][0]["inspect"]["counts"];
    for k in ["nodes", "meshes", "materials", "lights", "skins", "tracks"] {
        assert_eq!(counts[k], 0, "{k} left over");
    }
}

#[test]
fn the_same_city_every_time_and_another_for_another_seed() {
    let hash = |seed: u64| {
        let (_, v) = new(json!({"blocks":[1,2],"seed":seed,"to":30}));
        v["scene_hash"].as_str().unwrap().to_owned()
    };
    assert_eq!(hash(1), hash(1));
    assert_ne!(hash(1), hash(2));
}

#[test]
fn says_what_is_wrong() {
    let rt = Runtime::new(Config::default());
    for (field, value) in [
        ("blocks", json!([0, 3])),
        ("blocks", json!([3, 9])),
        ("block_size", json!([20, 60])),
        ("floors", json!(0)),
        ("floors", json!(61)),
        ("parks", json!(10)),
        ("cars", json!(201)),
        ("people", json!(61)),
        ("to", json!(-1)),
        ("facing_deg", json!(1e9)),
    ] {
        let mut op = json!({"op":"city.create","id":"c"});
        op[field] = value;
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(v["error"]["code"], "INVALID_VALUE", "{field}: {v}");
        let path = v["error"]["path"].as_str().unwrap();
        assert!(path.starts_with(&format!("/ops/0/{field}")), "{path}");
    }
}
