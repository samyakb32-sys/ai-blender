//! Stage 6 exit test (MCP half): "An MCP client receives a PNG and corrects framing."
//!
//! The client below sees only MCP tool results: it renders, finds the product clipped in
//! the per-image report, moves the camera back by the factor the projected bounds call
//! for, and renders again until the product is fully in frame. Every render returns an
//! inline PNG preview, and the full-size image is fetched through the `artifact` tool.
//!
//! GPU handling as elsewhere: `SKIPPED` without an adapter unless `E3_REQUIRE_GPU=1`.

use std::sync::Arc;

use base64::Engine as _;
use engine3d_mcp::McpServer;
use engine3d_render_wgpu::GpuRenderer;
use engine3d_runtime::{Config, Runtime};
use serde_json::{json, Value};

fn server() -> Option<McpServer> {
    let r = Arc::new(GpuRenderer::new());
    if let Err(e) = r.init() {
        if std::env::var("E3_REQUIRE_GPU").is_ok_and(|v| v == "1") {
            panic!("E3_REQUIRE_GPU=1 but no GPU: {}", e.message);
        }
        eprintln!("SKIPPED: no GPU adapter ({})", e.message);
        return None;
    }
    Some(McpServer::new(
        Runtime::new(Config::default()).with_renderer(r),
    ))
}

/// Call a tool over a JSON-RPC line, as a client would; returns (JSON body, images).
fn tool(s: &McpServer, id: i64, name: &str, args: Value) -> (Value, Vec<Vec<u8>>) {
    let line = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                      "params": {"name": name, "arguments": args}})
    .to_string();
    let reply = s.handle_line(&line).expect("a reply");
    assert_eq!(reply["id"], id);
    let res = &reply["result"];
    assert!(res.get("isError").is_none(), "{name} failed: {res:#}");
    let content = res["content"].as_array().unwrap();
    let body = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    let images = content[1..]
        .iter()
        .filter(|c| c["type"] == "image")
        .map(|c| {
            assert_eq!(c["mimeType"], "image/png");
            base64::engine::general_purpose::STANDARD
                .decode(c["data"].as_str().unwrap())
                .unwrap()
        })
        .collect();
    (body, images)
}

fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let be = |o: usize| u32::from_be_bytes(bytes[o..o + 4].try_into().unwrap());
    (be(16), be(20))
}

#[test]
fn mcp_client_receives_a_png_and_corrects_framing() {
    let Some(s) = server() else { return };
    let init = s
        .handle_line(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#)
        .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

    let target = [0.0, 0.5, 0.0];
    let mut eye = [0.4, 0.8, 1.3]; // far too close: the case overflows the frame
    tool(
        &s,
        1,
        "apply",
        json!({"scene": "shot", "ops": [
            {"op": "material.create", "id": "red", "base_color": [0.8, 0.1, 0.1, 1], "roughness": 0.4},
            {"op": "mesh.box", "id": "body", "size": [2, 1, 0.7]},
            {"op": "node.create", "id": "case", "mesh": "body", "material": "red", "translation": [0, 0.5, 0]},
            {"op": "light.directional", "id": "key", "direction": [-1, -2, -1], "lux": 10000},
            {"op": "camera.look_at", "id": "cam", "eye": eye, "target": target, "vertical_fov_deg": 40}
        ]}),
    );

    let px = 384u32;
    let size = px as f64;
    let mut history = Vec::new();
    for attempt in 0..4 {
        let (body, images) = tool(
            &s,
            10 + attempt,
            "render",
            json!({
            "scene": "shot", "camera": "cam", "size": [px, px], "preview_edge": 128}),
        );
        assert_eq!(images.len(), 1, "one inline preview");
        assert_eq!(png_size(&images[0]), (128, 128));
        let art = &body["artifacts"][0];
        let case = art["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["node"] == "case")
            .expect("case reported")
            .clone();
        let b: Vec<f64> = case["projected_bounds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let clipped = case["clipped"].as_bool().unwrap();
        history.push((clipped, b.clone()));
        let fill = ((b[2] - b[0]) / size).max((b[3] - b[1]) / size);
        if !clipped && (0.5..=0.9).contains(&fill) {
            // Framed. Fetch the full-size image through the artifact tool.
            let (meta, full) = tool(&s, 99, "artifact", json!({"id": art["id"]}));
            assert_eq!(meta["mime"], "image/png");
            assert_eq!(png_size(&full[0]), (px, px));
            assert!(case["visible_pixels"].as_u64().unwrap() > 1000);
            assert!(attempt >= 1, "the first view was supposed to be clipped");
            assert!(history[0].0, "first render reported clipping: {history:?}");
            return;
        }
        // Dolly along the view ray so the product fills about 70% of the frame. Apparent
        // size scales roughly with 1 / distance.
        let k = fill / 0.7;
        for i in 0..3 {
            eye[i] = target[i] + (eye[i] - target[i]) * k;
        }
        tool(
            &s,
            20 + attempt,
            "apply",
            json!({"scene": "shot", "ops": [
            {"op": "camera.look_at", "id": "cam", "eye": eye, "target": target, "vertical_fov_deg": 40}]}),
        );
    }
    panic!("framing did not converge: {history:?}");
}
