//! `mesh.formula` and the pattern `formula`: shapes, movement and copies from a line of text.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::f64::consts::PI;

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn mesh(op: Value) -> Value {
    let id = op["id"].clone();
    let node = json!({"op":"node.create","id":format!("n_{}", id.as_str().unwrap()),"mesh":id});
    let v = run(
        &Runtime::new(Config::default()),
        json!([op, node]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["warnings"], json!([]), "{v}");
    v["outputs"][0]["inspect"]["nodes"][0]["topology"].clone()
}

fn close(m: &Value, volume: f64, off: f64) {
    assert_eq!(m["closed_manifold"], true, "{m}");
    let v = m["volume"].as_f64().unwrap();
    assert!((v / volume - 1.0).abs() < off, "{v} for {volume}: {m}");
}

#[test]
fn shapes_have_the_size_their_formula_says() {
    let f = |id: &str, more: Value| {
        let mut op = json!({"op":"mesh.formula","id":id});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        mesh(op)
    };
    close(&f("ball", json!({"solid":"length(p)-0.5"})), PI / 6.0, 0.02);
    close(
        &f(
            "block",
            json!({"solid":"box(p, vec3(0.6,0.4,0.2))","size":[1.4,1,0.6],"detail":120}),
        ),
        0.384,
        0.03,
    );
    close(
        &f("ring", json!({"solid":"ring(p, 0.6)-0.15"})),
        2.0 * PI * PI * 0.6 * 0.0225,
        0.03,
    );
    close(
        &f(
            "pill",
            json!({"solid":"segment(p, vec3(-0.5,0,0), vec3(0.5,0,0))-0.2"}),
        ),
        PI * 0.04 + 4.0 / 3.0 * PI * 0.008,
        0.03,
    );
    // What goes past the box is cut off flat.
    close(
        &f("wall", json!({"solid":"abs(p.x)-0.1","size":[1,1,1]})),
        0.2,
        0.05,
    );
    // A soft union holds more than a hard one.
    let two = |how: &str| format!("{how}length(p-vec3(0.3,0,0))-0.4, length(p+vec3(0.3,0,0))-0.4");
    let hard = f("hard", json!({"solid":two("min(") + ")"}))["volume"]
        .as_f64()
        .unwrap();
    let soft = f("soft", json!({"solid":two("smin(") + ", 0.2)"}))["volume"]
        .as_f64()
        .unwrap();
    assert!(soft > hard * 1.02, "{soft} {hard}");
    let ball = "let";
    close(
        &f(
            "globe",
            json!({ball:{"a":"u*2*pi","b":"v*pi"},"surface":"vec3(sin(b)*cos(a), cos(b), sin(b)*sin(a))","steps":[96,48]}),
        ),
        4.0 / 3.0 * PI,
        0.01,
    );
    close(
        &f(
            "rod",
            json!({"curve":"vec3(0,u*2,0)","radius":0.1,"steps":[20,64]}),
        ),
        PI * 0.02,
        0.01,
    );
    close(
        &f(
            "hoop",
            json!({"curve":"vec3(cos(u*2*pi),0,sin(u*2*pi))","radius":"0.1","steps":[200,32]}),
        ),
        2.0 * PI * PI * 0.01,
        0.02,
    );
}

#[test]
fn points_and_copies_move_with_the_time() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([
            {"op":"mesh.box","id":"b","size":[1,1,1]},
            {"op":"mesh.formula","id":"up","source":"b","move":"vec3(0, t*2, 0)","to":60},
            {"op":"mesh.formula","id":"fat","source":"b","move":"0.5","color":"vec3(1,0,0)"},
            {"op":"mesh.formula","id":"grow","solid":"length(p)-0.4*t","to":60,"detail":24},
            {"op":"node.create","id":"n","mesh":"up"},
            {"op":"node.create","id":"g","mesh":"grow","translation":[5,0,0]},
            {"op":"node.create","id":"c","mesh":"b","translation":[0,0,3],"scale":[2,2,2]},
            {"op":"node.pattern","id":"c","pattern":{"kind":"formula","count":5,
                "at":"vec3(i, u*8, t)","turn":"vec3(0, 90*t, 0)","scale":"1+i","to":30}},
        ]),
        json!([
            {"kind":"inspect","nodes":["n","g","c","c_4"],"frame":30},
            {"kind":"inspect","nodes":["n"],"frame":0}
        ]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let node = |o: usize, id: &str| {
        let all = v["outputs"][o]["inspect"]["nodes"].as_array().unwrap();
        all.iter().find(|n| n["id"] == id).unwrap().clone()
    };
    let near = |v: &Value, w: &[f64]| {
        let v: Vec<f64> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert!(
            v.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-4),
            "{v:?} {w:?}"
        );
    };
    near(&node(0, "c_4")["world_translation"], &[4.0, 8.0, 4.0]);
    near(
        &node(0, "c_4")["world_rotation"],
        &[0.0, 0.5f64.sqrt(), 0.0, 0.5f64.sqrt()],
    );
    near(&node(0, "c_4")["world_scale"], &[10.0; 3]);
    near(&node(0, "c")["world_translation"], &[0.0, 0.0, 4.0]);
    let low = |n: Value| n["world_bounds"]["min"][1].as_f64().unwrap();
    assert!((low(node(0, "n")) - 1.5).abs() < 1e-4, "{}", node(0, "n"));
    assert!((low(node(1, "n")) + 0.5).abs() < 1e-4);
}

