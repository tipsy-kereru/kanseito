//! 화면 표시·폼 입력 해석(순수 함수). gpui와 무관해 단위 테스트한다.

use jiff::{Timestamp, Zoned};
use seal_timer::cli::{normalize_cwd, parse_at, parse_duration};
use seal_timer::model::{Outcome, PauseReason, Phase};
use seal_timer::schedule::{Schedule, next_due};
use seal_timer::store::{CommandSpec, MAX_TIMEOUT_SECS, Timer};

// CLI(`cli.rs`)와 같은 입력 한도.
const MAX_TITLE_CHARS: usize = 200;
const MAX_CMD_CHARS: usize = 8000;

/// 상태 GIF 이름(`seal_timer::gif::THEME_NAMES` 중 하나). F17: `last`보다 `phase` 우선.
pub fn gif_name(t: &Timer) -> &'static str {
    match t.state.phase {
        Phase::Pending => "pending",
        Phase::Running => "running",
        Phase::Retrying(_) | Phase::Paused(PauseReason::Failed) => "failed",
        Phase::Paused(PauseReason::User) => "idle",
        Phase::Active => match t.state.last {
            Some(Outcome::Success) => "success",
            Some(Outcome::Notified) => "fired",
            Some(Outcome::Failed | Outcome::TimedOut | Outcome::Lost) => "failed",
            Some(Outcome::SkippedOverlap | Outcome::SkippedRetrying) | None => "idle",
        },
    }
}

pub fn phase_ko(p: Phase) -> String {
    match p {
        Phase::Pending => "승인 대기".into(),
        Phase::Active => "활성".into(),
        Phase::Running => "실행 중".into(),
        Phase::Retrying(n) => format!("재시도 대기({n}/3)"),
        Phase::Paused(PauseReason::User) => "일시정지".into(),
        Phase::Paused(PauseReason::Failed) => "일시정지(실패)".into(),
    }
}

/// 단발 타이머 완료(F14) 표시. `missed`는 실행 결과 없이 회차가 소비된 경우(F22).
#[derive(Debug, PartialEq, Eq)]
pub enum Done {
    No,
    Completed,
    Missed,
}

fn live(p: Phase) -> bool {
    !matches!(p, Phase::Pending | Phase::Paused(_))
}

pub fn done(t: &Timer, now: &Zoned) -> Done {
    if !t.schedule.one_shot() || t.state.phase != Phase::Active || next_due(t, now).is_some() {
        return Done::No;
    }
    // shortcut: missed 이력을 읽지 않고 "회차는 소비됐는데 결과가 없음"으로 판단한다. `due`와 `fire` 사이
    // 몇 ms 동안도 missed로 보일 수 있다. 정확히 하려면 이력 kind = missed를 타이머별로 조회.
    if t.state.last.is_none() {
        Done::Missed
    } else {
        Done::Completed
    }
}

/// 목록의 "다음" 칸.
pub fn next_text(t: &Timer, now: &Zoned) -> String {
    let ts = now.timestamp();
    match t.state.phase {
        Phase::Pending => return "승인 전에는 실행되지 않음".into(),
        Phase::Paused(_) => return "일시정지 중".into(),
        Phase::Retrying(_) => {
            if let Some(r) = t.retry_at {
                return format!("재시도까지 {}", left(r, ts));
            }
        }
        _ => {}
    }
    match done(t, now) {
        Done::Completed => return "완료".into(),
        Done::Missed => return "완료(missed: 실행 없이 지나감)".into(),
        Done::No => {}
    }
    match next_due(t, now).filter(|_| live(t.state.phase)) {
        Some(n) => format!("다음 발화까지 {} ({})", left(n, ts), local(n, now)),
        None => "다음 회차 없음".into(),
    }
}

fn left(at: Timestamp, now: Timestamp) -> String {
    let s = at.duration_since(now).as_secs().max(0) as u64;
    fmt_secs(s).unwrap_or_else(|| "곧".into())
}

pub fn fmt_secs(mut s: u64) -> Option<String> {
    let mut out = String::new();
    for (unit, n) in [("일", 86_400), ("시간", 3600), ("분", 60), ("초", 1)] {
        if s >= n {
            out += &format!("{}{unit} ", s / n);
            s %= n;
        }
    }
    (!out.is_empty()).then(|| out.trim_end().to_string())
}

pub fn local(ts: Timestamp, now: &Zoned) -> String {
    ts.to_zoned(now.time_zone().clone())
        .strftime("%m-%d %H:%M:%S")
        .to_string()
}

