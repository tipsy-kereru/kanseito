use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
};
mod commands;
mod delivery;
mod rules;
use delivery::*;
use rules::*;

fn digest(value: &impl Serialize) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).db()?)
    ))
}

// Also sweep devices revoked before this cleanup existed. Keep the audit and event journals.
fn purge_revoked(db: &Connection) -> Result<()> {
    db.execute_batch(
        "DELETE FROM kv WHERE kind IN ('assignment','issued')
             AND json_extract(v,'$.deviceId') NOT IN (SELECT k FROM kv WHERE kind='device');
         DELETE FROM kv WHERE kind='pin' AND k IN
             (SELECT id FROM slots WHERE dev NOT IN (SELECT k FROM kv WHERE kind='device'));
         DELETE FROM kv WHERE kind='last_rejection' AND k NOT IN (SELECT k FROM kv WHERE kind='device');
         DELETE FROM codes WHERE dev NOT IN (SELECT k FROM kv WHERE kind='device');
         DELETE FROM slots WHERE dev NOT IN (SELECT k FROM kv WHERE kind='device');",
    )
    .db()
}

struct Presence {
    since: Instant,
    latest: Contact,
    synced: Option<Contact>,
    up: bool,
}

impl Presence {
    fn online(&self, now: Contact) -> bool {
        self.up && self.latest.recent(now)
    }

    fn can_remind(&self, now: Contact) -> bool {
        self.online(now) && self.synced.is_some_and(|sync| sync.recent(now))
    }

    fn down(&mut self, tick: Instant) {
        self.up = false;
        self.since = tick;
        self.synced = None;
    }

    fn disconnect(&self, db: &Connection, id: &str, now: Contact) -> Result<()> {
        let at = self
            .latest
            .wall
            .saturating_add(Contact::TTL)
            .db()?
            .min(now.wall);
        transition(db, id, "device.disconnect", at)
    }
}

// Anchor to the audit tail for console ordering without consuming bot cursors or quotas.
fn transition(db: &Connection, id: &str, op: &str, at: Timestamp) -> Result<()> {
    let row = json!({"by":"system","deviceId":id,"op":op,"at":at});
    db.execute(
        "INSERT INTO presence_log(audit_seq,dev,v) SELECT coalesce(max(seq),0),?,? FROM audit",
        params![id, row.to_string()],
    )
    .db()?;
    db.execute(
        "DELETE FROM presence_log WHERE seq <= last_insert_rowid()-500",
        [],
    )
    .db()?;
    Ok(())
}

