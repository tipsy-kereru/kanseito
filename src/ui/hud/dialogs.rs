//! N10c HUD 대화상자(UC-03/04 추가·편집 폼, UC-05 명령 승인, UC-07 삭제 확인),
//! 앱 안 알림(UC-06 `HudNotice`), 발화·실패·결과 유실 팝업(UC-10/11/11b).

use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Render,
    SharedString, Task, Window, div, px,
};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::scroll::ScrollableElement;
use jiff::{Timestamp, Zoned};
use seal_timer::scheduler::Notice;
use seal_timer::store::{CommandSpec, Store, Timer};

use super::super::model::{self, Done, Kind};
use super::fonts::{HudText, HudType};
use super::geom::ChevronSize;
use super::logic::{
    ApproveSnapshot, CHEVRON_STEP_MS, FormErrorField, chevron_stage, chevron_ticks, map_form_error,
    popup_meta,
};
use super::parts::{
    ChevronKind, HudButton, HudDay, HudDialogFrame, HudField, HudTab, NoticeTone, chevron, hazard,
};
use super::theme::{HudTheme, dim};
use super::views::{hud_gif, visible_mono, warning_line};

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

pub struct HudFormView {
    edit: Option<(String, Timer)>,
    title: Entity<InputState>,
    when: Entity<InputState>,
    command: Entity<TextareaState>,
    cwd: Entity<InputState>,
    timeout: Entity<InputState>,
    kind: Kind,
    days: [bool; 7],
    error: Option<String>,
    kind_focus: [FocusHandle; 3],
    day_focus: [FocusHandle; 7],
    cancel_focus: FocusHandle,
    save_focus: FocusHandle,
}

