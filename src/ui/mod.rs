//! GUI(결정 7): 목록·추가/편집·승인·이력·설정·발화 팝업·시스템 트레이 + 앱 스케줄러.
//! NET-02: 서버 관제창(`console`)도 같은 프로세스의 창이며 작동 모드(`runtime`)가 켜는 역할을 정한다.
use crate::ui::hud::i18n as tr;
mod console;
mod gallery;
mod hud;
mod model;
mod runtime;
mod sound;
mod tray;
mod window;

pub use seal_timer::home;
use seal_timer::scheduler::{self, Notice};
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
    tr::activate(seal_timer::settings::load(&home).settings.language);
    let store = match Store::open(&home) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{}", tr::store_error(e));
            std::process::exit(1);
        }
    };
    // 모드를 정하고 그 모드의 런타임만 켠다(단일 인스턴스를 얻은 뒤라 서버가 둘 뜨지 않는다).
    let runtime = runtime::Runtime::start(&home);
    // 모든 발화·실패·놓침 알림을 UI 알림 파이프라인(종류별 소리·배너·테두리 빛·OS 토스트·앱 팝업)으로 전달한다.
    let (tx, notice_rx) = futures::channel::mpsc::unbounded::<Notice>();
    scheduler::spawn(
        store.clone(),
        Arc::new(move |n: Notice| {
            let _ = tx.unbounded_send(n);
        }),
    );
    let ctx = window::Ctx {
        store,
        theme: home.join("theme"),
    };
    window::run(ctx, rx, notice_rx, auto_toast, hidden, runtime);
}
