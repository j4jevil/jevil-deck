// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Sonar audio router (merged from sonar_xm5).

//! - Windows' default output is Sonar Media; it is set at start and whenever a headset connects or disconnects, and is
//!   otherwise left alone, so a manual change sticks.
//! - Sonar's Microphone (fed by the Jevil Deck gadget mic) is Windows' default mic for every role; a headset's own mic is never used.
//! - Sonar Media and Sonar Gaming play on the connected Bluetooth headset, else the TV. Chat, Aux and the mic are never touched.
//! - While a headset is connected, each running game is moved to Sonar Gaming on its own (Sonar's app routing), so other apps stay on Media.
//!   Without a headset, games go to Media. A game is moved once Sonar sees it playing sound.
//! - A program filling the whole screen (full-screen or borderless) that draws with Direct3D, Vulkan or OpenGL also counts as a game,
//!   unless game_folders.txt lists its exe name after "!".
//! Device changes arrive as Windows notifications; running programs are checked every 3 s.
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::{implement, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::ProcessStatus::{EnumProcessModulesEx, GetModuleBaseNameW, LIST_MODULES_ALL};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Threading::{PROCESS_QUERY_INFORMATION, PROCESS_VM_READ, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

const TV_NAME: &str = "Beyond TV";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SETTLE: Duration = Duration::from_millis(1500);
const SCAN_EVERY: Duration = Duration::from_secs(3);
const RESYNC_EVERY: Duration = Duration::from_secs(60);
const STEAM_HELPERS: [&str; 6] = ["steamwebhelper.exe", "steamservice.exe", "gameoverlayui.exe", "steamerrorreporter.exe", "steam.exe", "gameoverlayui64.exe"];
const PKEY_DEVICE_ENUMERATOR_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 24 };
const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

// Undocumented, long-stable interface behind Windows' Sound settings: sets the default output.
#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows::core::IUnknown {
    fn r0(&self) -> HRESULT; fn r1(&self) -> HRESULT; fn r2(&self) -> HRESULT; fn r3(&self) -> HRESULT; fn r4(&self) -> HRESULT;
    fn r5(&self) -> HRESULT; fn r6(&self) -> HRESULT; fn r7(&self) -> HRESULT; fn r8(&self) -> HRESULT; fn r9(&self) -> HRESULT;
    fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
}
const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

fn exe_dir() -> PathBuf { std::env::current_exe().unwrap().parent().unwrap().to_path_buf() }

fn log(msg: &str) {
    let t = unsafe { GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(exe_dir().join("router.log")) {
        let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {msg}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    }
}

// GG's HTTPS needs TLS 1.3 with a self-signed certificate; the built-in curl.exe handles that (only at start or after Sonar restarts).
fn sonar_address() -> Option<String> {
    let props: Value = serde_json::from_str(&std::fs::read_to_string(r"C:\ProgramData\SteelSeries\GG\coreProps.json").ok()?).ok()?;
    let gg = props["ggEncryptedAddress"].as_str()?;
    let out = Command::new("curl.exe").args(["-sk", &format!("https://{gg}/subApps")]).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    let apps: Value = serde_json::from_slice(&out.stdout).ok()?;
    let url = apps["subApps"]["sonar"]["metadata"]["webServerAddress"].as_str()?;
    Some(url.trim_start_matches("http://").trim_end_matches('/').to_string())
}

// Sonar's own server is plain HTTP on 127.0.0.1
fn http(host: &str, method: &str, path: &str) -> Option<String> {
    let mut s = TcpStream::connect(host).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    write!(s, "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok()?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 2") && !head.starts_with("HTTP/1.0 2") { return None; }
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { return Some(dechunk(body)); }
    Some(body.to_string())
}

fn dechunk(mut body: &str) -> String {
    let mut out = String::new();
    while let Some((size, rest)) = body.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 || rest.len() < n { break; }
        out.push_str(&rest[..n]);
        body = rest[n..].trim_start_matches("\r\n");
    }
    out
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
}

