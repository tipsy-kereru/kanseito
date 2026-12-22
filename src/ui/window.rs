//! 메인 창(N10b HUD: 헤더·목록·상세·이력·완료 보드·축소 창),
//! HUD 대화상자·알림·발화 팝업(N10c: UC-03~07, UC-10~11),
//! 트레이·설정·재사용·시간 피커·밀리초·프레임리스 HUD(N12b: UC-16~18, UC-22, #8~#10).
//! #9: 포커스 상실(`!is_window_active`)로는 멈추지 않으며, 숨김(트레이/`!IsWindowVisible`)·최소화(`IsIconic`)일 때만
//! 저장소 재읽기와 모션·고빈도 틱을 멈추고 다시 보이면 즉시 갱신한다.

pub(super) mod managed;

use crate::ui::hud::i18n as tr;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{Receiver, UnboundedReceiver};
use gpui::prelude::*;
use gpui::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, Div, Entity, FocusHandle, IntoElement,
    KeyBinding, KeyDownEvent, ParentElement, Render, Role, Styled, Subscription, Task,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea,
    WindowDecorations, WindowKind, WindowOptions, actions, div, point, px, size,
};
use gpui_component::Root;
use gpui_component::scroll::ScrollableElement;
use jiff::{Timestamp, Zoned};
// Windows HWND 조회(`hwnd_of`)·macOS NSView 조회(`with_ns_window`)에서만 쓴다.
use kanseito::gif::THEME_NAMES;
use kanseito::local_pin::{self, Alert};
use kanseito::mode::{Mode, Notice as ModeNotice};
use kanseito::model::Phase;
use kanseito::network::{Slot, client::Status};
use kanseito::scheduler::{FIRED_BODY, Notice, NoticeKind};
use kanseito::settings::{self, CloseAction, Settings};
use kanseito::store::{HistoryEntry, Store, Timer, Timers};
#[cfg(any(windows, target_os = "macos"))]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::guide::{self, Place, Target};
use super::hud::debug_notify;
use super::hud::dialogs::{
    ApprovalActionFn, ApprovalPopupAction, ApprovalPopupItem, ApprovalPopupView, ApproveState,
    ClearDoneConfirmState, DeleteConfirmState, HudFormView, NoticeData, PopupError, PopupView,
    QuitConfirmState, SettingsDialogView, approve_now, render_approve_dialog,
    render_clear_done_dialog, render_delete_dialog, render_quit_dialog,
};
use super::hud::fonts::{HudText, HudType, mixed};
use super::hud::logic::{
    ALERT_H, ALERT_W, APPROVAL_POPUP_H, APPROVAL_POPUP_TOP_OFFSET, APPROVAL_POPUP_W, BANNER_H,
    BANNER_SLOT_GAP, BANNER_TOP_OFFSET, BANNER_W, BannerSlotTable, COMPACT_HEADER_WIDTH,
    COMPACT_WIDTH, CloseOutcome, MAIN_H, MAIN_W, MAX_BANNER_SLOTS, MINIBAR_H, MINIBAR_TOP_OFFSET,
    MINIBAR_W, NotifyDispatch, PendingPopupTracker, clear_done_counts, needs_quit_confirm,
    pending_approval_hash, resolve_close_action, resolve_notify_dispatch,
    should_auto_open_finished, sort_finished_recent_first, window_live_gate,
};
use super::hud::overlays::{BannerView, EdgeGlowView, MiniBarView};
use super::hud::parts::{
    HudButton, HudDialogFrame, HudIcon, HudIconButton, HudNotice, HudWinCtrlButton, NoticeTone,
    hazard, seg7, standby_dial, window_border,
};
use super::hud::pin::{
    DoneFn, MuteFn, PIN_H, PIN_W, PinAlertView, PinItem, PinMode, PinPlan, PinSetupView,
};
use super::hud::theme::{HudTheme, dim};
use super::hud::views::{
    ActionFn, DetailView, FinishedView, HotFn, MainAction, NavKey, RowView, key_nav, origin_tag,
    render_history, step_selection,
};
use super::model::{self, Done, Kind};
use super::runtime::{self, Runtime};
use super::sound::{self, SoundCue};
use super::tray::{TrayCmd, TrayController, compute_tray_state};

const REFRESH: Duration = Duration::from_millis(500);
/// 상세 이력 패널에 보이는 최근 이력 수.
const HISTORY_SHOWN: usize = 30;

actions!(hud_modal, [ModalTab, ModalTabPrev, ModalEscape]);
const MODAL_CONTEXT: &str = "HudModal";

/// 데이터 폴더·테마 폴더는 시작 시 한 번 정한다(렌더마다 env를 읽지 않음).
#[derive(Clone)]
pub struct Ctx {
    pub store: Store,
    pub theme: PathBuf,
}

impl Ctx {
    fn gif_path(&self, name: &str) -> PathBuf {
        self.theme.join(format!("{name}.gif"))
    }
}

/// 백그라운드에서 읽은 저장소 스냅샷.
struct Snapshot {
    timers: Result<Timers, String>,
    history: Vec<HistoryEntry>,
    have_gif: [bool; 6],
}