pub const DAY_NAMES: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];

pub fn describe(s: &Schedule) -> String {
    match s {
        Schedule::Countdown { secs } => format!("{} 후 1회", fmt_secs(*secs).unwrap_or_default()),
        Schedule::Interval { secs } => format!("매 {}", fmt_secs(*secs).unwrap_or_default()),
        Schedule::Alarm { time, days } if days.is_empty() => {
            format!("{} 알람 1회", time.strftime("%H:%M"))
        }
        Schedule::Alarm { time, days } => {
            let d: String = days
                .iter()
                .filter_map(|d| DAY_NAMES.get(usize::from(*d).wrapping_sub(1)))
                .copied()
                .collect();
            format!("{} 알람 ({d})", time.strftime("%H:%M"))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Countdown,
    Interval,
    Alarm,
}

/// 추가 폼 입력(문자열 그대로).
pub struct AddInput<'a> {
    pub title: &'a str,
    pub kind: Kind,
    /// countdown·interval이면 기간(`5m`), alarm이면 `HH:MM`.
    pub when: &'a str,
    /// ISO 요일(1=월..7=일). alarm만.
    pub days: Vec<u8>,
    pub command: &'a str,
    pub cwd: &'a str,
    pub timeout: &'a str,
}

/// CLI `add`와 같은 검증. 명령이 비어 있으면 알림 전용.
pub fn build_add(i: &AddInput) -> Result<(String, Schedule, Option<CommandSpec>), String> {
    let title = i.title.trim().to_string();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("제목은 1..={MAX_TITLE_CHARS}자"));
    }
    if title.chars().any(char::is_control) {
        return Err("제목에 제어 문자를 쓸 수 없음".into());
    }
    let (schedule, period) = match i.kind {
        Kind::Countdown => {
            let s = parse_duration(i.when).map_err(|e| format!("시간: {e}"))?;
            (Schedule::Countdown { secs: s }, s)
        }
        Kind::Interval => {
            let s = parse_duration(i.when).map_err(|e| format!("간격: {e}"))?;
            (Schedule::Interval { secs: s }, s)
        }
        Kind::Alarm => {
            let time = parse_at(i.when).map_err(|e| format!("시각: {e}"))?;
            let mut days = i.days.clone();
            days.sort_unstable();
            days.dedup();
            (Schedule::Alarm { time, days }, u64::from(MAX_TIMEOUT_SECS))
        }
    };
    let spec = if i.command.trim().is_empty() {
        if !i.cwd.trim().is_empty() || !i.timeout.trim().is_empty() {
            return Err("작업 폴더·타임아웃은 명령이 있을 때만".into());
        }
        None
    } else {
        Some(build_spec(i.command, i.cwd, i.timeout, period)?)
    };
    Ok((title, schedule, spec))
}

/// 명령·cwd·타임아웃. 타임아웃이 비면 `period`(최대 10분). 빈 명령은 오류(F11: 편집으로 명령을 지울 수 없음).
pub fn build_spec(
    command: &str,
    cwd: &str,
    timeout: &str,
    period: u64,
) -> Result<CommandSpec, String> {
    if command.trim().is_empty() {
        return Err(
            "명령을 비울 수 없음. 알림 전용으로 바꾸려면 삭제 후 다시 추가하세요(F11)".into(),
        );
    }
    if command.chars().count() > MAX_CMD_CHARS {
        return Err(format!("명령은 1..={MAX_CMD_CHARS}자"));
    }
    let timeout = match timeout.trim() {
        "" => period.min(MAX_TIMEOUT_SECS.into()),
        t => parse_duration(t).map_err(|e| format!("타임아웃: {e}"))?,
    };
    if !(1..=u64::from(MAX_TIMEOUT_SECS)).contains(&timeout) {
        return Err(format!("타임아웃은 1..={MAX_TIMEOUT_SECS}초"));
    }
    let cwd = match cwd.trim() {
        "" => None,
        c => Some(normalize_cwd(c).map_err(|e| format!("작업 폴더: {e}"))?),
    };
    Ok(CommandSpec {
        command: command.to_string(),
        cwd,
        timeout_secs: timeout as u32,
    })
}

