//! 로컬 PIN 확인(계획 §2 "로컬 PIN", §6 04). 서버 없이 이 PC에서만 쓰는 알림 전용 예약이다.
//!
//! - 회차마다 사용자가 미리 정한 서로 다른 4자리 PIN. N개 입력 = N회 예약. PIN이 없는 회차는 울리지 않는다.
//! - `local_pin.json`: 회차별 HMAC 태그·미확인 회차 스냅샷·실패 기록. `timers.json`과 같은 store 락 안에서만
//!   읽고 쓴다. 키는 OS 보호 저장소(`network::secret::key`)에서 받는다. PIN 원문·후보는 어디에도 남기지 않는다.
//! - `local_pin.jsonl`: 확인·재지정·잠금 기록(비밀 없음). `history.jsonl` 형식은 건드리지 않는다.
//! - 미확인 회차는 PIN 정답(또는 소유자 재인증 뒤 새 PIN 정답)으로만 닫힌다. 창 닫기·삭제·재사용·재시작은
//!   닫지 않는다(Lean `Confirm.receiptStep .localPin`: displayed --validPin--> closed, 나머지 불변).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

use hmac::{Hmac, Mac};
use jiff::{SignedDuration, Timestamp, Zoned};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::model::{Event, Outcome};
use crate::schedule::{Schedule, ScheduleKind, next_due};
use crate::settings::NotifyOverride;
use crate::store::{HistoryEntry, Kind, Locked, Result, Store, Timer, write_atomic};

pub const FILE: &str = "local_pin.json";
pub const LOG: &str = "local_pin.jsonl";
/// 한 번에 미리 정할 수 있는 회차 수.
pub const MAX_SLOTS: usize = 32;
/// PIN 반복 간격 하한(계획 §4 관리 반복 최소 1분과 같다).
pub const MIN_INTERVAL_SECS: u64 = 60;
/// 회차당 이 횟수만큼 틀릴 때마다 대기.
pub const OCC_LIMIT: u32 = 5;
/// 기기 합산 이 횟수만큼 틀릴 때마다 대기.
pub const DEVICE_LIMIT: u32 = 10;
const BASE_WAIT_SECS: i64 = 30;
const MAX_WAIT_SECS: i64 = 300;
const PURPOSE: &str = "local-pin";
// 이전 제품명(seal-timer)의 도메인 라벨을 유지한다: 바꾸면 저장된 로컬 PIN 해시가 모두 무효가 된다.
const DOMAIN: &[u8] = b"seal-timer/local-pin/v1";

pub const ERR_COMMAND: &str = "로컬 PIN 타이머에는 명령을 붙일 수 없음";
pub const ERR_FIRE: &str =
    "로컬 PIN 타이머는 회차가 되면 앱의 확인창으로만 울립니다(fire로 소비할 수 없음)";
pub const ERR_REUSE: &str = "로컬 PIN 타이머는 새 PIN을 정해 GUI에서 다시 시작해야 함";

/// PIN 입력 오류. UI는 종류별로 번역한다(문구에 PIN을 넣지 않는다).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinError {
    /// 숫자 4자리가 아님(행 번호 0부터).
    Format(usize),
    /// 같은 타이머의 다른 회차·직전 회차·미확인 회차와 같음(행 번호).
    Duplicate(usize),
    /// 비어 있는 행 뒤에 입력이 있음(행 번호).
    Gap(usize),
    /// 정할 회차가 없음.
    Empty,
    /// 화면에 보인 회차와 현재 일정이 다름(시각이 지났거나 시간대가 바뀜).
    Stale,
    /// 명령이 있거나 1분 미만 반복이라 PIN 대상이 아님.
    Ineligible,
}

impl std::fmt::Display for PinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PinError::Format(i) => write!(f, "{}회차 PIN은 숫자 4자리여야 함", i + 1),
            PinError::Duplicate(i) => write!(f, "{}회차 PIN이 다른 회차와 같음", i + 1),
            PinError::Gap(i) => write!(f, "{}회차 앞에 비어 있는 회차가 있음", i + 1),
            PinError::Empty => f.write_str("PIN을 정할 회차가 없음"),
            PinError::Stale => f.write_str("회차 시각이 바뀌었음. 다시 확인하세요"),
            PinError::Ineligible => {
                f.write_str("명령이 없고 1분 이상 간격인 타이머만 PIN 사용 가능")
            }
        }
    }
}

