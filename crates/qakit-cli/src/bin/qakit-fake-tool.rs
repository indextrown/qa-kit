//! 골든 비교용 가짜 도구 (`xcrun` · `simslim` · `adb` · `emulator` · `sdkmanager` · `avdmanager` · `xcodebuild` ·
//! `xcodegen` · `sysctl` · `gradlew` · `claude` · `codex`). 테스트에서만 써요(D-29). 10단계에서 파이썬
//! `tests/fake-bin/fake_tool.py`를 그대로 옮겼어요.
//!
//! `tests/fake-bin/fake_tool`(sh)이 부른 이름을 `QAKIT_FAKE_NAME`에 담아 이 바이너리(`QAKIT_FAKE_TOOL`)를 불러요.
//! 상태는 `$QAKIT_FAKE_DIR/state.json`(케이스의 `"fake"`), 부른 명령은 `$QAKIT_FAKE_DIR/calls.log`에 한 줄씩
//! JSON으로 남겨요 — qakit이 같은 명령을 같은 순서로 부르는지 봐요.
//!
//! - `xcrun simctl list|create|rename|delete|boot|bootstatus|get_app_container`: `state["simctl"]` 기기 목록을 읽고 고쳐요
//! - `xcrun devicectl list devices --json-output <파일>`: `state["devicectl"]`을 그 파일에 써요
//! - `simslim on <udid>`: `state["slim_fail"]`이면 실패, 아니면 그 기기를 Booted로
//! - `xcodebuild`: `-version` · `-list` · `-showBuildSettings`는 `state["xcodebuild"]` 값, `build` · `build-for-testing` ·
//!   `test-without-building`은 `state["xcodebuild"]`의 같은 이름 목록에서 앞의 것을 하나씩 꺼내 결과 폴더 · 앱 · 파일을
//!   만들어요. `test_serve`면 상주 실행기처럼 HTTP 서버가 되어 `state["serve"]`의 응답을 차례로 돌려줘요
//! - `xcrun xcresulttool`: `test-without-building`이 결과 폴더에 남긴 `fake.json`을 읽어요
//! - `xcodegen` · `sysctl` · `gradlew`: 프로젝트 · 아키텍처 · APK를 흉내 내요
//! - 그 밖(`adb` 등): `state["tools"][이름]`의 규칙 `{"args": "인자 문자열", "out", "err", "code"}` 중 처음 맞는 것

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use qakit_core::py::Json;
use serde_json::{json, Map, Value};

/// 파이썬 `json.dumps(value, ensure_ascii=False)`와 같은 글자.
fn dumps(value: &Value) -> String {
    Json::from_serde(value).dumps(None)
}

struct Fake {
    dir: PathBuf,
    name: String,
    args: Vec<String>,
    state: Value,
}

impl Fake {
    fn state_file(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    fn save(&self) {
        fs::write(
            self.state_file(),
            Json::from_serde(&self.state).dumps(Some(1)),
        )
        .unwrap();
    }

    fn log_call(&self, row: &Value) {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("calls.log"))
            .unwrap();
        // 한 줄을 한 번에 써요. 녹화처럼 동시에 도는 가짜 도구의 줄이 섞이지 않게요(O_APPEND 한 번 쓰기).
        f.write_all(format!("{}\n", dumps(row)).as_bytes()).unwrap();
    }

    fn arg_after(&self, flag: &str) -> Option<String> {
        let i = self.args.iter().position(|a| a == flag)?;
        self.args.get(i + 1).cloned()
    }

    fn has(&self, flag: &str) -> bool {
        self.args.iter().any(|a| a == flag)
    }

    fn starts(&self, prefix: &[&str]) -> bool {
        self.args.len() >= prefix.len() && self.args.iter().zip(prefix).all(|(a, p)| a == p)
    }

    fn text(&self) -> String {
        self.args.join(" ")
    }

    fn sims(&mut self) -> &mut Map<String, Value> {
        let state = self.state.as_object_mut().unwrap();
        state
            .entry("simctl")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .unwrap()
    }

    fn device(&mut self, udid: &str) -> Option<&mut Map<String, Value>> {
        self.sims()
            .values_mut()
            .filter_map(Value::as_array_mut)
            .flatten()
            .filter_map(Value::as_object_mut)
            .find(|d| d.get("udid").and_then(Value::as_str) == Some(udid))
    }

    fn xcodebuild_state(&self) -> Value {
        self.state.get("xcodebuild").cloned().unwrap_or(json!({}))
    }

