//! 기기 화면 줄기 (R18 · R19): 백그라운드 스레드가 프레임을 풀어 마지막 한 장만 들고 있어요(D-10).
//!
//! - iOS 실시간: `simscreen` JPEG ([`Live`]). 빌드 · 실행이 안 되면 스크린샷(`simctl io screenshot`)으로.
//! - 안드로이드 실시간: `screenrecord` H.264를 VideoToolbox로 풀어요(D-11). 디코더를 못 만들거나 풀지 못하면
//!   `qakit android frames` JPEG로 바꿔요. 화면 바뀜(`changedAt`)은 JPEG 줄기가 세서 그것도 함께 띄워요(웹과 같음).
//! - 스크린샷: 정해진 간격으로 한 장씩. 멈춤이면 한 장만.
//!
//! 보는 화면이 없으면 일꾼이 끝나고, core가 30초 뒤 프레임 도구를 꺼요.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qakit_core::base::Workspace;
use qakit_core::live::{Live, H264};
use qakit_core::py::Json;

use super::frame::{self, Shown};
use super::h264::H264Decoder;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Stream,
    Shot,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ctl {
    gen: u64,
    active: bool,
    mode: Mode,
    paused: bool,
    interval: Duration,
}

#[derive(Default)]
struct Out {
    shown: Option<Shown>,
    seq: u64,
    /// 바꿔 보는 까닭 (실시간 → 스크린샷, H.264 → JPEG)
    note: Option<String>,
    /// 한 장도 못 받은 까닭
    error: Option<String>,
    source: &'static str,
    times: VecDeque<Instant>,
}

/// 작업공간 창 하나의 기기 화면. 라이브 · AI 화면이 같이 써요.
pub struct DeviceFeed {
    udid: String,
    android: bool,
    live: Arc<Live>,
    h264: Option<Arc<H264>>,
    ctl: Mutex<Ctl>,
    out: Mutex<Out>,
}

impl DeviceFeed {
    pub fn new(ws: &Workspace, udid: &str) -> Arc<DeviceFeed> {
        let android = ws.platform == "android";
        Arc::new(DeviceFeed {
            udid: udid.to_string(),
            android,
            live: Arc::new(Live::for_device(ws, udid, crate::kit::qakit())),
            h264: android.then(|| Arc::new(H264::for_serial(udid))),
            ctl: Mutex::new(Ctl {
                gen: 0,
                active: false,
                mode: Mode::Stream,
                paused: false,
                interval: Duration::from_secs(1),
            }),
            out: Mutex::new(Out::default()),
        })
    }

    /// 보기 시작 · 멈춤 · 방식 바꾸기. 바뀐 것이 없으면 그대로 둬요.
    pub fn configure(self: &Arc<Self>, active: bool, mode: Mode, paused: bool, interval: Duration) {
        let gen = {
            let mut c = self.ctl.lock().unwrap();
            let next = Ctl {
                gen: c.gen,
                active,
                mode,
                paused,
                interval,
            };
            if *c == next {
                return;
            }
            *c = Ctl {
                gen: c.gen + 1,
                ..next
            };
            c.gen
        };
        if !active {
            return;
        }
        {
            let mut o = self.out.lock().unwrap();
            o.note = None;
            o.error = None;
        }
        let me = Arc::clone(self);
        std::thread::Builder::new()
            .name("qakit-live-feed".into())
            .spawn(move || me.work(gen, mode, paused, interval))
            .ok();
    }

    /// 창을 닫을 때: 일꾼을 끝내고 프레임 도구도 바로 꺼요 (R24).
    pub fn shutdown(&self) {
        {
            let mut c = self.ctl.lock().unwrap();
            c.gen += 1;
            c.active = false;
        }
        self.live.stop();
        if let Some(h) = &self.h264 {
            h.stop();
        }
    }

    fn alive(&self, gen: u64) -> bool {
        self.ctl.lock().unwrap().gen == gen
    }

    /// 지금 프레임 번호 (바뀌었는지만 볼 때).
    pub fn seq(&self) -> u64 {
        self.out.lock().unwrap().seq
    }

