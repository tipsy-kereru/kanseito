//! Lean 모델이 생성한 `formal/fixtures/traces.json`(schema 2)을 재생해 Rust `transition`·`valid`·
//! `normalize`가 Lean `step`·`State.valid`·`State.normalize`와 같은지 확인한다(계획 결정 13).
//! fixture의 해시 n(자연수 라벨)은 단사 함수 `h{n}`으로 바꿔 쓴다(`formal/README.md`).
//! 또 `formal/fixtures/mode.json`(모드 전환, NET-02)을 `mode::apply`에 대조한다.

use seal_timer::mode::{self, Event as ModeEvent, Mode, Reject, State as ModeState};
use seal_timer::model::{Event, TimerState, transition};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Fixture {
    schema: u32,
    alphabet: Vec<Event>,
    inits: Vec<Init>,
    #[serde(rename = "loadChecks")]
    load_checks: Vec<LoadCheck>,
    scenarios: Vec<Trace>,
    traces: Vec<Trace>,
}

#[derive(Deserialize)]
struct Init {
    command: Option<seal_timer::model::Hash>,
    state: TimerState,
}

#[derive(Deserialize)]
struct LoadCheck {
    state: TimerState,
    valid: bool,
    normalized: TimerState,
}

#[derive(Deserialize)]
struct Trace {
    name: Option<String>,
    init: TimerState,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    event: Event,
    expect: TimerState,
}

