//! MCP 통합 테스트: `seal-timer mcp` 프로세스를 임시 `SEAL_TIMER_HOME`으로 띄워 stdio JSON-RPC로 대화한다.
//! 사용자 데이터 폴더는 쓰지 않고 앱 자동 실행은 `SEAL_TIMER_NO_LAUNCH=1`로 끈다.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    out: BufReader<ChildStdout>,
    next: u64,
}

impl Mcp {
    fn start(home: &TempDir) -> Mcp {
        let mut child = Command::new(env!("CARGO_BIN_EXE_seal-timer"))
            .arg("mcp")
            .env("SEAL_TIMER_HOME", home.path())
            .env("SEAL_TIMER_NO_LAUNCH", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let out = BufReader::new(child.stdout.take().unwrap());
        let mut m = Mcp {
            child,
            stdin,
            out,
            next: 0,
        };
        let init = m.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "test", "version": "0"}}),
        );
        assert!(
            init["result"]["capabilities"]["tools"].is_object(),
            "{init}"
        );
        m.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        m
    }

    fn send(&mut self, v: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(self.out.read_line(&mut line).unwrap() > 0, "서버가 끊김");
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id {
                return v;
            }
        }
    }

    /// 도구 호출. `(isError, 본문 JSON)`.
    fn call(&mut self, name: &str, args: Value) -> (bool, Value) {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}));
        let res = &r["result"];
        assert!(res.is_object(), "프로토콜 오류: {r}");
        let text = res["content"][0]["text"].as_str().unwrap();
        (
            res["isError"] == true,
            serde_json::from_str(text).unwrap_or_else(|e| panic!("JSON 아님: {e}\n{text}")),
        )
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().unwrap().keys().cloned().collect()
}

fn cli_list(home: &TempDir) -> Value {
    let o = Command::new(env!("CARGO_BIN_EXE_seal-timer"))
        .args(["list", "--json"])
        .env("SEAL_TIMER_HOME", home.path())
        .env("SEAL_TIMER_NO_LAUNCH", "1")
        .output()
        .unwrap();
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn tools_are_exactly_the_eight_and_have_no_approve() {
    let h = tempfile::tempdir().unwrap();
    let mut m = Mcp::start(&h);
    let r = m.request("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: BTreeSet<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    let want: BTreeSet<&str> = [
        "timer_add",
        "timer_list",
        "timer_show",
        "timer_remove",
        "timer_pause",
        "timer_resume",
        "timer_fire_now",
        "timer_runs",
    ]
    .into();
    assert_eq!(names, want);
    for t in tools {
        let n = t["name"].as_str().unwrap();
        assert!(!n.contains("approve") && !n.contains("edit") && !n.contains("set_command"));
        // 명령을 다루는 도구는 GUI 승인 문구를 싣는다.
        if matches!(n, "timer_add" | "timer_resume" | "timer_fire_now") {
            assert!(
                t["description"].as_str().unwrap().contains("GUI에서 승인"),
                "{n}"
            );
        }
    }
}

#[test]
fn command_timer_flow_matches_cli_schema() {
    let h = tempfile::tempdir().unwrap();
    let mut m = Mcp::start(&h);

    // 명령 포함 → pending.
    let (err, t) = m.call(
        "timer_add",
        json!({"title": "훅", "every": "1m", "cmd": "echo hello-n6"}),
    );
    assert!(!err, "{t}");
    assert_eq!(t["phase"], "pending");
    assert_eq!(t["approved"], false);
    assert_eq!(t["nextDue"], Value::Null);

    // pending은 실행 거부(상태 오류), 이력 없음.
    let (err, e) = m.call("timer_fire_now", json!({"id": "t1"}));
    assert!(err);
    assert_eq!(e["error"]["kind"], "state");
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("GUI에서 승인")
    );
    assert_eq!(m.call("timer_runs", json!({"id": "t1"})).1, json!([]));

    // pending은 일시정지·재개도 거부.
    assert_eq!(
        m.call("timer_pause", json!({"id": "t1"})).1["error"]["kind"],
        "state"
    );
    assert_eq!(
        m.call("timer_resume", json!({"id": "t1"})).1["error"]["kind"],
        "state"
    );

    // 알림 전용 → active.
    let (err, t2) = m.call("timer_add", json!({"title": "알림", "in": "1h"}));
    assert!(!err, "{t2}");
    assert_eq!(t2["phase"], "active");
    assert!(t2["nextDue"].is_string());

    // list는 CLI `list --json`과 같은 스키마·값.
    let (err, list) = m.call("timer_list", json!({}));
    assert!(!err);
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list, cli_list(&h));
    assert_eq!(keys(&list[0]), keys(&t));

    // show, pause/resume, fire(알림 전용), runs.
    assert_eq!(m.call("timer_show", json!({"id": "t2"})).1, t2);
    assert_eq!(
        m.call("timer_pause", json!({"id": "t2"})).1["phase"],
        "paused"
    );
    assert_eq!(
        m.call("timer_resume", json!({"id": "t2"})).1["phase"],
        "active"
    );
    assert_eq!(
        m.call("timer_fire_now", json!({"id": "t2"})).1,
        json!({"notified": true})
    );
    let runs = m.call("timer_runs", json!({"id": "t2", "limit": 5})).1;
    assert_eq!(runs.as_array().unwrap().len(), 1);

    // remove 후 show는 입력 오류.
    assert_eq!(
        m.call("timer_remove", json!({"id": "t2"})).1,
        json!({"removed": "t2"})
    );
    let (err, e) = m.call("timer_show", json!({"id": "t2"}));
    assert!(err);
    assert_eq!(e["error"]["kind"], "input");
}

