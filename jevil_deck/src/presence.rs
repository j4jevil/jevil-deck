// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Is someone at the PC? Seconds since the last keyboard/mouse input, and whether the session is locked.
//! The gadget turns its screen off from these (the `jevil` block of the state event).

use serde_json::{Value, json};
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

pub fn idle_sec() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: cbSize is set as the API requires.
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return 0;
    }
    // SAFETY: plain query; both counters wrap together, so wrapping_sub is right
    unsafe { GetTickCount() }.wrapping_sub(info.dwTime) / 1000
}

/// While the PC is locked (or on the secure desktop) the input desktop can't be opened from the user's session.
fn locked() -> bool {
    // SAFETY: the handle is closed right away.
    match unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_ACCESS_FLAGS(0x0100)) } {
        Ok(h) => {
            let _ = unsafe { CloseDesktop(h) };
            false
        }
        Err(_) => true,
    }
}

pub fn block() -> Value {
    json!({ "idleSec": idle_sec(), "locked": locked(), "alert": crate::alerts::seq() })
}