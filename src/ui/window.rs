//! 메인 창(목록·폼·승인·이력)과 발화 팝업. 저장소는 0.5초마다 다시 읽는다(결정 15: IPC 없음).

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{Receiver, UnboundedReceiver};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, IntoElement, ObjectFit, ParentElement, Render,
    SharedString, Styled, TitlebarOptions, Window, WindowBounds, WindowOptions, div, img, px, size,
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

use super::model::{self, Done, Kind};

const REFRESH: Duration = Duration::from_millis(500);
/// 상세 패널에 보이는 최근 이력 수.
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

fn snapshot(ctx: &Ctx, selected: Option<&str>) -> Snapshot {
    let timers = ctx.store.list(Timestamp::now()).map_err(|e| e.to_string());
    // shortcut: 상세를 연 동안 history.jsonl 전체를 0.5초마다 읽는다. 이력이 수 MB가 되면 끝에서부터 읽기로.
    let history = selected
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

pub struct Main {
    ctx: Ctx,
    timers: Timers,
    load_err: Option<String>,
    selected: Option<String>,
    history: Vec<HistoryEntry>,
    have_gif: [bool; 6],
    now: Zoned,
}

impl Main {
    fn new(ctx: Ctx, cx: &mut Context<Self>) -> Self {
        let s = snapshot(&ctx, None);
        let mut m = Main {
            ctx,
            timers: Timers::new(),
            load_err: None,
            selected: None,
            history: Vec::new(),
            have_gif: s.have_gif,
            now: Zoned::now(),
        };
        m.apply(s);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                let Ok((ctx, sel)) = this.read_with(cx, |m, _| (m.ctx.clone(), m.selected.clone()))
                else {
                    break;
                };
                let s = cx
                    .background_spawn(async move { snapshot(&ctx, sel.as_deref()) })
                    .await;
                if this
                    .update(cx, |m, cx| {
                        m.apply(s);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        m
    }

    fn apply(&mut self, s: Snapshot) {
        self.now = Zoned::now();
        match s.timers {
            Ok(t) => {
                self.timers = t;
                self.load_err = None;
            }
            Err(e) => self.load_err = Some(e),
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|id| !self.timers.contains_key(id))
        {
            self.selected = None;
        }
        self.history = s.history;
        self.have_gif = s.have_gif;
    }

    /// 저장소를 바꾼 직후 바로 다시 읽는다(다음 박자를 기다리지 않음).
    fn reload(&mut self, cx: &mut Context<Self>) {
        let s = snapshot(&self.ctx, self.selected.as_deref());
        self.apply(s);
        cx.notify();
    }

    fn gif(&self, key: &str, name: &'static str, side: f32, cx: &App) -> AnyElement {
        gif_element(&self.ctx, &self.have_gif, key, name, side, cx)
    }

    // ───── 동작 ─────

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

    // ───── 그리기 ─────

    fn row(&self, id: &str, t: &Timer, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let selected = self.selected.as_deref() == Some(id);
        let mut buttons = h_flex().gap_2().pt_1();
        if t.state.phase == Phase::Pending {
            let id2 = id.to_string();
            buttons = buttons.child(
                Button::new(format!("approve-{id}"))
                    .primary()
                    .label("승인…")
                    .accessibility_id(format!("approve-{id}"))
                    .on_click(cx.listener(move |m, _, w, cx| m.open_approve(id2.clone(), w, cx))),
            );
        }
        let edit = (id.to_string(), t.clone());
        buttons = buttons.child(
            Button::new(format!("edit-{id}"))
                .accessibility_id(format!("edit-{id}"))
                .label("편집…")
                .on_click(cx.listener(move |m, _, w, cx| m.open_form(Some(edit.clone()), w, cx))),
        );
        let id2 = id.to_string();
        buttons = buttons.child(
            Button::new(format!("history-{id}"))
                .label(if selected { "이력 닫기" } else { "이력" })
                .accessibility_id(format!("history-{id}"))
                .on_click(cx.listener(move |m, _, _, cx| {
                    m.selected = if m.selected.as_ref() == Some(&id2) {
                        None
                    } else {
                        Some(id2.clone())
                    };
                    m.reload(cx);
                })),
        );
        if t.state.phase != Phase::Pending {
            let id2 = id.to_string();
            let paused = matches!(t.state.phase, Phase::Paused(_));
            buttons = buttons.child(
                Button::new(format!("pause-{id}"))
                    .accessibility_id(format!("pause-{id}"))
                    .label(if paused { "재개" } else { "일시정지" })
                    .on_click(cx.listener(move |m, _, w, cx| m.pause_or_resume(&id2, w, cx))),
            );
        }
        let id2 = id.to_string();
        let (ctx, main) = (self.ctx.clone(), cx.entity());
        buttons = buttons.child(
            Button::new(format!("rm-{id}"))
                .accessibility_id(format!("rm-{id}"))
                .danger()
                .label("삭제…")
                .on_click(move |_, w, cx| confirm_delete(&ctx, &main, &id2, false, w, cx)),
        );

        let status = match model::done(t, &self.now) {
            Done::No => model::phase_ko(t.state.phase),
            Done::Completed => "완료".into(),
            Done::Missed => "완료(missed)".into(),
        };
        h_flex()
            .id(SharedString::from(format!("row-{id}")))
            .w_full()
            .items_start()
            .gap_3()
            .p_3()
            .border_b_1()
            .border_color(border)
            .when(selected, |d| d.bg(cx.theme().accent))
            .child(self.gif(id, model::gif_name(t), 72., cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(t.title.clone()),
                            )
                            .child(badge(status, cx)),
                    )
                    .child(div().text_sm().text_color(muted).child(format!(
                        "{id} · {} · {}",
                        model::describe(&t.schedule),
                        model::next_text(t, &self.now)
                    )))
                    .children(
                        t.command
                            .as_ref()
                            .map(|c| command_block(t, c, &self.ctx, &self.now, cx)),
                    )
                    .child(buttons),
            )
    }

    fn detail(&self, id: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let title = self
            .timers
            .get(id)
            .map_or(String::new(), |t| t.title.clone());
        v_flex()
            .w(px(400.))
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .p_3()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(format!("실행 이력 · {title} ({id})")),
            )
            .child(
                v_flex()
                    .id("history")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_3()
                    .gap_2()
                    .when(self.history.is_empty(), |d| {
                        d.child(div().text_sm().text_color(muted).child("이력 없음"))
                    })
                    .children(
                        self.history
                            .iter()
                            .enumerate()
                            .map(|(i, e)| history_entry(i, e, &self.now, cx)),
                    ),
            )
    }
}

impl Render for Main {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = self
            .timers
            .iter()
            .map(|(id, t)| self.row(id, t, cx).into_any_element())
            .collect();
        let empty = rows.is_empty();
        let detail = self
            .selected
            .clone()
            .map(|id| self.detail(&id, cx).into_any_element());
        let pending = self
            .timers
            .values()
            .filter(|t| t.state.phase == Phase::Pending)
            .count();
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .p_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("seal-timer"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "타이머 {}개 · 승인 대기 {pending}개",
                                self.timers.len(),
                            )),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("add")
                            .accessibility_id("add")
                            .primary()
                            .label("추가…")
                            .on_click(cx.listener(|m, _, w, cx| m.open_form(None, w, cx))),
                    )
                    .child(
                        Button::new("quit")
                            .label("종료")
                            .accessibility_id("quit")
                            .on_click(|_, _, cx| cx.quit()),
                    ),
            )
            .children(self.load_err.as_ref().map(|e| {
                div()
                    .p_2()
                    .bg(cx.theme().danger)
                    .text_color(cx.theme().danger_foreground)
                    .child(format!("저장소를 읽지 못함: {e}"))
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        v_flex()
                            .id("list")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .when(empty, |d| {
                                d.child(div().p_4().text_color(cx.theme().muted_foreground).child(
                                    "타이머 없음. \"추가…\" 또는 CLI `seal-timer add`로 만드세요.",
                                ))
                            })
                            .children(rows),
                    )
                    .children(detail),
            )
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

fn badge(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .px_2()
        .rounded_md()
        .text_xs()
        .bg(cx.theme().secondary)
        .text_color(cx.theme().secondary_foreground)
        .child(text.into())
}

fn mono(text: &str, cx: &App) -> gpui::Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_sm()
        .child(text.to_string())
}

