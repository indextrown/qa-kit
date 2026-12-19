//! 작업공간 창 (R14 · R24 · R32): 사이드바(QA · 시나리오 · 결과), 머리 줄(위치 · 실행 중 · 테마), 작업공간 바꾸기,
//! QA 브랜치 최신화, 닫기 확인. 사이드바는 시나리오 중심(시나리오 · 결과 · 커버리지)과 기기 카드예요.
//! 시나리오 · 커버리지 · 편집 · 재현 결과 본문은 `screens`(8단계), 손으로 기록 · AI(9단계).
//! 실시간 화면 줄기 · 녹화는 창이 하나씩 가지고, 닫으면 모두 끝내요(R24, D-24).
//!
//! 웹 화면의 `Layout.tsx` · `WorkspaceSwitch.tsx` · `WorktreePanel.tsx`와 Swift `WorkspaceWindow`가 하던 일이에요.
//! HTTP 서버 없이 `qakit-core`를 같은 프로세스에서 불러요(D-8).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    div, prelude::*, px, App, Context, ElementId, Entity, FontWeight, PromptLevel, SharedString,
    WeakEntity, Window, WindowId,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::sidebar::{
    Sidebar, SidebarFooter, SidebarGroup, SidebarHeader, SidebarItem, SidebarMenu, SidebarMenuItem,
};
use gpui_component::{
    h_flex, v_flex, ActiveTheme, Collapsible, Disableable, IconName, Sizable, WindowExt,
};
use qakit_core::base::{Overrides, Workspace};
use qakit_core::jobs::Jobs;
use qakit_core::py::Json;

use crate::device_card::{self, DevState, RealDevice};
use crate::live::feed::DeviceFeed;
use crate::screens::ai::AiView;
use crate::screens::ai_log::AiLogView;
use crate::screens::ai_session::AiSessionView;
use crate::screens::coverage::CoverageView;
use crate::screens::editor::EditorView;
use crate::screens::live::{Device, LiveView};
use crate::screens::model::ScenarioRow;
use crate::screens::panels::JobWatch;
use crate::screens::results::{ResultKind, ResultsView};
use crate::screens::run_detail::RunDetailView;
use crate::screens::runs::RunsView;
use crate::screens::scenarios::ScenariosView;
use crate::screens::side::{self, SideTree};
use crate::screens::status::{self, State};
use crate::screens::Nav;
use crate::state::{busy_text, model, ThemeChoice};
use crate::{shell, OpenFolder, OpenRecent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// 시나리오 목록 · 실행 · 새 시나리오 (앱의 중심)
    Scenarios,
    /// 손으로 눌러 단계를 기록 → 시나리오로 (웹의 "라이브 세션", 시나리오에서 들어가요)
    Live,
    /// AI로 기록 (시나리오로 · 대화 · 맡기기, 시나리오에서 들어가요)
    Ai,
    /// 편집기 (코드로 쓰기 · 파일 편집, 시나리오에서 들어가요)
    Edit,
    /// 결과 (시나리오 실행 · AI 세션)
    Runs,
    Coverage,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Page::Scenarios => "시나리오",
            Page::Live => "손으로 기록",
            Page::Ai => "AI로 기록",
            Page::Edit => "편집",
            Page::Runs => "결과",
            Page::Coverage => "커버리지",
        }
    }

    fn icon(self) -> gpui_component::Icon {
        match self {
            Page::Scenarios => crate::screens::lucide("list-checks"),
            Page::Live => crate::screens::lucide("hand"),
            Page::Ai => IconName::Bot.into(),
            Page::Edit => crate::screens::lucide("file-code"),
            Page::Runs => crate::screens::lucide("clock"),
            Page::Coverage => IconName::ChartPie.into(),
        }
    }

    /// 사이드바에서 밝게 보일 항목 (메뉴에 없는 화면은 들어온 곳).
    fn menu_item(self) -> Page {
        match self {
            Page::Live | Page::Ai | Page::Edit => Page::Scenarios,
            p => p,
        }
    }
}

/// 사이드바: 시나리오가 중심이에요. 손으로 · AI로 · 코드로 기록은 시나리오의 "새 시나리오"에서 들어가고,
/// 만든 방법은 태그로 남아요 (사용자 결정 — 재현 / AI로 나누지 않음).
/// 사이드바 목록 한 칸: 메뉴 묶음 또는 시나리오 묶음 칸 (`Sidebar`는 한 종류만 받아서 묶어요).
#[derive(Clone)]
enum SideItem {
    Menu(SidebarGroup<SidebarMenu>),
    Tree(SideTree),
}

impl Collapsible for SideItem {
    fn collapsed(self, collapsed: bool) -> Self {
        match self {
            SideItem::Menu(g) => SideItem::Menu(g.collapsed(collapsed)),
            SideItem::Tree(t) => SideItem::Tree(t.collapsed(collapsed)),
        }
    }

    fn is_collapsed(&self) -> bool {
        match self {
            SideItem::Menu(g) => g.is_collapsed(),
            SideItem::Tree(t) => t.is_collapsed(),
        }
    }
}

impl SidebarItem for SideItem {
    fn render(
        self,
        id: impl Into<ElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        match self {
            SideItem::Menu(g) => SidebarItem::render(g, id, window, cx).into_any_element(),
            SideItem::Tree(t) => SidebarItem::render(t, id, window, cx).into_any_element(),
        }
    }
}

/// 시나리오 목록 (사이드바 묶음 · 실패 수).
fn scenario_rows(ws: &Workspace) -> Vec<ScenarioRow> {
    let list: Vec<Json> = qakit_core::ui_data::ui_scenarios(ws)
        .iter()
        .map(|s| s.to_json())
        .collect();
    crate::screens::model::parse_scenarios(&list)
}

const GROUPS: [(&str, &[Page]); 2] = [
    ("QA", &[Page::Scenarios, Page::Runs]),
    ("분석", &[Page::Coverage]),
];

/// 화면들 (작업공간을 읽은 뒤 만들어요).
struct Screens {
    live: Entity<LiveView>,
    ai: Entity<AiView>,
    /// 결과 (시나리오 실행 · AI 세션 목록을 품어요)
    results: Entity<ResultsView>,
    /// 결과에서 연 지난 AI 세션
    ai_session: Option<Entity<AiSessionView>>,
    scenarios: Entity<ScenariosView>,
    coverage: Entity<CoverageView>,
    editor: Entity<EditorView>,
    /// 결과에서 연 실행 상세
    detail: Option<Entity<RunDetailView>>,
}

enum Load {
    Loading,
    Failed(String),
    Ready,
}

