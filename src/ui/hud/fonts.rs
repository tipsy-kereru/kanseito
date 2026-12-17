//! 번들 폰트 8종 등록과 글자 스타일 24종(`HudType`, Spec·글자 DS-7 + N13).
//!
//! 한글 2종은 KS X 1001 한글 2,350자 + ASCII + UI 기호 서브셋(사용자 결정), 영문 2종은 원본 글리프 전부.
//! 재현: `tools/fonts/build_fonts.py`, 출처·sha256: `assets/fonts/MANIFEST.txt`.
//! IBM Plex Sans KR 서브셋은 OFL §3(Reserved Font Name "Plex") 때문에 패밀리 이름이 [`SANS`]다.

use crate::ui::hud::i18n as tr;
use gpui::FontFallbacks;
use kanseito::settings::UiLang;
use std::borrow::Cow;
use std::sync::LazyLock;

use gpui::{App, FontFeatures, FontWeight, Styled, px};

/// 명조(제목·라벨). Noto Serif KR 700·900 서브셋.
pub const SERIF: &str = "Noto Serif KR";
/// 본문 고딕. IBM Plex Sans KR 400·500 서브셋(이름만 바꿈).
pub const SANS: &str = "Kanseito Sans KR";
/// 좁은 고딕(영문만, 예외: 브랜드). Archivo Narrow 400·500.
pub const NARROW: &str = "Archivo Narrow";
/// 고정폭(명령·경로·해시). JetBrains Mono 400·500, 합자 끔.
pub const MONO: &str = "JetBrains Mono";

/// `(파일 이름, 바이트)`. 이름은 갤러리 근거 표시용.
pub const FONT_FILES: [(&str, &[u8]); 16] = [
    (
        "NotoSerifKR-Bold.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSerifKR-Bold.subset.ttf"),
    ),
    (
        "NotoSerifKR-Black.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSerifKR-Black.subset.ttf"),
    ),
    (
        "KanseitoSansKR-Regular.subset.ttf",
        include_bytes!("../../../assets/fonts/KanseitoSansKR-Regular.subset.ttf"),
    ),
    (
        "KanseitoSansKR-Medium.subset.ttf",
        include_bytes!("../../../assets/fonts/KanseitoSansKR-Medium.subset.ttf"),
    ),
    (
        "NotoSerifJP-Bold.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSerifJP-Bold.subset.ttf"),
    ),
    (
        "NotoSerifJP-Black.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSerifJP-Black.subset.ttf"),
    ),
    (
        "NotoSansJP-Regular.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSansJP-Regular.subset.ttf"),
    ),
    (
        "NotoSansJP-Medium.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSansJP-Medium.subset.ttf"),
    ),
    (
        "NotoSerifSC-Bold.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSerifSC-Bold.subset.ttf"),
    ),
    (
        "NotoSerifSC-Black.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSerifSC-Black.subset.ttf"),
    ),
    (
        "NotoSansSC-Regular.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSansSC-Regular.subset.ttf"),
    ),
    (
        "NotoSansSC-Medium.subset.ttf",
        include_bytes!("../../../assets/fonts/NotoSansSC-Medium.subset.ttf"),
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
        eprintln!("{}", tr::fonts_error(e));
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

const JP: &str = "Noto Serif JP";
const SC: &str = "Noto Serif SC";
const JP_SANS: &str = "Noto Sans JP";
const SC_SANS: &str = "Noto Sans SC";

fn stack(family: &str, language: UiLang) -> &'static [&'static str] {
    use UiLang::*;
    match (family, language) {
        (SERIF, Ko) => &[SERIF, JP, SC],
        (SERIF, Ja) => &[JP, SERIF, SC],
        (SERIF, Zh) => &[SC, SERIF, JP],
        (SERIF, En) => &[NARROW, SERIF, JP, SC],
        (SANS, Ko | En) => &[SANS, JP_SANS, SC_SANS],
        (SANS, Ja) => &[JP_SANS, SANS, SC_SANS],
        (SANS, Zh) => &[SC_SANS, SANS, JP_SANS],
        (MONO, Ko | En) => &[MONO, SANS, JP_SANS, SC_SANS],
        (MONO, Ja) => &[MONO, JP_SANS, SANS, SC_SANS],
        (MONO, Zh) => &[MONO, SC_SANS, SANS, JP_SANS],
        (_, Ko | En) => &[NARROW, SANS, JP_SANS, SC_SANS],
        (_, Ja) => &[NARROW, JP_SANS, SANS, SC_SANS],
        (_, Zh) => &[NARROW, SC_SANS, SANS, JP_SANS],
    }
}

