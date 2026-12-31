use image::codecs::ico::IcoEncoder;
use image::codecs::png::{CompressionType as C, FilterType as F, PngEncoder};
use image::{ExtendedColorType as T, ImageEncoder, ImageError};
use std::io::{self, Cursor, Write};

struct Fail;
impl Write for Fail {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    }
    fn flush(&mut self) -> io::Result<()> {
        unreachable!()
    }
}

fn main() {
    for (n, (color, compression, filter)) in [
        (T::L8, C::Fast, F::Adaptive),
        (T::La8, C::Uncompressed, F::Sub),
        (T::Rgb8, C::Balanced, F::Up),
        (T::Rgba8, C::Best, F::Avg),
        (T::L16, C::Level(0), F::Paeth),
        (T::La16, C::Level(1), F::NoFilter),
        (T::Rgb16, C::Level(9), F::Adaptive),
        (T::Rgba16, C::Fast, F::Adaptive),
    ]
    .into_iter()
    .enumerate()
    {
        let input: Vec<u8> = (0..color.buffer_size(2, 1))
            .map(|k| (17 * k + 5) as u8)
            .collect();
        let mut bytes = vec![];
        let mut encoder = PngEncoder::new_with_quality(&mut bytes, compression, filter);
        if n == 3 {
            encoder.set_icc_profile(vec![1, 2, 3]).unwrap();
            encoder.set_exif_metadata(vec![4, 5]).unwrap();
            encoder.set_xmp_metadata("café".as_bytes().into()).unwrap();
        }
        encoder.write_image(&input, 2, 1, color).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(&bytes)).read_info().unwrap();
        let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut decoded).unwrap();
        if n == 3 {
            let info = reader.info();
            assert_eq!(info.icc_profile.as_deref(), Some(&[1, 2, 3][..]));
            assert_eq!(info.exif_metadata.as_deref(), Some(&[4, 5][..]));
            assert_eq!(info.utf8_text[0].keyword, "XML:com.adobe.xmp");
            assert_eq!(info.utf8_text[0].get_text().unwrap(), "café");
        }
        println!(
            "{color:?}|{compression:?}|{filter:?}|{input:?}|{:?}|{:?}|{decoded:?}",
            frame.color_type, frame.bit_depth
        );
        if n == 0 {
            let mut ico = vec![];
            IcoEncoder::new(&mut ico)
                .write_image(&input, 2, 1, color)
                .unwrap();
            assert_eq!(&ico[22..], bytes);
            println!("ico|{bytes:?}");
        }
    }
    assert!(
        matches!(PngEncoder::new(Fail).write_image(&[1, 2], 2, 1, T::L8),
                     Err(ImageError::IoError(e)) if e.kind() == io::ErrorKind::BrokenPipe)
    );
    assert!(matches!(
        PngEncoder::new(vec![]).write_image(&[], 0, 1, T::L8),
        Err(ImageError::Encoding(_))
    ));
    assert!(matches!(
        PngEncoder::new(vec![]).write_image(&[0; 8], 2, 1, T::L32F),
        Err(ImageError::Unsupported(_))
    ));
}
