//! 로컬 PIN 화면(계획 §6 03·04): 회차별 PIN 설정 모달(`PinSetupView`)과 미확인 회차 확인창(`PinAlertView`).
//! PIN은 마스킹 한 칸 입력으로만 받고 저장 뒤 다시 보여 주지 않는다. 판정·재지정은 백그라운드에서 한다.
//! 창 닫기·Esc·음소거는 확인이 아니다: 확인창은 정답(또는 소유자 재인증 뒤 새 PIN 정답)으로만 회차를 닫는다.

use crate::ui::hud::i18n as tr;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Render, Role, Subscription, Task, Window,
    WindowControlArea, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;
use jiff::{Timestamp, Zoned};
use seal_timer::local_pin::{self, Alert, Draft, Key, MAX_SLOTS, OwnerProof, PinError, Verdict};
use seal_timer::store::{Store, Timer};

use super::fonts::{HudText, HudType, mixed};
use super::parts::{HudButton, HudField, chamfer_double_frame, mirrored_hazard_band};
use super::theme::{HudTheme, dim};

/// 확인창 크기(경보창 356×396의 비율·모따기 유지, PIN 입력과 하단 동작 고정 공간).
pub const PIN_W: f32 = 380.0;
pub const PIN_H: f32 = 540.0;
/// 확인 결과를 보여 준 뒤 마지막 창을 닫기까지.
const LINGER: Duration = Duration::from_secs(3);

