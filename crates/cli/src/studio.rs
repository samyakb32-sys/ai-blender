//! `engine3d studio`: a window onto a runtime, as a page in the browser. What an agent does shows
//! there as it happens, and what a person changes there are the same operations.
//!
//! It listens on this computer only. A page of another site can neither read from it (no CORS) nor
//! change anything (changes need a content type such a page may not send, and the right `Host`).

use base64::Engine as _;
use engine3d_runtime::Runtime;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, TryLockError};
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("studio/index.html");
const STYLE: &str = include_str!("studio/studio.css");
const SCRIPT: &str = include_str!("studio/studio.js");
/// Goes into the viewer of an exported page: picking, outlines, moving things.
const IN_VIEW: &str = include_str!("studio/view.js");

/// The most that a request to change something may have.
const MOST: usize = 256 << 20;
/// How long a page waits for news before it asks again.
const WAIT: Duration = Duration::from_secs(20);
/// Of a request, this many bytes are shown in the list of what was done.
const SHOWN: usize = 4000;

/// An answer: its status, kind and bytes.
type Answer = (u16, String, Vec<u8>);

fn text(status: u16, kind: &str, body: impl Into<Vec<u8>>) -> Answer {
    (status, kind.to_owned(), body.into())
}

fn data(v: &Value) -> Answer {
    text(200, "application/json", v.to_string())
}

fn wrong(status: u16, message: &str) -> Answer {
    let v = json!({"ok": false, "error": {"message": message}});
    text(status, "application/json", v.to_string())
}

/// Starts to listen and answers in threads of its own. Returns the address of the page. With port
/// 0 the system picks one.
pub fn start(rt: Arc<Runtime>, port: u16) -> Result<String, String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("the studio cannot use port {port}: {e}; give another with --port"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let rt = Arc::clone(&rt);
            std::thread::spawn(move || {
                let _ = talk(&rt, stream, port);
            });
        }
    });
    Ok(format!("http://127.0.0.1:{port}/"))
}

/// One request and its answer.
struct Asked {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    head: BTreeMap<String, String>,
    body: Vec<u8>,
}

fn talk(rt: &Runtime, stream: TcpStream, port: u16) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_nodelay(true)?;
    let mut input = BufReader::new(stream.try_clone()?);
    let (status, kind, body) = match read(&mut input)? {
        Ok(asked) => answer(rt, &asked, port),
        Err(answer) => answer,
    };
    let word = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Content Too Large",
        _ => "Error",
    };
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 {status} {word}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: SAMEORIGIN\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    out.write_all(&body)?;
    out.flush()
}

fn read(input: &mut impl BufRead) -> std::io::Result<Result<Asked, Answer>> {
    let mut lines = Vec::new();
    let mut left = 64 << 10;
    loop {
        let mut line = Vec::new();
        let n = input.by_ref().take(left).read_until(b'\n', &mut line)?;
        left -= n as u64;
        if left == 0 {
            return Ok(Err(wrong(400, "the head of the request is too long")));
        }
        let line = String::from_utf8_lossy(&line).trim_end().to_owned();
        if n == 0 || line.is_empty() {
            break;
        }
        lines.push(line);
    }
    let mut first = lines.first().map_or("", |l| l).split(' ');
    let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let head: BTreeMap<String, String> = (lines.iter().skip(1))
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let long = head.get("content-length").map_or(Ok(0), |l| l.parse());
    let Ok(long) = long else {
        return Ok(Err(wrong(400, "the length of the request is no number")));
    };
    if long > MOST {
        return Ok(Err(wrong(413, "the request is too large")));
    }
    let mut body = Vec::new();
    input.take(long as u64).read_to_end(&mut body)?;
    Ok(Ok(Asked {
        method: method.to_owned(),
        path: plain(path),
        query: (query.split('&'))
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (plain(k), plain(v)))
            .collect(),
        head,
        body,
    }))
}

