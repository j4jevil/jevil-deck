// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The Processes widget: running programs grouped by exe, their detail, and closing them.
//! Closing is polite first: a program with windows is sent WM_CLOSE (it may ask to save), and only a program
//! with no window is terminated. System processes, other sessions and jevil_deck itself are locked.

use std::collections::HashMap;
use std::sync::Mutex;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// Never closable from the deck: Windows itself and what keeps the desktop and this hub alive.
const PROTECTED: [&str; 16] = ["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe",
    "lsass.exe", "svchost.exe", "dwm.exe", "explorer.exe", "fontdrvhost.exe", "audiodg.exe", "memory compression",
    "jevil_deck.exe", "sihost.exe"];

struct Proc {
    pid: u32,
    name: String,
    cpu: f64,
    mem_mb: f64,
    started_at: Option<i64>,
    locked: bool,
}

/// Last CPU time per pid, for the percentage between two snapshots.
static LAST: Mutex<(u128, Vec<(u32, u64)>)> = Mutex::new((0, Vec::new()));

fn ticks(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn my_session() -> u32 {
    let mut s = 0;
    // SAFETY: out-pointer to a local.
    let _ = unsafe { ProcessIdToSessionId(std::process::id(), &mut s) };
    s
}

fn snapshot() -> Vec<Proc> {
    let session = my_session();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let now = crate::now_ms();
    let mut last = LAST.lock().expect("procs lock");
    let elapsed_100ns = (now.saturating_sub(last.0) * 10_000) as f64;
    let mut seen = Vec::new();
    let mut out = Vec::new();
    // SAFETY: toolhelp walk over a snapshot handle we own; each process handle is closed after use.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let pid = e.th32ProcessID;
            let name = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]);
            let mut sess = u32::MAX;
            let _ = ProcessIdToSessionId(pid, &mut sess);
            let (mut cpu, mut mem_mb, mut started_at) = (0.0, 0.0, None);
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let (mut c, mut x, mut k, mut u) = Default::default();
                if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() {
                    let used = ticks(k) + ticks(u);
                    if let Some(&(_, before)) = last.1.iter().find(|(p, _)| *p == pid) {
                        if elapsed_100ns > 0.0 {
                            cpu = (used.saturating_sub(before) as f64 / elapsed_100ns / cores * 100.0).min(100.0);
                        }
                    }
                    seen.push((pid, used));
                    let ms = (ticks(c) / 10_000) as i64 - 11_644_473_600_000;
                    if ms > 0 { started_at = Some(ms) }
                }
                let mut m = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
                if GetProcessMemoryInfo(h, &mut m, m.cb).is_ok() {
                    mem_mb = m.WorkingSetSize as f64 / 1_048_576.0;
                }
                let _ = CloseHandle(h);
            }
            let locked = pid <= 4 || sess != session || PROTECTED.contains(&name.to_lowercase().as_str()) || pid == std::process::id();
            out.push(Proc { pid, name, cpu, mem_mb, started_at, locked });
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    *last = (now, seen);
    out
}

/// Visible, titled top-level windows by pid.
pub(crate) fn windows_by_pid() -> HashMap<u32, Vec<(HWND, String)>> {
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the map passed below, alive for the EnumWindows call.
        let map = unsafe { &mut *(lp.0 as *mut HashMap<u32, Vec<(HWND, String)>>) };
        unsafe {
            if IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER).is_err() {
                let mut buf = [0u16; 256];
                let n = GetWindowTextW(hwnd, &mut buf);
                if n > 0 {
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    map.entry(pid).or_default().push((hwnd, String::from_utf16_lossy(&buf[..n as usize])));
                }
            }
        }
        true.into()
    }
    let mut map: HashMap<u32, Vec<(HWND, String)>> = HashMap::new();
    // SAFETY: the callback only touches the map for the duration of this call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut map as *mut _ as isize)) };
    map
}

fn title_of(pid: u32, name: &str) -> String {
    crate::router::process_path(pid).and_then(|p| crate::deck::file_description(&p)).filter(|t| !t.is_empty())
        .unwrap_or_else(|| name.trim_end_matches(".exe").to_string())
}

