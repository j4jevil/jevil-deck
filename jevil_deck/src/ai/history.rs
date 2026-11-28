// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Usage history: a small daily ledger (bin/ai_history.json) built once from everything on disk (Claude Code
//! transcripts since they began, Codex rollouts, Antigravity prompts) and topped up every minute. One entry per local
//! day and tool: tokens, cache reads, messages, sessions, ≈ API cost, by model and by project; daily peak of each limit.

use super::home;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default, Clone, Copy)]
struct Tok { input: u64, output: u64, cache_write: u64, cache_read: u64, cost: f64, msgs: u64 }

#[derive(Default)]
struct Day { tok: Tok, models: HashMap<String, u64>, projects: HashMap<String, u64>, sessions: HashSet<String>, by_session: HashMap<String, u64> }

#[derive(Default)]
struct Ledger {
    /// day -> tool -> totals
    days: BTreeMap<String, BTreeMap<String, Day>>,
    /// transcript -> (bytes read, last message ids seen, so a usage line split across two reads is counted once)
    files: HashMap<String, (u64, VecDeque<String>)>,
    /// day -> "provider/label" -> highest percent seen that day
    peaks: BTreeMap<String, BTreeMap<String, f64>>,
    /// Codex rollout -> (size when read, model, day -> (fresh input, output, cache reads)); rollouts grow in place, so
    /// a changed one is read again whole and its share replaced
    codex: HashMap<String, (u64, String, BTreeMap<String, (u64, u64, u64)>)>,
    /// ai_providers.json session file -> (size when read, tool, day it last changed, input, output): its running total
    custom: HashMap<String, (u64, String, String, u64, u64)>,
    /// Claude session id -> its name (/rename beats the automatic title)
    titles: HashMap<String, (bool, String)>,
    ready: bool,
}

static LEDGER: Mutex<Option<Ledger>> = Mutex::new(None);

/// $ per million tokens (input, output, cache read) at Anthropic API rates; cache writes are 1.25x input (2x for 1 h).
fn price(model: &str) -> Option<(f64, f64, f64)> {
    let m = model.trim_start_matches("claude-");
    Some(match () {
        _ if m.starts_with("fable-5-2") || m.starts_with("mythos-5-2") => (8.0, 40.0, 0.2),
        _ if m.starts_with("fable-5") || m.starts_with("mythos-5") => (10.0, 50.0, 1.0),
        _ if m.starts_with("opus-5-5") => (4.0, 20.0, 0.2),
        _ if m.starts_with("opus-5") || m.starts_with("opus-4-8") || m.starts_with("opus-4-7") || m.starts_with("opus-4-6") || m.starts_with("opus-4-5") => (5.0, 25.0, 0.5),
        _ if m.starts_with("opus-4") => (15.0, 75.0, 1.5),
        _ if m.starts_with("sonnet-5-5") => (2.0, 10.0, 0.1),
        _ if m.starts_with("sonnet-5") => (2.0, 10.0, 0.2),
        _ if m.starts_with("sonnet-4") || m.starts_with("sonnet-3") => (3.0, 15.0, 0.3),
        _ if m.starts_with("haiku-5-5") => (0.1, 0.5, 0.01),
        _ if m.starts_with("haiku-4-5") => (1.0, 5.0, 0.1),
        _ => return None,
    })
}

