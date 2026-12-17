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

/// 파이썬 `float(text)`: 앞뒤 공백을 빼고 읽어요. `inf` · `nan`도 받아요.
pub fn parse_float(text: &str) -> Option<f64> {
    strip(text).parse::<f64>().ok()
}

/// 파이썬 `str.splitlines(keepends=True)`.
pub fn splitlines_keepends(s: &str) -> Vec<&str> {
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
        let mut end = i + c.len_utf8();
        if c == '\r' {
            if let Some(&(j, '\n')) = chars.peek() {
                chars.next();
                end = j + 1;
            }
        }
        lines.push(&s[start..end]);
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

/// 파이썬 `str.rstrip()`.
pub fn rstrip(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

// ─────────────────────────────── 파일 ───────────────────────────────

/// 파이썬 텍스트 모드의 줄 끝 바꾸기(`newline=None`): `\r\n`과 `\r`를 `\n`으로.
pub fn universal_newlines(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_string();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// `Path.read_text(encoding="utf-8")`: UTF-8이 아니면 오류예요.
pub fn read_text(path: &std::path::Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8(bytes)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(universal_newlines(&text))
}

/// `Path.read_text(encoding="utf-8", errors="replace")`.
pub fn read_text_lossy(path: &std::path::Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(universal_newlines(&String::from_utf8_lossy(&bytes)))
}

// ─────────────────────────────── 숫자 ───────────────────────────────

/// 파이썬 `repr(float)`: 가장 짧은 자릿수, 소수점 자리가 -4 이하이거나 16을 넘으면 지수 표기(`1e+16`, `1e-05`).
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0.0".into()
        } else {
            "0.0".into()
        };
    }
    let (digits, decpt) = shortest_digits(f);
    let sign = if f < 0.0 { "-" } else { "" };
    let n = digits.len() as i32;
    if decpt <= -4 || decpt > 16 {
        let mut out = format!("{sign}{}", &digits[..1]);
        if n > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let exp = decpt - 1;
        out.push_str(&format!(
            "e{}{:02}",
            if exp < 0 { '-' } else { '+' },
            exp.abs()
        ));
        return out;
    }
    if decpt <= 0 {
        format!("{sign}0.{}{digits}", "0".repeat((-decpt) as usize))
    } else if decpt >= n {
        format!("{sign}{digits}{}.0", "0".repeat((decpt - n) as usize))
    } else {
        format!(
            "{sign}{}.{}",
            &digits[..decpt as usize],
            &digits[decpt as usize..]
        )
    }
}

/// 0이 아닌 `f`의 가장 짧은 십진 자릿수와 소수점 자리(값 = 0.자릿수 × 10^자리).
fn shortest_digits(f: f64) -> (String, i32) {
    let text = format!("{:e}", f.abs());
    let (mantissa, exp) = text.split_once('e').unwrap();
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    (digits, exp.parse::<i32>().unwrap() + 1)
}

/// 파이썬 `format(x, "g")`: 유효 숫자 6자리, 지수가 -4 이상 6 미만이면 고정 소수점이고 끝의 0은 지워요.
pub fn format_g(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let text = format!("{:.5e}", f);
    let (mantissa, exp) = text.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    if (-4..6).contains(&exp) {
        let decimals = (5 - exp) as usize;
        let fixed = format!("{:.*}", decimals, f);
        let fixed = if fixed.contains('.') {
            fixed
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        } else {
            fixed
        };
        return fixed;
    }
    let mantissa = if mantissa.contains('.') {
        mantissa.trim_end_matches('0').trim_end_matches('.')
    } else {
        mantissa
    };
    format!(
        "{mantissa}e{}{:02}",
        if exp < 0 { '-' } else { '+' },
        exp.abs()
    )
}

/// 파이썬 `round(x)`(인자 하나): 가운데는 짝수 쪽으로 반올림한 정수.
pub fn round_int(f: f64) -> i64 {
    f.round_ties_even() as i64
}

// ─────────────────────────────── 정규식 ───────────────────────────────

/// 파이썬 `re` 패턴을 Rust `regex`로 옮겨요. 두 엔진은 맨 왼쪽 우선 규칙이 같고, 다른 곳만 바꿔요.
/// - `\s` · `\S`: 파이썬은 `\x1c`~`\x1f`도 공백으로 봐요.
/// - `$`(MULTILINE 아님): 파이썬은 끝의 줄바꿈 하나 앞에서도 맞아요 → `(?:\n?\z)`.
/// - `\Z` → `\z`.
///
/// 옮길 수 없는 패턴(뒤돌아보기 등)이면 `Err`예요. 그런 패턴까지 받으려면 [`re_any`]를 써요.
pub fn re(pattern: &str, flags: &str) -> Result<regex::Regex, regex::Error> {
    regex::Regex::new(&translate_re(pattern, flags))
}

