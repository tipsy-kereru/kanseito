//! 시스템 트레이 상주·3상태 아이콘·네이티브 우클릭 메뉴(N12 요구 1, UC-22).
//!
//! - 우선순위: **실패 정지 > 승인 대기 > 평소**
//! - 메뉴: `열기` / `설정…` / 구분선 / `종료`
//! - 좌클릭·더블클릭 → `TrayCmd::Open`
//! - Windows/macOS 컴파일 호환, 그 외 OS에서는 안전한 no-op.

use crate::ui::hud::i18n as tr;
use jiff::Zoned;
use kanseito::model::{PauseReason, Phase};
use kanseito::store::Timers;

use super::model::Done;

#[cfg(any(windows, target_os = "macos"))]
use futures::channel::mpsc::{UnboundedReceiver, unbounded};

/// 트레이 아이콘 상태 3종(우선순위: Failed > Pending > Normal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayState {
    Normal,
    Pending,
    Failed,
}

/// 트레이에서 메인 앱으로 전달하는 명령.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCmd {
    Open,
    /// `server` 모드에서만: 서버 관제창 열기/앞으로.
    Console,
    Settings,
    Quit,
}

#[cfg(any(windows, target_os = "macos", test))]
const PNG_NORMAL: &[u8] = include_bytes!("../../assets/icons/tray-32.png");
#[cfg(any(windows, target_os = "macos", test))]
const PNG_PENDING: &[u8] = include_bytes!("../../assets/icons/tray-pending-32.png");
#[cfg(any(windows, target_os = "macos", test))]
const PNG_FAILED: &[u8] = include_bytes!("../../assets/icons/tray-failed-32.png");

/// 타이머 목록에서 트레이 상태(우선순위: 실패 정지 > 승인 대기 > 평소)와 툴팁을 계산한다.
/// N12B-R1-4: 끝난 단발 타이머(완료/missed)는 `active` 집계에서 제외한다.
pub fn compute_tray_state(timers: &Timers, now: &Zoned) -> (TrayState, String) {
    let mut failed = 0usize;
    let mut pending = 0usize;
    let mut active = 0usize;
    for t in timers.values() {
        if super::model::done(t, now) != Done::No {
            continue;
        }
        match t.state.phase {
            Phase::Paused(PauseReason::Failed) => failed += 1,
            Phase::Pending => pending += 1,
            // PIN을 다 써서 다음 회차가 없다(행·CLI의 "PIN 추가 필요"). 활성으로 세지 않는다.
            Phase::Active if t.pin_held() => {}
            Phase::Active | Phase::Running | Phase::Retrying(_) => active += 1,
            Phase::Paused(PauseReason::User) => {}
        }
    }
    if failed > 0 {
        (TrayState::Failed, tr::tray_failed(failed))
    } else if pending > 0 {
        (TrayState::Pending, tr::tray_pending(pending))
    } else {
        (TrayState::Normal, tr::tray_active(active))
    }
}

#[cfg(any(windows, target_os = "macos", test))]
fn decode_rgba(png: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::load_from_memory(png)
        .map_err(tr::png_error)?
        .to_rgba8();
    let (w, h) = img.dimensions();
    Ok((img.into_raw(), w, h))
}

#[cfg(any(windows, target_os = "macos"))]
mod imp {
    use super::*;
    use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    pub struct TrayController {
        tray: TrayIcon,
        icons: [Icon; 3],
        open_item: MenuItem,
        console_item: Option<MenuItem>,
        settings_item: MenuItem,
        quit_item: MenuItem,
        language: tr::UiLang,
        last_state: TrayState,
        last_tooltip: String,
    }

    fn load_icon(png: &[u8]) -> Result<Icon, String> {
        let (rgba, w, h) = decode_rgba(png)?;
        Icon::from_rgba(rgba, w, h).map_err(tr::icon_error)
    }

    fn icon_idx(state: TrayState) -> usize {
        match state {
            TrayState::Normal => 0,
            TrayState::Pending => 1,
            TrayState::Failed => 2,
        }
    }

