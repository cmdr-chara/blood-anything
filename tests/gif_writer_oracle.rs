use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, ExtendedColorType, Frame, ImageEncoder, ImageError, Rgba, RgbaImage};

fn frame(ms: u32) -> Frame {
    Frame::from_parts(
        RgbaImage::from_pixel(2, 1, Rgba([11, 22, 33, 255])),
        4,
        9,
        Delay::from_millis(ms),
    )
}

fn main() {
    let mut bytes = vec![];
    {
        let mut writer = GifEncoder::new_with_speed(&mut bytes, 7);
        writer.set_repeat(Repeat::Finite(3)).unwrap();
        writer.encode_frame(frame(123)).unwrap();
        writer.encode_frame(frame(700_000)).unwrap();
    }
    let mut reader = gif::DecodeOptions::new().read_info(&bytes[..]).unwrap();
    let gif::Repeat::Finite(repeat) = reader.repeat() else {
        unreachable!()
    };
    println!("{repeat}");
    while let Some(f) = reader.read_next_frame().unwrap() {
        println!(
            "{} {} {} {} {} {:?}",
            f.delay, f.width, f.height, f.left, f.top, f.dispose
        );
    }
    let mut colors = vec![];
    let mut writer = GifEncoder::new_with_speed(&mut colors, 7);
    writer.encode(&[11], 1, 1, ExtendedColorType::L8).unwrap();
    writer
        .encode(&[11, 255], 1, 1, ExtendedColorType::La8)
        .unwrap();
    writer
        .encode(&[11, 11, 11], 1, 1, ExtendedColorType::Rgb8)
        .unwrap();
    writer
        .write_image(&[11, 22, 33, 255], 1, 1, ExtendedColorType::Rgba8)
        .unwrap();
    let mut reader = gif::DecodeOptions::new().read_info(&colors[..]).unwrap();
    for _ in 0..4 {
        let f = reader.read_next_frame().unwrap().unwrap();
        assert_eq!(
            (f.width, f.height, f.delay, f.dispose),
            (1, 1, 0, gif::DisposalMethod::Background)
        );
    }
    assert!(reader.read_next_frame().unwrap().is_none());
    assert!(matches!(
        GifEncoder::new(Vec::new()).write_image(&[11, 11, 11], 1, 1, ExtendedColorType::Rgb16),
        Err(ImageError::Unsupported(_))
    ));

    let mut bad = GifEncoder::new(Vec::new());
    let too_large = Frame::new(RgbaImage::new(65536, 1));
    assert!(matches!(
        bad.encode_frame(too_large),
        Err(ImageError::Parameter(_))
    ));
    assert!(bad.encode_frame(frame(0)).is_ok());
}
