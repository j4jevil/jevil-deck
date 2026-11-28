// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The PC clipboard for the deck (text only): read it, or set it from the phone. PowerShell does the clipboard work;
//! it is used only when someone taps, so its start-up time doesn't matter.

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

const NO_WINDOW: u32 = 0x0800_0000;
const UTF8: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8;[Console]::InputEncoding=[Text.Encoding]::UTF8;";

pub fn get() -> String {
    Command::new("powershell").args(["-NoProfile", "-Command", &format!("{UTF8}Get-Clipboard -Raw")]).creation_flags(NO_WINDOW)
        .output().map(|o| String::from_utf8_lossy(&o.stdout).trim_end_matches(['\r', '\n']).to_string()).unwrap_or_default()
}

pub fn set(text: &str) -> bool {
    let Ok(mut child) = Command::new("powershell").args(["-NoProfile", "-Command", &format!("{UTF8}Set-Clipboard -Value ([Console]::In.ReadToEnd())")])
        .creation_flags(NO_WINDOW).stdin(Stdio::piped()).spawn() else { return false };
    if let Some(mut i) = child.stdin.take() { let _ = i.write_all(text.as_bytes()); }
    child.wait().map(|s| s.success()).unwrap_or(false)
}