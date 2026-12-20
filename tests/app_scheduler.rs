//! 앱 스케줄러와 단일 인스턴스 소켓 테스트. 데이터 폴더는 임시 폴더.

use std::sync::mpsc::{Receiver as StdRx, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::mpsc::Receiver;
use jiff::{SignedDuration, Timestamp, Zoned};
use kanseito::instance::{acquire_at, connect_at};
use kanseito::model::{PauseReason, Phase};
use kanseito::schedule::Schedule;
use kanseito::scheduler::{
    FAILED_BODY, FIRED_BODY, LOST_BODY, Notice, NoticeKind, Notify, Scheduler, poll_missed,
    recover_and_notify,
};
use kanseito::store::{CommandSpec, Store};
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
    let mut scheduler = Scheduler::new(store.clone(), notify);
    scheduler.tick(&Zoned::now());
    let n = rx.try_recv().unwrap();
    assert_eq!(
        (n.title.as_str(), n.body.as_str(), n.kind),
        ("점심", FIRED_BODY, NoticeKind::Fired)
    );
    assert_eq!(
        n.schedule_kind,
        Some(kanseito::schedule::ScheduleKind::Countdown)
    );
    assert!(n.notify_override.is_empty());
    // 단발이라 다음 박자에는 아무것도 하지 않는다.
    scheduler.tick(&Zoned::now());
    assert!(rx.try_recv().is_err());
}

#[test]
fn fired_notice_carries_schedule_kind_and_notify_override() {
    use kanseito::schedule::ScheduleKind;
    use kanseito::settings::{AlertStyle, AlertTone, NotifyMethod, NotifyOverride};

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let past = Timestamp::now() - SignedDuration::from_secs(10);
    let id = store
        .add("반복 알림", Schedule::Interval { secs: 5 }, None, past)
        .unwrap();
    let ov = NotifyOverride {
        message: Some("휴식 시간".into()),
        sound: Some(false),
        methods: Some([NotifyMethod::Banner, NotifyMethod::EdgeGlow].into()),
        alert: Some(AlertStyle {
            tone: AlertTone::Code102,
            ..Default::default()
        }),
    };
    store.set_notify(&id, ov.clone(), Timestamp::now()).unwrap();

    let (notify, rx) = notifier();
    let mut scheduler = Scheduler::new(store.clone(), notify);
    scheduler.tick(&Zoned::now());
    let n = rx.try_recv().unwrap();
    assert_eq!(n.kind, NoticeKind::Fired);
    assert_eq!(n.schedule_kind, Some(ScheduleKind::Interval));
    assert_eq!(n.timer_id, id);
    assert_eq!(n.notify_override, ov);
}

#[test]
fn command_bursts_leave_capacity_for_alerts_and_rotate_without_losing_work() {
    use kanseito::{
        local_pin::{self, Draft, Key, occurrences},
        store::Kind,
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let now = Zoned::now();
    let spec = CommandSpec {
        command: "exit 0".into(),
        cwd: None,
        timeout_secs: 5,
    };
    let mut ids = Vec::new();
    for _ in 0..12 {
        let id = store
            .add(
                "job",
                Schedule::Interval { secs: 5 },
                Some(spec.clone()),
                now.timestamp(),
            )
            .unwrap();
        store.approve(&id, &spec.hash(), &now).unwrap();
        ids.push(id);
    }
    let alert = store
        .add(
            "alarm",
            Schedule::Countdown { secs: 5 },
            None,
            now.timestamp(),
        )
        .unwrap();
    let draft = Draft {
        title: "protected".into(),
        schedule: Schedule::Countdown { secs: 5 },
        notify: Default::default(),
    };
    let slots = occurrences(&draft.preview(now.timestamp()), &now, 1);
    let pin = local_pin::add_timer(
        &store,
        &Key::from_bytes([7; 32]),
        draft,
        &slots,
        &["2468"],
        &now,
    )
    .unwrap();
    let (notify, rx) = notifier();
    let mut scheduler = Scheduler::new(store.clone(), notify);
    let mut seen = std::collections::HashSet::new();
    for round in 1..=3 {
        let at = now
            .checked_add(SignedDuration::from_secs(round * 6))
            .unwrap();
        scheduler.tick(&at);
        if round == 1 {
            assert_eq!(rx.try_recv().unwrap().timer_id, alert);
            assert_eq!(
                local_pin::pending(&store, at.timestamp()).unwrap()[0].timer,
                pin
            );
        }
        scheduler.drain();
        let history = store.history().unwrap();
        let runs: Vec<_> = history.iter().filter(|e| e.kind == Kind::Run).collect();
        assert_eq!(runs.len(), round as usize * 4);
        for run in &runs[runs.len() - 4..] {
            assert_eq!(run.exit_code, Some(0));
            assert!(seen.insert(run.timer.clone()), "starved another timer");
        }
    }
    assert!(ids.iter().all(|id| seen.contains(id)));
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
    let mut scheduler = Scheduler::new(store.clone(), notify);
    for _ in 0..4 {
        now = now.checked_add(SignedDuration::from_secs(200)).unwrap();
        scheduler.tick(&now);
        scheduler.drain();
    }
    let t = store.get(&id, Timestamp::now()).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Paused(PauseReason::Failed));
    let n = rx.try_recv().unwrap();
    assert_eq!((n.body.as_str(), n.kind), (FAILED_BODY, NoticeKind::Failed));
    assert!(rx.try_recv().is_err(), "일시정지 알림은 한 번");
}

/// N4-R1 이월: 시작 복구(`recover_all`)가 만든 `paused(failed)`도 알린다. 복구만 하고 실패 횟수가 남으면 알리지 않는다.
#[test]
fn startup_recover_to_paused_failed_notifies() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let spec = CommandSpec {
        command: "exit 0".into(),
        cwd: None,
        timeout_secs: 5,
    };
    let mut ids = Vec::new();
    for (title, failures) in [("유실 소진", 3), ("유실 1회", 0)] {
        let id = store
            .add(
                title,
                Schedule::Interval { secs: 60 },
                Some(spec.clone()),
                Timestamp::now(),
            )
            .unwrap();
        store.approve(&id, &spec.hash(), &Zoned::now()).unwrap();
        // 러너가 exit 없이 죽은 상태: Running인데 run 락은 비어 있음(F18).
        let l = store.lock().unwrap();
        let mut timers = l.load(Timestamp::now()).unwrap();
        let st = &mut timers.get_mut(&id).unwrap().state;
        (st.phase, st.running, st.failures) = (Phase::Running, 1, failures);
        assert!(st.valid());
        l.save(&timers).unwrap();
        drop(l);
        ids.push(id);
    }
    let (notify, rx) = notifier();
    recover_and_notify(&store, &notify);
    let n = rx.try_recv().unwrap();
    assert_eq!(
        (n.title.as_str(), n.body.as_str(), n.kind),
        ("유실 소진", LOST_BODY, NoticeKind::Failed)
    );
    assert!(rx.try_recv().is_err(), "재시도가 남은 복구는 알리지 않음");
    let t = store.get(&ids[1], Timestamp::now()).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Retrying(1));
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
    let n = rx.try_recv().unwrap();
    assert_eq!(
        (n.title.as_str(), n.kind),
        ("지난 알람", NoticeKind::Missed)
    );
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
