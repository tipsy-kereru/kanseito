use futures::channel::mpsc::{Receiver, channel};
use interprocess::local_socket::{
    GenericNamespaced, ListenerOptions, Stream, ToNsName, prelude::*,
};
use std::io::{BufRead, BufReader, Write};
use std::time::Duration;

// shortcut: 이름이 USERNAME 기반이고 ACL 없음(같은 사용자 프로세스가 창을 띄울 수 있음), N4/N5에서 격리.
fn name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    format!("seal-timer-{user}.sock")
}

/// `Ok(Some(rx))` 첫 인스턴스("창 보이기" 수신기), `Ok(None)` 이미 실행 중이며 신호 전달 성공,
/// `Err` 소켓을 얻지도 신호를 보내지도 못함(재시도 소진).
/// 서버 생성(bind)을 먼저 시도하므로 동시 실행에서도 정확히 하나만 서버가 된다.
pub fn acquire() -> Result<Option<Receiver<()>>, String> {
    let ns = name()
        .to_ns_name::<GenericNamespaced>()
        .map_err(|e| format!("소켓 이름 오류: {e}"))?;
    // 재실행한 쪽이 포그라운드 권한을 가진다. connect 전에 넘겨 기존 프로세스의 SetForegroundWindow와 경합하지 않게 한다.
    #[cfg(windows)]
    // SAFETY: 인자 없는 Win32 호출.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
            windows::Win32::UI::WindowsAndMessaging::ASFW_ANY,
        );
    }
    let mut last_err = String::new();
    for _ in 0..20 {
        // 이미 실행 중이거나 일시 실패면 아래 connect 결과로 판단한다.
        if let Ok(listener) = ListenerOptions::new().name(ns.clone()).create_sync() {
            return Ok(Some(serve(listener)));
        }
        match Stream::connect(ns.clone()) {
            Ok(mut s) => match s.write_all(
                b"show
",
            ) {
                Ok(()) => return Ok(None),
                Err(e) => last_err = format!("write: {e}"),
            },
            Err(e) => last_err = format!("connect: {e}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("단일 인스턴스 확인 실패: {last_err}"))
}

fn serve(listener: interprocess::local_socket::Listener) -> Receiver<()> {
    // 용량 1: 이미 "보이기" 요청이 대기 중이면 추가 요청은 버린다(UI 폭주 방지).
    let (tx, rx) = channel(0);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let mut tx = tx.clone();
            // 연결마다 스레드: 신호 한 줄을 읽은 뒤 처리하고 닫는다. 말 없는 클라이언트가 accept를 막지 않는다.
            // shortcut: 연결 수 제한 없음(같은 사용자 로컬), N4에서 프로토콜·제한 정의.
            std::thread::spawn(move || {
                let mut line = String::new();
                if BufReader::new(conn).read_line(&mut line).is_ok() {
                    let _ = tx.try_send(());
                }
            });
        }
    });
    rx
}
