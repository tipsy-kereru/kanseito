//! N10b HUD 메인 창 Entity 뷰: 목록 행(`RowView`), 상세 HUD(`DetailView`), 완료 보드(`FinishedView`), 이력(`render_history`).
//! 상세 HUD와 각 목록 행을 별도 Entity로 분리해 초 단위 갱신이 목록 전체를 다시 그리지 않게 한다(Spec·GPUI, Motion 보드).

use crate::ui::hud::i18n as tr;
use crate::ui::press::Press;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, Context, Div, FocusHandle,
    HighlightStyle, Hsla, KeyDownEvent, ObjectFit, Render, Role, SharedString, Task,
    UnderlineStyle, Window, div, img, px, relative,
};
use gpui_component::scroll::ScrollableElement;
use jiff::Zoned;
use kanseito::gif::THEME_NAMES;
use kanseito::mode::Mode;
use kanseito::model::{MAX_RETRIES, PauseReason, Phase};
use kanseito::settings::Settings;
use kanseito::store::{CommandSpec, HistoryEntry, Timer};

use super::super::guide::{self, Target};
use super::super::model::{self, Done};
use super::super::runtime::Runtime;
use super::debug_notify;
use super::fonts::{HudText, HudType, mixed, mixed_highlighted};
use super::logic::{
    BLANK_5M_MS, CHEVRON_STEP_MS, ChipTone, HOT_FLASH_MS, MS_TICK_MS, RowVisualState, TimerDisplay,
    chevron_stage, chevron_ticks, crossed_five_min, deck_lit, finished_board_plan, finished_hhmm,
    finished_outcome_pill, finished_when, fmt_rem_ms, history_chip, history_meta, kind_en,
    meter_count, meter_lit, missed_elapsed_ko, notify_only_detail_summary, period_pair,
    period_secs, retries_left, row_meta_summary, row_slab_labels, row_visual_state, scale_ticks,
    sched_code, seg_h, timer_display, visible_with_hidden_ranges,
};
use super::parts::{
    HudButton, HudChip, HudMeter, HudTab, Mark, chamfer_panel, chamfer_single_frame,
    done_chevron_lamp, hazard, media_badge, rail, rem_seg, retry_stripes_inline, seg7, tab_head,
};
use super::theme::{HudTheme, dim, opacity};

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
    /// 알림 전용 타이머의 회차별 로컬 PIN 설정·보충.
    Pin(String),
    DismissMissed(String),
    RequestClearDone,
    CloseSubView,
}

pub type ActionFn = Rc<dyn Fn(MainAction, &mut Window, &mut App)>;
pub type HotFn = Rc<dyn Fn(String, bool, &mut App)>;

// ───── 공용 HUD 조각 ─────

/// 알람을 누가 만들었는지 알리는 표시. client 모드의 목록에만 붙인다.
pub fn origin_tag(server: bool, t: &HudTheme) -> Div {
    let tag = div()
        .flex_none()
        .px(px(5.))
        .hud_type(HudType::Micro)
        .whitespace_nowrap();
    if server {
        tag.bg(t.ink)
            .text_color(t.ground)
            .child(tr::origin_server())
    } else {
        tag.border_1()
            .border_color(t.ink_soft)
            .text_color(t.ink_soft)
            .child(tr::origin_mine())
    }
}

pub fn cwd_text(c: &CommandSpec, home: &Path) -> String {
    c.cwd
        .as_deref()
        .map(model::visible)
        .unwrap_or_else(|| tr::data_folder(home.display()))
}

/// 해당 상태의 사용자 커스텀 GIF 파일이 실제로 존재하는지 확인한다.
pub fn has_state_gif(have_gif: &[bool; 6], name: &str) -> bool {
    THEME_NAMES
        .iter()
        .position(|n| *n == name)
        .is_some_and(|i| have_gif[i])
}

/// N13: 사용자 커스텀 GIF가 실제로 존재할 때만 썸네일 프레임을 반환한다.
/// 미설정 상태에서는 절대 빈 `"GIF FIRED"` 와이어프레임 상자를 그리지 않는다.
pub fn attached_gif_thumb(
    theme_dir: &Path,
    have_gif: &[bool; 6],
    key: &str,
    name: &'static str,
    w: f32,
    h: f32,
    t: &HudTheme,
) -> Option<AnyElement> {
    if !has_state_gif(have_gif, name) {
        return None;
    }
    let iw = (w - dim::BW_THIN * 2.0).max(8.0);
    let ih = (h - dim::BW_THIN * 2.0).max(8.0);
    Some(
        div()
            .w(px(w))
            .h(px(h))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.ground)
            .border_1()
            .border_color(t.ink_soft)
            .rounded(px(dim::RADIUS))
            .overflow_hidden()
            .child(
                img(theme_dir.join(format!("{name}.gif")))
                    .w(px(iw))
                    .h(px(ih))
                    .object_fit(ObjectFit::Contain)
                    .id(SharedString::from(format!("gif-{key}-{name}"))),
            )
            .into_any_element(),
    )
}