impl HudFormView {
    pub fn new(edit: Option<(String, Timer)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t = edit.as_ref().map(|(_, t)| t);
        let editing = t.is_some();
        let c = t.and_then(|t| t.command.as_ref());
        let title_val = t.map_or(String::new(), |t| t.title.clone());
        let cmd_val = c.map_or(String::new(), |c| c.command.clone());
        let cwd_val = c.and_then(|c| c.cwd.clone()).unwrap_or_default();
        let timeout_val = c.map_or(String::new(), |c| format!("{}s", c.timeout_secs));

        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("예: PP A팀 확인")
                .default_value(title_val)
        });
        let when = cx.new(|cx| InputState::new(window, cx).placeholder("예: 10m, 1h30m, 30s"));
        let command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(if editing {
                    "명령(비울 수 없음). 예: orca terminal send ..."
                } else {
                    "비우면 알림 전용. 예: orca terminal send ..."
                })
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

        let kind_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let day_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let save_focus = cx.focus_handle().tab_stop(true);

        let initial = if editing {
            command.read(cx).focus_handle(cx)
        } else {
            title.read(cx).focus_handle(cx)
        };
        initial.focus(window, cx);

        HudFormView {
            edit,
            title,
            when,
            command,
            cwd,
            timeout,
            kind: Kind::Interval,
            days: [false; 7],
            error: None,
            kind_focus,
            day_focus,
            cancel_focus,
            save_focus,
        }
    }

    pub fn edit_id(&self) -> Option<&str> {
        self.edit.as_ref().map(|(id, _)| id.as_str())
    }

    pub fn cancel_focus(&self) -> &FocusHandle {
        &self.cancel_focus
    }

    pub fn save_focus(&self) -> &FocusHandle {
        &self.save_focus
    }

    pub fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        let mut out = Vec::with_capacity(16);
        if self.edit.is_none() {
            out.extend(self.kind_focus.iter().cloned());
            out.push(self.title.read(cx).focus_handle(cx));
            out.push(self.when.read(cx).focus_handle(cx));
            if self.kind == Kind::Alarm {
                out.extend(self.day_focus.iter().cloned());
            }
        }
        out.push(self.command.read(cx).focus_handle(cx));
        out.push(self.cwd.read(cx).focus_handle(cx));
        out.push(self.timeout.read(cx).focus_handle(cx));
        out.push(self.cancel_focus.clone());
        out.push(self.save_focus.clone());
        out
    }

    /// 저장에 성공하면 타이머 id. 실패 시 해당 필드에 오류 표시 및 포커스 이동.
    pub fn submit(
        &mut self,
        store: &Store,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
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
                                    f.kind = k;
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

                // 시간 / 간격 / 시각
                let (when_ko, when_en, when_hint) = match kind {
                    Kind::Countdown => ("시간", "DURATION", "예: 10m, 1h30m, 30s"),
                    Kind::Interval => ("간격", "INTERVAL", "예: 10m, 1h30m, 30s"),
                    Kind::Alarm => ("시각", "TIME", "HH:MM, 예: 09:30"),
                };
                let when_bad = err_target == Some(FormErrorField::When);
                let when_box = div()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(dim::S3))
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
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Note)
                                    .child(when_hint),
                            ),
                    )
                    .when(when_bad, |d| d.child(error_caption(err_str.unwrap(), &t)));
                body = body.child(form_field_row(when_ko, when_en, true, when_box, &t));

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

        // UC-04 편집: 재승인 경고 상자(F9/F10/F11).
        if let Some((_, tm)) = &self.edit {
            let main_msg = if tm.command.is_some() {
                "저장하면 승인 대기로 돌아갑니다. 내용이 같아도 다시 승인해야 실행됩니다. 명령은 비울 수 없습니다."
            } else {
                "알림 전용 타이머에 명령을 붙이면 승인 대기로 바뀌고 GUI 승인 후 실행됩니다."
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

// ───── 발화·실패·결과 유실 팝업 (UC-10, UC-11, UC-11b) ─────

const POPUP_CHEVRON_ROWS: usize = 6;

pub struct PopupView {
    theme_dir: PathBuf,
    have_gif: [bool; 6],
    notice: Notice,
    chev_tick: u64,
    chev_task: Option<Task<()>>,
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

        let max_tick = chevron_ticks(POPUP_CHEVRON_ROWS);
        let reduce = cx.reduce_motion();
        let mut view = PopupView {
            theme_dir,
            have_gif,
            notice,
            chev_tick: if reduce { max_tick } else { 0 },
            chev_task: None,
            close_focus,
        };
        if !reduce {
            view.start_chevrons(max_tick, cx);
        }
        view
    }

    fn start_chevrons(&mut self, max_tick: u64, cx: &mut Context<Self>) {
        self.chev_task = Some(cx.spawn(async move |this, cx| {
            for tick in 1..=max_tick {
                cx.background_executor()
                    .timer(Duration::from_millis(CHEVRON_STEP_MS))
                    .await;
                if this
                    .update(cx, |p, cx| {
                        p.chev_tick = tick;
                        if tick >= max_tick {
                            p.chev_task = None;
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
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
        let meta = popup_meta(&self.notice);
        let cap = meta.chevron.cap();

        // 양옆 6단 쉐브론(아래→위 1회 점등, i=0이 맨 아래 y=330, i=5가 맨 위 y=50).
        let mut chevrons = Vec::with_capacity(POPUP_CHEVRON_ROWS * 2);
        for i in 0..POPUP_CHEVRON_ROWS {
            let y = 330.0 - (i as f32) * 56.0;
            let stage = chevron_stage(i, self.chev_tick, cap);
            chevrons.push(div().absolute().left(px(14.)).top(px(y)).child(chevron(
                ChevronSize::Popup,
                true,
                meta.chevron,
                stage,
                &t,
            )));
            chevrons.push(div().absolute().right(px(14.)).top(px(y)).child(chevron(
                ChevronSize::Popup,
                false,
                meta.chevron,
                stage,
                &t,
            )));
        }

        let btn_mt = if meta.chevron == ChevronKind::Done {
            18.0
        } else {
            14.0
        };

        div()
            .id("popup-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.ground)
            .text_color(t.ink)
            .on_key_down(cx.listener(Self::on_key_down))
            .children(chevrons)
            .child(
                div()
                    .absolute()
                    .left(px(72.))
                    .right(px(72.))
                    .top(px(24.))
                    .bottom(px(16.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_start()
                    .child(hud_gif(
                        &self.theme_dir,
                        &self.have_gif,
                        "popup",
                        meta.gif,
                        160.0,
                        &t,
                    ))
                    .child(
                        div()
                            .mt(px(14.))
                            .w_full()
                            .text_center()
                            .text_color(t.ink)
                            .hud_type(HudType::Title)
                            .child(self.notice.title.clone()),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .w_full()
                            .text_center()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::En)
                            .child(meta.subtitle),
                    )
                    .child(
                        div()
                            .mt(px(dim::S2))
                            .w_full()
                            .text_center()
                            .text_color(t.ink)
                            .hud_type(meta.body_type)
                            .child(self.notice.body.clone()),
                    )
                    .child(
                        div().mt(px(btn_mt)).child(
                            HudButton::new("popup-close", "닫기", "CLOSE")
                                .theme(t)
                                .track_focus(&self.close_focus)
                                .accessibility_id("popup-close")
                                .on_click(|_, w, _| w.remove_window()),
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
}
