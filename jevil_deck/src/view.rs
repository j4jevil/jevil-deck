// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! The deck's screen view (watch only): one window or monitor, captured with Windows.Graphics.Capture, scaled to fit
//! the deck and sent as JPEG frames. A capture runs only while someone keeps asking for frames: after 3 s without a
//! request it stops, so nothing is captured while nobody watches. Each source has its own capture (two viewers of
//! different sources don't take turns restarting one), at most MAX_CAPTURES.
//!
//! States of one capture: started (first request) -> streaming (frames only when the picture changes) -> stopped
//! (idle 3 s, or its window closed: the next request says "closed"). A minimised window delivers no frames: requests
//! answer "minimised" until it is restored, and the deck waits instead of freezing on the last picture.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use serde_json::{Value, json};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, IWICImagingFactory, WICBitmapEncoderNoCache};
use windows::Win32::System::Com::StructuredStorage::{IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STREAM_SEEK_END, STREAM_SEEK_SET};
use windows::Win32::System::Variant::{VARIANT, VT_R4};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow};
use windows::core::{BOOL, Interface};

/// The largest frame sent: the deck is 2560 x 1440, half of that per side keeps text readable at a sane bitrate.
const MAX_W: u32 = 1600;
const MAX_H: u32 = 900;
/// Measured on a 4K terminal frame: 75 = 143 KB, 60 = 116 KB, 50 = 104 KB, 40 = 93 KB; text looks the same down to 60.
const QUALITY: u8 = 60;
const IDLE: Duration = Duration::from_secs(3);
const MAX_CAPTURES: usize = 3;
/// Frame rate cap: 25 fps while a game or media plays (context::moving), 10 fps otherwise (text, chats, terminals).
const FAST: Duration = Duration::from_millis(40);
const SLOW: Duration = Duration::from_millis(100);
fn min_gap(moving: bool) -> Duration { if moving { FAST } else { SLOW } }

/// Why a source can't be watched: code is for the deck (what to do next), text for people and the log.
#[derive(Debug, PartialEq)]
pub struct ViewError { pub code: &'static str, pub text: String }
fn err(code: &'static str, text: impl Into<String>) -> ViewError { ViewError { code, text: text.into() } }
fn failed(e: impl ToString) -> ViewError { err("failed", e.to_string()) }

/// Frame numbers are wall-clock ms (and always rising): a deck that kept its number across a hub restart still gets
/// the next frame instead of waiting for a counter to catch up.
fn next_seq(prev: u64, now_ms: u64) -> u64 { now_ms.max(prev + 1) }

struct Capture {
    src: String,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    winrt: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    asked: Instant,
    seq: u64,
    frames: u64,
    /// when the newest frame was made: the next one waits for min_gap
    made: Instant,
    /// Windows' own JPEG encoder (WIC): SIMD-optimised, several times faster than a pure-Rust one here
    wic: IWICImagingFactory,
    /// summed ms of each step (read back, shrink, encode) and bytes sent, for GET /api/view/status
    cost: [f64; 4],
    last: Option<Vec<u8>>,
    /// set by the item's Closed event (its own thread; no lock, so it can never wait on a request holding CAPTURES)
    gone: Arc<AtomicBool>,
}
// SAFETY: the D3D11 device is created without the single-threaded flag, so it is free-threaded; the WinRT objects are agile.
// All use goes through the CAPTURE mutex.
unsafe impl Send for Capture {}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

static CAPTURES: Mutex<Option<HashMap<String, Capture>>> = Mutex::new(None);

/// GET /api/view/sources: the monitors, then the open windows (the window switcher's list).
pub fn sources() -> Value {
    let windows = crate::wins::list()["windows"].as_array().cloned().unwrap_or_default().into_iter()
        .map(|w| json!({ "id": format!("w:{}", w["hwnd"]), "title": w["title"], "exe": w["exe"] })).collect::<Vec<_>>();
    let monitors = monitors().into_iter().enumerate().map(|(i, (_, r, primary))| json!({
        "id": format!("m:{i}"), "title": format!("Screen {}{}", i + 1, if primary { " (main)" } else { "" }),
        "w": r.right - r.left, "h": r.bottom - r.top, "primary": primary })).collect::<Vec<_>>();
    json!({ "monitors": monitors, "windows": windows })
}

fn monitors() -> Vec<(HMONITOR, RECT, bool)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: data is the &mut Vec passed below, alive for the whole EnumDisplayMonitors call.
        let out = unsafe { &mut *(data.0 as *mut Vec<(HMONITOR, RECT, bool)>) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        // SAFETY: m is a live monitor handle from the enumeration.
        if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
            out.push((m, info.rcMonitor, info.dwFlags & 1 != 0 /* MONITORINFOF_PRIMARY */));
        }
        true.into()
    }
    let mut out: Vec<(HMONITOR, RECT, bool)> = Vec::new();
    // SAFETY: the callback only touches out, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut out as *mut _ as isize)) };
    out
}

