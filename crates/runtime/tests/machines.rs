//! `mesh.gear`, `gears.turn` and `motion.formula` through the public request API.

use base64::Engine as _;
use engine3d_geometry::flat::Area;
use engine3d_geometry::gear::Teeth;
use engine3d_runtime::{Config, Runtime};
use glam::{DQuat, DVec2, DVec3};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

fn good(rt: &Runtime, ops: Value) {
    let v = run(rt, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["warnings"], json!([]));
}

fn bad(rt: &Runtime, ops: Value) -> String {
    let v = run(rt, ops, json!([]));
    assert_eq!(v["ok"], false, "{v}");
    v["error"].to_string()
}

fn warned(rt: &Runtime, ops: Value) -> String {
    let v = run(rt, ops, json!([]));
    assert_eq!(v["ok"], true, "{v}");
    v["warnings"].to_string()
}

/// Where a node is at a frame, and how it is turned.
fn spot(rt: &Runtime, id: &str, frame: f64) -> (DVec3, DQuat) {
    let v = run(
        rt,
        json!([]),
        json!([{"kind":"inspect","nodes":[id],"frame":frame as i64}]),
    );
    let n = &v["outputs"][0]["inspect"]["nodes"][0];
    let at = |k: &str, i: usize| n[k][i].as_f64().unwrap_or_else(|| panic!("{v}"));
    (
        DVec3::from_array([0, 1, 2].map(|i| at("world_translation", i))),
        DQuat::from_array([0, 1, 2, 3].map(|i| at("world_rotation", i))),
    )
}

/// An outline in the plane of the picture, where its node is.
fn there(line: &[DVec2], (at, turn): (DVec3, DQuat)) -> Area {
    let put = |p: &DVec2| (at + turn * p.extend(0.0)).truncate();
    Area::new(vec![line.iter().map(put).collect()], false)
}

fn teeth(count: u32) -> Teeth {
    Teeth {
        count,
        module: 0.01,
        pressure: 20f64.to_radians(),
        play: 0.06,
    }
}

/// How much of a tooth, about a square module and a half, lies in the other.
fn share(a: &Area, b: &Area) -> f64 {
    a.common(b).size() / (0.01 * 0.01)
}

#[test]
fn a_train_of_gears_turns_without_cutting_in() {
    let rt = Runtime::new(Config::default());
    // Middle to middle: 0.3 at some angle, then a small one on the axle of the second, a third.
    let (s, c) = 0.7f64.sin_cos();
    let b = [0.3 * c, 0.3 * s, 0.0];
    good(
        &rt,
        json!([
            {"op":"mesh.gear","id":"g20","teeth":20,"module":0.01,"depth":0.02},
            {"op":"mesh.gear","id":"g40","teeth":40,"module":0.01,"depth":0.02,"spokes":5},
            {"op":"mesh.gear","id":"g12","teeth":12,"module":0.01,"depth":0.02,"bore":0.01},
            {"op":"mesh.gear","id":"rack","kind":"rack","teeth":90,"module":0.01,"depth":0.02},
            {"op":"node.create","id":"a","mesh":"g20"},
            {"op":"node.create","id":"b","mesh":"g40","translation":b},
            {"op":"node.create","id":"b2","mesh":"g12","parent":"b","translation":[0,0,0.03],"rotation_euler_deg":[0,0,11]},
            {"op":"node.create","id":"c","mesh":"g20","translation":[b[0]+0.16,b[1],0.03],"rotation_euler_deg":[0,180,40]},
            {"op":"node.create","id":"r","mesh":"rack","translation":[-1.35,-0.1,0]},
            {"op":"gears.turn","id":"a","rpm":60,"from":10,"to":70}
        ]),
    );
    let first = |id: &str, f: f64| spot(&rt, id, f).1 * DVec3::X;
    let angle = |v: DVec3| v.y.atan2(v.x).to_degrees();
    // One turn a second: a quarter in a quarter of a second, at 30 frames a second.
    let round = |id: &str, a: f64, b: f64| {
        (angle(first(id, b)) - angle(first(id, a)) + 540.0).rem_euclid(360.0) - 180.0
    };
    assert!((round("a", 10.0, 15.0) - 60.0).abs() < 1e-3);
    assert!((round("b", 10.0, 15.0) + 30.0).abs() < 1e-3);
    assert!((round("b2", 10.0, 15.0) + 30.0).abs() < 1e-3);
    // Seen from the front it turns the way of the first, though it stands the other way round.
    assert!((round("c", 10.0, 15.0) - 18.0).abs() < 1e-3);
    let x = |f| spot(&rt, "r", f).0.x;
    let way = 0.1 * 60f64.to_radians();
    assert!(
        (x(15.0) - x(10.0) - way).abs() < 1e-6,
        "{}",
        x(15.0) - x(10.0)
    );
    // Before it starts everything stands still; the driver is not moved at all.
    assert!(first("a", 0.0).distance(DVec3::X) < 1e-9);

    let [w20, w40, w12] = [20, 40, 12].map(|n| teeth(n).wheel());
    let row = teeth(90).rack(0.02);
    for f in [10.0, 10.5, 11.0, 13.0, 17.5, 29.0, 46.0, 70.0] {
        let of = |line: &[DVec2], id: &str| there(line, spot(&rt, id, f));
        let (a, b, b2, c, r) = (
            of(&w20, "a"),
            of(&w40, "b"),
            of(&w12, "b2"),
            of(&w20, "c"),
            of(&row, "r"),
        );
        for (name, s) in [
            ("a b", share(&a, &b)),
            ("b2 c", share(&b2, &c)),
            ("a rack", share(&a, &r)),
        ] {
            assert!(s < 0.03, "{name} at {f}: {s}");
        }
    }
}

