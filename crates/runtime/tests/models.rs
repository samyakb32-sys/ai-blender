//! Ready-made things through the public request API: every kind in its usual size and in odd
//! ones, what moves, what is told, and what files get.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

const KINDS: [(&str, [f64; 3]); 83] = [
    ("chair", [0.45, 0.88, 0.5]),
    ("armchair", [0.95, 0.85, 0.9]),
    ("sofa", [2.0, 0.85, 0.9]),
    ("stool", [0.4, 0.5, 0.4]),
    ("bench", [1.6, 0.85, 0.6]),
    ("table", [1.6, 0.75, 0.9]),
    ("round_table", [1.1, 0.75, 1.1]),
    ("desk", [1.4, 0.75, 0.7]),
    ("bed", [1.6, 1.0, 2.1]),
    ("bookcase", [0.9, 1.9, 0.3]),
    ("cabinet", [1.0, 0.8, 0.45]),
    ("wardrobe", [1.2, 2.0, 0.6]),
    ("table_lamp", [0.35, 0.5, 0.35]),
    ("floor_lamp", [0.45, 1.6, 0.45]),
    ("street_lamp", [0.34, 5.4, 1.9]),
    ("car", [1.85, 1.45, 4.5]),
    ("van", [2.0, 2.2, 5.2]),
    ("truck", [2.5, 3.6, 8.2]),
    ("bus", [2.5, 3.0, 11.0]),
    ("sailboat", [2.3, 8.4, 6.6]),
    ("house", [9.5, 9.0, 8.0]),
    ("apartments", [18.0, 16.3, 12.0]),
    ("office", [24.0, 77.0, 24.0]),
    ("shop", [8.0, 7.4, 9.0]),
    ("barn", [9.0, 8.2, 13.0]),
    ("room", [5.0, 2.7, 4.0]),
    ("counter", [2.4, 1.05, 0.65]),
    ("kitchen", [2.4, 2.2, 0.62]),
    ("fridge", [0.6, 1.85, 0.65]),
    ("stove", [0.6, 0.9, 0.6]),
    ("washing_machine", [0.6, 0.85, 0.6]),
    ("washbasin", [0.56, 0.86, 0.46]),
    ("toilet", [0.38, 0.8, 0.68]),
    ("bathtub", [1.7, 0.6, 0.76]),
    ("television", [1.24, 0.78, 0.24]),
    ("laptop", [0.32, 0.225, 0.31]),
    ("phone", [0.072, 0.0085, 0.15]),
    ("cup", [0.115, 0.092, 0.084]),
    ("glass", [0.078, 0.12, 0.078]),
    ("bottle", [0.075, 0.3, 0.075]),
    ("plate", [0.26, 0.024, 0.26]),
    ("bowl", [0.16, 0.07, 0.16]),
    ("tray", [0.44, 0.045, 0.32]),
    ("vase", [0.3, 0.48, 0.3]),
    ("potted_plant", [0.62, 0.95, 0.62]),
    ("book", [0.15, 0.03, 0.22]),
    ("picture", [0.7, 0.5, 0.03]),
    ("clock", [0.32, 0.32, 0.05]),
    ("rug", [2.0, 0.014, 1.4]),
    ("pillow", [0.45, 0.16, 0.45]),
    ("pendant_lamp", [0.42, 1.2, 0.42]),
    ("bin", [0.3, 0.42, 0.3]),
    ("fence", [2.4, 1.0, 0.09]),
    ("traffic_light", [0.36, 3.4, 0.4]),
    ("curtains", [2.0, 2.3, 0.14]),
    ("blanket", [0.52, 0.1, 0.4]),
    ("basket", [0.42, 0.34, 0.42]),
    ("backdrop", [4.0, 2.5, 4.0]),
    ("bicycle", [0.6, 1.0, 1.75]),
    ("airplane", [34.2, 11.6, 36.9]),
    ("small_plane", [10.9, 2.75, 7.6]),
    ("helicopter", [7.0, 3.05, 9.8]),
    ("hot_air_balloon", [14.9, 22.0, 14.9]),
    ("rocket", [3.6, 12.0, 3.6]),
    ("tent", [2.3, 1.3, 3.85]),
    ("balloons", [0.95, 2.1, 0.95]),
    ("gift", [0.3, 0.3, 0.3]),
    ("cake", [0.32, 0.3, 0.32]),
    ("guitar", [0.38, 1.02, 0.12]),
    ("wall_shelf", [0.9, 0.2, 0.22]),
    ("coat_rack", [0.62, 1.8, 0.62]),
    ("boots", [0.27, 0.32, 0.29]),
    ("teddy", [0.27, 0.35, 0.25]),
    ("toy_blocks", [0.34, 0.16, 0.24]),
    ("fireplace", [1.5, 1.15, 0.46]),
    ("monitor", [0.62, 0.46, 0.2]),
    ("candle", [0.11, 0.2, 0.11]),
    ("crate", [0.6, 0.6, 0.6]),
    ("barrel", [0.62, 0.88, 0.62]),
    ("chest", [0.8, 0.55, 0.5]),
    ("traffic_cone", [0.36, 0.7, 0.36]),
    ("ladder", [0.46, 2.6, 0.07]),
    ("parasol", [2.6, 2.5, 2.6]),
];

