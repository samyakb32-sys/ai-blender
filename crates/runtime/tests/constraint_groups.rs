//! `constraint.line` and `constraint.circle`: the rules with several followers. Follows
//! acceptance cases 1, 2, 7 and 15 of `docs/design/constraints/SPEC.md` (dining.json and
//! books.json), plus the member checks, reports, warnings and the GLB bake.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn ok(rt: &Runtime, scene: &str, ops: Value) -> Value {
    let v = run(rt, scene, ops, json!([]));
    assert_eq!(v["ok"], true, "{v:#}");
    v
}

fn err(rt: &Runtime, scene: &str, ops: Value) -> Value {
    let v = run(rt, scene, ops, json!([]));
    assert_eq!(v["ok"], false, "{v:#}");
    v["error"].clone()
}

fn inspect(rt: &Runtime, scene: &str, frame: Option<i64>) -> Value {
    let out = match frame {
        Some(f) => json!([{"kind":"inspect","frame":f}]),
        None => json!([{"kind":"inspect"}]),
    };
    let v = run(rt, scene, json!([]), out);
    assert_eq!(v["outputs"][0]["ok"], true, "{v:#}");
    v["outputs"][0]["inspect"].clone()
}

fn node<'a>(r: &'a Value, id: &str) -> &'a Value {
    r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no node {id}"))
}

fn arr<const N: usize>(v: &Value) -> [f64; N] {
    std::array::from_fn(|i| v[i].as_f64().unwrap())
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} != {b}");
}

fn at(r: &Value, id: &str) -> [f64; 3] {
    arr(&node(r, id)["world_translation"])
}

fn centre(r: &Value, id: &str) -> [f64; 3] {
    let b = &node(r, id)["world_bounds"];
    let (lo, hi) = (arr::<3>(&b["min"]), arr::<3>(&b["max"]));
    [0, 1, 2].map(|i| (lo[i] + hi[i]) / 2.0)
}

fn constraint<'a>(r: &'a Value, id: &str) -> &'a Value {
    r["constraints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["op"]["id"] == id)
        .unwrap_or_else(|| panic!("no constraint {id}"))
}

/// Load a design file's ops (the request's outputs are not needed here).
fn design_ops(name: &str) -> Value {
    let path = format!(
        "{}/../../docs/design/constraints/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let req: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    req["ops"].clone()
}

#[test]
fn case1_dining_ring_follows_the_table() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "d", design_ops("dining.json"));
    let r = inspect(&rt, "d", None);
    for (id, x, z) in [
        ("east", 1.1, 0.0),
        ("north", 0.0, -1.1),
        ("west", -1.1, 0.0),
        ("south", 0.0, 1.1),
    ] {
        let p = at(&r, id);
        close(p[0], x);
        close(p[1], 0.23);
        close(p[2], z);
    }
    let c = centre(&r, "lamp");
    close(c[1], 0.95);
    close(centre(&r, "hood")[1], 1.19);
    let ring = constraint(&r, "ring");
    assert_eq!(ring["writes"], "xz");
    assert_eq!(ring["satisfied"], true);
    assert_eq!(
        ring["op"],
        json!({"op":"constraint.circle","id":"ring","nodes":["east","north","west","south"],"target":"table","radius":1.1})
    );

    ok(
        &rt,
        "d",
        json!([{"op":"node.update","id":"table","translation":[2,0.75,3],"scale":[1,3,1]}]),
    );
    let r = inspect(&rt, "d", None);
    let lamp = centre(&r, "lamp");
    [2.0, 1.05, 3.0]
        .iter()
        .zip(lamp)
        .for_each(|(w, g)| close(g, *w));
    let east = at(&r, "east");
    [3.1, 0.23, 3.0]
        .iter()
        .zip(east)
        .for_each(|(w, g)| close(g, *w));
}

#[test]
fn case2_row_reflows_on_width_change_and_reorder() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "b", design_ops("books.json"));
    let r = inspect(&rt, "b", None);
    for (id, x) in [("a", -0.13), ("b", -0.01), ("c", 0.12)] {
        close(centre(&r, id)[0], x);
        close(arr::<3>(&node(&r, id)["world_bounds"]["min"])[1], 0.04);
    }
    let row = constraint(&r, "row");
    assert_eq!(row["writes"], "x");
    assert_eq!(row["satisfied"], true);
    close(row["gap_m"].as_f64().unwrap(), 0.02);

    ok(
        &rt,
        "b",
        json!([{"op":"node.update","id":"b","scale":[1.5,1,1]}]),
    );
    let r = inspect(&rt, "b", None);
    for (id, x) in [("a", -0.16), ("b", -0.01), ("c", 0.15)] {
        close(centre(&r, id)[0], x);
    }

    ok(
        &rt,
        "b",
        json!([{"op":"constraint.line","id":"row","nodes":["c","b","a"],"target":"shelf","gap":0.02}]),
    );
    let r = inspect(&rt, "b", None);
    assert_eq!(r["constraints"].as_array().unwrap().len(), 1);
    let xs = ["a", "b", "c"].map(|id| centre(&r, id)[0]);
    assert!(xs[2] < xs[1] && xs[1] < xs[0], "{xs:?}");
    close(constraint(&r, "row")["gap_m"].as_f64().unwrap(), 0.02);
}

