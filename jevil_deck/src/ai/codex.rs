// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Codex CLI: ~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl. Its token_count events carry the account's rate limits.

use super::{Found, home, mtime, tail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const ACTIVE_MS: u128 = 30 * 60_000;

/// The newest-named entry in a directory (the date folders and rollout names sort by time).
fn newest(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).max()
}

/// Rollout files of the newest day folder.
fn today_files() -> Vec<PathBuf> {
    let root = home().join(".codex").join("sessions");
    let Some(day) = newest(&root).and_then(|y| newest(&y)).and_then(|m| newest(&m)) else { return vec![] };
    std::fs::read_dir(day).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect()).unwrap_or_default()
}

struct Read { at: u128, provider: Option<Value>, session: Option<Value>, tokens: (u64, u64, u64), hours: [u64; 24] }
static CACHE: Mutex<Option<(PathBuf, Read)>> = Mutex::new(None);

pub(super) fn scan(f: &mut Found) {
    if !home().join(".codex").is_dir() { return; }
    let Some(file) = today_files().into_iter().max_by_key(|p| mtime(p)) else { return };
    let at = mtime(&file).unwrap_or(0);
    let mut cache = CACHE.lock().unwrap();
    if cache.as_ref().is_none_or(|(p, r)| *p != file || r.at != at) {
        *cache = Some((file.clone(), read(&file, at)));
    }
    let (_, r) = cache.as_ref().unwrap();
    if let Some(p) = &r.provider { f.providers.push(p.clone()); }
    if let Some(s) = &r.session { if crate::now_ms() - at < ACTIVE_MS { f.sessions.push(s.clone()); } }
}

