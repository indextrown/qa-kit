//! 손으로 기록 화면 (웹의 "라이브 세션", R18 · R19 · R31, 웹 `Live.tsx`).
//!
//! 기기 화면(실시간 · 스크린샷)을 그리고, 화면 구조 요소 상자를 눌러 단계를 실행 · 기록해요.
//! 직접 터치(탭 · 길게 누르기 · 끌기), 사진 · 녹화, 실행기 커서, 시나리오 실행, 초안 → 재생 확인 → 게시.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    actions, canvas, div, prelude::*, px, AnyElement, Bounds, Context, CursorStyle, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::tab::{Tab, TabBar};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::jobs::Hand;
use qakit_core::py::Json;
use qakit_core::record::Recorder;
use qakit_core::run::Hid;
use qakit_core::ui_data::{parse_dump, ParsedDump};

use super::ai_activity::AiActivity;
use super::device::{self, amber, rose, sky, tool_bar, tool_btn, tool_sep, Robot};
use super::hand::{Finger, Gesture, HandMarks};
use super::panels::{JobWatch, RunPanel, RunStep, SavePanel, StepsPanel};
use super::status::{self, State};
use super::{badge, card, card_head, empty, lucide, mono, BadgeTone, Nav};
use crate::live::feed::{DeviceFeed, Mode};
use crate::live::frame::Shown;
use crate::live::select::{self, has_id, INPUTS};

/// 기기 화면을 누를 때 하는 일.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    /// 손가락처럼 바로 눌러요 (탭 · 길게 · 끌기). 요소 위면 그 단계로 기록해요.
    Press,
    /// 기기는 누르지 않고 요소만 골라요 (확인 · 기다리기 · 입력 단계를 만들 때).
    Pick,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveTab {
    Act,
    Run,
    Save,
}
actions!(live_view, [Checkpoint, WaitCheckpoint]);

const CONTEXT: &str = "LiveView";

/// 손으로 기록할 때 손을 떼지 않고 확인점을 남기는 단축키: 마우스를 올린 요소로
/// ⌘E 보이는지 확인 · ⌘⇧E 나타날 때까지 (글자는 칸을 누르면 입력 줄로 가서 ↩로 넣어요).
pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        KeyBinding::new("cmd-e", Checkpoint, Some(CONTEXT)),
        KeyBinding::new("cmd-shift-e", WaitCheckpoint, Some(CONTEXT)),
    ]);
}

const TABS: [(LiveTab, &str); 3] = [
    (LiveTab::Act, "조작"),
    (LiveTab::Run, "시나리오 실행"),
    (LiveTab::Save, "저장"),
];

/// 단계 실행 결과 (`result`).
#[derive(Clone)]
struct StepResult {
    step: String,
    running: bool,
    ok: bool,
    text: String,
}

/// 기기 · 실행 (작업공간이 기기를 준비하면 넘겨줘요).
#[derive(Clone)]
pub struct Device {
    pub feed: Arc<DeviceFeed>,
    pub rec: Arc<Recorder>,
}

impl Device {
    /// 창 · 앱을 닫을 때: 화면 줄기(simscreen · screenrecord)를 끄고, 녹화 중이면 파일을 닫아요 (R24, D-24).
    pub fn stop(&self) {
        self.feed.shutdown();
        if self.rec.recording() {
            let _ = self.rec.stop();
        }
    }
}

pub struct LiveView {
    ws: Workspace,
    /// 폰이 들어갈 높이 (창 높이에서 머리 · 여백을 뺀 것)
    max_h: Pixels,
    /// 폰이 들어갈 폭 (창 폭에서 사이드바 · 오른쪽 칸을 뺀 것)
    max_w: Pixels,
    android: bool,
    dev: Option<Device>,
    watch: Option<Entity<JobWatch>>,
    activity: Entity<AiActivity>,
    steps: Entity<StepsPanel>,
    run_panel: Option<Entity<RunPanel>>,
    save_panel: Option<Entity<SavePanel>>,
    typed: Entity<InputState>,
    step_input: Entity<InputState>,
    /// 기기를 준비하는 중 · 못 했을 때
    pub device_note: Option<String>,

    visible: bool,
    shown: Option<Shown>,
    shown_seq: u64,
    streaming: bool,
    mode: Mode,
    interval_ms: u64,
    boxes: bool,
    cursor: bool,
    tool: Tool,
    /// 누른 것을 단계로 남기는지 (끄면 둘러보기만)
    recording: bool,
    tab: LiveTab,

