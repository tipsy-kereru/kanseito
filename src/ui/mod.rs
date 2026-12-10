//! N3 스파이크: GPUI 창 + GIF 재생 + 닫기=숨김 + 단일 인스턴스 + OS 토스트.
mod gif;
mod instance;
mod window;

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

pub fn run() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("gen-gif") => {
            let out = home().map(|h| h.join("theme").join("running.gif"));
            match out.and_then(|o| {
                gif::write_test_gif(&o)
                    .map(|()| o)
                    .map_err(|e| e.to_string())
            }) {
                Ok(o) => println!("{}", o.display()),
                Err(e) => {
                    eprintln!("gen-gif 실패: {e}");
                    std::process::exit(1);
                }
            }
        }
        flag => {
            let toast = flag == Some("--toast");
            // 이미 실행 중이면 그쪽 창을 띄우고 종료한다.
            match instance::acquire() {
                Ok(Some(rx)) => window::run(rx, toast),
                Ok(None) => {}
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
    }
}