#[test]
fn a_ring_turns_with_the_wheel_in_it_and_teeth_wind() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"mesh.gear","id":"sun","teeth":18,"module":0.01,"helix_deg":20,"axis":"y"},
            {"op":"mesh.gear","id":"ring","kind":"ring","teeth":54,"module":0.01,"helix_deg":-20,"axis":"y"},
            {"op":"mesh.gear","id":"planet","teeth":18,"module":0.01,"helix_deg":-20,"axis":"y"},
            {"op":"node.create","id":"s","mesh":"sun"},
            {"op":"node.create","id":"p","mesh":"planet","translation":[0.18,0,0]},
            {"op":"node.create","id":"r","mesh":"ring"},
            {"op":"gears.turn","id":"s","turn":"30*t","to":60}
        ]),
    );
    let round = |id: &str| {
        let q = spot(&rt, id, 0.0).1.inverse() * spot(&rt, id, 30.0).1;
        let q = if q.w < 0.0 { -q } else { q };
        (q.to_scaled_axis().y.to_degrees() * 1e4).round() / 1e4
    };
    assert_eq!([round("s"), round("p"), round("r")], [30.0, -30.0, -10.0]);
    let (sun, planet) = (teeth(18).wheel(), teeth(18).wheel());
    let ring = teeth(54).opening();
    // Seen from above: x to the right, z down.
    let flat = |line: &[DVec2], id: &str, f: f64| {
        let (at, turn) = spot(&rt, id, f);
        let put = |p: &DVec2| {
            let q = at + turn * DVec3::new(p.x, 0.0, p.y);
            DVec2::new(q.x, q.z)
        };
        Area::new(vec![line.iter().map(put).collect()], false)
    };
    for f in [0.0, 7.0, 31.0] {
        let p = flat(&planet, "p", f);
        assert!(share(&flat(&sun, "s", f), &p) < 0.03);
        let out = p.size() - p.common(&flat(&ring, "r", f)).size();
        assert!(out / 1e-4 < 0.03, "{out}");
    }
}

