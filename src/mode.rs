//! 앱의 작동 모드(`local` / `client` / `server`)와 모드 전환 규칙(NET-02, 결정 D1~D3).
//!
//! 원천은 Lean 모델 `formal/Kanseito/Mode.lean`의 `modeStep`이고, `apply`는 그것과 1:1이다
//! (`tests/conformance.rs`가 `formal/fixtures/mode.json`의 모든 전이를 대조한다). 앱의 모드 전환 UI·저장
//! 경로는 규칙을 다시 구현하지 않고 이 함수만 거친다.
//!
//! 규칙(D3):
//! - 같은 모드로 전환은 상태 전체가 그대로인 no-op(서버 중지 확인 포함). 다른 모드로 전환이 성공하면
//!   서버 중지 확인은 초기화된다.
//! - `local`에서는 항상 나갈 수 있다. `client`에서는 미결 관리 의무(`pending`)가 0일 때만 나간다.
//!   `server`에서는 `AckServerStop`(오프라인 영향 안내 확인)을 받은 뒤에만 나간다.
//! - `Abandon`(관리 관계 파기·미확인)이 미결 의무를 없애는 유일한 우회로이며 `abandoned`에 표시가 남는다.
//!   정상 확인으로 집계하지 않고, 모드는 바꾸지 않는다.
//! - 거부된 요청은 상태를 바꾸지 않는다(`apply`는 `Err`만 돌려주고 입력 상태는 불변).
//! - `pending`에는 상한이 없다(fixture의 상한 2는 탐색용일 뿐이다).
//!
//! 실제 미결 의무 수는 `network::client::mode_state`가 클라이언트 캐시에서 읽는다. 파일 끝의 `startup`·`current`·
//! `verdict`·`switch`·`host_server`는 앱이 이 규칙을 쓰는 유일한 경로다.

use crate::network::{Server, client};
use crate::settings;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// 네트워크 없음(기존 단독 동작). 첫 실행 기본값.
    #[default]
    Local,
    /// 서버가 관리하는 PC: 개인 타이머 + 서버 관리 예약.
    Client,
    /// 개인 타이머 + 서버 런타임 + 관제창.
    Server,
}

impl Mode {
    /// 이 모드가 켜는 런타임 `(서버, 클라이언트)`. 둘이 동시에 켜지는 모드는 없다(Lean I3).
    pub fn runs(self) -> (bool, bool) {
        (self == Mode::Server, self == Mode::Client)
    }
}

/// Lean `ModeState`. `Default`는 첫 실행(`local`, 미결 없음).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub mode: Mode,
    /// 미결 관리 의무: 표시됨·미확인 회차 + 서버에 전달 못 한 확인 이벤트.
    pub pending: usize,
    /// 비상 폐기된 의무가 있었다는 표시. 규칙은 이 값을 읽지 않는다.
    pub abandoned: bool,
    /// 서버 중지(오프라인 영향 안내)를 사용자가 확인했는지.
    pub server_stop_ack: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Event {
    /// 사용자가 설정에서 모드를 적용.
    Switch(Mode),
    /// 관리 회차가 표시됨(`client`만).
    Arrive,
    /// 표시된 회차 하나를 확인하고 그 확인이 서버에 전달됨(`client`만).
    Confirm,
    /// 서버 중지의 오프라인 영향을 확인(`server`만).
    AckServerStop,
    /// 비상 폐기(`client`만).
    Abandon,
}

/// 거부 사유. 코드는 fixture와 같다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reject {
    PendingObligations,
    ServerStopUnconfirmed,
    NotClient,
    NotServer,
    NothingPending,
}

/// Lean `modeStep`. `Ok`가 새 상태이고, `Err`이면 호출자는 상태를 그대로 둔다.
pub fn apply(s: &State, e: Event) -> Result<State, Reject> {
    let client = s.mode == Mode::Client;
    match e {
        Event::Switch(t) if t == s.mode => Ok(*s),
        Event::Switch(_) if client && s.pending != 0 => Err(Reject::PendingObligations),
        Event::Switch(_) if s.mode == Mode::Server && !s.server_stop_ack => {
            Err(Reject::ServerStopUnconfirmed)
        }
        Event::Switch(t) => Ok(State {
            mode: t,
            server_stop_ack: false,
            ..*s
        }),
        Event::Arrive | Event::Confirm | Event::Abandon if !client => Err(Reject::NotClient),
        Event::Arrive => Ok(State {
            pending: s.pending + 1,
            ..*s
        }),
        Event::Confirm | Event::Abandon if s.pending == 0 => Err(Reject::NothingPending),
        Event::Confirm => Ok(State {
            pending: s.pending - 1,
            ..*s
        }),
        Event::Abandon => Ok(State {
            pending: 0,
            abandoned: true,
            ..*s
        }),
        Event::AckServerStop if s.mode != Mode::Server => Err(Reject::NotServer),
        Event::AckServerStop => Ok(State {
            server_stop_ack: true,
            ..*s
        }),
    }
}

// ───── 앱 쪽 진입점(디스크를 읽고 쓴다) ─────
//
// GUI는 규칙을 다시 구현하지 않고 아래 함수만 거친다. 어느 것도 `local`에서 네트워크 파일을 만들지 않는다.

/// 시작할 때 알려야 하는 일.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// 저장된 모드는 `client`가 아니지만 미결 관리 의무가 남아 이번 시작은 `client`로 돈다(I2).
    ForcedClient { pending: usize },
    /// 설정에 모드가 없고 클라이언트·서버 데이터가 모두 있어 `local`로 시작했다(D1).
    Ambiguous,
    /// 미결 의무를 읽지 못했다(`managed.sqlite` 손상 등). 저장된 모드로 시작한다.
    ObligationsUnreadable(String),
}

