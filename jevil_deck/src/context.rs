// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! What the user is doing right now, so the deck can show the right page by itself:
//! "call" (an app is recording from the phone mic's virtual device: Sonar's Microphone or VB-Cable), "game" (the router sees a game), "media" (something plays),
//! else "idle". Entering a context waits ENTER_S, leaving waits LEAVE_S, so an alt-tab or a pause doesn't flip pages.

use std::sync::Mutex;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, STGM_READ};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::core::{GUID, Interface};

const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
/// Processes that hold Sonar's microphone without being a call
const NOT_CALLS: [&str; 4] = ["steelseriessonar.exe", "steelseriesgg.exe", "jevil_deck.exe", "audiodg.exe"];

/// Exe names of the apps recording from Sonar's Microphone right now.
pub fn mic_users() -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: COM calls on this thread (initialised by the caller); every interface is released on drop.
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let Ok(list) = en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else { return out };
        for i in 0..list.GetCount().unwrap_or(0) {
            let Ok(dev) = list.Item(i) else { continue };
            let name = dev.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&PKEY_FRIENDLY_NAME)).map(|v| v.to_string()).unwrap_or_default();
            // Sonar's mic, or VB-Cable's "CABLE Output" (the free fallback the phone mic plays into)
            if !name.starts_with("SteelSeries Sonar - Microphone") && !name.starts_with("CABLE Output") { continue }
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(sessions) = mgr.GetSessionEnumerator() else { continue };
            for j in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(ctl) = sessions.GetSession(j) else { continue };
                if ctl.GetState().ok() != Some(AudioSessionStateActive) { continue }
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                let pid = ctl2.GetProcessId().unwrap_or(0);
                let exe = crate::router::process_name(pid).unwrap_or_default().to_lowercase();
                if !exe.is_empty() && !NOT_CALLS.contains(&exe.as_str()) && !out.contains(&exe) { out.push(exe) }
            }
        }
    }
    out
}

/// One signal with its own delays: on after `enter` seconds of being true, off after `leave` seconds of being false.
#[derive(Default)]
struct Flag { on: bool, since: Option<u128> }

impl Flag {
    fn update(&mut self, raw: bool, enter_s: u128, leave_s: u128, now: u128) -> bool {
        if raw == self.on {
            self.since = None;
        } else {
            let since = *self.since.get_or_insert(now);
            if now - since >= if raw { enter_s } else { leave_s } * 1000 {
                self.on = raw;
                self.since = None;
            }
        }
        self.on
    }
}

#[derive(Default)]
struct State { call: Flag, game: Flag, media: Flag, forced: Option<(String, u128)> }
static STATE: Mutex<Option<State>> = Mutex::new(None);
static MOVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A game or media is playing (same hysteresis as the mode): Watch PC sends full frame rate only then.
pub fn moving() -> bool { MOVING.load(std::sync::atomic::Ordering::Relaxed) }

/// Debug (this PC only): pretend to be in `mode` for `secs` seconds ("idle" clears it).
pub fn force(mode: &str, secs: u64) {
    let mut s = STATE.lock().expect("context");
    let s = s.get_or_insert_with(State::default);
    s.forced = (mode != "idle").then(|| (mode.to_string(), crate::now_ms() + u128::from(secs) * 1000));
}

/// The state event's `jevil.context` block, once a second. `playing` comes from the media block.
pub fn tick(playing: bool) -> serde_json::Value {
    let now = crate::now_ms();
    let users = mic_users();
    let router = crate::router::STATUS.lock().expect("router status").clone().unwrap_or_default();
    let mut s = STATE.lock().expect("context");
    let s = s.get_or_insert_with(State::default);
    let forced = s.forced.as_ref().filter(|(_, until)| *until > now).map(|(m, _)| m.clone());
    let raw = |m: &str| forced.as_deref() == Some(m);
    let call = s.call.update(raw("call") || !users.is_empty(), 1, 20, now);
    let game = s.game.update(raw("game") || !router.games.is_empty(), 5, 30, now);
    let media = s.media.update(raw("media") || playing, 3, 15, now);
    MOVING.store(game || media, std::sync::atomic::Ordering::Relaxed);
    let mode = if game { "game" } else if call { "call" } else if media { "media" } else { "idle" };
    serde_json::json!({
        "mode": mode,
        "call": call,
        "callApps": users,
        "game": router.games.first(),
        "output": router.output,
        "headset": router.headset,
        "outputForced": router.forced,
    })
}