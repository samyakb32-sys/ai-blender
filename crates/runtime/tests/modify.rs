//! `mesh.modify` through whole requests.

use engine3d_protocol::Response;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(ops: Value, outputs: Value) -> Response {
    let rt = Runtime::new(Config::default());
    rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}))
}

/// What `mesh.modify` with these steps makes of a mesh, as `inspect` tells it.
fn made(source: Value, steps: Value) -> Value {
    let mut source = source;
    source["id"] = json!("a");
    let r = run(
        json!([source, {"op":"mesh.modify","id":"b","source":"a","steps":steps},
            {"op":"node.create","id":"n","mesh":"b"}]),
        json!([{"kind":"inspect"}]),
    );
    let v = serde_json::to_value(&r).unwrap();
    assert!(r.ok, "{v}");
    v["outputs"][0]["inspect"]["nodes"][0].clone()
}

fn cube() -> Value {
    json!({"op":"mesh.box","size":[1,1,1]})
}

fn closed(n: &Value) -> f64 {
    assert_eq!(n["topology"]["closed_manifold"], true, "{n}");
    n["topology"]["volume"].as_f64().unwrap()
}

#[test]
fn a_stack_of_steps_makes_solids() {
    let vase = made(
        cube(),
        json!([{"kind":"taper","axis":"y","scale":1.5},{"kind":"twist","axis":"y","deg":90},
            {"kind":"delete","faces":"top"},{"kind":"shell","thickness":0.05}]),
    );
    let v = closed(&vase);
    assert!((0.15..0.4).contains(&v), "{v}");

    // Four windows in each storey, six storeys that touch.
    let tower = made(
        cube(),
        json!([{"kind":"extrude","faces":{"where":"0.5 - abs(n.y)"},"inset":0.1,"depth":-0.1,"each":true},
            {"kind":"repeat","count":6,"step":[0,1,0]}]),
    );
    let v = closed(&tower);
    assert!((v - 6.0 * (1.0 - 4.0 * 0.064)).abs() < 1e-3, "{v}");

    // A handle on one side, a tunnel from the front to the back.
    let mug = made(
        cube(),
        json!([{"kind":"bridge","between":[{"at":[0.5,0.3,0],"radius":0.1},{"at":[0.5,-0.3,0],"radius":0.1}],"soft":0.03},
            {"kind":"bridge","between":[{"at":[0,0,0.5],"radius":0.2},{"at":[0,0,-0.5],"radius":0.2}]}]),
    );
    let v = closed(&mug);
    assert!((0.88..0.91).contains(&v), "{v}");

    // The top half as wide, by a cage of eight points: a cut-off pyramid.
    let stump = made(
        cube(),
        json!([{"kind":"lattice","grid":[2,2,2],"moves":[{"at":[null,1,null],"scale":[0.5,1,0.5],"by":[1,0,0]}]}]),
    );
    assert!((closed(&stump) - 7.0 / 12.0).abs() < 1e-3);

    let ring = made(
        json!({"op":"mesh.box","size":[6,0.5,0.5]}),
        json!([{"kind":"bend","axis":"x","toward":"+y","deg":180},{"kind":"mirror","keep":"+y","at":0.0}]),
    );
    closed(&ring);

    let stone = made(
        json!({"op":"mesh.sphere","radius":1}),
        json!([{"kind":"move","by":"(noise(p * 2) - 0.5) * 0.3"},{"kind":"smooth","rounds":3},
            {"kind":"decimate","triangles":200},{"kind":"remesh","detail":30}]),
    );
    let v = closed(&stone);
    assert!((3.0..5.5).contains(&v), "{v}");

    // A sheet laid onto a ball.
    let r = run(
        json!([{"op":"mesh.sphere","id":"ball","radius":1},{"op":"mesh.plane","id":"p","divisions":10},
            {"op":"mesh.modify","id":"patch","source":"p","steps":[{"kind":"move","by":"vec3(0, 2, 0)"},
                {"kind":"wrap","onto":"ball","offset":0.01},{"kind":"shell","thickness":0.02,"place":"outside"}]},
            {"op":"node.create","id":"n","mesh":"patch"}]),
        json!([{"kind":"inspect"}]),
    );
    let v = serde_json::to_value(&r).unwrap();
    assert!(r.ok, "{v}");
    let top = &v["outputs"][0]["inspect"]["nodes"][0]["world_bounds"]["max"][1];
    assert!((top.as_f64().unwrap() - 1.03).abs() < 0.01, "{top}");
}

