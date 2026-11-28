// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! What the deck is showing, for anyone on this PC (a status line, a script, an agent checking its work):
//! the panel reports its page and theme, the console app its screen state; GET /api/deck returns both with
//! how long ago the deck was last heard from. Nothing here is needed for the deck to work.

use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Mutex;

/// The deck counts as online when it reported within this long (the panel reports every 30 s).
const ONLINE_MS: u128 = 90_000;
const KEYS: [&str; 5] = ["page", "pageTitle", "theme", "display", "sheet"];

static LAST: Mutex<(Option<Map<String, Value>>, u128)> = Mutex::new((None, 0));

/// POST /api/deck/report?page=..&display=..: only the known keys, each at most 80 characters.
pub fn report(query: &HashMap<String, String>) {
    let mut last = LAST.lock().unwrap();
    for k in KEYS {
        if let Some(v) = query.get(k) { last.0.get_or_insert_with(Map::new).insert(k.into(), json!(v.chars().take(80).collect::<String>())); }
    }
    last.1 = crate::now_ms();
}

/// GET /api/deck
pub fn get() -> Value {
    let (map, at) = LAST.lock().unwrap().clone();
    let ago = crate::now_ms().saturating_sub(at);
    let mut v = Value::Object(map.unwrap_or_default());
    v["online"] = json!(at > 0 && ago < ONLINE_MS);
    v["seenAgoMs"] = if at > 0 { json!(ago as u64) } else { Value::Null };
    v["watching"] = crate::view::status()["captures"].clone();
    v["questions"] = json!(crate::asks::list()["items"].as_array().map_or(0, Vec::len));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_keeps_known_keys_only_and_marks_online() {
        let q: HashMap<String, String> = [("page", "ai"), ("evil", "x"), ("display", &*"y".repeat(200))]
            .into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        report(&q);
        let d = get();
        assert_eq!(d["page"], "ai");
        assert!(d.get("evil").is_none());
        assert_eq!(d["display"].as_str().unwrap().len(), 80);
        assert_eq!(d["online"], true);
    }
}