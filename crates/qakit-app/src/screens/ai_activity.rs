//! AI(qakit mcp)가 하는 일 (`AiActivity.tsx`): 가장 최근 AI 세션의 도구 기록 · 지금 하는 일 · 보고한 문제.
//! 라이브 화면은 이것으로 조작을 잠그고(`busy`), AI 화면은 그대로 보여 줘요.

use std::time::{Duration, Instant};

use gpui::{div, prelude::*, px, Context, FontWeight, SharedString, Window};
use gpui_component::{h_flex, v_flex, ActiveTheme, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::py::Json;

use super::{badge, card, card_head, lucide, BadgeTone};

/// 도구 이름 → 사람 말.
pub fn tool_label(tool: &str) -> &str {
    match tool {
        "get_testing_guide" => "지침 읽기",
        "launch" => "앱 새로 켜기",
        "screen" => "화면 읽기",
        "screenshot" => "사진 보기",
        "tap" => "탭",
        "type_text" => "입력",
        "swipe" => "쓸기",
        "wait_for" => "기다림",
        "expect" => "확인",
        "step" => "단계",
        "recorded_steps" => "기록 보기",
        "long_press" => "길게 누르기",
        "drag" => "끌기",
        "tap_point" => "좌표 탭",
        "list_scenarios" => "시나리오 목록",
        "run_scenario" => "시나리오 실행",
        "save_scenario" => "시나리오 저장",
        "report_issue" => "문제 보고",
        other => other,
    }
}

fn short(v: &Json) -> String {
    match v {
        Json::Str(s) => s.clone(),
        other => other.dumps(None),
    }
}

/// 도구 인자 → 한 줄 (대상 · 글자 · 조건 등) (`what`).
pub fn tool_what(args: &Json) -> String {
    let pick = ["target", "into", "on", "condition", "name", "yaml", "title"]
        .iter()
        .find_map(|k| args.get(k).filter(|v| !matches!(v, Json::Null)));
    let mut out = pick.map(short).unwrap_or_default();
    if let Some(t) = args.get("text").filter(|v| !matches!(v, Json::Null)) {
        out += &format!(" ← \"{}\"", t.py_str());
    }
    if let Some(d) = args.get("dir").filter(|v| v.truthy()) {
        out += &format!(" {}", d.py_str());
    }
    if let Some(e) = args.get("expect").filter(|v| v.truthy()) {
        out += &format!(" → {}", short(e));
    }
    out
}

fn f64_of(v: Option<&Json>) -> Option<f64> {
    match v {
        Some(Json::Float(f)) => Some(*f),
        Some(Json::Int(s)) => s.parse().ok(),
        _ => None,
    }
}

/// 최근 AI 세션 상태 (`/api/ai`).
#[derive(Clone, Debug, Default)]
pub struct AiNow {
    pub session: Option<String>,
    pub dir: Option<String>,
    pub client: Option<String>,
    pub active: bool,
    pub total: usize,
    /// (도구, 인자, 시작 unix 초)
    pub now: Option<(String, Json, f64)>,
    pub issues: Vec<Json>,
}

pub struct AiActivity {
    ws: Workspace,
    pub state: AiNow,
    rows: Vec<Json>,
    since: usize,
    open: bool,
    polling: bool,
    next_poll: Instant,
}

impl AiActivity {
    pub fn new(ws: Workspace, cx: &mut Context<Self>) -> AiActivity {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                break;
            }
        })
        .detach();
        AiActivity {
            ws,
            state: AiNow::default(),
            rows: Vec::new(),
            since: 0,
            open: true,
            polling: false,
            next_poll: Instant::now(),
        }
    }

    /// AI가 조작 중 (도구를 부르는 중) — 라이브 화면 손 조작을 잠가요.
    pub fn busy(&self) -> bool {
        self.state.now.is_some()
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.state.now.is_some() {
            cx.notify(); // 지난 초 표시
        }
        if self.polling || Instant::now() < self.next_poll {
            return;
        }
        self.polling = true;
        let (ws, since) = (self.ws.clone(), self.since);
        let task = cx
            .background_executor()
            .spawn(async move { qakit_core::ui_data::ai_latest(&ws, since) });
        cx.spawn(async move |this, cx| {
            let st = task.await;
            let _ = this.update(cx, |this, cx| {
                this.polling = false;
                this.apply(&st);
                this.next_poll = Instant::now()
                    + if this.state.active {
                        Duration::from_millis(700)
                    } else {
                        Duration::from_secs(4)
                    };
                cx.notify();
            });
        })
        .detach();
    }

    fn apply(&mut self, st: &Json) {
        let session = st.get_str("session").map(String::from);
        if session != self.state.session {
            self.since = 0;
            self.rows.clear();
        }
        let rows: &[Json] = st
            .get("rows")
            .and_then(Json::as_list)
            .map(|l| l.as_slice())
            .unwrap_or(&[]);
        let total = f64_of(st.get("total")).map(|t| t as usize);
        if !rows.is_empty() {
            self.since = total.unwrap_or(self.since + rows.len());
            self.rows.extend(rows.iter().cloned());
            let n = self.rows.len();
            if n > 200 {
                self.rows.drain(..n - 200);
            }
        } else if let Some(t) = total {
            self.since = t;
        }
        let now = st.get("now").filter(|n| n.is_dict()).map(|n| {
            (
                n.get_str("tool").unwrap_or_default().to_string(),
                n.get("args").cloned().unwrap_or(Json::Null),
                f64_of(n.get("started")).unwrap_or(0.),
            )
        });
        self.state = AiNow {
            session,
            dir: st.get_str("dir").map(String::from),
            client: st.get_str("client").map(String::from),
            active: st.get("active").is_some_and(Json::truthy),
            total: total.unwrap_or(0),
            now,
            issues: st
                .get("issues")
                .and_then(Json::as_list)
                .map(|l| l.to_vec())
                .unwrap_or_default(),
        };
    }
}

