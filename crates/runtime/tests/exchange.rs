//! FBX and USD files through whole requests: what goes out comes back, what other
//! programs wrote is read, and what is damaged is refused.

use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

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

fn base64(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap();
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

/// The scene in a format, with what was said about it.
fn export(rt: &Runtime, scene: &str, format: &str) -> (Value, Value) {
    let out = json!([{"kind":"export","format":format,"inline":true}]);
    let v = good(rt, scene, json!([]), out);
    let o = &v["outputs"][0];
    (o["artifacts"].clone(), o["warnings"].clone())
}

/// A file written and read back into a scene of its own.
fn again(rt: &Runtime, scene: &str, format: &str) -> Value {
    let (files, _) = export(rt, scene, format);
    let op = json!({"op":"scene.import","format":format,"lights_and_cameras":true,
        "data_base64":files[0]["data_base64"]});
    good(rt, format, json!([op]), json!([]))
}

fn looks(rt: &Runtime, scene: &str, frames: &[i64]) -> Vec<Value> {
    let outs: Vec<Value> = frames
        .iter()
        .map(|f| json!({"kind":"inspect","frame":f}))
        .collect();
    let v = good(rt, scene, json!([]), json!(outs));
    let all = v["outputs"].as_array().unwrap();
    all.iter().map(|o| o["inspect"].clone()).collect()
}

fn list(v: &Value) -> Vec<f64> {
    let v = v.as_array().map_or(&[][..], |v| v);
    v.iter().map(|x| x.as_f64().unwrap()).collect()
}

fn by_id(v: &Value) -> BTreeMap<String, Value> {
    let all = v.as_array().map_or(&[][..], |v| v).iter();
    all.map(|n| (n["id"].as_str().unwrap().to_owned(), n.clone()))
        .collect()
}

#[track_caller]
fn near(a: &[f64], b: &[f64], by: f64, what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: {a:?} {b:?}");
    let far = a.iter().zip(b).map(|(a, b)| (a - b).abs());
    assert!(far.fold(0.0, f64::max) <= by, "{what}: {a:?} is not {b:?}");
}

fn unit(v: &[f64]) -> Vec<f64> {
    let l = v.iter().map(|v| v * v).sum::<f64>().sqrt();
    v.iter().map(|v| v / l).collect()
}

/// Everything that `inspect` tells of two scenes is the same.
fn same(rt: &Runtime, a: &str, b: &str, frames: &[i64], still_lights: bool) {
    // Blender goes straight from one turn to the next and not along the arc.
    let by = if b == "blend" { 1e-4 } else { 1e-5 };
    let (one, two) = (looks(rt, a, frames), looks(rt, b, frames));
    for ((one, two), f) in one.iter().zip(&two).zip(frames) {
        let (n, mut m) = (by_id(&one["nodes"]), by_id(&two["nodes"]));
        // There the bones of a skin are in an object of their own.
        m.retain(|id, _| b != "blend" || !id.ends_with("_rig"));
        assert_eq!(n.keys().collect::<Vec<_>>(), m.keys().collect::<Vec<_>>());
        for (id, n) in &n {
            let what = format!("{b}, {id} at frame {f}");
            let m = &m[id];
            let at = "world_translation";
            // A skinned mesh stands where its joints put it.
            if n["world_bounds"].is_null() {
                near(&list(&m[at]), &list(&n[at]), by, &what);
            }
            for k in ["min", "max"] {
                let (n, m) = (&n["world_bounds"][k], &m["world_bounds"][k]);
                near(&list(m), &list(n), by, &what);
            }
            for k in ["faces", "vertices", "genus", "closed_manifold"] {
                assert_eq!(n["topology"][k], m["topology"][k], "{what}: {k}");
            }
        }
        let (n, m) = (by_id(&one["cameras"]), by_id(&two["cameras"]));
        assert_eq!(n.len(), m.len());
        for (id, n) in &n {
            let m = &m[id];
            near(&list(&m["eye"]), &list(&n["eye"]), by, id);
            let way = |c: &Value| {
                let (e, t) = (list(&c["eye"]), list(&c["target"]));
                unit(&[t[0] - e[0], t[1] - e[1], t[2] - e[2]])
            };
            near(&way(m), &way(n), by, id);
            let fov = |c: &Value| c["vertical_fov_deg"].as_f64().unwrap();
            near(&[fov(m)], &[fov(n)], 1e-4, id);
        }
        if still_lights || *f == frames[0] {
            let (n, m) = (by_id(&one["lights"]), by_id(&two["lights"]));
            assert_eq!(n.keys().collect::<Vec<_>>(), m.keys().collect::<Vec<_>>());
            for (id, n) in &n {
                assert_eq!(n["kind"], m[id]["kind"]);
                for k in ["position", "direction", "size"] {
                    near(&list(&m[id][k]), &list(&n[k]), by, &format!("{id} {k}"));
                }
            }
        }
    }
}

/// The glTF text inside a GLB.
fn gltf(rt: &Runtime, scene: &str) -> Value {
    let (files, _) = export(rt, scene, "glb");
    let glb = base64(&files[0]["data_base64"]);
    let long = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + long]).unwrap()
}