// Wakes the main loop on device arrival, removal or state change. Default-device changes are ignored so manual choices stick.
#[implement(IMMNotificationClient)]
struct Notifier(Sender<()>);
impl IMMNotificationClient_Impl for Notifier_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> { let _ = self.0.send(()); Ok(()) }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> { let _ = self.0.send(()); Ok(()) }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> { let _ = self.0.send(()); Ok(()) }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> { Ok(()) }
}

// Active Bluetooth output: A2DP (BTHENUM) preferred over hands-free (BTHHFENUM). Returns (endpoint id, name).
fn bluetooth_headset(e: &IMMDeviceEnumerator) -> Option<(String, String)> { bluetooth_endpoint(e, eRender) }

// Active Bluetooth endpoint of the given direction; for capture this is the headset mic.
fn bluetooth_endpoint(e: &IMMDeviceEnumerator, flow: EDataFlow) -> Option<(String, String)> {
    unsafe {
        let list = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE).ok()?;
        let mut hands_free = None;
        for i in 0..list.GetCount().ok()? {
            let Ok(dev) = list.Item(i) else { continue };
            let Ok(store) = dev.OpenPropertyStore(STGM_READ) else { continue };
            let bus = store.GetValue(&PKEY_DEVICE_ENUMERATOR_NAME).map(|v| v.to_string()).unwrap_or_default().to_ascii_uppercase();
            if !bus.starts_with("BTH") { continue; }
            let Some(id) = dev.GetId().ok().and_then(|p| p.to_string().ok()) else { continue };
            let name = store.GetValue(&PKEY_FRIENDLY_NAME).map(|v| v.to_string()).unwrap_or_default();
            if bus == "BTHENUM" { return Some((id, name)); }
            hands_free.get_or_insert((id, name));
        }
        hands_free
    }
}

fn set_default_output(id: &str) { set_default(id, &[eConsole, eMultimedia]); }

pub(crate) fn set_default(id: &str, roles: &[ERole]) {
    unsafe {
        if let Ok(pc) = CoCreateInstance::<_, IPolicyConfig>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) {
            let w = HSTRING::from(id);
            for &role in roles { let _ = pc.set_default_endpoint(PCWSTR(w.as_ptr()), role); }
        }
    }
}

fn default_mic(e: &IMMDeviceEnumerator) -> Option<String> {
    unsafe { e.GetDefaultAudioEndpoint(eCapture, eCommunications).ok()?.GetId().ok()?.to_string().ok() }
}

// Headset on: every app using the default mic gets the headset mic (remembering the previous default).
// Headset off: the previous default mic comes back.
/// Keeps Sonar's Microphone (fed by the Jevil Deck gadget mic) as Windows' default mic for every role, so a
/// Bluetooth headset's hands-free mic never takes over and drops the headset out of A2DP.
fn switch_mic(e: &IMMDeviceEnumerator) {
    const ALL: [ERole; 3] = [eConsole, eMultimedia, eCommunications];
    // SAFETY: plain COM calls.
    let sonar = unsafe {
        let Ok(list) = e.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else { return };
        (0..list.GetCount().unwrap_or(0)).filter_map(|i| list.Item(i).ok()).find_map(|d| {
            let name = d.OpenPropertyStore(STGM_READ).ok()?.GetValue(&PKEY_FRIENDLY_NAME).ok()?.to_string();
            name.starts_with("SteelSeries Sonar - Microphone").then(|| d.GetId().ok()?.to_string().ok()).flatten()
        })
    };
    let Some(mic) = sonar else { return };
    if default_mic(e).as_deref() != Some(mic.as_str()) {
        set_default(&mic, &ALL);
        log("mic -> SteelSeries Sonar - Microphone");
    }
}

