//! `mesh.terrain`, and `node.scatter` over it, through whole requests.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn ask(rt: &Runtime, ops: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops}));
    serde_json::to_value(&r).unwrap()
}

#[test]
fn a_valley_with_a_road_a_house_place_and_trees_that_keep_off_it() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([
            {"op":"mesh.terrain","id":"land","kind":"valley","size":[300,300],"detail":96,
             "level":[{"at":[-30,40],"radius":12,"height":3}],
             "roads":[{"path":[[0,140],[10,0],[0,-140]],"width":8}]},
            {"op":"node.create","id":"land_n","mesh":"land"},
            {"op":"node.create","id":"road","mesh":"land_road"},
            {"op":"mesh.box","id":"b","size":[1,4,1]},
            {"op":"node.create","id":"tree","mesh":"b"},
            {"op":"node.scatter","id":"tree","on":"land_n","count":400,"between_y":[0.5,30],
             "avoid":["road"],"clear":2,"groves":40}
        ]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let note = v["notes"][0].as_str().unwrap();
    assert!(note.contains("level at [-30, 3.00, 40]"), "{note}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let land = &s.meshes["land"].mesh;
    assert_eq!(land.positions.len(), 97 * 97);
    assert_eq!(land.colors.len(), land.positions.len());
    // Along the road's middle, by its two sides.
    let road = &s.meshes["land_road"].mesh.positions;
    let mut placed = 0;
    for (id, n) in &s.nodes {
        if !id.starts_with("tree") {
            continue;
        }
        placed += 1;
        let [x, y, z] = n.local.translation;
        assert!((0.4..32.1).contains(&y), "{id} {y}");
        let near = road
            .chunks_exact(2)
            .map(|p| [(p[0][0] + p[1][0]) / 2.0, (p[0][2] + p[1][2]) / 2.0])
            .map(|m| (m[0] - x).hypot(m[1] - z))
            .fold(f64::MAX, f64::min);
        assert!(
            near > 5.5,
            "{id} stands {near} m from the middle of the road"
        );
    }
    assert!(placed > 200, "{placed}");
}

#[test]
fn a_lake_and_a_river_are_one_mesh_that_trees_keep_off() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([
            {"op":"mesh.terrain","id":"land","kind":"valley","size":[300,300],"detail":128,
             "lakes":[{"at":[0,40],"size":[60,90],"level":4}],
             "rivers":[{"path":[[10,-140],[0,20]]}]},
            {"op":"node.create","id":"ground","mesh":"land"},
            {"op":"node.create","id":"water","mesh":"land_water"},
            {"op":"mesh.box","id":"b","size":[1,4,1]},
            {"op":"node.create","id":"tree","mesh":"b"},
            {"op":"node.scatter","id":"tree","on":"ground","count":300,"avoid":["water"]},
            {"op":"node.create","id":"boat","mesh":"b","translation":[0,2,40],"on":"water"}
        ]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let note = v["notes"][0].as_str().unwrap();
    assert!(
        note.contains("water of the lake at [0, 4.00, 40]"),
        "{note}"
    );
    assert!(note.contains("river from [10, "), "{note}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let boat = s.nodes["boat"].local.translation[1];
    // The water is 4 m high, and it is 2 m above it with its lower side.
    assert!((boat - 8.0).abs() < 1e-6, "{boat}");
    let land = &s.meshes["land"].mesh.positions;
    let at = |x: f64, z: f64| {
        let far = |p: &&[f64; 3]| (p[0] - x).hypot(p[2] - z);
        land.iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap()[1]
    };
    assert!((at(0.0, 40.0) - 1.0).abs() < 0.2, "3 m deep in the middle");
    for (id, n) in s.nodes.iter().filter(|n| n.0.starts_with("tree")) {
        let [x, _, z] = n.local.translation;
        let in_lake = (x / 24.0).hypot((z - 40.0) / 36.0) < 1.0;
        assert!(!in_lake, "{id} stands in the lake at {x}, {z}");
    }
}

#[test]
fn a_camera_keeps_its_view() {
    let trees = |avoid: Value| {
        let rt = Runtime::new(Config::default());
        let v = ask(
            &rt,
            json!([
            {"op":"mesh.plane","id":"p","size":[200,200]},
            {"op":"node.create","id":"ground","mesh":"p"},
            {"op":"camera.look_at","id":"cam","eye":[0,2,90],"target":[0,2,0]},
            {"op":"mesh.box","id":"b","size":[4,9,4]},
            {"op":"node.create","id":"tree","mesh":"b"},
            {"op":"node.scatter","id":"tree","on":"ground","count":1200,"avoid":avoid}]),
        );
        assert_eq!(v["ok"], true, "{v}");
        let s = rt.session("s").lock().unwrap().snapshot();
        let nodes = s.nodes.iter().filter(|n| n.0.starts_with("tree"));
        let at = nodes.map(|n| n.1.local.translation);
        at.map(|t| (t[0], t[2])).collect::<Vec<_>>()
    };
    // Between it and the middle, by the width of a box.
    let blocks = |t: &&(f64, f64)| t.0.abs() < 3.0 && t.1 > 0.0 && t.1 < 93.0;
    assert!(trees(json!([])).iter().filter(blocks).count() > 5);
    let all = trees(json!(["cam"]));
    assert_eq!(all.iter().filter(blocks).count(), 0);
    let behind = all.iter().filter(|t| t.0.abs() < 3.0 && t.1 < -6.0);
    assert!(behind.count() > 5, "what is behind stays");
}

#[test]
fn an_island_lies_in_the_sea_and_colours_can_be_left_out() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([{"op":"mesh.terrain","id":"i","kind":"island","detail":64,"colors":false}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let m = &s.meshes["i"].mesh;
    assert!(m.colors.is_empty());
    let half = 200.0;
    for p in &m.positions {
        let edge = p[0].abs().max(p[2].abs()) > half - 0.01;
        assert!(!edge || p[1] < 0.0, "the sea is all round it: {p:?}");
    }
}

#[test]
fn a_road_with_lines_has_its_own_colours() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([{"op":"mesh.terrain","id":"h","kind":"hills","detail":64,"roads":[
            {"path":[[-100,0],[0,30],[100,0]],"width":6,"lines":true},
            {"path":[[0,-100],[0,-60]]}]}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let m = &s.meshes["h_road"].mesh;
    assert_eq!(m.colors.len(), m.positions.len());
    let area = |f: &engine3d_geometry::Face| {
        let p: Vec<glam::DVec3> = f
            .indices
            .iter()
            .map(|i| m.positions[*i as usize].into())
            .collect();
        (p[2] - p[0]).cross(p[3] - p[1]).length() / 2.0
    };
    let (mut white, mut all) = (0.0, 0.0);
    for f in &m.faces {
        all += area(f);
        if m.colors[f.indices[0] as usize][0] > 0.5 {
            white += area(f);
        }
    }
    // Two lines of 12 cm, and dashes for 3 of 7.5 m, on a road 6 m wide and some 210 m long.
    let share = white / (all - 40.0 * 6.0);
    assert!((share - 0.12 * 2.4 / 6.0).abs() < 0.004, "{share}");
}

#[test]
fn what_cannot_be_is_said() {
    let rt = Runtime::new(Config::default());
    for (more, at) in [
        (json!({"size":[0.1,5]}), "size"),
        (json!({"size":[10,900]}), "size"),
        (json!({"height":-1}), "height"),
        (json!({"height":9000}), "height"),
        (json!({"detail":2000}), "detail"),
        (json!({"wear":9}), "wear"),
        (json!({"level":[{"at":[500,0],"radius":5}]}), "level/0/at"),
        (json!({"level":[{"at":[0,0],"radius":0}]}), "level/0/radius"),
        (
            json!({"lakes":[{"at":[0,900],"size":[50,50]}]}),
            "lakes/0/at",
        ),
        (
            json!({"lakes":[{"at":[0,0],"size":[50,2]}]}),
            "lakes/0/size",
        ),
        (
            json!({"lakes":[{"at":[0,0],"size":[50,50],"depth":0}]}),
            "lakes/0/depth",
        ),
        (
            json!({"lakes":[{"at":[0,0],"size":[50,50],"level":9000}]}),
            "lakes/0/level",
        ),
        (json!({"rivers":[{"path":[[0,0]]}]}), "rivers/0/path"),
        (
            json!({"rivers":[{"path":[[0,0],[0,90]],"width":1}]}),
            "rivers/0/width",
        ),
        (
            json!({"rivers":[{"path":[[0,0],[0,90]],"depth":50}]}),
            "rivers/0/depth",
        ),
        (json!({"roads":[{"path":[[0,0]]}]}), "roads/0/path"),
        (json!({"roads":[{"path":[[0,0],[0,0]]}]}), "roads/0/path"),
        (
            json!({"roads":[{"path":[[0,0],[0,900]]}]}),
            "roads/0/path/1",
        ),
        (
            json!({"roads":[{"path":[[0,0],[0,90]],"width":300}]}),
            "roads/0/width",
        ),
    ] {
        let mut op = json!({"op":"mesh.terrain","id":"l","kind":"hills"});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = ask(&rt, json!([op]));
        assert_eq!(v["error"]["path"], format!("/ops/0/{at}"), "{v}");
    }
    for (more, at) in [
        (json!({"between_y":[5,1]}), "between_y"),
        (json!({"between_y":[50,60]}), "on"),
        (json!({"groves":0}), "groves"),
        (json!({"clear":-1}), "clear"),
        (json!({"avoid":["none"]}), "avoid/0"),
        (json!({"avoid":["p"]}), "avoid/0"),
        (json!({"avoid":["t"]}), "avoid/0"),
    ] {
        let mut op = json!({"op":"node.scatter","id":"t","on":"p","count":3});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = ask(
            &rt,
            json!([
                {"op":"mesh.plane","id":"m","size":[9,9]},
                {"op":"node.create","id":"p","mesh":"m"},
                {"op":"node.create","id":"t","mesh":"m"},
                op
            ]),
        );
        assert_eq!(v["error"]["path"], format!("/ops/3/{at}"), "{v}");
    }
}

#[test]
fn land_road_and_water_wear_their_own_materials() {
    let rt = Runtime::new(Config::default());
    let v = ask(
        &rt,
        json!([
            {"op":"material.create","id":"land_snow_mat","base_color":[1,1,1,1]},
            {"op":"material.create","id":"plain","base_color":[1,1,1,1]},
            {"op":"mesh.terrain","id":"land","kind":"mountains","size":[300,300],"detail":96,"snow":50,
             "lakes":[{"at":[0,0],"size":[60,50]}],"roads":[{"path":[[-140,120],[140,120]],"width":8}]},
            {"op":"node.create","id":"ground","mesh":"land"},
            {"op":"node.create","id":"water","mesh":"land_water"},
            {"op":"node.create","id":"road","mesh":"land_road"},
            {"op":"node.create","id":"other","mesh":"land","material":"plain"},
            {"op":"node.create","id":"part","mesh":"land","materials":{"rock":"plain"}},
            {"op":"mesh.terrain","id":"bare","kind":"dunes","detail":32,"colors":false},
            {"op":"node.create","id":"bare_n","mesh":"bare"}
        ]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let s = rt.session("s").lock().unwrap().snapshot();
    let worn = |n: &str| {
        let n = &s.nodes[n];
        let tags: Vec<&str> = n.materials.keys().map(String::as_str).collect();
        (n.material.as_deref(), tags.join(" "))
    };
    assert_eq!(
        worn("ground"),
        (Some("land_mat"), "pebbles rock snow".into())
    );
    assert_eq!(s.nodes["ground"].materials["rock"], "land_rock_mat");
    assert_eq!(worn("water"), (Some("land_water_mat"), String::new()));
    assert_eq!(worn("road"), (Some("land_road_mat"), String::new()));
    assert_eq!(worn("other"), (Some("plain"), String::new()));
    assert_eq!(worn("part"), (None, "rock".into()));
    assert_eq!(worn("bare_n"), (None, String::new()));
    // One that was there is left as it is.
    assert!(s.materials["land_snow_mat"].textures.is_empty());
    assert!(!s.materials["land_rock_mat"].textures.is_empty());

    // A picture covers 10 m, on walls as well: nowhere is it stretched much.
    let land = &s.meshes["land"].mesh;
    let mut worst = 0.0f64;
    for f in &land.faces {
        if f.tag.as_deref() != Some("rock") {
            continue;
        }
        let p = |k: usize| glam::DVec3::from_array(land.positions[f.indices[k] as usize]);
        let t = |k: usize| glam::DVec2::from_array(f.uvs[k].map(f64::from)) * 10.0;
        let real = (p(2) - p(0)).cross(p(3) - p(1)).length();
        let flat = (t(2) - t(0)).perp_dot(t(3) - t(1)).abs();
        worst = worst.max(real / flat.max(1e-9));
    }
    assert!((1.0..3.0).contains(&worst), "{worst}");
}