    /// `state["xcodebuild"][key]` 목록에서 앞의 것을 하나 꺼내요(없으면 빈 맵).
    fn take(&mut self, key: &str) -> Value {
        let xb = self
            .state
            .as_object_mut()
            .unwrap()
            .entry("xcodebuild")
            .or_insert_with(|| json!({}));
        let entry = match xb.get_mut(key).and_then(Value::as_array_mut) {
            Some(queue) if !queue.is_empty() => queue.remove(0),
            _ => json!({}),
        };
        self.save();
        entry
    }

    fn match_rule(&self, name: &str) {
        let text = self.text();
        let rules = self.state["tools"][name]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for rule in rules {
            let args = rule["args"].as_str().unwrap_or_default();
            let prefix = rule["prefix"].as_bool().unwrap_or(false);
            if args == text || (prefix && text.starts_with(args)) {
                done(
                    rule["out"].as_str().unwrap_or_default(),
                    rule["err"].as_str().unwrap_or_default(),
                    rule["code"].as_i64().unwrap_or(0) as i32,
                );
            }
        }
    }

    fn rules(&self, name: &str) -> ! {
        self.match_rule(name);
        done(
            "",
            &format!("fake {name}: 규칙 없음: {}\n", self.text()),
            97,
        )
    }

    fn xcrun(&mut self) -> ! {
        if self.starts(&["simctl", "list"]) {
            let sims = Value::Object(self.sims().clone());
            done(&(dumps(&json!({ "devices": sims })) + "\n"), "", 0);
        }
        if self.starts(&["simctl", "create"]) {
            let created = self.state["created"].as_i64().unwrap_or(0) + 1;
            self.state["created"] = json!(created);
            let udid = format!("BBBBBBBB-0000-0000-0000-{created:012}");
            let (name, kind, runtime) = (
                self.args[2].clone(),
                self.args[3].clone(),
                self.args[4].clone(),
            );
            let list = self.sims().entry(runtime).or_insert_with(|| json!([]));
            list.as_array_mut().unwrap().push(json!({
                "udid": udid, "name": name, "state": "Shutdown",
                "deviceTypeIdentifier": kind, "isAvailable": true,
            }));
            self.save();
            done(&format!("Created\n{udid}\n"), "", 0);
        }
        if self.starts(&["simctl", "rename"]) {
            let (udid, name) = (self.args[2].clone(), self.args[3].clone());
            self.device(&udid)
                .unwrap()
                .insert("name".into(), json!(name));
            self.save();
            done("", "", 0);
        }
        if self.starts(&["simctl", "delete"]) {
            let udid = self.args[2].clone();
            for list in self.sims().values_mut().filter_map(Value::as_array_mut) {
                list.retain(|d| d["udid"].as_str() != Some(&udid));
            }
            self.save();
            done("", "", 0);
        }
        if self.starts(&["simctl", "boot"]) {
            let udid = self.args[2].clone();
            self.device(&udid)
                .unwrap()
                .insert("state".into(), json!("Booted"));
            self.save();
            done("", "", 0);
        }
        if self.starts(&["simctl", "bootstatus"]) {
            done("Device already booted\n", "", 0);
        }
        if self.starts(&["simctl", "get_app_container"]) {
            let (udid, bundle) = (&self.args[2], &self.args[3]);
            let installed = self.state["apps"][udid]
                .as_array()
                .is_some_and(|apps| apps.iter().any(|a| a.as_str() == Some(bundle)));
            if installed {
                done(&format!("/fake/containers/{bundle}.app\n"), "", 0);
            }
            done(
                "",
                "An error was encountered processing the command (code=2)\n",
                2,
            );
        }
        let fake_json = || {
            let f = PathBuf::from(self.arg_after("--path").unwrap_or_default()).join("fake.json");
            fs::read_to_string(&f)
                .ok()
                .map(|t| serde_json::from_str::<Value>(&t).unwrap())
        };
        if self.starts(&["xcresulttool", "get", "test-results", "tests"]) {
            let Some(data) = fake_json() else {
                done("", "Error: result bundle not found\n", 1);
            };
            let tests = data.get("tests").cloned().unwrap_or(json!({}));
            done(&(dumps(&tests) + "\n"), "", 0);
        }
        if self.starts(&["xcresulttool", "get", "test-results", "activities"]) {
            let acts = fake_json()
                .and_then(|d| d.get("activities").cloned())
                .unwrap_or(json!({}));
            let id = self.arg_after("--test-id").unwrap_or_default();
            let Some(act) = acts.get(&id) else {
                done("", "Error: no activities\n", 1);
            };
            done(&(dumps(act) + "\n"), "", 0);
        }
        if self.starts(&["xcresulttool", "export", "attachments"]) {
            let dest = PathBuf::from(self.arg_after("--output-path").unwrap_or_default());
            let Some(entries) = fake_json().and_then(|d| d.get("attachments").cloned()) else {
                done("", "Error: no attachments\n", 1);
            };
            let mut manifest = Vec::new();
            for e in entries.as_array().cloned().unwrap_or_default() {
                let mut items = Vec::new();
                for a in e["attachments"].as_array().cloned().unwrap_or_default() {
                    let file = a["exportedFileName"].as_str().unwrap();
                    fs::write(dest.join(file), a["content"].as_str().unwrap_or_default()).unwrap();
                    let mut item = a.as_object().unwrap().clone();
                    item.remove("content");
                    items.push(Value::Object(item));
                }
                manifest.push(json!({
                    "testIdentifier": e["testIdentifier"],
                    "attachments": items,
                }));
            }
            fs::write(dest.join("manifest.json"), dumps(&Value::Array(manifest))).unwrap();
            done("", "", 0);
        }
        if self.args.first().map(String::as_str) == Some("simctl")
            && self.args.get(1).is_some_and(|a| {
                [
                    "install",
                    "uninstall",
                    "terminate",
                    "keychain",
                    "privacy",
                    "io",
                ]
                .contains(&a.as_str())
            })
        {
            self.match_rule("xcrun");
            done("", "", 0);
        }
        if self.starts(&["devicectl", "list", "devices"]) {
            let out = self.arg_after("--json-output").unwrap();
            let data = self.state.get("devicectl").cloned().unwrap_or(json!({}));
            fs::write(out, dumps(&data)).unwrap();
            done("", "", 0);
        }
        let name = self.name.clone();
        self.rules(&name)
    }

