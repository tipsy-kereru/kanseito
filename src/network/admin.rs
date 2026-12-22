//! 서버 관리 CLI(`kanseito server <명령>`)와 서버 PC 전용 로컬 관리 채널(계획 §5).
//! 인가·DB·프로필 정책은 `serve`에 넘기는 handler가 맡는다. 여기는 인자 해석·형식 검사·전송·출력만 한다.
//!
//! 출력: `--json`이면 성공·오류 모두 stdout에 envelope 한 줄, 아니면 성공 data를 보기 좋게, 오류는 stderr.
//! `events watch --jsonl`은 이벤트마다 한 줄. 진단은 stderr만.
//! 종료 코드: 0 수락 · 1 입력 오류 · 2 상태/권한 거부 · 3 내부/연결 오류. 세부 분기는 `code`.

mod args;
mod wire;

use serde_json::{Map, Value, json};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

pub use wire::{Handler, issue, revoke, serve};

const SCHEMA: u64 = 1;
/// `events watch`의 재조회 간격.
const WATCH_POLL: Duration = Duration::from_secs(2);

/// 코드 → (종료 코드, kind, 재시도 가능, 고정 문구). 서버 문구는 밖으로 내보내지 않는다.
const CODES: &[(&str, i32, &str, bool, &str)] = &[
    ("INVALID_INPUT", 1, "input", false, "입력 오류"),
    (
        "TOO_LARGE",
        1,
        "input",
        false,
        "요청 또는 응답이 크기 상한을 넘음",
    ),
    (
        "NO_CREDENTIAL",
        2,
        "auth",
        false,
        "이 프로필의 자격이 없음(서버 GUI에서 발급)",
    ),
    (
        "UNAUTHENTICATED",
        2,
        "auth",
        false,
        "서버 신원 또는 프로필 자격을 확인하지 못함",
    ),
    ("FORBIDDEN", 2, "denied", false, "프로필 권한 밖의 요청"),
    ("RATE_LIMITED", 2, "limit", true, "요청 빈도 상한 초과"),
    (
        "STALE_VERSION",
        2,
        "state",
        false,
        "버전이 바뀜(최신 상태를 다시 조회)",
    ),
    (
        "NOT_PENDING",
        2,
        "state",
        false,
        "이미 표시되었거나 종료된 회차",
    ),
    (
        "ALERT_UNSUPPORTED",
        2,
        "state",
        false,
        "기기 앱이 서버가 정한 알림 강도를 지원하지 않음(기기 앱 업데이트 필요)",
    ),
    ("NOT_FOUND", 2, "state", false, "대상을 찾을 수 없음"),
    ("CONFLICT", 2, "state", false, "같은 요청 ID에 다른 입력"),
    (
        "SLOT_CONFLICT",
        2,
        "state",
        false,
        "같은 시각에 다른 회차가 있음",
    ),
    ("STORAGE_ERROR", 3, "internal", false, "서버 저장소 오류"),
    ("REJECTED", 2, "state", false, "서버가 요청을 거부함"),
    (
        "SERVER_UNAVAILABLE",
        3,
        "unavailable",
        true,
        "서버 관리 채널에 연결할 수 없음",
    ),
    ("TIMEOUT", 3, "unavailable", true, "서버 응답 시간 초과"),
    (
        "PROTOCOL",
        3,
        "internal",
        false,
        "관리 채널 응답이 올바르지 않음",
    ),
    (
        "CREDENTIAL_UNREADABLE",
        3,
        "internal",
        false,
        "프로필 자격을 열 수 없음",
    ),
    (
        "KEY_UNAVAILABLE",
        3,
        "unavailable",
        false,
        "OS 키 저장소에서 봉인 키를 읽지 못함(macOS에서는 서버와 같은 kanseito 실행 파일을 쓰거나 키체인 접근에서 kanseito.network 항목을 1회 허용)",
    ),
    ("INTERNAL", 3, "internal", false, "서버 내부 오류"),
];