    els: Option<ParsedDump>,
    dumping: bool,
    els_fresh: bool,
    els_seq: u64,
    seen_change: f64,
    server_now: f64,
    sel: Option<usize>,
    hover: Option<usize>,
    pt: Option<(f32, f32)>,
    /// 지금 누르고 있는 손가락 (누르기 도구)
    finger: Option<Finger>,
    marks: HandMarks,
    /// 답을 기다리는 손 조작 수 (막지 않고 받은 차례대로 보내요)
    hand_pending: usize,
    /// 손 조작이 지금 가는 길 (HID · 이벤트 합성)
    touch_way: Option<(&'static str, Hid)>,
    result: Option<StepResult>,
    rec_started: Option<f64>,
    cap_msg: Option<(String, Instant)>,
    shot_error: Option<String>,
    robot: Robot,
    taps_busy: bool,
    taps_started: bool,
    last_taps: Instant,
    last_status: Instant,
    last_auto: Instant,
    feed_info: (&'static str, Option<String>, Option<String>, f64),
    was_busy: bool,
    was_ai: bool,
    was_run: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// 화면을 누르면 여기로 와서 단축키(⌘E)가 이 화면에 닿아요
    focus: FocusHandle,
}

impl EventEmitter<Nav> for LiveView {}

impl LiveView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> LiveView {
        let activity = cx.new(|cx| AiActivity::new(ws.clone(), cx));
        cx.observe(&activity, |_, _, cx| cx.notify()).detach();
        let steps = cx.new(|cx| StepsPanel::new(ws.clone(), window, cx));
        cx.observe(&steps, |this, _, cx| this.sync_steps_count(cx))
            .detach();
        cx.subscribe_in(&steps, window, |this, _, RunStep(s), window, cx| {
            this.do_step(s.clone(), false, window, cx)
        })
        .detach();
        let typed = cx.new(|cx| InputState::new(window, cx).placeholder("칠 글자"));
        cx.subscribe_in(&typed, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.type_text(window, cx);
            }
            cx.notify();
        })
        .detach();
        let step_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("tap: home_search_button"));
        cx.subscribe_in(
            &step_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.run_input(window, cx);
                }
                cx.notify();
            },
        )
        .detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                break;
            }
        })
        .detach();
        LiveView {
            max_h: px(10000.),
            max_w: px(330.),
            android: ws.platform == "android",
            ws,
            dev: None,
            watch: None,
            activity,
            steps,
            run_panel: None,
            save_panel: None,
            typed,
            step_input,
            device_note: Some("기기를 준비하는 중…".into()),
            visible: false,
            shown: None,
            shown_seq: 0,
            streaming: true,
            mode: Mode::Stream,
            interval_ms: 1000,
            boxes: false,
            cursor: true,
            tool: Tool::Press,
            recording: true,
            tab: LiveTab::Act,
            els: None,
            dumping: false,
            els_fresh: false,
            els_seq: 0,
            seen_change: 0.,
            server_now: 0.,
            sel: None,
            hover: None,
            pt: None,
            finger: None,
            marks: HandMarks::default(),
            hand_pending: 0,
            touch_way: None,
            result: None,
            rec_started: None,
            cap_msg: None,
            shot_error: None,
            robot: Robot::default(),
            taps_busy: false,
            taps_started: false,
            last_taps: Instant::now(),
            last_status: Instant::now(),
            last_auto: Instant::now(),
            feed_info: ("", None, None, 0.),
            was_busy: false,
            was_ai: false,
            was_run: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
            focus: cx.focus_handle(),
        }
    }

    /// 기기 · 실행이 준비됐어요.
    pub fn set_device(
        &mut self,
        dev: Option<Device>,
        watch: Entity<JobWatch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.observe(&watch, |this, _, cx| this.on_job(cx)).detach();
        let run_panel = cx.new(|cx| RunPanel::new(self.ws.clone(), watch.clone(), window, cx));
        let save_panel = cx.new(|cx| {
            SavePanel::new(
                self.ws.clone(),
                watch.clone(),
                None,
                "재생해서 통과해야 저장",
                super::model::TAG_HAND,
                window,
                cx,
            )
        });
        cx.subscribe(&save_panel, |_, _, nav: &Nav, cx| cx.emit(nav.clone()))
            .detach();
        self.run_panel = Some(run_panel);
        self.save_panel = Some(save_panel);
        self.watch = Some(watch);
        if let Some(d) = &dev {
            let st = d.rec.state();
            self.rec_started =
                st.get("recording")
                    .is_some_and(Json::truthy)
                    .then(|| match st.get("started") {
                        Some(Json::Float(f)) => *f,
                        _ => qakit_core::base::unix_now(),
                    });
        }
        self.dev = dev;
        self.device_note = if self.dev.is_none() && self.device_note.is_none() {
            Some("실시간 화면은 시뮬레이터 · 에뮬레이터만 (실기기는 아직)".into())
        } else {
            self.device_note
                .take()
                .filter(|n| !n.contains("준비하는 중"))
        };
        self.sync_steps_count(cx);
        if self.visible {
            // 줄기는 AI 화면과 같이 써서, 보일 때만 맞춰요.
            self.configure();
            self.load_els(cx);
            self.warm_touch(cx);
        }
        cx.notify();
    }

    /// 손 조작 준비 (터치 전달 로그 · simtouch를 미리 띄워 첫 누름부터 빠르게).
    fn warm_touch(&self, cx: &mut Context<Self>) {
        if self.dev.is_none() || self.android {
            return;
        }
        let Some(w) = &self.watch else { return };
        let jobs = w.read(cx).jobs.clone();
        cx.background_executor()
            .spawn(async move { jobs.warm_touch() })
            .detach();
    }

    /// 화면이 보이거나 가려질 때 (작업공간이 불러요).
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.configure();
        if visible {
            self.steps.update(cx, |s, cx| s.reload(cx));
            if let Some(p) = &self.run_panel {
                p.update(cx, |p, cx| p.reload(cx));
            }
            if self.dev.is_some() && !self.dumping {
                self.load_els(cx);
            }
            self.warm_touch(cx);
        } else {
            self.finger = None;
            self.marks.hover = None;
        }
    }

    fn configure(&self) {
        if let Some(d) = &self.dev {
            d.feed.configure(
                self.visible,
                self.mode,
                !self.streaming,
                Duration::from_millis(self.interval_ms),
            );
        }
    }

    fn sync_steps_count(&mut self, cx: &mut Context<Self>) {
        let n = self.steps.read(cx).steps.len();
        if let Some(p) = &self.save_panel {
            p.update(cx, |p, cx| {
                if p.steps_count != n {
                    p.steps_count = n;
                    cx.notify();
                }
            });
        }
        cx.notify();
    }

    fn run_busy(&self, cx: &gpui::App) -> bool {
        self.watch.as_ref().is_some_and(|w| w.read(cx).run.running)
    }

    fn ai_busy(&self, cx: &gpui::App) -> bool {
        self.activity.read(cx).busy()
    }

    fn ai_active(&self, cx: &gpui::App) -> bool {
        self.activity.read(cx).state.active
    }

    fn working(&self, cx: &gpui::App) -> bool {
        self.result.as_ref().is_some_and(|r| r.running) || self.run_busy(cx) || self.ai_busy(cx)
    }

    /// 손 조작을 받을 수 있는지: 실행 · AI가 조작 중이거나 `qakit do` 단계가 도는 중이면 아니에요.
    /// 앞선 손 조작의 답은 기다리지 않아요 (일꾼이 받은 차례대로 보내요).
    fn hand_locked(&self, cx: &gpui::App) -> bool {
        self.result
            .as_ref()
            .is_some_and(|r| r.running && self.hand_pending == 0)
            || self.run_busy(cx)
            || self.ai_busy(cx)
            || self.ai_active(cx)
    }

    fn jobs(&self, cx: &gpui::App) -> Option<Arc<qakit_core::jobs::Jobs>> {
        self.watch.as_ref().map(|w| w.read(cx).jobs.clone())
    }

    /// 화면 높이/폭 (손짓 거리 계산용).
    fn ratio(&self) -> f64 {
        if let Some(s) = &self.shown {
            return s.height as f64 / s.width.max(1) as f64;
        }
        self.els
            .as_ref()
            .and_then(|d| d.screen)
            .map(|(w, h)| h as f64 / w.max(1) as f64)
            .unwrap_or(2.)
    }

    /// 실행 상태가 바뀜: 시나리오 실행이 시작되면 그 탭으로, 끝나면 화면 구조 · 기록을 다시 읽어요.
    fn on_job(&mut self, cx: &mut Context<Self>) {
        let Some(w) = &self.watch else { return };
        let run = w.read(cx).run.clone();
        let is_run = run.running && run.is_run;
        if is_run && !self.was_run {
            self.tab = LiveTab::Run;
        }
        self.was_run = is_run;
        if self.was_busy && !run.running && self.visible {
            self.load_els(cx);
            self.steps.update(cx, |s, cx| s.reload(cx));
        }
        self.was_busy = run.running;
        cx.notify();
    }

    // ─────────────── 주기 일 ───────────────

    fn tick(&mut self, cx: &mut Context<Self>) {
        // AI 세션이 끝나면 화면 구조 · 기록을 한 번 다시 읽어요 (세션 중에는 상자를 숨겨요).
        let ai_active = self.ai_active(cx);
        if self.was_ai && !ai_active && self.visible && self.dev.is_some() {
            self.load_els(cx);
            self.steps.update(cx, |s, cx| s.reload(cx));
        }
        self.was_ai = ai_active;
        if !self.visible {
            return;
        }
        let Some(dev) = self.dev.clone() else { return };
        let mut dirty = false;
        // 새 프레임 → 바꿔 끼우고 지난 이미지는 아틀라스에서 지워요 (D-10).
        if dev.feed.seq() != self.shown_seq {
            let (seq, shown) = dev.feed.latest();
            self.shown_seq = seq;
            if let Some(next) = shown {
                if let Some(prev) = self.shown.replace(next) {
                    if !Arc::ptr_eq(&prev.image, &self.shown.as_ref().unwrap().image) {
                        cx.drop_image(prev.image, None);
                    }
                }
                dirty = true;
            }
        }
        if self.robot.tick() {
            dirty = true;
        }
        if self.marks.tick() || self.finger.is_some() {
            dirty = true;
        }
        if let Some((_, at)) = &self.cap_msg {
            if self.rec_started.is_none() && at.elapsed() > Duration::from_secs(6) {
                self.cap_msg = None;
                dirty = true;
            }
        }
        if self.last_status.elapsed() >= Duration::from_millis(600) {
            self.last_status = Instant::now();
            self.feed_info = dev.feed.info();
            if let Some(j) = self.jobs(cx) {
                if let Some(way) = j.touch_way() {
                    self.touch_way = Some(way);
                }
            }
            dirty = true;
        }
        // 화면 구조가 오래됐으면 자주 봐요 (누른 뒤 빨리 다시 읽어야 다음 누름도 기록돼요).
        let every = if self.els_fresh { 600 } else { 150 };
        if self.last_auto.elapsed() >= Duration::from_millis(every) {
            self.last_auto = Instant::now();
            let was = self.els_fresh;
            self.auto_dump(&dev.feed.live_status(), cx);
            dirty |= was != self.els_fresh;
        }
        // 30ms마다 탭 기록 끝만 읽어요 (크기가 그대로면 읽지 않아 가벼워요) → 커서가 탭을 바로 따라가요
        if self.cursor && !self.taps_busy && self.last_taps.elapsed() >= Duration::from_millis(30) {
            self.taps_busy = true;
            self.last_taps = Instant::now();
            let (ws, since) = (
                self.ws.clone(),
                if self.robot_started() {
                    self.robot.offset
                } else {
                    -1
                },
            );
            let first = !self.robot_started();
            let task = cx.background_executor().spawn(async move {
                // 처음엔 최근 몇 초 것도 보여 줘요 (시나리오 실행을 누르고 넘어오는 사이).
                let r = qakit_core::ui_data::taps_since(&ws, since);
                if first {
                    let end = match r.get("offset") {
                        Some(Json::Int(s)) => s.parse::<i64>().unwrap_or(0),
                        _ => 0,
                    };
                    qakit_core::ui_data::taps_since(&ws, (end - 4096).max(0))
                } else {
                    r
                }
            });
            cx.spawn(async move |this, cx| {
                let r = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.taps_busy = false;
                    // 새 탭이 없으면 다시 그리지 않아요 (30ms마다 화면 전체를 그리면 실행 중 화면이 버벅여요).
                    // 새 탭은 바로 한 번 움직여요 — 다음 tick(16ms)을 기다리지 않게.
                    if this.robot.feed(&r) && this.robot.tick() {
                        cx.notify();
                    }
                    this.robot_started_set();
                });
            })
            .detach();
        }
        if dirty {
            cx.notify();
        }
    }

    fn robot_started(&self) -> bool {
        self.taps_started
    }

    fn robot_started_set(&mut self) {
        self.taps_started = true;
    }

    /// 화면 구조 자동 갱신: 실시간 화면이 바뀌었다가 0.3초 멈추면(애니메이션 끝) 다시 읽어요.
    /// AI 조작 · 시나리오 실행 · 직접 실행 중엔 하지 않아요 (실행기를 같이 쓰면 그쪽이 늦어져요).
    fn auto_dump(&mut self, st: &Json, cx: &mut Context<Self>) {
        if self.mode != Mode::Stream || !self.streaming {
            return;
        }
        let num = |k: &str| match st.get(k) {
            Some(Json::Float(f)) => *f,
            Some(Json::Int(s)) => s.parse().unwrap_or(0.),
            _ => 0.,
        };
        self.server_now = num("now");
        let c = num("changedAt");
        if self.seen_change > 0. && c > self.seen_change {
            self.els_fresh = false;
        }
        let can_auto = !self.hand_locked(cx) && self.finger.is_none() && !self.dumping;
        if self.seen_change == 0. {
            self.seen_change = c;
        } else if c > self.seen_change && self.server_now - c >= 0.3 && can_auto {
            self.seen_change = c;
            self.load_els(cx);
        }
    }

    // ─────────────── 화면 구조 · 단계 ───────────────

    fn load_els(&mut self, cx: &mut Context<Self>) {
        let Some(w) = &self.watch else { return };
        let jobs = w.read(cx).jobs.clone();
        self.dumping = true;
        let (seq, from) = (self.els_seq, self.server_now);
        let task = cx
            .background_executor()
            .spawn(async move { dump_screen(&jobs) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.dumping = false;
                match r {
                    Ok(v) if v.get("code").map(Json::py_str).as_deref() == Some("0") => {
                        let d = parse_dump(v.get_str("output").unwrap_or_default());
                        // 고른 요소를 새 구조에서 다시 찾아요.
                        let prev = this.sel.and_then(|i| {
                            this.els.as_ref().and_then(|e| e.elements.get(i)).cloned()
                        });
                        this.sel = prev.and_then(|p| {
                            d.elements.iter().position(|e| {
                                e.id == p.id && e.label_raw == p.label_raw && e.typ == p.typ
                            })
                        });
                        this.els = Some(d);
                        this.hover = this.pt.and_then(|f| this.hit_at(f));
                        if from > 0. {
                            this.seen_change = this.seen_change.max(from);
                        }
                        this.els_fresh = seq == this.els_seq;
                        this.shot_error = None;
                    }
                    Ok(v) => {
                        let out = v.get_str("output").unwrap_or_default();
                        let tail: String = out
                            .chars()
                            .rev()
                            .take(400)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        this.shot_error = Some(format!("화면 구조: {tail}"));
                    }
                    Err(e) => this.shot_error = Some(format!("화면 구조: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn selector(&self, i: usize) -> Option<String> {
        let d = self.els.as_ref()?;
        (i < d.elements.len()).then(|| select::selector_for(i, &d.elements, self.android))
    }

    fn do_step(&mut self, step: String, record: bool, window: &mut Window, cx: &mut Context<Self>) {
        let step = step.trim().to_string();
        if step.is_empty() {
            return;
        }
        let Some(w) = &self.watch else { return };
        if step.chars().count() > 2000 {
            self.result = Some(StepResult {
                step,
                running: false,
                ok: false,
                text: "단계가 비었거나 너무 김".into(),
            });
            cx.notify();
            return;
        }
        let jobs = w.read(cx).jobs.clone();
        self.result = Some(StepResult {
            step: if record {
                step.clone()
            } else {
                format!("{step}  (기록 안 함)")
            },
            running: true,
            ok: false,
            text: String::new(),
        });
        let mut args = vec![step.clone()];
        if !record {
            args.push("--no-record".into());
        }
        let task = cx
            .background_executor()
            .spawn(async move { jobs.run_do(&args, Duration::from_secs(300)) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                let (ok, text) = match r {
                    Ok(v) => (
                        v.get("code").map(Json::py_str).as_deref() == Some("0"),
                        v.get_str("output").unwrap_or_default().trim().to_string(),
                    ),
                    Err(e) => (false, e),
                };
                this.result = Some(StepResult {
                    step,
                    running: false,
                    ok,
                    text,
                });
                this.load_els(cx);
                this.steps.update(cx, |s, cx| s.reload(cx));
                // 이 조작으로 바뀐 화면은 방금 읽었어요.
                this.seen_change = this.seen_change.max(this.server_now);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 확인점: 마우스를 올린 요소(없으면 고른 요소)가 보이는지 · 나타날 때까지를 단계로 남겨요.
    /// 손으로 기록하다가 손을 떼지 않고 ⌘E · ⌘⇧E로 — 옆 칸에서 요소를 고르고 버튼을 누르지 않아도 돼요.
    fn checkpoint(&mut self, wait: bool, window: &mut Window, cx: &mut Context<Self>) {
        let key = if wait { "⌘⇧E" } else { "⌘E" };
        if self.working(cx) {
            self.say(format!(
                "{key}: 지금은 다른 일을 하는 중이라 확인점을 넣지 못했어요"
            ));
            cx.notify();
            return;
        }
        if !self.recording {
            self.say(format!(
                "{key}: 기록이 멈춰 있어요 — 기록을 켜고 다시 눌러 주세요"
            ));
            cx.notify();
            return;
        }
        let Some(sel) = self.hover.or(self.sel).and_then(|i| self.selector(i)) else {
            self.say(if self.els.is_none() {
                format!("{key}: 화면 구조를 읽는 중이에요 — 잠시 뒤 다시 눌러 주세요")
            } else {
                format!("{key}: 확인할 요소 위에 마우스를 올리고 눌러 주세요")
            });
            cx.notify();
            return;
        };
        let step = if wait {
            format!("wait: {{ for: {sel}, timeout: 10 }}")
        } else {
            format!("expect: {{ visible: {sel} }}")
        };
        self.say(format!(
            "확인점 넣음 — {}",
            if wait {
                "나타날 때까지"
            } else {
                "보이는지"
            }
        ));
        self.do_step(step, true, window, cx);
    }

    fn type_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.typed.read(cx).value().to_string();
        let Some(sel) = self.sel.and_then(|i| self.selector(i)) else {
            return;
        };
        if typed.is_empty() || self.working(cx) {
            return;
        }
        let text = serde_json::to_string(&typed).unwrap_or_default();
        self.do_step(
            format!("type: {{ into: {sel}, text: {text} }}"),
            true,
            window,
            cx,
        );
    }

    fn run_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.working(cx) {
            return;
        }
        let s = self.step_input.read(cx).value().trim().to_string();
        self.do_step(s, true, window, cx);
    }

    // ─────────────── 마우스 ───────────────

    fn frac(&self, p: Point<Pixels>) -> (f32, f32) {
        let b = self.bounds.get();
        let w = f32::from(b.size.width).max(1.);
        let h = f32::from(b.size.height).max(1.);
        (
            (f32::from(p.x - b.origin.x) / w).clamp(0., 1.),
            (f32::from(p.y - b.origin.y) / h).clamp(0., 1.),
        )
    }

    /// 누른 자리 아래 요소들 → `[{id, label, frame: [x, y, w, h], sel}]` (core `touched::Cand`).
    fn cands_at(&self, (fx, fy): (f32, f32)) -> Json {
        let Some((d, (sw, sh))) = self.els.as_ref().and_then(|d| Some((d, d.screen?))) else {
            return Json::List(Vec::new());
        };
        let under = select::under(d, fx as f64 * sw as f64, fy as f64 * sh as f64);
        Json::List(
            under
                .into_iter()
                .map(|i| {
                    let e = &d.elements[i];
                    let id = e.id.clone().filter(|_| select::has_id(e));
                    Json::from_pairs([
                        ("id", Json::opt_str(id)),
                        (
                            "label",
                            Json::opt_str(e.label_raw.clone().or(e.label.clone())),
                        ),
                        (
                            "frame",
                            Json::List(
                                [e.x, e.y, e.w, e.h]
                                    .into_iter()
                                    .map(|n| Json::Float(n as f64))
                                    .collect(),
                            ),
                        ),
                        (
                            "sel",
                            Json::str(select::selector_for(i, &d.elements, self.android)),
                        ),
                    ])
                })
                .collect(),
        )
    }

    fn hit_at(&self, (fx, fy): (f32, f32)) -> Option<usize> {
        let d = self.els.as_ref()?;
        let (sw, sh) = d.screen?;
        select::hit(d, fx as f64 * sw as f64, fy as f64 * sh as f64)
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let f = self.frac(ev.position);
        self.pt = Some(f);
        self.hover = self.hit_at(f);
        self.marks.hover = Some(f);
        let ratio = self.ratio();
        let send = self.finger.as_mut().is_some_and(|fg| fg.moved_to(f, ratio));
        if send {
            if let Some(j) = self.jobs(cx) {
                j.hand(Hand::Move {
                    x: f.0 as f64,
                    y: f.1 as f64,
                });
            }
        }
        cx.notify();
    }

    fn on_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let f = self.frac(ev.position);
        if self.tool != Tool::Press || self.hand_locked(cx) || self.dev.is_none() {
            cx.notify();
            return;
        }
        let Some(j) = self.jobs(cx) else { return };
        // 누른 순간의 화면 구조로 요소를 정해요 ("본 것을 누른 것").
        let hit = self.hit_at(f);
        let fresh = self.els.is_some() && self.els_fresh;
        self.finger = Some(Finger::new(f, hit, fresh));
        j.hand(Hand::Down {
            x: f.0 as f64,
            y: f.1 as f64,
        });
        cx.notify();
    }

    fn on_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let f = self.frac(ev.position);
        match self.tool {
            Tool::Press => {
                if let Some(fg) = self.finger.as_mut() {
                    fg.at = f;
                }
                self.lift(window, cx);
            }
            Tool::Pick => {
                if let Some(h) = self.hit_at(f) {
                    self.select(h, window, cx);
                }
            }
        }
        cx.notify();
    }

    /// 요소를 골라요 (오른쪽 "고른 요소" · 입력칸이면 글자 입력 줄에 커서).
    fn select(&mut self, h: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.sel = Some(h);
        self.typed.update(cx, |s, cx| s.set_value("", window, cx));
        self.tab = LiveTab::Act;
        if self.sel_is_input() {
            let fh = self.typed.read(cx).focus_handle(cx);
            window.focus(&fh, cx);
        }
    }

    fn sel_is_input(&self) -> bool {
        self.sel
            .and_then(|i| self.els.as_ref().and_then(|d| d.elements.get(i)))
            .is_some_and(|e| INPUTS.contains(&e.typ.as_str()))
    }

    /// 손을 뗌: 손짓을 정하고(탭 · 길게 · 끌기), 요소 위면 그 단계로 기록해요.
    /// HID 줄기로 이미 기기에 들어갔으면 뗌만 보내고, 아니면 이 손짓을 한 번에 보내요 (이벤트 합성).
    fn lift(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fg) = self.finger.take() else { return };
        let Some(jobs) = self.jobs(cx) else { return };
        self.marks.lift(&fg);
        let held = fg.held();
        let gesture = fg.gesture();
        let (sx, sy) = fg.start;
        let (ex, ey) = fg.at;
        let sel = fg
            .hit
            .filter(|_| fg.fresh && self.recording)
            .and_then(|i| self.selector(i));
        let step = match gesture {
            Gesture::Tap => sel.map(|s| format!("tap: {s}")),
            Gesture::Press => {
                sel.map(|s| format!("long-press: {{ on: {s}, seconds: {:.1} }}", held.min(5.)))
            }
            Gesture::Swipe => (fg.fresh && self.recording)
                .then(|| {
                    self.els.as_ref().and_then(|d| {
                        select::swipe_step(
                            d,
                            self.android,
                            sx as f64,
                            sy as f64,
                            (ex - sx) as f64,
                            (ey - sy) as f64,
                        )
                    })
                })
                .flatten(),
        };
        // 입력칸을 눌렀으면 그 칸을 골라 글자 입력 줄을 열어요.
        if gesture == Gesture::Tap {
            if let Some(h) = fg.hit.filter(|_| fg.fresh) {
                let is_input = self
                    .els
                    .as_ref()
                    .and_then(|d| d.elements.get(h))
                    .is_some_and(|e| INPUTS.contains(&e.typ.as_str()));
                if is_input {
                    self.select(h, window, cx);
                }
            }
        }
        // 누른 자리 아래 요소들과 그 단계 대상: core가 AutoID 보고(앱이 실제로 받은 요소)와 맞춰 골라요.
        let cands = if fg.fresh && self.recording && gesture != Gesture::Swipe {
            self.cands_at(fg.start)
        } else {
            Json::List(Vec::new())
        };
        self.els_seq += 1;
        self.els_fresh = false;
        let step_json = step.clone().map(Json::str).unwrap_or(Json::Null);
        let body = match gesture {
            Gesture::Swipe => Json::from_pairs([
                ("kind", Json::str("swipe")),
                ("x", Json::Float(sx as f64)),
                ("y", Json::Float(sy as f64)),
                ("x2", Json::Float(ex as f64)),
                ("y2", Json::Float(ey as f64)),
                ("seconds", Json::Float(held.clamp(0.15, 2.))),
                ("step", step_json),
            ]),
            Gesture::Press => Json::from_pairs([
                ("kind", Json::str("press")),
                ("x", Json::Float(sx as f64)),
                ("y", Json::Float(sy as f64)),
                ("seconds", Json::Float(held.min(5.))),
                ("step", step_json),
                ("record", Json::Bool(self.recording)),
                ("cands", cands),
            ]),
            Gesture::Tap => Json::from_pairs([
                ("kind", Json::str("tap")),
                ("x", Json::Float(sx as f64)),
                ("y", Json::Float(sy as f64)),
                ("step", step_json),
                ("record", Json::Bool(self.recording)),
                ("cands", cands),
            ]),
        };
        let label = format!(
            "{} @{:.0}%,{:.0}%{}",
            match gesture {
                Gesture::Swipe => "끌기".to_string(),
                Gesture::Press => format!("길게 누르기 {held:.1}초"),
                Gesture::Tap => "탭".to_string(),
            },
            sx * 100.,
            sy * 100.,
            step.as_ref().map(|s| format!(" → {s}")).unwrap_or_default()
        );
        self.result = Some(StepResult {
            step: label.clone(),
            running: true,
            ok: false,
            text: String::new(),
        });
        self.hand_pending += 1;
        let (tx, rx) = std::sync::mpsc::channel();
        jobs.hand(Hand::Up {
            x: ex as f64,
            y: ey as f64,
            gesture: body,
            reply: tx,
        });
        let recording = self.recording;
        let task = cx.background_executor().spawn(async move {
            rx.recv_timeout(Duration::from_secs(30))
                .unwrap_or_else(|_| Err("30초 안에 끝나지 않음".into()))
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.hand_pending = this.hand_pending.saturating_sub(1);
                this.result = Some(match r {
                    Ok(v) => {
                        let recorded = v.get("recorded").is_some_and(Json::truthy);
                        let by_app = v.get_str("by") == Some("app");
                        // 앱이 받은 요소로 정했으면 실제로 남은 단계를 보여 줘요.
                        let label = match v.get_str("step").filter(|_| by_app) {
                            Some(s) => format!("{} → {s}", label.split(" → ").next().unwrap_or("")),
                            None => label,
                        };
                        let via = match v.get_str("via") {
                            Some("hid") => "HID",
                            Some("synth") => "이벤트 합성",
                            Some("adb") => "adb",
                            _ => "?",
                        };
                        let retried = if v.get("retried").is_some_and(Json::truthy) {
                            " (HID가 이 부팅에서 무시돼 다시 누름)"
                        } else {
                            ""
                        };
                        StepResult {
                            step: label,
                            running: false,
                            ok: true,
                            text: format!(
                                "✅ {via} {}ms{retried}{}",
                                v.get("ms").map(Json::py_str).unwrap_or_default(),
                                if recorded && by_app {
                                    " · 단계 기록 (앱이 받은 요소)"
                                } else if recorded {
                                    " · 단계 기록"
                                } else if !recording {
                                    " · 기록 멈춤"
                                } else {
                                    " · 기록 안 함 (요소 위가 아니거나 화면 구조를 다시 읽기 전)"
                                }
                            ),
                        }
                    }
                    Err(e) => StepResult {
                        step: label,
                        running: false,
                        ok: false,
                        text: e,
                    },
                });
                this.steps.update(cx, |s, cx| s.reload(cx));
                cx.notify();
            });
            // 화면이 안 바뀌는 터치여도 다시 읽어 둬요.
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.els_fresh && !this.dumping && this.finger.is_none() {
                    this.load_els(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    // ─────────────── 사진 · 녹화 ───────────────

    fn say(&mut self, text: impl Into<String>) {
        self.cap_msg = Some((text.into(), Instant::now()));
    }

    fn save_photo(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.dev.clone() else { return };
        let task = cx.background_executor().spawn(async move {
            let jpeg = dev.feed.photo()?;
            let path = downloads().join(format!("qakit-{}.jpg", stamp()));
            std::fs::write(&path, jpeg).map_err(|e| e.to_string())?;
            Ok::<_, String>(path)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(p) => this.say(format!("사진을 내려받았습니다: {}", tilde(&p))),
                    Err(e) => this.say(format!("사진 저장 실패: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_rec(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.dev.clone() else { return };
        let on = self.rec_started.is_some();
        if on {
            self.say("녹화 마무리 중…");
        }
        let results = self.ws.results_dir.clone();
        let task = cx.background_executor().spawn(async move {
            if !on {
                return dev.rec.start().map(|v| (true, v));
            }
            let v = dev.rec.stop()?;
            // 웹처럼 내 컴퓨터(다운로드)에도 남겨요.
            let src = results
                .join(v.get_str("dir").unwrap_or_default())
                .join(v.get_str("name").unwrap_or_default());
            let _ = std::fs::copy(
                &src,
                downloads().join(v.get_str("name").unwrap_or("qakit.mp4")),
            );
            Ok((false, v))
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok((true, v)) => {
                        this.rec_started = Some(match v.get("started") {
                            Some(Json::Float(f)) => *f,
                            _ => qakit_core::base::unix_now(),
                        });
                        this.say("녹화 중 — 다시 누르면 멈추고 내려받습니다");
                    }
                    Ok((false, v)) => {
                        this.rec_started = None;
                        let mb = match v.get("bytes") {
                            Some(Json::Int(s)) => s.parse::<f64>().unwrap_or(0.) / 1e6,
                            _ => 0.,
                        };
                        this.say(format!(
                            "녹화 저장: results/{}/{} ({mb:.1}MB) · 다운로드에도 넣었습니다",
                            v.get_str("dir").unwrap_or_default(),
                            v.get_str("name").unwrap_or_default()
                        ));
                    }
                    Err(e) => {
                        this.rec_started = None;
                        this.say(format!("녹화 실패: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ─────────────── 그리기 ───────────────

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let working = self.working(cx);
        let stream = self.mode == Mode::Stream;
        tool_bar(
            vec![
                tool_btn(
                    "lv-pause",
                    if self.streaming {
                        IconName::Pause
                    } else {
                        IconName::Play
                    },
                    if self.streaming {
                        "화면 갱신 멈춤"
                    } else {
                        "화면 갱신 다시"
                    },
                    false,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.streaming = !this.streaming;
                    this.configure();
                    cx.notify();
                }))
                .into_any_element(),
                tool_btn(
                    "lv-mode",
                    lucide(if stream { "radio" } else { "image" }),
                    if stream {
                        "실시간 → 스크린샷으로"
                    } else {
                        "스크린샷 → 실시간으로"
                    },
                    stream,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.mode = if this.mode == Mode::Stream {
                        Mode::Shot
                    } else {
                        Mode::Stream
                    };
                    this.configure();
                    cx.notify();
                }))
                .into_any_element(),
                tool_sep(cx),
                tool_btn(
                    "lv-launch",
                    lucide("rotate-ccw"),
                    "앱 다시 켜기",
                    false,
                    false,
                )
                .disabled(working)
                .on_click(cx.listener(|this, _, w, cx| this.do_step("launch".into(), true, w, cx)))
                .into_any_element(),
                tool_btn(
                    "lv-dump",
                    lucide("scan-line"),
                    "화면 구조 다시 읽기",
                    false,
                    false,
                )
                // 도는 원 대신 막아만 둬요 — 자동으로도 자주 읽어서, 버튼 도는 원이면 그동안 창 전체를
                // 매 프레임 다시 그려요. 읽는 중은 위쪽 "화면 읽는 중"이 보여요.
                .disabled(self.dumping)
                .on_click(cx.listener(|this, _, _, cx| this.load_els(cx)))
                .into_any_element(),
                tool_btn(
                    "lv-boxes",
                    if self.boxes {
                        IconName::Eye
                    } else {
                        IconName::EyeOff
                    },
                    if self.boxes {
                        "모든 요소 상자 숨기기 (누르기는 마우스 아래만)"
                    } else {
                        "모든 요소 상자 보이기"
                    },
                    self.boxes,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.boxes = !this.boxes;
                    cx.notify();
                }))
                .into_any_element(),
                tool_sep(cx),
                tool_btn(
                    "lv-cursor",
                    lucide("mouse-pointer-2"),
                    format!(
                        "커서 {} — 누르는 자리 보기",
                        if self.cursor { "끄기" } else { "켜기" }
                    ),
                    self.cursor,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.cursor = !this.cursor;
                    cx.notify();
                }))
                .into_any_element(),
                tool_sep(cx),
                tool_btn("lv-photo", lucide("camera"), "사진 내려받기", false, false)
                    .on_click(cx.listener(|this, _, _, cx| this.save_photo(cx)))
                    .into_any_element(),
                tool_btn(
                    "lv-rec",
                    if self.rec_started.is_some() {
                        IconName::Square.into()
                    } else {
                        lucide("circle")
                    },
                    if self.rec_started.is_some() {
                        "녹화 멈추고 내려받기"
                    } else {
                        "녹화 시작"
                    },
                    false,
                    self.rec_started.is_some(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_rec(cx)))
                .into_any_element(),
            ],
            cx,
        )
        .into_any_element()
    }

    fn render_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let dump_screen = self.els.as_ref().and_then(|d| d.screen);
        let size = self.phone_size();
        let (w, h, _) = size;
        let mut layers: Vec<AnyElement> = Vec::new();
        let ai_active = self.ai_active(cx);
        let locked = self.hand_locked(cx);
        if self.shown.is_some() {
            let bounds = self.bounds.clone();
            let cursor = if locked {
                CursorStyle::OperationNotAllowed
            } else {
                CursorStyle::Crosshair
            };
            let mut overlay = div()
                .id("live-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .cursor(cursor)
                .child(
                    canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_mouse_move(cx.listener(|this, ev, w, cx| {
                    // 아무 데도 입력 중이 아니면 화면이 단축키(⌘E)를 받아요 — 먼저 누르지 않아도 돼요
                    if w.focused(cx).is_none() {
                        w.focus(&this.focus, cx);
                    }
                    this.on_move(ev, cx)
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev, w, cx| {
                        // 단축키(⌘E)가 이 화면에 닿게 (입력칸을 누르면 select가 입력 줄로 옮겨요)
                        w.focus(&this.focus, cx);
                        this.on_down(ev, cx)
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, ev, w, cx| this.on_up(ev, w, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, w, cx| this.lift(w, cx)),
                )
                .on_hover(cx.listener(|this, hovered: &bool, w, cx| {
                    if !*hovered {
                        this.hover = None;
                        this.pt = None;
                        this.marks.hover = None;
                        // 화면 밖으로 끌고 나가면 가장자리에서 손을 뗀 것으로 봐요.
                        this.lift(w, cx);
                        cx.notify();
                    }
                }));
            if let (Some(d), Some(scr), false) = (&self.els, dump_screen, ai_active) {
                let pick = self.tool == Tool::Pick;
                for (i, e) in d.elements.iter().enumerate() {
                    let (is_sel, is_hover) = (self.sel == Some(i), self.hover == Some(i));
                    // 누르기: 마우스 아래 요소만 (무엇으로 기록될지), 고르기: 모든 상자.
                    if !((pick || self.boxes) || is_sel || is_hover) {
                        continue;
                    }
                    // 구조가 오래됐으면(누른 뒤 화면이 바뀜) 앞 화면 상자가 새 화면의 엉뚱한 곳을 가리켜요 → 고른 것만.
                    if !self.els_fresh && !is_sel {
                        continue;
                    }
                    if is_hover && !pick && self.finger.is_some() {
                        continue;
                    }
                    let r = (e.x, e.y, e.w, e.h);
                    overlay = overlay.child(if is_sel {
                        device::element_box(
                            r,
                            scr,
                            (w, h),
                            rose(),
                            Some(rose().opacity(0.15)),
                            false,
                            true,
                        )
                    } else if is_hover {
                        device::element_box(
                            r,
                            scr,
                            (w, h),
                            sky(),
                            Some(sky().opacity(if pick { 0.15 } else { 0.08 })),
                            false,
                            false,
                        )
                    } else if has_id(e) {
                        device::element_box(r, scr, (w, h), sky().opacity(0.5), None, false, false)
                    } else {
                        device::element_box(r, scr, (w, h), amber().opacity(0.5), None, true, false)
                    });
                }
            }
            overlay = overlay.child(if locked {
                div().into_any_element()
            } else {
                self.marks.render((w, h), self.finger.as_ref())
            });
            // 마우스 아래 요소 이름표 (무엇으로 기록 · 고를지)
            if let (Some(tag), Some((x, y)), false) = (self.hover_tag(), self.pt, ai_active) {
                let left = (w * x + px(18.)).min(w - px(200.)).max(px(4.));
                let top = (h * y + px(18.)).min(h - px(28.));
                overlay = overlay.child(
                    div()
                        .absolute()
                        .left(left)
                        .top(top)
                        .max_w(px(220.))
                        .px_2()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(gpui::rgb(0x1e1e1e).opacity(0.92))
                        .text_color(gpui::rgb(0xe5e5e5))
                        .text_size(px(11.))
                        .truncate()
                        .child(tag),
                );
            }
            layers.push(overlay.into_any_element());
        }
        if self.cursor && self.shown.is_some() {
            layers.push(self.robot.render((w, h), true));
        }
        let placeholder = self
            .device_note
            .clone()
            .or_else(|| self.feed_info.2.clone())
            .unwrap_or_else(|| "화면 불러오는 중…".into());
        device::phone(
            self.shown.as_ref().map(|s| s.image.clone()),
            size,
            &placeholder,
            layers,
        )
        .into_any_element()
    }

    /// 폰 화면 크기 (창에 맞춰 가장 크게).
    fn phone_size(&self) -> (Pixels, Pixels, bool) {
        let dump_screen = self.els.as_ref().and_then(|d| d.screen);
        let frame = self.shown.as_ref().map(|s| (s.width, s.height));
        device::fit_box(
            device::screen_size(frame, dump_screen),
            self.max_h,
            self.max_w,
        )
    }

    /// 마우스 아래 요소 이름표: `Button #LoginView.login "로그인"`.
    fn hover_tag(&self) -> Option<String> {
        if self.finger.is_some() {
            return None;
        }
        // 누른 뒤 화면이 바뀌어 구조가 오래됐으면 앞 화면의 요소 이름을 새 화면 위에 띄우지 않아요.
        if !self.els_fresh {
            return self.pt.map(|_| "화면 구조 읽는 중…".to_string());
        }
        let e = self
            .hover
            .and_then(|i| self.els.as_ref()?.elements.get(i))?;
        let mut tag = e.typ.clone();
        if has_id(e) {
            tag.push_str(&format!(" #{}", e.id.clone().unwrap_or_default()));
        } else if let Some(l) = &e.label {
            let l: String = l.chars().take(24).collect();
            tag.push_str(&format!(" \"{l}\""));
        }
        Some(tag)
    }

    /// 폰 위 한 줄: 누르기 / 고르기 · 기록 중 · 터치 길.
    fn render_strip(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let tools = [
            (Tool::Press, "누르기", "hand"),
            (Tool::Pick, "고르기", "mouse-pointer-2"),
        ];
        let seg = h_flex()
            .p_0p5()
            .gap_0p5()
            .rounded_lg()
            .bg(t.muted)
            .children(tools.into_iter().enumerate().map(|(i, (tool, label, icon))| {
                let on = self.tool == tool;
                Button::new(("lv-tool", i))
                    .xsmall()
                    .when(on, |b| b.outline())
                    .when(!on, |b| b.ghost())
                    .icon(lucide(icon))
                    .label(label)
                    .tooltip(match tool {
                        Tool::Press => "손가락처럼 바로 눌러요 — 클릭 = 탭 · 꾹 = 길게 · 끌기 = 쓸기. 요소 위면 단계로 기록",
                        Tool::Pick => "기기는 누르지 않고 요소만 골라요 — 확인 · 기다리기 · 입력 단계를 만들 때",
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tool = tool;
                        this.finger = None;
                        cx.notify();
                    }))
            }));
        let rec = self.recording;
        // 화면 구조를 다시 읽는 동안 누른 것은 기록하지 않아요 (틀린 요소로 남지 않게) → 그동안은 도는 원.
        // 색 · 모양은 screens::status: 기록 중 = 파랑 점, 읽는 중 = 도는 원, 멈춤 = 빈 원.
        let reading = rec && !(self.els.is_some() && self.els_fresh);
        let rec_btn = Button::new("lv-recording")
            .xsmall()
            .ghost()
            .child(
                h_flex()
                    .gap_1p5()
                    .child(if reading {
                        status::mark(State::Running, cx)
                    } else if rec {
                        status::dot(State::Running, cx).into_any_element()
                    } else {
                        status::mark(State::Idle, cx)
                    })
                    .child(if reading {
                        "화면 읽는 중"
                    } else if rec {
                        "기록 중"
                    } else {
                        "기록 멈춤"
                    }),
            )
            .tooltip(if reading {
                "화면 구조를 다시 읽는 중이에요 — 지금 누르면 기기엔 들어가지만 단계로는 남지 않아요"
            } else if rec {
                "누른 것을 단계로 남겨요 — 누르면 멈추고 둘러보기만"
            } else {
                "둘러보기만 해요 — 누르면 다시 기록"
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.recording = !this.recording;
                cx.notify();
            }));
        h_flex()
            .w_full()
            .gap_2()
            .child(seg)
            .child(rec_btn)
            .into_any_element()
    }

    /// 손 조작이 가는 길 (폰 아래 안내).
    fn way_label(&self, cx: &gpui::App) -> Option<(&'static str, &'static str, gpui::Hsla)> {
        let t = cx.theme();
        Some(match self.touch_way? {
            ("hid", Hid::Works) => (
                "HID",
                "시뮬레이터에 손가락 신호를 바로 넣어요 (탭 0.1초 안팎)",
                t.success,
            ),
            ("hid", _) => (
                "HID 확인 중",
                "첫 누름이 앱에 닿는지 기기 로그로 확인해요 — 안 닿으면 이벤트 합성으로 다시 눌러요",
                t.muted_foreground,
            ),
            ("synth", Hid::Ignored) => (
                "이벤트 합성",
                "이 부팅은 HID 신호가 무시돼요 — XCTest 이벤트 합성으로 눌러요 (탭 0.3초 안팎)",
                t.warning,
            ),
            ("synth", _) => (
                "이벤트 합성",
                "XCTest 이벤트 합성으로 눌러요 (탭 0.3초 안팎)",
                t.muted_foreground,
            ),
            ("adb", _) => ("adb", "adb input으로 눌러요", t.muted_foreground),
            _ => return None,
        })
    }

    /// 폰 아래: 입력칸 줄(입력칸을 눌렀을 때) · 마지막 조작 결과 · 키 안내.
    fn render_below(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let key = |k: &'static str| {
            div()
                .px_1()
                .rounded(px(3.))
                .border_1()
                .border_color(t.border)
                .bg(t.muted)
                .font_family(t.mono_font_family.clone())
                .text_size(px(10.))
                .child(k)
        };
        let hint: Vec<(&'static str, &'static str)> = match self.tool {
            Tool::Press => vec![("클릭", "탭"), ("꾹", "길게"), ("끌기", "쓸기")],
            Tool::Pick => vec![("클릭", "요소 고르기")],
        };
        let input_sel = self
            .sel_is_input()
            .then(|| self.sel.and_then(|i| self.selector(i)))
            .flatten();
        let working = self.working(cx);
        let typed_empty = self.typed.read(cx).value().is_empty();
        v_flex()
            .w_full()
            .gap_1p5()
            .when_some(input_sel, |v, sel| {
                v.child(
                    h_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&self.typed).small().prefix(lucide("keyboard"))),
                        )
                        .child(
                            Button::new("lv-type-below")
                                .small()
                                .primary()
                                .label("입력")
                                .disabled(working || typed_empty)
                                .tooltip(format!("type: {{ into: {sel}, … }} — Enter"))
                                .on_click(cx.listener(|this, _, w, cx| this.type_text(w, cx))),
                        ),
                )
            })
            .when_some(self.result.clone(), |v, r| {
                v.child(
                    h_flex()
                        .gap_1p5()
                        .text_xs()
                        .min_w_0()
                        .child(status::mark(
                            if r.running {
                                State::Running
                            } else if r.ok {
                                State::Passed
                            } else {
                                State::Failed
                            },
                            cx,
                        ))
                        .child(
                            div()
                                .truncate()
                                .text_color(t.muted_foreground)
                                .child(SharedString::from(r.step.clone())),
                        )
                        .when(!r.running, |h| {
                            h.child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(if r.ok { t.success } else { t.danger })
                                    .child(SharedString::from(
                                        r.text.lines().next().unwrap_or_default().to_string(),
                                    )),
                            )
                        }),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .children(
                        hint.into_iter().map(|(k, v)| {
                            h_flex().gap_1().child(key(k)).child(v).into_any_element()
                        }),
                    )
                    .child(div().flex_1())
                    .when_some(self.way_label(cx), |h, (label, tip, color)| {
                        h.child(
                            div()
                                .id("lv-way")
                                .flex_shrink_0()
                                .text_color(color)
                                .child(label)
                                .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx)),
                        )
                    }),
            )
            .into_any_element()
    }

    fn lock_text(&self, cx: &gpui::App) -> Option<String> {
        if self.ai_busy(cx) {
            let client = self.activity.read(cx).state.client.clone();
            Some(format!(
                "실행 중 · AI({})가 조작 — 손 조작은 잠겨요",
                client.unwrap_or_else(|| "MCP".into())
            ))
        } else if self.run_busy(cx) {
            Some("실행 중 · 시나리오 — 손 조작은 잠겨요".into())
        } else {
            None
        }
    }

    fn render_status(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let (source, note, error, fps) = self.feed_info.clone();
        let (tone, label) = feed_state(&FeedState {
            has_device: self.dev.is_some(),
            preparing: self
                .device_note
                .as_deref()
                .is_some_and(|n| n.contains("준비하는 중")),
            streaming: self.streaming,
            stream_mode: self.mode == Mode::Stream,
            source,
            has_frame: self.shown.is_some(),
        });
        let live_on = tone == Tone::Live;
        let dot = match tone {
            Tone::Live => t.success,
            Tone::Shot => t.warning,
            Tone::Off => t.muted_foreground,
        };
        let rec_secs = self
            .rec_started
            .map(|s| (qakit_core::base::unix_now() - s).max(0.).floor() as i64);
        let notice = self
            .cap_msg
            .as_ref()
            .map(|(m, _)| m.clone())
            .or(note)
            .or(self.shot_error.clone())
            .or(error);
        let weak = cx.entity().downgrade();
        let small = |text: String| div().text_color(t.muted_foreground).child(text);
        v_flex()
            .w_full()
            .gap_2()
            .text_xs()
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().size_2().rounded_full().bg(dot))
                            .child(div().font_weight(FontWeight::MEDIUM).child(label))
                            .when(live_on, |h| {
                                h.child(
                                    div()
                                        .font_family(t.mono_font_family.clone())
                                        .text_color(t.muted_foreground)
                                        .child(format!("{fps} fps")),
                                )
                            })
                            .when(self.mode == Mode::Shot, |h| {
                                h.child(div().flex_1()).child(
                                    Button::new("lv-interval")
                                        .xsmall()
                                        .ghost()
                                        .label(format!("{}초", self.interval_ms as f64 / 1000.))
                                        .dropdown_menu(move |menu, _, _| {
                                            let mut m = menu;
                                            for ms in [500u64, 1000, 2000, 5000] {
                                                let w = weak.clone();
                                                m = m.item(
                                                    PopupMenuItem::new(format!(
                                                        "{}초",
                                                        ms as f64 / 1000.
                                                    ))
                                                    .on_click(move |_, _, cx| {
                                                        let _ = w.update(cx, |this, cx| {
                                                            this.interval_ms = ms;
                                                            this.configure();
                                                            cx.notify();
                                                        });
                                                    }),
                                                );
                                            }
                                            m
                                        }),
                                )
                            }),
                    )
                    .child(small(format!(
                        "{}{}",
                        self.els
                            .as_ref()
                            .map(|d| format!("요소 {}개", d.elements.len()))
                            .unwrap_or_else(|| "화면 구조 없음".into()),
                        if self.boxes || self.tool == Tool::Pick {
                            ""
                        } else {
                            " · 마우스 아래 상자만"
                        }
                    )))
                    .when(self.cursor, |v| v.child(small("커서 켬".into())))
                    .when_some(rec_secs, |v, s| {
                        v.child(
                            // 녹화도 기계가 하는 일 — 빨강은 실패에만 (screens::status)
                            h_flex()
                                .gap_1p5()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(State::Running.color(cx))
                                .child(status::dot(State::Running, cx))
                                .child(format!("녹화 {s}s")),
                        )
                    }),
            )
            .when_some(notice, |v, n| {
                v.child(
                    div()
                        .id("lv-notice")
                        .max_h(px(192.))
                        .overflow_y_scroll()
                        .p_3()
                        .rounded_xl()
                        .border_1()
                        .border_color(t.border)
                        .text_color(t.muted_foreground)
                        .child(SharedString::from(n)),
                )
            })
            .into_any_element()
    }

    fn render_act(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let working = self.working(cx);
        let sel_el = self
            .sel
            .and_then(|i| self.els.as_ref().and_then(|d| d.elements.get(i)).cloned());
        let selector = self.sel.and_then(|i| self.selector(i));
        let picked = card(cx)
            .child(card_head("고른 요소", vec![], cx))
            .child(match (sel_el, selector) {
                (Some(e), Some(sel)) => {
                    let (basis, fragile) = select::selector_basis(&sel);
                    let is_input = INPUTS.contains(&e.typ.as_str());
                    let typed = self.typed.read(cx).value().to_string();
                    let secret_warn = e.typ == "SecureTextField"
                        && !typed.is_empty()
                        && !is_secret_ref(&typed);
                    let actions: Vec<(&str, String, gpui_component::Icon)> = vec![
                        ("탭", format!("tap: {sel}"), lucide("hand")),
                        (
                            "나타날 때까지",
                            format!("wait: {{ for: {sel}, timeout: 10 }}"),
                            lucide("timer"),
                        ),
                        (
                            "보이는지 확인",
                            format!("expect: {{ visible: {sel} }}"),
                            IconName::CircleCheck.into(),
                        ),
                        (
                            "위로 쓸기",
                            format!("swipe: {{ on: {sel}, dir: up }}"),
                            IconName::ArrowUp.into(),
                        ),
                        (
                            "아래로 쓸기",
                            format!("swipe: {{ on: {sel}, dir: down }}"),
                            IconName::ArrowDown.into(),
                        ),
                    ];
                    v_flex()
                        .p_4()
                        .gap_3()
                        .child(
                            h_flex()
                                .gap_2()
                                .flex_wrap()
                                .child(badge(e.typ.clone(), BadgeTone::Muted, cx))
                                .child(if has_id(&e) {
                                    mono(format!("#{}", e.id.clone().unwrap_or_default()), cx)
                                        .into_any_element()
                                } else {
                                    badge("ID 없음 — 라벨로", BadgeTone::Warn, cx).into_any_element()
                                }),
                        )
                        .when_some(e.label.clone(), |v, l| {
                            v.child(div().text_sm().child(format!("\"{l}\"")))
                        })
                        .child(
                            mono(format!("@{},{} {}×{}", e.x, e.y, e.w, e.h), cx)
                                .text_color(t.muted_foreground),
                        )
                        .child(
                            v_flex()
                                .gap_0p5()
                                .px_2p5()
                                .py_2()
                                .rounded_md()
                                .bg(t.muted)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child("단계 대상")
                                        .child(badge(
                                            if fragile {
                                                format!("{basis} — 화면이 바뀌면 깨지기 쉬움")
                                            } else {
                                                basis.to_string()
                                            },
                                            if fragile { BadgeTone::Warn } else { BadgeTone::Muted },
                                            cx,
                                        )),
                                )
                                .child(mono(sel.clone(), cx)),
                        )
                        .when(is_input, |v| {
                            v.child(
                                v_flex()
                                    .gap_1p5()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .child(div().flex_1().child(Input::new(&self.typed).small()))
                                            .child(
                                                Button::new("lv-type")
                                                    .small()
                                                    .primary()
                                                    .icon(lucide("keyboard"))
                                                    .label("입력")
                                                    .disabled(working || typed.is_empty())
                                                    .on_click(cx.listener(|this, _, w, cx| {
                                                        this.type_text(w, cx)
                                                    })),
                                            ),
                                    )
                                    .when(e.typ == "SecureTextField", |v| {
                                        v.child(
                                            div()
                                                .text_xs()
                                                .text_color(t.muted_foreground)
                                                .child("비밀번호는 {secret:PASSWORD} (secrets.txt 키)"),
                                        )
                                    })
                                    .when(secret_warn, |v| {
                                        v.child(div().text_xs().text_color(t.warning).child(
                                            "비밀번호가 기록·시나리오에 그대로 남습니다 — {secret:키}로 쓰세요",
                                        ))
                                    }),
                            )
                        })
                        .child(
                            div().grid().grid_cols(2).gap_1p5().children(
                                actions.into_iter().enumerate().map(|(i, (label, step, icon))| {
                                    let b = Button::new(("lv-act", i))
                                        .small()
                                        .w_full()
                                        .icon(icon)
                                        .label(label)
                                        .disabled(working)
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.do_step(step.clone(), true, w, cx)
                                        }));
                                    if i == 0 {
                                        div().col_span(2).child(b.primary()).into_any_element()
                                    } else {
                                        b.into_any_element()
                                    }
                                }),
                            ),
                        )
                        .into_any_element()
                }
                _ => empty("화면을 눌러 요소를 고르세요", cx).into_any_element(),
            });
        let recorded = Some(()).map(|_| {
            let list = self.steps.update(cx, |s, cx| {
                s.disabled = working;
                s.render_list(true, cx)
            });
            card(cx)
                .child(card_head(
                    h_flex()
                        .gap_1p5()
                        .child(status::dot(State::Running, cx))
                        .child("기록 중인 단계")
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::NORMAL)
                                .text_color(t.muted_foreground)
                                .child("칸 누르고 글자 ↩ · 확인점 ⌘E · 나타날 때까지 ⌘⇧E"),
                        ),
                    vec![Button::new("lv-go-save")
                        .xsmall()
                        .ghost()
                        .label("저장하러 가기")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tab = LiveTab::Save;
                            cx.notify();
                        }))
                        .into_any_element()],
                    cx,
                ))
                .child(list)
        });
        let direct = card(cx)
            .child(card_head(
                h_flex()
                    .gap_1p5()
                    .child(IconName::SquareTerminal)
                    .child("단계 직접 실행"),
                vec![],
                cx,
            ))
            .child(
                h_flex()
                    .p_4()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.step_input).small()))
                    .child(
                        Button::new("lv-run-input")
                            .small()
                            .label("실행")
                            .disabled(working || self.step_input.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(|this, _, w, cx| this.run_input(w, cx))),
                    ),
            )
            .when_some(self.result.clone(), |c, r| {
                c.child(
                    v_flex()
                        .border_t_1()
                        .border_color(t.border)
                        .px_4()
                        .py_3()
                        .gap_1()
                        .text_xs()
                        .child(mono(r.step.clone(), cx).text_color(t.muted_foreground))
                        .child(if r.running {
                            status::line(State::Running, "실행 중…", cx).into_any_element()
                        } else {
                            div()
                                .id("lv-result")
                                .max_h(px(240.))
                                .overflow_y_scroll()
                                .font_family(t.mono_font_family.clone())
                                .text_color(if r.ok { t.success } else { t.danger })
                                .child(SharedString::from(r.text.clone()))
                                .into_any_element()
                        }),
                )
            });
        v_flex()
            .gap_3()
            .child(picked)
            .children(recorded)
            .child(direct)
            .into_any_element()
    }

    fn render_save(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let working = self.working(cx);
        let (count, from_launch, prev) = {
            let s = self.steps.read(cx);
            (s.steps.len(), s.from_launch, s.prev.clone())
        };
        let list = self.steps.update(cx, |s, cx| {
            s.disabled = working;
            s.render_list(false, cx)
        });
        v_flex()
            .gap_3()
            .child(
                card(cx)
                    .child(card_head(
                        "기록된 단계",
                        vec![div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(if from_launch {
                                "앱을 다시 켠 뒤부터"
                            } else if count > 0 {
                                "다시 켜기 전 것 포함"
                            } else {
                                ""
                            })
                            .into_any_element()],
                        cx,
                    ))
                    .child(list),
            )
            .children(self.save_panel.clone())
            .when(!prev.is_empty(), |v| {
                v.child(
                    card(cx)
                        .child(card_head(
                            h_flex()
                                .gap_1p5()
                                .child(lucide("clock").small())
                                .child(format!("이전 기록 {}", prev.len())),
                            vec![div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child("앱을 다시 켜며 비운 기록")
                                .into_any_element()],
                            cx,
                        ))
                        .children(prev.into_iter().enumerate().map(|(i, p)| {
                            let when = p
                                .name
                                .get(5..16)
                                .unwrap_or(&p.name)
                                .replacen('_', " ", 1);
                            h_flex()
                                .gap_2()
                                .px_4()
                                .py_2()
                                .border_t_1()
                                .border_color(t.border)
                                .text_xs()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(format!("{when} · 단계 {}개", p.count))
                                        .child(
                                            mono(p.first.join(" → "), cx)
                                                .truncate()
                                                .text_color(t.muted_foreground),
                                        ),
                                )
                                .child(
                                    Button::new(("lv-restore", i))
                                        .xsmall()
                                        .label("되살리기")
                                        .tooltip("이 기록을 지금 기록으로 (지금 기록은 이전 기록으로 남김)")
                                        .disabled(working)
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            let name = p.name.clone();
                                            this.steps.update(cx, |s, cx| s.restore(name, w, cx));
                                        })),
                                )
                        })),
                )
            })
            .into_any_element()
    }
}

