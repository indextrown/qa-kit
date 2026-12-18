//! 라이브 화면 (`86_ui_server.py`의 `live_*` · `h264_*`, `15_android.py`의 `android_live_runner` · `android_h264_cmd`).
//!
//! - [`Live`]: JPEG 프레임 줄기. iOS는 `simscreen`, 안드로이드는 `qakit android frames`가 [길이 4바이트 + JPEG]를 내보내요.
//!   크게 바뀐 때(`changedAt`)와 최근 2초 fps를 세요.
//! - [`H264`]: 안드로이드 `screenrecord` H.264(Annex-B). 새로 보는 쪽이 바로 풀 수 있게 SPS · PPS와 마지막 IDR부터를 들고 있어요.
//! - 둘 다 보는 쪽([`Viewer`])이 30초 동안 없으면 스스로 끝내요.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::base::{self, children, Fail, Workspace};
use crate::py::Json;

/// 보는 쪽이 없을 때 이만큼 지나면 끝내요.
pub const IDLE: Duration = Duration::from_secs(30);

fn now() -> f64 {
    base::unix_now()
}

fn spawn_tracked(mut cmd: Command, stderr: bool) -> std::io::Result<(Child, children::Tracked)> {
    children::fresh(&mut cmd);
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()?;
    let t = children::track(child.id());
    Ok((child, t))
}

fn terminate(pid: u32) {
    // 0 · 음수로 바뀌는 값은 그룹 · 모든 프로세스를 뜻해서 보내지 않아요.
    if pid == 0 || pid > i32::MAX as u32 {
        return;
    }
    // SAFETY: 우리가 띄운 자식이에요.
    unsafe {
        libc::kill(pid as i32, libc::SIGTERM);
    }
}

// ─────────────── 안드로이드 명령 ───────────────

/// 상주 실행기를 띄우지 못한 까닭.
#[derive(Debug)]
pub enum RunnerError {
    /// 다른 실행이 기기를 쓰는 중 — 잠깐 뒤 다시 (실패 기록은 5초만).
    Busy(String),
    Fail(Fail),
}

/// 라이브 화면용 상주 실행기 (`android_live_runner`). 이미 떠 있으면 그대로, 없으면 앱을 다시 켜지 않고 띄워요.
pub fn android_live_runner(ws: &Workspace, serial: &str) -> Result<Json, RunnerError> {
    use crate::run;
    if let Some(st) = run::serve_load(serial) {
        let ok = st.get_str("workspace") == Some(&ws.root.display().to_string())
            && st.get_str("runnerHash") == Some(&crate::android::android_runner_hash())
            && run::serve_same_app(ws, &st)
            && st.get("framePort").is_some_and(Json::truthy)
            && run::serve_alive(&st);
        if ok {
            return Ok(st);
        }
    }
    // 다른 실행(qakit run · do · build-app)이 실행기를 띄우거나 쓰는 중이면 건드리지 않아요 — 서로 번갈아 "Process crashed"가 나요.
    if let Some(busy) = crate::device::device_busy(serial) {
        return Err(RunnerError::Busy(format!(
            "다른 실행이 기기를 쓰는 중 — 끝나면 화면이 다시 나옵니다 ({busy})"
        )));
    }
    let mut ws = ws.clone();
    let _lock =
        crate::device::sim_lock(&mut ws, "qakit ui 라이브 화면").map_err(RunnerError::Fail)?;
    run::serve_stop(serial, None, true, false);
    crate::android::android_serve_start(&ws, serial, 1800, false).map_err(RunnerError::Fail)
}

/// 라이브 화면 H.264 명령 (`android_h264_cmd`): 기기의 화면 녹화 인코더가 화면 버퍼를 바로 인코딩해 Annex-B로 내보내요.
/// 크기는 긴 변 `live_frame_size`, 인코더가 받도록 16의 배수예요.
pub fn android_h264_cmd(serial: &str) -> base::Result<Vec<String>> {
    let (w, h) = crate::android::android_display_size(serial)?;
    let scale = (crate::android::live_frame_size("android") as f64 / w.max(h) as f64).min(1.0);
    let fit = |v: i64| 16.max((v as f64 * scale) as i64 / 16 * 16);
    let adb = crate::android::require_tool("adb")?;
    Ok([
        adb.as_str(),
        "-s",
        serial,
        "exec-out",
        "screenrecord",
        "--output-format=h264",
        "--size",
        &format!("{}x{}", fit(w), fit(h)),
        "--bit-rate",
        "8000000",
        "--time-limit",
        "0",
        "-",
    ]
    .map(String::from)
    .to_vec())
}

