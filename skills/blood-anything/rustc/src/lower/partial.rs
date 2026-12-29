//! Prove omitted fields are empty at construction or across updates. The type of
//! the partial view alone says nothing about values supplied by a caller.
use super::*;
use crate::LangItem;
use rustc_abi::FieldIdx;
use rustc_middle::mir;
use rustc_span::Symbol;

struct Partial<'tcx> {
    tcx: TyCtxt<'tcx>,
    value: Ty<'tcx>,
    omitted: Vec<FieldIdx>,
}

impl<'tcx> Partial<'tcx> {
    fn new(lower: &Lower<'_, 'tcx>, value: Ty<'tcx>) -> Option<Self> {
        let tcx = lower.tcx;
        let ty::Adt(def, args) = *value.kind() else {
            return None;
        };
        if !def.is_struct()
            || !args.is_empty()
            || def.has_dtor(tcx)
            || !lower.program.types.is_partial_view(value)
        {
            return None;
        }
        let view = lower.program.types.views.get(&def.did())?;
        let mut omitted = Vec::new();
        for (index, field) in def.non_enum_variant().fields.iter_enumerated() {
            let ty = field.ty(tcx, args).skip_normalization();
            if !view.fields.contains_key(&field.name) {
                lower.program.types.option_payload(ty)?;
                omitted.push(index);
            } else if ty.needs_drop(tcx, ty::TypingEnv::fully_monomorphized()) {
                return None;
            }
        }
        (!omitted.is_empty()).then_some(Self {
            tcx,
            value,
            omitted,
        })
    }

