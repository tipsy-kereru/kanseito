//! 관제 창 상태와 동작. 콜백은 백그라운드에서만 부르고 GPUI 스레드는 기다리지 않는다.

use super::Call;
use super::data::{
    self as d, Ack, Device, Kind, Occurrence, Pending, Profile, Schedule, Snapshot, listening_bind,
};
use super::draw::{self, DISABLED, RADIUS, S1, S2, S3, S4, S6, Theme};
use super::fonts::{self, HudText, Ty};
use super::i18n::{self as tr, Lang};
use crate::ui::guide::{self, Page, Place, Target};
use crate::ui::press::Press;
use crate::ui::runtime::{self, Runtime};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, Hsla,
    KeyDownEvent, KeyboardButton, Role, SharedString, Stateful, Subscription, Task, Window, div,
    px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use kanseito::settings::{AlertScreen, AlertStyle, AlertTone, Volume};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const W: f32 = 1100.0;
pub const H: f32 = 720.0;
const REFRESH: Duration = Duration::from_secs(1);
const PIN_TTL: Duration = Duration::from_secs(10);
const PREVIEW_DELAY: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Console,
    Editor,
    Link,
    Agent,
}

const MODAL_OK: &str = "m-ok";

fn activation_key(key: &str) -> Option<KeyboardButton> {
    (key != MODAL_OK).then_some(KeyboardButton::Space)
}

enum Modal {
    Release(Occurrence),
    Reschedule(Occurrence, String),
    Skip(Occurrence),
    Reissue(Occurrence),
    Rename(Device),
    Revoke(Device),
    CancelLink(String),
    Delete(Schedule),
    Approve(Pending),
    Decline(Pending),
    Issue(Profile),
    Withdraw(String),
    /// 서버 중지 = 작동 모드를 `local`로 저장(적용은 다음 시작).
    Stop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Err,
}

struct Notice {
    tone: Tone,
    text: String,
    until: Option<Instant>,
    invite: Option<String>,
}

/// 확인 창 내용: (제목, 본문 줄, 경고, 입력칸(상태, 접근성 ID, 이름), 확인 문구, 위험 여부).
type ModalSpec = (
    String,
    Vec<String>,
    Option<String>,
    Option<(Entity<InputState>, &'static str, String)>,
    String,
    bool,
);

/// 운영자가 연 PIN. 10초·창 비활성·화면 전환 시 지운다.
struct Pin {
    occ: String,
    pin: String,
    until: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Plain,
    Go,
    Danger,
}

/// 누를 수 있는 요소의 공통 설정.
struct Hit {
    key: SharedString,
    role: Role,
    label: SharedString,
    enabled: bool,
}

fn hit(key: impl Into<SharedString>, role: Role, label: impl Into<SharedString>) -> Hit {
    Hit {
        key: key.into(),
        role,
        label: label.into(),
        enabled: true,
    }
}

impl Hit {
    fn enabled(mut self, v: bool) -> Self {
        self.enabled = v;
        self
    }
}

pub struct ConsoleView {
    call: Call,
    /// 서버를 시작하지 못한 사유(수신 주소 바인드 실패 등). 서버가 안 돌고 있음을 계속 보여 준다.
    host_error: Option<String>,
    snap: Snapshot,
    loaded: bool,
    conn_err: Option<String>,
    fetch_seq: u64,
    applied_seq: u64,
    busy: bool,
    screen: Screen,
    modal: Option<Modal>,
    sel_dev: Option<String>,
    sel_sched: Option<String>,
    sel_occ: Option<String>,
    notice: Option<Notice>,
    pin: Option<Pin>,
    // Only the issuing window can re-share a link; snapshots contain public IDs.
    links: HashMap<String, String>,
    // 예약 작성
    edit: Option<Schedule>,
    targets: Vec<String>,
    kind: Kind,
    days: Vec<u8>,
    ack: Ack,
    alert: Option<AlertStyle>,
    preview: Option<Result<Vec<d::PreviewTime>, String>>,
    preview_seq: u64,
    form_err: Option<String>,
    // 자동화
    pdraft: d::ProfileDraft,
    profile_form: bool,
    pform_err: Option<String>,
    audit_filter: Option<String>,
    // 입력칸
    i_title: Entity<InputState>,
    i_message: Entity<InputState>,
    i_at: Entity<InputState>,
    i_tz: Entity<InputState>,
    i_dur: Entity<InputState>,
    i_reason: Entity<InputState>,
    i_when: Entity<InputState>,
    i_rename: Entity<InputState>,
    i_bind: Entity<InputState>,
    i_pname: Entity<InputState>,
    i_pstart: Entity<InputState>,
    i_pend: Entity<InputState>,
    i_plimit: Entity<InputState>,
    i_pdays: Entity<InputState>,
    focus: HashMap<SharedString, FocusHandle>,
    _subs: Vec<Subscription>,
    _poll: Task<()>,
    pin_task: Option<Task<()>>,
    preview_task: Option<Task<()>>,
}

fn input(window: &mut Window, cx: &mut Context<ConsoleView>, ph: &str) -> Entity<InputState> {
    let ph = ph.to_string();
    cx.new(|cx| InputState::new(window, cx).placeholder(ph))
}

fn set(
    e: &Entity<InputState>,
    v: impl Into<String>,
    window: &mut Window,
    cx: &mut Context<ConsoleView>,
) {
    let v: String = v.into();
    e.update(cx, |s, cx| s.set_value(v, window, cx));
}

fn val(e: &Entity<InputState>, cx: &Context<ConsoleView>) -> String {
    e.read(cx).value().to_string()
}

// ───── 시각 표시 ─────

fn zoned(ts: &str, tz: Option<&str>) -> Option<Zoned> {
    let t: Timestamp = ts.parse().ok()?;
    let z = tz
        .and_then(|n| TimeZone::get(n).ok())
        .unwrap_or_else(TimeZone::system);
    Some(t.to_zoned(z))
}

/// 서버 PC 시간대의 `MM.DD HH:MM:SS`.
fn local_hms(ts: Option<&str>) -> String {
    local_time(ts.and_then(|s| s.parse().ok()))
}

fn local_time(ts: Option<Timestamp>) -> String {
    ts.map(|t| {
        t.to_zoned(TimeZone::system())
            .strftime("%m.%d %H:%M:%S")
            .to_string()
    })
    .unwrap_or_else(|| "—".into())
}

/// 미리보기 시각은 형식이 열려 있어 읽을 수 있을 때만 다시 쓴다.
fn preview_time(s: &str) -> String {
    if let Ok(z) = s.parse::<Zoned>() {
        return z.strftime("%m.%d %a %H:%M %Z").to_string();
    }
    if let Ok(t) = s.parse::<Timestamp>() {
        return t
            .to_zoned(TimeZone::system())
            .strftime("%m.%d %a %H:%M %Z")
            .to_string();
    }
    s.to_string()
}

/// 모든 글은 번들 글꼴 구간 선택을 거친다(기기 이름·제목·메시지는 언어가 섞인다).
fn txt(s: impl Into<SharedString>, ty: Ty, color: Hsla) -> Div {
    div()
        .ty(ty)
        .text_color(color)
        .child(fonts::mixed(s.into(), ty))
}

/// 영문 보조 표기. 영어 화면에서는 겹치므로 뺀다.
fn en(s: &'static str, t: &Theme) -> Option<Div> {
    (tr::lang() != Lang::En).then(|| txt(s, Ty::EnMicro, t.soft))
}

fn badge(s: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .flex_none()
        .px(px(S2))
        .py(px(2.0))
        .border_1()
        .border_color(color)
        .rounded(px(RADIUS))
        .whitespace_nowrap()
        .child(txt(s, Ty::Caption, color))
}

fn square(color: Hsla) -> Div {
    div().flex_none().size(px(10.0)).bg(color)
}

fn heading(
    ko: impl Into<SharedString>,
    en_s: &'static str,
    right: Option<AnyElement>,
    t: &Theme,
) -> Div {
    div()
        .flex()
        .items_end()
        .justify_between()
        .pb(px(S2))
        .border_b_2()
        .border_color(t.ink)
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(S2))
                .child(txt(ko, Ty::Sub, t.ink).id(en_s).role(Role::Heading))
                .children(en(en_s, t)),
        )
        .children(right)
}

fn field_row(
    ko: impl Into<SharedString>,
    en_s: &'static str,
    body: impl IntoElement,
    t: &Theme,
) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(S3))
        .child(
            div()
                .w(px(96.0))
                .flex_none()
                .pt(px(S1))
                .child(txt(ko, Ty::Label, t.ink))
                .children(en(en_s, t)),
        )
        .child(div().flex_1().min_w_0().child(body))
}

fn note(s: impl Into<SharedString>, color: Hsla, t: &Theme) -> Div {
    div()
        .w_full()
        .px(px(S3))
        .py(px(S2))
        .border_l_4()
        .border_color(color)
        .bg(t.press)
        .child(txt(s, Ty::Caption, color))
}

fn kv(k: impl Into<SharedString>, v: impl Into<SharedString>, vc: Hsla, t: &Theme) -> Div {
    div()
        .flex()
        .justify_between()
        .gap(px(S3))
        .py(px(S2))
        .border_b_1()
        .border_color(t.line)
        .child(txt(k, Ty::Caption, t.soft))
        .child(txt(v, Ty::Caption, vc).text_right())
}

fn ack_name(a: &str) -> String {
    Ack::parse(a).map(tr::ack).unwrap_or_else(|| a.to_string())
}

fn link_badge(dv: &Device, t: &Theme) -> Div {
    let color = match dv.link() {
        d::Link::Online => t.done,
        d::Link::Offline => t.amber,
        d::Link::Never | d::Link::Suspended => t.soft,
    };
    badge(tr::link_text(dv.link()), color)
}

fn device_status(dv: &Device) -> [String; 3] {
    let sync = if dv.synced() {
        tr::sync_ok()
    } else {
        tr::no_sync()
    };
    let version = |v: Option<u64>| v.map_or_else(|| "—".into(), |v| format!("v{v}"));
    let mut versions = tr::versions(version(dv.applied), version(dv.version));
    if dv.pending_apply() {
        versions.push_str(" · ");
        versions.push_str(&tr::apply_wait());
    }
    [sync, versions, tr::last_contact(local_time(dv.last_seen))]
}

fn sched_color(s: d::SchedState, t: &Theme) -> Hsla {
    match s {
        d::SchedState::Applied => t.done,
        d::SchedState::Ended(d::State::Failed) => t.danger,
        d::SchedState::Ended(d::State::Missed) => t.amber,
        d::SchedState::Paused | d::SchedState::Ended(_) | d::SchedState::NoRecord => t.soft,
        _ => t.amber,
    }
}

