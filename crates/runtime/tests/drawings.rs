//! `drawing.create` through the public request API: sizes, timing, the pen's tip, files, and what
//! is refused.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn bounds(v: &Value, id: &str) -> [[f64; 3]; 2] {
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let b = &nodes.iter().find(|n| n["id"] == id).expect(id)["world_bounds"];
    ["min", "max"].map(|k| [0, 1, 2].map(|i| b[k][i].as_f64().unwrap_or(f64::NAN)))
}

fn close(a: f64, b: f64, by: f64) {
    assert!((a - b).abs() <= by, "{a} is not {b}");
}

#[test]
fn drawings_are_where_and_as_large_as_asked() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        "still",
        json!([
            {"op":"drawing.create","id":"box","at":[1,2,3],"shake":0,"line_width":0.02,"strokes":[{"box":[0.1,0,0.6,0.4]}]},
            {"op":"drawing.create","id":"side","at":[0,1,0],"facing_deg":90,"shake":0,"strokes":[{"circle":[0,0,0.5],"fill":[1,0,0]}]},
            {"op":"drawing.create","id":"flat","at":[0,0.01,0],"tilt_deg":90,"shake":0,"strokes":[{"points":[[-1,0.5],[1,0.5]]}]},
            {"op":"drawing.create","id":"air","shake":0,"line_width":0.1,"strokes":[{"points":[[0,0,0],[0,0,2]]}]},
            {"op":"drawing.create","id":"logo","width":0.5,"at":[5,0,0],"shake":0,"line_width":0.001,
                "svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 40'><g transform='translate(10 10)'><rect width='20' height='10' fill='#f00'/></g></svg>"},
            {"op":"drawing.create","id":"words","at":[0,5,0],"strokes":[{"text":"Hi\nthere","size":0.4,"align":"left"},{"text":"नमस्ते","at":[0,-2],"size":0.4}]}
        ]),
        json!([{"kind":"inspect"},{"kind":"check"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let [lo, hi] = bounds(&v, "box");
    for (k, (a, b)) in [(0.79, 1.41), (1.79, 2.21)].iter().enumerate() {
        close(lo[k], *a, 1e-3);
        close(hi[k], *b, 1e-3);
    }
    assert!(lo[2] >= 3.0 && hi[2] < 3.002);
    let [lo, hi] = bounds(&v, "side");
    close(hi[2] - lo[2], 1.012, 2e-3);
    assert!(hi[0] - lo[0] < 0.002);
    let [lo, hi] = bounds(&v, "flat");
    close(hi[2], -0.494, 1e-3);
    close(hi[0] - lo[0], 2.012, 1e-3);
    assert!(lo[1] > 0.01 && hi[1] < 0.012);
    let [lo, hi] = bounds(&v, "air");
    close(hi[0] - lo[0], 0.1, 0.01);
    close(hi[2] - lo[2], 2.07, 0.01);
    let [lo, hi] = bounds(&v, "logo");
    close(hi[0] - lo[0], 0.501, 1e-3);
    close(hi[1] - lo[1], 0.251, 1e-3);
    let [lo, hi] = bounds(&v, "words");
    assert!(
        lo[0] > -1.2 && hi[1] > 5.35 && hi[1] < 5.5 && lo[1] < 3.0,
        "{lo:?} {hi:?}"
    );
}

#[test]
fn a_drawing_draws_itself_and_the_tip_leads() {
    let rt = Runtime::new(Config::default());
    let ops = json!([{"op":"drawing.create","id":"d","shake":0,"from":10,"to":40,"strokes":[
        {"points":[[0,0],[1,0]]},
        {"points":[[0,1],[2,1]],"from":20,"to":30,"erase":50}]}]);
    let at = |frame: i64| json!([{"kind":"inspect","frame":frame}]);
    let v = run(&rt, "s", ops, at(10));
    assert_eq!(v["ok"], true, "{v}");
    let right = |frame: i64| bounds(&run(&rt, "s", json!([]), at(frame)), "d");
    // The first takes its turn over the whole time, the second its own.
    close(right(20)[1][0], 1.0 / 3.0, 0.02);
    close(right(25)[1][0], 1.0, 0.02);
    close(right(35)[1][0], 2.0, 0.02);
    close(right(35)[1][1], 1.006, 1e-3);
    let tip = |frame: i64| {
        let v = run(&rt, "s", json!([]), at(frame));
        let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
        let n = nodes.iter().find(|n| n["id"] == "d_tip").unwrap();
        n["world_translation"].clone()
    };
    let t = tip(25);
    close(t[0].as_f64().unwrap(), 1.0, 0.02);
    close(t[1].as_f64().unwrap(), 1.0, 0.02);
    // It goes into files as it is, and undo takes all of it away.
    let v = run(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"export","format":"glb"}]),
    );
    assert_eq!(v["outputs"][0]["ok"], true, "{v}");
    let v = run(&rt, "s", json!([{"op":"history.undo"}]), at(0));
    assert_eq!(v["outputs"][0]["inspect"]["nodes"], json!([]), "{v}");
}

