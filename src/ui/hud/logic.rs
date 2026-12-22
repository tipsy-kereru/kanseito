//! HUD 표시 규칙(순수 함수). 시안 `window.fmtRem`·`segH`·`meterBand`·`chevronOnce`·`mainSetup`과 같은 값을 낸다.

use crate::ui::hud::i18n as tr;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use jiff::{SignedDuration, Timestamp, Zoned};
use kanseito::mode::Mode;
use kanseito::model::{Hash, MAX_RETRIES, Outcome, PauseReason, Phase};
use kanseito::schedule::{Schedule, ScheduleKind, next_due};
use kanseito::scheduler::{self, Notice, NoticeKind};
use kanseito::settings::{
    AlertScreen, AlertTone, CloseAction, KindNotify, NotifyMethod, NotifyOverride, Settings, Volume,
};
use kanseito::store::{CommandSpec, HistoryEntry, Kind as HistoryKind, Timer, Timers};

use super::super::model::{self, Done};
use super::super::sound::SoundCue;
use super::theme::opacity;

/// 남은 시간 표기 단위(UC-14) 및 실행 중 경과(UC-08).
#[cfg(test)]
pub const UNIT_MS: &str = "분 · 초";
#[cfg(test)]
pub const UNIT_HM: &str = "시간 · 분";
#[cfg(test)]
pub const UNIT_ELAPSED: &str = "경과";
/// UC-14: 5:00 경계 비움 길이(ms).
pub const BLANK_5M_MS: u64 = 100;
/// #8: 5분 이하 상세 HUD 고빈도 밀리초 틱 간격(약 30Hz).
pub const MS_TICK_MS: u64 = 33;
/// UC-13: 이 폭 미만이면 상세가 선택 행 안으로 접힌다(px).
pub const COMPACT_WIDTH: f32 = 1060.0;
/// #10 / UC-12b·13: 이 폭 미만이면 헤더 개수 문구를 숨기고 설정·종료를 36px 아이콘 버튼으로 축소.
pub const COMPACT_HEADER_WIDTH: f32 = 640.0;

/// #9 창 활성 갱신 게이트(순수 함수): 포커스 상실(`!is_window_active`)은 무시하고
/// 오직 숨김(트레이/`!IsWindowVisible`)·최소화(`IsIconic`)일 때만 정지한다.
pub fn window_live_gate(hidden_start: bool, os_visible: bool, os_minimized: bool) -> bool {
    !hidden_start && os_visible && !os_minimized
}

/// UC-14 / #8: 5분(300초) 이하면 `MM:SS`(두 자리 분, 1초 단위), 넘으면 시:분(분 올림: 5:01–6:00 → 0:06).
pub fn fmt_rem(secs: u64) -> (String, &'static str) {
    if secs <= 300 {
        return (format!("{:02}:{:02}", secs / 60, secs % 60), tr::ms());
    }
    let m = secs.div_ceil(60);
    (format!("{}:{:02}", m / 60, m % 60), tr::hm())
}

/// #8: 밀리초 단위 남은 시간 포맷.
/// - `rem_ms <= 300_000`(5분 이하): `MM:SS`(초 내림) + `Some(ms)`(0..=999), 단위 `분 · 초`.
/// - `rem_ms > 300_000`: 시:분(분 올림) + `None`, 단위 `시간 · 분`.
pub fn fmt_rem_ms(rem_ms: u64) -> (String, Option<u32>, &'static str) {
    if rem_ms <= 300_000 {
        let secs = rem_ms / 1000;
        let ms = (rem_ms % 1000) as u32;
        return (
            format!("{:02}:{:02}", secs / 60, secs % 60),
            Some(ms),
            tr::ms(),
        );
    }
    let m = rem_ms.div_ceil(60_000);
    (format!("{}:{:02}", m / 60, m % 60), None, tr::hm())
}

/// 상세 7세그 높이: 숫자 3자리 이하 68, 4자리 56(10시간 이상), 5자리 이상 48(주간 알람 최대 167:59).
pub fn seg_h(v: &str) -> f32 {
    match v.chars().filter(char::is_ascii_digit).count() {
        0..=3 => 68.0,
        4 => 56.0,
        _ => 48.0,
    }
}

/// 1분 이하 빨강 기준(초).
pub const HOT_SECS: u64 = 60;

/// UC-15: 다음 발화까지 60초 이하면 hot. 재시도 대기는 발화가 아니므로 제외, 승인 대기·일시정지는
/// 다음 발화가 없으므로 제외. `secs_to_fire`는 다음 발화까지 남은 초(없으면 `None`).
pub fn is_hot(phase: Phase, secs_to_fire: Option<u64>) -> bool {
    matches!(phase, Phase::Active | Phase::Running) && secs_to_fire.is_some_and(|s| s <= HOT_SECS)
}

/// 진행 막대 한 칸의 색 구간(초반 40% calm, 중반 20% mid, 후반 20% near, 마지막 20% danger).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    Calm,
    Mid,
    Near,
    Danger,
}

/// `i`번째(0부터) 막대의 구간. 시안 `meterBand(i, n)`과 같은 경계(`i >= n*.8` …)를 정수로 계산.
pub fn meter_band(i: usize, n: usize) -> Band {
    let (i5, n) = (i * 5, n);
    if i5 >= n * 4 {
        Band::Danger
    } else if i5 >= n * 3 {
        Band::Near
    } else if i5 >= n * 2 {
        Band::Mid
    } else {
        Band::Calm
    }
}

/// 켜진 막대 수: `max(1, round(n * (1 - remain/period)))`. `period == 0`이면 전부.
pub fn meter_lit(n: usize, remain_secs: u64, period_secs: u64) -> usize {
    if n == 0 {
        return 0;
    }
    if period_secs == 0 {
        return n;
    }
    let done = 1.0 - (remain_secs.min(period_secs) as f64 / period_secs as f64);
    ((n as f64 * done).round() as usize).clamp(1, n)
}

/// 폭에 들어가는 막대 수(막대 4px + 간격 3px): `floor((폭 + 3) / 7)`.
pub fn meter_count(width: f32) -> usize {
    ((width + 3.0) / 7.0).floor().max(0.0) as usize
}

/// 쉐브론 한 단계 길이와 행 간격(ms).
pub const CHEVRON_STEP_MS: u64 = 100;

/// 쉐브론 단계: 0 꺼짐, 1 노치, 2 어두운 판, 3 점등.
/// `row`는 점등 순서(아래→위로 0, 1, …), `tick`은 시작 후 100ms 박자 수.
/// 행 k는 tick k+1에 노치, k+2에 판, k+3에 점등. `cap`(놓침 2)에서 멈춘다.
pub fn chevron_stage(row: usize, tick: u64, cap: u8) -> u8 {
    let s = tick.saturating_sub(row as u64).min(3) as u8;
    s.min(cap)
}

/// `rows`행이 모두 최종 단계가 되는 박자 수(마지막 행 = rows-1+3). 그 뒤 타이머를 해제한다.
pub fn chevron_ticks(rows: usize) -> u64 {
    if rows == 0 { 0 } else { rows as u64 + 2 }
}

/// hot 전환 깜빡임(상세 HUD만, 1회): 0–200ms 켜짐, 200–400ms 꺼짐, 400ms부터 켜짐 유지.
pub const HOT_FLASH_MS: u64 = 200;

/// hot 전환 뒤 `elapsed_ms`에 빨강이 보이는지. `animate`가 거짓(처음부터 1분 이하, 감속 모션)이면 항상 켜짐.
pub fn hot_flash_on(elapsed_ms: u64, animate: bool) -> bool {
    !animate || !(HOT_FLASH_MS..2 * HOT_FLASH_MS).contains(&elapsed_ms)
}

/// 깜빡임 타이머를 해제해도 되는 시각(ms).
pub const HOT_FLASH_END_MS: u64 = 2 * HOT_FLASH_MS;

/// UC-14 / N12B-R1-7: 5:00(300_000ms) 경계를 위에서 아래로 넘었는지(100ms 비움 계기).
/// `fmt_rem_ms`·`TimerDisplay::needs_1s`·`desired_tick_mode`와 단일 경계(`> 300_000` vs `<= 300_000`)로 통일.
pub fn crossed_five_min(prev_ms: Option<u64>, cur_ms: Option<u64>) -> bool {
    matches!((prev_ms, cur_ms), (Some(p), Some(c)) if p > 300_000 && c <= 300_000)
}

/// 진행 막대 기준 주기(초). 카운트다운·반복은 설정 초, 알람은 이전 회차(또는 생성 시각)부터 다음 회차 간격.
pub fn period_secs(t: &Timer, now: &Zoned) -> u64 {
    match &t.schedule {
        Schedule::Countdown { secs } | Schedule::Interval { secs } => *secs,
        Schedule::Alarm { days, .. } => {
            if let Some(next) = next_due(t, now) {
                let base = if days.is_empty() {
                    t.created_at
                } else {
                    t.last_due.unwrap_or(t.created_at)
                };
                let span = next.duration_since(base).as_secs();
                if span > 0 {
                    (span as u64).min(7 * 86_400)
                } else {
                    86_400
                }
            } else {
                86_400
            }
        }
    }
}

/// 진행 막대 눈금(Spec·GPUI: 주기와 관계없이 0 · 50% · DUE(80%) · 100%, 라벨은 주기 단위).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScaleTicks {
    pub mid: String,
    pub full: String,
    pub unit: &'static str,
}

fn fmt_tick_num(v: f64) -> String {
    let r = v.round();
    if (v - r).abs() < 1e-6 {
        format!("{}", r as u64)
    } else {
        format!("{v:.1}")
    }
}

pub fn scale_ticks(period: u64) -> ScaleTicks {
    if period == 0 {
        return ScaleTicks {
            mid: "50%".into(),
            full: "100%".into(),
            unit: "",
        };
    }
    let (div, unit) = if period < 120 {
        (1.0, tr::second())
    } else if period < 7_200 {
        (60.0, tr::minute())
    } else if period < 172_800 {
        (3_600.0, tr::hour())
    } else {
        (86_400.0, tr::day())
    };
    let full = period as f64 / div;
    ScaleTicks {
        mid: fmt_tick_num(full / 2.0),
        full: fmt_tick_num(full),
        unit,
    }
}

/// 상세 블록 상단 코드(`T1·10MIN`, `T3·07:30`).
pub fn sched_code(id: &str, s: &Schedule) -> String {
    let up = id.to_ascii_uppercase();
    let tail = match s {
        Schedule::Countdown { secs } | Schedule::Interval { secs } => {
            if *secs >= 86_400 && secs.is_multiple_of(86_400) {
                format!("{}DAY", secs / 86_400)
            } else if *secs >= 3_600 && secs.is_multiple_of(3_600) {
                format!("{}HR", secs / 3_600)
            } else if *secs >= 60 && secs.is_multiple_of(60) {
                format!("{}MIN", secs / 60)
            } else {
                format!("{secs}SEC")
            }
        }
        Schedule::Alarm { time, .. } => time.strftime("%H:%M").to_string(),
    };
    format!("{up}·{tail}")
}

/// 상세 블록 영문 부제.
pub fn kind_en(t: &Timer) -> &'static str {
    match (&t.schedule, t.command.is_some()) {
        (Schedule::Interval { .. }, true) => "INTERVAL · COMMAND",
        (Schedule::Interval { .. }, false) => "INTERVAL · NOTIFY",
        (Schedule::Countdown { .. }, true) => "COUNTDOWN · COMMAND",
        (Schedule::Countdown { .. }, false) => "COUNTDOWN · NOTIFY",
        (Schedule::Alarm { .. }, true) => "ALARM · COMMAND",
        (Schedule::Alarm { .. }, false) => "ALARM · NOTIFY",
    }
}

pub fn period_pair(s: &Schedule) -> (String, &'static str, String) {
    match s {
        Schedule::Interval { secs } => {
            let (n, unit, caption) = if secs.is_multiple_of(86400) {
                (secs / 86400, "DAY", "EVERY DAY")
            } else if secs.is_multiple_of(3600) {
                (secs / 3600, "HR", "EVERY HR")
            } else if secs.is_multiple_of(60) {
                (secs / 60, "MIN", "EVERY MIN")
            } else {
                (*secs, "SEC", "EVERY SEC")
            };
            (tr::period(n, unit), caption, n.to_string())
        }
        Schedule::Countdown { secs } => {
            let (n, unit) = if secs.is_multiple_of(3600) {
                (secs / 3600, "HOURS")
            } else if secs.is_multiple_of(60) {
                (secs / 60, "MINUTES")
            } else {
                (*secs, "SECONDS")
            };
            (
                tr::duration(
                    n,
                    if n == 1 {
                        unit.trim_end_matches('S')
                    } else {
                        unit
                    },
                ),
                unit,
                n.to_string(),
            )
        }
        Schedule::Alarm { time, .. } => (
            tr::alarm_time().into(),
            "ALARM",
            time.strftime("%H:%M").to_string(),
        ),
    }
}

/// 재시도 대기 중 남은 재시도 여유 칸(UC-08: `Retrying(2)` → 남은 1칸).
pub fn retries_left(phase: Phase) -> Option<usize> {
    match phase {
        Phase::Retrying(n) => Some(MAX_RETRIES.saturating_sub(n) as usize),
        _ => None,
    }
}

/// 완료 보드(UC-12) 한 항목의 짧은 일정 라벨(`12:00`, `10분 후`).
pub fn finished_when(s: &Schedule) -> String {
    match s {
        Schedule::Alarm { time, .. } => time.strftime("%H:%M").to_string(),
        Schedule::Countdown { secs } => tr::in_duration(model::fmt_secs(*secs).unwrap_or_default()),
        Schedule::Interval { secs } => tr::every(model::fmt_secs(*secs).unwrap_or_default()),
    }
}

/// 행·상세가 함께 쓰는 현재 시각 기준 타이머 표시 요약(순수 계산).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerDisplay {
    pub rem: Option<String>,
    /// #8: 5분 이하 상세 HUD 밀리초 표시용 남은 ms(5분 초과·대기·정지·완료·실행 중에는 `None` 또는 >300_000).
    pub rem_ms: Option<u64>,
    pub unit: &'static str,
    pub secs_to_fire: Option<u64>,
    pub hot: bool,
    /// 1초 단위 갱신이 필요한지(5분 이하 카운트다운·재시도, 실행 중 경과).
    pub needs_1s: bool,
    pub next_hms: String,
    pub sub_line: String,
    /// 상세 상태 탭 인덱스: 0 대기, 1 활성, 2 정지, 3 완료.
    pub status_tab: usize,
    pub done: Done,
}

impl TimerDisplay {
    /// #8: 선택 상세 HUD(또는 접힌 상세)에서 33ms 밀리초 틱을 돌려야 하는지.
    /// `reduce_motion`이 켜져 있으면 `.mmm`을 숨기고 1초 정적 갱신만 쓴다.
    pub fn wants_ms(&self, reduce_motion: bool) -> bool {
        !reduce_motion && self.rem_ms.is_some_and(|ms| ms <= 300_000)
    }

    /// 화면에 그려지는 텍스트·상태가 동일한지 비교한다(`secs_to_fire`/`rem_ms` 미세 변화는 제외, N10b-R1-3).
    pub fn visually_eq(&self, other: &Self) -> bool {
        self.rem == other.rem
            && self.unit == other.unit
            && self.hot == other.hot
            && self.needs_1s == other.needs_1s
            && self.next_hms == other.next_hms
            && self.sub_line == other.sub_line
            && self.status_tab == other.status_tab
            && self.done == other.done
    }
}

pub fn timer_display(id: &str, t: &Timer, now: &Zoned) -> TimerDisplay {
    let ts = now.timestamp();
    let tz = now.time_zone();
    let d = model::done(t, now);
    let sched = model::describe(&t.schedule);
    let fmt_hms = |at: jiff::Timestamp| at.to_zoned(tz.clone()).strftime("%H:%M:%S").to_string();

    let status_tab = if d != Done::No {
        3
    } else {
        match t.state.phase {
            Phase::Pending => 0,
            Phase::Active | Phase::Running | Phase::Retrying(_) => 1,
            Phase::Paused(_) => 2,
        }
    };

    if d != Done::No {
        let next = match d {
            Done::Completed => tr::done(),
            Done::Missed => tr::missed_explain(),
            Done::No => "",
        };
        return TimerDisplay {
            rem: None,
            rem_ms: None,
            unit: "",
            secs_to_fire: None,
            hot: false,
            needs_1s: false,
            next_hms: "--:--:--".into(),
            sub_line: format!("{id} · {sched} · {next}"),
            status_tab,
            done: d,
        };
    }

    match t.state.phase {
        Phase::Pending | Phase::Paused(_) => TimerDisplay {
            rem: Some("--:--".into()),
            rem_ms: None,
            unit: "",
            secs_to_fire: None,
            hot: false,
            needs_1s: false,
            next_hms: "--:--:--".into(),
            sub_line: format!("{id} · {sched} · {}", model::next_text(t, now)),
            status_tab,
            done: Done::No,
        },
        Phase::Retrying(_) => {
            let (rem, rem_ms, unit, next_hms) = match t.retry_at {
                Some(r) => {
                    let ms = r.duration_since(ts).as_millis().max(0) as u64;
                    let (v, _, u) = fmt_rem_ms(ms);
                    (Some(v), Some(ms), u, fmt_hms(r))
                }
                None => (Some("--:--".into()), None, "", "--:--:--".into()),
            };
            TimerDisplay {
                rem,
                rem_ms,
                unit,
                secs_to_fire: None,
                hot: false,
                needs_1s: rem_ms.is_some_and(|ms| ms <= 300_000),
                next_hms,
                sub_line: format!("{id} · {sched} · {}", model::next_text(t, now)),
                status_tab,
                done: Done::No,
            }
        }
        Phase::Running => {
            let next_ts = next_due(t, now);
            let secs_to_fire = next_ts.map(|n| n.duration_since(ts).as_secs().max(0) as u64);
            let elapsed = t
                .last_due
                .map(|s| ts.duration_since(s).as_secs().max(0) as u64)
                .unwrap_or(0);
            let (v, _) = fmt_rem(elapsed);
            let hot = is_hot(Phase::Running, secs_to_fire);
            let next_hms = next_ts.map(fmt_hms).unwrap_or_else(|| "--:--:--".into());
            TimerDisplay {
                rem: Some(v),
                rem_ms: None,
                unit: tr::elapsed(),
                secs_to_fire,
                hot,
                needs_1s: true,
                next_hms,
                sub_line: format!("{id} · {sched} · {}", tr::running_for(elapsed)),
                status_tab,
                done: Done::No,
            }
        }
        Phase::Active => match next_due(t, now).filter(|_| !t.pin_held()) {
            Some(n) => {
                let ms = n.duration_since(ts).as_millis().max(0) as u64;
                let s = ms / 1000;
                let (v, _, u) = fmt_rem_ms(ms);
                let hot = is_hot(Phase::Active, Some(s));
                // N10b-R1-3: 5분 초과는 1분 단위(분 올림)로 표기해 0.5초 폴링마다 행이 매 초 재렌더되지 않게 한다.
                let next_part = if ms > 300_000 {
                    let mins = ms.div_ceil(60_000);
                    let dur = model::fmt_secs(mins * 60).unwrap_or_else(|| tr::soon().into());
                    tr::next(dur, model::local(n, now))
                } else {
                    model::next_text(t, now)
                };
                TimerDisplay {
                    rem: Some(v),
                    rem_ms: Some(ms),
                    unit: u,
                    secs_to_fire: Some(s),
                    hot,
                    needs_1s: ms <= 300_000,
                    next_hms: fmt_hms(n),
                    sub_line: if t.pin_left == Some(1) && !t.schedule.one_shot() {
                        format!("{id} · {} · {next_part}", tr::pin_last())
                    } else {
                        format!("{id} · {sched} · {next_part}")
                    },
                    status_tab,
                    done: Done::No,
                }
            }
            None => TimerDisplay {
                rem: Some("--:--".into()),
                rem_ms: None,
                unit: "",
                secs_to_fire: None,
                hot: false,
                needs_1s: false,
                next_hms: "--:--:--".into(),
                sub_line: format!(
                    "{id} · {sched} · {}",
                    if t.pin_held() {
                        tr::pin_refill()
                    } else {
                        tr::no_next()
                    }
                ),
                status_tab,
                done: Done::No,
            },
        },
    }
}

