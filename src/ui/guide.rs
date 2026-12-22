//! 모드별 첫 사용 가이드. 눌러야 할 실제 버튼을 강조하고, 사용자가 누르면 다음 단계로 넘어간다.
//!
//! - 단계는 클릭을 가로채지 않고 화면 상태(`Facts`)에서 정한다(`advance`). 폼을 취소하거나 화면을 옮기면
//!   안내도 따라 돌아간다. 가이드는 등록·승인·저장을 대신하지 않는다.
//! - 어두운 막은 그림뿐이라 막 아래의 모든 버튼이 그대로 눌린다. 경보가 울리면 가이드를 숨긴다.
//! - 활성 언어처럼 GPUI 스레드 하나가 상태를 갖는다. 끝내거나 건너뛴 모드만 `settings.json`에 남긴다.

use super::console::i18n as console_tr;
use super::hud::fonts::{HudText, HudType, mixed};
use super::hud::i18n as tr;
use super::hud::parts::HudButton;
use super::hud::theme::{HudTheme, dim};
use super::runtime::{self, Runtime};
use super::window::managed;
use gpui::prelude::*;
use gpui::{
    Anchor, AnyElement, App, Bounds, Entity, FocusHandle, Pixels, Role, Window, anchored, canvas,
    div, fill, point, px,
};
use kanseito::mode::Mode;
use kanseito::settings;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

const STEPS: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    // 로컬
    Pick,
    Fields,
    Save,
    Pause,
    Resume,
    Settings,
    // 서버
    Link,
    Bind,
    Invite,
    Copy,
    Wait,
    Linked,
    Add,
    Compose,
    Applied,
    // 클라이언트
    Join,
    Open,
    Agree,
    Managed,
    Alert,
}

impl Step {
    fn first(mode: Mode) -> Step {
        match mode {
            Mode::Local => Step::Pick,
            Mode::Server => Step::Link,
            Mode::Client => Step::Join,
        }
    }

    /// 사용자에게 보이는 5단계 중 몇 번째인지. 한 단계 안의 작은 동작은 같은 번호를 쓴다.
    fn number(self) -> u8 {
        match self {
            Step::Pick | Step::Link | Step::Join => 1,
            Step::Fields | Step::Bind | Step::Open => 2,
            Step::Save | Step::Invite | Step::Copy | Step::Agree => 3,
            Step::Pause | Step::Resume | Step::Wait | Step::Linked | Step::Managed => 4,
            Step::Settings | Step::Add | Step::Compose | Step::Applied | Step::Alert => 5,
        }
    }
}

/// 가이드를 그리는 창.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Hud,
    Console,
    Panel,
}

/// 강조할 실제 요소.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Pick,
    Form,
    Save,
    Pause,
    Settings,
    OpenConsole,
    NavLink,
    Bind,
    Invite,
    Copy,
    Devices,
    Back,
    NavAdd,
    Compose,
    Schedules,
    OpenPanel,
    Offer,
    Allow,
    Agree,
    Managed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Editor,
    Link,
    Agent,
}