fn snapshot(ctx: &Ctx, history_for: Option<&str>) -> Snapshot {
    let timers = ctx.store.list(Timestamp::now()).map_err(|e| e.to_string());
    let history = history_for
        .and_then(|id| {
            let all = ctx.store.history().ok()?;
            let mut v: Vec<_> = all.into_iter().filter(|e| e.timer == id).collect();
            v.reverse();
            v.truncate(HISTORY_SHOWN);
            Some(v)
        })
        .unwrap_or_default();
    Snapshot {
        timers,
        history,
        have_gif: THEME_NAMES.map(|n| ctx.gif_path(n).is_file()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewMode {
    Hud,
    History,
    Finished,
}

enum Modal {
    Form(Entity<HudFormView>),
    Approve(ApproveState),
    DeleteConfirm(DeleteConfirmState),
    ClearDoneConfirm(ClearDoneConfirmState),
    QuitConfirm(QuitConfirmState),
    Settings(Entity<SettingsDialogView>),
    Pin(Entity<PinSetupView>),
}

impl Modal {
    fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        match self {
            Modal::Form(f) => f.read(cx).focus_order(cx),
            Modal::Approve(a) => a.focus_order(),
            Modal::DeleteConfirm(d) => d.focus_order(),
            Modal::ClearDoneConfirm(c) => c.focus_order(),
            Modal::QuitConfirm(q) => q.focus_order(),
            Modal::Settings(s) => s.read(cx).focus_order(cx),
            Modal::Pin(p) => p.read(cx).focus_order(cx),
        }
    }

    /// 아래 모달이 다시 맨 위로 드러날 때 안전한 중립 포커스를 복원한다.
    fn safe_focus(&self, cx: &App) -> FocusHandle {
        match self {
            Modal::Form(f) => f.read(cx).cancel_focus().clone(),
            Modal::Approve(a) => a.close_focus.clone(),
            Modal::DeleteConfirm(d) => d.cancel_focus.clone(),
            Modal::ClearDoneConfirm(c) => c.cancel_focus.clone(),
            Modal::QuitConfirm(q) => q.cancel_focus.clone(),
            Modal::Settings(s) => s.read(cx).cancel_focus().clone(),
            Modal::Pin(p) => p.read(cx).cancel_focus().clone(),
        }
    }
}

struct NoticeItem {
    seq: u64,
    data: NoticeData,
    _timer: Task<()>,
}

const MAX_NOTICES: usize = 4;

type SharedTray = Rc<RefCell<Option<TrayController>>>;
type SharedSettings = Rc<RefCell<Settings>>;
type SharedMiniBar = Rc<RefCell<Option<AnyWindowHandle>>>;
type SharedMainSlot = Rc<RefCell<Option<Entity<Main>>>>;

#[derive(Default)]
enum ApprovalPopupSlot {
    #[default]
    Closed,
    Opening,
    Open {
        window: AnyWindowHandle,
        view: Entity<ApprovalPopupView>,
    },
}

struct ApprovalPopupInner {
    tracker: PendingPopupTracker,
    slot: ApprovalPopupSlot,
    closing: bool,
}

/// N14 Option A: 시작(콜드 스타트)·유휴 2초 감시·`Main`·독립 승인 팝업이 함께 쓰는 단일 팝업 컨트롤러.
#[derive(Clone)]
struct SharedApprovalPopup {
    store: Store,
    tray: SharedTray,
    main_slot: SharedMainSlot,
    settings: SharedSettings,
    inner: Rc<RefCell<ApprovalPopupInner>>,
}

impl SharedApprovalPopup {
    fn new(
        store: Store,
        tray: SharedTray,
        main_slot: SharedMainSlot,
        settings: SharedSettings,
    ) -> Self {
        SharedApprovalPopup {
            store,
            tray,
            main_slot,
            settings,
            inner: Rc::new(RefCell::new(ApprovalPopupInner {
                tracker: PendingPopupTracker::new(),
                slot: ApprovalPopupSlot::Closed,
                closing: false,
            })),
        }
    }

    fn seed_on_startup(
        &self,
        timers: &Timers,
        startup_now: Timestamp,
        auto_approval_popup: bool,
        cx: &mut App,
    ) {
        self.inner
            .borrow_mut()
            .tracker
            .seed_on_startup(timers, startup_now, auto_approval_popup);
        self.sync_window(timers, cx);
    }

    fn mark_seen_only(&self, id: &str, hash: &str) -> bool {
        self.inner.borrow_mut().tracker.mark_seen(id, hash)
    }

    fn sync_from_timers(&self, timers: &Timers, auto_approval_popup: bool, cx: &mut App) {
        self.inner
            .borrow_mut()
            .tracker
            .sync_timers(timers, auto_approval_popup);
        self.sync_window(timers, cx);
    }

    fn reconcile(&self, timers: &Timers, cx: &mut App) {
        self.inner.borrow_mut().tracker.reconcile(timers);
        self.sync_window(timers, cx);
    }

    fn set_auto_approval_popup(&self, enabled: bool, timers: &Timers, cx: &mut App) {
        self.inner
            .borrow_mut()
            .tracker
            .set_auto_approval_popup(enabled, timers);
        self.sync_window(timers, cx);
    }

    fn close(&self, cx: &mut App) {
        let win = {
            let mut inner = self.inner.borrow_mut();
            inner.closing = true;
            match std::mem::replace(&mut inner.slot, ApprovalPopupSlot::Closed) {
                ApprovalPopupSlot::Open { window, .. } => Some(window),
                ApprovalPopupSlot::Closed | ApprovalPopupSlot::Opening => None,
            }
        };
        if let Some(window) = win {
            let _ = window.update(cx, |_, w, _| w.remove_window());
        }
    }

    fn notify_main_reload(&self, cx: &mut App) {
        if let Some(main_ent) = self.main_slot.borrow().clone() {
            cx.defer(move |cx| {
                main_ent.update(cx, |m, cx| {
                    if m.live {
                        m.reload(cx);
                    }
                });
            });
        }
    }

    fn sound_for_display(&self, cx: &App) {
        let mut inner = self.inner.borrow_mut();
        let ApprovalPopupSlot::Open { view, .. } = &inner.slot else {
            return;
        };
        let (id, hash) = view.read(cx).item_key();
        if let Ok(Some(timer)) = self.store.get(id, Timestamp::now())
            && let Some(sound_on) =
                inner
                    .tracker
                    .approval_sound_on_display(id, hash, &timer, &self.settings.borrow())
        {
            sound::handle_event(SoundCue::Approval, sound_on);
        }
    }

    fn sync_window(&self, timers: &Timers, cx: &mut App) {
        let open_windows = cx.windows();
        let mut to_close: Option<AnyWindowHandle> = None;
        let mut open_req: Option<(ApprovalPopupItem, usize)> = None;
        let mut existing: Option<(AnyWindowHandle, Entity<ApprovalPopupView>)> = None;
        let (active, queue_len) = {
            let mut inner = self.inner.borrow_mut();
            if inner.closing {
                return;
            }
            if let ApprovalPopupSlot::Open { window, .. } = &inner.slot
                && !open_windows.contains(window)
            {
                inner.slot = ApprovalPopupSlot::Closed;
            }
            let active = inner.tracker.active_item().cloned();
            let queue_len = inner.tracker.queue_len();
            match &inner.slot {
                ApprovalPopupSlot::Opening => return,
                ApprovalPopupSlot::Open { window, view } => {
                    existing = Some((*window, view.clone()));
                }
                ApprovalPopupSlot::Closed => {
                    if let Some((ref id, _)) = active
                        && let Some(item) = timers.get(id).and_then(|t| {
                            ApprovalPopupItem::from_timer(
                                id.clone(),
                                t,
                                self.store.dir().to_path_buf(),
                            )
                        })
                    {
                        inner.slot = ApprovalPopupSlot::Opening;
                        open_req = Some((item, queue_len));
                    }
                }
            }
            (active, queue_len)
        };

        if let Some((item, qlen)) = open_req {
            self.open_popup_window(item, qlen, cx);
            return;
        }

        if let Some((window, view)) = existing {
            let (has_err, cur_id, cur_hash, cur_q) = {
                let v = view.read(cx);
                let (id, hash) = v.item_key();
                (
                    v.has_error_banner(),
                    id.to_string(),
                    hash.to_string(),
                    v.queue_total(),
                )
            };
            // F12 해시 불일치 배너 표시 중에는 사용자가 닫기·재확인할 때까지 창을 유지한다(타이머가 사라지면 닫음).
            if has_err
                && timers
                    .get(&cur_id)
                    .is_some_and(|t| t.state.phase == Phase::Pending)
            {
                if queue_len > 0 && cur_q != queue_len {
                    view.update(cx, |v, cx| v.set_queue_total(queue_len, cx));
                }
                return;
            }
            match active {
                Some((id, hash)) => {
                    if cur_id == id && cur_hash == hash {
                        if cur_q != queue_len {
                            view.update(cx, |v, cx| v.set_queue_total(queue_len, cx));
                        }
                    } else if let Some(item) = timers.get(&id).and_then(|t| {
                        ApprovalPopupItem::from_timer(id.clone(), t, self.store.dir().to_path_buf())
                    }) {
                        view.update(cx, |v, cx| v.set_item(item, queue_len, cx));
                        self.sound_for_display(cx);
                    } else {
                        self.inner.borrow_mut().slot = ApprovalPopupSlot::Closed;
                        to_close = Some(window);
                    }
                }
                None => {
                    self.inner.borrow_mut().slot = ApprovalPopupSlot::Closed;
                    to_close = Some(window);
                }
            }
        }

        if let Some(window) = to_close {
            let _ = window.update(cx, |_, w, _| w.remove_window());
        }
    }

    fn open_popup_window(&self, initial_item: ApprovalPopupItem, initial_q: usize, cx: &mut App) {
        let vis = primary_work_bounds(cx);
        let x = vis.origin.x + ((vis.size.width - px(APPROVAL_POPUP_W)) / 2.0).max(px(0.));
        let max_y_off = (vis.size.height.as_f32() - APPROVAL_POPUP_H).max(12.0);
        let y_off = APPROVAL_POPUP_TOP_OFFSET.clamp(12.0, max_y_off);
        let y = vis.origin.y + px(y_off);
        let bounds = Bounds::new(
            point(x, y),
            size(px(APPROVAL_POPUP_W), px(APPROVAL_POPUP_H)),
        );

        #[cfg(windows)]
        let titlebar = Some(TitlebarOptions {
            title: Some("kanseito approval".into()),
            appears_transparent: true,
            traffic_light_position: None,
        });
        #[cfg(not(windows))]
        let titlebar = None;

        let ctrl_build = self.clone();
        let ctrl_open = self.clone();
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_decorations: Some(WindowDecorations::Client),
                kind: WindowKind::PopUp,
                focus: false,
                show: true,
                is_resizable: false,
                is_minimizable: false,
                is_movable: true,
                titlebar,
                ..Default::default()
            },
            move |window, cx| {
                configure_approval_popup_window(window);
                let (closing, latest_active, latest_q) = {
                    let inner = ctrl_build.inner.borrow();
                    (
                        inner.closing,
                        inner.tracker.active_item().cloned(),
                        inner.tracker.queue_len(),
                    )
                };
                let (item, qlen, should_abort) = if closing {
                    (initial_item, 1, true)
                } else if let Some((id, hash)) = latest_active {
                    let fresh = ctrl_build
                        .store
                        .get(&id, Timestamp::now())
                        .ok()
                        .flatten()
                        .and_then(|t| {
                            (t.state.phase == Phase::Pending).then_some(t).and_then(|t| {
                                ApprovalPopupItem::from_timer(
                                    id,
                                    &t,
                                    ctrl_build.store.dir().to_path_buf(),
                                )
                            })
                        });
                    match fresh {
                        Some(it) if it.snapshot.hash.0 == hash => (it, latest_q.max(1), false),
                        _ => (initial_item, 1, true),
                    }
                } else {
                    (initial_item, 1, true)
                };

                let ctrl_act = ctrl_build.clone();
                let on_action: ApprovalActionFn = Rc::new(move |act, it, w, cx| {
                    ctrl_act.handle_popup_action(act, it, w, cx);
                });
                let v = cx.new(|cx| ApprovalPopupView::new(item, qlen.max(initial_q.min(1)), on_action, window, cx));
                let wh = Window::window_handle(window);
                if should_abort {
                    ctrl_build.inner.borrow_mut().slot = ApprovalPopupSlot::Closed;
                    window.remove_window();
                } else {
                    ctrl_build.inner.borrow_mut().slot = ApprovalPopupSlot::Open {
                        window: wh,
                        view: v.clone(),
                    };
                    let ctrl_close = ctrl_build.clone();
                    let view_close = v.clone();
                    window.on_window_should_close(cx, move |_w, cx| {
                        let (cur_id, cur_hash, was_err) = {
                            let view = view_close.read(cx);
                            let (id, hash) = view.item_key();
                            (id.to_string(), hash.to_string(), view.has_error_banner())
                        };
                        let should_reopen = {
                            let mut inner = ctrl_close.inner.borrow_mut();
                            if matches!(&inner.slot, ApprovalPopupSlot::Open { window: h, .. } if *h == wh)
                            {
                                inner.slot = ApprovalPopupSlot::Closed;
                                inner.tracker.advance_if_active(&cur_id, &cur_hash).is_some()
                                    || was_err
                            } else {
                                false
                            }
                        };
                        if should_reopen {
                            let ctrl_reopen = ctrl_close.clone();
                            cx.defer(move |cx| {
                                if let Ok(timers) = ctrl_reopen.store.list(Timestamp::now()) {
                                    if was_err {
                                        let auto_popup =
                                            ctrl_reopen.settings.borrow().auto_approval_popup;
                                        ctrl_reopen.sync_from_timers(&timers, auto_popup, cx);
                                    } else {
                                        ctrl_reopen.reconcile(&timers, cx);
                                    }
                                }
                            });
                        }
                        true
                    });
                }
                cx.new(|cx| Root::new(v, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            if opening.await.is_ok() {
                cx.update(|cx| ctrl_open.sound_for_display(cx));
            } else {
                cx.update(|_| {
                    let mut inner = ctrl_open.inner.borrow_mut();
                    if matches!(inner.slot, ApprovalPopupSlot::Opening) {
                        inner.slot = ApprovalPopupSlot::Closed;
                    }
                });
            }
        })
        .detach();
    }

    fn handle_popup_action(
        &self,
        action: ApprovalPopupAction,
        item: &ApprovalPopupItem,
        window: &mut Window,
        cx: &mut App,
    ) {
        let view_opt = match &self.inner.borrow().slot {
            ApprovalPopupSlot::Open { view, .. } => Some(view.clone()),
            _ => None,
        };
        match action {
            ApprovalPopupAction::Approve => {
                match self
                    .store
                    .approve(&item.id, &item.snapshot.hash, &Zoned::now())
                {
                    Ok(t) if t.state.approved.as_ref() == Some(&item.snapshot.hash) => {
                        refresh_tray_from_store(&self.store, &self.tray);
                        self.notify_main_reload(cx);
                        self.advance_or_close(&item.id, &item.snapshot.hash.0, false, window, cx);
                    }
                    // F12: 팝업을 연 뒤 디스크의 명령·cwd·타임아웃이 변조됨 — 절대 승인하지 않고 인라인 오류 표시.
                    Ok(_) => {
                        refresh_tray_from_store(&self.store, &self.tray);
                        self.notify_main_reload(cx);
                        if let Some(v) = view_opt {
                            v.update(cx, |v, cx| {
                                v.set_error_banner(PopupError::Changed, cx);
                            });
                        }
                    }
                    Err(e) => {
                        if let Some(v) = view_opt {
                            v.update(cx, |v, cx| {
                                v.set_error_banner(PopupError::Approval(e.to_string()), cx);
                            });
                        }
                    }
                }
            }
            ApprovalPopupAction::RejectConfirm => {
                match self.store.remove(&item.id, Timestamp::now()) {
                    Ok(_) => {
                        refresh_tray_from_store(&self.store, &self.tray);
                        self.notify_main_reload(cx);
                        self.advance_or_close(&item.id, &item.snapshot.hash.0, false, window, cx);
                    }
                    Err(e) => {
                        if let Some(v) = view_opt {
                            v.update(cx, |v, cx| {
                                v.set_error_banner(PopupError::Delete(e.to_string()), cx);
                            });
                        }
                    }
                }
            }
            ApprovalPopupAction::Defer => {
                let was_err = view_opt
                    .as_ref()
                    .is_some_and(|v| v.read(cx).has_error_banner());
                self.advance_or_close(&item.id, &item.snapshot.hash.0, was_err, window, cx);
            }
        }
    }

    fn advance_or_close(
        &self,
        item_id: &str,
        item_hash: &str,
        resync_new: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let fresh_timers = self.store.list(Timestamp::now()).unwrap_or_default();
        let auto_popup = self.settings.borrow().auto_approval_popup;
        let (next_active, queue_len, view_opt) = {
            let mut inner = self.inner.borrow_mut();
            let _ = inner.tracker.advance_if_active(item_id, item_hash);
            if resync_new {
                inner.tracker.sync_timers(&fresh_timers, auto_popup);
            } else {
                inner.tracker.reconcile(&fresh_timers);
            }
            let next = inner.tracker.active_item().cloned();
            let qlen = inner.tracker.queue_len();
            let v = match &inner.slot {
                ApprovalPopupSlot::Open { view, .. } => Some(view.clone()),
                _ => None,
            };
            (next, qlen, v)
        };

        if let Some((next_id, _)) = next_active
            && let Some(next_item) = fresh_timers.get(&next_id).and_then(|t| {
                ApprovalPopupItem::from_timer(next_id.clone(), t, self.store.dir().to_path_buf())
            })
            && let Some(v) = view_opt
        {
            v.update(cx, |v, cx| v.set_item(next_item, queue_len, cx));
            self.sound_for_display(cx);
            return;
        }

        self.inner.borrow_mut().slot = ApprovalPopupSlot::Closed;
        window.remove_window();
    }
}

fn pending_signature(timers: &Timers) -> Vec<(String, String)> {
    timers
        .iter()
        .filter_map(|(id, t)| pending_approval_hash(t).map(|h| (id.clone(), h)))
        .collect()
}

pub struct Main {
    ctx: Ctx,
    timers: Timers,
    settings: Settings,
    settings_err: Option<String>,
    shared_settings: SharedSettings,
    close_action: Rc<Cell<CloseAction>>,
    tray: SharedTray,
    mini_bar: SharedMiniBar,
    approval: SharedApprovalPopup,
    main_handle: AnyWindowHandle,
    load_err: Option<String>,
    selected: Option<String>,
    view_mode: ViewMode,
    dismissed_finished: Option<String>,
    prev_done: BTreeMap<String, Done>,
    history: Vec<HistoryEntry>,
    have_gif: [bool; 6],
    compact: bool,
    viewport_w: f32,
    live: bool,
    header_hot: bool,
    rows: BTreeMap<String, Entity<RowView>>,
    detail: Entity<DetailView>,
    finished: Entity<FinishedView>,
    modals: Vec<Modal>,
    notices: Vec<NoticeItem>,
    next_notice_seq: u64,
    root_focus: FocusHandle,
    add_focus: FocusHandle,
    settings_focus: FocusHandle,
    network_focus: FocusHandle,
    empty_add_focus: [FocusHandle; 3],
    quit_focus: FocusHandle,
    win_collapse_focus: FocusHandle,
    win_close_focus: FocusHandle,
    hist_close_focus: FocusHandle,
    on_action: ActionFn,
    on_hot: HotFn,
    poll_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Main {
    #[allow(clippy::too_many_arguments)]
    fn new(
        ctx: Ctx,
        hidden: bool,
        shared_settings: SharedSettings,
        close_action: Rc<Cell<CloseAction>>,
        tray: SharedTray,
        mini_bar: SharedMiniBar,
        approval: SharedApprovalPopup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.weak_entity();
        let on_action: ActionFn = Rc::new({
            let weak = weak.clone();
            move |act: MainAction, window: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |m, cx| m.handle_action(act, window, cx));
            }
        });
        let on_hot: HotFn = Rc::new({
            let weak = weak.clone();
            move |id: String, hot: bool, cx: &mut App| {
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |m, cx| m.handle_hot(id, hot, cx));
                });
            }
        });

        let loaded_cfg = settings::load(ctx.store.dir());
        *shared_settings.borrow_mut() = loaded_cfg.settings.clone();
        close_action.set(loaded_cfg.settings.close_action);
        let reuse_finished = loaded_cfg.settings.reuse_finished;

        let viewport_w = window.viewport_size().width.as_f32();
        let compact = viewport_w > 0.0 && viewport_w < COMPACT_WIDTH;
        let live = !hidden && is_window_live(window);

        let detail = cx.new(|cx| {
            DetailView::new(
                ctx.store.dir().to_path_buf(),
                // N10b-R2-2: 축소 창에서 언마운트된 DetailView는 tick을 돌리지 않는다.
                live && !compact,
                reuse_finished,
                on_action.clone(),
                on_hot.clone(),
                cx,
            )
        });
        let finished = cx.new(|cx| FinishedView::new(false, reuse_finished, on_action.clone(), cx));

        let root_focus = cx.focus_handle().tab_stop(false);
        // #9: 포커스 상실(!is_window_active)로는 정지하지 않는다. 오직 가시성(숨김·최소화)과 크기 변경만 감시.
        let subs = vec![
            cx.observe_window_visibility(window, |m, _vis, w, cx| m.sync_live(w, cx)),
            cx.observe_window_bounds(window, |m, w, cx| {
                m.sync_live(w, cx);
                m.sync_viewport(w, cx);
            }),
        ];

        let s = snapshot(&ctx, None);
        let mut m = Main {
            ctx,
            timers: Timers::new(),
            settings: loaded_cfg.settings,
            settings_err: loaded_cfg.error,
            shared_settings,
            close_action,
            tray,
            mini_bar,
            approval,
            main_handle: Window::window_handle(window),
            load_err: None,
            selected: None,
            view_mode: ViewMode::Hud,
            dismissed_finished: None,
            prev_done: BTreeMap::new(),
            history: Vec::new(),
            have_gif: s.have_gif,
            compact,
            viewport_w: if viewport_w > 0.0 { viewport_w } else { MAIN_W },
            live,
            header_hot: false,
            rows: BTreeMap::new(),
            detail,
            finished,
            modals: Vec::new(),
            notices: Vec::new(),
            next_notice_seq: 1,
            root_focus,
            add_focus: cx.focus_handle().tab_stop(true),
            settings_focus: cx.focus_handle().tab_stop(true),
            network_focus: cx.focus_handle().tab_stop(true),
            empty_add_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            quit_focus: cx.focus_handle().tab_stop(true),
            win_collapse_focus: cx.focus_handle().tab_stop(true),
            win_close_focus: cx.focus_handle().tab_stop(true),
            hist_close_focus: cx.focus_handle().tab_stop(true),
            on_action,
            on_hot,
            poll_task: None,
            _subs: subs,
        };
        m.apply(s, cx);
        debug_notify::mark("init", m.live);
        if m.live {
            m.start_poll_loop(cx);
        }
        if !hidden {
            m.root_focus.focus(window, cx);
        }
        m
    }

    fn sync_child_live(&self, cx: &mut Context<Self>) {
        // N10b-R2-2: 축소 창이나 다른 서브뷰에서 언마운트된 DetailView/FinishedView의 tick 정지.
        let detail_live = self.live && !self.compact && self.view_mode == ViewMode::Hud;
        let finished_live = self.live && self.view_mode == ViewMode::Finished;
        self.detail.update(cx, |d, cx| d.set_live(detail_live, cx));
        self.finished
            .update(cx, |f, cx| f.set_live(finished_live, cx));
    }

    fn sync_viewport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let w = window.viewport_size().width.as_f32();
        if w <= 0.0 {
            return;
        }
        let compact = w < COMPACT_WIDTH;
        let old_narrow_hdr = self.viewport_w < COMPACT_HEADER_WIDTH;
        let new_narrow_hdr = w < COMPACT_HEADER_WIDTH;
        let width_changed = (self.viewport_w - w).abs() > 2.0;
        let mode_changed = self.compact != compact;
        let hdr_changed = old_narrow_hdr != new_narrow_hdr;
        if !width_changed && !mode_changed && !hdr_changed {
            return;
        }
        self.viewport_w = w;
        self.compact = compact;
        if !compact {
            let det_w = (w - 436.0).max(624.0);
            self.detail.update(cx, |d, cx| d.set_width(det_w, cx));
        }
        if mode_changed {
            self.sync_child_live(cx);
        }
        if compact || mode_changed {
            self.sync_children(false, cx);
        }
        if mode_changed || hdr_changed {
            debug_notify::inc_main();
            cx.notify();
        }
    }

    fn sync_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = is_window_live(window);
        self.set_live(live, cx);
    }

    /// 숨김·최소화·비활성 시 0.5초 재읽기와 모든 하위 Entity 모션 타이머를 즉시 정지한다.
    /// 다시 보이면 현재 상태를 바로 읽고 그린다(지난 애니메이션 재생 없음).
    pub fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        if self.live == live {
            return;
        }
        self.live = live;
        debug_notify::mark(if live { "resume" } else { "pause" }, live);
        if !live {
            self.poll_task = None;
            for r in self.rows.values() {
                r.update(cx, |r, cx| r.set_live(false, cx));
            }
            self.detail.update(cx, |d, cx| d.set_live(false, cx));
            self.finished.update(cx, |f, cx| f.set_live(false, cx));
            return;
        }
        // 다시 보임: 즉시 최신 저장소를 읽고 하위 Entity를 현재 상태로 깨운다.
        let hist_id = (self.view_mode == ViewMode::History)
            .then(|| self.selected.clone())
            .flatten();
        let s = snapshot(&self.ctx, hist_id.as_deref());
        self.apply(s, cx);
        for r in self.rows.values() {
            r.update(cx, |r, cx| r.set_live(true, cx));
        }
        self.sync_child_live(cx);
        self.start_poll_loop(cx);
        debug_notify::inc_main();
        cx.notify();
    }

    fn start_poll_loop(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            self.poll_task = None;
            return;
        }
        self.poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let Ok((live, ctx, hist_id)) = this.read_with(cx, |m, _| {
                    let h = (m.view_mode == ViewMode::History)
                        .then(|| m.selected.clone())
                        .flatten();
                    (m.live, m.ctx.clone(), h)
                }) else {
                    break;
                };
                if !live {
                    break;
                }
                debug_notify::inc_poll();
                let s = cx
                    .background_spawn(async move { snapshot(&ctx, hist_id.as_deref()) })
                    .await;
                if this
                    .update(cx, |m, cx| {
                        if !m.live {
                            return;
                        }
                        if m.apply(s, cx) {
                            debug_notify::inc_main();
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// 스냅샷을 반영하고 `Main` 자체가 다시 그려야 하는지 돌려준다.
    /// 개별 행과 상세 HUD는 각자 Entity에서만 갱신한다.
    fn apply(&mut self, s: Snapshot, cx: &mut Context<Self>) -> bool {
        let mut main_dirty = false;
        let old_keys: Vec<String> = self.timers.keys().cloned().collect();
        let old_pending = self.pending_count();
        let old_pending_sig = pending_signature(&self.timers);
        let old_empty = self.timers.is_empty();
        let old_err = self.load_err.clone();
        let old_have_gif = self.have_gif;

        match s.timers {
            Ok(t) => {
                self.timers = t;
                self.load_err = None;
            }
            Err(e) => self.load_err = Some(e),
        }
        self.have_gif = s.have_gif;

        let new_keys: Vec<String> = self.timers.keys().cloned().collect();
        let new_pending_sig = pending_signature(&self.timers);
        if old_pending_sig != new_pending_sig {
            let timers_snap = self.timers.clone();
            let auto_popup = self.shared_settings.borrow().auto_approval_popup;
            let ap = self.approval.clone();
            cx.defer(move |cx| ap.sync_from_timers(&timers_snap, auto_popup, cx));
        }
        if old_keys != new_keys
            || old_pending != self.pending_count()
            || old_empty != self.timers.is_empty()
            || old_err != self.load_err
            || (self.timers.is_empty() && old_have_gif != self.have_gif)
        {
            main_dirty = true;
        }

        // 선택 보정: 삭제됐거나 비어 있으면 첫 번째 타이머로.
        let prev_sel = self.selected.clone();
        if self
            .selected
            .as_ref()
            .is_none_or(|id| !self.timers.contains_key(id))
        {
            self.selected = self.timers.keys().next().cloned();
            if self.selected.is_none() {
                self.view_mode = ViewMode::Hud;
            }
        }
        if prev_sel != self.selected {
            self.dismissed_finished = None;
            main_dirty = true;
        }

        // 이력 패널이 열려 있고 내용이 바뀌었을 때만 Main 갱신.
        if self.view_mode == ViewMode::History && self.history != s.history {
            self.history = s.history;
            main_dirty = true;
        } else if self.view_mode != ViewMode::History && !self.history.is_empty() {
            self.history.clear();
        }

        // 선택된 타이머가 방금 단발 완료로 바뀌었을 때만 와이드에서 완료 보드로 자동 진입한다(Esc로 닫은 뒤 0.5초 폴 재진입 방지, N10b-R1-2).
        let now = Zoned::now();
        let cur_done_map: BTreeMap<String, Done> = self
            .timers
            .iter()
            .map(|(id, t)| (id.clone(), model::done(t, &now)))
            .collect();
        if let Some(ref dis_id) = self.dismissed_finished
            && cur_done_map.get(dis_id).copied().unwrap_or(Done::No) == Done::No
        {
            self.dismissed_finished = None;
        }
        let mut replay_finished = false;
        if self.view_mode == ViewMode::Hud {
            let cur_done = self
                .selected
                .as_deref()
                .and_then(|id| cur_done_map.get(id).copied())
                .unwrap_or(Done::No);
            let prev_done = self
                .selected
                .as_deref()
                .and_then(|id| self.prev_done.get(id).copied())
                .unwrap_or(Done::No);
            if should_auto_open_finished(
                self.selected.as_deref(),
                cur_done,
                prev_done,
                self.dismissed_finished.as_deref(),
                self.compact,
            ) {
                self.view_mode = ViewMode::Finished;
                replay_finished = true;
                main_dirty = true;
            }
        } else if self.view_mode == ViewMode::Finished
            && self
                .selected
                .as_deref()
                .is_none_or(|id| cur_done_map.get(id).copied().unwrap_or(Done::No) == Done::No)
        {
            self.view_mode = ViewMode::Hud;
            main_dirty = true;
        }
        self.prev_done = cur_done_map;

        // 행 Entity 맵 동기화(제거된 id 삭제, 새 id 생성, 기존 id 갱신).
        self.rows.retain(|k, _| self.timers.contains_key(k));
        self.sync_tray();
        self.sync_child_live(cx);
        self.sync_children(replay_finished, cx);

        // 헤더 선 hot 상태 동기화.
        let want_hot = self
            .selected
            .as_deref()
            .and_then(|id| self.rows.get(id))
            .is_some_and(|r| r.read(cx).is_hot());
        if self.header_hot != want_hot {
            self.header_hot = want_hot;
            main_dirty = true;
        }
        main_dirty
    }

    fn sync_tray(&self) {
        let now = Zoned::now();
        let (state, tip) = compute_tray_state(&self.timers, &now);
        if let Some(tray) = self.tray.borrow_mut().as_mut() {
            tray.update(state, &tip);
        }
    }

    fn sync_children(&mut self, replay_finished: bool, cx: &mut Context<Self>) {
        let store_dir = self.ctx.store.dir().to_path_buf();
        let theme_dir = self.ctx.theme.clone();
        let have_gif = self.have_gif;
        let selected = self.selected.clone();
        let compact = self.compact;
        let vw = self.viewport_w;
        let reuse_finished = self.settings.reuse_finished;
        let live = self.live;

        for (id, timer) in &self.timers {
            let is_sel = selected.as_deref() == Some(id.as_str());
            if let Some(row) = self.rows.get(id) {
                row.update(cx, |r, cx| {
                    r.sync_data(timer, &have_gif, is_sel, compact, vw, reuse_finished, cx);
                });
            } else {
                let id_c = id.clone();
                let t_c = timer.clone();
                let s_dir = store_dir.clone();
                let th_dir = theme_dir.clone();
                let on_a = self.on_action.clone();
                let on_h = self.on_hot.clone();
                let row = cx.new(move |cx| {
                    RowView::new(
                        id_c,
                        t_c,
                        s_dir,
                        th_dir,
                        have_gif,
                        is_sel,
                        compact,
                        vw,
                        reuse_finished,
                        live,
                        on_a,
                        on_h,
                        cx,
                    )
                });
                self.rows.insert(id.clone(), row);
            }
        }

        let sel_pair = self
            .selected
            .as_ref()
            .and_then(|id| self.timers.get(id).map(|t| (id.clone(), t.clone())));
        let det_w = (vw - 436.0).max(624.0);
        let cur_settings = self.settings.clone();
        self.detail.update(cx, |d, cx| {
            d.set_width(det_w, cx);
            d.set_reuse_finished(reuse_finished, cx);
            d.set_notify_context(cur_settings, have_gif, cx);
            d.sync_timer(sel_pair, cx);
        });

        if self.view_mode == ViewMode::Finished {
            let now = Zoned::now();
            let mut completed = Vec::new();
            let mut missed = Vec::new();
            for (id, t) in &self.timers {
                match model::done(t, &now) {
                    Done::Completed => completed.push((id.clone(), t.clone())),
                    Done::Missed => missed.push((id.clone(), t.clone())),
                    Done::No => {}
                }
            }
            sort_finished_recent_first(&mut completed);
            sort_finished_recent_first(&mut missed);
            let sel = self.selected.clone().unwrap_or_default();
            self.finished.update(cx, |f, cx| {
                f.sync(
                    completed,
                    missed,
                    have_gif,
                    sel,
                    compact,
                    reuse_finished,
                    replay_finished,
                    cx,
                );
            });
        }
    }

    /// 저장소를 바꾼 직후 바로 다시 읽는다(다음 박자를 기다리지 않음).
    fn reload(&mut self, cx: &mut Context<Self>) {
        let hist_id = (self.view_mode == ViewMode::History)
            .then(|| self.selected.clone())
            .flatten();
        let s = snapshot(&self.ctx, hist_id.as_deref());
        self.apply(s, cx);
        debug_notify::inc_main();
        cx.notify();
    }

    fn pending_count(&self) -> usize {
        self.timers
            .values()
            .filter(|t| t.state.phase == Phase::Pending)
            .count()
    }

    fn handle_hot(&mut self, id: String, hot: bool, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(id.as_str()) && self.header_hot != hot {
            self.header_hot = hot;
            debug_notify::inc_main();
            cx.notify();
        }
    }

    fn select_timer(
        &mut self,
        id: String,
        focus_row: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.timers.contains_key(&id) {
            return;
        }
        let now = Zoned::now();
        let is_done = self
            .timers
            .get(&id)
            .is_some_and(|t| model::done(t, &now) != Done::No);
        let was_finished = self.view_mode == ViewMode::Finished;
        let same = self.selected.as_deref() == Some(id.as_str());

        self.selected = Some(id.clone());
        self.dismissed_finished = None;
        let mut replay = false;
        if self.view_mode == ViewMode::History {
            // 이력 보기 중 다른 행을 고르면 그 타이머의 이력을 즉시 로드한다.
            let s = snapshot(&self.ctx, Some(&id));
            self.history = s.history;
        } else if is_done {
            if !was_finished {
                self.view_mode = ViewMode::Finished;
                replay = true;
            }
        } else if was_finished {
            self.view_mode = ViewMode::Hud;
        }

        if !same || replay || was_finished != (self.view_mode == ViewMode::Finished) {
            self.sync_child_live(cx);
            self.sync_children(replay, cx);
            let want_hot = self.rows.get(&id).is_some_and(|r| r.read(cx).is_hot());
            self.header_hot = want_hot;
            debug_notify::inc_main();
            cx.notify();
        }
        // 축소 창에서 완료 보드가 목록을 대체할 때는 언마운트된 행이 아니라 뒤로 버튼으로 포커스를 옮긴다(N10b-R1-2).
        if self.compact && self.view_mode == ViewMode::Finished {
            let fh = self.finished.read(cx).back_focus().clone();
            fh.focus(window, cx);
        } else if focus_row {
            if let Some(row) = self.rows.get(&id) {
                let fh = row.read(cx).focus_handle().clone();
                fh.focus(window, cx);
            }
        } else if self.view_mode == ViewMode::Finished {
            self.root_focus.focus(window, cx);
        }
    }

    fn handle_action(&mut self, act: MainAction, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            MainAction::Select(id) => self.select_timer(id, false, window, cx),
            MainAction::Approve(id) => self.open_approve(id, window, cx),
            MainAction::Edit(id) => {
                if let Some(t) = self.timers.get(&id).cloned() {
                    self.open_form(Some((id, t)), Kind::Interval, window, cx);
                }
            }
            MainAction::ToggleHistory(id) => {
                self.selected = Some(id.clone());
                if self.view_mode == ViewMode::History {
                    self.view_mode = self.default_mode_for(&id);
                    self.history.clear();
                    self.root_focus.focus(window, cx);
                } else {
                    self.view_mode = ViewMode::History;
                    let s = snapshot(&self.ctx, Some(&id));
                    self.history = s.history;
                    self.hist_close_focus.focus(window, cx);
                }
                self.sync_child_live(cx);
                self.sync_children(self.view_mode == ViewMode::Finished, cx);
                debug_notify::inc_main();
                cx.notify();
            }
            MainAction::PauseOrResume(id) => self.pause_or_resume(&id, window, cx),
            MainAction::Delete(id) => self.open_delete_confirm(id, false, window, cx),
            // 로컬 PIN 타이머는 새 PIN을 정하는 모달로만 다시 시작한다.
            MainAction::Reuse(id) => match local_pin::guarded(&self.ctx.store, &id) {
                Ok(true) => self.open_pin(PinMode::Reuse(id), window, cx),
                Ok(false) => self.reuse_timer(&id, cx),
                Err(e) => self.push_notice(
                    NoticeData::error(tr::reuse_failed(), "REUSE FAILED", tr::diagnostic(e)),
                    cx,
                ),
            },
            MainAction::Pin(id) => self.open_pin(PinMode::Assign(id), window, cx),
            MainAction::DismissMissed(id) => self.dismiss_missed(id, window, cx),
            MainAction::RequestClearDone => self.open_clear_done_confirm(window, cx),
            MainAction::CloseSubView => {
                if self.view_mode != ViewMode::Hud {
                    if self.view_mode == ViewMode::Finished {
                        self.dismissed_finished = self.selected.clone();
                    }
                    self.view_mode = ViewMode::Hud;
                    self.history.clear();
                    self.sync_child_live(cx);
                    self.sync_children(false, cx);
                    self.root_focus.focus(window, cx);
                    debug_notify::inc_main();
                    cx.notify();
                }
            }
        }
    }

    fn default_mode_for(&self, id: &str) -> ViewMode {
        if !self.compact
            && self.dismissed_finished.as_deref() != Some(id)
            && self
                .timers
                .get(id)
                .is_some_and(|t| model::done(t, &Zoned::now()) != Done::No)
        {
            ViewMode::Finished
        } else {
            ViewMode::Hud
        }
    }

    /// 모달이 열려 있을 때 `"HudModal"` 컨텍스트의 액션으로 Tab/Shift-Tab(내부 포커스 가둠)과 Esc(닫기·취소)를 처리한다.
    /// `gpui_base::Root`의 `"Root"` Tab 바인딩보다 더 깊은 컨텍스트라 포커스가 모달 밖으로 새지 않는다.
    fn cycle_modal_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(top) = self.modals.last() else {
            return;
        };
        let mut order = top.focus_order(cx);
        order.extend(guide::focus_order(Place::Hud));
        if order.is_empty() {
            return;
        }
        let cur = order.iter().position(|fh| fh.is_focused(window));
        let next_idx = match (cur, back) {
            (Some(i), false) => (i + 1) % order.len(),
            (Some(i), true) => (i + order.len() - 1) % order.len(),
            (None, true) => order.len() - 1,
            (None, false) => 0,
        };
        order[next_idx].focus(window, cx);
    }

    fn on_modal_tab(&mut self, _: &ModalTab, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.cycle_modal_focus(false, window, cx);
    }

    fn on_modal_tab_prev(&mut self, _: &ModalTabPrev, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.cycle_modal_focus(true, window, cx);
    }

    fn on_modal_escape(&mut self, _: &ModalEscape, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.close_top_modal(window, cx);
    }

    fn capture_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.modals.is_empty() {
            return;
        }
        if let Some(NavKey::Escape) = key_nav(e) {
            window.prevent_default();
            cx.stop_propagation();
            self.close_top_modal(window, cx);
        }
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.modals.is_empty() {
            return;
        }
        let Some(nav) = key_nav(e) else {
            return;
        };
        match nav {
            NavKey::TabNext => {
                cx.stop_propagation();
                window.focus_next(cx);
            }
            NavKey::TabPrev => {
                cx.stop_propagation();
                window.focus_prev(cx);
            }
            NavKey::Up | NavKey::Down => {
                let row_focused = self
                    .rows
                    .values()
                    .any(|r| r.read(cx).focus_handle().is_focused(window));
                if !row_focused {
                    return;
                }
                let ids: Vec<String> = self.timers.keys().cloned().collect();
                let delta = if nav == NavKey::Up { -1 } else { 1 };
                if let Some(next_id) = step_selection(&ids, self.selected.as_deref(), delta) {
                    cx.stop_propagation();
                    self.select_timer(next_id, true, window, cx);
                }
            }
            NavKey::Escape => {
                if self.view_mode != ViewMode::Hud {
                    cx.stop_propagation();
                    if self.view_mode == ViewMode::Finished {
                        self.dismissed_finished = self.selected.clone();
                    }
                    self.view_mode = ViewMode::Hud;
                    self.history.clear();
                    self.sync_child_live(cx);
                    self.sync_children(false, cx);
                    self.root_focus.focus(window, cx);
                    debug_notify::inc_main();
                    cx.notify();
                }
            }
        }
    }

    // ───── HUD 대화상자·알림 (N10c: UC-03, UC-04, UC-05, UC-06, UC-07) ─────

    fn push_notice(&mut self, data: NoticeData, cx: &mut Context<Self>) {
        let seq = self.next_notice_seq;
        self.next_notice_seq += 1;
        let ttl = if data.tone == NoticeTone::Error {
            Duration::from_secs(10)
        } else {
            Duration::from_secs(6)
        };
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ttl).await;
            let _ = this.update(cx, |m, cx| m.dismiss_notice(seq, cx));
        });
        self.notices.push(NoticeItem {
            seq,
            data,
            _timer: timer,
        });
        while self.notices.len() > MAX_NOTICES {
            self.notices.remove(0);
        }
        debug_notify::inc_main();
        cx.notify();
    }

    fn dismiss_notice(&mut self, seq: u64, cx: &mut Context<Self>) {
        let before = self.notices.len();
        self.notices.retain(|n| n.seq != seq);
        if self.notices.len() != before {
            debug_notify::inc_main();
            cx.notify();
        }
    }

    fn close_top_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 시간 피커 팝오버가 열려 있으면 폼 전체 대신 피커만 취소·복원해 닫는다(N12D-R1-4).
        if let Some(Modal::Form(f)) = self.modals.last()
            && f.read(cx).is_picker_open()
        {
            f.update(cx, |f, cx| f.cancel_picker(window, cx));
            return;
        }
        if self.modals.pop().is_none() {
            return;
        }
        if let Some(under) = self.modals.last() {
            under.safe_focus(cx).focus(window, cx);
        } else {
            self.root_focus.focus(window, cx);
        }
        debug_notify::inc_main();
        cx.notify();
    }

    fn close_all_modals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modals.clear();
        self.root_focus.focus(window, cx);
        debug_notify::inc_main();
        cx.notify();
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 이미 설정 모달이 최상단이면 중복 열지 않는다.
        if matches!(self.modals.last(), Some(Modal::Settings(_))) {
            return;
        }
        let loaded = settings::load(self.ctx.store.dir());
        let home = self.ctx.store.dir().to_path_buf();
        let dlg = cx.new(|cx| SettingsDialogView::new(loaded, &home, window, cx));
        self.modals.push(Modal::Settings(dlg));
        debug_notify::inc_main();
        cx.notify();
    }

    fn reuse_timer(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.ctx.store.reuse(id, &Zoned::now()) {
            Ok(t) => {
                if let Some(hash) = pending_approval_hash(&t) {
                    self.approval.mark_seen_only(id, &hash);
                }
                self.selected = Some(id.to_string());
                self.dismissed_finished = None;
                self.view_mode = ViewMode::Hud;
                if t.command.is_some() {
                    self.push_notice(
                        NoticeData {
                            title_ko: tr::reapprove().into(),
                            title_en: "RE-APPROVAL".into(),
                            body: tr::reused_pending().into(),
                            tone: NoticeTone::Missed,
                        },
                        cx,
                    );
                } else {
                    self.push_notice(
                        NoticeData {
                            title_ko: tr::reused_active().into(),
                            title_en: "REUSED · ACTIVE".into(),
                            body: tr::restarted().into(),
                            tone: NoticeTone::Success,
                        },
                        cx,
                    );
                }
                self.reload(cx);
            }
            Err(e) => {
                self.push_notice(
                    NoticeData::error(tr::reuse_failed(), "REUSE FAILED", tr::diagnostic(e)),
                    cx,
                );
            }
        }
    }

    fn dismiss_missed(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        // 명령 타이머 놓침 항목은 실수 삭제 방지를 위해 삭제 확인 대화상자를 거친다.
        if self.timers.get(&id).is_some_and(|t| t.command.is_some()) {
            self.open_delete_confirm(id, false, window, cx);
            return;
        }
        if let Err(e) = self.ctx.store.remove(&id, Timestamp::now()) {
            self.push_notice(
                NoticeData::error(tr::dismiss_failed(), "DISMISS FAILED", tr::diagnostic(e)),
                cx,
            );
        }
        self.reload(cx);
    }

    fn open_clear_done_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Zoned::now();
        let completed: Vec<(String, Timer)> = self
            .timers
            .iter()
            .filter(|(_, t)| model::done(t, &now) == Done::Completed)
            .map(|(id, t)| (id.clone(), t.clone()))
            .collect();
        if completed.is_empty() {
            return;
        }
        let counts = clear_done_counts(&completed);
        let ids: Vec<String> = completed.into_iter().map(|(id, _)| id).collect();
        let state = ClearDoneConfirmState::new(ids, counts, window, cx);
        self.modals.push(Modal::ClearDoneConfirm(state));
        debug_notify::inc_main();
        cx.notify();
    }

    fn execute_clear_done(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let now = Zoned::now();
        let mut removed = 0usize;
        for id in ids {
            // 직전 재확인: 오직 완료(Done::Completed) 단발 타이머만 삭제(활성·대기·놓침 보호).
            if self
                .timers
                .get(id)
                .is_some_and(|t| model::done(t, &now) == Done::Completed)
                && self.ctx.store.remove(id, Timestamp::now()).is_ok()
            {
                removed += 1;
            }
        }
        if removed > 0 {
            self.push_notice(
                NoticeData {
                    title_ko: tr::cleared().into(),
                    title_en: "DONE CLEARED".into(),
                    body: tr::cleared_count(removed).into(),
                    tone: NoticeTone::Success,
                },
                cx,
            );
        }
        self.reload(cx);
    }

    fn handle_close_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match resolve_close_action(self.settings.close_action) {
            CloseOutcome::HideToTray { .. } => {
                set_visible(window, false, cx);
                self.set_live(false, cx);
            }
            CloseOutcome::QuitApp { .. } => {
                self.request_quit(window, cx);
            }
        }
    }

    /// 앱을 끝내는 모든 경로(헤더 종료·트레이 종료·닫기=종료)의 입구. 서버가 켜져 있으면 오프라인 영향을
    /// 확인하는 모달을 먼저 띄우고(취소하면 아무것도 바뀌지 않음), 아니면 바로 끝낸다. 끝냈으면 `true`.
    fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !needs_quit_confirm(cx.global::<Runtime>().active()) {
            self.quit_now(cx);
            return true;
        }
        if !matches!(self.modals.last(), Some(Modal::QuitConfirm(_))) {
            let state = QuitConfirmState::new(window, cx);
            self.modals.push(Modal::QuitConfirm(state));
            debug_notify::inc_main();
            cx.notify();
        }
        false
    }

    fn quit_now(&mut self, cx: &mut Context<Self>) {
        self.approval.close(cx);
        close_minibar(&self.mini_bar, cx);
        debug_notify::mark("quit", false);
        cx.quit();
    }

    /// N13 요구 4: `접기` 버튼 — 고정 `1100×720` 메인 창을 숨기고 상단 중앙 항상 위 미니 바(`480×48`)를 연다.
    fn collapse_to_minibar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        set_visible(window, false, cx);
        self.set_live(false, cx);
        let main_entity = cx.weak_entity();
        open_minibar(
            self.ctx.store.clone(),
            self.mini_bar.clone(),
            self.main_handle,
            main_entity,
            cx,
        );
    }

    fn open_form(
        &mut self,
        edit: Option<(String, Timer)>,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // N12C-R1-8: settings.json 외부 갱신을 폼의 종류 기본값에 반영한다(읽기 오류면 캐시 유지).
        let loaded = settings::load(self.ctx.store.dir());
        if loaded.error.is_none() {
            self.settings = loaded.settings.clone();
            self.settings_err = None;
            self.close_action.set(self.settings.close_action);
            *self.shared_settings.borrow_mut() = loaded.settings;
        }
        let kind_defaults = self.settings.notify.clone();
        let form = cx.new(|cx| HudFormView::new(edit, kind, kind_defaults, window, cx));
        self.modals.push(Modal::Form(form));
        debug_notify::inc_main();
        cx.notify();
    }

    /// 회차별 로컬 PIN 모달. 대상을 읽지 못하면 열지 않고 알린다.
    fn open_pin(&mut self, mode: PinMode, window: &mut Window, cx: &mut Context<Self>) {
        match PinPlan::load(&self.ctx.store, mode) {
            Ok(plan) => {
                let view = cx.new(|cx| PinSetupView::new(plan, window, cx));
                self.modals.push(Modal::Pin(view));
                debug_notify::inc_main();
                cx.notify();
            }
            Err(e) => self.push_notice(NoticeData::error(tr::pin_setup(), "LOCAL PIN", e), cx),
        }
    }

    fn open_approve(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.timers.get(&id).cloned() else {
            return;
        };
        let Some(spec) = t.command.clone() else {
            return;
        };
        // N14: 메인 창에서 수동 승인 모달을 연 타이머는 중복 독립 팝업을 띄우지 않도록 표시·교차 정리.
        if self.approval.mark_seen_only(&id, &spec.hash().0) {
            let timers_snap = self.timers.clone();
            let ap = self.approval.clone();
            cx.defer(move |cx| ap.reconcile(&timers_snap, cx));
        }
        let state = ApproveState::new(id, &t, spec, self.ctx.store.dir().to_path_buf(), window, cx);
        self.modals.push(Modal::Approve(state));
        debug_notify::inc_main();
        cx.notify();
    }

    fn open_delete_confirm(
        &mut self,
        id: String,
        from_approve: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .timers
            .get(&id)
            .map_or_else(|| id.clone(), |t| t.title.clone());
        let state = DeleteConfirmState::new(id, title, from_approve, window, cx);
        self.modals.push(Modal::DeleteConfirm(state));
        debug_notify::inc_main();
        cx.notify();
    }

    fn pause_or_resume(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.timers.get(id) else {
            return;
        };
        let r = match t.state.phase {
            Phase::Paused(_) => self.ctx.store.resume(id, &Zoned::now()),
            _ => self.ctx.store.pause(id, Timestamp::now()),
        };
        match r {
            Ok(t) if t.schedule.one_shot() && model::done(&t, &Zoned::now()) == Done::Missed => {
                self.push_notice(NoticeData::missed(tr::past(), tr::missed_message()), cx);
            }
            Ok(_) => {}
            Err(e) => self.push_notice(
                NoticeData::error(tr::operation_failed(), "ERROR", tr::diagnostic(e)),
                cx,
            ),
        }
        self.reload(cx);
    }

    /// 이 창에서 보이는 상태로 첫 사용 가이드를 맞춘다. 대상 요소를 그리기 전에 부른다.
    fn sync_guide(&self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if guide::active() {
            self.update_guide(mode, cx);
        }
        if guide::orphaned_focus(Place::Hud, window) {
            let back = match self.modals.last() {
                Some(m) => m.safe_focus(cx),
                None => self.root_focus.clone(),
            };
            window.defer(cx, move |w, cx| back.focus(w, cx));
        }
    }

    fn update_guide(&self, mode: Mode, cx: &mut Context<Self>) {
        let top = self.modals.last();
        let mut blocked = top.is_some();
        let facts = match mode {
            Mode::Local => {
                let form = match top {
                    Some(Modal::Form(f)) if f.read(cx).edit_id().is_none() => {
                        let f = f.read(cx);
                        blocked = f.is_picker_open();
                        Some(f.required_filled(cx))
                    }
                    _ => None,
                };
                // 폼 위에 PIN 창이 열려 있어도 폼 단계는 그대로다.
                if form.is_none() && matches!(top, Some(Modal::Pin(_))) {
                    return guide::hide(Place::Hud);
                }
                // 일시정지 버튼은 상세 화면에만 있다. 축소 창에서는 그 단계를 건너뛴다.
                let paused = self
                    .selected
                    .as_ref()
                    .and_then(|id| self.timers.get(id))
                    .filter(|t| {
                        !self.compact
                            && t.state.phase != Phase::Pending
                            && model::done(t, &Zoned::now()) == Done::No
                    })
                    .map(|t| matches!(t.state.phase, Phase::Paused(_)));
                // 이력을 보는 동안에는 상세 화면이 없으니 돌아올 때까지 기다린다.
                blocked |= form.is_none() && paused.is_some() && self.view_mode != ViewMode::Hud;
                guide::Facts::Local {
                    timers: self.timers.len(),
                    paused,
                    form,
                    settings: matches!(top, Some(Modal::Settings(_))),
                }
            }
            Mode::Client => match managed::guide_facts(cx) {
                Some(facts) => facts,
                None => return guide::hide(Place::Hud),
            },
            Mode::Server => {
                blocked |= !cx.global::<Runtime>().has_server();
                guide::Facts::ServerHud {
                    console: super::console::is_open(cx),
                }
            }
        };
        guide::sync(Place::Hud, &facts, blocked, cx);
    }

    fn render_modal(&self, idx: usize, modal: &Modal, cx: &mut Context<Self>) -> AnyElement {
        let t = HudTheme::normal();
        match modal {
            Modal::Form(form) => {
                let (title_ko, title_en, aria, with_hazard, cancel_fh, save_fh) = {
                    let f = form.read(cx);
                    if let Some(id) = f.edit_id() {
                        let has_cmd = f.edit_has_command();
                        let sub = if has_cmd {
                            format!("EDIT COMMAND · {}", id.to_ascii_uppercase())
                        } else {
                            format!("EDIT NOTIFY · {}", id.to_ascii_uppercase())
                        };
                        (
                            tr::edit(),
                            sub,
                            tr::edit_timer(
                                if has_cmd { "COMMAND" } else { "NOTIFY" },
                                id.to_ascii_uppercase(),
                            ),
                            has_cmd,
                            f.cancel_focus().clone(),
                            f.save_focus().clone(),
                        )
                    } else {
                        (
                            tr::add_header(),
                            "ADD TIMER".to_string(),
                            tr::add_timer().to_owned(),
                            false,
                            f.cancel_focus().clone(),
                            f.save_focus().clone(),
                        )
                    }
                };
                let form_save = form.clone();
                let actions = vec![
                    HudButton::new("form-cancel", tr::cancel(), "CANCEL")
                        .theme(t)
                        .track_focus(&cancel_fh)
                        .accessibility_id("form-cancel")
                        .on_click(cx.listener(|m, _, w, cx| m.close_top_modal(w, cx)))
                        .into_any_element(),
                    guide::mark(
                        Target::Save,
                        HudButton::new("form-save", tr::save(), "SAVE")
                            .go()
                            .theme(t)
                            .track_focus(&save_fh)
                            .accessibility_id("form-save")
                            .on_click(cx.listener(move |m, _, w, cx| {
                                let saved =
                                    form_save.update(cx, |f, cx| f.submit(&m.ctx.store, w, cx));
                                // 로컬 PIN: 폼은 그대로 두고 그 위에 PIN 모달을 연다(PIN과 함께 등록).
                                if let Some(draft) =
                                    saved.as_ref().and_then(|o| o.pin_draft.clone())
                                {
                                    m.open_pin(PinMode::Create(draft), w, cx);
                                    return;
                                }
                                if let Some(outcome) = saved {
                                    // N14: GUI 폼으로 생성·편집한 명령 타이머는 독립 자동 승인 팝업을 중복 띄우지 않는다.
                                    if let Ok(Some(created)) =
                                        m.ctx.store.get(&outcome.id, Timestamp::now())
                                        && let Some(hash) = pending_approval_hash(&created)
                                        && m.approval.mark_seen_only(&outcome.id, &hash)
                                    {
                                        let ap = m.approval.clone();
                                        let store = m.ctx.store.clone();
                                        cx.defer(move |cx| {
                                            if let Ok(ts) = store.list(Timestamp::now()) {
                                                ap.reconcile(&ts, cx);
                                            }
                                        });
                                    }
                                    m.close_top_modal(w, cx);
                                    m.selected = Some(outcome.id);
                                    m.view_mode = ViewMode::Hud;
                                    if outcome.notify_only_kept_approval {
                                        m.push_notice(
                                            NoticeData {
                                                title_ko: tr::notify_saved().into(),
                                                title_en: "NOTIFY SAVED · APPROVAL KEPT".into(),
                                                body: tr::notify_applied().into(),
                                                tone: NoticeTone::Success,
                                            },
                                            cx,
                                        );
                                    }
                                    m.reload(cx);
                                }
                            })),
                    ),
                ];
                HudDialogFrame::new(
                    ("form-dialog", idx),
                    if tr::lang() == tr::UiLang::En {
                        aria.clone()
                    } else {
                        title_ko.to_owned()
                    },
                    title_en,
                    600.0,
                    form.clone(),
                )
                .hazard(with_hazard)
                .aria_label(aria)
                .actions(actions)
                .theme(t)
                .into_any_element()
            }
            Modal::Pin(view) => {
                let (title_ko, cancel_fh, save_fh) = {
                    let v = view.read(cx);
                    (
                        v.title_ko(),
                        v.cancel_focus().clone(),
                        v.save_focus().clone(),
                    )
                };
                let view_save = view.clone();
                let actions = vec![
                    HudButton::new("pin-cancel", tr::cancel(), "CANCEL")
                        .theme(t)
                        .track_focus(&cancel_fh)
                        .accessibility_id("pin-cancel")
                        .on_click(cx.listener(|m, _, w, cx| m.close_top_modal(w, cx)))
                        .into_any_element(),
                    HudButton::new("pin-save", tr::save(), "SAVE")
                        .go()
                        .theme(t)
                        .track_focus(&save_fh)
                        .accessibility_id("pin-save")
                        .on_click(cx.listener(move |m, _, w, cx| {
                            let saved = view_save.update(cx, |v, cx| v.save(&m.ctx.store, w, cx));
                            let Some(saved) = saved else {
                                return;
                            };
                            m.close_top_modal(w, cx);
                            // 추가 폼에서 왔으면 그 폼도 닫는다.
                            if saved.created && matches!(m.modals.last(), Some(Modal::Form(_))) {
                                m.close_top_modal(w, cx);
                            }
                            m.selected = Some(saved.id);
                            m.dismissed_finished = None;
                            m.view_mode = ViewMode::Hud;
                            m.push_notice(
                                NoticeData {
                                    title_ko: tr::pin_saved(saved.count).into(),
                                    title_en: "LOCAL PIN SAVED".into(),
                                    body: tr::pin_local_only().into(),
                                    tone: NoticeTone::Success,
                                },
                                cx,
                            );
                            m.reload(cx);
                        }))
                        .into_any_element(),
                ];
                HudDialogFrame::new(
                    ("pin-dialog", idx),
                    title_ko,
                    "LOCAL PIN",
                    600.0,
                    view.clone(),
                )
                .aria_label(title_ko)
                .actions(actions)
                .theme(t)
                .into_any_element()
            }
            Modal::Approve(state) => {
                let id_reject = state.id.clone();
                let id_ok = state.id.clone();
                let shown = state.snapshot.hash.clone();
                render_approve_dialog(
                    state,
                    cx.listener(move |m, _, w, cx| {
                        m.open_delete_confirm(id_reject.clone(), true, w, cx);
                    }),
                    cx.listener(|m, _, w, cx| m.close_top_modal(w, cx)),
                    cx.listener(move |m, _, w, cx| {
                        m.close_top_modal(w, cx);
                        let notice = approve_now(&m.ctx.store, &id_ok, &shown);
                        m.push_notice(notice, cx);
                        m.reload(cx);
                    }),
                )
                .into_any_element()
            }
            Modal::DeleteConfirm(state) => {
                let id_del = state.id.clone();
                render_delete_dialog(
                    state,
                    cx.listener(|m, _, w, cx| m.close_top_modal(w, cx)),
                    cx.listener(move |m, _, w, cx| {
                        if let Err(e) = m.ctx.store.remove(&id_del, Timestamp::now()) {
                            m.push_notice(
                                NoticeData::error(
                                    tr::delete_failed(),
                                    "DELETE FAILED",
                                    tr::diagnostic(e),
                                ),
                                cx,
                            );
                        }
                        m.close_all_modals(w, cx);
                        m.reload(cx);
                    }),
                )
                .into_any_element()
            }
            Modal::ClearDoneConfirm(state) => {
                let ids = state.ids.clone();
                render_clear_done_dialog(
                    state,
                    cx.listener(|m, _, w, cx| m.close_top_modal(w, cx)),
                    cx.listener(move |m, _, w, cx| {
                        m.close_top_modal(w, cx);
                        m.execute_clear_done(&ids, cx);
                    }),
                )
                .into_any_element()
            }
            Modal::QuitConfirm(state) => render_quit_dialog(
                state,
                cx.listener(|m, _, w, cx| m.close_top_modal(w, cx)),
                cx.listener(|m, _, _, cx| m.quit_now(cx)),
            )
            .into_any_element(),
            Modal::Settings(dlg) => {
                let (guide_fh, cancel_fh, save_fh) = {
                    let s = dlg.read(cx);
                    (
                        s.guide_focus().clone(),
                        s.cancel_focus().clone(),
                        s.save_focus().clone(),
                    )
                };
                let dlg_save = dlg.clone();
                let actions = vec![
                    HudButton::new("settings-guide", tr::guide_replay(), "GUIDE")
                        .theme(t)
                        .track_focus(&guide_fh)
                        .accessibility_id("settings-guide")
                        .on_click(cx.listener(|m, _, w, cx| {
                            m.close_top_modal(w, cx);
                            guide::restart(cx);
                        }))
                        .into_any_element(),
                    HudButton::new("settings-cancel", tr::cancel(), "CANCEL")
                        .theme(t)
                        .track_focus(&cancel_fh)
                        .accessibility_id("settings-cancel")
                        .on_click(cx.listener(|m, _, w, cx| m.close_top_modal(w, cx)))
                        .into_any_element(),
                    HudButton::new("settings-save", tr::save(), "SAVE")
                        .go()
                        .disabled(cx.global::<Runtime>().switching)
                        .theme(t)
                        .track_focus(&save_fh)
                        .accessibility_id("settings-save")
                        .on_click(cx.listener(move |m, _, w, cx| {
                            let dir = m.ctx.store.dir().to_path_buf();
                            if let Some(saved) = dlg_save.update(cx, |s, cx| s.save(&dir, cx)) {
                                if tr::lang() != saved.language {
                                    tr::activate(saved.language);
                                    gpui_component::Theme::update(cx, |theme| {
                                        theme.font_family =
                                            super::hud::fonts::sans(tr::lang()).into()
                                    });
                                    m.sync_tray();
                                    m.notices.clear();
                                    for modal in &m.modals {
                                        if let Modal::Form(form) = modal {
                                            form.update(cx, |v, cx| v.relocalize(w, cx));
                                        }
                                    }
                                    cx.refresh_windows();
                                }
                                m.settings = saved.clone();
                                *m.shared_settings.borrow_mut() = saved;
                                m.settings_err = None;
                                m.close_action.set(m.settings.close_action);
                                let auto_popup = m.settings.auto_approval_popup;
                                let timers_snap = m.timers.clone();
                                let ap = m.approval.clone();
                                cx.defer(move |cx| {
                                    ap.set_auto_approval_popup(auto_popup, &timers_snap, cx);
                                });
                                m.close_top_modal(w, cx);
                                m.sync_children(false, cx);
                                m.push_notice(
                                    NoticeData {
                                        title_ko: tr::saved().into(),
                                        title_en: "SETTINGS SAVED".into(),
                                        body: tr::applied().into(),
                                        tone: NoticeTone::Success,
                                    },
                                    cx,
                                );
                            }
                        }))
                        .into_any_element(),
                ];
                HudDialogFrame::new(
                    ("settings-dialog", idx),
                    tr::settings(),
                    "SETTINGS · CLOSE · REUSE · APPROVAL · NOTIFY · MODE",
                    760.0,
                    dlg.clone(),
                )
                .aria_label(tr::settings())
                .actions(actions)
                .theme(t)
                .into_any_element()
            }
        }
    }

    fn render_notices(&self, t: &HudTheme, cx: &mut Context<Self>) -> Option<Div> {
        if self.notices.is_empty() {
            return None;
        }
        let max_w = (self.viewport_w - dim::S4 * 2.0).clamp(240.0, 380.0);
        let cards = self.notices.iter().map(|item| {
            let seq = item.seq;
            HudNotice::new(
                ("hud-notice", seq as usize),
                format!("notice-close-{seq}"),
                item.data.title_ko.clone(),
                item.data.title_en.clone(),
                item.data.body.clone(),
                item.data.tone,
            )
            .theme(*t)
            .on_close(cx.listener(move |m, _, _, cx| m.dismiss_notice(seq, cx)))
        });
        Some(
            div()
                .absolute()
                .top(px(64.))
                .right(px(dim::S4))
                .w(px(max_w))
                .flex()
                .flex_col()
                .gap(px(dim::S3))
                .children(cards),
        )
    }

    // ───── 그리기 (N10b HUD) ─────

    fn render_header(&self, t: &HudTheme, _window: &Window, cx: &mut Context<Self>) -> Div {
        // client 모드에서는 목록에 함께 보이는 서버 알람도 센다.
        let total =
            self.timers.len() + managed::summary(cx).map_or(0, |s| managed_rows(&s).count());
        let pending = self.pending_count();
        let narrow_hdr = self.viewport_w < COMPACT_HEADER_WIDTH;
        let count_text = if self.compact {
            if pending > 0 {
                tr::short_pending(total, pending)
            } else {
                tr::short_count(total)
            }
        } else if total == 0 {
            tr::standby_count().to_string()
        } else if pending > 0 {
            tr::pending_count(total, pending)
        } else {
            tr::count(total)
        };
        let border = if self.header_hot { t.danger } else { t.ink };
        let pl_px = if cfg!(target_os = "macos") {
            76.0
        } else {
            dim::S4
        };
        let pr_px = if narrow_hdr { dim::S2 } else { dim::S3 };

        let settings_btn: AnyElement = if narrow_hdr {
            HudIconButton::new("hdr-settings", HudIcon::Tune, tr::settings())
                .small()
                .theme(*t)
                .track_focus(&self.settings_focus)
                .tab_stop(true)
                .accessibility_id("settings")
                .on_click(cx.listener(|m, _, w, cx| m.open_settings(w, cx)))
                .into_any_element()
        } else {
            HudButton::new("hdr-settings", tr::settings_menu(), "SETTINGS")
                .small()
                .theme(*t)
                .track_focus(&self.settings_focus)
                .tab_stop(true)
                .accessibility_id("settings")
                .on_click(cx.listener(|m, _, w, cx| m.open_settings(w, cx)))
                .into_any_element()
        };

        let quit_btn: AnyElement = if narrow_hdr {
            HudIconButton::new("hdr-quit", HudIcon::Power, tr::quit_app())
                .small()
                .theme(*t)
                .track_focus(&self.quit_focus)
                .tab_stop(true)
                .accessibility_id("quit")
                .on_click(cx.listener(|m, _, w, cx| {
                    m.request_quit(w, cx);
                }))
                .into_any_element()
        } else {
            HudButton::new("hdr-quit", tr::quit(), "QUIT")
                .small()
                .theme(*t)
                .track_focus(&self.quit_focus)
                .tab_stop(true)
                .accessibility_id("quit")
                .on_click(cx.listener(|m, _, w, cx| {
                    m.request_quit(w, cx);
                }))
                .into_any_element()
        };

        // 켜진 모드에 맞는 진입 버튼 하나: client = 서버 연결, server = 관제창, local = 없음.
        let mode_btn: Option<AnyElement> = match cx.global::<Runtime>().active() {
            Mode::Client => Some(
                div()
                    .flex_none()
                    .occlude()
                    .child(
                        HudButton::new(
                            "hdr-network",
                            if narrow_hdr { "NET" } else { managed::title() },
                            "LINK",
                        )
                        .small()
                        .theme(*t)
                        .track_focus(&self.network_focus)
                        .tab_stop(true)
                        .accessibility_id("network")
                        .aria_label(managed::title())
                        .on_click(|_, _, cx| managed::start(true, cx)),
                    )
                    .relative()
                    .children(guide::probe(Target::OpenPanel))
                    .into_any_element(),
            ),
            Mode::Server => Some(
                div()
                    .flex_none()
                    .occlude()
                    .child(
                        HudButton::new(
                            "hdr-console",
                            if narrow_hdr {
                                "SRV"
                            } else {
                                tr::server_console()
                            },
                            "SERVER",
                        )
                        .small()
                        .theme(*t)
                        .track_focus(&self.network_focus)
                        .tab_stop(true)
                        .accessibility_id("server-console")
                        .aria_label(tr::server_console())
                        .on_click(|_, _, cx| runtime::open_console(cx)),
                    )
                    .relative()
                    .children(guide::probe(Target::OpenConsole))
                    .into_any_element(),
            ),
            Mode::Local => None,
        };

        let close_aria = match self.settings.close_action {
            CloseAction::Tray => tr::close_tray(),
            CloseAction::Quit => tr::close_quit(),
        };

        // N13 요구 4: 양 OS 공통, 헤더 창 제어는 오직 2개(`접기` · `닫기`). 최소화·최대화 완전 제거.
        let win_controls = div()
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(div().w(px(1.)).h(px(32.)).mx(px(dim::S1)).bg(t.line))
            .child(
                HudWinCtrlButton::new(
                    "win-collapse",
                    HudIcon::Collapse,
                    tr::fold(),
                    tr::fold_aria(),
                )
                .theme(*t)
                .track_focus(&self.win_collapse_focus)
                .tab_stop(true)
                .accessibility_id("win-collapse")
                .on_click(cx.listener(|m, _, w, cx| m.collapse_to_minibar(w, cx))),
            )
            .child(
                HudWinCtrlButton::new("win-close", HudIcon::Close, tr::close(), close_aria)
                    .theme(*t)
                    .track_focus(&self.win_close_focus)
                    .tab_stop(true)
                    .accessibility_id("win-close")
                    .on_click(cx.listener(|m, _, w, cx| m.handle_close_request(w, cx))),
            );

        div()
            .w_full()
            .h(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if narrow_hdr { dim::S2 } else { dim::S3 }))
            .pl(px(pl_px))
            .pr(px(pr_px))
            .border_b_2()
            .border_color(border)
            // #10: 브랜드 + 개수 + 빈 공간 전체를 WindowControlArea::Drag로 지정.
            .child(
                div()
                    .id("header-drag")
                    .accessibility_id("header-drag")
                    .flex_1()
                    .min_w(px(110.))
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .window_control_area(WindowControlArea::Drag)
                    .when(!self.compact, |d| {
                        d.child(hazard(6., 10., border).w(px(34.)).h(px(22.)))
                    })
                    .child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::Brand)
                            .whitespace_nowrap()
                            .child("KANSEITO"),
                    )
                    .when(!narrow_hdr, |d| {
                        d.child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(if self.compact {
                                    HudType::Caption
                                } else {
                                    HudType::Ui
                                })
                                .whitespace_nowrap()
                                .child(count_text),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .occlude()
                    .child(
                        HudButton::new("hdr-add", tr::add(), "ADD")
                            .small()
                            .go()
                            .theme(*t)
                            .track_focus(&self.add_focus)
                            .tab_stop(true)
                            .accessibility_id("add")
                            .on_click(
                                cx.listener(|m, _, w, cx| m.open_form(None, Kind::Interval, w, cx)),
                            ),
                    )
                    .relative()
                    .children(
                        (!self.timers.is_empty())
                            .then(|| guide::probe(Target::Pick))
                            .flatten(),
                    ),
            )
            .children(mode_btn)
            .child(
                div()
                    .flex_none()
                    .occlude()
                    .child(settings_btn)
                    .relative()
                    .children(guide::probe(Target::Settings)),
            )
            .child(div().flex_none().occlude().child(quit_btn))
            .child(win_controls)
    }

    /// 켜진 모드에 관한 알림: 의무 때문에 client로 돈다 / 서버를 시작하지 못했다 등. 다음 시작까지 계속 보인다.
    fn render_runtime_bands(&self, t: &HudTheme, cx: &Context<Self>) -> Vec<Div> {
        let rt = cx.global::<Runtime>();
        let mut out = Vec::new();
        if let Some(e) = &rt.start_error {
            out.push(render_notice_band(
                t,
                true,
                tr::server_start_failed(),
                "SERVER START FAILED",
                tr::server_start_failed_body(tr::mode_name(rt.startup.configured), e),
            ));
        }
        let configured = tr::mode_name(rt.startup.configured);
        match &rt.startup.notice {
            Some(ModeNotice::ForcedClient { pending }) => out.push(render_notice_band(
                t,
                false,
                tr::forced_client(),
                "RUNNING AS CLIENT",
                tr::forced_client_body(configured, pending),
            )),
            Some(ModeNotice::Ambiguous) => out.push(render_notice_band(
                t,
                false,
                tr::mode_ambiguous(),
                "MODE NOT SET",
                tr::mode_ambiguous_body().to_string(),
            )),
            Some(ModeNotice::ObligationsUnreadable(e)) => out.push(render_notice_band(
                t,
                true,
                tr::obligations_unreadable(),
                "OBLIGATIONS UNREADABLE",
                tr::diagnostic(e),
            )),
            None => {}
        }
        out
    }

    fn render_error_band(&self, err: &str, t: &HudTheme) -> Div {
        div()
            .mx(px(dim::S4))
            .mt(px(dim::S4))
            .px(px(14.))
            .pl(px(10.))
            .py(px(10.))
            .border_2()
            .border_color(t.danger)
            .rounded(px(dim::RADIUS))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                hazard(7.0, 14.0, t.danger)
                    .w(px(30.))
                    .h(px(64.))
                    .flex_none(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(tr::read_failed()),
                            )
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("STORE READ FAILED")
                            })),
                    )
                    .child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::Code)
                            .child(mixed(tr::diagnostic(err), HudType::Code)),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(tr::retry_read()),
                    ),
            )
            .children(tr::secondary(|| {
                div()
                    .flex_none()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::EnMicro)
                    .child("RETRY 0.5S")
            }))
    }

    /// client 모드에서는 서버 알람 목록과 자리를 나누므로 계기판을 뺀다.
    /// `stacked`면 그 목록이 위에 있다. 제 높이만 써서 남는 자리를 목록에 준다.
    fn render_empty(&self, t: &HudTheme, stacked: bool, cx: &mut Context<Self>) -> Div {
        let client = cx.global::<Runtime>().active() == Mode::Client;
        let choices = [
            (Kind::Countdown, tr::countdown(), "COUNTDOWN", "add-empty"),
            (Kind::Interval, tr::interval(), "INTERVAL", "add-interval"),
            (Kind::Alarm, tr::alarm(), "ALARM", "add-alarm"),
        ];
        let dial = div()
            .relative()
            .size(px(280.))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(standby_dial(*t, self.live))
            .child(
                div()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::EnMed)
                    .child("T-MINUS"),
            )
            .child(seg7("00:00", 42., t.ink))
            .child(
                div()
                    .text_color(t.done)
                    .hud_type(HudType::En)
                    .child("STANDBY"),
            );
        div()
            .map(|d| {
                if stacked {
                    d.flex_none()
                } else {
                    d.flex_1().min_h_0()
                }
            })
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(dim::S4))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(840.))
                    .gap(px(dim::S4))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(dim::S3))
                            .child(
                                div()
                                    .bg(t.ink)
                                    .text_color(t.ground)
                                    .px(px(10.))
                                    .hud_type(HudType::EnLg)
                                    .child("KANSEITO"),
                            )
                            .child(div().flex_1().h(px(2.)).bg(t.ink))
                            .child(hazard(6., 11., t.ink).w(px(116.)).h(px(18.))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(44.))
                            .py(px(dim::S4))
                            .when(!self.compact && !client, |d| d.child(dial))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(dim::S4))
                                    .child(div().text_color(t.ink).hud_type(HudType::Hero).child(
                                        if client {
                                            tr::empty_mine()
                                        } else {
                                            tr::empty()
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::Ui)
                                            .child(tr::empty_hint()),
                                    )
                                    .child(div().flex().flex_wrap().gap(px(dim::S3)).children(
                                        choices.into_iter().enumerate().map(
                                            |(i, (kind, label, en, id))| {
                                                let button = HudButton::new(id, label, en)
                                                    .theme(*t)
                                                    .track_focus(&self.empty_add_focus[i])
                                                    .tab_stop(true)
                                                    .accessibility_id(id)
                                                    .on_click(cx.listener(move |m, _, w, cx| {
                                                        m.open_form(None, kind, w, cx)
                                                    }));
                                                if i == 0 {
                                                    guide::mark(Target::Pick, button.go())
                                                } else {
                                                    button.into_any_element()
                                                }
                                            },
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(dim::S3))
                                            .border_t_1()
                                            .border_color(t.line)
                                            .pt(px(dim::S3))
                                            .child(
                                                div()
                                                    .text_color(t.ink)
                                                    .hud_type(HudType::EnMed)
                                                    .child("CLI"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::Code)
                                                    .child(mixed(tr::example_cli(), HudType::Code)),
                                            ),
                                    ),
                            ),
                    )
                    .child(div().w_full().h(px(2.)).bg(t.line_sub)),
            )
    }

    /// 왼쪽 목록. client 모드에서는 서버에서 받은 알람을 맨 위에, 직접 만든 타이머를 그 아래에 한 목록으로 보인다.
    fn render_list_box(
        &self,
        t: &HudTheme,
        mode: Mode,
        managed: Option<AnyElement>,
    ) -> impl IntoElement {
        let scope = personal_scope(mode);
        let caption = scope.map(|s| {
            div()
                .flex_none()
                .w_full()
                .text_color(t.ink_soft)
                .hud_type(HudType::Caption)
                .child(s)
        });
        let rows = self.timers.keys().filter_map(|id| {
            self.rows
                .get(id)
                .cloned()
                .map(IntoElement::into_any_element)
        });
        let label = if managed.is_some() {
            Some(tr::all_alarms())
        } else {
            scope
        };
        let (above, rows): (_, Vec<AnyElement>) = match managed {
            Some(managed) => (
                None,
                std::iter::once(managed)
                    .chain(caption.map(|c| {
                        c.p(px(dim::S2))
                            .border_b_1()
                            .border_color(t.line)
                            .into_any_element()
                    }))
                    .chain(rows)
                    .collect(),
            ),
            None => (caption, rows.collect()),
        };
        div()
            .h_full()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(dim::S2))
            .children(above)
            .child(list_scroll(t, label, rows))
    }

    /// client 모드 전용: 연결 상태 머리와, 서버가 이 기기에 배정한 미확인·예정 알람 항목(읽기 전용).
    /// 렌더 중 DB를 읽지 않고 `managed::summary`의 캐시만 쓴다(바뀌면 managed가 창을 다시 그린다).
    fn render_managed(&self, t: &HudTheme, mode: Mode, cx: &App) -> Option<AnyElement> {
        if mode != Mode::Client {
            return None;
        }
        let status = managed::summary(cx);
        let status = status.as_deref();
        let health = status.map(managed::health);
        let now = Zoned::now();
        // 빈 목록·미연결에서는 제목 띠를 채우지 않고 테두리만 둬 '정상 배정 있음'처럼 보이지 않게 한다.
        let quiet = status.is_none_or(|s| s.pending.is_empty() && s.next.is_empty());
        let note = match status {
            None => Some(tr::managed_waiting()),
            Some(_) if quiet => health.and_then(managed::empty_note),
            Some(_) => None,
        };
        let problem =
            health.filter(|h| !matches!(h, managed::Health::Online | managed::Health::Connecting));
        let detail = |text: String, color: gpui::Hsla| {
            div()
                .w_full()
                .min_w_0()
                .text_color(color)
                .hud_type(HudType::CodeSm)
                .child(text)
        };
        let head = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(dim::S1))
            .p(px(dim::S2))
            .border_b_1()
            .border_color(t.line)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(dim::S2))
                    .child(
                        div()
                            .when(quiet, |d| {
                                d.border_1().border_color(t.ink_soft).text_color(t.ink_soft)
                            })
                            .when(!quiet, |d| d.bg(t.ink).text_color(t.ground))
                            .px(px(6.))
                            .hud_type(HudType::Sub)
                            .child(tr::managed_title()),
                    )
                    .children(tr::secondary(|| {
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::EnMicro)
                            .child("MANAGED · READ-ONLY")
                    })),
            )
            .children(status.filter(|s| !s.device.is_empty()).map(|s| {
                let address = s.source.split("   /").next().unwrap_or_default();
                detail(tr::managed_source(address), t.ink_soft)
            }))
            .children(problem.map(|h| {
                let color = match h {
                    managed::Health::Unpaired => t.ink_soft,
                    managed::Health::Rejected
                    | managed::Health::Revoked
                    | managed::Health::Expired
                    | managed::Health::Mismatch => t.danger,
                    _ => t.amber,
                };
                detail(managed::describe(h).into(), color)
            }))
            .children(
                problem
                    .filter(|_| !quiet)
                    .map(|_| detail(tr::managed_cached().into(), t.ink_soft)),
            )
            .children(note.map(|text| {
                div()
                    .w_full()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Note)
                    .child(text)
            }));
        Some(
            div()
                .relative()
                .children(guide::probe(Target::Managed))
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .child(head)
                .children(
                    status
                        .into_iter()
                        .flat_map(managed_rows)
                        .enumerate()
                        .map(|(i, (slot, unacked))| managed_card(i, slot, unacked, t, &now)),
                )
                .into_any_element(),
        )
    }
}