/// N13 계기판 덱 행 상태 슬랩(`실행 ACTIVE`, `임박 HOT`, `재시도 RETRY`, `실패 FAILED`, `정지 PAUSED`,
/// `승인대기 AWAITING`, `변조의심 SUSPECT`, `완료 DONE`, `놓침 MISSED`).
fn render_state_slab(state: RowVisualState, t: &HudTheme) -> Div {
    let (ko, en) = row_slab_labels(state);
    let mut slab = div()
        .flex_none()
        .min_w(px(86.))
        .h(px(36.))
        .rounded(px(dim::RADIUS_SLAB))
        .overflow_hidden()
        .flex()
        .items_stretch();

    let (border_col, bg_col, text_ko, text_en, right_strip): (
        Hsla,
        Option<Hsla>,
        Hsla,
        Hsla,
        Option<AnyElement>,
    ) = match state {
        RowVisualState::Active | RowVisualState::Running => {
            (t.done, Some(t.done_off), t.done, t.done, None)
        }
        RowVisualState::Hot => (t.danger, Some(t.danger), t.ground, t.ground, None),
        RowVisualState::Retrying(_) => (
            t.ink,
            None,
            t.ink,
            t.ink_soft,
            Some(
                div()
                    .w(px(8.))
                    .h_full()
                    .flex_none()
                    .bg(t.done)
                    .into_any_element(),
            ),
        ),
        RowVisualState::Failed => (
            t.danger,
            None,
            t.danger,
            t.danger,
            Some(
                hazard(4.0, 8.0, t.danger)
                    .w(px(12.))
                    .h_full()
                    .flex_none()
                    .into_any_element(),
            ),
        ),
        RowVisualState::Paused => (t.ink_soft, None, t.ink_soft, t.ink_soft, None),
        RowVisualState::Awaiting => (t.amber, None, t.amber, t.amber, None),
        RowVisualState::Suspect => (
            t.amber,
            None,
            t.amber,
            t.amber,
            Some(
                div()
                    .w(px(4.))
                    .h_full()
                    .flex_none()
                    .bg(t.danger)
                    .into_any_element(),
            ),
        ),
        RowVisualState::Done => (t.done, Some(t.done), t.ground, t.ground, None),
        RowVisualState::Missed => (
            t.amber,
            None,
            t.amber,
            t.amber,
            Some(
                hazard(4.0, 8.0, t.danger)
                    .w(px(10.))
                    .h_full()
                    .flex_none()
                    .into_any_element(),
            ),
        ),
    };

    slab = slab.border_2().border_color(border_col);
    if let Some(bg) = bg_col {
        slab = slab.bg(bg);
    }
    slab.child(
        div()
            .flex_1()
            .px(px(6.))
            .py(px(2.))
            .flex()
            .flex_col()
            .justify_center()
            .child(
                div()
                    .text_color(text_ko)
                    .hud_type(HudType::Slab)
                    .whitespace_nowrap()
                    .child(ko),
            )
            .children(tr::secondary(|| {
                div()
                    .text_color(text_en)
                    .hud_type(HudType::EnMed)
                    .whitespace_nowrap()
                    .child(en)
            })),
    )
    .children(right_strip)
}

/// N13 수직 척추선 위 12×12 상태 램프.
fn render_row_lamp(state: RowVisualState, hot_blink_off: bool, t: &HudTheme) -> Div {
    let base = div().size(px(12.)).flex_none().bg(t.ground);
    match state {
        RowVisualState::Active | RowVisualState::Running => base.bg(t.ink),
        RowVisualState::Hot => {
            base.bg(t.danger)
                .opacity(if hot_blink_off { opacity::BLINK } else { 1.0 })
        }
        RowVisualState::Retrying(_) => base
            .border_2()
            .border_color(t.ink)
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(4.)).bg(t.done)),
        RowVisualState::Failed => base.border_2().border_color(t.danger),
        RowVisualState::Paused => base.border_2().border_color(t.ink_soft),
        RowVisualState::Awaiting => base.bg(t.amber),
        RowVisualState::Suspect | RowVisualState::Missed => base.border_2().border_color(t.amber),
        RowVisualState::Done => base.bg(t.done),
    }
}

