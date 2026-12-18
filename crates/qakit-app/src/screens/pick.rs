//! 요소를 골라 AI 대화에 붙이기 (Orca Design Mode 참고: 고른 요소의 셀렉터 · 글자 · 주변을 글로 만들어 대화에 붙여요).
//!
//! 붙는 글은 AI가 `screen` 도구에서 보는 줄(`종류 #ID "라벨" @x,y 너비x높이`)과 같은 꼴에,
//! `tap` · `expect` 같은 도구의 `target`에 그대로 쓸 수 있는 대상을 더한 것이에요.
//! 사진은 붙이지 않아요 — 대화의 Claude Code는 qakit 도구만 쓰거나 앱 소스만 읽어서 사진 파일을 넘길 길이 마땅치 않고,
//! 눈으로 볼 게 있으면 `screenshot` 도구로 지금 화면을 직접 봐요.
//!
//! 말풍선은 보낸 글에서 이 덩어리를 떼어 칩으로 그려요(`split`). 글 꼴을 바꾸면 `split`도 같이 바꿔요.

use qakit_core::ui_data::{DumpElement, ParsedDump};

use crate::live::select::{has_id, selector_basis, selector_for};

/// 한 말에 붙이는 요소 수. 맡기기 · 시나리오로의 목표는 2000자까지라 넉넉히 들어가게요.
pub const MAX_PICKS: usize = 5;
/// 붙는 덩어리의 첫 줄 머리 (말풍선이 이것으로 찾아요).
pub const HEAD: &str = "[고른 요소";

/// 고른 요소 하나 (고른 때의 화면 구조에서 뽑은 것).
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub el: DumpElement,
    /// 도구 · 시나리오 대상 (`selector_for`).
    pub target: String,
    /// 대상이 기대는 것 (ID / 라벨 / 순서 …) · 깨지기 쉬운가.
    pub basis: &'static str,
    pub fragile: bool,
    /// 요소 안의 글자 (라벨 없는 셀 · 묶음이 무엇인지).
    pub inside: Vec<String>,
    /// 가까운 위 요소부터 (이름 있는 것만).
    pub path: Vec<String>,
    pub screen: Option<(i64, i64)>,
}

fn clip(s: &str, n: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        format!("{}…", one.chars().take(n - 1).collect::<String>())
    }
}

/// `Switch #Login.remember "기억하기"` — 칩 · 위 요소 이름.
pub fn name(e: &DumpElement) -> String {
    let mut s = e.typ.clone();
    if has_id(e) {
        s.push_str(&format!(" #{}", e.id.as_deref().unwrap_or_default()));
    }
    if let Some(l) = e.label.as_deref().filter(|l| !l.is_empty()) {
        s.push_str(&format!(" \"{}\"", clip(l, 40)));
    }
    s
}

/// `a`의 테두리 안에 `b`가 들어가는가.
fn contains(a: &DumpElement, b: &DumpElement) -> bool {
    a.x <= b.x && a.y <= b.y && a.x + a.w >= b.x + b.w && a.y + a.h >= b.y + b.h
}

/// 이름이 될 만한 위 요소 (앱 · 창 자체는 빼요).
fn named(e: &DumpElement) -> bool {
    !matches!(e.typ.as_str(), "Application" | "Window")
        && (has_id(e) || e.label.as_deref().is_some_and(|l| !l.is_empty()))
}

/// 화면 구조의 `i`번째 요소를 골라요.
///
/// 화면 구조(`parse_dump`)는 이름 없는 묶음을 빼서 깊이만으로는 위 · 안을 알 수 없어요
/// (빠진 부모 앞의 형제가 부모처럼 보여요). 그래서 테두리가 감싸는지도 같이 봐요.
pub fn pick_of(i: usize, dump: &ParsedDump, android: bool) -> Option<Pick> {
    let all = &dump.elements;
    let e = all.get(i)?.clone();
    let target = selector_for(i, all, android);
    let (basis, fragile) = selector_basis(&target);
    let own = e.label.clone().unwrap_or_default();
    let mut inside = Vec::new();
    for x in all[i + 1..].iter().take_while(|x| x.depth > e.depth) {
        if !contains(&e, x) {
            continue;
        }
        if let Some(l) = x.label.as_deref() {
            let l = clip(l, 40);
            if !l.is_empty() && l != own && !inside.contains(&l) {
                inside.push(l);
                if inside.len() == 3 {
                    break;
                }
            }
        }
    }
    let mut path = Vec::new();
    let mut depth = e.depth;
    for x in all[..i].iter().rev() {
        if x.depth < depth && contains(x, &e) {
            depth = x.depth;
            if named(x) {
                path.push(name(x));
                if path.len() == 2 {
                    break;
                }
            }
        }
    }
    Some(Pick {
        el: e,
        target,
        basis,
        fragile,
        inside,
        path,
        screen: dump.screen,
    })
}