impl ConsoleView {
    pub fn new(
        call: Call,
        host_error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let i_title = input(window, cx, "");
        let i_message = input(window, cx, "");
        let i_at = input(window, cx, "18:00");
        let i_tz = input(window, cx, "Asia/Seoul");
        let i_dur = input(window, cx, "30m · 1h30m");
        let i_reason = input(window, cx, "");
        let i_when = input(window, cx, "2026-12-15 18:20");
        let i_rename = input(window, cx, "");
        let i_bind = input(window, cx, "192.168.0.10:8543");
        let i_pname = input(window, cx, "dinner");
        let i_pstart = input(window, cx, "17");
        let i_pend = input(window, cx, "20");
        let i_plimit = input(window, cx, "6");
        let i_pdays = input(window, cx, "30");
        let mut subs = Vec::new();
        for e in [&i_title, &i_message, &i_at, &i_tz, &i_dur] {
            subs.push(cx.subscribe(e, |v, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    v.form_err = None;
                    v.schedule_preview(cx);
                }
            }));
        }
        // 창이 비활성이 되면 PIN을 숨긴다.
        subs.push(cx.observe_window_activation(window, |v, window, cx| {
            if !window.is_window_active() && v.pin.take().is_some() {
                cx.notify();
            }
        }));
        cx.on_release(|_, cx| guide::refresh(cx)).detach();
        let poll = cx.spawn(async move |this, cx| {
            loop {
                let Ok((seq, call)) = this.update(cx, |v, _| v.fetch_job()) else {
                    break;
                };
                let r = cx
                    .background_executor()
                    .spawn(async move { call(d::op("console")) })
                    .await;
                if this.update(cx, |v, cx| v.apply(seq, r, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(REFRESH).await;
            }
        });
        ConsoleView {
            call,
            host_error,
            snap: Snapshot::default(),
            loaded: false,
            conn_err: None,
            fetch_seq: 0,
            applied_seq: 0,
            busy: false,
            screen: Screen::Console,
            modal: None,
            sel_dev: None,
            sel_sched: None,
            sel_occ: None,
            notice: None,
            pin: None,
            links: HashMap::new(),
            edit: None,
            targets: Vec::new(),
            kind: Kind::Alarm,
            days: (1..=7).collect(),
            ack: Ack::Normal,
            alert: None,
            preview: None,
            preview_seq: 0,
            form_err: None,
            pdraft: d::ProfileDraft::default(),
            profile_form: false,
            pform_err: None,
            audit_filter: None,
            i_title,
            i_message,
            i_at,
            i_tz,
            i_dur,
            i_reason,
            i_when,
            i_rename,
            i_bind,
            i_pname,
            i_pstart,
            i_pend,
            i_plimit,
            i_pdays,
            focus: HashMap::new(),
            _subs: subs,
            _poll: poll,
            pin_task: None,
            preview_task: None,
        }
    }

    /// 이 창에서 보이는 상태로 첫 사용 가이드를 맞춘다. 첫 응답 전에는 기기 수를 모르므로 기다린다.
    fn sync_guide(&self, cx: &mut Context<Self>) {
        if !self.loaded || !guide::active() {
            return;
        }
        let facts = guide::Facts::Console(guide::ConsoleFacts {
            page: match self.screen {
                Screen::Console => Page::Home,
                Screen::Editor => Page::Editor,
                Screen::Link => Page::Link,
                Screen::Agent => Page::Agent,
            },
            listening: listening_bind(&self.snap.bind).is_some(),
            invites: self.snap.invites.len(),
            copyable: !self.links.is_empty(),
            copied: self.notice.as_ref().is_some_and(|n| n.invite.is_some()),
            devices: self.snap.devices.len(),
            schedules: self.snap.schedules.len(),
        });
        let blocked = self.modal.is_some() || self.host_error.is_some();
        guide::sync(Place::Console, &facts, blocked, cx);
    }

    // ───── 동기화 ─────

    fn fetch_job(&mut self) -> (u64, Call) {
        self.fetch_seq += 1;
        (self.fetch_seq, self.call.clone())
    }

    fn apply(&mut self, seq: u64, r: Result<Value, String>, cx: &mut Context<Self>) {
        // 늦게 도착한 이전 응답은 버린다.
        if seq < self.applied_seq {
            return;
        }
        self.applied_seq = seq;
        match r.map(serde_json::from_value::<Snapshot>) {
            Ok(Ok(s)) => {
                self.links
                    .retain(|id, _| s.invites.iter().any(|i| &i.id == id));
                self.snap = s;
                self.loaded = true;
                self.conn_err = None;
                self.fix_selection();
            }
            Ok(Err(e)) => self.conn_err = Some(tr::bad_snapshot(e)),
            Err(code) => self.conn_err = Some(tr::error_text(&code)),
        }
        self.expire();
        cx.notify();
    }

    fn refresh_now(&mut self, cx: &mut Context<Self>) {
        let (seq, call) = self.fetch_job();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move { call(d::op("console")) })
                .await;
            // 창이 닫혔으면 반영할 곳이 없다.
            this.update(cx, |v, cx| v.apply(seq, r, cx)).ok();
        })
        .detach();
    }

    fn expire(&mut self) {
        let now = Instant::now();
        if self.pin.as_ref().is_some_and(|p| p.until <= now) {
            self.pin = None;
        }
        if self.notice.as_ref().is_some_and(|n| {
            n.until.is_some_and(|until| until <= now)
                || n.invite
                    .as_ref()
                    .is_some_and(|id| !self.links.contains_key(id))
        }) {
            self.notice = None;
        }
    }

    fn fix_selection(&mut self) {
        let devs = &self.snap.devices;
        if !self
            .sel_dev
            .as_ref()
            .is_some_and(|s| devs.iter().any(|dv| &dv.id == s))
        {
            self.sel_dev = devs.first().map(|dv| dv.id.clone());
            self.sel_sched = None;
            self.sel_occ = None;
            self.pin = None;
        }
        let scheds = &self.snap.schedules;
        if !self.sel_sched.as_ref().is_some_and(|s| {
            scheds
                .iter()
                .any(|x| &x.id == s && Some(&x.device_id) == self.sel_dev.as_ref())
        }) {
            self.sel_sched = None;
        }
        // 회차가 닫히면 PIN도 숨긴다.
        let occ = &self.snap.occurrences;
        if self
            .sel_occ
            .as_ref()
            .is_some_and(|id| !occ.iter().any(|o| &o.id == id && o.state().open()))
        {
            self.sel_occ = None;
        }
        if let Some(p) = &self.pin
            && !occ
                .iter()
                .any(|o| o.id == p.occ && o.state() == d::State::Displayed)
        {
            self.pin = None;
        }
        self.targets.retain(|id| devs.iter().any(|dv| &dv.id == id));
    }

    fn device(&self) -> Option<&Device> {
        let id = self.sel_dev.as_ref()?;
        self.snap.devices.iter().find(|dv| &dv.id == id)
    }

    fn device_by(&self, id: &str) -> Option<&Device> {
        self.snap.devices.iter().find(|dv| dv.id == id)
    }

    // ───── 요청 ─────

    /// 변경 요청 한 건. 진행 중에는 다른 변경 버튼을 막아 중복 제출을 피한다.
    fn send(
        &mut self,
        req: Value,
        ok: impl FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.notice = None;
        let call = self.call.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move { call(req) })
                .await;
            // 창이 닫혔으면 반영할 곳이 없다.
            this.update_in(cx, |v, window, cx| {
                v.busy = false;
                match r {
                    Ok(data) => ok(v, data, window, cx),
                    Err(code) => v.fail(tr::refused(tr::error_text(&code))),
                }
                v.refresh_now(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn done(&mut self, text: String) {
        self.notice = Some(Notice {
            tone: Tone::Ok,
            text,
            until: Some(Instant::now() + Duration::from_secs(6)),
            invite: None,
        });
    }

    fn fail(&mut self, text: String) {
        self.notice = Some(Notice {
            tone: Tone::Err,
            text,
            until: None,
            invite: None,
        });
    }

    fn go(&mut self, s: Screen, cx: &mut Context<Self>) {
        self.screen = s;
        self.pin = None;
        self.notice = None;
        self.modal = None;
        cx.notify();
    }

    fn open_modal(&mut self, m: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.pin = None;
        let first = match &m {
            Modal::Release(_) => Some(self.i_reason.clone()),
            Modal::Reschedule(..) => Some(self.i_when.clone()),
            Modal::Rename(_) => Some(self.i_rename.clone()),
            _ => None,
        };
        match &m {
            Modal::Release(_) => set(&self.i_reason, "", window, cx),
            Modal::Reschedule(o, tz) => {
                let v =
                    o.at.as_deref()
                        .and_then(|s| zoned(s, Some(tz)))
                        .map(|z| z.strftime("%Y-%m-%d %H:%M").to_string())
                        .unwrap_or_default();
                set(&self.i_when, v, window, cx);
            }
            Modal::Rename(dv) => set(&self.i_rename, dv.label().to_string(), window, cx),
            _ => {}
        }
        self.modal = Some(m);
        // 입력이 필요한 창은 입력칸, 그 밖에는 취소에 포커스를 둔다.
        match first {
            Some(e) => e.update(cx, |s, cx| s.focus(window, cx)),
            None => {
                let fh = self.fh("m-cancel", cx);
                window.focus(&fh, cx);
            }
        }
        cx.notify();
    }

    fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(m) = self.modal.take() else {
            return;
        };
        match m {
            Modal::Release(o) => {
                let reason = val(&self.i_reason, cx);
                match d::check_text(&reason) {
                    Ok(r) => self.send(
                        d::release(&o, r),
                        |v, _, _, _| v.done(tr::release_saved()),
                        window,
                        cx,
                    ),
                    Err(e) => {
                        self.fail(tr::reason_error(e));
                        self.modal = Some(Modal::Release(o));
                    }
                }
            }
            Modal::Reschedule(o, tz) => match d::parse_local(&val(&self.i_when, cx), &tz) {
                Some(when) => self.send(
                    d::reschedule(&o, &when),
                    |v, _, _, _| v.done(tr::reschedule_saved()),
                    window,
                    cx,
                ),
                None => {
                    self.fail(tr::when_error());
                    self.modal = Some(Modal::Reschedule(o, tz));
                }
            },
            Modal::Skip(o) => self.send(
                d::occ_req("occurrence.skip", &o),
                |v, _, _, _| v.done(tr::skip_saved()),
                window,
                cx,
            ),
            Modal::Reissue(o) => {
                let id = o.id.clone();
                self.send(
                    d::occ_req("reissue", &o),
                    move |v, data, _, cx| v.show_pin(id, data, cx),
                    window,
                    cx,
                )
            }
            Modal::Rename(dv) => {
                let name = val(&self.i_rename, cx);
                match d::check_text(&name) {
                    Ok(n) => self.send(
                        d::rename(&dv.id, n),
                        |v, _, _, _| v.done(tr::saved()),
                        window,
                        cx,
                    ),
                    Err(e) => {
                        self.fail(tr::name_error(e));
                        self.modal = Some(Modal::Rename(dv));
                    }
                }
            }
            Modal::CancelLink(id) => self.send(
                d::by_id("link.delete", &id),
                move |v, _, _, _| {
                    v.links.remove(&id);
                    v.done(tr::link_deleted());
                },
                window,
                cx,
            ),
            Modal::Revoke(dv) => self.send(
                d::by_id("revoke", &dv.id),
                |v, _, _, _| v.done(tr::revoked()),
                window,
                cx,
            ),
            Modal::Delete(s) => {
                self.sel_sched = None;
                self.send(
                    d::sched_req("schedule.rm", &s),
                    |v, _, _, _| v.done(tr::deleted()),
                    window,
                    cx,
                )
            }
            Modal::Approve(p) => self.send(
                d::by_id("approve", &p.id),
                |v, _, _, _| v.done(tr::approved()),
                window,
                cx,
            ),
            Modal::Decline(p) => self.send(
                d::by_id("decline", &p.id),
                |v, _, _, _| v.done(tr::declined()),
                window,
                cx,
            ),
            Modal::Issue(p) => self.send(
                d::profile_issue(&p),
                |v, _, _, cx| {
                    v.profile_form = false;
                    v.pdraft = d::ProfileDraft::default();
                    v.done(tr::profile_issued());
                    cx.notify();
                },
                window,
                cx,
            ),
            Modal::Withdraw(name) => self.send(
                d::by_id("profile.revoke", &name),
                |v, _, _, _| v.done(tr::profile_revoked()),
                window,
                cx,
            ),
            Modal::Stop => {
                let Some(job) = runtime::switch_mode(kanseito::mode::Mode::Local, true, cx) else {
                    self.modal = Some(Modal::Stop);
                    return;
                };
                self.busy = true;
                self.notice = None;
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |v, cx| {
                        v.busy = false;
                        match result {
                            Ok(_) => v.done(tr::stop_saved()),
                            Err(e) => v.fail(tr::stop_failed(e.to_string())),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn show_pin(&mut self, occ: String, data: Value, cx: &mut Context<Self>) {
        let Some(pin) = d::pin_of(&data) else {
            self.fail(tr::bad_response());
            return;
        };
        self.pin = Some(Pin {
            occ,
            pin,
            until: Instant::now() + PIN_TTL,
        });
        self.pin_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PIN_TTL).await;
            // 창이 닫혔으면 지울 PIN도 없다.
            this.update(cx, |v, cx| {
                v.expire();
                cx.notify();
            })
            .ok();
        }));
    }

    fn reveal(&mut self, o: Occurrence, window: &mut Window, cx: &mut Context<Self>) {
        let id = o.id.clone();
        self.send(
            d::occ_req("reveal", &o),
            move |v, data, _, cx| v.show_pin(id, data, cx),
            window,
            cx,
        );
    }

    // ───── 예약 작성 ─────

    fn open_editor(&mut self, s: Option<Schedule>, window: &mut Window, cx: &mut Context<Self>) {
        let draft = match &s {
            Some(s) => d::Draft::from_schedule(s),
            None => {
                let dv = self.device().filter(|dv| dv.link() != d::Link::Suspended);
                d::Draft {
                    targets: dv.map(|dv| vec![dv.id.clone()]).unwrap_or_default(),
                    title: String::new(),
                    message: String::new(),
                    kind: Kind::Alarm,
                    at: String::new(),
                    tz: dv.and_then(|dv| dv.tz.clone()).unwrap_or_default(),
                    days: (1..=7).collect(),
                    dur: String::new(),
                    ack: Ack::Normal,
                    alert: None,
                }
            }
        };
        self.edit = s;
        self.targets = draft.targets.clone();
        self.kind = draft.kind;
        self.days = draft.days.clone();
        self.ack = draft.ack;
        self.alert = draft.alert;
        self.preview = None;
        self.form_err = None;
        set(&self.i_title, draft.title, window, cx);
        set(&self.i_message, draft.message, window, cx);
        set(&self.i_at, draft.at, window, cx);
        set(&self.i_tz, draft.tz, window, cx);
        set(&self.i_dur, draft.dur, window, cx);
        self.go(Screen::Editor, cx);
        self.schedule_preview(cx);
        let fh = self.i_title.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
    }

    fn draft(&self, cx: &Context<Self>) -> d::Draft {
        d::Draft {
            targets: self.targets.clone(),
            title: val(&self.i_title, cx),
            message: val(&self.i_message, cx),
            kind: self.kind,
            at: val(&self.i_at, cx),
            tz: val(&self.i_tz, cx),
            days: self.days.clone(),
            dur: val(&self.i_dur, cx),
            ack: self.ack,
            alert: self.alert,
        }
    }

    /// 입력이 멈춘 뒤 한 번만 미리보기를 요청한다. 미리보기는 예약을 만들지 않는다.
    fn schedule_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_seq += 1;
        let seq = self.preview_seq;
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREVIEW_DELAY).await;
            let Ok(job) = this.update(cx, |v, cx| {
                let body = v.draft(cx).payload(&v.snap.devices);
                match body {
                    Ok(b) => Some((v.call.clone(), d::with_op("preview", b))),
                    Err(e) => {
                        v.preview = Some(Err(tr::draft_error(e)));
                        cx.notify();
                        None
                    }
                }
            }) else {
                return;
            };
            let Some((call, req)) = job else {
                return;
            };
            let r = cx
                .background_executor()
                .spawn(async move { call(req) })
                .await;
            // 창이 닫혔으면 반영할 곳이 없다.
            this.update(cx, |v, cx| {
                if v.preview_seq != seq {
                    return;
                }
                v.preview = Some(match r {
                    Ok(data) => d::preview_of(&data).ok_or_else(tr::bad_response),
                    Err(code) => Err(tr::error_text(&code)),
                });
                cx.notify();
            })
            .ok();
        }));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = match self.draft(cx).payload(&self.snap.devices) {
            Ok(b) => b,
            Err(e) => {
                self.form_err = Some(tr::draft_error(e));
                cx.notify();
                return;
            }
        };
        let req = match &self.edit {
            None => d::with_op("schedule.add", body),
            Some(s) => {
                let mut body = body;
                body.remove("device");
                body.remove("devices");
                body.insert("id".into(), Value::from(s.id.clone()));
                body.insert("ifVersion".into(), Value::from(s.revision));
                d::with_op("schedule.update", body)
            }
        };
        self.send(
            req,
            |v, _, _, cx| {
                v.go(Screen::Console, cx);
                v.done(tr::schedule_saved());
            },
            window,
            cx,
        );
    }

    // ───── 자동화 ─────

    fn issue_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut draft = self.pdraft.clone();
        draft.name = val(&self.i_pname, cx);
        draft.start = val(&self.i_pstart, cx);
        draft.end = val(&self.i_pend, cx);
        draft.limit = val(&self.i_plimit, cx);
        draft.days = val(&self.i_pdays, cx);
        match draft.spec(&self.snap.profiles, Timestamp::now()) {
            Ok(p) => {
                self.pform_err = None;
                self.open_modal(Modal::Issue(p), window, cx);
            }
            Err(e) => {
                self.pform_err = Some(tr::profile_error(e));
                cx.notify();
            }
        }
    }

    fn open_profile_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = d::ProfileDraft::default();
        set(&self.i_pname, p.name.clone(), window, cx);
        set(&self.i_pstart, p.start.clone(), window, cx);
        set(&self.i_pend, p.end.clone(), window, cx);
        set(&self.i_plimit, p.limit.clone(), window, cx);
        set(&self.i_pdays, p.days.clone(), window, cx);
        self.pdraft = p;
        self.pform_err = None;
        self.profile_form = true;
        let fh = self.i_pname.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    fn set_lang(&mut self, l: Lang, cx: &mut Context<Self>) {
        tr::activate(l);
        crate::ui::hud::apply_component_theme(cx, &crate::ui::hud::theme::HudTheme::normal());
        cx.refresh_windows();
        if self.screen == Screen::Editor {
            self.schedule_preview(cx);
        }
        cx.notify();
    }

    // ───── 공통 부품 ─────

    fn fh(&mut self, key: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.focus
            .entry(SharedString::from(key.to_string()))
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// 모달이 열려 있으면 모달 안(`m-` 키)만 반응한다.
    fn live(&self, key: &str) -> bool {
        self.modal.is_none() || key.starts_with("m-")
    }

    /// HUD N5-R1-03: Enter는 항상 차단하고, 모달 확정은 승인·해제도 포함해 클릭만 허용한다.
    fn hit(
        &mut self,
        h: Hit,
        el: Div,
        window: &Window,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = draw::theme();
        let live = h.enabled && self.live(&h.key);
        let fh = self.fh(&h.key, cx);
        let focused = live && fh.is_focused(window);
        let mut el = el
            .relative()
            .when(focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-4.0))
                        .left(px(-4.0))
                        .right(px(-4.0))
                        .bottom(px(-4.0))
                        .border_2()
                        .border_color(t.done),
                )
            })
            .when(!h.enabled, |d| d.opacity(DISABLED));
        if live {
            el = el.track_focus(&fh.tab_stop(true)).tab_stop(true);
        }
        let allowed_key = activation_key(&h.key);
        let pointer_only = allowed_key.is_none();
        let el = el
            .id(h.key.clone())
            .role(h.role)
            .accessibility_id(h.key)
            .aria_label(h.label);
        if !live {
            return el;
        }
        el.cursor_pointer().hover(move |s| s.bg(t.press)).on_press(
            pointer_only,
            cx.listener(move |v, e: &ClickEvent, w, cx| {
                if let ClickEvent::Keyboard(k) = e
                    && allowed_key.as_ref() != Some(&k.button)
                {
                    return;
                }
                on(v, w, cx);
            }),
        )
    }

    /// `look` = (영문 보조, 종류, 사용 가능).
    fn button(
        &mut self,
        key: &str,
        label: impl Into<SharedString>,
        look: (Option<&'static str>, Btn, bool),
        window: &Window,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = draw::theme();
        let (en_s, kind, enabled) = look;
        let label: SharedString = label.into();
        let enabled = enabled && !(self.busy && kind != Btn::Plain);
        let bar = match kind {
            Btn::Plain => None,
            Btn::Go => Some(t.done),
            Btn::Danger => Some(t.danger),
        };
        let el = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(S2))
            .h(px(36.0))
            .px(px(S4))
            .border_2()
            .rounded(px(RADIUS))
            .border_color(if kind == Btn::Plain { t.soft } else { t.ink })
            .child(txt(label.clone(), Ty::Sub, t.ink).whitespace_nowrap())
            .children(en_s.and_then(|s| en(s, &t)))
            .children(bar.map(|c| {
                div()
                    .absolute()
                    .left(px(4.0))
                    .right(px(4.0))
                    .bottom(px(2.0))
                    .h(px(3.0))
                    .bg(c)
            }));
        self.hit(
            hit(key.to_string(), Role::Button, label).enabled(enabled),
            el,
            window,
            cx,
            on,
        )
        .into_any_element()
    }

    /// 선택 칸(요일·기기·권한·방식). `state` = (보조 글, 선택됨, 라디오 여부, 사용 가능).
    fn choice(
        &mut self,
        key: &str,
        label: impl Into<SharedString>,
        state: (Option<SharedString>, bool, bool, bool),
        window: &Window,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = draw::theme();
        let (sub, on_state, radio, enabled) = state;
        let label: SharedString = label.into();
        let el = div()
            .flex()
            .flex_col()
            .justify_center()
            .min_h(px(32.0))
            .px(px(S3))
            .py(px(S1))
            .border_1()
            .rounded(px(RADIUS))
            .border_color(if on_state { t.ink } else { t.soft })
            .when(on_state, |d| {
                d.bg(t.press).border_b_4().border_color(t.done)
            })
            .child(txt(label.clone(), Ty::Label, t.ink).whitespace_nowrap())
            .children(sub.map(|s| txt(s, Ty::Micro, t.soft)));
        let role = if radio {
            Role::RadioButton
        } else {
            Role::CheckBox
        };
        self.hit(
            hit(key.to_string(), role, label).enabled(enabled),
            el,
            window,
            cx,
            on,
        )
        .aria_toggled(if on_state {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .into_any_element()
    }

    fn field(
        &self,
        e: &Entity<InputState>,
        key: &'static str,
        label: impl Into<SharedString>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let t = draw::theme();
        let focused = e.read(cx).focus_handle(cx).is_focused(window);
        div()
            .w_full()
            .h(px(36.0))
            .px(px(S2))
            .flex()
            .items_center()
            .border_1()
            .rounded(px(RADIUS))
            .border_color(if focused { t.done } else { t.soft })
            .child(
                Input::new(e)
                    .appearance(false)
                    .disabled(!self.live(key))
                    .accessibility_id(key)
                    .aria_label(label.into())
                    .ty(Ty::Ui),
            )
    }

    fn header(&mut self, sub: Option<SharedString>, actions: Vec<AnyElement>) -> Div {
        let t = draw::theme();
        let status = match (&self.conn_err, self.loaded, self.snap.paused) {
            (Some(_), _, _) => (tr::server_down(), t.danger),
            _ if self.host_error.is_some() => (tr::host_down(), t.danger),
            (None, false, _) => (tr::connecting(), t.amber),
            (None, true, true) => (tr::automation_paused(), t.amber),
            (None, true, false) => (tr::running(), t.done),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(64.0))
            .px(px(S6))
            .border_b_2()
            .border_color(t.ink)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S3))
                    .child(
                        div()
                            .w(px(34.0))
                            .h(px(16.0))
                            .child(draw::hazard(4.0, 8.0, t.ink).size_full()),
                    )
                    .child(txt("KANSEITO / SERVER", Ty::Brand, t.ink))
                    .children(sub.map(|s| badge(s, t.ink)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(S2))
                            .id("status")
                            .role(Role::Status)
                            .child(square(status.1))
                            .child(txt(status.0, Ty::Caption, status.1)),
                    ),
            )
            .child(div().flex().items_center().gap(px(S3)).children(actions))
    }

    fn footer(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = draw::theme();
        let listening = listening_bind(&self.snap.bind).is_some();
        let bind = match listening_bind(&self.snap.bind) {
            Some(b) => format!("BIND {b}"),
            None => tr::no_bind(),
        };
        let mut langs = Vec::new();
        for (l, name) in tr::LANGS {
            let on = tr::lang() == l;
            let key = format!("lang-{}", l as usize);
            let el = div()
                .px(px(S2))
                .py(px(2.0))
                .border_1()
                .rounded(px(RADIUS))
                .border_color(if on { t.ink } else { t.line })
                .child(txt(name, Ty::Micro, if on { t.ink } else { t.soft }));
            langs.push(
                self.hit(
                    hit(key, Role::RadioButton, name),
                    el,
                    window,
                    cx,
                    move |v, _, cx| v.set_lang(l, cx),
                )
                .aria_toggled(if on {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
                .into_any_element(),
            );
        }
        let clock = Zoned::now().strftime("%m.%d %H:%M:%S %Z").to_string();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(40.0))
            .px(px(S6))
            .border_t_1()
            .border_color(t.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .child(square(if listening { t.done } else { t.amber }))
                    .child(txt(bind, Ty::CodeSm, t.ink)),
            )
            .child(txt(tr::privacy(), Ty::Micro, t.soft))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .children(langs)
                    .child(txt(clock, Ty::CodeSm, t.ink).ml(px(S2))),
            )
    }

    fn notice_line(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let t = draw::theme();
        let n = self.notice.as_ref().filter(|_| self.modal.is_none())?;
        let (color, role) = if n.tone == Tone::Ok {
            (t.done, Role::Status)
        } else {
            (t.danger, Role::Alert)
        };
        let message = note(n.text.clone(), color, &t).id("notice").role(role);
        let dismiss = self.button(
            "dismiss-notice",
            tr::dismiss_notice(),
            (None, Btn::Plain, true),
            window,
            cx,
            |v, _, cx| {
                v.notice = None;
                cx.notify();
            },
        );
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(S2))
                .child(div().flex_1().min_w_0().child(message))
                .child(dismiss),
        )
    }

    // ───── 01 관제 ─────

    fn console(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = draw::theme();
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(S6))
            .p(px(S6))
            .child(self.device_deck(window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(S3))
                    .children(self.notice_line(window, cx))
                    .children(
                        self.host_error
                            .clone()
                            .map(|e| note(tr::host_down_detail(e), t.danger, &t)),
                    )
                    .children(
                        self.conn_err
                            .clone()
                            .map(|e| note(tr::server_down_detail(e), t.danger, &t)),
                    )
                    .child(self.device_detail(window, cx)),
            )
    }

    fn device_deck(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = draw::theme();
        let devs = self.snap.devices.clone();
        let online = devs
            .iter()
            .filter(|dv| dv.link() == d::Link::Online)
            .count();
        let count =
            txt(format!("{online:02} / {:02}", devs.len()), Ty::Code, t.done).into_any_element();
        let mut rows = Vec::new();
        for (i, dv) in devs.iter().enumerate() {
            let sel = self.sel_dev.as_deref() == Some(dv.id.as_str());
            let [sync, versions, last] = device_status(dv);
            let label = format!(
                "{}, {}, {sync}, {versions}, {last}",
                dv.label(),
                tr::link_text(dv.link())
            );
            let marker = if dv.link() == d::Link::Online {
                t.done
            } else {
                t.amber
            };
            let el = div()
                .flex()
                .items_start()
                .gap(px(S3))
                .p(px(S3))
                .border_1()
                .border_color(if sel { t.ink } else { t.line })
                .when(sel, |d| d.bg(t.press))
                .child(
                    div()
                        .mt(px(S1))
                        .size(px(10.0))
                        .border_1()
                        .border_color(marker)
                        .when(dv.link() == d::Link::Online, |d| d.bg(marker)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(S1))
                                .child(
                                    txt(dv.label().to_string(), Ty::Label, t.ink)
                                        .flex_1()
                                        .min_w_0()
                                        .truncate(),
                                )
                                .child(link_badge(dv, &t)),
                        )
                        .child(
                            txt(
                                format!("{} · {}", dv.id, dv.tz.as_deref().unwrap_or("—")),
                                Ty::Micro,
                                t.soft,
                            )
                            .truncate(),
                        )
                        .children(
                            dv.skew_warn()
                                .map(|s| txt(tr::skew_short(s), Ty::Micro, t.amber)),
                        )
                        .child(txt(sync, Ty::Micro, t.ink))
                        .child(txt(
                            versions,
                            Ty::Micro,
                            if dv.pending_apply() { t.amber } else { t.ink },
                        ))
                        .child(txt(last, Ty::Micro, t.soft))
                        .children(
                            dv.last_rejection
                                .as_ref()
                                .map(|_| txt(tr::report_rejected(), Ty::Micro, t.danger)),
                        ),
                );
            let id = dv.id.clone();
            rows.push(
                self.hit(
                    hit(format!("dev-{i}"), Role::ListItem, label),
                    el,
                    window,
                    cx,
                    move |v, _, cx| {
                        v.sel_dev = Some(id.clone());
                        v.notice = None;
                        v.sel_sched = None;
                        v.sel_occ = None;
                        v.pin = None;
                        cx.notify();
                    },
                )
                .aria_selected(sel)
                .into_any_element(),
            );
        }
        let list = if rows.is_empty() {
            div().child(txt(tr::no_devices(), Ty::Caption, t.soft))
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(S2))
                .pr(px(S3))
                .children(rows)
        };
        let log: Vec<Div> = self
            .snap
            .audit
            .iter()
            .take(4)
            .map(|a| {
                let who = a
                    .device_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(|id| self.device_by(id).map_or(id, Device::label).to_owned())
                    .unwrap_or_else(|| tr::actor_name(&d::actor(a.by.as_deref())));
                div()
                    .flex()
                    .justify_between()
                    .gap(px(S2))
                    .py(px(S1))
                    .border_b_1()
                    .border_color(t.line)
                    .child(
                        txt(format!("{} · {who}", tr::op_name(&a.op)), Ty::Micro, t.ink).truncate(),
                    )
                    .child(txt(local_hms(a.at.as_deref()), Ty::CodeSm, t.soft).flex_none())
            })
            .collect();
        let agent_btn = self.button(
            "deck-agent",
            tr::agent_log(),
            (None, Btn::Plain, true),
            window,
            cx,
            |v, _, cx| v.go(Screen::Agent, cx),
        );
        div()
            .w(px(300.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(S3))
            .p(px(S4))
            .border_1()
            .border_color(t.ink)
            .child(heading(tr::clients(), "CLIENTS", Some(count), &t))
            .child(
                div()
                    .id("dev-list")
                    .flex_1()
                    .min_h_0()
                    .role(Role::List)
                    .aria_label(tr::clients())
                    .child(list)
                    .overflow_y_scrollbar(),
            )
            .child(heading(tr::recent(), "EVENT LOG", None, &t))
            .child(div().flex().flex_col().children(if log.is_empty() {
                vec![txt(tr::no_records(), Ty::Micro, t.soft)]
            } else {
                log
            }))
            .child(agent_btn)
    }

    fn device_detail(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = draw::theme();
        let Some(dv) = self.device().cloned() else {
            let link = self.button(
                "empty-link",
                tr::link_devices(),
                (Some("LINK"), Btn::Go, true),
                window,
                cx,
                |v, _, cx| v.go(Screen::Link, cx),
            );
            return div()
                .flex()
                .flex_col()
                .gap(px(S3))
                .p(px(S6))
                .border_1()
                .border_color(t.line)
                .child(txt(
                    if self.loaded {
                        tr::no_devices_hint()
                    } else {
                        tr::connecting()
                    },
                    Ty::Body,
                    t.soft,
                ))
                .child(div().flex().child(link))
                .into_any_element();
        };
        let [sync, versions, last] = device_status(&dv);
        let suspend = if dv.suspended == Some(true) {
            let id = dv.id.clone();
            self.button(
                "dev-resume",
                tr::resume_assign(),
                (None, Btn::Go, true),
                window,
                cx,
                move |v, w, cx| {
                    v.send(
                        d::by_id("device.resume", &id),
                        |v, _, _, _| v.done(tr::resumed_assign()),
                        w,
                        cx,
                    )
                },
            )
        } else {
            let id = dv.id.clone();
            self.button(
                "dev-suspend",
                tr::suspend_assign(),
                (None, Btn::Plain, dv.suspended.is_some()),
                window,
                cx,
                move |v, w, cx| {
                    v.send(
                        d::by_id("device.suspend", &id),
                        |v, _, _, _| v.done(tr::suspended_assign()),
                        w,
                        cx,
                    )
                },
            )
        };
        let rn = dv.clone();
        let rename = self.button(
            "dev-rename",
            tr::rename(),
            (None, Btn::Plain, true),
            window,
            cx,
            move |v, w, cx| v.open_modal(Modal::Rename(rn.clone()), w, cx),
        );
        let rv = dv.clone();
        let revoke = self.button(
            "dev-revoke",
            tr::revoke(),
            (None, Btn::Danger, true),
            window,
            cx,
            move |v, w, cx| v.open_modal(Modal::Revoke(rv.clone()), w, cx),
        );
        let mut warns = Vec::new();
        match dv.link() {
            d::Link::Offline => warns.push(note(tr::offline_detail(), t.amber, &t)),
            d::Link::Suspended => warns.push(note(tr::suspended_detail(), t.soft, &t)),
            d::Link::Online | d::Link::Never => {}
        }
        if dv.certificate_expired {
            warns.push(note(tr::certificate_expired(), t.danger, &t));
        }
        if let Some(rejection) = &dv.last_rejection {
            warns.push(note(
                tr::last_rejection(local_hms(Some(&rejection.at)), &rejection.code),
                t.danger,
                &t,
            ));
        }
        if let Some(s) = dv.skew_warn() {
            warns.push(note(tr::skew_detail(s), t.amber, &t));
        }
        let cached = dv
            .cached_until
            .as_deref()
            .and_then(|s| zoned(s, dv.tz.as_deref()))
            .map(|z| tr::cached_until(z.strftime("%m.%d %H:%M %Z").to_string()));
        let sched_actions = self.schedule_actions(&dv, window, cx);
        div()
            .id("detail")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(S3))
            .pr(px(S4))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(S3))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(S3))
                            .min_w_0()
                            .child(
                                txt(dv.label().to_string(), Ty::Title, t.ink)
                                    .id("dev-title")
                                    .role(Role::Heading)
                                    .truncate(),
                            )
                            .child(badge(dv.tz.clone().unwrap_or_else(|| "—".into()), t.ink))
                            .child(link_badge(&dv, &t)),
                    )
                    .flex_wrap()
                    .child(txt(last, Ty::Caption, t.soft).flex_none()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(S3))
                    .child(txt(sync, Ty::Caption, t.ink))
                    .child(txt(
                        versions,
                        Ty::Caption,
                        if dv.pending_apply() { t.amber } else { t.ink },
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(S2))
                    .child(rename)
                    .child(suspend)
                    .child(revoke),
            )
            .children(warns)
            .children(self.receipt(&dv, window, cx))
            .child(
                self.schedule_table(&dv, window, cx)
                    .relative()
                    .children(guide::probe(Target::Schedules)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(S3))
                    .child(
                        div()
                            .flex_1()
                            .children(cached.map(|s| txt(s, Ty::Caption, t.soft))),
                    )
                    .child(div().flex().flex_wrap().gap(px(S2)).children(sched_actions)),
            )
            .children(self.alert_history(&dv))
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn alert_history(&self, dv: &Device) -> Option<Div> {
        let t = draw::theme();
        let mut records: Vec<_> = self
            .snap
            .occurrences
            .iter()
            .filter(|o| o.device_id == dv.id && o.state().ended())
            .collect();
        if records.is_empty() {
            return None;
        }
        records.sort_by_cached_key(|o| std::cmp::Reverse(o.when()));
        let rows = records.into_iter().take(3).map(|o| {
            let time =
                o.at.as_deref()
                    .and_then(|s| zoned(s, dv.tz.as_deref()))
                    .map(|z| z.strftime("%m.%d %H:%M").to_string())
                    .unwrap_or_else(|| "—".into());
            let (status, shade) = tr::occ_status(o.state(), o.ack(), o.by.as_deref());
            let color = match shade {
                tr::Shade::Wait => t.amber,
                tr::Shade::Bad => t.danger,
                _ => t.soft,
            };
            let removed =
                !o.immediate && !self.snap.schedules.iter().any(|s| s.id == o.assignment_id);
            div()
                .flex()
                .items_center()
                .gap(px(S3))
                .py(px(S1))
                .child(txt(time, Ty::CodeSm, t.soft).flex_none())
                .child(
                    txt(o.title.clone(), Ty::Caption, t.soft)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .children(removed.then(|| txt(tr::archived(), Ty::Micro, t.soft)))
                .child(txt(status, Ty::Caption, color))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .pt(px(S3))
                .border_t_1()
                .border_color(t.line)
                .child(txt(tr::alert_history(), Ty::Label, t.soft))
                .children(rows),
        )
    }

    /// 현 회차 영수증: 서버 저장·기기 적용·화면 표시·확인을 따로 보인다.
    fn receipt(
        &mut self,
        dv: &Device,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = draw::theme();
        let occurrences = &self.snap.occurrences;
        let o = d::current(
            occurrences,
            &dv.id,
            Timestamp::now(),
            self.sel_occ.as_deref(),
            self.sel_sched.as_deref(),
        )?
        .clone();
        let st = o.state();
        let ack = o.ack();
        let z = o.at.as_deref().and_then(|s| zoned(s, dv.tz.as_deref()));
        let hm = z
            .as_ref()
            .map(|z| z.strftime("%H:%M").to_string())
            .unwrap_or_else(|| "--:--".into());
        let date = z
            .as_ref()
            .map(|z| {
                format!(
                    "{} {} / {}",
                    z.strftime("%m.%d"),
                    tr::weekday(z.weekday().to_monday_one_offset()),
                    z.strftime("%Z")
                )
            })
            .unwrap_or_default();
        let (status, sc) = tr::occ_status(st, ack, o.by.as_deref());
        let status_color = match sc {
            tr::Shade::Done => t.done,
            tr::Shade::Wait => t.amber,
            tr::Shade::Bad => t.danger,
            tr::Shade::Quiet => t.soft,
        };
        let applied = o.applied;
        let shown = st.open();
        let steps = [
            (tr::step_saved(), true, tr::done_mark()),
            (
                tr::step_applied(),
                applied,
                if applied {
                    tr::done_mark()
                } else {
                    tr::delivering()
                },
            ),
            (
                tr::step_shown(),
                shown,
                if shown { tr::done_mark() } else { "—".into() },
            ),
            (
                tr::step_decided(ack),
                false,
                if shown { status.clone() } else { "—".into() },
            ),
        ];
        let step_cells: Vec<Div> = steps
            .into_iter()
            .map(|(name, okv, value)| {
                let c = if okv { t.done } else { t.amber };
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(S1))
                    .child(
                        div()
                            .h(px(3.0))
                            .bg(if !okv && value == "—" { t.off } else { c }),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(S1))
                            .child(txt(name, Ty::Micro, t.ink))
                            .child(txt(value, Ty::Micro, c)),
                    )
            })
            .collect();
        let mut actions: Vec<AnyElement> = Vec::new();
        let open = || {
            occurrences
                .iter()
                .filter(|item| item.device_id == dv.id && item.state().open())
        };
        let count = open().count();
        if count > 1 || (count == 1 && !st.open()) {
            let index = open().position(|item| item.id == o.id).map_or(0, |n| n + 1);
            if let Some(next) = open().nth(index % count) {
                let id = next.id.clone();
                actions.push(self.button(
                    "occ-next",
                    if index == 0 {
                        tr::next_pending()
                    } else {
                        format!("{}  {index}/{count}", tr::next_pending())
                    },
                    (None, Btn::Plain, !self.busy),
                    window,
                    cx,
                    move |v, _, cx| {
                        v.sel_occ = Some(id.clone());
                        v.pin = None;
                        cx.notify();
                    },
                ));
            }
        }
        let mut pin_line = None;
        if st == d::State::Displayed && ack == Some(Ack::Pin) {
            let shown_pin = self.pin.as_ref().filter(|p| p.occ == o.id).map(|p| {
                let left = p.until.saturating_duration_since(Instant::now()).as_secs() + 1;
                (p.pin.clone(), left.min(PIN_TTL.as_secs()))
            });
            pin_line = Some(match &shown_pin {
                // 화면 읽기 프로그램에는 PIN 자체를 읽히지 않는다.
                Some((pin, left)) => div()
                    .flex()
                    .items_center()
                    .gap(px(S3))
                    .child(
                        txt(pin.clone(), Ty::Section, t.amber)
                            .id("pin")
                            .aria_label(tr::pin_visible())
                            .role(Role::Status),
                    )
                    .child(txt(tr::pin_hides(*left), Ty::Caption, t.soft)),
                None => div()
                    .flex()
                    .items_center()
                    .gap(px(S3))
                    .child(
                        txt("• • • •", Ty::Section, t.amber)
                            .id("pin-mask")
                            .aria_label(tr::pin_hidden()),
                    )
                    .child(txt(tr::pin_scope(), Ty::Caption, t.soft)),
            });
            let rv = o.clone();
            actions.push(self.button(
                "occ-reveal",
                tr::show_pin(),
                (None, Btn::Go, shown_pin.is_none()),
                window,
                cx,
                move |v, w, cx| v.reveal(rv.clone(), w, cx),
            ));
            let ri = o.clone();
            actions.push(self.button(
                "occ-reissue",
                tr::reissue_pin(),
                (None, Btn::Plain, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::Reissue(ri.clone()), w, cx),
            ));
        }
        if st == d::State::Displayed && ack == Some(Ack::Server) {
            let rl = o.clone();
            actions.push(self.button(
                "occ-release",
                tr::release_this(),
                (None, Btn::Go, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::Release(rl.clone()), w, cx),
            ));
        }
        let block = o.remind_block(dv, self.conn_err.is_none());
        let reason = match block {
            Some(d::RemindBlock::Disconnected(link)) => Some(tr::link_text(link)),
            Some(d::RemindBlock::NoSync) => Some(tr::sync_required()),
            Some(d::RemindBlock::Unknown) => Some(tr::status_unknown()),
            _ => None,
        };
        if st == d::State::Displayed {
            let rm = o.clone();
            actions.push(self.button(
                "occ-remind",
                if block == Some(d::RemindBlock::Reminded) {
                    tr::reminded()
                } else {
                    tr::remind()
                },
                (None, Btn::Plain, block.is_none()),
                window,
                cx,
                move |v, w, cx| {
                    v.send(
                        d::occ_req("occurrence.remind", &rm),
                        |v, _, _, _| v.done(tr::remind_saved()),
                        w,
                        cx,
                    )
                },
            ));
        }
        if st == d::State::Queued {
            let rs = o.clone();
            let tz = dv
                .tz
                .clone()
                .unwrap_or_else(|| TimeZone::system().iana_name().unwrap_or("UTC").to_string());
            actions.push(self.button(
                "occ-reschedule",
                tr::reschedule(),
                (None, Btn::Plain, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::Reschedule(rs.clone(), tz.clone()), w, cx),
            ));
            let sk = o.clone();
            actions.push(self.button(
                "occ-skip",
                tr::skip(),
                (None, Btn::Plain, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::Skip(sk.clone()), w, cx),
            ));
        }
        let border = if st.open() { t.amber } else { t.ink };
        let heading = if st.open() {
            tr::current_occurrence()
        } else {
            tr::upcoming()
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(S3))
                .p(px(S4))
                .border_2()
                .border_color(border)
                .id("receipt")
                .role(Role::Group)
                .aria_label(match &reason {
                    Some(r) => format!("{heading}, {}", tr::remind_blocked(r)),
                    None => heading.clone(),
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(S3))
                        .child(txt(heading, Ty::Label, border))
                        .child(badge(tr::ack(ack.unwrap_or(Ack::Normal)), t.ink))
                        .child(
                            txt(o.title.clone(), Ty::Sub, t.ink)
                                .flex_none()
                                .max_w(px(260.0))
                                .truncate(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h(px(14.0))
                                .child(draw::hazard(4.0, 8.0, t.ink).size_full()),
                        )
                        .child(
                            badge(status.clone(), status_color)
                                .id("occ-state")
                                .role(Role::Status),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(S6))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(S2))
                                .child(txt(tr::message_label(), Ty::Micro, t.soft))
                                .child(
                                    div()
                                        .id("occ-msg")
                                        .max_h(px(72.0))
                                        .child(txt(o.message.clone(), Ty::Title, t.ink))
                                        .overflow_y_scrollbar(),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(S2))
                                        .child(txt(tr::occ_version(o.version), Ty::Micro, t.soft))
                                        .children(
                                            (o.reminded == Some(true) && st != d::State::Displayed)
                                                .then(|| badge(tr::reminded(), t.soft)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_end()
                                .gap(px(S1))
                                .pl(px(S6))
                                .border_l_1()
                                .border_color(t.line)
                                .child(txt(tr::scheduled_label(), Ty::Micro, t.soft))
                                .child(
                                    div()
                                        .relative()
                                        .id("occ-time")
                                        .aria_label(hm.clone())
                                        .child(draw::seg7("88:88", 56.0, t.off))
                                        .child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .left_0()
                                                .child(draw::seg7(&hm, 56.0, t.ink)),
                                        ),
                                )
                                .child(txt(date, Ty::Caption, t.soft)),
                        ),
                )
                .child(div().flex().gap(px(S2)).children(step_cells))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(S3))
                        .flex_wrap()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .gap(px(S1))
                                .children(pin_line)
                                .children(
                                    reason
                                        .map(|r| txt(tr::remind_blocked(r), Ty::Caption, t.amber)),
                                ),
                        )
                        .child(div().flex().flex_wrap().gap(px(S2)).children(actions)),
                )
                .into_any_element(),
        )
    }

    fn schedule_table(&mut self, dv: &Device, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = draw::theme();
        let mut rows_data: Vec<_> = self
            .snap
            .schedules
            .iter()
            .filter(|s| s.device_id == dv.id)
            .map(|s| {
                (
                    s.clone(),
                    d::sched_state(s, Some(dv), &self.snap.occurrences),
                )
            })
            .collect();
        rows_data.sort_by_key(|(_, state)| {
            matches!(state, d::SchedState::Ended(_) | d::SchedState::NoRecord)
        });
        let count = txt(format!("{:02}", rows_data.len()), Ty::Code, t.ink).into_any_element();
        let col = |s: SharedString, w: f32, c: Hsla| txt(s, Ty::Micro, c).w(px(w)).flex_none();
        let head = div()
            .flex()
            .gap(px(S3))
            .px(px(S3))
            .py(px(S1))
            .child(col(tr::col_time().into(), 90.0, t.soft))
            .child(txt(tr::col_title(), Ty::Micro, t.soft).flex_1())
            .child(col(tr::col_repeat().into(), 110.0, t.soft))
            .child(col(tr::col_ack().into(), 100.0, t.soft))
            .child(col(tr::col_state().into(), 110.0, t.soft).text_right());
        let mut rows = Vec::new();
        for (s, state) in rows_data {
            let sel = self.sel_sched.as_deref() == Some(s.id.as_str());
            let ink = if matches!(state, d::SchedState::Ended(_) | d::SchedState::NoRecord) {
                t.soft
            } else {
                t.ink
            };
            let actual = if s.one_shot() {
                self.snap
                    .occurrences
                    .iter()
                    .filter(|o| {
                        o.device_id == dv.id && o.assignment_id == s.id && o.version >= s.revision
                    })
                    .max_by_key(|o| {
                        (
                            !o.state().ended(),
                            o.state() != d::State::Skipped,
                            o.version,
                        )
                    })
                    .and_then(|o| zoned(o.at.as_deref()?, dv.tz.as_deref()))
                    .map(|z| z.strftime("%H:%M").to_string())
            } else {
                None
            };
            let when = actual.unwrap_or_else(|| match (&s.at, s.in_seconds, s.every) {
                _ if state == d::SchedState::NoRecord => "—".into(),
                (Some(at), _, _) => at.clone(),
                (None, Some(sec), _) => format!("+{}", d::dur_text(sec)),
                (None, None, Some(sec)) => format!("/{}", d::dur_text(sec)),
                _ => "—".into(),
            });
            let owner = s
                .owner
                .as_deref()
                .filter(|o| *o != "operator")
                .map(tr::by_agent);
            let el = div()
                .flex()
                .items_center()
                .gap(px(S3))
                .px(px(S3))
                .py(px(S2))
                .border_b_1()
                .border_color(t.line)
                .when(sel, |d| d.bg(t.press).border_l_2().border_color(t.ink))
                .child(txt(when.clone(), Ty::Code, ink).w(px(90.0)).flex_none())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(txt(s.title.clone(), Ty::Label, ink).truncate())
                        .children(owner.map(|o| txt(o, Ty::Micro, t.soft))),
                )
                .child(
                    txt(tr::repeat(&s.repeat()), Ty::Caption, ink)
                        .w(px(110.0))
                        .flex_none(),
                )
                .child(
                    txt(ack_name(&s.ack), Ty::Caption, ink)
                        .w(px(100.0))
                        .flex_none(),
                )
                .child(
                    txt(tr::sched_state(state), Ty::Caption, sched_color(state, &t))
                        .w(px(110.0))
                        .flex_none()
                        .text_right(),
                );
            let id = s.id.clone();
            let label = format!("{} {}, {}", when, s.title, tr::sched_state(state));
            rows.push(
                self.hit(
                    hit(format!("sch-{}", s.id), Role::ListItem, label),
                    el,
                    window,
                    cx,
                    move |v, _, cx| {
                        v.sel_sched = Some(id.clone());
                        v.pin = None;
                        v.sel_occ = None;
                        cx.notify();
                    },
                )
                .aria_selected(sel)
                .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(S1))
            .child(heading(tr::schedules(), "SCHEDULES", Some(count), &t))
            .when(!rows.is_empty(), |d| d.child(head))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .id("sch-list")
                    .role(Role::List)
                    .aria_label(tr::schedules())
                    .children(if rows.is_empty() {
                        vec![
                            txt(tr::no_schedules(), Ty::Caption, t.soft)
                                .p(px(S3))
                                .into_any_element(),
                        ]
                    } else {
                        rows
                    }),
            )
    }

    fn schedule_actions(
        &mut self,
        dv: &Device,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let add_ok = dv.link() != d::Link::Suspended;
        let add = self.button(
            "sch-add",
            tr::add_schedule(),
            (None, Btn::Plain, add_ok),
            window,
            cx,
            |v, w, cx| v.open_editor(None, w, cx),
        );
        let Some(s) = self
            .sel_sched
            .as_ref()
            .and_then(|id| self.snap.schedules.iter().find(|s| &s.id == id))
            .cloned()
        else {
            return vec![add];
        };
        let mut actions = vec![add];
        if s.paused {
            let x = s.clone();
            actions.push(self.button(
                "sch-resume",
                tr::resume(),
                (None, Btn::Go, true),
                window,
                cx,
                move |v, w, cx| {
                    v.send(
                        d::sched_req("schedule.resume", &x),
                        |v, _, _, _| v.done(tr::schedule_saved()),
                        w,
                        cx,
                    )
                },
            ));
        } else if !s.one_shot() {
            let x = s.clone();
            actions.push(self.button(
                "sch-pause",
                tr::pause_repeat(),
                (None, Btn::Plain, true),
                window,
                cx,
                move |v, w, cx| {
                    v.send(
                        d::sched_req("schedule.pause", &x),
                        |v, _, _, _| v.done(tr::paused_note()),
                        w,
                        cx,
                    )
                },
            ));
        }
        let x = s.clone();
        let del = self.button(
            "sch-delete",
            tr::delete(),
            (None, Btn::Danger, true),
            window,
            cx,
            move |v, w, cx| v.open_modal(Modal::Delete(x.clone()), w, cx),
        );
        let x = s.clone();
        let edit = self.button(
            "sch-edit",
            tr::edit(),
            (Some("EDIT"), Btn::Go, true),
            window,
            cx,
            move |v, w, cx| v.open_editor(Some(x.clone()), w, cx),
        );
        actions.extend([del, edit]);
        actions
    }

    // ───── 02 예약 작성 ─────

    fn editor(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = draw::theme();
        let devs = self.snap.devices.clone();
        let editing = self.edit.is_some();
        let mut target_chips = Vec::new();
        for dv in &devs {
            let on = self.targets.contains(&dv.id);
            let enabled = !editing && dv.link() != d::Link::Suspended;
            let id = dv.id.clone();
            let sub = Some(SharedString::from(format!(
                "{} · {}",
                dv.id,
                tr::link_text(dv.link())
            )));
            target_chips.push(self.choice(
                &format!("tgt-{}", dv.id),
                dv.label().to_string(),
                (sub, on, false, enabled),
                window,
                cx,
                move |v, _, cx| {
                    d::toggle(&mut v.targets, &id);
                    // 시간대 기본값은 첫 대상 기기가 보고한 값.
                    v.schedule_preview(cx);
                    cx.notify();
                },
            ));
        }
        let mut kinds = Vec::new();
        for (k, key, en_s) in [
            (Kind::Alarm, "kind-alarm", "AT"),
            (Kind::Once, "kind-once", "IN"),
            (Kind::Every, "kind-every", "EVERY"),
        ] {
            kinds.push(self.choice(
                key,
                tr::kind(k),
                (Some(en_s.into()), self.kind == k, true, true),
                window,
                cx,
                move |v, _, cx| {
                    v.kind = k;
                    v.schedule_preview(cx);
                    cx.notify();
                },
            ));
        }
        let mut day_chips = Vec::new();
        for dnum in 1u8..=7 {
            let on = self.days.contains(&dnum);
            day_chips.push(self.choice(
                &format!("day-{dnum}"),
                tr::weekday(dnum as i8),
                (None, on, false, true),
                window,
                cx,
                move |v, _, cx| {
                    if let Some(i) = v.days.iter().position(|x| *x == dnum) {
                        v.days.remove(i);
                    } else {
                        v.days.push(dnum);
                    }
                    v.schedule_preview(cx);
                    cx.notify();
                },
            ));
        }
        let presets: [(&str, String, Vec<u8>); 3] = [
            ("days-all", tr::daily(), (1..=7).collect()),
            ("days-work", tr::weekdays(), (1..=5).collect()),
            ("days-none", tr::once_day(), Vec::new()),
        ];
        let mut preset_btns = Vec::new();
        for (key, label, days) in presets {
            preset_btns.push(self.button(
                key,
                label,
                (None, Btn::Plain, true),
                window,
                cx,
                move |v, _, cx| {
                    v.days = days.clone();
                    v.schedule_preview(cx);
                    cx.notify();
                },
            ));
        }
        let mut acks = Vec::new();
        let mut ack_blocked = false;
        for a in Ack::ALL {
            let blockers = d::ack_blockers(a, &self.targets, &devs);
            ack_blocked |= !blockers.is_empty();
            let sub = if blockers.is_empty() || self.targets.is_empty() {
                Some(SharedString::from(tr::ack_en(a)))
            } else {
                Some(SharedString::from(tr::not_allowed_by(blockers.join(", "))))
            };
            let ok = blockers.is_empty();
            acks.push(self.choice(
                &format!("ack-{}", a.key()),
                tr::ack(a),
                (sub, self.ack == a, true, ok),
                window,
                cx,
                move |v, _, cx| {
                    v.ack = a;
                    v.schedule_preview(cx);
                    cx.notify();
                },
            ));
        }
        let when_body = match self.kind {
            Kind::Alarm => div()
                .flex()
                .flex_col()
                .gap(px(S2))
                .child(
                    div()
                        .flex()
                        .gap(px(S2))
                        .child(div().w(px(110.0)).child(self.field(
                            &self.i_at,
                            "f-at",
                            tr::time(),
                            window,
                            cx,
                        )))
                        .child(div().flex_1().child(self.field(
                            &self.i_tz,
                            "f-tz",
                            tr::timezone(),
                            window,
                            cx,
                        ))),
                )
                .child(div().flex().flex_wrap().gap(px(S1)).children(day_chips))
                .child(div().flex().gap(px(S2)).children(preset_btns)),
            Kind::Once | Kind::Every => div()
                .flex()
                .items_center()
                .gap(px(S3))
                .child(div().w(px(160.0)).child(self.field(
                    &self.i_dur,
                    "f-dur",
                    tr::duration(),
                    window,
                    cx,
                )))
                .child(txt(
                    if self.kind == Kind::Every {
                        tr::every_hint()
                    } else {
                        tr::once_hint()
                    },
                    Ty::Caption,
                    t.soft,
                )),
        };
        let ack_note = match self.ack {
            Ack::Normal => tr::ack_note_normal(),
            Ack::Pin => tr::ack_note_pin(),
            Ack::Server => tr::ack_note_server(),
        };
        let preview_rows: Vec<Div> = match &self.preview {
            None => vec![txt(tr::preview_wait(), Ty::Caption, t.soft)],
            Some(Err(e)) => vec![txt(e.clone(), Ty::Caption, t.amber)],
            Some(Ok(times)) if times.is_empty() => {
                vec![txt(tr::preview_none(), Ty::Caption, t.amber)]
            }
            Some(Ok(times)) => times
                .iter()
                .take(2)
                .map(|p| {
                    div()
                        .flex()
                        .justify_between()
                        .py(px(S1))
                        .border_b_1()
                        .border_color(t.line)
                        .child(txt(preview_time(&p.device), Ty::Code, t.ink))
                        .child(txt(preview_time(&p.server), Ty::Code, t.soft))
                })
                .collect(),
        };
        let save = self.button(
            "ed-save",
            if editing {
                tr::save_changes()
            } else {
                tr::save()
            },
            (Some("SAVE"), Btn::Go, !self.targets.is_empty()),
            window,
            cx,
            |v, w, cx| v.save(w, cx),
        );
        let save = guide::mark(Target::Compose, save);
        let form = div()
            .id("ed-form")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(S3))
            .pr(px(S6))
            .child(field_row(
                tr::targets(),
                "TARGET",
                div().flex().flex_wrap().gap(px(S2)).children(target_chips),
                &t,
            ))
            .child(field_row(
                tr::title(),
                "TITLE",
                self.field(&self.i_title, "f-title", tr::title(), window, cx),
                &t,
            ))
            .child(field_row(
                tr::message(),
                "MESSAGE",
                self.field(&self.i_message, "f-message", tr::message(), window, cx),
                &t,
            ))
            .child(field_row(
                tr::schedule_kind(),
                "SCHEDULE",
                div().flex().gap(px(S2)).children(kinds),
                &t,
            ))
            .child(field_row(tr::when(), "WHEN", when_body, &t))
            .child(field_row(
                tr::dismissal(),
                "DISMISSAL",
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S1))
                    .child(div().flex().gap(px(S2)).children(acks))
                    .children(ack_blocked.then(|| txt(tr::ack_blocked(), Ty::Micro, t.soft))),
                &t,
            ))
            .child(field_row(
                tr::strength(),
                "STRENGTH",
                self.strength(&devs, window, cx),
                &t,
            ))
            .child(note(ack_note, t.amber, &t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S1))
                    .p(px(S3))
                    .border_1()
                    .border_color(t.line)
                    .id("preview")
                    .role(Role::Group)
                    .aria_label(tr::next_two())
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(txt(tr::next_two(), Ty::Sub, t.ink))
                            .child(txt(tr::device_vs_server(), Ty::Micro, t.soft)),
                    )
                    .children(preview_rows),
            )
            .overflow_y_scrollbar();
        // 입력란이 길어도 저장과 오류는 늘 보인다.
        let form = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(S3))
            .child(form)
            .children(
                self.form_err
                    .clone()
                    .map(|e| note(e, t.danger, &t).id("form-err").role(Role::Alert)),
            )
            .children(self.notice_line(window, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pr(px(S6))
                    .child(txt(tr::no_command(), Ty::Caption, t.soft))
                    .child(save),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(S6))
            .p(px(S6))
            .child(form)
            .child(self.receiver_preview(&t, cx))
    }

    /// 알림음을 고르면 화면과 음량을 함께 정한다. 고르지 않으면 받는 기기의 설정을 따른다.
    fn strength(&mut self, devs: &[Device], window: &Window, cx: &mut Context<Self>) -> Div {
        let t = draw::theme();
        let blocked = d::alert_blockers(&self.targets, devs);
        let now = self.alert;
        let mut chip = |key: &str, label: String, to: Option<AlertStyle>| {
            let ok = to.is_none() || blocked.is_empty();
            self.choice(
                &format!("strength-{key}"),
                label,
                (None, now == to, true, ok),
                window,
                cx,
                move |v, _, cx| {
                    v.alert = to;
                    v.schedule_preview(cx);
                    cx.notify();
                },
            )
        };
        let style = now.unwrap_or_default();
        // 알림음을 바꾸면 화면은 다시 자동으로 맞춘다. 같은 알림음은 고른 화면을 지킨다.
        let tone = |tone| {
            now.filter(|s| s.tone == tone).or(Some(AlertStyle {
                tone,
                screen: AlertScreen::Auto,
                ..style
            }))
        };
        let tones = vec![
            chip("device", tr::by_device(), None),
            chip("ding", tr::ding(), tone(AlertTone::Ding)),
            chip("standard", tr::standard_tone(), tone(AlertTone::Standard)),
            chip("code102", tr::siren(), tone(AlertTone::Code102)),
        ];
        let detail = now.is_some().then(|| {
            let screen = |screen| Some(AlertStyle { screen, ..style });
            let volume = |volume| Some(AlertStyle { volume, ..style });
            let screens = vec![
                chip("auto", tr::screen_auto(), screen(AlertScreen::Auto)),
                chip("popup", tr::popup_only(), screen(AlertScreen::Popup)),
                chip("red", tr::red_alert(), screen(AlertScreen::Red)),
            ];
            let volumes = vec![
                chip("low", tr::volume_low(), volume(Volume::Low)),
                chip("normal", tr::volume_normal(), volume(Volume::Normal)),
                chip("high", tr::volume_high(), volume(Volume::High)),
            ];
            [(tr::screen_label(), screens), (tr::volume_label(), volumes)].map(|(label, chips)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .child(txt(label, Ty::Caption, t.soft))
                    .children(chips)
            })
        });
        div()
            .flex()
            .flex_col()
            .gap(px(S2))
            .child(div().flex().flex_wrap().gap(px(S2)).children(tones))
            .children(detail.map(|rows| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(S6))
                    .gap_y(px(S2))
                    .children(rows)
            }))
            .children(
                (!blocked.is_empty())
                    .then(|| txt(tr::strength_blocked(blocked.join(", ")), Ty::Micro, t.soft)),
            )
    }

    /// 수신 화면 모양만 그린다. 소리·실제 예약 없음.
    fn receiver_preview(&self, t: &Theme, cx: &Context<Self>) -> Stateful<Div> {
        let title = val(&self.i_title, cx);
        let message = val(&self.i_message, cx);
        let (plate, plate_c, foot) = match self.ack {
            Ack::Normal => ("CONFIRM", t.done, tr::rx_normal()),
            Ack::Pin => ("PIN REQUIRED", t.amber, tr::rx_pin()),
            Ack::Server => ("SERVER HOLD", t.amber, tr::rx_server()),
        };
        let first = self.targets.first().and_then(|id| self.device_by(id));
        let target = first.map(|dv| dv.id.clone()).unwrap_or_else(|| "—".into());
        div()
            .w(px(330.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(S3))
            .pl(px(S6))
            .border_l_1()
            .border_color(t.line)
            .id("rx")
            .role(Role::Group)
            .aria_label(tr::rx_preview())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .child(div().px(px(S2)).py(px(2.0)).bg(t.ink).child(txt(
                        target.clone(),
                        Ty::Caption,
                        t.ground,
                    )))
                    .child(div().flex_1().h(px(1.0)).bg(t.ink))
                    .child(txt(tr::rx_preview(), Ty::Caption, t.ink)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S2))
                    .p(px(S3))
                    .border_2()
                    .border_color(t.ink)
                    .bg(t.board)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(S2))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(12.0))
                                    .child(draw::hazard(4.0, 8.0, t.ink).size_full()),
                            )
                            .child(txt(tr::server_alert(), Ty::Micro, t.ink))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(12.0))
                                    .child(draw::hazard(4.0, 8.0, t.ink).size_full()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                txt(
                                    if title.trim().is_empty() {
                                        "—".to_string()
                                    } else {
                                        title
                                    },
                                    Ty::Sub,
                                    t.ink,
                                )
                                .truncate(),
                            )
                            .child(txt(target, Ty::Micro, t.soft)),
                    )
                    .child(div().flex().child(badge(plate, plate_c).border_2()))
                    .child(
                        div()
                            .px(px(S3))
                            .py(px(S2))
                            .border_l_4()
                            .border_color(t.ink)
                            .bg(t.press)
                            .child(txt(
                                if message.trim().is_empty() {
                                    "—".to_string()
                                } else {
                                    message
                                },
                                Ty::Section,
                                t.ink,
                            )),
                    )
                    .child(txt(tr::managed_source(), Ty::Micro, t.soft))
                    .child(txt(foot, Ty::Caption, t.soft)),
            )
            .child(txt(tr::rx_silent(), Ty::Caption, t.soft))
            .child(txt(
                if self.alert.is_some() {
                    tr::rx_server_set()
                } else {
                    tr::rx_settings()
                },
                Ty::Micro,
                t.soft,
            ))
    }

    // ───── 05 기기 연결 ─────

    fn link(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = draw::theme();
        let apply = self.button(
            "bind-apply",
            tr::apply(),
            (None, Btn::Go, true),
            window,
            cx,
            |v, w, cx| match d::check_bind(&val(&v.i_bind, cx)) {
                Ok(addr) => v.send(d::bind(&addr), |v, _, _, _| v.done(tr::bind_saved()), w, cx),
                Err(e) => {
                    v.fail(tr::bind_error(e));
                    cx.notify();
                }
            },
        );
        let advertising = self.snap.mdns.unwrap_or(false);
        let discovery = self.button(
            "lan-discovery",
            if advertising {
                tr::mdns_on()
            } else {
                tr::mdns_off()
            },
            (
                None,
                if advertising { Btn::Go } else { Btn::Plain },
                self.snap.mdns.is_some() && !self.busy,
            ),
            window,
            cx,
            move |v, w, cx| {
                v.send(
                    serde_json::json!({"op":"mdns", "enabled":!advertising}),
                    move |v, _, _, _| v.snap.mdns = Some(!advertising),
                    w,
                    cx,
                );
            },
        );
        let invite_btn = self.button(
            "invite-new",
            tr::new_invite(),
            (None, Btn::Go, listening_bind(&self.snap.bind).is_some()),
            window,
            cx,
            |v, w, cx| {
                v.send(
                    d::op("link.create"),
                    |v, data, _, _| match serde_json::from_value::<d::CreatedLink>(data) {
                        Ok(link) => {
                            // An older poll must not erase the newly issued URL.
                            v.applied_seq = v.fetch_seq + 1;
                            v.links.insert(link.id, link.invite);
                        }
                        Err(_) => v.fail(tr::bad_response()),
                    },
                    w,
                    cx,
                )
            },
        );
        let server = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(S3))
            .p(px(S4))
            .border_2()
            .border_color(t.ink)
            .child(heading(tr::server(), "SERVER", None, &t))
            .child(kv(
                tr::bind_now(),
                listening_bind(&self.snap.bind).map_or_else(tr::no_bind, str::to_owned),
                t.ink,
                &t,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(S2))
                    .child(div().flex_1().child(self.field(
                        &self.i_bind,
                        "f-bind",
                        tr::bind_label(),
                        window,
                        cx,
                    )))
                    .child(apply)
                    .relative()
                    .children(guide::probe(Target::Bind)),
            )
            .child(txt(tr::bind_hint(), Ty::Micro, t.soft))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S3))
                    .child(discovery)
                    .child(
                        txt(
                            if self.snap.mdns.is_some() {
                                tr::mdns_hint()
                            } else {
                                tr::mdns_requires_lan()
                            },
                            Ty::Micro,
                            t.soft,
                        )
                        .flex_1()
                        .min_w_0(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(txt(tr::one_time_invite(), Ty::Sub, t.ink))
                    .child(guide::mark(Target::Invite, invite_btn)),
            )
            .child(txt(tr::invite_hint(), Ty::Caption, t.soft))
            .child(kv(tr::scope_label(), tr::scope_value(), t.ink, &t))
            .child(kv(tr::private_label(), tr::not_allowed(), t.amber, &t))
            .id("link-server")
            .overflow_y_scrollbar();
        let mut cards = Vec::new();
        let now = Timestamp::now().as_second();
        for i in (0..self.snap.invites.len()).rev() {
            let invite = &self.snap.invites[i];
            let left = invite.expires.saturating_sub(now);
            if left <= 0 {
                continue;
            }
            let id = invite.id.clone();
            let cancel_id = id.clone();
            let cancel = self.button(
                &format!("cancel-link-{i}"),
                tr::delete(),
                (None, Btn::Danger, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::CancelLink(cancel_id.clone()), w, cx),
            );
            let mut actions = div().flex().items_center().gap(px(S2));
            let can_copy = self.links.contains_key(&id);
            if can_copy {
                let key = id.clone();
                let copy = self.button(
                    &format!("copy-link-{i}"),
                    tr::copy(),
                    (None, Btn::Plain, !self.busy),
                    window,
                    cx,
                    move |v, _, cx| {
                        if let Some(url) = v.links.get(&key) {
                            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                            v.done(tr::copied());
                            if let Some(n) = &mut v.notice {
                                n.invite = Some(key.clone());
                            }
                            cx.notify();
                        }
                    },
                );
                actions = actions.child(guide::mark(Target::Copy, copy));
            }
            let ttl = tr::expires_in(format!("{:02}:{:02}", left / 60, left % 60));
            cards.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S2))
                    .p(px(S3))
                    .border_1()
                    .border_color(t.line)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(badge(tr::waiting(), t.amber))
                            .child(txt(ttl, Ty::CodeSm, t.ink)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(S2))
                            .child(txt(id, Ty::CodeSm, t.soft).flex_1().min_w_0().truncate())
                            .child(actions.child(cancel)),
                    )
                    .children((!can_copy).then(|| txt(tr::copy_origin(), Ty::Caption, t.soft)))
                    .into_any_element(),
            );
        }
        let count = cards.len() + self.snap.devices.len() + self.snap.pending.len();
        if !cards.is_empty() {
            cards.insert(0, txt(tr::waiting(), Ty::Sub, t.ink).into_any_element());
        }
        if !self.snap.devices.is_empty() {
            cards.push(txt(tr::linked_devices(), Ty::Sub, t.ink).into_any_element());
        }
        for i in 0..self.snap.devices.len() {
            let dv = &self.snap.devices[i];
            let name = dv.label().to_owned();
            let link = dv.link_id.as_ref().unwrap_or(&dv.id).clone();
            let status = tr::link_text(dv.link());
            let state = link_badge(dv, &t);
            let target = dv.clone();
            let delete = self.button(
                &format!("remove-link-{i}"),
                tr::revoke(),
                (None, Btn::Danger, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::Revoke(target.clone()), w, cx),
            );
            cards.push(
                div()
                    .id(SharedString::from(format!("linked-{i}")))
                    .role(Role::Group)
                    .aria_label(format!("{name} · {status} · {link}"))
                    .flex()
                    .flex_col()
                    .gap(px(S2))
                    .p(px(S3))
                    .border_1()
                    .border_color(t.line)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(S2))
                            .child(txt(name, Ty::Label, t.ink).flex_1().min_w_0().truncate())
                            .child(state),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(S2))
                            .child(txt(link, Ty::CodeSm, t.soft).flex_1().min_w_0().truncate())
                            .child(delete),
                    )
                    .into_any_element(),
            );
        }
        let pending = self.snap.pending.clone();
        if !pending.is_empty() {
            cards.push(txt(tr::approval_requests(), Ty::Sub, t.ink).into_any_element());
            cards.push(note(tr::compare_both(), t.amber, &t).into_any_element());
        }
        for (i, p) in pending.iter().enumerate() {
            let (activity, color) = match p.responding {
                Some(true) => (tr::responding(), t.done),
                Some(false) => (tr::poll_stale(), t.amber),
                None => (tr::status_unknown(), t.soft),
            };
            let stamp = |s: Option<i64>| local_time(s.and_then(|s| Timestamp::from_second(s).ok()));
            let times = tr::poll_times(stamp(p.requested_at), stamp(p.last_poll));
            let expiry = p
                .remaining_secs
                .map(|s| tr::expires_in(format!("{:02}:{:02}", s / 60, s % 60)));
            let pa = p.clone();
            let approve = self.button(
                &format!("pend-ok-{i}"),
                tr::approve(),
                (None, Btn::Go, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::Approve(pa.clone()), w, cx),
            );
            let pd = p.clone();
            let decline = self.button(
                &format!("pend-no-{i}"),
                tr::decline(),
                (None, Btn::Danger, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::Decline(pd.clone()), w, cx),
            );
            let modes = p
                .modes
                .iter()
                .map(|m| ack_name(m))
                .collect::<Vec<_>>()
                .join(" · ");
            cards.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S2))
                    .p(px(S3))
                    .border_1()
                    .border_color(t.line)
                    .id(SharedString::from(format!("pend-card-{i}")))
                    .role(Role::Group)
                    .aria_label(format!(
                        "{} · {activity} · {times} · {}",
                        tr::request_of(p.name.as_deref().unwrap_or(&p.id)),
                        expiry.as_deref().unwrap_or_default()
                    ))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(badge(activity, color))
                            .children(expiry.map(|s| txt(s, Ty::Caption, t.ink))),
                    )
                    .child(txt(times, Ty::Caption, t.ink))
                    .child(txt(tr::request_id(), Ty::Micro, t.soft))
                    .child(txt(p.id.clone(), Ty::Section, t.amber))
                    .child(kv(
                        tr::requesting_device(),
                        p.name.clone().unwrap_or_else(|| "—".into()),
                        t.ink,
                        &t,
                    ))
                    .child(kv(
                        tr::timezone(),
                        p.tz.clone().unwrap_or_else(|| "—".into()),
                        t.ink,
                        &t,
                    ))
                    .child(kv(
                        tr::allowed_modes(),
                        if modes.is_empty() {
                            "—".into()
                        } else {
                            modes
                        },
                        t.ink,
                        &t,
                    ))
                    .child(txt(tr::fingerprint(), Ty::Micro, t.soft))
                    .child(txt(
                        p.fingerprint.clone().unwrap_or_else(|| "—".into()),
                        Ty::CodeSm,
                        t.ink,
                    ))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(S2))
                            .child(decline)
                            .child(approve),
                    )
                    .into_any_element(),
            );
        }
        let requests = div()
            .id("pending")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(S3))
            .p(px(S4))
            .border_2()
            .border_color(t.ink)
            .child(heading(
                tr::requests(),
                "LINKS",
                Some(txt(format!("{count:02}"), Ty::Code, t.amber).into_any_element()),
                &t,
            ))
            .child(note(tr::links_hint(), t.amber, &t))
            .children(if cards.is_empty() {
                vec![txt(tr::invite_none(), Ty::Caption, t.soft).into_any_element()]
            } else {
                cards
            })
            .overflow_y_scrollbar();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(S3))
            .p(px(S6))
            .children(self.notice_line(window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(S6))
                    .child(server)
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .child(requests)
                            .children(guide::probe(Target::Devices)),
                    ),
            )
    }

    // ───── 06 자동화 ─────

    fn agent(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = draw::theme();
        let now = Timestamp::now();
        let profiles = self.snap.profiles.clone();
        let paused = self.snap.paused;
        let mut cards = Vec::new();
        for (i, p) in profiles.iter().enumerate() {
            let st = p.state(paused, now);
            let (sl, sc) = match st {
                d::ProfileState::Active => (tr::profile_active(), t.done),
                d::ProfileState::Paused => (tr::automation_paused(), t.amber),
                d::ProfileState::Expired => (tr::profile_expired(), t.soft),
            };
            let filtered = self.audit_filter.as_deref() == Some(p.name.as_str());
            let name = p.name.clone();
            let withdraw = self.button(
                &format!("prof-revoke-{i}"),
                tr::withdraw(),
                (None, Btn::Danger, true),
                window,
                cx,
                move |v, w, cx| v.open_modal(Modal::Withdraw(name.clone()), w, cx),
            );
            let devices = p
                .devices
                .iter()
                .map(|id| {
                    self.device_by(id)
                        .map(|dv| dv.label().to_string())
                        .unwrap_or_else(|| id.clone())
                })
                .collect::<Vec<_>>()
                .join(", ");
            let grant = |r: &str| p.rights.iter().any(|x| x == r);
            let body = div()
                .flex()
                .flex_col()
                .gap(px(S1))
                .p(px(S3))
                .border_1()
                .border_color(if filtered { t.ink } else { t.line })
                .when(filtered, |d| d.bg(t.press))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(txt(p.name.clone(), Ty::Sub, t.ink))
                        .child(badge(sl, sc)),
                )
                .child(kv(tr::targets(), devices, t.ink, &t))
                .child(kv(
                    tr::hours(),
                    format!("{:02}:00 – {:02}:00", p.start, p.end),
                    t.ink,
                    &t,
                ))
                .child(kv(
                    tr::rights(),
                    p.rights
                        .iter()
                        .map(|r| tr::right(r))
                        .collect::<Vec<_>>()
                        .join(", "),
                    t.ink,
                    &t,
                ))
                .child(kv(
                    tr::modes(),
                    p.modes
                        .iter()
                        .map(|m| ack_name(m))
                        .collect::<Vec<_>>()
                        .join(" · "),
                    t.ink,
                    &t,
                ))
                .child(kv(
                    tr::release_right(),
                    if grant("occurrence.release") {
                        tr::granted()
                    } else {
                        tr::no_right()
                    },
                    t.amber,
                    &t,
                ))
                .child(kv(tr::pin_right(), tr::no_right(), t.amber, &t))
                .child(kv(tr::limit(), tr::per_hour(p.limit), t.ink, &t))
                .child(kv(
                    tr::expires(),
                    local_hms(p.expires.as_deref()),
                    t.ink,
                    &t,
                ))
                .child(kv(
                    tr::own_only(),
                    if p.own_only { tr::yes() } else { tr::no() },
                    t.ink,
                    &t,
                ));
            let name = p.name.clone();
            let card = self
                .hit(
                    hit(format!("prof-{i}"), Role::ListItem, tr::filter_by(&p.name)),
                    body,
                    window,
                    cx,
                    move |v, _, cx| {
                        v.audit_filter = if v.audit_filter.as_deref() == Some(name.as_str()) {
                            None
                        } else {
                            Some(name.clone())
                        };
                        cx.notify();
                    },
                )
                .aria_selected(filtered);
            cards.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S1))
                    .child(card)
                    .child(div().flex().justify_end().child(withdraw)),
            );
        }
        let add = self.button(
            "prof-add",
            tr::add_profile(),
            (None, Btn::Go, !self.profile_form),
            window,
            cx,
            |v, w, cx| v.open_profile_form(w, cx),
        );
        let left = div()
            .id("profiles")
            .w(px(340.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(S3))
            .p(px(S4))
            .pr(px(S6))
            .border_2()
            .border_color(t.ink)
            .child(heading(tr::profiles(), "PROFILES", Some(add), &t))
            .child(note(tr::offline_no_remind(), t.ink, &t))
            .children(if cards.is_empty() {
                vec![div().child(txt(tr::no_profiles(), Ty::Caption, t.soft))]
            } else {
                cards
            })
            .overflow_y_scrollbar();
        let right = if self.profile_form {
            self.profile_form(window, cx)
        } else {
            self.audit(&t)
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(S3))
            .p(px(S6))
            .children(self.notice_line(window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(S6))
                    .child(left)
                    .child(right),
            )
    }

    fn audit(&self, t: &Theme) -> AnyElement {
        let rows: Vec<Div> = self
            .snap
            .audit
            .iter()
            .filter(|a| {
                self.audit_filter
                    .as_deref()
                    .is_none_or(|f| a.by.as_deref() == Some(f))
            })
            .map(|a| {
                let who = d::actor(a.by.as_deref());
                let c = match who {
                    d::Actor::User => t.done,
                    d::Actor::Operator => t.ink,
                    d::Actor::Agent(_) => t.amber,
                    d::Actor::Unknown => t.soft,
                };
                let detail = [
                    a.device_id.clone(),
                    a.reason.clone(),
                    Some(d::result_text(&a.result)).filter(|s| !s.is_empty()),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("  /  ");
                div()
                    .flex()
                    .gap(px(S3))
                    .py(px(S2))
                    .border_b_1()
                    .border_color(t.line)
                    .child(div().mt(px(S1)).size(px(10.0)).flex_none().bg(c))
                    .child(
                        txt(local_hms(a.at.as_deref()), Ty::CodeSm, t.soft)
                            .w(px(120.0))
                            .flex_none(),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(txt(
                                format!("{} · {}", tr::actor_name(&who), tr::op_name(&a.op)),
                                Ty::Label,
                                t.ink,
                            ))
                            .child(txt(detail, Ty::Micro, t.soft)),
                    )
            })
            .collect();
        let title = match &self.audit_filter {
            Some(f) => tr::audit_of(f),
            None => tr::audit(),
        };
        div()
            .id("audit")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(S2))
            .child(heading(title, "AUDIT LOG", None, t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .id("audit-list")
                    .role(Role::List)
                    .aria_label(tr::audit())
                    .children(if rows.is_empty() {
                        vec![txt(tr::no_records(), Ty::Caption, t.soft)]
                    } else {
                        rows
                    }),
            )
            .child(txt(tr::audit_legend(), Ty::Micro, t.soft))
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn profile_form(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = draw::theme();
        let devs = self.snap.devices.clone();
        let mut dev_chips = Vec::new();
        for dv in &devs {
            let on = self.pdraft.devices.contains(&dv.id);
            let id = dv.id.clone();
            dev_chips.push(self.choice(
                &format!("pd-{}", dv.id),
                dv.label().to_string(),
                (Some(dv.id.clone().into()), on, false, true),
                window,
                cx,
                move |v, _, cx| {
                    d::toggle(&mut v.pdraft.devices, &id);
                    cx.notify();
                },
            ));
        }
        let mut rights = Vec::new();
        for r in d::RIGHTS {
            let on = self.pdraft.rights.iter().any(|x| x == r);
            rights.push(self.choice(
                &format!("pr-{r}"),
                tr::right(r),
                (Some(r.into()), on, false, true),
                window,
                cx,
                move |v, _, cx| {
                    d::toggle(&mut v.pdraft.rights, r);
                    cx.notify();
                },
            ));
        }
        let mut modes = Vec::new();
        for a in Ack::ALL {
            let on = self.pdraft.modes.iter().any(|x| x == a.key());
            modes.push(self.choice(
                &format!("pm-{}", a.key()),
                tr::ack(a),
                (Some(tr::ack_en(a).into()), on, false, true),
                window,
                cx,
                move |v, _, cx| {
                    d::toggle(&mut v.pdraft.modes, a.key());
                    cx.notify();
                },
            ));
        }
        let own = self.pdraft.own_only;
        let own_chip = self.choice(
            "p-own",
            tr::own_only(),
            (None, own, false, true),
            window,
            cx,
            |v, _, cx| {
                v.pdraft.own_only = !v.pdraft.own_only;
                cx.notify();
            },
        );
        let cancel = self.button(
            "p-cancel",
            tr::cancel(),
            (None, Btn::Plain, true),
            window,
            cx,
            |v, _, cx| {
                v.profile_form = false;
                cx.notify();
            },
        );
        let issue = self.button(
            "p-issue",
            tr::issue(),
            (None, Btn::Go, true),
            window,
            cx,
            |v, w, cx| v.issue_profile(w, cx),
        );
        let small = |e: Div| div().w(px(90.0)).child(e);
        div()
            .id("pform")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(S3))
            .pr(px(S3))
            .child(heading(tr::add_profile(), "NEW PROFILE", None, &t))
            .child(field_row(
                tr::profile_name(),
                "NAME",
                self.field(&self.i_pname, "f-pname", tr::profile_name(), window, cx),
                &t,
            ))
            .child(field_row(
                tr::targets(),
                "DEVICES",
                div().flex().flex_wrap().gap(px(S2)).children(dev_chips),
                &t,
            ))
            .child(field_row(
                tr::rights(),
                "RIGHTS",
                div().flex().flex_wrap().gap(px(S2)).children(rights),
                &t,
            ))
            .child(note(tr::release_default_off(), t.amber, &t))
            .child(field_row(
                tr::modes(),
                "MODES",
                div().flex().gap(px(S2)).children(modes),
                &t,
            ))
            .child(field_row(
                tr::hours(),
                "HOURS",
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .child(small(self.field(
                        &self.i_pstart,
                        "f-pstart",
                        tr::start_hour(),
                        window,
                        cx,
                    )))
                    .child(txt("–", Ty::Body, t.ink))
                    .child(small(self.field(
                        &self.i_pend,
                        "f-pend",
                        tr::end_hour(),
                        window,
                        cx,
                    )))
                    .child(txt(tr::hours_hint(), Ty::Micro, t.soft)),
                &t,
            ))
            .child(field_row(
                tr::limit(),
                "LIMIT",
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .child(small(self.field(
                        &self.i_plimit,
                        "f-plimit",
                        tr::limit(),
                        window,
                        cx,
                    )))
                    .child(txt(tr::limit_hint(), Ty::Micro, t.soft)),
                &t,
            ))
            .child(field_row(
                tr::expires(),
                "EXPIRES",
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .child(small(self.field(
                        &self.i_pdays,
                        "f-pdays",
                        tr::expires(),
                        window,
                        cx,
                    )))
                    .child(txt(tr::days_hint(), Ty::Micro, t.soft)),
                &t,
            ))
            .child(field_row(
                tr::scope(),
                "SCOPE",
                div().flex().child(own_chip),
                &t,
            ))
            .children(
                self.pform_err
                    .clone()
                    .map(|e| note(e, t.danger, &t).id("pform-err").role(Role::Alert)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(S2))
                    .child(cancel)
                    .child(issue),
            )
            .overflow_y_scrollbar()
            .into_any_element()
    }

    // ───── 확인 창 ─────

    fn modal_view(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let t = draw::theme();
        let m = self.modal.as_ref()?;
        let dev_name = |id: &str| {
            self.device_by(id)
                .map(|dv| dv.label().to_string())
                .unwrap_or_else(|| id.to_string())
        };
        let occ_line = |o: &Occurrence| {
            let tz = self.device_by(&o.device_id).and_then(|dv| dv.tz.clone());
            let when =
                o.at.as_deref()
                    .and_then(|s| zoned(s, tz.as_deref()))
                    .map(|z| z.strftime("%m.%d %H:%M %Z").to_string())
                    .unwrap_or_else(|| "—".into());
            format!("{} · {when} · {}", dev_name(&o.device_id), o.title)
        };
        let (title, lines, warn, inp, ok, danger): ModalSpec = match m {
            Modal::Release(o) => (
                tr::release_q(),
                vec![occ_line(o), tr::alert_text(&o.message)],
                Some(tr::release_warn()),
                Some((self.i_reason.clone(), "m-reason", tr::reason())),
                tr::release_go(),
                false,
            ),
            Modal::Reschedule(o, tz) => (
                tr::reschedule_q(),
                vec![occ_line(o), tr::reschedule_tz(tz)],
                Some(tr::reschedule_warn()),
                Some((self.i_when.clone(), "m-when", tr::new_time())),
                tr::reschedule(),
                false,
            ),
            Modal::Skip(o) => (
                tr::skip_q(),
                vec![occ_line(o)],
                Some(tr::skip_warn()),
                None,
                tr::skip(),
                true,
            ),
            Modal::Reissue(o) => (
                tr::reissue_q(),
                vec![occ_line(o)],
                Some(tr::reissue_warn()),
                None,
                tr::reissue_pin(),
                true,
            ),
            Modal::Rename(dv) => (
                tr::rename_q(),
                vec![dv.id.clone()],
                None,
                Some((self.i_rename.clone(), "m-rename", tr::device_name())),
                tr::save(),
                false,
            ),
            Modal::CancelLink(id) => (
                tr::cancel_link(),
                vec![id.clone()],
                None,
                None,
                tr::delete(),
                true,
            ),
            Modal::Revoke(dv) => (
                tr::revoke_q(),
                vec![format!("{} · {}", dv.label(), dv.id)],
                Some(tr::revoke_warn()),
                None,
                tr::revoke(),
                true,
            ),
            Modal::Delete(s) => (
                tr::delete_q(),
                vec![format!("{} · {}", dev_name(&s.device_id), s.title)],
                Some(tr::delete_warn()),
                None,
                tr::delete(),
                true,
            ),
            Modal::Approve(p) => (
                tr::approve_q(),
                vec![
                    format!("{}: {}", tr::request_id(), p.id),
                    format!(
                        "{}: {}",
                        tr::requesting_device(),
                        p.name.clone().unwrap_or_else(|| "—".into())
                    ),
                    format!(
                        "{}: {}",
                        tr::fingerprint(),
                        p.fingerprint.clone().unwrap_or_else(|| "—".into())
                    ),
                    format!(
                        "{}: {}",
                        tr::allowed_modes(),
                        p.modes
                            .iter()
                            .map(|m| ack_name(m))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    ),
                ],
                Some(tr::approve_warn()),
                None,
                tr::approve(),
                false,
            ),
            Modal::Decline(p) => (
                tr::decline_q(),
                vec![p.id.clone()],
                None,
                None,
                tr::decline(),
                true,
            ),
            Modal::Issue(p) => (
                tr::issue_q(),
                vec![
                    format!("{}: {}", tr::profile_name(), p.name),
                    format!("{}: {}", tr::targets(), p.devices.join(", ")),
                    format!(
                        "{}: {}",
                        tr::rights(),
                        p.rights
                            .iter()
                            .map(|r| tr::right(r))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    format!(
                        "{}: {}",
                        tr::modes(),
                        p.modes
                            .iter()
                            .map(|m| ack_name(m))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    ),
                    format!(
                        "{}: {:02}:00 – {:02}:00 · {}",
                        tr::hours(),
                        p.start,
                        p.end,
                        tr::per_hour(p.limit)
                    ),
                    format!("{}: {}", tr::expires(), local_hms(p.expires.as_deref())),
                ],
                Some(tr::issue_warn()),
                None,
                tr::issue(),
                false,
            ),
            Modal::Withdraw(name) => (
                tr::withdraw_q(),
                vec![name.clone()],
                Some(tr::withdraw_warn()),
                None,
                tr::withdraw(),
                true,
            ),
            Modal::Stop => (
                tr::stop_q(),
                vec![],
                Some(tr::stop_warn()),
                None,
                tr::stop(),
                true,
            ),
        };
        let field = inp.map(|(e, key, label)| {
            field_row(
                label.clone(),
                "",
                self.field(&e, key, label, window, cx),
                &t,
            )
        });
        let enabled = !matches!(m, Modal::Stop) || !cx.global::<Runtime>().switching;
        let cancel = self.button(
            "m-cancel",
            tr::cancel(),
            (None, Btn::Plain, true),
            window,
            cx,
            |v, _, cx| v.close_modal(cx),
        );
        let go = self.button(
            MODAL_OK,
            ok,
            (None, if danger { Btn::Danger } else { Btn::Go }, enabled),
            window,
            cx,
            |v, w, cx| v.confirm(w, cx),
        );
        let err = self
            .notice
            .as_ref()
            .filter(|n| n.tone == Tone::Err)
            .map(|n| {
                note(n.text.clone(), t.danger, &t)
                    .id("modal-err")
                    .role(Role::Alert)
            });
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(t.scrim)
                .child(
                    div()
                        .id("modal")
                        .w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap(px(S3))
                        .p(px(S6))
                        .bg(t.ground)
                        .border_2()
                        .border_color(t.ink)
                        .role(Role::AlertDialog)
                        .aria_label(title.clone())
                        .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
                            if e.keystroke.key == "escape" {
                                v.close_modal(cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            txt(title, Ty::Section, t.ink)
                                .id("modal-title")
                                .role(Role::Heading),
                        )
                        .children(lines.into_iter().map(|l| txt(l, Ty::Caption, t.ink)))
                        .children(warn.map(|w| txt(w, Ty::Body, t.amber)))
                        .children(field)
                        .children(err)
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(S3))
                                .child(cancel)
                                .child(go),
                        ),
                ),
        )
    }
}