fn iconic(src: &str) -> bool {
    // SAFETY: plain query; a stale handle just answers false.
    src.strip_prefix("w:").and_then(|v| v.parse::<isize>().ok()).is_some_and(|h| unsafe { IsIconic(HWND(h as *mut _)) }.as_bool())
}

fn item(src: &str) -> Result<GraphicsCaptureItem, ViewError> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(failed)?;
    if let Some(h) = src.strip_prefix("w:").and_then(|v| v.parse::<isize>().ok()) {
        let hwnd = HWND(h as *mut _);
        // SAFETY: plain queries on a handle that may be stale (IsWindow says so).
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() { return Err(err("closed", "that window is closed")); }
        if iconic(src) { return Err(err("minimised", "minimised on the PC: restore it to watch")); }
        // SAFETY: a live top-level window handle.
        return unsafe { interop.CreateForWindow::<GraphicsCaptureItem>(hwnd) }.map_err(failed);
    }
    if let Some(i) = src.strip_prefix("m:").and_then(|v| v.parse::<usize>().ok()) {
        let Some((m, _, _)) = monitors().into_iter().nth(i) else { return Err(err("closed", "that screen is gone")) };
        // SAFETY: a live monitor handle from EnumDisplayMonitors.
        return unsafe { interop.CreateForMonitor::<GraphicsCaptureItem>(m) }.map_err(failed);
    }
    Err(err("unknown", "unknown source"))
}

fn start(src: &str) -> Result<Capture, ViewError> {
    let item = item(src)?;
    let e = failed;
    let (mut device, mut ctx) = (None, None);
    // SAFETY: out pointers to locals; a hardware device with BGRA support, as capture frames are BGRA.
    unsafe { D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)) }.map_err(e)?;
    let (device, ctx): (ID3D11Device, ID3D11DeviceContext) = (device.ok_or_else(|| failed("no device"))?, ctx.ok_or_else(|| failed("no device"))?);
    let dxgi: IDXGIDevice = device.cast().map_err(e)?;
    // SAFETY: a live DXGI device.
    let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }.map_err(e)?.cast().map_err(e)?;
    let size = item.Size().map_err(e)?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size).map_err(e)?;
    let session = pool.CreateCaptureSession(&item).map_err(e)?;
    let _ = session.SetIsBorderRequired(false); // Windows 11: no yellow frame around the watched window
    // a closed window ends the capture; the next request reports it
    let gone = Arc::new(AtomicBool::new(false));
    let flag = gone.clone();
    let _ = item.Closed(&TypedEventHandler::new(move |_, _| { flag.store(true, Ordering::Relaxed); Ok(()) }));
    session.StartCapture().map_err(e)?;
    // SAFETY: COM is initialised on every thread that serves frames (server::com_init).
    let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.map_err(e)?;
    Ok(Capture { src: src.to_string(), device, ctx, winrt, pool, session, size, asked: Instant::now(), seq: 0, frames: 0, made: Instant::now() - SLOW, wic, cost: [0.0; 4], last: None, gone })
}

/// The frame size that fits w x h into MAX_W x MAX_H without stretching or enlarging.
fn fit(w: u32, h: u32) -> (u32, u32) {
    let s = (MAX_W as f64 / w as f64).min(MAX_H as f64 / h as f64).min(1.0);
    (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))
}

/// BGRA rows (pitch bytes apart) averaged down to ow x oh BGR (the JPEG encoder's own order): each output pixel is the mean of the source area it covers.
/// Output rows are split across threads (each band is independent).
fn shrink(src: &[u8], pitch: usize, w: u32, h: u32, ow: u32, oh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (ow * oh * 3) as usize];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) as u32;
    let band = oh.div_ceil(threads);
    std::thread::scope(|s| {
        for (i, chunk) in out.chunks_mut((band * ow * 3) as usize).enumerate() {
            let first = i as u32 * band;
            s.spawn(move || shrink_rows(src, pitch, w, h, ow, oh, first, chunk));
        }
    });
    out
}

