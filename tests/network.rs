//! Two isolated peers and a real CLI subprocess. No installed apps, real user data or loud alerts.
use kanseito::network::{Ack, Server, client::Client, link::Peer};
use serde_json::{Value, json};
use std::{
    io::Read,
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

/// macOS 파일 키체인 항목은 만든 실행 파일만 신뢰한다(ad-hoc 빌드에서는 실행 파일마다 cdhash가 다르다).
/// 제품에서도 서버와 같은 `kanseito` 실행 파일(예: `Kanseito.app/Contents/MacOS/kanseito`)로 CLI를 호출해야
/// 승인 창 없이 통과한다. 테스트에서는 서버가 테스트 바이너리 안에서 실행되므로 정상 경로 통합 테스트만
/// 같은 테스트 바이너리의 자식으로 CLI를 실행(`cli_in_test_binary`)하고, 다른 실행 파일(실제 `kanseito`
/// 바이너리)이 접근할 때 무한 대기 없이 `KEY_UNAVAILABLE`로 끝나는 동작은 별도 회귀 테스트로 검증한다.
const CLI_IN_TEST_BINARY: bool = cfg!(target_os = "macos");
const CLI_ARGS: &str = "KANSEITO_TEST_CLI_ARGS";

/// 부모가 `CLI_ARGS`로 넘긴 인자로 `main.rs`와 같은 경로(`Cli` 해석 → `cli::run`)를 실행하고 종료 코드로 끝낸다.
/// 일반 실행에서는 환경 변수가 없어 아무 일도 하지 않는다.
#[test]
fn cli_in_test_binary() {
    use clap::Parser;
    let Ok(args) = std::env::var(CLI_ARGS) else {
        return;
    };
    let args: Vec<String> = serde_json::from_str(&args).unwrap();
    let cli =
        kanseito::cli::Cli::try_parse_from(std::iter::once("kanseito".to_string()).chain(args))
            .unwrap();
    std::process::exit(kanseito::cli::run(cli.cmd.unwrap()));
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
fn run_cli(root: &Path, args: &[&str]) -> Output {
    let args: Vec<&str> = ["server"]
        .into_iter()
        .chain(args.iter().copied())
        .chain(["--profile", "dinner", "--json"])
        .collect();
    if !CLI_IN_TEST_BINARY {
        let mut c = kanseito(root);
        c.args(args);
        return output_within(c);
    }
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args([
        "--exact",
        "cli_in_test_binary",
        "--nocapture",
        "--test-threads=1",
    ])
    .env("KANSEITO_HOME", root)
    .env("KANSEITO_NO_LAUNCH", "1")
    .env(CLI_ARGS, serde_json::to_string(&args).unwrap());
    let mut out = output_within(c);
    // libtest가 `test <이름> ... `을 같은 줄에 먼저 쓰므로 첫 `{`부터가 CLI 출력이다.
    let json = String::from_utf8_lossy(&out.stdout)
        .lines()
        .rev()
        .find_map(|l| l.find('{').map(|i| l[i..].to_string()))
        .unwrap_or_default();
    out.stdout = json.into_bytes();
    out
}
/// `kanseito mcp` 도구 한 번 호출: `(isError, 본문)`.
fn mcp(root: &Path, tool: &str, args: Value) -> (bool, Value) {
    use std::io::{BufRead, Write};
    let mut child = kanseito(root)
        .arg("mcp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for line in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18",
            "capabilities":{},"clientInfo":{"name":"test","version":"0"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":tool,"arguments":args}}),
    ] {
        writeln!(stdin, "{line}").unwrap();
    }
    let reply = std::io::BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .find(|v| v["id"] == 2)
        .unwrap();
    let _ = child.kill();
    child.wait().unwrap();
    let text = reply["result"]["content"][0]["text"].as_str();
    let body = serde_json::from_str(text.unwrap_or_else(|| panic!("{reply}"))).unwrap();
    (reply["result"]["isError"] == true, body)
}
fn cli(root: &Path, args: &[&str], status: i32) -> Value {
    let out = run_cli(root, args);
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
    let mut c = kanseito(root.path());
    c.args(["server", "device", "list", "--json"]);
    let out = output_within(c);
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
    // On macOS, also exercise the separately signed executable before the same-binary success case.
    if CLI_IN_TEST_BINARY {
        check_cross_binary_keychain(home);
    }
    let devices = cli(home, &["device", "list"], 0);
    assert_eq!(devices["data"].as_array().unwrap().len(), 1);
    // macOS 키체인은 실행 파일마다 승인을 요구하므로 별도 바이너리인 MCP는 다른 OS에서만 끝까지 확인한다.
    if !CLI_IN_TEST_BINARY {
        let list = json!({"profile":"dinner","op":"device.list"});
        assert_eq!(
            mcp(home, "server_read", list),
            (false, devices["data"].clone())
        );
        let mut add = json!({"profile":"dinner","op":"schedule.add","requestId":"mcp-1","device":a,
            "title":"T","inSeconds":600,"ack":"normal","dryRun":true});
        let (err, v) = mcp(home, "server_write", add.clone());
        assert!(!err, "{v}");
        add["device"] = json!(b);
        let (err, v) = mcp(home, "server_write", add);
        assert!(err && v["error"]["code"] == "FORBIDDEN", "{v}");
        let none = cli(home, &["schedule", "list"], 0);
        assert_eq!(none["data"], json!([]));
    }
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
    let id = created["data"]["assignmentId"].as_str().unwrap();
    cli(
        home,
        &[
            "schedule",
            "pause",
            id,
            "--if-version",
            "1",
            "--request-id",
            "pause-meal",
        ],
        0,
    );
    cli(
        home,
        &[
            "schedule",
            "update",
            id,
            "--at",
            "09:00",
            "--if-version",
            "2",
            "--request-id",
            "edit-meal",
        ],
        0,
    );
    let edited = cli(home, &["schedule", "show", id], 0);
    assert_eq!(edited["data"]["paused"], true);
    assert_eq!(edited["data"]["at"], "09:00");
    assert_eq!(edited["data"]["days"], json!([1, 2, 3, 4, 5, 6, 7]));
    server
        .operator(json!({"op":"profile.revoke","id":"dinner"}))
        .unwrap();
    cli(home, &["device", "list"], 2);
    server.operator(json!({"op":"revoke","id":a})).unwrap();
    assert!(peer.call("sync", json!({"after":0})).is_err());
    let console = server.operator(json!({"op":"console"})).unwrap();
    assert_eq!(console["schedules"], json!([]));
    assert_eq!(console["occurrences"], json!([]));
    assert_eq!(console["devices"][0]["id"], b);
    assert_eq!(
        server.operator(json!({"op":"schedule.list"})).unwrap(),
        json!([])
    );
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
    let seen = kanseito::cli::svc_managed(&root.path().join("client"))
        .unwrap()
        .unwrap();
    assert_eq!(seen.device, device);
    assert_eq!(seen.alarms.len(), 3);
    for a in &seen.alarms {
        assert_eq!((a.title.as_str(), a.state), ("밥먹어", "unconfirmed"));
    }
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

#[test]
fn device_owner_changes_allowed_modes_after_pairing_and_gets_the_server_strength() {
    let root = tempfile::tempdir().unwrap();
    let server = Server::open(&root.path().join("server")).unwrap();
    server
        .operator(json!({"op":"bind","name":"127.0.0.1:0"}))
        .unwrap();
    let client = Client::open(&root.path().join("client")).unwrap();
    let device = client
        .enroll(&link_invite(&server), "A", vec![Ack::Normal])
        .unwrap();
    let shown = || server.operator(json!({"op":"console"})).unwrap()["devices"][0].clone();
    let send = |ack: &str| {
        server.operator(
            json!({"op":"schedule.add","title":"T","device":device,"ack":ack,
            "inSeconds":600,"tone":"code102","screen":"popup"}),
        )
    };
    eventually(|| shown()["alert"] == true && client.tick().unwrap().online);
    assert!(send("pin").is_err());

    // 잇따라 바꿔도 앞의 변경이 되돌아가지 않는다.
    client.allow(Ack::Server, true).unwrap();
    client.allow(Ack::Pin, true).unwrap();
    assert_eq!(shown()["modes"], json!(["normal", "server", "pin"]));
    client.allow(Ack::Server, false).unwrap();
    assert!(client.allow(Ack::Normal, false).is_err());
    assert_eq!(shown()["modes"], json!(["normal", "pin"]));
    let made = send("pin").unwrap();
    eventually(|| client.tick().unwrap().next.len() == 1);
    let slot = json!(client.tick().unwrap().next[0]);
    assert_eq!(
        slot["alert"],
        json!({"tone":"code102","screen":"popup","volume":"normal"})
    );

    // 남은 PIN 예약이 있으면 끄지 못하고, 양쪽 모두 그대로다.
    assert_eq!(client.allow(Ack::Pin, false).unwrap_err(), "MODE_IN_USE");
    assert_eq!(client.tick().unwrap().modes, [Ack::Normal, Ack::Pin]);
    assert_eq!(shown()["modes"], json!(["normal", "pin"]));
    server
        .operator(json!({"op":"schedule.rm","id":made["assignmentId"],"ifVersion":1}))
        .unwrap();
    client.allow(Ack::Pin, false).unwrap();
    assert_eq!(client.tick().unwrap().modes, [Ack::Normal]);
    assert!(send("pin").is_err());
    send("normal").unwrap();
    eventually(|| client.tick().unwrap().next.len() == 1);
    assert!(client.tick().unwrap().error.is_none());

    // 앱을 켠 채 연결을 폐기하고 다시 등록해도 지원을 알린다.
    client.forget(&device).unwrap();
    let again = client
        .enroll(&link_invite(&server), "A", vec![Ack::Normal])
        .unwrap();
    eventually(|| {
        server
            .operator(json!({"op":"device.show","device":again}))
            .unwrap()["alert"]
            == true
    });
}

/// `link.create` hands out `kanseito://invite/<body>`; the GUI turns it into the transport string.
fn link_invite(server: &std::sync::Arc<Server>) -> String {
    let made = server.operator(json!({"op":"link.create"})).unwrap();
    let uri = made["invite"].as_str().unwrap();
    format!(
        "KANSEITO1.{}",
        uri.strip_prefix("kanseito://invite/").unwrap()
    )
}

#[test]
fn operator_link_pairs_a_client_without_approval_and_revoke_stops_only_future_alerts() {
    let root = tempfile::tempdir().unwrap();
    let server = Server::open(&root.path().join("server")).unwrap();
    server
        .operator(json!({"op":"bind","name":"127.0.0.1:0"}))
        .unwrap();
    let client = Client::open(&root.path().join("client")).unwrap();
    let modes = vec![Ack::Normal, Ack::Server];
    let device = client
        .enroll(&link_invite(&server), "A", modes.clone())
        .unwrap();
    let console = server.operator(json!({"op":"console"})).unwrap();
    assert_eq!(console["pending"], json!([]));
    assert_eq!(console["devices"][0]["id"], device.as_str());
    server
        .operator(json!({"op":"notify.send","title":"now","device":device,"ack":"server"}))
        .unwrap();
    server
        .operator(json!({"op":"schedule.add","title":"later","device":device,"inSeconds":3600,"ack":"normal","requestId":"later"}))
        .unwrap();
    eventually(|| {
        let s = client.tick().unwrap();
        s.pending.len() == 1 && s.next.len() == 1
    });
    let alert = client.tick().unwrap().pending[0].slot.id.clone();
    client.shown(&alert, true).unwrap();

    server.operator(json!({"op":"revoke","id":device})).unwrap();
    eventually(|| client.tick().unwrap().error.as_deref() == Some("REVOKED"));
    let status = client.tick().unwrap();
    // The outstanding alert stays unconfirmed; only cached future alerts stop.
    assert_eq!(status.pending.len(), 1);
    assert_eq!(status.pending[0].slot.id, alert);
    assert!(status.next.is_empty());
    assert_eq!(client.obligations().unwrap(), 1);
    assert_eq!(
        client.enroll(&link_invite(&server), "A", modes.clone()),
        Err("ALREADY_PAIRED".into())
    );

    // Re-pairing goes through the explicit forget, then a fresh link admits a new device.
    client.forget(&device).unwrap();
    let again = client.enroll(&link_invite(&server), "A", modes).unwrap();
    assert_ne!(again, device);
    eventually(|| {
        let s = client.tick().unwrap();
        s.device == again && s.online && s.error.is_none()
    });
}

fn check_cross_binary_keychain(home: &Path) {
    let started = Instant::now();
    let mut c = kanseito(home);
    c.args(["server", "device", "list", "--profile", "dinner", "--json"]);
    let out = output_within(c);
    let result: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        panic!(
            "CLI stdout not JSON; exit={:?}, stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        )
    });
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "키체인 조회가 제한 시간 안에 끝나지 않음: {:?}",
        started.elapsed()
    );
    // A pre-authorized binary may also succeed on macOS.
    if !out.status.success() {
        assert_eq!(out.status.code(), Some(3), "{result}");
        assert_eq!(result["ok"], false);
        assert_eq!(result["error"]["code"], "KEY_UNAVAILABLE");
        assert_eq!(result["error"]["kind"], "unavailable");
        assert_eq!(result["error"]["retryable"], false);
        let message = result["error"]["message"].as_str().unwrap_or("");
        assert!(message.contains("kanseito.network"), "{message}");
    } else {
        assert_eq!(out.status.code(), Some(0), "{result}");
        assert_eq!(result["ok"], true);
        assert_eq!(result["data"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn real_cli_binary_reports_key_unavailable_when_sealing_key_is_missing() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let server_home = home.join("server");
    let _server = Server::open(&server_home).unwrap();
    let profiles = server_home.join("admin").join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(profiles.join("orphan.key"), vec![0u8; 60]).unwrap();

    let mut c = kanseito(home);
    c.args(["server", "device", "list", "--profile", "orphan", "--json"]);
    let out = output_within(c);
    assert_eq!(
        out.status.code(),
        Some(3),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["ok"], false);
    assert_eq!(result["error"]["code"], "KEY_UNAVAILABLE");
    assert_eq!(result["error"]["kind"], "unavailable");
    assert_eq!(result["error"]["retryable"], false);
    assert!(
        result["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("kanseito.network")
    );
    assert!(!server_home.join("keys.lock").exists());
}
