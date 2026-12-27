//! Films: shots joined to one video, with sounds where they belong.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::sync::Arc;

/// A runtime with a red box that drops at frame 30 on one side, or `None` without a GPU.
fn stage() -> Option<Runtime> {
    let renderer = Arc::new(GpuRenderer::with_slots(1));
    if let Err(e) = renderer.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    let config = Config {
        asset_root: Some(std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))),
        ..Config::default()
    };
    let rt = Runtime::new(config).with_renderer(renderer);
    // It falls 1.96 m in 19 frames.
    let fall: Vec<Value> = (11..=30)
        .map(|f| {
            let t = f64::from(f - 11) / 30.0;
            json!([f, [3.0, 2.47 - 4.905 * t * t, 0]])
        })
        .chain([json!([31, [3.0, 0.5, 0]]), json!([90, [3.0, 0.5, 0]])])
        .collect();
    let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[
        {"op":"material.create","id":"red","base_color":[1,0,0,1]},
        {"op":"mesh.box","id":"b","size":[1,1,1]},
        {"op":"node.create","id":"box","mesh":"b","material":"red","translation":[3,2.47,0]},
        {"op":"track.set","node":"box","path":"translation","keys":fall,"interpolation":"linear"},
        {"op":"camera.look_at","id":"near","eye":[3,1,4],"target":[3,1,0]},
        {"op":"camera.look_at","id":"left","eye":[0,1,6],"target":[0,1,0]},
        {"op":"camera.look_at","id":"away","eye":[0,1,16],"target":[0,1,20]},
        {"op":"camera.move","camera":"left","keys":[{"frame":0},{"frame":60,"eye":[1,1,6]}]}],
        "outputs":[]}));
    assert!(r.ok, "{r:?}");
    Some(rt)
}

fn film(rt: &Runtime, mut req: Value) -> engine3d_protocol::OutputResult {
    let o = req.as_object_mut().unwrap();
    o.insert("kind".into(), json!("film"));
    o.entry("size").or_insert(json!([48, 32]));
    let mut r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[req]}));
    r.outputs.remove(0)
}

fn bytes(rt: &Runtime, out: &engine3d_protocol::OutputResult, mime: &str) -> Vec<u8> {
    let a = out.artifacts.iter().find(|a| a.mime == mime);
    rt.artifact(&a.unwrap().id).expect("stored").bytes.to_vec()
}

/// Loudest sample of (left, right) from one second to another.
fn loud(wav: &[u8], from: f64, to: f64) -> (f64, f64) {
    let at = |s: f64| 44 + (s * 48_000.0) as usize * 4;
    let mut most = (0i32, 0i32);
    for f in wav[at(from)..at(to).min(wav.len())].chunks_exact(4) {
        let side = |i: usize| i32::from(i16::from_le_bytes([f[i], f[i + 1]])).abs();
        most = (most.0.max(side(0)), most.1.max(side(2)));
    }
    (f64::from(most.0) / 32767.0, f64::from(most.1) / 32767.0)
}

