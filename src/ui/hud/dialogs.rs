//! N10c HUD 대화상자(UC-03/04 추가·편집 폼, UC-05 명령 승인, UC-07 삭제 확인),
//! 앱 안 알림(UC-06 `HudNotice`), 발화·실패·결과 유실 팝업(UC-10/11/11b).

use crate::ui::hud::i18n as tr;
use crate::ui::press::Press;
use crate::ui::runtime::{self, Runtime};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, Entity, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, Render, Role, ScrollDelta, ScrollEvent, SharedString, Subscription,
    Task, Window, WindowControlArea, div, px, relative,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::scroll::ScrollableElement;
use jiff::{Timestamp, Zoned};
use kanseito::mode::{self, Mode, SwitchError, Verdict};
use kanseito::schedule::ScheduleKind;
use kanseito::scheduler::Notice;
use kanseito::settings::{
    self, AlertScreen, AlertStyle, AlertTone, CloseAction, KindDefaults, KindNotify, NotifyMethod,
    NotifyOverride, Settings, Volume,
};
use kanseito::store::{CommandSpec, Store, Timer};

use super::super::guide::{self, Target};
use super::super::model::{self, Done, Kind};
use super::super::sound::{self, SoundCue};
use super::fonts::{HudText, HudType, mixed};
use super::logic::{
    AlertSeverity, ApproveSnapshot, ClearDoneCounts, FormError, FormErrorField, NotifyDispatch,
    alert_spec, follow_saved_mode, kind_default_summary, unapplied_mode,
};
use super::parts::{
    HudButton, HudDay, HudDialogFrame, HudField, HudIcon, HudIconButton, HudOption, HudPresetChip,
    HudTab, HudToggle, NoticeTone, alert_frame, hazard, hud_icon, mirrored_hazard_band, seg7,
    window_border,
};
use super::picker::{DURATION_PRESETS, PickerSession};
use super::theme::{HudTheme, dim, opacity};
use super::views::{attached_gif_thumb, has_state_gif, visible_mono, warning_line};

/// 앱 안 알림(`HudNotice`, UC-06)의 표시 데이터.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeData {
    pub title_ko: SharedString,
    pub title_en: SharedString,
    pub body: SharedString,
    pub tone: NoticeTone,
}

impl NoticeData {
    pub fn missed(title_ko: impl Into<SharedString>, body: impl Into<SharedString>) -> Self {
        NoticeData {
            title_ko: title_ko.into(),
            title_en: "MISSED".into(),
            body: body.into(),
            tone: NoticeTone::Missed,
        }
    }

    pub fn error(
        title_ko: impl Into<SharedString>,
        title_en: impl Into<SharedString>,
        body: impl Into<SharedString>,
    ) -> Self {
        NoticeData {
            title_ko: title_ko.into(),
            title_en: title_en.into(),
            body: body.into(),
            tone: NoticeTone::Error,
        }
    }
}

/// 승인 대화상자의 "승인"(UC-05 → UC-06). 기존 `approve_now` 문구를 그대로 유지한다.
pub fn approve_now(store: &Store, id: &str, shown: &kanseito::model::Hash) -> NoticeData {
    match store.approve(id, shown, &Zoned::now()) {
        Ok(t) if t.state.approved.as_ref() == Some(shown) => {
            if t.schedule.one_shot() && model::done(&t, &Zoned::now()) == Done::Missed {
                NoticeData::missed(
                    tr::approved_missed(),
                    tr::approved_past(tr::missed_message()),
                )
            } else {
                NoticeData {
                    title_ko: tr::approved().into(),
                    title_en: "APPROVED".into(),
                    body: tr::approved_hint().into(),
                    tone: NoticeTone::Success,
                }
            }
        }
        // F12: 대화상자를 연 뒤 명령·cwd·타임아웃이 바뀌었다.
        Ok(_) => NoticeData::error(
            tr::approval_failed(),
            "COMMAND CHANGED",
            tr::approval_error(),
        ),
        Err(e) => NoticeData::error(
            tr::approval_failed(),
            "APPROVE FAILED",
            tr::approve_error(tr::diagnostic(e)),
        ),
    }
}

// ───── 공용 필드 행(라벨 84px + 값) ─────

fn form_field_row(
    ko: &'static str,
    en: &'static str,
    pad_label_top: bool,
    content: impl IntoElement,
    t: &HudTheme,
) -> Div {
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(dim::S3))
        .child(
            div()
                .w(px(84.))
                .flex_none()
                .when(pad_label_top, |d| d.pt(px(10.)))
                .child(div().text_color(t.ink_soft).hud_type(HudType::Ui).child(ko))
                .children(tr::secondary(|| {
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::EnMicro)
                        .child(en)
                })),
        )
        .child(div().flex_1().min_w_0().child(content))
}

fn error_caption(msg: &str, t: &HudTheme) -> Div {
    div()
        .mt(px(dim::S1))
        .text_color(t.danger)
        .hud_type(HudType::Caption)
        .child(mixed(msg.to_string(), HudType::Caption))
}

// ───── 추가·편집 폼 (UC-03, UC-04) ─────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerEnterAction {
    Apply,
    Cancel,
}

fn picker_enter_action(cancel_focused: bool) -> PickerEnterAction {
    if cancel_focused {
        PickerEnterAction::Cancel
    } else {
        PickerEnterAction::Apply
    }
}

#[cfg(test)]
fn picker_tab_slot_count(is_alarm: bool, mode24: bool, duration_valid: bool) -> usize {
    let body = if is_alarm {
        2 + if mode24 { 0 } else { 2 } + 2
    } else {
        DURATION_PRESETS.len() + 3
    };
    let apply = usize::from(is_alarm || duration_valid);
    body + 1 + apply
}

/// 추가·편집 폼 저장 결과.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormSubmitOutcome {
    pub id: String,
    /// 명령 타이머에서 알림 설정만 바꿔 승인이 유지됐는지(UC-21).
    pub notify_only_kept_approval: bool,
    /// 로컬 PIN을 고른 새 타이머: 아직 저장하지 않았다. PIN 설정 모달이 PIN과 함께 등록한다(`id`는 빈 값).
    pub pin_draft: Option<kanseito::local_pin::Draft>,
}

/// UC-04 + UC-21 + F9/F11 편집 저장 계획(순수 함수 출력).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditPlan {
    /// 알림 오버라이드만 변경(명령·위치·제한 미변경) → `Store::set_notify`만 호출, 승인 유지.
    NotifyOnly(NotifyOverride),
    /// 명령 편집(또는 기존 F9 동일 명령 저장) → `Store::set_command`(Pending 복귀) + 선택적 `Store::set_notify`.
    CommandAndNotify {
        spec: CommandSpec,
        notify: Option<NotifyOverride>,
    },
}

/// UC-04 + UC-21 + F9/F11 편집 저장 분기(순수 함수):
/// - 명령 타이머: 명령·위치·제한이 기존과 완전히 동일하고 알림 오버라이드만 실제로 바뀌었을 때만
///   `EditPlan::NotifyOnly`를 택해 `Store::set_notify`만 호출한다(승인 유지).
///   알림 오버라이드도 그대로인 상태에서 저장하면 기존 F9 계약대로 `Store::set_command`를 호출해 `Pending`으로 복귀한다.
/// - 알림 전용 타이머: 명령·위치·제한이 모두 비어 있으면 `EditPlan::NotifyOnly`로 개별 알림만 저장한다.
///   명령을 입력하면 `Store::set_command`로 붙여 승인 대기로 전환한다.
pub fn plan_edit_save(
    timer: &Timer,
    command: &str,
    cwd: &str,
    timeout: &str,
    new_override: NotifyOverride,
) -> Result<EditPlan, FormError> {
    let notify_changed = new_override != timer.notify;
    match &timer.command {
        Some(orig) => {
            let init_cwd = orig.cwd.as_deref().unwrap_or("");
            let init_timeout = format!("{}s", orig.timeout_secs);
            let raw_same = command == orig.command && cwd == init_cwd && timeout == init_timeout;
            if raw_same && notify_changed {
                return Ok(EditPlan::NotifyOnly(new_override));
            }
            let spec = model::build_spec(command, cwd, timeout, model::period(&timer.schedule))?;
            if spec == *orig && notify_changed {
                Ok(EditPlan::NotifyOnly(new_override))
            } else {
                Ok(EditPlan::CommandAndNotify {
                    spec,
                    notify: notify_changed.then_some(new_override),
                })
            }
        }
        None => {
            if command.trim().is_empty() && cwd.trim().is_empty() && timeout.trim().is_empty() {
                Ok(EditPlan::NotifyOnly(new_override))
            } else if command.trim().is_empty() {
                Err(FormError(
                    FormErrorField::NeedsCommand,
                    tr::needs_command().into(),
                ))
            } else {
                let spec =
                    model::build_spec(command, cwd, timeout, model::period(&timer.schedule))?;
                Ok(EditPlan::CommandAndNotify {
                    spec,
                    notify: notify_changed.then_some(new_override),
                })
            }
        }
    }
}

/// 폼이 저장할 개별 알림 오버라이드(순수 함수, `N12C-R1-6`):
/// - 편집 중 알림 UI를 조작하지 않았으면 원본 `timer.notify`를 그대로 돌려준다. 부분 오버라이드
///   (예: `sound=Some(false)`, `methods=None`)를 폼 값으로 다시 만들어 "알림 변경"으로 오인해 F9 재승인을
///   건너뛰는 일을 막는다.
/// - 그 외에는 폼 값(`이 타이머만 따로 설정`이면 소리·방식 모두 명시, 아니면 빈 오버라이드).
fn form_notify_override(
    orig: Option<&NotifyOverride>,
    dirty: bool,
    custom: bool,
    notify: &KindNotify,
) -> NotifyOverride {
    match orig {
        Some(o) if !dirty => o.clone(),
        _ if custom => NotifyOverride {
            sound: Some(notify.sound),
            methods: Some(notify.methods.clone()),
            alert: Some(notify.alert),
            ..Default::default()
        },
        _ => NotifyOverride::default(),
    }
}

/// UC-21 승인 유지 토스트 판정: `Store::set_notify`가 돌려준 저장 후 타이머가 명령을 갖고
/// 여전히 승인 상태일 때만 참(`N12C-R1-6`).
fn notify_only_kept_approval(saved: &Timer) -> bool {
    saved.command.is_some() && saved.state.approved.is_some()
}

fn when_placeholder(kind: Kind) -> &'static str {
    if kind == Kind::Alarm {
        tr::alarm_hint()
    } else {
        tr::duration_placeholder()
    }
}

fn kind_to_schedule_kind(kind: Kind) -> ScheduleKind {
    match kind {
        Kind::Countdown => ScheduleKind::Countdown,
        Kind::Interval => ScheduleKind::Interval,
        Kind::Alarm => ScheduleKind::Alarm,
    }
}

pub struct HudFormView {
    edit: Option<(String, Timer)>,
    kind_defaults: KindDefaults,
    title: Entity<InputState>,
    message: Entity<InputState>,
    when: Entity<InputState>,
    command: Entity<TextareaState>,
    cwd: Entity<InputState>,
    timeout: Entity<InputState>,
    kind: Kind,
    days: [bool; 7],
    notify_custom: bool,
    notify: KindNotify,
    /// N12C-R1-6: 알림 UI를 실제로 조작했는지. 아니면 편집 시 원본 `timer.notify`를 그대로 돌려준다.
    notify_dirty: bool,
    error: Option<FormError>,
    picker: PickerSession,
    kind_focus: [FocusHandle; 3],
    picker_btn_focus: FocusHandle,
    preset_focus: [FocusHandle; 6],
    alarm_mode_focus: [FocusHandle; 2],
    alarm_ampm_focus: [FocusHandle; 2],
    wheel_focus: [FocusHandle; 3],
    picker_cancel_focus: FocusHandle,
    picker_apply_focus: FocusHandle,
    day_focus: [FocusHandle; 7],
    notify_mode_focus: [FocusHandle; 2],
    /// 새 알림 전용 타이머의 로컬 PIN 확인(계획 §2).
    local_pin: bool,
    pin_mode_focus: [FocusHandle; 2],
    alert_editor: AlertEditor,
    cancel_focus: FocusHandle,
    save_focus: FocusHandle,
    _when_sub: Subscription,
}

