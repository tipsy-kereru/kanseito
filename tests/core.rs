//! store·runner 통합 테스트. 실제 프로세스를 띄우고, 데이터 폴더는 항상 임시 폴더다
//! (사용자 `%USERPROFILE%\.seal-timer`를 쓰지 않음). 불변식 대응은 테스트 이름의 i1~i4.

use std::fs::{self, OpenOptions};
use std::sync::{Arc, Barrier};
use std::thread;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use seal_timer::model::{Outcome, PauseReason, Phase};
use seal_timer::runner::{FireResult, TAIL_BYTES, due, fire, recover_all};
use seal_timer::schedule::Schedule;
use seal_timer::store::{CommandSpec, Kind, Store};
use tempfile::TempDir;

#[cfg(windows)]
mod sh {
    pub const SLEEP2: &str = "ping -n 3 127.0.0.1 >nul";
    pub const SLEEP30: &str = "ping -n 30 127.0.0.1 >nul";
    pub const BIG: &str = "(for /L %i in (1,1,600) do @echo 0123456789) & echo END";
    pub const TOUCH: &str = "echo x > marker.txt";
}
#[cfg(not(windows))]
mod sh {
    pub const SLEEP2: &str = "sleep 2";
    pub const SLEEP30: &str = "sleep 30";
    pub const BIG: &str =
        "i=0; while [ $i -lt 600 ]; do echo 0123456789; i=$((i+1)); done; echo END";
    pub const TOUCH: &str = "echo x > marker.txt";
}

fn store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path()).unwrap();
    (dir, s)
}

fn now() -> Timestamp {
    Timestamp::now()
}

fn spec(cmd: &str, timeout_secs: u32) -> CommandSpec {
    CommandSpec {
        command: cmd.into(),
        cwd: None,
        timeout_secs,
    }
}

const HOURLY: Schedule = Schedule::Interval { secs: 3600 };

/// 명령 타이머를 만들고 GUI 승인까지.
fn approved(s: &Store, c: CommandSpec) -> String {
    let h = c.hash();
    let id = s.add("t", HOURLY, Some(c), now()).unwrap();
    let t = s.approve(&id, &h, &znow()).unwrap();
    assert_eq!(t.state.phase, Phase::Active);
    id
}

fn ran(r: FireResult) -> seal_timer::store::HistoryEntry {
    match r {
        FireResult::Ran(e) => e,
        other => panic!("실행되지 않음: {other:?}"),
    }
}

fn runs(s: &Store) -> usize {
    s.history()
        .unwrap()
        .iter()
        .filter(|e| e.kind == Kind::Run)
        .count()
}

#[test]
fn success_path_records_hash_and_resets() {
    let (_d, s) = store();
    let c = spec("exit 0", 10);
    let id = approved(&s, c.clone());
    let e = ran(fire(&s, &id).unwrap());
    assert_eq!(e.outcome, Some(Outcome::Success));
    assert_eq!(e.exit_code, Some(0));
    assert_eq!(e.command_hash, Some(c.hash())); // F17
    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!((t.state.phase, t.state.running), (Phase::Active, 0));
}

#[test]
fn notify_only_fire_is_notified() {
    let (_d, s) = store();
    let id = s.add("n", HOURLY, None, now()).unwrap();
    assert_eq!(fire(&s, &id).unwrap(), FireResult::Notified);
    let h = s.history().unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].outcome, Some(Outcome::Notified));
}

#[test]
fn i1_pending_command_fire_refused() {
    let (d, s) = store();
    let id = s
        .add("p", HOURLY, Some(spec(sh::TOUCH, 10)), now())
        .unwrap();
    assert_eq!(fire(&s, &id).unwrap(), FireResult::NoOp(Phase::Pending));
    assert!(!d.path().join("marker.txt").exists());
    assert_eq!(runs(&s), 0);
}

