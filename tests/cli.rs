//! CLI 통합 테스트: 실제 바이너리를 임시 `KANSEITO_HOME`으로 실행한다. 사용자 데이터 폴더는 쓰지 않고
//! 앱 자동 실행은 `KANSEITO_NO_LAUNCH=1`로 끈다. `--json` 출력 스키마는 여기서 고정한다.

use std::collections::BTreeSet;
use std::process::Command;

use jiff::Zoned;
use kanseito::store::Store;
use serde_json::Value;
use tempfile::TempDir;

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Out {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|e| panic!("JSON 아님: {e}\n{}", self.stdout))
    }
}

fn seal(home: &TempDir, args: &[&str]) -> Out {
    let o = Command::new(env!("CARGO_BIN_EXE_kanseito"))
        .args(args)
        .env("KANSEITO_HOME", home.path())
        .env("KANSEITO_NO_LAUNCH", "1")
        .output()
        .unwrap();
    Out {
        code: o.status.code().unwrap(),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

fn keys(v: &Value) -> BTreeSet<&str> {
    v.as_object().unwrap().keys().map(String::as_str).collect()
}

fn set(names: &[&'static str]) -> BTreeSet<&'static str> {
    names.iter().copied().collect()
}

fn add(home: &TempDir, args: &[&str]) -> Value {
    let mut a = vec!["add", "--json"];
    a.extend_from_slice(args);
    let o = seal(home, &a);
    assert_eq!(o.code, 0, "{}", o.stderr);
    o.json()
}

const ECHO: &str = "echo hello-n4";

#[test]
fn command_timer_is_pending_and_fire_is_refused_with_exit_2() {
    let h = tempfile::tempdir().unwrap();
    let t = add(&h, &["--title", "훅", "--every", "1m", "--cmd", ECHO]);
    assert_eq!(t["id"], "t1");
    assert_eq!(t["phase"], "pending");
    assert_eq!(t["approved"], false);
    assert_eq!(t["nextDue"], Value::Null);
    let o = seal(&h, &["fire", "t1"]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("GUI에서 승인 필요"), "{}", o.stderr);
    // 거부된 fire는 이력을 남기지 않는다.
    assert_eq!(
        seal(&h, &["runs", "t1", "--json"]).json(),
        Value::Array(vec![])
    );
}

#[test]
fn notify_only_timer_is_active() {
    let h = tempfile::tempdir().unwrap();
    let t = add(&h, &["--title", "알림", "--in", "1h"]);
    assert_eq!(t["phase"], "active");
    assert_eq!(t["command"], Value::Null);
    assert_eq!(
        t["schedule"],
        serde_json::json!({"countdown": {"secs": 3600}})
    );
    assert!(t["nextDue"].is_string());
}

#[test]
fn json_schema_is_fixed() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "a", "--at", "09:30", "--days", "mon,fri"]);
    add(
        &h,
        &[
            "--title",
            "b",
            "--every",
            "90s",
            "--cmd",
            ECHO,
            "--timeout",
            "20s",
        ],
    );
    let list = seal(&h, &["list", "--json"]).json();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let fields = set(&[
        "id",
        "title",
        "schedule",
        "phase",
        "pauseReason",
        "retry",
        "command",
        "approved",
        "approvedAt",
        "nextDue",
        "lastOutcome",
        "createdAt",
        "message",
        "notify",
    ]);
    for t in list {
        assert_eq!(keys(t), fields);
    }
    assert_eq!(
        list[0]["schedule"],
        serde_json::json!({"alarm": {"time": "09:30:00", "days": [1, 5]}})
    );
    assert_eq!(
        list[1]["schedule"],
        serde_json::json!({"interval": {"secs": 90}})
    );
    assert_eq!(
        keys(&list[1]["command"]),
        set(&["command", "cwd", "timeoutSecs"])
    );
    assert_eq!(list[1]["command"]["timeoutSecs"], 20);
    assert_eq!(list[1]["command"]["cwd"], Value::Null);
    // show는 list의 한 원소와 같은 스키마·내용이다.
    assert_eq!(seal(&h, &["show", "t1", "--json"]).json(), list[0]);
}

#[test]
fn runs_json_schema_is_fixed() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "a", "--every", "1m", "--cmd", ECHO]);
    approve(&h, "t1");
    assert_eq!(seal(&h, &["fire", "t1"]).code, 0);
    let runs = seal(&h, &["runs", "t1", "--json"]).json();
    assert_eq!(
        keys(&runs[0]),
        set(&[
            "at",
            "timer",
            "kind",
            "outcome",
            "commandHash",
            "exitCode",
            "durationMs",
            "stdout",
            "stderr",
            "note",
        ])
    );
}

