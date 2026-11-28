// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! What the deck should hear about while nobody is at the PC: a Claude Code session that finished a long turn, and a
//! long build or render that ended. `seq()` rises with every alert (and every held approval request), so the console's
//! existing 2 s presence poll can wake a sleeping screen without a poll of its own.

use serde_json::{Value, json};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);
/// Finished Claude turns and jobs, newest last; kept 15 minutes.
static DONE: Mutex<Vec<Value>> = Mutex::new(Vec::new());
const KEEP_MS: u128 = 15 * 60_000;
/// A Claude turn shorter than this isn't worth an alert.
pub const LONG_TURN_MS: u128 = 60_000;
/// Exe stems of long-running jobs worth watching, and the name the deck shows.
const JOBS: [(&str, &str); 9] = [("cargo", "cargo"), ("rustc", "cargo"), ("ffmpeg", "ffmpeg"), ("msbuild", "MSBuild"),
    ("dotnet", "dotnet"), ("blender", "Blender render"), ("handbrakecli", "HandBrake"), ("7z", "7-Zip"), ("robocopy", "robocopy")];
/// A job shorter than this ends quietly.
const LONG_JOB_MS: u128 = 45_000;

pub fn bump() { SEQ.fetch_add(1, Ordering::Relaxed); }
pub fn seq() -> u64 { SEQ.load(Ordering::Relaxed) }

fn push(v: Value) {
    let now = crate::now_ms();
    let mut d = DONE.lock().unwrap();
    d.retain(|x| now - (x["at"].as_u64().unwrap_or(0) as u128) < KEEP_MS);
    d.push(v);
    bump();
}

/// A Claude Code session went from busy to idle after `took_ms`.
pub fn claude_done(id: &str, name: &str, took_ms: u128, transcript: Option<&Path>) {
    let summary = transcript.and_then(last_reply).unwrap_or_default();
    push(json!({ "kind": "claude", "id": format!("c{}", crate::now_ms()), "session": id, "name": name,
        "tookSec": (took_ms / 1000) as u64, "summary": summary, "at": crate::now_ms() as u64 }));
}

/// The opening of the last assistant text in a transcript: what Claude said when it stopped.
fn last_reply(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024))).ok()?;
    let mut raw = Vec::new();
    f.read_to_end(&mut raw).ok()?;
    let tail = String::from_utf8_lossy(&raw);
    tail.lines().rev().filter(|l| l.contains("\"assistant\"")).find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        let text = v["message"]["content"].as_array()?.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join(" ");
        let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!one.is_empty()).then(|| one.chars().take(220).collect())
    })
}

/// Every 3 s: which watched jobs are running, how long, and an alert when a long one ends.
pub fn watch_jobs() {
    let mut started: Vec<(&'static str, u128)> = Vec::new();
    loop {
        let now = crate::now_ms();
        let names = crate::procs::running_stems();
        let live: Vec<&'static str> = JOBS.iter().filter(|(stem, _)| names.contains(*stem)).map(|(_, n)| *n).collect();
        for n in &live { if !started.iter().any(|(s, _)| s == n) { started.push((n, now)); } }
        started.retain(|(n, at)| {
            if live.contains(n) { return true; }
            if now - at >= LONG_JOB_MS { push(json!({ "kind": "job", "id": format!("j{now}"), "name": n, "tookSec": ((now - at) / 1000) as u64, "at": now as u64 })); }
            false
        });
        *RUNNING.lock().unwrap() = started.iter().filter(|(_, at)| now - at >= 10_000).map(|(n, at)| json!({ "name": n, "sinceSec": ((now - at) / 1000) as u64 })).collect();
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
}

static RUNNING: Mutex<Vec<Value>> = Mutex::new(Vec::new());

/// GET /api/jevil/alerts: finished turns and jobs (last 15 min) and the jobs running now.
pub fn list() -> Value {
    let now = crate::now_ms();
    let d = DONE.lock().unwrap();
    let recent: Vec<&Value> = d.iter().filter(|x| now - (x["at"].as_u64().unwrap_or(0) as u128) < KEEP_MS).collect();
    json!({ "seq": seq(), "done": recent, "jobs": *RUNNING.lock().unwrap() })
}