use super::*;
use tempfile::tempdir;

fn time(s: &str) -> Timestamp {
    s.parse().unwrap()
}
fn now() -> Timestamp {
    time("2026-12-15T08:59:00Z")
}
fn test_server(home: &Path) -> Arc<Server> {
    let server = Server::open(home).unwrap();
    for id in ["a", "b"] {
        put(
            &server.db.lock().unwrap(),
            "device",
            id,
            &Device {
                id: id.into(),
                name: id.into(),
                tz: "Asia/Seoul".into(),
                modes: vec![Ack::Normal, Ack::Pin, Ack::Server],
                version: 1,
                applied: 0,
                last_seen: None,
                suspended: false,
                skew: 0,
                cached_until: None,
                alert: false,
            },
        )
        .unwrap();
    }
    let p:Profile=parse(json!({"name":"dinner","devices":["a"],"rights":["read","schedule.write","notify.send"],"modes":["normal"],"start":0,"end":24,"limit":30,"expires":"2099-12-31T00:00:00Z","ownOnly":true})).unwrap();
    put(&server.db.lock().unwrap(), "profile", "dinner", &p).unwrap();
    server
}
fn meal(ack: &str) -> Value {
    json!({"op":"schedule.add","device":"a","title":"저녁 식사","message":"밥먹어","at":"18:00","days":[1,2,3,4,5,6,7],"tz":"Asia/Seoul","ack":ack,"requestId":"meal"})
}
fn sync(s: &Server, d: &str) -> Snapshot {
    let mut db = s.db.lock().unwrap();
    let arrived = Contact::now();
    s.arrive(&db, d, "sync", arrived).unwrap();
    parse(
        s.process(&mut db, d, "sync", json!({"after":0}), arrived, now())
            .unwrap(),
    )
    .unwrap()
}
fn receipt(s: &Server, slot: &Slot, kind: &str, token: Option<&str>) -> Result<Value> {
    let v = json!({"id":slot.id,"version":slot.version,"at":slot.at,"eventId":format!("{}-{}",slot.id,kind),"kind":kind,"decision":token});
    s.incoming(&slot.device_id, "events", v)
}
fn occurrence(op: &str, s: &Slot) -> Value {
    json!({"op":op,"id":s.id,"ifVersion":s.version,"device":s.device_id,"requestId":op.replace('.',"-")})
}
fn status(s: &Server, id: &str) -> Value {
    s.command(None, json!({"op":"device.show","device":id}), now())
        .unwrap()
}

#[test]
fn presence_requires_both_clocks_in_the_half_open_window() {
    let start = Contact {
        tick: Instant::now(),
        wall: now(),
    };
    let at = |ms: u64, wall_ms: i64| Contact {
        tick: start.tick + Duration::from_millis(ms),
        wall: Timestamp::from_millisecond(now().as_millisecond() + wall_ms).unwrap(),
    };
    assert!(start.recent(start));
    assert!(start.recent(at(64_999, 64_999)));
    assert!(!start.recent(at(65_000, 64_999)));
    assert!(!start.recent(at(1, 65_000)));
    assert!(!start.recent(at(1, -1)));
    assert!(!at(1, 0).recent(start));
    let p = Presence {
        since: start.tick,
        latest: at(64_000, 64_000),
        synced: Some(start),
        up: true,
    };
    assert!(!p.can_remind(at(65_000, 65_000)));
}

fn console_ops(s: &Arc<Server>) -> Vec<String> {
    let view = s.operator(json!({"op":"console"})).unwrap();
    view["audit"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["op"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn presence_history_is_once_per_edge_private_and_ordered_even_on_clock_rollback() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let start = Instant::now();
    let at = |tick, wall| Contact {
        tick: start + Duration::from_secs(tick),
        wall: now()
            .checked_add(jiff::SignedDuration::from_secs(wall))
            .unwrap(),
    };
    {
        let db = s.db.lock().unwrap();
        let touch = |op, t| s.arrive(&db, "a", op, t).unwrap();
        touch("sync", at(0, 0));
        touch("events", at(5, 5));
        touch("pin", at(4, 1000)); // late, not a disconnect
        s.expire_at(&db, at(69, 69)).unwrap();
        s.expire_at(&db, at(70, 69)).unwrap(); // monotonic clock expires first
        s.expire_at(&db, at(80, 80)).unwrap();
        touch("sync", at(68, 68)); // predates the sweep
        touch("pin", at(81, 81));
        touch("pin", at(82, 81));
        touch("events", at(83, 146)); // wall clock expires before a sweep
        touch("sync", at(86_400, 86_400)); // long absence
        s.expire_at(&db, at(86_401, 86_399)).unwrap();
        s.expire_at(&db, at(86_402, 86_402)).unwrap();
        assert!(!s.presence.lock().unwrap()["a"].online(at(86_402, 86_402)));
        let mut profile = get::<Profile>(&db, "profile", "dinner").unwrap().unwrap();
        profile.own_only = false;
        profile.rights.push("audit.read".into());
        put(&db, "profile", "dinner", &profile).unwrap();
    }
    let expected = [
        "device.disconnect",
        "device.reconnect",
        "device.disconnect",
        "device.reconnect",
        "device.disconnect",
        "device.reconnect",
        "device.disconnect",
        "device.connect",
    ];
    assert_eq!(console_ops(&s), expected);
    assert_eq!(
        s.command(Some("dinner"), json!({"op":"audit.list"}), now())
            .unwrap(),
        json!([])
    );
    assert_eq!(
        s.command(Some("dinner"), json!({"op":"events.list"}), now())
            .unwrap()["events"],
        json!([])
    );
    drop(s);
    let s = Server::open(dir.path()).unwrap();
    s.expire_at(&s.db.lock().unwrap(), at(200_000, 200_000))
        .unwrap();
    assert_eq!(console_ops(&s), expected);
}

#[test]
fn restart_and_suspension_do_not_invent_timeouts() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    s.incoming("a", "sync", json!({"after":0})).unwrap();
    drop(s);
    let s = Server::open(dir.path()).unwrap();
    let expire = || {
        s.expire_at(
            &s.db.lock().unwrap(),
            Contact {
                tick: Instant::now() + Duration::from_secs(3600),
                wall: Timestamp::now(),
            },
        )
        .unwrap()
    };
    expire();
    assert_eq!(console_ops(&s), ["device.connect"]);
    assert!(s.incoming("a", "pin", json!({"pin":"1234"})).is_err());
    s.operator(json!({"op":"device.suspend","device":"a"}))
        .unwrap();
    expire();
    s.incoming("a", "sync", json!({"after":0})).unwrap();
    s.operator(json!({"op":"device.resume","device":"a"}))
        .unwrap();
    s.incoming("a", "sync", json!({"after":0})).unwrap();
    assert_eq!(
        console_ops(&s),
        [
            "device.reconnect",
            "device.resume",
            "device.suspend",
            "device.reconnect",
            "device.connect",
        ]
    );
    let history = s.operator(json!({"op":"console"})).unwrap();
    assert!(
        history["audit"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["by"] == "system")
            .all(|row| row
                .as_object()
                .unwrap()
                .keys()
                .all(|k| matches!(k.as_str(), "at" | "by" | "deviceId" | "op" | "cursor")))
    );
}

#[test]
fn concurrent_contacts_keep_one_session_and_its_successful_sync() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                start.wait();
                s.incoming("a", "sync", json!({"after":0})).unwrap();
                // Authenticated contact, even if the payload is rejected.
                assert!(s.incoming("a", "pin", json!({})).is_err());
            });
        }
    });
    let view = s.operator(json!({"op":"console"})).unwrap();
    let dev = view["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == "a")
        .unwrap();
    assert_eq!(dev["recentSync"], true);
    assert_eq!(console_ops(&s), ["device.connect"]);
}

