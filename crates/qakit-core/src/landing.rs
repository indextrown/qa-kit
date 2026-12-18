//! 터치가 기기에 닿았는지 보기 (시뮬레이터 안 UIKit 로그). tapflow `packages/ios-agent/src/touchLanding.ts`(MIT)와 같은 방식이에요.
//!
//! UIKit 프로세스는 터치를 창에 보낼 때마다 `Sending UIEvent type: 0; subtype: 0; to window: …`를 남겨요 (앱 · SpringBoard 모두).
//! HID 터치(simtouch)가 조용히 무시되는 부팅(docs/private-apis.md "손가락처럼 누르기")에는 이 줄이 하나도 안 나와요.
//! 그래서 HID로 누른 뒤 이 줄이 왔는지로 "이 부팅에서 HID가 먹히는지"를 한 번 정하고, 먹히면 빠른 HID(약 90ms)를,
//! 아니면 상주 실행기의 이벤트 합성(약 350ms)을 써요([`crate::run::DirectTouch`]).
//!
//! 로그 줄기는 기기마다 하나(`xcrun simctl spawn <udid> log stream`)를 이 프로세스 안에서 나눠 써요.
//! 기기가 꺼지면 줄기가 끝나고, 다음에 물을 때 다시 띄워요.

use crate::base::children::FreshSignals;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::base::children;

/// 터치 전달 한 번마다 남는 줄의 앞부분.
pub const LANDING_PREFIX: &str = "Sending UIEvent type: 0; subtype: 0; to window:";

/// 기기 하나의 로그 줄기.
pub struct Landing {
    count: AtomicU64,
    ready: AtomicBool,
    dead: AtomicBool,
    child: Mutex<Option<Child>>,
    tracked: Mutex<Option<children::Tracked>>,
    wake: (Mutex<()>, Condvar),
}

impl Landing {
    /// 줄기를 띄워요. 실패하면 처음부터 끝난(`dead`) 줄기예요.
    fn spawn(udid: &str) -> Arc<Landing> {
        let me = Arc::new(Landing {
            count: AtomicU64::new(0),
            ready: AtomicBool::new(false),
            dead: AtomicBool::new(false),
            child: Mutex::new(None),
            tracked: Mutex::new(None),
            wake: (Mutex::new(()), Condvar::new()),
        });
        let predicate = format!("eventMessage BEGINSWITH \"{LANDING_PREFIX}\"");
        let spawned = Command::new("xcrun")
            .args(["simctl", "spawn", udid, "log", "stream"])
            .args(["--style", "ndjson", "--level", "debug", "--predicate"])
            .arg(predicate)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .fresh_signals()
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(_) => {
                me.dead.store(true, Ordering::SeqCst);
                return me;
            }
        };
        *me.tracked.lock().unwrap() = Some(children::track_group(child.id()));
        let stdout = child.stdout.take();
        *me.child.lock().unwrap() = Some(child);
        let reader = me.clone();
        std::thread::spawn(move || {
            if let Some(out) = stdout {
                for line in BufReader::new(out).lines() {
                    let Ok(line) = line else { break };
                    reader.feed(&line);
                }
            }
            reader.dead.store(true, Ordering::SeqCst);
            reader.ready.store(false, Ordering::SeqCst);
            reader.notify();
        });
        me
    }

    /// 줄 하나. 시작 안내(`Filtering the log data …`)가 오면 준비, 전달 줄이 오면 수를 올려요.
    fn feed(&self, line: &str) {
        if line.contains(LANDING_PREFIX) {
            self.count.fetch_add(1, Ordering::SeqCst);
            self.ready.store(true, Ordering::SeqCst);
            self.notify();
        } else if line.contains("Filtering the log data") {
            self.ready.store(true, Ordering::SeqCst);
        }
    }

    fn notify(&self) {
        let _guard = self.wake.0.lock().unwrap();
        self.wake.1.notify_all();
    }

    /// 줄기가 돌고 있어 물어볼 수 있는가 (띄운 뒤 1~2초 걸려요).
    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst) && !self.dead.load(Ordering::SeqCst)
    }

    pub fn dead(&self) -> bool {
        self.dead.load(Ordering::SeqCst)
    }

    /// 지금까지 본 전달 줄 수 — 보내기 전에 적어 두고 [`Landing::landed_since`]로 물어요.
    pub fn mark(&self) -> u64 {
        self.count.load(Ordering::SeqCst)
    }

    /// `mark` 뒤로 전달 줄이 왔는지, 안 왔으면 `timeout`까지 기다려요.
    pub fn landed_since(&self, mark: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.wake.0.lock().unwrap();
        loop {
            if self.count.load(Ordering::SeqCst) > mark {
                return true;
            }
            let now = Instant::now();
            if now >= deadline || self.dead.load(Ordering::SeqCst) {
                return false;
            }
            guard = self.wake.1.wait_timeout(guard, deadline - now).unwrap().0;
        }
    }

    /// 준비될 때까지 `timeout`만큼 기다려요.
    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while !self.ready() {
            if self.dead() || Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    fn stop(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.tracked.lock().unwrap().take();
        self.dead.store(true, Ordering::SeqCst);
    }
}