#[test]
fn invalid_input_exits_1_and_stores_nothing() {
    let h = tempfile::tempdir().unwrap();
    let file = h.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    let file = file.to_str().unwrap();
    let long_title = "가".repeat(201);
    let long_cmd = "x".repeat(8001);
    let cases: Vec<Vec<&str>> = vec![
        vec!["--title", "t", "--in", "0s"],
        vec!["--title", "t", "--in", "-5s"],
        vec!["--title", "t", "--in", "5"],
        vec!["--title", "t", "--in", "abc"],
        vec!["--title", "t", "--in", "366d"],
        vec!["--title", "t", "--every", "99999999999999999999d"],
        vec!["--title", "t", "--at", "25:00"],
        vec!["--title", "t", "--at", "9"],
        vec!["--title", "t", "--at", "09:00", "--days", "xyz"],
        vec!["--title", "  ", "--in", "5s"],
        vec!["--title", &long_title, "--in", "5s"],
        vec!["--title", "t", "--in", "5s", "--cmd", " "],
        vec!["--title", "t", "--in", "5s", "--cmd", &long_cmd],
        vec![
            "--title",
            "t",
            "--in",
            "5s",
            "--cmd",
            ECHO,
            "--timeout",
            "11m",
        ],
        vec![
            "--title",
            "t",
            "--in",
            "5s",
            "--cmd",
            ECHO,
            "--timeout",
            "0s",
        ],
        vec![
            "--title",
            "t",
            "--in",
            "5s",
            "--cmd",
            ECHO,
            "--cwd",
            "Z:\\no\\such\\dir",
        ],
        vec!["--title", "t", "--in", "5s", "--cmd", ECHO, "--cwd", file],
        // clap 수준 오류도 exit 1
        vec!["--title", "t"],
        vec!["--title", "t", "--in", "5s", "--every", "5s"],
        vec!["--title", "t", "--in", "5s", "--days", "mon"],
        vec!["--title", "t", "--in", "5s", "--cwd", "."],
    ];
    for c in cases {
        let mut a = vec!["add"];
        a.extend_from_slice(&c);
        let o = seal(&h, &a);
        assert_eq!(o.code, 1, "{c:?}\n{}", o.stderr);
        assert!(!o.stderr.is_empty(), "{c:?}");
    }
    assert_eq!(seal(&h, &["list", "--json"]).json(), Value::Array(vec![]));
}

#[test]
fn durations_and_defaults() {
    let h = tempfile::tempdir().unwrap();
    // 기본 타임아웃 = 주기(최대 10분). 카운트다운·알람은 주기가 없어 최대치.
    let a = add(&h, &["--title", "a", "--in", "30s", "--cmd", ECHO]);
    assert_eq!(a["command"]["timeoutSecs"], 600);
    let b = add(&h, &["--title", "b", "--every", "1h", "--cmd", ECHO]);
    assert_eq!(b["command"]["timeoutSecs"], 600);
    let e = add(&h, &["--title", "e", "--every", "30s", "--cmd", ECHO]);
    assert_eq!(e["command"]["timeoutSecs"], 30);
    let c = add(&h, &["--title", "c", "--at", "03:00", "--cmd", ECHO]);
    assert_eq!(c["command"]["timeoutSecs"], 600);
    let d = add(&h, &["--title", "d", "--in", "1h30m"]);
    assert_eq!(d["schedule"]["countdown"]["secs"], 5400);
}