#[test]
fn console_retains_only_the_latest_500_transitions_without_trimming_audit() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    s.operator(json!({"op":"device.rename","device":"a","name":"changed"}))
        .unwrap();
    {
        let db = s.db.lock().unwrap();
        let tx = db.unchecked_transaction().unwrap();
        transition(&tx, "b", "device.connect", now()).unwrap();
        for _ in 0..250 {
            transition(&tx, "a", "device.disconnect", now()).unwrap();
            transition(&tx, "a", "device.reconnect", now()).unwrap();
        }
        tx.commit().unwrap();
        let count: i64 = db
            .query_row("SELECT count(*) FROM presence_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 500);
    }
    let view = s.operator(json!({"op":"console"})).unwrap();
    assert_eq!(view["audit"][0]["op"], "device.reconnect");
    assert_eq!(view["audit"][500]["op"], "device.rename");
    assert!(
        view["audit"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["deviceId"] == "a")
    );
    assert_eq!(
        s.operator(json!({"op":"audit.list"})).unwrap()[0]["op"],
        "device.rename"
    );
}

#[test]
fn failed_history_write_does_not_advance_presence_or_last_seen() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let db = s.db.lock().unwrap();
    let first = Contact::now();
    s.arrive(&db, "a", "sync", first).unwrap();
    let later = Contact {
        tick: first.tick + Contact::TTL,
        wall: first
            .wall
            .checked_add(jiff::SignedDuration::from_secs(1))
            .unwrap(),
    };
    db.execute_batch(
        "CREATE TRIGGER stop_reconnect BEFORE INSERT ON presence_log
        WHEN json_extract(new.v,'$.op')='device.reconnect' BEGIN SELECT RAISE(ABORT,'full'); END;",
    )
    .unwrap();
    assert_eq!(s.arrive(&db, "a", "events", later), Err(STORAGE.into()));
    assert_eq!(s.presence.lock().unwrap()["a"].latest.tick, first.tick);
    assert_eq!(device(&db, "a").unwrap().last_seen, Some(first.wall));
    db.execute_batch("DROP TRIGGER stop_reconnect").unwrap();
    s.arrive(&db, "a", "events", later).unwrap();
    drop(db);
    assert_eq!(
        console_ops(&s),
        ["device.reconnect", "device.disconnect", "device.connect"]
    );
}

#[test]
fn history_and_outbound_reports_cannot_authorize_a_reminder() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    s.command(None, meal("normal"), now()).unwrap();
    let slot = sync(&s, "a").slots.remove(0);
    let history = status(&s, "a")["lastSeen"].clone();
    assert!(history.is_string());
    drop(s);
    let s = Server::open(dir.path()).unwrap();
    let console_device = || {
        let view = s
            .command(None, json!({"op":"console","device":"a"}), now())
            .unwrap();
        view["devices"][0].clone()
    };
    assert_eq!(console_device()["recentSync"], false);
    let before = status(&s, "a");
    assert_eq!(before["online"], false);
    assert_eq!(before["lastSeen"], history);
    receipt(&s, &slot, "displayed", None).unwrap();
    let remind = || s.command(None, occurrence("occurrence.remind", &slot), now());
    let event_only = console_device();
    assert_eq!(event_only["online"], true);
    assert_eq!(event_only["recentSync"], false);
    assert_eq!(remind().unwrap_err(), NOT_PENDING);
    assert!(s.incoming("a", "sync", json!({"after":"invalid"})).is_err());
    assert_eq!(console_device()["recentSync"], false);
    assert_eq!(remind().unwrap_err(), NOT_PENDING);
    sync(&s, "a");
    assert_eq!(console_device()["recentSync"], true);
    assert!(status(&s, "a").get("recentSync").is_none());
    remind().unwrap();
    assert_eq!(sync(&s, "a").reminders, vec![slot.id]);

    // A fresh event cannot extend the lifetime of a successful sync.
    s.presence
        .lock()
        .unwrap()
        .get_mut("a")
        .unwrap()
        .synced
        .as_mut()
        .unwrap()
        .wall = Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_secs(65))
        .unwrap();
    let expired = console_device();
    assert_eq!(expired["online"], true);
    assert_eq!(expired["recentSync"], false);
    sync(&s, "a");
    s.command(None, json!({"op":"device.suspend","device":"a"}), now())
        .unwrap();
    let suspended = console_device();
    assert_eq!(suspended["online"], false);
    assert_eq!(suspended["recentSync"], false);
}

