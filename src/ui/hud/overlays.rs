//! N12c + N13 발화 오버레이 & 접기 미니 바 창:
//! - UC-19 상단 HUD 배너 (`BannerView`, 560×104, 대칭 해저드 띠·판정 칩 조화, 8칸 1초 분절 TTL, reduce_motion)
//! - UC-20 화면 테두리 글로우 (`EdgeGlowView`, 투명·클릭 통과, 0.5Hz × 3회 = 6초 숨쉬기, reduce_motion 정적 6초)
//! - UC-23 항상 위 접기 미니 바 (`MiniBarView`, 480×48, 최단 잔여 우선순위 + 좌→우 ~300ms 슬라이드, 유휴 CPU 0)

use crate::ui::hud::i18n as tr;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Context, Div, FocusHandle, Hsla, KeyDownEvent, Render, Role, Subscription, Task, Window,
    WindowControlArea, div, linear_color_stop, linear_gradient, px,
};
use jiff::{Timestamp, Zoned};
use seal_timer::scheduler::Notice;
use seal_timer::store::Store;

use super::fonts::{HudText, HudType, mixed};
use super::logic::{
    AlertSeverity, BANNER_TTL_SECS, BannerTtlState, EDGE_GLOW_DURATION_MS, EDGE_GLOW_TICK_MS,
    MINIBAR_SLIDE_MS, MINIBAR_TICK_MS, MINIBAR_W, MiniBarSlide, MiniBarSnapshot, alert_spec,
    banner_subtitle, edge_glow_opacity, minibar_snapshot,
};
use super::parts::{
    HudButton, HudIcon, HudMeter, HudWinCtrlButton, media_badge, mirrored_hazard_band, seg7,
};
use super::theme::{HudTheme, dim, opacity};
use super::views::has_state_gif;

// ───── UC-19 상단 HUD 배너 ─────

pub struct BannerView {
    theme_dir: PathBuf,
    have_gif: [bool; 6],
    notice: Notice,
    ttl: BannerTtlState,
    close_focus: FocusHandle,
    /// N12C-R1-4: 배너 루트 GPUI 포커스. 키 이벤트는 포커스 조상 체인으로만 전달되므로 없으면 Esc가 도달하지 않는다.
    root_focus: FocusHandle,
    _ttl_task: Option<Task<()>>,
    _act_sub: Subscription,
}

impl BannerView {
    pub fn new(
        theme_dir: PathBuf,
        have_gif: [bool; 6],
        notice: Notice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reduce = cx.reduce_motion();
        let ttl = BannerTtlState::new(reduce);
        let close_focus = cx.focus_handle().tab_stop(true);
        let root_focus = cx.focus_handle();
        // Window::focus는 GPUI 내부 포커스만 설정한다(OS 창 활성화·CLOSE 포커스 링 없음).
        root_focus.focus(window, cx);
        let act_sub = cx.observe_window_activation(window, |v, w, cx| {
            v.set_focused(w.is_window_active(), cx);
        });
        let wh = window.window_handle();
        let ttl_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let res = this.update(cx, |v, cx| {
                    let close = v.ttl.tick_1s();
                    if !close && !v.ttl.reduce_motion && !v.ttl.is_paused() {
                        cx.notify();
                    }
                    close
                });
                match res {
                    Ok(true) => {
                        let _ = wh.update(cx, |_, w, _| w.remove_window());
                        break;
                    }
                    Ok(false) => {}
                    Err(_) => break,
                }
            }
        });
        BannerView {
            theme_dir,
            have_gif,
            notice,
            ttl,
            close_focus,
            root_focus,
            _ttl_task: Some(ttl_task),
            _act_sub: act_sub,
        }
    }

    fn set_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.ttl.hovered != hovered {
            self.ttl.hovered = hovered;
            cx.notify();
        }
    }

    fn set_focused(&mut self, focused: bool, cx: &mut Context<Self>) {
        if self.ttl.focused != focused {
            self.ttl.focused = focused;
            cx.notify();
        }
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            window.remove_window();
        }
    }
}

