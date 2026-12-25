//! Characters that talk: what lips, jaw, head and lids do for words and for a recording, what
//! is told, and the voices of a film.

use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn run(rt: &Runtime, ops: Value, outputs: Value) -> Value {
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":ops,"outputs":outputs}));
    serde_json::to_value(&r).unwrap()
}

/// A sheet with the shapes a talking face has.
fn face() -> Value {
    let up = |by: f64| json!([{"at":[0,0,0],"radius":0.5,"move":[0,by,0]}]);
    json!([
        {"op":"mesh.plane","id":"flat","size":[2,2],"divisions":4},
        {"op":"mesh.shapes","id":"skin","source":"flat","shapes":{"open":up(0.1),"oo":up(0.2),"press":up(0.3),"smile":up(0.4),"blink":up(0.5)}},
        {"op":"node.create","id":"face","mesh":"skin"}])
}

/// The shapes of `node` at each frame.
fn weights(rt: &Runtime, node: &str, frames: std::ops::Range<i64>) -> Vec<BTreeMap<String, f64>> {
    let looks: Vec<Value> = frames
        .map(|f| json!({"kind":"inspect","nodes":[node],"frame":f}))
        .collect();
    let v = run(rt, json!([]), json!(looks));
    assert_eq!(v["ok"], true, "{v}");
    let of = |o: &Value| -> BTreeMap<String, f64> {
        let shapes = &o["inspect"]["nodes"][0]["shapes"];
        serde_json::from_value(shapes.clone()).unwrap_or_default()
    };
    v["outputs"].as_array().unwrap().iter().map(of).collect()
}

fn at(w: &BTreeMap<String, f64>, k: &str) -> f64 {
    w.get(k).copied().unwrap_or(0.0)
}

