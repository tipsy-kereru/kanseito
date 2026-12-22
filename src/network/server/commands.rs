use super::*;

pub(super) struct Access<'a> {
    name: &'a str,
    profile: Option<Profile>,
    required: &'static str,
    pub(super) write: bool,
    successes_full: bool,
    pub(super) failures_full: bool,
}
impl<'a> Access<'a> {
    pub(super) fn load(
        db: &Connection,
        actor: Option<&'a str>,
        r: &Request,
        now: Timestamp,
    ) -> Result<Self> {
        let (required, write) = r.policy()?;
        let profile = match actor {
            Some(name) => Some(get::<Profile>(db, "profile", name)?.ok_or(DENIED)?),
            None => None,
        };
        let name = actor.unwrap_or("operator");
        // Include failures before the permission, input and replay checks, not just mutation errors.
        let (successes_full, failures_full) = if write && let Some(p) = &profile {
            let (total, ok): (u64, u64) = db
                .query_row(
                    "SELECT count(*), (SELECT count(*) FROM audit WHERE actor=?1 AND t>?2
                         AND json_extract(v,'$.result')='ok') FROM audit WHERE actor=?1 AND t>?2",
                    params![name, now.as_second() - 3600],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .db()?;
            let limit = u64::from(p.limit);
            (ok >= limit, total - ok >= 4 * limit)
        } else {
            (false, false)
        };
        Ok(Self {
            name,
            profile,
            required,
            write,
            successes_full,
            failures_full,
        })
    }
    fn right(&self, s: &str) -> bool {
        self.profile.as_ref().is_none_or(|p| p.permits(s))
    }
    fn device(&self, d: &str) -> bool {
        self.profile
            .as_ref()
            .is_none_or(|p| p.devices.iter().any(|v| v == d))
    }
    fn owner(&self, s: &str) -> bool {
        self.profile
            .as_ref()
            .is_none_or(|p| !p.own_only || s == self.name)
    }
    fn mode(&self, ack: Ack) -> bool {
        self.profile.as_ref().is_none_or(|p| p.modes.contains(&ack))
    }
    fn visible(&self, a: &Assignment) -> bool {
        self.device(&a.device_id) && self.owner(&a.owner) && self.mode(a.ack)
    }
    fn redact(&self, mut v: Value) -> Value {
        if let Some(o) = v.as_object_mut() {
            o.remove("decision");
            o.remove("sentIn");
            if !self.right("content.read") {
                o.remove("title");
                o.remove("message");
                o.remove("reason");
            }
        }
        v
    }
}
fn journal(
    db: &Connection,
    auth: &Access,
    r: &Request,
    audit: bool,
    presence: &HashMap<String, Presence>,
) -> Result<Value> {
    let mut q = db
        .prepare_cached(if audit && auth.profile.is_none() && r.op == "console" {
            "SELECT * FROM (SELECT seq,dev,v,0 AS ord FROM audit WHERE seq>?1 ORDER BY seq DESC LIMIT 500)
             UNION ALL SELECT * FROM (SELECT audit_seq,dev,v,seq FROM presence_log WHERE audit_seq>=?1 ORDER BY seq DESC LIMIT 500)
             ORDER BY 1 DESC,4 DESC"
        } else if audit {
            "SELECT seq,dev,v FROM audit WHERE seq>? ORDER BY seq DESC LIMIT 500"
        } else {
            "SELECT cursor,dev,v FROM events WHERE cursor>? ORDER BY cursor LIMIT 500"
        })
        .db()?;
    let mut rows = q.query([r.after]).db()?;
    let mut entries = Vec::new();
    let mut cursor = r.after;
    while let Some(row) = rows.next().db()? {
        let seq = row.get::<_, u64>(0).db()?;
        cursor = cursor.max(seq);
        let dev: String = row.get(1).db()?;
        if !auth.device(&dev) || (!r.device.is_empty() && r.device != dev) {
            continue;
        }
        let mut v: Value = serde_json::from_str(&row.get::<_, String>(2).db()?).db()?;
        if audit && !auth.owner(v["by"].as_str().unwrap_or_default()) {
            continue;
        }
        if !audit
            && let Some(aid) = v["assignmentId"].as_str().filter(|k| !k.is_empty())
            && auth.profile.is_some()
        {
            let a = get::<Assignment>(db, "assignment", aid)?;
            if !a.is_some_and(|a| auth.visible(&a)) {
                continue;
            }
        }
        v["cursor"] = json!(seq);
        entries.push(auth.redact(v));
    }
    if audit {
        Ok(Value::Array(entries))
    } else {
        let latest: u64 = db
            .query_row("SELECT coalesce(max(cursor),0) FROM events", [], |r| {
                r.get(0)
            })
            .db()?;
        if r.after > latest {
            let current = Request {
                op: "occurrence.list".into(),
                device: r.device.clone(),
                ..Default::default()
            };
            let pending = view(db, auth, &current, presence)?;
            let reset = json!({"cursor":latest,"type":"cursor.expired","occurrences":pending});
            return Ok(json!({"events":[reset],"cursor":latest}));
        }
        Ok(json!({"events":entries,"cursor":cursor}))
    }
}
fn view(
    db: &Connection,
    auth: &Access,
    r: &Request,
    presence: &HashMap<String, Presence>,
) -> Result<Value> {
    let now = Contact::now();
    let mut devices = Vec::new();
    let mut schedules = Vec::new();
    let mut occurrences = Vec::new();
    let mut allowed = std::collections::HashSet::new();
    let console = r.op == "console";
    for a in list::<Assignment>(db, "assignment")? {
        if auth.visible(&a) && (r.device.is_empty() || a.device_id == r.device) {
            if (console && !a.immediate) || r.op.starts_with("schedule.") {
                schedules.push(auth.redact(json!(a)));
            }
            allowed.insert(a.id);
        }
    }
    for d in list::<Device>(db, "device")? {
        if !auth.device(&d.id) || (!r.device.is_empty() && r.device != d.id) {
            continue;
        }
        if console || r.op.starts_with("device.") {
            let contact = presence.get(&d.id);
            let mut v = json!(d);
            v["online"] = json!(!d.suspended && contact.is_some_and(|p| p.online(now)));
            if console {
                v["recentSync"] = json!(!d.suspended && contact.is_some_and(|p| p.can_remind(now)));
                if let Some(rejection) = get::<Value>(db, "last_rejection", &d.id)? {
                    v["lastRejection"] = rejection;
                }
            }
            devices.push(v);
        }
        if console || r.op.starts_with("occurrence.") {
            let mut rows = items(db, &d.id)?;
            if console {
                let mut q=db.prepare_cached("SELECT v FROM slots WHERE dev=? AND state IN ('closed','missed','skipped') ORDER BY due DESC LIMIT 64").db()?;
                for v in q.query_map([&d.id], |r| r.get::<_, String>(0)).db()? {
                    rows.push(serde_json::from_str(&v.db()?).db()?);
                }
            }
            for i in rows {
                if (auth.profile.is_none() || allowed.contains(&i.slot.assignment_id))
                    && auth.mode(i.slot.ack)
                {
                    let mut row = auth.redact(json!(i));
                    if console {
                        row["applied"] = json!(
                            i.sent_in.is_some_and(|version| version <= d.applied)
                                || matches!(
                                    i.state,
                                    Receipt::Displayed
                                        | Receipt::Decided
                                        | Receipt::Closed
                                        | Receipt::Failed
                                )
                                || (i.state == Receipt::Skipped
                                    && (i.by == "device"
                                        || (i.sent_in.is_none() && d.applied == d.version)))
                        );
                    }
                    occurrences.push(row);
                }
            }
        }
    }
    if console {
        return Ok(
            json!({"devices":devices,"schedules":schedules,"occurrences":occurrences,"profiles":list::<Profile>(db,"profile")?,"audit":journal(db,auth,r,true,presence)?,"paused":get::<bool>(db,"config","paused")?.unwrap_or(false),"bind":get::<String>(db,"config","bind")?.unwrap_or_default()}),
        );
    }
    let rows = if r.op.starts_with("device.") {
        devices
    } else if r.op.starts_with("schedule.") {
        schedules
    } else {
        occurrences
    };
    if r.op.ends_with(".show") {
        let key = if r.id.is_empty() { &r.device } else { &r.id };
        let found = rows.into_iter().find(|v| v["id"] == *key);
        if found.is_none() && r.op == "occurrence.show" {
            let i = item(db, key)?;
            require(
                auth.device(&i.slot.device_id)
                    && (r.device.is_empty() || r.device == i.slot.device_id)
                    && auth.mode(i.slot.ack)
                    && (auth.profile.is_none() || allowed.contains(&i.slot.assignment_id)),
                DENIED,
            )?;
            return Ok(auth.redact(json!(i)));
        }
        return found.ok_or_else(|| DENIED.into());
    }
    Ok(Value::Array(rows))
}

