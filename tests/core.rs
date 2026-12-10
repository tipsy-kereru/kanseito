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
    let t = s.approve(&id, &h, now()).unwrap();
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
    let t = s.approve(&id, &old.hash(), now()).unwrap();
    assert_eq!(t.state.phase, Phase::Pending);
    assert_eq!(fire(&s, &id).unwrap(), FireResult::NoOp(Phase::Pending));
    let t = s.approve(&id, &new.hash(), now()).unwrap();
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
