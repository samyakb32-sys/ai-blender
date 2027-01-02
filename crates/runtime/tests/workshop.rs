//! STEP files, measured drawings, and what a 3D printer will stumble over.

use base64::Engine;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::f64::consts::PI;

fn run(ops: Value, outputs: Value) -> Value {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn text(v: &Value, output: usize) -> String {
    let data = v["outputs"][output]["artifacts"][0]["data_base64"].as_str();
    let data = data.unwrap_or_else(|| panic!("{}", v["outputs"][output]));
    let data = base64::engine::general_purpose::STANDARD.decode(data);
    String::from_utf8(data.unwrap()).unwrap()
}

/// 100 x 10 x 60 mm with rounded upright edges and four sunk holes.
fn plate() -> Value {
    let grid = json!({"kind":"grid","count":[2,1,2],"spacing":[0.08,1,0.04]});
    json!([
        {"op":"mesh.box","id":"block","size":[0.1,0.01,0.06]},
        {"op":"mesh.bevel","id":"base","source":"block","edges":{"parallel":"y"},"width":0.008,"segments":8},
        {"op":"mesh.cylinder","id":"drill","radius":0.003,"height":0.03,"segments":64},
        {"op":"mesh.cylinder","id":"sink","radius":0.003,"top_radius":0.007,"height":0.004,"segments":64},
        {"op":"mesh.cylinder","id":"blind","radius":0.01,"height":0.01,"segments":64},
        {"op":"mesh.boolean","id":"m","operation":"difference","base":"base","tools":[
            {"mesh":"drill","pattern":grid},
            {"mesh":"sink","translation":[0,0.003,0],"pattern":grid},
            {"mesh":"blind","translation":[0,0.004,0]}]},
        {"op":"node.create","id":"plate","mesh":"m","translation":[1,0.005,0]}])
}

#[test]
fn step_keeps_round_things_round() {
    let ops = json!([
        {"op":"mesh.cylinder","id":"c","radius":0.02,"height":0.05},
        {"op":"node.create","id":"rod","mesh":"c"}]);
    let out = json!([{"kind":"export","format":"stp","inline":true}]);
    let v = run(ops, out.clone());
    let s = text(&v, 0);
    assert!(s.starts_with("ISO-10303-21;"), "{}", &s[..80]);
    assert!(s.trim_end().ends_with("END-ISO-10303-21;"));
    assert_eq!(s.matches("CYLINDRICAL_SURFACE(").count(), 1, "{s}");
    assert_eq!(s.matches("MANIFOLD_SOLID_BREP(").count(), 1);
    assert!(s.contains(",20.)") || s.contains(",20.0)"), "{s}");
    let found = &v["outputs"][0]["shape"]["surfaces"];
    assert_eq!(found["flat"], 2, "{found}");

    let v = run(plate(), out);
    let shape = &v["outputs"][0]["shape"];
    assert_eq!(shape["surfaces"]["cones"], 4, "{shape}");
    // What points refer to is there.
    let s = text(&v, 0);
    let known: std::collections::HashSet<&str> = (s.lines())
        .filter_map(|l| l.split_once('=').map(|p| p.0.trim()))
        .collect();
    for l in s.lines().filter(|l| l.starts_with('#')) {
        let (_, after) = l.split_once('=').unwrap();
        for part in after.split('#').skip(1) {
            let end = part.find(|c: char| !c.is_ascii_digit());
            let id = format!("#{}", &part[..end.unwrap_or(part.len())]);
            assert!(known.contains(id.as_str()), "{id} in {l}");
        }
    }
}

#[test]
fn a_drawing_names_every_hole() {
    let v = run(
        plate(),
        json!([{"kind":"export","format":"drawing","inline":true},
               {"kind":"export","format":"dxf","inline":true,"drawing":{"views":["top"],"sizes":false}}]),
    );
    let svg = text(&v, 0);
    for words in [
        ">4× Ø6 through, sink Ø14 × 90°<",
        ">Ø20 × 6 deep<",
        ">4× R8<",
        ">100<",
        ">60<",
        ">10<",
        "FRONT",
        "stroke-dasharray",
    ] {
        assert!(svg.contains(words), "{words} in {svg}");
    }
    let shape = &v["outputs"][0]["shape"];
    assert_eq!(shape["scale"], "1:1", "{shape}");
    let holes = shape["holes"].as_array().unwrap();
    assert_eq!(holes.len(), 2, "{holes:?}");
    let four = holes.iter().find(|h| h["diameter_mm"] == 6.0).unwrap();
    assert_eq!(four["sink_mm"], 14.0);
    assert!(four.get("depth_mm").is_none());
    assert_eq!(four["out"], json!([0.0, 1.0, 0.0]));
    // Where they are in the scene.
    let at = four["at"].as_array().unwrap();
    assert_eq!(at.len(), 4);
    assert!(at.contains(&json!([1.04, 0.01, 0.02])), "{at:?}");

    // True circles, in life size, and no sizes.
    let dxf = text(&v, 1);
    let lines: Vec<&str> = dxf.lines().collect();
    let mut round = Vec::new();
    for (k, l) in lines.iter().enumerate() {
        if *l == "CIRCLE" {
            let r = lines[k..].chunks(2).find(|c| c.len() > 1 && c[1] == "40");
            round.push(r.and_then(|_| {
                let at = lines[k..].iter().position(|l| *l == "40").unwrap();
                lines[k + at + 1].parse::<f64>().ok()
            }));
        }
    }
    for r in [3.0, 7.0, 10.0] {
        let same = |v: &&Option<f64>| v.is_some_and(|v| (v - r).abs() < 1e-3);
        assert!(round.iter().any(|v| same(&v)), "{r} in {round:?}");
    }
    assert_eq!(lines.iter().filter(|l| **l == "ARC").count(), 4);
    // Nothing else a laser would cut: the plate begins at zero.
    for l in ["TEXT", "SIZES", "FRAME"] {
        let at = dxf.split("ENTITIES").nth(1).unwrap();
        assert!(!at.contains(l), "{l}");
    }
    let values = |code: &str| -> Vec<f64> {
        let at = lines.iter().position(|l| *l == "ENTITIES").unwrap() + 1;
        let pairs = lines[at..].chunks(2).filter(|c| c[0] == code);
        pairs.map(|c| c[1].parse().unwrap()).collect()
    };
    let low = values("10").into_iter().fold(f64::MAX, f64::min);
    let high = values("11").into_iter().fold(f64::MIN, f64::max);
    assert!(
        low.abs() < 0.01 && (high - 100.0).abs() < 0.01,
        "{low} {high}"
    );
}

#[test]
fn the_exact_shape_has_the_true_size() {
    // Areas of a cylinder's faces are not in the answer; its volume, by the mesh, comes near.
    let v = run(
        json!([{"op":"mesh.cylinder","id":"c","radius":0.01,"height":0.1,"segments":64},
               {"op":"node.create","id":"rod","mesh":"c"}]),
        json!([{"kind":"export","format":"step","inline":true}]),
    );
    let volume = v["outputs"][0]["shape"]["volume_cm3"].as_f64().unwrap();
    assert!((volume / (PI * 10.0) - 1.0).abs() < 0.003, "{volume}");
}

fn print(ops: Value, printer: Value) -> Value {
    let v = run(
        ops,
        json!([{"kind":"export","format":"stl","printer":printer}]),
    );
    let p = v["outputs"][0]["shape"]["print"].clone();
    assert!(p.is_object(), "{v}");
    p
}

fn codes(p: &Value) -> Vec<&str> {
    let all = p["issues"].as_array();
    let mut all: Vec<&str> = (all.into_iter().flatten())
        .map(|i| i["code"].as_str().unwrap())
        .collect();
    all.sort_unstable();
    all
}

fn table() -> Value {
    json!([
        {"op":"mesh.box","id":"top","size":[0.06,0.005,0.04]},
        {"op":"mesh.box","id":"leg","size":[0.006,0.03,0.006]},
        {"op":"mesh.boolean","id":"m","operation":"union","base":"top","tools":[
            {"mesh":"leg","translation":[0,-0.017,0],"pattern":{"kind":"grid","count":[2,1,2],"spacing":[0.05,1,0.03]}}]},
        {"op":"node.create","id":"table","mesh":"m","translation":[0,0.032,0]}])
}

#[test]
fn a_table_prints_upside_down() {
    let p = print(table(), json!("prusa_mk4s"));
    assert_eq!(codes(&p), ["OVERHANG"], "{p}");
    assert_eq!(p["issues"][0]["node"], "table");
    assert!(p["issues"][0]["hint"].as_str().unwrap().contains("-Y"));
    let p = print(table(), json!({"name":"Prusa MK4S","turn":true}));
    assert_eq!(p["ok"], true, "{p}");
    assert_eq!(p["turned"], json!([0.0, -1.0, 0.0]));
    assert_eq!(p["on_plate_mm2"], 2400.0);
}

#[test]
fn a_printer_finds_what_goes_wrong() {
    let part = |size: [f64; 3], at: [f64; 3]| {
        json!([{"op":"mesh.box","id":"m","size":size},
               {"op":"node.create","id":"n","mesh":"m","translation":at}])
    };
    let cube = part([0.02; 3], [0.0, 0.01, 0.0]);
    let p = print(cube, json!("bambu_a1"));
    assert!(p["ok"] == true && codes(&p).is_empty(), "{p}");
    assert_eq!(p["thinnest_mm"], 20.0);
    assert_eq!(p["solid_g"], 9.92);
    let long = part([0.3, 0.02, 0.02], [0.0, 0.01, 0.0]);
    assert_eq!(codes(&print(long, json!("bambu_a1_mini"))), ["TOO_BIG"]);
    let sheet = || part([0.03, 0.03, 0.0006], [0.0, 0.015, 0.0]);
    let p = print(sheet(), json!({}));
    assert!(codes(&p).contains(&"THIN_WALL"), "{p}");
    let p = print(sheet(), json!({"nozzle_mm":0.25}));
    assert!(!codes(&p).contains(&"THIN_WALL"), "{p}");

    // One that floats beside another; powder carries it.
    let two = || {
        json!([{"op":"mesh.box","id":"m","size":[0.02,0.02,0.02]},
               {"op":"node.create","id":"n","mesh":"m","translation":[0,0.01,0]},
               {"op":"node.create","id":"up","mesh":"m","translation":[0.04,0.03,0]}])
    };
    let p = print(two(), json!("ender_3"));
    assert_eq!(codes(&p), ["OVERHANG", "STARTS_IN_AIR"], "{p}");
    assert_eq!(p["issues"][1]["node"], "up");
    let p = print(two(), json!({"process":"powder"}));
    assert_eq!(p["ok"], true, "{p}");

    // A short bridge holds, a wide one sags.
    let gate = |wide: f64| {
        json!([{"op":"mesh.box","id":"m","size":[0.05,0.02,0.02]},
               {"op":"mesh.box","id":"hole","size":[wide,0.01,0.03]},
               {"op":"mesh.boolean","id":"g","operation":"difference","base":"m","tools":[{"mesh":"hole","translation":[0,-0.005,0]}]},
               {"op":"node.create","id":"n","mesh":"g","translation":[0,0.01,0]}])
    };
    assert_eq!(print(gate(0.008), json!("ender_3"))["ok"], true);
    assert_eq!(codes(&print(gate(0.03), json!("ender_3"))), ["OVERHANG"]);

    // Resin that cannot get out.
    let shell = json!([{"op":"mesh.box","id":"m","size":[0.03,0.03,0.03]},
        {"op":"mesh.box","id":"in","size":[0.02,0.02,0.02]},
        {"op":"mesh.boolean","id":"h","operation":"difference","base":"m","tools":["in"]},
        {"op":"node.create","id":"n","mesh":"h","translation":[0,0.015,0]}]);
    let p = print(shell, json!("formlabs_form_4"));
    assert_eq!(codes(&p), ["OVERHANG", "TRAPPED"], "{p}");
}

#[test]
fn what_does_not_go_together_is_said() {
    let fails = |out: Value, path: &str| {
        let v = run(table(), json!([out]));
        let e = &v["outputs"][0]["error"];
        assert_eq!(e["code"], "INVALID_VALUE", "{v}");
        assert!(e["path"].as_str().unwrap().ends_with(path), "{e}");
    };
    fails(
        json!({"kind":"export","format":"stl","printer":"foo"}),
        "/printer",
    );
    fails(
        json!({"kind":"export","format":"glb","printer":"ender_3"}),
        "/printer",
    );
    fails(
        json!({"kind":"export","format":"stl","drawing":{}}),
        "/drawing",
    );
    fails(
        json!({"kind":"export","format":"stl","printer":{"nozzle_mm":0}}),
        "/printer/nozzle_mm",
    );
}