#[test]
fn cwd_is_normalized_to_existing_absolute_dir() {
    let h = tempfile::tempdir().unwrap();
    let sub = h.path().join("w");
    std::fs::create_dir(&sub).unwrap();
    let dotted = format!("{}{}.", sub.display(), std::path::MAIN_SEPARATOR);
    let t = add(
        &h,
        &[
            "--title", "c", "--in", "1m", "--cmd", ECHO, "--cwd", &dotted,
        ],
    );
    let cwd = t["command"]["cwd"].as_str().unwrap();
    assert!(std::path::Path::new(cwd).is_absolute() && std::path::Path::new(cwd).is_dir());
    assert!(!cwd.starts_with(r"\\?\") && !cwd.ends_with('.'), "{cwd}");
}

/// 승인은 CLI에 없다. 테스트가 코어 API로만 승인한다(GUI 대역).
fn approve(h: &TempDir, id: &str) {
    let s = Store::open(h.path()).unwrap();
    let t = s.get(id, jiff::Timestamp::now()).unwrap().unwrap();
    let hash = t.command.unwrap().hash();
    let t = s.approve(id, &hash, &Zoned::now()).unwrap();
    assert!(t.state.approved.is_some());
}

#[test]
fn approved_fire_runs_and_runs_json_has_exit_and_output() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "훅", "--every", "1m", "--cmd", ECHO]);
    approve(&h, "t1");
    let o = seal(&h, &["fire", "t1"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(
        o.stdout.contains("실행함") && o.stdout.contains("hello-n4"),
        "{}",
        o.stdout
    );
    let runs = seal(&h, &["runs", "t1", "--json"]).json();
    let r = &runs.as_array().unwrap()[0];
    assert_eq!(r["kind"], "run");
    assert_eq!(r["outcome"], "success");
    assert_eq!(r["exitCode"], 0);
    assert!(r["stdout"].as_str().unwrap().contains("hello-n4"));
    assert_eq!(
        seal(&h, &["show", "t1", "--json"]).json()["lastOutcome"],
        "success"
    );
}

#[test]
fn failing_command_is_reported_not_a_cli_error() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "f", "--every", "1m", "--cmd", "exit 3"]);
    approve(&h, "t1");
    // 명령의 실패는 이력의 결과이고 CLI 자체는 성공(exit 0)이다. 재시도 대기 중인 두 번째 fire는 거부(2).
    assert_eq!(seal(&h, &["fire", "t1"]).code, 0);
    let r = seal(&h, &["runs", "t1", "--json"]).json();
    assert_eq!(r[0]["outcome"], "failed");
    assert_eq!(r[0]["exitCode"], 3);
    assert_eq!(
        seal(&h, &["show", "t1", "--json"]).json()["phase"],
        "retrying"
    );
    assert_eq!(seal(&h, &["fire", "t1"]).code, 2);
}

#[test]
fn runs_limit_keeps_latest_in_order() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "n", "--every", "1m"]);
    for _ in 0..3 {
        assert_eq!(seal(&h, &["fire", "t1"]).code, 0);
    }
    let all = seal(&h, &["runs", "t1", "--json"]).json();
    let two = seal(&h, &["runs", "t1", "--json", "--limit", "2"]).json();
    assert_eq!(all.as_array().unwrap().len(), 3);
    assert_eq!(two, Value::Array(all.as_array().unwrap()[1..].to_vec()));
    assert_eq!(all[0]["outcome"], "notified");
}

#[test]
fn rm_then_show_is_not_found() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "x", "--in", "1h"]);
    assert_eq!(seal(&h, &["rm", "t1"]).code, 0);
    let o = seal(&h, &["show", "t1"]);
    assert_eq!(o.code, 1);
    assert!(o.stderr.contains("타이머 없음"), "{}", o.stderr);
    assert_eq!(seal(&h, &["rm", "t1"]).code, 1);
    assert_eq!(seal(&h, &["fire", "t1"]).code, 1);
    assert_eq!(seal(&h, &["list"]).stdout.trim(), "타이머 없음");
}

/// 서버 캐시가 손상돼도 개인 타이머와 앱 상태는 보인다.
#[test]
fn unreadable_server_cache_hides_neither_timers_nor_status() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "개인", "--in", "1h"]);
    for bad in ["", "손상된 파일"] {
        std::fs::write(h.path().join("managed.sqlite"), bad).unwrap();
        let list = seal(&h, &["list"]);
        assert_eq!(list.code, 0, "{}", list.stderr);
        assert!(list.stdout.contains("개인"));
        assert!(list.stderr.contains("STORAGE_ERROR"), "{}", list.stderr);
        let status = seal(&h, &["status", "--json"]);
        assert_eq!(status.code, 0, "{}", status.stderr);
        let status = status.json();
        assert_eq!(status["managed"], Value::Null);
        assert_eq!(status["managedError"], "STORAGE_ERROR");
        assert!(status["mode"].is_string());
        assert_eq!(seal(&h, &["managed"]).code, 3);
    }
}