fn close(a: &Value, b: &Value, what: &str) {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            assert!((a - b).abs() <= 2e-4 * a.abs().max(1.0), "{what}: {a} {b}");
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{what}");
            let all = a.iter().zip(b).enumerate();
            all.for_each(|(i, (a, b))| close(a, b, &format!("{what}/{i}")));
        }
        (Value::Object(a), Value::Object(b)) => {
            let keys = |m: &serde_json::Map<String, Value>| {
                let mut k: Vec<String> = m.keys().cloned().collect();
                k.sort();
                k
            };
            assert_eq!(keys(a), keys(b), "{what}");
            for (k, a) in a.iter().filter(|(k, _)| *k != "index" && *k != "source") {
                close(a, &b[k], &format!("{what}/{k}"));
            }
        }
        _ => assert_eq!(a, b, "{what}"),
    }
}

fn stage() -> Value {
    json!([
        {"op":"texture.create","id":"tiles","pattern":{"kind":"bricks","repeat":2}},
        {"op":"material.create","id":"red","base_color":[0.8,0.1,0.05,1],"roughness":0.3},
        {"op":"material.create","id":"gold","base_color":[0.9,0.7,0.2,1],"metallic":0.9,"roughness":0.15},
        {"op":"material.create","id":"glass","transmission":1,"roughness":0.1,"ior":1.4},
        {"op":"material.create","id":"lamp","emissive":[4,3,1]},
        {"op":"material.create","id":"floor","base_color_texture":"tiles","base_color":[0.9,0.8,0.7,1]},
        {"op":"mesh.box","id":"box_m","size":[1,2,0.5]},
        {"op":"mesh.sphere","id":"ball_m","radius":0.3},
        {"op":"mesh.plane","id":"floor_m","size":[6,6]},
        {"op":"mesh.cylinder","id":"stick_m","radius":0.1,"height":2,"rings":6},
        {"op":"mesh.shapes","id":"face_m","source":"ball_m","shapes":{
            "up":[{"at":[0,0.3,0],"radius":0.2,"move":[0,0.2,0]}],
            "wide":[{"at":[0,0,0],"radius":2,"scale":[1.5,1,1]}]}},
        {"op":"node.create","id":"ground","mesh":"floor_m","material":"floor"},
        // A mesh with things under it, that turns, is off centre and has uneven sides.
        {"op":"node.create","id":"cart","mesh":"box_m","material":"red","translation":[1,1,0],
            "rotation_euler_deg":[20,30,40],"scale":[1,1.5,1]},
        {"op":"node.create","id":"rider","parent":"cart","mesh":"ball_m","material":"gold","translation":[0,1.4,0]},
        {"op":"node.create","id":"twin","mesh":"ball_m","material":"glass","translation":[-1,1,1]},
        {"op":"node.create","id":"my head","mesh":"face_m","material":"lamp","translation":[-2,1,0]},
        {"op":"node.create","id":"nose","parent":"my head","translation":[0,0,0.3]},
        {"op":"node.create","id":"low","translation":[2,0,1]},
        {"op":"node.create","id":"top","parent":"low","translation":[0,1,0]},
        {"op":"node.create","id":"stick","mesh":"stick_m","material":"red","translation":[2,1,1]},
        {"op":"skin.create","id":"sk","node":"stick","joints":["low","top"]},
        {"op":"track.set","node":"top","path":"rotation_euler_deg","keys":[[0,[0,0,0]],[10,[80,0,0]],[20,[80,0,170]]]},
        {"op":"track.set","node":"low","path":"translation","keys":[[0,[2,0,1]],[20,[2,1,1]]]},
        {"op":"track.set","node":"cart","path":"translation","keys":[[5,[1,1,0]],[15,[3,1,0]]]},
        {"op":"track.set","node":"twin","path":"scale","interpolation":"step","keys":[[0,[1,1,1]],[10,[2,2,2]]]},
        {"op":"shape.set","node":"my head","weights":{"wide":0.5},"keys":{"up":[[0,0],[10,1]]}},
        {"op":"camera.look_at","id":"cam","eye":[4,3,6],"target":[0,1,0],"vertical_fov_deg":33},
        {"op":"light.sun","id":"sun","elevation_deg":40,"azimuth_deg":30},
        {"op":"light.point","id":"bulb","position":[0,3,1],"lumens":800,"color":[1,0.8,0.6],"shadows":false},
        {"op":"light.spot","id":"beam","position":[2,4,1],"direction":[-1,-2,0.5],"lumens":900,"angle_deg":40,"blend":0.25},
        {"op":"light.area","id":"panel","position":[-2,3,1],"direction":[1,-1,-0.5],"size":[0.6,1.7],"lumens":2000}
    ])
}

