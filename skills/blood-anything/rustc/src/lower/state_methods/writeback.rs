use super::*;
use crate::program::{Call, strip_trivial_hir};

fn passes(check: &ty::TypeckResults<'_>, arg: &Expr<'_>, param: &hir::Param<'_>) -> bool {
    matches!(param.pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None)
        if matches!(arg.kind, E::Path(ref path) if check.qpath_res(path, arg.hir_id) == Res::Local(id)))
        && check.expr_adjustments(arg).is_empty()
}

// Follow the first constructor argument to a field. A constructor may
// delegate to another constructor with independently created arguments,
// but must never inspect, clone, replace or otherwise use that argument.
fn carrier_field(tcx: TyCtxt<'_>, id: DefId, depth: usize) -> Option<String> {
    if depth == 0 || track_caller(tcx, id) || tcx.trait_of_assoc(id).is_some() {
        return None;
    }
    let id = id.as_local()?;
    let check = tcx.typeck(id);
    let body = tcx.hir_body_owned_by(id);
    let first = body.params.first()?;
    let tail = strip_trivial_hir(body.value);
    match tail.kind {
        E::Struct(_, fields, hir::StructTailExpr::None) if fields.len() == body.params.len() => {
            let mut field = None;
            for item in fields {
                let source = body
                    .params
                    .iter()
                    .position(|p| passes(check, item.expr, p))?;
                if source == 0 && field.replace(ident(item.ident)).is_some() {
                    return None;
                }
            }
            field
        }
        E::Call(fun, [arg, rest @ ..]) if body.params.len() == 1 && passes(check, arg, first) => {
            let ty::FnDef(next, _) = *check.expr_ty(fun).kind() else {
                return None;
            };
            if !matches!(fun.kind, E::Path(_))
                || !rest.iter().all(|expr| {
                    !check.expr_ty(expr).has_non_region_param()
                        && check.expr_adjustments(expr).is_empty()
                        && match expr.kind {
                            E::Path(ref path) => matches!(
                                check.qpath_res(path, expr.hir_id),
                                Res::Def(hir::def::DefKind::Ctor(..), _)
                            ),
                            E::Call(f, []) => {
                                matches!(f.kind, E::Path(_))
                                    && matches!(check.expr_ty(f).kind(), ty::FnDef(..))
                                    && !check.expr_ty(f).has_non_region_param()
                            }
                            _ => false,
                        }
                })
            {
                return None;
            }
            carrier_field(tcx, next, depth - 1)
        }
        _ => None,
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // Specialize a consuming generic call with an exclusive borrow of a
    // local Vec. Blood cannot put a loan in a struct. Move its storage into
    // the carrier for the call and restore it before inspecting the Result.
    // Use a separate witness: the Rust argument is &mut Vec, not Vec.
    pub(in crate::lower) fn loan_writeback(
        &mut self,
        site: &Expr<'tcx>,
        key: Key<'tcx>,
        types: ty::GenericArgsRef<'tcx>,
        args: &[&'tcx Expr<'tcx>],
    ) -> Option<String> {
        let [borrow, value] = args else { return None };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = borrow.kind else {
            return None;
        };
        let local = self.expr_local(place)?;
        if !matches!(self.tcx.hir_node(local), hir::Node::Pat(pat)
            if matches!(pat.kind, PatKind::Binding(hir::BindingMode::MUT, _, _, None)))
        {
            return None;
        }
        let vec = self.check.expr_ty(place);
        let ty::Adt(def, params) = *vec.kind() else {
            return None;
        };
        let tcx = self.tcx;
        let buffer = self.program.functions[&self.key]
            .buffer
            .as_ref()
            .filter(|b| {
                b.binding == local && b.record == def.did() && b.loans.contains(&site.hir_id)
            });
        let target = self.program.functions.get(&key)?;
        let operation = target.loan_operations.first()?;
        if !self.key.is_original()
            || self.in_closure
            || !(buffer.is_some()
                || (tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                    && params.type_at(0) == tcx.types.u8
                    && self.program.types.global_allocator(params)))
            || self.origins.contains_key(&local)
            || self.bindings.contains_key(&local)
            || self.expr_local(value).is_none()
            || self.check.expr_ty_adjusted(value) != self.check.expr_ty(value)
            || self.check.expr_adjustments(value).iter().any(|adj| {
                !matches!(
                    adj.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
            || types.len() != 2
            || types.types().count() != 2
            || types.type_at(0) != self.check.expr_ty(borrow)
            || !matches!(self.check.expr_ty(value).kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == types.type_at(1))
            || target.loan_operations.len() != 1
            || operation.storage != Storage::Owned
            || target.todo.is_some()
            || target.caller_context.is_some()
            || !target.owned.contains(&0)
            || target.params.len() != 2
        {
            return None;
        }
        let receiver_type = match types.type_at(1).kind() {
            ty::Param(param) => type_param_name(param.name, param.index),
            _ if buffer.is_some() => self.ty(types.type_at(1)).ok()?,
            _ => return None,
        };
        let id = key.id.as_local()?;
        let body = tcx.hir_body_owned_by(id);
        let [owner, input] = body.params else {
            return None;
        };
        let E::Block(block_body, None) = body.value.kind else {
            return None;
        };
        let [stmt] = block_body.stmts else {
            return None;
        };
        let StmtKind::Let(binding) = stmt.kind else {
            return None;
        };
        let init = binding.init?;
        let E::Call(fun, [arg]) = init.kind else {
            return None;
        };
        let E::MethodCall(_, receiver, [_], _) = block_body.expr?.kind else {
            return None;
        };
        let check = tcx.typeck(id);
        let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind() else {
            return None;
        };
        let constructor = self.program.functions.get(&Key::original(ctor))?;
        if !matches!(fun.kind, E::Path(_))
            || !passes(check, arg, owner)
            || !matches!(receiver.kind, E::Path(ref path) if matches!(input.pat.kind,
                PatKind::Binding(_, k, _, None) if check.qpath_res(path, receiver.hir_id) == Res::Local(k)))
            || constructor.generics.len() != 1
            || constructor.params.len() != 1
            || !constructor.owned.contains(&0)
            || constructor.todo.is_some()
            || constructor.error.is_some()
            || constructor.caller_context.is_some()
            || !matches!(check.expr_ty(arg).kind(), ty::Param(p) if p.index == 0)
            || !matches!(check.expr_ty(receiver).peel_refs().kind(), ty::Param(p) if p.index == 1)
        {
            return None;
        }
        let field = carrier_field(tcx, ctor, 8)?;
        let substituted = tcx.mk_args(&[vec.into(), types.type_at(1).into()]);
        let host = ty::EarlyBinder::bind(tcx, check.expr_ty(init))
            .instantiate(tcx, substituted)
            .skip_normalization();
        let ty::Adt(carrier, arguments) = *host.kind() else {
            return None;
        };
        if !carrier
            .all_fields()
            .any(|f| ident(f.name) == field && f.ty(tcx, arguments).skip_normalization() == vec)
        {
            return None;
        }
        let mut specialized = operation.clone();
        specialized.name.push_str("_borrowed");
        let storage = self.ty(vec).ok()?;
        specialized.host = if buffer.is_some() {
            let ty::Adt(_, args) = *check.expr_ty(init).kind() else {
                return None;
            };
            let [owner, mode] = args.types().collect::<Vec<_>>()[..] else {
                return None;
            };
            if owner != check.expr_ty(arg) || mode.has_non_region_param() {
                return None;
            }
            format!(
                "{}<{storage}, {}>",
                self.program.types.name(carrier.did()).ok()?,
                self.ty(mode).ok()?
            )
        } else {
            self.ty(host).ok()?
        };
        specialized.receiver = receiver_type;
        specialized.storage = if let Some(buffer) = buffer {
            Storage::Buffered(buffer.loans.iter().position(|&id| id == site.hir_id)?)
        } else {
            Storage::Writeback
        };
        let writer = self.local_name(local);
        let out = self.unique_local("baRestored".into());
        let start = self.unique_local("baOwner".into());
        let value_name = self.expr(value).ok()?;
        let code = block(&[
            format!(
                "let {start} = {}<{storage}>(move {writer})",
                constructor.name
            ),
            format!(
                "let {out} = {}_restore<{}, {}, {}, {}>({value_name}, move {start})",
                specialized.name,
                specialized.receiver,
                specialized.host,
                specialized.error,
                specialized.provider()
            ),
            format!("{writer} = move {out}.0.{field}"),
            format!("move {out}.1"),
        ]);
        self.std_results.insert(site.hir_id);
        self.calls.push(Call {
            target: key,
            handles_error: true,
            origins: vec![None, self.origin(value)],
        });
        self.loan_operations.insert(specialized);
        Some(code)
    }
}
