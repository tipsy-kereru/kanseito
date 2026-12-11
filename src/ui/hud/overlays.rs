//! N12c 발화 오버레이 창:
//! - UC-19 상단 HUD 배너 (`BannerView`, 560×88, 프레임리스, 8칸 1초 분절 TTL, 호버/포커스 일시정지, reduce_motion)
//! - UC-20 화면 테두리 글로우 (`EdgeGlowView`, 투명·클릭 통과, 0.5Hz × 3회 = 6초 숨쉬기, reduce_motion 정적 6초)

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Context, FocusHandle, Hsla, KeyDownEvent, Render, Role, Subscription, Task, Window,
    WindowControlArea, div, linear_color_stop, linear_gradient, px,
};
use seal_timer::scheduler::Notice;

use super::fonts::{HudText, HudType};
use super::logic::{
    BANNER_TTL_SECS, BannerTtlState, EDGE_GLOW_DURATION_MS, EDGE_GLOW_TICK_MS, banner_subtitle,
    edge_glow_opacity,
};
use super::parts::HudButton;
use super::theme::{HudTheme, dim, opacity};
use super::views::hud_gif;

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
        let t = HudTheme::normal();
        let paused = self.ttl.is_paused();
        let lit = self.ttl.lit_cells();
        let subtitle = banner_subtitle(self.notice.schedule_kind, paused);

        let ttl_bar = div()
            .id("banner-ttl")
            .accessibility_id("banner-ttl")
            .aria_label("자동 사라짐 남은 시간")
            .absolute()
            .left(px(6.))
            .right(px(6.))
            .bottom(px(5.))
            .h(px(6.))
            .flex()
            .gap(px(3.))
            .children((0..usize::from(BANNER_TTL_SECS)).map(|i| {
                div()
                    .flex_1()
                    .h_full()
                    .bg(t.done)
                    .when(i >= lit, |d| d.opacity(opacity::OFF))
            }));

        div()
            .id("banner-root")
            .role(Role::Status)
            .accessibility_id("banner-root")
            .aria_label("발화 배너")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.ground)
            .border_1()
            .border_color(t.ink)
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
                    .px(px(dim::S3))
                    .pt(px(10.))
                    .pb(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(dim::S3))
                    .child(hud_gif(
                        &self.theme_dir,
                        &self.have_gif,
                        "banner",
                        "fired",
                        56.0,
                        &t,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(2.))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(dim::S2))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(t.ink)
                                            .hud_type(HudType::Sub)
                                            .child(self.notice.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(t.ink_soft)
                                            .hud_type(HudType::EnMicro)
                                            .child(subtitle),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_color(t.ink)
                                    .hud_type(HudType::Ui)
                                    .child(self.notice.body.clone()),
                            ),
                    )
                    .child(
                        div().flex_none().occlude().child(
                            HudButton::new("banner-close", "닫기", "CLOSE")
                                .small()
                                .theme(t)
                                .track_focus(&self.close_focus)
                                .accessibility_id("banner-close")
                                .on_click(|_, w, _| w.remove_window()),
                        ),
                    ),
            )
            .child(ttl_bar)
    }
}

// ───── UC-20 화면 테두리 글로우 오버레이 ─────

pub struct EdgeGlowView {
    opacity: f32,
    _task: Option<Task<()>>,
}

impl EdgeGlowView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let reduce = cx.reduce_motion();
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
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(EDGE_GLOW_TICK_MS))
                        .await;
                    let ms = started.elapsed().as_millis() as u64;
                    if ms >= EDGE_GLOW_DURATION_MS {
                        let _ = wh.update(cx, |_, w, _| w.remove_window());
                        break;
                    }
                    let op = edge_glow_opacity(ms, false);
                    if this
                        .update(cx, |v, cx| {
                            v.opacity = op;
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
            opacity: edge_glow_opacity(0, reduce),
            _task: Some(task),
        }
    }
}

impl Render for EdgeGlowView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = HudTheme::normal();
        let glow_from = t.done_glow;
        let glow_to = Hsla {
            a: 0.0,
            ..t.done_glow
        };

        div()
            .id("edge-glow-root")
            .accessibility_id("edge-glow-root")
            .relative()
            .size_full()
            .opacity(self.opacity)
            // 4면 안쪽 글로우(28px, HudTheme::done_glow 토큰만 사용)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(28.))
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
                    .h(px(28.))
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
                    .w(px(28.))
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
                    .w(px(28.))
                    .bg(linear_gradient(
                        270.0,
                        linear_color_stop(glow_from, 0.0),
                        linear_color_stop(glow_to, 1.0),
                    )),
            )
            // 2px 외곽 민트 테두리(HudTheme::done)
            .child(div().absolute().inset_0().border_2().border_color(t.done))
            // 4모서리 HUD L자 브래킷(16×16, 안쪽 4px 여백)
            .child(
                div()
                    .absolute()
                    .left(px(4.))
                    .top(px(4.))
                    .size(px(16.))
                    .border_t_2()
                    .border_l_2()
                    .border_color(t.done),
            )
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .top(px(4.))
                    .size(px(16.))
                    .border_t_2()
                    .border_r_2()
                    .border_color(t.done),
            )
            .child(
                div()
                    .absolute()
                    .left(px(4.))
                    .bottom(px(4.))
                    .size(px(16.))
                    .border_b_2()
                    .border_l_2()
                    .border_color(t.done),
            )
            .child(
                div()
                    .absolute()
                    .right(px(4.))
                    .bottom(px(4.))
                    .size(px(16.))
                    .border_b_2()
                    .border_r_2()
                    .border_color(t.done),
            )
    }
}
