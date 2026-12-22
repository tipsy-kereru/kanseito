//! 관제 스냅샷·요청·입력 검증. GPUI 없이 시험하는 순수 함수.

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use kanseito::network::{PROFILE_LIMIT, RESERVED_PROFILES, link::allowed_ip, valid_profile_hours};
use kanseito::settings::AlertStyle;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::net::SocketAddr;

/// null과 누락을 기본값으로 읽는다.
fn nd<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// 시각 오차 경고 기준(초).
pub const SKEW_WARN: i64 = 60;
/// 제목·메시지 최대 글자 수.
pub const TEXT_MAX: usize = 200;
/// 관리 반복 최소 간격(초).
pub const EVERY_MIN: u64 = 60;
/// 위임 권한 목록(계획 5절).
pub const RIGHTS: [&str; 8] = [
    "read",
    "content.read",
    "schedule.write",
    "schedule.delete",
    "notify.send",
    "occurrence.release",
    "device.manage",
    "audit.read",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ack {
    Normal,
    Pin,
    Server,
}

impl Ack {
    pub const ALL: [Ack; 3] = [Ack::Normal, Ack::Pin, Ack::Server];
    pub fn key(self) -> &'static str {
        match self {
            Ack::Normal => "normal",
            Ack::Pin => "pin",
            Ack::Server => "server",
        }
    }
    pub fn parse(s: &str) -> Option<Ack> {
        Ack::ALL.into_iter().find(|a| a.key() == s)
    }
}

/// 듣고 있는 접속 주소. 없거나 빈 문자열이면 `None`(바닥글의 문구와 상태 표시가 같은 판정을 쓴다).
pub fn listening_bind(bind: &Option<String>) -> Option<&str> {
    bind.as_deref().filter(|b| !b.is_empty())
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(default)]
    pub bind: Option<String>,
    pub mdns: Option<bool>,
    #[serde(default, deserialize_with = "nd")]
    pub devices: Vec<Device>,
    #[serde(default, deserialize_with = "nd")]
    pub schedules: Vec<Schedule>,
    #[serde(default, deserialize_with = "nd")]
    pub occurrences: Vec<Occurrence>,
    #[serde(default, deserialize_with = "nd")]
    pub pending: Vec<Pending>,
    #[serde(default)]
    pub invites: Vec<Invite>,
    #[serde(default, deserialize_with = "nd")]
    pub profiles: Vec<Profile>,
    #[serde(default, deserialize_with = "nd")]
    pub paused: bool,
    #[serde(default, deserialize_with = "nd")]
    pub audit: Vec<Audit>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    #[serde(default, deserialize_with = "nd")]
    pub id: String,
    pub link_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub tz: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub modes: Vec<String>,
    #[serde(default, deserialize_with = "nd")]
    pub online: bool,
    #[serde(default)]
    pub last_seen: Option<Timestamp>,
    #[serde(default, deserialize_with = "nd")]
    pub recent_sync: bool,
    #[serde(default, deserialize_with = "nd")]
    pub certificate_expired: bool,
    pub version: Option<u64>,
    pub applied: Option<u64>,
    pub suspended: Option<bool>,
    #[serde(default)]
    pub skew: Option<i64>,
    #[serde(default)]
    pub cached_until: Option<String>,
    #[serde(default)]
    pub last_rejection: Option<Rejection>,
    /// 기기 앱이 서버가 정한 알림 강도를 지원한다.
    #[serde(default)]
    pub alert: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Rejection {
    pub at: String,
    pub code: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Never,
    Online,
    Offline,
    Suspended,
}

