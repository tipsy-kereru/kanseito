//! Two isolated peers and a real CLI subprocess. No installed apps, real user data or loud alerts.
use kanseito::network::{Ack, Server, client::Client, link::Peer};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

/// macOS 키체인 항목은 만든 실행 파일만 신뢰한다. CLI는 테스트 바이너리와 다른 실행 파일이라 승인 창이 뜨고,
/// 창을 볼 사람이 없는 CI에서는 `SecItemCopyMatching`이 영원히 기다린다. 서버와 CLI가 공유하는 봉인 키만
/// 모든 앱 허용(`-A`)으로 미리 만든다. 제품 코드의 항목 권한은 그대로다. 다른 OS에서는 아무 일도 하지 않는다.
struct SharedSealingKey(Option<String>);
impl SharedSealingKey {
    fn seed(server_home: &Path) -> Self {
        if !cfg!(target_os = "macos") {
            return Self(None);
        }
        use sha2::{Digest, Sha256};
        // `network::secret::platform_key`의 계정 이름과 같아야 한다.
        let account = format!(
            "{:x}-{:x}",
            Sha256::digest(server_home.as_os_str().as_encoded_bytes()),
            Sha256::digest(b"sealing")
        );
        let hex: String = rand::random::<[u8; 32]>()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut add = Command::new("security");
        add.args(["add-generic-password", "-A", "-s", "kanseito.network"])
            .args(["-a", &account, "-X", &hex]);
        let out = output_within(add);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Self(Some(account))
    }
}
impl Drop for SharedSealingKey {
    fn drop(&mut self) {
        if let Some(account) = &self.0 {
            let _ = Command::new("security")
                .args([
                    "delete-generic-password",
                    "-s",
                    "kanseito.network",
                    "-a",
                    account,
                ])
                .output();
        }
    }
}

/// 테스트 프로세스 안에서 멈추면(키체인 호출 등) CI는 단계 제한까지 아무것도 남기지 않는다. 90초 안에 끝나지
/// 않으면 macOS는 `sample`로 이 프로세스의 스택과 관련 프로세스 목록을 남기고 실패 종료한다. 정상 실행은 수 초다.
fn watchdog() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(90));
            let run = |program: &str, args: &[&str]| {
                Command::new(program)
                    .args(args)
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_default()
            };
            let pid = std::process::id().to_string();
            let stack = if cfg!(target_os = "macos") {
                run("sample", &[&pid, "3", "-mayDie"])
            } else {
                String::new()
            };
            let procs = run("ps", &["-axo", "pid,ppid,etime,command"]);
            // 테스트 스레드가 만든 스레드는 libtest 출력 캡처를 물려받아 `eprintln!`이 사라진다.
            let _ = writeln!(
                std::io::stderr(),
                "테스트 프로세스 {pid}가 90초 안에 끝나지 않음\nps=\n{procs}\nsample=\n{stack}"
            );
            std::process::exit(101);
        });
    });
}

fn drain(r: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = r {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    })
}

