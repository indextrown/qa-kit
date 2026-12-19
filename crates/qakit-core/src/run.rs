//! 시나리오 실행 · 상주 실행기 · run · check · coverage (`lib/qakit/50_run_serve.py`).
//! 실기기 실행기 빌드(`ensure_device_runner`, `10_device.py`)와 탭 기록 · 탭+기다림 합치기(`70_save_do.py`)도 여기 둬요.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::android;
use crate::base::{self, children, info, kit_dir, ok, sh, sh_ok, warn, Fail, Result, Workspace};
use crate::bench;
use crate::build::{self, OnLine};
use crate::device;
use crate::difflib;
use crate::hash::Sha1;
use crate::py::{self, Json};
use crate::results;
use crate::tools::{gen_ids, scenario};

fn io(e: std::io::Error) -> Fail {
    Fail::new(e.to_string())
}

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_default()
}

// ─────────────────────────────── 시나리오 실행 (파일만으로) ───────────────────────────────

fn hash_runner_sources(h: &mut Sha1) {
    let kit = kit_dir();
    for base_dir in [
        kit.join("Sources").join("QAKit"),
        kit.join("ScenarioRunner"),
    ] {
        let mut files = base::rglob(&base_dir);
        base::sort_paths(&mut files);
        for f in files {
            if f.is_file() && !f.display().to_string().contains(".xcodeproj") {
                h.update(
                    f.strip_prefix(kit)
                        .unwrap_or(&f)
                        .display()
                        .to_string()
                        .as_bytes(),
                );
                h.update(&std::fs::read(&f).unwrap_or_default());
            }
        }
    }
}

/// 실행기 소스(QAKit + ScenarioRunner)의 해시 (`scenario_runner_source_hash`). Xcode 버전은 빼요.
pub fn scenario_runner_source_hash() -> String {
    let mut h = Sha1::new();
    hash_runner_sources(&mut h);
    h.hexdigest()
}

/// 플랫폼에 맞는 실행기 소스 해시 (`runner_source_hash`).
pub fn runner_source_hash(ws: &Workspace) -> String {
    if ws.platform == "android" {
        android::android_runner_hash()
    } else {
        scenario_runner_source_hash()
    }
}

fn xctestruns(dir: &Path, contains: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir.join("Build").join("Products"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            n.ends_with(".xctestrun") && n.contains(contains)
        })
        .collect();
    out.sort();
    out
}

/// 범용 시나리오 실행기를 필요할 때만 빌드해요 (`ensure_scenario_runner`).
pub fn ensure_scenario_runner(udid: &str) -> Result<PathBuf> {
    let mut h = Sha1::new();
    h.update(scenario_runner_source_hash().as_bytes());
    h.update(sh(&["xcodebuild", "-version"])?.stdout.as_bytes());
    let digest = h.hexdigest();
    let build_dir = base::scenario_build();
    let stamp = build_dir.join(".stamp");
    let found = xctestruns(&build_dir, "");
    if !found.is_empty() && std::fs::read_to_string(&stamp).ok().as_deref() == Some(digest.as_str())
    {
        return Ok(found[0].clone());
    }
    info("시나리오 실행기 빌드 중 (도구가 바뀌었을 때 한 번)...");
    let runner = base::scenario_runner_src()?;
    let r = runner.display().to_string();
    sh_ok(&[
        "xcodegen",
        "generate",
        "--quiet",
        "--spec",
        &runner.join("project.yml").display().to_string(),
        "--project",
        &r,
    ])?;
    let out = sh(&[
        "xcodebuild".to_string(),
        "build-for-testing".into(),
        "-project".into(),
        runner
            .join("QAScenarioRunner.xcodeproj")
            .display()
            .to_string(),
        "-scheme".into(),
        "ScenarioTests".into(),
        "-destination".into(),
        format!("id={udid}"),
        "-derivedDataPath".into(),
        build_dir.display().to_string(),
    ])?;
    if out.code != 0 {
        let errors = build::unique(
            py::splitlines(&out.stdout)
                .into_iter()
                .filter(|l| l.contains("error:"))
                .take(10),
        );
        return Err(Fail::new("시나리오 실행기 빌드 실패").hint(errors.join("\n   ")));
    }
    base::write_file(&stamp, &digest)?;
    xctestruns(&build_dir, "")
        .into_iter()
        .next()
        .ok_or_else(|| Fail::new("시나리오 실행기 빌드 결과(.xctestrun)를 찾지 못했습니다"))
}

/// 시나리오 실행기를 실기기용으로 서명해서 빌드해요 (`ensure_device_runner`). 도구 · 팀이 바뀌었을 때만이에요.
pub fn ensure_device_runner(team: &str) -> Result<PathBuf> {
    let build_dir = base::build_dir().join(format!("scenario-runner-device-{team}"));
    let mut h = Sha1::new();
    h.update(team.as_bytes());
    hash_runner_sources(&mut h);
    h.update(sh(&["xcodebuild", "-version"])?.stdout.as_bytes());
    let digest = h.hexdigest();
    let stamp = build_dir.join(".stamp");
    let found = xctestruns(&build_dir, "iphoneos");
    if !found.is_empty() && std::fs::read_to_string(&stamp).ok().as_deref() == Some(digest.as_str())
    {
        return Ok(found[0].clone());
    }
    info("시나리오 실행기 빌드 중 (실기기용, 도구가 바뀌었을 때 한 번)...");
    let runner = base::scenario_runner_src()?;
    sh_ok(&[
        "xcodegen",
        "generate",
        "--quiet",
        "--spec",
        &runner.join("project.yml").display().to_string(),
        "--project",
        &runner.display().to_string(),
    ])?;
    let out = sh(&[
        "xcodebuild".to_string(),
        "build-for-testing".into(),
        "-project".into(),
        runner
            .join("QAScenarioRunner.xcodeproj")
            .display()
            .to_string(),
        "-scheme".into(),
        "ScenarioTests".into(),
        "-destination".into(),
        "generic/platform=iOS".into(),
        "-derivedDataPath".into(),
        build_dir.display().to_string(),
        "CODE_SIGNING_ALLOWED=YES".into(),
        "CODE_SIGN_STYLE=Automatic".into(),
        format!("DEVELOPMENT_TEAM={team}"),
        "-allowProvisioningUpdates".into(),
    ])?;
    if out.code != 0 {
        let errors = build::unique(
            py::splitlines(&out.stdout)
                .into_iter()
                .filter(|l| l.contains("error:"))
                .take(10),
        );
        return Err(Fail::new("시나리오 실행기 빌드 실패 (실기기)").hint(errors.join("\n   ")));
    }
    base::write_file(&stamp, &digest)?;
    xctestruns(&build_dir, "iphoneos")
        .into_iter()
        .next()
        .ok_or_else(|| Fail::new("시나리오 실행기 빌드 결과(.xctestrun)를 찾지 못했습니다"))
}

// ─────────────────────────────── 상주 실행기 ───────────────────────────────

/// `~/.qakit/serve`.
pub fn serve_dir() -> PathBuf {
    base::home_dir().join(".qakit").join("serve")
}

pub fn serve_state_file(udid: &str) -> PathBuf {
    serve_dir().join(format!("{udid}.json"))
}

pub fn serve_load(udid: &str) -> Option<Json> {
    Json::loads(&std::fs::read_to_string(serve_state_file(udid)).ok()?)
}

/// `os.kill(pid, 0)`이 되는지 (`_pid_alive`).
pub fn pid_alive(pid: Option<&Json>) -> bool {
    let Some(pid) = pid.and_then(|p| match p {
        Json::Int(s) => s.parse::<i32>().ok(),
        Json::Str(s) => py::strip(s).parse::<i32>().ok(),
        Json::Float(f) => Some(*f as i32),
        Json::Bool(b) => Some(*b as i32),
        _ => None,
    }) else {
        return false;
    };
    // SAFETY: 신호 0은 프로세스가 있는지만 봐요.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// 프로세스 그룹째 SIGTERM (`os.killpg(pid, 15)`).
pub fn killpg(pid: u32) {
    // SAFETY: 우리가 띄운 프로세스 그룹에만 보내요.
    unsafe {
        libc::killpg(pid as i32, libc::SIGTERM);
    }
}

/// 새 세션(프로세스 그룹)으로 띄우고 출력은 `log` 파일로 (`Popen(..., start_new_session=True)`).
pub fn spawn_session(cmd: &[&str], env: Option<&[(String, String)]>, log: &Path) -> Result<Child> {
    use std::os::unix::process::CommandExt;
    let out = std::fs::File::create(log).map_err(io)?;
    let mut command = Command::new(cmd[0]);
    command
        .args(&cmd[1..])
        .stdout(out.try_clone().map_err(io)?)
        .stderr(out)
        .stdin(Stdio::null())
        .process_group(0);
    children::fresh(&mut command);
    if let Some(env) = env {
        command.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    }
    command.spawn().map_err(io)
}

/// 무작위 토큰: `/dev/urandom` 32바이트의 SHA-1 (`hashlib.sha1(os.urandom(32)).hexdigest()`).
pub fn new_token() -> String {
    let mut buf = [0u8; 32];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    }
    let mut h = Sha1::new();
    h.update(&buf);
    h.hexdigest()
}

/// 무작위 16비트 (`int.from_bytes(os.urandom(2), "big")`).
fn random_u16() -> u16 {
    let mut buf = [0u8; 2];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    }
    u16::from_be_bytes(buf)
}

/// 상주 실행기 요청이 실패한 까닭.
#[derive(Debug)]
pub enum ServeError {
    /// 제한 시간을 넘겼어요 (`ServeTimeout`).
    Timeout,
    /// 연결하지 못했어요 (`ConnectionError`).
    Connection(String),
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServeError::Timeout => write!(f, "timeout"),
            ServeError::Connection(m) => write!(f, "{m}"),
        }
    }
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    )
}

fn io_serve(e: std::io::Error) -> ServeError {
    if is_timeout(&e) {
        ServeError::Timeout
    } else {
        ServeError::Connection(e.to_string())
    }
}

// ─────────── usbmuxd (USB 실기기의 기기 안 127.0.0.1로 가는 연결, iproxy와 같은 방식) ───────────
// XML plist는 손으로 만들고 roxmltree로 읽어요(D-34).

pub const USBMUXD_SOCKET: &str = "/var/run/usbmuxd";

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `plistlib.dumps(dict)`: 키를 이름순으로, 값은 글자 · 정수만 (usbmuxd 메시지).
pub fn plist_dumps(items: &[(&str, Json)]) -> String {
    let mut sorted: Vec<&(&str, Json)> = items.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n",
    );
    for (k, v) in sorted {
        out.push_str(&format!("\t<key>{}</key>\n", xml_escape(k)));
        match v {
            Json::Int(i) => out.push_str(&format!("\t<integer>{i}</integer>\n")),
            Json::Bool(true) => out.push_str("\t<true/>\n"),
            Json::Bool(false) => out.push_str("\t<false/>\n"),
            other => out.push_str(&format!(
                "\t<string>{}</string>\n",
                xml_escape(&other.py_str())
            )),
        }
    }
    out.push_str("</dict>\n</plist>\n");
    out
}

fn plist_node(node: roxmltree::Node) -> Json {
    match node.tag_name().name() {
        "dict" => {
            let mut items = Vec::new();
            let mut key = None;
            for c in node.children().filter(|c| c.is_element()) {
                if c.has_tag_name("key") {
                    key = Some(c.text().unwrap_or_default().to_string());
                } else if let Some(k) = key.take() {
                    items.push((k, plist_node(c)));
                }
            }
            Json::Dict(items)
        }
        "array" => Json::List(
            node.children()
                .filter(|c| c.is_element())
                .map(plist_node)
                .collect(),
        ),
        "integer" => Json::Int(py::strip(node.text().unwrap_or("0")).to_string()),
        "real" => Json::Float(py::strip(node.text().unwrap_or("0")).parse().unwrap_or(0.0)),
        "true" => Json::Bool(true),
        "false" => Json::Bool(false),
        _ => Json::Str(node.text().unwrap_or_default().to_string()),
    }
}

/// XML plist → 값 (`plistlib.loads`).
pub fn plist_loads(text: &str) -> Option<Json> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options).ok()?;
    let root = doc.root_element();
    let first = root.children().find(|c| c.is_element())?;
    Some(plist_node(first))
}

fn usbmux_call(
    msg: &[(&str, Json)],
    timeout: f64,
) -> std::result::Result<(std::os::unix::net::UnixStream, Json), ServeError> {
    use std::os::unix::net::UnixStream;
    let wrap = |e: std::io::Error| ServeError::Connection(format!("usbmuxd: {e}"));
    let mut sock = UnixStream::connect(USBMUXD_SOCKET).map_err(wrap)?;
    let t = Some(Duration::from_secs_f64(timeout.max(0.001)));
    sock.set_read_timeout(t).map_err(wrap)?;
    sock.set_write_timeout(t).map_err(wrap)?;
    let mut items: Vec<(&str, Json)> = msg.to_vec();
    items.push(("ClientVersionString", Json::str("qakit")));
    items.push(("ProgName", Json::str("qakit")));
    let body = plist_dumps(&items).into_bytes();
    let mut packet = Vec::new();
    for v in [16 + body.len() as u32, 1, 8, 1] {
        packet.extend_from_slice(&v.to_le_bytes());
    }
    packet.extend_from_slice(&body);
    sock.write_all(&packet).map_err(wrap)?;
    let mut head = [0u8; 16];
    sock.read_exact(&mut head).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            ServeError::Connection("usbmuxd 연결이 끊김".into())
        } else {
            wrap(e)
        }
    })?;
    let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize - 16;
    let mut data = vec![0u8; size];
    sock.read_exact(&mut data).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            ServeError::Connection("usbmuxd 연결이 끊김".into())
        } else {
            wrap(e)
        }
    })?;
    let res = plist_loads(&String::from_utf8_lossy(&data)).unwrap_or_else(Json::dict);
    Ok((sock, res))
}

