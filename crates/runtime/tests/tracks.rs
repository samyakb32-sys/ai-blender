//! `ground.tracks`: footprints, furrows and wet prints.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn apply(rt: &mut Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn fine(r: Value) -> Value {
    assert!(r["error"].is_null(), "{}", r["error"]);
    r
}

fn heights(rt: &mut Runtime, on: &str, frame: i64, at: Value) -> Vec<Option<f64>> {
    let o = json!([{"kind":"inspect","frame":frame,"heights":{"on":on,"at":at}}]);
    let r = fine(apply(rt, json!([]), o));
    serde_json::from_value(r["outputs"][0]["inspect"]["heights"].clone()).unwrap()
}

/// A box that slides along a floor at frames 10 to 40, and lifts off.
fn sled(y: f64) -> Value {
    json!([
        {"op":"mesh.plane","id":"p","size":[6,6]},
        {"op":"node.create","id":"floor","mesh":"p"},
        {"op":"mesh.box","id":"b","size":[0.4,0.4,0.4]},
        {"op":"node.create","id":"sled","mesh":"b","translation":[-1.5,y,0]},
        {"op":"track.set","node":"sled","path":"translation","keys":[
            [0,[-1.5,y + 1.0,0]],[10,[-1.5,y,0]],[40,[1.5,y,0]],[45,[1.5,y + 1.0,0]]]}
    ])
}

#[test]
fn a_sled_leaves_a_furrow_behind_it() {
    let mut rt = Runtime::new(Config::default());
    fine(apply(&mut rt, sled(0.2), json!([])));
    let made = fine(apply(
        &mut rt,
        json!([{"op":"ground.tracks","id":"snow","on":"floor","by":"sled","kind":"snow","depth":0.1}]),
        json!([]),
    ));
    assert!(made.to_string().contains("to 45"), "{made}");
    let at = json!([[-1.5, 0], [1.0, 0], [0, 2], [0, 0.24]]);
    let close = |h: Option<f64>, y: f64| assert!((h.unwrap() - y).abs() < 0.004, "{h:?} {y}");
    // Nothing yet: it lies all over.
    for h in heights(&mut rt, "floor", 5, at.clone()) {
        close(h, 0.1);
    }
    // Half way: down to the firm ground behind, untouched ahead.
    let h = heights(&mut rt, "floor", 25, at.clone());
    close(h[0], 0.0);
    close(h[1], 0.1);
    let h = heights(&mut rt, "floor", 60, at);
    close(h[0], 0.0);
    close(h[1], 0.0);
    close(h[2], 0.1);
    assert!(h[3].unwrap() > 0.103, "pushed up beside: {h:?}");
}

#[test]
fn wet_prints_come_up_where_it_touched() {
    let mut rt = Runtime::new(Config::default());
    fine(apply(&mut rt, sled(0.2), json!([])));
    fine(apply(
        &mut rt,
        json!([{"op":"ground.tracks","id":"wet","on":"floor","by":"sled","kind":"wet","fine":0.03}]),
        json!([]),
    ));
    let at = json!([[-1.5, 0], [1.0, 0], [0, 1]]);
    let h = heights(&mut rt, "wet", 25, at.clone());
    assert!(h[0].unwrap() > 0.0 && h[1].unwrap() < 0.0, "{h:?}");
    assert_eq!(h[2], None);
    let h = heights(&mut rt, "wet", 50, at.clone());
    assert!(h[0].unwrap() > 0.0 && h[1].unwrap() > 0.0, "{h:?}");
    // The floor is as it was.
    assert_eq!(heights(&mut rt, "floor", 50, at)[0], Some(0.0));
}

#[test]
fn feet_leave_separate_prints_on_a_slope() {
    let mut rt = Runtime::new(Config::default());
    fine(apply(
        &mut rt,
        json!([
            {"op":"mesh.plane","id":"p","size":[8,8]},
            {"op":"node.create","id":"hill","mesh":"p","rotation_euler_deg":[-8,0,0]},
            {"op":"character.create","id":"tom","at":[0,0,-1.5]},
            {"op":"character.move","character":"tom","on":"hill","steps":[{"kind":"walk","to":[0,0,1.5]}]},
            {"op":"ground.tracks","id":"snow","on":"hill","by":"tom","kind":"snow"}
        ]),
        json!([]),
    ));
    // Along each foot's way some of it is down and some is not.
    let at: Vec<[f64; 2]> = (0..60)
        .flat_map(|k| (0..12).map(move |i| [f64::from(i) * 0.03 - 0.18, f64::from(k) * 0.04 - 1.2]))
        .collect();
    let before: Vec<f64> = at
        .iter()
        .map(|q| (8f64).to_radians().tan() * q[1])
        .collect();
    let after = heights(&mut rt, "hill", 300, json!(at));
    let off: Vec<f64> = after
        .iter()
        .zip(&before)
        .map(|(h, b)| h.unwrap() - b)
        .collect();
    let down = off.iter().filter(|o| **o < 0.02).count();
    assert!(
        off.iter().all(|o| (-0.01..0.16).contains(o)),
        "{:?} {:?}",
        off.iter().cloned().fold(9.0, f64::min),
        off.iter().cloned().fold(-9.0, f64::max)
    );
    assert!((40..400).contains(&down), "{down} of {}", off.len());
    let rows = off.chunks(12).map(|r| r.iter().any(|o| *o < 0.02));
    let rows: Vec<bool> = rows.collect();
    let steps = rows.windows(2).filter(|w| !w[0] && w[1]).count();
    assert!(steps >= 1 || down < 300, "{rows:?}");
}

#[test]
fn what_cannot_be_is_said() {
    let mut rt = Runtime::new(Config::default());
    fine(apply(&mut rt, sled(0.9), json!([])));
    let base = json!({"op":"ground.tracks","id":"t","on":"floor","by":"sled","kind":"snow"});
    for (with, says) in [
        (json!({}), "touches"),
        (json!({"depth":9}), "0.002 to 2"),
        (json!({"kind":"wet","depth":0.1}), "depth is for"),
        (json!({"by":"floor"}), "the ground itself"),
        (json!({"fine":0.0001}), "0.002 to 1"),
        (json!({"on":"nobody"}), "nobody"),
        (json!({"to":-5}), "frames after"),
    ] {
        let mut op = base.clone();
        for (k, v) in with.as_object().unwrap() {
            op[k] = v.clone();
        }
        let r = apply(&mut rt, json!([op]), json!([]));
        let m = r["error"]["message"].as_str().unwrap_or("no error");
        assert!(m.contains(says), "{with}: {m}");
    }
}
