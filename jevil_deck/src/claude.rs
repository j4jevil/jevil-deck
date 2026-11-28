// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Claude Code on the deck: sessions (working / waiting for you / done) and the 5-hour and weekly usage limits.
//!
//! "Connect Claude Code" (Customize) adds hooks to ~/.claude/settings.json that run `jevil_deck.exe hook <Event>`,
//! and wraps the status line in `jevil_deck.exe statusline` (the status line Claude Code had keeps running and
//! printing as before; its stdin carries the usage limits). Both forward a few fields to the running hub on
//! 127.0.0.1 and exit 0 at once, silently, whether or not the hub is running. Disconnect restores the file.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

const EVENTS: [&str; 5] = ["SessionStart", "UserPromptSubmit", "Notification", "Stop", "SessionEnd"];
/// Sessions with no news for this long are dropped (a window closed without SessionEnd).
const STALE_MS: u128 = 12 * 3600 * 1000;

struct Session {
    project: String,
    title: Option<String>,
    status: &'static str,
    since: u128,
    model: Option<String>,
    transcript: Option<PathBuf>,
    /// from the status line: Claude Code's own context and cost figures, as sent
    context: Value,
    cost: Value,
    /// transcript modified time when activity was last read, and what it said
    act_at: u128,
    act: (Option<String>, Option<u64>),
    /// what Claude Code is asking, while it waits
    waiting_for: Option<String>,
}

static SESSIONS: Mutex<BTreeMap<String, Session>> = Mutex::new(BTreeMap::new());
static LIMITS: Mutex<Option<(Value, u128)>> = Mutex::new(None);

// ------------------------------------------------------------------ the commands Claude Code runs

/// `jevil_deck.exe hook <Event>` / `jevil_deck.exe statusline`. Returns false for any other command line.
pub fn cli() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("hook") if args.get(1).is_some_and(|a| a == "--tool") => { crate::ai::hook_cli(&args); true }
        Some("hook") if args.get(1).is_some_and(|a| a == "PermissionRequest") => {
            let input = stdin();
            let answer = ask(&input);
            if answer == "allow" || answer == "deny" {
                let mut d = json!({ "behavior": answer });
                if answer == "deny" { d["message"] = json!("Denied from the Jevil Deck"); }
                print!("{}", json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": d } }));
            }
            true
        }
        Some("hook") => {
            let input = stdin();
            let event = args.get(1).cloned().unwrap_or_default();
            let v: Value = serde_json::from_str(&input).unwrap_or_default();
            post(&json!({
                "event": event,
                "id": v["session_id"], "cwd": v["cwd"], "transcript": v["transcript_path"],
                "kind": v["notification_type"], "message": v["message"],
            }));
            true
        }
        Some("ask") => std::process::exit(crate::asks::cli(&args)),
        Some("statusline") => {
            let input = stdin();
            let v: Value = serde_json::from_str(&input).unwrap_or_default();
            post(&json!({
                "event": "status", "id": v["session_id"], "cwd": v["cwd"], "transcript": v["transcript_path"],
                "model": v["model"]["display_name"], "limits": v["rate_limits"], "name": v["session_name"],
                "context": v["context_window"], "cost": v["cost"],
            }));
            if let Some(cmd) = previous_status_command() {
                print!("{}", run_shell(&cmd, &input));
            }
            true
        }
        _ => false,
    }
}

pub(crate) fn read_stdin() -> String { stdin() }

fn stdin() -> String {
    let mut s = String::new();
    let _ = std::io::stdin().take(4 << 20).read_to_string(&mut s);
    s
}

/// POST /api/claude/event to the hub, giving up after a short wait: a hook must never slow Claude Code down.
/// The PermissionRequest hook's question to the hub; waits up to two minutes for the deck.
fn ask(input: &str) -> String {
    let Ok(addr) = crate::ADDR.parse() else { return String::new() };
    let Ok(mut c) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else { return String::new() };
    let _ = c.set_read_timeout(Some(Duration::from_secs(115)));
    let _ = write!(c, "POST /api/claude/permission HTTP/1.1\r\nhost: x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{input}", input.len());
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out.rsplit("\r\n\r\n").next().unwrap_or("").trim().to_string()
}

fn post(body: &Value) { post_to("/api/claude/event", body) }

pub(crate) fn post_to(path: &str, body: &Value) {
    let Ok(addr) = crate::ADDR.parse() else { return };
    let Ok(mut c) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else { return };
    let _ = c.set_write_timeout(Some(Duration::from_millis(500)));
    let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
    let b = body.to_string();
    let _ = write!(c, "POST {path} HTTP/1.1\r\nhost: x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}", b.len());
    let _ = c.read(&mut [0u8; 64]);
}