/// 이력 한 건의 칩 색 분류(UC-09).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipTone {
    Done,
    Danger,
    Amber,
    AmberHollow,
    Ink,
}

pub fn history_chip(e: &HistoryEntry) -> (&'static str, ChipTone) {
    match (e.kind, e.outcome) {
        (_, Some(Outcome::Success)) => (tr::success(), ChipTone::Done),
        (_, Some(Outcome::Notified)) => (tr::fired(), ChipTone::Done),
        (_, Some(Outcome::Failed)) => (tr::failed(), ChipTone::Danger),
        (_, Some(Outcome::TimedOut)) => (tr::timeout(), ChipTone::Danger),
        (_, Some(Outcome::Lost)) => (tr::lost(), ChipTone::Danger),
        (_, Some(Outcome::SkippedOverlap)) => (tr::skip_overlap(), ChipTone::Amber),
        (_, Some(Outcome::SkippedRetrying)) => (tr::skip_retry(), ChipTone::Amber),
        (HistoryKind::Missed, _) => (tr::missed(), ChipTone::AmberHollow),
        (HistoryKind::Demote, _) => (tr::demoted(), ChipTone::Danger),
        (HistoryKind::Recover, _) => (tr::recover(), ChipTone::Danger),
        (HistoryKind::Fire, None) => (tr::fired(), ChipTone::Ink),
        (HistoryKind::Run, None) => (tr::run(), ChipTone::Ink),
        (HistoryKind::Reuse, _) => (tr::reuse(), ChipTone::Ink),
    }
}

/// 이력 한 건의 부가 메타(`exit 0 · 42ms`).
pub fn history_meta(e: &HistoryEntry) -> String {
    let mut parts = Vec::new();
    if let Some(c) = e.exit_code {
        parts.push(format!("exit {c}"));
    }
    if let Some(ms) = e.duration_ms {
        parts.push(format!("{ms}ms"));
    }
    parts.join(" · ")
}

/// `model::visible` 변환 결과와 숨은 문자(`\u{XXXX}`) 치환 구간의 UTF-8 바이트 범위를 함께 돌려준다.
/// `StyledText::with_highlights`가 대량 div나 가로 넘침 없이 숨은 문자를 강조할 수 있게 한다(N10b-R1-1).
pub fn visible_with_hidden_ranges(s: &str) -> (String, Vec<Range<usize>>) {
    let mut out = String::with_capacity(s.len());
    let mut ranges = Vec::new();
    for c in s.chars() {
        let vis = model::visible(&c.to_string());
        if vis.len() > c.len_utf8() && vis.starts_with("\\u{") {
            let start = out.len();
            out.push_str(&vis);
            ranges.push(start..out.len());
        } else {
            out.push(c);
        }
    }
    (out, ranges)
}

/// N10b-R1-2: 폴링 시 와이드 완료 보드로 자동 진입할지 판정(순수 함수).
/// 사용자가 Esc/닫기로 닫은 타이머는 다시 열지 않고, 새로 완료 전이됐을 때만 자동 진입한다.
pub fn should_auto_open_finished(
    selected: Option<&str>,
    cur_done: Done,
    prev_done: Done,
    dismissed: Option<&str>,
    compact: bool,
) -> bool {
    let Some(id) = selected else {
        return false;
    };
    !compact && cur_done != Done::No && prev_done == Done::No && dismissed != Some(id)
}

// ───── N10c 대화상자·팝업 순수 함수 ─────

/// UC-05: SHA-256 64자 전문을 16자×2 + 줄바꿈 + 16자×2로 보기 좋게 줄바꿈한다(절단 없음).
pub fn format_sha256_display(hash: &Hash) -> String {
    let h = hash.0.as_str();
    if h.len() == 64 && h.is_ascii() {
        format!(
            "{} {}\n{} {}",
            &h[0..16],
            &h[16..32],
            &h[32..48],
            &h[48..64]
        )
    } else {
        h.to_string()
    }
}

/// UC-05(F12): 승인 대화상자를 연 시점의 명령 스냅샷.
/// 화면에 표시하는 64자 SHA-256과 `approve_now`에 넘기는 `Hash`가 반드시 같은 원천에서 나오도록 묶는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApproveSnapshot {
    pub hash: Hash,
    pub hash_display: String,
}

impl ApproveSnapshot {
    pub fn from_spec(spec: &CommandSpec) -> Self {
        let hash = spec.hash();
        let hash_display = format_sha256_display(&hash);
        ApproveSnapshot { hash, hash_display }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormErrorField {
    Title,
    Message,
    When,
    Command,
    Cwd,
    Timeout,
    NeedsCommand,
    General,
}

#[derive(Debug)]
pub struct FormError(pub FormErrorField, pub String);

impl FormError {
    pub fn store(e: impl std::fmt::Display) -> Self {
        Self(FormErrorField::General, tr::diagnostic(e))
    }
}

// ───── N12c 발화 알림 라우팅·상단 배너·테두리 글로우·개별 오버라이드 순수 규칙 ─────

/// 발화·실패·놓침 알림 하나에 대해 실제로 실행할 알림 채널 조합.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifyDispatch {
    /// 발화·실패의 알림음과 유효한 소리 설정. 놓침은 무음이다.
    pub sound_event: Option<(SoundCue, bool)>,
    pub volume: Volume,
    pub red: bool,
    pub banner: bool,
    pub edge_glow: bool,
    pub os_toast: bool,
    pub app_popup: bool,
}

impl NotifyDispatch {
    pub fn code102(self) -> bool {
        self.red && matches!(self.sound_event, Some((SoundCue::Code102, _)))
    }

    pub fn loop_sound(self) -> Option<(SoundCue, Volume)> {
        (self.code102() && self.app_popup && matches!(self.sound_event, Some((_, true))))
            .then_some((SoundCue::Code102Loop, self.volume))
    }
}

/// N12c 발화 알림 라우팅(순수 함수):
/// - `Fired`: 현재 설정의 종류 기본값 + 타이머 개별 오버라이드를 조합(0~4종 모두 지원).
/// - `Failed`(실패 정지·결과 유실): 설정·오버라이드와 무관하게 **항상 OS 토스트 + 앱 팝업**(변경 불가).
/// - `Missed`(놓침): 설정·오버라이드와 무관하게 **항상 OS 알림 + 완료 보드**(변경 불가).
pub fn resolve_notify_dispatch(notice: &Notice, settings: &Settings) -> NotifyDispatch {
    match notice.kind {
        NoticeKind::Fired => {
            let sk = notice.schedule_kind.unwrap_or(ScheduleKind::Countdown);
            let eff = settings.notify_for_kind(sk, &notice.notify_override);
            NotifyDispatch {
                volume: eff.alert.volume,
                red: eff.alert.effective_screen() == AlertScreen::Red,
                sound_event: Some((SoundCue::for_timer(sk, eff.alert.tone), eff.sound)),
                banner: eff.uses(NotifyMethod::Banner),
                edge_glow: eff.uses(NotifyMethod::EdgeGlow),
                os_toast: eff.uses(NotifyMethod::OsToast),
                app_popup: eff.uses(NotifyMethod::AppPopup),
            }
        }
        NoticeKind::Failed => {
            let sk = notice.schedule_kind.unwrap_or(ScheduleKind::Countdown);
            let eff = settings.notify_for_kind(sk, &notice.notify_override);
            NotifyDispatch {
                volume: Volume::Normal,
                red: false,
                sound_event: Some((SoundCue::Failed, eff.sound)),
                banner: false,
                edge_glow: false,
                os_toast: true,
                app_popup: true,
            }
        }
        NoticeKind::Missed => NotifyDispatch {
            volume: Volume::Normal,
            red: false,
            sound_event: None,
            banner: false,
            edge_glow: false,
            os_toast: true,
            app_popup: false,
        },
    }
}

/// UC-19 상단 HUD 배너 치수·수명 상수(N13: 560×104, 오프셋 16px).
pub const BANNER_W: f32 = 560.0;
pub const BANNER_H: f32 = 104.0;
pub const BANNER_TOP_OFFSET: f32 = 16.0;
pub const BANNER_SLOT_GAP: f32 = 10.0;
pub const MAX_BANNER_SLOTS: usize = 4;
pub const BANNER_TTL_SECS: u8 = 8;

/// N13 고정 메인 창 · 경보 팝업 · 상단 접기 미니 바 치수 상수.
pub const MAIN_W: f32 = 1100.0;
pub const MAIN_H: f32 = 720.0;
pub const ALERT_W: f32 = 356.0;
pub const ALERT_H: f32 = 396.0;
pub const MINIBAR_W: f32 = 480.0;
pub const MINIBAR_H: f32 = 48.0;
pub const MINIBAR_TOP_OFFSET: f32 = 12.0;
pub const MINIBAR_SLIDE_MS: u64 = 300;
pub const MINIBAR_TICK_MS: u64 = 16;

/// N14 Option A 독립 승인 팝업(`UC-24`) 치수·배치 및 콜드 스타트 신선도 상수.
pub const COLD_START_FRESHNESS_SECS: i64 = 15;
pub const APPROVAL_POPUP_W: f32 = 640.0;
pub const APPROVAL_POPUP_H: f32 = 640.0;
pub const APPROVAL_POPUP_TOP_OFFSET: f32 = 76.0;

/// UC-19 배너 스택 슬롯 표. 각 슬롯은 `(열린 순서 시퀀스, 창 핸들)`을 담는다.
/// 빈 슬롯(또는 이미 닫힌 창의 슬롯)을 먼저 쓰고, 만석이면 시퀀스가 가장 작은(가장 오래된)
/// 슬롯을 비워 교체한다(`N12C-R1-7`).
#[derive(Debug)]
pub struct BannerSlotTable<H> {
    next_seq: u64,
    slots: Vec<Option<(u64, H)>>,
}

/// `BannerSlotTable::reserve` 결과: 쓸 슬롯·그 슬롯에 기록할 시퀀스·닫아야 할 기존 창.
#[derive(Debug, PartialEq, Eq)]
pub struct BannerSlotPick<H> {
    pub idx: usize,
    pub seq: u64,
    pub evict: Option<H>,
}

impl<H: Copy + PartialEq> BannerSlotTable<H> {
    pub fn new(capacity: usize) -> Self {
        Self {
            next_seq: 0,
            slots: (0..capacity.max(1)).map(|_| None).collect(),
        }
    }

    /// `is_open`이 거짓인 핸들의 슬롯을 비운 뒤 새 배너용 슬롯을 고른다.
    pub fn reserve(&mut self, is_open: impl Fn(&H) -> bool) -> BannerSlotPick<H> {
        for entry in self.slots.iter_mut() {
            if let Some((_, h)) = entry
                && !is_open(h)
            {
                *entry = None;
            }
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        if let Some(idx) = self.slots.iter().position(Option::is_none) {
            return BannerSlotPick {
                idx,
                seq,
                evict: None,
            };
        }
        let idx = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.map(|(s, _)| (s, i)))
            .min()
            .map_or(0, |(_, i)| i);
        let evict = self.slots[idx].take().map(|(_, h)| h);
        BannerSlotPick { idx, seq, evict }
    }

    /// `reserve`가 고른 슬롯에 실제로 열린 창을 기록한다.
    pub fn fill(&mut self, idx: usize, seq: u64, handle: H) {
        if let Some(slot) = self.slots.get_mut(idx) {
            *slot = Some((seq, handle));
        }
    }
}

/// UC-19 상단 배너 영문 부제(`FIRED · ALARM`, 호버/포커스 시 `· PAUSED`).
pub fn banner_subtitle(kind: Option<ScheduleKind>, paused: bool) -> String {
    let k = match kind {
        Some(ScheduleKind::Countdown) => "COUNTDOWN",
        Some(ScheduleKind::Interval) => "INTERVAL",
        Some(ScheduleKind::Alarm) => "ALARM",
        None => "TIMER",
    };
    if paused {
        format!("FIRED · {k} · PAUSED")
    } else {
        format!("FIRED · {k}")
    }
}

/// UC-19 상단 배너 8초 분절 TTL 상태(순수 상태 머신).
/// - 기본: 1초마다 1칸씩 감소(8→7→…→1→0 자동 닫힘).
/// - 호버 또는 포커스 중: 감소 일시정지, 벗어나면 재개.
/// - `reduce_motion`: 막대 8칸 정적 유지 후 8초 뒤 자동 닫힘.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BannerTtlState {
    pub remaining: u8,
    pub hovered: bool,
    pub focused: bool,
    pub reduce_motion: bool,
}

impl BannerTtlState {
    pub fn new(reduce_motion: bool) -> Self {
        BannerTtlState {
            remaining: BANNER_TTL_SECS,
            hovered: false,
            focused: false,
            reduce_motion,
        }
    }

    pub fn is_paused(&self) -> bool {
        self.hovered || self.focused
    }

    /// 1초 경과. 창을 닫아야 하면 `true`.
    pub fn tick_1s(&mut self) -> bool {
        if self.is_paused() {
            return false;
        }
        self.remaining = self.remaining.saturating_sub(1);
        self.remaining == 0
    }

    /// 하단 8칸 막대 중 켜져 있어야 하는 칸 수.
    pub fn lit_cells(&self) -> usize {
        if self.reduce_motion {
            usize::from(BANNER_TTL_SECS)
        } else {
            usize::from(self.remaining.min(BANNER_TTL_SECS))
        }
    }
}

/// UC-20 화면 테두리 글로우 상수: 0.5Hz(2초 주기: 1초 옅어짐·1초 밝아짐) × 3회 = 6초.
pub const EDGE_GLOW_PERIOD_MS: u64 = 2_000;
pub const EDGE_GLOW_CYCLES: u64 = 3;
pub const EDGE_GLOW_DURATION_MS: u64 = EDGE_GLOW_PERIOD_MS * EDGE_GLOW_CYCLES;
pub const EDGE_GLOW_TICK_MS: u64 = 33;

/// UC-20 테두리 글로우 불투명도(순수 함수):
/// - `reduce_motion`: 숨쉬기 없이 정적 `1.0` 유지(6초 뒤 자동 닫힘).
/// - 일반: `0.5Hz` 코사인 숨쉬기(`1.0` ↔ `opacity::DIM(0.28)`), 급격한 점멸 없음(`<= 3Hz`).
pub fn edge_glow_opacity(elapsed_ms: u64, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    let phase = (elapsed_ms % EDGE_GLOW_PERIOD_MS) as f32 / EDGE_GLOW_PERIOD_MS as f32;
    let wave = 0.5 * (1.0 + (phase * std::f32::consts::TAU).cos());
    opacity::DIM + (1.0 - opacity::DIM) * wave
}

fn sound_summary(kn: &KindNotify, muted: &str) -> String {
    if !kn.sound {
        return if kn.alert.tone == AlertTone::Code102
            && kn.alert.effective_screen() == AlertScreen::Red
        {
            format!("{} · {muted}", tr::max_alert())
        } else {
            muted.to_owned()
        };
    }
    let tone = match kn.alert.tone {
        AlertTone::Ding => tr::ding(),
        AlertTone::Standard => tr::sound_on(),
        AlertTone::Code102 => tr::max_alert(),
    };
    match kn.alert.volume {
        Volume::Low => format!("{tone} · {}", tr::volume_low()),
        Volume::Normal => tone.to_owned(),
        Volume::High => format!("{tone} · {}", tr::volume_high()),
    }
}

