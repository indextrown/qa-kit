//! 편집기 (R16, 웹 `Editor.tsx`): 시나리오 · 공통 단계 YAML 문법 강조, 고칠 때마다 형식 · ID 검사, `⌘S` 저장
//! (저장 사이에 밖에서 바뀌었으면 덮어쓰지 않고 알림), 되돌리기 · 실행, 태그, 새로 만들기, ID 찾기.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    actions, div, prelude::*, px, AnyElement, Context, Entity, EventEmitter, FontWeight,
    KeyBinding, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::jobs::{Jobs, RunRequest};
use qakit_core::py::Json;

use super::model;
use super::{badge, card, card_head, empty, mono, page_header, BadgeTone, Nav};

actions!(scenario_editor, [SaveFile]);

const CONTEXT: &str = "ScenarioEditor";

pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([KeyBinding::new("cmd-s", SaveFile, Some(CONTEXT))]);
}

#[derive(Clone)]
struct Src {
    text: String,
    hash: String,
    path: String,
}

pub struct EditorView {
    ws: Workspace,
    jobs: Option<Arc<Jobs>>,
    files: (Vec<String>, Vec<String>),
    filter: Entity<InputState>,
    kind: &'static str,
    name: String,
    src: Option<Src>,
    load_error: Option<String>,
    editor: Entity<EditorState>,
    check: Option<Json>,
    checking: bool,
    /// 검사를 늦추는 번호 (0.8초 안에 또 고치면 앞 검사는 건너뛰어요)
    check_gen: u64,
    saving: bool,
    msg: Option<(bool, String)>,
    /// 저장하려는데 편집하는 동안 파일이 밖에서 바뀜 → 다시 열기 · 덮어쓰기를 골라요.
    conflict: bool,
    id_query: Entity<InputState>,
    ids: Option<(i64, Vec<String>)>,
    id_gen: u64,
    new_tag: Entity<InputState>,
    creating: Option<&'static str>,
    new_name: Entity<InputState>,
}

impl EventEmitter<Nav> for EditorView {}