impl Render for BannerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = &self.theme_dir;
        let t = HudTheme::normal();
        let paused = self.ttl.is_paused();
        let lit = self.ttl.lit_cells();
        let subtitle = banner_subtitle(self.notice.schedule_kind, paused);
        let raw_gif = match self.notice.kind {
            seal_timer::scheduler::NoticeKind::Fired => "fired",
            _ => "failed",
        };
        let has_media = has_state_gif(&self.have_gif, raw_gif);
        let spec = alert_spec(&self.notice, has_media);

        let (frame_col, verdict_border, verdict_text, ttl_col) = match spec.severity {
            AlertSeverity::Fired => (t.ink, t.done, t.done, t.done),
            AlertSeverity::Failed => (t.danger, t.danger, t.danger, t.danger),
            AlertSeverity::Lost => (t.amber, t.amber, t.danger, t.amber),
        };

        let ttl_bar = div()
            .id("banner-ttl")
            .accessibility_id("banner-ttl")
            .aria_label(tr::auto_dismiss())
            .w_full()
            .h(px(5.))
            .flex()
            .gap(px(3.))
            .children((0..usize::from(BANNER_TTL_SECS)).map(|i| {
                div()
                    .flex_1()
                    .h_full()
                    .bg(ttl_col)
                    .when(i >= lit, |d| d.opacity(opacity::OFF))
            }));

        div()
            .id("banner-root")
            .role(Role::Status)
            .accessibility_id("banner-root")
            .aria_label(tr::fired_banner())
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.ground)
            .border_2()
            .border_color(frame_col)
            .rounded(px(dim::RADIUS))
            .text_color(t.ink)
            .track_focus(&self.root_focus)
            .on_hover(cx.listener(|v, hovered, _, cx| v.set_hovered(*hovered, cx)))
            .on_key_down(cx.listener(Self::on_key_down))
            // 빈 배경 드래그 이동(#10); 닫기 버튼은 .occlude()로 보호.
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
                    .px(px(8.))
                    .pt(px(5.))
                    .pb(px(6.))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(px(5.))
                    // 상단 14px 대칭 45° 해저드 띠 + 중앙 등급 판 + 2px 바(경보창과 조화)
                    .child(mirrored_hazard_band(
                        14.0,
                        5.0,
                        10.0,
                        frame_col,
                        spec.plate_ko,
                        spec.plate_en,
                        false,
                        &t,
                    ))
                    // 중앙 본문: 박스 판정 칩 + 제목(+ [||| GIF]) + 부제 + 닫기(.occlude())
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .border_2()
                                    .border_color(verdict_border)
                                    .rounded(px(dim::RADIUS_SLAB))
                                    .text_color(verdict_text)
                                    .hud_type(HudType::VerdictSm)
                                    .whitespace_nowrap()
                                    .child(spec.verdict),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(t.ink)
                                                    .hud_type(HudType::Sub)
                                                    .child(mixed(
                                                        self.notice.title.clone(),
                                                        HudType::Sub,
                                                    )),
                                            )
                                            .when(spec.show_media, |d| d.child(media_badge(&t)))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .text_color(t.ink_soft)
                                                    .hud_type(HudType::EnMicro)
                                                    .whitespace_nowrap()
                                                    .child(subtitle),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::Caption)
                                            .child(mixed(
                                                tr::notice_body(&self.notice).to_owned(),
                                                HudType::Caption,
                                            )),
                                    ),
                            )
                            .child(
                                div().flex_none().occlude().child(
                                    HudButton::new("banner-close", tr::close(), "CLOSE")
                                        .small()
                                        .theme(t)
                                        .track_focus(&self.close_focus)
                                        .accessibility_id("banner-close")
                                        .on_click(|_, w, _| w.remove_window()),
                                ),
                            ),
                    )
                    // 하단 8칸 1초 분절 TTL 막대
                    .child(ttl_bar),
            )
    }
}

// ───── UC-20 화면 테두리 글로우 오버레이 ─────