#[test]
fn case7_row_and_align_collide_on_x() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "b", design_ops("books.json"));
    let before = inspect(&rt, "b", None);
    let e = err(
        &rt,
        "b",
        json!([
            {"op":"node.update","id":"shelf","translation":[1,0.02,0]},
            {"op":"constraint.align","id":"edge","node":"a","target":"shelf","axis":"x"}
        ]),
    );
    assert_eq!(e["code"], "CONSTRAINT_CONFLICT", "{e:#}");
    assert_eq!(e["path"], "/ops/1/axis", "{e:#}");
    assert_eq!(e["axes"], "x", "{e:#}");
    let mut ids: Vec<&str> = e["constraints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["edge", "row"]);
    // Nothing was committed.
    assert_eq!(inspect(&rt, "b", None)["scene_hash"], before["scene_hash"]);
    // Y is free, so a vertical align on a member is fine.
    ok(
        &rt,
        "b",
        json!([
            {"op":"node.update","id":"shelf","translation":[1,0.02,0]},
            {"op":"constraint.align","id":"edge","node":"a","target":"shelf","axis":"y","face":"min","to":"max"}
        ]),
    );
    let r = inspect(&rt, "b", None);
    close(centre(&r, "b")[0], 0.99);
}

#[test]
fn case15_and_member_checks() {
    let rt = Runtime::new(Config::default());
    ok(&rt, "b", design_ops("books.json"));
    let bad = |ops: Value, code: &str, path: &str| {
        let e = err(&rt, "b", ops);
        assert_eq!(e["code"], code, "{e:#}");
        assert_eq!(e["path"], path, "{e:#}");
    };
    bad(
        json!([{"op":"constraint.line","id":"row","nodes":["a","b","b"],"target":"shelf"}]),
        "INVALID_VALUE",
        "/ops/0/nodes/2",
    );
    bad(
        json!([{"op":"constraint.line","id":"row","nodes":["a"],"target":"shelf"}]),
        "INVALID_VALUE",
        "/ops/0/nodes",
    );
    bad(
        json!([{"op":"constraint.line","id":"row","nodes":["a","nope"],"target":"shelf"}]),
        "UNKNOWN_NODE",
        "/ops/0/nodes/1",
    );
    bad(
        json!([{"op":"constraint.circle","id":"ring","nodes":["a","b"],"target":"shelf","radius":0}]),
        "INVALID_VALUE",
        "/ops/0/radius",
    );
    bad(
        json!([{"op":"constraint.line","id":"row","nodes":["a","b"],"target":"shelf","gap":-0.1}]),
        "INVALID_VALUE",
        "/ops/0/gap",
    );
    // Nested members: blamed on the later array index.
    bad(
        json!([
            {"op":"node.create","id":"d","mesh":"a_mesh","parent":"a"},
            {"op":"constraint.line","id":"row","nodes":["d","b","a"],"target":"shelf"}
        ]),
        "CONSTRAINT_UNSUPPORTED",
        "/ops/1/nodes/2",
    );
    // A turned member.
    bad(
        json!([{"op":"constraint.yaw","id":"face","node":"b","target":"shelf"}]),
        "CONSTRAINT_UNSUPPORTED",
        "/ops/0/node",
    );
    // A member without a mesh.
    bad(
        json!([
            {"op":"node.create","id":"empty","parent":"shelf"},
            {"op":"constraint.line","id":"row","nodes":["a","empty"],"target":"shelf"}
        ]),
        "CONSTRAINT_BOUNDS",
        "/ops/1/nodes/1",
    );
    // Members cannot be deleted while the row names them.
    bad(
        json!([{"op":"node.delete","id":"b"}]),
        "IN_USE",
        "/ops/0/id",
    );
}