impl EditorView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("파일 찾기"));
        let id_query =
            cx.new(|cx| InputState::new(window, cx).placeholder("home_search, SortButton…"));
        let new_tag = cx.new(|cx| InputState::new(window, cx).placeholder("태그 추가 (smoke)"));
        let new_name = cx.new(|cx| InputState::new(window, cx).placeholder("이름"));
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("yaml")
                .line_number(true)
                .searchable(true)
        });
        cx.subscribe(&filter, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&editor, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.schedule_check(cx);
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&id_query, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search_ids(cx);
            }
        })
        .detach();
        cx.subscribe_in(&new_tag, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.add_tag(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&new_name, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.create(window, cx);
            }
        })
        .detach();
        let mut v = EditorView {
            ws,
            jobs: None,
            files: (Vec::new(), Vec::new()),
            filter,
            kind: "scenario",
            name: String::new(),
            src: None,
            load_error: None,
            editor,
            check: None,
            checking: false,
            check_gen: 0,
            saving: false,
            msg: None,
            conflict: false,
            id_query,
            ids: None,
            id_gen: 0,
            new_tag,
            creating: None,
            new_name,
        };
        v.load_files(cx);
        v.search_ids(cx);
        v
    }

    pub fn set_jobs(&mut self, jobs: Arc<Jobs>) {
        self.jobs = Some(jobs);
    }

    fn text(&self, cx: &gpui::App) -> String {
        self.editor.read(cx).value().to_string()
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
        self.src.as_ref().is_some_and(|s| s.text != self.text(cx))
    }

    fn load_files(&mut self, cx: &mut Context<Self>) {
        let ws = self.ws.clone();
        let task = cx
            .background_executor()
            .spawn(async move { qakit_core::ui_data::src_list(&ws) });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let names = |k: &str| -> Vec<String> {
                list.get(k)
                    .and_then(Json::as_list)
                    .map(|l| l.iter().map(Json::py_str).collect())
                    .unwrap_or_default()
            };
            let files = (names("scenario"), names("step"));
            let _ = this.update(cx, |this, cx| {
                this.files = files;
                cx.notify();
            });
        })
        .detach();
    }

    /// 새 파일 이름 칸을 열고 커서를 둬요 (`kind`: `scenario` · `step`).
    pub fn start_new(&mut self, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.creating = Some(kind);
        self.new_name.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// 파일 열기 (`kind`: `scenario` · `step`).
    pub fn open(
        &mut self,
        kind: &'static str,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.kind = kind;
        self.name = name.clone();
        self.src = None;
        self.check = None;
        self.msg = None;
        self.conflict = false;
        self.load_error = None;
        match qakit_core::ui_data::src_read(&self.ws, kind, &name) {
            Some(v) => {
                let src = Src {
                    text: v.get_str("text").unwrap_or("").to_string(),
                    hash: v.get_str("hash").unwrap_or("").to_string(),
                    path: v.get_str("path").unwrap_or("").to_string(),
                };
                let text = src.text.clone();
                self.src = Some(src);
                self.editor
                    .update(cx, |e, cx| e.set_value(text, window, cx));
                self.schedule_check(cx);
            }
            None => self.load_error = Some("파일이 없습니다".into()),
        }
        cx.notify();
    }

    fn schedule_check(&mut self, cx: &mut Context<Self>) {
        if self.src.is_none() {
            return;
        }
        self.check_gen += 1;
        let gen = self.check_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(800))
                .await;
            let job = this.update(cx, |this, cx| {
                (this.check_gen == gen).then(|| {
                    this.checking = true;
                    cx.notify();
                    (this.ws.clone(), this.kind, this.name.clone(), this.text(cx))
                })
            });
            let Ok(Some((ws, kind, name, text))) = job else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move { qakit_core::ui_data::check_src(&ws, kind, &name, &text) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.check_gen == gen {
                    this.check = Some(result);
                    this.checking = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn search_ids(&mut self, cx: &mut Context<Self>) {
        self.id_gen += 1;
        let gen = self.id_gen;
        let (ws, term) = (self.ws.clone(), self.id_query.read(cx).value().to_string());
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            if this
                .update(cx, |this, _| this.id_gen != gen)
                .unwrap_or(true)
            {
                return;
            }
            let v = cx
                .background_executor()
                .spawn(async move { qakit_core::ui_data::ids_search(&ws, &term) })
                .await;
            let total = match v.get("total") {
                Some(Json::Int(s)) => s.parse().unwrap_or(0),
                _ => 0,
            };
            let ids: Vec<String> = v
                .get("ids")
                .and_then(Json::as_list)
                .map(|l| l.iter().map(Json::py_str).collect())
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.id_gen == gen {
                    this.ids = Some((total, ids));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src) = self.src.clone() else { return };
        if self.saving || !self.dirty(cx) {
            return;
        }
        self.saving = true;
        self.msg = None;
        cx.notify();
        let (ws, kind, name, text) = (self.ws.clone(), self.kind, self.name.clone(), self.text(cx));
        let task = cx.background_executor().spawn(async move {
            let r = qakit_core::ui_data::save_src(
                &ws,
                kind,
                &name,
                Some(&text),
                false,
                Some(&src.hash),
            );
            (r, text)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (r, text) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match r {
                    Ok(v) => {
                        // 줄바꿈으로 끝나게 저장했으면 편집기 글도 맞춰요 (웹과 같아요).
                        let saved = if text.ends_with('\n') {
                            text
                        } else {
                            let t = format!("{text}\n");
                            let t2 = t.clone();
                            // 글 전체를 바꾸면 커서가 맨 앞으로 가요 → 있던 자리로 되돌려요.
                            this.editor.update(cx, |e, cx| {
                                let pos = e.cursor_position();
                                e.set_value(t2, window, cx);
                                e.set_cursor_position(pos, window, cx);
                            });
                            t
                        };
                        if let Some(src) = this.src.as_mut() {
                            src.text = saved;
                            src.hash = v.get_str("hash").unwrap_or("").to_string();
                        }
                        let check = v.get("check").cloned().unwrap_or(Json::Null);
                        let warn = check
                            .get("unknownIds")
                            .and_then(Json::as_list)
                            .is_some_and(|l| !l.is_empty());
                        this.msg = Some((
                            true,
                            format!(
                                "{} 저장{}",
                                v.get_str("saved").unwrap_or(""),
                                if warn {
                                    " (앱에 없는 ID 경고 있음)"
                                } else {
                                    ""
                                }
                            ),
                        ));
                        this.check = Some(check);
                    }
                    Err(e) => {
                        this.conflict = e.starts_with("편집하는 동안");
                        this.msg = Some((false, e));
                    }
                }
                if this.msg.as_ref().is_some_and(|(ok, _)| *ok) {
                    this.conflict = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 충돌: 밖에서 바뀐 지금 파일을 기준으로 삼고 내 글로 덮어써요.
    fn overwrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = qakit_core::ui_data::src_read(&self.ws, self.kind, &self.name) else {
            self.msg = Some((false, "파일이 없습니다".into()));
            cx.notify();
            return;
        };
        if let Some(src) = self.src.as_mut() {
            src.hash = now.get_str("hash").unwrap_or("").to_string();
            // 밖에서 바뀐 글이 지금 편집기 글과 같으면 저장할 것이 없어요.
            src.text = now.get_str("text").unwrap_or("").to_string();
        }
        self.conflict = false;
        self.msg = None;
        self.save(window, cx);
        cx.notify();
    }

    /// 충돌: 내 수정을 버리고 밖에서 바뀐 파일을 다시 열어요.
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (kind, name) = (self.kind, self.name.clone());
        self.open(kind, name, window, cx);
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(src) = &self.src {
            let t = src.text.clone();
            self.editor.update(cx, |e, cx| e.set_value(t, window, cx));
            self.msg = None;
            cx.notify();
        }
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_component::WindowExt;
        let Some(jobs) = self.jobs.clone() else {
            window.push_notification("기기를 준비한 뒤에 실행할 수 있습니다", cx);
            return;
        };
        let reuse = crate::state::model(cx).read(cx).settings.run_reuse;
        let req = RunRequest {
            scenarios: vec![Json::str(self.name.clone())],
            tags: Vec::new(),
            options: Json::from_pairs([
                ("reuse", Json::Bool(reuse)),
                ("stop", Json::Null),
                ("precheck", Json::Bool(false)),
            ]),
        };
        let task = cx
            .background_executor()
            .spawn(async move { jobs.start_run(&req, None) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |_, window, cx| match r {
                Ok(_) => cx.emit(Nav::Scenarios),
                Err(e) => window.push_notification(format!("실행하지 못함: {e}"), cx),
            });
        })
        .detach();
    }

    fn insert_id(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let pos = self.editor.read(cx).cursor_position();
        let text = model::id_insert_text(
            &self.text(cx),
            pos.line as usize,
            pos.character as usize,
            &id,
        );
        self.editor.update(cx, |e, cx| {
            e.insert(text, window, cx);
            e.focus(window, cx);
        });
    }

    fn set_tags(&mut self, tags: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let next = model::set_tags(&self.text(cx), &tags);
        self.editor
            .update(cx, |e, cx| e.set_value(next, window, cx));
        self.schedule_check(cx);
        cx.notify();
    }

    fn add_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.new_tag.read(cx).value().trim().to_string();
        let mut tags = model::read_tags(&self.text(cx));
        if !t.is_empty() && !tags.contains(&t) {
            tags.push(t);
            self.set_tags(tags, window, cx);
        }
        self.new_tag.update(cx, |s, cx| s.set_value("", window, cx));
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.creating else { return };
        let n = self.new_name.read(cx).value().trim().to_string();
        if n.is_empty() {
            return;
        }
        let text = if kind == "scenario" {
            model::new_scenario_text(&n)
        } else {
            model::NEW_STEP_TEXT.to_string()
        };
        match qakit_core::ui_data::save_src(&self.ws, kind, &n, Some(&text), true, None) {
            Ok(_) => {
                self.creating = None;
                self.new_name
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.load_files(cx);
                self.open(kind, n, window, cx);
            }
            Err(e) => {
                self.msg = Some((false, e));
                cx.notify();
            }
        }
    }

    fn file_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self.filter.read(cx).value().to_lowercase();
        let muted = cx.theme().muted_foreground;
        let section = |kind: &'static str, names: &Vec<String>, cx: &mut Context<Self>| {
            let creating = self.creating == Some(kind);
            v_flex()
                .p_2()
                .child(
                    h_flex()
                        .px_1p5()
                        .pb_1()
                        .justify_between()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted)
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    Icon::new(if kind == "scenario" {
                                        super::lucide("file-code")
                                    } else {
                                        super::lucide("layers")
                                    })
                                    .xsmall(),
                                )
                                .child(if kind == "scenario" {
                                    "시나리오"
                                } else {
                                    "공통 단계"
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("new-{kind}")))
                                .ghost()
                                .xsmall()
                                .icon(IconName::Plus)
                                .tooltip("새로 만들기")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_new(kind, window, cx)
                                })),
                        ),
                )
                .when(creating, |v| {
                    v.child(
                        h_flex()
                            .mb_1()
                            .px_1()
                            .gap_1()
                            .child(div().flex_1().child(Input::new(&self.new_name).xsmall()))
                            .child(
                                Button::new(SharedString::from(format!("make-{kind}")))
                                    .xsmall()
                                    .label("만들기")
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.create(window, cx)),
                                    ),
                            ),
                    )
                })
                .children(
                    names
                        .iter()
                        .filter(|n| q.is_empty() || n.to_lowercase().contains(&q))
                        .map(|n| {
                            let active = self.kind == kind && &self.name == n;
                            let name = n.clone();
                            mono(n.clone(), cx)
                                .id(SharedString::from(format!("file-{kind}-{n}")))
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .truncate()
                                .cursor_pointer()
                                .when(active, |d| {
                                    d.bg(cx.theme().muted)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().foreground)
                                })
                                .when(!active, |d| d.text_color(muted))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open(kind, name.clone(), window, cx)
                                }))
                        }),
                )
        };
        let (scen, steps) = self.files.clone();
        card(cx)
            .w(px(220.))
            .flex_shrink_0()
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Input::new(&self.filter)
                            .small()
                            .prefix(Icon::new(IconName::Search).small()),
                    ),
            )
            .child(section("scenario", &scen, cx))
            .child(section("step", &steps, cx))
    }

    fn side(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let check_body: AnyElement = match &self.check {
            None => empty("파일을 열면 고칠 때마다 검사합니다", cx).into_any_element(),
            Some(c) => {
                let unknown: Vec<String> = c
                    .get("unknownIds")
                    .and_then(Json::as_list)
                    .map(|l| l.iter().map(Json::py_str).collect())
                    .unwrap_or_default();
                let line = |icon: IconName, color, text: String| {
                    h_flex()
                        .items_start()
                        .gap_1p5()
                        .text_color(color)
                        .child(Icon::new(icon).small().mt_0p5())
                        .child(div().flex_1().min_w_0().child(text))
                };
                v_flex()
                    .p_4()
                    .gap_2()
                    .text_xs()
                    .child(if let Some(p) = c.get_str("problem") {
                        line(IconName::CircleX, cx.theme().danger, p.to_string())
                    } else if !unknown.is_empty() {
                        line(
                            IconName::TriangleAlert,
                            cx.theme().warning,
                            format!("앱에 없는 ID {}개", unknown.len()),
                        )
                    } else {
                        let steps = match c.get("steps") {
                            Some(Json::Int(s)) => s.clone(),
                            _ => "0".into(),
                        };
                        line(
                            IconName::CircleCheck,
                            cx.theme().success,
                            format!("형식·ID 통과 · 단계 {steps}개 (use: 펼침)"),
                        )
                    })
                    .when(c.get_str("problem").is_none(), |v| {
                        v.children(
                            unknown
                                .into_iter()
                                .map(|i| mono(i, cx).text_color(cx.theme().warning)),
                        )
                    })
                    .into_any_element()
            }
        };
        let tags = model::read_tags(&self.text(cx));
        let (total, ids) = self.ids.clone().unwrap_or((0, Vec::new()));
        v_flex()
            .w(px(300.))
            .flex_shrink_0()
            .gap_4()
            .child(
                card(cx)
                    .child(card_head(
                        "검사",
                        if self.checking {
                            vec![Icon::new(IconName::LoaderCircle)
                                .small()
                                .text_color(muted)
                                .into_any_element()]
                        } else {
                            vec![]
                        },
                        cx,
                    ))
                    .child(check_body),
            )
            .when(self.kind == "scenario" && self.src.is_some(), |v| {
                v.child(
                    card(cx)
                        .child(card_head(
                            h_flex()
                                .gap_1p5()
                                .child(super::lucide("tag").small())
                                .child("태그"),
                            vec![],
                            cx,
                        ))
                        .child(
                            v_flex()
                                .p_4()
                                .gap_2()
                                .child(if tags.is_empty() {
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child("없음")
                                        .into_any_element()
                                } else {
                                    h_flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(tags.iter().map(|t| {
                                            let rest: Vec<String> =
                                                tags.iter().filter(|x| *x != t).cloned().collect();
                                            h_flex()
                                                .gap_1()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(cx.theme().muted)
                                                .child(mono(t.clone(), cx))
                                                .child(
                                                    Button::new(SharedString::from(format!(
                                                        "untag-{t}"
                                                    )))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Close)
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.set_tags(rest.clone(), window, cx)
                                                        },
                                                    )),
                                                )
                                        }))
                                        .into_any_element()
                                })
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex_1()
                                                .child(Input::new(&self.new_tag).xsmall()),
                                        )
                                        .child(
                                            Button::new("add-tag").xsmall().label("추가").on_click(
                                                cx.listener(|this, _, window, cx| {
                                                    this.add_tag(window, cx)
                                                }),
                                            ),
                                        ),
                                ),
                        ),
                )
            })
            .child(
                card(cx)
                    .child(card_head(
                        "ID 찾기",
                        vec![div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("앱 ID {total}개"))
                            .into_any_element()],
                        cx,
                    ))
                    .child(
                        v_flex()
                            .p_2()
                            .gap_1()
                            .child(
                                Input::new(&self.id_query)
                                    .small()
                                    .prefix(Icon::new(IconName::Search).small()),
                            )
                            .child(
                                v_flex()
                                    .id("id-list")
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .children(ids.into_iter().map(|i| {
                                        let id = i.clone();
                                        mono(i.clone(), cx)
                                            .id(SharedString::from(format!("id-{i}")))
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .truncate()
                                            .cursor_pointer()
                                            .text_color(muted)
                                            .hover(|s| s.bg(gpui::transparent_black()))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.insert_id(id.clone(), window, cx)
                                            }))
                                    })),
                            ),
                    ),
            )
    }
}

