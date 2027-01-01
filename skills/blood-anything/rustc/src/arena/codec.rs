//! Concrete Cursor<&[u8]> and in-memory writer bindings for image's QOI
//! adapter. Keep the general hosted entry alongside each specialization.
use super::*;

pub(super) const QOI: &str =
    "QOI 0.4.1: RGB8/RGBA8, borrowed byte input, in-memory writer, no extension hooks";
pub(super) const FRAMES: &str = "QOI frame iterator: advance the owned closure with baMirNextFrame";
pub(super) const MASK: &str = "Luma mask: as_luma and to_luma selectors 0 (u8), 4 (u16), 8 (f32)";
pub(super) const BYTES: &str = "DynamicImage with packed little-endian bytes in buffer field 4";
pub(super) const PIXELS: &str = "cx: 3 (Rgb8) or 4 (Rgba8)";

pub(super) fn verified(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if tcx.crate_name(id.krate).as_str() != "image"
        || tcx.data_layout.pointer_size().bits() != 64
        || std::env::var_os("BA_VERIFIED_QOI").is_none()
    {
        return false;
    }
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    matches!(
        file.src_hash.to_string().as_str(),
        // io/{free_functions,image_reader_type,encoder,decoder}.rs
        "md5=c102f62f21b32af333a9008573cab9d5"
        | "sha256=7d6a8140332f888ec4a5e575d48246623869c670a85fe916cb4b341035a01b28"
        | "md5=4bcd559768c348d3be6a774945ec8726"
        | "sha256=f2dcd81e2cca8bcef0208f1f95b03bc0db9b2c7ac08d26fef901f85cf999f14d"
        | "md5=a7d3b4c48acfbaed02ed7722edb6a34a"
        | "sha256=96a33c25436e403a431831a28c69c9222729bdf7b9216976eb05c2a03002d4bc"
        | "md5=282baf8e055e7c7ec1b7f361d24ddd54"
        | "sha256=f0f012495ce2ba58ea667eb6343a2b4235047f775c341506645a6f35583a8d03"
        // metadata.rs, metadata/{moxcms,cicp}.rs and error.rs
        | "md5=a1bf01e0013f26c56fb63edb89289c36"
        | "sha256=568411d2ee163818b49b2e7163b793b95d34e3ef488fdd7009d92e1cd32b6684"
        | "md5=0ae09a167dc58d8f8be2a50aaf75edf8"
        | "sha256=c806ab0549e22cd09947e8ef30df3c3b91c66ea386547e5b8cf91cf67d77a2c7"
        | "md5=7707da6a3d070a26e89471eab1367105"
        | "sha256=383bcdb751d905026f95fdb21319def5a72a961a22b68d7162e9a1a1672d9fe8"
        | "md5=248eeee0e2ada29fa2a6b6256de52663"
        | "sha256=c3ad6770af4881d02f602f48e8514eae9d0e3641b530e092c4249c1a4f2b3d3a"
        // Channel and filter operations, including the pure pixel generator.
        | "md5=87775c5998a453ab6e691dbffb592926"
        | "sha256=a4157b7c3c203345725aacfecb0a50c4e87a0a7d396036de461b875f1229b11f"
        | "md5=2826798a52cb04312fb300ffe5c8b1df"
        | "sha256=c13589d46f9550c0d1296d76b8c10470a0c7f3542cb950a6f690cad4b414121b"
        | "md5=8ca9a981f4e82ef679a1188980a1e0c8"
        | "sha256=36bcd6d91e199fe0debe6991f6213a790c071dfadca1a7f3fc13a0f8898eb452"
        | "md5=2fa10534180be88a72aadeeaf1ac2f4f"
        | "sha256=a70c17e2d4276d90a1b76339e4d103bbc6f8b5a77222ef052e744f180e0f27ff"
        | "md5=fa5e9f937a915b3611e75e92fb29bdd1"
        | "sha256=30f158dfeb7be3fafe937ff246ad9a677668b7e7f413ab0c241d399a2b800c9f"
        | "md5=015c7c0ad1917cb29fc37f50eb6b8601"
        | "sha256=a11c4ac6ae04f8cd3904d5f4c0811263310b0c9d71c939c73438d0e6dac1e071"
        // codecs/{avif/encoder,tiff}.rs
        | "md5=28fea91cc2a2d23b0cbe69a2d3654835"
        | "sha256=a834bbc06c217a844b598f96f01cae7df2082cef608997c0d6fd9e80507333f9"
        | "md5=bcd074199597d152d5422c9081ee10cc"
        | "sha256=7c3dcb25093c1045d43821701d64261600e2da35b500e1ba313e305447b2bae1"
        // images/{dynimage,buffer}.rs and codecs/qoi.rs
        | "md5=a596a6497dd6bf66b67c717b39c1d4ae"
        | "sha256=6f93315452bb1faaa3b37f06b51414eedf3859a5d9f96265d5fafe383589df95"
        | "md5=1b395c185a9065419291531387ffea46"
        | "sha256=814fa7268c025c5beafa9f656954503d2e3fdb2c87bf0209b86d6f996c7c83a3"
        | "md5=188b8f6521bac73c64b29958062bb835"
        | "sha256=d832534e1fcbdb398028e750a8c081dbb8770c5d7b0b2e0660868820bc5a84b7"
    )
}

