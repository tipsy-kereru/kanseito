//! `kanseito server` 관리 명령의 인자와 요청 검사. 서버도 받은 요청을 같은 `check`로 다시 거른다.

use crate::cli::{parse_at, parse_days, parse_duration};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{Map, Value};

/// 관리 반복의 최소 간격(계획 §4: 1분).
const MIN_EVERY: u64 = 60;
/// 기간 상한(1년). 기존 CLI와 같다.
const MAX_SECS: u64 = 365 * 86_400;
const MAX_TEXT: usize = 200;
const MAX_NAME: usize = 64;
const MAX_IDENT: usize = 128;
const MAX_DEVICES: usize = 32;
/// `device`는 받는 기기의 설정을 따른다. 나머지는 `settings::AlertStyle`의 값이다.
const TONES: [&str; 4] = ["device", "ding", "standard", "code102"];
const SCREENS: [&str; 3] = ["auto", "popup", "red"];
const VOLUMES: [&str; 3] = ["low", "normal", "high"];

#[derive(Parser)]
#[command(
    name = "kanseito server",
    bin_name = "kanseito server",
    version,
    about = "칸세이토 서버 관리 CLI(서버 PC의 로컬 관리 채널 전용)"
)]
pub struct Cli {
    /// 자동화 프로필 이름. 자격은 서버 GUI가 발급하며 이름만 받는다.
    #[arg(long, global = true)]
    pub profile: Option<String>,
    /// 성공·오류 모두 stdout에 JSON 한 줄.
    #[arg(long, global = true)]
    pub json: bool,
    /// 요청 JSON 객체를 표준 입력에서 읽는다(`-`만 허용, 명령과 함께 쓸 수 없음).
    #[arg(long, value_name = "-")]
    pub input: Option<String>,
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// 서버 상태.
    Status,
    /// 기기 조회·별칭·새 배정 중지/재개.
    #[command(subcommand)]
    Device(DeviceCmd),
    /// 관리 예약.
    #[command(subcommand)]
    Schedule(ScheduleCmd),
    /// 한 회차만 조정(반복 규칙은 그대로).
    #[command(subcommand)]
    Occurrence(OccurrenceCmd),
    /// 즉시 알림.
    #[command(subcommand)]
    Notify(NotifyCmd),
    /// 이벤트 조회·구독(커서 기반, 최소 한 번 전달).
    #[command(subcommand)]
    Events(EventsCmd),
    /// 감사 기록.
    #[command(subcommand)]
    Audit(AuditCmd),
    /// 현재 프로필의 허용 범위.
    #[command(subcommand)]
    Automation(AutomationCmd),
}

#[derive(Subcommand)]
pub enum DeviceCmd {
    List,
    Show {
        id: String,
    },
    Rename {
        id: String,
        #[arg(long)]
        name: String,
        #[command(flatten)]
        w: Write,
    },
    /// 새 배정 중지(열린 창은 해제하지 않음).
    Suspend {
        id: String,
        #[command(flatten)]
        w: Write,
    },
    Resume {
        id: String,
        #[command(flatten)]
        w: Write,
    },
}

#[derive(Subcommand)]
pub enum ScheduleCmd {
    List {
        #[arg(long)]
        device: Option<String>,
    },
    Show {
        id: String,
    },
    /// `--at`(선택 `--days`·`--tz`), `--in`, `--every` 중 하나. 여러 기기는 `--device`를 반복.
    Add {
        #[arg(long = "device")]
        devices: Vec<String>,
        #[command(flatten)]
        body: Body,
        #[command(flatten)]
        w: Write,
    },
    Update {
        id: String,
        #[command(flatten)]
        body: Body,
        #[command(flatten)]
        w: Write,
    },
    Pause {
        id: String,
        #[command(flatten)]
        w: Write,
    },
    Resume {
        id: String,
        #[command(flatten)]
        w: Write,
    },
    Rm {
        id: String,
        #[command(flatten)]
        w: Write,
    },
}

