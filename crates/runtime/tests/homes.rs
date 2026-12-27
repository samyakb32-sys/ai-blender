//! Houses from floor plans (`house.create`) through the public request API: what is made, that it
//! is sound, that people get in and up the stairs, and what is refused.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn two_storeys() -> Value {
    json!({"op":"house.create","id":"home","outside":"bricks","rooms":[
        {"name":"living","from":[0,0],"to":[5.2,7]},
        {"name":"hall","from":[5.2,0],"to":[7.6,7],"floor":"tiles"},
        {"name":"kitchen","from":[7.6,2.6],"to":[11.4,7],"floor":"tiles"},
        {"name":"bath","from":[7.6,0],"to":[11.4,2.6],"floor":"tiles"},
        {"name":"bedroom","storey":1,"from":[0,0],"to":[5.2,7]},
        {"name":"landing","storey":1,"from":[5.2,0],"to":[7.6,7]},
        {"name":"study","storey":1,"from":[7.6,0],"to":[11.4,7]}],
        "stairs":[{"path":[[5.75,5.6],[5.75,1.4]]}]})
}

/// What `check` warns of.
fn warnings(rt: &Runtime, scene: &str) -> Vec<String> {
    let r = run(rt, scene, json!([]), json!([{"kind":"check"}]));
    let issues = r["outputs"][0]["check"]["issues"].as_array().unwrap();
    issues
        .iter()
        .filter(|i| i["severity"] != "info")
        .map(|i| i["message"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_plan_becomes_a_house_with_named_parts() {
    let rt = Runtime::new(Config::default());
    let r = run(&rt, "s", json!([two_storeys()]), json!([]));
    assert_eq!(r["ok"], true, "{r:#}");
    let nodes = [
        "home_floor_0",
        "home_ceiling_0",
        "home_floor_1",
        "home_ceiling_1",
        "home_roof",
        "home_front_door",
        "home_living_door",
        "home_kitchen_door",
        "home_bath_door",
        "home_bedroom_door",
        "home_study_door",
        "home_living_wall",
        "home_living_floor",
        "home_study_wall",
    ];
    let r = run(
        &rt,
        "s",
        json!([]),
        json!([{"kind":"inspect","nodes":nodes}]),
    );
    let all = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    assert_eq!(all.len(), nodes.len(), "{r:#}");
    let of = |id: &str| all.iter().find(|n| n["id"] == id).unwrap().clone();
    // The upper floor lies on the ceiling below it: 2.6 m high, 0.25 m thick.
    let wall = &of("home_study_wall")["world_bounds"];
    assert!((wall["min"][1].as_f64().unwrap() - 2.85).abs() < 1e-6);
    // The living room keeps half a wall's thickness from its outline.
    let wall = &of("home_living_wall")["world_bounds"];
    for (i, edge) in [(0, 5.2), (2, 7.0)] {
        assert!((wall["min"][i].as_f64().unwrap() - 0.06).abs() < 1e-6);
        assert!((wall["max"][i].as_f64().unwrap() - (edge - 0.06)).abs() < 1e-6);
    }
    assert_eq!(warnings(&rt, "s"), Vec::<String>::new());
    // Every room has a place of its own, that things can be put at.
    let r = run(
        &rt,
        "s",
        json!([
            {"op":"model.create","id":"desk","kind":"desk"},
            {"op":"node.update","id":"desk","parent":"home_study"}]),
        json!([{"kind":"inspect","nodes":["home_study","home_bath","desk_wood"]}]),
    );
    let all = r["outputs"][0]["inspect"]["nodes"].as_array().unwrap();
    let spot = |id: &str| {
        let n = all.iter().find(|n| n["id"] == id).unwrap();
        let b = &n["world_bounds"];
        [0, 2].map(|k| (b["min"][k].as_f64().unwrap() + b["max"][k].as_f64().unwrap()) / 2.0)
    };
    let [x, z] = spot("desk_wood");
    assert!((x - 9.5).abs() < 0.1 && (z - 3.5).abs() < 0.1, "{x} {z}");
    // The name is taken now.
    let r = run(&rt, "s", json!([two_storeys()]), json!([]));
    assert_eq!(r["error"]["path"], "/ops/0/id", "{r:#}");
}

#[test]
fn someone_walks_in_and_up_the_stairs() {
    let rt = Runtime::new(Config::default());
    let r = run(
        &rt,
        "s",
        json!([two_storeys(),
            {"op":"character.create","id":"mia","height":1.68,"at":[6.7,0,10.2],"facing_deg":180},
            {"op":"character.move","character":"mia","on":"home","steps":[{"kind":"walk",
                "to":[[6.7,0,6.6],[5.75,0,6.3],[5.75,2.85,0.9],[6.8,2.85,0.9]]}]}]),
        json!([]),
    );
    assert_eq!(r["ok"], true, "{r:#}");
    let frames: Vec<i64> = (0..=330).step_by(10).collect();
    let outs: Vec<Value> = frames
        .iter()
        .map(|f| json!({"kind":"inspect","nodes":["mia_hips"],"frame":f}))
        .collect();
    let r = run(&rt, "s", json!([]), json!(outs));
    let mut on_stair = 0;
    let mut top: f64 = 0.0;
    for o in r["outputs"].as_array().unwrap() {
        let at = &o["inspect"]["nodes"][0]["world_translation"];
        let [x, y, z] = [0, 1, 2].map(|i| at[i].as_f64().unwrap());
        top = top.max(y);
        if (1.6..5.4).contains(&z) {
            on_stair += 1;
            // Straight up it, not swinging out over its edge, and as high as the steps are.
            assert!((x - 5.75).abs() < 0.15, "{x} at {z}");
            let step = (5.6 - z) / 4.2 * 2.85;
            assert!((y - step - 0.9).abs() < 0.35, "{y} over {step} at {z}");
        }
    }
    assert!(on_stair >= 4, "{on_stair}");
    assert!((top - 2.85 - 0.9).abs() < 0.2, "{top}");
}

#[test]
fn many_shapes_are_sound() {
    let homes = [
        // A courtyard with a flat roof.
        json!({"outside":"boards","roof":"flat","rooms":[
            {"name":"south","from":[0,8],"to":[12,12]},{"name":"west","from":[0,0],"to":[4,8]},
            {"name":"east","from":[8,0],"to":[12,8]},{"name":"north","from":[4,0],"to":[8,3]}],
            "windows":[{"room":"south","side":"back","wide":3,"high":2.3,"sill":0.02},
                {"room":"south","side":"front","count":3,"wide":2.4}]}),
        // Slanting walls, lamps, no roof.
        json!({"outside":"concrete","roof":"none","lamps":true,"rooms":[
            {"name":"studio","corners":[[0,0],[7,0],[9,4],[7,8],[0,8]]},
            {"name":"bath","corners":[[-3,2],[0,2],[0,8],[-1.5,8]]}]}),
        // A barn, turned and elsewhere, its double door ajar.
        json!({"at":[20,0,1],"facing_deg":20,"room_height":3.6,"roof_deg":48,"rooms":[
            {"name":"nave","from":[0,0],"to":[7,12],"floor":"concrete"}],
            "doors":[{"between":["nave","outside"],"kind":"double","wide":2.6,"high":2.9,
                "open_deg":70}]}),
        // An angle under a hipped roof, a stair that turns, glass and open doorways.
        json!({"roof":"hip","rooms":[{"name":"living","from":[0,0],"to":[6,9]},
            {"name":"hall","from":[6,5],"to":[8.5,9],"floor":"stone"},
            {"name":"kitchen","from":[8.5,5],"to":[13,9],"floor":"tiles"},
            {"name":"up","from":[0,0],"to":[6,9],"storey":1,"floor":"carpet"}],
            "doors":[{"between":["hall","outside"]},{"between":["living","hall"],"kind":"glass"},
                {"between":["kitchen","hall"],"kind":"open"}],
            "stairs":[{"path":[[1,5],[1,1],[3.4,1]]}]}),
        // A stair that comes back beside itself.
        json!({"rooms":[{"name":"a","from":[0,0],"to":[5,6]},
            {"name":"b","from":[0,0],"to":[5,6],"storey":1}],
            "stairs":[{"path":[[1,4],[1,1],[2.2,1],[2.2,4]]}]}),
    ];
    let rt = Runtime::new(Config::default());
    for (i, home) in homes.into_iter().enumerate() {
        let mut op = home;
        op["op"] = json!("house.create");
        op["id"] = json!("h");
        let scene = format!("s{i}");
        let out = json!([{"kind":"export","format":"glb"}]);
        let r = run(&rt, &scene, json!([op]), out);
        assert_eq!(r["ok"], true, "{i}: {r:#}");
        assert_eq!(r["outputs"][0]["ok"], true, "{i}: {r:#}");
        assert_eq!(warnings(&rt, &scene), Vec::<String>::new(), "{i}");
    }
}

#[test]
fn what_cannot_be_built_is_named() {
    let two = json!([{"name":"a","from":[0,0],"to":[4,4]},{"name":"b","from":[4,0],"to":[8,4]}]);
    let cases = [
        (json!({"rooms":[]}), "/ops/0/rooms", "1 to 80"),
        (
            json!({"rooms":[{"name":"a","from":[0,0]}]}),
            "/ops/0/rooms/0",
            "corner",
        ),
        (
            json!({"rooms":[{"name":"a","from":[0,0],"to":[4,4]},
                {"name":"b","from":[3,0],"to":[8,4]}]}),
            "/ops/0/rooms/1",
            "a",
        ),
        (
            json!({"rooms":two,"doors":[{"between":["a","c"]}]}),
            "/ops/0/doors/0/between",
            "'c'",
        ),
        (
            json!({"rooms":two,"doors":[{"between":["a","b"],"wide":9}]}),
            "/ops/0/doors/0",
            "leaves 3.74 m",
        ),
        (
            json!({"rooms":two,"windows":[{"room":"a","side":"right"}]}),
            "/ops/0/windows/0",
            "",
        ),
        (
            json!({"rooms":two,"stairs":[{"path":[[1,1]]}]}),
            "/ops/0/stairs/0/path",
            "",
        ),
        (
            json!({"rooms":two,"stairs":[{"path":[[1,3],[1,1]]}]}),
            "/ops/0/stairs/0",
            "",
        ),
    ];
    let rt = Runtime::new(Config::default());
    for (op, path, says) in cases {
        let mut op = op;
        op["op"] = json!("house.create");
        op["id"] = json!("h");
        let r = run(&rt, "s", json!([op]), json!([]));
        assert_eq!(r["ok"], false, "{op}");
        let e = &r["error"];
        assert!(e["path"].as_str().unwrap().starts_with(path), "{op}: {e}");
        assert!(e["message"].as_str().unwrap().contains(says), "{op}: {e}");
        println!("{} {}", e["path"], e["message"]);
    }
}
