//! Questions as an agent asks them: about cameras and lights by name, and whether letters stand.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value, output: Value) -> Value {
    let v = json!({"version":1,"scene":"s","ops":ops,"outputs":[output]});
    let v = serde_json::to_value(rt.apply_value(v)).unwrap();
    assert!(v["error"].is_null(), "{v}");
    v["outputs"][0].clone()
}

#[test]
fn cameras_and_lights_are_asked_about_by_name() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"node.create","id":"box","mesh":"b","translation":[0,0.5,0]},
        {"op":"light.sun","id":"sun","elevation_deg":40},
        {"op":"camera.look_at","id":"cam_a","eye":[0,1,5],"target":[0,0,0]},
        {"op":"camera.look_at","id":"cam_b","eye":[5,1,0],"target":[0,0,0]},
        {"op":"camera.move","camera":"cam_a","linear":true,"keys":[
            {"frame":0,"eye":[0,1,5],"target":[0,0,0]},{"frame":10,"eye":[2,1,5],"target":[0,0,0]}]}]);
    let ids = |v: &Value, list: &str| -> Vec<String> {
        let all = v["inspect"][list].as_array().cloned().unwrap_or_default();
        let id = |c: &Value| c["id"].as_str().unwrap().to_owned();
        all.iter().map(id).collect()
    };
    let v = ask(
        &rt,
        ops,
        json!({"kind":"inspect","nodes":["cam_a"],"frame":10}),
    );
    assert_eq!(ids(&v, "cameras"), ["cam_a"], "{v}");
    assert_eq!(v["inspect"]["cameras"][0]["eye"], json!([2.0, 1.0, 5.0]));
    assert!(ids(&v, "nodes").is_empty() && ids(&v, "lights").is_empty());
    let v = ask(
        &rt,
        json!([]),
        json!({"kind":"inspect","nodes":["box","cam_*","sun"]}),
    );
    assert_eq!(ids(&v, "cameras"), ["cam_a", "cam_b"]);
    assert_eq!(
        (ids(&v, "nodes"), ids(&v, "lights")),
        (vec!["box".into()], vec!["sun".into()])
    );
    // Only nodes as before, and what is nothing is still refused.
    let v = ask(&rt, json!([]), json!({"kind":"inspect","nodes":["box"]}));
    assert!(ids(&v, "cameras").is_empty() && ids(&v, "lights").is_empty());
    let v = ask(
        &rt,
        json!([]),
        json!({"kind":"inspect","nodes":["cam_a","cup"]}),
    );
    assert_eq!(v["error"]["code"], json!("UNKNOWN_NODE"), "{v}");
}

#[test]
fn round_letters_may_reach_a_little_below_their_line() {
    let rt = Runtime::new(Config::default());
    let sunk = |ops: Value| -> usize {
        let v = ask(&rt, ops, json!({"kind":"check"}));
        let all = v["check"]["issues"].as_array().unwrap();
        let below = |i: &&Value| i["code"] == json!("BELOW_FLOOR");
        all.iter().filter(below).count()
    };
    let ops = json!([
        {"op":"mesh.text","id":"w","text":"SOGO","size":1.0,"depth":0.2},
        {"op":"node.create","id":"word","mesh":"w","translation":[0,0.5,0]}]);
    assert_eq!(sunk(ops), 0);
    // Half sunk they are told all the same, and so is anything else.
    let down = json!([{"op":"node.update","id":"word","translation":[0,0.3,0]}]);
    assert_eq!(sunk(down), 1);
    let ball = json!([
        {"op":"node.update","id":"word","translation":[0,0.5,0]},
        {"op":"mesh.sphere","id":"b","radius":0.5},
        {"op":"node.create","id":"ball","mesh":"b","translation":[5,0.49,0]}]);
    assert_eq!(sunk(ball), 1);
}
