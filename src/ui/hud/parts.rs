//! HUD 부품(Spec·GPUI \"부품 전략\": 크롬은 직접 그리고 gpui-component는 입력 상태·Root·스크롤만).
//! 상태(hover/active/focus/disabled/선택/오류)는 Spec·부품 상태(DS-3) 표 그대로다.
//! GPUI에는 outline이 없어 focus 테두리는 요소 밖으로 내민 절대 위치 테두리로 그린다.

use crate::ui::hud::i18n as tr;
use crate::ui::press::Press;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Background, Canvas, ClickEvent, Div, ElementId,
    FocusHandle, Hsla, KeyboardButton, MouseButton, PathBuilder, Pixels, Point, Role, SharedString,
    Window, canvas, div, linear_color_stop, linear_gradient, point, px, relative,
};
use gpui_component::scroll::ScrollableElement;

use super::fonts::{HudText, HudType, mixed};
use super::geom::{self, ChevronSize, Poly};
use super::logic::{Band, meter_band};
use super::theme::{HudTheme, RAIL_STOPS, dim, opacity};

type ClickFn = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// 갤러리·시안 비교용으로 상태를 고정해 그린다. 앱 화면은 `None`(실제 마우스·포커스)을 쓴다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Force {
    #[default]
    None,
    Hover,
    Active,
    Focus,
}

/// 요소 밖 `offset`px에 2px 테두리(CSS `outline: 2px solid; outline-offset`).
fn ring(color: Hsla, border: f32, offset: f32) -> Div {
    let d = px(-(border + offset + 2.0));
    div()
        .absolute()
        .top(d)
        .left(d)
        .right(d)
        .bottom(d)
        .border_2()
        .border_color(color)
}

/// 버튼·탭 아래 색 바(민트 주 동작, 빨강 삭제, 잉크 선택).
fn bar(color: Hsla, inset: f32, bottom: f32, h: f32) -> Div {
    div()
        .absolute()
        .left(px(inset))
        .right(px(inset))
        .bottom(px(bottom))
        .h(px(h))
        .bg(color)
}

/// 버튼·탭·요일이 함께 쓰는 상호작용: hover = 잉크 테두리, 눌림 = .08 바탕, 비활성 = .45·입력 없음.
struct Interact {
    id: ElementId,
    disabled: bool,
    click_only: bool,
    force: Force,
    focus: Option<FocusHandle>,
    tab_stop: bool,
    tab_index: Option<isize>,
    accessibility_id: Option<SharedString>,
    aria_label: Option<SharedString>,
    role: Option<Role>,
    toggled: Option<bool>,
    on_click: Option<ClickFn>,
}

impl Interact {
    fn new(id: ElementId) -> Self {
        Interact {
            id,
            disabled: false,
            click_only: false,
            force: Force::None,
            focus: None,
            tab_stop: true,
            tab_index: None,
            accessibility_id: None,
            aria_label: None,
            role: None,
            toggled: None,
            on_click: None,
        }
    }

    /// N10a-R1-1: 비활성 상태에서는 잔류 포커스가 있어도 포커스 링을 그리지 않는다.
    fn focused(&self, window: &Window) -> bool {
        !self.disabled
            && (self.force == Force::Focus
                || self.focus.as_ref().is_some_and(|f| f.is_focused(window)))
    }

    /// `base`에 테두리 색·눌림·클릭·포커스를 입힌다. 포커스면 민트 테두리를 `offset`만큼 밖에.
    fn apply(
        self,
        base: Div,
        border: Hsla,
        hover_border: Hsla,
        t: HudTheme,
        offset: f32,
        window: &Window,
    ) -> impl IntoElement {
        let focused = self.focused(window);
        let border = if self.force == Force::Hover {
            hover_border
        } else {
            border
        };
        let mut d = base
            .relative()
            .border_2()
            .rounded(px(dim::RADIUS))
            .border_color(border)
            .when(self.force == Force::Active, |d| d.bg(t.press))
            .when(focused, |d| d.child(ring(t.done, dim::BW, offset)))
            .when(self.disabled, |d| d.opacity(opacity::DISABLED));
        if let Some(f) = &self.focus
            && !self.disabled
        {
            let mut fh = f.clone().tab_stop(self.tab_stop);
            if let Some(idx) = self.tab_index {
                fh = fh.tab_index(idx);
            }
            d = d.track_focus(&fh).tab_stop(self.tab_stop);
            if let Some(idx) = self.tab_index {
                d = d.tab_index(idx);
            }
        }
        let press = t.press;
        let mut s = d.id(self.id);
        let has_role = self.role.is_some();
        if let Some(r) = self.role {
            s = s.role(r);
            if let Some(v) = self.toggled {
                s = s.aria_toggled(if v {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                });
            }
        }
        if let Some(aid) = self.accessibility_id {
            s = s.accessibility_id(aid);
        }
        if let Some(lbl) = self.aria_label {
            s = s.aria_label(lbl);
        }
        if !self.disabled {
            let interactive = self.on_click.is_some()
                || self.focus.is_some()
                || self.force != Force::None
                || has_role;
            if interactive {
                s = s
                    .cursor_pointer()
                    .hover(move |s| s.border_color(hover_border))
                    .active(move |s| s.bg(press));
            }
            if let Some(f) = self.on_click {
                let click_only = self.click_only;
                s = s.on_press(click_only, move |e, w, cx| {
                    // GPUI 0.3은 포커스된 on_click 요소에 Enter·Space로 ClickEvent::Keyboard를 합성한다.
                    // Enter는 승인·삭제·저장을 포함해 모든 HUD 버튼에서 실행하지 않는다(N5-R1-03/04, spec-states).
                    // `click_only` 버튼(승인·거부·삭제)은 Space로도 실행되지 않는다(포인터 클릭만 허용).
                    match e {
                        ClickEvent::Keyboard(_) if click_only => return,
                        ClickEvent::Keyboard(k) if k.button == KeyboardButton::Enter => return,
                        _ => {}
                    }
                    f(e, w, cx);
                });
            }
        }
        s
    }
}

macro_rules! interact_setters {
    () => {
        #[allow(dead_code)]
        pub fn disabled(mut self, v: bool) -> Self {
            self.ia.disabled = v;
            self
        }
        #[allow(dead_code)]
        pub fn force(mut self, f: Force) -> Self {
            self.ia.force = f;
            self
        }
        #[allow(dead_code)]
        pub fn track_focus(mut self, f: &FocusHandle) -> Self {
            self.ia.focus = Some(f.clone());
            self
        }
        #[allow(dead_code)]
        pub fn tab_stop(mut self, v: bool) -> Self {
            self.ia.tab_stop = v;
            self
        }
        #[allow(dead_code)]
        pub fn tab_index(mut self, idx: isize) -> Self {
            self.ia.tab_index = Some(idx);
            self
        }
        #[allow(dead_code)]
        pub fn accessibility_id(mut self, id: impl Into<SharedString>) -> Self {
            self.ia.accessibility_id = Some(id.into());
            self
        }
        #[allow(dead_code)]
        pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
            self.ia.aria_label = Some(label.into());
            self
        }
        pub fn on_click(
            mut self,
            f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        ) -> Self {
            self.ia.on_click = Some(Rc::new(f));
            self
        }
        pub fn theme(mut self, t: HudTheme) -> Self {
            self.theme = t;
            self
        }
    };
}