#[test]
fn redrawing_changes_the_lines_but_not_the_drawing() {
    let rt = Runtime::new(Config::default());
    let ops = json!([{"op":"drawing.create","id":"d","shake":2,"redraw":10,"redraw_to":30,
        "strokes":[{"circle":[0,0,1]}]}]);
    let v = run(&rt, "s", ops, json!([{"kind":"inspect","frame":0}]));
    assert_eq!(v["ok"], true, "{v}");
    let at = |f: i64| {
        let v = run(&rt, "s", json!([]), json!([{"kind":"inspect","frame":f}]));
        bounds(&v, "d")[1][0]
    };
    let seen: Vec<f64> = (0..=30).map(at).collect();
    close(seen[1], seen[2], 1e-6);
    assert!(seen.windows(2).filter(|w| w[0] != w[1]).count() >= 8);
    seen.iter().for_each(|x| close(*x, 1.0, 0.05));
}

#[test]
fn mistakes_are_named() {
    let rt = Runtime::new(Config::default());
    let line = json!([{"points":[[0,0],[1,0]]}]);
    for (more, path, says) in [
        (json!({}), "/ops/0/strokes", "nothing is drawn"),
        (json!({"strokes":[{}]}), "/ops/0/strokes/0", "exactly one"),
        (
            json!({"strokes":[{"text":"a","circle":[0,0,1]}]}),
            "/ops/0/strokes/0",
            "exactly one",
        ),
        (
            json!({"strokes":[{"points":[[0,0]]}]}),
            "/ops/0/strokes/0/points",
            "two different",
        ),
        (
            json!({"strokes":[{"points":[[0,0],[1]]}]}),
            "/ops/0/strokes/0/points/1",
            "[x, y]",
        ),
        (
            json!({"strokes":[{"circle":[0,0,-1]}]}),
            "/ops/0/strokes/0/circle",
            "radius",
        ),
        (
            json!({"strokes":[{"box":[0,0,0,1]}]}),
            "/ops/0/strokes/0/box",
            "width",
        ),
        (
            json!({"strokes":[{"text":" "}]}),
            "/ops/0/strokes/0/text",
            "letters",
        ),
        (
            json!({"strokes":[{"points":[[0,0,0],[1,0,0],[1,1,1]],"fill":[1,0,0]}]}),
            "/ops/0/strokes/0/fill",
            "flat",
        ),
        (
            json!({"strokes":[{"points":[[0,0],[1,0]],"from":5}]}),
            "/ops/0/strokes/0/from",
            "`to`",
        ),
        (
            json!({"strokes":line,"to":30,"redraw_to":40}),
            "/ops/0/redraw_to",
            "redraw",
        ),
        (
            json!({"strokes":line,"redraw":8}),
            "/ops/0/redraw",
            "redraw_to",
        ),
        (json!({"strokes":line,"from":3}), "/ops/0/from", "`to`"),
        (json!({"strokes":line,"to":-3}), "/ops/0/to", "to must"),
        (json!({"strokes":line,"width":1}), "/ops/0/width", "SVG"),
        (
            json!({"svg":"<svg xmlns='http://www.w3.org/2000/svg'/>"}),
            "/ops/0/svg",
            "nothing",
        ),
        (
            json!({"strokes":line,"line_width":0}),
            "/ops/0/line_width",
            "line_width",
        ),
    ] {
        let mut op = json!({"op":"drawing.create","id":"d"});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let v = run(&rt, "bad", json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{v}");
        assert_eq!(v["error"]["path"], path, "{v}");
        assert!(v["error"].to_string().contains(says), "{v}");
    }
}
