//! Verified image 0.25.9 open on a Unix Path. The provider owns any
//! decoder error until the panic unwinds. Only its discriminant is needed
//! when the Rust handler ignores the error and immediately panics.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    fn open_path_view(&self, value: &Expr<'tcx>) -> bool {
        let E::MethodCall(_, source, [], _) = value.kind else {
            return false;
        };
        let Some(method) = self.check.type_dependent_def_id(value.hir_id) else {
            return false;
        };
        self.tcx
            .trait_of_assoc(method)
            .is_some_and(|owner| self.tcx.is_diagnostic_item(sym::AsRef, owner))
            && self.tcx.item_name(method).as_str() == "as_ref"
            && matches!(self.check.expr_ty(source).kind(), ty::Param(_))
            && matches!(*self.check.expr_ty(value).kind(), ty::Ref(_, t, hir::Mutability::Not)
                if t.ty_adt_def().is_some_and(|d| crate::types::is_std_path(self.tcx, d.did())))
            && self.check.expr_adjustments(value).is_empty()
            && crate::program::builtin_reborrow(self.check.expr_adjustments(source))
            && self.parameter_index(source).is_some()
    }

    pub(super) fn image_open_failure(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let E::Call(fun, [path]) = receiver.kind else {
            return Ok(None);
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        if id.is_local()
            || !matches!(fun.kind, E::Path(_))
            || tcx.def_kind(id) != DefKind::Fn
            || tcx.crate_name(id.krate).as_str() != "image"
            || tcx.item_name(id).as_str() != "open"
            || !verified_definition(
                tcx,
                id,
                "BA_VERIFIED_IMAGE",
                "md5=0495a541c513f5c8a569c8eed07464d1",
                "sha256=66001e5af9d022f5f73242405b62d44f6ec68805b2c9a417c83a954b697eb26f",
            )
        {
            return Ok(None);
        }
        let Some((image, error)) = result_parts(tcx, self.check.expr_ty(receiver)) else {
            return Ok(None);
        };
        if !tcx
            .sess
            .target
            .options
            .families
            .iter()
            .any(|family| family == "unix")
            || !self.open_path_view(path)
            || ![(image, "DynamicImage"), (error, "ImageError")]
                .iter()
                .all(|(ty, name)| {
                    ty.ty_adt_def().is_some_and(|d| {
                        d.did().krate == id.krate && tcx.item_name(d.did()).as_str() == *name
                    })
                })
            || self.program.types.is_partial_view(image)
        {
            return Err("unproven image open path".into());
        }
        let E::Closure(closure) = callback.kind else {
            return Err("image open error handler".into());
        };
        let body = tcx.hir_body(closure.body);
        // Some panic expansions put the divergent call in statement
        // position. No earlier statement or trailing expression may be lost.
        let mut panic = crate::program::strip_trivial_hir(body.value);
        while let E::Block(block, None) = panic.kind
            && let ([statement], None) = (block.stmts, block.expr)
            && let StmtKind::Semi(inner) = statement.kind
        {
            panic = crate::program::strip_trivial_hir(inner);
        }
        if !matches!(body.params, [arg] if matches!(arg.pat.kind, PatKind::Wild))
            || tcx
                .closure_captures(closure.def_id)
                .iter()
                .any(|c| !c.is_by_ref())
        {
            return Err("observable image open error".into());
        }
        let E::Call(trap, [message]) = panic.kind else {
            return Err("image open requires a direct panic".into());
        };
        if !matches!(trap.kind, E::Path(_))
            || !matches!(*self.check.expr_ty(trap).kind(), ty::FnDef(method, _)
                if tcx.is_lang_item(method, crate::LangItem::PanicFmt))
        {
            return Err("image open requires panic_fmt".into());
        }
        let (_, constructors, inputs) = self
            .fmt_parse_write(message)
            .ok_or("image open panic arguments")?;
        if inputs
            .values
            .iter()
            .any(|value| !self.open_path_view(value))
            || constructors.iter().any(|ctor| *ctor != FmtCtor::Debug)
        {
            return Err("observable image open panic arguments".into());
        }

        let image_ty = self.ty(image)?;
        let service = "BaImageOpen";
        if self.program.global_names.contains(service) {
            return Err("conflicting image open providers".into());
        }
        let declaration =
            format!("pub service {service} {{\n    fn open(path: [u8]) -> Option<{image_ty}>;\n}}");
        let source = self.unique_local("baImagePath".into());
        let loaded = self.unique_local("baOpened".into());
        let value = self.unique_local("baImageValue".into());
        let path = self.expr(path)?;
        let mut failure = Vec::new();
        // Keep the separate AsRef dispatches on the failure path. Only
        // formatting a standard Path is inert, not evaluating its argument.
        for input in inputs.values {
            let name = self.unique_local("baPanicPath".into());
            failure.push(format!("let {name} = {}", self.expr(input)?));
        }
        failure.push("assert false".into());
        self.effects.needs.insert(service.into());
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        if declarations
            .entry(service.into())
            .or_insert_with(|| declaration.clone())
            != &declaration
        {
            return Err("conflicting image open providers".into());
        }
        Ok(Some(block(&[
            format!("let {source} = {path}"),
            format!("let {loaded} = {service}.open({source}.encoded[..])"),
            format!(
                "match move {loaded} {{ .Some({value}) => {value}, .None => {} }}",
                block(&failure)
            ),
        ])))
    }
}
