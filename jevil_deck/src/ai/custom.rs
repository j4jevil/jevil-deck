// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Tools added by hand in bin/ai_providers.json, for AI tools that write their limits into a JSON or JSONL file:
//!
//! [{ "id": "hermes", "name": "Hermes", "dir": "~/.hermes/sessions", "ext": "jsonl",
//!    "limits": [{ "label": "5 hours", "percent": "/rate_limits/primary/used_percent",
//!                 "resetsAt": "/rate_limits/primary/resets_at", "resetsIn": "s", "windowSec": 18000 }] }]
//!
//! "enabled": false keeps an entry as a preset that nothing reads or shows until it is switched on.
//! The newest file in dir is read from its end; the last line (or the whole file for .json) that has every percent
//! pointer is used. Pointers are JSON pointers (RFC 6901). resetsIn: "s" or "ms" for the unit of resetsAt.

use super::{Found, home, mtime, tail};
use serde_json::{Value, json};
use std::path::PathBuf;

fn expand(dir: &str) -> PathBuf {
    match dir.strip_prefix("~/").or_else(|| dir.strip_prefix("~\\")) { Some(rest) => home().join(rest), None => PathBuf::from(dir) }
}

pub(super) fn scan(f: &mut Found) {
    let path = crate::config::dir().join("ai_providers.json");
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&text) else { return };
    for p in list {
        let (Some(id), Some(dir)) = (p["id"].as_str(), p["dir"].as_str()) else { continue };
        if p["enabled"] == false { continue; } // a preset kept for later
        let ext = p["ext"].as_str().unwrap_or("jsonl");
        let Ok(rd) = std::fs::read_dir(expand(dir)) else { continue }; // not installed: shown nowhere
        let Some(file) = rd.flatten().map(|e| e.path()).filter(|q| q.extension().is_some_and(|x| x == ext)).max_by_key(|q| mtime(q)) else { continue };
        let at = mtime(&file).unwrap_or(0);
        let rules = p["limits"].as_array().cloned().unwrap_or_default();
        let text = if rules.is_empty() && !p["tokens"].is_object() { String::new() } else { tail(&file, 256 * 1024).unwrap_or_default() };
        let docs: Vec<Value> = if ext == "json" { serde_json::from_str(&text).into_iter().collect() } else { text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).collect() };
        let doc = docs.iter().find(|d| rules.iter().all(|r| r["percent"].as_str().is_some_and(|ptr| d.pointer(ptr).is_some())));
        let limits: Vec<Value> = doc.map(|d| rules.iter().filter_map(|r| {
            let pct = d.pointer(r["percent"].as_str()?)?.as_f64()?;
            let mut reset = r["resetsAt"].as_str().and_then(|ptr| d.pointer(ptr)).and_then(Value::as_f64);
            if r["resetsIn"] == "s" { reset = reset.map(|s| s * 1000.0); }
            Some(json!({ "label": r["label"], "percent": pct, "resetsAt": reset.map(|x| x as u64), "windowSec": r["windowSec"] }))
        }).collect()).unwrap_or_default();
        let name = p["name"].as_str().unwrap_or(id);
        if !limits.is_empty() || rules.is_empty() {
            f.providers.push(json!({ "id": id, "name": name, "limits": limits, "updatedAt": at as u64, "icon": p["icon"], "color": p["color"], "source": "file" }));
        }
        // "session": the newest file is a session while it changed in the last activeMin minutes (busy in the last minute)
        if let Some(active) = p["session"]["activeMin"].as_u64() {
            let age = crate::now_ms().saturating_sub(at);
            if age < u128::from(active) * 60_000 {
                let tok = |k: &str| p["tokens"][k].as_str().and_then(|ptr| docs.iter().find_map(|d| d.pointer(ptr)?.as_u64()));
                let (i, o) = (tok("input"), tok("output"));
                let project = file.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                f.sessions.push(json!({
                    "id": format!("{id}/{}", file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
                    "tool": id, "name": name, "project": project, "status": if age < 60_000 { "busy" } else { "idle" }, "since": at as u64,
                    "totalTokens": i.zip(o).map(|(a, b)| a + b), "inputTokens": i, "outputTokens": o,
                }));
            }
        }
    }
}