#[test]
fn ring_spacing_start_angle_and_yaw() {
    let rt = Runtime::new(Config::default());
    let r = 0.6 / (2.0 * (std::f64::consts::PI / 4.0).sin());
    close(r, 0.4242640687119285);
    ok(
        &rt,
        "r",
        json!([
            {"op":"mesh.box","id":"m","size":[0.2,0.2,0.2]},
            {"op":"node.create","id":"t","translation":[1,0,-1]},
            {"op":"node.create","id":"a","mesh":"m","translation":[0,0.5,0]},
            {"op":"node.create","id":"b","mesh":"m"},
            {"op":"node.create","id":"c","mesh":"m"},
            {"op":"node.create","id":"d","mesh":"m"},
            {"op":"constraint.circle","id":"ring","nodes":["a","b","c","d"],"target":"t","radius":r,"start_deg":-90},
            {"op":"constraint.yaw","id":"fa","node":"a","target":"t"},
            {"op":"constraint.yaw","id":"fb","node":"b","target":"t"}
        ]),
    );
    let i = inspect(&rt, "r", None);
    // start -90 is +Z; then +X, -Z, -X (counterclockwise seen from above).
    let want = [
        ("a", [1.0, 0.5, -1.0 + r]),
        ("b", [1.0 + r, 0.0, -1.0]),
        ("c", [1.0, 0.0, -1.0 - r]),
        ("d", [1.0 - r, 0.0, -1.0]),
    ];
    for (id, w) in want {
        let p = at(&i, id);
        (0..3).for_each(|k| close(p[k], w[k]));
    }
    let pa = at(&i, "a");
    let pb = at(&i, "b");
    close(
        ((pa[0] - pb[0]).powi(2) + (pa[2] - pb[2]).powi(2)).sqrt(),
        0.6,
    );
    // Yawed members face the centre.
    let q = arr::<4>(&node(&i, "a")["world_rotation"]);
    let [x, y, z, w] = q;
    let fwd = [
        -(2.0 * (x * z + w * y)),
        -(2.0 * (y * z - w * x)),
        -(1.0 - 2.0 * (x * x + y * y)),
    ];
    close(fwd[0], 0.0);
    close(fwd[2], -1.0);
    assert!(i["constraints"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["satisfied"] == true));
}

#[test]
fn row_waits_for_member_parents_and_masks_edits() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "p",
        json!([
            {"op":"mesh.box","id":"m","size":[1,1,1]},
            {"op":"node.create","id":"t"},
            {"op":"node.create","id":"mark","translation":[0,3,0]},
            // b sits under a carrier that is itself placed by a constraint and scaled 2x.
            {"op":"node.create","id":"carrier","scale":[2,2,2]},
            {"op":"constraint.offset","id":"lift","node":"carrier","target":"mark","offset":[0,0,0]},
            {"op":"node.create","id":"a","mesh":"m"},
            {"op":"node.create","id":"b","mesh":"m","parent":"carrier"},
            {"op":"constraint.line","id":"row","nodes":["a","b"],"target":"t","gap":0.5}
        ]),
    );
    let r = inspect(&rt, "p", None);
    // Widths 1 and 2, gap 0.5: 3.5 m long, from -1.75.
    close(centre(&r, "a")[0], -1.25);
    close(centre(&r, "b")[0], 0.75);
    close(at(&r, "b")[1], 3.0);
    // Moving a member along the row is masked; across it is not.
    let v = ok(
        &rt,
        "p",
        json!([{"op":"node.update","id":"a","translation":[5,0,2]}]),
    );
    let w = v["warnings"].to_string();
    assert!(w.contains("CONSTRAINT_MASKED: a.x"), "{v:#}");
    let r = inspect(&rt, "p", None);
    close(at(&r, "a")[2], 2.0);
    close(centre(&r, "a")[0], -1.25);
    let row = constraint(&r, "row");
    assert_eq!(
        row["op"],
        json!({"op":"constraint.line","id":"row","nodes":["a","b"],"target":"t","gap":0.5})
    );
}

#[test]
fn ring_around_an_animated_target_is_baked() {
    let rt = Runtime::new(Config::default());
    ok(
        &rt,
        "g",
        json!([
            {"op":"node.create","id":"t"},
            {"op":"track.set","node":"t","path":"translation","keys":[[0,[0,0,0]],[30,[3,0,0]]]},
            {"op":"node.create","id":"a"},
            {"op":"node.create","id":"b"},
            {"op":"node.create","id":"c"},
            {"op":"constraint.circle","id":"ring","nodes":["a","b","c"],"target":"t","radius":2}
        ]),
    );
    let r = inspect(&rt, "g", Some(30));
    close(at(&r, "a")[0], 5.0);
    let third = 2.0 * std::f64::consts::PI / 3.0;
    close(at(&r, "b")[0], 3.0 + 2.0 * third.cos());
    close(at(&r, "b")[2], -2.0 * third.sin());
    let v = run(
        &rt,
        "g",
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    let w = v["outputs"][0]["warnings"].to_string();
    for id in ["a", "b", "c"] {
        assert!(w.contains(&format!("'{id}' (translation)")), "{w}");
    }
}
