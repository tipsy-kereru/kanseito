//! 시간 피커(`UC-18` 카운트다운/반복, `UC-18b` 알람) 순수 파싱·포맷·휠 스텝·초기값 복원 상태(N12 요구 7).
//!
//! 단일 규약(`N12D-R1-4`):
//! - 열릴 때 초기 문자열(`saved_when`)을 보관한다.
//! - 팝오버 안의 조작(휠·▲▼·↑↓·프리셋·오전/오후)은 미리보기 드래프트만 바꾼다.
//! - `적용`/`Enter` → 합계 > 0이면 포맷 문자열 확정 후 피커만 닫음(폼 저장 금지).
//! - `취소`/`Esc`/바깥 클릭 → `saved_when` 복원 후 닫음.
//! - 입력 칸 직접 타이핑 → 유효하면 피커 드래프트에 즉시 양방향 동기화.

use seal_timer::cli::{parse_at, parse_duration};

/// 카운트다운·반복 빠른 선택 프리셋 6종(UC-18).
pub const DURATION_PRESETS: [u64; 6] = [60, 300, 600, 900, 1800, 3600];

/// 카운트다운·반복 시간 피커 드래프트(시 0–23, 분 0–59, 초 0–59).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DurationDraft {
    pub hours: u8,
    pub mins: u8,
    pub secs: u8,
}

impl DurationDraft {
    pub fn from_secs(total: u64) -> Self {
        let clamped = total.min(23 * 3600 + 59 * 60 + 59);
        let hours = (clamped / 3600) as u8;
        let mins = ((clamped % 3600) / 60) as u8;
        let secs = (clamped % 60) as u8;
        Self { hours, mins, secs }
    }

    pub fn total_secs(&self) -> u64 {
        u64::from(self.hours) * 3600 + u64::from(self.mins) * 60 + u64::from(self.secs)
    }

    pub fn is_valid(&self) -> bool {
        self.total_secs() > 0
    }

    /// `5m`, `1h30m`, `30s`, 합계 0이면 `"0s"`.
    pub fn format(&self) -> String {
        let mut out = String::new();
        if self.hours > 0 {
            out.push_str(&format!("{}h", self.hours));
        }
        if self.mins > 0 {
            out.push_str(&format!("{}m", self.mins));
        }
        if self.secs > 0 {
            out.push_str(&format!("{}s", self.secs));
        }
        if out.is_empty() {
            "0s".to_string()
        } else {
            out
        }
    }

    /// 입력 칸 문자열(`5m`, `1h30m`, `30s`, `0s` 등)을 드래프트로 해석한다.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        if s.eq_ignore_ascii_case("0s")
            || s.eq_ignore_ascii_case("0m")
            || s.eq_ignore_ascii_case("0h")
        {
            return Some(Self::default());
        }
        let secs = parse_duration(s).ok()?;
        Some(Self::from_secs(secs))
    }

    pub fn step_hours(&mut self, delta: i32) {
        self.hours = (i32::from(self.hours) + delta).rem_euclid(24) as u8;
    }

    pub fn step_mins(&mut self, delta: i32) {
        self.mins = (i32::from(self.mins) + delta).rem_euclid(60) as u8;
    }

    pub fn step_secs(&mut self, delta: i32) {
        self.secs = (i32::from(self.secs) + delta).rem_euclid(60) as u8;
    }

    pub fn prev_next(val: u8, max: u8) -> (u8, u8) {
        let prev = (i32::from(val) - 1).rem_euclid(i32::from(max)) as u8;
        let next = (i32::from(val) + 1).rem_euclid(i32::from(max)) as u8;
        (prev, next)
    }
}

/// 알람 시각 피커 드래프트(24시간 내부 표현 0–23, 분 0–59, 오전·오후/24시간 보기 전환).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlarmDraft {
    pub hour24: u8,
    pub min: u8,
    pub mode24: bool,
}

impl Default for AlarmDraft {
    fn default() -> Self {
        Self {
            hour24: 9,
            min: 0,
            mode24: false,
        }
    }
}

impl AlarmDraft {
    pub fn format(&self) -> String {
        format!("{:02}:{:02}", self.hour24, self.min)
    }

    pub fn parse(raw: &str, mode24: bool) -> Option<Self> {
        let t = parse_at(raw.trim()).ok()?;
        Some(Self {
            hour24: t.hour() as u8,
            min: t.minute() as u8,
            mode24,
        })
    }

