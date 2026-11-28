// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Any agent or harness with hooks: it runs  jevil_deck.exe hook --tool <name> <event> [options]  and the deck shows
//! its sessions, the question it is waiting on, its current step and its tokens like Claude Code's.
//!
//! events: start | busy | step | waiting | idle | end | tokens
//! options: --session ID  --project NAME  --title TEXT  --model NAME  --step TEXT  --message TEXT
//!          --in N  --out N  --cached N  (tokens used since the last report; any event can carry them)
//!          --stdin   also read the hook's JSON from stdin (session_id / sessionId, cwd, message, tool_name, model)

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;

const STALE_MS: u128 = 12 * 3600 * 1000;

#[derive(Default)]
struct Session {
    tool: String,
    id: String,
    project: String,
    title: Option<String>,
    model: Option<String>,
    status: &'static str,
    since: u128,
    step: Option<String>,
    waiting_for: Option<String>,
    tokens: (u64, u64, u64),
}

static SESSIONS: Mutex<BTreeMap<String, Session>> = Mutex::new(BTreeMap::new());
/// tool -> (day start, (input, output, cached), tokens per hour)
static TODAY: Mutex<BTreeMap<String, (u128, (u64, u64, u64), [u64; 24])>> = Mutex::new(BTreeMap::new());
/// every tool that has reported, with when it last did
static SEEN: Mutex<BTreeMap<String, u128>> = Mutex::new(BTreeMap::new());

/// The command line side: turn the arguments (and the hook's stdin) into one event for the hub.
pub fn cli(args: &[String]) {
    let mut v = serde_json::Map::new();
    let mut rest = args.iter().skip(1); // "hook"
    let mut event = String::new();
    let mut read_stdin = false;
    while let Some(a) = rest.next() {
        let key = match a.as_str() {
            "--tool" => "tool", "--session" => "session", "--project" => "project", "--title" => "title", "--model" => "model",
            "--step" => "step", "--message" => "message", "--in" => "in", "--out" => "out", "--cached" => "cached",
            "--stdin" => { read_stdin = true; continue }
            e => { event = e.to_string(); continue }
        };
        if let Some(val) = rest.next() { v.insert(key.into(), json!(val)); }
    }
    if read_stdin {
        let input = crate::claude::read_stdin();
        if let Ok(s) = serde_json::from_str::<Value>(&input) {
            let mut put = |k: &str, src: Option<&Value>| { if let Some(x) = src.filter(|x| x.is_string()) { v.entry(k.to_string()).or_insert(x.clone()); } };
            put("session", s.get("session_id").or(s.get("sessionId")).or(s.get("session")));
            put("project", s.get("cwd").or(s.get("workspace")));
            put("message", s.get("message"));
            put("step", s.get("tool_name").or(s.get("toolName")));
            put("model", s.get("model").filter(|m| m.is_string()));
        }
    }
    v.insert("event".into(), json!(event));
    crate::claude::post_to("/api/ai/event", &Value::Object(v));
}

fn num(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(0)
}

pub fn event(body: &str) {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return };
    let Some(tool) = v["tool"].as_str().map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty() && t.len() <= 40) else { return };
    let now = crate::now_ms();
    SEEN.lock().unwrap().insert(tool.clone(), now);
    let sid = v["session"].as_str().unwrap_or("default").to_string();
    let key = format!("{tool}/{sid}");
    let event = v["event"].as_str().unwrap_or("");
    let (i, o, c) = (num(&v["in"]), num(&v["out"]), num(&v["cached"]));
    if i + o + c > 0 {
        let since = super::midnight_ms();
        let mut t = TODAY.lock().unwrap();
        let e = t.entry(tool.clone()).or_insert((since, (0, 0, 0), [0; 24]));
        if e.0 != since { *e = (since, (0, 0, 0), [0; 24]); }
        e.1 = (e.1.0 + i, e.1.1 + o, e.1.2 + c);
        e.2[((now - since) / 3_600_000).min(23) as usize] += i + o;
    }
    let mut all = SESSIONS.lock().unwrap();
    all.retain(|_, s| now - s.since < STALE_MS);
    if event == "end" { all.remove(&key); return; }
    let s = all.entry(key).or_insert_with(|| Session { tool: tool.clone(), id: sid, status: "idle", since: now, ..Default::default() });
    if let Some(p) = v["project"].as_str() {
        s.project = p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(p).to_string();
    }
    if let Some(x) = v["title"].as_str() { s.title = Some(x.to_string()); }
    if let Some(x) = v["model"].as_str() { s.model = Some(x.to_string()); }
    if let Some(x) = v["step"].as_str() { s.step = Some(x.chars().take(80).collect()); }
    s.tokens = (s.tokens.0 + i, s.tokens.1 + o, s.tokens.2 + c);
    let next = match event {
        "busy" | "step" | "prompt" => Some("busy"),
        "waiting" => { s.waiting_for = v["message"].as_str().map(|m| m.chars().take(200).collect()); Some("waiting") }
        "idle" | "done" | "stop" | "start" => Some("idle"),
        _ => None,
    };
    if let Some(n) = next.filter(|n| *n != s.status) { s.status = n; s.since = now; }
}

pub(super) fn sessions() -> Vec<Value> {
    let now = crate::now_ms();
    SESSIONS.lock().unwrap().values().filter(|s| now - s.since < STALE_MS).map(|s| json!({
        "id": format!("{}/{}", s.tool, s.id), "tool": s.tool, "name": s.title.clone().unwrap_or_else(|| s.project.clone()),
        "title": s.title, "project": s.project, "status": s.status, "since": s.since as u64, "model": s.model,
        "lastTool": s.step, "waitingFor": if s.status == "waiting" { s.waiting_for.clone() } else { None },
        "totalTokens": if s.tokens == (0, 0, 0) { None } else { Some(s.tokens.0 + s.tokens.1 + s.tokens.2) },
        "inputTokens": s.tokens.0, "outputTokens": s.tokens.1,
    })).collect()
}

pub(super) fn today() -> Vec<Value> {
    let since = super::midnight_ms();
    TODAY.lock().unwrap().iter().filter(|(_, e)| e.0 == since).map(|(tool, e)| json!({
        "tool": tool, "name": tool, "input": e.1.0, "output": e.1.1, "cacheRead": e.1.2, "hours": e.2,
    })).collect()
}

pub(super) fn seen() -> Vec<(String, u128)> {
    SEEN.lock().unwrap().iter().map(|(k, v)| (k.clone(), *v)).collect()
}