/// "2026-11-27" for a unix-ms instant, in local time.
pub(super) fn day_of(ms: u128) -> String {
    let days = ((ms as i128 + super::local_offset_ms()).div_euclid(86_400_000)) as i64;
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn path() -> PathBuf { crate::config::dir().join("ai_history.json") }

fn load() -> Ledger {
    let mut l = Ledger::default();
    let Ok(v) = std::fs::read_to_string(path()).map_err(|_| ()).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|_| ())) else { return l };
    for (d, tools) in v["days"].as_object().into_iter().flatten() {
        for (t, x) in tools.as_object().into_iter().flatten() {
            let n = |k: &str| x[k].as_u64().unwrap_or(0);
            let map = |k: &str| x[k].as_object().map(|o| o.iter().map(|(a, b)| (a.clone(), b.as_u64().unwrap_or(0))).collect()).unwrap_or_default();
            l.days.entry(d.clone()).or_default().insert(t.clone(), Day {
                tok: Tok { input: n("in"), output: n("out"), cache_write: n("cw"), cache_read: n("cr"), cost: x["cost"].as_f64().unwrap_or(0.0), msgs: n("msgs") },
                models: map("models"), projects: map("projects"), by_session: map("bySession"),
                sessions: x["sessions"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect(),
            });
        }
    }
    for (f, x) in v["files"].as_object().into_iter().flatten() {
        let ids = x["ids"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect();
        l.files.insert(f.clone(), (x["off"].as_u64().unwrap_or(0), ids));
    }
    for (d, p) in v["peaks"].as_object().into_iter().flatten() {
        l.peaks.insert(d.clone(), p.as_object().into_iter().flatten().filter_map(|(k, x)| Some((k.clone(), x.as_f64()?))).collect());
    }
    for (f, x) in v["codex"].as_object().into_iter().flatten() {
        let days = x["days"].as_object().into_iter().flatten().filter_map(|(d, t)| Some((d.clone(), (t[0].as_u64()?, t[1].as_u64()?, t[2].as_u64()?)))).collect();
        l.codex.insert(f.clone(), (x["len"].as_u64().unwrap_or(0), x["model"].as_str().unwrap_or("codex").to_string(), days));
    }
    for (f, x) in v["custom"].as_object().into_iter().flatten() {
        if let (Some(n), Some(t), Some(d), Some(i), Some(o)) = (x[0].as_u64(), x[1].as_str(), x[2].as_str(), x[3].as_u64(), x[4].as_u64()) {
            l.custom.insert(f.clone(), (n, t.to_string(), d.to_string(), i, o));
        }
    }
    for (s, x) in v["titles"].as_object().into_iter().flatten() {
        if let (Some(c), Some(t)) = (x[0].as_bool(), x[1].as_str()) { l.titles.insert(s.clone(), (c, t.to_string())); }
    }
    l.ready = v["ready"].as_bool().unwrap_or(false);
    l
}

fn save(l: &Ledger) {
    let mut days = Map::new();
    for (d, tools) in &l.days {
        let mut o = Map::new();
        for (t, x) in tools {
            o.insert(t.clone(), json!({ "in": x.tok.input, "out": x.tok.output, "cw": x.tok.cache_write, "cr": x.tok.cache_read,
                "cost": (x.tok.cost * 10_000.0).round() / 10_000.0, "msgs": x.tok.msgs, "models": x.models, "projects": x.projects, "bySession": x.by_session,
                "sessions": x.sessions.iter().collect::<Vec<_>>() }));
        }
        days.insert(d.clone(), Value::Object(o));
    }
    let files: Map<String, Value> = l.files.iter().map(|(f, (off, ids))| (f.clone(), json!({ "off": off, "ids": ids }))).collect();
    let codex: Map<String, Value> = l.codex.iter().map(|(f, (n, m, d))| (f.clone(), json!({ "len": n, "model": m, "days": d }))).collect();
    let custom: Map<String, Value> = l.custom.iter().map(|(f, (n, t, d, i, o))| (f.clone(), json!([n, t, d, i, o]))).collect();
    let v = json!({ "version": 1, "ready": l.ready, "days": days, "files": files, "peaks": l.peaks, "codex": codex, "custom": custom, "titles": l.titles.iter().map(|(s, (c, t))| (s.clone(), json!([c, t]))).collect::<Map<_, _>>() });
    let tmp = path().with_extension("tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() { let _ = std::fs::rename(tmp, path()); }
}

/// Every transcript under ~/.claude/projects (subagent transcripts included).
fn transcripts(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() { transcripts(&p, out); } else if p.extension().is_some_and(|x| x == "jsonl") { out.push(p); }
    }
}

/// Reads what was added to one transcript since last time. Returns whether anything was counted.
fn ingest_claude(l: &mut Ledger, file: &Path, slow: bool) -> bool {
    let key = file.display().to_string();
    let len = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    let (off, mut ids) = l.files.remove(&key).unwrap_or_default();
    if len <= off { l.files.insert(key, (off.min(len), ids)); return false; }
    let Ok(mut f) = std::fs::File::open(file) else { l.files.insert(key, (off, ids)); return false };
    if f.seek(SeekFrom::Start(off)).is_err() { l.files.insert(key, (off, ids)); return false; }
    let mut r = BufReader::with_capacity(1 << 20, f);
    let mut pos = off;
    let mut line = Vec::new();
    let mut any = false;
    let mut since_pause = 0u64;
    loop {
        line.clear();
        let Ok(n) = r.read_until(b'\n', &mut line) else { break };
        if n == 0 || line.last() != Some(&b'\n') { break; } // a line still being written: next time
        pos += n as u64;
        since_pause += n as u64;
        if slow && since_pause > 8 << 20 { since_pause = 0; std::thread::sleep(Duration::from_millis(15)); }
        if line.windows(7).any(|w| w == b"-title\"") {
            if let Ok(v) = serde_json::from_slice::<Value>(&line) {
                let custom = v["type"] == "custom-title";
                let t = v[if custom { "customTitle" } else { "aiTitle" }].as_str().unwrap_or("").trim();
                if let (Some(s), false) = (v["sessionId"].as_str(), t.is_empty()) {
                    if custom || !l.titles.get(s).is_some_and(|x| x.0) { l.titles.insert(s.to_string(), (custom, t.to_string())); any = true; }
                }
            }
            continue;
        }
        if !line.windows(8).any(|w| w == b"\"usage\":") { continue; }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
        let m = &v["message"];
        let (Some(id), Some(u)) = (m["id"].as_str(), m["usage"].as_object()) else { continue };
        if ids.contains(&id.to_string()) { continue; }
        ids.push_back(id.to_string());
        if ids.len() > 64 { ids.pop_front(); }
        let Some(t) = v["timestamp"].as_str().and_then(crate::claude::chrono_ms) else { continue };
        let model = m["model"].as_str().unwrap_or("unknown");
        if model == "<synthetic>" { continue; }
        let g = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
        let cw1h = u.get("cache_creation").and_then(|c| c["ephemeral_1h_input_tokens"].as_u64()).unwrap_or(0);
        let (i, o, cw, cr) = (g("input_tokens"), g("output_tokens"), g("cache_creation_input_tokens"), g("cache_read_input_tokens"));
        let cost = price(model).map_or(0.0, |(pi, po, pr)| (i as f64 * pi + o as f64 * po + (cw - cw1h.min(cw)) as f64 * pi * 1.25 + cw1h.min(cw) as f64 * pi * 2.0 + cr as f64 * pr) / 1e6);
        let project = v["cwd"].as_str().map(|c| c.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(c).to_string()).unwrap_or_default();
        let day = l.days.entry(day_of(t as u128)).or_default().entry("claude".into()).or_default();
        day.tok.input += i; day.tok.output += o; day.tok.cache_write += cw; day.tok.cache_read += cr; day.tok.cost += cost; day.tok.msgs += 1;
        *day.models.entry(model.trim_start_matches("claude-").to_string()).or_default() += i + o + cw;
        if !project.is_empty() { *day.projects.entry(project).or_default() += i + o + cw; }
        if let Some(s) = v["sessionId"].as_str() { day.sessions.insert(s.to_string()); *day.by_session.entry(s.to_string()).or_default() += i + o + cw; }
        any = true;
    }
    l.files.insert(key, (pos, ids));
    any
}

/// Codex: each rollout's growth between token_count events, by local day.
fn ingest_codex(l: &mut Ledger) -> bool {
    let mut files = vec![];
    transcripts(&home().join(".codex").join("sessions"), &mut files);
    let mut changed = false;
    for f in files {
        let key = f.display().to_string();
        let len = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
        if l.codex.get(&key).is_some_and(|(n, _, _)| *n == len) { continue; }
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let mut prev = (0u64, 0u64, 0u64);
        let mut days: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
        let mut model = String::from("codex");
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let p = &v["payload"];
            if let Some(m) = p["model"].as_str() { model = m.to_string(); }
            if p["type"] != "token_count" { continue; }
            let u = &p["info"]["total_token_usage"];
            let (Some(i), Some(o)) = (u["input_tokens"].as_u64(), u["output_tokens"].as_u64()) else { continue };
            let c = u["cached_input_tokens"].as_u64().unwrap_or(0);
            let cur = (i.saturating_sub(c), o, c);
            if let Some(t) = v["timestamp"].as_str().and_then(crate::claude::chrono_ms) {
                let e = days.entry(day_of(t as u128)).or_default();
                e.0 += cur.0.saturating_sub(prev.0); e.1 += cur.1.saturating_sub(prev.1); e.2 += cur.2.saturating_sub(prev.2);
            }
            prev = cur;
        }
        l.codex.insert(key, (len, model, days));
        changed = true;
    }
    changed
}

