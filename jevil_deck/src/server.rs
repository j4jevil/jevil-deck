// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Minimal HTTP/SSE server speaking Jevil Deck's protocol: plain on 127.0.0.1 for this PC, TLS + token on the LAN for the gadget.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Condvar, Mutex};

/// Latest serialized state event plus a generation counter that wakes stream clients.
#[derive(Default)]
pub struct Feed {
    state: Mutex<(u64, String)>,
    changed: Condvar,
}

impl Feed {
    pub fn publish(&self, body: String) {
        let mut s = self.state.lock().expect("feed lock");
        s.0 += 1;
        s.1 = body;
        self.changed.notify_all();
    }

    fn next_after(&self, seen: u64) -> (u64, String) {
        let mut s = self.state.lock().expect("feed lock");
        while s.0 == seen {
            s = self.changed.wait(s).expect("feed lock");
        }
        s.clone()
    }
}

/// This PC only: plain HTTP, no token.
pub fn serve(addr: &str, feed: Arc<Feed>) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr)?;
    for conn in listener.incoming().flatten() {
        let feed = Arc::clone(&feed);
        std::thread::spawn(move || {
            let _ = handle(conn, &feed, None);
        });
    }
    Ok(())
}

/// The LAN: TLS with jevil_deck's own certificate, and every request must carry the pairing token.
pub fn serve_lan(addr: &str, feed: Arc<Feed>, tls: Arc<rustls::ServerConfig>, token: Arc<str>) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr)?;
    for tcp in listener.incoming().flatten() {
        let (feed, tls, token) = (Arc::clone(&feed), Arc::clone(&tls), Arc::clone(&token));
        std::thread::spawn(move || {
            let _ = tcp.set_nodelay(true);
            // a phone that vanished (Wi-Fi switch, sleep) must not hold its connection, and the mic slot, forever
            let _ = tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let Ok(session) = rustls::ServerConnection::new(tls) else { return };
            let _ = handle(rustls::StreamOwned::new(session, tcp), &feed, Some(&token));
        });
    }
    Ok(())
}

