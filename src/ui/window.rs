//! 메인 창(N10b HUD: 헤더·목록·상세·이력·완료 보드·축소 창)과 기존 대화상자·발화 팝업(N10c 범위).
//! 저장소는 창이 보이고 활성일 때만 0.5초마다 다시 읽고, 숨김·최소화·비활성 시 재읽기 notify와 모든 모션을 멈춘다.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{Receiver, UnboundedReceiver};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, IntoElement, KeyDownEvent,
    ObjectFit, ParentElement, Render, SharedString, Styled, Subscription, Task, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, img, px, size,
};
use gpui_component::button::{Button, ButtonVariant, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::dialog::DialogFooter;
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::notification::Notification;
use gpui_component::radio::{Radio, RadioGroup};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Root, WindowExt, h_flex, v_flex};
use jiff::{Timestamp, Zoned};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use seal_timer::gif::THEME_NAMES;
use seal_timer::model::Phase;
use seal_timer::scheduler::{Notice, NoticeKind};
use seal_timer::store::{CommandSpec, HistoryEntry, Store, Timer, Timers};

use super::hud::debug_notify;
use super::hud::fonts::{HudText, HudType};
use super::hud::logic::{COMPACT_WIDTH, should_auto_open_finished};
use super::hud::parts::{HudButton, hazard};
use super::hud::theme::{HudTheme, dim};
use super::hud::views::{
    ActionFn, DetailView, FinishedView, HotFn, MainAction, NavKey, RowView, cwd_text, hud_gif,
    key_nav, render_history, step_selection,
};
use super::model::{self, Done, Kind};

const REFRESH: Duration = Duration::from_millis(500);
/// 상세 이력 패널에 보이는 최근 이력 수.
const HISTORY_SHOWN: usize = 30;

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

