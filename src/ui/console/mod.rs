//! 서버 관제 GUI(NET-01). 메인 앱 프로세스 안의 창이며(NET-02) 운영자 전용이다. 주입된 콜백으로만 서버에 요청한다.
//! 명령 실행·원격 전송 없음. 콜백은 백그라운드 실행기에서만 부른다.
//!
//! 창은 하나만 뜬다. 닫기(X)는 창만 닫고 서버는 계속 돈다. 서버 중지는 설정의 작동 모드를 바꾸는
//! 확인 흐름(`mode::switch`)으로만 하며 적용은 다음 시작이다.

mod data;
mod draw;
mod fonts;
pub(super) mod i18n;
mod view;

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Global, TitlebarOptions, WindowBounds, WindowOptions,
    px, size,
};
use gpui_component::Root;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// 운영자 요청 콜백. 요청 JSON → 성공 데이터 또는 오류 코드.
pub type Call = Arc<dyn Fn(serde_json::Value) -> Result<serde_json::Value, String> + Send + Sync>;

/// 관제창 한 개의 자리.
#[derive(Clone, Copy)]
enum Slot {
    Closed,
    Opening,
    Open(AnyWindowHandle),
}

struct Single(Rc<Cell<Slot>>);
impl Global for Single {}

/// 관제창이 떠 있거나 뜨는 중인지.
pub fn is_open(cx: &App) -> bool {
    match cx.try_global::<Single>().map(|s| s.0.get()) {
        Some(Slot::Opening) => true,
        Some(Slot::Open(h)) => cx.windows().contains(&h),
        _ => false,
    }
}

/// 관제창을 열고, 이미 열려 있으면 앞으로 가져온다. `host_error`는 서버 시작 실패 사유이며 창에 계속 표시한다.
pub fn open(cx: &mut App, call: Call, host_error: Option<String>) {
    if !cx.has_global::<Single>() {
        cx.set_global(Single(Rc::new(Cell::new(Slot::Closed))));
    }
    let slot = cx.global::<Single>().0.clone();
    match slot.get() {
        Slot::Opening => return,
        Slot::Open(h) if h.update(cx, |_, w, _| w.activate_window()).is_ok() => {
            cx.activate(true);
            return;
        }
        _ => {}
    }
    slot.set(Slot::Opening);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(view::W), px(view::H)),
                cx,
            ))),
            window_min_size: Some(size(px(view::W), px(view::H))),
            titlebar: Some(TitlebarOptions {
                title: Some("kanseito / SERVER".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            let v = cx.new(|cx| view::ConsoleView::new(call, host_error, window, cx));
            cx.new(|cx| Root::new(v, window, cx))
        },
    );
    cx.spawn(async move |cx| match opened.await {
        Ok(h) => {
            slot.set(Slot::Open(h.into()));
            cx.update(|cx| cx.activate(true))
        }
        Err(e) => {
            slot.set(Slot::Closed);
            eprintln!("{}", i18n::window_error(e));
        }
    })
    .detach();
}