impl HudFormView {
    pub fn new(
        edit: Option<(String, Timer)>,
        kind: Kind,
        kind_defaults: KindDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let t = edit.as_ref().map(|(_, t)| t);
        let editing = t.is_some();
        let c = t.and_then(|t| t.command.as_ref());
        let title_val = t.map_or(String::new(), |t| t.title.clone());
        let cmd_val = c.map_or(String::new(), |c| c.command.clone());
        let cwd_val = c.and_then(|c| c.cwd.clone()).unwrap_or_default();
        let timeout_val = c.map_or(String::new(), |c| format!("{}s", c.timeout_secs));
        let sched_kind = t.map_or(kind_to_schedule_kind(kind), |tm| tm.schedule.kind());
        let orig_notify = t.map(|tm| tm.notify.clone()).unwrap_or_default();
        let notify_custom = orig_notify.has_custom_alert();
        let resolved_notify = orig_notify.resolve(kind_defaults.for_kind(sched_kind));

        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr::title_hint())
                .default_value(title_val)
        });
        let message = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr::message_hint())
                .default_value(orig_notify.message.unwrap_or_default())
        });
        let when = cx.new(|cx| InputState::new(window, cx).placeholder(when_placeholder(kind)));
        let cmd_placeholder = match (editing, c.is_some()) {
            (true, true) => tr::command_required(),
            (true, false) => tr::keep_notify(),
            (false, _) => tr::command_hint(),
        };
        let command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(cmd_placeholder)
                .default_value(cmd_val)
        });
        let cwd = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr::cwd_hint())
                .default_value(cwd_val)
        });
        let timeout = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr::limit_hint())
                .default_value(timeout_val)
        });

        let when_sub = cx.subscribe(&when, |f, inp, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let text = inp.read(cx).value().to_string();
                f.picker.sync_from_text(&text, f.kind == Kind::Alarm);
                if f.picker.open {
                    cx.notify();
                }
            }
        });

        let kind_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let picker_btn_focus = cx.focus_handle().tab_stop(true);
        let preset_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let alarm_mode_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let alarm_ampm_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let wheel_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let picker_cancel_focus = cx.focus_handle().tab_stop(true);
        let picker_apply_focus = cx.focus_handle().tab_stop(true);
        let day_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let notify_mode_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let pin_mode_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));

        let cancel_focus = cx.focus_handle().tab_stop(true);
        let save_focus = cx.focus_handle().tab_stop(true);

        let initial = match (editing, c.is_some()) {
            (true, true) => command.read(cx).focus_handle(cx),
            (true, false) => message.read(cx).focus_handle(cx),
            (false, _) => title.read(cx).focus_handle(cx),
        };
        initial.focus(window, cx);

        HudFormView {
            edit,
            kind_defaults,
            title,
            message,
            when,
            command,
            cwd,
            timeout,
            kind,
            days: [false; 7],
            notify_custom,
            notify: resolved_notify,
            notify_dirty: false,
            error: None,
            picker: PickerSession::default(),
            kind_focus,
            picker_btn_focus,
            preset_focus,
            alarm_mode_focus,
            alarm_ampm_focus,
            wheel_focus,
            picker_cancel_focus,
            picker_apply_focus,
            day_focus,
            notify_mode_focus,
            local_pin: false,
            pin_mode_focus,
            alert_editor: AlertEditor::new(cx),
            cancel_focus,
            save_focus,
            _when_sub: when_sub,
        }
    }

    /// 새 타이머에 꼭 필요한 제목과 시간을 적었는지. 형식은 저장할 때 검사한다.
    pub fn required_filled(&self, cx: &App) -> bool {
        [&self.title, &self.when]
            .iter()
            .all(|s| !s.read(cx).value().trim().is_empty())
    }

    pub fn edit_id(&self) -> Option<&str> {
        self.edit.as_ref().map(|(id, _)| id.as_str())
    }

    pub fn relocalize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = match (self.edit.is_some(), self.edit_has_command()) {
            (true, true) => tr::command_required(),
            (true, false) => tr::keep_notify(),
            _ => tr::command_hint(),
        };
        self.command
            .update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        for (input, hint) in [
            (&self.title, tr::title_hint()),
            (&self.message, tr::message_hint()),
            (&self.when, when_placeholder(self.kind)),
            (&self.cwd, tr::cwd_hint()),
            (&self.timeout, tr::limit_hint()),
        ] {
            input.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
        }
        self.error = None;
        cx.notify();
    }

    pub fn edit_has_command(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|(_, tm)| tm.command.is_some())
    }

    fn active_schedule_kind(&self) -> ScheduleKind {
        match &self.edit {
            Some((_, tm)) => tm.schedule.kind(),
            None => kind_to_schedule_kind(self.kind),
        }
    }

    fn effective_override(&self) -> NotifyOverride {
        form_notify_override(
            self.edit.as_ref().map(|(_, t)| &t.notify),
            self.notify_dirty,
            self.notify_custom,
            &self.notify,
        )
    }

    pub fn cancel_focus(&self) -> &FocusHandle {
        &self.cancel_focus
    }

    pub fn save_focus(&self) -> &FocusHandle {
        &self.save_focus
    }

    pub fn is_picker_open(&self) -> bool {
        self.picker.open
    }

    /// 팝오버 열기/닫기(닫을 때는 초기값 복원).
    fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.open {
            self.cancel_picker(window, cx);
        } else {
            let cur = self.when.read(cx).value().to_string();
            self.picker.open_with(&cur, self.kind == Kind::Alarm);
            self.wheel_focus[0].focus(window, cx);
            cx.notify();
        }
    }

    /// `적용`/`Enter`: 유효하면 입력 칸 확정 후 피커만 닫는다(폼 전체 저장 금지).
    fn apply_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(val) = self.picker.commit(self.kind == Kind::Alarm) {
            self.when.update(cx, |s, cx| s.set_value(val, window, cx));
            if self
                .error
                .as_ref()
                .is_some_and(|e| e.0 == FormErrorField::When)
            {
                self.error = None;
            }
            self.picker_btn_focus.focus(window, cx);
            cx.notify();
        }
    }

    /// `취소`/`Esc`/바깥 클릭: 열 때의 초기값으로 복원 후 피커만 닫는다.
    pub fn cancel_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.picker.open {
            return;
        }
        let restored = self.picker.cancel(self.kind == Kind::Alarm);
        self.when
            .update(cx, |s, cx| s.set_value(restored, window, cx));
        self.picker_btn_focus.focus(window, cx);
        cx.notify();
    }

    fn scroll_step(e: &ScrollEvent) -> i32 {
        let dy = match e.delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => p.y.as_f32(),
        };
        if dy > 0.0 {
            1
        } else if dy < 0.0 {
            -1
        } else {
            0
        }
    }

    pub fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        let mut out = Vec::with_capacity(24);
        if self.edit.is_none() {
            out.extend(self.kind_focus.iter().cloned());
            out.push(self.title.read(cx).focus_handle(cx));
            out.push(self.when.read(cx).focus_handle(cx));
            out.push(self.picker_btn_focus.clone());
            if self.picker.open {
                // N12B-R1-6: 프리셋 칩 6종·알람 12/24h·오전/오후도 Tab 순회로 도달 가능하게 포함.
                if self.kind == Kind::Alarm {
                    out.extend(self.alarm_mode_focus.iter().cloned());
                    if !self.picker.alarm.mode24 {
                        out.extend(self.alarm_ampm_focus.iter().cloned());
                    }
                    out.extend(self.wheel_focus[..2].iter().cloned());
                } else {
                    out.extend(self.preset_focus.iter().cloned());
                    out.extend(self.wheel_focus[..3].iter().cloned());
                }
                out.push(self.picker_cancel_focus.clone());
                if self.kind == Kind::Alarm || self.picker.duration.is_valid() {
                    out.push(self.picker_apply_focus.clone());
                }
            }
            if self.kind == Kind::Alarm {
                out.extend(self.day_focus.iter().cloned());
            }
        }
        out.push(self.message.read(cx).focus_handle(cx));
        out.extend(self.notify_mode_focus.iter().cloned());
        if self.notify_custom {
            self.alert_editor.focus_order(self.notify.alert, &mut out);
        }
        if self.edit.is_none() {
            out.extend(self.pin_mode_focus.iter().cloned());
        }
        if !self.local_pin {
            out.push(self.command.read(cx).focus_handle(cx));
            out.push(self.cwd.read(cx).focus_handle(cx));
            out.push(self.timeout.read(cx).focus_handle(cx));
        }
        out.push(self.cancel_focus.clone());
        out.push(self.save_focus.clone());
        out
    }

    /// 저장에 성공하면 타이머 id와 승인 유지 여부. 실패 시 해당 필드에 오류 표시 및 포커스 이동.
    pub fn submit(
        &mut self,
        store: &Store,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FormSubmitOutcome> {
        let v = |s: &Entity<InputState>, cx: &App| s.read(cx).value().to_string();
        let command = self.command.read(cx).value().to_string();
        let (cwd, timeout) = (v(&self.cwd, cx), v(&self.timeout, cx));
        let mut ov = self.effective_override();
        if ov.set_message(&v(&self.message, cx)).is_err() {
            self.error = Some(FormError(
                FormErrorField::Message,
                tr::message_invalid().into(),
            ));
            self.message.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
            return None;
        }
        let now = Timestamp::now();
        let r: Result<FormSubmitOutcome, FormError> = match &self.edit {
            // 편집: UC-21 알림 전용 변경은 Store::set_notify만 호출(승인 유지),
            // 명령 편집(및 F9 동일 명령 저장)은 Store::set_command 호출(Pending 복귀).
            Some((id, t)) => {
                plan_edit_save(t, &command, &cwd, &timeout, ov).and_then(|plan| match plan {
                    // N12C-R1-6: 열 때의 스냅샷이 아니라 set_notify가 돌려준 현재 타이머 상태로 판정한다.
                    EditPlan::NotifyOnly(notify) => store
                        .set_notify(id, notify, now)
                        .map(|saved| FormSubmitOutcome {
                            id: id.clone(),
                            notify_only_kept_approval: notify_only_kept_approval(&saved),
                            pin_draft: None,
                        })
                        .map_err(FormError::store),
                    EditPlan::CommandAndNotify { spec, notify } => {
                        store.set_command(id, spec, now).map_err(FormError::store)?;
                        if let Some(n) = notify {
                            store.set_notify(id, n, now).map_err(FormError::store)?;
                        }
                        Ok(FormSubmitOutcome {
                            id: id.clone(),
                            notify_only_kept_approval: false,
                            pin_draft: None,
                        })
                    }
                })
            }
            None => {
                let days = (1..=7u8)
                    .filter(|d| self.days[usize::from(*d) - 1])
                    .collect();
                let (title, when) = (v(&self.title, cx), v(&self.when, cx));
                // 로컬 PIN은 알림 전용: 명령 칸은 무시하지 않고 비어 있어야 한다.
                let pin = self.local_pin;
                model::build_add(&model::AddInput {
                    title: &title,
                    kind: self.kind,
                    when: &when,
                    days,
                    command: if pin { "" } else { &command },
                    cwd: if pin { "" } else { &cwd },
                    timeout: if pin { "" } else { &timeout },
                })
                .and_then(|(title, sched, spec)| {
                    if pin {
                        if !command.trim().is_empty() {
                            // 명령 칸은 숨겨져 있으니 포커스를 옮기지 않는 일반 오류로 알린다.
                            return Err(FormError(
                                FormErrorField::General,
                                tr::pin_no_command().into(),
                            ));
                        }
                        if !kanseito::local_pin::eligible(&sched, false) {
                            return Err(FormError(
                                FormErrorField::When,
                                tr::pin_err_ineligible().into(),
                            ));
                        }
                        return Ok(FormSubmitOutcome {
                            id: String::new(),
                            notify_only_kept_approval: false,
                            pin_draft: Some(kanseito::local_pin::Draft {
                                title,
                                schedule: sched,
                                notify: ov,
                            }),
                        });
                    }
                    let id = store
                        .add_with_notify(&title, sched, spec, ov, now)
                        .map_err(FormError::store)?;
                    Ok(FormSubmitOutcome {
                        id,
                        notify_only_kept_approval: false,
                        pin_draft: None,
                    })
                })
            }
        };
        match r {
            Ok(outcome) => Some(outcome),
            Err(e) => {
                let target = e.0;
                let focus_target = match target {
                    FormErrorField::Title => Some(self.title.read(cx).focus_handle(cx)),
                    FormErrorField::Message => Some(self.message.read(cx).focus_handle(cx)),
                    FormErrorField::When => Some(self.when.read(cx).focus_handle(cx)),
                    FormErrorField::Command => Some(self.command.read(cx).focus_handle(cx)),
                    FormErrorField::Cwd => Some(self.cwd.read(cx).focus_handle(cx)),
                    FormErrorField::Timeout => Some(self.timeout.read(cx).focus_handle(cx)),
                    FormErrorField::NeedsCommand | FormErrorField::General => None,
                };
                if let Some(fh) = focus_target {
                    fh.focus(window, cx);
                }
                self.error = Some(e);
                cx.notify();
                None
            }
        }
    }
}

impl Render for HudFormView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let err_str = self.error.as_ref().map(|e| e.1.as_str());
        let err_target = self.error.as_ref().map(|e| e.0);
        let no_cmd_err = err_target == Some(FormErrorField::NeedsCommand);
        let cwd_non_empty = !self.cwd.read(cx).value().trim().is_empty();
        let timeout_non_empty = !self.timeout.read(cx).value().trim().is_empty();

        let title_focused = self.title.read(cx).focus_handle(cx).is_focused(window);
        let when_focused = self.when.read(cx).focus_handle(cx).is_focused(window);
        let cmd_focused = self.command.read(cx).focus_handle(cx).is_focused(window);
        let cwd_focused = self.cwd.read(cx).focus_handle(cx).is_focused(window);
        let timeout_focused = self.timeout.read(cx).focus_handle(cx).is_focused(window);

        let mut body = div().w_full().flex().flex_col().gap(px(10.));

        match self.edit.as_ref().map(|(_, tm)| tm) {
            Some(tm) => {
                // UC-04 편집: 제목·일정은 읽기 전용 표시 + "삭제 후 다시 추가" 안내.
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .items_baseline()
                        .gap(px(dim::S3))
                        .child(
                            div()
                                .w(px(84.))
                                .flex_none()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::Ui)
                                .child(tr::timer()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_wrap()
                                .items_baseline()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_color(t.ink)
                                        .hud_type(HudType::Sub)
                                        .child(mixed(tm.title.clone(), HudType::Sub)),
                                )
                                .child(
                                    div()
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::Note)
                                        .child(tr::locked_fields(model::describe(&tm.schedule))),
                                ),
                        ),
                );
            }
            None => {
                let kind = self.kind;
                let kinds = [
                    (
                        Kind::Countdown,
                        tr::countdown(),
                        "COUNTDOWN",
                        "form-kind-countdown",
                    ),
                    (
                        Kind::Interval,
                        tr::interval(),
                        "INTERVAL",
                        "form-kind-interval",
                    ),
                    (Kind::Alarm, tr::alarm(), "ALARM", "form-kind-alarm"),
                ];
                let kind_tabs =
                    div()
                        .flex()
                        .gap(px(dim::S3))
                        .children(kinds.into_iter().enumerate().map(|(i, (k, ko, en, aid))| {
                            HudTab::kind(("form-kind", i), ko, en)
                                .on(kind == k)
                                .theme(t)
                                .track_focus(&self.kind_focus[i])
                                .accessibility_id(aid)
                                .on_click(cx.listener(move |f, _, window, cx| {
                                    if f.kind != k {
                                        f.kind = k;
                                        f.picker.open = false;
                                        if !f.notify_custom {
                                            let kn =
                                                f.kind_defaults.for_kind(kind_to_schedule_kind(k));
                                            f.notify = kn.clone();
                                        }
                                    }
                                    let hint = when_placeholder(k);
                                    f.when
                                        .update(cx, |s, cx| s.set_placeholder(hint, window, cx));
                                    cx.notify();
                                }))
                        }));
                body = body.child(kind_tabs);

                // 제목
                let title_bad = err_target == Some(FormErrorField::Title);
                let title_box = div()
                    .w_full()
                    .child(
                        HudField::new(
                            "form-title-field",
                            Input::new(&self.title)
                                .appearance(false)
                                .hud_type(HudType::Ui),
                        )
                        .bad(title_bad)
                        .focused(title_focused)
                        .accessibility_id("form-title")
                        .aria_label(tr::title())
                        .theme(t),
                    )
                    .when(title_bad, |d| d.child(error_caption(err_str.unwrap(), &t)));
                let title_row = form_field_row(tr::title(), "TITLE", true, title_box, &t);

                // 시간 / 간격 / 시각 + 시계 아이콘 시간 피커 버튼(UC-18, UC-18b)
                let (when_ko, when_en, when_hint, picker_aria) = match kind {
                    Kind::Countdown => (
                        tr::duration_label(),
                        "DURATION",
                        tr::duration_hint(),
                        tr::pick_duration(),
                    ),
                    Kind::Interval => (
                        tr::interval_label(),
                        "INTERVAL",
                        tr::duration_hint(),
                        tr::pick_duration(),
                    ),
                    Kind::Alarm => (tr::time(), "TIME", tr::time_hint(), tr::pick_time()),
                };
                let when_bad = err_target == Some(FormErrorField::When);
                let when_box = div()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(dim::S2))
                            .child(
                                div().w(px(140.)).flex_none().child(
                                    HudField::new(
                                        "form-when-field",
                                        Input::new(&self.when)
                                            .appearance(false)
                                            .hud_type(HudType::Ui),
                                    )
                                    .bad(when_bad)
                                    .focused(when_focused)
                                    .accessibility_id("form-when")
                                    .aria_label(when_ko)
                                    .theme(t),
                                ),
                            )
                            .child(
                                HudIconButton::new("form-when-picker", HudIcon::Clock, picker_aria)
                                    .active_bg(self.picker.open)
                                    .theme(t)
                                    .track_focus(&self.picker_btn_focus)
                                    .accessibility_id("form-when-picker")
                                    .on_click(cx.listener(|f, _, w, cx| {
                                        cx.stop_propagation();
                                        f.toggle_picker(w, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(when_hint),
                            ),
                    )
                    .when(when_bad, |d| d.child(error_caption(err_str.unwrap(), &t)));
                // 시간 / 간격 / 시각 + 시계 아이콘 + 팝오버를 한 래퍼로 묶어
                // 직접 타이핑·토글 클릭은 유지하고 그 바깥 클릭에서만 초기값 복원 후 피커를 닫는다(N12D-R1-4).
                let when_group = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .on_mouse_down_out(cx.listener(|f, _, w, cx| {
                        if f.picker.open {
                            f.cancel_picker(w, cx);
                        }
                    }))
                    .child(form_field_row(when_ko, when_en, true, when_box, &t))
                    .when(self.picker.open, |d| {
                        d.child(self.render_picker_popover(window, cx))
                    });
                body = body.child(
                    div()
                        .relative()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .children(guide::probe(Target::Form))
                        .child(title_row)
                        .child(when_group),
                );

                // 알람 요일 토글
                if kind == Kind::Alarm {
                    let day_btns = div().flex().gap(px(dim::S2)).children(
                        tr::day_names().into_iter().enumerate().map(|(i, name)| {
                            let aid = format!("form-day-{}", i + 1);
                            HudDay::new(("form-day", i), name)
                                .on(self.days[i])
                                .theme(t)
                                .track_focus(&self.day_focus[i])
                                .accessibility_id(aid)
                                .on_click(cx.listener(move |f, _, _, cx| {
                                    f.days[i] = !f.days[i];
                                    cx.notify();
                                }))
                        }),
                    );
                    let days_box = div().w_full().child(day_btns).child(
                        div()
                            .mt(px(dim::S1))
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(tr::days_hint()),
                    );
                    body = body.child(form_field_row(tr::weekdays(), "DAYS", true, days_box, &t));
                }
            }
        }

        let message_bad = err_target == Some(FormErrorField::Message);
        let message_box = div()
            .w_full()
            .child(
                HudField::new(
                    "form-message-field",
                    Input::new(&self.message)
                        .appearance(false)
                        .hud_type(HudType::Ui),
                )
                .bad(message_bad)
                .focused(self.message.read(cx).focus_handle(cx).is_focused(window))
                .accessibility_id("form-message")
                .aria_label(tr::alert_message())
                .theme(t),
            )
            .when(message_bad, |d| {
                d.child(error_caption(err_str.unwrap(), &t))
            });
        body = body.child(form_field_row(
            tr::alert_message(),
            "MESSAGE",
            true,
            message_box,
            &t,
        ));

        // 알림 NOTIFY (UC-21 & UC-04 개별 알림 오버라이드)
        let sched_kind = self.active_schedule_kind();
        let base_kn = self.kind_defaults.for_kind(sched_kind);
        let default_summary = kind_default_summary(sched_kind, base_kn);
        let inherit_note = if self.edit.is_none() {
            tr::current(default_summary)
        } else {
            default_summary
        };
        let is_cmd_edit = self.edit_has_command();
        let notify_modes = div()
            .flex()
            .flex_wrap()
            .gap(px(dim::S2))
            .child(
                HudOption::new("form-notify-inherit", tr::inherit())
                    .compact()
                    .on(!self.notify_custom)
                    .theme(t)
                    .track_focus(&self.notify_mode_focus[0])
                    .accessibility_id("form-notify-inherit")
                    .on_click(cx.listener(|f, _, _, cx| {
                        if f.notify_custom {
                            f.notify_custom = false;
                            f.notify_dirty = true;
                        }
                        cx.notify();
                    })),
            )
            .child(
                HudOption::new("form-notify-custom", tr::override_notify())
                    .compact()
                    .on(self.notify_custom)
                    .theme(t)
                    .track_focus(&self.notify_mode_focus[1])
                    .accessibility_id("form-notify-custom")
                    .on_click(cx.listener(|f, _, _, cx| {
                        if !f.notify_custom {
                            let kn = f.kind_defaults.for_kind(f.active_schedule_kind());
                            f.notify = kn.clone();
                            f.notify_custom = true;
                            f.notify_dirty = true;
                        }
                        cx.notify();
                    })),
            );
        let mut notify_box = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(dim::S2))
            .child(notify_modes);
        if self.notify_custom {
            let custom_panel = self.alert_editor.panel(
                sched_kind,
                &self.notify,
                true,
                |f: &mut Self| {
                    f.notify_dirty = true;
                    &mut f.notify
                },
                cx,
            );
            notify_box = notify_box.child(
                custom_panel
                    .id("form-notify-custom-box")
                    .accessibility_id("form-notify-custom-box"),
            );
            if is_cmd_edit {
                notify_box = notify_box.child(
                    div()
                        .id("form-notify-safe-band")
                        .accessibility_id("form-notify-safe-band")
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(dim::S2))
                        .px(px(dim::S3))
                        .py(px(dim::S2))
                        .border_1()
                        .border_color(t.done)
                        .rounded(px(dim::RADIUS))
                        .child(div().size(px(8.)).flex_none().bg(t.done))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(t.ink)
                                .hud_type(HudType::Caption)
                                .child(tr::keep_hash()),
                        ),
                );
            }
        } else {
            notify_box = notify_box.child(
                div()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Note)
                    .child(inherit_note),
            );
        }
        body = body.child(form_field_row(tr::notify(), "NOTIFY", true, notify_box, &t));

        // 확인 방식: 새 타이머만. 로컬 PIN이면 명령 칸을 숨긴다(알림 전용).
        if self.edit.is_none() {
            let pin_box = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(dim::S2))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(dim::S2))
                        .child(
                            HudOption::new("form-pin-off", tr::pin_plain())
                                .compact()
                                .on(!self.local_pin)
                                .theme(t)
                                .track_focus(&self.pin_mode_focus[0])
                                .accessibility_id("form-pin-off")
                                .on_click(cx.listener(|f, _, _, cx| {
                                    f.local_pin = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            HudOption::new("form-pin-on", tr::pin_toggle())
                                .compact()
                                .on(self.local_pin)
                                .theme(t)
                                .track_focus(&self.pin_mode_focus[1])
                                .accessibility_id("form-pin-on")
                                .on_click(cx.listener(|f, _, _, cx| {
                                    f.local_pin = true;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(tr::pin_toggle_hint()),
                );
            body = body.child(form_field_row(tr::pin_check(), "CHECK", true, pin_box, &t));
        }
        if self.local_pin {
            if err_target == Some(FormErrorField::General)
                && let Some(msg) = err_str
            {
                body = body.child(error_caption(msg, &t));
            }
            return body;
        }

        // 명령
        let cmd_bad = err_target == Some(FormErrorField::Command);
        let cmd_box = div()
            .w_full()
            .child(
                HudField::new(
                    "form-cmd-field",
                    Textarea::new(&self.command)
                        .appearance(false)
                        .hud_type(HudType::Code),
                )
                .multiline()
                .code()
                .bad(cmd_bad)
                .focused(cmd_focused)
                .accessibility_id("form-command")
                .aria_label(tr::command())
                .theme(t),
            )
            .when(self.edit.is_none(), |d| {
                d.child(
                    div()
                        .mt(px(dim::S1))
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(tr::pending_hint()),
                )
            })
            .when(cmd_bad, |d| d.child(error_caption(err_str.unwrap(), &t)));
        body = body.child(form_field_row(tr::command(), "COMMAND", true, cmd_box, &t));

        // 위치 (CWD)
        let cwd_bad = err_target == Some(FormErrorField::Cwd) || (no_cmd_err && cwd_non_empty);
        let cwd_box = div()
            .w_full()
            .child(
                HudField::new(
                    "form-cwd-field",
                    Input::new(&self.cwd)
                        .appearance(false)
                        .hud_type(HudType::Code),
                )
                .code()
                .bad(cwd_bad)
                .focused(cwd_focused)
                .accessibility_id("form-cwd")
                .aria_label(tr::cwd())
                .theme(t),
            )
            .when(err_target == Some(FormErrorField::Cwd), |d| {
                d.child(error_caption(err_str.unwrap(), &t))
            });
        body = body.child(form_field_row(tr::cwd(), "CWD", true, cwd_box, &t));

        // 제한 (TIMEOUT)
        let to_bad =
            err_target == Some(FormErrorField::Timeout) || (no_cmd_err && timeout_non_empty);
        let to_box = div()
            .w_full()
            .child(
                HudField::new(
                    "form-timeout-field",
                    Input::new(&self.timeout)
                        .appearance(false)
                        .hud_type(HudType::Ui),
                )
                .bad(to_bad)
                .focused(timeout_focused)
                .accessibility_id("form-timeout")
                .aria_label(tr::limit())
                .theme(t),
            )
            .when(err_target == Some(FormErrorField::Timeout), |d| {
                d.child(error_caption(err_str.unwrap(), &t))
            });
        body = body.child(form_field_row(tr::limit(), "TIMEOUT", true, to_box, &t));

        // UC-04 편집: 재승인 경고 상자(F9/F10/F11 + UC-21 알림 전용 변경 예외 명시).
        if let Some((_, tm)) = &self.edit {
            let main_msg = if tm.command.is_some() {
                tr::command_edit_hint()
            } else {
                tr::notify_edit_hint()
            };
            body = body.child(
                div()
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
                            .gap(px(dim::S1))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Ui)
                                    .child(main_msg),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(tr::activate_paused()),
                            ),
                    ),
            );
        }

        // 일반/저장소 오류 문구
        if (no_cmd_err || err_target == Some(FormErrorField::General))
            && let Some(msg) = err_str
        {
            body = body.child(error_caption(msg, &t));
        }

        body
    }
}