#[test]
fn status_does_not_create_the_data_folder() {
    let h = tempfile::tempdir().unwrap();
    let missing = h.path().join("none");
    let o = Command::new(env!("CARGO_BIN_EXE_kanseito"))
        .args(["status", "--json"])
        .env("KANSEITO_HOME", &missing)
        .output()
        .unwrap();
    assert!(o.status.success());
    let status: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(status["appRunning"], false);
    assert!(!missing.exists());
}

#[test]
fn pause_and_resume() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "p", "--every", "1m"]);
    assert_eq!(seal(&h, &["resume", "t1"]).code, 2);
    assert_eq!(seal(&h, &["pause", "t1"]).code, 0);
    let t = seal(&h, &["show", "t1", "--json"]).json();
    assert_eq!(
        (t["phase"].as_str(), t["pauseReason"].as_str()),
        (Some("paused"), Some("user"))
    );
    assert_eq!(t["nextDue"], Value::Null);
    assert_eq!(seal(&h, &["pause", "t1"]).code, 2);
    assert_eq!(seal(&h, &["fire", "t1"]).code, 2);
    assert_eq!(seal(&h, &["resume", "t1"]).code, 0);
    assert_eq!(
        seal(&h, &["show", "t1", "--json"]).json()["phase"],
        "active"
    );
}

#[test]
fn pending_timer_cannot_be_paused_or_resumed() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "p", "--every", "1m", "--cmd", ECHO]);
    assert_eq!(seal(&h, &["pause", "t1"]).code, 2);
    assert_eq!(seal(&h, &["resume", "t1"]).code, 2);
    assert_eq!(
        seal(&h, &["show", "t1", "--json"]).json()["phase"],
        "pending"
    );
}

/// 결정 3: CLI에 승인 수단이 없다.
#[test]
fn cli_has_no_approve() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "p", "--every", "1m", "--cmd", ECHO]);
    for args in [
        vec!["approve", "t1"],
        vec!["resume", "t1", "--approve"],
        vec!["add", "--approve"],
    ] {
        assert_eq!(seal(&h, &args).code, 1, "{args:?}");
    }
    let help = seal(&h, &["--help"]);
    assert_eq!(help.code, 0);
    assert!(
        !help
            .stdout
            .lines()
            .any(|l| l.trim_start().starts_with("approve"))
    );
    assert_eq!(
        seal(&h, &["show", "t1", "--json"]).json()["phase"],
        "pending"
    );
}

#[test]
fn empty_home_env_is_an_input_error() {
    let o = Command::new(env!("CARGO_BIN_EXE_kanseito"))
        .args(["list"])
        .env("KANSEITO_HOME", "")
        .env("KANSEITO_NO_LAUNCH", "1")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
}

// ───── N4 리뷰 minor 회귀 ─────

/// (a) 손상된 알람 요일 0이 describe에서 디버그 underflow 패닉(exit 101)을 내지 않는다.
#[test]
fn corrupt_alarm_day_zero_does_not_panic() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "a", "--at", "09:30", "--days", "mon"]);
    let f = h.path().join("timers.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    v["t1"]["schedule"]["alarm"]["days"] = serde_json::json!([0]);
    std::fs::write(&f, serde_json::to_vec(&v).unwrap()).unwrap();
    for args in [&["list"][..], &["show", "t1"], &["list", "--json"]] {
        let o = seal(&h, args);
        assert_eq!(o.code, 0, "{args:?}: {}", o.stderr);
    }
}

/// (b) 같은 타이머를 동시에 지우면 정확히 하나만 성공하고 나머지는 "없음"(입력 오류)이다.
#[test]
fn concurrent_rm_has_exactly_one_winner() {
    let h = tempfile::tempdir().unwrap();
    for round in 0..8 {
        add(&h, &["--title", "r", "--in", "1h"]);
        let id = format!("t{}", round + 1);
        let spawn = || {
            Command::new(env!("CARGO_BIN_EXE_kanseito"))
                .args(["rm", &id])
                .env("KANSEITO_HOME", h.path())
                .env("KANSEITO_NO_LAUNCH", "1")
                .output()
                .unwrap()
                .status
                .code()
                .unwrap()
        };
        let (a, b) = std::thread::scope(|s| {
            let (x, y) = (s.spawn(spawn), s.spawn(spawn));
            (x.join().unwrap(), y.join().unwrap())
        });
        let mut codes = [a, b];
        codes.sort_unstable();
        assert_eq!(codes, [0, 1], "round {round}");
    }
}

