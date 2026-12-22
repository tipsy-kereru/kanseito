use super::*;
use rand::Rng;
use ring::hmac;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct Device {
    pub id: String,
    pub name: String,
    pub tz: String,
    pub modes: Vec<Ack>,
    pub version: u64,
    pub applied: u64,
    pub last_seen: Option<Timestamp>,
    pub suspended: bool,
    pub skew: i64,
    pub cached_until: Option<Timestamp>,
    /// 기기 앱이 서버가 정한 알림 강도를 안다고 알렸다.
    #[serde(default)]
    pub alert: bool,
}
pub(super) fn device(db: &Connection, id: &str) -> Result<Device> {
    get(db, "device", id)?.ok_or_else(|| DENIED.into())
}
pub(super) fn bump(db: &Connection, d: &str) -> Result<()> {
    let mut dev = device(db, d)?;
    dev.version += 1;
    put(db, "device", d, &dev)
}
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Item {
    #[serde(flatten)]
    pub slot: Slot,
    pub state: Receipt,
    pub by: String,
    pub decision: Option<String>,
    pub displayed: Option<Timestamp>,
    // First snapshot version that includes this revision or removes it on cancellation.
    #[serde(default, rename = "sentIn", skip_serializing_if = "Option::is_none")]
    pub sent_in: Option<u64>,
}
impl Item {
    pub fn new(slot: Slot) -> Self {
        Self {
            slot,
            state: Receipt::Queued,
            by: String::new(),
            decision: None,
            displayed: None,
            sent_in: None,
        }
    }
    pub fn transition(&mut self, action: Action, same: bool, delegated: bool) -> Result<()> {
        let next = self.state.step(self.slot.ack, action, same, delegated);
        require(next != self.state, NOT_PENDING)?;
        self.state = next;
        Ok(())
    }
    pub fn decide(
        &mut self,
        db: &Connection,
        action: Action,
        by: &str,
        delegated: bool,
        now: Timestamp,
    ) -> Result<()> {
        self.transition(action, true, delegated)?;
        self.decision = Some(id());
        self.by = by.into();
        remove(db, "pin", &self.slot.id)?;
        save_slot(db, self)?;
        event(db, "occurrence.decided", self, now)?;
        bump(db, &self.slot.device_id)
    }
}
pub(super) fn save_slot(db: &Connection, item: &Item) -> Result<()> {
    let s = &item.slot;
    let json = serde_json::to_string(item).db()?;
    db.execute("INSERT OR REPLACE INTO slots(id,dev,aid,due,state,v) VALUES(?1,?2,?3,?4,json_extract(?5,'$.state'),?5)",params![s.id,s.device_id,s.assignment_id,s.at.as_second(),json]).db()?;
    Ok(())
}
pub(super) fn item(db: &Connection, id: &str) -> Result<Item> {
    let s: String = db
        .query_row("SELECT v FROM slots WHERE id=?", [id], |r| r.get(0))
        .optional()
        .db()?
        .ok_or(NOT_PENDING)?;
    serde_json::from_str(&s).db()
}
pub(super) fn items(db: &Connection, d: &str) -> Result<Vec<Item>> {
    let mut q=db.prepare_cached("SELECT v FROM slots WHERE dev=? AND state IN ('queued','displayed','decided','failed') ORDER BY due").db()?;
    q.query_map([d], |r| r.get::<_, String>(0))
        .db()?
        .map(|s| serde_json::from_str(&s.db()?).db())
        .collect()
}
pub(super) fn record(
    db: &Connection,
    kind: &str,
    device: &str,
    assignment: &str,
    version: u64,
    by: &str,
    at: Timestamp,
) -> Result<()> {
    append_event(
        db,
        device,
        json!({"type":kind,"deviceId":device,"assignmentId":assignment,"version":version,"by":by,"at":at}),
    )
}
fn append_event(db: &Connection, device: &str, value: Value) -> Result<()> {
    db.execute(
        "INSERT INTO events(dev,v) VALUES(?,?)",
        params![device, value.to_string()],
    )
    .db()?;
    Ok(())
}
pub(super) fn event(db: &Connection, kind: &str, item: &Item, now: Timestamp) -> Result<()> {
    let s = &item.slot;
    let mut v = json!({"type":kind,"deviceId":s.device_id,"assignmentId":s.assignment_id,"occurrenceId":s.id,"version":s.version,"ack":s.ack,"by":item.by,"at":now});
    if item.state == Receipt::Closed {
        v["result"] = json!(match s.ack {
            Ack::Normal => "confirmed_by_user",
            Ack::Pin => "confirmed_by_server_pin",
            Ack::Server if item.by == "operator" => "released_by_operator",
            Ack::Server => "released_by_agent",
            Ack::LocalPin => return Err(DENIED.into()),
        });
    }
    append_event(db, &s.device_id, v)
}
#[derive(Serialize, Deserialize)]
struct LockedPin {
    secret: Vec<u8>,
    errors: u32,
    retry: i64,
}
fn pin_context(s: &Slot) -> String {
    format!("pin:{}:{}:{}", s.device_id, s.id, s.version)
}
pub(super) fn new_pin(db: &Connection, home: &Path, s: &Slot) -> Result<String> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, &secret::key(home, "pin-history")?);
    let mut blocked = Vec::new();
    for query in [
        "SELECT tag FROM codes WHERE dev=?1 AND active=1",
        "SELECT tag FROM codes WHERE aid=?2 AND due<=?3 AND dev=?1 ORDER BY due DESC LIMIT 2",
        "SELECT tag FROM codes WHERE aid=?2 AND due>?3 AND dev=?1 ORDER BY due LIMIT 1",
    ] {
        let mut stmt = db.prepare_cached(query).db()?;
        let args = params![s.device_id, s.assignment_id, s.at.as_second()];
        let n = stmt.parameter_count();
        for row in stmt
            .query_map(&args[..n], |r| r.get::<_, Vec<u8>>(0))
            .db()?
        {
            blocked.push(row.db()?);
        }
    }
    for _ in 0..128 {
        let pin = format!("{:04}", rand::rngs::OsRng.gen_range(0..10000));
        let tag = hmac::sign(&key, pin.as_bytes());
        if blocked.iter().any(|b| b == tag.as_ref()) {
            continue;
        }
        let locked = LockedPin {
            secret: secret::seal(home, &pin_context(s), pin.as_bytes())?,
            errors: 0,
            retry: 0,
        };
        put(db, "pin", &s.id, &locked)?;
        db.execute(
            "INSERT OR REPLACE INTO codes VALUES(?,?,?,?,?,1)",
            params![
                s.id,
                s.device_id,
                s.assignment_id,
                s.at.as_second(),
                tag.as_ref()
            ],
        )
        .db()?;
        return Ok(pin);
    }
    Err(RATE.into())
}
pub(super) fn reveal(db: &Connection, home: &Path, s: &Slot) -> Result<String> {
    let pin: LockedPin = get(db, "pin", &s.id)?.ok_or(NOT_PENDING)?;
    String::from_utf8(secret::open(home, &pin_context(s), &pin.secret)?).db()
}
fn verify(db: &Connection, home: &Path, d: &str, c: Candidate, now: Timestamp) -> Result<Value> {
    let mut i = item(db, &c.id)?;
    require(
        i.slot.device_id == d
            && i.slot.version == c.version
            && i.slot.ack == Ack::Pin
            && i.state == Receipt::Displayed,
        DENIED,
    )?;
    let mut lock: LockedPin = get(db, "pin", &c.id)?.ok_or(NOT_PENDING)?;
    let t = now.as_second();
    let (mut start, mut n) = get::<(i64, u32)>(db, "attempts", d)?.unwrap_or((t, 0));
    if t >= start + 60 {
        start = t;
        n = 0;
    }
    if t < lock.retry || n >= 20 {
        return Ok(json!({"accepted":false,"retry":lock.retry.max(if n>=20 {start+60}else{0})}));
    }
    put(db, "attempts", d, &(start, n + 1))?;
    if c.pin.len() != 4
        || !c.pin.bytes().all(|b| b.is_ascii_digit())
        || c.pin != reveal(db, home, &i.slot)?
    {
        lock.errors += 1;
        if lock.errors.is_multiple_of(5) {
            lock.retry = t + (30_i64 << (lock.errors / 5 - 1).min(4)).min(300)
        }
        put(db, "pin", &c.id, &lock)?;
        return Ok(json!({"accepted":false,"retry":lock.retry}));
    }
    i.decide(db, Action::ValidPin, "server_pin", false, now)?;
    db.execute("UPDATE codes SET active=0 WHERE id=?", [&c.id])
        .db()?;
    Ok(json!({"accepted":true}))
}
fn report(db: &Connection, home: &Path, d: &str, r: Report, now: Timestamp) -> Result<()> {
    require(identifier(&r.event_id), INVALID)?;
    let key = format!("{d}:{}", r.event_id);
    let signature = digest(&r)?;
    if let Some(old) = get::<String>(db, "receipt", &key)? {
        return require(old == signature, STALE);
    }
    let mut dev = device(db, d)?;
    if r.kind == "applied" {
        require(r.id == d && r.version <= dev.version, STALE)?;
        dev.applied = dev.applied.max(r.version);
        dev.skew = r.at.as_second() - now.as_second();
        dev.cached_until =
            get::<Option<Timestamp>>(db, "horizon", &format!("{d}:{}", dev.applied))?.flatten();
        put(db, "device", d, &dev)?;
        record(db, "schedule.applied", d, "", r.version, "device", r.at)?;
    } else {
        let issued_key = format!("{d}:{}:{}", r.id, r.version);
        let issued: Slot = get(db, "issued", &issued_key)?.ok_or(DENIED)?;
        let mut i = item(db, &r.id)?;
        require(i.slot.device_id == d && issued.device_id == d, DENIED)?;
        if i.by.is_empty()
            && matches!(
                i.state,
                Receipt::Queued | Receipt::Skipped | Receipt::Missed | Receipt::Failed
            )
            && matches!(r.kind.as_str(), "displayed" | "skipped" | "display_failed")
        {
            // A cache may have fired while a newer version was in flight.
            i = Item::new(issued);
        }
        let same = i.slot.version == r.version;
        require(same, STALE)?;
        let kind = match r.kind.as_str() {
            "displayed" => {
                i.transition(Action::Show, same, false)?;
                i.displayed = Some(r.at);
                if i.slot.ack == Ack::Pin {
                    new_pin(db, home, &i.slot)?;
                }
                "occurrence.displayed"
            }
            "display_failed" if i.state == Receipt::Queued => {
                i.state = Receipt::Failed;
                "occurrence.display_failed"
            }
            "skipped" if i.state == Receipt::Queued => {
                i.state = Receipt::Skipped;
                i.by = "device".into();
                "occurrence.skipped"
            }
            "user_confirmed" => {
                i.transition(Action::Confirm, same, false)?;
                i.by = "user".into();
                "occurrence.confirmed"
            }
            "decision_applied" => {
                i.transition(
                    Action::ApplyDecision,
                    r.decision.is_some() && r.decision == i.decision,
                    false,
                )?;
                if i.slot.ack == Ack::Pin {
                    "occurrence.confirmed"
                } else {
                    "occurrence.released"
                }
            }
            _ => return Err(DENIED.into()),
        };
        save_slot(db, &i)?;
        event(db, kind, &i, r.at)?;
        bump(db, d)?;
    }
    put(db, "receipt", &key, &signature)
}