/// usbmuxd가 보는 기기 번호 (`usbmux_device_id`). 없으면 `None`(USB로 연결 안 됨)이에요.
pub fn usbmux_device_id(udid: &str) -> std::result::Result<Option<Json>, ServeError> {
    let (_sock, res) = usbmux_call(&[("MessageType", Json::str("ListDevices"))], 5.0)?;
    let want = udid.replace('-', "").to_lowercase();
    for d in res
        .get("DeviceList")
        .and_then(Json::as_list)
        .into_iter()
        .flatten()
    {
        let serial = d
            .get("Properties")
            .and_then(|p| p.get("SerialNumber"))
            .map(Json::py_str)
            .unwrap_or_default();
        if serial.replace('-', "").to_lowercase() == want {
            return Ok(d.get("DeviceID").cloned());
        }
    }
    Ok(None)
}

/// 기기 안 `127.0.0.1:<port>`로 가는 연결 (`usbmux_connect`).
pub fn usbmux_connect(
    udid: &str,
    port: u16,
    timeout: f64,
) -> std::result::Result<std::os::unix::net::UnixStream, ServeError> {
    let Some(device_id) = usbmux_device_id(udid)? else {
        return Err(ServeError::Connection(
            "usbmuxd에 기기가 없음 (USB로 연결하고 잠금을 풀어 주세요)".into(),
        ));
    };
    let big_endian_port = u16::from_le_bytes(port.to_be_bytes());
    let (sock, res) = usbmux_call(
        &[
            ("MessageType", Json::str("Connect")),
            ("DeviceID", device_id),
            ("PortNumber", Json::int(big_endian_port as i64)),
        ],
        5.0,
    )?;
    let number = res.get("Number").cloned().unwrap_or(Json::Null);
    if number != Json::int(0) {
        return Err(ServeError::Connection(format!(
            "기기 포트 {port}에 연결 거부 (usbmuxd {})",
            number.py_str()
        )));
    }
    let t = Some(Duration::from_secs_f64(timeout.max(0.001)));
    let _ = sock.set_read_timeout(t);
    let _ = sock.set_write_timeout(t);
    Ok(sock)
}

/// CoreDevice 터널의 기기 쪽 IPv6 주소 (`device_tunnel_address`, Wi-Fi 실기기). 없으면 `None`이에요.
pub fn device_tunnel_address(udid: &str) -> Option<String> {
    let out = base::mkstemp(".json").ok()?;
    let result = (|| {
        sh(&[
            "xcrun",
            "devicectl",
            "list",
            "devices",
            "--json-output",
            &out.display().to_string(),
        ])
        .ok()?;
        let data = Json::loads(&std::fs::read_to_string(&out).ok()?)?;
        for d in data
            .get("result")
            .and_then(|r| r.get("devices"))
            .and_then(Json::as_list)
            .into_iter()
            .flatten()
        {
            let hw = d.get("hardwareProperties").and_then(|h| h.get_str("udid"));
            if hw == Some(udid) || d.get_str("identifier") == Some(udid) {
                let c = d.get("connectionProperties")?;
                if c.get_str("tunnelState") == Some("connected") && c.get_truthy("tunnelIPAddress")
                {
                    return c.get("tunnelIPAddress").map(Json::py_str);
                }
            }
        }
        None
    })();
    let _ = std::fs::remove_file(&out);
    result
}

/// 최소 HTTP/1.1 POST 한 번 (D-34). 응답 `(상태 코드, 본문)`.
fn http_post<S: Read + Write>(
    stream: &mut S,
    host: &str,
    port: i64,
    path: &str,
    token: &str,
    body: &[u8],
) -> std::result::Result<(u16, Vec<u8>), ServeError> {
    let host_header = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_header}\r\nAccept-Encoding: identity\r\nContent-Length: {}\r\nX-Qakit-Token: {token}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).map_err(io_serve)?;
    stream.write_all(body).map_err(io_serve)?;
    stream.flush().map_err(io_serve)?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 65536];
    let mut header_end = None;
    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    let mut status = 0u16;
    loop {
        if let Some(end) = header_end {
            let body_len = raw.len() - end;
            if content_length.is_some_and(|n| body_len >= n) {
                break;
            }
            if chunked && raw[end..].windows(5).any(|w| w == b"0\r\n\r\n") {
                break;
            }
        }
        let n = match stream.read(&mut buf) {
            Ok(n) => n,
            Err(e) => return Err(io_serve(e)),
        };
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if header_end.is_none() {
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                let headers = String::from_utf8_lossy(&raw[..pos]).into_owned();
                let mut lines = headers.split("\r\n");
                let first = lines.next().unwrap_or_default();
                status = first
                    .split_whitespace()
                    .nth(1)
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| ServeError::Connection("BadStatusLine".into()))?;
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        let k = k.trim().to_lowercase();
                        if k == "content-length" {
                            content_length = v.trim().parse().ok();
                        } else if k == "transfer-encoding" && v.to_lowercase().contains("chunked") {
                            chunked = true;
                        }
                    }
                }
            }
        }
    }
    let Some(end) = header_end else {
        return Err(ServeError::Connection("RemoteDisconnected".into()));
    };
    let mut body = raw[end..].to_vec();
    if chunked {
        let mut out = Vec::new();
        let mut rest = &body[..];
        while let Some(pos) = rest.windows(2).position(|w| w == b"\r\n") {
            let size_text = String::from_utf8_lossy(&rest[..pos]).into_owned();
            let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("0").trim(), 16)
                .unwrap_or(0);
            rest = &rest[pos + 2..];
            if size == 0 || rest.len() < size {
                break;
            }
            out.extend_from_slice(&rest[..size]);
            rest = &rest[(size + 2).min(rest.len())..];
        }
        body = out;
    } else if let Some(n) = content_length {
        body.truncate(n);
    }
    Ok((status, body))
}

/// 상주 실행기에 요청해요 (`serve_request`). 응답 JSON이에요.
/// 시뮬레이터는 Mac의 127.0.0.1, USB 실기기(`usbmux`)는 usbmuxd로 기기 안 127.0.0.1,
/// Wi-Fi 실기기(`host`)는 CoreDevice 터널의 기기 주소로 붙어요.
pub fn serve_request(
    st: &Json,
    path: &str,
    body: Option<&Json>,
    timeout: f64,
) -> std::result::Result<Json, ServeError> {
    let data = body
        .cloned()
        .unwrap_or_else(Json::dict)
        .dumps(None)
        .into_bytes();
    let port = st
        .get("port")
        .and_then(Json::as_f64)
        .map(|p| p as i64)
        .unwrap_or(0);
    let token = st.get("token").map(Json::py_str).unwrap_or_default();
    let host = st
        .get("host")
        .filter(|h| h.truthy())
        .map(Json::py_str)
        .unwrap_or_else(|| "127.0.0.1".into());
    let t = Duration::from_secs_f64(timeout.max(0.001));
    let (status, raw) = if let Some(udid) = st.get("usbmux").filter(|u| u.truthy()) {
        let mut sock = usbmux_connect(&udid.py_str(), port as u16, timeout)?;
        http_post(&mut sock, &host, port, path, &token, &data)?
    } else {
        use std::net::ToSocketAddrs;
        let addrs: Vec<std::net::SocketAddr> = (host.as_str(), port as u16)
            .to_socket_addrs()
            .map_err(|e| ServeError::Connection(e.to_string()))?
            .collect();
        let mut last = ServeError::Connection("연결할 주소가 없음".into());
        let mut stream = None;
        for addr in addrs {
            match std::net::TcpStream::connect_timeout(&addr, t) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last = io_serve(e),
            }
        }
        let mut stream = stream.ok_or(last)?;
        let _ = stream.set_read_timeout(Some(t));
        let _ = stream.set_write_timeout(Some(t));
        http_post(&mut stream, &host, port, path, &token, &data)?
    };
    let text = String::from_utf8_lossy(&raw);
    match Json::loads(&text) {
        Some(v) => Ok(android::android_convert_response(v)),
        None => Ok(Json::from_pairs([
            ("ok", Json::Bool(false)),
            ("message", Json::str(format!("HTTP {status}"))),
        ])),
    }
}

/// 떠 있는 실행기가 이 작업공간의 지금 빌드 앱용인가 (`serve_same_app`).
pub fn serve_same_app(ws: &Workspace, st: &Json) -> bool {
    let app = if ws.platform == "android" {
        ws.package.clone()
    } else {
        ws.bundle_id_str()
    };
    let bid = st.get("bundleId").filter(|b| b.truthy());
    bid.is_none() || app.is_empty() || bid.map(Json::py_str).as_deref() == Some(app.as_str())
}

pub fn serve_alive(st: &Json) -> bool {
    if !pid_alive(st.get("pid")) {
        return false;
    }
    matches!(serve_request(st, "/ping", None, 10.0), Ok(res) if res.get_truthy("ok"))
}

/// 좌표 터치를 상주 실행기(XCUITest)의 이벤트 합성으로 (`RunnerTouch`, `/touch`).
pub struct RunnerTouch {
    pub runner_hash: String,
    pub udid: String,
    hash: Option<String>,
    platform: String,
}

impl RunnerTouch {
    pub fn new(ws: &Workspace, udid: &str) -> Self {
        RunnerTouch {
            runner_hash: String::new(),
            udid: udid.to_string(),
            hash: None,
            platform: ws.platform.clone(),
        }
    }

    /// `(상주 실행기 상태, None)` 또는 `(None, 못 쓰는 이유)`.
    pub fn state(&mut self) -> (Option<Json>, Option<String>) {
        let st = (!self.udid.is_empty())
            .then(|| serve_load(&self.udid))
            .flatten();
        let Some(st) = st.filter(|s| pid_alive(s.get("pid"))) else {
            return (None, Some("상주 실행기 없음".into()));
        };
        if self.hash.is_none() {
            self.hash = Some(if self.platform == "android" {
                android::android_runner_hash()
            } else {
                scenario_runner_source_hash()
            });
        }
        if st.get("runnerHash").map(Json::py_str) != self.hash {
            return (
                None,
                Some("상주 실행기가 옛 코드 (다음 qakit 명령 때 다시 띄움)".into()),
            );
        }
        (Some(st), None)
    }

    pub fn start(&mut self) -> Option<String> {
        self.state().1
    }

    /// simtouch 명령 한 줄 → `/touch` 요청 (`RunnerTouch.body`). 모르는 명령이면 `None`이에요.
    pub fn body(cmd: &str) -> Option<Json> {
        let parts = py::split_whitespace(cmd);
        let nums: Vec<f64> = parts
            .iter()
            .skip(1)
            .map(|v| py::parse_float(v))
            .collect::<Option<_>>()?;
        let f = Json::Float;
        match parts.first().copied() {
            Some("tap") if nums.len() >= 2 => Some(Json::from_pairs([
                ("action", Json::str("tap")),
                ("x", f(nums[0])),
                ("y", f(nums[1])),
                (
                    "ms",
                    if nums.len() > 2 {
                        f(nums[2])
                    } else {
                        Json::int(60)
                    },
                ),
            ])),
            Some("press") if nums.len() >= 3 => Some(Json::from_pairs([
                ("action", Json::str("press")),
                ("x", f(nums[0])),
                ("y", f(nums[1])),
                ("seconds", f(nums[2])),
            ])),
            Some("swipe") if nums.len() >= 5 => Some(Json::from_pairs([
                ("action", Json::str("swipe")),
                ("x", f(nums[0])),
                ("y", f(nums[1])),
                ("x2", f(nums[2])),
                ("y2", f(nums[3])),
                ("seconds", f(nums[4])),
            ])),
            _ => None,
        }
    }

    pub fn send(&mut self, cmd: &str, timeout: Option<f64>) -> (bool, String) {
        let Some(body) = Self::body(cmd) else {
            return (false, format!("이벤트 합성은 tap·press·swipe만: {cmd}"));
        };
        let (st, why) = self.state();
        if let Some(why) = why {
            return (false, why);
        }
        let started = Instant::now();
        match serve_request(&st.unwrap(), "/touch", Some(&body), timeout.unwrap_or(30.0)) {
            Ok(res) if res.get_truthy("ok") => (
                true,
                format!(
                    "ok {} {}",
                    body.get("action").map(Json::py_str).unwrap_or_default(),
                    started.elapsed().as_millis()
                ),
            ),
            Ok(res) => (
                false,
                res.get("message")
                    .filter(|m| m.truthy())
                    .map(Json::py_str)
                    .unwrap_or_else(|| "이벤트 합성 실패".into()),
            ),
            Err(e) => (
                false,
                format!("상주 실행기 연결 실패: {}", serve_error_text(&e)),
            ),
        }
    }
}

/// 파이썬 예외 글자: `ServeTimeout(path)`는 경로, 연결 실패는 그 문구예요.
fn serve_error_text(e: &ServeError) -> String {
    match e {
        ServeError::Timeout => "/touch".into(),
        ServeError::Connection(m) => m.clone(),
    }
}

/// 이 부팅에서 HID 터치(simtouch)가 먹히는지 (`landing` 로그로 한 번 정해요).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hid {
    Unknown,
    Works,
    Ignored,
}

/// HID로 누른 뒤 전달 줄을 기다리는 시간. 보통 수 ms 안에 오고, 부하가 크면 1~2초까지 늦어요(tapflow 측정).
/// 이 안에 안 오면 이 부팅은 HID가 무시된다고 보고 이벤트 합성으로 다시 눌러요 — 너무 짧으면 두 번 누를 수 있어요.
const LANDING_WAIT: Duration = Duration::from_millis(1500);
/// 터치를 보낸 뒤 앱에 닿았는지 더 기다리는 시간 (닿았으면 줄이 이미 와 있어 기다리지 않아요).
const CONFIRM_WAIT: Duration = Duration::from_millis(500);

