pub fn probe_encoder(image: &DynamicImage) {
    use crate::codecs::{
        bmp::BmpEncoder, jpeg::JpegEncoder, png::PngEncoder, tga::TgaEncoder, webp::WebPEncoder,
    };
    let mut bytes = Vec::new();
    for (name, encoded) in [
        ("shared", dynimage_conversion_8bit(image)),
        (
            "bmp",
            BmpEncoder::new(&mut bytes).make_compatible_img(MethodSealedToImage, image),
        ),
        (
            "jpeg",
            JpegEncoder::new(Vec::new()).make_compatible_img(MethodSealedToImage, image),
        ),
        (
            "png",
            PngEncoder::new(Vec::new()).make_compatible_img(MethodSealedToImage, image),
        ),
        (
            "tga",
            TgaEncoder::new(Vec::new()).make_compatible_img(MethodSealedToImage, image),
        ),
        (
            "webp",
            WebPEncoder::new_lossless(Vec::new()).make_compatible_img(MethodSealedToImage, image),
        ),
    ] {
        macro_rules! show {
            ($key:literal, $buffer:expr) => {
                println!("encoder={name} {} {:?}", $key, $buffer.into_raw())
            };
        }
        match encoded {
            None => println!("encoder={name} none []"),
            Some(DynamicImage::ImageLuma8(b)) => show!("luma8", b),
            Some(DynamicImage::ImageLumaA8(b)) => show!("lumaa8", b),
            Some(DynamicImage::ImageRgb8(b)) => show!("rgb8", b),
            Some(DynamicImage::ImageRgba8(b)) => show!("rgba8", b),
            Some(DynamicImage::ImageLuma16(b)) => show!("luma16", b),
            Some(DynamicImage::ImageLumaA16(b)) => show!("lumaa16", b),
            Some(DynamicImage::ImageRgb16(b)) => show!("rgb16", b),
            Some(DynamicImage::ImageRgba16(b)) => show!("rgba16", b),
            _ => unreachable!(),
        }
    }
}