    pub fn latest(&self) -> (u64, Option<Shown>) {
        let o = self.out.lock().unwrap();
        (o.seq, o.shown.clone())
    }

    /// (어디서 받나, 바꿔 보는 까닭, 못 받은 까닭, 최근 2초 fps)
    pub fn info(&self) -> (&'static str, Option<String>, Option<String>, f64) {
        let mut o = self.out.lock().unwrap();
        let now = Instant::now();
        while o
            .times
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(2))
        {
            o.times.pop_front();
        }
        let fps = (o.times.len() as f64 / 2.0 * 10.0).round() / 10.0;
        (o.source, o.note.clone(), o.error.clone(), fps)
    }

    /// `{running, error, fps, changedAt, now}` — 화면이 바뀐 때를 봐요 (자동 다시 읽기).
    pub fn live_status(&self) -> Json {
        self.live.status()
    }

    fn publish(&self, gen: u64, shown: Shown, source: &'static str) {
        if !self.alive(gen) {
            return;
        }
        let mut o = self.out.lock().unwrap();
        o.shown = Some(shown);
        o.seq += 1;
        o.source = source;
        o.error = None;
        o.times.push_back(Instant::now());
        if o.times.len() > 240 {
            o.times.pop_front();
        }
    }

    fn set_note(&self, gen: u64, note: String) {
        if self.alive(gen) {
            self.out.lock().unwrap().note = Some(note);
        }
    }

    fn set_error(&self, gen: u64, error: String) {
        if self.alive(gen) {
            self.out.lock().unwrap().error = Some(error);
        }
    }

    fn work(self: Arc<Self>, gen: u64, mode: Mode, paused: bool, interval: Duration) {
        if mode == Mode::Stream && !paused {
            if self.android {
                self.stream_h264(gen);
            } else {
                self.stream_jpeg(gen);
            }
            if !self.alive(gen) {
                return;
            }
        }
        self.shots(gen, paused, interval);
    }

    /// JPEG 줄기. 끝나거나 못 띄우면 돌아가요 (그다음은 스크린샷).
    fn stream_jpeg(&self, gen: u64) {
        if let Err(e) = self.live.start() {
            self.set_note(
                gen,
                format!("실시간 화면을 열지 못했습니다 ({e}) — 스크린샷으로 봅니다"),
            );
            return;
        }
        let mut v = self.live.watch();
        while self.alive(gen) {
            match v.next(Duration::from_millis(500)) {
                Ok(Some(jpeg)) => {
                    if let Some(s) = frame::from_jpeg(&jpeg) {
                        self.publish(gen, s, "실시간");
                    }
                }
                Ok(None) => {}
                Err(()) => {
                    let why = self
                        .live
                        .status()
                        .get_str("error")
                        .map(String::from)
                        .unwrap_or_else(|| "도구가 끝남".into());
                    self.set_note(
                        gen,
                        format!("실시간 화면 멈춤 ({why}) — 스크린샷으로 봅니다"),
                    );
                    return;
                }
            }
        }
    }

    /// 안드로이드: H.264 → VideoToolbox. 안 되면 JPEG 줄기로 (D-11).
    fn stream_h264(self: &Arc<Self>, gen: u64) {
        let Some(h) = self.h264.clone() else {
            return self.stream_jpeg(gen);
        };
        // 화면 바뀜 감지는 JPEG 줄기로 (요소 자동 다시 읽기) — 보는 쪽으로 붙어 있어 쉬지 않아요.
        // 따로 띄워요: 그 줄기는 안드로이드 실행기가 필요해서 처음이면 Gradle 빌드로 몇 분 걸리는데,
        // 여기서 기다리면 그동안 H.264 화면도 시작하지 못하고 "화면 불러오는 중"에 머물렀어요.
        let done = Arc::new(AtomicBool::new(false));
        struct Done(Arc<AtomicBool>);
        impl Drop for Done {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let _done = Done(done.clone());
        {
            let me = self.clone();
            std::thread::spawn(move || {
                let _ = me.live.start();
                let _viewer = me.live.watch();
                while me.alive(gen) && !done.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
        }
        let fallback = |why: String| {
            self.set_note(gen, format!("{why} — JPEG 화면으로 봅니다"));
        };
        if let Err(e) = h.start() {
            fallback(format!("H.264 화면을 띄우지 못함 ({e})"));
            return self.stream_jpeg(gen);
        }
        let mut viewer = match h.watch(Duration::from_secs(10)) {
            Ok(v) => v,
            Err(e) => {
                fallback(e);
                return self.stream_jpeg(gen);
            }
        };
        let mut decoder = H264Decoder::new();
        let mut restarts = 0;
        // 마지막으로 받은 장을 아직 안 풀었는지. 화면이 가만히 있으면 screenrecord가 그 장 뒤로 아무것도 보내지 않아서
        // (다음 시작 코드가 안 와서) 디코더가 끝을 모르고 붙잡고 있어요 → 줄기가 잠깐 쉬면 그 장까지 풀어 그려요.
        let mut unflushed = false;
        while self.alive(gen) {
            match viewer.next(Duration::from_millis(500)) {
                Ok(bytes) if bytes.is_empty() => {
                    if unflushed {
                        unflushed = false;
                        if let Some(s) = decoder
                            .finish()
                            .ok()
                            .and_then(|f| f.into_iter().last())
                            .and_then(frame::from_decoded)
                        {
                            self.publish(gen, s, "H.264");
                        }
                    }
                }
                Ok(bytes) => match decoder.push(&bytes) {
                    Ok(frames) => {
                        unflushed = true;
                        if let Some(s) = frames.into_iter().last().and_then(frame::from_decoded) {
                            self.publish(gen, s, "H.264");
                        }
                    }
                    Err(e) => {
                        fallback(format!("H.264를 풀지 못함 ({e})"));
                        drop(viewer);
                        return self.stream_jpeg(gen);
                    }
                },
                Err(()) => {
                    // 줄기가 끝났으면 남은 마지막 장까지 그려요.
                    if let Some(s) = decoder
                        .finish()
                        .ok()
                        .and_then(|f| f.into_iter().last())
                        .and_then(frame::from_decoded)
                    {
                        self.publish(gen, s, "H.264");
                    }
                    // screenrecord가 끝남 (시간 제한이 있는 옛 안드로이드 등) → 몇 번은 다시 띄워 이어 봐요.
                    restarts += 1;
                    if restarts > 3 || h.start().is_err() {
                        fallback("H.264 화면이 끝남".into());
                        drop(viewer);
                        return self.stream_jpeg(gen);
                    }
                    viewer.restart();
                    decoder = H264Decoder::new();
                }
            }
        }
    }

    /// 스크린샷 방식. 멈춤이면 한 장만.
    fn shots(&self, gen: u64, paused: bool, interval: Duration) {
        while self.alive(gen) {
            match self.photo() {
                Ok(jpeg) => match frame::from_jpeg(&jpeg) {
                    Some(s) => self.publish(gen, s, "스크린샷"),
                    None => self.set_error(gen, "스크린샷을 풀지 못함".into()),
                },
                Err(e) => self.set_error(gen, e),
            }
            if paused {
                return;
            }
            let end = Instant::now() + interval;
            while Instant::now() < end {
                if !self.alive(gen) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    /// 지금 화면 사진 (JPEG, 원래 해상도). 안드로이드는 라이브 프레임 (adb screencap은 한 장에 몇 초).
    pub fn photo(&self) -> Result<Vec<u8>, String> {
        if self.android {
            self.live.start()?;
            return self
                .live
                .latest(Duration::from_secs(10))
                .map(|f| f.to_vec())
                .ok_or_else(|| "화면을 받지 못함".to_string());
        }
        let tmp = std::env::temp_dir().join(format!(
            "qakit-shot-{}-{}.jpg",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let out = std::process::Command::new("xcrun")
            .args(["simctl", "io", &self.udid, "screenshot", "--type=jpeg"])
            .arg(&tmp)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let data = std::fs::read(&tmp);
        let _ = std::fs::remove_file(&tmp);
        match (out, data) {
            (Ok(st), Ok(d)) if st.success() && !d.is_empty() => Ok(d),
            _ => Err("스크린샷 실패 (시뮬레이터가 꺼짐?)".into()),
        }
    }
}
