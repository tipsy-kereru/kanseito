//! 확인용 갤러리 창(N10a). `SEAL_TIMER_GALLERY=1`일 때만 열린다. 저장소·스케줄러·단일 인스턴스를 쓰지 않는다.
//! 시안 Spec·토큰 / Spec·글자 / Spec·부품 상태 아트보드와 나란히 비교하는 화면이다.

use crate::ui::hud::i18n as tr;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight, Hsla, Render,
    SharedString, Task, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_component::Root;
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use seal_timer::model::{PauseReason, Phase};

use super::hud;
use super::hud::fonts::{FONT_FILES, HudText, HudType, MONO, NARROW, SANS, SERIF};
use super::hud::geom::ChevronSize;
use super::hud::logic::{
    CHEVRON_STEP_MS, HOT_FLASH_END_MS, HOT_FLASH_MS, chevron_stage, chevron_ticks, fmt_rem,
    hot_flash_on, is_hot, meter_count, meter_lit, seg_h,
};
use super::hud::parts::{
    ChevronKind, Force, HudButton, HudChip, HudDay, HudField, HudMeter, HudTab, Mark,
    chamfer_panel, chevron, hazard, hot_band, rail, seg7, tab_head,
};
use super::hud::theme::{HudTheme, RAIL_STOPS, dim, opacity};

pub const ENV: &str = "SEAL_TIMER_GALLERY";

/// `SEAL_TIMER_GALLERY=1`일 때만 참. 그 밖의 값·없음이면 기본 실행 경로 그대로.
pub fn requested() -> bool {
    std::env::var_os(ENV).is_some_and(|v| v == "1")
}

fn pages() -> [(&'static str, &'static str); 5] {
    [
        (tr::type_fonts(), "TYPE · FONTS"),
        (tr::tokens(), "TOKENS"),
        (tr::states(), "STATES"),
        (tr::shapes(), "SHAPES · MOTION"),
        (tr::detail_hot(), "DETAIL · HOT"),
    ]
}

/// 갤러리만 띄운다(메인 창·트레이·스케줄러 없음).
pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        if let Ok(dir) = super::home() {
            tr::activate(seal_timer::settings::load(&dir).settings.language);
        }
        gpui_component::init(cx);
        hud::fonts::register(cx);
        hud::apply_component_theme(cx, &HudTheme::normal());
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1440.), px(980.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("seal-timer gallery".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let v = cx.new(|cx| Gallery::new(window, cx));
                cx.new(|cx| Root::new(v, window, cx))
            },
        )
        .detach();
        cx.activate(true);
    });
}

const CHEV_ROWS: usize = 6;