impl HudFormView {
    #[allow(clippy::too_many_arguments)]
    fn render_wheel(
        &self,
        id_prefix: &'static str,
        label_ko: &'static str,
        range_en: &'static str,
        prev_v: u8,
        cur_v: u8,
        next_v: u8,
        focus: &FocusHandle,
        on_step: impl Fn(&mut Self, i32, &mut Window, &mut Context<Self>) + Clone + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = HudTheme::normal();
        let focused = focus.is_focused(window);
        let up_step = on_step.clone();
        let dn_step = on_step.clone();
        let wheel_step = on_step.clone();
        let key_step = on_step;
        let focus_c = focus.clone();

        type WheelStepFn =
            Box<dyn Fn(&mut HudFormView, i32, &mut Window, &mut Context<HudFormView>)>;
        let mk_wb =
            |suffix: &'static str, icon: HudIcon, aria: String, delta: i32, cb: WheelStepFn| {
                let press = t.press;
                let ink = t.ink;
                div()
                    .id(SharedString::from(format!("{id_prefix}-{suffix}")))
                    .role(Role::Button)
                    .accessibility_id(SharedString::from(format!("{id_prefix}-{suffix}")))
                    .aria_label(aria)
                    .w(px(72.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(t.line_sub)
                    .rounded(px(dim::RADIUS))
                    .cursor_pointer()
                    .hover(move |s| s.border_color(ink))
                    .active(move |s| s.bg(press))
                    .relative()
                    .on_press(
                        false,
                        cx.listener(move |f, _, w, cx| {
                            cb(f, delta, w, cx);
                        }),
                    )
                    .child(hud_icon(icon, 14.0, t.ink))
            };

        let win_box = div()
            .id(SharedString::from(format!("{id_prefix}-win")))
            .accessibility_id(SharedString::from(format!("{id_prefix}-win")))
            .aria_label(tr::wheel(label_ko))
            .track_focus(focus)
            .tab_stop(true)
            .relative()
            .w(px(72.))
            .py(px(4.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .border_2()
            .border_color(if focused { t.ink } else { t.ink_soft })
            .rounded(px(dim::RADIUS))
            .cursor_ns_resize()
            .when(focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-5.))
                        .left(px(-5.))
                        .right(px(-5.))
                        .bottom(px(-5.))
                        .border_2()
                        .border_color(t.done),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, w, cx| {
                    focus_c.focus(w, cx);
                }),
            )
            .on_scroll(cx.listener(move |f, e: &ScrollEvent, w, cx| {
                let d = Self::scroll_step(e);
                if d != 0 {
                    cx.stop_propagation();
                    wheel_step(f, d, w, cx);
                }
            }))
            .on_key_down(cx.listener(move |f, e: &KeyDownEvent, w, cx| {
                match e.keystroke.key.as_str() {
                    "up" => {
                        cx.stop_propagation();
                        key_step(f, 1, w, cx);
                    }
                    "down" => {
                        cx.stop_propagation();
                        key_step(f, -1, w, cx);
                    }
                    "enter" => {
                        cx.stop_propagation();
                        f.apply_picker(w, cx);
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .opacity(opacity::DIM)
                    .child(seg7(&format!("{prev_v:02}"), 12.0, t.ink)),
            )
            .child(seg7(&format!("{cur_v:02}"), 22.0, t.ink))
            .child(
                div()
                    .opacity(opacity::DIM)
                    .child(seg7(&format!("{next_v:02}"), 12.0, t.ink)),
            );

        div()
            .w(px(72.))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .child(mk_wb(
                "up",
                HudIcon::Up,
                tr::increase(label_ko),
                1,
                Box::new(up_step),
            ))
            .child(win_box)
            .child(mk_wb(
                "down",
                HudIcon::Down,
                tr::decrease(label_ko),
                -1,
                Box::new(dn_step),
            ))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Caption)
                            .child(label_ko),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::EnMicro)
                            .child(range_en),
                    ),
            )
    }

    fn render_picker_popover(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let is_alarm = self.kind == Kind::Alarm;

        let mut pop = div()
            .id("time-picker-popover")
            .role(Role::Dialog)
            .accessibility_id("time-picker-popover")
            .aria_label(if is_alarm {
                tr::pick_alarm()
            } else {
                tr::pick_duration()
            })
            .occlude()
            .w_full()
            .mt(px(dim::S1))
            .py(px(dim::S2))
            .px(px(dim::S3))
            .bg(t.ground)
            .border_2()
            .border_color(t.ink)
            .rounded(px(dim::RADIUS))
            .flex()
            .flex_col()
            .gap(px(dim::S2))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|f, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "enter" {
                    cx.stop_propagation();
                    // N12B-R1-6: picker-cancel에 포커스가 있을 때 Enter는 확정(apply)이 아니라 취소로 처리.
                    match picker_enter_action(f.picker_cancel_focus.is_focused(w)) {
                        PickerEnterAction::Cancel => f.cancel_picker(w, cx),
                        PickerEnterAction::Apply => f.apply_picker(w, cx),
                    }
                } else if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    f.cancel_picker(w, cx);
                }
            }));

        if is_alarm {
            let a = self.picker.alarm;
            let (hp, hc, hn) = a.hour_wheel();
            let (mp, mc, mn) = a.min_wheel();
            let preview = a.format();
            let h_range = if a.mode24 { "00–23" } else { "01–12" };

            let header = div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(dim::S2))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(dim::S2))
                        .child(
                            div()
                                .text_color(t.ink)
                                .hud_type(HudType::Sub)
                                .child(tr::pick_alarm()),
                        )
                        .children(tr::secondary(|| {
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::EnMicro)
                                .child("TIME PICKER · ALARM")
                        })),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(dim::S2))
                        .child(
                            HudOption::new("picker-mode-12", tr::ampm())
                                .compact()
                                .on(!a.mode24)
                                .theme(t)
                                .track_focus(&self.alarm_mode_focus[0])
                                .accessibility_id("picker-mode-12")
                                .on_click(cx.listener(|f, _, _, cx| {
                                    f.picker.alarm.mode24 = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            HudOption::new("picker-mode-24", tr::clock24())
                                .compact()
                                .on(a.mode24)
                                .theme(t)
                                .track_focus(&self.alarm_mode_focus[1])
                                .accessibility_id("picker-mode-24")
                                .on_click(cx.listener(|f, _, _, cx| {
                                    f.picker.alarm.mode24 = true;
                                    cx.notify();
                                })),
                        ),
                );

            let ampm = (!a.mode24).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(dim::S2))
                    .pb(px(dim::S5))
                    .child(
                        HudOption::new("picker-am", tr::am())
                            .compact()
                            .on(!a.is_pm())
                            .theme(t)
                            .track_focus(&self.alarm_ampm_focus[0])
                            .accessibility_id("picker-am")
                            .on_click(cx.listener(|f, _, _, cx| {
                                f.picker.alarm.set_pm(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        HudOption::new("picker-pm", tr::pm())
                            .compact()
                            .on(a.is_pm())
                            .theme(t)
                            .track_focus(&self.alarm_ampm_focus[1])
                            .accessibility_id("picker-pm")
                            .on_click(cx.listener(|f, _, _, cx| {
                                f.picker.alarm.set_pm(true);
                                cx.notify();
                            })),
                    )
            });

            let h_wheel = self.render_wheel(
                "picker-ah",
                tr::hour_short(),
                h_range,
                hp,
                hc,
                hn,
                &self.wheel_focus[0],
                |f, d, _, cx| {
                    f.picker.alarm.step_hour(d);
                    cx.notify();
                },
                window,
                cx,
            );
            let m_wheel = self.render_wheel(
                "picker-am",
                tr::minute_short(),
                "00–59",
                mp,
                mc,
                mn,
                &self.wheel_focus[1],
                |f, d, _, cx| {
                    f.picker.alarm.step_min(d);
                    cx.notify();
                },
                window,
                cx,
            );

            let wheels = div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(dim::S4))
                .children(ampm)
                .child(h_wheel)
                .child(
                    div()
                        .pb(px(dim::S5))
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Title)
                        .child(":"),
                )
                .child(m_wheel);

            let footer = div()
                .pt(px(dim::S2))
                .border_t_1()
                .border_color(t.line)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(dim::S3))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(24.))
                        .px(px(dim::S2))
                        .border_2()
                        .border_color(t.ink_soft)
                        .rounded(px(dim::RADIUS))
                        .child(div().size(px(8.)).bg(t.ink))
                        .child(
                            div()
                                .id("picker-preview")
                                .accessibility_id("picker-preview")
                                .text_color(t.ink)
                                .hud_type(HudType::Caption)
                                .child(preview),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(dim::S3))
                        .child(
                            HudButton::new("picker-cancel", tr::cancel(), "ESC")
                                .small()
                                .theme(t)
                                .track_focus(&self.picker_cancel_focus)
                                .accessibility_id("picker-cancel")
                                .on_click(cx.listener(|f, _, w, cx| f.cancel_picker(w, cx))),
                        )
                        .child(
                            HudButton::new("picker-apply", tr::apply(), "APPLY")
                                .small()
                                .go()
                                .theme(t)
                                .track_focus(&self.picker_apply_focus)
                                .accessibility_id("picker-apply")
                                .on_click(cx.listener(|f, _, w, cx| f.apply_picker(w, cx))),
                        ),
                );

            pop = pop
                .child(header)
                .child(wheels)
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(tr::alarm_help()),
                )
                .child(footer);
        } else {
            let d = self.picker.duration;
            let total = d.total_secs();
            let valid = d.is_valid();
            let preview = d.format();
            let (hp, hn) = super::picker::DurationDraft::prev_next(d.hours, 24);
            let (mp, mn) = super::picker::DurationDraft::prev_next(d.mins, 60);
            let (sp, sn) = super::picker::DurationDraft::prev_next(d.secs, 60);

            let header = div()
                .flex()
                .items_center()
                .gap(px(dim::S2))
                .child(
                    div()
                        .text_color(t.ink)
                        .hud_type(HudType::Sub)
                        .child(tr::pick_duration()),
                )
                .children(tr::secondary(|| {
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::EnMicro)
                        .child("TIME PICKER · DURATION")
                }))
                .child(
                    div()
                        .ml_auto()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(24.))
                        .px(px(dim::S2))
                        .border_2()
                        .border_color(t.ink_soft)
                        .rounded(px(dim::RADIUS))
                        .child(div().size(px(8.)).bg(t.ink))
                        .child(
                            div()
                                .id("picker-preview")
                                .accessibility_id("picker-preview")
                                .text_color(t.ink)
                                .hud_type(HudType::Caption)
                                .child(preview),
                        ),
                );

            let presets = div().flex().flex_wrap().gap(px(dim::S2)).children(
                DURATION_PRESETS
                    .iter()
                    .zip(tr::presets().split(" / "))
                    .enumerate()
                    .map(|(i, (secs, lbl))| {
                        let secs = *secs;
                        HudPresetChip::new(("picker-pre", i), lbl)
                            .on(total == secs)
                            .theme(t)
                            .track_focus(&self.preset_focus[i])
                            .accessibility_id(format!("picker-preset-{secs}"))
                            .on_click(cx.listener(move |f, _, _, cx| {
                                f.picker.duration = super::picker::DurationDraft::from_secs(secs);
                                cx.notify();
                            }))
                    }),
            );

            let h_wheel = self.render_wheel(
                "picker-dh",
                tr::hour_short(),
                "00–23",
                hp,
                d.hours,
                hn,
                &self.wheel_focus[0],
                |f, delta, _, cx| {
                    f.picker.duration.step_hours(delta);
                    cx.notify();
                },
                window,
                cx,
            );
            let m_wheel = self.render_wheel(
                "picker-dm",
                tr::minute_short(),
                "00–59",
                mp,
                d.mins,
                mn,
                &self.wheel_focus[1],
                |f, delta, _, cx| {
                    f.picker.duration.step_mins(delta);
                    cx.notify();
                },
                window,
                cx,
            );
            let s_wheel = self.render_wheel(
                "picker-ds",
                tr::second_short(),
                "00–59",
                sp,
                d.secs,
                sn,
                &self.wheel_focus[2],
                |f, delta, _, cx| {
                    f.picker.duration.step_secs(delta);
                    cx.notify();
                },
                window,
                cx,
            );

            let colon = || {
                div()
                    .pb(px(dim::S5))
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Title)
                    .child(":")
            };

            let wheels = div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(dim::S3))
                .child(h_wheel)
                .child(colon())
                .child(m_wheel)
                .child(colon())
                .child(s_wheel);

            let footer = div()
                .pt(px(dim::S2))
                .border_t_1()
                .border_color(t.line)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(dim::S3))
                .child(if valid {
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::EnMicro)
                        .child("DRAFT · APPLY TO COMMIT")
                        .into_any_element()
                } else {
                    div()
                        .id("picker-zero-err")
                        .role(Role::Alert)
                        .accessibility_id("picker-zero-err")
                        .aria_label(tr::choose_seconds())
                        .text_color(t.danger)
                        .hud_type(HudType::Caption)
                        .child(tr::choose_seconds())
                        .into_any_element()
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(dim::S3))
                        .child(
                            HudButton::new("picker-cancel", tr::cancel(), "ESC")
                                .small()
                                .theme(t)
                                .track_focus(&self.picker_cancel_focus)
                                .accessibility_id("picker-cancel")
                                .on_click(cx.listener(|f, _, w, cx| f.cancel_picker(w, cx))),
                        )
                        .child(
                            HudButton::new("picker-apply", tr::apply(), "APPLY")
                                .small()
                                .go()
                                .disabled(!valid)
                                .theme(t)
                                .track_focus(&self.picker_apply_focus)
                                .accessibility_id("picker-apply")
                                .on_click(cx.listener(|f, _, w, cx| f.apply_picker(w, cx))),
                        ),
                );

            pop = pop
                .child(header)
                .child(presets)
                .child(wheels)
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(tr::duration_help()),
                )
                .child(footer);
        }

        pop
    }
}