    // Follow an acyclic constructor or update. Direct writes to represented
    // fields leave omitted options intact. A transfer must
    // use the same field of the single proven input, never a sibling argument.
    fn produces_empty(&self, id: DefId, input_empty: bool, depth: usize) -> bool {
        let tcx = self.tcx;
        if depth > 8 || !tcx.is_mir_available(id) || tcx.generics_of(id).count() != 0 {
            return false;
        }
        let body = tcx.optimized_mir(id);
        if body.return_ty() != self.value {
            return false;
        }
        let mut empty = HashSet::new();
        if input_empty
            && body.arg_count != 0
            && body.local_decls[mir::Local::from_usize(1)].ty == self.value
        {
            empty.insert(mir::Local::from_usize(1));
        }
        let mut bb = mir::BasicBlock::ZERO;
        let mut visited = HashSet::new();
        while visited.insert(bb) {
            let block = &body.basic_blocks[bb];
            for statement in &block.statements {
                let mir::StatementKind::Assign(assign) = &statement.kind else {
                    if matches!(
                        statement.kind,
                        mir::StatementKind::Nop
                            | mir::StatementKind::StorageLive(_)
                            | mir::StatementKind::StorageDead(_)
                    ) {
                        continue;
                    }
                    return false;
                };
                let (dest, rhs) = &**assign;
                let Some(local) = dest.as_local() else {
                    if let [mir::PlaceElem::Field(field, _)] = dest.projection.as_slice()
                        && body.local_decls[dest.local].ty == self.value
                        && empty.contains(&dest.local)
                        && !self.omitted.contains(field)
                        && let mir::Rvalue::Use(operand, _) = rhs
                        && operand.place().is_some_and(|p| p.as_local().is_some())
                    {
                        continue;
                    }
                    return false;
                };
                let known = match rhs {
                    mir::Rvalue::Use(operand, _) => operand
                        .place()
                        .is_some_and(|p| p.as_local().is_some_and(|l| empty.contains(&l))),
                    mir::Rvalue::Aggregate(kind, operands) => {
                        let mir::AggregateKind::Adt(def, variant, ..) = **kind else {
                            return false;
                        };
                        if body.local_decls[local].ty == self.value {
                            self.omitted.iter().all(|&index| {
                                let Some(place) = operands[index].place() else {
                                    return false;
                                };
                                if !empty.contains(&place.local) {
                                    return false;
                                }
                                match place.projection.as_slice() {
                                    [] => true,
                                    [mir::PlaceElem::Field(field, _)] => {
                                        *field == index
                                            && body.local_decls[place.local].ty == self.value
                                    }
                                    _ => false,
                                }
                            })
                        } else {
                            tcx.is_lang_item(def, LangItem::Option)
                                && tcx.is_lang_item(
                                    tcx.adt_def(def).variant(variant).def_id,
                                    LangItem::OptionNone,
                                )
                        }
                    }
                    _ => return false,
                };
                empty.remove(&local);
                if known {
                    empty.insert(local);
                }
            }
            match &block.terminator().kind {
                mir::TerminatorKind::Return => return empty.contains(&mir::RETURN_PLACE),
                mir::TerminatorKind::Goto { target } => bb = *target,
                mir::TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(next),
                    ..
                } => {
                    let Some(local) = destination.as_local() else {
                        return false;
                    };
                    let ty::FnDef(method, params) = *func.ty(&body.local_decls, tcx).kind() else {
                        return false;
                    };
                    let params = params.skip_binder();
                    let ty = body.local_decls[local].ty;
                    let known = if args.is_empty() && ty == self.value {
                        let Ok(Some(instance)) = ty::Instance::try_resolve(
                            tcx,
                            ty::TypingEnv::fully_monomorphized(),
                            method,
                            params,
                        ) else {
                            return false;
                        };
                        self.produces_empty(instance.def_id(), false, depth + 1)
                    } else {
                        args.is_empty()
                            && ty
                                .ty_adt_def()
                                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::Option))
                            && tcx
                                .trait_of_assoc(method)
                                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Default, tr))
                            && params.type_at(0) == ty
                    };
                    if !known {
                        return false;
                    }
                    empty.insert(local);
                    bb = *next;
                }
                _ => return false,
            }
        }
        false
    }

    fn source(
        &self,
        check: &TypeckResults<'tcx>,
        expr: &'tcx Expr<'tcx>,
        slot: Option<(hir::HirId, Symbol)>,
        depth: usize,
    ) -> bool {
        if depth > 12 || check.expr_ty(expr) != self.value {
            return false;
        }
        match expr.kind {
            E::Call(fun, []) => {
                matches!(*check.expr_ty(fun).kind(), ty::FnDef(id, _) if self.produces_empty(id, false, 0))
            }
            E::MethodCall(_, recv, _, _) => {
                let Some(id) = check.type_dependent_def_id(expr.hir_id) else {
                    return false;
                };
                if self.tcx.lang_items().clone_fn() == Some(id) {
                    return check.expr_ty(recv) == self.value
                        && slot.is_some()
                        && slot == field_key(check, recv);
                }
                self.source(check, recv, slot, depth + 1) && self.produces_empty(id, true, 0)
            }
            E::Path(ref path) if slot.is_none() => {
                let Res::Local(key) = check.qpath_res(path, expr.hir_id) else {
                    return false;
                };
                let Some((_, hir::Node::LetStmt(binding))) = self.tcx.hir_parent_iter(key).next()
                else {
                    return false;
                };
                matches!(binding.pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None) if id == key)
                    && binding
                        .init
                        .is_some_and(|init| self.source(check, init, None, depth + 1))
            }
            _ => false,
        }
    }
}

fn field_key(check: &TypeckResults<'_>, expr: &Expr<'_>) -> Option<(hir::HirId, Symbol)> {
    let E::Field(base, name) = expr.kind else {
        return None;
    };
    let E::Path(ref path) = base.kind else {
        return None;
    };
    if check.expr_ty(base).peel_refs() != check.expr_ty_adjusted(base).peel_refs() {
        return None;
    }
    let Res::Local(key) = check.qpath_res(path, base.hir_id) else {
        return None;
    };
    Some((key, name.name))
}