// ─────────────── JPEG 프레임 줄기 ───────────────

/// 프레임 도구를 띄우는 방법. 실패면 (까닭, 다시 시도하지 않을 초).
pub type Launcher = Box<dyn Fn() -> Result<Command, (String, f64)> + Send + Sync>;

#[derive(Default)]
struct LiveState {
    pid: Option<u32>,
    gen: u64,
    frame: Option<Arc<Vec<u8>>>,
    seq: u64,
    clients: usize,
    idle_since: f64,
    frames: Vec<f64>,
    changed_at: f64,
    base_size: usize,
    error: Option<String>,
    /// 이 시각까지는 다시 띄우지 않아요.
    retry_at: f64,
}

/// JPEG 프레임 줄기 하나 (창마다).
pub struct Live {
    launcher: Launcher,
    idle: Duration,
    state: Mutex<LiveState>,
    cond: Condvar,
}

/// 보는 쪽 하나. 놓으면(`Drop`) 보는 수를 줄이고 쉬기 시작한 시각을 적어요.
pub struct Viewer<'a> {
    live: &'a Live,
    seq: u64,
}

impl Live {
    /// 시뮬레이터 · 에뮬레이터 화면. `program`은 `qakit android frames`를 띄울 qakit 바이너리예요.
    pub fn for_device(ws: &Workspace, udid: &str, program: std::path::PathBuf) -> Live {
        let (ws, udid) = (ws.clone(), udid.to_string());
        let launcher: Launcher = if ws.platform == "android" {
            Box::new(move || {
                let st = android_live_runner(&ws, &udid).map_err(|e| match e {
                    RunnerError::Busy(why) => (why, 5.0),
                    RunnerError::Fail(_) => (
                        "상주 실행기를 띄우지 못함 (터미널 출력 확인)".to_string(),
                        30.0,
                    ),
                })?;
                let mut c = Command::new(&program);
                c.args([
                    "android",
                    "frames",
                    "--port",
                    &st.get("framePort").map(Json::py_str).unwrap_or_default(),
                ]);
                Ok(c)
            })
        } else {
            Box::new(move || {
                let tool = crate::build::ensure_simscreen()
                    .ok_or(("실시간 화면 도구 빌드 실패".to_string(), 30.0))?;
                // 60: 하드웨어 JPEG라 화면이 움직일 때 시뮬레이터 그리기 속도를 따라가요 (안 움직이면 2초에 한 장).
                let mut c = Command::new(tool);
                let width = crate::android::live_frame_size("ios").to_string();
                c.args([
                    udid.as_str(),
                    "--fps",
                    "60",
                    "--width",
                    &width,
                    "--quality",
                    "0.7",
                ]);
                Ok(c)
            })
        };
        Live::new(launcher, IDLE)
    }