/// 결정 14·F16: 명령 타이머의 명령 전문·cwd·타임아웃·승인 시각. 줄이지 않고, 숨은 문자는 드러낸다.
fn command_block(t: &Timer, c: &CommandSpec, ctx: &Ctx, now: &Zoned, cx: &App) -> AnyElement {
    let (approved, tampered) = model::approval(t, now);
    v_flex()
        .gap_1()
        .p_2()
        .rounded_md()
        .bg(cx.theme().muted)
        .children(model::command_warning(c).map(|w| warning(w, cx)))
        .child(mono(&model::visible(&c.command), cx))
        .child(
            h_flex()
                .flex_wrap()
                .gap_1()
                .text_xs()
                .child(format!(
                    "cwd: {} · 타임아웃: {} ·",
                    cwd_text(c, ctx.store.dir()),
                    model::fmt_secs(c.timeout_secs.into()).unwrap_or_default()
                ))
                .child(if tampered {
                    warning(approved, cx).into_any_element()
                } else {
                    div().child(approved).into_any_element()
                }),
        )
        .into_any_element()
}

/// 경고 배너(경고색 배경).
fn warning(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    div()
        .px_2()
        .rounded_md()
        .bg(cx.theme().warning)
        .text_color(cx.theme().warning_foreground)
        .child(text.into())
}

