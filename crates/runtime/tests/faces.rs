//! Several materials on one object, by the tags of its faces.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn ask(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn good(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let v = ask(rt, scene, ops, outputs);
    assert_eq!(v["ok"], true, "{v}");
    for o in v["outputs"].as_array().unwrap() {
        assert_eq!(o["ok"], true, "{o}");
    }
    v
}

fn new() -> Runtime {
    Runtime::new(Config::default())
}

/// A blue box with a red lid and green under it.
fn ops() -> Value {
    json!([
        {"op":"mesh.box","id":"b","size":[2,1,1]},
        {"op":"material.create","id":"red","base_color":[1,0,0,1]},
        {"op":"material.create","id":"green","base_color":[0,1,0,1]},
        {"op":"material.create","id":"blue","base_color":[0,0,1,1]},
        {"op":"node.create","id":"box","mesh":"b","material":"blue","materials":{"top":"red","bottom":"green"}}])
}

fn nodes(rt: &Runtime, scene: &str) -> Vec<Value> {
    let v = good(rt, scene, json!([]), json!([{"kind":"inspect"}]));
    let all = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    all.clone()
}

fn file(rt: &Runtime, scene: &str, format: &str) -> Vec<u8> {
    let out = json!([{"kind":"export","format":format,"inline":true}]);
    let v = good(rt, scene, json!([]), out);
    let o = &v["outputs"][0];
    assert!(o["warnings"].is_null(), "{format}: {o}");
    let data = o["artifacts"][0]["data_base64"].as_str().unwrap();
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap()
}

#[test]
fn faces_get_and_lose_materials() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    let has = |want: Value| assert_eq!(nodes(&rt, "s")[0]["materials"], want);
    has(json!({"top":"red","bottom":"green"}));
    let set = |by: Value| {
        good(
            &rt,
            "s",
            json!([{"op":"node.update","id":"box","materials":by}]),
            json!([]),
        );
    };
    set(json!({"top":"blue","left":"red","bottom":null}));
    has(json!({"top":"blue","left":"red"}));
    set(json!(null));
    has(json!(null));

    let bad = |op: Value, code: &str, path: &str, says: &str| {
        let e = ask(&rt, "s", json!([op]), json!([]))["error"].clone();
        assert_eq!(e["code"], code, "{e}");
        assert!(e["path"].as_str().unwrap().ends_with(path), "{e}");
        assert!(e.to_string().contains(says), "{e}");
    };
    bad(
        json!({"op":"node.update","id":"box","materials":{"tpo":"red"}}),
        "UNKNOWN_TAG",
        "materials/tpo",
        "top",
    );
    bad(
        json!({"op":"node.create","id":"n","mesh":"b","materials":{"top":"rde"}}),
        "UNKNOWN_MATERIAL",
        "materials/top",
        "red",
    );
    bad(
        json!({"op":"node.create","id":"n","materials":{"top":"red"}}),
        "INVALID_VALUE",
        "materials",
        "mesh",
    );
    has(json!(null));
    // What is in use is not deleted.
    set(json!({"top":"red"}));
    let v = ask(
        &rt,
        "s",
        json!([{"op":"material.delete","id":"red"}]),
        json!([]),
    );
    assert_eq!(v["ok"], false, "{v}");
}

#[test]
fn any_faces_can_be_named() {
    let rt = new();
    good(
        &rt,
        "s",
        json!([
            {"op":"mesh.sphere","id":"ball","radius":1},
            {"op":"mesh.modify","id":"egg","source":"ball","steps":[
                {"kind":"cut","keep":"both","at":0.2},
                {"kind":"tag","faces":{"where":"p.y - 0.2"},"name":"cap"}]},
            {"op":"material.create","id":"red","base_color":[1,0,0,1]},
            {"op":"node.create","id":"n","mesh":"egg","materials":{"cap":"red"}}]),
        json!([]),
    );
    let n = &nodes(&rt, "s")[0];
    assert_eq!(n["topology"]["closed_manifold"], true, "{n}");
    for name in ["", "all", "a\nb"] {
        let v = ask(
            &rt,
            "s",
            json!([{"op":"mesh.modify","id":"m","source":"ball","steps":[{"kind":"tag","faces":"all","name":name}]}]),
            json!([]),
        );
        assert_eq!(v["error"]["code"], "INVALID_VALUE", "{name:?}: {v}");
    }
}

