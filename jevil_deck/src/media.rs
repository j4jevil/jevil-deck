// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Now playing (Windows media sessions) and master volume: the `media` and `audio` blocks of the state event.

use serde_json::{Value, json};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

/// 100 ns ticks between 1601-01-01 (WinRT DateTime) and 1970-01-01.
const EPOCH_DIFF_TICKS: i64 = 116_444_736_000_000_000;

pub struct Media {
    manager: Option<SessionManager>,
    enumerator: Option<IMMDeviceEnumerator>,
}

/// "Brave", "Spotify.exe", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic" -> a short app name.
fn app_name(aumid: &str) -> String {
    let last = aumid.rsplit('!').next().unwrap_or(aumid);
    let base = last.strip_suffix(".exe").unwrap_or(last);
    let name = base.rsplit('.').next().filter(|_| aumid.contains('!')).unwrap_or_else(|| base.split('.').next().unwrap_or(base));
    let mut c = name.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A stable non-zero id per track with a thumbnail, so the panel fetches /api/art only when the track changes; 0 = none.
fn art_id(props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties) -> i64 {
    if props.Thumbnail().is_err() {
        return 0;
    }
    let key = [props.Title(), props.Artist(), props.AlbumTitle()].map(|r| r.map(|h| h.to_string()).unwrap_or_default()).join("\u{1f}");
    // FNV-1a, kept to 31 bits for the panel's number handling
    let h = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    (h & 0x7fff_ffff).max(1) as i64
}

impl Media {
    /// GET /api/art: the current track's thumbnail as (mime, bytes).
    pub fn art(&self) -> Option<(String, Vec<u8>)> {
        use windows::Storage::Streams::DataReader;
        let s = self.manager.as_ref()?.GetCurrentSession().ok()?;
        let props = s.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
        let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.get().ok()?;
        let size = u32::try_from(stream.Size().ok()?).ok()?;
        let mime = stream.ContentType().map(|h| h.to_string()).unwrap_or_default();
        let reader = DataReader::CreateDataReader(&stream).ok()?;
        reader.LoadAsync(size).ok()?.get().ok()?;
        let mut bytes = vec![0u8; size as usize];
        reader.ReadBytes(&mut bytes).ok()?;
        Some((if mime.is_empty() { "image/png".into() } else { mime }, bytes))
    }

    /// Needs COM initialised on the calling thread.
    pub fn new() -> Self {
        Self {
            manager: SessionManager::RequestAsync().and_then(|op| op.get()).ok(),
            // SAFETY: COM is initialised by the caller.
            enumerator: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
        }
    }

    pub fn media(&self, now_ms: i64) -> Value {
        let Some(session) = self.manager.as_ref().and_then(|m| m.GetCurrentSession().ok()) else { return Value::Null };
        let Ok(props) = session.TryGetMediaPropertiesAsync().and_then(|op| op.get()) else { return Value::Null };
        let playing = session.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).map(|s| s == Status::Playing).unwrap_or(false);
        let (mut pos, mut dur, mut can_seek) = (0i64, 0i64, false);
        if let Ok(t) = session.GetTimelineProperties() {
            let ms = |ts: windows::Foundation::TimeSpan| ts.Duration / 10_000;
            pos = t.Position().map(ms).unwrap_or(0);
            dur = t.EndTime().map(ms).unwrap_or(0) - t.StartTime().map(ms).unwrap_or(0);
            can_seek = dur > 0;
            if playing {
                if let Ok(at) = t.LastUpdatedTime() {
                    pos += (now_ms - (at.UniversalTime - EPOCH_DIFF_TICKS) / 10_000).max(0);
                }
            }
            pos = pos.clamp(0, dur.max(0));
        }
        let s = |r: windows::core::Result<windows::core::HSTRING>| r.map(|h| h.to_string()).unwrap_or_default();
        json!({
            "app": app_name(&s(session.SourceAppUserModelId())),
            "title": s(props.Title()),
            "artist": s(props.Artist()),
            "album": s(props.AlbumTitle()),
            "playing": playing,
            "posMs": pos,
            "durMs": dur,
            "artId": art_id(&props),
            "canSeek": can_seek,
            "ageMs": 0,
        })
    }

    fn endpoint(&self) -> Option<IAudioEndpointVolume> {
        // SAFETY: plain COM calls on a live enumerator.
        unsafe { self.enumerator.as_ref()?.GetDefaultAudioEndpoint(eRender, eConsole).ok()?.Activate(CLSCTX_ALL, None).ok() }
    }

    /// POST /api/volume: level=0..100, or op=mute|up|down. Answers the new `audio` block, or None when refused.
    pub fn set_volume(&self, level: Option<i64>, op: &str) -> Option<Value> {
        let ep = self.endpoint()?;
        // SAFETY: plain COM calls on a live endpoint.
        let ok = unsafe {
            let now = || ep.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            match (op, level) {
                ("mute", _) => ep.SetMute(!ep.GetMute().map(|b| b.as_bool()).unwrap_or(false), std::ptr::null()).is_ok(),
                ("up", _) => ep.SetMasterVolumeLevelScalar((now() + 0.05).min(1.0), std::ptr::null()).is_ok(),
                ("down", _) => ep.SetMasterVolumeLevelScalar((now() - 0.05).max(0.0), std::ptr::null()).is_ok(),
                (_, Some(l)) if (0..=100).contains(&l) => ep.SetMasterVolumeLevelScalar(l as f32 / 100.0, std::ptr::null()).is_ok(),
                _ => false,
            }
        };
        ok.then(|| self.audio())
    }

    /// POST /api/media/{action}: playpause, next, prev, pause, seek (ms) on the current media session.
    pub fn control(&self, action: &str, ms: Option<i64>, now_ms: i64) -> Option<Value> {
        let s = self.manager.as_ref()?.GetCurrentSession().ok()?;
        macro_rules! done {
            ($e:expr) => {
                $e.and_then(|op| op.get()).unwrap_or(false)
            };
        }
        let ok = match action {
            "playpause" => done!(s.TryTogglePlayPauseAsync()),
            "next" => done!(s.TrySkipNextAsync()),
            "prev" => done!(s.TrySkipPreviousAsync()),
            "pause" => done!(s.TryPauseAsync()),
            "seek" => {
                let t = s.GetTimelineProperties().ok()?;
                let start = t.StartTime().map(|d| d.Duration).unwrap_or(0);
                ms.is_some_and(|m| m >= 0) && done!(s.TryChangePlaybackPositionAsync(start + ms.unwrap_or(0) * 10_000))
            }
            _ => false,
        };
        ok.then(|| json!({ "ok": true, "media": self.media(now_ms) }))
    }

    pub fn audio(&self) -> Value {
        let volume = self.enumerator.as_ref().and_then(|e| {
            // SAFETY: plain COM calls on a live enumerator.
            unsafe {
                let dev = e.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
                let ep: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
                Some((ep.GetMasterVolumeLevelScalar().ok()?, ep.GetMute().ok()?.as_bool()))
            }
        });
        match volume {
            Some((v, muted)) => json!({ "volume": (v * 100.0).round() as i64, "muted": muted, "canControl": true }),
            None => json!({ "volume": null, "muted": false, "canControl": false }),
        }
    }
}