fn pin_input(window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder("– – – –")
            // 숫자 4자리까지만 받는다. 판정은 `local_pin::valid_pin`이 다시 한다.
            .validate(|s, _| s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn clear(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    input.update(cx, |s, cx| s.clean(window, cx));
}

/// `12.15 화 18:00`.
fn slot_label(at: Timestamp, now: &Zoned) -> String {
    let z = at.to_zoned(now.time_zone().clone());
    let wd = usize::from(z.weekday().to_monday_one_offset().unsigned_abs()) - 1;
    format!(
        "{} {} {}",
        z.strftime("%m.%d"),
        tr::day_names()[wd],
        z.strftime("%H:%M")
    )
}

// ───── 회차별 PIN 설정(추가·보충·미래분 변경·재사용) ─────

#[derive(Clone, Debug)]
pub enum PinMode {
    /// 추가 폼에서 넘어온 새 타이머(아직 저장 전).
    Create(Draft),
    /// 기존 알림 전용 타이머의 PIN 지정·보충·미래분 변경.
    Assign(String),
    /// 끝난 보호 단발 타이머를 새 PIN으로 다시 시작.
    Reuse(String),
}

/// 저장 결과.
pub struct PinSaved {
    pub id: String,
    pub count: usize,
    pub created: bool,
}

/// 모달을 열기 전에 읽은 대상(읽기 실패는 열기 전에 알린다).
pub struct PinPlan {
    mode: PinMode,
    base: Timer,
    armed: BTreeSet<Timestamp>,
    open: usize,
}

impl PinPlan {
    pub fn load(store: &Store, mode: PinMode) -> Result<PinPlan, String> {
        let now = Timestamp::now();
        let (base, armed, open) = match &mode {
            PinMode::Create(d) => (d.preview(now), BTreeSet::new(), 0),
            PinMode::Assign(id) | PinMode::Reuse(id) => {
                let mut t = store
                    .get(id, now)
                    .map_err(tr::diagnostic)?
                    .ok_or_else(|| tr::diagnostic(format!("타이머 없음: {id}")))?;
                let a = local_pin::armed(store, id, now)
                    .map_err(tr::diagnostic)?
                    .unwrap_or_default();
                if matches!(mode, PinMode::Reuse(_)) {
                    // 재사용: 이전 회차의 행은 쓰지 않는다(새 코드).
                    t.created_at = now;
                    t.last_due = None;
                    (t, BTreeSet::new(), a.open)
                } else {
                    (t, a.slots.into_iter().collect(), a.open)
                }
            }
        };
        if !local_pin::eligible(&base.schedule, base.command.is_some()) {
            return Err(tr::pin_err_ineligible().into());
        }
        Ok(PinPlan {
            mode,
            base,
            armed,
            open,
        })
    }
}

pub struct PinSetupView {
    mode: PinMode,
    /// 회차 계산 기준. 추가·재사용은 연 시각을 기준점으로 본다.
    base: Timer,
    rows: Vec<Timestamp>,
    armed: BTreeSet<Timestamp>,
    open: usize,
    want: usize,
    inputs: Vec<Entity<InputState>>,
    error: Option<String>,
    fewer_focus: FocusHandle,
    more_focus: FocusHandle,
    cancel_focus: FocusHandle,
    save_focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl PinSetupView {
    pub fn new(plan: PinPlan, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let PinPlan {
            mode,
            base,
            armed,
            open,
        } = plan;
        let want = if base.schedule.one_shot() {
            1
        } else {
            armed.len().clamp(3, MAX_SLOTS)
        };
        let mut v = PinSetupView {
            mode,
            base,
            rows: Vec::new(),
            armed,
            open,
            want,
            inputs: Vec::new(),
            error: None,
            fewer_focus: cx.focus_handle().tab_stop(true),
            more_focus: cx.focus_handle().tab_stop(true),
            cancel_focus: cx.focus_handle().tab_stop(true),
            save_focus: cx.focus_handle().tab_stop(true),
            _subs: Vec::new(),
        };
        v.recompute(window, cx);
        if let Some(first) = v.inputs.first() {
            first.read(cx).focus_handle(cx).focus(window, cx);
        }
        v
    }

    pub fn title_ko(&self) -> &'static str {
        match self.mode {
            PinMode::Reuse(_) => tr::pin_reuse_title(),
            _ => tr::pin_setup(),
        }
    }

    pub fn cancel_focus(&self) -> &FocusHandle {
        &self.cancel_focus
    }

    pub fn save_focus(&self) -> &FocusHandle {
        &self.save_focus
    }

    pub fn focus_order(&self, cx: &App) -> Vec<FocusHandle> {
        let mut out = Vec::with_capacity(self.inputs.len() + 4);
        if !self.base.schedule.one_shot() {
            out.push(self.fewer_focus.clone());
            out.push(self.more_focus.clone());
        }
        out.extend(self.inputs.iter().map(|i| i.read(cx).focus_handle(cx)));
        out.push(self.cancel_focus.clone());
        out.push(self.save_focus.clone());
        out
    }

    /// 행을 다시 계산한다. 시각이 지나 첫 행이 바뀌면 입력을 모두 지운다(위치로 PIN을 잘못 묶지 않게).
    fn recompute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Zoned::now();
        if !matches!(self.mode, PinMode::Assign(_)) {
            self.base.created_at = now.timestamp();
        }
        let rows = local_pin::occurrences(&self.base, &now, self.want);
        let shifted = !self.rows.is_empty() && rows.first() != self.rows.first();
        if shifted
            && matches!(
                self.base.schedule,
                seal_timer::schedule::Schedule::Alarm { .. }
            )
        {
            for i in &self.inputs {
                clear(i, window, cx);
            }
        }
        self.rows = rows;
        while self.inputs.len() < self.rows.len() {
            let input = pin_input(window, cx);
            self._subs
                .push(cx.subscribe(&input, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                }));
            self.inputs.push(input);
        }
        self.inputs.truncate(self.rows.len());
        self._subs.truncate(self.rows.len());
        cx.notify();
    }

    fn values(&self, cx: &App) -> Vec<String> {
        self.inputs
            .iter()
            .map(|i| i.read(cx).value().to_string())
            .collect()
    }

    fn resize(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let want = self.want.saturating_add_signed(delta).clamp(1, MAX_SLOTS);
        if want != self.want {
            self.want = want;
            self.error = None;
            self.recompute(window, cx);
        }
    }

    /// 저장. 실패하면 오류를 표시하고 `None`.
    pub fn save(
        &mut self,
        store: &Store,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PinSaved> {
        let vals = self.values(cx);
        let pins: Vec<&str> = vals.iter().map(String::as_str).collect();
        let filled = pins.iter().filter(|p| !p.is_empty()).count();
        let now = Zoned::now();
        let r =
            Key::load(store).and_then(|key| match &self.mode {
                PinMode::Create(d) => {
                    local_pin::add_timer(store, &key, d.clone(), &self.rows, &pins, &now).map(
                        |id| PinSaved {
                            id,
                            count: filled,
                            created: true,
                        },
                    )
                }
                PinMode::Assign(id) => local_pin::assign(store, &key, id, &self.rows, &pins, &now)
                    .map(|a| PinSaved {
                        id: id.clone(),
                        count: a.slots.len(),
                        created: false,
                    }),
                PinMode::Reuse(id) => local_pin::reuse(store, &key, id, &self.rows, &pins, &now)
                    .map(|_| PinSaved {
                        id: id.clone(),
                        count: filled,
                        created: false,
                    }),
            });
        match r {
            Ok(saved) => Some(saved),
            Err(e) => {
                if e.downcast_ref::<PinError>() == Some(&PinError::Stale) {
                    for i in &self.inputs {
                        clear(i, window, cx);
                    }
                    self.recompute(window, cx);
                }
                self.error = Some(tr::pin_failure(&*e));
                cx.notify();
                None
            }
        }
    }

    /// 입력 중 상태 문구(검사만, 저장 없음).
    fn status(&self, vals: &[String], now: &Zoned) -> (String, bool) {
        let pins: Vec<&str> = vals.iter().map(String::as_str).collect();
        if let Err(e) = local_pin::check_pins(&pins) {
            return (tr::pin_error(&e), true);
        }
        if self.rows.is_empty() {
            return (tr::pin_no_future().into(), true);
        }
        let ready = self
            .rows
            .iter()
            .zip(&pins)
            .take_while(|(at, p)| !p.is_empty() || self.armed.contains(*at))
            .count();
        if ready == self.rows.len() {
            let last = slot_label(self.rows[ready - 1], now);
            (tr::pin_ready(ready, last), false)
        } else {
            (tr::pin_progress(ready, self.rows.len()), false)
        }
    }
}

impl Render for PinSetupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let now = Zoned::now();
        let vals = self.values(cx);
        let (status, bad) = self.status(&vals, &now);
        let repeat = !self.base.schedule.one_shot();

        let head = div()
            .w_full()
            .flex()
            .items_baseline()
            .justify_between()
            .gap(px(dim::S3))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(t.ink)
                    .hud_type(HudType::Section)
                    .child(mixed(self.base.title.clone(), HudType::Section)),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Caption)
                    .child(tr::describe(&self.base.schedule)),
            );

        let counter = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(dim::S2))
            .child(
                div()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Note)
                    .child(tr::pin_count_hint()),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(dim::S2))
                    .when(repeat, |d| {
                        d.child(
                            HudButton::new("pin-fewer", "−", tr::pin_fewer())
                                .small()
                                .theme(t)
                                .disabled(self.want <= 1)
                                .track_focus(&self.fewer_focus)
                                .accessibility_id("pin-fewer")
                                .aria_label(tr::pin_fewer())
                                .on_click(cx.listener(|v, _, w, cx| v.resize(-1, w, cx))),
                        )
                    })
                    .child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::EnMed)
                            .child(format!("{:02} SLOTS", self.rows.len())),
                    )
                    .when(repeat, |d| {
                        d.child(
                            HudButton::new("pin-more", "+", tr::pin_more())
                                .small()
                                .theme(t)
                                .disabled(self.want >= MAX_SLOTS)
                                .track_focus(&self.more_focus)
                                .accessibility_id("pin-more")
                                .aria_label(tr::pin_more())
                                .on_click(cx.listener(|v, _, w, cx| v.resize(1, w, cx))),
                        )
                    }),
            );

        let rows = self
            .rows
            .iter()
            .zip(&self.inputs)
            .enumerate()
            .map(|(i, (at, input))| {
                let kept = self.armed.contains(at);
                let filled = !vals[i].is_empty();
                let label = slot_label(*at, &now);
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(dim::S2))
                    .child(
                        div()
                            .w(px(28.))
                            .flex_none()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::EnMed)
                            .child(format!("{:02}", i + 1)),
                    )
                    .child(
                        div()
                            .w(px(128.))
                            .flex_none()
                            .text_color(t.ink)
                            .hud_type(HudType::Ui)
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .flex_none()
                            .text_color(if kept || filled { t.done } else { t.amber })
                            .hud_type(HudType::Caption)
                            .child(if kept || filled {
                                tr::pin_entered()
                            } else {
                                tr::pin_missing()
                            }),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            HudField::new(
                                ("pin-slot", i),
                                Input::new(input).appearance(false).hud_type(HudType::Ui),
                            )
                            .focused(focused)
                            .accessibility_id(format!("pin-slot-{}", i + 1))
                            .aria_label(format!("{label} {}", tr::pin_input_aria()))
                            .theme(t),
                        ),
                    )
                    .when(kept && !filled, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::Note)
                                .child(tr::pin_keep_hint()),
                        )
                    })
            });

        let list = div()
            .id("pin-rows")
            .w_full()
            .max_h(px(260.))
            .child(
                div()
                    .w_full()
                    .pr(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(dim::S2))
                    .children(rows),
            )
            .overflow_y_scrollbar();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(dim::S3))
            .child(head)
            .child(counter)
            .child(list)
            .child(
                div()
                    .id("pin-status")
                    .accessibility_id("pin-status")
                    .role(Role::Status)
                    .text_color(if bad { t.danger } else { t.amber })
                    .hud_type(HudType::Caption)
                    .child(status),
            )
            .child(
                div()
                    .w_full()
                    .px(px(dim::S3))
                    .py(px(dim::S2))
                    .border_1()
                    .border_color(t.amber)
                    .rounded(px(dim::RADIUS))
                    .flex()
                    .flex_col()
                    .gap(px(dim::S1))
                    .child(
                        div()
                            .text_color(t.ink)
                            .hud_type(HudType::Ui)
                            .child(tr::pin_end_title()),
                    )
                    .child(
                        div()
                            .text_color(t.ink_soft)
                            .hud_type(HudType::Note)
                            .child(tr::pin_end_body()),
                    ),
            )
            .when(self.open > 0, |d| {
                d.child(
                    div()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Note)
                        .child(tr::pin_open_note(self.open)),
                )
            })
            .child(
                div()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::Note)
                    .child(tr::pin_local_only()),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .id("pin-error")
                        .accessibility_id("pin-error")
                        .role(Role::Status)
                        .text_color(t.danger)
                        .hud_type(HudType::Caption)
                        .child(mixed(e, HudType::Caption)),
                )
            })
    }
}