// ───── 버튼 ─────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnKind {
    /// 기본: 보조 잉크 테두리.
    Plain,
    /// 주 동작: 잉크 테두리 + 민트 바. 한 화면에 하나.
    Go,
    /// 위험(삭제): 보조 잉크 테두리 + 빨강 바.
    Danger,
}

/// 한글 + 영문 라벨 버튼. 큰(64) / 소형(44). 잉크는 hot에서도 주황(`ink_base`).
#[derive(IntoElement)]
pub struct HudButton {
    ia: Interact,
    ko: SharedString,
    en: SharedString,
    kind: BtnKind,
    small: bool,
    theme: HudTheme,
}

impl HudButton {
    pub fn new(
        id: impl Into<ElementId>,
        ko: impl Into<SharedString>,
        en: impl Into<SharedString>,
    ) -> Self {
        HudButton {
            ia: Interact::new(id.into()),
            ko: ko.into(),
            en: en.into(),
            kind: BtnKind::Plain,
            small: false,
            theme: HudTheme::normal(),
        }
    }
    pub fn go(mut self) -> Self {
        self.kind = BtnKind::Go;
        self
    }
    pub fn danger(mut self) -> Self {
        self.kind = BtnKind::Danger;
        self
    }
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    /// 포인터 클릭으로만 동작한다(Enter·Space 키 활성화 차단, N5-R1-03).
    pub fn click_only(mut self) -> Self {
        self.ia.click_only = true;
        self
    }
    interact_setters!();
}

impl RenderOnce for HudButton {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let ink = t.ink_base;
        let border = if self.kind == BtnKind::Go {
            ink
        } else {
            t.ink_soft
        };
        let ko_aria = self.ko.clone();
        let label = div()
            .text_color(ink)
            .whitespace_nowrap()
            .hud_type(if self.small {
                HudType::Label
            } else {
                HudType::Sub
            })
            .child(self.ko);
        let en = tr::secondary(|| {
            div()
                .text_color(t.ink_soft)
                .whitespace_nowrap()
                .hud_type(HudType::EnMicro)
                .child(self.en)
        });
        let bar_color = match self.kind {
            BtnKind::Plain => None,
            BtnKind::Go => Some(t.done),
            BtnKind::Danger => Some(t.danger),
        };
        let base = if self.small {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(dim::S2))
                .h(px(44.))
                .px(px(14.))
                .pb(px(4.))
        } else {
            div()
                .flex()
                .flex_col()
                .justify_start()
                .min_w(px(104.))
                .h(px(64.))
                .pt(px(8.))
                .px(px(10.))
                .pb(px(14.))
        };
        let (bottom, h) = if self.small { (4.0, 3.0) } else { (5.0, 6.0) };
        let mut ia = self.ia;
        if ia.aria_label.is_none() {
            ia.aria_label = Some(ko_aria);
        }
        ia.role = Some(Role::Button);
        let base = base
            .when(tr::lang() == tr::UiLang::En, |d| d.justify_center())
            .flex_none()
            .child(label)
            .children(en)
            .children(bar_color.map(|c| bar(c, 6.0, bottom, h)));
        let base = match self.kind {
            BtnKind::Go => base.bg(t.done_off),
            BtnKind::Danger => base.bg(t.danger.opacity(0.08)),
            BtnKind::Plain => base,
        };
        ia.apply(base, border, ink, t, 3.0, window)
    }
}

// ───── 칩 ─────

/// 상태 칩의 8px 네모. 채운 네모 또는 빈 네모(2px 테두리). 글자는 항상 잉크.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Fill(Hsla),
    Hollow(Hsla),
}

#[derive(IntoElement)]
pub struct HudChip {
    label: SharedString,
    mark: Mark,
    theme: HudTheme,
}

impl HudChip {
    pub fn new(label: impl Into<SharedString>, mark: Mark) -> Self {
        HudChip {
            label: label.into(),
            mark,
            theme: HudTheme::normal(),
        }
    }
    pub fn theme(mut self, t: HudTheme) -> Self {
        self.theme = t;
        self
    }
}

impl RenderOnce for HudChip {
    fn render(self, _w: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let sq = div().size(px(8.)).flex_none();
        let sq = match self.mark {
            Mark::Fill(c) => sq.bg(c),
            Mark::Hollow(c) => sq.border_2().border_color(c),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(24.))
            .px(px(dim::S2))
            .border_2()
            .border_color(t.ink_soft)
            .rounded(px(dim::RADIUS))
            .text_color(t.ink)
            .whitespace_nowrap()
            .hud_type(HudType::Caption)
            .child(sq)
            .child(self.label)
    }
}

// ───── 탭·요일 ─────

/// 종류 탭(폼, 120 폭)과 상태 탭(상세 HUD, 84 폭). 선택 = 잉크 테두리 + 잉크 바.
#[derive(IntoElement)]
pub struct HudTab {
    ia: Interact,
    ko: SharedString,
    en: SharedString,
    width: f32,
    on: bool,
    theme: HudTheme,
}

impl HudTab {
    /// 폼 종류 탭(120).
    pub fn kind(
        id: impl Into<ElementId>,
        ko: impl Into<SharedString>,
        en: impl Into<SharedString>,
    ) -> Self {
        Self::with_width(id, ko, en, 120.0)
    }
    /// 상세 HUD 상태 탭(84).
    pub fn state(
        id: impl Into<ElementId>,
        ko: impl Into<SharedString>,
        en: impl Into<SharedString>,
    ) -> Self {
        Self::with_width(id, ko, en, 84.0)
    }
    fn with_width(
        id: impl Into<ElementId>,
        ko: impl Into<SharedString>,
        en: impl Into<SharedString>,
        width: f32,
    ) -> Self {
        HudTab {
            ia: Interact::new(id.into()),
            ko: ko.into(),
            en: en.into(),
            width,
            on: false,
            theme: HudTheme::normal(),
        }
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    interact_setters!();
}

impl RenderOnce for HudTab {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let border = if self.on { t.ink } else { t.ink_soft };
        let ko_aria = self.ko.clone();
        let base = div()
            .flex_none()
            .w(px(self.width))
            .h(px(64.))
            .pt(px(if tr::lang() == tr::UiLang::En {
                18.
            } else {
                6.
            }))
            .pl(px(10.))
            .text_color(t.ink)
            .child(div().hud_type(HudType::Sub).child(self.ko))
            .children(tr::secondary(|| {
                div()
                    .text_color(t.ink_soft)
                    .hud_type(HudType::EnMicro)
                    .child(self.en)
            }))
            .when(self.on, |d| d.child(bar(t.ink, 6.0, 5.0, 6.0)));
        let mut ia = self.ia;
        if ia.on_click.is_some() || ia.focus.is_some() {
            ia.role = Some(Role::Tab);
            if ia.aria_label.is_none() {
                ia.aria_label = Some(ko_aria);
            }
        }
        // 상세 상태는 읽기 전용이다. 폼의 종류 탭만 버튼 테두리를 쓴다.
        if ia.role.is_none() && ia.force == Force::None {
            return base
                .relative()
                .when(self.on, |d| d.bg(t.ink.opacity(0.14)))
                .border_b_2()
                .border_color(if self.on { t.ink } else { t.line_sub })
                .into_any_element();
        }
        ia.apply(
            base.when(self.on, |d| d.bg(t.press)),
            border,
            t.ink,
            t,
            3.0,
            window,
        )
        .into_any_element()
    }
}

