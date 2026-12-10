use futures::StreamExt;
use futures::channel::mpsc::Receiver;
use gpui::prelude::*;
use gpui::{
    App, Context, IntoElement, ObjectFit, ParentElement, Render, Styled, Window, WindowOptions,
    div, img, px,
};
use gpui_component::{Root, button::Button};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

struct Spike;

impl Render for Spike {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // shortcut: 렌더마다 env를 읽음. N5에서 시작 시 한 번 읽어 상태로 보관.
        let gif = super::home()
            .ok()
            .map(|h| h.join("theme").join("running.gif"));
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .p_2()
            .children(gif.map(|g| {
                img(g)
                    .w(px(240.0))
                    .h(px(240.0))
                    .object_fit(ObjectFit::Contain)
                    .id("running-gif")
            }))
            .child(
                Button::new("toast")
                    .label("토스트")
                    .on_click(|_, _, _| toast("seal-timer", "N3 스파이크 토스트")),
            )
    }
}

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

pub fn run(mut show_rx: Receiver<()>, auto_toast: bool, hidden: bool) {
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        let opening = cx.open_window(
            WindowOptions {
                show: !hidden,
                focus: !hidden,
                ..Default::default()
            },
            |window, cx| {
                // 닫기 = 숨김. 프로세스는 유지된다.
                window.on_window_should_close(cx, |window, _| {
                    set_visible(window, false);
                    false
                });
                let view = cx.new(|_| Spike);
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        if !hidden {
            cx.activate(true);
        }
        if auto_toast {
            toast("seal-timer", "N3 스파이크 토스트");
        }
        cx.spawn(async move |cx| {
            let handle = opening.await.expect("창 열기");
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
