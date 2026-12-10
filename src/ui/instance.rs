use futures::channel::mpsc::{Receiver, channel};
use interprocess::local_socket::{
    GenericNamespaced, ListenerOptions, Stream, ToNsName, prelude::*,
};
use std::io::Write;
use std::time::Duration;

// shortcut: 이름이 USERNAME 기반이고 ACL 없음(같은 사용자 프로세스가 창을 띄울 수 있음), N4/N5에서 격리.
fn name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    format!("seal-timer-{user}.sock")
}

/// 첫 인스턴스면 "창 보이기" 요청 수신기를 돌려준다.
/// 이미 있으면 신호를 보내고 None, 소켓을 얻지도 연결하지도 못하면 오류를 출력하고 None(종료).
/// 서버 생성(bind)을 먼저 시도하므로 동시 실행에서도 정확히 하나만 서버가 된다.
pub fn acquire() -> Option<Receiver<()>> {
    let ns = match name().to_ns_name::<GenericNamespaced>() {
        Ok(ns) => ns,
        Err(e) => {
            eprintln!("소켓 이름 오류: {e}");
            return None;
        }
    };
    let mut last_err = None;
    for _ in 0..20 {
        // 이미 실행 중이거나 일시 실패면 아래 connect 결과로 판단한다.
        if let Ok(listener) = ListenerOptions::new().name(ns.clone()).create_sync() {
            return Some(serve(listener));
        }
        match Stream::connect(ns.clone()) {
            Ok(mut s) => {
                // 재실행한 쪽이 포그라운드 권한을 가진다. 기존 프로세스가 창을 앞으로 올릴 수 있게 넘긴다.
                #[cfg(windows)]
                // SAFETY: 인자 없는 Win32 호출.
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                        windows::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                    );
                }
                match s.write_all(b"show\n") {
                    Ok(()) => return None,
                    Err(e) => last_err = Some(format!("write: {e}")),
                }
            }
            Err(e) => last_err = Some(format!("connect: {e}")),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!("단일 인스턴스 확인 실패: {}", last_err.unwrap_or_default());
    None
}

fn serve(listener: interprocess::local_socket::Listener) -> Receiver<()> {
    // 용량 1: 이미 "보이기" 요청이 대기 중이면 추가 요청은 버린다(UI 폭주 방지).
    let (mut tx, rx) = channel(0);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            // 내용과 무관하게 연결 하나 = 창 보이기. (스파이크: 인증·프로토콜은 N4)
            drop(conn);
            if let Err(e) = tx.try_send(())
                && e.is_disconnected()
            {
                break;
            }
        }
    });
    rx
}
