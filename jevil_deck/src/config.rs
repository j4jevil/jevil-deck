// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The panel layout and display settings (Jevil Deck's config format), stored as config.json next to the exe.

use std::path::PathBuf;
use std::time::UNIX_EPOCH;

const DEFAULT: &str = include_str!("default_config.json");

pub fn dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default()
}

fn path() -> PathBuf {
    dir().join("config.json")
}

/// Writes the Jevil Deck default layout if there is no config yet.
pub fn ensure() {
    let p = path();
    if !p.exists() {
        let _ = std::fs::write(p, DEFAULT);
    }
}

/// Changes whenever config.json is rewritten; the panel reloads the config when it sees a new value.
pub fn version() -> String {
    std::fs::metadata(path())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_nanos() / 100).to_string())
        .unwrap_or_default()
}

/// The GET /api/config body: {"version": ..., "config": {...}}.
pub fn body() -> String {
    let config = std::fs::read_to_string(path()).unwrap_or_else(|_| DEFAULT.to_string());
    format!("{{\"version\":\"{}\",\"config\":{}}}", version(), config.trim())
}

/// POST /api/config from the deck's own settings screen: the whole config, pretty-printed into config.json. The
/// previous file is kept as config.prev.json. Refused unless it is a JSON object with a pages array.
pub fn save(body: &str) -> Result<(), String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    if !v.get("pages").is_some_and(serde_json::Value::is_array) {
        return Err("no pages".into());
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    let p = path();
    let _ = std::fs::copy(&p, dir().join("config.prev.json"));
    let tmp = dir().join("config.json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}