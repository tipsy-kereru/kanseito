//! 격리 테스트: 임시 홈 두 개(서버·기기)와 루프백 주소만 쓴다.
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::peer::request;
use super::*;

fn modes(m: &[&str]) -> Vec<String> {
    m.iter().map(|s| s.to_string()).collect()
}

/// 받은 그대로 돌려주는 처리기. `fail`이 있으면 처리기 오류, sync `after == 7`이면 1.5초 대기. 호출 수를 센다.
fn echo(calls: Arc<AtomicUsize>) -> Handler {
    Arc::new(move |dev: &str, op: &str, v: Value| {
        calls.fetch_add(1, Ordering::SeqCst);
        if v.get("fail").is_some() {
            return Err("STALE_VERSION".into());
        }
        if op == "sync" && v["after"] == 7 {
            thread::sleep(Duration::from_millis(1500));
        }
        Ok(json!({ "dev": dev, "op": op, "v": v }))
    })
}

fn start(home: &Path, bind: &str) -> (Host, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    (Host::start(home, bind, echo(calls.clone())).unwrap(), calls)
}

fn enroll(host: &Host, home: &Path) -> String {
    let invite = host.invite().unwrap();
    Peer::enroll(
        home,
        &invite,
        "A의 컴퓨터",
        &modes(&["normal", "pin"]),
        "Asia/Seoul",
    )
    .unwrap()
}

fn approved(host: &Host, home: &Path) -> (String, Peer) {
    let id = enroll(host, home);
    host.approve(&id, true).unwrap();
    (id, Peer::load(home).unwrap())
}

fn set_peer_addrs(home: &Path, addrs: &[String]) {
    let path = file(home, PEER_FILE);
    let mut v: Value = read_json(&path).unwrap().unwrap();
    v["addrs"] = json!(addrs);
    write_json(&path, &v).unwrap();
}

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn enroll_approve_call_and_restart() {
    let (srv, dev, other) = (tmp(), tmp(), tmp());
    let (host, _) = start(srv.path(), "127.0.0.1:0");
    let invite = host.invite().unwrap();
    let id = Peer::enroll(
        dev.path(),
        &invite,
        "A의 컴퓨터",
        &modes(&["normal", "pin"]),
        "Asia/Seoul",
    )
    .unwrap();

    let pending = host.pending().unwrap();
    assert_eq!(pending.len(), 1);
    let p = &pending[0];
    assert_eq!(
        (p["id"].as_str(), p["name"].as_str(), p["tz"].as_str()),
        (Some(id.as_str()), Some("A의 컴퓨터"), Some("Asia/Seoul"))
    );
    assert_eq!(p["modes"], json!(["normal", "pin"]));
    let fp = p["fingerprint"].as_str().unwrap();
    assert_eq!(fp.len(), 79);
    assert!(fp.replace(' ', "").starts_with(&id.to_uppercase()));
    assert_eq!(Peer::load(dev.path()).err().as_deref(), Some("PENDING"));

    // 같은 초대는 다시 쓸 수 없다.
    let again = Peer::enroll(other.path(), &invite, "B", &modes(&["normal"]), "UTC");
    assert_eq!(again.unwrap_err(), "INVITE_INVALID");
    assert!(
        read_json::<Value>(&file(other.path(), PEER_FILE))
            .unwrap()
            .is_none()
    );

    host.approve(&id, true).unwrap();
    assert!(host.pending().unwrap().is_empty());
    assert_eq!(host.approve(&id, true).unwrap_err(), "NOT_PENDING");
    let peer = Peer::load(dev.path()).unwrap();
    assert_eq!(
        peer.call("sync", json!({ "after": 5 })).unwrap(),
        json!({ "dev": id, "op": "sync", "v": { "after": 5 } })
    );
    let ev = json!({ "items": [{ "kind": "displayed", "occurrence": "o-1" }] });
    assert_eq!(
        peer.call("events", ev.clone()).unwrap(),
        json!({ "dev": id, "op": "events", "v": ev })
    );
    let pin = json!({ "id": "occ_1-a", "pin": "4821" });
    assert_eq!(
        peer.call("pin", pin.clone()).unwrap(),
        json!({ "dev": id, "op": "pin", "v": pin })
    );
    assert_eq!(
        peer.call("events", json!({ "fail": 1 })).unwrap_err(),
        "STALE_VERSION"
    );
    assert_eq!(peer.call("sync", json!({})).unwrap_err(), "INVALID_REQUEST");
    assert_eq!(
        peer.call("pin", json!({ "id": "../admin" })).unwrap_err(),
        "INVALID_REQUEST"
    );
    assert_eq!(peer.call("revoke", json!({})).unwrap_err(), "UNKNOWN_OP");

    // 재시작: 같은 서버 키·지문, 승인 기록 유지.
    let pin_before = host.shared.pin;
    drop(host);
    let (host, _) = start(srv.path(), "127.0.0.1:0");
    assert_eq!(host.shared.pin, pin_before);
    set_peer_addrs(dev.path(), &host.shared.addrs);
    let peer = Peer::load(dev.path()).unwrap();
    assert_eq!(
        peer.call("sync", json!({ "after": 9 })).unwrap()["dev"],
        json!(id)
    );
}

