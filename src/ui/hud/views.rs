//! N10b HUD 메인 창 Entity 뷰: 목록 행(`RowView`), 상세 HUD(`DetailView`), 완료 보드(`FinishedView`), 이력(`render_history`).
//! 상세 HUD와 각 목록 행을 별도 Entity로 분리해 초 단위 갱신이 목록 전체를 다시 그리지 않게 한다(Spec·GPUI, Motion 보드).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, HighlightStyle, Hsla, KeyDownEvent,
    ObjectFit, Render, Role, SharedString, StyledText, Task, UnderlineStyle, Window, div, img, px,
    relative,
};
use gpui_component::scroll::ScrollableElement;
use jiff::Zoned;
use seal_timer::gif::THEME_NAMES;
use seal_timer::model::{MAX_RETRIES, PauseReason, Phase};
use seal_timer::store::{CommandSpec, HistoryEntry, Timer};

use super::super::model::{self, Done};
use super::debug_notify;
use super::fonts::{HudText, HudType};
use super::geom::ChevronSize;
use super::logic::{
    BLANK_5M_MS, CHEVRON_STEP_MS, ChipTone, HOT_FLASH_MS, MS_TICK_MS, TimerDisplay, chevron_stage,
    chevron_ticks, crossed_five_min, finished_when, fmt_rem_ms, history_chip, history_meta,
    kind_en, meter_count, meter_lit, period_pair, period_secs, retries_left, scale_ticks,
    sched_code, seg_h, timer_display, visible_with_hidden_ranges,
};
use super::parts::{
    ChevronKind, HudButton, HudChip, HudMeter, HudTab, Mark, chamfer_panel, chevron, hazard,
    hot_band, rail, rem_seg, retry_stripes, seg7, tab_head,
};
use super::theme::{HudTheme, dim};

/// 하위 Entity(행·상세·완료 보드)가 `Main`으로 전달하는 사용자 동작.
#[derive(Clone, Debug)]
pub enum MainAction {
    Select(String),
    Approve(String),
    Edit(String),
    ToggleHistory(String),
    PauseOrResume(String),
    Delete(String),
    Reuse(String),
    CloseSubView,
}

pub type ActionFn = Rc<dyn Fn(MainAction, &mut Window, &mut App)>;
pub type HotFn = Rc<dyn Fn(String, bool, &mut App)>;

// ───── 공용 HUD 조각 ─────

pub fn cwd_text(c: &CommandSpec, home: &Path) -> String {
    c.cwd
        .as_deref()
        .map(model::visible)
        .unwrap_or_else(|| format!("(데이터 폴더) {}", home.display()))
}

/// HUD 테두리 안의 GIF(또는 상태 이름 플레이스홀더). 기존 GIF 로딩 경로를 재사용한다.
pub fn hud_gif(
    theme_dir: &Path,
    have_gif: &[bool; 6],
    key: &str,
    name: &'static str,
    side: f32,
    t: &HudTheme,
) -> AnyElement {
    let have = THEME_NAMES
        .iter()
        .position(|n| *n == name)
        .is_some_and(|i| have_gif[i]);
    let frame = div()
        .w(px(side))
        .h(px(side))
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .border_2()
        .border_color(t.ink_soft)
        .rounded(px(dim::RADIUS))
        .overflow_hidden();
    if have {
        let inner = (side - dim::BW * 2.0).max(8.0);
        frame
            .child(
                img(theme_dir.join(format!("{name}.gif")))
                    .w(px(inner))
                    .h(px(inner))
                    .object_fit(ObjectFit::Contain)
                    .id(SharedString::from(format!("gif-{key}-{name}"))),
            )
            .into_any_element()
    } else {
        frame
            .child(
                div()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::EnMicro)
                    .child("GIF"),
            )
            .child(
                div()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::EnMicro)
                    .child(name.to_ascii_uppercase()),
            )
            .into_any_element()
    }
}

/// 타이머 상태 칩(Spec `STATES`와 1:1).
pub fn status_chip(timer: &Timer, done: Done, t: &HudTheme) -> HudChip {
    let (label, mark): (String, Mark) = match done {
        Done::Completed => ("완료".into(), Mark::Fill(t.done)),
        Done::Missed => ("완료(missed)".into(), Mark::Hollow(t.amber)),
        Done::No => {
            let mark = match timer.state.phase {
                Phase::Pending => Mark::Fill(t.amber),
                Phase::Active | Phase::Running => Mark::Fill(t.ink),
                Phase::Retrying(_) | Phase::Paused(PauseReason::Failed) => Mark::Fill(t.danger),
                Phase::Paused(PauseReason::User) => Mark::Hollow(t.ink_soft),
            };
            (model::phase_ko(timer.state.phase), mark)
        }
    };
    HudChip::new(label, mark).theme(*t)
}

/// 숨은 문자(`\u{XXXX}`)가 있으면 빨강 하이라이트로 강조해 고정폭 표시한다.
/// 단일 `StyledText`로 그려 수천 글자 한 줄·공백 없는 토큰에서도 자식 div 폭증이나 가로 넘침 없이 줄바꿈된다.
pub(crate) fn visible_mono(text: &str, ty: HudType, t: &HudTheme) -> Div {
    let (vis, ranges) = visible_with_hidden_ranges(text);
    let styled = if ranges.is_empty() {
        StyledText::new(vis)
    } else {
        let hi = HighlightStyle {
            color: Some(t.danger),
            background_color: Some(Hsla {
                a: 0.18,
                ..t.danger
            }),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(t.danger),
                wavy: false,
            }),
            ..Default::default()
        };
        StyledText::new(vis).with_highlights(ranges.into_iter().map(|r| (r, hi)))
    };
    div()
        .w_full()
        .min_w_0()
        .text_color(t.ink)
        .hud_type(ty)
        .child(styled)
}

pub(crate) fn warning_line(text: String, t: &HudTheme) -> Div {
    div()
        .w_full()
        .px(px(dim::S2))
        .py(px(2.))
        .border_1()
        .border_color(t.danger)
        .rounded(px(dim::RADIUS))
        .text_color(t.ink)
        .hud_type(HudType::Caption)
        .child(text)
}

fn tamper_line(text: String, t: &HudTheme) -> Div {
    div()
        .w_full()
        .flex_none()
        .px(px(dim::S2))
        .py(px(2.))
        .border_2()
        .border_color(t.danger)
        .rounded(px(dim::RADIUS))
        .text_color(t.ink)
        .hud_type(HudType::Caption)
        .child(text)
}

/// 결정 14·F16: 목록 행의 명령 블록(경고 띠 → 명령 전문 높이 상한+상시 스크롤바 → cwd·타임아웃·승인 시각 / 변조 배너).
fn row_command_block(
    id: &str,
    timer: &Timer,
    c: &CommandSpec,
    store_dir: &Path,
    now: &Zoned,
    t: &HudTheme,
) -> Div {
    let (approved, tampered) = model::approval(timer, now);
    // 개행 수와 무관하게 항상 높이 상한 + 상시 스크롤바를 걸어 한 줄 수천 글자 명령도 메타/배너/버튼을 밀어내지 않는다(N10b-R1-1).
    let cmd_el: AnyElement = div()
        .id(SharedString::from(format!("row-cmd-{id}")))
        .w_full()
        .min_w_0()
        .max_h(px(120.))
        .pr(px(16.))
        .child(visible_mono(&c.command, HudType::Code, t))
        .overflow_y_scrollbar()
        .into_any_element();

    let approval_meta: Option<AnyElement> = if tampered {
        None
    } else if timer.state.approved.is_some() {
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(div().size(px(8.)).flex_none().bg(t.done))
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Micro)
                        .child(approved.clone()),
                )
                .into_any_element(),
        )
    } else {
        Some(
            div()
                .text_color(t.danger)
                .hud_type(HudType::Micro)
                .child(approved.clone())
                .into_any_element(),
        )
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(dim::S1))
        .px(px(dim::S2))
        .py(px(6.))
        .border_1()
        .border_color(t.line_sub)
        .rounded(px(dim::RADIUS))
        .children(model::command_warning(c).map(|w| warning_line(w, t)))
        .child(div().w_full().min_w_0().child(cmd_el))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(dim::S3))
                .gap_y(px(dim::S1))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_color(t.ink)
                        .hud_type(HudType::CodeSm)
                        .child(format!("cwd: {}", cwd_text(c, store_dir))),
                )
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Micro)
                        .child(format!(
                            "타임아웃: {}",
                            model::fmt_secs(c.timeout_secs.into()).unwrap_or_default()
                        )),
                )
                .children(approval_meta),
        )
        .when(tampered, |d| d.child(tamper_line(approved, t)))
}

/// UC-17: 명령이 달린 끝난 타이머 재사용 시 항상 표시하는 빨강 위험 경고 띠(`.warnb`).
pub fn reuse_command_warning(t: &HudTheme) -> impl IntoElement {
    div()
        .id("reuse-command-warning")
        .role(Role::Alert)
        .accessibility_id("reuse-command-warning")
        .aria_label("명령이 달린 타이머를 다시 시작하면 승인 대기로 돌아갑니다")
        .w_full()
        .flex()
        .items_stretch()
        .gap(px(dim::S3))
        .py(px(10.))
        .pl(px(10.))
        .pr(px(dim::S3))
        .border_2()
        .border_color(t.danger)
        .rounded(px(dim::RADIUS))
        .child(hazard(7.0, 14.0, t.danger).w(px(22.)).flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_color(t.ink)
                        .hud_type(HudType::Ui)
                        .child("재사용하면 기존 승인이 풀려 승인 대기로 돌아갑니다. 이 창에서 다시 승인하기 전에는 명령이 실행되지 않습니다."),
                )
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child("보안 경계: 재사용과 승인은 GUI 전용(CLI·MCP에 승인·재사용 수단 없음). 이전 실행 이력은 그대로 남습니다."),
                ),
        )
}

