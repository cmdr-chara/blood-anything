//! Specialize the pinned image color pipeline. Keep its original MIR for
//! option caching, validation, dispatch, chunking and error propagation.
use super::*;

pub(super) const CICP: &str = "CICP: full-range sRGB primaries, sRGB or linear transfer, normalized samples. ImageBuffer uses baMirColorContext (equal layouts for apply_color_space)";
pub(super) const CAST: &str = "DynamicImage::to: cx is the destination DynamicImage tag (0..11)";

fn component(path: &str) -> Option<u64> {
    match path.strip_suffix('>')?.rsplit_once('<')?.1 {
        "u8" => Some(0),
        "u16" => Some(1),
        "f32" => Some(2),
        _ => None,
    }
}

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn color_context(&mut self, path: &str) -> Option<String> {
        if !path.starts_with("images::buffer::ImageBuffer::<") {
            return None;
        }
        let owner = self.tcx.def_path_str(self.id);
        let expr = if owner.ends_with("DynamicImage::copy_from_color_space")
            && path.contains("::copy_from_color_space::<")
        {
            "baMirDynamicContext(mem, a2, a1)"
        } else if owner.ends_with("CicpTransform::transform_dynamic") {
            if path.ends_with("::subpixels") {
                "mem.slots[baMirAddress(a3)].lo % 4 + 1"
            } else if path.ends_with("::subpixels_mut") {
                "mem.slots[baMirAddress(a2)].lo % 4 + 1"
            } else {
                return None;
            }
        } else if owner.contains("ImageBuffer::<SelfPixel, C>::") && owner.ends_with("_color_space")
        {
            if path.ends_with("::subpixels") {
                "baMirLayoutChannels(cx % 4)"
            } else if path.ends_with("::subpixels_mut") || path.ends_with("::new") {
                "baMirLayoutChannels(cx / 4 % 4)"
            } else {
                return None;
            }
        } else {
            return None;
        };
        self.f.layout.insert(CICP);
        Some(expr.into())
    }

    pub(super) fn color_drop(&self, owner: &str, ty: &str) -> bool {
        match ty {
            "std::option::Option<metadata::cicp::CicpTransform>" => {
                owner.ends_with("ConvertColorOptions::as_transform")
            }
            "images::buffer::ConvertColorOptions" => owner.ends_with("_color_space"),
            _ => {
                owner.ends_with("DynamicImage::copy_from_color_space")
                    && ty.starts_with("images::buffer::ImageBuffer<color::")
            }
        }
    }

    pub(super) fn color_constant(&mut self, symbol: &str) -> Option<String> {
        let expr = match symbol {
            "fn error::ImageError::Parameter" => "baMirScalar(2)",
            "<FromType as traits::Pixel>::CHANNEL_COUNT as u8" => {
                "baMirScalar(baMirLayoutChannels(cx % 4))"
            }
            "<SelfPixel as traits::Pixel>::CHANNEL_COUNT as u8" => {
                "baMirScalar(baMirLayoutChannels(cx / 4 % 4))"
            }
            "<<SelfPixel as traits::Pixel>::Subpixel as traits::Primitive>::DEFAULT_MIN_VALUE as <SelfPixel as traits::Pixel>::Subpixel" => {
                "baMirScalar(0)"
            }
            _ => return None,
        };
        self.f.layout.insert(CICP);
        Some(expr.into())
    }

    pub(super) fn color_call(
        &mut self,
        owner: &str,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Option<String> {
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let dynamic = owner.ends_with("CicpTransform::transform_dynamic");
        let expr = match (path, args) {
            (p, [src]) if owner.ends_with("DynamicImage::to") && p.contains("::convert::<T>") => {
                self.f.layout.insert(CAST);
                return Some(format!(
                    "baMirCastBuffer(mut mem, {src}, {}.lo, cx, false)",
                    load("a1")
                ));
            }
            (p, [src])
                if owner.ends_with("DynamicImage::copy_from_color_space")
                    && p.contains("::cast_in_color_space::<") =>
            {
                format!(
                    "baMirCastBuffer(mut mem, {src}, {}.lo, {}.lo, true)",
                    load("a2"),
                    load("a1")
                )
            }
            ("<Container as std::clone::Clone>::clone", [ptr])
                if owner.contains("ImageBuffer") && owner.ends_with("::clone") =>
            {
                let x = self.bind(load(ptr));
                format!("baMirCopy(mut mem, {x})")
            }
            ("metadata::cms_provider", [])
                if owner.ends_with("CicpTransform::new")
                    && std::env::var_os("BA_VERIFIED_MOXCMS").is_some() =>
            {
                self.borrow_env("baMirScalar(0)")
            }
            ("<dyn metadata::CmsProvider as metadata::CmsProvider>::transform", [_, from, to])
                if owner.ends_with("CicpTransform::new")
                    && std::env::var_os("BA_VERIFIED_MOXCMS").is_some() =>
            {
                format!("baMirMakeTransform(mut mem, {from}, {to})")
            }
            ("std::option::Option::<metadata::cicp::CicpTransform>::is_none", [x]) => {
                format!("baMirBool({}.lo == 0)", load(x))
            }
            ("std::option::Option::<metadata::cicp::CicpTransform>::as_ref", [x]) => {
                let v = self.bind(load(x));
                format!("baMirOptionalRef(mut mem, {v})")
            }
            (
                "std::result::Result::<(), error::ParameterError>::map_err::<error::ImageError, fn(error::ParameterError) -> error::ImageError {error::ImageError::Parameter}>",
                [res, tag],
            ) => format!("baMirParameterResult(mut mem, {res}, {tag}.lo)"),
            ("<(u32, u32) as std::cmp::PartialEq>::ne", [a, b])
                if owner.ends_with("::copy_from_color_space") =>
            {
                format!(
                    "baMirBool(!baMirDimensionsMatch(mem, {}, {}))",
                    load(a),
                    load(b)
                )
            }
            (
                "<metadata::cicp::CicpRgb as std::convert::Into<metadata::cicp::Cicp>>::into",
                [rgb],
            ) => format!("baMirFullRgb(mut mem, {rgb})"),
            (s, [tr, pair])
                if method == "call"
                    && s.starts_with("<dyn for<'a, 'b> std::ops::Fn(&'a [")
                    && (dynamic || owner.ends_with("_color_space")) =>
            {
                format!("baMirColorCall(mut mem, {tr}, {pair})")
            }
            (
                "core::slice::<impl [<SelfPixel as traits::Pixel>::Subpixel]>::chunks_mut",
                [x, n],
            ) => format!("baMirColorChunks(mut mem, {x}, {n}.lo)"),
            (
                "<std::slice::ChunksMut<'_, <SelfPixel as traits::Pixel>::Subpixel> as std::iter::IntoIterator>::into_iter",
                [x],
            ) => x.clone(),
            (
                "<std::slice::ChunksMut<'_, <SelfPixel as traits::Pixel>::Subpixel> as std::iter::Iterator>::next",
                [x],
            ) => format!("baMirNextItem(mut mem, {x})"),
            (
                "core::slice::<impl [<SelfPixel as traits::Pixel>::Subpixel]>::copy_from_slice",
                [to, from],
            ) => format!("baMirCopySamples(mut mem, {to}, {from})"),
            ("<std::ops::Range<usize> as std::iter::Iterator>::step_by", [range, step])
                if dynamic =>
            {
                format!("baMirRecord(mut mem, 0, [{range}, {step}])")
            }
            (
                "<std::iter::StepBy<std::ops::Range<usize>> as std::iter::IntoIterator>::into_iter",
                [x],
            ) if dynamic => x.clone(),
            ("<std::iter::StepBy<std::ops::Range<usize>> as std::iter::Iterator>::next", [x])
                if dynamic =>
            {
                format!("baMirNextStep(mut mem, {x})")
            }
            ("<usize as std::cmp::Ord>::min", [a, b]) if dynamic => {
                format!("if {a}.lo < {b}.lo {{ {a} }} else {{ {b} }}")
            }
            (s, [x, index])
                if dynamic && s.starts_with("<[") && matches!(method, "index" | "index_mut") =>
            {
                let kind = if s.contains("RangeTo<usize>") {
                    3
                } else if s.contains("Range<usize>") {
                    1
                } else {
                    return None;
                };
                let data = self.bind(load(x));
                format!("baMirIndex(mut mem, {data}, {index}, {kind})")
            }
            (s, [src, dst, ..]) if dynamic && s.starts_with("metadata::cicp::CicpTransform::") => {
                let c = component(s)?;
                let (from, to) = match method {
                    "expand_luma_rgb" => (c * 4, 10),
                    "expand_luma_rgba" => (c * 4 + 1, 11),
                    "expand_rgb" => (c * 4 + 2, 10),
                    "expand_rgba" => (c * 4 + 3, 11),
                    "clamp_rgb_luma" => (10, c * 4),
                    "clamp_rgba_luma" => (11, c * 4 + 1),
                    "clamp_rgb" => (10, c * 4 + 2),
                    "clamp_rgba" => (11, c * 4 + 3),
                    _ => return None,
                };
                format!("baMirConvertSamples(mut mem, {src}, {dst}, {from}, {to}, 0, true)")
            }
            _ => return None,
        };
        self.f.layout.insert(CICP);
        Some(expr)
    }
}
