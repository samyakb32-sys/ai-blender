//! The stdio server keeps running and serving whatever a client sends.

use engine3d_mcp::McpServer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

/// Bytes that are not UTF-8 ended the server, and every scene with it.
#[test]
fn a_line_that_is_not_utf8_does_not_stop_the_server() {
    let s = McpServer::new(Runtime::new(Config::default()));
    let mut input = b"{\"jsonrpc\":\"2.0\",\xff\xfe}\n".to_vec();
    input.extend_from_slice(b"\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n");
    let mut out = Vec::new();
    s.serve(input.as_slice(), &mut out).unwrap();
    let replies: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 2, "{replies:?}");
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], 7);
}

/// `artifact` with a `path` in a new folder failed, though `export` and `render` make it.
#[test]
fn artifact_writes_into_a_new_folder() {
    let root = std::env::temp_dir().join(format!("engine3d-mcp-{}", std::process::id()));
    let s = McpServer::new(Runtime::new(Config {
        output_root: Some(root.clone()),
        ..Config::default()
    }));
    let call = |name: &str, args: Value| {
        s.handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                        "params":{"name":name,"arguments":args}}))
            .unwrap()["result"]
            .clone()
    };
    let r = call(
        "apply",
        json!({"ops":[{"op":"mesh.box","id":"m"},{"op":"node.create","id":"n","mesh":"m"}],
               "outputs":[{"kind":"export","format":"glb"}]}),
    );
    let id = &r["structuredContent"]["outputs"][0]["artifacts"][0]["id"];
    let r = call("artifact", json!({"id":id,"path":"new/dir/a.glb"}));
    assert!(r.get("isError").is_none(), "{r:#}");
    assert!(root.join("new/dir/a.glb").is_file());
    std::fs::remove_dir_all(root).unwrap();
}
