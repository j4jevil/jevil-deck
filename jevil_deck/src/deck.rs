// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Control Deck audio and media: Jevil Deck's GET /api/controls/state and POST /api/controls/command/{kind}
//! (kinds device, session, default and media; the rest answer "unavailable").

use serde_json::{Value, json};
use std::collections::HashMap;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, STGM_READ};
use windows::core::{GUID, Interface};

const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

fn pct(v: f32) -> i64 {
    (f64::from(v) * 100.0).round() as i64
}

fn enumerator() -> Option<IMMDeviceEnumerator> {
    // SAFETY: the caller's thread has COM initialised (server threads call CoInitializeEx).
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()
}

/// The FileDescription from an exe's version resource ("Steam", "SteelSeries GG"), as Windows' own mixer shows it.
pub(crate) fn file_description(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let wpath = windows::core::HSTRING::from(path);
    // SAFETY: the buffer is sized by GetFileVersionInfoSizeW and outlives every pointer VerQueryValueW returns into it.
    unsafe {
        let size = GetFileVersionInfoSizeW(&wpath, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&wpath, None, size, data.as_mut_ptr().cast()).ok()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        if !VerQueryValueW(data.as_ptr().cast(), windows::core::w!("\\VarFileInfo\\Translation"), &mut p, &mut len).as_bool() || len < 4 {
            return None;
        }
        let pair = std::slice::from_raw_parts(p as *const u16, 2);
        let key = windows::core::HSTRING::from(format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", pair[0], pair[1]));
        if !VerQueryValueW(data.as_ptr().cast(), &key, &mut p, &mut len).as_bool() || len == 0 {
            return None;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(p as *const u16, len as usize));
        // some resources report a length past the string's own terminator; stop at the first NUL
        Some(text.split('\0').next().unwrap_or_default().trim().to_string()).filter(|s| !s.is_empty())
    }
}

/// (friendly, raw exe name) per process, cached by pid and path so the version resource is read once.
fn app_names(pid: u32) -> (String, String) {
    static CACHE: std::sync::Mutex<Option<HashMap<u32, (String, String, String)>>> = std::sync::Mutex::new(None);
    let path = crate::router::process_path(pid);
    let key_path = path.clone().unwrap_or_default();
    if let Some((p, f, r)) = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&pid).cloned())) {
        if p == key_path {
            return (f, r);
        }
    }
    let raw = match &path {
        Some(p) => p.rsplit(['\\', '/']).next().unwrap_or(p).trim_end_matches(".exe").to_string(),
        // an elevated process refuses its path: its exe name still shows in the process list
        None => crate::router::process_name(pid).map(|n| n.trim_end_matches(".exe").to_string()).unwrap_or_default(),
    };
    let friendly = path.as_deref().and_then(file_description).unwrap_or_else(|| raw.clone());
    if let Ok(mut c) = CACHE.lock() {
        let m = c.get_or_insert_with(HashMap::new);
        if m.len() > 512 {
            m.clear();
        }
        m.insert(pid, (key_path, friendly.clone(), raw.clone()));
    }
    (friendly, raw)
}

/// A session's display name: its own, else the exe's FileDescription, else the exe name.
fn session_name(ctl: &IAudioSessionControl2, pid: u32) -> (String, String) {
    if pid == 0 {
        return ("System sounds".into(), "System sounds".into());
    }
    let (friendly, raw) = app_names(pid);
    // SAFETY: plain COM getter on a live session.
    let own = unsafe { ctl.GetDisplayName() }.ok().and_then(|s| unsafe { s.to_string() }.ok()).unwrap_or_default();
    let mut name = if !own.is_empty() && !own.starts_with('@') { own } else if !friendly.is_empty() { friendly } else { "Application".into() };
    if let Some(first) = name.get(..1) {
        name = first.to_uppercase() + &name[1..];
    }
    (name, raw)
}

