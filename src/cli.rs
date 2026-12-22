//! `kanseito <서브커맨드>`. 저장소를 직접(store 락) 다루고 앱 IPC는 거치지 않는다(결정 7 수정).
//! 승인(approve) 수단은 일부러 없다(결정 3): 명령 타이머는 GUI에서만 승인된다.
//!
//! exit code: 0 성공 · 1 사용자 입력 오류 · 2 상태 때문에 거부 · 3 내부 오류.

use crate::mode::Mode;
use crate::settings::{
    self, AlertScreen, AlertStyle, AlertTone, KindNotify, NotifyMethod, NotifyOverride, Settings,
    Volume,
};
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use jiff::civil::Time;
use jiff::{Timestamp, Zoned};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::Path;

use crate::model::{Event, Outcome, PauseReason, Phase};
use crate::runner::{self, FireResult};
use crate::schedule::{Schedule, next_due, rearm};
use crate::store::{CommandSpec, HistoryEntry, Kind, MAX_TIMEOUT_SECS, Store, Timer};

/// CLI가 받는 기간 상한(1년). 코어의 상한(100년)보다 엄격하다.
const MAX_CLI_SECS: u64 = 365 * 86_400;
const MAX_TITLE_CHARS: usize = 200;
/// `cmd /C`의 명령줄 한계(8191)보다 작게.
const MAX_CMD_CHARS: usize = 8000;

#[derive(Parser)]
#[command(name = "kanseito", version, about = "타이머·알람 + 발화 시 명령 실행")]
pub struct Cli {
    /// 창 없이 상주로 시작(앱 실행일 때만).
    #[arg(long)]
    pub hidden: bool,
    /// 시작하자마자 토스트 한 번(N3 스파이크).
    #[arg(long, hide = true)]
    pub toast: bool,
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// 타이머 추가. 명령이 있으면 GUI 승인 전까지 실행되지 않는다(승인 대기).
    Add(AddArgs),
    /// 타이머의 알림만 변경하거나 종류별 기본값으로 복원.
    Notify {
        id: String,
        #[command(flatten)]
        notify: AlertArgs,
        /// 메시지는 유지하고 알림 방식만 종류 기본값으로 복원.
        #[arg(long)]
        reset: bool,
        #[arg(long)]
        json: bool,
    },
    /// 타이머 목록.
    List {
        #[arg(long)]
        json: bool,
    },
    /// 앱 상태: 버전, 실행 여부, 작동 모드, 서버 연결.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// 클라이언트가 서버에서 받은 알람(읽기 전용). 확인은 앱의 알림창에서만 한다.
    Managed {
        #[arg(long)]
        json: bool,
    },
    /// 타이머 하나의 상세.
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// 타이머 삭제.
    Rm { id: String },
    /// 일시정지.
    Pause { id: String },
    /// 일시정지 해제(즉시 실행하지 않고 다음 회차부터).
    Resume { id: String },
    /// 지금 실행(앱 없이도 동작). 승인 대기·일시정지 타이머는 거부된다.
    Fire { id: String },
    /// 실행 이력.
    Runs {
        id: String,
        #[arg(long)]
        json: bool,
        /// 최근 N개(오래된 것부터 출력).
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// stdio MCP 서버(하네스가 spawn). 승인·명령 편집 도구는 없다.
    Mcp,
    /// 서버 관리 CLI(`kanseito server --help`). 작동 모드가 server인 앱의 관리 채널로만 동작한다.
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Server {
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "ARGS"
        )]
        args: Vec<OsString>,
    },
    /// 로그인 자동 시작 등록(Windows: HKCU Run, macOS: LaunchAgent). 사용자가 직접 실행할 때만 바뀐다.
    Autostart {
        #[command(subcommand)]
        cmd: AutostartCmd,
    },
    /// 테스트용 GIF를 테마 폴더에 생성(N3 스파이크).
    #[command(hide = true)]
    GenGif,
}

#[derive(Subcommand)]
pub enum AutostartCmd {
    /// 로그인 시 `--hidden`으로 실행하도록 등록(현재 exe 경로, 이미 있으면 덮어씀).
    On,
    /// 등록 제거(없으면 변경 없이 성공).
    Off,
    /// 등록 여부·등록된 명령·현재 exe와 일치 여부.
    Status {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args, Default)]
#[command(group(ArgGroup::new("when").required(true).args(["in_", "every", "at"])))]
pub struct AddArgs {
    #[arg(long)]
    pub title: String,
    /// 한 번만: 지금부터 이 시간 뒤(예: 30s, 5m, 1h30m).
    #[arg(long = "in")]
    pub in_: Option<String>,
    /// 반복: 이 간격마다.
    #[arg(long)]
    pub every: Option<String>,
    /// 알람: 로컬 시각 HH:MM.
    #[arg(long)]
    pub at: Option<String>,
    /// `--at`의 요일(mon,tue,...). 없으면 다음 그 시각에 한 번.
    #[arg(long)]
    pub days: Option<String>,
    /// 발화 시 실행할 명령. GUI 승인이 필요하다.
    #[arg(long)]
    pub cmd: Option<String>,
    #[arg(long)]
    pub cwd: Option<String>,
    /// 명령 타임아웃(기본 = 주기, 최대 10분).
    #[arg(long)]
    pub timeout: Option<String>,
    #[command(flatten)]
    pub notify: AlertArgs,
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Default, PartialEq, Deserialize, schemars::JsonSchema)]
pub struct AlertArgs {
    /// 경보에 표시할 메시지 (한 줄, 최대 200자). 빈 문자열로 삭제.
    #[arg(long)]
    pub message: Option<String>,
    /// 알림음. ding은 띵, standard는 기본음, code102는 최대 경보 사이렌. 화면을 생략하면 자동으로 연결.
    #[arg(long, value_enum)]
    pub tone: Option<AlertTone>,
    /// 앱 알림음 크기.
    #[arg(long, value_enum)]
    pub volume: Option<Volume>,
    /// 화면. red는 닫을 때까지, popup은 한 번만.
    #[arg(long, value_enum)]
    pub screen: Option<AlertScreen>,
    /// 앱 알림음 사용 여부. false면 화면만 표시.
    #[arg(long)]
    pub sound: Option<bool>,
    /// 직접 선택할 표시 방식. CLI에서는 쉼표로 구분.
    #[arg(long, value_enum, value_delimiter = ',')]
    pub methods: Option<Vec<NotifyMethod>>,
}