#[derive(Serialize, Deserialize)]
struct Retry {
    hash: String,
    devices: Vec<String>,
    owner: String,
    mode: Option<Ack>,
    response: Value,
}

fn cancel_queued(db: &Connection, aid: &str, version: u64) -> Result<()> {
    db.execute(
        "UPDATE slots SET state='skipped',v=json_set(v,'$.state','skipped','$.sentIn',?1)
         WHERE aid=?2 AND state='queued'",
        params![version, aid],
    )
    .db()?;
    Ok(())
}

// Once issued, an offline client may already have acted on an assignment. Never retract a decision.
pub(super) fn stop_unissued(
    db: &Connection,
    actor: Option<&str>,
    now: Timestamp,
    touched: &mut Vec<String>,
) -> Result<()> {
    for mut a in list::<Assignment>(db, "assignment")? {
        if actor.is_some_and(|name| name != a.owner) || a.paused || a.owner == "operator" {
            continue;
        }
        let issued:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM kv WHERE kind='issued' AND json_extract(v,'$.assignmentId')=?)",[&a.id],|r|r.get(0)).db()?;
        if issued {
            continue;
        }
        a.paused = true;
        a.revision += 1;
        put(db, "assignment", &a.id, &a)?;
        record(
            db,
            "schedule.pause",
            &a.device_id,
            &a.id,
            a.revision,
            "system",
            now,
        )?;
        if let Some(dev) = get::<Device>(db, "device", &a.device_id)? {
            cancel_queued(db, &a.id, dev.version + 1)?;
            bump(db, &a.device_id)?;
            if !touched.contains(&a.device_id) {
                touched.push(a.device_id);
            }
        }
    }
    Ok(())
}