pub struct WorkspaceView {
    path: PathBuf,
    overrides: Overrides,
    load: Load,
    ws: Option<Workspace>,
    info: Json,
    jobs: Option<Arc<Jobs>>,
    /// 기기를 준비하는 중이거나 못 했을 때의 문구.
    device_note: Option<String>,
    page: Page,
    busy: Option<String>,
    worktree: Entity<WorktreePanel>,
    /// 닫기를 확인했어요 (다시 묻지 않아요).
    close_confirmed: bool,
    screens: Option<Screens>,
    /// 기기 화면 · 녹화 (시뮬레이터 · 에뮬레이터일 때)
    device: Option<Device>,
    watch: Option<Entity<JobWatch>>,
    /// 작업이 고른 시뮬레이터 udid · 에뮬레이터 serial
    udid: Option<String>,
    /// 사이드바 기기 카드
    dev_state: Option<DevState>,
    real_devices: Vec<RealDevice>,
    booting: bool,
    /// 재현 결과 배지: 마지막 실행이 실패한 시나리오 수 (실행 환경 문제는 빼요)
    failing: usize,
    /// 사이드바 시나리오 묶음 (5초마다 · 실행이 끝나면 다시 읽어요)
    side_rows: Vec<ScenarioRow>,
    /// 사람이 펼치거나 접은 사이드바 묶음
    side_open: HashMap<String, bool>,
    /// 지금 도는 실행의 시나리오 이름
    run_names: Vec<String>,
    /// 다시 열 때마다 올려요 (옛 주기 일을 멈추려고).
    load_gen: u64,
}

impl WorkspaceView {
    pub fn new(
        path: PathBuf,
        overrides: Overrides,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let worktree = cx.new(|cx| WorktreePanel::new(window, cx));
        let weak = cx.entity().downgrade();
        let id = window.window_handle().window_id();
        VIEWS.with(|v| v.borrow_mut().insert(id, weak.clone()));
        window.on_window_should_close(cx, move |window, cx| should_close(&weak, window, cx));
        cx.observe(&model(cx), |_, _, cx| cx.notify()).detach();
        cx.observe_window_appearance(window, |_, _, cx| {
            if model(cx).read(cx).settings.theme == ThemeChoice::System {
                crate::apply_look(cx);
            }
        })
        .detach();
        let mut view = WorkspaceView {
            path,
            overrides,
            load: Load::Loading,
            ws: None,
            info: Json::Null,
            jobs: None,
            device_note: None,
            page: Page::Scenarios,
            busy: None,
            worktree,
            close_confirmed: false,
            screens: None,
            device: None,
            watch: None,
            udid: None,
            dev_state: None,
            real_devices: Vec::new(),
            booting: false,
            failing: 0,
            side_rows: Vec::new(),
            side_open: HashMap::new(),
            run_names: Vec::new(),
            load_gen: 0,
        };
        view.start_load(window, cx);
        view
    }

    fn title(&self) -> String {
        match self.info.get("name").and_then(Json::as_str) {
            Some(name) => name.to_string(),
            None => shell::workspace_title(&self.path),
        }
    }

