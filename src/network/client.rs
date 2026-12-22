//! Local disk is the source of truth while the server sleeps. Never hold the cache lock across I/O to a peer.
use super::*;
use serde_json::json;
#[cfg(test)]
mod tests;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    thread,
    time::Duration,
};

#[derive(Serialize, Deserialize, Clone)]
struct Enrollment {
    id: String,
    name: String,
    modes: Vec<Ack>,
    source: String,
}
#[derive(Default, Serialize, Deserialize)]
struct Sync {
    cursor: u64,
    last: Option<Timestamp>,
    error: Option<String>,
}
impl Sync {
    fn online(&self, now: Timestamp) -> bool {
        self.error.is_none()
            && self
                .last
                .is_some_and(|t| now.as_second() - t.as_second() < 60)
    }
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Alert {
    pub slot: Slot,
    pub shown: bool,
    pub muted: bool,
    pub failed: bool,
}
#[derive(Default, Clone, PartialEq)]
pub struct Status {
    pub device: String,
    pub name: String,
    pub source: String,
    pub last: Option<Timestamp>,
    pub online: bool,
    pub error: Option<String>,
    pub pending: Vec<Alert>,
    pub next: Vec<Slot>,
    pub modes: Vec<Ack>,
    pub version: u64,
}
pub struct Client {
    home: PathBuf,
    db: Mutex<Connection>,
    /// `device` 요청의 차례. 늦게 도착한 이전 방식이 새 방식을 되돌리지 않게 서버의 답까지 쥔다.
    consent: Mutex<()>,
    /// 지금 연결된 서버에 허용 방식을 알렸다. 어느 쪽이든 통신에 실패하면 다시 알린다(서버 재시작·업데이트).
    announced: AtomicBool,
}
/// 서버에 알리는 이 기기의 허용 방식과 앱 기능.
fn consent(modes: &[Ack]) -> Value {
    json!({"modes": modes, "alert": true})
}
/// 서버가 `device` 요청을 받아들이지 않았다고 답했다(`HTTP 404`는 이 요청을 모르는 이전 서버).
fn refused(code: &str) -> bool {
    matches!(code, INVALID | DENIED | MODE_IN_USE | "HTTP 404")
}
fn enqueue(
    db: &Connection,
    id: &str,
    version: u64,
    kind: &str,
    decision: Option<String>,
    at: Timestamp,
) -> Result<()> {
    let r = Report {
        event_id: super::id(),
        id: id.into(),
        version,
        kind: kind.into(),
        at,
        decision,
    };
    db.execute(
        "INSERT INTO outbox(v) VALUES(?)",
        [serde_json::to_string(&r).db()?],
    )
    .db()?;
    Ok(())
}
fn queue(db: &Connection, slot: &Slot) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO future VALUES(?,?,?,?)",
        params![
            slot.id,
            slot.assignment_id,
            slot.at.as_millisecond(),
            serde_json::to_string(slot).db()?
        ],
    )
    .db()?;
    Ok(())
}
fn due(db: &Connection, now: Timestamp) -> Result<()> {
    let mut q = db
        .prepare_cached("SELECT v FROM future WHERE due<=? ORDER BY due DESC")
        .db()?;
    let mut seen = std::collections::HashSet::new();
    let mut n: usize = db
        .query_row("SELECT count(*) FROM kv WHERE kind='alert'", [], |r| {
            r.get(0)
        })
        .db()?;
    let slots = q
        .query_map([now.as_millisecond()], |r| r.get::<_, String>(0))
        .db()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .db()?;
    for value in slots {
        let s: Slot = serde_json::from_str(&value).db()?;
        if n >= MAX_PENDING {
            break;
        }
        if get::<bool>(db, "consumed", &s.id)?.is_none() {
            if !seen.insert(s.assignment_id.clone())
                || (s.immediate && now.as_second() - s.at.as_second() > 60)
            {
                enqueue(db, &s.id, s.version, "skipped", None, now)?;
            } else {
                let alert = Alert {
                    slot: s.clone(),
                    shown: false,
                    muted: false,
                    failed: false,
                };
                put(db, "alert", &s.id, &alert)?;
                n += 1;
            }
            put(db, "consumed", &s.id, &true)?;
        }
        db.execute("DELETE FROM future WHERE id=?", [&s.id]).db()?;
    }
    Ok(())
}
fn enrolled(db: &Connection) -> Result<Enrollment> {
    get(db, "config", "enrollment")?.ok_or_else(|| "UNPAIRED".into())
}
fn synced(db: &Connection) -> Result<Sync> {
    Ok(get(db, "config", "sync")?.unwrap_or_default())
}
// Check again after I/O: a late poll must not clear a confirmed credential failure,
// apply stale work or mutate another enrollment's queue.
fn active_sync(db: &Connection, id: &str) -> Result<Sync> {
    require(enrolled(db)?.id == id, STALE)?;
    let state = synced(db)?;
    if let Some(code @ ("EXPIRED" | "REVOKED")) = state.error.as_deref() {
        return Err(code.into());
    }
    Ok(state)
}

