//! What goes into a file and what does not: single parts, named clips, exact solids, and a scene
//! check that stays readable.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    v
}

fn bytes(v: &Value, k: usize) -> Vec<u8> {
    let o = &v["outputs"][k];
    assert_eq!(o["ok"], true, "{o}");
    let b64 = o["artifacts"][0]["data_base64"].as_str().unwrap();
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap()
}

/// The JSON of a GLB, and its numbers.
fn glb(v: &Value, k: usize) -> (Value, Vec<u8>) {
    let b = bytes(v, k);
    let n = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
    let doc = serde_json::from_slice(&b[20..20 + n]).unwrap();
    (doc, b[28 + n..].to_vec())
}

fn floats(doc: &Value, bin: &[u8], accessor: &Value) -> Vec<f32> {
    let a = &doc["accessors"][accessor.as_u64().unwrap() as usize];
    let v = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
    let at = v["byteOffset"].as_u64().unwrap() as usize;
    let len = v["byteLength"].as_u64().unwrap() as usize;
    let four = bin[at..at + len].chunks_exact(4);
    four.map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

fn chest() -> Value {
    json!([
        {"op":"mesh.box","id":"small","size":[1,0.5,0.6]},
        {"op":"mesh.sphere","id":"unused","radius":1,"segments":64,"rings":32},
        {"op":"material.create","id":"wood","base_color":[0.4,0.2,0.1,1]},
        {"op":"material.create","id":"red","base_color":[1,0,0,1]},
        {"op":"node.create","id":"room","translation":[5,0,0]},
        {"op":"node.create","id":"chest","parent":"room","mesh":"small","material":"wood"},
        {"op":"node.create","id":"lid","parent":"chest","mesh":"small","material":"wood","translation":[0,0.5,0]},
        {"op":"node.create","id":"flag","mesh":"small","material":"red"},
        {"op":"light.sun","id":"sun","elevation_deg":40,"azimuth_deg":10},
        {"op":"track.set","node":"flag","path":"translation","keys":[[0,[0,0,0]],[60,[0,6,0]]]},
        {"op":"track.set","node":"lid","path":"rotation_euler_deg","keys":[[60,[0,0,0]],[90,[-90,0,0]],[120,[-90,0,0]]]}
    ])
}

#[test]
fn meshes_that_nothing_shows_stay_out_of_the_file() {
    let rt = Runtime::new(Config::default());
    let out = json!([{"kind":"export","format":"glb","inline":true}]);
    let v = run(&rt, "a", chest(), out.clone());
    assert!(bytes(&v, 0).len() < 9000, "{}", bytes(&v, 0).len());
    // Hidden ones too.
    let v = run(
        &rt,
        "a",
        json!([{"op":"node.create","id":"ball","mesh":"unused","visible":false}]),
        out,
    );
    assert!(bytes(&v, 0).len() < 9000);
}

#[test]
fn one_part_can_be_written_alone() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        "a",
        chest(),
        json!([{"kind":"export","format":"glb","inline":true,"nodes":["chest"]},
               {"kind":"export","format":"usda","inline":true,"nodes":["flag"]},
               {"kind":"export","format":"fbx","nodes":["chest"]},
               {"kind":"export","format":"glb","nodes":["chets"]}]),
    );
    let (doc, _) = glb(&v, 0);
    let names: Vec<&str> = (doc["nodes"].as_array().unwrap().iter())
        .filter_map(|n| n["name"].as_str())
        .collect();
    assert_eq!(names, ["room", "chest", "lid"]);
    assert_eq!(doc["materials"].as_array().unwrap().len(), 1);
    assert_eq!(
        doc["animations"][0]["channels"].as_array().unwrap().len(),
        1
    );
    let usd = String::from_utf8(bytes(&v, 1)).unwrap();
    assert!(usd.contains("flag") && !usd.contains("chest"));
    assert_eq!(v["outputs"][2]["ok"], true, "{v}");
    assert_eq!(
        v["outputs"][3]["error"]["path"], "/outputs/3/nodes/0",
        "{v}"
    );
}

