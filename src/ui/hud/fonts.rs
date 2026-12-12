//! 번들 폰트 4종 등록과 글자 스타일 24종(`HudType`, Spec·글자 DS-7 + N13).
//!
//! 한글 2종은 KS X 1001 한글 2,350자 + ASCII + UI 기호 서브셋(사용자 결정), 영문 2종은 원본 글리프 전부.
//! 재현: `tools/fonts/build_fonts.py`, 출처·sha256: `assets/fonts/MANIFEST.txt`.
//! IBM Plex Sans KR 서브셋은 OFL §3(Reserved Font Name "Plex") 때문에 패밀리 이름이 [`SANS`]다.

use std::borrow::Cow;

use gpui::{App, FontFeatures, FontWeight, Styled, px};

/// 명조(제목·라벨). Noto Serif KR 700·900 서브셋.
pub const SERIF: &str = "Noto Serif KR";
/// 본문 고딕. IBM Plex Sans KR 400·500 서브셋(이름만 바꿈).
pub const SANS: &str = "Seal Sans KR";
/// 좁은 고딕(영문만, 예외: 브랜드). Archivo Narrow 400·500.
pub const NARROW: &str = "Archivo Narrow";
/// 고정폭(명령·경로·해시). JetBrains Mono 400·500, 합자 끔.
pub const MONO: &str = "JetBrains Mono";

/// `(파일 이름, 바이트)`. 이름은 갤러리 근거 표시용.
pub const FONT_FILES: [(&str, &[u8]); 8] = [
    (
        "NotoSerifKR-Bold.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSerifKR-Bold.subset.ttf"),
    ),
    (
        "NotoSerifKR-Black.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSerifKR-Black.subset.ttf"),
    ),
    (
        "SealSansKR-Regular.subset.ttf",
        include_bytes!("../../../assets/fonts/SealSansKR-Regular.subset.ttf"),
    ),
    (
        "SealSansKR-Medium.subset.ttf",
        include_bytes!("../../../assets/fonts/SealSansKR-Medium.subset.ttf"),
    ),
    (
        "ArchivoNarrow-Regular.ttf",
        include_bytes!("../../../assets/fonts/ArchivoNarrow-Regular.ttf"),
    ),
    (
        "ArchivoNarrow-Medium.ttf",
        include_bytes!("../../../assets/fonts/ArchivoNarrow-Medium.ttf"),
    ),
    (
        "JetBrainsMono-Regular.ttf",
        include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf"),
    ),
    (
        "JetBrainsMono-Medium.ttf",
        include_bytes!("../../../assets/fonts/JetBrainsMono-Medium.ttf"),
    ),
];

/// 앱 시작 시 한 번. 실패해도 앱은 뜬다(OS 폰트로 폴백) — 오류는 stderr.
pub fn register(cx: &App) {
    let fonts = FONT_FILES.iter().map(|(_, b)| Cow::Borrowed(*b)).collect();
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("번들 폰트 등록 실패: {e}");
    }
}

/// 글자 스타일 24종. 이름은 시안의 `--t-*`와 1:1.
/// N13 주: `Verdict`/`VerdictSm`/`Stamp`/`EnBold`는 오프라인 번들 유지 원칙에 따라
/// 번들된 `ArchivoNarrow-Medium.ttf`(500)을 사용한다(700 추가 시 잔여 리스크 참고).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudType {
    Hero,
    Title,
    Section,
    Slot,
    Sub,
    Label,
    Slab,
    Body,
    Ui,
    Caption,
    Note,
    Micro,
    Verdict,
    VerdictSm,
    Stamp,
    Brand,
    EnLg,
    En,
    EnBold,
    EnMed,
    EnMicro,
    Tick,
    Code,
    CodeSm,
}

/// `font` 단축값 그대로: 굵기, 크기/줄 높이(px), 패밀리.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeSpec {
    pub family: &'static str,
    pub weight: u16,
    pub size: f32,
    pub line: f32,
}