impl AlertArgs {
    fn apply(&self, current: &mut NotifyOverride, base: &KindNotify) -> Res {
        if let Some(message) = &self.message {
            current.set_message(message).map_err(input)?;
        }
        let mut style = current.resolve(base).alert;
        if self.methods.is_some() && self.screen.is_some_and(|s| s != AlertScreen::Channels) {
            return Err(input(
                "methods는 화면을 생략하거나 channels일 때만 지정할 수 있습니다",
            ));
        }
        if let Some(sound) = self.sound {
            current.sound = Some(sound);
        }
        if let Some(tone) = self.tone {
            style.tone = tone;
            style.screen = AlertScreen::Auto;
        }
        if let Some(screen) = self.screen {
            style.screen = screen;
        }
        if let Some(volume) = self.volume {
            style.volume = volume;
        }
        if let Some(methods) = &self.methods {
            style.screen = AlertScreen::Channels;
            current.methods = Some(methods.iter().copied().collect());
        }
        if self.tone.is_some()
            || self.screen.is_some()
            || self.volume.is_some()
            || self.methods.is_some()
        {
            current.alert = Some(style);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum CliError {
    /// exit 1
    Input(String),
    /// exit 2
    State(String),
    /// exit 3
    Internal(String),
}

impl CliError {
    pub fn code(&self) -> i32 {
        match self {
            CliError::Input(_) => 1,
            CliError::State(_) => 2,
            CliError::Internal(_) => 3,
        }
    }

    fn message(&self) -> &str {
        let (CliError::Input(m) | CliError::State(m) | CliError::Internal(m)) = self;
        m
    }
}

impl From<crate::autostart::Error> for CliError {
    fn from(e: crate::autostart::Error) -> Self {
        use crate::autostart::Error as E;
        match e {
            E::Input(m) => CliError::Input(m),
            E::Refused(m) => CliError::State(m),
            E::Failed(m) => CliError::Internal(m),
        }
    }
}

impl From<crate::store::Error> for CliError {
    fn from(e: crate::store::Error) -> Self {
        CliError::Internal(e.to_string())
    }
}

pub type Res<T = ()> = Result<T, CliError>;

fn input(m: impl Into<String>) -> CliError {
    CliError::Input(m.into())
}

/// 서브커맨드 실행. 반환값이 프로세스 exit code다.
pub fn run(cmd: Cmd) -> i32 {
    // 서버 관리 CLI는 저장소를 열지 않는다(모드가 server가 아니면 아무것도 만들지 않는다).
    let cmd = match cmd {
        Cmd::Server { args } => return server(args),
        other => other,
    };
    match dispatch(cmd) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{}", e.message());
            e.code()
        }
    }
}

/// `kanseito server <인자…>`: 서버 관리 CLI(`network::admin`)에 위임한다. 출력·종료 코드는 그쪽 계약이고,
/// 적용 모드(`settings::effective_mode`)가 server일 때만 관리 채널에 연결한다.
fn server(args: Vec<OsString>) -> i32 {
    let home = match crate::home() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{e}");
            return 3;
        }
    };
    crate::network::admin::cli(&home.join("server"), args, server_mode(&home))
}

/// 서버 관리 요청을 보내도 되는 작동 모드인가(CLI·MCP 공용).
pub fn server_mode(home: &Path) -> bool {
    settings::effective_mode(home, &settings::load(home)).0 == Mode::Server
}

