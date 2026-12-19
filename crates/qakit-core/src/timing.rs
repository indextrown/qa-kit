//! `QAKIT_TIMING=1`일 때 단계별 걸린 시간을 끝에 stderr로 내요 (`90_update_main.py` `enable_timing`, R12).
//!
//! 파이썬은 `TIMED_FUNCTIONS`의 함수를 감싸고, 여기서는 그 함수들이 [`span`]을 잡아요. 이식한 함수가 늘면
//! 같은 이름으로 `span`을 더해요.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

struct Timing {
    start: Instant,
    rows: Mutex<Vec<(f64, usize, String, f64)>>,
}

static TIMING: OnceLock<Timing> = OnceLock::new();
static DEPTH: AtomicUsize = AtomicUsize::new(0);

/// `QAKIT_TIMING`이 비어 있지 않으면 지금부터 재요.
pub fn enable_from_env() {
    if std::env::var_os("QAKIT_TIMING").is_some_and(|v| !v.is_empty()) {
        let _ = TIMING.set(Timing {
            start: Instant::now(),
            rows: Mutex::new(Vec::new()),
        });
    }
}

pub fn enabled() -> bool {
    TIMING.get().is_some()
}

/// 함수 하나가 도는 시간. 돌려받은 값을 버릴 때 한 줄로 남아요.
pub fn span(name: &str) -> Span {
    let started = TIMING.get().map(|t| {
        DEPTH.fetch_add(1, Ordering::SeqCst);
        (t.start.elapsed().as_secs_f64(), Instant::now())
    });
    Span {
        name: name.to_string(),
        started,
    }
}

pub struct Span {
    name: String,
    started: Option<(f64, Instant)>,
}

impl Drop for Span {
    fn drop(&mut self) {
        let (Some(timing), Some((at, began))) = (TIMING.get(), self.started) else {
            return;
        };
        let depth = DEPTH.fetch_sub(1, Ordering::SeqCst) - 1;
        let secs = began.elapsed().as_secs_f64();
        if let Ok(mut rows) = timing.rows.lock() {
            rows.push((at, depth, std::mem::take(&mut self.name), secs));
        }
    }
}

/// 끝날 때 한 번 불러요. 켜져 있지 않으면 아무것도 내지 않아요.
pub fn report() {
    let Some(timing) = TIMING.get() else { return };
    let total = timing.start.elapsed().as_secs_f64();
    eprintln!("\n── qakit 단계별 시간 (전체 {total:.2}초)");
    let mut rows = timing.rows.lock().map(|r| r.clone()).unwrap_or_default();
    rows.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    for (at, depth, name, secs) in rows {
        if secs >= 0.05 {
            eprintln!("  {at:6.2}s  {}{name} {secs:.2}초", "  ".repeat(depth));
        }
    }
}
