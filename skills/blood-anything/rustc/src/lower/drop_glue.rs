//! Explicit structured destruction for owned values with user Drop impls.
//!
//! Blood has no hidden destructors, but its `defer` runs in reverse order on
//! every structured exit. The translator therefore admits a Drop-bearing
//! value only when the corresponding rustc local is initialized once and a
//! direct Drop implementation can be resolved. MIR is checked afterwards so
//! temporaries, partial-field glue and other drop sites that did not receive
//! a defer remain TODO instead of silently losing effects. Blood traps do not
//! unwind and therefore skip defers; Rust drop glue that would run only while
//! unwinding is intentionally outside this equivalence.

use super::*;
use rustc_middle::mir;

impl<'a, 'tcx> Lower<'a, 'tcx> {
    // A proved chain drain only releases its nodes, which dropping the flat
    // storage already does.
    fn explicit_drop(&self, def: ty::AdtDef<'tcx>) -> bool {
        def.did().is_local()
            && def.has_dtor(self.tcx)
            && !self.program.types.owned_chains.contains_key(&def.did())
    }

    // User destructors reachable from a value, through type arguments, closure
    // captures and the fields of local types.
    fn carries_drop(&self, ty: Ty<'tcx>, seen: &mut HashSet<Ty<'tcx>>) -> bool {
        let mut parts = ty.walk();
        while let Some(part) = parts.next() {
            let Some(part) = part.as_type() else { continue };
            let ty::Adt(def, args) = part.kind() else {
                continue;
            };
            // A guard or a marker names a type it never owns.
            if def.is_phantom_data()
                || matches!(
                    self.tcx.def_path_str(def.did()).as_str(),
                    "std::cell::Ref" | "std::cell::RefMut"
                )
            {
                parts.skip_current_subtree();
                continue;
            }
            if def.did().is_local()
                && seen.insert(part)
                && (self.explicit_drop(*def)
                    || !self.program.types.owned_chains.contains_key(&def.did())
                        && def.all_fields().any(|field| {
                            self.carries_drop(field.ty(self.tcx, args).skip_normalization(), seen)
                        }))
            {
                return true;
            }
        }
        false
    }

    // A generic callee is translated once with its parameters erased, so a
    // destructor its type arguments bring in would never run there. The same
    // holds for a library call that consumes the value without handing it back.
    fn call_loses_drop(
        &self,
        body: &mir::Body<'tcx>,
        args: Option<ty::GenericArgsRef<'tcx>>,
        seen: &mut HashSet<(DefId, ty::GenericArgsRef<'tcx>)>,
    ) -> bool {
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let concrete = |ty: Ty<'tcx>| match args {
            Some(args) => {
                let raw = ty::EarlyBinder::bind(tcx, ty).instantiate(tcx, args);
                tcx.try_normalize_erasing_regions(env, raw)
                    .unwrap_or_else(|_| raw.skip_normalization())
            }
            None => ty,
        };
        let carries = |ty: Ty<'tcx>| self.carries_drop(ty, &mut HashSet::new());
        body.basic_blocks.iter().filter(|data| !data.is_cleanup).any(|data| {
            let terminator = data.terminator();
            if args.is_some()
                && let mir::TerminatorKind::Drop { place, .. } = &terminator.kind
            {
                return carries(concrete(place.ty(&body.local_decls, tcx).ty));
            }
            let mir::TerminatorKind::Call {
                func,
                args: operands,
                destination,
                ..
            } = &terminator.kind
            else {
                return false;
            };
            let inputs: Vec<_> = operands
                .iter()
                .map(|operand| concrete(operand.node.ty(&body.local_decls, tcx)))
                .collect();
            if !inputs.iter().any(|input| !input.is_ref() && carries(*input)) {
                return false;
            }
            let ty::FnDef(id, site) = *concrete(func.ty(&body.local_decls, tcx)).kind() else {
                return false;
            };
            let site = tcx.erase_and_anonymize_regions(site.skip_binder());
            let (id, site) = match ty::Instance::try_resolve(tcx, env, id, site) {
                Ok(Some(instance)) => (instance.def_id(), instance.args),
                _ => (id, site),
            };
            if !id.is_local() {
                let returned = concrete(destination.ty(&body.local_decls, tcx).ty);
                return !carries(returned)
                    && !inputs.iter().any(|input| {
                        matches!(input.kind(), ty::Ref(_, item, hir::Mutability::Mut) if carries(*item))
                    });
            }
            if site.types().next().is_none() || !tcx.is_mir_available(id) || !seen.insert((id, site)) {
                return false;
            }
            self.call_loses_drop(tcx.optimized_mir(id), Some(site), seen)
        })
    }