fn dispatch(cmd: Cmd) -> Res {
    // 자동 시작은 저장소를 열지 않는다(데이터 폴더와 무관).
    let cmd = match cmd {
        Cmd::Autostart { cmd } => return autostart(cmd),
        Cmd::Status { json } => {
            let s = svc_status(&crate::home().map_err(input)?)?;
            if json {
                return print_json(&s);
            }
            print_status(&s);
            return Ok(());
        }
        Cmd::Managed { json } => {
            let m = svc_managed(&crate::home().map_err(input)?)?;
            if json {
                return print_json(&m);
            }
            match &m {
                None => println!("연결된 서버 없음"),
                Some(m) if m.alarms.is_empty() => println!("서버에서 받은 알람 없음"),
                Some(m) => print_managed(m),
            }
            return Ok(());
        }
        other => other,
    };
    if let Cmd::Mcp = cmd {
        std::process::exit(crate::mcp::run());
    }
    if let Cmd::GenGif = cmd {
        let out = crate::home()
            .map(|h| h.join("theme").join("running.gif"))
            .map_err(input)?;
        crate::gif::write_test_gif(&out).map_err(|e| CliError::Internal(e.to_string()))?;
        println!("{}", out.display());
        return Ok(());
    }
    let store = Store::open(crate::home().map_err(input)?)?;
    let now = Zoned::now();
    let cfg = settings::load(store.dir()).settings;
    match cmd {
        Cmd::Add(a) => {
            let (id, t) = svc_add(&store, &a, &now, &cfg)?;
            if a.json {
                print_json(&view(&id, &t, &now, &cfg))?;
            } else {
                println!("추가됨: {id} \"{}\" ({})", t.title, describe(&t.schedule));
                if t.state.phase == Phase::Pending {
                    println!("승인 대기: GUI에서 명령을 확인하고 승인해야 실행됩니다.");
                }
            }
            ensure_app();
        }
        Cmd::Notify {
            id,
            notify,
            reset,
            json,
        } => {
            let t = svc_notify(&store, &id, &notify, reset, &now, &cfg)?;
            if json {
                print_json(&view(&id, &t, &now, &cfg))?;
            } else {
                println!("{}", line(&id, &t, &now, &cfg));
            }
            ensure_app();
        }
        Cmd::List { json } => {
            let timers = svc_list(&store, &now)?;
            if json {
                let v: Vec<_> = timers
                    .iter()
                    .map(|(id, t)| view(id, t, &now, &cfg))
                    .collect();
                print_json(&v)?;
            } else {
                // 앱의 클라이언트 목록처럼 서버에서 받은 알람을 먼저 보인다. JSON은 개인 타이머만 담는다.
                let managed = svc_managed(store.dir())
                    .unwrap_or_else(|e| {
                        eprintln!("서버에서 받은 알람을 읽지 못함: {}", e.message());
                        None
                    })
                    .filter(|m| !m.alarms.is_empty());
                if let Some(m) = &managed {
                    print_managed(m);
                }
                if timers.is_empty() && managed.is_none() {
                    println!("타이머 없음");
                }
                for (id, t) in &timers {
                    println!("{}", line(id, t, &now, &cfg));
                }
            }
        }
        Cmd::Show { id, json } => {
            let t = find(&store, &id)?;
            if json {
                print_json(&view(&id, &t, &now, &cfg))?;
            } else {
                print_detail(&id, &t, &now, &cfg);
            }
        }
        Cmd::Rm { id } => {
            svc_remove(&store, &id, &now)?;
            println!("삭제됨: {id}");
            ensure_app();
        }
        Cmd::Pause { id } => {
            svc_pause(&store, &id, &now)?;
            println!("일시정지: {id}");
            ensure_app();
        }
        Cmd::Resume { id } => {
            svc_resume(&store, &id, &now)?;
            println!("재개: {id}");
            ensure_app();
        }
        Cmd::Fire { id } => match svc_fire(&store, &id)? {
            Fired::Ran(e) => {
                println!("실행함: {id}");
                print_entry(&e);
            }
            Fired::Notified => println!("알림 전용 타이머를 발화했습니다(이력에 기록됨)."),
        },
        Cmd::Runs { id, json, limit } => {
            let tail = svc_runs(&store, &id, limit)?;
            if json {
                print_json(&tail)?;
            } else if tail.is_empty() {
                println!("이력 없음");
            } else {
                for e in &tail {
                    print_entry(e);
                }
            }
        }
        Cmd::Mcp
        | Cmd::GenGif
        | Cmd::Autostart { .. }
        | Cmd::Server { .. }
        | Cmd::Status { .. }
        | Cmd::Managed { .. } => {
            unreachable!("위에서 처리")
        }
    }
    Ok(())
}

fn autostart(cmd: AutostartCmd) -> Res {
    let exe = std::env::current_exe().map_err(|e| CliError::Internal(e.to_string()))?;
    match cmd {
        AutostartCmd::On => {
            let arg = crate::autostart::exe_arg(&exe)?;
            if let Some(w) = crate::autostart::location_warning(&arg, &std::env::temp_dir()) {
                eprintln!("경고: {w}");
            }
            crate::autostart::on(&exe)?;
            println!("자동 시작 등록: {}", crate::autostart::command_for(&arg));
            if std::env::var_os("KANSEITO_HOME").is_some() {
                let home = if cfg!(windows) {
                    r"%USERPROFILE%\.kanseito"
                } else {
                    "~/.kanseito"
                };
                eprintln!(
                    "경고: KANSEITO_HOME은 등록에 포함되지 않습니다. 로그인 시 실행은 기본 데이터 폴더({home})를 씁니다."
                );
            }
        }
        AutostartCmd::Off => {
            if crate::autostart::off()? {
                println!("자동 시작 해제");
            } else {
                println!("등록 없음(변경 없음)");
            }
        }
        AutostartCmd::Status { json } => {
            let s = crate::autostart::status(&exe)?;
            if json {
                print_json(&s)?;
            } else {
                match &s.command {
                    None => println!("자동 시작: 미등록"),
                    Some(c) => println!("자동 시작: 등록됨 ({c})"),
                }
                if s.registered && !s.matches_current {
                    println!(
                        "주의: 등록된 값이 지금 실행 파일과 다르거나 kanseito 값이 아닙니다. `autostart on`은 kanseito 값만 바꿉니다."
                    );
                }
            }
        }
    }
    Ok(())
}

// ───── 공용 동작(CLI·MCP가 같이 쓴다: 입력 검증·상태 거부·exit 의미는 여기서만 정한다) ─────

