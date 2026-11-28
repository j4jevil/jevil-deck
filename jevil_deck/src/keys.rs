// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Keys the deck can press on this PC for apps without an API: F13-F24 have no physical key, so binding one in an
//! app (Discord: Settings > Keybinds) never collides with a game, and no modifier can leak into a full-screen game.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// "f13".."f24": press and release. False for anything else.
pub fn press(key: &str) -> bool {
    let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()).filter(|n| (13..=24).contains(n)) else { return false };
    let vk = VIRTUAL_KEY(VK_F13.0 + n - 13);
    let ev = |flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } } };
    let inputs = [ev(KEYBD_EVENT_FLAGS(0)), ev(KEYEVENTF_KEYUP)];
    // SAFETY: two well-formed keyboard inputs.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) == 2 }
}

fn send(inputs: &[INPUT]) -> bool {
    // SAFETY: well-formed keyboard inputs.
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) as usize == inputs.len() }
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } }
}

/// The deck's keyboard: `back` backspaces, then `text` typed as Unicode (any language or emoji, whatever the PC's layout).
pub fn type_text(back: u32, text: &str) -> bool {
    let mut inputs: Vec<INPUT> = (0..back.min(500)).flat_map(|_| [key(VK_BACK, false), key(VK_BACK, true)]).collect();
    for u in text.encode_utf16() {
        if u == u16::from(b'\n') { inputs.extend([key(VK_RETURN, false), key(VK_RETURN, true)]); continue; }
        let ev = |flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: u, dwFlags: KEYEVENTF_UNICODE | flags, ..Default::default() } } };
        inputs.extend([ev(KEYBD_EVENT_FLAGS(0)), ev(KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]);
    }
    inputs.is_empty() || send(&inputs)
}

/// A named key or chord from the deck's key row: "enter", "ctrl+c", "alt+tab", "win", …
fn keys_of(name: &str) -> Option<Vec<VIRTUAL_KEY>> {
    let vk = |k: &str| Some(match k {
        "enter" => VK_RETURN, "back" => VK_BACK, "tab" => VK_TAB, "esc" => VK_ESCAPE, "del" => VK_DELETE, "space" => VK_SPACE,
        "left" => VK_LEFT, "right" => VK_RIGHT, "up" => VK_UP, "down" => VK_DOWN, "home" => VK_HOME, "end" => VK_END,
        "pause" => VK_PAUSE, "ctrl" => VK_CONTROL, "shift" => VK_SHIFT, "alt" => VK_MENU, "win" => VK_LWIN,
        c if c.len() > 1 && c.starts_with('f') && c[1..].parse::<u16>().is_ok_and(|n| (1..=24).contains(&n)) =>
            VIRTUAL_KEY(VK_F1.0 + c[1..].parse::<u16>().unwrap_or(1) - 1),
        c if c.len() == 1 && c.as_bytes()[0].is_ascii_alphanumeric() => VIRTUAL_KEY(u16::from(c.as_bytes()[0].to_ascii_uppercase())),
        _ => return None,
    });
    name.split('+').map(vk).collect()
}

pub fn chord(name: &str) -> bool {
    let Some(keys) = keys_of(name) else { return false };
    let mut inputs: Vec<INPUT> = keys.iter().map(|k| key(*k, false)).collect();
    inputs.extend(keys.iter().rev().map(|k| key(*k, true)));
    send(&inputs)
}

/// Locks Windows (the deck's quick panel).
pub fn lock_pc() -> bool {
    // SAFETY: no arguments; fails only without an interactive desktop.
    unsafe { windows::Win32::System::Shutdown::LockWorkStation().is_ok() }
}

/// Puts the monitors to sleep; any mouse or key input wakes them.
pub fn monitor_off() -> bool {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND};
    // SAFETY: a posted broadcast message with plain integer arguments (2 = power off).
    unsafe { PostMessageW(Some(HWND_BROADCAST), WM_SYSCOMMAND, WPARAM(SC_MONITORPOWER as usize), LPARAM(2)).is_ok() }
}
/// Keys held down from the deck (J.E.V.I.L's push-to-talk): (keys, when). Released when the deck lets go, or after 30 s
/// if the release never arrives, so a dropped connection can't leave Ctrl+Alt stuck down.
static HELD: std::sync::Mutex<Option<(String, u128)>> = std::sync::Mutex::new(None);

pub fn hold(name: &str, down: bool) -> bool {
    let Some(keys) = keys_of(name) else { return false };
    let mut held = HELD.lock().unwrap();
    if down {
        if held.is_some() { return true; }
        *held = Some((name.to_string(), crate::now_ms()));
        let at = held.as_ref().unwrap().1;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(30));
            let stale = HELD.lock().unwrap().as_ref().is_some_and(|(_, t)| *t == at);
            if stale { let n = HELD.lock().unwrap().as_ref().map(|(n, _)| n.clone()).unwrap_or_default(); hold(&n, false); }
        });
        send(&keys.iter().map(|k| key(*k, false)).collect::<Vec<_>>())
    } else {
        if held.take().is_none() { return true; }
        send(&keys.iter().rev().map(|k| key(*k, true)).collect::<Vec<_>>())
    }
}