#[test]
fn a_skinned_part_brings_its_joints() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op":"mesh.box","id":"bar","size":[0.2,2,0.2]},
        {"op":"node.create","id":"rig"},
        {"op":"node.create","id":"low","parent":"rig","translation":[0,-1,0]},
        {"op":"node.create","id":"high","parent":"low","translation":[0,1,0]},
        {"op":"node.create","id":"body","mesh":"bar"},
        {"op":"node.create","id":"other","mesh":"bar"},
        {"op":"skin.create","id":"sk","node":"body","joints":["low","high"]},
        {"op":"track.set","node":"high","path":"rotation_euler_deg","keys":[[0,[0,0,0]],[30,[0,0,40]]]}]);
    let v = run(
        &rt,
        "s",
        ops,
        json!([{"kind":"export","format":"glb","inline":true,"nodes":["body"]}]),
    );
    let (doc, _) = glb(&v, 0);
    assert_eq!(doc["nodes"].as_array().unwrap().len(), 4);
    assert_eq!(doc["skins"][0]["joints"].as_array().unwrap().len(), 2);
    assert_eq!(
        doc["animations"][0]["channels"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn clips_have_names_and_begin_at_nothing() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        "a",
        chest(),
        json!([{"kind":"export","format":"glb","inline":true,"clips":{
            "rise":[15,45], "open":{"from":60,"to":90,"nodes":["chest"]}}}]),
    );
    let (doc, bin) = glb(&v, 0);
    let all = doc["animations"].as_array().unwrap();
    assert_eq!(all.len(), 2);
    let of = |name: &str| {
        let a = all.iter().find(|a| a["name"] == name).unwrap();
        // Only what moves, not the lid that lies still.
        assert_eq!(a["channels"].as_array().unwrap().len(), 1, "{a}");
        let s = &a["samplers"][0];
        (
            floats(&doc, &bin, &s["input"]),
            floats(&doc, &bin, &s["output"]),
        )
    };
    let (t, y) = of("rise");
    assert_eq!((t[0], t[t.len() - 1]), (0.0, 1.0));
    assert!(
        (y[1] - 1.5).abs() < 1e-5 && (y[y.len() - 2] - 4.5).abs() < 1e-5,
        "{y:?}"
    );
    let (t, q) = of("open");
    assert_eq!((t[0], t[t.len() - 1]), (0.0, 1.0));
    assert!((q[q.len() - 4] + 0.5f32.sqrt()).abs() < 1e-4, "{q:?}");
    for (clips, says) in [
        (json!({"x":[40,20]}), "later"),
        (json!({"x":[300,320],"y":[0,10]}), "nothing moves"),
        (json!({"x":{"from":0,"to":9,"nodes":["nobody"]}}), "nobody"),
    ] {
        // After its end the flag stands high: that is motion too, so ask the chest.
        let clips = match says {
            "nothing moves" => json!({"x":{"from":0,"to":20,"nodes":["chest"]}}),
            _ => clips,
        };
        let v = run(
            &rt,
            "a",
            json!([]),
            json!([{"kind":"export","format":"glb","clips":clips}]),
        );
        let e = &v["outputs"][0]["error"];
        assert!(e["message"].as_str().unwrap().contains(says), "{v}");
        assert_eq!(e["path"], "/outputs/0/clips/x", "{v}");
    }
}

#[test]
fn a_closed_part_is_printed_exactly_as_it_is() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op":"mesh.cylinder","id":"pin","radius":0.0397,"height":0.065,"segments":64},
        {"op":"mesh.box","id":"bar","size":[0.2,0.02,0.02]},
        {"op":"node.create","id":"piston","mesh":"pin"},
        {"op":"node.create","id":"rod","mesh":"bar"}]);
    let v = run(
        &rt,
        "p",
        ops,
        json!([{"kind":"export","format":"stl","nodes":["piston"]},
               {"kind":"export","format":"stl","nodes":["piston"],"solid":true},
               {"kind":"export","format":"stl","solid":true},
               {"kind":"export","format":"stl","nodes":["piston"],"solid":true,"detail":60}]),
    );
    let shape = |k: usize| v["outputs"][k]["shape"].clone();
    assert_eq!(shape(0), shape(1), "{v}");
    // As it lies in the file: the axis of the cylinder up.
    assert_eq!(shape(0)["size_mm"], json!([79.4, 79.4, 65.0]));
    let size = shape(2)["size_mm"].clone();
    assert_eq!(size, json!([200.0, 79.4, 65.0]));
    assert_eq!(shape(2)["closed"], true);
    assert!(shape(2)["triangles"].as_u64().unwrap() < 2000);
    // Asked for cells, it is made of cells.
    assert!(shape(3)["triangles"].as_u64().unwrap() > 5000);
}