/// ai_providers.json tools with a "tokens" mapping: every session file's latest running total, on the day it last changed.
fn ingest_custom(l: &mut Ledger) -> bool {
    let Ok(text) = std::fs::read_to_string(crate::config::dir().join("ai_providers.json")) else { return false };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&text) else { return false };
    let mut changed = false;
    for p in list {
        let (Some(id), Some(dir)) = (p["id"].as_str(), p["dir"].as_str()) else { continue };
        if p["enabled"] == false { continue; }
        let (Some(pi), Some(po)) = (p["tokens"]["input"].as_str(), p["tokens"]["output"].as_str()) else { continue };
        let ext = p["ext"].as_str().unwrap_or("jsonl");
        let dir = match dir.strip_prefix("~/").or_else(|| dir.strip_prefix("~\\")) { Some(r) => home().join(r), None => PathBuf::from(dir) };
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for f in rd.flatten().map(|e| e.path()).filter(|q| q.extension().is_some_and(|x| x == ext)) {
            let key = f.display().to_string();
            let len = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
            if l.custom.get(&key).is_some_and(|x| x.0 == len) { continue; }
            let text = super::tail(&f, 256 * 1024).unwrap_or_default();
            let docs: Vec<Value> = if ext == "json" { serde_json::from_str(&text).into_iter().collect() } else { text.lines().rev().filter_map(|x| serde_json::from_str(x).ok()).collect() };
            let tok = |ptr: &str| docs.iter().find_map(|d| d.pointer(ptr)?.as_u64()).unwrap_or(0);
            let day = day_of(super::mtime(&f).unwrap_or(0));
            l.custom.insert(key, (len, id.to_string(), day, tok(pi), tok(po)));
            changed = true;
        }
    }
    changed
}