/// 화면 구조 읽기 (`/api/elements`): `qakit do dump --settle 0.3` → `{code, output}`.
/// 개발 빌드에서는 `QAKIT_APP_DUMP=<파일>`이면 그 파일을 읽어요 (앱 없이 요소 상자를 눈으로 보려고).
pub fn dump_screen(jobs: &qakit_core::jobs::Jobs) -> Result<Json, String> {
    #[cfg(debug_assertions)]
    if let Some(f) = std::env::var_os("QAKIT_APP_DUMP") {
        let text = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
        return Ok(Json::from_pairs([
            ("code", Json::int(0)),
            ("output", Json::str(text)),
        ]));
    }
    jobs.run_do(
        &["dump".into(), "--settle".into(), "0.3".into()],
        Duration::from_secs(120),
    )
}

fn is_secret_ref(s: &str) -> bool {
    s.strip_prefix("{secret:")
        .and_then(|r| r.strip_suffix('}'))
        .is_some_and(|k| {
            !k.is_empty()
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

fn downloads() -> std::path::PathBuf {
    let d = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Downloads");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn stamp() -> String {
    let (y, mo, d, h, mi, s) = qakit_core::base::local_now();
    format!("{y:04}-{mo:02}-{d:02}-{h:02}-{mi:02}-{s:02}")
}

fn tilde(p: &std::path::Path) -> String {
    crate::shell::tilde(p)
}

impl Render for LiveView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        // 위 막대 · 폰 위 줄 · 폰 아래 줄 · 테두리 · 여백을 뺀 높이, 사이드바 · 도구 막대 · 오른쪽 칸을 뺀 폭.
        // 화면 이름은 위 막대(경로)에 있어서 머리글을 따로 두지 않아요 — 그만큼 폰을 키워요.
        self.max_h = vp.height - px(215.);
        self.max_w = (vp.width - px(720.)).max(px(240.));
        let column_w = self.phone_size().0 + px(22.);
        let t = cx.theme().clone();
        let lock = self.lock_text(cx);
        let steps_n = self.steps.read(cx).steps.len();
        let run_busy = self.run_busy(cx) && !self.ai_busy(cx);
        let ai_active = self.ai_active(cx);
        let tab_index = TABS.iter().position(|(t, _)| *t == self.tab).unwrap_or(0);
        let body = match self.tab {
            LiveTab::Act => self.render_act(cx),
            LiveTab::Run => match &self.run_panel {
                Some(p) => p.clone().into_any_element(),
                None => empty("기기를 준비한 뒤에 실행할 수 있습니다", cx).into_any_element(),
            },
            LiveTab::Save => self.render_save(cx),
        };
        v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Checkpoint, w, cx| this.checkpoint(false, w, cx)))
            .on_action(cx.listener(|this, _: &WaitCheckpoint, w, cx| this.checkpoint(true, w, cx)))
            .child(
                // 폰은 제 크기, 오른쪽 칸은 남는 너비를 써요. 줄바꿈(flex_wrap)을 하면 창이 조금만 좁아도
                // 오른쪽 칸이 폰 아래로 내려가 빈자리가 크게 남아서, 줄이되 넘기지 않아요.
                h_flex()
                    .items_start()
                    .gap_6()
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_start()
                            .gap_4()
                            .child(self.render_toolbar(cx))
                            .child(
                                v_flex()
                                    .w(column_w)
                                    .gap_2()
                                    .child(self.render_strip(cx))
                                    .child(self.render_screen(cx))
                                    .child(self.render_below(cx)),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(300.))
                            .max_w(px(520.))
                            .gap_3()
                            .child(self.render_status(cx))
                            .child(
                                TabBar::new("live-tabs")
                                    .segmented()
                                    .small()
                                    .selected_index(tab_index)
                                    .children(TABS.iter().map(|(id, label)| {
                                        let label = match id {
                                            LiveTab::Save if steps_n > 0 => {
                                                format!("{label} {steps_n}")
                                            }
                                            LiveTab::Run if run_busy => format!("{label} ●"),
                                            _ => label.to_string(),
                                        };
                                        Tab::new().label(label)
                                    }))
                                    .on_click(cx.listener(|this, i: &usize, _, cx| {
                                        this.tab = TABS[*i].0;
                                        cx.notify();
                                    })),
                            )
                            .when_some(lock, |v, l| {
                                // 기계가 조작하는 동안이라 실행 중 색 (사람 필요가 아님)
                                v.child(
                                    status::line(State::Running, l, cx)
                                        .px_3()
                                        .py_2()
                                        .rounded_lg()
                                        .bg(State::Running.color(cx).opacity(0.1)),
                                )
                            })
                            .child(body)
                            .when(ai_active, |v| {
                                v.child(
                                    v_flex().gap_1().child(self.activity.clone()).child(
                                        h_flex()
                                            .px_1()
                                            .gap_1()
                                            .text_xs()
                                            .text_color(t.muted_foreground)
                                            .child("AI가 조작 중입니다 — 대화는")
                                            .child(
                                                Button::new("lv-go-ai")
                                                    .xsmall()
                                                    .ghost()
                                                    .label("AI 화면에서")
                                                    .on_click(cx.listener(|_, _, _, cx| {
                                                        cx.emit(Nav::Ai(None))
                                                    })),
                                            ),
                                    ),
                                )
                            }),
                    ),
            )
    }
}