/// 좌표 터치 고르기 (`DirectTouch`).
///
/// - 이 부팅에서 HID가 먹히면(로그로 확인) simtouch HID: 한 번에 약 90ms.
/// - 모르거나 무시되면 상주 실행기가 같은 코드로 떠 있을 때 이벤트 합성(약 350ms), 아니면 simtouch.
/// - 처음 한 번은 HID로 눌러 보고 전달 줄이 안 오면 "무시됨"으로 적고 이벤트 합성으로 다시 눌러요.
pub struct DirectTouch {
    pub udid: String,
    pub runner: RunnerTouch,
    pub sim: Option<build::TouchHelper>,
    pub mode: Option<String>,
    pub hid: Hid,
    /// 마지막 터치가 앱(UIKit 프로세스)에 닿았는지 — 기기 로그로 확인할 수 있을 때만 `Some` (HID · 이벤트 합성 모두).
    pub landed: Option<bool>,
    /// 로그로 HID를 확인할지 (앱 · MCP처럼 오래 도는 쪽만 — 줄기가 준비되는 데 1~2초 걸려요).
    watch: bool,
    landing: Option<Arc<crate::landing::Landing>>,
}

impl DirectTouch {
    pub fn new(ws: &Workspace, udid: &str) -> Self {
        DirectTouch {
            udid: udid.to_string(),
            runner: RunnerTouch::new(ws, udid),
            sim: None,
            mode: None,
            hid: Hid::Unknown,
            landed: None,
            watch: false,
            landing: None,
        }
    }

    /// 오래 도는 쪽(앱 · MCP): 터치 전달 로그를 지켜보며 HID를 먼저 써요 (`QAKIT_HID=off`면 예전처럼).
    pub fn watching(mut self) -> Self {
        self.watch = crate::landing::hid_policy() != crate::landing::HidPolicy::Off;
        self
    }

    pub fn start(&mut self) -> Option<String> {
        if self.watch {
            self.landing();
        }
        // 상주 실행기를 쓸 수 있으면(이유 없음) 그것으로 끝이에요.
        self.runner.start()?;
        let udid = self.udid.clone();
        self.sim
            .get_or_insert_with(|| build::TouchHelper::new(&udid))
            .start()
    }

    /// 기기의 전달 로그 줄기 (끝났으면 다시 띄우고, HID 판정도 처음부터).
    fn landing(&mut self) -> Option<Arc<crate::landing::Landing>> {
        if !self.watch {
            return None;
        }
        if self.landing.as_ref().is_none_or(|l| l.dead()) {
            if self.landing.is_some() {
                // 기기가 다시 켜졌을 수 있어요 → 다시 판정.
                self.hid = Hid::Unknown;
            }
            self.landing = Some(crate::landing::for_device(&self.udid));
        }
        self.landing.clone()
    }

    /// 지금 HID를 먼저 쓸지.
    pub fn hid_first(&mut self) -> bool {
        if crate::landing::hid_policy() == crate::landing::HidPolicy::On {
            return true;
        }
        let ready = self.landing().is_some_and(|l| l.ready());
        match self.hid {
            Hid::Works => true,
            Hid::Ignored => false,
            Hid::Unknown => ready,
        }
    }

    /// HID 판정을 기다릴 줄기 (모를 때만).
    fn checking(&mut self) -> Option<Arc<crate::landing::Landing>> {
        if self.hid != Hid::Unknown {
            return None;
        }
        self.landing().filter(|l| l.ready())
    }

    /// simtouch 하나 (띄우지 않았으면 띄워요).
    pub fn sim(&mut self) -> &mut build::TouchHelper {
        let udid = self.udid.clone();
        self.sim
            .get_or_insert_with(|| build::TouchHelper::new(&udid))
    }

    /// 한 번에 보내는 터치 (탭 · 길게 · 끌기). 기기 로그를 볼 수 있으면 앱에 닿았는지 [`DirectTouch::landed`]에 적어요.
    pub fn send(&mut self, cmd: &str, timeout: Option<f64>) -> (bool, String) {
        self.landed = None;
        let watch = self.landing().filter(|l| l.ready());
        let mark = watch.as_ref().map(|l| l.mark());
        let (good, line) = self.send_once(cmd, timeout);
        if good {
            if let (Some(l), Some(m)) = (watch, mark) {
                // 누르는 동안 이미 전달 줄이 와 있어서 닿았으면 바로 끝나요. 안 닿았을 때만 조금 기다려요.
                self.landed = Some(l.landed_since(m, CONFIRM_WAIT));
            }
        }
        (good, line)
    }

    fn send_once(&mut self, cmd: &str, timeout: Option<f64>) -> (bool, String) {
        if self.hid_first() {
            let check = self.checking();
            let mark = check.as_ref().map(|l| l.mark());
            let (good, line) = self.sim().send(cmd, timeout);
            if good {
                if let (Some(l), Some(m)) = (check, mark) {
                    if l.landed_since(m, LANDING_WAIT) {
                        self.hid = Hid::Works;
                    } else {
                        // 전달 줄이 없음 = 어떤 UIKit 프로세스도 받지 않았어요 → 다시 눌러도 두 번이 되지 않아요.
                        self.hid = Hid::Ignored;
                        return self.send_fallback(cmd, timeout);
                    }
                }
                self.mode = self.sim.as_ref().and_then(|s| s.mode.clone());
                return (good, line);
            }
            if !line.starts_with("err") {
                // 도우미를 띄우지 못함 → 이벤트 합성으로.
                return self.send_fallback(cmd, timeout);
            }
            self.mode = self.sim.as_ref().and_then(|s| s.mode.clone());
            return (good, line);
        }
        self.send_fallback(cmd, timeout)
    }

    /// 예전 순서: 상주 실행기 이벤트 합성 → simtouch.
    fn send_fallback(&mut self, cmd: &str, timeout: Option<f64>) -> (bool, String) {
        if self.runner.start().is_none() && RunnerTouch::body(cmd).is_some() {
            let (good, line) = self.runner.send(cmd, timeout);
            if good || !line.starts_with("상주 실행기 연결 실패") {
                self.mode = Some("synth".into());
                return (good, line);
            }
        }
        let sim = self.sim();
        let (good, line) = sim.send(cmd, timeout);
        self.mode = sim.mode.clone();
        (good, line)
    }

    /// 손 조작 줄기를 HID로 시작해요 (누름). HID를 쓸 수 없으면 `false` → 뗄 때 [`DirectTouch::send`]로 한 번에 보내요.
    /// 돌려받은 표시(`mark`)는 [`DirectTouch::stream_end`]에 넘겨요.
    pub fn stream_begin(&mut self, x: f64, y: f64) -> Option<Option<u64>> {
        if !self.hid_first() {
            return None;
        }
        let mark = self.checking().map(|l| l.mark());
        if self.sim().start().is_some() {
            return None;
        }
        self.sim()
            .send_silent(&format!("sdown {x:.4} {y:.4}"))
            .then_some(mark)
    }

    pub fn stream_move(&mut self, x: f64, y: f64) {
        self.sim().send_silent(&format!("smove {x:.4} {y:.4}"));
    }

    /// 뗌. HID가 먹혔으면 `true`. 이번이 HID 판정이었고 전달 줄이 없었으면 `false`(무시됨으로 적음) → 부른 쪽이 다시 보내요.
    pub fn stream_end(&mut self, x: f64, y: f64, mark: Option<u64>) -> bool {
        self.landed = None;
        let sent = self.sim().send_silent(&format!("sup {x:.4} {y:.4}"));
        if let (Some(m), Some(l)) = (mark, self.landing.clone()) {
            if l.landed_since(m, LANDING_WAIT) {
                self.hid = Hid::Works;
            } else {
                self.hid = Hid::Ignored;
                return false;
            }
        }
        self.mode = self.sim.as_ref().and_then(|s| s.mode.clone());
        sent
    }

    pub fn tap(&mut self, x: f64, y: f64, hold_ms: u64) -> (bool, String) {
        self.send(&format!("tap {x:.4} {y:.4} {hold_ms}"), None)
    }

    pub fn stop(&mut self) {
        if let Some(sim) = self.sim.as_mut() {
            sim.stop();
        }
    }
}