/// 테두리 안에서 세로로 스크롤하는 목록 틀.
fn list_scroll(
    t: &HudTheme,
    label: Option<&'static str>,
    rows: Vec<AnyElement>,
) -> impl IntoElement {
    div()
        .id("list-scroll")
        .role(Role::List)
        .when_some(label, |d, s| d.aria_label(s))
        .flex_1()
        .min_h_0()
        .w_full()
        .border_2()
        .border_color(t.ink_soft)
        .rounded(px(dim::RADIUS))
        .child(
            div()
                .w_full()
                .min_w_0()
                .pr(px(12.))
                .flex()
                .flex_col()
                .children(rows),
        )
        .overflow_y_scrollbar()
}

/// 서버에서 받은 알람 한 건. 이 PC에서 고칠 수 없으므로 고르거나 누를 수 없다.
fn managed_card(i: usize, slot: &Slot, unacked: bool, t: &HudTheme, now: &Zoned) -> AnyElement {
    let at = slot.at.to_zoned(now.time_zone().clone());
    let (state, color) = if unacked {
        (tr::managed_unacked(), t.amber)
    } else {
        (tr::managed_scheduled(), t.ink)
    };
    div()
        .id(("managed-slot", i))
        .role(Role::ListItem)
        .aria_label(format!(
            "{} · {} · {} · {} · {state}",
            tr::origin_server(),
            tr::local(slot.at, now),
            slot.title,
            slot.message,
        ))
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(dim::S1))
        .p(px(10.))
        .border_b_1()
        .border_color(t.line)
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(dim::S2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(t.ink)
                        .hud_type(HudType::Sub)
                        .child(mixed(slot.title.clone(), HudType::Sub)),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .border_1()
                        .border_color(color)
                        .text_color(color)
                        .hud_type(HudType::Caption)
                        .child(state),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_color(t.ink)
                .hud_type(HudType::Note)
                .child(mixed(slot.message.clone(), HudType::Note)),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(dim::S2))
                .child(origin_tag(true, t))
                .child(
                    div()
                        .ml_auto()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::CodeSm)
                        .child(at.strftime("%m-%d").to_string()),
                )
                .child(seg7(&at.strftime("%H:%M").to_string(), 18.0, color)),
        )
        .into_any_element()
}