    fn simslim(&mut self) -> ! {
        if self.starts(&["on"]) {
            if self.state["slim_fail"].as_bool().unwrap_or(false) {
                done("simslim: boot timed out\n", "", 1);
            }
            let udid = self.args[1].clone();
            self.device(&udid)
                .unwrap()
                .insert("state".into(), json!("Booted"));
            self.save();
            done(&format!("SimSlim on: {udid}\n"), "", 0);
        }
        let name = self.name.clone();
        self.rules(&name)
    }

    fn xcodebuild(&mut self) -> ! {
        self.match_rule("xcodebuild");
        let xb = self.xcodebuild_state();
        if self.has("-version") {
            let out = xb["version"]
                .as_str()
                .unwrap_or("Xcode 26.0\nBuild version 17A324\n");
            done(out, "", 0);
        }
        if self.has("-list") {
            let Some(list) = xb.get("list") else {
                done("", "xcodebuild: error: no project\n", 66);
            };
            done(&(dumps(list) + "\n"), "", 0);
        }
        if self.has("-showBuildSettings") {
            let scheme = self.arg_after("-scheme").unwrap_or_default();
            let out = xb["settings"][&scheme].as_str().unwrap_or_default();
            done(out, "", if out.is_empty() { 65 } else { 0 });
        }
        let derived = PathBuf::from(self.arg_after("-derivedDataPath").unwrap_or_default())
            .join("Build")
            .join("Products");
        match self.args.first().map(String::as_str) {
            Some("build") => {
                let entry = self.take("build");
                let code = entry["code"].as_i64().unwrap_or(0) as i32;
                let app = entry
                    .get("app")
                    .filter(|a| !a.is_null())
                    .or_else(|| xb.get("app").filter(|a| !a.is_null()))
                    .cloned();
                if let (Some(app), 0) = (app, code) {
                    let sdk = if self.has("generic/platform=iOS") {
                        "iphoneos"
                    } else {
                        "iphonesimulator"
                    };
                    let config = self.arg_after("-configuration").unwrap_or_default();
                    let name = app["name"].as_str().unwrap_or_default();
                    let bundle = derived
                        .join(format!("{config}-{sdk}"))
                        .join(format!("{name}.app"));
                    write_plist(
                        &bundle.join("Info.plist"),
                        &[
                            ("CFBundleExecutable", name),
                            (
                                "CFBundleIdentifier",
                                app["bundle"].as_str().unwrap_or_default(),
                            ),
                        ],
                    );
                }
                let out = entry["out"].as_str().unwrap_or("** BUILD SUCCEEDED **\n");
                done(out, "", code);
            }
            Some("build-for-testing") => {
                let entry = self.take("build-for-testing");
                let code = entry["code"].as_i64().unwrap_or(0) as i32;
                if code == 0 {
                    let products = derived.clone();
                    fs::create_dir_all(&products).unwrap();
                    fs::write(
                        products.join("Runner_iphonesimulator.xctestrun"),
                        "xctestrun",
                    )
                    .unwrap();
                }
                let out = entry["out"]
                    .as_str()
                    .unwrap_or("** TEST BUILD SUCCEEDED **\n");
                done(out, "", code);
            }
            Some("test-without-building") => {
                let mut env: Vec<String> = std::env::vars()
                    .filter(|(k, _)| k.starts_with("TEST_RUNNER_"))
                    .map(|(k, v)| {
                        if k == "TEST_RUNNER_QA_ARG_SERVE_TOKEN" {
                            format!("{k}=<TOKEN>")
                        } else {
                            format!("{k}={v}")
                        }
                    })
                    .collect();
                env.sort();
                let mut row = vec![json!("env")];
                row.extend(env.into_iter().map(Value::String));
                self.log_call(&Value::Array(row));
                if self
                    .arg_after("-only-testing")
                    .is_some_and(|t| t.ends_with("/test_serve"))
                {
                    let ready = std::env::var("TEST_RUNNER_QA_ARG_SERVE_STATE").ok();
                    let token = std::env::var("TEST_RUNNER_QA_ARG_SERVE_TOKEN").unwrap();
                    self.serve(ready.as_deref(), &token, 0);
                }
                let entry = self.take("test");
                let results = std::env::var("TEST_RUNNER_QA_RESULTS_DIR").unwrap_or_default();
                if let Some(files) = entry["files"].as_object() {
                    for (rel, content) in files {
                        let target = Path::new(&results).join(rel);
                        fs::create_dir_all(target.parent().unwrap()).unwrap();
                        fs::write(target, content.as_str().unwrap_or_default()).unwrap();
                    }
                }
                if let Some(data) = entry.get("results") {
                    let bundle =
                        PathBuf::from(self.arg_after("-resultBundlePath").unwrap_or_default());
                    fs::create_dir_all(&bundle).unwrap();
                    fs::write(bundle.join("fake.json"), dumps(data)).unwrap();
                }
                let out = entry["out"].as_str().unwrap_or_default();
                done(out, "", entry["code"].as_i64().unwrap_or(0) as i32);
            }
            _ => {
                let name = self.name.clone();
                self.rules(&name)
            }
        }
    }