/// 요일 토글(40×40). 켜짐 = 잉크 테두리 + 잉크 바(4px).
#[derive(IntoElement)]
pub struct HudDay {
    ia: Interact,
    label: SharedString,
    on: bool,
    theme: HudTheme,
}

impl HudDay {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        HudDay {
            ia: Interact::new(id.into()),
            label: label.into(),
            on: false,
            theme: HudTheme::normal(),
        }
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    interact_setters!();
}

impl RenderOnce for HudDay {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let border = if self.on { t.ink } else { t.ink_soft };
        let lbl_aria = self.label.clone();
        let base = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(40.))
            .pb(px(4.))
            .text_color(t.ink)
            .hud_type(HudType::Label)
            .child(self.label)
            .when(self.on, |d| d.child(bar(t.ink, 5.0, 4.0, 4.0)));
        let mut ia = self.ia;
        if ia.aria_label.is_none() {
            ia.aria_label = Some(lbl_aria);
        }
        ia.role = Some(Role::Button);
        ia.apply(base, border, t.ink, t, 3.0, window)
    }
}

// ───── 입력 외곽 ─────

/// gpui-component `Input`/`Textarea`(`appearance(false)`)를 감싸는 HUD 테두리.
/// 오류 = 빨강 테두리(포커스 테두리도 빨강), 읽기 전용 = 점선, 비활성 = .45, 포커스 = 잉크 + 민트 테두리.
#[derive(IntoElement)]
pub struct HudField {
    id: ElementId,
    child: AnyElement,
    bad: bool,
    readonly: bool,
    disabled: bool,
    focused: bool,
    force: Force,
    multiline: bool,
    code: bool,
    accessibility_id: Option<SharedString>,
    aria_label: Option<SharedString>,
    theme: HudTheme,
}

impl HudField {
    pub fn new(id: impl Into<ElementId>, child: impl IntoElement) -> Self {
        HudField {
            id: id.into(),
            child: child.into_any_element(),
            bad: false,
            readonly: false,
            disabled: false,
            focused: false,
            force: Force::None,
            multiline: false,
            code: false,
            accessibility_id: None,
            aria_label: None,
            theme: HudTheme::normal(),
        }
    }
    pub fn bad(mut self, v: bool) -> Self {
        self.bad = v;
        self
    }
    pub fn readonly(mut self, v: bool) -> Self {
        self.readonly = v;
        self
    }
    pub fn disabled(mut self, v: bool) -> Self {
        self.disabled = v;
        self
    }
    /// 안쪽 입력의 실제 포커스(`InputState::focus_handle(cx).is_focused(window)`).
    pub fn focused(mut self, v: bool) -> Self {
        self.focused = v;
        self
    }
    pub fn force(mut self, f: Force) -> Self {
        self.force = f;
        self
    }
    pub fn multiline(mut self) -> Self {
        self.multiline = true;
        self
    }
    /// 명령·경로 칸: 고정폭, 합자 끔.
    pub fn code(mut self) -> Self {
        self.code = true;
        self
    }
    pub fn accessibility_id(mut self, id: impl Into<SharedString>) -> Self {
        self.accessibility_id = Some(id.into());
        self
    }
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }
    pub fn theme(mut self, t: HudTheme) -> Self {
        self.theme = t;
        self
    }
}

impl RenderOnce for HudField {
    fn render(self, _w: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let focused = self.focused || self.force == Force::Focus;
        let border = if self.bad {
            t.danger
        } else if focused || self.force == Force::Hover {
            t.ink
        } else {
            t.ink_soft
        };
        let hover = if self.bad { t.danger } else { t.ink };
        let ring_color = if self.bad { t.danger } else { t.done };
        let mut base = div()
            .id(self.id)
            .relative()
            .flex()
            .w_full()
            .px(px(10.))
            .border_2()
            .rounded(px(dim::RADIUS))
            .border_color(border)
            .text_color(t.ink)
            .hud_type(if self.code {
                HudType::Code
            } else {
                HudType::Body
            });
        if self.accessibility_id.is_some() || self.aria_label.is_some() {
            base = base.role(Role::Group);
        }
        if let Some(aid) = self.accessibility_id {
            base = base.accessibility_id(aid);
        }
        if let Some(lbl) = self.aria_label {
            base = base.aria_label(lbl);
        }
        let base = if self.multiline {
            base.items_start().min_h(px(74.)).py(px(6.))
        } else {
            base.items_center().h(px(40.))
        };
        base.when(self.readonly, |d| d.border_dashed())
            .when(self.disabled, |d| d.opacity(opacity::DISABLED))
            .when(!self.disabled, |d| d.hover(move |s| s.border_color(hover)))
            .when(focused, |d| d.child(ring(ring_color, dim::BW, 2.0)))
            .child(div().flex_1().min_w_0().child(self.child))
    }
}

// ───── 진행 막대 ─────

/// 진행 막대: 4px 막대, 기본 간격 3px(미니 바 2px), 색 4구간(40/20/20/20), 꺼진 막대 .16, hot이면 전부 빨강.
/// `done_all`이면 전부 민트, `dimmed`면 켜진 칸도 `.45`(PAUSED). `head_off`는 선택 타이머 맨 앞 막대의 500ms 깜빡임 꺼진 박자.
#[derive(IntoElement)]
pub struct HudMeter {
    n: usize,
    lit: usize,
    height: f32,
    gap: f32,
    hot: bool,
    done_all: bool,
    dimmed: bool,
    head_off: bool,
    theme: HudTheme,
}

impl HudMeter {
    pub fn new(n: usize, lit: usize) -> Self {
        HudMeter {
            n,
            lit,
            height: 76.0,
            gap: 3.0,
            hot: false,
            done_all: false,
            dimmed: false,
            head_off: false,
            theme: HudTheme::normal(),
        }
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }
    pub fn gap(mut self, g: f32) -> Self {
        self.gap = g;
        self
    }
    pub fn hot(mut self, v: bool) -> Self {
        self.hot = v;
        self
    }
    pub fn done_all(mut self, v: bool) -> Self {
        self.done_all = v;
        self
    }
    pub fn dimmed(mut self, v: bool) -> Self {
        self.dimmed = v;
        self
    }
    pub fn head_off(mut self, v: bool) -> Self {
        self.head_off = v;
        self
    }
    pub fn theme(mut self, t: HudTheme) -> Self {
        self.theme = t;
        self
    }
}

/// 막대 구간 색.
pub fn band_color(t: &HudTheme, b: Band) -> Hsla {
    match b {
        Band::Calm => t.meter_calm,
        Band::Mid => t.meter_mid,
        Band::Near => t.meter_near,
        Band::Danger => t.danger,
    }
}

