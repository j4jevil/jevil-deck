// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Jevil Deck PC hub: one hidden process serving the gadget console.

mod apps;
mod config;
mod context;
mod deck;
mod hotspot;
mod icon;
mod keys;
mod media;
mod mic;
mod pairing;
mod presence;
mod procs;
mod router;
mod server;
mod stats;
mod trackpad;
mod ntp;
mod approvals;
mod notes;
mod alerts;
mod wins;
mod clip;
mod claude;
mod gpu_mem;
mod ai;
mod asks;
mod deck_status;
mod view;

use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

pub(crate) const ADDR: &str = "127.0.0.1:8765";

/// The deck's "Pause rules 1 h": automatic page switching is off until then (unix ms).
pub(crate) static RULES_PAUSED: std::sync::Mutex<Option<u128>> = std::sync::Mutex::new(None);

pub(crate) fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Presence + context. While a game runs the PC counts as in use: a controller doesn't reset Windows' input timer.
fn jevil_block(media: &serde_json::Value) -> serde_json::Value {
    let ctx = context::tick(media["playing"].as_bool().unwrap_or(false));
    let mut p = presence::block();
    if ctx["mode"] == "game" {
        p["idleSec"] = json!(0);
    }
    mic::WANTED.store(ctx["call"].as_bool().unwrap_or(false), std::sync::atomic::Ordering::Relaxed);
    p["context"] = ctx;
    p
}

fn main() {
    // Claude Code runs this exe as a hook or status line command: do that and leave
    if claude::cli() {
        return;
    }
    config::ensure();
    mic::load_gain();
    let feed = Arc::new(server::Feed::default());
    let run_id = format!("{:032x}", now_ms() ^ u128::from(std::process::id()) << 64);
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();

    std::thread::spawn(router::run);
    std::thread::spawn(hotspot::run);
    std::thread::spawn(apps::watch);
    std::thread::spawn(ai::watch);
    std::thread::spawn(ai::history_watch);
    std::thread::spawn(ntp::run);
    std::thread::spawn(view::watch);
    std::thread::spawn(notes::watch);
    std::thread::spawn(alerts::watch_jobs);

    let publisher = Arc::clone(&feed);
    std::thread::spawn(move || {
        // SAFETY: once per thread, before any COM/WinRT use on it.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let media = media::Media::new();
        let mut sampler = stats::Sampler::new();
        for seq in 1u64.. {
            std::thread::sleep(Duration::from_secs(1));
            let ts = now_ms() as i64;
            let media_block = media.media(ts);
            let state = json!({
                "update": null,
                "ts": ts,
                "host": host,
                "os": "windows",
                "cfgVersion": config::version(),
                "evSeq": 0,
                "events": [],
                "pc": sampler.sample(seq, &run_id),
                "media": media_block,
                "audio": media.audio(),
                "jevil": jevil_block(&media_block),
                "phoneMic": mic::block(),
                "rulesPaused": RULES_PAUSED.lock().expect("pause").filter(|u| *u > now_ms()),
            });
            publisher.publish(state.to_string());
        }
    });

    match pairing::load_or_create() {
        Some(p) => {
            let lan_feed = Arc::clone(&feed);
            let mic_token = Arc::clone(&p.token);
            std::thread::spawn(move || mic::run(mic_token));
            let pad_token = Arc::clone(&p.token);
            std::thread::spawn(move || trackpad::run(pad_token));
            std::thread::spawn(move || {
                if let Err(e) = server::serve_lan(&format!("0.0.0.0:{}", pairing::LAN_PORT), lan_feed, p.tls, p.token) {
                    eprintln!("jevil_deck: LAN listener failed: {e}");
                }
            });
            std::thread::spawn(pairing::discovery);
        }
        None => eprintln!("jevil_deck: no pairing certificate, LAN listener off"),
    }

    if let Err(e) = server::serve(ADDR, feed) {
        eprintln!("jevil_deck: cannot listen on {ADDR}: {e}");
    }
}