pub struct EdgeGlowView {
    red: bool,
    code102: bool,
    message: Option<String>,
    elapsed_ms: u64,
    _task: Option<Task<()>>,
}

impl EdgeGlowView {
    pub fn new(
        red: bool,
        code102: bool,
        message: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reduce = cx.reduce_motion();
        if reduce && red {
            return Self {
                red,
                code102,
                message,
                elapsed_ms: 0,
                _task: None,
            };
        }
        let wh = window.window_handle();
        let task = if reduce {
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(EDGE_GLOW_DURATION_MS))
                    .await;
                let _ = wh.update(cx, |_, w, _| w.remove_window());
            })
        } else {
            let started = Instant::now();
            let tick = if code102 {
                40
            } else if red {
                66
            } else {
                EDGE_GLOW_TICK_MS
            };
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(tick))
                        .await;
                    let ms = started.elapsed().as_millis() as u64;
                    if !red && ms >= EDGE_GLOW_DURATION_MS {
                        let _ = wh.update(cx, |_, w, _| w.remove_window());
                        break;
                    }
                    if this
                        .update(cx, |v, cx| {
                            v.elapsed_ms = ms;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        };
        EdgeGlowView {
            red,
            code102,
            message,
            elapsed_ms: 0,
            _task: Some(task),
        }
    }
}

impl Render for EdgeGlowView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if self.code102 {
            let size = window.viewport_size();
            Self::code102(
                size.width.as_f32(),
                size.height.as_f32(),
                self.elapsed_ms,
                false,
                self.message.as_deref(),
            )
            .into_any_element()
        } else {
            let t = HudTheme::normal();
            div()
                .relative()
                .size_full()
                .child(Self::layer(
                    self.red,
                    edge_glow_opacity(self.elapsed_ms, false),
                    false,
                ))
                .when_some(self.message.as_ref(), |d, text| {
                    let ty = if self.red {
                        HudType::Section
                    } else {
                        HudType::Sub
                    };
                    let ink = if self.red { t.danger } else { t.done };
                    d.child(
                        div()
                            .absolute()
                            .top(px(32.))
                            .left(px(24.))
                            .right(px(24.))
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(px(900.))
                                    .bg(t.ground)
                                    .border_2()
                                    .border_color(ink)
                                    .px(px(20.))
                                    .py(px(10.))
                                    .text_color(ink)
                                    .hud_type(ty)
                                    .truncate()
                                    .child(mixed(text.clone(), ty)),
                            ),
                    )
                })
                .into_any_element()
        }
    }
}