#[test]
fn i1_tampered_command_text_demoted_not_run() {
    let (d, s) = store();
    let id = approved(&s, spec("exit 0", 10));
    // 승인 후 저장 파일의 명령 원문만 바꾼다(해시·승인 필드는 그대로).
    let path = d.path().join("timers.json");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        text.replace("\"exit 0\"", &format!("{:?}", sh::TOUCH)),
    )
    .unwrap();

    assert_eq!(fire(&s, &id).unwrap(), FireResult::NoOp(Phase::Pending));
    assert!(!d.path().join("marker.txt").exists());
    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!((t.state.approved, t.approved_at), (None, None));
    assert!(s.history().unwrap().iter().any(|e| e.kind == Kind::Demote));
}

#[test]
fn i4_command_change_requires_reapproval() {
    let (_d, s) = store();
    let old = spec("exit 0", 10);
    let id = approved(&s, old.clone());

    // 같은 내용으로 다시 설정해도 Pending(F9).
    let t = s.set_command(&id, old.clone(), now()).unwrap();
    assert_eq!(
        (t.state.phase, t.state.approved.clone()),
        (Phase::Pending, None)
    );
    assert_eq!(t.approved_at, None);

    let new = spec("exit 0", 20);
    s.set_command(&id, new.clone(), now()).unwrap();
    // 이전 명령의 승인은 무효(F12).
    let t = s.approve(&id, &old.hash(), &znow()).unwrap();
    assert_eq!(t.state.phase, Phase::Pending);
    assert_eq!(fire(&s, &id).unwrap(), FireResult::NoOp(Phase::Pending));
    let t = s.approve(&id, &new.hash(), &znow()).unwrap();
    assert_eq!(t.state.phase, Phase::Active);
    assert!(t.approved_at.is_some());
    assert_eq!(ran(fire(&s, &id).unwrap()).outcome, Some(Outcome::Success));
}

#[test]
fn i2_concurrent_fire_one_skipped_overlap() {
    let (_d, s) = store();
    let id = approved(&s, spec(sh::SLEEP2, 30));
    let dir = s.dir().to_path_buf();
    let gate = Arc::new(Barrier::new(2));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let (dir, id, gate) = (dir.clone(), id.clone(), gate.clone());
            thread::spawn(move || {
                let s = Store::open(dir).unwrap();
                gate.wait();
                fire(&s, &id).unwrap()
            })
        })
        .collect();
    let mut results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    results.sort_by_key(|r| matches!(r, FireResult::Ran(_)));
    assert_eq!(results[0], FireResult::Overlap { recorded: true });
    assert_eq!(ran(results.remove(1)).outcome, Some(Outcome::Success));
    assert_eq!(runs(&s), 1);
    let h = s.history().unwrap();
    assert!(h.iter().any(|e| e.outcome == Some(Outcome::SkippedOverlap)));
}

/// 저장 상태를 "실행 중"으로 만든다(러너가 exit 없이 죽은 것과 같은 디스크 상태).
fn mark_running(s: &Store, id: &str) {
    let l = s.lock().unwrap();
    let mut timers = l.load(now()).unwrap();
    let t = timers.get_mut(id).unwrap();
    t.state.phase = Phase::Running;
    t.state.running = 1;
    assert!(t.state.valid());
    l.save(&timers).unwrap();
}

#[test]
fn recover_lost_run_counts_as_failure() {
    let (_d, s) = store();
    let id = approved(&s, spec("exit 0", 10));
    mark_running(&s, &id);
    assert_eq!(recover_all(&s).unwrap(), vec![id.clone()]);
    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Retrying(1));
    assert_eq!((t.state.running, t.state.failures), (0, 1));
    assert_eq!(t.state.last, Some(Outcome::Lost));
    assert!(t.retry_at.is_some());
    assert!(s.history().unwrap().iter().any(|e| e.kind == Kind::Recover));
}

#[test]
fn fire_recovers_then_skips_retrying() {
    let (_d, s) = store();
    let id = approved(&s, spec("exit 0", 10));
    mark_running(&s, &id);
    assert_eq!(fire(&s, &id).unwrap(), FireResult::SkippedRetrying);
}

#[test]
fn held_run_lock_is_not_recovered() {
    let (_d, s) = store();
    let id = approved(&s, spec("exit 0", 10));
    mark_running(&s, &id);
    let held = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(s.run_lock_path(&id).unwrap())
        .unwrap();
    held.lock().unwrap();
    assert!(recover_all(&s).unwrap().is_empty());
    assert_eq!(
        fire(&s, &id).unwrap(),
        FireResult::Overlap { recorded: true }
    );
    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!((t.state.phase, t.state.running), (Phase::Running, 1));
}