    /// 작업공간 읽기는 슬림 시뮬레이터를 만들 수도 있어 백그라운드에서 해요.
    fn start_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load = Load::Loading;
        self.load_gen += 1;
        let (path, o) = (self.path.clone(), self.overrides.clone());
        let task = cx.background_executor().spawn(async move {
            let ws =
                qakit_core::base::find_workspace_with(Some(&path.display().to_string()), &path, &o)
                    .map_err(|f| match &f.hint {
                        Some(h) => format!("{}\n{h}", f.msg),
                        None => f.msg.clone(),
                    })?;
            qakit_core::ui_data::register_workspace(&ws);
            let info = qakit_core::ui_data::ui_info(&ws);
            Ok::<_, String>((ws, info))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| this.loaded(result, window, cx));
        })
        .detach();
    }

    fn loaded(
        &mut self,
        result: Result<(Workspace, Json), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (ws, info) = match result {
            Ok(r) => r,
            Err(e) => {
                self.load = Load::Failed(e);
                cx.notify();
                return;
            }
        };
        let name = info.get("name").map(Json::py_str).unwrap_or_default();
        window.set_window_title(&format!("{name} — {}", shell::tilde(&self.path)));
        model(cx).update(cx, |m, cx| {
            m.add_recent(&self.path);
            cx.notify();
        });
        crate::rebuild_menus(cx);
        self.info = info;
        self.load = Load::Ready;
        self.worktree
            .update(cx, |w, cx| w.set_workspace(ws.clone(), window, cx));
        self.ws = Some(ws.clone());
        self.make_screens(&ws, window, cx);
        self.sync_visible(cx);
        #[cfg(debug_assertions)]
        self.debug_start_page(window, cx);
        self.device_note = Some("기기를 준비하는 중…".into());
        cx.notify();

        // 기기(시뮬레이터 · 에뮬레이터)를 켜는 데 1~2분 걸릴 수 있어요.
        let task = cx.background_executor().spawn(async move {
            let mut ws = ws;
            let udid = qakit_core::jobs::ui_udid(&mut ws);
            (ws, udid)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (ws, udid) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let udid = match udid {
                    Ok(u) => {
                        this.device_note = None;
                        u
                    }
                    Err(e) => {
                        // 힌트(예: qakit android setup)까지 — 예전엔 오류 구조체가 그대로 보였어요
                        this.device_note = Some(match &e.hint {
                            Some(h) => format!("기기를 준비하지 못했습니다: {} → {h}", e.msg),
                            None => format!("기기를 준비하지 못했습니다: {}", e.msg),
                        });
                        None
                    }
                };
                this.udid = udid.clone();
                let jobs = Jobs::new(&ws, udid.clone(), crate::kit::qakit());
                let watch = cx.new(|cx| JobWatch::new(jobs.clone(), cx));
                let device = udid.as_deref().map(|u| Device {
                    feed: DeviceFeed::new(&ws, u),
                    rec: Arc::new(qakit_core::record::Recorder::new(&ws, u)),
                });
                this.device = device.clone();
                this.watch = Some(watch.clone());
                if let Some(s) = &this.screens {
                    let note = this.device_note.clone();
                    s.live.update(cx, |v, cx| {
                        v.device_note = note.clone();
                        v.set_device(device.clone(), watch.clone(), window, cx)
                    });
                    s.ai.update(cx, |v, cx| {
                        v.device_note = note;
                        v.set_device(device.clone(), watch.clone(), cx)
                    });
                    if let Some(d) = &s.ai_session {
                        d.update(cx, |v, cx| v.set_watch(watch.clone(), window, cx));
                    }
                    if let Some(d) = &s.detail {
                        d.update(cx, |v, cx| v.set_watch(watch.clone(), cx));
                    }
                }
                this.jobs = Some(jobs.clone());
                this.worktree.update(cx, |w, _| w.jobs = Some(jobs.clone()));
                if let Some(s) = &this.screens {
                    s.scenarios.update(cx, |v, cx| v.set_jobs(jobs.clone(), cx));
                    s.editor.update(cx, |v, _| v.set_jobs(jobs.clone()));
                }
                let path = this.path.clone();
                let device = this.device.clone();
                model(cx).update(cx, |m, cx| {
                    m.jobs.insert(path.clone(), jobs);
                    if let Some(d) = device {
                        m.devices.insert(path, d);
                    }
                    cx.notify();
                });
                cx.notify();
            });
            // 도는 것을 1초마다 봐요 (메뉴 막대 · 종료 확인). 기기 상태는 5초, 실패 수 · 실기기 목록은 30초마다.
            let gen = this.update(cx, |this, _| this.load_gen).unwrap_or(0);
            let mut tick: u64 = 0;
            loop {
                let alive = this.update(cx, |this, cx| {
                    if this.load_gen != gen {
                        return false;
                    }
                    this.refresh_busy(cx);
                    if tick.is_multiple_of(5) {
                        this.refresh_device(tick.is_multiple_of(30), cx);
                    }
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
                tick += 1;
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }

    fn make_screens(&mut self, ws: &Workspace, window: &mut Window, cx: &mut Context<Self>) {
        let live = cx.new(|cx| LiveView::new(ws.clone(), window, cx));
        let ai = cx.new(|cx| AiView::new(ws.clone(), window, cx));
        let ai_log = cx.new(|cx| AiLogView::new(ws.clone(), window, cx));
        cx.subscribe_in(&ai_log, window, |this, _, nav, window, cx| {
            this.go(nav.clone(), window, cx)
        })
        .detach();
        cx.subscribe_in(&live, window, |this, _, nav, window, cx| {
            this.go(nav.clone(), window, cx)
        })
        .detach();
        cx.subscribe_in(&ai, window, |this, _, nav, window, cx| {
            this.go(nav.clone(), window, cx)
        })
        .detach();
        let scenarios = cx.new(|cx| ScenariosView::new(ws.clone(), window, cx));
        let coverage = cx.new(|cx| CoverageView::new(ws.clone(), window, cx));
        let editor = cx.new(|cx| EditorView::new(ws.clone(), window, cx));
        let runs = cx.new(|cx| RunsView::new(ws.clone(), window, cx));
        cx.subscribe_in(&scenarios, window, |this, _, nav, window, cx| {
            this.go(nav.clone(), window, cx)
        })
        .detach();
        cx.subscribe_in(&coverage, window, |this, _, nav, window, cx| {
            this.go(nav.clone(), window, cx)
        })
        .detach();
        cx.subscribe_in(&editor, window, |this, _, nav, window, cx| {
            this.go(nav.clone(), window, cx)
        })
        .detach();
        cx.subscribe_in(&runs, window, |this, _, nav, window, cx| {
            this.go(nav.clone(), window, cx)
        })
        .detach();
        let results = cx.new(|cx| ResultsView::new(runs, ai_log, cx));
        self.screens = Some(Screens {
            live,
            ai,
            results,
            ai_session: None,
            scenarios,
            coverage,
            editor,
            detail: None,
        });
    }

    /// 개발 빌드에서 눈 확인용: `QAKIT_APP_PAGE=live | ai | ai:task | ai:chat | ai-session:<dir> | scenarios | coverage | edit:<kind>:<name> | runs | run:<dir>`로
    /// 처음 화면을 골라요 (마우스를 쓰지 않고 창을 찍으려고).
    #[cfg(debug_assertions)]
    fn debug_start_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(page) = std::env::var("QAKIT_APP_PAGE") else {
            return;
        };
        let mut parts = page.splitn(3, ':');
        let nav = match (parts.next(), parts.next(), parts.next()) {
            (Some("scenarios"), ..) => Nav::Scenarios,
            (Some("coverage"), ..) => {
                self.select(Page::Coverage, cx);
                return;
            }
            (Some("edit"), Some(kind), Some(name)) => Nav::Edit {
                kind: if kind == "step" { "step" } else { "scenario" },
                name: name.to_string(),
            },
            (Some("runs"), ..) => Nav::Runs,
            (Some("run"), Some(dir), rest) => Nav::Run(match rest {
                Some(r) => format!("{dir}:{r}"),
                None => dir.to_string(),
            }),
            (Some("ai"), Some(m @ ("task" | "chat")), _) => {
                Nav::Ai(Some(crate::screens::Handoff {
                    mode: if m == "chat" { "chat" } else { "qa" },
                    text: String::new(),
                    save: false,
                }))
            }
            (Some("ai"), ..) => Nav::Ai(None),
            (Some("ai-log"), ..) => Nav::AiLog,
            (Some("live"), ..) => Nav::Live,
            (Some("ai-session"), Some(dir), rest) => Nav::AiSession(match rest {
                Some(r) => format!("{dir}:{r}"),
                None => dir.to_string(),
            }),
            _ => return,
        };
        self.go(nav, window, cx);
    }

    /// 사이드바에서 화면 고르기: 다시 고르면 목록을 새로 읽어요 (웹은 화면에 들어갈 때마다 읽었어요).
    fn select(&mut self, page: Page, cx: &mut Context<Self>) {
        if let Some(s) = self.screens.as_mut() {
            match page {
                Page::Scenarios => s.scenarios.update(cx, |v, cx| v.reload(cx)),
                Page::Runs => {
                    s.detail = None;
                    s.ai_session = None;
                    s.results.update(cx, |v, cx| v.reload(cx));
                }
                _ => {}
            }
        }
        self.page = page;
        self.sync_visible(cx);
        cx.notify();
    }

    /// 결과 화면을 이 종류(시나리오 실행 · AI 세션) 목록으로 열어요.
    fn show_results(&mut self, kind: ResultKind, cx: &mut Context<Self>) {
        if let Some(s) = self.screens.as_mut() {
            s.detail = None;
            s.ai_session = None;
            s.results.update(cx, |v, cx| v.show(kind, cx));
        }
        self.page = Page::Runs;
        self.sync_visible(cx);
        cx.notify();
    }

    /// 보이는 화면만 기기 화면을 받아요 (가려지면 프레임 일꾼을 멈춰요).
    fn sync_visible(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.screens else { return };
        let live = self.page == Page::Live;
        let ai = self.page == Page::Ai;
        // 먼저 끄고 켜요 (같은 줄기를 같이 써요).
        if !live {
            s.live.update(cx, |v, cx| v.set_visible(false, cx));
        }
        if !ai {
            s.ai.update(cx, |v, cx| v.set_visible(false, cx));
        }
        if live {
            s.live.update(cx, |v, cx| v.set_visible(true, cx));
        }
        if ai {
            s.ai.update(cx, |v, cx| v.set_visible(true, cx));
        }
    }

    /// 화면 사이 이동.
    fn go(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        match nav {
            Nav::Live => self.select(Page::Live, cx),
            Nav::Ai(h) => {
                if let (Some(h), Some(s)) = (h, &self.screens) {
                    s.ai.update(cx, |v, cx| v.handoff(h, window, cx));
                }
                self.select(Page::Ai, cx);
            }
            Nav::AiSession(dir) => {
                let Some(ws) = self.ws.clone() else { return };
                let watch = self.watch.clone();
                let view = cx.new(|cx| AiSessionView::new(ws, dir, watch, window, cx));
                cx.subscribe_in(&view, window, |this, _, nav, window, cx| {
                    this.go(nav.clone(), window, cx)
                })
                .detach();
                if let Some(s) = self.screens.as_mut() {
                    s.detail = None;
                    s.ai_session = Some(view);
                    s.results.update(cx, |v, _| v.kind = ResultKind::Ai);
                }
                self.page = Page::Runs;
                self.sync_visible(cx);
                cx.notify();
            }
            Nav::Scenarios => self.select(Page::Scenarios, cx),
            Nav::AiLog => self.show_results(ResultKind::Ai, cx),
            Nav::Files => self.select(Page::Edit, cx),
            Nav::NewScenario => {
                if let Some(s) = &self.screens {
                    s.editor
                        .update(cx, |v, cx| v.start_new("scenario", window, cx));
                }
                self.select(Page::Edit, cx);
            }
            Nav::Edit { kind, name } => {
                if let Some(s) = &self.screens {
                    s.editor.update(cx, |v, cx| v.open(kind, name, window, cx));
                }
                self.page = Page::Edit;
                self.sync_visible(cx);
                cx.notify();
            }
            Nav::Runs => self.show_results(ResultKind::Runs, cx),
            Nav::Run(dir) => {
                let Some(ws) = self.ws.clone() else { return };
                let watch = self.watch.clone();
                let detail = cx.new(|cx| RunDetailView::new(ws, dir, watch, cx));
                cx.subscribe_in(&detail, window, |this, _, nav, window, cx| {
                    this.go(nav.clone(), window, cx)
                })
                .detach();
                if let Some(s) = self.screens.as_mut() {
                    s.ai_session = None;
                    s.detail = Some(detail);
                    s.results.update(cx, |v, _| v.kind = ResultKind::Runs);
                }
                self.page = Page::Runs;
                self.sync_visible(cx);
                cx.notify();
            }
        }
    }

    /// 기기 카드 상태 (· 가끔 실패 수 · 실기기 목록).
    fn refresh_device(&mut self, slow: bool, cx: &mut Context<Self>) {
        let Some(ws) = self.ws.clone() else { return };
        let udid = self.udid.clone();
        let ios = ws.platform != "android";
        let task = cx.background_executor().spawn(async move {
            let state = device_card::device_state(&ws, udid.as_deref());
            let rows = scenario_rows(&ws);
            let real = (slow && ios).then(device_card::real_devices);
            (state, rows, slow.then(|| real.unwrap_or_default()))
        });
        cx.spawn(async move |this, cx| {
            let (state, rows, real) = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut changed = this.dev_state.as_ref() != Some(&state);
                this.dev_state = Some(state);
                changed |= this.set_rows(rows);
                if let Some(real) = real {
                    changed |= this.real_devices != real;
                    this.real_devices = real;
                }
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 시나리오 목록을 바꾸고 실패 수를 다시 세요. 바뀌었으면 true.
    fn set_rows(&mut self, rows: Vec<ScenarioRow>) -> bool {
        if rows == self.side_rows {
            return false;
        }
        // 사이드바 '실패 N'은 앱 판정 실패만 (실행 환경 문제는 묶음에서 노랑으로 따로)
        self.failing = rows
            .iter()
            .filter(|r| r.recent.last().map(String::as_str) == Some("fail"))
            .count();
        self.side_rows = rows;
        true
    }

    /// 실행이 끝나면 바로 결과를 다시 읽어요 (5초를 기다리지 않게).
    fn refresh_rows(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.ws.clone() else { return };
        let task = cx
            .background_executor()
            .spawn(async move { scenario_rows(&ws) });
        cx.spawn(async move |this, cx| {
            let rows = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.set_rows(rows) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 꺼진 시뮬레이터 · 에뮬레이터를 켜고 작업공간을 다시 읽어요 (화면 줄기 · 작업이 새 기기를 받게).
    fn boot_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.ws.clone() else { return };
        self.booting = true;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { device_card::boot(&ws) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.booting = false;
                match r {
                    Ok(_) => this.reopen(window, cx),
                    Err(e) => {
                        this.device_note = Some(format!("기기를 켜지 못했습니다: {e}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// 시뮬레이터(`None`) ↔ 실기기(udid). 도는 작업이 있으면 먼저 물어요.
    fn switch_device(&mut self, to: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.overrides.device == to {
            return;
        }
        let Some(busy) = self.busy.clone() else {
            self.overrides.device = to;
            self.reopen(window, cx);
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "도는 작업을 멈추고 기기를 바꿀까요?",
            Some(&busy),
            &["바꾸기", "취소"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.overrides.device = to;
                    this.reopen(window, cx);
                });
            }
        })
        .detach();
    }

    /// 작업 · 화면 줄기를 끝내고 작업공간을 처음부터 다시 읽어요.
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page;
        self.shutdown(cx);
        self.screens = None;
        self.watch = None;
        self.udid = None;
        self.dev_state = None;
        self.busy = None;
        self.device_note = None;
        self.start_load(window, cx);
        // 보던 화면에 머물러요 (세션 상세 · 결과 상세는 목록으로).
        self.page = page;
    }

    fn refresh_busy(&mut self, cx: &mut Context<Self>) {
        let Some(jobs) = &self.jobs else { return };
        let recording = self.device.as_ref().is_some_and(|d| d.rec.recording());
        let busy = jobs.busy(recording);
        let names = side::running_names(&busy);
        if names != self.run_names {
            let ended = names.len() < self.run_names.len();
            self.run_names = names;
            if ended {
                self.refresh_rows(cx);
            }
            cx.notify();
        }
        let text = busy_text(&busy);
        if text != self.busy {
            self.busy = text.clone();
            let path = self.path.clone();
            model(cx).update(cx, |m, cx| {
                match text {
                    Some(t) => m.busy.insert(path, t),
                    None => m.busy.remove(&path),
                };
                cx.notify();
            });
            cx.notify();
        }
    }

    /// 창을 닫을 때: 실행 · AI · 터치 도우미 · 실시간 화면(simscreen · screenrecord) · 녹화를 끝내고 목록에서 빼요(R24, D-24).
    pub fn shutdown(&mut self, cx: &mut App) {
        let jobs = self.jobs.take();
        let device = self.device.take();
        std::thread::spawn(move || {
            if let Some(d) = device {
                d.stop();
            }
            if let Some(jobs) = jobs {
                jobs.shutdown();
            }
        });
        let path = self.path.clone();
        model(cx).update(cx, |m, cx| {
            m.jobs.remove(&path);
            m.devices.remove(&path);
            m.busy.remove(&path);
            cx.notify();
        });
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let collapsed = model(cx).read(cx).settings.sidebar_collapsed;
        let root = self.path.clone();
        let name = self.title();
        let header = SidebarHeader::new()
            .child(
                div()
                    .flex()
                    .size_7()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(cx.theme().primary)
                    .text_color(cx.theme().primary_foreground)
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .child("QA"),
            )
            .when(!collapsed, |h| {
                h.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("qakit"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .truncate()
                                .child(name),
                        ),
                )
                .child(gpui_component::Icon::new(IconName::ChevronsUpDown).small())
            })
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.label("작업공간");
                for w in qakit_core::ui_data::known_workspaces(&root) {
                    let Some(path) = w.get_str("path").map(String::from) else {
                        continue;
                    };
                    let platform = if w.get_str("platform") == Some("android") {
                        "Android"
                    } else {
                        "iOS"
                    };
                    let release = if w.get_str("build") == Some("release") {
                        " · release"
                    } else {
                        ""
                    };
                    let label = format!(
                        "{} ({platform}{release}) — {}",
                        w.get("name").map(Json::py_str).unwrap_or_default(),
                        shell::tilde(std::path::Path::new(&path))
                    );
                    let current = w.get("current").is_some_and(Json::truthy);
                    menu = menu.menu_with_check(label, current, Box::new(OpenRecent { path }));
                }
                menu.separator()
                    .menu("다른 폴더 열기…", Box::new(OpenFolder))
            });

        let header = v_flex()
            .w_full()
            .gap_2()
            .child(header)
            .when(!collapsed, |v| v.child(self.render_device_card(cx)));

        // 메뉴 옆 표시: 도는 중(시나리오 실행 · AI) · 녹화 중 · 최근 실패
        let busy = self.busy.clone().unwrap_or_default();
        let failing = self.failing;
        let mut sidebar = Sidebar::<SideItem>::new("workspace-sidebar")
            .collapsed(collapsed)
            .header(header);
        for (label, pages) in GROUPS {
            let mut menu = SidebarMenu::new();
            for &page in pages {
                // 손으로 · AI로 기록은 시나리오 아래에 있어서 그 표시도 시나리오 옆에 보여요.
                let spinning = page == Page::Scenarios
                    && (busy.contains("시나리오 실행 중") || busy.contains("AI 작업 중"));
                let recording = page == Page::Scenarios && busy.contains("녹화 중");
                let fails = (page == Page::Runs && failing > 0).then_some(failing);
                menu = menu.child(
                    SidebarMenuItem::new(page.label())
                        .icon(page.icon())
                        .active(self.page.menu_item() == page)
                        // 상태 표시는 screens::status 한 곳의 색 · 모양 (녹화도 기계가 하는 일이라 파랑)
                        .when(spinning, |item| {
                            item.suffix(|_, cx: &mut App| status::mark(State::Running, cx))
                        })
                        .when(recording && !spinning, |item| {
                            item.suffix(|_, cx: &mut App| status::dot(State::Running, cx))
                        })
                        .when_some(fails, |item, n| {
                            item.suffix(move |_, cx: &mut App| {
                                status::pill(State::Failed, format!("실패 {n}"), cx)
                            })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.select(page, cx))),
                );
            }
            sidebar = sidebar.child(SideItem::Menu(SidebarGroup::new(label).child(menu)));
        }
        // 시나리오 묶음 · 두 줄 행 (Tern · Orca): 손볼 것이 있는 묶음만 펼쳐 둬요.
        if !self.side_rows.is_empty() {
            let groups = side::side_groups(
                &self.side_rows,
                &self.run_names,
                &qakit_core::base::iso_now(),
            );
            let (w1, w2, w3) = (
                cx.entity().downgrade(),
                cx.entity().downgrade(),
                cx.entity().downgrade(),
            );
            let list_open = crate::state::model(cx)
                .read(cx)
                .settings
                .sidebar_scenarios_open;
            sidebar = sidebar.child(SideItem::Tree(
                SideTree::new(
                    groups,
                    self.side_open.clone(),
                    move |name, open, _, cx| {
                        let name = name.to_string();
                        let _ = w1.update(cx, |this, cx| {
                            this.side_open.insert(name, !open);
                            cx.notify();
                        });
                    },
                    move |row, window, cx| {
                        // 마지막 실행 결과로, 기록이 없으면 편집기로
                        let nav = match &row.dir {
                            Some(dir) => Nav::Run(dir.clone()),
                            None => Nav::Edit {
                                kind: "scenario",
                                name: row.name.clone(),
                            },
                        };
                        let _ = w2.update(cx, |this, cx| this.go(nav, window, cx));
                    },
                )
                // 시나리오가 쌓이면 사이드바가 끝없이 길어져서 접어 두고, "시나리오 N개"를 누르면 펼쳐요 (설정에 남아요).
                .list(list_open, move |open, _, cx| {
                    crate::state::model(cx).update(cx, |m, cx| {
                        m.settings.sidebar_scenarios_open = !open;
                        m.settings.save();
                        cx.notify();
                    });
                    let _ = w3.update(cx, |_, cx| cx.notify());
                }),
            ));
        }
        sidebar.footer(SidebarFooter::new().child(self.render_footer(collapsed, cx)))
    }

    /// 기기 카드: 이름 · 상태 · 켜기 · 바꾸기 (재현 · AI 모두 기기가 있어야 해서 위에 둬요).
    fn render_device_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let android = self.info.get_str("platform") == Some("android");
        let name = match self.info.get("device").and_then(Json::as_str) {
            Some(d) => format!("실기기 {d}"),
            None => self
                .info
                .get("simulator")
                .and_then(Json::as_str)
                .unwrap_or("기기 확인 중…")
                .to_string(),
        };
        let (label, on, can_boot) = match &self.dev_state {
            Some(st) => (st.label.clone(), st.on, st.can_boot),
            None => ("확인 중…".to_string(), false, false),
        };
        let dot = if on {
            t.success
        } else if can_boot {
            t.muted_foreground
        } else {
            t.warning
        };
        let weak = cx.entity().downgrade();
        let current = self.overrides.device.clone();
        let sim_name = self
            .ws
            .as_ref()
            .map(|w| w.simulator.clone())
            .unwrap_or_default();
        let real = self.real_devices.clone();
        let switch = (!android).then(|| {
            Button::new("device-switch")
                .ghost()
                .xsmall()
                .icon(IconName::ChevronsUpDown)
                .tooltip("기기 바꾸기")
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = menu.label("기기").scrollable(true);
                    let w = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("시뮬레이터 · {sim_name}"))
                            .checked(current.is_none())
                            .on_click(move |_, window, cx| {
                                let _ =
                                    w.update(cx, |this, cx| this.switch_device(None, window, cx));
                            }),
                    );
                    if real.is_empty() {
                        menu = menu.item(
                            PopupMenuItem::new("연결된 실기기 없음 (케이블 · 같은 네트워크)")
                                .disabled(true),
                        );
                    }
                    for d in &real {
                        let w = weak.clone();
                        let udid = d.udid.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("실기기 · {} ({})", d.name, d.status))
                                .checked(current.as_deref() == Some(d.udid.as_str()))
                                .on_click(move |_, window, cx| {
                                    let to = Some(udid.clone());
                                    let _ =
                                        w.update(cx, |this, cx| this.switch_device(to, window, cx));
                                }),
                        );
                    }
                    menu
                })
        });
        v_flex()
            .w_full()
            .gap_1()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(t.sidebar_border)
            .bg(t.background)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        crate::screens::lucide("monitor-smartphone")
                            .small()
                            .text_color(t.muted_foreground),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(name),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(div().size_1p5().rounded_full().bg(dot))
                                    .child(label),
                            ),
                    )
                    .children(switch),
            )
            .when(can_boot, |v| {
                v.child(
                    Button::new("device-boot")
                        .small()
                        .w_full()
                        .icon(IconName::Play)
                        .label(if android {
                            "에뮬레이터 켜기"
                        } else {
                            "시뮬레이터 켜기"
                        })
                        .loading(self.booting)
                        .on_click(cx.listener(|this, _, window, cx| this.boot_device(window, cx))),
                )
            })
            .when_some(self.device_note.clone(), |v, note| {
                v.child(div().text_xs().text_color(t.warning).child(note))
            })
    }

    fn render_footer(&self, collapsed: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let wt = self.worktree.read(cx);
        let branch: Option<(String, Option<String>)> = if wt.is_worktree() {
            Some((wt.short_label(), wt.behind_label()))
        } else {
            self.info.get("app").and_then(|app| {
                let b = app.get_str("branch")?;
                let c = app.get_str("commit").unwrap_or("");
                Some((format!("{b}@{c}"), None))
            })
        };
        let is_wt = wt.is_worktree();
        let panel = self.worktree.clone();
        let open_update = move |window: &mut Window, cx: &mut App| {
            let panel = panel.clone();
            panel.update(cx, |p, cx| p.refresh(true, cx));
            window.open_dialog(cx, move |d, _, _| {
                d.title("QA 브랜치 최신화").w(px(480.)).child(panel.clone())
            });
        };
        let settings = Button::new("open-settings")
            .ghost()
            .xsmall()
            .icon(IconName::Settings)
            .tooltip("설정 (⌘,)")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::OpenSettings), cx));
        if collapsed {
            return v_flex().w_full().items_center().child(settings);
        }
        v_flex()
            .w_full()
            .gap_1()
            .text_xs()
            .text_color(muted)
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .child(gpui_component::Icon::new(IconName::Github).xsmall())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(match &branch {
                                Some((label, Some(b))) => format!("{label}  {b}"),
                                Some((label, None)) => label.clone(),
                                None => "브랜치 정보 없음".into(),
                            }),
                    )
                    .when(is_wt, |h| {
                        let open = open_update.clone();
                        h.child(
                            Button::new("worktree-update")
                                .ghost()
                                .xsmall()
                                .icon(IconName::RefreshCw)
                                .tooltip("QA 브랜치 최신화")
                                .on_click(move |_, window, cx| open(window, cx)),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .child(format!("qakit {}", crate::kit::version())),
                    )
                    .child(settings),
            )
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = model(cx).read(cx).settings.theme;
        let collapsed = model(cx).read(cx).settings.sidebar_collapsed;
        let mut crumbs = vec![self.title()];
        // 시나리오에서 들어간 화면(손으로 · AI로 기록 · 편집)은 "시나리오 › …"로 보여요.
        if self.page.menu_item() != self.page {
            crumbs.push(self.page.menu_item().label().to_string());
        }
        crumbs.push(self.page.label().to_string());
        if self.page == Page::Live {
            if let Some(d) = self.info.get("device").and_then(Json::as_str) {
                crumbs.push(format!("실기기 {d}"));
            } else if let Some(s) = self.info.get("simulator").and_then(Json::as_str) {
                crumbs.push(s.to_string());
            }
        }
        let last = crumbs.len() - 1;
        let theme_button = |id: &'static str, label: &'static str, choice: ThemeChoice| {
            Button::new(id)
                .xsmall()
                .label(label)
                .when(theme == choice, |b| b.primary())
                .when(theme != choice, |b| b.ghost())
                .on_click(move |_, _, cx| crate::set_theme(choice, cx))
        };
        h_flex()
            .h(px(48.))
            .flex_shrink_0()
            .gap_2()
            .px_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("toggle-sidebar")
                    .ghost()
                    .small()
                    .icon(if collapsed {
                        IconName::PanelLeftOpen
                    } else {
                        IconName::PanelLeftClose
                    })
                    .tooltip(if collapsed {
                        "메뉴 펼치기"
                    } else {
                        "메뉴 접기"
                    })
                    .on_click(|_, _, cx| {
                        model(cx).update(cx, |m, cx| {
                            m.settings.sidebar_collapsed = !m.settings.sidebar_collapsed;
                            m.settings.save();
                            cx.notify();
                        })
                    }),
            )
            .child(h_flex().min_w_0().gap_1().text_sm().children(
                crumbs.into_iter().enumerate().map(|(i, c)| {
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .when(i > 0, |h| {
                            h.child(
                                gpui_component::Icon::new(IconName::ChevronRight)
                                    .xsmall()
                                    .text_color(cx.theme().muted_foreground),
                            )
                        })
                        .child(
                            div()
                                .truncate()
                                .when(i == last, |d| d.font_weight(FontWeight::MEDIUM))
                                .when(i != last, |d| d.text_color(cx.theme().muted_foreground))
                                .child(c),
                        )
                }),
            ))
            .child(
                h_flex()
                    .ml_auto()
                    .gap_2()
                    .when_some(self.busy.clone(), |h, b| {
                        h.child(status::pill(State::Running, b, cx).px_2p5().py_1())
                    })
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(theme_button("theme-light", "밝게", ThemeChoice::Light))
                            .child(theme_button("theme-dark", "어둡게", ThemeChoice::Dark))
                            .child(theme_button("theme-system", "시스템", ThemeChoice::System)),
                    )
                    .child(
                        Button::new("docs")
                            .ghost()
                            .small()
                            .icon(IconName::BookOpen)
                            .tooltip("qakit 문서 (README)")
                            .on_click(|_, _, cx| {
                                cx.open_url("https://github.com/indextrown/qa-kit#readme")
                            }),
                    ),
            )
    }

    fn screen_body(&self) -> Option<gpui::AnyElement> {
        let s = self.screens.as_ref()?;
        Some(match self.page {
            Page::Scenarios => s.scenarios.clone().into_any_element(),
            Page::Coverage => s.coverage.clone().into_any_element(),
            Page::Edit => s.editor.clone().into_any_element(),
            // 연 상세가 있으면 그것, 없으면 목록 (상세는 하나만 열려요)
            Page::Runs => match (&s.detail, &s.ai_session) {
                (Some(d), _) => d.clone().into_any_element(),
                (None, Some(d)) => d.clone().into_any_element(),
                (None, None) => s.results.clone().into_any_element(),
            },
            Page::Live => s.live.clone().into_any_element(),
            Page::Ai => s.ai.clone().into_any_element(),
        })
    }

    fn render_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let body = match &self.load {
            Load::Loading => v_flex()
                .gap_2()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("작업공간을 여는 중…"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("슬림 시뮬레이터를 처음 만들면 1~2분 걸립니다."),
                ),
            Load::Failed(e) => v_flex()
                .gap_3()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("작업공간을 열지 못했습니다"),
                )
                .child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .text_sm()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(SharedString::from(e.clone())),
                )
                .child(
                    Button::new("retry")
                        .primary()
                        .label("다시 시도")
                        .on_click(cx.listener(|this, _, window, cx| this.start_load(window, cx))),
                ),
            Load::Ready => {
                if let Some(el) = self.screen_body() {
                    return div()
                        .id("workspace-body")
                        .flex_1()
                        .min_w_0()
                        .overflow_y_scroll()
                        .px_8()
                        .py_7()
                        .child(el);
                }
                v_flex().gap_2().child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("화면을 준비하는 중…"),
                )
            }
        };
        div()
            .id("workspace-body")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .px_8()
            .py_7()
            .child(body)
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_header(cx))
                    .child(self.render_body(cx)),
            )
    }
}

