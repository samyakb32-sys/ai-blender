//! `engine3d` command-line front end.
//!
//! ```text
//! engine3d apply [FILE|-] [--out DIR] [--assets DIR] [--log FILE] [--brief]   apply request(s)
//! engine3d serve [--out DIR] [--assets DIR]           persistent JSON-lines process on stdin/stdout
//! engine3d mcp [--out DIR] [--assets DIR]             MCP server (JSON-RPC over stdio)
//! engine3d studio [FILE ..] [--port N] [--out DIR] [--assets DIR]   the scene in a window (the browser)
//! engine3d schema [OP [--text] | --write DIR]         print or write the JSON Schemas, or one op's
//! engine3d replay LOG                                 replay a session log and check its hash
//! engine3d gpu                                        create the GPU device and print the adapter
//! engine3d kernels                                    list the boolean kernels in this build
//! ```
//!
//! `--out` is where output `path`s are written and `--assets` where `texture.create`
//! `path`s are read; `apply` and `replay` default both to the working directory, `serve`
//! disables each unless given.
//!
//! `--brief` answers as the MCP server does: without timings, defaults and the copies one by one.
//!
//! `apply` and `serve` render on the GPU unless `--no-gpu` is given. The device is created
//! on the first render, so runs without render outputs never touch the GPU.
//!
//! `studio` shows a scene while it is worked on and lets a person change it. `serve --studio` and
//! `mcp --studio` open the same window onto what an agent does there.
//!
//! Input may be one JSON object or JSON lines (one request per line).
//! In `serve` mode a line may also be a control message:
//! `{"control":"ping"}`, `{"control":"close","scene":"s"}`, `{"control":"log","scene":"s"}`,
//! `{"control":"artifact","id":"art_..","path":"rel/file"}` (write under --out) or without
//! `path` to get the bytes as base64.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

mod studio;

const USAGE: &str = "usage:
  engine3d apply [FILE|-] [--out DIR] [--assets DIR] [--log FILE] [--no-gpu] [--brief]
  engine3d serve [--out DIR] [--assets DIR] [--no-gpu] [--studio] [--port N]
  engine3d mcp [--out DIR] [--assets DIR] [--no-gpu] [--studio] [--port N]
  engine3d studio [FILE ..] [--out DIR] [--assets DIR] [--no-gpu] [--port N] [--no-open]    see the scene and change it, in the browser
  engine3d schema [OP [--text] | --write DIR]  all of it, or one operation or output with its fields: schema mesh.box --text (to read), schema render
  engine3d replay LOG
  engine3d gpu
  engine3d kernels
  engine3d version";

struct Args {
    positional: Vec<String>,
    out: Option<PathBuf>,
    log: Option<PathBuf>,
    write: Option<PathBuf>,
    assets: Option<PathBuf>,
    gpu: bool,
    brief: bool,
    studio: bool,
    port: Option<u16>,
    open: bool,
    text: bool,
}

/// Where the studio is found unless told otherwise.
const PORT: u16 = 7333;

fn parse_args(raw: &[String]) -> Result<Args, String> {
    let mut a = Args {
        positional: vec![],
        out: None,
        log: None,
        write: None,
        assets: None,
        gpu: true,
        brief: false,
        studio: false,
        port: None,
        open: true,
        text: false,
    };
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .map(PathBuf::from)
                .ok_or(format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--out" => a.out = Some(value("--out")?),
            "--log" => a.log = Some(value("--log")?),
            "--text" => a.text = true,
            "--write" => a.write = Some(value("--write")?),
            "--assets" => a.assets = Some(value("--assets")?),
            "--no-gpu" => a.gpu = false,
            "--brief" => a.brief = true,
            "--studio" => a.studio = true,
            "--no-open" => a.open = false,
            "--port" => {
                let n = value("--port")?;
                let n = n.to_str().and_then(|n| n.parse().ok());
                a.port = Some(n.ok_or("--port needs a number from 0 to 65535")?);
            }
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            _ => a.positional.push(arg.clone()),
        }
    }
    Ok(a)
}

