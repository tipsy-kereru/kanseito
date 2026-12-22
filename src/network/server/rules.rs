use super::*;
use crate::schedule::{Schedule, alarm_after};
use crate::settings::{AlertScreen, AlertStyle, Volume};
use jiff::{SignedDuration, civil::Time, tz::TimeZone};
use std::collections::HashSet;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Profile {
    pub name: String,
    pub devices: Vec<String>,
    pub rights: Vec<String>,
    pub modes: Vec<Ack>,
    pub start: u8,
    pub end: u8,
    pub limit: u32,
    pub expires: Timestamp,
    pub own_only: bool,
}
impl Profile {
    pub fn permits(&self, op: &str) -> bool {
        self.rights.iter().any(|x| x == op)
    }
    pub fn active(&self, now: Timestamp) -> bool {
        let hour = now.to_zoned(TimeZone::system()).hour() as u8;
        now < self.expires && hour >= self.start && hour < self.end
    }
    pub fn validate(&self, db: &Connection, now: Timestamp) -> Result<()> {
        require(
            identifier(&self.name)
                && !RESERVED_PROFILES.contains(&self.name.as_str())
                && valid_profile_hours(self.start, self.end)
                && self.expires > now
                && PROFILE_LIMIT.contains(&self.limit)
                && !self.devices.is_empty()
                && !self.modes.contains(&Ack::LocalPin)
                && self.rights.iter().all(|x| {
                    matches!(
                        x.as_str(),
                        "read"
                            | "content.read"
                            | "schedule.write"
                            | "schedule.delete"
                            | "notify.send"
                            | "occurrence.release"
                            | "device.manage"
                            | "audit.read"
                    )
                }),
            INVALID,
        )?;
        for d in &self.devices {
            device(db, d)?;
        }
        Ok(())
    }
}