pub fn sans(language: UiLang) -> &'static str {
    stack(SANS, language)[0]
}

// GPUI owns fallback names; share its Arc rather than rebuilding lists for every label.
fn fallbacks(family: &str, language: UiLang) -> FontFallbacks {
    static LISTS: LazyLock<[[FontFallbacks; 3]; 4]> = LazyLock::new(|| {
        tr::LANGUAGES.map(|(lang, _, _)| {
            [SERIF, SANS, MONO].map(|role| {
                FontFallbacks::from_fonts(
                    stack(role, lang)[1..]
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                )
            })
        })
    });
    LISTS[language as usize][match family {
        SERIF => 0,
        SANS => 1,
        _ => 2,
    }]
    .clone()
}

/// 요소에 글자 스타일을 입힌다. 고정폭은 합자(`calt`)를 끈다.
/// 한계: GPUI에 자간이 없어 `--t-en-micro`의 `letter-spacing: .03em`은 적용하지 않는다.
pub trait HudText: Styled + Sized {
    fn hud_type(self, t: HudType) -> Self {
        self.hud_type_lang(t, tr::lang())
    }
    fn hud_type_lang(mut self, t: HudType, lang: UiLang) -> Self {
        let s = t.spec();
        let family = stack(s.family, lang)[0];
        self.text_style().font_fallbacks = Some(fallbacks(s.family, lang));
        let e = self
            .font_family(family)
            .font_weight(FontWeight(if family == NARROW && s.family == SERIF {
                500.
            } else {
                f32::from(s.weight)
            }))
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

fn word(data: &[u8], pos: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        data.get(pos..)?.get(..2)?.try_into().ok()?,
    ))
}
fn long(data: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        data.get(pos..)?.get(..4)?.try_into().ok()?,
    ))
}
fn unicode_maps(font: &[u8]) -> Option<Vec<&[u8]>> {
    let mut maps = Vec::new();
    for i in 0..usize::from(word(font, 4)?) {
        let record = 12 + i * 16;
        if font.get(record..record + 4)? != b"cmap" {
            continue;
        }
        let cmap = font
            .get(long(font, record + 8)? as usize..)?
            .get(..long(font, record + 12)? as usize)?;
        for j in 0..usize::from(word(cmap, 2)?) {
            let offset = 4 + j * 8;
            if !matches!(
                (word(cmap, offset)?, word(cmap, offset + 2)?),
                (0, _) | (3, 1 | 10)
            ) {
                continue;
            }
            let sub = cmap.get(long(cmap, offset + 4)? as usize..)?;
            let len = match word(sub, 0)? {
                4 => usize::from(word(sub, 2)?),
                12 => long(sub, 4)? as usize,
                _ => continue,
            };
            maps.push(sub.get(..len)?);
        }
    }
    Some(maps)
}
fn glyph(sub: &[u8], ch: char) -> Option<u32> {
    match word(sub, 0)? {
        4 => {
            let code = u16::try_from(ch as u32).ok()?;
            let n = usize::from(word(sub, 6)? / 2);
            let ends = sub.get(14..14 + 2 * n)?.as_chunks::<2>().0;
            let i = ends.partition_point(|e| u16::from_be_bytes(*e) < code);
            if i == n {
                return None;
            }
            let end = 14 + 2 * i;
            let start = end + 2 * n + 2;
            let index = code.checked_sub(word(sub, start)?)?;
            let delta = word(sub, start + 2 * n)?;
            let offset = start + 4 * n;
            let range = usize::from(word(sub, offset)?);
            let id = if range == 0 {
                code
            } else {
                let raw = word(sub, offset + range + 2 * usize::from(index))?;
                if raw == 0 {
                    return None;
                }
                raw
            }
            .wrapping_add(delta);
            (id != 0).then_some(u32::from(id))
        }
        12 => {
            let count = usize::try_from(long(sub, 12)?).ok()?;
            let groups = sub.get(16..)?.get(..count.checked_mul(12)?)?;
            let code = ch as u32;
            let groups = groups.as_chunks::<12>().0;
            let i = groups.partition_point(|g| u32::from_be_bytes([g[4], g[5], g[6], g[7]]) < code);
            let group = groups.get(i)?;
            let id = long(group, 8)?.checked_add(code.checked_sub(long(group, 0)?)?)?;
            (id != 0).then_some(id)
        }
        _ => None,
    }
}

