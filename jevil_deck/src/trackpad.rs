// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The deck's trackpad widget: mouse events from the phone over UDP (port 8769), sent by the console app.
//! Packet: [counter u64 BE][kind u8][dx f32 LE][dy f32 LE] then the first 16 bytes of HMAC-SHA256(token, the rest).
//! The counter starts at the phone's clock in microseconds and only grows, so a recorded packet can't be replayed.

use std::net::UdpSocket;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const PORT: u16 = 8769;
const BODY: usize = 8 + 1 + 8;
const PACKET: usize = BODY + 16;
/// Scroll: the widget sends about a pixel per unit; a wheel notch (120) is about 12 of them.
const WHEEL_PER_UNIT: f32 = 10.0;

pub fn run(token: std::sync::Arc<str>) {
    let sock = match UdpSocket::bind(("0.0.0.0", PORT)) {
        Ok(s) => s,
        Err(e) => return crate::mic::log(&format!("trackpad port {PORT} unavailable: {e}")),
    };
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, token.as_bytes());
    let mut buf = [0u8; 256];
    let mut last = 0u64;
    loop {
        let Ok((n, _)) = sock.recv_from(&mut buf) else { continue };
        if n != PACKET { continue; }
        let (body, tag) = buf[..n].split_at(BODY);
        let want = ring::hmac::sign(&key, body);
        if want.as_ref()[..16].iter().zip(tag).fold(0u8, |acc, (a, b)| acc | (a ^ b)) != 0 { continue; }
        let counter = u64::from_be_bytes(body[..8].try_into().unwrap_or_default());
        if counter <= last { continue; }
        last = counter;
        let dx = f32::from_le_bytes(body[9..13].try_into().unwrap_or_default());
        let dy = f32::from_le_bytes(body[13..17].try_into().unwrap_or_default());
        match body[8] {
            0 => mouse(MOUSEEVENTF_MOVE, dx.round() as i32, dy.round() as i32, 0),
            1 => { mouse(MOUSEEVENTF_LEFTDOWN, 0, 0, 0); mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0) }
            2 => { mouse(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0); mouse(MOUSEEVENTF_RIGHTUP, 0, 0, 0) }
            3 => mouse(MOUSEEVENTF_LEFTDOWN, 0, 0, 0),
            4 => mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0),
            5 => {
                if dy != 0.0 { mouse(MOUSEEVENTF_WHEEL, 0, 0, (-dy * WHEEL_PER_UNIT).round() as i32) }
                if dx != 0.0 { mouse(MOUSEEVENTF_HWHEEL, 0, 0, (dx * WHEEL_PER_UNIT).round() as i32) }
            }
            6 => gesture(dx as usize),
            7 => send(&[key_input(VK_CONTROL, false), wheel(MOUSEEVENTF_WHEEL, (dy * 120.0).round() as i32), key_input(VK_CONTROL, true)]),
            _ => {}
        }
    }
}

/// A Windows precision touchpad's default three- and four-finger gestures, in the order of PAD_GESTURES in console_activity.java.
fn gesture(i: usize) {
    const COMBOS: [&[VIRTUAL_KEY]; 10] = [
        &[VK_LWIN, VK_TAB],              // 3 up: task view
        &[VK_LWIN, VK_D],                // 3 down: show the desktop
        &[VK_MENU, VK_SHIFT, VK_TAB],    // 3 left: previous app
        &[VK_MENU, VK_TAB],              // 3 right: next app
        &[VK_LWIN, VK_TAB],              // 4 up: task view
        &[VK_LWIN, VK_D],                // 4 down: show the desktop
        &[VK_LWIN, VK_CONTROL, VK_RIGHT], // 4 left: next virtual desktop
        &[VK_LWIN, VK_CONTROL, VK_LEFT], // 4 right: previous virtual desktop
        &[VK_LWIN, VK_S],                // 3-finger tap: search
        &[VK_LWIN, VK_N],                // 4-finger tap: notification centre
    ];
    let Some(keys) = COMBOS.get(i) else { return };
    let inputs: Vec<INPUT> = keys.iter().map(|&k| key_input(k, false)).chain(keys.iter().rev().map(|&k| key_input(k, true))).collect();
    send(&inputs);
}

fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if matches!(vk, VK_LEFT | VK_RIGHT) { flags |= KEYEVENTF_EXTENDEDKEY; }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } } }
}

fn wheel(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { mouseData: data as u32, dwFlags: flags, ..Default::default() } } }
}

fn send(inputs: &[INPUT]) {
    // SAFETY: well-formed inputs, sent as one batch so nothing interleaves with them.
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, ..Default::default() } },
    };
    // SAFETY: one well-formed mouse input.
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}