// Request serialization feeds stored retry hashes. Omitted days used to serialize as [];
// an explicit empty selection (clear repeat) must not replay a partial update.
fn digest_days<S: serde::Serializer>(days: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
    match days.as_deref() {
        Some([]) => s.serialize_none(),
        days => days.unwrap_or_default().serialize(s),
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(super) struct Request {
    pub op: String,
    pub id: String,
    pub device: String,
    pub devices: Vec<String>,
    pub title: String,
    pub message: String,
    pub at: Option<String>,
    #[serde(serialize_with = "digest_days")]
    pub days: Option<Vec<u8>>,
    pub tz: String,
    pub in_seconds: Option<u64>,
    pub every: Option<u64>,
    pub ack: Option<Ack>,
    /// `device`(기기 설정을 따름) 또는 알림음. 아래 셋은 없으면 직렬화하지 않아 이전 재시도 해시가 그대로다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<AlertScreen>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<Volume>,
    pub when: Option<Timestamp>,
    pub reason: String,
    pub name: String,
    pub if_version: Option<u64>,
    pub request_id: String,
    pub dry_run: bool,
    pub after: u64,
    pub profile_spec: Option<Profile>,
}
impl Request {
    pub fn targets(&self) -> Result<Vec<&str>> {
        let targets: Vec<_> = self
            .devices
            .iter()
            .map(String::as_str)
            .chain((!self.device.is_empty()).then_some(self.device.as_str()))
            .collect();
        require(
            !targets.is_empty()
                && targets.len() <= 32
                && targets.iter().collect::<HashSet<_>>().len() == targets.len(),
            INVALID,
        )?;
        Ok(targets)
    }
    fn alert(&self) -> Result<Option<AlertStyle>> {
        let Some(tone) = self.tone.as_deref().filter(|t| *t != "device") else {
            require(self.screen.is_none() && self.volume.is_none(), INVALID)?;
            return Ok(None);
        };
        // `channels`는 기기에서 고른 알림 방식이라 서버가 정할 수 없다.
        require(self.screen != Some(AlertScreen::Channels), INVALID)?;
        Ok(Some(AlertStyle {
            tone: parse(json!(tone))?,
            screen: self.screen.unwrap_or_default(),
            volume: self.volume.unwrap_or_default(),
        }))
    }
    pub fn policy(&self) -> Result<(&'static str, bool)> {
        Ok(match self.op.as_str() {
            "status" | "device.list" | "device.show" | "schedule.list" | "schedule.show"
            | "occurrence.list" | "occurrence.show" | "events.list" => ("read", false),
            "audit.list" => ("audit.read", false),
            "automation.whoami" => ("", false),
            "device.rename" | "device.suspend" | "device.resume" => ("device.manage", true),
            "schedule.add"
            | "schedule.update"
            | "schedule.pause"
            | "schedule.resume"
            | "occurrence.skip"
            | "occurrence.reschedule" => ("schedule.write", true),
            "schedule.rm" => ("schedule.delete", true),
            "notify.send" | "occurrence.remind" => ("notify.send", true),
            "occurrence.release" => ("occurrence.release", true),
            "preview" | "console" | "reveal" => ("gui", false),
            "reissue" | "automation.pause" | "automation.resume" => ("gui", true),
            _ => return Err(DENIED.into()),
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Assignment {
    pub id: String,
    pub device_id: String,
    pub owner: String,
    pub title: String,
    pub message: String,
    pub ack: Ack,
    pub revision: u64,
    pub paused: bool,
    pub at: Option<String>,
    pub days: Vec<u8>,
    pub tz: String,
    pub in_seconds: Option<u64>,
    pub every: Option<u64>,
    pub immediate: bool,
    pub created: Timestamp,
    pub next: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<AlertStyle>,
}
impl Assignment {
    pub fn new(req: &Request, dev: &Device, owner: &str, now: Timestamp) -> Result<Self> {
        let immediate = req.op == "notify.send";
        let ack = req.ack.unwrap_or_default();
        require(
            !dev.suspended && dev.modes.contains(&ack) && ack != Ack::LocalPin,
            DENIED,
        )?;
        require(
            valid(&req.title) && (req.message.is_empty() || valid(&req.message)),
            INVALID,
        )?;
        let mut a = Self {
            id: id(),
            device_id: dev.id.clone(),
            owner: owner.into(),
            title: req.title.clone(),
            message: req.message.clone(),
            ack,
            revision: 1,
            paused: false,
            at: req.at.clone(),
            days: req.days.clone().unwrap_or_default(),
            tz: if req.tz.is_empty() {
                dev.tz.clone()
            } else {
                req.tz.clone()
            },
            in_seconds: req.in_seconds,
            every: req.every,
            immediate,
            created: now,
            next: None,
            alert: req.alert()?,
        };
        if a.message.is_empty() {
            a.message.clone_from(&a.title);
        }
        require(a.alert.is_none() || dev.alert, "ALERT_UNSUPPORTED")?;
        let tz = TimeZone::get(&a.tz).map_err(|_| INVALID)?;
        require(
            a.days.len() <= 7 && (a.at.is_some() || a.days.is_empty()),
            INVALID,
        )?;
        let rule = match (&a.at, a.in_seconds, a.every, immediate) {
            (Some(t), None, None, false) if t.len() == 5 => Schedule::Alarm {
                time: t.parse::<Time>().map_err(|_| INVALID)?,
                days: a.days.clone(),
            },
            (None, Some(secs), None, false) => Schedule::Countdown { secs },
            (None, None, Some(secs), false) if secs >= 60 => Schedule::Interval { secs },
            (None, None, None, true) => Schedule::Countdown { secs: 1 },
            _ => return Err(INVALID.into()),
        };
        rule.validate().map_err(|_| INVALID)?;
        a.next = Some(match rule {
            Schedule::Alarm { time, days } => alarm_after(time, &days, &tz, now).ok_or(INVALID)?,
            Schedule::Interval { secs } | Schedule::Countdown { secs } => now
                .checked_add(SignedDuration::from_secs(secs as i64))
                .map_err(|_| INVALID)?,
        });
        Ok(a)
    }
    // Reserve room for rolling refills as well as the initial snapshot (4 MiB transport ceiling).
    pub fn check_capacity(&self, db: &Connection) -> Result<()> {
        let reserved:usize=db.query_row("SELECT coalesce(sum(CASE WHEN json_extract(v,'$.every') IS NOT NULL THEN 512 WHEN json_array_length(v,'$.days')>0 THEN 8 ELSE 1 END),0) FROM kv WHERE kind='assignment' AND k<>? AND json_extract(v,'$.deviceId')=? AND NOT json_extract(v,'$.paused') AND (json_extract(v,'$.next') IS NOT NULL OR EXISTS(SELECT 1 FROM slots WHERE slots.aid=kv.k AND slots.state='queued'))",params![self.id,self.device_id],|r|r.get(0)).db()?;
        let need = if self.every.is_some() {
            512
        } else if self.days.is_empty() {
            1
        } else {
            8
        };
        require(reserved + need <= 1536, RATE)
    }
    fn following(&self, base: Timestamp) -> Result<Option<Timestamp>> {
        if let Some(secs) = self.every {
            return Ok(Some(
                base.checked_add(SignedDuration::from_secs(secs as i64))
                    .map_err(|_| INVALID)?,
            ));
        }
        if !self.days.is_empty() {
            let time = self
                .at
                .as_ref()
                .ok_or(INVALID)?
                .parse()
                .map_err(|_| INVALID)?;
            return Ok(Some(
                alarm_after(
                    time,
                    &self.days,
                    &TimeZone::get(&self.tz).map_err(|_| INVALID)?,
                    base,
                )
                .ok_or(INVALID)?,
            ));
        }
        Ok(None)
    }
    pub fn preview(&self) -> Result<Value> {
        let zone = TimeZone::get(&self.tz).map_err(|_| INVALID)?;
        let mut times = Vec::new();
        if let Some(first) = self.next {
            for t in [Some(first), self.following(first)?].into_iter().flatten() {
                times.push(json!({"device":t.to_zoned(zone.clone()).strftime("%F %R %:z").to_string(),"server":t.to_zoned(TimeZone::system()).strftime("%F %R %:z").to_string()}));
            }
        }
        Ok(json!({"times":times}))
    }
    // Roll the bounded cache forward without replaying a long absence one period at a time.
    pub fn extend(&mut self, db: &Connection, now: Timestamp) -> Result<bool> {
        if self.paused || self.next.is_none() {
            return Ok(false);
        }
        let (mut count, first): (usize, Option<i64>) = db
            .query_row(
                "SELECT count(*),min(due) FROM slots WHERE aid=? AND state='queued' AND due>?",
                params![self.id, now.as_second()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .db()?;
        if count >= 256 {
            return Ok(false);
        }
        let mut changed = false;
        if let Some(t) = self.next.filter(|t| *t <= now) {
            self.next = if let Some(s) = self.every {
                let skip = (now.as_second() - t.as_second()) / s as i64 + 1;
                Some(
                    t.checked_add(SignedDuration::from_secs(skip * s as i64))
                        .map_err(|_| INVALID)?,
                )
            } else {
                self.following(now)?
            };
            record(
                db,
                "occurrence.undelivered",
                &self.device_id,
                &self.id,
                self.revision,
                "system",
                now,
            )?;
            changed = true;
        }
        let start = first.or_else(|| self.next.map(|t| t.as_second()));
        while let (Some(t), Some(base)) = (self.next, start) {
            if count >= 512 || t.as_second() - base >= 7 * 86400 {
                break;
            }
            let key = slot_id(&self.id, t);
            let occupied:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM slots WHERE aid=? AND (id=? OR due=?) AND state!='skipped')",params![self.id,key,t.as_second()],|r|r.get(0)).db()?;
            if !occupied {
                let previous: Option<u64> = db
                    .query_row(
                        "SELECT json_extract(v,'$.version') FROM slots WHERE id=?",
                        [&key],
                        |r| r.get(0),
                    )
                    .optional()
                    .db()?;
                let version = self.revision.max(previous.unwrap_or_default() + 1);
                let slot = Slot {
                    id: key,
                    assignment_id: self.id.clone(),
                    device_id: self.device_id.clone(),
                    version,
                    original: t,
                    at: t,
                    title: self.title.clone(),
                    message: self.message.clone(),
                    ack: self.ack,
                    immediate: self.immediate,
                    reminded: false,
                    alert: self.alert,
                };
                save_slot(db, &Item::new(slot))?;
                count += 1;
            }
            self.next = self.following(t)?;
            changed = true;
        }
        if changed {
            put(db, "assignment", &self.id, self)?;
        }
        Ok(changed)
    }
}
fn slot_id(a: &str, t: Timestamp) -> String {
    format!("{a}-{}", t.as_second())
}