// ───── 설정 대화상자 (UC-16, N12 요구 2) ─────

fn alert_monitor(kn: &KindNotify, reduce: bool) -> Div {
    use super::overlays::EdgeGlowView;
    let t = HudTheme::normal();
    let red = kn.alert.effective_screen() == AlertScreen::Red;
    let max = red && kn.alert.tone == AlertTone::Code102;
    let ink = if red { t.danger } else { t.ink };
    let tag = |label: &'static str| {
        div()
            .px(px(6.))
            .bg(t.ground)
            .border_1()
            .border_color(ink)
            .text_color(ink)
            .hud_type(HudType::Note)
            .child(label)
    };
    div()
        .absolute()
        .right(px(12.))
        .top(px(64.))
        .w(px(208.))
        .h(px(117.))
        .bg(t.board)
        .border_1()
        .border_color(t.line_sub)
        .overflow_hidden()
        .flex()
        .justify_center()
        .items_center()
        .when(red || kn.uses(NotifyMethod::EdgeGlow), |d| {
            let layer = div().absolute().inset_0().child(if max {
                EdgeGlowView::code102(208., 117., 0, true, None).into_any_element()
            } else {
                EdgeGlowView::layer(red, 1., true).into_any_element()
            });
            if reduce {
                d.child(layer)
            } else {
                d.child(layer.with_animation(
                    ("alert-monitor", usize::from(red) + usize::from(max)),
                    Animation::new(Duration::from_secs(2)).with_max_fps(15.),
                    |d, phase| d.opacity(0.75 + 0.25 * (phase * std::f32::consts::TAU).cos()),
                ))
            }
        })
        .when(kn.uses(NotifyMethod::Banner), |d| {
            d.child(tag(tr::banner()).absolute().top(px(5.)))
        })
        .when(kn.uses(NotifyMethod::AppPopup), |d| {
            d.child(
                div()
                    .relative()
                    .bg(t.ground)
                    .border_1()
                    .border_color(ink)
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .items_center()
                    .py(px(6.))
                    .px(px(12.))
                    .child(hazard(3., 7., ink).w(px(66.)).h(px(5.)))
                    .child(seg7("00:00", 14., ink))
                    .child(div().text_color(ink).hud_type(HudType::Note).child(if max {
                        "CODE:102"
                    } else if red {
                        tr::red_alert()
                    } else {
                        tr::popup()
                    })),
            )
        })
        .when(kn.uses(NotifyMethod::OsToast), |d| {
            d.child(tag(tr::os()).absolute().bottom(px(5.)).right(px(6.)))
        })
        .when(
            !red && kn.alert.effective_screen() == AlertScreen::Channels && kn.methods.is_empty(),
            |d| {
                d.child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(tr::no_channels()),
                )
            },
        )
}

struct AlertEditor {
    sound: FocusHandle,
    preview: FocusHandle,
    choices: [FocusHandle; 10],
    methods: [FocusHandle; 4],
    preview_serial: Rc<std::cell::Cell<usize>>,
}

impl AlertEditor {
    fn new(cx: &mut App) -> Self {
        Self {
            sound: cx.focus_handle().tab_stop(true),
            preview: cx.focus_handle().tab_stop(true),
            choices: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            methods: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            preview_serial: Default::default(),
        }
    }

    fn focus_order(&self, style: AlertStyle, out: &mut Vec<FocusHandle>) {
        out.push(self.sound.clone());
        out.push(self.preview.clone());
        out.extend(self.choices.iter().cloned());
        if style.effective_screen() == AlertScreen::Channels {
            out.extend(self.methods.iter().cloned());
        }
    }

    fn panel<V: 'static>(
        &self,
        kind: ScheduleKind,
        kn: &KindNotify,
        form: bool,
        edit: impl Fn(&mut V) -> &mut KindNotify + Copy + 'static,
        cx: &Context<V>,
    ) -> Div {
        let t = HudTheme::normal();
        let slug = SoundCue::from(kind).slug();
        let prefix = if form {
            "form-notify".to_string()
        } else {
            format!("settings-notify-{slug}")
        };
        let sound_id = if form {
            "form-notify-sound".to_string()
        } else {
            format!("settings-sound-{slug}")
        };
        let preview_id = if form {
            "form-notify-preview".to_string()
        } else {
            format!("settings-preview-{slug}")
        };
        let style = kn.alert;
        let screen = style.effective_screen();
        let red = screen == AlertScreen::Red;
        let cue = SoundCue::for_timer(kind, style.tone);
        let serial = self.preview_serial.clone();
        let overlay = if red { t.danger } else { t.done };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(dim::S2))
            .child(
                HudToggle::new("alert-sound", tr::sound())
                    .checked(kn.sound)
                    .theme(t)
                    .track_focus(&self.sound)
                    .accessibility_id(sound_id)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let k = edit(v);
                        k.sound = !k.sound;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(
                        HudButton::new("alert-preview", tr::preview(), "TEST")
                            .small()
                            .theme(t)
                            .track_focus(&self.preview)
                            .accessibility_id(preview_id)
                            .aria_label(tr::preview_sound(match style.tone {
                                AlertTone::Ding => tr::ding(),
                                AlertTone::Standard => tr::standard_tone(),
                                AlertTone::Code102 => tr::max_alert(),
                            }))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                sound::preview(cue, style.volume);
                                serial.set(serial.get().wrapping_add(1));
                                cx.notify();
                            })),
                    )
                    .when(!cx.reduce_motion() && self.preview_serial.get() > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(6.))
                                .right(px(6.))
                                .bottom(px(4.))
                                .h(px(3.))
                                .child(cue_sweep(cue, self.preview_serial.get(), overlay)),
                        )
                    }),
            );

        let mut panel = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(dim::S2))
            .p(px(dim::S3))
            .border_1()
            .rounded(px(dim::RADIUS))
            .border_color(if red { t.danger } else { t.line_sub })
            .relative()
            .child(header)
            .when(!form, |d| d.child(alert_monitor(kn, cx.reduce_motion())));
        let tone = |tone| AlertStyle { tone, ..style };
        let volume = |volume| AlertStyle { volume, ..style };
        let display = |screen| AlertStyle { screen, ..style };
        let options = [
            ("ding", tr::ding(), tone(AlertTone::Ding)),
            ("standard", tr::standard_tone(), tone(AlertTone::Standard)),
            ("code102", tr::max_alert(), tone(AlertTone::Code102)),
            ("low", tr::volume_low(), volume(Volume::Low)),
            ("normal", tr::volume_normal(), volume(Volume::Normal)),
            ("high", tr::volume_high(), volume(Volume::High)),
            ("auto", tr::screen_auto(), display(AlertScreen::Auto)),
            ("popup", tr::popup_only(), display(AlertScreen::Popup)),
            ("red", tr::red_alert(), display(AlertScreen::Red)),
            (
                "channels",
                tr::pick_channels(),
                display(AlertScreen::Channels),
            ),
        ];
        for (label, range) in [
            (tr::tone_label(), 0..3),
            (tr::volume_label(), 3..6),
            (tr::screen_label(), 6..10),
        ] {
            let choices = range.map(|idx| {
                let (key, name, next) = options[idx];
                let ink = if key == "code102" {
                    t.amber
                } else if key == "red" {
                    t.danger
                } else {
                    t.done
                };
                HudOption::new(("alert-choice", idx), name)
                    .compact()
                    .language(tr::lang())
                    .on(style == next)
                    .theme(if style == next {
                        HudTheme { ink_base: ink, ..t }
                    } else {
                        t
                    })
                    .track_focus(&self.choices[idx])
                    .accessibility_id(format!("{prefix}-{key}"))
                    .aria_label(format!("{label} · {name}"))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        // 같은 최대 단계를 다시 눌러도 전체 화면으로 복귀한다.
                        let mut next = next;
                        if key == "code102" {
                            next.screen = AlertScreen::Auto;
                        }
                        if style != next {
                            edit(v).alert = next;
                            cx.notify();
                        }
                    }))
            });
            panel = panel.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(dim::S2))
                    .child(
                        div()
                            .w(px(56.))
                            .flex_none()
                            .pt(px(7.))
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Caption)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .gap(px(dim::S1))
                            .children(choices),
                    ),
            );
        }
        if screen == AlertScreen::Channels {
            let methods = notify_methods()
                .into_iter()
                .enumerate()
                .map(|(mi, (m, label, key))| {
                    let id = if form {
                        format!("form-notify-method-{key}")
                    } else {
                        format!("{prefix}-{key}")
                    };
                    HudOption::new(("alert-method", mi), label)
                        .compact()
                        .on(kn.methods.contains(&m))
                        .theme(t)
                        .track_focus(&self.methods[mi])
                        .accessibility_id(id)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let set = &mut edit(v).methods;
                            if !set.remove(&m) {
                                set.insert(m);
                            }
                            cx.notify();
                        }))
                });
            panel = panel.child(div().flex().flex_wrap().gap(px(dim::S1)).children(methods));
        }
        let hint = match screen {
            AlertScreen::Red if cue == SoundCue::Code102 && kn.sound => tr::code102_hold(),
            AlertScreen::Red if cue == SoundCue::Code102 => tr::code102_silent(),
            AlertScreen::Popup if cue == SoundCue::Code102 && kn.sound => tr::code102_once(),
            AlertScreen::Red => tr::alert_until_close(),
            AlertScreen::Popup => tr::popup_once(),
            _ if kn.methods.is_empty() && !kn.sound => tr::notify_off(),
            _ => return panel,
        };
        panel.child(
            div()
                .text_color(if red { t.danger } else { t.ink_soft })
                .hud_type(HudType::Note)
                .child(hint),
        )
    }
}

pub struct SettingsDialogView {
    draft: Settings,
    load_error: Option<String>,
    save_error: Option<String>,
    language_focus: [FocusHandle; 4],
    close_focus: [FocusHandle; 2],
    reuse_focus: FocusHandle,
    auto_approval_focus: FocusHandle,
    selected_kind: usize,
    kind_focus: [FocusHandle; 3],
    alert_editor: AlertEditor,
    preview_focus: [FocusHandle; 2],
    last_preview: Option<(SoundCue, usize)>,
    guide_focus: FocusHandle,
    cancel_focus: FocusHandle,
    save_focus: FocusHandle,
    // 작동 모드(NET-02). 판정은 `mode::verdict`/`mode::switch`가 하고 이 화면은 보여 주기만 한다.
    home: PathBuf,
    mode_state: Result<(Mode, mode::State), String>,
    mode_refresh: Option<Task<()>>,
    mode_pick: Mode,
    /// 서버 이탈 확인 단계가 열려 있다.
    mode_confirm: bool,
    mode_msg: Option<(bool, String)>,
    mode_focus: [FocusHandle; 3],
    mode_apply_focus: FocusHandle,
    mode_confirm_focus: [FocusHandle; 2],
}

const MODES: [(Mode, &str); 3] = [
    (Mode::Local, "local"),
    (Mode::Client, "client"),
    (Mode::Server, "server"),
];

/// 선택한 모드 카드 아래에 보여 줄 안내(거부 사유 또는 서버 이탈 확인 안내). 적용할 수 있으면 없다.
fn mode_reason(v: Verdict, s: &mode::State) -> Option<String> {
    match v {
        Verdict::Current | Verdict::Allowed => None,
        Verdict::ConfirmServerStop => Some(tr::mode_needs_confirm().into()),
        Verdict::Rejected(r) => Some(tr::mode_reject(r, s.pending)),
    }
}

fn mode_save_hint(verdict: Verdict, pick: Mode, saved: Mode) -> Option<(bool, String)> {
    // 전환이 거부되면 비활성화된 적용 버튼 대신 mode_reason의 해결 방법을 유지한다.
    (!matches!(verdict, Verdict::Rejected(_))).then(|| {
        (
            false,
            tr::mode_unapplied(tr::mode_name(pick), tr::mode_name(saved)),
        )
    })
}

fn notify_methods() -> [(NotifyMethod, &'static str, &'static str); 4] {
    [
        (NotifyMethod::Banner, tr::banner(), "banner"),
        (NotifyMethod::EdgeGlow, tr::edge(), "edge_glow"),
        (NotifyMethod::OsToast, tr::os(), "os_toast"),
        (NotifyMethod::AppPopup, tr::popup(), "app_popup"),
    ]
}

impl SettingsDialogView {
    pub fn new(
        loaded: settings::Loaded,
        home: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mode_state = mode::snapshot(home, &loaded);
        let mode_pick = mode_state.as_ref().map_or(Mode::Local, |(saved, _)| *saved);
        // 관제창에서 중지한 경우에도 열려 있는 설정의 저장 모드·판정을 갱신한다.
        cx.observe_global::<Runtime>(|v, cx| {
            if cx.global::<Runtime>().switching {
                v.mode_confirm = false;
                v.mode_msg = None;
            } else {
                v.refresh_mode(cx);
            }
            cx.notify();
        })
        .detach();
        let close_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let reuse_focus = cx.focus_handle().tab_stop(true);
        let auto_approval_focus = cx.focus_handle().tab_stop(true);
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let save_focus = cx.focus_handle().tab_stop(true);

        cancel_focus.focus(window, cx);
        let cf = cancel_focus.clone();
        window.on_next_frame(move |w, cx| cf.focus(w, cx));

        SettingsDialogView {
            draft: loaded.settings,
            language_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            load_error: loaded.error,
            save_error: None,
            close_focus,
            reuse_focus,
            auto_approval_focus,
            selected_kind: 0,
            kind_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            alert_editor: AlertEditor::new(cx),
            preview_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            last_preview: None,
            guide_focus: cx.focus_handle().tab_stop(true),
            cancel_focus,
            save_focus,
            home: home.to_path_buf(),
            mode_state,
            mode_refresh: None,
            mode_pick,
            mode_confirm: false,
            mode_msg: None,
            mode_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            mode_apply_focus: cx.focus_handle().tab_stop(true),
            mode_confirm_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        }
    }

    pub fn cancel_focus(&self) -> &FocusHandle {
        &self.cancel_focus
    }

    pub fn save_focus(&self) -> &FocusHandle {
        &self.save_focus
    }

    pub fn guide_focus(&self) -> &FocusHandle {
        &self.guide_focus
    }

