//! A bound such as `i32: Convert<T>` selects an operation by its result
//! type. Reorient that operation onto T and generate only implementations
//! proved by rustc's resolved scalar MIR.
use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    pub(in crate::lower) fn scalar_result_method(
        &mut self,
        method: DefId,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let result = self.check.expr_ty(expr);
        let ty::Param(param) = result.kind() else {
            return None;
        };
        let input = self.check.expr_ty(receiver);
        if !input.is_integral()
            || wide_int(input)
            || !self.check.expr_adjustments(receiver).is_empty()
        {
            return None;
        }
        let owner = tcx.trait_of_assoc(method)?;
        let site = self.check.node_args(expr.hir_id);
        if method.is_local()
            || tcx.generics_of(owner).count() != 2
            || site.len() != 2
            || site[0].as_type()? != input
            || site[1].as_type()? != result
            || track_caller(tcx, method)
            || !tcx.param_env(self.id).caller_bounds().any(|clause| {
                clause
                    .as_trait_clause()
                    .and_then(|b| b.no_bound_vars())
                    .is_some_and(|p| {
                        p.polarity == ty::ClausePolarity::Positive
                            && p.def_id() == owner
                            && p.trait_ref.args == site
                    })
            })
        {
            return None;
        }
        let signature = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if signature.safety().is_unsafe()
            || !matches!(signature.inputs(), [arg] if arg.is_param(0))
            || !signature.output().is_param(1)
        {
            return None;
        }
        let witness = format!(
            "BaResult_{}_{}_{input}",
            trait_name(tcx, owner),
            ident(tcx.item_name(method))
        );
        let arg = self.ty(input).ok()?;
        let mut definitions = vec![format!(
            "pub trait {witness} {{ fn convert(value: {arg}) -> Self }}"
        )];
        let t = &tcx.types;
        for scalar in [
            t.u8, t.u16, t.u32, t.u64, t.i8, t.i16, t.i32, t.i64, t.f32, t.f64,
        ] {
            if let Some(value) = self.scalar_result_impl(method, input, scalar) {
                definitions.push(format!("impl {witness} for {scalar} {{ fn convert(value: {arg}) -> Self {{ {value} }} }}"));
            }
        }
        if definitions.len() == 1 {
            return None;
        }
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(witness.clone(), definitions.join("\n"));
        self.method_witnesses.push((
            rustc_span::Symbol::intern(&witness),
            tcx.mk_args(&[result.into()]),
        ));
        let target = type_param_name(param.name, param.index);
        Some(
            self.expr(receiver)
                .map(|value| format!("{witness}.convert<{target}>({value})")),
        )
    }

    fn scalar_result_impl(
        &mut self,
        method: DefId,
        from: Ty<'tcx>,
        to: Ty<'tcx>,
    ) -> Option<String> {
        let tcx = self.tcx;
        let args = tcx.mk_args(&[from.into(), to.into()]);
        let instance =
            ty::Instance::try_resolve(tcx, ty::TypingEnv::fully_monomorphized(), method, args)
                .ok()??;
        let id = instance.def_id();
        if id.is_local() || !tcx.is_mir_available(id) || track_caller(tcx, id) {
            return None;
        }
        let body = tcx.optimized_mir(id);
        if body.arg_count != 1 || body.basic_blocks.len() != 1 {
            return None;
        }
        let data = &body.basic_blocks[mir::BasicBlock::ZERO];
        if !matches!(data.terminator().kind, mir::TerminatorKind::Return)
            || !data.statements.iter().all(|s| match &s.kind {
                mir::StatementKind::Assign(a) => matches!(
                    &a.1,
                    mir::Rvalue::Use(..)
                        | mir::Rvalue::Cast(
                            mir::CastKind::IntToInt | mir::CastKind::IntToFloat,
                            _,
                            _
                        )
                ),
                mir::StatementKind::StorageLive(_) | mir::StatementKind::StorageDead(_) => true,
                _ => false,
            })
        {
            return None;
        }
        let mut machine = MirInline::structured(self, body, instance.args);
        let arg = machine.value("value".into(), from);
        let env = HashMap::from([(mir::Local::from_usize(1), arg)]);
        let value = machine
            .eval_block(mir::BasicBlock::ZERO, env, &mut 12, &mut HashSet::new())
            .ok()?;
        (value.ty == to).then_some(value.text)
    }
}