/// UC-04/UC-21 폼의 현재 종류 기본값 요약 문구(예: `"반복 기본값: 소리 켬 · OS 알림 + 앱 팝업"`).
pub fn kind_default_summary(kind: ScheduleKind, kn: &KindNotify) -> String {
    let kind_ko = match kind {
        ScheduleKind::Countdown => tr::countdown(),
        ScheduleKind::Interval => tr::interval(),
        ScheduleKind::Alarm => tr::alarm(),
    };
    let sound_ko = sound_summary(kn, tr::sound_off());
    let methods: Vec<&'static str> = [
        (NotifyMethod::Banner, tr::banner()),
        (NotifyMethod::EdgeGlow, tr::edge()),
        (NotifyMethod::OsToast, tr::os()),
        (NotifyMethod::AppPopup, tr::popup()),
    ]
    .into_iter()
    .filter(|(m, _)| kn.uses(*m))
    .map(|(_, l)| l)
    .collect();
    let methods_ko = if kn.alert.effective_screen() == AlertScreen::Red {
        tr::red_alert().to_string()
    } else if methods.is_empty() {
        tr::no_channels().to_string()
    } else {
        methods.join(" + ")
    };
    tr::defaults(kind_ko, sound_ko, methods_ko)
}

// ───── N13 계기판 덱 9상태 · 동적 알림 문구 · 완료/놓침 보드 · 경보 팝업 · 미니 바 ─────

/// N13 요구 1: 왼쪽 목록 덱 행의 시각 상태(9상태 + 실행 중 구분).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowVisualState {
    Active,
    Running,
    Hot,
    Retrying(u32),
    Failed,
    Paused,
    Awaiting,
    Suspect,
    Done,
    Missed,
}

/// 목록 행의 시각 상태를 판정한다(F16 변조 의심 포함).
pub fn row_visual_state(timer: &Timer, disp: &TimerDisplay, now: &Zoned) -> RowVisualState {
    match disp.done {
        Done::Completed => return RowVisualState::Done,
        Done::Missed => return RowVisualState::Missed,
        Done::No => {}
    }
    if timer.command.is_some() && model::approval(timer, now).1 {
        return RowVisualState::Suspect;
    }
    if disp.hot {
        return RowVisualState::Hot;
    }
    match timer.state.phase {
        Phase::Pending => RowVisualState::Awaiting,
        Phase::Paused(PauseReason::Failed) => RowVisualState::Failed,
        Phase::Paused(PauseReason::User) => RowVisualState::Paused,
        Phase::Retrying(n) => RowVisualState::Retrying(n),
        Phase::Running => RowVisualState::Running,
        Phase::Active => RowVisualState::Active,
    }
}

/// 덱 행 12필 미터의 켜진 칸. 남은 시간을 모르면(정지 포함) 상세처럼 0칸이다.
pub fn deck_lit(state: RowVisualState, n: usize, secs_to_fire: Option<u64>, period: u64) -> usize {
    match state {
        RowVisualState::Done | RowVisualState::Running => n,
        RowVisualState::Active | RowVisualState::Hot | RowVisualState::Paused => {
            secs_to_fire.map_or(0, |s| meter_lit(n, s, period))
        }
        RowVisualState::Retrying(_)
        | RowVisualState::Failed
        | RowVisualState::Awaiting
        | RowVisualState::Suspect
        | RowVisualState::Missed => 0,
    }
}

/// 설정 저장 직전 검사: 화면에서 고른 작동 모드가 화면이 보여 준 저장값과도 디스크의 저장값과도 다르면
/// (적용하지 않은 선택) 디스크의 저장 모드를 돌려준다. 어느 쪽이든 알 수 없으면 막지 않는다.
pub fn unapplied_mode(pick: Mode, shown: Option<Mode>, on_disk: Option<Mode>) -> Option<Mode> {
    let disk = on_disk?;
    (shown? != pick && disk != pick).then_some(disk)
}

/// 작동 모드 상태를 다시 읽었을 때의 선택. 사용자가 다른 카드를 고르지 않았으면 새 저장값을 따른다.
pub fn follow_saved_mode(pick: Mode, old: Option<Mode>, new: Option<Mode>) -> Mode {
    match (old, new) {
        (Some(o), Some(_)) if o != pick => pick,
        (_, Some(n)) => n,
        (_, None) => pick,
    }
}

/// N13 상태 슬랩 문구 `(한글, 영문 코드)`.
pub fn row_slab_labels(state: RowVisualState) -> (String, String) {
    match state {
        RowVisualState::Active => (tr::active_slab().into(), "ACTIVE".into()),
        RowVisualState::Running => (tr::running().into(), "RUNNING".into()),
        RowVisualState::Hot => (tr::hot().into(), "HOT".into()),
        RowVisualState::Retrying(n) => (
            tr::retry_slab(n, MAX_RETRIES),
            format!("RETRY {n}/{MAX_RETRIES}"),
        ),
        RowVisualState::Failed => (
            tr::failed_slab(MAX_RETRIES),
            format!("FAILED {MAX_RETRIES}/{MAX_RETRIES}"),
        ),
        RowVisualState::Paused => (tr::paused().into(), "PAUSED".into()),
        RowVisualState::Awaiting => (tr::awaiting().into(), "AWAITING".into()),
        RowVisualState::Suspect => (tr::suspect().into(), "SUSPECT".into()),
        RowVisualState::Done => (tr::done().into(), "DONE".into()),
        RowVisualState::Missed => (tr::missed().into(), "MISSED".into()),
    }
}

/// N13 목록 행 2단 메타 라인(일정 + 명령/알림 요약, 불필요한 중복 제거).
pub fn row_meta_summary(
    timer: &Timer,
    state: RowVisualState,
    has_media: bool,
    now: &Zoned,
) -> String {
    let sched = model::describe(&timer.schedule);
    let kind_part = if timer.pin_held() {
        tr::pin_refill().to_string()
    } else if timer.pin_left == Some(1) && !timer.schedule.one_shot() {
        tr::pin_last().to_string()
    } else if timer.command.is_some() {
        match state {
            RowVisualState::Awaiting => tr::blocked().to_string(),
            RowVisualState::Failed => tr::exhausted_hint().to_string(),
            RowVisualState::Retrying(n) => {
                let left = MAX_RETRIES.saturating_sub(n);
                tr::retry_left(left, MAX_RETRIES)
            }
            RowVisualState::Suspect => tr::no_approval_time().to_string(),
            RowVisualState::Running => tr::approved_running().to_string(),
            _ => tr::approved_command().to_string(),
        }
    } else {
        match state {
            RowVisualState::Hot => tr::under_minute().to_string(),
            RowVisualState::Paused => tr::paused_hint().to_string(),
            RowVisualState::Done => {
                if has_media {
                    tr::done_gif().to_string()
                } else {
                    tr::done_only().to_string()
                }
            }
            RowVisualState::Missed => tr::missed_reason(missed_elapsed_ko(timer, now)),
            _ => {
                if has_media {
                    tr::notify_gif().to_string()
                } else {
                    tr::notify_running().to_string()
                }
            }
        }
    };
    format!("{sched} · {kind_part}")
}

/// N13 요구 1: 상세 패널 알림 전용 문구를 `Settings::notify_for_kind`와 실제 GIF 첨부 여부로 동적 생성한다.
/// 미설정 상태에서 정적 `"GIF 팝업으로 알립니다"`를 절대 출력하지 않는다.
pub fn notify_only_detail_summary(
    schedule_kind: ScheduleKind,
    notify_override: &NotifyOverride,
    settings: &Settings,
    has_custom_gif: bool,
) -> String {
    let eff = settings.notify_for_kind(schedule_kind, notify_override);
    if eff.alert.effective_screen() == AlertScreen::Channels && eff.methods.is_empty() && !eff.sound
    {
        return tr::notify_off().into();
    }
    let methods: Vec<&'static str> = [
        (NotifyMethod::OsToast, tr::os()),
        (NotifyMethod::AppPopup, tr::popup()),
        (NotifyMethod::Banner, tr::banner()),
        (NotifyMethod::EdgeGlow, tr::edge()),
    ]
    .into_iter()
    .filter(|(m, _)| eff.uses(*m))
    .map(|(_, l)| l)
    .collect();
    let methods_ko = if eff.alert.effective_screen() == AlertScreen::Red {
        tr::red_alert().to_string()
    } else if methods.is_empty() {
        tr::no_channels().to_string()
    } else {
        methods.join(" · ")
    };
    let sound_ko = sound_summary(&eff, tr::muted());
    let mut out = tr::notify_methods(methods_ko, sound_ko);
    if has_custom_gif && eff.uses(NotifyMethod::AppPopup) {
        out.push_str(" · ");
        out.push_str(tr::theme_gif());
    }
    out
}

/// N13 요구 2: 완료/놓침 보드의 가시성·단일 민트 바·보안 경고 규칙(순수 함수).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FinishedBoardPlan {
    pub show_missed_triage: bool,
    pub show_all_clear_banner: bool,
    pub show_missed_rerun: bool,
    pub show_footer_reuse: bool,
    pub footer_reuse_primary: bool,
    pub show_uc17_warning: bool,
    pub show_clear_done: bool,
}

pub fn finished_board_plan(
    missed_count: usize,
    done_count: usize,
    reuse_finished: bool,
    selected_has_command: bool,
) -> FinishedBoardPlan {
    let has_missed = missed_count > 0;
    FinishedBoardPlan {
        show_missed_triage: has_missed,
        show_all_clear_banner: !has_missed,
        show_missed_rerun: has_missed && reuse_finished,
        show_footer_reuse: reuse_finished,
        footer_reuse_primary: reuse_finished && !has_missed,
        show_uc17_warning: reuse_finished && selected_has_command,
        show_clear_done: done_count > 0,
    }
}

/// N13 요구 2 (`N5-R1-03`): `완료 비우기` 확인 대화상자에 표시할 완료 단발 타이머 건수(명령 vs 알림 전용 구분).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearDoneCounts {
    pub total: usize,
    pub command_count: usize,
    pub notify_count: usize,
}

pub fn clear_done_counts(completed: &[(String, Timer)]) -> ClearDoneCounts {
    let command_count = completed
        .iter()
        .filter(|(_, t)| t.command.is_some())
        .count();
    let total = completed.len();
    ClearDoneCounts {
        total,
        command_count,
        notify_count: total.saturating_sub(command_count),
    }
}

/// 동일 시각 동률 시 `t10`이 `t2`보다 최근(앞)으로 오도록 결정적 전순서 키를 만든다(`N13B-R1-3`).
fn finished_id_sort_key(id: &str) -> (u8, u64, &str) {
    if let Some(num) = id
        .strip_prefix('t')
        .or_else(|| id.strip_prefix('T'))
        .and_then(|rest| {
            (!rest.is_empty())
                .then(|| rest.parse::<u64>().ok())
                .flatten()
        })
    {
        (1, num, id)
    } else {
        (0, 0, id)
    }
}

/// N13B-R1-3: 완료/놓침 목록을 완료·예정 시각(`last_due.unwrap_or(created_at)`) 내림차순(최근 순)으로 정렬한다.
/// 시각이 같으면 숫자 안전 ID 내림차순(`t10` > `t2`, 비숫자 ID는 사전 내림차순)으로 결정적 동률 처리한다.
pub fn sort_finished_recent_first(items: &mut [(String, Timer)]) {
    items.sort_by(|(a_id, a_t), (b_id, b_t)| {
        let a_ts = a_t.last_due.unwrap_or(a_t.created_at);
        let b_ts = b_t.last_due.unwrap_or(b_t.created_at);
        b_ts.cmp(&a_ts)
            .then_with(|| finished_id_sort_key(b_id).cmp(&finished_id_sort_key(a_id)))
    });
}

/// 완료/놓침 행의 7세그 시각 표기(`HH:MM`).
pub fn finished_hhmm(t: &Timer, now: &Zoned) -> String {
    let tz = now.time_zone();
    if let Some(ts) = t.last_due {
        return ts.to_zoned(tz.clone()).strftime("%H:%M").to_string();
    }
    match &t.schedule {
        Schedule::Alarm { time, .. } => time.strftime("%H:%M").to_string(),
        Schedule::Countdown { secs } => {
            let at = t.created_at + jiff::SignedDuration::from_secs(*secs as i64);
            at.to_zoned(tz.clone()).strftime("%H:%M").to_string()
        }
        Schedule::Interval { .. } => "--:--".into(),
    }
}

/// 완료/놓침 행의 결과 칩 `(한글, 영문)`.
pub fn finished_outcome_pill(t: &Timer) -> (&'static str, &'static str) {
    match t.state.last {
        Some(Outcome::Notified) => (tr::notify(), "NOTIFY"),
        Some(Outcome::Success) => (tr::exit_zero(), "EXIT 0"),
        Some(Outcome::Failed) => (tr::failed(), "FAILED"),
        Some(Outcome::TimedOut) => (tr::timeout_short(), "TIMEOUT"),
        Some(Outcome::Lost) => (tr::lost(), "LOST"),
        _ if t.command.is_some() => (tr::cmd(), "CMD"),
        _ => (tr::notify(), "NOTIFY"),
    }
}

/// 놓침 트리아지 카드의 경과 시간 문구(`예: 5시간 12분 전에 놓침`).
pub fn missed_elapsed_ko(t: &Timer, now: &Zoned) -> String {
    let due_ts = t.last_due.unwrap_or_else(|| match &t.schedule {
        Schedule::Countdown { secs } => {
            t.created_at + jiff::SignedDuration::from_secs(*secs as i64)
        }
        _ => t.created_at,
    });
    let elapsed = now.timestamp().duration_since(due_ts).as_secs().max(0) as u64;
    if elapsed < 60 {
        tr::just_missed().into()
    } else {
        let mins = elapsed / 60;
        let hours = mins / 60;
        let rem_m = mins % 60;
        if hours > 0 && rem_m > 0 {
            tr::missed_hm(hours, rem_m)
        } else if hours > 0 {
            tr::missed_h(hours)
        } else {
            tr::missed_m(rem_m)
        }
    }
}

/// N13 요구 3: 경보 팝업·상단 배너 3등급 분류(`FIRED` / `FAILED` / `LOST`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertSeverity {
    Fired,
    Failed,
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlertSpec {
    pub severity: AlertSeverity,
    pub plate_ko: &'static str,
    pub plate_en: &'static str,
    pub sub_ko_en: &'static str,
    pub verdict: &'static str,
    pub gif_name: &'static str,
    pub blinks_plate: bool,
    pub show_media: bool,
}

/// `Notice`와 사용자 커스텀 미디어 존재 여부로 N13 경보 팝업·배너 메타를 계산한다.
/// 커스텀 미디어가 없으면 `show_media = false`(빈 `"GIF FIRED"` 상자 금지).
pub fn alert_spec(notice: &Notice, has_media: bool) -> AlertSpec {
    match notice.kind {
        NoticeKind::Failed if notice.body == scheduler::LOST_BODY => AlertSpec {
            severity: AlertSeverity::Lost,
            plate_ko: tr::caution(),
            plate_en: "CAUTION",
            sub_ko_en: tr::while_closed(),
            verdict: "MISSED EVENT",
            gif_name: "failed",
            blinks_plate: false,
            show_media: false,
        },
        NoticeKind::Missed => AlertSpec {
            severity: AlertSeverity::Lost,
            plate_ko: tr::caution(),
            plate_en: "CAUTION",
            sub_ko_en: tr::before_approval(),
            verdict: "MISSED EVENT",
            gif_name: "failed",
            blinks_plate: false,
            show_media: false,
        },
        NoticeKind::Failed => AlertSpec {
            severity: AlertSeverity::Failed,
            plate_ko: tr::warning_plate(),
            plate_en: "WARNING",
            sub_ko_en: tr::exhausted(),
            verdict: "EXEC FAILED",
            gif_name: "failed",
            blinks_plate: true,
            show_media: has_media,
        },
        NoticeKind::Fired => AlertSpec {
            severity: AlertSeverity::Fired,
            plate_ko: tr::alert(),
            plate_en: "ALERT",
            sub_ko_en: tr::reached(),
            verdict: "TIME UP",
            gif_name: "fired",
            blinks_plate: false,
            show_media: has_media,
        },
    }
}

/// N13 요구 4: 항상 위 접기 미니 바 우선순위 선택 결과.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MiniBarTarget {
    pub id: String,
    pub title: String,
    pub due: Timestamp,
    pub rem_secs: u64,
    pub period_secs: u64,
    pub schedule: Schedule,
    pub other_active: usize,
    pub is_hot: bool,
}

/// 미니 바 슬라이드 뷰포트가 그리는 단일 스냅샷(활성/임박/대기 중).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MiniBarSnapshot {
    pub id: Option<String>,
    pub slot_tag: String,
    pub title: String,
    pub rem_text: String,
    pub other_active: usize,
    pub is_hot: bool,
    pub is_standby: bool,
    pub lit_pills: usize,
    pub total_pills: usize,
}

pub const MINIBAR_PILLS: usize = 16;

/// 미니 바 슬롯·종류 태그(`T1 · 20M`, `T2 · 1회`, `T3 · 07:30`).
pub fn minibar_slot_tag(id: &str, s: &Schedule) -> String {
    let up = id.to_ascii_uppercase();
    let tail = match s {
        Schedule::Countdown { .. } => tr::once().to_string(),
        Schedule::Interval { secs } => {
            if *secs >= 86_400 && secs.is_multiple_of(86_400) {
                format!("{}D", secs / 86_400)
            } else if *secs >= 3_600 && secs.is_multiple_of(3_600) {
                format!("{}H", secs / 3_600)
            } else if *secs >= 60 && secs.is_multiple_of(60) {
                format!("{}M", secs / 60)
            } else {
                format!("{secs}S")
            }
        }
        Schedule::Alarm { time, .. } => time.strftime("%H:%M").to_string(),
    };
    format!("{up} · {tail}")
}

