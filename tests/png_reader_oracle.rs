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
    probe_text();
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
        let mut sequence = PngDecoder::new(Cursor::new(&data)).apng().unwrap();
        let animation_layout = sequence.prepare_image().unwrap().layout;
        drop(sequence);
        let mut decoder = PngDecoder::new(Cursor::new(data));
        let gamma = decoder.gamma_value().unwrap().unwrap_or(-1.0);
        let animated = decoder.is_apng().unwrap();
        let icc = decoder.icc_profile().unwrap().unwrap_or_default();
        let exif = decoder.exif_metadata().unwrap().unwrap_or_default();
        let layout = decoder.prepare_image().unwrap().layout;
        assert_eq!(
            (
                animation_layout.width,
                animation_layout.height,
                animation_layout.color
            ),
            (layout.width, layout.height, layout.color)
        );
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
    for max_alloc in [32_768, 4_294_967_297, u64::MAX] {
        let mut limits = Limits::no_limits();
        limits.max_image_width = Some(2);
        limits.max_image_height = Some(1);
        limits.max_alloc = Some(max_alloc);
        let mut d = PngDecoder::with_limits(Cursor::new(fixture(0)), limits);
        let layout = d.prepare_image().unwrap().layout;
        assert_eq!(
            (layout.width, layout.height, layout.color),
            (2, 1, image::ColorType::Rgb8)
        );
    }
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(65_536);
    limits.max_image_width = Some(1);
    let mut d = PngDecoder::with_limits(Cursor::new(fixture(1)), limits);
    assert!(matches!(d.gamma_value(), Err(ImageError::Limits(_))));
    assert!(matches!(d.is_apng(), Err(ImageError::Parameter(_))));
}

// Send the compressed wire bytes to the Blood dependency witnesses. The
// adapter under test still has to select the matching record and set limits.
fn wire(data: &[u8], tag: &[u8], padding: usize) -> Vec<u8> {
    let mut at = 8;
    while at < data.len() {
        let n = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let payload = &data[at + 8..at + 8 + n];
        if &data[at + 4..at + 8] == tag {
            let nul = payload.iter().position(|v| *v == 0).unwrap();
            return payload[nul + padding..].to_vec();
        }
        at += n + 12;
    }
    Vec::new()
}

fn text_output(result: image::ImageResult<Option<Vec<u8>>>) -> String {
    match result {
        Ok(Some(data)) => format!("{data:?}"),
        Ok(None) => "absent".into(),
        Err(ImageError::Decoding(_)) => "decoding".into(),
        other => panic!("unexpected text result {other:?}"),
    }
}

fn probe_text() {
    for n in 0..4 {
        let mut bytes = vec![];
        let mut info = png::Info::with_size(2, 1);
        info.color_type = png::ColorType::Rgb;
        let key = "XML:com.adobe.xmp";
        if n == 2 {
            let mut item = png::text_metadata::ITXtChunk::new(key, "λ!");
            item.compressed = true;
            info.utf8_text.push(item);
        }
        let mut encoder = png::Encoder::with_info(&mut bytes, info).unwrap();
        encoder
            .add_itxt_chunk(format!("{key} other"), "wrong".into())
            .unwrap();
        if n == 1 || n == 2 {
            encoder.add_itxt_chunk(key.into(), "é".into()).unwrap();
        }
        encoder
            .add_text_chunk("unused".into(), "skip".into())
            .unwrap();
        if n != 0 {
            encoder
                .add_text_chunk("v1 Raw profile type 8bim".into(), "ø".into())
                .unwrap();
        }
        if n >= 2 {
            let compressed = if n == 2 {
                "é!".to_string()
            } else {
                "a".repeat(131_072)
            };
            encoder
                .add_ztxt_chunk("Raw profile type iptc extra".into(), compressed)
                .unwrap();
        }
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[0; 6])
            .unwrap();
        let itxt = if n == 2 {
            wire(&bytes, b"iTXt", 5)
        } else {
            vec![]
        };
        let ztxt = wire(&bytes, b"zTXt", 2);
        assert_eq!(!itxt.is_empty(), n == 2);
        assert_eq!(!ztxt.is_empty(), n >= 2);
        let mut decoder = PngDecoder::new(Cursor::new(bytes));
        let mut limits = Limits::no_limits();
        limits.max_alloc = match n {
            0 => Some(4_000_000),
            1 => None,
            2 => Some(131_072),
            _ => Some(65_536),
        };
        decoder.set_limits(limits).unwrap();
        let xmp = text_output(decoder.xmp_metadata());
        let iptc = text_output(decoder.iptc_metadata());
        assert_eq!(iptc == "decoding", n == 3);
        assert_eq!(text_output(decoder.iptc_metadata()), iptc);
        assert!(matches!(
            decoder.set_limits(Limits::no_limits()),
            Err(ImageError::Parameter(_))
        ));
        println!("text|{n}|{xmp}|{iptc}|{itxt:?}|{ztxt:?}");
    }
}
