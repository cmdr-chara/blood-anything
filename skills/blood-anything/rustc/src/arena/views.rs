//! Translate a packed ImageBuffer and its borrowed flat and rectangular
//! views. Keep Rust's own bounds checks, stride calculations and loop MIR.
use super::*;

pub(super) const VIEWS: &str = "ImageBuffer or flat view over channel slots, cx: channel count";

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn image_impl(&mut self, path: &str, args: &[String]) -> Code {
        let id = self
            .taken
            .values()
            .find(|&&id| self.tcx.def_path_str(id) == path)
            .ok_or("missing image method")?;
        let name = self.local(*id)?;
        Ok(format!("{name}(mut mem, cx, {})", args.join(", ")))
    }

    pub(super) fn view_operation(
        &mut self,
        params: ty::GenericArgsRef<'tcx>,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        if self.tcx.crate_name(self.id.krate).as_str() != "image" {
            return Ok(None);
        }
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let owner = self.tcx.def_path_str(self.id);
        let expr = match (path, args) {
            ("<images::sub_image::SubImage<I> as std::ops::Deref>::deref", [x]) => format!("baMirScalar(baMirField({}, 0))", load(x)),
            ("<images::sub_image::SubImageInner<I> as images::generic_image::GenericImageView>::to_pixel_view", [_]) => self.image_impl(path, args)?,
            ("<<I as std::ops::Deref>::Target as images::generic_image::GenericImageView>::buffer_with_dimensions", [x, w, h]) => {
                format!("baMirNewImage(mut mem, {x}, {w}, {h}, cx)")
            }
            (s, [x]) if s.starts_with("images::buffer::ImageBuffer::<<<I as std::ops::Deref>::Target ") && method == "rows_mut" => format!("baMirRows(mut mem, {x}, cx)"),
            (s, [range, fun]) if s.starts_with("<std::ops::Range<usize> as std::iter::Iterator>::map::<") && owner == "images::flat::View::<Buffer, P>::iter_rows" => {
                let Some(ty) = params.types().last() else { return Ok(None) };
                let ty::Closure(id, _) = *ty.kind() else { return Ok(None) };
                if !id.is_local()
                    || self.tcx.optimized_mir(id).arg_count != 2
                    || !self.tcx.optimized_mir(id).local_decls[mir::Local::from_usize(1)].ty.is_ref()
                    || ty.needs_drop(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id))
                {
                    return Ok(None);
                }
                // The row mapper only lends the matching range of the source slice.
                let map = self.local(id)?;
                let env = self.borrow_env(fun);
                let start = self.bind(format!("mem.slots[baMirField({range}, 0)].lo"));
                let end = self.bind(format!("mem.slots[baMirField({range}, 1)].lo"));
                let at = self.bind(format!("baMirAlloc(mut mem, {end} - {start})"));
                let i = self.bind(start.clone());
                self.lines.push(format!("while {i} < {end} {{"));
                let row = self.bind(format!("{map}(mut mem, cx, {env}, baMirScalar({i}))"));
                self.lines.push(format!("mem.slots[{at} + {i} - {start}] = {row}"));
                self.lines.push(format!("{i} += 1"));
                self.lines.push("}".into());
                format!("BaMirValue {{ lo: 0, hi: 0, first: {at}, count: {end} - {start} }}")
            }
            (s, [x, y]) if method == "zip" && s.starts_with("<std::iter::Map<std::ops::Range<usize>, ") && s.contains("images::buffer::RowsMut<") => {
                format!("baMirRecord(mut mem, 0, [{x}, {y}])")
            }
            (s, [x]) if s.starts_with("<std::iter::Zip<std::iter::Map<std::ops::Range<usize>, ") && s.contains("images::buffer::RowsMut<") => match method {
                "into_iter" => x.clone(),
                "next" => format!("baMirNextRow(mut mem, {x})"),
                _ => return Ok(None),
            },
            ("<<<I as std::ops::Deref>::Target as images::generic_image::GenericImageView>::Pixel as traits::Pixel>::pixels_as_channels_mut", [x]) => x.clone(),
            (s, [x, y]) if s.starts_with("core::slice::<impl [<<<I as std::ops::Deref>::Target ") && method == "copy_from_slice" => format!("baMirCopySamples(mut mem, {x}, {y})"),
            ("<I as std::ops::Deref>::deref" | "<I as std::ops::DerefMut>::deref_mut", [x])
                if owner.starts_with("<images::sub_image::SubImageInner<") || owner == "images::sub_image::SubImage::<I>::to_image" =>
            {
                load(x)
            }
            (
                "<Buffer as std::convert::AsRef<[<P as traits::Pixel>::Subpixel]>>::as_ref"
                | "<Buffer as std::convert::AsMut<[<P as traits::Pixel>::Subpixel]>>::as_mut"
                | "<Container as std::ops::DerefMut>::deref_mut",
                [x],
            ) => format!("baMirSampleLoan(mem, {x}.lo)"),
            (s, [x])
                if s.ends_with(" as images::generic_image::GenericImageView>::dimensions")
                    && (s.starts_with("<impl GenericImageView + ?Sized ") || s.starts_with("<images::flat::View<")) =>
            {
                let image = self.bind(load(x));
                format!("baMirViewSize(mut mem, {image}, cx >= 256)")
            }
            (s, [x])
                if matches!(method, "width" | "height")
                    && (s.starts_with("<impl GenericImageView + ?Sized as images::generic_image::GenericImageView>::")
                        || s.starts_with("<O as images::generic_image::GenericImageView>::")) =>
            {
                format!("baMirImageSize(mem, {}, {}, false)", load(x), method == "height")
            }
            (
                "<<I as std::ops::Deref>::Target as images::generic_image::GenericImageView>::to_pixel_view"
                | "<<I as std::ops::Deref>::Target as images::generic_image::GenericImage>::to_pixel_view_mut"
                | "<O as images::generic_image::GenericImageView>::to_pixel_view"
                | "<Self as images::generic_image::GenericImage>::to_pixel_view_mut",
                [x],
            ) => format!("baMirPackedView(mut mem, {x}, cx)"),
            ("<Self as images::generic_image::GenericImage>::copy_from_samples", [_, _, _, _]) => self.image_impl(
                "<images::buffer::ImageBuffer<P, Container> as images::generic_image::GenericImage>::copy_from_samples",
                args,
            )?,
            ("<<I as std::ops::Deref>::Target as images::generic_image::GenericImage>::copy_from::<O>", [_, _, _, _]) => {
                self.image_impl("images::generic_image::GenericImage::copy_from", args)?
            }
            (
                "<<I as std::ops::Deref>::Target as images::generic_image::GenericImageView>::get_pixel" | "<O as images::generic_image::GenericImageView>::get_pixel",
                [ptr, x, y],
            ) => {
                let image = self.bind(load(ptr));
                let at = self.bind(format!("baMirPixel(mut mem, {image}, {x}.lo, {y}.lo, cx)"));
                let pixel = self.bind(load(&at));
                format!("baMirCopy(mut mem, {pixel})")
            }
            (s, [ptr, x, y, pixel])
                if s == "<Self as images::generic_image::GenericImage>::put_pixel"
                    || (s.starts_with("images::buffer::ImageBuffer::<<<I as std::ops::Deref>::Target ") && method == "put_pixel") =>
            {
                let image = self.bind(load(ptr));
                let at = self.bind(format!("baMirPixel(mut mem, {image}, {x}.lo, {y}.lo, cx)"));
                format!("baMirWritePixel(mut mem, {at}.lo, {pixel})")
            }
            ("<P as traits::Pixel>::from_slice_mut", [slice]) => format!("baMirFromChannels(mut mem, {slice}, cx)"),
            ("<images::flat::NormalForm as std::cmp::PartialOrd>::ge", [x, y]) => {
                let a = self.bind(format!("{}.lo", load(x)));
                let b = self.bind(format!("{}.lo", load(y)));
                format!("baMirBool({a} == {b} || {b} == 0 || ({a} >= 3 && {b} <= 2))")
            }
            ("std::slice::<impl [images::flat::Dim]>::sort", [x]) => format!("baMirSortDims(mut mem, {x})"),
            ("<usize as std::convert::From<u8>>::from" | "<u64 as std::convert::From<u32>>::from", [x]) => x.clone(),
            ("core::num::<impl usize>::checked_add", [x, y]) => format!("baMirCheckedAdd(mut mem, {x}.lo, {y}.lo)"),
            ("<std::result::Result<(), error::ImageError> as std::ops::Try>::branch", [x]) => format!("baMirBranchResult(mut mem, {x})"),
            ("<std::result::Result<(), error::ImageError> as std::ops::FromResidual<std::result::Result<!, error::ImageError>>>::from_residual", [x]) => x.clone(),
            (s, [x]) if s.starts_with("<std::option::Option<") && s.ends_with(" as std::ops::Try>::branch") => format!("baMirBranchOption(mut mem, {x})"),
            (s, [_]) if s.starts_with("<std::option::Option<") && s.ends_with(" as std::ops::FromResidual<std::option::Option<!>>>::from_residual") => "baMirScalar(0)".to_owned(),
            (s, [x]) if s.starts_with("std::result::Result::<images::flat::View") && s.ends_with(", images::flat::Error>::ok") => {
                let v = self.bind(x.clone());
                self.lines.push(format!("if {v}.lo == 0 {{ {v}.lo = 1 }} else {{ {v} = baMirScalar(0) }}"));
                v
            }
            ("std::option::Option::<usize>::is_none", [x]) => format!("baMirBool({}.lo == 0)", load(x)),
            (s, [x, r]) if s.starts_with("core::slice::<impl [") && s.ends_with("::<std::ops::RangeFrom<usize>>") && matches!(method, "get" | "get_mut") => {
                format!("baMirGetTail(mut mem, {x}, {r})")
            }
            (s, [x, r]) if s.starts_with("<[<P as traits::Pixel>::Subpixel] as std::ops::Index") => {
                let k = if s.contains("Range<usize>") {
                    1
                } else if s.contains("RangeFrom<usize>") {
                    2
                } else if s.contains("RangeTo<usize>") {
                    3
                } else {
                    return Ok(None);
                };
                let seq = self.bind(load(x));
                format!("baMirIndex(mut mem, {seq}, {r}, {k})")
            }
            ("core::slice::<impl [<P as traits::Pixel>::Subpixel]>::chunks_exact_mut", [x, n]) => format!("baMirChunks(mut mem, {x}, {n}.lo)"),
            ("core::slice::<impl [<P as traits::Pixel>::Subpixel]>::copy_from_slice", [x, y]) => format!("baMirCopySamples(mut mem, {x}, {y})"),
            ("core::slice::<impl [<P as traits::Pixel>::Subpixel]>::is_empty", [x]) => format!("baMirBool({x}.hi == 0)"),
            ("<std::ops::Range<u32> as std::iter::IntoIterator>::into_iter", [x]) => x.clone(),
            ("<std::ops::Range<u32> as std::iter::Iterator>::next", [x]) => format!("baMirRangeNext(mut mem, {x})"),
            (s, _) if s.contains("std::slice::ChunksExactMut<'_, <P as traits::Pixel>::Subpixel>") => match (method, args) {
                ("enumerate" | "into_iter", [x]) => x.clone(),
                ("take" | "skip", [x, n]) => format!("baMirTakeSlots({x}, {n}.lo, {})", method == "skip"),
                ("len", [x]) => format!("baMirScalar({}.count)", load(x)),
                ("zip", [range, chunks]) if s.starts_with("<std::ops::Range<u32> ") => format!("baMirZipChunks(mem, {range}, {chunks})"),
                ("next", [x]) if s.starts_with("<std::iter::Enumerate<") || s.starts_with("<std::iter::Zip<std::ops::Range<u32>,") => format!("baMirNextChunk(mut mem, {x})"),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        self.f.layout.insert(VIEWS);
        Ok(Some(expr))
    }
}
