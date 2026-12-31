use image::codecs::qoi::{QoiDecoder, QoiEncoder};
use image::error::{ImageFormatHint, UnsupportedErrorKind};
use image::{ExtendedColorType, ImageDecoder, ImageEncoder, ImageError, ImageFormat};
use std::error::Error;
use std::io::{self, Cursor, Write};

fn code(result: image::ImageResult<()>) -> &'static str {
    match result {
        Ok(()) => return "Ok",
        Err(ImageError::IoError(err)) => match err.kind() {
            io::ErrorKind::BrokenPipe => return "BrokenPipe",
            io::ErrorKind::InvalidData => return "InvalidData",
            _ => panic!("{err:?}"),
        },
        Err(ImageError::Unsupported(err)) => {
            assert_eq!(err.format_hint(), ImageFormatHint::Exact(ImageFormat::Qoi));
            assert_eq!(err.kind(), UnsupportedErrorKind::Color(ExtendedColorType::L8));
            return "Unsupported";
        }
        Err(ImageError::Decoding(err)) => {
            assert_eq!(err.format_hint(), ImageFormatHint::Exact(ImageFormat::Qoi));
            match err.source().unwrap().downcast_ref::<qoi::Error>().unwrap() {
                qoi::Error::InvalidMagic { magic: 0 } => "InvalidMagic",
                qoi::Error::InvalidPadding => "InvalidPadding",
                qoi::Error::OutputBufferTooSmall { size: 5, required: 6 } => "OutputBufferTooSmall",
                other => panic!("{other:?}"),
            }
        }
        Err(ImageError::Encoding(err)) => {
            assert_eq!(err.format_hint(), ImageFormatHint::Exact(ImageFormat::Qoi));
            assert!(matches!(
                err.source().unwrap().downcast_ref::<qoi::Error>(),
                Some(qoi::Error::InvalidImageDimensions { width: 0, height: 1 })
            ));
            return "InvalidImageDimensions";
        }
        other => panic!("{other:?}"),
    }
}

fn read(slot: usize, encoded: &[u8], size: usize) {
    // Capture the primitive's result separately from the adapter's public behavior.
    let mut primitive = Cursor::new(encoded);
    let mut raw = vec![99; size];
    let mut header_len = 0;
    let result = qoi::Decoder::from_stream(&mut primitive).and_then(|mut decoder| {
        header_len = decoder.reader().position();
        decoder.decode_to_buf(&mut raw)
    });
    let outcome = match result {
        Ok(n) => format!(".Ok({n})"),
        Err(qoi::Error::InvalidMagic { magic }) => format!(".Err(.InvalidMagic {{ magic: {magic} }})"),
        Err(qoi::Error::InvalidPadding) => ".Err(.InvalidPadding)".into(),
        Err(qoi::Error::OutputBufferTooSmall { size, required }) => {
            format!(".Err(.OutputBufferTooSmall {{ size: {size}, required: {required} }})")
        }
        other => panic!("{other:?}"),
    };
    let mut stream = Cursor::new(encoded);
    let mut dst = vec![99; size];
    let image = QoiDecoder::new(&mut stream).and_then(|mut decoder| {
        let attr = decoder.read_image(&mut dst)?;
        assert_eq!((attr.x, attr.y), (0, 0));
        assert!(attr.original_color_type.is_none() && attr.orientation.is_none() && attr.delay.is_none());
        Ok(())
    });
    assert_eq!(primitive.position(), stream.position());
    assert_eq!(raw, dst);
    println!("read|{slot}|{header_len}|{outcome}|{raw:?}|{}|{}|{dst:?}", stream.position(), code(image));
}

#[derive(Default)]
struct Writer {
    mode: u8,
    data: Vec<u8>,
    flushes: u8,
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.mode == 1 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.data.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.flushes += 1;
        if self.mode == 2 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

fn write(mode: u8, data: &[u8], width: u32, height: u32, color: ExtendedColorType) {
    let mut out = Writer { mode, ..Writer::default() };
    let result = QoiEncoder::new(&mut out).write_image(data, width, height, color);
    println!("write|{mode}|{width}|{height}|{color:?}|{data:?}|{}|{:?}|{}", code(result), out.data, out.flushes);
}

fn main() {
    let rgb = [11, 42, 18, 201, 111, 1];
    let rgba = [101, 2, 33, 99, 5, 6, 7, 8];
    let mut a = qoi::encode_to_vec(rgb, 2, 1).unwrap();
    let b = qoi::encode_to_vec(rgba, 1, 2).unwrap();
    println!("encode|{rgb:?}|{a:?}|{rgba:?}|{b:?}");
    read(0, &a, 6);
    read(1, &b, 8);
    read(2, &a, 5);
    *a.last_mut().unwrap() = 0;
    read(3, &a, 6);
    a[0..4].fill(0);
    read(4, &a, 6);
    for mode in 0..=2 {
        write(mode, &rgb, 2, 1, ExtendedColorType::Rgb8);
    }
    write(0, &rgba, 1, 2, ExtendedColorType::Rgba8);
    write(0, &[98], 1, 1, ExtendedColorType::L8);
    write(0, &[], 0, 1, ExtendedColorType::Rgb8);
}
