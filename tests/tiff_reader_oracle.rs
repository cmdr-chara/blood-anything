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
        if n & 2 != 0 {
            frame
                .encoder()
                .write_tag(Tag::Unknown(700), &[20 + n][..])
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

// A small little-endian RGB image with one strip per plane. The standard
// TIFF writer emits chunks, so build the directory for planar data here.
fn planar_rgb() -> Vec<u8> {
    let mut dst = b"II*\0\x08\0\0\0".to_vec();
    let entries = [
        (256u16, 4u16, 1u32, 2u32), // width
        (257, 4, 1, 1),             // height
        (258, 3, 3, 134),           // bits per sample
        (259, 3, 1, 1),             // uncompressed
        (262, 3, 1, 2),             // RGB
        (273, 4, 3, 140),           // strip offsets
        (277, 3, 1, 3),             // samples per pixel
        (278, 4, 1, 1),             // rows per strip
        (279, 4, 3, 152),           // strip byte counts
        (284, 3, 1, 2),             // planar
    ];
    dst.extend((entries.len() as u16).to_le_bytes());
    for (tag, kind, n, value) in entries {
        dst.extend(tag.to_le_bytes());
        dst.extend(kind.to_le_bytes());
        dst.extend(n.to_le_bytes());
        dst.extend(value.to_le_bytes());
    }
    dst.extend(0u32.to_le_bytes());
    for bits in [8u16; 3] {
        dst.extend(bits.to_le_bytes());
    }
    for n in [164u32, 166, 168, 2, 2, 2] {
        dst.extend(n.to_le_bytes());
    }
    dst.extend([1, 4, 2, 5, 3, 6]);
    dst
}

fn main() {
    let mut decoder = TiffDecoder::new(Cursor::new(planar_rgb())).unwrap();
    let mut output = [0; 6];
    decoder.read_image(&mut output).unwrap();
    println!("{output:?}");
    println!("{:?}", [-32767i16, -1, 1234].map(i16::to_ne_bytes).concat());
    println!(
        "{:?}",
        [65535u16, 32768, 769].map(u16::to_ne_bytes).concat()
    );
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
        let xmp = decoder.xmp_metadata().unwrap().unwrap_or_default();
        let more = match decoder.more_images() {
            image::io::SequenceControl::MaybeMore => "MaybeMore",
            image::io::SequenceControl::None => "None",
            _ => panic!("unexpected sequence control"),
        };
        println!(
            "{n} {} {} {:?} {more}|{icc:?}|{xmp:?}",
            layout.width, layout.height, layout.color,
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