#[test]
fn says_what_does_not_run() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"mesh.gear","id":"g","teeth":20,"module":0.01},
            {"op":"mesh.gear","id":"h","teeth":20,"module":0.02},
            {"op":"mesh.box","id":"box","size":[1,1,1]},
            {"op":"node.create","id":"a","mesh":"g"},
            {"op":"node.create","id":"block","mesh":"box","translation":[9,0,0]}
        ]),
    );
    let turn = json!({"op":"gears.turn","id":"a","rpm":10});
    let put = |x: f64, m: &str| json!({"op":"node.create","id":"b","mesh":m,"translation":[x,0,0]});
    let w = warned(
        &rt,
        json!([put(0.205, "g"), turn, {"op":"node.delete","id":"b"}]),
    );
    assert!(w.contains("their teeth meet at 0.2000 m"), "{w}");
    let w = warned(
        &rt,
        json!([put(0.9, "g"), turn, {"op":"node.delete","id":"b"}]),
    );
    assert!(w.contains("no other gear runs in 'a'"), "{w}");
    let w = warned(
        &rt,
        json!([put(0.3, "h"), turn, {"op":"node.delete","id":"b"}]),
    );
    assert!(w.contains("different teeth"), "{w}");
    // A row of twenty teeth is 0.63 m long; the wheel stands on its middle and passes 0.63 m a second.
    let row = json!([
        {"op":"mesh.gear","id":"row","kind":"rack","teeth":20,"module":0.01},
        {"op":"node.create","id":"b","mesh":"row","translation":[-0.3,-0.1,0]},
        {"op":"gears.turn","id":"a","rpm":60,"to":60}
    ]);
    let w = warned(&rt, row);
    assert!(w.contains("'a' has run off it at frame 1"), "{w}");
    good(
        &rt,
        json!([{"op":"gears.turn","id":"a","turn":"90*sin(t*3)","to":60}, {"op":"node.delete","id":"b"}]),
    );
    // Three in a ring lock.
    let e = bad(
        &rt,
        json!([put(0.2, "g"),
            {"op":"node.create","id":"c","mesh":"g","translation":[0.1,0.1732051,0]}, turn]),
    );
    assert!(e.contains("locked"), "{e}");
    let e = bad(&rt, json!([{"op":"gears.turn","id":"block","rpm":10}]));
    assert!(e.contains("no teeth"), "{e}");
    let e = bad(&rt, json!([{"op":"gears.turn","id":"a"}]));
    assert!(e.contains("rpm"), "{e}");
    let e = bad(&rt, json!([{"op":"mesh.gear","id":"x","teeth":20}]));
    assert!(e.contains("module"), "{e}");
    let e = bad(
        &rt,
        json!([{"op":"mesh.gear","id":"x","teeth":8,"module":0.1,"spokes":5}]),
    );
    assert!(e.contains("room for spokes"), "{e}");
}

#[test]
fn a_piston_follows_its_crank() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"mesh.box","id":"m","size":[0.1,0.1,0.1]},
            {"op":"node.create","id":"engine","translation":[2,1,0]},
            {"op":"node.create","id":"crank","mesh":"m","parent":"engine"},
            {"op":"node.create","id":"pin","mesh":"m","parent":"crank","translation":[0.1,0,0]},
            {"op":"node.create","id":"piston","mesh":"m","parent":"engine"},
            {"op":"node.create","id":"rod","mesh":"m","parent":"engine"},
            {"op":"motion.formula","id":"crank","turn":"vec3(0, 0, t*720)","to":60},
            {"op":"motion.formula","id":"piston","see":{"pin":"pin"},
             "at":"vec3(0, pin.y + sqrt(0.4^2 - pin.x^2), 0)","to":60},
            {"op":"motion.formula","id":"rod","see":{"pin":"pin","piston":"piston"},
             "at":"pin","toward":"piston","forward":"+y","to":60}
        ]),
    );
    for f in [0.0, 1.0, 3.0, 9.0, 22.0, 60.0] {
        let (pin, piston) = (spot(&rt, "pin", f).0, spot(&rt, "piston", f).0);
        let a = (f / 30.0 * 720.0).to_radians();
        assert!(pin.distance(DVec3::new(2.0 + 0.1 * a.cos(), 1.0 + 0.1 * a.sin(), 0.0)) < 1e-6);
        assert!((pin.distance(piston) - 0.4).abs() < 1e-6, "{f}");
        assert!((piston.x - 2.0).abs() < 1e-9);
        let (at, turn) = spot(&rt, "rod", f);
        assert!(at.distance(pin) < 1e-6);
        assert!((at + turn * DVec3::Y * 0.4).distance(piston) < 1e-5, "{f}");
    }
}

#[test]
fn wheels_turn_as_far_as_the_car_goes() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"mesh.cylinder","id":"m","radius":0.3,"height":0.1,"axis":"x"},
            {"op":"node.create","id":"car"},
            {"op":"node.create","id":"w1","mesh":"m","parent":"car","translation":[0.5,0.3,1]},
            {"op":"node.create","id":"w2","mesh":"m","parent":"car","translation":[-0.5,0.3,1]},
            {"op":"node.create","id":"needle","mesh":"m","translation":[0,3,0]},
            {"op":"track.set","node":"car","path":"translation","keys":[[0,[0,0,0]],[60,[0,0,6]],[90,[0,0,3]]]},
            {"op":"motion.formula","id":["w1","w2"],"see":{"car":"car"},"let":{"far":"car_gone/0.3"},
             "turn":"vec3(deg(far), 0, 0)","to":90},
            {"op":"motion.formula","id":"needle","see":{"w":"w1"},"turn":"vec3(0, 0, -w_turn.x/10)","to":90}
        ]),
    );
    for (f, z) in [(20.0, 2.0f64), (60.0, 6.0), (75.0, 4.5), (90.0, 3.0)] {
        let want = DQuat::from_rotation_x(z / 0.3);
        let got = spot(&rt, "w2", f).1;
        assert!(got.dot(want).abs() > 1.0 - 1e-6, "{f}");
        // Past a whole turn too.
        let want = DQuat::from_rotation_z(-(z / 0.3) / 10.0);
        assert!(spot(&rt, "needle", f).1.dot(want).abs() > 1.0 - 1e-6, "{f}");
    }
}

