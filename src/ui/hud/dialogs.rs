//! N10c HUD 대화상자(UC-03/04 추가·편집 폼, UC-05 명령 승인, UC-07 삭제 확인),
//! 앱 안 알림(UC-06 `HudNotice`), 발화·실패·결과 유실 팝업(UC-10/11/11b).

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    Render, Role, ScrollDelta, ScrollEvent, SharedString, Subscription, Task, Window,
    WindowControlArea, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::scroll::ScrollableElement;
use jiff::{Timestamp, Zoned};
use seal_timer::schedule::ScheduleKind;
use seal_timer::scheduler::Notice;
use seal_timer::settings::{
    self, CloseAction, KindDefaults, KindNotify, Methods, NotifyMethod, NotifyOverride, Settings,
};
use seal_timer::store::{CommandSpec, Store, Timer};

use super::super::model::{self, Done, Kind};
use super::super::sound::{self, SoundCue};
use super::fonts::{HudText, HudType};
use super::logic::{
    AlertSeverity, ApproveSnapshot, ClearDoneCounts, FormErrorField, alert_spec,
    kind_default_summary, map_form_error,
};
use super::parts::{
    HudButton, HudDay, HudDialogFrame, HudField, HudIcon, HudIconButton, HudOption, HudPresetChip,
    HudTab, HudToggle, NoticeTone, chamfer_double_frame, hazard, hud_icon, mirrored_hazard_band,
    seg7,
};
use super::picker::{DURATION_PRESETS, PickerSession};
use super::theme::{HudTheme, dim, opacity};
use super::views::{attached_gif_thumb, has_state_gif, visible_mono, warning_line};

pub const MISSED_MSG: &str = "회차가 이미 지나 실행 없이 완료했습니다(missed)";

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
pub fn approve_now(store: &Store, id: &str, shown: &seal_timer::model::Hash) -> NoticeData {
    match store.approve(id, shown, &Zoned::now()) {
        Ok(t) if t.state.approved.as_ref() == Some(shown) => {
            if t.schedule.one_shot() && model::done(&t, &Zoned::now()) == Done::Missed {
                NoticeData::missed("승인됨 · 지난 회차", format!("승인됨. {MISSED_MSG}"))
            } else {
                NoticeData {
                    title_ko: "승인됨".into(),
                    title_en: "APPROVED".into(),
                    body: "승인됨: 지금부터 활성, 다음 회차에 실행됩니다".into(),
                    tone: NoticeTone::Success,
                }
            }
        }
        // F12: 대화상자를 연 뒤 명령·cwd·타임아웃이 바뀌었다.
        Ok(_) => NoticeData::error(
            "승인 실패",
            "COMMAND CHANGED",
            "승인 실패: 대화상자에 표시한 뒤 명령이 바뀌었습니다. 목록에서 새 내용을 확인하고 다시 승인하세요",
        ),
        Err(e) => NoticeData::error("승인 실패", "APPROVE FAILED", format!("승인 실패: {e}")),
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
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::EnMicro)
                        .child(en),
                ),
        )
        .child(div().flex_1().min_w_0().child(content))
}

fn error_caption(msg: &str, t: &HudTheme) -> Div {
    div()
        .mt(px(dim::S1))
        .text_color(t.danger)
        .hud_type(HudType::Caption)
        .child(msg.to_string())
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
) -> Result<EditPlan, String> {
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
                Err("작업 폴더·타임아웃은 명령이 있을 때만".into())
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
    sound: bool,
    methods: &Methods,
) -> NotifyOverride {
    match orig {
        Some(o) if !dirty => o.clone(),
        _ if custom => NotifyOverride {
            sound: Some(sound),
            methods: Some(methods.clone()),
        },
        _ => NotifyOverride::default(),
    }
}

/// UC-21 승인 유지 토스트 판정: `Store::set_notify`가 돌려준 저장 후 타이머가 명령을 갖고
/// 여전히 승인 상태일 때만 참(`N12C-R1-6`).
fn notify_only_kept_approval(saved: &Timer) -> bool {
    saved.command.is_some() && saved.state.approved.is_some()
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
    when: Entity<InputState>,
    command: Entity<TextareaState>,
    cwd: Entity<InputState>,
    timeout: Entity<InputState>,
    kind: Kind,
    days: [bool; 7],
    notify_custom: bool,
    notify_sound: bool,
    notify_methods: Methods,
    /// N12C-R1-6: 알림 UI를 실제로 조작했는지. 아니면 편집 시 원본 `timer.notify`를 그대로 돌려준다.
    notify_dirty: bool,
    error: Option<String>,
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
    notify_sound_focus: FocusHandle,
    notify_method_focus: [FocusHandle; 4],
    cancel_focus: FocusHandle,
    save_focus: FocusHandle,
    _when_sub: Subscription,
}

