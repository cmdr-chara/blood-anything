// Feed malformed headers to the public decoders so the downcasts inspect
// the private decoder errors returned by the pinned image library.
use image::ImageError;
use image::codecs::{hdr::HdrDecoder, pnm::PnmDecoder};
use image::error::*;
use std::error::Error;
use std::io;

#[derive(Debug)]
struct Nested(io::Error);

impl std::fmt::Display for Nested {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        out.write_str("nested")
    }
}

impl Error for Nested {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.0)
    }
}

fn describe(error: ImageError) {
    let Some(cause) = error.source() else {
        println!("none");
        return;
    };
    if let Some(io) = cause.downcast_ref::<io::Error>() {
        println!("io {:?}", io.kind());
    } else {
        println!("text {cause}");
    }
}

fn parser(error: ImageError) {
    let cause = error.source().unwrap();
    let Some(source) = cause.source() else {
        println!("none");
        return;
    };
    if let Some(e) = source.downcast_ref::<std::num::ParseIntError>() {
        println!("int {:?}", e.kind());
    } else {
        let e = source.downcast_ref::<std::num::ParseFloatError>().unwrap();
        if *e == "".parse::<f32>().unwrap_err() {
            println!("float Empty");
        } else {
            assert_eq!(*e, "?".parse::<f32>().unwrap_err());
            println!("float Invalid");
        }
    }
}

fn main() {
    let format = ImageFormatHint::Unknown;
    for error in [
        ImageError::IoError(io::ErrorKind::BrokenPipe.into()),
        ImageError::IoError(io::Error::other(Nested(io::ErrorKind::TimedOut.into()))),
        ImageError::Encoding(EncodingError::new(format.clone(), "encode")),
        ImageError::Decoding(DecodingError::new(format.clone(), "decode")),
        ImageError::Decoding(DecodingError::from_format_hint(format.clone())),
        ImageError::Parameter(ParameterError::from_kind(ParameterErrorKind::NoMoreData)),
        ImageError::Limits(LimitError::from_kind(LimitErrorKind::DimensionError)),
        ImageError::Unsupported(UnsupportedError::from_format_and_kind(
            format,
            UnsupportedErrorKind::GenericFeature("sample".into()),
        )),
    ] {
        describe(error);
    }
    for header in [
        "#?RADIANCE\nEXPOSURE=?\n",
        "#?RADIANCE\nEXPOSURE= \n",
        "#?RADIANCE\n\n-Y ? +X 1\n",
        "#?RADIANCE\n\n-Y 4294967296 +X 1\n",
        "#?RADIANCE\n",
    ] {
        parser(HdrDecoder::new(header.as_bytes()).err().unwrap());
    }
    for header in ["P7\nWIDTH ?\n", "P7\nWIDTH 4294967296\n", "P7 "] {
        parser(PnmDecoder::new(header.as_bytes()).err().unwrap());
    }
}