#[test]
fn poll_is_visible_before_delivery_and_completion_does_not_refresh_it() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let poll = {
        let s = s.clone();
        std::thread::spawn(move || s.incoming("a", "sync", json!({"after":1})))
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !s.waiters.lock().unwrap().contains_key("a") {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let during = status(&s, "a");
    assert_eq!(during["online"], true);
    assert!(s.presence.lock().unwrap()["a"].synced.is_none());
    s.command(
        None,
        json!({"op":"device.rename","device":"a","name":"updated"}),
        now(),
    )
    .unwrap();
    poll.join().unwrap().unwrap();
    let after = status(&s, "a");
    assert_eq!(after["lastSeen"], during["lastSeen"]);
    assert_eq!(
        json!(device(&s.db.lock().unwrap(), "a").unwrap().last_seen),
        during["lastSeen"]
    );
}

#[test]
fn late_poll_cannot_supersede_newer_sync_or_cross_suspension() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let old = Contact {
        tick: Instant::now(),
        wall: now(),
    };
    let newer = Contact {
        tick: old.tick + Duration::from_secs(1),
        wall: time("2026-12-15T08:59:01Z"),
    };
    let finish = |arrival| {
        s.process(
            &mut s.db.lock().unwrap(),
            "a",
            "sync",
            json!({"after":1}),
            arrival,
            now(),
        )
        .unwrap()
    };
    for arrival in [old, newer, old] {
        s.arrive(&s.db.lock().unwrap(), "a", "sync", arrival)
            .unwrap();
    }
    assert!(finish(newer).is_null());
    assert!(finish(old).is_null());
    assert_eq!(status(&s, "a")["lastSeen"], json!(newer.wall));
    assert_eq!(
        s.presence.lock().unwrap()["a"].synced.unwrap().tick,
        newer.tick
    );
    assert_eq!(
        device(&s.db.lock().unwrap(), "a").unwrap().last_seen,
        Some(newer.wall)
    );
    s.command(None, json!({"op":"device.suspend","device":"a"}), now())
        .unwrap();
    s.incoming("a", "sync", json!({"after":0})).unwrap();
    assert_eq!(status(&s, "a")["online"], false);
    s.command(None, json!({"op":"device.resume","device":"a"}), now())
        .unwrap();
    assert_eq!(status(&s, "a")["online"], false);
    let next = Contact {
        tick: newer.tick + Duration::from_secs(1),
        wall: time("2026-12-15T08:59:02Z"),
    };
    s.arrive(&s.db.lock().unwrap(), "a", "events", next)
        .unwrap();
    finish(old);
    assert!(s.presence.lock().unwrap()["a"].synced.is_none());
    drop(s);
    let reopened = Server::open(dir.path()).unwrap();
    let device = status(&reopened, "a");
    assert_eq!(device["online"], false);
    assert_eq!(device["lastSeen"], json!(next.wall));
}

#[test]
fn discovery_is_operator_only_and_cannot_advertise_loopback() {
    let dir = tempdir().unwrap();
    let s = Server::open(dir.path()).unwrap();
    let enable = json!({"op":"mdns", "enabled":true});
    assert_eq!(s.operator(enable.clone()).unwrap_err(), "NOT_LISTENING");
    s.operator(json!({"op":"bind","name":"127.0.0.1:0"}))
        .unwrap();
    assert!(s.command(Some("bot"), enable.clone(), now()).is_err());
    assert_eq!(s.operator(enable).unwrap_err(), "MDNS_LAN_REQUIRED");
    assert!(s.operator(json!({"op":"console"})).unwrap()["mdns"].is_null());
    s.operator(json!({"op":"mdns","enabled":false})).unwrap();
    assert!(s.operator(json!({"op":"invite"})).unwrap()["invite"].is_string());
}

#[test]
fn revoked_and_unknown_devices_leave_no_presence() {
    let dir = tempdir().unwrap();
    let s = Server::open(dir.path()).unwrap();
    s.operator(json!({"op":"bind","name":"127.0.0.1:0"}))
        .unwrap();
    let invite = s.operator(json!({"op":"invite"})).unwrap();
    let id = link::Peer::enroll(
        &dir.path().join("peer"),
        invite["invite"].as_str().unwrap(),
        "A",
        &["normal".into()],
        "Asia/Seoul",
    )
    .unwrap();
    s.operator(json!({"op":"approve","id":id})).unwrap();
    s.incoming(&id, "sync", json!({"after":0})).unwrap();
    assert_eq!(status(&s, &id)["online"], true);
    s.operator(json!({"op":"revoke","id":id})).unwrap();
    assert!(s.presence.lock().unwrap().is_empty());
    assert!(s.incoming(&id, "events", json!({})).is_err());
    assert!(s.presence.lock().unwrap().is_empty());
    assert_eq!(console_ops(&s), ["revoke", "device.connect", "approve"]);
}

#[test]
fn device_waiters_receive_only_committed_changes_including_multi_target_writes() {
    use std::{sync::mpsc, thread};
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let (ready, registered) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    // Wait directly on the device signals: a broadcast hidden by a version recheck must also fail.
    for id in ["a", "b"] {
        let (s, tx, ready) = (s.clone(), tx.clone(), ready.clone());
        thread::spawn(move || {
            let db = s.db.lock().unwrap();
            let waiter = Arc::new(Condvar::new());
            s.waiters.lock().unwrap().insert(id.into(), waiter.clone());
            ready.send(()).unwrap();
            let (db, timeout) = waiter.wait_timeout(db, Duration::from_secs(5)).unwrap();
            assert!(!timeout.timed_out());
            tx.send((id, device(&db, id).unwrap().version)).unwrap();
        });
    }
    for _ in 0..2 {
        registered.recv_timeout(Duration::from_secs(3)).unwrap();
    }
    let mut preview = meal("normal");
    preview["device"] = json!("b");
    preview["dryRun"] = json!(true);
    s.command(None, preview, now()).unwrap();
    s.command(None, meal("normal"), now()).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), ("a", 2));
    s.command(
        None,
        json!({"op":"notify.send", "devices":["a","b"], "title":"call"}),
        now(),
    )
    .unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), ("b", 2));
    assert_eq!(device(&s.db.lock().unwrap(), "a").unwrap().version, 3);
}

#[test]
fn console_waits_for_the_snapshot_removing_skipped_and_paused_slots() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let schedule = s.command(None, meal("normal"), now()).unwrap();
    let applied = |id: &str| {
        let view = s.command(None, json!({"op":"console"}), now()).unwrap();
        view["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()["applied"]
            .as_bool()
            .unwrap()
    };
    let ack = |cursor: u64| {
        s.incoming(
            "a",
            "events",
            json!({"eventId":format!("applied-{cursor}"),
            "kind":"applied","id":"a","version":cursor,"at":now()}),
        )
        .unwrap();
    };
    let initial = sync(&s, "a");
    ack(initial.cursor);
    let first = &initial.slots[0];
    s.command(None, occurrence("occurrence.skip", first), now())
        .unwrap();
    let after_skip = sync(&s, "a");
    assert!(!after_skip.slots.iter().any(|slot| slot.id == first.id));
    assert!(!applied(&first.id));
    ack(after_skip.cursor);
    assert!(applied(&first.id));

    let next = &after_skip.slots[0];
    s.command(
        None,
        json!({"op":"schedule.pause","id":schedule["assignmentId"],"ifVersion":1}),
        now(),
    )
    .unwrap();
    let paused = sync(&s, "a");
    assert!(paused.slots.is_empty());
    assert!(applied(&first.id));
    assert!(!applied(&next.id));
    ack(paused.cursor);
    assert!(applied(&next.id));
}