/// N13 요구 4 순수 우선순위 선택기:
/// 활성·실행·재시도 중 가장 빨리 끝나는 항목(최소 `next_fire_at`/`retry_at`, 동률 시 `id` 오름차순)을 고른다.
/// 후보가 없으면 `None`(STANDBY).
pub fn select_minibar_target(timers: &Timers, now: &Zoned) -> Option<MiniBarTarget> {
    let ts = now.timestamp();
    let mut candidates: Vec<(Timestamp, &String, &Timer)> = Vec::new();
    for (id, t) in timers {
        if t.pin_held() || model::done(t, now) != Done::No {
            continue;
        }
        let due = match t.state.phase {
            Phase::Active | Phase::Running => next_due(t, now),
            Phase::Retrying(_) => t.retry_at,
            Phase::Pending | Phase::Paused(_) => None,
        };
        if let Some(due_ts) = due {
            candidates.push((due_ts, id, t));
        }
    }
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    let other_active = candidates.len().saturating_sub(1);
    let (due, id, t) = candidates[0];
    let rem_secs = due.duration_since(ts).as_secs().max(0) as u64;
    let period = period_secs(t, now);
    let hot = is_hot(t.state.phase, Some(rem_secs));
    Some(MiniBarTarget {
        id: id.clone(),
        title: t.title.clone(),
        due,
        rem_secs,
        period_secs: period,
        schedule: t.schedule.clone(),
        other_active,
        is_hot: hot,
    })
}

/// 현재 타이머 맵으로부터 미니 바 스냅샷을 만든다(활성 항목이 없으면 `STANDBY`).
pub fn minibar_snapshot(timers: &Timers, now: &Zoned) -> MiniBarSnapshot {
    match select_minibar_target(timers, now) {
        Some(target) => {
            let (rem_text, _) = fmt_rem(target.rem_secs);
            let lit = meter_lit(MINIBAR_PILLS, target.rem_secs, target.period_secs);
            MiniBarSnapshot {
                id: Some(target.id.clone()),
                slot_tag: minibar_slot_tag(&target.id, &target.schedule),
                title: target.title,
                rem_text,
                other_active: target.other_active,
                is_hot: target.is_hot,
                is_standby: false,
                lit_pills: lit,
                total_pills: MINIBAR_PILLS,
            }
        }
        None => MiniBarSnapshot {
            id: None,
            slot_tag: "STANDBY".into(),
            title: tr::standby().into(),
            rem_text: "--:--".into(),
            other_active: 0,
            is_hot: false,
            is_standby: true,
            lit_pills: 0,
            total_pills: MINIBAR_PILLS,
        },
    }
}

/// N13 요구 4: 미니 바 좌→우 슬라이드 전환 상태 머신(순수 함수).
/// outgoing: `0 → +viewport_w`, incoming: `-viewport_w → 0` (~300ms).
/// `reduced_motion == true`이면 생성 즉시 완료(`progress == 1.0`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MiniBarSlide {
    pub outgoing: MiniBarSnapshot,
    pub incoming: MiniBarSnapshot,
    pub duration_ms: u64,
    pub elapsed_ms: u64,
    pub reduced_motion: bool,
}

impl MiniBarSlide {
    pub fn new(outgoing: MiniBarSnapshot, incoming: MiniBarSnapshot, reduced_motion: bool) -> Self {
        let duration_ms = MINIBAR_SLIDE_MS;
        MiniBarSlide {
            outgoing,
            incoming,
            duration_ms,
            elapsed_ms: if reduced_motion { duration_ms } else { 0 },
            reduced_motion,
        }
    }

    pub fn progress(&self) -> f32 {
        if self.reduced_motion || self.duration_ms == 0 {
            return 1.0;
        }
        (self.elapsed_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0)
    }

    /// `(outgoing_x, incoming_x)` 오프셋(px).
    /// `t=0`: `(0, -W)`, 중간: `outgoing > 0 && incoming < 0`, 완료: `(+W, 0)`.
    pub fn offsets(&self, viewport_w: f32) -> (f32, f32) {
        let p = self.progress();
        // crisp cubic ease-out (no overshoot)
        let e = 1.0 - (1.0 - p).powi(3);
        let outgoing_x = e * viewport_w;
        let incoming_x = -(1.0 - e) * viewport_w;
        (outgoing_x, incoming_x)
    }

    pub fn is_complete(&self) -> bool {
        self.reduced_motion || self.elapsed_ms >= self.duration_ms
    }

    /// 경과 ms를 반영하고 완료 여부를 반환한다.
    pub fn advance(&mut self, elapsed_ms: u64) -> bool {
        self.elapsed_ms = elapsed_ms.min(self.duration_ms);
        self.is_complete()
    }
}

/// N13 요구 4: `닫기`(`win-close`, `Alt+F4`, OS 닫기)의 단일 정책 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseOutcome {
    HideToTray { open_minibar: bool, quit_app: bool },
    QuitApp { close_minibar: bool, quit_app: bool },
}

pub fn resolve_close_action(action: CloseAction) -> CloseOutcome {
    match action {
        CloseAction::Tray => CloseOutcome::HideToTray {
            open_minibar: false,
            quit_app: false,
        },
        CloseAction::Quit => CloseOutcome::QuitApp {
            close_minibar: true,
            quit_app: true,
        },
    }
}

/// 앱 프로세스를 끝내는 모든 경로(헤더 종료·트레이 종료·닫기=종료)의 공통 정책.
/// 종료하면 서버도 꺼져 관리 기기가 오프라인이 되므로, 켜진(저장이 아닌) 모드가 `server`일 때만 먼저 확인한다.
pub fn needs_quit_confirm(active: Mode) -> bool {
    active == Mode::Server
}

// ───── N14 Option A: 외부 CLI/MCP 명령 타이머 자동 승인 팝업 큐·중복 방지 상태 머신 ─────

/// `Phase::Pending` 명령 타이머의 승인 해시(64자 hex)를 돌려준다(`ApproveSnapshot`/`Store::approve`와 동일 원천).
pub fn pending_approval_hash(timer: &Timer) -> Option<String> {
    if timer.state.phase != Phase::Pending {
        return None;
    }
    timer.command.as_ref().map(|spec| spec.hash().0)
}

/// N14 독립 승인 팝업 큐·중복 방지·교차 동기화 상태 머신(순수 로직).
/// - 키: `(timer_id, approval_hash_hex)` — 명령·cwd·제한시간 해시가 바뀌면 새 키로 재진입한다.
/// - `seen_pending`: 이번 세션에서 이미 확인·보류·내부 GUI 생성/편집/재사용한 키 집합.
/// - `pending_queue`: 아직 화면에 올리지 않은 FIFO 대기열(`(created_at, id)` 오름차순).
/// - `active`: 현재 단일 독립 승인 팝업에 표시 중인 항목.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingPopupTracker {
    seen_pending: HashSet<(String, String)>,
    // 큐 등록과 실제 표시를 구분한다. 같은 세션에서 이전 해시로 되돌아가도 재생하지 않는다.
    surfaced: HashSet<(String, String)>,
    pending_queue: VecDeque<(String, String)>,
    active: Option<(String, String)>,
}

