//! 앱 전체 설정 · 상태 (Swift `AppState` · `Recents`). 런처 · 작업공간 창 · 설정 · 메뉴 막대가 같이 봐요.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AnyWindowHandle, App, Entity, Global};
use qakit_core::jobs::Jobs;
use serde_json::{json, Value};

use crate::shell::{self, Registry};
use crate::updater::Updater;

/// 화면 크기 단계 (Swift `AppState.zoomSteps`, 50~200%).
pub const ZOOM_STEPS: [f32; 11] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

pub fn zoom_in(z: f32) -> f32 {
    ZOOM_STEPS
        .iter()
        .copied()
        .find(|s| *s > z + 0.001)
        .unwrap_or(z)
}

pub fn zoom_out(z: f32) -> f32 {
    ZOOM_STEPS
        .iter()
        .rev()
        .copied()
        .find(|s| *s < z - 0.001)
        .unwrap_or(z)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    Light,
    Dark,
    System,
}

impl ThemeChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
            ThemeChoice::System => "system",
        }
    }

    fn parse(s: &str) -> ThemeChoice {
        match s {
            "light" => ThemeChoice::Light,
            "dark" => ThemeChoice::Dark,
            _ => ThemeChoice::System,
        }
    }
}

/// 남겨 두는 설정 (`~/.qakit/app.json`). Swift 앱은 UserDefaults에 뒀어요.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub recents: Vec<String>,
    pub zoom: f32,
    pub show_status_item: bool,
    /// 시나리오 · AI · 녹화가 도는 중이면 창을 닫거나 끄기 전에 묻기
    pub confirm_when_busy: bool,
    pub theme: ThemeChoice,
    pub update_auto_check: bool,
    pub update_last_checked: Option<f64>,
    pub sidebar_collapsed: bool,
    /// 사이드바 시나리오 목록을 펼쳐 둘지 (쌓이면 길어져서 처음엔 접어요)
    pub sidebar_scenarios_open: bool,
    /// 시나리오 실행 옵션 (웹은 localStorage에 뒀어요): 앱 재사용 · 실패하면(`""` · `never` · `first`) · 사전 확인 · 실행하면 라이브 세션으로
    pub run_reuse: bool,
    pub run_stop: String,
    pub run_precheck: bool,
    pub run_go_live: bool,
    /// AI 대화 (웹 localStorage): 모델 · 추론 정도 · 맡기기 시간(분) · 확인한 경로 저장 · 앱 소스 읽기 · 맡기기 직접 터치
    pub ai_model: String,
    pub ai_effort: String,
    pub ai_minutes: i64,
    pub ai_save: bool,
    pub ai_read_source: bool,
    pub ai_direct_touch: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            recents: Vec::new(),
            zoom: 1.0,
            show_status_item: true,
            confirm_when_busy: true,
            theme: ThemeChoice::System,
            update_auto_check: true,
            update_last_checked: None,
            sidebar_collapsed: false,
            sidebar_scenarios_open: false,
            run_reuse: true,
            run_stop: String::new(),
            run_precheck: true,
            run_go_live: true,
            ai_model: String::new(),
            ai_effort: String::new(),
            ai_minutes: 10,
            ai_save: false,
            ai_read_source: true,
            ai_direct_touch: true,
        }
    }
}

impl Settings {
    pub fn file() -> PathBuf {
        qakit_core::base::home_dir().join(".qakit").join("app.json")
    }