/// `kanseito server`의 인자(`args`, 프로그램 이름 제외)를 처리한다(도움말 포함). 반환값이 프로세스
/// 종료 코드다. `server_mode`가 아니면 인자 검사까지만 하고 관리 채널·DB를 건드리지 않은 채
/// `SERVER_UNAVAILABLE`로 끝난다(`--help`·`--version`과 입력 오류는 모드와 무관).
pub fn cli(home: &Path, args: Vec<OsString>, server_mode: bool) -> i32 {
    let argv: Vec<_> = std::iter::once(OsString::from("kanseito server"))
        .chain(args)
        .collect();
    let json = argv.iter().skip(1).any(|a| a == "--json");
    let parsed = match <args::Cli as clap::Parser>::try_parse_from(&argv) {
        Ok(c) => c,
        Err(e) if !e.use_stderr() => {
            let _ = e.print();
            return 0;
        }
        Err(e) => return input(json, None, e.render().to_string().trim()),
    };
    let json = parsed.json;
    let plan = match (parsed.input.as_deref(), parsed.cmd) {
        (Some("-"), None) => stdin_request().map(args::Plan::Call),
        (Some(_), None) => Err("--input은 '-'(표준 입력)만 지원함".into()),
        (Some(_), Some(_)) => Err("--input과 명령을 함께 쓸 수 없음".into()),
        (None, Some(cmd)) => args::build(cmd),
        (None, None) => Err("명령이 필요함(--help 참고)".into()),
    };
    let plan = match plan {
        Ok(p) => p,
        Err(e) => return input(json, None, &e),
    };
    let profile = match parsed.profile {
        Some(p) if wire::valid_profile(&p) => p,
        Some(p) => return input(json, None, &format!("프로필 이름 형식 오류: {p:?}")),
        None => return input(json, None, "--profile이 필요함"),
    };
    if !server_mode {
        let rid = match &plan {
            args::Plan::Call(req) => req.get("requestId").cloned(),
            args::Plan::Watch(_) => None,
        };
        return failure(json, rid, "SERVER_UNAVAILABLE", Some(NOT_SERVER_MODE), "");
    }
    match plan {
        args::Plan::Watch(req) => watch(home, &profile, req),
        args::Plan::Call(req) => {
            let rid = req.get("requestId").cloned();
            match wire::call(home, &profile, &Value::Object(req)) {
                Ok(data) => success(json, rid, data),
                Err(f) => failure(json, rid, f.code, None, &f.diag),
            }
        }
    }
}

/// 요청 `op`이 상태를 바꾸는지. 모르는 op면 `None`.
pub fn writes(op: &str) -> Option<bool> {
    args::writes(op)
}

/// `kanseito server`와 같은 검사·모드 게이트·관리 채널로 요청 한 건을 보낸다(MCP용).
/// 실패는 CLI `--json`의 `error`와 같은 객체다.
pub fn request(
    home: &Path,
    profile: &str,
    req: Map<String, Value>,
    server_mode: bool,
) -> Result<Value, Value> {
    if !wire::valid_profile(profile) {
        let msg = format!("프로필 이름 형식 오류: {profile:?}");
        return Err(error("INVALID_INPUT", Some(&msg)));
    }
    args::check(&req).map_err(|e| error("INVALID_INPUT", Some(&e)))?;
    if !server_mode {
        return Err(error("SERVER_UNAVAILABLE", Some(NOT_SERVER_MODE)));
    }
    wire::call(home, profile, &Value::Object(req)).map_err(|f| {
        if !f.diag.is_empty() {
            eprintln!("{}", f.diag);
        }
        error(f.code, None)
    })
}

/// `--input -`: 엄격한 JSON 객체 한 개(크기 상한 포함). 형식은 `args::check`가 본다.
fn stdin_request() -> Result<Map<String, Value>, String> {
    let mut buf = Vec::new();
    std::io::stdin()
        .take(wire::MAX_REQUEST as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("표준 입력 읽기 실패: {e}"))?;
    if buf.len() > wire::MAX_REQUEST {
        return Err(format!("요청이 {}바이트를 넘음", wire::MAX_REQUEST));
    }
    let v: Value = serde_json::from_slice(&buf).map_err(|e| format!("JSON 오류: {e}"))?;
    let Value::Object(m) = v else {
        return Err("요청은 JSON 객체여야 함".into());
    };
    args::check(&m)?;
    Ok(m)
}

fn describe(code: &str) -> (i32, &'static str, bool, &'static str) {
    CODES
        .iter()
        .find(|c| c.0 == code)
        .map(|c| (c.1, c.2, c.3, c.4))
        .unwrap_or((2, "state", false, "서버가 요청을 거부함"))
}

