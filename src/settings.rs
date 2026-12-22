//! 앱 설정 `KANSEITO_HOME/settings.json`(N12 요구 2·4·6). GUI가 저장하고 CLI·MCP는 알림 기본값만 참조한다.
//!
//! 규약:
//! - 파일이 없거나 필드가 빠지면 기본값(`#[serde(default)]`). 기본값은 N12 이전 동작과 같다.
//!   단, 파일이 없으면(첫 설치) 언어는 시스템 표시 언어를 따르고 처음 저장할 때 그 값으로 굳는다.
//! - 알 수 없는 최상위 필드는 `extra`에 보존해 다시 저장할 때 그대로 쓴다(새 버전이 쓴 필드를 이전
//!   버전이 지우지 않게). 종류별 알림 객체(`KindNotify`) 안의 알 수 없는 필드는 무시한다(저장 시 빠짐).
//! - 읽기·파싱 실패는 기본값 + 오류 문자열(`Loaded::error`)이고 파일은 건드리지 않는다. 그 상태에서
//!   `save`하면 읽을 수 없던 원본을 `settings.json.bad-<unix ms>`로 옮긴 뒤 쓴다(데이터 손실 없음).
//! - 저장은 `timers.json`과 같은 임시 파일 → fsync → rename(`store::write_atomic`). 쓰는 쪽은 단일
//!   인스턴스 GUI 하나라 store 락은 쓰지 않는다.
//! - 작동 모드(`mode`, D1)는 파일에 명시된 값만 `Settings::mode`에 담는다(없으면 `None`, 저장하지 않음).
//!   실제로 적용할 모드는 `effective_mode`가 정한다: 명시 값이 항상 이기고, 없으면 데이터 폴더의 파일로
//!   추론한다(추론은 아무것도 쓰지 않는다). 알 수 없는 모드 값은 다른 파싱 실패와 같이 처리한다
//!   (기본값 + `Loaded::error`, 모드 `local`, 파일 그대로).

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rmcp::schemars;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::mode::Mode;
use crate::schedule::{Schedule, ScheduleKind};
use crate::store::{Result, Timer, write_atomic};

pub const FILE_NAME: &str = "settings.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiLang {
    #[default]
    Ko,
    Ja,
    Zh,
    En,
}

/// 선호 순서대로 처음 지원하는 언어. 하나도 없으면 영어.
pub fn first_supported(tags: impl IntoIterator<Item = String>) -> UiLang {
    tags.into_iter()
        .find_map(|tag| {
            let primary = tag.split(['-', '_']).next()?.to_ascii_lowercase();
            match primary.as_str() {
                "ko" => Some(UiLang::Ko),
                "ja" => Some(UiLang::Ja),
                "zh" => Some(UiLang::Zh),
                "en" => Some(UiLang::En),
                _ => None,
            }
        })
        .unwrap_or(UiLang::En)
}

/// 창 닫기(X) 동작.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    /// 트레이로 숨기고 스케줄러는 계속.
    #[default]
    Tray,
    /// 앱 종료.
    Quit,
}

/// 알림 방식. 어떤 알림(알림 전용 발화·실패·missed)이 어느 방식으로 나가는지는 GUI(N12c)가 정한다.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    clap::ValueEnum,
    schemars::JsonSchema,
)]
#[value(rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum NotifyMethod {
    /// 상단 HUD 배너.
    Banner,
    /// 화면 테두리 글로우.
    EdgeGlow,
    /// OS 토스트.
    OsToast,
    /// 앱 팝업.
    AppPopup,
}

pub type Methods = BTreeSet<NotifyMethod>;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    clap::ValueEnum,
    schemars::JsonSchema,
)]
#[value(rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum AlertTone {
    Ding,
    #[default]
    Standard,
    #[value(name = "code102", alias = "siren")]
    #[serde(rename = "code102", alias = "siren")]
    Code102,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    clap::ValueEnum,
    schemars::JsonSchema,
)]
#[value(rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum AlertScreen {
    #[default]
    Auto,
    Popup,
    Red,
    Channels,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    clap::ValueEnum,
    schemars::JsonSchema,
)]
#[value(rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Volume {
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertStyle {
    pub tone: AlertTone,
    pub screen: AlertScreen,
    pub volume: Volume,
}