#[test]
fn a_whole_scene_goes_out_and_comes_back() {
    let rt = Runtime::new(Config::default());
    good(&rt, "s", stage(), json!([]));
    let want = gltf(&rt, "s");
    for format in ["fbx", "usda", "usdz", "blend"] {
        let v = again(&rt, "s", format);
        // The picture of a text file lies beside it, so by itself it has none.
        let alone = json!(["scene.import: picture 'tiles': not found; left out"]);
        let said = if format == "usda" { alone } else { json!([]) };
        assert_eq!(v["warnings"], said, "{format}: {v}");
        // Frame 9.5 would be on the way of a jump, 9 is just before it.
        same(&rt, "s", format, &[0, 3, 9, 10, 17, 20], true);
        let have = gltf(&rt, format);
        for part in ["materials", "extensions"] {
            let (want, have) = (&want[part], &have[part]);
            let name = |v: &Value| v["name"].as_str().unwrap_or("").to_owned();
            match (want, have) {
                (Value::Array(w), Value::Array(h)) => {
                    let h: BTreeMap<String, &Value> = h.iter().map(|m| (name(m), m)).collect();
                    for w in w {
                        // FBX has no number to multiply a picture with: it is made anew.
                        let own = format == "usdz" || name(w) != "floor";
                        if own {
                            close(w, h[&name(w)], &format!("{format} {}", name(w)));
                        }
                    }
                }
                _ => close(want, have, &format!("{format} {part}")),
            }
        }
    }
}

#[test]
fn files_are_the_same_every_time() {
    for format in ["fbx", "usda", "usdz", "blend"] {
        let make = || {
            let rt = Runtime::new(Config::default());
            good(&rt, "s", stage(), json!([]));
            export(&rt, "s", format).0
        };
        assert_eq!(make(), make(), "{format}");
    }
}

#[test]
fn cloth_moves_in_every_format() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op":"mesh.plane","id":"sheet","size":[1,1],"divisions":6},
        {"op":"node.create","id":"flag","mesh":"sheet","translation":[0,2,0]},
        {"op":"mesh.drape","id":"hung","node":"flag","pin_side":"+x","to":15}
    ]);
    let v = ask(&rt, "s", ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    for format in ["fbx", "usda", "usdz", "blend"] {
        again(&rt, "s", format);
        same(&rt, "s", format, &[0, 4, 9, 14], true);
    }
}

