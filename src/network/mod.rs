//! Managed notifications are not executable timers. Only these DTOs cross the device boundary.
pub mod admin;
pub mod client;
pub mod link;
pub mod secret;
mod server;
pub use server::Server;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
struct Contact {
    tick: Instant,
    wall: Timestamp,
}

impl Contact {
    const TTL: Duration = Duration::from_secs(65);

    fn now() -> Self {
        Self {
            tick: Instant::now(),
            wall: Timestamp::now(),
        }
    }

    // 절전 중 단조 시계가 멈추거나 시스템 시간이 바뀌어도 오래된 접촉을 인정하지 않는다.
    fn recent(self, now: Self) -> bool {
        now.tick
            .checked_duration_since(self.tick)
            .is_some_and(|age| age < Self::TTL)
            && (0..Self::TTL.as_nanos() as i128)
                .contains(&(now.wall.as_nanosecond() - self.wall.as_nanosecond()))
    }
}

type Result<T, E = String> = std::result::Result<T, E>;
const INVALID: &str = "INVALID_INPUT";
const DENIED: &str = "FORBIDDEN";
const STALE: &str = "STALE_VERSION";
const NOT_PENDING: &str = "NOT_PENDING";
const RATE: &str = "RATE_LIMITED";
const STORAGE: &str = "STORAGE_ERROR";
const MODE_IN_USE: &str = "MODE_IN_USE";
fn terminal_report_error(code: &str) -> bool {
    matches!(code, STALE | NOT_PENDING | INVALID | DENIED)
}
const MAX_PENDING: usize = 64;
pub const RESERVED_PROFILES: [&str; 5] = ["operator", "server_pin", "user", "system", "device"];
pub const PROFILE_LIMIT: std::ops::RangeInclusive<u32> = 1..=3600;
pub fn valid_profile_hours(start: u8, end: u8) -> bool {
    start < end && end <= 24
}

