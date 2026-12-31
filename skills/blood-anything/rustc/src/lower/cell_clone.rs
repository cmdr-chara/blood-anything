//! Clone a buffered cursor while the source RefCell is read-locked. The
//! host holds one checked guard (None on conflict). Read the sibling Cell
//! only after all Clone effects: an item can observe and change that Cell.
//! The remaining-slice operation is Vec::IntoIter's standard clone, including
//! its specialization for Copy items. No borrowed elements leave the call.
use super::*;
use crate::{program::Function, types::Types};

pub(crate) struct CellClone<'tcx> {
    cell: Ty<'tcx>,
    payload: Ty<'tcx>,
    buffer: DefId,
    first: String,
    second: String,
}

impl<'tcx> CellClone<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        id: DefId,
        sig: ty::FnSig<'tcx>,
        function: &mut Function<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let [input] = sig.inputs() else { return None };
        let ty::Ref(_, owner, hir::Mutability::Not) = *input.kind() else {
            return None;
        };
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        let method = tcx.lang_items().clone_fn()?;
        if owner != sig.output()
            || !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || args.len() != 1
            || !args[0].as_type()?.is_param(0)
            || types.is_partial_view(owner)
            || function.params.len() != 1
            || !function.effects.mutable.is_empty()
            || tcx.def_kind(id) != DefKind::AssocFn
        {
            return None;
        }
        let imp = tcx.trait_impl_of_assoc(id)?;
        if tcx.impl_trait_ref(imp).skip_binder().def_id != tcx.lang_items().clone_trait()?
            || tcx.impl_item_implementor_ids(imp).get(&method) != Some(&id)
            || !types.structural_clone_body(id)
        {
            return None;
        }
        let [first, second] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let cell = first.ty(tcx, args).skip_normalization();
        let metadata = second.ty(tcx, args).skip_normalization();
        let ty::Adt(rc, rc_args) = *cell.kind() else {
            return None;
        };
        let ty::Adt(mc, mc_args) = *metadata.kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::RefCell, rc.did())
            || !tcx.is_diagnostic_item(sym::Cell, mc.did())
            || !mc_args.type_at(0).is_usize()
            || tcx.data_layout.pointer_size().bits() != 64
        {
            return None;
        }
        let payload = rc_args.type_at(0);
        let ty::Adt(data, state_args) = *payload.kind() else {
            return None;
        };
        if !data.is_struct()
            || !data.did().is_local()
            || data.has_dtor(tcx)
            || types.is_partial_view(payload)
            || types.borrowed(payload)
            || !types.default_node_allocator()
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, id);
        let instance =
            ty::Instance::try_resolve(tcx, env, method, tcx.mk_args(&[payload.into()])).ok()??;
        if !types.derived_clone(tcx.impl_of_assoc(instance.def_id())?, method) {
            return None;
        }
        let mut queues = data.all_fields().filter_map(|field| {
            let outer = field.ty(tcx, state_args).skip_normalization();
            let iter = types.vec_element(outer)?;
            Some((field.did, outer, types.vec_into_iter_item(iter)?))
        });
        let (buffer, outer, item) = queues.next()?;
        let ty::Adt(_, outer_args) = *outer.kind() else {
            return None;
        };
        let ty::Alias(_, term) = item.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = term.kind else {
            return None;
        };
        if !types.global_allocator(outer_args)
            || queues.next().is_some()
            || !tcx.is_diagnostic_item(sym::IteratorItem, def_id)
            || term.args.type_at(0) != args.type_at(0)
        {
            return None;
        }
        let element = types.signature_type(item).ok()?;
        let state = types.signature_type(payload).ok()?;
        let out = types.signature_type(owner).ok()?;
        function.output = out;
        function.params[0].1 = format!("Option<{state}>");
        function.params.push((
            "baCloneRemaining".into(),
            format!("(Vec<{element}>) -> Vec<{element}>"),
        ));
        function
            .params
            .push(("baReadCell".into(), "() -> u64".into()));
        function.erased_borrows = true;
        Some(Self {
            cell,
            payload,
            buffer,
            first: ident(first.name),
            second: ident(second.name),
        })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn cell_clone_body(&mut self, plan: &CellClone<'tcx>) -> Code {
        let ty::Adt(data, args) = *plan.payload.kind() else {
            return Err("buffered cell payload".into());
        };
        let f = &self.program.functions[&self.key];
        let input = &f.params[0].0;
        let state = self.unique_local("baSharedState".into());
        let mut fields = Vec::new();
        let mut lines = Vec::new();
        for field in data.all_fields() {
            let name = ident(field.name);
            let ty = field.ty(self.tcx, args).skip_normalization();
            let local = self.unique_local(format!("baCloned_{name}"));
            let source = format!("{state}.{name}");
            if field.did == plan.buffer {
                let t = self.ty(ty)?;
                let i = self.unique_local("baQueue".into());
                lines.push(format!("let {local}: {t} = []"));
                lines.push(format!("for {i} in 0u64..{source}.len() {{ {local}.push(baCloneRemaining({source}[{i}])) }}"));
            } else {
                let copy = self.structural_witness_clone(source, ty, 0)?;
                lines.push(format!("let {local} = {copy}"));
            }
            fields.push(format!("{name}: {local}"));
        }
        let payload = format!("{} {{ {} }}", self.ty(plan.payload)?, fields.join(", "));
        let fresh = self.refcell_value(plan.cell, payload)?;
        lines.push(format!(
            "{} {{ {}: {fresh}, {}: baReadCell() }}",
            f.output, plan.first, plan.second
        ));
        Ok(format!(
            "{{\n    match {input} {{\n        .Some({state}) => {},\n        .None => {{ assert false }},\n    }}\n}}",
            block(&lines)
        ))
    }
}