/// 도는 중이면 닫기 전에 묻기 (설정에서 끌 수 있어요). 닫으면 작업을 멈춰요.
fn should_close(view: &WeakEntity<WorkspaceView>, window: &mut Window, cx: &mut App) -> bool {
    let Some(view) = view.upgrade() else {
        return true;
    };
    let confirm = model(cx).read(cx).settings.confirm_when_busy;
    let (busy, confirmed, title) = {
        let v = view.read(cx);
        (v.busy.clone(), v.close_confirmed, v.title())
    };
    match busy.filter(|_| confirm && !confirmed) {
        None => {
            view.update(cx, |v, cx| v.shutdown(cx));
            true
        }
        Some(b) => {
            let answer = window.prompt(
                PromptLevel::Warning,
                &format!("{title} — {b}"),
                Some("창을 닫으면 도는 작업이 함께 멈춥니다."),
                &["닫기", "취소"],
                cx,
            );
            window
                .spawn(cx, async move |cx| {
                    if answer.await == Ok(0) {
                        let _ = cx.update(|window, cx| {
                            view.update(cx, |v, cx| {
                                v.close_confirmed = true;
                                v.shutdown(cx);
                            });
                            window.remove_window();
                        });
                    }
                })
                .detach();
            false
        }
    }
}

