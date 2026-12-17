//! 성능 측정 (`run --bench`)과 시나리오 하나 실행 (`lib/qakit/60_bench.py`).

use std::collections::HashMap;
use std::io::IsTerminal;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::base::{self, info, ok, sh, warn, Fail, Result, Workspace};
use crate::build;
use crate::device;
use crate::py::{self, Json};
use crate::results;
use crate::run::{self, RunArgs, RunVideo};
use crate::setup;
use crate::tools::scenario;

/// 시뮬레이터에서 실행 중인 앱의 PID (`sim_app_pid`).
pub fn sim_app_pid(udid: &str, bundle_id: &str) -> Option<i64> {
    let out = sh(&["xcrun", "simctl", "spawn", udid, "launchctl", "list"])
        .ok()?
        .stdout;
    let want = format!("UIKitApplication:{bundle_id}[");
    for line in py::splitlines(&out) {
        let parts: Vec<&str> = line.split('\t').collect();
        let pid = py::strip(parts[0]);
        if parts.len() >= 3
            && parts[2].starts_with(&want)
            && !pid.is_empty()
            && pid.chars().all(|c| c.is_ascii_digit())
        {
            return pid.parse().ok();
        }
    }
    None
}

/// 프로세스가 지금까지 쓴 CPU 시간(초)과 메모리(MB) (`_cpu_seconds`).
pub fn cpu_seconds(pid: i64) -> (Option<f64>, Option<f64>) {
    let Ok(r) = sh(&["ps", "-o", "time=,rss=", "-p", &pid.to_string()]) else {
        return (None, None);
    };
    if r.code != 0 || py::strip(&r.stdout).is_empty() {
        return (None, None);
    }
    let parts = py::split_whitespace(&r.stdout);
    if parts.len() < 2 {
        return (None, None);
    }
    let (cpu, rss) = (parts[0], parts[1]);
    let (days, rest) = match cpu.rsplit_once('-') {
        Some((d, r)) => (d, r),
        None => ("", cpu),
    };
    let mut total = 0.0;
    for part in rest.split(':') {
        total = total * 60.0 + part.parse::<f64>().unwrap_or(0.0);
    }
    let days = if days.is_empty() {
        0.0
    } else {
        days.parse::<f64>().unwrap_or(0.0) * 86400.0
    };
    (
        Some(total + days),
        rss.parse::<f64>().ok().map(|r| r / 1024.0),
    )
}

pub const SAMPLE_INTERVAL_MS: u64 = 10;
pub const SAMPLE_WINDOW: i64 = 20;
pub const SAMPLE_EVERY: i64 = 180;
/// 스택 맨 위가 이 함수면 그 스레드는 잠자며 기다리는 중이에요.
pub const SAMPLE_IDLE: [&str; 28] = [
    "__workq_kernreturn",
    "__psynch_cvwait",
    "__psynch_mutexwait",
    "mach_msg2_trap",
    "mach_msg_trap",
    "semaphore_wait_trap",
    "semaphore_timedwait_trap",
    "__accept",
    "__select",
    "__pselect",
    "__semwait_signal",
    "kevent",
    "kevent64",
    "kevent_id",
    "__ulock_wait",
    "__ulock_wait2",
    "poll",
    "__sigsuspend",
    "__wait4",
    "__recvfrom",
    "__recvmsg",
    "__sleep",
    "nanosleep",
    "read",
    "__read_nocancel",
    "recv",
    "start_wqthread",
    "__workq_kernreturn",
];
pub const SAMPLE_APP_SKIP: [&str; 3] = [
    "main",
    "static AppDelegate.$main()",
    "static UIApplicationDelegate.main()",
];
pub const SAMPLE_APP_SKIP_PREFIX: [&str; 7] = [
    "thunk for ",
    "partial apply for ",
    "protocol witness for ",
    "DYLD-STUB$$",
    "__swift_",
    "merged ",
    "reabstraction thunk",
];

fn app_skip(name: &str) -> bool {
    SAMPLE_APP_SKIP.contains(&name) || SAMPLE_APP_SKIP_PREFIX.iter().any(|p| name.starts_with(p))
}

/// 측정 시간 → `[(시작 초, 길이 초)]` (`sample_windows`).
pub fn sample_windows(seconds: i64) -> Vec<(i64, i64)> {
    if seconds <= 60 {
        return vec![(0, seconds)];
    }
    (0..seconds)
        .step_by(SAMPLE_EVERY as usize)
        .filter(|t| seconds - t >= 5)
        .map(|t| (t, SAMPLE_WINDOW.min(seconds - t)))
        .collect()
}

/// 넣은 순서를 지키는 개수 세기 (파이썬 dict).
#[derive(Clone, Debug, Default)]
pub struct Counter<K: std::hash::Hash + Eq + Clone> {
    pub items: Vec<(K, i64)>,
    index: HashMap<K, usize>,
}

impl<K: std::hash::Hash + Eq + Clone> Counter<K> {
    pub fn add(&mut self, key: K, n: i64) {
        match self.index.get(&key) {
            Some(&i) => self.items[i].1 += n,
            None => {
                self.index.insert(key.clone(), self.items.len());
                self.items.push((key, n));
            }
        }
    }

    pub fn get(&self, key: &K) -> i64 {
        self.index.get(key).map(|&i| self.items[i].1).unwrap_or(0)
    }

    pub fn set_max(&mut self, key: K, n: i64) {
        let cur = self.get(&key);
        match self.index.get(&key) {
            Some(&i) => self.items[i].1 = cur.max(n),
            None => self.add(key, n),
        }
    }

    /// 많은 순(같으면 넣은 순).
    pub fn sorted(&self) -> Vec<(K, i64)> {
        let mut v = self.items.clone();
        v.sort_by_key(|(_, n)| -n);
        v
    }
}

/// sample 결과 하나 (`parse_sample`).
#[derive(Clone, Debug, Default)]
pub struct SampleResult {
    pub active: i64,
    pub self_counts: Counter<(String, String)>,
    pub app: Counter<String>,
    pub src: Vec<(String, String)>,
    pub binary: String,
}

fn sample_line_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| py::re_static(r"^([ +|!:]*?)(\d+) (.+)$", ""))
}

/// sample 결과의 호출 트리 → 대기를 뺀 CPU 샘플 집계 (`parse_sample`).
pub fn parse_sample(path: &Path) -> Option<SampleResult> {
    let text = py::read_text_lossy(path).ok()?;
    let all = py::splitlines(&text);
    let binary = all
        .iter()
        .take(5)
        .find(|l| l.starts_with("Process:"))
        .and_then(|l| py::split_whitespace(l).get(1).map(|s| s.to_string()))
        .unwrap_or_else(|| "app".into());
    let start = all.iter().position(|l| *l == "Call graph:")?;
    let (mut depth, mut count, mut name, mut lib, mut src, mut parent) = (
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::<Option<usize>>::new(),
    );
    let mut stack: Vec<usize> = Vec::new();
    for line in &all[start + 1..] {
        if py::strip(line).is_empty() {
            break;
        }
        let Some(m) = py::re_match(sample_line_re(), line) else {
            continue;
        };
        let d = m[1].chars().count();
        let rest = m[3].to_string();
        let (fn_, tail) = match rest.split_once("  (in ") {
            Some((a, b)) => (a.to_string(), b.to_string()),
            None => (rest.clone(), String::new()),
        };
        while stack.last().is_some_and(|&top| depth[top] >= d) {
            stack.pop();
        }
        parent.push(stack.last().copied());
        stack.push(depth.len());
        depth.push(d);
        count.push(m[2].parse::<i64>().unwrap_or(0));
        name.push(py::strip(&fn_).to_string());
        lib.push(if tail.is_empty() {
            String::new()
        } else {
            tail.split(')').next().unwrap_or_default().to_string()
        });
        src.push(match rest.rsplit_once("]  ") {
            Some((_, s)) => py::strip(s).to_string(),
            None => String::new(),
        });
    }
    let n = depth.len();
    let mut active = count.clone();
    for i in 0..n {
        if let Some(p) = parent[i] {
            active[p] -= count[i];
        }
    }
    for i in 0..n {
        if lib[i].is_empty() || SAMPLE_IDLE.contains(&name[i].as_str()) {
            active[i] = 0;
        }
    }
    let mut incl = active.clone();
    for i in (0..n).rev() {
        if let Some(p) = parent[i] {
            incl[p] += incl[i];
        }
    }
    let mut r = SampleResult {
        binary: binary.clone(),
        ..Default::default()
    };
    for i in 0..n {
        if active[i] != 0 {
            let key = if name[i] != "???" {
                name[i].clone()
            } else {
                format!("??? ({})", lib[i])
            };
            r.self_counts.add((key, lib[i].clone()), active[i]);
        }
        if incl[i] != 0 && lib[i] == binary && !app_skip(&name[i]) {
            let mut a = parent[i];
            while let Some(x) = a {
                if name[x] == name[i] {
                    break;
                }
                a = parent[x];
            }
            if a.is_none() {
                r.app.add(name[i].clone(), incl[i]);
                if !src[i].is_empty()
                    && !src[i].starts_with("/<compiler")
                    && !r.src.iter().any(|(k, _)| *k == name[i])
                {
                    r.src.push((name[i].clone(), src[i].clone()));
                }
            }
        }
    }
    r.active = active.iter().sum();
    Some(r)
}