/// 타이머 상태 칩(Spec `STATES`와 1:1).
#[allow(dead_code)]
pub fn status_chip(timer: &Timer, done: Done, t: &HudTheme) -> HudChip {
    let (label, mark): (String, Mark) = match done {
        Done::Completed => (tr::done().into(), Mark::Fill(t.done)),
        Done::Missed => (tr::done_missed().into(), Mark::Hollow(t.amber)),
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
        mixed(vis, ty)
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
        mixed_highlighted(
            vis.into(),
            ty,
            ranges.into_iter().map(|r| (r, hi)).collect(),
        )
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
                        .child(mixed(
                            format!("cwd: {}", cwd_text(c, store_dir)),
                            HudType::CodeSm,
                        )),
                )
                .child(div().text_color(t.ink_soft).hud_type(HudType::Micro).child(
                    tr::timeout_desc(model::fmt_secs(c.timeout_secs.into()).unwrap_or_default()),
                ))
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
        .aria_label(tr::reuse_aria())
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
                        .child(tr::reuse_warning()),
                )
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(tr::security()),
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
            HudButton::new(format!("btn-approve-{id}"), tr::review(), "REVIEW").go(),
            &focuses[0],
            format!("approve-{id}"),
            MainAction::Approve(id.to_string()),
        ));
    } else if timer.command.is_none()
        && done == Done::No
        && kanseito::local_pin::eligible(&timer.schedule, false)
    {
        // 승인 버튼은 명령 타이머 전용이라 같은 포커스 칸을 쓴다.
        out.push(mk(
            HudButton::new(format!("btn-pin-{id}"), tr::pin_menu(), "PIN"),
            &focuses[0],
            format!("pin-{id}"),
            MainAction::Pin(id.to_string()),
        ));
    }
    out.push(mk(
        HudButton::new(format!("btn-edit-{id}"), tr::edit_menu(), "EDIT"),
        &focuses[1],
        format!("edit-{id}"),
        MainAction::Edit(id.to_string()),
    ));
    out.push(mk(
        HudButton::new(format!("btn-history-{id}"), tr::history(), "HISTORY"),
        &focuses[2],
        format!("history-{id}"),
        MainAction::ToggleHistory(id.to_string()),
    ));
    if timer.state.phase != Phase::Pending && done == Done::No {
        let paused = matches!(timer.state.phase, Phase::Paused(_));
        let btn = if paused {
            HudButton::new(format!("btn-pause-{id}"), tr::resume(), "RESUME").go()
        } else {
            HudButton::new(format!("btn-pause-{id}"), tr::pause(), "PAUSE")
        };
        let btn = mk(
            btn,
            &focuses[3],
            format!("pause-{id}"),
            MainAction::PauseOrResume(id.to_string()),
        );
        out.push(guide::mark(Target::Pause, btn));
    }
    out.push(mk(
        HudButton::new(format!("btn-rm-{id}"), tr::delete_menu(), "DELETE").danger(),
        &focuses[4],
        format!("rm-{id}"),
        MainAction::Delete(id.to_string()),
    ));
    if done != Done::No && reuse_finished {
        out.push(mk(
            HudButton::new(format!("btn-reuse-{id}"), tr::reuse_button(), "REUSE").go(),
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
        let hot_lamp = self.display.hot && self.display.done == Done::No;
        let compact_head = self.compact
            && self.selected
            && self.display.done == Done::No
            && matches!(self.timer.state.phase, Phase::Active | Phase::Running);
        self.live && !cx.reduce_motion() && (hot_lamp || compact_head)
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
        let now = Zoned::now();
        let state = row_visual_state(&self.timer, &self.display, &now);
        let hot = state == RowVisualState::Hot;
        let t = HudTheme::pick(hot);
        let focused = self.focus.is_focused(window);
        let id = self.id.clone();
        let on_sel = self.on_action.clone();
        let show_compact_ms = self.wants_compact_ms(cx);
        let has_media = has_state_gif(&self.have_gif, model::gif_name(&self.timer));
        let _ = &self.theme_dir;

        // 상태별 강조 색(슬롯 번호 · 7세그 숫자)
        let accent_col = match state {
            RowVisualState::Hot | RowVisualState::Failed => t.danger,
            RowVisualState::Awaiting | RowVisualState::Suspect | RowVisualState::Missed => t.amber,
            RowVisualState::Paused => t.ink_soft,
            RowVisualState::Done => t.done,
            RowVisualState::Active | RowVisualState::Running | RowVisualState::Retrying(_) => t.ink,
        };

        // 12필 소형 진행 미터(완료 전칸 민트, 임박 빨강, 정지 반투명, 재시도 소형 민트 칸 병행)
        const DECK_PILLS: usize = 12;
        let period = period_secs(&self.timer, &now);
        // 정지 상태는 마지막 진행 위치를 반투명으로 보인다. 남은 시간을 모르면 상세처럼 비운다(가짜 진행 없음).
        let lit_pills = deck_lit(state, DECK_PILLS, self.display.secs_to_fire, period);

        let deck_meter = HudMeter::new(DECK_PILLS, lit_pills)
            .height(14.0)
            .hot(hot)
            .done_all(state == RowVisualState::Done)
            .dimmed(state == RowVisualState::Paused)
            .theme(t);

        let retry_inline = retries_left(self.timer.state.phase)
            .map(|left| retry_stripes_inline(left, MAX_RETRIES as usize, &t));

        // 7세그 카운트다운 / 완료·놓침 시각 표기(5:00 경계 100ms 비움 존중)
        let (seg_val, unit_str): (String, &'static str) = match state {
            RowVisualState::Done => (finished_hhmm(&self.timer, &now), tr::done()),
            RowVisualState::Missed => (finished_hhmm(&self.timer, &now), tr::missed()),
            _ => (
                self.display
                    .rem
                    .clone()
                    .unwrap_or_else(|| "--:--".to_string()),
                self.display.unit,
            ),
        };
        let rem_readout = div()
            .ml_auto()
            .flex_none()
            .flex()
            .items_end()
            .gap(px(4.))
            .min_h(px(20.))
            .when(!self.blank_5m, |d| {
                d.child(seg7(&seg_val, 18.0, accent_col))
                    .when(!unit_str.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::Micro)
                                .whitespace_nowrap()
                                .child(unit_str),
                        )
                    })
            });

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
                                                .child(tr::remain()),
                                        )
                                        .children(tr::secondary(|| {
                                            div()
                                                .text_color(t.ink_soft)
                                                .hud_type(HudType::EnMicro)
                                                .child("REMAIN")
                                        })),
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

        // 행 테두리·선택·포커스(기본/hover 1px ink_soft/active .08/focus 2px done/sel 2px ink·hot danger).
        let outline_color = if focused {
            Some(t.done)
        } else if self.selected {
            Some(if hot { t.danger } else { t.ink })
        } else {
            None
        };
        let press = t.press;
        let hover_line = t.ink_soft;
        let meta = row_meta_summary(&self.timer, state, has_media, &now);
        let client = cx.global::<Runtime>().active() == Mode::Client;

        div()
            .id(SharedString::from(format!("row-el-{}", self.id)))
            .role(Role::ListItem)
            .accessibility_id(SharedString::from(format!("row-{}", self.id)))
            .aria_label(if client {
                format!("{} · {}", tr::origin_mine(), self.timer.title)
            } else {
                self.timer.title.clone()
            })
            .track_focus(&self.focus)
            .tab_stop(self.selected)
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(dim::S2))
            .py(px(10.))
            .pl(px(dim::S2))
            .pr(px(10.))
            .border_b_1()
            .border_color(if self.selected { t.ground } else { t.line })
            .when(self.selected, |d| d.bg(t.ink.opacity(0.10)))
            .cursor_pointer()
            .hover(move |s| s.border_color(hover_line))
            .active(move |s| s.bg(press))
            .on_press(false, move |_, w, cx| {
                on_sel(MainAction::Select(id.clone()), w, cx)
            })
            // 연속 수직 척추선(left 13px, 2px, ink .55)
            .child(
                div()
                    .absolute()
                    .left(px(13.))
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(t.ink_base)
                    .opacity(opacity::SPINE),
            )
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
            // 1단 + 2단: 좌측 레일(램프 + SLOT T#) + 우측 계기판(제목/슬랩 + 메타/미터/7세그)
            .child(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(px(dim::S2))
                    // 램프(척추선 중앙 x=14에 정렬: pl=8이므로 좌측 0..12px → 중심 14px)
                    .child(div().flex_none().pt(px(6.)).child(render_row_lamp(
                        state,
                        hot && self.head_off,
                        &t,
                    )))
                    // 슬롯 ID 스택 (SLOT / T1..T99 줄바꿈 금지)
                    .child(
                        div()
                            .w(px(46.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .whitespace_nowrap()
                                    .child("SLOT"),
                            )
                            .child(
                                div()
                                    .text_color(accent_col)
                                    .hud_type(HudType::Slot)
                                    .whitespace_nowrap()
                                    .child(self.id.to_ascii_uppercase()),
                            ),
                    )
                    // 본문 계기판 2단
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            // Tier 1: 제목 (+ 첨부 시만 [||| GIF]) + 우측 상태 슬랩
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_start()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .pt(px(2.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(t.ink)
                                                    .hud_type(HudType::Sub)
                                                    .child(mixed(
                                                        self.timer.title.clone(),
                                                        HudType::Sub,
                                                    )),
                                            )
                                            .when(has_media, |d| d.child(media_badge(&t))),
                                    )
                                    .child(render_state_slab(state, &t)),
                            )
                            // Tier 2a: 메타 라인
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(client, |d| d.child(origin_tag(false, &t)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::Micro)
                                            .child(meta),
                                    ),
                            )
                            // Tier 2b: 12필 미터 (+ 재시도 여유 칸) + 7세그 카운트다운
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(deck_meter)
                                    .children(retry_inline)
                                    .child(rem_readout),
                            ),
                    ),
            )
            // Tier 3: 결정 14 명령 전문 블록(명령 타이머 전용, 척추선 오른쪽 들여쓰기)
            .children(self.timer.command.as_ref().map(|c| {
                div().relative().pl(px(16.)).child(row_command_block(
                    &self.id,
                    &self.timer,
                    c,
                    &self.store_dir,
                    &now,
                    &t,
                ))
            }))
            .children(folded)
    }
}