/// The runtime, with a window onto it if asked for. Standard output belongs to the answers.
fn shared(args: Args) -> Result<Arc<Runtime>, String> {
    shared_at(args).map(|(rt, _)| rt)
}

/// The same with the address of the window.
fn shared_at(args: Args) -> Result<(Arc<Runtime>, Option<String>), String> {
    let rt = Arc::new(runtime(args.out, args.assets, args.gpu));
    if !args.studio {
        return Ok((rt, None));
    }
    let at = match args.port {
        Some(port) => studio::start(Arc::clone(&rt), port),
        // Where nobody asked for a port, a second agent at work is no reason to fail.
        None => studio::start(Arc::clone(&rt), PORT).or_else(|_| studio::start(Arc::clone(&rt), 0)),
    }?;
    eprintln!("studio: {at}");
    Ok((rt, Some(at)))
}

/// Opens a page in the browser of this computer, if it has one.
fn browse(at: &str) {
    let (program, before): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("cmd", &["/C", "start", ""])
    } else {
        ("xdg-open", &[])
    };
    let quiet = std::process::Stdio::null;
    let _ = std::process::Command::new(program)
        .args(before)
        .arg(at)
        .stdin(quiet())
        .stdout(quiet())
        .stderr(quiet())
        .spawn();
}

fn cmd_studio(args: Args) -> Result<bool, String> {
    let here = std::env::current_dir().ok();
    let files: Result<Vec<String>, String> = (args.positional.iter())
        .map(|f| std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}")))
        .collect();
    let files = files?;
    let open = args.open && std::io::stderr().is_terminal();
    let (rt, at) = shared_at(Args {
        out: args.out.or_else(|| here.clone()),
        assets: args.assets.or(here),
        studio: true,
        ..args
    })?;
    eprintln!("Open it in a browser. Ctrl+C ends it; save the scene there first.");
    if let (true, Some(at)) = (open, at) {
        browse(&at);
    }
    for req in files.iter().flat_map(|t| requests(t)) {
        // The first line of a log or of a saved recipe only tells what it is.
        if req.starts_with("{\"engine3d_log\"") {
            continue;
        }
        // What it builds is wanted here, not its pictures and files.
        let resp = match serde_json::from_str::<serde_json::Value>(&req) {
            Ok(mut v) if v.is_object() => {
                v["outputs"] = serde_json::json!([]);
                rt.apply_value(v)
            }
            _ => rt.apply_json(&req),
        };
        let failed = resp.outputs.iter().filter_map(|o| o.error.as_ref());
        for e in resp.error.iter().chain(failed) {
            eprintln!("{}: {}", resp.scene, e.message);
        }
    }
    loop {
        std::thread::park();
    }
}