#[test]
fn blender_names_work_and_moving_meshes_keep_moving() {
    made(
        cube(),
        json!([{"kind":"solidify","thickness":0.1},{"kind":"array","count":2,"step":[2,0,0]}]),
    );
    made(cube(), json!([{"kind":"wireframe","thickness":0.1}]));
    let r = run(
        json!([{"op":"mesh.plane","id":"p","size":[1,1],"divisions":12},
            {"op":"node.create","id":"sheet","mesh":"p","translation":[0,1,0]},
            {"op":"mesh.drape","id":"cloth","node":"sheet","pin_side":"+x","to":20},
            {"op":"mesh.modify","id":"thick","source":"cloth","steps":[{"kind":"shell","thickness":0.02,"place":"middle"}]},
            {"op":"node.update","id":"sheet","mesh":"thick"}]),
        json!([{"kind":"inspect","nodes":["sheet"],"frame":0},{"kind":"inspect","nodes":["sheet"],"frame":20}]),
    );
    let v = serde_json::to_value(&r).unwrap();
    assert!(r.ok, "{v}");
    assert!(
        !v["warnings"].to_string().contains("stands still"),
        "{}",
        v["warnings"]
    );
    let low = |i: usize| {
        let n = &v["outputs"][i]["inspect"]["nodes"][0];
        n["world_bounds"]["min"][1].as_f64().unwrap()
    };
    assert!(low(1) < low(0) - 0.2, "{} {}", low(0), low(1));
}

#[test]
fn cuts_pulls_and_ways() {
    // The same plane told in three ways.
    for step in [
        json!({"kind":"cut","keep":"-x","at":0.2}),
        json!({"kind":"cut","keep":[-1,0,0],"at":[0.2,7,7]}),
        json!({"kind":"bisect","keep":[-2,0,0],"at":-0.2}),
    ] {
        let v = closed(&made(cube(), json!([step])));
        assert!((v - 0.7).abs() < 1e-9, "{v}");
    }
    let v = made(cube(), json!([{"kind":"cut","keep":"+y","open":true}]));
    assert_eq!(v["topology"]["boundary_edges"], 4, "{v}");
    let v = made(
        cube(),
        json!([{"kind":"cut","keep":"+y","open":true},{"kind":"fill"}]),
    );
    assert!((closed(&v) - 0.5).abs() < 1e-9);
    // A new ring of points, pulled out all round.
    let v = made(
        cube(),
        json!([{"kind":"cut","keep":"both"},{"kind":"pull","at":[0,0,0],"scale":2,"reach":0.8}]),
    );
    let part = 1.0 + (1.0f64 - 0.5 / 0.64).powi(2);
    let across = |k: f64| k * k;
    let want = (across(part) + across(1.0) + part) / 3.0;
    assert!((closed(&v) - want).abs() < 1e-6, "{want} {v}");
    let v = made(
        json!({"op":"mesh.box","size":[0.1,1,0.1]}),
        json!([{"kind":"follow","axis":"y","path":[[0,0,0],[0,3,0]]}]),
    );
    assert!((closed(&v) - 0.03).abs() < 1e-9, "{v}");
    let v = made(
        json!({"op":"mesh.box","size":[0.1,1,0.1]}),
        json!([{"kind":"curve","axis":"y","path":[[0,0,0],[0,3,0]],"stretch":false}]),
    );
    assert!((closed(&v) - 0.01).abs() < 1e-9, "{v}");
}