/// 관제창에서 읽은 상태.
#[derive(Clone, Copy, Debug)]
pub struct ConsoleFacts {
    pub page: Page,
    pub listening: bool,
    pub invites: usize,
    /// 이 창에서 다시 복사할 수 있는 초대가 있다.
    pub copyable: bool,
    /// 방금 초대 링크를 복사했다.
    pub copied: bool,
    pub devices: usize,
    pub schedules: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum Facts {
    Local {
        timers: usize,
        /// 고른 타이머의 일시정지·재개 버튼이 있으면, 지금 멈춰 있는지.
        paused: Option<bool>,
        /// 새 타이머 폼이 열려 있으면 필수 칸을 채웠는지.
        form: Option<bool>,
        settings: bool,
    },
    /// server 모드의 메인 창. 관제창이 닫혀 있으면 여는 버튼을 안내한다.
    ServerHud {
        console: bool,
    },
    Console(ConsoleFacts),
    Client {
        panel: bool,
        offer: bool,
        /// 초대 링크 열기를 먼저 허용해야 하는 PC(Windows).
        allow: bool,
        paired: bool,
    },
}

/// 가이드 중에 새로 생긴 것만 성공으로 본다. 그사이 줄어든 개수도 따라간다.
#[derive(Clone, Copy, Debug)]
struct Base {
    timers: usize,
    devices: usize,
    schedules: usize,
}

impl Default for Base {
    fn default() -> Self {
        Base {
            timers: usize::MAX,
            devices: usize::MAX,
            schedules: usize::MAX,
        }
    }
}

/// 한 번에 한 칸 옮긴다. 그대로면 같은 단계, 끝났으면 `None`.
fn advance(step: Step, facts: &Facts, base: &mut Base) -> Option<Step> {
    use Step::*;
    Some(match *facts {
        Facts::ServerHud { .. } => step,
        Facts::Local {
            timers,
            paused,
            form,
            settings,
        } => {
            base.timers = base.timers.min(timers);
            match (step, form) {
                (Pick | Save, Some(false)) => Fields,
                (Pick | Fields, Some(true)) => Save,
                (Pick | Fields | Save, None) if timers > base.timers => Pause,
                (Fields | Save, None) => Pick,
                (Pause | Resume, _) if paused.is_none() => Settings,
                (Pause, _) if paused == Some(true) => Resume,
                (Resume, _) if paused == Some(false) => Settings,
                (Settings, _) if settings => return None,
                _ => step,
            }
        }
        Facts::Console(f) => {
            base.devices = base.devices.min(f.devices);
            base.schedules = base.schedules.min(f.schedules);
            match step {
                Invite | Copy | Wait if f.devices > base.devices => Linked,
                Link if f.page == Page::Link => Bind,
                Bind | Invite | Copy if f.page != Page::Link => Link,
                Bind if f.listening => Invite,
                Invite if f.copyable => Copy,
                Copy if f.copied => Wait,
                Copy if !f.copyable => Invite,
                Wait if f.invites == 0 && !f.copyable => Invite,
                Linked | Add if f.devices == 0 => Invite,
                Linked if f.page == Page::Home => Add,
                Add if f.page == Page::Editor => Compose,
                // 저장하면 화면이 먼저 바뀌고 새 예약은 다음 응답에 온다. 그사이 `Add`로 돌아가 있어도 잇는다.
                Add | Compose if f.page != Page::Editor && f.schedules > base.schedules => Applied,
                Compose if f.page != Page::Editor => Add,
                _ => step,
            }
        }
        Facts::Client {
            panel,
            offer,
            paired,
            ..
        } => match step {
            Join | Open | Agree if paired => Managed,
            Managed | Alert if !paired => Join,
            Join if panel => Open,
            Open | Agree if !panel => Join,
            Open if offer => Agree,
            Agree if !offer => Open,
            _ => step,
        },
    })
}

/// 누르지 않고도 넘어갈 수 있는 단계의 버튼.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Forward {
    To(Step),
    Done,
}

fn forward(step: Step, facts: &Facts) -> Option<Forward> {
    use Forward::*;
    match (step, facts) {
        // 이미 만든 타이머·연결된 기기가 있으면 새로 만들지 않아도 된다.
        (Step::Pick, Facts::Local { timers: 1.., .. }) => Some(To(Step::Pause)),
        (Step::Pause | Step::Resume, _) => Some(To(Step::Settings)),
        (Step::Invite | Step::Copy | Step::Wait, Facts::Console(f)) if f.devices > 0 => {
            Some(To(Step::Linked))
        }
        (Step::Copy, _) => Some(To(Step::Wait)),
        (Step::Add, Facts::Console(f)) if f.schedules > 0 => Some(To(Step::Applied)),
        (Step::Managed, _) => Some(To(Step::Alert)),
        (Step::Settings | Step::Applied | Step::Alert, _) => Some(Done),
        _ => None,
    }
}

/// 말풍선 자리. 사용자가 읽거나 고쳐야 할 칸을 가리지 않는 곳을 단계마다 고른다.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Put {
    /// 대상 아래(모자라면 위).
    Below,
    /// 대상 오른쪽으로 `gap`만큼 떨어진 빈자리.
    Beside { gap: f32, width: f32 },
    /// 창 아래에서 이만큼 띄운 가운데.
    Bottom(f32),
    /// 예약 화면의 미리보기 아래 빈자리.
    Corner,
}

#[derive(Clone, Debug, PartialEq)]
struct Card {
    number: u8,
    target: Option<Target>,
    title: String,
    body: String,
    forward: Option<Forward>,
    /// 기다리거나, 서버 지문을 읽거나, 예약 칸을 채우는 단계는 화면을 어둡게 하지 않는다.
    dim: bool,
    put: Put,
}