#[test]
fn a_blend_file_keeps_what_changes_in_materials_and_lamps() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op":"texture.create","id":"tiles","pattern":{"kind":"bricks","repeat":2}},
        {"op":"material.create","id":"m","base_color_texture":"tiles","base_color":[1,1,1,1]},
        {"op":"material.create","id":"glow","emissive":[2,1,0]},
        {"op":"material.create","id":"sign","emissive":[1,1,1],"emissive_texture":"tiles"},
        {"op":"mesh.box","id":"b"},
        {"op":"node.create","id":"one","mesh":"b","material":"m"},
        {"op":"node.create","id":"two","mesh":"b","material":"glow","translation":[2,0,0]},
        {"op":"node.create","id":"three","mesh":"b","material":"sign","translation":[-2,0,0]},
        {"op":"value.animate","id":"sign","keys":{"emissive":[[0,[0,1,0]],[20,[4,0,1]]]}},
        {"op":"light.point","id":"bulb","position":[0,3,1],"lumens":800},
        {"op":"value.animate","id":"m","keys":{"base_color":[[0,[1,0,0,1]],[20,[0,0,1,1]]],"roughness":[[0,0.2],[20,0.8]]}},
        {"op":"value.animate","id":"glow","keys":{"emissive":[[0,[2,1,0]],[20,[0,3,1]]]}},
        {"op":"value.animate","id":"bulb","keys":{"lumens":[[0,800],[20,100]]}},
        // It stays where its keys put it, which is not where the node is at rest.
        {"op":"track.set","node":"two","path":"translation","keys":[[0,[5,0,0]],[20,[5,0,0]]]}
    ]);
    good(&rt, "s", ops, json!([]));
    again(&rt, "s", "blend");
    same(&rt, "s", "blend", &[0, 10, 20], true);
    let at = |scene: &str, frame: f64| {
        let s = rt.session(scene);
        let s = s.lock().unwrap().snapshot();
        let s = serde_json::to_value(&*s.posed(Some(frame))).unwrap();
        json!([
            s["materials"]["m"]["base_color"],
            s["materials"]["m"]["roughness"],
            s["materials"]["glow"]["emissive"],
            s["materials"]["sign"]["emissive"],
            s["lights"]["bulb"]
        ])
    };
    for f in [0.0, 5.0, 13.0, 20.0] {
        close(&at("s", f), &at("blend", f), &format!("frame {f}"));
    }
}