// ───── 상세 HUD Entity (UC-01, UC-08b, UC-14, UC-15) ─────

pub struct DetailView {
    timer: Option<(String, Timer)>,
    store_dir: PathBuf,
    settings: Settings,
    have_gif: [bool; 6],
    live: bool,
    reuse_finished: bool,
    detail_width: f32,
    display: Option<TimerDisplay>,
    last_rem_ms: Option<u64>,
    last_meter: Option<DetailMeter>,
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

// 감속 모드에서는 칸 수가 그대로여도 경과율이 바뀌면 다시 그린다.
#[derive(Clone, Copy, PartialEq, Eq)]
struct DetailMeter {
    n: usize,
    lit: usize,
    period: u64,
    progress: Option<u64>,
}

fn detail_meter(detail_width: f32, timer: &Timer, disp: &TimerDisplay, now: &Zoned) -> DetailMeter {
    let n = meter_count((detail_width - 342.0).max(160.0)).max(20);
    let period = period_secs(timer, now);
    let lit = match disp.secs_to_fire {
        Some(s) => meter_lit(n, s, period),
        None if timer.state.phase == Phase::Running => n,
        None if disp.done != Done::No => n,
        None => 0,
    };
    let progress = disp
        .secs_to_fire
        .and(disp.rem_ms)
        .map(|ms| elapsed_percent(ms, period));
    DetailMeter {
        n,
        lit,
        period,
        progress,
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
            settings: Settings::default(),
            have_gif: [false; 6],
            live,
            reuse_finished,
            detail_width: 664.0,
            display: None,
            last_rem_ms: None,
            last_meter: None,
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

    pub fn set_notify_context(
        &mut self,
        settings: Settings,
        have_gif: [bool; 6],
        cx: &mut Context<Self>,
    ) {
        if self.settings != settings || self.have_gif != have_gif {
            self.settings = settings;
            self.have_gif = have_gif;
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
                self.last_meter = None;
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
                self.last_meter = None;
            }
            return;
        }
        let now = Zoned::now();
        let disp = timer_display(&id, &timer, &now);
        let meter = detail_meter(self.detail_width, &timer, &disp, &now);
        let timer_same = same_id && self.timer.as_ref().is_some_and(|(_, t)| *t == timer);
        if timer_same
            && self.display.as_ref().is_some_and(|d| d.visually_eq(&disp))
            && self.last_meter == Some(meter)
        {
            self.last_rem_ms = disp.rem_ms;
            return;
        }
        let was_hot = self.hot;
        let crossed_5m = same_id && self.live && crossed_five_min(self.last_rem_ms, disp.rem_ms);
        self.timer = Some((id.clone(), timer));
        self.last_rem_ms = disp.rem_ms;
        self.last_meter = Some(meter);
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
            let meter = detail_meter(self.detail_width, &timer, &disp, &now);
            self.last_rem_ms = disp.rem_ms;
            self.last_meter = Some(meter);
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
                    let next_meter = detail_meter(d.detail_width, &timer, &next_disp, &now);
                    let crossed = crossed_five_min(d.last_rem_ms, next_disp.rem_ms);
                    let was_hot = d.hot;
                    let ms_changed = next_disp.wants_ms(cx.reduce_motion())
                        && d.display.as_ref().and_then(|cur| cur.rem_ms) != next_disp.rem_ms;
                    let vis_changed = !d
                        .display
                        .as_ref()
                        .is_some_and(|cur| cur.visually_eq(&next_disp))
                        || d.last_meter != Some(next_meter)
                        || ms_changed;
                    d.last_rem_ms = next_disp.rem_ms;
                    d.last_meter = Some(next_meter);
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

// 기울어진 띠 한 주기의 가로 길이는 24√2 px이다.
fn hazard_offset(ms: u64) -> f32 {
    (ms % 1600) as f32 / 1600. * 24. * std::f32::consts::SQRT_2
}

// 초 단위 막대의 최소 한 칸과 무관하게 발화 전에는 100%를 표시하지 않는다.
fn elapsed_percent(rem_ms: u64, period_secs: u64) -> u64 {
    let total = (u128::from(period_secs) * 1000).max(1);
    (100 * total.saturating_sub(u128::from(rem_ms)) / total) as u64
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
        let DetailMeter {
            n,
            lit,
            period,
            progress,
        } = detail_meter(self.detail_width, timer, &disp, &now);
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
                    .child(mixed(cwd_text(c, &self.store_dir), HudType::Code))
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
                                .children(tr::secondary(|| {
                                    div()
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::EnMicro)
                                        .child(en)
                                })),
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
                                    .child(tr::command()),
                            )
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("COMMAND")
                            })),
                    )
                    .child(div().flex_1().min_w_0().child(cmd_body));
                let timeout_str = tr::timeout_value(
                    model::fmt_secs(c.timeout_secs.into()).unwrap_or_default(),
                    c.timeout_secs,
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
                    .child(row(tr::cwd(), "CWD", cwd_body))
                    .child(row(tr::limit(), "TIMEOUT", limit_val))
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
                                .child(tr::notify()),
                        )
                        .children(tr::secondary(|| {
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::EnMicro)
                                .child("NOTIFY")
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Ui)
                        .child(if timer.pin_held() {
                            format!("{} · {}", tr::pin_refill(), tr::pin_end_body())
                        } else {
                            notify_only_detail_summary(
                                timer.schedule.kind(),
                                &timer.notify,
                                &self.settings,
                                has_state_gif(&self.have_gif, "fired"),
                            )
                        }),
                ),
        };

        let status_tabs = [
            (tr::pending(), "PENDING"),
            (tr::active(), "ACTIVE"),
            (tr::paused(), "PAUSED"),
            (tr::done(), "DONE"),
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

        // 임박 경고 띠는 이미 표시 중인 밀리초로만 이동한다. 별도 틱은 만들지 않는다.
        let bg_band = if vis_hot {
            let dx = if show_ms && self.live {
                hazard_offset(disp.rem_ms.unwrap_or_default())
            } else {
                0.
            };
            div().size_full().overflow_hidden().relative().child(
                hazard(12., 24., t.danger)
                    .absolute()
                    .left(px(-dx))
                    .right(px(-34.))
                    .top_0()
                    .bottom_0(),
            )
        } else {
            rail(&t).relative().child(
                hazard(4., 10., t.ground.opacity(0.45))
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
        };

        let mut meter = div().relative().overflow_hidden().child(
            HudMeter::new(n, lit)
                .height(76.)
                .hot(vis_hot)
                .head_off(self.head_off)
                .theme(t),
        );
        if self.live && !reduce && progress.is_some() {
            // 선택이 바뀔 때 한 번만 훑고, 진행률과 잔여 숫자는 첫 프레임부터 그대로 보인다.
            meter = meter.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(t.amber)
                    .with_animation(
                        SharedString::from(format!("acquire-{id}")),
                        Animation::new(Duration::from_millis(420)).with_max_fps(30.),
                        |d, phase| d.left(relative(phase)).opacity(1. - phase * phase),
                    ),
            );
        }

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
                            .child(if vis_hot { tr::hot() } else { tr::progress() }),
                    ),
            )
            .when_some(progress, |d, pct| d.child(
                div().absolute().right_0().top_0().h(px(32.)).px(px(14.))
                    .flex().items_center().gap(px(dim::S2)).bg(t.ground)
                    .child(div().hud_type(HudType::EnMed).text_color(t.ink_soft).child("ELAPSED"))
                    .child(div().hud_type(HudType::Brand).text_color(t.ink).child(format!("{pct:02}%")))
            ))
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
                                                            .child(meter)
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
                                                                                    .hud_type(if tr::lang()==tr::UiLang::Ko {HudType::Hero} else {HudType::Title}).child(tr::remain()),
                                                                            )
                                                                            .children(tr::secondary(||div()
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
                                                                                    ))),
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
                                                                                        HudType::Section,
                                                                                    )
                                                                                    .line_clamp(2)
                                                                                    .text_ellipsis()
                                                                                    .child(mixed(timer.title.clone(), HudType::Section)),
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
                                                                            .children(tr::secondary(||div()
                                                                                    .flex_1()
                                                                                    .pt(px(5.))
                                                                                    .text_color(
                                                                                        t.ink_soft,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::EnMicro,
                                                                                    )
                                                                                    .child(p_en)))
                                                                            .when(tr::lang()!=tr::UiLang::En || matches!(timer.schedule,kanseito::schedule::Schedule::Alarm{..}), |d|d.child(seg7(&p_val,24.0,t.ink))),
                                                                    )
                                                                    .children(timer.command.is_some().then(||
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
                                                                                    .child(tr::tries()),
                                                                            )
                                                                            .children(tr::secondary(||div()
                                                                                    .flex_1()
                                                                                    .pt(px(5.))
                                                                                    .text_color(
                                                                                        t.ink_soft,
                                                                                    )
                                                                                    .hud_type(
                                                                                        HudType::EnMicro,
                                                                                    )
                                                                                    .child("RETRY")))
                                                                            .child(seg7(
                                                                                &timer
                                                                                    .state
                                                                                    .failures
                                                                                    .to_string(),
                                                                                24.0,
                                                                                t.ink,
                                                                            ))
                                                                    )),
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
                                                                            .child(tr::next_fire()),
                                                                    )
                                                                    .children(tr::secondary(||div()
                                                                            .text_color(t.ink_soft)
                                                                            .hud_type(
                                                                                HudType::EnMicro,
                                                                            )
                                                                            .child("NEXT FIRE"))),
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