/// 서버에서 받은 알람 한 건. 제목과 메시지는 서버가 보낸 글이다.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedAlarm {
    pub id: String,
    pub assignment_id: String,
    pub title: String,
    pub message: String,
    pub at: Timestamp,
    /// 확인 방식: `normal` · `pin` · `server`.
    pub ack: crate::network::Ack,
    /// `unconfirmed`(울렸고 아직 확인하지 않음) · `scheduled`.
    pub state: &'static str,
}

/// 서버 연결과 받은 알람. 앱이 저장한 캐시이며 `online`은 마지막 동기화가 1분 안이고 오류가 없다는 뜻이다.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Managed {
    pub device: String,
    pub device_name: String,
    pub server: String,
    pub online: bool,
    pub last_sync: Option<Timestamp>,
    pub error: Option<String>,
    pub alarms: Vec<ManagedAlarm>,
}

/// 앱과 작동 모드 상태.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub version: &'static str,
    pub app_running: bool,
    /// 저장된 작동 모드.
    pub mode: Mode,
    /// 앱을 시작하면 켜지는 모드. 확인하지 않은 서버 알람이 남아 있으면 저장된 모드와 달리 `client`다.
    pub start_mode: Mode,
    /// 연결된 서버가 없거나 읽지 못했으면 `null`.
    pub managed: Option<ManagedSummary>,
    /// 서버에서 받은 알람을 읽지 못한 이유(`managed.sqlite` 손상 등).
    pub managed_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedSummary {
    pub server: String,
    pub online: bool,
    pub last_sync: Option<Timestamp>,
    pub error: Option<String>,
    pub unconfirmed: usize,
    pub scheduled: usize,
}

/// 서버에서 받은 알람. 읽기만 한다. 연결된 서버가 없으면 `None`.
pub fn svc_managed(home: &Path) -> Res<Option<Managed>> {
    let cached = crate::network::client::cached(home).map_err(CliError::Internal)?;
    Ok(cached.map(|s| {
        let row = |x: crate::network::Slot, state| ManagedAlarm {
            id: x.id,
            assignment_id: x.assignment_id,
            title: x.title,
            message: x.message,
            at: x.at,
            ack: x.ack,
            state,
        };
        let pending = s.pending.into_iter().map(|a| row(a.slot, "unconfirmed"));
        let next = s.next.into_iter().map(|x| row(x, "scheduled"));
        Managed {
            device: s.device,
            device_name: s.name,
            server: s.source.split("   /").next().unwrap_or_default().into(),
            online: s.online,
            last_sync: s.last,
            error: s.error,
            alarms: pending.chain(next).collect(),
        }
    }))
}

pub fn svc_status(home: &Path) -> Res<AppStatus> {
    let start = crate::mode::startup(home);
    // 읽지 못해도 나머지 상태는 보인다(앱 시작의 `ObligationsUnreadable`과 같다).
    let (managed, managed_error) = match svc_managed(home) {
        Ok(m) => (m, None),
        Err(e) => (None, Some(e.message().to_string())),
    };
    Ok(AppStatus {
        version: env!("CARGO_PKG_VERSION"),
        // 소켓 이름을 구할 때 폴더를 만들므로 없는 폴더는 묻지 않는다.
        app_running: home.is_dir() && crate::instance::connect_at(home).is_ok(),
        mode: start.configured,
        start_mode: start.active,
        managed_error,
        managed: managed.map(|m| {
            let unconfirmed = m.alarms.iter().filter(|a| a.state == "unconfirmed").count();
            ManagedSummary {
                scheduled: m.alarms.len() - unconfirmed,
                unconfirmed,
                server: m.server,
                online: m.online,
                last_sync: m.last_sync,
                error: m.error,
            }
        }),
    })
}

fn mode_ko(m: Mode) -> &'static str {
    match m {
        Mode::Local => "로컬",
        Mode::Client => "클라이언트",
        Mode::Server => "서버",
    }
}

fn print_status(s: &AppStatus) {
    println!("kanseito {}", s.version);
    println!(
        "앱       {}",
        if s.app_running {
            "실행 중"
        } else {
            "꺼짐"
        }
    );
    println!("모드     {}", mode_ko(s.mode));
    if s.start_mode != s.mode {
        println!(
            "         다음 시작은 {} 모드(확인하지 않은 서버 알람이 있음)",
            mode_ko(s.start_mode)
        );
    }
    if let Some(m) = &s.managed {
        println!(
            "서버     {}  {}  미확인 {} · 예정 {}",
            m.server,
            if m.online {
                "연결됨"
            } else {
                "연결 안 됨"
            },
            m.unconfirmed,
            m.scheduled
        );
        if let Some(e) = &m.error {
            println!("         오류 {e}");
        }
    }
    if let Some(e) = &s.managed_error {
        println!("서버     받은 알람을 읽지 못함: {e}");
    }
}

fn print_managed(m: &Managed) {
    let now = Zoned::now();
    println!(
        "서버에서 받은 알람 ({}{})",
        m.server,
        if m.online { "" } else { ", 연결 안 됨" }
    );
    for a in &m.alarms {
        let state = if a.state == "unconfirmed" {
            "미확인"
        } else {
            "예정"
        };
        println!(
            "  {state}  {}  \"{}\"  {}",
            local(a.at, &now),
            a.title,
            a.message
        );
    }
}

/// `svc_fire` 성공 결과.
pub enum Fired {
    Ran(HistoryEntry),
    Notified,
}

