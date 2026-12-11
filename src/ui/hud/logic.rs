//! HUD 표시 규칙(순수 함수). 시안 `window.fmtRem`·`segH`·`meterBand`·`chevronOnce`·`mainSetup`과 같은 값을 낸다.

use seal_timer::model::Phase;

/// 남은 시간 표기 단위(UC-14).
pub const UNIT_MS: &str = "분 · 초";
pub const UNIT_HM: &str = "시간 · 분";

/// UC-14: 5분(300초) 이하면 분:초(1초 단위), 넘으면 시:분(분 올림: 5:01–6:00 → 0:06).
pub fn fmt_rem(secs: u64) -> (String, &'static str) {
    if secs <= 300 {
        return (format!("{}:{:02}", secs / 60, secs % 60), UNIT_MS);
    }
    let m = secs.div_ceil(60);
    (format!("{}:{:02}", m / 60, m % 60), UNIT_HM)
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

#[cfg(test)]
mod tests {
    use super::*;
    use seal_timer::model::PauseReason;

    #[test]
    fn fmt_rem_switches_at_five_minutes() {
        assert_eq!(fmt_rem(300), ("5:00".into(), UNIT_MS));
        assert_eq!(fmt_rem(301), ("0:06".into(), UNIT_HM));
        assert_eq!(fmt_rem(360), ("0:06".into(), UNIT_HM));
        assert_eq!(fmt_rem(361), ("0:07".into(), UNIT_HM));
        assert_eq!(fmt_rem(299), ("4:59".into(), UNIT_MS));
    }

    #[test]
    fn fmt_rem_minute_and_second_boundaries() {
        assert_eq!(fmt_rem(61), ("1:01".into(), UNIT_MS));
        assert_eq!(fmt_rem(60), ("1:00".into(), UNIT_MS));
        assert_eq!(fmt_rem(59), ("0:59".into(), UNIT_MS));
        assert_eq!(fmt_rem(0), ("0:00".into(), UNIT_MS));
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
}
