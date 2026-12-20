//! 프레임 → gpui `RenderImage` (BGRA).

use std::sync::Arc;

use gpui::RenderImage;
use image::{Frame, RgbaImage};

use super::h264::DecodedFrame;

/// 그릴 프레임 한 장과 크기.
#[derive(Clone)]
pub struct Shown {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

/// JPEG 한 장을 gpui가 쓰는 BGRA 이미지로 바꿔요.
pub fn from_jpeg(jpeg: &[u8]) -> Option<Shown> {
    let mut rgba = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .into_rgba8();
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let (width, height) = rgba.dimensions();
    Some(Shown {
        image: Arc::new(RenderImage::new([Frame::new(rgba)])),
        width,
        height,
    })
}

/// VideoToolbox가 푼 BGRA 프레임은 그대로 넣어요.
pub fn from_decoded(f: DecodedFrame) -> Option<Shown> {
    let (width, height) = (f.width as u32, f.height as u32);
    let buf = RgbaImage::from_raw(width, height, f.bgra)?;
    Some(Shown {
        image: Arc::new(RenderImage::new([Frame::new(buf)])),
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// JPEG를 풀면 크기가 맞고, 빨강이 BGRA 순서(파랑 자리 0)로 들어가요.
    #[test]
    fn live_jpeg_to_bgra() {
        let mut img = RgbaImage::new(30, 64);
        for p in img.pixels_mut() {
            p.0 = [250, 0, 0, 255];
        }
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .into_rgb8()
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let shown = from_jpeg(&jpeg).expect("풀기");
        assert_eq!((shown.width, shown.height), (30, 64));
        let bytes = shown.image.as_bytes(0).unwrap();
        assert!(bytes[0] < 30 && bytes[2] > 220, "BGRA: {:?}", &bytes[..4]);
        assert!(from_jpeg(b"not a jpeg").is_none());
    }
}
