//! Scenes as one web page.
use base64::Engine as _;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn run(rt: &Runtime, ops: Value, output: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":[output]}));
    serde_json::to_value(&r).unwrap()
}

fn page(v: &Value) -> String {
    let o = &v["outputs"][0];
    assert_eq!(o["ok"], true, "{v}");
    assert_eq!(o["artifacts"][0]["mime"], "text/html");
    let data = o["artifacts"][0]["data_base64"].as_str().unwrap();
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap();
    String::from_utf8(data).unwrap()
}

fn settings(page: &str) -> Value {
    let text = page.split_once(r#"type="application/json">"#).unwrap().1;
    serde_json::from_str(text.split_once("</script>").unwrap().0).unwrap()
}

#[test]
fn a_scene_becomes_one_page() {
    let rt = Runtime::new(Config::default());
    let ops = json!([
        {"op":"mesh.box","id":"m","size":[1,1,1]},
        {"op":"node.create","id":"crate","mesh":"m"},
        {"op":"light.sun","id":"sun","elevation_deg":40},
        {"op":"camera.look_at","id":"far","eye":[3,2,5],"target":[0,0,0]},
        {"op":"camera.look_at","id":"near","eye":[1,1,2],"target":[0,0,0]}
    ]);
    let v = run(
        &rt,
        ops,
        json!({"kind":"export","format":"html","inline":true}),
    );
    let text = page(&v);
    assert!(text.starts_with("<!doctype html>") && text.trim_end().ends_with("</html>"));
    assert!(text.contains("<title>scene</title>"));
    let s = settings(&text);
    // The sun shines, so it is outdoors; no camera is named.
    assert_eq!((&s["look"], &s["camera"]), (&json!("sky"), &Value::Null));
    assert_eq!((&s["ground"], &s["spin"]), (&json!(true), &json!(false)));

    // The scene's own settings are the page's, unless it says otherwise.
    let ops = json!([{"op":"render.settings","camera":"near","preset":"studio","tonemap":"neutral","background":[1,0.5,0]}]);
    let v = run(
        &rt,
        ops,
        json!({"kind":"export","format":"html","inline":true}),
    );
    let s = settings(&page(&v));
    assert_eq!(
        (&s["look"], &s["camera"], &s["tone"]),
        (&json!("studio"), &json!("near"), &json!(1))
    );
    assert_eq!(s["background"], json!([1.0, 0.7354, 0.0]));
    let out = json!({"kind":"export","format":"html","inline":true,
        "page":{"title":"A <crate>","camera":"far","preset":"sky","background":[0,0,0],"ground":false,"spin":true}});
    let text = page(&run(&rt, json!([]), out));
    let s = settings(&text);
    assert!(text.contains("<title>A &lt;crate></title>"));
    assert_eq!(
        (&s["look"], &s["camera"], &s["spin"]),
        (&json!("sky"), &json!("far"), &json!(true))
    );
}

#[test]
fn what_does_not_go_is_said() {
    let rt = Runtime::new(Config::default());
    let ops =
        json!([{"op":"mesh.box","id":"m","size":[1,1,1]},{"op":"node.create","id":"n","mesh":"m"}]);
    run(&rt, ops, json!({"kind":"check"}));
    for (more, path, says) in [
        (
            json!({"page":{"camera":"nope"}}),
            "/outputs/0/page/camera",
            "no camera named 'nope'",
        ),
        (
            json!({"page":{"preset":"flat"}}),
            "/outputs/0/page/preset",
            "`studio` or `sky`",
        ),
        (
            json!({"page":{"background":[2,0,0]}}),
            "/outputs/0/page/background",
            "0 to 1",
        ),
        (json!({"sidecar":true}), "/outputs/0/sidecar", "glb"),
        (json!({"solid":true}), "/outputs/0/solid", "stl"),
        (json!({"format":"glb","page":{}}), "/outputs/0/page", "html"),
    ] {
        let mut out = json!({"kind":"export","format":"html","inline":true});
        for (k, v) in more.as_object().unwrap() {
            out[k] = v.clone();
        }
        let v = run(&rt, json!([]), out);
        let e = &v["outputs"][0]["error"];
        assert_eq!(e["path"], path, "{v}");
        assert!(e["message"].as_str().unwrap().contains(says), "{v}");
    }
}
