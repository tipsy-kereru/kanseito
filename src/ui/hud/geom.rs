//! HUD 도형 좌표(순수 함수). 시안의 SVG·clip-path·repeating-linear-gradient를 GPUI PathBuilder 다각형으로 옮긴다
//! (Spec·GPUI: 다각형은 canvas + PathBuilder, 135° 사선은 평행사변형 띠, pattern_slash 금지).
//! 좌표는 요소 왼쪽 위 기준 px.

pub type P = (f32, f32);
pub type Poly = Vec<P>;

// ───── 7세그 ─────

/// 7세그 다각형과 전체 폭. 시안 `window.seg7`과 같은 비율: 폭 = 높이×0.62, 획 = max(2.5, 높이×0.10),
/// 획 틈 = 획×0.2, 글자 간격 = 높이×0.17. 숫자, `-`(g 획만), 공백, `:`(네모 2개), `.`(하단 네모 1개)를 그린다.
pub fn seg7(text: &str, h: f32) -> (Vec<Poly>, f32) {
    let w = h * 0.62;
    let t = (h * 0.10).max(2.5);
    let g = t * 0.2;
    let gap = h * 0.17;
    let hseg = |x0: f32, x1: f32, y: f32| -> Poly {
        vec![
            (x0, y),
            (x0 + t / 2.0, y - t / 2.0),
            (x1 - t / 2.0, y - t / 2.0),
            (x1, y),
            (x1 - t / 2.0, y + t / 2.0),
            (x0 + t / 2.0, y + t / 2.0),
        ]
    };
    let vseg = |x: f32, y0: f32, y1: f32| -> Poly {
        vec![
            (x, y0),
            (x + t / 2.0, y0 + t / 2.0),
            (x + t / 2.0, y1 - t / 2.0),
            (x, y1),
            (x - t / 2.0, y1 - t / 2.0),
            (x - t / 2.0, y0 + t / 2.0),
        ]
    };
    let seg = |s: char| -> Poly {
        let (l, r) = (t / 2.0 + g, w - t / 2.0 - g);
        match s {
            'a' => hseg(l, r, t / 2.0),
            'g' => hseg(l, r, h / 2.0),
            'd' => hseg(l, r, h - t / 2.0),
            'f' => vseg(t / 2.0, t / 2.0 + g, h / 2.0 - g),
            'e' => vseg(t / 2.0, h / 2.0 + g, h - t / 2.0 - g),
            'b' => vseg(w - t / 2.0, t / 2.0 + g, h / 2.0 - g),
            _ => vseg(w - t / 2.0, h / 2.0 + g, h - t / 2.0 - g), // 'c'
        }
    };
    let mut x = 0.0;
    let mut out = Vec::new();
    for ch in text.chars() {
        if ch == ':' {
            for y in [h * 0.28, h * 0.64] {
                out.push(vec![(x, y), (x + t, y), (x + t, y + t), (x, y + t)]);
            }
            x += t + gap;
            continue;
        }
        if ch == '.' {
            let y = h - t;
            out.push(vec![(x, y), (x + t, y), (x + t, h), (x, h)]);
            x += t + gap;
            continue;
        }
        let segs = match ch {
            '0' => "abcdef",
            '1' => "bc",
            '2' => "abged",
            '3' => "abgcd",
            '4' => "fgbc",
            '5' => "afgcd",
            '6' => "afgedc",
            '7' => "abc",
            '8' => "abcdefg",
            '9' => "abcdfg",
            '-' => "g",
            _ => "",
        };
        for s in segs.chars() {
            out.push(seg(s).into_iter().map(|(px, py)| (px + x, py)).collect());
        }
        x += w + gap;
    }
    (out, (x - gap).max(0.0))
}

// ───── 다각형 자르기 ─────

