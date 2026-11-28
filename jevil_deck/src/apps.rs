// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The All apps widget: every Start menu app (desktop and Store) from shell:AppsFolder. The panel only ever sends an
//! app's id, looked up in this scan, so a request can never name a path or a command. Opening is allowed only while an
//! "apps" widget is on an enabled page (Jevil Deck's rule).

use std::collections::HashMap;
use std::sync::Mutex;
use windows::Win32::UI::Shell::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

struct App {
    name: String,
    /// Shell parsing name inside AppsFolder: an AUMID or a path
    target: String,
}

static CACHE: Mutex<Option<(u128, HashMap<String, App>)>> = Mutex::new(None);
const RESCAN_MS: u128 = 5 * 60_000;

fn id_of(target: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in target.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The hidden-name patterns from bin\apps_hidden.txt (written with the defaults on first use).
fn hidden() -> Vec<String> {
    let path = crate::config::dir().join("apps_hidden.txt");
    if !path.exists() {
        let _ = std::fs::write(&path, include_str!("apps_hidden.txt"));
    }
    std::fs::read_to_string(path).unwrap_or_default().lines().map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

/// "run" alone would hide every name containing "run"; a pattern that is a whole short word must match a whole word.
fn is_hidden(name: &str, patterns: &[String]) -> bool {
    let n = name.to_lowercase();
    patterns.iter().any(|p| if p.len() <= 4 && !p.contains(' ') { n.split(|c: char| !c.is_alphanumeric()).any(|w| w == p) } else { n.contains(p.as_str()) })
}

/// Use counts kept by jevil_deck itself in bin\apps_usage.json (Windows' own launch history is switched off on this PC):
/// +1 per minute an app's program is running, +10 per launch from the deck. Keyed by norm(name).
static USAGE: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

fn usage_path() -> std::path::PathBuf {
    crate::config::dir().join("apps_usage.json")
}

fn bump(keys: &[String], by: u64) {
    let mut u = USAGE.lock().expect("usage lock");
    let map = u.get_or_insert_with(|| std::fs::read_to_string(usage_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
    for k in keys {
        *map.entry(k.clone()).or_default() += by;
    }
    let _ = std::fs::write(usage_path(), serde_json::to_string(map).unwrap_or_default());
}

fn usage_of(key: &str) -> u64 {
    let mut u = USAGE.lock().expect("usage lock");
    let map = u.get_or_insert_with(|| std::fs::read_to_string(usage_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
    map.get(key).copied().unwrap_or(0)
}

/// Every minute: which listed apps are running.
pub fn watch() {
    // SAFETY: once per thread, before COM use.
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
    loop {
        let running = crate::procs::running_stems();
        // a match on the target's exe or on the app's name (launchers like Discord's Update.exe hide the real exe)
        let keys: Vec<String> = with_apps(|m| m.values()
            .filter(|a| running.contains(&norm(&stem(&a.target))) || running.contains(&norm(&a.name)))
            .map(|a| norm(&a.name)).collect());
        if !keys.is_empty() {
            bump(&keys, 1);
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// An app's usage key: its name with only letters and digits ("SteelSeries GG" -> "steelseriesgg").
fn norm(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect()
}

/// "C:\\x\\Steam.exe" / "{guid}\\Steam.lnk" -> "steam"; an AUMID (no backslash) stays whole.
fn stem(target: &str) -> String {
    let t = target.to_lowercase();
    if !t.contains('\\') { return t }
    let file = t.rsplit('\\').next().unwrap_or_default();
    file.rsplit_once('.').map_or(file, |(s, _)| s).to_string()
}

fn scan() -> HashMap<String, App> {
    let mut apps = HashMap::new();
    let mut seen: Vec<String> = Vec::new();
    let patterns = hidden();
    // SAFETY: COM calls on this thread; strings from the shell are copied, then freed with CoTaskMemFree.
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return apps };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return apps };
        loop {
            let mut got = [None];
            if items.Next(&mut got, None).is_err() {
                break;
            }
            let Some(item) = got[0].take() else { break };
            let take = |sigdn| item.GetDisplayName(sigdn).ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0.cast()));
                s
            });
            let (Some(name), Some(target)) = (take(SIGDN_NORMALDISPLAY), take(SIGDN_PARENTRELATIVEPARSING)) else { continue };
            // programs only: a Store app's AUMID (no backslash) or an exe; help files, documents and links are dropped
            let t = target.to_lowercase();
            let program = !t.contains('\\') || t.ends_with(".exe");
            if name.is_empty() || !program || is_hidden(&name, &patterns) || seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            apps.insert(id_of(&target), App { name, target });
        }
    }
    apps
}

fn with_apps<T>(f: impl FnOnce(&HashMap<String, App>) -> T) -> T {
    let mut c = CACHE.lock().expect("apps lock");
    let now = crate::now_ms();
    if c.as_ref().is_none_or(|(at, _)| now - at > RESCAN_MS) {
        *c = Some((now, scan()));
    }
    f(&c.as_ref().expect("scanned").1)
}

fn open_allowed() -> bool {
    let cfg: serde_json::Value = serde_json::from_str(&crate::config::body()).unwrap_or_default();
    cfg["config"]["pages"].as_array().is_some_and(|pages| pages.iter().any(|p| {
        p["enabled"] != false && p["widgets"].as_array().is_some_and(|ws| ws.iter().any(|w| w["type"] == "apps"))
    }))
}

/// GET /api/apps
pub fn list() -> String {
    // most used first; never-used apps after them, alphabetically
    let apps = with_apps(|m| {
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| usage_of(&norm(&b.1.name)).cmp(&usage_of(&norm(&a.1.name))).then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())));
        v.into_iter().map(|(id, a)| serde_json::json!({ "id": id, "name": a.name })).collect::<Vec<_>>()
    });
    serde_json::json!({ "supported": true, "canOpen": open_allowed(), "apps": apps }).to_string()
}

/// GET /api/apps/icon
pub fn icon(id: &str) -> Option<Vec<u8>> {
    let target = with_apps(|m| m.get(id).map(|a| a.target.clone()))?;
    crate::icon::png(&format!("shell:AppsFolder\\{target}"))
}

/// POST /api/apps/open: Err carries the message the panel shows.
pub fn open(id: &str) -> Result<(), String> {
    if !open_allowed() {
        return Err("Opening apps needs an All apps widget on a page".into());
    }
    let Some((target, name)) = with_apps(|m| m.get(id).map(|a| (a.target.clone(), a.name.clone()))) else { return Err("Unknown app".into()) };
    let arg = HSTRING::from(format!("shell:AppsFolder\\{target}"));
    // SAFETY: plain ShellExecute with owned strings.
    let r = unsafe { ShellExecuteW(None, w!("open"), w!("explorer.exe"), &arg, PCWSTR::null(), SW_SHOWNORMAL) };
    if r.0 as usize > 32 { bump(&[norm(&name)], 10); Ok(()) } else { Err("Windows could not open it".into()) }
}