pub struct Main {
    ctx: Ctx,
    timers: Timers,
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
    root_focus: FocusHandle,
    add_focus: FocusHandle,
    empty_add_focus: FocusHandle,
    quit_focus: FocusHandle,
    hist_close_focus: FocusHandle,
    on_action: ActionFn,
    on_hot: HotFn,
    poll_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Main {
    fn new(ctx: Ctx, hidden: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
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

        let viewport_w = window.viewport_size().width.as_f32();
        let compact = viewport_w > 0.0 && viewport_w < COMPACT_WIDTH;
        let live = !hidden && is_window_live(window);

        let detail = cx.new(|cx| {
            DetailView::new(
                ctx.store.dir().to_path_buf(),
                live,
                on_action.clone(),
                on_hot.clone(),
                cx,
            )
        });
        let finished = cx.new(|cx| FinishedView::new(live, on_action.clone(), cx));

        let root_focus = cx.focus_handle().tab_stop(false);
        let subs = vec![
            cx.observe_window_activation(window, |m, w, cx| m.sync_live(w, cx)),
            cx.observe_window_visibility(window, |m, _vis, w, cx| m.sync_live(w, cx)),
            cx.observe_window_bounds(window, |m, w, cx| m.sync_viewport(w, cx)),
        ];

        let s = snapshot(&ctx, None);
        let mut m = Main {
            ctx,
            timers: Timers::new(),
            load_err: None,
            selected: None,
            view_mode: ViewMode::Hud,
            dismissed_finished: None,
            prev_done: BTreeMap::new(),
            history: Vec::new(),
            have_gif: s.have_gif,
            compact,
            viewport_w: if viewport_w > 0.0 { viewport_w } else { 1100.0 },
            live,
            header_hot: false,
            rows: BTreeMap::new(),
            detail,
            finished,
            root_focus,
            add_focus: cx.focus_handle().tab_stop(true),
            empty_add_focus: cx.focus_handle().tab_stop(true),
            quit_focus: cx.focus_handle().tab_stop(true),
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

    fn sync_viewport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let w = window.viewport_size().width.as_f32();
        if w <= 0.0 {
            return;
        }
        let compact = w < COMPACT_WIDTH;
        let width_changed = (self.viewport_w - w).abs() > 2.0;
        let mode_changed = self.compact != compact;
        if !width_changed && !mode_changed {
            return;
        }
        self.viewport_w = w;
        self.compact = compact;
        if !compact {
            let det_w = (w - 436.0).max(624.0);
            self.detail.update(cx, |d, cx| d.set_width(det_w, cx));
        }
        if compact || mode_changed {
            self.sync_children(false, cx);
        }
        if mode_changed {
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
        self.detail.update(cx, |d, cx| d.set_live(true, cx));
        self.finished.update(cx, |f, cx| f.set_live(true, cx));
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

    fn sync_children(&mut self, replay_finished: bool, cx: &mut Context<Self>) {
        let store_dir = self.ctx.store.dir().to_path_buf();
        let theme_dir = self.ctx.theme.clone();
        let have_gif = self.have_gif;
        let selected = self.selected.clone();
        let compact = self.compact;
        let vw = self.viewport_w;
        let live = self.live;

        for (id, timer) in &self.timers {
            let is_sel = selected.as_deref() == Some(id.as_str());
            if let Some(row) = self.rows.get(id) {
                row.update(cx, |r, cx| {
                    r.sync_data(timer, &have_gif, is_sel, compact, vw, cx);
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
                        id_c, t_c, s_dir, th_dir, have_gif, is_sel, compact, vw, live, on_a, on_h,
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
        self.detail.update(cx, |d, cx| {
            d.set_width(det_w, cx);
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
            let sel = self.selected.clone().unwrap_or_default();
            self.finished.update(cx, |f, cx| {
                f.sync(completed, missed, sel, compact, replay_finished, cx);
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
                    self.open_form(Some((id, t)), window, cx);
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
                self.sync_children(self.view_mode == ViewMode::Finished, cx);
                debug_notify::inc_main();
                cx.notify();
            }
            MainAction::PauseOrResume(id) => self.pause_or_resume(&id, window, cx),
            MainAction::Delete(id) => {
                let (ctx, main) = (self.ctx.clone(), cx.entity());
                confirm_delete(&ctx, &main, &id, false, window, cx);
            }
            MainAction::CloseSubView => {
                if self.view_mode != ViewMode::Hud {
                    if self.view_mode == ViewMode::Finished {
                        self.dismissed_finished = self.selected.clone();
                    }
                    self.view_mode = ViewMode::Hud;
                    self.history.clear();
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

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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
                    self.sync_children(false, cx);
                    self.root_focus.focus(window, cx);
                    debug_notify::inc_main();
                    cx.notify();
                }
            }
        }
    }

    // ───── 기존 N5 대화상자 (N10c 범위: 그대로 유지) ─────

    fn open_form(
        &mut self,
        edit: Option<(String, Timer)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.ctx.clone();
        let main = cx.entity();
        let form = cx.new(|cx| Form::new(edit.clone(), window, cx));
        let title = if edit.is_some() {
            "타이머 편집"
        } else {
            "타이머 추가"
        };
        window.open_dialog(cx, move |d, _, _| {
            let (form, ctx, main) = (form.clone(), ctx.clone(), main.clone());
            // Enter로 저장 없이 닫혀 입력이 사라지지 않게 기본 확인은 막는다(저장은 "저장" 버튼, N5-R1-04).
            d.title(title)
                .w(px(600.))
                .on_ok(|_, _, _| false)
                .child(form.clone())
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("form-cancel")
                                .accessibility_id("form-cancel")
                                .label("취소")
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        )
                        .child(
                            Button::new("form-save")
                                .accessibility_id("form-save")
                                .primary()
                                .label("저장")
                                .on_click(move |_, w, cx| {
                                    let saved = form.update(cx, |f, cx| f.submit(&ctx.store, cx));
                                    if let Some(id) = saved {
                                        w.close_dialog(cx);
                                        main.update(cx, |m, cx| {
                                            m.selected = Some(id);
                                            m.view_mode = ViewMode::Hud;
                                            m.reload(cx);
                                        });
                                    }
                                }),
                        ),
                )
        });
    }

    fn open_approve(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.timers.get(&id).cloned() else {
            return;
        };
        let Some(spec) = t.command.clone() else {
            return;
        };
        // 승인 해시는 지금 화면에 그리는 바로 이 내용에서 만든다(F12).
        let shown = spec.hash();
        let (ctx, main) = (self.ctx.clone(), cx.entity());
        // 처음 포커스는 중립 "닫기"(기본은 첫 탭 스톱인 "거부"). Enter·Space가 승인·삭제가 되지 않게(N5-R1-03).
        let close_focus = cx.focus_handle();
        let first_build = std::cell::Cell::new(true);
        window.open_dialog(cx, move |d, window, cx| {
            if first_build.replace(false) {
                close_focus.focus(window, cx);
            }
            let (ctx, main, id, shown) = (ctx.clone(), main.clone(), id.clone(), shown.clone());
            let reject = {
                let (ctx, main, id) = (ctx.clone(), main.clone(), id.clone());
                move |_: &gpui::ClickEvent, w: &mut Window, cx: &mut App| {
                    confirm_delete(&ctx, &main, &id, true, w, cx)
                }
            };
            d.title("명령 승인")
                .w(px(720.))
                // 대화상자 기본 확인(Enter)은 아무것도 하지 않는다. 승인은 "승인" 버튼 클릭만.
                .on_ok(|_, _, _| false)
                .child(approve_body(&t, &spec, &ctx, cx))
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("approve-reject")
                                .accessibility_id("approve-reject")
                                .danger()
                                .label("거부(삭제)…")
                                .on_click(reject),
                        )
                        .child(
                            Button::new("approve-close")
                                .accessibility_id("approve-close")
                                .track_focus(&close_focus)
                                .label("닫기")
                                .on_click(|_, w, cx| w.close_dialog(cx)),
                        )
                        .child(
                            Button::new("approve-ok")
                                .accessibility_id("approve-ok")
                                .primary()
                                .label("승인")
                                .on_click(move |_, w, cx| {
                                    w.close_dialog(cx);
                                    let msg = approve_now(&ctx.store, &id, &shown);
                                    w.push_notification(msg, cx);
                                    main.update(cx, |m, cx| m.reload(cx));
                                }),
                        ),
                )
        });
    }

    fn pause_or_resume(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.timers.get(id) else {
            return;
        };
        let r = match t.state.phase {
            Phase::Paused(_) => self.ctx.store.resume(id, &Zoned::now()),
            _ => self.ctx.store.pause(id, Timestamp::now()),
        };
        match r {
            Ok(t) if t.schedule.one_shot() && model::done(&t, &Zoned::now()) == Done::Missed => {
                window.push_notification(Notification::warning(MISSED_MSG), cx)
            }
            Ok(_) => {}
            Err(e) => window.push_notification(Notification::error(e.to_string()), cx),
        }
        self.reload(cx);
    }

    // ───── 그리기 (N10b HUD) ─────

    fn render_header(&self, t: &HudTheme, cx: &mut Context<Self>) -> Div {
        let total = self.timers.len();
        let pending = self.pending_count();
        let count_text = if self.compact {
            if pending > 0 {
                format!("{total}개 · 승인 대기 {pending}")
            } else {
                format!("{total}개")
            }
        } else if pending > 0 {
            format!("타이머 {total}개 · 승인 대기 {pending}개")
        } else {
            format!("타이머 {total}개")
        };
        let border = if self.header_hot { t.danger } else { t.ink };

        div()
            .w_full()
            .h(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if self.compact { 10. } else { dim::S3 }))
            .px(px(dim::S4))
            .border_b_2()
            .border_color(border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::Brand)
                            .whitespace_nowrap()
                            .child("SEAL-TIMER"),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(if self.compact {
                                HudType::Caption
                            } else {
                                HudType::Ui
                            })
                            .whitespace_nowrap()
                            .child(count_text),
                    ),
            )
            .child(
                HudButton::new("hdr-add", "추가…", "ADD")
                    .small()
                    .go()
                    .theme(*t)
                    .track_focus(&self.add_focus)
                    .tab_stop(true)
                    .accessibility_id("add")
                    .on_click(cx.listener(|m, _, w, cx| m.open_form(None, w, cx))),
            )
            .child(
                HudButton::new("hdr-quit", "종료", "QUIT")
                    .small()
                    .theme(*t)
                    .track_focus(&self.quit_focus)
                    .tab_stop(true)
                    .accessibility_id("quit")
                    .on_click(|_, _, cx| {
                        debug_notify::mark("quit", false);
                        cx.quit();
                    }),
            )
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
                                    .child("저장소를 읽지 못함"),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("STORE READ FAILED"),
                            ),
                    )
                    .child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::Code)
                            .child(err.to_string()),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child("목록은 마지막으로 읽은 상태입니다. 0.5초마다 다시 읽습니다."),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::EnMicro)
                    .child("RETRY 0.5S"),
            )
    }

    fn render_empty(&self, t: &HudTheme, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(dim::S4))
            .child(
                div()
                    .w_full()
                    .max_w(px(520.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(18.))
                    .child(
                        div()
                            .w_full()
                            .border_2()
                            .border_color(t.ink)
                            .rounded(px(dim::RADIUS))
                            .py(px(dim::S3))
                            .pl(px(dim::S4))
                            .pr(px(dim::S4))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Hero)
                                    .child("타이머 없음"),
                            )
                            .child(
                                div()
                                    .mt(px(dim::S1))
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnLg)
                                    .child("NO TIMERS YET"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(dim::S5))
                            .child(hud_gif(
                                &self.ctx.theme,
                                &self.have_gif,
                                "empty",
                                "idle",
                                120.0,
                                t,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(
                                        "위 \"추가…\"로 카운트다운·반복·알람을 만들거나, 에이전트·터미널에서 CLI로 만드세요. \
                                         명령이 달린 타이머는 이 창에서 승인해야 실행됩니다.",
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .border_2()
                            .border_color(t.ink_soft)
                            .rounded(px(dim::RADIUS))
                            .px(px(dim::S3))
                            .py(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("CLI"),
                            )
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Code)
                                    .child("seal-timer add --title \"정기점검\" --every 10m"),
                            ),
                    )
                    .child(
                        HudButton::new("empty-add", "추가…", "ADD TIMER")
                            .go()
                            .theme(*t)
                            .track_focus(&self.empty_add_focus)
                            .tab_stop(true)
                            .accessibility_id("add-empty")
                            .on_click(cx.listener(|m, _, w, cx| m.open_form(None, w, cx))),
                    ),
            )
    }

    fn render_list_box(&self, t: &HudTheme) -> impl IntoElement {
        let rows: Vec<AnyElement> = self
            .timers
            .keys()
            .filter_map(|id| {
                self.rows
                    .get(id)
                    .cloned()
                    .map(IntoElement::into_any_element)
            })
            .collect();
        div()
            .id("list-scroll")
            .h_full()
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
}