/// The frame at which the notes say `word` begins.
fn told(v: &Value, word: &str) -> usize {
    let notes = v["notes"].to_string();
    let i = notes.find(&format!("{word} ")).expect(&notes) + word.len() + 1;
    let digits: String = notes[i..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().expect(&notes)
}

#[test]
fn lips_close_on_m_open_on_a_and_round_on_oo() {
    let rt = Runtime::new(Config::default());
    assert_eq!(run(&rt, face(), json!([]))["ok"], true);
    let say = json!({"op":"character.speak","character":"face","text":"mama, too","from":10});
    let v = run(&rt, json!([say]), json!([]));
    assert_eq!(v["ok"], true, "{v}");
    let w = weights(&rt, "face", 0..70);
    let (mama, too) = (told(&v, "mama"), told(&v, "too"));
    assert!((10..14).contains(&mama), "{v}");
    let most =
        |k: &str, r: std::ops::Range<usize>| w[r].iter().map(|w| at(w, k)).fold(0.0, f64::max);
    assert!(most("open", 0..10) == 0.0, "it speaks too soon");
    assert!(most("open", mama..too) > 0.3);
    // Between the two vowels the lips meet.
    let open: Vec<f64> = w[mama..too].iter().map(|w| at(w, "open")).collect();
    let first = open.iter().position(|o| *o > 0.25).unwrap();
    let shut = open[first..].iter().position(|o| *o < 0.05);
    let again = shut.and_then(|k| open[first + k..].iter().position(|o| *o > 0.2));
    assert!(again.is_some(), "{open:?}");
    assert!(most("press", mama..too) > 0.2);
    assert!(most("oo", too..too + 14) > 0.4, "{w:?}");
    assert!(most("oo", mama..too.saturating_sub(5)) < 0.2);
    // And all is quiet again at the end.
    assert!(at(&w[69], "open") < 1e-6 && at(&w[69], "oo") < 1e-6);
}

#[test]
fn a_smile_stays_and_old_keys_outside_of_the_words_do_too() {
    let rt = Runtime::new(Config::default());
    assert_eq!(run(&rt, face(), json!([]))["ok"], true);
    let v = run(
        &rt,
        json!([
            {"op":"shape.set","node":"face","weights":{"smile":0.4},"keys":{"open":[[0,0.0],[6,0.9],[12,0.0],[100,0.0],[106,0.7]]}},
            {"op":"character.speak","character":"face","text":"hello there","from":20,"still":true}]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let w = weights(&rt, "face", 0..110);
    assert!((at(&w[6], "open") - 0.9).abs() < 1e-6, "{:?}", w[6]);
    assert!((at(&w[106], "open") - 0.7).abs() < 1e-6);
    assert!(w[90..100].iter().all(|w| at(w, "open") < 1e-6));
    assert!((at(&w[0], "smile") - 0.4).abs() < 1e-6);
    // Still means that only the mouth moves.
    assert!(w.iter().all(|w| at(w, "blink") == 0.0));
    assert!(w[20..45].iter().any(|w| at(w, "open") > 0.2));
}

#[test]
fn people_nod_and_blink_and_animals_move_their_jaws() {
    let rt = Runtime::new(Config::default());
    let v = run(
        &rt,
        json!([
            {"op":"animal.create","id":"cat","kind":"cat","fur":0},
            {"op":"character.speak","character":"cat","text":"I would like some fish, and I would like it now. Is that a problem?"}]),
        json!([]),
    );
    assert_eq!(v["ok"], true, "{v}");
    let looks: Vec<Value> = (0..120)
        .map(|f| json!({"kind":"inspect","nodes":["cat_jaw","cat_head"],"frame":f}))
        .collect();
    let v = run(&rt, json!([]), json!(looks));
    // How far each turns from where it was, in degrees.
    let most = |id: &str| -> f64 {
        let turn = |o: &Value| -> Vec<f64> {
            let nodes = o["inspect"]["nodes"].as_array().unwrap();
            let n = nodes.iter().find(|n| n["id"] == id).unwrap();
            serde_json::from_value(n["world_rotation"].clone()).unwrap()
        };
        let all: Vec<Vec<f64>> = v["outputs"].as_array().unwrap().iter().map(turn).collect();
        let dot = |q: &Vec<f64>| q.iter().zip(&all[119]).map(|(a, b)| a * b).sum::<f64>();
        let far = all
            .iter()
            .map(|q| 2.0 * dot(q).abs().min(1.0).acos().to_degrees());
        far.fold(0.0, f64::max)
    };
    let (jaw, head) = (most("cat_jaw"), most("cat_head"));
    assert!(
        (12.0..32.0).contains(&jaw),
        "the jaw opens by {jaw} degrees"
    );
    assert!(
        (1.0..12.0).contains(&head),
        "the head moves by {head} degrees"
    );
}

#[test]
fn a_recording_moves_the_lips_with_and_without_its_words() {
    let dir = std::env::temp_dir().join(format!("e3d_speak_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A made voice, half a second of silence before it.
    let voice = engine3d_sound::speech::Voice::named("man").unwrap();
    let said = engine3d_sound::speech::read("banana moon");
    let mut wave = vec![0.0f32; engine3d_sound::RATE / 2];
    wave.extend(engine3d_sound::speech::speak(
        &said,
        &said.paced(None),
        voice,
        false,
    ));
    let wav = engine3d_sound::file::wav_bytes(&[wave.clone(), wave]);
    std::fs::write(dir.join("v.wav"), wav).unwrap();
    for text in [None, Some("banana moon")] {
        let rt = Runtime::new(Config {
            asset_root: Some(dir.clone()),
            ..Default::default()
        });
        assert_eq!(run(&rt, face(), json!([]))["ok"], true);
        let mut say = json!({"op":"character.speak","character":"face","path":"v.wav"});
        if let Some(t) = text {
            say["text"] = json!(t);
        }
        let v = run(&rt, json!([say]), json!([]));
        assert_eq!(v["ok"], true, "{v}");
        let w = weights(&rt, "face", 0..50);
        let open =
            |r: std::ops::Range<usize>| w[r].iter().map(|w| at(w, "open")).fold(0.0, f64::max);
        assert!(open(0..12) < 0.05, "{text:?}: open before the voice");
        assert!(open(14..40) > 0.2, "{text:?}: {w:?}");
        if text.is_some() {
            assert!((13..19).contains(&told(&v, "banana")), "{v}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_cannot_be_said_is_told() {
    let rt = Runtime::new(Config::default());
    assert_eq!(run(&rt, face(), json!([]))["ok"], true);
    let no = |more: Value, field: &str, part: &str| {
        let mut op = json!({"op":"character.speak","character":"face"});
        for (k, v) in more.as_object().unwrap() {
            op[k] = v.clone();
        }
        let v = run(&rt, json!([op]), json!([]));
        assert_eq!(v["ok"], false, "{v}");
        let e = v["error"].to_string();
        assert!(e.contains(field) && e.contains(part), "{e}");
    };
    no(json!({}), "/ops/0", "nothing to say");
    no(json!({"text":"..."}), "text", "");
    no(json!({"text":"hi","strength":-1}), "strength", "");
    no(json!({"path":"none.wav"}), "path", "");
    no(json!({"text":"hi","seconds":0}), "seconds", "");
    let mut long = "word ".repeat(2000);
    long.push('!');
    no(json!({"text":long}), "text", "");
    // A thing without a mouth.
    let v = run(
        &rt,
        json!([{"op":"node.create","id":"stone"},{"op":"character.speak","character":"stone","text":"hi"}]),
        json!([]),
    );
    assert!(v["error"].to_string().contains("mouth"), "{v}");
}