impl Render for EditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.dirty(cx);
        let mut actions: Vec<AnyElement> = Vec::new();
        if self.src.is_some() {
            actions.push(
                Button::new("revert")
                    .icon(IconName::Undo2)
                    .label("되돌리기")
                    .disabled(!dirty)
                    .on_click(cx.listener(|this, _, window, cx| this.revert(window, cx)))
                    .into_any_element(),
            );
            actions.push(
                Button::new("save")
                    .primary()
                    .icon(super::lucide("save"))
                    .label("저장")
                    .loading(self.saving)
                    .disabled(!dirty)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                    .into_any_element(),
            );
            if self.kind == "scenario" {
                actions.push(
                    Button::new("run")
                        .icon(IconName::Play)
                        .label("실행")
                        .disabled(dirty)
                        .tooltip(if dirty {
                            "먼저 저장하세요"
                        } else {
                            "이 시나리오 실행"
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.run(window, cx)))
                        .into_any_element(),
                );
            }
        }
        let main: AnyElement = if self.name.is_empty() {
            card(cx)
                .child(empty("왼쪽에서 파일을 고르세요", cx))
                .into_any_element()
        } else if let Some(src) = &self.src {
            card(cx)
                .child(card_head(
                    h_flex()
                        .gap_2()
                        .child(mono(src.path.clone(), cx))
                        .when(dirty, |h| h.child(badge("저장 안 됨", BadgeTone::Warn, cx))),
                    vec![],
                    cx,
                ))
                .when(self.conflict, |c| {
                    c.child(
                        h_flex()
                            .px_4()
                            .py_2()
                            .gap_2()
                            .bg(cx.theme().danger.opacity(0.08))
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child("편집하는 동안 밖에서 파일이 바뀌었어요"),
                            )
                            .child(
                                Button::new("reopen")
                                    .small()
                                    .label("다시 열기")
                                    .tooltip("밖에서 바뀐 파일을 열어요 (내 수정은 버려요)")
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.reopen(window, cx)),
                                    ),
                            )
                            .child(
                                Button::new("overwrite")
                                    .small()
                                    .danger()
                                    .label("내 것으로 덮어쓰기")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.overwrite(window, cx)
                                    })),
                            ),
                    )
                })
                .child(
                    Editor::new(&self.editor)
                        .h(px(560.))
                        .font_family(cx.theme().mono_font_family.clone()),
                )
                .into_any_element()
        } else {
            card(cx)
                .child(empty(
                    self.load_error
                        .clone()
                        .unwrap_or_else(|| "불러오는 중…".into()),
                    cx,
                ))
                .into_any_element()
        };
        v_flex()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &SaveFile, window, cx| this.save(window, cx)))
            .child(page_header(
                "편집",
                "시나리오·공통 단계 YAML을 고치고 바로 검사·저장·실행합니다. ⌘S 저장.",
                actions,
                cx,
            ))
            .child(
                h_flex()
                    .items_start()
                    .gap_5()
                    .child(self.file_list(cx))
                    .child(v_flex().flex_1().min_w_0().child(main).when_some(
                        self.msg.clone().filter(|_| !self.conflict),
                        |v, (ok, text)| {
                            v.child(
                                div()
                                    .mt_3()
                                    .text_xs()
                                    .text_color(if ok {
                                        cx.theme().success
                                    } else {
                                        cx.theme().danger
                                    })
                                    .child(text),
                            )
                        },
                    ))
                    .child(self.side(cx)),
            )
    }
}