impl Render for Main {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let body: AnyElement = if self.timers.is_empty() {
            self.render_empty(&t, cx).into_any_element()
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
                    .child(self.render_list_box(&t))
                    .into_any_element(),
            }
        } else {
            // 와이드(1100×720 기준): 목록 388 / 상세 664+ / 바깥·사이 여백 16.
            let right: AnyElement = match self.view_mode {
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
                        .child(self.render_list_box(&t)),
                )
                .child(div().flex_1().min_w(px(624.)).h_full().child(right))
                .into_any_element()
        };

        div()
            .id("main-root")
            .track_focus(&self.root_focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(t.ground)
            .text_color(t.ink)
            .hud_type(HudType::Body)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.render_header(&t, cx))
            .children(
                self.load_err
                    .as_deref()
                    .map(|e| self.render_error_band(e, &t)),
            )
            .child(body)
    }
}

const MISSED_MSG: &str = "회차가 이미 지나 실행 없이 완료했습니다(missed)";

/// 승인 대화상자의 "승인". 결과 문구를 돌려준다.
fn approve_now(store: &Store, id: &str, shown: &seal_timer::model::Hash) -> Notification {
    match store.approve(id, shown, &Zoned::now()) {
        Ok(t) if t.state.approved.as_ref() == Some(shown) => {
            if t.schedule.one_shot() && model::done(&t, &Zoned::now()) == Done::Missed {
                Notification::warning(format!("승인됨. {MISSED_MSG}"))
            } else {
                Notification::success("승인됨: 지금부터 활성, 다음 회차에 실행됩니다")
            }
        }
        // F12: 대화상자를 연 뒤 명령·cwd·타임아웃이 바뀌었다.
        Ok(_) => Notification::error(
            "승인 실패: 대화상자에 표시한 뒤 명령이 바뀌었습니다. 목록에서 새 내용을 확인하고 다시 승인하세요",
        ),
        Err(e) => Notification::error(format!("승인 실패: {e}")),
    }
}

