//! `next_due` 가짜 시계 테스트: 시각은 전부 고정 문자열에서 만든다.

use jiff::civil::Time;
use jiff::{Timestamp, Zoned};
use seal_timer::model::TimerState;
use seal_timer::schedule::{Schedule, next_due};
use seal_timer::store::Timer;

fn z(s: &str) -> Zoned {
    s.parse().unwrap()
}

fn timer(schedule: Schedule, created: &str) -> Timer {
    Timer {
        title: "t".into(),
        schedule,
        command: None,
        state: TimerState::new(None),
        created_at: z(created).timestamp(),
        last_due: None,
        retry_at: None,
        approved_at: None,
        pin_left: None,
        notify: Default::default(),
    }
}

fn alarm(h: i8, m: i8, days: &[u8]) -> Schedule {
    Schedule::Alarm {
        time: Time::new(h, m, 0, 0).unwrap(),
        days: days.to_vec(),
    }
}

fn at(s: &str) -> Timestamp {
    z(s).timestamp()
}

#[test]
fn countdown_fires_once_then_complete() {
    let mut t = timer(
        Schedule::Countdown { secs: 600 },
        "2026-12-10T10:00[Asia/Seoul]",
    );
    let due = at("2026-12-10T10:10[Asia/Seoul]");
    assert_eq!(
        next_due(&t, &z("2026-12-10T10:00:01[Asia/Seoul]")),
        Some(due)
    );
    // 앱이 꺼져 있어 늦어도 한 번은 발화한다.
    assert_eq!(next_due(&t, &z("2026-12-10T15:00[Asia/Seoul]")), Some(due));
    t.last_due = Some(due);
    // F14: 더 발화할 회차 없음 = 완료.
    assert_eq!(next_due(&t, &z("2026-12-10T15:00[Asia/Seoul]")), None);
}

#[test]
fn interval_next_and_missed_occurrences_skipped() {
    let mut t = timer(
        Schedule::Interval { secs: 600 },
        "2026-12-10T10:00[Asia/Seoul]",
    );
    assert_eq!(
        next_due(&t, &z("2026-12-10T10:00:01[Asia/Seoul]")),
        Some(at("2026-12-10T10:10[Asia/Seoul]"))
    );
    t.last_due = Some(at("2026-12-10T10:10[Asia/Seoul]"));
    // 10:20·10:30·10:40·10:50·11:00 중 마지막 하나만(놓친 회차 건너뜀).
    let now = z("2026-12-10T11:05[Asia/Seoul]");
    let due = at("2026-12-10T11:00[Asia/Seoul]");
    assert_eq!(next_due(&t, &now), Some(due));
    t.last_due = Some(due);
    assert_eq!(next_due(&t, &now), Some(at("2026-12-10T11:10[Asia/Seoul]")));
}

#[test]
fn interval_is_absolute_across_dst() {
    // 2026-03-08 02:00 EST → 03:00 EDT. 1시간 간격은 벽시계가 아닌 3600초.
    let t = timer(
        Schedule::Interval { secs: 3600 },
        "2026-03-08T01:30[America/New_York]",
    );
    let next = next_due(&t, &z("2026-03-08T01:31[America/New_York]")).unwrap();
    assert_eq!(next.duration_since(t.created_at).as_secs(), 3600);
    assert_eq!(
        next.to_zoned(jiff::tz::TimeZone::get("America/New_York").unwrap())
            .time(),
        Time::new(3, 30, 0, 0).unwrap()
    );
}

#[test]
fn alarm_weekdays() {
    // 2026-12-07은 월요일. 월(1)·수(3) 09:00.
    let mut t = timer(alarm(9, 0, &[1, 3]), "2026-12-07T10:00[Asia/Seoul]");
    let now = z("2026-12-07T10:00:01[Asia/Seoul]");
    let wed = at("2026-12-09T09:00[Asia/Seoul]");
    assert_eq!(next_due(&t, &now), Some(wed));
    t.last_due = Some(wed);
    assert_eq!(next_due(&t, &now), Some(at("2026-12-14T09:00[Asia/Seoul]")));
}

#[test]
fn alarm_missed_days_skipped() {
    let mut t = timer(
        alarm(9, 0, &[1, 2, 3, 4, 5, 6, 7]),
        "2026-11-30T08:00[Asia/Seoul]",
    );
    t.last_due = Some(at("2026-12-01T09:00[Asia/Seoul]"));
    // 12-02..12-05 09:00이 지났다. 마지막 하나만.
    assert_eq!(
        next_due(&t, &z("2026-12-05T12:00[Asia/Seoul]")),
        Some(at("2026-12-05T09:00[Asia/Seoul]"))
    );
}

#[test]
fn alarm_without_days_is_one_shot() {
    let mut t = timer(alarm(9, 0, &[]), "2026-12-10T10:00[Asia/Seoul]");
    let due = at("2026-12-11T09:00[Asia/Seoul]");
    assert_eq!(next_due(&t, &z("2026-12-10T10:00[Asia/Seoul]")), Some(due));
    t.last_due = Some(due);
    assert_eq!(next_due(&t, &z("2026-12-11T09:00[Asia/Seoul]")), None);
}

#[test]
fn alarm_dst_gap_moves_forward() {
    // 02:30은 2026-03-08 뉴욕에 없다 → 03:30 EDT(jiff compatible).
    let t = timer(alarm(2, 30, &[]), "2026-03-07T12:00[America/New_York]");
    assert_eq!(
        next_due(&t, &z("2026-03-07T12:00[America/New_York]")),
        Some(at("2026-03-08T07:30[UTC]"))
    );
}

#[test]
fn alarm_dst_fold_takes_earlier() {
    // 01:30은 2026-11-01 뉴욕에 두 번 → 앞쪽(EDT, UTC-4).
    let t = timer(alarm(1, 30, &[]), "2026-10-31T12:00[America/New_York]");
    assert_eq!(
        next_due(&t, &z("2026-10-31T12:00[America/New_York]")),
        Some(at("2026-11-01T05:30[UTC]"))
    );
}

#[test]
fn schedule_validation() {
    assert!(Schedule::Interval { secs: 0 }.validate().is_err());
    assert!(alarm(9, 0, &[8]).validate().is_err());
    assert!(alarm(9, 0, &[7]).validate().is_ok());
}

#[test]
fn r1_04_corrupt_schedule_no_panic() {
    for (schedule, created) in [
        (Schedule::Interval { secs: 0 }, Timestamp::now()),
        (Schedule::Interval { secs: u64::MAX }, Timestamp::now()),
        (Schedule::Countdown { secs: u64::MAX }, Timestamp::now()),
        (Schedule::Countdown { secs: 0 }, Timestamp::now()),
        (Schedule::Interval { secs: 60 }, Timestamp::MAX),
        (Schedule::Countdown { secs: 60 }, Timestamp::MAX),
    ] {
        let mut t = timer(schedule, "2026-12-10T10:00[Asia/Seoul]");
        t.created_at = created;
        let _ = next_due(&t, &z("2026-12-10T10:00[Asia/Seoul]"));
        let _ = next_due(&t, &Timestamp::MAX.to_zoned(jiff::tz::TimeZone::UTC));
    }
    assert!(Schedule::Interval { secs: u64::MAX }.validate().is_err());
}