/// 이번 시작의 작동 모드 결정.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startup {
    /// 설정에 저장된(또는 D1로 추론한) 모드.
    pub configured: Mode,
    /// 이번 프로세스가 실제로 켜는 모드. 이 모드의 런타임만 켠다.
    pub active: Mode,
    pub notice: Option<Notice>,
}

/// 시작 모드 결정(모드 재조정). 저장된 모드가 `client`가 아니어도 미결 관리 의무가 남아 있으면 이번 시작은
/// `client`로 돈다 — 설정은 그대로이며 의무를 정리(전달 완료 또는 `forget`)하면 다음 시작부터 저장된 모드를
/// 따른다. 아무것도 쓰지 않는다.
pub fn startup(home: &Path) -> Startup {
    let loaded = settings::load(home);
    let (configured, warning) = settings::effective_mode(home, &loaded);
    let mut out = Startup {
        configured,
        active: configured,
        notice: warning.map(|_| Notice::Ambiguous),
    };
    if configured != Mode::Client {
        match transition_state(home, configured) {
            Ok(s) if s.mode != configured => {
                out.active = s.mode;
                out.notice = Some(Notice::ForcedClient { pending: s.pending });
            }
            Ok(_) => {}
            Err(e) => out.notice = Some(Notice::ObligationsUnreadable(e)),
        }
    }
    out
}

// 시작·설정·저장이 같은 의무 판독으로 역할을 정한다. 저장된 역할이 미결 의무를 가리지 않게 한다.
fn transition_state(home: &Path, configured: Mode) -> Result<State, String> {
    let mut state = client::mode_state(home, configured, false)?;
    if state.pending > 0 {
        state.mode = Mode::Client;
    }
    Ok(state)
}

/// 설정 화면용 (저장·추론된 모드, 미결 의무를 반영한 전환 상태).
pub fn snapshot(home: &Path, loaded: &settings::Loaded) -> Result<(Mode, State), String> {
    let (configured, _) = settings::effective_mode(home, loaded);
    Ok((configured, transition_state(home, configured)?))
}

/// 지금 디스크 상태에서의 전환 역할(서버 중지 확인은 아직 없음).
pub fn current(home: &Path) -> Result<State, String> {
    snapshot(home, &settings::load(home)).map(|(_, state)| state)
}

/// 화면이 모드 카드마다 보여 줄 판정. 규칙은 `apply`가 정하고 여기서는 분류만 한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 현재 전환 역할과 같은 모드(적용해도 아무것도 바뀌지 않는다).
    Current,
    /// 적용할 수 있다.
    Allowed,
    /// 서버 이탈: 오프라인 영향을 확인받은 뒤에만 적용할 수 있다.
    ConfirmServerStop,
    /// 거부. 미결 의무 수는 `State::pending`.
    Rejected(Reject),
}

pub fn verdict(s: &State, target: Mode) -> Verdict {
    match apply(s, Event::Switch(target)) {
        Ok(_) if target == s.mode => Verdict::Current,
        Ok(_) => Verdict::Allowed,
        Err(Reject::ServerStopUnconfirmed) => Verdict::ConfirmServerStop,
        Err(r) => Verdict::Rejected(r),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SwitchError {
    /// 규칙이 거부함(미결 의무 수 포함). 파일은 바뀌지 않았다.
    Rejected(Reject, usize),
    /// 상태를 읽거나 설정을 저장하지 못함.
    Storage(String),
}

impl std::fmt::Display for SwitchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SwitchError::Rejected(r, n) => write!(f, "{r:?} (pending {n})"),
            SwitchError::Storage(e) => f.write_str(e),
        }
    }
}

/// 설정에 작동 모드를 저장한다(적용은 다음 시작). 서버에서 나가는 경우 `server_stop_ack`는 호출자가 오프라인
/// 영향을 사용자에게 알리고 받은 확인이다. 거부·같은 역할(강제 client 포함)은 파일을 쓰지 않는다.
pub fn switch(home: &Path, target: Mode, server_stop_ack: bool) -> Result<Mode, SwitchError> {
    let loaded = settings::load(home);
    let (_, mut state) = snapshot(home, &loaded).map_err(SwitchError::Storage)?;
    if server_stop_ack && state.mode == Mode::Server {
        state = apply(&state, Event::AckServerStop)
            .map_err(|r| SwitchError::Rejected(r, state.pending))?;
    }
    let next = apply(&state, Event::Switch(target))
        .map_err(|r| SwitchError::Rejected(r, state.pending))?;
    if next.mode != state.mode {
        let mut s = loaded.settings;
        s.mode = Some(next.mode);
        settings::save(home, &s).map_err(|e| SwitchError::Storage(e.to_string()))?;
    }
    Ok(next.mode)
}

/// `server` 모드의 런타임: 서버를 열고(잠금·DB) 관리 채널과 수신을 시작한다. 반환한 서버는 프로세스가 끝날
/// 때까지 들고 있어야 한다(놓으면 잠금이 풀린다). `Err`이면 서버가 없다(예: `SERVER_ALREADY_RUNNING`).
/// 시작만 실패하면 서버는 열려 있고 사유를 `start_error`로 돌려준다.
pub struct Hosted {
    pub server: Arc<Server>,
    pub start_error: Option<String>,
}

pub fn host_server(home: &Path) -> Result<Hosted, String> {
    let server = Server::open(&home.join("server"))?;
    let start_error = server.start().err();
    Ok(Hosted {
        server,
        start_error,
    })
}