/// The status line command that was there before connecting, run the way Claude Code runs it (Git Bash on Windows).
fn run_shell(cmd: &str, input: &str) -> String {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let bash = find_bash();
    let mut c = match bash {
        Some(b) => { let mut c = Command::new(b); c.arg("-c").arg(cmd); c }
        None => { let mut c = Command::new("cmd"); c.arg("/C").arg(cmd); c }
    };
    let Ok(mut child) = c.creation_flags(0x0800_0000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return String::new() };
    if let Some(mut i) = child.stdin.take() { let _ = i.write_all(input.as_bytes()); }
    child.wait_with_output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// Git Bash, looked for as Claude Code does: its own setting, SHELL, bash or git on PATH, the usual install folders.
fn find_bash() -> Option<PathBuf> {
    let env = |k: &str| std::env::var(k).ok().map(PathBuf::from).filter(|p| p.exists());
    let on_path = |exe: &str| std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(exe)).find(|p| p.exists()));
    env("CLAUDE_CODE_GIT_BASH_PATH")
        .or_else(|| env("SHELL").filter(|p| p.to_string_lossy().ends_with("bash.exe")))
        .or_else(|| on_path("bash.exe").filter(|p| !p.to_string_lossy().to_ascii_lowercase().contains("system32")))
        .or_else(|| on_path("git.exe").and_then(|g| g.parent()?.parent().map(|r| r.join("bin").join("bash.exe"))).filter(|p| p.exists()))
        .or_else(|| [r"C:\Program Files\Git\bin\bash.exe", r"C:\Program Files (x86)\Git\bin\bash.exe"].iter().map(PathBuf::from).find(|p| p.exists()))
}

// ------------------------------------------------------------------ the hub's side

/// POST /api/claude/event from the commands above.
pub fn event(body: &str) {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return };
    let now = crate::now_ms();
    if let Some(l) = v.get("limits").filter(|l| l.is_object()) {
        *LIMITS.lock().unwrap() = Some((l.clone(), now));
    }
    let Some(id) = v["id"].as_str().filter(|s| !s.is_empty()) else { return };
    let mut all = SESSIONS.lock().unwrap();
    all.retain(|_, s| now - s.since < STALE_MS);
    let event = v["event"].as_str().unwrap_or("");
    if event == "SessionEnd" {
        all.remove(id);
        return;
    }
    let s = all.entry(id.to_string()).or_insert_with(|| Session {
        project: String::new(), title: None, status: "idle", since: now, model: None, transcript: None,
        context: Value::Null, cost: Value::Null, act_at: 0, act: (None, None), waiting_for: None,
    });
    if let Some(cwd) = v["cwd"].as_str() {
        s.project = cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(cwd).to_string();
    }
    if let Some(t) = v["transcript"].as_str() { s.transcript = Some(PathBuf::from(t)); }
    if let Some(m) = v["model"].as_str() { s.model = Some(m.to_string()); }
    if !v["context"].is_null() { s.context = v["context"].clone(); }
    if !v["cost"].is_null() { s.cost = v["cost"].clone(); }
    if let Some(n) = v["name"].as_str().filter(|n| !n.is_empty()) { s.title = Some(n.to_string()); }
    let next = match event {
        "UserPromptSubmit" => Some("busy"),
        "Notification" if v["kind"] == "permission_prompt" || v["kind"] == "elicitation_dialog" => Some("waiting"),
        "Stop" | "SessionStart" => Some("idle"),
        _ => None,
    };
    if next == Some("waiting") { s.waiting_for = v["message"].as_str().map(String::from); }
    if let Some(n) = next.filter(|n| *n != s.status) {
        if s.status == "busy" && n == "idle" && event == "Stop" && now - s.since >= crate::alerts::LONG_TURN_MS {
            let name = s.title.clone().unwrap_or_else(|| s.project.clone());
            crate::alerts::claude_done(id, &name, now - s.since, s.transcript.as_deref());
        }
        s.status = n;
        s.since = now;
    }
    if s.title.is_none() || event == "Stop" {
        if let Some(t) = s.transcript.as_ref().and_then(|p| title_of(p)) { s.title = Some(t); }
    }
}

/// The deck answered this session's permission prompt: Claude works on, so it is busy again (no hook reports that).
pub fn answered(id: &str) {
    if let Some(s) = SESSIONS.lock().unwrap().get_mut(id).filter(|s| s.status == "waiting") {
        s.status = "busy";
        s.since = crate::now_ms();
        s.waiting_for = None;
    }
}