// Close the invariant over all local body owners, including closures and
// functions that themselves stay TODO. Reject destructuring or a mutable
// escape, since subsequent writes could bypass the direct field accesses.
struct SlotScan<'a, 'tcx> {
    proof: &'a Partial<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    owner: Ty<'tcx>,
    field: Symbol,
    valid: bool,
    initialized: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for SlotScan<'_, 'tcx> {
    fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
        if self.check.pat_ty(pat).peel_refs() == self.owner
            && matches!(pat.kind, PatKind::Struct(..))
        {
            self.valid = false;
        }
        intravisit::walk_pat(self, pat);
    }

    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if !self.valid {
            return;
        }
        match expr.kind {
            E::Struct(_, fields, _) if self.check.expr_ty(expr) == self.owner => {
                self.valid = fields
                    .iter()
                    .find(|f| f.ident.name == self.field)
                    .is_some_and(|f| self.proof.source(self.check, f.expr, None, 0));
                self.initialized |= self.valid;
            }
            E::Field(base, name)
                if name.name == self.field
                    && self.check.expr_ty_adjusted(base).peel_refs() == self.owner =>
            {
                let parent = self.proof.tcx.hir_parent_iter(expr.hir_id).next();
                self.valid = match parent {
                    Some((_, hir::Node::Expr(parent))) => match parent.kind {
                        E::Assign(lhs, rhs, _) if lhs.hir_id == expr.hir_id => {
                            field_key(self.check, lhs).is_some_and(|slot| {
                                self.proof.source(self.check, rhs, Some(slot), 0)
                            })
                        }
                        E::MethodCall(_, receiver, [], _) if receiver.hir_id == expr.hir_id => {
                            self.check.type_dependent_def_id(parent.hir_id)
                                == self.proof.tcx.lang_items().clone_fn()
                        }
                        E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _) => true,
                        _ => false,
                    },
                    _ => false,
                };
            }
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

// The empty Vec may contain type-dependent alignment constants, even
// when its element type is generic. Preserve the types and the variant of
// every intermediate value. Storage, moves and local numbering can differ.
#[derive(Clone, PartialEq)]
enum InitialValue<'tcx> {
    Constant(mir::Const<'tcx>),
    Transmute(Ty<'tcx>, Box<Self>),
    Aggregate(Ty<'tcx>, rustc_abi::VariantIdx, Vec<Self>),
}

// Prove that a nullary method only builds a constant value. Compare with
// Default without relying on a particular sentinel or field layout.
fn constant_adt_result<'tcx>(
    tcx: TyCtxt<'tcx>,
    method: DefId,
    adt: DefId,
) -> Option<InitialValue<'tcx>> {
    if !tcx.is_mir_available(method) {
        return None;
    }
    let body = tcx.optimized_mir(method);
    if body.arg_count != 0 || body.return_ty().ty_adt_def()?.did() != adt {
        return None;
    }
    let mut known = HashMap::<mir::Local, InitialValue<'tcx>>::new();
    let mut block = mir::BasicBlock::ZERO;
    let mut visited = HashSet::new();
    while visited.insert(block) {
        let data = &body.basic_blocks[block];
        for stmt in &data.statements {
            match &stmt.kind {
                mir::StatementKind::Assign(assign) => {
                    let (dest, rhs) = &**assign;
                    let local = dest.as_local()?;
                    let read = |op: &mir::Operand<'tcx>| match op {
                        mir::Operand::Constant(c) => Some(InitialValue::Constant(c.const_)),
                        _ => known.get(&op.place()?.as_local()?).cloned(),
                    };
                    let value = match rhs {
                        mir::Rvalue::Use(source, _) => read(source)?,
                        mir::Rvalue::Cast(mir::CastKind::Transmute, source, ty) => {
                            InitialValue::Transmute(*ty, Box::new(read(source)?))
                        }
                        mir::Rvalue::Aggregate(kind, operands)
                            if let mir::AggregateKind::Adt(_, variant, _, _, None) = **kind =>
                        {
                            InitialValue::Aggregate(
                                body.local_decls[local].ty,
                                variant,
                                operands.iter().map(read).collect::<Option<_>>()?,
                            )
                        }
                        _ => return None,
                    };
                    known.insert(local, value);
                }
                mir::StatementKind::StorageLive(local) | mir::StatementKind::StorageDead(local) => {
                    known.remove(local);
                }
                mir::StatementKind::Nop => {}
                _ => return None,
            }
        }
        match data.terminator().kind {
            mir::TerminatorKind::Return => return known.remove(&mir::RETURN_PLACE),
            mir::TerminatorKind::Goto { target } => block = target,
            _ => return None,
        }
    }
    None
}