#[test]
fn corrupt_state_demoted_once() {
    let (d, s) = store();
    let id = approved(&s, spec("exit 0", 10));
    let path = d.path().join("timers.json");
    let text = fs::read_to_string(&path).unwrap();
    let bad = text.replace("\"phase\": \"active\"", "\"phase\": {\"retrying\": 99}");
    assert_ne!(bad, text);
    fs::write(&path, bad).unwrap();

    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Pending);
    assert_eq!(t.state.approved, None);
    s.get(&id, now()).unwrap();
    let demotes = s
        .history()
        .unwrap()
        .iter()
        .filter(|e| e.kind == Kind::Demote)
        .count();
    assert_eq!(demotes, 1, "강등은 한 번 기록되고 저장된다");
}

#[test]
fn unparseable_store_is_error_not_overwritten() {
    let (d, s) = store();
    let path = d.path().join("timers.json");
    fs::write(&path, "{not json").unwrap();
    assert!(s.get("t1", now()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");
}

#[test]
fn i3_exit_fail_backoff_then_paused() {
    let (_d, s) = store();
    let id = approved(&s, spec("exit 1", 10));
    for (n, wait) in [(1, 30), (2, 60), (3, 120)] {
        let e = ran(fire(&s, &id).unwrap());
        assert_eq!((e.outcome, e.exit_code), (Some(Outcome::Failed), Some(1)));
        let t = s.get(&id, now()).unwrap().unwrap();
        assert_eq!(t.state.phase, Phase::Retrying(n));
        assert_eq!((t.state.failures, t.state.retry_wait), (n, wait));
        let retry_at = t.retry_at.unwrap();
        let gap = retry_at.duration_since(e.at);
        assert!(gap >= SignedDuration::from_secs(wait.into()));
        assert!(gap < SignedDuration::from_secs((wait + 10).into()));

        // 가짜 시계: 대기 끝 1초 전에는 아무것도 하지 않고, 끝나면 retryDue + 재실행 대상.
        let before = (retry_at - SignedDuration::from_secs(1)).to_zoned(TimeZone::UTC);
        assert!(due(&s, &before).unwrap().is_empty());
        assert_eq!(
            fire(&s, &id).unwrap(),
            FireResult::SkippedRetrying,
            "백오프 중 fire는 버림"
        );
        assert_eq!(
            due(&s, &retry_at.to_zoned(TimeZone::UTC)).unwrap(),
            vec![id.clone()]
        );
        assert_eq!(
            s.get(&id, now()).unwrap().unwrap().state.phase,
            Phase::Active
        );
    }
    // 4번째 실패(재시도 3회 소진) → paused(failed).
    ran(fire(&s, &id).unwrap());
    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Paused(PauseReason::Failed));
    assert_eq!((t.state.failures, t.retry_at), (4, None));
    let later = (now() + SignedDuration::from_mins(10)).to_zoned(TimeZone::UTC);
    assert!(due(&s, &later).unwrap().is_empty());
    assert_eq!(
        fire(&s, &id).unwrap(),
        FireResult::NoOp(Phase::Paused(PauseReason::Failed))
    );
    assert_eq!(runs(&s), 4);
}

#[test]
fn due_consumes_schedule_slot_once() {
    let (_d, s) = store();
    let t0 = now();
    let id = s
        .add("n", Schedule::Interval { secs: 60 }, None, t0)
        .unwrap();
    let at = |secs| (t0 + SignedDuration::from_secs(secs)).to_zoned(TimeZone::UTC);
    assert!(due(&s, &at(59)).unwrap().is_empty());
    assert_eq!(due(&s, &at(185)).unwrap(), vec![id.clone()]);
    assert!(
        due(&s, &at(186)).unwrap().is_empty(),
        "놓친 회차는 쌓이지 않음"
    );
    assert_eq!(due(&s, &at(240)).unwrap(), vec![id]);
}

#[test]
fn timeout_kills_process() {
    let (_d, s) = store();
    let id = approved(&s, spec(sh::SLEEP30, 1));
    let e = ran(fire(&s, &id).unwrap());
    assert_eq!(e.outcome, Some(Outcome::TimedOut));
    assert!(e.duration_ms.unwrap() < 10_000, "{:?}", e.duration_ms);
    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!(
        (t.state.phase, t.state.last),
        (Phase::Retrying(1), Some(Outcome::TimedOut))
    );
}

#[test]
fn output_tail_truncated_to_4kb() {
    let (_d, s) = store();
    let id = approved(&s, spec(sh::BIG, 30));
    let e = ran(fire(&s, &id).unwrap());
    assert_eq!(e.outcome, Some(Outcome::Success));
    assert_eq!(e.stdout.len(), TAIL_BYTES);
    assert!(
        e.stdout.trim_end().ends_with("END"),
        "{:?}",
        &e.stdout[4000..]
    );
}

#[test]
fn spawn_failure_is_exit_fail() {
    let (d, s) = store();
    let mut c = spec("exit 0", 10);
    c.cwd = Some(d.path().join("없는-폴더").display().to_string());
    let id = approved(&s, c);
    let e = ran(fire(&s, &id).unwrap());
    assert_eq!((e.outcome, e.exit_code), (Some(Outcome::Failed), None));
    assert!(e.note.unwrap().contains("spawn"));
    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Retrying(1));
}

