//! 앱 스케줄러(`scheduler::tick`)와 단일 인스턴스 소켓 테스트. 데이터 폴더는 임시 폴더.

use std::sync::mpsc::{Receiver as StdRx, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::mpsc::Receiver;
use jiff::{SignedDuration, Timestamp, Zoned};
use seal_timer::instance::{acquire_at, connect_at};
use seal_timer::model::{PauseReason, Phase};
use seal_timer::schedule::Schedule;
use seal_timer::scheduler::{Notice, Notify, poll_missed, tick};
use seal_timer::store::{CommandSpec, Store};
use std::io::Write;

fn notifier() -> (Notify, StdRx<Notice>) {
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    (Arc::new(move |n| tx.lock().unwrap().send(n).unwrap()), rx)
}

#[test]
fn due_notify_only_timer_fires_once_and_notifies() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let past = Timestamp::now() - SignedDuration::from_secs(10);
    store
        .add("점심", Schedule::Countdown { secs: 5 }, None, past)
        .unwrap();
    let (notify, rx) = notifier();
    for h in tick(&store, &Zoned::now(), &notify) {
        h.join().unwrap();
    }
    let n = rx.try_recv().unwrap();
    assert_eq!(
        (n.title.as_str(), n.body.as_str()),
        ("점심", "시간이 되었습니다")
    );
    // 단발이라 다음 박자에는 아무것도 하지 않는다.
    assert!(tick(&store, &Zoned::now(), &notify).is_empty());
    assert!(rx.try_recv().is_err());
}

#[test]
fn exhausted_retries_notify_paused_failed() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let spec = CommandSpec {
        command: "exit 1".into(),
        cwd: None,
        timeout_secs: 5,
    };
    let past = Timestamp::now() - SignedDuration::from_secs(10);
    let id = store
        .add(
            "실패",
            Schedule::Interval { secs: 5 },
            Some(spec.clone()),
            past,
        )
        .unwrap();
    store.approve(&id, &spec.hash(), &Zoned::now()).unwrap();
    let (notify, rx) = notifier();
    // 실패 4번 = 최초 + 재시도 3회(결정 5). 박자 대신 시각을 앞당겨 회차·백오프를 건너뛴다.
    let mut now = Zoned::now();
    for _ in 0..4 {
        now = now.checked_add(SignedDuration::from_secs(200)).unwrap();
        for h in tick(&store, &now, &notify) {
            h.join().unwrap();
        }
    }
    let t = store.get(&id, Timestamp::now()).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Paused(PauseReason::Failed));
    let n = rx.try_recv().unwrap();
    assert_eq!(n.body, "명령이 계속 실패해 일시정지했습니다");
    assert!(rx.try_recv().is_err(), "일시정지 알림은 한 번");
}

#[test]
fn missed_history_from_other_process_is_notified_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let past = Timestamp::now() - SignedDuration::from_secs(60);
    let id = store
        .add("지난 알람", Schedule::Countdown { secs: 5 }, None, past)
        .unwrap();
    let (notify, rx) = notifier();
    let mut offset = 0;
    poll_missed(&store, &mut offset, &notify);
    assert!(rx.try_recv().is_err());
    store.pause(&id, Timestamp::now()).unwrap();
    store.resume(&id, &Zoned::now()).unwrap(); // 단발 회차가 이미 지남 → missed(F22)
    poll_missed(&store, &mut offset, &notify);
    assert_eq!(rx.try_recv().unwrap().title, "지난 알람");
    poll_missed(&store, &mut offset, &notify);
    assert!(rx.try_recv().is_err());
}

/// 신호가 올 때까지 기다린다.
fn got_signal(rx: &mut Receiver<()>, wait: Duration) -> bool {
    let end = Instant::now() + wait;
    while Instant::now() < end {
        if rx.try_recv().is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn socket_is_isolated_per_home() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut ra = acquire_at(a.path(), false).unwrap().expect("a 서버");
    let mut rb = acquire_at(b.path(), false)
        .unwrap()
        .expect("b는 a와 별개 서버");
    // 같은 폴더의 두 번째는 서버가 아니고, signal=false면 창 신호도 보내지 않는다.
    assert!(acquire_at(a.path(), false).unwrap().is_none());
    assert!(!got_signal(&mut ra, Duration::from_millis(300)));
    // signal=true는 그 폴더의 서버에만 간다.
    assert!(acquire_at(a.path(), true).unwrap().is_none());
    assert!(got_signal(&mut ra, Duration::from_secs(2)));
    assert!(!got_signal(&mut rb, Duration::from_millis(300)));
}

#[test]
fn flood_and_oversized_lines_do_not_block_or_signal() {
    let dir = tempfile::tempdir().unwrap();
    let mut rx = acquire_at(dir.path(), false).unwrap().expect("서버");
    // 말 없는 연결 20개: 최대 8개만 잠깐 붙잡히고 나머지는 거부된다.
    let silent: Vec<_> = (0..20)
        .filter_map(|_| connect_at(dir.path()).ok())
        .collect();
    // 너무 긴 줄과 다른 문구는 신호가 아니다.
    for payload in [
        vec![b'a'; 4096],
        b"hide
"
        .to_vec(),
        b"show
show
"
        .to_vec(),
    ] {
        if let Ok(mut s) = connect_at(dir.path()) {
            let _ = s.write_all(&payload);
        }
    }
    assert!(!got_signal(&mut rx, Duration::from_millis(900)));
    // 제한 시간이 지나 자리가 비면 정상 신호가 통한다.
    assert!(acquire_at(dir.path(), true).unwrap().is_none());
    assert!(got_signal(&mut rx, Duration::from_secs(2)));
    drop(silent);
}
