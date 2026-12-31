// The first frame has optional tags. The second frame has a different layout.
use image::{ImageDecoder, ImageError, Limits, codecs::tiff::TiffDecoder};
use std::io::Cursor;
use tiff::{
    encoder::{TiffEncoder, colortype},
    tags::Tag,
};

fn fixture(n: u8) -> Vec<u8> {
    let mut dst = Cursor::new(Vec::new());
    {
        let mut writer = TiffEncoder::new(&mut dst).unwrap();
        let mut frame = writer.new_image::<colortype::RGB8>(2, 1).unwrap();
        if n & 1 != 0 {
            frame
                .encoder()
                .write_tag(Tag::IccProfile, &[n][..])
                .unwrap();
        }
        frame.write_data(&[n, 2, 3, 4, 5, 6]).unwrap();
        if n & 4 != 0 {
            writer
                .write_image::<colortype::Gray16>(1, 3, &[5, 8, 13])
                .unwrap();
        }
    }
    dst.into_inner()
}

fn main() {
    for n in 0..8 {
        let mut decoder = TiffDecoder::new(Cursor::new(fixture(n))).unwrap();
        let mut limits = Limits::no_limits();
        limits.max_alloc = Some(4096);
        decoder.set_limits(limits).unwrap();
        let layout = decoder.prepare_image().unwrap().layout;
        let second = decoder.prepare_image().unwrap().layout;
        assert_eq!(layout.width, second.width);
        let mut denied = Limits::no_limits();
        denied.max_image_width = Some(1);
        assert!(matches!(
            decoder.set_limits(denied),
            Err(ImageError::Limits(_))
        ));
        let icc = decoder.icc_profile().unwrap().unwrap_or_default();
        let more = match decoder.more_images() {
            image::io::SequenceControl::MaybeMore => "MaybeMore",
            image::io::SequenceControl::None => "None",
            _ => panic!("unexpected sequence control"),
        };
        println!(
            "{n} {} {} {:?} {more}|{icc:?}",
            layout.width,
            layout.height,
            layout.color,
        );
        decoder.read_image(&mut [0; 6]).unwrap();
        if n & 4 != 0 {
            let next = decoder.prepare_image().unwrap().layout;
            assert_eq!(
                (next.width, next.height, next.color),
                (1, 3, image::ColorType::L16)
            );
        } else {
            assert!(matches!(
                decoder.prepare_image(),
                Err(ImageError::Decoding(_))
            ));
        }
    }
}
