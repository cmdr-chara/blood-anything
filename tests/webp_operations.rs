// Native differential host for the generated image adapter. Only the external
// image-webp operations cross the ABI back into Rust.
use image::codecs::webp::{WebPDecoder, WebPEncoder};
use image::{ExtendedColorType, ImageEncoder, ImageError};
use image_webp::{ColorType, DecodingError, EncodingError};
use std::io::{self, Cursor, ErrorKind, Write};

#[link(name = "webpops", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn port_webp_encode(
        token: u64,
        data: *const u8,
        len: usize,
        width: u32,
        color: u8,
        meta: u8,
        direct: u8,
    ) -> u8;
    fn port_webp_open(token: u64) -> u8;
}

#[derive(Default, Debug, PartialEq)]
struct Writer {
    fail: bool,
    data: Vec<u8>,
    calls: Vec<usize>,
}
impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.calls.push(data.len());
        if self.fail && self.data.len() >= 5 {
            return Err(io::Error::new(ErrorKind::BrokenPipe, "pipe"));
        }
        let n = data.len().min(3);
        self.data.extend_from_slice(&data[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.calls.push(usize::MAX);
        Ok(())
    }
}

struct Sink {
    writer: Writer,
    consumed: bool,
}

#[unsafe(no_mangle)]
extern "C" fn probe_encode(
    token: u64,
    data: *const u8,
    n: usize,
    width: u32,
    height: u32,
    color: u8,
    icc: *const u8,
    i: usize,
    exif: *const u8,
    j: usize,
    xmp: *const u8,
    k: usize,
) -> u8 {
    let sink = unsafe { &mut *(token as *mut Sink) };
    assert!(!sink.consumed);
    sink.consumed = true;
    let color = match color {
        1 => ColorType::L8,
        2 => ColorType::La8,
        3 => ColorType::Rgb8,
        4 => ColorType::Rgba8,
        _ => unreachable!(),
    };
    let bytes = |data, len| {
        if len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(data, len) }
        }
    };
    let mut encoder = image_webp::WebPEncoder::new(&mut sink.writer);
    encoder.set_icc_profile(bytes(icc, i).to_vec());
    encoder.set_exif_metadata(bytes(exif, j).to_vec());
    encoder.set_xmp_metadata(bytes(xmp, k).to_vec());
    match encoder.encode(bytes(data, n), width, height, color) {
        Ok(()) => 0,
        Err(EncodingError::IoError(e)) if e.kind() == ErrorKind::BrokenPipe => 1,
        Err(EncodingError::InvalidDimensions) => 2,
        other => panic!("{other:?}"),
    }
}

type Reader = Cursor<Vec<u8>>;

