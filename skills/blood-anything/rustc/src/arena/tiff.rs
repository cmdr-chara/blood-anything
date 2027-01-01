//! Single-strip TIFF in a seekable memory buffer. The original MIR selects
//! the sample type, validates the byte count and supplies the metadata.
use super::*;

pub(super) const TIFF: &str = "Uncompressed little-endian TIFF, one strip, nonempty image, empty memory writer, optional ICC/XMP. write_tiff cx: ExtendedColorType tag";

pub(super) fn encoder(owner: &str) -> bool {
    owner.contains("codecs::tiff::")
        && owner.contains("TiffEncoder")
        && (owner.ends_with("::write_image") || owner.ends_with("::write_tiff"))
        && std::env::var_os("BA_VERIFIED_TIFF").is_some()
}
pub(super) fn owned(ty: &str) -> bool {
    matches!(
        ty,
        "std::vec::Vec<u8>"
            | "tiff::encoder::ImageEncoder<'_, W, C, tiff::encoder::TiffKindStandard>"
            | "std::borrow::Cow<'_, [<C as tiff::encoder::colortype::ColorType>::Inner]>"
            | "tiff::encoder::TiffEncoder<W>"
            | "codecs::tiff::TiffEncoder<W>"
    )
}

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn tiff_context(&mut self, path: &str) -> Option<String> {
        if !encoder(&self.tcx.def_path_str(self.id)) {
            return None;
        }
        let expr = if path.contains("::write_tiff::<") {
            "a5.lo"
        } else if path.contains("::u8_slice_as_pod::<") {
            "baMirTiffSize(cx)"
        } else {
            return None;
        };
        self.f.layout.insert(TIFF);
        Some(expr.into())
    }

    pub(super) fn tiff_call(
        &mut self,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Option<String> {
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (path, args) {
            (
                "<io::format::ImageFormat as std::convert::Into<error::ImageFormatHint>>::into",
                [format],
            ) => format!("baMirRecord(mut mem, 0, [{format}])"),
            ("std::option::Option::<std::vec::Vec<u8>>::is_some", [ptr]) => {
                format!("baMirBool({}.lo == 1)", load(ptr))
            }
            ("std::vec::Vec::<u8>::as_slice", [ptr]) => format!("baMirSampleLoan(mem, {ptr}.lo)"),
            (
                "<std::borrow::Cow<'_, [<C as tiff::encoder::colortype::ColorType>::Inner]> as std::ops::Deref>::deref",
                [ptr],
            ) => format!("baMirTiffBytes(mem, {ptr}, cx)"),
            ("tiff::encoder::TiffEncoder::<W>::new", [writer]) => {
                format!("baMirRecord(mut mem, 0, [{writer}])")
            }
            ("tiff::encoder::TiffEncoder::<W>::new_image::<C>", [writer, w, h]) => {
                format!("baMirTiffImage(mut mem, {writer}, {w}, {h}, cx)")
            }
            (
                "tiff::encoder::ImageEncoder::<'_, W, C, tiff::encoder::TiffKindStandard>::encoder",
                [ptr],
            ) => ptr.clone(),
            (
                "tiff::encoder::DirectoryEncoder::<'_, W, tiff::encoder::TiffKindStandard>::write_tag::<&[u8]>",
                [ptr, tag, view],
            ) => format!("baMirTiffTag(mut mem, {ptr}, {tag}, {view})"),
            (
                "tiff::encoder::ImageEncoder::<'_, W, C, tiff::encoder::TiffKindStandard>::write_data",
                [image, bytes],
            ) => format!("baMirTiffWrite(mut mem, {image}, {bytes}, cx)"),
            (s, [result, _])
                if method == "map_err"
                    && s.contains("tiff::TiffError>")
                    && s.ends_with("::from_tiff_encode}>") =>
            {
                result.clone()
            }
            // The only formatting in the encoder is assert_eq! on length.
            (s, [ptr]) if s.starts_with("core::fmt::rt::Argument::<'_>::new_display::<") => {
                load(ptr)
            }
            ("std::fmt::Arguments::<'_>::new::<59, 4>", [fmt, values]) => {
                format!("baMirRecord(mut mem, 0, [{fmt}, {values}])")
            }
            ("core::panicking::assert_failed::<u64, u64>", _) => {
                self.lines.push("assert false".into());
                "baMirScalar(0)".into()
            }
            _ => return None,
        };
        self.f.layout.insert(TIFF);
        Some(expr)
    }
}