/// 개인 목록 위에 붙일 범위 표기. local 모드에는 구분할 서버 쪽 목록이 없어 붙이지 않는다.
fn personal_scope(mode: Mode) -> Option<&'static str> {
    match mode {
        Mode::Local => None,
        Mode::Client => Some(tr::personal_client()),
        Mode::Server => Some(tr::personal_server()),
    }
}

/// 서버 배정 칸의 줄 순서: 미확인(true)을 먼저, 그다음 예정(false)을 서버가 준 순서대로.
fn managed_rows(s: &Status) -> impl Iterator<Item = (&Slot, bool)> {
    s.pending
        .iter()
        .map(|a| (&a.slot, true))
        .chain(s.next.iter().map(|slot| (slot, false)))
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let mode = cx.global::<Runtime>().active();
        self.sync_guide(mode, window, cx);
        let managed = self.render_managed(&t, mode, cx);
        // client 모드의 와이드 창은 내 타이머가 없어도 목록을 왼쪽에 둔다.
        let body: AnyElement = if self.timers.is_empty() && (self.compact || managed.is_none()) {
            let stacked = managed.is_some()
                && managed::summary(cx).is_some_and(|s| managed_rows(&s).next().is_some());
            let empty = self.render_empty(&t, stacked, cx);
            match managed {
                Some(managed) => div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .map(|d| {
                                if stacked {
                                    d.flex_1().min_h(px(120.))
                                } else {
                                    d.flex_none()
                                }
                            })
                            .w_full()
                            .flex()
                            .flex_col()
                            .px(px(dim::S4))
                            .pt(px(dim::S4))
                            .child(list_scroll(&t, Some(tr::managed_title()), vec![managed])),
                    )
                    .child(empty)
                    .into_any_element(),
                None => empty.into_any_element(),
            }
        } else if self.compact {
            // 축소 창(폭 < 1060): 이력·완료 보드는 목록 자리를 대신 쓰고 "뒤로"로 복귀(UC-12b, UC-13).
            match self.view_mode {
                ViewMode::History => {
                    let id = self.selected.clone().unwrap_or_default();
                    let title = self
                        .timers
                        .get(&id)
                        .map_or(String::new(), |tm| tm.title.clone());
                    let now = Zoned::now();
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(render_history(
                            &id,
                            &title,
                            &self.history,
                            &now,
                            true,
                            &self.hist_close_focus,
                            cx.listener(|m, _, w, cx| {
                                m.handle_action(MainAction::CloseSubView, w, cx)
                            }),
                        ))
                        .into_any_element()
                }
                ViewMode::Finished => div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.finished.clone())
                    .into_any_element(),
                ViewMode::Hud => div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(dim::S4))
                    .child(self.render_list_box(&t, mode, managed))
                    .into_any_element(),
            }
        } else {
            // 와이드(1100×720 기준): 목록 388 / 상세 664+ / 바깥·사이 여백 16.
            let right: AnyElement = match self.view_mode {
                _ if self.timers.is_empty() => div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.render_empty(&t, false, cx))
                    .into_any_element(),
                ViewMode::History => {
                    let id = self.selected.clone().unwrap_or_default();
                    let title = self
                        .timers
                        .get(&id)
                        .map_or(String::new(), |tm| tm.title.clone());
                    let now = Zoned::now();
                    render_history(
                        &id,
                        &title,
                        &self.history,
                        &now,
                        false,
                        &self.hist_close_focus,
                        cx.listener(|m, _, w, cx| m.handle_action(MainAction::CloseSubView, w, cx)),
                    )
                    .into_any_element()
                }
                ViewMode::Finished => self.finished.clone().into_any_element(),
                ViewMode::Hud => self.detail.clone().into_any_element(),
            };
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .gap(px(dim::S4))
                .p(px(dim::S4))
                .child(
                    div()
                        .w(px(388.))
                        .flex_none()
                        .h_full()
                        .child(self.render_list_box(&t, mode, managed)),
                )
                .child(div().flex_1().min_w(px(624.)).h_full().child(right))
                .into_any_element()
        };

        let modals: Vec<AnyElement> = self
            .modals
            .iter()
            .enumerate()
            .map(|(i, modal)| self.render_modal(i, modal, cx))
            .collect();
        let notice_stack = self.render_notices(&t, cx);

        let has_modal = !self.modals.is_empty();
        let win_border = if self.header_hot { t.danger } else { t.ink };
        let root = div()
            .id("main-root")
            .relative()
            .track_focus(&self.root_focus)
            .when(has_modal, |d| {
                d.key_context(MODAL_CONTEXT)
                    .on_action(cx.listener(Self::on_modal_tab))
                    .on_action(cx.listener(Self::on_modal_tab_prev))
                    .on_action(cx.listener(Self::on_modal_escape))
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(t.ground)
            .text_color(t.ink)
            .hud_type(HudType::Body)
            .capture_key_down(cx.listener(Self::capture_key_down))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.render_header(&t, window, cx))
            .children(
                self.load_err
                    .as_deref()
                    .map(|e| self.render_error_band(e, &t)),
            )
            .children(self.render_runtime_bands(&t, cx))
            .child(body)
            .children(modals)
            .children(notice_stack)
            .children(guide::overlay(Place::Hud));
        // macOS의 OS 둥근 모서리가 사각 외곽선을 자르지 않게(Windows는 기존 사각 1px 그대로).
        window_border(root, 1.0, win_border, 0.0)
    }
}