    /// 파일이 없으면(처음 켬) Swift 앱이 기억한 최근 작업공간을 가져와요.
    pub fn load() -> Settings {
        match std::fs::read_to_string(Self::file())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            Some(v) => Self::from_json(&v),
            None => Settings {
                recents: qakit_core::ui_data::app_recent_workspaces()
                    .into_iter()
                    .take(shell::MAX_RECENTS)
                    .collect(),
                ..Settings::default()
            },
        }
    }

    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let b = |k: &str, def: bool| v.get(k).and_then(Value::as_bool).unwrap_or(def);
        Settings {
            recents: v
                .get("recents")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .take(shell::MAX_RECENTS)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default(),
            zoom: v
                .get("zoom")
                .and_then(Value::as_f64)
                .map(|z| (z as f32).clamp(0.5, 2.0))
                .unwrap_or(d.zoom),
            show_status_item: b("showStatusItem", d.show_status_item),
            confirm_when_busy: b("confirmWhenBusy", d.confirm_when_busy),
            theme: ThemeChoice::parse(v.get("theme").and_then(Value::as_str).unwrap_or("")),
            update_auto_check: b("updateAutoCheck", d.update_auto_check),
            update_last_checked: v.get("updateLastChecked").and_then(Value::as_f64),
            sidebar_collapsed: b("sidebarCollapsed", d.sidebar_collapsed),
            sidebar_scenarios_open: b("sidebarScenariosOpen", d.sidebar_scenarios_open),
            run_reuse: b("runReuse", d.run_reuse),
            run_stop: match v.get("runStop").and_then(Value::as_str) {
                Some(s @ ("never" | "first")) => s.to_string(),
                _ => String::new(),
            },
            run_precheck: b("runPrecheck", d.run_precheck),
            run_go_live: b("runGoLive", d.run_go_live),
            ai_model: match v.get("aiModel").and_then(Value::as_str) {
                Some(m @ ("opus" | "sonnet" | "haiku")) => m.to_string(),
                _ => String::new(),
            },
            ai_effort: match v.get("aiEffort").and_then(Value::as_str) {
                Some(e @ ("low" | "medium" | "high" | "xhigh" | "max")) => e.to_string(),
                _ => String::new(),
            },
            ai_minutes: v
                .get("aiMinutes")
                .and_then(Value::as_i64)
                .filter(|m| [3, 5, 10, 20, 30].contains(m))
                .unwrap_or(d.ai_minutes),
            ai_save: b("aiSave", d.ai_save),
            ai_read_source: b("aiReadSource", d.ai_read_source),
            ai_direct_touch: b("aiDirectTouch", d.ai_direct_touch),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "recents": self.recents,
            "zoom": self.zoom,
            "showStatusItem": self.show_status_item,
            "confirmWhenBusy": self.confirm_when_busy,
            "theme": self.theme.as_str(),
            "updateAutoCheck": self.update_auto_check,
            "updateLastChecked": self.update_last_checked,
            "sidebarCollapsed": self.sidebar_collapsed,
            "sidebarScenariosOpen": self.sidebar_scenarios_open,
            "runReuse": self.run_reuse,
            "runStop": self.run_stop,
            "runPrecheck": self.run_precheck,
            "runGoLive": self.run_go_live,
            "aiModel": self.ai_model,
            "aiEffort": self.ai_effort,
            "aiMinutes": self.ai_minutes,
            "aiSave": self.ai_save,
            "aiReadSource": self.ai_read_source,
            "aiDirectTouch": self.ai_direct_touch,
        })
    }

    pub fn save(&self) {
        let f = Self::file();
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = serde_json::to_string_pretty(&self.to_json()).unwrap_or_default();
        let _ = std::fs::write(f, text + "\n");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Cli,
    Skills,
    Check,
}

/// `qakit doctor --system --json`의 한 줄 (R11).
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub key: String,
    pub name: String,
    pub need: String,
    pub detail: String,
    pub hint: String,
    pub ok: bool,
    /// 도구가 제한 시간 안에 답하지 않아 확인 못 함 (없는 것과 달라요)
    pub unknown: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Checks {
    pub running: bool,
    pub rows: Vec<Check>,
    pub error: Option<String>,
}

impl Checks {
    /// 없는 필수 도구 (확인 못 한 것은 빼고)
    pub fn problems(&self) -> usize {
        self.rows
            .iter()
            .filter(|c| !c.ok && !c.unknown && c.need == "필수")
            .count()
    }

    /// 확인 못 한 필수 항목
    pub fn unknowns(&self) -> usize {
        self.rows
            .iter()
            .filter(|c| c.unknown && c.need == "필수")
            .count()
    }

    pub fn parse(stdout: &str) -> Option<Vec<Check>> {
        let v: Value = serde_json::from_str(stdout.trim()).ok()?;
        let s = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Some(
            v.get("checks")?
                .as_array()?
                .iter()
                .map(|r| Check {
                    key: s(r, "key"),
                    name: s(r, "name"),
                    need: s(r, "need"),
                    detail: s(r, "detail"),
                    hint: s(r, "hint"),
                    ok: r.get("ok").and_then(Value::as_bool).unwrap_or(false),
                    unknown: r.get("unknown").and_then(Value::as_bool).unwrap_or(false),
                })
                .collect(),
        )
    }
}

/// 앱 전체 상태. 바뀌면 `cx.notify()`로 보는 화면이 다시 그려요.
pub struct AppModel {
    pub settings: Settings,
    pub windows: Registry<AnyWindowHandle>,
    /// 작업공간 창의 작업 (종료 확인 · 끌 때 정리).
    pub jobs: HashMap<PathBuf, Arc<Jobs>>,
    /// 작업공간 창의 기기 화면 줄기 · 녹화 (끌 때 정리, R24 · D-24).
    pub devices: HashMap<PathBuf, crate::screens::live::Device>,
    /// 작업공간 → "시나리오 실행 중: home-01" 같은 문구 (메뉴 막대 · 종료 확인).
    pub busy: BTreeMap<PathBuf, String>,
    pub launcher: Option<AnyWindowHandle>,
    pub settings_window: Option<AnyWindowHandle>,
    pub settings_tab: SettingsTab,
    pub checks: Checks,
    pub updater: Updater,
}