#[test]
fn files_carry_every_material() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    let want: BTreeSet<&str> = BTreeSet::from(["red", "green", "blue"]);
    let glb = file(&rt, "s", "glb");
    let long = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let g: Value = serde_json::from_slice(&glb[20..20 + long]).unwrap();
    assert_eq!(g["meshes"].as_array().unwrap().len(), 1, "{g}");
    let parts = g["meshes"][0]["primitives"].as_array().unwrap();
    let name = |p: &Value| g["materials"][p["material"].as_u64().unwrap() as usize]["name"].clone();
    let names: Vec<Value> = parts.iter().map(name).collect();
    let got: BTreeSet<&str> = names.iter().map(|n| n.as_str().unwrap()).collect();
    assert_eq!(got, want);

    // Our own file comes back as the one object it was.
    let data = base64::engine::general_purpose::STANDARD.encode(&glb);
    let op = json!({"op":"scene.import","format":"glb","data_base64":data});
    good(&rt, "back", json!([op]), json!([]));
    let (one, two) = (nodes(&rt, "s"), nodes(&rt, "back"));
    assert_eq!(two.len(), 1, "{two:?}");
    assert_eq!(one[0]["materials"], two[0]["materials"]);
    assert_eq!(one[0]["material"], two[0]["material"]);
    assert_eq!(
        one[0]["topology"]["triangles"],
        two[0]["topology"]["triangles"]
    );

    let usd = String::from_utf8(file(&rt, "s", "usda")).unwrap();
    assert_eq!(usd.matches("def GeomSubset").count(), 3, "{usd}");
    let fbx = file(&rt, "s", "fbx");
    let has = |s: &[u8]| fbx.windows(s.len()).any(|w| w == s);
    assert!(has(b"ByPolygon\0") || has(b"ByPolygon"), "no list by face");

    let obj = String::from_utf8(file(&rt, "s", "obj")).unwrap();
    let uses = obj.lines().filter(|l| l.starts_with("usemtl "));
    assert_eq!(
        uses.map(|l| &l[7..]).collect::<BTreeSet<_>>(),
        want,
        "{obj}"
    );
    let faces = obj.lines().filter(|l| l.starts_with("f ")).count();
    assert!(faces == 6 || faces == 12, "{obj}");

    // Files that know no materials have the colours.
    let ply = file(&rt, "s", "ply");
    let head = ply.windows(11).position(|w| w == b"end_header\n").unwrap() + 11;
    let text = String::from_utf8_lossy(&ply[..head]).into_owned();
    let count = text.split("element vertex ").nth(1).unwrap();
    let count: usize = count.lines().next().unwrap().parse().unwrap();
    let sizes = text.lines().take_while(|l| !l.starts_with("element face"));
    let size = |l: &str| match l.split(' ').nth(1) {
        Some("float") => 4,
        Some("uchar") => 1,
        _ => 0,
    };
    let step: usize = sizes.filter(|l| l.starts_with("property")).map(size).sum();
    let seen: BTreeSet<&[u8]> = (0..count)
        .map(|i| &ply[head + (i + 1) * step - 3..][..3])
        .collect();
    assert!(seen.len() == 3, "{text} {seen:?}");
}

