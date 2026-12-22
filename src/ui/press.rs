//! 마우스·키보드 클릭과 보조 기술(UI Automation, VoiceOver)의 누르기를 함께 받는다.
//!
//! GPUI의 기본 처리는 보조 기술의 누르기를 요소 가운데 좌표의 마우스 클릭으로 바꾼다. 스크롤에 가려진 버튼이면
//! 그 자리에 보이는 다른 버튼이 눌린다. 여기서는 그 좌표가 정말 이 요소일 때만 클릭하고, 스크롤에 가려졌으면
//! 요소의 동작을 직접 부른다. 대화상자 같은 것이 막고 있으면 아무것도 하지 않는다.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AccessibleAction, App, ClickEvent, Div, Hitbox, HitboxBehavior, Modifiers, MouseButton,
    MouseClickEvent, MouseDownEvent, MouseUpEvent, PlatformInput, Stateful, Window, canvas,
};

pub trait Press: Sized {
    /// `pointer_only`(승인·거부·삭제 확정)는 화면에 보일 때만 눌린다.
    fn on_press(
        self,
        pointer_only: bool,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self;
}

impl Press for Stateful<Div> {
    fn on_press(
        self,
        pointer_only: bool,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let f = Rc::new(f);
        let direct = f.clone();
        // 이번 프레임의 (요소, 요소가 놓인 보이는 영역). 히트 테스트가 잘림과 가림을 모두 판정한다.
        let area = Rc::new(RefCell::new(None::<(Hitbox, Hitbox)>));
        let seen = area.clone();
        self.on_click(move |e, w, cx| f(e, w, cx))
            .on_a11y_action(AccessibleAction::Click, move |_, w, cx| {
                let Some((own, view)) = seen.borrow().clone() else {
                    return;
                };
                let position = own.bounds.center();
                if own.is_hovered_at(position, w) {
                    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
                    let down = MouseDownEvent {
                        button,
                        position,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    };
                    let up = MouseUpEvent {
                        button,
                        position,
                        modifiers,
                        click_count: 1,
                    };
                    w.dispatch_event(PlatformInput::MouseDown(down), cx);
                    w.dispatch_event(PlatformInput::MouseUp(up), cx);
                } else if !pointer_only
                    && !view.bounds.contains(&position)
                    && view.is_hovered_at(nearest(&view, position), w)
                {
                    direct(&ClickEvent::Mouse(MouseClickEvent::default()), w, cx);
                }
            })
            .child(
                canvas(
                    move |bounds, window, _| {
                        let view = window.content_mask().bounds;
                        *area.borrow_mut() = Some((
                            window.insert_hitbox(bounds, HitboxBehavior::Normal),
                            window.insert_hitbox(view, HitboxBehavior::Normal),
                        ));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
    }
}

/// `area` 안에서 `p`에 가장 가까운 점.
fn nearest(area: &Hitbox, p: gpui::Point<gpui::Pixels>) -> gpui::Point<gpui::Pixels> {
    let edge = gpui::px(1.);
    let (min, max) = (area.bounds.origin, area.bounds.bottom_right());
    gpui::point(
        p.x.min(max.x - edge).max(min.x),
        p.y.min(max.y - edge).max(min.y),
    )
}