impl HudType {
    pub const ALL: [HudType; 24] = [
        HudType::Hero,
        HudType::Title,
        HudType::Section,
        HudType::Slot,
        HudType::Sub,
        HudType::Label,
        HudType::Slab,
        HudType::Body,
        HudType::Ui,
        HudType::Caption,
        HudType::Note,
        HudType::Micro,
        HudType::Verdict,
        HudType::VerdictSm,
        HudType::Stamp,
        HudType::Brand,
        HudType::EnLg,
        HudType::En,
        HudType::EnBold,
        HudType::EnMed,
        HudType::EnMicro,
        HudType::Tick,
        HudType::Code,
        HudType::CodeSm,
    ];

    pub const fn spec(self) -> TypeSpec {
        const fn t(family: &'static str, weight: u16, size: f32, line: f32) -> TypeSpec {
            TypeSpec {
                family,
                weight,
                size,
                line,
            }
        }
        match self {
            HudType::Hero => t(SERIF, 900, 44.0, 46.0),
            HudType::Title => t(SERIF, 900, 28.0, 32.0),
            HudType::Section => t(SERIF, 900, 22.0, 28.0),
            HudType::Slot => t(SERIF, 900, 22.0, 24.0),
            HudType::Sub => t(SERIF, 700, 17.0, 20.0),
            HudType::Label => t(SERIF, 700, 16.0, 20.0),
            HudType::Slab => t(SERIF, 700, 15.0, 17.0),
            HudType::Body => t(SANS, 500, 15.0, 21.0),
            HudType::Ui => t(SANS, 500, 14.0, 20.0),
            HudType::Caption => t(SANS, 500, 13.0, 18.0),
            HudType::Note => t(SANS, 400, 13.0, 18.0),
            HudType::Micro => t(SANS, 400, 12.0, 16.0),
            HudType::Verdict => t(NARROW, 500, 40.0, 44.0),
            HudType::VerdictSm => t(NARROW, 500, 18.0, 20.0),
            HudType::Stamp => t(NARROW, 500, 16.0, 20.0),
            HudType::Brand => t(NARROW, 500, 22.0, 24.0),
            HudType::EnLg => t(NARROW, 400, 18.0, 20.0),
            HudType::En => t(NARROW, 400, 16.0, 18.0),
            HudType::EnBold => t(NARROW, 500, 12.0, 18.0),
            HudType::EnMed => t(NARROW, 500, 12.0, 15.0),
            HudType::EnMicro => t(NARROW, 400, 12.0, 15.0),
            HudType::Tick => t(NARROW, 500, 15.0, 16.0),
            HudType::Code => t(MONO, 400, 14.0, 20.0),
            HudType::CodeSm => t(MONO, 400, 12.0, 16.0),
        }
    }

    /// 시안의 CSS 변수 이름.
    pub const fn css(self) -> &'static str {
        match self {
            HudType::Hero => "--t-hero",
            HudType::Title => "--t-title",
            HudType::Section => "--t-section",
            HudType::Slot => "--t-slot",
            HudType::Sub => "--t-sub",
            HudType::Label => "--t-label",
            HudType::Slab => "--t-slab",
            HudType::Body => "--t-body",
            HudType::Ui => "--t-ui",
            HudType::Caption => "--t-caption",
            HudType::Note => "--t-note",
            HudType::Micro => "--t-micro",
            HudType::Verdict => "--t-verdict",
            HudType::VerdictSm => "--t-verdict-sm",
            HudType::Stamp => "--t-stamp",
            HudType::Brand => "--t-brand",
            HudType::EnLg => "--t-en-lg",
            HudType::En => "--t-en",
            HudType::EnBold => "--t-en-bold",
            HudType::EnMed => "--t-en-med",
            HudType::EnMicro => "--t-en-micro",
            HudType::Tick => "--t-tick",
            HudType::Code => "--t-code",
            HudType::CodeSm => "--t-code-sm",
        }
    }
}

/// 요소에 글자 스타일을 입힌다. 고정폭은 합자(`calt`)를 끈다.
/// 한계: GPUI에 자간이 없어 `--t-en-micro`의 `letter-spacing: .03em`은 적용하지 않는다.
pub trait HudText: Styled + Sized {
    fn hud_type(self, t: HudType) -> Self {
        let s = t.spec();
        let e = self
            .font_family(s.family)
            .font_weight(FontWeight(f32::from(s.weight)))
            .text_size(px(s.size))
            .line_height(px(s.line));
        if s.family == MONO {
            e.font_features(FontFeatures::disable_ligatures())
        } else {
            e
        }
    }
}

