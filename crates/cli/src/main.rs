//! `engine3d` command-line front end.
//!
//! ```text
//! engine3d apply [FILE|-] [--out DIR] [--assets DIR] [--log FILE] [--brief]   apply request(s)
//! engine3d serve [--out DIR] [--assets DIR]           persistent JSON-lines process on stdin/stdout
//! engine3d mcp [--out DIR] [--assets DIR]             MCP server (JSON-RPC over stdio)
//! engine3d schema [OP | --write DIR]                  print or write the JSON Schemas, or one op's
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
//! Input may be one JSON object or JSON lines (one request per line).
//! In `serve` mode a line may also be a control message:
//! `{"control":"ping"}`, `{"control":"close","scene":"s"}`, `{"control":"log","scene":"s"}`,
//! `{"control":"artifact","id":"art_..","path":"rel/file"}` (write under --out) or without
//! `path` to get the bytes as base64.

use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

const USAGE: &str = "usage:
  engine3d apply [FILE|-] [--out DIR] [--assets DIR] [--log FILE] [--no-gpu] [--brief]
  engine3d serve [--out DIR] [--assets DIR] [--no-gpu]
  engine3d mcp [--out DIR] [--assets DIR] [--no-gpu]
  engine3d schema [OP | --write DIR]    all of it, or one operation with its fields: schema mesh.box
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
}

fn parse_args(raw: &[String]) -> Result<Args, String> {
    let mut a = Args {
        positional: vec![],
        out: None,
        log: None,
        write: None,
        assets: None,
        gpu: true,
        brief: false,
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
            "--write" => a.write = Some(value("--write")?),
            "--assets" => a.assets = Some(value("--assets")?),
            "--no-gpu" => a.gpu = false,
            "--brief" => a.brief = true,
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            _ => a.positional.push(arg.clone()),
        }
    }
    Ok(a)
}

fn runtime(out: Option<PathBuf>, assets: Option<PathBuf>, gpu: bool) -> Runtime {
    let rt = Runtime::new(Config {
        output_root: out,
        asset_root: assets,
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
        "mcp" => {
            let server = engine3d_mcp::McpServer::new(runtime(args.out, args.assets, args.gpu));
            server
                .serve(std::io::stdin().lock(), std::io::stdout().lock())
                .map(|_| true)
                .map_err(|e| e.to_string())
        }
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
    let rt = runtime(
        args.out.or_else(|| std::env::current_dir().ok()),
        args.assets.or_else(|| std::env::current_dir().ok()),
        args.gpu,
    );
    let mut all_ok = true;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut last_scene = None;
    for req in requests(&text) {
        let resp = rt.apply_json(&req);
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
    let rt = runtime(args.out, args.assets, args.gpu);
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
    let Some(own) = ops.iter().find(named) else {
        let names: Vec<&str> = (ops.iter())
            .filter_map(|o| o["properties"]["op"]["const"].as_str())
            .collect();
        return Err(format!(
            "no operation '{op}'. There are: {}",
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
        print_json(&one);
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