#[test]
fn shots_are_joined_and_sounds_fall_where_things_happen() {
    let Some(rt) = stage() else { return };
    let r = film(
        &rt,
        json!({"wav":true,"shots":[
            {"color":[0,0,1],"seconds":0.5},
            {"camera":"near","from":0,"to":44,"dissolve":0.2,"titles":[{"text":"Hi","place":"top"}]},
            {"camera":"left","from":20,"to":39,"seconds":1.0},
            {"camera":"away","from":50,"seconds":0.5,"fade_out":0.2}],
          "sound":[{"make":"thud","hits":["bo*"]},{"make":"beep","frame":3,"volume":0.1},
            {"make":"click","shot":3,"at":0.2,"pan":-1}]}),
    );
    assert!(r.ok, "{:?}", r.error);
    let report = r.film.as_ref().unwrap();
    // 15 + 45 - 6 + 30 + 15 pictures.
    assert_eq!(report.pictures, 99);
    let starts: Vec<f64> = report.shots.iter().map(|s| s.start).collect();
    for (a, b) in starts.iter().zip([0.0, 0.3, 1.8, 2.8]) {
        assert!((a - b).abs() < 1e-9, "{starts:?}");
    }
    // The box lands at frame 30: a second into the near shot, and half way through the slow one.
    let near = |a: &[f64], b: &[f64]| {
        assert!(
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.06),
            "{a:?}"
        );
    };
    near(&report.sounds[0], &[1.3, 2.3]);
    near(&report.sounds[1], &[0.4]);
    near(&report.sounds[2], &[3.0]);
    let mp4 = bytes(&rt, &r, "video/mp4");
    let find = |tag: &[u8]| mp4.windows(4).position(|w| w == tag);
    assert!(find(b"av01").is_some() && find(b"Opus").is_some() && find(b"dOps").is_some());
    let wav = bytes(&rt, &r, "audio/wav");
    assert_eq!(wav.len(), 44 + 158_400 * 4);
    assert!(loud(&wav, 0.0, 0.35).0 < 1e-3 && loud(&wav, 0.7, 1.15).0 < 1e-3);
    // Straight ahead and near, then to the right and farther off.
    let (l, r1) = loud(&wav, 1.25, 1.7);
    assert!(l > 0.3 && (l - r1).abs() < 0.1, "{l} {r1}");
    let (l, r2) = loud(&wav, 2.25, 2.7);
    assert!(r2 > l * 1.5 && r2 < r1, "{l} {r2}");
    let (l, r) = loud(&wav, 2.95, 3.2);
    assert!(l > 0.3 && r < 1e-3, "{l} {r}");
}

#[test]
fn the_sheet_shows_every_shot_through_its_own_camera() {
    let Some(rt) = stage() else { return };
    let r = film(
        &rt,
        json!({"look":{"preset":"flat","background":[0,0,0]},"shots":[
            {"color":[0,0,1],"seconds":0.2},{"camera":"near","from":40,"to":45},
            {"camera":"away","from":40,"seconds":0.2},
            {"camera":"away","from":40,"seconds":0.2,"look":{"background":[0,1,0]}},
            {"camera":"near","from":40,"seconds":0.1}]}),
    );
    assert!(r.ok, "{:?}", r.error);
    assert!(r
        .film
        .as_ref()
        .unwrap()
        .shots
        .iter()
        .all(|s| s.sound_db.is_none()));
    let png = bytes(&rt, &r, "image/png");
    let mut p = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut rgb = vec![0; p.output_buffer_size().unwrap()];
    p.next_frame(&mut rgb).unwrap();
    // Three in a row, each 48 x 32.
    let at = |k: usize| {
        let (x, y) = (k % 3 * 48 + 24, k / 3 * 32 + 20);
        let i = (y * 144 + x) * 3;
        [rgb[i], rgb[i + 1], rgb[i + 2]]
    };
    assert_eq!((at(0), at(2), at(3)), ([0, 0, 255], [0, 0, 0], [0, 255, 0]));
    for k in [1, 4] {
        let [r, g, b] = at(k);
        assert!(r > 120 && g < 60 && b < 60, "{:?}", at(k));
    }
    // A film without sound has no track for it.
    let mp4 = bytes(&rt, &r, "video/mp4");
    assert!(!mp4.windows(4).any(|w| w == b"Opus"));
}

#[test]
fn a_shot_shows_its_labels() {
    let Some(rt) = stage() else { return };
    let whites = |labels: Value| {
        let look = json!({"preset":"flat","background":[0,0,0],"labels":labels});
        let r = film(
            &rt,
            json!({"size":[192,96],"shots":[{"camera":"near","from":40,"to":45,"look":look}]}),
        );
        assert!(r.ok, "{:?}", r.error);
        let png = bytes(&rt, &r, "image/png");
        let mut p = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut rgb = vec![0; p.output_buffer_size().unwrap()];
        p.next_frame(&mut rgb).unwrap();
        rgb.chunks(3).filter(|p| p.iter().all(|c| *c > 240)).count()
    };
    assert_eq!(whites(json!([])), 0);
    assert!(whites(json!([{"text":"A box","node":"box"}])) > 100);
}

