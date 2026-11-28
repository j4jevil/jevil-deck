// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Which apps hold GPU memory right now (the deck's "On the GPU" tile: ComfyUI, llama.cpp, Ollama, Whisper ...).
//! NVML reports per-process memory as N/A under Windows' WDDM, so this reads Windows' own counter
//! \\GPU Process Memory(*)\\Dedicated Usage, which works for any GPU vendor.

use serde_json::{Value, json};
use std::collections::HashMap;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Performance::*;
use windows::core::w;

/// Apps under this much dedicated memory are left out (the desktop itself holds a little in many processes).
const MIN_BYTES: u64 = 256 << 20;

/// [{name, pid, mb}], largest first.
pub fn list() -> Value {
    let by_pid = sample();
    let names = names();
    let mut out: Vec<(String, u32, u64)> = by_pid.into_iter().filter(|(_, b)| *b >= MIN_BYTES)
        .map(|(pid, b)| (names.get(&pid).cloned().unwrap_or_else(|| format!("pid {pid}")), pid, b)).collect();
    out.sort_by(|a, b| b.2.cmp(&a.2));
    Value::Array(out.into_iter().take(8).map(|(n, pid, b)| json!({ "name": friendly(&n), "pid": pid, "mb": b >> 20 })).collect())
}

/// Per process, summed over GPUs. A process whose reading is more than its whole GPU has in use is dropped: Windows
/// reports such impossible values for a few system processes (measured: the NVIDIA overlay at 849 GB, dwm at 6.6 GB,
/// with 2.4 GB in use on the card).
fn sample() -> HashMap<u32, u64> {
    let adapters: HashMap<String, i64> = read(w!("\\GPU Adapter Memory(*)\\Dedicated Usage")).into_iter().collect();
    let mut out = HashMap::new();
    for (name, v) in read(w!("\\GPU Process Memory(*)\\Dedicated Usage")) {
        let Some(rest) = name.strip_prefix("pid_") else { continue };
        let Some((pid, luid)) = rest.split_once('_') else { continue };
        let Ok(pid) = pid.parse::<u32>() else { continue };
        if adapters.get(luid).is_none_or(|total| v <= 0 || v > *total) { continue; }
        *out.entry(pid).or_insert(0) += v as u64;
    }
    out
}

/// One counter's instances: (instance name, value).
fn read(path: windows::core::PCWSTR) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    // SAFETY: PDH calls on a query opened and closed here; the buffer is sized by PDH's own first call.
    unsafe {
        let mut q = PDH_HQUERY::default();
        if PdhOpenQueryW(None, 0, &mut q) != 0 { return out; }
        let mut c = PDH_HCOUNTER::default();
        if PdhAddEnglishCounterW(q, path, 0, &mut c) == 0 && PdhCollectQueryData(q) == 0 {
            let (mut size, mut count) = (0u32, 0u32);
            let _ = PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut size, &mut count, None);
            let mut buf = vec![0u8; size as usize];
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if size > 0 && PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut size, &mut count, Some(items)) == 0 {
                for i in 0..count as usize {
                    let it = &*items.add(i);
                    out.push((it.szName.to_string().unwrap_or_default(), it.FmtValue.Anonymous.largeValue));
                }
            }
        }
        let _ = PdhCloseQuery(q);
    }
    out
}

fn names() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    // SAFETY: a process snapshot walked with a correctly sized entry, then closed.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]);
            out.insert(e.th32ProcessID, n);
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
    out
}

/// Known AI runtimes by their exe; anything else shows its exe name without ".exe".
fn friendly(exe: &str) -> String {
    let stem = exe.trim_end_matches(".exe").trim_end_matches(".EXE");
    match stem.to_ascii_lowercase().as_str() {
        "python" | "pythonw" => "Python (ComfyUI, Whisper …)".into(),
        "ollama" | "ollama_llama_server" => "Ollama".into(),
        "llama-server" | "llama-cli" => "llama.cpp".into(),
        "lm studio" | "lms" => "LM Studio".into(),
        "koboldcpp" => "KoboldCpp".into(),
        _ => stem.to_string(),
    }
}