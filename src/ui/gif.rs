use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage};
use std::path::Path;

/// 색이 바뀌는 4프레임짜리 테스트 GIF(자체 생성, 외부 이미지 아님).
pub fn write_test_gif(path: &Path) -> image::ImageResult<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut enc = GifEncoder::new(std::fs::File::create(path)?);
    enc.set_repeat(Repeat::Infinite)?;
    let colors = [[220, 60, 60], [60, 200, 90], [60, 110, 230], [240, 200, 50]];
    for (i, c) in colors.iter().enumerate() {
        let img = RgbaImage::from_fn(160, 160, |x, y| {
            // 프레임마다 위치가 달라지는 흰 사각형으로 움직임도 확인한다.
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

    #[test]
    fn gif_has_four_frames() {
        let p = std::env::temp_dir().join(format!("seal-n3-{}.gif", std::process::id()));
        write_test_gif(&p).unwrap();
        let n = GifDecoder::new(std::io::BufReader::new(std::fs::File::open(&p).unwrap()))
            .unwrap()
            .into_frames()
            .count();
        std::fs::remove_file(&p).ok();
        assert_eq!(n, 4);
    }
}