/// 이 창에 지금 보일 안내. 다른 창에서 이어지는 단계면 없다.
fn card(step: Step, facts: &Facts) -> Option<Card> {
    let (target, title, body) = match *facts {
        Facts::ServerHud { console: true } => return None,
        Facts::ServerHud { console: false } => (
            Some(Target::OpenConsole),
            tr::guide_console(),
            tr::guide_console_body(tr::server_console()),
        ),
        Facts::Local { timers, paused, .. } => match step {
            Step::Pick => (
                Some(Target::Pick),
                tr::guide_pick(),
                tr::guide_pick_body(if timers == 0 {
                    tr::countdown()
                } else {
                    tr::add()
                }),
            ),
            Step::Fields => (
                Some(Target::Form),
                tr::guide_fields(),
                tr::guide_fields_body().into(),
            ),
            Step::Save => (
                Some(Target::Save),
                tr::guide_save(),
                tr::guide_save_body(tr::save()),
            ),
            Step::Pause | Step::Resume if paused == Some(true) => (
                Some(Target::Pause),
                tr::guide_resume(),
                tr::guide_resume_body(tr::resume()),
            ),
            Step::Pause | Step::Resume => (
                Some(Target::Pause),
                tr::guide_pause(),
                tr::guide_pause_body(tr::pause()),
            ),
            Step::Settings => (
                Some(Target::Settings),
                tr::guide_settings(),
                tr::guide_settings_body(tr::settings_menu()),
            ),
            _ => return None,
        },
        Facts::Console(f) => match (step, f.page) {
            (Step::Link, Page::Home) => (
                Some(Target::NavLink),
                tr::guide_link(),
                tr::guide_link_body(console_tr::link_devices()),
            ),
            (Step::Bind, Page::Link) => (
                Some(Target::Bind),
                tr::guide_bind(),
                tr::guide_bind_body(console_tr::apply()),
            ),
            (Step::Invite, Page::Link) => (
                Some(Target::Invite),
                tr::guide_invite(),
                tr::guide_invite_body(console_tr::new_invite()),
            ),
            (Step::Copy, Page::Link) => (
                Some(Target::Copy),
                tr::guide_copy(),
                tr::guide_copy_body(console_tr::copy()),
            ),
            (Step::Wait, Page::Link) => (
                Some(Target::Devices),
                tr::guide_wait(),
                tr::guide_wait_body().into(),
            ),
            (Step::Linked, Page::Link) => (
                Some(Target::Back),
                tr::guide_linked(),
                tr::guide_linked_body(console_tr::back()),
            ),
            (Step::Add, Page::Home) => (
                Some(Target::NavAdd),
                tr::guide_add(),
                tr::guide_add_body(console_tr::add_schedule()),
            ),
            (Step::Compose, Page::Editor) => (
                Some(Target::Compose),
                tr::guide_compose(),
                tr::guide_compose_body(console_tr::save()),
            ),
            (Step::Applied, Page::Home) => (
                Some(Target::Schedules),
                tr::guide_applied(),
                tr::guide_applied_body(console_tr::applied()),
            ),
            // 다른 화면에 있으면 이어 갈 화면으로 돌아오는 길만 알려 준다.
            (Step::Link | Step::Add | Step::Applied, _) => (
                Some(Target::Back),
                tr::guide_return(),
                tr::guide_return_body(console_tr::back()),
            ),
            _ => return None,
        },
        Facts::Client { allow, .. } => match step {
            Step::Join => (
                Some(Target::OpenPanel),
                tr::guide_join(),
                tr::guide_join_body(managed::title()),
            ),
            Step::Open if allow => (
                Some(Target::Allow),
                tr::guide_open(),
                tr::guide_open_allow(managed::allow_links()),
            ),
            Step::Open => (
                Some(Target::Offer),
                tr::guide_open(),
                tr::guide_open_body().into(),
            ),
            Step::Agree => (
                Some(Target::Agree),
                tr::guide_agree(),
                tr::guide_agree_body(managed::agree()),
            ),
            Step::Managed => (
                Some(Target::Managed),
                tr::guide_managed(),
                tr::guide_managed_body().into(),
            ),
            Step::Alert => (
                Some(Target::Managed),
                tr::guide_alert(),
                tr::guide_alert_body(managed::confirm()),
            ),
            _ => return None,
        },
    };
    Some(Card {
        number: step.number(),
        target,
        title: title.into(),
        body,
        forward: forward(step, facts),
        dim: !matches!(step, Step::Wait | Step::Agree | Step::Compose)
            && (target != Some(Target::Back) || step == Step::Linked),
        put: match (step, target) {
            // 가운데 폼의 오른쪽 여백.
            (Step::Fields | Step::Save, _) => Put::Beside {
                gap: 36.,
                width: 224.,
            },
            // 지문·권한 선택이 버튼 위에 있다. `취소` 버튼까지 비켜 둔다.
            (Step::Agree, _) => Put::Beside {
                gap: 120.,
                width: 290.,
            },
            (_, Some(Target::Allow)) => Put::Beside {
                gap: 24.,
                width: 290.,
            },
            // 강조 칸이 서버 알람 항목까지 이어지므로 바로 아래에 두지 않는다.
            (Step::Open | Step::Managed | Step::Alert, _) => Put::Bottom(24.),
            (Step::Compose, _) => Put::Corner,
            _ => Put::Below,
        },
    })
}

/// 클라이언트 단계는 메인 창과 연결 창에 나눠 보인다.
fn client_card(place: Place, step: Step, facts: &Facts) -> Option<Card> {
    match (place, step) {
        (Place::Hud, Step::Open | Step::Agree) | (Place::Panel, Step::Join) => None,
        (Place::Panel, Step::Managed | Step::Alert) => Some(Card {
            number: step.number(),
            target: None,
            title: tr::guide_joined().into(),
            body: tr::guide_joined_body().into(),
            forward: None,
            dim: false,
            // `관리 연결 폐기…` 버튼 위.
            put: Put::Bottom(120.),
        }),
        _ => card(step, facts),
    }
}

