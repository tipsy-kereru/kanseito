//! 색 토큰과 도형(7세그·사선). 앱 HUD `theme`·`geom`과 같은 값이며 바이너리가 달라 옮겨 둔다.

use gpui::{Canvas, Hsla, PathBuilder, Pixels, Point, Styled, canvas, point, px, rgb};

type P = (f32, f32);
type Poly = Vec<P>;

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn ca(hex: u32, a: f32) -> Hsla {
    Hsla { a, ..c(hex) }
}

/// 앱 `HudTheme::normal()` 값.
#[derive(Clone, Copy)]
pub struct Theme {
    pub ground: Hsla,
    pub ink: Hsla,
    pub soft: Hsla,
    pub danger: Hsla,
    pub done: Hsla,
    pub amber: Hsla,
    pub board: Hsla,
    pub line: Hsla,
    pub press: Hsla,
    pub scrim: Hsla,
    pub off: Hsla,
}

pub fn theme() -> Theme {
    Theme {
        ground: c(0x0b0909),
        ink: c(0xff722a),
        soft: c(0xf18a57),
        danger: c(0xff4950),
        done: c(0x58fd9b),
        amber: c(0xf6bb2c),
        board: c(0x000000),
        line: ca(0xff722a, 0.22),
        press: ca(0xff722a, 0.08),
        scrim: ca(0x0b0909, 0.72),
        off: ca(0xff722a, 0.16),
    }
}

pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S6: f32 = 24.0;
pub const RADIUS: f32 = 2.0;
pub const DISABLED: f32 = 0.45;

/// 7세그 다각형과 전체 폭(앱 `geom::seg7`과 같은 비율).
fn seg7_polys(text: &str, h: f32) -> (Vec<Poly>, f32) {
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
            _ => vseg(w - t / 2.0, h / 2.0 + g, h - t / 2.0 - g),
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

fn clip_half(poly: &[P], nx: f32, ny: f32, c: f32) -> Poly {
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

/// 135° 사선 띠(앱 `geom::hazard`).
fn hazard_polys(w: f32, h: f32, band: f32, period: f32) -> Vec<Poly> {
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
        if p.len() >= 3 {
            out.push(p);
        }
        k += 1.0;
    }
    out
}

fn paint(window: &mut gpui::Window, origin: Point<Pixels>, polys: &[Poly], color: Hsla) {
    let mut b = PathBuilder::fill();
    let mut any = false;
    for p in polys.iter().filter(|p| p.len() >= 3) {
        b.move_to(origin + point(px(p[0].0), px(p[0].1)));
        for q in &p[1..] {
            b.line_to(origin + point(px(q.0), px(q.1)));
        }
        b.close();
        any = true;
    }
    if any && let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

/// 7세그 숫자. 폭은 글자 수에 맞춘다.
pub fn seg7(text: &str, h: f32, color: Hsla) -> Canvas<()> {
    let (polys, w) = seg7_polys(text, h);
    canvas(
        |_, _, _| (),
        move |b, _, window, _| paint(window, b.origin, &polys, color),
    )
    .w(px(w))
    .h(px(h))
    .flex_none()
}

/// 경고 사선. 크기는 부모가 정한다.
pub fn hazard(band: f32, period: f32, color: Hsla) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let polys = hazard_polys(b.size.width.as_f32(), b.size.height.as_f32(), band, period);
            paint(window, b.origin, &polys, color);
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seg7_width_is_fixed_per_glyph() {
        let (a, wa) = seg7_polys("18:00", 60.0);
        let (_, wb) = seg7_polys("11:11", 60.0);
        assert_eq!(wa, wb);
        // 1·8·0·0 획 2+7+6+6, 콜론 2.
        assert_eq!(a.len(), 23);
        assert_eq!(seg7_polys("", 60.0).1, 0.0);
    }

    #[test]
    fn hazard_stays_inside_box() {
        let polys = hazard_polys(40.0, 16.0, 4.0, 8.0);
        assert!(!polys.is_empty());
        assert!(
            polys
                .iter()
                .flatten()
                .all(|&(x, y)| (-0.01..=40.01).contains(&x) && (-0.01..=16.01).contains(&y))
        );
        assert!(hazard_polys(0.0, 10.0, 4.0, 8.0).is_empty());
        assert!(hazard_polys(10.0, 10.0, 8.0, 8.0).is_empty());
    }
}