impl std::error::Error for PinError {}

/// `[0-9]{4}`만 허용(`0042` 허용, 공백·부호·전각·3·5자리 거부).
pub fn valid_pin(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit())
}

/// 입력한 PIN들의 형식과 서로 중복을 검사한다(빈 칸은 건너뜀).
pub fn check_pins(pins: &[&str]) -> std::result::Result<(), PinError> {
    let mut seen = BTreeSet::new();
    for (i, p) in pins.iter().enumerate() {
        if p.is_empty() {
            continue;
        }
        if !valid_pin(p) {
            return Err(PinError::Format(i));
        }
        if !seen.insert(*p) {
            return Err(PinError::Duplicate(i));
        }
    }
    Ok(())
}

/// PIN 대상: 명령 없음, 반복이면 1분 이상.
pub fn eligible(schedule: &Schedule, has_command: bool) -> bool {
    !has_command
        && match schedule {
            Schedule::Interval { secs } => *secs >= MIN_INTERVAL_SECS,
            _ => true,
        }
}

/// `now`와 마지막 소비 회차보다 뒤인 회차 최대 `n`개(단발은 많아야 1개). `schedule::next_due`를 그대로 따른다.
pub fn occurrences(t: &Timer, now: &Zoned, n: usize) -> Vec<Timestamp> {
    let ts = now.timestamp();
    if t.schedule.one_shot() {
        return next_due(t, now)
            .filter(|at| *at > ts && n > 0)
            .into_iter()
            .collect();
    }
    let tz = now.time_zone().clone();
    let mut probe = t.clone();
    let mut base = t.last_due.map_or(ts, |d| d.max(ts));
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        probe.last_due = Some(base);
        let Some(at) = next_due(&probe, &base.to_zoned(tz.clone())).filter(|at| *at > base) else {
            break;
        };
        out.push(at);
        base = at;
    }
    out
}

/// OS 보호 저장소의 HMAC 키. `Debug`를 두지 않는다.
pub struct Key([u8; 32]);

impl Key {
    pub fn load(store: &Store) -> Result<Key> {
        crate::network::secret::key(store.dir(), PURPOSE)
            .map(Key)
            .map_err(Into::into)
    }

    /// 격리 테스트용. 다른 키로 만든 태그는 실제 키로 검증되지 않는다.
    pub fn from_bytes(bytes: [u8; 32]) -> Key {
        Key(bytes)
    }

    fn mac(&self, timer: &str, at: Timestamp, pin: &str) -> Result<Hmac<Sha256>> {
        let mut m = Hmac::<Sha256>::new_from_slice(&self.0).map_err(|e| e.to_string())?;
        m.update(DOMAIN);
        m.update(&(timer.len() as u64).to_le_bytes());
        m.update(timer.as_bytes());
        m.update(&at.as_second().to_le_bytes());
        m.update(&at.subsec_nanosecond().to_le_bytes());
        m.update(pin.as_bytes());
        Ok(m)
    }