/// 반평면 `nx*x + ny*y >= c`로 볼록 다각형을 자른다(Sutherland–Hodgman 한 변).
pub fn clip_half(poly: &[P], nx: f32, ny: f32, c: f32) -> Poly {
    let inside = |p: P| nx * p.0 + ny * p.1 >= c;
    let mut out = Vec::new();
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (ia, ib) = (inside(a), inside(b));
        if ia {
            out.push(a);
        }
        if ia != ib {
            let da = nx * a.0 + ny * a.1 - c;
            let db = nx * b.0 + ny * b.1 - c;
            let k = da / (da - db);
            out.push((a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k));
        }
    }
    out
}

/// 다각형 넓이(신발끈 공식, 절댓값).
pub fn area(poly: &[P]) -> f32 {
    let mut s = 0.0;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        s += a.0 * b.1 - b.0 * a.1;
    }
    (s / 2.0).abs()
}

// ───── 135° 사선 ─────

/// `repeating-linear-gradient(135deg, 색 0 band, 투명 band period)`를 w×h 상자 안 띠 다각형으로.
/// 135°의 그라데이션 축 위치는 왼쪽 위 모서리에서 `(x + y)/√2`라서, k번째 띠는
/// `x + y ∈ [k·period·√2, (k·period + band)·√2)` 영역을 상자로 자른 것이다.
/// 경고 사선은 band 7 / period 14, 임박 띠는 band 12 / period 24.
pub fn hazard(w: f32, h: f32, band: f32, period: f32) -> Vec<Poly> {
    let mut out = Vec::new();
    if w <= 0.0 || h <= 0.0 || band <= 0.0 || period <= band {
        return out;
    }
    let r2 = std::f32::consts::SQRT_2;
    let rect = vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let mut k = 0.0;
    while k * period * r2 < w + h {
        let (lo, hi) = (k * period * r2, (k * period + band) * r2);
        let p = clip_half(&clip_half(&rect, 1.0, 1.0, lo), -1.0, -1.0, -hi);
        if p.len() >= 3 && area(&p) > 0.0 {
            out.push(p);
        }
        k += 1.0;
    }
    out
}

/// 45° 대칭 사선(좌우 반전 `/` 방향). 경보창·배너의 오른쪽 해저드 띠로 사용한다.
pub fn hazard_mirrored(w: f32, h: f32, band: f32, period: f32) -> Vec<Poly> {
    hazard(w, h, band, period)
        .into_iter()
        .map(|p| {
            let mut m: Poly = p.into_iter().map(|(x, y)| (w - x, y)).collect();
            m.reverse();
            m
        })
        .collect()
}

/// 좌상단 45° 단일 모따기 사각형(경보창 이중 테두리·놓침 트리아지 카드용).
pub fn chamfer_rect(w: f32, h: f32, cut: f32) -> Poly {
    let (w, h) = (w.max(0.0), h.max(0.0));
    let c = cut.clamp(0.0, w.min(h));
    vec![(c, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, c)]
}

/// `chamfer_rect`를 안쪽으로 `inset`만큼 들여쓴 다각형.
pub fn chamfer_rect_inset(w: f32, h: f32, cut: f32, inset: f32) -> Poly {
    let iw = (w - inset * 2.0).max(0.0);
    let ih = (h - inset * 2.0).max(0.0);
    chamfer_rect(iw, ih, cut)
        .into_iter()
        .map(|(x, y)| (x + inset, y + inset))
        .collect()
}

// ───── 쉐브론 ─────

/// 쉐브론 크기. 팝업 46×28(노치 8×4, 왼쪽 1), 완료 보드 92×56(노치 14×6, 왼쪽 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChevronSize {
    Popup,
    Board,
}

impl ChevronSize {
    pub const fn wh(self) -> (f32, f32) {
        match self {
            ChevronSize::Popup => (46.0, 28.0),
            ChevronSize::Board => (92.0, 56.0),
        }
    }

    /// (노치 폭, 높이, 왼쪽, 위쪽 위(up), 위쪽 위(down)).
    const fn notch(self) -> (f32, f32, f32, f32, f32) {
        match self {
            ChevronSize::Popup => (8.0, 4.0, 1.0, 15.0, 2.0),
            ChevronSize::Board => (14.0, 6.0, 2.0, 30.0, 4.0),
        }
    }
}