fn cwd_text(c: &CommandSpec, home: &Path) -> String {
    c.cwd
        .as_deref()
        .map(model::visible)
        .unwrap_or_else(|| format!("(데이터 폴더) {}", home.display()))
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

fn history_entry(i: usize, e: &HistoryEntry, now: &Zoned, cx: &App) -> AnyElement {
    let mut head = format!("{} {:?}", model::local(e.at, now), e.kind);
    if let Some(o) = e.outcome {
        head += &format!(" · {o:?}");
    }
    if let Some(c) = e.exit_code {
        head += &format!(" · exit {c}");
    }
    if let Some(ms) = e.duration_ms {
        head += &format!(" · {ms}ms");
    }
    let tails = [("stdout", e.stdout.as_str()), ("stderr", e.stderr.as_str())]
        .into_iter()
        .chain(e.note.as_deref().map(|n| ("메모", n)))
        .filter(|(_, s)| !s.trim().is_empty())
        .map(|(label, s)| {
            v_flex()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tail-{i}-{label}")))
                        .max_h(px(120.))
                        .overflow_y_scroll()
                        .p_1()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .child(mono(s.trim_end(), cx)),
                )
        });
    v_flex()
        .gap_1()
        .pb_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(div().text_sm().child(head))
        .children(tails)
        .into_any_element()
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

// ───── 추가/편집 폼 ─────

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

// ───── 발화 팝업 ─────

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

// ───── 토스트·창 표시 ─────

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
fn set_visible(window: &Window, visible: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    };
    if let Ok(h) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(h) = h.as_raw()
    {
        let hwnd = HWND(h.hwnd.get() as *mut _);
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
        // HUD 번들 폰트(N10a). 등록만 하고 지금 화면은 아직 쓰지 않는다(N10b에서 전환).
        super::hud::fonts::register(cx);
        // Windows 기본(스크롤바 자동 숨김)은 마우스를 올려야 보인다. 승인 명령이 잘렸음을 늘 보이게(N5-R1-01).
        gpui_component::Theme::set_scrollbar_mode(
            gpui_component::scroll::ScrollbarMode::Always,
            cx,
        );
        let main_ctx = ctx.clone();
        let opening = cx.open_window(
            WindowOptions {
                show: !hidden,
                focus: !hidden,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1100.), px(720.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("seal-timer".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                // 닫기 = 숨김. 프로세스는 유지된다(종료는 "종료" 버튼).
                window.on_window_should_close(cx, |window, _| {
                    set_visible(window, false);
                    false
                });
                let view = cx.new(|cx| Main::new(main_ctx, cx));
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
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, _| {
                            set_visible(window, true);
                            window.activate_window();
                        })
                        .ok();
                });
            }
        })
        .detach();
    });
}