#[test]
fn many_things_lamps_colours_and_shapes() {
    let rt = Runtime::new(Config::default());
    good(
        &rt,
        json!([
            {"op":"mesh.box","id":"m","size":[0.1,0.1,0.1]},
            {"op":"mesh.shapes","id":"face","source":"m","shapes":{"wide":[{"at":[0,0,0],"radius":1,"scale":[2,1,1]}]}},
            {"op":"material.create","id":"red","base_color":[1,0,0,1]},
            {"op":"light.point","id":"lamp","position":[0,2,0],"lumens":100},
            {"op":"node.create","id":"b_0","mesh":"m","translation":[0,1,0]},
            {"op":"node.create","id":"b_1","mesh":"m","translation":[1,1,0]},
            {"op":"node.create","id":"b_2","mesh":"face","material":"red","translation":[2,1,0]},
            {"op":"motion.formula","id":"b_*","at":"start + vec3(0, i/count*t, 0)","scale":"1+t","opacity":"1-t/2","from":30,"to":60},
            {"op":"motion.formula","id":"b_2","weights":{"wide":"t"},"from":30,"to":60},
            {"op":"motion.formula","id":"lamp","values":{"lumens":"100+900*t","color":"vec3(1,t,0)"},"to":30},
            {"op":"motion.formula","id":"red","values":{"base_color":"mix(#ff0000, #0000ff, t)","roughness":"t*5"},"to":30}
        ]),
    );
    assert!(
        spot(&rt, "b_2", 60.0)
            .0
            .distance(DVec3::new(2.0, 1.0 + 2.0 / 3.0, 0.0))
            < 1e-9
    );
    assert!(spot(&rt, "b_0", 60.0).0.distance(DVec3::new(0.0, 1.0, 0.0)) < 1e-9);
    // The lamp's brightness and colour, the material's and the shape are in the file.
    let v = run(
        &rt,
        json!([]),
        json!([{"kind":"export","format":"glb","inline":true}]),
    );
    let file = v["outputs"][0]["artifacts"][0]["data_base64"]
        .as_str()
        .unwrap();
    let file = base64::engine::general_purpose::STANDARD
        .decode(file)
        .unwrap();
    let long = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&file[20..20 + long]).unwrap();
    let moves = doc["animations"][0]["channels"].to_string();
    for what in [
        "lights/0/intensity",
        "lights/0/color",
        "baseColorFactor",
        "roughnessFactor",
        "weights",
    ] {
        assert!(moves.contains(what), "{what}: {moves}");
    }

    let e = bad(
        &rt,
        json!([{"op":"motion.formula","id":"lamp","values":{"lumen":"1"}}]),
    );
    assert!(e.contains("lumens"), "{e}");
    let e = bad(
        &rt,
        json!([{"op":"motion.formula","id":"lamp","at":"vec3(1)"}]),
    );
    assert!(e.contains("for nodes"), "{e}");
    let e = bad(
        &rt,
        json!([{"op":"motion.formula","id":"b_0","at":"vec3(q, 0, 0)"}]),
    );
    assert!(e.contains("there is no 'q'") && e.contains("start"), "{e}");
    let e = bad(
        &rt,
        json!([{"op":"motion.formula","id":"b_0","see":{"t":"b_1"},"at":"t"}]),
    );
    assert!(e.contains("already means"), "{e}");
    let e = bad(
        &rt,
        json!([{"op":"motion.formula","id":"b_0","see":{"me":"b_0"},"at":"me"}]),
    );
    assert!(e.contains("moves along"), "{e}");
    let e = bad(&rt, json!([{"op":"motion.formula","id":"b_0"}]));
    assert!(e.contains("say what"), "{e}");
}
