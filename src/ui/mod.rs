//! N3 스파이크 창 + 앱 스케줄러. GUI 기능 확장은 N5.
mod window;

pub use seal_timer::home;
use seal_timer::scheduler::{self, Notice};
use seal_timer::store::Store;
use std::sync::Arc;

/// 앱 실행. `hidden`이면 창 없이 상주하고 이미 실행 중이어도 창을 띄우지 않는다.
pub fn run(hidden: bool, auto_toast: bool) {
    // 이미 실행 중이면 그쪽 창을 띄우고(hidden이 아니면) 종료한다.
    let rx = match seal_timer::instance::acquire(!hidden) {
        Ok(Some(rx)) => rx,
        Ok(None) => return,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let store = match home()
        .map_err(|e| e.to_string())
        .and_then(|h| Store::open(h).map_err(|e| e.to_string()))
    {
        Ok(s) => s,
        Err(e) => {
            eprintln!("저장소 열기 실패: {e}");
            std::process::exit(1);
        }
    };
    scheduler::spawn(
        store,
        Arc::new(|n: Notice| window::toast(&n.title, &n.body)),
    );
    window::run(rx, auto_toast, hidden);
}
