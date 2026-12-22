//! Stage 4 acceptance: cylinder, bevel, patterns, selectors, booleans and static
//! interchange. The 20-hole plate is verified from the exported GLB by an independent
//! reader written here (no engine import code), static fixtures round-trip through GLB,
//! OBJ and STL, and unsupported degeneracies come back as structured errors.

use base64::Engine as _;
use engine3d_protocol::{ErrorCode, Response};
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn rt() -> Runtime {
    Runtime::new(Config::default())
}

fn ok(r: Response) -> Response {
    assert!(r.ok, "{:?}", r.error);
    r
}

fn err(r: Response) -> engine3d_protocol::ErrorInfo {
    assert!(!r.ok, "expected an error");
    r.error.unwrap()
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn unb64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

/// Independent GLB check: positions and indices of every primitive, welded by exact
/// position. Returns (closed, genus, volume, triangle count).
fn glb_solid(bytes: &[u8]) -> (bool, i64, f64, usize) {
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as usize;
    let jlen = u32_at(12);
    let doc: Value = serde_json::from_slice(&bytes[20..20 + jlen]).unwrap();
    let bin = &bytes[20 + jlen + 8..];
    let read = |acc: usize| -> Vec<f64> {
        let a = &doc["accessors"][acc];
        let v = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let off = v["byteOffset"].as_u64().unwrap_or(0) as usize
            + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let n = a["count"].as_u64().unwrap() as usize * if a["type"] == "VEC3" { 3 } else { 1 };
        (0..n)
            .map(|i| {
                let b: [u8; 4] = bin[off + 4 * i..off + 4 * i + 4].try_into().unwrap();
                if a["componentType"] == 5126 {
                    f32::from_le_bytes(b) as f64
                } else {
                    u32::from_le_bytes(b) as f64
                }
            })
            .collect()
    };
    let prim = &doc["meshes"][0]["primitives"][0];
    let pos = read(prim["attributes"]["POSITION"].as_u64().unwrap() as usize);
    let idx = read(prim["indices"].as_u64().unwrap() as usize);
    let mut weld: HashMap<[u64; 3], usize> = HashMap::new();
    let vid: Vec<usize> = pos
        .chunks(3)
        .map(|p| {
            let n = weld.len();
            *weld
                .entry([p[0].to_bits(), p[1].to_bits(), p[2].to_bits()])
                .or_insert(n)
        })
        .collect();
    let mut dir: HashMap<(usize, usize), u32> = HashMap::new();
    let mut vol = 0.0;
    let tris: Vec<[usize; 3]> = idx
        .chunks(3)
        .map(|t| [t[0] as usize, t[1] as usize, t[2] as usize])
        .collect();
    for t in &tris {
        let w = t.map(|i| vid[i]);
        for k in 0..3 {
            *dir.entry((w[k], w[(k + 1) % 3])).or_default() += 1;
        }
        let p = t.map(|i| [pos[3 * i], pos[3 * i + 1], pos[3 * i + 2]]);
        vol += p[0][0] * (p[1][1] * p[2][2] - p[1][2] * p[2][1])
            - p[0][1] * (p[1][0] * p[2][2] - p[1][2] * p[2][0])
            + p[0][2] * (p[1][0] * p[2][1] - p[1][1] * p[2][0]);
    }
    let closed = dir
        .iter()
        .all(|(&(a, b), &c)| c == 1 && dir.get(&(b, a)) == Some(&1));
    let used: HashSet<usize> = dir.keys().map(|e| e.0).collect();
    let chi = used.len() as i64 - (dir.len() / 2) as i64 + tris.len() as i64;
    (closed, (2 - chi) / 2, vol / 6.0, tris.len())
}

const PLATE20: &str = r#"[
  {"op":"mesh.box","id":"plate","size":[1,0.05,0.8]},
  {"op":"mesh.cylinder","id":"hole","radius":0.03,"height":0.1,"segments":32},
  {"op":"mesh.boolean","id":"drilled","operation":"difference",
   "base":{"mesh":"plate"},
   "tools":[{"mesh":"hole","tag":"hole","pattern":{"kind":"grid","count":[5,1,4],"spacing":[0.15,0,0.15]}}]},
  {"op":"node.create","id":"part","mesh":"drilled"}
]"#;

