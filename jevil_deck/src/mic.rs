// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The gadget's microphone: the phone sends UDP packets to LAN port 8768, each
//! [session u32 BE][seq u32 BE][480 samples i16 LE, 10 ms at 48 kHz][first 16 bytes of HMAC-SHA256(token, the rest)],
//! and they are played into Sonar's "Microphone" render endpoint, which Sonar feeds into its Microphone capture device,
//! the one Discord uses (VB-Cable's "CABLE Input" if a Sonar update removes it).
//! UDP, not TCP: on this Wi-Fi about a quarter of the phone's transmissions fail, and TCP holds every later byte until a
//! resend arrives (200 ms+), which drained any buffer short enough for calls. Here a lost frame is concealed instead.

use std::collections::{BTreeMap, VecDeque};
use std::net::UdpSocket;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoInitializeEx, COINIT_MULTITHREADED, STGM_READ};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::core::GUID;

const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
const TARGETS: [&str; 2] = ["SteelSeries Sonar - Microphone", "CABLE Input"];
const RATE: u32 = 48_000;
pub const PORT: u16 = 8768;
const FRAME: usize = 480;
const BODY: usize = 8 + FRAME * 2;
const PACKET: usize = BODY + 16;
/// Adaptive jitter buffer, in 10 ms frames: playback starts (and restarts after running dry) once `target` frames are
/// queued. `target` starts where the last stream settled (LEARNED), grows by GROW after each underrun (up to MAX_TARGET) and shrinks by one
/// after SHRINK_AFTER without one, so it settles just above this Wi-Fi's real stalls. Above target + 4 one sample in
/// DRIFT_EVERY is skipped, below target - 2 one is repeated (clock drift between phone and PC); above MAX the oldest
/// frames are dropped.
const MIN_TARGET: usize = 6;
const MAX_TARGET: usize = 20;
const GROW: usize = 3;
const SHRINK_AFTER: Duration = Duration::from_secs(60);
const MAX: usize = 30;
const DRIFT_EVERY: usize = 200;
/// No packet for this long = the phone stopped streaming.
const IDLE: Duration = Duration::from_secs(2);

struct Jitter {
    frames: BTreeMap<u32, Vec<i16>>,
    session: u32,
    last_rx: Option<Instant>,
}
static JB: Mutex<Jitter> = Mutex::new(Jitter { frames: BTreeMap::new(), session: 0, last_rx: None });

pub static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Set from the context: an app records from Sonar's Microphone (debounced), so the gadget should stream.
pub static WANTED: AtomicBool = AtomicBool::new(false);
/// Mute from the deck: the stream keeps running, silence is played instead.
pub static MUTED: AtomicBool = AtomicBool::new(false);
/// Boost in dB applied before Sonar (soft-limited, so loud sounds never clip). Kept in bin\mic.json.
pub static GAIN_DB: AtomicI32 = AtomicI32::new(0);
pub const GAINS: [i32; 4] = [0, 6, 12, 18];
/// The jitter-buffer size (frames) the last stream settled on; the next stream starts there. Kept in bin\mic.json.
static LEARNED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(MIN_TARGET);
/// Recent peak in tenths of a dBFS, for the deck's level bar.
static LEVEL: AtomicI32 = AtomicI32::new(-900);

fn gain_file() -> std::path::PathBuf { crate::config::dir().join("mic.json") }

/// Loads the saved boost and learned buffer size (called once at startup).
pub fn load_gain() {
    let v: serde_json::Value = std::fs::read_to_string(gain_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    GAIN_DB.store(v["gainDb"].as_i64().unwrap_or(0) as i32, Ordering::SeqCst);
    let learned = v["bufferFrames"].as_u64().map_or(MIN_TARGET, |f| f as usize).clamp(MIN_TARGET, MAX_TARGET);
    LEARNED.store(learned, Ordering::SeqCst);
}

fn save() {
    let v = serde_json::json!({ "gainDb": GAIN_DB.load(Ordering::SeqCst), "bufferFrames": LEARNED.load(Ordering::SeqCst) });
    let _ = std::fs::write(gain_file(), v.to_string());
}

pub fn set_gain(db: i32) {
    if !GAINS.contains(&db) { return; }
    GAIN_DB.store(db, Ordering::SeqCst);
    save();
}

/// Remembers the buffer size the stream has settled on.
fn learn(target: usize) {
    if LEARNED.swap(target, Ordering::SeqCst) != target { save(); }
}

/// Gain, then a soft knee above 70 % of full scale.
fn boost(s: i16, g: f32) -> i16 {
    let x = f32::from(s) / 32768.0 * g;
    let a = x.abs();
    let y = if a <= 0.7 { a } else { 0.7 + 0.3 * ((a - 0.7) / 0.3).tanh() };
    (y.copysign(x) * 32767.0) as i16
}

/// The state event's `phoneMic` block.
pub fn block() -> serde_json::Value {
    serde_json::json!({
        "state": if ACTIVE.load(Ordering::SeqCst) { "live" } else { "off" },
        "muted": MUTED.load(Ordering::SeqCst),
        "level": f64::from(LEVEL.load(Ordering::Relaxed)) / 10.0,
        // the gadget only records while an app on this PC is listening to the microphone
        "wanted": WANTED.load(Ordering::Relaxed),
        "gainDb": GAIN_DB.load(Ordering::Relaxed),
    })
}

pub fn log(msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::config::dir().join("mic.log")) {
        let _ = writeln!(f, "{} {msg}", crate::now_ms() / 1000);
    }
}

