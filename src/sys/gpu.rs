//! Per-program GPU use from the "GPU Engine" performance counters (the same source Task Manager uses).

use std::collections::HashMap;
use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
};

const PDH_FMT_NOCAP100: u32 = 0x0000_8000;

pub struct GpuSampler {
    query: isize,
    counter: isize,
    primed: bool,
    /// Whole-card use in percent from the last sample (the busiest engine type, summed over programs).
    pub total: f32,
}

// The PDH handles are only used from the thread that owns the sampler.
unsafe impl Send for GpuSampler {}

impl GpuSampler {
    pub fn new() -> Option<Self> {
        unsafe {
            let mut q = 0isize;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q as *mut isize as _) != 0 {
                return None;
            }
            let path = crate::util::wide("\\GPU Engine(*)\\Utilization Percentage");
            let mut c = 0isize;
            if PdhAddEnglishCounterW(q as _, path.as_ptr(), 0, &mut c as *mut isize as _) != 0 {
                PdhCloseQuery(q as _);
                return None;
            }
            Some(Self { query: q, counter: c, primed: false, total: 0.0 })
        }
    }

    /// GPU use per process id, in percent (the busiest engine, like Task Manager shows).
    pub fn sample(&mut self) -> HashMap<u32, f32> {
        let mut out = HashMap::new();
        unsafe {
            if PdhCollectQueryData(self.query as _) != 0 {
                return out;
            }
            if !self.primed {
                self.primed = true;
                return out;
            }
            let mut size: u32 = 0;
            let mut count: u32 = 0;
            PdhGetFormattedCounterArrayW(self.counter as _, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, &mut size, &mut count, std::ptr::null_mut());
            if size == 0 {
                return out;
            }
            let mut buf = vec![0u8; size as usize];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(self.counter as _, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, &mut size, &mut count, items) != 0 {
                return out;
            }
            // pid -> engine type -> summed use
            let mut per: HashMap<u32, HashMap<String, f64>> = HashMap::new();
            for i in 0..count as usize {
                let it = &*items.add(i);
                if it.FmtValue.CStatus != 0 {
                    continue;
                }
                let v = it.FmtValue.Anonymous.doubleValue;
                if v <= 0.0 {
                    continue;
                }
                let mut len = 0;
                while *it.szName.add(len) != 0 {
                    len += 1;
                }
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, len));
                let Some(pid) = name.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|p| p.parse::<u32>().ok())
                else {
                    continue;
                };
                let eng = name.rsplit("engtype_").next().unwrap_or("").to_string();
                *per.entry(pid).or_default().entry(eng).or_default() += v;
            }
            let mut eng: HashMap<&str, f64> = HashMap::new();
            for m in per.values() {
                for (k, v) in m {
                    *eng.entry(k.as_str()).or_default() += v;
                }
            }
            self.total = eng.values().cloned().fold(0.0, f64::max).min(100.0) as f32;
            for (pid, m) in per {
                let mx = m.values().cloned().fold(0.0, f64::max);
                out.insert(pid, mx.min(100.0) as f32);
            }
        }
        out
    }
}

impl Drop for GpuSampler {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query as _) };
    }
}
