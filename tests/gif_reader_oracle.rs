// Exercise the dependency and the adapter independently on the same bytes.
use image::{codecs::gif::GifDecoder, error::ParameterErrorKind, ImageDecoder, ImageError, Limits};
use std::io::Cursor;

fn fixture(n: u8) -> Vec<u8> {
    let mut bytes = b"GIF89a".to_vec();
    bytes.extend([n + 2, 0, 7 - n, 0, 128, 0, 0, 0, 0, 0, 255, 255, 255]);
    if n & 1 != 0 {
        bytes.extend(b"\x21\xff\x0bICCRGBG1012");
        bytes.extend([3, n, 20, 33, 0]);
    }
    if n & 2 != 0 {
        bytes.extend(b"\x21\xff\x0bXMP DataXMP");
        bytes.extend([2, 99, n, 0]);
    }
    bytes.extend([44, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 68, 1, 0, 59]);
    bytes
}

fn main() {
    for n in 0..4 {
        let data = fixture(n);
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let reader = options.read_info(Cursor::new(&data)).unwrap();
        let mut decoder = GifDecoder::new(Cursor::new(&data)).unwrap();
        let layout = decoder.prepare_image().unwrap().layout;
        let icc = decoder.icc_profile().unwrap();
        let xmp = decoder.xmp_metadata().unwrap();
        assert_eq!(icc.as_deref(), reader.icc_profile());
        assert_eq!(xmp.as_deref(), reader.xmp_metadata());
        assert_eq!(layout.width, u32::from(reader.width()));
        assert_eq!(layout.height, u32::from(reader.height()));
        assert_eq!(layout.color, image::ColorType::Rgba8);
        let mut limits = Limits::no_limits();
        limits.max_image_width = Some(layout.width - 1);
        assert!(matches!(
            decoder.set_limits(limits),
            Err(ImageError::Limits(_))
        ));
        let mut limits = Limits::no_limits();
        limits.max_image_width = Some(layout.width);
        decoder.set_limits(limits).unwrap();
        println!(
            "{n} {} {}|{:?}|{:?}",
            layout.width,
            layout.height,
            icc.unwrap_or_default(),
            xmp.unwrap_or_default()
        );
    }
    let mut d = GifDecoder::new(Cursor::new(b"")).unwrap();
    assert!(matches!(d.prepare_image(), Err(ImageError::Decoding(_))));
    assert!(
        matches!(d.prepare_image(), Err(ImageError::Parameter(e)) if matches!(e.kind(), ParameterErrorKind::FailedAlready))
    );
}