fn shrink_rows(src: &[u8], pitch: usize, w: u32, h: u32, ow: u32, oh: u32, first: u32, out: &mut [u8]) {
    for oy in first..first + (out.len() as u32 / (ow * 3)) {
        let (y0, y1) = ((oy * h / oh) as usize, (((oy + 1) * h / oh).max(oy * h / oh + 1)) as usize);
        for ox in 0..ow {
            let (x0, x1) = ((ox * w / ow) as usize, (((ox + 1) * w / ow).max(ox * w / ow + 1)) as usize);
            let (mut b, mut g, mut r) = (0u32, 0u32, 0u32);
            for y in y0..y1 {
                let row = &src[y * pitch..];
                for x in x0..x1 {
                    b += row[x * 4] as u32; g += row[x * 4 + 1] as u32; r += row[x * 4 + 2] as u32;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (((oy - first) * ow + ox) * 3) as usize;
            out[o] = (b / n) as u8; out[o + 1] = (g / n) as u8; out[o + 2] = (r / n) as u8;
        }
    }
}

/// BGR pixels to a JPEG at QUALITY, in memory.
fn encode(wic: &IWICImagingFactory, bgr: &[u8], w: u32, h: u32) -> windows::core::Result<Vec<u8>> {
    // SAFETY: COM calls on live objects; the property name and value outlive the Write call, and the read buffer is
    // exactly the stream's size.
    unsafe {
        let stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::empty)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut props): (Option<_>, Option<IPropertyBag2>) = (None, None);
        enc.CreateNewFrame(&mut frame, &mut props)?;
        let (frame, props) = (frame.ok_or_else(windows::core::Error::empty)?, props.ok_or_else(windows::core::Error::empty)?);
        let name = windows::core::w!("ImageQuality");
        let bag = PROPBAG2 { pstrName: windows::core::PWSTR(name.as_ptr() as *mut _), ..Default::default() };
        let mut q = VARIANT::default();
        (*q.Anonymous.Anonymous).vt = VT_R4;
        (*q.Anonymous.Anonymous).Anonymous.fltVal = QUALITY as f32 / 100.0;
        props.Write(1, &bag, &q)?;
        frame.Initialize(&props)?;
        frame.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WritePixels(h, w * 3, bgr)?;
        frame.Commit()?;
        enc.Commit()?;
        let mut len = 0u64;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut len))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; len as usize];
        stream.Read(out.as_mut_ptr() as *mut _, len as u32, None).ok()?;
        Ok(out)
    }
}

impl Capture {
    /// The newest frame as a JPEG, or None when nothing changed since the last one.
    fn grab(&mut self) -> Result<Option<Vec<u8>>, ViewError> {
        let e = failed;
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() { newest = Some(f); }
        let Some(frame) = newest else { return Ok(None) };
        let content = frame.ContentSize().map_err(e)?;
        if content.Width != self.size.Width || content.Height != self.size.Height {
            // the window was resized: new buffers, and the next frame comes at the new size
            self.size = content;
            self.pool.Recreate(&self.winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, content).map_err(e)?;
        }
        let tex: ID3D11Texture2D = unsafe { frame.Surface().map_err(e)?.cast::<IDirect3DDxgiInterfaceAccess>().map_err(e)?.GetInterface() }.map_err(e)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a live texture and a local out struct.
        unsafe { tex.GetDesc(&mut desc) };
        let (w, h) = ((content.Width.max(1) as u32).min(desc.Width), (content.Height.max(1) as u32).min(desc.Height));
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.MiscFlags = 0;
        let t0 = Instant::now();
        let mut staging = None;
        // SAFETY: a valid staging description and an out pointer to a local.
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut staging)) }.map_err(e)?;
        let staging = staging.ok_or_else(|| failed("no texture"))?;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: both textures belong to this device and have the same size and format; the mapping is read only
        // inside this block and released right after.
        let rgb = unsafe {
            self.ctx.CopyResource(&staging, &tex);
            self.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).map_err(e)?;
            let pitch = map.RowPitch as usize;
            let bytes = std::slice::from_raw_parts(map.pData as *const u8, pitch * h as usize);
            let (ow, oh) = fit(w, h);
            let t1 = Instant::now();
            self.cost[0] += (t1 - t0).as_secs_f64() * 1e3;
            let rgb = (shrink(bytes, pitch, w, h, ow, oh), ow, oh);
            self.ctx.Unmap(&staging, 0);
            self.cost[1] += t1.elapsed().as_secs_f64() * 1e3;
            rgb
        };
        let t2 = Instant::now();
        let jpeg = encode(&self.wic, &rgb.0, rgb.1, rgb.2).map_err(e)?;
        self.cost[2] += t2.elapsed().as_secs_f64() * 1e3;
        self.cost[3] += jpeg.len() as f64;
        Ok(Some(jpeg))
    }
}

