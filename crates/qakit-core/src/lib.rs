//! qakit 공통 라이브러리. 예전 파이썬 `lib/qakit/*.py`를 구역 파일 순서대로 모듈로 옮겼어요(D-2). 모듈 머리의 `.py` 이름은 옮겨 온 곳이에요.
//!
//! 명령(`qakit-cli`)과 QA Kit 앱(`qakit-app`)이 같은 함수를 불러요. 모듈은 `fail()` 대신 [`base::Fail`]을 돌려줘요.

pub mod ai;
pub mod android;
pub mod app_open;
pub mod base;
pub mod bench;
pub mod build;
pub mod device;
pub mod difflib;
pub mod hash;
pub mod insight;
pub mod jobs;
pub mod landing;
pub mod live;
pub mod mcp;
pub mod mcp_text;
pub mod py;
pub mod record;
pub mod results;
pub mod run;
pub mod save;
pub mod setup;
pub mod timing;
pub mod tools;
pub mod touch;
pub mod touched;
pub mod ui_data;
pub mod update;
pub mod yaml;