/// 해시 자리(`command`·`approved` 값, `approve`·`editCommand` 인자)의 숫자 n을 `"h{n}"`으로.
fn relabel(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                let hash_slot = matches!(
                    k.as_str(),
                    "command" | "approved" | "approve" | "editCommand"
                );
                match x {
                    Value::Number(n) if hash_slot => *x = Value::String(format!("h{n}")),
                    _ => relabel(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(relabel),
        _ => {}
    }
}

fn fixture() -> Fixture {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/formal/fixtures/traces.json");
    let bytes = std::fs::read(path).expect("formal/fixtures/traces.json");
    let mut v: Value = serde_json::from_slice(&bytes).expect("fixture JSON");
    relabel(&mut v);
    serde_json::from_value(v).expect("fixture가 Rust 타입과 맞지 않음(이름·표현 대응표 확인)")
}

/// 반환: 확인한 단계 수. `reachable`이면 모든 기대 상태가 `valid`여야 한다(도달 가능 상태 = `Inv`).
/// 시나리오 `i1-tampered-store-fire-refused`는 일부러 변조된 init에서 출발하므로 제외한다.
fn replay(t: &Trace, label: &str, reachable: bool) -> usize {
    let mut s = t.init.clone();
    for (i, step) in t.steps.iter().enumerate() {
        s = transition(&s, &step.event);
        assert_eq!(
            s, step.expect,
            "{label} 단계 {i} 이벤트 {:?}: Rust와 Lean이 다름",
            step.event
        );
        assert!(
            !reachable || s.valid(),
            "{label} 단계 {i}: 기대 상태가 valid가 아님"
        );
    }
    t.steps.len()
}

#[test]
fn conformance_lean_fixture() {
    let f = fixture();
    assert_eq!(f.schema, 2, "fixture schema");
    assert_eq!(f.alphabet.len(), 13, "이벤트 알파벳(N12: reuse 추가)");
    assert!(
        f.alphabet.contains(&Event::Reuse),
        "알파벳에 reuse가 있어야 재사용 전이를 전수 대조한다"
    );

    for i in &f.inits {
        assert_eq!(TimerState::new(i.command.clone()), i.state, "inits");
    }
    for (i, c) in f.load_checks.iter().enumerate() {
        assert_eq!(c.state.valid(), c.valid, "loadChecks[{i}] valid");
        assert_eq!(
            c.state.normalize(),
            c.normalized,
            "loadChecks[{i}] normalize"
        );
    }
    // N12 재사용 시나리오(F23)가 fixture에 있어야 한다(이름으로 확인해 빠지면 실패).
    for name in [
        "reuse-notify-only",
        "reuse-command-needs-reapproval",
        "reuse-refused-unless-active",
        "reuse-keeps-orphan-run",
    ] {
        assert!(
            f.scenarios.iter().any(|s| s.name.as_deref() == Some(name)),
            "시나리오 {name} 없음"
        );
    }
    let mut steps = 0;
    for s in &f.scenarios {
        steps += replay(s, s.name.as_deref().unwrap_or("이름 없는 시나리오"), false);
    }
    for (i, t) in f.traces.iter().enumerate() {
        steps += replay(t, &format!("traces[{i}]"), true);
    }
    // 덮음 근거(README): 모든 도달 가능 상태 × 알파벳 = trace 수. 0개 재생으로 통과하지 않게 한다.
    assert!(!f.traces.is_empty() && f.traces.len().is_multiple_of(f.alphabet.len()));
    assert!(!f.scenarios.is_empty() && !f.load_checks.is_empty());
    println!(
        "conformance: inits {} · loadChecks {} · scenarios {} · traces {} · steps {}",
        f.inits.len(),
        f.load_checks.len(),
        f.scenarios.len(),
        f.traces.len(),
        steps
    );
}

#[derive(Deserialize)]
struct ModeFixture {
    schema: u32,
    cap: usize,
    modes: Vec<Mode>,
    runs: Vec<ModeRuns>,
    alphabet: Vec<ModeEvent>,
    rejects: Vec<Reject>,
    init: ModeState,
    states: Vec<ModeState>,
    transitions: Vec<ModeTransition>,
}

#[derive(Deserialize)]
struct ModeRuns {
    mode: Mode,
    server: bool,
    client: bool,
}

#[derive(Deserialize)]
#[serde(tag = "result", rename_all = "camelCase")]
enum ModeResult {
    Ok {
        next: ModeState,
        #[serde(rename = "beyondCap")]
        beyond_cap: bool,
    },
    Rejected {
        reject: Reject,
    },
}

#[derive(Deserialize)]
struct ModeTransition {
    state: ModeState,
    event: ModeEvent,
    #[serde(flatten)]
    result: ModeResult,
}

/// `formal/fixtures/mode.json`(schema 1): 모든 도달 가능 (상태, 이벤트)의 결과와 모드별 런타임 집합을
/// Rust `mode::apply`·`Mode::runs`와 대조한다. 거부된 요청은 입력 상태를 바꾸지 않아야 한다.
#[test]
fn conformance_mode_fixture() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/formal/fixtures/mode.json");
    let f: ModeFixture = serde_json::from_slice(&std::fs::read(path).expect("mode.json"))
        .expect("mode.json이 Rust 타입과 맞지 않음");
    assert_eq!(f.schema, 1, "fixture schema");
    assert_eq!(f.alphabet.len(), 7, "이벤트 알파벳");
    assert_eq!(f.states.len(), 12, "상태 수(pending <= {})", f.cap);
    assert_eq!(f.transitions.len(), f.states.len() * f.alphabet.len());
    assert_eq!(f.init, ModeState::default(), "첫 실행 상태");
    assert_eq!(f.modes, [Mode::Local, Mode::Client, Mode::Server]);
    assert_eq!(
        f.rejects,
        [
            Reject::PendingObligations,
            Reject::ServerStopUnconfirmed,
            Reject::NotClient,
            Reject::NotServer,
            Reject::NothingPending
        ]
    );
    for r in &f.runs {
        assert_eq!(r.mode.runs(), (r.server, r.client), "runs {:?}", r.mode);
    }
    assert_eq!(f.runs.len(), f.modes.len());
    assert!(
        f.runs.iter().all(|r| !(r.server && r.client)),
        "서버와 클라이언트 런타임이 동시에 켜지면 안 됨"
    );

    let (mut ok, mut rejected, mut beyond) = (0, 0, 0);
    // fixture의 순서도 계약이다: states 순서 × alphabet 순서.
    let order = f
        .states
        .iter()
        .flat_map(|s| f.alphabet.iter().map(move |e| (s, e)));
    for ((s, e), t) in order.zip(&f.transitions) {
        assert_eq!((&t.state, &t.event), (s, e), "transitions 순서");
        let got = mode::apply(&t.state, t.event);
        match (&t.result, got) {
            (ModeResult::Ok { next, beyond_cap }, Ok(n)) => {
                assert_eq!(&n, next, "{:?} + {:?}", t.state, t.event);
                assert_eq!(*beyond_cap, next.pending > f.cap);
                ok += 1;
                beyond += usize::from(*beyond_cap);
            }
            (ModeResult::Rejected { reject }, Err(r)) => {
                assert_eq!(&r, reject, "{:?} + {:?}", t.state, t.event);
                rejected += 1;
            }
            (want, got) => panic!(
                "{:?} + {:?}: fixture는 {}, Rust는 {got:?}",
                t.state,
                t.event,
                if matches!(want, ModeResult::Ok { .. }) {
                    "ok"
                } else {
                    "rejected"
                }
            ),
        }
    }
    // pending = 2 + arrive 는 상한을 넘어서도 정상 전이여야 한다(규칙에 상한 없음).
    assert_eq!(beyond, 2, "beyondCap 항목");
    assert!(ok > 0 && rejected > 0, "ok와 rejected가 모두 있어야 함");
    println!(
        "conformance(mode): states 12 · transitions {} · ok {ok} · rejected {rejected} · beyondCap {beyond}",
        f.transitions.len()
    );
}