/// CLI 하위 프로세스가 끝나지 않으면 테스트 전체가 CI 제한 시간까지 멈춘다. 제한을 넘으면 macOS는 `sample`로
/// 스택을 남기고 종료한 뒤 stdout·stderr와 함께 실패시킨다.
fn output_within(mut cmd: Command) -> Output {
    const LIMIT: Duration = Duration::from_secs(60);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let started = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if started.elapsed() > LIMIT {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let Some(status) = status else {
        #[cfg(target_os = "macos")]
        let stack = Command::new("sample")
            .args([&child.id().to_string(), "3", "-mayDie"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        #[cfg(not(target_os = "macos"))]
        let stack = String::new();
        let _ = child.kill();
        let _ = child.wait();
        let out = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
        let err = String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned();
        panic!(
            "CLI가 {LIMIT:?} 안에 끝나지 않음: {cmd:?}\nstdout={out}\nstderr={err}\nsample={stack}"
        );
    };
    Output {
        status,
        stdout: out.join().unwrap(),
        stderr: err.join().unwrap(),
    }
}

fn kanseito(root: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_kanseito"));
    c.env("KANSEITO_HOME", root).env("KANSEITO_NO_LAUNCH", "1");
    c
}
fn cli(root: &Path, args: &[&str], status: i32) -> Value {
    let mut c = kanseito(root);
    c.arg("server")
        .args(args)
        .args(["--profile", "dinner", "--json"]);
    let out = output_within(c);
    let result: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        panic!(
            "CLI stdout not JSON; exit={:?}, stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        )
    });
    assert_eq!(out.status.code(), Some(status), "{result}");
    assert_eq!(result["ok"], status == 0);
    result
}
#[test]
fn server_subcommand_refuses_outside_server_mode_without_touching_anything() {
    let root = tempfile::tempdir().unwrap();
    let mut c = kanseito(root.path());
    c.args(["server", "device", "list", "--profile", "dinner", "--json"]);
    let out = output_within(c);
    assert_eq!(out.status.code(), Some(3));
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["ok"], false);
    assert_eq!(result["error"]["code"], "SERVER_UNAVAILABLE");
    assert_eq!(result["error"]["kind"], "unavailable");
    assert_eq!(result["error"]["retryable"], true);
    // 모드 거부는 stdout JSON 메시지만으로 일반 연결 실패와 구분된다.
    let message = result["error"]["message"].as_str().unwrap();
    assert!(message.contains("server"), "{message}");
    assert_ne!(message, "서버 관리 채널에 연결할 수 없음");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    // 입력 오류는 모드와 무관하게 1.
    let out = kanseito(root.path())
        .args(["server", "device", "list", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["error"]["code"],
        "INVALID_INPUT"
    );
}
#[test]
fn server_help_and_version_work_in_any_mode_and_name_the_subcommand() {
    let root = tempfile::tempdir().unwrap();
    for flag in ["--help", "--version"] {
        let mut c = kanseito(root.path());
        c.args(["server", flag]);
        let out = output_within(c);
        assert_eq!(out.status.code(), Some(0), "{flag}");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("kanseito server"), "{text}");
        assert!(!text.contains("kanseito-server"), "{text}");
    }
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}
#[test]
fn operator_pairing_scoped_bot_and_real_device_receipts() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    watchdog();
    let _sealing = SharedSealingKey::seed(&home.join("server"));
    let server = Server::open(&home.join("server")).unwrap();
    server.start().unwrap();
    let addr = std::env::var("KANSEITO_TEST_BIND").unwrap_or_else(|_| "127.0.0.1:0".into());
    server.operator(json!({"op":"bind","name":addr})).unwrap();
    let pair = |name: &str| {
        let invite = server.operator(json!({"op":"invite"})).unwrap();
        let invite = invite["invite"].as_str().unwrap();
        let path = home.join(name);
        let modes = vec!["normal".to_string()];
        let id = Peer::enroll(&path, invite, name, &modes, "Asia/Seoul").unwrap();
        assert!(Peer::enroll(&home.join("replay"), invite, "C", &modes, "Asia/Seoul").is_err());
        assert_eq!(Peer::load(&path).err().unwrap(), "PENDING");
        server.operator(json!({"op":"approve","id":id})).unwrap();
        (id, Peer::load(&path).unwrap())
    };
    let (a, peer) = pair("A");
    let (b, second) = pair("B");
    server.operator(json!({"op":"profile.issue","profileSpec":{"name":"dinner","devices":[a],"rights":["read","schedule.write","notify.send"],"modes":["normal"],"start":0,"end":24,"limit":10,"expires":"2099-12-31T00:00:00Z","ownOnly":true}})).unwrap();
    let devices = cli(home, &["device", "list"], 0);
    assert_eq!(devices["data"].as_array().unwrap().len(), 1);
    assert_eq!(devices["data"][0]["id"], a);
    let add = [
        "schedule",
        "add",
        "--device",
        &a,
        "--title",
        "저녁 식사",
        "--message",
        "밥먹어",
        "--at",
        "18:00",
        "--days",
        "mon,tue,wed,thu,fri,sat,sun",
        "--tz",
        "Asia/Seoul",
        "--ack",
        "normal",
        "--request-id",
        "meal-a",
    ];
    let created = cli(home, &add, 0);
    assert_eq!(created, cli(home, &add, 0));
    let mut other = add;
    other[3] = &b;
    other[17] = "meal-b";
    cli(home, &other, 2);
    let snap = peer.call("sync", json!({"after":0})).unwrap();
    let slot = &snap["slots"][0];
    assert_eq!(slot["message"], "밥먹어");
    assert_eq!(snap["slots"].as_array().unwrap().len(), 7);
    assert_eq!(
        second.call("sync", json!({"after":0})).unwrap()["slots"],
        json!([])
    );
    let event = json!({"eventId":"test-displayed","id":slot["id"],"version":slot["version"],"at":slot["at"],"kind":"displayed"});
    assert!(second.call("events", event.clone()).is_err());
    peer.call("events", event.clone()).unwrap();
    peer.call("events", event).unwrap();
    let events = cli(home, &["events", "list", "--device", &a], 0);
    assert_eq!(
        events["data"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["type"] == "occurrence.displayed")
            .count(),
        1
    );
    assert!(!events.to_string().contains("밥먹어"));
    server
        .operator(json!({"op":"profile.revoke","id":"dinner"}))
        .unwrap();
    cli(home, &["device", "list"], 2);
    server.operator(json!({"op":"revoke","id":a})).unwrap();
    assert!(peer.call("sync", json!({"after":0})).is_err());
}
fn eventually(mut condition: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(12);
    while !condition() {
        assert!(std::time::Instant::now() < until, "receipt timed out");
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
}
#[test]
fn client_cache_and_operator_complete_all_three_modes_over_tls() {
    watchdog();
    let root = tempfile::tempdir().unwrap();
    let server = Server::open(&root.path().join("server")).unwrap();
    server
        .operator(json!({"op":"bind","name":"127.0.0.1:0"}))
        .unwrap();
    let invite = server.operator(json!({"op":"invite"})).unwrap();
    let client = Client::open(&root.path().join("client")).unwrap();
    let modes = vec![Ack::Normal, Ack::Pin, Ack::Server];
    let device = client
        .enroll(invite["invite"].as_str().unwrap(), "A", modes.clone())
        .unwrap();
    server
        .operator(json!({"op":"approve","id":device}))
        .unwrap();
    for ack in modes {
        server
            .operator(json!({"op":"notify.send","title":"밥먹어","device":device,"ack":ack}))
            .unwrap();
    }
    eventually(|| client.tick().unwrap().pending.len() == 3);
    let pending = client.tick().unwrap().pending;
    for alert in &pending {
        client.shown(&alert.slot.id, true).unwrap();
    }
    for alert in &pending {
        let s = &alert.slot;
        let request = |op: &str| json!({"op":op,"id":s.id,"device":device,"ifVersion":s.version});
        eventually(|| server.operator(request("occurrence.show")).unwrap()["state"] == "displayed");
        match s.ack {
            Ack::Normal => client.confirm(&s.id, "").unwrap(),
            Ack::Pin => {
                let answer = server.operator(request("reveal")).unwrap();
                client
                    .confirm(&s.id, answer["pin"].as_str().unwrap())
                    .unwrap();
            }
            Ack::Server => {
                assert!(client.confirm(&s.id, "").is_err());
                let mut release = request("occurrence.release");
                release["reason"] = json!("담당자 확인");
                server.operator(release).unwrap();
            }
            Ack::LocalPin => unreachable!(),
        }
    }
    eventually(|| client.tick().unwrap().pending.is_empty());
    eventually(|| {
        pending.iter().all(|a| {
            server
                .operator(json!({"op":"occurrence.show","id":a.slot.id}))
                .unwrap()["state"]
                == "closed"
        })
    });
    let log = server.operator(json!({"op":"events.list"})).unwrap();
    for result in [
        "confirmed_by_user",
        "confirmed_by_server_pin",
        "released_by_operator",
    ] {
        assert_eq!(
            log["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["result"] == result)
                .count(),
            1
        );
    }
    client.forget(&device).unwrap();
    assert!(client.tick().unwrap().device.is_empty());
}