impl RenderOnce for HudMeter {
    fn render(self, _w: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let (n, lit) = (self.n, self.lit.min(self.n));
        div()
            .flex()
            .flex_none()
            .gap(px(self.gap))
            .h(px(self.height))
            .children((0..n).map(|i| {
                let on = self.done_all || i < lit;
                let color = if self.done_all {
                    t.done
                } else if self.hot {
                    t.danger
                } else {
                    band_color(&t, meter_band(i, n))
                };
                let op = if !on {
                    opacity::OFF
                } else if self.dimmed || (self.head_off && i + 1 == lit) {
                    opacity::DISABLED
                } else {
                    1.0
                };
                div()
                    .w(px(4.))
                    .h_full()
                    .flex_none()
                    .rounded(px(dim::RADIUS))
                    .bg(color)
                    .opacity(op)
            }))
    }
}

// ───── 도형(canvas + PathBuilder) ─────

fn paint_polys(
    window: &mut Window,
    origin: Point<Pixels>,
    polys: &[Poly],
    color: impl Into<Background>,
) {
    let mut b = PathBuilder::fill();
    let mut any = false;
    for p in polys.iter().filter(|p| p.len() >= 3) {
        b.move_to(origin + point(px(p[0].0), px(p[0].1)));
        for q in &p[1..] {
            b.line_to(origin + point(px(q.0), px(q.1)));
        }
        b.close();
        any = true;
    }
    if any && let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

/// 진입 시 한 바퀴만 점등한다. GPUI의 일회성 애니메이션은 감속 모드에서 바로 끝난다.
pub fn standby_dial(t: HudTheme, live: bool) -> impl IntoElement {
    let face = div().absolute().inset_0().size_full();
    if !live {
        return face.child(dial_marks(t, 1.)).into_any_element();
    }
    face.with_animation(
        "standby-sweep",
        Animation::new(std::time::Duration::from_millis(720)).with_max_fps(30.),
        move |d, phase| d.child(dial_marks(t, phase)),
    )
    .into_any_element()
}

fn dial_marks(t: HudTheme, phase: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let tick = |i: f32, r: f32| {
                let (x, y) = (i * std::f32::consts::TAU / 60.).sin_cos();
                (x * r, -y * r)
            };
            let mut fine = Vec::new();
            let mut bold = Vec::new();
            let mut lead = Vec::new();
            for i in 0..60 {
                let k = i as f32;
                let (edge, width) = if i % 5 == 0 {
                    (134., 0.16)
                } else {
                    (124., 0.065)
                };
                let group = if k >= phase * 60. {
                    &mut fine
                } else if k >= phase * 60. - 4. && phase < 1. {
                    &mut lead
                } else {
                    &mut bold
                };
                group.push(vec![
                    tick(k - width, 116.),
                    tick(k - width, edge),
                    tick(k + width, edge),
                    tick(k + width, 116.),
                ]);
                let end = k + if i % 5 == 4 { 0.62 } else { 1. };
                let inner = if i % 15 < 5 { 99. } else { 104. };
                group.push(vec![
                    tick(k, inner),
                    tick(k, 106.),
                    tick(end, 106.),
                    tick(end, inner),
                ]);
                fine.push(vec![
                    tick(k, 91.),
                    tick(k, 92.),
                    tick(k + 1., 92.),
                    tick(k + 1., 91.),
                ]);
            }
            paint_polys(window, center, &fine, t.line_sub);
            paint_polys(window, center, &bold, t.ink);
            paint_polys(window, center, &lead, t.done);
        },
    )
    .size_full()
}

/// 7세그 숫자(글꼴이 아니라 도형). 크기는 내용에 맞춰 정해진다(폭 = 글자 수에 비례, 높이 `h`).
pub fn seg7(text: &str, h: f32, color: Hsla) -> Canvas<()> {
    let (polys, w) = geom::seg7(text, h);
    canvas(
        |_, _, _| (),
        move |b, _, window, _| paint_polys(window, b.origin, &polys, color),
    )
    .w(px(w))
    .h(px(h))
    .flex_none()
}

/// #8 밀리초 조합 7세그: `MM:SS`(높이 `h`, 상세 48 / 축소 40) + `.mmm`(높이 `h / 2`, 상세 24 / 축소 20).
/// 7세그는 고정폭이라 숫자가 바뀌어도 전체 폭이 흔들리지 않는다.
pub fn rem_seg(mmss: &str, ms: u32, h: f32, color: Hsla) -> Div {
    let frac = format!(".{:03}", ms % 1000);
    div()
        .flex()
        .flex_none()
        .items_end()
        .gap(px(dim::S1))
        .child(seg7(mmss, h, color))
        .child(seg7(&frac, h / 2.0, color))
}

// ───── N12 선 아이콘·아이콘 버튼·선택 칸·스위치·프리셋 칩 ─────

/// 시안 `window.ICON`(20×20 격자, 획 2px). N13: 최소화·최대화 제거, 접기·펼치기 추가.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudIcon {
    Clock,
    Tune,
    Power,
    Collapse,
    Expand,
    Close,
    Up,
    Down,
}