#[test]
fn invalid_input_is_an_input_error_and_stores_nothing() {
    let h = tempfile::tempdir().unwrap();
    let mut m = Mcp::start(&h);
    for args in [
        json!({"title": "x", "every": "abc"}),
        json!({"title": "x"}),
        json!({"title": "x", "in": "1m", "every": "1m"}),
        json!({"title": "x", "in": "1m", "timeout": "5s"}),
        json!({"title": "x", "in": "1m", "cmd": "echo", "timeout": "1h"}),
        json!({"title": "x", "in": "1m", "cmd": "echo", "cwd": "Z:/없는/폴더"}),
        json!({"title": " ", "in": "1m"}),
    ] {
        let (err, e) = m.call("timer_add", args.clone());
        assert!(err, "{args}");
        assert_eq!(e["error"]["kind"], "input", "{args}: {e}");
    }
    assert_eq!(m.call("timer_list", json!({})).1, json!([]));
}

/// 승인은 MCP에 없다. 테스트가 코어 API로만 승인한다(GUI 대역). 그 뒤 fire_now는 명령을 실행하고
/// 결과는 `timer_runs`와 같은 이력 스키마다.
#[test]
fn approved_fire_now_runs_the_command() {
    let h = tempfile::tempdir().unwrap();
    let mut m = Mcp::start(&h);
    m.call(
        "timer_add",
        json!({"title": "훅", "every": "1m", "cmd": "echo hello-n6"}),
    );
    let s = seal_timer::store::Store::open(h.path()).unwrap();
    let hash = s
        .get("t1", jiff::Timestamp::now())
        .unwrap()
        .unwrap()
        .command
        .unwrap()
        .hash();
    s.approve("t1", &hash, &jiff::Zoned::now()).unwrap();
    let (err, e) = m.call("timer_fire_now", json!({"id": "t1"}));
    assert!(!err, "{e}");
    assert_eq!(e["outcome"], "success");
    assert_eq!(e["exitCode"], 0);
    assert!(e["stdout"].as_str().unwrap().contains("hello-n6"));
    let runs = m.call("timer_runs", json!({"id": "t1"})).1;
    assert_eq!(runs, json!([e]));
}

/// N6-R1-01: 클라이언트가 stdin을 닫으면 패닉 없이 exit 0으로 끝난다(`kill`이 아니라 정상 종료 경로).
#[test]
fn stdin_eof_exits_cleanly() {
    let h = tempfile::tempdir().unwrap();
    let mut m = Mcp::start(&h);
    m.call("timer_list", json!({}));
    drop(m.stdin.take());
    let code = m.child.wait().unwrap().code();
    let mut err = String::new();
    m.child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert_eq!(code, Some(0), "stderr: {err}");
    assert!(!err.contains("panic"), "{err}");
}