impl EdgeGlowView {
    /// 중앙의 경보 창과 조작 영역을 피해 위·아래에만 경고 띠를 배치한다.
    pub fn code102(
        width: f32,
        height: f32,
        elapsed: u64,
        mini: bool,
        message: Option<&str>,
    ) -> Div {
        use super::parts::{hazard, hazard_mirrored};
        let ink: Hsla = gpui::rgb(0xff9811).into();
        let red: Hsla = gpui::rgb(0xf22510).into();
        let black: Hsla = gpui::rgb(0x0b0808).into();
        let h = if mini {
            18.
        } else {
            (height * 0.13)
                .clamp(64., 168.)
                .min(((height - super::logic::ALERT_H) * 0.5 - 12.).max(24.))
        };
        let compact = h < 56.;
        let stripe = if compact { h } else { h * 0.46 };
        // 원음의 첫 강세와 16번의 파동에 맞추고 반복마다 누적 오차를 없앤다.
        let period = crate::ui::sound::SoundCue::Code102Loop.duration_ms();
        let ms = (elapsed % u64::from(period)) as f32;
        let beat = ((ms - 220.) / 648.).min(15.5);
        let intensity = 0.84 + 0.16 * (std::f32::consts::TAU * beat).cos();
        let rail = |bottom: bool| {
            let message = if bottom { None } else { message };
            let tape = div()
                .w_full()
                .h(px(stripe))
                .flex_none()
                .flex()
                .items_center()
                .opacity(intensity)
                .child(hazard(stripe * 0.72, stripe * 1.44, ink).h_full().flex_1())
                .child(
                    div()
                        .flex_none()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_2()
                        .border_color(red)
                        .px(px(stripe * 0.62))
                        .hud_type(if compact {
                            HudType::EnBold
                        } else {
                            HudType::Hero
                        })
                        .text_size(px(stripe * 0.72))
                        .line_height(px(stripe * 0.84))
                        .text_color(ink)
                        .whitespace_nowrap()
                        .when_some(message, |d, text| {
                            d.max_w(px(width * 0.82)).child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .hud_type(HudType::Section)
                                    .text_size(px((stripe * 0.68).min(42.)))
                                    .line_height(px(stripe * 0.92))
                                    .child(text.to_owned()),
                            )
                        })
                        .when(message.is_none(), |d| {
                            d.child(if compact {
                                "EMERGENCY"
                            } else {
                                tr::emergency_102()
                            })
                        }),
                )
                .child(
                    hazard_mirrored(stripe * 0.72, stripe * 1.44, ink)
                        .h_full()
                        .flex_1(),
                );
            let mut band = div()
                .absolute()
                .left_0()
                .right_0()
                .h(px(h))
                .when(bottom, |d| d.bottom_0().flex_col_reverse())
                .when(!bottom, |d| d.top_0().flex_col())
                .bg(black)
                .flex()
                .overflow_hidden()
                .child(tape);
            if !compact {
                let size = h * 0.39;
                let pitch = size * 8.9;
                let shift = pitch * (elapsed % 3240) as f32 / 3240.;
                let start = if bottom { shift - pitch } else { -shift };
                let copies = (width / pitch).ceil() as usize + 2;
                let ticker = div()
                    .absolute()
                    .left(px(start))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .opacity(intensity)
                    .children((0..copies).map(|_| {
                        div()
                            .w(px(pitch))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(size * 0.24))
                            .text_color(ink)
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .hud_type(HudType::Verdict)
                                    .text_size(px(size))
                                    .line_height(px(size * 1.1))
                                    .child("EMERGENCY"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .hud_type(HudType::EnBold)
                                    .text_size(px(size * 0.30))
                                    .line_height(px(size * 0.35))
                                    .child("CONDITION:RED")
                                    .child("CODE:102"),
                            )
                    }));
                band = band.child(
                    div()
                        .w_full()
                        .flex_1()
                        .relative()
                        .overflow_hidden()
                        .border_t_2()
                        .border_b_2()
                        .border_color(red)
                        .child(ticker),
                );
            }
            band
        };
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(div().absolute().inset_0().child(Self::layer(
                true,
                edge_glow_opacity(elapsed, false),
                mini,
            )))
            .child(rail(false))
            .child(rail(true))
    }

    pub fn layer(red: bool, opacity: f32, preview: bool) -> impl IntoElement {
        let t = HudTheme::normal();
        let (edge, glow_from, depth) = if red {
            let red: Hsla = gpui::rgb(0xff1026).into();
            (red, Hsla { a: 0.74, ..red }, 56.)
        } else {
            (t.done, t.done_glow, 28.)
        };
        let depth = if preview { depth * 0.32 } else { depth };
        let glow_to = Hsla { a: 0., ..glow_from };

        div()
            .id("edge-glow-root")
            .accessibility_id("edge-glow-root")
            .relative()
            .size_full()
            .opacity(if red { 0.52 + 0.48 * opacity } else { opacity })
            .when(red, |d| {
                d.bg(Hsla { a: 0.18, ..edge })
                    .child(div().absolute().inset_0().border_4().border_color(edge))
                    .child(
                        super::parts::hazard(6., 14., edge)
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(if preview { 6. } else { 12. })),
                    )
                    .child(
                        super::parts::hazard(6., 14., edge)
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(if preview { 6. } else { 12. })),
                    )
            })
            // 4면 안쪽 글로우
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(depth))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(glow_from, 0.0),
                        linear_color_stop(glow_to, 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(depth))
                    .bg(linear_gradient(
                        0.0,
                        linear_color_stop(glow_from, 0.0),
                        linear_color_stop(glow_to, 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(depth))
                    .bg(linear_gradient(
                        90.0,
                        linear_color_stop(glow_from, 0.0),
                        linear_color_stop(glow_to, 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(depth))
                    .bg(linear_gradient(
                        270.0,
                        linear_color_stop(glow_from, 0.0),
                        linear_color_stop(glow_to, 1.0),
                    )),
            )
            // 외곽 테두리
            .child(div().absolute().inset_0().border_2().border_color(edge))
            // 4모서리 HUD L자 브래킷(16×16, 안쪽 4px 여백)
            .child(
                div()
                    .absolute()
                    .left(px(4.))
                    .top(px(4.))
                    .size(px(16.))
                    .border_t_2()
                    .border_l_2()
                    .border_color(edge),
            )
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .top(px(4.))
                    .size(px(16.))
                    .border_t_2()
                    .border_r_2()
                    .border_color(edge),
            )
            .child(
                div()
                    .absolute()
                    .left(px(4.))
                    .bottom(px(4.))
                    .size(px(16.))
                    .border_b_2()
                    .border_l_2()
                    .border_color(edge),
            )
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .bottom(px(4.))
                    .size(px(16.))
                    .border_b_2()
                    .border_r_2()
                    .border_color(edge),
            )
    }
}