impl Drop for Landing {
    fn drop(&mut self) {
        self.stop();
    }
}

fn watchers() -> &'static Mutex<HashMap<String, Arc<Landing>>> {
    static W: OnceLock<Mutex<HashMap<String, Arc<Landing>>>> = OnceLock::new();
    W.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 기기의 로그 줄기 (없거나 끝났으면 새로 띄워요). 이 프로세스 안에서 나눠 써요.
pub fn for_device(udid: &str) -> Arc<Landing> {
    let mut map = watchers().lock().unwrap();
    if let Some(l) = map.get(udid).filter(|l| !l.dead()) {
        return l.clone();
    }
    let l = Landing::spawn(udid);
    map.insert(udid.to_string(), l.clone());
    l
}

/// 기기의 줄기를 끝내요 (앱 창을 닫을 때).
pub fn stop_device(udid: &str) {
    if let Some(l) = watchers().lock().unwrap().remove(udid) {
        l.stop();
    }
}

/// 이 프로세스가 띄운 줄기를 모두 끝내요 (`qakit mcp`가 끝날 때).
/// 목록이 전역이라 정상 종료로는 정리되지 않고(신호로 끝날 때만 `children::kill_all`), 남은 `log stream`은
/// 기기에 다음 터치가 들어와 줄을 쓰려다 파이프가 끊긴 걸 알 때까지 살아 있어요.
pub fn stop_all() {
    let all: Vec<Arc<Landing>> = watchers().lock().unwrap().drain().map(|(_, l)| l).collect();
    for l in all {
        l.stop();
    }
}

/// `QAKIT_HID`: `auto`(기본: 로그로 확인해 HID 먼저) · `off`(HID를 먼저 쓰지 않음, 예전 방식) · `on`(확인 없이 HID 먼저).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HidPolicy {
    Auto,
    Off,
    On,
}

pub fn hid_policy() -> HidPolicy {
    match std::env::var("QAKIT_HID").ok().as_deref() {
        Some("off") | Some("0") => HidPolicy::Off,
        Some("on") | Some("1") => HidPolicy::On,
        _ => HidPolicy::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare() -> Landing {
        Landing {
            count: AtomicU64::new(0),
            ready: AtomicBool::new(false),
            dead: AtomicBool::new(false),
            child: Mutex::new(None),
            tracked: Mutex::new(None),
            wake: (Mutex::new(()), Condvar::new()),
        }
    }

    #[test]
    fn counts_landing_lines() {
        let l = Arc::new(bare());
        assert!(!l.ready());
        l.feed("Filtering the log data using \"composedMessage BEGINSWITH …\"");
        assert!(l.ready());
        let m = l.mark();
        assert!(!l.landed_since(m, Duration::from_millis(10)));
        let w = l.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            w.feed(r#"{"eventMessage":"Sending UIEvent type: 0; subtype: 0; to window: <UIWindow: 0x1>; contextId: 0x2"}"#);
        });
        assert!(l.landed_since(m, Duration::from_secs(2)));
        t.join().unwrap();
        // 다른 줄은 세지 않아요.
        let m = l.mark();
        l.feed("getpwuid_r did not find a match for uid 501");
        l.feed(r#"{"eventMessage":"Sending UIEvent type: 0; subtype: 0; to windows: 1"}"#);
        assert!(!l.landed_since(m, Duration::from_millis(5)));
    }

    #[test]
    fn stop_all_ends_streams() {
        let l = Arc::new(bare());
        let child = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        *l.child.lock().unwrap() = Some(child);
        watchers()
            .lock()
            .unwrap()
            .insert("test-stop-all".into(), l.clone());
        stop_all();
        assert!(l.dead());
        assert!(!watchers().lock().unwrap().contains_key("test-stop-all"));
        // SAFETY: 신호 0은 살아 있는지만 봐요. 끝내고 거뒀으니 없어야 해요.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }
}
