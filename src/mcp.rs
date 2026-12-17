//! `seal-timer mcp`: stdio MCP 서버. 저장소를 CLI처럼 직접(store 락) 다룬다(결정 15, IPC 없음).
//!
//! 도구는 `cli`의 공용 동작(`svc_*`)만 부른다: 입력 검증·상태 거부·JSON 스키마를 CLI와 공유한다.
//! 승인(approve)·명령 편집 도구는 일부러 없다(결정 3): 명령 타이머는 GUI에서만 승인된다.
//!
//! 오류는 `isError` 결과의 `{"error":{"kind","message"}}`다. kind는 CLI exit code와 대응한다:
//! `input`(1) · `state`(2) · `internal`(3).

use jiff::Zoned;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::cli::{self, AddArgs, CliError, Fired, Res};
use crate::settings::{self, Settings};
use crate::store::Store;

const NEEDS_GUI_APPROVAL: &str = "명령이 있는 타이머는 사용자가 GUI에서 승인해야 실행된다 \
(a timer with a command never runs until the user approves it in the GUI; this server has no approve tool).";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AddParams {
    /// Timer title, 1..=200 chars.
    pub title: String,
    /// One-shot countdown: fire once after this long (e.g. "30s", "5m", "1h30m"). Exactly one of in/every/at.
    #[serde(rename = "in")]
    pub in_: Option<String>,
    /// Repeat: fire at this interval (e.g. "10m").
    pub every: Option<String>,
    /// Alarm: local time "HH:MM" (24h).
    pub at: Option<String>,
    /// Weekdays for `at`, comma separated: mon,tue,wed,thu,fri,sat,sun. Without it the alarm fires once.
    pub days: Option<String>,
    /// Shell command to run when the timer fires. Makes the timer `pending` until the user approves it in the GUI.
    pub cmd: Option<String>,
    /// Working directory of the command (existing directory). Default: the seal-timer data folder.
    pub cwd: Option<String>,
    /// Command timeout (e.g. "30s"), 1..=600s. Default: the interval, at most 600s.
    pub timeout: Option<String>,
    #[serde(flatten)]
    pub notify: cli::AlertArgs,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotifyParams {
    /// Timer id, e.g. "t1".
    pub id: String,
    /// Use true alone to restore alert defaults. Keeps the message.
    #[serde(default)]
    pub reset: bool,
    #[serde(flatten)]
    pub notify: cli::AlertArgs,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct IdParams {
    /// Timer id, e.g. "t1".
    pub id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RunsParams {
    /// Timer id, e.g. "t1".
    pub id: String,
    /// Latest N entries, oldest first. Default 20.
    pub limit: Option<usize>,
}

#[derive(Clone)]
pub struct SealMcp {
    tool_router: ToolRouter<Self>,
}

impl SealMcp {
    pub fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
        }
    }
}

impl Default for SealMcp {
    fn default() -> Self {
        Self::new()
    }
}

fn ok(v: &Value) -> CallToolResult {
    let text = serde_json::to_string_pretty(v).unwrap_or_else(|e| e.to_string());
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn fail(e: &CliError) -> CallToolResult {
    let (kind, message) = match e {
        CliError::Input(m) => ("input", m),
        CliError::State(m) => ("state", m),
        CliError::Internal(m) => ("internal", m),
    };
    let v = json!({"error": {"kind": kind, "message": message}});
    CallToolResult::error(vec![ContentBlock::text(v.to_string())])
}

/// 저장소 작업(블로킹 락·명령 실행)은 비동기 런타임 밖에서 돌린다. `launch`면 성공 뒤 앱 자동 실행.
async fn blocking<F>(launch: bool, f: F) -> CallToolResult
where
    F: FnOnce(&Store, &Zoned, &Settings) -> Res<Value> + Send + 'static,
{
    let r = tokio::task::spawn_blocking(move || {
        let store = Store::open(crate::home().map_err(CliError::Input)?)?;
        let v = f(&store, &Zoned::now(), &settings::load(store.dir()).settings)?;
        if launch {
            cli::ensure_app();
        }
        Ok(v)
    })
    .await
    .unwrap_or_else(|e| Err(CliError::Internal(format!("작업 실패: {e}"))));
    match r {
        Ok(v) => ok(&v),
        Err(e) => fail(&e),
    }
}

#[tool_router]
impl SealMcp {
    #[tool(
        description = "Add a timer or alarm (countdown `in`, repeating `every`, or `at` HH:MM with optional `days`). \
Returns the timer JSON (same schema as `seal-timer list --json`). With `cmd` the timer is created `pending`: \
명령이 있는 타이머는 사용자가 GUI에서 승인해야 실행된다. Changing a command later also requires re-approval. \
Notification-only timers are active immediately. Optional message is displayed at alert time. Use tone=ding, standard, or code102 (full desktop siren). \
For a single popup use screen=popup. Sound follows the user setting unless specified. Starts the app hidden if needed."
    )]
    async fn timer_add(&self, Parameters(p): Parameters<AddParams>) -> CallToolResult {
        blocking(true, move |store, now, cfg| {
            let a = AddArgs {
                title: p.title,
                in_: p.in_,
                every: p.every,
                at: p.at,
                days: p.days,
                cmd: p.cmd,
                cwd: p.cwd,
                timeout: p.timeout,
                notify: p.notify,
                json: true,
            };
            let (id, t) = cli::svc_add(store, &a, now, cfg)?;
            cli::view_json(&id, &t, now, cfg)
        })
        .await
    }

    #[tool(
        description = "Update the message or alert on one timer. Use an empty message to clear it. Use tone=code102 for the full desktop siren, \
screen=popup for one popup, sound=false to mute, or reset=true alone for defaults. Changing tone selects auto screen \
unless screen or methods is supplied. Does not change schedule, command or approval. Returns the updated timer."
    )]
    async fn timer_notify(&self, Parameters(p): Parameters<NotifyParams>) -> CallToolResult {
        blocking(true, move |store, now, cfg| {
            let t = cli::svc_notify(store, &p.id, &p.notify, p.reset, now, cfg)?;
            cli::view_json(&p.id, &t, now, cfg)
        })
        .await
    }

    #[tool(
        description = "List all timers as a JSON array (same schema as `seal-timer list --json`).",
        annotations(read_only_hint = true)
    )]
    async fn timer_list(&self) -> CallToolResult {
        blocking(false, |store, now, cfg| {
            let timers = cli::svc_list(store, now)?;
            let v: Res<Vec<Value>> = timers
                .iter()
                .map(|(id, t)| cli::view_json(id, t, now, cfg))
                .collect();
            Ok(Value::Array(v?))
        })
        .await
    }

    #[tool(
        description = "Show one timer (same schema as `seal-timer show --json`), including its command, cwd, timeout and approval state.",
        annotations(read_only_hint = true)
    )]
    async fn timer_show(&self, Parameters(p): Parameters<IdParams>) -> CallToolResult {
        blocking(false, move |store, now, cfg| {
            let t = cli::svc_show(store, &p.id)?;
            cli::view_json(&p.id, &t, now, cfg)
        })
        .await
    }

    #[tool(
        description = "Delete a timer. A command that is already running keeps running; its result is only recorded in the history.",
        annotations(destructive_hint = true)
    )]
    async fn timer_remove(&self, Parameters(p): Parameters<IdParams>) -> CallToolResult {
        blocking(true, move |store, now, _| {
            cli::svc_remove(store, &p.id, now)?;
            Ok(json!({"removed": p.id}))
        })
        .await
    }

    #[tool(
        description = "Pause an active, running or retrying timer. Returns the timer JSON. Pending timers cannot be paused."
    )]
    async fn timer_pause(&self, Parameters(p): Parameters<IdParams>) -> CallToolResult {
        blocking(true, move |store, now, cfg| {
            let t = cli::svc_pause(store, &p.id, now)?;
            cli::view_json(&p.id, &t, now, cfg)
        })
        .await
    }

    #[tool(
        description = "Resume a paused timer from its next due time (it does not fire immediately). Returns the timer JSON. \
This cannot approve a pending timer: 명령이 있는 타이머는 사용자가 GUI에서 승인해야 실행된다."
    )]
    async fn timer_resume(&self, Parameters(p): Parameters<IdParams>) -> CallToolResult {
        blocking(true, move |store, now, cfg| {
            let t = cli::svc_resume(store, &p.id, now)?;
            cli::view_json(&p.id, &t, now, cfg)
        })
        .await
    }

    #[tool(
        description = "Fire a timer now, without waiting for the app. For a command timer this WAITS for the command to \
finish, up to its timeout (at most 600 seconds), then returns the history entry (same schema as `timer_runs`). \
Refused with a `state` error while the timer is pending, paused or already running: 명령이 있는 타이머는 사용자가 GUI에서 승인해야 실행된다."
    )]
    async fn timer_fire_now(&self, Parameters(p): Parameters<IdParams>) -> CallToolResult {
        blocking(false, move |store, _, _| {
            match cli::svc_fire(store, &p.id)? {
                Fired::Ran(e) => {
                    serde_json::to_value(e).map_err(|e| CliError::Internal(e.to_string()))
                }
                Fired::Notified => Ok(json!({"notified": true})),
            }
        })
        .await
    }

    #[tool(
        description = "Run history of a timer: the latest `limit` entries (default 20), oldest first (same schema as `seal-timer runs --json`).",
        annotations(read_only_hint = true)
    )]
    async fn timer_runs(&self, Parameters(p): Parameters<RunsParams>) -> CallToolResult {
        blocking(false, move |store, _, _| {
            let v = cli::svc_runs(store, &p.id, p.limit.unwrap_or(20))?;
            serde_json::to_value(v).map_err(|e| CliError::Internal(e.to_string()))
        })
        .await
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for SealMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            format!("seal-timer: timers and alarms. {NEEDS_GUI_APPROVAL}"),
        )
    }
}

/// `seal-timer mcp`. stdout은 프로토콜 전용이므로 진단은 stderr로만 쓴다. 반환값은 exit code.
pub fn run() -> i32 {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_time() // rmcp의 종료 flush가 timeout을 쓴다(없으면 EOF 때 패닉)
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("런타임 시작 실패: {e}");
            return 3;
        }
    };
    let r: Result<(), Box<dyn std::error::Error>> = rt.block_on(async {
        let service = SealMcp::new().serve(rmcp::transport::stdio()).await?;
        service.waiting().await?;
        Ok(())
    });
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("mcp 서버 오류: {e}");
            3
        }
    }
}