    /// 타이머·회차에 묶인 태그.
    fn tag(&self, timer: &str, at: Timestamp, pin: &str) -> Result<String> {
        let bytes = self.mac(timer, at, pin)?.finalize().into_bytes();
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// 상수 시간 비교(`verify_slice`). 손상된 태그는 오류다.
    fn matches(&self, timer: &str, at: Timestamp, pin: &str, tag: &str) -> Result<bool> {
        let bytes = unhex(tag).ok_or("손상된 PIN 태그")?;
        Ok(self.mac(timer, at, pin)?.verify_slice(&bytes).is_ok())
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() != 64 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Slot {
    at: Timestamp,
    tag: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Guard {
    /// 아직 울리지 않은 회차(시각 오름차순).
    #[serde(default)]
    slots: Vec<Slot>,
    /// 직전에 연 회차(새 PIN 중복 검사용).
    #[serde(default)]
    prev: Option<Slot>,
}

/// 울렸지만 아직 PIN으로 확인되지 않은 회차. 울린 때의 제목·문구·알림 설정을 보존한다.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    timer: String,
    at: Timestamp,
    tag: String,
    title: String,
    schedule: Schedule,
    #[serde(default)]
    notify: NotifyOverride,
    opened_at: Timestamp,
    /// 창이 실제로 표시됨(Lean `displayed`). 이 전에는 정답도 닫지 못한다.
    #[serde(default)]
    shown: bool,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    fails: u32,
    #[serde(default)]
    retry_at: Option<Timestamp>,
}

/// `local_pin.json`. store 락을 쥔 동안만 읽고 쓴다.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Book {
    #[serde(default)]
    guards: BTreeMap<String, Guard>,
    #[serde(default)]
    open: Vec<Open>,
    /// 기기 합산 연속 오류.
    #[serde(default)]
    fails: u32,
    #[serde(default)]
    retry_at: Option<Timestamp>,
}

fn path(l: &Locked) -> PathBuf {
    l.store().dir().join(FILE)
}

impl Book {
    /// 없으면 빈 장부. 파싱할 수 없으면 덮어쓰지 않고 오류다.
    pub(crate) fn load(l: &Locked) -> Result<Book> {
        match fs::read(path(l)) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Book::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub(crate) fn save(&self, l: &Locked) -> Result<()> {
        write_atomic(&path(l), &serde_json::to_vec_pretty(self)?)
    }

    pub(crate) fn remaining(&self, id: &str, now: Timestamp) -> Option<usize> {
        self.guards
            .get(id)
            .map(|g| g.slots.iter().filter(|s| s.at > now).count())
    }

    pub(crate) fn guards(&self, id: &str) -> bool {
        self.guards.contains_key(id)
    }

    /// `runner::due`(store 락 안)에서 보호 타이머의 회차 `slot`을 소비한다. `slot` 이하의 PIN 행은 지운다
    /// (놓친 회차의 PIN은 날짜에 귀속, 뒤로 밀지 않음). `slot`의 PIN이 있고 명령이 없으면 미확인 회차로 열고
    /// true. 이미 연 회차는 다시 열지 않는다(단일 소비).
    pub(crate) fn open_due(
        &mut self,
        id: &str,
        t: &Timer,
        slot: Timestamp,
        now: Timestamp,
    ) -> bool {
        let Some(g) = self.guards.get_mut(id) else {
            return false;
        };
        let hit = g.slots.iter().position(|s| s.at == slot);
        let taken = hit.map(|i| g.slots[i].clone());
        g.slots.retain(|s| s.at > slot);
        let Some(s) = taken else {
            return false;
        };
        if t.command.is_some() || self.open.iter().any(|o| o.timer == id && o.at == slot) {
            return false;
        }
        g.prev = Some(s.clone());
        self.open.push(Open {
            timer: id.to_owned(),
            at: slot,
            tag: s.tag,
            title: t.title.clone(),
            schedule: t.schedule.clone(),
            notify: t.notify.clone(),
            opened_at: now,
            shown: false,
            muted: false,
            fails: 0,
            retry_at: None,
        });
        true
    }

    fn find(&self, timer: &str, at: Timestamp) -> Result<usize> {
        self.open
            .iter()
            .position(|o| o.timer == timer && o.at == at)
            .ok_or_else(|| "확인할 회차가 없음(이미 확인됐거나 없는 회차)".into())
    }

    /// 새 PIN이 같은 타이머의 기존 코드(남은 행·직전·미확인)와 겹치는지. `skip`은 교체되는 행의 시각.
    fn clashes(
        &self,
        key: &Key,
        id: &str,
        pin: &str,
        keep: &[Slot],
        skip: Option<Timestamp>,
    ) -> Result<bool> {
        let g = self.guards.get(id);
        let prev = g.and_then(|g| g.prev.as_ref());
        let open = self.open.iter().filter(|o| o.timer == id);
        for (at, tag) in keep
            .iter()
            .chain(prev)
            .map(|s| (s.at, &s.tag))
            .chain(open.map(|o| (o.at, &o.tag)))
        {
            if Some(at) != skip && key.matches(id, at, pin, tag)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// 실패 횟수에 따른 대기: `limit`회마다 30초, 다음은 두 배(최대 5분).
pub fn wait_after(fails: u32, limit: u32) -> Option<SignedDuration> {
    if fails == 0 || !fails.is_multiple_of(limit) {
        return None;
    }
    let k = (fails / limit - 1).min(8);
    Some(SignedDuration::from_secs(
        (BASE_WAIT_SECS << k).min(MAX_WAIT_SECS),
    ))
}

/// 저장된 대기 시각. 시계가 뒤로 가도 5분을 넘겨 묶어 두지 않는다.
fn clamp(until: Option<Timestamp>, now: Timestamp) -> Option<Timestamp> {
    let cap = now
        .checked_add(SignedDuration::from_secs(MAX_WAIT_SECS))
        .ok()?;
    until.filter(|u| *u > now).map(|u| u.min(cap))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LogLine<'a> {
    at: Timestamp,
    timer: &'a str,
    occurrence: Timestamp,
    event: &'a str,
}

fn log(l: &Locked, now: Timestamp, timer: &str, occurrence: Timestamp, event: &str) -> Result<()> {
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(l.store().dir().join(LOG))?;
    let mut line = serde_json::to_vec(&LogLine {
        at: now,
        timer,
        occurrence,
        event,
    })?;
    line.push(b'\n');
    f.write_all(&line)?;
    Ok(())
}

/// store 락 안에서: 보호 타이머인지.
pub(crate) fn guarded_in(l: &Locked, id: &str) -> Result<bool> {
    Ok(Book::load(l)?.guards(id))
}

/// 보호 타이머인지(읽기).
pub fn guarded(store: &Store, id: &str) -> Result<bool> {
    guarded_in(&store.lock()?, id)
}

/// `Store::remove`(타이머 저장 뒤): 남은 PIN 행만 지운다. 열린 확인은 그대로 둔다.
pub(crate) fn forget(l: &Locked, id: &str) -> Result<()> {
    let mut book = Book::load(l)?;
    if book.guards.remove(id).is_some() {
        book.save(l)?;
    }
    Ok(())
}

/// 설정 화면용: 남은 PIN 회차 시각(`now` 뒤)과 이 타이머의 미확인 회차 수.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Armed {
    pub slots: Vec<Timestamp>,
    pub open: usize,
}

pub fn armed(store: &Store, id: &str, now: Timestamp) -> Result<Option<Armed>> {
    let book = Book::load(&store.lock()?)?;
    let open = book.open.iter().filter(|o| o.timer == id).count();
    Ok(book.guards.get(id).map(|g| Armed {
        slots: g
            .slots
            .iter()
            .filter(|s| s.at > now)
            .map(|s| s.at)
            .collect(),
        open,
    }))
}

/// 저장 시 다시 계산한 회차와 화면 회차 대조. 알람은 시각 그대로, 상대 일정은 저장 시각 기준이라 개수만.
fn same_rows(schedule: &Schedule, shown: &[Timestamp], fresh: &[Timestamp]) -> bool {
    match schedule {
        Schedule::Alarm { .. } => fresh.starts_with(shown),
        _ => fresh.len() >= shown.len(),
    }
}

/// 행 순서대로 새 PIN·기존 유지로 슬롯 목록을 만든다. 행 `i`는 `rows[i]` 회차. 빈 칸은 기존 행이 있으면
/// 유지, 없으면 거기서 끝(뒤에 입력이 있으면 `Gap`).
fn build_slots(
    book: &Book,
    key: &Key,
    id: &str,
    rows: &[Timestamp],
    pins: &[&str],
) -> Result<Vec<Slot>> {
    if pins.len() > rows.len() {
        return Err(PinError::Stale.into());
    }
    check_pins(pins)?;
    let old: BTreeMap<Timestamp, &Slot> = book
        .guards
        .get(id)
        .map(|g| g.slots.iter().map(|s| (s.at, s)).collect())
        .unwrap_or_default();
    let mut out: Vec<Slot> = Vec::new();
    let mut ended = None;
    for (i, at) in rows.iter().enumerate() {
        let pin = pins.get(i).copied().unwrap_or("");
        let slot = if !pin.is_empty() {
            Some(Slot {
                at: *at,
                tag: key.tag(id, *at, pin)?,
            })
        } else {
            old.get(at).map(|s| (*s).clone())
        };
        match (slot, ended) {
            (Some(_), Some(_)) => return Err(PinError::Gap(i).into()),
            (Some(s), None) => out.push(s),
            (None, _) => ended = ended.or(Some(i)),
        }
    }
    if out.is_empty() {
        return Err(PinError::Empty.into());
    }
    // 새로 정한 PIN이 이 타이머의 다른 코드와 겹치면 거부(재사용·재등록도 새 코드).
    for (i, pin) in pins.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
        let at = rows[i];
        let others: Vec<Slot> = out.iter().filter(|s| s.at != at).cloned().collect();
        if book.clashes(key, id, pin, &others, Some(at))? {
            return Err(PinError::Duplicate(i).into());
        }
    }
    Ok(out)
}

/// 추가 폼이 만든, 아직 저장하지 않은 알림 전용 타이머.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub schedule: Schedule,
    pub notify: NotifyOverride,
}

impl Draft {
    /// 화면 회차 계산용 임시 타이머(`created_at = now`).
    pub fn preview(&self, now: Timestamp) -> Timer {
        Timer {
            title: self.title.clone(),
            schedule: self.schedule.clone(),
            command: None,
            state: crate::model::TimerState::new(None),
            created_at: now,
            last_due: None,
            retry_at: None,
            approved_at: None,
            pin_left: None,
            notify: self.notify.clone(),
        }
    }
}

/// 새 보호 타이머(GUI 추가 폼). 타이머 등록과 PIN 저장이 store 락 한 구간이다. `rows`는 화면에 보인 회차,
/// `pins[i]`는 그 회차의 PIN. 장부를 먼저 저장해 보호 없는 타이머가 남지 않게 한다.
pub fn add_timer(
    store: &Store,
    key: &Key,
    draft: Draft,
    rows: &[Timestamp],
    pins: &[&str],
    now: &Zoned,
) -> Result<String> {
    draft.schedule.validate()?;
    if !eligible(&draft.schedule, false) {
        return Err(PinError::Ineligible.into());
    }
    let ts = now.timestamp();
    let l = store.lock()?;
    let mut timers = l.load(ts)?;
    let mut book = Book::load(&l)?;
    let Draft {
        title,
        schedule,
        notify,
    } = draft;
    let id = Store::insert(&l, &mut timers, &title, schedule, None, notify, ts)?;
    let t = &timers[&id];
    let fresh = occurrences(t, now, MAX_SLOTS);
    if rows.len() > fresh.len() || !same_rows(&t.schedule, rows, &fresh) {
        return Err(PinError::Stale.into());
    }
    let slots = build_slots(&book, key, &id, &fresh[..rows.len()], pins)?;
    book.guards.insert(id.clone(), Guard { slots, prev: None });
    book.save(&l)?;
    l.save(&timers)?;
    Ok(id)
}

/// 기존 알림 전용 타이머에 PIN을 정하거나(보충·미래분 변경 포함) 다시 정한다. 과거·미확인 회차는 바꾸지 않는다.
pub fn assign(
    store: &Store,
    key: &Key,
    id: &str,
    rows: &[Timestamp],
    pins: &[&str],
    now: &Zoned,
) -> Result<Armed> {
    let ts = now.timestamp();
    let l = store.lock()?;
    let timers = l.load(ts)?;
    let t = timers.get(id).ok_or_else(|| format!("타이머 없음: {id}"))?;
    if !eligible(&t.schedule, t.command.is_some()) {
        return Err(PinError::Ineligible.into());
    }
    let fresh = occurrences(t, now, MAX_SLOTS);
    if rows.len() > fresh.len() || !same_rows(&t.schedule, rows, &fresh) {
        return Err(PinError::Stale.into());
    }
    let mut book = Book::load(&l)?;
    let slots = build_slots(&book, key, id, &fresh[..rows.len()], pins)?;
    let g = book.guards.entry(id.to_owned()).or_default();
    g.slots = slots;
    let armed = Armed {
        slots: g.slots.iter().map(|s| s.at).collect(),
        open: book.open.iter().filter(|o| o.timer == id).count(),
    };
    book.save(&l)?;
    Ok(armed)
}

/// 끝난 보호 단발 타이머를 새 PIN과 함께 다시 시작(`Store::reuse` + PIN, 한 락 구간).
pub fn reuse(
    store: &Store,
    key: &Key,
    id: &str,
    rows: &[Timestamp],
    pins: &[&str],
    now: &Zoned,
) -> Result<Timer> {
    let ts = now.timestamp();
    let l = store.lock()?;
    let mut timers = l.load(ts)?;
    let mut book = Book::load(&l)?;
    if !book.guards(id) {
        return Err(format!("로컬 PIN 타이머가 아님: {id}").into());
    }
    let entry = Store::reuse_in(&mut timers, id, now)?;
    let t = timers[id].clone();
    let fresh = occurrences(&t, now, MAX_SLOTS);
    if rows.len() > fresh.len() || !same_rows(&t.schedule, rows, &fresh) {
        return Err(PinError::Stale.into());
    }
    // 이전 회차의 남은 행은 버린다(재사용은 새 코드).
    if let Some(g) = book.guards.get_mut(id) {
        g.slots.clear();
    }
    let slots = build_slots(&book, key, id, &fresh[..rows.len()], pins)?;
    book.guards.entry(id.to_owned()).or_default().slots = slots;
    book.save(&l)?;
    l.save(&timers)?;
    l.append(&entry)?;
    Ok(t)
}

/// 창이 표시할 미확인 회차(비밀 없음).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub timer: String,
    pub at: Timestamp,
    pub title: String,
    pub message: Option<String>,
    pub kind: ScheduleKind,
    pub notify: NotifyOverride,
    pub shown: bool,
    pub muted: bool,
    pub fails: u32,
    /// 회차·기기 잠금 중 늦은 쪽.
    pub locked_until: Option<Timestamp>,
}

/// 미확인 회차 전체(울린 순).
pub fn pending(store: &Store, now: Timestamp) -> Result<Vec<Alert>> {
    let book = Book::load(&store.lock()?)?;
    let device = clamp(book.retry_at, now);
    let mut out: Vec<Alert> = book
        .open
        .iter()
        .map(|o| Alert {
            timer: o.timer.clone(),
            at: o.at,
            title: o.title.clone(),
            message: o.notify.message.clone(),
            kind: o.schedule.kind(),
            notify: o.notify.clone(),
            shown: o.shown,
            muted: o.muted,
            fails: o.fails,
            locked_until: clamp(o.retry_at, now).max(device),
        })
        .collect();
    out.sort_by_key(|a| (a.at, a.timer.clone()));
    Ok(out)
}

/// 창 생성 성공 뒤 표시됨으로(Lean `show`). 이미 확인된 회차면 아무것도 하지 않는다.
pub fn mark_shown(store: &Store, timer: &str, at: Timestamp) -> Result<()> {
    let l = store.lock()?;
    let mut book = Book::load(&l)?;
    if let Some(o) = book
        .open
        .iter_mut()
        .find(|o| o.timer == timer && o.at == at && !o.shown)
    {
        o.shown = true;
        book.save(&l)?;
    }
    Ok(())
}

/// 회차 음소거(반복음·과도한 화면 효과만 멈춤, 확인이 아니다). 재시작 뒤에도 유지된다.
pub fn set_muted(store: &Store, timer: &str, at: Timestamp, muted: bool) -> Result<()> {
    let l = store.lock()?;
    let mut book = Book::load(&l)?;
    let i = book.find(timer, at)?;
    if book.open[i].muted != muted {
        book.open[i].muted = muted;
        book.save(&l)?;
    }
    Ok(())
}

/// PIN 판정 결과. 후보 PIN은 돌려주지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 정답: 회차가 닫혔다. `remaining`은 이 타이머의 남은 PIN 회차 수(0이면 PIN 추가 필요).
    Confirmed { remaining: usize },
    /// 오답. `left`번 더 틀리면 대기.
    Wrong { left: u32 },
    /// 대기 중(이번 입력은 판정하지 않음).
    Locked { until: Timestamp },
}

/// 표시된 미확인 회차 하나를 PIN으로 확인한다. 실패 횟수·대기는 장부에 남아 재시작해도 유지된다.
pub fn verify(store: &Store, key: &Key, timer: &str, at: Timestamp, pin: &str) -> Result<Verdict> {
    let now = Timestamp::now();
    let l = store.lock()?;
    let mut book = Book::load(&l)?;
    let i = book.find(timer, at)?;
    if !book.open[i].shown {
        return Err("아직 표시되지 않은 회차".into());
    }
    // 시계가 뒤로 갔으면 저장된 대기를 5분으로 줄여 둔다(영구 잠금 방지).
    let held = [book.open[i].retry_at, book.retry_at];
    book.open[i].retry_at = clamp(book.open[i].retry_at, now);
    book.retry_at = clamp(book.retry_at, now);
    let until = book.open[i].retry_at.max(book.retry_at);
    if held != [book.open[i].retry_at, book.retry_at] {
        book.save(&l)?;
    }
    if let Some(until) = until {
        return Ok(Verdict::Locked { until });
    }
    if valid_pin(pin) && key.matches(timer, at, pin, &book.open[i].tag)? {
        book.open.remove(i);
        book.fails = 0;
        book.retry_at = None;
        let remaining = book
            .guards
            .get(timer)
            .map_or(0, |g| g.slots.iter().filter(|s| s.at > now).count());
        book.save(&l)?;
        log(&l, now, timer, at, "confirmed_by_local_pin")?;
        return Ok(Verdict::Confirmed { remaining });
    }
    let o = &mut book.open[i];
    o.fails = o.fails.saturating_add(1);
    book.fails = book.fails.saturating_add(1);
    let occ = wait_after(o.fails, OCC_LIMIT).and_then(|w| now.checked_add(w).ok());
    let dev = wait_after(book.fails, DEVICE_LIMIT).and_then(|w| now.checked_add(w).ok());
    if occ.is_some() {
        o.retry_at = occ;
    }
    let left = OCC_LIMIT - o.fails % OCC_LIMIT;
    if dev.is_some() {
        book.retry_at = dev;
    }
    let dev_left = DEVICE_LIMIT - book.fails % DEVICE_LIMIT;
    book.save(&l)?;
    match occ.max(dev) {
        Some(until) => {
            log(&l, now, timer, at, "locked")?;
            Ok(Verdict::Locked { until })
        }
        None => Ok(Verdict::Wrong {
            left: left.min(dev_left),
        }),
    }
}

/// 소유자 재인증 증거. `authenticate_owner`만 만든다.
pub struct OwnerProof(());

/// PIN 분실 시 미확인 회차에 새 PIN을 지정한다. 이전 코드는 무효, 회차 오류 횟수는 새로 시작하고
/// 기록은 `local_pin.jsonl`에 따로 남긴다. 확인하려면 여전히 새 PIN을 입력해야 한다.
pub fn rekey(
    store: &Store,
    key: &Key,
    _proof: &OwnerProof,
    timer: &str,
    at: Timestamp,
    pin: &str,
) -> Result<()> {
    if !valid_pin(pin) {
        return Err(PinError::Format(0).into());
    }
    let now = Timestamp::now();
    let l = store.lock()?;
    let mut book = Book::load(&l)?;
    let i = book.find(timer, at)?;
    let keep: Vec<Slot> = book
        .guards
        .get(timer)
        .map(|g| g.slots.clone())
        .unwrap_or_default();
    // 이전 코드(같은 회차 포함)와 이 타이머의 다른 코드 모두와 달라야 한다.
    if book.clashes(key, timer, pin, &keep, None)? {
        return Err(PinError::Duplicate(0).into());
    }
    let o = &mut book.open[i];
    o.tag = key.tag(timer, at, pin)?;
    o.fails = 0;
    o.retry_at = None;
    book.save(&l)?;
    log(&l, now, timer, at, "rekeyed_after_owner_auth")
}

/// 기기 소유자 재인증(Windows Hello / macOS 기기 암호·Touch ID). 블로킹이므로 UI 스레드에서 부르지 않는다.
/// `parent`는 프롬프트를 띄울 최상위 창 핸들(Windows HWND). 외부 명령은 쓰지 않는다.
pub fn authenticate_owner(parent: Option<isize>, reason: &str) -> Result<OwnerProof> {
    os_verify(parent, reason)?;
    Ok(OwnerProof(()))
}

#[cfg(windows)]
fn os_verify(parent: Option<isize>, reason: &str) -> Result<()> {
    use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    use windows::core::{HSTRING, factory};
    use windows_future::IAsyncOperation;

    let message = HSTRING::from(reason);
    let op: IAsyncOperation<UserConsentVerificationResult> = match parent {
        Some(hwnd) => {
            let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
                .map_err(|e| format!("Windows Hello 준비 실패: {e}"))?;
            // SAFETY: `hwnd`는 호출자가 지금 열려 있는 최상위 창에서 얻은 핸들이다.
            unsafe { interop.RequestVerificationForWindowAsync(HWND(hwnd as *mut _), &message) }
                .map_err(|e| format!("Windows Hello 요청 실패: {e}"))?
        }
        None => UserConsentVerifier::RequestVerificationAsync(&message)
            .map_err(|e| format!("Windows Hello 요청 실패: {e}"))?,
    };
    match op
        .join()
        .map_err(|e| format!("Windows Hello 응답 실패: {e}"))?
    {
        UserConsentVerificationResult::Verified => Ok(()),
        UserConsentVerificationResult::Canceled => Err("소유자 인증을 취소함".into()),
        UserConsentVerificationResult::NotConfiguredForUser
        | UserConsentVerificationResult::DeviceNotPresent => {
            Err("이 계정에 Windows Hello(PIN·생체)가 설정되어 있지 않음".into())
        }
        UserConsentVerificationResult::DisabledByPolicy => {
            Err("Windows Hello가 정책으로 꺼져 있음".into())
        }
        r => Err(format!("소유자 인증 실패({})", r.0).into()),
    }
}

#[cfg(target_os = "macos")]
fn os_verify(_parent: Option<isize>, reason: &str) -> Result<()> {
    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use std::ffi::CString;

    #[link(name = "LocalAuthentication", kind = "framework")]
    unsafe extern "C" {}
    // LAPolicyDeviceOwnerAuthentication: 생체 또는 로그인 암호.
    const DEVICE_OWNER_AUTHENTICATION: isize = 2;

    let la = AnyClass::get(c"LAContext").ok_or("LocalAuthentication을 쓸 수 없음")?;
    let ns_string = AnyClass::get(c"NSString").ok_or("NSString 없음")?;
    let reason = CString::new(reason).map_err(|e| e.to_string())?;
    // SAFETY: 표준 생성자와 UTF-8 C 문자열 변환. 결과는 Retained가 소유한다.
    let ctx: Retained<AnyObject> = unsafe { msg_send![la, new] };
    let text: Option<Retained<AnyObject>> =
        unsafe { msg_send![ns_string, stringWithUTF8String: reason.as_ptr()] };
    let text = text.ok_or("인증 문구 변환 실패")?;
    let (tx, rx) = std::sync::mpsc::channel();
    let reply = RcBlock::new(move |ok: Bool, _error: *mut AnyObject| {
        // 받는 쪽이 이미 끝났다면 보낼 곳이 없다.
        let _ = tx.send(ok.as_bool());
    });
    // SAFETY: evaluatePolicy:localizedReason:reply:는 (NSInteger, NSString*, void(^)(BOOL, NSError*))를 받는다.
    unsafe {
        let _: () = msg_send![
            &*ctx,
            evaluatePolicy: DEVICE_OWNER_AUTHENTICATION,
            localizedReason: &*text,
            reply: &*reply
        ];
    }
    match rx.recv() {
        Ok(true) => Ok(()),
        Ok(false) => Err("소유자 인증 실패 또는 취소".into()),
        Err(_) => Err("소유자 인증 응답 없음".into()),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn os_verify(_parent: Option<isize>, _reason: &str) -> Result<()> {
    Err("이 OS에서는 소유자 재인증을 지원하지 않음".into())
}

/// `runner::due` 보조: 보호 타이머 회차 하나를 처리하고 남길 이력을 돌려준다(store 락 안).
pub(crate) fn fire_due(
    book: &mut Book,
    id: &str,
    t: &mut Timer,
    slot: Timestamp,
    now: Timestamp,
) -> Option<HistoryEntry> {
    if !book.open_due(id, t, slot, now) {
        return None;
    }
    // 알림 전용 Active: 모델 기록은 Notified(F2). 프로세스는 없다.
    t.apply(&Event::Fire, now);
    let mut e = HistoryEntry::new(id, Kind::Fire, now);
    e.outcome = Some(Outcome::Notified);
    e.note = Some("로컬 PIN 확인 대기".into());
    Some(e)
}