fn error(code: &str, msg: Option<&str>) -> Value {
    let (_, kind, retryable, fixed) = describe(code);
    json!({"kind": kind, "code": code, "retryable": retryable, "message": msg.unwrap_or(fixed)})
}

fn out(line: &str) -> bool {
    let mut o = std::io::stdout().lock();
    writeln!(o, "{line}").and_then(|()| o.flush()).is_ok()
}

fn success(json: bool, rid: Option<Value>, data: Value) -> i32 {
    let line = if json {
        let mut e = json!({"schemaVersion": SCHEMA, "ok": true, "data": data});
        if let Some(r) = rid {
            e["requestId"] = r;
        }
        e.to_string()
    } else {
        serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string())
    };
    if out(&line) { 0 } else { 3 }
}

fn input(json: bool, rid: Option<Value>, msg: &str) -> i32 {
    failure(json, rid, "INVALID_INPUT", Some(msg), "")
}

/// 저장된 작동 모드가 server가 아니어서 거부할 때의 `SERVER_UNAVAILABLE` 메시지. 서버 모드에서 채널에
/// 닿지 못한 진짜 연결 실패(고정 문구)와 봇이 stdout JSON만 보고도 구분할 수 있게 한다.
const NOT_SERVER_MODE: &str = "이 앱의 작동 모드가 server가 아님(설정에서 server 모드로 전환)";

/// `msg`는 로컬에서 만든 설명(사용자 자신의 입력 오류, 모드 거부)일 때만 고정 문구를 대신한다.
fn failure(json: bool, rid: Option<Value>, code: &str, msg: Option<&str>, diag: &str) -> i32 {
    let (exit, .., fixed) = describe(code);
    if json {
        let mut e = json!({"schemaVersion": SCHEMA, "ok": false, "error": error(code, msg)});
        if let Some(r) = rid {
            e["requestId"] = r;
        }
        if !out(&e.to_string()) {
            return 3;
        }
    } else {
        eprintln!("오류 [{code}] {}", msg.unwrap_or(fixed));
    }
    if !diag.is_empty() {
        eprintln!("{diag}");
    }
    exit
}

/// `events.list`를 커서를 넘기며 반복 조회한다. 오류(자격 폐기 포함)면 stderr에 쓰고 종료 코드로 끝난다.
fn watch(home: &Path, profile: &str, mut req: Map<String, Value>) -> i32 {
    loop {
        let data = match wire::call(home, profile, &Value::Object(req.clone())) {
            Ok(d) => d,
            Err(f) => return failure(false, None, f.code, None, &f.diag),
        };
        let (Some(events), Some(cursor)) = (
            data.get("events").and_then(Value::as_array),
            data.get("cursor").and_then(Value::as_u64),
        ) else {
            return failure(false, None, "PROTOCOL", None, "events·cursor 없음");
        };
        for e in events {
            let Value::Object(e) = e else {
                return failure(false, None, "PROTOCOL", None, "이벤트가 객체가 아님");
            };
            let mut e = e.clone();
            e.insert("schemaVersion".into(), SCHEMA.into());
            // 소비자가 파이프를 닫으면 정상 종료.
            if !out(&Value::Object(e).to_string()) {
                return 0;
            }
        }
        req.insert("after".into(), cursor.into());
        std::thread::sleep(WATCH_POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_maps_to_documented_exit() {
        for (code, exit, ..) in CODES {
            assert_eq!(describe(code).0, *exit);
            assert_eq!(wire::code(code), *code, "코드 형식");
        }
        assert_eq!(
            describe("FORBIDDEN"),
            (2, "denied", false, "프로필 권한 밖의 요청")
        );
        assert!(describe("RATE_LIMITED").2);
        assert_eq!(describe("SERVER_UNAVAILABLE").0, 3);
        assert_eq!(describe("KEY_UNAVAILABLE").0, 3);
        assert_eq!(describe("KEY_UNAVAILABLE").1, "unavailable");
        assert!(!describe("KEY_UNAVAILABLE").2);
        assert!(describe("KEY_UNAVAILABLE").3.contains("kanseito.network"));
        assert_eq!(describe("BRAND_NEW").0, 2);
    }
}