    pub fn new(launcher: Launcher, idle: Duration) -> Live {
        Live {
            launcher,
            idle,
            state: Mutex::new(LiveState::default()),
            cond: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, LiveState> {
        self.state.lock().unwrap()
    }

    pub fn running(&self) -> bool {
        self.lock().pid.is_some()
    }

    /// 프레임 도구를 띄워요 (`live_start`). 안 되면 까닭 — 정해진 동안은 다시 시도하지 않아요.
    pub fn start(self: &Arc<Self>) -> Result<(), String> {
        {
            let st = self.lock();
            if st.pid.is_some() {
                return Ok(());
            }
            if let Some(e) = &st.error {
                if now() < st.retry_at {
                    return Err(e.clone());
                }
            }
        }
        let fail = |why: String, secs: f64| {
            let mut st = self.lock();
            st.error = Some(why.clone());
            st.retry_at = now() + secs;
            why
        };
        let cmd = (self.launcher)().map_err(|(why, secs)| fail(why, secs))?;
        let (mut child, tracked) =
            spawn_tracked(cmd, true).map_err(|e| fail(e.to_string(), 30.0))?;
        let gen = {
            let mut st = self.lock();
            st.gen += 1;
            st.pid = Some(child.id());
            st.error = None;
            st.frame = None;
            st.idle_since = now();
            st.gen
        };
        let err = child.stderr.take().map(|mut e| {
            std::thread::spawn(move || {
                let mut s = Vec::new();
                let _ = e.read_to_end(&mut s);
                String::from_utf8_lossy(&s).into_owned()
            })
        });
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            let _tracked = tracked;
            let mut out = child.stdout.take().unwrap();
            me.read_frames(&mut out, Some(child.id()));
            let code = child.wait().map(|s| {
                use std::os::unix::process::ExitStatusExt;
                s.code().unwrap_or_else(|| -s.signal().unwrap_or(0))
            });
            let err = err.and_then(|h| h.join().ok()).unwrap_or_default();
            let mut st = me.lock();
            if st.gen == gen {
                st.pid = None;
                let code = code.unwrap_or(-1);
                // 스스로 멈춤 = 실패 (비공개 API가 바뀌었거나 시뮬레이터 꺼짐).
                if code != 0 && code != -libc::SIGTERM {
                    let line = crate::py::splitlines(&err)
                        .into_iter()
                        .find(|l| l.starts_with("simscreen:") || l.starts_with("androidframes:"));
                    st.error = Some(
                        line.map(String::from)
                            .unwrap_or_else(|| format!("종료 코드 {code}")),
                    );
                    st.retry_at = now() + 30.0;
                }
            }
            drop(st);
            me.cond.notify_all();
        });
        Ok(())
    }

    fn read_frames(&self, out: &mut impl Read, pid: Option<u32>) {
        let mut head = [0u8; 4];
        while out.read_exact(&mut head).is_ok() {
            let mut data = vec![0u8; u32::from_be_bytes(head) as usize];
            if out.read_exact(&mut data).is_err() {
                break;
            }
            let t = now();
            let mut st = self.lock();
            // '화면이 바뀜' = 마지막으로 크게 바뀐 화면보다 JPEG 크기가 2% 넘게 다름 (커서 깜박임 · 작은 움직임은 2% 미만).
            let base = st.base_size;
            if base == 0 || data.len().abs_diff(base) as f64 > base as f64 * 0.02 {
                st.changed_at = t;
                st.base_size = data.len();
            }
            st.frame = Some(Arc::new(data));
            st.seq += 1;
            st.frames.retain(|f| t - f < 2.0);
            st.frames.push(t);
            let idle = st.clients == 0 && t - st.idle_since > self.idle.as_secs_f64();
            drop(st);
            self.cond.notify_all();
            if idle {
                if let Some(pid) = pid {
                    terminate(pid);
                }
            }
        }
    }

    /// 지금 화면 상태 (`/api/stream-status`).
    pub fn status(&self) -> Json {
        let st = self.lock();
        let on = st.pid.is_some();
        let fps = if on {
            (st.frames.len() as f64 / 2.0 * 10.0).round() / 10.0
        } else {
            0.0
        };
        Json::from_pairs([
            ("running", Json::Bool(on)),
            (
                "error",
                if on {
                    Json::Null
                } else {
                    Json::opt_str(st.error.clone())
                },
            ),
            ("fps", if on { Json::Float(fps) } else { Json::int(0) }),
            (
                "changedAt",
                if on {
                    Json::Float(st.changed_at)
                } else {
                    Json::Null
                },
            ),
            ("now", Json::Float(now())),
        ])
    }