    pub fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        let mut out = Vec::with_capacity(30);
        out.extend(self.language_focus.iter().cloned());
        out.extend(self.kind_focus.iter().cloned());
        self.alert_editor
            .focus_order(self.kind_ref(self.selected_kind).alert, &mut out);
        out.extend(self.preview_focus.iter().cloned());
        out.extend(self.close_focus.iter().cloned());
        out.push(self.reuse_focus.clone());
        out.push(self.auto_approval_focus.clone());
        let switching = cx.global::<Runtime>().switching;
        if self.mode_state.is_ok() && !switching {
            out.extend(self.mode_focus.iter().cloned());
            if self.mode_confirm {
                out.extend(self.mode_confirm_focus.iter().cloned());
            } else if self.mode_apply_enabled() {
                out.push(self.mode_apply_focus.clone());
            }
        }
        out.push(self.guide_focus.clone());
        out.push(self.cancel_focus.clone());
        if !switching {
            out.push(self.save_focus.clone());
        }
        out
    }

    /// 작동 모드 영역: 켜진 모드·저장된 모드, 카드 3개, 거부 사유, 적용(서버 이탈은 확인 단계).
    fn mode_section(&self, t: &HudTheme, cx: &Context<Self>) -> Div {
        let t = *t;
        let mut sec = div().w_full().flex().flex_col().gap(px(dim::S2)).child(
            div()
                .flex()
                .items_baseline()
                .gap(px(dim::S2))
                .child(
                    div()
                        .text_color(t.ink)
                        .hud_type(HudType::Sub)
                        .child(tr::mode_title()),
                )
                .children(tr::secondary(|| {
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::EnMicro)
                        .child("OPERATING MODE")
                })),
        );
        let (saved, state) = match &self.mode_state {
            Ok(s) => *s,
            Err(e) => return sec.child(error_caption(&tr::mode_load_failed(e), &t)),
        };
        let runtime = cx.global::<Runtime>();
        let active = runtime.active();
        let verdict = mode::verdict(&state, self.mode_pick);
        sec = sec.child(
            div()
                .text_color(t.ink)
                .hud_type(HudType::Ui)
                .child(tr::mode_status(tr::mode_name(active), tr::mode_name(saved))),
        );
        if active != saved && state.mode == saved {
            sec = sec.child(
                div()
                    .text_color(t.amber)
                    .hud_type(HudType::Note)
                    .child(tr::mode_restart()),
            );
        }
        let cards = MODES.into_iter().enumerate().map(|(i, (m, slug))| {
            let rejected = matches!(mode::verdict(&state, m), Verdict::Rejected(_));
            let picked = self.mode_pick == m;
            let name = tr::mode_name(m);
            let tags = div()
                .flex()
                .items_baseline()
                .gap(px(dim::S2))
                .children(tr::secondary(|| {
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::EnMicro)
                        .child(tr::mode_caption(m))
                }))
                .when(active == m, |d| {
                    d.child(
                        div()
                            .text_color(t.done)
                            .hud_type(HudType::Note)
                            .child(tr::mode_tag_active()),
                    )
                })
                .when(saved == m, |d| {
                    d.child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::Note)
                            .child(tr::mode_tag_saved()),
                    )
                });
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(dim::S1))
                .px(px(dim::S3))
                .py(px(dim::S2))
                .border_1()
                .border_color(if picked { t.ink } else { t.line_sub })
                .rounded(px(dim::RADIUS))
                .when(rejected, |d| d.opacity(opacity::DISABLED))
                .child(
                    HudOption::new(("settings-mode", i), name)
                        .disabled(runtime.switching)
                        .language(tr::lang())
                        .on(picked)
                        .theme(t)
                        .track_focus(&self.mode_focus[i])
                        .accessibility_id(format!("settings-mode-{slug}"))
                        .aria_label(format!("{name} — {}", tr::mode_desc(m)))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.mode_pick = m;
                            v.mode_confirm = false;
                            v.mode_msg = None;
                            v.refresh_mode(cx);
                            cx.notify();
                        })),
                )
                .child(tags)
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(tr::mode_desc(m)),
                )
        });
        sec = sec.child(div().w_full().flex().gap(px(dim::S2)).children(cards));
        let note = match &self.mode_msg {
            Some((false, text)) => Some((text.clone(), t.danger)),
            Some((true, text)) if saved == self.mode_pick => Some((text.clone(), t.done)),
            _ => mode_reason(verdict, &state).map(|text| {
                let c = if matches!(verdict, Verdict::Rejected(_)) {
                    t.danger
                } else {
                    t.ink_soft
                };
                (text, c)
            }),
        };
        if let Some((text, color)) = note {
            sec = sec.child(
                div()
                    .id("settings-mode-note")
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .text_color(color)
                    .hud_type(HudType::Note)
                    .child(text),
            );
        }
        if self.mode_confirm {
            sec.child(
                div()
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
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(tr::server_stop_q()),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(tr::server_stop_warn(tr::mode_name(self.mode_pick))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(dim::S2))
                                    .child(
                                        HudButton::new(
                                            "settings-mode-confirm-cancel",
                                            tr::cancel(),
                                            "CANCEL",
                                        )
                                        .small()
                                        .theme(t)
                                        .track_focus(&self.mode_confirm_focus[0])
                                        .accessibility_id("settings-mode-confirm-cancel")
                                        .on_click(
                                            cx.listener(|v, _, _, cx| {
                                                v.mode_confirm = false;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        HudButton::new(
                                            "settings-mode-confirm",
                                            tr::server_stop_confirm(),
                                            "CONFIRM",
                                        )
                                        .small()
                                        .danger()
                                        .click_only()
                                        .theme(t)
                                        .track_focus(&self.mode_confirm_focus[1])
                                        .accessibility_id("settings-mode-confirm")
                                        .on_click(
                                            cx.listener(|v, _, _, cx| {
                                                v.mode_switch(true, cx);
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            )
        } else {
            sec.child(
                div().flex().child(
                    HudButton::new("settings-mode-apply", tr::mode_apply(), "APPLY")
                        .small()
                        .disabled(runtime.switching || !self.mode_apply_enabled())
                        .theme(t)
                        .track_focus(&self.mode_apply_focus)
                        .accessibility_id("settings-mode-apply")
                        .on_click(cx.listener(|v, _, w, cx| v.mode_apply(w, cx))),
                ),
            )
        }
    }

    fn mode_verdict(&self) -> Option<Verdict> {
        self.mode_state
            .as_ref()
            .ok()
            .map(|(_, s)| mode::verdict(s, self.mode_pick))
    }

    fn mode_apply_enabled(&self) -> bool {
        self.mode_refresh.is_none()
            && matches!(
                self.mode_verdict(),
                Some(Verdict::Allowed | Verdict::ConfirmServerStop)
            )
    }

    /// 적용 버튼. 서버 이탈이면 먼저 확인 단계를 연다. 규칙·저장은 `mode::switch`만 거친다.
    fn mode_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode_refresh.is_some() || cx.global::<Runtime>().switching {
            return;
        }
        match self.mode_verdict() {
            Some(Verdict::Allowed) => self.mode_switch(false, cx),
            Some(Verdict::ConfirmServerStop) => {
                self.mode_confirm = true;
                self.mode_msg = None;
                let f = self.mode_confirm_focus[0].clone();
                window.on_next_frame(move |w, cx| f.focus(w, cx));
                cx.notify();
            }
            _ => {}
        }
    }

    fn refresh_mode(&mut self, cx: &mut Context<Self>) {
        let home = self.home.clone();
        let job = cx.background_spawn(async move { mode::snapshot(&home, &settings::load(&home)) });
        self.mode_refresh = Some(cx.spawn(async move |this, cx| {
            let state = job.await;
            let _ = this.update(cx, |v, cx| {
                let saved = |s: &Result<(Mode, mode::State), String>| s.as_ref().ok().map(|s| s.0);
                v.mode_pick = follow_saved_mode(v.mode_pick, saved(&v.mode_state), saved(&state));
                v.mode_state = state;
                v.mode_refresh = None;
                cx.notify();
            });
        }));
    }

    fn mode_switch(&mut self, server_stop_ack: bool, cx: &mut Context<Self>) {
        let Some(job) = runtime::switch_mode(self.mode_pick, server_stop_ack, cx) else {
            return;
        };
        self.mode_confirm = false;
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.mode_msg = Some(match result {
                    Ok(m) => (true, tr::mode_applied(tr::mode_name(m))),
                    Err(SwitchError::Rejected(r, pending)) => (false, tr::mode_reject(r, pending)),
                    Err(SwitchError::Storage(e)) => (false, tr::mode_save_failed(e)),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// `settings::save` 원자적 저장. 성공 시 저장된 `Settings`를 돌려준다.
    pub fn save(&mut self, dir: &std::path::Path, cx: &mut Context<Self>) -> Option<Settings> {
        if cx.global::<Runtime>().switching {
            return None;
        }
        // 작동 모드(`mode::switch`)와 가이드 완료 기록은 다른 곳에서 바뀐다. 이 저장이 되돌리지 않게 디스크 값을 따른다.
        let on_disk = settings::load(dir);
        if on_disk.error.is_none() {
            self.draft.mode = on_disk.settings.mode;
            self.draft.guide_seen = on_disk.settings.guide_seen.clone();
        }
        let disk_mode = on_disk
            .error
            .is_none()
            .then(|| settings::effective_mode(dir, &on_disk).0);
        let shown = self.mode_state.as_ref().ok().map(|s| s.0);
        if let Some(saved) = unapplied_mode(self.mode_pick, shown, disk_mode) {
            self.mode_confirm = false;
            self.mode_msg = self
                .mode_verdict()
                .and_then(|verdict| mode_save_hint(verdict, self.mode_pick, saved));
            self.refresh_mode(cx);
            cx.notify();
            return None;
        }
        match settings::save(dir, &self.draft) {
            Ok(()) => {
                self.save_error = None;
                Some(self.draft.clone())
            }
            Err(e) => {
                self.save_error = Some(tr::save_error(e));
                cx.notify();
                None
            }
        }
    }

    fn kind_mut(&mut self, idx: usize) -> &mut KindNotify {
        match idx {
            0 => &mut self.draft.notify.countdown,
            1 => &mut self.draft.notify.interval,
            _ => &mut self.draft.notify.alarm,
        }
    }

    fn kind_ref(&self, idx: usize) -> &KindNotify {
        match idx {
            0 => &self.draft.notify.countdown,
            1 => &self.draft.notify.interval,
            _ => &self.draft.notify.alarm,
        }
    }
}

// 미리 듣기와 경보에 같은 길이의 신호를 그린다. 출력 장치의 재생 여부와는 무관하다.
fn cue_sweep(cue: SoundCue, serial: usize, color: gpui::Hsla) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(div().h_full().bg(color).with_animation(
            ("cue-sweep", serial),
            Animation::new(Duration::from_millis(cue.duration_ms().into())).with_max_fps(30.),
            |d, phase| d.w(relative(phase)).opacity(1. - phase.powi(4)),
        ))
}

impl Render for SettingsDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let preview = |idx: usize, ko: &str, cue: SoundCue| {
            div()
                .flex_none()
                .occlude()
                .relative()
                .child(
                    HudButton::new(("settings-preview", idx), tr::preview(), "TEST")
                        .small()
                        .theme(t)
                        .track_focus(&self.preview_focus[idx])
                        .accessibility_id(format!("settings-preview-{}", cue.slug()))
                        .aria_label(tr::preview_sound(ko))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            sound::preview(cue, Volume::Normal);
                            let serial = v.last_preview.map_or(0, |(_, n)| n.wrapping_add(1));
                            v.last_preview = Some((cue, serial));
                            cx.notify();
                        })),
                )
                .when_some(
                    self.last_preview.filter(|(c, _)| *c == cue),
                    |d, (_, serial)| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(6.))
                                .right(px(6.))
                                .bottom(px(4.))
                                .h(px(3.))
                                .child(cue_sweep(cue, serial, t.done)),
                        )
                    },
                )
        };
        let kinds = [
            (ScheduleKind::Countdown, tr::countdown()),
            (ScheduleKind::Interval, tr::interval()),
            (ScheduleKind::Alarm, tr::alarm()),
        ];
        let ki = self.selected_kind;
        let kind_tabs = kinds.into_iter().enumerate().map(|(i, (kind, label))| {
            HudOption::new(("settings-kind", i), label)
                .language(tr::lang())
                .on(i == ki)
                .theme(t)
                .track_focus(&self.kind_focus[i])
                .accessibility_id(format!("settings-kind-{}", SoundCue::from(kind).slug()))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.selected_kind = i;
                    cx.notify();
                }))
        });
        let editor = self.alert_editor.panel(
            kinds[ki].0,
            self.kind_ref(ki),
            false,
            move |v: &mut Self| v.kind_mut(ki),
            cx,
        );
        let other_cues = [
            (0, tr::failure_sound(), SoundCue::Failed),
            (1, tr::approval_sound(), SoundCue::Approval),
        ]
        .into_iter()
        .map(|(idx, ko, cue)| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_between()
                .px(px(dim::S3))
                .py(px(dim::S2))
                .border_1()
                .border_color(t.line_sub)
                .rounded(px(dim::RADIUS))
                .child(div().text_color(t.ink).hud_type(HudType::Label).child(ko))
                .child(preview(idx, ko, cue))
        });

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(dim::S3))
            // 손상된 settings.json 경고 띠
            .when_some(self.load_error.as_deref(), |d, err| {
                d.child(
                    div()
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
                                        .child(tr::corrupt()),
                                )
                                .child(
                                    div()
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::CodeSm)
                                        .child(mixed(tr::diagnostic(err), HudType::CodeSm)),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(dim::S2))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_baseline()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(tr::language()),
                            )
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("LANGUAGE")
                            })),
                    )
                    .children(tr::LANGUAGES.into_iter().enumerate().map(
                        |(i, (language, code, label))| {
                            HudOption::new(("set-lang", i), label)
                                .language(language)
                                .on(self.draft.language == language)
                                .theme(t)
                                .track_focus(&self.language_focus[i])
                                .accessibility_id(format!("settings-lang-{code}"))
                                .aria_label(label)
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.draft.language = language;
                                    cx.notify();
                                }))
                        },
                    )),
            )
            // 종류별 발화 알림
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(dim::S2))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(tr::by_kind()),
                            )
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("NOTIFY BY KIND")
                            }))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(tr::muted_hint()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(dim::S2))
                            .children(kind_tabs),
                    )
                    .child(editor)
                    .child(div().w_full().flex().gap(px(dim::S2)).children(other_cues))
                    .child(
                        div()
                            .pt(px(dim::S1))
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(tr::notify_hint()),
                    ),
            )
            // 1. 창 닫기(×) 동작
            .child(
                div()
                    .w_full()
                    .pb(px(dim::S3))
                    .border_b_1()
                    .border_color(t.line)
                    .flex()
                    .flex_col()
                    .gap(px(dim::S2))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(tr::on_close()),
                            )
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("CLOSE ACTION")
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(dim::S2))
                            .child(
                                HudOption::new("set-close-tray", tr::hide_to_tray())
                                    .on(self.draft.close_action == CloseAction::Tray)
                                    .theme(t)
                                    .track_focus(&self.close_focus[0])
                                    .accessibility_id("settings-close-tray")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.draft.close_action = CloseAction::Tray;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                HudOption::new("set-close-quit", tr::exit_app())
                                    .on(self.draft.close_action == CloseAction::Quit)
                                    .theme(t)
                                    .track_focus(&self.close_focus[1])
                                    .accessibility_id("settings-close-quit")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.draft.close_action = CloseAction::Quit;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(tr::close_hint()),
                    ),
            )
            // 2. 끝난 타이머 재사용
            .child(
                div()
                    .w_full()
                    .pb(px(dim::S3))
                    .border_b_1()
                    .border_color(t.line)
                    .flex()
                    .flex_col()
                    .gap(px(dim::S2))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(tr::reuse_finished()),
                            )
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("REUSE FINISHED")
                            })),
                    )
                    .child(
                        HudToggle::new("set-reuse", tr::reuse_label())
                            .checked(self.draft.reuse_finished)
                            .theme(t)
                            .track_focus(&self.reuse_focus)
                            .accessibility_id("settings-reuse-toggle")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.draft.reuse_finished = !v.draft.reuse_finished;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(tr::reuse_hint()),
                    ),
            )
            // 3. 외부 명령 승인 자동 팝업 (N14 · UC-24)
            .child(
                div()
                    .w_full()
                    .pb(px(dim::S3))
                    .border_b_1()
                    .border_color(t.line)
                    .flex()
                    .flex_col()
                    .gap(px(dim::S2))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(tr::approval_popup()),
                            )
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("AUTO APPROVAL POPUP")
                            })),
                    )
                    .child(
                        HudToggle::new("set-auto-approval-popup", tr::popup_label())
                            .checked(self.draft.auto_approval_popup)
                            .theme(t)
                            .track_focus(&self.auto_approval_focus)
                            .accessibility_id("settings-auto-approval-popup")
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.draft.auto_approval_popup = !v.draft.auto_approval_popup;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(tr::popup_hint()),
                    ),
            )
            .child(self.mode_section(&t, cx))
            .when_some(self.save_error.as_deref(), |d, err| {
                d.child(error_caption(err, &t))
            })
    }
}

// ───── 명령 승인 대화상자 (UC-05) ─────

pub struct ApproveState {
    pub id: String,
    pub title: String,
    pub schedule: kanseito::schedule::Schedule,
    pub spec: CommandSpec,
    pub snapshot: ApproveSnapshot,
    pub store_dir: PathBuf,
    pub reject_focus: FocusHandle,
    pub close_focus: FocusHandle,
    pub ok_focus: FocusHandle,
}

