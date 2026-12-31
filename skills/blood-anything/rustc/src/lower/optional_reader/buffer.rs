//! A DecodingBuffer borrows the result exclusively. Only the consecutive
//! as_buffer → as_bytes observation can be represented by an owned byte
//! snapshot. None of the temporary views can escape the block.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    fn tiff_method(&self, call: &Expr<'tcx>, name: &str, ty: &str) -> Option<DefId> {
        let E::MethodCall(_, recv, _, _) = call.kind else {
            return None;
        };
        let tcx = self.tcx;
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        let target = self.check.expr_ty(recv);
        let def = target.ty_adt_def()?;
        let imp = tcx.impl_of_assoc(method)?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let instance =
            ty::Instance::try_resolve(tcx, env, method, self.check.node_args(call.hir_id))
                .ok()??;
        (dependency(tcx, def.did(), ty)
            && method.krate == def.did().krate
            && tcx.item_name(method).as_str() == name
            && tcx.trait_of_assoc(method).is_none()
            && tcx.visibility(method).is_public()
            && !track_caller(tcx, method)
            && !tcx.fn_sig(method).skip_binder().safety().is_unsafe()
            && tcx.generics_of(method).own_params.is_empty()
            && matches!(instance.def, ty::InstanceKind::Item(found) if found==method)
            && tcx
                .type_of(imp)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()
                == Some(def)
            && builtin_reborrow(self.check.expr_adjustments(recv))
            && builtin_reborrow(self.check.expr_adjustments(call)))
        .then_some(method)
    }

    pub(super) fn tiff_snapshot(
        &mut self,
        loan: &'tcx Expr<'tcx>,
        bytes: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let E::MethodCall(_, result, [start], _) = loan.kind else {
            return None;
        };
        let E::MethodCall(_, view, [], _) = bytes.kind else {
            return None;
        };
        let open = self.tiff_method(loan, "as_buffer", "tiff::decoder::DecodingResult")?;
        let read = self.tiff_method(bytes, "as_bytes", "tiff::decoder::DecodingBuffer")?;
        let ty = self.check.expr_ty(result);
        if open.krate != read.krate
            || !matches!(result.kind, E::Field(base, _) if self.parameter_index(base)==Some(0)
                && builtin_reborrow(self.check.expr_adjustments(base)))
            || !matches!(self.check.expr_ty_adjusted(result).kind(),ty::Ref(_, t,Mutability::Mut) if *t==ty)
            || !ty.is_freeze(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id))
            || self.program.types.is_partial_view(ty)
            || self.check.expr_ty(loan) != self.check.expr_ty(view)
            || !matches!(
                self.check.expr_ty_adjusted(view).kind(),
                ty::Ref(_, _, Mutability::Not)
            )
            || !matches!(self.check.expr_ty(bytes).kind(),ty::Ref(_,t,Mutability::Not)
                if matches!(t.kind(),ty::Slice(elem) if *elem==self.tcx.types.u8))
            || self.check.expr_ty(start) != self.tcx.types.usize
            || !matches!(start.kind, E::Lit(_))
            || !self.check.expr_adjustments(start).is_empty()
        {
            return None;
        }
        Some((|| {
            let buffer = self.expr(result)?;
            let offset = self.expr(start)?;
            let input = self.ty(ty)?;
            let service = format!(
                "BaReader_{}__as_bytes",
                self.program.types.external_name(open)
            );
            let decl = format!(
                "pub service {service} {{\n    fn invoke(buffer: {input}, start: u64) -> Vec<u8> from {{}};\n}}"
            );
            if *self
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(service.clone())
                .or_insert_with(|| decl.clone())
                != decl
            {
                return Err("buffer snapshot service collision".into());
            }
            self.effects.needs.insert(service.clone());
            Ok(format!("{service}.invoke({buffer}, {offset})"))
        })())
    }

    pub(in crate::lower) fn tiff_planes(
        &mut self,
        stmts: &'tcx [hir::Stmt<'tcx>],
    ) -> Option<Result<Vec<String>, String>> {
        let [first, second, ..] = stmts else {
            return None;
        };
        let (StmtKind::Let(local), StmtKind::Let(parts)) = (first.kind, second.kind) else {
            return None;
        };
        let loan = local.init?;
        let collect = parts.init?;
        let E::MethodCall(_, chunks, [], _) = collect.kind else {
            return None;
        };
        let E::MethodCall(_, bytes, [width], _) = chunks.kind else {
            return None;
        };
        let E::MethodCall(_, recv, [], _) = bytes.kind else {
            return None;
        };
        let PatKind::Binding(BindingMode::NONE, view, _, None) = local.pat.kind else {
            return None;
        };
        let PatKind::Binding(BindingMode::NONE, planes, _, None) = parts.pat.kind else {
            return None;
        };
        let tcx = self.tcx;
        if local.els.is_some()
            || parts.els.is_some()
            || self.expr_local(recv) != Some(view)
            || !self.iterator_method(collect, "collect")
            || !self.inherent_slice_method(
                self.check.type_dependent_def_id(chunks.hir_id)?,
                &["chunks_exact"],
            )
            || self
                .program
                .types
                .vec_element(self.check.expr_ty(collect))?
                != self.check.expr_ty(bytes)
            || self.check.expr_ty(width) != tcx.types.usize
            || ![loan, width, chunks, collect]
                .iter()
                .all(|e| self.check.expr_adjustments(e).is_empty())
        {
            return None;
        }
        let body = tcx.hir_body_owned_by(self.id.as_local()?);
        if ceded::sites(tcx, body, view).len() != 1 || ceded::captured(tcx, recv.hir_id, view) {
            return None;
        }
        for site in ceded::sites(tcx, body, planes) {
            if ceded::captured(tcx, site.hir_id, planes) {
                return None;
            }
            let op = parent(tcx, site.hir_id)?;
            match op.kind {
                E::MethodCall(_, subject, [], _)
                    if subject.hir_id == site.hir_id
                        && self.inherent_vec_method(
                            self.check.type_dependent_def_id(op.hir_id)?,
                            &["len"],
                        ) =>
                {
                    ()
                }
                E::Index(subject, _, _) if subject.hir_id == site.hir_id => {
                    let borrow = parent(tcx, op.hir_id)?;
                    if !matches!(
                        borrow.kind,
                        E::AddrOf(hir::BorrowKind::Ref, Mutability::Not, _)
                    ) {
                        return None;
                    }
                    let call = parent(tcx, borrow.hir_id)?;
                    let E::Call(fun, _) = call.kind else {
                        return None;
                    };
                    if !matches!(self.check.expr_ty(fun).kind(),ty::FnDef(id,_) if id.is_local())
                        || !self.check.expr_ty(call).is_unit()
                    {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        let snapshot = self.tiff_snapshot(loan, bytes)?;
        Some((|| {
            let data = self.local_name(view);
            let name = self.local_name(planes);
            let size = self.unique_local("baChunkWidth".into());
            let i = self.unique_local("baChunkIndex".into());
            let off = self.unique_local("baChunkStart".into());
            Ok(vec![
                format!("let {data}: Vec<u8> = {}", snapshot?),
                format!("let {size}: u64 = {}", self.expr(width)?),
                format!("assert {size} > 0"),
                format!("let {name}: Vec<[u8]> = []"),
                format!(
                    "for {i} in 0u64..({data}.len() / {size}) {{ let {off} = {i} * {size}; {name}.push({data}[{off}..{off} + {size}]) }}"
                ),
            ])
        })())
    }
}
