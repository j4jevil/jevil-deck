// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The gadget's pairing: a self-signed TLS certificate and a random token, created once and kept in pairing.json
//! next to the exe. The console is given both over adb once (tools\\pair_console.sh) and then trusts only that
//! certificate; jevil_deck answers on the LAN only to requests carrying the token.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use std::net::UdpSocket;
use std::sync::Arc;

pub const LAN_PORT: u16 = 8766;
pub const DISCOVERY_PORT: u16 = 8767;

pub struct Pairing {
    pub tls: Arc<rustls::ServerConfig>,
    pub token: Arc<str>,
}

fn create() -> Option<Value> {
    let cert = rcgen::generate_simple_self_signed(vec!["jevil-deck".to_string()]).ok()?;
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).ok()?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    Some(json!({
        "port": LAN_PORT,
        "token": token,
        "cert": B64.encode(cert.cert.der()),
        "key": B64.encode(cert.signing_key.serialize_der()),
    }))
}

pub fn load_or_create() -> Option<Pairing> {
    let path = crate::config::dir().join("pairing.json");
    let data: Value = match std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()) {
        Some(v) => v,
        None => {
            let v = create()?;
            std::fs::write(&path, serde_json::to_string_pretty(&v).ok()?).ok()?;
            v
        }
    };
    let cert = B64.decode(data["cert"].as_str()?).ok()?;
    let key = B64.decode(data["key"].as_str()?).ok()?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_no_client_auth()
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from(cert)],
            rustls::pki_types::PrivateKeyDer::Pkcs8(key.into()),
        )
        .ok()?;
    Some(Pairing { tls: Arc::new(tls), token: Arc::from(data["token"].as_str()?) })
}

/// Answers the console's "jevil-deck?" broadcast with "jevil-deck!", so it finds this PC when its address changes.
/// A spoofed answer gains nothing: the console only talks to the pinned certificate.
pub fn discovery() {
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) else { return };
    let mut buf = [0u8; 64];
    while let Ok((n, from)) = sock.recv_from(&mut buf) {
        if &buf[..n] == b"jevil-deck?" {
            let _ = sock.send_to(b"jevil-deck!", from);
        }
    }
}