#[test]
fn server_pin_mismatch_blocks_invite_submission() {
    let (srv, dev) = (tmp(), tmp());
    let (host, _) = start(srv.path(), "127.0.0.1:0");
    let invite = host.invite().unwrap();
    let mut forged = decode_invite(&invite).unwrap();
    forged.p = b64e(&[7u8; 32]);
    let err = Peer::enroll(
        dev.path(),
        &encode_invite(&forged).unwrap(),
        "A",
        &modes(&["normal"]),
        "UTC",
    )
    .unwrap_err();
    assert!(err.contains("SERVER_PIN_MISMATCH"), "{err}");
    assert!(host.pending().unwrap().is_empty());
    assert!(
        read_json::<Value>(&file(dev.path(), PEER_FILE))
            .unwrap()
            .is_none()
    );
    // 초대는 소진되지 않았다.
    Peer::enroll(dev.path(), &invite, "A", &modes(&["normal"]), "UTC").unwrap();
}

#[test]
fn server_rejects_bad_enrollment_without_consuming_invite() {
    let (srv, dev) = (tmp(), tmp());
    let (host, _) = start(srv.path(), "127.0.0.1:0");
    let invite = host.invite().unwrap();
    let inv = decode_invite(&invite).unwrap();
    let anon = pki::client_config(host.shared.pin, None).unwrap();
    let (_, public) = pki::new_device_key().unwrap();
    let body = |name: &str, modes: Value, tz: &str| json!({ "invite": inv.s, "key": b64e(&public), "claim": b64e(&[1u8; 32]), "name": name, "modes": modes, "tz": tz });
    for b in [
        body("A\u{202E}B", json!(["normal"]), "UTC"),
        body("A", json!(["normal", "root"]), "UTC"),
        body("A", json!(["normal"]), "Mars/Base"),
    ] {
        let r = request(&anon, &inv.a, "POST", "/v1/enrollments", Some(&b)).unwrap();
        assert_eq!(
            (r.status, r.json().unwrap_err()),
            (400, "INVALID_REQUEST".to_string())
        );
    }
    let mut extra = body("A", json!(["normal"]), "UTC");
    extra["admin"] = json!(true);
    assert_eq!(
        request(&anon, &inv.a, "POST", "/v1/enrollments", Some(&extra))
            .unwrap()
            .status,
        422
    );
    let wrong = json!({ "invite": b64e(&[9u8; 32]), "key": b64e(&public), "claim": b64e(&[1u8; 32]), "name": "A", "modes": ["normal"], "tz": "UTC" });
    assert_eq!(
        request(&anon, &inv.a, "POST", "/v1/enrollments", Some(&wrong))
            .unwrap()
            .json()
            .unwrap_err(),
        "INVITE_INVALID"
    );
    assert!(host.pending().unwrap().is_empty());
    Peer::enroll(dev.path(), &invite, "A", &modes(&["normal"]), "UTC").unwrap();
}