pub struct Server {
    home: PathBuf,
    db: Mutex<Connection>,
    host: Mutex<Option<link::Host>>,
    waiters: Mutex<HashMap<String, Arc<Condvar>>>,
    // Always under the DB lock, never held across a poll wait.
    presence: Mutex<HashMap<String, Presence>>,
    _lock: std::fs::File,
}
impl Server {
    pub fn open(home: &Path) -> Result<Arc<Self>> {
        std::fs::create_dir_all(home).db()?;
        let lock = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(home.join("server.lock"))
            .db()?;
        lock.try_lock().map_err(|_| "SERVER_ALREADY_RUNNING")?;
        let db = connect(home, "server.sqlite")?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS slots(id TEXT PRIMARY KEY,dev TEXT,aid TEXT,due INTEGER,state TEXT,v TEXT);
            CREATE INDEX IF NOT EXISTS device_slots ON slots(dev,state,due);
            CREATE INDEX IF NOT EXISTS assignment_slots ON slots(aid,due);
            CREATE TABLE IF NOT EXISTS codes(id TEXT PRIMARY KEY,dev TEXT,aid TEXT,due INTEGER,tag BLOB,active INTEGER);
            CREATE TABLE IF NOT EXISTS events(cursor INTEGER PRIMARY KEY AUTOINCREMENT,dev TEXT,v TEXT);
            CREATE TABLE IF NOT EXISTS audit(seq INTEGER PRIMARY KEY,actor TEXT,t INTEGER,dev TEXT,v TEXT);
            CREATE TABLE IF NOT EXISTS presence_log(seq INTEGER PRIMARY KEY,audit_seq INTEGER,dev TEXT,v TEXT);
            CREATE INDEX IF NOT EXISTS hourly ON audit(actor,t);
            CREATE INDEX IF NOT EXISTS hourly_ok ON audit(actor,t) WHERE json_extract(v,'$.result')='ok';").db()?;
        let tx = db.unchecked_transaction().db()?;
        purge_revoked(&tx)?;
        tx.commit().db()?;
        Ok(Arc::new(Self {
            home: home.into(),
            db: Mutex::new(db),
            host: Mutex::new(None),
            waiters: Mutex::new(HashMap::new()),
            presence: Mutex::new(HashMap::new()),
            _lock: lock,
        }))
    }
    pub fn start(self: &Arc<Self>) -> Result<()> {
        let server = self.clone();
        admin::serve(
            &self.home,
            Arc::new(move |actor, req| server.command(Some(actor), req, Timestamp::now())),
        )?;
        let addr = get::<String>(&*self.db.lock().db()?, "config", "bind")?;
        if let Some(addr) = addr {
            self.bind(&addr)?;
        }
        Ok(())
    }
    fn bind(self: &Arc<Self>, addr: &str) -> Result<()> {
        let mut host = self.host.lock().db()?;
        let server = Arc::downgrade(self);
        let next = link::Host::start(
            &self.home,
            addr,
            Arc::new(move |dev, op, body| {
                server
                    .upgrade()
                    .ok_or("SERVER_UNAVAILABLE")?
                    .incoming(dev, op, body)
            }),
        )?;
        put(&*self.db.lock().db()?, "config", "bind", &addr)?;
        let server = Arc::downgrade(self);
        let current = next.binding_check();
        next.set_linker(Arc::new(move |dev, info, approve| {
            let server = server.upgrade().ok_or("SERVER_UNAVAILABLE")?;
            let host = server.host.lock().db()?;
            require(host.as_ref().is_some_and(&current), "NOT_LISTENING")?;
            server.enroll_linked(dev, info, approve)
        }));
        let server = Arc::downgrade(self);
        next.watch_presence(move || {
            if let Some(server) = server.upgrade() {
                let db = server.db.lock().db()?;
                server.expire_at(&db, Contact::now())?;
            }
            Ok(())
        });
        let previous = host.replace(next);
        drop(host);
        drop(previous);
        Ok(())
    }
    /// A link ticket admits exactly its first enrollment: create the device row, let the host
    /// issue the certificate and audit it in one transaction (lock order: DB, then device book).
    fn enroll_linked(
        &self,
        id: &str,
        info: &Value,
        approve: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        let dev = new_device(id, &info["name"], &info["tz"], &info["modes"])?;
        let mut db = self.db.lock().db()?;
        let tx = db.transaction().db()?;
        require(
            get::<Device>(&tx, "device", id)?.is_none(),
            "DUPLICATE_DEVICE",
        )?;
        put(&tx, "device", id, &dev)?;
        let req = Request {
            op: "link.enroll".into(),
            id: info["link"].as_str().ok_or(INVALID)?.into(),
            ..Default::default()
        };
        audit(&tx, "operator", &req, id, Timestamp::now(), "ok")?;
        approve()?;
        tx.commit().db()
    }
    // Register and signal under the DB lock so a commit cannot slip between version check and sleep.
    fn signal(&self, id: &str) -> Result<()> {
        if let Some(waiter) = self.waiters.lock().db()?.get(id) {
            waiter.notify_all();
        }
        Ok(())
    }

    fn expire_at(&self, db: &Connection, now: Contact) -> Result<()> {
        let mut presence = self.presence.lock().db()?;
        for (id, p) in presence.iter_mut() {
            if p.up && now.tick >= p.latest.tick && !p.latest.recent(now) {
                let tx = db.unchecked_transaction().db()?;
                p.disconnect(&tx, id, now)?;
                tx.commit().db()?;
                p.down(now.tick);
            }
        }
        Ok(())
    }