struct GameRules { include: Vec<String>, exclude: Vec<String>, not_fullscreen: Vec<String> }
fn load_rules() -> GameRules {
    let text = std::fs::read_to_string(exe_dir().join("game_folders.txt")).unwrap_or_default();
    let mut r = GameRules { include: vec![], exclude: vec![], not_fullscreen: vec![] };
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let l = line.to_ascii_lowercase();
        if let Some(x) = l.strip_prefix('-') { r.exclude.push(x.trim().to_string()) }
        else if let Some(x) = l.strip_prefix('!') { r.not_fullscreen.push(x.trim().to_string()) }
        else { r.include.push(l) }
    }
    r
}

fn steam_game_running() -> bool {
    let (mut v, mut n) = (0u32, 4u32);
    let key = HSTRING::from(r"Software\Valve\Steam");
    let name = HSTRING::from("RunningAppID");
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut c_void), Some(&mut n)).is_ok() && v != 0 }
}

// The process owning the foreground window when that window covers its whole monitor (desktop and taskbar excluded).
fn fullscreen_pid() -> Option<u32> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() { return None; }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&class.as_str()) { return None; }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() { return None; }
        let m = mi.rcMonitor;
        if r.left > m.left || r.top > m.top || r.right < m.right || r.bottom < m.bottom { return None; }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (pid != 0).then_some(pid)
    }
}

// True when the process has a 3D graphics API loaded. A process that refuses inspection (often an
// anti-cheat game running as admin) is given the benefit of the doubt.
fn draws_3d(pid: u32) -> bool {
    const APIS: [&str; 6] = ["d3d9.dll", "d3d11.dll", "d3d12.dll", "vulkan-1.dll", "opengl32.dll", "dxgi.dll"];
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) else { return true };
        let mut mods = vec![HMODULE::default(); 1024];
        let mut needed = 0u32;
        let ok = EnumProcessModulesEx(h, mods.as_mut_ptr(), (mods.len() * std::mem::size_of::<HMODULE>()) as u32, &mut needed, LIST_MODULES_ALL).is_ok();
        let count = (needed as usize / std::mem::size_of::<HMODULE>()).min(mods.len());
        let found = !ok || mods[..count].iter().any(|&m| {
            let mut name = [0u16; 64];
            let n = GetModuleBaseNameW(h, Some(m), &mut name) as usize;
            APIS.contains(&String::from_utf16_lossy(&name[..n]).to_ascii_lowercase().as_str())
        });
        let _ = CloseHandle(h);
        found
    }
}

pub(crate) fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase())
    }
}

/// One process's exe name from the process list (works for elevated processes too).
pub(crate) fn process_name(pid: u32) -> Option<String> {
    processes().remove(&pid).map(|(name, _)| name)
}

// pid -> (exe name, parent pid)
fn processes() -> HashMap<u32, (String, u32)> {
    let mut out = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            out.insert(e.th32ProcessID, (String::from_utf16_lossy(&e.szExeFile[..len]).to_ascii_lowercase(), e.th32ParentProcessID));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// What the deck shows and can change (shared with the hub's other threads).
#[derive(Default, Clone)]
pub(crate) struct Status {
    /// Exe names of the games running now
    pub games: Vec<String>,
    /// "headset", "TV" or "" (neither found)
    pub output: String,
    pub headset: Option<String>,
    /// The deck's forced choice ("tv" / "headset"), None = automatic
    pub forced: Option<String>,
}
pub(crate) static STATUS: std::sync::Mutex<Option<Status>> = std::sync::Mutex::new(None);
static NUDGE: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> = std::sync::Mutex::new(None);

fn status() -> std::sync::MutexGuard<'static, Option<Status>> {
    STATUS.lock().expect("router status")
}

/// The deck's output switch: "tv", "headset" or "auto". A forced choice lasts until the headset next connects or
/// disconnects, like any manual change.
pub(crate) fn set_output(to: &str) {
    let forced = matches!(to, "tv" | "headset").then(|| to.to_string());
    status().get_or_insert_with(Status::default).forced = forced;
    if let Some(tx) = NUDGE.lock().expect("router nudge").as_ref() {
        let _ = tx.send(());
    }
}