#[derive(Subcommand)]
pub enum OccurrenceCmd {
    List {
        #[arg(long)]
        device: Option<String>,
    },
    Show {
        id: String,
    },
    Skip {
        id: String,
        #[arg(long)]
        device: Option<String>,
        #[command(flatten)]
        w: Write,
    },
    /// 아직 울리지 않은 한 회차만 옮긴다(`--when`은 UTC RFC 3339).
    Reschedule {
        id: String,
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        when: Option<String>,
        #[command(flatten)]
        w: Write,
    },
    /// 미확인 회차 재알림(PIN·해제 방식·회차 ID 불변).
    Remind {
        id: String,
        #[arg(long)]
        device: Option<String>,
        #[command(flatten)]
        w: Write,
    },
    /// 서버 해제형 단일 회차만. `--device`, `--if-version`, `--reason` 필수.
    Release {
        id: String,
        #[arg(long)]
        device: Option<String>,
        #[command(flatten)]
        w: Write,
    },
}

#[derive(Subcommand)]
pub enum NotifyCmd {
    Send {
        #[arg(long = "device")]
        devices: Vec<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        message: Option<String>,
        #[arg(long)]
        ack: Option<Ack>,
        #[command(flatten)]
        strength: Strength,
        #[command(flatten)]
        w: Write,
    },
}

#[derive(Subcommand)]
pub enum EventsCmd {
    List {
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        after: Option<u64>,
    },
    /// `events list`를 반복 조회해 이벤트마다 JSON 한 줄. 끊기면 마지막 커서로 `--after` 재개.
    Watch {
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        after: Option<u64>,
        /// 줄마다 완결된 이벤트 한 건(필수).
        #[arg(long)]
        jsonl: bool,
    },
}

#[derive(Subcommand)]
pub enum AuditCmd {
    List {
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        after: Option<u64>,
    },
}

#[derive(Subcommand)]
pub enum AutomationCmd {
    Whoami,
}

/// 쓰기 공통 플래그. 어떤 명령에 무엇이 필수인지는 `OPS`가 정한다.
#[derive(Args)]
pub struct Write {
    /// 재시도 시 같은 결과를 받는 멱등 키(쓰기 필수).
    #[arg(long)]
    request_id: Option<String>,
    /// 이 버전일 때만 변경.
    #[arg(long)]
    if_version: Option<u64>,
    #[arg(long)]
    reason: Option<String>,
    /// 같은 검사로 결과만 미리 보기(선점하지 않음).
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args)]
pub struct Body {
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    message: Option<String>,
    /// 기기 시각 HH:MM(알람).
    #[arg(long)]
    at: Option<String>,
    /// `--at`의 요일(mon,tue,…,sun). 생략하면 추가 시 한 번, 변경 시 기존 요일 유지.
    #[arg(long)]
    days: Option<String>,
    /// `--at`의 IANA 시간대(예: Asia/Seoul).
    #[arg(long)]
    tz: Option<String>,
    /// 한 번: 지금부터 이 시간 뒤(30s, 5m, 1h30m).
    #[arg(long = "in")]
    in_: Option<String>,
    /// 반복 간격(최소 1m).
    #[arg(long)]
    every: Option<String>,
    #[arg(long)]
    ack: Option<Ack>,
    #[command(flatten)]
    strength: Strength,
}

/// 서버가 정하는 알림 강도. 기기가 소리를 꺼 두었으면 소리는 나지 않는다.
#[derive(Args)]
pub struct Strength {
    /// 알림음. `device`(기본)는 받는 기기의 설정을 따르고 code102는 사이렌이다.
    #[arg(long, value_parser = TONES)]
    tone: Option<String>,
    /// 화면(`--tone`과 함께). auto는 알림음에 맞춘다.
    #[arg(long, value_parser = SCREENS)]
    screen: Option<String>,
    /// 음량(`--tone`과 함께).
    #[arg(long, value_parser = VOLUMES)]
    volume: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Ack {
    Normal,
    Pin,
    Server,
}

impl Ack {
    fn as_str(self) -> &'static str {
        match self {
            Ack::Normal => "normal",
            Ack::Pin => "pin",
            Ack::Server => "server",
        }
    }
}