/// 동작 버튼 묶음(UC-08b, UC-17, 소스 순서·이름 유지, N5 접근성 ID 보존).
/// hot에서도 `HudButton`은 `ink_base`(주황)로 그려 삭제…의 빨강 바가 묻히지 않는다.
#[allow(clippy::too_many_arguments)]
fn action_buttons(
    id: &str,
    timer: &Timer,
    done: Done,
    reuse_finished: bool,
    small: bool,
    t: HudTheme,
    focuses: &[FocusHandle; 6],
    on_action: &ActionFn,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let mk = |btn: HudButton, fh: &FocusHandle, aid: String, act: MainAction| -> AnyElement {
        let cb = on_action.clone();
        let b = if small { btn.small() } else { btn };
        b.theme(t)
            .track_focus(fh)
            .tab_stop(true)
            .accessibility_id(aid)
            .on_click(move |_: &ClickEvent, w, cx| {
                cx.stop_propagation();
                cb(act.clone(), w, cx);
            })
            .into_any_element()
    };

    if timer.state.phase == Phase::Pending {
        out.push(mk(
            HudButton::new(format!("btn-approve-{id}"), "승인…", "REVIEW").go(),
            &focuses[0],
            format!("approve-{id}"),
            MainAction::Approve(id.to_string()),
        ));
    }
    out.push(mk(
        HudButton::new(format!("btn-edit-{id}"), "편집…", "EDIT"),
        &focuses[1],
        format!("edit-{id}"),
        MainAction::Edit(id.to_string()),
    ));
    out.push(mk(
        HudButton::new(format!("btn-history-{id}"), "이력", "HISTORY"),
        &focuses[2],
        format!("history-{id}"),
        MainAction::ToggleHistory(id.to_string()),
    ));
    if timer.state.phase != Phase::Pending && done == Done::No {
        let paused = matches!(timer.state.phase, Phase::Paused(_));
        let btn = if paused {
            HudButton::new(format!("btn-pause-{id}"), "재개", "RESUME").go()
        } else {
            HudButton::new(format!("btn-pause-{id}"), "일시정지", "PAUSE")
        };
        out.push(mk(
            btn,
            &focuses[3],
            format!("pause-{id}"),
            MainAction::PauseOrResume(id.to_string()),
        ));
    }
    out.push(mk(
        HudButton::new(format!("btn-rm-{id}"), "삭제…", "DELETE").danger(),
        &focuses[4],
        format!("rm-{id}"),
        MainAction::Delete(id.to_string()),
    ));
    if done != Done::No && reuse_finished {
        out.push(mk(
            HudButton::new(format!("btn-reuse-{id}"), "다시 시작", "REUSE").go(),
            &focuses[5],
            format!("reuse-{id}"),
            MainAction::Reuse(id.to_string()),
        ));
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TickMode {
    Off,
    Ms33,
    Blink500,
    Every1s,
    Minute,
}

fn desired_tick_mode(disp: &TimerDisplay, blink_500ms: bool, wants_ms: bool) -> TickMode {
    if wants_ms {
        TickMode::Ms33
    } else if blink_500ms {
        TickMode::Blink500
    } else if disp.needs_1s {
        TickMode::Every1s
    } else if disp.rem_ms.is_some_and(|ms| ms > 300_000) {
        TickMode::Minute
    } else {
        TickMode::Off
    }
}

/// 다음 갱신까지 기다릴 시간: 5분 이하 상세는 33ms, 5분 초과는 다음 분 올림 경계(또는 5:00 경계)까지 한 번에 잔다.
fn next_wait(disp: &TimerDisplay, blink_500ms: bool, wants_ms: bool) -> Option<Duration> {
    if wants_ms {
        return Some(Duration::from_millis(MS_TICK_MS));
    }
    if blink_500ms {
        return Some(Duration::from_millis(500));
    }
    if disp.needs_1s {
        return Some(Duration::from_secs(1));
    }
    if let Some(ms) = disp.rem_ms
        && ms > 300_000
    {
        // N12B-R1-7: rem_ms > 300_000 단일 경계.
        // 예: 361_000ms(0:07) -> 360_000ms(0:06)까지 1s; 300_500ms(0:06) -> 300_000ms(05:00)까지 500ms.
        let rem_min = ms % 60_000;
        let wait_min = if rem_min == 0 { 60_000 } else { rem_min };
        let wait_ms = wait_min.min(ms - 300_000).max(50);
        return Some(Duration::from_millis(wait_ms));
    }
    None
}

// ───── 목록 행 Entity (UC-01, UC-08, UC-13, UC-14, UC-15) ─────

pub struct RowView {
    id: String,
    timer: Timer,
    store_dir: PathBuf,
    theme_dir: PathBuf,
    have_gif: [bool; 6],
    selected: bool,
    compact: bool,
    compact_width: f32,
    reuse_finished: bool,
    live: bool,
    display: TimerDisplay,
    last_rem_ms: Option<u64>,
    last_compact_lit: Option<usize>,
    blank_5m: bool,
    head_off: bool,
    blink_at: Instant,
    focus: FocusHandle,
    btn_focus: [FocusHandle; 6],
    tick_mode: TickMode,
    tick_task: Option<Task<()>>,
    blank_task: Option<Task<()>>,
    on_action: ActionFn,
    on_hot: HotFn,
}

fn compact_row_lit(
    timer: &Timer,
    disp: &TimerDisplay,
    compact: bool,
    selected: bool,
    compact_width: f32,
    now: &Zoned,
) -> Option<usize> {
    if !(compact && selected && disp.done == Done::No) {
        return None;
    }
    let period = period_secs(timer, now);
    let inner_w = (compact_width - 84.0).max(160.0);
    let n = meter_count(inner_w).max(12);
    Some(match disp.secs_to_fire {
        Some(s) => meter_lit(n, s, period),
        None if timer.state.phase == Phase::Running => n,
        None => 0,
    })
}

impl RowView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        timer: Timer,
        store_dir: PathBuf,
        theme_dir: PathBuf,
        have_gif: [bool; 6],
        selected: bool,
        compact: bool,
        compact_width: f32,
        reuse_finished: bool,
        live: bool,
        on_action: ActionFn,
        on_hot: HotFn,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = Zoned::now();
        let display = timer_display(&id, &timer, &now);
        let last_rem_ms = display.rem_ms;
        let last_compact_lit =
            compact_row_lit(&timer, &display, compact, selected, compact_width, &now);
        let mut r = RowView {
            id,
            timer,
            store_dir,
            theme_dir,
            have_gif,
            selected,
            compact,
            compact_width,
            reuse_finished,
            live,
            display,
            last_rem_ms,
            last_compact_lit,
            blank_5m: false,
            head_off: false,
            blink_at: Instant::now(),
            focus: cx.focus_handle().tab_stop(selected),
            btn_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            tick_mode: TickMode::Off,
            tick_task: None,
            blank_task: None,
            on_action,
            on_hot,
        };
        r.sync_timer(cx);
        r
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn is_hot(&self) -> bool {
        self.display.hot
    }

    /// 저장소 스냅샷이나 선택·축소·재사용 설정 상태가 바뀌었을 때만 갱신한다.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_data(
        &mut self,
        timer: &Timer,
        have_gif: &[bool; 6],
        selected: bool,
        compact: bool,
        compact_width: f32,
        reuse_finished: bool,
        cx: &mut Context<Self>,
    ) {
        let now = Zoned::now();
        let next_disp = timer_display(&self.id, timer, &now);
        let next_lit = compact_row_lit(timer, &next_disp, compact, selected, compact_width, &now);
        let timer_changed = self.timer != *timer;
        let changed = timer_changed
            || self.have_gif != *have_gif
            || self.selected != selected
            || self.compact != compact
            || self.reuse_finished != reuse_finished
            || (compact && (self.compact_width - compact_width).abs() > 2.0)
            || !self.display.visually_eq(&next_disp)
            || self.last_compact_lit != next_lit;
        if !changed {
            self.last_rem_ms = next_disp.rem_ms;
            return;
        }
        let was_hot = self.display.hot;
        let was_sel = self.selected;
        let crossed = self.live && crossed_five_min(self.last_rem_ms, next_disp.rem_ms);
        self.timer = timer.clone();
        self.have_gif = *have_gif;
        self.selected = selected;
        self.compact = compact;
        self.compact_width = compact_width;
        self.reuse_finished = reuse_finished;
        self.focus = self.focus.clone().tab_stop(selected);
        self.last_rem_ms = next_disp.rem_ms;
        self.last_compact_lit = next_lit;
        self.display = next_disp;
        if timer_changed && self.tick_mode == TickMode::Minute {
            // 편집으로 남은 초 % 60이 바뀔 수 있으므로 분 경계 대기를 다시 맞춘다.
            self.tick_mode = TickMode::Off;
        }
        if crossed {
            self.trigger_5m_blank(cx);
        }
        if selected && (was_hot != self.display.hot || !was_sel) {
            (self.on_hot)(self.id.clone(), self.display.hot, cx);
        }
        self.sync_timer(cx);
        debug_notify::inc_row();
        cx.notify();
    }

    pub fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        if self.live == live {
            return;
        }
        self.live = live;
        if !live {
            self.tick_task = None;
            self.tick_mode = TickMode::Off;
            self.blank_task = None;
            self.blank_5m = false;
            self.head_off = false;
            return;
        }
        let now = Zoned::now();
        let next_disp = timer_display(&self.id, &self.timer, &now);
        let next_lit = compact_row_lit(
            &self.timer,
            &next_disp,
            self.compact,
            self.selected,
            self.compact_width,
            &now,
        );
        self.last_rem_ms = next_disp.rem_ms;
        if !self.display.visually_eq(&next_disp) || self.last_compact_lit != next_lit {
            self.display = next_disp;
            self.last_compact_lit = next_lit;
            debug_notify::inc_row();
            cx.notify();
        }
        self.sync_timer(cx);
    }

    fn trigger_5m_blank(&mut self, cx: &mut Context<Self>) {
        if cx.reduce_motion() || !self.live {
            return;
        }
        self.blank_5m = true;
        self.blank_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(BLANK_5M_MS))
                .await;
            let _ = this.update(cx, |r, cx| {
                r.blank_5m = false;
                r.blank_task = None;
                debug_notify::inc_row();
                cx.notify();
            });
        }));
    }

    fn wants_compact_blink(&self, cx: &App) -> bool {
        self.live
            && self.compact
            && self.selected
            && self.display.done == Done::No
            && matches!(self.timer.state.phase, Phase::Active | Phase::Running)
            && !cx.reduce_motion()
    }

    /// #8: 축소 창(480–1059)에서 접힌 상세가 열려 있는 선택 행 하나만 33ms 밀리초 틱을 돌린다.
    /// 와이드 창 목록 행은 밀리초 없이 1초 단위만 갱신한다.
    fn wants_compact_ms(&self, cx: &App) -> bool {
        self.live
            && self.compact
            && self.selected
            && self.display.done == Done::No
            && self.display.wants_ms(cx.reduce_motion())
    }

    fn sync_timer(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            self.tick_task = None;
            self.tick_mode = TickMode::Off;
            self.head_off = false;
            return;
        }
        let blink = self.wants_compact_blink(cx);
        let wants_ms = self.wants_compact_ms(cx);
        if !blink {
            self.head_off = false;
        }
        let mode = desired_tick_mode(&self.display, blink, wants_ms);
        if mode == TickMode::Off {
            self.tick_task = None;
            self.tick_mode = TickMode::Off;
            return;
        }
        // 같은 주기·모드면 실행 중인 tick_task를 유지해 500ms 깜빡임 위상과 분 경계 대기를 보존한다(N10b-R1-3).
        if self.tick_task.is_some() && self.tick_mode == mode {
            return;
        }
        let Some(wait) = next_wait(&self.display, blink, wants_ms) else {
            self.tick_task = None;
            self.tick_mode = TickMode::Off;
            return;
        };
        self.blink_at = Instant::now();
        self.tick_mode = mode;
        self.tick_task = Some(cx.spawn(async move |this, cx| {
            let mut delay = wait;
            loop {
                cx.background_executor().timer(delay).await;
                let res = this.update(cx, |r, cx| -> Option<Duration> {
                    if !r.live {
                        r.tick_mode = TickMode::Off;
                        return None;
                    }
                    let blink = r.wants_compact_blink(cx);
                    let mut changed = false;
                    if blink {
                        if r.blink_at.elapsed() >= Duration::from_millis(480) {
                            r.head_off = !r.head_off;
                            r.blink_at = Instant::now();
                            changed = true;
                        }
                    } else if r.head_off {
                        r.head_off = false;
                        changed = true;
                    }
                    let now = Zoned::now();
                    let next_disp = timer_display(&r.id, &r.timer, &now);
                    let next_lit = compact_row_lit(
                        &r.timer,
                        &next_disp,
                        r.compact,
                        r.selected,
                        r.compact_width,
                        &now,
                    );
                    let crossed = crossed_five_min(r.last_rem_ms, next_disp.rem_ms);
                    let hot_changed = r.display.hot != next_disp.hot;
                    let ms_changed = r.wants_compact_ms(cx) && r.display.rem_ms != next_disp.rem_ms;
                    let vis_changed = !r.display.visually_eq(&next_disp)
                        || r.last_compact_lit != next_lit
                        || ms_changed;
                    r.last_rem_ms = next_disp.rem_ms;
                    r.display = next_disp;
                    r.last_compact_lit = next_lit;
                    if vis_changed {
                        changed = true;
                    }
                    if crossed {
                        r.trigger_5m_blank(cx);
                    }
                    if r.selected && hot_changed {
                        (r.on_hot)(r.id.clone(), r.display.hot, cx);
                    }
                    if changed {
                        debug_notify::inc_row();
                        cx.notify();
                    }
                    let wants_ms = r.wants_compact_ms(cx);
                    r.tick_mode = desired_tick_mode(&r.display, blink, wants_ms);
                    let next = next_wait(&r.display, blink, wants_ms);
                    if next.is_none() {
                        r.tick_task = None;
                    }
                    next
                });
                match res {
                    Ok(Some(next)) => delay = next,
                    _ => break,
                }
            }
        }));
    }
}