pub(super) fn execute(
    db: &Connection,
    home: &Path,
    auth: &Access,
    r: &Request,
    now: Timestamp,
    touched: &mut Vec<String>,
    presence: &HashMap<String, Presence>,
) -> Result<Value> {
    let paused = get::<bool>(db, "config", "paused")?.unwrap_or(false);
    if let Some(p) = &auth.profile {
        require(
            !paused && p.active(now) && (auth.required.is_empty() || p.permits(auth.required)),
            DENIED,
        )?;
    }
    require(r.device.is_empty() || auth.device(&r.device), DENIED)?;
    if !auth.write {
        return match r.op.as_str() {
            "automation.whoami" => Ok(json!(auth.profile)),
            "events.list" | "audit.list" => journal(db, auth, r, r.op == "audit.list", presence),
            "status" => Ok(
                json!({"online":true,"paused":paused,"cursor":db.query_row("SELECT coalesce(max(cursor),0) FROM events",[],|r|r.get::<_,u64>(0)).db()?}),
            ),
            "preview" => {
                Assignment::new(r, &device(db, r.targets()?[0])?, auth.name, now)?.preview()
            }
            "reveal" => {
                let i = item(db, &r.id)?;
                require(
                    i.slot.device_id == r.device
                        && i.slot.ack == Ack::Pin
                        && i.state == Receipt::Displayed
                        && r.if_version == Some(i.slot.version),
                    NOT_PENDING,
                )?;
                audit(db, auth.name, r, &r.device, now, "ok")?;
                Ok(json!({"pin":reveal(db,home,&i.slot)?}))
            }
            _ => view(db, auth, r, presence),
        };
    }
    require(r.reason.is_empty() || valid(&r.reason), INVALID)?;
    let k = format!("{}:{}", auth.name, r.request_id);
    let mut hash = String::new();
    if auth.profile.is_some() {
        require(identifier(&r.request_id), INVALID)?;
        hash = digest(r)?;
        if let Some(old) = get::<Retry>(db, "retry", &k)? {
            let permitted = old.devices.iter().all(|d| auth.device(d))
                && auth.owner(&old.owner)
                && old.mode.is_none_or(|m| auth.mode(m));
            require(permitted, DENIED)?;
            require(
                gate(permitted, false, true, old.hash == hash) == WriteGate::Replay,
                "CONFLICT",
            )?;
            return Ok(old.response);
        }
        require(!auth.successes_full && !auth.failures_full, RATE)?;
    }
    let mut owner = auth.name.to_owned();
    let mut mode = None;
    let response = match r.op.as_str() {
        "automation.pause" | "automation.resume" => {
            if r.op == "automation.pause" {
                stop_unissued(db, None, now, touched)?;
            }
            put(db, "config", "paused", &(r.op == "automation.pause"))?;
            json!({"ok":true})
        }
        "device.suspend" | "device.resume" | "device.rename" => {
            let id = if r.device.is_empty() {
                &r.id
            } else {
                &r.device
            };
            require(auth.device(id), DENIED)?;
            let mut dev = device(db, id)?;
            require(
                r.if_version.is_none_or(|n| n == dev.version)
                    && (auth.profile.is_none() || r.if_version.is_some()),
                STALE,
            )?;
            if r.op == "device.rename" {
                require(valid(&r.name), INVALID)?;
                dev.name = r.name.clone()
            } else {
                dev.suspended = r.op == "device.suspend";
            }
            dev.version += 1;
            put(db, "device", id, &dev)?;
            touched.push(id.clone());
            json!(dev)
        }
        "schedule.add" | "notify.send" => {
            let mut created = Vec::new();
            for d in r.targets()? {
                require(
                    auth.device(d) && auth.mode(r.ack.unwrap_or_default()),
                    DENIED,
                )?;
                let dev = device(db, d)?;
                let pending:usize=db.query_row("SELECT count(*) FROM slots WHERE dev=? AND state IN ('displayed','decided','failed')",[d],|r|r.get(0)).db()?;
                let total:usize=db.query_row("SELECT count(DISTINCT aid) FROM slots WHERE dev=? AND state IN ('queued','displayed','decided','failed')",[d],|r|r.get(0)).db()?;
                require(pending < MAX_PENDING && total < 128, RATE)?;
                let mut a = Assignment::new(r, &dev, auth.name, now)?;
                a.check_capacity(db)?;
                mode = Some(a.ack);
                let first = a.next;
                a.extend(db, now)?;
                bump(db, d)?;
                record(db, "schedule.created", d, &a.id, a.revision, auth.name, now)?;
                touched.push(d.into());
                created.push(json!({"assignmentId":a.id,"deviceId":d,"revision":a.revision,"nextAt":first,"delivery":"pending"}));
            }
            if created.len() == 1 {
                created.remove(0)
            } else {
                json!(created)
            }
        }
        "schedule.update" | "schedule.pause" | "schedule.resume" | "schedule.rm" => {
            let mut a = get::<Assignment>(db, "assignment", &r.id)?.ok_or(DENIED)?;
            require(
                (r.device.is_empty() || a.device_id == r.device)
                    && (r.devices.is_empty() || r.devices == std::slice::from_ref(&a.device_id))
                    && auth.visible(&a),
                DENIED,
            )?;
            require(
                gate(true, r.if_version == Some(a.revision), false, false) == WriteGate::Mutate,
                STALE,
            )?;
            let dev = device(db, &a.device_id)?;
            let rev = a.revision + 1;
            owner = a.owner.clone();
            mode = Some(a.ack);
            if r.op == "schedule.update" {
                let mut patch = r.clone();
                if patch.title.is_empty() {
                    patch.title.clone_from(&a.title);
                }
                if patch.message.is_empty() {
                    patch.message.clone_from(&a.message);
                }
                if patch.tz.is_empty() {
                    patch.tz.clone_from(&a.tz);
                }
                if patch.at.is_none() && patch.every.is_none() && patch.in_seconds.is_none() {
                    patch.at.clone_from(&a.at);
                    patch.every = a.every;
                    patch.in_seconds = a.in_seconds;
                }
                if patch.at.is_some() && patch.days.is_none() {
                    patch.days = Some(std::mem::take(&mut a.days));
                }
                patch.ack.get_or_insert(a.ack);
                let new = Assignment::new(&patch, &dev, &owner, now)?;
                require(auth.profile.is_none() || a.ack == new.ack, DENIED)?;
                a = Assignment {
                    id: a.id,
                    paused: a.paused,
                    alert: if r.tone.is_some() { new.alert } else { a.alert },
                    ..new
                };
                if !a.paused {
                    a.check_capacity(db)?;
                }
            }
            a.revision = rev;
            if r.op == "schedule.pause" {
                a.paused = true;
            }
            if r.op == "schedule.resume" {
                require(!dev.suspended, DENIED)?;
                a.paused = false;
                a.check_capacity(db)?;
                let request = Request {
                    op: "schedule.add".into(),
                    title: a.title.clone(),
                    message: a.message.clone(),
                    ack: Some(a.ack),
                    tz: a.tz.clone(),
                    days: Some(a.days.clone()),
                    at: a.at.clone(),
                    in_seconds: a.in_seconds,
                    every: a.every,
                    ..Default::default()
                };
                a.next = Assignment::new(&request, &dev, &owner, now)?.next;
            }
            // Keep old issued versions for late offline receipts; cancel only the future queue.
            cancel_queued(db, &a.id, dev.version + 1)?;
            if r.op == "schedule.rm" {
                remove(db, "assignment", &a.id)?
            } else {
                put(db, "assignment", &a.id, &a)?;
                a.extend(db, now)?;
            }
            bump(db, &a.device_id)?;
            touched.push(a.device_id.clone());
            record(db, &r.op, &a.device_id, &r.id, rev, auth.name, now)?;
            json!({"assignmentId":a.id,"revision":rev,"delivery":"pending"})
        }
        _ => {
            let mut i = item(db, &r.id)?;
            let dev = device(db, &r.device)?;
            require(
                i.slot.device_id == r.device && auth.mode(i.slot.ack),
                DENIED,
            )?;
            if let Some(a) = get::<Assignment>(db, "assignment", &i.slot.assignment_id)? {
                owner = a.owner;
                require(auth.owner(&owner), DENIED)?;
            } else {
                require(auth.profile.as_ref().is_none_or(|p| !p.own_only), DENIED)?;
            }
            mode = Some(i.slot.ack);
            require(r.if_version == Some(i.slot.version), STALE)?;
            let mut reissued = None;
            match r.op.as_str() {
                "occurrence.release" => {
                    require(valid(&r.reason), INVALID)?;
                    i.decide(
                        db,
                        if auth.profile.is_some() {
                            Action::Bot
                        } else {
                            Action::Operator
                        },
                        auth.name,
                        auth.right("occurrence.release"),
                        now,
                    )?;
                }
                "occurrence.remind" => {
                    require(
                        i.state == Receipt::Displayed
                            && !i.slot.reminded
                            && !dev.suspended
                            && presence
                                .get(&dev.id)
                                .is_some_and(|p| p.can_remind(Contact::now())),
                        NOT_PENDING,
                    )?;
                    i.slot.reminded = true;
                }
                "occurrence.reschedule" | "occurrence.skip" => {
                    require(
                        i.state == Receipt::Queued && i.slot.at > now && !dev.suspended,
                        NOT_PENDING,
                    )?;
                    if r.op == "occurrence.skip" {
                        i.state = Receipt::Skipped;
                        i.sent_in = Some(dev.version + 1);
                    } else {
                        let target = r.when.ok_or(INVALID)?;
                        require(target > now, INVALID)?;
                        let clash:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM slots WHERE aid=? AND due=? AND id<>? AND state<>'skipped')",params![i.slot.assignment_id,target.as_second(),r.id],|r|r.get(0)).db()?;
                        require(!clash, "SLOT_CONFLICT")?;
                        i.slot.at = target;
                        i.sent_in = None;
                    }
                    i.slot.version += 1;
                }
                "reissue" => {
                    require(
                        i.slot.ack == Ack::Pin && i.state == Receipt::Displayed,
                        NOT_PENDING,
                    )?;
                    reissued = Some(new_pin(db, home, &i.slot)?);
                }
                _ => return Err(DENIED.into()),
            }
            if r.op != "occurrence.release" {
                save_slot(db, &i)?;
                bump(db, &r.device)?;
                event(db, &r.op, &i, now)?;
            }
            touched.push(r.device.clone());
            let mut result =
                json!({"occurrenceId":r.id,"version":i.slot.version,"delivery":"pending"});
            // Only the operator sees the replacement, never a preview or a stored retry.
            if auth.profile.is_none()
                && !r.dry_run
                && let Some(pin) = reissued
            {
                result["pin"] = Value::String(pin);
            }
            result
        }
    };
    if !r.dry_run {
        for d in touched.iter() {
            audit(db, auth.name, r, d, now, "ok")?;
        }
        if touched.is_empty() {
            audit(db, auth.name, r, "", now, "ok")?;
        }
        if auth.profile.is_some() {
            put(
                db,
                "retry",
                &k,
                &Retry {
                    hash,
                    devices: touched.clone(),
                    owner,
                    mode,
                    response: response.clone(),
                },
            )?;
        }
    }
    Ok(response)
}