/// 한 번 호출하거나(`Call`) 커서를 넘기며 반복 조회(`Watch`)할 요청.
pub enum Plan {
    Call(Map<String, Value>),
    Watch(Map<String, Value>),
}

struct Req(Map<String, Value>);

impl Req {
    fn new(op: &str) -> Self {
        Req(Map::from_iter([("op".to_string(), Value::from(op))]))
    }
    fn opt(mut self, k: &str, v: Option<impl Into<Value>>) -> Self {
        if let Some(v) = v {
            self.0.insert(k.into(), v.into());
        }
        self
    }
    fn id(self, id: String) -> Self {
        self.opt("id", Some(id))
    }
    fn write(self, w: Write) -> Self {
        self.opt("requestId", w.request_id)
            .opt("ifVersion", w.if_version)
            .opt("reason", w.reason)
            .opt("dryRun", w.dry_run.then_some(true))
    }
    /// 한 대는 `device`, 여러 대는 `devices`.
    fn devices(self, mut d: Vec<String>) -> Self {
        if d.len() == 1 {
            self.opt("device", d.pop())
        } else {
            self.opt("devices", (!d.is_empty()).then_some(d))
        }
    }
    fn body(self, b: Body) -> Result<Self, String> {
        Ok(self
            .opt("title", b.title)
            .opt("message", b.message)
            .opt("at", b.at)
            .opt("days", b.days.as_deref().map(parse_days).transpose()?)
            .opt("tz", b.tz)
            .opt(
                "inSeconds",
                b.in_.as_deref().map(parse_duration).transpose()?,
            )
            .opt("every", b.every.as_deref().map(parse_duration).transpose()?)
            .opt("ack", b.ack.map(Ack::as_str))
            .strength(b.strength))
    }
    fn strength(self, s: Strength) -> Self {
        self.opt("tone", s.tone)
            .opt("screen", s.screen)
            .opt("volume", s.volume)
    }
}

/// 명령 → 요청. 필드 규칙은 `check`가 한 곳에서 본다.
pub fn build(cmd: Cmd) -> Result<Plan, String> {
    use {
        AuditCmd as A, DeviceCmd as D, EventsCmd as E, NotifyCmd as N, OccurrenceCmd as O,
        ScheduleCmd as S,
    };
    let r = match cmd {
        Cmd::Status => Req::new("status"),
        Cmd::Device(D::List) => Req::new("device.list"),
        Cmd::Device(D::Show { id }) => Req::new("device.show").id(id),
        Cmd::Device(D::Rename { id, name, w }) => Req::new("device.rename")
            .id(id)
            .opt("name", Some(name))
            .write(w),
        Cmd::Device(D::Suspend { id, w }) => Req::new("device.suspend").id(id).write(w),
        Cmd::Device(D::Resume { id, w }) => Req::new("device.resume").id(id).write(w),
        Cmd::Schedule(S::List { device }) => Req::new("schedule.list").opt("device", device),
        Cmd::Schedule(S::Show { id }) => Req::new("schedule.show").id(id),
        Cmd::Schedule(S::Add { devices, body, w }) => Req::new("schedule.add")
            .devices(devices)
            .body(body)?
            .write(w),
        Cmd::Schedule(S::Update { id, body, w }) => {
            Req::new("schedule.update").id(id).body(body)?.write(w)
        }
        Cmd::Schedule(S::Pause { id, w }) => Req::new("schedule.pause").id(id).write(w),
        Cmd::Schedule(S::Resume { id, w }) => Req::new("schedule.resume").id(id).write(w),
        Cmd::Schedule(S::Rm { id, w }) => Req::new("schedule.rm").id(id).write(w),
        Cmd::Occurrence(O::List { device }) => Req::new("occurrence.list").opt("device", device),
        Cmd::Occurrence(O::Show { id }) => Req::new("occurrence.show").id(id),
        Cmd::Occurrence(O::Skip { id, device, w }) => Req::new("occurrence.skip")
            .id(id)
            .opt("device", device)
            .write(w),
        Cmd::Occurrence(O::Reschedule {
            id,
            device,
            when,
            w,
        }) => Req::new("occurrence.reschedule")
            .id(id)
            .opt("device", device)
            .opt("when", when)
            .write(w),
        Cmd::Occurrence(O::Remind { id, device, w }) => Req::new("occurrence.remind")
            .id(id)
            .opt("device", device)
            .write(w),
        Cmd::Occurrence(O::Release { id, device, w }) => Req::new("occurrence.release")
            .id(id)
            .opt("device", device)
            .write(w),
        Cmd::Notify(N::Send {
            devices,
            title,
            message,
            ack,
            strength,
            w,
        }) => Req::new("notify.send")
            .devices(devices)
            .opt("title", title)
            .opt("message", message)
            .opt("ack", ack.map(Ack::as_str))
            .strength(strength)
            .write(w),
        Cmd::Events(E::List { device, after }) => Req::new("events.list")
            .opt("device", device)
            .opt("after", after),
        Cmd::Events(E::Watch {
            device,
            after,
            jsonl,
        }) => {
            if !jsonl {
                return Err("events watch는 --jsonl 출력만 지원함".into());
            }
            let r = Req::new("events.list")
                .opt("device", device)
                .opt("after", after);
            check(&r.0)?;
            return Ok(Plan::Watch(r.0));
        }
        Cmd::Audit(A::List { device, after }) => Req::new("audit.list")
            .opt("device", device)
            .opt("after", after),
        Cmd::Automation(AutomationCmd::Whoami) => Req::new("automation.whoami"),
    };
    check(&r.0)?;
    Ok(Plan::Call(r.0))
}

