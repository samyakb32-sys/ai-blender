//! `node.decal` through the public request API: where the picture ends up, how large it is, that
//! it goes along with what it is stuck to, and what is refused.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

const DOT: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 200 100'><circle cx='100' cy='50' r='40' fill='#f00'/></svg>";

fn run(scene: &str, ops: Value, outputs: Value) -> Value {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn bounds(v: &Value, output: usize, id: &str) -> [[f64; 3]; 2] {
    let nodes = v["outputs"][output]["inspect"]["nodes"]
        .as_array()
        .unwrap_or_else(|| panic!("{v}"));
    let n = nodes.iter().find(|n| n["id"] == id).expect(id);
    ["min", "max"].map(|k| {
        let at = &n["world_bounds"][k];
        [0, 1, 2].map(|i| at[i].as_f64().unwrap())
    })
}

fn near(got: [f64; 3], want: [f64; 3], within: f64) {
    for i in 0..3 {
        assert!((got[i] - want[i]).abs() < within, "{got:?} {want:?}");
    }
}

#[test]
fn a_picture_lies_flat_on_the_side_it_is_seen_from() {
    let v = run(
        "flat",
        json!([
            {"op":"mesh.box","id":"b","size":[1,1,1]},
            {"op":"node.create","id":"n","mesh":"b","translation":[2,0,0],"rotation_euler_deg":[0,90,0]},
            {"op":"node.decal","id":"d","node":"n","svg":DOT,"width":0.6,"shift":[0.1,0.2]},
            {"op":"node.decal","id":"t","node":"n","texture":"d_picture","height":0.4,"from":"top","turn_deg":90}
        ]),
        json!([{"kind":"inspect"},{"kind":"check"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    // The front of the turned box looks along +X, and right on it is -Z.
    let [lo, hi] = bounds(&v, 0, "d");
    near(lo, [2.5, 0.05, -0.4], 2e-3);
    near(hi, [2.5, 0.35, 0.2], 2e-3);
    // Twice as wide as high; a quarter turn on a thing that is turned itself.
    let [lo, hi] = bounds(&v, 0, "t");
    near(lo, [1.6, 0.5, -0.2], 2e-3);
    near(hi, [2.4, 0.5, 0.2], 2e-3);
    let issues = v["outputs"][1]["check"]["issues"].as_array().unwrap();
    // Neither that they lie on the box nor that they are thin is a fault.
    for i in issues {
        let nodes = i["nodes"].to_string();
        assert!(!nodes.contains("\"d\"") && !nodes.contains("\"t\""), "{i}");
    }
}

#[test]
fn a_label_is_wound_round_with_its_length() {
    let v = run(
        "wound",
        json!([
            {"op":"mesh.cylinder","id":"c","radius":0.5,"height":2,"segments":128},
            {"op":"node.create","id":"n","mesh":"c"},
            {"op":"node.decal","id":"half","node":"n","svg":DOT,"width":std::f64::consts::PI/2.0,"wrap":true}
        ]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let [lo, hi] = bounds(&v, 0, "half");
    let tall = std::f64::consts::PI / 8.0;
    near(lo, [-0.5, -tall, 0.0], 5e-3);
    near(hi, [0.5, tall, 0.5], 5e-3);
}

#[test]
fn it_goes_along_with_what_bends_and_blows() {
    let v = run(
        "moves",
        json!([
            {"op":"character.create","id":"mia","sex":"female","top":"tshirt"},
            {"op":"node.decal","id":"print","node":"mia","svg":DOT,"width":0.2,"shift":[0,0.36]},
            {"op":"character.move","character":"mia","steps":[{"kind":"walk","to":[0,0,2]}]},
            {"op":"mesh.plane","id":"sheet","size":[1,1],"divisions":12},
            {"op":"node.create","id":"flag","mesh":"sheet","translation":[5,2,0],"rotation_euler_deg":[90,0,0]},
            {"op":"mesh.drape","id":"moving","node":"flag","pin_side":"-x","wind":[6,0,2],"to":30,"over":[]},
            {"op":"node.decal","id":"badge","node":"flag","texture":"print_picture","width":0.5,"from":"top","frame":0}
        ]),
        json!([{"kind":"inspect","frame":0},{"kind":"inspect","frame":30}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    for (on, stuck) in [("mia_top", "print"), ("flag", "badge")] {
        let before = bounds(&v, 0, stuck);
        let after = bounds(&v, 1, stuck);
        assert_ne!(before, after, "{stuck}");
        // Never off what it is on.
        for (k, at) in [before, after].iter().enumerate() {
            let own = bounds(&v, k, on);
            for i in 0..3 {
                assert!(at[0][i] > own[0][i] - 2e-3, "{stuck} {at:?} {own:?}");
                assert!(at[1][i] < own[1][i] + 2e-3, "{stuck} {at:?} {own:?}");
            }
        }
    }
    let walked = bounds(&v, 1, "print")[0][2] - bounds(&v, 0, "print")[0][2];
    assert!(walked > 0.6, "{walked}");
}

#[test]
fn what_cannot_be_done_is_said() {
    let base = json!([
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"node.create","id":"n","mesh":"b"},
        {"op":"node.create","id":"bare"}
    ]);
    for (more, code, word) in [
        (json!({"node":"x","svg":DOT}), "UNKNOWN_NODE", "'x'"),
        (json!({"node":"n"}), "INVALID_VALUE", "exactly one"),
        (json!({"node":"n","texture":"y"}), "UNKNOWN_TEXTURE", "'y'"),
        (
            json!({"node":"n","material":"z"}),
            "UNKNOWN_MATERIAL",
            "'z'",
        ),
        (json!({"node":"n","svg":"<svg"}), "INVALID_VALUE", "SVG"),
        (
            json!({"node":"n","svg":DOT,"width":0}),
            "INVALID_DIMENSION",
            "width",
        ),
        (
            json!({"node":"n","svg":DOT,"at":[0,5,0]}),
            "INVALID_VALUE",
            "misses",
        ),
        (
            json!({"node":"n","svg":DOT,"wrap":true,"from":"top"}),
            "INVALID_VALUE",
            "sideways",
        ),
        (
            json!({"node":"bare","svg":DOT}),
            "INVALID_VALUE",
            "no visible mesh",
        ),
    ] {
        let mut op = json!({"op":"node.decal","id":"d"});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let mut ops = base.as_array().unwrap().clone();
        ops.push(op);
        let v = run("bad", json!(ops), json!([]));
        assert_eq!(v["ok"], false, "{more}");
        assert_eq!(v["error"]["code"], code, "{v}");
        assert!(
            v["error"]["message"].as_str().unwrap().contains(word),
            "{v}"
        );
    }
}
