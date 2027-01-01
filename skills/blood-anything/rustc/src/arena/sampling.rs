//! ImageBuffer<u8> specializations. Kernel choice, geometry, loops and
//! channel arithmetic are driven by the original image MIR.
use super::*;

pub(super) const U8: &str =
    "u8 ImageBuffer, cx: 1..4 channels. DynamicImage selects the u8 layout from its tag";
pub(super) const NEAREST: &str =
    "DynamicImage resize_to_fill: nearest neighbor, nonzero dimensions";
pub(super) const AFFINE: &str =
    "from_par_fn: cx channels of wrapping u8 (bias, dx, dy) coefficients, pure coordinate function";
const HUE: &str = "imageops::colorops::huerotate";
const RESIZE: &str = "imageops::sample::resize";
const SHARP: &str = "imageops::sample::unsharpen";

pub(super) fn writes_pixel(owner: &str) -> bool {
    matches!(owner, HUE | SHARP) || owner.contains("::from_par_fn::{closure")
}

pub(super) fn owned(owner: &str, ty: &str) -> Option<&'static str> {
    match (owner, ty) {
        (
            RESIZE,
            "imageops::sample::Filter<'_>"
            | "images::buffer::ImageBuffer<color::Rgba<f32>, std::vec::Vec<f32>>",
        ) => Some(U8),
        (s, "F") if s.ends_with("::from_par_fn") => Some(AFFINE),
        _ => None,
    }
}