/// 사용자가 준 파이썬 정규식(`android logs --grep`). `regex`가 받지 못하는 뒤돌아보기 · 뒤 참조는
/// `fancy-regex`로 받아요(Q14). 파이썬도 받지 못하는 패턴이면 `Err`(오류 문구)예요.
pub enum PyRegex {
    Fast(regex::Regex),
    Fancy(fancy_regex::Regex),
}

impl PyRegex {
    /// `pattern.search(text)`가 맞는지.
    pub fn is_match(&self, text: &str) -> bool {
        match self {
            PyRegex::Fast(re) => re.is_match(text),
            // 되짚기 한도를 넘으면 맞지 않은 것으로 봐요(파이썬은 끝까지 찾아요).
            PyRegex::Fancy(re) => re.is_match(text).unwrap_or(false),
        }
    }
}

pub fn re_any(pattern: &str, flags: &str) -> Result<PyRegex, String> {
    let translated = translate_re(pattern, flags);
    match regex::Regex::new(&translated) {
        Ok(re) => Ok(PyRegex::Fast(re)),
        Err(_) => fancy_regex::Regex::new(&translated)
            .map(PyRegex::Fancy)
            .map_err(|e| e.to_string()),
    }
}

fn translate_re(pattern: &str, flags: &str) -> String {
    let multiline = flags.contains('m');
    let mut out = String::new();
    if !flags.is_empty() {
        out.push_str(&format!("(?{flags})"));
    }
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    let mut in_class = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match (next, in_class) {
                ('s', false) => out.push_str(r"[\s\x1C-\x1F]"),
                ('S', false) => out.push_str(r"[^\s\x1C-\x1F]"),
                ('s', true) => out.push_str(r"\s\x1C-\x1F"),
                ('Z', false) => out.push_str(r"\z"),
                _ => {
                    out.push('\\');
                    out.push(next);
                }
            }
            i += 2;
            continue;
        }
        if in_class {
            if c == ']' {
                in_class = false;
            }
            out.push(c);
            i += 1;
            continue;
        }
        match c {
            '[' => {
                in_class = true;
                out.push('[');
                // `[]...]` · `[^]...]`: 맨 앞 `]`는 글자예요.
                if chars.get(i + 1) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
                if chars.get(i + 1) == Some(&']') {
                    out.push_str(r"\]");
                    i += 1;
                }
            }
            '$' if !multiline => out.push_str(r"(?:\n?\z)"),
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// 프로그램에 적힌 패턴용 [`re`]. 옮기지 못하면 프로그램 오류예요.
pub fn re_static(pattern: &str, flags: &str) -> regex::Regex {
    re(pattern, flags).unwrap_or_else(|e| panic!("정규식 {pattern:?}: {e}"))
}

/// `re.match`: 맨 앞에서 맞는지. 패턴이 `^`로 시작하지 않아도 맨 앞에서만 봐요.
pub fn re_match<'t>(re: &regex::Regex, text: &'t str) -> Option<regex::Captures<'t>> {
    re.captures(text).filter(|c| c.get(0).unwrap().start() == 0)
}

// ─────────────────────────────── JSON ───────────────────────────────

/// 파이썬 값(json.loads 결과 · 시나리오 값)과 `json.dumps(ensure_ascii=False)` 모양.
/// 정수는 자리수 그대로 두고(파이썬 정수는 크기 제한이 없어요), 맵은 넣은 순서를 지켜요.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(String),
    Float(f64),
    Str(String),
    List(Vec<Json>),
    Dict(Vec<(String, Json)>),
}

impl Json {
    pub fn int(n: i64) -> Json {
        Json::Int(n.to_string())
    }

    pub fn str(s: impl Into<String>) -> Json {
        Json::Str(s.into())
    }

    pub fn dict() -> Json {
        Json::Dict(Vec::new())
    }

    pub fn opt_str(s: Option<impl Into<String>>) -> Json {
        s.map(|s| Json::Str(s.into())).unwrap_or(Json::Null)
    }

    pub fn strs<S: AsRef<str>>(items: &[S]) -> Json {
        Json::List(items.iter().map(|s| Json::str(s.as_ref())).collect())
    }

