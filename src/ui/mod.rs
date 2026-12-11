//! GUI(결정 7): 목록·추가/편집·승인·이력·설정·발화 팝업·시스템 트레이 + 앱 스케줄러.
mod gallery;
mod hud;
mod model;
mod tray;
mod window;

pub use seal_timer::home;
use seal_timer::scheduler::{self, Notice, NoticeKind};
use seal_timer::store::Store;
use std::sync::Arc;

/// 앱 실행. `hidden`이면 창 없이 상주하고 이미 실행 중이어도 창을 띄우지 않는다.
pub fn run(hidden: bool, auto_toast: bool) {
    // 확인용 갤러리(N10a): SEAL_TIMER_GALLERY=1일 때만. 저장소·스케줄러·단일 인스턴스를 건드리지 않는다.
    if gallery::requested() {
        return gallery::run();
    }
    // 이미 실행 중이면 그쪽 창을 띄우고(hidden이 아니면) 종료한다.
    let rx = match seal_timer::instance::acquire(!hidden) {
        Ok(Some(rx)) => rx,
        Ok(None) => return,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let home = match home() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let store = match Store::open(&home) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("저장소 열기 실패: {e}");
            std::process::exit(1);
        }
    };
    // 알림은 토스트(창이 숨어 있어도 보임) + 발화·실패 일시정지는 GIF 팝업 창.
    let (tx, notice_rx) = futures::channel::mpsc::unbounded::<Notice>();
    scheduler::spawn(
        store.clone(),
        Arc::new(move |n: Notice| {
            window::toast(&n.title, &n.body);
            if matches!(n.kind, NoticeKind::Fired | NoticeKind::Failed) {
                let _ = tx.unbounded_send(n);
            }
        }),
    );
    let ctx = window::Ctx {
        store,
        theme: home.join("theme"),
    };
    window::run(ctx, rx, notice_rx, auto_toast, hidden);
}