fn runtime(out: Option<PathBuf>, assets: Option<PathBuf>, gpu: bool) -> Runtime {
    let rt = Runtime::new(Config {
        output_root: out,
        asset_root: assets,
        progress: Some(|m| eprintln!("{m}")),
        ..Config::default()
    });
    if gpu {
        rt.with_renderer(Arc::new(GpuRenderer::new()))
    } else {
        rt
    }
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = raw.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if raw.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) || cmd == "help" {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let args = match parse_args(rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match cmd.as_str() {
        "apply" => cmd_apply(args),
        "serve" => cmd_serve(args),
        "mcp" => shared_at(args).and_then(|(rt, at)| {
            engine3d_mcp::McpServer::new(rt)
                .with_studio(at)
                .serve(std::io::stdin().lock(), std::io::stdout().lock())
                .map(|_| true)
                .map_err(|e| e.to_string())
        }),
        "studio" => cmd_studio(args),
        "schema" => cmd_schema(args),
        "replay" => cmd_replay(args),
        "gpu" => cmd_gpu(),
        "kernels" => {
            use engine3d_geometry::csg;
            let all: Vec<Value> = csg::kernels()
                .iter()
                .map(|k| json!({"name": k.name(), "version": k.version()}))
                .collect();
            let default = csg::default_kernel().map(|k| k.name());
            println!("{}", json!({"kernels": all, "default": default}));
            Ok(true)
        }
        "version" | "--version" => {
            println!(
                "engine3d {} (protocol {})",
                engine3d_runtime::ENGINE_VERSION,
                engine3d_protocol::PROTOCOL_VERSION
            );
            Ok(true)
        }
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

/// Split input into requests: a single JSON document, or one per non-empty line.
fn requests(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if serde_json::from_str::<Value>(trimmed).is_ok() {
        return vec![trimmed.to_owned()];
    }
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

/// The files that an answer says it wrote.
fn files(resp: &engine3d_protocol::Response) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if let (Some(p), true) = (v["path"].as_str(), m.contains_key("mime")) {
                    out.push(p.to_owned());
                }
                m.values().for_each(|v| walk(v, out));
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    let outputs = resp
        .outputs
        .iter()
        .filter_map(|o| serde_json::to_value(o).ok());
    outputs.for_each(|o| walk(&o, &mut out));
    out
}

/// The request with a file name, after its scene, for every picture and file that has none.
fn with_paths(req: &str, used: &mut std::collections::HashMap<String, u32>) -> Option<String> {
    let mut v: Value = serde_json::from_str(req).ok()?;
    let scene = v["scene"].as_str().unwrap_or("default").to_owned();
    let mut changed = false;
    for o in v.get_mut("outputs")?.as_array_mut()? {
        let kind = o["kind"].as_str().unwrap_or_default().to_owned();
        let made = matches!(kind.as_str(), "render" | "export" | "film" | "compose");
        if !made || !o.is_object() || !o["path"].is_null() || o["inline"] == true {
            continue;
        }
        let end = match kind.as_str() {
            "export" => format!(".{}", o["format"].as_str()?),
            "film" => ".mp4".into(),
            _ => String::new(),
        };
        let name = format!("{scene}{end}");
        let n = used.entry(name.clone()).or_insert(0);
        *n += 1;
        o["path"] = json!(match *n {
            1 => name,
            n => format!("{scene}_{n}{end}"),
        });
        changed = true;
    }
    changed.then(|| v.to_string())
}

fn cmd_apply(args: Args) -> Result<bool, String> {
    let src = args.positional.first().map(String::as_str).unwrap_or("-");
    let text = if src == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| e.to_string())?;
        s
    } else {
        std::fs::read_to_string(src).map_err(|e| format!("{src}: {e}"))?
    };
    let named = args.out.is_some();
    let rt = runtime(
        args.out.or_else(|| std::env::current_dir().ok()),
        args.assets.or_else(|| std::env::current_dir().ok()),
        args.gpu,
    );
    let mut all_ok = true;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut last_scene = None;
    let mut names = std::collections::HashMap::new();
    let mut written = std::collections::HashSet::new();
    for req in requests(&text) {
        // Nothing is left of a picture without a path once this program ends.
        let req = match named {
            true => with_paths(&req, &mut names).unwrap_or(req),
            false => req,
        };
        let mut resp = rt.apply_json(&req);
        for file in files(&resp) {
            if !written.insert(file.clone()) {
                resp.warnings.push(format!(
                    "{file} was written over: an earlier output of this run had the same name; give each its own path"
                ));
            }
        }
        all_ok &= resp.ok && resp.outputs.iter().all(|o| o.ok);
        last_scene = Some(resp.scene.clone());
        let line = if args.brief {
            let full = serde_json::to_value(&resp).unwrap_or_default();
            engine3d_mcp::brief(&full).to_string()
        } else {
            serde_json::to_string(&resp).unwrap_or_default()
        };
        writeln!(out, "{line}").map_err(|e| e.to_string())?;
    }
    if let (Some(path), Some(scene)) = (args.log, last_scene) {
        let log = rt
            .session(&scene)
            .lock()
            .map_err(|e| e.to_string())?
            .log_jsonl();
        std::fs::write(&path, log).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(all_ok)
}

fn cmd_serve(args: Args) -> Result<bool, String> {
    let rt = shared(args)?;
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut stdin = stdin.lock();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if stdin
            .read_until(b'\n', &mut bytes)
            .map_err(|e| e.to_string())?
            == 0
        {
            return Ok(true);
        }
        // Bad UTF-8 is an error in that line, not the end of the server.
        let line = String::from_utf8_lossy(&bytes);
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(v) if v.get("control").is_some() => control(&rt, &v),
            Ok(v) => serde_json::to_value(rt.apply_value(v)).unwrap_or_default(),
            Err(_) => serde_json::to_value(rt.apply_json(&line)).unwrap_or_default(),
        };
        writeln!(out, "{reply}").map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
    }
}