/// GET /api/view/frame?src=&after=: the next frame of src newer than seq "after" (waits up to 1 s for one), as
/// (seq, jpeg). Ok(None) = nothing new yet (the picture did not change).
pub fn frame(src: &str, after: u64) -> Result<Option<(u64, Vec<u8>)>, ViewError> {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        {
            let mut all = CAPTURES.lock().map_err(|_| failed("busy"))?;
            let all = all.get_or_insert_with(HashMap::new);
            if all.get(src).is_some_and(|c| c.gone.load(Ordering::Relaxed)) {
                all.remove(src);
                return Err(err("closed", "that window is closed"));
            }
            if !all.contains_key(src) {
                // room for a new one: the capture asked for least recently goes
                while all.len() >= MAX_CAPTURES {
                    let oldest = all.iter().min_by_key(|(_, c)| c.asked).map(|(k, _)| k.clone()).expect("not empty");
                    all.remove(&oldest);
                }
                all.insert(src.to_string(), start(src)?);
            }
            let c = all.get_mut(src).expect("just inserted");
            c.asked = Instant::now();
            // too soon after the last frame: leave new ones in the pool (it keeps only the newest) and wait
            let due = c.made.elapsed() >= min_gap(crate::context::moving());
            match if due { c.grab() } else { Ok(None) } {
                Ok(Some(j)) => { c.seq = next_seq(c.seq, crate::now_ms() as u64); c.frames += 1; c.made = Instant::now(); c.last = Some(j); }
                Ok(None) => {}
                Err(e) => { all.remove(src); return Err(e); }
            }
            let c = all.get(src).expect("still there");
            if c.seq > after { return Ok(c.last.clone().map(|j| (c.seq, j))); }
        }
        if Instant::now() >= until {
            // no new picture for a second: a minimised window sends none, say so instead of leaving the deck frozen
            return if iconic(src) { Err(err("minimised", "minimised on the PC: restore it to watch")) } else { Ok(None) };
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// What is being watched right now (GET /api/view/status, and "watching" in GET /api/deck).
pub fn status() -> Value {
    let all = CAPTURES.lock().ok();
    let list: Vec<Value> = all.as_ref().and_then(|a| a.as_ref()).map(|a| a.values().map(|c| json!({
        "src": c.src, "frames": c.frames, "askedAgoMs": c.asked.elapsed().as_millis() as u64,
        "width": c.size.Width, "height": c.size.Height,
        "avg": (c.frames > 0).then(|| { let n = c.frames as f64; json!({ "readMs": c.cost[0] / n, "shrinkMs": c.cost[1] / n, "encodeMs": c.cost[2] / n, "kb": c.cost[3] / n / 1024.0 }) }) })).collect()).unwrap_or_default();
    json!({ "captures": list, "maxFps": 1000 / min_gap(crate::context::moving()).as_millis() as u64 })
}

/// Stops captures nobody asked for in IDLE (its own thread, started by main).
pub fn watch() {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if let Ok(mut all) = CAPTURES.lock() {
            if let Some(all) = all.as_mut() { all.retain(|_, c| c.asked.elapsed() <= IDLE); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_shape_and_never_enlarges() {
        assert_eq!(fit(2560, 1440), (1600, 900));
        assert_eq!(fit(3840, 1600), (1600, 667));
        assert_eq!(fit(800, 600), (800, 600));
    }

    #[test]
    fn full_rate_only_for_games_and_media() {
        assert_eq!(1000 / min_gap(true).as_millis(), 25);
        assert_eq!(1000 / min_gap(false).as_millis(), 10);
    }

    #[test]
    fn seq_rises_across_hub_restarts() {
        // a fresh hub starts from the clock, so a deck holding an old number still gets new frames
        assert_eq!(next_seq(0, 1_000), 1_000);
        assert_eq!(next_seq(1_000, 1_000), 1_001); // two frames in the same ms
        assert_eq!(next_seq(5_000, 4_000), 5_001); // the clock stepped back
    }

    #[test]
    fn encode_makes_a_jpeg_of_the_right_size() {
        // SAFETY: test thread COM setup and a factory call.
        let wic: IWICImagingFactory = unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap()
        };
        let j = encode(&wic, &vec![128u8; 64 * 32 * 3], 64, 32).unwrap();
        assert_eq!(&j[..2], &[0xFF, 0xD8]); // JPEG start
        assert_eq!(&j[j.len() - 2..], &[0xFF, 0xD9]); // and end, so the whole stream was read
        // the size sits in the SOF0 marker: height then width
        let sof = j.windows(2).position(|m| m == [0xFF, 0xC0]).unwrap();
        assert_eq!((u16::from_be_bytes([j[sof + 5], j[sof + 6]]), u16::from_be_bytes([j[sof + 7], j[sof + 8]])), (32, 64));
    }

    #[test]
    fn shrink_averages_areas() {
        // 2 x 2 BGRA -> 1 x 1: the mean of the four pixels
        let src = [0, 0, 100, 255, 0, 0, 200, 255, 10, 0, 0, 255, 30, 0, 0, 255];
        assert_eq!(shrink(&src, 8, 2, 2, 1, 1), vec![10, 0, 75]); // B, G, R
    }
}