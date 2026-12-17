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

use crate::model::Phase;
use crate::store::Timer;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScheduleKind {
    Countdown,
    Interval,
    Alarm,
}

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

/// 간격 상한(100년). 이보다 크면 시각 연산이 넘친다.
pub const MAX_SECS: u64 = 100 * 365 * 86_400;

impl Schedule {
    pub fn kind(&self) -> ScheduleKind {
        match self {
            Schedule::Countdown { .. } => ScheduleKind::Countdown,
            Schedule::Interval { .. } => ScheduleKind::Interval,
            Schedule::Alarm { .. } => ScheduleKind::Alarm,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Schedule::Countdown { secs } | Schedule::Interval { secs }
                if !(1..=MAX_SECS).contains(secs) =>
            {
                Err(format!("간격은 1..={MAX_SECS}초"))
            }
            Schedule::Alarm { days, .. } if days.iter().any(|d| !(1..=7).contains(d)) => {
                Err("요일은 1(월)..7(일)".into())
            }
            _ => Ok(()),
        }
    }

    /// 한 번만 발화하는 스케줄(F14).
    pub fn one_shot(&self) -> bool {
        match self {
            Schedule::Countdown { .. } => true,
            Schedule::Alarm { days, .. } => days.is_empty(),
            Schedule::Interval { .. } => false,
        }
    }
}

/// 끝난 타이머: Active인 단발 타이머의 회차가 소비됨(F14 완료, F22 missed 포함). GUI `ui::model::done`과
/// 같은 판정이며 `Store::reuse`의 가드다(N12, F23).
pub fn finished(timer: &Timer, now: &Zoned) -> bool {
    timer.schedule.one_shot()
        && timer.state.phase == Phase::Active
        && next_due(timer, now).is_none()
}

/// 승인·재개로 Pending·Paused에서 Active가 될 때 부른다. 반복 타이머는 기준점을 `now`로 옮겨 즉시
/// 발화하지 않는다(F7). 단발 타이머의 회차가 이미 지났으면 그 회차를 소비(완료)하고 돌려준다(F22: missed).
pub fn rearm(timer: &mut Timer, now: &Zoned) -> Option<Timestamp> {
    if !timer.schedule.one_shot() {
        timer.last_due = Some(now.timestamp());
        return None;
    }
    let slot = next_due(timer, now).filter(|s| *s <= now.timestamp())?;
    timer.last_due = Some(slot);
    Some(slot)
}

/// 다음에 발화할 회차. 반환값이 `now` 이하면 지금 발화할 차례다. 무효 스케줄(손상 저장)은 패닉 없이 `None`.
pub fn next_due(timer: &Timer, now: &Zoned) -> Option<Timestamp> {
    let created = timer.created_at;
    let tz = now.time_zone();
    let now = now.timestamp();
    match &timer.schedule {
        Schedule::Countdown { secs } => match timer.last_due {
            Some(_) => None,
            None => created.checked_add(secs_dur(*secs)?).ok(),
        },
        Schedule::Alarm { time, days } if days.is_empty() => match timer.last_due {
            Some(_) => None,
            None => alarm_after(*time, days, tz, created),
        },
        Schedule::Interval { secs } => {
            let base = timer.last_due.unwrap_or(created);
            let p = secs_dur(*secs)?.as_secs();
            // base·now ≥ created에서 초 단위 버림 = 내림.
            let k = |t: Timestamp| t.duration_since(created).as_secs().div_euclid(p);
            let at = |k: i64| {
                created
                    .checked_add(SignedDuration::from_secs(p.checked_mul(k)?))
                    .ok()
            };
            let first = at(k(base).checked_add(1)?)?;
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

fn secs_dur(secs: u64) -> Option<SignedDuration> {
    (1..=MAX_SECS)
        .contains(&secs)
        .then(|| SignedDuration::from_secs(secs as i64))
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
pub(crate) fn alarm_after(
    time: Time,
    days: &[u8],
    tz: &TimeZone,
    base: Timestamp,
) -> Option<Timestamp> {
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