#[test]
fn pieces_keep_them() {
    let rt = new();
    let mut all = ops();
    all.as_array_mut()
        .unwrap()
        .push(json!({"op":"node.break","id":"box","pieces":5,"seed":3}));
    let v = ask(&rt, "s", all, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    let bits: Vec<Value> = nodes(&rt, "s")
        .into_iter()
        .filter(|n| n["id"] != "box" && !n["mesh"].is_null())
        .collect();
    assert_eq!(bits.len(), 5, "{bits:?}");
    let with = |m: &str| {
        bits.iter()
            .filter(|b| b["materials"].to_string().contains(m))
            .count()
    };
    assert!(with("red") >= 2 && with("green") >= 2, "{bits:?}");
}

/// Other programs know no tags: the faces are then called as their materials.
#[test]
fn files_from_elsewhere_come_in_as_one_object() {
    let rt = new();
    good(&rt, "s", ops(), json!([]));
    let one = nodes(&rt, "s");
    let glb = file(&rt, "s", "glb");
    let long = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let text = String::from_utf8(glb[20..20 + long].to_vec()).unwrap();
    // The same length, so that the file stays whole.
    let plain = text.replace("engine3d_face_tags", "somebody_face_tags");
    assert_ne!(text, plain);
    let glb = [&glb[..20], plain.as_bytes(), &glb[20 + long..]].concat();
    for (name, bytes) in [
        ("glb", glb),
        ("fbx", file(&rt, "s", "fbx")),
        ("usd", file(&rt, "s", "usdz")),
    ] {
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let op = json!({"op":"scene.import","format":name,"data_base64":data});
        good(&rt, name, json!([op]), json!([]));
        let two = nodes(&rt, name);
        let with: Vec<&Value> = two.iter().filter(|n| !n["mesh"].is_null()).collect();
        assert_eq!(with.len(), 1, "{name}: {two:?}");
        let n = with[0];
        assert_eq!(
            one[0]["topology"]["triangles"], n["topology"]["triangles"],
            "{name}"
        );
        assert_eq!(n["topology"]["closed_manifold"], true, "{name}: {n}");
        let mut all: BTreeSet<String> = BTreeSet::from([n["material"].to_string()]);
        all.extend(
            n["materials"]
                .as_object()
                .unwrap()
                .values()
                .map(Value::to_string),
        );
        assert_eq!(all.len(), 3, "{name}: {n}");
        // Taking one of them by its tag works.
        let tag = n["materials"].as_object().unwrap().keys().next().unwrap();
        let id = &n["id"];
        good(
            &rt,
            name,
            json!([
                {"op":"material.create","id":"other","base_color":[0,0,0,1]},
                {"op":"node.update","id":id,"materials":{tag:"other"}}
            ]),
            json!([]),
        );
    }
}

/// How smooth a mesh is shaded goes through every file.
#[test]
fn facets_and_smooth_edges_come_back() {
    let rt = new();
    // The faces of the ball meet at less than the usual 40 degrees, those of the coarse one at more.
    let ball = |id: &str, source: &str, deg: f64| {
        let step = json!({"kind":"shade","smooth_deg":deg});
        json!({"op":"mesh.modify","id":id,"source":source,"steps":[step]})
    };
    let mut all = vec![
        json!({"op":"mesh.sphere","id":"ball","radius":0.5,"segments":12,"rings":8}),
        json!({"op":"mesh.sphere","id":"coarse","radius":0.5,"segments":6,"rings":4}),
        ball("facets", "ball", 0.0),
        ball("round", "coarse", 180.0),
    ];
    for m in ["ball", "facets", "round"] {
        all.push(json!({"op":"node.create","id":format!("n_{m}"),"mesh":m}));
    }
    good(&rt, "s", json!(all), json!([]));
    let degs = |scene: &str| -> Vec<Option<f32>> {
        let s = rt.session(scene).lock().unwrap().snapshot();
        let of = |n: &str| {
            let node = &s.nodes[&format!("n_{n}")];
            s.meshes[node.mesh.as_ref().unwrap()].mesh.smooth_deg
        };
        ["ball", "facets", "round"].map(of).to_vec()
    };
    assert_eq!(degs("s"), [None, Some(0.0), Some(180.0)]);
    for (name, kind) in [("glb", "glb"), ("fbx", "fbx"), ("usda", "usd")] {
        let data = base64::engine::general_purpose::STANDARD.encode(file(&rt, "s", name));
        let op = json!({"op":"scene.import","format":kind,"data_base64":data});
        good(&rt, name, json!([op]), json!([]));
        assert_eq!(degs(name), degs("s"), "{name}");
    }
    let more = json!([
        {"op":"mesh.subdivide","id":"fine","source":"facets"},
        {"op":"mesh.modify","id":"half","source":"facets","steps":[{"kind":"cut","keep":"+y"}]}
    ]);
    good(&rt, "s", more, json!([]));
    let s = rt.session("s").lock().unwrap().snapshot();
    for m in ["fine", "half"] {
        assert_eq!(s.meshes[m].mesh.smooth_deg, Some(0.0), "{m}");
    }
}
