// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Claude Code transcripts (~/.claude/projects/*/*.jsonl): the current step of a session and today's tokens.
//! Claude Code writes an assistant message's usage once per content block, so usage is counted once per message id.

use super::{home, mtime, tail};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The last tool call ("Edit server.rs", "Bash cargo build") and the context used by the last reply.
pub fn activity(transcript: &Path) -> (Option<String>, Option<u64>) {
    let text = tail(transcript, 128 * 1024).unwrap_or_default();
    let mut tool = None;
    let mut ctx = None;
    for v in text.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let m = &v["message"];
        if ctx.is_none() {
            let u = &m["usage"];
            if let Some(i) = u["input_tokens"].as_u64() {
                ctx = Some(i + u["cache_read_input_tokens"].as_u64().unwrap_or(0) + u["cache_creation_input_tokens"].as_u64().unwrap_or(0));
            }
        }
        if tool.is_none() {
            if let Some(t) = m["content"].as_array().and_then(|c| c.iter().rev().find(|b| b["type"] == "tool_use")) {
                tool = Some(describe(t));
            }
        }
        if tool.is_some() && ctx.is_some() { break; }
    }
    (tool, ctx)
}

fn describe(t: &Value) -> String {
    let name = t["name"].as_str().unwrap_or("tool");
    let name = name.strip_prefix("mcp__").map_or(name.to_string(), |n| n.replace("__", " › "));
    let i = &t["input"];
    let detail = i["file_path"].as_str().or(i["path"].as_str()).map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string())
        .or_else(|| i["description"].as_str().map(String::from))
        .or_else(|| i["command"].as_str().map(String::from))
        .or_else(|| i["pattern"].as_str().map(String::from))
        .unwrap_or_default();
    let detail: String = detail.lines().next().unwrap_or("").chars().take(60).collect();
    if detail.is_empty() { name } else { format!("{name} {detail}") }
}

#[derive(Default)]
struct FileSum { offset: u64, seen: HashSet<String>, tokens: (u64, u64, u64), hours: [u64; 24] }
static TODAY: Mutex<Option<(u128, HashMap<PathBuf, FileSum>)>> = Mutex::new(None);

/// Tokens Claude Code used since local midnight: fresh input, output, and cache reads, read incrementally.
pub(super) fn today() -> Option<Value> {
    let root = home().join(".claude").join("projects");
    let Ok(dirs) = std::fs::read_dir(&root) else { return None };
    let since = super::midnight_ms();
    let mut g = TODAY.lock().unwrap();
    if g.as_ref().is_none_or(|(d, _)| *d != since) { *g = Some((since, HashMap::new())); }
    let files = &mut g.as_mut().unwrap().1;
    for d in dirs.flatten() {
        let Ok(rd) = std::fs::read_dir(d.path()) else { continue };
        for p in rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")) {
            if mtime(&p).is_none_or(|m| m < since) { continue; }
            let sum = files.entry(p.clone()).or_default();
            let Ok(mut f) = std::fs::File::open(&p) else { continue };
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            if len <= sum.offset { continue; }
            if f.seek(SeekFrom::Start(sum.offset)).is_err() { continue; }
            let mut buf = Vec::new();
            if f.read_to_end(&mut buf).is_err() { continue; }
            let Some(end) = buf.iter().rposition(|&b| b == b'\n') else { continue }; // wait for a whole line
            sum.offset += end as u64 + 1;
            for line in String::from_utf8_lossy(&buf[..end]).lines() {
                if !line.contains("\"usage\"") { continue; }
                let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
                let m = &v["message"];
                let (Some(id), Some(u)) = (m["id"].as_str(), m["usage"].as_object()) else { continue };
                let Some(t) = v["timestamp"].as_str().and_then(crate::claude::chrono_ms).filter(|&t| t as u128 >= since) else { continue };
                if !sum.seen.insert(id.to_string()) { continue; }
                let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
                sum.tokens.0 += n("input_tokens") + n("cache_creation_input_tokens");
                sum.tokens.1 += n("output_tokens");
                sum.tokens.2 += n("cache_read_input_tokens");
                sum.hours[((t as u128 - since) / 3_600_000).min(23) as usize] += n("input_tokens") + n("cache_creation_input_tokens") + n("output_tokens");
            }
        }
    }
    let (i, o, c) = files.values().fold((0, 0, 0), |a, s| (a.0 + s.tokens.0, a.1 + s.tokens.1, a.2 + s.tokens.2));
    let mut hours = [0u64; 24];
    for s in files.values() { for (h, n) in s.hours.iter().enumerate() { hours[h] += n; } }
    (i + o + c > 0).then(|| json!({ "tool": "claude", "name": "Claude Code", "input": i, "output": o, "cacheRead": c, "hours": hours }))
}