impl AlertStyle {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn effective_screen(self) -> AlertScreen {
        match (self.screen, self.tone) {
            (AlertScreen::Auto, AlertTone::Ding) => AlertScreen::Popup,
            (AlertScreen::Auto, AlertTone::Standard) => AlertScreen::Channels,
            (AlertScreen::Auto, AlertTone::Code102) => AlertScreen::Red,
            (screen, _) => screen,
        }
    }
}

/// 타이머 종류 하나의 알림 설정.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KindNotify {
    pub sound: bool,
    pub methods: Methods,
    #[serde(skip_serializing_if = "AlertStyle::is_default")]
    pub alert: AlertStyle,
}

impl KindNotify {
    pub fn uses(&self, method: NotifyMethod) -> bool {
        match self.alert.effective_screen() {
            AlertScreen::Popup | AlertScreen::Red => method == NotifyMethod::AppPopup,
            _ => self.methods.contains(&method),
        }
    }
}

impl Default for KindNotify {
    /// N12 이전 동작: OS 토스트(시스템 알림음 포함, 결정 9) + 앱 팝업.
    fn default() -> Self {
        KindNotify {
            sound: true,
            alert: AlertStyle::default(),
            methods: [NotifyMethod::OsToast, NotifyMethod::AppPopup].into(),
        }
    }
}

/// 종류별 알림 기본값. `interval`은 반복 타이머다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KindDefaults {
    pub countdown: KindNotify,
    pub interval: KindNotify,
    pub alarm: KindNotify,
}

impl KindDefaults {
    pub fn for_kind(&self, kind: ScheduleKind) -> &KindNotify {
        match kind {
            ScheduleKind::Countdown => &self.countdown,
            ScheduleKind::Interval => &self.interval,
            ScheduleKind::Alarm => &self.alarm,
        }
    }

    pub fn for_schedule(&self, s: &Schedule) -> &KindNotify {
        self.for_kind(s.kind())
    }
}

/// 타이머별 알림 오버라이드(`store::Timer::notify`). `None`인 항목은 종류 기본값을 따른다.
/// 명령 승인 해시(F15)에 들어가지 않는다: 무엇을 실행하는지가 아니라 어떻게 알리는지라서다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyOverride {
    /// 알림 본문. 종류별 기본값이나 명령에는 포함하지 않는다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub methods: Option<Methods>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alert: Option<AlertStyle>,
}

impl NotifyOverride {
    /// 오버라이드가 없음 = 저장하지 않는다(이전 `timers.json`과 바이트 단위로 같게).
    pub fn is_empty(&self) -> bool {
        self.message.is_none() && !self.has_custom_alert()
    }

    pub fn has_custom_alert(&self) -> bool {
        self.sound.is_some() || self.methods.is_some() || self.alert.is_some()
    }

