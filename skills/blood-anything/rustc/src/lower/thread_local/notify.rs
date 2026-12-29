//! Copy the callback out of its LocalKey before invoking it. The original
//! argument slots stay in Rust, including the identity of &Rc and &str.
//! With no Drop glue, a skipped by-value event only needs its ticket retired.
use super::*;
use crate::lower::rc_dispatch::parameter;
use crate::program::{builtin_reborrow, some_binding};
use crate::types::Types;
use rustc_middle::mir;

pub(crate) struct ThreadNotify {
    key: DefId,
    optional_access: bool,
    owned: Vec<bool>,
    forward: Option<(DefId, hir::HirId)>,
}

fn get_callback<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    reader: &Expr<'tcx>,
    state: Ty<'tcx>,
) -> Option<()> {
    let (method, site) = match reader.kind {
        E::Path(ref path) => {
            let Res::Def(DefKind::AssocFn, id) = check.qpath_res(path, reader.hir_id) else {
                return None;
            };
            (id, reader.hir_id)
        }
        E::Closure(closure) => {
            let body = tcx.hir_body(closure.body);
            let call = access::tail(check, body.value)?;
            let E::MethodCall(_, target, [], _) = call.kind else {
                return None;
            };
            if !access::local(target, access::binding(body)?)
                || !builtin_reborrow(check.expr_adjustments(target))
                || !check.expr_adjustments(call).is_empty()
            {
                return None;
            }
            (check.type_dependent_def_id(call.hir_id)?, call.hir_id)
        }
        _ => return None,
    };
    let cell = tcx
        .type_of(tcx.impl_of_assoc(method)?)
        .skip_binder()
        .ty_adt_def()?;
    (tcx.is_diagnostic_item(sym::Cell, cell.did())
        && state.ty_adt_def()? == cell
        && tcx.trait_of_assoc(method).is_none()
        && tcx.item_name(method).as_str() == "get"
        && owner::resolves(tcx, check, site, method))
    .then_some(())
}

// Validate the indirect call independently of block layout and the
// inlining of LocalKey::with or Cell::get.
fn invokes_pointer<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, pointer: Ty<'tcx>) -> bool {
    if !tcx.is_mir_available(id) {
        return true;
    }
    let body = tcx.optimized_mir(id);
    body.basic_blocks.iter().any(|block| {
        let mir::TerminatorKind::Call { func, .. } = &block.terminator().kind else {
            return false;
        };
        let called = func.ty(&body.local_decls, tcx);
        tcx.erase_and_anonymize_regions(called) == tcx.erase_and_anonymize_regions(pointer)
    })
}

fn success<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    pat: &Pat<'tcx>,
    optional_access: bool,
) -> Option<hir::HirId> {
    if !optional_access {
        return some_binding(tcx, check, pat);
    }
    let PatKind::TupleStruct(ref path, [inner], dots) = pat.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, pat.hir_id) else {
        return None;
    };
    if dots.as_opt_usize().is_some() || !tcx.is_lang_item(tcx.parent(id), crate::LangItem::ResultOk)
    {
        return None;
    }
    some_binding(tcx, check, inner)
}

fn read_pointer<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    source: &'tcx Expr<'tcx>,
) -> Option<(DefId, bool, Ty<'tcx>)> {
    let tcx = types.tcx;
    let E::MethodCall(_, receiver, [reader], _) = source.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(source.hir_id)?;
    let (key, args, _) =
        thread_key(tcx, check, method, receiver, check.expr_ty(receiver)).ok()??;
    let optional_access = match tcx.item_name(method).as_str() {
        "with" => false,
        "try_with" => true,
        _ => return None,
    };
    let state = args.type_at(0);
    get_callback(tcx, check, reader, state)?;
    let ty::Adt(_, fields) = *state.kind() else {
        return None;
    };
    let pointer = types.option_payload(fields.type_at(0))?;
    let ty::FnPtr(_, header) = *pointer.kind() else {
        return None;
    };

    (check.expr_adjustments(source).is_empty()
        && builtin_reborrow(check.expr_adjustments(receiver))
        && owner::resolves(tcx, check, source.hir_id, method)
        && !header.safety().is_unsafe()
        && !header.c_variadic())
    .then_some((key, optional_access, pointer))
}

fn empty(expr: &Expr<'_>) -> bool {
    match expr.kind {
        E::Tup([]) => true,
        E::Block(block, None) if block.stmts.is_empty() => block.expr.is_none_or(empty),
        _ => false,
    }
}

