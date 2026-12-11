//! N12 끝난 타이머 재사용(`Store::reuse`, F23) 통합 테스트. 데이터 폴더는 항상 임시 폴더다.
//! 모델 전이 자체는 Lean fixture(`conformance.rs`)가, 여기서는 스케줄 가드·저장·이력·승인 해제를 본다.

use jiff::civil::Time;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, Zoned};
use seal_timer::model::{Outcome, PauseReason, Phase};
use seal_timer::runner::{FireResult, due, fire};
use seal_timer::schedule::{Schedule, finished, next_due};
use seal_timer::store::{CommandSpec, HistoryEntry, Kind, Store};
use tempfile::TempDir;

fn store() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path()).unwrap();
    (dir, s)
}

fn utc(t: Timestamp) -> Zoned {
    t.to_zoned(TimeZone::UTC)
}

fn secs(t: Timestamp, s: i64) -> Timestamp {
    t + SignedDuration::from_secs(s)
}

fn spec() -> CommandSpec {
    CommandSpec {
        command: "exit 0".into(),
        cwd: None,
        timeout_secs: 10,
    }
}

const MINUTE: Schedule = Schedule::Countdown { secs: 60 };

fn history(s: &Store) -> Vec<HistoryEntry> {
    s.history().unwrap()
}

fn count(s: &Store, kind: Kind) -> usize {
    history(s).iter().filter(|e| e.kind == kind).count()
}

#[test]
fn reuse_notify_only_rearms_from_now_and_keeps_history() {
    let (_d, s) = store();
    let t0 = Timestamp::now();
    let id = s.add("n", MINUTE, None, t0).unwrap();
    assert_eq!(due(&s, &utc(secs(t0, 60))).unwrap(), vec![id.clone()]);
    assert_eq!(fire(&s, &id).unwrap(), FireResult::Notified);
    let done = s.get(&id, t0).unwrap().unwrap();
    assert!(finished(&done, &utc(secs(t0, 61))));
    let before = history(&s);

    let at = secs(t0, 100);
    let t = s.reuse(&id, &utc(at)).unwrap();
    assert_eq!(t.state.phase, Phase::Active);
    assert_eq!(
        (t.state.command.clone(), t.state.approved.clone()),
        (None, None)
    );
    assert_eq!(
        (t.state.last, t.state.failures, t.state.running),
        (None, 0, 0)
    );
    assert_eq!((t.created_at, t.last_due, t.retry_at), (at, None, None));
    assert_eq!((t.title.as_str(), &t.schedule), ("n", &MINUTE));
    assert!(!finished(&t, &utc(at)));
    assert_eq!(next_due(&t, &utc(at)), Some(secs(at, 60)));
    assert_eq!(s.get(&id, at).unwrap().unwrap(), t, "저장됨");

    // 이력: 이전 레코드는 그대로이고 reuse 레코드 하나가 덧붙는다.
    let after = history(&s);
    assert_eq!(&after[..before.len()], &before[..]);
    assert_eq!(after.len(), before.len() + 1);
    let e = after.last().unwrap();
    assert_eq!(
        (e.kind, e.timer.as_str(), e.at),
        (Kind::Reuse, id.as_str(), at)
    );
    assert_eq!(e.command_hash, None);
    assert!(e.note.as_deref().unwrap().contains(&t0.to_string()));

    // 같은 설정으로 다시 발화한다.
    assert!(due(&s, &utc(secs(at, 59))).unwrap().is_empty());
    assert_eq!(due(&s, &utc(secs(at, 60))).unwrap(), vec![id.clone()]);
    assert_eq!(fire(&s, &id).unwrap(), FireResult::Notified);
}

#[test]
fn reuse_command_timer_returns_to_pending_and_needs_gui_approval() {
    let (_d, s) = store();
    let t0 = Timestamp::now();
    let c = spec();
    let id = s.add("c", MINUTE, Some(c.clone()), t0).unwrap();
    s.approve(&id, &c.hash(), &utc(t0)).unwrap();
    assert_eq!(due(&s, &utc(secs(t0, 60))).unwrap(), vec![id.clone()]);
    assert!(matches!(fire(&s, &id).unwrap(), FireResult::Ran(_)));
    let done = s.get(&id, t0).unwrap().unwrap();
    assert_eq!(
        (done.state.phase, done.state.last),
        (Phase::Active, Some(Outcome::Success))
    );
    assert!(done.approved_at.is_some());

    let at = secs(t0, 120);
    let t = s.reuse(&id, &utc(at)).unwrap();
    assert_eq!(t.state.phase, Phase::Pending);
    assert_eq!(t.state.approved, None, "기존 승인 해시 무효");
    assert_eq!(t.approved_at, None);
    assert_eq!(t.state.command, Some(c.hash()), "명령은 그대로");
    assert_eq!(t.command, Some(c.clone()));
    let e = history(&s).pop().unwrap();
    assert_eq!((e.kind, e.command_hash), (Kind::Reuse, Some(c.hash())));
    assert!(e.note.as_deref().unwrap().contains("무효화"));

    // GUI 승인 전: 회차가 와도 발화 대상이 아니고 직접 fire해도 실행되지 않는다.
    let runs = count(&s, Kind::Run);
    assert!(due(&s, &utc(secs(at, 600))).unwrap().is_empty());
    assert_eq!(fire(&s, &id).unwrap(), FireResult::NoOp(Phase::Pending));
    assert_eq!(count(&s, Kind::Run), runs);
    // 다른 해시(이전 승인 포함)의 승인은 효과 없음, 현재 명령 승인 후에는 원래 일정대로 실행.
    let other = CommandSpec {
        command: "exit 1".into(),
        ..c.clone()
    };
    let t = s.approve(&id, &other.hash(), &utc(secs(at, 1))).unwrap();
    assert_eq!(t.state.phase, Phase::Pending);
    let t = s.approve(&id, &c.hash(), &utc(secs(at, 1))).unwrap();
    assert_eq!(t.state.phase, Phase::Active);
    assert_eq!(due(&s, &utc(secs(at, 60))).unwrap(), vec![id.clone()]);
    assert!(matches!(fire(&s, &id).unwrap(), FireResult::Ran(_)));
    assert_eq!(count(&s, Kind::Run), runs + 1);
}