    pub fn set_message(&mut self, text: &str) -> std::result::Result<(), &'static str> {
        let text = text.trim();
        if text.chars().count() > 200 || text.chars().any(char::is_control) {
            return Err("알림 메시지는 제어 문자 없이 한 줄로 200자까지 입력하세요");
        }
        self.message = (!text.is_empty()).then(|| text.to_owned());
        Ok(())
    }

    pub fn resolve(&self, base: &KindNotify) -> KindNotify {
        KindNotify {
            sound: self.sound.unwrap_or(base.sound),
            // 이전 버전에서 직접 정한 알림 방식은 새 기본 경보가 덮어쓰지 않는다.
            alert: self.alert.unwrap_or(if self.methods.is_some() {
                AlertStyle::default()
            } else {
                base.alert
            }),
            methods: self.methods.clone().unwrap_or_else(|| base.methods.clone()),
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub language: UiLang,
    pub close_action: CloseAction,
    /// 끝난 단발 타이머의 "다시 시작(재사용)" 버튼을 보일지. GUI가 읽는다. `Store::reuse`는 이 값을
    /// 보지 않는다(재사용은 승인을 해제할 뿐이라 보안 게이트가 아니다).
    pub reuse_finished: bool,
    pub notify: KindDefaults,
    /// 외부 CLI·MCP 명령 타이머 등록 시 독립 승인 팝업(UC-24)을 자동으로 열지 여부(기본 true, N14).
    /// GUI만 읽는다. 끄더라도 메인 창 목록의 수동 승인은 그대로다(승인 게이트 자체는 바뀌지 않음).
    #[serde(default = "default_true", alias = "auto_approval_popup")]
    pub auto_approval_popup: bool,
    /// 파일에 명시된 작동 모드. 적용할 모드는 `effective_mode`로 구한다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    /// 첫 사용 가이드를 끝냈거나 건너뛴 모드.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guide_seen: Vec<Mode>,
    /// 알 수 없는 최상위 필드(보존).
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: UiLang::Ko,
            close_action: CloseAction::default(),
            reuse_finished: true,
            notify: KindDefaults::default(),
            auto_approval_popup: true,
            mode: None,
            guide_seen: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl Settings {
    /// 종류와 개별 오버라이드를 합쳐 실제 적용할 알림을 해석한다.
    pub fn notify_for_kind(&self, kind: ScheduleKind, ov: &NotifyOverride) -> KindNotify {
        ov.resolve(self.notify.for_kind(kind))
    }

    /// 타이머 하나에 실제로 적용할 알림: 종류 기본값 위에 타이머 오버라이드.
    pub fn notify_for(&self, timer: &Timer) -> KindNotify {
        self.notify_for_kind(timer.schedule.kind(), &timer.notify)
    }
}

/// `load` 결과. `error`가 있으면 `settings`는 기본값이고 파일은 그대로다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub settings: Settings,
    pub error: Option<String>,
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// 적용할 작동 모드와 경고. 명시된 값이 항상 이긴다. 설정을 읽지 못했으면 `local`(오류는
/// `Loaded::error`가 이미 전한다). 값이 없으면 `managed.sqlite` → `client`, `server/server.sqlite` →
/// `server`, 둘 다 있으면 `local` + 경고(자동으로 고르지 않는다), 없으면 `local`.
pub fn effective_mode(dir: &Path, loaded: &Loaded) -> (Mode, Option<String>) {
    if loaded.error.is_some() {
        return (Mode::Local, None);
    }
    if let Some(m) = loaded.settings.mode {
        return (m, None);
    }
    match (
        dir.join("managed.sqlite").is_file(),
        dir.join("server").join("server.sqlite").is_file(),
    ) {
        (true, true) => (
            Mode::Local,
            Some("클라이언트와 서버 데이터가 모두 있어 모드를 정할 수 없음: local로 시작함(설정에서 선택)".into()),
        ),
        (true, false) => (Mode::Client, None),
        (false, true) => (Mode::Server, None),
        (false, false) => (Mode::Local, None),
    }
}

fn read(dir: &Path) -> std::result::Result<Option<Settings>, String> {
    let p = path(dir);
    match fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| format!("{} 파싱 실패: {e}", p.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} 읽기 실패: {e}", p.display())),
    }
}

/// 설정 읽기. 실패해도 기본값으로 계속하고 오류를 돌려준다(파일은 바꾸지 않음).
pub fn load(dir: &Path) -> Loaded {
    match read(dir) {
        Ok(s) => Loaded {
            settings: s.unwrap_or_else(|| Settings {
                language: first_supported(sys_locale::get_locales()),
                ..Default::default()
            }),
            error: None,
        },
        Err(e) => Loaded {
            settings: Settings::default(),
            error: Some(e),
        },
    }
}

/// `mode`의 첫 사용 가이드를 끝냈다고 기록한다. 읽을 수 없는 설정은 옮기거나 덮어쓰지 않는다.
pub fn mark_guide_seen(dir: &Path, mode: Mode) -> Result<()> {
    let Loaded {
        mut settings,
        error,
    } = load(dir);
    if error.is_some() || settings.guide_seen.contains(&mode) {
        return Ok(());
    }
    settings.guide_seen.push(mode);
    save(dir, &settings)
}

/// 원자적 저장. 대상 디렉터리가 없으면 먼저 만들고, 기존 파일을 파싱할 수 없으면
/// `settings.json.bad-<unix ms>`로 옮겨 보존한다.
pub fn save(dir: &Path, s: &Settings) -> Result<()> {
    fs::create_dir_all(dir)?;
    let p = path(dir);
    if p.exists() && read(dir).is_err() {
        let ms = jiff::Timestamp::now().as_millisecond();
        fs::rename(&p, dir.join(format!("{FILE_NAME}.bad-{ms}")))?;
    }
    write_atomic(&p, &serde_json::to_vec_pretty(s)?)
}