/// Two meshes that were bound to the same joints in different poses. A program that keeps one
/// such pose for each joint needs a joint of its own for each.
#[test]
fn skins_that_disagree_about_a_joint_get_one_each_in_fbx() {
    let rt = Runtime::new(Config::default());
    let tube = json!({"radius":0.1,"height":2,"segments":12,"rings":16});
    let skin = |id: &str| {
        [
            json!({"op":"node.create","id":id,"mesh":"tube","translation":[0,1,0]}),
            json!({"op":"skin.create","id":format!("{id}_skin"),"node":id,"joints":["hip","knee"]}),
        ]
    };
    let mut mesh = json!({"op":"mesh.cylinder","id":"tube"});
    let own = mesh.as_object_mut().unwrap();
    own.extend(tube.as_object().unwrap().clone());
    let mut ops = vec![
        mesh,
        json!({"op":"node.create","id":"hip"}),
        json!({"op":"node.create","id":"knee","parent":"hip","translation":[0,1,0]}),
    ];
    ops.extend(skin("bare"));
    ops.push(json!({"op":"node.update","id":"knee","rotation_euler_deg":[0,0,30]}));
    ops.extend(skin("trousers"));
    ops.push(
        json!({"op":"track.set","node":"knee","path":"rotation_euler_deg",
        "keys":[[0,[0,0,0]],[30,[0,0,90]]]}),
    );
    good(&rt, "s", json!(ops), json!([]));
    again(&rt, "s", "fbx");
    let (a, b) = (looks(&rt, "s", &[0, 20]), looks(&rt, "fbx", &[0, 20]));
    for (a, b) in a.iter().zip(&b) {
        let (a, b) = (by_id(&a["nodes"]), by_id(&b["nodes"]));
        let twins: Vec<&String> = b.keys().filter(|k| k.ends_with("__2")).collect();
        assert_eq!(twins, ["knee__2"]);
        for id in ["bare", "trousers"] {
            for end in ["min", "max"] {
                let of = |n: &BTreeMap<String, Value>| list(&n[id]["world_bounds"][end]);
                near(&of(&a), &of(&b), 1e-4, id);
            }
        }
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("engine3d_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn pictures_lie_beside_a_text_file_and_inside_a_package() {
    let dir = temp("beside");
    let rt = Runtime::new(Config {
        output_root: Some(dir.clone()),
        asset_root: Some(dir.clone()),
        ..Config::default()
    });
    good(&rt, "s", stage(), json!([]));
    let outs = json!([{"kind":"export","format":"usda","path":"to/room.usda"},
        {"kind":"export","format":"usdz","path":"to/room.usdz"}]);
    let v = good(&rt, "s", json!([]), outs);
    let paths = v["outputs"][0]["artifacts"].as_array().unwrap();
    assert_eq!(paths.len(), 2, "{v}");
    assert!(dir.join("to/room_textures/tiles.png").is_file());
    let text = std::fs::read_to_string(dir.join("to/room.usda")).unwrap();
    assert!(text.contains("@./room_textures/tiles.png@"));

    // Read from where it lies, the picture is found.
    let op = json!({"op":"scene.import","path":"to/room.usda"});
    let v = good(&rt, "b", json!([op]), json!([]));
    let w = v["warnings"].to_string();
    assert!(
        w.contains("lights_and_cameras") && !w.contains("not found"),
        "{w}"
    );
    assert!(!gltf(&rt, "b")["textures"].as_array().unwrap().is_empty());

    // Each file of the package is stored as it is and starts at a multiple of 64.
    let zip = std::fs::read(dir.join("to/room.usdz")).unwrap();
    let (mut at, mut names) = (0, Vec::new());
    while zip[at..].starts_with(b"PK\x03\x04") {
        let two = |i: usize| usize::from(u16::from_le_bytes([zip[at + i], zip[at + i + 1]]));
        let size = u32::from_le_bytes(zip[at + 18..at + 22].try_into().unwrap()) as usize;
        assert_eq!(two(8), 0, "stored");
        let name = String::from_utf8(zip[at + 30..at + 30 + two(26)].to_vec()).unwrap();
        let start = at + 30 + two(26) + two(28);
        assert_eq!(start % 64, 0, "{name}");
        names.push(name);
        at = start + size;
    }
    assert_eq!(names, ["room.usdc", "textures/tiles.png"]);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Written by Blender 4.0.2 from a scene that `scripts/fixtures/blender_box.py` makes; the
/// numbers are what Blender said about that scene.
#[test]
fn a_file_from_blender_stands_where_blender_has_it() {
    let bytes = include_bytes!("data/blender_box.fbx");
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let rt = Runtime::new(Config::default());
    let op =
        json!({"op":"scene.import","format":"fbx","data_base64":data,"lights_and_cameras":true});
    good(&rt, "s", json!([op]), json!([]));
    let seen = looks(&rt, "s", &[0, 5, 10]);
    let want = [
        (
            0,
            "box",
            [0.28513, 2.36416, -2.64151],
            [1.71487, 3.63584, -1.35849],
        ),
        (
            0,
            "ball",
            [0.93216, 3.68262, -2.21707],
            [1.46037, 4.26772, -1.71224],
        ),
        (0, "stick", [-2.2, 0.0, -0.2], [-1.8, 2.0, 0.2]),
        (
            1,
            "box",
            [1.78513, 2.36416, -2.64151],
            [3.21487, 3.63584, -1.35849],
        ),
        (
            1,
            "ball",
            [2.41579, 3.53634, -2.21984],
            [2.97674, 4.414, -1.70947],
        ),
        (1, "stick", [-2.2, 0.0, -0.2], [-1.8, 1.97347, 0.65494]),
        (
            2,
            "box",
            [3.28513, 2.36416, -2.64151],
            [4.71487, 3.63584, -1.35849],
        ),
        (
            2,
            "ball",
            [3.89941, 3.39007, -2.22262],
            [4.49312, 4.56027, -1.7067],
        ),
        (2, "stick", [-2.2, 0.0, -0.2], [-1.8, 1.7086, 0.94953]),
    ];
    for (k, id, min, max) in want {
        let nodes = by_id(&seen[k]["nodes"]);
        // A mesh of two materials is two nodes.
        let mut b = [[f64::MAX; 3], [f64::MIN; 3]];
        let parts = nodes.iter().filter(|(n, _)| {
            let n = n.strip_suffix("_mesh").unwrap_or(n);
            n == id || n.strip_prefix(id).is_some_and(|r| r.starts_with("_"))
        });
        for (_, n) in parts.filter(|(_, n)| n["world_bounds"].is_object()) {
            let (lo, hi) = (&n["world_bounds"]["min"], &n["world_bounds"]["max"]);
            let far = |a: &[f64; 3], b: Vec<f64>, pick: fn(f64, f64) -> f64| {
                [0, 1, 2].map(|i| pick(a[i], b[i]))
            };
            b = [
                far(&b[0], list(lo), f64::min),
                far(&b[1], list(hi), f64::max),
            ];
        }
        near(&b[0], &min, 2e-4, id);
        near(&b[1], &max, 2e-4, id);
    }
    let cam = &by_id(&seen[0]["cameras"])["cam"];
    near(&list(&cam["eye"]), &[6.0, 4.0, 6.0], 1e-4, "eye");
    let fov = cam["vertical_fov_deg"].as_f64().unwrap();
    near(&[fov], &[32.2688], 1e-2, "fov");
    let lights = by_id(&seen[0]["lights"]);
    near(
        &list(&lights["bulb"]["position"]),
        &[2.0, 5.0, 2.0],
        1e-4,
        "bulb",
    );
    let way = list(&lights["spot"]["direction"]);
    near(&way, &[0.0, -0.95534, -0.29552], 1e-4, "spot");
    // 100 W and 200 W.
    let gltf = gltf(&rt, "s");
    let gold = gltf["materials"].as_array().unwrap().iter();
    let gold = gold.clone().find(|m| m["name"] == "gold").unwrap();
    let pbr = &gold["pbrMetallicRoughness"];
    near(
        &list(&pbr["baseColorFactor"])[..3],
        &[0.9, 0.7, 0.2],
        1e-3,
        "gold",
    );
    assert_eq!(
        pbr["roughnessFactor"].as_f64().map(|r| (r * 100.0).round()),
        Some(20.0)
    );
    assert!(
        pbr["metallicFactor"].as_f64().unwrap_or(1.0) > 0.999,
        "{gold}"
    );
}

/// The way most programs write: centimetres, Z up, references, instances, simple shapes.
const CITY: &str = r#"#usda 1.0
(
    defaultPrim = "City"
    metersPerUnit = 0.01
    upAxis = "Z"
    startTimeCode = 0
    endTimeCode = 24
    timeCodesPerSecond = 24
)
def Xform "City"
{
    def Xform "car" (prepend references = @./parts/car.usda@)
    {
        double3 xformOp:translate.timeSamples = { 0: (100, 200, 0), 24: (500, 200, 0) }
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
    def Sphere "ball"
    {
        double radius = 50
        color3f[] primvars:displayColor = [(1, 0, 0)]
        double3 xformOp:translate = (0, 0, 150)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
    def PointInstancer "trees"
    {
        rel prototypes = </City/trees/tree>
        int[] protoIndices = [0, 0]
        point3f[] positions = [(-300, 0, 0), (-300, 100, 0)]
        def Cube "tree" { double size = 20 }
    }
    def Mesh "hidden" (active = false) {}
}
"#;
const CAR: &str = r#"#usda 1.0
( defaultPrim = "Car" )
def Xform "Car"
{
    def Mesh "hull"
    {
        int[] faceVertexCounts = [4, 4]
        int[] faceVertexIndices = [0, 1, 2, 3, 4, 5, 6, 7]
        point3f[] points = [(0,0,0), (100,0,0), (100,50,0), (0,50,0), (0,0,20), (100,0,20), (100,50,20), (0,50,20)]
        uniform token subdivisionScheme = "none"
    }
}
"#;

#[test]
fn a_file_of_files_in_centimetres_and_z_up_is_read() {
    let dir = temp("city");
    std::fs::create_dir_all(dir.join("in/parts")).unwrap();
    std::fs::write(dir.join("in/city.usda"), CITY).unwrap();
    std::fs::write(dir.join("in/parts/car.usda"), CAR).unwrap();
    let rt = Runtime::new(Config {
        asset_root: Some(dir.clone()),
        ..Config::default()
    });
    let op = json!({"op":"scene.import","path":"in/city.usda"});
    good(&rt, "s", json!([op]), json!([]));
    // Half a second is frame 15 here, 12 there.
    let seen = looks(&rt, "s", &[0, 15]);
    let (at, half) = (by_id(&seen[0]["nodes"]), by_id(&seen[1]["nodes"]));
    let bounds = |n: &Value| {
        let b = &n["world_bounds"];
        [list(&b["min"]), list(&b["max"])].concat()
    };
    near(
        &bounds(&at["ball"]),
        &[-0.5, 1.0, -0.5, 0.5, 2.0, 0.5],
        0.01,
        "ball",
    );
    near(
        &bounds(&at["hull"]),
        &[1.0, 0.0, -2.5, 2.0, 0.2, -2.0],
        1e-6,
        "hull",
    );
    near(
        &bounds(&half["hull"]),
        &[3.0, 0.0, -2.5, 4.0, 0.2, -2.0],
        1e-6,
        "hull",
    );
    let trees = at
        .iter()
        .filter(|(id, n)| id.starts_with("tree") && n["world_bounds"].is_object());
    let trees: Vec<Vec<f64>> = trees.map(|t| bounds(t.1)).collect();
    assert_eq!(trees.len(), 2, "{at:?}");
    near(
        &trees[1],
        &[-3.1, -0.1, -1.1, -2.9, 0.1, -0.9],
        1e-6,
        "tree",
    );

    // A part outside the folder that may be read is not read.
    std::fs::write(
        dir.join("in/spy.usda"),
        CITY.replace("./parts/car", "../../secret"),
    )
    .unwrap();
    let op = json!({"op":"scene.import","path":"in/spy.usda"});
    let v = ask(&rt, "t", json!([op]), json!([]));
    let said = v["warnings"].to_string() + &v["error"].to_string();
    assert!(said.contains("secret") && said.contains("outside"), "{v}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_cannot_be_is_refused() {
    let rt = Runtime::new(Config::default());
    for format in ["fbx", "usda", "usdc", "usdz"] {
        for bytes in [
            &b"nothing like it"[..],
            b"",
            b"Kaydara FBX Binary  \0\x1a\0\xe8\x1c\0\0",
            b"#usda 1.0\ndef",
        ] {
            let data = base64::engine::general_purpose::STANDARD.encode(bytes);
            let op = json!({"op":"scene.import","format":format,"data_base64":data});
            let v = ask(&rt, "s", json!([op]), json!([]));
            assert_eq!(v["ok"], false, "{format} {bytes:?}: {v}");
            assert_eq!(v["error"]["code"], "INVALID_VALUE", "{v}");
        }
    }
    let out = json!([{"kind":"export","format":"fbx","sidecar":true}]);
    let v = ask(&rt, "s", json!([]), out);
    assert_eq!(
        v["outputs"][0]["error"]["path"], "/outputs/0/sidecar",
        "{v}"
    );
    let v = ask(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"export","format":"abc"}]),
    );
    assert!(v["error"]["message"].to_string().contains("usdz"), "{v}");
}

#[test]
fn keys_that_are_not_numbers_are_left_out() {
    let rt = Runtime::new(Config::default());
    good(&rt, "s", stage(), json!([]));
    let (files, _) = export(&rt, "s", "usda");
    let text = String::from_utf8(base64(&files[0]["data_base64"])).unwrap();
    let from = text.find("blendShapeWeights.timeSamples").unwrap();
    let list = from + text[from..].find("[").unwrap() + 1;
    let end = list + text[list..].find([',', ']']).unwrap();
    let bad = format!("{}nan{}", &text[..list], &text[end..]);
    let data = base64::engine::general_purpose::STANDARD.encode(bad);
    let op = json!({"op":"scene.import","format":"usda","data_base64":data});
    let v = good(&rt, "t", json!([op]), json!([]));
    assert!(v["warnings"].to_string().contains("left out"), "{v}");
    for v in looks(&rt, "t", &[0, 5, 10]) {
        assert!(!v.to_string().contains("null"), "{v}");
    }
}

/// OBJ keeps its materials in files beside it; the plain formats are one object.
#[test]
fn plain_files_come_in_as_scenes() {
    let dir = std::env::temp_dir().join(format!("e3-plain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rt = Runtime::new(Config {
        asset_root: Some(dir.clone()),
        output_root: Some(dir.clone()),
        ..Config::default()
    });
    let ask = |scene: &str, ops: Value, outputs: Value| {
        let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
        serde_json::to_value(&r).unwrap()
    };
    let out = |f: &str| json!({"kind":"export","format":f,"path":format!("things.{f}")});
    let v = ask(
        "s",
        json!([
            {"op":"texture.create","id":"dots","pattern":{"kind":"checker"}},
            {"op":"material.create","id":"red","base_color":[0.6,0.1,0.1,1],"roughness":0.3,"metallic":1},
            {"op":"material.create","id":"cloth","base_color":[1,1,1,1],"base_color_texture":"dots"},
            {"op":"material.create","id":"glass","base_color":[1,1,1,1],"transmission":0.9,"ior":1.4},
            {"op":"mesh.box","id":"b"},
            {"op":"mesh.sphere","id":"s","radius":0.5},
            {"op":"node.create","id":"box","mesh":"b","material":"red","materials":{"top":"cloth"}},
            {"op":"node.create","id":"ball","mesh":"s","material":"glass","translation":[2,0,0]}
        ]),
        json!([out("obj"), out("stl"), out("ply"), out("3mf")]),
    );
    assert_eq!(v["ok"], true, "{v}");
    for o in v["outputs"].as_array().unwrap() {
        assert_eq!(o["ok"], true, "{o}");
    }
    let v = ask(
        "obj",
        json!([{"op":"scene.import","path":"things.obj"}]),
        json!([{"kind":"inspect"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let nodes = v["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let node = |id: &str| nodes.iter().find(|n| n["id"] == id).unwrap();
    assert_eq!(nodes.len(), 2, "{nodes:?}");
    assert_eq!(node("ball")["material"], "glass");
    assert_eq!(node("box")["topology"]["closed_manifold"], true);
    let s = rt.session("obj").lock().unwrap().snapshot();
    let near = |a: f64, b: f64| (a - b).abs() < 2e-3;
    let red = &s.materials["red"];
    assert!(near(red.roughness, 0.3) && near(red.metallic, 1.0) && near(red.base_color[0], 0.6));
    assert!(near(s.materials["glass"].transmission, 0.9) && near(s.materials["glass"].ior, 1.4));
    assert!(s.materials["cloth"].textures.contains_key("base_color"));

    for (f, more) in [
        ("stl", json!({"scale":0.001,"up":"z"})),
        ("ply", json!({})),
        ("3mf", json!({})),
    ] {
        let mut op = json!({"op":"scene.import","path":format!("things.{f}")});
        for (k, x) in more.as_object().unwrap() {
            op[k] = x.clone();
        }
        let v = ask(f, json!([op]), json!([{"kind":"inspect"}]));
        assert_eq!(v["ok"], true, "{f}: {v}");
        let n = &v["outputs"][0]["inspect"]["nodes"][0];
        assert_eq!(n["id"], "things", "{f}: {n}");
        let b = &n["world_bounds"];
        let high = b["max"][1].as_f64().unwrap() - b["min"][1].as_f64().unwrap();
        assert!((high - 1.0).abs() < 1e-3, "{f}: {b}");
    }
    for (op, at) in [
        (
            json!({"op":"scene.import","path":"things.stl"}),
            "/ops/0/scale",
        ),
        (
            json!({"op":"scene.import","path":"x.glb","scale":2}),
            "/ops/0/scale",
        ),
        (
            json!({"op":"scene.import","path":"things.obj","up":"x"}),
            "/ops/0/up",
        ),
        (
            json!({"op":"scene.import","path":"things.obj","scale":0}),
            "/ops/0/scale",
        ),
    ] {
        let v = ask("bad", json!([op]), json!([]));
        assert_eq!(v["error"]["path"], at, "{v}");
    }
    std::fs::remove_dir_all(&dir).ok();
}
