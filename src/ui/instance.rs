use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use interprocess::local_socket::{
    GenericNamespaced, ListenerOptions, Stream, ToNsName, prelude::*,
};
use std::io::Write;

fn name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    format!("seal-timer-{user}.sock")
}

/// 첫 인스턴스면 "창 보이기" 요청 수신기를 돌려주고, 이미 있으면 신호를 보내고 None.
pub fn acquire() -> Option<UnboundedReceiver<()>> {
    let ns = name().to_ns_name::<GenericNamespaced>().expect("소켓 이름");
    if let Ok(mut s) = Stream::connect(ns.clone()) {
        let _ = s.write_all(b"show\n");
        return None;
    }
    let listener = ListenerOptions::new()
        .name(ns)
        .create_sync()
        .expect("소켓 생성");
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            // 내용과 무관하게 연결 하나 = 창 보이기. (스파이크: 인증·프로토콜은 N4)
            drop(conn);
            if tx.unbounded_send(()).is_err() {
                break;
            }
        }
    });
    Some(rx)
}