impl Render for ConsoleView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_guide(cx);
        if guide::orphaned_focus(Place::Console, window) {
            window.defer(cx, |w, cx| w.blur(cx));
        }
        let t = draw::theme();
        let back = |v: &mut Self, window: &Window, cx: &mut Context<Self>| {
            let back = v.button(
                "nav-back",
                tr::back(),
                (None, Btn::Plain, true),
                window,
                cx,
                |v, _, cx| v.go(Screen::Console, cx),
            );
            guide::mark(Target::Back, back)
        };
        let (sub, actions, body) = match self.screen {
            Screen::Console => {
                let has_dev = self
                    .device()
                    .is_some_and(|dv| dv.link() != d::Link::Suspended);
                let pending = self.snap.pending.len();
                let add = self.button(
                    "nav-add",
                    tr::add_schedule(),
                    (Some("ADD"), Btn::Go, has_dev),
                    window,
                    cx,
                    |v, w, cx| v.open_editor(None, w, cx),
                );
                let agent = self.button(
                    "nav-agent",
                    tr::automation(),
                    (Some("AGENT"), Btn::Plain, true),
                    window,
                    cx,
                    |v, _, cx| v.go(Screen::Agent, cx),
                );
                let link_label = if pending > 0 {
                    tr::link_pending(pending)
                } else {
                    tr::link_devices()
                };
                let link = self.button(
                    "nav-link",
                    link_label,
                    (
                        Some("LINK"),
                        if pending > 0 { Btn::Go } else { Btn::Plain },
                        true,
                    ),
                    window,
                    cx,
                    |v, _, cx| v.go(Screen::Link, cx),
                );
                let stop = self.button(
                    "nav-stop",
                    tr::stop_server(),
                    (Some("STOP"), Btn::Danger, !cx.global::<Runtime>().switching),
                    window,
                    cx,
                    |v, w, cx| v.open_modal(Modal::Stop, w, cx),
                );
                // 위험 버튼은 하위 화면의 `← 관제로`(맨 오른쪽)와 겹치지 않게 맨 왼쪽에 둔다:
                // 저장 뒤 자동 복귀 직후의 클릭이 서버 중지로 가는 일을 막는다.
                (
                    None,
                    vec![
                        stop,
                        guide::mark(Target::NavAdd, add),
                        agent,
                        guide::mark(Target::NavLink, link),
                    ],
                    self.console(window, cx).into_any_element(),
                )
            }
            Screen::Editor => {
                let sub = Some(SharedString::from(if self.edit.is_some() {
                    tr::editing()
                } else {
                    tr::new_schedule()
                }));
                let b = back(self, window, cx);
                (sub, vec![b], self.editor(window, cx).into_any_element())
            }
            Screen::Link => {
                let b = back(self, window, cx);
                (
                    Some(SharedString::from(tr::pairing())),
                    vec![b],
                    self.link(window, cx).into_any_element(),
                )
            }
            Screen::Agent => {
                let pause = if self.snap.paused {
                    self.button(
                        "nav-auto-resume",
                        tr::resume_automation(),
                        (None, Btn::Go, true),
                        window,
                        cx,
                        |v, w, cx| {
                            v.send(
                                d::op("automation.resume"),
                                |v, _, _, _| v.done(tr::automation_resumed()),
                                w,
                                cx,
                            )
                        },
                    )
                } else {
                    self.button(
                        "nav-auto-pause",
                        tr::pause_automation(),
                        (None, Btn::Danger, true),
                        window,
                        cx,
                        |v, w, cx| {
                            v.send(
                                d::op("automation.pause"),
                                |v, _, _, _| v.done(tr::automation_paused_note()),
                                w,
                                cx,
                            )
                        },
                    )
                };
                let b = back(self, window, cx);
                (
                    Some(SharedString::from("AGENT CONTROL")),
                    vec![pause, b],
                    self.agent(window, cx).into_any_element(),
                )
            }
        };
        let (page_ko, page_en) = match self.screen {
            Screen::Console => (tr::console_title(), "SERVER CONSOLE"),
            Screen::Editor => (tr::editor_title(), "SCHEDULE"),
            Screen::Link => (tr::pairing(), "PAIRING"),
            Screen::Agent => (tr::agent_title(), "AGENT / CLI"),
        };
        let header = self.header(sub, actions);
        let footer = self.footer(window, cx);
        let modal = self.modal_view(window, cx);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.ground)
            .text_color(t.ink)
            .ty(Ty::Ui)
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_end()
                    .gap(px(S2))
                    .px(px(S6))
                    .pt(px(S4))
                    .child(
                        txt(page_ko, Ty::Title, t.ink)
                            .id("page-title")
                            .role(Role::Heading),
                    )
                    .children(en(page_en, &t)),
            )
            .child(body)
            .child(footer)
            .children(modal)
            .children(guide::overlay(Place::Console))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_cannot_confirm_but_space_can_cancel() {
        let confirm = activation_key(MODAL_OK);
        let cancel = activation_key("m-cancel");
        assert_ne!(confirm, Some(KeyboardButton::Enter));
        assert_ne!(confirm, Some(KeyboardButton::Space));
        assert_eq!(cancel, Some(KeyboardButton::Space));
        assert_ne!(cancel, Some(KeyboardButton::Enter));
    }
}