#[test]
fn expired_invites_rejection_and_pending_expiry() {
    let (srv, a, b, c) = (tmp(), tmp(), tmp(), tmp());
    let (host, _) = start(srv.path(), "127.0.0.1:0");

    let invite = host.invite().unwrap();
    host.shared.book.lock().unwrap().invites[0].expires = now() - 1;
    assert_eq!(
        Peer::enroll(a.path(), &invite, "A", &modes(&["normal"]), "UTC").unwrap_err(),
        "INVITE_INVALID"
    );

    let mut late = decode_invite(&host.invite().unwrap()).unwrap();
    late.e = now() - 1;
    let err = Peer::enroll(
        a.path(),
        &encode_invite(&late).unwrap(),
        "A",
        &modes(&["normal"]),
        "UTC",
    );
    assert_eq!(err.unwrap_err(), "INVITE_EXPIRED");

    let id = enroll(&host, b.path());
    host.approve(&id, false).unwrap();
    assert_eq!(Peer::load(b.path()).err().as_deref(), Some("REJECTED"));
    assert_eq!(host.approve(&id, true).unwrap_err(), "NOT_PENDING");

    let id = enroll(&host, c.path());
    host.shared
        .book
        .lock()
        .unwrap()
        .devices
        .last_mut()
        .unwrap()
        .created = now() - 3_601;
    assert!(host.pending().unwrap().is_empty());
    assert_eq!(host.approve(&id, true).unwrap_err(), "NOT_PENDING");
    assert_eq!(Peer::load(c.path()).err().as_deref(), Some("REJECTED"));
}

#[test]
fn active_invites_are_capped() {
    let srv = tmp();
    let (host, _) = start(srv.path(), "127.0.0.1:0");
    for _ in 0..8 {
        host.invite().unwrap();
    }
    assert_eq!(host.invite().unwrap_err(), "TOO_MANY_INVITES");
}

#[test]
fn revoke_closes_live_session_and_blocks_calls() {
    let (srv, dev) = (tmp(), tmp());
    let (host, calls) = start(srv.path(), "127.0.0.1:0");
    let (id, peer) = approved(&host, dev.path());
    let peer = Arc::new(peer);
    let inflight = {
        let peer = peer.clone();
        thread::spawn(move || peer.call("sync", json!({ "after": 7 })))
    };
    thread::sleep(Duration::from_millis(400));
    host.revoke(&id).unwrap();
    assert!(inflight.join().unwrap().is_err());
    let seen = calls.load(Ordering::SeqCst);
    assert_eq!(
        peer.call("sync", json!({ "after": 1 })).unwrap_err(),
        "REVOKED"
    );
    assert_eq!(peer.report(json!({ "items": [] })).unwrap_err(), "REVOKED");
    assert_eq!(
        peer.call("pin", json!({"id":"x","pin":"1234"}))
            .unwrap_err(),
        "REVOKED"
    );
    assert_eq!(calls.load(Ordering::SeqCst), seen);
    host.revoke(&id).unwrap();
    assert_eq!(
        host.revoke("0000000000000000").unwrap_err(),
        "UNKNOWN_DEVICE"
    );
}

#[test]
fn stalled_handshakes_are_dropped_before_the_tls_timeout() {
    use std::io::{ErrorKind, Read};
    use std::net::TcpStream;

    let srv = tmp();
    let (host, _) = start(srv.path(), "127.0.0.1:0");
    let connect = || TcpStream::connect(&host.shared.addrs[0]).unwrap();
    let _stalled: Vec<_> = (0..host::MAX_ANONYMOUS_PER_IP).map(|_| connect()).collect();
    let mut excess = connect();
    excess
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    assert!(matches!(
        excess.read(&mut [0]).map_err(|e| e.kind()),
        Ok(0) | Err(ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted)
    ));
}