impl ApproveState {
    pub fn new(
        id: String,
        timer: &Timer,
        spec: CommandSpec,
        store_dir: PathBuf,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        // F12: 대화상자를 연 시점의 명령으로 해시를 한 번만 계산해 표시와 승인에 동일 값을 쓴다.
        let snapshot = ApproveSnapshot::from_spec(&spec);
        let reject_focus = cx.focus_handle().tab_stop(true);
        let close_focus = cx.focus_handle().tab_stop(true);
        let ok_focus = cx.focus_handle().tab_stop(true);
        // N5-R1-03: 첫 포커스는 중립 "닫기". 첫 프레임 렌더 직후 AccessKit 노드에도 포커스를 확정한다.
        close_focus.focus(window, cx);
        let cf = close_focus.clone();
        window.on_next_frame(move |w, cx| cf.focus(w, cx));
        ApproveState {
            id,
            title: timer.title.clone(),
            schedule: timer.schedule.clone(),
            spec,
            snapshot,
            store_dir,
            reject_focus,
            close_focus,
            ok_focus,
        }
    }

    pub fn focus_order(&self) -> Vec<FocusHandle> {
        vec![
            self.reject_focus.clone(),
            self.close_focus.clone(),
            self.ok_focus.clone(),
        ]
    }
}

pub fn render_approve_dialog(
    state: &ApproveState,
    on_reject: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_approve: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> HudDialogFrame {
    let t = HudTheme::normal();
    let spec = &state.spec;

    let chars = spec.command.chars().count();
    let lines = spec.command.split('\n').count();

    let what = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap(px(6.))
                .child(
                    div()
                        .text_color(t.ink)
                        .hud_type(HudType::Sub)
                        .child(mixed(state.title.clone(), HudType::Sub)),
                )
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(format!("· {}", model::describe(&state.schedule))),
                ),
        )
        .child(
            div()
                .text_color(t.ink_soft)
                .hud_type(HudType::Note)
                .child(tr::command_intro(chars, lines)),
        );

    // N5-R1-01: 높이 상한(164px) + 상시 스크롤바 + 숨은 문자 \u{XXXX} 빨강 하이라이트.
    let cmd_box = div()
        .w_full()
        .min_w_0()
        .border_2()
        .border_color(t.ink_soft)
        .rounded(px(dim::RADIUS))
        .child(
            div()
                .id("approve-command")
                .w_full()
                .min_w_0()
                .max_h(px(164.))
                .py(px(dim::S2))
                .pl(px(10.))
                .pr(px(18.))
                .child(visible_mono(&spec.command, HudType::Code, &t))
                .overflow_y_scrollbar(),
        );

    // 위치(cwd): 숨은 문자도 동일하게 빨강 하이라이트.
    let cwd_el: AnyElement = match &spec.cwd {
        Some(raw) => div()
            .id("approve-cwd")
            .w_full()
            .min_w_0()
            .max_h(px(48.))
            .pr(px(16.))
            .child(visible_mono(raw, HudType::Code, &t))
            .overflow_y_scrollbar()
            .into_any_element(),
        None => div()
            .w_full()
            .min_w_0()
            .text_color(t.ink)
            .hud_type(HudType::Code)
            .child(mixed(
                tr::data_folder(state.store_dir.display()),
                HudType::Code,
            ))
            .into_any_element(),
    };

    let timeout_val = div()
        .text_color(t.ink)
        .hud_type(HudType::Ui)
        .child(tr::timeout_value(
            model::fmt_secs(spec.timeout_secs.into()).unwrap_or_default(),
            spec.timeout_secs,
        ));

    // SHA-256 64자 전문(대화상자를 연 시점의 해시 = approve_now에 넘기는 값).
    let hash_val = div()
        .id("approve-sha256")
        .w_full()
        .min_w_0()
        .text_color(t.ink)
        .hud_type(HudType::Code)
        .child(state.snapshot.hash_display.clone());

    let f10_warn = div()
        .w_full()
        .pt(px(dim::S2))
        .border_t_1()
        .border_color(t.line)
        .text_color(t.ink_soft)
        .hud_type(HudType::Caption)
        .child(tr::approve_hint());

    let body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(dim::S3))
        .child(what)
        .children(model::command_warning(spec).map(|w| warning_line(w, &t)))
        .child(form_field_row(tr::command(), "COMMAND", false, cmd_box, &t))
        .child(form_field_row(tr::cwd(), "CWD", false, cwd_el, &t))
        .child(form_field_row(
            tr::limit(),
            "TIMEOUT",
            false,
            timeout_val,
            &t,
        ))
        .child(form_field_row(tr::hash(), "SHA-256", false, hash_val, &t))
        .child(f10_warn);

    // N5-R1-03: 거부(삭제)와 승인은 `click_only()`로 Enter·Space 실행을 원천 차단. 첫 포커스는 닫기.
    let actions = vec![
        HudButton::new("approve-reject", tr::reject(), "REJECT")
            .danger()
            .click_only()
            .theme(t)
            .track_focus(&state.reject_focus)
            .accessibility_id("approve-reject")
            .on_click(on_reject)
            .into_any_element(),
        HudButton::new("approve-close", tr::close(), "CLOSE")
            .theme(t)
            .track_focus(&state.close_focus)
            .accessibility_id("approve-close")
            .on_click(on_close)
            .into_any_element(),
        HudButton::new("approve-ok", tr::approve(), "APPROVE")
            .go()
            .click_only()
            .theme(t)
            .track_focus(&state.ok_focus)
            .accessibility_id("approve-ok")
            .on_click(on_approve)
            .into_any_element(),
    ];

    HudDialogFrame::new(
        "approve-dialog",
        tr::approval_required(state.id.to_ascii_uppercase()),
        format!("APPROVAL REQUIRED · {}", state.id.to_ascii_uppercase()),
        640.0,
        body,
    )
    .hazard(true)
    .aria_label(tr::approval())
    .actions(actions)
    .theme(t)
}

// ───── 삭제 확인 대화상자 (UC-07: 거부·삭제 / 일반 삭제) ─────

pub struct DeleteConfirmState {
    pub id: String,
    pub title: String,
    pub from_approve: bool,
    pub cancel_focus: FocusHandle,
    pub ok_focus: FocusHandle,
}

impl DeleteConfirmState {
    pub fn new(
        id: String,
        title: String,
        from_approve: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let ok_focus = cx.focus_handle().tab_stop(true);
        // UC-07: 첫 포커스는 중립 "취소".
        cancel_focus.focus(window, cx);
        let cf = cancel_focus.clone();
        window.on_next_frame(move |w, cx| cf.focus(w, cx));
        DeleteConfirmState {
            id,
            title,
            from_approve,
            cancel_focus,
            ok_focus,
        }
    }

    pub fn focus_order(&self) -> Vec<FocusHandle> {
        vec![self.cancel_focus.clone(), self.ok_focus.clone()]
    }
}

pub fn render_delete_dialog(
    state: &DeleteConfirmState,
    on_cancel: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> HudDialogFrame {
    let t = HudTheme::normal();
    let up = state.id.to_ascii_uppercase();
    let (ko, en, aria, desc) = if state.from_approve {
        (
            tr::reject_delete(&up),
            format!("REJECT AND DELETE · {up}"),
            tr::reject_label().to_owned(),
            tr::reject_hint(),
        )
    } else {
        (
            tr::delete_timer(&up),
            format!("DELETE TIMER · {up}"),
            tr::delete_timer(&up),
            tr::delete_hint(),
        )
    };

    let body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(dim::S3))
        .child(
            div()
                .text_color(t.ink)
                .hud_type(HudType::Sub)
                .child(mixed(state.title.clone(), HudType::Sub)),
        )
        .child(div().text_color(t.ink).hud_type(HudType::Body).child(desc));

    let actions = vec![
        HudButton::new("delete-cancel", tr::cancel(), "CANCEL")
            .theme(t)
            .track_focus(&state.cancel_focus)
            .accessibility_id("delete-cancel")
            .on_click(on_cancel)
            .into_any_element(),
        HudButton::new("delete-ok", tr::delete(), "DELETE")
            .danger()
            .click_only()
            .theme(t)
            .track_focus(&state.ok_focus)
            .accessibility_id("delete-ok")
            .on_click(on_confirm)
            .into_any_element(),
    ];

    HudDialogFrame::new("delete-dialog", ko, en, 480.0, body)
        .hazard(true)
        .aria_label(aria)
        .actions(actions)
        .theme(t)
}

// ───── 완료 비우기 확인 대화상자 (N13 요구 2 · N5-R1-03 포인터 전용 확인) ─────

pub struct ClearDoneConfirmState {
    pub ids: Vec<String>,
    pub counts: ClearDoneCounts,
    pub cancel_focus: FocusHandle,
    pub ok_focus: FocusHandle,
}

impl ClearDoneConfirmState {
    pub fn new(
        ids: Vec<String>,
        counts: ClearDoneCounts,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let ok_focus = cx.focus_handle().tab_stop(true);
        // N5-R1-03: 첫 포커스는 중립 "취소".
        cancel_focus.focus(window, cx);
        let cf = cancel_focus.clone();
        window.on_next_frame(move |w, cx| cf.focus(w, cx));
        ClearDoneConfirmState {
            ids,
            counts,
            cancel_focus,
            ok_focus,
        }
    }

    pub fn focus_order(&self) -> Vec<FocusHandle> {
        vec![self.cancel_focus.clone(), self.ok_focus.clone()]
    }
}

pub fn render_clear_done_dialog(
    state: &ClearDoneConfirmState,
    on_cancel: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> HudDialogFrame {
    let t = HudTheme::normal();
    let c = state.counts;
    let breakdown = tr::clear_counts(c.total, c.command_count, c.notify_count);
    let body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(dim::S3))
        .child(
            div()
                .id("clear-done-summary")
                .role(Role::Status)
                .accessibility_id("clear-done-summary")
                .aria_label(breakdown.clone())
                .text_color(t.ink)
                .hud_type(HudType::Sub)
                .child(breakdown),
        )
        .child(
            div()
                .text_color(t.ink)
                .hud_type(HudType::Body)
                .child(tr::clear_hint()),
        )
        .child(
            div()
                .text_color(t.ink_soft)
                .hud_type(HudType::Note)
                .child(tr::pointer_hint()),
        );

    let actions = vec![
        HudButton::new("clear-done-cancel", tr::cancel(), "CANCEL")
            .theme(t)
            .track_focus(&state.cancel_focus)
            .accessibility_id("clear-done-cancel")
            .on_click(on_cancel)
            .into_any_element(),
        HudButton::new("clear-done-ok", tr::clear_done(), "CLEAR DONE")
            .danger()
            .click_only()
            .theme(t)
            .track_focus(&state.ok_focus)
            .accessibility_id("clear-done-ok")
            .on_click(on_confirm)
            .into_any_element(),
    ];

    HudDialogFrame::new(
        "clear-done-dialog",
        tr::clear_done(),
        "CLEAR COMPLETED ONE-SHOTS",
        520.0,
        body,
    )
    .hazard(c.command_count > 0)
    .aria_label(tr::clear_confirm())
    .actions(actions)
    .theme(t)
}

// ───── 서버 모드 앱 종료 확인 대화상자 (종료하면 서버가 꺼져 기기가 오프라인이 된다) ─────

pub struct QuitConfirmState {
    pub cancel_focus: FocusHandle,
    pub ok_focus: FocusHandle,
}

impl QuitConfirmState {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let ok_focus = cx.focus_handle().tab_stop(true);
        // 첫 포커스는 중립 "취소"(N5-R1-03).
        cancel_focus.focus(window, cx);
        let cf = cancel_focus.clone();
        window.on_next_frame(move |w, cx| cf.focus(w, cx));
        QuitConfirmState {
            cancel_focus,
            ok_focus,
        }
    }

    pub fn focus_order(&self) -> Vec<FocusHandle> {
        vec![self.cancel_focus.clone(), self.ok_focus.clone()]
    }
}

pub fn render_quit_dialog(
    state: &QuitConfirmState,
    on_cancel: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> HudDialogFrame {
    let t = HudTheme::normal();
    let body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(dim::S3))
        .child(
            div()
                .id("quit-server-warn")
                .role(Role::Status)
                .accessibility_id("quit-server-warn")
                .aria_label(tr::quit_server_warn())
                .text_color(t.ink)
                .hud_type(HudType::Body)
                .child(tr::quit_server_warn()),
        )
        .child(
            div()
                .text_color(t.ink_soft)
                .hud_type(HudType::Note)
                .child(tr::pointer_hint()),
        );

    let actions = vec![
        HudButton::new("quit-server-cancel", tr::cancel(), "CANCEL")
            .theme(t)
            .track_focus(&state.cancel_focus)
            .accessibility_id("quit-server-cancel")
            .on_click(on_cancel)
            .into_any_element(),
        HudButton::new(
            "quit-server-ok",
            tr::quit_server_confirm(),
            "STOP SERVER AND QUIT",
        )
        .danger()
        .click_only()
        .theme(t)
        .track_focus(&state.ok_focus)
        .accessibility_id("quit-server-ok")
        .on_click(on_confirm)
        .into_any_element(),
    ];

    HudDialogFrame::new(
        "quit-server-dialog",
        tr::quit_server_q(),
        "QUIT APP · SERVER STOPS",
        520.0,
        body,
    )
    .hazard(true)
    .aria_label(tr::quit_server_q())
    .actions(actions)
    .theme(t)
}

// ───── N14 Option A: 독립 프레임리스 외부 명령 승인 팝업 (`UC-24`, 640×640, 비활성 최상위) ─────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ApprovalPopupMode {
    Review,
    ConfirmReject,
}

#[derive(Clone, Debug)]
pub struct ApprovalPopupItem {
    pub id: String,
    pub title: String,
    pub schedule: kanseito::schedule::Schedule,
    pub spec: CommandSpec,
    pub snapshot: ApproveSnapshot,
    pub store_dir: PathBuf,
}

