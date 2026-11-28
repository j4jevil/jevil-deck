// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The PC's own Wi-Fi hotspot ("jevil-deck"), so the gadget talks to the PC directly instead of through a phone or router.
//! Works without internet too (see source()). Started at launch and re-checked every minute; Windows' "turn off when nothing is connected" timeout is disabled.
//! Name and passphrase live in bin\hotspot.json (secret).

use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::{NetworkOperatorTetheringManager, TetheringOperationalState};
use windows::core::HSTRING;

fn log(msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::config::dir().join("hotspot.log")) {
        let _ = writeln!(f, "{} {msg}", crate::now_ms() / 1000);
    }
}

/// The profile the hotspot hangs off: the internet one when there is one, so the gadget gets internet too; otherwise the
/// (unplugged) Ethernet profile, which Windows accepts as a source, so the hotspot also works with no internet at all.
fn source() -> windows::core::Result<windows::Networking::Connectivity::ConnectionProfile> {
    if let Ok(p) = NetworkInformation::GetInternetConnectionProfile() {
        return Ok(p);
    }
    let all = NetworkInformation::GetConnectionProfiles()?;
    let offline = all.into_iter().find(|p| p.ProfileName().is_ok_and(|n| n == "Ethernet"));
    offline.ok_or_else(|| windows::core::Error::new(windows::core::HRESULT(0x8000_4005u32 as i32), "no internet and no Ethernet profile"))
}

fn ensure(ssid: &str, pass: &str) -> windows::core::Result<()> {
    let profile = source()?;
    let m = NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile)?;
    if m.TetheringOperationalState()? == TetheringOperationalState::On {
        return Ok(());
    }
    let c = m.GetCurrentAccessPointConfiguration()?;
    if c.Ssid()? != ssid || c.Passphrase()? != pass {
        c.SetSsid(&HSTRING::from(ssid))?;
        c.SetPassphrase(&HSTRING::from(pass))?;
        m.ConfigureAccessPointAsync(&c)?.get()?;
    }
    let r = m.StartTetheringAsync()?.get()?;
    log(&format!("start: {:?} {}", r.Status()?, r.AdditionalErrorMessage()?));
    Ok(())
}

pub fn run() {
    let Ok(text) = std::fs::read_to_string(crate::config::dir().join("hotspot.json")) else { return };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
    let (Some(ssid), Some(pass)) = (v["ssid"].as_str(), v["passphrase"].as_str()) else { return };
    // SAFETY: once per thread, before WinRT use.
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
    let _ = NetworkOperatorTetheringManager::DisableNoConnectionsTimeout();
    loop {
        if let Err(e) = ensure(ssid, pass) {
            log(&format!("cannot start: {e}"));
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}