thread_local! {
    /// 창 → 작업공간 화면 (⌘W가 닫기 확인을 거치게).
    static VIEWS: RefCell<HashMap<WindowId, WeakEntity<WorkspaceView>>> = RefCell::new(HashMap::new());
}

/// ⌘W: 작업공간 창이면 닫기 확인을 거치고, 다른 창(런처 · 설정)은 바로 닫아요.
pub fn try_close(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    match VIEWS.with(|v| v.borrow().get(&id).cloned()) {
        Some(view) => {
            if should_close(&view, window, cx) {
                window.remove_window();
            }
        }
        None => window.remove_window(),
    }
}

pub fn forget(id: WindowId) {
    VIEWS.with(|v| v.borrow_mut().remove(&id));
}

// ─────────────────────────────── QA 브랜치 최신화 (R32) ───────────────────────────────

const MODES: [(&str, &str); 3] = [
    ("auto", "실행 전에 자동으로"),
    ("warn", "알리기만"),
    ("off", "끔 (버튼으로만)"),
];

/// QA 브랜치(qa/workspace)를 기준 브랜치의 최신 커밋으로 — 병합만, push 안 함 (`qakit worktree-update`).
pub struct WorktreePanel {
    ws: Option<Workspace>,
    pub jobs: Option<Arc<Jobs>>,
    wt: Json,
    busy: Option<&'static str>,
    out: Option<(bool, String)>,
    base: Entity<InputState>,
}