impl<E: Styled> HudText for E {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_scale_has_24_styles_matching_spec_type() {
        assert_eq!(HudType::ALL.len(), 24);
        let s = |t: HudType| {
            let x = t.spec();
            (x.weight, x.size, x.line, x.family)
        };
        assert_eq!(s(HudType::Hero), (900, 44.0, 46.0, SERIF));
        assert_eq!(s(HudType::Title), (900, 28.0, 32.0, SERIF));
        assert_eq!(s(HudType::Section), (900, 22.0, 28.0, SERIF));
        assert_eq!(s(HudType::Slot), (900, 22.0, 24.0, SERIF));
        assert_eq!(s(HudType::Sub), (700, 17.0, 20.0, SERIF));
        assert_eq!(s(HudType::Label), (700, 16.0, 20.0, SERIF));
        assert_eq!(s(HudType::Slab), (700, 15.0, 17.0, SERIF));
        assert_eq!(s(HudType::Body), (500, 15.0, 21.0, SANS));
        assert_eq!(s(HudType::Ui), (500, 14.0, 20.0, SANS));
        assert_eq!(s(HudType::Caption), (500, 13.0, 18.0, SANS));
        assert_eq!(s(HudType::Note), (400, 13.0, 18.0, SANS));
        assert_eq!(s(HudType::Micro), (400, 12.0, 16.0, SANS));
        assert_eq!(s(HudType::Verdict), (500, 40.0, 44.0, NARROW));
        assert_eq!(s(HudType::VerdictSm), (500, 18.0, 20.0, NARROW));
        assert_eq!(s(HudType::Stamp), (500, 16.0, 20.0, NARROW));
        assert_eq!(s(HudType::Brand), (500, 22.0, 24.0, NARROW));
        assert_eq!(s(HudType::EnLg), (400, 18.0, 20.0, NARROW));
        assert_eq!(s(HudType::En), (400, 16.0, 18.0, NARROW));
        assert_eq!(s(HudType::EnBold), (500, 12.0, 18.0, NARROW));
        assert_eq!(s(HudType::EnMed), (500, 12.0, 15.0, NARROW));
        assert_eq!(s(HudType::EnMicro), (400, 12.0, 15.0, NARROW));
        assert_eq!(s(HudType::Tick), (500, 15.0, 16.0, NARROW));
        assert_eq!(s(HudType::Code), (400, 14.0, 20.0, MONO));
        assert_eq!(s(HudType::CodeSm), (400, 12.0, 16.0, MONO));
    }

    /// Spec·글자 규칙: 명조 900은 22px 이상, 명조 700은 15–21px, 한글 고딕 12–15px, 12px 미만 없음,
    /// 번들 굵기(명조 700·900, 고딕 400·500, 좁은 고딕 400·500, 고정폭 400)만 쓴다.
    #[test]
    fn type_scale_follows_spec_type_rules() {
        for t in HudType::ALL {
            let s = t.spec();
            assert!(s.size >= 12.0, "{t:?}");
            match (s.family, s.weight) {
                (SERIF, 900) => assert!(s.size >= 22.0, "{t:?}"),
                (SERIF, 700) => assert!((15.0..=21.0).contains(&s.size), "{t:?}"),
                (SANS, 400 | 500) => assert!((12.0..=15.0).contains(&s.size), "{t:?}"),
                (NARROW, 400 | 500) | (MONO, 400) => {}
                other => panic!("번들에 없는 굵기 {other:?} ({t:?})"),
            }
        }
    }

    #[test]
    fn bundled_fonts_are_present() {
        assert_eq!(FONT_FILES.len(), 8);
        for (name, bytes) in FONT_FILES {
            // TrueType 시그니처 0x00010000.
            assert_eq!(&bytes[..4], &[0, 1, 0, 0], "{name}");
        }
    }
}