    /// 상주 실행기 흉내: POST마다 `state["serve"][경로]` 목록에서 앞의 응답을 돌려줘요.
    /// `/stop`이나 5초 동안 요청이 없으면 끝나요.
    fn serve(&self, ready_file: Option<&str>, token: &str, port: u16) -> ! {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        listener.set_nonblocking(true).unwrap();
        if let Some(ready) = ready_file {
            let port = listener.local_addr().unwrap().port();
            fs::write(ready, dumps(&json!({ "port": port, "token": token }))).unwrap();
        }
        let mut last = Instant::now();
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let stop = self.handle(stream, token);
                    last = Instant::now();
                    if stop {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if last.elapsed() > Duration::from_secs(5) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
        std::process::exit(0)
    }

    fn handle(&self, mut stream: TcpStream, token: &str) -> bool {
        stream.set_nonblocking(false).unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return false,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut lines = head.split("\r\n");
        let path = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        let header = |name: &str| {
            head.split("\r\n").skip(1).find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case(name)
                    .then(|| v.trim().to_string())
            })
        };
        let length: usize = header("Content-Length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        while buf.len() < header_end + length {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let body = String::from_utf8_lossy(&buf[header_end..(header_end + length).min(buf.len())])
            .into_owned();
        let ok_token = header("X-Qakit-Token").as_deref() == Some(token);
        let sent: Value =
            serde_json::from_str(if body.is_empty() { "{}" } else { &body }).unwrap_or(json!({}));
        self.log_call(&json!(["serve", path, sent, ok_token]));
        let mut current: Value = fs::read_to_string(self.state_file())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(json!({}));
        let serve = current
            .as_object_mut()
            .unwrap()
            .entry("serve")
            .or_insert_with(|| json!({}));
        let res = match serve.get_mut(&path).and_then(Value::as_array_mut) {
            Some(queue) if queue.len() > 1 => queue.remove(0),
            Some(queue) if !queue.is_empty() => queue[0].clone(),
            _ => json!({ "ok": true }),
        };
        fs::write(self.state_file(), Json::from_serde(&current).dumps(Some(1))).unwrap();
        let data = dumps(&res);
        let response = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",
            data.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
        path == "/stop"
    }