impl<'tcx> Lower<'_, 'tcx> {
    // No allocation, element or weak count exists in a fresh Vec, None
    // or Weak. This only proves the field at construction, never a value
    // read from an input view (even if it has length or strong count zero).
    pub(super) fn empty_field_constructor(&self, expr: &'tcx Expr<'tcx>) -> Option<()> {
        let tcx = self.tcx;
        let ty = self.check.expr_ty(expr);
        let ty::Adt(def, params) = *ty.kind() else {
            return None;
        };
        if !self.check.expr_adjustments(expr).is_empty() {
            return None;
        }
        let adt = def.did();
        if tcx.is_lang_item(adt, LangItem::Option) {
            if let E::Path(ref path) = expr.kind
                && let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, expr.hir_id)
                && tcx.is_lang_item(tcx.parent(ctor), LangItem::OptionNone)
            {
                return Some(());
            }
        } else if tcx.is_diagnostic_item(sym::Vec, adt) {
            if !self.program.types.global_allocator(params) {
                return None;
            }
        } else {
            self.program.types.weak_target(ty)?;
        }
        let E::Call(callee, []) = expr.kind else {
            return None;
        };
        let E::Path(ref path) = callee.kind else {
            return None;
        };
        let Res::Def(DefKind::AssocFn, method) = self.check.qpath_res(path, callee.hir_id) else {
            return None;
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let default = tcx.get_diagnostic_item(sym::default_fn)?;
        let provider = ty::Instance::try_resolve(tcx, env, default, tcx.mk_args(&[ty.into()]))
            .ok()??
            .def_id();
        let args = self.check.node_args(callee.hir_id);
        let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
        if !self.check.expr_adjustments(callee).is_empty() || provider.krate != adt.krate {
            return None;
        }
        let empty = constant_adt_result(tcx, provider, adt)?;
        if method == default && instance.def_id() == provider {
            return Some(());
        }
        (instance.def_id() == method
            && tcx.trait_of_assoc(method).is_none()
            && tcx
                .type_of(tcx.impl_of_assoc(method)?)
                .skip_binder()
                .ty_adt_def()?
                .did()
                == adt
            && constant_adt_result(tcx, method, adt)? == empty)
            .then_some(())
    }

    pub(super) fn empty_partial_is_inert(&self, value: Ty<'tcx>) -> bool {
        Partial::new(self, value).is_some()
    }

    pub(super) fn empty_partial_input(&self, expr: &'tcx Expr<'tcx>, ty: Ty<'tcx>) -> bool {
        let Some(proof) = Partial::new(self, ty) else {
            return false;
        };
        if proof.source(self.check.hir(), expr, None, 0) {
            return true;
        }
        let mut current = expr;
        while let E::MethodCall(_, recv, _, _) = current.kind {
            if self.check.type_dependent_def_id(current.hir_id) == self.tcx.lang_items().clone_fn()
            {
                let Some(slot) = field_key(self.check.hir(), recv) else {
                    return false;
                };
                return proof.source(self.check.hir(), expr, Some(slot), 0)
                    && self.private_empty_slot(recv);
            }
            current = recv;
        }
        false
    }

    pub(super) fn private_empty_slot(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let E::Field(base, field) = expr.kind else {
            return false;
        };
        if !self.local_field_place(expr) {
            return false;
        }
        let owner = self.check.expr_ty(base).peel_refs();
        let ty::Adt(def, args) = *owner.kind() else {
            return false;
        };
        let Some(local) = def.did().as_local() else {
            return false;
        };
        if !args.is_empty()
            || !def.is_struct()
            || def.has_dtor(self.tcx)
            || self.tcx.effective_visibilities(()).is_exported(local)
            || !def.non_enum_variant().fields.iter().any(|f| {
                f.name == field.name
                    && !f.vis.is_public()
                    && f.ty(self.tcx, args).skip_normalization() == self.check.expr_ty(expr)
            })
        {
            return false;
        }
        let Some(proof) = Partial::new(self, self.check.expr_ty(expr)) else {
            return false;
        };
        let Some(clone_fn) = self.tcx.lang_items().clone_fn() else {
            return false;
        };
        // The invariant must survive Clone everywhere, including in other
        // bodies and in a derived Clone of the containing owner.
        if !self.partial_view_clone_exact(proof.value, clone_fn, 0, &mut HashSet::new(), true) {
            return false;
        }
        let mut initialized = false;
        for id in self.tcx.hir_body_owners() {
            if self
                .tcx
                .impl_of_assoc(id.to_def_id())
                .is_some_and(|imp| self.program.types.derived_clone(imp, clone_fn))
            {
                continue;
            }
            let mut scan = SlotScan {
                proof: &proof,
                owner,
                field: field.name,
                check: self.tcx.typeck(id),
                valid: true,
                initialized: false,
            };
            intravisit::Visitor::visit_body(&mut scan, self.tcx.hir_body_owned_by(id));
            if !scan.valid {
                return false;
            }
            initialized |= scan.initialized;
        }
        initialized
    }
}