/// Text of an address without its `%20`s.
fn plain(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b.get(i + 1..i + 3))
            .filter(|_| b[i] == b'%')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(if b[i] == b'+' { b' ' } else { b[i] }));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn answer(rt: &Runtime, q: &Asked, port: u16) -> Answer {
    // Another site that gives its name this address must not get in.
    let own = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !q.head.get("host").is_some_and(|h| own.contains(h)) {
        return wrong(403, "open the studio by the address it printed");
    }
    let scene = q.query.get("scene").map_or("default", |s| s);
    let html = "text/html; charset=utf-8";
    match (&*q.method, &*q.path) {
        ("GET", "/") => text(200, html, PAGE),
        ("GET", "/studio.css") => text(200, "text/css; charset=utf-8", STYLE),
        ("GET", "/studio.js") => text(200, "text/javascript; charset=utf-8", SCRIPT),
        ("GET", "/news") => {
            let since = q.query.get("since").map_or("", |s| s);
            let from = q.query.get("log").and_then(|s| s.parse().ok());
            data(&news(rt, scene, since, from.unwrap_or(0)))
        }
        ("GET", "/scene") => data(&contents(rt, scene)),
        ("GET", "/recipe") => {
            let session = rt.session(scene);
            let s = session.lock().unwrap_or_else(|e| e.into_inner());
            text(200, "application/x-ndjson", s.log_jsonl())
        }
        ("GET", "/kinds") => data(&kinds()),
        ("GET", "/view") => view(rt, scene, q.query.get("preset").map(String::as_str)),
        ("GET", path) if path.starts_with("/artifact/") => {
            let id = path.rsplit('/').next().unwrap_or_default();
            match rt.artifact(id) {
                // A page made from a scene is for saving, not to run here.
                Some(a) if a.mime.contains("html") || a.mime.contains("svg") => {
                    text(200, "application/octet-stream", a.bytes.as_slice())
                }
                Some(a) => text(200, &a.mime, a.bytes.as_slice()),
                None => wrong(404, "this is no longer kept; make it again"),
            }
        }
        ("POST", "/apply") => {
            let json =
                (q.head.get("content-type")).is_some_and(|t| t.starts_with("application/json"));
            let from = q
                .head
                .get("origin")
                .map(|o| o.trim_start_matches("http://"));
            if !json || from.is_some_and(|o| !own.iter().any(|h| h == o)) {
                return wrong(403, "send application/json, from the studio's own page");
            }
            match std::str::from_utf8(&q.body) {
                Ok(t) => data(&serde_json::to_value(rt.apply_json(t)).unwrap_or_default()),
                Err(_) => wrong(400, "the request is no UTF-8"),
            }
        }
        _ => wrong(404, "there is nothing here"),
    }
}