/// Equal-time comparison, so the token can't be guessed byte by byte from response timing.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn handle<S: Read + Write + Send>(stream: S, feed: &Feed, token: Option<&str>) -> std::io::Result<()> {
    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut line)?;
    let target = line.split_whitespace().nth(1).unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = path.to_string();
    let query = parse_query(query);
    let mut presented = String::new();
    let mut length = 0usize;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("x-jevil-token") {
                presented = v.trim().to_string();
            } else if k.trim().eq_ignore_ascii_case("content-length") {
                length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    // a request body (only POST /api/config sends one; 1 MB at most)
    let mut body = vec![0u8; length.min(1 << 20)];
    reader.read_exact(&mut body)?;
    let conn = reader.get_mut();
    if let Some(t) = token {
        if !same(&presented, t) {
            return conn.write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        }
    }
    let path = path.strip_prefix("/agent").filter(|p| p.starts_with("/api/")).map(str::to_string).unwrap_or(path);
    match path.as_str() {
        "/api/stream" => {
            conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store\r\nx-accel-buffering: no\r\nconnection: keep-alive\r\n\r\n")?;
            let mut seen = 0;
            loop {
                let (generation, body) = feed.next_after(seen);
                seen = generation;
                conn.write_all(format!("event: state\ndata: {body}\n\n").as_bytes())?;
                conn.flush()?;
            }
        }
        "/api/state" => {
            let body = feed.state.lock().expect("feed lock").1.clone();
            respond(conn, "application/json; charset=utf-8", body.as_bytes())
        }
        "/api/controls/state" => {
            com_init();
            respond(conn, "application/json; charset=utf-8", crate::deck::state(crate::now_ms() as i64).as_bytes())
        }
        p if p.starts_with("/api/controls/command/") => {
            com_init();
            let kind = &p["/api/controls/command/".len()..];
            respond(conn, "application/json; charset=utf-8", crate::deck::command(kind, &query).as_bytes())
        }
        "/api/volume" => {
            com_init();
            let level = query.get("level").and_then(|v| v.parse().ok());
            let op = query.get("op").map(String::as_str).unwrap_or("");
            let media = crate::media::Media::new();
            if level.is_none() && op.is_empty() {
                return respond(conn, "application/json; charset=utf-8", media.audio().to_string().as_bytes());
            }
            match media.set_volume(level, op) {
                Some(a) => respond(conn, "application/json; charset=utf-8", a.to_string().as_bytes()),
                None => bad_request(conn),
            }
        }
        p if p.starts_with("/api/media/") => {
            com_init();
            let ms = query.get("ms").and_then(|v| v.parse().ok());
            match crate::media::Media::new().control(&p["/api/media/".len()..], ms, crate::now_ms() as i64) {
                Some(r) => respond(conn, "application/json; charset=utf-8", r.to_string().as_bytes()),
                None => bad_request(conn),
            }
        }
        // features cut from Jevil Deck (AI quotas, sessions, calendar, approvals, push): empty answers keep the panel quiet
        "/api/approvals" => respond(conn, JSON, crate::asks::list().to_string().as_bytes()),
        p if p.starts_with("/api/approvals/") => {
            let id = &p["/api/approvals/".len()..];
            let ok = query.get("decision").is_some_and(|d| d == "answer") && crate::asks::answer(id, query.get("value").map_or("", String::as_str));
            if ok { respond(conn, JSON, b"{\"ok\":true}") } else { respond_status(conn, 409, JSON, b"{\"ok\":false}") }
        }
        // a blocking question from a script or agent on this PC (jevil_deck.exe ask)
        "/api/ask" if token.is_none() => {
            let answer = crate::asks::request(&String::from_utf8_lossy(&body));
            respond(conn, JSON, serde_json::json!({ "answer": answer }).to_string().as_bytes())
        }
        "/api/deck/report" => { crate::deck_status::report(&query); respond(conn, JSON, b"{}") }
        "/api/deck" => respond(conn, JSON, crate::deck_status::get().to_string().as_bytes()),
        "/api/calendar" => respond(conn, "application/json; charset=utf-8", br#"{"events":[]}"#),
        "/api/push" => respond(conn, "application/json; charset=utf-8", br#"{"version":0,"items":{}}"#),
        "/api/art" => {
            com_init();
            match crate::media::Media::new().art() {
                Some((mime, bytes)) => respond(conn, &mime, &bytes),
                None => not_found(conn),
            }
        }
        "/api/phone-mic/gain" => {
            if let Some(db) = query.get("db").and_then(|v| v.parse::<i32>().ok()) {
                crate::mic::set_gain(db);
            }
            respond(conn, JSON, serde_json::json!({ "mic": crate::mic::block() }).to_string().as_bytes())
        }
        "/api/phone-mic/mute" => {
            if let Some(m) = query.get("muted").and_then(|v| v.parse::<bool>().ok()) {
                crate::mic::MUTED.store(m, std::sync::atomic::Ordering::SeqCst);
            }
            // a gesture toggles on the PC, so the phone's copy of the state (polled every 2 s) can't be stale
            if query.contains_key("toggle") {
                crate::mic::MUTED.fetch_xor(true, std::sync::atomic::Ordering::SeqCst);
            }
            respond(conn, "application/json; charset=utf-8", serde_json::json!({ "mic": crate::mic::block() }).to_string().as_bytes())
        }
        "/api/apps" => { com_init(); respond(conn, JSON, crate::apps::list().as_bytes()) }
        "/api/apps/icon" => {
            com_init();
            match crate::apps::icon(query.get("id").map_or("", String::as_str)) {
                Some(png) => respond(conn, "image/png", &png),
                None => not_found(conn),
            }
        }
        "/api/apps/open" => {
            com_init();
            match crate::apps::open(query.get("id").map_or("", String::as_str)) {
                Ok(()) => respond(conn, JSON, br#"{"ok":true}"#),
                Err(e) => respond_status(conn, 400, JSON, serde_json::json!({ "error": e }).to_string().as_bytes()),
            }
        }
        "/api/procs" => respond(conn, JSON, crate::procs::list(query.get("top").and_then(|v| v.parse().ok()).unwrap_or(40)).as_bytes()),
        "/api/procs/detail" => respond(conn, JSON, crate::procs::detail(query.get("name").map_or("", String::as_str)).as_bytes()),
        "/api/procs/icon" => {
            com_init();
            match crate::procs::icon(query.get("name").map_or("", String::as_str)) {
                Some(png) => respond(conn, "image/png", &png),
                None => not_found(conn),
            }
        }
        "/api/procs/kill" => {
            let (status, body) = crate::procs::kill(query.get("name").map(String::as_str), query.get("pid").and_then(|v| v.parse().ok()));
            respond_status(conn, status, JSON, body.as_bytes())
        }
        "/api/jevil/output" => {
            crate::router::set_output(query.get("to").map_or("auto", String::as_str));
            respond(conn, JSON, br#"{"ok":true}"#)
        }
        "/api/jevil/key" => match crate::keys::press(query.get("k").map_or("", String::as_str)) {
            true => respond(conn, JSON, br#"{"ok":true}"#),
            false => bad_request(conn),
        },
        // debug, this PC only: /api/jevil/context?set=game&secs=60
        "/api/jevil/context" if token.is_none() => {
            crate::context::force(query.get("set").map_or("idle", String::as_str), query.get("secs").and_then(|v| v.parse().ok()).unwrap_or(60));
            respond(conn, JSON, br#"{"ok":true}"#)
        }
        "/api/rules/pause" => {
            let mins: u128 = query.get("minutes").and_then(|v| v.parse().ok()).unwrap_or(60);
            let until = (mins > 0).then(|| crate::now_ms() + mins * 60_000);
            *crate::RULES_PAUSED.lock().expect("pause") = until;
            respond(conn, JSON, serde_json::json!({ "pausedUntil": until }).to_string().as_bytes())
        }
        "/api/config" if !body.is_empty() => match crate::config::save(&String::from_utf8_lossy(&body)) {
            Ok(()) => respond(conn, JSON, serde_json::json!({ "ok": true, "version": crate::config::version() }).to_string().as_bytes()),
            Err(e) => respond_status(conn, 400, JSON, serde_json::json!({ "ok": false, "error": e }).to_string().as_bytes()),
        },
        "/api/claude/event" => {
            crate::claude::event(&String::from_utf8_lossy(&body));
            respond(conn, JSON, b"{}")
        }
        "/api/claude/connect" if query.contains_key("on") => match crate::claude::connect(query.get("on").is_some_and(|v| v == "1")) {
            Ok(()) => respond(conn, JSON, serde_json::json!({ "ok": true, "connected": crate::claude::connected() }).to_string().as_bytes()),
            Err(e) => respond_status(conn, 500, JSON, serde_json::json!({ "ok": false, "error": e }).to_string().as_bytes()),
        },
        "/api/claude/connect" => respond(conn, JSON, serde_json::json!({ "connected": crate::claude::connected() }).to_string().as_bytes()),
        "/api/ai/event" => { crate::ai::event(&String::from_utf8_lossy(&body)); respond(conn, JSON, b"{}") }
        "/api/jevil/type" => {
            let ok = match query.get("k") {
                Some(k) => crate::keys::chord(k),
                None => crate::keys::type_text(query.get("back").and_then(|b| b.parse().ok()).unwrap_or(0), query.get("t").map_or("", String::as_str)),
            };
            respond(conn, JSON, if ok { b"{\"ok\":true}" } else { b"{\"ok\":false}" })
        }
        // the phone has no internet: the forecast comes through the PC (Open-Meteo only)
        "/api/proxy" => match query.get("url").filter(|u| u.starts_with("https://api.open-meteo.com/") || u.starts_with("https://geocoding-api.open-meteo.com/")) {
            Some(u) => match fetch_text(u) {
                Some(body) => respond(conn, JSON, body.as_bytes()),
                None => conn.write_all(b"HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"),
            },
            None => conn.write_all(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"),
        },
        "/api/claude/permission" if token.is_none() => { let d = crate::approvals::request(&String::from_utf8_lossy(&body)); respond(conn, "text/plain", d.as_bytes()) }
        "/api/claude/decide" => {
            let ok = crate::approvals::decide(query.get("id").and_then(|v| v.parse().ok()).unwrap_or(0), query.get("d").map_or("", String::as_str));
            respond(conn, JSON, if ok { b"{\"ok\":true}" } else { b"{\"ok\":false}" })
        }
        "/api/jevil/hold" => {
            let ok = crate::keys::hold(query.get("k").map_or("", String::as_str), query.get("down").is_some_and(|d| d == "1"));
            respond(conn, JSON, if ok { b"{\"ok\":true}" } else { b"{\"ok\":false}" })
        }
        "/api/jevil/alerts" => respond(conn, JSON, crate::alerts::list().to_string().as_bytes()),
        "/api/view/status" => respond(conn, JSON, crate::view::status().to_string().as_bytes()),
        "/api/view/sources" => respond(conn, JSON, crate::view::sources().to_string().as_bytes()),
        "/api/view/frame" => {
            com_init();
            let src = query.get("src").map(String::as_str).unwrap_or("");
            let after = query.get("after").and_then(|v| v.parse().ok()).unwrap_or(0);
            match crate::view::frame(src, after) {
                Ok(Some((seq, jpeg))) => {
                    write!(conn, "HTTP/1.1 200 OK\r\ncontent-type: image/jpeg\r\ncache-control: no-store\r\nx-seq: {seq}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", jpeg.len())?;
                    conn.write_all(&jpeg)?;
                    conn.flush()
                }
                Ok(None) => conn.write_all(b"HTTP/1.1 204 No Content\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"),
                Err(e) => respond_status(conn, 409, JSON, serde_json::json!({ "error": e.text, "code": e.code }).to_string().as_bytes()),
            }
        }
        "/api/jevil/windows" => respond(conn, JSON, crate::wins::list().to_string().as_bytes()),
        "/api/jevil/focus" => {
            let ok = crate::wins::focus(query.get("hwnd").and_then(|v| v.parse().ok()).unwrap_or(0));
            respond(conn, JSON, if ok { b"{\"ok\":true}" } else { b"{\"ok\":false}" })
        }
        "/api/jevil/clip" => match query.get("t") {
            Some(t) => respond(conn, JSON, if crate::clip::set(t) { b"{\"ok\":true}" } else { b"{\"ok\":false}" }),
            None => respond(conn, JSON, serde_json::json!({ "text": crate::clip::get() }).to_string().as_bytes()),
        },
        "/api/jevil/notes" => respond(conn, JSON, crate::notes::since(query.get("since").and_then(|v| v.parse().ok()).unwrap_or(0)).to_string().as_bytes()),
        "/api/jevil/history" => respond(conn, JSON, crate::ai::history(query.get("range").map_or("month", String::as_str)).to_string().as_bytes()),
        "/api/jevil/ai" => respond(conn, JSON, crate::ai::local().to_string().as_bytes()),
        "/api/jevil/gpu" => respond(conn, JSON, crate::gpu_mem::list().to_string().as_bytes()),
        "/api/work" => respond(conn, JSON, crate::claude::work().to_string().as_bytes()),
        "/api/quotas" => respond(conn, JSON, crate::claude::quotas().to_string().as_bytes()),
        "/api/jevil/pc" => match query.get("do").map(String::as_str) {
            Some("lock") => respond(conn, JSON, serde_json::json!({ "ok": crate::keys::lock_pc() }).to_string().as_bytes()),
            Some("monitorOff") => respond(conn, JSON, serde_json::json!({ "ok": crate::keys::monitor_off() }).to_string().as_bytes()),
            _ => bad_request(conn),
        },
        "/api/config" => respond(conn, "application/json; charset=utf-8", crate::config::body().as_bytes()),
        "/panel" => conn.write_all(b"HTTP/1.1 301 Moved Permanently\r\nlocation: /panel/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"),
        p if p.starts_with("/panel/") => match panel_file(&p["/panel/".len()..]) {
            Some((kind, bytes)) => respond(conn, kind, &bytes),
            None => not_found(conn),
        },
        _ => not_found(conn),
    }
}

const JSON: &str = "application/json; charset=utf-8";

fn respond(conn: &mut impl Write, kind: &str, body: &[u8]) -> std::io::Result<()> {
    respond_status(conn, 200, kind, body)
}

fn respond_status(conn: &mut impl Write, status: u16, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match status { 200 => "OK", 400 => "Bad Request", 409 => "Conflict", _ => "Error" };
    write!(conn, "HTTP/1.1 {status} {reason}\r\ncontent-type: {kind}\r\ncache-control: no-store\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len())?;
    conn.write_all(body)?;
    conn.flush()
}

fn not_found(conn: &mut impl Write) -> std::io::Result<()> {
    conn.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
}

/// The panel's files from www/ (index.html, *.js, *.css, widgets/*.js); anything else is refused.
fn panel_file(name: &str) -> Option<(&'static str, Vec<u8>)> {
    let name = if name.is_empty() { "index.html" } else { name };
    let (sub, file) = name.split_once('/').map_or(("", name), |(d, f)| (d, f));
    let safe = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    if !(sub.is_empty() || sub == "widgets") || !safe(file) {
        return None;
    }
    let kind = match file.rsplit('.').next()? {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        _ => return None,
    };
    std::fs::read(crate::config::dir().join("www").join(name)).ok().map(|b| (kind, b))
}

fn com_init() {
    // SAFETY: idempotent per thread; MTA matches the rest of the process.
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
}

fn parse_query(q: &str) -> std::collections::HashMap<String, String> {
    q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (decode(k), decode(v))).collect()
}

/// URL decoding for query values (%XX and '+').
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    Ok(v) => { out.push(v); i += 2; }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn bad_request(conn: &mut impl Write) -> std::io::Result<()> {
    conn.write_all(b"HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
}

/// GET over HTTPS with the curl that ships with Windows (the URL is checked against an allow-list by the caller).
fn fetch_text(url: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new(r"C:\Windows\System32\curl.exe")
        .args(["-s", "-f", "--max-time", "8", url])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}