    pub fn is_pm(&self) -> bool {
        self.hour24 >= 12
    }

    pub fn set_pm(&mut self, pm: bool) {
        if pm && self.hour24 < 12 {
            self.hour24 += 12;
        } else if !pm && self.hour24 >= 12 {
            self.hour24 -= 12;
        }
    }

    pub fn display_hour(&self) -> u8 {
        if self.mode24 {
            self.hour24
        } else {
            let h = self.hour24 % 12;
            if h == 0 { 12 } else { h }
        }
    }

    /// 휠 이웃 값(이전, 현재, 다음) — 12시간 모드에서는 01–12, 24시간 모드에서는 00–23.
    pub fn hour_wheel(&self) -> (u8, u8, u8) {
        let cur = self.display_hour();
        if self.mode24 {
            let prev = (i32::from(cur) - 1).rem_euclid(24) as u8;
            let next = (i32::from(cur) + 1).rem_euclid(24) as u8;
            (prev, cur, next)
        } else {
            let prev = if cur == 1 { 12 } else { cur - 1 };
            let next = if cur == 12 { 1 } else { cur + 1 };
            (prev, cur, next)
        }
    }

    pub fn min_wheel(&self) -> (u8, u8, u8) {
        let (prev, next) = DurationDraft::prev_next(self.min, 60);
        (prev, self.min, next)
    }

    pub fn step_hour(&mut self, delta: i32) {
        self.hour24 = (i32::from(self.hour24) + delta).rem_euclid(24) as u8;
    }

    pub fn step_min(&mut self, delta: i32) {
        self.min = (i32::from(self.min) + delta).rem_euclid(60) as u8;
    }
}

/// 팝오버의 열림·초기값 보관·적용/취소 복원 상태 머신(순수 로직 단위 테스트용 겸용).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickerSession {
    pub open: bool,
    pub saved_when: String,
    pub duration: DurationDraft,
    pub alarm: AlarmDraft,
}

impl PickerSession {
    /// 팝오버 열기: 현재 입력 칸 값을 보관하고 드래프트를 동기화한다.
    pub fn open_with(&mut self, current_when: &str, is_alarm: bool) {
        self.saved_when = current_when.to_string();
        if is_alarm {
            self.alarm = AlarmDraft::parse(current_when, self.alarm.mode24).unwrap_or(AlarmDraft {
                mode24: self.alarm.mode24,
                ..AlarmDraft::default()
            });
        } else {
            self.duration = DurationDraft::parse(current_when).unwrap_or_default();
        }
        self.open = true;
    }

    /// 입력 칸 직접 타이핑 양방향 동기화. 유효한 값이면 드래프트와 보관값을 함께 갱신한다.
    pub fn sync_from_text(&mut self, text: &str, is_alarm: bool) {
        if is_alarm {
            if let Some(a) = AlarmDraft::parse(text, self.alarm.mode24) {
                self.alarm = a;
                self.saved_when = a.format();
            }
        } else if let Some(d) = DurationDraft::parse(text) {
            self.duration = d;
            if d.is_valid() {
                self.saved_when = d.format();
            }
        }
    }

    /// 적용(`적용`/`Enter`): 유효하면 입력 칸에 확정할 문자열을 돌려주고 피커만 닫는다.
    /// 카운트다운/반복 합계가 `0s`이면 `None`을 돌려주고 피커를 유지한다.
    pub fn commit(&mut self, is_alarm: bool) -> Option<String> {
        if is_alarm {
            let out = self.alarm.format();
            self.saved_when = out.clone();
            self.open = false;
            Some(out)
        } else {
            if !self.duration.is_valid() {
                return None;
            }
            let out = self.duration.format();
            self.saved_when = out.clone();
            self.open = false;
            Some(out)
        }
    }