/// 상주 실행기를 멈춰요 (`serve_stop`). 없으면 아무것도 안 해요. `force`: 정상 종료를 기다리지 않고 바로 끝내요.
pub fn serve_stop(udid: &str, reason: Option<&str>, quiet: bool, force: bool) -> bool {
    let Some(st) = serve_load(udid) else {
        return false;
    };
    let pid = st.get("pid");
    if pid_alive(pid) {
        if let Some(reason) = reason.filter(|_| !quiet) {
            info(&format!(
                "상주 실행기를 멈춥니다 ({reason}와 같은 기기를 쓰므로)"
            ));
        }
        if !force {
            let _ = serve_request(&st, "/stop", None, 10.0);
        }
        for _ in 0..(if force { 0 } else { 30 }) {
            if !pid_alive(pid) {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        if pid_alive(pid) {
            if let Some(p) = pid.and_then(Json::as_f64) {
                killpg(p as u32);
            }
        }
    }
    if st.get_str("platform") == Some("android") {
        android::android_runner_kill(udid);
    }
    let _ = std::fs::remove_file(serve_state_file(udid));
    true
}

/// `ps -Ao pid=,pgid=,command=` 출력에서 이 시뮬레이터에 떠 있는 상주 실행기(`xcodebuild … test_serve`)의 프로세스 그룹.
/// HOME이 다른 qakit(앱 · 다른 터미널)이 띄웠거나 상태 파일을 잃은 실행기도 잡혀요.
pub fn runner_groups(ps: &str, udid: &str) -> Vec<u32> {
    let dest = format!("id={udid}");
    let mut out: Vec<u32> = ps
        .lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let (_pid, pgid) = (it.next()?, it.next()?.parse::<u32>().ok()?);
            let words: Vec<&str> = it.collect();
            let is_runner = words.first()?.ends_with("xcodebuild")
                && words.contains(&"test-without-building")
                && words.contains(&dest.as_str())
                && words.iter().any(|w| w.ends_with("/test_serve"));
            (is_runner && pgid > 1).then_some(pgid)
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// 새 상주 실행기를 띄우기 전에 같은 시뮬레이터의 다른 실행기를 멈춰요. 한 시뮬레이터에 XCUITest 실행기가 둘이면
/// 서로의 탭 · 화면 읽기에 끼어들어 느려지고, 다른 쪽 화면에선 엉뚱한 곳을 누르는 것처럼 보여요.
fn stop_other_runners(udid: &str) {
    let ps = Command::new("ps")
        .args(["-Ao", "pid=,pgid=,command="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let groups = runner_groups(&ps, udid);
    if groups.is_empty() {
        return;
    }
    info("같은 시뮬레이터에 다른 상주 실행기가 떠 있어 멈춥니다 (둘이면 서로 끼어들어 느려져요)");
    for &g in &groups {
        killpg(g);
    }
    let gone = |g: u32| unsafe { libc::killpg(g as i32, 0) } != 0;
    for _ in 0..30 {
        if groups.iter().all(|&g| gone(g)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for &g in &groups {
        // SAFETY: 위에서 찾은 실행기 프로세스 그룹이에요 (SIGTERM에 3초 안에 안 끝남).
        unsafe {
            libc::killpg(g as i32, libc::SIGKILL);
        }
    }
}

/// `test_serve`를 뒤에서 띄우고 포트 · 토큰을 받을 때까지 기다려요 (`serve_start`).
pub fn serve_start(ws: &mut Workspace, udid: &str, idle: i64, launch: bool) -> Result<Json> {
    if ws.platform == "android" {
        return android::android_serve_start(ws, udid, idle, launch);
    }
    let dir = serve_dir();
    base::mkdirs(&dir)?;
    build::ensure_autoid(ws)?;
    let token = new_token();
    let mut extra: Vec<(String, String)> = vec![
        ("SERVE_TOKEN".into(), token.clone()),
        ("SERVE_IDLE".into(), idle.to_string()),
        ("SERVE_LAUNCH".into(), if launch { "1" } else { "0" }.into()),
    ];
    let ready_file = dir.join(format!("{udid}.runner.json"));
    let _ = std::fs::remove_file(&ready_file);
    let mut transport: Vec<(&str, Json)> = Vec::new();
    let mut device_port = None;
    let xctestrun;
    if let Some(dev) = ws.device.clone() {
        if !device::device_app_installed(ws)? {
            return Err(Fail::new(format!(
                "{}에 {}가 설치되어 있지 않습니다.",
                dev.name,
                ws.bundle_id_str()
            ))
            .hint("qakit build-app --device ..."));
        }
        xctestrun = ensure_device_runner(&device::device_team(ws)?)?;
        let port = 20000 + (random_u16() as i64) % 20000;
        device_port = Some(port);
        extra.push(("SERVE_PORT".into(), port.to_string()));
        if matches!(usbmux_device_id(udid), Ok(Some(_))) {
            transport.push(("usbmux", Json::str(udid)));
        } else {
            let Some(tunnel) = device_tunnel_address(udid) else {
                return Err(Fail::new(format!(
                    "{}에 연결할 길이 없습니다 (USB 아님, CoreDevice 터널 없음).",
                    dev.name
                ))
                .hint("USB로 연결하거나, 같은 Wi-Fi에서 잠금을 풀고 다시 실행하세요"));
            };
            extra.push(("SERVE_HOST".into(), tunnel.clone()));
            info(&format!("Wi-Fi 연결: CoreDevice 터널 {tunnel}"));
            transport.push(("host", Json::str(tunnel)));
        }
    } else {
        if !device::app_installed(udid, &ws.bundle_id_str(), None)? {
            return Err(Fail::new(format!(
                "시뮬레이터에 {}가 설치되어 있지 않습니다.",
                ws.bundle_id_str()
            ))
            .hint("qakit build-app"));
        }
        xctestrun = ensure_scenario_runner(udid)?;
        stop_other_runners(udid);
        extra.push(("SERVE_STATE".into(), ready_file.display().to_string()));
        if let Some(prefs) = app_prefs_path(udid, &ws.bundle_id_str()) {
            extra.push(("APP_PREFS".into(), prefs));
        }
    }
    let xcresult = dir.join(format!("{udid}.xcresult"));
    let _ = std::fs::remove_dir_all(&xcresult);
    let log = dir.join(format!("{udid}.log"));
    let (xr, dest, res) = (
        xctestrun.display().to_string(),
        format!("id={udid}"),
        xcresult.display().to_string(),
    );
    let cmd = [
        "xcodebuild",
        "test-without-building",
        "-xctestrun",
        &xr,
        "-destination",
        &dest,
        "-resultBundlePath",
        &res,
        "-only-testing",
        "ScenarioTests/ScenarioTests/test_serve",
    ];
    info("상주 실행기 시작 중 (앱 실행 포함 1분 안팎)...");
    let started_at = Instant::now();
    let env = build::test_env(ws, &extra);
    let mut child = spawn_session(&cmd, Some(&env), &log)?;
    let wait = if ws.device.is_some() { 240 } else { 180 };
    let deadline = Instant::now() + Duration::from_secs(wait);
    let probe = device_port.map(|port| {
        let mut p = Json::Dict(
            transport
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        );
        p.set("port", Json::int(port));
        p.set("token", Json::str(&token));
        p
    });
    loop {
        if Instant::now() >= deadline {
            killpg(child.id());
            return Err(
                Fail::new(format!("상주 실행기가 {wait}초 안에 준비되지 않았습니다."))
                    .hint(format!("로그: {}", log.display())),
            );
        }
        if let Some(probe) = &probe {
            if matches!(serve_request(probe, "/ping", None, 5.0), Ok(r) if r.get_truthy("ok")) {
                let ready = Json::from_pairs([
                    ("port", probe.get("port").cloned().unwrap_or(Json::Null)),
                    ("token", Json::str(&token)),
                ]);
                base::write_file(&ready_file, ready.dumps(None))?;
                break;
            }
        } else if std::fs::metadata(&ready_file).is_ok_and(|m| m.len() > 0) {
            break;
        }
        if let Ok(Some(_)) = child.try_wait() {
            let text = py::read_text_lossy(&log).unwrap_or_default();
            let lines = py::splitlines(&text);
            let kept = dir.join(format!("{udid}.failed.log"));
            let _ = std::fs::copy(&log, &kept);
            let key: Vec<&str> = lines
                .iter()
                .copied()
                .filter(|l| {
                    let low = l.to_lowercase();
                    l.contains("[qakit-serve]") || low.contains("error") || low.contains("failed")
                })
                .collect();
            let key = &key[key.len().saturating_sub(10)..];
            let tail_lines = &lines[lines.len().saturating_sub(10)..];
            let tail = build::unique(key.iter().chain(tail_lines.iter())).join("\n   ");
            return Err(Fail::new(
                "상주 실행기가 시작되지 않았습니다. 다시 실행하면 새로 띄웁니다.",
            )
            .hint(format!("{tail}\n   전체 로그: {}", kept.display())));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let runner = Json::loads(&std::fs::read_to_string(&ready_file).map_err(io)?)
        .ok_or_else(|| Fail::new("상주 실행기 상태 파일을 읽지 못했습니다"))?;
    let mut st = Json::from_pairs([
        ("udid", Json::str(udid)),
        ("pid", Json::int(child.id() as i64)),
        ("port", runner.get("port").cloned().unwrap_or(Json::Null)),
        ("token", runner.get("token").cloned().unwrap_or(Json::Null)),
        ("workspace", Json::str(ws.root.display().to_string())),
        ("bundleId", Json::from_yaml(&ws.bundle_id)),
        ("runnerHash", Json::str(scenario_runner_source_hash())),
        ("attachOnly", Json::Bool(!launch)),
        ("started", Json::str(base::iso_now())),
        ("log", Json::str(log.display().to_string())),
    ]);
    for (k, v) in transport {
        st.set(k, v);
    }
    base::write_file(&serve_state_file(udid), st.dumps(Some(2)))?;
    // 상주 실행기는 qakit이 끝나도 남아요(새 세션). 프로세스 핸들만 놓아요.
    std::mem::forget(child.stdout.take());
    drop(child);
    ok(&format!(
        "상주 실행기 준비됨 (포트 {}, {:.0}초)",
        st.get("port").map(Json::py_str).unwrap_or_default(),
        started_at.elapsed().as_secs_f64()
    ));
    Ok(st)
}

/// 이 작업공간용 상주 실행기가 지금 바로 쓸 수 있게 떠 있는가 (`serve_ready_for`).
pub fn serve_ready_for(ws: &Workspace, udid: &str) -> bool {
    let Some(st) = serve_load(udid) else {
        return false;
    };
    st.get_str("workspace") == Some(&ws.root.display().to_string())
        && serve_same_app(ws, &st)
        && st.get("runnerHash").map(Json::py_str) == Some(runner_source_hash(ws))
        && serve_alive(&st)
}

/// 상주 실행기로 돈 run의 요약 (xcresult 대신).
pub const SERVE_SUMMARY: &str = "summary.txt";

/// 상주 실행기 응답의 파일을 xcodebuild 경로와 같은 곳에 써요 (`save_serve_files`).
pub fn save_serve_files(
    ws: &Workspace,
    res: &Json,
    run_dir: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    let mask = base::masker(&ws.secrets());
    let mut written = Vec::new();
    let Some(Json::Dict(files)) = res.get("files") else {
        return Ok(written);
    };
    for (rel, content) in files {
        let rel = if rel.ends_with(".txt") {
            rel.clone()
        } else {
            format!("{rel}.txt")
        };
        let p = Path::new(&rel);
        if p.is_absolute() || p.components().any(|c| c.as_os_str() == "..") {
            continue;
        }
        let mut targets = vec![ws.results_dir.join(&rel)];
        if let Some(rd) = run_dir {
            targets.push(rd.join(&rel));
        }
        for target in targets {
            base::mkdirs(target.parent().unwrap())?;
            base::write_file(&target, mask(&content.py_str()))?;
        }
        written.push(ws.results_dir.join(&rel));
    }
    Ok(written)
}

fn num(v: Option<&Json>) -> f64 {
    v.and_then(Json::as_f64).unwrap_or(0.0)
}

fn trunc_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// 실행기 안 시간 나누기 (`timing_summary`) → `(머리줄, 오래 걸린 단계, 전체)`.
pub fn timing_summary(timings: Option<&Json>) -> (String, Vec<String>, Vec<String>) {
    let rows: Vec<&Json> = timings
        .and_then(Json::as_list)
        .into_iter()
        .flatten()
        .filter(|r| r.truthy())
        .collect();
    let kind = |r: &Json| r.get_str("kind").map(String::from);
    let launch: f64 = rows
        .iter()
        .filter(|r| kind(r).as_deref() == Some("launch"))
        .map(|r| num(r.get("seconds")))
        .sum();
    let steps: f64 = rows
        .iter()
        .filter(|r| kind(r).as_deref() != Some("launch") && r.get("depth") == Some(&Json::int(0)))
        .map(|r| num(r.get("seconds")))
        .sum();
    let interrupts: f64 = rows
        .iter()
        .filter(|r| kind(r).as_deref() == Some("step"))
        .map(|r| num(r.get("interrupts")))
        .sum();
    let head = format!(
        "앱 실행 {launch:.1}초 · 단계 {steps:.1}초 (그중 끼어드는 화면 확인 {interrupts:.1}초)"
    );
    let mut slow: Vec<&&Json> = rows
        .iter()
        .filter(|r| kind(r).as_deref() == Some("step"))
        .collect();
    slow.sort_by(|a, b| num(b.get("seconds")).total_cmp(&num(a.get("seconds"))));
    let lines = slow
        .iter()
        .take(5)
        .map(|r| {
            format!(
                "  {:5.1}초  {}",
                num(r.get("seconds")),
                trunc_chars(&r.get("name").map(Json::py_str).unwrap_or_default(), 90)
            )
        })
        .collect();
    let detail = rows
        .iter()
        .map(|r| {
            let depth = r.get("depth").and_then(Json::as_f64).unwrap_or(0.0) as usize;
            let mut line = format!(
                "  {}{:5.1}초  {}",
                "  ".repeat(depth),
                num(r.get("seconds")),
                trunc_chars(&r.get("name").map(Json::py_str).unwrap_or_default(), 90)
            );
            if r.get_truthy("interrupts") {
                line.push_str(&format!(
                    "  (끼어드는 화면 {:.1}초)",
                    num(r.get("interrupts"))
                ));
            }
            line
        })
        .collect();
    (head, lines, detail)
}

static LAST_FAILURE: Mutex<Option<(String, String, String)>> = Mutex::new(None);

/// 마지막 실패의 (원인, 마지막 단계)와 원인 문구 (`LAST_FAILURE`).
pub fn set_last_failure(cause: &str, last_step: &str, message: &str) {
    *LAST_FAILURE.lock().unwrap() = Some((cause.into(), last_step.into(), message.into()));
}

fn take_last_failure() -> Option<(String, String, String)> {
    LAST_FAILURE.lock().unwrap().clone()
}

fn clear_last_failure() {
    *LAST_FAILURE.lock().unwrap() = None;
}

/// `qakit run`을 상주 실행기로 (`run_via_serve`). 결과 폴더 · latest · 실행 기록 · 실패 요약은 xcodebuild 경로와 같은 모양이에요.
pub fn run_via_serve(
    ws: &mut Workspace,
    udid: &str,
    scenario_json: &Path,
    path: &Path,
    scenario: &Json,
    timeout: i64,
) -> Result<()> {
    let mask = base::masker(&ws.secrets());
    let name = path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .replace(".qa.yml", "");
    let st = serve_ensure(ws, udid)?;
    let rd = build::new_run_dir(ws, "run", Some(&name))?;
    info("상주 실행기로 실행 (xcodebuild 준비 생략)");
    let mut video = RunVideo::new(
        ws,
        if ws.device.is_some() {
            None
        } else {
            Some(udid)
        },
    );
    let log_since = if ws.platform == "android" {
        android::android_device_time(udid)?
    } else {
        None
    };
    let started = Instant::now();
    let body = Json::loads(&py::read_text(scenario_json).map_err(io)?).unwrap_or(Json::Null);
    let res = match serve_request(&st, "/run", Some(&body), timeout as f64) {
        Ok(r) => r,
        Err(ServeError::Timeout) => {
            serve_stop(udid, None, true, true);
            Json::from_pairs([
                ("ok", Json::Bool(false)),
                ("env", Json::Bool(true)),
                (
                    "message",
                    Json::str(format!(
                        "{timeout}초 안에 끝나지 않아 상주 실행기를 멈춤 (다음 실행 때 다시 띄움)"
                    )),
                ),
            ])
        }
        Err(ServeError::Connection(e)) => {
            serve_stop(udid, None, true, true);
            Json::from_pairs([
                ("ok", Json::Bool(false)),
                ("env", Json::Bool(true)),
                ("message", Json::str(format!("상주 실행기 연결 실패: {e}"))),
            ])
        }
    };
    let seconds = build::py_round(started.elapsed().as_secs_f64(), 1);
    let success = res.get_truthy("ok");
    let video_path = video.finish(success, Some(&rd));
    save_serve_files(ws, &res, Some(&rd))?;
    let logs = log_since
        .as_deref()
        .and_then(|since| android::android_collect_run_logs(ws, udid, Some(since), &rd, &mask));
    let crashed = logs
        .as_ref()
        .is_some_and(|l| !l.rep.crashes.is_empty() || !l.rep.anrs.is_empty());

    let mut log = vec![format!(
        "[qakit-note] 시나리오: {}",
        scenario
            .get("name")
            .map(Json::py_str)
            .unwrap_or_else(|| "None".into())
    )];
    for n in res
        .get("notes")
        .and_then(Json::as_list)
        .into_iter()
        .flatten()
    {
        log.push(format!("[qakit-note] {}", n.py_str()));
    }
    for line in &log[1..] {
        println!("  {}", mask(line));
    }
    let mut shot_path = None;
    if let Some(shot) = res.get("screenshot").filter(|s| s.truthy()) {
        let p = rd.join("failure.png");
        std::fs::write(&p, base64_decode(&shot.py_str())).map_err(io)?;
        shot_path = Some(p);
    }
    let dump = res.get("dump").filter(|d| d.truthy()).map(Json::py_str);
    if let Some(d) = &dump {
        base::write_file(&rd.join("failure-dump.txt"), mask(d))?;
    }
    let (head, slow, detail) = timing_summary(res.get("timings"));
    let message = res.get("message").map(Json::py_str).unwrap_or_default();
    let steps: Vec<String> = res
        .get("steps")
        .and_then(Json::as_list)
        .map(|l| l.iter().map(Json::py_str).collect())
        .unwrap_or_default();
    let mut out_log = log.clone();
    out_log.push(format!(
        "via: qakit serve · {}초 · {}",
        py::float_repr(seconds),
        if success { "통과" } else { "실패" }
    ));
    out_log.push(format!("message: {message}"));
    out_log.push("steps:".into());
    out_log.extend(steps.iter().map(|x| format!("  - {x}")));
    if !detail.is_empty() {
        out_log.push(format!("timing: {head}"));
        out_log.extend(detail.iter().cloned());
    }
    base::write_file(
        &rd.join("output.log"),
        format!("{}\n", mask(&out_log.join("\n"))),
    )?;
    if !detail.is_empty() && std::env::var("QAKIT_TIMING").is_ok_and(|v| !v.is_empty()) {
        eprintln!("  ⏱  {head}\n  오래 걸린 단계:\n{}", slow.join("\n"));
    }
    build::relink(&ws.results_dir.join("latest"), &rd);
    let latest_xcresult = ws.results_dir.join("latest.xcresult");
    if latest_xcresult.is_symlink() || latest_xcresult.exists() {
        let _ = std::fs::remove_file(&latest_xcresult);
    }
    let state = results::app_state(ws);
    let mut row = Json::from_pairs([
        ("at", Json::str(base::iso_now())),
        ("kind", Json::str("run")),
        ("test", Json::str(&name)),
        (
            "result",
            Json::str(if success { "Passed" } else { "Failed" }),
        ),
        ("seconds", Json::Float(seconds)),
        ("via", Json::str("serve")),
        ("dir", Json::opt_str(build::results_rel(ws, &rd))),
    ]);
    if !success && res.get_truthy("env") {
        row.set("failure", Json::str("env"));
    }
    if crashed {
        row.set("crash", Json::Bool(true));
    }
    row.set("app", build::history_app(&state));
    row.set("kit", Json::str(build::kit_version()));
    build::append_history(ws, &row)?;

    println!();
    if success {
        let mut text = format!(
            "── 결과: 통과 1 / 실패 0 / 전체 1 (상주 실행기, {}초)",
            py::float_repr(seconds)
        );
        if let Some(logs) = logs.as_ref().filter(|_| crashed) {
            let report = android::android_report_lines(
                &android::LogReport {
                    errors: Vec::new(),
                    ..logs.rep.clone()
                },
                "   ",
                0,
                logs.mapping.as_deref(),
            );
            text.push_str(&format!(
                "\n⚠️  통과했지만 실행 중 앱 크래시·ANR이 있었습니다\n{}",
                report.join("\n")
            ));
            println!("{}", mask(&text));
        }
        base::write_file(&rd.join(SERVE_SUMMARY), format!("{}\n", mask(&text)))?;
        ok(&format!(
            "통과 ({}초, 상주 실행기) — 결과: {}",
            py::float_repr(seconds),
            rd.display()
        ));
        return Ok(());
    }
    let mut out = vec![
        "── 결과: 통과 0 / 실패 1 / 전체 1".to_string(),
        format!("\n❌ {name}"),
        format!("   원인: {message}"),
    ];
    if crashed {
        out.push("   ↳ 실행 중 앱이 죽었습니다 (아래 크래시·ANR 참고)".into());
    }
    if let Some(logs) = &logs {
        out.extend(android::android_report_lines(
            &android::LogReport {
                errors: Vec::new(),
                ..logs.rep.clone()
            },
            "   ",
            8,
            logs.mapping.as_deref(),
        ));
    }
    if !steps.is_empty() {
        out.push("   마지막 단계:".into());
        out.extend(steps.iter().map(|x| format!("     - {x}")));
    }
    out.extend(results::suggestion_lines(&message, dump.as_deref()));
    if let Some(d) = &dump {
        let mut lines: Vec<String> = py::splitlines(d)
            .into_iter()
            .filter(|l| !l.starts_with('#') && (l.contains('#') || l.contains('"')))
            .map(|l| py::strip(l).to_string())
            .collect();
        if lines.len() > 60 {
            let skipped = lines.len() - 60;
            lines = std::iter::once(format!("...(앞 {skipped}줄 생략)"))
                .chain(lines[skipped..].iter().cloned())
                .collect();
        }
        out.push("   실패 시점 화면 구조 (ID/라벨 있는 요소):".into());
        out.extend(lines.iter().map(|l| format!("     {l}")));
    }
    if let Some(logs) = &logs {
        let mut rep = logs.rep.clone();
        rep.crashes.clear();
        rep.anrs.clear();
        rep.http.failed.clear();
        out.extend(android::android_report_lines(&rep, "   ", 8, None));
        out.push(format!(
            "   앱 로그: {} ({}줄){}",
            rd.join("logcat.txt").display(),
            logs.rep.lines,
            if logs.rep.http.logged() {
                ""
            } else {
                " — 네트워크 로그 없음 (OkHttp 로그는 보통 debug 빌드만)"
            }
        ));
    }
    if let Some(p) = &shot_path {
        out.push(format!("   스크린샷: {}", p.display()));
    }
    if let Some(v) = &video_path {
        out.push(format!(
            "   영상 (마지막 {}초): {}",
            RunVideo::KEEP_SECONDS,
            v.display()
        ));
    }
    let text = mask(&out.join("\n"));
    base::write_file(&rd.join(SERVE_SUMMARY), format!("{text}\n"))?;
    println!("{text}");
    set_last_failure(
        &message,
        steps.last().map(String::as_str).unwrap_or(""),
        &message,
    );
    let env = res.get_truthy("env");
    Err(Fail::new(format!(
        "실패{}",
        if env { " (실행 환경 문제)" } else { "" }
    ))
    .hint(format!("자세한 결과: {}", rd.display()))
    .code(if env { 2 } else { 1 }))
}

/// 표준 base64 풀기 (`base64.b64decode`).
pub fn base64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

/// 살아 있는 상주 실행기를 돌려줘요 (`serve_ensure`). 없거나 바뀌었으면 다시 띄워요.
pub fn serve_ensure(ws: &mut Workspace, udid: &str) -> Result<Json> {
    if let Some(st) = serve_load(udid) {
        let why = if st.get("runnerHash").map(Json::py_str) != Some(runner_source_hash(ws)) {
            Some("실행기 코드가 바뀜".to_string())
        } else if st.get_str("workspace") != Some(&ws.root.display().to_string()) {
            Some(format!(
                "다른 작업공간({})의 실행기",
                st.get("workspace")
                    .map(Json::py_str)
                    .unwrap_or_else(|| "None".into())
            ))
        } else if !serve_same_app(ws, &st) {
            Some(format!(
                "다른 빌드의 앱({})용 실행기",
                st.get("bundleId")
                    .map(Json::py_str)
                    .unwrap_or_else(|| "None".into())
            ))
        } else if !serve_alive(&st) {
            Some("응답 없음".to_string())
        } else {
            None
        };
        match why {
            None => {
                if st.get_str("platform") == Some("android") {
                    let secrets = Json::Dict(
                        ws.secrets()
                            .into_iter()
                            .map(|(k, v)| (k, Json::Str(v)))
                            .collect(),
                    );
                    let _ = serve_request(
                        &st,
                        "/config",
                        Some(&Json::from_pairs([("secrets", secrets)])),
                        10.0,
                    );
                }
                return Ok(st);
            }
            Some(why) => {
                info(&format!("상주 실행기를 다시 띄웁니다: {why}"));
                serve_stop(udid, None, true, false);
            }
        }
    }
    serve_start(ws, udid, 1800, true)
}

/// 시뮬레이터 안 앱의 UserDefaults 파일 (`app_prefs_path`).
pub fn app_prefs_path(udid: &str, bundle_id: &str) -> Option<String> {
    let r = sh(&[
        "xcrun",
        "simctl",
        "get_app_container",
        udid,
        bundle_id,
        "data",
    ])
    .ok()?;
    if r.code != 0 {
        return None;
    }
    Some(
        Path::new(py::strip(&r.stdout))
            .join("Library")
            .join("Preferences")
            .join(format!("{bundle_id}.plist"))
            .display()
            .to_string(),
    )
}

/// 범용 시나리오 실행기로 `test_<method>`를 돌려요 (`run_scenario_runner`).
#[allow(clippy::too_many_arguments)]
pub fn run_scenario_runner(
    ws: &mut Workspace,
    method: &str,
    extra_env: &[(String, String)],
    label: &str,
    quiet: bool,
    history_name: Option<&str>,
    run_dir: Option<&Path>,
    on_line: Option<OnLine>,
) -> Result<(bool, PathBuf, String)> {
    let _ = std::fs::create_dir(&ws.results_dir);
    build::ensure_autoid(ws)?;
    let mut extra: Vec<(String, String)> = extra_env.to_vec();
    let bid = ws.bundle_id_str();
    let udid;
    let xctestrun;
    if let Some(dev) = ws.device.clone() {
        udid = dev.udid.clone();
        if !device::device_app_installed(ws)? {
            return Err(
                Fail::new(format!("{}에 {bid}가 설치되어 있지 않습니다.", dev.name))
                    .hint("qakit build-app --device ..."),
            );
        }
        if method != "test_serve" {
            serve_stop(&udid, Some(&format!("qakit {label}")), false, false);
        }
        xctestrun = ensure_device_runner(&device::device_team(ws)?)?;
        if let Some(i) = extra
            .iter()
            .position(|(k, v)| k == "SCENARIO_JSON" && !v.is_empty())
        {
            let (_, path) = extra.remove(i);
            let bytes = std::fs::read(&path).map_err(io)?;
            extra.push(("SCENARIO_B64".into(), base64_encode(&bytes)));
        }
    } else {
        udid = device::ensure_booted(ws)?;
        if !device::app_installed(&udid, &bid, None)? {
            return Err(
                Fail::new(format!("시뮬레이터에 {bid}가 설치되어 있지 않습니다."))
                    .hint("qakit build-app"),
            );
        }
        if method != "test_serve" {
            serve_stop(&udid, Some(&format!("qakit {label}")), false, false);
        }
        xctestrun = ensure_scenario_runner(&udid)?;
        if let Some(prefs) = app_prefs_path(&udid, &bid) {
            extra.retain(|(k, _)| k != "APP_PREFS");
            extra.push(("APP_PREFS".into(), prefs));
        }
    }
    let rd = match run_dir {
        Some(rd) => rd.to_path_buf(),
        None => build::new_run_dir(ws, label, history_name)?,
    };
    let xcresult = rd.join("result.xcresult");
    let cmd: Vec<String> = vec![
        "xcodebuild".into(),
        "test-without-building".into(),
        "-xctestrun".into(),
        xctestrun.display().to_string(),
        "-destination".into(),
        format!("id={udid}"),
        "-resultBundlePath".into(),
        xcresult.display().to_string(),
        "-only-testing".into(),
        format!("ScenarioTests/ScenarioTests/{method}"),
    ];
    let result = build::execute_xctest(
        ws,
        &cmd,
        &extra,
        label,
        &xcresult,
        quiet,
        history_name,
        on_line,
    )?;
    if ws.device.is_some() && xcresult.exists() {
        device::extract_device_files(ws, &xcresult, &rd);
    }
    Ok(result)
}

/// 표준 base64 (`base64.b64encode`).
pub fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// ID에 영향을 주는 것들의 지문 (`id_sources_fingerprint`). 파일 내용은 읽지 않아요.
pub fn id_sources_fingerprint(ws: &Workspace) -> String {
    use std::os::unix::fs::MetadataExt;
    let mut h = Sha1::new();
    let root = results::real(&ws.root);
    let mut sources: Vec<String> = if ws.id_sources.is_empty() {
        vec![ws
            .app_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "None".into())]
    } else {
        ws.id_sources
            .iter()
            .map(|p| {
                p.as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "None".into())
            })
            .collect()
    };
    sources.extend(
        build::swiftui_sources(ws)
            .iter()
            .map(|p| p.display().to_string()),
    );
    sources.sort();
    sources.dedup();
    let source_paths: Vec<PathBuf> = sources.iter().map(PathBuf::from).collect();
    let mut files = gen_ids::iter_swift_files(&source_paths, &cwd());
    base::sort_paths(&mut files);
    files.dedup();
    let ns = |m: &std::fs::Metadata| m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128;
    for f in files {
        if results::real(&f).starts_with(&root) {
            continue;
        }
        let Ok(st) = std::fs::metadata(&f) else {
            continue;
        };
        h.update(format!("{}\0{}\0{}\n", f.display(), ns(&st), st.len()).as_bytes());
    }
    let tool = build::swiftui_ids_dir().join("Package.swift");
    if let Ok(st) = std::fs::metadata(&tool) {
        h.update(format!("{}\0{}\n", tool.display(), ns(&st)).as_bytes());
    }
    let mut swift: Vec<PathBuf> = base::rglob(&build::swiftui_ids_dir().join("Sources"))
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "swift"))
        .collect();
    base::sort_paths(&mut swift);
    for f in swift {
        if let Ok(st) = std::fs::metadata(&f) {
            h.update(format!("{}\0{}\n", f.display(), ns(&st)).as_bytes());
        }
    }
    h.update(format!("swiftui={}", ws.swiftui).as_bytes());
    h.hexdigest()
}

static KNOWN_IDS: Mutex<Option<HashMap<PathBuf, BTreeSet<String>>>> = Mutex::new(None);

/// 앱에 있는 ID 전체 (`known_ids`). 앱 소스 · 도구가 지난번과 같으면 저장해 둔 목록을 써요.
pub fn known_ids(ws: &Workspace) -> Result<BTreeSet<String>> {
    if let Some(hit) = KNOWN_IDS
        .lock()
        .unwrap()
        .get_or_insert_default()
        .get(&ws.root)
    {
        return Ok(hit.clone());
    }
    let ids = if ws.platform == "android" {
        android::android_seen_ids(ws)
    } else {
        let key = id_sources_fingerprint(ws);
        let cached = results::load_state(ws, "ids-check");
        match cached.filter(|c| c.get_str("key") == Some(key.as_str()) && ws.ids_file().exists()) {
            Some(c) => c
                .get("ids")
                .and_then(Json::as_list)
                .map(|l| l.iter().map(Json::py_str).collect())
                .unwrap_or_default(),
            None => {
                let (trees, _) = results::generate_ids(ws, true)?;
                let ids: Vec<String> = gen_ids::all_ids(&trees).into_iter().collect();
                results::save_state(
                    ws,
                    "ids-check",
                    &Json::from_pairs([("key", Json::str(&key)), ("ids", Json::strs(&ids))]),
                )?;
                ids.into_iter().collect()
            }
        }
    };
    KNOWN_IDS
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(ws.root.clone(), ids.clone());
    Ok(ids)
}

/// `qakit touch tap x y` (`cmd_touch`). 누른 뒤 화면이 바뀌었는지도 봐요.
pub fn cmd_touch(workspace: Option<&str>, action: &[String]) -> Result<()> {
    let mut ws = base::find_workspace(workspace)?;
    if ws.device.is_some() {
        return Err(Fail::new("직접 터치는 시뮬레이터만"));
    }
    let udid = device::ensure_booted(&mut ws)?;
    if ws.platform == "android" {
        return android_cmd_touch(&udid, action);
    }
    let mut helper = DirectTouch::new(&ws, &udid);
    let started = Instant::now();
    if let Some(why) = helper.start() {
        return Err(Fail::new(format!("터치 도우미를 띄우지 못함: {why}"))
            .hint("Xcode가 바뀌었으면 비공개 API가 달라졌을 수 있습니다 (docs/private-apis.md)"));
    }
    let ready = started.elapsed().as_secs_f64();
    let before = build::screen_jpeg(&udid, 300);
    let (good, line) = helper.send(&action.join(" "), None);
    helper.stop();
    let way = match helper.mode.as_deref() {
        Some("synth") => "상주 실행기 이벤트 합성".to_string(),
        Some("digitizer") => "simtouch".into(),
        Some("mouse") => "simtouch(마우스)".into(),
        Some(other) if !other.is_empty() => other.into(),
        _ => "?".into(),
    };
    let msg = format!("{line} · {way} · 준비 {ready:.1}초");
    if good {
        ok(&msg);
    } else {
        warn(&msg);
        return Err(Fail::exit(1));
    }
    std::thread::sleep(Duration::from_secs(1));
    let after = build::screen_jpeg(&udid, 300);
    if let (Some(b), Some(a)) = (&before, &after) {
        if build::screens_alike(b, a) {
            if helper.mode.as_deref() == Some("synth") {
                warn("1초 뒤에도 화면이 그대로입니다 — 누른 자리가 화면을 바꾸지 않는 곳일 수 있습니다 (이벤트 합성은 앱까지 전달됨)");
                return Ok(());
            }
            warn("1초 뒤에도 화면이 그대로입니다 — 터치가 무시됐을 수 있습니다 (누른 자리가 원래 화면을 바꾸지 않으면 괜찮음)");
            if serve_load(&udid).is_some_and(|st| serve_alive(&st)) {
                info("   → 상주 실행기가 응답 없이 멈춰 있을 때 무시된 적이 있습니다: qakit serve --stop 뒤 다시");
            }
            info("   → 부팅에 따라 시뮬레이터 안에서 이 터치 경로가 막힐 때가 있습니다 (Xcode 27, 같은 기기도 부팅마다 다름): qakit serve로 상주 실행기를 띄우면 이벤트 합성으로 누릅니다 (늘 먹힘). 또는 시뮬레이터를 껐다 켜기");
            info("   → 자세히: docs/private-apis.md '손가락처럼 누르기'");
        } else {
            ok("화면이 바뀜 — 터치가 먹혔습니다");
        }
    }
    Ok(())
}

/// 안드로이드 `qakit touch` (`android_cmd_touch`): adb input으로 바로 눌러요.
pub fn android_cmd_touch(serial: &str, action: &[String]) -> Result<()> {
    if action.first().map(String::as_str) == Some("ping") {
        ok("adb input — 준비 필요 없음");
        return Ok(());
    }
    let before = android::android_shot_jpeg(serial, 300);
    let (good, line) = android::AndroidTouch {
        serial: serial.to_string(),
    }
    .send(&action.join(" "))?;
    let msg = format!("{line} · adb input");
    if good {
        ok(&msg);
    } else {
        warn(&msg);
        return Err(Fail::exit(1));
    }
    std::thread::sleep(Duration::from_secs(1));
    let after = android::android_shot_jpeg(serial, 300);
    if let (Some(b), Some(a)) = (&before, &after) {
        if build::screens_alike(b, a) {
            warn(
                "1초 뒤에도 화면이 그대로입니다 — 누른 자리가 화면을 바꾸지 않는 곳일 수 있습니다",
            );
        } else {
            ok("화면이 바뀜 — 터치가 먹혔습니다");
        }
    }
    Ok(())
}

fn scenario_files(ws: &Workspace) -> Vec<PathBuf> {
    base::glob_sorted(&ws.root.join("scenarios"), ".qa.yml")
}

fn scenario_stem(p: &Path) -> String {
    let n = p.file_name().unwrap().to_string_lossy().into_owned();
    n[..n.len() - ".qa.yml".len()].to_string()
}

fn extra_id_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| py::re_static(r"^[a-z][a-z0-9]*(_[a-z0-9]+)+$", ""))
}

/// 앱 ID 중 시나리오가 쓰는 것 (`coverage`).
pub fn coverage(ws: &Workspace) -> Result<Json> {
    let ids = known_ids(ws)?;
    let mut users: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    fn walk(node: &Json, name: &str, users: &mut BTreeMap<String, BTreeSet<String>>) {
        match node {
            Json::Dict(items) => items.iter().for_each(|(_, v)| walk(v, name, users)),
            Json::List(items) => items.iter().for_each(|v| walk(v, name, users)),
            Json::Str(s) => {
                users.entry(s.clone()).or_default().insert(name.to_string());
            }
            _ => {}
        }
    }
    let here = cwd();
    let files = scenario_files(ws);
    for f in &files {
        let name = scenario_stem(f);
        if let Ok(s) = scenario::load_scenario(&f.display().to_string(), &ws.root, &here) {
            walk(&s, &name, &mut users);
        }
    }
    let mut screens: Vec<(String, Vec<Json>)> = Vec::new();
    for i in &ids {
        let screen = i.split('.').next().unwrap_or_default().to_string();
        let used: Vec<String> = users
            .get(i)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        let entry = Json::from_pairs([("id", Json::str(i)), ("scenarios", Json::strs(&used))]);
        match screens.iter_mut().find(|(k, _)| *k == screen) {
            Some((_, v)) => v.push(entry),
            None => screens.push((screen, vec![entry])),
        }
    }
    let mut rows: Vec<(f64, i64, String, Json)> = screens
        .into_iter()
        .map(|(k, v)| {
            let total = v.len() as i64;
            let used = v.iter().filter(|x| x.get_truthy("scenarios")).count() as i64;
            let row = Json::from_pairs([
                ("screen", Json::str(&k)),
                ("total", Json::int(total)),
                ("used", Json::int(used)),
                ("ids", Json::List(v)),
            ]);
            (used as f64 / total as f64, -total, k, row)
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let extra: Vec<Json> = users
        .iter()
        .filter(|(k, _)| !ids.contains(*k) && extra_id_re().is_match(k))
        .map(|(k, v)| {
            Json::from_pairs([
                ("id", Json::str(k)),
                (
                    "scenarios",
                    Json::strs(&v.iter().cloned().collect::<Vec<_>>()),
                ),
            ])
        })
        .collect();
    let used: i64 = rows
        .iter()
        .map(|r| r.3.get("used").and_then(Json::as_f64).unwrap_or(0.0) as i64)
        .sum();
    Ok(Json::from_pairs([
        ("total", Json::int(ids.len() as i64)),
        ("used", Json::int(used)),
        (
            "screens",
            Json::List(rows.into_iter().map(|r| r.3).collect()),
        ),
        ("extra", Json::List(extra)),
        ("scenarios", Json::int(files.len() as i64)),
    ]))
}

/// `qakit coverage [--unused] [--json]`.
pub fn cmd_coverage(workspace: Option<&str>, unused: bool, json: bool) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    let c = coverage(&ws)?;
    if json {
        println!("{}", c.dumps(Some(2)));
        return Ok(());
    }
    let n = |v: Option<&Json>| v.and_then(Json::as_f64).unwrap_or(0.0) as i64;
    let pct = |u: i64, t: i64| {
        format!(
            "{:.0}%",
            if t > 0 {
                u as f64 / t as f64 * 100.0
            } else {
                0.0
            }
        )
    };
    let (total, used) = (n(c.get("total")), n(c.get("used")));
    println!(
        "시나리오 {}개가 앱 ID {total}개 중 {used}개를 씁니다 ({})\n",
        n(c.get("scenarios")),
        pct(used, total)
    );
    let screens = c
        .get("screens")
        .and_then(Json::as_list)
        .cloned()
        .unwrap_or_default();
    let width = screens
        .iter()
        .map(|r| {
            r.get("screen")
                .map(Json::py_str)
                .unwrap_or_default()
                .chars()
                .count()
        })
        .max()
        .unwrap_or(10);
    for r in &screens {
        let (u, t) = (n(r.get("used")), n(r.get("total")));
        let filled = py::round_int(u as f64 / t as f64 * 10.0).clamp(0, 10) as usize;
        let bar = format!("{}{}", "█".repeat(filled), "·".repeat(10 - filled));
        let unused_ids: Vec<String> = r
            .get("ids")
            .and_then(Json::as_list)
            .into_iter()
            .flatten()
            .filter(|x| !x.get_truthy("scenarios"))
            .map(|x| {
                let id = x.get("id").map(Json::py_str).unwrap_or_default();
                id.split_once('.')
                    .map(|(_, rest)| rest.to_string())
                    .unwrap_or(id)
            })
            .collect();
        let screen = r.get("screen").map(Json::py_str).unwrap_or_default();
        let pad = width.saturating_sub(screen.chars().count());
        let tail = if !unused_ids.is_empty() && unused {
            format!(
                "  안 씀: {}{}",
                unused_ids
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
                if unused_ids.len() > 4 { " …" } else { "" }
            )
        } else {
            String::new()
        };
        println!("  {screen}{}  {bar} {u:>3}/{t:<3}{tail}", " ".repeat(pad));
    }
    let extra = c
        .get("extra")
        .and_then(Json::as_list)
        .map(Vec::len)
        .unwrap_or(0);
    if extra > 0 {
        println!("\n그 밖에 시나리오가 쓰는 앱이 직접 붙인 ID {extra}개 (전체 수는 알 수 없음)");
    }
    println!("\n안 쓴 ID까지: qakit coverage --unused · UI: qakit ui → 커버리지");
    Ok(())
}

/// 시나리오를 찾아 읽고 단계 문법과 ID를 검사해요 (`load_checked_scenario`). `strict`가 아니면 경고만 해요.
pub fn load_checked_scenario(ws: &Workspace, name: &str, strict: bool) -> Result<(PathBuf, Json)> {
    let here = cwd();
    let Some(path) = scenario::find_scenario(&ws.root, name, &here) else {
        let listing: Vec<String> = scenario_files(ws)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        return Err(
            Fail::new(format!("시나리오 '{name}'을(를) 찾지 못했습니다.")).hint(format!(
                "scenarios/ 목록: {}",
                if listing.is_empty() {
                    "(없음)".to_string()
                } else {
                    listing.join(", ")
                }
            )),
        );
    };
    let scenario = scenario::load_scenario(&path.display().to_string(), &ws.root, &here)
        .map_err(|e| Fail::new(format!("시나리오 형식 오류: {e}")))?;
    // 실행기가 모르는 단계 · 조건은 그 단계에 닿아야 실패해서, 빌드 · 앱 실행 전에 막아요 (안드로이드도 같은 문법).
    let bad = scenario::check_steps(&scenario);
    if !bad.is_empty() {
        let msg = format!(
            "{}: 단계 문법 오류 {}개\n   {}",
            path.file_name().unwrap().to_string_lossy(),
            bad.len(),
            bad.join("\n   ")
        );
        if strict {
            return Err(Fail::new(msg).hint(
                "단계 · 조건 문법: skills/qa-kit/references/scenario-language.md (qakit run --no-check면 그대로 실행)",
            ));
        }
        warn(&msg);
    }
    if ws.platform != "android" {
        let ids = known_ids(ws)?;
        let unknown = scenario::check_ids(&scenario, &ids, &ws.id_allow);
        if !unknown.is_empty() {
            let pool: Vec<String> = ids.iter().cloned().collect();
            let parts: Vec<String> = unknown
                .iter()
                .map(|u| {
                    let close = difflib::get_close_matches(u, &pool, 3, 0.7);
                    if close.is_empty() {
                        u.clone()
                    } else {
                        format!("{u} (비슷한 ID: {})", close.join(", "))
                    }
                })
                .collect();
            let msg = format!("앱에 없는 ID: {}", parts.join(", "));
            if strict {
                return Err(Fail::new(msg)
                    .hint("앱에서 이름이 바뀌었는지 Generated/QAIDs.swift 또는 qakit dump-ui로 확인하세요"));
            }
            warn(&msg);
        }
    }
    Ok((path, scenario))
}

/// `qakit check [시나리오...]`.
pub fn cmd_check(workspace: Option<&str>, scenarios: &[String]) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    let names: Vec<String> = if scenarios.is_empty() {
        scenario_files(&ws)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    } else {
        scenarios.to_vec()
    };
    let mut hints = 0;
    let raw_hints = |p: &Path| -> usize {
        let Ok(text) = py::read_text(p) else {
            return 0;
        };
        match scenario::parse_yaml(&text) {
            Ok(raw) if raw.is_dict() => {
                mergeable_tap_waits(raw.get("steps").unwrap_or(&Json::Null))
            }
            _ => 0,
        }
    };
    for n in &names {
        let (path, scenario) = load_checked_scenario(&ws, n, true)?;
        let steps = scenario
            .get("steps")
            .cloned()
            .unwrap_or(Json::List(Vec::new()));
        ok(&format!(
            "{}: 단계 {}개, 단계 문법 · ID 확인 완료",
            path.file_name().unwrap().to_string_lossy(),
            count_steps(&steps)
        ));
        hints += raw_hints(&path);
    }
    if scenarios.is_empty() {
        for f in base::glob_sorted(&ws.root.join("steps"), ".qa.yml") {
            hints += raw_hints(&f);
        }
    }
    if hints > 0 {
        info(&format!(
            "💡 탭 바로 다음 기다림(wait) {hints}곳은 탭의 expect:로 합칠 수 있습니다 (탭이 무시되면 그 자리에서 실패). 예) - tap: X  →  expect: {{ visible: Y }}"
        ));
    }
    build::update_readme(&ws, false);
    Ok(())
}

/// 단계 수 (`count_steps`): steps · then · else 안까지 세요.
pub fn count_steps(steps: &Json) -> usize {
    let mut n = 0;
    for s in steps.as_list().into_iter().flatten() {
        n += 1;
        if s.is_dict() {
            for k in ["steps", "then", "else"] {
                if let Some(list @ Json::List(_)) = s.get(k) {
                    n += count_steps(list);
                }
            }
        }
    }
    n
}

/// 파이썬 `fnmatch.fnmatch` (macOS: 대소문자 구분). `*` · `?` · `[...]`.
pub fn fnmatch(name: &str, pattern: &str) -> bool {
    let mut re = String::from("^");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            '[' => {
                let mut j = i;
                if j < chars.len() && chars[j] == '!' {
                    j += 1;
                }
                if j < chars.len() && chars[j] == ']' {
                    j += 1;
                }
                while j < chars.len() && chars[j] != ']' {
                    j += 1;
                }
                if j >= chars.len() {
                    re.push_str("\\[");
                } else {
                    let mut stuff: String = chars[i..j].iter().collect();
                    i = j + 1;
                    stuff = stuff.replace('\\', "\\\\");
                    if let Some(rest) = stuff.strip_prefix('!') {
                        stuff = format!("^{rest}");
                    } else if stuff.starts_with('^') {
                        stuff = format!("\\{stuff}");
                    }
                    re.push_str(&format!("[{stuff}]"));
                }
            }
            other => re.push_str(&regex::escape(&other.to_string())),
        }
    }
    re.push('$');
    regex::Regex::new(&format!("(?s){re}")).is_ok_and(|r| r.is_match(name))
}

/// 시나리오 인자 → 이름 목록 (`expand_scenario_args`). 패턴은 `scenarios/`의 이름에 맞춰 펼쳐요.
pub fn expand_scenario_args(ws: &Workspace, items: &[String]) -> Result<Vec<String>> {
    let available: Vec<String> = scenario_files(ws)
        .iter()
        .map(|p| scenario_stem(p))
        .collect();
    let mut names: Vec<String> = Vec::new();
    for item in items {
        if item.contains(['*', '?', '[']) {
            let pattern = item.strip_suffix(".qa.yml").unwrap_or(item);
            let matched: Vec<String> = available
                .iter()
                .filter(|n| fnmatch(n, pattern))
                .cloned()
                .collect();
            if matched.is_empty() {
                return Err(
                    Fail::new(format!("'{item}'에 맞는 시나리오가 없습니다.")).hint(format!(
                        "scenarios/ 목록: {}",
                        if available.is_empty() {
                            "(없음)".to_string()
                        } else {
                            available.join(", ")
                        }
                    )),
                );
            }
            names.extend(matched);
        } else {
            names.push(item.clone());
        }
    }
    let mut out = Vec::new();
    for n in names {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
}

/// 시나리오 맨 위 `tags:` (`scenario_tags`). 읽지 못하면 빈 목록이에요.
pub fn scenario_tags(ws: &Workspace, name: &str) -> Vec<String> {
    let Some(path) = scenario::find_scenario(&ws.root, name, &cwd()) else {
        return Vec::new();
    };
    let Ok(data) = py::read_text(&path)
        .map_err(|_| ())
        .and_then(|t| scenario::parse_yaml(&t).map_err(|_| ()))
    else {
        return Vec::new();
    };
    match data.get("tags") {
        Some(Json::List(items)) => items.iter().map(Json::py_str).collect(),
        Some(t) if t.truthy() => vec![t.py_str()],
        _ => Vec::new(),
    }
}

/// `qakit run`의 인자.
#[derive(Clone, Default)]
pub struct RunArgs {
    pub workspace: Option<String>,
    pub scenario: Vec<String>,
    pub tag: Vec<String>,
    pub exclude_tag: Vec<String>,
    pub junit: Option<String>,
    pub precheck: bool,
    pub no_precheck: bool,
    pub reset: bool,
    pub fail_fast: bool,
    pub keep_going: bool,
    pub no_check: bool,
    pub bench: Option<String>,
    pub no_profile: bool,
    pub var: Vec<String>,
    pub serve: bool,
    pub no_serve: bool,
    pub timeout: i64,
    pub reuse_app: bool,
    pub video: String,
}

/// 이름 · 패턴 + `--tag` / `--exclude-tag` → 실행할 시나리오 목록 (`select_scenarios`).
pub fn select_scenarios(ws: &Workspace, args: &RunArgs) -> Result<Vec<String>> {
    if args.scenario.is_empty() && args.tag.is_empty() {
        return Err(Fail::new("실행할 시나리오가 필요합니다.")
            .hint("예) qakit run home-01  ·  qakit run 'home-*'  ·  qakit run --tag smoke"));
    }
    let items = if args.scenario.is_empty() {
        vec!["*".to_string()]
    } else {
        args.scenario.clone()
    };
    let mut names = expand_scenario_args(ws, &items)?;
    if !args.tag.is_empty() || !args.exclude_tag.is_empty() {
        let include: BTreeSet<&String> = args.tag.iter().collect();
        let exclude: BTreeSet<&String> = args.exclude_tag.iter().collect();
        let picked: Vec<String> = names
            .iter()
            .filter(|n| {
                let tags: BTreeSet<String> = scenario_tags(ws, n).into_iter().collect();
                if !include.is_empty() && !tags.iter().any(|t| include.contains(t)) {
                    return false;
                }
                !tags.iter().any(|t| exclude.contains(t))
            })
            .cloned()
            .collect();
        if picked.is_empty() {
            let j = |s: &BTreeSet<&String>| {
                if s.is_empty() {
                    "-".to_string()
                } else {
                    s.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(" ")
                }
            };
            return Err(
                Fail::new("고른 태그에 맞는 시나리오가 없습니다.").hint(format!(
                    "--tag {} / --exclude-tag {}",
                    j(&include),
                    j(&exclude)
                )),
            );
        }
        names = picked;
    }
    Ok(names)
}

/// qakit.yml `precheck:` 공통 단계를 한 번 돌려 환경을 확인해요 (`run_precheck`). 실패하면 종료 코드 2예요.
pub fn run_precheck(ws: &mut Workspace, args: &RunArgs) -> Result<()> {
    let name = ws.precheck.as_ref().map(|p| p.py_str()).unwrap_or_default();
    let f = ws.root.join("steps").join(format!("{name}.qa.yml"));
    if !f.exists() {
        return Err(Fail::new(format!(
            "qakit.yml의 precheck: {name} 공통 단계가 없습니다: {}",
            f.display()
        )));
    }
    let here = cwd();
    let loaded = (|| {
        let text = py::read_text(&f).map_err(|e| e.to_string())?;
        let data = scenario::parse_yaml(&text).map_err(|e| e.to_string())?;
        let data = if data.truthy() { data } else { Json::dict() };
        let steps = scenario::expand(
            &Json::List(vec![Json::from_pairs([("use", Json::str(&name))])]),
            &ws.root,
            &[Json::str("(qakit.yml precheck)")],
            &here,
        )
        .map_err(|e| e.to_string())?;
        Ok::<_, String>((data, steps))
    })();
    let (data, steps) = loaded.map_err(|e| {
        Fail::new(format!(
            "사전 확인 단계(steps/{name}.qa.yml)를 읽지 못했습니다: {e}"
        ))
    })?;
    let udid = match &ws.device {
        Some(d) => d.udid.clone(),
        None => device::ensure_booted(ws)?,
    };
    info(&format!("사전 확인: steps/{name}.qa.yml"));
    let started = Instant::now();
    let st = serve_ensure(ws, &udid)?;
    let body = Json::from_pairs([
        ("name", Json::str(format!("사전 확인 ({name})"))),
        ("steps", steps),
    ]);
    let res = match serve_request(&st, "/run", Some(&body), args.timeout as f64) {
        Ok(r) => r,
        Err(ServeError::Timeout) => {
            serve_stop(&udid, None, true, true);
            Json::from_pairs([
                ("ok", Json::Bool(false)),
                (
                    "message",
                    Json::str(format!("{}초 안에 끝나지 않음", args.timeout)),
                ),
            ])
        }
        Err(ServeError::Connection(e)) => Json::from_pairs([
            ("ok", Json::Bool(false)),
            ("message", Json::str(format!("상주 실행기 연결 실패: {e}"))),
        ]),
    };
    if res.get_truthy("ok") {
        ok(&format!(
            "사전 확인 통과 ({:.1}초)",
            started.elapsed().as_secs_f64()
        ));
        return Ok(());
    }
    let dump = res.get("dump").filter(|d| d.truthy());
    if let Some(d) = dump {
        let _ = std::fs::create_dir(&ws.results_dir);
        let mask = base::masker(&ws.secrets());
        base::write_file(
            &ws.results_dir.join("precheck-fail-dump.txt"),
            mask(&d.py_str()),
        )?;
    }
    let why = if data.is_dict() {
        data.get("message").filter(|m| m.truthy()).map(Json::py_str)
    } else {
        None
    };
    Err(Fail::new(format!(
        "사전 확인 실패 → 시나리오를 돌리지 않습니다{}",
        why.map(|w| format!(": {w}")).unwrap_or_default()
    ))
    .hint(format!(
        "원인: {}{}\n   환경을 고친 뒤 다시 실행하세요. 건너뛰려면 --no-precheck",
        res.get("message").map(Json::py_str).unwrap_or_default(),
        if dump.is_some() {
            format!(
                "\n   화면 구조: {}",
                ws.results_dir.join("precheck-fail-dump.txt").display()
            )
        } else {
            String::new()
        }
    ))
    .code(2))
}

static RUN_VIDEO: Mutex<String> = Mutex::new(String::new());

fn run_video_mode() -> String {
    let m = RUN_VIDEO.lock().unwrap().clone();
    if m.is_empty() {
        "fail".into()
    } else {
        m
    }
}

/// `qakit run`.
pub fn cmd_run(args: &RunArgs) -> Result<()> {
    base::set_fail_code(2);
    *RUN_VIDEO.lock().unwrap() = if args.video.is_empty() {
        "fail".into()
    } else {
        args.video.clone()
    };
    let mut ws = base::find_workspace(args.workspace.as_deref())?;
    let names = select_scenarios(&ws, args)?;
    // 초안(`.qakit/drafts/`) 재생은 기록에 draft로 남겨, 같은 이름 시나리오의 통과 · 실패로 치지 않아요
    // (AI가 고친 초안이 통과해도 원래 시나리오는 아직 깨져 있어요).
    let drafts = ws.root.join(".qakit").join("drafts");
    if names
        .iter()
        .any(|n| Path::new(n).starts_with(&drafts) || n.contains("/.qakit/drafts/"))
    {
        build::mark_draft_run();
    }
    if names.len() > 1 && args.bench.as_deref().is_some_and(|b| !b.is_empty()) {
        return Err(Fail::new("--bench는 시나리오 하나만 측정합니다.")
            .hint(format!("예) qakit run {} --bench 1m", names[0])));
    }
    let joined = names.join(" ");
    let what: String = joined.chars().take(80).collect();
    let result = (|| {
        let _lock = device::sim_lock(&mut ws, &format!("qakit run {what}"))?;
        let bench = args.bench.as_deref().is_some_and(|b| !b.is_empty());
        if ws.precheck.as_ref().is_some_and(|p| p.truthy())
            && !args.no_precheck
            && !bench
            && (names.len() > 1 || args.precheck)
        {
            run_precheck(&mut ws, args)?;
        }
        if names.len() == 1 && args.junit.as_deref().is_none_or(str::is_empty) {
            bench::run_one(&mut ws, args, &names[0])
        } else {
            run_many(&mut ws, args, &names)
        }
    })();
    build::update_readme(&ws, true);
    result
}

/// 실행 중 시뮬레이터 화면 녹화 (`RunVideo`). 실패하면(또는 `--video always`) 마지막 30초를 남겨요.
pub struct RunVideo {
    proc: Option<Child>,
    raw: PathBuf,
    started: Instant,
}

impl RunVideo {
    pub const KEEP_SECONDS: u64 = 30;

    pub fn new(ws: &Workspace, udid: Option<&str>) -> Self {
        let mut v = RunVideo {
            proc: None,
            raw: PathBuf::new(),
            started: Instant::now(),
        };
        let Some(udid) = udid.filter(|u| !u.is_empty()) else {
            return v;
        };
        if run_video_mode() == "off" || ws.device.is_some() || ws.platform == "android" {
            return v;
        }
        let ms = (base::unix_now() * 1000.0) as i64;
        v.raw = ws
            .results_dir
            .join(format!(".video-{}-{ms}.mp4", std::process::id()));
        let _ = std::fs::create_dir_all(&ws.results_dir);
        v.proc = Command::new("xcrun")
            .args([
                "simctl",
                "io",
                udid,
                "recordVideo",
                "--codec=h264",
                "--force",
            ])
            .arg(&v.raw)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
        v.started = Instant::now();
        v
    }

    fn discard(&self) {
        let _ = std::fs::remove_file(&self.raw);
        if let (Some(dir), Some(name)) = (self.raw.parent(), self.raw.file_name()) {
            let prefix = format!("{}.sb-", name.to_string_lossy());
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if e.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    /// → 남긴 영상 경로 또는 `None`.
    pub fn finish(&mut self, success: bool, rd: Option<&Path>) -> Option<PathBuf> {
        let mut proc = self.proc.take()?;
        if success && run_video_mode() != "always" {
            let _ = proc.kill();
            let _ = proc.wait();
            self.discard();
            return None;
        }
        // SAFETY: 우리가 띄운 자식에게만 보내요. simctl은 SIGINT를 받아야 파일을 마무리해요.
        unsafe {
            libc::kill(proc.id() as i32, libc::SIGINT);
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if !matches!(proc.try_wait(), Ok(None)) {
                break;
            }
            if Instant::now() >= deadline {
                let _ = proc.kill();
                let _ = proc.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let size = std::fs::metadata(&self.raw).map(|m| m.len()).unwrap_or(0);
        let Some(rd) = rd.filter(|_| size > 0) else {
            self.discard();
            return None;
        };
        let out = rd.join(if success { "video.mp4" } else { "failure.mp4" });
        let length = self.started.elapsed().as_secs_f64();
        let (raw, out_text) = (self.raw.display().to_string(), out.display().to_string());
        let mut cmd = vec![
            "avconvert",
            "-s",
            &raw,
            "-p",
            "Preset960x540",
            "-o",
            &out_text,
            "--replace",
        ];
        let start = format!("{:.1}", length - Self::KEEP_SECONDS as f64);
        if length > Self::KEEP_SECONDS as f64 + 1.0 {
            cmd.extend(["--start", &start]);
        }
        match sh(&cmd) {
            Ok(r) if r.code == 0 && out.exists() => {
                let _ = std::fs::remove_file(&self.raw);
            }
            _ => {
                let _ = std::fs::rename(&self.raw, &out);
            }
        }
        Some(out)
    }
}

impl Drop for RunVideo {
    fn drop(&mut self) {
        if let Some(mut p) = self.proc.take() {
            let _ = p.kill();
            let _ = p.wait();
            self.discard();
        }
    }
}

/// 시나리오 하나의 결과 (이름, 통과, 초, 실패 표시, 종료 코드, 원인).
pub type RunResult = (String, bool, f64, Option<(String, String)>, i32, String);

/// 시나리오 여러 개를 차례로 (`run_many`). 하나가 실패해도 나머지를 돌리고, 같은 원인이 연속하면 멈춰요.
pub fn run_many(ws: &mut Workspace, args: &RunArgs, names: &[String]) -> Result<()> {
    let mut results: Vec<RunResult> = Vec::new();
    let started = Instant::now();
    let mut stop_reason = None;
    for (i, name) in names.iter().enumerate() {
        let i = i + 1;
        println!("\n━━ [{i}/{}] {name}", names.len());
        let _ = std::io::stdout().flush();
        let t = Instant::now();
        clear_last_failure();
        let code = match bench::run_one(ws, args, name) {
            Ok(()) => 0,
            Err(f) => {
                f.report();
                f.exit_code()
            }
        };
        let passed = code == 0;
        let last = take_last_failure();
        let sig = if passed {
            None
        } else {
            last.as_ref().map(|(c, s, _)| (c.clone(), s.clone()))
        };
        let message = last.map(|(_, _, m)| m).unwrap_or_default();
        results.push((
            name.clone(),
            passed,
            t.elapsed().as_secs_f64(),
            sig.clone(),
            code,
            message,
        ));
        if passed || i == names.len() {
            continue;
        }
        if args.fail_fast {
            stop_reason = Some("--fail-fast: 첫 실패에서 멈춤".to_string());
            break;
        }
        let prev = if results.len() >= 2 {
            results.get(results.len() - 2)
        } else {
            None
        };
        if let (false, Some(sig), Some(prev)) = (args.keep_going, &sig, prev) {
            if !prev.1 && prev.3.as_ref() == Some(sig) {
                stop_reason = Some(format!(
                    "같은 원인으로 연속 2번 실패 → 환경 문제(로그아웃·서버 점검·앱 상태 등)로 보고 멈춤\n   원인: {}{}",
                    sig.0,
                    if sig.1.is_empty() {
                        String::new()
                    } else {
                        format!("\n   단계: {}", sig.1)
                    }
                ));
                break;
            }
        }
    }
    let skipped: Vec<String> = names[results.len()..].to_vec();
    let failed: Vec<String> = results
        .iter()
        .filter(|r| !r.1)
        .map(|r| r.0.clone())
        .collect();
    println!(
        "\n── 결과: 통과 {} / 실패 {}{} / 전체 {} ({:.1}초)",
        results.len() - failed.len(),
        failed.len(),
        if skipped.is_empty() {
            String::new()
        } else {
            format!(" / 건너뜀 {}", skipped.len())
        },
        names.len(),
        started.elapsed().as_secs_f64()
    );
    for (name, passed, secs, _, code, _) in &results {
        println!(
            "   {} {name}  {secs:.1}초{}",
            if *passed { "✅" } else { "❌" },
            if *code == 2 {
                "  (실행 환경·설정)"
            } else {
                ""
            }
        );
    }
    for name in &skipped {
        println!("   ⏭  {name}  (돌리지 않음)");
    }
    if let Some(reason) = &stop_reason {
        warn(reason);
    }
    if let Some(junit) = args.junit.as_deref().filter(|j| !j.is_empty()) {
        write_junit(
            Path::new(junit),
            ws,
            &results,
            &skipped,
            started.elapsed().as_secs_f64(),
        )?;
    }
    if !failed.is_empty() || !skipped.is_empty() {
        let mut all = failed.clone();
        all.extend(skipped.iter().cloned());
        let mut hint = format!(
            "{}qakit run {}",
            if skipped.is_empty() {
                "실패한 것만 다시: "
            } else {
                "실패·건너뜀만 다시: "
            },
            all.join(" ")
        );
        if !skipped.is_empty() && !args.fail_fast {
            hint.push_str("\n   (환경을 확인한 뒤. 같은 원인이어도 끝까지 돌리려면 --keep-going)");
        }
        let product = results.iter().any(|r| r.4 == 1);
        return Err(Fail::new(format!(
            "실패 {}개{}",
            failed.len(),
            if skipped.is_empty() {
                String::new()
            } else {
                format!(", 건너뜀 {}개", skipped.len())
            }
        ))
        .hint(hint)
        .code(if product { 1 } else { 2 }));
    }
    Ok(())
}

/// `xml.sax.saxutils.escape`.
fn xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('>', "&gt;")
        .replace('<', "&lt;")
}

/// `xml.sax.saxutils.quoteattr`.
fn quoteattr(s: &str) -> String {
    let mut data = xml_text(s)
        .replace('\n', "&#10;")
        .replace('\r', "&#13;")
        .replace('\t', "&#9;");
    if data.contains('"') {
        if data.contains('\'') {
            data = data.replace('"', "&quot;");
        } else {
            return format!("'{data}'");
        }
    }
    format!("\"{data}\"")
}

/// CI용 JUnit XML (`write_junit`). 앱 판정 실패는 `<failure>`, 환경 · 설정 실패는 `<error>`, 돌리지 않은 것은 `<skipped>`.
pub fn write_junit(
    path: &Path,
    ws: &Workspace,
    results: &[RunResult],
    skipped: &[String],
    total_seconds: f64,
) -> Result<()> {
    let mask = base::masker(&ws.secrets());
    let failures = results.iter().filter(|r| r.4 == 1).count();
    let errors = results.iter().filter(|r| r.4 != 0 && r.4 != 1).count();
    let tests = results.len() + skipped.len();
    let name = ws.name_str();
    let mut lines = vec![
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>".to_string(),
        format!(
            "<testsuites tests=\"{tests}\" failures=\"{failures}\" errors=\"{errors}\" skipped=\"{}\" time=\"{total_seconds:.1}\">",
            skipped.len()
        ),
        format!(
            "  <testsuite name={} tests=\"{tests}\" failures=\"{failures}\" errors=\"{errors}\" skipped=\"{}\" time=\"{total_seconds:.1}\">",
            quoteattr(&format!("qakit {name}")),
            skipped.len()
        ),
    ];
    for (case, passed, secs, sig, code, message) in results {
        let open_tag = format!(
            "    <testcase classname={} name={} time=\"{secs:.1}\"",
            quoteattr(&format!("qakit.{name}")),
            quoteattr(case)
        );
        if *passed {
            lines.push(format!("{open_tag}/>"));
            continue;
        }
        let kind = if *code == 1 { "failure" } else { "error" };
        let msg = mask(if !message.is_empty() {
            message
        } else {
            sig.as_ref().map(|s| s.0.as_str()).unwrap_or("실패")
        });
        let detail = mask(
            &sig.as_ref()
                .map(|(a, b)| {
                    [a.as_str(), b.as_str()]
                        .iter()
                        .filter(|x| !x.is_empty())
                        .copied()
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default(),
        );
        lines.push(format!("{open_tag}>"));
        lines.push(format!(
            "      <{kind} message={}>{}</{kind}>",
            quoteattr(&msg),
            xml_text(&detail)
        ));
        lines.push("    </testcase>".into());
    }
    for case in skipped {
        lines.push(format!(
            "    <testcase classname={} name={} time=\"0\"><skipped message=\"같은 원인으로 연속 실패해 돌리지 않음\"/></testcase>",
            quoteattr(&format!("qakit.{name}")),
            quoteattr(case)
        ));
    }
    lines.push("  </testsuite>".into());
    lines.push("</testsuites>".into());
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        base::mkdirs(parent)?;
    }
    base::write_file(path, format!("{}\n", lines.join("\n")))?;
    info(&format!("JUnit 보고서: {}", path.display()));
    Ok(())
}

// ─────────────────────────────── 탭 기록 · 탭+기다림 합치기 (70_save_do.py) ───────────────────────────────

/// 실행기가 누르는 자리를 한 줄씩 남기는 파일 (`taps_path`). 커지면(256KB) 비워요.
pub fn taps_path(ws: &Workspace, trim: bool) -> PathBuf {
    let p = ws.root.join(".qakit").join("taps.jsonl");
    if trim {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > 256 * 1024) {
            let _ = std::fs::write(&p, "");
        }
    }
    p
}

fn keys(d: &Json) -> Vec<&str> {
    d.as_dict()
        .map(|items| items.iter().map(|(k, _)| k.as_str()).collect())
        .unwrap_or_default()
}

/// `[tap, wait]` 이어진 두 단계를 탭의 expect 하나로 합쳐요 (`merge_tap_wait`) → `(합친 목록, 합친 수)`.
pub fn merge_tap_wait(steps: &[Json]) -> (Vec<Json>, usize) {
    let mut out = Vec::new();
    let mut merged = 0;
    let mut i = 0;
    while i < steps.len() {
        let a = &steps[i];
        let b = steps.get(i + 1);
        let a_ok = a.is_dict()
            && a.get("tap").is_some()
            && keys(a).iter().all(|k| *k == "tap" || *k == "timeout");
        let b_ok = b.is_some_and(|b| b.is_dict() && keys(b) == ["wait"]);
        if a_ok && b_ok {
            let w = b.unwrap().get("wait").unwrap();
            let (target, timeout) = if w.is_dict() && w.get("for").is_some() {
                (w.get("for").cloned().unwrap(), w.get("timeout").cloned())
            } else {
                (w.clone(), None)
            };
            let mut m = a.clone();
            m.set("expect", Json::from_pairs([("visible", target)]));
            if let Some(t) = timeout.filter(|t| *t != Json::Null) {
                m.set("expect-timeout", t);
            }
            out.push(m);
            merged += 1;
            i += 2;
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    (out, merged)
}

/// 시나리오(펼치기 전)에서 `[tap, wait]`로 합칠 수 있는 곳 수 (`mergeable_tap_waits`).
pub fn mergeable_tap_waits(node: &Json) -> usize {
    let mut n = 0;
    match node {
        Json::List(items) => {
            n += merge_tap_wait(items).1;
            for x in items {
                n += mergeable_tap_waits(x);
            }
        }
        Json::Dict(_) => {
            for k in ["steps", "then", "else"] {
                if let Some(list @ Json::List(_)) = node.get(k) {
                    n += mergeable_tap_waits(list);
                }
            }
            if let Some(r @ Json::Dict(_)) = node.get("repeat") {
                n += mergeable_tap_waits(r.get("steps").unwrap_or(&Json::Null));
            }
        }
        _ => {}
    }
    n
}

#[cfg(test)]
mod tests {

    #[test]
    fn runner_groups_finds_other_runners_on_this_simulator() {
        let ps = "\
  101   101 /Applications/Xcode.app/Contents/Developer/usr/bin/xcodebuild test-without-building -xctestrun /a/b.xctestrun -destination id=AAA -resultBundlePath /h1/.qakit/serve/AAA.xcresult -only-testing ScenarioTests/ScenarioTests/test_serve
  102   101 /Applications/Xcode.app/Contents/Developer/usr/bin/xcodebuild test-without-building -xctestrun /a/b.xctestrun -destination id=AAA -only-testing ScenarioTests/ScenarioTests/test_serve
  201   201 /Applications/Xcode.app/Contents/Developer/usr/bin/xcodebuild test-without-building -xctestrun /a/b.xctestrun -destination id=BBB -only-testing ScenarioTests/ScenarioTests/test_serve
  301   301 /Applications/Xcode.app/Contents/Developer/usr/bin/xcodebuild test-without-building -xctestrun /a/b.xctestrun -destination id=AAA -only-testing ScenarioTests/ScenarioTests/test_scenario
  401   401 grep xcodebuild test-without-building id=AAA test_serve";
        assert_eq!(runner_groups(ps, "AAA"), vec![101]);
        assert_eq!(runner_groups(ps, "BBB"), vec![201]);
        assert!(runner_groups(ps, "CCC").is_empty());
    }

    use super::*;

    #[test]
    fn fnmatch_like_python() {
        assert!(fnmatch("home-01", "home-*"));
        assert!(!fnmatch("login", "home-*"));
        assert!(fnmatch("a1", "a[0-9]"));
        assert!(fnmatch("ab", "a[!0-9]"));
        assert!(fnmatch("a[", "a["));
    }

    #[test]
    fn base64_round_trip() {
        for s in ["", "a", "ab", "abc", "한글 테스트"] {
            assert_eq!(base64_decode(&base64_encode(s.as_bytes())), s.as_bytes());
        }
        assert_eq!(base64_encode(b"ab"), "YWI=");
    }

    #[test]
    fn plist_round_trip() {
        let text = plist_dumps(&[
            ("MessageType", Json::str("Connect")),
            ("DeviceID", Json::int(3)),
        ]);
        assert!(text.find("DeviceID").unwrap() < text.find("MessageType").unwrap());
        let v = plist_loads(&text).unwrap();
        assert_eq!(v.get("DeviceID"), Some(&Json::int(3)));
    }

    #[test]
    fn quoteattr_like_python() {
        assert_eq!(quoteattr("a\"b"), "'a\"b'");
        assert_eq!(quoteattr("a\"b'c"), "\"a&quot;b'c\"");
    }
}