fn control(rt: &Runtime, v: &Value) -> Value {
    use base64::Engine as _;
    let err =
        |code: &str, msg: String| json!({"ok": false, "error": {"code": code, "message": msg}});
    match v["control"].as_str().unwrap_or_default() {
        "ping" => {
            json!({"ok": true, "engine": engine3d_runtime::ENGINE_VERSION, "scenes": rt.session_names()})
        }
        "close" => {
            let scene = v["scene"].as_str().unwrap_or("default");
            json!({"ok": rt.close_session(scene), "scene": scene})
        }
        "log" => {
            let scene = v["scene"].as_str().unwrap_or("default");
            let log = rt
                .session(scene)
                .lock()
                .map(|s| s.log_jsonl())
                .unwrap_or_default();
            json!({"ok": true, "scene": scene, "log": log})
        }
        "artifact" => {
            let id = v["id"].as_str().unwrap_or_default();
            let Some(a) = rt.artifact(id) else {
                return err(
                    "UNKNOWN_ID",
                    format!("no artifact '{id}' (it may have been evicted)"),
                );
            };
            match v["path"].as_str() {
                Some(rel) => match rt.resolve_output(rel) {
                    Ok(full) => match std::fs::write(&full, a.bytes.as_slice()) {
                        Ok(()) => {
                            json!({"ok": true, "id": id, "path": full.display().to_string(), "bytes": a.bytes.len()})
                        }
                        Err(e) => err("IO", e.to_string()),
                    },
                    Err(e) => err("PATH_NOT_ALLOWED", e.message),
                },
                None => json!({"ok": true, "id": id, "mime": a.mime, "bytes": a.bytes.len(),
                    "data_base64": base64::engine::general_purpose::STANDARD.encode(a.bytes.as_slice())}),
            }
        }
        other => err(
            "INVALID_REQUEST",
            format!("unknown control '{other}' (ping, close, log, artifact)"),
        ),
    }
}