/// Antigravity prompts per day (activity only).
fn antigravity_days() -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(home().join(".gemini").join("antigravity-cli").join("history.jsonl")) else { return out };
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if v["type"] == "slash_command" { continue; }
        if let Some(t) = v["timestamp"].as_u64() { *out.entry(day_of(t as u128)).or_default() += 1; }
    }
    out
}

pub fn watch() {
    let mut l = load();
    let first = !l.ready;
    loop {
        let mut files = vec![];
        transcripts(&home().join(".claude").join("projects"), &mut files);
        let mut changed = false;
        let slow = first && !l.ready;
        for f in &files { changed |= ingest_claude(&mut l, f, slow); }
        changed |= ingest_codex(&mut l);
        changed |= ingest_custom(&mut l);
        // hook tools: today's totals as the hub holds them
        let today = day_of(crate::now_ms());
        for t in super::generic::today() {
            let Some(tool) = t["tool"].as_str() else { continue };
            let day = l.days.entry(today.clone()).or_default().entry(tool.to_string()).or_default();
            day.tok.input = t["input"].as_u64().unwrap_or(0); day.tok.output = t["output"].as_u64().unwrap_or(0); day.tok.cache_read = t["cacheRead"].as_u64().unwrap_or(0);
            changed = true;
        }
        for p in super::quotas(crate::claude::claude_provider())["providers"].as_array().into_iter().flatten() {
            if p["updatedAt"].as_u64().is_some_and(|u| crate::now_ms().saturating_sub(u as u128) > 3_600_000) { continue; }
            for lim in p["limits"].as_array().into_iter().flatten() {
                let (Some(pct), Some(label)) = (lim["percent"].as_f64(), lim["label"].as_str()) else { continue };
                let e = l.peaks.entry(today.clone()).or_default().entry(format!("{}/{label}", p["name"].as_str().unwrap_or("?"))).or_insert(0.0);
                if pct > *e { *e = pct; changed = true; }
            }
        }
        if !l.ready { l.ready = true; changed = true; }
        if changed { save(&l); }
        *LEDGER.lock().unwrap() = Some(std::mem::take(&mut l));
        std::thread::sleep(Duration::from_secs(60));
        l = LEDGER.lock().unwrap().take().unwrap_or_default();
    }
}

