use super::*;
use jiff::SignedDuration;

fn cache(path: &Path) -> Arc<Client> {
    let c = Client::open(path).unwrap();
    put(
        &c.db.lock().unwrap(),
        "config",
        "enrollment",
        &Enrollment {
            id: "a".into(),
            name: "A".into(),
            modes: vec![Ack::Normal, Ack::Pin, Ack::Server],
            source: "test".into(),
        },
    )
    .unwrap();
    c
}
fn slot(id: &str, assignment: &str, t: Timestamp, ack: Ack) -> Slot {
    Slot {
        id: id.into(),
        assignment_id: assignment.into(),
        device_id: "a".into(),
        version: 1,
        original: t,
        at: t,
        title: "저녁".into(),
        message: "밥먹어".into(),
        ack,
        immediate: false,
        reminded: false,
        alert: None,
    }
}
fn packet(cursor: u64, slots: Vec<Slot>) -> Snapshot {
    Snapshot {
        device_id: "a".into(),
        cursor,
        slots,
        decisions: vec![],
        reminders: vec![],
    }
}
#[test]
fn rejected_reports_do_not_starve_delivery_or_hide_unconfirmed_work() {
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    let host = link::Host::start(
        dir.path(),
        "127.0.0.1:0",
        Arc::new(|dev, op, v| {
            if op == "sync" {
                let mut snapshot = packet(1, vec![]);
                snapshot.device_id = dev.into();
                return Ok(json!(snapshot));
            }
            match v["id"].as_str() {
                Some("stale") => Err(STALE.into()),
                Some("closed") => Err(NOT_PENDING.into()),
                Some("bad") => Err(INVALID.into()),
                Some("denied") => Err(DENIED.into()),
                Some("retry") => Err(RATE.into()),
                _ => Ok(json!({"ok":true})),
            }
        }),
    )
    .unwrap();
    let id = register(&c, &host);
    host.approve(&id, true).unwrap();
    let peer = link::Peer::load_for(&c.home, &id).unwrap();
    let now = Timestamp::now();
    for (key, kind) in [
        ("stale", "applied"),
        ("closed", "user_confirmed"),
        ("bad", "decision_applied"),
        ("denied", "displayed"),
        ("next", "user_confirmed"),
    ] {
        enqueue(&c.db.lock().unwrap(), key, 1, kind, None, now).unwrap();
    }
    assert_eq!(c.send(&peer, "old"), Err(STALE.into()));
    for _ in 0..5 {
        assert!(c.send(&peer, &id).unwrap());
    }
    assert!(!c.send(&peer, &id).unwrap());
    c.receive(&peer, &id).unwrap();
    let status = c.tick().unwrap();
    assert_eq!(status.version, 1);
    assert!(status.online);
    assert_eq!(status.error.as_deref(), Some("REPORT_REJECTED: FORBIDDEN"));
    assert_eq!(c.obligations().unwrap(), 2);
    assert!(c.send(&peer, &id).unwrap()); // applied
    enqueue(&c.db.lock().unwrap(), "retry", 1, "displayed", None, now).unwrap();
    for _ in 0..2 {
        assert_eq!(c.send(&peer, &id), Err(RATE.into()));
    }
    c.forget(&id).unwrap();
    assert!(has_abandoned(&c.db.lock().unwrap()).unwrap());
    assert_eq!(c.obligations().unwrap(), 0);
}

fn register(c: &Client, host: &link::Host) -> String {
    let id = link::Peer::enroll(
        &c.home,
        &host.invite().unwrap(),
        "A",
        &["normal".into()],
        "UTC",
    )
    .unwrap();
    let db = c.db.lock().unwrap();
    let mut e = enrolled(&db).unwrap();
    e.id = id.clone();
    put(&db, "config", "enrollment", &e).unwrap();
    id
}