// ───── 미확인 회차 확인창 ─────

/// 창에 넣는 회차와 그 회차의 경보 강도(적색이면 적색 테마).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinItem {
    pub alert: Alert,
    pub red: bool,
}

/// 음소거 변경(창 관리자가 회차별 반복음·화면 효과를 다시 계산한다).
pub type MuteFn = Rc<dyn Fn(&Alert, bool, &mut App)>;
/// 회차가 정답으로 닫힘.
pub type DoneFn = Rc<dyn Fn(&Alert, &mut App)>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Note {
    Idle,
    Wrong(u32),
    Locked(Timestamp),
    Confirmed(usize),
    Muted,
    CannotClose,
    Authenticating,
    Rekey,
    RekeyDone,
    Failed(String),
}

pub struct PinAlertView {
    store: Store,
    items: Vec<PinItem>,
    idx: usize,
    pin: Entity<InputState>,
    new_pin: Entity<InputState>,
    proof: Option<OwnerProof>,
    note: Note,
    busy: bool,
    linger_until: Option<Instant>,
    on_mute: MuteFn,
    on_done: DoneFn,
    confirm_focus: FocusHandle,
    mute_focus: FocusHandle,
    prev_focus: FocusHandle,
    next_focus: FocusHandle,
    forgot_focus: FocusHandle,
    rekey_focus: FocusHandle,
    _tick: Task<()>,
}