/// 삭제 확인(F20: 승인 거부 = 삭제). `from_approve`면 승인 대화상자도 닫는다.
fn confirm_delete(
    ctx: &Ctx,
    main: &Entity<Main>,
    id: &str,
    from_approve: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (ctx, main, id) = (ctx.clone(), main.clone(), id.to_string());
    let desc = if from_approve {
        "이 명령을 승인하지 않고 타이머를 삭제합니다. 되돌릴 수 없습니다."
    } else {
        "타이머를 삭제합니다. 실행 중인 명령은 끝까지 돌고 결과는 이력에 남습니다."
    };
    window.open_alert_dialog(cx, move |a, _, _| {
        let (ctx, main, id) = (ctx.clone(), main.clone(), id.clone());
        a.title(format!("{id} 삭제"))
            .description(desc)
            .ok_text("삭제")
            .ok_variant(ButtonVariant::Danger)
            .cancel_text("취소")
            .show_cancel(true)
            .on_ok(move |_, w, cx| {
                if let Err(e) = ctx.store.remove(&id, Timestamp::now()) {
                    w.push_notification(Notification::error(e.to_string()), cx);
                }
                main.update(cx, |m, cx| m.reload(cx));
                w.close_all_dialogs(cx);
                false
            })
    });
}

fn mono(text: &str, cx: &App) -> gpui::Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_sm()
        .child(text.to_string())
}

