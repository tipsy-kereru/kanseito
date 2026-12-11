//! HUD 디자인 시스템 기반(N10a): 토큰·글자·번들 폰트·부품·도형·표시 규칙.
//! 기준: `D:\agent-workspace\workspaces\seal-timer\design\screens\index.html` sha256 `d523e8c71b8772e3…`
//! (Spec·토큰 / Spec·글자 / Spec·부품 상태 / Spec·GPUI 아트보드, Motion 보드).
//! N10b(메인 창)·N10c(대화상자·팝업)가 이 모듈을 쓴다. 지금 창 동작은 바꾸지 않는다.

pub mod fonts;
pub mod geom;
pub mod logic;
pub mod parts;
pub mod theme;

use gpui::{App, px};
use gpui_component::Theme;

use theme::HudTheme;

/// gpui-component(입력·스크롤·Root)가 HUD 색과 글꼴로 그리게 전역 테마를 맞춘다.
/// 지금은 갤러리 전용(메인 창은 N10b에서 전환).
pub fn apply_component_theme(cx: &mut App, t: &HudTheme) {
    let t = *t;
    Theme::update(cx, move |th| {
        th.font_family = fonts::SANS.into();
        th.mono_font_family = fonts::MONO.into();
        th.font_size = px(15.);
        th.radius = px(theme::dim::RADIUS);
        th.radius_lg = px(theme::dim::RADIUS);
        th.shadow = false;
        th.background = t.ground;
        th.foreground = t.ink;
        th.muted_foreground = t.ink_soft;
        th.border = t.ink_soft;
        th.caret = t.ink;
        th.selection = gpui::Hsla { a: 0.3, ..t.ink };
        th.scrollbar = t.ground;
        th.scrollbar_thumb = t.ink_soft;
        th.scrollbar_thumb_hover = t.ink;
    });
}
