//! HUD 디자인 시스템 기반(N10a + N13): 토큰·글자·번들 폰트·부품·도형·표시 규칙.
//! 기준: `D:\agent-workspace\workspaces\seal-timer\design\screens\index.html` r9 (sha256 `25fc4d15b0c5afa4…`).
//! (Spec·토큰 / Spec·글자 / Spec·부품 상태 / Spec·GPUI 아트보드, Motion 보드).
//! N10b(메인 창)·N10c(대화상자·팝업)가 이 모듈을 쓴다. 지금 창 동작은 바꾸지 않는다.

pub mod dialogs;
pub mod fonts;
pub mod geom;
pub mod i18n;
pub mod logic;
pub mod overlays;
pub mod parts;
pub mod picker;
pub mod theme;
pub mod views;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{App, px};
use gpui_component::{Theme, ThemeMode};

use theme::HudTheme;

/// gpui-component(입력·스크롤·Root·기존 N5 대화상자/팝업)가 어두운 HUD 색과 글꼴로 그리게 전역 테마를 맞춘다.
pub fn apply_component_theme(cx: &mut App, t: &HudTheme) {
    let t = *t;
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, move |th| {
        th.font_family = fonts::sans(i18n::lang()).into();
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

/// DoD 4 검증용 선택적 디버그 카운터. `SEAL_TIMER_DEBUG_NOTIFY=<파일경로>` 환경 변수가 있을 때만 기록한다.
pub mod debug_notify {
    use super::*;

    static LOG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    static MAIN: AtomicU64 = AtomicU64::new(0);
    static DETAIL: AtomicU64 = AtomicU64::new(0);
    static ROW: AtomicU64 = AtomicU64::new(0);
    static FINISHED: AtomicU64 = AtomicU64::new(0);
    static POLLS: AtomicU64 = AtomicU64::new(0);

    fn log_path() -> Option<&'static PathBuf> {
        LOG_PATH
            .get_or_init(|| {
                std::env::var_os("SEAL_TIMER_DEBUG_NOTIFY")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .as_ref()
    }

    pub fn inc_main() {
        if log_path().is_some() {
            MAIN.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn inc_detail() {
        if log_path().is_some() {
            DETAIL.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn inc_row() {
        if log_path().is_some() {
            ROW.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn inc_finished() {
        if log_path().is_some() {
            FINISHED.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn inc_poll() {
        if log_path().is_some() {
            POLLS.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 창 활성/숨김 전환이나 종료 시 누적 카운터를 한 줄로 기록한다(숨김 중 타이머·쓰기 없음).
    pub fn mark(tag: &str, live: bool) {
        let Some(p) = log_path() else {
            return;
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(
                f,
                "ts_ms={ts} event={tag} live={} main={} detail={} row={} finished={} polls={}",
                u8::from(live),
                MAIN.load(Ordering::Relaxed),
                DETAIL.load(Ordering::Relaxed),
                ROW.load(Ordering::Relaxed),
                FINISHED.load(Ordering::Relaxed),
                POLLS.load(Ordering::Relaxed),
            );
        }
    }
}