impl Render for RowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hot = self.display.hot;
        let t = HudTheme::pick(hot);
        let now = Zoned::now();
        let focused = self.focus.is_focused(window);
        let id = self.id.clone();
        let on_sel = self.on_action.clone();
        let show_compact_ms = self.wants_compact_ms(cx);

        // 남은 시간(오른쪽): 5:00 경계 100ms 비움 중엔 자리만 유지.
        let rem_box: Option<AnyElement> = self.display.rem.as_deref().map(|v| {
            div()
                .ml_auto()
                .pl(px(dim::S2))
                .flex()
                .flex_col()
                .items_end()
                .gap(px(2.))
                .min_h(px(22.))
                .when(!self.blank_5m, |d| {
                    d.child(seg7(v, 20.0, t.ink))
                        .when(!self.display.unit.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Micro)
                                    .child(self.display.unit),
                            )
                        })
                })
                .into_any_element()
        });

        let retry_el = retries_left(self.timer.state.phase)
            .map(|left| retry_stripes(left, MAX_RETRIES as usize, &t));

        // 축소 창(폭 < 1060): 선택 행 안으로 상세를 접어 넣는다(UC-13). 끝난 단발은 UC-17 재사용·경고 포함.
        let folded: Option<AnyElement> = if self.compact && self.selected {
            let btns = action_buttons(
                &self.id,
                &self.timer,
                self.display.done,
                self.reuse_finished,
                true,
                t,
                &self.btn_focus,
                &self.on_action,
            );
            if self.display.done == Done::No {
                let period = period_secs(&self.timer, &now);
                let inner_w = (self.compact_width - 84.0).max(160.0);
                let n = meter_count(inner_w).max(12);
                let lit = match self.display.secs_to_fire {
                    Some(s) => meter_lit(n, s, period),
                    None if self.timer.state.phase == Phase::Running => n,
                    None => 0,
                };
                let rem_str = self.display.rem.as_deref().unwrap_or("--:--");
                let rem_digits: AnyElement = if show_compact_ms
                    && let Some((mmss, Some(ms), _)) = self.display.rem_ms.map(fmt_rem_ms)
                {
                    rem_seg(&mmss, ms, 40.0, t.ink).into_any_element()
                } else {
                    seg7(rem_str, 40.0, t.ink).into_any_element()
                };
                Some(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(dim::S3))
                        .pt(px(dim::S3))
                        .border_t_1()
                        .border_color(t.line)
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_color(t.ink)
                                                .hud_type(HudType::Section)
                                                .child("잔여"),
                                        )
                                        .child(
                                            div()
                                                .text_color(t.ink_soft)
                                                .hud_type(HudType::EnMicro)
                                                .child("REMAIN"),
                                        ),
                                )
                                .when(!self.blank_5m, |d| {
                                    d.child(rem_digits)
                                        .when(!self.display.unit.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::Note)
                                                    .child(self.display.unit),
                                            )
                                        })
                                })
                                .child(
                                    div()
                                        .ml_auto()
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::EnMicro)
                                        .child(format!("NEXT {}", self.display.next_hms)),
                                ),
                        )
                        .child(
                            HudMeter::new(n, lit)
                                .height(32.0)
                                .hot(hot)
                                .head_off(self.head_off)
                                .theme(t),
                        )
                        .child(div().flex().flex_wrap().gap(px(dim::S2)).children(btns))
                        .into_any_element(),
                )
            } else {
                let show_reuse_warn = self.reuse_finished && self.timer.command.is_some();
                Some(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(dim::S2))
                        .pt(px(dim::S3))
                        .border_t_1()
                        .border_color(t.line)
                        .when(show_reuse_warn, |d| d.child(reuse_command_warning(&t)))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .justify_end()
                                .gap(px(dim::S2))
                                .children(btns),
                        )
                        .into_any_element(),
                )
            }
        } else {
            None
        };

        // 행 테두리·선택·포커스(Spec·부품 상태: 기본/hover 1px ink_soft/active .08/focus 2px done/sel 2px ink·hot danger).
        let outline_color = if focused {
            Some(t.done)
        } else if self.selected {
            Some(t.ink)
        } else {
            None
        };
        let press = t.press;
        let hover_line = t.ink_soft;

        div()
            .id(SharedString::from(format!("row-el-{}", self.id)))
            .role(Role::ListItem)
            .accessibility_id(SharedString::from(format!("row-{}", self.id)))
            .aria_label(self.timer.title.clone())
            .track_focus(&self.focus)
            .tab_stop(self.selected)
            .relative()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(dim::S2))
            .p(px(dim::S3))
            .border_b_1()
            .border_color(if self.selected { t.ground } else { t.line })
            .cursor_pointer()
            .hover(move |s| s.border_color(hover_line))
            .active(move |s| s.bg(press))
            .on_click(move |_, w, cx| on_sel(MainAction::Select(id.clone()), w, cx))
            .when_some(outline_color, |d, c| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_2()
                        .border_color(c)
                        .rounded(px(dim::RADIUS)),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(dim::S3))
                    .child(hud_gif(
                        &self.theme_dir,
                        &self.have_gif,
                        &self.id,
                        model::gif_name(&self.timer),
                        56.0,
                        &t,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(dim::S2))
                                    .child(
                                        div()
                                            .text_color(t.ink)
                                            .hud_type(HudType::Sub)
                                            .child(self.timer.title.clone()),
                                    )
                                    .child(status_chip(&self.timer, self.display.done, &t))
                                    .when(hot, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .items_center()
                                                .h(px(24.))
                                                .px(px(6.))
                                                .border_2()
                                                .border_color(t.danger)
                                                .rounded(px(dim::RADIUS))
                                                .text_color(t.danger)
                                                .hud_type(HudType::Caption)
                                                .child("임박"),
                                        )
                                    })
                                    .children(rem_box),
                            )
                            // 부제 2줄 고정(36px = 18px × 2, R5-1 / spec-gpui).
                            .child(
                                div()
                                    .mt(px(dim::S1))
                                    .h(px(36.))
                                    .overflow_hidden()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(self.display.sub_line.clone()),
                            )
                            .children(retry_el),
                    ),
            )
            .children(
                self.timer.command.as_ref().map(|c| {
                    row_command_block(&self.id, &self.timer, c, &self.store_dir, &now, &t)
                }),
            )
            .children(folded)
    }
}