impl Pick {
    /// 덩어리 안의 한 요소: `screen` 줄 꼴 + 대상 (+ 안 글자 · 위 요소).
    pub fn lines(&self, n: usize) -> String {
        let e = &self.el;
        let mut s = format!("{n}. {}", name(e));
        if let Some(v) = e.value.as_deref().filter(|v| !v.is_empty()) {
            s.push_str(&format!(" value=\"{}\"", clip(v, 40)));
        }
        if !e.enabled {
            s.push_str(" (disabled)");
        }
        if e.selected {
            s.push_str(" (selected)");
        }
        s.push_str(&format!(
            " @{},{} {}x{} — 대상: {}",
            e.x, e.y, e.w, e.h, self.target
        ));
        if self.basis != "ID" {
            s.push_str(&format!(" ({}", self.basis));
            if self.fragile {
                s.push_str(" · 화면이 바뀌면 다른 요소일 수 있음");
            }
            s.push(')');
        }
        if !self.inside.is_empty() {
            let q: Vec<String> = self.inside.iter().map(|l| format!("\"{l}\"")).collect();
            s.push_str(&format!("\n   안 글자: {}", q.join(", ")));
        }
        if !self.path.is_empty() {
            s.push_str(&format!("\n   위: {}", self.path.join(" › ")));
        }
        s
    }
}

/// 보낼 글: 사용자 말 + 고른 요소 덩어리. 말이 비면 `lead`를 말로 써요.
pub fn compose(text: &str, picks: &[Pick], lead: &str) -> String {
    let text = text.trim();
    if picks.is_empty() {
        return text.to_string();
    }
    let head = if text.is_empty() { lead } else { text };
    let screen = picks
        .iter()
        .find_map(|p| p.screen)
        .map(|(w, h)| format!(" · 좌표 pt(화면 {w}×{h})"))
        .unwrap_or_default();
    let mut out = format!(
        "{head}\n\n{HEAD} — 사용자가 qakit 앱 기기 화면에서 고름{screen} · 대상은 도구 target에 그대로 씀 · 고른 뒤 화면이 바뀌었을 수 있음]"
    );
    for (i, p) in picks.iter().enumerate() {
        out.push('\n');
        out.push_str(&p.lines(i + 1));
    }
    out
}

/// 보낸 글 → (말, 고른 요소 칩 이름들). 덩어리가 없으면 칩이 비어요.
pub fn split(msg: &str) -> (&str, Vec<String>) {
    let at = if msg.starts_with(HEAD) {
        Some(0)
    } else {
        msg.find(&format!("\n\n{HEAD}"))
    };
    let Some(at) = at else {
        return (msg, Vec::new());
    };
    let chips = msg[at..]
        .lines()
        .filter_map(|l| {
            let (n, rest) = l.split_once(". ")?;
            if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let short = rest.split(" @").next().unwrap_or(rest);
            Some(short.to_string())
        })
        .collect();
    (msg[..at].trim_end(), chips)
}

#[cfg(test)]
mod tests {
    use super::*;
    use qakit_core::ui_data::parse_dump;

    const DUMP: &str = r#"Screen 402x874
Application "TouchSample" @0,0 402x874
  Window @0,0 402x874
    Other #LoginViewController.view @0,0 402x874
      SecureTextField #LoginViewController.passwordField @24,370 354x34
      Other @24,420 354x31
        Text "자동 로그인" @24,420 260x31
        Switch #LoginViewController.rememberSwitch value="1" @300,420 51x31
      Other @24,460 354x31
        Text "옆 줄 글자" @24,460 260x31
      Button "로그인" @20,600 362x50
      Button "로그인" (disabled) @20,700 362x50
      Table #SettingsView.tableView @0,100 402x300
        Cell #SettingsView.notificationCell @0,100 402x44
          StaticText "알림" @16,110 100x20
          StaticText "켜짐" @300,110 60x20
"#;

    fn dump() -> ParsedDump {
        parse_dump(DUMP)
    }