    /// 보기 시작해요. 놓을 때까지 쉬는 것으로 치지 않아요.
    pub fn watch(&self) -> Viewer<'_> {
        self.lock().clients += 1;
        self.cond.notify_all();
        Viewer { live: self, seq: 0 }
    }

    /// 첫 프레임까지 기다린 마지막 프레임 (스크린샷 대신, `grab_screen`).
    pub fn latest(&self, timeout: Duration) -> Option<Arc<Vec<u8>>> {
        let st = self.lock();
        let (st, _) = self
            .cond
            .wait_timeout_while(st, timeout, |s| s.frame.is_none() && s.pid.is_some())
            .unwrap();
        st.frame.clone()
    }

    /// 프레임 도구를 끝내요 (`live_stop`).
    pub fn stop(&self) {
        if let Some(pid) = self.lock().pid {
            terminate(pid);
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Viewer<'_> {
    /// 새 프레임이 오면 그 프레임, `timeout` 안에 안 오면 `Ok(None)`, 도구가 끝났으면 `Err(())`.
    #[allow(clippy::result_unit_err)]
    pub fn next(&mut self, timeout: Duration) -> Result<Option<Arc<Vec<u8>>>, ()> {
        let st = self.live.lock();
        let seq = self.seq;
        let (st, _) = self
            .live
            .cond
            .wait_timeout_while(st, timeout, |s| s.seq == seq && s.pid.is_some())
            .unwrap();
        if st.pid.is_none() {
            return Err(());
        }
        if st.seq == seq {
            return Ok(None);
        }
        self.seq = st.seq;
        Ok(st.frame.clone())
    }
}

impl Drop for Viewer<'_> {
    fn drop(&mut self) {
        let mut st = self.live.lock();
        st.clients -= 1;
        st.idle_since = now();
    }
}

// ─────────────── H.264 줄기 (안드로이드) ───────────────

#[derive(Default)]
struct H264State {
    pid: Option<u32>,
    gen: u64,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    gop: Vec<(u64, Arc<Vec<u8>>)>,
    seq: u64,
    clients: usize,
    idle_since: f64,
    error: Option<String>,
}

/// H.264 명령 · 끝난 뒤 기기 쪽 정리 명령.
pub struct H264Source {
    pub command: Box<dyn Fn() -> Result<Command, String> + Send + Sync>,
    pub cleanup: Box<dyn Fn() + Send + Sync>,
}

/// 안드로이드 라이브 화면 H.264.
pub struct H264 {
    source: H264Source,
    idle: Duration,
    watch_every: Duration,
    state: Mutex<H264State>,
    cond: Condvar,
}

/// H.264 보는 쪽 하나.
pub struct H264Viewer<'a> {
    h: &'a H264,
    last: Option<u64>,
}

/// 다음 시작 코드를 기다리며 들고 있는 마지막 NAL (시작 코드를 뗀 것). 시작 코드뿐이면 None.
fn held_nal(buf: &[u8]) -> Option<Vec<u8>> {
    let body = buf
        .strip_prefix(&START_CODE[..])
        .or_else(|| buf.strip_prefix(&START_CODE[1..]))?;
    (!body.is_empty()).then(|| body.to_vec())
}

const START_CODE: [u8; 4] = [0, 0, 0, 1];

impl H264 {
    /// 에뮬레이터 `serial`의 `screenrecord`. 지난 서버가 남긴 기기 쪽 `screenrecord`를 먼저 정리해요.
    pub fn for_serial(serial: &str) -> H264 {
        let (a, b) = (serial.to_string(), serial.to_string());
        let pkill = move |s: &str| {
            let _ = crate::android::adb(
                s,
                &["shell", "pkill", "-f", "'output-format=[h]264'"],
                false,
                None,
            );
        };
        H264::new(
            H264Source {
                command: Box::new(move || {
                    pkill(&a);
                    let argv = android_h264_cmd(&a).map_err(|e| e.msg)?;
                    let mut c = Command::new(&argv[0]);
                    c.args(&argv[1..]);
                    Ok(c)
                }),
                cleanup: Box::new(move || pkill(&b)),
            },
            IDLE,
            Duration::from_secs(5),
        )
    }

