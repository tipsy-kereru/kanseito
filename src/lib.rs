//! seal-timer 코어: Lean 모델 대응(`model`), 저장(`store`), 스케줄(`schedule`), 러너(`runner`),
//! 앱 스케줄러(`scheduler`), CLI(`cli`), MCP(`mcp`), 단일 인스턴스(`instance`), 자동 시작(`autostart`),
//! 앱 설정(`settings`), 작동 모드(`mode`), 서버·클라이언트 네트워크(`network`).
pub mod autostart;
pub mod cli;
pub mod gif;
pub mod instance;
pub mod local_pin;
pub mod mcp;
pub mod mode;
pub mod model;
pub mod network;
pub mod runner;
pub mod schedule;
pub mod scheduler;
pub mod settings;
pub mod store;

use std::path::PathBuf;

/// 데이터 폴더. 테스트는 항상 `SEAL_TIMER_HOME`을 지정한다. 빈 값·홈 없음은 오류(상대 경로 폴백 없음).
pub fn home() -> Result<PathBuf, String> {
    match std::env::var_os("SEAL_TIMER_HOME") {
        Some(h) if !h.is_empty() => Ok(PathBuf::from(h)),
        Some(_) => Err("SEAL_TIMER_HOME이 비어 있음".into()),
        None => std::env::home_dir()
            .map(|h| h.join(".seal-timer"))
            .ok_or_else(|| "홈 디렉터리를 찾을 수 없음".into()),
    }
}