fn audio() -> Value {
    let Some(en) = enumerator() else { return json!({ "available": false, "error": "Audio is unavailable", "devices": [], "sessions": [] }) };
    let (mut devices, mut sessions, mut defaults) = (Vec::new(), Vec::new(), serde_json::Map::new());
    for (flow, dir) in [(eRender, "output"), (eCapture, "input")] {
        let mut default_id = String::new();
        for (role, r) in [(eConsole, 0), (eMultimedia, 1), (eCommunications, 2)] {
            // SAFETY: plain COM calls.
            if let Some(id) = unsafe { en.GetDefaultAudioEndpoint(flow, role).ok().and_then(|d| d.GetId().ok()).and_then(|p| p.to_string().ok()) } {
                if r == 1 {
                    default_id = id.clone();
                }
                defaults.insert(format!("{dir}:{r}"), Value::String(id));
            }
        }
        // SAFETY: plain COM calls; every interface is released on drop.
        unsafe {
            let Ok(list) = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { continue };
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(dev) = list.Item(i) else { continue };
                let Ok(id) = dev.GetId().and_then(|p| p.to_string().map_err(Into::into)) else { continue };
                let name = dev.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&PKEY_FRIENDLY_NAME)).map(|v| v.to_string()).unwrap_or_default();
                let Ok(vol) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { continue };
                let channels = vol.GetChannelCount().unwrap_or(0);
                let peak = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).and_then(|m| m.GetPeakValue()).unwrap_or(0.0);
                devices.push(json!({
                    "id": id, "name": name, "direction": dir, "default": id == default_id,
                    "volume": pct(vol.GetMasterVolumeLevelScalar().unwrap_or(0.0)),
                    "muted": vol.GetMute().map(|b| b.as_bool()).unwrap_or(false),
                    "peak": peak, "channels": channels, "canControl": true,
                    "channelVolumes": (0..channels).map(|c| pct(vol.GetChannelVolumeLevelScalar(c).unwrap_or(0.0))).collect::<Vec<_>>(),
                }));
                if flow != eRender {
                    continue;
                }
                let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let Ok(se) = mgr.GetSessionEnumerator() else { continue };
                for j in 0..se.GetCount().unwrap_or(0) {
                    let Ok(ctl) = se.GetSession(j) else { continue };
                    let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                    let state = ctl.GetState().unwrap_or(AudioSessionStateExpired);
                    if state == AudioSessionStateExpired {
                        continue;
                    }
                    let pid = ctl2.GetProcessId().unwrap_or(0);
                    let (name, raw) = session_name(&ctl2, pid);
                    let Ok(sid) = ctl2.GetSessionInstanceIdentifier().and_then(|p| p.to_string().map_err(Into::into)) else { continue };
                    let simple = ctl.cast::<ISimpleAudioVolume>().ok();
                    sessions.push(json!({
                        "id": sid, "name": name, "pid": pid, "deviceId": id,
                        "volume": simple.as_ref().and_then(|s| s.GetMasterVolume().ok()).map(pct).unwrap_or(0),
                        "muted": simple.as_ref().and_then(|s| s.GetMute().ok()).map(|b| b.as_bool()).unwrap_or(false),
                        "peak": ctl.cast::<IAudioMeterInformation>().and_then(|m| m.GetPeakValue()).unwrap_or(0.0),
                        "processName": raw, "active": state == AudioSessionStateActive,
                    }));
                }
            }
        }
    }
    json!({ "available": true, "error": null, "devices": devices, "sessions": by_app(sessions), "defaults": defaults })
}

/// One row per app: an app plays through several Sonar devices at once, so each of its sessions shows up once per
/// device. The row's id is "application:<name>", which the session command applies to all of them.
fn by_app(sessions: Vec<Value>) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    for s in sessions {
        let name = s["name"].as_str().unwrap_or_default().to_string();
        match rows.iter_mut().find(|r| r["name"] == name.as_str()) {
            Some(row) if s["active"] == true && row["active"] != true => *row = s,
            Some(_) => continue,
            None => rows.push(s),
        }
    }
    for r in &mut rows {
        r["id"] = Value::String(format!("application:{}", r["name"].as_str().unwrap_or_default()));
    }
    rows
}

fn players() -> (Option<SessionManager>, Vec<Session>) {
    let Ok(mgr) = SessionManager::RequestAsync().and_then(|op| op.get()) else { return (None, Vec::new()) };
    let mut list: Vec<Session> = mgr.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
    if let Ok(cur) = mgr.GetCurrentSession() {
        let cur_id = cur.SourceAppUserModelId().unwrap_or_default();
        list.sort_by_key(|s| s.SourceAppUserModelId().unwrap_or_default() != cur_id);
    }
    (Some(mgr), list)
}

