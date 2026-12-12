//! HUD 토큰. 값은 디자인 기준 `design/screens/index.html` `:root`와 Spec·토큰 아트보드 그대로다
//! (r9 · N13, sha256 앞 16자 `25FC4D15B0C5AFA4`). 화면 코드는 리터럴 대신 이 값만 쓴다.

use gpui::{Hsla, rgb};

/// 색·선·면 토큰. `normal()` / `hot()` 두 벌을 상세·선택 행에 넘긴다(Spec·GPUI ".hot 변수 덮어쓰기").
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudTheme {
    // 색 (`--taste-*`, `--hud-board`, `--hud-ink-base`, 막대 3색)
    /// `--taste-ground` 바탕.
    pub ground: Hsla,
    /// `--taste-ink` 주 잉크. hot이면 빨강.
    pub ink: Hsla,
    /// `--taste-ink-soft` 보조 잉크(hot에서도 그대로).
    pub ink_soft: Hsla,
    /// `--taste-danger` 실패·위험·임박.
    pub danger: Hsla,
    /// `--taste-done` 완료·승인·주 동작·포커스.
    pub done: Hsla,
    /// `--taste-amber` 승인 대기·놓침·노치.
    pub amber: Hsla,
    /// `--hud-board` 쉐브론 보드.
    pub board: Hsla,
    /// `--hud-ink-base` hot 안에서도 주황으로 남는 잉크(동작 버튼).
    pub ink_base: Hsla,
    /// `--taste-meter-calm` 막대 초반 40%.
    pub meter_calm: Hsla,
    /// `--taste-meter-mid` 막대 중반 20%.
    pub meter_mid: Hsla,
    /// `--taste-meter-near` 막대 후반 20%.
    pub meter_near: Hsla,
    /// `--taste-rail` 5색. 위치는 [`RAIL_STOPS`]. GPUI는 2색 그라데이션 4개로 잇는다.
    pub rail: [Hsla; 5],
    // 선·면
    /// `--hud-line` 구분선.
    pub line: Hsla,
    /// `--hud-line-sub` 명령·이력 테두리.
    pub line_sub: Hsla,
    /// `--hud-press` 눌림 바탕.
    pub press: Hsla,
    /// `--hud-scrim` 모달 뒤 막.
    pub scrim: Hsla,
    /// `--hud-done-off` 재시도 꺼진 칸.
    pub done_off: Hsla,
    /// `--hud-done-glow` 완료 경계 빛.
    pub done_glow: Hsla,
}

/// 레일 5색의 위치(0–28 / 28–52 / 52–74 / 74–100%).
pub const RAIL_STOPS: [f32; 5] = [0.0, 0.28, 0.52, 0.74, 1.0];

/// 치수(px). `--hud-radius`, `--hud-bw`, `--hud-bw-thin`, `--hud-s1`–`--hud-s6`, N13 슬랩·판정어 치수.
pub mod dim {
    pub const RADIUS: f32 = 2.0;
    pub const RADIUS_SLAB: f32 = 3.0;
    pub const RADIUS_VERDICT: f32 = 6.0;
    pub const BW: f32 = 2.0;
    pub const BW_THIN: f32 = 1.0;
    pub const BW_VERDICT: f32 = 3.0;
    pub const S1: f32 = 4.0;
    pub const S2: f32 = 8.0;
    pub const S3: f32 = 12.0;
    pub const S4: f32 = 16.0;
    pub const S5: f32 = 20.0;
    pub const S6: f32 = 24.0;
}

/// 불투명도. `--hud-o-*`.
pub mod opacity {
    /// 막대 꺼짐.
    pub const OFF: f32 = 0.16;
    /// 500ms 점멸 꺼진 박자.
    pub const BLINK: f32 = 0.2;
    /// 쉐브론 어두운 판.
    pub const DIM: f32 = 0.28;
    /// 비활성 부품.
    pub const DISABLED: f32 = 0.45;
    /// 놓침 판.
    pub const MISS: f32 = 0.5;
    /// 목록·완료 보드 연속 수직 척추선.
    pub const SPINE: f32 = 0.55;
    /// 배선.
    pub const WIRE: f32 = 0.75;
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn ca(hex: u32, a: f32) -> Hsla {
    Hsla { a, ..c(hex) }
}

impl HudTheme {
    pub fn normal() -> Self {
        HudTheme {
            ground: c(0x080705),
            ink: c(0xe8652a),
            ink_soft: c(0xc95c38),
            danger: c(0xeb3e44),
            done: c(0x58fd9b),
            amber: c(0xf6bb2c),
            board: c(0x000000),
            ink_base: c(0xe8652a),
            meter_calm: c(0x3c6e62),
            meter_mid: c(0x2b2f86),
            meter_near: c(0x4a1a5e),
            rail: [
                c(0xe8401e),
                c(0xd59729),
                c(0x6c893b),
                c(0x28734b),
                c(0x454e5e),
            ],
            line: ca(0xe8652a, 0.22),
            line_sub: ca(0xc95c38, 0.8),
            press: ca(0xe8652a, 0.08),
            scrim: ca(0x080705, 0.72),
            done_off: ca(0x58fd9b, 0.12),
            done_glow: ca(0x58fd9b, 0.5),
        }
    }