fn read(file: &Path, at: u128) -> Read {
    let text = tail(file, 256 * 1024).unwrap_or_default();
    let head = tail_head(file);
    let lines: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let payload = |v: &Value| v["payload"].clone();
    let last = |pred: &dyn Fn(&Value) -> bool| lines.iter().rev().map(payload).find(|p| pred(p));
    let tc = last(&|p| p["type"] == "token_count" && !p["info"].is_null());
    let limits_src = last(&|p| p["type"] == "token_count" && p["rate_limits"].is_object());
    let tool = last(&|p| p["type"].as_str().is_some_and(|t| t.ends_with("_call")) && p["name"].is_string()).and_then(|p| p["name"].as_str().map(String::from));
    let turn = last(&|p| p["type"] == "task_started" || p["type"] == "task_complete");
    let model = lines.iter().rev().find_map(|v| v["payload"]["model"].as_str().map(String::from));
    let meta = head.as_ref().map(|h| h["payload"].clone()).unwrap_or_default();
    let cwd = meta["cwd"].as_str().unwrap_or("");
    let project = cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("").to_string();

    let mut limits = vec![];
    let mut plan = None;
    if let Some(rl) = limits_src.as_ref().map(|p| &p["rate_limits"]) {
        plan = rl["plan_type"].as_str().map(String::from);
        for key in ["primary", "secondary"] {
            let w = &rl[key];
            let (Some(pct), Some(min)) = (w["used_percent"].as_f64(), w["window_minutes"].as_u64()) else { continue };
            let reset = w["resets_at"].as_u64().map(|s| s * 1000);
            // a window that has already reset since this was written says nothing about now
            if reset.is_some_and(|r| (r as u128) < crate::now_ms()) { continue; }
            let label = if min >= 43_200 { "Month" } else if min >= 10_080 { "Week" } else if min >= 1440 { "Day" } else { "5 hours" };
            limits.push(json!({ "label": label, "percent": pct, "resetsAt": reset, "windowSec": min * 60 }));
        }
    }
    let info = tc.as_ref().map(|p| p["info"].clone()).unwrap_or_default();
    let tot = &info["total_token_usage"];
    let n = |v: &Value, k: &str| v[k].as_u64();
    let codex = json!({
        "model": model, "totalTokens": n(tot, "total_tokens"), "totalInput": n(tot, "input_tokens"), "totalOutput": n(tot, "output_tokens"),
        "totalCached": n(tot, "cached_input_tokens"), "totalReasoning": n(tot, "reasoning_output_tokens"),
        "lastInput": n(&info["last_token_usage"], "input_tokens"), "contextWindow": n(&info, "model_context_window"),
    });
    let provider = (limits_src.is_some() || tc.is_some()).then(|| json!({
        "id": "codex", "name": "Codex", "plan": plan, "limits": limits, "updatedAt": at as u64, "codex": codex,
        "extra": if limits.is_empty() && limits_src.is_some() { Some("Limits have reset since the last session") } else { None },
    }));
    let busy = turn.as_ref().is_some_and(|p| p["type"] == "task_started");
    let session = meta["id"].as_str().map(|id| json!({
        "id": id, "tool": "codex", "name": project, "project": project, "status": if busy { "busy" } else { "idle" },
        "since": at as u64, "model": model, "lastTool": tool,
        "totalTokens": n(tot, "total_tokens"), "inputTokens": n(tot, "input_tokens"), "outputTokens": n(tot, "output_tokens"),
        "cachedInputTokens": n(tot, "cached_input_tokens"), "reasoningTokens": n(tot, "reasoning_output_tokens"),
        "lastInputTokens": n(&info["last_token_usage"], "input_tokens"), "contextWindow": n(&info, "model_context_window"),
    }));
    let tokens = (n(tot, "input_tokens").unwrap_or(0).saturating_sub(n(tot, "cached_input_tokens").unwrap_or(0)), n(tot, "output_tokens").unwrap_or(0), n(tot, "cached_input_tokens").unwrap_or(0));
    // tokens per local hour today: the growth of the session total between token_count events
    let since = super::midnight_ms();
    let mut hours = [0u64; 24];
    let mut prev: Option<u64> = None;
    for v in &lines {
        let p = &v["payload"];
        if p["type"] != "token_count" { continue; }
        let u = &p["info"]["total_token_usage"];
        let Some(total) = u["total_tokens"].as_u64().map(|t| t.saturating_sub(u["cached_input_tokens"].as_u64().unwrap_or(0))) else { continue };
        if let (Some(a), Some(t)) = (prev, v["timestamp"].as_str().and_then(crate::claude::chrono_ms)) {
            if t as u128 >= since { hours[((t as u128 - since) / 3_600_000).min(23) as usize] += total.saturating_sub(a); }
        }
        prev = Some(total);
    }
    Read { at, provider, session, tokens, hours }
}

/// The session_meta line at the top of a rollout.
fn tail_head(file: &Path) -> Option<Value> {
    use std::io::BufRead;
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(file).ok()?).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// Today's Codex tokens: the totals of every rollout written since midnight.
static TODAY: Mutex<Option<std::collections::HashMap<PathBuf, (u128, (u64, u64, u64), [u64; 24])>>> = Mutex::new(None);
pub(super) fn today() -> Option<Value> {
    if !home().join(".codex").is_dir() { return None; }
    let since = super::midnight_ms();
    let mut g = TODAY.lock().unwrap();
    let map = g.get_or_insert_with(Default::default);
    map.retain(|_, (at, _, _)| *at >= since);
    for p in today_files() {
        let Some(at) = mtime(&p).filter(|&a| a >= since) else { continue };
        if map.get(&p).is_none_or(|(a, _, _)| *a != at) {
            let r = read(&p, at);
            map.insert(p.clone(), (at, r.tokens, r.hours));
        }
    }
    let (i, o, c) = map.values().fold((0, 0, 0), |a, (_, t, _)| (a.0 + t.0, a.1 + t.1, a.2 + t.2));
    let mut hours = [0u64; 24];
    for (_, _, hs) in map.values() { for (h, n) in hs.iter().enumerate() { hours[h] += n; } }
    (i + o + c > 0).then(|| json!({ "tool": "codex", "name": "Codex", "input": i, "output": o, "cacheRead": c, "hours": hours }))
}