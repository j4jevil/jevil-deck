// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The deck's window switcher: the PC's open windows, and bringing one to the front.

use serde_json::{Value, json};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, IsIconic, IsWindow, SW_RESTORE, SetForegroundWindow, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT};

/// Overlays, docked panels and tool palettes: not windows anyone switches to.
fn switchable(h: HWND) -> bool {
    // SAFETY: plain query on a live handle.
    let ex = unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32;
    ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0 && ex & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) != (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0)
}

/// GET /api/jevil/windows: open windows with their exe (for /api/procs/icon) and which one is in front.
pub fn list() -> Value {
    // SAFETY: plain query.
    let front = unsafe { GetForegroundWindow() }.0 as isize;
    let mut out: Vec<Value> = Vec::new();
    for (pid, ws) in crate::procs::windows_by_pid() {
        let Some(path) = crate::router::process_path(pid) else { continue };
        let exe = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string();
        if exe.eq_ignore_ascii_case("jevil_deck.exe") || exe.eq_ignore_ascii_case("TextInputHost.exe") || exe.eq_ignore_ascii_case("ApplicationFrameHost.exe") { continue; }
        for (h, title) in ws {
            if title == "Program Manager" || !switchable(h) { continue; }
            out.push(json!({ "hwnd": h.0 as isize, "title": title, "exe": exe, "front": h.0 as isize == front }));
        }
    }
    out.sort_by(|a, b| b["front"].as_bool().cmp(&a["front"].as_bool()).then(a["exe"].as_str().cmp(&b["exe"].as_str())));
    json!({ "windows": out })
}

/// Brings a window to the front (restoring it if minimised). Windows only lets the process that had the last input
/// take the foreground, so a tap of Alt first makes this hub that process.
pub fn focus(hwnd: isize) -> bool {
    let h = HWND(hwnd as *mut _);
    // SAFETY: the handle is checked before use; SendInput gets two well-formed key events.
    unsafe {
        if !IsWindow(Some(h)).as_bool() { return false; }
        let key = |up| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() } } };
        SendInput(&[key(false), key(true)], size_of::<INPUT>() as i32);
        if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        SetForegroundWindow(h).as_bool()
    }
}