pub fn svc_add(store: &Store, a: &AddArgs, now: &Zoned, cfg: &Settings) -> Res<(String, Timer)> {
    let (title, schedule, spec) = a.build()?;
    let mut notify = NotifyOverride::default();
    a.notify
        .apply(&mut notify, cfg.notify.for_schedule(&schedule))?;
    let id = store.add_with_notify(&title, schedule, spec, notify, now.timestamp())?;
    let t = find(store, &id)?;
    Ok((id, t))
}

/// 알림만 같은 락 안에서 부분 수정한다. 명령·승인·일정은 그대로 둔다.
pub fn svc_notify(
    store: &Store,
    id: &str,
    args: &AlertArgs,
    reset: bool,
    now: &Zoned,
    cfg: &Settings,
) -> Res<Timer> {
    if reset != (*args == AlertArgs::default()) {
        return Err(input("알림 옵션을 지정하거나 reset만 사용하세요"));
    }
    let lock = store.lock()?;
    let mut timers = lock.load(now.timestamp())?;
    let t = timers
        .get_mut(id)
        .ok_or_else(|| input(format!("타이머 없음: {id}")))?;
    if reset {
        t.notify = NotifyOverride {
            message: t.notify.message.take(),
            ..NotifyOverride::default()
        };
    } else {
        args.apply(&mut t.notify, cfg.notify.for_schedule(&t.schedule))?;
    }
    let saved = t.clone();
    lock.save(&timers)?;
    Ok(saved)
}

pub fn svc_list(store: &Store, now: &Zoned) -> Res<crate::store::Timers> {
    Ok(store.list(now.timestamp())?)
}

pub fn svc_show(store: &Store, id: &str) -> Res<Timer> {
    find(store, id)
}

/// 존재 확인과 삭제를 store 락 한 구간(`Store::remove`의 found)으로 처리한다.
pub fn svc_remove(store: &Store, id: &str, now: &Zoned) -> Res {
    if store.remove(id, now.timestamp())? {
        Ok(())
    } else {
        Err(input(format!("타이머 없음: {id}")))
    }
}

/// 일시정지. 조회·상태 검사·전이·저장이 store 락 한 구간이다(동시 pause 중 하나는 상태 거부).
pub fn svc_pause(store: &Store, id: &str, now: &Zoned) -> Res<Timer> {
    let ts = now.timestamp();
    let l = store.lock()?;
    let mut timers = l.load(ts)?;
    let t = timers
        .get_mut(id)
        .ok_or_else(|| input(format!("타이머 없음: {id}")))?;
    if !matches!(
        t.state.phase,
        Phase::Active | Phase::Running | Phase::Retrying(_)
    ) {
        return Err(CliError::State(format!(
            "{id}는 {} 상태라 일시정지할 수 없음",
            phase_ko(&t.state.phase)
        )));
    }
    t.apply(&Event::Pause, ts);
    let t = t.clone();
    l.save(&timers)?;
    Ok(t)
}

/// 재개(즉시 실행 없음). `Store::resume`과 같은 전이(재무장·놓친 회차 이력)를 락 한 구간에서 한다.
/// store.rs는 변경하지 않으므로 그 로직을 여기서 같은 공개 API로 되풀이한다.
pub fn svc_resume(store: &Store, id: &str, now: &Zoned) -> Res<Timer> {
    let ts = now.timestamp();
    let l = store.lock()?;
    let mut timers = l.load(ts)?;
    let t = timers
        .get_mut(id)
        .ok_or_else(|| input(format!("타이머 없음: {id}")))?;
    if !matches!(t.state.phase, Phase::Paused(_)) {
        return Err(CliError::State(format!(
            "{id}는 {} 상태라 재개할 수 없음(일시정지 상태만 재개)",
            phase_ko(&t.state.phase)
        )));
    }
    t.apply(&Event::Resume, ts);
    if t.state.phase == Phase::Active
        && let Some(slot) = rearm(t, now)
    {
        let mut e = HistoryEntry::new(id, Kind::Missed, ts);
        e.note = Some(format!("대기 중 지나간 회차 {slot}: 실행 없이 완료"));
        l.append(&e)?;
    }
    let t = t.clone();
    l.save(&timers)?;
    Ok(t)
}

/// 지금 실행. 명령 타이머는 최대 타임아웃(600초)까지 돌려주지 않는다.
/// 로컬 PIN 타이머는 상태 거부(exit 2): 확인창 없이 회차를 소비하지 않는다.
pub fn svc_fire(store: &Store, id: &str) -> Res<Fired> {
    find(store, id)?;
    if crate::local_pin::guarded(store, id)? {
        return Err(CliError::State(crate::local_pin::ERR_FIRE.into()));
    }
    match runner::fire(store, id)? {
        FireResult::Ran(e) => Ok(Fired::Ran(e)),
        FireResult::Notified => Ok(Fired::Notified),
        FireResult::Overlap { .. } => Err(CliError::State(
            "이전 실행이 아직 진행 중이라 이번 회차를 건너뜀".into(),
        )),
        FireResult::SkippedRetrying => Err(CliError::State(
            "재시도 대기 중이라 이번 회차를 건너뜀".into(),
        )),
        FireResult::NoOp(Phase::Pending) => Err(CliError::State(
            "GUI에서 승인 필요: 명령은 GUI에서 확인·승인하기 전에는 실행되지 않습니다".into(),
        )),
        FireResult::NoOp(Phase::Paused(_)) => Err(CliError::State(
            "일시정지 상태라 실행하지 않음(resume 필요)".into(),
        )),
        FireResult::NoOp(p) => Err(CliError::State(format!(
            "{} 상태라 실행하지 않음",
            phase_ko(&p)
        ))),
    }
}