// ───── 상세 HUD Entity (UC-01, UC-08b, UC-14, UC-15) ─────

pub struct DetailView {
    timer: Option<(String, Timer)>,
    store_dir: PathBuf,
    live: bool,
    reuse_finished: bool,
    detail_width: f32,
    display: Option<TimerDisplay>,
    last_rem_ms: Option<u64>,
    last_lit: Option<usize>,
    blank_5m: bool,
    head_off: bool,
    blink_at: Instant,
    hot: bool,
    flash_on: bool,
    btn_focus: [FocusHandle; 6],
    tick_mode: TickMode,
    tick_task: Option<Task<()>>,
    flash_task: Option<Task<()>>,
    blank_task: Option<Task<()>>,
    on_action: ActionFn,
    on_hot: HotFn,
}

fn detail_meter_lit(detail_width: f32, timer: &Timer, disp: &TimerDisplay, now: &Zoned) -> usize {
    let n = meter_count((detail_width - 342.0).max(160.0)).max(20);
    let period = period_secs(timer, now);
    match disp.secs_to_fire {
        Some(s) => meter_lit(n, s, period),
        None if timer.state.phase == Phase::Running => n,
        None if disp.done != Done::No => n,
        None => 0,
    }
}

impl DetailView {
    pub fn new(
        store_dir: PathBuf,
        live: bool,
        reuse_finished: bool,
        on_action: ActionFn,
        on_hot: HotFn,
        cx: &mut Context<Self>,
    ) -> Self {
        DetailView {
            timer: None,
            store_dir,
            live,
            reuse_finished,
            detail_width: 664.0,
            display: None,
            last_rem_ms: None,
            last_lit: None,
            blank_5m: false,
            head_off: false,
            blink_at: Instant::now(),
            hot: false,
            flash_on: true,
            btn_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            tick_mode: TickMode::Off,
            tick_task: None,
            flash_task: None,
            blank_task: None,
            on_action,
            on_hot,
        }
    }

    pub fn set_reuse_finished(&mut self, reuse_finished: bool, cx: &mut Context<Self>) {
        if self.reuse_finished != reuse_finished {
            self.reuse_finished = reuse_finished;
            debug_notify::inc_detail();
            cx.notify();
        }
    }

    pub fn sync_timer(&mut self, next: Option<(String, Timer)>, cx: &mut Context<Self>) {
        let same_id = match (&self.timer, &next) {
            (Some((a, _)), Some((b, _))) => a == b,
            _ => false,
        };
        let Some((id, timer)) = next else {
            if self.timer.is_some() {
                self.timer = None;
                self.display = None;
                self.last_rem_ms = None;
                self.last_lit = None;
                self.hot = false;
                self.flash_on = true;
                self.head_off = false;
                self.blank_5m = false;
                self.tick_mode = TickMode::Off;
                self.tick_task = None;
                self.flash_task = None;
                self.blank_task = None;
                debug_notify::inc_detail();
                cx.notify();
            }
            return;
        };
        if !self.live {
            self.timer = Some((id, timer));
            if !same_id {
                self.display = None;
                self.last_rem_ms = None;
                self.last_lit = None;
            }
            return;
        }
        let now = Zoned::now();
        let disp = timer_display(&id, &timer, &now);
        let lit = detail_meter_lit(self.detail_width, &timer, &disp, &now);
        let timer_same = same_id && self.timer.as_ref().is_some_and(|(_, t)| *t == timer);
        if timer_same
            && self.display.as_ref().is_some_and(|d| d.visually_eq(&disp))
            && self.last_lit == Some(lit)
        {
            self.last_rem_ms = disp.rem_ms;
            return;
        }
        let was_hot = self.hot;
        let crossed_5m = same_id && self.live && crossed_five_min(self.last_rem_ms, disp.rem_ms);
        self.timer = Some((id.clone(), timer));
        self.last_rem_ms = disp.rem_ms;
        self.last_lit = Some(lit);
        self.display = Some(disp.clone());

        if !same_id {
            self.tick_mode = TickMode::Off;
            self.flash_task = None;
            self.blank_task = None;
            self.blank_5m = false;
            self.head_off = false;
            self.hot = disp.hot;
            self.flash_on = true;
            (self.on_hot)(id, self.hot, cx);
        } else {
            if !timer_same && self.tick_mode == TickMode::Minute {
                self.tick_mode = TickMode::Off;
            }
            if crossed_5m {
                self.trigger_5m_blank(cx);
            }
            if !was_hot && disp.hot {
                self.enter_hot(id, true, cx);
            } else if was_hot && !disp.hot {
                self.hot = false;
                self.flash_on = true;
                self.flash_task = None;
                (self.on_hot)(id, false, cx);
            }
        }
        self.sync_timer_loop(cx);
        debug_notify::inc_detail();
        cx.notify();
    }

    pub fn set_width(&mut self, w: f32, cx: &mut Context<Self>) {
        if (self.detail_width - w).abs() > 4.0 {
            self.detail_width = w;
            debug_notify::inc_detail();
            cx.notify();
        }
    }

    pub fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        if self.live == live {
            return;
        }
        self.live = live;
        if !live {
            self.tick_task = None;
            self.tick_mode = TickMode::Off;
            self.flash_task = None;
            self.blank_task = None;
            self.blank_5m = false;
            self.head_off = false;
            self.flash_on = true;
            return;
        }
        if let Some((id, timer)) = self.timer.clone() {
            let now = Zoned::now();
            let disp = timer_display(&id, &timer, &now);
            let lit = detail_meter_lit(self.detail_width, &timer, &disp, &now);
            self.last_rem_ms = disp.rem_ms;
            self.last_lit = Some(lit);
            // 숨김 중 이미 1분 이하가 됐으면 지난 깜빡임을 재생하지 않고 바로 최종 상태(Motion 보드).
            if self.hot != disp.hot {
                self.hot = disp.hot;
                self.flash_on = true;
                (self.on_hot)(id, self.hot, cx);
            }
            self.display = Some(disp);
            self.sync_timer_loop(cx);
            debug_notify::inc_detail();
            cx.notify();
        }
    }

    fn enter_hot(&mut self, id: String, animate: bool, cx: &mut Context<Self>) {
        self.hot = true;
        self.flash_on = true;
        self.flash_task = None;
        (self.on_hot)(id, true, cx);
        if !animate || !self.live || cx.reduce_motion() {
            return;
        }
        // UC-15: 200ms 켜짐 → 200ms 꺼짐 → 켜짐 유지(1회).
        self.flash_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(HOT_FLASH_MS))
                .await;
            if this
                .update(cx, |d, cx| {
                    if !d.live || !d.hot {
                        return;
                    }
                    d.flash_on = false;
                    debug_notify::inc_detail();
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(HOT_FLASH_MS))
                .await;
            let _ = this.update(cx, |d, cx| {
                d.flash_on = true;
                d.flash_task = None;
                debug_notify::inc_detail();
                cx.notify();
            });
        }));
    }

    fn trigger_5m_blank(&mut self, cx: &mut Context<Self>) {
        if cx.reduce_motion() || !self.live {
            return;
        }
        self.blank_5m = true;
        self.blank_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(BLANK_5M_MS))
                .await;
            let _ = this.update(cx, |d, cx| {
                d.blank_5m = false;
                d.blank_task = None;
                debug_notify::inc_detail();
                cx.notify();
            });
        }));
    }

    fn wants_blink(&self, cx: &App) -> bool {
        self.live
            && !cx.reduce_motion()
            && self
                .timer
                .as_ref()
                .is_some_and(|(_, t)| matches!(t.state.phase, Phase::Active | Phase::Running))
            && self.display.as_ref().is_some_and(|d| d.done == Done::No)
    }

    /// #8: 선택 타이머 상세 HUD에서 5분 이하·가시·비감속일 때만 약 30Hz(33ms) 밀리초 틱 실행.
    fn wants_ms(&self, cx: &App) -> bool {
        self.live
            && self
                .display
                .as_ref()
                .is_some_and(|d| d.wants_ms(cx.reduce_motion()))
    }

    fn sync_timer_loop(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            self.tick_task = None;
            self.tick_mode = TickMode::Off;
            self.head_off = false;
            return;
        }
        let blink = self.wants_blink(cx);
        let wants_ms = self.wants_ms(cx);
        if !blink {
            self.head_off = false;
        }
        let mode = self
            .display
            .as_ref()
            .map_or(TickMode::Off, |d| desired_tick_mode(d, blink, wants_ms));
        if mode == TickMode::Off {
            self.tick_task = None;
            self.tick_mode = TickMode::Off;
            return;
        }
        // 같은 주기·모드면 실행 중인 tick_task를 유지해 500ms 깜빡임 위상과 33ms 틱을 보존한다(N10b-R1-3).
        if self.tick_task.is_some() && self.tick_mode == mode {
            return;
        }
        let wait = self
            .display
            .as_ref()
            .and_then(|d| next_wait(d, blink, wants_ms));
        let Some(wait) = wait else {
            self.tick_task = None;
            self.tick_mode = TickMode::Off;
            return;
        };
        self.blink_at = Instant::now();
        self.tick_mode = mode;
        self.tick_task = Some(cx.spawn(async move |this, cx| {
            let mut delay = wait;
            loop {
                cx.background_executor().timer(delay).await;
                let res = this.update(cx, |d, cx| -> Option<Duration> {
                    if !d.live {
                        d.tick_mode = TickMode::Off;
                        return None;
                    }
                    let (id, timer) = d.timer.clone()?;
                    let blink = d.wants_blink(cx);
                    let mut changed = false;
                    if blink {
                        if d.blink_at.elapsed() >= Duration::from_millis(480) {
                            d.head_off = !d.head_off;
                            d.blink_at = Instant::now();
                            changed = true;
                        }
                    } else if d.head_off {
                        d.head_off = false;
                        changed = true;
                    }
                    let now = Zoned::now();
                    let next_disp = timer_display(&id, &timer, &now);
                    let next_lit = detail_meter_lit(d.detail_width, &timer, &next_disp, &now);
                    let crossed = crossed_five_min(d.last_rem_ms, next_disp.rem_ms);
                    let was_hot = d.hot;
                    let ms_changed = next_disp.wants_ms(cx.reduce_motion())
                        && d.display.as_ref().and_then(|cur| cur.rem_ms) != next_disp.rem_ms;
                    let vis_changed = !d
                        .display
                        .as_ref()
                        .is_some_and(|cur| cur.visually_eq(&next_disp))
                        || d.last_lit != Some(next_lit)
                        || ms_changed;
                    d.last_rem_ms = next_disp.rem_ms;
                    d.last_lit = Some(next_lit);
                    d.display = Some(next_disp.clone());
                    if vis_changed {
                        changed = true;
                    }
                    if crossed {
                        d.trigger_5m_blank(cx);
                    }
                    if !was_hot && next_disp.hot {
                        d.enter_hot(id, true, cx);
                        changed = true;
                    } else if was_hot && !next_disp.hot {
                        d.hot = false;
                        d.flash_on = true;
                        d.flash_task = None;
                        (d.on_hot)(id, false, cx);
                        changed = true;
                    }
                    if changed {
                        debug_notify::inc_detail();
                        cx.notify();
                    }
                    let wants_ms = next_disp.wants_ms(cx.reduce_motion());
                    d.tick_mode = desired_tick_mode(&next_disp, blink, wants_ms);
                    let next = next_wait(&next_disp, blink, wants_ms);
                    if next.is_none() {
                        d.tick_task = None;
                    }
                    next
                });
                match res {
                    Ok(Some(next)) => delay = next,
                    _ => break,
                }
            }
        }));
    }
}