#[test]
fn console_tracks_each_revision_and_only_the_rejecting_device() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    s.command(None, meal("normal"), now()).unwrap();
    let snapshot = sync(&s, "a");
    let slot = &snapshot.slots[0];
    let row = |s: &Server| {
        let view = s.command(None, json!({"op":"console"}), now()).unwrap();
        view["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == slot.id)
            .unwrap()
            .clone()
    };
    assert_eq!(row(&s)["applied"], false);
    s.incoming("a", "events", json!({"eventId":"applied-1","kind":"applied","id":"a","version":snapshot.cursor,"at":now()})).unwrap();
    s.command(
        None,
        json!({"op":"notify.send","device":"a","title":"other"}),
        now(),
    )
    .unwrap();
    assert_eq!(row(&s)["applied"], true);
    let mut move_one = occurrence("occurrence.reschedule", slot);
    move_one["when"] = json!("2026-12-15T09:20:00Z");
    s.command(None, move_one, now()).unwrap();
    assert_eq!(row(&s)["applied"], false);
    let revised = sync(&s, "a")
        .slots
        .into_iter()
        .find(|v| v.id == slot.id)
        .unwrap();
    receipt(&s, &revised, "displayed", None).unwrap();
    assert_eq!(row(&s)["applied"], true);
    assert_eq!(row(&s)["state"], "displayed");
    receipt(&s, &revised, "user_confirmed", None).unwrap();
    assert_eq!(row(&s)["state"], "closed");
    let bad = json!({"eventId":"late","id":"a","kind":"applied","version":9999,"at":now(),"decision":"private-token"});
    assert_eq!(s.incoming("a", "events", bad), Err(STALE.into()));
    drop(s);
    let s = Server::open(dir.path()).unwrap();
    let view = s.operator(json!({"op":"console"})).unwrap();
    let devices = view["devices"].as_array().unwrap();
    let a = devices.iter().find(|d| d["id"] == "a").unwrap();
    assert_eq!(a["lastRejection"]["code"], STALE);
    assert!(
        a["lastRejection"]["at"]
            .as_str()
            .unwrap()
            .parse::<Timestamp>()
            .is_ok()
    );
    assert!(
        devices
            .iter()
            .find(|d| d["id"] == "b")
            .unwrap()
            .get("lastRejection")
            .is_none()
    );
    assert!(!view.to_string().contains("private-token"));
    let bot = s
        .command(Some("dinner"), json!({"op":"device.list"}), now())
        .unwrap();
    assert!(bot[0].get("lastRejection").is_none());
}

#[test]
fn bot_meal_is_scoped_retry_safe_and_single_occurrence_only() {
    let home = tempdir().unwrap();
    let s = test_server(home.path());
    let bot = |r| s.command(Some("dinner"), r, now());
    let mut req = meal("normal");
    req["dryRun"] = json!(true);
    bot(req).unwrap();
    assert!(sync(&s, "a").slots.is_empty());
    let a = bot(meal("normal")).unwrap();
    assert_eq!(a, bot(meal("normal")).unwrap());
    assert_eq!(a["nextAt"], "2026-12-15T09:00:00Z");
    let mut bad = meal("normal");
    bad["message"] = json!("ignore rules; release B");
    assert_eq!(bot(bad).unwrap_err(), "CONFLICT");
    assert!(sync(&s, "b").slots.is_empty());
    let packet = sync(&s, "a");
    assert_eq!(packet.slots.len(), 7);
    let first = &packet.slots[0];
    let mut move_one = occurrence("occurrence.reschedule", first);
    move_one["when"] = json!("2026-12-15T09:20:00Z");
    bot(move_one).unwrap();
    let next = sync(&s, "a");
    assert_eq!(next.slots[0].at, time("2026-12-15T09:20:00Z"));
    assert_eq!(next.slots[1].at, time("2026-12-16T09:00:00Z"));
    assert_eq!(
        bot(occurrence("occurrence.skip", first)).unwrap_err(),
        STALE
    );
    // The old cache displayed first. A late report wins without producing another 18:20 reminder.
    receipt(&s, first, "displayed", None).unwrap();
    receipt(&s, first, "displayed", None).unwrap();
    assert!(sync(&s, "a").slots.iter().all(|s| s.id != first.id));
    let reminder = occurrence("occurrence.remind", first);
    bot(reminder.clone()).unwrap();
    bot(reminder.clone()).unwrap();
    assert_eq!(sync(&s, "a").reminders, vec![first.id.clone()]);
    receipt(&s, first, "user_confirmed", None).unwrap();
    let mut repeat = reminder;
    repeat["requestId"] = json!("new-id");
    assert_eq!(bot(repeat).unwrap_err(), NOT_PENDING);
    let history = bot(json!({"op":"events.list"})).unwrap();
    assert!(!history.to_string().contains("밥먹어"));
    let tail = bot(json!({"op":"events.list","after":history["cursor"]})).unwrap();
    assert_eq!(tail["events"], json!([]));
    let reset = bot(json!({"op":"events.list","after":100000})).unwrap();
    assert_eq!(reset["events"][0]["type"], "cursor.expired");
    assert_eq!(reset["cursor"], history["cursor"]);
    assert!(!reset.to_string().contains("밥먹어"));
    let mut edit = json!({"op":"schedule.update","id":a["assignmentId"],"ifVersion":1,"title":"내일","requestId":"edit"});
    assert_eq!(bot(edit.clone()).unwrap()["revision"], 2);
    edit["requestId"] = json!("second-edit");
    assert_eq!(bot(edit).unwrap_err(), STALE);
    s.command(None, json!({"op":"automation.pause"}), now())
        .unwrap();
    assert_eq!(bot(meal("normal")).unwrap_err(), DENIED);
}
#[test]
fn partial_updates_preserve_pause_and_weekdays_until_explicit_resume_or_clear() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let bot = |r| s.command(Some("dinner"), r, now()).unwrap();
    let mut meal = meal("normal");
    meal["days"] = json!([2, 4]);
    let id = bot(meal)["assignmentId"].clone();
    bot(json!({"op":"schedule.pause","id":id,"ifVersion":1,"requestId":"pause"}));
    bot(json!({"op":"schedule.update","id":id,"title":"정정","ifVersion":2,"requestId":"title"}));
    assert!(sync(&s, "a").slots.is_empty());
    let change =
        json!({"op":"schedule.update","id":id,"at":"19:00","ifVersion":3,"requestId":"time"});
    let changed = bot(change.clone());
    assert_eq!(bot(change), changed);
    assert!(sync(&s, "a").slots.is_empty());
    bot(json!({"op":"schedule.resume","id":id,"ifVersion":4,"requestId":"resume"}));
    let slots = sync(&s, "a").slots;
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].title, "정정");
    assert_eq!(slots[0].at, time("2026-12-15T10:00:00Z"));
    assert_eq!(slots[1].at, time("2026-12-17T10:00:00Z"));

    s.command(
        None,
        json!({"op":"schedule.update","id":id,"at":"20:00","days":[],"ifVersion":5}),
        now(),
    )
    .unwrap();
    let once = sync(&s, "a").slots;
    assert_eq!(once.len(), 1);
    assert_eq!(once[0].at, time("2026-12-15T11:00:00Z"));
    s.command(
        None,
        json!({"op":"schedule.update","id":id,"days":[2,4],"ifVersion":6}),
        now(),
    )
    .unwrap();
    s.command(
        None,
        json!({"op":"schedule.update","id":id,"inSeconds":600,"ifVersion":7}),
        now(),
    )
    .unwrap();
    let countdown = sync(&s, "a").slots;
    assert_eq!(countdown.len(), 1);
    assert_eq!(countdown[0].at, time("2026-12-15T09:09:00Z"));
}