/// 모드 알림 띠. `danger`이면 위험색, 아니면 주의색(amber).
fn render_notice_band(
    t: &HudTheme,
    danger: bool,
    title: &'static str,
    en: &'static str,
    body: String,
) -> Div {
    let color = if danger { t.danger } else { t.amber };
    div()
        .mx(px(dim::S4))
        .mt(px(dim::S4))
        .px(px(14.))
        .pl(px(10.))
        .py(px(10.))
        .border_2()
        .border_color(color)
        .rounded(px(dim::RADIUS))
        .flex()
        .items_center()
        .gap(px(14.))
        .child(hazard(7.0, 14.0, color).w(px(30.)).h(px(48.)).flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(dim::S2))
                        .child(div().text_color(t.ink).hud_type(HudType::Sub).child(title))
                        .children(tr::secondary(|| {
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::EnMicro)
                                .child(en)
                        })),
                )
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(body),
                ),
        )
}

fn primary_work_bounds(cx: &App) -> Bounds<gpui::Pixels> {
    cx.primary_display()
        .map(|d| d.visible_bounds())
        .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(720.))))
}

type BannerSlots = Rc<RefCell<BannerSlotTable<AnyWindowHandle>>>;
type EdgeGlowSlot = Rc<RefCell<Option<AnyWindowHandle>>>;