/// 편집 폼 기본 타임아웃 계산용 주기.
pub fn period(s: &Schedule) -> u64 {
    match s {
        Schedule::Countdown { secs } | Schedule::Interval { secs } => *secs,
        Schedule::Alarm { .. } => MAX_TIMEOUT_SECS.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::SignedDuration;
    use seal_timer::model::TimerState;

    fn timer(schedule: Schedule, cmd: bool) -> Timer {
        let spec = cmd.then(|| CommandSpec {
            command: "echo hi".into(),
            cwd: None,
            timeout_secs: 5,
        });
        Timer {
            title: "t".into(),
            schedule,
            state: TimerState::new(spec.as_ref().map(CommandSpec::hash)),
            command: spec,
            created_at: Timestamp::now(),
            last_due: None,
            retry_at: None,
            approved_at: None,
        }
    }

    #[test]
    fn gif_prefers_phase_over_last() {
        let mut t = timer(Schedule::Interval { secs: 60 }, true);
        assert_eq!(gif_name(&t), "pending");
        // F17: 편집 후 고아 프로세스의 success가 `last`에 있어도 Pending이면 pending.
        t.state.last = Some(Outcome::Success);
        assert_eq!(gif_name(&t), "pending");
        t.state.phase = Phase::Active;
        assert_eq!(gif_name(&t), "success");
        t.state.phase = Phase::Running;
        assert_eq!(gif_name(&t), "running");
        t.state.phase = Phase::Paused(PauseReason::Failed);
        assert_eq!(gif_name(&t), "failed");
        t.state.phase = Phase::Paused(PauseReason::User);
        assert_eq!(gif_name(&t), "idle");
        t.state.phase = Phase::Active;
        t.state.last = Some(Outcome::Notified);
        assert_eq!(gif_name(&t), "fired");
        t.state.last = None;
        assert_eq!(gif_name(&t), "idle");
    }

    #[test]
    fn one_shot_done_and_missed() {
        let now = Zoned::now();
        let mut t = timer(Schedule::Countdown { secs: 5 }, false);
        assert_eq!(done(&t, &now), Done::No);
        t.last_due = Some(Timestamp::now());
        assert_eq!(done(&t, &now), Done::Missed);
        t.state.last = Some(Outcome::Notified);
        assert_eq!(done(&t, &now), Done::Completed);
        assert_eq!(next_text(&t, &now), "완료");
        let i = timer(Schedule::Interval { secs: 5 }, false);
        assert_eq!(done(&i, &now), Done::No);
    }

    #[test]
    fn next_text_counts_down() {
        let now = Zoned::now();
        let mut t = timer(Schedule::Countdown { secs: 90 }, false);
        t.created_at = now.timestamp() - SignedDuration::from_secs(5);
        assert!(next_text(&t, &now).starts_with("다음 발화까지 1분 25초"));
        let p = timer(Schedule::Countdown { secs: 90 }, true);
        assert_eq!(next_text(&p, &now), "승인 전에는 실행되지 않음");
    }

    fn add<'a>(kind: Kind, when: &'a str, command: &'a str, timeout: &'a str) -> AddInput<'a> {
        AddInput {
            title: "제목",
            kind,
            when,
            days: vec![3, 1, 1],
            command,
            cwd: "",
            timeout,
        }
    }

    #[test]
    fn build_add_matches_cli_rules() {
        let (_, s, c) = build_add(&add(Kind::Interval, "1m", "echo hi", "")).unwrap();
        assert_eq!(s, Schedule::Interval { secs: 60 });
        assert_eq!(c.unwrap().timeout_secs, 60, "기본 타임아웃 = 주기");
        let (_, s, c) = build_add(&add(Kind::Alarm, "07:30", "", "")).unwrap();
        assert!(c.is_none());
        assert!(matches!(s, Schedule::Alarm { days, .. } if days == vec![1, 3]));
        let (_, _, c) = build_add(&add(Kind::Countdown, "2h", "x", "")).unwrap();
        assert_eq!(c.unwrap().timeout_secs, 600, "타임아웃 최대 10분");
        assert!(build_add(&add(Kind::Countdown, "0s", "", "")).is_err());
        assert!(build_add(&add(Kind::Countdown, "5m", "", "30s")).is_err());
        assert!(build_add(&add(Kind::Countdown, "5m", "x", "11m")).is_err());
        assert!(build_add(&add(Kind::Alarm, "25:00", "", "")).is_err());
        let mut bad = add(Kind::Countdown, "5m", "", "");
        bad.title = "  ";
        assert!(build_add(&bad).is_err());
    }

    #[test]
    fn edit_cannot_clear_command() {
        let e = build_spec("  ", "", "", 60).unwrap_err();
        assert!(e.contains("F11"), "{e}");
        assert!(build_spec("echo", "Z:/없는/폴더", "", 60).is_err());
    }
}