#[test]
fn approval_hash_is_canonical() {
    let a = CommandSpec {
        command: "ab".into(),
        cwd: Some("c".into()),
        timeout_secs: 5,
    };
    let b = CommandSpec {
        command: "a".into(),
        cwd: Some("bc".into()),
        timeout_secs: 5,
    };
    assert_ne!(a.hash(), b.hash(), "구분자 충돌 없음");
    assert_ne!(
        a.hash(),
        CommandSpec {
            cwd: None,
            ..a.clone()
        }
        .hash()
    );
    assert_ne!(
        a.hash(),
        CommandSpec {
            timeout_secs: 6,
            ..a.clone()
        }
        .hash()
    );
    assert_eq!(a.hash(), a.clone().hash());
    assert_eq!(a.hash().0.len(), 64);
}

#[test]
fn invalid_inputs_rejected() {
    let (_d, s) = store();
    assert!(s.add("x", HOURLY, Some(spec(" ", 10)), now()).is_err());
    assert!(s.add("x", HOURLY, Some(spec("exit 0", 0)), now()).is_err());
    assert!(
        s.add("x", HOURLY, Some(spec("exit 0", 601)), now())
            .is_err()
    );
    assert!(s.run_lock_path("..\\x").is_err());
}

// ---- 리뷰 r1 회귀 (N2-R1-01..05) ----

fn znow() -> jiff::Zoned {
    jiff::Zoned::now()
}

fn utc(t: Timestamp) -> jiff::Zoned {
    t.to_zoned(TimeZone::UTC)
}

fn secs(t: Timestamp, s: i64) -> Timestamp {
    t + SignedDuration::from_secs(s)
}

/// 저장 상태를 직접 바꾼다(디스크 상태 재현용, 바꾼 뒤에도 valid여야 함).
fn set_state(s: &Store, id: &str, f: impl FnOnce(&mut seal_timer::model::TimerState)) {
    let l = s.lock().unwrap();
    let mut timers = l.load(now()).unwrap();
    f(&mut timers.get_mut(id).unwrap().state);
    assert!(timers[id].state.valid(), "{:?}", timers[id].state);
    l.save(&timers).unwrap();
}

fn count(s: &Store, kind: Kind, outcome: Option<Outcome>) -> usize {
    s.history()
        .unwrap()
        .iter()
        .filter(|e| e.kind == kind && (outcome.is_none() || e.outcome == outcome))
        .count()
}

fn hold_run_lock(s: &Store, id: &str) -> std::fs::File {
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(s.run_lock_path(id).unwrap())
        .unwrap();
    f.lock().unwrap();
    f
}