/// The session's name (/rename): the last custom-title line near the end of its transcript.
fn title_of(path: &PathBuf) -> Option<String> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(512 * 1024))).ok()?;
    let mut tail = String::new();
    let mut raw = Vec::new();
    f.read_to_end(&mut raw).ok()?;
    tail.push_str(&String::from_utf8_lossy(&raw));
    tail.lines().rev().filter(|l| l.contains("\"custom-title\"")).find_map(|l| {
        serde_json::from_str::<Value>(l).ok()?.get("customTitle")?.as_str().map(str::to_string)
    })
}

/// GET /api/work: Jevil Deck's sessions list.
pub fn work() -> Value {
    let now = crate::now_ms();
    let mut all = SESSIONS.lock().unwrap();
    let mut sessions: Vec<Value> = all.iter_mut().filter(|(_, s)| now - s.since < STALE_MS).map(|(id, s)| {
        if let Some(t) = s.transcript.as_ref() {
            let at = crate::ai::mtime(t).unwrap_or(0);
            if at != s.act_at { s.act_at = at; s.act = crate::ai::claude_activity(t); }
        }
        let window = s.context["context_window_size"].as_u64()
            .or_else(|| s.model.as_ref().map(|m| if m.contains("1M") { 1_000_000 } else { 200_000 }));
        json!({
            "id": id, "tool": "claude", "name": s.title.clone().unwrap_or_else(|| s.project.clone()), "permission": crate::approvals::for_session(id),
            "title": s.title, "project": s.project, "status": s.status, "since": s.since as u64, "model": s.model,
            "lastTool": s.act.0, "waitingFor": if s.status == "waiting" { s.waiting_for.clone() } else { None }, "lastInputTokens": s.context["total_input_tokens"].as_u64().or(s.act.1), "contextWindow": window,
            "costUsd": s.cost["total_cost_usd"], "linesAdded": s.cost["total_lines_added"], "linesRemoved": s.cost["total_lines_removed"],        })
    }).collect();
    sessions.extend(crate::ai::sessions());
    json!({ "sessions": sessions, "pending": crate::approvals::all() })
}

/// GET /api/quotas: the usage limits from the last status line Claude Code drew.
pub fn quotas() -> Value { crate::ai::quotas(claude_provider()) }

/// Claude's limits as the last status line gave them.
pub(crate) fn claude_provider() -> Option<Value> {
    let (l, at) = LIMITS.lock().unwrap().clone()?;
    let limit = |key: &str, label: &str, window: u64| {
        let w = &l[key];
        let pct = w["used_percentage"].as_f64()?;
        let reset = w["resets_at"].as_f64().map(|s| (s * 1000.0) as u64)
            .or_else(|| w["resets_at"].as_str().and_then(|s| chrono_ms(s)));
        Some(json!({ "label": label, "percent": pct, "resetsAt": reset, "windowSec": window }))
    };
    let limits: Vec<Value> = [limit("five_hour", "5 hours", 5 * 3600), limit("seven_day", "Week", 7 * 86400)].into_iter().flatten().collect();
    Some(json!({ "id": "claude", "name": "Claude", "limits": limits, "updatedAt": at as u64 }))
}

/// "2026-11-27T05:00:00Z" (or with an offset) -> unix ms.
pub(crate) fn chrono_ms(s: &str) -> Option<u64> {
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (clock, offset) = match time.find(['Z', '+', '-']) {
        Some(i) => (&time[..i], &time[i..]),
        None => (time, "Z"),
    };
    let mut c = clock.split(':').map(|p| p.parse::<f64>().ok());
    let secs = c.next()?? * 3600.0 + c.next()?? * 60.0 + c.next().flatten().unwrap_or(0.0);
    let off = if offset.starts_with('Z') { 0.0 } else {
        let sign = if offset.starts_with('-') { -1.0 } else { 1.0 };
        let mut o = offset[1..].split(':').map(|p| p.parse::<f64>().ok());
        sign * (o.next().flatten().unwrap_or(0.0) * 3600.0 + o.next().flatten().unwrap_or(0.0) * 60.0)
    };
    // days from 1970-01-01 (civil calendar)
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(((days as f64 * 86400.0 + secs - off) * 1000.0) as u64)
}

// ------------------------------------------------------------------ connect / disconnect

fn settings_path() -> Option<PathBuf> {
    std::env::var("USERPROFILE").ok().map(|h| PathBuf::from(h).join(".claude").join("settings.json"))
}
fn link_path() -> PathBuf { crate::config::dir().join("claude_link.json") }
fn exe() -> String { std::env::current_exe().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default() }
fn ours(cmd: &str) -> bool { cmd.contains("jevil_deck") && (cmd.contains(" hook ") || cmd.ends_with(" statusline")) }

fn previous_status_command() -> Option<String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(link_path()).ok()?).ok()?;
    v["statusLine"]["command"].as_str().filter(|c| !ours(c)).map(str::to_string)
}

