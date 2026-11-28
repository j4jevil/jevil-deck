// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! PC telemetry: the `pc` block of Jevil Deck's /api/stream state event.

use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};
use serde_json::{Value, json};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::{PCWSTR, w};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const DRIVE_FIXED: u32 = 3;

pub struct Sampler {
    nvml: Option<Nvml>,
    cpu_name: String,
    last_cpu: (u64, u64),
    last_net: (u64, u64, u64),
}

fn round(v: f64, places: i32) -> f64 {
    let m = 10f64.powi(places);
    (v * m).round() / m
}

fn ft(f: FILETIME) -> u64 {
    (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
}

fn cpu_times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: three valid out-pointers to stack FILETIMEs.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok();
    (ft(idle), ft(kernel) + ft(user))
}

fn cpu_name() -> String {
    let mut buf = [0u16; 128];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: buf and len describe a valid writable buffer.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r.is_err() {
        return String::new();
    }
    let n = (len as usize / 2).saturating_sub(1);
    String::from_utf16_lossy(&buf[..n]).trim().to_string()
}

/// Bytes in/out summed over hardware interfaces that are up.
fn net_octets() -> (u64, u64) {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: GetIfTable2 allocates the table; it is freed below with FreeMibTable.
    if unsafe { GetIfTable2(&mut table) }.is_err() || table.is_null() {
        return (0, 0);
    }
    let (mut rx, mut tx) = (0u64, 0u64);
    // SAFETY: the table holds NumEntries rows laid out contiguously from Table[0].
    unsafe {
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for r in rows {
            let hardware = r.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
            if hardware && r.OperStatus == IfOperStatusUp {
                rx += r.InOctets;
                tx += r.OutOctets;
            }
        }
        FreeMibTable(table.cast());
    }
    (rx, tx)
}

fn disks() -> Value {
    // SAFETY: plain query.
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = char::from(b'A' + i as u8);
        let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
        let root = PCWSTR(root.as_ptr());
        // SAFETY: root is a NUL-terminated wide string that outlives both calls.
        if unsafe { GetDriveTypeW(root) } != DRIVE_FIXED {
            continue;
        }
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: valid out-pointers.
        if unsafe { GetDiskFreeSpaceExW(root, None, Some(&mut total), Some(&mut free)) }.is_ok() {
            out.push(json!({
                "name": format!("{letter}:"),
                "usedGb": ((total - free) as f64 / GIB).round(),
                "totalGb": (total as f64 / GIB).round(),
            }));
        }
    }
    Value::Array(out)
}

impl Sampler {
    pub fn new() -> Self {
        let (rx, tx) = net_octets();
        Self {
            nvml: Nvml::init().ok(),
            cpu_name: cpu_name(),
            last_cpu: cpu_times(),
            // SAFETY: plain query.
            last_net: (rx, tx, unsafe { GetTickCount64() }),
        }
    }

    fn cpu_load(&mut self) -> f64 {
        let (idle, busy_total) = cpu_times();
        let (d_idle, d_total) = (idle - self.last_cpu.0, busy_total - self.last_cpu.1);
        self.last_cpu = (idle, busy_total);
        if d_total == 0 { 0.0 } else { round(100.0 * (1.0 - d_idle as f64 / d_total as f64), 1) }
    }

    fn net_rates(&mut self) -> (f64, f64) {
        let (rx, tx) = net_octets();
        // SAFETY: plain query.
        let now = unsafe { GetTickCount64() };
        let secs = (now - self.last_net.2) as f64 / 1000.0;
        let rates = if secs > 0.0 {
            ((rx.saturating_sub(self.last_net.0) as f64 / secs).round(), (tx.saturating_sub(self.last_net.1) as f64 / secs).round())
        } else {
            (0.0, 0.0)
        };
        self.last_net = (rx, tx, now);
        rates
    }

    fn gpus(&self) -> Vec<Value> {
        let Some(nvml) = &self.nvml else { return Vec::new() };
        let driver = nvml.sys_driver_version().unwrap_or_default();
        let count = nvml.device_count().unwrap_or(0);
        (0..count)
            .filter_map(|i| nvml.device_by_index(i).ok())
            .map(|d| {
                let power = d.power_usage().ok().map(|mw| round(f64::from(mw) / 1000.0, 2));
                let limit = d.enforced_power_limit().ok().map(|mw| (f64::from(mw) / 1000.0).round());
                let mem = d.memory_info().ok();
                json!({
                    "name": d.name().unwrap_or_default(),
                    "util": d.utilization_rates().ok().map(|u| u.gpu),
                    "temp": d.temperature(TemperatureSensor::Gpu).ok(),
                    "power": power,
                    "powerLimit": limit,
                    "vramUsed": mem.as_ref().map(|m| m.used as f64 / GIB),
                    "vramTotal": mem.as_ref().map(|m| m.total as f64 / GIB),
                    "fan": d.fan_speed(0).ok(),
                    "clock": d.clock_info(Clock::Graphics).ok(),
                    "vendor": "nvidia",
                    "source": "nvml",
                    "integrated": false,
                    "hotSpot": null,
                    "memTemp": null,
                    "memClock": d.clock_info(Clock::Memory).ok(),
                    "sharedUsed": null,
                    "sharedTotal": null,
                    "powerPct": power.zip(limit).map(|(p, l)| round(100.0 * p / l, 1)),
                    "fanRpm": d.fan_speed_rpm(0).ok(),
                    "tempMax": d.temperature_threshold(TemperatureThreshold::GpuMax).ok(),
                    "driver": driver,
                })
            })
            .collect()
    }

    pub fn sample(&mut self, seq: u64, run_id: &str) -> Value {
        let mut mem = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: dwLength is set as the API requires.
        unsafe { GlobalMemoryStatusEx(&mut mem) }.ok();
        let (down, up) = self.net_rates();
        let gpus = self.gpus();
        json!({
            "cpu": self.cpu_load(),
            "cpuTemp": null,
            "cpuName": self.cpu_name,
            "ramUsedGb": round((mem.ullTotalPhys - mem.ullAvailPhys) as f64 / GIB, 1),
            "ramTotalGb": round(mem.ullTotalPhys as f64 / GIB, 0),
            "gpu": gpus.first().cloned().unwrap_or(Value::Null),
            "netDownBps": down,
            "netUpBps": up,
            "disks": disks(),
            // SAFETY: plain query.
            "uptimeSec": unsafe { GetTickCount64() } / 1000,
            "gpus": gpus,
            "cpuPower": null,
            "seq": seq,
            "runId": run_id,
        })
    }
}