/// The schema of one operation with all it refers to.
fn op_schema(all: &Value, op: &str) -> Result<Value, String> {
    let ops = all["$defs"]["Op"]["oneOf"].as_array();
    let named = |o: &&Value| o["properties"]["op"]["const"] == op;
    let ops = ops.ok_or("the schema has no operations")?;
    let outputs = all["$defs"]["OutputRequest"]["oneOf"].as_array();
    let kind = |o: &&Value| o["properties"]["kind"]["const"] == op;
    let output = outputs.and_then(|o| o.iter().find(kind));
    let Some(own) = ops.iter().find(named).or(output) else {
        // Names other programs have for it.
        let meant = engine3d_protocol::op_parse_hint(&serde_json::json!({ "op": op }));
        let other = meant.strip_prefix(&format!("There is no {op}: use "));
        if let Some((name, example)) = other.and_then(|o| o.split_once(". ")) {
            return Err(format!(
                "no operation '{op}'. Did you mean {name}? {example}"
            ));
        }
        let names: Vec<&str> = (ops.iter())
            .filter_map(|o| o["properties"]["op"]["const"].as_str())
            .collect();
        let verb = op.rsplit('.').next().unwrap_or(op);
        let what = op.split('.').next().unwrap_or(op);
        let same = match what {
            "person" | "human" | "people" | "man" | "woman" | "child" => "character",
            "car" | "chair" | "furniture" | "building" | "asset" | "prefab" => "model",
            "object" | "group" | "empty" => "node",
            "modifier" => "mesh",
            "sun" | "lamp" => "light",
            "video" | "picture" | "image" => "texture",
            _ => what,
        };
        let near = engine3d_runtime::suggest(op, names.iter().copied());
        let own = names.iter().filter(|n| n.split('.').next() == Some(same));
        let mut best: Vec<&str> = own.copied().collect();
        // The same thing done to it first.
        best.sort_by_key(|n| !n.ends_with(verb));
        best.extend(
            near.iter()
                .map(String::as_str)
                .filter(|n| !n.starts_with(same)),
        );
        best.truncate(8);
        let best = match best.is_empty() {
            true => String::new(),
            false => format!(" Did you mean {}?", best.join(", ")),
        };
        return Err(format!(
            "no operation '{op}'.{best} There are: {}; and the outputs inspect, render, export, check, film, compose",
            names.join(", ")
        ));
    };
    let mut out = own.clone();
    let mut defs = serde_json::Map::new();
    let mut open = vec![own.clone()];
    while let Some(v) = open.pop() {
        match v {
            Value::Object(m) => {
                if let Some(name) = m.get("$ref").and_then(|r| r.as_str()?.rsplit('/').next()) {
                    if !defs.contains_key(name) {
                        let d = all["$defs"][name].clone();
                        defs.insert(name.to_owned(), d.clone());
                        open.push(d);
                    }
                }
                open.extend(m.into_iter().map(|(_, v)| v));
            }
            Value::Array(a) => open.extend(a),
            _ => {}
        }
    }
    if !defs.is_empty() {
        out["$defs"] = Value::Object(defs);
    }
    Ok(out)
}

/// What a value may be, in a word or two. Names of other kinds are added to `seen`.
fn kind_of(v: &Value, seen: &mut Vec<String>) -> String {
    if let Some(r) = v["$ref"].as_str() {
        let name = r.rsplit('/').next().unwrap_or(r).to_owned();
        if !seen.contains(&name) {
            seen.push(name.clone());
        }
        return name;
    }
    if let Some(c) = v.get("const") {
        return c.to_string();
    }
    if let Some(all) = v["enum"].as_array() {
        let all: Vec<String> = all.iter().map(Value::to_string).collect();
        return all.join("|");
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(all) = v[key].as_array() {
            let all: Vec<String> = (all.iter().filter(|a| a["type"] != "null"))
                .map(|a| kind_of(a, seen))
                .collect();
            return all.join(" or ");
        }
    }
    let words = match &v["type"] {
        Value::Array(all) => all.iter().filter_map(Value::as_str).collect(),
        one => vec![one.as_str().unwrap_or("anything")],
    };
    let words = words.into_iter().filter(|w| *w != "null");
    let words: Vec<String> = words
        .map(|w| match w {
            "array" => {
                let of = match v.get("items").or(v["prefixItems"].get(0)) {
                    Some(of) => kind_of(of, seen),
                    None => "anything".to_owned(),
                };
                match v["maxItems"].as_u64().filter(|n| *n <= 4) {
                    Some(n) => format!("[{n} x {of}]"),
                    None => format!("[{of}, ..]"),
                }
            }
            "object" if v.get("additionalProperties").is_some_and(Value::is_object) => {
                format!("{{name: {}}}", kind_of(&v["additionalProperties"], seen))
            }
            "object" => {
                let fields = v["properties"].as_object();
                let fields =
                    fields.map(|f| f.iter().map(|(k, v)| format!("{k}: {}", kind_of(v, seen))));
                let fields: Vec<String> = fields.map(Iterator::collect).unwrap_or_default();
                format!("{{{}}}", fields.join(", "))
            }
            w => w.to_owned(),
        })
        .collect();
    words.join(" or ")
}