fn id() -> String {
    format!("{:032x}", rand::random::<u128>())
}
fn valid(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count()<=200 && !s.chars().any(|c|c.is_control() || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn identifier(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        && !matches!(s, "." | "..")
}
fn require(ok: bool, code: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(code.into()) }
}
fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| INVALID.into())
}
trait Storage<T> {
    fn db(self) -> Result<T>;
}
impl<T, E> Storage<T> for std::result::Result<T, E> {
    fn db(self) -> Result<T> {
        self.map_err(|_| STORAGE.into())
    }
}
fn connect(home: &Path, file: &str) -> Result<Connection> {
    std::fs::create_dir_all(home).db()?;
    let db = Connection::open(home.join(file)).db()?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS kv(kind TEXT NOT NULL,k TEXT NOT NULL,v TEXT NOT NULL,PRIMARY KEY(kind,k));").db()?;
    Ok(db)
}
fn get<T: serde::de::DeserializeOwned>(db: &Connection, kind: &str, k: &str) -> Result<Option<T>> {
    let value: Option<String> = db
        .query_row("SELECT v FROM kv WHERE kind=? AND k=?", [kind, k], |r| {
            r.get(0)
        })
        .optional()
        .db()?;
    value.map(|v| serde_json::from_str(&v).db()).transpose()
}
fn put(db: &Connection, kind: &str, k: &str, v: &impl Serialize) -> Result<()> {
    db.execute(
        "INSERT INTO kv VALUES(?,?,?) ON CONFLICT(kind,k) DO UPDATE SET v=excluded.v",
        params![kind, k, serde_json::to_string(v).db()?],
    )
    .db()?;
    Ok(())
}
fn remove(db: &Connection, kind: &str, k: &str) -> Result<()> {
    db.execute("DELETE FROM kv WHERE kind=? AND k=?", [kind, k])
        .db()?;
    Ok(())
}
fn list<T: serde::de::DeserializeOwned>(db: &Connection, kind: &str) -> Result<Vec<T>> {
    let mut q = db
        .prepare_cached("SELECT v FROM kv WHERE kind=? ORDER BY rowid")
        .db()?;
    let rows = q.query_map([kind], |r| r.get::<_, String>(0)).db()?;
    rows.map(|r| serde_json::from_str(&r.db()?).db()).collect()
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ack {
    #[default]
    Normal,
    Pin,
    Server,
    LocalPin,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Receipt {
    #[default]
    Queued,
    Displayed,
    Decided,
    Closed,
    Skipped,
    Failed,
    Missed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Show,
    Confirm,
    ValidPin,
    Operator,
    Bot,
    ApplyDecision,
    #[cfg(test)]
    Restart,
}
impl Receipt {
    fn step(self, mode: Ack, action: Action, same_key: bool, delegated: bool) -> Self {
        use Action::*;
        use Receipt::*;
        if !same_key {
            return self;
        }
        match (self, action) {
            (Queued, Show) => Displayed,
            (Displayed, Confirm) if mode == Ack::Normal => Closed,
            (Displayed, ValidPin) if mode == Ack::Pin => Decided,
            (Displayed, ValidPin) if mode == Ack::LocalPin => Closed,
            (Displayed, Operator) if mode == Ack::Server => Decided,
            (Displayed, Bot) if mode == Ack::Server && delegated => Decided,
            (Decided, ApplyDecision) => Closed,
            _ => self,
        }
    }
}
#[derive(Debug, PartialEq)]
enum WriteGate {
    Deny,
    Replay,
    Mutate,
}
fn gate(authorized: bool, current: bool, known: bool, identical: bool) -> WriteGate {
    match (authorized, current, known, identical) {
        (true, _, true, true) => WriteGate::Replay,
        (true, true, false, _) => WriteGate::Mutate,
        _ => WriteGate::Deny,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Slot {
    pub id: String,
    pub assignment_id: String,
    pub device_id: String,
    pub version: u64,
    pub original: Timestamp,
    pub at: Timestamp,
    pub title: String,
    pub message: String,
    pub ack: Ack,
    pub immediate: bool,
    pub reminded: bool,
    /// 서버가 정한 알림 강도. 없으면 기기 설정을 따른다. 이전 앱은 모르는 키가 든 동기화 전체를 거부하므로
    /// 있을 때만 보낸다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<crate::settings::AlertStyle>,
}
impl Slot {
    fn validate(&self, device: &str, modes: &[Ack]) -> Result<()> {
        require(
            self.device_id == device
                && identifier(&self.id)
                && identifier(&self.assignment_id)
                && self.version > 0
                && valid(&self.title)
                && valid(&self.message)
                && self.ack != Ack::LocalPin
                && modes.contains(&self.ack),
            DENIED,
        )
    }
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Decision {
    id: String,
    version: u64,
    token: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Snapshot {
    device_id: String,
    cursor: u64,
    slots: Vec<Slot>,
    decisions: Vec<Decision>,
    reminders: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Report {
    event_id: String,
    id: String,
    version: u64,
    kind: String,
    at: Timestamp,
    decision: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Candidate {
    id: String,
    version: u64,
    pin: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_conforms_to_lean() {
        #[derive(Deserialize)]
        struct Cases {
            receipts: Vec<[usize; 6]>,
            writes: Vec<[usize; 5]>,
        }
        let cases: Cases =
            serde_json::from_str(include_str!("../../formal/fixtures/confirm.json")).unwrap();
        assert_eq!(cases.receipts.len(), 448);
        assert_eq!(cases.writes.len(), 16);
        for [m, s, a, k, d, out] in cases.receipts {
            let mode = [Ack::Normal, Ack::Pin, Ack::Server, Ack::LocalPin][m];
            let state = [
                Receipt::Queued,
                Receipt::Displayed,
                Receipt::Decided,
                Receipt::Closed,
            ][s];
            let action = [
                Action::Show,
                Action::Confirm,
                Action::ValidPin,
                Action::Operator,
                Action::Bot,
                Action::ApplyDecision,
                Action::Restart,
            ][a];
            assert_eq!(state.step(mode, action, k == 1, d == 1) as usize, out);
        }
        for [a, v, k, i, out] in cases.writes {
            assert_eq!(gate(a == 1, v == 1, k == 1, i == 1) as usize, out)
        }
    }
}