impl ApprovalPopupItem {
    pub fn from_timer(id: String, timer: &Timer, store_dir: PathBuf) -> Option<Self> {
        let spec = timer.command.clone()?;
        let snapshot = ApproveSnapshot::from_spec(&spec);
        Some(ApprovalPopupItem {
            id,
            title: timer.title.clone(),
            schedule: timer.schedule.clone(),
            spec,
            snapshot,
            store_dir,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalPopupAction {
    Approve,
    RejectConfirm,
    Defer,
}

pub type ApprovalActionFn =
    Rc<dyn Fn(ApprovalPopupAction, &ApprovalPopupItem, &mut Window, &mut App)>;

pub enum PopupError {
    Changed,
    Approval(String),
    Delete(String),
}

pub struct ApprovalPopupView {
    item: ApprovalPopupItem,
    queue_total: usize,
    mode: ApprovalPopupMode,
    error_banner: Option<PopupError>,
    on_action: ApprovalActionFn,
    root_focus: FocusHandle,
    reject_focus: FocusHandle,
    close_focus: FocusHandle,
    ok_focus: FocusHandle,
    reject_cancel_focus: FocusHandle,
    reject_confirm_focus: FocusHandle,
}

impl ApprovalPopupView {
    pub fn new(
        item: ApprovalPopupItem,
        queue_total: usize,
        on_action: ApprovalActionFn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let root_focus = cx.focus_handle();
        let reject_focus = cx.focus_handle().tab_stop(true);
        let close_focus = cx.focus_handle().tab_stop(true);
        let ok_focus = cx.focus_handle().tab_stop(true);
        let reject_cancel_focus = cx.focus_handle().tab_stop(true);
        let reject_confirm_focus = cx.focus_handle().tab_stop(true);
        // Window::focus는 GPUI 내부 포커스만 설정한다(OS 창 활성화·포커스 탈취 없음).
        root_focus.focus(window, cx);
        ApprovalPopupView {
            item,
            queue_total: queue_total.max(1),
            mode: ApprovalPopupMode::Review,
            error_banner: None,
            on_action,
            root_focus,
            reject_focus,
            close_focus,
            ok_focus,
            reject_cancel_focus,
            reject_confirm_focus,
        }
    }

    pub fn item_key(&self) -> (&str, &str) {
        (&self.item.id, &self.item.snapshot.hash.0)
    }

    pub fn queue_total(&self) -> usize {
        self.queue_total
    }

    pub fn has_error_banner(&self) -> bool {
        self.error_banner.is_some()
    }

    pub fn set_item(
        &mut self,
        item: ApprovalPopupItem,
        queue_total: usize,
        cx: &mut Context<Self>,
    ) {
        self.item = item;
        self.queue_total = queue_total.max(1);
        self.mode = ApprovalPopupMode::Review;
        self.error_banner = None;
        cx.notify();
    }

    pub fn set_queue_total(&mut self, queue_total: usize, cx: &mut Context<Self>) {
        let next = queue_total.max(1);
        if self.queue_total != next {
            self.queue_total = next;
            cx.notify();
        }
    }

    pub fn set_error_banner(&mut self, error: PopupError, cx: &mut Context<Self>) {
        self.mode = ApprovalPopupMode::Review;
        self.error_banner = Some(error);
        cx.notify();
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            match self.mode {
                ApprovalPopupMode::ConfirmReject => {
                    self.mode = ApprovalPopupMode::Review;
                    cx.notify();
                }
                ApprovalPopupMode::Review => {
                    let cb = self.on_action.clone();
                    let item = self.item.clone();
                    cb(ApprovalPopupAction::Defer, &item, window, cx);
                }
            }
        }
    }
}

impl Render for ApprovalPopupView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let up_id = self.item.id.to_ascii_uppercase();
        let (title_ko, title_en, aria) = match self.mode {
            ApprovalPopupMode::Review => (
                tr::external_approval(&up_id),
                format!("APPROVAL REQUIRED · {up_id} · EXTERNAL"),
                tr::external_approval(&up_id),
            ),
            ApprovalPopupMode::ConfirmReject => (
                tr::reject_delete(&up_id),
                format!("REJECT AND DELETE · {up_id}"),
                tr::reject_label().to_owned(),
            ),
        };

        let queue_chip = (self.queue_total > 1).then(|| {
            let label = tr::queue(self.queue_total);
            div()
                .id("popup-approve-queue")
                .role(Role::Status)
                .accessibility_id("popup-approve-queue")
                .aria_label(label.clone())
                .flex_none()
                .self_center()
                .mr(px(dim::S2))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(28.))
                .px(px(10.))
                .border_2()
                .border_color(t.amber)
                .rounded(px(dim::RADIUS))
                .child(div().size(px(8.)).flex_none().bg(t.amber))
                .child(
                    div()
                        .text_color(t.amber)
                        .hud_type(HudType::Caption)
                        .whitespace_nowrap()
                        .child(label),
                )
        });

        let head = div()
            .flex_none()
            .flex()
            .items_stretch()
            .border_b_2()
            .border_color(t.ink)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(10.))
                    .pl(px(dim::S4))
                    .pr(px(dim::S2))
                    .child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::Title)
                            .child(title_ko),
                    )
                    .children(tr::secondary(|| {
                        div()
                            .mt(px(3.))
                            .text_color(t.ink_soft)
                            .hud_type(HudType::En)
                            .child(title_en)
                    })),
            )
            .children(queue_chip)
            .child(
                div()
                    .w(px(48.))
                    .flex_none()
                    .flex()
                    .items_stretch()
                    .py(px(10.))
                    .pl(px(10.))
                    .pr(px(dim::S4))
                    .child(hazard(7.0, 14.0, t.danger).w(px(22.)).h_full()),
            );

        let body_content: AnyElement = match self.mode {
            ApprovalPopupMode::Review => {
                let spec = &self.item.spec;
                let chars = spec.command.chars().count();
                let lines = spec.command.split('\n').count();

                let what = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(mixed(self.item.title.clone(), HudType::Sub)),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(tr::external(model::describe(&self.item.schedule))),
                            ),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(tr::command_intro(chars, lines)),
                    );

                let err_band = self.error_banner.as_ref().map(|err| {
                    let (heading, msg) = match err {
                        PopupError::Changed => (tr::changed(), tr::changed_hint().to_owned()),
                        PopupError::Approval(e) => {
                            (tr::approval_failure(), tr::approve_error(tr::diagnostic(e)))
                        }
                        PopupError::Delete(e) => {
                            (tr::delete_failure(), tr::delete_error(tr::diagnostic(e)))
                        }
                    };
                    div()
                        .id("popup-approve-error")
                        .role(Role::Alert)
                        .accessibility_id("popup-approve-error")
                        .aria_label(msg.clone())
                        .w_full()
                        .flex()
                        .items_stretch()
                        .gap(px(dim::S3))
                        .py(px(8.))
                        .pl(px(10.))
                        .pr(px(dim::S3))
                        .border_2()
                        .border_color(t.danger)
                        .rounded(px(dim::RADIUS))
                        .child(hazard(7.0, 14.0, t.danger).w(px(18.)).flex_none())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_color(t.danger)
                                        .hud_type(HudType::Caption)
                                        .child(heading),
                                )
                                .child(
                                    div()
                                        .text_color(t.ink)
                                        .hud_type(HudType::Note)
                                        .child(mixed(msg, HudType::Note)),
                                ),
                        )
                });

                let cmd_box = div()
                    .occlude()
                    .w_full()
                    .min_w_0()
                    .border_2()
                    .border_color(t.ink_soft)
                    .rounded(px(dim::RADIUS))
                    .child(
                        div()
                            .id("popup-approve-command")
                            .w_full()
                            .min_w_0()
                            .max_h(px(164.))
                            .py(px(dim::S2))
                            .pl(px(10.))
                            .pr(px(18.))
                            .child(visible_mono(&spec.command, HudType::Code, &t))
                            .overflow_y_scrollbar(),
                    );

                let cwd_el: AnyElement = match &spec.cwd {
                    Some(raw) => div()
                        .occlude()
                        .id("popup-approve-cwd")
                        .w_full()
                        .min_w_0()
                        .max_h(px(48.))
                        .pr(px(16.))
                        .child(visible_mono(raw, HudType::Code, &t))
                        .overflow_y_scrollbar()
                        .into_any_element(),
                    None => div()
                        .w_full()
                        .min_w_0()
                        .text_color(t.ink)
                        .hud_type(HudType::Code)
                        .child(mixed(
                            tr::data_folder(self.item.store_dir.display()),
                            HudType::Code,
                        ))
                        .into_any_element(),
                };

                let timeout_val =
                    div()
                        .text_color(t.ink)
                        .hud_type(HudType::Ui)
                        .child(tr::timeout_value(
                            model::fmt_secs(spec.timeout_secs.into()).unwrap_or_default(),
                            spec.timeout_secs,
                        ));

                let hash_val = div()
                    .id("popup-approve-sha256")
                    .w_full()
                    .min_w_0()
                    .text_color(t.ink)
                    .hud_type(HudType::Code)
                    .child(self.item.snapshot.hash_display.clone());

                let f10_warn = div()
                    .w_full()
                    .pt(px(dim::S2))
                    .border_t_1()
                    .border_color(t.line)
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Caption)
                    .child(tr::approve_all());

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(dim::S3))
                    .child(what)
                    .children(model::command_warning(spec).map(|w| warning_line(w, &t)))
                    .children(err_band)
                    .child(form_field_row(tr::command(), "COMMAND", false, cmd_box, &t))
                    .child(form_field_row(tr::cwd(), "CWD", false, cwd_el, &t))
                    .child(form_field_row(
                        tr::limit(),
                        "TIMEOUT",
                        false,
                        timeout_val,
                        &t,
                    ))
                    .child(form_field_row(tr::hash(), "SHA-256", false, hash_val, &t))
                    .child(f10_warn)
                    .into_any_element()
            }
            ApprovalPopupMode::ConfirmReject => {
                let cmd_preview = div()
                    .occlude()
                    .w_full()
                    .min_w_0()
                    .border_1()
                    .border_color(t.ink_soft)
                    .rounded(px(dim::RADIUS))
                    .child(
                        div()
                            .id("popup-reject-cmd-preview")
                            .w_full()
                            .min_w_0()
                            .max_h(px(140.))
                            .py(px(dim::S2))
                            .pl(px(10.))
                            .pr(px(18.))
                            .child(visible_mono(&self.item.spec.command, HudType::Code, &t))
                            .overflow_y_scrollbar(),
                    );

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(dim::S3))
                    .child(
                        div()
                            .w_full()
                            .p(px(dim::S4))
                            .border_2()
                            .border_color(t.danger)
                            .rounded(px(dim::RADIUS))
                            .flex()
                            .flex_col()
                            .gap(px(dim::S3))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_baseline()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_color(t.ink)
                                            .hud_type(HudType::Sub)
                                            .child(mixed(self.item.title.clone(), HudType::Sub)),
                                    )
                                    .child(
                                        div().text_color(t.ink_soft).hud_type(HudType::Note).child(
                                            format!("· {}", model::describe(&self.item.schedule)),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Body)
                                    .child(tr::reject_hint()),
                            )
                            .child(cmd_preview),
                    )
                    .into_any_element()
            }
        };

        let body_wrap = div()
            .id("popup-approve-body")
            .occlude()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(dim::S4))
                    .py(px(dim::S3))
                    .child(body_content),
            )
            .overflow_y_scrollbar();

        let (hint_text, buttons): (&'static str, Vec<AnyElement>) = match self.mode {
            ApprovalPopupMode::Review => {
                let on_close = self.on_action.clone();
                let item_close = self.item.clone();
                let on_ok = self.on_action.clone();
                let item_ok = self.item.clone();
                (
                    tr::click_only(),
                    vec![
                        div()
                            .flex_none()
                            .occlude()
                            .child(
                                HudButton::new("popup-approve-reject", tr::reject(), "REJECT")
                                    .danger()
                                    .click_only()
                                    .theme(t)
                                    .track_focus(&self.reject_focus)
                                    .accessibility_id("popup-approve-reject")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.mode = ApprovalPopupMode::ConfirmReject;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                        div()
                            .flex_none()
                            .occlude()
                            .child(
                                HudButton::new("popup-approve-close", tr::close(), "CLOSE")
                                    .theme(t)
                                    .track_focus(&self.close_focus)
                                    .accessibility_id("popup-approve-close")
                                    .on_click(move |_, w, cx| {
                                        on_close(ApprovalPopupAction::Defer, &item_close, w, cx);
                                    }),
                            )
                            .into_any_element(),
                        div()
                            .flex_none()
                            .occlude()
                            .child(
                                HudButton::new("popup-approve-ok", tr::approve(), "APPROVE")
                                    .go()
                                    .click_only()
                                    .theme(t)
                                    .track_focus(&self.ok_focus)
                                    .accessibility_id("popup-approve-ok")
                                    .on_click(move |_, w, cx| {
                                        on_ok(ApprovalPopupAction::Approve, &item_ok, w, cx);
                                    }),
                            )
                            .into_any_element(),
                    ],
                )
            }
            ApprovalPopupMode::ConfirmReject => {
                let on_del = self.on_action.clone();
                let item_del = self.item.clone();
                (
                    tr::delete_only(),
                    vec![
                        div()
                            .flex_none()
                            .occlude()
                            .child(
                                HudButton::new("popup-reject-cancel", tr::cancel(), "CANCEL")
                                    .theme(t)
                                    .track_focus(&self.reject_cancel_focus)
                                    .accessibility_id("popup-reject-cancel")
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.mode = ApprovalPopupMode::Review;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                        div()
                            .flex_none()
                            .occlude()
                            .child(
                                HudButton::new("popup-reject-confirm", tr::delete(), "DELETE")
                                    .danger()
                                    .click_only()
                                    .theme(t)
                                    .track_focus(&self.reject_confirm_focus)
                                    .accessibility_id("popup-reject-confirm")
                                    .on_click(move |_, w, cx| {
                                        on_del(
                                            ApprovalPopupAction::RejectConfirm,
                                            &item_del,
                                            w,
                                            cx,
                                        );
                                    }),
                            )
                            .into_any_element(),
                    ],
                )
            }
        };

        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(dim::S3))
            .pt(px(dim::S2))
            .px(px(dim::S4))
            .pb(px(dim::S3))
            .child(
                div()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Caption)
                    .child(hint_text),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(dim::S3))
                    .children(buttons),
            );

        let root = div()
            .id("popup-approve-root")
            .accessibility_id("popup-approve-root")
            .role(Role::AlertDialog)
            .aria_label(aria)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.ground)
            .text_color(t.ink)
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_key_down))
            // 빈 배경·헤더 드래그 이동(모든 버튼·스크롤 영역은 .occlude() 보호)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(head)
                    .child(body_wrap)
                    .child(footer),
            );
        window_border(root, 2.0, t.ink, dim::RADIUS)
    }
}

// ───── 발화·실패·결과 유실 경보 팝업 (N13 요구 3: HudAlertDialog 356×396, UC-10/11/11b) ─────

pub struct PopupView {
    theme_dir: PathBuf,
    have_gif: [bool; 6],
    notice: Notice,
    dispatch: NotifyDispatch,
    seen_hms: String,
    /// 판정어 3단계 점등(0 → 1(.28) → 2(1.0), 100ms 간격 1회; reduce_motion이면 즉시 2).
    verdict_step: u8,
    /// FAILED 등급 중앙 판 500ms(1Hz) 점멸 토글.
    plate_dim: bool,
    _reveal_task: Option<Task<()>>,
    _blink_task: Option<Task<()>>,
    close_focus: FocusHandle,
}

impl PopupView {
    pub fn new(
        theme_dir: PathBuf,
        have_gif: [bool; 6],
        notice: Notice,
        dispatch: NotifyDispatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let close_focus = cx.focus_handle().tab_stop(true);
        close_focus.focus(window, cx);

        let seen_hms = Zoned::now().strftime("%H:%M:%S").to_string();
        let reduce = cx.reduce_motion();
        let spec = alert_spec(&notice, false);

        let reveal_task = if reduce {
            None
        } else {
            Some(cx.spawn(async move |this, cx| {
                for step in [1u8, 2u8] {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    if this
                        .update(cx, |p, cx| {
                            p.verdict_step = step;
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            }))
        };

        let blink_task = if !reduce && spec.blinks_plate {
            Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if this
                        .update(cx, |p, cx| {
                            p.plate_dim = !p.plate_dim;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }))
        } else {
            None
        };

        PopupView {
            theme_dir,
            have_gif,
            notice,
            dispatch,
            seen_hms,
            verdict_step: if reduce { 2 } else { 0 },
            plate_dim: false,
            _reveal_task: reveal_task,
            _blink_task: blink_task,
            close_focus,
        }
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            window.remove_window();
        }
    }
}

impl Render for PopupView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let red = self.dispatch.red;
        let max = self.dispatch.code102();
        let mut t = HudTheme::pick(red);
        let (close, close_en) = if red {
            t.ink_base = t.danger;
            (tr::alert_stop(), "STOP")
        } else {
            (tr::close(), "CLOSE")
        };
        let raw_gif = match self.notice.kind {
            kanseito::scheduler::NoticeKind::Fired => "fired",
            _ => "failed",
        };
        let has_media = has_state_gif(&self.have_gif, raw_gif);
        let mut spec = alert_spec(&self.notice, has_media);
        if max {
            t.ink = gpui::rgb(0xff9715).into();
            t.ink_base = t.ink;
            spec.plate_ko = tr::emergency_102();
            spec.plate_en = "CODE:102";
            spec.verdict = "EMERGENCY";
        } else if red {
            spec.plate_ko = tr::red_alert();
            spec.plate_en = "RED ALERT";
        }

        let (frame_col, verdict_border, verdict_text) = match spec.severity {
            AlertSeverity::Fired if max => (t.ink, t.danger, t.ink),
            AlertSeverity::Fired if red => (t.danger, t.danger, t.danger),
            AlertSeverity::Fired => (t.ink, t.done, t.done),
            AlertSeverity::Failed => (t.danger, t.danger, t.danger),
            AlertSeverity::Lost => (t.amber, t.amber, t.danger),
        };

        let cue = self
            .dispatch
            .sound_event
            .and_then(|(cue, on)| (on && !cx.reduce_motion()).then_some(cue));
        let verdict_op = match self.verdict_step {
            0 => 0.0,
            1 => opacity::DIM,
            _ => 1.0,
        };

        let kind_tag = match self.notice.schedule_kind {
            Some(ScheduleKind::Countdown) => "ONE-SHOT",
            Some(ScheduleKind::Interval) => "INTERVAL",
            Some(ScheduleKind::Alarm) => "ALARM",
            None => "EVENT",
        };
        let slot_tag = match spec.severity {
            AlertSeverity::Fired if spec.show_media => format!("{kind_tag} · GIF"),
            AlertSeverity::Failed => format!("{kind_tag} · 3/3"),
            _ => kind_tag.to_string(),
        };

        let thumb = if spec.show_media {
            attached_gif_thumb(
                &self.theme_dir,
                &self.have_gif,
                "popup",
                spec.gif_name,
                92.0,
                56.0,
                &t,
            )
        } else {
            None
        };

        let kind_ko = match self.notice.schedule_kind {
            Some(ScheduleKind::Countdown) => tr::one_shot(),
            Some(ScheduleKind::Interval) => tr::interval_timer(),
            Some(ScheduleKind::Alarm) => tr::alarm_timer(),
            None => tr::event(),
        };

        // 구조화 3행 텔레메트리
        let rows: [(&'static str, &'static str, String, bool); 3] = match spec.severity {
            AlertSeverity::Fired => [
                (tr::fired(), "FIRED", self.seen_hms.clone(), false),
                (tr::kind(), "KIND", kind_ko.to_string(), false),
                (
                    if spec.show_media {
                        tr::media()
                    } else {
                        tr::detail()
                    },
                    if spec.show_media { "MEDIA" } else { "DETAIL" },
                    if spec.show_media {
                        format!("{}.gif", spec.gif_name)
                    } else {
                        tr::notice_body(&self.notice).to_owned()
                    },
                    false,
                ),
            ],
            AlertSeverity::Failed => [
                (tr::tries(), "TRIES", tr::exhausted_paused().into(), true),
                (tr::time(), "SEEN", self.seen_hms.clone(), true),
                (
                    tr::detail(),
                    "DETAIL",
                    tr::notice_body(&self.notice).to_owned(),
                    false,
                ),
            ],
            AlertSeverity::Lost => [
                (tr::event_type(), "EVENT", tr::result_lost(kind_ko), false),
                (tr::seen(), "SEEN", self.seen_hms.clone(), false),
                (tr::hint(), "HINT", tr::check_history().into(), false),
            ],
        };