/// One operation as lines to read: each field, what it may be, what it does.
fn readable(one: &Value, name: &str) -> String {
    let flat = |v: &Value| {
        let text = v["description"].as_str().unwrap_or("");
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let mut seen: Vec<String> = Vec::new();
    let mut out = format!("{name}: {}\n", flat(one));
    fn fields(
        v: &Value,
        out: &mut String,
        seen: &mut Vec<String>,
        flat: &dyn Fn(&Value) -> String,
    ) {
        let needed = v["required"].as_array();
        for (k, f) in v["properties"].as_object().into_iter().flatten() {
            let must = needed.is_some_and(|n| n.iter().any(|n| n == k));
            let must = if must { ", needed" } else { "" };
            let (kind, what) = (kind_of(f, seen), flat(f));
            let gap = if what.is_empty() { "" } else { ": " };
            *out += &format!("  {k} ({kind}{must}){gap}{what}\n");
        }
    }
    fields(one, &mut out, &mut seen, &flat);
    let mut i = 0;
    while i < seen.len() {
        let d = one["$defs"][&seen[i]].clone();
        let about = flat(&d);
        out += &format!("\n{}: {about}\n", seen[i]);
        let choices = d["oneOf"].as_array().or(d["anyOf"].as_array());
        if let Some(all) = choices {
            for c in all {
                let (kind, what) = (kind_of(c, &mut seen), flat(c));
                let gap = if what.is_empty() { "" } else { ": " };
                out += &format!("  - {kind}{gap}{what}\n");
            }
        } else if d.get("properties").is_some() {
            fields(&d, &mut out, &mut seen, &flat);
        } else {
            out += &format!("  {}\n", kind_of(&d, &mut seen));
        }
        i += 1;
    }
    out.trim_end().to_owned()
}

/// Long answers are often cut by `head`, which is no failure.
fn print_json(v: &Value) {
    let text = serde_json::to_string_pretty(v).unwrap_or_default();
    let _ = writeln!(std::io::stdout(), "{text}");
}

fn cmd_schema(args: Args) -> Result<bool, String> {
    let req = engine3d_protocol::request_schema();
    let resp = engine3d_protocol::response_schema();
    if let Some(op) = args.positional.first() {
        let one = op_schema(&serde_json::to_value(&req).map_err(|e| e.to_string())?, op)?;
        if args.text {
            let _ = writeln!(std::io::stdout(), "{}", readable(&one, op));
        } else {
            print_json(&one);
        }
        return Ok(true);
    }
    match args.write {
        Some(dir) => {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            for (name, s) in [("request.v1.json", req), ("response.v1.json", resp)] {
                let text = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())? + "\n";
                std::fs::write(dir.join(name), text).map_err(|e| e.to_string())?;
            }
        }
        None => print_json(&json!({"request": req, "response": resp})),
    }
    Ok(true)
}

fn cmd_replay(args: Args) -> Result<bool, String> {
    let path = args.positional.first().ok_or("replay needs a log file")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let rt = runtime(
        None,
        args.assets.or_else(|| std::env::current_dir().ok()),
        args.gpu,
    );
    match rt.replay(&text) {
        Ok((hash, recorded)) => {
            let ok = hash == recorded;
            println!(
                "{}",
                json!({"ok": ok, "scene_hash": hash, "recorded_hash": recorded})
            );
            Ok(ok)
        }
        Err(e) => {
            println!("{}", json!({"ok": false, "error": e}));
            Ok(false)
        }
    }
}

fn cmd_gpu() -> Result<bool, String> {
    match GpuRenderer::new().init() {
        Ok(a) => {
            let v = json!({"ok": true, "adapter": a.name, "backend": a.backend,
                           "device_type": a.device_type, "driver": a.driver});
            println!("{v}");
            Ok(true)
        }
        Err(e) => {
            println!("{}", json!({"ok": false, "error": e}));
            Ok(false)
        }
    }
}