struct Gallery {
    page: usize,
    theme: HudTheme,
    inputs: Vec<Entity<InputState>>,
    live_input: Entity<InputState>,
    code_input: Entity<InputState>,
    textarea: Entity<TextareaState>,
    live_focus: [FocusHandle; 3],
    kind_focus: [FocusHandle; 3],
    day_focus: Vec<FocusHandle>,
    kind: usize,
    days: [bool; 7],
    clicks: usize,
    chev_tick: u64,
    chev_task: Option<Task<()>>,
    hot: bool,
    flash_on: bool,
    flash_task: Option<Task<()>>,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mk = |v: &str, window: &mut Window, cx: &mut Context<Self>| {
            let v = v.to_string();
            cx.new(|cx| InputState::new(window, cx).default_value(v))
        };
        let inputs = [
            "아침알림",
            "아침알림",
            "아침알림",
            "7시반",
            "매 10분",
            "C:\\Users\\me",
        ]
        .into_iter()
        .map(|v| mk(v, window, cx))
        .collect();
        let live_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr::title_hint()));
        let code_input = mk("ping -n 1 example.com -> != =>", window, cx);
        let textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .default_value(
                    "cargo build --release &&\n  copy target\\release\\app.exe D:\\drop\\",
                )
        });
        Gallery {
            page: 0,
            theme: HudTheme::normal(),
            inputs,
            live_input,
            code_input,
            textarea,
            live_focus: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
            kind_focus: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
            day_focus: (0..7).map(|_| cx.focus_handle()).collect(),
            kind: 2,
            days: [true, true, true, true, true, false, false],
            clicks: 0,
            chev_tick: 0,
            chev_task: None,
            hot: false,
            flash_on: true,
            flash_task: None,
        }
    }

    /// 쉐브론 1회 점등: 100ms 단발 타이머를 `chevron_ticks`번 돌고 끝(상시 폴링 없음). 감속 모션이면 최종 상태.
    fn play_chevrons(&mut self, cx: &mut Context<Self>) {
        let end = chevron_ticks(CHEV_ROWS);
        if cx.reduce_motion() {
            self.chev_tick = end;
            self.chev_task = None;
            cx.notify();
            return;
        }
        self.chev_tick = 0;
        self.chev_task = Some(cx.spawn(async move |this, cx| {
            for tick in 1..=end {
                cx.background_executor()
                    .timer(Duration::from_millis(CHEVRON_STEP_MS))
                    .await;
                if this
                    .update(cx, |g, cx| {
                        g.chev_tick = tick;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
        }));
        cx.notify();
    }

    /// 임박 전환: 상세만 200ms 켜짐-꺼짐-켜짐 1회 후 유지. 감속 모션이면 바로 켜짐.
    fn toggle_hot(&mut self, cx: &mut Context<Self>) {
        self.hot = !self.hot;
        self.flash_task = None;
        let animate = self.hot && !cx.reduce_motion();
        self.flash_on = hot_flash_on(0, animate);
        if animate {
            self.flash_task = Some(cx.spawn(async move |this, cx| {
                let mut ms = 0;
                while ms < HOT_FLASH_END_MS {
                    cx.background_executor()
                        .timer(Duration::from_millis(HOT_FLASH_MS))
                        .await;
                    ms += HOT_FLASH_MS;
                    if this
                        .update(cx, |g, cx| {
                            g.flash_on = hot_flash_on(ms, true);
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            }));
        }
        cx.notify();
    }
}

// ───── 공용 조각 ─────

fn hex(h: Hsla) -> String {
    let r = h.to_rgb();
    let v = |x: f32| (x * 255.0).round() as u8;
    if r.a < 1.0 {
        format!("rgba({},{},{},{:.2})", v(r.r), v(r.g), v(r.b), r.a)
    } else {
        format!("#{:02x}{:02x}{:02x}", v(r.r), v(r.g), v(r.b))
    }
}

fn section(ko: &str, en: &str, t: &HudTheme) -> Div {
    div()
        .flex()
        .items_end()
        .gap(px(dim::S2))
        .mt(px(dim::S4))
        .mb(px(dim::S2))
        .pb(px(dim::S1))
        .border_b_2()
        .border_color(t.ink)
        .child(div().hud_type(HudType::Section).child(ko.to_string()))
        .children(tr::secondary(|| {
            div()
                .text_color(t.ink_soft)
                .hud_type(HudType::En)
                .child(en.to_string())
        }))
}

fn note(s: impl Into<SharedString>, t: &HudTheme) -> Div {
    div()
        .text_color(t.ink_soft)
        .hud_type(HudType::Note)
        .child(s.into())
}

fn cell(w: f32) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(px(dim::S2))
        .w(px(w))
        .flex_none()
        .p(px(dim::S2))
}

fn row(t: &HudTheme) -> Div {
    div()
        .flex()
        .items_start()
        .border_b_1()
        .border_color(t.line)
        .py(px(dim::S1))
}

fn state_chips(t: &HudTheme) -> Vec<HudChip> {
    [
        (tr::pending_phase(), Mark::Fill(t.amber)),
        (tr::active(), Mark::Fill(t.ink)),
        (tr::running_phase(), Mark::Fill(t.ink)),
        ("재시도 대기(2/3)", Mark::Fill(t.danger)),
        (tr::pause(), Mark::Hollow(t.ink_soft)),
        (tr::failed_phase(), Mark::Fill(t.danger)),
        (tr::done(), Mark::Fill(t.done)),
        (tr::done_missed(), Mark::Hollow(t.amber)),
    ]
    .into_iter()
    .map(|(l, m)| HudChip::new(l, m).theme(*t))
    .collect()
}

fn id(name: &'static str, i: usize) -> ElementId {
    (name, i).into()
}

// ───── 페이지 ─────

impl Gallery {
    fn page_type(&self) -> Div {
        let t = &self.theme;
        let total: usize = FONT_FILES.iter().map(|(_, b)| b.len()).sum();
        let sample =
            |label: String, family: &'static str, w: f32, text: &str, ligatures_off: bool| {
                let s = div()
                    .font_family(family)
                    .font_weight(FontWeight(w))
                    .text_size(px(24.))
                    .line_height(px(32.))
                    .child(text.to_string());
                let s = if ligatures_off {
                    s.font_features(gpui::FontFeatures::disable_ligatures())
                } else {
                    s
                };
                row(t)
                    .items_center()
                    .child(cell(360.).child(note(label, t)))
                    .child(div().flex_1().child(s))
            };
        let fonts = div()
            .child(section(tr::fonts(), "BUNDLED FONTS · add_fonts", t))
            .child(note(
                format!(
                    "include_bytes! 16개 {} bytes. 한글 2종은 KS X 1001 2,350자 서브셋, 영문 2종은 원본 글리프 전부. IBM Plex Sans KR 서브셋은 OFL §3(RFN \"Plex\") 때문에 패밀리 이름 \"{SANS}\".",
                    total
                ),
                t,
            ))
            .child(sample(format!("{SERIF} 900 · NotoSerifKR-Black.subset"), SERIF, 900., "잔여 승인요청 진행률 임박 · 0123 ABC", false))
            .child(sample(format!("{SERIF} 700 · NotoSerifKR-Bold.subset"), SERIF, 700., "정기점검 다음 발화 일시정지 월 화 수", false))
            .child(sample(format!("{SANS} 500 · SealSansKR-Medium.subset"), SANS, 500., "시간이 되었습니다 · 승인: 12-10 21:04:11", false))
            .child(sample(format!("{SANS} 400 · SealSansKR-Regular.subset"), SANS, 400., "비우면 데이터 폴더 · cwd: 타임아웃: 2분 ← → ↑ ↓", false))
            .child(sample(format!("{NARROW} 500 · ArchivoNarrow-Medium"), NARROW, 500., "SEAL-TIMER 0 · 5 · 10 · DUE", false))
            .child(sample(format!("{NARROW} 400 · ArchivoNarrow-Regular"), NARROW, 400., "REMAIN · APPROVAL REQUIRED · NEXT FIRE", false))
            .child(sample(format!("{MONO} 400 · 합자 끔(calt 0)"), MONO, 400., "ping -n 1 example.com -> != => <= === www", true))
            .child(sample(format!("{MONO} 500 · 합자 끔(calt 0)"), MONO, 500., "ping -n 1 example.com -> != => <= === www", true))
            .child(section(tr::evidence(), "EVIDENCE", t))
            .child(sample(format!("{MONO} 400 · 비교: 합자 켬(기본)"), MONO, 400., "ping -n 1 example.com -> != => <= === www", false))
            .child(sample(format!("{SERIF} 900 · KS X 1001 밖 글자(뷁 똠 햏)"), SERIF, 900., "명조 뷁 똠 햏 명조", false))
            .child(note("위 줄: 서브셋에 없는 뷁·똠·햏만 OS 폴백 고딕으로 그려진다(시스템 Noto Serif KR VF였다면 명조로 그려졌을 것). 번들 서브셋이 선택됐다는 근거.", t))
            .child(sample("비교: Malgun Gothic 700(OS)".into(), "Malgun Gothic", 700., "잔여 승인요청 진행률 임박 · 0123 ABC", false))
            .child(sample("비교: Segoe UI 400(OS)".into(), "Segoe UI", 400., "REMAIN · APPROVAL REQUIRED · NEXT FIRE", false));
        let types = div()
            .child(section(tr::type_styles(), "TYPE · HudType", t))
            .children(HudType::ALL.into_iter().map(|ty| {
                let s = ty.spec();
                let text = match ty {
                    HudType::Hero => "잔여",
                    HudType::Title => "승인요청",
                    HudType::Section => "진행률 임박",
                    HudType::Slot => "T1",
                    HudType::Sub => "정기점검 다음 발화",
                    HudType::Label => "일시정지 월 화",
                    HudType::Slab => "실행 임박 완료",
                    HudType::Body => "시간이 되었습니다",
                    HudType::Ui => "승인: 12-10 21:04:11",
                    HudType::Caption => "주의: 여러 줄 명령(2줄)",
                    HudType::Note => "비우면 데이터 폴더",
                    HudType::Micro => "cwd: · 타임아웃: 2분",
                    HudType::Verdict => "TIME UP",
                    HudType::VerdictSm => "EXEC FAILED",
                    HudType::Stamp => "MISSED",
                    HudType::Brand => "SEAL-TIMER",
                    HudType::EnLg => "REMAIN",
                    HudType::En => "APPROVAL REQUIRED",
                    HudType::EnBold => "ALERT · WARNING",
                    HudType::EnMed => "ACTIVE · GIF",
                    HudType::EnMicro => "NEXT FIRE · CLOSE",
                    HudType::Tick => "0 · 5 · 10 · DUE",
                    HudType::Code => "ping -n 1 example.com",
                    HudType::CodeSm => "C:\\Users\\me",
                };
                row(t)
                    .items_center()
                    .child(cell(460.).child(div().hud_type(ty).child(text)))
                    .child(cell(220.).child(div().hud_type(HudType::CodeSm).child(ty.css())))
                    .child(cell(320.).child(note(
                        format!("{} {}px/{}px {}", s.weight, s.size, s.line, s.family),
                        t,
                    )))
            }));
        div().child(fonts).child(types)
    }

    fn page_tokens(&self) -> Div {
        let t = &self.theme;
        let colors: [(&str, Hsla, &str); 17] = [
            ("--taste-ground", t.ground, "바탕"),
            ("--taste-ink", t.ink, "주 잉크"),
            ("--taste-ink-soft", t.ink_soft, "보조 잉크"),
            ("--taste-danger", t.danger, "실패·위험·임박"),
            ("--taste-done", t.done, "완료·승인·주 동작·포커스"),
            ("--taste-amber", t.amber, "승인 대기·놓침·노치"),
            ("--hud-board", t.board, "쉐브론 보드"),
            ("--hud-ink-base", t.ink_base, "hot에서도 주황(동작 버튼)"),
            ("--taste-meter-calm", t.meter_calm, "막대 초반 40%"),
            ("--taste-meter-mid", t.meter_mid, "막대 중반 20%"),
            ("--taste-meter-near", t.meter_near, "막대 후반 20%"),
            ("--hud-line", t.line, "구분선"),
            ("--hud-line-sub", t.line_sub, "명령·이력 테두리"),
            ("--hud-press", t.press, "눌림 바탕"),
            ("--hud-scrim", t.scrim, "모달 뒤 막"),
            ("--hud-done-off", t.done_off, "재시도 꺼진 칸"),
            ("--hud-done-glow", t.done_glow, "완료 경계 빛"),
        ];
        let swatch = |(name, c, role): (&str, Hsla, &str)| {
            div()
                .flex()
                .items_center()
                .gap(px(dim::S3))
                .w(px(440.))
                .py(px(dim::S1))
                .border_b_1()
                .border_color(t.line)
                .child(
                    div()
                        .w(px(48.))
                        .h(px(20.))
                        .flex_none()
                        .border_1()
                        .border_color(t.line)
                        .bg(c),
                )
                .child(
                    div()
                        .w(px(200.))
                        .child(div().hud_type(HudType::CodeSm).child(name.to_string()))
                        .child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::CodeSm)
                                .child(hex(c)),
                        ),
                )
                .child(note(role.to_string(), t))
        };
        let hot = HudTheme::hot();
        div()
            .child(section(tr::colors(), "COLORS · HudTheme::normal()", t))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(dim::S6))
                    .children(colors.into_iter().map(swatch)),
            )
            .child(section(tr::rail(), "RAIL · 2색 그라데이션 4개", t))
            .child(div().w(px(900.)).h(px(28.)).child(rail(t)))
            .child(note(
                format!("{} · 위치 {:?}", t.rail.map(hex).join(" → "), RAIL_STOPS),
                t,
            ))
            .child(section("hot", "HudTheme::hot() · ink만 빨강", t))
            .child(
                div()
                    .flex()
                    .gap(px(dim::S6))
                    .child(swatch(("ink (hot)", hot.ink, "빨강 #eb3e44")))
                    .child(swatch(("ink_soft (hot)", hot.ink_soft, "그대로")))
                    .child(swatch((
                        "ink_base (hot)",
                        hot.ink_base,
                        "그대로(동작 버튼)",
                    ))),
            )
            .child(section(tr::dimensions(), "RADIUS · BORDER · S1–S6", t))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(dim::S6))
                    .children(
                        [
                            ("s1", dim::S1),
                            ("s2", dim::S2),
                            ("s3", dim::S3),
                            ("s4", dim::S4),
                            ("s5", dim::S5),
                            ("s6", dim::S6),
                        ]
                        .into_iter()
                        .map(|(n, v)| {
                            div()
                                .child(div().w(px(v)).h(px(v)).bg(t.ink))
                                .child(note(format!("{n} {v}px"), t))
                        }),
                    )
                    .child(
                        div()
                            .child(
                                div()
                                    .w(px(64.))
                                    .h(px(32.))
                                    .border_2()
                                    .rounded(px(dim::RADIUS))
                                    .border_color(t.ink),
                            )
                            .child(note(format!("radius {} · bw {}", dim::RADIUS, dim::BW), t)),
                    )
                    .child(
                        div()
                            .child(
                                div()
                                    .w(px(64.))
                                    .h(px(32.))
                                    .border_1()
                                    .border_color(t.ink_soft),
                            )
                            .child(note(format!("bw-thin {}", dim::BW_THIN), t)),
                    ),
            )
            .child(section(tr::opacity(), "OPACITY", t))
            .child(
                div().flex().gap(px(dim::S6)).children(
                    [
                        ("off", opacity::OFF),
                        ("dim", opacity::DIM),
                        ("miss", opacity::MISS),
                        ("wire", opacity::WIRE),
                        ("disabled", opacity::DISABLED),
                    ]
                    .into_iter()
                    .map(|(n, o)| {
                        div()
                            .child(div().w(px(64.)).h(px(32.)).bg(t.ink).opacity(o))
                            .child(note(format!("{n} {o}"), t))
                    }),
                ),
            )
    }

    fn page_states(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let w = 220.0;
        let last = || {
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(px(dim::S2))
                .flex_1()
                .min_w_0()
                .p(px(dim::S2))
        };
        let head = row(&t).border_b_2().border_color(t.ink).children(
            [
                tr::states(),
                tr::default_state(),
                "hover",
                tr::pressed(),
                "focus",
                tr::disabled_states(),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, h)| {
                let c = if i == 0 {
                    cell(130.)
                } else if i == 5 {
                    last()
                } else {
                    cell(w)
                };
                c.child(div().hud_type(HudType::Label).child(h))
            }),
        );
        let forces = [Force::None, Force::Hover, Force::Active, Force::Focus];
        let label = |s: &str| cell(130.).child(div().hud_type(HudType::Ui).child(s.to_string()));
        let btn_row = row(&t)
            .child(label(tr::button()))
            .children(forces.iter().enumerate().map(|(i, f)| {
                cell(w).child(HudButton::new(id("b", i), tr::edit_menu(), "EDIT").force(*f))
            }))
            .child(
                last()
                    .child(HudButton::new("b-dis", tr::edit_menu(), "EDIT").disabled(true))
                    .child(note("비활성: 불투명 .45", &t)),
            );
        let go_row = row(&t)
            .child(label(tr::primary_danger()))
            .child(
                cell(w)
                    .child(HudButton::new("go0", tr::approve(), "APPROVE").go())
                    .child(HudButton::new("dg0", tr::delete_menu(), "DELETE").danger()),
            )
            .child(
                cell(w).child(
                    HudButton::new("go1", tr::approve(), "APPROVE")
                        .go()
                        .force(Force::Hover),
                ),
            )
            .child(
                cell(w).child(
                    HudButton::new("dg2", tr::delete_menu(), "DELETE")
                        .danger()
                        .force(Force::Active),
                ),
            )
            .child(
                cell(w).child(
                    HudButton::new("go3", tr::approve(), "APPROVE")
                        .go()
                        .force(Force::Focus),
                ),
            )
            .child(
                last().child(
                    note(
                        "바 색이 의미: 민트 = 주 동작, 빨강 = 삭제. 한 화면에 민트 바는 하나",
                        &t,
                    )
                    .w_full(),
                ),
            );
        let sm_row = row(&t)
            .child(label(tr::small_button()))
            .children(forces.iter().enumerate().map(|(i, f)| {
                cell(w).child(
                    HudButton::new(id("s", i), tr::history(), "HISTORY")
                        .small()
                        .force(*f),
                )
            }))
            .child(
                last().child(
                    HudButton::new("s-dis", tr::history(), "HISTORY")
                        .small()
                        .disabled(true),
                ),
            );
        let kind_row = row(&t)
            .child(label(tr::type_tab()))
            .children(forces.iter().enumerate().map(|(i, f)| {
                cell(w).child(HudTab::kind(id("tk", i), tr::interval(), "INTERVAL").force(*f))
            }))
            .child(
                last()
                    .child(HudTab::kind("tk-on", tr::alarm(), "ALARM").on(true))
                    .child(HudTab::kind("tk-dis", tr::countdown(), "COUNTDOWN").disabled(true)),
            );
        let state_row = row(&t)
            .child(label(tr::state_tab()))
            .children(forces.iter().enumerate().map(|(i, f)| {
                cell(w).child(HudTab::state(id("ts", i), tr::pending(), "PENDING").force(*f))
            }))
            .child(
                last()
                    .child(HudTab::state("ts-on", tr::active(), "ACTIVE").on(true))
                    .child(note("선택 = 잉크 바(빨강 아님)", &t)),
            );
        let day_row = row(&t)
            .child(label(tr::day_toggle()))
            .children(
                forces
                    .iter()
                    .enumerate()
                    .map(|(i, f)| cell(w).child(HudDay::new(id("d", i), "토").force(*f))),
            )
            .child(
                last()
                    .child(HudDay::new("d-on", "월").on(true))
                    .child(HudDay::new("d-dis", tr::day_names()[6]).disabled(true))
                    .child(note("켜짐 = 잉크 바 · 비활성 .45", &t).w_full()),
            );
        let inp = |i: usize| Input::new(&self.inputs[i]).appearance(false);
        let field = |i: usize| {
            HudField::new(id("f", i), inp(i))
                .focused(self.inputs[i].read(cx).focus_handle(cx).is_focused(window))
        };
        let input_row = row(&t)
            .child(label(tr::input()))
            .child(cell(w).child(div().w(px(150.)).child(field(0))))
            .child(cell(w).child(div().w(px(150.)).child(field(1).force(Force::Hover))))
            .child(cell(w).child(note(tr::not_applicable(), &t)))
            .child(cell(w).child(div().w(px(150.)).child(field(2).force(Force::Focus))))
            .child(
                last()
                    .child(
                        div()
                            .w(px(210.))
                            .child(div().w(px(150.)).child(field(3).bad(true)))
                            .child(
                                div()
                                    .mt(px(dim::S1))
                                    .text_color(t.danger)
                                    .hud_type(HudType::Caption)
                                    .child("시각: HH:MM 형식이 아닙니다"),
                            ),
                    )
                    .child(
                        div().w(px(150.)).child(
                            HudField::new(
                                "f-ro",
                                Input::new(&self.inputs[4]).appearance(false).readonly(true),
                            )
                            .readonly(true),
                        ),
                    )
                    .child(
                        div().w(px(150.)).child(
                            HudField::new(
                                "f-dis",
                                Input::new(&self.inputs[5]).appearance(false).disabled(true),
                            )
                            .disabled(true),
                        ),
                    )
                    .child(note("오류 = 빨강 · 읽기 전용 = 점선 · 비활성 .45", &t).w_full()),
            );
        let chips = row(&t).child(label(tr::state_chip())).child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(dim::S2))
                .p(px(dim::S2))
                .children(state_chips(&t)),
        );
        let focus_btn = |i: usize, b: HudButton| {
            let h = self.live_focus[i].clone();
            b.track_focus(&h)
                .on_click(cx.listener(move |g, _, window, cx| {
                    g.clicks += 1;
                    h.focus(window, cx);
                    cx.notify();
                }))
        };
        let live = div()
            .child(section(
                tr::live(),
                "LIVE · 마우스 hover/눌림, 클릭하면 포커스",
                &t,
            ))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(dim::S3))
                    .child(focus_btn(
                        0,
                        HudButton::new("live0", tr::edit_menu(), "EDIT"),
                    ))
                    .child(focus_btn(
                        1,
                        HudButton::new("live1", tr::resume(), "RESUME").go(),
                    ))
                    .child(focus_btn(
                        2,
                        HudButton::new("live2", tr::delete_menu(), "DELETE")
                            .danger()
                            .small(),
                    ))
                    .child(note(tr::clicks(self.clicks), &t))
                    .child(
                        div().w(px(260.)).child(
                            HudField::new(
                                "live-in",
                                Input::new(&self.live_input).appearance(false),
                            )
                            .theme(t)
                            .focused(self.live_input.read(cx).focus_handle(cx).is_focused(window)),
                        ),
                    )
                    .child(
                        div().w(px(360.)).child(
                            HudField::new(
                                "live-code",
                                Input::new(&self.code_input).appearance(false),
                            )
                            .code()
                            .focused(self.code_input.read(cx).focus_handle(cx).is_focused(window)),
                        ),
                    ),
            )
            .child(
                div().mt(px(dim::S3)).w(px(520.)).child(
                    HudField::new("live-ta", Textarea::new(&self.textarea).appearance(false))
                        .multiline()
                        .code()
                        .focused(self.textarea.read(cx).focus_handle(cx).is_focused(window)),
                ),
            );
        let kinds = [
            (tr::countdown(), "COUNTDOWN"),
            (tr::interval(), "INTERVAL"),
            (tr::alarm(), "ALARM"),
        ];
        let live_kinds = div()
            .flex()
            .gap(px(dim::S3))
            .children(kinds.iter().enumerate().map(|(i, (ko, en))| {
                let h = self.kind_focus[i].clone();
                HudTab::kind(id("lk", i), *ko, *en)
                    .on(self.kind == i)
                    .theme(t)
                    .track_focus(&h)
                    .on_click(cx.listener(move |g, _, window, cx| {
                        g.kind = i;
                        h.focus(window, cx);
                        cx.notify();
                    }))
            }));
        let live_days =
            div()
                .flex()
                .gap(px(dim::S2))
                .children(tr::day_names().into_iter().enumerate().map(|(i, n)| {
                    let h = self.day_focus[i].clone();
                    HudDay::new(id("ld", i), n)
                        .on(self.days[i])
                        .theme(t)
                        .track_focus(&h)
                        .on_click(cx.listener(move |g, _, window, cx| {
                            g.days[i] = !g.days[i];
                            h.focus(window, cx);
                            cx.notify();
                        }))
                }));
        let live = live.child(
            div()
                .flex()
                .items_start()
                .gap(px(dim::S6))
                .mt(px(dim::S3))
                .child(live_kinds)
                .child(live_days),
        );
        div()
            .child(section(
                tr::component_states(),
                "COMPONENT STATES · Spec 부품 상태표",
                &t,
            ))
            .child(head)
            .child(btn_row)
            .child(go_row)
            .child(sm_row)
            .child(kind_row)
            .child(state_row)
            .child(day_row)
            .child(input_row)
            .child(chips)
            .child(live)
    }

    fn page_shapes(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let seg_samples = [
            ("2:45", 68.0),
            ("10:00", 56.0),
            ("167:59", 48.0),
            ("2:45", 40.0),
            ("--:--", 24.0),
            ("20:53:24", 20.0),
        ];
        let segs = div()
            .flex()
            .items_end()
            .gap(px(dim::S6))
            .children(seg_samples.into_iter().map(|(v, h)| {
                div()
                    .child(seg7(v, h, t.ink))
                    .child(note(format!("\"{v}\" h={h}"), &t))
            }))
            .child(
                div()
                    .child(seg7("0:42", 40.0, t.danger))
                    .child(note("hot 0:42", &t)),
            );
        let rems = [165u64, 300, 301, 61, 60, 35_999, 604_740];
        let rem_table = div()
            .flex()
            .flex_wrap()
            .gap(px(dim::S4))
            .children(rems.into_iter().map(|s| {
                let (v, unit) = fmt_rem(s);
                let h = seg_h(&v);
                div()
                    .p(px(dim::S2))
                    .border_1()
                    .border_color(t.line)
                    .child(note(format!("fmt_rem({s}) → \"{v}\" · seg_h {h}"), &t))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(dim::S2))
                            .child(seg7(&v, h, t.ink))
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Caption)
                                    .child(unit),
                            ),
                    )
            }));
        let compact_n = meter_count(500.0);
        let meters = div()
            .flex()
            .flex_col()
            .gap(px(dim::S3))
            .child(note("46칸, 남은 165/600초 → 켜짐 33 (meter_lit)", &t))
            .child(HudMeter::new(46, meter_lit(46, 165, 600)))
            .child(note("맨 앞 막대 깜빡임 꺼진 박자(head_off)", &t))
            .child(HudMeter::new(46, 33).height(40.).head_off(true))
            .child(note("hot: 전부 빨강", &t))
            .child(HudMeter::new(46, 44).height(40.).hot(true))
            .child(note(format!("접힌 상세: 폭 500 → {compact_n}칸, 74%"), &t))
            .child(
                HudMeter::new(compact_n, (compact_n as f32 * 0.74).round() as usize).height(32.),
            );
        let kinds = [
            (ChevronKind::Done, "완료 DONE"),
            (ChevronKind::Fail, "실패 FAIL"),
            (ChevronKind::Miss, "놓침 MISS (cap 2)"),
        ];
        let chev_static =
            div()
                .flex()
                .flex_col()
                .gap(px(dim::S2))
                .children(kinds.map(|(k, name)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(dim::S3))
                        .child(div().w(px(140.)).child(note(name, &t)))
                        .children((0..=3u8).flat_map(|s| {
                            [true, false].map(|up| {
                                div().p(px(dim::S1)).bg(t.board).child(chevron(
                                    ChevronSize::Popup,
                                    up,
                                    k,
                                    s,
                                    &t,
                                ))
                            })
                        }))
                        .child(note("단계 0·1·2·3 (위/아래)", &t))
                }));
        let board = div()
            .flex()
            .gap(px(dim::S3))
            .p(px(dim::S2))
            .bg(t.board)
            .child(chevron(ChevronSize::Board, true, ChevronKind::Done, 3, &t))
            .child(chevron(ChevronSize::Board, false, ChevronKind::Done, 3, &t))
            .child(chevron(ChevronSize::Board, true, ChevronKind::Miss, 3, &t))
            .child(chevron(ChevronSize::Board, false, ChevronKind::Miss, 3, &t));
        let tick = self.chev_tick;
        let column = |k: ChevronKind| {
            div()
                .flex()
                .flex_col()
                .gap(px(28.))
                .p(px(dim::S2))
                .bg(t.board)
                .children((0..CHEV_ROWS).rev().map(move |r| {
                    chevron(
                        ChevronSize::Popup,
                        true,
                        k,
                        chevron_stage(r, tick, k.cap()),
                        &t,
                    )
                }))
        };
        let live = div()
            .flex()
            .items_start()
            .gap(px(dim::S4))
            .child(column(ChevronKind::Done))
            .child(column(ChevronKind::Fail))
            .child(column(ChevronKind::Miss))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(dim::S2))
                    .child(note(
                        format!(
                            "1회 점등: 100ms 단계, 행 100ms 간격 아래→위. tick {tick}/{}",
                            chevron_ticks(CHEV_ROWS)
                        ),
                        &t,
                    ))
                    .child(
                        HudButton::new("replay", tr::replay(), "REPLAY")
                            .small()
                            .on_click(cx.listener(|g, _, _, cx| g.play_chevrons(cx))),
                    ),
            );
        let hazards = div()
            .flex()
            .items_center()
            .gap(px(dim::S6))
            .child(
                div()
                    .child(hazard(7.0, 14.0, t.danger).w(px(22.)).h(px(64.)))
                    .child(note("경고 사선 7/14", &t)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .w(px(520.))
                    .p(px(10.))
                    .border_2()
                    .rounded(px(dim::RADIUS))
                    .border_color(t.danger)
                    .child(
                        hazard(7.0, 14.0, t.danger)
                            .w(px(30.))
                            .h(px(64.))
                            .flex_none(),
                    )
                    .child(
                        div()
                            .child(div().hud_type(HudType::Sub).child(tr::read_failed()))
                            .child(note("STORE READ FAILED 띠(UC-02) 예시", &t)),
                    ),
            )
            .child(
                div()
                    .child(div().w(px(300.)).h(px(48.)).child(hot_band(&t)))
                    .child(note("임박 띠 12/24", &t)),
            );
        div()
            .child(section(
                tr::seg7(),
                "SEG7 · PathBuilder 다각형, 획 10%, 폭 62%",
                &t,
            ))
            .child(segs)
            .child(section(tr::remaining(), "fmt_rem · seg_h (UC-14)", &t))
            .child(rem_table)
            .child(section(tr::meter(), "HudMeter · 4색 구간", &t))
            .child(meters)
            .child(section(
                tr::chevron(),
                "CHEVRON · 완료 민트 / 실패 빨강 / 놓침 앰버",
                &t,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(dim::S6))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(dim::S3))
                            .child(chev_static)
                            .child(board),
                    )
                    .child(live),
            )
            .child(section(
                tr::hazard(),
                "HAZARD · 평행사변형 띠 (pattern_slash 안 씀)",
                &t,
            ))
            .child(hazards)
    }

    fn detail_mock(&self, hot: bool, secs: u64) -> Div {
        let t = HudTheme::pick(hot);
        let (v, unit) = fmt_rem(secs);
        let h = seg_h(&v);
        let n = 46;
        let lit = meter_lit(n, secs, 600);
        let frame = div()
            .flex_1()
            .border_2()
            .border_color(t.ink)
            .p(px(dim::S3))
            .child(HudMeter::new(n, lit).height(76.).hot(hot).theme(t))
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .mt(px(dim::S1))
                    .child(
                        div()
                            .child(div().hud_type(HudType::Hero).child(tr::remain()))
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnLg)
                                    .child("REMAIN")
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .min_h(px(90.))
                            .justify_end()
                            .child(seg7(&v, h, t.ink))
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::Caption)
                                    .child(unit),
                            ),
                    ),
            );
        let blk = div().w(px(188.)).flex_none().child(
            div()
                .flex()
                .border_2()
                .rounded(px(dim::RADIUS))
                .border_color(t.ink)
                .child(
                    div()
                        .flex_1()
                        .pt(px(dim::S2))
                        .pb(px(10.))
                        .pl(px(dim::S3))
                        .child(div().hud_type(HudType::Sub).child("T1·10MIN"))
                        .child(div().hud_type(HudType::Title).child(tr::example_check()))
                        .child(
                            div()
                                .text_color(t.ink_soft)
                                .hud_type(HudType::En)
                                .child("INTERVAL CHECK"),
                        ),
                )
                .child(
                    div()
                        .w(px(22.))
                        .m(px(7.))
                        .child(hazard(7.0, 14.0, t.danger).size_full()),
                ),
        );
        let tabs = div()
            .flex()
            .gap(px(dim::S3))
            .child(HudTab::state("m-p", tr::pending(), "PENDING").theme(t))
            .child(
                HudTab::state("m-a", tr::active(), "ACTIVE")
                    .on(true)
                    .theme(t),
            )
            .child(HudTab::state("m-s", tr::paused(), "PAUSED").theme(t))
            .child(HudTab::state("m-d", tr::done(), "DONE").theme(t))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(dim::S3))
                    .border_2()
                    .rounded(px(dim::RADIUS))
                    .border_color(t.ink)
                    .child(
                        div()
                            .child(div().hud_type(HudType::Sub).child(tr::next_fire()))
                            .children(tr::secondary(|| {
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("NEXT FIRE")
                            })),
                    )
                    .child(seg7("20:53:24", 20.0, t.ink)),
            );
        let acts = div()
            .flex()
            .justify_end()
            .gap(px(dim::S3))
            .child(HudButton::new("m-e", tr::edit_menu(), "EDIT").theme(t))
            .child(HudButton::new("m-h", tr::history(), "HISTORY").theme(t))
            .child(HudButton::new("m-pz", tr::pause(), "PAUSE").theme(t))
            .child(
                HudButton::new("m-x", tr::delete_menu(), "DELETE")
                    .danger()
                    .theme(t),
            );
        let content = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .flex()
            .flex_col()
            .gap(px(dim::S4))
            .pt(px(18.))
            .pr(px(dim::S5))
            .pb(px(dim::S4))
            .pl(px(dim::S6))
            .text_color(t.ink)
            .child(
                div()
                    .flex()
                    .gap(px(dim::S5))
                    .ml(px(56.))
                    .child(frame)
                    .child(blk),
            )
            .child(tabs)
            .child(acts);
        div()
            .relative()
            .w(px(664.))
            .h(px(470.))
            .flex_none()
            .child(div().absolute().top_0().left_0().size_full().child(if hot {
                hot_band(&t)
            } else {
                rail(&t)
            }))
            .child(
                div()
                    .absolute()
                    .left(px(60.))
                    .top(px(2.))
                    .h(px(30.))
                    .w(px(120.))
                    .child(
                        tab_head(14.0, t.ground)
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(1.))
                            .left(px(12.))
                            .text_color(t.ink)
                            .hud_type(HudType::Section)
                            .child(if hot { tr::hot() } else { tr::progress() }),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(32.))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .child(
                        chamfer_panel(72.0, 220.0, 252.0, t.ground)
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .child(content),
            )
    }

    fn page_detail(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let live_hot = self.hot && self.flash_on;
        let header_line = if self.hot { t.danger } else { t.ink };
        let hot_cases: [(Phase, Option<u64>, &str); 6] = [
            (Phase::Active, Some(61), "활성, 61초"),
            (Phase::Active, Some(60), "활성, 60초"),
            (Phase::Running, Some(38), "실행 중, 38초"),
            (Phase::Retrying(2), Some(48), "재시도 대기, 48초"),
            (Phase::Pending, Some(10), "승인 대기"),
            (Phase::Paused(PauseReason::User), Some(10), "일시정지"),
        ];
        div()
            .child(section(tr::detail_hud(), "DETAIL · 레일 + 모따기 패널 + 탭 머리", &t))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(dim::S3))
                    .h(px(56.))
                    .px(px(dim::S4))
                    .mb(px(dim::S3))
                    .border_b_2()
                    .border_color(header_line)
                    .child(div().flex_1().hud_type(HudType::Brand).child("SEAL-TIMER"))
                    .child(note(
                        format!(
                            "헤더 선: {} (깜빡임 없이 한 번)",
                            if self.hot { "빨강" } else { "잉크" }
                        ),
                        &t,
                    ))
                    .child(
                        HudButton::new("hot-toggle", tr::hot_flash(), "HOT FLASH")
                            .small()
                            .go()
                            .on_click(cx.listener(|g, _, _, cx| g.toggle_hot(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(dim::S5))
                    .child(self.detail_mock(live_hot, if self.hot { 42 } else { 165 }))
                    .child(self.detail_mock(true, 38)),
            )
            .child(note(
                format!(
                    "왼쪽: 실제 전환(200ms 켜짐-꺼짐-켜짐 1회, 지금 {}). 오른쪽: hot 최종 상태. 동작 버튼은 hot에서도 주황(ink_base).",
                    if !self.hot {
                        tr::normal()
                    } else if self.flash_on {
                        tr::on()
                    } else {
                        tr::off()
                    }
                ),
                &t,
            ))
            .child(section(tr::hot_test(), "is_hot · 60초 이하, 재시도 대기 제외", &t))
            .child(
                div().flex().flex_wrap().gap(px(dim::S3)).children(hot_cases.map(|(p, s, l)| {
                    let hot = is_hot(p, s);
                    HudChip::new(
                        format!("{l} → {}", if hot { tr::hot() } else { tr::normal() }),
                        if hot { Mark::Fill(t.danger) } else { Mark::Hollow(t.ink_soft) },
                    )
                })),
            )
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let body = match self.page {
            0 => self.page_type(),
            1 => self.page_tokens(),
            2 => self.page_states(window, cx),
            3 => self.page_shapes(cx),
            _ => self.page_detail(cx),
        };
        let tabs = pages().into_iter().enumerate().map(|(i, (ko, en))| {
            HudTab::kind(id("page", i), ko, en)
                .on(self.page == i)
                .on_click(cx.listener(move |g, _, _, cx| {
                    g.page = i;
                    if i == 3 {
                        g.play_chevrons(cx);
                    } else {
                        g.chev_task = None;
                        cx.notify();
                    }
                }))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.ground)
            .text_color(t.ink)
            .hud_type(HudType::Body)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(dim::S3))
                    .h(px(80.))
                    .px(px(dim::S4))
                    .flex_none()
                    .border_b_2()
                    .border_color(t.ink)
                    .children(tabs)
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .child(div().hud_type(HudType::Brand).child("SEAL-TIMER"))
                            .child(
                                div()
                                    .text_color(t.ink_soft)
                                    .hud_type(HudType::EnMicro)
                                    .child("GALLERY · N10a · design D523E8C71B8772E3"),
                            ),
                    ),
            )
            .child(
                div()
                    .id(id("gallery-body", self.page))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(dim::S5))
                    .pb(px(dim::S6))
                    .child(body),
            )
    }
}