#[test]
fn a_check_of_things_in_the_air_is_short() {
    let rt = Runtime::new(Config::default());
    let mut ops = vec![
        json!({"op":"mesh.box","id":"plank","size":[0.3,0.1,1]}),
        json!({"op":"node.create","id":"bridge","translation":[0,8,0]}),
    ];
    for i in 0..40 {
        let own = json!({"op":"node.create","id":format!("p{i}"),"mesh":"plank","parent":"bridge","translation":[0.25 * i as f64,0,0]});
        let loose = json!({"op":"node.create","id":format!("q{i}"),"mesh":"plank","translation":[0.25 * i as f64,4,0]});
        ops.extend([own, loose]);
    }
    let v = run(
        &rt,
        "c",
        json!(ops),
        json!([{"kind":"check","floor":false},{"kind":"check","floor":3.95},{"kind":"check"}]),
    );
    let issues = |k: usize| {
        v["outputs"][k]["check"]["issues"]
            .as_array()
            .unwrap()
            .clone()
    };
    let count = |k: usize, code: &str, severity: &str| {
        let all = issues(k);
        all.iter()
            .filter(|i| i["code"] == code && i["severity"] == severity)
            .count()
    };
    assert_eq!(
        count(0, "FLOATING", "warning") + count(0, "BELOW_FLOOR", "warning"),
        0
    );
    // Ten and how many more; those of one bridge are no more than a remark.
    assert_eq!(count(0, "INTERSECTING", "warning"), 11);
    let all = issues(0);
    let more = all
        .iter()
        .filter(|i| i["message"].as_str().unwrap().starts_with("29 more"));
    assert_eq!(more.count(), 2, "{all:?}");
    assert_eq!(
        count(1, "FLOATING", "warning"),
        1,
        "the loose ones stand on it"
    );
    assert_eq!(count(2, "FLOATING", "warning"), 2);
}

/// A hand held before the belly does not take the belly along.
#[test]
fn skin_follows_only_bones_inside_it() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        // One body: a slab, and an arm that comes out of its top and hangs down before it.
        {"op":"mesh.sculpt","id":"body","detail":60,"blend":0.02,"parts":[
            {"at":[0,0,0],"radius":0.3},
            {"at":[0,0.2,0],"to":[0,0.35,0.42],"radius":0.07},
            {"at":[0,0.35,0.42],"to":[0,-0.1,0.44],"radius":0.07}]},
        {"op":"node.create","id":"hips"},
        {"op":"node.create","id":"chest","parent":"hips","translation":[0,0.15,0]},
        {"op":"node.create","id":"arm","parent":"chest","translation":[0,0.2,0.42]},
        {"op":"node.create","id":"hand","parent":"arm","translation":[0,-0.45,0.02]},
        {"op":"node.create","id":"one","mesh":"body"},
        {"op":"skin.create","id":"sk","node":"one","joints":["hips","chest","arm","hand"]},
        {"op":"node.update","id":"arm","rotation_euler_deg":[-80,0,0]}]);
    let v = run(
        &rt,
        "b",
        ops,
        json!([{"kind":"export","format":"obj","inline":true},{"kind":"inspect"}]),
    );
    let text = String::from_utf8(bytes(&v, 0)).unwrap();
    let points: Vec<Vec<f64>> = text
        .lines()
        .filter_map(|l| l.strip_prefix("v "))
        .map(|l| l.split(' ').take(3).map(|n| n.parse().unwrap()).collect())
        .collect();
    // The belly, lowest before the hand, is still round and at its place.
    let belly = points
        .iter()
        .filter(|p| p[1] < 0.0 && p[2] > 0.0 && p[2] < 0.35);
    let off = belly.map(|p| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - 0.3);
    let worst = off.fold(0.0, |a: f64, b| a.max(b.abs()));
    assert!(worst < 0.012, "{worst}");
    // The hand has gone up and forward.
    assert!(points.iter().any(|p| p[2] > 0.8), "it follows its own");
}