impl HudFormView {
    pub fn new(
        edit: Option<(String, Timer)>,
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
        let sched_kind = t.map_or(ScheduleKind::Interval, |tm| tm.schedule.kind());
        let orig_notify = t.map(|tm| tm.notify.clone()).unwrap_or_default();
        let notify_custom = !orig_notify.is_empty();
        let resolved_notify = orig_notify.resolve(kind_defaults.for_kind(sched_kind));

        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("예: 물 마시기")
                .default_value(title_val)
        });
        let when = cx.new(|cx| InputState::new(window, cx).placeholder("예: 10m, 1h30m, 30s"));
        let cmd_placeholder = match (editing, c.is_some()) {
            (true, true) => "명령(비울 수 없음). 예: notepad.exe 오늘할일.txt",
            (true, false) => "비우면 알림 전용 유지. 명령을 넣으면 승인 대기로 전환",
            (false, _) => "비우면 알림 전용. 예: notepad.exe 오늘할일.txt",
        };
        let command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(cmd_placeholder)
                .default_value(cmd_val)
        });
        let cwd = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("비우면 데이터 폴더")
                .default_value(cwd_val)
        });
        let timeout = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("비우면 주기(최대 10m)")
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
        let notify_sound_focus = cx.focus_handle().tab_stop(true);
        let notify_method_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let save_focus = cx.focus_handle().tab_stop(true);

        let initial = match (editing, c.is_some()) {
            (true, true) => command.read(cx).focus_handle(cx),
            (true, false) => notify_mode_focus[0].clone(),
            (false, _) => title.read(cx).focus_handle(cx),
        };
        initial.focus(window, cx);

        HudFormView {
            edit,
            kind_defaults,
            title,
            when,
            command,
            cwd,
            timeout,
            kind: Kind::Interval,
            days: [false; 7],
            notify_custom,
            notify_sound: resolved_notify.sound,
            notify_methods: resolved_notify.methods,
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
            notify_sound_focus,
            notify_method_focus,
            cancel_focus,
            save_focus,
            _when_sub: when_sub,
        }
    }

    pub fn edit_id(&self) -> Option<&str> {
        self.edit.as_ref().map(|(id, _)| id.as_str())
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
            self.notify_sound,
            &self.notify_methods,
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
                .as_deref()
                .is_some_and(|e| map_form_error(e) == FormErrorField::When)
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
        out.push(self.command.read(cx).focus_handle(cx));
        out.push(self.cwd.read(cx).focus_handle(cx));
        out.push(self.timeout.read(cx).focus_handle(cx));
        out.extend(self.notify_mode_focus.iter().cloned());
        if self.notify_custom {
            out.push(self.notify_sound_focus.clone());
            out.extend(self.notify_method_focus.iter().cloned());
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
        let ov = self.effective_override();
        let now = Timestamp::now();
        let r: Result<FormSubmitOutcome, String> = match &self.edit {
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
                        })
                        .map_err(|e| e.to_string()),
                    EditPlan::CommandAndNotify { spec, notify } => {
                        store
                            .set_command(id, spec, now)
                            .map_err(|e| e.to_string())?;
                        if let Some(n) = notify {
                            store.set_notify(id, n, now).map_err(|e| e.to_string())?;
                        }
                        Ok(FormSubmitOutcome {
                            id: id.clone(),
                            notify_only_kept_approval: false,
                        })
                    }
                })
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
                    let id = store
                        .add(&title, sched, spec, now)
                        .map_err(|e| e.to_string())?;
                    if !ov.is_empty() {
                        store.set_notify(&id, ov, now).map_err(|e| e.to_string())?;
                    }
                    Ok(FormSubmitOutcome {
                        id,
                        notify_only_kept_approval: false,
                    })
                })
            }
        };
        match r {
            Ok(outcome) => Some(outcome),
            Err(e) => {
                let target = map_form_error(&e);
                let focus_target = match target {
                    FormErrorField::Title => Some(self.title.read(cx).focus_handle(cx)),
                    FormErrorField::When => Some(self.when.read(cx).focus_handle(cx)),
                    FormErrorField::Command => Some(self.command.read(cx).focus_handle(cx)),
                    FormErrorField::Cwd => Some(self.cwd.read(cx).focus_handle(cx)),
                    FormErrorField::Timeout => Some(self.timeout.read(cx).focus_handle(cx)),
                    FormErrorField::General => None,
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
        let err_str = self.error.as_deref();
        let err_target = err_str.map(map_form_error);
        let no_cmd_err = err_str.is_some_and(|e| e.contains("명령이 있을 때만"));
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
                                .child("타이머"),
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
                                        .child(tm.title.clone()),
                                )
                                .child(div().text_color(t.ink_soft).hud_type(HudType::Note).child(
                                    format!(
                                        "· {} · 제목·일정은 바꿀 수 없습니다(삭제 후 다시 추가)",
                                        model::describe(&tm.schedule)
                                    ),
                                )),
                        ),
                );
            }
            None => {
                let kind = self.kind;
                let kinds = [
                    (Kind::Countdown, "한 번", "COUNTDOWN", "form-kind-countdown"),
                    (Kind::Interval, "반복", "INTERVAL", "form-kind-interval"),
                    (Kind::Alarm, "알람", "ALARM", "form-kind-alarm"),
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
                                            f.notify_sound = kn.sound;
                                            f.notify_methods = kn.methods.clone();
                                        }
                                    }
                                    let hint = match k {
                                        Kind::Alarm => "예: 09:30",
                                        _ => "예: 10m, 1h30m, 30s",
                                    };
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
                            Input::new(&self.title).appearance(false),
                        )
                        .bad(title_bad)
                        .focused(title_focused)
                        .accessibility_id("form-title")
                        .aria_label("제목")
                        .theme(t),
                    )
                    .when(title_bad, |d| d.child(error_caption(err_str.unwrap(), &t)));
                body = body.child(form_field_row("제목", "TITLE", true, title_box, &t));

                // 시간 / 간격 / 시각 + 시계 아이콘 시간 피커 버튼(UC-18, UC-18b)
                let (when_ko, when_en, when_hint, picker_aria) = match kind {
                    Kind::Countdown => ("시간", "DURATION", "예: 10m, 1h30m, 30s", "시간 고르기"),
                    Kind::Interval => ("간격", "INTERVAL", "예: 10m, 1h30m, 30s", "시간 고르기"),
                    Kind::Alarm => ("시각", "TIME", "HH:MM, 예: 09:30", "시각 고르기"),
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
                                        Input::new(&self.when).appearance(false),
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
                body = body.child(when_group);

                // 알람 요일 토글
                if kind == Kind::Alarm {
                    let day_btns = div().flex().gap(px(dim::S2)).children(
                        model::DAY_NAMES.iter().enumerate().map(|(i, name)| {
                            let aid = format!("form-day-{}", i + 1);
                            HudDay::new(("form-day", i), *name)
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
                            .child("비우면 다음 그 시각에 한 번"),
                    );
                    body = body.child(form_field_row("요일", "DAYS", true, days_box, &t));
                }
            }
        }

        // 명령
        let cmd_bad = err_target == Some(FormErrorField::Command);
        let cmd_box = div()
            .w_full()
            .child(
                HudField::new(
                    "form-cmd-field",
                    Textarea::new(&self.command).appearance(false),
                )
                .multiline()
                .code()
                .bad(cmd_bad)
                .focused(cmd_focused)
                .accessibility_id("form-command")
                .aria_label("명령")
                .theme(t),
            )
            .when(self.edit.is_none(), |d| {
                d.child(
                    div()
                        .mt(px(dim::S1))
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child("명령을 넣으면 승인 대기로 저장되고, 이 창에서 승인한 뒤에만 실행됩니다."),
                )
            })
            .when(cmd_bad, |d| d.child(error_caption(err_str.unwrap(), &t)));
        body = body.child(form_field_row("명령", "COMMAND", true, cmd_box, &t));

        // 위치 (CWD)
        let cwd_bad = err_target == Some(FormErrorField::Cwd) || (no_cmd_err && cwd_non_empty);
        let cwd_box = div()
            .w_full()
            .child(
                HudField::new("form-cwd-field", Input::new(&self.cwd).appearance(false))
                    .code()
                    .bad(cwd_bad)
                    .focused(cwd_focused)
                    .accessibility_id("form-cwd")
                    .aria_label("위치")
                    .theme(t),
            )
            .when(err_target == Some(FormErrorField::Cwd), |d| {
                d.child(error_caption(err_str.unwrap(), &t))
            });
        body = body.child(form_field_row("위치", "CWD", true, cwd_box, &t));

        // 제한 (TIMEOUT)
        let to_bad =
            err_target == Some(FormErrorField::Timeout) || (no_cmd_err && timeout_non_empty);
        let to_box = div()
            .w_full()
            .child(
                HudField::new(
                    "form-timeout-field",
                    Input::new(&self.timeout).appearance(false),
                )
                .bad(to_bad)
                .focused(timeout_focused)
                .accessibility_id("form-timeout")
                .aria_label("제한")
                .theme(t),
            )
            .when(err_target == Some(FormErrorField::Timeout), |d| {
                d.child(error_caption(err_str.unwrap(), &t))
            });
        body = body.child(form_field_row("제한", "TIMEOUT", true, to_box, &t));

        // 알림 NOTIFY (UC-21 & UC-04 개별 알림 오버라이드)
        let sched_kind = self.active_schedule_kind();
        let base_kn = self.kind_defaults.for_kind(sched_kind);
        let default_summary = kind_default_summary(sched_kind, base_kn);
        let inherit_note = if self.edit.is_none() {
            format!("현재 {default_summary} (timers.json에 notify 키 저장 안 함)")
        } else {
            default_summary
        };
        let is_cmd_edit = self.edit_has_command();
        let notify_modes = div()
            .flex()
            .flex_wrap()
            .gap(px(dim::S2))
            .child(
                HudOption::new("form-notify-inherit", "종류 기본값 따름")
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
                HudOption::new("form-notify-custom", "이 타이머만 따로 설정")
                    .compact()
                    .on(self.notify_custom)
                    .theme(t)
                    .track_focus(&self.notify_mode_focus[1])
                    .accessibility_id("form-notify-custom")
                    .on_click(cx.listener(|f, _, _, cx| {
                        if !f.notify_custom {
                            let kn = f.kind_defaults.for_kind(f.active_schedule_kind());
                            f.notify_sound = kn.sound;
                            f.notify_methods = kn.methods.clone();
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
            let method_opts = NOTIFY_METHODS
                .iter()
                .enumerate()
                .map(|(mi, (m, label, mslug))| {
                    let m = *m;
                    let on = self.notify_methods.contains(&m);
                    HudOption::new(("form-notify-m", mi), *label)
                        .compact()
                        .on(on)
                        .theme(t)
                        .track_focus(&self.notify_method_focus[mi])
                        .accessibility_id(format!("form-notify-method-{mslug}"))
                        .on_click(cx.listener(move |f, _, _, cx| {
                            if !f.notify_methods.remove(&m) {
                                f.notify_methods.insert(m);
                            }
                            f.notify_dirty = true;
                            cx.notify();
                        }))
                });
            let custom_panel = div()
                .id("form-notify-custom-box")
                .accessibility_id("form-notify-custom-box")
                .w_full()
                .p(px(dim::S3))
                .border_1()
                .border_color(t.line_sub)
                .rounded(px(dim::RADIUS))
                .flex()
                .flex_col()
                .gap(px(dim::S2))
                .child(
                    HudToggle::new("form-notify-sound", "소리 켜기")
                        .checked(self.notify_sound)
                        .theme(t)
                        .track_focus(&self.notify_sound_focus)
                        .accessibility_id("form-notify-sound")
                        .on_click(cx.listener(|f, _, _, cx| {
                            f.notify_sound = !f.notify_sound;
                            f.notify_dirty = true;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(dim::S2))
                        .children(method_opts),
                );
            notify_box = notify_box.child(custom_panel);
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
                                .child("알림 설정만 바꿔 저장하면 명령 승인 해시(SHA-256)는 그대로라 재승인 없이 승인이 유지됩니다."),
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
        body = body.child(form_field_row("알림", "NOTIFY", true, notify_box, &t));

        // UC-04 편집: 재승인 경고 상자(F9/F10/F11 + UC-21 알림 전용 변경 예외 명시).
        if let Some((_, tm)) = &self.edit {
            let main_msg = if tm.command.is_some() {
                "명령·위치·제한을 바꿔 저장하면 승인 대기로 돌아갑니다(명령 편집 저장은 내용이 같아도 재승인 필요, 명령은 비울 수 없음). 알림 설정만 바꿀 때는 승인이 유지됩니다(UC-21)."
            } else {
                "알림 설정만 바꿔 저장하면 바로 적용됩니다. 알림 전용 타이머에 명령을 붙이면 승인 대기로 바뀌고 GUI 승인 후 실행됩니다."
            };
            body =
                body.child(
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
                                .child(div().text_color(t.ink_soft).hud_type(HudType::Note).child(
                                    "일시정지 중이던 타이머도 승인하면 바로 활성이 됩니다.",
                                )),
                        ),
                );
        }

        // 일반/저장소 오류 문구
        if err_target == Some(FormErrorField::General)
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
                    .on_click(cx.listener(move |f, _, w, cx| {
                        cb(f, delta, w, cx);
                    }))
                    .child(hud_icon(icon, 14.0, t.ink))
            };

        let win_box = div()
            .id(SharedString::from(format!("{id_prefix}-win")))
            .accessibility_id(SharedString::from(format!("{id_prefix}-win")))
            .aria_label(format!("{label_ko} 휠"))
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
                format!("{label_ko} 1 올리기"),
                1,
                Box::new(up_step),
            ))
            .child(win_box)
            .child(mk_wb(
                "down",
                HudIcon::Down,
                format!("{label_ko} 1 내리기"),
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
                "알람 시각 고르기"
            } else {
                "시간 고르기"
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
                                .child("시각 고르기"),
                        )
                        .child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::EnMicro)
                                .child("TIME PICKER · ALARM"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(dim::S2))
                        .child(
                            HudOption::new("picker-mode-12", "오전·오후")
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
                            HudOption::new("picker-mode-24", "24시간")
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
                        HudOption::new("picker-am", "오전")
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
                        HudOption::new("picker-pm", "오후")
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
                "시",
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
                "분",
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
                            HudButton::new("picker-cancel", "취소", "ESC")
                                .small()
                                .theme(t)
                                .track_focus(&self.picker_cancel_focus)
                                .accessibility_id("picker-cancel")
                                .on_click(cx.listener(|f, _, w, cx| f.cancel_picker(w, cx))),
                        )
                        .child(
                            HudButton::new("picker-apply", "적용", "APPLY")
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
                .child(div().text_color(t.ink_soft).hud_type(HudType::Note).child(
                    "휠·↑↓·▲▼·오전/오후 미리보기 · 적용/Enter 24시간 HH:MM 확정 · 취소/Esc 복원",
                ))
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
                        .child("시간 고르기"),
                )
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::EnMicro)
                        .child("TIME PICKER · DURATION"),
                )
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
                DURATION_PRESETS.iter().enumerate().map(|(i, (lbl, secs))| {
                    let secs = *secs;
                    HudPresetChip::new(("picker-pre", i), *lbl)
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
                "시",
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
                "분",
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
                "초",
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
                        .aria_label("1초 이상 선택")
                        .text_color(t.danger)
                        .hud_type(HudType::Caption)
                        .child("1초 이상 선택")
                        .into_any_element()
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(dim::S3))
                        .child(
                            HudButton::new("picker-cancel", "취소", "ESC")
                                .small()
                                .theme(t)
                                .track_focus(&self.picker_cancel_focus)
                                .accessibility_id("picker-cancel")
                                .on_click(cx.listener(|f, _, w, cx| f.cancel_picker(w, cx))),
                        )
                        .child(
                            HudButton::new("picker-apply", "적용", "APPLY")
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
                .child(div().text_color(t.ink_soft).hud_type(HudType::Note).child(
                    "휠·↑↓·▲▼·프리셋 미리보기 · 적용/Enter 확정(폼 저장 아님) · 취소/Esc 복원",
                ))
                .child(footer);
        }

        pop
    }
}

// ───── 설정 대화상자 (UC-16, N12 요구 2) ─────

pub struct SettingsDialogView {
    draft: Settings,
    load_error: Option<String>,
    save_error: Option<String>,
    close_focus: [FocusHandle; 2],
    reuse_focus: FocusHandle,
    auto_approval_focus: FocusHandle,
    sound_focus: [FocusHandle; 3],
    method_focus: [[FocusHandle; 4]; 3],
    preview_focus: [FocusHandle; 5],
    cancel_focus: FocusHandle,
    save_focus: FocusHandle,
}

const NOTIFY_METHODS: [(NotifyMethod, &str, &str); 4] = [
    (NotifyMethod::Banner, "상단 배너", "banner"),
    (NotifyMethod::EdgeGlow, "테두리 빛", "edge_glow"),
    (NotifyMethod::OsToast, "OS 알림", "os_toast"),
    (NotifyMethod::AppPopup, "앱 팝업", "app_popup"),
];

impl SettingsDialogView {
    pub fn new(
        current: Settings,
        load_error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let close_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let reuse_focus = cx.focus_handle().tab_stop(true);
        let auto_approval_focus = cx.focus_handle().tab_stop(true);
        let sound_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let method_focus =
            std::array::from_fn(|_| std::array::from_fn(|_| cx.focus_handle().tab_stop(true)));
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let save_focus = cx.focus_handle().tab_stop(true);

        cancel_focus.focus(window, cx);
        let cf = cancel_focus.clone();
        window.on_next_frame(move |w, cx| cf.focus(w, cx));

        SettingsDialogView {
            draft: current,
            load_error,
            save_error: None,
            close_focus,
            reuse_focus,
            auto_approval_focus,
            sound_focus,
            method_focus,
            preview_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            cancel_focus,
            save_focus,
        }
    }

    pub fn cancel_focus(&self) -> &FocusHandle {
        &self.cancel_focus
    }

    pub fn save_focus(&self) -> &FocusHandle {
        &self.save_focus
    }

    pub fn focus_order(&self) -> Vec<FocusHandle> {
        let mut out = Vec::with_capacity(26);
        out.extend(self.close_focus.iter().cloned());
        out.push(self.reuse_focus.clone());
        out.push(self.auto_approval_focus.clone());
        for k in 0..3 {
            out.push(self.sound_focus[k].clone());
            out.extend(self.method_focus[k].iter().cloned());
            out.push(self.preview_focus[k].clone());
        }
        out.extend(self.preview_focus[3..].iter().cloned());
        out.push(self.cancel_focus.clone());
        out.push(self.save_focus.clone());
        out
    }

    /// `settings::save` 원자적 저장. 성공 시 저장된 `Settings`를 돌려준다.
    pub fn save(&mut self, dir: &std::path::Path, cx: &mut Context<Self>) -> Option<Settings> {
        match settings::save(dir, &self.draft) {
            Ok(()) => {
                self.save_error = None;
                Some(self.draft.clone())
            }
            Err(e) => {
                self.save_error = Some(format!("설정 저장 실패: {e}"));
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

impl Render for SettingsDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let preview = |idx: usize, ko: &str, cue: SoundCue| {
            div().flex_none().occlude().child(
                HudButton::new(("settings-preview", idx), "미리 듣기", "TEST")
                    .small()
                    .theme(t)
                    .track_focus(&self.preview_focus[idx])
                    .accessibility_id(format!("settings-preview-{}", cue.slug()))
                    .aria_label(format!("{ko} 알림음 미리 듣기"))
                    .on_click(move |_, _, _| sound::preview(cue)),
            )
        };
        let kinds = [
            (0usize, "한 번", "COUNTDOWN", SoundCue::Countdown),
            (1usize, "반복", "INTERVAL", SoundCue::Interval),
            (2usize, "알람", "ALARM", SoundCue::Alarm),
        ];

        let kind_rows = kinds.into_iter().map(|(ki, ko, en, cue)| {
            let slug = cue.slug();
            let kn = self.kind_ref(ki);
            let sound_on = kn.sound;
            let methods = kn.methods.clone();

            let method_opts = NOTIFY_METHODS
                .iter()
                .enumerate()
                .map(|(mi, (m, label, mslug))| {
                    let m = *m;
                    let on = methods.contains(&m);
                    HudOption::new(("set-m", ki * 4 + mi), *label)
                        .compact()
                        .on(on)
                        .theme(t)
                        .track_focus(&self.method_focus[ki][mi])
                        .accessibility_id(format!("settings-notify-{slug}-{mslug}"))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let set = &mut v.kind_mut(ki).methods;
                            if !set.remove(&m) {
                                set.insert(m);
                            }
                            cx.notify();
                        }))
                });

            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(dim::S3))
                .px(px(dim::S3))
                .py(px(dim::S2))
                .border_1()
                .border_color(t.line_sub)
                .rounded(px(dim::RADIUS))
                .child(
                    div()
                        .w(px(96.))
                        .flex_none()
                        .child(div().text_color(t.ink).hud_type(HudType::Label).child(ko))
                        .child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::EnMicro)
                                .child(en),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(dim::S2))
                        .child(
                            HudToggle::new(("set-snd", ki), "소리 켜기")
                                .checked(sound_on)
                                .theme(t)
                                .track_focus(&self.sound_focus[ki])
                                .accessibility_id(format!("settings-sound-{slug}"))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    let k = v.kind_mut(ki);
                                    k.sound = !k.sound;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(dim::S2))
                                .children(method_opts),
                        ),
                )
                .child(preview(ki, ko, cue))
        });
        let other_cues = [
            (3, "명령 실패", SoundCue::Failed),
            (4, "승인 요청", SoundCue::Approval),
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
                                        .child("기존 설정 파일을 읽지 못해 기본값을 표시합니다. 저장하면 손상 파일은 .bad-<ms>로 백업됩니다."),
                                )
                                .child(
                                    div()
                                        .text_color(t.ink_soft)
                                        .hud_type(HudType::CodeSm)
                                        .child(err.to_string()),
                                ),
                        ),
                )
            })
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
                                    .child("창 닫기(×) 동작"),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("CLOSE ACTION"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(dim::S2))
                            .child(
                                HudOption::new("set-close-tray", "트레이로 보내기 (기본)")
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
                                HudOption::new("set-close-quit", "앱 종료")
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
                            .child("헤더 \"닫기\", Alt+F4, macOS 닫기가 모두 이 설정을 따릅니다(트레이 숨김 시 미니 바는 열리지 않음). 헤더 \"접기\"는 항상 상단 미니 바로 접고, 헤더·트레이 \"종료\"는 늘 앱 전체를 끕니다."),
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
                                    .child("끝난 타이머"),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("REUSE FINISHED"),
                            ),
                    )
                    .child(
                        HudToggle::new(
                            "set-reuse",
                            "끝난 단발 타이머·알람에 \"다시 시작\" 버튼 표시 (기본 켜짐)",
                        )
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
                            .child("끄면 완료 보드·끝난 행에서 \"다시 시작\" 버튼을 숨깁니다. 명령이 달린 타이머는 재사용 시 승인 대기로 돌아갑니다."),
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
                                    .child("외부 명령 승인"),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("AUTO APPROVAL POPUP"),
                            ),
                    )
                    .child(
                        HudToggle::new(
                            "set-auto-approval-popup",
                            "외부 CLI·MCP 명령 등록 시 승인 팝업 자동 열기",
                        )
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
                            .child("끄면 자동 팝업을 띄우지 않으며, 메인 창 목록의 \"승인…\" 버튼으로 수동 승인은 계속할 수 있습니다(기본 켜짐 · UC-24)."),
                    ),
            )
            // 4. 종류별 발화 알림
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
                                    .child("종류별 발화 알림"),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("NOTIFY BY KIND"),
                            )
                            .child(div().flex_1())
                            .child(div().text_color(t.ink_soft).hud_type(HudType::Note)
                                .child("소리를 꺼도 미리 들을 수 있습니다.")),
                    )
                    .child(div().flex().flex_col().gap(px(dim::S2)).children(kind_rows))
                    .child(div().w_full().flex().gap(px(dim::S2)).children(other_cues))
                    .child(
                        div()
                            .pt(px(dim::S1))
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child("초기 기본값: 세 종류 모두 소리 켬 · OS 알림 + 앱 팝업. 실패 정지·결과 유실은 늘 앱 팝업, 놓침(missed)은 늘 OS 알림 + 완료 보드(변경 불가). Enter로 저장하지 않음(Esc = 취소)."),
                    ),
            )
            .when_some(self.save_error.as_deref(), |d, err| {
                d.child(error_caption(err, &t))
            })
    }
}