    /// `d.pop(key, None)`.
    pub fn remove(&mut self, key: &str) -> Option<Json> {
        match self {
            Json::Dict(items) => {
                let i = items.iter().position(|(k, _)| k == key)?;
                Some(items.remove(i).1)
            }
            _ => None,
        }
    }

    /// 사전 값 넣기(`d[k] = v`): 있던 키는 자리를 지키고 값만 바꿔요.
    pub fn set(&mut self, key: impl Into<String>, value: Json) {
        if let Json::Dict(items) = self {
            let key = key.into();
            match items.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => items.push((key, value)),
            }
        }
    }

    /// 사전 만들기: `[("a", v), ...]`.
    pub fn from_pairs<K: Into<String>>(pairs: impl IntoIterator<Item = (K, Json)>) -> Json {
        let mut d = Json::dict();
        for (k, v) in pairs {
            d.set(k, v);
        }
        d
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Dict(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&Vec<Json>> {
        match self {
            Json::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn float(f: f64) -> Json {
        Json::Float(f)
    }

    /// 숫자면 실수로 (`float(x)`).
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Int(s) => s.parse().ok(),
            Json::Float(f) => Some(*f),
            Json::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    /// `d.get(key)`가 글자면 그 글자.
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Json::as_str)
    }

    /// `d.get(key)`가 참인가.
    pub fn get_truthy(&self, key: &str) -> bool {
        self.get(key).is_some_and(Json::truthy)
    }

    pub fn as_dict(&self) -> Option<&Vec<(String, Json)>> {
        match self {
            Json::Dict(items) => Some(items),
            _ => None,
        }
    }

    /// 설정 값(yaml)을 같은 모양의 값으로.
    pub fn from_yaml(value: &crate::yaml::Value) -> Json {
        use crate::yaml::Value;
        match value {
            Value::Str(s) => Json::Str(s.clone()),
            Value::Bool(b) => Json::Bool(*b),
            Value::List(items) => Json::List(items.iter().map(Json::from_yaml).collect()),
            Value::Map(map) => Json::Dict(
                map.0
                    .iter()
                    .map(|(k, v)| (k.clone(), Json::from_yaml(v)))
                    .collect(),
            ),
        }
    }

    pub fn is_dict(&self) -> bool {
        matches!(self, Json::Dict(_))
    }

    /// 파이썬 참 거짓(`if x:`).
    pub fn truthy(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(b) => *b,
            Json::Int(s) => s != "0",
            Json::Float(f) => *f != 0.0,
            Json::Str(s) => !s.is_empty(),
            Json::List(items) => !items.is_empty(),
            Json::Dict(items) => !items.is_empty(),
        }
    }

    /// 파이썬 `str(x)`.
    pub fn py_str(&self) -> String {
        match self {
            Json::Str(s) => s.clone(),
            other => other.py_repr(),
        }
    }

    /// 파이썬 `repr(x)`.
    pub fn py_repr(&self) -> String {
        match self {
            Json::Null => "None".into(),
            Json::Bool(true) => "True".into(),
            Json::Bool(false) => "False".into(),
            Json::Int(s) => s.clone(),
            Json::Float(f) => float_repr(*f),
            Json::Str(s) => repr_str(s),
            Json::List(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(Json::py_repr)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Json::Dict(items) => format!(
                "{{{}}}",
                items
                    .iter()
                    .map(|(k, v)| format!("{}: {}", repr_str(k), v.py_repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    /// `json.dumps(x, ensure_ascii=False, indent=indent)`.
    pub fn dumps(&self, indent: Option<usize>) -> String {
        let mut out = String::new();
        self.write(&mut out, indent, 0);
        out
    }

    fn write(&self, out: &mut String, indent: Option<usize>, level: usize) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(true) => out.push_str("true"),
            Json::Bool(false) => out.push_str("false"),
            Json::Int(s) => out.push_str(s),
            Json::Float(f) if f.is_nan() => out.push_str("NaN"),
            Json::Float(f) if f.is_infinite() => {
                out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" })
            }
            Json::Float(f) => out.push_str(&float_repr(*f)),
            Json::Str(s) => write_json_str(out, s),
            Json::List(items) if items.is_empty() => out.push_str("[]"),
            Json::Dict(items) if items.is_empty() => out.push_str("{}"),
            Json::List(items) => {
                out.push('[');
                for (n, item) in items.iter().enumerate() {
                    separator(out, indent, level + 1, n == 0);
                    item.write(out, indent, level + 1);
                }
                close(out, indent, level);
                out.push(']');
            }
            Json::Dict(items) => {
                out.push('{');
                for (n, (k, v)) in items.iter().enumerate() {
                    separator(out, indent, level + 1, n == 0);
                    write_json_str(out, k);
                    out.push_str(": ");
                    v.write(out, indent, level + 1);
                }
                close(out, indent, level);
                out.push('}');
            }
        }
    }

    /// `json.loads` 결과(serde_json)를 파이썬 값으로.
    pub fn from_serde(value: &serde_json::Value) -> Json {
        match value {
            serde_json::Value::Null => Json::Null,
            serde_json::Value::Bool(b) => Json::Bool(*b),
            serde_json::Value::Number(n) => {
                if n.is_i64() || n.is_u64() {
                    Json::Int(n.to_string())
                } else {
                    Json::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            serde_json::Value::String(s) => Json::Str(s.clone()),
            serde_json::Value::Array(items) => {
                Json::List(items.iter().map(Json::from_serde).collect())
            }
            serde_json::Value::Object(map) => Json::Dict(
                map.iter()
                    .map(|(k, v)| (k.clone(), Json::from_serde(v)))
                    .collect(),
            ),
        }
    }

    /// `json.loads(text)`. 파이썬이 받는 `NaN` · `Infinity`는 받지 않아요.
    pub fn loads(text: &str) -> Option<Json> {
        serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .map(|v| Json::from_serde(&v))
    }
}

fn separator(out: &mut String, indent: Option<usize>, level: usize, first: bool) {
    match indent {
        Some(width) => {
            if !first {
                out.push(',');
            }
            out.push('\n');
            out.push_str(&" ".repeat(width * level));
        }
        None => {
            if !first {
                out.push_str(", ");
            }
        }
    }
}

fn close(out: &mut String, indent: Option<usize>, level: usize) {
    if let Some(width) = indent {
        out.push('\n');
        out.push_str(&" ".repeat(width * level));
    }
}

fn write_json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {

    #[test]
    fn re_any_takes_lookbehind_and_backrefs() {
        let look = re_any("(?<=Main)Activity", "i").unwrap();
        assert!(matches!(look, PyRegex::Fancy(_)));
        assert!(look.is_match("I MainActivity: started"));
        assert!(!look.is_match("ActivityManager"));
        let back = re_any(r"(t)\1p", "i").unwrap();
        assert!(back.is_match("OkHttpClient"));
        assert!(matches!(
            re_any("REPO|main", "i").unwrap(),
            PyRegex::Fast(_)
        ));
        assert!(re_any("(unclosed", "i").is_err());
    }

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

    #[test]
    fn float_repr_matches_python() {
        let cases = [
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (2.71, "2.71"),
            (-0.0, "-0.0"),
            (1.5, "1.5"),
            (123456789012345678.0, "1.2345678901234568e+17"),
            (2.0, "2.0"),
        ];
        for (f, want) in cases {
            assert_eq!(float_repr(f), want, "{f}");
        }
    }

    #[test]
    fn format_g_matches_python() {
        let cases = [
            (2.625, "2.625"),
            (1.0, "1"),
            (2.75, "2.75"),
            (1234567.0, "1.23457e+06"),
            (0.0001, "0.0001"),
        ];
        for (f, want) in cases {
            assert_eq!(format_g(f), want, "{f}");
        }
    }

    #[test]
    fn python_regex_rules() {
        let r = re_static(r"^a\s+b$", "");
        assert!(r.is_match("a\u{1c}b"));
        assert!(r.is_match("a b\n"));
        assert!(!r.is_match("a b\n\n"));
        let r = re_static(r"[^\s:]+", "");
        assert_eq!(r.find("x\u{1d}y").unwrap().as_str(), "x");
    }

    #[test]
    fn json_dumps_matches_python() {
        let v = Json::from_pairs([
            ("a", Json::int(1)),
            (
                "b",
                Json::List(vec![Json::Float(1.0), Json::str("x\"y\u{1}")]),
            ),
            ("c", Json::dict()),
        ]);
        assert_eq!(
            v.dumps(None),
            r#"{"a": 1, "b": [1.0, "x\"y\u0001"], "c": {}}"#
        );
        assert_eq!(
            v.dumps(Some(1)),
            "{\n \"a\": 1,\n \"b\": [\n  1.0,\n  \"x\\\"y\\u0001\"\n ],\n \"c\": {}\n}"
        );
    }
}