// ───── UC-23 항상 위 접기 미니 바 (480×48, 최단 잔여 우선순위 + 좌→우 300ms 슬라이드) ─────

pub type ExpandFn = Rc<dyn Fn(&mut Window, &mut App)>;

/// 미니 바 우측 고정 `펼치기` 영역 폭(px). 나머지 폭이 `overflow_hidden()` 슬라이드 뷰포트다.
const MINIBAR_PINNED_W: f32 = 92.0;

pub struct MiniBarView {
    store: Store,
    current: MiniBarSnapshot,
    slide: Option<MiniBarSlide>,
    hot_lamp_off: bool,
    expand_focus: FocusHandle,
    on_expand: ExpandFn,
    _poll_task: Option<Task<()>>,
    slide_task: Option<Task<()>>,
    blink_task: Option<Task<()>>,
}

impl MiniBarView {
    pub fn new(store: Store, on_expand: ExpandFn, cx: &mut Context<Self>) -> Self {
        let initial = store
            .list(Timestamp::now())
            .map(|t| minibar_snapshot(&t, &Zoned::now()))
            .unwrap_or_else(|_| minibar_snapshot(&Default::default(), &Zoned::now()));
        let expand_focus = cx.focus_handle().tab_stop(true);
        let mut view = MiniBarView {
            store,
            current: initial,
            slide: None,
            hot_lamp_off: false,
            expand_focus,
            on_expand,
            _poll_task: None,
            slide_task: None,
            blink_task: None,
        };
        view.sync_hot_blink(cx);
        view.start_poll_loop(cx);
        view
    }