/// 최근 `limit`개(오래된 것부터).
pub fn svc_runs(store: &Store, id: &str, limit: usize) -> Res<Vec<HistoryEntry>> {
    find(store, id)?;
    let mut all: Vec<HistoryEntry> = store
        .history()?
        .into_iter()
        .filter(|e| e.timer == id)
        .collect();
    all.drain(..all.len().saturating_sub(limit));
    Ok(all)
}

/// `--json` 출력과 같은 스키마의 타이머 한 개.
pub fn view_json(
    id: &str,
    t: &Timer,
    now: &Zoned,
    cfg: &Settings,
) -> Result<serde_json::Value, CliError> {
    serde_json::to_value(view(id, t, now, cfg)).map_err(|e| CliError::Internal(e.to_string()))
}

pub fn find(store: &Store, id: &str) -> Res<Timer> {
    store
        .get(id, Timestamp::now())?
        .ok_or_else(|| input(format!("타이머 없음: {id}")))
}

/// 쓰기 명령 뒤 앱이 안 떠 있으면 `--hidden`으로 분리 실행한다. 실패해도 명령 결과는 그대로(경고만).
/// `KANSEITO_NO_LAUNCH`가 설정되어 있으면 하지 않는다(테스트·E2E).
pub fn ensure_app() {
    if std::env::var_os("KANSEITO_NO_LAUNCH").is_some() || crate::instance::is_running() {
        return;
    }
    if let Err(e) = spawn_hidden() {
        eprintln!("경고: 앱을 숨김 상태로 실행하지 못함: {e}");
    }
}

/// 숨김 앱의 cwd: 데이터 폴더, 없으면 exe 폴더.
pub fn hidden_spawn_dir() -> Option<std::path::PathBuf> {
    hidden_spawn_dir_for(crate::home().ok())
}

pub fn hidden_spawn_dir_for(data: Option<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    data.filter(|p| p.is_dir())
        .or_else(|| std::env::current_exe().ok()?.parent().map(Into::into))
}

fn spawn_hidden() -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut c = Command::new(std::env::current_exe()?);
    // 자식이 호출자의 cwd를 쥐고 있으면 Windows에서 그 폴더를 지우거나 옮길 수 없다.
    if let Some(d) = hidden_spawn_dir() {
        c.current_dir(d);
    }
    c.arg("--hidden")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW: 이 CLI가 끝나거나 콘솔이 닫혀도 앱은 남는다.
        c.creation_flags(0x0000_0200 | 0x0800_0000);
        no_inherit_std_handles();
    }
    c.spawn().map(|_| ())
}

// ───── 입력 검증 ─────

impl AddArgs {
    pub fn build(&self) -> Res<(String, Schedule, Option<CommandSpec>)> {
        let title = self.title.trim().to_string();
        if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
            return Err(input(format!("제목은 1..={MAX_TITLE_CHARS}자")));
        }
        if title.chars().any(char::is_control) {
            return Err(input("제목에 제어 문자를 쓸 수 없음"));
        }
        if self.days.is_some() && self.at.is_none() {
            return Err(input("--days는 --at과 함께만"));
        }
        if self.cmd.is_none() && (self.cwd.is_some() || self.timeout.is_some()) {
            return Err(input("--cwd·--timeout은 --cmd와 함께만"));
        }
        let (schedule, period) = match (&self.in_, &self.every, &self.at) {
            (Some(d), None, None) => {
                let s = parse_duration(d).map_err(|e| input(format!("--in: {e}")))?;
                // 한 번만 도는 카운트다운의 대기 시간은 명령 실행 시간과 무관하다: 알람처럼 최대치.
                (Schedule::Countdown { secs: s }, u64::from(MAX_TIMEOUT_SECS))
            }
            (None, Some(d), None) => {
                let s = parse_duration(d).map_err(|e| input(format!("--every: {e}")))?;
                (Schedule::Interval { secs: s }, s)
            }
            (None, None, Some(t)) => {
                let time = parse_at(t).map_err(|e| input(format!("--at: {e}")))?;
                let days = match &self.days {
                    Some(d) => parse_days(d).map_err(|e| input(format!("--days: {e}")))?,
                    None => Vec::new(),
                };
                (Schedule::Alarm { time, days }, u64::from(MAX_TIMEOUT_SECS))
            }
            _ => return Err(input("--in, --every, --at 중 하나만")),
        };
        let spec = match &self.cmd {
            None => None,
            Some(c) => {
                if c.trim().is_empty() || c.chars().count() > MAX_CMD_CHARS {
                    return Err(input(format!("명령은 1..={MAX_CMD_CHARS}자")));
                }
                let timeout = match &self.timeout {
                    Some(t) => parse_duration(t).map_err(|e| input(format!("--timeout: {e}")))?,
                    None => period.min(MAX_TIMEOUT_SECS.into()),
                };
                if !(1..=u64::from(MAX_TIMEOUT_SECS)).contains(&timeout) {
                    return Err(input(format!("--timeout은 1..={MAX_TIMEOUT_SECS}초")));
                }
                let cwd = self
                    .cwd
                    .as_deref()
                    .map(normalize_cwd)
                    .transpose()
                    .map_err(|e| input(format!("--cwd: {e}")))?;
                Some(CommandSpec {
                    command: c.clone(),
                    cwd,
                    timeout_secs: timeout as u32,
                })
            }
        };
        Ok((title, schedule, spec))
    }
}