fn media(now_ms: i64) -> Value {
    let (_, list) = players();
    let items: Vec<Value> = list
        .iter()
        .filter_map(|s| {
            let aumid = s.SourceAppUserModelId().ok()?.to_string();
            let props = s.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
            let info = s.GetPlaybackInfo().ok()?;
            let controls = info.Controls().ok();
            let playing = info.PlaybackStatus().map(|p| p == Status::Playing).unwrap_or(false);
            let t = s.GetTimelineProperties().ok()?;
            let ms = |d: windows::Foundation::TimeSpan| d.Duration / 10_000;
            let start = t.StartTime().map(ms).unwrap_or(0);
            let duration = (t.EndTime().map(ms).unwrap_or(0) - start).max(0);
            let mut position = t.Position().map(ms).unwrap_or(0) - start;
            if playing {
                if let Ok(at) = t.LastUpdatedTime() {
                    position += (now_ms - (at.UniversalTime - 116_444_736_000_000_000) / 10_000).max(0);
                }
            }
            let name = if aumid.to_ascii_lowercase().contains("spotify") {
                "Spotify".to_string()
            } else {
                aumid.strip_suffix(".exe").or_else(|| aumid.strip_suffix(".EXE")).unwrap_or(&aumid).to_string()
            };
            let flag = |f: fn(&windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackControls) -> windows::core::Result<bool>| {
                controls.as_ref().and_then(|c| f(c).ok()).unwrap_or(false)
            };
            Some(json!({
                "id": aumid, "name": name, "title": props.Title().map(|h| h.to_string()).unwrap_or_default(),
                "playing": playing, "position": position.clamp(0, duration), "duration": duration,
                "canSeek": flag(|c| c.IsPlaybackPositionEnabled()), "canShuffle": flag(|c| c.IsShuffleEnabled()),
                "canRepeat": flag(|c| c.IsRepeatEnabled()),
                "shuffle": info.IsShuffleActive().ok().and_then(|v| v.Value().ok()).unwrap_or(false),
                "repeat": match info.AutoRepeatMode().ok().and_then(|v| v.Value().ok()).map(|m| m.0) { Some(1) => "Track", Some(2) => "List", _ => "None" },
            }))
        })
        .collect();
    Value::Array(items)
}

pub fn state(now_ms: i64) -> String {
    json!({
        "platform": "windows", "audio": audio(), "media": media(now_ms), "mediaError": null,
        "monitors": [], "powerPlans": [], "midi": [], "hardwareLoading": false, "actions": [], "shortcuts": [],
        "profiles": [], "allowListening": false, "allowPower": false, "ducking": false, "sleep": [],
    })
    .to_string()
}

fn result(ok: bool, error: Option<&str>) -> String {
    json!({ "ok": ok, "error": if ok { None } else { error }, "lease": null }).to_string()
}

fn set_device(id: &str, value: Option<i64>, muted: Option<bool>, channel: Option<u32>) -> bool {
    let Some(en) = enumerator() else { return false };
    let wid = windows::core::HSTRING::from(id);
    // SAFETY: plain COM calls.
    unsafe {
        let Ok(vol) = en.GetDevice(&wid).and_then(|d| d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)) else { return false };
        let mut ok = true;
        if let Some(v) = value {
            let level = v as f32 / 100.0;
            ok &= match channel {
                Some(c) => vol.SetChannelVolumeLevelScalar(c, level, std::ptr::null()).is_ok(),
                None => vol.SetMasterVolumeLevelScalar(level, std::ptr::null()).is_ok(),
            };
        }
        if let Some(m) = muted {
            ok &= vol.SetMute(m, std::ptr::null()).is_ok();
        }
        ok
    }
}

