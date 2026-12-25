// Verbatim QoiDecoder::prepare_image body from image/src/codecs/qoi.rs over a
// field/variant-faithful scaffold. No decoding or I/O is part of the compared body.
use std::io::Read;

pub enum Channels {
    Rgb,
    Rgba,
}

pub struct Header {
    channels: Channels,
    width: u32,
    height: u32,
}

pub struct Decoder<R> {
    header: Header,
    marker: std::marker::PhantomData<R>,
}

impl<R> Decoder<R> {
    fn header(&self) -> &Header {
        &self.header
    }
}

pub enum ColorType {
    Rgb8,
    Rgba8,
}

pub struct ImageLayout {
    pub color: ColorType,
    pub width: u32,
    pub height: u32,
}

impl ImageLayout {
    pub fn new(w: u32, h: u32, color: ColorType) -> ImageLayout {
        ImageLayout {
            color,
            width: w,
            height: h,
        }
    }
}

pub struct DecoderPreparedImage {
    pub layout: ImageLayout,
}

impl DecoderPreparedImage {
    pub fn new(w: u32, h: u32, color: ColorType) -> DecoderPreparedImage {
        DecoderPreparedImage {
            layout: ImageLayout::new(w, h, color),
        }
    }
}

pub struct ImageError;
pub type ImageResult<T> = Result<T, ImageError>;

pub struct QoiDecoder<R> {
    decoder: Decoder<R>,
}

pub trait ImageDecoder {
    fn prepare_image(&mut self) -> ImageResult<DecoderPreparedImage>;
}

impl<R: Read> ImageDecoder for QoiDecoder<R> {
    fn prepare_image(&mut self) -> ImageResult<DecoderPreparedImage> {
        let header = self.decoder.header();
        let color = match header.channels {
            Channels::Rgb => ColorType::Rgb8,
            Channels::Rgba => ColorType::Rgba8,
        };

        Ok(DecoderPreparedImage::new(
            header.width,
            header.height,
            color,
        ))
    }
}

struct Empty;
impl Read for Empty {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Ok(0)
    }
}

pub fn qoi_prepare_probe(seed: u64) -> u64 {
    let rgba = seed & 1 != 0;
    let decoder = QoiDecoder {
        decoder: Decoder {
            header: Header {
                channels: if rgba { Channels::Rgba } else { Channels::Rgb },
                width: (seed % 1024) as u32,
                height: ((seed >> 16) % 1024) as u32,
            },
            marker: std::marker::PhantomData::<Empty>,
        },
    };
    let mut decoder = decoder;
    let prepared = match decoder.prepare_image() {
        Ok(value) => value,
        Err(_) => return 99999,
    };
    let color = match prepared.layout.color {
        ColorType::Rgb8 => 3u64,
        ColorType::Rgba8 => 4u64,
    };
    color * 1_000_000 + prepared.layout.width as u64 * 1024 + prepared.layout.height as u64
}