    /// 1분 이하(UC-15). ink만 `#eb3e44`. ink_soft·ink_base(동작 버튼)는 그대로.
    pub fn hot() -> Self {
        let n = Self::normal();
        HudTheme { ink: n.danger, ..n }
    }

    pub fn pick(hot: bool) -> Self {
        if hot { Self::hot() } else { Self::normal() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(h: Hsla) -> (u32, f32) {
        let r = h.to_rgb();
        let v = |x: f32| (x * 255.0).round() as u32;
        ((v(r.r) << 16) | (v(r.g) << 8) | v(r.b), r.a)
    }

    #[test]
    fn tokens_match_spec_tokens_artboard() {
        let t = HudTheme::normal();
        assert_eq!(hex(t.ground).0, 0x080705);
        assert_eq!(hex(t.ink).0, 0xe8652a);
        assert_eq!(hex(t.ink_soft).0, 0xc95c38);
        assert_eq!(hex(t.danger).0, 0xeb3e44);
        assert_eq!(hex(t.done).0, 0x58fd9b);
        assert_eq!(hex(t.amber).0, 0xf6bb2c);
        assert_eq!(hex(t.board).0, 0x000000);
        assert_eq!(hex(t.ink_base).0, 0xe8652a);
        assert_eq!(hex(t.meter_calm).0, 0x3c6e62);
        assert_eq!(hex(t.meter_mid).0, 0x2b2f86);
        assert_eq!(hex(t.meter_near).0, 0x4a1a5e);
        assert_eq!(
            t.rail.map(|r| hex(r).0),
            [0xe8401e, 0xd59729, 0x6c893b, 0x28734b, 0x454e5e]
        );
        assert_eq!(hex(t.line), (0xe8652a, 0.22));
        assert_eq!(hex(t.line_sub), (0xc95c38, 0.8));
        assert_eq!(hex(t.press), (0xe8652a, 0.08));
        assert_eq!(hex(t.scrim), (0x080705, 0.72));
        assert_eq!(hex(t.done_off), (0x58fd9b, 0.12));
        assert_eq!(hex(t.done_glow), (0x58fd9b, 0.5));
        assert_eq!(RAIL_STOPS, [0.0, 0.28, 0.52, 0.74, 1.0]);
        assert_eq!(
            [dim::S1, dim::S2, dim::S3, dim::S4, dim::S5, dim::S6],
            [4.0, 8.0, 12.0, 16.0, 20.0, 24.0]
        );
        assert_eq!(
            (
                dim::RADIUS,
                dim::RADIUS_SLAB,
                dim::RADIUS_VERDICT,
                dim::BW,
                dim::BW_THIN,
                dim::BW_VERDICT
            ),
            (2.0, 3.0, 6.0, 2.0, 1.0, 3.0)
        );
        assert_eq!(
            [
                opacity::OFF,
                opacity::BLINK,
                opacity::DIM,
                opacity::DISABLED,
                opacity::MISS,
                opacity::SPINE,
                opacity::WIRE,
            ],
            [0.16, 0.2, 0.28, 0.45, 0.5, 0.55, 0.75]
        );
    }

    #[test]
    fn hot_changes_only_ink() {
        let (n, h) = (HudTheme::normal(), HudTheme::hot());
        assert_eq!(hex(h.ink).0, 0xeb3e44);
        assert_eq!(h.ink_soft, n.ink_soft);
        assert_eq!(h.ink_base, n.ink_base);
        assert_eq!(HudTheme { ink: n.ink, ..h }, n);
        assert_eq!(HudTheme::pick(true), h);
        assert_eq!(HudTheme::pick(false), n);
    }
}