impl PinAlertView {
    pub fn new(
        store: Store,
        items: Vec<PinItem>,
        on_mute: MuteFn,
        on_done: DoneFn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // 잠금 남은 시간 표시용 1초 틱. 다른 상태는 바꾸지 않는다.
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |v, cx| {
                    if v.locked_until().is_some() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        PinAlertView {
            store,
            items,
            idx: 0,
            pin: pin_input(window, cx),
            new_pin: pin_input(window, cx),
            proof: None,
            note: Note::Idle,
            busy: false,
            linger_until: None,
            on_mute,
            on_done,
            confirm_focus: cx.focus_handle().tab_stop(true),
            mute_focus: cx.focus_handle().tab_stop(true),
            prev_focus: cx.focus_handle().tab_stop(true),
            next_focus: cx.focus_handle().tab_stop(true),
            forgot_focus: cx.focus_handle().tab_stop(true),
            rekey_focus: cx.focus_handle().tab_stop(true),
            _tick: tick,
        }
    }

    fn current(&self) -> Option<&PinItem> {
        self.items.get(self.idx)
    }

    /// 확인 결과를 보여 주는 중이라 빈 창을 아직 닫지 않는다.
    pub fn lingers(&self) -> bool {
        self.linger_until.is_some_and(|u| Instant::now() < u)
    }

    fn locked_until(&self) -> Option<Timestamp> {
        let now = Timestamp::now();
        let from_note = match self.note {
            Note::Locked(u) => Some(u),
            _ => None,
        };
        from_note
            .max(self.current().and_then(|c| c.alert.locked_until))
            .filter(|u| *u > now)
    }

    /// 창 관리자가 장부의 미확인 목록으로 갱신한다. 보던 회차가 바뀌면 입력을 비운다.
    pub fn set_items(&mut self, items: Vec<PinItem>, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.current().map(|c| (c.alert.timer.clone(), c.alert.at));
        self.items = items;
        let found = key.as_ref().and_then(|(id, at)| {
            self.items
                .iter()
                .position(|c| &c.alert.timer == id && c.alert.at == *at)
        });
        match found {
            Some(i) => self.idx = i,
            None => {
                self.idx = self.idx.min(self.items.len().saturating_sub(1));
                self.reset_entry(window, cx);
            }
        }
        cx.notify();
    }

    /// 회차가 바뀌면 입력·재지정 상태를 비운다(다른 회차에 후보가 넘어가지 않게).
    fn reset_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        clear(&self.pin, window, cx);
        clear(&self.new_pin, window, cx);
        self.proof = None;
        if !matches!(self.note, Note::Confirmed(_)) {
            self.note = Note::Idle;
        }
    }

    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() || self.busy {
            return;
        }
        let n = self.items.len() as isize;
        self.idx = (self.idx as isize + delta).rem_euclid(n) as usize;
        self.note = Note::Idle;
        self.reset_entry(window, cx);
        cx.notify();
    }

    /// 창 닫기 요청: 미확인이면 닫지 않고 안내한다.
    pub fn refuse_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.items.is_empty() {
            return true;
        }
        self.note = Note::CannotClose;
        cx.notify();
        false
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.locked_until().is_some() {
            return;
        }
        let Some(item) = self.current().cloned() else {
            return;
        };
        let pin = self.pin.read(cx).value().to_string();
        // 후보는 판정 요청에만 쓰고 즉시 지운다.
        clear(&self.pin, window, cx);
        if !local_pin::valid_pin(&pin) {
            self.note = Note::Failed(tr::pin_need_four().into());
            cx.notify();
            return;
        }
        self.busy = true;
        let store = self.store.clone();
        let (timer, at) = (item.alert.timer.clone(), item.alert.at);
        let task = cx.background_spawn(async move {
            let key = Key::load(&store)?;
            local_pin::verify(&store, &key, &timer, at, &pin)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                v.note = match r {
                    Ok(Verdict::Confirmed { remaining }) => {
                        let alert = item.alert.clone();
                        v.items
                            .retain(|c| !(c.alert.timer == alert.timer && c.alert.at == alert.at));
                        v.idx = v.idx.min(v.items.len().saturating_sub(1));
                        v.proof = None;
                        if v.items.is_empty() {
                            v.linger_until = Some(Instant::now() + LINGER);
                        }
                        (v.on_done)(&alert, cx);
                        Note::Confirmed(remaining)
                    }
                    Ok(Verdict::Wrong { left }) => Note::Wrong(left),
                    Ok(Verdict::Locked { until }) => Note::Locked(until),
                    Err(e) => Note::Failed(tr::pin_failure(&*e)),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current().cloned() else {
            return;
        };
        let muted = !item.alert.muted;
        if let Some(c) = self.items.get_mut(self.idx) {
            c.alert.muted = muted;
        }
        (self.on_mute)(&item.alert, muted, cx);
        let store = self.store.clone();
        let task = cx.background_spawn(async move {
            local_pin::set_muted(&store, &item.alert.timer, item.alert.at, muted)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |v, cx| {
                v.note = match r {
                    Ok(()) if muted => Note::Muted,
                    Ok(()) => Note::Idle,
                    Err(e) => Note::Failed(tr::diagnostic(e)),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// PIN 분실: OS 소유자 재인증(백그라운드) 뒤에만 새 PIN 입력을 연다.
    fn forgot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.current().is_none() {
            return;
        }
        self.busy = true;
        self.note = Note::Authenticating;
        let parent = parent_of(window);
        let reason = tr::pin_auth_reason().to_owned();
        let task =
            cx.background_spawn(async move { local_pin::authenticate_owner(parent, &reason) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                match r {
                    Ok(proof) => {
                        v.proof = Some(proof);
                        v.note = Note::Rekey;
                    }
                    Err(e) => v.note = Note::Failed(tr::pin_auth_failed(tr::diagnostic(e))),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn rekey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (Some(item), Some(proof)) = (self.current().cloned(), self.proof.take()) else {
            return;
        };
        let pin = self.new_pin.read(cx).value().to_string();
        clear(&self.new_pin, window, cx);
        if !local_pin::valid_pin(&pin) {
            self.proof = Some(proof);
            self.note = Note::Failed(tr::pin_need_four().into());
            cx.notify();
            return;
        }
        self.busy = true;
        let store = self.store.clone();
        let task = cx.background_spawn(async move {
            Key::load(&store)
                .and_then(|key| {
                    local_pin::rekey(&store, &key, &proof, &item.alert.timer, item.alert.at, &pin)
                })
                .map_err(|e| (e, proof))
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                match r {
                    Ok(()) => {
                        if let Some(c) = v.items.get_mut(v.idx) {
                            c.alert.fails = 0;
                            c.alert.locked_until = None;
                        }
                        v.note = Note::RekeyDone;
                    }
                    Err((e, proof)) => {
                        // 형식·중복 오류면 같은 인증으로 다시 정할 수 있다.
                        v.proof = Some(proof);
                        v.note = Note::Failed(tr::pin_failure(&*e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel_rekey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.proof = None;
        clear(&self.new_pin, window, cx);
        self.note = Note::Idle;
        cx.notify();
    }

    fn note_text(&self) -> Option<(String, bool)> {
        Some(match &self.note {
            Note::Idle => return None,
            Note::Wrong(left) => (tr::pin_wrong(left), true),
            Note::Locked(_) => return None,
            Note::Confirmed(0) => (tr::pin_confirmed_empty().into(), false),
            Note::Confirmed(n) => (tr::pin_confirmed_left(n), false),
            Note::Muted => (tr::pin_muted_note().into(), false),
            Note::CannotClose => (tr::pin_cannot_close().into(), true),
            Note::Authenticating => (tr::pin_auth_wait().into(), false),
            Note::Rekey => (tr::pin_rekey_help().into(), false),
            Note::RekeyDone => (tr::pin_rekey_done().into(), false),
            Note::Failed(e) => (e.clone(), true),
        })
    }
}

#[cfg(windows)]
fn parent_of(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn parent_of(_window: &Window) -> Option<isize> {
    None
}

fn mmss(secs: i64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

impl Render for PinAlertView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Timestamp::now();
        let zone = Zoned::now();
        let item = self.current().cloned();
        let red = item.as_ref().is_some_and(|c| c.red);
        let mut t = HudTheme::pick(red);
        if red {
            t.ink_base = t.danger;
        }
        let frame = if red { t.danger } else { t.ink };
        let total = self.items.len();
        let locked = self.locked_until();
        let rekeying = self.proof.is_some();
        let muted = item.as_ref().is_some_and(|c| c.alert.muted);

        let plate_ko = if total > 1 {
            tr::pin_unconfirmed(total)
        } else {
            tr::pin_await().to_owned()
        };
        let mut body = div()
            .relative()
            .size_full()
            .px(px(16.))
            .pt(px(15.))
            .pb(px(14.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(mirrored_hazard_band(
                18.0,
                6.0,
                12.0,
                frame,
                &plate_ko,
                "LOCAL PIN",
                false,
                &t,
            ));

        if let Some(item) = &item {
            let a = &item.alert;
            let message = a
                .message
                .clone()
                .unwrap_or_else(|| tr::time_up().to_owned());
            body = body
                .child(
                    div()
                        .w_full()
                        .flex_none()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(t.ink)
                                .hud_type(HudType::Section)
                                .child(mixed(a.title.clone(), HudType::Section)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::EnMed)
                                .child(format!("LOCAL · {}/{}", self.idx + 1, total)),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex_none()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::Caption)
                                .child(format!("{} · {}", tr::pin_alert_cap(), tr::pin_due())),
                        )
                        .child(
                            div()
                                .text_color(t.ink)
                                .hud_type(HudType::Caption)
                                .child(slot_label(a.at, &zone)),
                        ),
                )
                // 메시지를 가장 크게, 긴 문장은 전문 스크롤.
                .child(
                    div()
                        .id("pin-message-scroll")
                        .occlude()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                            div()
                                .id("pin-message")
                                .accessibility_id("pin-message")
                                .aria_label(message.clone())
                                .w_full()
                                .border_l_4()
                                .border_color(if red { t.danger } else { t.done })
                                .px(px(10.))
                                .py(px(8.))
                                .text_color(t.ink)
                                .hud_type(HudType::Section)
                                .child(mixed(message, HudType::Section)),
                        )
                        .overflow_y_scrollbar(),
                );

            let input_focused = self.pin.read(cx).focus_handle(cx).is_focused(window);
            let new_focused = self.new_pin.read(cx).focus_handle(cx).is_focused(window);
            // 입력·버튼은 뒤의 창 드래그 영역에 먹히지 않게 가린다.
            let entry = if rekeying {
                div()
                    .occlude()
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(dim::S2))
                    .child(
                        div().flex_1().min_w_0().child(
                            HudField::new(
                                "pin-new",
                                Input::new(&self.new_pin)
                                    .appearance(false)
                                    .hud_type(HudType::Sub),
                            )
                            .focused(new_focused)
                            .accessibility_id("pin-new")
                            .aria_label(tr::pin_input_aria())
                            .theme(t),
                        ),
                    )
                    .child(
                        HudButton::new("pin-rekey-set", tr::pin_rekey_set(), "SET")
                            .small()
                            .go()
                            .theme(t)
                            .disabled(self.busy)
                            .track_focus(&self.rekey_focus)
                            .accessibility_id("pin-rekey-set")
                            .on_click(cx.listener(|v, _, w, cx| v.rekey(w, cx))),
                    )
                    .child(
                        HudButton::new("pin-rekey-cancel", tr::cancel(), "CANCEL")
                            .small()
                            .theme(t)
                            .accessibility_id("pin-rekey-cancel")
                            .on_click(cx.listener(|v, _, w, cx| v.cancel_rekey(w, cx))),
                    )
            } else {
                div()
                    .occlude()
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(dim::S2))
                    .child(
                        div().flex_1().min_w_0().child(
                            HudField::new(
                                "pin-entry",
                                Input::new(&self.pin)
                                    .appearance(false)
                                    .hud_type(HudType::Sub),
                            )
                            .focused(input_focused)
                            .disabled(locked.is_some())
                            .bad(matches!(self.note, Note::Wrong(_)))
                            .accessibility_id("pin-entry")
                            .aria_label(tr::pin_input_aria())
                            .theme(t),
                        ),
                    )
                    .child(
                        HudButton::new("pin-confirm", tr::pin_confirm(), "CONFIRM")
                            .small()
                            .go()
                            .theme(t)
                            .disabled(self.busy || locked.is_some())
                            .track_focus(&self.confirm_focus)
                            .accessibility_id("pin-confirm")
                            .on_click(cx.listener(|v, _, w, cx| v.submit(w, cx))),
                    )
            };
            body = body
                .child(
                    div()
                        .flex_none()
                        .text_color(t.ink_soft)
                        .hud_type(HudType::Caption)
                        .child(if rekeying {
                            tr::pin_rekey_help()
                        } else {
                            tr::pin_enter_help()
                        }),
                )
                .child(entry);
        } else {
            body = body.child(div().flex_1());
        }

        let note = match locked {
            Some(u) => Some((
                tr::pin_locked(mmss(u.duration_since(now).as_secs().max(0))),
                true,
            )),
            None => self.note_text(),
        };
        body = body.child(
            div()
                .id("pin-note")
                .accessibility_id("pin-note")
                .role(Role::Status)
                .flex_none()
                .min_h(px(18.))
                .text_color(match &note {
                    Some((_, true)) => t.danger,
                    _ => t.done,
                })
                .hud_type(HudType::Caption)
                .children(note.map(|(s, _)| mixed(s, HudType::Caption))),
        );

        // 하단 고정 동작: 회차 이동 · 소리 끄기 · PIN 분실. 닫기 버튼은 없다.
        let has_item = item.is_some();
        body = body.child(
            div()
                .occlude()
                .flex_none()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(dim::S2))
                .child(div().flex().gap(px(dim::S2)).when(total > 1, |d| {
                    d.child(
                        HudButton::new("pin-prev", "‹", tr::pin_prev())
                            .small()
                            .theme(t)
                            .track_focus(&self.prev_focus)
                            .accessibility_id("pin-prev")
                            .aria_label(tr::pin_prev())
                            .on_click(cx.listener(|v, _, w, cx| v.step(-1, w, cx))),
                    )
                    .child(
                        HudButton::new("pin-next", "›", tr::pin_next())
                            .small()
                            .theme(t)
                            .track_focus(&self.next_focus)
                            .accessibility_id("pin-next")
                            .aria_label(tr::pin_next())
                            .on_click(cx.listener(|v, _, w, cx| v.step(1, w, cx))),
                    )
                }))
                .child(div().flex().gap(px(dim::S2)).when(has_item, |d| {
                    d.child(
                        HudButton::new(
                            "pin-mute",
                            if muted {
                                tr::pin_unmute()
                            } else {
                                tr::pin_mute()
                            },
                            if muted { "UNMUTE" } else { "MUTE" },
                        )
                        .small()
                        .theme(t)
                        .track_focus(&self.mute_focus)
                        .accessibility_id("pin-mute")
                        .on_click(cx.listener(|v, _, _, cx| v.toggle_mute(cx))),
                    )
                    .when(!rekeying, |d| {
                        d.child(
                            HudButton::new("pin-forgot", tr::pin_forgot(), "FORGOT")
                                .small()
                                .theme(t)
                                .disabled(self.busy)
                                .track_focus(&self.forgot_focus)
                                .accessibility_id("pin-forgot")
                                .on_click(cx.listener(|v, _, w, cx| v.forgot(w, cx))),
                        )
                    })
                })),
        );

        div()
            .id("pin-root")
            .accessibility_id("pin-root")
            .role(Role::AlertDialog)
            .aria_label(format!(
                "{} {}",
                plate_ko,
                item.as_ref().map_or("", |c| c.alert.title.as_str())
            ))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.ground)
            .text_color(t.ink)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                chamfer_double_frame(14.0, 9.0, 5.5, frame)
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
            .child(body)
    }
}