/// Applies volume/mute to every live session whose instance id matches, or whose app name matches "application:<name>".
fn set_sessions(id: &str, value: Option<i64>, muted: Option<bool>) -> Option<bool> {
    let en = enumerator()?;
    let app = id.strip_prefix("application:");
    let mut hit = false;
    let mut ok = true;
    // SAFETY: plain COM calls.
    unsafe {
        let list = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
        for i in 0..list.GetCount().unwrap_or(0) {
            let Ok(mgr) = list.Item(i).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)) else { continue };
            let Ok(se) = mgr.GetSessionEnumerator() else { continue };
            for j in 0..se.GetCount().unwrap_or(0) {
                let Ok(ctl) = se.GetSession(j) else { continue };
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                if ctl.GetState().unwrap_or(AudioSessionStateExpired) == AudioSessionStateExpired {
                    continue;
                }
                let matches = match app {
                    Some(name) => session_name(&ctl2, ctl2.GetProcessId().unwrap_or(0)).0 == name,
                    None => ctl2.GetSessionInstanceIdentifier().ok().and_then(|p| p.to_string().ok()).as_deref() == Some(id),
                };
                if !matches {
                    continue;
                }
                hit = true;
                let Ok(simple) = ctl.cast::<ISimpleAudioVolume>() else { ok = false; continue };
                if let Some(v) = value {
                    ok &= simple.SetMasterVolume(v as f32 / 100.0, std::ptr::null()).is_ok();
                }
                if let Some(m) = muted {
                    ok &= simple.SetMute(m, std::ptr::null()).is_ok();
                }
            }
        }
    }
    hit.then_some(ok)
}

fn media_action(id: &str, op: &str, value: i64) -> bool {
    let (_, list) = players();
    let Some(s) = list.into_iter().find(|s| s.SourceAppUserModelId().map(|a| a == id).unwrap_or(false)) else { return false };
    macro_rules! done {
        ($e:expr) => {
            $e.and_then(|op| op.get()).unwrap_or(false)
        };
    }
    match op {
        "playpause" => done!(s.TryTogglePlayPauseAsync()),
        "next" => done!(s.TrySkipNextAsync()),
        "prev" => done!(s.TrySkipPreviousAsync()),
        "pause" => done!(s.TryPauseAsync()),
        "seek" => {
            let Ok(t) = s.GetTimelineProperties() else { return false };
            let start = t.StartTime().map(|d| d.Duration).unwrap_or(0);
            let len_ms = (t.EndTime().map(|d| d.Duration).unwrap_or(0) - start) / 10_000;
            (0..=len_ms).contains(&value) && done!(s.TryChangePlaybackPositionAsync(start + value * 10_000))
        }
        "shuffle" => done!(s.TryChangeShuffleActiveAsync(value != 0)),
        "repeat" if (0..=2).contains(&value) => {
            done!(s.TryChangeAutoRepeatModeAsync(windows::Media::MediaPlaybackAutoRepeatMode(value as i32)))
        }
        _ => false,
    }
}

pub fn command(kind: &str, q: &HashMap<String, String>) -> String {
    let id = q.get("id").map(String::as_str).unwrap_or("");
    let op = q.get("op").map(String::as_str).unwrap_or("");
    let value = q.get("value").and_then(|v| v.parse::<i64>().ok());
    let muted = q.get("muted").and_then(|v| v.parse::<bool>().ok());
    if id.len() > 2048 || op.len() > 64 {
        return result(false, Some("Invalid control request"));
    }
    match kind {
        "device" | "session" if value.is_none() && muted.is_none() => result(false, Some("Choose a volume or mute state")),
        "device" | "session" if value.is_some_and(|v| !(0..=100).contains(&v)) => result(false, Some("Choose a valid volume")),
        "device" => {
            let channel = match op { "left" => Some(0), "right" => Some(1), _ => None };
            let ok = set_device(id, value, muted, channel);
            result(ok, Some("Audio device is unavailable"))
        }
        "session" => match set_sessions(id, value, muted) {
            Some(ok) => result(ok, Some("Control is unavailable")),
            None => result(false, Some("Application audio session ended")),
        },
        "default" => {
            let roles: &[ERole] = match op {
                "" | "all" => &[eConsole, eMultimedia, eCommunications],
                "media" => &[eMultimedia],
                "communications" => &[eCommunications],
                "console" => &[eConsole],
                _ => return result(false, Some("Unknown audio role")),
            };
            crate::router::set_default(id, roles);
            result(true, None)
        }
        "media" => result(media_action(id, op, value.unwrap_or(0)), Some("Control is unavailable")),
        _ => result(false, Some("Control is unavailable")),
    }
}