// ───── 완료 보드 Entity (N13 요구 2: UC-12 / UC-12b) ─────

pub struct FinishedView {
    completed: Vec<(String, Timer)>,
    missed: Vec<(String, Timer)>,
    have_gif: [bool; 6],
    selected: String,
    compact: bool,
    reuse_finished: bool,
    live: bool,
    chev_tick: u64,
    chev_task: Option<Task<()>>,
    back_focus: FocusHandle,
    clear_done_focus: FocusHandle,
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
            have_gif: [false; 6],
            selected: String::new(),
            compact: false,
            reuse_finished,
            live,
            chev_tick: 0,
            chev_task: None,
            back_focus: cx.focus_handle().tab_stop(true),
            clear_done_focus: cx.focus_handle().tab_stop(true),
            btn_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            on_action,
        }
    }

    pub fn back_focus(&self) -> &FocusHandle {
        &self.back_focus
    }

    pub fn total_rows(&self) -> usize {
        self.completed.len()
    }

    /// 완료 보드 진입 시 호출: `DONE` 부착형 3단 쉐브론 램프를 1회만 아래→위로 점등한다(Motion 보드).
    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        completed: Vec<(String, Timer)>,
        missed: Vec<(String, Timer)>,
        have_gif: [bool; 6],
        selected: String,
        compact: bool,
        reuse_finished: bool,
        replay: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = self.completed != completed
            || self.missed != missed
            || self.have_gif != have_gif
            || self.selected != selected
            || self.compact != compact
            || self.reuse_finished != reuse_finished;
        self.completed = completed;
        self.missed = missed;
        self.have_gif = have_gif;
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
        self.missed
            .first()
            .map(|(id, t)| (id.as_str(), t, Done::Missed))
            .or_else(|| {
                self.completed
                    .first()
                    .map(|(id, t)| (id.as_str(), t, Done::Completed))
            })
    }
}

