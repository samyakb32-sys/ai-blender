//! `model.svg` through the public request API: sizes, colours, layers, and what is refused.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(scene: &str, ops: Value) -> Value {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(
        json!({"version":1,"scene":scene,"ops":ops,"outputs":[{"kind":"inspect"},{"kind":"check"}]}),
    );
    serde_json::to_value(&r).unwrap()
}

const BADGE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
  <rect width="200" height="100" fill="#fff"/>
  <rect x="20" y="10" width="160" height="80" fill="#f80"/>
  <circle cx="60" cy="50" r="30" fill="#0044cc"/>
  <circle cx="60" cy="50" r="10" fill="#f80"/>
</svg>"##;

fn node<'a>(v: &'a Value, id: &str) -> &'a Value {
    let nodes = v["outputs"][0]["inspect"]["nodes"]
        .as_array()
        .expect("nodes");
    nodes.iter().find(|n| n["id"] == id).expect(id)
}

#[test]
fn colours_become_solids_that_fill_each_other_out() {
    let v = run(
        "flush",
        json!([{"op":"model.svg","id":"b","svg":BADGE,"without":["background"],"width":0.8,"depth":0.1,"at":[1,2,3]}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let (orange, blue) = (node(&v, "b_ff8800"), node(&v, "b_0044cc"));
    let unit = 0.8 / 160.0;
    let disc = |r: f64| std::f64::consts::PI * r * r;
    for (n, area) in [
        (orange, 160.0 * 80.0 - disc(30.0) + disc(10.0)),
        (blue, disc(30.0) - disc(10.0)),
    ] {
        assert_eq!(n["topology"]["closed_manifold"], true, "{n}");
        let volume = n["topology"]["volume"].as_f64().unwrap();
        let want = area * unit * unit * 0.1;
        assert!((volume / want - 1.0).abs() < 0.005, "{volume} {want}");
    }
    let b = &orange["world_bounds"];
    for (i, (lo, hi)) in [(0.6, 1.4), (1.8, 2.2), (2.95, 3.05)].iter().enumerate() {
        assert!((b["min"][i].as_f64().unwrap() - lo).abs() < 1e-4, "{b}");
        assert!((b["max"][i].as_f64().unwrap() - hi).abs() < 1e-4, "{b}");
    }
    // One thing: its parts are not told to stand in each other.
    assert!(!v["outputs"][1].to_string().contains("OVERLAP"), "{v}");
    assert!(
        v["notes"]
            .to_string()
            .contains("0.8000 m wide, 0.4000 high"),
        "{v}"
    );
}

#[test]
fn layers_stand_out_over_what_they_lie_on() {
    let v = run(
        "raised",
        json!([{"op":"model.svg","id":"b","svg":BADGE,"height":1,"depth":0.1,"raise":0.05,"bevel":0.01}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    for (id, front) in [("b_ffffff", 0.05), ("b_0044cc", 0.15), ("b_ff8800", 0.2)] {
        let n = node(&v, id);
        assert_eq!(n["topology"]["closed_manifold"], true, "{n}");
        let (lo, hi) = (&n["world_bounds"]["min"][2], &n["world_bounds"]["max"][2]);
        assert!((lo.as_f64().unwrap() + 0.05).abs() < 1e-6, "{n}");
        assert!((hi.as_f64().unwrap() - front).abs() < 1e-6, "{n}");
    }
}

#[test]
fn mistakes_are_told_where_they_are() {
    for (op, path, says) in [
        (json!({}), "/ops/0", "path"),
        (json!({"svg":"<svg"}), "/ops/0/svg", "SVG"),
        (
            json!({"svg":BADGE,"width":1,"height":1}),
            "/ops/0/height",
            "both",
        ),
        (
            json!({"svg":BADGE,"without":["#123456"]}),
            "/ops/0/without/0",
            "#ff8800",
        ),
        (
            json!({"svg":BADGE,"without":["blau"]}),
            "/ops/0/without/0",
            "background",
        ),
        (
            json!({"svg":"<svg xmlns='http://www.w3.org/2000/svg'/>"}),
            "/ops/0/svg",
            "nothing",
        ),
        (
            json!({"svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><path d='M5 5-1e39-7A9 9 0 1 1 2 4Z'/></svg>"}),
            "/ops/0/svg",
            "without end",
        ),
        (json!({"path":"none.svg"}), "/ops/0/path", "asset"),
        (json!({"svg":BADGE,"depth":-1}), "/ops/0/depth", "depth"),
    ] {
        let mut full = json!({"op":"model.svg","id":"b"});
        let all = full.as_object_mut().unwrap();
        all.extend(op.as_object().unwrap().clone());
        let v = run("bad", json!([full]));
        assert_eq!(v["ok"], false, "{v}");
        assert_eq!(v["error"]["path"], path, "{v}");
        assert!(v["error"].to_string().contains(says), "{v}");
    }
    let v = run(
        "import",
        json!([{"op":"mesh.import","id":"b","path":"logo.svg"}]),
    );
    assert!(v["error"].to_string().contains("model.svg"), "{v}");
}
