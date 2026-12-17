//! 명령 트리 표 (`lib/qakit/90_update_main.py` `main()`의 argparse 정의와 같은 이름 · 기본값 · 자리, R3 · D-7).
//!
//! 이 표 하나로 clap 트리를 만들고([`crate::args`]), argparse 규칙 검사와 결과(Namespace) 모양도 이 표를 따라요.

use serde_json::{json, Value};

/// 값 하나의 형(argparse `type=`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Str,
    Int,
    Float,
}

/// 옵션이 하는 일(argparse `action=` · `nargs=`).
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// `store_true`
    True,
    /// `store_false`
    False,
    /// `store_const`
    Const(&'static str),
    /// 값 하나(`nargs=None`)
    Value(Ty),
    /// `append`
    Append,
    /// 값을 생략하면 `const`(`nargs="?"`)
    Optional(&'static str),
}

/// 기본값. argparse `default=argparse.SUPPRESS`는 결과에 그 이름을 넣지 않아요.
#[derive(Clone, Debug, PartialEq)]
pub enum Default {
    Suppress,
    Value(Value),
}

#[derive(Clone, Debug)]
pub struct Opt {
    /// clap 인자 id. 같은 명령 안에서 겹치지 않아요.
    pub id: &'static str,
    pub dest: &'static str,
    pub longs: Vec<&'static str>,
    pub short: Option<char>,
    pub kind: Kind,
    pub default: Default,
    pub choices: Option<Vec<&'static str>>,
    pub required: bool,
    pub help: &'static str,
}

/// 자리 인자의 개수(argparse `nargs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nargs {
    One,
    Optional,
    Star,
    Plus,
}

#[derive(Clone, Debug)]
pub struct Pos {
    pub dest: &'static str,
    pub nargs: Nargs,
    pub choices: Option<Vec<&'static str>>,
    pub default: Value,
}

#[derive(Clone, Debug)]
pub struct Cmd {
    pub name: &'static str,
    /// argparse `set_defaults(func=...)`의 함수 이름. 결과의 `func`예요.
    pub func: Option<&'static str>,
    pub help: &'static str,
    pub opts: Vec<Opt>,
    pub pos: Option<Pos>,
    /// 함께 쓸 수 없는 옵션 id 묶음과 그중 하나가 꼭 있어야 하는지.
    pub groups: Vec<(Vec<&'static str>, bool)>,
    /// 하위 명령과 그 이름을 담을 dest.
    pub subs: Vec<Cmd>,
    pub sub_dest: Option<&'static str>,
    pub hidden: bool,
}

impl Cmd {
    fn new(name: &'static str, func: &'static str, help: &'static str) -> Self {
        Cmd {
            name,
            func: Some(func),
            help,
            opts: Vec::new(),
            pos: None,
            groups: Vec::new(),
            subs: Vec::new(),
            sub_dest: None,
            hidden: false,
        }
    }

    fn opt(mut self, opt: Opt) -> Self {
        self.opts.push(opt);
        self
    }

    fn pos(mut self, dest: &'static str, nargs: Nargs) -> Self {
        let default = if nargs == Nargs::Star {
            json!([])
        } else {
            Value::Null
        };
        self.pos = Some(Pos {
            dest,
            nargs,
            choices: None,
            default,
        });
        self
    }

    fn group(mut self, ids: &[&'static str], required: bool) -> Self {
        self.groups.push((ids.to_vec(), required));
        self
    }

    pub fn find_short(&self, short: char) -> Option<&Opt> {
        self.opts.iter().find(|o| o.short == Some(short))
    }

    pub fn sub(&self, name: &str) -> Option<&Cmd> {
        self.subs.iter().find(|c| c.name == name)
    }
}

/// `--이름` 옵션. dest는 argparse처럼 `-`를 `_`로 바꾼 이름이에요.
fn long(name: &'static str, kind: Kind) -> Opt {
    let dest: &'static str = Box::leak(name.replace('-', "_").into_boxed_str());
    let default = match kind {
        Kind::True => Default::Value(json!(false)),
        Kind::False => Default::Value(json!(true)),
        _ => Default::Value(Value::Null),
    };
    Opt {
        id: name,
        dest,
        longs: vec![name],
        short: None,
        kind,
        default,
        choices: None,
        required: false,
        help: "",
    }
}

impl Opt {
    fn short(mut self, c: char) -> Self {
        self.short = Some(c);
        self
    }