#[test]
fn steps_that_cannot_be_say_why() {
    let sheet = json!({"op":"mesh.plane"});
    let cases = [
        (
            cube(),
            json!([]),
            "INVALID_VALUE",
            "/ops/1/steps",
            "1 to 64",
        ),
        (
            cube(),
            json!([{"kind":"cut","keep":"+x","at":2}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/keep",
            "runs from",
        ),
        (
            cube(),
            json!([{"kind":"cut","keep":[0,0,0]}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/keep",
            "zero",
        ),
        (
            cube(),
            json!([{"kind":"pull","at":[0,0,0],"by":[1,0,0],"reach":0.1}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/reach",
            "no point",
        ),
        (
            cube(),
            json!([{"kind":"follow","axis":"x","path":[[1,1,1],[1,1,1]]}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/path",
            "two different",
        ),
        (
            cube(),
            json!([{"kind":"lattice","grid":[3,1,3],"moves":[{"at":[0,0,0],"by":[0,1,0]}]}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/grid",
            "2 to 12",
        ),
        (
            cube(),
            json!([{"kind":"lattice","grid":[3,2,3],"moves":[{"at":[0,2,null],"by":[0,1,0]}]}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/moves/0/at",
            "0 to 1 along y",
        ),
        (
            cube(),
            json!([{"kind":"bridge","between":["top",{"at":[0.5,0,0],"radius":0.9}]}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/between/1",
            "smaller",
        ),
        (
            cube(),
            json!([{"kind":"bridge","between":[{"at":[0,0,0]},"top"]}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/between/0",
            "no opening",
        ),
        (
            sheet,
            json!([{"kind":"remesh"}]),
            "INVALID_VALUE",
            "/ops/1/steps/0",
            "open",
        ),
        (
            cube(),
            json!([{"kind":"delete","faces":"all"}]),
            "INVALID_VALUE",
            "/ops/1/steps/0",
            "nothing is left",
        ),
        (
            cube(),
            json!([{"kind":"delete","faces":"lid"}]),
            "UNKNOWN_TAG",
            "/ops/1/steps/0/faces",
            "lid",
        ),
        (
            cube(),
            json!([{"kind":"extrude","faces":{"where":"p.x > 9"},"depth":1}]),
            "EMPTY_SELECTION",
            "/ops/1/steps/0/faces",
            "no faces",
        ),
        (
            cube(),
            json!([{"kind":"extrude","faces":"top","inset":0.6}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/inset",
            "top",
        ),
        (
            cube(),
            json!([{"kind":"bend","axis":"y","toward":"+y","deg":9}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/toward",
            "axis",
        ),
        (
            cube(),
            json!([{"kind":"twist","axis":"y","deg":9,"from":4,"to":4}]),
            "INVALID_VALUE",
            "/ops/1/steps/0",
            "runs from",
        ),
        (
            cube(),
            json!([{"kind":"mirror","keep":"+x","at":2}]),
            "INVALID_VALUE",
            "/ops/1/steps/0/keep",
            "nothing lies",
        ),
        (
            cube(),
            json!([{"kind":"repeat","count":3}]),
            "INVALID_VALUE",
            "/ops/1/steps/0",
            "step",
        ),
        (
            cube(),
            json!([{"kind":"decimate"}]),
            "INVALID_VALUE",
            "/ops/1/steps/0",
            "ratio",
        ),
        (
            cube(),
            json!([{"kind":"smooth"},{"kind":"move","by":"p +"}]),
            "INVALID_VALUE",
            "/ops/1/steps/1/by",
            "",
        ),
        (
            cube(),
            json!([{"kind":"wrap","onto":"zz"}]),
            "UNKNOWN_MESH",
            "/ops/1/steps/0/onto",
            "zz",
        ),
    ];
    let spot = json!([{"kind":"move","by":"-p"},{"kind":"remesh"}]);
    let last = (cube(), spot, "INVALID_VALUE", "/ops/1/steps/0", "one spot");
    for (mut source, steps, code, path, says) in cases.into_iter().chain([last]) {
        source["id"] = json!("a");
        let r = run(
            json!([source, {"op":"mesh.modify","id":"b","source":"a","steps":steps}]),
            json!([]),
        );
        let e = serde_json::to_value(r.error.expect("an error")).unwrap();
        assert_eq!(
            (&e["code"], &e["path"]),
            (&json!(code), &json!(path)),
            "{e}"
        );
        assert!(e["message"].as_str().unwrap().contains(says), "{e}");
    }
}

#[test]
fn an_object_of_several_parts_bends_as_one() {
    let ops = json!([
        {"op":"mesh.box","id":"b","size":[0.2,1,0.2]},
        {"op":"node.create","id":"all"},
        {"op":"node.create","id":"low","mesh":"b","parent":"all","translation":[0,0.5,0]},
        {"op":"node.create","id":"high","mesh":"b","parent":"all","translation":[0,1.5,0],"scale":[1,1,1]},
        {"op":"node.create","id":"other","mesh":"b","translation":[3,0.5,0]},
        {"op":"node.deform","node":"all","steps":[{"kind":"move","let":{"k":"p.y * p.y"},"by":"vec3(k, 0, 0)"}]}]);
    let r = run(ops, json!([{"kind":"inspect"}]));
    assert!(r.ok, "{:?}", r.error);
    let r = serde_json::to_value(&r).unwrap();
    let nodes = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let max = |id: &str| {
        let n = nodes.iter().find(|n| n["id"] == id).unwrap();
        n["world_bounds"]["max"][0].as_f64().unwrap()
    };
    // Measured from the foot of the whole: 1 m up it is 1 m over, 2 m up 4 m.
    assert!((max("low") - 1.1).abs() < 1e-6 && (max("high") - 4.1).abs() < 1e-6);
    assert!((max("other") - 3.1).abs() < 1e-6);
    let r = run(
        json!([{"op":"mesh.box","id":"b"},{"op":"node.create","id":"n","mesh":"b"},
            {"op":"node.deform","node":"n","steps":[{"kind":"shell","thickness":0.1}]}]),
        json!([]),
    );
    let e = r.error.unwrap();
    assert_eq!(e.path.as_deref(), Some("/ops/2/steps/0/kind"));
}