/// The first render endpoint whose name starts with one of TARGETS, in that order of preference.
fn target() -> Option<(IMMDevice, String)> {
    // SAFETY: plain COM calls on this thread (COM initialised by the caller).
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let list = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
        let mut found: Vec<(usize, IMMDevice, String)> = Vec::new();
        for i in 0..list.GetCount().unwrap_or(0) {
            let Ok(dev) = list.Item(i) else { continue };
            let name = dev.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&PKEY_FRIENDLY_NAME)).map(|v| v.to_string()).unwrap_or_default();
            if let Some(rank) = TARGETS.iter().position(|t| name.starts_with(t)) {
                found.push((rank, dev, name));
            }
        }
        found.sort_by_key(|f| f.0);
        found.into_iter().next().map(|(_, d, n)| (d, n))
    }
}

/// Receives the phone's packets forever (its own thread); playback runs on another thread while packets arrive.
pub fn run(token: std::sync::Arc<str>) {
    let sock = match UdpSocket::bind(("0.0.0.0", PORT)) {
        Ok(s) => s,
        Err(e) => return log(&format!("mic port {PORT} unavailable: {e}")),
    };
    std::thread::spawn(playout);
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, token.as_bytes());
    let mut buf = [0u8; 2048];
    // longest wait between two packets, logged every 30 s while streaming (Wi-Fi delivery, not playback)
    let (mut prev_rx, mut max_gap, mut gap_report) = (Instant::now(), Duration::ZERO, Instant::now());
    loop {
        let Ok((n, _)) = sock.recv_from(&mut buf) else { continue };
        if n != PACKET { continue; }
        let (body, tag) = buf[..n].split_at(BODY);
        let want = ring::hmac::sign(&key, body);
        if want.as_ref()[..16].iter().zip(tag).fold(0u8, |acc, (a, b)| acc | (a ^ b)) != 0 { continue; }
        let session = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        let seq = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
        let g = 10f32.powf(GAIN_DB.load(Ordering::Relaxed) as f32 / 20.0);
        let muted = MUTED.load(Ordering::Relaxed);
        let mut samples: Vec<i16> = body[8..].chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect();
        if g != 1.0 { for s in samples.iter_mut() { *s = boost(*s, g); } }
        let peak = samples.iter().map(|s| i32::from(*s).abs()).max().unwrap_or(0);
        if muted { samples.fill(0); }
        let now = Instant::now();
        let mut j = JB.lock().unwrap();
        if session != j.session {
            // one phone at a time, and only a newer stream (session = the phone's clock in seconds), so recorded
            // packets of an old stream can't be replayed
            if session < j.session || j.last_rx.is_some_and(|t| now - t < IDLE) { continue; }
            j.session = session;
            j.frames.clear();
            prev_rx = now;
        }
        j.frames.insert(seq, samples);
        j.last_rx = Some(now);
        max_gap = max_gap.max(now - prev_rx);
        prev_rx = now;
        if gap_report.elapsed().as_secs() >= 30 {
            log(&format!("30 s: longest gap between packets {} ms", max_gap.as_millis()));
            (max_gap, gap_report) = (Duration::ZERO, now);
        }
        while j.frames.len() > MAX { j.frames.pop_first(); }
        drop(j);
        let db = if peak > 0 { (200.0 * (peak as f64 / 32768.0).log10()) as i32 } else { -900 };
        let prev = LEVEL.load(Ordering::Relaxed);
        LEVEL.store(if db > prev { db } else { prev - 3 }, Ordering::Relaxed);
    }
}

fn receiving() -> bool { JB.lock().unwrap().last_rx.is_some_and(|t| t.elapsed() < IDLE) }