    fn start_poll_loop(&mut self, cx: &mut Context<Self>) {
        self._poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let Ok(store) = this.read_with(cx, |v, _| v.store.clone()) else {
                    break;
                };
                let next_snap = cx
                    .background_spawn(async move { store.list(Timestamp::now()).ok() })
                    .await
                    .map(|timers| minibar_snapshot(&timers, &Zoned::now()));
                let Some(next_snap) = next_snap else {
                    continue;
                };
                if this
                    .update(cx, |v, cx| v.apply_snapshot(next_snap, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn apply_snapshot(&mut self, next: MiniBarSnapshot, cx: &mut Context<Self>) {
        let target_changed = self.current.id != next.id;
        if target_changed {
            let reduce = cx.reduce_motion();
            let slide = MiniBarSlide::new(self.current.clone(), next.clone(), reduce);
            if slide.is_complete() {
                self.current = next;
                self.slide = None;
                self.slide_task = None;
            } else {
                self.slide = Some(slide);
                self.start_slide_loop(cx);
            }
            self.sync_hot_blink(cx);
            cx.notify();
            return;
        }
        // 같은 타이머가 계속 표시 중이면 숫자·미터만 제자리 갱신(슬라이드 없음).
        if self.current != next {
            self.current = next;
            if let Some(s) = &mut self.slide {
                s.incoming = self.current.clone();
            }
            self.sync_hot_blink(cx);
            cx.notify();
        }
    }

    /// 유휴 CPU 0 보장: 슬라이드 전환(`~300ms`) 중에만 애니메이션 태스크를 실행하고 완료 즉시 종료·해제한다.
    fn start_slide_loop(&mut self, cx: &mut Context<Self>) {
        if self.slide.is_none() || cx.reduce_motion() {
            self.slide_task = None;
            return;
        }
        let started = Instant::now();
        self.slide_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(MINIBAR_TICK_MS))
                    .await;
                let elapsed = started.elapsed().as_millis() as u64;
                let done = this.update(cx, |v, cx| {
                    let Some(slide) = &mut v.slide else {
                        v.slide_task = None;
                        return true;
                    };
                    let finished = slide.advance(elapsed);
                    if finished || elapsed >= MINIBAR_SLIDE_MS {
                        v.current = slide.incoming.clone();
                        v.slide = None;
                        v.slide_task = None;
                        v.sync_hot_blink(cx);
                        cx.notify();
                        true
                    } else {
                        cx.notify();
                        false
                    }
                });
                match done {
                    Ok(true) | Err(_) => break,
                    Ok(false) => {}
                }
            }
        }));
    }

    fn sync_hot_blink(&mut self, cx: &mut Context<Self>) {
        let want = self.current.is_hot && !self.current.is_standby && !cx.reduce_motion();
        if !want {
            self.blink_task = None;
            self.hot_lamp_off = false;
            return;
        }
        if self.blink_task.is_some() {
            return;
        }
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let keep = this.update(cx, |v, cx| {
                    if !v.current.is_hot || v.current.is_standby || cx.reduce_motion() {
                        v.hot_lamp_off = false;
                        v.blink_task = None;
                        return false;
                    }
                    v.hot_lamp_off = !v.hot_lamp_off;
                    cx.notify();
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn render_snapshot(
        snap: &MiniBarSnapshot,
        hot_lamp_off: bool,
        t: &HudTheme,
        viewport_w: f32,
    ) -> Div {
        let digit_col = if snap.is_standby {
            t.ink_soft
        } else if snap.is_hot {
            t.danger
        } else {
            t.ink
        };
        let lamp = if snap.is_standby {
            div()
                .size(px(8.))
                .flex_none()
                .border_2()
                .border_color(t.ink_soft)
        } else if snap.is_hot {
            div()
                .size(px(8.))
                .flex_none()
                .bg(t.danger)
                .opacity(if hot_lamp_off { opacity::BLINK } else { 1.0 })
        } else {
            div().size(px(8.)).flex_none().bg(t.ink)
        };

        div()
            .w(px(viewport_w))
            .h_full()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(lamp)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            // 슬롯/종류 배지
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(4.))
                                    .py(px(1.))
                                    .border_1()
                                    .border_color(if snap.is_hot { t.danger } else { t.ink_soft })
                                    .rounded(px(dim::RADIUS))
                                    .text_color(if snap.is_hot { t.danger } else { t.ink_soft })
                                    .hud_type(HudType::EnMed)
                                    .whitespace_nowrap()
                                    .child(mixed(snap.slot_tag.clone(), HudType::EnMed)),
                            )
                            // 제목(단일 줄 말줄임)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(if snap.is_standby { t.ink_soft } else { t.ink })
                                    .hud_type(HudType::Caption)
                                    .child(mixed(snap.title.clone(), HudType::Caption)),
                            )
                            // 임박 칩(<= 1m)
                            .when(snap.is_hot, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px(px(4.))
                                        .py(px(1.))
                                        .bg(t.danger)
                                        .rounded(px(dim::RADIUS))
                                        .text_color(t.ground)
                                        .hud_type(HudType::Micro)
                                        .whitespace_nowrap()
                                        .child(tr::hot()),
                                )
                            })
                            // 남은 활성 타이머 +N 칩
                            .when(snap.other_active > 0, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px(px(4.))
                                        .py(px(1.))
                                        .border_1()
                                        .border_color(t.ink_soft)
                                        .rounded(px(dim::RADIUS))
                                        .text_color(t.ink)
                                        .hud_type(HudType::EnMed)
                                        .whitespace_nowrap()
                                        .child(format!("+{}", snap.other_active)),
                                )
                            }),
                    )
                    // 16필 소형 진행 미터(7px 높이, 2px 간격)
                    .child(
                        HudMeter::new(snap.total_pills, snap.lit_pills)
                            .height(7.0)
                            .gap(2.0)
                            .hot(snap.is_hot)
                            .dimmed(snap.is_standby)
                            .theme(*t),
                    ),
            )
            // 22px 7세그 카운트다운(1초/1분 단위, 밀리초 없음)
            .child(
                div()
                    .flex_none()
                    .opacity(if snap.is_standby {
                        opacity::DISABLED
                    } else {
                        1.0
                    })
                    .child(seg7(&snap.rem_text, 22.0, digit_col)),
            )
    }
}

