// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! AI tools on this PC: each adapter reads what its tool already leaves on disk (or a local port). One thread checks
//! them every 15 s; a file is read again only when its modified time changes, so idle tools cost nothing.

mod antigravity;
mod claude_log;
mod codex;
mod custom;
mod generic;
mod history;
mod local;

use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// What the adapters found last pass: quota providers, extra sessions, and per-session details keyed by id.
#[derive(Default)]
struct Found {
    providers: Vec<Value>,
    sessions: Vec<Value>,
    local: Value,
    today: Vec<Value>,
    tools: Vec<Value>,
}

static FOUND: Mutex<Option<Found>> = Mutex::new(None);
/// (provider, label) -> recent (ms, percent) samples for the burn-rate forecast
static SAMPLES: Mutex<Option<HashMap<String, Vec<(u128, f64)>>>> = Mutex::new(None);

pub(crate) fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default())
}

pub(crate) fn mtime(p: &Path) -> Option<u128> {
    std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis())
}

/// The last n bytes of a file, from the first whole line.
pub(crate) fn tail(p: &Path, n: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(n);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let s = String::from_utf8_lossy(&buf).into_owned();
    Some(if start > 0 { s.split_once('\n').map_or(String::new(), |(_, r)| r.to_string()) } else { s })
}

/// Local midnight as unix ms.
pub(crate) fn midnight_ms() -> u128 {
    let now = crate::now_ms();
    let off = local_offset_ms();
    let day = 86_400_000i128;
    let local = now as i128 + off;
    (local - local.rem_euclid(day) - off) as u128
}

pub(super) fn local_offset_ms() -> i128 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { 0 };
    -(bias as i128) * 60_000
}

pub fn watch() {
    loop {
        let mut f = Found::default();
        codex::scan(&mut f);
        antigravity::scan(&mut f);
        custom::scan(&mut f);
        f.local = local::scan();
        f.today = claude_log::today().into_iter().chain(codex::today()).collect();
        f.tools = tools(&f);
        *FOUND.lock().unwrap() = Some(f);
        std::thread::sleep(Duration::from_secs(15));
    }
}

/// Adds forecastAt (ms) to each limit: when it reaches 100% at the rate of the last hour, if that is before it resets.
fn forecast(provider: &str, limits: &mut [Value]) {
    let now = crate::now_ms();
    let mut guard = SAMPLES.lock().unwrap();
    let all = guard.get_or_insert_with(HashMap::new);
    for l in limits {
        let (Some(pct), Some(label)) = (l["percent"].as_f64(), l["label"].as_str()) else { continue };
        let s = all.entry(format!("{provider}/{label}")).or_default();
        if s.last().is_some_and(|&(_, p)| pct < p) { s.clear(); } // it reset
        if s.last().is_none_or(|&(t, p)| p != pct || now - t > 60_000) { s.push((now, pct)); }
        s.retain(|&(t, _)| now - t < 3_600_000);
        let &(t0, p0) = &s[0];
        if now - t0 < 600_000 || pct <= p0 || pct >= 100.0 { continue; }
        let per_ms = (pct - p0) / (now - t0) as f64;
        let at = now + ((100.0 - pct) / per_ms) as u128;
        if l["resetsAt"].as_u64().is_none_or(|r| (at as u64) < r) { l["forecastAt"] = json!(at as u64); }
    }
}

/// GET /api/quotas: Claude (from its status line) plus every detected tool.
pub fn quotas(claude: Option<Value>) -> Value {
    let found = FOUND.lock().unwrap();
    let mut providers: Vec<Value> = claude.into_iter().collect();
    if let Some(f) = found.as_ref() { providers.extend(f.providers.iter().cloned()); }
    for p in &mut providers {
        let id = p["id"].as_str().unwrap_or("").to_string();
        if let Some(l) = p["limits"].as_array_mut() { forecast(&id, l); }
    }
    json!({ "providers": providers })
}

/// Sessions from tools other than Claude Code.
pub fn sessions() -> Vec<Value> {
    let mut s = FOUND.lock().unwrap().as_ref().map(|f| f.sessions.clone()).unwrap_or_default();
    s.extend(generic::sessions());
    s
}

pub fn history_watch() { history::watch() }
pub fn history(range: &str) -> Value { history::report(range) }

pub fn hook_cli(args: &[String]) { generic::cli(args) }
pub fn event(body: &str) { generic::event(body) }

/// Every AI tool the deck knows of: built in (when installed), added in ai_providers.json, or seen through the hook.
fn tools(f: &Found) -> Vec<Value> {
    let h = home();
    let mut out = vec![];
    for (id, name, dir) in [("claude", "Claude Code", ".claude"), ("codex", "Codex", ".codex"), ("antigravity", "Antigravity", ".gemini")] {
        if h.join(dir).is_dir() { out.push(json!({ "id": id, "name": name, "source": "built in" })); }
    }
    for p in &f.providers {
        if p["source"] == "file" { out.push(json!({ "id": p["id"], "name": p["name"], "icon": p["icon"], "color": p["color"], "source": "ai_providers.json" })); }
    }
    for (id, at) in generic::seen() {
        if !out.iter().any(|t| t["id"] == id.as_str()) { out.push(json!({ "id": id, "name": id, "source": "hook", "lastSeen": at as u64 })); }
    }
    out
}

/// GET /api/jevil/ai: local models, ComfyUI, and today's tokens per tool.
pub fn local() -> Value {
    let found = FOUND.lock().unwrap();
    let Some(f) = found.as_ref() else { return json!({}) };
    let today: Vec<Value> = f.today.iter().cloned().chain(generic::today()).collect();
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    json!({ "local": f.local, "today": today, "tools": f.tools, "exe": exe })
}

pub use claude_log::activity as claude_activity;