/// 판 다각형. up: `polygon(0 60%, 100% 0, 100% 40%, 0 100%)`, down: `polygon(0 0, 100% 60%, 100% 100%, 0 40%)`.
pub fn chevron_plate(size: ChevronSize, up: bool) -> Poly {
    let (w, h) = size.wh();
    if up {
        vec![(0.0, h * 0.6), (w, 0.0), (w, h * 0.4), (0.0, h)]
    } else {
        vec![(0.0, 0.0), (w, h * 0.6), (w, h), (0.0, h * 0.4)]
    }
}

/// 노치(앰버 작은 칸). 시안은 `skewY(∓20deg)`를 칸 가운데 기준으로 건다.
pub fn chevron_notch(size: ChevronSize, up: bool) -> Poly {
    let (nw, nh, left, top_up, top_dn) = size.notch();
    let top = if up { top_up } else { top_dn };
    let k = 20f32.to_radians().tan() * if up { -1.0 } else { 1.0 };
    let cx = left + nw / 2.0;
    let skew = |(x, y): P| (x, y + k * (x - cx));
    [
        (left, top),
        (left + nw, top),
        (left + nw, top + nh),
        (left, top + nh),
    ]
    .into_iter()
    .map(skew)
    .collect()
}

/// 빛 번짐 대용: 다각형을 무게중심 기준으로 `grow`px 키운다(Spec·GPUI: 1겹 확장 다각형, 불투명 .22).
pub fn grow(poly: &[P], grow: f32) -> Poly {
    let n = poly.len() as f32;
    let (cx, cy) = poly
        .iter()
        .fold((0.0, 0.0), |(x, y), p| (x + p.0 / n, y + p.1 / n));
    poly.iter()
        .map(|&(x, y)| {
            let (dx, dy) = (x - cx, y - cy);
            let d = (dx * dx + dy * dy).sqrt().max(f32::EPSILON);
            (x + dx / d * grow, y + dy / d * grow)
        })
        .collect()
}

// ───── 모따기 패널·탭 ─────

/// 상세 패널: `polygon(cut 0, 100% 0, 100% 100%, 0 100%, 0 y1, cut y0)`. 시안 값은 cut 72, y0 220, y1 252.
/// 극소 영역에서도 뒤집히지 않도록 경계를 클램프한다(N10a-R1-3).
pub fn chamfer_panel(w: f32, h: f32, cut: f32, y0: f32, y1: f32) -> Poly {
    let (w, h) = (w.max(0.0), h.max(0.0));
    let cut = cut.clamp(0.0, w);
    let y1 = y1.clamp(0.0, h);
    let y0 = y0.clamp(0.0, y1);
    vec![(cut, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, y1), (cut, y0)]
}

/// 탭 머리: `polygon(0 0, calc(100% - slant) 0, 100% 100%, 0 100%)`. 시안 slant 14.
pub fn tab_shape(w: f32, h: f32, slant: f32) -> Poly {
    let (w, h) = (w.max(0.0), h.max(0.0));
    let slant = slant.clamp(0.0, w);
    vec![(0.0, 0.0), (w - slant, 0.0), (w, h), (0.0, h)]
}