#[test]
fn retryable_failures_recover_without_replacing_registration_or_losing_reports() {
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    let host = link::Host::start(
        dir.path(),
        "127.0.0.1:0",
        Arc::new(|_, op, _| {
            if op == "sync" {
                Ok(Value::Null)
            } else {
                Ok(json!({"ok":true}))
            }
        }),
    )
    .unwrap();
    let id = register(&c, &host);
    let pending = link::Peer::load_for(&c.home, &id).err().unwrap();
    assert_eq!(pending, "PENDING");
    assert!(c.record_failure(&id, None, &pending).unwrap());
    host.approve(&id, true).unwrap();
    let peer = link::Peer::load_for(&c.home, &id).unwrap();
    enqueue(
        &c.db.lock().unwrap(),
        "one",
        1,
        "user_confirmed",
        None,
        Timestamp::now(),
    )
    .unwrap();
    for cause in [
        "HTTP 403",
        "TLS_FAILED",
        "LINK_IO",
        "REJECTED",
        "private diagnostics",
    ] {
        assert!(c.record_failure(&id, None, cause).unwrap());
        assert_eq!(c.obligations().unwrap(), 1);
    }
    assert_eq!(c.tick().unwrap().error.as_deref(), Some("OFFLINE"));
    assert!(c.send(&peer, &id).unwrap());
    c.receive(&peer, &id).unwrap();
    assert_eq!(c.obligations().unwrap(), 0);
    assert!(c.record_failure(&id, None, "PENDING").unwrap());
    let recovered = c.tick().unwrap();
    assert!(recovered.online && recovered.error.is_none());
    assert_eq!(recovered.device, id);
}

#[test]
fn revoked_delivery_keeps_acknowledgement_ready_until_explicit_forget() {
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    let host = link::Host::start(
        dir.path(),
        "127.0.0.1:0",
        Arc::new(|_, _, _| Ok(json!({"ok":true}))),
    )
    .unwrap();
    let id = register(&c, &host);
    host.approve(&id, true).unwrap();
    let peer = link::Peer::load_for(&c.home, &id).unwrap();
    enqueue(
        &c.db.lock().unwrap(),
        "one",
        1,
        "decision_applied",
        Some("token".into()),
        Timestamp::now(),
    )
    .unwrap();
    host.revoke(&id).unwrap();
    let reason = c.send(&peer, &id).unwrap_err();
    assert_eq!(reason, "REVOKED");
    assert!(!c.record_failure(&id, None, &reason).unwrap());
    assert!(c.record_failure(&id, None, "LINK_IO").is_err());
    assert_eq!(c.tick().unwrap().error.as_deref(), Some("REVOKED"));
    assert_eq!(c.obligations().unwrap(), 1);
    let ready: i64 = c.db.lock().unwrap().query_row(
        "SELECT count(*) FROM outbox WHERE json_extract(v,'$.rejected') IS NULL AND json_extract(v,'$.decision')='token'",
        [], |r| r.get(0),
    ).unwrap();
    assert_eq!(ready, 1);
    c.forget(&id).unwrap();
    drop(c);
    let c = cache(dir.path());
    let next = register(&c, &host);
    assert_eq!(c.record_failure(&id, None, "REVOKED"), Err(STALE.into()));
    let status = c.tick().unwrap();
    assert_eq!(status.device, next);
    assert!(status.error.is_none());
}

#[test]
fn late_success_cannot_clear_confirmed_expiry() {
    use std::sync::mpsc;
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    let (started, wait) = mpsc::channel();
    let (release, done) = mpsc::channel();
    let done = Mutex::new(done);
    let host = link::Host::start(
        dir.path(),
        "127.0.0.1:0",
        Arc::new(move |_, _, _| {
            started.send(()).unwrap();
            done.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            Ok(Value::Null)
        }),
    )
    .unwrap();
    let id = register(&c, &host);
    host.approve(&id, true).unwrap();
    let peer = link::Peer::load_for(&c.home, &id).unwrap();
    let poll = {
        let (c, id) = (c.clone(), id.clone());
        thread::spawn(move || c.receive(&peer, &id))
    };
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!c.record_failure(&id, None, "EXPIRED").unwrap());
    release.send(()).unwrap();
    assert_eq!(poll.join().unwrap(), Err("EXPIRED".into()));
    let state = c.tick().unwrap();
    assert_eq!(state.error.as_deref(), Some("EXPIRED"));
    assert!(state.last.is_none() && !state.online);
}

