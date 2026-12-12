//! Optional frame timing for finding slow parts: set `ORIGIN_PROFILE=1` and
//! Origin prints the average time of each part once a second.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("ORIGIN_PROFILE").is_some())
}

thread_local! {
    static TIMES: RefCell<(Instant, BTreeMap<&'static str, (Duration, u32)>)> =
        RefCell::new((Instant::now(), BTreeMap::new()));
}

/// Runs `work` and counts its time under `name`.
pub fn time<R>(name: &'static str, work: impl FnOnce() -> R) -> R {
    if !enabled() {
        return work();
    }
    let start = Instant::now();
    let result = work();
    let spent = start.elapsed();
    TIMES.with_borrow_mut(|(since, times)| {
        let entry = times.entry(name).or_default();
        entry.0 += spent;
        entry.1 += 1;
        if since.elapsed() >= Duration::from_secs(1) {
            let line: Vec<String> = times
                .iter()
                .map(|(n, (d, c))| {
                    format!("{n} {:.2}ms x{c}", d.as_secs_f64() * 1000.0 / f64::from(*c))
                })
                .collect();
            eprintln!("frame parts: {}", line.join(" | "));
            times.clear();
            *since = Instant::now();
        }
    });
    result
}

/// With `ORIGIN_PROFILE=2` the app animates a selection by itself and every
/// frame is requested at once, so that the frame rate can be measured.
pub fn animate() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("ORIGIN_PROFILE").is_ok_and(|v| v == "2"))
}

/// Seconds between this call and the one before, for the frame period.
pub fn frame_period(name: &'static str) {
    if !enabled() {
        return;
    }
    thread_local! {
        static LAST: RefCell<Option<Instant>> = const { RefCell::new(None) };
    }
    let now = Instant::now();
    if let Some(last) = LAST.with_borrow_mut(|l| l.replace(now)) {
        time_value(name, now - last);
    }
}

fn time_value(name: &'static str, spent: Duration) {
    TIMES.with_borrow_mut(|(_, times)| {
        let entry = times.entry(name).or_default();
        entry.0 += spent;
        entry.1 += 1;
    });
}
