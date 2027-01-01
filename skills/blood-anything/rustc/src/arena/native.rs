//! Operations with a self-contained implementation in the arena ABI.
//! Unrecognised signatures keep the entire original host call graph.
use super::*;
use crate::lower::verified_definition;
use rustc_middle::ty::TypeVisitableExt;

type Candidate = Result<Option<String>, String>;

impl<'tcx> Emitter<'_, 'tcx> {
    fn layout(&mut self, layout: &'static str) {
        self.f.layout.insert(layout);
    }

    // FnOnce can call a closure taking &self by borrowing its environment
    // for the duration of the call. The branch must be lazy, including any
    // field access on the payload of a None.
    fn option_map(&mut self, closure: DefId, option: &str, fun: &str, method: &str) -> Candidate {
        let body = self.tcx.optimized_mir(closure);
        if body.arg_count != 2 {
            return Ok(None);
        }
        let name = self.local(closure)?;
        let env = if body.local_decls[mir::Local::from_usize(1)].ty.is_ref() {
            self.borrow_env(fun)
        } else {
            fun.to_owned()
        };
        let result = self.bind("baMirScalar(0)".into());
        self.lines.push(format!("if {option}.lo == 1 {{"));
        let val = self.bind(format!("mem.slots[baMirField({option}, 0)]"));
        let mapped = self.bind(format!("{name}(mut mem, cx, {env}, {val})"));
        let value = if method == "map" {
            format!("baMirSome(mut mem, {mapped})")
        } else {
            mapped
        };
        self.lines.push(format!("{result} = {value}"));
        self.lines.push("}".into());
        Ok(Some(result))
    }

    pub(super) fn borrow_env(&mut self, value: &str) -> String {
        let slot = self.bind("baMirAlloc(mut mem, 1)".to_owned());
        self.lines.push(format!("mem.slots[{slot}] = {value}"));
        format!("baMirScalar({slot})")
    }

    fn find(
        &mut self,
        id: DefId,
        receiver: Ty<'tcx>,
        closure: DefId,
        iter: &str,
        fun: &str,
    ) -> Candidate {
        let tcx = self.tcx;
        let Some(tr) = tcx.trait_of_assoc(id) else {
            return Ok(None);
        };
        if !tcx.is_lang_item(tr, crate::LangItem::Iterator)
            || receiver.has_non_region_param()
            || receiver.has_escaping_bound_vars()
        {
            return Ok(None);
        }
        let Some(next) = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|a| a.opt_name().is_some_and(|n| n.as_str() == "next"))
        else {
            return Ok(None);
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let Ok(Some(instance)) =
            ty::Instance::try_resolve(tcx, env, next.def_id, tcx.mk_args(&[receiver.into()]))
        else {
            return Ok(None);
        };
        if !instance.def_id().is_local()
            || !tcx.is_mir_available(instance.def_id())
            || tcx.optimized_mir(closure).arg_count != 2
            || tcx
                .optimized_mir(instance.def_id())
                .return_ty()
                .needs_drop(tcx, env)
        {
            return Ok(None);
        }
        let next = self.local(instance.def_id())?;
        let test = self.local(closure)?;
        let env = self.borrow_env(fun);
        let value = self.bind("baMirScalar(0)".into());
        self.lines.push("while true {".into());
        self.lines
            .push(format!("{value} = {next}(mut mem, cx, {iter})"));
        self.lines.push(format!("if {value}.lo == 0 {{ break }}"));
        let item = self.bind(format!("baMirScalar(baMirField({value}, 0))"));
        let found = self.bind(format!("{test}(mut mem, cx, {env}, {item})"));
        self.lines.push(format!("if {found}.lo != 0 {{ break }}"));
        self.lines.push("}".into());
        Ok(Some(value))
    }

    pub(super) fn builtin(
        &mut self,
        id: DefId,
        params: ty::GenericArgsRef<'tcx>,
        path: &str,
        args: &[String],
    ) -> Candidate {
        let tcx = self.tcx;
        let krate = tcx.crate_name(id.krate);
        let Some(method) = tcx.opt_item_name(id) else {
            return Ok(None);
        };
        let method = method.as_str();
        if self.fitting()
            && let Some(expr) = self.fit_call(params, path, method, args)?
        {
            return Ok(Some(expr));
        }
        if self.codec
            && let Some(expr) = self.sampling_call(params, path, method, args)?
        {
            return Ok(Some(expr));
        }
        if self.signals
            && let Some(expr) = self.signal_call(params, path, method, args)?
        {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.projection_call(path, args) {
            return Ok(Some(expr));
        }
        if self.pod_owner() {
            return self.pod_call(params, path, method, args);
        }
        if self.codec && self.tcx.def_path_str(self.id).contains("::as_cow_buf") {
            let expr = match (path, args) {
                (s, [selector, tuple])
                    if method == "call_once"
                        && s.starts_with("<impl FnOnce(&DynamicImage) -> ") =>
                {
                    let ptr = self.bind(format!("mem.slots[baMirField({tuple}, 0)]"));
                    if s.starts_with("<impl FnOnce(&DynamicImage) -> Option<") {
                        format!("baMirBorrowMask(mut mem, {ptr}, {selector}.lo)")
                    } else {
                        format!("baMirConvertMask(mut mem, {ptr}, {selector}.lo)")
                    }
                }
                (s, [x, _]) if method == "map" && s.ends_with("::Borrowed}>") => {
                    format!("baMirBorrowedCow(mut mem, {x})")
                }
                (s, [x, fun])
                    if method == "unwrap_or_else"
                        && s.starts_with("std::option::Option::<std::borrow::Cow<") =>
                {
                    let Some(ty) = params.types().last() else {
                        return Ok(None);
                    };
                    let ty::Closure(id, _) = *ty.kind() else {
                        return Ok(None);
                    };
                    let name = self.local(id)?;
                    format!(
                        "if {x}.lo == 1 {{ baMirUnwrap(mem, {x}, 1) }} else {{ {name}(mut mem, cx, {fun}) }}"
                    )
                }
                _ => return Ok(None),
            };
            self.f.layout.insert(codec::MASK);
            return Ok(Some(expr));
        }
        if let Some(expr) = self.codec_call(path, method, args)? {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.dither_call(path, method, args)? {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.view_operation(params, path, method, args)? {
            return Ok(Some(expr));
        }
        if id.is_local() || krate.as_str() == "image" {
            return self.image(id, path, method, args);
        }
        if let Some(expr) = self.pixels(id, params, path, method, args)? {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.pointer_call(id, path, method, args) {
            return Ok(Some(expr));
        }
        if !matches!(krate.as_str(), "core" | "alloc" | "std") {
            return Ok(None);
        }
        if let Some(expr) = self.format_call(path, args)? {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.shared_call(path, method, args)? {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.hook_call(path, method, args) {
            return Ok(Some(expr));
        }
        if let Some(expr) = self.reader_call(path, args) {
            return Ok(Some(expr));
        }
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (path, args) {
            (s,[x]) if s.starts_with("<std::result::Result<") && s.ends_with(" as std::ops::Try>::branch") => format!("baMirBranchResult(mut mem, {x})"),
            (s,[x]) if s.starts_with("<std::result::Result<") && s.ends_with(", error::ImageError> as std::ops::FromResidual<std::result::Result<!, error::ImageError>>>::from_residual") => x.clone(),
            ("<usize as std::convert::TryFrom<u64>>::try_from",[x]) if tcx.data_layout.pointer_size().bits()==64 =>
                format!("baMirRecord(mut mem, 0, [{x}])"),
            ("std::result::Result::<usize, std::num::TryFromIntError>::is_err",[x]) => format!("baMirBool({}.lo == 1)",load(x)),
            ("std::result::Result::<usize, std::num::TryFromIntError>::unwrap",[x]) => format!("baMirUnwrap(mem, {x}, 0)"),
            ("std::result::Result::<usize, std::num::TryFromIntError>::ok",[x]) => {
                let v=self.bind(x.clone());
                self.lines.push(format!("if {v}.lo == 0 {{ {v}.lo = 1 }} else {{ {v} = baMirScalar(0) }}"));
                v
            }
            ("<u64 as std::convert::From<u8>>::from",[x]) => x.clone(),
            ("core::num::<impl u64>::div_ceil", [a,b]) if self.tcx.crate_name(self.id.krate).as_str()=="image" && self.tcx.def_path_str(self.id).ends_with("ExtendedColorType::buffer_size") =>
                format!("baMirScalar({a}.lo / {b}.lo + (if {a}.lo % {b}.lo == 0 {{ 0u64 }} else {{ 1u64 }}))"),
            ("core::num::<impl u64>::saturating_mul",[x,y]) =>
                format!("baMirScalar(if {x}.lo != 0 && {y}.lo > 18446744073709551615u64 / {x}.lo {{ 18446744073709551615u64 }} else {{ {x}.lo * {y}.lo }})"),
            ("core::num::<impl u64>::saturating_add",[x,y]) =>
                format!("baMirScalar(if {y}.lo > 18446744073709551615u64 - {x}.lo {{ 18446744073709551615u64 }} else {{ {x}.lo + {y}.lo }})"),
            ("<std::option::Option<u32> as std::clone::Clone>::clone" | "<std::option::Option<u64> as std::clone::Clone>::clone", [x]) => {
                let value=self.bind(load(x));format!("baMirCopy(mut mem, {value})")
            }
            ("std::option::Option::<u64>::as_mut",[x])=>{
                let value=self.bind(load(x));format!("baMirOptionalRef(mut mem, {value})")
            }
            ("core::num::<impl usize>::checked_mul", [a, b])
                if tcx.data_layout.pointer_size().bits() == 64 =>
            {
                format!("baMirCheckedMul(mut mem, {a}.lo, {b}.lo)")
            }
            (
                "std::option::Option::<bool>::unwrap_or"
                | "std::option::Option::<std::io::Error>::unwrap_or",
                [x, y],
            ) => format!("if {x}.lo == 1 {{ mem.slots[baMirField({x}, 0)] }} else {{ {y} }}"),
            ("<Container as std::ops::Deref>::deref", [x]) if self.slice_container() => {
                self.layout("Container: channel slots or borrowed channel slice");
                format!("baMirSampleLoan(mem, {x}.lo)")
            }
            ("core::f32::<impl f32>::abs", [x]) => format!("baMirScalar({x}.lo & 2147483647u64)"),
            ("core::f32::<impl f32>::clamp", [x, a, b]) => format!("baMirClamp32({x}, {a}, {b})"),
            ("core::num::<impl usize>::saturating_sub", [x, y]) => {
                format!("baMirScalar(if {x}.lo >= {y}.lo {{ {x}.lo - {y}.lo }} else {{ 0u64 }})")
            }
            ("std::cmp::min::<u32>", [x, y]) => {
                format!("if {x}.lo < {y}.lo {{ {x} }} else {{ {y} }}")
            }
            (s, [x, y]) if s.starts_with("std::mem::swap::<") => {
                format!("baMirSwap(mut mem, {x}, {y})")
            }
            (
                "core::panicking::panic"
                | "core::panicking::panic_fmt"
                | "core::panicking::assert_failed::<usize, usize>",
                _,
            ) => {
                self.lines.push("assert false".into());
                "baMirScalar(0)".into()
            }
            ("std::fmt::Arguments::<'_>::from_str", [x]) => x.clone(),
            (
                "<bool as std::default::Default>::default"
                | "<u32 as std::default::Default>::default",
                [],
            ) => "baMirScalar(0)".into(),
            (s, [])
                if s.starts_with("<std::option::Option<")
                    && s.ends_with(" as std::default::Default>::default") =>
            {
                "baMirScalar(0)".into()
            }
            (s, [x])
                if s.starts_with("<std::sync::Arc<dyn ")
                    && s.ends_with(" as std::ops::Deref>::deref") =>
            {
                self.layout("Arc<dyn Fn> stores a fat reference");
                load(x)
            }
            (s, [x, _]) if s.starts_with("std::option::Option::<") && method == "expect" => {
                format!("baMirUnwrap(mem, {x}, 1)")
            }
            (s, [x]) if s.starts_with("std::option::Option::<") && method == "unwrap" => {
                format!("baMirUnwrap(mem, {x}, 1)")
            }
            (s, [x, y])
                if let Some(ty) = params.types().last()
                    && let ty::Closure(closure, _) = *ty.kind()
                    && closure.is_local()
                    && !ty.needs_drop(tcx, ty::TypingEnv::post_analysis(tcx, self.id)) =>
            {
                if s.starts_with("std::option::Option::<")
                    && matches!(method, "map" | "and_then" | "is_some_and")
                {
                    return self.option_map(closure, x, y, method);
                }
                if method == "ok_or_else"
                    && s.starts_with("std::option::Option::<")
                    && tcx.optimized_mir(closure).arg_count == 1
                {
                    let name = self.local(closure)?;
                    let fun = if tcx.optimized_mir(closure).local_decls[mir::Local::from_usize(1)]
                        .ty
                        .is_ref()
                    {
                        self.borrow_env(y)
                    } else {
                        y.clone()
                    };
                    let result = self.bind("baMirScalar(0)".into());
                    self.lines.push(format!("if {x}.lo == 1 {{"));
                    let payload = self.bind(format!("mem.slots[baMirField({x}, 0)]"));
                    self.lines
                        .push(format!("{result} = baMirRecord(mut mem, 0, [{payload}])"));
                    self.lines.push("} else {".into());
                    let err = self.bind(format!("{name}(mut mem, cx, {fun})"));
                    self.lines
                        .push(format!("{result} = baMirRecord(mut mem, 1, [{err}])"));
                    self.lines.push("}".into());
                    return Ok(Some(result));
                }
                if method == "find" {
                    return self.find(id, params.type_at(0), closure, x, y);
                }
                return Ok(None);
            }
            (s, [x, y])
                if s.starts_with("<[")
                    && s.ends_with(
                        " as std::ops::IndexMut<std::ops::RangeTo<usize>>>::index_mut",
                    ) =>
            {
                let seq = self.bind(load(x));
                let end = self.bind(format!("mem.slots[baMirField({y}, 0)].lo"));
                format!("baMirLoan(mut mem, {seq}, 0, {end})")
            }
            (s, [x, y])
                if s.starts_with("<std::vec::Vec<")
                    && s.ends_with(" as std::ops::Index<J>>::index") =>
            {
                self.layout("cx: SliceIndex kind 0..6");
                let seq = self.bind(load(x));
                format!("baMirIndex(mut mem, {seq}, {y}, cx)")
            }
            (s, [x]) if s.starts_with("std::collections::VecDeque::<") && method == "len" => {
                format!("baMirScalar({}.count)", load(x))
            }
            (s, [x, n])
                if s.starts_with("std::collections::VecDeque::<") && method == "get_mut" =>
            {
                let seq = self.bind(load(x));
                format!("baMirGet(mut mem, {seq}, {n}.lo)")
            }
            ("<std::iter::Fuse<I> as std::iter::Iterator>::by_ref", [x]) => x.clone(),
            ("<&mut std::iter::Fuse<I> as std::iter::Iterator>::take", [x, n]) => {
                format!("baMirWords({x}.lo, {n}.lo)")
            }
            (s, [x, y])
                if s.starts_with("<std::collections::VecDeque<")
                    && s.ends_with("::extend::<std::iter::Take<&mut std::iter::Fuse<I>>>") =>
            {
                self.layout("Fuse<I>: remaining finite values, VecDeque: ordered values");
                format!("baMirExtendTake(mut mem, {x}, {y})")
            }
            _ => return Ok(None),
        };
        Ok(Some(expr))
    }

    pub(super) fn slice_container(&self) -> bool {
        self.tcx.crate_name(self.id.krate).as_str() == "image"
            && self.tcx.def_path_str(self.id)
                == "images::buffer::ImageBuffer::<P, Container>::from_raw"
    }

    pub(super) fn arena_owned(&self, ty: Ty<'tcx>) -> bool {
        // Only these specializations carry no user-defined destructor.
        // Generic types with observable Drop must keep BaMirDrops.
        match ty.to_string().as_str() {
            "Container" => self.slice_container(),
            "images::flat::FlatSamples<Buffer>" => {
                self.tcx.crate_name(self.id.krate).as_str() == "image"
                    && self
                        .tcx
                        .def_path_str(self.id)
                        .starts_with("images::flat::FlatSamples::<Buffer>::into_view")
            }
            "std::result::Result<usize, std::io::Error>" => {
                self.tcx.crate_name(self.id.krate).as_str() == "image"
                    && self.tcx.def_path_str(self.id).ends_with("::read_exact_vec")
            }
            _ => false,
        }
    }

    fn image(&mut self, id: DefId, path: &str, method: &str, args: &[String]) -> Candidate {
        let tcx = self.tcx;
        let krate = tcx.crate_name(id.krate);
        if krate.as_str() != "image" {
            return Ok(None);
        }
        if !id.is_local() {
            let buffer = verified_definition(
                tcx,
                id,
                "BA_VERIFIED_IMAGE_BUFFER",
                "md5=5b3739d2524555e3f1866b44aa21d234",
                "sha256=7d6e7ce7adf420019321c2289ff9333f8c9a814c43a45e61eb501b39a700d341",
            );
            let view = verified_definition(
                tcx,
                id,
                "BA_VERIFIED_IMAGE_VIEW",
                "md5=3d10528ff4965576eca261f569d628d1",
                "sha256=a2defb55d7c3a1a6cab7e1dbed3463774509e96a4f5f74286c9401bb2d419f91",
            );
            if !(buffer && path.starts_with("image::ImageBuffer::<")
                || view && path.contains(" as image::GenericImageView>::"))
            {
                return Ok(None);
            }
            let Some(receiver) = args.first() else {
                return Ok(None);
            };
            self.layout("ImageBuffer: width, height, phantom, color, channels");
            let image = self.bind(format!("mem.slots[baMirAddress({receiver})]"));
            return Ok(match (method, args) {
                ("width", [_]) => Some(format!("mem.slots[baMirField({image}, 0)]")),
                ("height", [_]) => Some(format!("mem.slots[baMirField({image}, 1)]")),
                ("get_pixel" | "get_pixel_mut", [_, x, y]) if buffer => {
                    self.layout("cx: pixel channel count");
                    Some(format!("baMirPixel(mut mem, {image}, {x}.lo, {y}.lo, cx)"))
                }
                _ => None,
            });
        }
        match (path, args) {
            (
                "<impl GenericImageView as images::generic_image::GenericImageView>::dimensions",
                [x],
            ) => {
                self.layout("GenericImageView: width and height in fields 0 and 1");
                let image = self.bind(format!("mem.slots[baMirAddress({x})]"));
                Ok(Some(format!("baMirDimensions(mut mem, {image})")))
            }
            (
                "<O as traits::private::SealedPixelWithColorType>::layout"
                | "<Into as traits::private::SealedPixelWithColorType>::layout",
                [_],
            ) => {
                self.layout("cx: baMirColorContext");
                Ok(Some(
                    if path.starts_with("<Into ") {
                        "baMirScalar((cx / 4) % 4)"
                    } else {
                        "baMirScalar(cx % 4)"
                    }
                    .to_owned(),
                ))
            }
            (
                "<<P as traits::private::SealedPixelWithColorType>::TransformableSubpixel as traits::private::HelpDispatchTransform>::transform_on::<P>",
                [x, y],
            ) => {
                let Some(tr) = tcx.trait_of_assoc(id) else {
                    return Ok(None);
                };
                let mut targets = BTreeMap::new();
                for imp in tcx.all_impls(tr) {
                    let ty = tcx
                        .impl_trait_ref(imp)
                        .instantiate_identity()
                        .skip_normalization()
                        .self_ty();
                    let index = match ty {
                        t if t == tcx.types.u8 => 0,
                        t if t == tcx.types.u16 => 1,
                        t if t == tcx.types.f32 => 2,
                        _ => return Ok(None),
                    };
                    let Some(&target) = tcx.impl_item_implementor_ids(imp).get(&id) else {
                        return Ok(None);
                    };
                    targets.insert(index, self.local(target)?);
                }
                if targets.len() != 3 {
                    return Ok(None);
                }
                self.layout("cx: baMirColorContext");
                let mut code = "match cx / 16 { ".to_owned();
                for (i, name) in targets {
                    code.push_str(&format!("{i} => {name}(mut mem, cx, {x}, {y}), "));
                }
                code.push_str("_ => { assert false }, }");
                Ok(Some(code))
            }
            _ => Ok(None),
        }
    }
}