impl Render for DetailView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((id, timer)) = &self.timer else {
            return div()
                .size_full()
                .bg(HudTheme::normal().ground)
                .into_any_element();
        };
        let now = Zoned::now();
        let disp = self
            .display
            .clone()
            .unwrap_or_else(|| timer_display(id, timer, &now));
        let vis_hot = self.hot && self.flash_on;
        let t = HudTheme::pick(vis_hot);
        let reduce = cx.reduce_motion();
        let show_ms = disp.wants_ms(reduce);

        // 진행 막대(창 폭에 맞춰 칸 수 계산: 기본 664px에서 정확히 46칸)와 주기 단위 눈금(0 · 50% · DUE 80% · 100%).
        let n = meter_count((self.detail_width - 342.0).max(160.0)).max(20);
        let period = period_secs(timer, &now);
        let lit = match disp.secs_to_fire {
            Some(s) => meter_lit(n, s, period),
            None if timer.state.phase == Phase::Running => n,
            None if disp.done != Done::No => n,
            None => 0,
        };
        let ticks = scale_ticks(period);
        let rem_str = disp.rem.as_deref().unwrap_or("--:--");
        let sh = seg_h(rem_str);
        let (p_ko, p_en, p_val) = period_pair(&timer.schedule);

        // 명령 패널(명령 있음 vs 알림 전용).
        let cmd_panel = match &timer.command {
            Some(c) => {
                let (approved, tampered) = model::approval(timer, &now);
                // 개행 수와 무관하게 항상 높이 상한 + 상시 스크롤바를 걸고, 경고·변조 배너가 겹쳐도 하단 버튼이 밀려나지 않게 한다(N10b-R1-1, N10b-R2-1).
                let cmd_body: AnyElement = div()
                    .id(SharedString::from(format!("detail-cmd-{id}")))
                    .w_full()
                    .min_w_0()
                    .min_h(px(20.))
                    .max_h(px(96.))
                    .pr(px(16.))
                    .child(visible_mono(&c.command, HudType::Code, &t))
                    .overflow_y_scrollbar()
                    .into_any_element();
                let cwd_body: AnyElement = div()
                    .id(SharedString::from(format!("detail-cwd-{id}")))
                    .w_full()
                    .min_w_0()
                    .max_h(px(42.))
                    .pr(px(16.))
                    .text_color(t.ink)
                    .hud_type(HudType::Code)
                    .child(cwd_text(c, &self.store_dir))
                    .overflow_y_scrollbar()
                    .into_any_element();
                let row = |ko: &'static str, en: &'static str, val: AnyElement| {
                    div()
                        .flex_none()
                        .flex()
                        .items_start()
                        .gap(px(dim::S3))
                        .child(
                            div()
                                .w(px(72.))
                                .flex_none()
                                .child(div().text_color(t.ink_soft).hud_type(HudType::Ui).child(ko))
                                .child(
                                    div()
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::EnMicro)
                                        .child(en),
                                ),
                        )
                        .child(div().flex_1().min_w_0().child(val))
                };
                let cmd_row = div()
                    .flex_none()
                    .flex()
                    .items_start()
                    .gap(px(dim::S3))
                    .child(
                        div()
                            .w(px(72.))
                            .flex_none()
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Ui)
                                    .child("명령"),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("COMMAND"),
                            ),
                    )
                    .child(div().flex_1().min_w_0().child(cmd_body));
                let timeout_str = format!(
                    "{} ({}초)",
                    model::fmt_secs(c.timeout_secs.into()).unwrap_or_default(),
                    c.timeout_secs
                );
                let limit_val: AnyElement = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::Ui)
                            .child(timeout_str),
                    )
                    .when(!tampered, |d| {
                        d.child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::Ui)
                                .child("·"),
                        )
                        .child(if timer.state.approved.is_some() {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().size(px(8.)).flex_none().bg(t.done))
                                .child(
                                    div()
                                        .text_color(t.ink)
                                        .hud_type(HudType::Ui)
                                        .child(approved.clone()),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .text_color(t.danger)
                                .hud_type(HudType::Ui)
                                .child(approved.clone())
                                .into_any_element()
                        })
                    })
                    .into_any_element();

                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink(1.0)
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .px(px(dim::S3))
                    .py(px(6.))
                    .border_2()
                    .border_color(t.ink_soft)
                    .rounded(px(dim::RADIUS))
                    .children(model::command_warning(c).map(|w| warning_line(w, &t).flex_none()))
                    .child(cmd_row)
                    .child(row("위치", "CWD", cwd_body))
                    .child(row("제한", "TIMEOUT", limit_val))
                    .when(tampered, |d| d.child(tamper_line(approved, &t)))
            }
            None => div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(dim::S3))
                .px(px(dim::S3))
                .py(px(10.))
                .border_2()
                .border_color(t.ink_soft)
                .rounded(px(dim::RADIUS))
                .child(
                    div()
                        .w(px(72.))
                        .flex_none()
                        .child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::Ui)
                                .child("알림"),
                        )
                        .child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::EnMicro)
                                .child("NOTIFY"),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Ui)
                        .child("알림 전용(명령 없음) — 발화 시 OS 토스트와 GIF 팝업으로 알립니다."),
                ),
        };

        let status_tabs = [
            ("대기", "PENDING"),
            ("활성", "ACTIVE"),
            ("정지", "PAUSED"),
            ("완료", "DONE"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (ko, en))| {
            HudTab::state(("det-st", i), ko, en)
                .on(disp.status_tab == i)
                .theme(t)
        });

        let btns = action_buttons(
            id,
            timer,
            disp.done,
            self.reuse_finished,
            false,
            t,
            &self.btn_focus,
            &self.on_action,
        );
        let show_reuse_warn =
            disp.done != Done::No && self.reuse_finished && timer.command.is_some();
        let rem_digits: AnyElement =
            if show_ms && let Some((mmss, Some(ms), _)) = disp.rem_ms.map(fmt_rem_ms) {
                rem_seg(&mmss, ms, 48.0, t.ink).into_any_element()
            } else {
                seg7(rem_str, sh, t.ink).into_any_element()
            };

        let bg_band: AnyElement = if vis_hot {
            hot_band(&t).into_any_element()
        } else {
            rail(&t).into_any_element()
        };

        // 눈금 0 · 50% · DUE(80%) · 100%
        let scale_bar = div()
            .relative()
            .w_full()
            .h(px(34.))
            .mt(px(6.))
            .text_color(t.danger)
            // 0
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(4.))
                    .h(px(14.))
                    .bg(t.danger),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(18.))
                    .hud_type(HudType::Tick)
                    .child("0"),
            )
            // 50%
            .child(
                div()
                    .absolute()
                    .left(relative(0.5))
                    .top_0()
                    .w(px(4.))
                    .h(px(14.))
                    .bg(t.danger),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(0.48))
                    .top(px(18.))
                    .flex()
                    .items_baseline()
                    .child(div().hud_type(HudType::Tick).child(ticks.mid))
                    .child(div().hud_type(HudType::Micro).child(ticks.unit)),
            )
            // DUE 80%
            .child(
                div()
                    .absolute()
                    .left(relative(0.8))
                    .top_0()
                    .w(px(4.))
                    .h(px(14.))
                    .bg(t.danger),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(0.82))
                    .top(px(1.))
                    .hud_type(HudType::Tick)
                    .child("DUE"),
            )
            // 100%
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(px(4.))
                    .h(px(14.))
                    .bg(t.danger),
            )
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top(px(18.))
                    .flex()
                    .items_baseline()
                    .child(div().hud_type(HudType::Tick).child(ticks.full))
                    .child(div().hud_type(HudType::Micro).child(ticks.unit)),
            );

        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(div().absolute().inset_0().child(bg_band))
            // 탭 머리("진행률" / "임박")
            .child(
                div()
                    .absolute()
                    .left(px(60.))
                    .top(px(2.))
                    .h(px(30.))
                    .child(tab_head(14.0, t.ground).absolute().inset_0().size_full())
                    .child(
                        div()
                            .relative()
                            .pl(px(12.))
                            .pr(px(22.))
                            .pt(px(1.))
                            .text_color(t.ink)
                            .hud_type(HudType::Section)
                            .child(if vis_hot { "임박" } else { "진행률" }),
                    ),
            )
            // 모따기 패널
            .child(
                div()
                    .absolute()
                    .top(px(32.))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .child(
                        chamfer_panel(72.0, 220.0, 252.0, t.ground)
                            .absolute()
                            .inset_0()
                            .size_full(),
                    )
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .pt(px(12.))
                            .pr(px(dim::S1))
                            .pb(px(10.))
                            .pl(px(dim::S6))
                            // N10b-R2-1: 와이드 최소 높이(560px)에서도 상단+명령 패널이 세로 스크롤되고 하단 동작 버튼은 잘리지 않는다.
                            .child(
                                div()
                                    .id("detail-body-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .pr(px(18.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            // 1. 상단 HUD 행(막대 프레임 + 우측 블록/쌍)
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .ml(px(42.))
                                                    .flex()
                                                    .items_start()
                                                    .gap(px(dim::S3))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .border_2()
                                                            .border_color(t.ink)
                                                            .pt(px(dim::S3))
                                                            .px(px(dim::S3))
                                                            .pb(px(10.))
                                                            .child(
                                                                HudMeter::new(n, lit)
                                                                    .height(76.0)
                                                                    .hot(vis_hot)
                                                                    .head_off(self.head_off)
                                                                    .theme(t),
                                                            )
                                                            .child(scale_bar)
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_end()
                                                                    .gap(px(dim::S4))
                                                                    .mt(px(dim::S1))
                                                                    .min_h(px(90.))
                                                                    .child(
                                                                        div()
                                                                            .flex_none()
                                                                            .child(
                                                                                div()
                                                                                    .text_color(
                                                                                        t.ink,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::Hero,
                                                                                    )
                                                                                    .child("잔여"),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .mt(px(
                                                                                        dim::S1,
                                                                                    ))
                                                                                    .text_color(
                                                                                        t.ink_soft,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::EnLg,
                                                                                    )
                                                                                    .child(
                                                                                        "REMAIN",
                                                                                    ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .flex()
                                                                            .flex_col()
                                                                            .items_end()
                                                                            .justify_end()
                                                                            .gap(px(2.))
                                                                            .min_h(px(90.))
                                                                            .when(
                                                                                !self.blank_5m,
                                                                                |d| {
                                                                                    d.child(
                                                                                        rem_digits,
                                                                                    )
                                                                                    .when(
                                                                                        !disp
                                                                                            .unit
                                                                                            .is_empty(
                                                                                            ),
                                                                                        |d| {
                                                                                            d.child(
                                                                                                div()
                                                                                                    .text_color(
                                                                                                        t.ink_soft,
                                                                                                    )
                                                                                                    .hud_type(
                                                                                                        HudType::Caption,
                                                                                                    )
                                                                                                    .child(
                                                                                                        disp.unit,
                                                                                                    ),
                                                                                            )
                                                                                        },
                                                                                    )
                                                                                },
                                                                            ),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(178.))
                                                            .flex_none()
                                                            .flex()
                                                            .flex_col()
                                                            // 제목 블록(명령이 있으면 오른쪽 경고 사선)
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_stretch()
                                                                    .border_2()
                                                                    .border_color(t.ink)
                                                                    .rounded(px(dim::RADIUS))
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .py(px(dim::S2))
                                                                            .pl(px(dim::S3))
                                                                            .pr(px(dim::S2))
                                                                            .child(
                                                                                div()
                                                                                    .text_color(
                                                                                        t.ink,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::Sub,
                                                                                    )
                                                                                    .child(
                                                                                        sched_code(
                                                                                            id,
                                                                                            &timer
                                                                                                .schedule,
                                                                                        ),
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .text_color(
                                                                                        t.ink,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::Title,
                                                                                    )
                                                                                    .overflow_hidden(
                                                                                    )
                                                                                    .child(
                                                                                        timer
                                                                                            .title
                                                                                            .clone(
                                                                                            ),
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .text_color(
                                                                                        t.ink_soft,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::En,
                                                                                    )
                                                                                    .child(kind_en(
                                                                                        timer,
                                                                                    )),
                                                                            ),
                                                                    )
                                                                    .when(
                                                                        timer.command.is_some(),
                                                                        |d| {
                                                                            d.child(
                                                                                hazard(
                                                                                    7.0, 14.0,
                                                                                    t.danger,
                                                                                )
                                                                                .w(px(22.))
                                                                                .flex_none()
                                                                                .my(px(7.))
                                                                                .mr(px(7.)),
                                                                            )
                                                                        },
                                                                    ),
                                                            )
                                                            // 주기·시도 쌍
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .gap(px(dim::S2))
                                                                    .mt(px(dim::S3))
                                                                    .child(
                                                                        div()
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap(px(dim::S2))
                                                                            .child(
                                                                                div()
                                                                                    .text_color(
                                                                                        t.ink,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::Section,
                                                                                    )
                                                                                    .child(p_ko),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .flex_1()
                                                                                    .pt(px(5.))
                                                                                    .text_color(
                                                                                        t.ink_soft,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::EnMicro,
                                                                                    )
                                                                                    .child(p_en),
                                                                            )
                                                                            .child(seg7(
                                                                                &p_val, 24.0,
                                                                                t.ink,
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap(px(dim::S2))
                                                                            .child(
                                                                                div()
                                                                                    .text_color(
                                                                                        t.ink,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::Section,
                                                                                    )
                                                                                    .child("시도"),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .flex_1()
                                                                                    .pt(px(5.))
                                                                                    .text_color(
                                                                                        t.ink_soft,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::EnMicro,
                                                                                    )
                                                                                    .child("RETRY"),
                                                                            )
                                                                            .child(seg7(
                                                                                &timer
                                                                                    .state
                                                                                    .failures
                                                                                    .to_string(),
                                                                                24.0,
                                                                                t.ink,
                                                                            )),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            // 2. 상태 탭 4개 + 다음 발화 상자 (N10c-R1-2: 1060px 최소 와이드 폭 겹침 방지)
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .items_stretch()
                                                    .gap(px(10.))
                                                    .children(status_tabs)
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(dim::S1))
                                                            .px(px(dim::S2))
                                                            .border_2()
                                                            .border_color(t.ink)
                                                            .rounded(px(dim::RADIUS))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .child(
                                                                        div()
                                                                            .text_color(t.ink)
                                                                            .hud_type(HudType::Sub)
                                                                            .whitespace_nowrap()
                                                                            .child("다음 발화"),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_color(t.ink_soft)
                                                                            .hud_type(
                                                                                HudType::EnMicro,
                                                                            )
                                                                            .child("NEXT FIRE"),
                                                                    ),
                                                            )
                                                            .child(seg7(
                                                                &disp.next_hms,
                                                                20.0,
                                                                t.ink,
                                                            )),
                                                    ),
                                            )
                                            // 3. 명령 패널
                                            .child(cmd_panel)
                                            .when(show_reuse_warn, |d| {
                                                d.child(reuse_command_warning(&t))
                                            }),
                                    )
                                    .overflow_y_scrollbar(),
                            )
                            // 4. 동작 버튼(오른쪽 아래 고정, hot에서도 평소 잉크)
                            .child(
                                div()
                                    .flex_none()
                                    .pr(px(dim::S3))
                                    .flex()
                                    .justify_end()
                                    .gap(px(dim::S3))
                                    .children(btns),
                            ),
                    ),
            )
            .into_any_element()
    }
}