#[test]
fn forget_does_not_wait_for_approval_io() {
    use std::{fs, net::TcpListener, sync::mpsc};
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    let host = link::Host::start(
        dir.path(),
        "127.0.0.1:0",
        Arc::new(|_, _, _| Err(DENIED.into())),
    )
    .unwrap();
    let id = register(&c, &host);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let path = c.home.join("link/peer.json");
    let mut saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    saved["addrs"] = json!([listener.local_addr().unwrap().to_string()]);
    fs::write(&path, saved.to_string()).unwrap();

    let (accepted, socket) = mpsc::channel();
    thread::spawn(move || accepted.send(listener.accept().unwrap().0).unwrap());
    let weak = Arc::downgrade(&c);
    let pending = id.clone();
    let poll = thread::spawn(move || worker(weak, true, pending));
    let stalled = socket.recv_timeout(Duration::from_secs(5)).unwrap();
    let (finished, result) = mpsc::channel();
    thread::spawn(move || finished.send(c.forget(&id)).unwrap());
    let forgotten = result.recv_timeout(Duration::from_secs(3));
    drop(stalled);
    forgotten.unwrap().unwrap();
    poll.join().unwrap();
    assert!(!path.exists());
}

#[test]
fn offline_tick_survives_restart_skips_older_and_reports_only_button_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    let now = Timestamp::now();
    let then = now.checked_sub(SignedDuration::from_secs(86400)).unwrap();
    let slots = vec![
        slot("day1", "dinner", then, Ack::Normal),
        slot("day2", "dinner", now, Ack::Normal),
        slot("other", "other", then, Ack::Server),
    ];
    apply(&c.db.lock().unwrap(), packet(1, slots.clone()), then).unwrap();
    assert_eq!(c.tick().unwrap().pending.len(), 2);
    assert!(c.confirm("day2", "").is_err());
    c.shown("day2", true).unwrap();
    c.shown("other", true).unwrap();
    c.mute("other").unwrap();
    assert!(c.confirm("other", "1234").is_err());
    c.confirm("day2", "").unwrap();
    assert!(c.confirm("day2", "").is_err());
    apply(&c.db.lock().unwrap(), packet(2, slots), now).unwrap();
    let n =
        c.db.lock()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM outbox WHERE json_extract(v,'$.kind')='user_confirmed'",
                [],
                |r| r.get::<_, usize>(0),
            )
            .unwrap();
    assert_eq!(n, 1);
    drop(c);
    let db = connect(dir.path(), "managed.sqlite").unwrap();
    let open: Vec<Alert> = list(&db, "alert").unwrap();
    assert_eq!(open.len(), 1);
    assert!(open[0].muted && open[0].shown);
    let mut release = packet(3, vec![]);
    release.decisions.push(Decision {
        id: "other".into(),
        version: 1,
        token: "decision-1".into(),
    });
    apply(&db, release, now).unwrap();
    assert!(list::<Alert>(&db, "alert").unwrap().is_empty());
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM outbox WHERE json_extract(v,'$.kind')='decision_applied'",
            [],
            |r| r.get::<_, usize>(0)
        )
        .unwrap(),
        1
    );
}
#[test]
fn pin_never_cached_and_unapproved_mode_cannot_replace_schedule() {
    let h = tempfile::tempdir().unwrap();
    let c = cache(h.path());
    let now = Timestamp::now();
    let db = c.db.lock().unwrap();
    let s = slot("pin", "a", now, Ack::Pin);
    apply(&db, packet(1, vec![s]), now).unwrap();
    let mut state = synced(&db).unwrap();
    state.error = Some("OFFLINE".into());
    put(&db, "config", "sync", &state).unwrap();
    drop(db);
    c.tick().unwrap();
    c.shown("pin", false).unwrap();
    assert!(!c.tick().unwrap().pending[0].shown);
    c.shown("pin", true).unwrap();
    assert_eq!(c.confirm("pin", "0042").unwrap_err(), "OFFLINE");
    for bad in ["１２３４", "123", "12345", " 001", "-111"] {
        assert_eq!(c.confirm("pin", bad).unwrap_err(), INVALID);
    }
    let mut db = c.db.lock().unwrap();
    for bad in [
        slot("foreign", "b", now, Ack::LocalPin),
        Slot {
            device_id: "b".into(),
            ..slot("foreign", "b", now, Ack::Normal)
        },
    ] {
        let tx = db.transaction().unwrap();
        assert!(apply(&tx, packet(2, vec![bad]), now).is_err());
        tx.rollback().unwrap();
    }
    assert_eq!(synced(&db).unwrap().cursor, 1);
    assert!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE json_type(v,'$.pin') IS NOT NULL)",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    assert_eq!(list::<Alert>(&db, "alert").unwrap().len(), 1);
}
/// 지금 도래한 관리 회차 `ids`를 캐시에 넣고 알림으로 만든다(표시 전).
fn arrive(c: &Client, ids: &[&str]) {
    let now = Timestamp::now();
    let slots = ids
        .iter()
        .map(|id| slot(id, id, now, Ack::Normal))
        .collect();
    apply(&c.db.lock().unwrap(), packet(1, slots), now).unwrap();
    assert_eq!(c.tick().unwrap().pending.len(), ids.len());
}
/// `send`가 서버 수신을 확인한 뒤 하는 일: outbox 행 삭제.
fn deliver_all(c: &Client) {
    c.db.lock()
        .unwrap()
        .execute("DELETE FROM outbox", [])
        .unwrap();
}
fn on_disk(dir: &Path) -> crate::mode::State {
    mode_state(dir, crate::mode::Mode::Client, false).unwrap()
}
#[test]
fn obligations_count_unconfirmed_occurrences_and_undelivered_confirmations() {
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    assert_eq!(c.obligations().unwrap(), 0);
    arrive(&c, &["a1", "a2"]);
    assert_eq!(c.obligations().unwrap(), 2, "표시 전 회차도 의무");
    c.shown("a1", true).unwrap();
    assert_eq!(
        c.obligations().unwrap(),
        2,
        "표시 보고는 의무가 아니고 회차는 그대로"
    );
    c.confirm("a1", "").unwrap();
    assert_eq!(
        c.obligations().unwrap(),
        2,
        "확인했지만 전달 전: 회차가 전달 대기로 바뀜(이중 집계 없음)"
    );
    assert_eq!(
        on_disk(dir.path()).pending,
        2,
        "읽기 전용 디스크 판독도 같음"
    );
    deliver_all(&c);
    assert_eq!(c.obligations().unwrap(), 1);
    c.shown("a2", true).unwrap();
    c.confirm("a2", "").unwrap();
    deliver_all(&c);
    assert_eq!(c.obligations().unwrap(), 0);
    assert_eq!(on_disk(dir.path()).pending, 0);
}
#[test]
fn leaving_client_is_refused_until_every_obligation_is_delivered() {
    use crate::mode::{self, Event, Mode, Reject};
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    arrive(&c, &["a1"]);
    c.shown("a1", true).unwrap();
    let state = on_disk(dir.path());
    assert_eq!(state.pending, 1);
    assert_eq!(
        mode::apply(&state, Event::Switch(Mode::Local)),
        Err(Reject::PendingObligations)
    );
    c.confirm("a1", "").unwrap();
    assert_eq!(
        mode::apply(&on_disk(dir.path()), Event::Switch(Mode::Server)),
        Err(Reject::PendingObligations),
        "확인 이벤트가 전달 전이면 여전히 거부"
    );
    deliver_all(&c);
    let free = on_disk(dir.path());
    assert_eq!(
        mode::apply(&free, Event::Switch(Mode::Local)),
        Ok(mode::State {
            mode: Mode::Local,
            ..free
        })
    );
}
#[test]
fn mode_state_reads_without_a_cache_and_marks_abandoned_alerts() {
    let dir = tempfile::tempdir().unwrap();
    let none = mode_state(dir.path(), crate::mode::Mode::Local, false).unwrap();
    assert_eq!((none.pending, none.abandoned), (0, false));
    assert!(
        !dir.path().join("managed.sqlite").exists(),
        "읽기는 캐시를 만들지 않음"
    );
    let c = cache(dir.path());
    arrive(&c, &["a1"]);
    // `forget`(관리 관계 파기·미확인)이 하는 일: 미확인 회차는 의무에서 빠지고 폐기 표시가 남는다.
    c.db.lock()
        .unwrap()
        .execute("UPDATE kv SET kind='unacknowledged' WHERE kind='alert'", [])
        .unwrap();
    let s = on_disk(dir.path());
    assert_eq!((s.pending, s.abandoned), (0, true));
}

