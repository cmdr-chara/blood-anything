//! Concrete Luma image operations for imageproc's histogram visualizer,
//! perceptual hashes and row/column DCT. Keep all imageproc closure bodies.
use super::*;

pub(super) const F32: &str =
    "Luma<f32> channel slots, cx: 1, DCT plan and scratch length equal row width";
pub(super) const GRID: &str = "View3d with contiguous f32 bins, Luma<u8> output";

pub(super) fn verified(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if tcx.crate_name(id.krate).as_str() != "imageproc"
        || tcx.data_layout.pointer_size().bits() != 64
        || std::env::var_os("BA_VERIFIED_IMAGE").is_none()
    {
        return false;
    }
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    matches!(
        file.src_hash.to_string().as_str(),
        // hog.rs and drawing/line.rs
        "md5=54e27f881ef045c5d61041f2b08336c3"
        | "sha256=a38d6af57ef4b4649cbb55b0835c2056e0f1a287b8c6e958570cc714730812c7"
        | "md5=31f254706c2c63535341af9942e58874"
        | "sha256=e0f886bdab32cfced20b8bc842dae0418328a55f0850e4b1bf34dd09e0cd6a44"
        // image_hash/{bits,average_hash,phash,signals}.rs and compose.rs
        | "md5=b9135e951d0a0d36444f79c4da222b0f"
        | "sha256=7054e912ce9468d3baa61a33630f6f8845db747b16199eb42a6a93cfa9900bb7"
        | "md5=29c7356e33ebb5f88764a3540eaec719"
        | "sha256=459f97305a62fcfe0bbae858a1d43034f6cd84bf8b75f11ff51a766eb05ac77e"
        | "md5=b0dd6ea6a5210b0c4d8ff64d79135499"
        | "sha256=d5f17b3f1eb36d62fc50c89368d82bcad4203c39b458b2228d08bd0f5a15820a"
        | "md5=93931e2175eda678c8719042b2863027"
        | "sha256=d92e085969780ee0c82970e4dddad62b92fed02b08a6494a0302d536139acbdb"
        | "md5=4766ca5101694d7c15133aad1c053a94"
        | "sha256=0c3b0b825f066e22615925cbdd653f6ddf76375eba37123b80a8afe4980e30e6"
    )
}

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn signal_drop(&mut self, ty: Ty<'tcx>, at: &str) -> bool {
        if !self.signals || !self.tcx.def_path_str(self.id).starts_with("image_hash::") {
            return false;
        }
        if matches!(
            ty.to_string().as_str(),
            "image::ImageBuffer<image::Luma<f32>, std::vec::Vec<f32>>"
                | "std::borrow::Cow<'_, image::ImageBuffer<image::Luma<f32>, std::vec::Vec<f32>>>"
                | "std::vec::Vec<f32>"
                | "rustdct::DctPlanner<f32>"
                | "std::sync::Arc<dyn rustdct::TransformType2And3<f32>>"
                | "<impl IntoIterator<Item = bool> as std::iter::IntoIterator>::IntoIter"
        ) {
            self.f.layout.insert(F32);
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
            return true;
        }
        false
    }

    fn signal_closure(
        &mut self,
        params: ty::GenericArgsRef<'tcx>,
        fun: &str,
    ) -> Result<(String, String), String> {
        let t = params.types().last().ok_or("missing closure")?;
        let ty::Closure(id, _) = *t.kind() else {
            return Err("unsupported image callback".into());
        };
        let name = self.local(id)?;
        let env = if self.tcx.optimized_mir(id).local_decls[mir::Local::from_usize(1)]
            .ty
            .is_ref()
        {
            self.borrow_env(fun)
        } else {
            fun.to_string()
        };
        Ok((name, env))
    }

    // Only the pinned pure pixel maps are evaluated eagerly. Their iterator
    // consumers visit the full range in row-major order.
    fn signal_map(
        &mut self,
        params: ty::GenericArgsRef<'tcx>,
        src: &str,
        fun: &str,
        pixel: bool,
    ) -> Code {
        let (name, env) = self.signal_closure(params, fun)?;
        let data = self.bind(format!("mem.slots[baMirAddress({src})]"));
        let dst = self.bind(format!("baMirRepeat(mut mem, baMirScalar(0), {src}.hi)"));
        let i = self.bind("0u64".into());
        self.lines.push(format!("while {i} < {src}.hi {{"));
        let slot = self.bind(format!("baMirField({data}, {i})"));
        let ptr = if pixel {
            self.bind(format!("baMirLumaRef(mut mem, {slot})"))
        } else {
            format!("baMirScalar({slot})")
        };
        let val = self.bind(format!("{name}(mut mem, cx, {env}, {ptr})"));
        self.lines.push(format!(
            "mem.slots[{dst}.first + {i}] = {val}\n                {i} += 1\n                }}"
        ));
        Ok(dst)
    }

    fn signal_from_fn(
        &mut self,
        params: ty::GenericArgsRef<'tcx>,
        w: &str,
        h: &str,
        fun: &str,
    ) -> Code {
        let (name, env) = self.signal_closure(params, fun)?;
        let data = self.bind(format!(
            "baMirRepeat(mut mem, baMirScalar(0), {w}.lo * {h}.lo)"
        ));
        let i = self.bind("0u64".into());
        self.lines.push(format!("while {i} < {data}.count {{"));
        let pixel = self.bind(format!(
            "{name}(mut mem, cx, {env}, baMirScalar({i} % {w}.lo), baMirScalar({i} / {w}.lo))"
        ));
        let array = self.bind(format!("mem.slots[baMirField({pixel}, 0)]"));
        self.lines.push(format!("mem.slots[{data}.first + {i}] = mem.slots[baMirField({array}, 0)]\n                {i} += 1\n                }}"));
        Ok(format!("baMirGray(mut mem, {w}, {h}, {data})"))
    }

    pub(super) fn signal_call(
        &mut self,
        params: ty::GenericArgsRef<'tcx>,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        let owner = self.tcx.def_path_str(self.id);
        let grid = owner.starts_with("hog::") || owner == "drawing::line::draw_line_segment_mut";
        if !grid && !owner.starts_with("image_hash::") && !owner.starts_with("compose::crop") {
            return Ok(None);
        }
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (path, args) {
            (
                "<std::ops::Range<usize> as std::iter::IntoIterator>::into_iter"
                | "<drawing::line::BresenhamLineIter as std::iter::IntoIterator>::into_iter"
                | "<impl IntoIterator<Item = bool> as std::iter::IntoIterator>::into_iter"
                | "<[f32] as std::convert::AsMut<[f32]>>::as_mut"
                | "core::slice::<impl [f32]>::iter"
                | "core::slice::<impl [f32]>::iter_mut"
                | "<std::slice::Iter<'_, f32> as std::iter::Iterator>::copied::<'_, f32>",
                [x],
            ) => x.clone(),
            ("<std::ops::Range<usize> as std::iter::Iterator>::next", [x]) => {
                format!("baMirRangeNext(mut mem, {x})")
            }
            ("<[T] as std::ops::Index<std::ops::Range<usize>>>::index", [x, r]) => {
                let seq = self.bind(load(x));
                format!("baMirIndex(mut mem, {seq}, {r}, 1)")
            }
            ("std::cmp::max::<u32>" | "<usize as std::cmp::Ord>::max", [x, y]) => {
                format!("if {x}.lo > {y}.lo {{ {x} }} else {{ {y} }}")
            }
            ("std::f32::<impl f32>::cos" | "std::f32::<impl f32>::sin", [x]) => {
                format!("baMirTrig({x}, {})", method == "cos")
            }
            (
                "image::ImageBuffer::<image::Luma<u8>, std::vec::Vec<<image::Luma<u8> as image::Pixel>::Subpixel>>::new",
                [w, h],
            ) => {
                let data = self.bind(format!(
                    "baMirRepeat(mut mem, baMirScalar(0), {w}.lo * {h}.lo)"
                ));
                format!("baMirGray(mut mem, {w}, {h}, {data})")
            }
            (s, [img, x, y, w, h])
                if grid && s.ends_with(" as image::GenericImage>::sub_image") =>
            {
                format!("baMirRecord(mut mem, 0, [{img}, {x}, {y}, {w}, {h}])")
            }
            (s, [x])
                if grid
                    && s.starts_with("<image::SubImage<&mut image::ImageBuffer")
                    && method == "deref_mut" =>
            {
                x.clone()
            }
            (
                "<I as image::GenericImageView>::dimensions"
                | "<C as drawing::canvas::Canvas>::dimensions",
                [x],
            ) if grid => format!("baMirGridSize(mut mem, {x})"),
            ("<C as drawing::canvas::Canvas>::draw_pixel", [ptr, x, y, pixel]) if grid => {
                format!("baMirGridPixel(mut mem, {ptr}, {x}.lo, {y}.lo, {pixel})")
            }
            ("<usize as std::convert::TryFrom<u32>>::try_from", [x]) => {
                format!("baMirRecord(mut mem, 0, [{x}])")
            }
            ("<(u32, u32) as std::cmp::PartialEq>::eq", [x, y]) => {
                format!("baMirGridEq(mem, {x}, {y})")
            }
            (
                "core::panicking::assert_failed::<u32, u32>"
                | "core::panicking::assert_failed::<(u32, u32), (u32, u32)>",
                _,
            ) => {
                self.lines.push("assert false".into());
                "baMirScalar(0)".into()
            }
            (s, [img])
                if s.starts_with("image::ImageBuffer::<image::Luma<f32>, ")
                    && method == "dimensions" =>
            {
                let img = self.bind(load(img));
                format!("baMirDimensions(mut mem, {img})")
            }
            (s, [img])
                if (s.starts_with("<image::ImageBuffer<image::Luma<f32>, ")
                    && matches!(method, "deref" | "deref_mut"))
                    || (s.starts_with("image::ImageBuffer::<image::Luma<f32>, ")
                        && method == "pixels") =>
            {
                format!("baMirSampleLoan(mem, baMirField({}, 4))", load(img))
            }
            (s, [img])
                if s.starts_with("image::ImageBuffer::<image::Luma<f32>, ") && method == "rows" =>
            {
                format!("baMirRows(mut mem, {img}, 1)")
            }
            ("<image::Luma<f32> as std::ops::Index<usize>>::index", [x, i]) => {
                let arr = self.bind(format!("mem.slots[baMirField({}, 0)]", load(x)));
                format!("baMirScalar(baMirField({arr}, {i}.lo))")
            }
            (s, [img])
                if s.starts_with("<std::borrow::Cow<'_, image::ImageBuffer<image::Luma<f32>")
                    && matches!(method, "as_ref" | "deref") =>
            {
                format!("baMirGrayRef(mem, {img})")
            }
            (s, [img])
                if s.starts_with("std::borrow::Cow::<'_, image::ImageBuffer<image::Luma<f32>")
                    && method == "into_owned" =>
            {
                format!("baMirGrayOwned(mut mem, {img})")
            }
            (s, [w, h, data])
                if s.starts_with("image::ImageBuffer::<image::Luma<f32>")
                    && method == "from_vec" =>
            {
                let img = self.bind(format!("baMirGray(mut mem, {w}, {h}, {data})"));
                format!("baMirSome(mut mem, {img})")
            }
            (s, [w, h, fun]) if s.starts_with("image::ImageBuffer::<") && method == "from_fn" => {
                self.signal_from_fn(params, w, h, fun)?
            }
            (s, [img, w, h, filter])
                if s.starts_with(
                    "image::imageops::resize::<image::ImageBuffer<image::Luma<f32>",
                ) =>
            {
                format!("baMirLanczos(mut mem, {img}, {w}, {h}, {filter})")
            }
            (s, [x])
                if method == "into_iter"
                    && (s.starts_with("<image::buffer::")
                        || s.starts_with("<std::iter::Zip<std::slice::IterMut<")) =>
            {
                x.clone()
            }
            (s, [x])
                if (s.starts_with("<image::buffer::Rows<") && method == "next")
                    || s == "<<impl IntoIterator<Item = bool> as std::iter::IntoIterator>::IntoIter as std::iter::Iterator>::next" =>
            {
                format!("baMirNextItem(mut mem, {x})")
            }
            (s, [x, f])
                if method == "map"
                    && (s.starts_with("<image::buffer::Pixels<")
                        || s.starts_with("<std::slice::Iter<'_, f32>")) =>
            {
                self.signal_map(params, x, f, s.starts_with("<image::buffer::Pixels<"))?
            }
            (s, [x])
                if method == "len" && s.starts_with("<std::iter::Map<image::buffer::Pixels<") =>
            {
                format!("baMirScalar({}.count)", load(x))
            }
            (s, [x])
                if method == "sum" && s.starts_with("<std::iter::Map<image::buffer::Pixels<") =>
            {
                format!("baMirGraySum(mem, {x})")
            }
            (s, [x, f])
                if method == "reduce"
                    && s.starts_with("<std::iter::Copied<std::slice::Iter<'_, f32>>") =>
            {
                let (name, env) = self.signal_closure(params, f)?;
                let sum = self.bind("baMirScalar(0)".into());
                let src = self.bind(load(x));
                self.lines.push(format!("if {x}.hi > 0 {{"));
                let val = self.bind(format!("mem.slots[{src}.first]"));
                let i = self.bind("1u64".into());
                self.lines.push(format!("while {i} < {x}.hi {{"));
                let rhs = self.bind(format!("mem.slots[{src}.first + {i}]"));
                self.lines.push(format!("{val} = {name}(mut mem, cx, {env}, {val}, {rhs})\n                {i} += 1\n                }}\n                {sum} = baMirSome(mut mem, {val})\n                }}"));
                sum
            }
            (s, [x, y]) if method == "zip" && s.starts_with("<std::slice::IterMut<'_, f32>") => {
                format!("baMirRecord(mut mem, 0, [{x}, {y}])")
            }
            (s, [x])
                if method == "next" && s.starts_with("<std::iter::Zip<std::slice::IterMut<") =>
            {
                format!("baMirZipSample(mut mem, {x})")
            }
            ("core::slice::<impl [f32]>::split_at_mut", [x, n]) => {
                format!("baMirSplitGray(mut mem, {x}, {n}.lo)")
            }
            ("std::vec::Vec::<f32>::with_capacity", [n]) => {
                format!("baMirGrayVec(mut mem, {n}.lo)")
            }
            ("std::vec::Vec::<f32>::len", [x]) => format!("baMirScalar({}.count)", load(x)),
            ("std::vec::Vec::<f32>::extend_from_slice", [x, y]) => {
                let src = self.bind(load(y));
                format!("baMirAppend(mut mem, {x}, {src})")
            }
            ("std::vec::from_elem::<f32>", [x, n]) => format!("baMirRepeat(mut mem, {x}, {n}.lo)"),
            ("<std::vec::Vec<f32> as std::ops::DerefMut>::deref_mut", [x]) => {
                format!("baMirSampleLoan(mem, {x}.lo)")
            }
            ("rustdct::DctPlanner::<f32>::new", [])
                if std::env::var_os("BA_VERIFIED_RUSTDCT").is_some() =>
            {
                "baMirScalar(0)".into()
            }
            ("rustdct::DctPlanner::<f32>::plan_dct2", [_, n]) => n.clone(),
            (s, [x])
                if s.starts_with("<std::sync::Arc<dyn rustdct::")
                    && matches!(method, "deref" | "as_ref") =>
            {
                x.clone()
            }
            (s, [x])
                if s.starts_with("<dyn rustdct::TransformType2And3<f32>")
                    && matches!(method, "get_scratch_len" | "len") =>
            {
                load(x)
            }
            (s, [plan, x, y])
                if s.starts_with("<dyn rustdct::TransformType2And3<f32>")
                    && method == "process_dct2_with_scratch"
                    && std::env::var_os("BA_VERIFIED_RUSTDCT").is_some() =>
            {
                format!("baMirDctRow(mut mem, {plan}, {x}, {y})")
            }
            _ => return Ok(None),
        };
        self.f.layout.insert(if grid { GRID } else { F32 });
        Ok(Some(expr))
    }
}