/// `30s`, `5m`, `1h30m`, `2d`. 0·음수·단위 없음·1년 초과는 오류.
pub fn parse_duration(s: &str) -> Result<u64, String> {
    let (mut total, mut num, mut units) = (0u64, String::new(), 0);
    for c in s.trim().chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let mult = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            _ => return Err(format!("기간 형식 오류: {s:?} (예: 30s, 5m, 1h30m)")),
        };
        let n: u64 = num
            .parse()
            .map_err(|_| format!("기간 형식 오류: {s:?} (예: 30s, 5m, 1h30m)"))?;
        total = n
            .checked_mul(mult)
            .and_then(|v| total.checked_add(v))
            .ok_or("기간이 너무 큼")?;
        num.clear();
        units += 1;
    }
    if units == 0 || !num.is_empty() {
        return Err(format!(
            "기간 형식 오류: {s:?} (단위 필요, 예: 30s, 5m, 1h30m)"
        ));
    }
    if total == 0 {
        return Err("기간은 0보다 커야 함".into());
    }
    if total > MAX_CLI_SECS {
        return Err("기간은 최대 365일".into());
    }
    Ok(total)
}

/// `HH:MM`(24시간).
pub fn parse_at(s: &str) -> Result<Time, String> {
    let bad = || format!("시각 형식 오류: {s:?} (HH:MM)");
    let (h, m) = s.trim().split_once(':').ok_or_else(bad)?;
    let (h, m): (i8, i8) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    Time::new(h, m, 0, 0).map_err(|_| bad())
}

/// `mon,tue,...` → ISO 요일(1=월..7=일), 중복 제거·정렬.
pub fn parse_days(s: &str) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    for d in s.split(',') {
        let n = match d.trim().to_ascii_lowercase().as_str() {
            "mon" => 1,
            "tue" => 2,
            "wed" => 3,
            "thu" => 4,
            "fri" => 5,
            "sat" => 6,
            "sun" => 7,
            other => {
                return Err(format!(
                    "알 수 없는 요일: {other:?} (mon,tue,wed,thu,fri,sat,sun)"
                ));
            }
        };
        v.push(n);
    }
    v.sort_unstable();
    v.dedup();
    Ok(v)
}

/// 존재하는 디렉터리의 절대 경로. Windows의 `\\?\` 접두어는 `cmd`가 못 쓰는 경우가 있어 벗긴다.
pub fn normalize_cwd(s: &str) -> Result<String, String> {
    let p = std::fs::canonicalize(s).map_err(|e| format!("경로를 찾을 수 없음: {s:?} ({e})"))?;
    if !p.is_dir() {
        return Err(format!("디렉터리가 아님: {s:?}"));
    }
    let p = p.to_str().ok_or("UTF-8이 아닌 경로")?;
    Ok(match p.strip_prefix(r"\\?\") {
        Some(r) if !r.starts_with("UNC\\") => r.to_string(),
        _ => p.to_string(),
    })
}

// ───── 출력 ─────

fn print_json(v: &impl Serialize) -> Res {
    println!(
        "{}",
        serde_json::to_string_pretty(v).map_err(|e| CliError::Internal(e.to_string()))?
    );
    Ok(())
}

/// `--json` 출력 스키마(`tests/cli.rs`가 필드를 고정한다).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TimerView<'a> {
    id: &'a str,
    title: &'a str,
    schedule: &'a Schedule,
    /// pending | active | running | retrying | paused
    phase: &'static str,
    /// paused일 때만: user | failed
    pause_reason: Option<PauseReason>,
    /// retrying일 때만: n번째 재시도 대기.
    retry: Option<u32>,
    command: Option<&'a CommandSpec>,
    approved: bool,
    approved_at: Option<Timestamp>,
    /// 다음 회차(승인 대기·일시정지·완료된 단발은 null).
    next_due: Option<Timestamp>,
    last_outcome: Option<Outcome>,
    created_at: Timestamp,
    message: Option<&'a str>,
    notify: AlertView,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AlertView {
    #[serde(flatten)]
    style: AlertStyle,
    sound: bool,
    effective_screen: AlertScreen,
    methods: settings::Methods,
    custom: bool,
}

fn view<'a>(id: &'a str, t: &'a Timer, now: &Zoned, cfg: &Settings) -> TimerView<'a> {
    let notify = cfg.notify_for(t);
    let live = !matches!(t.state.phase, Phase::Pending | Phase::Paused(_));
    TimerView {
        id,
        title: &t.title,
        schedule: &t.schedule,
        phase: match t.state.phase {
            Phase::Pending => "pending",
            Phase::Active => "active",
            Phase::Running => "running",
            Phase::Retrying(_) => "retrying",
            Phase::Paused(_) => "paused",
        },
        pause_reason: match t.state.phase {
            Phase::Paused(r) => Some(r),
            _ => None,
        },
        retry: match t.state.phase {
            Phase::Retrying(n) => Some(n),
            _ => None,
        },
        command: t.command.as_ref(),
        approved: t.state.approved.is_some(),
        approved_at: t.approved_at,
        next_due: if live && !t.pin_held() {
            next_due(t, now)
        } else {
            None
        },
        last_outcome: t.state.last,
        created_at: t.created_at,
        message: t.notify.message.as_deref(),
        notify: AlertView {
            style: notify.alert,
            sound: notify.sound,
            effective_screen: notify.alert.effective_screen(),
            methods: NotifyMethod::value_variants()
                .iter()
                .copied()
                .filter(|method| notify.uses(*method))
                .collect(),
            custom: t.notify.has_custom_alert(),
        },
    }
}

