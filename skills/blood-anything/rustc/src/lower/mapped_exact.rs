//! Preserve lazy slice maps passed to a consuming exact-size iterator method.
//! Mapping can need a service (for example a math intrinsic). The ordinary
//! Iterator witness has no effects, so specialize the two loop polls and
//! carry the mapper's requirements on that private copy of the consumer.
use super::*;

pub(super) struct Poll {
    parameter: u32,
    function: String,
    used: bool,
}

// The consumer's failure channel can be forwarded directly only in tail
// position. Do not elide a catch, a result capture or a closure boundary.
fn forwards(expr: &Expr<'_>, site: hir::HirId) -> bool {
    if expr.hir_id == site {
        return true;
    }
    match expr.kind {
        E::Block(block, None) => block.expr.is_some_and(|e| forwards(e, site)),
        E::Match(_, arms, MatchSource::Normal) => arms.iter().any(|arm| forwards(arm.body, site)),
        E::DropTemps(inner) | E::Use(inner, _) => forwards(inner, site),
        _ => false,
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn exact_poll(
        &mut self,
        index: u32,
        owner: DefId,
        next: DefId,
        state: &str,
    ) -> String {
        if let Some(poll) = &mut self.mapped_poll
            && poll.parameter == index
        {
            poll.used = true;
            return format!("{}(mut {state})", poll.function);
        }
        let witness = self.iterator_next_witness(owner, next);
        format!("{witness}.next(mut {state})")
    }

    pub(super) fn mapped_exact_call(
        &mut self,
        site: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        let [iter, rest @ ..] = args else { return None };
        if self.mapped_poll.is_some() || !self.key.is_original() || self.expr_local(recv).is_none()
        {
            return None;
        }
        let tcx = self.tcx;
        let id = self.check.type_dependent_def_id(site.hir_id)?;
        if !id.is_local() || tcx.trait_of_assoc(id).is_some() || id == self.id {
            return None;
        }
        let local = self.expr_local(iter);
        let map = match local {
            Some(k) => *self.lazy_iterators.get(&k)?,
            None => iter,
        };
        let E::MethodCall(_, source, [callback], _) = map.kind else {
            return None;
        };
        let E::MethodCall(_, slice, widths, _) = source.kind else {
            return None;
        };
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        if !self.iterator_method(map, "map")
            || self.in_closure
            || !forwards(
                tcx.hir_body_owned_by(self.id.expect_local()).value,
                site.hir_id,
            )
            || !tcx.closure_captures(closure.def_id).is_empty()
            || !self.check.expr_adjustments(recv).is_empty()
            || !self.check.expr_adjustments(iter).is_empty()
            || self.expr_local(slice).is_none()
            || !crate::types::shared_slice(self.check.expr_ty(slice))
        {
            return None;
        }
        let ty::Slice(element) = *self.check.expr_ty(slice).peel_refs().kind() else {
            return None;
        };
        let method = self.check.type_dependent_def_id(source.hir_id)?;
        let chunk = match widths {
            [] if self.inherent_slice_method(method, &["iter"]) && self.closed_copy(element) => {
                None
            }
            [size]
                if self.inherent_slice_method(method, &["chunks_exact"])
                    && element == tcx.types.u8
                    && (self.expr_local(size).is_some() || matches!(size.kind, E::Lit(_))) =>
            {
                Some(size)
            }
            _ => return None,
        };
        let body = tcx.hir_body(closure.body);
        let [input] = body.params else { return None };
        let binding = match (chunk, input.pat.kind) {
            (None, PatKind::Ref(inner, ..)) => inner,
            (Some(_), _) => input.pat,
            _ => return None,
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = binding.kind else {
            return None;
        };
        let E::Call(fun, [value]) = body.value.kind else {
            return None;
        };
        let ty::FnDef(project, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        if !project.is_local()
            || tcx.def_kind(project) != DefKind::Fn
            || tcx.generics_of(project).count() != 0
            || !self.check.expr_adjustments(value).is_empty()
            || !self.check.expr_adjustments(body.value).is_empty()
        {
            return None;
        }
        if chunk.is_some() {
            let E::Call(ctor, [read]) = value.kind else {
                return None;
            };
            let ty::FnDef(ctor_id, _) = *self.check.expr_ty(ctor).kind() else {
                return None;
            };
            let E::Call(reader, [bytes]) = read.kind else {
                return None;
            };
            let ty::FnDef(read_id, _) = *self.check.expr_ty(reader).kind() else {
                return None;
            };
            if !matches!(tcx.def_kind(ctor_id), DefKind::Ctor(..))
                || !pod::verified_bytemuck(tcx, read_id, "bytemuck::pod_read_unaligned")
                || self.expr_local(bytes) != Some(key)
                || !self.closed_copy(self.check.expr_ty(value))
            {
                return None;
            }
        } else if self.expr_local(value) != Some(key) || self.check.expr_ty(value) != element {
            return None;
        }
        let target = Key::original(id);
        let f = self.program.functions.get(&target)?;
        let outer = &self.program.functions[&self.key];
        let callback = self.program.functions.get(&Key::original(project))?;
        let item = self.check.expr_ty(body.value);
        let sig = normalized_signature(tcx, target).ok()?;
        let [owner, cursor, scalars @ ..] = sig.inputs() else {
            return None;
        };
        let ty::Param(p) = cursor.kind() else {
            return None;
        };
        let actual = self.check.node_args(site.hir_id);
        let iterator = tcx.lang_items().iterator_trait()?;
        let exact = f.traits.iter().find_map(|&(tr, i)| {
            (i == p.index
                && tr.krate == iterator.krate
                && tcx.item_name(tr).as_str() == "ExactSizeIterator")
                .then_some(tr)
        })?;
        if actual.len() != 2
            || !actual[0].as_type()?.is_param(0)
            || p.index != 1
            || actual[1].as_type()? != self.check.expr_ty(map)
            || f.params.len() != args.len() + 1
            || f.generics.len() != 2
            || outer.generics.first() != f.generics.first()
            || !f.owned.contains(&0)
            || !f.owned.contains(&1)
            || !f.effects.mutable.is_empty()
            || f.output != "()"
            || f.error != outer.error
            || f.caller_context.is_some()
            || callback.caller_context.is_some()
            || callback.error.is_some()
            || !callback.effects.mutable.is_empty()
            || !callback.effects.fails.is_empty()
            || !self.closed_copy(item)
            || item.has_non_region_param()
            || element.has_non_region_param()
            || *owner != self.check.expr_ty(recv)
            || scalars.len() != rest.len()
            || scalars
                .iter()
                .zip(rest)
                .any(|(ty, e)| !ty.is_integral() || *ty != self.check.expr_ty(e))
            || f.traits
                .iter()
                .any(|&(tr, i)| i == p.index && tr != iterator && tr != exact)
        {
            return None;
        }
        if let Some(k) = local {
            self.lazy_iterators.remove(&k);
        }
        Some((|| {
            let suffix = format!("{}_{}", outer.name, site.hir_id.local_id.as_u32());
            let name = format!("BaMappedSlice_{suffix}");
            let poll = format!("baPoll_{suffix}");
            let helper = format!("baConsume_{suffix}");
            let item = self.ty(item)?;
            let elem = self.ty(element)?;
            let len = crate::types::trait_name(tcx, exact);
            let data = self.expr(slice)?;
            let width = match chunk {
                None => "1u64".to_owned(),
                Some(size) => self.expr(size)?,
            };
            let input = if chunk.is_some() {
                "cursor.data[start..cursor.at]"
            } else {
                "cursor.data[start]"
            };
            self.bindings.insert(key, "mappedInput".into());
            let projected = self.expr(body.value);
            self.bindings.remove(&key);
            let projected = projected?;
            let effects = callback
                .effects
                .needs
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let needs = if effects.is_empty() {
                String::new()
            } else {
                format!(" needs {{ {effects} }}")
            };
            let mut consumer = Lower::new(self.program, target);
            consumer.mapped_poll = Some(Poll {
                parameter: p.index,
                function: poll.clone(),
                used: false,
            });
            let code = consumer.expr(tcx.hir_body_owned_by(id.expect_local()).value)?;
            if consumer.blocked.is_some()
                || consumer.operations.iter().any(|op| op.owner == iterator)
                || !consumer.mapped_poll.as_ref().is_some_and(|poll| poll.used)
            {
                return Err("unsupported mapped iterator operation".into());
            }
            let code = consumer.wrap_prologue(code);
            let mut specialized = crate::program::Function {
                name: helper.clone(),
                generics: vec![f.generics[0].clone()],
                params: f.params.clone(),
                output: f.output.clone(),
                owned: f.owned.clone(),
                effects: f.effects.clone(),
                ..Default::default()
            };
            specialized.params[1].1 = name.clone();
            specialized
                .effects
                .needs
                .extend(callback.effects.needs.iter().cloned());
            let consumer = specialized.code(&code, false, true, None, false);
            let declaration = format!(
                "priv struct {name} {{ data: [{elem}], at: u64, step: u64 }}
impl {len} for {name} {{
    fn len(arg0: Self) -> u64 {{ (arg0.data.len() - arg0.at) / arg0.step }}
}}
priv fn {poll}(mut cursor: {name}) -> Option<{item}>{needs} {{
    if cursor.data.len() - cursor.at < cursor.step {{ return .None }}
    let start = cursor.at
    cursor.at = start + cursor.step
    let mappedInput = {input}
    .Some({projected})
}}
{consumer}"
            );
            self.program
                .types
                .witness_declarations
                .borrow_mut()
                .insert(name.clone(), declaration);
            self.calls.push(Call {
                target,
                handles_error: false,
                origins: vec![None; f.params.len()],
            });
            let step = self.unique_local(format!("baStep{}", site.hir_id.local_id.as_u32()));
            let cursor = self.unique_local(format!("baCursor{}", site.hir_id.local_id.as_u32()));
            let mut args = vec![
                format!("move {}", self.expr(recv)?),
                format!("move {cursor}"),
            ];
            for arg in rest {
                args.push(self.expr(arg)?);
            }
            let propagate = if f.effects.fails.is_empty() { "" } else { "?" };
            Ok(block(&[
                format!("let {step}: u64 = {width}"),
                format!("assert {step} > 0u64"),
                format!("let {cursor} = {name} {{ data: {data}, at: 0u64, step: {step} }}"),
                format!("{helper}({}){propagate}", args.join(", ")),
            ]))
        })())
    }
}
