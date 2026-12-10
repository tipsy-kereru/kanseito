//! 스케줄 계산(모델 밖). `next_due`는 순수 함수다: 같은 타이머·같은 시각이면 같은 답.
//!
//! 규약(N2): 회차 시각은 `created_at`을 기준으로 정해지고 `Timer::last_due`가 마지막으로 소비한 회차다.
//! 소비하지 않은 회차가 여러 개 지나갔으면 가장 최근 하나만 돌려주고 나머지는 건너뛴다(결정 5,
//! 놓친 회차 건너뜀: 한 번 늦게 발화하고 밀린 회차를 쌓지 않는다). `None`은 더 발화할 회차가 없음 =
//! 단발 타이머 완료(F14).

use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, Zoned};
use serde::{Deserialize, Serialize};

use crate::store::Timer;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Schedule {
    /// `created_at`에서 `secs`초 뒤 한 번.
    Countdown { secs: u64 },
    /// `created_at + k·secs` (k ≥ 1). 절대 시간 간격이라 DST와 무관.
    Interval { secs: u64 },
    /// 로컬 시각 `time`. `days`(ISO 요일 1=월..7=일)가 비면 생성 후 첫 그 시각 한 번.
    Alarm { time: Time, days: Vec<u8> },
}

impl Schedule {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Schedule::Countdown { secs } | Schedule::Interval { secs } if *secs == 0 => {
                Err("간격은 1초 이상".into())
            }
            Schedule::Alarm { days, .. } if days.iter().any(|d| !(1..=7).contains(d)) => {
                Err("요일은 1(월)..7(일)".into())
            }
            _ => Ok(()),
        }
    }
}

/// 다음에 발화할 회차. 반환값이 `now` 이하면 지금 발화할 차례다.
pub fn next_due(timer: &Timer, now: &Zoned) -> Option<Timestamp> {
    let created = timer.created_at;
    let tz = now.time_zone();
    let now = now.timestamp();
    match &timer.schedule {
        Schedule::Countdown { secs } => match timer.last_due {
            Some(_) => None,
            None => created.checked_add(secs_dur(*secs)).ok(),
        },
        Schedule::Alarm { time, days } if days.is_empty() => match timer.last_due {
            Some(_) => None,
            None => alarm_after(*time, days, tz, created),
        },
        Schedule::Interval { secs } => {
            let base = timer.last_due.unwrap_or(created);
            let k =
                |t: Timestamp| t.duration_since(created).as_nanos() / (*secs as i128 * 1e9 as i128);
            let at = |k: i128| created.checked_add(secs_dur(*secs * k as u64)).ok();
            let first = at(k(base) + 1)?;
            if first > now { Some(first) } else { at(k(now)) }
        }
        Schedule::Alarm { time, days } => {
            let base = timer.last_due.unwrap_or(created);
            let first = alarm_after(*time, days, tz, base)?;
            if first > now {
                Some(first)
            } else {
                alarm_at_or_before(*time, days, tz, now)
            }
        }
    }
}

fn secs_dur(secs: u64) -> SignedDuration {
    SignedDuration::from_secs(secs as i64)
}

fn matches(days: &[u8], d: Date) -> bool {
    days.is_empty() || days.contains(&(d.weekday().to_monday_one_offset() as u8))
}

/// 날짜 `d`의 로컬 `time`. DST 틈은 뒤로 밀리고 겹침은 앞쪽(jiff compatible).
fn occurrence(d: Date, time: Time, tz: &TimeZone) -> Option<Timestamp> {
    d.to_datetime(time)
        .to_zoned(tz.clone())
        .ok()
        .map(|z| z.timestamp())
}

/// `base`보다 뒤인 첫 회차. 8일 안에 반드시 있다(요일 하나 이상).
fn alarm_after(time: Time, days: &[u8], tz: &TimeZone, base: Timestamp) -> Option<Timestamp> {
    let mut d = base.to_zoned(tz.clone()).date().yesterday().ok()?;
    for _ in 0..9 {
        if let Some(t) = occurrence(d, time, tz).filter(|t| matches(days, d) && *t > base) {
            return Some(t);
        }
        d = d.tomorrow().ok()?;
    }
    None
}

/// `now` 이하인 마지막 회차.
fn alarm_at_or_before(time: Time, days: &[u8], tz: &TimeZone, now: Timestamp) -> Option<Timestamp> {
    let mut d = now.to_zoned(tz.clone()).date().tomorrow().ok()?;
    for _ in 0..9 {
        if let Some(t) = occurrence(d, time, tz).filter(|t| matches(days, d) && *t <= now) {
            return Some(t);
        }
        d = d.yesterday().ok()?;
    }
    None
}