fn phase_ko(p: &Phase) -> String {
    match p {
        Phase::Pending => "승인 대기".into(),
        Phase::Active => "활성".into(),
        Phase::Running => "실행 중".into(),
        Phase::Retrying(n) => format!("재시도 대기({n}회째)"),
        Phase::Paused(PauseReason::User) => "일시정지".into(),
        Phase::Paused(PauseReason::Failed) => "일시정지(실패)".into(),
    }
}

fn fmt_secs(mut s: u64) -> String {
    let mut out = String::new();
    for (unit, n) in [('d', 86_400), ('h', 3600), ('m', 60), ('s', 1)] {
        if s >= n {
            out += &format!("{}{unit}", s / n);
            s %= n;
        }
    }
    out
}

fn describe(s: &Schedule) -> String {
    match s {
        Schedule::Countdown { secs } => format!("{} 후 1회", fmt_secs(*secs)),
        Schedule::Interval { secs } => format!("매 {}", fmt_secs(*secs)),
        Schedule::Alarm { time, days } if days.is_empty() => {
            format!("{} 알람 1회", time.strftime("%H:%M"))
        }
        Schedule::Alarm { time, days } => {
            let names = ["월", "화", "수", "목", "금", "토", "일"];
            let d: String = days
                .iter()
                .filter_map(|d| usize::from(*d).checked_sub(1).and_then(|i| names.get(i)))
                .copied()
                .collect();
            format!("{} 알람 ({d})", time.strftime("%H:%M"))
        }
    }
}

fn local(ts: Timestamp, now: &Zoned) -> String {
    ts.to_zoned(now.time_zone().clone())
        .strftime("%m-%d %H:%M:%S")
        .to_string()
}

fn line(id: &str, t: &Timer, now: &Zoned, cfg: &Settings) -> String {
    fn label(value: impl ValueEnum) -> String {
        value
            .to_possible_value()
            .map(|v| v.get_name().to_owned())
            .unwrap_or_default()
    }
    let row = view(id, t, now, cfg);
    let next_due = row.next_due;
    let alert = row.notify;
    let next = next_due.map_or(String::new(), |n| format!("  다음 {}", local(n, now)));
    // F14: 단발은 한 번 발화하면 활성인 채로 다음 회차가 없다. 사람에게는 "완료"로 보인다.
    let phase = if t.state.phase == Phase::Active && t.pin_held() {
        "PIN 추가 필요".into()
    } else if t.state.phase == Phase::Active && next_due.is_none() {
        "완료".into()
    } else {
        phase_ko(&t.state.phase)
    };
    format!(
        "{id}  {phase}  \"{}\"  {}{next}  알림 {} · {} · {}",
        t.title,
        describe(&t.schedule),
        label(alert.style.tone),
        label(alert.effective_screen),
        if alert.sound {
            label(alert.style.volume)
        } else {
            "무음".into()
        }
    )
}

fn print_detail(id: &str, t: &Timer, now: &Zoned, cfg: &Settings) {
    println!("{}", line(id, t, now, cfg));
    if let Some(message) = &t.notify.message {
        println!("  메시지  {message}");
    }
    match &t.command {
        None => println!("  알림 전용"),
        Some(c) => {
            println!("  명령: {}", c.command);
            println!("  cwd: {}", c.cwd.as_deref().unwrap_or("(데이터 폴더)"));
            println!("  타임아웃: {}", fmt_secs(c.timeout_secs.into()));
            match t.approved_at {
                Some(a) if t.state.approved.is_some() => println!("  승인: {}", local(a, now)),
                _ => println!("  승인: 아직 안 됨(GUI에서 승인 필요)"),
            }
        }
    }
    if let Some(o) = t.state.last {
        println!("  마지막 결과: {o:?}");
    }
}

fn print_entry(e: &HistoryEntry) {
    let now = Zoned::now();
    let mut head = format!("{} {:?}", local(e.at, &now), e.kind);
    if let Some(o) = e.outcome {
        head += &format!(" {o:?}");
    }
    if let Some(c) = e.exit_code {
        head += &format!(" exit={c}");
    }
    if let Some(ms) = e.duration_ms {
        head += &format!(" {ms}ms");
    }
    println!("{head}");
    for (label, s) in [
        ("stdout", &e.stdout),
        ("stderr", &e.stderr),
        ("메모", &e.note.clone().unwrap_or_default()),
    ] {
        if !s.trim().is_empty() {
            println!("  {label}: {}", s.trim_end().replace('\n', "\n    "));
        }
    }
}

/// 호출자가 stdout을 파이프로 받는 중이면(PowerShell 등) 앱이 그 파이프를 상속해 CLI가 끝나도 EOF가
/// 오지 않는다. 이 프로세스는 곧 끝나므로 표준 핸들의 상속 비트를 끈다.
#[cfg(windows)]
fn no_inherit_std_handles() {
    use windows::Win32::Foundation::{HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};
    use windows::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: 표준 핸들 조회와 플래그 변경뿐. 실패(핸들 없음)는 무시한다.
        unsafe {
            if let Ok(h) = GetStdHandle(id) {
                let _ = SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
            }
        }
    }
}
