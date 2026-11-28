// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! A tiny SNTP server on UDP 123, so the phone (on the PC's hotspot, with no internet) keeps the PC's clock.
//! The phone is pointed here once with `settings put global ntp_server 192.168.137.1`.

use std::net::UdpSocket;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds from 1900 (NTP) to 1970 (Unix).
const NTP_UNIX: u64 = 2_208_988_800;

fn stamp() -> [u8; 8] {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = (d.as_secs() + NTP_UNIX) as u32;
    let frac = ((u64::from(d.subsec_nanos()) << 32) / 1_000_000_000) as u32;
    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&secs.to_be_bytes());
    out[4..].copy_from_slice(&frac.to_be_bytes());
    out
}

pub fn run() {
    let sock = match UdpSocket::bind(("0.0.0.0", 123)) {
        Ok(s) => s,
        Err(e) => return crate::mic::log(&format!("time server port 123 unavailable: {e}")),
    };
    let mut buf = [0u8; 128];
    loop {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        if n < 48 || buf[0] & 0x07 != 3 { continue; } // client requests only
        let received = stamp();
        let mut r = [0u8; 48];
        r[0] = (buf[0] & 0x38) | 4; // no leap warning, the client's version, server mode
        r[1] = 2; // stratum: synced to the PC's own clock (which Windows keeps in time)
        r[2] = buf[2];
        r[3] = 0xEC; // precision ~ 2^-20 s
        r[12..16].copy_from_slice(b"LOCL");
        r[16..24].copy_from_slice(&received); // reference time
        r[24..32].copy_from_slice(&buf[40..48]); // origin = the client's transmit time
        r[32..40].copy_from_slice(&received);
        r[40..48].copy_from_slice(&stamp());
        let _ = sock.send_to(&r, from);
    }
}