    fn xcodegen(&self) -> ! {
        let target = match self.arg_after("--spec") {
            Some(_) => PathBuf::from(self.arg_after("--project").unwrap_or_default())
                .join("QAScenarioRunner.xcodeproj"),
            None => std::env::current_dir().unwrap().join("QARunner.xcodeproj"),
        };
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("project.pbxproj"), "// fake\n").unwrap();
        done("", "", 0)
    }

    /// `./gradlew --console=plain :app:assembleDebug` → `state["gradle"]`: `{"out", "code", "apk": {"module", "variant", "id"}}`
    fn gradlew(&self) -> ! {
        let g = self.state.get("gradle").cloned().unwrap_or(json!({}));
        let code = g["code"].as_i64().unwrap_or(0) as i32;
        if let (Some(apk), 0) = (g.get("apk").filter(|a| a.is_object()), code) {
            let variant = apk["variant"].as_str().unwrap_or_default();
            let mut out = std::env::current_dir().unwrap();
            for part in apk["module"].as_str().unwrap_or_default().split(':') {
                out.push(part);
            }
            let out = out.join("build").join("outputs").join("apk").join(variant);
            fs::create_dir_all(&out).unwrap();
            fs::write(out.join(format!("app-{variant}.apk")), vec![0u8; 2048]).unwrap();
            let meta = json!({
                "variantName": variant,
                "applicationId": apk["id"],
                "elements": [{ "outputFile": format!("app-{variant}.apk") }],
            });
            fs::write(out.join("output-metadata.json"), dumps(&meta)).unwrap();
        }
        done(g["out"].as_str().unwrap_or("BUILD SUCCESSFUL\n"), "", code)
    }

    /// `adb forward tcp:0 tcp:<기기 포트>`는 빈 포트를 정해 기억하고, `am instrument`는 그 포트에서 상주 실행기가 돼요.
    fn adb_serve(&mut self) {
        let text = self.text();
        if text.contains("forward tcp:0 tcp:") {
            let port = TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let key = self.args.last().cloned().unwrap_or_default();
            let state = self.state.as_object_mut().unwrap();
            state
                .entry("forward")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .unwrap()
                .insert(key, json!(port));
            self.save();
            done(&format!("{port}\n"), "", 0);
        }
        if text.contains("shell am instrument") && text.contains("com.qakit.runner.ServeTest") {
            let token = self.arg_after("token").unwrap_or_default();
            let port = self.state["forward"]["tcp:7912"].as_u64().unwrap_or(0) as u16;
            self.serve(None, &token, port);
        }
    }
}

fn done(out: &str, err: &str, code: i32) -> ! {
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(out.as_bytes());
    let _ = stdout.flush();
    let mut stderr = std::io::stderr();
    let _ = stderr.write_all(err.as_bytes());
    std::process::exit(code)
}

/// 파이썬 `plistlib.dump`(XML, 키 정렬)와 같은 모양. 값은 글자뿐이에요.
fn write_plist(path: &Path, pairs: &[(&str, &str)]) {
    let mut pairs = pairs.to_vec();
    pairs.sort();
    let mut text = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n",
    );
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    for (k, v) in pairs {
        text.push_str(&format!(
            "\t<key>{}</key>\n\t<string>{}</string>\n",
            escape(k),
            escape(v)
        ));
    }
    text.push_str("</dict>\n</plist>\n");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn main() {
    let dir = PathBuf::from(std::env::var("QAKIT_FAKE_DIR").expect("QAKIT_FAKE_DIR"));
    let mut argv = std::env::args();
    let argv0 = argv.next().unwrap_or_default();
    let name = std::env::var("QAKIT_FAKE_NAME").unwrap_or_else(|_| {
        Path::new(&argv0)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let args: Vec<String> = argv.collect();
    let state = fs::read_to_string(dir.join("state.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(json!({}));
    let mut fake = Fake {
        dir,
        name: name.clone(),
        args,
        state,
    };
    let mut row = vec![json!(name)];
    row.extend(fake.args.iter().map(|a| json!(a)));
    fake.log_call(&Value::Array(row));

    let text = fake.text();
    match name.as_str() {
        "xcrun" => fake.xcrun(),
        "xcodebuild" => fake.xcodebuild(),
        "xcodegen" => fake.xcodegen(),
        "sysctl" => {
            let v = fake.state["sysctl"].as_str().unwrap_or("1").to_string();
            done(&format!("{v}\n"), "", 0)
        }
        "gradlew" => fake.gradlew(),
        "adb" if text.contains("forward tcp:0") || text.contains("am instrument") => {
            fake.adb_serve();
            fake.rules("adb")
        }
        "simslim" => fake.simslim(),
        other => {
            let other = other.to_string();
            fake.rules(&other)
        }
    }
}
