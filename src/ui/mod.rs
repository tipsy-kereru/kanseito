//! N3 스파이크: GPUI 창 + GIF 재생 + 닫기=숨김 + 단일 인스턴스 + OS 토스트.
mod gif;
mod instance;
mod window;

use std::path::PathBuf;

/// 데이터 폴더. 테스트는 항상 `SEAL_TIMER_HOME`을 지정한다.
pub fn home() -> PathBuf {
    match std::env::var_os("SEAL_TIMER_HOME") {
        Some(h) => PathBuf::from(h),
        None => {
            PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".seal-timer")
        }
    }
}

pub fn run() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("gen-gif") => {
            let out = home().join("theme").join("running.gif");
            gif::write_test_gif(&out).expect("gif 생성 실패");
            println!("{}", out.display());
        }
        flag => {
            let toast = flag == Some("--toast");
            // 이미 실행 중이면 그쪽 창을 띄우고 종료한다.
            let Some(rx) = instance::acquire() else {
                return;
            };
            window::run(rx, toast);
        }
    }
}