/// (c) F14: 회차를 소비한 단발 타이머는 목록에서 "활성"이 아니라 "완료"로 보인다.
#[test]
fn consumed_one_shot_is_labelled_done() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "한번", "--in", "1h"]);
    assert!(seal(&h, &["list"]).stdout.contains("활성"));
    // 스케줄러가 회차를 소비한 상태(`last_due`)를 만든다.
    let s = Store::open(h.path()).unwrap();
    let now = jiff::Timestamp::now();
    let l = s.lock().unwrap();
    let mut timers = l.load(now).unwrap();
    timers.get_mut("t1").unwrap().last_due = Some(now);
    l.save(&timers).unwrap();
    drop(l);
    let l = seal(&h, &["list"]).stdout;
    assert!(l.contains("완료") && !l.contains("활성"), "{l}");
}

/// (d) 숨김 앱의 cwd는 호출자 폴더가 아니라 데이터 폴더(없으면 exe 폴더)다.
#[test]
fn hidden_app_cwd_is_data_dir_or_exe_dir() {
    let h = tempfile::tempdir().unwrap();
    let got = kanseito::cli::hidden_spawn_dir_for(Some(h.path().to_path_buf()));
    assert_eq!(got.as_deref(), Some(h.path()));
    let missing = h.path().join("없음");
    let got = kanseito::cli::hidden_spawn_dir_for(Some(missing)).unwrap();
    assert_eq!(got, std::env::current_exe().unwrap().parent().unwrap());
}

/// N6-R1-02: 같은 타이머에 동시에 pause/resume하면 정확히 하나만 성공하고 나머지는 상태 거부(exit 2).
#[test]
fn concurrent_pause_and_resume_have_one_winner() {
    let h = tempfile::tempdir().unwrap();
    add(&h, &["--title", "p", "--every", "1m"]);
    for (verb, want) in [("pause", "paused"), ("resume", "active")] {
        let spawn = || {
            Command::new(env!("CARGO_BIN_EXE_kanseito"))
                .args([verb, "t1"])
                .env("KANSEITO_HOME", h.path())
                .env("KANSEITO_NO_LAUNCH", "1")
                .output()
                .unwrap()
                .status
                .code()
                .unwrap()
        };
        let (a, b) = std::thread::scope(|s| {
            let (x, y) = (s.spawn(spawn), s.spawn(spawn));
            (x.join().unwrap(), y.join().unwrap())
        });
        let mut codes = [a, b];
        codes.sort_unstable();
        assert_eq!(codes, [0, 2], "{verb}");
        assert_eq!(seal(&h, &["show", "t1", "--json"]).json()["phase"], want);
    }
}

/// N6-R1-02: 없는 타이머의 pause/resume은 입력 오류(exit 1)다.
#[test]
fn pause_resume_missing_timer_is_input_error() {
    let h = tempfile::tempdir().unwrap();
    assert_eq!(seal(&h, &["pause", "t9"]).code, 1);
    assert_eq!(seal(&h, &["resume", "t9"]).code, 1);
}

