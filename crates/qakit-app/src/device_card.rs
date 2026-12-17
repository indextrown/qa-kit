//! 사이드바 기기 카드: 지금 기기가 켜졌는지, 켜기, 실기기로 바꾸기. 재현 · AI 두 흐름 모두 기기가 있어야 해서 위에 둬요.
//!
//! 무거운 일(simctl · adb · devicectl)은 모두 백그라운드에서 불러요.

use std::time::Duration;

use qakit_core::base::Workspace;

/// 기기 상태 한 줄.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevState {
    /// "켜짐" · "꺼짐" · "케이블 연결됨" · "없음" …
    pub label: String,
    /// 쓸 수 있음 (초록 점)
    pub on: bool,
    /// 켜기 단추를 보여 줄지 (시뮬레이터 · 에뮬레이터가 꺼졌을 때)
    pub can_boot: bool,
}

/// 연결된 iOS 실기기 (바꾸기 목록).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealDevice {
    pub udid: String,
    pub name: String,
    pub status: String,
}

/// simctl 상태 글 → 카드 글 (`Booted` · `Shutdown` · `Booting` …).
pub fn sim_state(state: Option<&str>) -> DevState {
    let (label, on, can_boot) = match state {
        Some("Booted") => ("켜짐", true, false),
        Some("Booting") => ("켜는 중", false, false),
        Some("Shutting Down") => ("끄는 중", false, false),
        Some(_) => ("꺼짐", false, true),
        None => ("시뮬레이터 없음", false, true),
    };
    DevState {
        label: label.into(),
        on,
        can_boot,
    }
}

/// adb 상태 글 → 카드 글 (`device` · `offline` · `unauthorized` · 없음).
pub fn adb_state(state: Option<&str>) -> DevState {
    let (label, on, can_boot) = match state {
        Some("device") => ("켜짐", true, false),
        Some("unauthorized") => ("USB 디버깅 허용 필요", false, false),
        Some("offline") => ("응답 없음", false, false),
        Some(_) => ("연결 이상", false, false),
        None => ("꺼짐", false, true),
    };
    DevState {
        label: label.into(),
        on,
        can_boot,
    }
}

/// 지금 기기 상태 (`udid`는 작업이 준비한 시뮬레이터 udid · 에뮬레이터 serial).
pub fn device_state(ws: &Workspace, udid: Option<&str>) -> DevState {
    if let Some(d) = &ws.device {
        let found = qakit_core::device::list_devices()
            .into_iter()
            .find(|x| x.udid == d.udid);
        return match found {
            Some(x) => DevState {
                label: x.status_text().into(),
                on: x.available,
                can_boot: false,
            },
            None => DevState {
                label: "연결 안 됨".into(),
                on: false,
                can_boot: false,
            },
        };
    }
    let timeout = Some(Duration::from_secs(8));
    if ws.platform == "android" {
        let devices = qakit_core::android::adb_devices(timeout).unwrap_or_default();
        let state = match udid {
            Some(serial) => devices
                .iter()
                .find(|(s, _, _)| s == serial)
                .map(|(_, st, _)| st.as_str()),
            None => None,
        };
        return adb_state(state);
    }
    let key = udid.unwrap_or(&ws.simulator);
    let state = qakit_core::device::simulator_udid(key, timeout)
        .ok()
        .flatten()
        .map(|(_, st)| st);
    sim_state(state.as_deref())
}

/// 연결된 iOS 실기기 (devicectl이라 몇 초 걸려요).
pub fn real_devices() -> Vec<RealDevice> {
    qakit_core::device::list_devices()
        .into_iter()
        .map(|d| RealDevice {
            status: d.status_text().into(),
            udid: d.udid,
            name: d.name,
        })
        .collect()
}

/// 시뮬레이터 · 에뮬레이터 켜기 (`ensure_booted`).
pub fn boot(ws: &Workspace) -> Result<String, String> {
    let mut ws = ws.clone();
    qakit_core::device::ensure_booted(&mut ws).map_err(|e| e.msg)
}

/// 재현 결과 배지: 마지막 실행이 실패한 시나리오 수.
pub fn failing_scenarios(ws: &Workspace) -> usize {
    qakit_core::ui_data::ui_scenarios(ws)
        .iter()
        .filter(|s| s.recent.last().map(String::as_str) == Some("fail"))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_card_state_labels() {
        assert_eq!(sim_state(Some("Booted")).label, "켜짐");
        assert!(sim_state(Some("Booted")).on);
        let off = sim_state(Some("Shutdown"));
        assert_eq!(
            (off.label.as_str(), off.on, off.can_boot),
            ("꺼짐", false, true)
        );
        assert!(!sim_state(Some("Booting")).can_boot);
        assert_eq!(sim_state(None).label, "시뮬레이터 없음");
        assert!(adb_state(Some("device")).on);
        assert_eq!(
            adb_state(Some("unauthorized")).label,
            "USB 디버깅 허용 필요"
        );
        assert!(adb_state(None).can_boot);
    }
}