/// GET /api/jevil/history?range=month|6m|all
pub fn report(range: &str) -> Value {
    let g = LEDGER.lock().unwrap();
    let Some(l) = g.as_ref() else { return json!({ "ready": false }) };
    let today = day_of(crate::now_ms());
    let month = &today[..7];
    let ag = antigravity_days();
    // range start and bucket size
    let (from, by_month) = match range {
        "6m" => { let (y, m) = (today[..4].parse::<i32>().unwrap_or(2026), today[5..7].parse::<i32>().unwrap_or(1)); let k = y * 12 + m - 1 - 5; (format!("{:04}-{:02}-01", k / 12, k % 12 + 1), true) }
        "all" => (String::from("0000"), true),
        _ => (format!("{month}-01"), false),
    };
    let mut buckets: BTreeMap<String, BTreeMap<String, (u64, u64, f64)>> = BTreeMap::new();
    let mut models: HashMap<String, u64> = HashMap::new();
    let mut projects: HashMap<String, u64> = HashMap::new();
    let mut by_title: HashMap<String, u64> = HashMap::new();
    let mut tools: BTreeMap<String, (u64, u64, f64, u64, usize)> = BTreeMap::new();
    let mut active: BTreeMap<String, u64> = BTreeMap::new();
    // Codex shares folded in as one more tool per day
    let mut codex_days: BTreeMap<String, Day> = BTreeMap::new();
    for (key, (_, model, days)) in &l.codex {
        for (d, (i, o, c)) in days {
            let x = codex_days.entry(d.clone()).or_default();
            x.tok.input += i; x.tok.output += o; x.tok.cache_read += c; x.tok.msgs += 1;
            *x.models.entry(model.clone()).or_default() += i + o;
            x.sessions.insert(key.clone());
        }
    }
    let mut custom_days: BTreeMap<(String, String), Day> = BTreeMap::new();
    for (key, (_, t, d, i, o)) in &l.custom {
        let x = custom_days.entry((d.clone(), t.clone())).or_default();
        x.tok.input += i; x.tok.output += o; x.tok.msgs += 1; x.sessions.insert(key.clone());
    }
    let mut merged: BTreeMap<String, Vec<(String, &Day)>> = BTreeMap::new();
    for ((d, t), x) in &custom_days { if *d >= from { merged.entry(d.clone()).or_default().push((t.clone(), x)); } }
    for (d, ts) in l.days.range(from.clone()..) { for (t, x) in ts { merged.entry(d.clone()).or_default().push((t.clone(), x)); } }
    for (d, x) in codex_days.range(from.clone()..) { merged.entry(d.clone()).or_default().push(("codex".into(), x)); }
    for (d, ts) in &merged {
        let b = if by_month { d[..7].to_string() } else { d.clone() };
        for (t, x) in ts.iter().map(|(t, x)| (t, *x)) {
            let tokens = x.tok.input + x.tok.output + x.tok.cache_write;
            let e = buckets.entry(b.clone()).or_default().entry(t.clone()).or_default();
            e.0 += tokens; e.1 += x.tok.cache_read; e.2 += x.tok.cost;
            let s = tools.entry(t.clone()).or_default();
            s.0 += tokens; s.1 += x.tok.cache_read; s.2 += x.tok.cost; s.3 += x.tok.msgs; s.4 += x.sessions.len();
            for (m, n) in &x.models { *models.entry(m.clone()).or_default() += n; }
            for (p, n) in &x.projects { *projects.entry(p.clone()).or_default() += n; }
            for (s, n) in &x.by_session {
                let name = l.titles.get(s).map_or_else(|| String::from("Untitled sessions"), |t| t.1.clone());
                *by_title.entry(name).or_default() += n;
            }
            *active.entry(d.clone()).or_default() += tokens;
        }
    }
    let prompts: u64 = ag.range(from.clone()..).map(|(_, n)| n).sum();
    let mut prompt_buckets: BTreeMap<String, u64> = BTreeMap::new();
    for (d, n) in ag.range(from.clone()..) { *prompt_buckets.entry(if by_month { d[..7].to_string() } else { d.clone() }).or_default() += n; }
    let top = |m: HashMap<String, u64>| { let mut v: Vec<_> = m.into_iter().collect(); v.sort_by(|a, b| b.1.cmp(&a.1)); v.into_iter().take(6).map(|(k, n)| json!({ "name": k, "tokens": n })).collect::<Vec<_>>() };
    let busiest = active.iter().max_by_key(|(_, n)| **n).map(|(d, n)| json!({ "day": d, "tokens": n }));
    // longest run of consecutive active days, and the current one
    let mut longest = 0; let mut run = 0; let mut last: Option<i64> = None;
    let num = |d: &str| { let y: i64 = d[..4].parse().unwrap_or(0); let m: i64 = d[5..7].parse().unwrap_or(0); let dd: i64 = d[8..10].parse().unwrap_or(0); y * 372 + m * 31 + dd };
    for d in active.keys() { let n = num(d); run = if last.is_some_and(|p| n - p == 1 || (n - p > 1 && n - p <= 4 && d.ends_with("-01"))) { run + 1 } else { 1 }; longest = longest.max(run); last = Some(n); }
    let first_day = l.days.keys().next().cloned().into_iter().chain(codex_days.keys().next().cloned()).min();
    let peaks: Map<String, Value> = l.peaks.range(from..).map(|(d, p)| (d.clone(), json!(p))).collect();
    json!({
        "ready": l.ready, "range": range, "byMonth": by_month, "firstDay": first_day, "today": today,
        "buckets": buckets.iter().map(|(b, ts)| json!({ "key": b, "tools": ts.iter().map(|(t, x)| (t.clone(), json!({ "tokens": x.0, "cacheRead": x.1, "cost": x.2 }))).collect::<Map<_, _>>() })).collect::<Vec<_>>(),
        "tools": tools.iter().map(|(t, x)| json!({ "tool": t, "tokens": x.0, "cacheRead": x.1, "cost": x.2, "messages": x.3, "sessions": x.4 })).collect::<Vec<_>>(),
        "antigravityPrompts": prompts, "promptBuckets": prompt_buckets,
        "models": top(models), "projects": top(projects), "sessionsByTitle": top(by_title),
        "activeDays": active.len(), "busiest": busiest, "longestStreak": longest, "limitPeaks": peaks,
    })
}