//! 라이브 세션 녹화 (`86_ui_server.py`의 `record_start` · `record_stop`, `15_android.py`의 `android_record_*`).
//! iOS는 `simctl io recordVideo`, 안드로이드는 기기 안 `screenrecord`(최대 3분)로 녹화해 `results/recordings/<시각>.mp4`에 둬요.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::base::{self, children, Workspace};
use crate::py::Json;

const ANDROID_REC_REMOTE: &str = "/sdcard/qakit-rec.mp4";

struct Rec {
    child: Child,
    file: PathBuf,
    started: f64,
    _tracked: children::Tracked,
}

/// 녹화 하나 (창마다).
pub struct Recorder {
    ws: Workspace,
    udid: String,
    rec: Mutex<Option<Rec>>,
}

fn stamp() -> String {
    let (y, mo, d, h, mi, s) = base::local_now();
    format!("{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}")
}

fn last_line(text: &str, default: &str) -> String {
    crate::py::splitlines(crate::py::strip(text))
        .last()
        .map(|l| l.to_string())
        .unwrap_or_else(|| default.to_string())
}

impl Recorder {
    pub fn new(ws: &Workspace, udid: &str) -> Recorder {
        Recorder {
            ws: ws.clone(),
            udid: udid.to_string(),
            rec: Mutex::new(None),
        }
    }

    fn android(&self) -> bool {
        self.ws.platform == "android"
    }

    /// 녹화 중인가.
    pub fn recording(&self) -> bool {
        self.rec
            .lock()
            .unwrap()
            .as_mut()
            .is_some_and(|r| matches!(r.child.try_wait(), Ok(None)))
    }

    /// `{recording, started}` (`/api/record`).
    pub fn state(&self) -> Json {
        let mut rec = self.rec.lock().unwrap();
        let on = rec
            .as_mut()
            .is_some_and(|r| matches!(r.child.try_wait(), Ok(None)));
        let started = rec
            .as_ref()
            .filter(|_| on)
            .map(|r| Json::Float(r.started))
            .unwrap_or(Json::Null);
        Json::from_pairs([("recording", Json::Bool(on)), ("started", started)])
    }

    /// 녹화 시작 (`record_start`). → `{recording: true, started}`
    pub fn start(&self) -> Result<Json, String> {
        let mut rec = self.rec.lock().unwrap();
        if rec
            .as_mut()
            .is_some_and(|r| matches!(r.child.try_wait(), Ok(None)))
        {
            return Err("이미 녹화 중".into());
        }
        let out = self
            .ws
            .results_dir
            .join("recordings")
            .join(format!("{}.mp4", stamp()));
        if let Some(parent) = out.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut child = if self.android() {
            let adb = crate::android::require_tool("adb").map_err(|e| e.msg)?;
            let _ = crate::android::adb(
                &self.udid,
                &["shell", "rm", "-f", ANDROID_REC_REMOTE],
                false,
                None,
            );
            Command::new(adb)
                .args([
                    "-s",
                    &self.udid,
                    "shell",
                    "screenrecord",
                    "--time-limit",
                    "180",
                    ANDROID_REC_REMOTE,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?
        } else {
            Command::new("xcrun")
                .args([
                    "simctl",
                    "io",
                    &self.udid,
                    "recordVideo",
                    "--codec=h264",
                    "--force",
                ])
                .arg(&out)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?
        };
        let tracked = children::track(child.id());
        // stderr 줄을 따로 읽어요. iOS는 첫 프레임이 처리되면 "Recording started"가 나와요(8초까지 기다림).
        let (tx, rx) = mpsc::channel::<String>();
        if let Some(err) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut r = BufReader::new(err);
                let mut buf = Vec::new();
                while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                    if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                        // 받는 쪽이 없어도 끝까지 읽어 파이프가 막히지 않게 해요.
                        let mut sink = Vec::new();
                        let _ = std::io::Read::read_to_end(&mut r, &mut sink);
                        return;
                    }
                    buf.clear();
                }
            });
        }
        let mut err = String::new();
        if self.android() {
            std::thread::sleep(Duration::from_secs(1));
            while let Ok(l) = rx.try_recv() {
                err.push_str(&l);
            }
        } else {
            let end = Instant::now() + Duration::from_secs(8);
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                match rx.recv_timeout(left) {
                    Ok(l) => {
                        let started = l.contains("Recording started");
                        err.push_str(&l);
                        if started {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        if !matches!(child.try_wait(), Ok(None)) {
            let _ = child.wait();
            while let Ok(l) = rx.try_recv() {
                err.push_str(&l);
            }
            return Err(last_line(&err, "녹화 시작 실패"));
        }
        let started = base::unix_now();
        *rec = Some(Rec {
            child,
            file: out,
            started,
            _tracked: tracked,
        });
        Ok(Json::from_pairs([
            ("recording", Json::Bool(true)),
            ("started", Json::Float(started)),
        ]))
    }

    /// 녹화 끝 (`record_stop`): 파일을 마무리하고(안드로이드는 기기에서 가져옴, 최대 3분) `{dir, name, bytes}`를 돌려줘요.
    pub fn stop(&self) -> Result<Json, String> {
        let Some(mut r) = self.rec.lock().unwrap().take() else {
            return Err("녹화 중이 아님".into());
        };
        let wait = |child: &mut Child, secs: u64| {
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end {
                if !matches!(child.try_wait(), Ok(None)) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        if self.android() {
            let _ = crate::android::adb(
                &self.udid,
                &["shell", "pkill", "-INT", "screenrecord"],
                false,
                None,
            );
            if !wait(&mut r.child, 15) {
                let _ = r.child.kill();
            }
            std::thread::sleep(Duration::from_millis(500));
            let file = r.file.display().to_string();
            let _ = crate::android::adb(
                &self.udid,
                &["pull", ANDROID_REC_REMOTE, &file],
                false,
                Some(Duration::from_secs(120)),
            );
            let _ = crate::android::adb(
                &self.udid,
                &["shell", "rm", "-f", ANDROID_REC_REMOTE],
                false,
                None,
            );
        } else {
            // simctl은 SIGINT를 받아야 파일을 마무리해요.
            // SAFETY: 우리가 띄운 자식이에요.
            unsafe {
                libc::kill(r.child.id() as i32, libc::SIGINT);
            }
            if !wait(&mut r.child, 15) {
                let _ = r.child.kill();
            }
        }
        let _ = r.child.wait();
        let size = std::fs::metadata(&r.file).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            return Err("녹화 파일이 비었습니다".into());
        }
        Ok(Json::from_pairs([
            ("dir", Json::str("recordings")),
            (
                "name",
                Json::str(r.file.file_name().unwrap_or_default().to_string_lossy()),
            ),
            ("bytes", Json::int(size as i64)),
        ]))
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.rec.get_mut().unwrap().is_some() {
            let _ = self.stop();
        }
    }
}
