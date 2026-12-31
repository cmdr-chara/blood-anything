use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};
use std::fmt::Write as _;

fn main() {
    check_writes();
    // SOF0 exposes the sampling threshold. DHT exposes all four default tables.
    // Parse the actual APP segments so the prefix, count and boundaries are
    // independent of the Blood implementation.
    for &(quality, icc, exif) in &[
        (None, 0, 0),
        (Some(1), 1, 23),
        (Some(89), 65519, 65527),
        (Some(90), 65520, 65528),
        (Some(100), 131039, 3),
        (Some(95), 65519 * 254 + 1, 1),
    ] {
        let mut bytes = vec![];
        let mut enc = match quality {
            None => JpegEncoder::new(&mut bytes),
            Some(q) => JpegEncoder::new_with_quality(&mut bytes, q),
        };
        let profile = (0..icc).map(|i| (i % 251) as u8).collect();
        let profile_ok = enc.set_icc_profile(profile).is_ok();
        let exif_ok = enc.set_exif_metadata(vec![23; exif]).is_ok();
        enc.write_image(&[3, 5, 7], 1, 1, ExtendedColorType::Rgb8)
            .unwrap();
        println!(
            "image {} {icc} {exif} {profile_ok} {exif_ok}",
            quality.unwrap_or(75)
        );
        assert_eq!(&bytes[..2], &[0xff, 0xd8]);
        let mut at = 2;
        loop {
            assert_eq!(bytes[at], 0xff);
            let marker = bytes[at + 1];
            if marker == 0xda {
                break;
            }
            let end = at + 2 + u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
            let data = &bytes[at + 4..end];
            match marker {
                0xc0 => println!("sampling {}", data[7]),
                0xc4 if quality.is_none() => {
                    let mut row = String::new();
                    for byte in data {
                        write!(row, " {byte}").unwrap();
                    }
                    println!("table{row}");
                }
                0xe1 | 0xe2 => {
                    let prefix = if marker == 0xe1 { 6 } else { 14 };
                    print!("segment {} {}", marker & 15, data.len());
                    for b in &data[..prefix] {
                        print!(" {b}");
                    }
                    println!();
                    if marker == 0xe1 {
                        assert!(data[prefix..].iter().all(|&b| b == 23));
                    } else {
                        let offset = usize::from(data[12] - 1) * 65519;
                        for (i, &b) in data[prefix..].iter().enumerate() {
                            assert_eq!(b, ((offset + i) % 251) as u8);
                        }
                    }
                }
                _ => {}
            }
            at = end;
        }
    }
}

fn check_writes() {
    use image::error::{ImageFormatHint, UnsupportedErrorKind};
    use image::{ExtendedColorType::*, ImageError, ImageFormat};
    use std::error::Error;
    use std::io::{self, Write};

    #[derive(Default)]
    struct Sink {
        fail: bool,
        wrote: bool,
    }

    impl Write for Sink {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.wrote = true;
            if self.fail {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    for (width, height, color, fail) in [
        (2, 3, L8, false),
        (3, 1, Rgb8, false),
        (1, 2, Rgb8, true),
        (1, 1, Rgba8, false),
        (0, 1, L8, false),
        (2, 0, Rgba8, false),
        (1, 65536, L8, false),
        (65536, 1, L8, false),
    ] {
        let data = vec![47; color.buffer_size(width, height) as usize];
        let mut sink = Sink { fail, wrote: false };
        let outcome = JpegEncoder::new(&mut sink).write_image(&data, width, height, color);
        let tag = match outcome {
            Ok(()) => "ok",
            Err(ImageError::Encoding(e)) => {
                assert!(matches!(
                    e.format_hint(),
                    ImageFormatHint::Exact(ImageFormat::Jpeg)
                ));
                let cause = e.source().unwrap();
                if sink.wrote {
                    assert!(fail);
                    "writer"
                } else {
                    assert!(cause.to_string().contains(&format!("{width} x {height}")));
                    "size"
                }
            }
            Err(ImageError::Unsupported(e)) => {
                assert!(matches!(
                    e.format_hint(),
                    ImageFormatHint::Exact(ImageFormat::Jpeg)
                ));
                assert!(matches!(e.kind(), UnsupportedErrorKind::Color(c) if c == color));
                "color"
            }
            Err(other) => panic!("{other}"),
        };
        println!(
            "write {width} {height} {color:?} {} {fail} {} {tag}",
            data.len(),
            sink.wrote
        );
    }
}
