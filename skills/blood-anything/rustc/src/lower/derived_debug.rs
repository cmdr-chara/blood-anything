use super::*;

mod mutable_chunks;

impl<'tcx> Lower<'_, 'tcx> {
    // Erasing a standard Debug implementation must not erase evaluation of
    // the field itself. Admit only direct shared projections of the receiver.
    pub(super) fn builtin_debug_field(&self, expr: &'tcx Expr<'tcx>, owner: DefId) -> bool {
        let E::Field(base, _) = expr.kind else { return false };
        let tcx = self.tcx;
        let types = &self.program.types;
        if tcx.hir_enclosing_body_owner(expr.hir_id).to_def_id() != self.id
            || self.check.expr_ty(expr).ty_adt_def().map(|def| def.did()) != Some(owner)
            || !types.debug_impl(self.id)
            || !types.debug_struct_field(&self.check, expr)
        {
            return false;
        }
        let mut root = base;
        while let E::Field(parent, _) = root.kind {
            if !Self::builtin_read(&self.check, root) || self.check.expr_ty(root).is_ref() {
                return false;
            }
            root = parent;
        }
        if !Self::builtin_read(&self.check, root)
            || !matches!(self.check.expr_ty(root).kind(), ty::Ref(_, _, hir::Mutability::Not))
            || self.expr_local(root).and_then(|id| self.origins.get(&id)) != Some(&0)
        {
            return false;
        }
        let Some(debug) = tcx.get_diagnostic_item(sym::Debug) else { return false };
        let Some(fmt) = tcx.associated_items(debug).in_definition_order()
            .find(|item| item.name().as_str() == "fmt") else { return false };
        let args = tcx.mk_args(&[self.check.expr_ty(expr).into()]);
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        matches!(ty::Instance::try_resolve(tcx, env, fmt.def_id, args),
            Ok(Some(implementation)) if implementation.def_id().krate == owner.krate)
    }

    // Rust type names include paths and generic arguments that Blood names
    // can erase. Bind the witness only to a direct receiver type argument.
    pub(super) fn fmt_type_name(&mut self, owner: Ty<'tcx>) -> Result<Option<String>, String> {
        if self.program.functions[&self.key].display_fmt
            && matches!(owner.kind(), ty::Param(_))
            && let ty::Ref(_, record, hir::Mutability::Not) =
                *normalized_signature(self.tcx, self.key)?.inputs().first().ok_or("format receiver")?.kind()
            && let ty::Adt(_, params) = *record.kind()
            && params.types().any(|ty| ty == owner)
        {
            let parameter = self.ty(owner)?;
            let name = "BaRustTypeName";
            self.method_witnesses.push((rustc_span::Symbol::intern(name), self.tcx.mk_args(&[owner.into()])));
            self.program.types.witness_declarations.borrow_mut().insert(
                name.into(), format!("pub trait {name} {{ fn rust_type_name() -> str }}"),
            );
            return Ok(Some(format!("{name}.rust_type_name<{parameter}>()")));
        }
        Ok(None)
    }

    // Only inspect an existing place. A RefCell with a writer or a saturated
    // reader count formats a placeholder without touching its payload.
    pub(super) fn fmt_debug_cell(
        &mut self,
        buf: &str,
        arg: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
        def: DefId,
        inner: Ty<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let tcx = self.tcx;
        let debug = tcx.get_diagnostic_item(sym::Debug).ok_or("no Debug")?;
        let fmt = tcx.associated_items(debug).in_definition_order()
            .find(|item| item.name().as_str() == "fmt").ok_or("no fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let E::Field(base, _) = arg.kind else {
            return Err("expected direct cell field".into());
        };
        if self.expr_local(base).is_none()
            || self.check.expr_adjustments(base).iter().any(|adj| {
                matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
            })
            || !ty::Instance::try_resolve(tcx, env, fmt.def_id, tcx.mk_args(&[ty.into()]))
                .ok().flatten().is_some_and(|i| i.def_id().krate == debug.krate)
        {
            return Err("unproven cell Debug".into());
        }
        let value = self.expr(arg)?;
        if tcx.is_diagnostic_item(sym::Cell, def) {
            if !inner.is_primitive() || self.ty(ty)? != self.ty(inner)? {
                return Err("unsupported Cell representation".into());
            }
            lines.push(format!("{buf}.push(\"Cell {{ value: \")"));
            self.fmt_debug_push_typed(buf, inner, value, lines)?;
        } else {
            let field = |owner: Ty<'tcx>, name: &str| {
                let ty::Adt(def, args) = *owner.kind() else { return None };
                def.non_enum_variant().fields.iter().find(|f| f.name.as_str() == name)
                    .map(|f| f.ty(tcx, args).skip_normalization())
            };
            let borrow = field(ty, "borrow").ok_or("missing RefCell borrow flag")?;
            let cell = field(ty, "value").ok_or("missing RefCell value")?;
            if tcx.data_layout.pointer_size().bits() != 64
                || !matches!(*borrow.kind(), ty::Adt(def, args)
                    if tcx.is_diagnostic_item(sym::Cell, def.did()) && args.type_at(0) == tcx.types.isize)
                || !cell.ty_adt_def().is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::UnsafeCell))
                || field(cell, "value") != Some(inner)
            {
                return Err("unsupported RefCell layout".into());
            }
            lines.push(format!("{buf}.push(\"RefCell {{ value: \")"));
            lines.push(format!("if ({value}).borrow < 0i64 || ({value}).borrow == 9223372036854775807i64 {{"));
            lines.push(format!("{buf}.push(\"<borrowed>\")"));
            lines.push("} else {".into());
            self.fmt_debug_push_typed(buf, inner, format!("({value}).value.value"), lines)?;
            lines.push("}".into());
        }
        lines.push(format!("{buf}.push(\" }}\")"));
        Ok(())
    }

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

    // A caller predicate on the whole adapter can hide its impl from
    // instance resolution. Invert only a unique, final core derive over
    // the adapter's own parameters, walking its actual Debug predicates.
    fn adapter_debug_impl(&self, ty: Ty<'tcx>, tr: DefId) -> Option<DefId> {
        let tcx = self.tcx;
        crate::types::std_iter_adaptor(tcx, ty)?;
        let def = ty.ty_adt_def()?;
        if def.did().krate != tr.krate {
            return None;
        }
        let mut candidates = tcx.all_impls(tr).filter(|&imp| {
            let pattern = tcx.type_of(imp).instantiate_identity().skip_normalization();
            pattern.ty_adt_def() == Some(def)
        });
        let imp = candidates.next()?;
        if candidates.next().is_some()
            || tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
            || !tcx.defaultness(imp).is_final()
            || !self.builtin_debug_derive(imp, tr)
        {
            return None;
        }
        let pattern = tcx.type_of(imp).instantiate_identity().skip_normalization();
        let ty::Adt(_, args) = pattern.kind() else { return None };
        (args.len() == tcx.generics_of(imp).count()
            && args.iter().enumerate().all(|(index, arg)| {
                matches!(arg.as_type().map(|t| t.kind()), Some(ty::Param(p)) if p.index as usize == index)
            })).then_some(imp)
    }

    pub(super) fn adapter_debug_bound(&self, target: Ty<'tcx>, debug: DefId) -> bool {
        let tcx = self.tcx;
        let mut pending = Vec::new();
        for clause in tcx.param_env(self.id).caller_bounds() {
            if let Some(bound) = clause.as_trait_clause().and_then(|b| b.no_bound_vars())
                && bound.def_id() == debug
                && bound.polarity == ty::ClausePolarity::Positive
                && crate::types::std_iter_adaptor(tcx, bound.self_ty()).is_some()
            {
                pending.push(bound.self_ty());
            }
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let mut seen = std::collections::HashSet::new();
        while let Some(adapter) = pending.pop() {
            if !seen.insert(adapter) {
                continue;
            }
            let Some(imp) = self.adapter_debug_impl(adapter, debug) else { continue };
            if adapter == target {
                return true;
            }
            let ty::Adt(_, args) = *adapter.kind() else { continue };
            for clause in tcx.param_env(imp).caller_bounds() {
                let Some(bound) = clause.as_trait_clause().and_then(|b| b.no_bound_vars()) else { continue };
                if bound.def_id() != debug || bound.polarity != ty::ClausePolarity::Positive {
                    continue;
                }
                let raw = ty::EarlyBinder::bind(tcx, bound.self_ty()).instantiate(tcx, args);
                let Ok(required) = tcx.try_normalize_erasing_regions(env, raw) else { continue };
                if required == target {
                    return true;
                }
                if args.iter().any(|arg| arg.as_type() == Some(required)) {
                    pending.push(required);
                }
            }
        }
        false
    }

    // Debug for slice::Iter uses the remaining slice. The snapshot stores
    // both cursors, so neither consumed prefix nor suffix is visible.
    pub(super) fn fmt_debug_slice_iter(
        &mut self,
        buf: &str,
        name: &str,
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
        lines.push(format!("{buf}.push(\"{name}(\")"));
        self.fmt_debug_push_sequence(buf, element, remaining, lines)?;
        lines.push(format!("{buf}.push(\")\")"));
        Ok(())
    }

    // A local wrapper instantiated with an adapter cannot pass that adapter
    // to a generic Debug witness. Inspect its derived fields in place too.
    pub(super) fn debug_adapter_view(&self, ty: Ty<'tcx>) -> bool {
        let adapter = |arg| crate::types::std_iter_adaptor(self.tcx, arg).is_some();
        if adapter(ty) {
            return true;
        }
        let ty::Adt(def, args) = *ty.kind() else { return false };
        if crate::types::parallel_slice_cursor(self.tcx, def.did()).is_some() {
            return true;
        }
        if !def.did().is_local() || !def.is_struct() || !args.types().any(adapter)
            || self.program.types.is_partial_view(ty)
        {
            return false;
        }
        // Inspect the field declarations before substitution. Each descent
        // must reach a type argument or its iterator item, never a recursive
        // wrapper. The shape check below also verifies the substituted fields.
        def.non_enum_variant().fields.iter().all(|field| {
            let declared = self.tcx.type_of(field.did).instantiate_identity().skip_normalization();
            let payload = self.program.types.option_payload(declared).unwrap_or(declared);
            matches!(payload.kind(), ty::Param(_))
                || matches!(payload.kind(), ty::Alias(_, alias)
                    if matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
                        if self.tcx.is_diagnostic_item(sym::IteratorItem, def_id))
                    && matches!(alias.args.type_at(0).kind(), ty::Param(_)))
        })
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
        match ty::Instance::try_resolve(tcx, env, fmt.def_id, tcx.mk_args(&[ty.into()])).ok()? {
            Some(instance) => {
                if (instance.def_id().is_local() && !self.debug_adapter_view(ty))
                    || !self.builtin_debug_derive(tcx.impl_of_assoc(instance.def_id())?, tr)
                {
                    return None;
                }
            }
            None => {
                self.adapter_debug_impl(ty, tr)?;
                if !self.adapter_debug_bound(ty, tr) {
                    return None;
                }
            }
        }
        // The adapter representation exposes its fields in place, including
        // the optional inner iterator of Fuse. Formatting must not invoke
        // Clone on the iterator or require a Clone bound on its item type.
        let by_view = self.debug_adapter_view(ty);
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
            let raw = tcx.type_of(field.did).instantiate(tcx, args);
            let field_ty = if by_view {
                tcx.try_normalize_erasing_regions(env, raw).ok()?
            } else {
                raw.skip_normalization()
            };
            if by_view && def.did().is_local() {
                let payload = self.program.types.option_payload(field_ty).unwrap_or(field_ty);
                if !matches!(payload.kind(), ty::Param(_) | ty::Alias(..))
                    && crate::types::std_iter_adaptor(tcx, payload).is_none()
                    && !payload.is_primitive()
                {
                    return None;
                }
            }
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
        let by_view = self.debug_adapter_view(ty);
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
