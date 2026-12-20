//! 실시간 화면 (9단계, R18 · R19): iOS `simscreen` JPEG · 안드로이드 H.264(VideoToolbox, 안 되면 JPEG)를
//! gpui가 그리는 BGRA로 바꿔요. 화면 구조 요소 → 단계 대상도 여기 있어요.

pub mod feed;
pub mod frame;
pub mod h264;
pub mod select;
