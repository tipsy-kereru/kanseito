//! 관제창 글자 스타일. 글꼴은 앱 HUD가 한 번 등록한 것을 같이 쓴다(`hud::fonts::register`, 파일·패밀리 이름 동일, `assets/fonts/MANIFEST.txt`).

use super::i18n::{self as tr, Lang};
use crate::ui::hud::fonts::FONT_FILES;
use gpui::{
    FontFallbacks, FontFeatures, FontWeight, HighlightStyle, SharedString, Styled, StyledText, px,
};
use std::sync::LazyLock;

const SERIF: &str = "Noto Serif KR";
const SANS: &str = "Kanseito Sans KR";
const NARROW: &str = "Archivo Narrow";
pub const MONO: &str = "JetBrains Mono";
const JP: &str = "Noto Serif JP";
const SC: &str = "Noto Serif SC";
const JP_SANS: &str = "Noto Sans JP";
const SC_SANS: &str = "Noto Sans SC";

/// 앱 `HudType` 중 관제창이 쓰는 것.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Title,
    Section,
    Sub,
    Label,
    Body,
    Ui,
    Caption,
    Micro,
    Brand,
    EnMicro,
    Code,
    CodeSm,
}

impl Ty {
    const fn spec(self) -> (&'static str, u16, f32, f32) {
        match self {
            Ty::Title => (SERIF, 900, 28.0, 32.0),
            Ty::Section => (SERIF, 900, 22.0, 28.0),
            Ty::Sub => (SERIF, 700, 17.0, 20.0),
            Ty::Label => (SERIF, 700, 16.0, 20.0),
            Ty::Body => (SANS, 500, 15.0, 21.0),
            Ty::Ui => (SANS, 500, 14.0, 20.0),
            Ty::Caption => (SANS, 500, 13.0, 18.0),
            Ty::Micro => (SANS, 400, 12.0, 16.0),
            Ty::Brand => (NARROW, 500, 22.0, 24.0),
            Ty::EnMicro => (NARROW, 400, 12.0, 15.0),
            Ty::Code => (MONO, 400, 14.0, 20.0),
            Ty::CodeSm => (MONO, 400, 12.0, 16.0),
        }
    }
}

fn stack(family: &str, lang: Lang) -> &'static [&'static str] {
    use Lang::*;
    match (family, lang) {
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

fn fallbacks(family: &str, lang: Lang) -> FontFallbacks {
    static LISTS: LazyLock<[[FontFallbacks; 4]; 4]> = LazyLock::new(|| {
        tr::LANGS.map(|(lang, _)| {
            [SERIF, SANS, MONO, NARROW].map(|role| {
                FontFallbacks::from_fonts(
                    stack(role, lang)[1..]
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                )
            })
        })
    });
    let role = match family {
        SERIF => 0,
        SANS => 1,
        MONO => 2,
        _ => 3,
    };
    LISTS[lang as usize][role].clone()
}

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

// DirectWrite는 GPUI 대체 글꼴 이름을 add_fonts가 아닌 시스템 모음에서 찾는다.
// 그래서 번들 cmap으로 글자 구간마다 글꼴을 직접 고른다(앱 HUD `fonts::mixed`와 같음).
fn overrides(text: &str, role: &str, lang: Lang) -> Vec<(std::ops::Range<usize>, SharedString)> {
    static MAPS: LazyLock<[Vec<&[u8]>; 8]> = LazyLock::new(|| {
        std::array::from_fn(|i| unicode_maps(FONT_FILES[2 * i].1).unwrap_or_default())
    });
    let mut ranges: Vec<(std::ops::Range<usize>, SharedString)> = Vec::new();
    if text.is_ascii() {
        return ranges;
    }
    let families = stack(role, lang);
    for (start, c) in text.char_indices().filter(|(_, c)| !c.is_ascii()) {
        let Some(&family) = families.iter().find(|f| {
            FAMILIES
                .iter()
                .position(|name| name == *f)
                .is_some_and(|i| MAPS[i].iter().any(|m| glyph(m, c).is_some()))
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

/// 글자마다 번들 글꼴 중 실제로 그릴 수 있는 것을 고른 글.
pub fn mixed(text: SharedString, t: Ty) -> StyledText {
    let ranges = overrides(&text, t.spec().0, tr::lang());
    let styled = StyledText::new(text);
    if ranges.is_empty() {
        return styled;
    }
    let plain: Vec<_> = ranges
        .iter()
        .map(|(r, _)| (r.clone(), HighlightStyle::default()))
        .collect();
    styled
        .with_highlights(plain)
        .with_font_family_overrides(ranges)
}

/// 글자 스타일. 고정폭은 합자를 끈다.
pub trait HudText: Styled + Sized {
    fn ty(mut self, t: Ty) -> Self {
        let (role, weight, size, line) = t.spec();
        let lang = tr::lang();
        let family = stack(role, lang)[0];
        self.text_style().font_fallbacks = Some(fallbacks(role, lang));
        let weight = if family == NARROW && role == SERIF {
            500
        } else {
            weight
        };
        let e = self
            .font_family(family)
            .font_weight(FontWeight(f32::from(weight)))
            .text_size(px(size))
            .line_height(px(line));
        if role == MONO {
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
    fn every_language_starts_with_a_bundled_family() {
        let bundled = [SERIF, SANS, NARROW, MONO, JP, SC, JP_SANS, SC_SANS];
        for (lang, _) in tr::LANGS {
            for role in [SERIF, SANS, MONO, NARROW] {
                assert!(stack(role, lang).iter().all(|f| bundled.contains(f)));
            }
        }
    }

    #[test]
    fn mixed_runs_pick_a_bundled_font_that_has_the_glyph() {
        // 영어 화면의 명조는 Archivo Narrow가 먼저라 한글은 Noto Serif KR로 바꿔야 한다.
        let r = overrides("B의 노트북", SERIF, Lang::En);
        assert_eq!(
            r,
            vec![
                (1..4, SharedString::from(SERIF)),
                (5..14, SharedString::from(SERIF))
            ]
        );
        // 일본어 화면의 한글은 KR, 한국어 화면의 가나는 JP.
        assert_eq!(overrides("창문", SERIF, Lang::Ja)[0].1.as_ref(), SERIF);
        assert_eq!(overrides("ひらがな", SANS, Lang::Ko)[0].1.as_ref(), JP_SANS);
        assert!(overrides("ASCII only", SERIF, Lang::En).is_empty());
        assert!(overrides("밥먹어", SERIF, Lang::Ko).is_empty());
    }
}