const FAMILIES: [&str; 8] = [SERIF, SANS, JP, JP_SANS, SC, SC_SANS, NARROW, MONO];

// DirectWrite resolves GPUI fallback names against the system collection, not add_fonts.
// Select explicit byte runs from our embedded cmaps without changing the original text.
fn overrides(
    text: &str,
    role: &str,
    lang: UiLang,
) -> Vec<(std::ops::Range<usize>, gpui::SharedString)> {
    static MAPS: LazyLock<[Vec<&[u8]>; 8]> = LazyLock::new(|| {
        std::array::from_fn(|i| unicode_maps(FONT_FILES[2 * i].1).unwrap_or_default())
    });
    let mut ranges: Vec<(std::ops::Range<usize>, gpui::SharedString)> = Vec::new();
    if text.is_ascii() {
        return ranges;
    }
    let families = stack(role, lang);
    for (start, c) in text.char_indices().filter(|(_, c)| !c.is_ascii()) {
        let Some(&family) = families.iter().find(|f| {
            let index = FAMILIES.iter().position(|name| name == *f).unwrap();
            MAPS[index].iter().any(|m| glyph(m, c).is_some())
        }) else {
            continue;
        };
        if family == families[0] {
            continue;
        }
        let end = start + c.len_utf8();
        if let Some((range, prev)) = ranges.last_mut()
            && range.end == start
            && prev.as_ref() == family
        {
            range.end = end;
        } else {
            ranges.push((start..end, family.into()));
        }
    }
    ranges
}

pub(crate) fn mixed(text: impl Into<gpui::SharedString>, ty: HudType) -> gpui::StyledText {
    mixed_highlighted(text.into(), ty, Vec::new())
}