    impl TrayController {
        /// 메인 이벤트 루프 스레드(GPUI `application().run` 내부)에서 생성한다.
        pub fn new(
            initial_state: TrayState,
            initial_tooltip: &str,
            server: bool,
        ) -> Result<(Self, UnboundedReceiver<TrayCmd>), String> {
            let icons = [
                load_icon(PNG_NORMAL)?,
                load_icon(PNG_PENDING)?,
                load_icon(PNG_FAILED)?,
            ];

            let open_item = MenuItem::new(tr::open(), true, None);
            let settings_item = MenuItem::new(tr::tray_settings(), true, None);
            let quit_item = MenuItem::new(tr::tray_quit(), true, None);
            let console_item = server.then(|| MenuItem::new(tr::tray_console(), true, None));
            let open_id: MenuId = open_item.id().clone();
            let console_id: Option<MenuId> = console_item.as_ref().map(|i| i.id().clone());
            let settings_id: MenuId = settings_item.id().clone();
            let quit_id: MenuId = quit_item.id().clone();

            let menu = Menu::new();
            menu.append(&open_item).map_err(tr::menu_error)?;
            if let Some(item) = &console_item {
                menu.append(item).map_err(tr::menu_error)?;
            }
            menu.append(&settings_item).map_err(tr::menu_error)?;
            menu.append(&PredefinedMenuItem::separator())
                .map_err(tr::separator_error)?;
            menu.append(&quit_item).map_err(tr::menu_error)?;

            let (tx, rx) = unbounded::<TrayCmd>();
            let tx_menu = tx.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
                let cmd = if event.id == open_id {
                    Some(TrayCmd::Open)
                } else if console_id.as_ref() == Some(&event.id) {
                    Some(TrayCmd::Console)
                } else if event.id == settings_id {
                    Some(TrayCmd::Settings)
                } else if event.id == quit_id {
                    Some(TrayCmd::Quit)
                } else {
                    None
                };
                if let Some(c) = cmd {
                    let _ = tx_menu.unbounded_send(c);
                }
            })));

            let tx_tray = tx;
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    let _ = tx_tray.unbounded_send(TrayCmd::Open);
                }
                _ => {}
            }));

            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip(initial_tooltip)
                .with_icon(icons[icon_idx(initial_state)].clone())
                .build()
                .map_err(tr::tray_build_error)?;

            Ok((
                TrayController {
                    tray,
                    icons,
                    open_item,
                    console_item,
                    settings_item,
                    quit_item,
                    language: tr::lang(),
                    last_state: initial_state,
                    last_tooltip: initial_tooltip.to_string(),
                },
                rx,
            ))
        }

        pub fn update(&mut self, state: TrayState, tooltip: &str) {
            if self.last_state != state {
                let _ = self
                    .tray
                    .set_icon(Some(self.icons[icon_idx(state)].clone()));
                self.last_state = state;
            }
            let changed = self.language != tr::lang();
            if changed {
                self.language = tr::lang();
                self.open_item.set_text(tr::open());
                if let Some(item) = &self.console_item {
                    item.set_text(tr::tray_console());
                }
                self.settings_item.set_text(tr::tray_settings());
                self.quit_item.set_text(tr::tray_quit());
            }
            if changed || self.last_tooltip != tooltip {
                let _ = self.tray.set_tooltip(Some(tooltip));
                self.last_tooltip = tooltip.to_string();
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use super::*;
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};

    pub struct TrayController;

    impl TrayController {
        pub fn new(
            _initial_state: TrayState,
            _initial_tooltip: &str,
            _server: bool,
        ) -> Result<(Self, UnboundedReceiver<TrayCmd>), String> {
            let (_tx, rx) = unbounded();
            Ok((TrayController, rx))
        }

        pub fn update(&mut self, _state: TrayState, _tooltip: &str) {}
    }
}