impl Render for AiActivity {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(session) = self.state.session.clone() else {
            return div().into_any_element();
        };
        let t = cx.theme().clone();
        let started = session.replacen('_', " ", 1);
        let s = &self.state;
        let mono = t.mono_font_family.clone();
        let head = h_flex()
            .id("ai-activity-toggle")
            .gap_1p5()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.open = !this.open;
                cx.notify();
            }))
            .child(
                Icon::new(if self.open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .xsmall(),
            )
            .child(Icon::new(IconName::Bot).xsmall())
            .child("AI 활동")
            .child(if s.active {
                badge(
                    if s.now.is_some() {
                        "조작 중"
                    } else {
                        "연결됨"
                    },
                    BadgeTone::Warn,
                    cx,
                )
                .into_any_element()
            } else {
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .font_weight(FontWeight::NORMAL)
                    .child("끝남")
                    .into_any_element()
            });
        let row =
            |r: &Json| {
                let ok = r.get("ok").is_some_and(Json::truthy);
                let summary = r.get_str("summary").unwrap_or_default().to_string();
                let first_bad = summary
                    .lines()
                    .find(|l| l.contains('❌'))
                    .or_else(|| summary.lines().next())
                    .unwrap_or_default()
                    .to_string();
                let args = r.get("args").cloned().unwrap_or(Json::Null);
                v_flex()
                    .text_xs()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Icon::new(if ok {
                                    IconName::CircleCheck
                                } else {
                                    IconName::CircleX
                                })
                                .xsmall()
                                .text_color(if ok {
                                    t.success
                                } else {
                                    t.danger
                                }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(mono.clone())
                                    .text_color(t.muted_foreground)
                                    .child(
                                        r.get_str("at")
                                            .and_then(|a| a.get(11..19))
                                            .unwrap_or_default()
                                            .to_string(),
                                    ),
                            )
                            .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(
                                tool_label(r.get_str("tool").unwrap_or_default()).to_string(),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono.clone())
                                    .text_color(t.muted_foreground)
                                    .child(tool_what(&args)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(mono.clone())
                                    .text_color(t.muted_foreground)
                                    .child(format!(
                                        "{}s",
                                        r.get("seconds").map(Json::py_str).unwrap_or_default()
                                    )),
                            ),
                    )
                    .when_some(r.get_str("why").filter(|w| !w.is_empty()), |v, why| {
                        v.child(
                            div()
                                .ml_5()
                                .text_color(t.muted_foreground)
                                .child(format!("— {why}")),
                        )
                    })
                    .when(!ok, |v| {
                        v.child(
                            div()
                                .ml_5()
                                .truncate()
                                .font_family(mono.clone())
                                .text_color(t.danger)
                                .child(first_bad),
                        )
                    })
            };
        let now_unix = qakit_core::base::unix_now();
        card(cx)
            .child(card_head(
                head,
                vec![div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(format!(
                        "{} · {started} · {}번",
                        s.client.clone().unwrap_or_else(|| "AI".into()),
                        s.total
                    ))
                    .into_any_element()],
                cx,
            ))
            .when(self.open, |c| {
                c.child(
                    v_flex()
                        .id("ai-activity-rows")
                        .max_h(px(288.))
                        .overflow_y_scroll()
                        .px_4()
                        .py_3()
                        .gap_1p5()
                        .when(self.rows.is_empty() && s.now.is_none(), |v| {
                            v.child(
                                div()
                                    .py_4()
                                    .text_center()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child("아직 도구 호출이 없습니다"),
                            )
                        })
                        .children(self.rows.iter().map(row))
                        .when_some(s.now.clone(), |v, (tool, args, started)| {
                            v.child(
                                h_flex()
                                    .gap_1p5()
                                    .text_xs()
                                    .child(
                                        lucide("loader-circle")
                                            .xsmall()
                                            .text_color(t.muted_foreground),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(tool_label(&tool).to_string()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono.clone())
                                            .text_color(t.muted_foreground)
                                            .child(tool_what(&args)),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_color(t.muted_foreground)
                                            .child(format!(
                                                "{}s",
                                                (now_unix - started).max(0.).round()
                                            )),
                                    ),
                            )
                        }),
                )
                .when(!s.issues.is_empty(), |c| {
                    c.child(
                        v_flex()
                            .border_t_1()
                            .border_color(t.border)
                            .px_4()
                            .py_3()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(lucide("bug").xsmall())
                                    .child(format!("보고한 문제 {}", s.issues.len())),
                            )
                            .children(s.issues.iter().map(|x| {
                                let sev = x.get_str("severity").unwrap_or_default().to_string();
                                let tone = match sev.as_str() {
                                    "높음" => BadgeTone::Bad,
                                    "중간" => BadgeTone::Warn,
                                    _ => BadgeTone::Muted,
                                };
                                h_flex()
                                    .gap_2()
                                    .text_xs()
                                    .child(badge(sev, tone, cx))
                                    .child(div().flex_1().min_w_0().truncate().child(
                                        SharedString::from(
                                            x.get_str("title").unwrap_or_default().to_string(),
                                        ),
                                    ))
                            }))
                            .when_some(s.dir.clone(), |v, d| {
                                v.child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child(format!("results/{d}/issues.md")),
                                )
                            }),
                    )
                })
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_tool_what_line() {
        let args =
            Json::loads(r#"{"into": "LoginView.email", "text": "a@b.c", "why": "x"}"#).unwrap();
        assert_eq!(tool_what(&args), "LoginView.email ← \"a@b.c\"");
        let args = Json::loads(r#"{"on": {"id": "list"}, "dir": "up"}"#).unwrap();
        assert_eq!(tool_what(&args), "{\"id\": \"list\"} up");
        assert_eq!(tool_label("type_text"), "입력");
        assert_eq!(tool_label("new_tool"), "new_tool");
    }
}