// ───── 완료 보드 Entity (UC-12, UC-12b) ─────

pub struct FinishedView {
    completed: Vec<(String, Timer)>,
    missed: Vec<(String, Timer)>,
    selected: String,
    compact: bool,
    reuse_finished: bool,
    live: bool,
    chev_tick: u64,
    chev_task: Option<Task<()>>,
    back_focus: FocusHandle,
    btn_focus: [FocusHandle; 6],
    on_action: ActionFn,
}

impl FinishedView {
    pub fn new(
        live: bool,
        reuse_finished: bool,
        on_action: ActionFn,
        cx: &mut Context<Self>,
    ) -> Self {
        FinishedView {
            completed: Vec::new(),
            missed: Vec::new(),
            selected: String::new(),
            compact: false,
            reuse_finished,
            live,
            chev_tick: 0,
            chev_task: None,
            back_focus: cx.focus_handle().tab_stop(true),
            btn_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            on_action,
        }
    }

    pub fn back_focus(&self) -> &FocusHandle {
        &self.back_focus
    }

    pub fn total_rows(&self) -> usize {
        self.completed.len() + self.missed.len()
    }

    /// 완료 보드 진입 시 호출: 쉐브론을 1회만 아래→위로 점등한다(Motion 보드).
    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        completed: Vec<(String, Timer)>,
        missed: Vec<(String, Timer)>,
        selected: String,
        compact: bool,
        reuse_finished: bool,
        replay: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = self.completed != completed
            || self.missed != missed
            || self.selected != selected
            || self.compact != compact
            || self.reuse_finished != reuse_finished;
        self.completed = completed;
        self.missed = missed;
        self.selected = selected;
        self.compact = compact;
        self.reuse_finished = reuse_finished;
        if replay {
            self.play_once(cx);
        } else if changed {
            let end = chevron_ticks(self.total_rows());
            if self.chev_task.is_none() {
                self.chev_tick = end;
            }
            debug_notify::inc_finished();
            cx.notify();
        }
    }

    pub fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        if self.live == live {
            return;
        }
        self.live = live;
        if !live {
            self.chev_task = None;
            self.chev_tick = chevron_ticks(self.total_rows());
            return;
        }
        debug_notify::inc_finished();
        cx.notify();
    }

    fn play_once(&mut self, cx: &mut Context<Self>) {
        let end = chevron_ticks(self.total_rows());
        self.chev_task = None;
        if end == 0 || !self.live || cx.reduce_motion() {
            self.chev_tick = end;
            debug_notify::inc_finished();
            cx.notify();
            return;
        }
        self.chev_tick = 0;
        self.chev_task = Some(cx.spawn(async move |this, cx| {
            for tick in 1..=end {
                cx.background_executor()
                    .timer(Duration::from_millis(CHEVRON_STEP_MS))
                    .await;
                if this
                    .update(cx, |f, cx| {
                        if !f.live {
                            return;
                        }
                        f.chev_tick = tick;
                        debug_notify::inc_finished();
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |f, _| f.chev_task = None);
        }));
        debug_notify::inc_finished();
        cx.notify();
    }

    fn selected_timer(&self) -> Option<(&str, &Timer, Done)> {
        if let Some((id, t)) = self.completed.iter().find(|(i, _)| i == &self.selected) {
            return Some((id, t, Done::Completed));
        }
        if let Some((id, t)) = self.missed.iter().find(|(i, _)| i == &self.selected) {
            return Some((id, t, Done::Missed));
        }
        self.completed
            .first()
            .map(|(id, t)| (id.as_str(), t, Done::Completed))
            .or_else(|| {
                self.missed
                    .first()
                    .map(|(id, t)| (id.as_str(), t, Done::Missed))
            })
    }
}

impl Render for FinishedView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let tick = self.chev_tick;
        let done_n = self.completed.len();
        let miss_n = self.missed.len();
        let sel_info = self
            .selected_timer()
            .map(|(id, tm, d)| (id.to_string(), tm.clone(), d));

        let foot_btns: Vec<AnyElement> = sel_info
            .as_ref()
            .map(|(id, tm, d)| {
                action_buttons(
                    id,
                    tm,
                    *d,
                    self.reuse_finished,
                    self.compact,
                    t,
                    &self.btn_focus,
                    &self.on_action,
                )
            })
            .unwrap_or_default();
        let show_reuse_warn = self.reuse_finished
            && sel_info
                .as_ref()
                .is_some_and(|(_, tm, _)| tm.command.is_some());

        if self.compact {
            let back_cb = self.on_action.clone();
            let render_compact_item =
                |id: &str, timer: &Timer, kind: ChevronKind, order_idx: usize, sel: bool| {
                    let stage = chevron_stage(order_idx, tick, kind.cap());
                    let id2 = id.to_string();
                    let cb = self.on_action.clone();
                    div()
                        .id(SharedString::from(format!("fin-c-{id}")))
                        .role(Role::Button)
                        .aria_label(timer.title.clone())
                        .flex()
                        .items_center()
                        .gap(px(dim::S3))
                        .py(px(dim::S1))
                        .px(px(dim::S2))
                        .cursor_pointer()
                        .on_click(move |_, w, cx| cb(MainAction::Select(id2.clone()), w, cx))
                        .child(chevron(ChevronSize::Popup, true, kind, stage, &t))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(dim::S2))
                                .px(px(6.))
                                .py(px(2.))
                                .when(sel, |d| d.border_2().border_color(t.ink))
                                .opacity(if stage > 0 { 1.0 } else { 0.0 })
                                .child(
                                    div()
                                        .text_color(t.ink)
                                        .hud_type(HudType::Tick)
                                        .child(id.to_ascii_uppercase()),
                                )
                                .child(
                                    div()
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::Caption)
                                        .child(finished_when(&timer.schedule)),
                                )
                                .child(
                                    div()
                                        .text_color(t.ink)
                                        .hud_type(HudType::Ui)
                                        .child(timer.title.clone()),
                                ),
                        )
                };

            let done_rows: Vec<_> = self
                .completed
                .iter()
                .enumerate()
                .map(|(i, (id, tm))| {
                    let order = done_n.saturating_sub(1 + i);
                    render_compact_item(id, tm, ChevronKind::Done, order, id == &self.selected)
                })
                .collect();
            let miss_rows: Vec<_> = self
                .missed
                .iter()
                .enumerate()
                .map(|(i, (id, tm))| {
                    let order = done_n + miss_n.saturating_sub(1 + i);
                    render_compact_item(id, tm, ChevronKind::Miss, order, id == &self.selected)
                })
                .collect();

            return div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(dim::S3))
                .p(px(dim::S4))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(dim::S3))
                        .child(
                            HudButton::new("fin-back", "뒤로", "BACK")
                                .small()
                                .theme(t)
                                .track_focus(&self.back_focus)
                                .tab_stop(true)
                                .accessibility_id("finished-back")
                                .on_click(move |_, w, cx| back_cb(MainAction::CloseSubView, w, cx)),
                        )
                        .child(
                            div()
                                .text_color(t.ink)
                                .hud_type(HudType::Section)
                                .child("끝난 타이머"),
                        ),
                )
                .child(
                    div()
                        .id("finished-board-compact")
                        .flex_1()
                        .min_h_0()
                        .bg(t.board)
                        .p(px(dim::S3))
                        .flex()
                        .flex_col()
                        .gap(px(dim::S2))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_color(t.ink)
                                        .hud_type(HudType::Label)
                                        .child("완료"),
                                )
                                .child(
                                    div()
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::EnMicro)
                                        .child("DONE"),
                                ),
                        )
                        .children(done_rows)
                        .when(miss_n > 0, |d| {
                            d.child(
                                div()
                                    .mt(px(dim::S3))
                                    .flex()
                                    .items_baseline()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_color(t.ink)
                                            .hud_type(HudType::Label)
                                            .child("놓침"),
                                    )
                                    .child(
                                        div()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::EnMicro)
                                            .child("MISSED · NOT RUN"),
                                    ),
                            )
                            .children(miss_rows)
                        })
                        .overflow_y_scrollbar(),
                )
                .when(show_reuse_warn, |d| d.child(reuse_command_warning(&t)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(dim::S2))
                        .children(foot_btns),
                )
                .into_any_element();
        }

        // 와이드 완료 보드(UC-12, 2열: 완료 / 놓침)
        let render_wide_item =
            |id: &str, timer: &Timer, kind: ChevronKind, order_idx: usize, sel: bool| {
                let stage = chevron_stage(order_idx, tick, kind.cap());
                let id2 = id.to_string();
                let cb = self.on_action.clone();
                div()
                    .id(SharedString::from(format!("fin-w-{id}")))
                    .role(Role::Button)
                    .aria_label(timer.title.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(dim::S2))
                    .py(px(dim::S3))
                    .cursor_pointer()
                    .on_click(move |_, w, cx| cb(MainAction::Select(id2.clone()), w, cx))
                    .child(chevron(ChevronSize::Board, true, kind, stage, &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(px(6.))
                            .px(px(6.))
                            .py(px(4.))
                            .when(sel, |d| d.border_2().border_color(t.ink))
                            .opacity(if stage > 0 { 1.0 } else { 0.0 })
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(6.))
                                    .pb(px(2.))
                                    .border_b_2()
                                    .border_color(t.ink)
                                    .child(
                                        div()
                                            .text_color(t.ink)
                                            .hud_type(HudType::Tick)
                                            .child(id.to_ascii_uppercase()),
                                    )
                                    .child(
                                        div()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::Caption)
                                            .child(finished_when(&timer.schedule)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Ui)
                                    .overflow_hidden()
                                    .child(timer.title.clone()),
                            ),
                    )
                    .child(chevron(ChevronSize::Board, false, kind, stage, &t))
            };

        let done_rows: Vec<_> = self
            .completed
            .iter()
            .enumerate()
            .map(|(i, (id, tm))| {
                let order = done_n.saturating_sub(1 + i);
                render_wide_item(id, tm, ChevronKind::Done, order, id == &self.selected)
            })
            .collect();
        let miss_rows: Vec<_> = self
            .missed
            .iter()
            .enumerate()
            .map(|(i, (id, tm))| {
                let order = done_n + miss_n.saturating_sub(1 + i);
                render_wide_item(id, tm, ChevronKind::Miss, order, id == &self.selected)
            })
            .collect();

        let sel_label = sel_info
            .as_ref()
            .map(|(id, tm, _)| {
                format!(
                    "선택: {} {}. Esc로 HUD 보기.",
                    id.to_ascii_uppercase(),
                    tm.title
                )
            })
            .unwrap_or_else(|| "끝난 단발 타이머·1회 알람 보드.".into());

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.ground)
            // 상단 헤더
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(dim::S3))
                    .px(px(dim::S4))
                    .py(px(dim::S3))
                    .border_b_2()
                    .border_color(t.ink)
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Title)
                                    .child("끝난 타이머"),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::En)
                                    .child("FINISHED · ONE-SHOT"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(dim::S2))
                            .h(px(24.))
                            .px(px(dim::S2))
                            .border_2()
                            .border_color(t.ink_soft)
                            .rounded(px(dim::RADIUS))
                            .child(div().size(px(8.)).bg(t.done))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Caption)
                                    .child(format!("완료 {done_n}")),
                            )
                            .child(
                                div()
                                    .ml(px(4.))
                                    .size(px(8.))
                                    .border_2()
                                    .border_color(t.amber),
                            )
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Caption)
                                    .child(format!("놓침 {miss_n}")),
                            ),
                    ),
            )
            // 검정 보드(2열 + 민트 구분선)
            .child(
                div()
                    .id("finished-board-wide")
                    .flex_1()
                    .min_h_0()
                    .bg(t.board)
                    .child(
                        div()
                            .w_full()
                            .min_h_full()
                            .flex()
                            .items_stretch()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(dim::S4))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap(px(6.))
                                            .mb(px(dim::S2))
                                            .child(
                                                div()
                                                    .text_color(t.ink)
                                                    .hud_type(HudType::Label)
                                                    .child("완료"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::EnMicro)
                                                    .child("DONE"),
                                            ),
                                    )
                                    .when(done_rows.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_color(t.ink_soft)
                                                .hud_type(HudType::Note)
                                                .child("없음"),
                                        )
                                    })
                                    .children(done_rows),
                            )
                            .child(div().w(px(3.)).flex_none().bg(t.done))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(dim::S4))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap(px(6.))
                                            .mb(px(dim::S2))
                                            .child(
                                                div()
                                                    .text_color(t.ink)
                                                    .hud_type(HudType::Label)
                                                    .child("놓침"),
                                            )
                                            .child(
                                                div()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::EnMicro)
                                                    .child("MISSED · NOT RUN"),
                                            ),
                                    )
                                    .when(miss_rows.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_color(t.ink_soft)
                                                .hud_type(HudType::Note)
                                                .child("없음"),
                                        )
                                    })
                                    .children(miss_rows),
                            ),
                    )
                    .overflow_y_scrollbar(),
            )
            // 하단 안내 + 명령 재사용 보안 경고(UC-17) + 동작 버튼
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(dim::S3))
                    .p(px(dim::S4))
                    .when(show_reuse_warn, |d| d.child(reuse_command_warning(&t)))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .gap(px(dim::S4))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(sel_label),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .flex_none()
                                    .justify_end()
                                    .gap(px(dim::S3))
                                    .children(foot_btns),
                            ),
                    ),
            )
            .into_any_element()
    }
}