/// 경고 배너(기존 승인 대화상자용 — N10c에서 재디자인).
fn warning(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    div()
        .px_2()
        .rounded_md()
        .bg(cx.theme().warning)
        .text_color(cx.theme().warning_foreground)
        .child(text.into())
}

fn approve_body(t: &Timer, c: &CommandSpec, ctx: &Ctx, cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .gap_2()
        .child(format!("\"{}\" — {}", t.title, model::describe(&t.schedule)))
        .child(div().text_sm().text_color(muted).child(format!(
            "아래 명령을 이 내용 그대로 실행합니다. 총 {}자 · {}줄 — 스크롤해서 끝까지 확인하세요.",
            c.command.chars().count(),
            c.command.split('\n').count()
        )))
        .children(model::command_warning(c).map(|w| warning(w, cx)))
        .child(
            div()
                .id("approve-command")
                .max_h(px(260.))
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().muted)
                .child(mono(&model::visible(&c.command), cx))
                // 보이는 스크롤바: 260px 아래에 숨은 줄이 있음을 드러낸다(N5-R1-01).
                .overflow_y_scrollbar(),
        )
        .child(format!("cwd: {}", cwd_text(c, ctx.store.dir())))
        .child(format!(
            "타임아웃: {} ({}초)",
            model::fmt_secs(c.timeout_secs.into()).unwrap_or_default(),
            c.timeout_secs
        ))
        // F10: 편집 전 일시정지였어도 승인하면 바로 활성이 된다(편집이 일시정지를 풀었으므로).
        .child(div().text_sm().text_color(muted).child(
            "승인하면 즉시 활성화되어 다음 회차부터 실행됩니다. 편집 전에 일시정지였던 타이머도 일시정지가 풀립니다. \
             대화상자를 연 뒤 명령이 바뀌면 승인은 실패합니다.",
        ))
}