impl PendingPopupTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_item(&self) -> Option<&(String, String)> {
        self.active.as_ref()
    }

    /// 창 열기 성공 또는 항목 교체 후에만 호출한다. 대기열·배지 갱신은 표시가 아니다.
    pub fn approval_sound_on_display(
        &mut self,
        id: &str,
        hash: &str,
        timer: &Timer,
        settings: &Settings,
    ) -> Option<bool> {
        let active = self.active.as_ref()?;
        if !settings.auto_approval_popup
            || active.0 != id
            || active.1 != hash
            || pending_approval_hash(timer).as_deref() != Some(hash)
            || !self.surfaced.insert(active.clone())
        {
            return None;
        }
        Some(settings.notify_for(timer).sound)
    }

    /// 현재 표시 중인 항목을 포함한 전체 잔여 건수(`1 / N`의 `N`).
    pub fn queue_len(&self) -> usize {
        usize::from(self.active.is_some()) + self.pending_queue.len()
    }

    fn promote_if_idle(&mut self) {
        if self.active.is_none() {
            self.active = self.pending_queue.pop_front();
        }
    }

    fn current_pending_map(timers: &Timers) -> HashMap<&str, (&Timer, String)> {
        timers
            .iter()
            .filter_map(|(id, t)| pending_approval_hash(t).map(|h| (id.as_str(), (t, h))))
            .collect()
    }

    fn prune_against(&mut self, current: &HashMap<&str, (&Timer, String)>) {
        let is_valid = |item: &(String, String)| {
            current
                .get(item.0.as_str())
                .is_some_and(|(_, h)| h == &item.1)
        };
        self.seen_pending.retain(&is_valid);
        self.pending_queue.retain(&is_valid);
        if let Some(act) = &self.active
            && !is_valid(act)
        {
            self.active = None;
        }
    }

    fn enqueue_unique(&mut self, key: (String, String)) {
        if self.active.as_ref() == Some(&key) || self.pending_queue.contains(&key) {
            return;
        }
        self.pending_queue.push_back(key);
    }

    /// 앱 시작 시(`--hidden` 콜드 스타트 포함) 기존 `Phase::Pending` 명령 타이머를 시드한다.
    /// - 생성 후 `<= 15초`(작은 음수 시계 오차 포함): `seen_pending`에 등록 + `auto_approval_popup == true`면 큐 적재.
    /// - 생성 후 `> 15초`: `seen_pending`에 무음 시드만 하고 팝업은 띄우지 않는다(재시작 스팸 방지).
    pub fn seed_on_startup(
        &mut self,
        timers: &Timers,
        startup_now: Timestamp,
        auto_approval_popup: bool,
    ) -> Option<(String, String)> {
        let mut pending: Vec<(Timestamp, &str, String)> = timers
            .iter()
            .filter_map(|(id, t)| pending_approval_hash(t).map(|h| (t.created_at, id.as_str(), h)))
            .collect();
        pending.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));

        let max_fresh = SignedDuration::from_secs(COLD_START_FRESHNESS_SECS);
        for (created_at, id, hash) in pending {
            let key = (id.to_string(), hash);
            self.seen_pending.insert(key.clone());
            let age = startup_now.duration_since(created_at);
            if auto_approval_popup && age <= max_fresh {
                self.enqueue_unique(key);
            }
        }
        self.promote_if_idle();
        self.active.clone()
    }

    /// 내부 GUI 동작(추가·편집·재사용·수동 승인 모달 열기)으로 생성/확인한 키를 기록해 중복 팝업을 막는다.
    /// 현재 독립 팝업의 활성 항목(`active`) 또는 대기열(`pending_queue`)이 바뀌었으면 `true`를 돌려줘
    /// 호출자가 팝업 항목 전환이나 `"대기 중 1 / N"` 배지 갱신을 즉시 동기화할 수 있게 한다.
    pub fn mark_seen(&mut self, id: &str, hash: &str) -> bool {
        let key = (id.to_string(), hash.to_string());
        self.seen_pending.insert(key.clone());
        let before_q = self.pending_queue.len();
        self.pending_queue.retain(|item| item != &key);
        let mut changed = self.pending_queue.len() != before_q;
        if self.active.as_ref() == Some(&key) {
            self.active = None;
            self.promote_if_idle();
            changed = true;
        }
        changed
    }

    /// 최신 `timers.json` 스냅샷과 동기화한다:
    /// 1. 더 이상 `Pending`이 아니거나 해시가 바뀐 오래된 `(id, hash)`를 `seen_pending`/`pending_queue`/`active`에서 정리한다.
    /// 2. 아직 보지 못한 `Pending` 명령 타이머를 `(created_at, id)` 오름차순으로 기록하고 `auto_approval_popup == true`면 큐에 넣는다.
    pub fn sync_timers(
        &mut self,
        timers: &Timers,
        auto_approval_popup: bool,
    ) -> Option<(String, String)> {
        let current = Self::current_pending_map(timers);
        self.prune_against(&current);

        let mut unseen: Vec<(Timestamp, &str, String)> = current
            .iter()
            .filter_map(|(id, (t, hash))| {
                let key = ((*id).to_string(), hash.clone());
                if self.seen_pending.contains(&key) {
                    None
                } else {
                    Some((t.created_at, *id, hash.clone()))
                }
            })
            .collect();
        unseen.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));

        for (_, id, hash) in unseen {
            let key = (id.to_string(), hash);
            self.seen_pending.insert(key.clone());
            if auto_approval_popup {
                self.enqueue_unique(key);
            }
        }
        self.promote_if_idle();
        self.active.clone()
    }

    /// 교차 동기화: 새 항목을 적재하지 않고, 무효화된 `seen_pending`/`pending_queue`/`active`만 정리해
    /// 현재 표시 항목이 `Main`이나 외부에서 승인·편집·삭제됐으면 다음 유효 대기 항목으로 넘기거나 `None`을 돌려준다.
    pub fn reconcile(&mut self, timers: &Timers) -> Option<(String, String)> {
        let current = Self::current_pending_map(timers);
        self.prune_against(&current);
        self.promote_if_idle();
        self.active.clone()
    }

    /// 팝업 내 사용자 동작(승인·거부 삭제·닫기 보류) 직후, 현재 `active`가 실제로 화면에
    /// 표시된 `(id, hash)`와 일치할 때만 다음 대기 항목으로 넘긴다.
    /// F12 변조 배너 표시 중 `sync_timers`가 이미 새 `(id, H_new)`나 다음 대기 항목으로
    /// `active`를 교체해 둔 경우에는 미표시 `active`를 그대로 보존해 돌려준다.
    /// 보류(`닫기`) 시 `(id, hash)`는 `seen_pending`에 남아 세션 중 다시 뜨지 않는다.
    pub fn advance_if_active(&mut self, id: &str, hash: &str) -> Option<(String, String)> {
        if self
            .active
            .as_ref()
            .is_some_and(|(cur_id, cur_hash)| cur_id == id && cur_hash == hash)
        {
            self.active = self.pending_queue.pop_front();
        }
        self.active.clone()
    }

    /// 설정 `auto_approval_popup` 토글 변경 반영:
    /// - OFF: 미표시 대기열을 비우고 현재 `Pending` 해시를 모두 `seen_pending`에 시드한다(열려 있는 팝업은 닫을 수 있게 유지).
    /// - ON: 전환 직전 이미 있던 `Pending` 해시를 `seen_pending`에 시드해 이후 새로 들어오는 외부 항목만 띄운다.
    pub fn set_auto_approval_popup(&mut self, enabled: bool, timers: &Timers) {
        let current = Self::current_pending_map(timers);
        self.prune_against(&current);
        for (id, (_, hash)) in &current {
            self.seen_pending.insert(((*id).to_string(), hash.clone()));
        }
        if !enabled {
            self.pending_queue.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanseito::model::PauseReason;

    #[test]
    fn banner_slots_reuse_free_then_evict_oldest_by_sequence() {
        let mut t: BannerSlotTable<u32> = BannerSlotTable::new(MAX_BANNER_SLOTS);
        let open = |_: &u32| true;
        // 빈 슬롯 0..3을 차례로 채운다(handle = 100 + 열린 순서).
        for n in 0..4u32 {
            let p = t.reserve(open);
            assert_eq!((p.idx, p.evict), (n as usize, None));
            t.fill(p.idx, p.seq, 100 + n);
        }
        // 5번째: 가장 오래된 100(슬롯 0)을 교체한다.
        let p = t.reserve(open);
        assert_eq!((p.idx, p.evict), (0, Some(100)));
        t.fill(p.idx, p.seq, 104);
        // 6번째: 직전 104가 아니라 그다음 오래된 101(슬롯 1)을 교체한다.
        let p = t.reserve(open);
        assert_eq!((p.idx, p.evict), (1, Some(101)));
        t.fill(p.idx, p.seq, 105);
        // 7번째: 102(슬롯 2).
        let p = t.reserve(open);
        assert_eq!((p.idx, p.evict), (2, Some(102)));
        t.fill(p.idx, p.seq, 106);
        // 닫힌 창(103) 슬롯은 교체 없이 재사용한다.
        let p = t.reserve(|h| *h != 103);
        assert_eq!((p.idx, p.evict), (3, None));
        t.fill(p.idx, p.seq, 107);
        // 다시 만석: 남은 것 중 가장 오래된 104(슬롯 0).
        let p = t.reserve(open);
        assert_eq!((p.idx, p.evict), (0, Some(104)));
    }

    #[test]
    fn fmt_rem_switches_at_five_minutes() {
        assert_eq!(fmt_rem(300), ("05:00".into(), UNIT_MS));
        assert_eq!(fmt_rem(301), ("0:06".into(), UNIT_HM));
        assert_eq!(fmt_rem(360), ("0:06".into(), UNIT_HM));
        assert_eq!(fmt_rem(361), ("0:07".into(), UNIT_HM));
        assert_eq!(fmt_rem(299), ("04:59".into(), UNIT_MS));
    }

    #[test]
    fn fmt_rem_minute_and_second_boundaries() {
        assert_eq!(fmt_rem(61), ("01:01".into(), UNIT_MS));
        assert_eq!(fmt_rem(60), ("01:00".into(), UNIT_MS));
        assert_eq!(fmt_rem(59), ("00:59".into(), UNIT_MS));
        assert_eq!(fmt_rem(0), ("00:00".into(), UNIT_MS));
    }

    #[test]
    fn fmt_rem_ms_and_reduce_motion_gate() {
        assert_eq!(fmt_rem_ms(300_001), ("0:06".into(), None, UNIT_HM));
        assert_eq!(fmt_rem_ms(300_000), ("05:00".into(), Some(0), UNIT_MS));
        assert_eq!(fmt_rem_ms(299_842), ("04:59".into(), Some(842), UNIT_MS));
        assert_eq!(fmt_rem_ms(42_315), ("00:42".into(), Some(315), UNIT_MS));
        assert_eq!(fmt_rem_ms(5), ("00:00".into(), Some(5), UNIT_MS));
        assert_eq!(fmt_rem_ms(0), ("00:00".into(), Some(0), UNIT_MS));

        let mut d = TimerDisplay {
            rem: Some("04:59".into()),
            rem_ms: Some(299_842),
            unit: UNIT_MS,
            secs_to_fire: Some(299),
            hot: false,
            needs_1s: true,
            next_hms: "12:00:00".into(),
            sub_line: String::new(),
            status_tab: 1,
            done: Done::No,
        };
        assert!(d.wants_ms(false));
        assert!(!d.wants_ms(true), "reduce_motion 시 .mmm 숨김");
        d.rem_ms = Some(300_001);
        assert!(!d.wants_ms(false), "5분 초과 시 고빈도 틱 정지");
    }

    #[test]
    fn window_live_gate_ignores_focus_and_pauses_only_on_hidden_or_minimized() {
        // 보이는 창(포커스 여부 무관) → live
        assert!(window_live_gate(false, true, false));
        // 숨김(트레이) 또는 --hidden 시작 → pause
        assert!(!window_live_gate(true, true, false));
        assert!(!window_live_gate(false, false, false));
        // 최소화 → pause
        assert!(!window_live_gate(false, true, true));
    }

    #[test]
    fn fmt_rem_hours_round_up_to_minute() {
        // 9:59:59 → 분 올림 600분 = 10:00.
        assert_eq!(fmt_rem(9 * 3600 + 59 * 60 + 59), ("10:00".into(), UNIT_HM));
        assert_eq!(fmt_rem(9 * 3600 + 59 * 60), ("9:59".into(), UNIT_HM));
        assert_eq!(fmt_rem(3600 + 24 * 60), ("1:24".into(), UNIT_HM));
        // 주간 알람 최대 167:59.
        assert_eq!(fmt_rem(167 * 3600 + 59 * 60), ("167:59".into(), UNIT_HM));
        assert_eq!(
            fmt_rem(167 * 3600 + 58 * 60 + 1),
            ("167:59".into(), UNIT_HM)
        );
    }

    #[test]
    fn seg_h_by_digit_count() {
        assert_eq!(seg_h("2:45"), 68.0);
        assert_eq!(seg_h("9:59"), 68.0);
        assert_eq!(seg_h("--:--"), 68.0);
        assert_eq!(seg_h("10:00"), 56.0);
        assert_eq!(seg_h("99:59"), 56.0);
        assert_eq!(seg_h("100:00"), 48.0);
        assert_eq!(seg_h("167:59"), 48.0);
        assert_eq!(seg_h(&fmt_rem(9 * 3600 + 59 * 60 + 59).0), 56.0);
    }

    #[test]
    fn hot_at_sixty_seconds_or_less_except_retry() {
        assert!(is_hot(Phase::Active, Some(60)));
        assert!(!is_hot(Phase::Active, Some(61)));
        assert!(is_hot(Phase::Active, Some(0)));
        assert!(is_hot(Phase::Running, Some(38)));
        assert!(!is_hot(Phase::Active, None));
        // 재시도 대기 0:48은 발화가 아니라 빨강이 아니다(UC-15).
        assert!(!is_hot(Phase::Retrying(2), Some(48)));
        assert!(!is_hot(Phase::Pending, Some(10)));
        assert!(!is_hot(Phase::Paused(PauseReason::User), Some(10)));
        assert!(!is_hot(Phase::Paused(PauseReason::Failed), Some(10)));
    }

    #[test]
    fn meter_bands_split_40_20_20_20() {
        let n = 46;
        let bands: Vec<Band> = (0..n).map(|i| meter_band(i, n)).collect();
        let count = |b| bands.iter().filter(|x| **x == b).count();
        // i >= 36.8 → 37..45, i >= 27.6 → 28..36, i >= 18.4 → 19..27.
        assert_eq!(count(Band::Calm), 19);
        assert_eq!(count(Band::Mid), 9);
        assert_eq!(count(Band::Near), 9);
        assert_eq!(count(Band::Danger), 9);
        assert_eq!(meter_band(18, n), Band::Calm);
        assert_eq!(meter_band(19, n), Band::Mid);
        assert_eq!(meter_band(36, n), Band::Near);
        assert_eq!(meter_band(37, n), Band::Danger);
        // 정확히 나누어떨어지는 경계(10칸: 4·6·8).
        assert_eq!(meter_band(3, 10), Band::Calm);
        assert_eq!(meter_band(4, 10), Band::Mid);
        assert_eq!(meter_band(6, 10), Band::Near);
        assert_eq!(meter_band(8, 10), Band::Danger);
    }

    #[test]
    fn meter_lit_and_count() {
        assert_eq!(meter_lit(46, 600, 600), 1);
        assert_eq!(meter_lit(46, 0, 600), 46);
        assert_eq!(meter_lit(46, 165, 600), 33);
        assert_eq!(meter_lit(46, 900, 600), 1);
        assert_eq!(meter_lit(46, 5, 0), 46);
        assert_eq!(meter_lit(0, 600, 600), 0);
        assert_eq!(meter_lit(0, 5, 0), 0);
        assert_eq!(meter_count(318.0), 45);
        assert_eq!(meter_count(4.0), 1);
        assert_eq!(meter_count(0.0), 0);
    }

    #[test]
    fn deck_lit_paused_without_remaining_is_empty() {
        use RowVisualState as S;
        assert_eq!(deck_lit(S::Paused, 12, None, 600), 0);
        assert_eq!(deck_lit(S::Paused, 12, Some(300), 600), 6);
        assert_eq!(deck_lit(S::Active, 12, None, 600), 0);
        assert_eq!(deck_lit(S::Running, 12, None, 600), 12);
        assert_eq!(deck_lit(S::Done, 12, None, 600), 12);
        assert_eq!(deck_lit(S::Failed, 12, Some(300), 600), 0);
    }

    #[test]
    fn unapplied_mode_blocks_only_a_real_unapplied_pick() {
        use Mode::*;
        // 고르지 않음, 또는 적용(디스크 반영)까지 끝남.
        assert_eq!(unapplied_mode(Local, Some(Local), Some(Local)), None);
        assert_eq!(unapplied_mode(Client, Some(Local), Some(Client)), None);
        // 적용하지 않은 선택은 막고 되돌릴 저장값을 알려 준다.
        assert_eq!(
            unapplied_mode(Client, Some(Local), Some(Local)),
            Some(Local)
        );
        // 외부에서 저장값이 바뀌었는데 사용자는 고르지 않았다: 막지 않는다(디스크 값을 따른다).
        assert_eq!(unapplied_mode(Local, Some(Local), Some(Server)), None);
        // 외부 변경 + 다른 선택: 새 저장값으로 안내한다.
        assert_eq!(
            unapplied_mode(Client, Some(Local), Some(Server)),
            Some(Server)
        );
        // 상태를 읽지 못했으면(카드가 없음) 가두지 않는다.
        assert_eq!(unapplied_mode(Client, None, Some(Local)), None);
        assert_eq!(unapplied_mode(Client, Some(Local), None), None);
    }

    #[test]
    fn follow_saved_mode_keeps_only_a_user_pick() {
        use Mode::*;
        assert_eq!(follow_saved_mode(Local, Some(Local), Some(Server)), Server);
        assert_eq!(follow_saved_mode(Client, Some(Local), Some(Server)), Client);
        // 적용 직후: 선택이 새 저장값과 같다.
        assert_eq!(follow_saved_mode(Client, Some(Local), Some(Client)), Client);
        // 처음에 읽지 못했던 상태가 생기면 저장값을 따른다.
        assert_eq!(follow_saved_mode(Local, None, Some(Server)), Server);
        assert_eq!(follow_saved_mode(Client, Some(Client), None), Client);
        // 연쇄: 외부 변경 후 다시 외부 변경되어도 고르지 않은 선택은 따라간다.
        let p = follow_saved_mode(Local, Some(Local), Some(Server));
        assert_eq!(follow_saved_mode(p, Some(Server), Some(Client)), Client);
        assert_eq!(unapplied_mode(p, Some(Server), Some(Server)), None);
    }

    #[test]
    fn chevron_schedule_bottom_up_100ms() {
        assert_eq!(CHEVRON_STEP_MS, 100);
        // 행 0(맨 아래): tick 1 노치, 2 판, 3 점등.
        assert_eq!(
            (0..5).map(|t| chevron_stage(0, t, 3)).collect::<Vec<_>>(),
            [0, 1, 2, 3, 3]
        );
        // 행 2는 200ms 늦게 시작.
        assert_eq!(
            (0..7).map(|t| chevron_stage(2, t, 3)).collect::<Vec<_>>(),
            [0, 0, 0, 1, 2, 3, 3]
        );
        // 놓침(cap 2)은 어두운 판에서 멈춘다.
        assert_eq!(
            (0..6).map(|t| chevron_stage(0, t, 2)).collect::<Vec<_>>(),
            [0, 1, 2, 2, 2, 2]
        );
        // 6행 팝업: 8박(800ms)에 끝.
        assert_eq!(chevron_ticks(6), 8);
        assert_eq!(chevron_stage(5, chevron_ticks(6), 3), 3);
        assert_eq!(chevron_stage(5, chevron_ticks(6) - 1, 3), 2);
        assert_eq!(chevron_ticks(0), 0);
    }

    #[test]
    fn hot_flash_on_off_on_once() {
        assert!(hot_flash_on(0, true));
        assert!(hot_flash_on(199, true));
        assert!(!hot_flash_on(200, true));
        assert!(!hot_flash_on(399, true));
        assert!(hot_flash_on(400, true));
        assert!(hot_flash_on(10_000, true));
        assert_eq!(HOT_FLASH_END_MS, 400);
        // 처음부터 1분 이하·감속 모션: 깜빡임 없이 켜짐.
        assert!(hot_flash_on(250, false));
    }

    #[test]
    fn scale_ticks_adapt_to_period_unit() {
        assert_eq!(
            scale_ticks(600),
            ScaleTicks {
                mid: "5".into(),
                full: "10".into(),
                unit: "분"
            }
        );
        assert_eq!(
            scale_ticks(60),
            ScaleTicks {
                mid: "30".into(),
                full: "60".into(),
                unit: "초"
            }
        );
        assert_eq!(
            scale_ticks(300),
            ScaleTicks {
                mid: "2.5".into(),
                full: "5".into(),
                unit: "분"
            }
        );
        assert_eq!(
            scale_ticks(86_400),
            ScaleTicks {
                mid: "12".into(),
                full: "24".into(),
                unit: "시간"
            }
        );
        assert_eq!(
            scale_ticks(7 * 86_400),
            ScaleTicks {
                mid: "3.5".into(),
                full: "7".into(),
                unit: "일"
            }
        );
    }

    #[test]
    fn five_min_crossing_and_retries_left() {
        // N12B-R1-7: rem_ms > 300_000 → <= 300_000 단일 경계.
        assert!(crossed_five_min(Some(300_500), Some(299_900)));
        assert!(crossed_five_min(Some(300_500), Some(300_000)));
        assert!(crossed_five_min(Some(301_000), Some(300_000)));
        assert!(!crossed_five_min(Some(301_000), Some(300_500)));
        assert!(!crossed_five_min(Some(300_000), Some(299_900)));
        assert!(!crossed_five_min(Some(310_000), Some(305_000)));
        assert!(!crossed_five_min(None, Some(300_000)));
        assert_eq!(retries_left(Phase::Retrying(1)), Some(2));
        assert_eq!(retries_left(Phase::Retrying(2)), Some(1));
        assert_eq!(retries_left(Phase::Retrying(3)), Some(0));
        assert_eq!(retries_left(Phase::Active), None);
    }

    #[test]
    fn timer_display_covers_active_hot_retrying_running_and_done() {
        use jiff::{SignedDuration, Timestamp};
        use kanseito::model::TimerState;
        use kanseito::store::CommandSpec;

        let now = Zoned::now();
        let make = |sched: Schedule, cmd: bool| -> Timer {
            let spec = cmd.then(|| CommandSpec {
                command: "echo ok".into(),
                cwd: None,
                timeout_secs: 60,
            });
            Timer {
                title: "테스트".into(),
                schedule: sched,
                state: TimerState::new(spec.as_ref().map(CommandSpec::hash)),
                command: spec,
                created_at: now.timestamp() - SignedDuration::from_secs(10),
                last_due: None,
                retry_at: None,
                approved_at: None,
                pin_left: None,
                notify: Default::default(),
            }
        };

        // 50초 남은 활성 타이머 → 분:초 + hot + 1초 갱신.
        let t_hot = make(Schedule::Countdown { secs: 60 }, false);
        let d = timer_display("t1", &t_hot, &now);
        assert_eq!(d.rem.as_deref(), Some("00:50"));
        assert_eq!(d.unit, UNIT_MS);
        assert!(d.hot && d.needs_1s && d.wants_ms(false) && d.status_tab == 1);

        // 10분 남은 활성 타이머 → 시:분 + not hot + 1분 갱신, 부제에도 초가 없어 1분간 시각 동일(N10b-R1-3).
        let t_far = make(Schedule::Interval { secs: 600 }, false);
        let d = timer_display("t2", &t_far, &now);
        assert_eq!(d.rem.as_deref(), Some("0:10"));
        assert_eq!(d.unit, UNIT_HM);
        assert!(!d.hot && !d.needs_1s);
        assert!(
            d.sub_line.contains("다음 발화까지 10분 ("),
            "{}",
            d.sub_line
        );
        let d_next_sec = timer_display("t2", &t_far, &(&now + SignedDuration::from_secs(1)));
        assert!(
            d.visually_eq(&d_next_sec),
            "5분 초과 타이머는 1초 경과로 시각 표시가 바뀌지 않아야 함"
        );

        // 재시도 대기 48초 → hot 아님(UC-15), 1초 갱신.
        let mut t_retry = make(Schedule::Interval { secs: 300 }, true);
        t_retry.state.phase = Phase::Retrying(2);
        t_retry.retry_at = Some(now.timestamp() + SignedDuration::from_secs(48));
        let d = timer_display("t3", &t_retry, &now);
        assert_eq!(d.rem.as_deref(), Some("00:48"));
        assert!(!d.hot && d.needs_1s);

        // 실행 중 4초째 → 경과 표기(UC-08).
        let mut t_run = make(Schedule::Interval { secs: 600 }, true);
        t_run.state.phase = Phase::Running;
        t_run.last_due = Some(now.timestamp() - SignedDuration::from_secs(4));
        let d = timer_display("t4", &t_run, &now);
        assert_eq!(d.rem.as_deref(), Some("00:04"));
        assert_eq!(d.unit, UNIT_ELAPSED);
        assert!(d.sub_line.contains("실행 중 · 4초째"));

        // 완료 단발 타이머 → rem None, status_tab 3.
        let mut t_done = make(Schedule::Countdown { secs: 5 }, false);
        t_done.last_due = Some(Timestamp::now());
        t_done.state.last = Some(Outcome::Notified);
        let d = timer_display("t5", &t_done, &now);
        assert_eq!(d.rem, None);
        assert_eq!(d.status_tab, 3);
        assert_eq!(d.done, Done::Completed);
    }

    #[test]
    fn hidden_ranges_handle_long_single_line_commands_and_sched_codes() {
        let (vis, ranges) = visible_with_hidden_ranges("echo ok\u{200B}!");
        assert_eq!(vis, "echo ok\\u{200B}!");
        assert_eq!(ranges.len(), 1);
        assert_eq!(&vis[ranges[0].clone()], "\\u{200B}");

        // N10b-R1-1: 개행 없는 2,000자·8,000자 장문 명령 + 숨은 문자 범위 정확성.
        for n in [2_000usize, 8_000] {
            let mut long = "a".repeat(n - 12);
            long.push('\u{200B}');
            long.push('\u{202E}');
            long.push_str("END_MARKER");
            assert_eq!(long.chars().count(), n);
            let (v, rs) = visible_with_hidden_ranges(&long);
            assert_eq!(v, model::visible(&long));
            assert_eq!(rs.len(), 2);
            assert_eq!(&v[rs[0].clone()], "\\u{200B}");
            assert_eq!(&v[rs[1].clone()], "\\u{202E}");
            assert!(v.ends_with("END_MARKER"));
        }

        assert_eq!(
            sched_code("t1", &Schedule::Interval { secs: 600 }),
            "T1·10MIN"
        );
        assert_eq!(
            period_pair(&Schedule::Interval { secs: 600 }),
            ("주기".into(), "EVERY MIN", "10".into())
        );
    }

    #[test]
    fn finished_auto_open_respects_dismiss_and_transition() {
        // 새로 완료로 전이될 때만 자동 진입(N10b-R1-2).
        assert!(should_auto_open_finished(
            Some("t6"),
            Done::Completed,
            Done::No,
            None,
            false
        ));
        // 이미 완료 상태이거나 Esc로 닫은 타이머는 폴링이 다시 열지 않는다.
        assert!(!should_auto_open_finished(
            Some("t6"),
            Done::Completed,
            Done::Completed,
            None,
            false
        ));
        assert!(!should_auto_open_finished(
            Some("t6"),
            Done::Completed,
            Done::No,
            Some("t6"),
            false
        ));
        // 축소 창에서는 폴링으로 목록을 덮어쓰지 않는다.
        assert!(!should_auto_open_finished(
            Some("t6"),
            Done::Completed,
            Done::No,
            None,
            true
        ));
    }

    #[test]
    fn approve_snapshot_hash_matches_displayed_sha256() {
        let spec = CommandSpec {
            command: "echo ok\nexit /b 0".into(),
            cwd: Some("C:\\ops".into()),
            timeout_secs: 600,
        };
        let snap = ApproveSnapshot::from_spec(&spec);
        assert_eq!(snap.hash, spec.hash());
        assert_eq!(snap.hash.0.len(), 64);
        // 표시 문자열에서 공백·줄바꿈을 빼면 approve_now에 넘기는 SHA-256 64자 전문과 완전히 같다.
        let compact: String = snap
            .hash_display
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert_eq!(compact, snap.hash.0);
        assert_eq!(snap.hash_display.lines().count(), 2);
        // 명령·cwd·타임아웃 중 하나라도 바뀌면 표시 해시도 달라진다(F12/F15).
        let mut changed = spec.clone();
        changed.timeout_secs = 60;
        assert_ne!(
            ApproveSnapshot::from_spec(&changed).hash_display,
            snap.hash_display
        );
    }

    #[test]
    fn hidden_char_ranges_match_model_visible_exactly() {
        let samples = [
            "echo hi",
            "line1\nline2\nline3",
            "echo \u{200B}zero\u{202E}bidi\t\r\x1b[31m한글\\u{200B}literal",
            "\u{2066}\u{2069}\u{FEFF}\u{061C}\u{0000}\u{0085}",
        ];
        for s in samples {
            let (vis, ranges) = visible_with_hidden_ranges(s);
            assert_eq!(vis, model::visible(s), "원문 전체 치환 동등성: {s:?}");
            // 범위는 단조 증가·비중첩이며 각 슬라이스는 반드시 \u{XXXX} 형식.
            let mut prev_end = 0;
            for r in &ranges {
                assert!(r.start >= prev_end && r.start < r.end);
                let slice = &vis[r.clone()];
                assert!(
                    slice.starts_with("\\u{") && slice.ends_with('}'),
                    "unexpected range slice: {slice}"
                );
                prev_end = r.end;
            }
        }
        // 리터럴 문자열 "\u{200B}"는 실제 숨은 문자가 아니므로 오탐 하이라이트가 없어야 한다.
        let (lit_vis, lit_ranges) = visible_with_hidden_ranges(r"echo \u{200B}");
        assert_eq!(lit_vis, r"echo \u{200B}");
        assert!(lit_ranges.is_empty());
    }

    #[test]
    fn form_error_mapping_covers_all_model_errors() {
        use super::super::super::model::{AddInput, Kind, build_add, build_spec};

        let base = |kind: Kind| AddInput {
            title: "제목",
            kind,
            when: "5m",
            days: vec![],
            command: "",
            cwd: "",
            timeout: "",
        };

        let mut e_title = base(Kind::Interval);
        e_title.title = "  ";
        assert_eq!(build_add(&e_title).unwrap_err().0, FormErrorField::Title);

        let mut e_ctrl = base(Kind::Interval);
        e_ctrl.title = "bad\x07title";
        assert_eq!(build_add(&e_ctrl).unwrap_err().0, FormErrorField::Title);

        let mut e_cd = base(Kind::Countdown);
        e_cd.when = "0s";
        assert_eq!(build_add(&e_cd).unwrap_err().0, FormErrorField::When);

        let mut e_iv = base(Kind::Interval);
        e_iv.when = "nope";
        assert_eq!(build_add(&e_iv).unwrap_err().0, FormErrorField::When);

        let mut e_al = base(Kind::Alarm);
        e_al.when = "7시반";
        assert_eq!(build_add(&e_al).unwrap_err().0, FormErrorField::When);

        assert_eq!(
            build_spec("  ", "", "", 60).unwrap_err().0,
            FormErrorField::Command
        );
        assert_eq!(
            build_spec(&"x".repeat(8001), "", "", 60).unwrap_err().0,
            FormErrorField::Command
        );
        assert_eq!(
            build_spec("echo", "Z:/없는/경로/n10c", "", 60)
                .unwrap_err()
                .0,
            FormErrorField::Cwd
        );
        assert_eq!(
            build_spec("echo", "", "11m", 60).unwrap_err().0,
            FormErrorField::Timeout
        );
        assert_eq!(
            build_spec("echo", "", "abc", 60).unwrap_err().0,
            FormErrorField::Timeout
        );

        let mut e_no_cmd = base(Kind::Countdown);
        e_no_cmd.timeout = "30s";
        assert_eq!(
            build_add(&e_no_cmd).unwrap_err().0,
            FormErrorField::NeedsCommand
        );
    }

    #[test]
    fn notify_dispatch_combines_methods_and_preserves_failed_missed_invariants() {
        use kanseito::settings::NotifyOverride;

        let mut cfg = Settings::default();
        cfg.notify.countdown.sound = true;
        cfg.notify.countdown.methods = [
            NotifyMethod::Banner,
            NotifyMethod::EdgeGlow,
            NotifyMethod::OsToast,
            NotifyMethod::AppPopup,
        ]
        .into();
        cfg.notify.interval.sound = false;
        cfg.notify.interval.methods.clear();

        // 4종 모두 조합
        let all4 = Notice {
            timer_id: "test".into(),
            title: "카운트다운".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Countdown),
            notify_override: NotifyOverride::default(),
        };
        assert_eq!(
            resolve_notify_dispatch(&all4, &cfg),
            NotifyDispatch {
                volume: Volume::Normal,
                red: false,
                sound_event: Some((SoundCue::Countdown, true)),
                banner: true,
                edge_glow: true,
                os_toast: true,
                app_popup: true,
            }
        );

        // 0종(무음 + 무알림)
        let none0 = Notice {
            timer_id: "test".into(),
            title: "조용한 반복".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: NotifyOverride::default(),
        };
        assert_eq!(
            resolve_notify_dispatch(&none0, &cfg),
            NotifyDispatch {
                volume: Volume::Normal,
                red: false,
                sound_event: Some((SoundCue::Interval, false)),
                banner: false,
                edge_glow: false,
                os_toast: false,
                app_popup: false,
            }
        );

        // 개별 오버라이드가 종류 기본값을 덮어씀
        let ov = Notice {
            timer_id: "test".into(),
            title: "반복 오버라이드".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: NotifyOverride {
                sound: Some(true),
                methods: Some([NotifyMethod::Banner, NotifyMethod::EdgeGlow].into()),
                ..Default::default()
            },
        };
        assert_eq!(
            resolve_notify_dispatch(&ov, &cfg),
            NotifyDispatch {
                volume: Volume::Normal,
                red: false,
                sound_event: Some((SoundCue::Interval, true)),
                banner: true,
                edge_glow: true,
                os_toast: false,
                app_popup: false,
            }
        );

        let mut alarm = Notice {
            schedule_kind: Some(ScheduleKind::Alarm),
            ..all4
        };
        for on in [true, false] {
            alarm.notify_override.sound = Some(on);
            assert_eq!(
                resolve_notify_dispatch(&alarm, &cfg).sound_event,
                Some((SoundCue::Alarm, on))
            );
        }

        // 보안 불변식: Failed는 설정/오버라이드가 모두 꺼져 있어도 항상 OS 토스트 + 앱 팝업!
        let silent_ov = NotifyOverride {
            sound: Some(false),
            methods: Some(Default::default()),
            ..Default::default()
        };
        for body in [scheduler::FAILED_BODY, scheduler::LOST_BODY] {
            for (kind, sound, expected) in [
                (None, None, true),
                (Some(ScheduleKind::Interval), None, false),
                (Some(ScheduleKind::Countdown), Some(false), false),
                (Some(ScheduleKind::Interval), Some(true), true),
            ] {
                let failed = Notice {
                    timer_id: "test".into(),
                    title: "실패".into(),
                    body: body.into(),
                    kind: NoticeKind::Failed,
                    schedule_kind: kind,
                    notify_override: NotifyOverride {
                        sound,
                        methods: Some(Default::default()),
                        ..Default::default()
                    },
                };
                assert_eq!(
                    resolve_notify_dispatch(&failed, &cfg),
                    NotifyDispatch {
                        volume: Volume::Normal,
                        red: false,
                        sound_event: Some((SoundCue::Failed, expected)),
                        banner: false,
                        edge_glow: false,
                        os_toast: true,
                        app_popup: true,
                    }
                );
            }
        }

        // 보안 불변식: Missed는 설정/오버라이드와 무관하게 항상 OS 토스트!
        let missed = Notice {
            timer_id: "test".into(),
            title: "놓침".into(),
            body: scheduler::MISSED_BODY.into(),
            kind: NoticeKind::Missed,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: silent_ov,
        };
        assert_eq!(
            resolve_notify_dispatch(&missed, &cfg),
            NotifyDispatch {
                volume: Volume::Normal,
                red: false,
                sound_event: None,
                banner: false,
                edge_glow: false,
                os_toast: true,
                app_popup: false,
            }
        );
    }

    #[test]
    fn banner_ttl_ticks_pauses_on_hover_or_focus_and_respects_reduce_motion() {
        let mut s = BannerTtlState::new(false);
        assert_eq!(s.lit_cells(), 8);
        assert!(!s.tick_1s());
        assert_eq!(s.lit_cells(), 7);

        // 호버 중 일시정지
        s.hovered = true;
        assert!(s.is_paused());
        assert!(!s.tick_1s());
        assert_eq!(s.lit_cells(), 7);

        // 호버 해제 + 포커스 중에도 일시정지 유지
        s.hovered = false;
        s.focused = true;
        assert!(s.is_paused());
        assert!(!s.tick_1s());
        assert_eq!(s.lit_cells(), 7);

        // 둘 다 해제 후 7초 뒤 닫힘
        s.focused = false;
        for rem in (1..=6).rev() {
            assert!(!s.tick_1s());
            assert_eq!(s.lit_cells(), rem);
        }
        assert!(s.tick_1s(), "8초 소진 시 자동 닫힘");
        assert_eq!(s.lit_cells(), 0);

        // reduce_motion: 8칸 정적 유지 후 8초 뒤 닫힘
        let mut r = BannerTtlState::new(true);
        for _ in 0..7 {
            assert!(!r.tick_1s());
            assert_eq!(r.lit_cells(), 8, "reduce_motion은 분절 감소 없음");
        }
        assert!(r.tick_1s(), "reduce_motion도 8초 뒤 자동 닫힘");
    }

    #[test]
    fn edge_glow_breathes_at_half_hz_for_six_seconds_and_is_static_on_reduce_motion() {
        assert_eq!(EDGE_GLOW_DURATION_MS, 6_000);
        // 일반: t=0s 밝음(1.0), t=1s 옅음(opacity::DIM), t=2s 밝음(1.0)
        assert!((edge_glow_opacity(0, false) - 1.0).abs() < 1e-4);
        assert!((edge_glow_opacity(1_000, false) - opacity::DIM).abs() < 1e-4);
        assert!((edge_glow_opacity(2_000, false) - 1.0).abs() < 1e-4);
        assert!((edge_glow_opacity(3_000, false) - opacity::DIM).abs() < 1e-4);
        assert!((edge_glow_opacity(5_000, false) - opacity::DIM).abs() < 1e-4);
        // reduce_motion: 전 구간 정적 1.0
        for ms in [0, 500, 1_000, 2_500, 5_999] {
            assert_eq!(edge_glow_opacity(ms, true), 1.0);
        }
    }

    #[test]
    fn presets_override_channels_and_mute_keeps_red_visible() {
        let mut cfg = Settings::default();
        cfg.notify.alarm.methods.clear();
        let notice = Notice {
            timer_id: "night".into(),
            title: "야간".into(),
            kind: NoticeKind::Fired,
            body: scheduler::FIRED_BODY.into(),
            schedule_kind: Some(ScheduleKind::Alarm),
            notify_override: Default::default(),
        };
        for (tone, screen, expected, red) in [
            (AlertTone::Ding, AlertScreen::Auto, SoundCue::Ding, false),
            (
                AlertTone::Code102,
                AlertScreen::Auto,
                SoundCue::Code102,
                true,
            ),
            (
                AlertTone::Code102,
                AlertScreen::Popup,
                SoundCue::Code102,
                false,
            ),
            (AlertTone::Standard, AlertScreen::Red, SoundCue::Alarm, true),
        ] {
            for on in [false, true] {
                cfg.notify.alarm.sound = on;
                cfg.notify.alarm.alert = kanseito::settings::AlertStyle {
                    tone,
                    screen,
                    volume: Volume::Low,
                };
                let d = resolve_notify_dispatch(&notice, &cfg);
                assert_eq!(d.sound_event, Some((expected, on)));
                assert_eq!(d.volume, Volume::Low);
                assert_eq!(d.red, red);
                assert_eq!(
                    d.loop_sound(),
                    (on && red && tone == AlertTone::Code102)
                        .then_some((SoundCue::Code102Loop, Volume::Low))
                );
                assert!(d.app_popup && !d.os_toast && !d.banner && !d.edge_glow);
                let summary = notify_only_detail_summary(
                    ScheduleKind::Alarm,
                    &notice.notify_override,
                    &cfg,
                    true,
                );
                assert!(summary.contains(if red { tr::red_alert() } else { tr::popup() }));
                assert!(summary.contains(tr::theme_gif()));
            }
        }
    }

    #[test]
    fn alert_control_custom_message_only_for_scheduled_notifications() {
        let mut n = Notice {
            timer_id: "t1".into(),
            title: "제목".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Alarm),
            notify_override: Default::default(),
        };
        assert_eq!(tr::notice_body(&n), tr::time_up());
        n.notify_override.set_message(" 메시지 ").unwrap();
        assert_eq!(tr::notice_body(&n), "메시지");
        for kind in [NoticeKind::Failed, NoticeKind::Missed] {
            n.kind = kind;
            assert!(n.message().is_none());
            assert_ne!(tr::notice_body(&n), "메시지");
        }
    }

    #[test]
    fn code102_auto_is_visual_even_when_muted_and_popup_is_one_shot() {
        let mut settings = Settings::default();
        settings.notify.countdown.alert.tone = AlertTone::Code102;
        let notice = Notice {
            timer_id: "t102".into(),
            title: "TEST".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Countdown),
            notify_override: Default::default(),
        };
        let max = resolve_notify_dispatch(&notice, &settings);
        assert!(max.code102() && max.app_popup && !max.os_toast && !max.edge_glow && !max.banner);
        assert_eq!(
            max.loop_sound(),
            Some((SoundCue::Code102Loop, Volume::Normal))
        );
        settings.notify.countdown.sound = false;
        let muted = resolve_notify_dispatch(&notice, &settings);
        assert!(muted.code102() && muted.loop_sound().is_none());
        assert!(sound_summary(&settings.notify.countdown, tr::muted()).contains(tr::max_alert()));
        settings.notify.countdown.sound = true;
        settings.notify.countdown.alert.screen = AlertScreen::Popup;
        let once = resolve_notify_dispatch(&notice, &settings);
        assert!(once.app_popup && !once.code102() && once.loop_sound().is_none());
        assert_eq!(once.sound_event, Some((SoundCue::Code102, true)));
    }

    #[test]
    fn kind_default_summary_formats_korean_labels() {
        let kn = KindNotify::default();
        assert_eq!(
            kind_default_summary(ScheduleKind::Interval, &kn),
            "반복 기본값: 소리 켬 · OS 알림 + 앱 팝업"
        );
        let silent = KindNotify {
            sound: false,
            methods: Default::default(),
            ..Default::default()
        };
        assert_eq!(
            kind_default_summary(ScheduleKind::Alarm, &silent),
            "알람 기본값: 소리 끔 · 알림 방식 없음"
        );
    }

    #[test]
    fn notify_only_detail_summary_is_dynamic_and_never_static_gif_popup() {
        let mut cfg = Settings::default();
        let none_ov = NotifyOverride::default();

        // 기본값(OS 알림 + 앱 팝업, 소리 켬), GIF 미첨부 → "GIF 팝업" 문구 절대 없음.
        let s0 = notify_only_detail_summary(ScheduleKind::Countdown, &none_ov, &cfg, false);
        assert!(s0.contains("OS 알림 · 앱 팝업 (소리 켬)"), "{s0}");
        assert!(!s0.contains("GIF"), "{s0}");

        // GIF 첨부 + 앱 팝업 켜짐 → "테마 GIF 첨부됨" 부기.
        let s1 = notify_only_detail_summary(ScheduleKind::Countdown, &none_ov, &cfg, true);
        assert!(s1.contains("테마 GIF 첨부됨"), "{s1}");

        // 배너 + 테두리 빛만(앱 팝업 꺼짐), GIF 파일이 있어도 GIF 첨부 문구 안 붙임.
        cfg.notify.interval.sound = false;
        cfg.notify.interval.methods = [NotifyMethod::Banner, NotifyMethod::EdgeGlow].into();
        let s2 = notify_only_detail_summary(ScheduleKind::Interval, &none_ov, &cfg, true);
        assert!(s2.contains("상단 배너 · 테두리 빛 (무음)"), "{s2}");
        assert!(!s2.contains("GIF"), "{s2}");

        // 완전 무음 + 방식 0개.
        let silent_ov = NotifyOverride {
            sound: Some(false),
            methods: Some(Default::default()),
            ..Default::default()
        };
        let s3 = notify_only_detail_summary(ScheduleKind::Alarm, &silent_ov, &cfg, true);
        assert_eq!(s3, "알림 전용(명령 없음) · 알림 꺼짐 (무음)");
    }

    #[test]
    fn finished_board_plan_enforces_collapse_single_mint_bar_reuse_gating_and_uc17() {
        // missed == 0, reuse_finished == true, notify-only 선택 → ALL CLEAR 접힘 + 하단 REUSE에 단일 민트 바.
        let p0 = finished_board_plan(0, 4, true, false);
        assert!(!p0.show_missed_triage);
        assert!(p0.show_all_clear_banner);
        assert!(!p0.show_missed_rerun);
        assert!(p0.show_footer_reuse);
        assert!(p0.footer_reuse_primary);
        assert!(!p0.show_uc17_warning);
        assert!(p0.show_clear_done);

        // missed > 0, reuse_finished == true, command 선택 → MISSED 트리아지 + RERUN 주 민트 바, 하단 REUSE 중립 + UC-17 경고.
        let p1 = finished_board_plan(2, 3, true, true);
        assert!(p1.show_missed_triage);
        assert!(!p1.show_all_clear_banner);
        assert!(p1.show_missed_rerun);
        assert!(p1.show_footer_reuse);
        assert!(!p1.footer_reuse_primary);
        assert!(p1.show_uc17_warning);

        // reuse_finished == false → 하단 REUSE와 MISSED RERUN 둘 다 숨김 + UC-17 숨김.
        let p2 = finished_board_plan(1, 2, false, true);
        assert!(p2.show_missed_triage);
        assert!(!p2.show_missed_rerun);
        assert!(!p2.show_footer_reuse);
        assert!(!p2.footer_reuse_primary);
        assert!(!p2.show_uc17_warning);

        // done_count == 0 → CLEAR DONE 숨김.
        let p3 = finished_board_plan(1, 0, true, false);
        assert!(!p3.show_clear_done);
    }

    #[test]
    fn clear_done_counts_splits_command_and_notify_timers() {
        use kanseito::model::TimerState;
        let now = Timestamp::now();
        let mk = |cmd: bool| Timer {
            title: "t".into(),
            schedule: Schedule::Countdown { secs: 60 },
            state: TimerState::new(None),
            command: cmd.then(|| CommandSpec {
                command: "echo ok".into(),
                cwd: None,
                timeout_secs: 10,
            }),
            created_at: now,
            last_due: Some(now),
            retry_at: None,
            approved_at: None,
            pin_left: None,
            notify: Default::default(),
        };
        let list = vec![
            ("t1".into(), mk(true)),
            ("t2".into(), mk(false)),
            ("t3".into(), mk(true)),
        ];
        assert_eq!(
            clear_done_counts(&list),
            ClearDoneCounts {
                total: 3,
                command_count: 2,
                notify_count: 1,
            }
        );
    }

    #[test]
    fn alert_spec_maps_three_severities_and_gates_media_flag() {
        let fired = Notice {
            timer_id: "test".into(),
            title: "회의".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Countdown),
            notify_override: Default::default(),
        };
        let s_no_media = alert_spec(&fired, false);
        assert_eq!(s_no_media.severity, AlertSeverity::Fired);
        assert_eq!(s_no_media.verdict, "TIME UP");
        assert!(!s_no_media.show_media);
        assert!(!s_no_media.blinks_plate);

        let s_with_media = alert_spec(&fired, true);
        assert!(s_with_media.show_media);

        let failed = Notice {
            timer_id: "test".into(),
            title: "백업".into(),
            body: scheduler::FAILED_BODY.into(),
            kind: NoticeKind::Failed,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: Default::default(),
        };
        let sf = alert_spec(&failed, false);
        assert_eq!(sf.severity, AlertSeverity::Failed);
        assert_eq!(sf.plate_en, "WARNING");
        assert_eq!(sf.verdict, "EXEC FAILED");
        assert!(sf.blinks_plate);
        assert!(!sf.show_media);

        let lost = Notice {
            timer_id: "test".into(),
            title: "약 복용".into(),
            body: scheduler::LOST_BODY.into(),
            kind: NoticeKind::Failed,
            schedule_kind: Some(ScheduleKind::Alarm),
            notify_override: Default::default(),
        };
        let sl = alert_spec(&lost, true);
        assert_eq!(sl.severity, AlertSeverity::Lost);
        assert_eq!(sl.plate_en, "CAUTION");
        assert_eq!(sl.verdict, "MISSED EVENT");
        assert!(!sl.blinks_plate);
        assert!(!sl.show_media);
    }

    #[test]
    fn row_visual_state_covers_all_9_states() {
        use jiff::SignedDuration;
        use kanseito::model::TimerState;

        let now = Zoned::now();
        let mk = |sched: Schedule, cmd: bool, phase: Phase| -> Timer {
            let spec = cmd.then(|| CommandSpec {
                command: "echo ok".into(),
                cwd: None,
                timeout_secs: 30,
            });
            let mut st = TimerState::new(spec.as_ref().map(CommandSpec::hash));
            st.phase = phase;
            if cmd && phase != Phase::Pending {
                st.approved = st.command.clone();
            }
            Timer {
                title: "테스트".into(),
                schedule: sched,
                state: st,
                command: spec,
                created_at: now.timestamp() - SignedDuration::from_secs(10),
                last_due: None,
                retry_at: None,
                pin_left: None,
                approved_at: if cmd && phase != Phase::Pending {
                    Some(now.timestamp())
                } else {
                    None
                },
                notify: Default::default(),
            }
        };

        let active = mk(Schedule::Interval { secs: 600 }, false, Phase::Active);
        assert_eq!(
            row_visual_state(&active, &timer_display("t1", &active, &now), &now),
            RowVisualState::Active
        );

        let hot = mk(Schedule::Countdown { secs: 50 }, false, Phase::Active);
        assert_eq!(
            row_visual_state(&hot, &timer_display("t2", &hot, &now), &now),
            RowVisualState::Hot
        );

        let mut retry = mk(Schedule::Interval { secs: 300 }, true, Phase::Retrying(2));
        retry.retry_at = Some(now.timestamp() + SignedDuration::from_secs(30));
        assert_eq!(
            row_visual_state(&retry, &timer_display("t3", &retry, &now), &now),
            RowVisualState::Retrying(2)
        );

        let failed = mk(
            Schedule::Interval { secs: 300 },
            true,
            Phase::Paused(PauseReason::Failed),
        );
        assert_eq!(
            row_visual_state(&failed, &timer_display("t4", &failed, &now), &now),
            RowVisualState::Failed
        );

        let paused = mk(
            Schedule::Countdown { secs: 300 },
            false,
            Phase::Paused(PauseReason::User),
        );
        assert_eq!(
            row_visual_state(&paused, &timer_display("t5", &paused, &now), &now),
            RowVisualState::Paused
        );

        let awaiting = mk(Schedule::Interval { secs: 300 }, true, Phase::Pending);
        assert_eq!(
            row_visual_state(&awaiting, &timer_display("t6", &awaiting, &now), &now),
            RowVisualState::Awaiting
        );

        let mut suspect = mk(Schedule::Interval { secs: 600 }, true, Phase::Active);
        suspect.approved_at = None;
        assert_eq!(
            row_visual_state(&suspect, &timer_display("t7", &suspect, &now), &now),
            RowVisualState::Suspect
        );

        let mut done_t = mk(Schedule::Countdown { secs: 5 }, false, Phase::Active);
        done_t.last_due = Some(now.timestamp());
        done_t.state.last = Some(Outcome::Notified);
        assert_eq!(
            row_visual_state(&done_t, &timer_display("t8", &done_t, &now), &now),
            RowVisualState::Done
        );

        let mut missed_t = mk(Schedule::Countdown { secs: 5 }, false, Phase::Active);
        missed_t.last_due = Some(now.timestamp());
        missed_t.state.last = None;
        assert_eq!(
            row_visual_state(&missed_t, &timer_display("t9", &missed_t, &now), &now),
            RowVisualState::Missed
        );
    }

    #[test]
    fn minibar_selector_picks_soonest_with_deterministic_tiebreak_and_standby() {
        use jiff::SignedDuration;
        use kanseito::model::TimerState;

        let now = Zoned::now();
        let empty = Timers::new();
        assert_eq!(select_minibar_target(&empty, &now), None);
        let sb = minibar_snapshot(&empty, &now);
        assert!(sb.is_standby);
        assert_eq!(sb.slot_tag, "STANDBY");
        assert_eq!(sb.rem_text, "--:--");

        let mk = |title: &str, secs: u64, phase: Phase| Timer {
            title: title.into(),
            schedule: Schedule::Countdown { secs },
            state: TimerState {
                phase,
                ..TimerState::new(None)
            },
            command: None,
            created_at: now.timestamp(),
            last_due: None,
            retry_at: None,
            approved_at: None,
            pin_left: None,
            notify: Default::default(),
        };

        let mut map = Timers::new();
        // Pending / Paused는 후보에서 제외.
        map.insert("t0".into(), mk("대기", 10, Phase::Pending));
        map.insert("t1".into(), mk("정지", 5, Phase::Paused(PauseReason::User)));
        assert_eq!(select_minibar_target(&map, &now), None);

        // 120s vs 45s (hot) → 45s 선택, +1.
        map.insert("t2".into(), mk("여유", 120, Phase::Active));
        map.insert("t3".into(), mk("긴급", 45, Phase::Active));
        let pick = select_minibar_target(&map, &now).unwrap();
        assert_eq!(pick.id, "t3");
        assert_eq!(pick.other_active, 1);
        assert!(pick.is_hot);

        // 동일 시각 동률: t1a vs t3 (둘 다 45s) → ID 오름차순 t1a 결정적 선택.
        map.insert("t1a".into(), mk("동률선행", 45, Phase::Active));
        let tie = select_minibar_target(&map, &now).unwrap();
        assert_eq!(tie.id, "t1a");
        assert_eq!(tie.other_active, 2);

        // Retrying 후보가 더 빠르면(20s) 선택하되 hot은 false(UC-15).
        let mut rt = mk("재시도", 300, Phase::Retrying(1));
        rt.retry_at = Some(now.timestamp() + SignedDuration::from_secs(20));
        map.insert("t9".into(), rt);
        let rpick = select_minibar_target(&map, &now).unwrap();
        assert_eq!(rpick.id, "t9");
        assert_eq!(rpick.other_active, 3);
        assert!(!rpick.is_hot);
    }

    #[test]
    fn minibar_slide_progresses_left_to_right_and_respects_reduced_motion() {
        let out_snap = MiniBarSnapshot {
            id: Some("t2".into()),
            slot_tag: "T2 · 1회".into(),
            title: "회의".into(),
            rem_text: "00:00".into(),
            other_active: 1,
            is_hot: true,
            is_standby: false,
            lit_pills: 16,
            total_pills: MINIBAR_PILLS,
        };
        let in_snap = MiniBarSnapshot {
            id: Some("t1".into()),
            slot_tag: "T1 · 20M".into(),
            title: "정기점검".into(),
            rem_text: "04:12".into(),
            other_active: 0,
            is_hot: false,
            is_standby: false,
            lit_pills: 12,
            total_pills: MINIBAR_PILLS,
        };

        let w = 390.0;
        let mut s = MiniBarSlide::new(out_snap.clone(), in_snap.clone(), false);
        assert!(!s.is_complete());
        assert_eq!(s.offsets(w), (0.0, -w));

        assert!(!s.advance(150));
        let (ox, ix) = s.offsets(w);
        assert!(ox > 0.0 && ox < w, "mid-slide outgoing > 0: {ox}");
        assert!(ix < 0.0 && ix > -w, "mid-slide incoming < 0: {ix}");

        assert!(s.advance(MINIBAR_SLIDE_MS));
        assert!(s.is_complete());
        assert_eq!(s.offsets(w), (w, 0.0));

        // reduced_motion: 즉시 완료(0ms).
        let sr = MiniBarSlide::new(out_snap, in_snap, true);
        assert!(sr.is_complete());
        assert_eq!(sr.offsets(w), (w, 0.0));
    }

    #[test]
    fn only_a_running_server_asks_before_the_app_quits() {
        assert!(needs_quit_confirm(Mode::Server));
        assert!(!needs_quit_confirm(Mode::Local));
        assert!(!needs_quit_confirm(Mode::Client));
        // 서버 런타임이 도는 모드와 정확히 같아야 한다(종료로 서버가 꺼지는 모드에서만 확인).
        for m in [Mode::Local, Mode::Client, Mode::Server] {
            assert_eq!(needs_quit_confirm(m), m.runs().0);
        }
    }

    #[test]
    fn resolve_close_action_distinguishes_tray_and_quit() {
        assert_eq!(
            resolve_close_action(CloseAction::Tray),
            CloseOutcome::HideToTray {
                open_minibar: false,
                quit_app: false
            }
        );
        assert_eq!(
            resolve_close_action(CloseAction::Quit),
            CloseOutcome::QuitApp {
                close_minibar: true,
                quit_app: true
            }
        );
    }

    #[test]
    fn sort_finished_recent_first_orders_descending_with_numeric_safe_tiebreak() {
        use jiff::SignedDuration;
        use kanseito::model::TimerState;

        let base = Timestamp::now();
        let mk = |created_off_s: i64, last_due_off_s: Option<i64>| Timer {
            title: "완료".into(),
            schedule: Schedule::Countdown { secs: 5 },
            state: TimerState::new(None),
            command: None,
            created_at: base + SignedDuration::from_secs(created_off_s),
            last_due: last_due_off_s.map(|s| base + SignedDuration::from_secs(s)),
            retry_at: None,
            approved_at: None,
            pin_left: None,
            notify: Default::default(),
        };

        // 1) 서로 다른 완료/생성 시각: 최신(가장 큰 시각)이 맨 앞.
        let mut items = vec![
            ("t6".into(), mk(0, Some(10))),
            ("t7".into(), mk(5, Some(20))),
            ("t8".into(), mk(10, Some(30))),
            // last_due가 None이면 created_at 기준(25s -> t8과 t7 사이).
            ("t9".into(), mk(25, None)),
        ];
        sort_finished_recent_first(&mut items);
        let ids: Vec<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["t8", "t9", "t7", "t6"]);

        // 2) 동일 시각 동률: 숫자 안전 ID 내림차순(t10 > t9 > t2 > t1 > 비숫자 내림차순).
        let mut tied = vec![
            ("t1".into(), mk(0, Some(50))),
            ("t10".into(), mk(0, Some(50))),
            ("t2".into(), mk(0, Some(50))),
            ("t9".into(), mk(0, Some(50))),
            ("alpha".into(), mk(0, Some(50))),
            ("zeta".into(), mk(0, Some(50))),
        ];
        sort_finished_recent_first(&mut tied);
        let tied_ids: Vec<&str> = tied.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(tied_ids, vec!["t10", "t9", "t2", "t1", "zeta", "alpha"]);
    }

    // ---- N14 Option A: PendingPopupTracker 단위 테스트 ----

    fn mk_pending_cmd_timer(created_at: Timestamp, cmd: &str, phase: Phase) -> Timer {
        use kanseito::model::TimerState;
        let spec = CommandSpec {
            command: cmd.into(),
            cwd: None,
            timeout_secs: 60,
        };
        let mut st = TimerState::new(Some(spec.hash()));
        st.phase = phase;
        if phase != Phase::Pending {
            st.approved = st.command.clone();
        }
        Timer {
            title: format!("cmd:{cmd}"),
            schedule: Schedule::Interval { secs: 600 },
            state: st,
            command: Some(spec),
            created_at,
            last_due: None,
            retry_at: None,
            pin_left: None,
            approved_at: if phase != Phase::Pending {
                Some(created_at)
            } else {
                None
            },
            notify: Default::default(),
        }
    }

    #[test]
    fn only_valid_newly_displayed_external_items_request_approval_sound() {
        let now = Timestamp::now();
        let mut cfg = Settings::default();
        cfg.notify.interval.sound = false;
        let first = mk_pending_cmd_timer(now, "echo one", Phase::Pending);
        let mut second = mk_pending_cmd_timer(now, "echo two", Phase::Pending);
        second.notify.sound = Some(true);
        let h1 = pending_approval_hash(&first).unwrap();
        let h2 = pending_approval_hash(&second).unwrap();
        let mut timers = Timers::new();
        timers.insert("a".into(), first.clone());
        timers.insert("b".into(), second.clone());
        let mut tr = PendingPopupTracker::new();
        tr.sync_timers(&timers, true);
        // 등록·열기 중단은 표시가 아니며 뒤의 항목·오래된 해시도 소비하지 않는다.
        assert!(tr.surfaced.is_empty());
        assert_eq!(tr.approval_sound_on_display("b", &h2, &second, &cfg), None);
        assert_eq!(tr.approval_sound_on_display("a", &h1, &second, &cfg), None);
        cfg.auto_approval_popup = false;
        assert_eq!(tr.approval_sound_on_display("a", &h1, &first, &cfg), None);
        cfg.auto_approval_popup = true;
        assert_eq!(
            tr.approval_sound_on_display("a", &h1, &first, &cfg),
            Some(false)
        );
        tr.sync_timers(&timers, true);
        assert_eq!(tr.approval_sound_on_display("a", &h1, &first, &cfg), None);
        tr.advance_if_active("a", &h1);
        assert_eq!(
            tr.approval_sound_on_display("b", &h2, &second, &cfg),
            Some(true)
        );
        assert_eq!(tr.approval_sound_on_display("b", &h2, &second, &cfg), None);
        tr.advance_if_active("b", &h2);
        tr.sync_timers(&timers, true);
        assert_eq!(tr.approval_sound_on_display("a", &h1, &first, &cfg), None);
        timers.insert("a".into(), second.clone());
        tr.sync_timers(&timers, true);
        assert_eq!(
            tr.approval_sound_on_display("a", &h2, &second, &cfg),
            Some(true)
        );
        assert_eq!(tr.approval_sound_on_display("a", &h2, &second, &cfg), None);
        tr.mark_seen("c", &h1);
        timers.insert("c".into(), first.clone());
        tr.sync_timers(&timers, true);
        assert_eq!(tr.approval_sound_on_display("c", &h1, &first, &cfg), None);
    }

    #[test]
    fn tracker_cold_start_15s_freshness_boundary_and_toggle_off() {
        let now = Timestamp::now();
        let mut timers = Timers::new();
        // age = 0s (fresh)
        timers.insert(
            "t_zero".into(),
            mk_pending_cmd_timer(now, "echo 0", Phase::Pending),
        );
        // age = 15s (exact boundary -> fresh)
        timers.insert(
            "t_exact15".into(),
            mk_pending_cmd_timer(
                now - SignedDuration::from_secs(15),
                "echo 15",
                Phase::Pending,
            ),
        );
        // age = -5s (small negative clock skew -> fresh)
        timers.insert(
            "t_skew".into(),
            mk_pending_cmd_timer(
                now + SignedDuration::from_secs(5),
                "echo skew",
                Phase::Pending,
            ),
        );
        // age = 16s (stale -> silently seeded)
        timers.insert(
            "t_stale16".into(),
            mk_pending_cmd_timer(
                now - SignedDuration::from_secs(16),
                "echo 16",
                Phase::Pending,
            ),
        );
        // age = 3600s (stale -> silently seeded)
        timers.insert(
            "t_old".into(),
            mk_pending_cmd_timer(
                now - SignedDuration::from_secs(3600),
                "echo old",
                Phase::Pending,
            ),
        );
        // already active -> ignored
        timers.insert(
            "t_active".into(),
            mk_pending_cmd_timer(now, "echo active", Phase::Active),
        );

        let mut tr = PendingPopupTracker::new();
        let first = tr.seed_on_startup(&timers, now, true).unwrap();
        // Deterministic (created_at, id) ascending: t_exact15 (-15s) -> t_zero (0s) -> t_skew (+5s).
        assert_eq!(first.0, "t_exact15");
        assert_eq!(tr.queue_len(), 3);

        let second = tr.advance_if_active(&first.0, &first.1).unwrap();
        assert_eq!(second.0, "t_zero");
        assert_eq!(tr.queue_len(), 2);

        let third = tr.advance_if_active(&second.0, &second.1).unwrap();
        assert_eq!(third.0, "t_skew");
        assert_eq!(tr.queue_len(), 1);

        assert_eq!(tr.advance_if_active(&third.0, &third.1), None);
        assert_eq!(tr.queue_len(), 0);

        // Subsequent sync_timers does NOT re-pop stale or already-seen items.
        assert_eq!(tr.sync_timers(&timers, true), None);

        // With auto_approval_popup = false, even fresh items are seeded silently without enqueueing.
        let mut tr_off = PendingPopupTracker::new();
        assert_eq!(tr_off.seed_on_startup(&timers, now, false), None);
        assert_eq!(tr_off.queue_len(), 0);
        // Toggling on later still does not pop already-seeded startup items.
        assert_eq!(tr_off.sync_timers(&timers, true), None);
    }

    #[test]
    fn tracker_gui_mark_seen_suppresses_duplicate_and_drops_queued() {
        let now = Timestamp::now();
        let mut timers = Timers::new();
        let t1 = mk_pending_cmd_timer(now, "echo gui-new", Phase::Pending);
        let h1 = pending_approval_hash(&t1).unwrap();
        timers.insert("t1".into(), t1);

        let mut tr = PendingPopupTracker::new();
        // GUI creates/edits/reuses t1 -> mark_seen before reload/sync_timers.
        assert!(!tr.mark_seen("t1", &h1));
        assert_eq!(tr.sync_timers(&timers, true), None);
        assert_eq!(tr.queue_len(), 0);

        // External t2 and t3 arrive -> t2 active, t3 queued.
        let t2 = mk_pending_cmd_timer(
            now + SignedDuration::from_secs(1),
            "echo ext2",
            Phase::Pending,
        );
        let h2 = pending_approval_hash(&t2).unwrap();
        let t3 = mk_pending_cmd_timer(
            now + SignedDuration::from_secs(2),
            "echo ext3",
            Phase::Pending,
        );
        let h3 = pending_approval_hash(&t3).unwrap();
        timers.insert("t2".into(), t2);
        timers.insert("t3".into(), t3);
        assert_eq!(tr.sync_timers(&timers, true).unwrap().0, "t2");
        assert_eq!(tr.queue_len(), 2);

        // User opens manual Approve modal in Main for queued t3 -> removed from queue and signals badge refresh.
        assert!(tr.mark_seen("t3", &h3));
        assert_eq!(tr.queue_len(), 1);
        assert_eq!(tr.active_item().unwrap().0, "t2");
        // Calling mark_seen again on already-removed t3 reports no further queue change.
        assert!(!tr.mark_seen("t3", &h3));

        // User opens manual Approve modal in Main for active t2 -> active cleared.
        assert!(tr.mark_seen("t2", &h2));
        assert_eq!(tr.active_item(), None);
        assert_eq!(tr.queue_len(), 0);
    }

    #[test]
    fn tracker_hash_mutation_reenqueues_and_prunes_stale_entries() {
        let now = Timestamp::now();
        let mut timers = Timers::new();
        let t1_v1 = mk_pending_cmd_timer(now, "echo v1", Phase::Pending);
        let h_v1 = pending_approval_hash(&t1_v1).unwrap();
        timers.insert("t1".into(), t1_v1);

        let mut tr = PendingPopupTracker::new();
        assert_eq!(
            tr.sync_timers(&timers, true),
            Some(("t1".into(), h_v1.clone()))
        );
        // User defers t1_v1 (닫기 CLOSE): stays Pending, remains in seen_pending.
        assert_eq!(tr.advance_if_active("t1", &h_v1), None);
        assert_eq!(tr.sync_timers(&timers, true), None);

        // External actor mutates command -> new hash -> stale (t1, h_v1) pruned, (t1, h_v2) enqueued!
        let t1_v2 = mk_pending_cmd_timer(now, "echo v2-changed", Phase::Pending);
        let h_v2 = pending_approval_hash(&t1_v2).unwrap();
        assert_ne!(h_v1, h_v2);
        timers.insert("t1".into(), t1_v2);
        assert_eq!(
            tr.sync_timers(&timers, true),
            Some(("t1".into(), h_v2.clone()))
        );
        assert_eq!(tr.queue_len(), 1);

        // Timer transitions to Active -> pruned cleanly.
        timers.insert(
            "t1".into(),
            mk_pending_cmd_timer(now, "echo v2-changed", Phase::Active),
        );
        assert_eq!(tr.sync_timers(&timers, true), None);
        assert_eq!(tr.queue_len(), 0);
    }

    #[test]
    fn tracker_deterministic_fifo_ordering_and_multi_item_queue_advance() {
        let now = Timestamp::now();
        let mut timers = Timers::new();
        // Same created_at tie -> id ascending ("t1" before "t2"), and earlier created_at ("t3") first.
        timers.insert(
            "t2".into(),
            mk_pending_cmd_timer(now + SignedDuration::from_secs(5), "echo b", Phase::Pending),
        );
        timers.insert(
            "t1".into(),
            mk_pending_cmd_timer(now + SignedDuration::from_secs(5), "echo a", Phase::Pending),
        );
        timers.insert(
            "t3".into(),
            mk_pending_cmd_timer(
                now + SignedDuration::from_secs(1),
                "echo first",
                Phase::Pending,
            ),
        );

        let mut tr = PendingPopupTracker::new();
        let first = tr.sync_timers(&timers, true).unwrap();
        assert_eq!(first.0, "t3");
        assert_eq!(tr.queue_len(), 3);

        // Defer/approve/reject advances strictly in (created_at, id) FIFO order.
        let second = tr.advance_if_active(&first.0, &first.1).unwrap();
        assert_eq!(second.0, "t1");
        assert_eq!(tr.queue_len(), 2);

        let third = tr.advance_if_active(&second.0, &second.1).unwrap();
        assert_eq!(third.0, "t2");
        assert_eq!(tr.queue_len(), 1);

        assert_eq!(tr.advance_if_active(&third.0, &third.1), None);
        assert_eq!(tr.queue_len(), 0);
    }

    #[test]
    fn tracker_settings_toggle_off_clears_queue_and_toggle_on_does_not_ambush() {
        let now = Timestamp::now();
        let mut timers = Timers::new();
        timers.insert(
            "t1".into(),
            mk_pending_cmd_timer(now, "echo 1", Phase::Pending),
        );
        timers.insert(
            "t2".into(),
            mk_pending_cmd_timer(now + SignedDuration::from_secs(1), "echo 2", Phase::Pending),
        );

        let mut tr = PendingPopupTracker::new();
        assert_eq!(tr.sync_timers(&timers, true).unwrap().0, "t1");
        assert_eq!(tr.queue_len(), 2);

        // Toggle OFF: unshown queue cleared, active stays dismissible, new external t3 suppressed.
        tr.set_auto_approval_popup(false, &timers);
        assert_eq!(tr.active_item().unwrap().0, "t1");
        assert_eq!(tr.queue_len(), 1);

        timers.insert(
            "t3".into(),
            mk_pending_cmd_timer(now + SignedDuration::from_secs(2), "echo 3", Phase::Pending),
        );
        assert_eq!(tr.sync_timers(&timers, false).unwrap().0, "t1");
        assert_eq!(tr.queue_len(), 1);

        // Dismiss active t1 -> queue empty.
        let active_t1 = tr.active_item().cloned().unwrap();
        assert_eq!(tr.advance_if_active(&active_t1.0, &active_t1.1), None);

        // Toggle ON: existing pending timers (t1, t2, t3) are seeded silently (no ambush!).
        tr.set_auto_approval_popup(true, &timers);
        assert_eq!(tr.sync_timers(&timers, true), None);
        assert_eq!(tr.queue_len(), 0);

        // Only a subsequent new external timer (t4) pops up.
        timers.insert(
            "t4".into(),
            mk_pending_cmd_timer(now + SignedDuration::from_secs(3), "echo 4", Phase::Pending),
        );
        assert_eq!(tr.sync_timers(&timers, true).unwrap().0, "t4");
        assert_eq!(tr.queue_len(), 1);
    }

    #[test]
    fn tracker_cross_view_reconcile_advances_or_closes_on_external_action() {
        let now = Timestamp::now();
        let mut timers = Timers::new();
        timers.insert(
            "t1".into(),
            mk_pending_cmd_timer(now, "echo 1", Phase::Pending),
        );
        timers.insert(
            "t2".into(),
            mk_pending_cmd_timer(now + SignedDuration::from_secs(1), "echo 2", Phase::Pending),
        );
        timers.insert(
            "t3".into(),
            mk_pending_cmd_timer(now + SignedDuration::from_secs(2), "echo 3", Phase::Pending),
        );

        let mut tr = PendingPopupTracker::new();
        assert_eq!(tr.sync_timers(&timers, true).unwrap().0, "t1");
        assert_eq!(tr.queue_len(), 3);

        // 1) Active t1 approved in Main -> reconcile immediately advances to t2.
        timers.insert(
            "t1".into(),
            mk_pending_cmd_timer(now, "echo 1", Phase::Active),
        );
        assert_eq!(tr.reconcile(&timers).unwrap().0, "t2");
        assert_eq!(tr.queue_len(), 2);

        // 2) Active t2 edited in Main (hash mutated) -> reconcile advances to t3.
        timers.insert(
            "t2".into(),
            mk_pending_cmd_timer(
                now + SignedDuration::from_secs(1),
                "echo 2-edited",
                Phase::Pending,
            ),
        );
        assert_eq!(tr.reconcile(&timers).unwrap().0, "t3");
        assert_eq!(tr.queue_len(), 1);

        // 3) Active t3 deleted in Main -> reconcile closes (None).
        timers.remove("t3");
        assert_eq!(tr.reconcile(&timers), None);
        assert_eq!(tr.queue_len(), 0);
    }

    #[test]
    fn tracker_advance_if_active_preserves_f12_mutated_sole_item() {
        let now = Timestamp::now();
        let mut timers = Timers::new();
        let t1_v1 = mk_pending_cmd_timer(now, "echo original", Phase::Pending);
        let h1 = pending_approval_hash(&t1_v1).unwrap();
        timers.insert("t1".into(), t1_v1);

        let mut tr = PendingPopupTracker::new();
        assert_eq!(
            tr.sync_timers(&timers, true),
            Some(("t1".into(), h1.clone()))
        );
        assert_eq!(tr.queue_len(), 1);

        // External mutation changes t1 to h1_new while popup displays (t1, h1) + F12 error banner.
        let t1_v2 = mk_pending_cmd_timer(now, "echo tampered", Phase::Pending);
        let h1_new = pending_approval_hash(&t1_v2).unwrap();
        assert_ne!(h1, h1_new);
        timers.insert("t1".into(), t1_v2);

        // sync_timers prunes stale (t1, h1) and promotes unshown (t1, h1_new) into active.
        assert_eq!(
            tr.sync_timers(&timers, true),
            Some(("t1".into(), h1_new.clone()))
        );
        assert_eq!(tr.queue_len(), 1);

        // Dismissing displayed (t1, h1) MUST preserve unshown (t1, h1_new) instead of dropping it.
        assert_eq!(
            tr.advance_if_active("t1", &h1),
            Some(("t1".into(), h1_new.clone()))
        );
        assert_eq!(tr.active_item(), Some(&("t1".into(), h1_new.clone())));
        assert_eq!(tr.queue_len(), 1);

        // Once the user reviews and dismisses/approves (t1, h1_new), advance_if_active clears it.
        assert_eq!(tr.advance_if_active("t1", &h1_new), None);
        assert_eq!(tr.queue_len(), 0);
    }

    #[test]
    fn tracker_advance_if_active_preserves_multi_item_queue_after_f12_mutation() {
        let now = Timestamp::now();
        let mut timers = Timers::new();
        let t1_v1 = mk_pending_cmd_timer(now, "echo first-v1", Phase::Pending);
        let h1 = pending_approval_hash(&t1_v1).unwrap();
        let t2 = mk_pending_cmd_timer(
            now + SignedDuration::from_secs(1),
            "echo second",
            Phase::Pending,
        );
        let h2 = pending_approval_hash(&t2).unwrap();
        timers.insert("t1".into(), t1_v1);
        timers.insert("t2".into(), t2);

        let mut tr = PendingPopupTracker::new();
        assert_eq!(
            tr.sync_timers(&timers, true),
            Some(("t1".into(), h1.clone()))
        );
        assert_eq!(tr.queue_len(), 2);

        // External mutation changes t1 to h1_new while popup displays (t1, h1) + F12 error banner.
        let t1_v2 = mk_pending_cmd_timer(now, "echo first-v2", Phase::Pending);
        let h1_new = pending_approval_hash(&t1_v2).unwrap();
        assert_ne!(h1, h1_new);
        timers.insert("t1".into(), t1_v2);

        // sync_timers prunes (t1, h1), promotes queued (t2, h2), and queues (t1, h1_new) behind it.
        assert_eq!(
            tr.sync_timers(&timers, true),
            Some(("t2".into(), h2.clone()))
        );
        assert_eq!(tr.queue_len(), 2);

        // Dismissing displayed (t1, h1) MUST preserve (t2, h2) at head and (t1, h1_new) behind it.
        assert_eq!(
            tr.advance_if_active("t1", &h1),
            Some(("t2".into(), h2.clone()))
        );
        assert_eq!(tr.queue_len(), 2);

        // Normal dismissal/approval of (t2, h2) then advances to (t1, h1_new).
        assert_eq!(
            tr.advance_if_active("t2", &h2),
            Some(("t1".into(), h1_new.clone()))
        );
        assert_eq!(tr.queue_len(), 1);

        // Finally advancing (t1, h1_new) empties the queue.
        assert_eq!(tr.advance_if_active("t1", &h1_new), None);
        assert_eq!(tr.queue_len(), 0);
    }

    #[test]
    fn localized_clock_outcomes_and_notices_keep_their_identity() {
        let now = Zoned::now();
        let mut timer = Timer {
            title: "한국어 日本語 中文 EN".into(),
            schedule: Schedule::Countdown { secs: 60 },
            command: None,
            state: kanseito::model::TimerState::new(None),
            created_at: now.timestamp(),
            last_due: None,
            retry_at: None,
            approved_at: None,
            pin_left: None,
            notify: Default::default(),
        };
        for (language, _, _) in tr::LANGUAGES {
            tr::activate(language);
            let i = language as usize;
            assert_eq!(
                fmt_rem_ms(300000).2,
                ["분 · 초", "分 · 秒", "分 · 秒", "MIN · SEC"][i]
            );
            assert_eq!(
                fmt_rem_ms(300001).2,
                ["시간 · 분", "時 · 分", "时 · 分", "HR · MIN"][i]
            );
            timer.last_due = Some(now.timestamp() - SignedDuration::from_secs(3661));
            assert_eq!(
                missed_elapsed_ko(&timer, &now),
                [
                    "1시간 1분 전에 놓침",
                    "1時間1分前に未実行",
                    "1小时1分钟前错失",
                    "Missed 1h 1m ago"
                ][i]
            );
            for (secs, expected) in [
                (59, tr::just_missed().to_owned()),
                (60, tr::missed_m(1)),
                (3600, tr::missed_h(1)),
            ] {
                timer.last_due = Some(now.timestamp() - SignedDuration::from_secs(secs));
                assert_eq!(missed_elapsed_ko(&timer, &now), expected);
            }
            for state in [
                RowVisualState::Active,
                RowVisualState::Running,
                RowVisualState::Hot,
                RowVisualState::Retrying(2),
                RowVisualState::Failed,
                RowVisualState::Paused,
                RowVisualState::Awaiting,
                RowVisualState::Suspect,
                RowVisualState::Done,
                RowVisualState::Missed,
            ] {
                let (primary, caption) = row_slab_labels(state);
                if language == tr::UiLang::En {
                    assert_eq!(primary, caption);
                } else {
                    assert_ne!(primary, caption);
                }
            }
            for (outcome, code) in [
                (Outcome::Success, "EXIT 0"),
                (Outcome::Failed, "FAILED"),
                (Outcome::Lost, "LOST"),
                (Outcome::TimedOut, "TIMEOUT"),
                (Outcome::Notified, "NOTIFY"),
            ] {
                timer.state.last = Some(outcome);
                let (label, tag) = finished_outcome_pill(&timer);
                assert_eq!(tag, code);
                if language == tr::UiLang::En {
                    assert_eq!(label, code);
                } else {
                    assert_ne!(label, code);
                }
            }
            for (kind, raw, expected, severity) in [
                (
                    NoticeKind::Fired,
                    scheduler::FIRED_BODY,
                    tr::time_up(),
                    AlertSeverity::Fired,
                ),
                (
                    NoticeKind::Failed,
                    scheduler::FAILED_BODY,
                    tr::failure_body(),
                    AlertSeverity::Failed,
                ),
                (
                    NoticeKind::Failed,
                    scheduler::LOST_BODY,
                    tr::lost_body(),
                    AlertSeverity::Lost,
                ),
                (
                    NoticeKind::Missed,
                    scheduler::MISSED_BODY,
                    tr::missed_body(),
                    AlertSeverity::Lost,
                ),
            ] {
                let n = Notice {
                    timer_id: "test".into(),
                    title: timer.title.clone(),
                    body: raw.into(),
                    kind,
                    schedule_kind: None,
                    notify_override: Default::default(),
                };
                assert_eq!(tr::notice_body(&n), expected);
                assert_eq!(alert_spec(&n, false).severity, severity);
                assert_eq!(tr::notice_body(&n) == raw, language == tr::UiLang::Ko);
            }
        }
        assert_eq!(period_pair(&Schedule::Countdown { secs: 60 }).0, "1 MINUTE");
        assert_eq!(
            period_pair(&Schedule::Countdown { secs: 120 }).0,
            "2 MINUTES"
        );
        assert_eq!(
            period_pair(&Schedule::Interval { secs: 86400 }).0,
            "EVERY 1 DAY"
        );
        tr::activate(tr::UiLang::Ko);
    }
}