struct Run {
    step: Step,
    base: Base,
    /// 처음 실행한 가이드(다시 보기 아님)의 첫 판정 전.
    auto: bool,
}

#[derive(Default)]
struct Slot {
    card: Option<Card>,
    /// 이번 프레임에 그려진 대상 위치.
    fresh: Option<Bounds<Pixels>>,
    /// 말풍선이 쓰는 위치. `None`이면 아직 재지 않아 말풍선을 그리지 않는다.
    placed: Option<Option<Bounds<Pixels>>>,
}

struct State {
    home: PathBuf,
    mode: Mode,
    run: Option<Run>,
    slots: [Slot; 3],
    focus: [FocusHandle; 2],
}

thread_local! {
    static GUIDE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// 떠 있는 알림 창 수.
    static ALERTS: Cell<usize> = const { Cell::new(0) };
}

/// 알림 창이 닫힐 때까지 모든 창의 가이드를 숨긴다. 닫히면 하던 단계에서 이어진다.
pub fn yield_to<T: 'static>(alert: &Entity<T>, cx: &mut App) {
    ALERTS.set(ALERTS.get() + 1);
    cx.observe_release(alert, |_, cx| {
        ALERTS.set(ALERTS.get() - 1);
        refresh(cx);
    })
    .detach();
    refresh(cx);
}

/// 안내 중이면 모든 창을 다시 그린다.
pub fn refresh(cx: &mut App) {
    if active() {
        cx.refresh_windows();
    }
}

/// 이번 실행의 모드로 준비한다. 설정을 읽지 못했으면 스스로 시작하지 않는다(다시 보기는 된다).
pub fn init(home: &Path, mode: Mode, cx: &App) {
    let loaded = settings::load(home);
    let start = loaded.error.is_none() && !loaded.settings.guide_seen.contains(&mode);
    let state = State {
        home: home.to_path_buf(),
        mode,
        run: start.then(|| Run {
            step: Step::first(mode),
            base: Base::default(),
            auto: true,
        }),
        slots: Default::default(),
        focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
    };
    GUIDE.set(Some(state));
}

pub fn active() -> bool {
    GUIDE.with_borrow(|g| g.as_ref().is_some_and(|s| s.run.is_some()))
}

/// 설정의 `가이드 다시 보기`. 켜진 모드의 안내를 처음부터 보인다.
pub fn restart(cx: &mut App) {
    let mode = GUIDE.with_borrow_mut(|g| {
        let s = g.as_mut()?;
        s.run = Some(Run {
            step: Step::first(s.mode),
            base: Base::default(),
            auto: false,
        });
        Some(s.mode)
    });
    if mode == Some(Mode::Server) {
        runtime::open_console(cx);
    }
    cx.refresh_windows();
}

/// 완료·건너뛰기. 모드를 바꾸는 저장과 겹치면 끝난 뒤 기록한다.
fn finish(cx: &mut App) {
    let done = GUIDE.with_borrow_mut(|g| {
        let s = g.as_mut()?;
        s.run = None;
        s.slots = Default::default();
        Some((s.home.clone(), s.mode))
    });
    let Some((home, mode)) = done else {
        return;
    };
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        while cx.update(|cx| cx.global::<Runtime>().switching) {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        // 설정 창 저장과 같은 스레드에서 읽고 써야 서로의 값을 지우지 않는다.
        cx.update(|_| {
            if let Err(e) = settings::mark_guide_seen(&home, mode) {
                eprintln!("kanseito: guide state not saved: {e}");
            }
        });
    })
    .detach();
}

/// 렌더 첫머리에서 부른다. 단계를 맞추고 이 창의 안내를 정한다. 다른 모달(`blocked`)이나 알림 창이 있으면 숨긴다.
pub fn sync(place: Place, facts: &Facts, blocked: bool, cx: &mut App) {
    let blocked = blocked || ALERTS.get() > 0;
    let (moved, ended) = GUIDE.with_borrow_mut(|g| {
        let Some(s) = g.as_mut() else {
            return (false, false);
        };
        let Some(run) = s.run.as_mut() else {
            return (false, false);
        };
        let before = run.step;
        if let Facts::Local { timers, .. } = facts
            && std::mem::take(&mut run.auto)
            && *timers > 0
        {
            // 이미 타이머를 쓰던 사람에게 첫 타이머 만들기를 시키지 않는다.
            run.step = Step::Pause;
        }
        // 한 화면 상태로 여러 칸이 이미 끝났을 수 있다. 상한은 단계 수보다 크면 된다.
        for _ in 0..8 {
            match advance(run.step, facts, &mut run.base) {
                None => {
                    // 끝낸 프레임에 지난 안내를 한 번 더 그리지 않는다.
                    s.run = None;
                    s.slots = Default::default();
                    return (false, true);
                }
                Some(next) if next == run.step => break,
                Some(next) => run.step = next,
            }
        }
        let card = if blocked {
            None
        } else {
            client_card(place, run.step, facts)
        };
        let slot = &mut s.slots[place as usize];
        if slot.card.as_ref().map(|c| (c.number, c.target))
            != card.as_ref().map(|c| (c.number, c.target))
        {
            slot.placed = None;
        }
        slot.card = card;
        slot.fresh = None;
        (before != run.step, false)
    });
    if ended {
        cx.defer(finish);
    } else if moved {
        // 다른 창의 안내도 새 단계로 다시 그린다.
        cx.defer(|cx| cx.refresh_windows());
    }
}