#[test]
fn unauthenticated_limits_are_shared_but_do_not_charge_live_device_polls() {
    use std::sync::{Mutex, mpsc};

    let (srv, dev) = (tmp(), tmp());
    let (started, waiting) = mpsc::channel();
    let (finish, done) = mpsc::channel();
    let done = Mutex::new(done);
    let host = Host::start(
        srv.path(),
        "127.0.0.1:0",
        Arc::new(move |_, _, v| {
            started.send(()).unwrap();
            done.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            Ok(v)
        }),
    )
    .unwrap();
    let (_, peer) = approved(&host, dev.path());
    let remote = IpAddr::from([192, 168, 1, 2]);
    let mut slots: Vec<_> = (0..host::MAX_ANONYMOUS_PER_IP)
        .map(|_| host.shared.admit(remote).unwrap())
        .collect();
    assert!(host.shared.admit(remote).is_none());
    let poll = thread::spawn(move || peer.call("sync", json!({"after":1})));
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    let local = IpAddr::from([127, 0, 0, 1]);
    for _ in 0..host::MAX_ANONYMOUS_PER_IP {
        slots.push(host.shared.admit(local).unwrap());
    }
    for i in slots.len()..host::MAX_ANONYMOUS {
        slots.push(
            host.shared
                .admit(IpAddr::from([10, 0, 0, i as u8]))
                .unwrap(),
        );
    }
    assert!(host.shared.admit(IpAddr::from([10, 1, 1, 1])).is_none());
    finish.send(()).unwrap();
    assert_eq!(poll.join().unwrap().unwrap()["after"], 1);
    drop(slots);
    assert!(host.shared.admit(remote).is_some());
}

#[test]
fn anonymous_access_body_and_rate_limits() {
    let (srv, dev) = (tmp(), tmp());
    let (host, calls) = start(srv.path(), "127.0.0.1:0");
    let (_, peer) = approved(&host, dev.path());
    let addrs = host.shared.addrs.clone();
    let anon = pki::client_config(host.shared.pin, None).unwrap();

    let r = request(&anon, &addrs, "GET", "/v1/sync?after=0", None).unwrap();
    assert_eq!(
        (r.status, r.json().unwrap_err()),
        (401, "UNAUTHORIZED".to_string())
    );
    let r = request(&anon, &addrs, "POST", "/v1/events", Some(&json!({}))).unwrap();
    assert_eq!(r.status, 401);
    // 관리 경로는 기기 네트워크에 없다.
    assert_eq!(
        request(&anon, &addrs, "POST", "/v1/devices", Some(&json!({})))
            .unwrap()
            .status,
        404
    );

    let before = calls.load(Ordering::SeqCst);
    assert!(
        peer.call("events", json!({ "blob": "x".repeat(256 * 1024) }))
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), before);

    // 익명 경로 빈도 제한: 등록·첫 조회 2회를 이미 썼다.
    let poll = json!({ "id": "0000000000000000", "claim": b64e(&[0u8; 32]) });
    let mut passed = 0;
    loop {
        let r = request(&anon, &addrs, "POST", "/v1/enrollments/poll", Some(&poll)).unwrap();
        if r.status == 429 {
            break;
        }
        assert_eq!(r.json().unwrap()["status"], "rejected");
        passed += 1;
        assert!(passed <= 30);
    }
    assert_eq!(passed, 28);
    // 인증 기기 경로는 별도 한도다.
    assert!(peer.call("sync", json!({ "after": 0 })).is_ok());
}