fn paint_icon(window: &mut Window, origin: Point<Pixels>, size: f32, icon: HudIcon, color: Hsla) {
    let s = size / 20.0;
    let pt = |x: f32, y: f32| origin + point(px(x * s), px(y * s));
    let mut b = PathBuilder::stroke(px((2.0 * s).max(1.5)));
    match icon {
        HudIcon::Clock => {
            // 반지름 7 원(중심 10,10)을 20각형으로 근사.
            let n = 20;
            for i in 0..=n {
                let a = (i as f32) * std::f32::consts::TAU / (n as f32);
                let p = pt(10.0 + 7.0 * a.cos(), 10.0 + 7.0 * a.sin());
                if i == 0 {
                    b.move_to(p);
                } else {
                    b.line_to(p);
                }
            }
            // 시계 바늘 M10 6 v4.5 l3 2
            b.move_to(pt(10.0, 6.0));
            b.line_to(pt(10.0, 10.5));
            b.line_to(pt(13.0, 12.5));
        }
        HudIcon::Tune => {
            // 가로 선 2개 + 슬라이더 노브 2개(사각형)
            b.move_to(pt(3.0, 6.0));
            b.line_to(pt(17.0, 6.0));
            b.move_to(pt(3.0, 14.0));
            b.line_to(pt(17.0, 14.0));
            for (x, y) in [(6.0, 4.0), (11.0, 12.0)] {
                b.move_to(pt(x, y));
                b.line_to(pt(x + 3.0, y));
                b.line_to(pt(x + 3.0, y + 4.0));
                b.line_to(pt(x, y + 4.0));
                b.close();
            }
        }
        HudIcon::Power => {
            // 세로 막대 M10 3 v7 + 아래쪽 호(약 -45° ~ 225° -> 윗부분 열린 원)
            b.move_to(pt(10.0, 3.0));
            b.line_to(pt(10.0, 10.0));
            let steps = 16;
            let start = -42f32.to_radians();
            let end = 222f32.to_radians();
            for i in 0..=steps {
                let a = start + (end - start) * (i as f32 / steps as f32);
                let p = pt(10.0 + 6.0 * a.cos(), 11.0 + 6.0 * a.sin());
                if i == 0 {
                    b.move_to(p);
                } else {
                    b.line_to(p);
                }
            }
        }
        HudIcon::Collapse => {
            // M4 5h12 M6 14l4-4 4 4
            b.move_to(pt(4.0, 5.0));
            b.line_to(pt(16.0, 5.0));
            b.move_to(pt(6.0, 14.0));
            b.line_to(pt(10.0, 10.0));
            b.line_to(pt(14.0, 14.0));
        }
        HudIcon::Expand => {
            // M4 5h12 M6 10l4 4 4-4
            b.move_to(pt(4.0, 5.0));
            b.line_to(pt(16.0, 5.0));
            b.move_to(pt(6.0, 10.0));
            b.line_to(pt(10.0, 14.0));
            b.line_to(pt(14.0, 10.0));
        }
        HudIcon::Close => {
            b.move_to(pt(5.0, 5.0));
            b.line_to(pt(15.0, 15.0));
            b.move_to(pt(15.0, 5.0));
            b.line_to(pt(5.0, 15.0));
        }
        HudIcon::Up => {
            b.move_to(pt(5.0, 13.0));
            b.line_to(pt(10.0, 7.0));
            b.line_to(pt(15.0, 13.0));
        }
        HudIcon::Down => {
            b.move_to(pt(5.0, 7.0));
            b.line_to(pt(10.0, 13.0));
            b.line_to(pt(15.0, 7.0));
        }
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

pub fn hud_icon(icon: HudIcon, size: f32, color: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| paint_icon(window, b.origin, size, icon, color),
    )
    .w(px(size))
    .h(px(size))
    .flex_none()
}

/// 아이콘 버튼(`.ibtn` 40×40, `.ibtn.sm` 36×36).
#[derive(IntoElement)]
pub struct HudIconButton {
    ia: Interact,
    icon: HudIcon,
    small: bool,
    active_bg: bool,
    theme: HudTheme,
}

impl HudIconButton {
    pub fn new(
        id: impl Into<ElementId>,
        icon: HudIcon,
        aria_label: impl Into<SharedString>,
    ) -> Self {
        let mut ia = Interact::new(id.into());
        ia.aria_label = Some(aria_label.into());
        HudIconButton {
            ia,
            icon,
            small: false,
            active_bg: false,
            theme: HudTheme::normal(),
        }
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn active_bg(mut self, v: bool) -> Self {
        self.active_bg = v;
        self
    }

    interact_setters!();
}

impl RenderOnce for HudIconButton {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let ink = t.ink_base;
        let side = if self.small { 36.0 } else { 40.0 };
        let border = if self.active_bg { ink } else { t.ink_soft };
        let base = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(side))
            .when(self.active_bg, |d| d.bg(t.press))
            .child(hud_icon(self.icon, 20.0, ink));
        let mut ia = self.ia;
        ia.role = Some(Role::Button);
        ia.apply(base, border, ink, t, 3.0, window)
    }
}

/// N13 라벨 창 제어 버튼(`.wc-btn`: `[아이콘] 접기`, `[아이콘] 닫기`, 미니 바 `[아이콘] 펼치기`).
/// `WindowControlArea::Drag` 위에서도 안전하게 클릭되도록 항상 `.occlude()`를 적용한다.
#[derive(IntoElement)]
pub struct HudWinCtrlButton {
    ia: Interact,
    icon: HudIcon,
    label: SharedString,
    height: f32,
    theme: HudTheme,
}

impl HudWinCtrlButton {
    pub fn new(
        id: impl Into<ElementId>,
        icon: HudIcon,
        label: impl Into<SharedString>,
        aria_label: impl Into<SharedString>,
    ) -> Self {
        let mut ia = Interact::new(id.into());
        ia.aria_label = Some(aria_label.into());
        HudWinCtrlButton {
            ia,
            icon,
            label: label.into(),
            height: 36.0,
            theme: HudTheme::normal(),
        }
    }

    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }

    interact_setters!();
}

impl RenderOnce for HudWinCtrlButton {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let ink = t.ink_base;
        let base = div()
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(5.))
            .h(px(self.height))
            .px(px(10.))
            .text_color(ink)
            .whitespace_nowrap()
            .child(hud_icon(self.icon, 15.0, ink))
            .child(div().hud_type(HudType::Ui).child(self.label));
        let mut ia = self.ia;
        ia.role = Some(Role::Button);
        ia.apply(base, t.ink_soft, ink, t, 3.0, window)
    }
}

/// 선택 칸(`.opt`): 단일(라디오) 또는 다중(토글). 선택 = 잉크 테두리 + 하단 4px 잉크 바.
#[derive(IntoElement)]
pub struct HudOption {
    ia: Interact,
    label: SharedString,
    on: bool,
    compact: bool,
    language: Option<tr::UiLang>,
    theme: HudTheme,
}

impl HudOption {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        HudOption {
            ia: Interact::new(id.into()),
            label: label.into(),
            on: false,
            compact: false,
            language: None,
            theme: HudTheme::normal(),
        }
    }

    pub fn on(mut self, v: bool) -> Self {
        self.on = v;
        self
    }

    /// 설정 알림 방식·시간 피커 모드용 34px 소형 높이.
    pub fn language(mut self, language: tr::UiLang) -> Self {
        self.language = Some(language);
        self
    }
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    interact_setters!();
}

impl RenderOnce for HudOption {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let ink = t.ink_base;
        let border = if self.on { ink } else { t.ink_soft };
        let lbl_aria = self.label.clone();
        let (h, px_pad, ty) = if self.compact {
            (34.0, 10.0, HudType::Caption)
        } else {
            (40.0, dim::S3, HudType::Ui)
        };
        let base = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(h))
            .px(px(px_pad))
            .pb(px(dim::S1))
            .text_color(ink)
            .whitespace_nowrap()
            .hud_type_lang(
                if self.language == Some(tr::UiLang::En) {
                    HudType::EnBold
                } else {
                    ty
                },
                self.language.unwrap_or_else(tr::lang),
            )
            .child(self.label)
            .when(self.on, |d| d.child(bar(ink, 5.0, 4.0, 4.0)));
        let mut ia = self.ia;
        if ia.aria_label.is_none() {
            ia.aria_label = Some(lbl_aria);
        }
        if self.language.is_some() {
            ia.role = Some(Role::RadioButton);
            ia.toggled = Some(self.on);
        } else {
            ia.role = Some(Role::Button);
        }
        ia.apply(base, border, ink, t, 3.0, window)
    }
}

/// 스위치(`.tgl`): 44×24 사각 트랙 + 14×14 노브(켜짐 = 오른쪽 이동, 애니메이션 없음).
#[derive(IntoElement)]
pub struct HudToggle {
    ia: Interact,
    label: SharedString,
    checked: bool,
    theme: HudTheme,
}

impl HudToggle {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        HudToggle {
            ia: Interact::new(id.into()),
            label: label.into(),
            checked: false,
            theme: HudTheme::normal(),
        }
    }

    pub fn checked(mut self, v: bool) -> Self {
        self.checked = v;
        self
    }

    interact_setters!();
}

