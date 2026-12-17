//! 파이썬 문자열 규칙을 그대로 따르는 작은 도구.
//!
//! 이식한 코드가 파이썬과 같은 출력을 내려면 공백 판정, 줄 나누기, `str()` 모양이 같아야 해요(D-3).

/// 파이썬 `str.isspace()`와 같은 공백 판정. Rust `char::is_whitespace`에 없는 `\x1c`~`\x1f`를 더해요.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// 파이썬 `str.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// 파이썬 `str.lstrip()`.
pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// 파이썬 `str.split()`(인자 없음): 공백 덩어리로 나누고 빈 조각은 버려요.
pub fn split_whitespace(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|part| !part.is_empty()).collect()
}

/// 파이썬 `str.splitlines()`: `\r\n`을 한 줄 끝으로 보고, 파이썬이 줄 끝으로 보는 문자를 모두 나눠요.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let is_break = matches!(
            c,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !is_break {
            continue;
        }
        lines.push(&s[start..i]);
        let mut end = i + c.len_utf8();
        if c == '\r' {
            if let Some(&(j, '\n')) = chars.peek() {
                chars.next();
                end = j + 1;
            }
        }
        start = end;
    }
    if start < s.len() {
        lines.push(&s[start..]);
    }
    lines
}

/// 정규식 `\s+#.*$`를 `re.sub`로 지운 결과: 공백 뒤에 `#`가 오는 첫 자리부터 끝까지 잘라요.
pub fn strip_trailing_comment(s: &str) -> &str {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut k = 0;
    while k < chars.len() {
        if is_space(chars[k].1) {
            let mut j = k;
            while j < chars.len() && is_space(chars[j].1) {
                j += 1;
            }
            if j < chars.len() && chars[j].1 == '#' {
                return &s[..chars[k].0];
            }
            k = j;
        } else {
            k += 1;
        }
    }
    s
}

/// 파이썬 `repr(str)`: 작은따옴표로 감싸고, 작은따옴표만 들어 있으면 큰따옴표로 감싸요.
pub fn repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitlines_matches_python() {
        assert_eq!(splitlines("a\r\nb\rc\nd"), vec!["a", "b", "c", "d"]);
        assert_eq!(splitlines("a\n\nb\n"), vec!["a", "", "b"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("x\u{2028}y"), vec!["x", "y"]);
    }

    #[test]
    fn trailing_comment_matches_regex() {
        assert_eq!(strip_trailing_comment("a: b  # c"), "a: b");
        assert_eq!(strip_trailing_comment("a: b#c"), "a: b#c");
        assert_eq!(strip_trailing_comment("a: \"x # y\""), "a: \"x");
        assert_eq!(strip_trailing_comment("a: b \t#"), "a: b");
    }

    #[test]
    fn repr_matches_python() {
        assert_eq!(repr_str("ko"), "'ko'");
        assert_eq!(repr_str("it's"), "\"it's\"");
        assert_eq!(repr_str("a'b\"c"), "'a\\'b\"c'");
    }
}