fn gif_element(
    ctx: &Ctx,
    have: &[bool; 6],
    key: &str,
    name: &'static str,
    side: f32,
    cx: &App,
) -> AnyElement {
    let have = THEME_NAMES
        .iter()
        .position(|n| *n == name)
        .is_some_and(|i| have[i]);
    if have {
        img(ctx.gif_path(name))
            .w(px(side))
            .h(px(side))
            .flex_none()
            .object_fit(ObjectFit::Contain)
            .id(SharedString::from(format!("gif-{key}-{name}")))
            .into_any_element()
    } else {
        // 결정 6: GIF가 없으면 상태 이름 플레이스홀더.
        div()
            .w(px(side))
            .h(px(side))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(name)
            .into_any_element()
    }
}

// ───── 추가/편집 폼 (N10c 범위: 기존 그대로) ─────

pub struct Form {
    edit: Option<(String, Timer)>,
    title: Entity<InputState>,
    when: Entity<InputState>,
    command: Entity<TextareaState>,
    cwd: Entity<InputState>,
    timeout: Entity<InputState>,
    kind: Kind,
    days: [bool; 7],
    error: Option<String>,
}

impl Form {
    fn new(edit: Option<(String, Timer)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t = edit.as_ref().map(|(_, t)| t);
        let editing = t.is_some();
        let c = t.and_then(|t| t.command.as_ref());
        let title = t.map_or(String::new(), |t| t.title.clone());
        let cmd = c.map_or(String::new(), |c| c.command.clone());
        let cwd = c.and_then(|c| c.cwd.clone()).unwrap_or_default();
        let timeout = c.map_or(String::new(), |c| format!("{}s", c.timeout_secs));
        Form {
            title: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("예: PP A팀 확인")
                    .default_value(title)
            }),
            when: cx.new(|cx| InputState::new(window, cx).placeholder("예: 10m, 1h30m, 30s")),
            command: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 10)
                    .placeholder(if editing {
                        "명령(비울 수 없음). 예: orca terminal send ..."
                    } else {
                        "비우면 알림 전용. 예: orca terminal send ..."
                    })
                    .default_value(cmd)
            }),
            cwd: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("비우면 데이터 폴더")
                    .default_value(cwd)
            }),
            timeout: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("비우면 주기(최대 10m)")
                    .default_value(timeout)
            }),
            kind: Kind::Interval,
            days: [false; 7],
            error: None,
            edit,
        }
    }

    /// 저장에 성공하면 타이머 id.
    fn submit(&mut self, store: &Store, cx: &mut Context<Self>) -> Option<String> {
        let v = |s: &Entity<InputState>, cx: &App| s.read(cx).value().to_string();
        let command = self.command.read(cx).value().to_string();
        let (cwd, timeout) = (v(&self.cwd, cx), v(&self.timeout, cx));
        let r = match &self.edit {
            // 편집 = 명령 변경(editCommand). 제목·일정은 저장소 API가 없어 바꾸지 않는다.
            Some((id, t)) => {
                model::build_spec(&command, &cwd, &timeout, model::period(&t.schedule)).and_then(
                    |spec| {
                        store
                            .set_command(id, spec, Timestamp::now())
                            .map(|_| id.clone())
                            .map_err(|e| e.to_string())
                    },
                )
            }
            None => {
                let days = (1..=7u8)
                    .filter(|d| self.days[usize::from(*d) - 1])
                    .collect();
                let (title, when) = (v(&self.title, cx), v(&self.when, cx));
                model::build_add(&model::AddInput {
                    title: &title,
                    kind: self.kind,
                    when: &when,
                    days,
                    command: &command,
                    cwd: &cwd,
                    timeout: &timeout,
                })
                .and_then(|(title, sched, spec)| {
                    store
                        .add(&title, sched, spec, Timestamp::now())
                        .map_err(|e| e.to_string())
                })
            }
        };
        match r {
            Ok(id) => Some(id),
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                None
            }
        }
    }
}