fn playout() {
    // SAFETY: once per thread, before COM use.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    loop {
        if !receiving() {
            ACTIVE.store(false, Ordering::SeqCst);
            LEVEL.store(-900, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        match target() {
            Some((dev, name)) => {
                log(&format!("streaming into {name}"));
                ACTIVE.store(true, Ordering::SeqCst);
                match render(&dev) {
                    Ok(()) => log("stream ended"),
                    Err(e) => { ACTIVE.store(false, Ordering::SeqCst); log(&format!("stopped: {e}")); std::thread::sleep(Duration::from_secs(1)); }
                }
            }
            None => {
                ACTIVE.store(false, Ordering::SeqCst); // the phone is sending, but nothing plays it: not "live"
                log("no Sonar Microphone endpoint and no VB-Cable: the gadget mic has nowhere to go");
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

/// Event-driven playback until the phone goes quiet.
fn render(dev: &IMMDevice) -> windows::core::Result<()> {
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: COM calls on live interfaces; the render buffer is written only within the frames GetBuffer granted.
    unsafe {
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        // Windows converts our 48 kHz mono PCM to the endpoint's mix format
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &format, None)?;
        let event = CreateEventW(None, false, false, None)?;
        client.SetEventHandle(event)?;
        let render: IAudioRenderClient = client.GetService()?;
        let size = client.GetBufferSize()?;
        client.Start()?;

        let mut cur: VecDeque<i16> = VecDeque::with_capacity(FRAME * 2);
        let mut prev_frame = vec![0i16; FRAME];
        let mut next: u32 = 0;
        let mut filling = true;
        let mut target = LEARNED.load(Ordering::SeqCst);
        let mut calm_since = Instant::now();
        let mut last = 0i16;
        let (mut underruns, mut concealed, mut skipped, mut repeated, mut tick) = (0usize, 0usize, 0usize, 0usize, 0usize);
        let mut last_report = Instant::now();
        let result = loop {
            WaitForSingleObject(event, 100);
            if !receiving() { break Ok(()); }
            let room = (size - client.GetCurrentPadding()?) as usize;
            if room == 0 { continue; }
            let buf = render.GetBuffer(room as u32)?;
            let out = std::slice::from_raw_parts_mut(buf.cast::<i16>(), room);
            let mut j = JB.lock().unwrap();
            for s in out.iter_mut() {
                if cur.is_empty() {
                    if filling && j.frames.len() >= target {
                        filling = false;
                        next = *j.frames.keys().next().unwrap();
                    }
                    if !filling {
                        while j.frames.first_key_value().is_some_and(|(k, _)| *k < next) { j.frames.pop_first(); }
                        // far behind (frames were dropped at MAX): jump to the oldest one we have
                        if let Some((&k, _)) = j.frames.first_key_value() { if k > next + 2 { next = k; } }
                        if let Some(f) = j.frames.remove(&next) {
                            cur.extend(&f);
                            prev_frame = f;
                        } else if j.frames.is_empty() {
                            underruns += 1;
                            filling = true;
                            target = (target + GROW).min(MAX_TARGET);
                            calm_since = Instant::now();
                            learn(target);
                        } else {
                            // a lost packet: the previous frame again, quieter each time
                            concealed += 1;
                            for v in prev_frame.iter_mut() { *v /= 2; }
                            cur.extend(&prev_frame);
                        }
                        next = next.wrapping_add(1);
                    }
                }
                if cur.is_empty() {
                    last = (i32::from(last) * 7 / 8) as i16;
                    *s = last;
                    continue;
                }
                tick += 1;
                let depth = j.frames.len();
                if depth > target + 4 && tick % DRIFT_EVERY == 0 && cur.len() > 1 { cur.pop_front(); skipped += 1; }
                if depth + 2 < target && tick % DRIFT_EVERY == 0 { *s = last; repeated += 1; continue; }
                let v = cur.pop_front().unwrap_or(last);
                *s = v;
                last = v;
            }
            let depth = j.frames.len();
            drop(j);
            if target > MIN_TARGET && calm_since.elapsed() >= SHRINK_AFTER {
                target -= 1;
                calm_since = Instant::now();
                learn(target);
            }
            render.ReleaseBuffer(room as u32, 0)?;
            if last_report.elapsed().as_secs() >= 30 {
                log(&format!("30 s: underruns {underruns}, lost frames concealed {concealed}, drift skipped {skipped}, repeated {repeated}, queue {} ms, target {} ms", depth * 10, target * 10));
                (underruns, concealed, skipped, repeated) = (0, 0, 0, 0);
                last_report = Instant::now();
            }
        };
        let _ = client.Stop();
        let _ = CloseHandle(event);
        result
    }
}