#[test]
fn frames_through_a_moving_camera_are_the_same_alone_and_together() {
    let Some(rt) = stage() else { return };
    let shot = |frames: Value| {
        let r = rt.apply_value(json!({"version":1,"scene":"s","ops":[],"outputs":[
            {"kind":"render","cameras":["left","near"],"size":[64,48],"preset":"sky","frames":frames}]}));
        assert!(r.outputs[0].ok, "{:?}", r.outputs[0].error);
        let art = r.outputs[0].artifacts.iter();
        art.map(|a| rt.artifact(&a.id).unwrap().bytes.to_vec())
            .collect::<Vec<_>>()
    };
    let ev = json!([0, 20, 60]);
    let all = shot(ev);
    for (j, f) in [0, 20, 60].into_iter().enumerate() {
        let one = shot(json!([f]));
        assert!(all[j] == one[0] && all[3 + j] == one[1], "frame {f}");
    }
    assert!(all[0] != all[2]);
}

#[test]
fn a_file_is_heard_trimmed_looped_and_at_another_pitch() {
    let Some(rt) = stage() else { return };
    // Half a second of silence, then half a second of tone, in mono at 24000 a second.
    let tone = (0..24_000i32).map(|i| {
        let v = (f64::from(i) * 440.0 * std::f64::consts::TAU / 24_000.0).sin() * 16_000.0;
        if i < 12_000 {
            0i16
        } else {
            v as i16
        }
    });
    let mut wav =
        b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\xc0\x5d\0\0\x80\xbb\0\0\x02\0\x10\0data"
            .to_vec();
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend(tone.flat_map(i16::to_le_bytes));
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(dir.join("film_tone.wav"), wav).unwrap();
    std::fs::write(dir.join("film_junk.mp3"), b"nothing to hear").unwrap();
    let heard = |s: Value| {
        let r = film(
            &rt,
            json!({"wav":true,"shots":[{"color":[0,0,0],"seconds":3}],"sound":[s]}),
        );
        assert!(r.ok, "{:?}", r.error);
        let wav = bytes(&rt, &r, "audio/wav");
        (0..12)
            .map(|i| loud(&wav, f64::from(i) * 0.25 + 0.03, f64::from(i) * 0.25 + 0.22).0 > 0.1)
            .collect::<Vec<_>>()
    };
    let on = |s: &str| s.chars().map(|c| c == '#').collect::<Vec<_>>();
    assert_eq!(heard(json!({"file":"film_tone.wav"})), on("--##--------"));
    assert_eq!(
        heard(json!({"file":"film_tone.wav","at":1,"skip":0.5})),
        on("----##------")
    );
    assert_eq!(
        heard(json!({"file":"film_tone.wav","loop":true})),
        on("--##--##--##")
    );
    assert_eq!(
        heard(json!({"file":"film_tone.wav","loop":true,"seconds":1.5})),
        on("--##--------")
    );
    assert_eq!(
        heard(json!({"file":"film_tone.wav","pitch":0.5})),
        on("----####----")
    );
    let r = film(
        &rt,
        json!({"shots":[{"color":[0,0,0]}],"sound":[{"file":"film_junk.mp3"}]}),
    );
    assert_eq!(
        r.error.unwrap().path.as_deref(),
        Some("/outputs/0/sound/0/file")
    );
}