impl RenderOnce for HudToggle {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let ink = t.ink_base;
        let focused = self.ia.focused(window);
        let sw_border = if self.checked {
            t.done
        } else if self.ia.force == Force::Hover {
            ink
        } else {
            t.ink_soft
        };
        let knob_left = if self.checked { 23.0 } else { 3.0 };
        let knob_color = if self.checked { t.done } else { t.ink_soft };
        let sw = div()
            .relative()
            .w(px(44.))
            .h(px(24.))
            .flex_none()
            .border_2()
            .border_color(sw_border)
            .when(self.checked, |d| d.bg(t.done_off))
            .rounded(px(dim::RADIUS))
            .when(self.ia.force == Force::Active, |d| d.bg(t.press))
            .when(focused, |d| d.child(ring(t.done, dim::BW, 3.0)))
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(knob_left))
                    .size(px(14.))
                    .bg(knob_color),
            );
        let lbl_aria = self.label.clone();
        let mut d = div()
            .flex()
            .items_center()
            .gap(px(dim::S2))
            .text_color(ink)
            .hud_type(HudType::Ui)
            .when(self.ia.disabled, |d| d.opacity(opacity::DISABLED))
            .child(sw)
            .child(div().min_w_0().child(self.label));
        if let Some(f) = &self.ia.focus
            && !self.ia.disabled
        {
            let fh = f.clone().tab_stop(self.ia.tab_stop);
            d = d.track_focus(&fh).tab_stop(self.ia.tab_stop);
        }
        let mut s = d
            .id(self.ia.id)
            .role(Role::Switch)
            .aria_toggled(if self.checked {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            });
        if let Some(aid) = self.ia.accessibility_id {
            s = s.accessibility_id(aid);
        }
        s = s.aria_label(self.ia.aria_label.unwrap_or(lbl_aria));
        if !self.ia.disabled {
            s = s.cursor_pointer();
            if let Some(f) = self.ia.on_click {
                s = s.on_press(false, move |e, w, cx| {
                    if let ClickEvent::Keyboard(k) = e
                        && k.button == KeyboardButton::Enter
                    {
                        return;
                    }
                    f(e, w, cx);
                });
            }
        }
        s
    }
}

/// 프리셋 칩(`.chip.pre`): 32px 높이, 선택 시 잉크 테두리 + `.08` 바탕.
#[derive(IntoElement)]
pub struct HudPresetChip {
    ia: Interact,
    label: SharedString,
    on: bool,
    theme: HudTheme,
}

impl HudPresetChip {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        HudPresetChip {
            ia: Interact::new(id.into()),
            label: label.into(),
            on: false,
            theme: HudTheme::normal(),
        }
    }

    pub fn on(mut self, v: bool) -> Self {
        self.on = v;
        self
    }

    interact_setters!();
}

impl RenderOnce for HudPresetChip {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let ink = t.ink_base;
        let border = if self.on { ink } else { t.ink_soft };
        let lbl_aria = self.label.clone();
        let base = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(32.))
            .px(px(dim::S3))
            .when(self.on, |d| d.bg(t.press))
            .text_color(ink)
            .whitespace_nowrap()
            .hud_type(HudType::Ui)
            .child(self.label);
        let mut ia = self.ia;
        if ia.aria_label.is_none() {
            ia.aria_label = Some(lbl_aria);
        }
        ia.role = Some(Role::Button);
        ia.apply(base, border, ink, t, 2.0, window)
    }
}

/// 135° 경고 사선(평행사변형 띠, `pattern_slash` 금지). 크기는 호출자가 정한다(예: `.w(px(22.)).h_full()`).
/// 경고 사선 band 7 / period 14, 임박 띠 band 12 / period 24.
pub fn hazard(band: f32, period: f32, color: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let polys = geom::hazard(b.size.width.as_f32(), b.size.height.as_f32(), band, period);
            paint_polys(window, b.origin, &polys, color);
        },
    )
}

/// 45° 대칭 사선(`/` 방향, `hazard`의 좌우 반전). 경보창·배너의 오른쪽 해저드 띠로 사용한다.
pub fn hazard_mirrored(band: f32, period: f32, color: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let polys =
                geom::hazard_mirrored(b.size.width.as_f32(), b.size.height.as_f32(), band, period);
            paint_polys(window, b.origin, &polys, color);
        },
    )
}

/// N13 대칭 45° 해저드 띠 + 중앙 등급 판(경보창 `18px`, 상단 배너 `14px`).
/// 해저드 띠는 항상 정적이며, `plate_dim`이 참일 때만 중앙 판 글자 불투명도를 `.2`로 낮춘다(FAILED 500ms 1Hz).
#[allow(clippy::too_many_arguments)]
pub fn mirrored_hazard_band(
    h: f32,
    band: f32,
    period: f32,
    color: Hsla,
    plate_ko: &str,
    plate_en: &str,
    plate_dim: bool,
    t: &HudTheme,
) -> Div {
    let plate_op = if plate_dim { opacity::BLINK } else { 1.0 };
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .w_full()
                .h(px(h))
                .flex()
                .items_center()
                .child(hazard_mirrored(band, period, color).flex_1().h_full())
                .child(
                    div()
                        .flex_none()
                        .h_full()
                        .bg(t.ground)
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .opacity(plate_op)
                        .child(
                            div()
                                .text_color(color)
                                .hud_type(HudType::Caption)
                                .whitespace_nowrap()
                                .child(plate_ko.to_string()),
                        )
                        .children(tr::secondary(|| {
                            div()
                                .text_color(color)
                                .hud_type(HudType::EnBold)
                                .whitespace_nowrap()
                                .child(plate_en.to_string())
                        })),
                )
                .child(hazard(band, period, color).flex_1().h_full()),
        )
        .child(div().w_full().h(px(2.)).bg(color))
}

fn paint_poly_stroke(
    window: &mut Window,
    origin: Point<Pixels>,
    poly: &Poly,
    stroke_w: f32,
    color: Hsla,
) {
    if poly.len() < 3 {
        return;
    }
    let mut b = PathBuilder::stroke(px(stroke_w));
    b.move_to(origin + point(px(poly[0].0), px(poly[0].1)));
    for q in &poly[1..] {
        b.line_to(origin + point(px(q.0), px(q.1)));
    }
    b.close();
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

// macOS의 창 마스크는 네 귀를 모두 자른다. 안쪽 선도 같은 중심을 사용한다.
const MAC_WINDOW_RADIUS: f32 = 16.0;

pub fn alert_frame(outer_cut: f32, inner_cut: f32, inner_inset: f32, color: Hsla) -> AnyElement {
    if cfg!(target_os = "macos") {
        return div()
            .absolute()
            .inset_0()
            .border_2()
            .border_color(color)
            .rounded(px(MAC_WINDOW_RADIUS))
            .p(px(inner_inset - 2.0))
            .child(
                div()
                    .size_full()
                    .border_1()
                    .border_color(color)
                    .rounded(px(MAC_WINDOW_RADIUS - inner_inset)),
            )
            .into_any_element();
    }
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (w, h) = (b.size.width.as_f32(), b.size.height.as_f32());
            let outer = geom::chamfer_rect_inset(w, h, outer_cut, 1.0);
            let inner = geom::chamfer_rect_inset(w, h, inner_cut, inner_inset);
            paint_poly_stroke(window, b.origin, &outer, 2.0, color);
            paint_poly_stroke(window, b.origin, &inner, 1.0, color);
        },
    )
    .absolute()
    .inset_0()
    .size_full()
    .into_any_element()
}

