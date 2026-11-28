// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Answering Claude Code's permission prompts from the deck. The PermissionRequest hook asks the hub and waits; the
//! hub holds the request while nobody is at the PC and the deck shows Allow / Deny. Anyone using the PC gets the
//! normal prompt at once: the hub answers "no decision" straight away while the PC is in use, and as soon as someone
//! comes back to it while a request is waiting.

use serde_json::{Value, json};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Someone touched the PC this recently: they are there, ask on the PC.
const PRESENT_SEC: u32 = 20;
/// How long the deck has to answer before the PC's own prompt takes over (the hook's timeout is 120 s).
const WAIT_SEC: u64 = 100;

struct Req { id: u64, session: String, tool: String, summary: String, at: u128, decision: Option<&'static str> }

static PENDING: Mutex<Vec<Req>> = Mutex::new(Vec::new());
static CHANGED: Condvar = Condvar::new();

fn summary(tool: &str, input: &Value) -> String {
    let s = match tool {
        "Bash" | "PowerShell" => input["command"].as_str().map(str::to_string),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Read" => input["file_path"].as_str().or(input["notebook_path"].as_str()).map(str::to_string),
        "WebFetch" => input["url"].as_str().map(str::to_string),
        _ => None,
    }.unwrap_or_else(|| input.to_string());
    s.chars().take(240).collect()
}

/// POST /api/claude/permission (from the hook): blocks until the deck answers, the PC is used, or time runs out.
/// Returns "allow", "deny" or "" (no decision: Claude Code shows its own prompt).
pub fn request(body: &str) -> &'static str {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let test = v["jevilTest"] == true; // a local test request ignores whether someone is at the PC
    if !test && crate::presence::idle_sec() < PRESENT_SEC { return ""; }
    let tool = v["tool_name"].as_str().unwrap_or("?").to_string();
    let id = crate::now_ms() as u64;
    let mut list = PENDING.lock().unwrap();
    list.push(Req { id, session: v["session_id"].as_str().unwrap_or_default().to_string(), summary: summary(&tool, &v["tool_input"]), tool, at: crate::now_ms(), decision: None });
    drop(list);
    crate::alerts::bump(); // wakes a sleeping deck
    let mut answer = "";
    for _ in 0..WAIT_SEC {
        let list = PENDING.lock().unwrap();
        let (list, _) = CHANGED.wait_timeout(list, Duration::from_secs(1)).unwrap();
        if let Some(d) = list.iter().find(|r| r.id == id).and_then(|r| r.decision) { answer = d; break; }
        drop(list);
        if !test && crate::presence::idle_sec() < 2 { break; } // back at the PC
    }
    // under one lock with decide(): a deck answer that landed as the loop gave up is the answer, never a lost "allowed"
    let mut list = PENDING.lock().unwrap();
    if let Some(d) = list.iter().find(|r| r.id == id).and_then(|r| r.decision) { answer = d; }
    list.retain(|r| r.id != id);
    answer
}

/// GET /api/claude/decide?id=..&d=allow|deny (from the deck).
pub fn decide(id: u64, d: &str) -> bool {
    let d = match d { "allow" => "allow", "deny" => "deny", _ => return false };
    let mut list = PENDING.lock().unwrap();
    let Some(r) = list.iter_mut().find(|r| r.id == id && r.decision.is_none()) else { return false };
    r.decision = Some(d);
    let session = r.session.clone();
    drop(list);
    CHANGED.notify_all();
    crate::claude::answered(&session); // the deck stops showing "waiting for you" now, not at the end of the turn
    true
}

/// The request waiting for a session, for the deck.
pub fn for_session(session: &str) -> Option<Value> {
    PENDING.lock().unwrap().iter().find(|r| r.session == session && r.decision.is_none())
        .map(|r| json!({ "id": r.id, "tool": r.tool, "summary": r.summary, "at": r.at as u64 }))
}

/// Every request still waiting (also those whose session the deck doesn't list yet).
pub fn all() -> Value {
    Value::Array(PENDING.lock().unwrap().iter().filter(|r| r.decision.is_none())
        .map(|r| json!({ "id": r.id, "session": r.session, "tool": r.tool, "summary": r.summary, "at": r.at as u64 })).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(id: u64, session: &str) {
        PENDING.lock().unwrap().push(Req { id, session: session.into(), tool: "Bash".into(), summary: "ls".into(), at: 0, decision: None });
    }

    #[test]
    fn decide_once_and_only_known_answers() {
        push(7001, "t-ap");
        assert!(!decide(7001, "maybe"));
        assert!(for_session("t-ap").is_some());
        assert!(decide(7001, "deny"));
        assert!(!decide(7001, "allow"), "an answered request can't be answered again");
        assert!(for_session("t-ap").is_none(), "answered requests leave the deck");
        assert!(!decide(7999, "allow"));
    }
}