/// Exe stems of every running process, lowercased letters and digits only ("steam", "blueteeth"), for the apps usage count.
pub fn running_stems() -> std::collections::HashSet<String> {
    snapshot_names().into_iter()
        .map(|n| n.to_lowercase().trim_end_matches(".exe").chars().filter(char::is_ascii_alphanumeric).collect())
        .collect()
}

fn snapshot_names() -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: toolhelp walk over a snapshot handle we own.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            out.push(String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// GET /api/procs?top=N: groups by exe, heaviest CPU first, then memory.
pub fn list(top: usize) -> String {
    let all = snapshot();
    let mut groups: HashMap<String, (String, u32, usize, f64, f64, bool)> = HashMap::new();
    for p in &all {
        let g = groups.entry(p.name.to_lowercase()).or_insert((p.name.clone(), p.pid, 0, 0.0, 0.0, true));
        g.2 += 1;
        g.3 += p.cpu;
        g.4 += p.mem_mb;
        g.5 &= p.locked;
    }
    let mut v: Vec<_> = groups.into_values().collect();
    v.sort_by(|a, b| b.3.total_cmp(&a.3).then(b.4.total_cmp(&a.4)));
    let total = all.len();
    let count = v.len();
    let out: Vec<_> = v.into_iter().take(top.clamp(1, 200)).map(|(name, pid, n, cpu, mem, locked)| serde_json::json!({
        "name": name, "title": title_of(pid, &name), "count": n, "cpu": (cpu * 10.0).round() / 10.0,
        "memMb": mem.round(), "locked": locked, "hasIcon": true,
    })).collect();
    serde_json::json!({ "total": total, "groupCount": count, "groups": out }).to_string()
}

/// GET /api/procs/detail?name=
pub fn detail(name: &str) -> String {
    let wins = windows_by_pid();
    let all: Vec<_> = snapshot().into_iter().filter(|p| p.name.eq_ignore_ascii_case(name)).collect();
    let title = all.first().map_or_else(|| name.to_string(), |p| title_of(p.pid, &p.name));
    let locked = !all.is_empty() && all.iter().all(|p| p.locked);
    let inst: Vec<_> = all.iter().map(|p| serde_json::json!({
        "pid": p.pid, "cpu": (p.cpu * 10.0).round() / 10.0, "memMb": p.mem_mb.round(), "startedAt": p.started_at,
        "session": null, "window": wins.get(&p.pid).and_then(|w| w.first()).map(|w| w.1.clone()), "args": null, "locked": p.locked,
    })).collect();
    serde_json::json!({ "name": name, "title": title, "locked": locked, "instances": inst }).to_string()
}

/// GET /api/procs/icon?name=
pub fn icon(name: &str) -> Option<Vec<u8>> {
    let pid = snapshot().into_iter().find(|p| p.name.eq_ignore_ascii_case(name))?.pid;
    crate::icon::png(&crate::router::process_path(pid)?)
}

/// Closes one process: WM_CLOSE to its windows, or terminate when it has none. True if it was asked or ended.
fn close(p: &Proc, wins: &HashMap<u32, Vec<(HWND, String)>>) -> bool {
    if p.locked {
        return false;
    }
    // SAFETY: posting to windows we enumerated; the handle is closed after use.
    unsafe {
        if let Some(ws) = wins.get(&p.pid) {
            return ws.iter().fold(false, |ok, (h, _)| PostMessageW(Some(*h), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() | ok);
        }
        let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, p.pid) else { return false };
        let ok = TerminateProcess(h, 1).is_ok();
        let _ = CloseHandle(h);
        ok
    }
}

/// POST /api/procs/kill?name= | ?pid=: (status, body) in Jevil Deck's KillResult shape.
pub fn kill(name: Option<&str>, pid: Option<u32>) -> (u16, String) {
    let wins = windows_by_pid();
    let targets: Vec<_> = snapshot().into_iter()
        .filter(|p| pid.map_or_else(|| name.is_some_and(|n| p.name.eq_ignore_ascii_case(n)), |id| p.pid == id))
        .collect();
    let killed = targets.iter().filter(|p| close(p, &wins)).count();
    let failed = targets.len() - killed;
    let error = (killed == 0).then_some(if targets.iter().all(|p| p.locked) && !targets.is_empty() { "This is a protected process" } else { "Could not close it" });
    (if killed > 0 { 200 } else { 409 }, serde_json::json!({ "killed": killed, "failed": failed, "error": error }).to_string())
}