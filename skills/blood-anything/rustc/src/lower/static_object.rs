//! Static operations taking an exclusive object and a disjoint output slice.
//! Blood cannot quantify a method over the object implementation. For a
//! private trait with a closed set of impls, use a zero-argument witness to
//! select the translated concrete body, retaining both loans at the call site.
use super::*;
use crate::program::{builtin_reborrow, mutable_object_field};
use crate::types::trait_name;

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn static_object(
        &mut self,
        e: &'tcx Expr<'tcx>,
        owner: DefId,
        method: DefId,
        site: ty::GenericArgsRef<'tcx>,
        args: &[&'tcx Expr<'tcx>],
        capture: bool,
    ) -> Code {
        let tcx = self.tcx;
        let [first, buf, rest @ ..] = args else {
            return Err("object inputs".into());
        };
        let (principal, object, place) =
            mutable_object_field(&self.check, first).ok_or("object place")?;
        let caller = &self.program.functions[&self.key];
        let unsupported = "open static object dispatch";
        let ty::Param(param) = *site.type_at(0).kind() else {
            return Err(unsupported.into());
        };
        let sig = tcx.fn_sig(method).instantiate_identity().skip_binder();
        let (ok, error) = result_parts(tcx, self.check.expr_ty(e)).ok_or(unsupported)?;
        let name = "baImplOrdinal";
        if !self.key.is_original()
            || tcx
                .effective_visibilities(())
                .is_exported(owner.expect_local())
            || tcx.trait_is_auto(owner)
            || site.len() != 1
            || tcx.generics_of(method).count() != 1
            || tcx.trait_of_assoc(method) != Some(owner)
            || tcx.associated_item(method).is_method()
            || !sig.safety().is_safe()
            || sig.inputs().iter().any(|ty| ty.has_non_region_param())
            || sig.output().has_non_region_param()
            || !ok.is_unit()
            || self.program.types.borrowed(error)
            || !caller.traits.contains(&(owner, param.index))
            || !caller.traits.contains(&(principal, object.index))
            || tcx
                .associated_items(owner)
                .in_definition_order()
                .any(|it| it.name().as_str() == name)
            || !self.local_field_place(place)
            || matches!(place.kind, E::Field(base, _) if self.program.types.is_partial_view(self.check.expr_ty(base).peel_refs()))
            || self.origin(first).is_none()
            || self.origin(buf).is_none()
            || self.origin(first) == self.origin(buf)
            || !self.local_field_place(buf)
            || !matches!(buf.kind, E::Path(_))
            || !builtin_reborrow(self.check.expr_adjustments(buf))
            || !matches!(*self.check.expr_ty(buf).kind(), ty::Ref(_, t, hir::Mutability::Mut)
                if matches!(t.kind(), ty::Slice(u) if *u == tcx.types.u8))
            || self.check.expr_ty(buf) != self.check.expr_ty_adjusted(buf)
        {
            return Err(unsupported.into());
        }
        let impls = self
            .program
            .types
            .all_trait_impls
            .get(&owner)
            .ok_or(unsupported)?;
        if impls.is_empty() || impls.len() != tcx.all_impls(owner).count() {
            return Err(unsupported.into());
        }
        let mut lines = Vec::new();
        let mut values = vec![
            format!("mut {}", self.expr(place)?),
            format!("mut {}", self.expr(buf)?),
        ];
        // Scalar arguments evaluate once, in source order. The first two
        // places are fixed, disjoint loans already checked by rustc.
        for (i, arg) in rest.iter().enumerate() {
            let ty = self.check.expr_ty(arg);
            if !ty.is_integral() || wide_int(ty) || !self.check.expr_adjustments(arg).is_empty() {
                return Err("non-scalar object argument".into());
            }
            let value = self.unique_local(format!("baScalar{i}"));
            lines.push(format!(
                "let {value}: {} = {}",
                self.ty(ty)?,
                self.expr(arg)?
            ));
            values.push(value);
        }
        let mut arms = Vec::new();
        let env = ty::TypingEnv::fully_monomorphized();
        for (index, &imp) in impls.iter().enumerate() {
            if !imp.is_local()
                || tcx.generics_of(imp).count() != 0
                || tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
            {
                return Err(unsupported.into());
            }
            let ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
            let id = *tcx
                .impl_item_implementor_ids(imp)
                .get(&method)
                .ok_or(unsupported)?;
            let instance = ty::Instance::try_resolve(tcx, env, method, tcx.mk_args(&[ty.into()]))
                .ok()
                .flatten()
                .ok_or(unsupported)?;
            if !matches!(instance.def, ty::InstanceKind::Item(target) if target == id)
                || !instance.args.is_empty()
                || track_caller(tcx, id)
            {
                return Err(unsupported.into());
            }
            let key = Key::original(id);
            let f = self.program.functions.get(&key).ok_or(unsupported)?;
            if f.error.is_none()
                || f.error_value
                || (!capture && caller.error != f.error)
                || f.params.len() != args.len()
                || !f.effects.mutable.contains(&1)
                || f.params[1..]
                    .iter()
                    .zip(&args[1..])
                    .any(|((_, expected), arg)| {
                        self.program
                            .types
                            .signature_type(self.check.expr_ty_adjusted(arg))
                            .as_ref()
                            != Ok(expected)
                    })
            {
                return Err("static object result or signature".into());
            }
            let mut actuals = values.clone();
            let generic = if f.params[0].1 == "BaObject0"
                && f.object_names.get(&principal) == Some(&f.params[0].1)
                && f.generics == [format!("BaObject0: {}", trait_name(tcx, principal))]
                && f.effects.mutable.contains(&0)
            {
                format!("<{}>", type_param_name(object.name, object.index))
            } else if f.params[0].1 == "()"
                && f.generics.is_empty()
                && f.virtual_calls.is_empty()
                && f.mutable_virtual_calls.is_empty()
                && !f.effects.mutable.contains(&0)
            {
                // A never-used object (for example an unreachable arm).
                actuals[0] = "()".into();
                String::new()
            } else {
                return Err("static object implementation".into());
            };
            let start = self.calls.len();
            self.calls.push(Call {
                target: key,
                handles_error: false,
                origins: args.iter().map(|arg| self.origin(arg)).collect(),
            });
            let mut call = format!("{}{generic}({})?", f.name, actuals.join(", "));
            if capture {
                let captured = self.capture_invocation(start, call)?;
                call = self.normalize_capture(captured, self.ty(self.check.expr_ty(e))?)?;
            }
            arms.push(format!("{index}u32 => {call}"));
        }
        self.operations.push(Operation {
            owner,
            method,
            name: name.into(),
            declaration: format!("fn {name}() -> u32"),
            result: "u32".into(),
            arg_count: 0,
            fallible: false,
            error_value: false,
            constant: true,
            projection: None,
            method_types: Vec::new(),
            nested_witness: None,
            witness: Some(Witness::ImplOrdinal(impls.clone())),
            byte_buffer_args: Vec::new(),
        });
        lines.push(format!(
            "match {}.{name}<{}>() {{ {}, _ => {{ assert false }} }}",
            trait_name(tcx, owner),
            type_param_name(param.name, param.index),
            arms.join(", ")
        ));
        Ok(block(&lines))
    }
}
