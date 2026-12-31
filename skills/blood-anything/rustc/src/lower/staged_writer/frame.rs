//! Only concrete external frame constructors. Preserve caller information for
//! tracked dependency checks and lend the actual mutable pixels. In particular
//! a custom Into<Vec<_>> or an arbitrary DerefMut must never run on the host.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn gif_frame(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::Call(fun, [width, height, pixels, extra @ ..]) = e.kind else {
            return None;
        };
        let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let tcx = self.tcx;
        let output = self.check.expr_ty(e);
        if !matches!(fun.kind, E::Path(_))
            || tcx.def_path_str(output.ty_adt_def()?.did()) != "gif::Frame"
            || self.check.expr_ty(width) != tcx.types.u16
            || self.check.expr_ty(height) != tcx.types.u16
            || !self.check.expr_adjustments(width).is_empty()
            || !self.check.expr_adjustments(height).is_empty()
            || !self.check.expr_adjustments(e).is_empty()
        {
            return None;
        }
        primitive(tcx, e.hir_id, output, id, args.skip_binder())?;
        let slice = |ty: Ty<'tcx>, mode| matches!(ty.kind(),ty::Ref(_,inner,m) if *m==mode && matches!(inner.kind(),ty::Slice(u) if *u==tcx.types.u8));
        let vector = |ty: Ty<'tcx>| matches!(ty.kind(),ty::Adt(d,p) if tcx.is_diagnostic_item(sym::Vec,d.did())&&p.type_at(0)==tcx.types.u8);
        let method = tcx.item_name(id);
        let mutable = method.as_str() == "from_rgba_speed";
        let mut field = None;
        let mut copy = None;
        if mutable {
            let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = pixels.kind else {
                return None;
            };
            if !slice(self.check.expr_ty_adjusted(pixels), hir::Mutability::Mut)
                || !self.check.expr_adjustments(place).is_empty()
            {
                return None;
            }
            let ty = self.check.expr_ty(place);
            if vector(ty) {
                let E::MethodCall(_, data, [], _) = place.kind else {
                    return None;
                };
                let id = self.check.type_dependent_def_id(place.hir_id)?;
                if !matches!(
                    tcx.def_path_str(id).as_str(),
                    "std::borrow::ToOwned::to_owned" | "alloc::borrow::ToOwned::to_owned"
                ) || tcx.crate_name(id.krate).as_str() != "alloc"
                    || !slice(self.check.expr_ty(data), hir::Mutability::Not)
                    || self.expr_local(data).is_none()
                {
                    return None;
                }
                copy = Some(place);
            } else {
                let key = self.expr_local(place)?;
                let data = self.deref_vec_field(ty, true)?;
                field = Some(format!("{}.{data}", self.local_name(key)));
            }
        } else if !slice(self.check.expr_ty(pixels), hir::Mutability::Not)
            || self.expr_local(pixels).is_none()
            || !builtin_reborrow(self.check.expr_adjustments(pixels))
        {
            return None;
        }
        let suffix = match (method.as_str(), extra) {
            ("from_rgb_speed" | "from_rgba_speed", [speed])
                if self.check.expr_ty(speed) == tcx.types.i32
                    && self.check.expr_adjustments(speed).is_empty()
                    && matches!(speed.kind,E::Field(base,_) if self.parameter_index(base)==Some(0)) =>
            {
                ", speed: i32"
            }
            ("from_grayscale_with_alpha", []) => "",
            ("from_palette_pixels", [palette, transparent])
                if vector(self.check.expr_ty(palette))
                    && self.expr_local(palette).is_some()
                    && self.check.expr_adjustments(palette).is_empty()
                    && self
                        .program
                        .types
                        .option_payload(self.check.expr_ty(transparent))
                        == Some(tcx.types.u8)
                    && self.check.expr_adjustments(transparent).is_empty() =>
            {
                ", move palette: Vec<u8>, transparent: Option<u8>"
            }
            _ => return None,
        };
        let service = format!("BaWriter_{}", self.program.types.external_name(id));
        let mode = if mutable { "mut " } else { "" };
        let tracked = track_caller(tcx, id);
        if tracked {
            self.program.types.panic_location_used.set(true);
        }
        let caller = if tracked { ", caller: BaLocation" } else { "" };
        let frame = self.program.types.blood(output).ok()?;
        register(
            &self.program.types,
            &service,
            format!(
                "pub service {service} {{\n    fn invoke(width: u16, height: u16, {mode}pixels: [u8]{suffix}{caller}) -> {frame} from {{}};\n}}"
            ),
        )?;
        Some((|| {
            let mut steps = vec![];
            let mut values = vec![];
            for (dim, label) in [(width, "baWidth"), (height, "baHeight")] {
                let var = self.unique_local(label.into());
                steps.push(format!("let {var}: u16 = {}", self.expr(dim)?));
                values.push(var);
            }
            if let Some(place) = copy {
                let temp = self.unique_local("baPixels".into());
                steps.push(format!("let {temp}: Vec<u8> = {}", self.expr(place)?));
                values.push(format!("mut {temp}[..]"));
            } else if let Some(data) = field {
                values.push(format!("mut {data}[..]"));
            } else {
                values.push(self.expr(pixels)?);
            }
            for (i, arg) in extra.iter().enumerate() {
                let prefix = if extra.len() == 2 && i == 0 {
                    "move "
                } else {
                    ""
                };
                values.push(format!("{prefix}{}", self.expr(arg)?));
            }
            if tracked {
                values.push(self.caller_location(e.span)?);
            }
            self.effects.needs.insert(service.clone());
            steps.push(format!("{service}.invoke({})", values.join(", ")));
            Ok(block(&steps))
        })())
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // Collecting a byte range through |v| [v, ...] is eager and has no
    // user calls. Widen before iterating so that 255 is included safely.
    pub(super) fn repeated_bytes(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::MethodCall(_, map, [], _) = e.kind else {
            return None;
        };
        let E::MethodCall(_, range, [callback], _) = map.kind else {
            return None;
        };
        let E::Call(new, [lo, hi]) = range.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(new).kind() else {
            return None;
        };
        let ty::Adt(out, args) = *self.check.expr_ty(e).kind() else {
            return None;
        };
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
            return None;
        };
        let E::Array(parts) = body.value.kind else {
            return None;
        };
        if !self.iterator_method(e, "collect")
            || !self.iterator_method(map, "flat_map")
            || !self
                .tcx
                .is_lang_item(id, crate::LangItem::RangeInclusiveNew)
            || !self.tcx.is_diagnostic_item(sym::Vec, out.did())
            || args.type_at(0) != self.tcx.types.u8
            || ![lo, hi]
                .iter()
                .all(|v| matches!(v.kind, E::Lit(_)) && self.check.expr_ty(v) == self.tcx.types.u8)
            || !(1..=64).contains(&parts.len())
            || !parts.iter().all(|p| self.expr_local(p) == Some(key))
        {
            return None;
        }
        Some((|| {
            let from = self.unique_local("baByteFrom".into());
            let to = self.unique_local("baByteTo".into());
            let out = self.unique_local("baBytes".into());
            let index = self.unique_local("baByteAt".into());
            let writes = vec![format!("{out}.push({index}.to_u8())"); parts.len()];
            Ok(block(&[
                format!("let {from}: u8 = {}", self.expr(lo)?),
                format!("let {to}: u8 = {}", self.expr(hi)?),
                format!("let {out}: Vec<u8> = []"),
                format!(
                    "for {index} in {from}.to_u64()..({to}.to_u64() + 1) {}",
                    block(&writes)
                ),
                out,
            ]))
        })())
    }
}