#[test]
fn alert_control_matches_gui_settings_and_resets() {
    let h = tempfile::tempdir().unwrap();
    let cfg = r#"{"notify":{"countdown":{"sound":false,"alert":{"tone":"ding","volume":"low"}}}}"#;
    std::fs::write(h.path().join("settings.json"), cfg).unwrap();
    let run = |args: &[&str]| {
        let result = seal(&h, args);
        assert_eq!(result.code, 0, "{}", result.stderr);
        result.json()
    };
    let created = run(&[
        "add", "--title", "집중", "--in", "1h", "--tone", "code102", "--json",
    ]);
    let n = &created["notify"];
    assert_eq!(n["tone"], "code102");
    assert_eq!(n["sound"], false);
    assert_eq!(n["volume"], "low");
    assert_eq!(n["effectiveScreen"], "red");
    assert_eq!(n["methods"], serde_json::json!(["app_popup"]));
    assert_eq!(run(&["show", "t1", "--json"])["notify"], *n);
    assert_eq!(
        run(&["notify", "t1", "--tone", "siren", "--json"])["notify"],
        *n
    );
    let updated = run(&[
        "notify", "t1", "--screen", "popup", "--sound", "true", "--volume", "high", "--json",
    ]);
    assert_eq!(updated["notify"]["tone"], "code102");
    assert_eq!(updated["notify"]["effectiveScreen"], "popup");
    assert_eq!(updated["notify"]["volume"], "high");
    assert_eq!(updated["notify"]["sound"], true);
    assert_eq!(updated["nextDue"], created["nextDue"]);
    for args in [
        &["notify", "t1"][..],
        &["notify", "t1", "--reset", "--sound", "false"],
        &["notify", "t1", "--screen", "red", "--methods", "banner"],
        &["notify", "t1", "--tone", "invalid"],
        &["notify", "t2", "--reset"],
        &[
            "add",
            "--title",
            "bad",
            "--in",
            "1h",
            "--methods",
            "app_popup",
            "--screen",
            "red",
        ],
    ] {
        assert_eq!(seal(&h, args).code, 1, "{args:?}");
    }
    assert_eq!(run(&["list", "--json"]), serde_json::json!([updated]));
    let custom = run(&["notify", "t1", "--methods", "edge_glow,app_popup", "--json"]);
    assert_eq!(custom["notify"]["effectiveScreen"], "channels");
    assert_eq!(
        custom["notify"]["methods"],
        serde_json::json!(["edge_glow", "app_popup"])
    );
    let reset = run(&["notify", "t1", "--reset", "--json"]);
    assert_eq!(reset["notify"]["tone"], "ding");
    assert_eq!(reset["notify"]["effectiveScreen"], "popup");
    assert_eq!(reset["notify"]["custom"], false);
    assert_eq!(
        std::fs::read_to_string(h.path().join("settings.json")).unwrap(),
        cfg
    );
}

#[test]
fn alert_control_message_is_optional_and_separate_from_style() {
    let h = tempfile::tempdir().unwrap();
    let message = "휴식 5분 · 물 마시기";
    let created = seal(
        &h,
        &[
            "add",
            "--title",
            "집중",
            "--every",
            "30m",
            "--message",
            message,
            "--json",
        ],
    )
    .json();
    assert_eq!(created["message"], message);
    assert_eq!(created["notify"]["custom"], false);
    assert!(seal(&h, &["show", "t1"]).stdout.contains(message));
    let max = "가".repeat(200);
    let updated = seal(
        &h,
        &[
            "notify",
            "t1",
            "--message",
            &max,
            "--tone",
            "code102",
            "--json",
        ],
    )
    .json();
    assert_eq!(updated["message"], max);
    for bad in ["제어\n문자".to_string(), "가".repeat(201)] {
        assert_eq!(seal(&h, &["notify", "t1", "--message", &bad]).code, 1);
    }
    assert_eq!(seal(&h, &["show", "t1", "--json"]).json(), updated);
    let reset = seal(&h, &["notify", "t1", "--reset", "--json"]).json();
    assert_eq!(reset["message"], max);
    assert_eq!(reset["notify"]["custom"], false);
    let cleared = seal(&h, &["notify", "t1", "--message", "", "--json"]).json();
    assert!(cleared["message"].is_null());
    assert_eq!(cleared["nextDue"], created["nextDue"]);
}

#[test]
fn alert_control_keeps_command_approval_and_schedule() {
    let h = tempfile::tempdir().unwrap();
    add(
        &h,
        &[
            "--title",
            "approval fixture",
            "--every",
            "1h",
            "--cmd",
            ECHO,
        ],
    );
    approve(&h, "t1");
    let before = seal(&h, &["show", "t1", "--json"]).json();
    let after = seal(
        &h,
        &[
            "notify",
            "t1",
            "--message",
            "표시할 내용",
            "--tone",
            "ding",
            "--json",
        ],
    )
    .json();
    assert_eq!(after["approved"], true);
    for field in ["phase", "command", "approvedAt", "schedule", "nextDue"] {
        assert_eq!(before[field], after[field], "{field}");
    }
}