pub use imp::TrayController;

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;
    use kanseito::model::TimerState;
    use kanseito::schedule::Schedule;
    use kanseito::store::Timer;

    fn mk_timer(phase: Phase) -> Timer {
        Timer {
            title: "t".into(),
            schedule: Schedule::Interval { secs: 60 },
            command: None,
            state: TimerState {
                phase,
                command: None,
                approved: None,
                running: 0,
                failures: 0,
                retry_wait: 0,
                last: None,
            },
            created_at: Timestamp::now(),
            last_due: None,
            retry_at: None,
            approved_at: None,
            pin_left: None,
            notify: Default::default(),
        }
    }

    #[test]
    fn tray_state_priority_failed_over_pending_over_normal() {
        let now = Zoned::now();
        let mut map = Timers::new();
        assert_eq!(
            compute_tray_state(&map, &now),
            (TrayState::Normal, "kanseito · 활성 0".into())
        );

        map.insert("t1".into(), mk_timer(Phase::Active));
        map.insert("t2".into(), mk_timer(Phase::Running));
        map.insert("t3".into(), mk_timer(Phase::Paused(PauseReason::User)));
        assert_eq!(
            compute_tray_state(&map, &now),
            (TrayState::Normal, "kanseito · 활성 2".into())
        );

        map.insert("t4".into(), mk_timer(Phase::Pending));
        assert_eq!(
            compute_tray_state(&map, &now),
            (TrayState::Pending, "kanseito · 승인 대기 1".into())
        );

        map.insert("t5".into(), mk_timer(Phase::Paused(PauseReason::Failed)));
        assert_eq!(
            compute_tray_state(&map, &now),
            (TrayState::Failed, "kanseito · 실패 정지 1".into())
        );
    }

    #[test]
    fn tray_active_excludes_pin_held_timers() {
        let now = Zoned::now();
        let mut held = mk_timer(Phase::Active);
        held.pin_left = Some(0);
        let mut left = mk_timer(Phase::Active);
        left.pin_left = Some(1);
        let mut map = Timers::new();
        map.insert("held".into(), held);
        map.insert("left".into(), left);
        assert_eq!(
            compute_tray_state(&map, &now),
            (TrayState::Normal, "kanseito · 활성 1".into())
        );
    }

    #[test]
    fn tray_state_excludes_completed_and_missed_one_shot_timers() {
        use jiff::SignedDuration;
        use kanseito::model::Outcome;

        let now = Zoned::now();
        let past = now.timestamp() - SignedDuration::from_secs(120);
        let mut completed = mk_timer(Phase::Active);
        completed.schedule = Schedule::Countdown { secs: 10 };
        completed.created_at = past;
        completed.last_due = Some(past + SignedDuration::from_secs(10));
        completed.state.last = Some(Outcome::Notified);

        let mut missed = mk_timer(Phase::Active);
        missed.schedule = Schedule::Countdown { secs: 10 };
        missed.created_at = past;
        missed.last_due = Some(past + SignedDuration::from_secs(10));
        missed.state.last = None;

        let mut map = Timers::new();
        map.insert("done1".into(), completed);
        map.insert("miss1".into(), missed);
        assert_eq!(
            compute_tray_state(&map, &now),
            (TrayState::Normal, "kanseito · 활성 0".into())
        );

        // 실행 중인 일반 타이머 1개를 추가하면 끝난 2개를 제외한 1만 집계.
        map.insert("live1".into(), mk_timer(Phase::Active));
        assert_eq!(
            compute_tray_state(&map, &now),
            (TrayState::Normal, "kanseito · 활성 1".into())
        );
    }

    #[test]
    fn embedded_tray_pngs_decode_as_32x32_rgba() {
        for png in [PNG_NORMAL, PNG_PENDING, PNG_FAILED] {
            let (rgba, w, h) = decode_rgba(png).unwrap();
            assert_eq!((w, h), (32, 32));
            assert_eq!(rgba.len(), 32 * 32 * 4);
        }
    }

    #[test]
    fn tray_snapshot_uses_foreground_language_at_delivery() {
        use tr::UiLang::*;

        let timers = std::thread::spawn(|| {
            let mut map = Timers::new();
            map.insert("t1".into(), mk_timer(Phase::Active));
            map
        })
        .join()
        .unwrap();
        let now = Zoned::now();
        for (lang, label) in [(Ja, "作動中"), (Zh, "运行中"), (En, "ACTIVE"), (Ko, "활성")]
        {
            tr::activate(lang);
            assert_eq!(
                compute_tray_state(&timers, &now),
                (TrayState::Normal, format!("kanseito · {label} 1"))
            );
        }
    }

    #[test]
    fn changing_locale_relabels_the_same_tray_counts() {
        let now = Zoned::now();
        for (language, _, _) in tr::LANGUAGES {
            tr::activate(language);
            let i = language as usize;
            let mut map = Timers::new();
            assert_eq!(
                compute_tray_state(&map, &now).1,
                format!("kanseito · {} 0", ["활성", "作動中", "运行中", "ACTIVE"][i])
            );
            map.insert("t1".into(), mk_timer(Phase::Pending));
            assert_eq!(
                compute_tray_state(&map, &now).1,
                format!(
                    "kanseito · {} 1",
                    ["승인 대기", "承認待ち", "待批", "PENDING"][i]
                )
            );
            map.insert("t2".into(), mk_timer(Phase::Paused(PauseReason::Failed)));
            assert_eq!(
                compute_tray_state(&map, &now).1,
                format!(
                    "kanseito · {} 1",
                    ["실패 정지", "異常停止", "异常", "FAILED"][i]
                )
            );
        }
        tr::activate(tr::UiLang::Ko);
    }
}