/// 상위 목록 (함수, 라이브러리 또는 소스, 비율).
pub type TopRow = (String, String, f64);

/// 여러 sample 결과를 합친 상위 목록 (`sample_top`).
#[derive(Clone, Debug)]
pub struct SampleTop {
    pub active: i64,
    pub binary: String,
    pub self_rows: Vec<TopRow>,
    pub app_rows: Vec<TopRow>,
}

impl SampleTop {
    pub fn to_json(&self) -> Json {
        let rows = |v: &[TopRow]| {
            Json::List(
                v.iter()
                    .map(|(a, b, c)| Json::List(vec![Json::str(a), Json::str(b), Json::Float(*c)]))
                    .collect(),
            )
        };
        Json::from_pairs([
            ("active", Json::int(self.active)),
            ("binary", Json::str(&self.binary)),
            ("self", rows(&self.self_rows)),
            ("app", rows(&self.app_rows)),
        ])
    }
}

pub fn sample_top(files: &[PathBuf], limit: usize) -> Option<SampleTop> {
    let (mut total, mut binary) = (0, "app".to_string());
    let mut selfc: Counter<(String, String)> = Counter::default();
    let mut appc: Counter<String> = Counter::default();
    let mut srcs: Vec<(String, String)> = Vec::new();
    for f in files {
        let Some(r) = parse_sample(f) else {
            continue;
        };
        total += r.active;
        binary = r.binary.clone();
        for (k, v) in &r.self_counts.items {
            selfc.add(k.clone(), *v);
        }
        for (k, v) in &r.app.items {
            appc.add(k.clone(), *v);
        }
        for (k, v) in r.src {
            if !srcs.iter().any(|(x, _)| *x == k) {
                srcs.push((k, v));
            }
        }
    }
    if total == 0 {
        return None;
    }
    let pct = |v: i64| v as f64 * 100.0 / total as f64;
    Some(SampleTop {
        active: total,
        binary: binary.clone(),
        self_rows: selfc
            .sorted()
            .into_iter()
            .take(limit)
            .map(|((f, lb), v)| (f, if lb == binary { "앱".to_string() } else { lb }, pct(v)))
            .collect(),
        app_rows: appc
            .sorted()
            .into_iter()
            .take(limit)
            .map(|(f, v)| {
                let src = srcs
                    .iter()
                    .find(|(k, _)| *k == f)
                    .map(|(_, s)| s.clone())
                    .unwrap_or_default();
                (f, src, pct(v))
            })
            .collect(),
    })
}

pub const BENCH_MIN_SECONDS: i64 = 5;

/// `'30s'` · `'5분'` · `'1h30m'` · `'1시간30분'` · `'0.5m'` → 초 (`parse_duration`). 형식이 틀리면 `None`이에요.
pub fn parse_duration(text: &str) -> Option<f64> {
    let s = py::strip(text).to_lowercase().replace(' ', "");
    let re = py::re_static(r"(\d+(?:\.\d+)?)(시간|초|분|h|m|s)", "");
    let parts: Vec<(String, String)> = re
        .captures_iter(&s)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect();
    let joined: String = parts.iter().map(|(n, u)| format!("{n}{u}")).collect();
    if s.is_empty() || parts.is_empty() || joined != s {
        return None;
    }
    Some(
        parts
            .iter()
            .map(|(n, u)| {
                let unit = match u.as_str() {
                    "s" | "초" => 1.0,
                    "m" | "분" => 60.0,
                    _ => 3600.0,
                };
                n.parse::<f64>().unwrap_or(0.0) * unit
            })
            .sum(),
    )
}

/// xctrace 출력에 DOCTYPE이 붙어도 읽게요.
fn xml_options() -> roxmltree::ParsingOptions {
    roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    }
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}

fn hms(sec: f64) -> (i64, i64, i64) {
    let sec = py::round_int(sec);
    (sec / 3600, sec % 3600 / 60, sec % 60)
}

/// 폴더 이름용: 90 → `1m30s` (`short_duration`).
pub fn short_duration(sec: f64) -> String {
    let (h, m, s) = hms(sec);
    let out: String = [(h, "h"), (m, "m"), (s, "s")]
        .iter()
        .filter(|(v, _)| *v != 0)
        .map(|(v, u)| format!("{v}{u}"))
        .collect();
    if out.is_empty() {
        "0s".into()
    } else {
        out
    }
}

/// 5400 → `1시간 30분` (`human_duration`).
pub fn human_duration(sec: f64) -> String {
    let (h, m, s) = hms(sec);
    let out: Vec<String> = [(h, "시간"), (m, "분"), (s, "초")]
        .iter()
        .filter(|(v, _)| *v != 0)
        .map(|(v, u)| format!("{v}{u}"))
        .collect();
    if out.is_empty() {
        "0초".into()
    } else {
        out.join(" ")
    }
}

/// `_mmss`.
pub fn mmss(sec: f64) -> String {
    let sec = sec.trunc() as i64;
    let (h, rem) = (sec / 3600, sec % 3600);
    if h != 0 {
        format!("{h}:{:02}:{:02}", rem / 60, rem % 60)
    } else {
        format!("{}:{:02}", sec / 60, sec % 60)
    }
}

/// 터미널이면 한 줄을 덮어쓰며 갱신, 아니면 줄마다 (`_progress`).
pub fn progress(msg: &str, final_line: bool) {
    let mut out = std::io::stdout();
    if out.is_terminal() {
        let _ = write!(out, "\r\x1b[K{msg}{}", if final_line { "\n" } else { "" });
    } else {
        let _ = writeln!(out, "{msg}");
    }
    let _ = out.flush();
}

fn tty() -> bool {
    std::io::stdout().is_terminal()
}