    pub fn new(source: H264Source, idle: Duration, watch_every: Duration) -> H264 {
        H264 {
            source,
            idle,
            watch_every,
            state: Mutex::new(H264State::default()),
            cond: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, H264State> {
        self.state.lock().unwrap()
    }

    pub fn running(&self) -> bool {
        self.lock().pid.is_some()
    }

    /// `screenrecord`를 띄워요 (`h264_start`). 이미 돌면 그대로예요.
    pub fn start(self: &Arc<Self>) -> Result<(), String> {
        if self.running() {
            return Ok(());
        }
        let fail = |e: String| {
            self.lock().error = Some(e.clone());
            e
        };
        let cmd = (self.source.command)().map_err(fail)?;
        let (mut child, tracked) = spawn_tracked(cmd, false).map_err(|e| fail(e.to_string()))?;
        let pid = child.id();
        let gen = {
            let mut st = self.lock();
            st.gen += 1;
            st.pid = Some(pid);
            st.sps = None;
            st.pps = None;
            st.gop.clear();
            st.idle_since = now();
            st.error = None;
            st.gen
        };
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            let _tracked = tracked;
            let out = child.stdout.take().unwrap();
            me.read_nals(out);
            // 기기 쪽 screenrecord를 먼저 끝내요 (그 뒤에 새로 띄운 것을 죽이지 않게).
            (me.source.cleanup)();
            let _ = child.kill();
            let _ = child.wait();
            let mut st = me.lock();
            if st.gen == gen {
                st.pid = None;
                st.sps = None;
                st.pps = None;
                st.gop.clear();
            }
            drop(st);
            me.cond.notify_all();
        });
        // 화면이 멈춰 있으면 프레임이 안 나와 읽는 쪽이 쉬는 줄을 못 봐요 → 보는 쪽이 없으면 따로 끝내요.
        let me = Arc::clone(self);
        std::thread::spawn(move || loop {
            std::thread::sleep(me.watch_every);
            let st = me.lock();
            if st.gen != gen || st.pid.is_none() {
                return;
            }
            if st.clients == 0 && now() - st.idle_since > me.idle.as_secs_f64() {
                drop(st);
                // SAFETY: 우리가 띄운 자식이에요. 읽는 쪽이 기기 쪽 정리까지 해요.
                unsafe {
                    libc::kill(pid as i32, libc::SIGKILL);
                }
                return;
            }
        });
        Ok(())
    }