fn run(rt: &Runtime, scene: &str, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":scene,"ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

/// `[width, height, depth]` as the note tells it.
fn told(v: &Value) -> [f64; 3] {
    let notes = v["notes"].to_string();
    let words: Vec<&str> = notes.split_whitespace().collect();
    let i = words.iter().position(|w| *w == "wide,").expect(&notes);
    [words[i - 2], words[i + 1], words[i + 3]].map(|w| w.parse().expect(&notes))
}

/// Every fourth kind from `first` on, so that they run side by side.
fn sizes(first: usize) {
    let rt = Runtime::new(Config::default());
    let mut wrong = Vec::new();
    for (kind, usual) in KINDS.into_iter().skip(first).step_by(4) {
        let make = |name: &str, more: Value| {
            let mut op =
                json!({"op":"model.create","id":"m","kind":kind,"at":[3,1,-2],"facing_deg":30});
            let more = more.as_object().unwrap().clone();
            op.as_object_mut().unwrap().extend(more);
            let v = run(&rt, &format!("{kind}_{name}"), json!([op]), json!([]));
            assert_eq!(v["ok"], true, "{kind} {name}: {v}");
            assert_eq!(v["warnings"], json!([]), "{kind} {name}");
            told(&v)
        };
        // Roofs, balconies, mirrors and awnings reach over.
        let mut judge = |name: &str, now: [f64; 3], size: [f64; 3]| {
            if (0..3).any(|a| !(0.6..1.75).contains(&(now[a] / size[a]))) {
                wrong.push(format!("{kind} {name}: {now:?} for {size:?}"));
            }
        };
        judge("usual", make("usual", json!({})), usual);
        for (name, by) in [
            ("wide", [1.5, 1.0, 1.0]),
            ("small", [0.6; 3]),
            ("tall", [1.0, 1.4, 1.2]),
        ] {
            let size = [0, 1, 2].map(|a| usual[a] * by[a]);
            judge(name, make(name, json!({"size":size,"lit":true})), size);
        }
        // Out of all proportion is made as well.
        for size in [[0.05; 3], [500.0, 0.05, 20.0], [0.05, 60.0, 0.3]] {
            make(&format!("{size:?}"), json!({ "size": size }));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn kinds_are_as_large_as_asked_1() {
    sizes(0);
}

#[test]
fn kinds_are_as_large_as_asked_2() {
    sizes(1);
}

#[test]
fn kinds_are_as_large_as_asked_3() {
    sizes(2);
}

#[test]
fn kinds_are_as_large_as_asked_4() {
    sizes(3);
}

#[test]
fn parts_have_names_and_move() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        "a",
        json!([
            {"op":"model.create","id":"taxi","kind":"car","color":[0.8,0.5,0.02]},
            {"op":"node.move","id":"taxi","path":[[0,0,0],[0,0,20],[10,0,30]],"to":90,
             "wheels":["taxi_wheel_*"],"steers":["taxi_wheel_f*"]},
            {"op":"model.create","id":"home","kind":"house","at":[20,0,0]},
            {"op":"track.set","node":"home_door","path":"rotation","keys":[
              [0,[0,0,0,1]],[30,[0,-0.6,0,0.8]]]},
            {"op":"model.create","id":"lamp","kind":"floor_lamp","at":[5,0,0],"lit":true},
            {"op":"material.update","id":"home_wall_mat","roughness":1}
        ]),
        json!([{"kind":"export","format":"glb","inline":true},{"kind":"check"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let made = v["created"].to_string();
    for id in ["taxi", "home", "lamp", "lamp_light"] {
        assert!(made.contains(&format!("\"{id}\"")), "{id}: {made}");
    }
    let notes = v.to_string();
    assert!(
        notes.contains("taxi_wheel_f*") && notes.contains("home_door"),
        "{notes}"
    );
    // Its own parts are no mistakes.
    let issues = v["outputs"][1]["check"]["issues"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let bad: Vec<_> = issues.iter().filter(|i| i["severity"] != "info").collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn walls_are_only_where_they_are() {
    let rt = Runtime::new(Config::default());
    let issues = |scene: &str, x: f64| {
        let v = run(
            &rt,
            scene,
            json!([{"op":"model.create","id":"den","kind":"room"},
                   {"op":"character.create","id":"eve","at":[x,0,0],"hair":"short","top":"tshirt","bottom":"trousers"}]),
            json!([{"kind":"check"}]),
        );
        assert_eq!(v["ok"], true, "{v}");
        let all = v["outputs"][0]["check"]["issues"]
            .as_array()
            .unwrap()
            .clone();
        let with_wall = |i: &&Value| i["nodes"].to_string().contains("den_wall");
        all.iter().filter(with_wall).cloned().collect::<Vec<_>>()
    };
    // Walls go round the room, and round the one who stands in it.
    assert!(issues("in", 0.0).is_empty(), "{:?}", issues("in", 0.0));
    let through = issues("through", -2.55);
    assert!(
        through
            .iter()
            .any(|i| i["message"].to_string().contains("is inside 'den_wall'")),
        "{through:?}"
    );
}

/// A person and an animal are no heap of parts that need fixing.
#[test]
fn people_and_animals_are_one_thing_each() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        "a",
        json!([{"op":"character.create","id":"eve"},
               {"op":"animal.create","id":"rex","kind":"dog","at":[2,0,0]}]),
        json!([{"kind":"check"}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let issues = v["outputs"][0]["check"]["issues"].as_array().unwrap();
    assert!(issues.is_empty(), "{issues:#?}");
}

#[test]
fn the_same_seed_makes_the_same_thing() {
    let rt = Runtime::new(Config::default());
    let hash = |scene: &str, seed: u32| {
        let op = json!([{"op":"model.create","id":"b","kind":"bookcase","seed":seed}]);
        run(&rt, scene, op, json!([]))["scene_hash"].clone()
    };
    let one = hash("a", 1);
    assert!(one.is_string(), "{one}");
    assert_eq!(one, hash("b", 1));
    assert_ne!(one, hash("c", 2));
}

#[test]
fn what_cannot_be_made_is_refused() {
    let rt = Runtime::new(Config::default());
    for (more, code) in [
        (json!({"floors":0}), "INVALID_VALUE"),
        (json!({"floors":61}), "INVALID_VALUE"),
        (json!({"size":[1,0,1]}), "INVALID_VALUE"),
        (json!({"size":[1,501,1]}), "INVALID_VALUE"),
        (json!({"color":[2,0,0]}), "INVALID_VALUE"),
        (json!({"kind":"submarine"}), "INVALID_OP"),
    ] {
        let mut op = json!({"op":"model.create","id":"h","kind":"house"});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let v = run(&rt, "a", json!([op]), json!([]));
        assert_eq!(v["error"]["code"], code, "{more}: {v}");
    }
    // A name one of its parts would need is taken.
    let v = run(
        &rt,
        "b",
        json!([{"op":"node.create","id":"h_door"},{"op":"model.create","id":"h","kind":"house"}]),
        json!([]),
    );
    assert_eq!(v["error"]["code"], "DUPLICATE_ID", "{v}");
    let v = run(&rt, "c", json!([{"op":"car.create","id":"h"}]), json!([]));
    assert!(v["error"].to_string().contains("model.create"), "{v}");
}

#[test]
fn a_room_can_be_closed_and_a_lamp_hangs_in_it() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        "r",
        json!([{"op":"model.create","id":"den","kind":"room","ceiling":true,"front_wall":true},
               {"op":"model.create","id":"table","kind":"table"},
               {"op":"model.create","id":"lamp","kind":"pendant_lamp","at":[0,1.5,0]}]),
        json!([{"kind":"check"},{"kind":"inspect","nodes":["den_*"]}]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let nodes = v["outputs"][1]["inspect"]["nodes"].to_string();
    assert!(
        nodes.contains("den_ceiling") && nodes.contains("den_front"),
        "{nodes}"
    );
    // A lamp above a table is no mistake to put right.
    for i in v["outputs"][0]["check"]["issues"].as_array().unwrap() {
        if i["code"] == "FLOATING" && i["nodes"].to_string().contains("lamp") {
            assert_eq!(i["severity"], "info", "{i}");
            assert!(
                i.get("fix")
                    .is_none_or(|f| f.as_array().is_none_or(Vec::is_empty)),
                "{i}"
            );
        }
    }
    // Only rooms have them.
    let v = run(
        &rt,
        "t",
        json!([{"op":"model.create","id":"t","kind":"table","ceiling":true}]),
        json!([]),
    );
    assert_eq!(v["ok"], false, "{v}");
}

#[test]
fn a_model_can_be_replaced_where_it_stands() {
    let rt = Runtime::new(Config::default());
    let first = json!([
        {"op":"node.create","id":"room"},
        {"op":"model.create","id":"desk","kind":"desk"},
        {"op":"model.create","id":"lamp","kind":"table_lamp","at":[0.4,0,0],"on":"desk","facing_deg":30},
        {"op":"mesh.box","id":"tag","size":[0.02,0.02,0.02]},
        {"op":"node.create","id":"label","parent":"lamp","mesh":"tag","translation":[0,0.5,0]},
        {"op":"node.create","id":"other","mesh":"tag","material":"lamp_shade_mat"},
        {"op":"track.set","node":"lamp","path":"translation","keys":[[0,[0.4,0.75,0]],[30,[0,0.75,0]]]}
    ]);
    let v = run(&rt, "s", first, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    let ask = json!([{"kind":"inspect","nodes":["lamp","label","other"],"frame":0}]);
    let was = run(&rt, "s", json!([]), ask.clone());
    // Without the word it is an error that says how.
    let twice = json!([{"op":"model.create","id":"lamp","kind":"table_lamp","lit":true}]);
    let v = run(&rt, "s", twice, json!([]));
    assert!(
        v["error"]["hint"].as_str().unwrap().contains("replace"),
        "{v}"
    );
    let on =
        json!([{"op":"model.create","id":"lamp","kind":"table_lamp","lit":true,"replace":true}]);
    let v = run(&rt, "s", on, ask);
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["created"].to_string().contains("lamp_light"), "{v}");
    // What hung on it, and its movement, are where they were.
    let nodes = |v: &Value| v["outputs"][0]["inspect"]["nodes"].clone();
    for id in ["lamp", "label"] {
        let of = |v: &Value| {
            let all = nodes(v);
            let all = all.as_array().unwrap_or_else(|| panic!("{v}"));
            let one = all.iter().find(|n| n["id"] == id).unwrap();
            (one["world_translation"].clone(), one["parent"].clone())
        };
        assert_eq!(of(&v), of(&was), "{id}");
        assert!(!of(&v).0.is_null(), "{v}");
    }
    // And off again, with another colour: the light goes.
    let off = json!([{"op":"model.create","id":"lamp","kind":"table_lamp","color":"#224466","replace":true}]);
    let v = run(&rt, "s", off, json!([{"kind":"check"}]));
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["deleted"].to_string().contains("lamp_light"), "{v}");
    // Undone, it is as it was.
    let v = run(&rt, "s", json!([{"op":"history.undo"}]), json!([]));
    assert_eq!(v["ok"], true, "{v}");
}