/// 이중 테두리 요약 칩(`놓침 N MISSED` / `놓침 0 ALL CLEAR` / `완료 M DONE`).
fn double_summary_chip(
    ko: String,
    en: &'static str,
    border_col: Hsla,
    text_col: Hsla,
    t: &HudTheme,
) -> Div {
    div()
        .flex_none()
        .border_2()
        .border_color(border_col)
        .rounded(px(dim::RADIUS))
        .p(px(2.))
        .child(
            div()
                .border_1()
                .border_color(border_col)
                .px(px(8.))
                .py(px(3.))
                .flex()
                .items_baseline()
                .gap(px(5.))
                .child(
                    div()
                        .text_color(text_col)
                        .hud_type(HudType::Caption)
                        .whitespace_nowrap()
                        .child(ko),
                )
                .children(tr::secondary(|| {
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::EnMed)
                        .whitespace_nowrap()
                        .child(en)
                })),
        )
}

impl Render for FinishedView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let now = Zoned::now();
        let tick = self.chev_tick;
        let done_n = self.completed.len();
        let miss_n = self.missed.len();
        let sel_info = self
            .selected_timer()
            .map(|(id, tm, d)| (id.to_string(), tm.clone(), d));
        let sel_has_cmd = sel_info
            .as_ref()
            .is_some_and(|(_, tm, _)| tm.command.is_some());
        let plan = finished_board_plan(miss_n, done_n, self.reuse_finished, sel_has_cmd);

        // 하단 동작 버튼: `다시 시작 REUSE`(단일 민트 바 규칙 준수) · `이력` · `편집` · `삭제`
        let foot_btns: Vec<AnyElement> = sel_info
            .as_ref()
            .map(|(id, _tm, _d)| {
                let mut out = Vec::new();
                let mk = |btn: HudButton, fh: &FocusHandle, aid: String, act: MainAction| {
                    let cb = self.on_action.clone();
                    let b = if self.compact { btn.small() } else { btn };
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
                if plan.show_footer_reuse {
                    let mut btn =
                        HudButton::new(format!("fin-reuse-{id}"), tr::reuse_button(), "REUSE");
                    if plan.footer_reuse_primary {
                        btn = btn.go();
                    }
                    out.push(mk(
                        btn,
                        &self.btn_focus[5],
                        format!("reuse-{id}"),
                        MainAction::Reuse(id.clone()),
                    ));
                }
                out.push(mk(
                    HudButton::new(format!("fin-history-{id}"), tr::history(), "HISTORY"),
                    &self.btn_focus[2],
                    format!("history-{id}"),
                    MainAction::ToggleHistory(id.clone()),
                ));
                out.push(mk(
                    HudButton::new(format!("fin-edit-{id}"), tr::edit(), "EDIT"),
                    &self.btn_focus[1],
                    format!("edit-{id}"),
                    MainAction::Edit(id.clone()),
                ));
                out.push(mk(
                    HudButton::new(format!("fin-rm-{id}"), tr::delete(), "DELETE").danger(),
                    &self.btn_focus[4],
                    format!("rm-{id}"),
                    MainAction::Delete(id.clone()),
                ));
                out
            })
            .unwrap_or_default();

        // 놓침 트리아지 카드(missed > 0일 때 최상단 배치, 12px 모따기 #f6bb2c 카드)
        let missed_cards: Vec<AnyElement> = self
            .missed
            .iter()
            .map(|(id, tm)| {
                let is_sel = id == &self.selected;
                let id_sel = id.clone();
                let id_rerun = id.clone();
                let id_dismiss = id.clone();
                let cb_sel = self.on_action.clone();
                let cb_rerun = self.on_action.clone();
                let cb_dismiss = self.on_action.clone();
                let sched_hhmm = finished_hhmm(tm, &now);
                let elapsed = missed_elapsed_ko(tm, &now);
                let reason = if tm.command.is_some() {
                    tr::approval_late()
                } else {
                    tr::app_closed()
                };

                div()
                    .id(SharedString::from(format!("missed-card-{id}")))
                    .role(Role::Group)
                    .accessibility_id(SharedString::from(format!("missed-card-{id}")))
                    .aria_label(tr::missed_aria(&tm.title))
                    .relative()
                    .w_full()
                    .bg(t.ground)
                    .cursor_pointer()
                    .on_press(false, move |_, w, cx| {
                        cb_sel(MainAction::Select(id_sel.clone()), w, cx)
                    })
                    .child(
                        chamfer_single_frame(12.0, if is_sel { 3.0 } else { 2.0 }, t.amber)
                            .absolute()
                            .inset_0()
                            .size_full(),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .pl(px(14.))
                            .pr(px(12.))
                            .py(px(10.))
                            .flex()
                            .items_stretch()
                            .gap(px(10.))
                            .child(hazard(6.0, 12.0, t.amber).w(px(12.)).flex_none())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    // 1행: 슬롯 ID + 제목 + MISSED 스탬프 + 다시 실행/확인 버튼
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_baseline()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .whitespace_nowrap()
                                                            .text_color(t.amber)
                                                            .hud_type(HudType::Slot)
                                                            .child(id.to_ascii_uppercase()),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_color(t.ink)
                                                            .hud_type(HudType::Sub)
                                                            .child(mixed(
                                                                tm.title.clone(),
                                                                HudType::Sub,
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    // 빨강 박스 MISSED 스탬프
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .px(px(8.))
                                                            .py(px(2.))
                                                            .border_2()
                                                            .border_color(t.danger)
                                                            .rounded(px(dim::RADIUS))
                                                            .text_color(t.danger)
                                                            .hud_type(HudType::Stamp)
                                                            .child("MISSED"),
                                                    )
                                                    // 1클릭 다시 실행 RERUN(주 민트 바, reuse_finished == false면 숨김)
                                                    .when(plan.show_missed_rerun, |d| {
                                                        d.child(
                                                            HudButton::new(
                                                                format!("missed-rerun-{id}"),
                                                                tr::rerun(),
                                                                "RERUN",
                                                            )
                                                            .small()
                                                            .go()
                                                            .theme(t)
                                                            .accessibility_id(format!(
                                                                "missed-rerun-{id}"
                                                            ))
                                                            .on_click(move |_, w, cx| {
                                                                cx.stop_propagation();
                                                                cb_rerun(
                                                                    MainAction::Reuse(
                                                                        id_rerun.clone(),
                                                                    ),
                                                                    w,
                                                                    cx,
                                                                );
                                                            }),
                                                        )
                                                    })
                                                    // 확인 DISMISS
                                                    .child(
                                                        HudButton::new(
                                                            format!("missed-dismiss-{id}"),
                                                            tr::dismiss(),
                                                            "DISMISS",
                                                        )
                                                        .small()
                                                        .theme(t)
                                                        .accessibility_id(format!(
                                                            "missed-dismiss-{id}"
                                                        ))
                                                        .on_click(move |_, w, cx| {
                                                            cx.stop_propagation();
                                                            cb_dismiss(
                                                                MainAction::DismissMissed(
                                                                    id_dismiss.clone(),
                                                                ),
                                                                w,
                                                                cx,
                                                            );
                                                        }),
                                                    ),
                                            ),
                                    )
                                    // 2행: 전체 폭 트리아지 텔레메트리(예약 시각·원인·상대 경과 시간, 말줄임 절단 없음)
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .justify_between()
                                            .gap_x(px(10.))
                                            .gap_y(px(2.))
                                            .child(
                                                div()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::Micro)
                                                    .child(tr::scheduled(sched_hhmm, reason)),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .text_color(t.amber)
                                                    .hud_type(HudType::Micro)
                                                    .child(elapsed),
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        // 완료 DONE 로그 행(부착형 3단 민트 쉐브론 램프 + 척추선, 떠 있는 날개 바 전면 제거)
        let done_rows: Vec<AnyElement> = self
            .completed
            .iter()
            .enumerate()
            .map(|(i, (id, tm))| {
                let order = done_n.saturating_sub(1 + i);
                let stage = chevron_stage(order, tick, 3);
                let sel = id == &self.selected;
                let id2 = id.clone();
                let cb = self.on_action.clone();
                let has_media = has_state_gif(&self.have_gif, model::gif_name(tm));
                let hhmm = finished_hhmm(tm, &now);
                let (out_ko, out_en) = finished_outcome_pill(tm);
                let pill_col = if matches!(
                    tm.state.last,
                    Some(kanseito::model::Outcome::Notified | kanseito::model::Outcome::Success)
                ) || (tm.state.last.is_none() && tm.command.is_none())
                {
                    t.done
                } else {
                    t.danger
                };

                div()
                    .id(SharedString::from(format!("fin-w-{id}")))
                    .role(Role::Button)
                    .accessibility_id(SharedString::from(format!("fin-w-{id}")))
                    .aria_label(tm.title.clone())
                    .relative()
                    .w_full()
                    .min_w_0()
                    .h(px(44.))
                    .pl(px(14.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .border_2()
                    .border_color(if sel { t.ink } else { Hsla { a: 0.0, ..t.ink } })
                    .rounded(px(dim::RADIUS))
                    .hover(move |s| s.border_color(t.ink_soft))
                    .on_press(false, move |_, w, cx| {
                        cb(MainAction::Select(id2.clone()), w, cx)
                    })
                    // 연속 수직 척추선(행 높이 범위 안에만 깔끔하게 정렬)
                    .child(
                        div()
                            .absolute()
                            .left(px(5.))
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(t.ink)
                            .opacity(opacity::SPINE),
                    )
                    .child(done_chevron_lamp(stage, &t))
                    .child(
                        div()
                            .w(px(42.))
                            .flex_none()
                            .text_color(t.ink)
                            .hud_type(HudType::Sub)
                            .whitespace_nowrap()
                            .child(id.to_ascii_uppercase()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Ui)
                                    .child(mixed(tm.title.clone(), HudType::Ui)),
                            )
                            .when(has_media, |d| d.child(media_badge(&t))),
                    )
                    .when(!self.compact, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::Micro)
                                .whitespace_nowrap()
                                .child(finished_when(&tm.schedule)),
                        )
                    })
                    .child(seg7(&hhmm, 16.0, t.done))
                    .child(
                        div()
                            .flex_none()
                            .h(px(24.))
                            .px(px(7.))
                            .border_1()
                            .border_color(pill_col)
                            .rounded(px(dim::RADIUS))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(!self.compact && tr::lang() != tr::UiLang::En, |d| {
                                d.child(
                                    div()
                                        .text_color(pill_col)
                                        .hud_type(HudType::Micro)
                                        .whitespace_nowrap()
                                        .child(out_ko),
                                )
                            })
                            .child(
                                div()
                                    .text_color(pill_col)
                                    .hud_type(HudType::EnMed)
                                    .whitespace_nowrap()
                                    .child(out_en),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        let sel_label = sel_info
            .as_ref()
            .map(|(id, tm, d)| {
                let hhmm = finished_hhmm(tm, &now);
                let tail = if *d == Done::Missed {
                    tr::missed()
                } else {
                    tr::done()
                };
                format!(
                    "{} {} · {} {}",
                    id.to_ascii_uppercase(),
                    tm.title,
                    hhmm,
                    tail
                )
            })
            .unwrap_or_else(|| tr::board_hint().into());

        let back_cb = self.on_action.clone();
        let clear_cb = self.on_action.clone();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.ground)
            .border_2()
            .border_color(t.ink_soft)
            .rounded(px(dim::RADIUS))
            // 상단 헤더 + 이중 테두리 요약 칩
            .child(
                div()
                    .flex_none()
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
                            .items_center()
                            .gap(px(dim::S2))
                            .when(self.compact, |d| {
                                d.child(
                                    HudButton::new("fin-back", tr::back(), "BACK")
                                        .small()
                                        .theme(t)
                                        .track_focus(&self.back_focus)
                                        .tab_stop(true)
                                        .accessibility_id("finished-back")
                                        .on_click(move |_, w, cx| {
                                            back_cb(MainAction::CloseSubView, w, cx)
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(dim::S2))
                                    .child(
                                        div()
                                            .text_color(t.ink)
                                            .hud_type(HudType::Title)
                                            .child(tr::finished()),
                                    )
                                    .children(tr::secondary(|| {
                                        div()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::En)
                                            .child("FINISHED · ONE-SHOT")
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(dim::S2))
                            .child(if plan.show_missed_triage {
                                double_summary_chip(
                                    tr::missed_count(miss_n),
                                    "MISSED",
                                    t.amber,
                                    t.amber,
                                    &t,
                                )
                            } else {
                                double_summary_chip(
                                    tr::clear_chip().into(),
                                    "ALL CLEAR",
                                    t.done,
                                    t.done,
                                    &t,
                                )
                            })
                            .child(double_summary_chip(
                                tr::done_count(done_n),
                                "DONE",
                                t.done,
                                t.done,
                                &t,
                            )),
                    ),
            )
            // 본문: missed > 0이면 상단 MISSED 트리아지 카드 스택, missed == 0이면 1줄 ALL CLEAR 접힘 + 전체 높이 DONE 로그
            .child(
                div()
                    .id("finished-board-body")
                    .flex_1()
                    .min_h_0()
                    .bg(t.board)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .p(px(dim::S4))
                            .pr(px(20.))
                            .flex()
                            .flex_col()
                            .gap(px(dim::S3))
                            .when(plan.show_missed_triage, |d| {
                                d.child(
                                    div()
                                        .id("missed-triage-stack")
                                        .w_full()
                                        .max_h(px(176.))
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .flex_col()
                                                .gap(px(dim::S2))
                                                .children(missed_cards),
                                        )
                                        .overflow_y_scrollbar(),
                                )
                            })
                            .when(plan.show_all_clear_banner, |d| {
                                d.child(
                                    div()
                                        .id("missed-all-clear")
                                        .role(Role::Status)
                                        .accessibility_id("missed-all-clear")
                                        .aria_label(tr::clear_aria())
                                        .w_full()
                                        .h(px(28.))
                                        .px(px(10.))
                                        .border_1()
                                        .border_color(t.done)
                                        .rounded(px(dim::RADIUS))
                                        .flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .text_color(t.done)
                                                .hud_type(HudType::Caption)
                                                .whitespace_nowrap()
                                                .child(tr::clear_wide()),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_color(t.ink_soft)
                                                .hud_type(HudType::Micro)
                                                .child(tr::no_missed()),
                                        ),
                                )
                            })
                            // DONE 섹션 머리 + 완료 비우기 CLEAR DONE
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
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
                                                    .child(tr::done()),
                                            )
                                            .child(
                                                div()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::EnMicro)
                                                    .child(mixed(tr::newest(), HudType::EnMicro)),
                                            ),
                                    )
                                    .when(plan.show_clear_done, |d| {
                                        d.child(
                                            HudButton::new(
                                                "fin-clear-done",
                                                tr::clear_done(),
                                                "CLEAR DONE",
                                            )
                                            .small()
                                            .theme(t)
                                            .track_focus(&self.clear_done_focus)
                                            .tab_stop(true)
                                            .accessibility_id("clear-done")
                                            .on_click(
                                                move |_, w, cx| {
                                                    clear_cb(MainAction::RequestClearDone, w, cx);
                                                },
                                            ),
                                        )
                                    }),
                            )
                            .when(done_rows.is_empty(), |d| {
                                d.child(
                                    div()
                                        .py(px(dim::S3))
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::Note)
                                        .child(tr::no_completed()),
                                )
                            })
                            .when(!done_rows.is_empty(), |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .children(done_rows),
                                )
                            }),
                    )
                    .overflow_y_scrollbar(),
            )
            // 하단 UC-17 명령 재승인 경고(명령 타이머 선택 시) + 선택 요약 + 동작 버튼
            .child(
                div()
                    .flex_none()
                    .border_t_1()
                    .border_color(t.line)
                    .flex()
                    .flex_col()
                    .gap(px(dim::S2))
                    .px(px(dim::S4))
                    .py(px(dim::S3))
                    .when(plan.show_uc17_warning, |d| {
                        d.child(reuse_command_warning(&t))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(dim::S3))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(mixed(sel_label, HudType::Note)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .flex_none()
                                    .justify_end()
                                    .gap(px(dim::S2))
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
        HudButton::new(format!("history-close-{id}"), tr::back(), "BACK")
    } else {
        HudButton::new(format!("history-close-{id}"), tr::history_close(), "CLOSE")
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
                    .child(tr::no_history()),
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
            .chain(e.note.as_deref().map(|n| (tr::note(), n, false)))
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
                                .child(tr::history_title(id.to_ascii_uppercase())),
                        )
                        .children(tr::secondary(|| {
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::En)
                                .child(format!("HISTORY · {}", id.to_ascii_uppercase()))
                        }))
                        .child(
                            div()
                                .text_color(t.ink)
                                .hud_type(HudType::Body)
                                .child(mixed(title.to_string(), HudType::Body)),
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
    fn telemetry_tracks_actual_time_and_wraps_at_one_stripe() {
        assert_eq!(elapsed_percent(61_000, 60), 0);
        assert_eq!(elapsed_percent(30_000, 60), 50);
        assert_eq!(elapsed_percent(1, 60), 99);
        assert_eq!(elapsed_percent(0, 60), 100);
        assert_eq!(hazard_offset(0), hazard_offset(1600));
        assert!((hazard_offset(800) - 12. * std::f32::consts::SQRT_2).abs() < 0.01);
    }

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