#[derive(Default)]
struct Source {
    reader: Option<Reader>,
    decoder: Option<Box<image_webp::WebPDecoder<Reader>>>,
}
#[unsafe(no_mangle)]
extern "C" fn probe_open(token: u64) -> u64 {
    let source = unsafe { &mut *(token as *mut Source) };
    match image_webp::WebPDecoder::new(source.reader.take().unwrap()) {
        Ok(d) => {
            source.decoder = Some(Box::new(d));
            source.decoder.as_deref().unwrap() as *const _ as u64
        }
        Err(DecodingError::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => 1,
        Err(DecodingError::ChunkHeaderInvalid(c)) if c == *b"RIFF" => 2,
        Err(e) => panic!("{e:?}"),
    }
}
#[unsafe(no_mangle)]
extern "C" fn probe_dimensions(token: u64, which: u8) -> u32 {
    let decoder = unsafe { &*(token as *const image_webp::WebPDecoder<Reader>) };
    match which {
        0 => decoder.dimensions().0,
        1 => decoder.dimensions().1,
        _ => decoder.has_alpha() as u32,
    }
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    let defaults = image_webp::EncoderParams::default();
    assert!(
        defaults.use_predictor_transform && !defaults.use_lossy && defaults.lossy_quality == 95
    );
    let mut valid = Vec::new();
    for (color, width, fail) in [
        (1, 2, false),
        (2, 2, false),
        (3, 2, false),
        (4, 2, false),
        (5, 2, false),
        (4, 0, false),
        (3, 2, true),
    ] {
        let c = match color {
            1 => ExtendedColorType::L8,
            2 => ExtendedColorType::La8,
            3 => ExtendedColorType::Rgb8,
            4 => ExtendedColorType::Rgba8,
            _ => ExtendedColorType::L16,
        };
        let data = &[7, 45, 98, 2, 76, 182, 0, 199][..c.buffer_size(width, 1) as usize];
        for direct in [true, false] {
            for meta in [false, true] {
                let mut expected = Writer {
                    fail,
                    ..Writer::default()
                };
                let mut e = WebPEncoder::new_lossless(&mut expected);
                if meta {
                    e.set_icc_profile(vec![2, 9]).unwrap();
                    e.set_exif_metadata(vec![3, 5, 6]).unwrap();
                    e.set_xmp_metadata(vec![7]).unwrap();
                }
                let result = if direct {
                    e.encode(data, width, 1, c)
                } else {
                    e.write_image(data, width, 1, c)
                };
                let status = match result {
                    Ok(()) => 0,
                    Err(ImageError::IoError(e)) if e.kind() == ErrorKind::BrokenPipe => 1,
                    Err(ImageError::Encoding(_)) => 2,
                    Err(ImageError::Unsupported(_)) => 3,
                    other => panic!("{other:?}"),
                };
                let mut sink = Sink {
                    writer: Writer {
                        fail,
                        ..Writer::default()
                    },
                    consumed: false,
                };
                let got = unsafe {
                    port_webp_encode(
                        &mut sink as *mut _ as u64,
                        data.as_ptr(),
                        data.len(),
                        width,
                        color,
                        meta as u8,
                        direct as u8,
                    )
                };
                assert_eq!(
                    unsafe { blood_last_trap_code() },
                    0,
                    "{c:?} {width} {meta} {direct}"
                );
                assert_eq!(got, status);
                assert_eq!(sink.consumed, status != 3);
                assert_eq!(sink.writer, expected);
                if color == 4 && status == 0 {
                    valid = expected.data;
                }
            }
        }
    }
    for data in [valid, vec![], vec![0; 12]] {
        let reader = Cursor::new(data);
        let expected = match WebPDecoder::new(reader.clone()) {
            Ok(_) => 0,
            Err(ImageError::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => 1,
            Err(ImageError::Decoding(_)) => 2,
            Err(e) => panic!("{e:?}"),
        };
        let mut source = Source {
            reader: Some(reader),
            decoder: None,
        };
        let got = unsafe { port_webp_open(&mut source as *mut _ as u64) };
        assert_eq!(unsafe { blood_last_trap_code() }, 0);
        assert!(source.reader.is_none());
        assert_eq!(source.decoder.is_some(), expected == 0);
        assert_eq!(got, expected);
    }
    // Buffer length is validated before selecting the pixel format or writing.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    for (color, c) in [(4, ExtendedColorType::Rgba8), (5, ExtendedColorType::L16)] {
        let data = [1u8];
        let expected = std::panic::catch_unwind(|| {
            WebPEncoder::new_lossless(Vec::new()).encode(&data, 2, 1, c)
        });
        let mut sink = Sink {
            writer: Writer::default(),
            consumed: false,
        };
        unsafe {
            port_webp_encode(
                &mut sink as *mut _ as u64,
                data.as_ptr(),
                data.len(),
                2,
                color,
                0,
                1,
            );
            assert_eq!(blood_last_trap_code() != 0, expected.is_err());
        }
        assert!(expected.is_err() && !sink.consumed);
    }
    std::panic::set_hook(hook);
    unsafe { blood_thread_leave() };
}
