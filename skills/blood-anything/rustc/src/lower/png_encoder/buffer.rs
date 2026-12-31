//! A local Vec<u8> can be lent to an encoder for one consuming call. The
//! host keeps ownership of its contents until restore, including on Err.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    // Match by resolved calls: the method may dispatch through a local
    // trait. Each occurrence of its receiver must be consumed by the
    // same local helper that constructs a png::Encoder from its field.
    fn png_delegate(&self, method: DefId, record: DefId) -> Option<()> {
        let tcx = self.tcx;
        let body = tcx.hir_maybe_body_owned_by(method.as_local()?)?;
        let root = body.params.first()?.pat.hir_id;
        let check = tcx.typeck_body(body.id());
        let mut target = None;
        for site in ceded::sites(tcx, body, root) {
            let hir::Node::Expr(call) = tcx.parent_hir_node(site.hir_id) else {
                return None;
            };
            let E::MethodCall(_, recv, _, _) = call.kind else {
                return None;
            };
            let id = check.type_dependent_def_id(call.hir_id)?;
            if site.hir_id != recv.hir_id
                || !check.expr_adjustments(site).is_empty()
                || ceded::captured(tcx, site.hir_id, root)
                || tcx.trait_of_assoc(id).is_some()
                || !id.is_local()
                || target.replace(id).is_some_and(|other| other != id)
            {
                return None;
            }
        }
        let nested = tcx.hir_maybe_body_owned_by(target?.as_local()?)?;
        let E::Block(b, None) = nested.value.kind else {
            return None;
        };
        let check = tcx.typeck_body(nested.id());
        b.stmts.iter().find_map(|stmt| {
            let (_, init) = binding(stmt)?;
            let E::MethodCall(_, open, [_], _) = init.kind else {
                return None;
            };
            let E::Call(fun, [field, _]) = open.kind else {
                return None;
            };
            let ty::FnDef(id, _) = *check.expr_ty(fun).kind() else {
                return None;
            };
            let E::Field(base, _) = field.kind else {
                return None;
            };
            let owner = result_parts(tcx, check.expr_ty(open))?.0;
            (check.expr_ty(base).ty_adt_def()?.did() == record
                && self.png_operation(id, owner, "png::Encoder", "with_info"))
            .then_some(())
        })
    }

    pub(in crate::lower) fn png_buffer(
        &mut self,
        value: Node<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, init, args @ [data, w, h, color], _) = value.kind else {
            return Ok(None);
        };
        let E::Call(fun, [loan]) = init.kind else {
            return Ok(None);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = loan.kind else {
            return Ok(None);
        };
        let ty::FnDef(make, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        let ty::Adt(record, params) = *self.check.expr_ty(init).kind() else {
            return Ok(None);
        };
        let tcx = self.tcx;
        if self.in_closure
            || self.inline_depth != 0
            || !self.key.is_original()
            || !make.is_local()
            || !record.did().is_local()
            || !record.is_struct()
            || record.has_dtor(tcx)
            || record.repr().packed()
            || params.len() != 1
            || !params[0].as_type().is_some_and(|t| {
                tcx.erase_and_anonymize_regions(t)
                    == tcx.erase_and_anonymize_regions(self.check.expr_ty(loan))
            })
            || self.program.types.vec_element(self.check.expr_ty(place)) != Some(tcx.types.u8)
            || !matches!(self.check.expr_ty(place).kind(), ty::Adt(_, args) if self.program.types.global_allocator(args))
            || !self.expr_local(place).is_some_and(|id| {
                matches!(tcx.parent_hir_node(id),
                hir::Node::LetStmt(local) if local.init.is_some())
            })
            || !matches!(fun.kind, E::Path(_))
            || ![init, place, loan]
                .into_iter()
                .chain(args.iter())
                .all(|arg| {
                    crate::program::builtin_reborrow(self.check.expr_adjustments(arg))
                        && tcx.erase_and_anonymize_regions(self.check.expr_ty(arg))
                            == tcx.erase_and_anonymize_regions(self.check.expr_ty_adjusted(arg))
                })
            || !args.iter().all(|arg| self.parameter_index(arg).is_some())
            || self.check.expr_ty(w) != tcx.types.u32
            || self.check.expr_ty(h) != tcx.types.u32
            || !self.program.types.is_copy(self.check.expr_ty(color))
            || !matches!(*self.check.expr_ty(data).kind(),ty::Ref(_,t,hir::Mutability::Not) if matches!(*t.kind(),ty::Slice(u) if u == tcx.types.u8))
            || !result_parts(tcx, self.check.expr_ty(value))
                .is_some_and(|(ok, err)| ok.is_unit() && self.channel_error_ty() == Some(err))
        {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let Some(method) = self.check.type_dependent_def_id(value.hir_id) else {
            return Ok(None);
        };
        let Ok(Some(instance)) =
            ty::Instance::try_resolve(tcx, env, method, self.check.node_args(value.hir_id))
        else {
            return Ok(None);
        };
        let ty::InstanceKind::Item(write) = instance.def else {
            return Ok(None);
        };
        if tcx.erase_and_anonymize_regions(instance.args) != tcx.erase_and_anonymize_regions(params)
            || self.png_delegate(write, record.did()).is_none()
        {
            return Ok(None);
        }
        let ctor = Key::original(make);
        let call = Key::original(write);
        let Some(create) = self.program.functions.get(&ctor) else {
            return Ok(None);
        };
        let Some(consume) = self.program.functions.get(&call) else {
            return Ok(None);
        };
        let body = tcx.hir_body_owned_by(make.expect_local());
        let Some(input) = body.params.first() else {
            return Ok(None);
        };
        let Some(tail) = crate::program::direct_tail(body.value) else {
            return Ok(None);
        };
        let E::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else {
            return Ok(None);
        };
        let check = tcx.typeck_body(body.id());
        let sites = ceded::sites(tcx, body, input.pat.hir_id);
        let [site] = sites.as_slice() else {
            return Ok(None);
        };
        if !fields.iter().any(|field| field.expr.hir_id == site.hir_id)
            || !check.expr_adjustments(site).is_empty()
        {
            return Ok(None);
        }
        let ctor_sig = normalized_signature(tcx, ctor)?;
        let write_sig = normalized_signature(tcx, call)?;
        if !matches!(ctor_sig.inputs(),[t] if t.is_param(0))
            || write_sig.inputs().first().copied() != Some(ctor_sig.output())
            || tcx.trait_of_assoc(make).is_some()
            || track_caller(tcx, make)
            || ![create, consume].iter().all(|f| {
                f.generics.len() == 1
                    && f.owned.contains(&0)
                    && f.effects.mutable.is_empty()
                    && f.traits.is_empty()
                    && f.copies.is_empty()
            })
            || consume.error.is_none()
            || consume.error != self.program.functions[&self.key].error
            || consume.error_value
            || create.error.is_some()
        {
            return Err("PNG buffer loan".into());
        }
        let wrapper = consume.error.as_ref().unwrap();
        let make_name = create.name.clone();
        let write_name = consume.name.clone();
        let host = "BaPngBuffer";
        self.require_format_service(host,"fn lend(mut bytes: Vec<u8>) -> u64 from {};\n    fn restore(token: u64, mut bytes: Vec<u8>);".into())?;
        self.program.types.witness_declarations.borrow_mut().insert("BaPngLoan".into(),
            "pub struct BaPngLoan { token: u64 }\nimpl BaPngSink for BaPngLoan {\n    fn token(move sink: Self) -> u64 { sink.token }\n}".into());
        self.calls.push(Call {
            target: ctor,
            handles_error: false,
            origins: vec![None],
        });
        self.calls.push(Call {
            target: call,
            handles_error: false,
            origins: vec![None; 5],
        });
        let token = self.unique_local("baPngToken".into());
        let result = self.unique_local("baPngWrite".into());
        let owner = self.unique_local("baPngAdapter".into());
        let failure = self.unique_local("baPngError".into());
        let bytes = self.expr(place)?;
        let args = args
            .iter()
            .map(|arg| self.expr(arg))
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        Ok(Some(block(&[
            format!("let {token} = {host}.lend(mut {bytes})"),
            format!("let {owner} = {make_name}<BaPngLoan>(move BaPngLoan {{ token: {token} }})"),
            format!("let {result} = try {write_name}<BaPngLoan>(move {owner}, {args})"),
            format!("{host}.restore({token}, mut {bytes})"),
            format!(
                "match move {result} {{ .Ok(()) => (), .Err({failure}) => fail {wrapper} {{ value: {failure}.value }} }}"
            ),
        ])))
    }
}
