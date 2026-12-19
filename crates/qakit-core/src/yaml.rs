//! `qakit.yml`을 읽는 YAML 부분 집합 파서 (`lib/qakit/00_base.py` `parse_yaml` · `parse_scalar`).
//!
//! YAML 크레이트를 쓰지 않고 지금 파서를 그대로 옮겨요(D-4). 들여쓰기 중첩 맵, 스칼라, `[a, b]` 인라인 리스트,
//! 주석만 받고, 받는 입력과 오류 문구가 파이썬과 같아요.

use crate::py;

/// 파이썬 `parse_yaml`이 돌려주는 값. 맵은 파이썬 dict처럼 넣은 순서를 지켜요.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Map(Map),
    List(Vec<Value>),
    Str(String),
    Bool(bool),
}

/// 넣은 순서를 지키는 맵. 같은 키를 다시 넣으면 자리는 그대로 두고 값만 바꿔요(파이썬 dict와 같아요).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map(pub Vec<(String, Value)>);

impl Map {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn insert(&mut self, key: String, value: Value) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Value {
    /// 파이썬 참 거짓: `False` · 빈 문자열 · 빈 리스트 · 빈 dict는 거짓이에요.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Map(m) => !m.is_empty(),
            Value::List(l) => !l.is_empty(),
            Value::Str(s) => !s.is_empty(),
            Value::Bool(b) => *b,
        }
    }

    /// 파이썬 `str(값)`: 문자열은 그대로, 참 거짓은 `True` · `False`, 리스트 · dict는 `repr` 모양이에요.
    pub fn py_str(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            other => other.py_repr(),
        }
    }

    /// 파이썬 `repr(값)`.
    pub fn py_repr(&self) -> String {
        match self {
            Value::Str(s) => py::repr_str(s),
            Value::Bool(true) => "True".into(),
            Value::Bool(false) => "False".into(),
            Value::List(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(Value::py_repr)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Value::Map(map) => format!(
                "{{{}}}",
                map.0
                    .iter()
                    .map(|(k, v)| format!("{}: {}", py::repr_str(k), v.py_repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    pub fn as_map(&self) -> Option<&Map> {
        match self {
            Value::Map(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(l) => Some(l),
            _ => None,
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_string())
    }
}

/// 맵을 만드는 동안의 칸. 하위 맵은 번호로 가리켜 두었다가 마지막에 나무로 바꿔요.
enum Slot {
    Leaf(Value),
    Child(usize),
}

/// `qakit.yml` 본문을 읽어요. 읽을 수 없는 줄이 있으면 파이썬과 같은 오류 문구를 돌려줘요.
/// YAML 값: 그대로 써도 되면 그대로, 아니면 JSON 문자열로 감싸요 (단계 대상 · 앱 손으로 기록이 써요).
pub fn yq(v: &str) -> String {
    let mut chars = v.chars();
    let plain = match chars.next() {
        Some(first) => {
            !first.is_whitespace()
                && !"\"'{}[],:#&*!|>%@`-".contains(first)
                && chars.all(|c| !"{}[],:#\"".contains(c))
                && !v.ends_with(char::is_whitespace)
                && !v.contains(": ")
        }
        None => false,
    };
    if plain {
        v.to_string()
    } else {
        serde_json::to_string(v).unwrap_or_default()
    }
}

pub fn parse_yaml(text: &str) -> Result<Map, String> {
    let mut maps: Vec<Vec<(String, Slot)>> = vec![Vec::new()];
    let mut stack: Vec<(i64, usize)> = vec![(-1, 0)];
    for (index, raw) in py::splitlines(text).into_iter().enumerate() {
        let lineno = index + 1;
        let line = if py::lstrip(raw).starts_with('#') {
            ""
        } else {
            py::strip_trailing_comment(raw)
        };
        if py::strip(line).is_empty() {
            continue;
        }
        let indent = (line.chars().count() - line.trim_start_matches(' ').chars().count()) as i64;
        let Some((key, value)) = match_key_value(line) else {
            return Err(format!("qakit.yml {lineno}번째 줄을 읽을 수 없음: {raw}"));
        };
        while stack.last().is_some_and(|top| indent <= top.0) {
            stack.pop();
        }
        let parent = stack.last().expect("뿌리 맵은 들여쓰기 -1이라 남아요").1;
        let slot = if value.is_empty() {
            maps.push(Vec::new());
            let child = maps.len() - 1;
            stack.push((indent, child));
            Slot::Child(child)
        } else {
            Slot::Leaf(parse_scalar(value))
        };
        let entries = &mut maps[parent];
        match entries.iter_mut().find(|(k, _)| k == key) {
            Some(existing) => existing.1 = slot,
            None => entries.push((key.to_string(), slot)),
        }
    }
    let mut taken: Vec<Option<Vec<(String, Slot)>>> = maps.into_iter().map(Some).collect();
    Ok(build(&mut taken, 0))
}

fn build(maps: &mut Vec<Option<Vec<(String, Slot)>>>, index: usize) -> Map {
    let entries = maps[index].take().unwrap_or_default();
    let mut map = Map::default();
    for (key, slot) in entries {
        let value = match slot {
            Slot::Leaf(v) => v,
            Slot::Child(child) => Value::Map(build(maps, child)),
        };
        map.0.push((key, value));
    }
    map
}

/// 정규식 `^\s*([A-Za-z0-9_.-]+)\s*:\s*(.*)$`와 같은 판정. 값은 앞뒤 공백을 뺀 채로 돌려줘요.
fn match_key_value(line: &str) -> Option<(&str, &str)> {
    let rest = py::lstrip(line);
    let key_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        .count();
    if key_len == 0 {
        return None;
    }
    let (key, after) = rest.split_at(key_len);
    let after = py::lstrip(after);
    let value = after.strip_prefix(':')?;
    Some((key, py::strip(value)))
}

/// 스칼라 하나: `[a, b]`는 리스트, 따옴표는 벗기고, `true` · `yes` · `false` · `no`는 참 거짓, 나머지는 문자열이에요.
pub fn parse_scalar(value: &str) -> Value {
    if value.starts_with('[') && value.ends_with(']') && value.len() >= 2 {
        let inner = py::strip(&value[1..value.len() - 1]);
        if inner.is_empty() {
            return Value::List(Vec::new());
        }
        return Value::List(
            inner
                .split(',')
                .map(|part| parse_scalar(py::strip(part)))
                .collect(),
        );
    }
    if (value.starts_with('"') && value.ends_with('"'))
        || (value.starts_with('\'') && value.ends_with('\''))
    {
        return Value::Str(strip_quotes(value));
    }
    match value {
        "true" | "yes" => Value::Bool(true),
        "false" | "no" => Value::Bool(false),
        _ => Value::Str(value.to_string()),
    }
}

/// 파이썬 `value[1:-1]`. 한 글자짜리 `"`는 빈 문자열이 돼요.
fn strip_quotes(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() < 2 {
        return String::new();
    }
    chars[1..chars.len() - 1].iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_maps_and_scalars() {
        let map = parse_yaml(
            "name: demo\napp:\n  bundleId: a.b\n  list: [x, \"y\", yes]\nsim: iPhone 17 # c\n",
        )
        .unwrap();
        assert_eq!(map.get("name"), Some(&Value::from("demo")));
        let app = map.get("app").unwrap().as_map().unwrap();
        assert_eq!(app.get("bundleId"), Some(&Value::from("a.b")));
        assert_eq!(
            app.get("list"),
            Some(&Value::List(vec![
                "x".into(),
                "y".into(),
                Value::Bool(true)
            ]))
        );
        assert_eq!(map.get("sim"), Some(&Value::from("iPhone 17")));
    }

    #[test]
    fn bad_line_reports_python_message() {
        assert_eq!(
            parse_yaml("name: x\napp:\n  - bad: item\n").unwrap_err(),
            "qakit.yml 3번째 줄을 읽을 수 없음:   - bad: item"
        );
    }

    #[test]
    fn duplicate_key_keeps_position() {
        let map = parse_yaml("a: 1\nb: 2\na: 3\n").unwrap();
        assert_eq!(map.0[0], ("a".to_string(), Value::from("3")));
        assert_eq!(map.0.len(), 2);
    }

    #[test]
    fn single_quote_char_is_empty() {
        assert_eq!(parse_scalar("\""), Value::from(""));
        assert_eq!(parse_scalar("[]"), Value::List(vec![]));
        assert_eq!(
            parse_scalar("[a, [b]]"),
            Value::List(vec!["a".into(), Value::List(vec!["b".into()])])
        );
    }
}