// ───── 명령 승인 대화상자 (UC-05) ─────

pub struct ApproveState {
    pub id: String,
    pub title: String,
    pub schedule_desc: String,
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
            schedule_desc: model::describe(&timer.schedule),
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
                        .child(state.title.clone()),
                )
                .child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(format!("· {}", state.schedule_desc)),
                ),
        )
        .child(
            div()
                .text_color(t.ink_soft)
                .hud_type(HudType::Note)
                .child(format!(
                    "아래 명령을 이 내용 그대로 실행합니다. 총 {chars}자 · {lines}줄 — 스크롤해서 끝까지 확인하세요."
                )),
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
            .child(format!("(데이터 폴더) {}", state.store_dir.display()))
            .into_any_element(),
    };

    let timeout_val = div().text_color(t.ink).hud_type(HudType::Ui).child(format!(
        "{} ({}초)",
        model::fmt_secs(spec.timeout_secs.into()).unwrap_or_default(),
        spec.timeout_secs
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
        .child(
            "승인하면 바로 활성이 되어 다음 회차부터 실행됩니다. 일시정지였던 타이머도 풀립니다. \
             이 창을 연 뒤 명령이 바뀌면 승인은 실패합니다.",
        );

    let body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(dim::S3))
        .child(what)
        .children(model::command_warning(spec).map(|w| warning_line(w, &t)))
        .child(form_field_row("명령", "COMMAND", false, cmd_box, &t))
        .child(form_field_row("위치", "CWD", false, cwd_el, &t))
        .child(form_field_row("제한", "TIMEOUT", false, timeout_val, &t))
        .child(form_field_row("해시", "SHA-256", false, hash_val, &t))
        .child(f10_warn);

    // N5-R1-03: 거부(삭제)와 승인은 `click_only()`로 Enter·Space 실행을 원천 차단. 첫 포커스는 닫기.
    let actions = vec![
        HudButton::new("approve-reject", "거부(삭제)…", "REJECT")
            .danger()
            .click_only()
            .theme(t)
            .track_focus(&state.reject_focus)
            .accessibility_id("approve-reject")
            .on_click(on_reject)
            .into_any_element(),
        HudButton::new("approve-close", "닫기", "CLOSE")
            .theme(t)
            .track_focus(&state.close_focus)
            .accessibility_id("approve-close")
            .on_click(on_close)
            .into_any_element(),
        HudButton::new("approve-ok", "승인", "APPROVE")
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
        "승인요청",
        format!("APPROVAL REQUIRED · {}", state.id.to_ascii_uppercase()),
        640.0,
        body,
    )
    .hazard(true)
    .aria_label("명령 승인")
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
            "거부·삭제",
            format!("REJECT AND DELETE · {up}"),
            "거부하고 삭제",
            "이 명령을 승인하지 않고 타이머를 삭제합니다. 되돌릴 수 없습니다.",
        )
    } else {
        (
            "삭제",
            format!("DELETE TIMER · {up}"),
            "타이머 삭제",
            "타이머를 삭제합니다. 실행 중인 명령은 끝까지 돌고 결과는 이력에 남습니다.",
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
                .child(state.title.clone()),
        )
        .child(div().text_color(t.ink).hud_type(HudType::Body).child(desc));

    let actions = vec![
        HudButton::new("delete-cancel", "취소", "CANCEL")
            .theme(t)
            .track_focus(&state.cancel_focus)
            .accessibility_id("delete-cancel")
            .on_click(on_cancel)
            .into_any_element(),
        HudButton::new("delete-ok", "삭제", "DELETE")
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
    let breakdown = format!(
        "총 {}건 삭제 대상: 완료된 명령 타이머 {}건 · 알림 전용 타이머 {}건",
        c.total, c.command_count, c.notify_count
    );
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
                .child(
                    "완료된 단발 타이머만 삭제합니다. 실행 중·승인 대기·일시정지·놓침(MISSED) 타이머는 건드리지 않으며 실행 이력 기록은 남습니다.",
                ),
        )
        .child(
            div()
                .text_color(t.ink_soft)
                .hud_type(HudType::Note)
                .child("안전 확인: Enter·Space 키로는 실행되지 않으며, 마우스 클릭으로만 확정됩니다."),
        );

    let actions = vec![
        HudButton::new("clear-done-cancel", "취소", "CANCEL")
            .theme(t)
            .track_focus(&state.cancel_focus)
            .accessibility_id("clear-done-cancel")
            .on_click(on_cancel)
            .into_any_element(),
        HudButton::new("clear-done-ok", "완료 비우기", "CLEAR DONE")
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
        "완료 비우기",
        "CLEAR COMPLETED ONE-SHOTS",
        520.0,
        body,
    )
    .hazard(c.command_count > 0)
    .aria_label("완료 비우기 확인")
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
    pub schedule_desc: String,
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
            schedule_desc: model::describe(&timer.schedule),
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

pub struct ApprovalPopupView {
    item: ApprovalPopupItem,
    queue_total: usize,
    mode: ApprovalPopupMode,
    error_banner: Option<(SharedString, SharedString)>,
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

    pub fn set_error_banner(
        &mut self,
        heading: impl Into<SharedString>,
        msg: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.mode = ApprovalPopupMode::Review;
        self.error_banner = Some((heading.into(), msg.into()));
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
                "승인요청",
                format!("APPROVAL REQUIRED · {up_id} · EXTERNAL"),
                "외부 명령 승인 요청",
            ),
            ApprovalPopupMode::ConfirmReject => (
                "거부·삭제",
                format!("REJECT AND DELETE · {up_id}"),
                "거부하고 삭제",
            ),
        };

        let queue_chip = (self.queue_total > 1).then(|| {
            let label = format!("대기 중 1 / {}", self.queue_total);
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
                    .child(
                        div()
                            .mt(px(3.))
                            .text_color(t.ink_soft)
                            .hud_type(HudType::En)
                            .child(title_en),
                    ),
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
                                    .child(self.item.title.clone()),
                            )
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(format!("· {} · 외부 등록", self.item.schedule_desc)),
                            ),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(format!(
                                "아래 명령을 이 내용 그대로 실행합니다. 총 {chars}자 · {lines}줄 — 스크롤해서 끝까지 확인하세요."
                            )),
                    );

                let err_band = self.error_banner.as_ref().map(|(heading, msg)| {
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
                                        .child(heading.clone()),
                                )
                                .child(
                                    div()
                                        .text_color(t.ink)
                                        .hud_type(HudType::Note)
                                        .child(msg.clone()),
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
                        .child(format!("(데이터 폴더) {}", self.item.store_dir.display()))
                        .into_any_element(),
                };

                let timeout_val = div().text_color(t.ink).hud_type(HudType::Ui).child(format!(
                    "{} ({}초)",
                    model::fmt_secs(spec.timeout_secs.into()).unwrap_or_default(),
                    spec.timeout_secs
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
                    .child(
                        "승인은 명령·위치·제한시간 전체에 적용됩니다. 승인하면 바로 활성이 되어 다음 회차부터 실행됩니다(일시정지 해제). \
                         이 창을 연 뒤 명령이 바뀌면 승인은 실패합니다.",
                    );

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(dim::S3))
                    .child(what)
                    .children(model::command_warning(spec).map(|w| warning_line(w, &t)))
                    .children(err_band)
                    .child(form_field_row("명령", "COMMAND", false, cmd_box, &t))
                    .child(form_field_row("위치", "CWD", false, cwd_el, &t))
                    .child(form_field_row("제한", "TIMEOUT", false, timeout_val, &t))
                    .child(form_field_row("해시", "SHA-256", false, hash_val, &t))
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
                                            .child(self.item.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::Note)
                                            .child(format!("· {}", self.item.schedule_desc)),
                                    ),
                            )
                            .child(div().text_color(t.ink).hud_type(HudType::Body).child(
                                "이 명령을 승인하지 않고 타이머를 삭제합니다. 되돌릴 수 없습니다.",
                            ))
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
                    "포인터 클릭 전용 · Enter/Space 차단",
                    vec![
                        div()
                            .flex_none()
                            .occlude()
                            .child(
                                HudButton::new("popup-approve-reject", "거부(삭제)…", "REJECT")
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
                                HudButton::new("popup-approve-close", "닫기", "CLOSE")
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
                                HudButton::new("popup-approve-ok", "승인", "APPROVE")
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
                    "삭제: 포인터 전용 · Enter/Space 차단",
                    vec![
                        div()
                            .flex_none()
                            .occlude()
                            .child(
                                HudButton::new("popup-reject-cancel", "취소", "CANCEL")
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
                                HudButton::new("popup-reject-confirm", "삭제", "DELETE")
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

        div()
            .id("popup-approve-root")
            .accessibility_id("popup-approve-root")
            .role(Role::AlertDialog)
            .aria_label(aria)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.ground)
            .text_color(t.ink)
            .border_2()
            .border_color(t.ink)
            .rounded(px(dim::RADIUS))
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
            )
    }
}