fn branch<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, &'tcx Pat<'tcx>, &'tcx Expr<'tcx>)> {
    match expr.kind {
        E::If(cond, yes, other) if other.is_none_or(empty) => {
            let E::Let(test) = cond.kind else { return None };
            Some((test.init, test.pat, yes))
        }
        E::Match(source, [yes, no], MatchSource::Normal)
            if yes.guard.is_none() && no.guard.is_none() && empty(no.body) =>
        {
            let absent = match no.pat.kind {
                PatKind::Wild => true,
                PatKind::Expr(p)
                    if let PatExprKind::Path(ref path) = p.kind
                        && let Res::Def(DefKind::Ctor(..), id) =
                            check.qpath_res(path, p.hir_id) =>
                {
                    tcx.is_lang_item(tcx.parent(id), crate::LangItem::OptionNone)
                }
                _ => false,
            };
            absent.then_some((source, yes.pat, yes.body))
        }
        _ => None,
    }
}

impl ThreadNotify {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let mut seen = HashSet::new();
        let mut forward = None;
        let mut prefix = usize::MAX;
        while seen.insert(body.id()) {
            let id = body.id().hir_id.owner.def_id;
            let env = ty::TypingEnv::post_analysis(tcx, id);
            let check = tcx.typeck_body(body.id());
            let E::Block(block, None) = body.value.kind else {
                return None;
            };
            let (alias, expr) = match (block.stmts, block.expr) {
                ([stmt], Some(tail))
                    if let StmtKind::Let(local) = stmt.kind
                        && local.els.is_none() =>
                {
                    let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = local.pat.kind
                    else {
                        return None;
                    };
                    (Some((binding, local.init?)), tail)
                }
                _ => (None, access::tail(check, body.value)?),
            };
            if body.params.is_empty()
                || !check.expr_ty(expr).is_unit()
                || track_caller(tcx, id.to_def_id())
                || body.params.iter().any(|p| {
                    let ty = check.pat_ty(p.pat);
                    !matches!(
                        p.pat.kind,
                        PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                    ) || ty.needs_drop(tcx, env)
                        || !(matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Not) | ty::Adt(..))
                            || tcx.type_is_copy_modulo_regions(env, ty))
                })
            {
                return None;
            }
            if alias.is_none()
                && let E::Call(callee, [first, rest @ ..]) = expr.kind
            {
                let E::Path(ref path) = callee.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, target) = check.qpath_res(path, callee.hir_id) else {
                    return None;
                };
                if !owner::resolves(tcx, check, callee.hir_id, target) {
                    return None;
                }
                // Each forwarded argument needs the same original place.
                // Extra Copy parameters may be inert tags.
                let mut common = 0;
                for (i, arg) in std::iter::once(first).chain(rest).enumerate() {
                    if !builtin_reborrow(check.expr_adjustments(arg))
                        || tcx.erase_and_anonymize_regions(check.expr_ty(arg))
                            != tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(arg))
                    {
                        return None;
                    }
                    let slot = parameter(body, arg);
                    if slot == Some(i) && common == i {
                        common += 1;
                    } else if !matches!(arg.kind, E::Lit(_)) {
                        return None;
                    }
                }
                prefix = prefix.min(common);
                forward.get_or_insert((target, first.hir_id));
                body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
                continue;
            }
            let (init, pat, yes) = branch(tcx, check, expr)?;
            let source = match alias {
                Some((binding, read)) if access::local(init, binding) => read,
                Some(_) => return None,
                None => init,
            };
            let (key, optional_access, pointer) = read_pointer(types, check, source)?;
            let ty::FnPtr(signature, _) = *pointer.kind() else {
                return None;
            };
            let binding = success(tcx, check, pat, optional_access)?;
            let call = access::tail(check, yes)?;
            let E::Call(function, arguments) = call.kind else {
                return None;
            };
            if !access::local(function, binding)
                || !check.expr_adjustments(function).is_empty()
                || !check.expr_adjustments(init).is_empty()
                || !signature.skip_binder().output().is_unit()
                || arguments.is_empty()
                || arguments.len() > prefix
                || tcx.erase_and_anonymize_regions(check.expr_ty(function))
                    != tcx.erase_and_anonymize_regions(pointer)
                || !invokes_pointer(tcx, id.to_def_id(), pointer)
            {
                return None;
            }
            let mut owned = Vec::new();
            for (i, arg) in arguments.iter().enumerate() {
                let ty = check.expr_ty(arg);
                if parameter(body, arg) != Some(i)
                    || !builtin_reborrow(check.expr_adjustments(arg))
                    || tcx.erase_and_anonymize_regions(ty)
                        != tcx.erase_and_anonymize_regions(check.expr_ty_adjusted(arg))
                    || ty.has_non_region_param()
                {
                    return None;
                }
                owned.push(match ty.kind() {
                    ty::Ref(_, _, hir::Mutability::Not) => false,
                    ty::Adt(def, _)
                        if def.is_enum() && !tcx.type_is_copy_modulo_regions(env, ty) =>
                    {
                        true
                    }
                    _ => return None,
                });
            }
            return Some(Self {
                key,
                optional_access,
                owned,
                forward,
            });
        }
        None
    }

    pub(crate) fn input(&self, types: &Types<'_>, index: usize) -> Option<(String, bool)> {
        let owned = *self.owned.get(index)?;
        let ty = format!("BaThreadEvent{}_{}", self.key.index.as_u32(), index);
        let mode = if owned { "linear " } else { "" };
        types
            .witness_declarations
            .borrow_mut()
            .entry(ty.clone())
            .or_insert_with(|| format!("pub {mode}struct {ty} {{ token: u64 }}"));
        Some((ty, owned))
    }

    pub(crate) fn direct(&self) -> bool {
        self.forward.is_none()
    }

    pub(in crate::lower) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.key == next.key
            && self.owned == next.owned
            && self.optional_access == next.optional_access
            && args
                .first()
                .is_some_and(|first| self.forward == Some((id, first.hir_id)))
    }

    pub(in crate::lower) fn argument(
        &self,
        index: usize,
        params: &[(String, String)],
    ) -> Option<String> {
        let owned = *self.owned.get(index)?;
        let name = &params.get(index)?.0;
        Some(if owned {
            format!("move {name}")
        } else {
            name.clone()
        })
    }
}