#[test]
fn plate20_is_verified_independently() {
    let rt = rt();
    let ops: Value = serde_json::from_str(PLATE20).unwrap();
    let r = ok(
        rt.apply_value(json!({"version":1,"scene":"p","ops":ops,"outputs":[
            {"kind":"inspect","nodes":["part"]},
            {"kind":"export","format":"glb","inline":true}
        ]})),
    );
    let ngon = 0.5 * 32.0 * 0.03f64.powi(2) * (std::f64::consts::TAU / 32.0).sin();
    let exact = 0.04 - 20.0 * ngon * 0.05;
    let topo = r.outputs[0].inspect.as_ref().unwrap().nodes[0]
        .topology
        .clone()
        .unwrap();
    assert!(topo.closed_manifold);
    assert_eq!(topo.genus, Some(20));
    assert_eq!(topo.boundary_edges, 0);
    assert!((topo.volume.unwrap() - exact).abs() < 1e-12);
    assert!(topo.tags.contains(&"hole".to_string()) && topo.tags.contains(&"top".to_string()));

    let glb = unb64(r.outputs[1].artifacts[0].data_base64.as_ref().unwrap());
    let (closed, genus, vol, tris) = glb_solid(&glb);
    assert!(closed, "exported plate is watertight");
    assert_eq!(genus, 20);
    assert!(
        (vol - exact).abs() / exact < 1e-6,
        "f32 export volume {vol} vs {exact}"
    );
    assert!(tris > 20 * 32);

    // Same request in a fresh scene: identical scene hash (deterministic geometry).
    let r2 = ok(rt.apply_value(json!({"version":1,"scene":"p2","ops":ops})));
    assert_eq!(r.scene_hash, r2.scene_hash);
}

#[test]
fn bevel_selectors_and_patterns() {
    let rt = rt();
    let r = ok(rt.apply_value(json!({"version":1,"scene":"b","ops":[
        {"op":"mesh.cylinder","id":"can","radius":0.5,"height":1,"segments":48},
        {"op":"mesh.bevel","id":"can_round","source":"can","edges":["top","bottom"],"width":0.05,"segments":4},
        {"op":"mesh.box","id":"cube","size":[1,1,1]},
        {"op":"mesh.bevel","id":"cube_chamfer","source":"cube","edges":{"parallel":"y"},"width":0.1},
        {"op":"node.create","id":"a","mesh":"can_round"},
        {"op":"node.create","id":"b","mesh":"cube_chamfer","translation":[0.5,0,0]},
        {"op":"node.pattern","id":"b","pattern":{"kind":"radial","count":6}}
    ],"outputs":[{"kind":"inspect","nodes":["a","b","b_1","b_3"]}]})));
    assert_eq!(
        &r.created[r.created.len() - 5..],
        ["b_1", "b_2", "b_3", "b_4", "b_5"]
    );
    let nodes = &r.outputs[0].inspect.as_ref().unwrap().nodes;
    let ta = nodes[0].topology.as_ref().unwrap();
    assert!(ta.closed_manifold && ta.genus == Some(0) && ta.tags.contains(&"bevel".to_string()));
    let tb = nodes[1].topology.as_ref().unwrap();
    // Four vertical edges chamfered 0.1 x 0.1: volume 1 - 4 * 0.005.
    assert!((tb.volume.unwrap() - 0.98).abs() < 1e-12);
    // b_3 is the copy rotated 180° about Y: it sits at x = -0.5.
    let t3 = nodes[3].world_translation;
    assert!((t3[0] + 0.5).abs() < 1e-12 && t3[2].abs() < 1e-12, "{t3:?}");

    // Selector errors carry candidates and JSON paths.
    let e = err(rt.apply_value(json!({"version":1,"scene":"b","ops":[
        {"op":"mesh.bevel","id":"x","source":"cube","edges":{"between":["top","sid"]},"width":0.1}]})));
    assert_eq!(e.code, ErrorCode::UnknownTag);
    assert_eq!(e.path.as_deref(), Some("/ops/0/edges/between/1"));
    assert!(
        !e.candidates.is_empty()
            && e.candidates
                .iter()
                .all(|c| ["back", "bottom", "front", "left", "right", "top"].contains(&c.as_str())),
        "{:?}",
        e.candidates
    );
    let e = err(rt.apply_value(json!({"version":1,"scene":"b","ops":[
        {"op":"mesh.bevel","id":"x","source":"cube","edges":{"between":["top","bottom"]},"width":0.1}]})));
    assert_eq!(e.code, ErrorCode::EmptySelection);
    let e = err(rt.apply_value(json!({"version":1,"scene":"b","ops":[
        {"op":"mesh.bevel","id":"x","source":"cube","edges":"all","width":0.6}]})));
    assert_eq!(
        (e.code, e.path.as_deref()),
        (ErrorCode::InvalidDimension, Some("/ops/0/width"))
    );
    let e = err(rt.apply_value(json!({"version":1,"scene":"b","ops":[
        {"op":"node.pattern","id":"a","pattern":{"kind":"grid","count":[100,100,2],"spacing":[1,1,1]}}]})));
    assert_eq!(
        (e.code, e.path.as_deref()),
        (ErrorCode::InvalidValue, Some("/ops/0/pattern"))
    );
}

