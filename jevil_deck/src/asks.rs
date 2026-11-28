// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Questions any script or agent asks on the deck. `jevil_deck.exe ask "Ship it?" --options yes,no` posts to
//! /api/ask and blocks until the deck answers or the time runs out; the deck shows it on the panel's approval card
//! (kind "question"), which lists /api/approvals and answers with POST /api/approvals/{id}?decision=answer&value=..

use serde_json::{Value, json};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

const DEFAULT_SEC: u64 = 300;
const MAX_SEC: u64 = 3600;

struct Ask { id: String, from: String, question: String, detail: String, options: Vec<String>, custom: bool, expires: u128, answer: Option<String> }

static PENDING: Mutex<Vec<Ask>> = Mutex::new(Vec::new());
static CHANGED: Condvar = Condvar::new();

/// POST /api/ask: {"question", "options": [..], "custom": bool, "from", "detail", "timeoutSec"}. Blocks; returns the
/// answer, or None when nobody answered in time (or the request had no question).
pub fn request(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let question = v["question"].as_str().filter(|q| !q.trim().is_empty())?.to_string();
    let options: Vec<String> = v["options"].as_array().map(|a| a.iter().filter_map(|o| o.as_str()).map(str::to_string).collect()).unwrap_or_default();
    // a question with nothing to tap takes a typed answer
    let custom = v["custom"].as_bool().unwrap_or(false) || options.is_empty();
    let secs = v["timeoutSec"].as_u64().unwrap_or(DEFAULT_SEC).clamp(5, MAX_SEC);
    let id = format!("ask-{}", crate::now_ms());
    let expires = crate::now_ms() + u128::from(secs) * 1000;
    PENDING.lock().unwrap().push(Ask {
        id: id.clone(), from: v["from"].as_str().unwrap_or("Script").to_string(), question,
        detail: v["detail"].as_str().unwrap_or_default().to_string(), options, custom, expires, answer: None,
    });
    crate::alerts::bump(); // wakes a sleeping deck
    let mut list = PENDING.lock().unwrap();
    loop {
        if let Some(a) = list.iter().find(|a| a.id == id).and_then(|a| a.answer.clone()) {
            list.retain(|a| a.id != id);
            return Some(a);
        }
        let now = crate::now_ms();
        if now >= expires { break; }
        let wait = Duration::from_millis(u64::try_from(expires - now).unwrap_or(u64::MAX).min(1000));
        list = CHANGED.wait_timeout(list, wait).unwrap().0;
    }
    list.retain(|a| a.id != id);
    None
}

/// GET /api/approvals: the open questions, in the panel's approval-card shape.
pub fn list() -> Value {
    let items: Vec<Value> = PENDING.lock().unwrap().iter().filter(|a| a.answer.is_none()).map(|a| json!({
        "id": a.id, "kind": "question", "ask": true, "source": a.from, "tool": a.question, "description": a.detail,
        "options": a.options.iter().map(|o| json!({ "label": o, "value": o })).collect::<Vec<_>>(),
        "custom": a.custom, "expiresAt": a.expires as u64,
    })).collect();
    json!({ "items": items })
}

/// POST /api/approvals/{id}?decision=answer&value=..: false when the question is gone or already answered.
pub fn answer(id: &str, value: &str) -> bool {
    let mut list = PENDING.lock().unwrap();
    let Some(a) = list.iter_mut().find(|a| a.id == id && a.answer.is_none()) else { return false };
    if !a.custom && !a.options.iter().any(|o| o == value) { return false; }
    a.answer = Some(value.to_string());
    CHANGED.notify_all();
    true
}

/// `jevil_deck.exe ask "question" [--options a,b] [--custom] [--from name] [--detail text] [--timeout sec]`: prints the
/// answer and exits 0; exits 2 when nobody answered, 1 when the hub is not running.
pub fn cli(args: &[String]) -> i32 {
    use std::io::{Read, Write};
    let mut v = serde_json::Map::new();
    let mut rest = args.iter().skip(1); // "ask"
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--options" => { if let Some(o) = rest.next() { v.insert("options".into(), json!(o.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>())); } }
            "--custom" => { v.insert("custom".into(), json!(true)); }
            "--from" => { if let Some(x) = rest.next() { v.insert("from".into(), json!(x)); } }
            "--detail" => { if let Some(x) = rest.next() { v.insert("detail".into(), json!(x)); } }
            "--timeout" => { if let Some(x) = rest.next().and_then(|x| x.parse::<u64>().ok()) { v.insert("timeoutSec".into(), json!(x)); } }
            q => { v.insert("question".into(), json!(q)); }
        }
    }
    let secs = v.get("timeoutSec").and_then(Value::as_u64).unwrap_or(DEFAULT_SEC).clamp(5, MAX_SEC);
    let body = Value::Object(v).to_string();
    let Ok(addr) = crate::ADDR.parse() else { return 1 };
    let Ok(mut c) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else {
        eprintln!("jevil_deck is not running");
        return 1;
    };
    let _ = c.set_read_timeout(Some(Duration::from_secs(secs + 10)));
    let _ = write!(c, "POST /api/ask HTTP/1.1\r\nhost: x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    let reply: Value = serde_json::from_str(out.rsplit("\r\n\r\n").next().unwrap_or("")).unwrap_or_default();
    match reply["answer"].as_str() {
        Some(a) => { println!("{a}"); 0 }
        None => { eprintln!("no answer"); 2 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(id: &str, options: &[&str], custom: bool) {
        PENDING.lock().unwrap().push(Ask { id: id.into(), from: "t".into(), question: "q".into(), detail: String::new(),
            options: options.iter().map(|s| s.to_string()).collect(), custom, expires: u128::MAX, answer: None });
    }

    #[test]
    fn answer_must_be_an_option_unless_custom() {
        push("t-opt", &["yes", "no"], false);
        assert!(!answer("t-opt", "maybe"));
        assert!(answer("t-opt", "yes"));
        assert!(!answer("t-opt", "no"), "a second answer is refused");
        push("t-free", &[], true);
        assert!(answer("t-free", "anything"));
        assert!(!answer("t-missing", "yes"));
    }

    #[test]
    fn answered_questions_leave_the_list() {
        push("t-list", &["a"], false);
        let has = || list()["items"].as_array().unwrap().iter().any(|i| i["id"] == "t-list");
        assert!(has());
        assert!(answer("t-list", "a"));
        assert!(!has());
    }

    #[test]
    fn request_without_a_question_returns_at_once() {
        assert_eq!(request(r#"{"options":["a"]}"#), None);
        assert_eq!(request("not json"), None);
    }
}