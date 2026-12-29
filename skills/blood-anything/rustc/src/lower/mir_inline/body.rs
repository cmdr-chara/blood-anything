//! Whole-body MIR fallback for a single mutable receiver whose inputs and
//! result otherwise cross the Blood boundary as Copy values. Unlike the
//! cell interpreter this uses the caller's ordinary data representation;
//! the receiver itself remains provenance and is aliased, never copied.
use super::*;

impl<'a, 'tcx> Lower<'a, 'tcx> {
    pub(crate) fn local_effect_machine(&mut self) -> Code {
        if self.key.array_views != 0
            || !self.tcx.is_mir_available(self.id)
            || self.tcx.intrinsic(self.id).is_some()
        {
            return Err("unsupported machine body".into());
        }
        let signature = self.tcx.fn_sig(self.id).skip_binder();
        if signature.safety().is_unsafe() || signature.c_variadic() {
            return Err("unsupported machine signature".into());
        }
        let body = self.tcx.optimized_mir(self.id);
        let params = &self.program.functions[&self.key].params;
        if body.arg_count != params.len() || body.arg_count == 0 {
            return Err("machine body boundary".into());
        }
        let args = self
            .key
            .args
            .unwrap_or_else(|| ty::GenericArgs::identity_for_item(self.tcx, self.id));
        let mut machine = MirInline {
            lower: self,
            body,
            args,
            depth: 0,
            frame: MirInline::next_frame(),
            aliases: RefCell::default(),
            alias_shapes: RefCell::default(),
            closures: RefCell::default(),
            closure_refs: RefCell::default(),
            machine: true,
            effect_machine: true,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
        };
        let output = machine.instantiate_ty(body.return_ty());
        if output.has_non_region_param()
            || !(output.is_unit() || machine.machine_erased_copy(output, 0))
            || output.walk().any(|part| part.as_type().is_some_and(|part| part.is_ref()))
        {
            return Err("machine body output".into());
        }
        let mut env = HashMap::new();
        let mut mutable_receiver = false;
        for (index, arg) in body.args_iter().enumerate() {
            let input = machine.instantiate_ty(body.local_decls[arg].ty);
            if input.has_non_region_param() {
                return Err("machine body input".into());
            }
            if matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                if index != 0 || mutable_receiver || machine.assignments(arg) != 1 {
                    return Err("machine body receiver".into());
                }
                mutable_receiver = true;
                machine.aliases.borrow_mut().insert(arg, params[index].0.clone());
                machine
                    .alias_shapes
                    .borrow_mut()
                    .insert(arg, MirShape::MutablePlace);
                continue;
            }
            if input.is_ref()
                || input.walk().any(|part| part.as_type().is_some_and(|part| part.is_ref()))
                || !machine.machine_erased_copy(input, 0)
            {
                return Err("machine body input".into());
            }
            env.insert(
                arg,
                MirValue {
                    text: params[index].0.clone(),
                    ty: input,
                    shape: MirShape::Plain,
                },
            );
        }
        if !mutable_receiver {
            return Err("machine body effect".into());
        }
        machine.eval_machine_seeded(env, Vec::new(), None)
    }
}