/// 창 루트 외곽선. 모든 자식 뒤(체인 끝)에 적용한다. 루트는 `.relative()`여야 한다.
/// Windows: 기존처럼 루트 자체의 사각(`radius`) 테두리. macOS: 루트 배경은 사각으로 두어(OS가 둥글게 자름)
/// 모서리에 검은 틈이 생기지 않게 하고, 둥근 외곽선을 맨 위에 겹친다(마우스 이벤트 없음).
pub fn window_border<E: Styled + ParentElement>(
    root: E,
    width: f32,
    color: Hsla,
    radius: f32,
) -> E {
    if cfg!(target_os = "macos") {
        let ring = div()
            .absolute()
            .inset_0()
            .rounded(px(MAC_WINDOW_RADIUS))
            .border_color(color);
        root.child(if width > 1.0 {
            ring.border_2()
        } else {
            ring.border_1()
        })
    } else {
        let root = root.border_color(color).rounded(px(radius));
        if width > 1.0 {
            root.border_2()
        } else {
            root.border_1()
        }
    }
}

/// N13 놓침 트리아지 카드 단일 모따기 테두리(`12px` 좌상단 45° 모따기, `2px` 선).
pub fn chamfer_single_frame(cut: f32, bw: f32, color: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (w, h) = (b.size.width.as_f32(), b.size.height.as_f32());
            let poly = geom::chamfer_rect_inset(w, h, cut, bw / 2.0);
            paint_poly_stroke(window, b.origin, &poly, bw, color);
        },
    )
}

/// N13 첨부 미디어 소형 배지(`[||| GIF]`, 18px). 사용자 커스텀 GIF가 실제로 존재할 때만 렌더링한다.
pub fn media_badge(t: &HudTheme) -> Div {
    div()
        .flex_none()
        .h(px(18.))
        .px(px(5.))
        .border_1()
        .border_color(t.ink_soft)
        .rounded(px(dim::RADIUS))
        .flex()
        .items_center()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(1.5))
                .child(div().w(px(2.)).h(px(8.)).bg(t.ink_soft))
                .child(div().w(px(2.)).h(px(8.)).bg(t.ink_soft))
                .child(div().w(px(2.)).h(px(8.)).bg(t.ink_soft)),
        )
        .child(
            div()
                .text_color(t.ink_soft)
                .hud_type(HudType::EnMed)
                .child("GIF"),
        )
}

/// N13 완료 보드 `DONE` 행 부착형 3단 민트 쉐브론 램프(`///`).
/// `stage`: 0 꺼짐, 1 첫 칸, 2 두 칸, 3 세 칸 모두 점등.
pub fn done_chevron_lamp(stage: u8, t: &HudTheme) -> Div {
    let (poly, w) = geom::retry_stripe(3.5, 11.0);
    let done = t.done;
    let off = t.done_off;
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .children((0..3u8).map(move |i| {
            let p = poly.clone();
            let color = if i < stage { done } else { off };
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    paint_polys(window, b.origin, std::slice::from_ref(&p), color)
                },
            )
            .w(px(w))
            .h(px(11.))
            .flex_none()
        }))
}

/// N13 목록 행 인라인 재시도 여유 칸(소형 3칸 평행사변형, 12px 높이).
pub fn retry_stripes_inline(lit: usize, total: usize, t: &HudTheme) -> Div {
    let (poly, w) = geom::retry_stripe(4.0, 12.0);
    let done = t.done;
    let done_off = t.done_off;
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .children((0..total).map(move |i| {
            let p = poly.clone();
            let color = if i < lit { done } else { done_off };
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    paint_polys(window, b.origin, std::slice::from_ref(&p), color)
                },
            )
            .w(px(w))
            .h(px(12.))
            .flex_none()
        }))
}

/// 쉐브론 색(완료 민트 / 실패 빨강 / 놓침 앰버).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChevronKind {
    Done,
    Fail,
    Miss,
}

impl ChevronKind {
    /// 최종 단계(놓침은 어두운 판 2에서 멈춤).
    pub const fn cap(self) -> u8 {
        match self {
            ChevronKind::Miss => 2,
            _ => 3,
        }
    }
}

/// 쉐브론 한 칸. `stage`: 0 꺼짐, 1 노치, 2 어두운 판(.28, 놓침 .5), 3 점등(+ 확장 다각형 .22).
pub fn chevron(
    size: ChevronSize,
    up: bool,
    kind: ChevronKind,
    stage: u8,
    t: &HudTheme,
) -> Canvas<()> {
    let (w, h) = size.wh();
    let stage = stage.min(kind.cap());
    let color = match kind {
        ChevronKind::Done => t.done,
        ChevronKind::Fail => t.danger,
        ChevronKind::Miss => t.amber,
    };
    let amber = t.amber;
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let plate = geom::chevron_plate(size, up);
            if stage >= 3 {
                let glow = geom::grow(&plate, 2.5);
                paint_polys(window, b.origin, &[glow], Hsla { a: 0.22, ..color });
            }
            if stage >= 2 {
                let a = match (stage, kind) {
                    (3, _) => 1.0,
                    (_, ChevronKind::Miss) => opacity::MISS,
                    _ => opacity::DIM,
                };
                paint_polys(window, b.origin, &[plate], Hsla { a, ..color });
            }
            if stage >= 1 {
                paint_polys(window, b.origin, &[geom::chevron_notch(size, up)], amber);
            }
        },
    )
    .w(px(w))
    .h(px(h))
    .flex_none()
}

/// 상세 패널 모따기 면(바탕색). 부모를 채우도록 절대 배치해 레일 위에 덮고, 자식은 안전 여백 안에 둔다.
pub fn chamfer_panel(cut: f32, y0: f32, y1: f32, color: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let p = geom::chamfer_panel(b.size.width.as_f32(), b.size.height.as_f32(), cut, y0, y1);
            paint_polys(window, b.origin, &[p], color);
        },
    )
}

/// 상세 패널의 탭 머리 면(오른쪽 14px 기울기).
pub fn tab_head(slant: f32, color: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let p = geom::tab_shape(b.size.width.as_f32(), b.size.height.as_f32(), slant);
            paint_polys(window, b.origin, &[p], color);
        },
    )
}

/// 레일 5색: 2색 `linear_gradient` 사각형 4개를 0–28 / 28–52 / 52–74 / 74–100%로 잇는다.
/// 이음새가 맞도록 각 조각은 90°(가로)로 칠한다(시안 100°와의 차이는 기울기 10°뿐).
pub fn rail(t: &HudTheme) -> Div {
    let r = t.rail;
    div()
        .flex()
        .flex_row()
        .size_full()
        .children((0..4).map(|i| {
            div()
                .h_full()
                .flex_none()
                .w(relative(RAIL_STOPS[i + 1] - RAIL_STOPS[i]))
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(r[i], 0.),
                    linear_color_stop(r[i + 1], 1.),
                ))
        }))
}