#[test]
fn mistakes_are_named_before_anything_is_rendered() {
    let Some(rt) = stage() else { return };
    let ok = json!([{"camera":"near","to":3}]);
    let shot = |s: Value| json!({ "shots": [s] });
    let sound = |s: Value| json!({"shots":ok,"sound":[s]});
    for (req, path) in [
        (json!({"shots":[]}), "/shots"),
        (json!({"shots":ok,"size":[8,8]}), "/size"),
        (shot(json!({"camera":"nera"})), "/shots/0/camera"),
        (shot(json!({"to":3})), "/shots/0/camera"),
        (
            shot(json!({"camera":"near","from":5,"to":2})),
            "/shots/0/to",
        ),
        (
            shot(json!({"camera":"near","to":1_000_000_000})),
            "/shots/0/seconds",
        ),
        (
            shot(json!({"camera":"near","seconds":-1})),
            "/shots/0/seconds",
        ),
        (
            shot(json!({"camera":"near","dissolve":1})),
            "/shots/0/dissolve",
        ),
        (
            json!({"shots":[ok[0],{"camera":"near","to":9,"dissolve":1}]}),
            "/shots/1/dissolve",
        ),
        (
            shot(json!({"camera":"near","color":[0,0,0]})),
            "/shots/0/color",
        ),
        (
            shot(json!({"camera":"near","look":{"size":[64,64]}})),
            "/shots/0/look/size",
        ),
        (
            shot(json!({"camera":"near","look":{"quality":"best"}})),
            "/shots/0/look/quality",
        ),
        (
            shot(json!({"camera":"near","titles":[{"text":""}]})),
            "/shots/0/titles/0/text",
        ),
        (sound(json!({})), "/sound/0"),
        (sound(json!({"make":"moo"})), "/sound/0/make"),
        (sound(json!({"make":"step","tune":"C4"})), "/sound/0"),
        (sound(json!({"tune":"C4 X9"})), "/sound/0/tune"),
        (
            sound(json!({"tune":"C4","instrument":"tuba"})),
            "/sound/0/instrument",
        ),
        (
            sound(json!({"make":"step","hits":["bax"]})),
            "/sound/0/hits/0",
        ),
        (
            sound(json!({"make":"step","hits":["box"],"at":1})),
            "/sound/0",
        ),
        (
            sound(json!({"make":"wind","hits":["box"]})),
            "/sound/0/seconds",
        ),
        (
            json!({"shots":[{"camera":"near","to":2_000_000_000,"seconds":0.1}],
                "sound":[{"make":"step","hits":["box"]}]}),
            "/sound/0/hits",
        ),
        (sound(json!({"make":"step","node":"bix"})), "/sound/0/node"),
        (sound(json!({"make":"step","frame":70})), "/sound/0/frame"),
        (sound(json!({"make":"step","shot":1})), "/sound/0/shot"),
        (sound(json!({"make":"step","volume":99})), "/sound/0/volume"),
        (sound(json!({"file":"none.wav"})), "/sound/0/file"),
        (sound(json!({"file":"../none.wav"})), "/sound/0/file"),
    ] {
        let r = film(&rt, req.clone());
        let e = r.error.unwrap_or_else(|| panic!("{req} went through"));
        assert_eq!(e.path, Some(format!("/outputs/0{path}")), "{req}: {e:?}");
        assert!(r.render.is_none() && r.artifacts.is_empty());
    }
    // Not mistakes, but worth saying.
    let r = film(
        &rt,
        json!({"shots":ok,"sound":[{"make":"step","hits":["box"]},{"make":"step","at":9}]}),
    );
    assert!(r.ok && r.warnings.len() == 2, "{:?}", r.warnings);
}

#[test]
fn words_are_heard_when_they_are_said() {
    let Some(rt) = stage() else { return };
    let say = |sound: Value| {
        let shots = json!([{"camera":"near","from":40,"to":99}]);
        film(&rt, json!({"wav":true,"shots":shots,"sound":sound}))
    };
    let r = say(json!([{"say":"Good morning!","voice":"child","at":0.5}]));
    assert!(r.ok, "{r:?}");
    let wav = bytes(&rt, &r, "audio/wav");
    assert!(loud(&wav, 0.0, 0.45).0 < 0.01, "before it speaks");
    assert!(loud(&wav, 0.6, 1.2).0 > 0.05, "nothing is said");
    let r = say(json!([{"say":"Hi","voice":"parrot"}]));
    let e = r.error.expect("no such voice");
    assert!(e.path.unwrap().ends_with("/voice"), "{}", e.message);
}