    /// 취소(`취소`/`Esc`/바깥 클릭): 초기값 문자열로 복원하고 피커를 닫는다.
    pub fn cancel(&mut self, is_alarm: bool) -> String {
        let restored = self.saved_when.clone();
        if is_alarm {
            if let Some(a) = AlarmDraft::parse(&restored, self.alarm.mode24) {
                self.alarm = a;
            }
        } else if let Some(d) = DurationDraft::parse(&restored) {
            self.duration = d;
        }
        self.open = false;
        restored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_parse_format_and_zero_guard() {
        assert_eq!(
            DurationDraft::parse("1h30m"),
            Some(DurationDraft {
                hours: 1,
                mins: 30,
                secs: 0
            })
        );
        assert_eq!(DurationDraft::from_secs(5400).format(), "1h30m");
        assert_eq!(DurationDraft::from_secs(300).format(), "5m");
        assert_eq!(DurationDraft::from_secs(30).format(), "30s");
        let zero = DurationDraft::from_secs(0);
        assert_eq!(zero.format(), "0s");
        assert!(!zero.is_valid());
        assert_eq!(DurationDraft::parse("0s"), Some(zero));
        assert_eq!(DurationDraft::parse("not-a-dur"), None);
    }

    #[test]
    fn duration_steps_wrap_around() {
        let mut d = DurationDraft {
            hours: 0,
            mins: 0,
            secs: 0,
        };
        d.step_hours(-1);
        assert_eq!(d.hours, 23);
        d.step_hours(1);
        assert_eq!(d.hours, 0);
        d.step_mins(-1);
        assert_eq!(d.mins, 59);
        d.step_secs(1);
        assert_eq!(d.secs, 1);
    }

    #[test]
    fn alarm_12h_24h_and_am_pm_toggle() {
        let mut a = AlarmDraft::parse("07:30", false).unwrap();
        assert!(!a.is_pm());
        assert_eq!(a.display_hour(), 7);
        assert_eq!(a.hour_wheel(), (6, 7, 8));
        a.set_pm(true);
        assert_eq!(a.format(), "19:30");
        assert!(a.is_pm());
        assert_eq!(a.display_hour(), 7);
        a.mode24 = true;
        assert_eq!(a.display_hour(), 19);
        assert_eq!(a.hour_wheel(), (18, 19, 20));
        // 자정 00:15 -> 12시간 표기 12, 오전.
        let m = AlarmDraft::parse("00:15", false).unwrap();
        assert!(!m.is_pm());
        assert_eq!(m.display_hour(), 12);
        assert_eq!(m.hour_wheel(), (11, 12, 1));
    }

    #[test]
    fn new_duration_starts_at_zero_until_a_time_is_selected() {
        let mut p = PickerSession::default();
        p.open_with("", false);
        assert_eq!(p.duration.total_secs(), 0);
        assert_eq!(p.commit(false), None);
        p.duration.step_mins(1);
        assert_eq!(p.commit(false).as_deref(), Some("1m"));
    }

    #[test]
    fn picker_session_commit_cancel_restore_and_zero_rejection() {
        let mut p = PickerSession::default();
        p.open_with("5m", false);
        assert!(p.open);
        assert_eq!(p.duration, DurationDraft::from_secs(300));
        // 조작 후 취소하면 초기값 "5m" 복원.
        p.duration = DurationDraft::from_secs(1800);
        assert_eq!(p.cancel(false), "5m");
        assert!(!p.open);
        assert_eq!(p.duration, DurationDraft::from_secs(300));

        // 0s이면 적용 거부(열림 유지).
        p.open_with("5m", false);
        p.duration = DurationDraft::from_secs(0);
        assert_eq!(p.commit(false), None);
        assert!(p.open);

        // 1h30m 적용 시 확정 후 닫힘.
        p.duration = DurationDraft::from_secs(5400);
        assert_eq!(p.commit(false), Some("1h30m".into()));
        assert!(!p.open);

        // 알람: 취소 시 초기값 복원, 적용 시 24시간 HH:MM 확정.
        p.open_with("07:30", true);
        p.alarm.set_pm(true);
        assert_eq!(p.cancel(true), "07:30");
        p.open_with("07:30", true);
        p.alarm.set_pm(true);
        p.alarm.step_min(15);
        assert_eq!(p.commit(true), Some("19:45".into()));
    }

    #[test]
    fn picker_syncs_bidirectionally_from_direct_typing() {
        let mut p = PickerSession::default();
        p.open_with("5m", false);
        p.sync_from_text("1h15m", false);
        assert_eq!(p.duration.format(), "1h15m");
        assert_eq!(p.saved_when, "1h15m");

        p.open_with("07:30", true);
        p.sync_from_text("21:05", true);
        assert_eq!(p.alarm.format(), "21:05");
        assert_eq!(p.saved_when, "21:05");
    }
}