/// 단계는 그대로 두고 이 창의 안내만 잠시 감춘다.
pub fn hide(place: Place) {
    GUIDE.with_borrow_mut(|g| {
        if let Some(s) = g {
            s.slots[place as usize] = Slot::default();
        }
    });
}

/// 보이는 가이드 버튼. 모달의 Tab 순환에 붙인다.
pub fn focus_order(place: Place) -> Vec<FocusHandle> {
    GUIDE.with_borrow(|g| {
        let Some(s) = g else { return Vec::new() };
        match s.slots[place as usize].card.as_ref().map(|c| c.forward) {
            Some(None) => s.focus[..1].to_vec(),
            Some(Some(Forward::To(_))) => s.focus.to_vec(),
            Some(Some(Forward::Done)) => s.focus[1..].to_vec(),
            None => Vec::new(),
        }
    })
}

/// 사라진 가이드 버튼에 키보드 포커스가 남았는지. 그대로 두면 창의 단축키와 모달의 Tab·Esc가 듣지 않는다.
pub fn orphaned_focus(place: Place, window: &Window) -> bool {
    let shown = focus_order(place);
    GUIDE.with_borrow(|g| {
        g.as_ref().is_some_and(|s| {
            s.focus
                .iter()
                .any(|f| f.is_focused(window) && !shown.contains(f))
        })
    })
}