/// 재시도 여유 칸(UC-08, Spec·GPUI): 폭 `w`·높이 `h`를 `skewX(-34deg)`로 기울인 평행사변형과 전체 폭.
pub fn retry_stripe(w: f32, h: f32) -> (Poly, f32) {
    let (w, h) = (w.max(0.0), h.max(0.0));
    let dx = h * 34f32.to_radians().tan();
    (vec![(dx, 0.0), (dx + w, 0.0), (w, h), (0.0, h)], w + dx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn within(polys: &[Poly], w: f32, h: f32) -> bool {
        polys
            .iter()
            .flatten()
            .all(|&(x, y)| (-0.001..=w + 0.001).contains(&x) && (-0.001..=h + 0.001).contains(&y))
    }

    #[test]
    fn seg7_proportions_and_glyphs() {
        // 높이 68: 폭 42.16, 획 6.8, 간격 11.56.
        let (p, w) = seg7("8", 68.0);
        assert_eq!(p.len(), 7);
        assert!((w - 68.0 * 0.62).abs() < 1e-3);
        assert!(within(&p, w, 68.0));
        // 획 두께 10%: 가운데 가로 획의 위아래 폭.
        let g = &seg7("-", 68.0).0[0];
        let ys: Vec<f32> = g.iter().map(|p| p.1).collect();
        let thick = ys.iter().cloned().fold(f32::MIN, f32::max)
            - ys.iter().cloned().fold(f32::MAX, f32::min);
        assert!((thick - 6.8).abs() < 1e-3);
        assert_eq!(seg7("-", 20.0).0.len(), 1);
        assert_eq!(seg7("1", 20.0).0.len(), 2);
        assert_eq!(seg7(" ", 20.0).0.len(), 0);
        // "2:45": 숫자 3개(5+4+5 획) + 콜론 네모 2개, 폭 = 3·(w+gap) + (t+gap) - gap.
        let (p, w) = seg7("2:45", 68.0);
        assert_eq!(p.len(), 5 + 2 + 4 + 5);
        let expect = 3.0 * (68.0 * 0.62 + 68.0 * 0.17) + (6.8 + 68.0 * 0.17) - 68.0 * 0.17;
        assert!((w - expect).abs() < 1e-3);
        // 작은 높이에서 획 최소 2.5.
        let g = &seg7("-", 20.0).0[0];
        let ys: Vec<f32> = g.iter().map(|p| p.1).collect();
        let thick = ys.iter().cloned().fold(f32::MIN, f32::max)
            - ys.iter().cloned().fold(f32::MAX, f32::min);
        assert!((thick - 2.5).abs() < 1e-3);
        assert_eq!(seg7("", 20.0).1, 0.0);
        // #8 밀리초 소수점 `.`: 하단 네모 1개, 숫자 조합과 무관하게 고정폭.
        let (p_dot, w_dot) = seg7(".842", 24.0);
        assert_eq!(p_dot.len(), 1 + 7 + 4 + 5);
        assert!(within(&p_dot, w_dot, 24.0));
        let (_, w_111) = seg7(".111", 24.0);
        let (_, w_000) = seg7(".000", 24.0);
        assert!((w_dot - w_111).abs() < 1e-4);
        assert!((w_dot - w_000).abs() < 1e-4);
    }

    #[test]
    fn hazard_stripes_stay_inside_and_cover_half() {
        let (w, h) = (22.0, 64.0);
        let s = hazard(w, h, 7.0, 14.0);
        assert!(!s.is_empty());
        assert!(within(&s, w, h));
        let covered: f32 = s.iter().map(|p| area(p)).sum();
        // 띠가 주기의 절반이므로 넓이도 대략 절반(가장자리 오차 허용).
        let ratio = covered / (w * h);
        assert!((0.35..0.65).contains(&ratio), "{ratio}");
        // 띠는 135°: 각 띠의 모든 점에서 x + y가 한 구간 안.
        for p in &s {
            let v: Vec<f32> = p.iter().map(|q| q.0 + q.1).collect();
            let span = v.iter().cloned().fold(f32::MIN, f32::max)
                - v.iter().cloned().fold(f32::MAX, f32::min);
            assert!(span <= 7.0 * std::f32::consts::SQRT_2 + 1e-3);
        }
        assert!(hazard(0.0, 10.0, 7.0, 14.0).is_empty());
        assert!(hazard(10.0, 10.0, 7.0, 7.0).is_empty());
    }

    #[test]
    fn clip_half_and_area() {
        let sq = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        assert_eq!(area(&sq), 100.0);
        let half = clip_half(&sq, 1.0, 0.0, 5.0);
        assert!((area(&half) - 50.0).abs() < 1e-3);
        assert!(clip_half(&sq, 1.0, 0.0, 20.0).is_empty());
    }

    fn near(a: &[P], b: &[P]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(p, q)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3)
    }

    #[test]
    fn chevron_shapes_match_clip_paths() {
        assert!(near(
            &chevron_plate(ChevronSize::Popup, true),
            &[(0.0, 16.8), (46.0, 0.0), (46.0, 11.2), (0.0, 28.0)]
        ));
        assert!(near(
            &chevron_plate(ChevronSize::Board, false),
            &[(0.0, 0.0), (92.0, 33.6), (92.0, 56.0), (0.0, 22.4)]
        ));
        // 노치는 판 안쪽 왼쪽, 위쪽 쉐브론은 오른쪽이 올라간다(skewY -20°).
        let n = chevron_notch(ChevronSize::Popup, true);
        assert_eq!(n.len(), 4);
        assert!(n[1].1 < n[0].1);
        let d = chevron_notch(ChevronSize::Popup, false);
        assert!(d[1].1 > d[0].1);
        let (w, h) = ChevronSize::Popup.wh();
        assert!(within(&[n, d], w, h));
        let g = grow(&chevron_plate(ChevronSize::Popup, true), 2.0);
        assert!(area(&g) > area(&chevron_plate(ChevronSize::Popup, true)));
    }

    #[test]
    fn chamfer_and_tab() {
        let p = chamfer_panel(664.0, 600.0, 72.0, 220.0, 252.0);
        assert_eq!(p.len(), 6);
        assert_eq!(p[0], (72.0, 0.0));
        assert_eq!(p[5], (72.0, 220.0));
        assert!((area(&p) - (664.0 * 600.0 - (72.0 * 220.0 + 72.0 * 32.0 / 2.0))).abs() < 1e-1);
        assert_eq!(tab_shape(100.0, 30.0, 14.0)[1], (86.0, 0.0));
        // N10a-R1-3: 극소 경계에서도 영역 안에 클램프.
        let tiny = chamfer_panel(40.0, 100.0, 72.0, 220.0, 252.0);
        assert!(within(std::slice::from_ref(&tiny), 40.0, 100.0));
        assert_eq!(tiny[0], (40.0, 0.0));
        assert_eq!(tiny[4], (0.0, 100.0));
        assert_eq!(tiny[5], (40.0, 100.0));
        let tab_tiny = tab_shape(8.0, 30.0, 14.0);
        assert!(within(&[tab_tiny], 8.0, 30.0));
    }

    #[test]
    fn retry_stripe_skew_bounds_and_area() {
        let (p, total_w) = retry_stripe(6.0, 16.0);
        assert_eq!(p.len(), 4);
        assert!(within(std::slice::from_ref(&p), total_w, 16.0));
        assert!((area(&p) - 96.0).abs() < 1e-2);
        // 위쪽 꼭짓점이 아래쪽보다 오른쪽(skewX(-34deg)).
        assert!(p[0].0 > p[3].0);
    }

    #[test]
    fn mirrored_hazard_and_chamfer_rect_bounds() {
        let (w, h) = (100.0, 18.0);
        let left = hazard(w, h, 6.0, 12.0);
        let right = hazard_mirrored(w, h, 6.0, 12.0);
        assert_eq!(left.len(), right.len());
        assert!(within(&right, w, h));
        let la: f32 = left.iter().map(|p| area(p)).sum();
        let ra: f32 = right.iter().map(|p| area(p)).sum();
        assert!((la - ra).abs() < 1e-2);

        let outer = chamfer_rect_inset(356.0, 396.0, 14.0, 1.0);
        let inner = chamfer_rect_inset(356.0, 396.0, 9.0, 5.5);
        assert_eq!(outer.len(), 5);
        assert_eq!(inner.len(), 5);
        assert!(within(&[outer.clone(), inner.clone()], 356.0, 396.0));
        assert!(area(&outer) > area(&inner));
    }
}