/// Which scenes there are and what was done in one, as soon as it is other than `since`.
fn news(rt: &Runtime, scene: &str, since: &str, from: usize) -> Value {
    let start = Instant::now();
    loop {
        let mut names = rt.session_names();
        names.truncate(200);
        let mut all = Map::new();
        for name in names {
            let session = rt.session(&name);
            // One who works on it holds it.
            let revision = match session.try_lock() {
                Ok(s) => json!(s.revision()),
                Err(TryLockError::Poisoned(s)) => json!(s.into_inner().revision()),
                Err(TryLockError::WouldBlock) => json!("busy"),
            };
            all.insert(name, revision);
        }
        let all = Value::Object(all);
        let now = all.to_string();
        if now != since || start.elapsed() > WAIT {
            let mut done = Vec::new();
            let mut count = from;
            if all[scene].is_u64() {
                let session = rt.session(scene);
                let s = session.lock().unwrap_or_else(|e| e.into_inner());
                count = s.log().len();
                // After a scene was closed and begun again there is less than before.
                let from = if from > count { 0 } else { from };
                for (i, line) in s
                    .log()
                    .iter()
                    .enumerate()
                    .skip(from.max(count.saturating_sub(200)))
                {
                    done.push(summary(i, line));
                }
            }
            return json!({"state": now, "scenes": all, "log": done, "count": count});
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// A request in short.
fn summary(i: usize, line: &str) -> Value {
    let v: Value = serde_json::from_str(line).unwrap_or_default();
    let ops: Vec<Value> = (v["ops"].as_array().into_iter().flatten())
        .map(|o| {
            let whole = o.to_string();
            let mut end = whole.len().min(SHOWN);
            while !whole.is_char_boundary(end) {
                end -= 1;
            }
            let what = ["id", "node", "character", "target"];
            let id = what.iter().find_map(|k| o[*k].as_str());
            json!({"op": o["op"], "id": id, "text": &whole[..end], "cut": end < whole.len()})
        })
        .collect();
    json!({"n": i + 1, "ops": ops})
}

/// What the lists and fields beside the picture show.
fn contents(rt: &Runtime, name: &str) -> Value {
    if !rt.session_names().iter().any(|n| n == name) {
        return json!({"scene": name, "revision": 0, "nodes": {}, "roots": [], "materials": {},
            "lights": {}, "cameras": {}, "fps": 30.0, "end": 0});
    }
    let session = rt.session(name);
    let (scene, revision) = {
        let s = session.lock().unwrap_or_else(|e| e.into_inner());
        (s.snapshot(), s.revision())
    };
    let fps = f64::from(scene.fps.0) / f64::from(scene.fps.1.max(1));
    let frame = |tick: i64| tick as f64 / engine3d_runtime::TICKS_PER_FRAME as f64;
    let mut keys: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    let mut end = 0;
    let tracks = (scene.tracks.iter().map(|((n, _), t)| (n, t)))
        .chain(scene.shape_tracks.iter().map(|((n, _), t)| (n, t)))
        .chain(scene.fades.iter());
    for (node, track) in tracks {
        let all = keys.entry(node).or_default();
        for (tick, _) in &track.keys {
            end = end.max(*tick);
            all.insert(*tick);
        }
    }
    for c in scene.cameras.values() {
        end = end.max(c.moves.last().map_or(0, |m| m.ticks));
    }
    let joints: BTreeSet<&str> = (scene.skins.values())
        .flat_map(|s| s.joints.iter().map(String::as_str))
        .collect();
    let mut nodes = Map::new();
    for (id, n) in &scene.nodes {
        let t = &n.local;
        let all = keys.get(id.as_str());
        // So many that they touch say no more than that it moves.
        let step = all.map_or(1, |k| k.len() / 200 + 1);
        let keys: Vec<f64> = (all.into_iter().flatten().step_by(step))
            .map(|k| frame(*k))
            .collect();
        nodes.insert(
            id.clone(),
            json!({"parent": n.parent, "children": n.children, "mesh": n.mesh,
                "material": n.material, "materials": n.materials, "visible": n.visible,
                "one": n.one, "joint": joints.contains(id.as_str()), "keys": keys,
                "translation": t.translation, "rotation": t.rotation, "scale": t.scale}),
        );
    }
    // Lamps that are more than what `lights` says of them.
    let tied: BTreeSet<&String> = (scene.links.keys()).chain(scene.carried.keys()).collect();
    json!({"scene": name, "revision": revision, "tied": tied,
        // Where things are is worked out from where others are: then no change stands alone.
        "solved": !(scene.constraints.is_empty() && scene.carried.is_empty()),
        "fps": fps, "end": frame(end),
        "roots": scene.roots, "nodes": nodes, "materials": scene.materials,
        "lights": scene.lights, "cameras": scene.cameras, "meshes": scene.meshes.len(),
        "textures": scene.textures.len()})
}

/// What can be put into a scene by name, from the schema.
fn kinds() -> Value {
    let all = serde_json::to_value(engine3d_protocol::request_schema()).unwrap_or_default();
    let of = |name: &str| -> Vec<String> {
        let d = &all["$defs"][name];
        let plain = d["enum"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let told = (d["oneOf"].as_array().into_iter().flatten()).flat_map(|o| {
            let many = o["enum"].as_array().into_iter().flatten();
            many.chain(o.get("const")).filter_map(Value::as_str)
        });
        plain.chain(told).map(str::to_owned).collect()
    };
    json!({"model": of("ModelKind"), "animal": of("AnimalKind"), "tree": of("TreeKind"),
        "version": engine3d_runtime::ENGINE_VERSION})
}

/// The scene as a page with what the studio needs to reach into it.
fn view(rt: &Runtime, scene: &str, preset: Option<&str>) -> Answer {
    if !rt.session_names().iter().any(|n| n == scene) {
        return wrong(404, "the scene is empty");
    }
    let preset = if preset == Some("studio") {
        "studio"
    } else {
        "sky"
    };
    let ask = json!({"version": 1, "scene": scene, "ops": [], "outputs": [{"kind": "export",
        "format": "html", "inline": true, "page": {"preset": preset}}]});
    let made = serde_json::to_value(rt.apply_value(ask)).unwrap_or_default();
    let out = &made["outputs"][0];
    let page = (out["artifacts"][0]["data_base64"].as_str())
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
        .and_then(|b| String::from_utf8(b).ok());
    match page {
        Some(p) => text(
            200,
            "text/html; charset=utf-8",
            p.replacen("/*more*/", IN_VIEW, 1),
        ),
        None => {
            let why = (out["error"]["message"].as_str()).or(made["error"]["message"].as_str());
            wrong(404, why.unwrap_or("the scene cannot be shown"))
        }
    }
}