fn field(label: &str, child: impl IntoElement) -> gpui::Div {
    v_flex()
        .gap_1()
        .child(div().text_sm().child(label.to_string()))
        .child(child)
}

impl Render for Form {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let editing = self.edit.as_ref().map(|(_, t)| t);
        let mut body = v_flex().gap_3();
        match editing {
            Some(t) => {
                body = body.child(format!(
                    "\"{}\" — {} (제목·일정은 바꿀 수 없음: 삭제 후 다시 추가)",
                    t.title,
                    model::describe(&t.schedule)
                ));
                let note = if t.command.is_some() {
                    "저장하면 같은 명령이어도 승인 대기로 바뀌고, GUI에서 다시 승인해야 실행됩니다(F9). \
                     일시정지 중이었다면 일시정지도 풀리며 승인 즉시 활성화됩니다(F10). 명령은 비울 수 없습니다(F11)."
                } else {
                    "알림 전용 타이머에 명령을 붙이면 승인 대기로 바뀌고 GUI 승인 후 실행됩니다."
                };
                body = body.child(div().text_sm().text_color(muted).child(note));
            }
            None => {
                let kind = self.kind;
                body = body
                    .child(field("제목", Input::new(&self.title)))
                    .child(field(
                        "종류",
                        RadioGroup::horizontal("kind")
                            .selected_index(Some(match kind {
                                Kind::Countdown => 0,
                                Kind::Interval => 1,
                                Kind::Alarm => 2,
                            }))
                            .child(Radio::new("k-countdown").label("한 번(카운트다운)"))
                            .child(Radio::new("k-interval").label("반복(간격)"))
                            .child(Radio::new("k-alarm").label("알람(시각)"))
                            .on_click(cx.listener(|f, ix: &usize, window, cx| {
                                f.kind = [Kind::Countdown, Kind::Interval, Kind::Alarm][*ix];
                                let hint = match f.kind {
                                    Kind::Alarm => "예: 09:30",
                                    _ => "예: 10m, 1h30m, 30s",
                                };
                                f.when
                                    .update(cx, |s, cx| s.set_placeholder(hint, window, cx));
                                cx.notify();
                            })),
                    ))
                    .child(field(
                        match kind {
                            Kind::Countdown => "얼마 뒤(예: 10m)",
                            Kind::Interval => "간격(예: 10m)",
                            Kind::Alarm => "시각 HH:MM",
                        },
                        Input::new(&self.when),
                    ));
                if kind == Kind::Alarm {
                    let days = model::DAY_NAMES.iter().enumerate().map(|(i, n)| {
                        Checkbox::new(("day", i))
                            .label(*n)
                            .checked(self.days[i])
                            .on_click(cx.listener(move |f, on: &bool, _, cx| {
                                f.days[i] = *on;
                                cx.notify();
                            }))
                    });
                    body = body.child(field(
                        "요일(비우면 다음 그 시각에 한 번)",
                        h_flex().gap_3().children(days),
                    ));
                }
            }
        }
        let command_label = if editing.is_some() {
            "명령(필수 — 비울 수 없음, F11. 저장하면 재승인 필요)"
        } else {
            "명령(선택, GUI 승인 전에는 실행되지 않음)"
        };
        body.child(field(command_label, Textarea::new(&self.command)))
            .child(field("작업 폴더(cwd)", Input::new(&self.cwd)))
            .child(field("타임아웃", Input::new(&self.timeout)))
            .children(self.error.as_ref().map(|e| {
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(e.clone())
            }))
    }
}

// ───── 발화 팝업 (N10c 범위: 기존 그대로) ─────

struct Popup {
    ctx: Ctx,
    have_gif: [bool; 6],
    notice: Notice,
}

impl Render for Popup {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = match self.notice.kind {
            NoticeKind::Failed => "failed",
            _ => "fired",
        };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(gif_element(
                &self.ctx,
                &self.have_gif,
                "popup",
                name,
                200.,
                cx,
            ))
            .child(
                div()
                    .text_xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(self.notice.title.clone()),
            )
            .child(div().text_center().child(self.notice.body.clone()))
            .child(
                Button::new("popup-close")
                    .primary()
                    .label("닫기")
                    .accessibility_id("popup-close")
                    .on_click(|_, w, _| w.remove_window()),
            )
    }
}