impl Device {
    pub fn label(&self) -> &str {
        self.name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&self.id)
    }
    pub fn link(&self) -> Link {
        match (self.suspended, self.last_seen, self.online) {
            (Some(true), _, _) => Link::Suspended,
            (_, None, _) => Link::Never,
            (Some(false), Some(_), true) => Link::Online,
            _ => Link::Offline,
        }
    }
    pub fn synced(&self) -> bool {
        self.link() == Link::Online && self.recent_sync
    }
    /// 서버 버전을 기기가 아직 적용하지 않음.
    pub fn pending_apply(&self) -> bool {
        self.applied.zip(self.version).is_none_or(|(a, v)| a < v)
    }
    pub fn skew_warn(&self) -> Option<i64> {
        self.skew.filter(|s| s.abs() >= SKEW_WARN)
    }
    pub fn allows(&self, ack: Ack) -> bool {
        self.modes.iter().any(|m| m == ack.key())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    #[serde(default, deserialize_with = "nd")]
    pub id: String,
    #[serde(default, deserialize_with = "nd")]
    pub device_id: String,
    #[serde(default, deserialize_with = "nd")]
    pub title: String,
    #[serde(default, deserialize_with = "nd")]
    pub message: String,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub days: Vec<u8>,
    #[serde(default)]
    pub tz: Option<String>,
    #[serde(default)]
    pub in_seconds: Option<u64>,
    #[serde(default)]
    pub every: Option<u64>,
    #[serde(default, deserialize_with = "nd")]
    pub ack: String,
    #[serde(default, deserialize_with = "nd")]
    pub revision: u64,
    #[serde(default, deserialize_with = "nd")]
    pub paused: bool,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub alert: Option<AlertStyle>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repeat {
    Daily,
    Weekdays,
    Weekend,
    Days(Vec<u8>),
    OnceAt,
    In(u64),
    Every(u64),
}

impl Schedule {
    pub fn one_shot(&self) -> bool {
        self.every.is_none() && self.days.is_empty()
    }

    pub fn repeat(&self) -> Repeat {
        if let Some(s) = self.every {
            return Repeat::Every(s);
        }
        if let Some(s) = self.in_seconds {
            return Repeat::In(s);
        }
        let mut d = self.days.clone();
        d.sort_unstable();
        d.dedup();
        match d.as_slice() {
            [] => Repeat::OnceAt,
            [1, 2, 3, 4, 5, 6, 7] => Repeat::Daily,
            [1, 2, 3, 4, 5] => Repeat::Weekdays,
            [6, 7] => Repeat::Weekend,
            _ => Repeat::Days(d),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Displayed,
    Decided,
    Closed,
    Skipped,
    Failed,
    Missed,
    Unknown,
}

impl State {
    pub fn parse(s: &str) -> State {
        match s {
            "queued" => State::Queued,
            "displayed" => State::Displayed,
            "decided" => State::Decided,
            "closed" => State::Closed,
            "skipped" => State::Skipped,
            "failed" => State::Failed,
            "missed" => State::Missed,
            _ => State::Unknown,
        }
    }
    /// 아직 판정이 끝나지 않은 표시 회차.
    pub fn open(self) -> bool {
        matches!(self, State::Displayed | State::Decided)
    }

    pub fn ended(self) -> bool {
        matches!(
            self,
            Self::Closed | Self::Skipped | Self::Failed | Self::Missed
        )
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Occurrence {
    #[serde(default, deserialize_with = "nd")]
    pub id: String,
    #[serde(default, deserialize_with = "nd")]
    pub assignment_id: String,
    #[serde(default, deserialize_with = "nd")]
    pub device_id: String,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub title: String,
    #[serde(default, deserialize_with = "nd")]
    pub message: String,
    #[serde(default, deserialize_with = "nd")]
    pub ack: String,
    #[serde(default, deserialize_with = "nd")]
    pub version: u64,
    #[serde(default, deserialize_with = "nd")]
    pub state: String,
    #[serde(default)]
    pub by: Option<String>,
    pub reminded: Option<bool>,
    #[serde(default)]
    pub immediate: bool,
    #[serde(default)]
    pub applied: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemindBlock {
    NotDisplayed,
    Reminded,
    Unknown,
    Disconnected(Link),
    NoSync,
}

impl Occurrence {
    pub fn remind_block(&self, dev: &Device, current: bool) -> Option<RemindBlock> {
        if self.state() != State::Displayed {
            return Some(RemindBlock::NotDisplayed);
        }
        if self.reminded == Some(true) {
            return Some(RemindBlock::Reminded);
        }
        if !current
            || self.reminded.is_none()
            || dev.suspended.is_none()
            || dev.version.is_none()
            || dev.applied.is_none()
            || self.id.is_empty()
            || self.version == 0
            || dev.id.is_empty()
            || self.device_id != dev.id
        {
            return Some(RemindBlock::Unknown);
        }
        if dev.link() != Link::Online {
            return Some(RemindBlock::Disconnected(dev.link()));
        }
        (!dev.synced()).then_some(RemindBlock::NoSync)
    }
    pub fn state(&self) -> State {
        State::parse(&self.state)
    }
    pub fn ack(&self) -> Option<Ack> {
        Ack::parse(&self.ack)
    }
    pub fn when(&self) -> Option<Timestamp> {
        self.at.as_deref().and_then(|s| s.parse().ok())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    #[serde(default, deserialize_with = "nd")]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub modes: Vec<String>,
    #[serde(default)]
    pub tz: Option<String>,
    #[serde(default)]
    pub fingerprint: Option<String>,
    pub requested_at: Option<i64>,
    pub last_poll: Option<i64>,
    pub responding: Option<bool>,
    pub remaining_secs: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default, deserialize_with = "nd")]
    pub name: String,
    #[serde(default, deserialize_with = "nd")]
    pub devices: Vec<String>,
    #[serde(default, deserialize_with = "nd")]
    pub rights: Vec<String>,
    #[serde(default, deserialize_with = "nd")]
    pub modes: Vec<String>,
    #[serde(default, deserialize_with = "nd")]
    pub start: u8,
    #[serde(default, deserialize_with = "nd")]
    pub end: u8,
    #[serde(default, deserialize_with = "nd")]
    pub limit: u32,
    #[serde(default)]
    pub expires: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub own_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileState {
    Active,
    Paused,
    Expired,
}

impl Profile {
    pub fn state(&self, paused: bool, now: Timestamp) -> ProfileState {
        let expired = self
            .expires
            .as_deref()
            .and_then(|s| s.parse::<Timestamp>().ok())
            .is_some_and(|t| t <= now);
        match (expired, paused) {
            (true, _) => ProfileState::Expired,
            (false, true) => ProfileState::Paused,
            (false, false) => ProfileState::Active,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Audit {
    #[serde(default, deserialize_with = "nd")]
    pub op: String,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub result: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Actor {
    Operator,
    User,
    Agent(String),
    Unknown,
}

pub fn actor(by: Option<&str>) -> Actor {
    match by.unwrap_or("") {
        "" => Actor::Unknown,
        "operator" => Actor::Operator,
        "user" => Actor::User,
        a => Actor::Agent(a.to_string()),
    }
}

/// 감사 결과는 형식이 정해지지 않아 한 줄 문자열로만 보여 준다.
pub fn result_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// 선택한 회차도 닫히거나 예정 시각이 지나면 현재 알림으로 표시하지 않는다.
pub fn current<'a>(
    occ: &'a [Occurrence],
    device: &str,
    now: Timestamp,
    selected: Option<&str>,
    schedule: Option<&str>,
) -> Option<&'a Occurrence> {
    occ.iter()
        .filter(|o| o.device_id == device)
        .filter_map(|o| {
            let at = match o.state() {
                State::Queued if schedule.is_none_or(|id| o.assignment_id == id) => {
                    o.when().filter(|&t| t > now)?
                }
                state if state.open() => o.when().unwrap_or(Timestamp::MAX),
                _ => return None,
            };
            Some((o, at))
        })
        .min_by_key(|(o, at)| {
            (
                Some(o.id.as_str()) != selected,
                schedule.is_some_and(|id| o.assignment_id != id),
                !o.state().open(),
                *at,
            )
        })
        .map(|(o, _)| o)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchedState {
    Paused,
    AwaitAck,
    AwaitRelease,
    Releasing,
    Delivering,
    Applied,
    Ended(State),
    NoRecord,
}

pub fn sched_state(s: &Schedule, dev: Option<&Device>, occ: &[Occurrence]) -> SchedState {
    if s.paused {
        return SchedState::Paused;
    }
    let mut applied = None;
    let mut ended = None;
    let mut queued = false;
    for o in occ
        .iter()
        .filter(|o| o.assignment_id == s.id && o.device_id == s.device_id)
    {
        match o.state() {
            State::Decided => return SchedState::Releasing,
            State::Displayed if o.ack() == Some(Ack::Server) => return SchedState::AwaitRelease,
            State::Displayed => return SchedState::AwaitAck,
            State::Queued => {
                queued = true;
                *applied.get_or_insert(true) &= o.applied;
            }
            state if state.ended() => {
                if state == State::Skipped {
                    *applied.get_or_insert(true) &= o.applied;
                }
                // 편집으로 취소된 옛 회차보다 현재 예약의 실제 결과를 우선한다.
                if o.version >= s.revision && (ended.is_none() || state != State::Skipped) {
                    ended = Some(state);
                }
            }
            _ => {}
        }
    }
    // 관제 스냅샷의 종료 이력은 기기당 64건이다. 기기 동기화만으로 과거 결과를 추정하지 않는다.
    if s.one_shot() && !queued {
        return ended.map_or(SchedState::NoRecord, SchedState::Ended);
    }
    if applied.unwrap_or_else(|| dev.is_some_and(|d| !d.pending_apply())) {
        SchedState::Applied
    } else {
        SchedState::Delivering
    }
}

// ───── 입력 검증 ─────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextError {
    Empty,
    TooLong,
    MultiLine,
    Control,
}

/// 일반 텍스트 한 줄, 최대 200자, 제어·방향 조작 문자 금지.
pub fn check_text(s: &str) -> Result<&str, TextError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(TextError::Empty);
    }
    if s.chars().any(|c| c == '\n' || c == '\r') {
        return Err(TextError::MultiLine);
    }
    let bidi = |c: char| matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    if s.chars().any(|c| c.is_control() || bidi(c)) {
        return Err(TextError::Control);
    }
    if s.chars().count() > TEXT_MAX {
        return Err(TextError::TooLong);
    }
    Ok(s)
}

/// `HH:MM`(24시간).
pub fn parse_hhmm(s: &str) -> Option<(u8, u8)> {
    let (h, m) = s.trim().split_once(':')?;
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    if h.is_empty() || h.len() > 2 || m.len() != 2 || !digits(h) || !digits(m) {
        return None;
    }
    let (h, m): (u8, u8) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// `90`(분), `45s`, `30m`, `2h`, `1h30m`. 0과 넘침은 거부.
pub fn parse_duration(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse::<u64>().ok()?.checked_mul(60).filter(|&v| v > 0);
    }
    let (mut total, mut num, mut last) = (0u64, String::new(), 4u8);
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let (rank, mul) = match c {
            'h' => (1, 3600),
            'm' => (2, 60),
            's' => (3, 1),
            _ => return None,
        };
        // 단위는 h → m → s 순서로 한 번씩.
        if num.is_empty() || (last != 4 && rank <= last) {
            return None;
        }
        total = total.checked_add(num.parse::<u64>().ok()?.checked_mul(mul)?)?;
        num.clear();
        last = rank;
    }
    (num.is_empty() && total > 0).then_some(total)
}

pub fn tz_ok(tz: &str) -> bool {
    !tz.trim().is_empty() && TimeZone::get(tz.trim()).is_ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Alarm,
    Once,
    Every,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftError {
    NoTarget,
    Title(TextError),
    Message(TextError),
    At,
    Tz,
    Days,
    Duration,
    TooFrequent,
    Ack,
    Alert,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub targets: Vec<String>,
    pub title: String,
    pub message: String,
    pub kind: Kind,
    pub at: String,
    pub tz: String,
    pub days: Vec<u8>,
    pub dur: String,
    pub ack: Ack,
    /// `None`은 기기 설정을 따른다.
    pub alert: Option<AlertStyle>,
}

/// 선택한 확인 방식을 허용하지 않는 대상 기기 이름.
pub fn ack_blockers(ack: Ack, targets: &[String], devices: &[Device]) -> Vec<String> {
    blockers(targets, devices, |d| d.allows(ack))
}

/// 서버가 정한 알림 강도를 지원하지 않는 대상 기기 이름.
pub fn alert_blockers(targets: &[String], devices: &[Device]) -> Vec<String> {
    blockers(targets, devices, |d| d.alert)
}

fn blockers(targets: &[String], devices: &[Device], ok: impl Fn(&Device) -> bool) -> Vec<String> {
    targets
        .iter()
        .filter_map(|id| match devices.iter().find(|d| &d.id == id) {
            Some(d) if ok(d) => None,
            Some(d) => Some(d.label().to_string()),
            None => Some(id.clone()),
        })
        .collect()
}

impl Draft {
    /// `schedule.add`·`preview` 본문(op 제외). 없는 키는 넣지 않는다.
    pub fn payload(&self, devices: &[Device]) -> Result<Map<String, Value>, DraftError> {
        let mut m = Map::new();
        match self.targets.as_slice() {
            [] => return Err(DraftError::NoTarget),
            [one] => {
                m.insert("device".into(), json!(one));
            }
            many => {
                m.insert("devices".into(), json!(many));
            }
        }
        let title = check_text(&self.title).map_err(DraftError::Title)?;
        let message = check_text(&self.message).map_err(DraftError::Message)?;
        m.insert("title".into(), json!(title));
        m.insert("message".into(), json!(message));
        match self.kind {
            Kind::Alarm => {
                let (h, mi) = parse_hhmm(&self.at).ok_or(DraftError::At)?;
                if !tz_ok(&self.tz) {
                    return Err(DraftError::Tz);
                }
                let mut days = self.days.clone();
                days.sort_unstable();
                days.dedup();
                if days.iter().any(|d| !(1..=7).contains(d)) {
                    return Err(DraftError::Days);
                }
                m.insert("at".into(), json!(format!("{h:02}:{mi:02}")));
                // An empty selection explicitly clears a previous repeat when editing.
                m.insert("days".into(), json!(days));
                m.insert("tz".into(), json!(self.tz.trim()));
            }
            Kind::Once => {
                let s = parse_duration(&self.dur).ok_or(DraftError::Duration)?;
                m.insert("inSeconds".into(), json!(s));
            }
            Kind::Every => {
                let s = parse_duration(&self.dur).ok_or(DraftError::Duration)?;
                if s < EVERY_MIN {
                    return Err(DraftError::TooFrequent);
                }
                m.insert("every".into(), json!(s));
            }
        }
        if !ack_blockers(self.ack, &self.targets, devices).is_empty() {
            return Err(DraftError::Ack);
        }
        m.insert("ack".into(), json!(self.ack.key()));
        match self.alert {
            // 편집에서 기기 설정으로 되돌릴 수 있게 항상 적는다.
            None => {
                m.insert("tone".into(), json!("device"));
            }
            Some(_) if !alert_blockers(&self.targets, devices).is_empty() => {
                return Err(DraftError::Alert);
            }
            Some(s) => {
                m.insert("tone".into(), json!(s.tone));
                m.insert("screen".into(), json!(s.screen));
                m.insert("volume".into(), json!(s.volume));
            }
        }
        Ok(m)
    }

    /// 편집 시작값.
    pub fn from_schedule(s: &Schedule) -> Draft {
        let (kind, dur) = match (s.every, s.in_seconds) {
            (Some(e), _) => (Kind::Every, dur_text(e)),
            (None, Some(i)) => (Kind::Once, dur_text(i)),
            (None, None) => (Kind::Alarm, String::new()),
        };
        Draft {
            targets: vec![s.device_id.clone()],
            title: s.title.clone(),
            message: s.message.clone(),
            kind,
            at: s.at.clone().unwrap_or_default(),
            tz: s.tz.clone().unwrap_or_default(),
            days: s.days.clone(),
            dur,
            ack: Ack::parse(&s.ack).unwrap_or(Ack::Normal),
            alert: s.alert,
        }
    }
}

/// 초를 `1h30m` 꼴로(입력칸 왕복용).
pub fn dur_text(s: u64) -> String {
    let (h, m, sec) = (s / 3600, s % 3600 / 60, s % 60);
    let mut out = String::new();
    if h > 0 {
        out += &format!("{h}h");
    }
    if m > 0 {
        out += &format!("{m}m");
    }
    if sec > 0 || out.is_empty() {
        out += &format!("{sec}s");
    }
    out
}

/// 기기 시간대의 `YYYY-MM-DD HH:MM` → UTC RFC 3339.
pub fn parse_local(s: &str, tz: &str) -> Option<String> {
    let dt: DateTime = s.trim().replacen(' ', "T", 1).parse().ok()?;
    let z = dt.to_zoned(TimeZone::get(tz).ok()?).ok()?;
    Some(z.timestamp().to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindError {
    Format,
    Port,
    AllInterfaces,
    Public,
}

/// 사설 LAN·Tailscale 주소만. 최종 판정은 서버가 한다.
pub fn check_bind(s: &str) -> Result<String, BindError> {
    let mut addrs = Vec::new();
    for item in s.split(',').map(str::trim) {
        let (_, port) = item.rsplit_once(':').ok_or(BindError::Format)?;
        if port.parse::<u16>().map_err(|_| BindError::Port)? == 0 {
            return Err(BindError::Port);
        }
        let addr: SocketAddr = item.parse().map_err(|_| BindError::Format)?;
        if addr.ip().is_unspecified() {
            return Err(BindError::AllInterfaces);
        }
        if !allowed_ip(addr.ip()) {
            return Err(BindError::Public);
        }
        let addr = addr.to_string();
        if addrs.len() == 8 || addrs.contains(&addr) {
            return Err(BindError::Format);
        }
        addrs.push(addr);
    }
    Ok(addrs.join(","))
}

// ───── 자동화 프로필 ─────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileError {
    Name,
    Taken,
    NoDevice,
    NoRight,
    NoMode,
    Hours,
    Limit,
    Expiry,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileDraft {
    pub name: String,
    pub devices: Vec<String>,
    pub rights: Vec<String>,
    pub modes: Vec<String>,
    pub start: String,
    pub end: String,
    pub limit: String,
    pub days: String,
    pub own_only: bool,
}

impl Default for ProfileDraft {
    fn default() -> Self {
        ProfileDraft {
            name: String::new(),
            devices: Vec::new(),
            rights: vec!["read".into()],
            modes: vec![Ack::Normal.key().into()],
            start: "0".into(),
            end: "24".into(),
            limit: "6".into(),
            days: "30".into(),
            own_only: true,
        }
    }
}

impl ProfileDraft {
    pub fn spec(&self, taken: &[Profile], now: Timestamp) -> Result<Profile, ProfileError> {
        let name = self.name.trim();
        let name_ok = (1..=32).contains(&name.len())
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
        if !name_ok || RESERVED_PROFILES.contains(&name) {
            return Err(ProfileError::Name);
        }
        if taken.iter().any(|p| p.name == name) {
            return Err(ProfileError::Taken);
        }
        if self.devices.is_empty() {
            return Err(ProfileError::NoDevice);
        }
        if self.rights.is_empty() || self.rights.iter().any(|r| !RIGHTS.contains(&r.as_str())) {
            return Err(ProfileError::NoRight);
        }
        if self.modes.is_empty() || self.modes.iter().any(|m| Ack::parse(m).is_none()) {
            return Err(ProfileError::NoMode);
        }
        let start: u8 = self.start.trim().parse().map_err(|_| ProfileError::Hours)?;
        let end: u8 = self.end.trim().parse().map_err(|_| ProfileError::Hours)?;
        if !valid_profile_hours(start, end) {
            return Err(ProfileError::Hours);
        }
        let limit: u32 = self.limit.trim().parse().map_err(|_| ProfileError::Limit)?;
        if !PROFILE_LIMIT.contains(&limit) {
            return Err(ProfileError::Limit);
        }
        let days: i64 = self.days.trim().parse().map_err(|_| ProfileError::Expiry)?;
        if !(1..=365).contains(&days) {
            return Err(ProfileError::Expiry);
        }
        let expires = now
            .checked_add(jiff::SignedDuration::from_hours(days * 24))
            .map_err(|_| ProfileError::Expiry)?;
        let ordered = |v: &[String], all: &[&str]| -> Vec<String> {
            all.iter()
                .filter(|k| v.iter().any(|x| x == *k))
                .map(|k| k.to_string())
                .collect()
        };
        Ok(Profile {
            name: name.to_string(),
            devices: self.devices.clone(),
            rights: ordered(&self.rights, &RIGHTS),
            modes: ordered(&self.modes, &Ack::ALL.map(Ack::key)),
            start,
            end,
            limit,
            expires: Some(expires.to_string()),
            own_only: self.own_only,
        })
    }
}

/// 목록에서 값을 넣거나 뺀다.
pub fn toggle(v: &mut Vec<String>, key: &str) {
    if let Some(i) = v.iter().position(|x| x == key) {
        v.remove(i);
    } else {
        v.push(key.to_string());
    }
}

// ───── 요청 ─────

pub fn op(name: &str) -> Value {
    json!({ "op": name })
}

pub fn by_id(name: &str, id: &str) -> Value {
    json!({ "op": name, "id": id })
}

/// `occurrence.remind`·`skip`·`reveal`·`reissue`: 회차·기기·버전을 함께 묶는다.
pub fn occ_req(name: &str, o: &Occurrence) -> Value {
    json!({ "op": name, "id": o.id, "device": o.device_id, "ifVersion": o.version })
}

pub fn release(o: &Occurrence, reason: &str) -> Value {
    json!({ "op": "occurrence.release", "id": o.id, "device": o.device_id, "ifVersion": o.version, "reason": reason })
}

pub fn reschedule(o: &Occurrence, when: &str) -> Value {
    json!({ "op": "occurrence.reschedule", "id": o.id, "device": o.device_id, "ifVersion": o.version, "when": when })
}

/// `schedule.pause`·`resume`·`rm`.
pub fn sched_req(name: &str, s: &Schedule) -> Value {
    json!({ "op": name, "id": s.id, "ifVersion": s.revision })
}

pub fn rename(id: &str, name: &str) -> Value {
    json!({ "op": "device.rename", "id": id, "name": name })
}

pub fn bind(addr: &str) -> Value {
    json!({ "op": "bind", "name": addr })
}

pub fn profile_issue(p: &Profile) -> Value {
    json!({ "op": "profile.issue", "profileSpec": p })
}

pub fn with_op(name: &str, mut body: Map<String, Value>) -> Value {
    body.insert("op".into(), json!(name));
    Value::Object(body)
}

/// 정확히 네 자리 숫자만 PIN으로 받는다.
pub fn pin_of(v: &Value) -> Option<String> {
    let p = v.get("pin")?.as_str()?;
    (p.len() == 4 && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.to_string())
}

/// The console snapshot never contains the bearer URL.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Invite {
    pub id: String,
    pub expires: i64,
}

#[derive(Deserialize)]
pub struct CreatedLink {
    pub id: String,
    pub invite: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewTime {
    pub device: String,
    pub server: String,
}

pub fn preview_of(v: &Value) -> Option<Vec<PreviewTime>> {
    v.get("times")?
        .as_array()?
        .iter()
        .map(|t| {
            Some(PreviewTime {
                device: t.get("device")?.as_str()?.to_string(),
                server: t.get("server")?.as_str()?.to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_bind_is_not_listening() {
        assert_eq!(listening_bind(&None), None);
        assert_eq!(listening_bind(&Some(String::new())), None);
        assert_eq!(
            listening_bind(&Some("127.0.0.1:7443".into())),
            Some("127.0.0.1:7443")
        );
    }

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn occ(id: &str, dev: &str, at: &str, state: &str) -> Occurrence {
        Occurrence {
            id: id.into(),
            assignment_id: "as-1".into(),
            device_id: dev.into(),
            at: Some(at.into()),
            ack: "server".into(),
            version: 3,
            state: state.into(),
            ..Default::default()
        }
    }

    fn dev(id: &str, modes: &[&str]) -> Device {
        Device {
            id: id.into(),
            name: Some(format!("{id} name")),
            modes: modes.iter().map(|m| m.to_string()).collect(),
            suspended: Some(false),
            version: Some(1),
            applied: Some(1),
            ..Default::default()
        }
    }

    #[test]
    fn snapshot_tolerates_nulls_and_missing_fields() {
        let v = json!({
            "bind": null,
            "devices": [{"id":"pc-a","name":null,"tz":null,"modes":null,"online":null,"lastSeen":null,
                         "version":null,"applied":2,"suspended":false,"skew":-75,"cachedUntil":null}],
            "schedules": null,
            "occurrences": [{"id":"o1","assignmentId":"as-1","deviceId":"pc-a","at":"2026-12-15T09:00:00Z",
                             "state":"displayed","ack":"pin","version":2,"reminded":null,"by":null}],
            "pending": [{"id":"KITE-LIME-28","fingerprint":"ab:cd"}],
            "profiles": [{"name":"dinner","devices":["pc-a"],"rights":["read"],"modes":["normal"],
                          "start":17,"end":20,"limit":6,"expires":null,"ownOnly":true}],
            "paused": null,
            "audit": [{"op":"occurrence.remind","at":null,"by":"dinner","result":{"delivery":"pending"}}]
        });
        let s: Snapshot = serde_json::from_value(v).unwrap();
        assert_eq!(s.bind, None);
        let d = &s.devices[0];
        assert_eq!((d.label(), d.version, d.applied), ("pc-a", None, Some(2)));
        assert!(d.pending_apply());
        assert_eq!(d.skew_warn(), Some(-75));
        assert_eq!(d.link(), Link::Never);
        assert!(s.schedules.is_empty() && !s.paused);
        assert_eq!(s.occurrences[0].state(), State::Displayed);
        assert_eq!(s.occurrences[0].ack(), Some(Ack::Pin));
        assert_eq!(s.occurrences[0].reminded, None);
        assert_eq!(
            s.occurrences[0].remind_block(d, true),
            Some(RemindBlock::Unknown)
        );
        assert_eq!(s.profiles[0].start, 17);
        assert_eq!(result_text(&s.audit[0].result), r#"{"delivery":"pending"}"#);
        assert_eq!(
            actor(s.audit[0].by.as_deref()),
            Actor::Agent("dinner".into())
        );
        assert_eq!(actor(Some("operator")), Actor::Operator);
        assert_eq!(actor(None), Actor::Unknown);
    }

    #[test]
    fn device_link_and_skew_thresholds() {
        let mut d = dev("pc-a", &["normal"]);
        assert_eq!(d.link(), Link::Never);
        d.last_seen = Some(ts("2026-12-15T09:00:00Z"));
        assert_eq!(d.link(), Link::Offline);
        d.online = true;
        assert_eq!(d.link(), Link::Online);
        d.suspended = Some(true);
        assert_eq!(d.link(), Link::Suspended);
        d.skew = Some(59);
        assert_eq!(d.skew_warn(), None);
        d.skew = Some(60);
        assert_eq!(d.skew_warn(), Some(60));
        d.version = Some(5);
        d.applied = Some(4);
        assert!(d.pending_apply());
    }

    #[test]
    fn reminder_requires_current_presence_not_application() {
        let mut d = dev("a", &["server"]);
        let mut o = occ("slot", "a", "2026-12-15T09:00:00Z", "displayed");
        o.reminded = Some(false);
        assert_eq!(
            o.remind_block(&d, true),
            Some(RemindBlock::Disconnected(Link::Never))
        );
        d.last_seen = o.when();
        assert_eq!(
            o.remind_block(&d, true),
            Some(RemindBlock::Disconnected(Link::Offline))
        );
        d.online = true;
        assert_eq!(o.remind_block(&d, true), Some(RemindBlock::NoSync));
        d.recent_sync = true;
        d.version = Some(2);
        assert!(d.synced() && d.pending_apply());
        assert_eq!(o.remind_block(&d, true), None);
        assert_eq!(o.remind_block(&d, false), Some(RemindBlock::Unknown));
        d.suspended = Some(true);
        assert!(!d.synced());
        assert_eq!(
            o.remind_block(&d, true),
            Some(RemindBlock::Disconnected(Link::Suspended))
        );
        d.suspended = Some(false);
        o.reminded = Some(true);
        assert_eq!(o.remind_block(&d, true), Some(RemindBlock::Reminded));
        o.reminded = Some(false);
        o.state = "decided".into();
        assert_eq!(o.remind_block(&d, true), Some(RemindBlock::NotDisplayed));
    }

    #[test]
    fn incomplete_snapshots_cannot_enable_reminders() {
        let good = json!({
            "devices":[{"id":"a","online":true,"recentSync":true,"lastSeen":"2026-12-15T09:00:00Z",
                        "suspended":false,"version":3,"applied":2}],
            "occurrences":[{"id":"slot","deviceId":"a","state":"displayed","version":1,"reminded":false}]
        });
        let allowed = |v| {
            let s: Snapshot = serde_json::from_value(v).unwrap();
            s.occurrences[0].remind_block(&s.devices[0], true).is_none()
        };
        assert!(allowed(good.clone()));
        for key in ["devices", "occurrences"] {
            for field in good[key][0].as_object().unwrap().keys() {
                let mut v = good.clone();
                v[key][0].as_object_mut().unwrap().remove(field);
                assert!(!allowed(v.clone()), "missing {key}.{field}");
                v[key][0][field.as_str()] = Value::Null;
                assert!(!allowed(v), "null {key}.{field}");
            }
        }
    }

    #[test]
    fn current_excludes_history_even_after_selection() {
        let now = ts("2026-12-15T09:30:00Z");
        let list = vec![
            occ("past", "a", "2026-12-14T09:00:00Z", "closed"),
            occ("next", "a", "2026-12-16T09:00:00Z", "queued"),
            occ("later", "a", "2026-12-17T09:00:00Z", "queued"),
            occ("other", "b", "2026-12-15T09:00:00Z", "displayed"),
        ];
        assert_eq!(
            current(&list, "a", now, Some("past"), None).unwrap().id,
            "next"
        );
        assert_eq!(
            current(&list, "a", now, Some("later"), None).unwrap().id,
            "later"
        );
        assert!(current(&list, "a", now, None, Some("finished")).is_none());
        let mut open = list.clone();
        open.push(occ("open", "a", "2026-12-15T09:00:00Z", "decided"));
        assert_eq!(current(&open, "a", now, None, None).unwrap().id, "open");
        assert_eq!(
            current(&open, "a", now, None, Some("finished")).unwrap().id,
            "open"
        );
        let stale = vec![
            occ("q", "a", "2026-12-15T08:00:00Z", "queued"),
            occ("p", "a", "2026-12-14T08:00:00Z", "missed"),
        ];
        assert!(current(&stale, "a", now, Some("q"), None).is_none());
        assert!(current(&list, "zzz", now, Some("other"), None).is_none());
        for state in ["closed", "missed", "skipped", "failed", "unknown"] {
            let rows = [occ("old", "a", "2026-12-16T09:00:00Z", state)];
            assert!(current(&rows, "a", now, Some("old"), Some("as-1")).is_none());
        }
    }

    #[test]
    fn one_shot_result_does_not_override_a_new_queue_or_repeat() {
        let mut s = Schedule {
            id: "as-1".into(),
            device_id: "a".into(),
            in_seconds: Some(60),
            ..Default::default()
        };
        let d = dev("a", &["normal"]);
        let mut rows = vec![occ("old", "a", "2026-12-15T09:00:00Z", "closed")];
        for state in ["closed", "failed", "missed", "skipped"] {
            rows[0].state = state.into();
            assert_eq!(
                sched_state(&s, Some(&d), &rows),
                SchedState::Ended(State::parse(state))
            );
        }
        rows[0].state = "closed".into();
        rows.push(occ("new", "a", "2026-12-16T09:00:00Z", "queued"));
        assert_eq!(sched_state(&s, Some(&d), &rows), SchedState::Delivering);
        s.in_seconds = None;
        s.every = Some(3600);
        assert_eq!(sched_state(&s, Some(&d), &rows[..1]), SchedState::Applied);
    }

    #[test]
    fn schedule_state_separates_delivery_from_confirmation() {
        let s = Schedule {
            id: "as-1".into(),
            device_id: "a".into(),
            ..Default::default()
        };
        let mut d = dev("a", &["normal"]);
        let once = Schedule {
            in_seconds: Some(60),
            ..s.clone()
        };
        assert_eq!(sched_state(&once, Some(&d), &[]), SchedState::NoRecord);
        let s = Schedule {
            every: Some(3600),
            ..s
        };
        assert_eq!(sched_state(&s, Some(&d), &[]), SchedState::Applied);
        d.version = Some(2);
        assert_eq!(sched_state(&s, Some(&d), &[]), SchedState::Delivering);
        assert_eq!(sched_state(&s, None, &[]), SchedState::Delivering);
        let mut queued = occ("next", "a", "2026-12-16T09:00:00Z", "queued");
        queued.applied = true;
        let mut other = occ("later", "a", "2026-12-17T09:00:00Z", "queued");
        other.assignment_id = "as-2".into();
        let mut rows = [queued, other];
        assert_eq!(sched_state(&s, Some(&d), &rows), SchedState::Applied);
        rows[1].assignment_id.clone_from(&s.id);
        assert_eq!(sched_state(&s, Some(&d), &rows), SchedState::Delivering);
        rows[1].state = "skipped".into();
        assert_eq!(sched_state(&s, Some(&d), &rows), SchedState::Delivering);
        rows[1].applied = true;
        assert_eq!(sched_state(&s, Some(&d), &rows), SchedState::Applied);
        let o = occ("o", "a", "2026-12-15T09:00:00Z", "displayed");
        assert_eq!(
            sched_state(&s, Some(&d), std::slice::from_ref(&o)),
            SchedState::AwaitRelease
        );
        let pin = Occurrence {
            ack: "pin".into(),
            ..o.clone()
        };
        assert_eq!(sched_state(&s, Some(&d), &[pin]), SchedState::AwaitAck);
        let dec = Occurrence {
            state: "decided".into(),
            ..o
        };
        assert_eq!(sched_state(&s, Some(&d), &[dec]), SchedState::Releasing);
        let p = Schedule { paused: true, ..s };
        assert_eq!(sched_state(&p, Some(&d), &[]), SchedState::Paused);
    }

    #[test]
    fn repeat_classifies_days() {
        let s = |days: Vec<u8>| {
            Schedule {
                days,
                ..Default::default()
            }
            .repeat()
        };
        assert_eq!(s(vec![7, 1, 2, 3, 4, 5, 6]), Repeat::Daily);
        assert_eq!(s(vec![1, 2, 3, 4, 5]), Repeat::Weekdays);
        assert_eq!(s(vec![7, 6]), Repeat::Weekend);
        assert_eq!(s(vec![]), Repeat::OnceAt);
        assert_eq!(s(vec![3, 1, 1]), Repeat::Days(vec![1, 3]));
        assert_eq!(
            Schedule {
                every: Some(60),
                ..Default::default()
            }
            .repeat(),
            Repeat::Every(60)
        );
        assert_eq!(
            Schedule {
                in_seconds: Some(5),
                ..Default::default()
            }
            .repeat(),
            Repeat::In(5)
        );
    }

    #[test]
    fn text_rules_match_plan() {
        assert_eq!(check_text("  밥먹어 "), Ok("밥먹어"));
        assert_eq!(check_text("   "), Err(TextError::Empty));
        assert_eq!(check_text("a\nb"), Err(TextError::MultiLine));
        assert_eq!(check_text("a\u{202E}b"), Err(TextError::Control));
        assert_eq!(check_text("a\u{7}b"), Err(TextError::Control));
        assert!(check_text(&"가".repeat(200)).is_ok());
        assert_eq!(check_text(&"가".repeat(201)), Err(TextError::TooLong));
    }

    #[test]
    fn time_and_duration_parsing_edges() {
        assert_eq!(parse_hhmm("18:00"), Some((18, 0)));
        assert_eq!(parse_hhmm("7:05"), Some((7, 5)));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("12:60"), None);
        assert_eq!(parse_hhmm("12:5"), None);
        assert_eq!(parse_hhmm("+1:00"), None);
        assert_eq!(parse_duration("30"), Some(1800));
        assert_eq!(parse_duration("45s"), Some(45));
        assert_eq!(parse_duration("1h30m"), Some(5400));
        assert_eq!(parse_duration("2H"), Some(7200));
        assert_eq!(parse_duration("0"), None);
        assert_eq!(parse_duration("30m1h"), None);
        assert_eq!(parse_duration("1m1m"), None);
        assert_eq!(parse_duration("h"), None);
        assert_eq!(parse_duration("5x"), None);
        assert_eq!(parse_duration("99999999999999999999"), None);
        for s in [1, 59, 60, 3600, 5400, 3661] {
            assert_eq!(parse_duration(&dur_text(s)), Some(s));
        }
    }

    fn draft() -> Draft {
        Draft {
            targets: vec!["pc-a".into()],
            title: "저녁 식사".into(),
            message: "밥먹어".into(),
            kind: Kind::Alarm,
            at: "18:00".into(),
            tz: "Asia/Seoul".into(),
            days: vec![7, 1, 2, 3, 4, 5, 6],
            dur: String::new(),
            ack: Ack::Pin,
            alert: None,
        }
    }

    #[test]
    fn draft_payload_omits_absent_keys() {
        let devs = vec![dev("pc-a", &["normal", "pin"]), dev("pc-b", &["normal"])];
        let p = Value::Object(draft().payload(&devs).unwrap());
        assert_eq!(
            p,
            json!({"device":"pc-a","title":"저녁 식사","message":"밥먹어","at":"18:00",
                   "days":[1,2,3,4,5,6,7],"tz":"Asia/Seoul","ack":"pin","tone":"device"})
        );
        let siren = Draft {
            alert: Some(AlertStyle {
                tone: kanseito::settings::AlertTone::Code102,
                ..Default::default()
            }),
            ..draft()
        };
        assert_eq!(siren.payload(&devs), Err(DraftError::Alert));
        let mut newer = devs.clone();
        newer[0].alert = true;
        let p = siren.payload(&newer).unwrap();
        assert_eq!(
            (&p["tone"], &p["screen"], &p["volume"]),
            (&json!("code102"), &json!("auto"), &json!("normal"))
        );
        let mut alarm = draft();
        alarm.days.clear();
        assert_eq!(alarm.payload(&devs).unwrap()["days"], json!([]));
        let once = Draft {
            kind: Kind::Once,
            dur: "20m".into(),
            days: vec![],
            ack: Ack::Normal,
            targets: vec!["pc-a".into(), "pc-b".into()],
            ..draft()
        };
        assert_eq!(
            Value::Object(once.payload(&devs).unwrap()),
            json!({"devices":["pc-a","pc-b"],"title":"저녁 식사","message":"밥먹어","inSeconds":1200,"ack":"normal","tone":"device"})
        );
        let multi = Draft {
            targets: vec!["pc-a".into(), "pc-b".into()],
            ..draft()
        };
        assert_eq!(multi.payload(&devs), Err(DraftError::Ack));
        assert_eq!(
            ack_blockers(Ack::Pin, &multi.targets, &devs),
            vec!["pc-b name".to_string()]
        );
        assert_eq!(
            Draft {
                targets: vec![],
                ..draft()
            }
            .payload(&devs),
            Err(DraftError::NoTarget)
        );
        assert_eq!(
            Draft {
                tz: "Mars/Base".into(),
                ..draft()
            }
            .payload(&devs),
            Err(DraftError::Tz)
        );
        assert_eq!(
            Draft {
                at: "25:00".into(),
                ..draft()
            }
            .payload(&devs),
            Err(DraftError::At)
        );
        assert_eq!(
            Draft {
                days: vec![0],
                ..draft()
            }
            .payload(&devs),
            Err(DraftError::Days)
        );
        let every = Draft {
            kind: Kind::Every,
            dur: "30s".into(),
            ..draft()
        };
        assert_eq!(every.payload(&devs), Err(DraftError::TooFrequent));
        assert_eq!(
            Draft {
                message: "".into(),
                ..draft()
            }
            .payload(&devs),
            Err(DraftError::Message(TextError::Empty))
        );
        assert_eq!(
            with_op("preview", draft().payload(&devs).unwrap())["op"],
            json!("preview")
        );
    }

    #[test]
    fn draft_round_trips_from_schedule() {
        let s = Schedule {
            id: "as-1".into(),
            device_id: "pc-a".into(),
            title: "t".into(),
            message: "m".into(),
            every: Some(5400),
            ack: "server".into(),
            ..Default::default()
        };
        let d = Draft::from_schedule(&s);
        assert_eq!(
            (d.kind, d.dur.as_str(), d.ack),
            (Kind::Every, "1h30m", Ack::Server)
        );
        assert_eq!(d.targets, vec!["pc-a".to_string()]);
    }

    #[test]
    fn local_reschedule_converts_to_utc() {
        assert_eq!(
            parse_local("2026-12-15 18:20", "Asia/Seoul").as_deref(),
            Some("2026-12-15T09:20:00Z")
        );
        assert_eq!(
            parse_local("2026-12-15T18:20", "Asia/Seoul").as_deref(),
            Some("2026-12-15T09:20:00Z")
        );
        assert_eq!(parse_local("18:20", "Asia/Seoul"), None);
        assert_eq!(parse_local("2026-12-15 18:20", "Nope/Zone"), None);
    }

    #[test]
    fn bind_accepts_private_and_tailnet_only() {
        assert_eq!(
            check_bind("192.168.0.1:8543").as_deref(),
            Ok("192.168.0.1:8543")
        );
        assert!(check_bind("10.0.0.5:1").is_ok());
        assert!(check_bind("100.101.102.103:8543").is_ok());
        assert!(check_bind("[fd7a:115c:a1e0::1]:8543").is_ok());
        assert_eq!(
            check_bind(" 192.168.0.10:8543, 100.64.0.1:8543 ").as_deref(),
            Ok("192.168.0.10:8543,100.64.0.1:8543")
        );
        for invalid in [
            "localhost:8543",
            "Server.Tail1234.TS.net:8543",
            "127.0.0.1:80,",
            "127.0.0.1:80,127.0.0.1:80",
        ] {
            assert_eq!(check_bind(invalid), Err(BindError::Format));
        }
        assert_eq!(
            check_bind("127.0.0.1:80,8.8.8.8:80"),
            Err(BindError::Public)
        );
        let eight = (1..=8)
            .map(|n| format!("127.0.0.1:{n}"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(check_bind(&eight).is_ok());
        assert_eq!(
            check_bind(&format!("{eight},127.0.0.1:9")),
            Err(BindError::Format)
        );
        assert_eq!(check_bind("0.0.0.0:8543"), Err(BindError::AllInterfaces));
        assert_eq!(check_bind("[::]:8543"), Err(BindError::AllInterfaces));
        assert_eq!(check_bind("8.8.8.8:8543"), Err(BindError::Public));
        assert_eq!(check_bind("100.128.0.1:8543"), Err(BindError::Public));
        assert_eq!(check_bind("192.168.0.1:0"), Err(BindError::Port));
        assert_eq!(check_bind("host:99999"), Err(BindError::Port));
        assert_eq!(check_bind("192.168.0.1"), Err(BindError::Format));
        assert_eq!(check_bind("1.2.3:80"), Err(BindError::Format));
        assert_eq!(check_bind("bad host:80"), Err(BindError::Format));
    }

    #[test]
    fn profile_draft_validates_and_orders_grants() {
        let now = ts("2026-12-15T00:00:00Z");
        let mut d = ProfileDraft {
            name: "dinner".into(),
            devices: vec!["pc-a".into()],
            ..Default::default()
        };
        d.rights = vec!["notify.send".into(), "read".into()];
        let p = d.spec(&[], now).unwrap();
        assert_eq!(
            p.rights,
            vec!["read".to_string(), "notify.send".to_string()]
        );
        assert_eq!(p.expires.as_deref(), Some("2027-01-14T00:00:00Z"));
        assert_eq!(p.state(false, now), ProfileState::Active);
        assert_eq!(p.state(true, now), ProfileState::Paused);
        assert_eq!(
            p.state(false, ts("2027-01-14T00:00:00Z")),
            ProfileState::Expired
        );
        assert_eq!(
            profile_issue(&p)["profileSpec"],
            json!({"name":"dinner","devices":["pc-a"],"rights":["read","notify.send"],"modes":["normal"],
                   "start":0,"end":24,"limit":6,"expires":"2027-01-14T00:00:00Z","ownOnly":true})
        );
        assert_eq!(
            d.spec(std::slice::from_ref(&p), now),
            Err(ProfileError::Taken)
        );
        let bad = |f: fn(&mut ProfileDraft)| {
            let mut x = d.clone();
            f(&mut x);
            x.spec(&[], now).unwrap_err()
        };
        assert_eq!(bad(|x| x.name = "Dinner".into()), ProfileError::Name);
        assert_eq!(bad(|x| x.name = "-x".into()), ProfileError::Name);
        assert_eq!(bad(|x| x.devices.clear()), ProfileError::NoDevice);
        assert_eq!(
            bad(|x| x.rights = vec!["root".into()]),
            ProfileError::NoRight
        );
        assert_eq!(bad(|x| x.modes.clear()), ProfileError::NoMode);
        assert_eq!(bad(|x| x.start = "24".into()), ProfileError::Hours);
        assert_eq!(bad(|x| x.end = "0".into()), ProfileError::Hours);
        assert_eq!(
            bad(|x| {
                x.start = "17".into();
                x.end = "17".into();
            }),
            ProfileError::Hours
        );
        assert_eq!(bad(|x| x.end = "25".into()), ProfileError::Hours);
        assert_eq!(bad(|x| x.limit = "0".into()), ProfileError::Limit);
        assert_eq!(bad(|x| x.days = "366".into()), ProfileError::Expiry);
        let mut night = d.clone();
        night.start = "22".into();
        night.end = "6".into();
        assert_eq!(night.spec(&[], now), Err(ProfileError::Hours));
        night.end = "24".into();
        night.limit = "3600".into();
        assert_eq!(night.spec(&[], now).unwrap().limit, 3600);
        assert_eq!(bad(|x| x.limit = "3601".into()), ProfileError::Limit);
        for name in ["operator", "server_pin", "user", "device", "system"] {
            night.name = name.into();
            assert_eq!(night.spec(&[], now), Err(ProfileError::Name));
        }
    }

    #[test]
    fn requests_bind_occurrence_device_and_version() {
        let o = occ("occ-1", "pc-b", "2026-12-15T08:58:00Z", "displayed");
        assert_eq!(
            release(&o, "담당자 확인"),
            json!({"op":"occurrence.release","id":"occ-1","device":"pc-b","ifVersion":3,"reason":"담당자 확인"})
        );
        assert_eq!(
            occ_req("reveal", &o),
            json!({"op":"reveal","id":"occ-1","device":"pc-b","ifVersion":3})
        );
        assert_eq!(
            reschedule(&o, "2026-12-15T09:20:00Z")["when"],
            json!("2026-12-15T09:20:00Z")
        );
        let s = Schedule {
            id: "as-9".into(),
            revision: 4,
            ..Default::default()
        };
        assert_eq!(
            sched_req("schedule.rm", &s),
            json!({"op":"schedule.rm","id":"as-9","ifVersion":4})
        );
        assert_eq!(
            by_id("approve", "KITE"),
            json!({"op":"approve","id":"KITE"})
        );
        assert_eq!(
            rename("pc-a", "A"),
            json!({"op":"device.rename","id":"pc-a","name":"A"})
        );
        assert_eq!(bind("10.0.0.1:1"), json!({"op":"bind","name":"10.0.0.1:1"}));
        assert_eq!(op("console"), json!({"op":"console"}));
    }

    #[test]
    fn responses_are_strict() {
        assert_eq!(pin_of(&json!({"pin":"0042"})).as_deref(), Some("0042"));
        assert_eq!(pin_of(&json!({"pin":"042"})), None);
        assert_eq!(pin_of(&json!({"pin":"００４２"})), None);
        assert_eq!(pin_of(&json!({"pin":42})), None);
        let links: Snapshot = serde_json::from_value(json!({
            "invites": [{"id":"unused","expires":42}],
            "devices": [{"id":"A","name":"Renamed","linkId":"bound"}, {"id":"B"}]
        }))
        .unwrap();
        assert_eq!(links.invites[0].id, "unused");
        assert_eq!(links.devices[0].link_id.as_deref(), Some("bound"));
        assert_eq!(links.devices[0].label(), "Renamed");
        assert!(links.devices[1].link_id.is_none());
        assert!(serde_json::from_value::<CreatedLink>(json!({"invite":"orphan"})).is_err());
        assert_eq!(
            preview_of(
                &json!({"times":[{"device":"2026-12-15T18:00:00+09:00[Asia/Seoul]","server":"2026-12-15T09:00:00Z"}]})
            ),
            Some(vec![PreviewTime {
                device: "2026-12-15T18:00:00+09:00[Asia/Seoul]".into(),
                server: "2026-12-15T09:00:00Z".into()
            }])
        );
        assert_eq!(preview_of(&json!({"times":[{"device":1}]})), None);
    }

    #[test]
    fn toggle_adds_and_removes() {
        let mut v = vec!["a".to_string()];
        toggle(&mut v, "b");
        toggle(&mut v, "a");
        assert_eq!(v, vec!["b".to_string()]);
    }
}