struct Router {
    enumerator: IMMDeviceEnumerator,
    rules: GameRules,
    host: Option<String>,
    sonar_media: Option<String>,
    sonar_game: Option<String>,
    headset: Option<(String, String)>,
    headset_known: bool,
    checked: HashSet<u32>,
    games: HashMap<u32, String>,
    placed: HashMap<u32, bool>,
    fullscreen_rejected: HashSet<u32>,
}

impl Router {
    // Re-reads devices and fixes Sonar's Media/Gaming routing. Returns false when Sonar could not be reached.
    fn sync_devices(&mut self) -> bool {
        if self.host.is_none() { self.host = sonar_address(); }
        let Some(host) = self.host.clone() else { return false };
        let ok = (|| -> Option<()> {
            let devices: Value = serde_json::from_str(&http(&host, "GET", "/audioDevices")?).ok()?;
            let devices = devices.as_array()?;
            let find = |f: &dyn Fn(&Value) -> bool| devices.iter().find(|d| d["dataFlow"] == "render" && f(d)).and_then(|d| d["id"].as_str()).map(str::to_string);
            self.sonar_media = Some(find(&|d| d["role"] == "media")?);
            self.sonar_game = Some(find(&|d| d["role"] == "game")?);
            let tv = find(&|d| d["friendlyName"].as_str().is_some_and(|n| n.starts_with(TV_NAME)));
            let headset = bluetooth_headset(&self.enumerator);
            let changed = !self.headset_known || headset.as_ref().map(|h| &h.0) != self.headset.as_ref().map(|h| &h.0);
            if changed {
                log(&match &headset { Some((_, n)) => format!("headset connected: {n}"), None => "no headset".into() });
                set_default_output(self.sonar_media.as_ref()?);
                switch_mic(&self.enumerator);
                self.headset = headset;
                self.headset_known = true;
                status().get_or_insert_with(Status::default).forced = None;
                self.placed.clear();
            }
            let forced = status().as_ref().and_then(|s| s.forced.clone());
            let (out, label) = match (forced.as_deref(), &self.headset, &tv) {
                (Some("tv"), _, Some(id)) => (id.clone(), "TV"),
                (_, Some((id, _)), _) => (id.clone(), "headset"),
                (_, None, Some(id)) => (id.clone(), "TV"),
                (_, None, None) => { // nothing to play on: at least stop reporting a headset that left
                    if let Some(s) = status().as_mut() { s.headset = None; }
                    return Some(());
                }
            };
            {
                let mut s = status();
                let s = s.get_or_insert_with(Status::default);
                s.output = label.to_string();
                s.headset = self.headset.as_ref().map(|h| h.1.clone());
            }
            let routes: Value = serde_json::from_str(&http(&host, "GET", "/classicRedirections")?).ok()?;
            for ch in ["media", "game"] {
                let cur = routes.as_array()?.iter().find(|r| r["id"] == ch)?;
                if cur["deviceId"].as_str() != Some(out.as_str()) {
                    http(&host, "PUT", &format!("/classicRedirections/{ch}/deviceId/{}", encode(&out)))?;
                    log(&format!("{ch} -> {label}"));
                }
            }
            Some(())
        })().is_some();
        if !ok { self.host = None; } // Sonar restarting or not running: re-resolve its port next time
        ok
    }