struct Op {
    name: &'static str,
    need: &'static [&'static str],
    may: &'static [&'static str],
}

const fn op(name: &'static str, need: &'static [&'static str], may: &'static [&'static str]) -> Op {
    Op { name, need, may }
}

const BODY: &[&str] = &[
    "title",
    "message",
    "at",
    "days",
    "tz",
    "inSeconds",
    "every",
    "ack",
    "tone",
    "screen",
    "volume",
    "dryRun",
];
const ADD: &[&str] = &[
    "device",
    "devices",
    "message",
    "at",
    "days",
    "tz",
    "inSeconds",
    "every",
    "tone",
    "screen",
    "volume",
    "dryRun",
];
const OCC: &[&str] = &["id", "device", "ifVersion", "requestId"];

/// 허용 목록. 여기 없는 op·키는 거부한다(프로필 정의 등 GUI 전용 키 포함).
const OPS: &[Op] = &[
    op("status", &[], &[]),
    op("device.list", &[], &[]),
    op("device.show", &["id"], &[]),
    op(
        "device.rename",
        &["id", "name", "requestId"],
        &["ifVersion", "dryRun"],
    ),
    op(
        "device.suspend",
        &["id", "requestId"],
        &["ifVersion", "reason", "dryRun"],
    ),
    op(
        "device.resume",
        &["id", "requestId"],
        &["ifVersion", "reason", "dryRun"],
    ),
    op("schedule.list", &[], &["device"]),
    op("schedule.show", &["id"], &[]),
    op("schedule.add", &["title", "ack", "requestId"], ADD),
    op("schedule.update", &["id", "ifVersion", "requestId"], BODY),
    op(
        "schedule.pause",
        &["id", "ifVersion", "requestId"],
        &["reason", "dryRun"],
    ),
    op(
        "schedule.resume",
        &["id", "ifVersion", "requestId"],
        &["reason", "dryRun"],
    ),
    op(
        "schedule.rm",
        &["id", "ifVersion", "requestId"],
        &["reason", "dryRun"],
    ),
    op("occurrence.list", &[], &["device"]),
    op("occurrence.show", &["id"], &[]),
    op("occurrence.skip", OCC, &["reason", "dryRun"]),
    op(
        "occurrence.reschedule",
        &["id", "device", "ifVersion", "requestId", "when"],
        &["reason", "dryRun"],
    ),
    op("occurrence.remind", OCC, &["dryRun"]),
    op(
        "occurrence.release",
        &["id", "device", "ifVersion", "requestId", "reason"],
        &["dryRun"],
    ),
    op(
        "notify.send",
        &["title", "requestId"],
        &[
            "device", "devices", "message", "ack", "tone", "screen", "volume", "dryRun",
        ],
    ),
    op("events.list", &[], &["device", "after"]),
    op("audit.list", &[], &["device", "after"]),
    op("automation.whoami", &[], &[]),
];

/// 상태를 바꾸는 op는 모두 멱등 키(`requestId`)가 필수다.
pub fn writes(op: &str) -> Option<bool> {
    OPS.iter()
        .find(|o| o.name == op)
        .map(|o| o.need.contains(&"requestId"))
}

/// 요청 객체의 op·키·값 형식을 엄격히 검사한다. 권한·상태 판단은 서버 handler 몫이다.
pub fn check(m: &Map<String, Value>) -> Result<(), String> {
    let name = m
        .get("op")
        .and_then(Value::as_str)
        .ok_or("op(문자열)가 필요함")?;
    let op = OPS
        .iter()
        .find(|o| o.name == name)
        .ok_or_else(|| format!("알 수 없는 op: {name:?}"))?;
    for k in m.keys() {
        if k != "op"
            && k != "requestId"
            && !op.need.contains(&k.as_str())
            && !op.may.contains(&k.as_str())
        {
            return Err(format!("{name}에서 쓸 수 없는 키: {k:?}"));
        }
    }
    for k in op.need {
        if !m.contains_key(*k) {
            return Err(format!("{name}: {k} 필요"));
        }
    }
    for (k, v) in m {
        value(k, v).map_err(|e| format!("{k}: {e}"))?;
    }
    let has = |k: &str| m.contains_key(k);
    let count = |ks: &[&str]| ks.iter().filter(|k| has(k)).count();
    const WHEN: &[&str] = &["at", "inSeconds", "every"];
    let toned = m.get("tone").is_some_and(|t| t != "device");
    if (has("screen") || has("volume")) && !toned {
        return Err("screen·volume은 device가 아닌 tone과 함께만 쓸 수 있음".into());
    }
    match name {
        "schedule.add" | "notify.send" if count(&["device", "devices"]) != 1 => {
            Err("device 또는 devices 중 하나가 필요함".into())
        }
        "schedule.add" if count(WHEN) != 1 => Err("at, inSeconds, every 중 하나가 필요함".into()),
        "schedule.add" if (has("days") || has("tz")) && !has("at") => {
            Err("days·tz는 at과 함께만 쓸 수 있음".into())
        }
        "schedule.update" if count(WHEN) > 1 => {
            Err("at, inSeconds, every는 하나만 쓸 수 있음".into())
        }
        // BODY의 마지막 dryRun은 변경 항목이 아니다.
        "schedule.update" if count(&BODY[..BODY.len() - 1]) == 0 => Err("바꿀 항목이 없음".into()),
        _ => Ok(()),
    }
}

fn value(k: &str, v: &Value) -> Result<(), String> {
    let s = || v.as_str().ok_or_else(|| "문자열이어야 함".to_string());
    let n = || v.as_u64().ok_or_else(|| "0 이상의 정수여야 함".to_string());
    match k {
        "op" => s().map(drop),
        "id" | "device" | "requestId" => ident(s()?),
        "devices" => {
            let a = v.as_array().ok_or("배열이어야 함")?;
            if a.is_empty() || a.len() > MAX_DEVICES {
                return Err(format!("1~{MAX_DEVICES}개여야 함"));
            }
            for (i, d) in a.iter().enumerate() {
                ident(d.as_str().ok_or("문자열 배열이어야 함")?)?;
                if a[..i].contains(d) {
                    return Err("중복된 기기".into());
                }
            }
            Ok(())
        }
        "title" | "message" | "reason" => text(s()?, MAX_TEXT),
        "name" => text(s()?, MAX_NAME),
        "at" => {
            let t = s()?;
            if t.len() != 5 || t.as_bytes()[2] != b':' {
                return Err("HH:MM 형식이어야 함".into());
            }
            parse_at(t).map(drop)
        }
        "days" => {
            let a = v.as_array().ok_or("배열이어야 함")?;
            let mut prev = 0;
            for d in a {
                let d = d
                    .as_u64()
                    .filter(|d| (1..=7).contains(d))
                    .ok_or("요일은 ISO 1~7")?;
                if d <= prev {
                    return Err("오름차순·중복 없음이어야 함".into());
                }
                prev = d;
            }
            if a.is_empty() {
                return Err("요일이 비어 있음".into());
            }
            Ok(())
        }
        "tz" => {
            let t = s()?;
            if t.is_empty() || t.len() > MAX_NAME {
                return Err("시간대 이름 길이 오류".into());
            }
            jiff::tz::TimeZone::get(t)
                .map(drop)
                .map_err(|_| format!("알 수 없는 시간대: {t:?}"))
        }
        "inSeconds" => range(n()?, 1),
        "every" => range(n()?, MIN_EVERY),
        "ack" => match s()? {
            "normal" | "pin" | "server" => Ok(()),
            _ => Err("normal, pin, server 중 하나".into()),
        },
        "tone" => one_of(s()?, &TONES),
        "screen" => one_of(s()?, &SCREENS),
        "volume" => one_of(s()?, &VOLUMES),
        "when" => {
            let t = s()?;
            match t.parse::<jiff::Timestamp>() {
                Ok(_) if t.ends_with('Z') => Ok(()),
                _ => Err("UTC RFC 3339(예: 2026-12-15T09:20:00Z)여야 함".into()),
            }
        }
        "ifVersion" | "after" => n().map(drop),
        "dryRun" => v
            .as_bool()
            .map(drop)
            .ok_or_else(|| "true/false여야 함".into()),
        _ => Err("알 수 없는 키".into()),
    }
}

fn one_of(s: &str, all: &[&str]) -> Result<(), String> {
    all.contains(&s)
        .then_some(())
        .ok_or_else(|| format!("{} 중 하나", all.join(", ")))
}

fn range(secs: u64, min: u64) -> Result<(), String> {
    if (min..=MAX_SECS).contains(&secs) {
        Ok(())
    } else {
        Err(format!("{min}~{MAX_SECS}초여야 함"))
    }
}

/// 서버가 돌려준 불변 ID. 와일드카드·공백·경로 문자는 받지 않는다.
fn ident(s: &str) -> Result<(), String> {
    let ok = (1..=MAX_IDENT).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b));
    ok.then_some(())
        .ok_or_else(|| format!("ID 형식 오류(영숫자 . _ : -, 최대 {MAX_IDENT}자)"))
}