#[test]
fn r1_01_repeated_fire_results_each_recorded() {
    let (_d, s) = store();
    // 반복 알림 전용 타이머: 매번 Notified + 이력 1건.
    let n = s.add("n", HOURLY, None, now()).unwrap();
    for _ in 0..3 {
        assert_eq!(fire(&s, &n).unwrap(), FireResult::Notified);
    }
    assert_eq!(count(&s, Kind::Fire, Some(Outcome::Notified)), 3);

    // overlap 반복.
    let o = approved(&s, spec("exit 0", 10));
    mark_running(&s, &o);
    let _held = hold_run_lock(&s, &o);
    for _ in 0..2 {
        assert_eq!(
            fire(&s, &o).unwrap(),
            FireResult::Overlap { recorded: true }
        );
    }
    assert_eq!(count(&s, Kind::Fire, Some(Outcome::SkippedOverlap)), 2);

    // 재시도 대기 중 반복.
    let r = approved(&s, spec("exit 0", 10));
    set_state(&s, &r, |st| {
        st.phase = Phase::Retrying(1);
        st.failures = 1;
        st.retry_wait = 30;
    });
    for _ in 0..2 {
        assert_eq!(fire(&s, &r).unwrap(), FireResult::SkippedRetrying);
    }
    assert_eq!(count(&s, Kind::Fire, Some(Outcome::SkippedRetrying)), 2);
}

#[test]
fn r1_02_crash_at_third_failure_recovers_to_paused_failed() {
    let (_d, s) = store();
    let id = approved(&s, spec("exit 0", 10));
    set_state(&s, &id, |st| {
        st.phase = Phase::Running;
        st.running = 1;
        st.failures = 3;
    });
    let paused = FireResult::NoOp(Phase::Paused(PauseReason::Failed));
    assert_eq!(fire(&s, &id).unwrap(), paused);
    let t = s.get(&id, now()).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Paused(PauseReason::Failed));
    assert_eq!((t.state.running, t.state.failures), (0, 4));
    assert_eq!(fire(&s, &id).unwrap(), paused);
    assert_eq!(count(&s, Kind::Recover, None), 1, "Recover 이력은 한 번");
}

#[test]
fn r1_02_orphan_crash_in_pending_and_paused_saved() {
    let (_d, s) = store();
    let p = approved(&s, spec("exit 0", 10));
    set_state(&s, &p, |st| {
        st.phase = Phase::Pending;
        st.approved = None;
        st.running = 1;
    });
    let u = approved(&s, spec("exit 0", 10));
    set_state(&s, &u, |st| {
        st.phase = Phase::Paused(PauseReason::User);
        st.running = 1;
    });
    for (id, phase) in [(&p, Phase::Pending), (&u, Phase::Paused(PauseReason::User))] {
        assert_eq!(fire(&s, id).unwrap(), FireResult::NoOp(phase));
        let t = s.get(id, now()).unwrap().unwrap();
        assert_eq!((t.state.phase, t.state.running), (phase, 0));
        assert_eq!(t.state.last, Some(Outcome::Lost));
        fire(&s, id).unwrap();
    }
    assert_eq!(count(&s, Kind::Recover, None), 2, "타이머마다 한 번");
}

#[test]
fn r1_03_due_skips_pending_and_paused_then_rearms() {
    let (_d, s) = store();
    let t0 = now();
    let every = Schedule::Interval { secs: 60 };
    let c = spec("exit 0", 10);
    let p = s.add("p", every.clone(), Some(c.clone()), t0).unwrap();
    let u = s.add("u", every, None, t0).unwrap();
    s.pause(&u, t0).unwrap();

    assert!(due(&s, &utc(secs(t0, 185))).unwrap().is_empty());
    assert_eq!(
        s.get(&p, t0).unwrap().unwrap().last_due,
        None,
        "회차 미소비"
    );

    // 승인·재개 시점부터 다시 센다: 즉시 실행 없음(F7), 다음 정규 회차에 발화.
    s.approve(&p, &c.hash(), &utc(secs(t0, 185))).unwrap();
    s.resume(&u, &utc(secs(t0, 185))).unwrap();
    assert!(due(&s, &utc(secs(t0, 186))).unwrap().is_empty());
    assert_eq!(due(&s, &utc(secs(t0, 240))).unwrap(), vec![p, u]);
    assert_eq!(count(&s, Kind::Missed, None), 0);
}

