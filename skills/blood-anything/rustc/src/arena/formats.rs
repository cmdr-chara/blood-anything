//! Operations on the uncompressed side of the image codecs. The external
//! format data stays in byte slots. A cast borrows those bytes until a
//! channel type actually needs to be read.
use super::*;

pub(super) const ROW: &str = "codecs::png::blend_pixel_bytes";
pub(super) const BLEND: &str = "APNG rows: L/LA/RGB/RGBA, u8 or little-endian u16";
pub(super) const GIF: &str = "GIF89a: byte reader, default RGBA options, animation loop metadata";
pub(super) const AVIF: &str = "AVIF input: packed u8 or little-endian u16. convert_into takes a channel buffer with cx = DynamicImage tag 0..7";
const PREPARE: &str = "codecs::avif::encoder::AvifEncoder::<W>::encode_as_img";

pub(super) fn avif(owner: &str) -> bool {
    (owner == PREPARE || owner.ends_with("::encode_as_img::convert_into"))
        && std::env::var_os("BA_VERIFIED_RAVIF").is_some()
}
pub(super) fn pixel_tag(ty: &str) -> Option<usize> {
    [
        "Luma<u8>",
        "LumaA<u8>",
        "Rgb<u8>",
        "Rgba<u8>",
        "Luma<u16>",
        "LumaA<u16>",
        "Rgb<u16>",
        "Rgba<u16>",
    ]
    .iter()
    .position(|v| ty.strip_prefix("color::") == Some(*v))
}

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn format_context(&mut self, path: &str) -> Option<String> {
        if self.tcx.def_path_str(self.id) != PREPARE || !avif(PREPARE) {
            return None;
        }
        let expr = if path.contains("::try_from_raw::<") {
            "(a5.lo - 14) % 4 + 1"
        } else if path.contains("::convert_into::<") {
            "a5.lo - 14"
        } else if path.contains("::cast_buffer::<u16>") {
            "2u64"
        } else {
            return None;
        };
        self.f.layout.insert(AVIF);
        Some(expr.into())
    }

    pub(super) fn raster_call(
        &mut self,
        owner: &str,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Option<String> {
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let (expr, layout) = if avif(owner) {
            let code = match (path, args) {
                (s, [src]) if s.ends_with("::convert::<color::Rgba<u8>>") => {
                    format!("baMirCastBuffer(mut mem, {src}, cx, 3, false)")
                }
                (s, [ptr])
                    if method == "pixels"
                        && s.starts_with("images::buffer::ImageBuffer::<color::") =>
                {
                    format!("baMirPixelView(mem, {ptr}, a5.lo - 13)")
                }
                ("<std::vec::Vec<u8> as std::ops::Deref>::deref", [ptr]) => {
                    format!("baMirSampleLoan(mem, {ptr}.lo)")
                }
                ("<std::borrow::Cow<'_, [u16]> as std::ops::Deref>::deref", [ptr]) => {
                    format!("baMirChannels16(mut mem, {ptr})")
                }
                (s, [ptr]) if method == "is_empty" && s.contains("[color::Rgb") => {
                    format!("baMirBool({ptr}.hi == 0)")
                }
                ("<[u8] as rgb::AsPixels<rgb::Rgb<u8>>>::as_pixels", [ptr]) => {
                    format!("baMirWords({ptr}.lo, {ptr}.hi / 3)")
                }
                ("<[u8] as rgb::AsPixels<rgb::Rgba<u8>>>::as_pixels", [ptr]) => {
                    format!("baMirWords({ptr}.lo, {ptr}.hi / 4)")
                }
                (
                    "ravif::Img::<&[rgb::Rgba<u8>]>::new" | "ravif::Img::<&[rgb::Rgb<u8>]>::new",
                    [pixels, w, h],
                ) => format!("baMirRecord(mut mem, 0, [{pixels}, {w}, {w}, {h}])"),
                (
                    "<io::format::ImageFormat as std::convert::Into<error::ImageFormatHint>>::into",
                    [format],
                ) => format!("baMirRecord(mut mem, 0, [{format}])"),
                _ => return None,
            };
            (code, AVIF)
        } else if owner == ROW && std::env::var_os("BA_VERIFIED_BYTEMUCK").is_some() {
            let code = match (path, args) {
                (
                    "<[u8] as std::ops::Index<std::ops::RangeTo<usize>>>::index"
                    | "<[u8] as std::ops::IndexMut<std::ops::RangeFrom<usize>>>::index_mut",
                    [x, range],
                ) => {
                    let seq = self.bind(load(x));
                    let kind = if method == "index" { 3 } else { 2 };
                    format!("baMirIndex(mut mem, {seq}, {range}, {kind})")
                }
                (
                    "core::slice::<impl [u8]>::chunks_exact"
                    | "core::slice::<impl [u8]>::chunks_exact_mut",
                    [ptr, n],
                ) => format!("baMirChunks(mut mem, {ptr}, {n}.lo)"),
                (s, [a, b]) if method == "zip" && s.starts_with("<std::slice::ChunksExactMut<") => {
                    format!("baMirRowPairs(mut mem, {a}, {b})")
                }
                (s, [a]) if method == "into_iter" && s.starts_with("<std::iter::Zip<") => a.clone(),
                (s, [a]) if method == "next" && s.starts_with("<std::iter::Zip<") => {
                    format!("baMirNextItem(mut mem, {a})")
                }
                ("std::fmt::Arguments::<'_>::from_str_nonconst", [x]) => x.clone(),
                _ => return None,
            };
            (code, BLEND)
        } else if owner.contains("codecs::gif::")
            && owner.ends_with("::animation_attributes")
            && std::env::var_os("BA_VERIFIED_GIF").is_some()
        {
            let code = match (path, args) {
                ("codecs::gif::GifDecoder::<R>::ensure_decoder", [ptr]) => {
                    format!("baMirGifEnsure(mut mem, {ptr})")
                }
                ("gif::Decoder::<R>::repeat", [ptr]) => load(ptr),
                ("std::result::Result::<&mut gif::Decoder<R>, error::ImageError>::ok", [v]) => {
                    format!(
                        "if {v}.lo == 0 {{ baMirSome(mut mem, baMirUnwrap(mem, {v}, 0)) }} else {{ baMirScalar(0) }}"
                    )
                }
                ("<u16 as std::convert::Into<u32>>::into", [v]) => v.clone(),
                ("std::num::NonZero::<u32>::new", [v]) => format!(
                    "if {v}.lo == 0 {{ baMirScalar(0) }} else {{ baMirSome(mut mem, {v}) }}"
                ),
                _ => return None,
            };
            (code, GIF)
        } else {
            return None;
        };
        self.f.layout.insert(layout);
        Some(expr)
    }
}
