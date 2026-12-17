use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage};
use std::path::Path;

/// GUI가 읽는 상태 GIF 이름(`~/.kanseito/theme/<이름>.gif`, 결정 6).
pub const THEME_NAMES: [&str; 6] = ["idle", "running", "fired", "success", "failed", "pending"];

/// 색이 바뀌는 4프레임짜리 테스트 GIF(자체 생성, 외부 이미지 아님).
pub fn write_test_gif(path: &Path) -> image::ImageResult<()> {
    write_gif(
        path,
        &[[220, 60, 60], [60, 200, 90], [60, 110, 230], [240, 200, 50]],
    )
}

/// 테스트용 테마 6종. 상태마다 색이 달라 스크린샷에서 구분된다(자체 생성).
pub fn write_test_theme(dir: &Path) -> image::ImageResult<()> {
    let base: [[u8; 3]; 6] = [
        [128, 128, 128], // idle 회색
        [60, 110, 230],  // running 파랑
        [240, 200, 50],  // fired 노랑
        [60, 200, 90],   // success 초록
        [220, 60, 60],   // failed 빨강
        [170, 80, 200],  // pending 보라
    ];
    for (name, c) in THEME_NAMES.iter().zip(base) {
        let dim = c.map(|v| v / 2);
        write_gif(&dir.join(format!("{name}.gif")), &[c, dim, c, dim])?;
    }
    Ok(())
}

/// 프레임마다 위치가 달라지는 흰 사각형이 있는 160px GIF. 프레임 수 = `colors` 길이.
fn write_gif(path: &Path, colors: &[[u8; 3]]) -> image::ImageResult<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut enc = GifEncoder::new(std::fs::File::create(path)?);
    enc.set_repeat(Repeat::Infinite)?;
    for (i, c) in colors.iter().enumerate() {
        let img = RgbaImage::from_fn(160, 160, |x, y| {
            let on = (x / 40 == i as u32) && (y / 40 == i as u32);
            if on {
                image::Rgba([255, 255, 255, 255])
            } else {
                image::Rgba([c[0], c[1], c[2], 255])
            }
        });
        enc.encode_frame(Frame::from_parts(
            img,
            0,
            0,
            Delay::from_numer_denom_ms(500, 1),
        ))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::AnimationDecoder;
    use image::codecs::gif::GifDecoder;

    fn frames(p: &Path) -> usize {
        GifDecoder::new(std::io::BufReader::new(std::fs::File::open(p).unwrap()))
            .unwrap()
            .into_frames()
            .count()
    }

    #[test]
    fn gif_has_four_frames() {
        let p = std::env::temp_dir().join(format!("kanseito-n3-{}.gif", std::process::id()));
        write_test_gif(&p).unwrap();
        let n = frames(&p);
        std::fs::remove_file(&p).ok();
        assert_eq!(n, 4);
    }

    #[test]
    fn test_theme_writes_all_six() {
        let d = std::env::temp_dir().join(format!("kanseito-n5-theme-{}", std::process::id()));
        write_test_theme(&d).unwrap();
        for n in THEME_NAMES {
            assert_eq!(frames(&d.join(format!("{n}.gif"))), 4, "{n}");
        }
        std::fs::remove_dir_all(&d).ok();
    }
}