#[test]
fn r1_03_one_shot_missed_while_held_completes_without_run() {
    let (_d, s) = store();
    let t0 = now();
    let c = spec("exit 0", 10);
    let short = Schedule::Countdown { secs: 60 };
    // Pending 동안 시각이 지남 → 승인 시 missed 기록 후 완료(F22 권장 해석).
    let p = s.add("p", short.clone(), Some(c.clone()), t0).unwrap();
    let t = s.approve(&p, &c.hash(), &utc(secs(t0, 120))).unwrap();
    assert_eq!(t.state.phase, Phase::Active);
    assert_eq!(t.last_due, Some(secs(t0, 60)));
    // Paused 동안 시각이 지남 → 재개 시 같은 처리.
    let u = s.add("u", short, None, t0).unwrap();
    s.pause(&u, secs(t0, 10)).unwrap();
    s.resume(&u, &utc(secs(t0, 120))).unwrap();
    assert!(due(&s, &utc(secs(t0, 3600))).unwrap().is_empty());
    assert_eq!(count(&s, Kind::Missed, None), 2);
    assert_eq!(runs(&s), 0);

    // 시각 전에 승인하면 원래 시각에 발화한다.
    let q = s
        .add("q", Schedule::Countdown { secs: 600 }, Some(c.clone()), t0)
        .unwrap();
    s.approve(&q, &c.hash(), &utc(secs(t0, 120))).unwrap();
    assert!(due(&s, &utc(secs(t0, 599))).unwrap().is_empty());
    assert_eq!(due(&s, &utc(secs(t0, 600))).unwrap(), vec![q]);
    assert_eq!(count(&s, Kind::Missed, None), 2);
}

#[test]
fn r1_04_corrupt_schedule_paused_without_panic() {
    let (d, s) = store();
    let a = s.add("a", HOURLY, None, now()).unwrap();
    let b = s
        .add("b", Schedule::Interval { secs: 7200 }, None, now())
        .unwrap();
    let path = d.path().join("timers.json");
    let text = fs::read_to_string(&path).unwrap();
    let bad = text
        .replace("\"secs\": 3600", "\"secs\": 0")
        .replace("\"secs\": 7200", "\"secs\": 18446744073709551615");
    assert_ne!(bad, text);
    fs::write(&path, bad).unwrap();

    let later = utc(secs(now(), 10 * 86_400));
    assert!(due(&s, &later).unwrap().is_empty());
    for id in [&a, &b] {
        let t = s.get(id, now()).unwrap().unwrap();
        assert_eq!(t.state.phase, Phase::Paused(PauseReason::User));
    }
    assert_eq!(count(&s, Kind::Demote, None), 2, "한 번씩만");
    assert!(
        s.add("c", Schedule::Interval { secs: 0 }, None, now())
            .is_err()
    );
}

#[test]
fn r1_05_removed_running_id_not_reused() {
    let (_d, s) = store();
    s.add("a", HOURLY, None, now()).unwrap();
    let id = approved(&s, spec(sh::SLEEP2, 30));
    let (dir, rid) = (s.dir().to_path_buf(), id.clone());
    let h = thread::spawn(move || fire(&Store::open(dir).unwrap(), &rid).unwrap());
    let start = std::time::Instant::now();
    while s.get(&id, now()).unwrap().unwrap().state.running == 0 {
        assert!(start.elapsed().as_secs() < 10, "실행이 시작되지 않음");
        thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(s.remove(&id, now()).unwrap());
    let new = s.add("b", HOURLY, None, now()).unwrap();
    assert_ne!(new, id);
    assert_ne!(
        s.run_lock_path(&new).unwrap(),
        s.run_lock_path(&id).unwrap()
    );
    assert_eq!(ran(h.join().unwrap()).timer, id);
    assert!(s.history().unwrap().iter().all(|e| e.timer != new));
    // 다시 열어도 이어서 센다.
    let again = Store::open(s.dir())
        .unwrap()
        .add("c", HOURLY, None, now())
        .unwrap();
    assert!(![id.as_str(), new.as_str()].contains(&again.as_str()));
}
