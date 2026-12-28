use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    // A bound such as Wrapper<I>: Debug can hide the implementation from
    // instance selection. Only the built-in derive makes every field read
    // through a shared reference with no user-defined builder operations.
    pub(super) fn local_derived_debug(&self, ty: Ty<'tcx>) -> Option<(DefId, ty::GenericArgsRef<'tcx>)> {
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::Debug)?;
        let fmt = tcx.associated_items(tr).in_definition_order()
            .find(|item| item.name().as_str() == "fmt")?;
        let (method, args) = self.bound_struct_method(ty, fmt.def_id)?;
        let implementation = tcx.impl_of_assoc(method)?;
        self.builtin_debug_derive(implementation, tr).then_some((method, args))
    }

    fn builtin_debug_derive(&self, implementation: DefId, tr: DefId) -> bool {
        let tcx = self.tcx;
        let expansion = tcx.def_span(implementation).ctxt().outer_expn_data();
        tcx.is_automatically_derived(implementation)
            && matches!(expansion.kind, rustc_span::hygiene::ExpnKind::Macro(
                rustc_span::hygiene::MacroKind::Derive, sym::Debug))
            && expansion.macro_def_id.is_some_and(|id| id.krate == tr.krate)
    }

    // Debug for slice::Iter uses the remaining slice. The snapshot stores
    // both cursors, so neither consumed prefix nor suffix is visible.
    pub(super) fn fmt_debug_slice_iter(
        &mut self,
        buf: &str,
        element: ty::Ty<'tcx>,
        value: String,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        // A generic Debug witness reads the indexed place directly. No
        // element snapshot or Clone is needed to format the remaining view.
        if !matches!(element.kind(), ty::Param(_))
            && !self.program.types.inert_snapshot_element(element)
        {
            return Err("fmt debug slice iterator element".into());
        }
        let iter = self.unique_local("baDebugIter".into());
        let remaining = self.unique_local("baDebugRemaining".into());
        lines.push(format!("let {iter} = {value}"));
        lines.push(format!("let {remaining} = {iter}.0[{iter}.1.0..{iter}.1.1]"));
        lines.push(format!("{buf}.push(\"Iter(\")"));
        self.fmt_debug_push_sequence(buf, element, remaining, lines)?;
        lines.push(format!("{buf}.push(\")\")"));
        Ok(())
    }

    // An automatically derived Debug implementation has semantics fixed by
    // the derive expansion: for a struct it is debug_struct/debug_tuple over
    // every field in declaration order. Borrow generic adapter fields in
    // place. Other external records need an inert structural snapshot.
    pub(super) fn fmt_debug_derived_struct_shape(
        &self,
        ty: ty::Ty<'tcx>,
    ) -> Option<(String, bool, Vec<(String, ty::Ty<'tcx>)>)> {
        let ty::Adt(def, args) = *ty.kind() else {
            return None;
        };
        if !def.is_struct() {
            return None;
        }
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::Debug)?;
        let fmt = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.name().as_str() == "fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, tcx.mk_args(&[ty.into()]))
            .ok()
            .flatten()?;
        if instance.def_id().is_local() {
            return None;
        }
        let implementation = tcx.impl_of_assoc(instance.def_id())?;
        if !self.builtin_debug_derive(implementation, tr) {
            return None;
        }
        // The adapter representation exposes its fields in place, including
        // the optional inner iterator of Fuse. Formatting must not invoke
        // Clone on the iterator or require a Clone bound on its item type.
        let by_view = crate::types::std_iter_adaptor(tcx, ty).is_some();
        let observable_copy = |ty: ty::Ty<'tcx>| {
            !ty.is_freeze(tcx, env)
                || !self.program.types.cloneable_data(ty)
                || self.program.types.handwritten_clone_data(ty)
        };
        if !by_view && observable_copy(ty) {
            return None;
        }
        let variant = def.non_enum_variant();
        let tuple = variant.fields.iter().any(|field| {
            field
                .name
                .as_str()
                .starts_with(|c: char| c.is_ascii_digit())
        });
        let mut fields = Vec::new();
        for field in &variant.fields {
            let field_ty = tcx
                .type_of(field.did)
                .instantiate(tcx, args)
                .skip_normalization();
            if !by_view && observable_copy(field_ty) {
                return None;
            }
            fields.push((ident(field.name), field_ty));
        }
        Some((tcx.item_name(def.did()).as_str().to_string(), tuple, fields))
    }

    pub(super) fn fmt_debug_push_derived_struct(
        &mut self,
        buf: &str,
        ty: ty::Ty<'tcx>,
        value: String,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some((type_name, tuple, fields)) = self.fmt_debug_derived_struct_shape(ty) else {
            return Ok(false);
        };
        let by_view = crate::types::std_iter_adaptor(self.tcx, ty).is_some();
        let bind = if by_view {
            value
        } else {
            let bind = self.unique_local(format!("baFmtDer{}", lines.len()));
            lines.push(format!("let {bind} = {value}.clone()"));
            bind
        };
        if fields.is_empty() {
            lines.push(format!("{buf}.push(\"{}\")", Self::fmt_escape(&type_name)));
            return Ok(true);
        }
        let open = if tuple {
            format!("{type_name}(")
        } else {
            format!("{type_name} {{ ")
        };
        lines.push(format!("{buf}.push(\"{}\")", Self::fmt_escape(&open)));
        for (index, (field_name, field_ty)) in fields.iter().enumerate() {
            if index > 0 {
                lines.push(format!("{buf}.push(\", \")"));
            }
            if !tuple {
                lines.push(format!(
                    "{buf}.push(\"{}\")",
                    Self::fmt_escape(&format!("{}: ", field_name.trim_start_matches("r#")))
                ));
            }
            let mut field = format!("{bind}.{field_name}");
            if field_name == "v"
                && let Some(def) = ty.ty_adt_def()
                && crate::types::is_chunks_exact(self.tcx, def.did())
            {
                field = format!("{field}[{bind}.front..{bind}.back]");
            } else if !by_view {
                field.push_str(".clone()");
            }
            self.fmt_debug_push_typed(buf, *field_ty, field, lines)?;
        }
        let close = if tuple { ")" } else { " }" };
        lines.push(format!("{buf}.push(\"{close}\")"));
        Ok(true)
    }
}
