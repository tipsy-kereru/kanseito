//! 이번 프로세스가 켠 작동 모드와 그 런타임(NET-02, 결정 D2·D4).
//!
//! 시작할 때 `mode::startup`이 정한 모드의 런타임만 켠다(`Mode::runs()`: 서버·클라이언트가 한 프로세스에 함께 뜨지
//! 않는다). `local`은 네트워크 파일을 만들지 않는다. 서버·클라이언트에는 중지 경로가 없어 모드를 바꿔도 다음 시작에
//! 적용된다(화면은 켜진 모드와 저장된 모드를 모두 보여 준다).

use super::console;
use gpui::{App, AppContext, Global, Task};
use kanseito::mode::{self, Mode, Startup, SwitchError};
use kanseito::network::Server;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Runtime {
    pub startup: Startup,
    home: PathBuf,
    /// 관제창과 설정창이 같은 settings.json을 동시에 저장하지 않도록 한다.
    pub switching: bool,
    /// `server` 모드의 서버. 프로세스가 끝날 때까지 여기서 들고 있어야 서버 잠금이 유지된다.
    server: Option<Arc<Server>>,
    /// 서버를 열지 못했거나(`SERVER_ALREADY_RUNNING` 등) 수신을 시작하지 못한 사유.
    pub start_error: Option<String>,
}

impl Global for Runtime {}

impl Runtime {
    /// 모드를 정하고 그 모드의 런타임만 시작한다. 실패해도 다른 역할로 대신 뜨지 않는다.
    pub fn start(home: &Path) -> Self {
        let startup = mode::startup(home);
        let (server_on, _client_on) = startup.active.runs();
        let (server, start_error) = if server_on {
            match mode::host_server(home) {
                Ok(h) => (Some(h.server), h.start_error),
                Err(e) => (None, Some(e)),
            }
        } else {
            (None, None)
        };
        Self {
            startup,
            home: home.to_path_buf(),
            switching: false,
            server,
            start_error,
        }
    }

    /// 관리 채널도 서버를 소유하므로 앱 종료 때 Drop에만 의존할 수 없다.
    pub fn stop_discovery(&self) {
        if let Some(server) = &self.server
            && server
                .operator(serde_json::json!({"op":"mdns", "enabled":false}))
                .is_err()
        {
            eprintln!("kanseito: failed to stop LAN discovery");
        }
    }

    /// 관제창을 열 수 있는지.
    pub fn has_server(&self) -> bool {
        self.server.is_some()
    }

    /// 지금 켜져 있는 모드.
    pub fn active(&self) -> Mode {
        self.startup.active
    }
}

/// 창이 닫혀도 저장과 잠금 해제는 앱에서 끝낸다. 화면별 후속 처리는 살아 있는 창에만 반영한다.
pub fn switch_mode(
    target: Mode,
    server_stop_ack: bool,
    cx: &mut App,
) -> Option<Task<Result<Mode, SwitchError>>> {
    let rt = cx.global::<Runtime>();
    if rt.switching {
        return None;
    }
    let home = rt.home.clone();
    cx.global_mut::<Runtime>().switching = true;
    cx.refresh_windows();
    let job = cx.background_spawn(async move { mode::switch(&home, target, server_stop_ack) });
    Some(cx.spawn(async move |cx| {
        let result = job.await;
        cx.update(|cx| {
            cx.global_mut::<Runtime>().switching = false;
            cx.refresh_windows();
        });
        result
    }))
}

/// 서버 관제창을 열거나 이미 있으면 앞으로 가져온다. `server` 모드가 아니거나 서버를 열지 못했으면 아무것도 하지 않는다.
pub fn open_console(cx: &mut App) {
    let rt = cx.global::<Runtime>();
    let Some(server) = rt.server.clone() else {
        return;
    };
    let error = rt.start_error.clone();
    console::open(cx, Arc::new(move |body| server.operator(body)), error);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanseito::settings::{self, Settings};

    fn home_with(mode: Mode) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings {
            mode: Some(mode),
            ..Default::default()
        };
        settings::save(dir.path(), &s).unwrap();
        dir
    }

    #[test]
    fn only_the_active_modes_runtime_starts() {
        let local = home_with(Mode::Local);
        let rt = Runtime::start(local.path());
        assert!(rt.server.is_none() && rt.start_error.is_none());
        assert_eq!(rt.active(), Mode::Local);
        assert!(!local.path().join("server").exists());
        assert!(!local.path().join("managed.sqlite").exists());

        // client 런타임(`Client::open`)은 창 쪽 관리 허브가 연다. 여기서는 서버도 클라이언트 파일도 만들지 않는다.
        let client = home_with(Mode::Client);
        let rt = Runtime::start(client.path());
        assert!(rt.server.is_none());
        assert_eq!(rt.active(), Mode::Client);
        assert!(!client.path().join("server").exists());
        assert!(!client.path().join("managed.sqlite").exists());

        let server = home_with(Mode::Server);
        let rt = Runtime::start(server.path());
        assert!(rt.server.is_some() && rt.start_error.is_none());
        assert!(server.path().join("server").join("server.sqlite").is_file());
        assert!(!server.path().join("managed.sqlite").exists());
    }

    #[test]
    fn a_server_that_cannot_open_is_reported_and_never_replaced_by_another_role() {
        let home = home_with(Mode::Server);
        let first = Runtime::start(home.path());
        assert!(first.server.is_some());
        let second = Runtime::start(home.path());
        assert!(second.server.is_none());
        assert_eq!(second.active(), Mode::Server);
        assert_eq!(
            second.start_error.as_deref(),
            Some("SERVER_ALREADY_RUNNING")
        );
        assert_eq!(second.active().runs(), (true, false));
    }
}
