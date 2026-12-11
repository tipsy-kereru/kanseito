//! HUD 표시 규칙(순수 함수). 시안 `window.fmtRem`·`segH`·`meterBand`·`chevronOnce`·`mainSetup`과 같은 값을 낸다.

use std::ops::Range;

use jiff::Zoned;
use seal_timer::model::{Hash, MAX_RETRIES, Outcome, Phase};
use seal_timer::schedule::{Schedule, ScheduleKind, next_due};
use seal_timer::scheduler::{self, Notice, NoticeKind};
use seal_timer::settings::{KindNotify, NotifyMethod, Settings};
use seal_timer::store::{CommandSpec, HistoryEntry, Kind as HistoryKind, Timer};

use super::super::model::{self, Done};
use super::fonts::HudType;
use super::parts::ChevronKind;
use super::theme::opacity;

/// 남은 시간 표기 단위(UC-14) 및 실행 중 경과(UC-08).
pub const UNIT_MS: &str = "분 · 초";
pub const UNIT_HM: &str = "시간 · 분";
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
        return (format!("{:02}:{:02}", secs / 60, secs % 60), UNIT_MS);
    }
    let m = secs.div_ceil(60);
    (format!("{}:{:02}", m / 60, m % 60), UNIT_HM)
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
            UNIT_MS,
        );
    }
    let m = rem_ms.div_ceil(60_000);
    (format!("{}:{:02}", m / 60, m % 60), None, UNIT_HM)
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
        (1.0, "초")
    } else if period < 7_200 {
        (60.0, "분")
    } else if period < 172_800 {
        (3_600.0, "시간")
    } else {
        (86_400.0, "일")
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

/// 상세 우측 첫 번째 쌍(한글, 영문, 7세그 값).
pub fn period_pair(s: &Schedule) -> (&'static str, &'static str, String) {
    match s {
        Schedule::Interval { secs } => {
            if *secs >= 86_400 && secs.is_multiple_of(86_400) {
                ("주기", "EVERY DAY", (secs / 86_400).to_string())
            } else if *secs >= 3_600 && secs.is_multiple_of(3_600) {
                ("주기", "EVERY HR", (secs / 3_600).to_string())
            } else if *secs >= 60 && secs.is_multiple_of(60) {
                ("주기", "EVERY MIN", (secs / 60).to_string())
            } else {
                ("주기", "EVERY SEC", secs.to_string())
            }
        }
        Schedule::Countdown { secs } => {
            if *secs >= 3_600 && secs.is_multiple_of(3_600) {
                ("기간", "HOURS", (secs / 3_600).to_string())
            } else if *secs >= 60 && secs.is_multiple_of(60) {
                ("기간", "MINUTES", (secs / 60).to_string())
            } else {
                ("기간", "SECONDS", secs.to_string())
            }
        }
        Schedule::Alarm { time, .. } => ("시각", "ALARM", time.strftime("%H:%M").to_string()),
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
        Schedule::Countdown { secs } => {
            format!("{} 후", model::fmt_secs(*secs).unwrap_or_default())
        }
        Schedule::Interval { secs } => format!("매 {}", model::fmt_secs(*secs).unwrap_or_default()),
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
            Done::Completed => "완료",
            Done::Missed => "완료(missed: 실행 없이 지나감)",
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
                unit: UNIT_ELAPSED,
                secs_to_fire,
                hot,
                needs_1s: true,
                next_hms,
                sub_line: format!("{id} · {sched} · 실행 중 · {elapsed}초째"),
                status_tab,
                done: Done::No,
            }
        }
        Phase::Active => match next_due(t, now) {
            Some(n) => {
                let ms = n.duration_since(ts).as_millis().max(0) as u64;
                let s = ms / 1000;
                let (v, _, u) = fmt_rem_ms(ms);
                let hot = is_hot(Phase::Active, Some(s));
                // N10b-R1-3: 5분 초과는 1분 단위(분 올림)로 표기해 0.5초 폴링마다 행이 매 초 재렌더되지 않게 한다.
                let next_part = if ms > 300_000 {
                    let mins = ms.div_ceil(60_000);
                    let dur = model::fmt_secs(mins * 60).unwrap_or_else(|| "곧".into());
                    format!("다음 발화까지 {dur} ({})", model::local(n, now))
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
                    sub_line: format!("{id} · {sched} · {next_part}"),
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
                sub_line: format!("{id} · {sched} · 다음 회차 없음"),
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
        (_, Some(Outcome::Success)) => ("성공", ChipTone::Done),
        (_, Some(Outcome::Notified)) => ("발화", ChipTone::Done),
        (_, Some(Outcome::Failed)) => ("실패", ChipTone::Danger),
        (_, Some(Outcome::TimedOut)) => ("타임아웃", ChipTone::Danger),
        (_, Some(Outcome::Lost)) => ("유실", ChipTone::Danger),
        (_, Some(Outcome::SkippedOverlap)) => ("건너뜀(실행 중)", ChipTone::Amber),
        (_, Some(Outcome::SkippedRetrying)) => ("건너뜀(재시도)", ChipTone::Amber),
        (HistoryKind::Missed, _) => ("놓침", ChipTone::AmberHollow),
        (HistoryKind::Demote, _) => ("검증 강등", ChipTone::Danger),
        (HistoryKind::Recover, _) => ("복구", ChipTone::Danger),
        (HistoryKind::Fire, None) => ("발화", ChipTone::Ink),
        (HistoryKind::Run, None) => ("실행", ChipTone::Ink),
        (HistoryKind::Reuse, _) => ("재사용", ChipTone::Ink),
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

/// UC-03/04: `model::build_add`·`model::build_spec` 오류 문자열을 어느 필드에 붙일지 분류한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormErrorField {
    Title,
    When,
    Command,
    Cwd,
    Timeout,
    General,
}

pub fn map_form_error(err: &str) -> FormErrorField {
    if err.starts_with("제목") {
        FormErrorField::Title
    } else if err.starts_with("시간:") || err.starts_with("간격:") || err.starts_with("시각:")
    {
        FormErrorField::When
    } else if err.starts_with("명령") {
        FormErrorField::Command
    } else if err.starts_with("작업 폴더:") {
        FormErrorField::Cwd
    } else if err.starts_with("타임아웃") {
        FormErrorField::Timeout
    } else {
        FormErrorField::General
    }
}

/// UC-10/11/11b: 발화·실패·결과 유실 팝업의 GIF·영문 부제·쉐브론 색·본문 글자 스타일 선택.
/// `scheduler.rs`는 결과 유실(`LOST_BODY`)도 `NoticeKind::Failed`로 보내므로 `notice.body == LOST_BODY`로 분기한다(R2-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupMeta {
    pub gif: &'static str,
    pub subtitle: &'static str,
    pub chevron: ChevronKind,
    pub body_type: HudType,
}

pub fn popup_meta(notice: &Notice) -> PopupMeta {
    match notice.kind {
        NoticeKind::Failed if notice.body == scheduler::LOST_BODY => PopupMeta {
            gif: "failed",
            subtitle: "PAUSED · LOST",
            chevron: ChevronKind::Fail,
            body_type: HudType::Ui,
        },
        NoticeKind::Failed => PopupMeta {
            gif: "failed",
            subtitle: "PAUSED · FAILED",
            chevron: ChevronKind::Fail,
            body_type: HudType::Ui,
        },
        NoticeKind::Fired | NoticeKind::Missed => PopupMeta {
            gif: "fired",
            subtitle: "FIRED",
            chevron: ChevronKind::Done,
            body_type: HudType::Body,
        },
    }
}

// ───── N12c 발화 알림 라우팅·상단 배너·테두리 글로우·개별 오버라이드 순수 규칙 ─────

/// 발화·실패·놓침 알림 하나에 대해 실제로 실행할 알림 채널 조합.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifyDispatch {
    /// `Fired`일 때만 `Some((종류, 소리 켜짐 여부))`. `Failed`/`Missed`는 `None`.
    pub sound_event: Option<(ScheduleKind, bool)>,
    pub banner: bool,
    pub edge_glow: bool,
    pub os_toast: bool,
    pub app_popup: bool,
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
                sound_event: Some((sk, eff.sound)),
                banner: eff.methods.contains(&NotifyMethod::Banner),
                edge_glow: eff.methods.contains(&NotifyMethod::EdgeGlow),
                os_toast: eff.methods.contains(&NotifyMethod::OsToast),
                app_popup: eff.methods.contains(&NotifyMethod::AppPopup),
            }
        }
        NoticeKind::Failed => NotifyDispatch {
            sound_event: None,
            banner: false,
            edge_glow: false,
            os_toast: true,
            app_popup: true,
        },
        NoticeKind::Missed => NotifyDispatch {
            sound_event: None,
            banner: false,
            edge_glow: false,
            os_toast: true,
            app_popup: false,
        },
    }
}