    fn read_nals(&self, mut out: impl Read + Send + 'static) {
        // 마지막 NAL은 다음 시작 코드가 와야 끝난 줄 알아요. 화면이 가만히 있으면 screenrecord가 그 뒤로 아무것도
        // 보내지 않아서 첫 장(IDR)조차 넘기지 못했어요(보는 쪽은 "첫 프레임이 오지 않음"). screenrecord는 장 하나를
        // 한 번에 써서, 줄기가 FLUSH_AFTER만큼 쉬면 들고 있던 것을 한 장으로 넘겨요.
        const FLUSH_AFTER: Duration = Duration::from_millis(300);
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);
        // 읽는 스레드는 막혀 있을 수 있어 기다리지 않아요 — 부른 쪽이 자식을 끝내면 read가 끝나 함께 끝나요.
        std::thread::spawn(move || {
            let mut chunk = vec![0u8; 1 << 16];
            loop {
                match out.read(&mut chunk) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => {
                        if tx.send(chunk[..n].to_vec()).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        {
            let mut buf = Vec::new();
            loop {
                let nals = match rx.recv_timeout(FLUSH_AFTER) {
                    Ok(data) => {
                        buf.extend_from_slice(&data);
                        let (nals, rest) = crate::android::h264_nals(&buf);
                        buf = rest;
                        nals
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => match held_nal(&buf) {
                        Some(nal) => {
                            buf.clear();
                            vec![nal]
                        }
                        None => continue,
                    },
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                };
                if nals.is_empty() {
                    continue;
                }
                if !self.take_nals(nals) {
                    return; // 보는 쪽이 없어 끝냄
                }
            }
        }
    }

    /// 받은 NAL을 상태에 넣어요. 보는 쪽 없이 오래 쉬었으면 false (끝내요).
    fn take_nals(&self, nals: Vec<Vec<u8>>) -> bool {
        let mut st = self.lock();
        for nal in nals {
            match nal[0] & 31 {
                7 => st.sps = Some(nal),
                8 => st.pps = Some(nal),
                t @ (1 | 5) => {
                    if t == 5 {
                        st.gop.clear();
                    }
                    st.seq += 1;
                    let seq = st.seq;
                    st.gop.push((seq, Arc::new(nal)));
                    // 키 프레임 없이 너무 길면 버려요 (새로 붙는 쪽은 다음 IDR부터).
                    let n = st.gop.len();
                    if n > 1500 {
                        st.gop.drain(..n - 1);
                    }
                }
                _ => {}
            }
        }
        let idle = st.clients == 0 && now() - st.idle_since > self.idle.as_secs_f64();
        drop(st);
        self.cond.notify_all();
        !idle
    }

    /// 첫 프레임까지 기다린 뒤 보기 시작해요 (`/api/stream.h264`). 안 오면 까닭이에요.
    pub fn watch(&self, timeout: Duration) -> Result<H264Viewer<'_>, String> {
        let st = self.lock();
        let (mut st, _) = self
            .cond
            .wait_timeout_while(st, timeout, |s| s.gop.is_empty() && s.pid.is_some())
            .unwrap();
        if st.sps.is_none() || st.pps.is_none() || st.gop.is_empty() {
            return Err("H.264 첫 프레임이 오지 않음".into());
        }
        st.clients += 1;
        Ok(H264Viewer {
            h: self,
            last: None,
        })
    }

    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    pub fn stop(&self) {
        if let Some(pid) = self.lock().pid {
            terminate(pid);
        }
    }
}

impl Drop for H264 {
    fn drop(&mut self) {
        self.stop();
    }
}

impl H264Viewer<'_> {
    /// 보낼 바이트(Annex-B). 처음이면 SPS · PPS와 마지막 IDR부터예요. `timeout` 안에 없으면 빈 것, 끝났으면 `Err(())`.
    /// 끝난 뒤 다시 띄웠으면 [`H264Viewer::restart`]로 새 SPS · PPS부터 받아요.
    #[allow(clippy::result_unit_err)]
    pub fn next(&mut self, timeout: Duration) -> Result<Vec<u8>, ()> {
        let st = self.h.lock();
        let last = self.last;
        let newer = |s: &H264State| s.gop.last().is_some_and(|(q, _)| Some(*q) > last);
        let (st, _) = self
            .h
            .cond
            .wait_timeout_while(st, timeout, |s| !newer(s) && s.pid.is_some())
            .unwrap();
        if st.pid.is_none() {
            return Err(());
        }
        let ready = last.is_some() || (st.sps.is_some() && st.pps.is_some());
        let todo: Vec<&(u64, Arc<Vec<u8>>)> = if ready {
            st.gop.iter().filter(|(q, _)| Some(*q) > last).collect()
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        if let Some((q, _)) = todo.last() {
            if last.is_none() {
                for p in [&st.sps, &st.pps].into_iter().flatten() {
                    out.extend_from_slice(&START_CODE);
                    out.extend_from_slice(p);
                }
            }
            for (_, n) in &todo {
                out.extend_from_slice(&START_CODE);
                out.extend_from_slice(n);
            }
            self.last = Some(*q);
        }
        Ok(out)
    }

    /// 다시 띄운 `screenrecord`를 처음부터 (새 SPS · PPS부터) 받아요.
    pub fn restart(&mut self) {
        self.last = None;
    }
}

impl Drop for H264Viewer<'_> {
    fn drop(&mut self) {
        let mut st = self.h.lock();
        st.clients -= 1;
        st.idle_since = now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// 길이를 앞에 붙인 JPEG 흉내 프레임 파일.
    fn frames_file(dir: &Path, sizes: &[usize]) -> std::path::PathBuf {
        let mut data = Vec::new();
        for &n in sizes {
            data.extend_from_slice(&(n as u32).to_be_bytes());
            data.extend(std::iter::repeat_n(0xAB, n));
        }
        let p = dir.join("frames.bin");
        std::fs::write(&p, data).unwrap();
        p
    }

    fn sh(script: String) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", &script]);
        c
    }

    #[test]
    fn frames_count_changes_and_stop_when_nobody_watches() {
        let dir = base::mkdtemp().unwrap();
        // 100 → 101(1%, 바뀌지 않음) → 150(바뀜).
        let f = frames_file(&dir, &[100, 101, 150]);
        let script = format!(
            "cat '{}'; while :; do sleep 0.05; cat '{}'; done",
            f.display(),
            f.display()
        );
        let live = Arc::new(Live::new(
            Box::new(move || Ok(sh(script.clone()))),
            Duration::from_millis(300),
        ));
        live.start().unwrap();
        {
            let mut v = live.watch();
            // 보기 전에 온 프레임이 있으면 그중 마지막부터 받아요.
            let first = v.next(Duration::from_secs(5)).unwrap().unwrap();
            assert!([100, 101, 150].contains(&first.len()));
            let st = live.status();
            assert_eq!(st.get("running"), Some(&Json::Bool(true)));
            std::thread::sleep(Duration::from_millis(500));
            // 보는 중에는 쉬는 시간을 넘겨도 계속 돌아요.
            assert!(live.running());
            assert!(v.next(Duration::from_secs(5)).unwrap().is_some());
        }
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while live.running() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!live.running(), "보는 쪽이 없는데도 돌아요");
        // SIGTERM으로 끝낸 것은 실패가 아니에요.
        assert_eq!(live.status().get("error"), Some(&Json::Null));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn change_means_more_than_two_percent() {
        let live = Live::new(Box::new(|| Err(("없음".into(), 30.0))), IDLE);
        let _v = live.watch();
        let feed = |sizes: &[usize]| {
            let mut data = Vec::new();
            for &n in sizes {
                data.extend_from_slice(&(n as u32).to_be_bytes());
                data.extend(std::iter::repeat_n(0u8, n));
            }
            live.read_frames(&mut std::io::Cursor::new(data), None);
        };
        feed(&[100, 102, 98]);
        assert_eq!(live.lock().base_size, 100);
        let first = live.lock().changed_at;
        feed(&[103]);
        assert_eq!(live.lock().base_size, 103);
        assert!(live.lock().changed_at >= first);
        assert_eq!(live.lock().seq, 4);
        assert_eq!(live.lock().frames.len(), 4);
    }

    #[test]
    fn failed_tool_reports_its_line_and_waits_before_retry() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = Arc::clone(&calls);
        let live = Arc::new(Live::new(
            Box::new(move || {
                c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(sh("echo 'simscreen: 화면을 읽지 못함' >&2; exit 3".into()))
            }),
            IDLE,
        ));
        live.start().unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while live.status().get("error") == Some(&Json::Null) && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            live.status().get_str("error"),
            Some("simscreen: 화면을 읽지 못함")
        );
        assert_eq!(live.start(), Err("simscreen: 화면을 읽지 못함".into()));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn held_nal_strips_start_code() {
        assert_eq!(held_nal(&[0, 0, 0, 1, 0x65, 9]), Some(vec![0x65, 9]));
        assert_eq!(held_nal(&[0, 0, 1, 0x41]), Some(vec![0x41]));
        assert_eq!(held_nal(&[0, 0, 0, 1]), None);
        assert_eq!(held_nal(&[]), None);
        assert_eq!(held_nal(&[0, 0]), None);
    }

    #[test]
    fn h264_new_viewer_starts_from_sps_pps_and_last_idr() {
        let dir = base::mkdtemp().unwrap();
        let nal = |t: u8, b: u8| [vec![0, 0, 0, 1, t, b, b]].concat();
        let data = [
            nal(7, 1),
            nal(8, 2),
            nal(5, 3),
            nal(1, 4),
            nal(5, 5),
            nal(1, 6),
            nal(1, 7),
        ]
        .concat();
        let f = dir.join("s.h264");
        std::fs::write(&f, data).unwrap();
        let cleaned = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c2 = Arc::clone(&cleaned);
        let script = format!("cat '{}'; exec sleep 30", f.display());
        let h = Arc::new(H264::new(
            H264Source {
                command: Box::new(move || Ok(sh(script.clone()))),
                cleanup: Box::new(move || c2.store(true, std::sync::atomic::Ordering::SeqCst)),
            },
            Duration::from_millis(200),
            Duration::from_millis(50),
        ));
        h.start().unwrap();
        {
            let mut v = h.watch(Duration::from_secs(5)).unwrap();
            // 마지막 NAL(1,7)은 다음 시작 코드가 오지 않아도, 줄기가 0.3초 쉬면 끝난 것으로 넘겨요
            // (화면이 가만히 있으면 screenrecord가 다음 장을 보내지 않아요).
            let mut got = v.next(Duration::from_secs(5)).unwrap();
            if !got.ends_with(&nal(1, 7)) {
                got.extend(v.next(Duration::from_secs(5)).unwrap());
            }
            assert_eq!(
                got,
                [nal(7, 1), nal(8, 2), nal(5, 5), nal(1, 6), nal(1, 7)].concat()
            );
            assert_eq!(
                v.next(Duration::from_millis(500)).unwrap(),
                Vec::<u8>::new()
            );
        }
        // 화면이 멈춰 프레임이 안 와도 보는 쪽이 없으면 끝내고 기기 쪽을 정리해요.
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while h.running() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!h.running());
        assert!(cleaned.load(std::sync::atomic::Ordering::SeqCst));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