    // Puts each running game on Gaming (headset connected) or Media, once Sonar lists it as a sound source.
    fn route_games(&mut self) {
        let want_gaming = self.headset.is_some();
        if self.games.keys().all(|pid| self.placed.get(pid) == Some(&want_gaming)) { return; }
        let (Some(host), Some(game_ch), Some(media_ch)) = (self.host.clone(), self.sonar_game.clone(), self.sonar_media.clone()) else { return };
        let target = if want_gaming { &game_ch } else { &media_ch };
        let Some(routing) = http(&host, "GET", "/AudioDeviceRouting").and_then(|b| serde_json::from_str::<Value>(&b).ok()) else { return };
        let channel_of = |pid: u32| routing.as_array().into_iter().flatten()
            .find(|d| d["audioSessions"].as_array().is_some_and(|s| s.iter().any(|x| x["processId"].as_u64() == Some(pid as u64))))
            .and_then(|d| d["deviceId"].as_str()).map(str::to_string);
        for (&pid, path) in &self.games {
            if self.placed.get(&pid) == Some(&want_gaming) { continue; }
            let Some(current) = channel_of(pid) else { continue }; // no sound yet
            let name = path.rsplit('\\').next().unwrap_or(path);
            if &current != target {
                let ok = http(&host, "PUT", &format!("/AudioDeviceRouting/render/{}/{pid}", encode(target))).is_some();
                log(&format!("{name} -> {}{}", if want_gaming { "Sonar Gaming" } else { "Sonar Media" }, if ok { "" } else { " FAILED" }));
                if !ok { continue; }
            }
            self.placed.insert(pid, want_gaming);
        }
    }

    // Looks only at programs started since the last scan.
    fn scan_games(&mut self) {
        let procs = processes();
        self.checked.retain(|pid| procs.contains_key(pid));
        self.games.retain(|pid, _| procs.contains_key(pid));
        self.placed.retain(|pid, _| procs.contains_key(pid));
        self.fullscreen_rejected.retain(|pid| procs.contains_key(pid));
        let steam = steam_game_running();
        for (&pid, (name, parent)) in &procs {
            if !self.checked.insert(pid) { continue; }
            let Some(path) = process_path(pid) else { continue };
            if self.rules.exclude.iter().any(|x| path.contains(x.as_str())) { continue; }
            let by_folder = self.rules.include.iter().any(|r| path.contains(r.as_str()));
            let by_steam = steam && procs.get(parent).is_some_and(|(p, _)| p == "steam.exe") && !STEAM_HELPERS.contains(&name.as_str());
            if by_folder || by_steam { self.games.insert(pid, path); }
        }
        if let Some(pid) = fullscreen_pid().filter(|p| !self.games.contains_key(p) && *p != std::process::id()) {
            let name = procs.get(&pid).map(|p| p.0.clone()).unwrap_or_default();
            let path = process_path(pid).unwrap_or_else(|| name.clone());
            let excluded = self.rules.not_fullscreen.contains(&name) || self.rules.exclude.iter().any(|x| path.contains(x.as_str()));
            if !excluded && !self.fullscreen_rejected.contains(&pid) {
                if draws_3d(pid) {
                    log(&format!("{name}: full-screen game"));
                    self.games.insert(pid, path);
                } else {
                    self.fullscreen_rejected.insert(pid);
                }
            }
        }
        self.route_games();
        status().get_or_insert_with(Status::default).games =
            self.games.values().map(|p| p.rsplit('\\').next().unwrap_or(p).to_string()).collect();
    }
}

/// Runs the Sonar/XM5 audio router forever on the calling thread.
pub fn run() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let enumerator: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.expect("MMDevice enumerator");
    let mut r = Router { enumerator, rules: load_rules(), host: None, sonar_media: None, sonar_game: None,
        headset: None, headset_known: false, checked: HashSet::new(), games: HashMap::new(), placed: HashMap::new(), fullscreen_rejected: HashSet::new() };
    let (tx, rx) = channel();
    *NUDGE.lock().expect("router nudge") = Some(tx.clone());
    let notifier: IMMNotificationClient = Notifier(tx).into();
    let _ = unsafe { r.enumerator.RegisterEndpointNotificationCallback(&notifier) };

    let mut synced = r.sync_devices();
    r.scan_games();
    let mut last_sync = Instant::now();
    loop {
        let mut device_event = match rx.recv_timeout(SCAN_EVERY) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // A headset shows up as hands-free first and then as headphones: wait until devices are quiet
        while device_event && rx.recv_timeout(SETTLE).is_ok() {}
        if !synced || last_sync.elapsed() > RESYNC_EVERY { device_event = true; }
        if device_event {
            synced = r.sync_devices();
            last_sync = Instant::now();
        }
        r.scan_games();
    }
}