#[test]
fn addresses_update_only_from_pinned_server() {
    let (srv, dev) = (tmp(), tmp());
    let (host, _) = start(srv.path(), "127.0.0.1:0, 127.0.0.1:0");
    let addrs = host.shared.addrs.clone();
    assert_eq!(addrs.len(), 2);
    assert_eq!(decode_invite(&host.invite().unwrap()).unwrap().a, addrs);
    let _ = approved(&host, dev.path());
    set_peer_addrs(dev.path(), &addrs[1..]);
    let peer = Peer::load(dev.path()).unwrap();
    peer.call("sync", json!({ "after": 0 })).unwrap();
    let saved: Value = read_json(&file(dev.path(), PEER_FILE)).unwrap().unwrap();
    assert_eq!(saved["addrs"], json!(addrs));
}

#[test]
fn forget_and_reenroll_guard() {
    let (srv, dev) = (tmp(), tmp());
    let (host, _) = start(srv.path(), "127.0.0.1:0");
    let _ = approved(&host, dev.path());
    let invite = host.invite().unwrap();
    assert_eq!(
        Peer::enroll(dev.path(), &invite, "A", &modes(&["normal"]), "UTC").unwrap_err(),
        "ALREADY_ENROLLED"
    );
    Peer::forget(dev.path()).unwrap();
    assert_eq!(
        Peer::load(dev.path()).err().as_deref(),
        Some("NOT_ENROLLED")
    );
    Peer::forget(dev.path()).unwrap();
    Peer::enroll(dev.path(), &invite, "A", &modes(&["normal"]), "UTC").unwrap();
}

#[test]
fn address_and_text_rules() {
    for ok in [
        "127.0.0.1:0",
        "192.168.0.10:7443",
        "10.1.2.3:7443",
        "100.100.1.2:7443",
        "[fd7a:115c:a1e0::1]:7443",
        "[::1]:0",
    ] {
        assert!(bind_addr(ok).is_ok(), "{ok}");
    }
    for bad in [
        "0.0.0.0:7443",
        "[::]:7443",
        "8.8.8.8:80",
        "100.128.0.1:1",
        "[2001:db8::1]:1",
        "example.com:80",
        "192.168.0.10",
    ] {
        assert!(bind_addr(bad).is_err(), "{bad}");
    }
    assert!(peer_addr("192.168.0.10:0").is_err());
    assert!(plain_text("A의 컴퓨터", 64));
    for bad in ["", " A", "A\nB", "\u{202E}A", "A\u{2066}", &"가".repeat(65)] {
        assert!(!plain_text(bad, 64), "{bad:?}");
    }
    assert!(modes_ok(&modes(&MODES)));
    assert!(
        !modes_ok(&[]) && !modes_ok(&modes(&["normal", "normal"])) && !modes_ok(&modes(&["root"]))
    );
    assert!(tz_ok("Asia/Seoul") && !tz_ok("Mars/Base"));
    assert!(decode_invite("KANSEITO1.!!!").is_err());
    let public = Invite {
        a: vec!["8.8.8.8:7443".into()],
        p: b64e(&[0u8; 32]),
        s: b64e(&[0u8; 32]),
        e: now() + 60,
    };
    assert!(decode_invite(&encode_invite(&public).unwrap()).is_err());
    let dir = tmp();
    assert_eq!(
        Peer::enroll(
            dir.path(),
            "KANSEITO1.x",
            "A\tB",
            &modes(&["normal"]),
            "UTC"
        )
        .unwrap_err(),
        "INVALID_REQUEST"
    );
}

#[test]
fn foreign_device_certificate_is_refused() {
    let srv = tmp();
    let (host, calls) = start(srv.path(), "127.0.0.1:0");
    // 다른 서버 키가 같은 발급자 이름으로 서명한 인증서.
    let (other_key, _) = pki::new_host().unwrap();
    let (dev_key, public) = pki::new_device_key().unwrap();
    let cert = pki::issue(
        &other_key,
        &public,
        &device_id(&public),
        now(),
        now() + 86_400,
    )
    .unwrap();
    let cfg = pki::client_config(host.shared.pin, Some((cert, dev_key))).unwrap();
    assert!(request(&cfg, &host.shared.addrs, "GET", "/v1/sync?after=0", None).is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