/// 기다리다 `stop`이 켜지면 `true` (`threading.Event.wait`).
fn wait_stop(stop: &AtomicBool, secs: f64) -> bool {
    let deadline = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
    loop {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn f1(v: f64) -> String {
    format!("{v:.1}")
}

/// 시뮬레이터 측정 (`BenchSession`): 시나리오가 끝나고 앱을 켜 둔 동안 1초마다 CPU · 메모리 + sample로 함수별 CPU.
pub struct BenchSession {
    pub stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Option<Json>>>,
}

impl BenchSession {
    pub fn start(
        udid: String,
        bundle_id: String,
        seconds: i64,
        base: PathBuf,
        profile: bool,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let handle = std::thread::spawn(move || {
            let ready = PathBuf::from(format!("{}.ready", base.display()));
            let done = PathBuf::from(format!("{}.done", base.display()));
            while !ready.exists() {
                if wait_stop(&s, 1.0) {
                    return None;
                }
            }
            let summary = measure_sim(&udid, &bundle_id, seconds, &base, profile, &s);
            let _ = std::fs::write(&done, "done");
            Some(summary)
        });
        BenchSession {
            stop,
            handle: Some(handle),
        }
    }

    /// `join(timeout)` → 요약 (없으면 `None`).
    pub fn join(&mut self, timeout: f64) -> Option<Json> {
        let handle = self.handle.take()?;
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        while !handle.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        if handle.is_finished() {
            handle.join().ok().flatten()
        } else {
            None
        }
    }
}

fn measure_sim(
    udid: &str,
    bundle_id: &str,
    seconds: i64,
    base: &Path,
    profile: bool,
    stop: &Arc<AtomicBool>,
) -> Json {
    let Some(pid) = sim_app_pid(udid, bundle_id) else {
        return Json::from_pairs([("error", Json::str("실행 중인 앱의 PID를 찾지 못함"))]);
    };
    info(&format!(
        "📈 성능 측정 시작: {bundle_id} (PID {pid}), {} — Mac 절전 방지 중",
        human_duration(seconds as f64)
    ));
    let mut caffeinate = Command::new("caffeinate")
        .args(["-dimsu", "-t", &(seconds + 120).to_string()])
        .spawn()
        .ok();
    let samples: Arc<std::sync::Mutex<Vec<PathBuf>>> = Arc::default();
    let mut sampler: Option<JoinHandle<()>> = None;
    if profile {
        let windows = sample_windows(seconds);
        let t_start = Instant::now();
        let (s, stop2, base2) = (samples.clone(), stop.clone(), base.to_path_buf());
        sampler = Some(std::thread::spawn(move || {
            let single = windows.len() == 1;
            for (idx, (t, dur)) in windows.iter().enumerate() {
                let wait = (t_start + Duration::from_secs(*t as u64))
                    .saturating_duration_since(Instant::now());
                if wait_stop(&stop2, wait.as_secs_f64()) {
                    return;
                }
                let out = if single {
                    PathBuf::from(format!("{}-sample.txt", base2.display()))
                } else {
                    PathBuf::from(format!("{}-sample-{:02}.txt", base2.display(), idx + 1))
                };
                let _ = Command::new("sample")
                    .args([
                        &pid.to_string(),
                        &dur.to_string(),
                        &SAMPLE_INTERVAL_MS.to_string(),
                        "-mayDie",
                        "-file",
                    ])
                    .arg(&out)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                if out.exists() {
                    s.lock().unwrap().push(out);
                }
            }
        }));
    }
    let mut rows: Vec<(f64, Option<f64>, Option<f64>)> = Vec::new();
    let start = Instant::now();
    let (mut prev_cpu, mut prev_t) = (cpu_seconds(pid).0, 0.0f64);
    let every = if tty() {
        1
    } else if seconds <= 120 {
        10
    } else {
        60
    };
    while start.elapsed().as_secs_f64() < seconds as f64 {
        std::thread::sleep(Duration::from_secs(1));
        let (cpu, rss) = cpu_seconds(pid);
        let now = start.elapsed().as_secs_f64();
        let Some(cpu) = cpu else {
            rows.push((now, None, None));
            break;
        };
        let pct = match prev_cpu {
            Some(p) => (cpu - p) / (now - prev_t) * 100.0,
            None => 0.0,
        };
        rows.push((now, Some(pct), rss));
        prev_cpu = Some(cpu);
        prev_t = now;
        if rows.len().is_multiple_of(every) {
            let valid: Vec<f64> = rows.iter().filter_map(|r| r.1).collect();
            progress(
                &format!(
                    "📈 성능 측정 중 {} / {} · CPU 지금 {pct:.0}% · 평균 {:.0}% · 메모리 {:.0}MB",
                    mmss(now),
                    mmss(seconds as f64),
                    valid.iter().sum::<f64>() / valid.len() as f64,
                    rss.unwrap_or(0.0)
                ),
                false,
            );
        }
    }
    progress(
        &format!(
            "📈 성능 측정 완료 {} / {}",
            mmss(start.elapsed().as_secs_f64()),
            mmss(seconds as f64)
        ),
        true,
    );
    let csv = PathBuf::from(format!("{}-cpu.csv", base.display()));
    let mut text = String::from("seconds,cpu_percent,memory_mb\n");
    for (s, c, m) in &rows {
        text.push_str(&format!(
            "{s:.0},{},{}\n",
            c.map(f1).unwrap_or_default(),
            m.map(f1).unwrap_or_default()
        ));
    }
    let _ = std::fs::write(&csv, text);
    let mut result = Json::from_pairs([
        ("pid", Json::int(pid)),
        ("csv", Json::str(csv.display().to_string())),
        ("samples", Json::int(rows.len() as i64)),
    ]);
    if !profile {
        result.set("profile_skipped", Json::str("--no-profile로 실행함"));
    }
    let mut cpus: Vec<f64> = rows.iter().filter_map(|r| r.1).collect();
    cpus.sort_by(f64::total_cmp);
    let mems: Vec<f64> = rows.iter().filter_map(|r| r.2).collect();
    if !cpus.is_empty() {
        result.set(
            "cpu_avg",
            Json::Float(cpus.iter().sum::<f64>() / cpus.len() as f64),
        );
        result.set("cpu_max", Json::Float(*cpus.last().unwrap()));
        let idx = (cpus.len() - 1).min((cpus.len() as f64 * 0.95) as usize);
        result.set("cpu_p95", Json::Float(cpus[idx]));
    }
    if !mems.is_empty() {
        result.set("mem_start", Json::Float(mems[0]));
        result.set("mem_end", Json::Float(*mems.last().unwrap()));
        result.set(
            "mem_max",
            Json::Float(mems.iter().cloned().fold(f64::MIN, f64::max)),
        );
    }
    if let Some(last) = rows.last().filter(|r| r.1.is_none()) {
        result.set(
            "error",
            Json::str(format!("측정 중 앱이 종료됨 ({:.0}초)", last.0)),
        );
    }
    if let Some(sampler) = sampler {
        let t0 = Instant::now();
        while !sampler.is_finished() && t0.elapsed().as_secs() < 300 {
            progress(
                &format!(
                    "🔎 함수별 CPU 기록 정리 중 {}",
                    mmss(t0.elapsed().as_secs_f64())
                ),
                false,
            );
            let step = if tty() { 1.0 } else { 15.0 };
            let until = Instant::now() + Duration::from_secs_f64(step);
            while !sampler.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        progress(
            &format!(
                "🔎 함수별 CPU 기록 정리 끝 ({})",
                mmss(t0.elapsed().as_secs_f64())
            ),
            true,
        );
        let files = samples.lock().unwrap().clone();
        result.set(
            "samples_files",
            Json::List(
                files
                    .iter()
                    .map(|f| Json::str(f.display().to_string()))
                    .collect(),
            ),
        );
        result.set(
            "sample_windows",
            Json::List(
                sample_windows(seconds)
                    .iter()
                    .map(|(a, b)| Json::List(vec![Json::int(*a), Json::int(*b)]))
                    .collect(),
            ),
        );
        result.set(
            "sample_top",
            if files.is_empty() {
                Json::Null
            } else {
                sample_top(&files, 10)
                    .map(|t| t.to_json())
                    .unwrap_or(Json::Null)
            },
        );
    }
    if let Some(c) = caffeinate.as_mut() {
        // SAFETY: 우리가 띄운 caffeinate에만 보내요.
        unsafe {
            libc::kill(c.id() as i32, libc::SIGTERM);
        }
        let _ = c.wait();
    }
    result
}

/// Time Profiler 호출 트리 노드: (함수, 바이너리) → (개수, 자식).
#[derive(Clone, Debug, Default)]
pub struct CallTree {
    pub children: Vec<CallTreeChild>,
}

/// 호출 트리 자식 하나: (함수, 바이너리) → (개수, 그 아래).
pub type CallTreeChild = ((String, String), (i64, CallTree));

impl CallTree {
    fn entry(&mut self, key: (String, String)) -> &mut (i64, CallTree) {
        let i = match self.children.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                self.children.push((key, (0, CallTree::default())));
                self.children.len() - 1
            }
        };
        &mut self.children[i].1
    }
}

/// Time Profiler 분석 결과 (`time_profile_analyze`).
#[derive(Clone, Debug)]
pub struct TimeProfile {
    pub cpu: Vec<f64>,
    pub active: i64,
    pub symbolicated: bool,
    pub tree: CallTree,
    pub rename: HashMap<String, String>,
    pub binary: String,
    pub self_rows: Vec<TopRow>,
    pub app_rows: Vec<TopRow>,
}

impl TimeProfile {
    fn summary_json(&self) -> Json {
        SampleTop {
            active: self.active,
            binary: self.binary.clone(),
            self_rows: self.self_rows.clone(),
            app_rows: self.app_rows.clone(),
        }
        .to_json()
    }
}

fn thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// Time Profiler 호출 트리를 읽기 쉬운 텍스트로 (`write_call_tree`).
pub fn write_call_tree(
    path: &Path,
    top: &TimeProfile,
    title: &str,
    min_pct: f64,
) -> Result<PathBuf> {
    let total = top.active as f64;
    let mut lines = vec![
        format!("# 호출 트리 — {title}"),
        format!(
            "# 샘플 {}개 (1ms마다 CPU를 쓰던 스택). 바깥(시작점) → 안쪽(실제로 CPU를 쓴 곳) 순서",
            thousands(top.active)
        ),
        format!(
            "# 비율 = 그 함수와 그 아래에서 쓴 CPU / 전체. {}% 미만은 생략. [앱] = 앱 코드",
            py::float_repr(min_pct)
        ),
        String::new(),
    ];
    let label = |(fn_, lib): &(String, String)| {
        let fn_ = top.rename.get(fn_).cloned().unwrap_or_else(|| fn_.clone());
        let where_ = if *lib == top.binary {
            "앱".to_string()
        } else if lib.is_empty() {
            "?".into()
        } else {
            lib.clone()
        };
        let short = if fn_.chars().count() <= 110 {
            fn_
        } else {
            format!("{}…", fn_.chars().take(107).collect::<String>())
        };
        format!("{short}  [{where_}]")
    };
    fn walk(
        node: &CallTree,
        prefix: &str,
        chain: bool,
        total: f64,
        min_pct: f64,
        lines: &mut Vec<String>,
        label: &dyn Fn(&(String, String)) -> String,
    ) {
        let mut items: Vec<&CallTreeChild> = node.children.iter().collect();
        items.sort_by_key(|(_, (c, _))| -c);
        items.retain(|(_, (c, _))| *c as f64 * 100.0 / total >= min_pct);
        let single = items.len() == 1;
        for (i, (frame, (count, children))) in items.iter().enumerate() {
            let last = i == items.len() - 1;
            let pct = format!("{:5.1}%", *count as f64 * 100.0 / total);
            if single && chain {
                lines.push(format!("{prefix}   {pct}  {}", label(frame)));
                walk(children, prefix, true, total, min_pct, lines, label);
            } else {
                lines.push(format!(
                    "{prefix}{}{pct}  {}",
                    if last { "└─ " } else { "├─ " },
                    label(frame)
                ));
                let next = format!("{prefix}{}", if last { "   " } else { "│  " });
                walk(children, &next, true, total, min_pct, lines, label);
            }
        }
    }
    walk(&top.tree, "", false, total, min_pct, &mut lines, &label);
    base::write_file(path, format!("{}\n", lines.join("\n")))?;
    Ok(path.to_path_buf())
}

fn xctrace_xpath(schema: &str) -> String {
    format!("/trace-toc/run[@number=\"1\"]/data/table[@schema=\"{schema}\"]")
}

/// xctrace export로 표 하나를 파일로 꺼내요 (`xctrace_export(out=...)`). 막 녹화한 기록은 다시 시도해요.
pub fn xctrace_export_file(trace: &Path, schema: &str, out: &Path) -> bool {
    let xpath = xctrace_xpath(schema);
    for i in 0..4u64 {
        if let Ok(f) = std::fs::File::create(out) {
            let status = Command::new("xcrun")
                .args(["xctrace", "export", "--input"])
                .arg(trace)
                .args(["--xpath", &xpath])
                .stdout(f)
                .stderr(Stdio::null())
                .status();
            if status.is_ok_and(|s| s.success())
                && std::fs::metadata(out).is_ok_and(|m| m.len() > 0)
            {
                let mut head = vec![0u8; 4_000_000];
                if let Ok(mut f) = std::fs::File::open(out) {
                    let n = std::io::Read::read(&mut f, &mut head).unwrap_or(0);
                    if String::from_utf8_lossy(&head[..n]).contains("<row") {
                        return true;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2 * (i + 1)));
    }
    false
}

/// xctrace export로 표 하나를 글자로 (`xctrace_export`). 없으면 빈 글자예요.
pub fn xctrace_export_text(trace: &Path, schema: &str) -> String {
    let xpath = xctrace_xpath(schema);
    for i in 0..4u64 {
        if let Ok(r) = sh(&[
            "xcrun",
            "xctrace",
            "export",
            "--input",
            &trace.display().to_string(),
            "--xpath",
            &xpath,
        ]) {
            if r.code == 0 && r.stdout.contains("<row") {
                return r.stdout;
            }
        }
        std::thread::sleep(Duration::from_secs(2 * (i + 1)));
    }
    String::new()
}

/// 앱 주소 → 함수 이름 (`atos_names`, dSYM + atos).
pub fn atos_names(
    dsym: Option<&Path>,
    load_addr: Option<&str>,
    addresses: &[String],
) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let dwarf = dsym.and_then(|d| {
        std::fs::read_dir(d.join("Contents").join("Resources").join("DWARF"))
            .ok()?
            .flatten()
            .map(|e| e.path())
            .next()
    });
    let (Some(dwarf), Some(load_addr)) = (dwarf, load_addr.filter(|l| !l.is_empty())) else {
        return names;
    };
    if addresses.is_empty() {
        return names;
    }
    let mut addrs = addresses.to_vec();
    addrs.sort();
    let tail = py::re_static(r" \(in [^)]*\)( \([^)]*\))?$", "");
    for chunk in addrs.chunks(500) {
        let mut cmd = vec![
            "xcrun".to_string(),
            "atos".into(),
            "-o".into(),
            dwarf.display().to_string(),
            "-arch".into(),
            "arm64".into(),
            "-l".into(),
            load_addr.to_string(),
        ];
        cmd.extend(chunk.iter().cloned());
        let out = sh(&cmd).map(|r| r.stdout).unwrap_or_default();
        for (a, line) in chunk.iter().zip(py::splitlines(&out)) {
            let name = tail.replace(py::strip(line), "").into_owned();
            if !name.is_empty() && !name.starts_with("0x") {
                names.insert(a.clone(), name);
            }
        }
    }
    names
}

type Frame = (String, String);

/// Time Profiler 기록(.trace) → 1초 단위 CPU %, 직접 CPU를 쓴 함수, 앱 코드 기준 상위 목록 (`time_profile_analyze`).
/// xctrace XML은 같은 값을 id로 한 번 쓰고 다음부터 ref로 가리켜서 값을 기억하며 읽어요.
pub fn time_profile_analyze(
    trace: &Path,
    app_binary: &str,
    seconds: i64,
    limit: usize,
    pid: Option<i64>,
    dsym: Option<&Path>,
) -> Option<TimeProfile> {
    let xml = PathBuf::from(format!("{}.xml", trace.display()));
    if !xctrace_export_file(trace, "time-profile", &xml) {
        let _ = std::fs::remove_file(&xml);
        return None;
    }
    let text = py::read_text_lossy(&xml).unwrap_or_default();
    let _ = std::fs::remove_file(&xml);
    let doc = roxmltree::Document::parse_with_options(&text, xml_options()).ok();
    let mut ints: HashMap<String, i64> = HashMap::new();
    let mut strs: HashMap<String, String> = HashMap::new();
    let mut bins: HashMap<String, String> = HashMap::new();
    let mut frames: HashMap<String, Frame> = HashMap::new();
    let mut bts: HashMap<String, Vec<Frame>> = HashMap::new();
    let mut loads: Vec<(String, String)> = Vec::new();
    let mut per_sec: std::collections::BTreeMap<i64, i64> = Default::default();
    let mut selfc: Counter<(String, String)> = Counter::default();
    let mut appc: Counter<String> = Counter::default();
    let mut total = 0i64;
    let mut t0: Option<i64> = None;
    let mut tree = CallTree::default();
    if let Some(doc) = &doc {
        for row in doc.descendants().filter(|n| n.has_tag_name("row")) {
            let int_val =
                |el: Option<roxmltree::Node>, ints: &mut HashMap<String, i64>| -> Option<i64> {
                    let el = el?;
                    if let Some(r) = el.attribute("ref") {
                        return ints.get(r).copied();
                    }
                    let v = el.text().unwrap_or("0").trim().parse::<i64>().unwrap_or(0);
                    if let Some(id) = el.attribute("id") {
                        ints.insert(id.into(), v);
                    }
                    Some(v)
                };
            let t = int_val(child(row, "sample-time"), &mut ints);
            let w = int_val(child(row, "weight"), &mut ints)
                .filter(|w| *w != 0)
                .unwrap_or(1_000_000);
            let mut frame_of = |fr: roxmltree::Node,
                                frames: &mut HashMap<String, Frame>,
                                bins: &mut HashMap<String, String>|
             -> Option<Frame> {
                if let Some(r) = fr.attribute("ref") {
                    return frames.get(r).cloned();
                }
                let b = child(fr, "binary").and_then(|b| {
                    if let Some(r) = b.attribute("ref") {
                        return bins.get(r).cloned();
                    }
                    let name = b.attribute("name").unwrap_or_default().to_string();
                    if let (Some(n), Some(addr)) = (b.attribute("name"), b.attribute("load-addr")) {
                        if !n.is_empty() && !addr.is_empty() && !loads.iter().any(|(k, _)| k == n) {
                            loads.push((n.into(), addr.into()));
                        }
                    }
                    if let Some(id) = b.attribute("id") {
                        bins.insert(id.into(), name.clone());
                    }
                    Some(name)
                });
                let v = (
                    fr.attribute("name")
                        .filter(|n| !n.is_empty())
                        .unwrap_or("?")
                        .to_string(),
                    b.unwrap_or_default(),
                );
                if let Some(id) = fr.attribute("id") {
                    frames.insert(id.into(), v.clone());
                }
                Some(v)
            };
            let mut frames_of = |el: roxmltree::Node,
                                 frames: &mut HashMap<String, Frame>,
                                 bins: &mut HashMap<String, String>|
             -> Vec<Frame> {
                el.children()
                    .filter(|c| c.has_tag_name("frame"))
                    .filter_map(|fr| frame_of(fr, frames, bins))
                    .collect()
            };
            let bt_el = child(row, "tagged-backtrace").or_else(|| child(row, "backtrace"));
            let stack: Option<Vec<Frame>> = bt_el.and_then(|el| {
                if let Some(r) = el.attribute("ref") {
                    return bts.get(r).cloned();
                }
                let v = if el.has_tag_name("tagged-backtrace") {
                    match child(el, "backtrace") {
                        Some(inner) => {
                            if let Some(r) = inner.attribute("ref") {
                                bts.get(r).cloned().unwrap_or_default()
                            } else {
                                let v = frames_of(inner, &mut frames, &mut bins);
                                if let Some(id) = inner.attribute("id") {
                                    bts.insert(id.into(), v.clone());
                                }
                                v
                            }
                        }
                        None => frames_of(el, &mut frames, &mut bins),
                    }
                } else {
                    frames_of(el, &mut frames, &mut bins)
                };
                if let Some(id) = el.attribute("id") {
                    bts.insert(id.into(), v.clone());
                }
                Some(v)
            });
            let proc = child(row, "process").map(|el| {
                if let Some(r) = el.attribute("ref") {
                    return strs.get(r).cloned().unwrap_or_default();
                }
                let v = el.attribute("fmt").unwrap_or_default().to_string();
                if let Some(id) = el.attribute("id") {
                    strs.insert(id.into(), v.clone());
                }
                v
            });
            let Some(t) = t else {
                continue;
            };
            if let (Some(pid), Some(proc)) = (pid, proc.as_deref().filter(|p| !p.is_empty())) {
                if !proc.ends_with(&format!("({pid})")) {
                    continue;
                }
            }
            let base_t = *t0.get_or_insert(t);
            let sec = ((t - base_t) as f64 / 1e9) as i64;
            *per_sec.entry(sec).or_default() += w;
            let Some(stack) = stack.filter(|s| !s.is_empty()) else {
                continue;
            };
            total += 1;
            let mut node = &mut tree;
            let mut prev: Option<Frame> = None;
            let slice: Vec<&Frame> = if stack.len() > 80 {
                stack[stack.len() - 80..].iter().rev().collect()
            } else {
                stack.iter().rev().collect()
            };
            for (fn_, lib_) in slice {
                let mut fn_ = fn_.clone();
                if fn_.starts_with("0x") && lib_ != app_binary {
                    fn_ = format!("({lib_} 내부)");
                }
                let key = (fn_.clone(), lib_.clone());
                if prev.as_ref() == Some(&key) && fn_.ends_with(" 내부)") {
                    continue;
                }
                prev = Some(key.clone());
                let entry = node.entry(key);
                entry.0 += 1;
                node = &mut entry.1;
            }
            let (fn_, lib) = &stack[0];
            let key = (
                if fn_ != "???" {
                    fn_.clone()
                } else {
                    format!("??? ({lib})")
                },
                lib.clone(),
            );
            selfc.add(key, 1);
            let mut seen: Vec<&String> = Vec::new();
            for (name, b) in &stack {
                if b == app_binary && !seen.contains(&name) && !app_skip(name) {
                    seen.push(name);
                    appc.add(name.clone(), 1);
                }
            }
        }
    }
    if total == 0 {
        return None;
    }
    let mut unresolved: Vec<String> = selfc
        .items
        .iter()
        .filter(|((f, b), _)| b == app_binary && f.starts_with("0x"))
        .map(|((f, _), _)| f.clone())
        .chain(
            appc.items
                .iter()
                .filter(|(f, _)| f.starts_with("0x"))
                .map(|(f, _)| f.clone()),
        )
        .collect();
    unresolved.sort();
    unresolved.dedup();
    let load = loads
        .iter()
        .find(|(k, _)| k == app_binary)
        .map(|(_, v)| v.as_str());
    let names = atos_names(dsym, load, &unresolved);
    if !names.is_empty() {
        let mut merged_self: Counter<(String, String)> = Counter::default();
        for ((f, lb), v) in &selfc.items {
            merged_self.add(
                (
                    names.get(f).cloned().unwrap_or_else(|| f.clone()),
                    lb.clone(),
                ),
                *v,
            );
        }
        let mut merged_app: Counter<String> = Counter::default();
        for (f, v) in &appc.items {
            merged_app.set_max(names.get(f).cloned().unwrap_or_else(|| f.clone()), *v);
        }
        selfc = merged_self;
        let mut filtered: Counter<String> = Counter::default();
        for (f, v) in merged_app.items {
            if !app_skip(&f) {
                filtered.add(f, v);
            }
        }
        appc = filtered;
    }
    let pct = |v: i64| v as f64 * 100.0 / total as f64;
    let span = match per_sec.keys().next_back() {
        Some(max) => (max + 1).min(seconds),
        None => 0,
    };
    let cpu = (0..span.max(0))
        .map(|i| *per_sec.get(&i).unwrap_or(&0) as f64 / 1e7)
        .collect();
    Some(TimeProfile {
        cpu,
        active: total,
        symbolicated: !names.is_empty() || unresolved.is_empty(),
        tree,
        rename: names,
        binary: app_binary.to_string(),
        self_rows: selfc
            .sorted()
            .into_iter()
            .take(limit)
            .map(|((f, lb), v)| (f, if lb == app_binary { "앱".into() } else { lb }, pct(v)))
            .collect(),
        app_rows: appc
            .sorted()
            .into_iter()
            .take(limit)
            .map(|(f, v)| (f, String::new(), pct(v)))
            .collect(),
    })
}

/// Activity Monitor 기록 → 앱 메모리(MB, physical footprint) 1초 단위 목록 (`activity_memory`).
pub fn activity_memory(trace: &Path, pid: i64) -> Vec<f64> {
    let text = xctrace_export_text(trace, "activity-monitor-process-live");
    let Some(start) = text.find('<') else {
        return Vec::new();
    };
    let Ok(doc) = roxmltree::Document::parse_with_options(&text[start..], xml_options()) else {
        return Vec::new();
    };
    let cols: Vec<Option<String>> = doc
        .descendants()
        .filter(|n| n.has_tag_name("col"))
        .map(|c| {
            c.children()
                .find(|x| x.has_tag_name("mnemonic"))
                .map(|m| m.text().unwrap_or_default().to_string())
        })
        .collect();
    let mut cache: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let mut per_sec: std::collections::BTreeMap<i64, f64> = Default::default();
    let mut t0: Option<i64> = None;
    for row in doc.descendants().filter(|n| n.has_tag_name("row")) {
        let mut d: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
        for (col, c) in cols.iter().zip(row.children().filter(|c| c.is_element())) {
            let v = if let Some(r) = c.attribute("ref") {
                cache.get(r).cloned().unwrap_or((None, None))
            } else {
                let v = (
                    c.text().map(String::from),
                    c.attribute("fmt").map(String::from),
                );
                if let Some(id) = c.attribute("id") {
                    cache.insert(id.into(), v.clone());
                }
                v
            };
            if let Some(col) = col {
                d.insert(col.clone(), v);
            }
        }
        let proc = d
            .get("process")
            .and_then(|v| v.1.clone())
            .unwrap_or_default();
        let mem = d
            .get("memory-physical-footprint")
            .and_then(|v| v.0.clone())
            .filter(|m| !m.is_empty());
        let st = d
            .get("start")
            .and_then(|v| v.0.clone())
            .filter(|s| !s.is_empty());
        let (Some(mem), Some(st)) = (mem, st) else {
            continue;
        };
        if !proc.ends_with(&format!("({pid})")) {
            continue;
        }
        let Ok(t) = st.trim().parse::<i64>() else {
            continue;
        };
        let base_t = *t0.get_or_insert(t);
        per_sec.insert(
            ((t - base_t) as f64 / 1e9) as i64,
            mem.trim().parse::<f64>().unwrap_or(0.0) / 1024.0 / 1024.0,
        );
    }
    per_sec.into_values().collect()
}

/// 실기기 측정 (`DeviceBenchSession`): 실행기가 `[qakit-bench] ready`를 내면 Time Profiler를 붙여 녹화하고 분석해요.
pub struct DeviceBenchSession {
    pub ready: Arc<AtomicBool>,
    pub stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Option<Json>>>,
}

impl DeviceBenchSession {
    pub fn start(ws: Workspace, seconds: i64, base: PathBuf, app_binary: String) -> Self {
        let ready = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, s) = (ready.clone(), stop.clone());
        let handle = std::thread::spawn(move || {
            while !r.load(Ordering::SeqCst) {
                if wait_stop(&s, 1.0) && !r.load(Ordering::SeqCst) {
                    return None;
                }
            }
            Some(measure_device(&ws, seconds, &base, &app_binary))
        });
        DeviceBenchSession {
            ready,
            stop,
            handle: Some(handle),
        }
    }

    pub fn join(&mut self, timeout: f64) -> Option<Json> {
        let handle = self.handle.take()?;
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        while !handle.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        if handle.is_finished() {
            handle.join().ok().flatten()
        } else {
            None
        }
    }
}

fn measure_device(ws: &Workspace, seconds: i64, base: &Path, app_binary: &str) -> Json {
    let dev = ws.device.clone().unwrap();
    let mut pid = None;
    for _ in 0..10 {
        pid = device::device_app_pid(ws);
        if pid.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    let Some(pid) = pid else {
        return Json::from_pairs([("error", Json::str("기기에서 실행 중인 앱을 찾지 못함"))]);
    };
    info(&format!(
        "📈 성능 측정 시작: {} · {} (PID {pid}), {} — Time Profiler",
        dev.name,
        ws.bundle_id_str(),
        human_duration(seconds as f64)
    ));
    let trace = PathBuf::from(format!("{}.trace", base.display()));
    let log = PathBuf::from(format!("{}-xctrace.log", base.display()));
    let record = |target: &[&str]| -> Option<std::process::Child> {
        let _ = std::fs::remove_dir_all(&trace);
        let out = std::fs::File::create(&log).ok()?;
        Command::new("xcrun")
            .args([
                "xctrace",
                "record",
                "--template",
                "Time Profiler",
                "--instrument",
                "Activity Monitor",
            ])
            .args(["--device", &dev.udid])
            .args(target)
            .args(["--time-limit", &format!("{seconds}s"), "--output"])
            .arg(&trace)
            .arg("--no-prompt")
            .stdout(out.try_clone().ok()?)
            .stderr(out)
            .spawn()
            .ok()
    };
    let read_log = || py::read_text_lossy(&log).unwrap_or_default();
    let mut whole_device = false;
    let pid_text = pid.to_string();
    let Some(mut xt) = record(&["--attach", &pid_text]) else {
        return Json::from_pairs([
            ("pid", Json::int(pid)),
            ("trace_error", Json::str("(출력 없음)")),
        ]);
    };
    let start = Instant::now();
    let mut began: Option<Instant> = None;
    let every = if tty() { 1 } else { 15 };
    let interrupt = |c: &std::process::Child| unsafe {
        // SAFETY: 우리가 띄운 xctrace에만 보내요.
        libc::kill(c.id() as i32, libc::SIGINT);
    };
    loop {
        let running = matches!(xt.try_wait(), Ok(None));
        let text = read_log();
        if !running && !(!whole_device && text.contains("Cannot find process")) {
            break;
        }
        if !whole_device && text.contains("Cannot find process") {
            let _ = xt.wait();
            info("ℹ️  무선 연결이라 앱에만 붙지 못함 → 기기 전체를 녹화하고 앱 샘플만 골라냅니다 (기록이 1분에 200MB 안팎)");
            whole_device = true;
            match record(&["--all-processes"]) {
                Some(c) => xt = c,
                None => break,
            }
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        let now = Instant::now();
        if began.is_none() && text.contains("Ctrl-C to stop the recording") {
            began = Some(now);
        }
        if began.is_none() && now.duration_since(start).as_secs() > 90 {
            interrupt(&xt);
            break;
        }
        match began {
            Some(b) if !text.contains("Recording completed") => progress(
                &format!(
                    "📈 성능 측정 중 {} / {} (Time Profiler 녹화)",
                    mmss(now.duration_since(b).as_secs_f64().min(seconds as f64)),
                    mmss(seconds as f64)
                ),
                false,
            ),
            Some(b) => progress(
                &format!(
                    "🧹 측정 완료 → Time Profiler 저장 중 {}",
                    mmss(now.duration_since(b).as_secs_f64() - seconds as f64)
                ),
                false,
            ),
            None => {}
        }
        if now.duration_since(start).as_secs_f64() > (seconds + 600) as f64 {
            interrupt(&xt);
            break;
        }
        std::thread::sleep(Duration::from_secs(every));
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    let code = loop {
        match xt.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
            _ => {
                let _ = xt.kill();
                break xt.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
            }
        }
    };
    progress("📈 성능 측정 끝", true);
    let text = read_log();
    let mut result = Json::from_pairs([("pid", Json::int(pid)), ("device", Json::str(&dev.name))]);
    if code != 0 || !trace.exists() || began.is_none() {
        let _ = std::fs::remove_dir_all(&trace);
        let lines = py::splitlines(py::strip(&text));
        result.set(
            "trace_error",
            Json::str(lines.last().copied().unwrap_or("(출력 없음)")),
        );
        return result;
    }
    let _ = std::fs::remove_file(&log);
    result.set("trace", Json::str(trace.display().to_string()));
    info("🔎 Time Profiler 기록에서 CPU 사용률·함수 정리 중…");
    let app_path = setup::find_built_app(ws);
    let dsym = app_path
        .map(|p| p.with_file_name(format!("{}.dSYM", p.file_name().unwrap().to_string_lossy())));
    let top = time_profile_analyze(
        &trace,
        app_binary,
        seconds,
        10,
        whole_device.then_some(pid),
        dsym.as_deref().filter(|d| d.exists()),
    );
    let toc = sh(&[
        "xcrun",
        "xctrace",
        "export",
        "--input",
        &trace.display().to_string(),
        "--toc",
    ])
    .map(|r| r.stdout)
    .unwrap_or_default();
    let dur = py::re_static(r"<duration>([\d.]+)</duration>", "")
        .captures(&toc)
        .and_then(|c| c[1].parse::<f64>().ok());
    let why = py::re_static(r"<end-reason>([^<]+)</end-reason>", "")
        .captures(&toc)
        .map(|c| c[1].to_string());
    if let Some(d) = dur.filter(|d| *d < seconds as f64 * 0.9) {
        result.set(
            "error",
            Json::str(format!(
                "녹화가 {d:.0}초 만에 끝남 ({}){}",
                why.unwrap_or_else(|| "이유 모름".into()),
                if dev.transport.as_deref() != Some("wired") {
                    " — 무선 연결은 테스트와 녹화를 같이 하면 끊길 수 있음 → 케이블로 연결해 다시"
                } else {
                    ""
                }
            )),
        );
    }
    let Some(top) = top else {
        result.set("error", Json::str("Time Profiler 기록에 앱 샘플이 없음"));
        return result;
    };
    let cpus = top.cpu.clone();
    let mems = activity_memory(&trace, pid);
    let csv = PathBuf::from(format!("{}-cpu.csv", base.display()));
    let mut text = String::from("seconds,cpu_percent,memory_mb\n");
    for (i, c) in cpus.iter().enumerate() {
        text.push_str(&format!(
            "{},{c:.1},{}\n",
            i + 1,
            mems.get(i).map(|m| format!("{m:.1}")).unwrap_or_default()
        ));
    }
    let _ = std::fs::write(&csv, text);
    if !mems.is_empty() {
        result.set("mem_start", Json::Float(mems[0]));
        result.set("mem_end", Json::Float(*mems.last().unwrap()));
        result.set(
            "mem_max",
            Json::Float(mems.iter().cloned().fold(f64::MIN, f64::max)),
        );
    }
    if cpus.is_empty() {
        result.set("error", Json::str("Time Profiler 기록에 앱 샘플이 없음"));
        return result;
    }
    let mut s = cpus.clone();
    s.sort_by(f64::total_cmp);
    let calltree = write_call_tree(
        &PathBuf::from(format!("{}-calltree.txt", base.display())),
        &top,
        &format!(
            "{} · {} · {}",
            ws.bundle_id_str(),
            dev.name,
            human_duration(seconds as f64)
        ),
        0.5,
    )
    .ok();
    result.set("csv", Json::str(csv.display().to_string()));
    result.set("samples", Json::int(cpus.len() as i64));
    result.set(
        "cpu_avg",
        Json::Float(cpus.iter().sum::<f64>() / cpus.len() as f64),
    );
    result.set("cpu_max", Json::Float(*s.last().unwrap()));
    result.set(
        "cpu_p95",
        Json::Float(s[(s.len() - 1).min((s.len() as f64 * 0.95) as usize)]),
    );
    if let Some(c) = calltree {
        result.set("calltree", Json::str(c.display().to_string()));
    }
    result.set("top", top.summary_json());
    result.set("top_raw", Json::str(trace.display().to_string()));
    result.set(
        "top_how",
        Json::str(format!(
            "Time Profiler, 1ms 간격, 측정 전체{}",
            if whole_device {
                " · 무선이라 기기 전체 녹화에서 앱만 골라냄"
            } else {
                ""
            }
        )),
    );
    result
}

fn fnum(s: &Json, k: &str) -> f64 {
    s.get(k).and_then(Json::as_f64).unwrap_or(0.0)
}

fn short90(t: &str) -> String {
    if t.chars().count() <= 90 {
        t.to_string()
    } else {
        format!("{}…", t.chars().take(87).collect::<String>())
    }
}

fn rows_of(top: &Json, key: &str) -> Vec<(String, String, f64)> {
    top.get(key)
        .and_then(Json::as_list)
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let l = r.as_list()?;
            Some((l.first()?.py_str(), l.get(1)?.py_str(), l.get(2)?.as_f64()?))
        })
        .collect()
}

/// 성능 측정 요약 파일 (`write_bench_summary`) → `(경로, 줄)`.
pub fn write_bench_summary(
    base: &Path,
    seconds: i64,
    scenario: &str,
    ws: &Workspace,
    s: &Json,
) -> Result<(PathBuf, Vec<String>)> {
    let where_ = match &ws.device {
        Some(d) => format!("실기기 {} ({}, iOS {})", d.name, d.model, d.os),
        None => format!("시뮬레이터 {}", ws.simulator),
    };
    let mut lines = vec![
        "# 성능 측정 요약".to_string(),
        format!("시나리오: {scenario}"),
        format!(
            "앱: {} ({}, {}) · {where_}",
            ws.bundle_id_str(),
            ws.configuration.py_str(),
            ws.build.as_str()
        ),
        format!(
            "측정: {} (시나리오 마지막 화면에서 그대로)",
            human_duration(seconds as f64)
        ),
        String::new(),
    ];
    if let Some(e) = s.get("error").filter(|e| e.truthy()) {
        lines.push(format!("⚠️ {}", e.py_str()));
    }
    if s.get("cpu_avg").is_some() {
        lines.push(format!(
            "CPU 평균 {:.1}%  ·  p95 {:.1}%  ·  최대 {:.1}%  (100% = 코어 1개, 샘플 {}개)",
            fnum(s, "cpu_avg"),
            fnum(s, "cpu_p95"),
            fnum(s, "cpu_max"),
            s.get("samples").map(Json::py_str).unwrap_or_default()
        ));
        if s.get("mem_start").is_some() {
            lines.push(format!(
                "메모리 시작 {:.0}MB → 끝 {:.0}MB (최대 {:.0}MB)",
                fnum(s, "mem_start"),
                fnum(s, "mem_end"),
                fnum(s, "mem_max")
            ));
        }
        lines.push(format!(
            "1초 단위 기록: {}",
            s.get("csv").map(Json::py_str).unwrap_or_default()
        ));
    }
    let top = s.get("sample_top").filter(|t| t.truthy());
    let wins: Vec<(i64, i64)> = s
        .get("sample_windows")
        .and_then(Json::as_list)
        .into_iter()
        .flatten()
        .filter_map(|w| {
            let l = w.as_list()?;
            Some((l.first()?.as_f64()? as i64, l.get(1)?.as_f64()? as i64))
        })
        .collect();
    if let Some(top) = s.get("top").filter(|t| t.truthy()) {
        lines.push(String::new());
        lines.push(format!(
            "함수별 CPU ({}) — 샘플 {}개 기준",
            s.get("top_how").map(Json::py_str).unwrap_or_default(),
            thousands(fnum(top, "active") as i64)
        ));
        lines.push("직접 CPU를 쓴 함수 (스택 맨 위):".into());
        for (f, lb, pct) in rows_of(top, "self") {
            lines.push(format!("  {pct:5.1}%  {}  [{lb}]", short90(&f)));
        }
        let app = rows_of(top, "app");
        if !app.is_empty() {
            lines.push("앱 코드 기준 (그 함수가 부른 것까지 포함):".into());
            for (f, _, pct) in app {
                lines.push(format!("  {pct:5.1}%  {}", short90(&f)));
            }
        }
        if let Some(c) = s.get("calltree").filter(|c| c.truthy()) {
            lines.push(format!("호출 트리 (텍스트): {}", c.py_str()));
        }
        lines.push(format!(
            "Time Profiler 기록: {} (Instruments로 열기: open <파일>)",
            s.get("top_raw").map(Json::py_str).unwrap_or_default()
        ));
    } else if let Some(e) = s.get("trace_error").filter(|e| e.truthy()) {
        lines.push(String::new());
        lines.push(format!("Time Profiler 녹화 실패: {}", e.py_str()));
    } else if let Some(top) = top {
        let covered: i64 = wins.iter().map(|(_, d)| d).sum();
        let how = if wins.len() == 1 {
            "측정 전체".to_string()
        } else {
            format!(
                "{}마다 {SAMPLE_WINDOW}초씩 {}번, 합계 {}",
                mmss(SAMPLE_EVERY as f64),
                wins.len(),
                human_duration(covered as f64)
            )
        };
        lines.push(String::new());
        lines.push(format!(
            "함수별 CPU (sample, {SAMPLE_INTERVAL_MS}ms 간격, {how}) — 기다리는 스레드는 빼고 CPU를 쓴 샘플 {}개 기준",
            thousands(fnum(top, "active") as i64)
        ));
        lines.push("직접 CPU를 쓴 함수 (스택 맨 위):".into());
        for (f, lb, pct) in rows_of(top, "self") {
            lines.push(format!("  {pct:5.1}%  {}  [{lb}]", short90(&f)));
        }
        let app = rows_of(top, "app");
        if !app.is_empty() {
            lines.push("앱 코드 기준 (그 함수가 부른 것까지 포함):".into());
            for (f, src, pct) in app {
                lines.push(format!(
                    "  {pct:5.1}%  {}{}",
                    short90(&f),
                    if src.is_empty() {
                        String::new()
                    } else {
                        format!("  — {src}")
                    }
                ));
            }
        }
        let files: Vec<String> = s
            .get("samples_files")
            .and_then(Json::as_list)
            .map(|l| l.iter().map(Json::py_str).collect())
            .unwrap_or_default();
        let raw = if files.len() == 1 {
            files[0].clone()
        } else {
            Path::new(files.first().map(String::as_str).unwrap_or_default())
                .parent()
                .unwrap_or(Path::new(""))
                .join("bench-sample-*.txt")
                .display()
                .to_string()
        };
        lines.push(format!("원본 호출 트리: {raw}"));
    } else if let Some(p) = s.get("profile_skipped").filter(|p| p.truthy()) {
        lines.push(String::new());
        lines.push(format!("함수별 CPU: 건너뜀 ({})", p.py_str()));
    } else if s.get("sample_top").is_some() {
        lines.push(String::new());
        lines.push("함수별 CPU: sample 기록을 얻지 못함".into());
    }
    lines.push(String::new());
    lines.push(if ws.device.is_some() {
        "주의: 실기기 측정. Time Profiler를 붙인 동안이라 약간의 부하가 더해진다.".into()
    } else {
        "주의: 시뮬레이터(Mac CPU) 측정이라 실제 기기와 절대값이 다르다. 같은 조건끼리 비교할 때 쓴다.".into()
    });
    let path = PathBuf::from(format!("{}-summary.txt", base.display()));
    base::write_file(&path, format!("{}\n", lines.join("\n")))?;
    Ok((path, lines))
}

enum Bench {
    Sim(BenchSession),
    Device(DeviceBenchSession),
}

impl Bench {
    fn stop(&self) {
        match self {
            Bench::Sim(b) => b.stop.store(true, Ordering::SeqCst),
            Bench::Device(b) => b.stop.store(true, Ordering::SeqCst),
        }
    }

    fn join(&mut self, timeout: f64) -> Option<Json> {
        match self {
            Bench::Sim(b) => b.join(timeout),
            Bench::Device(b) => b.join(timeout),
        }
    }
}

/// `launch: reuse`인데 `start:`가 없을 때 첫 단계로 시작 화면 조건을 정해요 (`guess_start`).
/// `wait: X` → `{exists: X}`, `tap` · `type`의 `into` · `long-press` → `{visible: X}`, `expect: 조건` → 그 조건.
/// 묶음(`use:`를 펼친 group)은 안의 첫 단계를 봐요. `if` · `repeat` 같은 다른 단계로 시작하면 못 정해요.
fn guess_start(steps: &Json) -> Option<Json> {
    for step in steps.as_list()? {
        let pairs = step.as_dict()?;
        if pairs.iter().all(|(k, _)| k == "note") {
            continue;
        }
        if step.get("group").is_some() {
            return step.get("steps").and_then(guess_start);
        }
        let cond = |key: &str, target: &Json| Some(Json::from_pairs([(key, target.clone())]));
        if let Some(t) = step.get("wait") {
            let t = if t.is_dict() {
                t.get("for").unwrap_or(t)
            } else {
                t
            };
            return cond("exists", t);
        }
        for key in ["tap", "long-press"] {
            if let Some(t) = step.get(key) {
                return cond("visible", t);
            }
        }
        if let Some(t) = step.get("type").and_then(|v| v.get("into")) {
            return cond("visible", t);
        }
        if let Some(c) = step.get("expect").filter(|c| c.is_dict()) {
            return Some(c.clone());
        }
        return None;
    }
    None
}

/// 시나리오 하나 실행 (`_cmd_run`): ID 검사 · 변수 · 동기화 · (성능 측정) · 상주 실행기 또는 xcodebuild.
pub fn run_one(ws: &mut Workspace, args: &RunArgs, name: &str) -> Result<()> {
    results::prefetch_worktree(ws);
    let (path, mut scenario) = run::load_checked_scenario(ws, name, !args.no_check)?;
    let mut overrides: Vec<(String, String)> = Vec::new();
    for item in &args.var {
        let (key, value) = match item.split_once('=') {
            Some((k, v)) if !py::strip(k).is_empty() => (py::strip(k).to_string(), v.to_string()),
            _ => {
                return Err(
                    Fail::new(format!("--var 형식이 잘못됐습니다: {}", py::repr_str(item)))
                        .hint("예) --var ship=\"ULTRA FOREST\""),
                )
            }
        };
        match overrides.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => overrides.push((key, value)),
        }
    }
    if !overrides.is_empty() {
        let mut vars = match scenario.get("vars") {
            Some(v @ Json::Dict(_)) => v.clone(),
            _ => Json::dict(),
        };
        for (k, v) in &overrides {
            vars.set(k.clone(), Json::str(v));
        }
        scenario.set("vars", vars);
        info(&format!(
            "변수: {}",
            overrides
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if args.reuse_app {
        scenario.set("launch", Json::str("reuse"));
    }
    if scenario.get_str("launch") == Some("reuse") && !scenario.get_truthy("start") {
        // start:가 없으면 첫 단계가 다루는 요소로 시작 화면을 확인해요 (앱 실행 몇 초 절약). 못 정하면 다시 켜요.
        match scenario.get("steps").and_then(guess_start) {
            Some(start) => {
                info(&format!(
                    "앱 재사용: 시작 화면은 첫 단계로 확인 ({})",
                    start.dumps(None)
                ));
                scenario.set("start", start);
            }
            None => info("앱 재사용: 시작 화면 조건(start:)이 없고 첫 단계로도 정할 수 없어 앱을 다시 켭니다"),
        }
    }
    let file_name = path.file_name().unwrap().to_string_lossy().into_owned();
    let stem = file_name.replace(".qa.yml", "");
    let out = ws
        .root
        .join(".qakit")
        .join("scenarios")
        .join(format!("{stem}.json"));
    base::mkdirs(out.parent().unwrap())?;
    base::write_file(&out, scenario::to_json(&scenario))?;
    results::auto_sync(ws)?;
    let mut extra: Vec<(String, String)> =
        vec![("SCENARIO_JSON".into(), out.display().to_string())];
    let has_reset = args.reset || scenario.get("reset") == Some(&Json::Bool(true));
    if has_reset {
        let udid = device::ensure_booted(ws)?;
        setup::reset_app(ws, &udid)?;
        extra.push(("RESET".into(), "1".into()));
    }
    let mut bench: Option<Bench> = None;
    let mut run_dir: Option<PathBuf> = None;
    let mut bench_seconds = 0i64;
    let mut base_path = PathBuf::new();
    if let Some(b) = args.bench.as_deref().filter(|b| !b.is_empty()) {
        let Some(parsed) = parse_duration(b) else {
            return Err(Fail::new(format!("--bench {b}: 시간에 단위를 붙이세요.")).hint(
                "예) --bench 30s (30초) / --bench 30m (30분) / --bench 1h (1시간) / --bench 1h30m · 30초 · 5분도 됨",
            ));
        };
        bench_seconds = py::round_int(parsed);
        if bench_seconds < BENCH_MIN_SECONDS {
            return Err(Fail::new(format!(
                "--bench는 {BENCH_MIN_SECONDS}초 이상이어야 합니다 (입력: {}).",
                human_duration(bench_seconds as f64)
            )));
        }
        let rd = build::new_run_dir(
            ws,
            &format!("bench-{}", short_duration(bench_seconds as f64)),
            Some(&stem),
        )?;
        base_path = rd.join("bench");
        run_dir = Some(rd);
        extra.push(("BENCH_SIGNAL".into(), base_path.display().to_string()));
        extra.push(("BENCH_SECONDS".into(), bench_seconds.to_string()));
        let mut profile = !args.no_profile;
        if let Some(dev) = ws.device.clone() {
            if dev.transport.as_deref() != Some("wired") {
                warn("무선 연결입니다. 무선에서는 Time Profiler가 앱에 붙지 못하고, 기기 전체 녹화는 테스트와 같이 돌면 몇 초 만에 끊깁니다 (2026-11 확인) → 측정은 케이블로 연결해서 하세요. 일단 시도합니다.");
            }
            if args.no_profile {
                warn("실기기는 Time Profiler로만 잴 수 있어 --no-profile을 무시합니다");
            }
            profile = true;
            extra.retain(|(k, _)| k != "BENCH_SIGNAL");
            extra.push(("BENCH_SIGNAL".into(), "device".into()));
            extra.push(("BENCH_LEAD".into(), "45".into()));
            let binary = setup::find_built_app(ws)
                .and_then(|app| setup::plist_value(&app.join("Info.plist"), "CFBundleExecutable"))
                .unwrap_or_else(|| "app".into());
            bench = Some(Bench::Device(DeviceBenchSession::start(
                ws.clone(),
                bench_seconds,
                base_path.clone(),
                binary,
            )));
        } else {
            let udid = device::ensure_booted(ws)?;
            bench = Some(Bench::Sim(BenchSession::start(
                udid,
                ws.bundle_id_str(),
                bench_seconds,
                base_path.clone(),
                profile,
            )));
        }
        info(&format!(
            "성능 측정 예약: 시나리오가 끝나면 {} 동안 {} 기록",
            human_duration(bench_seconds as f64),
            if ws.device.is_some() {
                "CPU + 함수별 CPU (Time Profiler)".to_string()
            } else {
                format!(
                    "CPU·메모리{}",
                    if profile {
                        " + 함수별 CPU(sample)"
                    } else {
                        ""
                    }
                )
            }
        ));
    }
    info(&format!(
        "시나리오 실행: {} ({file_name})",
        scenario
            .get("name")
            .map(Json::py_str)
            .unwrap_or_else(|| "None".into())
    ));
    if ws.platform == "android" && (bench.is_some() || args.no_serve) {
        return Err(Fail::new(
            "안드로이드는 상주 실행기로만 실행합니다 (--bench·--no-serve는 아직 iOS만).",
        ));
    }
    if bench.is_none() && !args.no_serve {
        let udid = match &ws.device {
            Some(d) => d.udid.clone(),
            None => device::ensure_booted(ws)?,
        };
        if args.serve || ws.platform == "android" || run::serve_ready_for(ws, &udid) {
            if has_reset {
                run::serve_stop(&udid, None, true, false);
            }
            return run::run_via_serve(ws, &udid, &out, &path, &scenario, args.timeout);
        }
    }
    let video_udid = if bench.is_some() || ws.device.is_some() {
        None
    } else {
        Some(device::ensure_booted(ws)?)
    };
    let mut video = RunVideo::new(ws, video_udid.as_deref());
    let ready_flag = match &bench {
        Some(Bench::Device(d)) => Some(d.ready.clone()),
        _ => None,
    };
    let mut on_line = |line: &str| {
        if let Some(flag) = &ready_flag {
            if line.contains("[qakit-bench] ready") {
                flag.store(true, Ordering::SeqCst);
            }
        }
    };
    let result = run::run_scenario_runner(
        ws,
        "test_run",
        &extra,
        "run",
        false,
        Some(&stem),
        run_dir.as_deref(),
        if ready_flag.is_some() {
            Some(&mut on_line)
        } else {
            None
        },
    );
    if let Some(b) = &bench {
        b.stop();
    }
    let (success, xcresult) = match &result {
        Ok((s, x, _)) => (*s, Some(x.clone())),
        Err(_) => (false, None),
    };
    let video_path = video.finish(success, xcresult.as_ref().and_then(|x| x.parent()));
    let (success, xcresult, _) = result?;
    if let Some(b) = bench.as_mut() {
        let timeout = if ws.device.is_some() {
            (bench_seconds + 900) as f64
        } else {
            300.0
        };
        let summary = b.join(timeout);
        for suffix in [".ready", ".done"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", base_path.display()));
        }
        if let Some(summary) = summary {
            let (summary_path, lines) = write_bench_summary(
                &base_path,
                bench_seconds,
                &scenario
                    .get("name")
                    .map(Json::py_str)
                    .unwrap_or_else(|| "None".into()),
                ws,
                &summary,
            )?;
            println!();
            for line in &lines[4..lines.len() - 1] {
                if !line.is_empty() {
                    println!("  {line}");
                }
            }
            ok(&format!("성능 측정 요약: {}", summary_path.display()));
        } else if success {
            warn("성능 측정이 시작되지 않았습니다 (시나리오가 측정 단계까지 가지 못함)");
        }
    }
    println!();
    if success {
        ok(&format!("통과 — 결과: {}", xcresult.display()));
        return Ok(());
    }
    let mask = base::masker(&ws.secrets());
    let mut text = results::summarize(&xcresult, &mask)?;
    if let Some(v) = &video_path {
        text.push_str(&format!(
            "\n   영상 (마지막 {}초): {}",
            RunVideo::KEEP_SECONDS,
            v.display()
        ));
    }
    println!("{text}");
    let cause = py::re_static(r"원인: (.*)", "")
        .captures(&text)
        .map(|c| py::strip(&c[1]).to_string());
    let last = py::re_static(r"마지막 단계:\s*(?:\n\s*-\s*)?(.*)", "")
        .captures(&text)
        .map(|c| py::strip(&c[1]).to_string());
    if let Some(cause) = &cause {
        run::set_last_failure(cause, last.as_deref().unwrap_or(""), cause);
    }
    if !xcresult.exists() {
        return Err(Fail::new("실패 (실행 환경 문제: 결과 파일 없음)")
            .hint(format!(
                "로그: {}",
                xcresult.parent().unwrap().join("output.log").display()
            ))
            .code(2));
    }
    Err(Fail::new("실패")
        .hint(format!("자세한 결과: {}", xcresult.display()))
        .code(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guess_start_from_first_step() {
        let guess = |text: &str| guess_start(&Json::loads(text).unwrap()).map(|j| j.dumps(None));
        assert_eq!(
            guess(r#"[{"note":"x"},{"wait":"A"}]"#).as_deref(),
            Some(r#"{"exists": "A"}"#)
        );
        assert_eq!(
            guess(r#"[{"wait":{"for":"A","timeout":3}}]"#).as_deref(),
            Some(r#"{"exists": "A"}"#)
        );
        assert_eq!(
            guess(r#"[{"tap":"B","expect":{"visible":"C"}}]"#).as_deref(),
            Some(r#"{"visible": "B"}"#)
        );
        assert_eq!(
            guess(r#"[{"type":{"into":"E","text":"t"}}]"#).as_deref(),
            Some(r#"{"visible": "E"}"#)
        );
        assert_eq!(
            guess(r#"[{"group":"home","steps":[{"tap":"T"}]}]"#).as_deref(),
            Some(r#"{"visible": "T"}"#)
        );
        // 다시 켜는 단계 · 조건 단계로 시작하면 정하지 않아요
        assert_eq!(guess(r#"[{"relaunch":true},{"wait":"A"}]"#), None);
        assert_eq!(guess(r#"[{"if":{"exists":"X"},"then":[]}]"#), None);
    }

    #[test]
    fn durations_like_python() {
        assert_eq!(parse_duration("1h30m"), Some(5400.0));
        assert_eq!(parse_duration("1시간30분"), Some(5400.0));
        assert_eq!(parse_duration("30"), None);
        assert_eq!(parse_duration("2 m"), Some(120.0));
        assert_eq!(short_duration(90.0), "1m30s");
        assert_eq!(human_duration(5400.0), "1시간 30분");
        assert_eq!(mmss(3661.0), "1:01:01");
        assert_eq!(thousands(12345), "12,345");
    }

    #[test]
    fn windows_like_python() {
        assert_eq!(sample_windows(30), vec![(0, 30)]);
        assert_eq!(sample_windows(364), vec![(0, 20), (180, 20)]);
    }
}