/// 상태 칸 점 색: 실시간(초록) · 스크린샷(노랑) · 아직 화면 없음(회색).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Live,
    Shot,
    Off,
}

/// 상태 칸을 정할 때 보는 것.
struct FeedState {
    has_device: bool,
    preparing: bool,
    streaming: bool,
    stream_mode: bool,
    /// `DeviceFeed::info`의 줄기 이름 (`H.264` · `스크린샷` · 아직이면 빈 값 …)
    source: &'static str,
    has_frame: bool,
}

/// 상태 칸 점과 말. 기기가 없거나 첫 장이 오기 전에는 초록 "실시간 0 fps"가 아니라 회색으로 그 까닭을 말해요.
fn feed_state(f: &FeedState) -> (Tone, String) {
    if !f.has_device {
        let why = if f.preparing {
            "기기 준비 중"
        } else {
            "기기 없음"
        };
        return (Tone::Off, why.into());
    }
    if !f.streaming {
        return (Tone::Off, "멈춤".into());
    }
    if !f.stream_mode || f.source == "스크린샷" {
        return (Tone::Shot, "스크린샷".into());
    }
    if !f.has_frame {
        return (Tone::Off, "화면 여는 중".into());
    }
    let label = if f.source == "H.264" {
        "실시간 (H.264)"
    } else {
        "실시간"
    };
    (Tone::Live, label.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 기기가 없거나 첫 장이 오기 전에는 초록 실시간으로 그리지 않아요.
    #[test]
    fn live_status_without_device_or_frame() {
        let f = |has_device, preparing, streaming, source, has_frame| {
            feed_state(&FeedState {
                has_device,
                preparing,
                streaming,
                stream_mode: true,
                source,
                has_frame,
            })
        };
        assert_eq!(
            f(false, false, true, "", false),
            (Tone::Off, "기기 없음".into())
        );
        assert_eq!(
            f(false, true, true, "", false),
            (Tone::Off, "기기 준비 중".into())
        );
        assert_eq!(
            f(true, false, true, "H.264", false),
            (Tone::Off, "화면 여는 중".into())
        );
        assert_eq!(
            f(true, false, true, "H.264", true),
            (Tone::Live, "실시간 (H.264)".into())
        );
        assert_eq!(
            f(true, false, true, "simscreen", true),
            (Tone::Live, "실시간".into())
        );
        assert_eq!(
            f(true, false, true, "스크린샷", true),
            (Tone::Shot, "스크린샷".into())
        );
        assert_eq!(
            f(true, false, false, "H.264", true),
            (Tone::Off, "멈춤".into())
        );
    }

    #[test]
    fn live_secret_ref() {
        assert!(is_secret_ref("{secret:PASSWORD}"));
        assert!(is_secret_ref("{secret:db_pw-2}"));
        assert!(!is_secret_ref("hunter2"));
        assert!(!is_secret_ref("{secret:}"));
        assert!(!is_secret_ref("{secret:a b}"));
    }
}
