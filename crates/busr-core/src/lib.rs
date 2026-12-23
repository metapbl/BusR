//! 서울 시내버스 노선 운행기록의 판정·저장·분석. 화면 없이 동작하고 자동 테스트로 확인한다 (DBR D024).

pub mod analyze;
pub mod api;
pub mod config;
pub mod corp;
pub mod day;
pub mod judge;
pub mod record;
pub mod search;
pub mod session;
pub mod xlsx;
