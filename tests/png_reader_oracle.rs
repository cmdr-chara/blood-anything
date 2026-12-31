// Exercise the real adapter and PNG decoder on small, deterministic images.
use image::{codecs::png::PngDecoder, ImageDecoder, ImageError, Limits};
use std::io::Cursor;

fn fixture(n: u8) -> Vec<u8> {
    let mut data = Vec::new();
    let mut info = png::Info::with_size(2, 1);
    info.color_type = png::ColorType::Rgb;
    if n & 1 != 0 {
        info.source_gamma = Some(png::ScaledFloat::from_scaled(45_455 + n as u32));
        info.icc_profile = Some(vec![9, 8, n].into());
    }
    if n & 2 != 0 {
        info.exif_metadata = Some(vec![7, n, 5].into());
    }
    let mut encoder = png::Encoder::with_info(&mut data, info).unwrap();
    if n & 4 != 0 {
        encoder.set_animated(1, 0).unwrap();
    }
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&[n, 2, 3, 4, 5, 6])
        .unwrap();
    data
}

fn main() {
    for n in 0..8 {
        let data = fixture(n);
        // png 0.18.1 records gAMA in gama_chunk, independently of the
        // source_gamma field that image reads.
        let reader = png::Decoder::new(Cursor::new(&data)).read_info().unwrap();
        assert_eq!(
            reader.info().gama_chunk.map(|g| g.into_scaled()),
            (n & 1 != 0).then_some(45_455 + n as u32)
        );
        assert!(reader.info().source_gamma.is_none());
        let mut decoder = PngDecoder::new(Cursor::new(data));
        let gamma = decoder.gamma_value().unwrap().unwrap_or(-1.0);
        let animated = decoder.is_apng().unwrap();
        let icc = decoder.icc_profile().unwrap().unwrap_or_default();
        let exif = decoder.exif_metadata().unwrap().unwrap_or_default();
        let layout = decoder.prepare_image().unwrap().layout;
        let mut pixels = [0; 6];
        let attributes = decoder.read_image(&mut pixels).unwrap();
        assert_eq!(
            attributes.original_color_type,
            Some(image::ExtendedColorType::Rgb8)
        );
        println!(
            "{n} {gamma} {animated} {} {} {:?}|{icc:?}|{exif:?}|{pixels:?}",
            layout.width, layout.height, layout.color
        );
    }
    let mut limits = Limits::no_limits();
    limits.max_image_width = Some(1);
    let mut d = PngDecoder::with_limits(Cursor::new(fixture(1)), limits);
    assert!(matches!(d.gamma_value(), Err(ImageError::Limits(_))));
    assert!(matches!(d.is_apng(), Err(ImageError::Parameter(_))));
}
