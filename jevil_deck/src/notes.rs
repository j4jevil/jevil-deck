// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Chat notifications on the deck: new Windows toasts from chat apps, read from the notification store
//! (%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db, opened read-only).

use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Duration;

const CHAT: [&str; 9] = ["discord", "whatsapp", "telegram", "signal", "slack", "teams", "messenger", "zapfast", "instagram"];

/// The latest notifications, newest last, with a running id for the deck.
static NOTES: Mutex<Vec<Value>> = Mutex::new(Vec::new());

fn app_name(primary: &str) -> Option<&'static str> {
    let p = primary.to_ascii_lowercase();
    Some(match CHAT.iter().find(|c| p.contains(*c))? {
        &"discord" => "Discord", &"whatsapp" | &"zapfast" => "WhatsApp", &"telegram" => "Telegram", &"signal" => "Signal",
        &"slack" => "Slack", &"teams" => "Teams", &"messenger" => "Messenger", _ => "Instagram",
    })
}

/// The <text> elements of a toast's XML, unescaped.
fn texts(xml: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find("<text") {
        rest = &rest[i..];
        let Some(open) = rest.find('>') else { break };
        if rest[..open].ends_with('/') { rest = &rest[open + 1..]; continue; }
        let Some(close) = rest.find("</text>") else { break };
        let t = rest[open + 1..close].replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
        if !t.trim().is_empty() { out.push(t.trim().to_string()); }
        rest = &rest[close + 7..];
    }
    out
}

pub fn watch() {
    let path = std::env::var("LOCALAPPDATA").map(|l| format!("{l}\\Microsoft\\Windows\\Notifications\\wpndatabase.db")).unwrap_or_default();
    let mut last: i64 = -1;
    loop {
        if let Ok(db) = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX) {
            let _ = db.busy_timeout(Duration::from_millis(500));
            let q = "select n.\"Order\", h.PrimaryId, n.Payload from Notification n join NotificationHandler h on h.RecordId = n.HandlerId where n.Type = 'toast' and n.\"Order\" > ?1 order by n.\"Order\"";
            if let Ok(mut st) = db.prepare(q) {
                let rows: Vec<(i64, String, Vec<u8>)> = st.query_map([last.max(0)], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Vec<u8>>(2).unwrap_or_default())))
                    .map(|it| it.flatten().collect()).unwrap_or_default();
                for (order, primary, payload) in rows {
                    // the first pass only finds where "now" is: old notifications are not news
                    if last >= 0 {
                        if let Some(app) = app_name(&primary) {
                            let t = texts(&String::from_utf8_lossy(&payload));
                            let mut n = NOTES.lock().unwrap();
                            n.push(json!({ "id": order, "app": app, "title": t.first(), "body": t.get(1..).map(|b| b.join(" · ")), "at": crate::now_ms() as u64 }));
                            let len = n.len();
                            if len > 20 { n.drain(..len - 20); }
                        }
                    }
                    last = last.max(order);
                }
                if last < 0 {
                    last = db.query_row("select coalesce(max(\"Order\"), 0) from Notification", [], |r| r.get(0)).unwrap_or(0);
                }
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// GET /api/jevil/notes?since=id
pub fn since(id: i64) -> Value {
    Value::Array(NOTES.lock().unwrap().iter().filter(|n| n["id"].as_i64().is_some_and(|x| x > id)).cloned().collect())
}