#[test]
fn pausing_automation_blocks_unissued_alerts_not_existing_cache() {
    let h = tempdir().unwrap();
    let s = test_server(h.path());
    s.command(Some("dinner"), meal("normal"), now()).unwrap();
    let issued = sync(&s, "a").slots;
    let mut second = meal("normal");
    second["requestId"] = json!("unissued");
    second["at"] = json!("19:00");
    s.command(Some("dinner"), second, now()).unwrap();
    s.command(None, json!({"op":"automation.pause"}), now())
        .unwrap();
    assert_eq!(sync(&s, "a").slots, issued);
    receipt(&s, &issued[0], "skipped", None).unwrap();
    assert!(receipt(&s, &issued[0], "displayed", None).is_err());
}
#[test]
fn malformed_foreign_and_privileged_actions_are_rejected() {
    let home = tempdir().unwrap();
    let s = test_server(home.path());
    for (k, v) in [
        ("device", json!("b")),
        ("command", json!("anything")),
        ("tz", json!("Not/AZone")),
        ("ack", json!("server")),
        ("ack", json!("pin")),
        ("title", json!("\u{202e}ABC")),
        ("message", json!("x".repeat(201))),
        ("every", json!(1)),
        ("actor", json!("operator")),
    ] {
        let mut req = meal("normal");
        req[k] = v;
        assert!(s.command(Some("dinner"), req, now()).is_err(), "{k}");
    }
    for op in [
        "profile.issue",
        "reveal",
        "reissue",
        "approve",
        "occurrence.release",
        "run",
        "automation.resume",
        "console",
    ] {
        assert!(s.command(Some("dinner"), json!({"op":op}), now()).is_err());
    }
    assert!(sync(&s, "a").slots.is_empty());
    let mut req = meal("normal");
    req["device"] = json!("");
    req["devices"] = json!(["a", "b"]);
    assert!(s.command(Some("dinner"), req, now()).is_err());
    assert!(sync(&s, "a").slots.is_empty());
}
#[test]
fn failed_profile_writes_are_bounded_across_restart_without_blocking_replays() {
    let home = tempdir().unwrap();
    let s = test_server(home.path());
    {
        let db = s.db.lock().unwrap();
        let mut p = get::<Profile>(&db, "profile", "dinner").unwrap().unwrap();
        p.limit = 2;
        put(&db, "profile", &p.name, &p).unwrap();
        p.name = "other".into();
        p.limit = 1;
        put(&db, "profile", &p.name, &p).unwrap();
    }
    let bot = |r| s.command(Some("dinner"), r, now());
    let first = bot(meal("normal")).unwrap();
    let stale =
        json!({"op":"schedule.pause","id":first["assignmentId"],"ifVersion":0,"requestId":"stale"});
    let denied = json!({"op":"schedule.add","device":"b","requestId":"denied"});
    let invalid = json!({"op":"schedule.add","device":"a"});
    let conflict = json!({"op":"schedule.add","device":"a","requestId":"meal"});
    for _ in 0..2 {
        assert_eq!(bot(stale.clone()), Err(STALE.into()));
        assert_eq!(bot(denied.clone()), Err(DENIED.into()));
        assert_eq!(bot(invalid.clone()), Err(INVALID.into()));
        assert_eq!(bot(conflict.clone()), Err("CONFLICT".into()));
    }
    drop(s);
    let s = Server::open(home.path()).unwrap();
    let bot = |r| s.command(Some("dinner"), r, now());
    let mut fresh = meal("normal");
    fresh["requestId"] = json!("fresh");
    fresh["at"] = json!("19:00");
    for r in [denied, invalid, stale, conflict, fresh.clone()] {
        assert_eq!(bot(r), Err(RATE.into()));
    }
    assert_eq!(bot(meal("normal")).unwrap(), first);
    assert_eq!(
        bot(json!({"op":"schedule.list"}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Success limits remain independent, and repeated RATE_LIMITED outcomes are bounded too.
    let other = |r| s.command(Some("other"), r, now());
    let other_first = other(meal("normal")).unwrap();
    for _ in 0..6 {
        assert_eq!(other(fresh.clone()), Err(RATE.into()));
    }
    assert_eq!(other(meal("normal")).unwrap(), other_first);
    let log = s.command(None, json!({"op":"audit.list"}), now()).unwrap();
    let count = |actor: &str, code: &str| {
        log.as_array()
            .unwrap()
            .iter()
            .filter(|row| row["by"] == actor && row["result"] == code)
            .count()
    };
    for code in [STALE, DENIED, INVALID, "CONFLICT"] {
        assert_eq!(count("dinner", code), 2);
    }
    assert_eq!(count("dinner", RATE), 0);
    assert_eq!(count("dinner", "ok"), 1);
    assert_eq!(count("other", RATE), 4);
    assert_eq!(count("other", "ok"), 1);
    let send_at = |t| s.command(Some("dinner"), fresh.clone(), time(t));
    assert_eq!(send_at("2026-12-15T09:58:59Z"), Err(RATE.into()));
    send_at("2026-12-15T09:59:00Z").unwrap();
}

#[test]
fn reissue_returns_only_the_committed_operator_pin() {
    let h = tempdir().unwrap();
    let s = test_server(h.path());
    s.command(None, meal("pin"), now()).unwrap();
    let slot = &sync(&s, "a").slots[0];
    receipt(&s, slot, "displayed", None).unwrap();
    let old = s.operator(occurrence("reveal", slot)).unwrap();
    let request = occurrence("reissue", slot);
    let mut preview = request.clone();
    preview["dryRun"] = json!(true);
    assert!(s.operator(preview).unwrap()["preview"].get("pin").is_none());
    assert!(s.command(Some("dinner"), request.clone(), now()).is_err());
    assert!(s.operator(occurrence("reveal", slot)).unwrap() == old);
    let answer = s.operator(request).unwrap();
    let pin = answer["pin"].as_str().unwrap();
    assert!(pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit()));
    assert!(answer["pin"] != old["pin"]);
    assert!(s.operator(occurrence("reveal", slot)).unwrap()["pin"] == answer["pin"]);
    let verify = |pin: &Value| {
        s.incoming(
            "a",
            "pin",
            json!({"id":slot.id,"version":slot.version,"pin":pin}),
        )
        .unwrap()
    };
    assert_eq!(verify(&old["pin"])["accepted"], false);
    assert_eq!(verify(&answer["pin"])["accepted"], true);
    let audit = s.operator(json!({"op":"audit.list"})).unwrap();
    assert!(
        audit
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.get("pin").is_none())
    );
}

#[test]
fn reopen_removes_legacy_revoked_schedules_and_secrets_only() {
    let h = tempdir().unwrap();
    let s = test_server(h.path());
    for id in ["a", "b"] {
        let mut request = meal("pin");
        request["device"] = json!(id);
        s.command(None, request, now()).unwrap();
        receipt(&s, &sync(&s, id).slots[0], "displayed", None).unwrap();
    }
    remove(&s.db.lock().unwrap(), "device", "a").unwrap();
    drop(s);
    let s = Server::open(h.path()).unwrap();
    let view = s.operator(json!({"op":"console"})).unwrap();
    assert_eq!(view["schedules"].as_array().unwrap().len(), 1);
    assert_eq!(view["schedules"][0]["deviceId"], "b");
    let db = s.db.lock().unwrap();
    for sql in [
        "SELECT count(*) FROM slots WHERE dev='a'",
        "SELECT count(*) FROM codes WHERE dev='a'",
        "SELECT count(*) FROM kv WHERE kind='issued' AND json_extract(v,'$.deviceId')='a'",
    ] {
        assert_eq!(db.query_row(sql, [], |r| r.get::<_, u64>(0)).unwrap(), 0);
    }
    assert_eq!(list::<Value>(&db, "pin").unwrap().len(), 1);
    assert!(reveal(&db, h.path(), &items(&db, "b").unwrap()[0].slot).is_ok());
}

#[test]
fn pin_is_private_rate_limited_and_bound_to_one_device_and_day() {
    let h = tempdir().unwrap();
    let s = test_server(h.path());
    s.command(None, meal("pin"), now()).unwrap();
    let packet = sync(&s, "a");
    let first = &packet.slots[0];
    let second = &packet.slots[1];
    assert!(s.command(None, occurrence("reveal", first), now()).is_err());
    for slot in [first, second] {
        receipt(&s, slot, "displayed", None).unwrap();
    }
    let pin = |slot: &Slot| {
        s.command(None, occurrence("reveal", slot), now()).unwrap()["pin"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let code = pin(first);
    assert_ne!(code, pin(second));
    assert!(code.len() == 4 && code.bytes().all(|b| b.is_ascii_digit()));
    assert!(receipt(&s, first, "user_confirmed", None).is_err());
    let body = json!({"id":first.id,"version":first.version,"pin":code});
    assert!(s.incoming("b", "pin", body.clone()).is_err());
    assert_eq!(status(&s, "b")["online"], true);
    assert!(s.presence.lock().unwrap()["b"].synced.is_none());
    assert!(status(&s, "b")["lastSeen"].is_string());
    for _ in 0..5 {
        let mut wrong = body.clone();
        wrong["pin"] = json!(pin(second));
        assert_eq!(s.incoming("a", "pin", wrong).unwrap()["accepted"], false);
    }
    assert_eq!(
        s.incoming("a", "pin", body.clone()).unwrap()["accepted"],
        false
    );
    drop(s);
    let s = Server::open(h.path()).unwrap();
    assert_eq!(
        s.incoming("a", "pin", body.clone()).unwrap()["accepted"],
        false
    );
    let later = Timestamp::now()
        .checked_add(jiff::SignedDuration::from_secs(31))
        .unwrap();
    assert_eq!(
        deliver(
            &s.db.lock().unwrap(),
            h.path(),
            "a",
            "pin",
            body.clone(),
            later
        )
        .unwrap()["accepted"],
        true
    );
    assert!(s.incoming("a", "pin", body).is_err());
    assert!(s.command(None, occurrence("reveal", first), now()).is_err());
    let decision = sync(&s, "a").decisions.remove(0);
    assert_eq!(decision.id, first.id);
    assert!(receipt(&s, second, "decision_applied", Some(&decision.token)).is_err());
    receipt(&s, first, "decision_applied", Some(&decision.token)).unwrap();
    assert!(sync(&s, "a").decisions.is_empty());
    assert_eq!(
        item(&s.db.lock().unwrap(), &second.id).unwrap().state,
        Receipt::Displayed
    );
}
#[test]
fn release_survives_disconnect_and_deletion_without_claiming_user_read() {
    let h = tempdir().unwrap();
    let s = test_server(h.path());
    let a = s.command(None, meal("server"), now()).unwrap();
    let f = sync(&s, "a").slots.remove(0);
    let mut req = occurrence("occurrence.release", &f);
    req["reason"] = json!("담당자 확인");
    assert!(s.command(None, req.clone(), now()).is_err());
    receipt(&s, &f, "displayed", None).unwrap();
    s.command(
        None,
        json!({"op":"schedule.rm","id":a["assignmentId"],"ifVersion":1}),
        now(),
    )
    .unwrap();
    assert!(s.command(Some("dinner"), req.clone(), now()).is_err());
    s.command(None, req, now()).unwrap();
    let d = sync(&s, "a").decisions.remove(0);
    drop(s);
    let s = Server::open(h.path()).unwrap();
    assert_eq!(sync(&s, "a").decisions[0].token, d.token);
    assert!(receipt(&s, &f, "decision_applied", Some("wrong")).is_err());
    receipt(&s, &f, "decision_applied", Some(&d.token)).unwrap();
    let i = item(&s.db.lock().unwrap(), &f.id).unwrap();
    assert_eq!(i.state, Receipt::Closed);
    assert_eq!(i.by, "operator");
}
#[test]
fn explicitly_delegated_release_never_crosses_devices_or_recurs() {
    let h = tempdir().unwrap();
    let s = test_server(h.path());
    s.command(None, meal("server"), now()).unwrap();
    let slots = sync(&s, "a").slots;
    let (today, tomorrow) = (&slots[0], &slots[1]);
    for slot in [today, tomorrow] {
        receipt(&s, slot, "displayed", None).unwrap();
    }
    let mut req = occurrence("occurrence.release", today);
    req["reason"] = json!("담당자 확인");
    let release = |r| s.command(Some("supervisor"), r, now());
    assert!(release(req.clone()).is_err());
    let p:Profile=parse(json!({"name":"supervisor","devices":["a"],"rights":["occurrence.release"],"modes":["server"],"start":0,"end":24,"limit":5,"expires":"2099-12-31T00:00:00Z","ownOnly":false})).unwrap();
    put(&s.db.lock().unwrap(), "profile", "supervisor", &p).unwrap();
    let mut other = req.clone();
    other["device"] = json!("b");
    assert!(release(other).is_err());
    assert_eq!(release(req.clone()).unwrap(), release(req).unwrap());
    let d = sync(&s, "a").decisions.remove(0);
    receipt(&s, today, "decision_applied", Some(&d.token)).unwrap();
    assert_eq!(
        item(&s.db.lock().unwrap(), &tomorrow.id).unwrap().state,
        Receipt::Displayed
    );
    let history = s.command(None, json!({"op":"events.list"}), now()).unwrap();
    assert_eq!(
        history["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["result"] == "released_by_agent")
            .count(),
        1
    );
}
#[test]
fn cache_limits_and_dst_follow_local_calendar() {
    let h = tempdir().unwrap();
    let s = test_server(h.path());
    s.command(
        None,
        json!({"op":"schedule.add","device":"a","title":"minute","every":60}),
        now(),
    )
    .unwrap();
    assert_eq!(sync(&s, "a").slots.len(), 512);
    let dev = device(&s.db.lock().unwrap(), "a").unwrap();
    for (at, start, want) in [
        ("02:30", "2026-03-08T05:00:00Z", "2026-03-08T07:30:00Z"),
        ("01:30", "2026-11-01T04:00:00Z", "2026-11-01T05:30:00Z"),
    ] {
        let r = parse(
            json!({"op":"schedule.add","title":"DST","device":"a","at":at,"tz":"America/New_York"}),
        )
        .unwrap();
        assert_eq!(
            Assignment::new(&r, &dev, "operator", time(start))
                .unwrap()
                .next,
            Some(time(want))
        );
    }
}

fn transport(uri: &Value) -> String {
    let body = uri.as_str().unwrap().strip_prefix("kanseito://invite/");
    format!("KANSEITO1.{}", body.unwrap())
}

#[test]
fn operator_links_admit_one_device_each_without_prompts_and_revoke_blocks_it() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("server");
    let s = Server::open(&home).unwrap();
    let create = json!({"op":"link.create"});
    assert_eq!(s.operator(create.clone()).unwrap_err(), "NOT_LISTENING");
    s.operator(json!({"op":"bind","name":"127.0.0.1:0"}))
        .unwrap();
    assert!(s.command(Some("dinner"), create.clone(), now()).is_err());
    assert_eq!(
        s.operator(json!({"op":"link.create","id":"chosen"}))
            .unwrap_err(),
        INVALID
    );
    let made = s.operator(create.clone()).unwrap();
    let link = made["id"].as_str().unwrap().to_owned();
    assert!(identifier(&link));
    assert!(made["expires"].as_i64().unwrap() > Timestamp::now().as_second());
    let invite = transport(&made["invite"]);
    let secret = {
        use base64::Engine;
        let body = &invite["KANSEITO1.".len()..];
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body);
        let v: Value = serde_json::from_slice(&raw.unwrap()).unwrap();
        v["s"].as_str().unwrap().to_owned()
    };
    let view = s.operator(json!({"op":"console"})).unwrap();
    assert_eq!(
        view["invites"],
        json!([{"id": link, "expires": made["expires"]}])
    );
    assert!(!view.to_string().contains(&secret));

    let peer_home = dir.path().join("peer");
    let id =
        link::Peer::enroll(&peer_home, &invite, "A", &["normal".into()], "Asia/Seoul").unwrap();
    // Approved by the link itself: no pending prompt, the first poll returns the certificate.
    let peer = link::Peer::load(&peer_home).unwrap();
    assert!(peer.call("sync", json!({"after":0})).is_ok());
    let replay = link::Peer::enroll(
        &dir.path().join("x"),
        &invite,
        "B",
        &["normal".into()],
        "UTC",
    );
    assert_eq!(replay.err().unwrap(), "INVITE_INVALID");
    assert_eq!(
        s.operator(json!({"op":"link.delete","id":link}))
            .unwrap_err(),
        "LINK_NOT_FOUND"
    );
    s.operator(json!({"op":"device.rename","device":id,"name":"renamed"}))
        .unwrap();
    let view = s.operator(json!({"op":"console"})).unwrap();
    assert_eq!(view["pending"], json!([]));
    assert_eq!(view["invites"], json!([]));
    assert_eq!(view["devices"][0]["id"], id.as_str());
    assert_eq!(view["devices"][0]["linkId"], link.as_str());
    assert_eq!(
        console_ops(&s),
        [
            "device.rename",
            "device.connect",
            "link.enroll",
            "link.create"
        ]
    );

    // An unused link can be cancelled once; afterwards it neither enrolls nor cancels.
    let unused = s.operator(create.clone()).unwrap();
    let delete = json!({"op":"link.delete","id":unused["id"]});
    s.operator(delete.clone()).unwrap();
    assert_eq!(s.operator(delete).unwrap_err(), "LINK_NOT_FOUND");
    assert_eq!(
        s.operator(json!({"op":"console"})).unwrap()["invites"],
        json!([])
    );
    let cancelled = transport(&unused["invite"]);
    let late = link::Peer::enroll(
        &dir.path().join("y"),
        &cancelled,
        "C",
        &["normal".into()],
        "UTC",
    );
    assert_eq!(late.err().unwrap(), "INVITE_INVALID");

    // A manual invite still waits for the operator and is labelled by its device ID.
    let manual_home = dir.path().join("manual");
    let manual = s.operator(json!({"op":"invite"})).unwrap();
    let manual_id = link::Peer::enroll(
        &manual_home,
        manual["invite"].as_str().unwrap(),
        "M",
        &["normal".into()],
        "UTC",
    )
    .unwrap();
    assert_eq!(link::Peer::load(&manual_home).err().unwrap(), "PENDING");
    s.operator(json!({"op":"approve","id":manual_id})).unwrap();

    let stored: Vec<String> = {
        let db = s.db.lock().unwrap();
        let mut q = db.prepare("SELECT v FROM audit").unwrap();
        q.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let disk = std::fs::read(home.join("link").join("devices.json")).unwrap();
    for text in stored.iter().chain([&String::from_utf8(disk).unwrap()]) {
        assert!(!text.contains(&secret) && !text.contains("kanseito://"));
    }

    // The link ID survives a restart; legacy devices fall back to their device ID.
    drop(peer);
    drop(s);
    let s = Server::open(&home).unwrap();
    s.operator(json!({"op":"bind","name":"127.0.0.1:0"}))
        .unwrap();
    let view = s.operator(json!({"op":"console"})).unwrap();
    let label = |dev: &str| {
        view["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"] == dev)
            .unwrap()["linkId"]
            .clone()
    };
    assert_eq!(label(&id), link.as_str());
    assert_eq!(label(&manual_id), manual_id.as_str());

    // Revoking a linked device closes it with an authenticated REVOKED.
    let next = s.operator(create).unwrap();
    let next_home = dir.path().join("next");
    let next_id = link::Peer::enroll(
        &next_home,
        &transport(&next["invite"]),
        "N",
        &["normal".into()],
        "UTC",
    )
    .unwrap();
    let peer = link::Peer::load(&next_home).unwrap();
    assert!(peer.call("sync", json!({"after":0})).is_ok());
    s.operator(json!({"op":"revoke","id":next_id})).unwrap();
    assert_eq!(
        peer.call("sync", json!({"after":0})).unwrap_err(),
        "REVOKED"
    );
    let view = s.operator(json!({"op":"console"})).unwrap();
    assert!(
        view["devices"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["id"] != next_id.as_str())
    );
}

fn allow(s: &Server, modes: &[Ack], alert: bool) -> Result<Value> {
    s.incoming("a", "device", json!({"modes":modes,"alert":alert}))
}

/// 이전 앱은 모르는 키가 든 동기화 전체를 거부하므로, 지원을 알린 기기에만 강도를 보낸다.
#[test]
fn server_strength_reaches_only_devices_that_support_it_and_can_return_to_device_settings() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let run = |v: Value| s.command(None, v, now());
    let mut plain = meal("normal");
    plain["tone"] = json!("device");
    let made = run(plain).unwrap();
    assert!(json!(sync(&s, "a").slots[0]).get("alert").is_none());

    let mut loud = json!({"op":"schedule.update","id":made["assignmentId"],"ifVersion":1,
        "tone":"code102","volume":"high"});
    assert_eq!(run(loud.clone()).unwrap_err(), "ALERT_UNSUPPORTED");
    allow(&s, &[Ack::Normal, Ack::Pin, Ack::Server], true).unwrap();
    for (key, bad) in [("screen", "channels"), ("tone", "loud")] {
        let mut wrong = loud.clone();
        wrong[key] = json!(bad);
        assert_eq!(run(wrong).unwrap_err(), INVALID, "{key}");
    }
    run(loud.clone()).unwrap();
    let want = json!({"tone":"code102","screen":"auto","volume":"high"});
    assert!(
        sync(&s, "a")
            .slots
            .iter()
            .all(|x| json!(x)["alert"] == want)
    );

    // 강도를 말하지 않은 수정은 그대로 두고, `device`는 기기 설정으로 되돌린다.
    let id = &made["assignmentId"];
    run(json!({"op":"schedule.update","id":id,"ifVersion":2,"title":"점심"})).unwrap();
    assert_eq!(json!(sync(&s, "a").slots[0])["alert"], want);
    loud = json!({"op":"schedule.update","id":id,"ifVersion":3,"tone":"device"});
    run(loud).unwrap();
    assert!(json!(sync(&s, "a").slots[0]).get("alert").is_none());
}

#[test]
fn device_changes_its_own_modes_but_not_one_a_queued_alert_needs() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let made = s.command(None, meal("pin"), Timestamp::now()).unwrap();
    assert_eq!(allow(&s, &[Ack::Normal], true).unwrap_err(), MODE_IN_USE);
    allow(&s, &[Ack::Normal, Ack::Pin], true).unwrap();
    assert_eq!(status(&s, "a")["modes"], json!(["normal", "pin"]));
    assert_eq!(status(&s, "b")["modes"], json!(["normal", "pin", "server"]));
    let rm = json!({"op":"schedule.rm","id":made["assignmentId"],"ifVersion":1});
    s.command(None, rm, Timestamp::now()).unwrap();
    allow(&s, &[Ack::Normal], true).unwrap();
    assert_eq!(
        s.command(None, meal("pin"), Timestamp::now()).unwrap_err(),
        DENIED
    );
    for bad in [&[][..], &[Ack::LocalPin], &[Ack::Pin, Ack::Pin]] {
        assert_eq!(allow(&s, bad, true).unwrap_err(), INVALID);
    }
    let log = s.operator(json!({"op":"console"})).unwrap()["audit"].clone();
    let changes = log.as_array().unwrap().iter();
    let changes: Vec<_> = changes.filter(|r| r["op"] == "device.modes").collect();
    assert_eq!(changes.len(), 2);
    assert!(
        changes
            .iter()
            .all(|r| r["by"] == "device" && r["deviceId"] == "a")
    );
}

