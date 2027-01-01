//! Feathers on any mesh: `mesh.hair` with `feathers`.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value) -> Value {
    let r = rt.apply_value(json!({"version": 1, "scene": "s", "ops": ops}));
    serde_json::to_value(r).unwrap()
}

fn ball(more: Value) -> Value {
    let mut hair = json!({"op": "mesh.hair", "id": "down", "source": "ball", "feathers": "round",
        "count": 20000, "length": 0.1});
    hair.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    json!([{"op": "mesh.sphere", "id": "ball", "radius": 0.3}, hair])
}

fn points(rt: &Runtime) -> Vec<[f64; 3]> {
    let s = rt.session("s");
    let scene = s.lock().unwrap().snapshot();
    scene.meshes["down"].mesh.positions.clone()
}

fn far(p: [f64; 3]) -> f64 {
    p.iter().map(|v| v * v).sum::<f64>().sqrt()
}

#[test]
fn they_lie_on_the_surface_all_over_it_and_overlap() {
    let rt = Runtime::new(Config::default());
    let r = run(&rt, ball(json!({})));
    assert!(r["error"].is_null(), "{r}");
    let p = points(&rt);
    // Five rows of three corners each.
    let feathers: Vec<&[[f64; 3]]> = p.chunks_exact(15).collect();
    // So many that they cover it about three times: 1.13 m2 by 0.1 x 0.06 m.
    assert!((350..1500).contains(&feathers.len()), "{}", feathers.len());
    for f in &feathers {
        for (i, q) in f.iter().enumerate() {
            let high = far(*q) - 0.3;
            assert!(
                (-0.012..0.03).contains(&high),
                "corner {i} is {high} m high"
            );
        }
        // Combed downwards unless told otherwise.
        assert!(f[13][1] < f[1][1] + 0.01);
    }
    for top in [-0.2, 0.0, 0.2] {
        let n = feathers.iter().filter(|f| f[1][1] > top).count();
        let share = n as f64 / feathers.len() as f64;
        let due = (0.3 - top) / 0.6;
        assert!((share - due).abs() < 0.06, "{share} above {top}, not {due}");
    }
    for (i, a) in feathers.iter().enumerate() {
        for b in &feathers[i + 1..] {
            let d = [0, 1, 2].map(|k| a[1][k] - b[1][k]);
            assert!(far(d) > 0.02, "two grow at one place");
        }
    }
}

#[test]
fn their_material_comes_with_them() {
    let rt = Runtime::new(Config::default());
    let r = run(&rt, ball(json!({"feathers": "long"})));
    assert!(r["error"].is_null(), "{r}");
    assert!(r.to_string().contains("down_mat"), "{r}");
    let more = json!([{"op": "node.create", "id": "n", "mesh": "down", "material": "down_mat"}]);
    let r = run(&rt, more);
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn they_sway_in_the_wind() {
    let rt = Runtime::new(Config::default());
    let r = run(
        &rt,
        ball(json!({"wind": [6, 0, 0], "to": 12, "count": 200})),
    );
    assert!(r["error"].is_null(), "{r}");
    let s = rt.session("s");
    let scene = s.lock().unwrap().snapshot();
    let keys = &scene.meshes["down"].moves.as_ref().unwrap().keys;
    assert!(keys.len() > 2);
    assert_ne!(keys[0].1, keys[1].1);
    // Not into what they lie on, on the side where the wind comes from either.
    for p in keys.iter().flat_map(|k| &k.1) {
        let high = far(p.map(f64::from)) - 0.3;
        assert!(high > -0.014, "{high} m high");
    }
}

#[test]
fn blades_and_taken_names_are_refused() {
    let rt = Runtime::new(Config::default());
    let r = run(&rt, ball(json!({"blades": true})));
    assert_eq!(r["error"]["path"], "/ops/1/blades", "{r}");
    let mut ops = ball(json!({}));
    let own = json!({"op": "material.create", "id": "down_mat"});
    ops.as_array_mut().unwrap().insert(0, own);
    let r = run(&rt, ops);
    assert_eq!(r["error"]["code"], "DUPLICATE_ID", "{r}");
}