/// N13 요구 4: 고정 `1100×720` 비리사이즈 메인 창(Windows: `WS_THICKFRAME | WS_MAXIMIZEBOX` 제거).
#[cfg(windows)]
fn strip_resize_and_maximize(window: &Window) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SetWindowLongW, SetWindowPos, WS_MAXIMIZEBOX, WS_THICKFRAME,
    };
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    // SAFETY: 이 프로세스가 소유한 유효한 HWND.
    unsafe {
        let cur = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let next = cur & !(WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0);
        if next != cur {
            SetWindowLongW(hwnd, GWL_STYLE, next as i32);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

#[cfg(windows)]
fn configure_main_window(window: &Window) {
    strip_resize_and_maximize(window);
}

#[cfg(target_os = "macos")]
fn configure_main_window(window: &Window) {
    use objc2_app_kit::{NSView, NSWindowStyleMask};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::AppKit(h) = handle.as_raw()
    {
        // SAFETY: AppKitWindowHandle::ns_view는 메인 스레드에서 GPUI가 소유한 유효한 NSView다.
        let view = unsafe { h.ns_view.cast::<NSView>().as_ref() };
        if let Some(ns_window) = view.window() {
            // Resizable 비트 제거 시 macOS 리사이즈 및 줌 버튼 확대가 함께 차단된다.
            let mask = ns_window.styleMask();
            ns_window.setStyleMask(mask & !NSWindowStyleMask::Resizable);
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn configure_main_window(_window: &Window) {}

#[cfg(windows)]
fn configure_approval_popup_window(window: &Window) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongW, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SetWindowLongW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    strip_resize_and_maximize(window);
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    // SAFETY: 이 프로세스가 소유한 유효한 HWND.
    unsafe {
        let cur = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let next =
            (cur & !WS_EX_APPWINDOW.0) | WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
        SetWindowLongW(hwnd, GWL_EXSTYLE, next as i32);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(target_os = "macos")]
fn configure_approval_popup_window(window: &Window) {
    use objc2_app_kit::{NSFloatingWindowLevel, NSWindowCollectionBehavior};
    with_ns_window(window, |ns_window| {
        ns_window.setLevel(NSFloatingWindowLevel);
        let behavior = ns_window.collectionBehavior();
        ns_window.setCollectionBehavior(behavior | NSWindowCollectionBehavior::CanJoinAllSpaces);
    });
}

#[cfg(not(any(windows, target_os = "macos")))]
fn configure_approval_popup_window(_window: &Window) {}

/// 알림창 종류. macOS는 다른 앱의 전체 화면 위에 비활성 패널(`PopUp`)만 보인다. Windows의 `PopUp`은 Alt+Tab에서
/// 빠지므로 보통 창을 쓴다.
fn alert_kind() -> WindowKind {
    if cfg!(target_os = "macos") {
        WindowKind::PopUp
    } else {
        WindowKind::Normal
    }
}

/// 미니 바와 확인이 필요한 알림창을 다른 창 위에 둔다. 포커스는 가져오지 않는다.
#[cfg(windows)]
fn keep_on_top(window: &Window) {
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    strip_resize_and_maximize(window);
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    // SAFETY: 이 프로세스가 소유한 유효한 HWND.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(target_os = "macos")]
fn keep_on_top(window: &Window) {
    use objc2_app_kit::{NSFloatingWindowLevel, NSWindowCollectionBehavior};
    with_ns_window(window, |ns_window| {
        ns_window.setLevel(NSFloatingWindowLevel);
        let behavior = ns_window.collectionBehavior();
        ns_window.setCollectionBehavior(
            behavior
                | NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    });
}

#[cfg(not(any(windows, target_os = "macos")))]
fn keep_on_top(_window: &Window) {}

fn close_minibar(slot: &SharedMiniBar, cx: &mut App) {
    if let Some(handle) = slot.borrow_mut().take() {
        let _ = handle.update(cx, |_, w, _| w.remove_window());
    }
}

/// UC-23 항상 위 접기 미니 바(`480×48`)를 기본 모니터 상단 중앙에 연다.
fn open_minibar(
    store: Store,
    slot: SharedMiniBar,
    main_handle: AnyWindowHandle,
    main_entity: gpui::WeakEntity<Main>,
    cx: &mut App,
) {
    // 기존 미니 바가 열려 있으면 교체해 중복 창을 막는다.
    close_minibar(&slot, cx);

    let vis = primary_work_bounds(cx);
    let x = vis.origin.x + ((vis.size.width - px(MINIBAR_W)) / 2.0).max(px(0.));
    let y = vis.origin.y + px(MINIBAR_TOP_OFFSET);
    let bounds = Bounds::new(point(x, y), size(px(MINIBAR_W), px(MINIBAR_H)));
    let slot_fill = slot.clone();
    let slot_expand = slot.clone();

    #[cfg(windows)]
    let titlebar = Some(TitlebarOptions {
        title: Some("kanseito minibar".into()),
        appears_transparent: true,
        traffic_light_position: None,
    });
    #[cfg(not(windows))]
    let titlebar = None;

    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_decorations: Some(WindowDecorations::Client),
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            is_resizable: false,
            is_minimizable: false,
            is_movable: true,
            titlebar,
            ..Default::default()
        },
        move |window, cx| {
            keep_on_top(window);
            *slot_fill.borrow_mut() = Some(Window::window_handle(window));
            let on_expand: super::hud::overlays::ExpandFn = Rc::new(move |mb_win, cx| {
                *slot_expand.borrow_mut() = None;
                mb_win.remove_window();
                let main_ent = main_entity.clone();
                let _ = main_handle.update(cx, |_, w, cx| {
                    show_and_activate(w, cx);
                    let _ = main_ent.update(cx, |m, cx| m.set_live(true, cx));
                });
            });
            let v = cx.new(|cx| MiniBarView::new(store, on_expand, cx));
            cx.new(|cx| Root::new(v, window, cx))
        },
    )
    .detach();
}

#[cfg(windows)]
fn configure_banner_window(window: &Window) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongW, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SetWindowLongW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    // SAFETY: 이 프로세스가 소유한 유효한 HWND.
    unsafe {
        let cur = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let next =
            (cur & !WS_EX_APPWINDOW.0) | WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
        SetWindowLongW(hwnd, GWL_EXSTYLE, next as i32);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// macOS: GPUI가 `WindowKind::PopUp`을 `NSPanel`(`hidesOnDeactivate`·`canHide` 기본 YES)로 만들므로
/// 다른 앱 사용 중이거나 `cx.hide()`(NSApp.hide)로 숨긴 동안에도 미니 바·배너·글로우가 보이게 두 값을 끄고
/// `orderFrontRegardless()`로 비활성 상태에서도 명시적으로 화면에 올린다(`N12C-R1-3`, `N13B-R1-1`).
#[cfg(target_os = "macos")]
fn with_ns_window(window: &Window, f: impl FnOnce(&objc2_app_kit::NSWindow)) {
    use objc2_app_kit::NSView;
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::AppKit(h) = handle.as_raw()
    {
        // SAFETY: AppKitWindowHandle::ns_view는 메인 스레드에서 GPUI가 소유한 유효한 NSView다.
        let view = unsafe { h.ns_view.cast::<NSView>().as_ref() };
        if let Some(ns_window) = view.window() {
            ns_window.setHidesOnDeactivate(false);
            ns_window.setCanHide(false);
            f(&ns_window);
            ns_window.orderFrontRegardless();
        }
    }
}

#[cfg(target_os = "macos")]
fn configure_banner_window(window: &Window) {
    with_ns_window(window, |_| {});
}

#[cfg(not(any(windows, target_os = "macos")))]
fn configure_banner_window(_window: &Window) {}

#[cfg(windows)]
fn configure_edge_glow_window(window: &Window) {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongW, HWND_TOPMOST, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos,
        WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    // SAFETY: 이 프로세스가 소유한 유효한 HWND.
    unsafe {
        let cur = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let next = (cur & !WS_EX_APPWINDOW.0)
            | WS_EX_LAYERED.0
            | WS_EX_TRANSPARENT.0
            | WS_EX_NOACTIVATE.0
            | WS_EX_TOPMOST.0
            | WS_EX_TOOLWINDOW.0;
        SetWindowLongW(hwnd, GWL_EXSTYLE, next as i32);
        if (cur & WS_EX_NOREDIRECTIONBITMAP.0) == 0 {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(target_os = "macos")]
fn configure_edge_glow_window(window: &Window) {
    with_ns_window(window, |ns_window| {
        // 보통 창보다는 위, `keep_on_top` 알림창보다는 아래.
        ns_window.setLevel(objc2_app_kit::NSFloatingWindowLevel - 1);
        ns_window.setIgnoresMouseEvents(true);
        ns_window.setHasShadow(false);
    });
}

#[cfg(not(any(windows, target_os = "macos")))]
fn configure_edge_glow_window(_window: &Window) {}

/// UC-19 상단 HUD 배너: 560×88, 프레임리스, 최상위·비활성(`WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`).
/// 동시 발화 시 최대 4단 세로 오프셋 스택, 가득 차면 가장 오래된 슬롯을 닫고 교체한다.
fn open_banner(ctx: &Ctx, notice: Notice, slots: &BannerSlots, cx: &mut App) {
    let open_windows = cx.windows();
    let pick = slots.borrow_mut().reserve(|h| open_windows.contains(h));
    if let Some(oldest) = pick.evict {
        let _ = oldest.update(cx, |_, w, _| w.remove_window());
    }
    let (slot_idx, slot_seq) = (pick.idx, pick.seq);

    let vis = primary_work_bounds(cx);
    let x = vis.origin.x + ((vis.size.width - px(BANNER_W)) / 2.0).max(px(0.));
    let y = vis.origin.y + px(BANNER_TOP_OFFSET + (slot_idx as f32) * (BANNER_H + BANNER_SLOT_GAP));
    let bounds = Bounds::new(point(x, y), size(px(BANNER_W), px(BANNER_H)));
    let have_gif = THEME_NAMES.map(|n| ctx.gif_path(n).is_file());
    let theme_dir = ctx.theme.clone();
    let slots_c = slots.clone();

    #[cfg(windows)]
    let titlebar = Some(TitlebarOptions {
        title: Some(format!("kanseito banner · {}", notice.title).into()),
        appears_transparent: true,
        traffic_light_position: None,
    });
    #[cfg(not(windows))]
    let titlebar = None;

    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_decorations: Some(WindowDecorations::Client),
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            is_resizable: false,
            is_minimizable: false,
            is_movable: true,
            titlebar,
            ..Default::default()
        },
        move |window, cx| {
            configure_banner_window(window);
            slots_c
                .borrow_mut()
                .fill(slot_idx, slot_seq, Window::window_handle(window));
            let v = cx.new(|cx| BannerView::new(theme_dir, have_gif, notice, window, cx));
            cx.new(|cx| Root::new(v, window, cx))
        },
    )
    .detach();
}

/// UC-20 화면 테두리 글로우 오버레이: 투명·클릭 통과·최상위·비활성 프레임리스 창(6초 후 자동 소멸).
fn open_edge_glow(slot: &EdgeGlowSlot, message: Option<String>, cx: &mut App) {
    if let Some(prev) = slot.borrow_mut().take() {
        let _ = prev.update(cx, |_, w, _| w.remove_window());
    }
    open_glow(slot, primary_work_bounds(cx), None, false, message, cx);
}

fn open_glow(
    slot: &EdgeGlowSlot,
    bounds: Bounds<gpui::Pixels>,
    display_id: Option<gpui::DisplayId>,
    code102: bool,
    message: Option<String>,
    cx: &mut App,
) {
    let slot = Rc::downgrade(slot);
    let red = display_id.is_some();

    #[cfg(windows)]
    let titlebar = Some(TitlebarOptions {
        title: Some(
            if red {
                "kanseito red-alert"
            } else {
                "kanseito edge-glow"
            }
            .into(),
        ),
        appears_transparent: true,
        traffic_light_position: None,
    });
    #[cfg(not(windows))]
    let titlebar = None;

    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            display_id,
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            is_resizable: false,
            is_minimizable: false,
            is_movable: false,
            titlebar,
            ..Default::default()
        },
        move |window, cx| {
            configure_edge_glow_window(window);
            if let Some(slot) = slot.upgrade() {
                *slot.borrow_mut() = Some(Window::window_handle(window));
            } else {
                // 비동기 창 생성 전에 마지막 팝업을 닫은 경우.
                window.on_next_frame(|w, _| w.remove_window());
            }
            // Root를 감싸지 않아 창 중앙 배경이 불투명하게 칠해지지 않고 완전 투명을 유지한다.
            cx.new(|cx| EdgeGlowView::new(red, code102, message, window, cx))
        },
    )
    .detach();
}

struct ActiveAlert {
    id: String,
    dispatch: NotifyDispatch,
    message: Option<String>,
}

#[derive(Default)]
struct RedAlerts {
    active: Vec<ActiveAlert>,
    code102: bool,
    message: Option<String>,
    screens: Vec<EdgeGlowSlot>,
}

impl RedAlerts {
    fn refresh(&mut self, cx: &mut App) {
        sound::set_siren(
            self.active
                .iter()
                .filter_map(|a| a.dispatch.loop_sound())
                .max(),
        );
        // 최고 단계 중 마지막으로 열린 경보의 메시지를 표시한다.
        let top = self.active.iter().max_by_key(|a| a.dispatch.code102());
        let code102 = top.is_some_and(|a| a.dispatch.code102());
        let message = top.and_then(|a| a.message.clone());
        if top.is_none() || self.code102 != code102 || self.message != message {
            self.code102 = code102;
            self.message = message;
            for slot in self.screens.drain(..) {
                if let Some(handle) = slot.borrow_mut().take() {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                }
            }
        }
        if !self.active.is_empty() && self.screens.is_empty() {
            for display in cx.displays() {
                let slot = Rc::new(RefCell::new(None));
                open_glow(
                    &slot,
                    display.bounds(),
                    Some(display.id()),
                    code102,
                    self.message.clone(),
                    cx,
                );
                self.screens.push(slot);
            }
        }
    }
}

// ───── 로컬 PIN 미확인 회차 창 (계획 §2·§6 03) ─────

/// 회차 하나를 가리키는 적색 경보 id(타이머 id와 겹치지 않게).
fn pin_key(a: &Alert) -> String {
    format!("pin:{}@{}", a.timer, a.at)
}

/// 확인창은 항상 띄운다. 배너·테두리 글로우는 확인창이 대신한다. 소리·적색·토스트는 설정을 따른다.
fn pin_dispatch(a: &Alert, cfg: &Settings) -> NotifyDispatch {
    let n = Notice {
        timer_id: a.timer.clone(),
        title: a.title.clone(),
        body: FIRED_BODY.into(),
        kind: NoticeKind::Fired,
        schedule_kind: Some(a.kind),
        notify_override: a.notify.clone(),
    };
    let mut d = resolve_notify_dispatch(&n, cfg);
    d.app_popup = true;
    d.banner = false;
    d.edge_glow = false;
    d
}

/// 미확인 회차를 모두 담는 창 하나. 창이 없어져도 회차는 장부에 남아 다시 연다.
#[derive(Default)]
struct PinWindow {
    handle: Option<AnyWindowHandle>,
    view: Option<Entity<PinAlertView>>,
    opening: bool,
    /// 창 생성 실패 뒤 다시 열 시각(표시 실패: 반복음 없이 기다린다).
    retry_at: Option<std::time::Instant>,
    /// 이미 알린(소리·토스트) 회차와 그때의 경보 조합. 앱을 다시 켜면 다시 알린다.
    known: BTreeMap<String, NotifyDispatch>,
}

type SharedPins = Rc<RefCell<PinWindow>>;

/// 새 회차 알림: 음소거가 아니면 소리(반복음은 적색 경보 그룹)·토스트. 창이 뜬 뒤에만 부른다.
fn pin_announce(a: &Alert, d: NotifyDispatch, alerts: &Rc<RefCell<RedAlerts>>, cx: &mut App) {
    if a.muted {
        return;
    }
    if let Some((cue, sound_on)) = d.sound_event
        && d.loop_sound().is_none()
    {
        sound::handle_event_at(cue, sound_on, d.volume);
    }
    if d.red {
        let mut group = alerts.borrow_mut();
        group.active.push(ActiveAlert {
            id: pin_key(a),
            dispatch: d,
            message: a.message.clone(),
        });
        group.refresh(cx);
    }
    if d.os_toast {
        let title = a.title.clone();
        let body = tr::pin_toast().to_owned();
        let delivery = cx.background_spawn(async move { toast(&title, &body) });
        cx.spawn(async move |_| {
            if let Err(e) = delivery.await {
                eprintln!("{}", tr::toast_error(e));
            }
        })
        .detach();
    }
}

fn pin_silence(key: &str, alerts: &Rc<RefCell<RedAlerts>>, cx: &mut App) {
    let mut group = alerts.borrow_mut();
    let before = group.active.len();
    group.active.retain(|x| x.id != key);
    if group.active.len() != before {
        group.refresh(cx);
    }
}

fn pin_mark_shown(store: &Store, alerts: &[Alert], cx: &mut App) {
    let keys: Vec<(String, Timestamp)> = alerts
        .iter()
        .filter(|a| !a.shown)
        .map(|a| (a.timer.clone(), a.at))
        .collect();
    if keys.is_empty() {
        return;
    }
    let store = store.clone();
    cx.background_spawn(async move {
        for (id, at) in keys {
            if let Err(e) = local_pin::mark_shown(&store, &id, at) {
                eprintln!("로컬 PIN 표시 기록 실패 {id}@{at}: {e}");
            }
        }
    })
    .detach();
}

/// 장부의 미확인 목록에 창을 맞춘다(1초마다).
fn sync_pins(
    ctx: &Ctx,
    pins: &SharedPins,
    alerts: &Rc<RefCell<RedAlerts>>,
    settings: &SharedSettings,
    list: Vec<Alert>,
    cx: &mut App,
) {
    let cfg = settings.borrow().clone();
    let items: Vec<PinItem> = list
        .iter()
        .map(|a| PinItem {
            alert: a.clone(),
            red: pin_dispatch(a, &cfg).red,
        })
        .collect();
    // 다른 경로로 닫힌 회차(다른 창·재시작 전 확인)의 효과를 정리한다.
    let live: Vec<String> = list.iter().map(pin_key).collect();
    let gone: Vec<String> = pins
        .borrow()
        .known
        .keys()
        .filter(|k| !live.contains(k))
        .cloned()
        .collect();
    for k in &gone {
        pins.borrow_mut().known.remove(k);
        pin_silence(k, alerts, cx);
    }

    let (handle, view, opening, retry_at) = {
        let st = pins.borrow();
        (st.handle, st.view.clone(), st.opening, st.retry_at)
    };
    // 사용자가 OS로 창을 없앴으면 다시 연다(회차는 그대로).
    let handle = handle.filter(|h| cx.windows().contains(h));
    if handle.is_none() && view.is_some() {
        let mut st = pins.borrow_mut();
        st.handle = None;
        st.view = None;
    }
    if let (Some(h), Some(v)) = (handle, view.clone()) {
        if items.is_empty() {
            if !v.read(cx).lingers() {
                let _ = h.update(cx, |_, w, _| w.remove_window());
                let mut st = pins.borrow_mut();
                st.handle = None;
                st.view = None;
            }
            return;
        }
        let shown = items.clone();
        let _ = h.update(cx, |_, w, cx| {
            v.update(cx, |p, cx| p.set_items(shown, w, cx))
        });
        pin_fresh(ctx, pins, alerts, &list, &cfg, cx);
        return;
    }
    if items.is_empty() || opening || retry_at.is_some_and(|r| std::time::Instant::now() < r) {
        return;
    }
    pins.borrow_mut().opening = true;
    open_pin_window(ctx, pins, alerts, items, list, cfg, cx);
}

/// 창에 들어간 새 회차를 알리고 표시됨으로 기록한다.
fn pin_fresh(
    ctx: &Ctx,
    pins: &SharedPins,
    alerts: &Rc<RefCell<RedAlerts>>,
    list: &[Alert],
    cfg: &Settings,
    cx: &mut App,
) {
    for a in list {
        let key = pin_key(a);
        if pins.borrow().known.contains_key(&key) {
            continue;
        }
        let d = pin_dispatch(a, cfg);
        pins.borrow_mut().known.insert(key, d);
        pin_announce(a, d, alerts, cx);
    }
    pin_mark_shown(&ctx.store, list, cx);
}

fn open_pin_window(
    ctx: &Ctx,
    pins: &SharedPins,
    alerts: &Rc<RefCell<RedAlerts>>,
    items: Vec<PinItem>,
    list: Vec<Alert>,
    cfg: Settings,
    cx: &mut App,
) {
    let store = ctx.store.clone();
    let on_mute: MuteFn = {
        let (pins, alerts) = (pins.clone(), alerts.clone());
        Rc::new(move |a: &Alert, muted: bool, cx: &mut App| {
            let key = pin_key(a);
            if muted {
                pin_silence(&key, &alerts, cx);
                return;
            }
            let d = pins.borrow().known.get(&key).copied();
            if let Some(d) = d.filter(|d| d.red) {
                let mut group = alerts.borrow_mut();
                group.active.push(ActiveAlert {
                    id: key,
                    dispatch: d,
                    message: a.message.clone(),
                });
                group.refresh(cx);
            }
        })
    };
    let on_done: DoneFn = {
        let (pins, alerts) = (pins.clone(), alerts.clone());
        Rc::new(move |a: &Alert, cx: &mut App| {
            let key = pin_key(a);
            pins.borrow_mut().known.remove(&key);
            pin_silence(&key, &alerts, cx);
        })
    };
    let slot = pins.clone();
    #[cfg(windows)]
    let titlebar = Some(TitlebarOptions {
        title: Some("kanseito · LOCAL PIN".into()),
        appears_transparent: true,
        traffic_light_position: None,
    });
    #[cfg(not(windows))]
    let titlebar = None;
    let open = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(PIN_W), px(PIN_H)),
                cx,
            ))),
            window_decorations: Some(WindowDecorations::Client),
            kind: alert_kind(),
            // 키 입력을 가로채지 않는다: 사용자가 창을 눌러 활성화한 뒤 입력한다.
            focus: false,
            show: true,
            is_resizable: false,
            is_minimizable: false,
            titlebar,
            ..Default::default()
        },
        move |window, cx| {
            keep_on_top(window);
            let view = cx.new(|cx| PinAlertView::new(store, items, on_mute, on_done, window, cx));
            guide::yield_to(&view, cx);
            let for_close = view.clone();
            // 닫기 요청(Alt+F4·OS)은 확인이 아니다: 미확인이면 닫지 않고 안내한다.
            window.on_window_should_close(cx, move |_, cx| {
                for_close.update(cx, |v, cx| v.refuse_close(cx))
            });
            {
                let mut st = slot.borrow_mut();
                st.handle = Some(Window::window_handle(window));
                st.view = Some(view.clone());
            }
            cx.new(|cx| Root::new(view, window, cx))
        },
    );
    let (ctx, pins, alerts) = (ctx.clone(), pins.clone(), alerts.clone());
    cx.spawn(async move |cx| {
        let opened = open.await;
        cx.update(|cx| {
            pins.borrow_mut().opening = false;
            match opened {
                Ok(_) => {
                    pins.borrow_mut().retry_at = None;
                    pin_fresh(&ctx, &pins, &alerts, &list, &cfg, cx);
                }
                Err(error) => {
                    // 표시 실패: 반복음·적색 효과를 시작하지 않고 30초 뒤 다시 연다.
                    eprintln!("로컬 PIN 확인창 열기 실패: {error}");
                    let mut st = pins.borrow_mut();
                    st.handle = None;
                    st.view = None;
                    st.retry_at = Some(std::time::Instant::now() + Duration::from_secs(30));
                }
            }
        });
    })
    .detach();
}