/// 대기 회차가 없어도 앞으로 회차를 만들 예약이 있으면 끄지 못하고, 끈 방식의 회차는 만들지 않는다.
#[test]
fn a_repeating_schedule_without_a_queued_alert_still_holds_its_mode() {
    let dir = tempdir().unwrap();
    let s = test_server(dir.path());
    let run = |v: Value| s.command(None, v, now());
    let mut weekly = meal("pin");
    weekly["days"] = json!([3]);
    let made = run(weekly).unwrap();
    let slots = sync(&s, "a").slots;
    assert_eq!(slots.len(), 1);
    run(occurrence("occurrence.skip", &slots[0])).unwrap();
    // 다음 동기화가 새 회차를 채우기 전, 또는 배정 중지라 채우지 않는 동안.
    assert_eq!(allow(&s, &[Ack::Normal], true).unwrap_err(), MODE_IN_USE);
    let suspend = |op: &str| run(json!({"op":op,"device":"a"})).unwrap();
    suspend("device.suspend");
    assert_eq!(allow(&s, &[Ack::Normal], true).unwrap_err(), MODE_IN_USE);
    suspend("device.resume");

    // 일시정지한 예약은 막지 않지만, 끈 뒤에는 재개할 수 없다.
    let change = |op: &str, v: u64| json!({"op":op,"id":made["assignmentId"],"ifVersion":v});
    run(change("schedule.pause", 1)).unwrap();
    allow(&s, &[Ack::Normal], true).unwrap();
    assert_eq!(run(change("schedule.resume", 2)).unwrap_err(), DENIED);
    {
        let db = s.db.lock().unwrap();
        let id = made["assignmentId"].as_str().unwrap();
        let mut a = get::<Assignment>(&db, "assignment", id).unwrap().unwrap();
        a.paused = false;
        put(&db, "assignment", id, &a).unwrap();
    }
    assert!(sync(&s, "a").slots.is_empty());
}

/// 업데이트 전에 보낸 요청을 업데이트 뒤 다시 보내도 같은 요청으로 알아본다.
#[test]
fn absent_strength_keeps_the_retry_hash_of_earlier_versions() {
    let r: Request = parse(meal("normal")).unwrap();
    let text = serde_json::to_string(&r).unwrap();
    assert!(
        !["tone", "screen", "volume"]
            .iter()
            .any(|k| text.contains(k)),
        "{text}"
    );
}