/// 한 줄 일반 텍스트. 제어·방향 조작·줄 구분 문자 금지.
fn text(s: &str, max: usize) -> Result<(), String> {
    if s.trim().is_empty() {
        return Err("비어 있음".into());
    }
    if s.chars().count() > max {
        return Err(format!("최대 {max}자"));
    }
    let bad = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}' | '\u{2029}'
            )
            || ('\u{202A}'..='\u{202E}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    };
    match s.chars().any(bad) {
        true => Err("제어·방향 조작 문자는 쓸 수 없음".into()),
        false => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(args: &[&str]) -> Result<Plan, String> {
        let cli =
            Cli::try_parse_from(std::iter::once("kanseito server").chain(args.iter().copied()))
                .map_err(|e| e.to_string())?;
        build(cli.cmd.ok_or("no cmd")?)
    }

    fn call(args: &[&str]) -> Map<String, Value> {
        match parse(args) {
            Ok(Plan::Call(m)) => m,
            Ok(Plan::Watch(_)) => panic!("watch"),
            Err(e) => panic!("{args:?}: {e}"),
        }
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn plan_example_maps_to_exact_request() {
        let m = call(&[
            "schedule",
            "add",
            "--device",
            "pc-a",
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
            "dinner-a-v1",
        ]);
        assert_eq!(
            Value::Object(m),
            json!({"op":"schedule.add","device":"pc-a","title":"저녁 식사","message":"밥먹어",
                   "at":"18:00","days":[1,2,3,4,5,6,7],"tz":"Asia/Seoul","ack":"normal",
                   "requestId":"dinner-a-v1"})
        );
        let m = call(&[
            "occurrence",
            "release",
            "occ-1215-b",
            "--device",
            "pc-b",
            "--if-version",
            "3",
            "--reason",
            "담당자 확인",
            "--request-id",
            "occ-1215-b-release",
            "--dry-run",
        ]);
        assert_eq!(
            Value::Object(m),
            json!({"op":"occurrence.release","id":"occ-1215-b","device":"pc-b","ifVersion":3,
                   "reason":"담당자 확인","requestId":"occ-1215-b-release","dryRun":true})
        );
    }

    #[test]
    fn several_devices_become_array_and_durations_seconds() {
        let m = call(&[
            "schedule",
            "add",
            "--device",
            "a",
            "--device",
            "b",
            "--title",
            "t",
            "--every",
            "1h",
            "--ack",
            "pin",
            "--request-id",
            "r",
        ]);
        assert_eq!(m["devices"], json!(["a", "b"]));
        assert_eq!(m["every"], json!(3600));
        assert!(!m.contains_key("device"));
        let m = call(&[
            "notify",
            "send",
            "--device",
            "a",
            "--title",
            "t",
            "--request-id",
            "r",
        ]);
        assert_eq!(m["device"], json!("a"));
    }

    #[test]
    fn writes_require_request_id_and_version() {
        for args in [
            &["schedule", "pause", "as-1", "--request-id", "r"][..],
            &["schedule", "rm", "as-1", "--if-version", "1"],
            &[
                "occurrence",
                "release",
                "o",
                "--device",
                "d",
                "--if-version",
                "1",
                "--request-id",
                "r",
            ],
            &[
                "occurrence",
                "remind",
                "o",
                "--if-version",
                "1",
                "--request-id",
                "r",
            ],
            &[
                "occurrence",
                "reschedule",
                "o",
                "--device",
                "d",
                "--if-version",
                "1",
                "--request-id",
                "r",
            ],
            &["device", "suspend", "d"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn rejects_bad_schedule_shapes() {
        let base = [
            "schedule",
            "add",
            "--device",
            "a",
            "--title",
            "t",
            "--ack",
            "normal",
            "--request-id",
            "r",
        ];
        let with = |extra: &[&str]| parse(&[&base[..], extra].concat());
        assert!(with(&[]).is_err(), "시각 없음");
        assert!(with(&["--at", "18:00", "--in", "5m"]).is_err(), "둘 이상");
        assert!(with(&["--every", "30s"]).is_err(), "1분 미만 반복");
        assert!(
            with(&["--in", "5m", "--days", "mon"]).is_err(),
            "at 없는 요일"
        );
        assert!(with(&["--at", "8:00"]).is_err());
        assert!(with(&["--at", "24:00"]).is_err());
        assert!(with(&["--at", "18:00", "--tz", "Mars/Base"]).is_err());
        assert!(
            with(&["--at", "18:00", "--reason", "x"]).is_err(),
            "add에 reason 없음"
        );
        assert!(with(&["--at", "18:00", "--if-version", "1"]).is_err());
        assert!(with(&["--at", "18:00"]).is_ok());
        assert!(
            parse(&[
                "schedule",
                "update",
                "as-1",
                "--if-version",
                "1",
                "--request-id",
                "r"
            ])
            .is_err()
        );
    }

    #[test]
    fn strength_needs_a_tone_the_server_sets() {
        let send = |extra: &[&str]| {
            let base = ["notify", "send", "--device", "a", "--title", "t"];
            parse(&[&base[..], &["--request-id", "r"], extra].concat())
        };
        for bad in [
            &["--volume", "high"][..],
            &["--screen", "red"],
            &["--tone", "device", "--volume", "high"],
            &["--tone", "loud"],
            &["--tone", "ding", "--screen", "channels"],
        ] {
            assert!(send(bad).is_err(), "{bad:?}");
        }
        let m = call(&[
            "schedule",
            "update",
            "as-1",
            "--if-version",
            "1",
            "--request-id",
            "r",
            "--tone",
            "code102",
            "--screen",
            "popup",
            "--volume",
            "low",
        ]);
        assert_eq!(
            Value::Object(m),
            json!({"op":"schedule.update","id":"as-1","ifVersion":1,"requestId":"r",
                   "tone":"code102","screen":"popup","volume":"low"})
        );
        assert!(send(&["--tone", "device"]).is_ok());
    }

    #[test]
    fn rejects_wildcards_and_unsafe_text() {
        let rel = |id: &str| {
            parse(&[
                "occurrence",
                "release",
                id,
                "--device",
                "d",
                "--if-version",
                "1",
                "--reason",
                "x",
                "--request-id",
                "r",
            ])
        };
        assert!(rel("occ-1").is_ok());
        for id in ["*", "occ-?", "", "a b", "../x", &"x".repeat(129)] {
            assert!(rel(id).is_err(), "{id:?}");
        }
        let send = |t: &str| {
            parse(&[
                "notify",
                "send",
                "--device",
                "a",
                "--title",
                t,
                "--request-id",
                "r",
            ])
        };
        for t in [
            "a\nb",
            "a\u{202E}b",
            "a\u{2028}b",
            "\u{7}",
            "   ",
            &"가".repeat(201),
        ] {
            assert!(send(t).is_err(), "{t:?}");
        }
        assert!(send(&"가".repeat(200)).is_ok());
    }

    #[test]
    fn input_json_is_strict() {
        let ok = obj(
            json!({"op":"occurrence.reschedule","id":"o","device":"d","ifVersion":2,
                            "requestId":"r","when":"2026-12-15T09:20:00Z"}),
        );
        assert!(check(&ok).is_ok());
        let bad = [
            json!({"op":"profile.add","profileSpec":{}}),
            json!({"op":"status","profileSpec":{"rights":["audit.read"]}}),
            json!({"op":"status","dryRun":true}),
            json!({"op":"events.list","after":-1}),
            json!({"op":"events.list","after":1.5}),
            json!({"op":"events.list","after":"3"}),
            json!({"op":"device.show","id":7}),
            json!({"id":"x"}),
            json!({"op":"occurrence.reschedule","id":"o","device":"d","ifVersion":2,"requestId":"r","when":"2026-12-15T18:20:00+09:00"}),
            json!({"op":"schedule.add","devices":["a","a"],"title":"t","ack":"normal","requestId":"r","inSeconds":5}),
            json!({"op":"schedule.add","devices":[],"title":"t","ack":"normal","requestId":"r","inSeconds":5}),
            json!({"op":"schedule.add","device":"a","title":"t","ack":"normal","requestId":"r","at":"18:00","days":[3,1]}),
            json!({"op":"schedule.add","device":"a","title":"t","ack":"never","requestId":"r","inSeconds":5}),
        ];
        for b in bad {
            assert!(check(&obj(b.clone())).is_err(), "{b}");
        }
    }

    #[test]
    fn watch_needs_jsonl_and_uses_events_list() {
        assert!(parse(&["events", "watch"]).is_err());
        match parse(&[
            "events", "watch", "--device", "pc-a", "--after", "840", "--jsonl",
        ]) {
            Ok(Plan::Watch(m)) => assert_eq!(
                Value::Object(m),
                json!({"op":"events.list","device":"pc-a","after":840})
            ),
            _ => panic!("watch"),
        }
    }
}