#[test]
fn reuse_refused_unless_finished() {
    let (_d, s) = store();
    let t0 = Timestamp::now();
    let c = spec();
    // 아직 회차 전인 단발, 반복 타이머(끝나지 않음), Pending, Paused, 없는 id.
    let fresh = s
        .add("fresh", Schedule::Countdown { secs: 3600 }, None, t0)
        .unwrap();
    let every = s
        .add("every", Schedule::Interval { secs: 60 }, None, t0)
        .unwrap();
    due(&s, &utc(secs(t0, 60))).unwrap();
    let pending = s.add("pending", MINUTE, Some(c.clone()), t0).unwrap();
    let paused = s.add("paused", MINUTE, None, t0).unwrap();
    s.pause(&paused, t0).unwrap();
    let snapshot = s.list(t0).unwrap();

    let early = utc(secs(t0, 30));
    assert!(s.reuse(&fresh, &early).is_err());
    let late = utc(secs(t0, 3600));
    for id in [&every, &pending, &paused] {
        let err = s.reuse(id, &late).unwrap_err().to_string();
        assert!(err.contains("끝나지 않은"), "{id}: {err}");
    }
    assert!(s.reuse("t999", &late).is_err());
    assert_eq!(
        s.list(t0).unwrap(),
        snapshot,
        "거부는 저장 상태를 바꾸지 않음"
    );
    assert_eq!(count(&s, Kind::Reuse), 0);
}

#[test]
fn reuse_refused_while_paused_after_finishing() {
    let (_d, s) = store();
    let t0 = Timestamp::now();
    let id = s.add("n", MINUTE, None, t0).unwrap();
    due(&s, &utc(secs(t0, 60))).unwrap();
    fire(&s, &id).unwrap();
    s.pause(&id, secs(t0, 70)).unwrap();
    let t = s.get(&id, t0).unwrap().unwrap();
    assert_eq!(t.state.phase, Phase::Paused(PauseReason::User));
    assert!(s.reuse(&id, &utc(secs(t0, 80))).is_err());
}

#[test]
fn reuse_after_missed_one_shot() {
    let (_d, s) = store();
    let t0 = Timestamp::now();
    let c = spec();
    // F22: Pending 동안 시각이 지나 승인 시 missed로 완료된 명령 타이머.
    let p = s.add("p", MINUTE, Some(c.clone()), t0).unwrap();
    s.approve(&p, &c.hash(), &utc(secs(t0, 120))).unwrap();
    // Paused 동안 시각이 지나 재개 시 missed로 완료된 알림 전용 타이머.
    let u = s.add("u", MINUTE, None, t0).unwrap();
    s.pause(&u, secs(t0, 10)).unwrap();
    s.resume(&u, &utc(secs(t0, 120))).unwrap();
    assert_eq!(count(&s, Kind::Missed), 2);

    let at = utc(secs(t0, 200));
    for id in [&p, &u] {
        let t = s.get(id, t0).unwrap().unwrap();
        assert!(finished(&t, &at), "{id} missed = 끝남");
        assert_eq!(t.state.last, None, "missed는 실행 결과 없음");
    }
    let tp = s.reuse(&p, &at).unwrap();
    assert_eq!((tp.state.phase, tp.state.approved), (Phase::Pending, None));
    let tu = s.reuse(&u, &at).unwrap();
    assert_eq!(tu.state.phase, Phase::Active);
    assert_eq!(next_due(&tu, &at), Some(secs(at.timestamp(), 60)));
    assert_eq!(count(&s, Kind::Reuse), 2);
    assert_eq!(count(&s, Kind::Missed), 2, "이전 이력 유지");
}

#[test]
fn reuse_one_shot_alarm_counts_from_now() {
    let (_d, s) = store();
    let created: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
    let alarm = Schedule::Alarm {
        time: Time::new(9, 0, 0, 0).unwrap(),
        days: vec![],
    };
    let id = s.add("a", alarm, None, created).unwrap();
    let nine: Timestamp = "2026-01-01T09:00:00Z".parse().unwrap();
    assert_eq!(due(&s, &utc(nine)).unwrap(), vec![id.clone()]);
    fire(&s, &id).unwrap();
    let next_day: Timestamp = "2026-01-02T10:00:00Z".parse().unwrap();
    let t = s.reuse(&id, &utc(next_day)).unwrap();
    let expect: Timestamp = "2026-01-03T09:00:00Z".parse().unwrap();
    assert_eq!(next_due(&t, &utc(next_day)), Some(expect));
}
