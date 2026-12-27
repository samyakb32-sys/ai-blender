//! Brushes on meshes and on what wears them: bodies keep their joints, faces their shapes.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version": 1, "scene": "s", "ops": ops, "outputs": outputs}));
    serde_json::to_value(&r).unwrap()
}

fn refused(rt: &Runtime, op: Value) -> (String, String) {
    let r = run(rt, json!([op]), json!([]));
    let text = |k: &str| r["error"][k].as_str().unwrap_or("nothing").to_owned();
    (text("path"), text("message"))
}

/// World bounds of a node at a frame.
fn bounds(rt: &Runtime, node: &str, frame: i64) -> [[f64; 3]; 2] {
    let r = run(
        rt,
        json!([]),
        json!([{"kind": "inspect", "nodes": [node], "frame": frame}]),
    );
    let all = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let one = all.iter().find(|n| n["id"] == node).unwrap();
    let b = &one["world_bounds"];
    ["min", "max"].map(|k| [0, 1, 2].map(|i| b[k][i].as_f64().unwrap()))
}

#[test]
fn a_dragon_walks_on_with_scales() {
    let walk = json!([
        {"op": "creature.create", "id": "smok", "kind": "dragon"},
        {"op": "character.move", "character": "smok", "steps": [{"kind": "walk", "seconds": 2}]}
    ]);
    let scales = json!([{"op": "mesh.modify", "id": "scaly", "node": "smok_body", "steps": [
        {"kind": "brush", "brush": "scales", "grain": 0.12, "height": 0.01}]}]);
    let rt = Runtime::new(Config::default());
    let r = run(&rt, walk, json!([]));
    assert_eq!(r["ok"], true, "{r}");
    let plain = [0, 40].map(|f| bounds(&rt, "smok_body", f));
    let r = run(&rt, scales, json!([{"kind": "inspect"}]));
    assert_eq!(r["ok"], true, "{r}");
    let scaly = [0, 40].map(|f| bounds(&rt, "smok_body", f));
    assert_ne!(plain[0], plain[1]);
    // Its long toes stay above the ground.
    for f in (0..60).step_by(6) {
        let low = bounds(&rt, "smok_body", f)[0][1];
        assert!(low > -0.03, "frame {f}: {low}");
    }
    for (a, b) in plain.iter().zip(&scaly) {
        for (a, b) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!((a - b).abs() < 0.03, "{plain:?} against {scaly:?}");
        }
    }
}

#[test]
fn shapes_and_colours_go_along() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op": "mesh.sphere", "id": "ball", "radius": 0.5},
        {"op": "mesh.sphere", "id": "tall", "radius": 0.5},
        {"op": "mesh.modify", "id": "taller", "source": "tall", "steps": [
            {"kind": "move", "by": "vec3(0, p.y, 0)"}]},
        {"op": "mesh.shapes", "id": "soft", "source": "ball", "shapes": {"tall": "taller"}},
        {"op": "node.create", "id": "thing", "mesh": "soft"},
        {"op": "mesh.modify", "id": "warty", "node": "thing", "steps": [
            {"kind": "brush", "brush": "inflate", "points": [[0.35, 0, 0.35]], "size": 0.1, "mirror": "x"},
            {"kind": "decimate", "ratio": 0.8}]},
        {"op": "shape.set", "node": "thing", "weights": {"tall": 1}}
    ]);
    let r = run(&rt, ops, json!([]));
    assert_eq!(r["ok"], true, "{r}");
    let b = bounds(&rt, "thing", 0);
    assert!(
        (b[1][1] - 1.0).abs() < 0.03 && (b[1][0] - 0.5).abs() < 0.03,
        "{b:?}"
    );
}

#[test]
fn says_what_a_brush_needs() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op": "mesh.sphere", "id": "ball", "radius": 0.5},
        {"op": "node.create", "id": "empty"}
    ]);
    assert_eq!(run(&rt, ops, json!([]))["ok"], true);
    let with = |start: Value, step: Value| {
        let mut op = json!({"op": "mesh.modify", "id": "m", "steps": [step]});
        for (k, v) in start.as_object().unwrap() {
            op[k] = v.clone();
        }
        refused(&rt, op)
    };
    let ball = json!({"source": "ball"});
    let smooth = json!({"kind": "brush", "brush": "smooth"});
    for (start, step, path, text) in [
        (json!({}), smooth.clone(), "/ops/0/source", "or the `node`"),
        (
            json!({"source": "ball", "node": "empty"}),
            smooth.clone(),
            "/ops/0/source",
            "or the `node`",
        ),
        (
            json!({"node": "empty"}),
            smooth,
            "/ops/0/node",
            "shows no mesh",
        ),
        (
            ball.clone(),
            json!({"kind": "brush", "brush": "clay"}),
            "/ops/0/steps/0/points",
            "needs a stroke",
        ),
        (
            ball.clone(),
            json!({"kind": "brush", "brush": "clay", "points": [[[0, 0, 0.5]], [[0, 0.5, 0], [0, 4, 0]]]}),
            "/ops/0/steps/0/points/1/1",
            "3.5 m away",
        ),
        (
            ball.clone(),
            json!({"kind": "brush", "brush": "smooth", "height": 0.1}),
            "/ops/0/steps/0/height",
            "strength",
        ),
        (
            ball.clone(),
            json!({"kind": "brush", "brush": "clay", "points": [[0, 0, 0.5]], "grain": 1}),
            "/ops/0/steps/0/grain",
            "patterns",
        ),
        (
            ball.clone(),
            json!({"kind": "brush", "brush": "pores", "mirror": "x"}),
            "/ops/0/steps/0/mirror",
            "needs points",
        ),
        (
            ball,
            json!({"kind": "brush", "brush": "pores", "grain": 0.0005}),
            "/ops/0/steps/0",
            "triangles",
        ),
    ] {
        let (at, message) = with(start, step.clone());
        assert_eq!(at, path, "{step}: {message}");
        assert!(message.contains(text), "{step}: {message}");
    }
}