    fn idx(d: &ParsedDump, f: impl Fn(&DumpElement) -> bool) -> usize {
        d.elements.iter().position(f).unwrap()
    }

    #[test]
    fn inside_and_path_ignore_dropped_parent() {
        // 이름 없는 줄 묶음(Other)이 빠져, 깊이로만 보면 비밀번호 칸이 스위치의 부모처럼 보이고
        // 다음 줄 글자가 비밀번호 칸 "안"처럼 보여요.
        let d = dump();
        let sw = pick_of(idx(&d, |e| e.typ == "Switch"), &d, false).unwrap();
        assert_eq!(sw.path, vec!["Other #LoginViewController.view"]);
        let pw = pick_of(idx(&d, |e| e.typ == "SecureTextField"), &d, false).unwrap();
        assert!(pw.inside.is_empty(), "{:?}", pw.inside);
    }

    #[test]
    fn pick_uses_id_and_screen_line() {
        let d = dump();
        let i = idx(&d, |e| e.typ == "Switch");
        let p = pick_of(i, &d, false).unwrap();
        assert_eq!(p.target, "LoginViewController.rememberSwitch");
        assert_eq!(p.basis, "ID");
        assert_eq!(p.path, vec!["Other #LoginViewController.view"]);
        assert_eq!(
            p.lines(1),
            "1. Switch #LoginViewController.rememberSwitch value=\"1\" @300,420 51x31 — 대상: LoginViewController.rememberSwitch\n   위: Other #LoginViewController.view"
        );
    }

    #[test]
    fn pick_without_id_says_basis_and_index() {
        let d = dump();
        let i = d
            .elements
            .iter()
            .enumerate()
            .filter(|(_, e)| e.typ == "Button")
            .map(|(i, _)| i)
            .nth(1)
            .unwrap();
        let p = pick_of(i, &d, false).unwrap();
        assert_eq!(p.target, "{ type: button, label: 로그인, index: 1 }");
        assert!(p.fragile);
        let l = p.lines(2);
        assert!(l.starts_with("2. Button \"로그인\" (disabled) @20,700 362x50 — 대상: { type: button, label: 로그인, index: 1 } (라벨 + 순서 · 화면이 바뀌면"), "{l}");
    }

    #[test]
    fn pick_of_cell_lists_inside_text_and_path() {
        let d = dump();
        let i = idx(&d, |e| e.typ == "Cell");
        let p = pick_of(i, &d, false).unwrap();
        assert_eq!(p.inside, vec!["알림", "켜짐"]);
        assert_eq!(
            p.path,
            vec![
                "Table #SettingsView.tableView",
                "Other #LoginViewController.view"
            ]
        );
    }

    #[test]
    fn compose_and_split_round_trip() {
        let d = dump();
        let a = pick_of(idx(&d, |e| e.typ == "Switch"), &d, false).unwrap();
        let b = pick_of(idx(&d, |e| e.typ == "Cell"), &d, false).unwrap();
        assert_eq!(compose("  그냥 말 ", &[], "x"), "그냥 말");
        let msg = compose(
            "이거 켜고 저장되는지 봐줘",
            &[a, b],
            "고른 요소를 봐 주세요",
        );
        assert!(msg.contains("좌표 pt(화면 402×874)"), "{msg}");
        let (head, chips) = split(&msg);
        assert_eq!(head, "이거 켜고 저장되는지 봐줘");
        assert_eq!(
            chips,
            vec![
                "Switch #LoginViewController.rememberSwitch value=\"1\"",
                "Cell #SettingsView.notificationCell"
            ]
        );
        // 말 없이 요소만: 말 자리에 lead.
        let only = compose(
            "",
            &[pick_of(1, &d, false).unwrap()],
            "고른 요소를 봐 주세요",
        );
        assert!(only.starts_with("고른 요소를 봐 주세요\n\n[고른 요소"));
        // 꼬리표 붙은 목표도 덩어리 앞에서 잘라요.
        let (h, c) = split(
            "[맡김 · 10분] 로그인 QA\n\n[고른 요소 — …]\n1. Button \"로그인\" @1,2 3x4 — 대상: x",
        );
        assert_eq!(h, "[맡김 · 10분] 로그인 QA");
        assert_eq!(c, vec!["Button \"로그인\""]);
        assert_eq!(
            split("평범한 말 1. 이건 칩 아님"),
            ("평범한 말 1. 이건 칩 아님", vec![])
        );
    }
}
