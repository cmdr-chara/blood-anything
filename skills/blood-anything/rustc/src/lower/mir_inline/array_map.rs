use super::*;

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {
    // An owned Option can yield at most one element. Prove FusedIterator
    // so we can keep just the outer cursor, including after exhaustion.
    pub(super) fn flatten_option(&self, ty: Ty<'tcx>) -> Option<(Ty<'tcx>, Ty<'tcx>, DefId)> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        let tcx = self.tcx();
        let iterator = tcx.lang_items().iterator_trait()?;
        if def.did().krate != iterator.krate
            || !tcx
                .lookup_stability(def.did())
                .is_some_and(|stable| stable.feature.as_str() == "iterator_flatten")
            || args.len() != 1
        {
            return None;
        }
        // The adapter and its constructor share a stability feature with
        // other items. Require the actual return ADT of the Iterator method.
        let method = tcx
            .associated_items(iterator)
            .in_definition_order()
            .find(|item| {
                item.is_fn()
                    && tcx
                        .lookup_stability(item.def_id)
                        .is_some_and(|stable| stable.feature.as_str() == "iterator_flatten")
            })?;
        let sig = tcx
            .fn_sig(method.def_id)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if sig.output().ty_adt_def()?.did() != def.did() {
            return None;
        }
        let inner = args.type_at(0);
        let env = ty::TypingEnv::post_analysis(tcx, self.lower.id);
        let item = super::super::iter::recv_item(tcx, env, inner)?;
        if !tcx.is_lang_item(item.ty_adt_def()?.did(), LangItem::Option)
            || !self.mir_trait_bound_proven(tcx.lang_items().get(LangItem::FusedIterator)?, inner)
            || inner.needs_drop(tcx, env)
            || !inner.is_freeze(tcx, env)
            || !self.machine_erased_copy(item, 0)
        {
            return None;
        }
        Some((inner, item, method.def_id))
    }

    pub(super) fn option_cursor_call(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        inputs: &[MirValue<'tcx>],
        dest: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let [source] = inputs else { return Ok(None) };
        let tcx = self.tcx();
        if let Some((inner, _, constructor)) = self.flatten_option(dest) {
            let env = ty::TypingEnv::post_analysis(tcx, self.lower.id);
            if id != constructor
                || source.ty != inner
                || !ty::Instance::try_resolve(tcx, env, id, args)
                    .ok()
                    .flatten()
                    .is_some_and(|instance| instance.def_id() == id)
            {
                return Err("unproven iterator adapter constructor".into());
            }
            return Ok(Some(self.value(source.text.clone(), dest)));
        }
        let ty::Ref(_, cursor, hir::Mutability::Mut) = *source.ty.kind() else {
            return Ok(None);
        };
        let Some((inner, item, _)) = self.flatten_option(cursor) else {
            return Ok(None);
        };
        if !tcx.is_lang_item(id, LangItem::IteratorNext)
            || !matches!(source.shape, MirShape::MutablePlace)
            || item != dest
        {
            return Err("unsupported flattened iterator operation".into());
        }
        let receiver = MirValue {
            ty: Ty::new_mut_ref(tcx, tcx.lifetimes.re_erased, inner),
            text: source.text.clone(),
            shape: MirShape::MutablePlace,
        };
        let next = self.machine_call(
            id,
            tcx.mk_args(&[inner.into()]),
            vec![receiver],
            Ty::new_option(tcx, item),
            &[],
        )?;
        let output = self.machine_local_type(dest)?;
        let found = self.lower.unique_local("baFound".into());
        let text = format!(
            "{{
let {found}: {output} = {output}.None
while {found}.is_none() {{
    match {} {{
        .Some(value) => {{ {found} = value }},
        .None => break
    }}
}}
{found}
}}",
            next.text
        );
        Ok(Some(self.value(text, dest)))
    }

    pub(super) fn borrowed_bytes(&self, ty: Ty<'tcx>) -> bool {
        crate::types::shared_slice(ty)
            && matches!(ty.peel_refs().kind(), ty::Slice(t) if *t == self.tcx().types.u8)
    }

    pub(super) fn machine_array_element(&self, ty: Ty<'tcx>) -> bool {
        (ty.is_primitive() && !wide_int(ty))
            || crate::types::shared_str(ty)
            || self.borrowed_bytes(ty)
    }

    pub(super) fn array_map_call(
        &mut self,
        id: DefId,
        inputs: &[MirValue<'tcx>],
        dest: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let [source, closure] = inputs else {
            return Ok(None);
        };
        let ty::Array(element, size) = *source.ty.kind() else {
            return Ok(None);
        };
        let ty::Array(output, count) = *dest.kind() else {
            return Ok(None);
        };
        let MirShape::Closure(callback, args, captures) = &closure.shape else {
            return Ok(None);
        };
        let tcx = self.tcx();
        if !tcx
            .lookup_stability(id)
            .is_some_and(|stable| stable.feature.as_str() == "array_map")
            || tcx.trait_of_assoc(id).is_some()
            || !tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| matches!(tcx.type_of(imp).skip_binder().kind(), ty::Array(..)))
        {
            return Ok(None);
        }
        if size != count
            || !element.is_primitive()
            || wide_int(element)
            || !self.machine_array_element(output)
            || closure
                .ty
                .needs_drop(tcx, ty::TypingEnv::post_analysis(tcx, self.lower.id))
        {
            return Err("machine array map element".into());
        }
        let index = self.lower.unique_local("baArrayIndex".into());
        let array = self.lower.unique_local("baArraySource".into());
        let result = self.lower.unique_local("baArrayResult".into());
        let input = self.value(format!("{array}[{index}]"), element);
        let mapped = self.eval_closure_call(*callback, *args, captures.clone(), vec![input])?;
        let mapped = if crate::types::shared_slice(output) {
            format!("({mapped}).to_vec()")
        } else {
            mapped
        };
        let initial = self.machine_zero(dest)?;
        let ty = self.machine_local_type(dest)?;
        let (check, update) = if let ty::ConstKind::Param(length) = size.kind() {
            let name = type_param_name(length.name, length.index);
            (
                format!("assert {array}.len() == BaConst_usize.value<{name}>()\n"),
                format!("{result}.push(move {mapped})"),
            )
        } else {
            (String::new(), format!("{result}[{index}] = {mapped}"))
        };
        let text = format!(
            "{{
let {array} = {}
{check}let {result}: {ty} = {initial}
for {index} in 0..{array}.len() {{
    {update}
}}
{result}
}}",
            source.text
        );
        Ok(Some(self.value(text, dest)))
    }
}