// ───── 발화·실패·결과 유실 경보 팝업 (N13 요구 3: HudAlertDialog 356×396, UC-10/11/11b) ─────

pub struct PopupView {
    theme_dir: PathBuf,
    have_gif: [bool; 6],
    notice: Notice,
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
        let t = HudTheme::normal();
        let raw_gif = match self.notice.kind {
            seal_timer::scheduler::NoticeKind::Fired => "fired",
            _ => "failed",
        };
        let has_media = has_state_gif(&self.have_gif, raw_gif);
        let spec = alert_spec(&self.notice, has_media);

        let (frame_col, verdict_border, verdict_text) = match spec.severity {
            AlertSeverity::Fired => (t.ink, t.done, t.done),
            AlertSeverity::Failed => (t.danger, t.danger, t.danger),
            AlertSeverity::Lost => (t.amber, t.amber, t.danger),
        };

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
            Some(ScheduleKind::Countdown) => "1회 · 카운트다운",
            Some(ScheduleKind::Interval) => "반복 타이머",
            Some(ScheduleKind::Alarm) => "시각 알람",
            None => "알림 이벤트",
        };

        // 구조화 3행 텔레메트리
        let rows: [(&'static str, &'static str, String, bool); 3] = match spec.severity {
            AlertSeverity::Fired => [
                ("발화", "FIRED", self.seen_hms.clone(), false),
                ("종류", "KIND", kind_ko.to_string(), false),
                (
                    if spec.show_media {
                        "미디어"
                    } else {
                        "내용"
                    },
                    if spec.show_media { "MEDIA" } else { "DETAIL" },
                    if spec.show_media {
                        format!("{}.gif", spec.gif_name)
                    } else {
                        self.notice.body.clone()
                    },
                    false,
                ),
            ],
            AlertSeverity::Failed => [
                ("시도", "TRIES", "3/3 소진 · 일시정지".into(), true),
                ("시각", "SEEN", self.seen_hms.clone(), true),
                ("내용", "DETAIL", self.notice.body.clone(), false),
            ],
            AlertSeverity::Lost => [
                ("유형", "EVENT", format!("{kind_ko} · 결과 유실"), false),
                ("확인", "SEEN", self.seen_hms.clone(), false),
                ("안내", "HINT", "끝난 타이머·이력에서 확인".into(), false),
            ],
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
                    .children(rows.into_iter().map(|(ko, en, val, is_danger)| {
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
                                    .child(
                                        div()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::EnMicro)
                                            .child(en),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(if is_danger { t.danger } else { t.ink })
                                    .hud_type(HudType::Ui)
                                    .child(val),
                            )
                    })),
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
            // 외곽 2px(14px 모따기) + 내곽 1px(3px 안쪽 9px 모따기) 이중 테두리
            .child(
                chamfer_double_frame(14.0, 9.0, 5.5, frame_col)
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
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
                                            .child(self.notice.title.clone()),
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
                            .child(div().w_full().h(px(3.)).bg(t.ink)),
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
                                            .child("닫기"),
                                    ),
                            )
                            .child(
                                div().flex_none().occlude().child(
                                    HudButton::new("popup-close", "닫기", "CLOSE")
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
    use jiff::SignedDuration;
    use seal_timer::model::Phase;
    use seal_timer::schedule::Schedule;

    fn temp_store(tag: &str) -> (PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!(
            "seal-n10c-{tag}-{}-{}",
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
        assert!(missed.body.contains(MISSED_MSG));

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
        };
        store.set_notify(&id, partial.clone(), now).unwrap();
        let approved = store.approve(&id, &spec.hash(), &Zoned::now()).unwrap();
        assert!(notify_only_kept_approval(&approved));

        // 폼이 그리는 값: 소리 끔 + 종류 기본 방식(OS 알림 + 앱 팝업).
        let shown_methods: Methods = [NotifyMethod::OsToast, NotifyMethod::AppPopup].into();

        // 1) 알림 UI 미조작 저장 → 원본 그대로 → F9(CommandAndNotify, notify 무변경) → 재승인.
        let untouched =
            form_notify_override(Some(&approved.notify), false, true, false, &shown_methods);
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
        let touched =
            form_notify_override(Some(&approved.notify), true, true, false, &shown_methods);
        assert_eq!(
            touched,
            NotifyOverride {
                sound: Some(false),
                methods: Some(shown_methods.clone()),
            }
        );
        assert_eq!(
            plan_edit_save(&approved, "echo hi", "", "30s", touched.clone()).unwrap(),
            EditPlan::NotifyOnly(touched)
        );

        // 3) 추가 폼(원본 없음): 기본값 따름이면 빈 오버라이드, 따로 설정이면 명시값.
        assert_eq!(
            form_notify_override(None, false, false, true, &shown_methods),
            NotifyOverride::default()
        );
        assert_eq!(
            form_notify_override(None, true, true, true, &shown_methods),
            NotifyOverride {
                sound: Some(true),
                methods: Some(shown_methods),
            }
        );
        // 4) 편집 중 '종류 기본값 따름'으로 되돌리면(dirty) 빈 오버라이드.
        assert_eq!(
            form_notify_override(Some(&partial), true, false, false, &Methods::new()),
            NotifyOverride::default()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