/// 1분 이하 상세 테두리 띠: 바탕 위 빨강 135° 사선(band 12 / period 24).
pub fn hot_band(t: &HudTheme) -> Div {
    div()
        .size_full()
        .bg(t.ground)
        .child(hazard(12.0, 24.0, t.danger).size_full())
}

// ───── HUD 대화상자 틀 (`HudDialogFrame`, N10c) ─────

/// HUD 모달 대화상자 틀(Spec·GPUI `HudDialogFrame`).
/// 뒤 막(`--hud-scrim`) 위에 가운데 배치되고, 머리(국문 28/32 + 영문 16/18 + 선택 경고 사선), 본문, 하단 버튼 열로 구성된다.
#[derive(IntoElement)]
pub struct HudDialogFrame {
    id: ElementId,
    title_ko: SharedString,
    title_en: SharedString,
    aria_label: SharedString,
    width: f32,
    with_hazard: bool,
    body: AnyElement,
    actions: Vec<AnyElement>,
    theme: HudTheme,
}

impl HudDialogFrame {
    pub fn new(
        id: impl Into<ElementId>,
        title_ko: impl Into<SharedString>,
        title_en: impl Into<SharedString>,
        width: f32,
        body: impl IntoElement,
    ) -> Self {
        let title_ko = title_ko.into();
        let aria_label = title_ko.clone();
        HudDialogFrame {
            id: id.into(),
            title_ko,
            title_en: title_en.into(),
            aria_label,
            width,
            with_hazard: false,
            body: body.into_any_element(),
            actions: Vec::new(),
            theme: HudTheme::normal(),
        }
    }

    pub fn hazard(mut self, v: bool) -> Self {
        self.with_hazard = v;
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = label.into();
        self
    }

    pub fn actions(mut self, actions: Vec<AnyElement>) -> Self {
        self.actions = actions;
        self
    }

    pub fn theme(mut self, t: HudTheme) -> Self {
        self.theme = t;
        self
    }
}

impl RenderOnce for HudDialogFrame {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let vp = window.viewport_size();
        let max_w = (vp.width.as_f32() - dim::S4 * 2.0).max(320.0);
        let max_h = (vp.height.as_f32() - dim::S2 * 2.0).max(240.0);
        let dialog_w = self.width.min(max_w);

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
                            .child(self.title_ko),
                    )
                    .children(tr::secondary(|| {
                        div()
                            .mt(px(3.))
                            .text_color(t.ink_soft)
                            .hud_type(HudType::En)
                            .child(self.title_en)
                    })),
            )
            .child(if self.with_hazard {
                div()
                    .w(px(48.))
                    .flex_none()
                    .flex()
                    .items_stretch()
                    .py(px(10.))
                    .pl(px(10.))
                    .pr(px(dim::S4))
                    .child(hazard(7.0, 14.0, t.danger).w(px(22.)).h_full())
            } else {
                div().w(px(48.)).flex_none()
            });

        let body_wrap = div()
            .id((self.id.clone(), "body"))
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(dim::S4))
                    .py(px(dim::S3))
                    .child(self.body),
            )
            .overflow_y_scrollbar();

        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(dim::S3))
            .pt(px(dim::S2))
            .px(px(dim::S4))
            .pb(px(dim::S3))
            .children(self.actions);

        let dialog = div()
            .id(self.id)
            .role(Role::Dialog)
            .aria_label(self.aria_label)
            .w(px(dialog_w))
            .max_h(px(max_h))
            .flex()
            .flex_col()
            .bg(t.ground)
            .text_color(t.ink)
            .border_2()
            .border_color(t.ink)
            .rounded(px(dim::RADIUS))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(body_wrap)
            .child(footer);

        // 뒤 막(`--hud-scrim`): 뒤 창 클릭·호버·휠이 새어 나가지 않게 차단한다(N10c-R1-1).
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(t.scrim)
            .flex()
            .items_center()
            .justify_center()
            .p(px(dim::S3))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(dialog)
    }
}

// ───── HUD 앱 안 알림 (`HudNotice`, UC-06) ─────

/// UC-06 알림 색 톤: 성공 민트 바, 놓침 앰버 바, 오류 빨강 사선 바.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    Success,
    Missed,
    Error,
}

#[derive(IntoElement)]
pub struct HudNotice {
    id: ElementId,
    close_id: SharedString,
    title_ko: SharedString,
    title_en: SharedString,
    body: SharedString,
    tone: NoticeTone,
    on_close: Option<ClickFn>,
    theme: HudTheme,
}

impl HudNotice {
    pub fn new(
        id: impl Into<ElementId>,
        close_id: impl Into<SharedString>,
        title_ko: impl Into<SharedString>,
        title_en: impl Into<SharedString>,
        body: impl Into<SharedString>,
        tone: NoticeTone,
    ) -> Self {
        HudNotice {
            id: id.into(),
            close_id: close_id.into(),
            title_ko: title_ko.into(),
            title_en: title_en.into(),
            body: body.into(),
            tone,
            on_close: None,
            theme: HudTheme::normal(),
        }
    }

    pub fn on_close(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(f));
        self
    }

    pub fn theme(mut self, t: HudTheme) -> Self {
        self.theme = t;
        self
    }
}

impl RenderOnce for HudNotice {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let bar_el: AnyElement = match self.tone {
            NoticeTone::Success => bar(t.done, 6.0, 5.0, 6.0).into_any_element(),
            NoticeTone::Missed => bar(t.amber, 6.0, 5.0, 6.0).into_any_element(),
            NoticeTone::Error => div()
                .absolute()
                .left(px(6.))
                .right(px(6.))
                .bottom(px(5.))
                .h(px(6.))
                .child(hazard(7.0, 14.0, t.danger).size_full())
                .into_any_element(),
        };

        let mut close_btn = div()
            .id((self.id.clone(), "close"))
            .role(Role::Button)
            .accessibility_id(self.close_id)
            .aria_label(tr::close_notice())
            .relative()
            .flex_none()
            .px(px(4.))
            .py(px(2.))
            .cursor_pointer()
            .text_color(t.ink_soft)
            .hover(move |s| s.text_color(t.ink))
            .hud_type(HudType::EnMicro)
            .child(mixed(tr::close(), HudType::EnMicro));
        if let Some(f) = self.on_close {
            close_btn = close_btn.on_press(false, move |e, w, cx| f(e, w, cx));
        }

        div()
            .id(self.id)
            .relative()
            .occlude()
            .w_full()
            .bg(t.ground)
            .border_2()
            .border_color(t.ink)
            .rounded(px(dim::RADIUS))
            .pt(px(10.))
            .pr(px(dim::S3))
            .pb(px(18.))
            .pl(px(14.))
            .flex()
            .flex_col()
            .gap(px(dim::S1))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(dim::S3))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap(px(dim::S2))
                            .child(
                                div()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Sub)
                                    .child(self.title_ko),
                            )
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child(self.title_en)
                            })),
                    )
                    .child(close_btn),
            )
            .child(
                div()
                    .text_color(t.ink)
                    .hud_type(HudType::Ui)
                    .child(mixed(self.body, HudType::Ui)),
            )
            .child(bar_el)
    }
}
