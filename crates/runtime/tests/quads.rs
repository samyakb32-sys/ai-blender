//! `mesh.modify` with `quads`: a new skin of four-sided faces.

use engine3d_runtime::{Config, Runtime};
use serde_json::json;

#[test]
fn a_creature_keeps_its_joints_and_a_cut_solid_its_edges() {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"creature.create","id":"d","kind":"dragon"},
        {"op":"mesh.modify","id":"tidy","node":"d_body","steps":[{"kind":"quads","faces":2000}]},
        {"op":"character.move","character":"d","steps":[{"kind":"walk","seconds":1}]},
        {"op":"mesh.box","id":"b","size":[2,1,1]},{"op":"mesh.cylinder","id":"c","radius":0.3,"height":3},
        {"op":"mesh.boolean","id":"k","operation":"difference","base":"b","tools":[{"mesh":"c"}]},
        {"op":"mesh.modify","id":"k4","source":"k","steps":[{"kind":"quads","faces":900,"symmetric":"x"}]}
    ]}));
    assert!(r.error.is_none(), "{:?}", r.error);
    let s = rt.session("s").lock().unwrap().snapshot();
    let skin = &s.meshes["tidy"];
    assert!((1500..2600).contains(&skin.mesh.faces.len()));
    assert!(skin.mesh.faces.iter().all(|f| f.indices.len() == 4));
    let (old, new) = (&s.meshes["k"].mesh, &s.meshes["k4"].mesh);
    assert!(
        (old.volume() - new.volume()).abs() < 0.01,
        "{} {}",
        old.volume(),
        new.volume()
    );
    assert!(new.topology().closed_manifold);
    assert!(new.faces.iter().all(|f| f.indices.len() == 4));
}

#[test]
fn what_cannot_be_done_is_said() {
    let rt = Runtime::new(Config::default());
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"mesh.box","id":"b","size":[2,1,1]},
        {"op":"mesh.modify","id":"q","source":"b","steps":[{"kind":"move","by":"vec3(3,0,0)"},{"kind":"quads","symmetric":"x"}]}
    ]}));
    let e = r.error.as_ref().unwrap();
    assert!(e.message.contains("both sides"), "{}", e.message);
}