fn apply(db: &Connection, packet: Snapshot, now: Timestamp) -> Result<()> {
    let e = enrolled(db)?;
    require(
        packet.device_id == e.id && packet.slots.len() <= 65536,
        DENIED,
    )?;
    let state = synced(db)?;
    require(packet.cursor >= state.cursor, STALE)?;
    due(db, now)?;
    if packet.cursor != state.cursor {
        db.execute("DELETE FROM future", []).db()?;
        for s in packet.slots {
            s.validate(&e.id, &e.modes)?;
            if get::<bool>(db, "consumed", &s.id)?.is_none() {
                queue(db, &s)?;
            }
        }
        for decision in packet.decisions {
            if let Some(alert) = get::<Alert>(db, "alert", &decision.id)? {
                require(
                    alert.shown
                        && alert.slot.version == decision.version
                        && matches!(alert.slot.ack, Ack::Server | Ack::Pin)
                        && identifier(&decision.token),
                    DENIED,
                )?;
                remove(db, "alert", &decision.id)?;
                enqueue(
                    db,
                    &decision.id,
                    decision.version,
                    "decision_applied",
                    Some(decision.token),
                    now,
                )?;
            }
        }
        for id in packet.reminders {
            if let Some(mut a) = get::<Alert>(db, "alert", &id)?
                && a.shown
                && !a.slot.reminded
            {
                a.slot.reminded = true;
                put(db, "alert", &id, &a)?;
            }
        }
        enqueue(db, &e.id, packet.cursor, "applied", None, now)?;
    }
    put(
        db,
        "config",
        "sync",
        &Sync {
            cursor: packet.cursor,
            last: Some(now),
            error: None,
        },
    )
}
/// D3 ②가 지키는 미결 관리 의무: 아직 확인하지 않은 회차(`alert`; 표시 전·후 모두)와 서버에 전달하지
/// 못한 확인 결과(`user_confirmed`·`decision_applied`)의 합. 확인하면 `alert`가 같은 트랜잭션에서
/// outbox 행으로 바뀌므로 이중으로 세지 않는다. 표시·건너뜀·동기화 보고는 의무가 아니다.
fn obligations(db: &Connection) -> Result<usize> {
    db.query_row(
        "SELECT (SELECT count(*) FROM kv WHERE kind='alert') + (SELECT count(*) FROM outbox WHERE json_extract(v,'$.kind') IN ('user_confirmed','decision_applied'))",
        [],
        |r| r.get(0),
    )
    .db()
}
/// 의무를 비상 폐기(`forget`)한 흔적: 미확인으로 분류된 회차가 남아 있다.
fn has_abandoned(db: &Connection) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM kv WHERE kind='unacknowledged')",
        [],
        |r| r.get(0),
    )
    .db()
}
/// 캐시에 있는 등록·미확인·예정 상태. 회차를 옮기거나 쓰지 않는다.
fn read(db: &Connection, e: Enrollment, now: Timestamp) -> Result<Status> {
    let s = synced(db)?;
    let next = {
        let mut q = db
            .prepare_cached("SELECT v FROM future GROUP BY aid HAVING due=min(due) ORDER BY due")
            .db()?;
        q.query_map([], |r| r.get::<_, String>(0))
            .db()?
            .map(|r| serde_json::from_str(&r.db()?).db())
            .collect::<Result<Vec<Slot>>>()?
    };
    let pending = list(db, "alert")?;
    let rejected: Option<String> = db.query_row(
        "SELECT json_extract(v,'$.rejected') FROM outbox WHERE json_extract(v,'$.rejected') IS NOT NULL ORDER BY n DESC LIMIT 1",
        [], |r| r.get(0),
    ).optional().db()?;
    let online = s.online(now);
    Ok(Status {
        device: e.id,
        name: e.name,
        source: e.source,
        last: s.last,
        online,
        error: s
            .error
            .or_else(|| rejected.map(|code| format!("REPORT_REJECTED: {code}"))),
        pending,
        next,
        modes: e.modes,
        version: s.cursor,
    })
}
fn read_only(file: &Path) -> Result<Connection> {
    Connection::open_with_flags(
        file,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .db()
}
/// CLI·MCP용: 앱이 저장한 캐시만 읽는다(서버에 연결하지 않고 확인·동기화도 하지 않는다). 등록 전이면 `None`.
pub fn cached(home: &Path) -> Result<Option<Status>> {
    let file = home.join("managed.sqlite");
    if !file.is_file() {
        return Ok(None);
    }
    let db = read_only(&file)?;
    // 앱이 예정 회차를 미확인으로 옮기는 중에도 한 시점만 읽는다.
    let tx = db.unchecked_transaction().db()?;
    get::<Enrollment>(&tx, "config", "enrollment")?
        .map(|e| read(&tx, e, Timestamp::now()))
        .transpose()
}
/// 데이터 폴더의 클라이언트 캐시(`managed.sqlite`)에서 `mode::State`를 읽는다. 읽기 전용으로 열고
/// 서버에 연결하지 않으며 클라이언트 스레드가 없어도 된다(`server`·`local` 모드의 GUI도 쓴다).
/// 캐시가 없으면 의무 0이다. `mode`·`server_stop_ack`는 호출자(설정과 화면)가 안다.
pub fn mode_state(
    home: &Path,
    mode: crate::mode::Mode,
    server_stop_ack: bool,
) -> Result<crate::mode::State> {
    let file = home.join("managed.sqlite");
    let (pending, abandoned) = if file.is_file() {
        let db = read_only(&file)?;
        (obligations(&db)?, has_abandoned(&db)?)
    } else {
        (0, false)
    };
    Ok(crate::mode::State {
        mode,
        pending,
        abandoned,
        server_stop_ack,
    })
}
impl Client {
    /// 실행 중인 클라이언트가 보는 미결 의무 수(`mode_state`와 같은 정의).
    pub fn obligations(&self) -> Result<usize> {
        obligations(&*self.db.lock().db()?)
    }
    pub fn open(home: &Path) -> Result<Arc<Self>> {
        let db = connect(home, "managed.sqlite")?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS future(id TEXT PRIMARY KEY,aid TEXT,due INTEGER,v TEXT, UNIQUE(aid,due)); CREATE INDEX IF NOT EXISTS due_time ON future(due); CREATE TABLE IF NOT EXISTS outbox(n INTEGER PRIMARY KEY AUTOINCREMENT,v TEXT);") .db()?;
        // Quarantine in place so rejected confirmations still count as undelivered obligations.
        db.execute_batch("CREATE INDEX IF NOT EXISTS outbox_ready ON outbox(n) WHERE json_extract(v,'$.rejected') IS NULL;
                          CREATE INDEX IF NOT EXISTS outbox_rejected ON outbox(n) WHERE json_extract(v,'$.rejected') IS NOT NULL;").db()?;
        let registration = get::<Enrollment>(&db, "config", "enrollment")?;
        let me = Arc::new(Self {
            home: home.join("peer"),
            db: Mutex::new(db),
            consent: Mutex::new(()),
            announced: AtomicBool::new(false),
        });
        if let Some(e) = registration {
            me.spawn(&e.id);
        }
        Ok(me)
    }
    pub fn enroll(self: &Arc<Self>, invite: &str, name: &str, modes: Vec<Ack>) -> Result<String> {
        require(
            valid(name) && !modes.is_empty() && !modes.contains(&Ack::LocalPin),
            INVALID,
        )?;
        require(
            get::<Enrollment>(&*self.db.lock().db()?, "config", "enrollment")?.is_none(),
            "ALREADY_PAIRED",
        )?;
        let zone = jiff::tz::TimeZone::system();
        let names: Vec<String> = parse(json!(modes))?;
        let id = link::Peer::enroll(
            &self.home,
            invite,
            name,
            &names,
            zone.iana_name().unwrap_or("UTC"),
        )?;
        let binding = Enrollment {
            id: id.clone(),
            name: name.into(),
            modes,
            source: link::server_identity(invite)?,
        };
        put(&*self.db.lock().db()?, "config", "enrollment", &binding)?;
        self.spawn(&id);
        Ok(id)
    }
    /// 이 기기가 `mode`를 허용할지 바꾼다(일반 확인은 늘 허용). 서버가 보낼 수 있는 방식을 기기가 거부하면 동기화 전체가 멈추므로,
    /// 켤 때는 기기에 먼저, 끌 때는 서버가 받아들인 뒤에 적용한다.
    pub fn allow(&self, mode: Ack, on: bool) -> Result<()> {
        require(matches!(mode, Ack::Pin | Ack::Server), INVALID)?;
        let _turn = self.consent.lock().db()?;
        let old = {
            let db = self.db.lock().db()?;
            require(synced(&db)?.online(Timestamp::now()), "OFFLINE")?;
            enrolled(&db)?
        };
        let peer = link::Peer::load_for(&self.home, &old.id)?;
        let set = |modes: Vec<Ack>| -> Result<()> {
            let db = self.db.lock().db()?;
            let mut e = enrolled(&db)?;
            require(e.id == old.id, STALE)?;
            e.modes = modes;
            put(&db, "config", "enrollment", &e)
        };
        // 화면이 아니라 저장된 값에서 한 방식만 바꿔, 잇따른 변경이 서로를 되돌리지 않는다.
        let mut modes = old.modes.clone();
        modes.retain(|m| *m != mode);
        if on {
            modes.push(mode);
            set(modes.clone())?;
        }
        match peer.call("device", consent(&modes)) {
            Ok(_) => set(modes),
            Err(code) => {
                if refused(&code) || matches!(code.as_str(), RATE | "UNREACHABLE") {
                    set(old.modes.clone())?;
                } else {
                    // 서버가 받아들였는지 모르면 넓은 쪽으로 두고 다시 알려 서버를 맞춘다.
                    self.announced.store(false, SeqCst);
                }
                Err(code)
            }
        }
    }
    /// 허용 방식과 앱 기능을 알린다. 이 요청을 모르는 이전 서버와도 계속 동작한다.
    fn announce(&self, peer: &link::Peer, id: &str) -> Result<()> {
        let _turn = self.consent.lock().db()?;
        let modes = {
            let db = self.db.lock().db()?;
            active_sync(&db, id)?;
            enrolled(&db)?.modes
        };
        match peer.call("device", consent(&modes)) {
            Err(code) if !refused(&code) => Err(code),
            _ => Ok(()),
        }
    }
    pub fn forget(&self, expected: &str) -> Result<()> {
        let mut db = self.db.lock().db()?;
        let tx = db.transaction().db()?;
        require(enrolled(&tx)?.id == expected, STALE)?;
        tx.execute_batch("UPDATE kv SET kind='unacknowledged' WHERE kind='alert';
            INSERT INTO kv(kind,k,v) SELECT 'unacknowledged','report:'||n,json_remove(v,'$.decision') FROM outbox
                WHERE json_extract(v,'$.kind') IN ('user_confirmed','decision_applied');
            DELETE FROM kv WHERE kind IN ('config','consumed'); DELETE FROM future; DELETE FROM outbox;").db()?;
        link::Peer::forget(&self.home)?;
        tx.commit().db()
    }
    fn spawn(self: &Arc<Self>, id: &str) {
        // 앱을 켠 채 다시 등록하면 새 연결에도 알린다.
        self.announced.store(false, SeqCst);
        for poll in [false, true] {
            let weak = Arc::downgrade(self);
            let id = id.to_owned();
            thread::spawn(move || worker(weak, poll, id));
        }
    }
    pub fn tick(&self) -> Result<Status> {
        let mut db = self.db.lock().db()?;
        let tx = db.transaction().db()?;
        let Some(e) = get::<Enrollment>(&tx, "config", "enrollment")? else {
            return Ok(Status::default());
        };
        let now = Timestamp::now();
        due(&tx, now)?;
        let status = read(&tx, e, now)?;
        tx.commit().db()?;
        Ok(status)
    }
    pub fn shown(&self, id: &str, success: bool) -> Result<()> {
        let mut db = self.db.lock().db()?;
        let tx = db.transaction().db()?;
        let mut a = get::<Alert>(&tx, "alert", id)?.ok_or(NOT_PENDING)?;
        if !a.shown && (success || !a.failed) {
            a.shown = success;
            a.failed = !success;
            put(&tx, "alert", id, &a)?;
            enqueue(
                &tx,
                id,
                a.slot.version,
                if success {
                    "displayed"
                } else {
                    "display_failed"
                },
                None,
                Timestamp::now(),
            )?;
        }
        tx.commit().db()
    }
    pub fn mute(&self, id: &str) -> Result<()> {
        let db = self.db.lock().db()?;
        let mut a = get::<Alert>(&db, "alert", id)?.ok_or(NOT_PENDING)?;
        a.muted = true;
        put(&db, "alert", id, &a)
    }
    pub fn confirm(&self, id: &str, pin: &str) -> Result<()> {
        let (version, device, last) = {
            let mut db = self.db.lock().db()?;
            let tx = db.transaction().db()?;
            let a = get::<Alert>(&tx, "alert", id)?.ok_or(NOT_PENDING)?;
            require(a.shown, NOT_PENDING)?;
            if a.slot.ack == Ack::Normal {
                remove(&tx, "alert", id)?;
                enqueue(
                    &tx,
                    id,
                    a.slot.version,
                    "user_confirmed",
                    None,
                    Timestamp::now(),
                )?;
                return tx.commit().db();
            }
            require(a.slot.ack == Ack::Pin, DENIED)?;
            require(
                pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit()),
                INVALID,
            )?;
            let s = synced(&tx)?;
            require(s.online(Timestamp::now()), "OFFLINE")?;
            (a.slot.version, enrolled(&tx)?.id, s.last)
        };
        let reply = link::Peer::load_for(&self.home, &device)
            .and_then(|peer| peer.call("pin", json!({"id":id,"version":version,"pin":pin})));
        if let Err(e) = &reply
            && matches!(
                e.as_str(),
                "EXPIRED"
                    | "REVOKED"
                    | "UNREACHABLE"
                    | "LINK_IO"
                    | "LINK_CLOSED"
                    | "TLS_FAILED"
                    | "SERVER_PIN_MISMATCH"
            )
        {
            self.record_failure(&device, last, e)?;
        }
        let reply = reply?;
        active_sync(&*self.db.lock().db()?, &device)?;
        if reply["accepted"] == true {
            Ok(())
        } else if reply["retry"].as_i64().unwrap_or_default() > Timestamp::now().as_second() {
            Err(RATE.into())
        } else {
            Err("WRONG_PIN".into())
        }
    }
    fn record_failure(&self, id: &str, last: Option<Timestamp>, error: &str) -> Result<bool> {
        let db = self.db.lock().db()?;
        let mut state = active_sync(&db, id)?;
        let blocked = matches!(error, "EXPIRED" | "REVOKED");
        if !blocked && last != state.last {
            return Ok(true);
        }
        let code = match error {
            "EXPIRED"
            | "REVOKED"
            | "PENDING"
            | "REJECTED"
            | DENIED
            | STORAGE
            | "SERVER_PIN_MISMATCH" => error,
            _ => "OFFLINE",
        };
        if state.error.as_deref() != Some(code) {
            let tx = db.unchecked_transaction().db()?;
            state.error = Some(code.into());
            put(&tx, "config", "sync", &state)?;
            // Only a server-confirmed revocation stops cached future alerts; shown or
            // undelivered obligations stay until explicit forget.
            if code == "REVOKED" {
                tx.execute("DELETE FROM future", []).db()?;
            }
            tx.commit().db()?;
        }
        Ok(!blocked)
    }

    fn send(&self, peer: &link::Peer, id: &str) -> Result<bool> {
        let row: Option<(i64, String)> = {
            let db = self.db.lock().db()?;
            active_sync(&db, id)?;
            db.query_row("SELECT n,v FROM outbox WHERE json_extract(v,'$.rejected') IS NULL ORDER BY n LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            }).optional().db()?
        };
        if let Some((n, v)) = row {
            let rejected = peer.report(serde_json::from_str(&v).db()?)?;
            let db = self.db.lock().db()?;
            active_sync(&db, id)?;
            if let Some(code) = rejected {
                db.execute(
                    "UPDATE outbox SET v=json_set(v,'$.rejected',?) WHERE n=?",
                    params![code, n],
                )
                .db()?;
            } else {
                db.execute("DELETE FROM outbox WHERE n=?", [n]).db()?;
            }
            return Ok(true);
        }
        Ok(false)
    }
    fn receive(&self, peer: &link::Peer, id: &str) -> Result<()> {
        let cursor = {
            let db = self.db.lock().db()?;
            let state = active_sync(&db, id)?;
            if db
                .query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE json_extract(v,'$.rejected') IS NULL)", [], |r| {
                    r.get::<_, bool>(0)
                })
                .db()?
            {
                return Ok(());
            }
            state.cursor
        };
        let data = peer.call("sync", json!({"after":cursor}))?;
        let mut db = self.db.lock().db()?;
        let tx = db.transaction().db()?;
        active_sync(&tx, id)?;
        let now = Timestamp::now();
        if data.is_null() {
            put(
                &tx,
                "config",
                "sync",
                &Sync {
                    cursor,
                    last: Some(now),
                    error: None,
                },
            )?;
        } else {
            apply(&tx, parse(data)?, now)?;
        }
        tx.commit().db()
    }
}
fn worker(weak: Weak<Client>, poll: bool, id: String) {
    let mut peer = None;
    let mut delay = 1u64;
    while let Some(me) = weak.upgrade() {
        let Ok(start) = me.db.lock().db().and_then(|db| active_sync(&db, &id)) else {
            break;
        };
        let result: Result<bool> = (|| {
            if peer.is_none() {
                peer = Some(link::Peer::load_for(&me.home, &id)?);
            }
            let p = peer.as_ref().ok_or(STORAGE)?;
            if poll {
                me.receive(p, &id)?;
                Ok(false)
            } else {
                // 먼저 표시해, 알리는 동안 난 다른 실패가 지워지지 않는다.
                if !me.announced.swap(true, SeqCst) {
                    me.announce(p, &id)?;
                }
                me.send(p, &id)
            }
        })();
        let wait = match result {
            Ok(true) => continue,
            Ok(false) => {
                delay = 1;
                Duration::from_millis(400)
            }
            Err(err) => {
                peer = None;
                me.announced.store(false, SeqCst);
                if !matches!(me.record_failure(&id, start.last, &err), Ok(true)) {
                    break;
                }
                let wait = Duration::from_millis(delay * 1000 + u64::from(rand::random::<u8>()));
                delay = (delay * 2).min(30);
                wait
            }
        };
        drop(me);
        thread::sleep(wait);
    }
}