fn open_popup(
    ctx: &Ctx,
    notice: Notice,
    dispatch: NotifyDispatch,
    alerts: &Rc<RefCell<RedAlerts>>,
    cx: &mut App,
) {
    let alerts = alerts.clone();
    let have_gif = THEME_NAMES.map(|n| ctx.gif_path(n).is_file());
    let theme_dir = ctx.theme.clone();
    // N12B-R1-5: macOS에서 titlebar: Some(...)은 NSWindowStyleMask::Closable을 추가해 OS 신호등을 노출하므로
    // 비-Windows에서는 titlebar: None으로 완전 프레임리스 팝업을 띄운다(Windows는 UIA 제목 식별을 위해 유지).
    #[cfg(windows)]
    let titlebar = Some(TitlebarOptions {
        title: Some(format!("kanseito · {}", notice.title).into()),
        appears_transparent: true,
        traffic_light_position: None,
    });
    #[cfg(not(windows))]
    let titlebar = None;
    let open = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(ALERT_W), px(ALERT_H)),
                cx,
            ))),
            window_decorations: Some(WindowDecorations::Client),
            kind: if dispatch.red {
                WindowKind::PopUp
            } else {
                alert_kind()
            },
            // 입력 중이던 Esc·Space가 알림을 닫지 않게 포커스를 가져오지 않는다.
            focus: false,
            is_resizable: false,
            is_minimizable: false,
            titlebar,
            ..Default::default()
        },
        move |window, cx| {
            let id = notice.timer_id.clone();
            let message = notice.message().map(str::to_owned);
            let v = cx.new(|cx| PopupView::new(theme_dir, have_gif, notice, dispatch, window, cx));
            guide::yield_to(&v, cx);
            keep_on_top(window);
            if dispatch.red {
                {
                    let mut group = alerts.borrow_mut();
                    group.active.push(ActiveAlert {
                        id: id.clone(),
                        dispatch,
                        message,
                    });
                    group.refresh(cx);
                }
                cx.observe_release(&v, move |_, cx| {
                    let mut group = alerts.borrow_mut();
                    group.active.retain(|a| a.id != id);
                    group.refresh(cx);
                })
                .detach();
            }
            cx.new(|cx| Root::new(v, window, cx))
        },
    );
    cx.spawn(async move |_| {
        if let Err(error) = open.await {
            eprintln!("알림창 열기 실패: {error}");
            // 끌 수 없는 반복음 대신 한 번만 알린다.
            if let Some((cue, true)) = dispatch.sound_event
                && dispatch.loop_sound().is_some()
            {
                sound::handle_event_at(cue, true, dispatch.volume);
            }
        }
    })
    .detach();
}

// ───── 토스트·창 표시·가시성 판정 (#9) ─────

/// shortcut: 발신자 AUMID는 notify-rust 기본값(Windows PowerShell). kanseito AUMID는 시작 메뉴 바로가기나
/// HKCU 등록이 있어야 토스트가 표시되는데, 이는 전역 설정 변경이라 사용자 승인 후(N7 자동시작과 함께) 한다.
fn toast(summary: &str, body: &str) -> Result<(), String> {
    notify_rust::Notification::new()
        .summary(summary)
        .body(body)
        .show()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(windows)]
fn hwnd_of(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    if let Ok(h) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(h) = h.as_raw()
    {
        return Some(windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _));
    }
    None
}

/// #9: 창이 화면에 보이고(숨김 아님) 최소화되지 않았는지(`IsIconic` 아님).
/// 포커스 상실(`!is_window_active`)로는 멈추지 않는다.
#[cfg(windows)]
fn is_window_live(window: &Window) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
    let Some(hwnd) = hwnd_of(window) else {
        return window_live_gate(false, window.is_visible(), false);
    };
    // SAFETY: 이 프로세스가 소유한 유효한 HWND.
    let (os_visible, os_minimized) =
        unsafe { (IsWindowVisible(hwnd).as_bool(), IsIconic(hwnd).as_bool()) };
    window_live_gate(false, os_visible, os_minimized)
}

/// #9: 비-Windows(macOS `NSWindowOcclusionState::Visible` 등)에서도 포커스가 아니라 가시성으로만 판정한다.
#[cfg(not(windows))]
fn is_window_live(window: &Window) -> bool {
    window_live_gate(false, window.is_visible(), false)
}