#[test]
fn a_draft_is_small_and_held_but_as_long_as_the_real_one() {
    let Some(rt) = stage() else { return };
    let shots = json!([{"camera":"near","from":0,"to":29},{"color":[0,0,1],"seconds":0.5}]);
    let real = film(&rt, json!({"size":[96,64],"shots":shots}));
    let draft = film(
        &rt,
        json!({"size":[96,64],"shots":shots,"draft":true,"look":{"quality":"high","motion_blur":0.5}}),
    );
    let (a, b) = (real.film.clone().unwrap(), draft.film.clone().unwrap());
    assert_eq!((a.seconds, a.pictures), (b.seconds, b.pictures));
    // A third of the thirty pictures, at half the width.
    assert_eq!(draft.render.as_ref().unwrap().images, 10);
    let sheet = |o: &engine3d_protocol::OutputResult| {
        let a = o.artifacts.iter().find(|a| a.mime == "image/png").unwrap();
        let png = rt.artifact(&a.id).unwrap().bytes.to_vec();
        u32::from_be_bytes(png[16..20].try_into().unwrap())
    };
    assert!(
        sheet(&draft) <= sheet(&real),
        "{} {}",
        sheet(&draft),
        sheet(&real)
    );
}

#[test]
fn titles_stand_where_they_are_told() {
    let Some(rt) = stage() else { return };
    // Where the words are on a black picture: left, right, top, bottom as shares of it.
    let seen = |title: Value| {
        let r = film(
            &rt,
            json!({"size":[320,180],"shots":[{"color":[0,0,0],"seconds":0.2,"titles":[title]}]}),
        );
        assert!(r.error.is_none(), "{:?}", r.error);
        let a = r.artifacts.iter().find(|a| a.mime == "image/png").unwrap();
        let png = rt.artifact(&a.id).unwrap().bytes.to_vec();
        let mut d = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut px = vec![0; d.output_buffer_size().unwrap()];
        let i = d.next_frame(&mut px).unwrap();
        let n = i.color_type.samples();
        let mut b = [1.0f64, 0.0, 1.0, 0.0];
        for (k, c) in px[..i.buffer_size()].chunks_exact(n).enumerate() {
            // The sheet shows a lone shot three times, side by side.
            let wide = i.width as usize / 3;
            if c[0] > 100 && k % (i.width as usize) < wide {
                let x = (k % i.width as usize) as f64 / wide as f64;
                let y = (k / i.width as usize) as f64 / f64::from(i.height);
                b = [b[0].min(x), b[1].max(x), b[2].min(y), b[3].max(y)];
            }
        }
        b
    };
    let t = |more: Value| {
        let mut t = json!({"text":"Hello","fade":0,"size":0.12});
        t.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        t
    };
    let b = seen(t(json!({"at":[0.1,0.8],"align":"left"})));
    assert!(
        (b[0] - 0.1).abs() < 0.03 && (0.7..0.9).contains(&b[2]) && b[3] < 0.95,
        "{b:?}"
    );
    let b = seen(t(json!({"at":[0.9,0.2],"align":"right"})));
    assert!((b[1] - 0.9).abs() < 0.03 && b[3] < 0.35, "{b:?}");
    let b = seen(t(json!({"at":[0.3,0.5]})));
    assert!(((b[0] + b[1]) / 2.0 - 0.3).abs() < 0.03, "{b:?}");
    let b = seen(t(json!({"place":"bottom","align":"left"})));
    assert!((b[0] - 0.06).abs() < 0.03 && b[2] > 0.7, "{b:?}");
    for (title, path) in [
        (json!({"at":[1.2,0.5]}), "/at"),
        (json!({"at":[0.99,0.5],"align":"left"}), "/at"),
        (json!({"at":[0.5,0.5],"place":"top"}), "/at"),
        (json!({"align":"up"}), "/align"),
    ] {
        let r = film(
            &rt,
            json!({"shots":[{"color":[0,0,0],"titles":[t(title)]}]}),
        );
        let e = r.error.unwrap();
        assert!(e.path.as_ref().unwrap().ends_with(path), "{e:?}");
    }
}

#[test]
fn a_quiet_film_is_told() {
    let Some(rt) = stage() else { return };
    for (volume, quiet) in [(0.02, true), (1.0, false)] {
        let r = film(
            &rt,
            json!({"shots":[{"color":[0,0,1],"seconds":0.6}],
                "sound":[{"make":"beep","volume":volume},{"make":"thud","at":0.2,"volume":volume}]}),
        );
        assert!(r.ok, "{:?}", r.error);
        let told = r.warnings.iter().any(|w| w.contains("is quiet"));
        assert_eq!(told, quiet, "{:?} {:?}", r.warnings, r.film);
    }
}
