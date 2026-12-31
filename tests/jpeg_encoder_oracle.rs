use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};
use std::fmt::Write as _;

fn main() {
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