    fn direct_drop_fields_inert(&self, ty: Ty<'tcx>) -> bool {
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        def.all_fields().all(|field| {
            !self
                .program
                .types
                .has_observable_drop(field.ty(self.tcx, args).skip_normalization(), env)
        })
    }

    // Render the direct destructor for one initialized owned place. Nested
    // fields must have no user drop glue: after the explicit destructor Blood
    // only releases their storage, which is exact for ordinary allocations
    // but not for a nested user destructor.
    pub(super) fn custom_drop_defer(
        &mut self,
        ty: Ty<'tcx>,
        place: &str,
    ) -> Result<Option<String>, String> {
        let ty::Adt(def, args) = ty.kind() else {
            return Ok(None);
        };
        if !def.did().is_local() || !def.has_dtor(self.tcx) {
            return Ok(None);
        }
        if !self.explicit_drop(*def) {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            return if args.types().all(|item| {
                matches!(item.kind(), ty::Param(_))
                    || !self.program.types.has_observable_drop(item, env)
            }) {
                Ok(None)
            } else {
                Err("drop field glue".into())
            };
        }
        if !self.direct_drop_fields_inert(ty) {
            return Err("drop field glue".into());
        }
        let drop_trait = self.tcx.lang_items().drop_trait().ok_or("Drop trait")?;
        let method = self
            .tcx
            .associated_items(drop_trait)
            .in_definition_order()
            .find(|item| item.name().as_str() == "drop")
            .ok_or("Drop::drop")?
            .def_id;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let args = self.tcx.mk_args(&[ty.into()]);
        let instance = ty::Instance::try_resolve(self.tcx, env, method, args)
            .ok()
            .flatten()
            .ok_or("drop dispatch resolve")?;
        let (target, resolved) = (instance.def_id(), instance.args);
        if !target.is_local() {
            return Err("nonlocal drop implementation".into());
        }
        let key = self.call_key(target, resolved)?;
        let Some(function) = self.program.functions.get(&key) else {
            return Err("drop implementation signature".into());
        };
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![None; function.params.len()],
        });
        Ok(Some(format!("{}(mut {})", function.name, place)))
    }

    // rustc's MIR is the authority on which locals are dropped. Every
    // observable drop must be a simple local represented by one of the defers
    // emitted at a HIR let binding. Compiler temporaries, pattern-owned
    // payloads, overwriting drops, containers of Drop values and partial drop
    // glue do not satisfy that shape and stay unsupported.
    pub(crate) fn validate_mir_drops(&self) -> Result<(), String> {
        // These whole-body host operations retain Rust ownership of the
        // temporary, including its destructor and unwind path.
        let function = &self.program.functions[&self.key];
        if function.shared_write.is_some()
            || function.box_dispatch.is_some()
            || function.callback_builder.is_some()
            || function.indexed_read.is_some()
            || function.dynamic_field.is_some()
        {
            return Ok(());
        }
        if !self.tcx.is_mir_available(self.id) {
            return Ok(());
        }
        let drop_mir = self
            .tcx
            .mir_drops_elaborated_and_const_checked(self.id.expect_local());
        if drop_mir.is_stolen() && !self.drop_defers.is_empty() {
            return Err("unavailable drop mir".into());
        }
        let drop_guard;
        let body: &mir::Body<'tcx> = if drop_mir.is_stolen() {
            self.tcx.optimized_mir(self.id)
        } else {
            drop_guard = drop_mir.borrow();
            &drop_guard
        };
        // A container escaping with an owned user destructor would lose
        // its drop glue at the boundary. Borrowed elements carry no glue.
        let output = body.return_ty();
        // These two proofs return host-managed handles. Ownership of
        // their Rust payloads stays with the provider until release.
        if function.thread_load.is_none()
            && function.field_take.is_none()
            && let ty::Adt(def, args) = output.kind()
            && (self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                || self
                    .tcx
                    .is_diagnostic_item(rustc_span::sym::RefCell, def.did()))
            && args
                .type_at(0)
                .ty_adt_def()
                .is_some_and(|payload| self.explicit_drop(payload))
            && self
                .program
                .types
                .has_observable_drop(output, ty::TypingEnv::post_analysis(self.tcx, self.id))
        {
            return Err("escaping aggregate with observable drop".into());
        }
        let mut needed = Vec::new();
        for data in body.basic_blocks.iter().filter(|data| !data.is_cleanup) {
            if let mir::TerminatorKind::Drop { place, .. } = &data.terminator().kind {
                let ty = place.ty(&body.local_decls, self.tcx).ty;
                if place.projection.is_empty()
                    && self
                        .host_drop_spans
                        .contains(&body.local_decls[place.local].source_info.span)
                {
                    continue;
                }
                if self.carries_drop(ty, &mut HashSet::new()) {
                    if !place.projection.is_empty() {
                        return Err("partial observable drop".into());
                    }
                    needed.push(place.local);
                }
            }
        }
        if self.call_loses_drop(body, None, &mut HashSet::new()) {
            return Err("observable drop inside a generic call".into());
        }
        if needed.is_empty() && self.drop_defers.is_empty() {
            return Ok(());
        }
        let mut debug_names: HashMap<mir::Local, Vec<(String, rustc_span::Span)>> = HashMap::new();
        for info in body.var_debug_info.iter() {
            if let mir::VarDebugInfoContents::Place(place) = info.value
                && place.projection.is_empty()
            {
                debug_names
                    .entry(place.local)
                    .or_default()
                    .push((info.name.to_string(), info.source_info.span));
            }
        }
        let mut registered = Vec::new();
        for (name, span) in self.drop_defers.values() {
            if registered.iter().any(|(old, _)| old == name) {
                return Err("shadowed observable drop local".into());
            }
            registered.push((name.clone(), *span));
        }
        let is_registered = |name: &str, span: rustc_span::Span| {
            registered.iter().any(|(old, old_span)| {
                old == name
                    && (*old_span == span || old_span.contains(span) || span.contains(*old_span))
            })
        };
        struct Moves {
            tracked: Vec<mir::Local>,
            moved: bool,
        }
        impl<'tcx> mir::visit::Visitor<'tcx> for Moves {
            fn visit_operand(&mut self, operand: &mir::Operand<'tcx>, _: mir::Location) {
                if let mir::Operand::Move(place) = operand
                    && place.projection.is_empty()
                    && self.tracked.contains(&place.local)
                {
                    self.moved = true;
                }
            }
        }
        let mut tracked = Vec::new();
        for (local, names) in &debug_names {
            if !names.iter().any(|(name, span)| is_registered(name, *span)) {
                continue;
            }
            let ty = body.local_decls[*local].ty;
            if ty
                .walk()
                .filter_map(|part| part.as_type())
                .any(|part| matches!(part.kind(), ty::Adt(def, _) if self.explicit_drop(*def)))
            {
                tracked.push(*local);
            }
        }
        let mut moves = Moves {
            tracked,
            moved: false,
        };
        mir::visit::Visitor::visit_body(&mut moves, body);
        if moves.moved {
            return Err("moved observable drop local".into());
        }
        if needed.is_empty() {
            return Ok(());
        }
        for local in needed {
            let Some(names) = debug_names.get(&local) else {
                return Err("temporary observable drop".into());
            };
            if !names.iter().any(|(name, span)| is_registered(name, *span)) {
                return Err("unregistered observable drop".into());
            }
        }
        Ok(())
    }
}