pub(super) fn deliver(
    db: &Connection,
    home: &Path,
    d: &str,
    op: &str,
    payload: Value,
    now: Timestamp,
) -> Result<Value> {
    let mut dev = device(db, d)?;
    match op {
        "pin" => verify(db, home, d, parse(payload)?, now),
        "events" => {
            report(db, home, d, parse(payload)?, now)?;
            Ok(json!({"ok":true}))
        }
        "device" => {
            // 이후 앱이 보낼 항목을 더해도 거절하지 않게 모르는 키는 무시한다.
            #[derive(Deserialize)]
            struct Consent {
                modes: Vec<Ack>,
                #[serde(default)]
                alert: bool,
            }
            let c: Consent = parse(payload)?;
            require(modes_ok(&c.modes), INVALID)?;
            // 남은 회차나 앞으로 회차를 만들 반복 예약이 쓰는 방식을 끄면 기기가 동기화 전체를 거부한다.
            // 다음 회차를 건너뛴 주간 예약처럼 대기 회차가 없는 예약도 있다.
            let schedules = list::<Assignment>(db, "assignment")?;
            for m in dev.modes.iter().filter(|m| !c.modes.contains(m)) {
                let used: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM slots WHERE dev=? AND state='queued' AND due>? AND json_extract(v,'$.ack')=?)",
                        params![d, now.as_second() - 60, json!(m).as_str()],
                        |r| r.get(0),
                    )
                    .db()?;
                let coming = schedules
                    .iter()
                    .any(|a| a.device_id == d && a.ack == *m && !a.paused && a.next.is_some());
                require(!used && !coming, MODE_IN_USE)?;
            }
            if dev.modes != c.modes {
                let req = Request {
                    op: "device.modes".into(),
                    ..Default::default()
                };
                audit(db, "device", &req, d, now, "ok")?;
            }
            if dev.modes != c.modes || dev.alert != c.alert {
                dev.modes = c.modes;
                dev.alert = c.alert;
                put(db, "device", d, &dev)?;
            }
            Ok(json!({"ok":true}))
        }
        "sync" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Poll {
                after: u64,
            }
            let poll: Poll = parse(payload)?;
            let mut changed = false;
            if !dev.suspended {
                for mut a in list::<Assignment>(db, "assignment")?
                    .into_iter()
                    // 기기가 끈 방식의 회차는 만들지 않는다.
                    .filter(|a| a.device_id == d && dev.modes.contains(&a.ack))
                {
                    changed |= a.extend(db, now)?;
                }
            }
            if changed {
                dev.version += 1;
                put(db, "device", d, &dev)?;
            }
            if dev.version == poll.after {
                return Ok(Value::Null);
            }
            let mut packet = Snapshot {
                device_id: d.into(),
                cursor: dev.version,
                slots: vec![],
                decisions: vec![],
                reminders: vec![],
            };
            for mut i in items(db, d)? {
                let s = &i.slot;
                match i.state {
                    Receipt::Queued
                        if s.at > now
                            || (s.immediate && now.as_second() - s.at.as_second() < 60) =>
                    {
                        let k = format!("{d}:{}:{}", s.id, s.version);
                        db.execute(
                            "INSERT OR IGNORE INTO kv VALUES('issued',?,?)",
                            params![k, serde_json::to_string(s).db()?],
                        )
                        .db()?;
                        if i.sent_in.is_none() {
                            i.sent_in = Some(dev.version);
                            save_slot(db, &i)?;
                        }
                        packet.slots.push(i.slot);
                    }
                    Receipt::Queued
                        if get::<Slot>(db, "issued", &format!("{d}:{}:{}", s.id, s.version))?
                            .is_none() =>
                    {
                        let mut missed = Item::new(i.slot);
                        missed.state = Receipt::Missed;
                        save_slot(db, &missed)?;
                        event(db, "occurrence.undelivered", &missed, now)?;
                    }
                    Receipt::Decided => packet.decisions.push(Decision {
                        id: i.slot.id,
                        version: i.slot.version,
                        token: i.decision.ok_or(STORAGE)?,
                    }),
                    Receipt::Displayed if s.reminded => packet.reminders.push(i.slot.id),
                    _ => {}
                }
            }
            put(
                db,
                "horizon",
                &format!("{d}:{}", dev.version),
                &packet.slots.last().map(|s| s.at),
            )?;
            serde_json::to_value(packet).db()
        }
        _ => Err(DENIED.into()),
    }
}