pub(super) fn mixed_highlighted(
    text: gpui::SharedString,
    ty: HudType,
    mut highlights: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)>,
) -> gpui::StyledText {
    let ranges = overrides(&text, ty.spec().family, tr::lang());
    let styled = gpui::StyledText::new(text);
    if ranges.is_empty() {
        return if highlights.is_empty() {
            styled
        } else {
            styled.with_highlights(highlights)
        };
    }
    // GPUI only overrides whole runs; warning highlights cover disjoint ASCII escapes.
    let has_warnings = !highlights.is_empty();
    highlights.extend(
        ranges
            .iter()
            .map(|(r, _)| (r.clone(), gpui::HighlightStyle::default())),
    );
    if has_warnings {
        highlights.sort_unstable_by_key(|(r, _)| r.start);
    }
    styled
        .with_highlights(highlights)
        .with_font_family_overrides(ranges)
}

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
        assert_eq!(FONT_FILES.len(), 16);
        for (name, bytes) in FONT_FILES {
            // TrueType 시그니처 0x00010000.
            assert_eq!(&bytes[..4], &[0, 1, 0, 0], "{name}");
        }
    }

    #[test]
    fn mixed_titles_preserve_utf8_boundaries_and_regional_order() {
        let text = "정기点検";
        for lang in [UiLang::Ja, UiLang::Zh, UiLang::En] {
            let runs = overrides(text, SERIF, lang);
            assert_eq!(runs[0], (0..6, SERIF.into()));
            for (range, family) in &runs {
                assert!(text.get(range.clone()).is_some());
                assert_ne!(family.as_ref(), stack(SERIF, lang)[0]);
            }
            if lang == UiLang::Zh {
                assert_eq!(runs[1], (9..12, JP.into()));
            }
        }
        assert_eq!(
            overrides("echo 한글", MONO, UiLang::En),
            vec![(5..11, SANS.into())]
        );
    }

    #[test]
    fn localized_narrow_labels_use_bundled_cjk_runs() {
        use crate::ui::hud::logic::minibar_slot_tag;
        use kanseito::schedule::Schedule;

        for (lang, family) in [
            (UiLang::Ko, SANS),
            (UiLang::Ja, JP_SANS),
            (UiLang::Zh, SC_SANS),
        ] {
            tr::activate(lang);
            let tag = minibar_slot_tag("t1", &Schedule::Countdown { secs: 60 });
            for (text, ty) in [
                (tag.as_str(), HudType::EnMed),
                (tr::close(), HudType::EnMicro),
                (tr::newest(), HudType::EnMicro),
            ] {
                let runs = overrides(text, ty.spec().family, tr::lang());
                assert!(
                    runs.iter().any(|(range, font)| {
                        font.as_ref() == family
                            && text[range.clone()].chars().any(char::is_alphabetic)
                    }),
                    "{lang:?} {text}: {runs:?}"
                );
            }
        }
        tr::activate(UiLang::Ko);
    }

    #[test]
    fn catalog_is_covered_without_platform_fonts() {
        use std::collections::{HashMap, HashSet};
        let mut faces = HashMap::new();
        for ((file, data), family) in FONT_FILES
            .into_iter()
            .zip(FAMILIES.into_iter().flat_map(|f| [f, f]))
        {
            assert!(
                file.starts_with(&family.replace(' ', "")),
                "{file}: {family}"
            );
            let maps = unicode_maps(data).unwrap();
            assert!(!maps.is_empty());
            assert!(
                (32..=126).all(|c| maps.iter().any(|m| glyph(m, char::from(c)).is_some())),
                "{file}"
            );
            if family == JP || family == JP_SANS {
                assert!(maps.iter().any(|m| glyph(m, '𠮟').is_some()));
            }
            faces.entry(family).or_insert_with(Vec::new).push(maps);
        }
        assert!(unicode_maps(&FONT_FILES[0].1[..50]).is_none());
        assert_eq!(
            glyph(
                &[
                    0, 12, 0, 0, 0, 0, 0, 28, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 65, 0, 0, 0, 65, 0,
                    0, 0, 0
                ],
                'A'
            ),
            None
        );
        for (language, _, autonym) in tr::LANGUAGES {
            let fixed: HashSet<_> = tr::MESSAGES
                .iter()
                .map(|r| r[language as usize])
                .chain(tr::CAPTIONS.iter().copied())
                .flat_map(str::chars)
                .filter(|c| !c.is_control())
                .collect();
            for (weight, _) in faces[SERIF].iter().enumerate() {
                let has =
                    |family: &str, c| faces[family][weight].iter().any(|m| glyph(m, c).is_some());
                for c in autonym.chars() {
                    assert!(has(
                        if language == UiLang::En {
                            NARROW
                        } else {
                            sans(language)
                        },
                        c
                    ));
                }
                for role in [SERIF, SANS, NARROW, MONO] {
                    let stack = stack(role, language);
                    for c in fixed
                        .iter()
                        .copied()
                        .chain("한국어 日本語 中文 EN ▲▼ 周、".chars())
                    {
                        assert!(
                            stack.iter().any(|f| has(f, c)),
                            "{language:?} {stack:?} {weight} {c:?}"
                        );
                        if fixed.contains(&c)
                            && matches!(language, UiLang::Ja | UiLang::Zh)
                            && matches!(role, SERIF | SANS)
                            && ('\u{4e00}'..='\u{9fff}').contains(&c)
                        {
                            assert!(has(stack[0], c), "{} {weight}: {c}", stack[0]);
                        }
                    }
                }
            }
        }
    }
}