/// GET /api/claude/connect: whether this PC's Claude Code is connected.
pub fn connected() -> bool {
    let Some(p) = settings_path() else { return false };
    std::fs::read_to_string(p).is_ok_and(|t| t.contains("jevil_deck") && t.contains(" hook "))
}

/// POST /api/claude/connect?on=1|0. The settings file is backed up first and written atomically; everything else in
/// it is left as it was. Off removes exactly what on added and puts the old status line back.
pub fn connect(on: bool) -> Result<(), String> {
    let path = settings_path().ok_or("no USERPROFILE")?;
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| "{}".into());
    let mut v: Value = serde_json::from_str(&text).map_err(|e| format!("settings.json is not valid JSON: {e}"))?;
    let root = v.as_object_mut().ok_or("settings.json is not an object")?;
    let _ = std::fs::write(path.with_extension("json.jevil_backup"), &text);

    // remove ours (both directions start from a clean file, so connecting twice adds nothing twice)
    if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        for list in hooks.values_mut() {
            if let Some(groups) = list.as_array_mut() {
                for g in groups.iter_mut() {
                    if let Some(hs) = g.get_mut("hooks").and_then(Value::as_array_mut) {
                        hs.retain(|h| !h["command"].as_str().is_some_and(ours));
                    }
                }
                groups.retain(|g| g["hooks"].as_array().is_none_or(|h| !h.is_empty()));
            }
        }
        hooks.retain(|_, l| l.as_array().is_none_or(|a| !a.is_empty()));
        if hooks.is_empty() { root.remove("hooks"); }
    }
    let status_ours = root.get("statusLine").and_then(|s| s["command"].as_str()).is_some_and(ours);
    if status_ours {
        let prev: Value = std::fs::read_to_string(link_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        match prev.get("statusLine").filter(|s| s.is_object()) {
            Some(s) => { root.insert("statusLine".into(), s.clone()); }
            None => { root.remove("statusLine"); }
        }
    }

    if on {
        let exe = exe();
        let _ = std::fs::write(link_path(), json!({ "statusLine": root.get("statusLine").cloned().unwrap_or(Value::Null) }).to_string());
        let hooks = root.entry("hooks").or_insert_with(|| json!({})).as_object_mut().ok_or("hooks is not an object")?;
        for e in EVENTS {
            let list = hooks.entry(e).or_insert_with(|| json!([])).as_array_mut().ok_or("a hook list is not an array")?;
            list.push(json!({ "hooks": [{ "type": "command", "command": format!("\"{exe}\" hook {e}"), "timeout": 2 }] }));
        }
        let list = hooks.entry("PermissionRequest").or_insert_with(|| json!([])).as_array_mut().ok_or("a hook list is not an array")?;
        list.push(json!({ "hooks": [{ "type": "command", "command": format!("\"{exe}\" hook PermissionRequest"), "timeout": 120 }] }));
        let mut status = root.get("statusLine").cloned().filter(Value::is_object).unwrap_or_else(|| json!({ "type": "command" }));
        status["command"] = json!(format!("\"{exe}\" statusline"));
        root.insert("statusLine".into(), status);
    }
    let out = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.jevil_tmp");
    std::fs::write(&tmp, out).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(id: &str) -> Option<&'static str> { SESSIONS.lock().unwrap().get(id).map(|s| s.status) }
    fn send(id: &str, extra: Value) {
        let mut v = json!({ "id": id });
        for (k, x) in extra.as_object().unwrap() { v[k] = x.clone(); }
        event(&v.to_string());
    }

    #[test]
    fn prompt_waiting_answer_stop() {
        let id = "t-cycle";
        send(id, json!({ "event": "SessionStart" }));
        assert_eq!(status(id), Some("idle"));
        send(id, json!({ "event": "UserPromptSubmit" }));
        assert_eq!(status(id), Some("busy"));
        send(id, json!({ "event": "Notification", "kind": "permission_prompt", "message": "Allow?" }));
        assert_eq!(status(id), Some("waiting"));
        answered(id);
        assert_eq!(status(id), Some("busy"), "a deck answer means Claude works on");
        assert!(SESSIONS.lock().unwrap()[id].waiting_for.is_none());
        send(id, json!({ "event": "Stop" }));
        assert_eq!(status(id), Some("idle"));
        send(id, json!({ "event": "SessionEnd" }));
        assert_eq!(status(id), None);
    }

    #[test]
    fn other_notifications_and_answers_change_nothing() {
        let id = "t-quiet";
        send(id, json!({ "event": "UserPromptSubmit" }));
        send(id, json!({ "event": "Notification", "kind": "idle_prompt" }));
        assert_eq!(status(id), Some("busy"));
        send(id, json!({ "event": "Stop" }));
        answered(id); // only a waiting session is woken
        assert_eq!(status(id), Some("idle"));
    }
}