impl<'tcx> Emitter<'_, 'tcx> {
    // Identify switches from their MIR discriminant operand. Restrict only
    // the two verified codec factories, preserving all other control flow.
    pub(super) fn codec_switch(
        &self,
        block: &mir::BasicBlockData<'tcx>,
    ) -> Option<(u128, mir::BasicBlock)> {
        if !self.codec {
            return None;
        }
        let mir::TerminatorKind::SwitchInt { discr, targets } = &block.terminator().kind else {
            return None;
        };
        if !matches!(
            self.tcx.def_path_str(self.id).as_str(),
            "io::free_functions::encoder_for_format"
                | "io::image_reader_type::ImageReaderOptions::<R>::make_decoder"
        ) {
            return None;
        }
        let local = discr.place()?.as_local()?;
        for stmt in block.statements.iter().rev() {
            if let mir::StatementKind::Assign(assign) = &stmt.kind
                && assign.0.as_local() == Some(local)
                && let mir::Rvalue::Discriminant(place) = assign.1
            {
                let t = self.place_ty(place);
                let variant = match t.to_string().as_str() {
                    "io::image_reader_type::Format" => "BuiltIn",
                    "io::format::ImageFormat" => "Qoi",
                    _ => return None,
                };
                let def = t.ty_adt_def()?;
                let (idx, _) = def
                    .variants()
                    .iter_enumerated()
                    .find(|(_, v)| v.name.as_str() == variant)?;
                let tag = def.discriminant_for_variant(self.tcx, idx).val;
                return targets.iter().find(|(value, _)| *value == tag);
            }
        }
        None
    }

    pub(super) fn codec_box(&self) -> bool {
        self.codec
            && self.tcx.def_path_str(self.id)
                == "<T as io::encoder::ImageEncoderBoxed>::write_image"
    }

    pub(super) fn codec_constant(&mut self, symbol: &str) -> Option<String> {
        if !self.codec {
            return None;
        }
        if symbol == "<S as traits::Primitive>::DEFAULT_MAX_VALUE as S"
            && self.tcx.def_path_str(self.id) == "imageops::sample::unsharpen"
        {
            self.f.layout.insert(sampling::U8);
            return Some("baMirScalar(255)".into());
        }
        if let Some(expr) = self.color_constant(symbol) {
            return Some(expr);
        }
        if symbol == "fn std::borrow::Cow::<'_, [P]>::Borrowed" && self.pod_owner() {
            self.f.layout.insert(pod::POD);
            return Some("baMirScalar(0)".into());
        }
        if self.tcx.def_path_str(self.id).ends_with("::as_cow_buf")
            && symbol.starts_with("fn std::borrow::Cow::<'_, images::buffer::ImageBuffer<")
            && symbol.ends_with("::Borrowed")
        {
            self.f.layout.insert(MASK);
            return Some("baMirScalar(0)".into());
        }
        if self.codec_box()
            && matches!(
                symbol,
                "<T as std::mem::SizedTypeProperties>::SIZE as usize"
                    | "<T as std::mem::SizedTypeProperties>::ALIGN as usize"
            )
        {
            return Some("baMirScalar(8)".into());
        }
        if symbol.starts_with("fn images::dynimage::DynamicImage::Image") {
            let tag = [
                "Luma8", "LumaA8", "Rgb8", "Rgba8", "Luma16", "LumaA16", "Rgb16", "Rgba16",
                "Luma32F", "LumaA32F", "Rgb32F", "Rgba32F",
            ]
            .iter()
            .position(|v| symbol.ends_with(&format!("::Image{v}")))?;
            return Some(format!("baMirScalar({tag}u64)"));
        }
        if symbol.starts_with("fn <dyn io::decoder::ImageDecoder as io::decoder::ImageDecoder>::") {
            let tag = [
                "exif_metadata",
                "icc_profile",
                "xmp_metadata",
                "iptc_metadata",
            ]
            .iter()
            .position(|v| symbol.ends_with(v))?;
            return Some(format!("baMirScalar({tag}u64)"));
        }
        if symbol == "<P as traits::PixelWithColorType>::COLOR_TYPE as color::ExtendedColorType" {
            self.f.layout.insert(PIXELS);
            self.lines.push("assert cx == 3 || cx == 4".into());
            return Some("baMirScalar(cx + 13)".into());
        }
        None
    }

    pub(super) fn codec_cast(&self, src: Ty<'tcx>, dest: Ty<'tcx>) -> bool {
        if !self.codec {
            return false;
        }
        let (s, d) = (src.to_string(), dest.to_string());
        if self.tcx.def_path_str(self.id) == formats::ROW
            && s.contains("{codecs::png::blend_pixel_bytes::inner::<")
            && d == "for<'a, 'b> fn(&'a mut [u8], &'b [u8])"
        {
            return true;
        }
        if self.tcx.def_path_str(self.id) == "imageops::sample::resize"
            && s.starts_with("std::boxed::Box<fn(f32) -> f32 {imageops::sample::")
            && d == "std::boxed::Box<dyn std::ops::Fn(f32) -> f32>"
        {
            return true;
        }
        if self.tcx.def_path_str(self.id).ends_with("::into_frames")
            && s.starts_with("std::boxed::Box<std::iter::FromFn<")
            && d == "std::boxed::Box<dyn std::iter::Iterator<Item = std::result::Result<animation::Frame, error::ImageError>>>"
        {
            return true;
        }
        match (s.as_str(), d.as_str()) {
            ("&mut impl ImageDecoder", "&mut dyn io::decoder::ImageDecoder")
            | (
                "std::boxed::Box<impl ImageEncoder>"
                | "std::boxed::Box<codecs::qoi::QoiEncoder<&mut W>>",
                "std::boxed::Box<dyn io::encoder::ImageEncoderBoxed>",
            )
            | (
                "std::boxed::Box<codecs::qoi::QoiDecoder<R>>",
                "std::boxed::Box<dyn io::decoder::ImageDecoder>",
            ) => true,
            _ => {
                self.metadata_getter()
                    && s.contains("dyn io::decoder::ImageDecoder")
                    && dest.is_fn_ptr()
            }
        }
    }

    pub(super) fn metadata_getter(&self) -> bool {
        self.codec
            && matches!(
                self.tcx.def_path_str(self.id).rsplit("::").next(),
                Some(
                    "fill_header_metadata_if_any"
                        | "access_block_with"
                        | "icc_profile"
                        | "exif_metadata"
                )
            )
    }

    pub(super) fn codec_drop(&mut self, ty: Ty<'tcx>, at: &str) -> bool {
        if !self.codec {
            return false;
        }
        let owner = self.tcx.def_path_str(self.id);
        let ty = ty.to_string();
        if tiff::encoder(&owner) && tiff::owned(&ty) {
            self.f.layout.insert(tiff::TIFF);
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
            return true;
        }
        if formats::avif(&owner)
            && matches!(
                ty.as_str(),
                "std::vec::Vec<u8>" | "std::borrow::Cow<'_, [u16]>"
            )
        {
            self.f.layout.insert(formats::AVIF);
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
            return true;
        }
        if let Some(layout) = sampling::owned(&owner, &ty) {
            self.f.layout.insert(layout);
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
            return true;
        }
        if self.color_drop(&owner, &ty) {
            self.f.layout.insert(colors::CICP);
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
            return true;
        }
        if self.file_drop(&owner, &ty, at) {
            return true;
        }
        let allowed = match ty.as_str() {
            "moxcms::ColorProfile"
                if owner.ends_with("::parse_icc")
                    && std::env::var_os("BA_VERIFIED_MOXCMS").is_some() =>
            {
                self.f.layout.insert(metadata::META);
                self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
                return true;
            }
            "std::option::Option<std::vec::Vec<u8>>"
            | "std::vec::Vec<u8>"
            | "std::result::Result<metadata::cicp::CicpRgb, error::ImageError>" => {
                owner.contains("::apply_metdata")
            }
            "io::image_reader_type::ImageReaderOptions<R>" | "R" => {
                owner.starts_with("io::image_reader_type::ImageReaderOptions::<R>::")
            }
            "W" | "impl Into<ExtendedColorType>" => {
                owner.ends_with("::write_to") || owner.ends_with("::write_buffer_with_format")
            }
            "error::ImageError" => owner.contains("::into_frames::"),
            "error::ParameterErrorKind" => owner.ends_with("::into_frames::is_end_reached"),
            "std::vec::Vec<T>" => owner == "io::free_functions::decoder_to_vec",
            "impl ImageDecoder" => owner == "images::dynimage::DynamicImage::from_decoder",
            "std::option::Option<io::image_reader_type::Format>"
            | "std::boxed::Box<dyn io::decoder::ImageDecoder>"
            | "io::image_reader_type::ImageReader<'_>"
            | "io::image_reader_type::MetadataBlock"
            | "images::dynimage::DynamicImage"
            | "std::option::Option<images::dynimage::DynamicImage>" => true,
            _ => {
                ty.starts_with("std::array::IntoIter<(io::decoder::DecodedMetadataHint,")
                    && self.metadata_getter()
            }
        };
        if allowed {
            // These concrete values own only arena slots or borrowed views.
            self.f.layout.insert(QOI);
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
        }
        allowed
    }

    pub(super) fn codec_call(
        &mut self,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        if !self.codec {
            return Ok(None);
        }
        let owner = self.tcx.def_path_str(self.id);
        if tiff::encoder(&owner)
            && let Some(expr) = self.tiff_call(path, method, args)
        {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.raster_call(&owner, path, method, args) {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.color_call(&owner, path, method, args) {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.file_call(&owner, path, args) {
            return Ok(Some(expr));
        }
        if owner == "images::dynimage::DynamicImage::as_mut_bytes"
            && std::env::var_os("BA_VERIFIED_BYTEMUCK").is_some()
            && let [x] = args
        {
            let expr = match path {
                p if p.starts_with("images::buffer::ImageBuffer::<color::")
                    && p.ends_with("::subpixels_mut") =>
                {
                    format!("baMirPackedSamples(mem, {x}, a1)")
                }
                "bytemuck::cast_slice_mut::<u8, u8>" => x.clone(),
                "bytemuck::cast_slice_mut::<u16, u8>" => format!("baMirWords({x}.lo, {x}.hi * 2)"),
                "bytemuck::cast_slice_mut::<f32, u8>" => format!("baMirWords({x}.lo, {x}.hi * 4)"),
                _ => return Ok(None),
            };
            self.f.layout.insert(BYTES);
            return Ok(Some(expr));
        }
        if let Some(expr) = self.metadata_call(&owner, path, args)? {
            return Ok(Some(expr));
        }
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (path,args) {
            (s,[x]) if owner.ends_with("::into_frames") && s.starts_with("std::iter::from_fn::<std::result::Result<animation::Frame, error::ImageError>, ") => {
                self.f.layout.insert(FRAMES);
                x.clone()
            }
            (s,[x]) if owner.ends_with("::into_frames") && s.starts_with("std::boxed::Box::<std::iter::FromFn<") && method=="new" => format!("baMirBox(mut mem, {x})"),
            ("<T as io::decoder::ImageDecoder>::more_images", [_]) =>
                // QoiDecoder inherits the default MaybeMore, including after EOF.
                "baMirScalar(0)".into(),
            ("std::option::Option::<animation::Delay>::unwrap_or", [x,y]) if owner.contains("::into_frames::") =>
                format!("if {x}.lo == 1 {{ mem.slots[baMirField({x}, 0)] }} else {{ {y} }}"),
            ("images::dynimage::DynamicImage::into_rgba8",[x]) if owner.contains("::into_frames::") =>
                format!("baMirQoiRgba(mut mem, {x})"),
            ("std::io::Cursor::<&[u8]>::new", [input]) => input.clone(),
            (s,[x]) if s.starts_with("<std::result::Result<io::image_reader_type::ImageReaderOptions<")
                && s.ends_with(", std::io::Error> as std::ops::FromResidual<std::result::Result<!, std::io::Error>>>::from_residual") => x.clone(),
            ("io::image_reader_type::ImageReaderOptions::<R>::guess_format", [ptr]) => {
                let options = self.bind(load(ptr));
                let input = self.bind(format!("mem.slots[baMirField({options}, 0)]"));
                format!("baMirQoiGuess(mut mem, {input})")
            }
            ("codecs::qoi::QoiDecoder::<R>::new", [input]) => format!("baMirQoiOpen(mut mem, {input})"),
            ("codecs::qoi::QoiEncoder::<&mut W>::new", [writer]) => {
                let writer = self.bind(load(writer));
                format!("baMirQoiEncoder(mut mem, {writer})")
            }
            ("std::boxed::Box::<codecs::qoi::QoiDecoder<R>>::new"
            | "std::boxed::Box::<codecs::qoi::QoiEncoder<&mut W>>::new"
            | "std::boxed::Box::<impl ImageEncoder>::new", [x]) => format!("baMirBox(mut mem, {x})"),
            ("<std::boxed::Box<T> as std::ops::Drop>::drop", [x]) if self.codec_box() => {
                let boxed=self.bind(load(x));
                self.lines.push(format!("baMirFreeBox(mut mem, {boxed})"));
                "baMirScalar(0)".into()
            }
            ("<T as io::encoder::ImageEncoder>::write_image" |
             "<E as io::encoder::ImageEncoder>::write_image", [enc,src,w,h,c]) =>
                format!("baMirQoiWrite(mut mem, {enc}, {src}, {w}.lo, {h}.lo, {c})"),
            ("<dyn io::encoder::ImageEncoderBoxed as io::encoder::ImageEncoderBoxed>::write_image", [_,_,_,_,_]) =>
                self.image_impl("<T as io::encoder::ImageEncoderBoxed>::write_image", args)?,
            ("<dyn io::encoder::ImageEncoderBoxed as io::encoder::ImageEncoder>::make_compatible_img", [_,_,_]) => {
                // QoiEncoder uses the trait default and performs no color conversion.
                "baMirScalar(0)".into()
            }
            ("<impl Into<ExtendedColorType> as std::convert::Into<color::ExtendedColorType>>::into", [x]) => x.clone(),
            ("<color::ColorType as std::convert::Into<color::ExtendedColorType>>::into", [x]) =>
                format!("baMirScalar({x}.lo + (if {x}.lo < 8 {{ 14u64 }} else {{ 16u64 }}))"),
            ("images::dynimage::DynamicImage::as_bytes", [x]) if owner.ends_with("::write_with_encoder_impl") => {
                let dynamic=self.bind(load(x));
                format!("baMirDynamicBytes(mut mem, {dynamic})")
            }
            ("<[<P as traits::Pixel>::Subpixel] as traits::EncodableLayout>::as_bytes", [x]) => x.clone(),
            ("<Container as std::ops::Deref>::deref", [x]) if owner.ends_with("::subpixels") => format!("baMirSampleLoan(mem, {x}.lo)"),
            ("<T as io::decoder::ImageDecoder>::prepare_image" |
            "<impl ImageDecoder as io::decoder::ImageDecoder>::prepare_image" |
            "<impl ImageDecoder + ?Sized as io::decoder::ImageDecoder>::prepare_image", [x]) => format!("baMirQoiPrepare(mut mem, {x})"),
            ("<T as io::decoder::ImageDecoder>::read_image" |
            "<impl ImageDecoder + ?Sized as io::decoder::ImageDecoder>::read_image", [x,dst]) => format!("baMirQoiRead(mut mem, {x}, {dst})"),
            ("<T as io::decoder::ImageDecoder>::set_limits", [x,limits]) => {
                let limits=self.borrow_env(limits);
                let ptr=self.bind(limits);
                let prepared=self.bind(format!("baMirScalar(baMirField({}, 1))",load(x)));
                self.image_impl("io::limits::Limits::check_layout_dimensions",&[ptr,prepared])?
            }
            ("<T as io::decoder::ImageDecoder>::format_attributes" | "<dyn io::decoder::ImageDecoder as io::decoder::ImageDecoder>::format_attributes", [x]) => {
                let attrs=self.bind(format!("mem.slots[baMirField({}, 3)]",load(x)));
                format!("baMirCopy(mut mem, {attrs})")
            }
            ("<std::boxed::Box<dyn io::decoder::ImageDecoder> as std::convert::AsMut<dyn io::decoder::ImageDecoder>>::as_mut", [x]) =>
                format!("mem.slots[baMirField({}, 0)]",load(x)),
            (s,[x]) if s.starts_with("<[(io::decoder::DecodedMetadataHint,") && method=="into_iter" => x.clone(),
            (s,[x]) if s.starts_with("<std::array::IntoIter<(io::decoder::DecodedMetadataHint,") && method=="next" =>
                format!("baMirNextItem(mut mem, {x})"),
            ("std::mem::size_of::<T>", []) if owner.ends_with("::decoder_to_vec") => "baMirScalar(1)".into(),
            ("<T as num_traits::Zero>::zero", []) if owner.ends_with("::decoder_to_vec") => "baMirScalar(0)".into(),
            ("std::vec::from_elem::<T>", [v,n]) if owner.ends_with("::decoder_to_vec") => {
                self.lines.push("if !baMirQoiCanFit(mem, a1) { return baMirCodecError(mut mem, 0, 8) }".into());
                format!("baMirRepeat(mut mem, {v}, {n}.lo)")
            }
            ("std::vec::Vec::<T>::as_mut_slice", [v]) if owner.ends_with("::decoder_to_vec") =>
                format!("baMirWords({v}.lo, {}.count)",load(v)),
            ("bytemuck::cast_slice_mut::<T, u8>", [v]) if owner.ends_with("::decoder_to_vec") && std::env::var_os("BA_VERIFIED_BYTEMUCK").is_some() => v.clone(),
            ("<Container as std::default::Default>::default", []) if owner.starts_with("<images::buffer::ImageBuffer<") => "baMirScalar(0)".into(),
            ("<<P as traits::Pixel>::Subpixel as num_traits::Zero>::zero", []) if owner.ends_with("::new") => "baMirScalar(0)".into(),
            ("std::vec::from_elem::<<P as traits::Pixel>::Subpixel>", [v,n]) => format!("baMirRepeat(mut mem, {v}, {n}.lo)"),
            (s,[x,y]) if s.starts_with("std::option::Option::<images::buffer::ImageBuffer<")
                && s.contains("::map::<images::dynimage::DynamicImage,") => format!("baMirDynamicVariant(mut mem, {x}, {y}.lo)"),
            (s,[x]) if s.starts_with("<std::option::Option<") && s.ends_with(" as std::clone::Clone>::clone")
                && matches!(owner.as_str(), "io::image_reader_type::ImageReaderOptions::<R>::require_format") => {
                let opt=self.bind(load(x));
                format!("baMirCopy(mut mem, {opt})")
            }
            ("std::option::Option::<io::image_reader_type::Format>::or", [a,b]) |
            ("std::option::Option::<&images::dynimage::DynamicImage>::unwrap_or", [a,b]) => {
                let some=if method=="or" {a.clone()}else{format!("mem.slots[baMirField({a}, 0)]")};
                format!("if {a}.lo == 1 {{ {some} }} else {{ {b} }}")
            }
            ("std::option::Option::<images::dynimage::DynamicImage>::as_ref", [x]) => {
                let opt=self.bind(load(x));
                format!("baMirOptionalRef(mut mem, {opt})")
            }
            (s,[x]) if s.starts_with("<std::result::Result<")
                && s.ends_with(" as std::ops::FromResidual<std::result::Result<!, std::io::Error>>>::from_residual")
                && s.contains(", error::ImageError>") => {
                let cause=self.bind(format!("mem.slots[baMirField({x}, 0)]"));
                let error=self.bind(format!("baMirRecord(mut mem, 5, [{cause}])"));
                format!("baMirRecord(mut mem, 1, [{error}])")
            }
            ("<std::option::Option<usize> as std::cmp::PartialEq>::ne", [a,b]) => {
                let a = self.bind(load(a));
                let b = self.bind(load(b));
                format!("baMirBool({a}.lo != {b}.lo || ({a}.lo == 1 && mem.slots[baMirField({a}, 0)].lo != mem.slots[baMirField({b}, 0)].lo))")
            }
            _ => return Ok(None),
        };
        self.f.layout.insert(QOI);
        Ok(Some(expr))
    }
}