/// UC-19 상단 HUD 배너 치수·수명 상수.
pub const BANNER_W: f32 = 560.0;
pub const BANNER_H: f32 = 88.0;
pub const BANNER_TOP_OFFSET: f32 = 20.0;
pub const BANNER_SLOT_GAP: f32 = 10.0;
pub const MAX_BANNER_SLOTS: usize = 4;
pub const BANNER_TTL_SECS: u8 = 8;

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

/// UC-04/UC-21 폼의 현재 종류 기본값 요약 문구(예: `"반복 기본값: 소리 켬 · OS 알림 + 앱 팝업"`).
pub fn kind_default_summary(kind: ScheduleKind, kn: &KindNotify) -> String {
    let kind_ko = match kind {
        ScheduleKind::Countdown => "한 번",
        ScheduleKind::Interval => "반복",
        ScheduleKind::Alarm => "알람",
    };
    let sound_ko = if kn.sound { "소리 켬" } else { "소리 끔" };
    let methods: Vec<&'static str> = [
        (NotifyMethod::Banner, "상단 배너"),
        (NotifyMethod::EdgeGlow, "테두리 빛"),
        (NotifyMethod::OsToast, "OS 알림"),
        (NotifyMethod::AppPopup, "앱 팝업"),
    ]
    .into_iter()
    .filter(|(m, _)| kn.methods.contains(m))
    .map(|(_, l)| l)
    .collect();
    let methods_ko = if methods.is_empty() {
        "알림 방식 없음".to_string()
    } else {
        methods.join(" + ")
    };
    format!("{kind_ko} 기본값: {sound_ko} · {methods_ko}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use seal_timer::model::PauseReason;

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
        use seal_timer::model::TimerState;
        use seal_timer::store::CommandSpec;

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
            ("주기", "EVERY MIN", "10".into())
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
        assert_eq!(
            map_form_error(&build_add(&e_title).unwrap_err()),
            FormErrorField::Title
        );

        let mut e_ctrl = base(Kind::Interval);
        e_ctrl.title = "bad\x07title";
        assert_eq!(
            map_form_error(&build_add(&e_ctrl).unwrap_err()),
            FormErrorField::Title
        );

        let mut e_cd = base(Kind::Countdown);
        e_cd.when = "0s";
        assert_eq!(
            map_form_error(&build_add(&e_cd).unwrap_err()),
            FormErrorField::When
        );

        let mut e_iv = base(Kind::Interval);
        e_iv.when = "nope";
        assert_eq!(
            map_form_error(&build_add(&e_iv).unwrap_err()),
            FormErrorField::When
        );

        let mut e_al = base(Kind::Alarm);
        e_al.when = "7시반";
        assert_eq!(
            map_form_error(&build_add(&e_al).unwrap_err()),
            FormErrorField::When
        );

        assert_eq!(
            map_form_error(&build_spec("  ", "", "", 60).unwrap_err()),
            FormErrorField::Command
        );
        assert_eq!(
            map_form_error(&build_spec(&"x".repeat(8001), "", "", 60).unwrap_err()),
            FormErrorField::Command
        );
        assert_eq!(
            map_form_error(&build_spec("echo", "Z:/없는/경로/n10c", "", 60).unwrap_err()),
            FormErrorField::Cwd
        );
        assert_eq!(
            map_form_error(&build_spec("echo", "", "11m", 60).unwrap_err()),
            FormErrorField::Timeout
        );
        assert_eq!(
            map_form_error(&build_spec("echo", "", "abc", 60).unwrap_err()),
            FormErrorField::Timeout
        );

        let mut e_no_cmd = base(Kind::Countdown);
        e_no_cmd.timeout = "30s";
        assert_eq!(
            map_form_error(&build_add(&e_no_cmd).unwrap_err()),
            FormErrorField::General
        );
    }

    #[test]
    fn popup_meta_branches_on_fired_failed_and_lost_body() {
        let fired = Notice {
            title: "아침알림".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Alarm),
            notify_override: Default::default(),
        };
        assert_eq!(
            popup_meta(&fired),
            PopupMeta {
                gif: "fired",
                subtitle: "FIRED",
                chevron: ChevronKind::Done,
                body_type: HudType::Body,
            }
        );

        let failed = Notice {
            title: "백업".into(),
            body: scheduler::FAILED_BODY.into(),
            kind: NoticeKind::Failed,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: Default::default(),
        };
        assert_eq!(
            popup_meta(&failed),
            PopupMeta {
                gif: "failed",
                subtitle: "PAUSED · FAILED",
                chevron: ChevronKind::Fail,
                body_type: HudType::Ui,
            }
        );

        let lost = Notice {
            title: "상태확인".into(),
            body: scheduler::LOST_BODY.into(),
            kind: NoticeKind::Failed,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: Default::default(),
        };
        assert_eq!(
            popup_meta(&lost),
            PopupMeta {
                gif: "failed",
                subtitle: "PAUSED · LOST",
                chevron: ChevronKind::Fail,
                body_type: HudType::Ui,
            }
        );
    }

    #[test]
    fn notify_dispatch_combines_methods_and_preserves_failed_missed_invariants() {
        use seal_timer::settings::NotifyOverride;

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
            title: "카운트다운".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Countdown),
            notify_override: NotifyOverride::default(),
        };
        assert_eq!(
            resolve_notify_dispatch(&all4, &cfg),
            NotifyDispatch {
                sound_event: Some((ScheduleKind::Countdown, true)),
                banner: true,
                edge_glow: true,
                os_toast: true,
                app_popup: true,
            }
        );

        // 0종(무음 + 무알림)
        let none0 = Notice {
            title: "조용한 반복".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: NotifyOverride::default(),
        };
        assert_eq!(
            resolve_notify_dispatch(&none0, &cfg),
            NotifyDispatch {
                sound_event: Some((ScheduleKind::Interval, false)),
                banner: false,
                edge_glow: false,
                os_toast: false,
                app_popup: false,
            }
        );

        // 개별 오버라이드가 종류 기본값을 덮어씀
        let ov = Notice {
            title: "반복 오버라이드".into(),
            body: scheduler::FIRED_BODY.into(),
            kind: NoticeKind::Fired,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: NotifyOverride {
                sound: Some(true),
                methods: Some([NotifyMethod::Banner, NotifyMethod::EdgeGlow].into()),
            },
        };
        assert_eq!(
            resolve_notify_dispatch(&ov, &cfg),
            NotifyDispatch {
                sound_event: Some((ScheduleKind::Interval, true)),
                banner: true,
                edge_glow: true,
                os_toast: false,
                app_popup: false,
            }
        );

        // 보안 불변식: Failed는 설정/오버라이드가 모두 꺼져 있어도 항상 OS 토스트 + 앱 팝업!
        let silent_ov = NotifyOverride {
            sound: Some(false),
            methods: Some(Default::default()),
        };
        for body in [scheduler::FAILED_BODY, scheduler::LOST_BODY] {
            let failed = Notice {
                title: "실패".into(),
                body: body.into(),
                kind: NoticeKind::Failed,
                schedule_kind: Some(ScheduleKind::Interval),
                notify_override: silent_ov.clone(),
            };
            assert_eq!(
                resolve_notify_dispatch(&failed, &cfg),
                NotifyDispatch {
                    sound_event: None,
                    banner: false,
                    edge_glow: false,
                    os_toast: true,
                    app_popup: true,
                }
            );
        }

        // 보안 불변식: Missed는 설정/오버라이드와 무관하게 항상 OS 토스트!
        let missed = Notice {
            title: "놓침".into(),
            body: scheduler::MISSED_BODY.into(),
            kind: NoticeKind::Missed,
            schedule_kind: Some(ScheduleKind::Interval),
            notify_override: silent_ov,
        };
        assert_eq!(
            resolve_notify_dispatch(&missed, &cfg),
            NotifyDispatch {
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
    fn kind_default_summary_formats_korean_labels() {
        let kn = KindNotify::default();
        assert_eq!(
            kind_default_summary(ScheduleKind::Interval, &kn),
            "반복 기본값: 소리 켬 · OS 알림 + 앱 팝업"
        );
        let silent = KindNotify {
            sound: false,
            methods: Default::default(),
        };
        assert_eq!(
            kind_default_summary(ScheduleKind::Alarm, &silent),
            "알람 기본값: 소리 끔 · 알림 방식 없음"
        );
    }
}
