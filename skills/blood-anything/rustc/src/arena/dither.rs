//! Use the local BiLevel implementation and the original error diffusion MIR.
//! Only the grayscale specialization uses these nested slice iterators.
use super::*;

pub(super) const LUMA: &str = "BiLevel over Luma<u8>, cx: 1";

impl Emitter<'_, '_> {
    pub(super) fn dither_call(
        &mut self,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        if self.tcx.crate_name(self.id.krate).as_str() != "image"
            || !matches!(
                self.tcx.def_path_str(self.id).as_str(),
                "imageops::colorops::dither"
                    | "imageops::colorops::diffuse_err"
                    | "<imageops::colorops::BiLevel as imageops::colorops::ColorMap>::map_color"
            )
        {
            return Ok(None);
        }
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (path, args) {
            ("<Map as imageops::colorops::ColorMap>::map_color", [_, _]) => self.image_impl(
                "<imageops::colorops::BiLevel as imageops::colorops::ColorMap>::map_color",
                args,
            )?,
            ("<imageops::colorops::BiLevel as imageops::colorops::ColorMap>::index_of", [_, _]) => {
                self.image_impl(path, args)?
            }
            ("<(u32, u32) as std::cmp::PartialEq>::eq", [a, b]) => {
                let x = self.bind(load(a));
                let y = self.bind(load(b));
                format!(
                    "baMirBool(mem.slots[baMirField({x}, 0)].lo == mem.slots[baMirField({y}, 0)].lo && mem.slots[baMirField({x}, 1)].lo == mem.slots[baMirField({y}, 1)].lo)"
                )
            }
            (
                "<images::buffer::ImageBuffer<Pix, std::vec::Vec<u8>> as std::ops::Index<(u32, u32)>>::index",
                [x, pos],
            ) => {
                let image = self.bind(load(x));
                let i = self.bind(format!("mem.slots[baMirField({pos}, 0)].lo"));
                let j = self.bind(format!("mem.slots[baMirField({pos}, 1)].lo"));
                format!("baMirPixel(mut mem, {image}, {i}, {j}, 1)")
            }
            (
                "images::buffer::ImageBuffer::<Pix, std::vec::Vec<u8>>::get_pixel_mut",
                [ptr, x, y],
            ) => {
                let image = self.bind(load(ptr));
                format!("baMirPixel(mut mem, {image}, {x}.lo, {y}.lo, 1)")
            }
            ("<Pix as traits::Pixel>::channels" | "<P as traits::Pixel>::channels_mut", [x]) => {
                let pixel = self.bind(load(x));
                format!("baMirWords(baMirField({pixel}, 0), 1)")
            }
            (
                "core::slice::<impl [i16]>::iter"
                | "core::slice::<impl [i16]>::iter_mut"
                | "core::slice::<impl [u8]>::iter"
                | "core::slice::<impl [u8]>::iter_mut",
                [x],
            ) => {
                let seq = self.bind(load(x));
                format!("baMirChannels(mut mem, {seq}, {x}.hi)")
            }
            (s, [a, b])
                if method == "zip"
                    && (s.starts_with("<std::slice::Iter")
                        || s.starts_with("<std::iter::Zip<std::slice::Iter")) =>
            {
                format!("baMirZipChannels(mut mem, {a}, {b})")
            }
            (s, [x]) if s.starts_with("<std::iter::Zip<") && method == "into_iter" => x.clone(),
            (s, [x]) if s.starts_with("<std::iter::Zip<") && method == "next" => {
                format!("baMirChannelNext(mut mem, {x})")
            }
            ("<i16 as std::convert::From<u8>>::from", [x]) => x.clone(),
            ("<&i16 as std::ops::Mul<i16>>::mul", [a, b]) => {
                // In the diffusion loop the error fits i16 after multiplication by 1, 3, 5 or 7.
                format!(
                    "baMirScalar(({}.lo.to_i16() * {b}.lo.to_i16()).to_u16().to_u64())",
                    load(a)
                )
            }
            _ => return Ok(None),
        };
        self.f.layout.insert(LUMA);
        Ok(Some(expr))
    }
}