/// 강조 대상의 위치를 재는 투명 조각. 지금 안내하는 대상일 때만 생긴다. 부모는 `.relative()`여야 한다.
pub fn probe(target: Target) -> Option<AnyElement> {
    let place = GUIDE.with_borrow(|g| {
        g.as_ref()?
            .slots
            .iter()
            .position(|s| s.card.as_ref().is_some_and(|c| c.target == Some(target)))
    })?;
    Some(
        canvas(
            move |b, window, _| {
                // 스크롤에 가려진 대상은 보이는 만큼만 강조한다.
                let seen = b.intersect(&window.content_mask().bounds);
                if seen.size.width <= px(0.) || seen.size.height <= px(0.) {
                    return;
                }
                GUIDE.with_borrow_mut(|g| {
                    if let Some(s) = g {
                        // 같은 대상이 여럿이면 먼저 그린 것(가장 위)을 쓴다.
                        s.slots[place].fresh.get_or_insert(seen);
                    }
                })
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element(),
    )
}

/// 버튼처럼 크기가 정해진 요소를 강조 대상으로 감싼다. 안내 중이 아니면 그대로 둔다.
pub fn mark(target: Target, el: impl IntoElement) -> AnyElement {
    match probe(target) {
        Some(probe) => div()
            .relative()
            .flex_none()
            .child(el)
            .child(probe)
            .into_any_element(),
        None => el.into_any_element(),
    }
}

/// 창의 맨 마지막 자식으로 그린다. 막은 마우스를 받지 않고 말풍선만 받는다.
pub fn overlay(place: Place) -> Option<AnyElement> {
    let (card, placed, focus) = GUIDE.with_borrow(|g| {
        let s = g.as_ref()?;
        let slot = &s.slots[place as usize];
        Some((slot.card.clone()?, slot.placed, s.focus.clone()))
    })?;
    let t = HudTheme::normal();
    let dim_rest = card.dim;
    let veil = canvas(
        move |view, window, cx| {
            let (rect, moved) = GUIDE.with_borrow_mut(|g| {
                let Some(s) = g else { return (None, false) };
                let slot = &mut s.slots[place as usize];
                let rect = slot.fresh.take().filter(|r| r.intersects(&view));
                (rect, slot.placed.replace(rect) != Some(rect))
            });
            if moved {
                window.defer(cx, |w, _| w.refresh());
            }
            rect
        },
        move |view, rect, window, _| paint_veil(view, rect, dim_rest, &t, window),
    )
    .absolute()
    .inset_0()
    .size_full();
    let bubble = placed.map(|rect| {
        let corner = card.put == Put::Corner;
        let (spot, bottom) = match (rect, card.put) {
            (_, Put::Corner) => (None, 56.),
            (_, Put::Bottom(b)) => (None, b),
            (None, _) => (None, 48.),
            (Some(r), Put::Below) => (Some((r, Anchor::BottomLeft, point(px(0.), px(14.)))), 0.),
            (Some(r), Put::Beside { gap, .. }) => {
                (Some((r, Anchor::TopRight, point(px(gap), px(0.)))), 0.)
            }
        };
        let body = bubble(card, focus, &t);
        match spot {
            Some((r, corner, offset)) => anchored()
                .anchor(Anchor::TopLeft)
                .attach(r, corner)
                .offset(offset)
                .snap_to_window_with_margin(px(10.))
                .child(body)
                .into_any_element(),
            None => div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(bottom))
                .flex()
                .map(|d| {
                    if corner {
                        d.justify_end().pr(px(dim::S6))
                    } else {
                        d.justify_center()
                    }
                })
                .child(body)
                .into_any_element(),
        }
    });
    Some(
        div()
            .absolute()
            .inset_0()
            .child(veil)
            .children(bubble)
            .into_any_element(),
    )
}

fn paint_veil(
    view: Bounds<Pixels>,
    rect: Option<Bounds<Pixels>>,
    dim_rest: bool,
    t: &HudTheme,
    window: &mut Window,
) {
    let shade = t.scrim.opacity(0.75);
    let Some(hole) = rect.map(|r| r.dilate(px(5.)).intersect(&view)) else {
        if dim_rest {
            window.paint_quad(fill(view, shade));
        }
        return;
    };
    let edge = |l, t, r, b| Bounds::from_corners(point(l, t), point(r, b));
    if dim_rest {
        for b in [
            edge(view.left(), view.top(), view.right(), hole.top()),
            edge(view.left(), hole.bottom(), view.right(), view.bottom()),
            edge(view.left(), hole.top(), hole.left(), hole.bottom()),
            edge(hole.right(), hole.top(), view.right(), hole.bottom()),
        ] {
            window.paint_quad(fill(b, shade));
        }
    }
    let w = px(3.);
    for b in [
        edge(hole.left(), hole.top(), hole.right(), hole.top() + w),
        edge(hole.left(), hole.bottom() - w, hole.right(), hole.bottom()),
        edge(hole.left(), hole.top(), hole.left() + w, hole.bottom()),
        edge(hole.right() - w, hole.top(), hole.right(), hole.bottom()),
    ] {
        window.paint_quad(fill(b, t.done));
    }
}

fn bubble(card: Card, focus: [FocusHandle; 2], t: &HudTheme) -> AnyElement {
    let count = format!("{} / {STEPS}", card.number);
    let aria = format!("{} {count} · {} · {}", tr::guide(), card.title, card.body);
    let [skip_focus, next_focus] = focus;
    // 마지막 단계에서는 `완료`가 건너뛰기를 겸한다.
    let skip = (card.forward != Some(Forward::Done)).then(|| {
        HudButton::new("guide-skip", tr::guide_skip(), "")
            .small()
            .theme(*t)
            .track_focus(&skip_focus)
            .tab_stop(true)
            .accessibility_id("guide-skip")
            .on_click(|_, _, cx| finish(cx))
    });
    let next = card.forward.map(|f| {
        let label = match f {
            Forward::To(_) => tr::guide_next(),
            Forward::Done => tr::done(),
        };
        HudButton::new("guide-next", label, "")
            .small()
            .go()
            .theme(*t)
            .track_focus(&next_focus)
            .tab_stop(true)
            .accessibility_id("guide-next")
            .on_click(move |_, _, cx| match f {
                Forward::Done => finish(cx),
                Forward::To(step) => {
                    GUIDE.with_borrow_mut(|g| {
                        if let Some(run) = g.as_mut().and_then(|s| s.run.as_mut()) {
                            run.step = step;
                        }
                    });
                    cx.refresh_windows();
                }
            })
    });
    div()
        .id("guide")
        .role(Role::Group)
        .aria_label(aria)
        .occlude()
        .w(px(match card.put {
            Put::Beside { width, .. } => width,
            Put::Corner => 305.,
            Put::Below | Put::Bottom(_) => 320.,
        }))
        .flex()
        .flex_col()
        .gap(px(dim::S2))
        .p(px(dim::S3))
        .bg(t.ground)
        .border_2()
        .border_color(t.done)
        .rounded(px(dim::RADIUS))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(dim::S2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(t.ink)
                        .hud_type(HudType::Sub)
                        .child(mixed(card.title, HudType::Sub)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(t.done)
                        .hud_type(HudType::CodeSm)
                        .child(count),
                ),
        )
        .child(
            div()
                .w_full()
                .text_color(t.ink_soft)
                .hud_type(HudType::Ui)
                .child(mixed(card.body, HudType::Ui)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(dim::S2))
                .children(skip)
                .children(next),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(mut step: Step, facts: Facts, base: &mut Base) -> Option<Step> {
        for _ in 0..8 {
            let next = advance(step, &facts, base)?;
            if next == step {
                return Some(step);
            }
            step = next;
        }
        panic!("{step:?} never settles for {facts:?}");
    }

    fn local(timers: usize, paused: bool, form: Option<bool>) -> Facts {
        Facts::Local {
            timers,
            paused: (timers > 0).then_some(paused),
            form,
            settings: false,
        }
    }

    #[test]
    fn local_steps_follow_the_form_and_only_a_new_timer_counts() {
        let mut b = Base::default();
        let mut go = |s, f| settle(s, f, &mut b);
        // 이미 2개가 있는 상태에서 다시 보기: 기존 타이머는 새로 만든 것으로 치지 않는다.
        assert_eq!(go(Step::Pick, local(2, false, None)), Some(Step::Pick));
        assert_eq!(
            go(Step::Pick, local(2, false, Some(false))),
            Some(Step::Fields)
        );
        assert_eq!(
            go(Step::Fields, local(2, false, Some(true))),
            Some(Step::Save)
        );
        assert_eq!(
            go(Step::Save, local(2, false, Some(false))),
            Some(Step::Fields)
        );
        assert_eq!(go(Step::Save, local(2, false, None)), Some(Step::Pick));
        assert_eq!(go(Step::Save, local(3, false, None)), Some(Step::Pause));
        assert_eq!(go(Step::Pause, local(3, true, None)), Some(Step::Resume));
        assert_eq!(
            go(Step::Resume, local(3, false, None)),
            Some(Step::Settings)
        );
        assert_eq!(go(Step::Pause, local(0, false, None)), Some(Step::Settings));
        // 이미 끝났거나 승인 전이라 멈출 버튼이 없는 타이머.
        let finished = Facts::Local {
            timers: 3,
            paused: None,
            form: None,
            settings: false,
        };
        assert_eq!(go(Step::Pause, finished), Some(Step::Settings));
        let opened = Facts::Local {
            timers: 3,
            paused: Some(false),
            form: None,
            settings: true,
        };
        assert_eq!(go(Step::Settings, opened), None);
        assert_eq!(forward(Step::Pick, &local(0, false, None)), None);
        assert!(forward(Step::Pick, &local(1, false, None)).is_some());
    }

    const HOME: ConsoleFacts = ConsoleFacts {
        page: Page::Home,
        listening: false,
        invites: 0,
        copyable: false,
        copied: false,
        devices: 0,
        schedules: 0,
    };

    #[test]
    fn server_steps_wait_for_a_new_device_and_survive_page_changes() {
        let mut b = Base::default();
        let mut go = |s, f| settle(s, Facts::Console(f), &mut b);
        let link = ConsoleFacts {
            page: Page::Link,
            ..HOME
        };
        let bound = ConsoleFacts {
            listening: true,
            ..link
        };
        assert_eq!(go(Step::Link, HOME), Some(Step::Link));
        assert_eq!(go(Step::Link, link), Some(Step::Bind));
        assert_eq!(go(Step::Bind, HOME), Some(Step::Link));
        assert_eq!(go(Step::Link, bound), Some(Step::Invite));
        // 목록에 아직 없어도 방금 만든 링크는 복사할 수 있다. 곧바로 복사해도 되돌아가지 않는다.
        let made = ConsoleFacts {
            copyable: true,
            ..bound
        };
        assert_eq!(go(Step::Invite, made), Some(Step::Copy));
        let copied = ConsoleFacts {
            copied: true,
            ..made
        };
        assert_eq!(go(Step::Copy, copied), Some(Step::Wait));
        let waiting = ConsoleFacts {
            invites: 1,
            ..bound
        };
        assert_eq!(go(Step::Wait, waiting), Some(Step::Wait));
        let away = ConsoleFacts {
            page: Page::Agent,
            ..waiting
        };
        assert_eq!(go(Step::Wait, away), Some(Step::Wait));
        assert_eq!(card(Step::Wait, &Facts::Console(away)), None);
        // 다른 화면에서 다시 보기를 눌러도 안내가 사라지지 않는다.
        for page in [Page::Editor, Page::Agent] {
            let c = card(Step::Link, &Facts::Console(ConsoleFacts { page, ..HOME })).unwrap();
            assert_eq!(c.target, Some(Target::Back));
        }
        // 초대가 만료되면 다시 만들게 한다.
        assert_eq!(go(Step::Wait, bound), Some(Step::Invite));
        let joined = ConsoleFacts {
            devices: 1,
            ..bound
        };
        assert_eq!(go(Step::Wait, joined), Some(Step::Linked));
        let home = ConsoleFacts {
            page: Page::Home,
            ..joined
        };
        assert_eq!(go(Step::Linked, home), Some(Step::Add));
        let editor = ConsoleFacts {
            page: Page::Editor,
            ..joined
        };
        assert_eq!(go(Step::Add, editor), Some(Step::Compose));
        assert_eq!(go(Step::Compose, home), Some(Step::Add));
        let saved = ConsoleFacts {
            schedules: 1,
            ..home
        };
        assert_eq!(go(Step::Compose, saved), Some(Step::Applied));
        // 저장 직후 화면은 돌아왔지만 새 예약이 아직 응답에 없던 경우.
        assert_eq!(go(Step::Compose, home), Some(Step::Add));
        assert_eq!(go(Step::Add, saved), Some(Step::Applied));
    }

    #[test]
    fn a_server_with_devices_is_not_forced_to_link_another() {
        let mut b = Base::default();
        let facts = Facts::Console(ConsoleFacts {
            page: Page::Link,
            listening: true,
            devices: 1,
            ..HOME
        });
        assert_eq!(settle(Step::Link, facts, &mut b), Some(Step::Invite));
        assert_eq!(
            forward(Step::Invite, &facts),
            Some(Forward::To(Step::Linked))
        );
        let none = Facts::Console(ConsoleFacts {
            page: Page::Link,
            listening: true,
            ..HOME
        });
        assert_eq!(forward(Step::Invite, &none), None);
        assert_eq!(forward(Step::Wait, &none), None);
    }

    fn client(panel: bool, offer: bool, paired: bool) -> Facts {
        Facts::Client {
            panel,
            offer,
            allow: false,
            paired,
        }
    }

    #[test]
    fn client_steps_never_ask_a_paired_device_to_enroll_again() {
        let mut b = Base::default();
        let mut go = |s, f| settle(s, f, &mut b);
        assert_eq!(
            go(Step::Join, client(false, false, false)),
            Some(Step::Join)
        );
        assert_eq!(go(Step::Join, client(true, false, false)), Some(Step::Open));
        assert_eq!(go(Step::Join, client(true, true, false)), Some(Step::Agree));
        assert_eq!(
            go(Step::Agree, client(true, false, false)),
            Some(Step::Open)
        );
        assert_eq!(
            go(Step::Agree, client(false, false, false)),
            Some(Step::Join)
        );
        for step in [Step::Join, Step::Open, Step::Agree] {
            assert_eq!(go(step, client(false, false, true)), Some(Step::Managed));
        }
        // 동의는 누르지 않고 넘길 수 없다.
        assert_eq!(forward(Step::Agree, &client(true, true, false)), None);
        let paired = client(true, false, true);
        assert_eq!(
            client_card(Place::Panel, Step::Managed, &paired)
                .unwrap()
                .target,
            None
        );
        assert_eq!(
            client_card(Place::Hud, Step::Open, &client(true, false, false)),
            None
        );
    }

    #[test]
    fn every_action_step_names_the_real_button_in_every_language() {
        for (language, _, _) in tr::LANGUAGES {
            tr::activate(language);
            let console = |page| Facts::Console(ConsoleFacts { page, ..HOME });
            let allow = Facts::Client {
                panel: true,
                offer: false,
                allow: true,
                paired: false,
            };
            let unpaired = client(true, false, false);
            let cases: Vec<(Step, Facts, String)> = vec![
                (Step::Pick, local(0, false, None), tr::countdown().into()),
                (Step::Pick, local(1, false, None), tr::add().into()),
                (Step::Save, local(0, false, Some(true)), tr::save().into()),
                (Step::Pause, local(1, false, None), tr::pause().into()),
                (Step::Resume, local(1, true, None), tr::resume().into()),
                (
                    Step::Settings,
                    local(1, false, None),
                    tr::settings_menu().into(),
                ),
                (
                    Step::Link,
                    Facts::ServerHud { console: false },
                    tr::server_console().into(),
                ),
                (Step::Link, console(Page::Home), console_tr::link_devices()),
                (Step::Bind, console(Page::Link), console_tr::apply()),
                (Step::Invite, console(Page::Link), console_tr::new_invite()),
                (Step::Copy, console(Page::Link), console_tr::copy()),
                (Step::Linked, console(Page::Link), console_tr::back()),
                (Step::Add, console(Page::Home), console_tr::add_schedule()),
                (Step::Compose, console(Page::Editor), console_tr::save()),
                (Step::Applied, console(Page::Home), console_tr::applied()),
                (Step::Join, unpaired, managed::title().into()),
                (Step::Open, allow, managed::allow_links().into()),
                (Step::Agree, unpaired, managed::agree().into()),
                (Step::Alert, unpaired, managed::confirm().into()),
            ];
            for (step, facts, label) in cases {
                let c = card(step, &facts).unwrap();
                assert!(
                    c.body.contains(&label),
                    "{language:?} {step:?} {label}: {}",
                    c.body
                );
                assert!(!c.title.is_empty() && (1..=STEPS).contains(&c.number));
            }
        }
        tr::activate(tr::UiLang::Ko);
    }
}