impl AppModel {
    pub fn new() -> AppModel {
        AppModel {
            settings: Settings::load(),
            windows: Registry::default(),
            jobs: HashMap::new(),
            devices: HashMap::new(),
            busy: BTreeMap::new(),
            launcher: None,
            settings_window: None,
            settings_tab: SettingsTab::General,
            checks: Checks::default(),
            updater: Updater::default(),
        }
    }

    pub fn add_recent(&mut self, path: &Path) {
        shell::add_recent(&mut self.settings.recents, &path.display().to_string());
        self.settings.save();
    }

    pub fn remove_recent(&mut self, path: &str) {
        shell::remove_recent(&mut self.settings.recents, path);
        self.settings.save();
    }

    /// 지금 도는 것들 ("창 제목: 문구").
    pub fn busy_lines(&self) -> Vec<String> {
        self.busy
            .iter()
            .map(|(p, b)| format!("{}: {b}", shell::workspace_title(p)))
            .collect()
    }
}

pub struct Model(pub Entity<AppModel>);

impl Global for Model {}

pub fn model(cx: &App) -> Entity<AppModel> {
    cx.global::<Model>().0.clone()
}

/// `jobs.busy()` 결과를 메뉴 막대 문구로 (Swift `checkBusy`).
pub fn busy_text(busy: &qakit_core::py::Json) -> Option<String> {
    let mut parts = Vec::new();
    if busy.get("run").is_some_and(|v| v.truthy()) {
        let name = busy
            .get("runArgs")
            .and_then(|a| match a {
                qakit_core::py::Json::List(items) => items.get(1).and_then(|x| x.as_str()),
                _ => None,
            })
            .map(|n| format!(": {n}"))
            .unwrap_or_default();
        parts.push(format!("시나리오 실행 중{name}"));
    }
    if busy.get("ai").is_some_and(|v| v.truthy()) {
        let goal = busy
            .get_str("aiGoal")
            .map(|g| format!(": {}", g.chars().take(30).collect::<String>()))
            .unwrap_or_default();
        parts.push(format!("AI 작업 중{goal}"));
    }
    if busy.get("record").is_some_and(|v| v.truthy()) {
        parts.push("녹화 중".into());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_clamp_at_ends() {
        assert_eq!(zoom_in(1.0), 1.1);
        assert_eq!(zoom_out(1.0), 0.9);
        assert_eq!(zoom_in(2.0), 2.0);
        assert_eq!(zoom_out(0.5), 0.5);
        assert_eq!(zoom_in(1.05), 1.1);
    }

    #[test]
    fn settings_round_trip_and_defaults() {
        let s = Settings {
            recents: vec!["/a".into(), "/b".into()],
            zoom: 1.25,
            show_status_item: false,
            confirm_when_busy: false,
            theme: ThemeChoice::Dark,
            update_auto_check: false,
            update_last_checked: Some(12.5),
            sidebar_collapsed: true,
            sidebar_scenarios_open: true,
            run_reuse: false,
            run_stop: "first".into(),
            run_precheck: false,
            run_go_live: false,
            ai_model: "sonnet".into(),
            ai_effort: "high".into(),
            ai_minutes: 20,
            ai_save: true,
            ai_read_source: false,
            ai_direct_touch: false,
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        assert_eq!(Settings::from_json(&json!({})), Settings::default());
        assert_eq!(Settings::from_json(&json!({"zoom": 9})).zoom, 2.0);
    }

    #[test]
    fn checks_count_required_problems_only() {
        let out = r#"{"checks":[
            {"key":"xcode","name":"Xcode","need":"필수","detail":"","hint":"","ok":true},
            {"key":"xcodegen","name":"XcodeGen","need":"필수","detail":"없음","hint":"brew install xcodegen","ok":false},
            {"key":"sim","name":"시뮬레이터","need":"필수","detail":"","hint":"","ok":false,"unknown":true},
            {"key":"adb","name":"adb","need":"안드로이드","detail":"","hint":"","ok":false}
        ],"problems":1}"#;
        let checks = Checks {
            rows: Checks::parse(out).unwrap(),
            ..Checks::default()
        };
        assert_eq!(checks.problems(), 1);
        assert_eq!(checks.unknowns(), 1);
        assert!(Checks::parse("not json").is_none());
    }

    #[test]
    fn busy_text_like_swift_app() {
        use qakit_core::py::Json;
        let b = Json::loads(
            r#"{"run":true,"runArgs":["qakit run","home-01"],"ai":true,"aiGoal":"가나다라마바사아자차가나다라마바사아자차가나다라마바사아자차카타","record":false}"#,
        )
        .unwrap();
        assert_eq!(
            busy_text(&b).as_deref(),
            Some("시나리오 실행 중: home-01 · AI 작업 중: 가나다라마바사아자차가나다라마바사아자차가나다라마바사아자차")
        );
        let idle =
            Json::loads(r#"{"run":false,"runArgs":null,"ai":false,"aiGoal":null,"record":false}"#)
                .unwrap();
        assert_eq!(busy_text(&idle), None);
    }
}
