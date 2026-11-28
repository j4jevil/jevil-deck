// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Antigravity (Gemini): its CLI keeps every prompt in ~/.gemini/antigravity-cli/history.jsonl. Antigravity does not
//! store its quota on disk, so this is activity only: prompts today and when it was last used.

use super::{Found, home, mtime, tail};
use serde_json::{Value, json};
use std::sync::Mutex;

static CACHE: Mutex<Option<(u128, u128, Value)>> = Mutex::new(None);

pub(super) fn scan(f: &mut Found) {
    let file = home().join(".gemini").join("antigravity-cli").join("history.jsonl");
    let Some(at) = mtime(&file) else { return };
    let since = super::midnight_ms();
    let mut c = CACHE.lock().unwrap();
    if c.as_ref().is_none_or(|(a, s, _)| *a != at || *s != since) {
        let text = tail(&file, 512 * 1024).unwrap_or_default();
        let times: Vec<u64> = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["type"] != "slash_command").filter_map(|v| v["timestamp"].as_u64()).collect();
        let today = times.iter().filter(|&&t| t as u128 >= since).count();
        let last = times.iter().max().copied();
        *c = Some((at, since, json!({
            "id": "antigravity", "name": "Antigravity", "plan": "activity", "limits": [], "updatedAt": last,
            "extra": format!("{today} prompt{} today", if today == 1 { "" } else { "s" }),
        })));
    }
    f.providers.push(c.as_ref().unwrap().2.clone());
}