impl<'tcx> Emitter<'_, 'tcx> {
    // map2 and for_each invoke their original rust-call closures. A pure
    // coordinate generator does not observe Rayon task scheduling.
    fn apply_pixels(&mut self, params: ty::GenericArgsRef<'tcx>, args: &[String]) -> Code {
        let fun = params.types().last().ok_or("missing pixel callback")?;
        let ty::Closure(id, _) = *fun.kind() else {
            return Err("unknown pixel callback".into());
        };
        let name = self.local(id)?;
        let env = args.last().unwrap();
        let body = self.tcx.optimized_mir(id);
        let env = if body.local_decls[mir::Local::from_usize(1)].ty.is_ref() {
            self.borrow_env(env)
        } else {
            env.clone()
        };
        match args {
            [iter, _] if body.arg_count == 2 => {
                let slot = self.borrow_env(iter);
                self.lines.push("while true {".into());
                let item = self.bind(format!("baMirNextPixel(mut mem, {slot}, cx)"));
                self.lines.push(format!("if {item}.lo == 0 {{ break }}"));
                let tuple = self.bind(format!("baMirUnwrap(mem, {item}, 1)"));
                self.bind(format!("{name}(mut mem, cx, {env}, {tuple})"));
                self.lines.push("}".into());
                Ok("baMirScalar(0)".into())
            }
            [lhs, rhs, _] if body.arg_count == 3 => {
                let a = self.bind(format!(
                    "mem.slots[baMirField(mem.slots[baMirAddress({lhs})], 0)]"
                ));
                let b = self.bind(format!(
                    "mem.slots[baMirField(mem.slots[baMirAddress({rhs})], 0)]"
                ));
                let result = self.bind(format!("baMirCopy(mut mem, {a})"));
                let i = self.bind("0u64".into());
                self.lines.push(format!("while {i} < cx {{"));
                let l = self.bind(format!("mem.slots[baMirField({a}, {i})]"));
                let r = self.bind(format!("mem.slots[baMirField({b}, {i})]"));
                let out = self.bind(format!("{name}(mut mem, cx, {env}, {l}, {r})"));
                self.lines
                    .push(format!("mem.slots[baMirField({result}, {i})] = {out}"));
                self.lines.push(format!("{i} += 1"));
                self.lines.push("}".into());
                Ok(format!("baMirRecord(mut mem, 0, [{result}])"))
            }
            _ => Err("pixel closure arity".into()),
        }
    }

    pub(super) fn sampling_call(
        &mut self,
        params: ty::GenericArgsRef<'tcx>,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        let owner = self.tcx.def_path_str(self.id);
        let layout = match owner.as_str() {
            s if s.contains("::from_par_fn") => AFFINE,
            "images::dynimage::DynamicImage::resize_to_fill" | "math::utils::resize_dimensions" => {
                NEAREST
            }
            HUE
            | RESIZE
            | SHARP
            | "imageops::sample::unsharpen::{closure#0}"
            | "imageops::sample::GaussianBlurParameters::new_from_sigma"
            | "imageops::sample::GaussianBlurParameters::kernel_size_from_sigma" => U8,
            _ => return Ok(None),
        };
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (path, args) {
            (p, [ptr])
                if matches!(method, "enumerate_pixels_mut" | "par_enumerate_pixels_mut")
                    && p.contains("ImageBuffer") =>
            {
                format!("baMirRecord(mut mem, 0, [{ptr}, baMirScalar(0)])")
            }
            (s, [_, _]) if s.contains("as rayon::iter::ParallelIterator>::for_each") => {
                self.apply_pixels(params, args)?
            }
            ("<F as std::ops::Fn<(u32, u32)>>::call", [ptr, xy]) => {
                format!("baMirAffinePixel(mut mem, {ptr}, {xy}, cx)")
            }
            (
                "<images::buffer::EnumeratePixelsMut<'_, P> as std::iter::IntoIterator>::into_iter",
                [x],
            ) => x.clone(),
            ("<images::buffer::EnumeratePixelsMut<'_, P> as std::iter::Iterator>::next", [x]) => {
                format!("baMirNextPixel(mut mem, {x}, cx)")
            }
            ("<I as images::generic_image::GenericImageView>::dimensions", [x]) => {
                let image = self.bind(load(x));
                format!("baMirDimensions(mut mem, {image})")
            }
            ("<I as images::generic_image::GenericImageView>::get_pixel", [ptr, x, y]) => {
                format!("baMirReadPixel(mut mem, {ptr}, {x}.lo, {y}.lo, cx)")
            }
            ("<I as images::generic_image::GenericImageView>::buffer_like", [ptr]) => {
                let image = self.bind(load(ptr));
                let w = self.bind(format!("mem.slots[baMirField({image}, 0)]"));
                let h = self.bind(format!("mem.slots[baMirField({image}, 1)]"));
                format!("baMirNewImage(mut mem, {ptr}, {w}, {h}, cx)")
            }
            (
                "<I as images::generic_image::GenericImageView>::buffer_with_dimensions",
                [ptr, w, h],
            ) => format!("baMirNewImage(mut mem, {ptr}, {w}, {h}, cx)"),
            (p, [dst, src, x, y])
                if p.ends_with(" as images::generic_image::GenericImage>::copy_from::<I>") =>
            {
                format!("baMirCopyWhole(mut mem, {dst}, {src}, {x}.lo, {y}.lo)")
            }
            ("std::result::Result::<(), error::ImageError>::unwrap", [x]) => {
                format!("baMirUnwrap(mem, {x}, 0)")
            }
            ("<P as traits::Pixel>::channels_mut", [ptr]) => {
                format!("baMirWords(baMirField({}, 0), cx)", load(ptr))
            }
            ("<S as num_traits::ToPrimitive>::to_f64", [ptr]) => format!(
                "baMirSome(mut mem, baMirScalar({}.lo.to_f64().to_bits()))",
                self.bind(load(ptr))
            ),
            ("<S as num_traits::NumCast>::from::<f64>", [v]) => {
                format!("baMirSome(mut mem, baMirScalar(f64.from_bits({v}.lo).to_u64()))")
            }
            ("<f64 as num_traits::NumCast>::from::<i32>", [x]) => format!(
                "baMirSome(mut mem, baMirScalar({x}.lo.to_u32().to_i32().to_f64().to_bits()))"
            ),
            ("core::f64::<impl f64>::to_radians", [x]) => format!("baMirAngle({x})"),
            ("std::f64::<impl f64>::cos" | "std::f64::<impl f64>::sin", [x]) => format!(
                "baMirScalar(baMirSinAngle(f64.from_bits({x}.lo) + {}).to_bits())",
                if method == "sin" {
                    "0.0f64"
                } else {
                    "1.5707963267948966f64"
                }
            ),
            ("utils::clamp::<f64>", [v, a, b]) => format!("baMirClamp64({v}, {a}, {b})"),
            ("utils::clamp::<i32>", [v, a, b]) => format!("baMirClampInt({v}, {a}, {b})"),
            (
                "<S as num_traits::NumCast>::from::<i32>"
                | "<i32 as num_traits::NumCast>::from::<S>",
                [x],
            ) => format!("baMirSome(mut mem, {x})"),
            ("core::num::<impl i32>::abs", [x]) => {
                format!("baMirScalar({x}.lo.to_u32().to_i32().abs().to_u64())")
            }
            ("core::f32::<impl f32>::max", [a, b]) => format!(
                "if f32.from_bits({a}.lo.to_u32()) > f32.from_bits({b}.lo.to_u32()) {{ {a} }} else {{ {b} }}"
            ),
            ("core::f32::<impl f32>::is_finite", [x]) => {
                format!("baMirBool(({x}.lo & 2139095040u64) != 2139095040u64)")
            }
            (s, [x, y]) if s.starts_with("imageops::sample::blur_advanced::<") => {
                format!("baMirBlur(mut mem, {x}, {y}, cx)")
            }
            (s, [_, _, _]) if s.starts_with("<P as traits::Pixel>::map2::<") => {
                self.apply_pixels(params, args)?
            }
            (s, [ptr, x, y])
                if method == "get_pixel_mut" && s.starts_with("images::buffer::ImageBuffer::<") =>
            {
                let buf = self.bind(load(ptr));
                format!("baMirPixel(mut mem, {buf}, {x}.lo, {y}.lo, cx)")
            }
            ("<(u32, u32) as std::cmp::PartialEq>::eq", [a, b]) => format!(
                "baMirBool(baMirDimensionsMatch(mem, {}, {}))",
                load(a),
                load(b)
            ),
            (s, [kernel])
                if s.starts_with("std::boxed::Box::<fn(f32) -> f32 {imageops::sample::")
                    && s.ends_with("_kernel}>::new") =>
            {
                kernel.clone()
            }
            (s, [input, n, filter])
                if s.starts_with("imageops::sample::")
                    && matches!(method, "vertical_sample" | "horizontal_sample") =>
            {
                format!(
                    "baMirScaleAxis(mut mem, {input}, {n}, {filter}, cx, {})",
                    method == "vertical_sample"
                )
            }
            ("<f64 as std::convert::From<u32>>::from", [x]) => {
                format!("baMirScalar({x}.lo.to_f64().to_bits())")
            }
            ("core::f64::<impl f64>::max" | "core::f64::<impl f64>::min", [a, b]) => format!(
                "if f64.from_bits({a}.lo) {} f64.from_bits({b}.lo) {{ {a} }} else {{ {b} }}",
                if method == "max" { ">" } else { "<" }
            ),
            ("std::f64::<impl f64>::round", [x]) => {
                format!("baMirScalar(f64.from_bits({x}.lo).round().to_bits())")
            }
            ("std::cmp::max::<u32>" | "std::cmp::max::<u64>", [a, b]) => {
                format!("if {a}.lo > {b}.lo {{ {a} }} else {{ {b} }}")
            }
            ("images::dynimage::DynamicImage::resize_exact", [img, w, h, filter])
                if std::env::var_os("BA_VERIFIED_PIC_SCALE_SAFE").is_some() =>
            {
                format!("baMirNearestImage(mut mem, {img}, {w}, {h}, {filter})")
            }
            ("math::rect::Rect::from_xy_ranges", [x, y]) => {
                format!("baMirRangesRect(mut mem, {x}, {y})")
            }
            _ => return Ok(None),
        };
        self.f.layout.insert(layout);
        Ok(Some(expr))
    }
}