fn int(v: Option<&Json>) -> i64 {
    match v {
        Some(Json::Int(s)) => s.parse().unwrap_or(0),
        Some(Json::Float(f)) => *f as i64,
        _ => 0,
    }
}

impl WorktreePanel {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        WorktreePanel {
            ws: None,
            jobs: None,
            wt: Json::Null,
            busy: None,
            out: None,
            base: cx
                .new(|cx| InputState::new(window, cx).placeholder("develop · main · release/*")),
        }
    }

    fn set_workspace(&mut self, ws: Workspace, window: &mut Window, cx: &mut Context<Self>) {
        self.wt = qakit_core::results::worktree_info(&ws, false);
        self.ws = Some(ws);
        self.fill_base(window, cx);
        cx.notify();
    }

    fn fill_base(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.wt.get_str("configured").map(String::from) {
            self.base.update(cx, |s, cx| s.set_value(c, window, cx));
        }
    }

    fn is_worktree(&self) -> bool {
        self.wt.get("worktree").is_some_and(Json::truthy)
    }

    fn short_label(&self) -> String {
        format!(
            "{}@{}",
            self.wt.get_str("branch").unwrap_or(""),
            self.wt
                .get("head")
                .and_then(|h| h.get_str("hash"))
                .unwrap_or("")
        )
    }

    fn behind(&self) -> i64 {
        int(self.wt.get("behind"))
    }

    fn behind_label(&self) -> Option<String> {
        Some(match self.behind() {
            0 => "최신".into(),
            n => format!("{n} 뒤처짐"),
        })
    }

    /// 기준 브랜치와 비교 (`fetch`면 원격도 받아요). 10분마다는 웹 화면처럼 하지 않고 열 때만 해요.
    fn refresh(&mut self, fetch: bool, cx: &mut Context<Self>) {
        let Some(ws) = self.ws.clone() else { return };
        self.busy = Some("check");
        self.out = None;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { qakit_core::results::worktree_info(&ws, fetch) });
        cx.spawn(async move |this, cx| {
            let wt = task.await;
            let _ = this.update(cx, |this, cx| {
                this.wt = wt;
                this.busy = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn update_branch(&mut self, cx: &mut Context<Self>) {
        let Some(jobs) = self.jobs.clone() else {
            self.out = Some((false, "기기를 준비한 뒤에 최신화할 수 있습니다".into()));
            cx.notify();
            return;
        };
        self.busy = Some("update");
        self.out = None;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { jobs.worktree_update(None) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match r {
                    Ok(v) => {
                        this.out = Some((
                            v.get("ok").is_some_and(Json::truthy),
                            v.get_str("output").unwrap_or("").to_string(),
                        ));
                        if let Some(st) = v.get("status").filter(|s| s.is_dict()) {
                            this.wt = st.clone();
                        }
                    }
                    Err(e) => this.out = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_config(&mut self, base: Option<String>, mode: Option<&str>, cx: &mut Context<Self>) {
        let Some(ws) = self.ws.as_mut() else { return };
        let base = base.map(Json::str);
        let mode = mode.map(Json::str);
        match qakit_core::ui_data::worktree_config(ws, base.as_ref(), mode.as_ref()) {
            Ok(wt) => self.wt = wt,
            Err(e) => self.out = Some((false, e)),
        }
        cx.notify();
    }
}

impl Render for WorktreePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let behind = self.behind();
        let wt = &self.wt;
        let head = wt.get("head");
        let configured = wt.get_str("configured").unwrap_or("").to_string();
        let mode = wt.get_str("mode").unwrap_or("auto").to_string();
        let dirty = wt.get("dirty").is_some_and(Json::truthy);
        let busy = self.busy;
        let status = match wt.get_str("ref") {
            Some(r) if behind > 0 => format!("{r}보다 {behind}커밋 뒤처짐"),
            Some(r) => format!("{r} 기준 최신"),
            None => format!(
                "기준 브랜치 '{}'를 찾지 못함",
                wt.get_str("base").unwrap_or("")
            ),
        };
        let incoming: Vec<(String, String, String)> = match wt.get("incoming") {
            Some(Json::List(items)) => items
                .iter()
                .map(|c| {
                    (
                        c.get_str("hash").unwrap_or("").to_string(),
                        c.get_str("subject").unwrap_or("").to_string(),
                        c.get_str("when").unwrap_or("").to_string(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        let mono = cx.theme().mono_font_family.clone();
        let row = |label: &'static str, content: gpui::AnyElement| {
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .w(px(64.))
                        .flex_shrink_0()
                        .text_color(muted)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(content))
        };
        v_flex()
            .gap_3()
            .text_sm()
            .child(
                div().text_color(muted).child(
                    "기준 브랜치의 새 커밋을 QA 브랜치로 병합합니다. push하지 않고, 다음 실행 때 앱을 다시 빌드합니다.",
                ),
            )
            .child(row(
                "QA 브랜치",
                div()
                    .truncate()
                    .font_family(mono.clone())
                    .child(format!(
                        "{} @{} · {} ({})",
                        wt.get_str("branch").unwrap_or(""),
                        head.and_then(|h| h.get_str("hash")).unwrap_or(""),
                        head.and_then(|h| h.get_str("subject")).unwrap_or(""),
                        head.and_then(|h| h.get_str("when")).unwrap_or(""),
                    ))
                    .into_any_element(),
            ))
            .child(row(
                "기준",
                h_flex()
                    .gap_1p5()
                    .child(div().flex_1().child(Input::new(&self.base).small()))
                    .child(
                        Button::new("save-base")
                            .small()
                            .label("저장")
                            .disabled(busy.is_some())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let v = this.base.read(cx).value().trim().to_string();
                                if !v.is_empty() && v != configured {
                                    this.save_config(Some(v), None, cx);
                                }
                            })),
                    )
                    .into_any_element(),
            ))
            .child(row(
                "자동",
                h_flex()
                    .gap_1()
                    .children(MODES.iter().map(|(key, label)| {
                        let key: &'static str = key;
                        Button::new(SharedString::from(format!("mode-{key}")))
                            .xsmall()
                            .label(*label)
                            .when(mode == key, |b| b.primary())
                            .when(mode != key, |b| b.ghost())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.save_config(None, Some(key), cx)
                            }))
                    }))
                    .into_any_element(),
            ))
            .when(
                wt.get_str("base").is_some() && wt.get_str("base") != wt.get_str("configured"),
                |v| {
                    v.child(div().text_xs().text_color(muted).child(format!(
                        "패턴 {} → 지금은 {}",
                        wt.get_str("configured").unwrap_or(""),
                        wt.get_str("base").unwrap_or("")
                    )))
                },
            )
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .text_color(if behind > 0 {
                        cx.theme().warning
                    } else {
                        cx.theme().success
                    })
                    .child(if busy == Some("check") {
                        "확인하는 중…".to_string()
                    } else {
                        status
                    }),
            )
            .when(behind > 0 && !incoming.is_empty(), |v| {
                v.child(
                    v_flex()
                        .gap_1()
                        .max_h(px(160.))
                        .child(div().text_xs().text_color(muted).child(
                            if behind as usize > incoming.len() {
                                format!("가져올 커밋 (최근 {}개)", incoming.len())
                            } else {
                                "가져올 커밋".to_string()
                            },
                        ))
                        .children(incoming.into_iter().map(|(hash, subject, when)| {
                            h_flex()
                                .gap_2()
                                .child(div().font_family(mono.clone()).text_color(muted).child(hash))
                                .child(div().flex_1().min_w_0().truncate().child(subject))
                                .child(div().text_xs().text_color(muted).child(when))
                        })),
                )
            })
            .when(dirty, |v| {
                v.child(div().text_color(cx.theme().warning).child(
                    "앱 소스에 커밋하지 않은 변경이 있어 최신화할 수 없습니다 (커밋하거나 정리한 뒤)",
                ))
            })
            .when_some(self.out.clone(), |v, (ok, text)| {
                v.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .font_family(mono.clone())
                        .text_xs()
                        .when(!ok, |d| d.text_color(cx.theme().danger))
                        .child(SharedString::from(text)),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("wt-check")
                            .small()
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .label("다시 확인")
                            .loading(busy == Some("check"))
                            .disabled(busy.is_some() && busy != Some("check"))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(true, cx))),
                    )
                    .child(
                        Button::new("wt-update")
                            .small()
                            .primary()
                            .label("최신화 (병합)")
                            .loading(busy == Some("update"))
                            .disabled(behind == 0 || dirty || (busy.is_some() && busy != Some("update")))
                            .on_click(cx.listener(|this, _, _, cx| this.update_branch(cx))),
                    ),
            )
    }
}
