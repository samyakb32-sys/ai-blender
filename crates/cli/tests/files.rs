//! What the command line leaves on the disk, and what it can tell of the requests.

use std::io::Write as _;
use std::process::{Command, Stdio};

fn engine3d(args: &[&str], input: &str) -> (bool, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_engine3d"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = c.wait_with_output().unwrap();
    let text = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8(text).unwrap())
}

#[test]
fn a_file_without_a_name_gets_that_of_its_scene() {
    let dir = std::env::temp_dir().join(format!("engine3d-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let request = r#"{"version":1,"scene":"toy","ops":[{"op":"mesh.box","id":"b"},
        {"op":"node.create","id":"n","mesh":"b"}],"outputs":[
        {"kind":"export","format":"glb"},{"kind":"export","format":"glb","nodes":["n"]},
        {"kind":"export","format":"stl"},{"kind":"export","format":"obj","path":"own.obj"}]}"#;
    let request = request.replace('\n', " ");
    let to = dir.to_str().unwrap();
    let (ok, said) = engine3d(&["apply", "-", "--out", to, "--no-gpu"], &request);
    let mut there: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    std::fs::remove_dir_all(&dir).unwrap();
    there.sort();
    assert!(ok, "{said}");
    assert_eq!(
        there,
        ["own.mtl", "own.obj", "toy.glb", "toy.stl", "toy_2.glb"],
        "{said}"
    );
}

#[test]
fn the_schema_knows_outputs_too() {
    for (name, field) in [
        ("render", "ground_color"),
        ("export", "clips"),
        ("check", "floor"),
        ("mesh.box", "size"),
    ] {
        let (ok, said) = engine3d(&["schema", name], "");
        assert!(ok && said.contains(field), "{name}: {said}");
    }
    let (ok, said) = engine3d(&["schema", "rendr"], "");
    assert!(
        !ok && said.contains("render") && said.contains("mesh.box"),
        "{said}"
    );
    for (name, meant) in [
        ("person.create", "character.create"),
        ("mesh.bxo", "mesh.box"),
        ("video.create", "texture.create"),
    ] {
        let (ok, said) = engine3d(&["schema", name], "");
        let best = said.split_once("Did you mean ").map_or("", |(_, b)| b);
        let best = best.split_once('?').map_or("", |(b, _)| b);
        assert!(!ok && best.contains(meant), "{name}: {said}");
    }
}

#[test]
fn a_file_without_an_ending_gets_that_of_its_format() {
    let dir = std::env::temp_dir().join(format!("engine3d-endings-{}", std::process::id()));
    let ask = r#"{"version":1,"scene":"s","ops":[{"op":"mesh.box","id":"b","size":[1,1,1]},{"op":"node.create","id":"n","mesh":"b"}],
        "outputs":[{"kind":"export","format":"glb","path":"out/box"},{"kind":"export","format":"stl","path":"out/box"},
        {"kind":"export","format":"3mf","path":"box"},{"kind":"export","format":"obj","path":"own.name"}]}"#
        .replace('\n', " ");
    let (ok, said) = engine3d(&["apply", "-", "--out", dir.to_str().unwrap()], &ask);
    assert!(ok, "{said}");
    for name in ["out/box.glb", "out/box.stl", "box.3mf", "own.name"] {
        assert!(dir.join(name).is_file(), "{name}: {said}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_written_over_is_told() {
    let dir = std::env::temp_dir().join(format!("engine3d-over-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let one = |path: &str| {
        format!(
            r#"{{"version":1,"ops":[{{"op":"mesh.box","id":"b"}},{{"op":"node.create","id":"n","mesh":"b"}}],"outputs":[{{"kind":"export","format":"glb","path":"{path}"}}]}}"#
        )
    };
    let two = one("a.glb").replace(r#""version":1"#, r#""version":1,"scene":"t""#);
    let three = one("b.glb").replace(r#""version":1"#, r#""version":1,"scene":"u""#);
    let text = [one("a.glb"), two, three].join("\n");
    let args = ["apply", "-", "--out", dir.to_str().unwrap(), "--no-gpu"];
    let (ok, said) = engine3d(&args, &text);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(ok, "{said}");
    let told: Vec<bool> = said.lines().map(|l| l.contains("written over")).collect();
    assert_eq!(told, [false, true, false], "{said}");
}