fn open_popup(ctx: &Ctx, notice: Notice, cx: &mut App) {
    let have_gif = THEME_NAMES.map(|n| ctx.gif_path(n).is_file());
    let ctx = ctx.clone();
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(380.), px(420.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("seal-timer · {}", notice.title).into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            let v = cx.new(|_| Popup {
                ctx,
                have_gif,
                notice,
            });
            cx.new(|cx| Root::new(v, window, cx))
        },
    )
    .detach();
}

// ───── 토스트·창 표시·활성 판정 ─────

/// shortcut: 발신자 AUMID는 notify-rust 기본값(Windows PowerShell). seal-timer AUMID는 시작 메뉴 바로가기나
/// HKCU 등록이 있어야 토스트가 표시되는데, 이는 전역 설정 변경이라 사용자 승인 후(N7 자동시작과 함께) 한다.
pub fn toast(summary: &str, body: &str) {
    let r = notify_rust::Notification::new()
        .summary(summary)
        .body(body)
        .show();
    if let Err(e) = r {
        eprintln!("toast 실패: {e}");
    }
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

/// 창이 화면에 보이고(숨김 아님) 최소화되지 않았으며(IsIconic 아님) 활성(is_window_active)인지.
#[cfg(windows)]
fn is_window_live(window: &Window) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
    let Some(hwnd) = hwnd_of(window) else {
        return window.is_window_active();
    };
    // SAFETY: 이 프로세스가 소유한 유효한 HWND.
    let visible = unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
    visible && window.is_window_active()
}

#[cfg(not(windows))]
fn is_window_live(window: &Window) -> bool {
    window.is_window_active()
}

#[cfg(windows)]
fn set_visible(window: &Window, visible: bool) {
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

#[cfg(not(windows))]
fn set_visible(_: &Window, _: bool) {}

pub fn run(
    ctx: Ctx,
    mut show_rx: Receiver<()>,
    mut notice_rx: UnboundedReceiver<Notice>,
    auto_toast: bool,
    hidden: bool,
) {
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        super::hud::fonts::register(cx);
        super::hud::apply_component_theme(cx, &HudTheme::normal());
        // Windows 기본(스크롤바 자동 숨김)은 마우스를 올려야 보인다. 승인·명령이 잘렸음을 늘 보이게(N5-R1-01).
        gpui_component::Theme::set_scrollbar_mode(
            gpui_component::scroll::ScrollbarMode::Always,
            cx,
        );
        let main_ctx = ctx.clone();
        let main_slot: Rc<std::cell::RefCell<Option<Entity<Main>>>> = Default::default();
        let main_for_show = main_slot.clone();
        let opening = cx.open_window(
            WindowOptions {
                show: !hidden,
                focus: !hidden,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1100.), px(720.)),
                    cx,
                ))),
                window_min_size: Some(size(px(480.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("seal-timer".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| Main::new(main_ctx, hidden, window, cx));
                *main_slot.borrow_mut() = Some(view.clone());
                let view_for_close = view.clone();
                // 닫기 = 숨김. 프로세스는 유지되고 저장소 재읽기·모션 타이머는 즉시 멈춘다.
                window.on_window_should_close(cx, move |window, cx| {
                    set_visible(window, false);
                    view_for_close.update(cx, |m, cx| m.set_live(false, cx));
                    false
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        if !hidden {
            cx.activate(true);
        }
        if auto_toast {
            toast("seal-timer", "토스트 확인");
        }
        cx.spawn(async move |cx| {
            while let Some(n) = notice_rx.next().await {
                cx.update(|cx| open_popup(&ctx, n, cx));
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            let Ok(handle) = opening.await else {
                return eprintln!("창 열기 실패");
            };
            while show_rx.next().await.is_some() {
                let main_opt = main_for_show.borrow().clone();
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            set_visible(window, true);
                            window.activate_window();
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