impl Render for MiniBarView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let active_snap = self.slide.as_ref().map_or(&self.current, |s| &s.incoming);
        let t = HudTheme::pick(active_snap.is_hot);
        let frame_col = if active_snap.is_standby {
            t.ink_soft
        } else if active_snap.is_hot {
            t.danger
        } else {
            t.ink
        };
        let viewport_w = (MINIBAR_W - MINIBAR_PINNED_W - 2.0).max(240.0);
        let on_expand = self.on_expand.clone();
        let target_aria = active_snap
            .id
            .as_deref()
            .map(|id| format!("{id}:{}", active_snap.title))
            .unwrap_or_else(|| "STANDBY".to_string());

        let viewport = if let Some(slide) = &self.slide {
            let (out_x, in_x) = slide.offsets(viewport_w);
            div()
                .id("minibar-viewport")
                .role(Role::Status)
                .accessibility_id("minibar-target")
                .aria_label(target_aria)
                .relative()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(out_x))
                        .w(px(viewport_w))
                        .child(Self::render_snapshot(
                            &slide.outgoing,
                            false,
                            &t,
                            viewport_w,
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(in_x))
                        .w(px(viewport_w))
                        .child(Self::render_snapshot(
                            &slide.incoming,
                            self.hot_lamp_off,
                            &t,
                            viewport_w,
                        )),
                )
        } else {
            div()
                .id("minibar-viewport")
                .role(Role::Status)
                .accessibility_id("minibar-target")
                .aria_label(target_aria)
                .relative()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(Self::render_snapshot(
                    &self.current,
                    self.hot_lamp_off,
                    &t,
                    viewport_w,
                ))
        };

        div()
            .id("minibar-root")
            .role(Role::Status)
            .accessibility_id("minibar-root")
            .aria_label(tr::mini())
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.ground)
            .border_1()
            .border_color(frame_col)
            .rounded(px(dim::RADIUS))
            .text_color(t.ink)
            // 상단 2px 상태 강조 바
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(frame_col),
            )
            // 몸통 전체 드래그 이동(펼치기 버튼만 .occlude() 보호)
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
                    .pt(px(2.))
                    .flex()
                    .items_center()
                    .child(viewport)
                    // 우측 고정 구분선 + 30px 펼치기 버튼(.occlude())
                    .child(
                        div()
                            .w(px(MINIBAR_PINNED_W))
                            .flex_none()
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .pr(px(6.))
                            .child(div().w(px(1.)).h(px(26.)).bg(t.line))
                            .child(
                                HudWinCtrlButton::new(
                                    "minibar-expand",
                                    HudIcon::Expand,
                                    tr::expand(),
                                    tr::expand_aria(),
                                )
                                .height(30.0)
                                .theme(t)
                                .track_focus(&self.expand_focus)
                                .accessibility_id("minibar-expand")
                                .on_click(move |_, w, cx| on_expand(w, cx)),
                            ),
                    ),
            )
    }
}