    fn dest(mut self, dest: &'static str) -> Self {
        self.dest = dest;
        self
    }

    fn default(mut self, value: Value) -> Self {
        self.default = Default::Value(value);
        self
    }

    fn suppress(mut self) -> Self {
        self.default = Default::Suppress;
        self
    }

    fn choices(mut self, choices: &[&'static str]) -> Self {
        self.choices = Some(choices.to_vec());
        self
    }

    fn required(mut self) -> Self {
        self.required = true;
        self
    }
}

fn flag(name: &'static str) -> Opt {
    long(name, Kind::True)
}

fn text(name: &'static str) -> Opt {
    long(name, Kind::Value(Ty::Str))
}

fn int(name: &'static str, default: i64) -> Opt {
    long(name, Kind::Value(Ty::Int)).default(json!(default))
}

/// `doctor --timeout`의 기본값 (`30_setup.py` `DOCTOR_TIMEOUT`).
pub const DOCTOR_TIMEOUT: i64 = 20;

const BUILD_CHOICES: &[&str] = &["debug", "release"];
const ORIENTATIONS: &[&str] = &["landscape", "portrait", "auto"];

/// 명령 앞뒤 어디에 써도 되는 `--build` · `--device` · `--slim` · `--no-slim` (하위 명령 쪽, 기본값 SUPPRESS).
fn with_anywhere_options(cmd: Cmd) -> Cmd {
    cmd.opt(text("build").choices(BUILD_CHOICES).suppress())
        .opt(long("device", Kind::Optional("select")).suppress())
        .opt(flag("slim").suppress())
        .opt(long("no-slim", Kind::False).dest("slim").suppress())
}

/// qakit 명령 트리 전체.
pub fn qakit() -> Cmd {
    let top = Cmd {
        name: "qakit",
        func: None,
        help: "AI용 XCUITest 도구",
        opts: vec![
            text("workspace").short('w'),
            text("app"),
            text("build").choices(BUILD_CHOICES),
            long("device", Kind::Optional("select")),
            flag("slim").default(Value::Null),
            long("no-slim", Kind::False)
                .dest("slim")
                .default(Value::Null),
            text("secrets"),
        ],
        pos: None,
        groups: Vec::new(),
        subs: Vec::new(),
        sub_dest: Some("command"),
        hidden: false,
    };

    let subs = vec![
        Cmd::new("init", "cmd_init", "작업공간 생성")
            .pos("project", Nargs::One)
            .opt(text("name"))
            .opt(text("dir"))
            .opt(text("scheme"))
            .opt(text("simulator"))
            .opt(flag("force"))
            .opt(flag("in-project"))
            .opt(flag("git-exclude"))
            .opt(flag("worktree"))
            .opt(text("worktree-dir"))
            .opt(text("branch"))
            .opt(text("base")),
        Cmd::new(
            "install-skill",
            "cmd_install_skill",
            "AI 스킬(Claude Code·Codex)과 qakit 명령 설치",
        )
        .opt(flag("uninstall")),
        Cmd::new("serve", "cmd_serve", "상주 실행기")
            .opt(flag("stop"))
            .opt(flag("status"))
            .opt(int("idle", 1800))
            .opt(flag("no-launch"))
            .group(&["stop", "status"], false),
        Cmd::new("do", "cmd_do", "시나리오 단계 하나를 바로 실행")
            .pos("step", Nargs::Plus)
            .opt(flag("force"))
            .opt(flag("no-record"))
            .opt(text("title"))
            .opt(long("tag", Kind::Append))
            .opt(text("start"))
            .opt(int("timeout", 120))
            .opt(long("settle", Kind::Value(Ty::Float)).default(json!(0.5))),
        Cmd::new("touch", "cmd_touch", "시뮬레이터에 터치 신호를 직접 넣기")
            .pos("action", Nargs::Plus),
        Cmd::new("coverage", "cmd_coverage", "앱 ID 중 시나리오가 쓰는 것")
            .opt(flag("unused"))
            .opt(flag("json")),
        {
            let mut mcp = Cmd::new("mcp", "cmd_mcp", "MCP 서버 (stdio)")
                .pos("action", Nargs::Optional)
                .opt(flag("claude"))
                .opt(flag("codex"));
            if let Some(pos) = mcp.pos.as_mut() {
                pos.choices = Some(vec!["serve", "install"]);
                pos.default = json!("serve");
            }
            mcp
        },
        Cmd::new("ui", "cmd_ui", "결과 보기 + 시뮬레이터 라이브 화면")
            .opt(int("port", 0))
            .opt(flag("no-open")),
        Cmd::new("show", "cmd_show", "시뮬레이터 화면을 띄우고 앱 실행").opt(flag("no-launch")),
        Cmd::new("update", "cmd_update", "도구를 최신 버전으로 받기").opt(flag("check")),
        Cmd::new("doctor", "cmd_doctor", "환경 점검")
            .opt(flag("system"))
            .opt(flag("json"))
            .opt(int("timeout", DOCTOR_TIMEOUT)),
        Cmd::new(
            "build-app",
            "cmd_build_app",
            "대상 앱 빌드 + 설치 + 권한 허용",
        ),
        Cmd::new("swiftui-ids", "cmd_swiftui_ids", "SwiftUI ID 삽입 도구")
            .opt(flag("list"))
            .opt(flag("insert"))
            .opt(flag("restore"))
            .group(&["list", "insert", "restore"], true),
        Cmd::new("sync", "cmd_sync", "앱 변경 반영")
            .opt(flag("rebuild"))
            .opt(flag("skip-build")),
        Cmd::new(
            "worktree-update",
            "cmd_worktree_update",
            "QA 워크트리를 최신 커밋으로",
        )
        .opt(text("from").dest("base"))
        .opt(flag("check")),
        Cmd::new(
            "gen-ids",
            "cmd_gen_ids",
            "앱 소스에서 ID 상수(QAIDs.swift) 생성",
        )
        .opt(flag("verify")),
        Cmd::new("dump-ui", "cmd_dump_ui", "화면 구조를 텍스트로 저장")
            .opt(flag("attach"))
            .opt(long("settle", Kind::Value(Ty::Float)).default(json!(3)))
            .opt(text("wait-id"))
            .opt(flag("print")),
        Cmd::new("test", "cmd_test", "UI 테스트 실행")
            .pos("filters", Nargs::Star)
            .opt(flag("reset")),
        Cmd::new("run", "cmd_run", "시나리오 파일(.qa.yml) 실행")
            .pos("scenario", Nargs::Star)
            .opt(long("tag", Kind::Append))
            .opt(long("exclude-tag", Kind::Append))
            .opt(text("junit"))
            .opt(flag("precheck"))
            .opt(flag("no-precheck"))
            .opt(flag("reset"))
            .opt(flag("fail-fast"))
            .opt(flag("keep-going"))
            .opt(flag("no-check"))
            .opt(text("bench"))
            .opt(flag("no-profile"))
            .opt(long("var", Kind::Append))
            .opt(flag("serve"))
            .opt(flag("no-serve"))
            .opt(int("timeout", 600))
            .opt(flag("reuse-app"))
            .opt(
                text("video")
                    .choices(&["fail", "always", "off"])
                    .default(json!("fail")),
            )
            .group(&["precheck", "no-precheck"], false)
            .group(&["fail-fast", "keep-going"], false)
            .group(&["serve", "no-serve"], false),
        Cmd::new("check", "cmd_check", "시나리오 형식·ID 정적 검사").pos("scenarios", Nargs::Star),
        Cmd::new("save", "cmd_save", "결과물 목록·해시 기록").opt(text("message").short('m')),
        Cmd::new("restore", "cmd_restore", "AI 없이 복구")
            .opt(text("from").dest("from_name"))
            .opt(text("to"))
            .opt(flag("force")),
        Cmd::new("readme", "cmd_readme", "QA 폴더 README.md의 QA 목록 갱신"),
        Cmd::new("history", "cmd_history", "실행 기록 보기")
            .opt(
                Opt {
                    longs: vec![],
                    ..int("n", 20)
                }
                .short('n'),
            )
            .opt(text("test")),
        Cmd::new("summarize", "cmd_summarize", "실패 원인 요약").pos("xcresult", Nargs::Optional),
        android(),
    ];

    let mut top = top;
    top.subs = subs.into_iter().map(with_anywhere_options).collect();
    top
}

fn android() -> Cmd {
    let avd = || text("avd");
    let mut rotate = Cmd::new(
        "rotate",
        "cmd_android_rotate",
        "실행 중인 에뮬레이터 화면 방향 바꾸기",
    )
    .pos("orientation", Nargs::One)
    .opt(avd());
    if let Some(pos) = rotate.pos.as_mut() {
        pos.choices = Some(ORIENTATIONS.to_vec());
    }
    let subs = vec![
        Cmd::new(
            "setup",
            "cmd_android_setup",
            "JDK 17·SDK·에뮬레이터·AVD 설치",
        )
        .opt(avd())
        .opt(text("image"))
        .opt(text("device-profile").default(json!("pixel_7"))),
        Cmd::new(
            "doctor",
            "cmd_android_doctor",
            "안드로이드 도구·AVD·연결된 기기 점검",
        )
        .opt(int("timeout", DOCTOR_TIMEOUT)),
        Cmd::new("boot", "cmd_android_boot", "에뮬레이터 띄우기")
            .opt(avd())
            .opt(flag("headless"))
            .opt(text("orientation").short('o').choices(ORIENTATIONS))
            .opt(long("landscape", Kind::Const("landscape")).dest("orientation")),
        rotate,
        Cmd::new(
            "screen",
            "cmd_android_screen",
            "지금 화면의 앱·Activity·Fragment",
        )
        .opt(avd())
        .opt(flag("json")),
        Cmd::new("dump", "cmd_android_dump", "지금 화면 구조를 텍스트로")
            .opt(avd())
            .opt(text("package"))
            .opt(long("settle", Kind::Value(Ty::Float)).default(json!(0)))
            .opt(text("out").short('o'))
            .opt(flag("print"))
            .opt(flag("json")),
        Cmd::new(
            "logs",
            "cmd_android_logs",
            "앱 로그 · 크래시·ANR · 네트워크 요약",
        )
        .opt(avd())
        .opt(text("package"))
        .opt(text("since"))
        .opt(int("lines", 300).short('n'))
        .opt(flag("follow").short('f'))
        .opt(text("level").choices(&["V", "D", "I", "W", "E", "F"]))
        .opt(text("grep"))
        .opt(flag("crash"))
        .opt(flag("net"))
        .opt(flag("json"))
        .opt(text("build").choices(BUILD_CHOICES).suppress()),
        {
            let mut frames = Cmd::new(
                "frames",
                "cmd_android_frames",
                "(qakit ui 내부용) 실행기 화면 프레임 받기",
            )
            .opt(long("port", Kind::Value(Ty::Int)).required());
            frames.hidden = true;
            frames
        },
    ];
    Cmd {
        name: "android",
        func: None,
        help: "안드로이드: SDK·에뮬레이터 설치, 점검, 부팅, 화면 파악, 로그",
        opts: Vec::new(),
        pos: None,
        groups: Vec::new(),
        subs,
        sub_dest: Some("android_command"),
        hidden: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_per_command() {
        fn walk(cmd: &Cmd) {
            let mut ids: Vec<&str> = cmd.opts.iter().map(|o| o.id).collect();
            ids.sort();
            let before = ids.len();
            ids.dedup();
            assert_eq!(before, ids.len(), "{} 옵션 id가 겹쳐요", cmd.name);
            cmd.subs.iter().for_each(walk);
        }
        walk(&qakit());
    }
}