    fn arrive(&self, db: &Connection, d: &str, op: &str, arrived: Contact) -> Result<u64> {
        let mut dev = device(db, d)?;
        require(matches!(op, "sync" | "events" | "pin" | "device"), DENIED)?;
        if dev.suspended {
            return Ok(dev.version);
        }
        let mut presence = self.presence.lock().db()?;
        let mut previous = presence.get_mut(d);
        if previous
            .as_ref()
            .is_some_and(|p| arrived.tick < p.latest.tick || arrived.tick < p.since)
        {
            return Ok(dev.version);
        }
        let first = dev.last_seen.is_none();
        dev.last_seen = Some(arrived.wall);
        if let Some(p) = previous.as_mut().filter(|p| p.online(arrived)) {
            put(db, "device", d, &dev)?;
            p.latest = arrived;
        } else {
            let tx = db.unchecked_transaction().db()?;
            if let Some(p) = previous.filter(|p| p.up) {
                p.disconnect(&tx, d, arrived)?;
            }
            let op = if first {
                "device.connect"
            } else {
                "device.reconnect"
            };
            transition(&tx, d, op, arrived.wall)?;
            put(&tx, "device", d, &dev)?;
            tx.commit().db()?;
            presence.insert(
                dev.id,
                Presence {
                    since: arrived.tick,
                    latest: arrived,
                    synced: None,
                    up: true,
                },
            );
        }
        Ok(dev.version)
    }

    fn incoming(&self, d: &str, op: &str, payload: Value) -> Result<Value> {
        let mut db = self.db.lock().db()?;
        // Sample both clocks in arrival order so concurrent requests cannot mimic a rollback.
        let arrived = Contact::now();
        let version = self.arrive(&db, d, op, arrived)?;
        if op == "sync"
            && let Some(after) = payload["after"].as_u64()
            && after == version
        {
            let waiter = self
                .waiters
                .lock()
                .db()?
                .entry(d.to_owned())
                .or_default()
                .clone();
            (db, _) = waiter
                .wait_timeout_while(db, Duration::from_secs(25), |db| {
                    device(db, d).is_ok_and(|v| v.version == after)
                })
                .db()?;
            if Arc::strong_count(&waiter) == 2 {
                self.waiters.lock().db()?.remove(d);
            }
        }
        self.process(&mut db, d, op, payload, arrived, Timestamp::now())
    }