#[test]
fn walls_too_thin_for_the_cells_are_told() {
    let told = |wall: f64, detail: u32| {
        let f = format!("abs(length(p)-0.8)-{}", wall / 2.0);
        let op = json!({"op":"mesh.formula","id":"a","solid":f,"detail":detail});
        let v = run(&Runtime::new(Config::default()), json!([op]), json!([]));
        assert_eq!(v["ok"], true, "{v}");
        v["warnings"].to_string().contains("thinner than two cells")
    };
    assert!(told(0.03, 64));
    assert!(!told(0.03, 200));
    assert!(!told(0.12, 64));
}

#[test]
fn mistakes_are_told_where_they_are() {
    let rt = Runtime::new(Config::default());
    for (op, place, says) in [
        (json!({"id":"a"}), "/ops/0", "one of"),
        (
            json!({"id":"a","solid":"length(p)-0.5","radius":1}),
            "/ops/0/radius",
            "curve",
        ),
        (json!({"id":"a","solid":"u"}), "/ops/0/solid", "'u'"),
        (json!({"id":"a","surface":"u"}), "/ops/0/surface", "no area"),
        (
            json!({"id":"a","solid":"length(p)+1"}),
            "/ops/0/solid",
            "nowhere",
        ),
        (
            json!({"id":"a","solid":"x","let":{"x":"rust"}}),
            "/ops/0/let/x",
            "rust",
        ),
        (
            json!({"id":"a","solid":"length(p)-1","let":{"unused":"sin("}}),
            "/ops/0/let/unused",
            "",
        ),
        (
            json!({"id":"a","curve":"vec3(u,0,0)*1e9"}),
            "/ops/0/curve",
            "far",
        ),
        (
            json!({"id":"a","surface":"vec3(u,0,v)","steps":9000}),
            "/ops/0/steps",
            "2000",
        ),
        (
            json!({"id":"a","source":"none","move":"1"}),
            "/ops/0/source",
            "none",
        ),
        (
            json!({"id":"a","solid":"length(p)-0.5","to":5,"color":"1"}),
            "/ops/0/color",
            "colour",
        ),
        (
            json!({"id":"a","solid":"length(p)-0.5","to":900,"detail":200}),
            "/ops/0/detail",
            "too many",
        ),
    ] {
        let mut op = op;
        op["op"] = json!("mesh.formula");
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{op}");
        assert_eq!(v["error"]["path"], place, "{v}");
        assert!(
            v["error"]["message"].as_str().unwrap().contains(says),
            "{v}"
        );
    }
}
