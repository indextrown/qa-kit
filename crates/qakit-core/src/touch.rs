//! 라이브 화면 손 조작 요청 (`run_touch`의 좌표 읽기). 보내기는 [`crate::jobs::Jobs::touch`]가 해요.

use crate::py::{self, Json};

const BAD: &str = "좌표가 없거나 이상함 (kind: tap·press·swipe, x·y·x2·y2는 0~1)";

/// 직접 터치 한 번: 종류(`tap` · `press` · `swipe`), 화면 대비 좌표(0~1), 누르는 시간(초).
#[derive(Clone, Debug, PartialEq)]
pub struct TouchRequest {
    pub kind: &'static str,
    pub pts: Vec<f64>,
    pub secs: f64,
}

/// 파이썬 `float(x)`: 숫자 · 숫자 글자 · 참거짓.
fn py_float(v: Option<&Json>) -> Option<f64> {
    match v? {
        Json::Int(s) => s.parse().ok(),
        Json::Float(f) => Some(*f),
        Json::Bool(b) => Some(*b as i64 as f64),
        Json::Str(s) => py::parse_float(py::strip(s)),
        _ => None,
    }
}

impl TouchRequest {
    /// `{kind, x, y, x2, y2, seconds}` → 요청. 좌표는 0~1로, 시간은 0.03~5초로 잘라요.
    pub fn from_json(body: &Json) -> Result<TouchRequest, String> {
        let kind = match body
            .get("kind")
            .filter(|k| k.truthy())
            .map(Json::py_str)
            .as_deref()
        {
            None | Some("tap") => "tap",
            Some("press") => "press",
            Some("swipe") => "swipe",
            Some(_) => return Err(BAD.into()),
        };
        let keys: &[&str] = if kind == "swipe" {
            &["x", "y", "x2", "y2"]
        } else {
            &["x", "y"]
        };
        let mut pts = Vec::new();
        for k in keys {
            pts.push(py_float(body.get(k)).ok_or(BAD)?.clamp(0.0, 1.0));
        }
        let default = match kind {
            "tap" => 0.06,
            "press" => 1.0,
            _ => 0.4,
        };
        let secs = match body.get("seconds").filter(|s| s.truthy()) {
            Some(s) => py_float(Some(s)).ok_or(BAD)?,
            None => default,
        };
        Ok(TouchRequest {
            kind,
            pts,
            secs: secs.clamp(0.03, 5.0),
        })
    }

    /// 상주 실행기 · simtouch에 보낼 명령 (`tap x y ms` · `press x y s` · `swipe x y x2 y2 s`).
    pub fn command(&self) -> String {
        let p: Vec<String> = self.pts.iter().map(|v| format!("{v:.4}")).collect();
        match self.kind {
            "tap" => format!("tap {} {} {}", p[0], p[1], (self.secs * 1000.0) as i64),
            "press" => format!("press {} {} {:.2}", p[0], p[1], self.secs),
            _ => format!("swipe {} {} {} {} {:.2}", p[0], p[1], p[2], p[3], self.secs),
        }
    }

    /// 화면에 그리는 누른 자리 표시의 종류 (`touch_mark`).
    pub fn mark_kind(&self) -> &'static str {
        match self.kind {
            "swipe" => "drag",
            k => k,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(text: &str) -> Result<TouchRequest, String> {
        TouchRequest::from_json(&Json::loads(text).unwrap())
    }

    #[test]
    fn parses_like_python() {
        let t = req(r#"{"x": 0.5, "y": "0.25"}"#).unwrap();
        assert_eq!(t.command(), "tap 0.5000 0.2500 60");
        let t = req(r#"{"kind": "press", "x": 2, "y": -1, "seconds": 9}"#).unwrap();
        assert_eq!(t.command(), "press 1.0000 0.0000 5.00");
        let t = req(r#"{"kind": "swipe", "x": 0.1, "y": 0.2, "x2": 0.3, "y2": true}"#).unwrap();
        assert_eq!(t.command(), "swipe 0.1000 0.2000 0.3000 1.0000 0.40");
        assert_eq!(t.mark_kind(), "drag");
        assert_eq!(
            req(r#"{"kind": "swipe", "x": 0.1, "y": 0.2}"#),
            Err(BAD.into())
        );
        assert_eq!(req(r#"{"x": "a", "y": 0}"#), Err(BAD.into()));
        assert_eq!(req(r#"{"kind": "zoom", "x": 0, "y": 0}"#), Err(BAD.into()));
    }
}