// ───── 앱 시작·전환 경로(`mode::startup`·`mode::switch`·`mode::verdict`) ─────
fn save_mode(dir: &Path, mode: Option<crate::mode::Mode>) -> Vec<u8> {
    let s = crate::settings::Settings {
        mode,
        ..Default::default()
    };
    crate::settings::save(dir, &s).unwrap();
    std::fs::read(crate::settings::path(dir)).unwrap()
}
#[test]
fn startup_keeps_running_as_client_while_obligations_remain() {
    use crate::mode::{self, Mode, Notice};
    for configured in [Mode::Local, Mode::Server] {
        let dir = tempfile::tempdir().unwrap();
        let c = cache(dir.path());
        arrive(&c, &["a1", "a2"]);
        let saved = save_mode(dir.path(), Some(configured));
        let st = mode::startup(dir.path());
        assert_eq!((st.configured, st.active), (configured, Mode::Client));
        assert_eq!(st.notice, Some(Notice::ForcedClient { pending: 2 }));
        assert_eq!(
            std::fs::read(crate::settings::path(dir.path())).unwrap(),
            saved,
            "저장된 모드는 사용자가 정한 그대로"
        );
        assert!(!dir.path().join("server").exists());
    }
    // 같은 이유로 모드 설정이 없고(추론) 설정 파일이 깨졌어도 의무가 있으면 client.
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    arrive(&c, &["a1"]);
    std::fs::write(crate::settings::path(dir.path()), b"{").unwrap();
    assert_eq!(mode::startup(dir.path()).active, Mode::Client);
}
#[test]
fn forced_client_blocks_even_acknowledged_switches_and_preserves_the_saved_role() {
    use crate::mode::{self, Mode, Reject, SwitchError, Verdict};
    for configured in [Mode::Local, Mode::Server] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let c = cache(home);
        let saved = save_mode(home, Some(configured));
        assert_eq!(mode::current(home).unwrap().mode, configured);
        // 설정 화면을 연 뒤 도착하고, 확인했지만 아직 전달되지 않은 의무도 저장 시 다시 읽는다.
        arrive(&c, &["a1"]);
        c.shown("a1", true).unwrap();
        c.confirm("a1", "").unwrap();
        let state = mode::current(home).unwrap();
        assert_eq!((state.mode, state.pending), (Mode::Client, 1));
        assert_eq!(
            mode::snapshot(home, &crate::settings::load(home)).unwrap(),
            (configured, state)
        );
        for target in [Mode::Local, Mode::Server] {
            assert_eq!(
                mode::verdict(&state, target),
                Verdict::Rejected(Reject::PendingObligations)
            );
            for ack in [false, true] {
                assert_eq!(
                    mode::switch(home, target, ack),
                    Err(SwitchError::Rejected(Reject::PendingObligations, 1))
                );
            }
        }
        assert_eq!(mode::verdict(&state, Mode::Client), Verdict::Current);
        assert_eq!(mode::switch(home, Mode::Client, true), Ok(Mode::Client));
        assert_eq!(std::fs::read(crate::settings::path(home)).unwrap(), saved);

        deliver_all(&c);
        assert_eq!(mode::current(home).unwrap().mode, configured);
        if configured == Mode::Server {
            assert_eq!(
                mode::switch(home, Mode::Local, false),
                Err(SwitchError::Rejected(Reject::ServerStopUnconfirmed, 0))
            );
        }
        assert_eq!(mode::switch(home, Mode::Local, true), Ok(Mode::Local));
    }
}
#[test]
fn unreadable_obligations_do_not_authorize_a_switch() {
    use crate::mode::{self, Mode, Notice, SwitchError};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let saved = save_mode(home, Some(Mode::Server));
    std::fs::write(home.join("managed.sqlite"), b"invalid cache").unwrap();
    let startup = mode::startup(home);
    assert_eq!(startup.active, Mode::Server);
    assert!(matches!(
        startup.notice,
        Some(Notice::ObligationsUnreadable(_))
    ));
    assert!(mode::current(home).is_err());
    assert!(matches!(
        mode::switch(home, Mode::Local, true),
        Err(SwitchError::Storage(_))
    ));
    assert_eq!(std::fs::read(crate::settings::path(home)).unwrap(), saved);
}
#[test]
fn startup_follows_the_saved_mode_once_obligations_are_settled_or_abandoned() {
    use crate::mode::{self, Mode};
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    arrive(&c, &["a1"]);
    save_mode(dir.path(), Some(Mode::Local));
    assert_eq!(mode::startup(dir.path()).active, Mode::Client);
    c.forget("a").unwrap();
    let st = mode::startup(dir.path());
    assert_eq!(
        (st.configured, st.active, st.notice),
        (Mode::Local, Mode::Local, None)
    );
    assert!(
        mode::current(dir.path()).unwrap().abandoned,
        "폐기는 미확인으로 남고 확인으로 집계되지 않음"
    );
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    arrive(&c, &["a1"]);
    save_mode(dir.path(), Some(Mode::Server));
    c.shown("a1", true).unwrap();
    c.confirm("a1", "").unwrap();
    assert_eq!(mode::startup(dir.path()).active, Mode::Client, "전달 전");
    deliver_all(&c);
    assert_eq!(mode::startup(dir.path()).active, Mode::Server);
}
#[test]
fn fresh_home_starts_local_and_creates_nothing() {
    use crate::mode::{self, Mode};
    let dir = tempfile::tempdir().unwrap();
    let st = mode::startup(dir.path());
    assert_eq!(
        (st.configured, st.active, st.notice),
        (Mode::Local, Mode::Local, None)
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn switch_goes_through_the_rules_and_a_refusal_writes_nothing() {
    use crate::mode::{self, Mode, Reject, SwitchError, Verdict};
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    arrive(&c, &["a1", "a2"]);
    let saved = save_mode(dir.path(), Some(Mode::Client));
    let state = mode::current(dir.path()).unwrap();
    assert_eq!(
        mode::verdict(&state, Mode::Local),
        Verdict::Rejected(Reject::PendingObligations)
    );
    assert_eq!(mode::verdict(&state, Mode::Client), Verdict::Current);
    assert_eq!(
        mode::switch(dir.path(), Mode::Server, true),
        Err(SwitchError::Rejected(Reject::PendingObligations, 2))
    );
    assert_eq!(
        std::fs::read(crate::settings::path(dir.path())).unwrap(),
        saved,
        "거부된 적용은 파일을 바꾸지 않음"
    );
    // 비상 폐기(forget) 뒤에는 허용되고, 폐기는 확인으로 세지 않는다.
    c.forget("a").unwrap();
    assert_eq!(
        mode::switch(dir.path(), Mode::Local, false),
        Ok(Mode::Local)
    );
    let after = crate::settings::load(dir.path());
    assert_eq!(after.settings.mode, Some(Mode::Local));
    assert!(mode::current(dir.path()).unwrap().abandoned);
}
#[test]
fn leaving_server_needs_the_ack_and_same_mode_is_a_no_op() {
    use crate::mode::{self, Mode, Reject, SwitchError, Verdict};
    let dir = tempfile::tempdir().unwrap();
    let saved = save_mode(dir.path(), Some(Mode::Server));
    let state = mode::current(dir.path()).unwrap();
    assert_eq!(
        mode::verdict(&state, Mode::Local),
        Verdict::ConfirmServerStop
    );
    assert_eq!(mode::verdict(&state, Mode::Server), Verdict::Current);
    assert_eq!(
        mode::switch(dir.path(), Mode::Local, false),
        Err(SwitchError::Rejected(Reject::ServerStopUnconfirmed, 0))
    );
    assert_eq!(
        mode::switch(dir.path(), Mode::Server, true),
        Ok(Mode::Server)
    );
    assert_eq!(
        std::fs::read(crate::settings::path(dir.path())).unwrap(),
        saved
    );
    assert_eq!(
        mode::switch(dir.path(), Mode::Client, true),
        Ok(Mode::Client)
    );
    assert_eq!(
        crate::settings::load(dir.path()).settings.mode,
        Some(Mode::Client)
    );
    // 로컬에서는 확인 없이 어디로든(D3 ①), 파일이 없던 홈에는 설정 파일 하나만 생긴다.
    let fresh = tempfile::tempdir().unwrap();
    assert_eq!(
        mode::switch(fresh.path(), Mode::Server, false),
        Ok(Mode::Server)
    );
    let names: Vec<_> = std::fs::read_dir(fresh.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, [std::ffi::OsString::from("settings.json")]);
}
#[test]
fn hosting_a_server_twice_fails_visibly_instead_of_falling_back() {
    let dir = tempfile::tempdir().unwrap();
    let first = crate::mode::host_server(dir.path()).unwrap();
    assert!(first.start_error.is_none());
    assert!(dir.path().join("server").join("server.sqlite").is_file());
    assert!(!dir.path().join("managed.sqlite").exists());
    assert_eq!(
        crate::mode::host_server(dir.path()).err().as_deref(),
        Some("SERVER_ALREADY_RUNNING")
    );
}
/// GUI 스모크용 픽스처 생성기(평소엔 실행하지 않음, `-- --ignored`): `KANSEITO_SMOKE_HOME`에 미결 관리 의무가 1건 있는
/// 클라이언트 캐시를 앱과 같은 경로(`Client::open`·`apply`·`shown`·`confirm`)로 만든다. 회차를 확인했지만 그 확인이 서버에
/// 전달되지 않은 상태라 표시할 알림(창·소리)이 없다.
#[test]
#[ignore]
fn smoke_fixture_with_one_obligation() {
    let dir = std::env::var_os("KANSEITO_SMOKE_HOME").expect("KANSEITO_SMOKE_HOME");
    let c = cache(Path::new(&dir));
    arrive(&c, &["a1"]);
    c.shown("a1", true).unwrap();
    c.confirm("a1", "").unwrap();
    assert_eq!(c.obligations().unwrap(), 1);
}

#[test]
fn cached_view_matches_the_app_and_never_moves_or_confirms_alarms() {
    let dir = tempfile::tempdir().unwrap();
    assert!(cached(dir.path()).unwrap().is_none());
    let c = cache(dir.path());
    let now = Timestamp::now();
    let at = |secs| now + jiff::SignedDuration::from_secs(secs);
    {
        let db = c.db.lock().unwrap();
        queue(&db, &slot("due", "x", at(-5), Ack::Normal)).unwrap();
        queue(&db, &slot("later", "y", at(600), Ack::Normal)).unwrap();
        queue(&db, &slot("last", "y", at(1200), Ack::Normal)).unwrap();
    }
    for _ in 0..2 {
        let s = cached(dir.path()).unwrap().unwrap();
        assert!(s.pending.is_empty());
        let ids: Vec<_> = s.next.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["due", "later"]);
    }
    let live = c.tick().unwrap();
    assert_eq!(live.pending.len(), 1);
    assert!(cached(dir.path()).unwrap().unwrap() == live);
}

/// 보낼 보고가 없어도 서버와 끊겼다 이어지면 허용 방식을 다시 알린다(서버 업데이트·응답 유실).
#[test]
fn a_lost_sync_makes_an_idle_client_announce_its_modes_again() {
    use std::sync::atomic::AtomicUsize;
    let dir = tempfile::tempdir().unwrap();
    let c = cache(dir.path());
    let (told, polls) = (Arc::new(AtomicUsize::new(0)), AtomicUsize::new(0));
    let seen = told.clone();
    let host = link::Host::start(
        dir.path(),
        "127.0.0.1:0",
        Arc::new(move |_, op, v| match op {
            "device" => {
                assert_eq!(v, consent(&[Ack::Normal, Ack::Pin, Ack::Server]));
                seen.fetch_add(1, SeqCst);
                Ok(json!({"ok":true}))
            }
            // 처음 알린 뒤의 동기화 한 번만 실패한다.
            "sync" if seen.load(SeqCst) == 1 && polls.fetch_add(1, SeqCst) == 0 => {
                Err(STORAGE.into())
            }
            _ => Ok(Value::Null),
        }),
    )
    .unwrap();
    let id = register(&c, &host);
    host.approve(&id, true).unwrap();
    c.spawn(&id);
    let until = std::time::Instant::now() + Duration::from_secs(15);
    while told.load(SeqCst) < 2 {
        assert!(std::time::Instant::now() < until, "not announced again");
        thread::sleep(Duration::from_millis(40));
    }
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(told.load(SeqCst), 2, "a healthy link announces once");
}
