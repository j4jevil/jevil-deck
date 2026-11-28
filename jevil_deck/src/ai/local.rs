// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Local AI servers on their default ports: Ollama's loaded models and ComfyUI's queue. A server that is not running
//! costs one refused connection per pass.

use serde_json::{Value, json};
use std::io::{Read, Write};
use std::time::Duration;

fn get(port: u16, path: &str) -> Option<Value> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut c = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(c, "GET {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n").ok()?;
    let mut buf = Vec::new();
    c.take(1 << 20).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") { return None; }
    // chunked bodies: the JSON starts at the first brace
    let start = body.find(['{', '['])?;
    let end = body.rfind(['}', ']'])?;
    serde_json::from_str(&body[start..=end]).ok()
}

pub(super) fn scan() -> Value {
    let ollama = get(11434, "/api/ps").map(|v| {
        let models: Vec<Value> = v["models"].as_array().into_iter().flatten().map(|m| json!({
            "name": m["name"], "vramMb": m["size_vram"].as_u64().map(|b| b >> 20), "expiresAt": m["expires_at"],
        })).collect();
        json!({ "models": models })
    });
    let comfy = get(8188, "/queue").map(|q| json!({
        "running": q["queue_running"].as_array().map_or(0, Vec::len),
        "pending": q["queue_pending"].as_array().map_or(0, Vec::len),
    }));
    json!({ "ollama": ollama, "comfy": comfy })
}