impl Lower<'_, '_> {
    pub(crate) fn thread_notify_body(&mut self, proof: &ThreadNotify) -> Code {
        let types = &self.program.types;
        let handle = owner::callback_handle(types, proof.key);
        let access = if proof.optional_access {
            "TryNotify"
        } else {
            "Notify"
        };
        let service = format!("BaThread{access}{}", proof.key.index.as_u32());
        if self.unique_local(service.clone()) != service {
            return Err("thread-local notification service name collision".into());
        }
        let params = &self.program.functions[&self.key].params;
        let mut inputs = Vec::new();
        let mut values = Vec::new();
        let mut skipped = Vec::new();
        let mut unused = Vec::new();
        for (index, &owned) in proof.owned.iter().enumerate() {
            let mode = if owned { "move " } else { "" };
            let input = format!("{mode}a{index}: {}", params[index].1);
            let value = proof
                .argument(index, params)
                .ok_or("missing notification argument")?;
            if owned {
                skipped.push(input.clone());
                unused.push(value.clone());
            }
            inputs.push(input);
            values.push(value);
        }
        let (skip, absent) = if skipped.is_empty() {
            (String::new(), "()".to_owned())
        } else {
            (
                format!("\n    fn skip({});", skipped.join(", ")),
                format!("{service}.skip({})", unused.join(", ")),
            )
        };
        let key = self.tcx.def_path_str(proof.key);
        let read = if proof.optional_access {
            "try_with (unavailable means None)"
        } else {
            "with"
        };
        let declaration = format!(
            "pub service {service} {{
    // {key}.{read} copies the pointer. Invoke that copy after leaving the key.
    fn read() -> Option<{handle}>;
    fn invoke(callback: {handle}, {}) -> bool;{skip}
}}",
            inputs.join(", ")
        );
        if types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| declaration.clone())
            != &declaration
        {
            return Err("incompatible thread-local notification".into());
        }
        self.effects.needs.insert(service.clone());
        let snapshot = self.unique_local("baSnapshot".into());
        let callback = self.unique_local("baCallback".into());
        Ok(format!(
            "{{
    let {snapshot}: Option<{handle}> = {service}.read()
    match {snapshot} {{
        .Some({callback}) => {{ assert {service}.invoke({callback}, {}) }},
        .None => {absent},
    }}
}}",
            values.join(", ")
        ))
    }
}