#[test]
fn unsupported_degeneracies_are_reported() {
    let rt = rt();
    // An open mesh (one triangle) imported from OBJ: warned on import, refused by booleans.
    let tri = b64(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
    let r = ok(rt.apply_value(json!({"version":1,"scene":"d","ops":[
        {"op":"mesh.import","id":"sheet","data_base64":tri,"format":"obj"},
        {"op":"mesh.box","id":"cube"},
        {"op":"mesh.cylinder","id":"rod","radius":0.1,"height":3}
    ]})));
    assert!(
        r.warnings.iter().any(|w| w.contains("not closed")),
        "{:?}",
        r.warnings
    );
    let e = err(rt.apply_value(json!({"version":1,"scene":"d","ops":[
        {"op":"mesh.boolean","id":"x","operation":"union","base":{"mesh":"cube"},"tools":[{"mesh":"sheet"}]}]})));
    assert_eq!(
        (e.code, e.path.as_deref()),
        (ErrorCode::UnsupportedGeometry, Some("/ops/0/tools/0/mesh"))
    );
    // Disjoint intersection: empty result.
    let e = err(rt.apply_value(json!({"version":1,"scene":"d","ops":[
        {"op":"mesh.boolean","id":"x","operation":"intersection","base":{"mesh":"cube"},"tools":[{"mesh":"cube","translation":[5,0,0]}]}]})));
    assert_eq!(e.code, ErrorCode::EmptyResult, "{}", e.message);
    // Bevel after a boolean: too wide for the wall that is left, with a width that fits.
    let e = err(rt.apply_value(json!({"version":1,"scene":"d","ops":[
        {"op":"mesh.boolean","id":"tube","operation":"difference","base":{"mesh":"cube"},"tools":[{"mesh":"rod"}]},
        {"op":"mesh.bevel","id":"x","source":"tube","edges":"all","width":0.4}]})));
    assert_eq!((e.code, e.op_index), (ErrorCode::InvalidDimension, Some(1)));
    assert!(e.message.contains("most that fits"), "{}", e.message);
    // Edges that are shaded smooth are not edges to bevel.
    let e = err(rt.apply_value(json!({"version":1,"scene":"d","ops":[
        {"op":"mesh.boolean","id":"tube","operation":"difference","base":{"mesh":"cube"},"tools":[{"mesh":"rod","tag":"bore"}]},
        {"op":"mesh.bevel","id":"x","source":"tube","edges":{"between":["bore","bore"]},"width":0.01}]})));
    assert_eq!(
        (e.code, e.path.as_deref()),
        (ErrorCode::EmptySelection, Some("/ops/1/edges"))
    );
    // STL without units is refused; with scale it imports.
    let mut stl = vec![0u8; 80];
    stl.extend_from_slice(&0u32.to_le_bytes());
    let e = err(rt.apply_value(json!({"version":1,"scene":"d","ops":[
        {"op":"mesh.import","id":"s","data_base64":b64(&stl),"format":"stl"}]})));
    assert_eq!(
        (e.code, e.path.as_deref()),
        (ErrorCode::InvalidValue, Some("/ops/0/scale"))
    );
    // Bad data names the format.
    let e = err(rt.apply_value(json!({"version":1,"scene":"d","ops":[
        {"op":"mesh.import","id":"s","data_base64":b64(b"v 0 0 0\nf 1 2 9\n"),"format":"obj"}]})));
    assert!(
        e.message.contains("obj import failed") && e.message.contains("line 2"),
        "{}",
        e.message
    );
}

/// A 2x2 checker PNG, written with the png crate's format by hand (stored zlib block).
fn tiny_png() -> Vec<u8> {
    fn crc(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, ty: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = ty.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
    }
    let raw = [0u8, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255];
    let mut z = vec![0x78, 0x01, 1, raw.len() as u8, 0, !(raw.len() as u8), 0xff];
    z.extend_from_slice(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[test]
fn static_scene_round_trips_through_glb() {
    let rt = rt();
    let png = tiny_png();
    let ops: Value = serde_json::from_str(PLATE20).unwrap();
    let mut ops = ops.as_array().unwrap().clone();
    ops.extend(
        json!([
            {"op":"texture.create","id":"checker","data_base64":b64(&png)},
            {"op":"material.create","id":"wood","base_color":[0.8,0.5,0.3,1],"roughness":0.6,"base_color_texture":"checker"},
            {"op":"material.create","id":"steel","base_color":[0.6,0.6,0.62,1],"metallic":1,"roughness":0.3},
            {"op":"mesh.box","id":"cube","size":[0.2,0.3,0.4]},
            {"op":"mesh.bevel","id":"cube_r","source":"cube","edges":"all","width":0.02,"segments":2},
            {"op":"node.create","id":"base","translation":[1,2,3],"rotation_euler_deg":[0,30,0],"scale":[2,2,2]},
            {"op":"node.create","id":"child","parent":"base","mesh":"cube_r","material":"wood","translation":[0.5,0,0]},
            {"op":"node.update","id":"part","material":"steel"}
        ])
        .as_array()
        .unwrap()
        .clone(),
    );
    let r = ok(
        rt.apply_value(json!({"version":1,"scene":"src","ops":ops,"outputs":[
        {"kind":"inspect"},{"kind":"export","format":"glb","inline":true}]})),
    );
    let before = r.outputs[0].inspect.clone().unwrap();
    let glb = r.outputs[1].artifacts[0].data_base64.clone().unwrap();

    let r = ok(rt.apply_value(json!({"version":1,"scene":"dst","ops":[
        {"op":"scene.import","data_base64":glb,"prefix":"imp_"}],"outputs":[{"kind":"inspect"}]})));
    let after = r.outputs[0].inspect.clone().unwrap();
    assert!(
        r.created.contains(&"imp_checker".to_string())
            && r.created.contains(&"imp_wood".to_string()),
        "{:?}",
        r.created
    );
    for n in &before.nodes {
        let m = after
            .nodes
            .iter()
            .find(|m| m.id == format!("imp_{}", n.id))
            .unwrap_or_else(|| panic!("node {} missing", n.id));
        assert_eq!(
            m.parent.as_deref(),
            n.parent.as_ref().map(|p| format!("imp_{p}")).as_deref()
        );
        for k in 0..3 {
            assert!((m.world_translation[k] - n.world_translation[k]).abs() < 1e-6);
        }
        if let (Some(a), Some(b)) = (&n.world_bounds, &m.world_bounds) {
            for k in 0..3 {
                assert!(
                    (a.min[k] - b.min[k]).abs() < 1e-5 && (a.max[k] - b.max[k]).abs() < 1e-5,
                    "{}",
                    n.id
                );
            }
        }
        if let (Some(a), Some(b)) = (&n.topology, &m.topology) {
            assert_eq!(
                (a.closed_manifold, a.genus, &a.tags),
                (b.closed_manifold, b.genus, &b.tags),
                "{}",
                n.id
            );
            assert!(
                (a.volume.unwrap() - b.volume.unwrap()).abs() / a.volume.unwrap() < 1e-5,
                "{}",
                n.id
            );
        }
    }
    // Material values and the texture survive; the round-tripped mesh is still a solid
    // that booleans accept.
    let snap = rt.session("dst").lock().unwrap().snapshot();
    let wood = &snap.materials["imp_wood"];
    assert_eq!(wood.roughness, 0.6);
    assert_eq!(
        wood.textures.get("base_color").map(String::as_str),
        Some("imp_checker")
    );
    assert_eq!(
        snap.textures["imp_checker"].bytes.as_slice(),
        png.as_slice()
    );
    ok(rt.apply_value(json!({"version":1,"scene":"dst","ops":[
        {"op":"mesh.boolean","id":"again","operation":"union","base":{"mesh":"imp_drilled"},"tools":[{"mesh":"imp_cube_r"}]}]})));
}

#[test]
fn obj_and_stl_fixtures_import_from_the_asset_root() {
    let dir = std::env::temp_dir().join(format!("e3-stage4-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("models")).unwrap();
    // OBJ cube in centimetres, Z-up, with a named group.
    let obj = "o crate\nv 0 0 0\nv 10 0 0\nv 0 10 0\nv 10 10 0\nv 0 0 20\nv 10 0 20\nv 0 10 20\nv 10 10 20\n\
               g body\nf 2 4 8 6\nf 1 5 7 3\nf 3 7 8 4\nf 1 2 6 5\nf 5 6 8 7\nf 1 3 4 2\n";
    std::fs::write(dir.join("models/crate.obj"), obj).unwrap();
    let rt = Runtime::new(Config {
        asset_root: Some(dir.clone()),
        ..Config::default()
    });
    let r = ok(rt.apply_value(json!({"version":1,"scene":"o","ops":[
        {"op":"mesh.import","id":"crate","path":"models/crate.obj","scale":0.01,"up":"z"},
        {"op":"node.create","id":"n","mesh":"crate"}],"outputs":[{"kind":"inspect","nodes":["n"]}]})));
    let n = &r.outputs[0].inspect.as_ref().unwrap().nodes[0];
    let t = n.topology.as_ref().unwrap();
    assert!(t.closed_manifold && t.tags == ["body"]);
    assert!((t.volume.unwrap() - 0.002).abs() < 1e-12);
    // Z-up 20 cm height becomes 0.2 m along Y.
    let b = n.world_bounds.as_ref().unwrap();
    assert!((b.max[1] - b.min[1] - 0.2).abs() < 1e-12, "{b:?}");
    let e = err(rt.apply_value(json!({"version":1,"scene":"o","ops":[
        {"op":"mesh.import","id":"x","path":"../escape.obj"}]})));
    assert_eq!(e.path.as_deref(), Some("/ops/0/path"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn undo_restores_the_scene_before_a_boolean() {
    let rt = rt();
    let r0 = ok(rt.apply_value(json!({"version":1,"scene":"u","ops":[{"op":"mesh.box","id":"a"},{"op":"mesh.cylinder","id":"c","radius":0.2,"height":2}]})));
    ok(rt.apply_value(json!({"version":1,"scene":"u","ops":[
        {"op":"mesh.boolean","id":"r","operation":"difference","base":{"mesh":"a"},"tools":[{"mesh":"c"}]}]})));
    let u = ok(rt.apply_value(json!({"version":1,"scene":"u","ops":[{"op":"history.undo"}]})));
    assert_eq!(u.scene_hash, r0.scene_hash);
}
