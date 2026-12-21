//! Runs the shared constraint data files as regression tests:
//! `docs/design/constraints/cases2.json` (expected positions and errors) and
//! `bench/tasks/constraints.json` (each benchmark task with a reference solution, then the
//! grader's probe, requiring satisfied constraints and no warning or error from `check`).

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn load(rel: &str) -> Value {
    let path = format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

fn rt() -> Runtime {
    Runtime::new(Config::default())
}

fn apply(rt: &Runtime, req: Value) -> Value {
    serde_json::to_value(rt.apply_value(req)).unwrap()
}

fn world(inspect: &Value, id: &str) -> Vec<f64> {
    let n = inspect["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id);
    let n = n.unwrap_or_else(|| panic!("no node {id}"));
    n["world_translation"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

fn close(case: &str, got: &[f64], want: &Value, tol: f64) {
    let want: Vec<f64> = want
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(
        got.iter().zip(&want).all(|(a, b)| (a - b).abs() <= tol),
        "{case}: got {got:?}, want {want:?}"
    );
}

#[test]
fn cases2_match_their_expected_results() {
    let file = load("docs/design/constraints/cases2.json");
    let tol = file["tolerance_m"].as_f64().unwrap();
    for case in file["cases"].as_array().unwrap() {
        let name = case["request"]["scene"].as_str().unwrap();
        let r = apply(&rt(), case["request"].clone());
        let want = &case["expected"];
        if let Some(e) = want.get("error") {
            assert_eq!(r["ok"], false, "{name}: {r:#}");
            assert_eq!(r["error"]["code"], e["code"], "{name}: {r:#}");
            assert_eq!(r["error"]["path"], e["path"], "{name}: {r:#}");
            continue;
        }
        assert_eq!(r["ok"], true, "{name}: {r:#}");
        for (id, w) in want["world_translation"].as_object().unwrap() {
            let rows: Vec<&Value> = if w[0].is_array() {
                w.as_array().unwrap().iter().collect()
            } else {
                vec![w]
            };
            for (i, row) in rows.iter().enumerate() {
                let out = &r["outputs"][i];
                assert_eq!(out["ok"], true, "{name} output {i}: {out:#}");
                close(
                    &format!("{name}[{i}]"),
                    &world(&out["inspect"], id),
                    row,
                    tol,
                );
            }
        }
    }
}

/// A reference answer for each benchmark task, as an agent following the guide would send.
fn solution(task: &str) -> Value {
    match task {
        "carry" => json!({"op":"node.update","id":"f","parent":"t","translation":[2,0,0]}),
        "stack" => json!({"op":"constraint.rest","id":"rule","node":"f","target":"t"}),
        "edge" => json!({"op":"constraint.align","id":"rule","node":"f","target":"t",
                         "axis":"x","face":"min","to":"max","offset":0.25}),
        "world" => json!({"op":"constraint.offset","id":"rule","node":"f","target":"t",
                          "offset":[2,0,0]}),
        "socket" => json!({"op":"constraint.attach","id":"rule","node":"f","target":"t",
                           "point":[2,0,0]}),
        "limit" => json!({"op":"constraint.inside","id":"rule","node":"f","target":"t"}),
        "pair" => json!({"op":"constraint.mirror","id":"rule","node":"f","target":"t"}),
        "slide" => json!({"op":"constraint.rest","id":"rule","node":"f","target":"t",
                          "slide":true}),
        other => panic!("no reference solution for task {other}"),
    }
}

#[test]
fn benchmark_tasks_pass_with_reference_solutions() {
    let file = load("bench/tasks/constraints.json");
    let g = &file["grading"];
    let tol = g["tolerance_m"].as_f64().unwrap();
    let node = g["node"].as_str().unwrap();
    let forbidden: Vec<&Value> = g["forbidden_severities"]
        .as_array()
        .unwrap()
        .iter()
        .collect();
    for task in file["tasks"].as_array().unwrap() {
        let id = task["id"].as_str().unwrap();
        let rt = rt();
        let req = |ops: Value| json!({"version":1,"scene":id,"ops":ops,"outputs":g["outputs"]});
        assert_eq!(
            apply(&rt, req(task["setup"].clone()))["ok"],
            true,
            "{id} setup"
        );
        let check = &task["check"];
        for (stage, ops, want) in [
            ("initial", json!([solution(id)]), &check["initial"]),
            ("after", json!([check["probe"]]), &check["after"]),
        ] {
            let r = apply(&rt, req(ops));
            assert_eq!(r["ok"], true, "{id} {stage}: {r:#}");
            let inspect = &r["outputs"][0]["inspect"];
            close(&format!("{id} {stage}"), &world(inspect, node), want, tol);
            for c in inspect["constraints"].as_array().into_iter().flatten() {
                assert_eq!(c["satisfied"], true, "{id} {stage}: {c:#}");
                assert!(c["error_m"].as_f64().unwrap() <= g["max_error_m"].as_f64().unwrap());
            }
            let rel = &check["relation"];
            let found = if let Some(p) = rel.get("parent") {
                inspect["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|n| n["id"] == node && &n["parent"] == p)
            } else {
                let subset = |op: &Value| rel.as_object().unwrap().iter().all(|(k, v)| &op[k] == v);
                inspect["constraints"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|c| subset(&c["op"]))
            };
            assert!(
                found,
                "{id} {stage}: relation {rel} not found in {inspect:#}"
            );
            assert_eq!(
                r["outputs"][1]["ok"], true,
                "{id} {stage}: check failed: {r:#}"
            );
            let issues = r["outputs"][1]["check"]["issues"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for i in issues {
                assert!(
                    !forbidden.contains(&&i["severity"]),
                    "{id} {stage}: check issue {i:#}"
                );
            }
        }
    }
}