// ───── 실행 이력 패널 (UC-09, UC-09b) ─────

pub fn render_history(
    id: &str,
    title: &str,
    entries: &[HistoryEntry],
    now: &Zoned,
    compact: bool,
    close_focus: &FocusHandle,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let t = HudTheme::normal();
    let head_btn = if compact {
        HudButton::new(format!("history-close-{id}"), "뒤로", "BACK")
    } else {
        HudButton::new(format!("history-close-{id}"), "이력 닫기", "CLOSE")
    }
    .small()
    .theme(t)
    .track_focus(close_focus)
    .tab_stop(true)
    .accessibility_id(format!("history-{id}"))
    .on_click(on_close);

    let list_body = div()
        .id("history-scroll")
        .flex_1()
        .min_h_0()
        .px(px(dim::S4))
        .pb(px(dim::S4))
        .when(entries.is_empty(), |d| {
            d.child(
                div()
                    .pt(px(dim::S5))
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Note)
                    .child("이력 없음. 첫 발화 뒤에 여기에 쌓입니다."),
            )
        })
        .children(entries.iter().enumerate().map(|(i, e)| {
            let (label, tone) = history_chip(e);
            let mark = match tone {
                ChipTone::Done => Mark::Fill(t.done),
                ChipTone::Danger => Mark::Fill(t.danger),
                ChipTone::Amber => Mark::Fill(t.amber),
                ChipTone::AmberHollow => Mark::Hollow(t.amber),
                ChipTone::Ink => Mark::Fill(t.ink),
            };
            let meta = history_meta(e);
            let tails = [
                ("STDOUT", e.stdout.as_str(), true),
                ("STDERR", e.stderr.as_str(), true),
            ]
            .into_iter()
            .chain(e.note.as_deref().map(|n| ("메모", n, false)))
            .filter(|(_, s, _)| !s.trim().is_empty())
            .map(|(lbl, s, is_en)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(if is_en {
                                HudType::EnMicro
                            } else {
                                HudType::Micro
                            })
                            .child(lbl),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tail-{i}-{lbl}")))
                            .max_h(px(88.))
                            .px(px(dim::S2))
                            .py(px(dim::S1))
                            .border_1()
                            .border_color(t.line_sub)
                            .rounded(px(dim::RADIUS))
                            .child(visible_mono(s.trim_end(), HudType::Code, &t))
                            .overflow_y_scrollbar(),
                    )
            });

            div()
                .py(px(dim::S3))
                .border_b_1()
                .border_color(t.line)
                .flex()
                .flex_col()
                .gap(px(dim::S2))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(dim::S3))
                        .gap_y(px(dim::S2))
                        .child(
                            div()
                                .text_color(t.ink)
                                .hud_type(HudType::Tick)
                                .child(model::local(e.at, now)),
                        )
                        .child(HudChip::new(label, mark).theme(t))
                        .when(!meta.is_empty(), |d| {
                            d.child(div().text_color(t.ink).hud_type(HudType::Ui).child(meta))
                        }),
                )
                .children(tails)
        }))
        .overflow_y_scrollbar();

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(t.ground)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(dim::S3))
                .px(px(dim::S4))
                .py(px(dim::S3))
                .border_b_2()
                .border_color(t.ink)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_baseline()
                        .gap(px(dim::S2))
                        .child(
                            div()
                                .text_color(t.ink)
                                .hud_type(HudType::Title)
                                .child("실행 이력"),
                        )
                        .child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::En)
                                .child(format!("HISTORY · {}", id.to_ascii_uppercase())),
                        )
                        .child(
                            div()
                                .text_color(t.ink)
                                .hud_type(HudType::Body)
                                .child(title.to_string()),
                        ),
                )
                .child(head_btn),
        )
        .child(list_body)
}