#[cfg(windows)]
fn set_visible(window: &Window, visible: bool, _cx: &mut App) {
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    };
    if let Some(hwnd) = hwnd_of(window) {
        // SAFETY: 이 프로세스가 소유한 유효한 HWND.
        unsafe {
            // 최소화된 창은 SW_SHOW로 복원되지 않는다.
            let cmd = match (visible, IsIconic(hwnd).as_bool()) {
                (false, _) => SW_HIDE,
                (true, true) => SW_RESTORE,
                (true, false) => SW_SHOW,
            };
            let _ = ShowWindow(hwnd, cmd);
            if visible {
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn set_visible(window: &Window, visible: bool, cx: &mut App) {
    if visible {
        cx.activate(true);
        window.activate_window();
    } else {
        cx.hide();
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn set_visible(window: &Window, visible: bool, _cx: &mut App) {
    if visible {
        window.activate_window();
    }
}

/// N12B-R1-5: Windows `--hidden`(show: false) 첫 복원 시 `gpui-pre-windows`가 `activate()`에서
/// `initial_placement`(중앙 1100×720)를 적용하므로 `activate_window()`를 먼저 호출해 `CW_USEDEFAULT` 순간 점프를 막고,
/// 이어서 `set_visible(true)`로 최소화(`SW_RESTORE`)·숨김(`SW_SHOW`) 해제를 보장한다.
fn show_and_activate(window: &mut Window, cx: &mut App) {
    configure_main_window(window);
    window.activate_window();
    set_visible(window, true, cx);
    configure_main_window(window);
}

fn timers_file_sig(store: &Store) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(store.dir().join("timers.json")).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn refresh_tray_from_store(store: &Store, tray: &SharedTray) {
    if let Ok(timers) = store.list(Timestamp::now()) {
        let now = Zoned::now();
        let (state, tip) = compute_tray_state(&timers, &now);
        if let Some(t) = tray.borrow_mut().as_mut() {
            t.update(state, &tip);
        }
    }
}

pub fn run(
    ctx: Ctx,
    mut show_rx: Receiver<()>,
    notice_rx: UnboundedReceiver<Notice>,
    auto_toast: bool,
    hidden: bool,
    rt: Runtime,
) {
    let app = gpui_platform::application();
    super::deep_link::listen(&app);
    app.run(move |cx: &mut App| {
        let (server_on, client_on) = rt.active().runs();
        cx.set_global(rt);
        gpui_component::init(cx);
        // GPUI의 기본값은 false다. 시작할 때 OS 접근성 설정을 모든 창에 한 번 적용한다.
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::{
                SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
            };
            let mut animate = windows::core::BOOL::default();
            // SAFETY: GET 동작은 호출 동안 유효한 BOOL 한 개에만 기록한다.
            let read = unsafe {
                SystemParametersInfoW(
                    SPI_GETCLIENTAREAANIMATION,
                    0,
                    Some(std::ptr::from_mut(&mut animate).cast()),
                    Default::default(),
                )
            };
            if read.is_ok() {
                cx.set_reduce_motion(!animate.as_bool());
            }
        }
        #[cfg(target_os = "macos")]
        cx.set_reduce_motion(
            objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion(),
        );
        cx.bind_keys([
            KeyBinding::new("tab", ModalTab, Some(MODAL_CONTEXT)),
            KeyBinding::new("shift-tab", ModalTabPrev, Some(MODAL_CONTEXT)),
            KeyBinding::new("escape", ModalEscape, Some(MODAL_CONTEXT)),
        ]);
        let init_settings = settings::load(ctx.store.dir()).settings;
        tr::activate(init_settings.language);
        super::hud::fonts::register(cx);
        super::hud::apply_component_theme(cx, &HudTheme::normal());
        // Windows 기본(스크롤바 자동 숨김)은 마우스를 올려야 보인다. 승인·명령이 잘렸음을 늘 보이게(N5-R1-01).
        gpui_component::Theme::set_scrollbar_mode(
            gpui_component::scroll::ScrollbarMode::Always,
            cx,
        );

        // 요구 1(UC-22): 시스템 트레이 상주 + 네이티브 우클릭 메뉴(열기 / 설정… / 종료).
        let init_timers = ctx.store.list(Timestamp::now()).unwrap_or_default();
        let (init_tray_state, init_tray_tip) = compute_tray_state(&init_timers, &Zoned::now());
        let (tray_ctrl, mut tray_rx) =
            match TrayController::new(init_tray_state, &init_tray_tip, server_on) {
                Ok((ctrl, rx)) => (Some(ctrl), Some(rx)),
                Err(e) => {
                    eprintln!("{}", tr::tray_error(e));
                    (None, None)
                }
            };
        let tray: SharedTray = Rc::new(RefCell::new(tray_ctrl));
        let mini_bar: SharedMiniBar = Rc::new(RefCell::new(None));

        let close_action = Rc::new(Cell::new(init_settings.close_action));
        let init_auto_approval = init_settings.auto_approval_popup;
        let shared_settings: SharedSettings = Rc::new(RefCell::new(init_settings));
        let main_slot: SharedMainSlot = Default::default();
        let approval = SharedApprovalPopup::new(
            ctx.store.clone(),
            tray.clone(),
            main_slot.clone(),
            shared_settings.clone(),
        );
        // N14: 시작 시(콜드 스타트 `--hidden` 포함) 15초 신선도 기준으로 기존 Pending을 시드·자동 팝업한다.
        approval.seed_on_startup(&init_timers, Timestamp::now(), init_auto_approval, cx);

        let tray_for_quit = tray.clone();
        let mini_for_quit = mini_bar.clone();
        let approval_for_quit = approval.clone();
        cx.on_app_quit(move |cx| {
            // 종료 시 독립 승인 팝업·미니 바·트레이 아이콘을 깨끗이 해제해 유령 아이콘/오버레이를 남기지 않는다.
            sound::set_siren(None);
            approval_for_quit.close(cx);
            close_minibar(&mini_for_quit, cx);
            *tray_for_quit.borrow_mut() = None;
            cx.global::<Runtime>().stop_discovery();
            async {}
        })
        .detach();

        let main_ctx = ctx.clone();
        let main_settings = shared_settings.clone();
        let main_close = close_action.clone();
        let main_tray = tray.clone();
        let main_mini = mini_bar.clone();
        let main_approval = approval.clone();
        let tray_mini = mini_bar.clone();
        let tray_approval = approval.clone();
        let wake_mini = mini_bar.clone();
        let main_for_show = main_slot.clone();
        let main_for_tray = main_slot.clone();
        let main_for_mtime = main_slot.clone();
        let settings_for_mtime = shared_settings.clone();
        let approval_for_mtime = approval.clone();
        let opening = cx.open_window(
            WindowOptions {
                show: !hidden,
                focus: !hidden,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(MAIN_W), px(MAIN_H)),
                    cx,
                ))),
                window_min_size: None,
                is_resizable: false,
                is_minimizable: false,
                window_decorations: Some(WindowDecorations::Client),
                titlebar: Some(TitlebarOptions {
                    title: Some("kanseito".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(12.), px(20.))),
                }),
                ..Default::default()
            },
            move |window, cx| {
                configure_main_window(window);
                let view = cx.new(|cx| {
                    Main::new(
                        main_ctx,
                        hidden,
                        main_settings,
                        main_close.clone(),
                        main_tray,
                        main_mini,
                        main_approval,
                        window,
                        cx,
                    )
                });
                *main_slot.borrow_mut() = Some(view.clone());
                let view_for_close = view.clone();
                let close_cfg = main_close;
                // 요구 2 + N13 요구 4: 닫기(닫기 버튼 / Alt+F4 / OS 닫기)는 단일 CloseAction 경로로 통합.
                window.on_window_should_close(cx, move |window, cx| {
                    match resolve_close_action(close_cfg.get()) {
                        CloseOutcome::HideToTray { .. } => {
                            set_visible(window, false, cx);
                            view_for_close.update(cx, |m, cx| m.set_live(false, cx));
                            false
                        }
                        // 서버가 켜져 있으면 확인 모달이 열리고 창은 그대로 둔다(취소하면 계속 동작).
                        CloseOutcome::QuitApp { .. } => {
                            view_for_close.update(cx, |m, cx| m.request_quit(window, cx))
                        }
                    }
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        if !hidden {
            cx.activate(true);
            // 서버 모드를 창과 함께 시작하면 관제창도 연다. `--hidden`(자동 시작)이면 요청할 때까지 열지 않는다.
            if server_on {
                runtime::open_console(cx);
            }
        }
        if auto_toast && let Err(e) = toast("kanseito", tr::toast_check()) {
            eprintln!("{}", tr::toast_error(e));
        }
        let tray_for_notice = tray.clone();
        let notice_ctx = ctx.clone();
        let notice_settings = shared_settings.clone();
        let banner_slots: BannerSlots =
            Rc::new(RefCell::new(BannerSlotTable::new(MAX_BANNER_SLOTS)));
        let edge_glow_slot: EdgeGlowSlot = Rc::new(RefCell::new(None));
        let alerts = Rc::new(RefCell::new(RedAlerts::default()));
        managed::init(
            ctx.store.dir().to_path_buf(),
            shared_settings.clone(),
            alerts.clone(),
            client_on,
            cx,
        );
        guide::init(ctx.store.dir(), cx.global::<Runtime>().active(), cx);
        super::deep_link::init(cx);
        // 로컬 PIN: 1초마다 장부의 미확인 회차를 읽어 확인창을 맞춘다(시작 시 미확인 복원 포함).
        let pin_ctx = ctx.clone();
        let pin_alerts = alerts.clone();
        let pin_settings = shared_settings.clone();
        let pins: SharedPins = Rc::default();
        cx.spawn(async move |cx| {
            loop {
                let store = pin_ctx.store.clone();
                let read = cx
                    .background_spawn(async move { local_pin::pending(&store, Timestamp::now()) })
                    .await;
                match read {
                    Ok(list) => cx.update(|cx| {
                        sync_pins(&pin_ctx, &pins, &pin_alerts, &pin_settings, list, cx)
                    }),
                    Err(e) => eprintln!("로컬 PIN 장부 읽기 실패: {e}"),
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            // Coalesce tray/settings reads, never the occurrences themselves.
            let mut batches = notice_rx.ready_chunks(32);
            while let Some(batch) = batches.next().await {
                cx.update(|cx| {
                    // 창이 숨어 있는 동안 실패 정지·발화가 발생해도 메인 창을 띄우거나 UI notify 없이 트레이 상태만 갱신.
                    refresh_tray_from_store(&notice_ctx.store, &tray_for_notice);
                    let loaded = settings::load(notice_ctx.store.dir());
                    let cfg = if loaded.error.is_none() {
                        *notice_settings.borrow_mut() = loaded.settings.clone();
                        loaded.settings
                    } else {
                        notice_settings.borrow().clone()
                    };
                    for n in batch {
                        let dispatch = resolve_notify_dispatch(&n, &cfg);
                        if dispatch.red && alerts.borrow().active.iter().any(|a| a.id == n.timer_id)
                        {
                            continue;
                        }
                        if let Some((cue, sound_on)) = dispatch.sound_event
                            && dispatch.loop_sound().is_none()
                        {
                            sound::handle_event_at(cue, sound_on, dispatch.volume);
                        }
                        if dispatch.os_toast {
                            let title = n.title.clone();
                            let body = tr::notice_body(&n).to_owned();
                            let delivery = cx.background_spawn(async move { toast(&title, &body) });
                            cx.spawn(async move |_| {
                                if let Err(e) = delivery.await {
                                    eprintln!("{}", tr::toast_error(e));
                                }
                            })
                            .detach();
                        }
                        if dispatch.banner {
                            open_banner(&notice_ctx, n.clone(), &banner_slots, cx);
                        }
                        if dispatch.edge_glow {
                            open_edge_glow(
                                &edge_glow_slot,
                                n.message()
                                    .filter(|_| !dispatch.banner && !dispatch.app_popup)
                                    .map(str::to_owned),
                                cx,
                            );
                        }
                        if dispatch.app_popup {
                            open_popup(&notice_ctx, n, dispatch, &alerts, cx);
                        }
                    }
                });
            }
        })
        .detach();
        // N12B-R1-8: 창이 숨어 있는 동안 외부 CLI/MCP가 timers.json을 바꿔도 UI cx.notify()/poll 카운터는 0을 유지한 채
        // 저빈도(2s) 메타데이터 stat 변화 감지 시에만 트레이 아이콘·툴팁을 갱신한다.
        let tray_for_mtime = tray.clone();
        let mtime_store = ctx.store.clone();
        cx.spawn(async move |cx| {
            let mut last_sig = timers_file_sig(&mtime_store);
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let store_chk = mtime_store.clone();
                let sig = cx
                    .background_spawn(async move { timers_file_sig(&store_chk) })
                    .await;
                if sig == last_sig {
                    continue;
                }
                last_sig = sig;
                let is_live = cx.update(|cx| {
                    main_for_mtime
                        .borrow()
                        .as_ref()
                        .is_some_and(|m| m.read(cx).live)
                });
                if is_live {
                    continue;
                }
                let store_read = mtime_store.clone();
                let loaded_bg = cx
                    .background_spawn(async move {
                        let timers = store_read.list(Timestamp::now()).ok()?;
                        let loaded_cfg = settings::load(store_read.dir());
                        Some((timers, loaded_cfg))
                    })
                    .await;
                if let Some((timers, loaded_cfg)) = loaded_bg {
                    cx.update(|cx| {
                        if let Some(t) = tray_for_mtime.borrow_mut().as_mut() {
                            let (state, tip) = compute_tray_state(&timers, &Zoned::now());
                            t.update(state, &tip);
                        }
                        let auto_popup = if loaded_cfg.error.is_none() {
                            let enabled = loaded_cfg.settings.auto_approval_popup;
                            *settings_for_mtime.borrow_mut() = loaded_cfg.settings;
                            enabled
                        } else {
                            settings_for_mtime.borrow().auto_approval_popup
                        };
                        approval_for_mtime.sync_from_timers(&timers, auto_popup, cx);
                    });
                }
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            let Ok(handle) = opening.await else {
                return eprintln!("{}", tr::window_error());
            };
            let handle_tray = handle;
            if let Some(mut rx) = tray_rx.take() {
                cx.spawn(async move |cx| {
                    while let Some(cmd) = rx.next().await {
                        let main_opt = main_for_tray.borrow().clone();
                        let mb_tray = tray_mini.clone();
                        cx.update(|cx| match cmd {
                            TrayCmd::Open => {
                                close_minibar(&mb_tray, cx);
                                handle_tray
                                    .update(cx, |_, window, cx| {
                                        show_and_activate(window, cx);
                                        if let Some(m) = &main_opt {
                                            m.update(cx, |m, cx| m.set_live(true, cx));
                                        }
                                    })
                                    .ok();
                            }
                            TrayCmd::Console => runtime::open_console(cx),
                            TrayCmd::Settings => {
                                close_minibar(&mb_tray, cx);
                                handle_tray
                                    .update(cx, |_, window, cx| {
                                        show_and_activate(window, cx);
                                        if let Some(m) = &main_opt {
                                            m.update(cx, |m, cx| {
                                                m.set_live(true, cx);
                                                m.open_settings(window, cx);
                                            });
                                        }
                                    })
                                    .ok();
                            }
                            TrayCmd::Quit => {
                                // 서버가 켜져 있으면 창을 앞으로 가져와 종료 확인을 띄운다. 취소하면 창만 남는다.
                                let confirm_in = main_opt.clone().filter(|_| {
                                    needs_quit_confirm(cx.global::<Runtime>().active())
                                });
                                if let Some(m) = confirm_in {
                                    close_minibar(&mb_tray, cx);
                                    handle_tray
                                        .update(cx, |_, window, cx| {
                                            show_and_activate(window, cx);
                                            m.update(cx, |m, cx| {
                                                m.set_live(true, cx);
                                                m.request_quit(window, cx);
                                            });
                                        })
                                        .ok();
                                } else {
                                    tray_approval.close(cx);
                                    close_minibar(&mb_tray, cx);
                                    debug_notify::mark("quit", false);
                                    cx.quit();
                                }
                            }
                        });
                    }
                })
                .detach();
            }
            while show_rx.next().await.is_some() {
                let main_opt = main_for_show.borrow().clone();
                let mb_wake = wake_mini.clone();
                cx.update(|cx| {
                    close_minibar(&mb_wake, cx);
                    handle
                        .update(cx, |_, window, cx| {
                            show_and_activate(window, cx);
                            if let Some(m) = &main_opt {
                                m.update(cx, |m, cx| m.set_live(true, cx));
                            }
                        })
                        .ok();
                });
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanseito::network::{Ack, client::Alert as NetAlert};

    fn slot(id: &str) -> Slot {
        Slot {
            id: id.into(),
            assignment_id: format!("a-{id}"),
            device_id: "d".into(),
            version: 1,
            original: Timestamp::UNIX_EPOCH,
            at: Timestamp::UNIX_EPOCH,
            title: id.into(),
            message: String::new(),
            ack: Ack::Normal,
            immediate: false,
            reminded: false,
            alert: None,
        }
    }

    #[test]
    fn managed_rows_put_unconfirmed_first_and_keep_server_order() {
        let s = Status {
            pending: vec![NetAlert {
                slot: slot("p"),
                shown: true,
                muted: true,
                failed: false,
            }],
            next: vec![slot("n2"), slot("n1")],
            ..Default::default()
        };
        let got: Vec<_> = managed_rows(&s).map(|(x, u)| (x.id.as_str(), u)).collect();
        assert_eq!(got, [("p", true), ("n2", false), ("n1", false)]);
        assert_eq!(managed_rows(&Status::default()).count(), 0);
    }

    #[test]
    fn personal_scope_labels_only_networked_modes_in_every_language() {
        for (language, _, _) in tr::LANGUAGES {
            tr::activate(language);
            assert_eq!(personal_scope(Mode::Local), None);
            let client = personal_scope(Mode::Client).unwrap();
            let server = personal_scope(Mode::Server).unwrap();
            assert_ne!(client, server);
            assert_ne!(client, tr::managed_title());
        }
        tr::activate(tr::UiLang::Ko);
    }
}