        let message = self.notice.message();
        let count = if message.is_some() && !spec.show_media {
            2
        } else {
            3
        };
        let dl = div()
            .id("popup-body-scroll")
            .occlude()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .pr(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when_some(message, |d, text| {
                        let ty = if red { HudType::Section } else { HudType::Sub };
                        d.child(
                            div()
                                .id("popup-message")
                                .accessibility_id("popup-message")
                                .aria_label(text.to_owned())
                                .w_full()
                                .flex_none()
                                .border_l_4()
                                .border_color(if red { t.danger } else { t.done })
                                .bg(gpui::rgba(if red { 0xff302018 } else { 0x59ffb10e }))
                                .px(px(10.))
                                .py(px(8.))
                                .text_color(t.ink)
                                .hud_type(ty)
                                .child(mixed(text.to_owned(), ty)),
                        )
                    })
                    .children(
                        rows.into_iter()
                            .take(count)
                            .map(|(ko, en, val, is_danger)| {
                                div()
                                    .w_full()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .w(px(76.))
                                            .flex_none()
                                            .flex()
                                            .items_baseline()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::Caption)
                                                    .child(ko),
                                            )
                                            .children(tr::secondary(|| {
                                                div()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::EnMicro)
                                                    .child(en)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(if is_danger { t.danger } else { t.ink })
                                            .hud_type(HudType::Ui)
                                            .child(mixed(val, HudType::Ui)),
                                    )
                            }),
                    ),
            )
            .overflow_y_scrollbar();

        // #10 프레임리스 모따기 이중 테두리 경보창(356×396) + 빈 곳 드래그 + 닫기/스크롤 .occlude()
        div()
            .id("popup-root")
            .accessibility_id("popup-root")
            .role(Role::AlertDialog)
            .aria_label(format!("{} {}", spec.plate_ko, self.notice.title))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.ground)
            .text_color(t.ink)
            .on_key_down(cx.listener(Self::on_key_down))
            // 빈 배경 드래그 이동(#10)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(alert_frame(14.0, 9.0, 5.5, frame_col))
            .child(
                div()
                    .relative()
                    .size_full()
                    .px(px(16.))
                    .pt(px(15.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    // 1. 18px 대칭 45° 해저드 띠 + 중앙 등급 판 + 2px 바
                    .child(mirrored_hazard_band(
                        18.0,
                        6.0,
                        12.0,
                        frame_col,
                        spec.plate_ko,
                        spec.plate_en,
                        self.plate_dim,
                        &t,
                    ))
                    // 2. 타이머 제목 + 슬롯/종류 태그 + 3px 잉크 선
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(t.ink)
                                            .hud_type(HudType::Section)
                                            .child(mixed(
                                                self.notice.title.clone(),
                                                HudType::Section,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::EnMed)
                                            .whitespace_nowrap()
                                            .child(slot_tag),
                                    ),
                            )
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(3.))
                                    .bg(t.ink)
                                    .when_some(cue, |d, cue| {
                                        d.child(cue_sweep(cue, 0, verdict_text))
                                    }),
                            ),
                    )
                    // 3. 부제(트리거 원인)
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .truncate()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Caption)
                            .child(spec.sub_ko_en),
                    )
                    // 4. 박스 판정어 (+ 사용자 미디어 첨부 시에만 92×56 썸네일)
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("popup-verdict")
                                    .accessibility_id("popup-verdict")
                                    .flex_none()
                                    .px(px(12.))
                                    .py(px(4.))
                                    .border(px(dim::BW_VERDICT))
                                    .border_color(verdict_border)
                                    .rounded(px(dim::RADIUS_VERDICT))
                                    .opacity(verdict_op)
                                    .text_color(verdict_text)
                                    .hud_type(HudType::Verdict)
                                    .when(max && spec.show_media, |d| d.text_size(px(34.)))
                                    .whitespace_nowrap()
                                    .child(spec.verdict),
                            )
                            .children(thumb),
                    )
                    // 5. 구조화 텔레메트리 3행
                    .child(dl)
                    // 6. 하단 Esc 안내 + 단일 안전 닫기 버튼(.occlude())
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .flex()
                            .items_end()
                            .justify_between()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .pb(px(4.))
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .border_1()
                                            .border_color(t.ink_soft)
                                            .rounded(px(dim::RADIUS))
                                            .text_color(t.ink)
                                            .hud_type(HudType::EnMed)
                                            .child("Esc"),
                                    )
                                    .child(
                                        div()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::Caption)
                                            .child(tr::close()),
                                    ),
                            )
                            .child(
                                div().flex_none().occlude().child(
                                    HudButton::new("popup-close", close, close_en)
                                        .small()
                                        .theme(t)
                                        .track_focus(&self.close_focus)
                                        .accessibility_id("popup-close")
                                        .on_click(|_, w, _| w.remove_window()),
                                ),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_cards_show_a_pending_rejection_with_the_count_and_the_one_escape() {
        use kanseito::mode::State;
        let client = |pending| State {
            mode: Mode::Client,
            pending,
            ..Default::default()
        };
        let server = State {
            mode: Mode::Server,
            ..Default::default()
        };
        for (language, _, _) in tr::LANGUAGES {
            tr::activate(language);
            let busy = client(3);
            let rejected = mode::verdict(&busy, Mode::Local);
            assert_eq!(mode_save_hint(rejected, Mode::Local, Mode::Client), None);
            assert!(mode_save_hint(Verdict::Allowed, Mode::Local, Mode::Client).is_some());
            let reason = mode_reason(rejected, &busy).unwrap();
            assert!(reason.contains('3'), "{reason}");
            let escape =
                ["관리 연결 폐기", "接続を解除", "移除管理", "Decommission"][language as usize];
            assert!(reason.contains(escape), "{reason}");
            assert_eq!(
                mode_reason(mode::verdict(&client(0), Mode::Server), &client(0)),
                None
            );
            assert_eq!(mode_reason(mode::verdict(&busy, Mode::Client), &busy), None);
            let confirm = mode_reason(mode::verdict(&server, Mode::Local), &server).unwrap();
            assert_eq!(confirm, tr::mode_needs_confirm());
            assert!(
                tr::server_stop_warn(tr::mode_name(Mode::Local))
                    .contains(tr::mode_name(Mode::Local))
            );
        }
        tr::activate(tr::UiLang::Ko);
    }
    use jiff::SignedDuration;
    use kanseito::model::Phase;
    use kanseito::schedule::Schedule;

    fn temp_store(tag: &str) -> (PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!(
            "kanseito-n10c-{tag}-{}-{}",
            std::process::id(),
            Timestamp::now().as_nanosecond()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir).unwrap();
        (dir, store)
    }

    #[test]
    fn approve_now_uses_same_hash_as_displayed_snapshot_and_classifies_all_three_notices() {
        let (dir, store) = temp_store("approve");
        let spec = CommandSpec {
            command: "echo hi".into(),
            cwd: None,
            timeout_secs: 60,
        };
        let now = Timestamp::now();
        let id1 = store
            .add(
                "정기점검",
                Schedule::Interval { secs: 60 },
                Some(spec.clone()),
                now,
            )
            .unwrap();
        let snap1 = ApproveSnapshot::from_spec(&spec);
        assert_eq!(
            snap1
                .hash_display
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>(),
            snap1.hash.0
        );
        let ok = approve_now(&store, &id1, &snap1.hash);
        assert_eq!(ok.tone, NoticeTone::Success);
        assert_eq!(ok.title_ko.as_ref(), "승인됨");
        assert_eq!(ok.title_en.as_ref(), "APPROVED");
        assert!(ok.body.contains("지금부터 활성"));

        // F12: 대화상자를 연 뒤 명령이 바뀌면 stale 해시 승인은 COMMAND CHANGED 오류.
        let id2 = store
            .add(
                "변조",
                Schedule::Interval { secs: 60 },
                Some(spec.clone()),
                now,
            )
            .unwrap();
        let snap2 = ApproveSnapshot::from_spec(&spec);
        let mut changed = spec.clone();
        changed.command = "echo tampered".into();
        store.set_command(&id2, changed, now).unwrap();
        let err = approve_now(&store, &id2, &snap2.hash);
        assert_eq!(err.tone, NoticeTone::Error);
        assert_eq!(err.title_ko.as_ref(), "승인 실패");
        assert_eq!(err.title_en.as_ref(), "COMMAND CHANGED");
        assert!(err.body.contains("명령이 바뀌었습니다"));
        assert_eq!(
            store.get(&id2, now).unwrap().unwrap().state.phase,
            Phase::Pending
        );

        // 지난 회차 단발 타이머 승인 → MISSED 앰버 알림.
        let past = now - SignedDuration::from_secs(120);
        let id3 = store
            .add(
                "지난 단발",
                Schedule::Countdown { secs: 10 },
                Some(spec.clone()),
                past,
            )
            .unwrap();
        let snap3 = ApproveSnapshot::from_spec(&spec);
        let missed = approve_now(&store, &id3, &snap3.hash);
        assert_eq!(missed.tone, NoticeTone::Missed);
        assert_eq!(missed.title_ko.as_ref(), "승인됨 · 지난 회차");
        assert_eq!(missed.title_en.as_ref(), "MISSED");
        assert!(missed.body.contains(tr::missed_message()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn picker_enter_on_cancel_cancels_instead_of_applying() {
        assert_eq!(picker_enter_action(true), PickerEnterAction::Cancel);
        assert_eq!(picker_enter_action(false), PickerEnterAction::Apply);
    }

    #[test]
    fn picker_tab_slots_cover_presets_modes_ampm_and_zero_guard() {
        // Duration (valid): 6 presets + 3 wheels + cancel + apply = 11
        assert_eq!(picker_tab_slot_count(false, false, true), 11);
        // Duration (0s invalid): apply excluded -> 10
        assert_eq!(picker_tab_slot_count(false, false, false), 10);
        // Alarm (12h): 2 mode + 2 am/pm + 2 wheels + cancel + apply = 8
        assert_eq!(picker_tab_slot_count(true, false, true), 8);
        // Alarm (24h): 2 mode + 2 wheels + cancel + apply = 6
        assert_eq!(picker_tab_slot_count(true, true, true), 6);
    }

    #[test]
    fn edit_plan_distinguishes_uc21_notify_only_from_f9_command_reapproval_and_notify_only_timers()
    {
        let (dir, store) = temp_store("edit-plan");
        let now = Timestamp::now();
        let spec = CommandSpec {
            command: "echo hi".into(),
            cwd: None,
            timeout_secs: 30,
        };
        let id = store
            .add(
                "명령 타이머",
                Schedule::Interval { secs: 60 },
                Some(spec.clone()),
                now,
            )
            .unwrap();
        let approved = store.approve(&id, &spec.hash(), &Zoned::now()).unwrap();
        assert_eq!(approved.state.phase, Phase::Active);

        // 1) F9 회귀: 명령·위치·제한·알림 모두 기존과 같아도 명령 편집 저장이면 CommandAndNotify → Pending!
        let f9 = plan_edit_save(&approved, "echo hi", "", "30s", NotifyOverride::default())
            .expect("F9 valid");
        assert_eq!(
            f9,
            EditPlan::CommandAndNotify {
                spec: spec.clone(),
                notify: None,
            }
        );

        // 2) UC-21: 명령·위치·제한 완전 동일 + 알림 오버라이드만 변경 → NotifyOnly → Store::set_notify만 호출, 승인 유지!
        let ov = NotifyOverride {
            sound: Some(false),
            methods: Some([NotifyMethod::Banner, NotifyMethod::EdgeGlow].into()),
            ..Default::default()
        };
        let uc21 =
            plan_edit_save(&approved, "echo hi", "", "30s", ov.clone()).expect("UC-21 valid");
        assert_eq!(uc21, EditPlan::NotifyOnly(ov.clone()));
        let after_notify = store.set_notify(&id, ov.clone(), now).unwrap();
        assert_eq!(after_notify.state.phase, Phase::Active);
        assert_eq!(after_notify.state.approved, approved.state.approved);
        assert_eq!(after_notify.approved_at, approved.approved_at);

        // 3) 명령 변경 + 알림 변경 → CommandAndNotify (재승인 + 알림 동시 반영)
        let both = plan_edit_save(
            &after_notify,
            "echo changed",
            "",
            "30s",
            NotifyOverride::default(),
        )
        .expect("both valid");
        assert_eq!(
            both,
            EditPlan::CommandAndNotify {
                spec: CommandSpec {
                    command: "echo changed".into(),
                    cwd: None,
                    timeout_secs: 30,
                },
                notify: Some(NotifyOverride::default()),
            }
        );

        // 4) F11: 명령 타이머에서 명령을 비우면 알림을 바꿔도 오류
        assert!(plan_edit_save(&approved, "   ", "", "30s", ov.clone()).is_err());

        // 5) 알림 전용 타이머: 명령 비우고 알림 오버라이드만 편집 → NotifyOnly (활성 유지)
        let nid = store
            .add("알림 전용", Schedule::Interval { secs: 60 }, None, now)
            .unwrap();
        let notify_timer = store.get(&nid, now).unwrap().unwrap();
        assert_eq!(
            plan_edit_save(&notify_timer, "", "", "", ov.clone()).unwrap(),
            EditPlan::NotifyOnly(ov.clone())
        );
        // 알림 전용 타이머에 명령을 붙이면 CommandAndNotify (Pending 전환)
        assert!(matches!(
            plan_edit_save(&notify_timer, "echo attach", "", "15s", ov).unwrap(),
            EditPlan::CommandAndNotify { .. }
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn untouched_partial_notify_override_keeps_f9_reapproval_and_toast_uses_saved_state() {
        let (dir, store) = temp_store("partial-override");
        let now = Timestamp::now();
        let spec = CommandSpec {
            command: "echo hi".into(),
            cwd: None,
            timeout_secs: 30,
        };
        let id = store
            .add(
                "부분 오버라이드",
                Schedule::Interval { secs: 60 },
                Some(spec.clone()),
                now,
            )
            .unwrap();
        // settings.rs가 허용하는 부분 오버라이드(소리만 지정, 방식은 종류 기본값).
        let partial = NotifyOverride {
            sound: Some(false),
            methods: None,
            ..Default::default()
        };
        store.set_notify(&id, partial.clone(), now).unwrap();
        let approved = store.approve(&id, &spec.hash(), &Zoned::now()).unwrap();
        assert!(notify_only_kept_approval(&approved));

        // 폼이 그리는 값: 소리 끔 + 종류 기본 방식(OS 알림 + 앱 팝업).
        let shown = KindNotify {
            sound: false,
            ..Default::default()
        };

        // 1) 알림 UI 미조작 저장 → 원본 그대로 → F9(CommandAndNotify, notify 무변경) → 재승인.
        let untouched = form_notify_override(Some(&approved.notify), false, true, &shown);
        assert_eq!(untouched, partial);
        let plan = plan_edit_save(&approved, "echo hi", "", "30s", untouched).unwrap();
        assert_eq!(
            plan,
            EditPlan::CommandAndNotify {
                spec: spec.clone(),
                notify: None,
            }
        );
        let reset = store.set_command(&id, spec.clone(), now).unwrap();
        assert_eq!(reset.state.phase, Phase::Pending);
        // 외부에서 강등된 뒤의 저장 결과로는 승인 유지 토스트를 띄우지 않는다.
        assert!(!notify_only_kept_approval(&reset));

        // 2) 같은 화면에서 알림 UI를 실제로 조작하면(dirty) 명시 오버라이드로 UC-21 NotifyOnly.
        let touched = form_notify_override(Some(&approved.notify), true, true, &shown);
        assert_eq!(
            touched,
            NotifyOverride {
                sound: Some(false),
                methods: Some(shown.methods.clone()),
                alert: Some(shown.alert),
                ..Default::default()
            }
        );
        assert_eq!(
            plan_edit_save(&approved, "echo hi", "", "30s", touched.clone()).unwrap(),
            EditPlan::NotifyOnly(touched)
        );

        // 3) 추가 폼(원본 없음): 기본값 따름이면 빈 오버라이드, 따로 설정이면 명시값.
        assert_eq!(
            form_notify_override(None, false, false, &KindNotify::default()),
            NotifyOverride::default()
        );
        assert_eq!(
            form_notify_override(None, true, true, &KindNotify::default()),
            NotifyOverride {
                sound: Some(true),
                methods: Some(shown.methods.clone()),
                alert: Some(shown.alert),
                ..Default::default()
            }
        );
        // 4) 편집 중 '종류 기본값 따름'으로 되돌리면(dirty) 빈 오버라이드.
        assert_eq!(
            form_notify_override(Some(&partial), true, false, &shown),
            NotifyOverride::default()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