/// 키보드 핸들러가 행 위·아래 이동 및 탭·Esc를 처리할 때 쓰는 순수 인덱스 계산(단위 테스트).
pub fn step_selection(ids: &[String], current: Option<&str>, delta: isize) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    let idx = current
        .and_then(|c| ids.iter().position(|x| x == c))
        .unwrap_or(0) as isize;
    let next = (idx + delta).clamp(0, (ids.len() - 1) as isize) as usize;
    ids.get(next).cloned()
}

/// 키 이벤트 문자열로 목록 이동·Esc·Tab 판단에 쓰기 위한 키 분류.
pub fn key_nav(e: &KeyDownEvent) -> Option<NavKey> {
    if e.keystroke.modifiers.control || e.keystroke.modifiers.alt || e.keystroke.modifiers.platform
    {
        return None;
    }
    match e.keystroke.key.as_str() {
        "tab" => Some(if e.keystroke.modifiers.shift {
            NavKey::TabPrev
        } else {
            NavKey::TabNext
        }),
        "up" => Some(NavKey::Up),
        "down" => Some(NavKey::Down),
        "escape" => Some(NavKey::Escape),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    TabNext,
    TabPrev,
    Up,
    Down,
    Escape,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_selection_moves_and_clamps() {
        let ids: Vec<String> = ["t1", "t2", "t3"].into_iter().map(Into::into).collect();
        assert_eq!(step_selection(&ids, Some("t1"), 1).as_deref(), Some("t2"));
        assert_eq!(step_selection(&ids, Some("t1"), -1).as_deref(), Some("t1"));
        assert_eq!(step_selection(&ids, Some("t3"), 1).as_deref(), Some("t3"));
        assert_eq!(step_selection(&ids, Some("t3"), -1).as_deref(), Some("t2"));
        assert_eq!(step_selection(&ids, None, 1).as_deref(), Some("t2"));
        assert_eq!(step_selection(&[], Some("t1"), 1), None);
    }

    #[test]
    fn five_min_boundary_300_500_to_299_900_is_unified() {
        let mk_disp = |ms: u64| TimerDisplay {
            rem: Some(fmt_rem_ms(ms).0),
            rem_ms: Some(ms),
            unit: fmt_rem_ms(ms).2,
            secs_to_fire: Some(ms / 1000),
            hot: false,
            needs_1s: ms <= 300_000,
            next_hms: "12:00:00".into(),
            sub_line: String::new(),
            status_tab: 1,
            done: Done::No,
        };

        // 300_500ms: secs_to_fire=300 내림이어도 rem_ms > 300_000이므로 Minute 모드 유지 + 500ms 대기.
        let above = mk_disp(300_500);
        assert_eq!(desired_tick_mode(&above, false, false), TickMode::Minute);
        assert_eq!(
            next_wait(&above, false, false),
            Some(Duration::from_millis(500))
        );
        assert!(!crossed_five_min(Some(301_000), above.rem_ms));

        // 299_900ms: 5:00 이하로 전환 → 100ms 비움 발화 + Every1s(비선택) / Ms33(선택 상세).
        let below = mk_disp(299_900);
        assert!(crossed_five_min(above.rem_ms, below.rem_ms));
        assert_eq!(desired_tick_mode(&below, false, false), TickMode::Every1s);
        assert_eq!(desired_tick_mode(&below, false, true), TickMode::Ms33);
        assert_eq!(
            next_wait(&below, false, false),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            next_wait(&below, false, true),
            Some(Duration::from_millis(MS_TICK_MS))
        );
    }
}