    fn process(
        &self,
        db: &mut Connection,
        d: &str,
        op: &str,
        payload: Value,
        arrived: Contact,
        now: Timestamp,
    ) -> Result<Value> {
        let tx = db.transaction().db()?;
        let out = match deliver(&tx, &self.home, d, op, payload, now) {
            Ok(out) => out,
            Err(code) if op == "events" && terminal_report_error(&code) => {
                tx.rollback().db()?;
                if get::<Device>(db, "device", d)?.is_some() {
                    // Never retain the rejected payload, decision token or PIN.
                    put(db, "last_rejection", d, &json!({"at":now,"code":code}))?;
                }
                return Err(code);
            }
            Err(code) => return Err(code),
        };
        tx.commit().db()?;
        // A poll may finish after a newer sync, suspension or revocation.
        if op == "sync"
            && let Some(p) = self.presence.lock().db()?.get_mut(d)
            && p.up
            && arrived.tick >= p.since
            && p.synced.is_none_or(|prev| arrived.tick >= prev.tick)
        {
            p.synced = Some(arrived);
        }
        if op != "sync" || !out.is_null() {
            self.signal(d)?;
        }
        Ok(out)
    }
    /// Only the in-process operator surface can reach credential or approval operations.
    pub fn operator(self: &Arc<Self>, body: Value) -> Result<Value> {
        let now = Timestamp::now();
        let op = body["op"].as_str().ok_or(INVALID)?;
        match op {
            "bind" => self.bind(body["name"].as_str().ok_or(INVALID)?)?,
            "mdns" => {
                let enabled = body["enabled"].as_bool().ok_or(INVALID)?;
                let mut host = self.host.lock().db()?;
                if let Some(host) = host.as_mut() {
                    host.set_advertising(enabled)?;
                } else if enabled {
                    return Err("NOT_LISTENING".into());
                }
            }
            "invite" => {
                return Ok(
                    json!({"invite":self.host.lock().db()?.as_ref().ok_or("NOT_LISTENING")?.invite()?}),
                );
            }
            "approve" | "decline" | "revoke" => {
                let key = body["id"].as_str().ok_or(INVALID)?;
                let host = self.host.lock().db()?;
                let host = host.as_ref().ok_or("NOT_LISTENING")?;
                let mut db = self.db.lock().db()?;
                let tx = db.transaction().db()?;
                match op {
                    "approve" => {
                        let p = host
                            .pending()?
                            .into_iter()
                            .find(|p| p["id"] == key)
                            .ok_or(NOT_PENDING)?;
                        put(
                            &tx,
                            "device",
                            key,
                            &new_device(key, &p["name"], &p["tz"], &p["modes"])?,
                        )?;
                        host.approve(key, true)?;
                    }
                    "decline" => host.approve(key, false)?,
                    _ => {
                        remove(&tx, "device", key)?;
                        purge_revoked(&tx)?;
                        host.revoke(key)?;
                        self.presence.lock().db()?.remove(key);
                    }
                }
                audit(&tx, "operator", &parse(body.clone())?, key, now, "ok")?;
                tx.commit().db()?;
                self.signal(key)?;
            }
            "link.create" | "link.delete" => {
                let mut req: Request = parse(body)?;
                let host = self.host.lock().db()?;
                let host = host.as_ref().ok_or("NOT_LISTENING")?;
                let db = self.db.lock().db()?;
                let out = if req.op == "link.create" {
                    require(req.id.is_empty(), INVALID)?;
                    let (id, invite, expires) = host.link()?;
                    req.id = id;
                    if let Err(e) = audit(&db, "operator", &req, "", now, "ok") {
                        host.cancel_link(&req.id)?;
                        return Err(e);
                    }
                    json!({"id":req.id,"invite":invite,"expires":expires})
                } else {
                    require(identifier(&req.id), INVALID)?;
                    host.cancel_link(&req.id)?;
                    audit(&db, "operator", &req, "", now, "ok")?;
                    json!({"ok":true})
                };
                return Ok(out);
            }
            "profile.issue" | "profile.revoke" => {
                let mut touched = Vec::new();
                let req: Request = parse(body)?;
                let mut db = self.db.lock().db()?;
                let tx = db.transaction().db()?;
                if let Some(p) = req
                    .profile_spec
                    .as_ref()
                    .filter(|_| req.op == "profile.issue")
                {
                    p.validate(&tx, now)?;
                    require(
                        get::<Profile>(&tx, "profile", &p.name)?.is_none()
                            && get::<bool>(&tx, "revoked", &p.name)?.is_none(),
                        "PROFILE_EXISTS",
                    )?;
                    admin::issue(&self.home, &p.name)?;
                    put(&tx, "profile", &p.name, p)?;
                } else {
                    require(req.op == "profile.revoke" && identifier(&req.id), INVALID)?;
                    require(get::<Profile>(&tx, "profile", &req.id)?.is_some(), DENIED)?;
                    commands::stop_unissued(&tx, Some(&req.id), now, &mut touched)?;
                    admin::revoke(&self.home, &req.id)?;
                    remove(&tx, "profile", &req.id)?;
                    put(&tx, "revoked", &req.id, &true)?;
                }
                audit(&tx, "operator", &req, "", now, "ok")?;
                tx.commit().db()?;
                for id in touched {
                    self.signal(&id)?;
                }
            }
            "console" => {
                let guard = self.host.lock().db()?;
                let mut view = self.command(None, body, now)?;
                view["pending"] = json!(match guard.as_ref() {
                    Some(host) => host.pending()?,
                    None => vec![],
                });
                view["invites"] = json!(match guard.as_ref() {
                    Some(host) => host.links()?,
                    None => vec![],
                });
                let links = match guard.as_ref() {
                    Some(host) => host.link_ids()?,
                    None => HashMap::new(),
                };
                let expired = match guard.as_ref() {
                    Some(host) => host.expired_devices()?,
                    None => Default::default(),
                };
                if let Some(devices) = view["devices"].as_array_mut() {
                    for dev in devices {
                        let id = dev["id"].as_str().unwrap_or_default().to_owned();
                        // Devices paired by a manual invite are identified by their device ID.
                        dev["linkId"] = json!(links.get(&id).unwrap_or(&id));
                        if expired.contains(&id) {
                            dev["certificateExpired"] = json!(true);
                        }
                    }
                }
                match guard.as_ref() {
                    Some(host) => view["mdns"] = json!(host.advertising()),
                    None => view["bind"] = json!(""),
                }
                return Ok(view);
            }
            _ => return self.command(None, body, now),
        }
        Ok(json!({"ok":true}))
    }
    fn command(&self, actor: Option<&str>, body: Value, now: Timestamp) -> Result<Value> {
        let req: Request = parse(body)?;
        let mut db = self.db.lock().db()?;
        let tx = db.transaction().db()?;
        let mut touched = Vec::new();
        let auth = commands::Access::load(&tx, actor, &req, now)?;
        let mut presence = self.presence.lock().db()?;
        let result = commands::execute(&tx, &self.home, &auth, &req, now, &mut touched, &presence);
        match result {
            Ok(data) if !req.dry_run => {
                tx.commit().db()?;
                for id in touched {
                    if let Some(p) = presence.get_mut(&id)
                        && (req.op == "device.suspend" || (req.op == "device.resume" && !p.up))
                    {
                        p.down(Instant::now());
                    }
                    self.signal(&id)?;
                }
                Ok(data)
            }
            Ok(data) => {
                tx.rollback().db()?;
                Ok(json!({"dryRun":true,"preview":data}))
            }
            Err(code) => {
                tx.rollback().db()?;
                if let Some(actor) = actor
                    && auth.write
                {
                    // Keep the DB lock through rollback and audit; never log a denial past the cap.
                    require(!auth.failures_full, RATE)?;
                    audit(&db, actor, &req, &req.device, now, &code)?;
                }
                Err(code)
            }
        }
    }
}
fn new_device(id: &str, name: &Value, tz: &Value, modes: &Value) -> Result<Device> {
    let modes: Vec<Ack> = parse(modes.clone())?;
    let name = name.as_str().ok_or(INVALID)?;
    let tz = tz.as_str().ok_or(INVALID)?;
    require(
        valid(name) && identifier(id) && modes_ok(&modes) && jiff::tz::TimeZone::get(tz).is_ok(),
        INVALID,
    )?;
    Ok(Device {
        id: id.into(),
        name: name.into(),
        tz: tz.into(),
        modes,
        version: 1,
        applied: 0,
        last_seen: None,
        suspended: false,
        skew: 0,
        cached_until: None,
        alert: false,
    })
}
fn modes_ok(modes: &[Ack]) -> bool {
    !modes.is_empty()
        && !modes.contains(&Ack::LocalPin)
        && (1..modes.len()).all(|i| !modes[..i].contains(&modes[i]))
}
fn audit(
    db: &Connection,
    actor: &str,
    r: &Request,
    d: &str,
    now: Timestamp,
    outcome: &str,
) -> Result<()> {
    let log = json!({"by":actor,"at":now,"deviceId":d,"op":r.op,"requestId":r.request_id,"id":r.id,"reason":r.reason,"ifVersion":r.if_version,"result":outcome});
    db.execute(
        "INSERT INTO audit(actor,t,dev,v) VALUES(?,?,?,?)",
        params![actor, now.as_second(), d, log.to_string()],
    )
    .db()?;
    Ok(())
}

#[cfg(test)]
mod tests;
