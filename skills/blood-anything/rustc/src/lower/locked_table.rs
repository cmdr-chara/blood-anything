//! A shared view of a single-vector record carries its Rust allocation
//! metadata alongside the values. A static RwLock supplies both under one
//! guard. Blood runs the actual accessor, update and recursion.
use super::*;
use crate::program::{builtin_reborrow, direct_tail, local_path_binding};
use crate::types::{
    NumBigIntKind, Types, num_bigint_kind,
    owned_chain::{binding, last},
};
use hir::intravisit::Visitor;

pub(crate) struct TableCapacity {
    field: String,
    max: u64,
}

impl TableCapacity {
    fn layout<'tcx>(types: &Types<'tcx>, owner: Ty<'tcx>) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        if !def.did().is_local()
            || !def.is_struct()
            || !args.is_empty()
            || def.has_dtor(tcx)
            || def.repr().packed()
        {
            return None;
        }
        let [field] = &def.non_enum_variant().fields.raw[..] else {
            return None;
        };
        let vector = field.ty(tcx, args).skip_normalization();
        let element = types.vec_element(vector)?;
        let ty::Adt(_, params) = *vector.kind() else {
            return None;
        };
        if !types.global_allocator(params)
            || num_bigint_kind(tcx, element) != Some(NumBigIntKind::Uint)
            || element.is_ref()
        {
            return None;
        }
        let bytes = layout_bytes(tcx, element)?;
        let bound = (1u64 << (tcx.data_layout.pointer_size().bits() - 1)) - 1;
        Some(Self {
            field: ident(field.name),
            max: bound.checked_div(bytes)?,
        })
    }

    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        input: Ty<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<Self> {
        let ty::Ref(_, owner, hir::Mutability::Not) = *input.kind() else {
            return None;
        };
        if !output.is_usize() {
            return None;
        }
        let tcx = types.tcx;
        let call = direct_tail(body.value)?;
        let E::MethodCall(_, field, [], _) = call.kind else {
            return None;
        };
        let E::Field(base, _) = field.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        let id = check.type_dependent_def_id(call.hir_id)?;
        if tcx.crate_name(id.krate).as_str() != "alloc"
            || tcx.trait_of_assoc(id).is_some()
            || tcx.item_name(id).as_str() != "capacity"
            || check.expr_ty_adjusted(base) != owner
            || local_path_binding(check, base)? != binding(body.params[0].pat)?
            || !builtin_reborrow(check.expr_adjustments(base))
            || !builtin_reborrow(check.expr_adjustments(field))
            || !check.expr_adjustments(call).is_empty()
        {
            return None;
        }
        types.vec_element(check.expr_ty(field))?;
        Self::layout(types, owner)
    }

    pub(crate) fn body(&self, pair: &str) -> String {
        block(&[
            format!(
                "assert {pair}.1 >= {pair}.0.{}.len() && {pair}.1 <= {}u64",
                self.field, self.max
            ),
            format!("{pair}.1"),
        ])
    }
}

// One write can replace an indexed value or resize once. In both cases
// resizing the original vector to the final length and transferring its
// elements preserves its allocation history. Reject reserve, shrink,
// wholesale replacement, repeated resizes and any hidden use of self.
fn writer<'tcx>(tcx: TyCtxt<'tcx>, method: DefId) -> Option<()> {
    let body = tcx.hir_maybe_body_owned_by(method.as_local()?)?;
    let key = binding(body.params.first()?.pat)?;
    let check = tcx.typeck_body(body.id());
    let field = |expr: &Expr<'tcx>| {
        matches!(expr.kind, E::Field(base, _) if local_path_binding(check, base) == Some(key)
            && builtin_reborrow(check.expr_adjustments(base)))
    };
    let inert = |expr: &Expr<'tcx>| {
        local_path_binding(check, expr).is_some_and(|arg| arg != key)
            || matches!(expr.kind, E::Call(fun, []) if matches!(fun.kind, E::Path(_))
                && matches!(check.expr_ty(fun).kind(), ty::FnDef(..)))
    };
    let E::Block(root, None) = body.value.kind else {
        return None;
    };
    let ([], stmt) = last(root)? else { return None };
    let mut op = crate::program::strip_trivial_hir(stmt);
    if let E::If(cond, yes, None) = op.kind {
        let E::Binary(_, left, right) = crate::program::strip_trivial_hir(cond).kind else {
            return None;
        };
        let E::MethodCall(_, recv, [], _) = right.kind else {
            return None;
        };
        let len = check.type_dependent_def_id(right.hir_id)?;
        if !field(recv)
            || !inert(left)
            || !check.expr_ty(left).is_usize()
            || tcx.crate_name(len.krate).as_str() != "alloc"
            || tcx.trait_of_assoc(len).is_some()
            || tcx.item_name(len).as_str() != "len"
        {
            return None;
        }
        let E::Block(inner, None) = yes.kind else {
            return None;
        };
        let ([], action) = last(inner)? else {
            return None;
        };
        op = action;
    }
    match op.kind {
        E::Assign(place, value, _) => {
            let E::Index(recv, at, _) = place.kind else {
                return None;
            };
            (field(recv) && check.expr_ty(at).is_usize() && inert(at) && inert(value)).then_some(())
        }
        E::MethodCall(_, recv, [length, fill], _) => {
            let id = check.type_dependent_def_id(op.hir_id)?;
            (field(recv)
                && tcx.crate_name(id.krate).as_str() == "alloc"
                && tcx.trait_of_assoc(id).is_none()
                && tcx.item_name(id).as_str() == "resize"
                && inert(length)
                && inert(fill))
            .then_some(())
        }
        _ => None,
    }
}

struct GuardUses<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'a TypeckResults<'tcx>,
    key: hir::HirId,
    owner: Ty<'tcx>,
    mode: hir::Mutability,
    valid: bool,
    sites: Vec<(hir::HirId, DefId)>,
}

impl<'tcx> GuardUses<'_, 'tcx> {
    fn receiver(&self, arg: &Expr<'tcx>, call: &Expr<'tcx>) -> Option<DefId> {
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        let [deref, borrow] = self.check.expr_adjustments(arg) else {
            return None;
        };
        let tcx = self.tcx;
        if !method.is_local()
            || tcx.trait_of_assoc(method).is_some()
            || tcx.generics_of(method).count() != 0
            || !matches!(&deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(op)) if op.mutbl == self.mode)
            || deref.target != self.owner
            || !matches!(borrow.kind, Adjust::Borrow(_))
            || !matches!(*borrow.target.kind(), ty::Ref(_, t, m) if t == self.owner && m == self.mode)
        {
            return None;
        }
        let result = self.check.expr_ty(call);
        if self.mode.is_mut() {
            if !result.is_unit() {
                return None;
            }
            writer(tcx, method)?;
        } else if !result.is_usize()
            && !matches!(*result.kind(), ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                && !args.type_at(0).is_ref()
                && num_bigint_kind(tcx, args.type_at(0)) == Some(NumBigIntKind::Uint))
        {
            return None;
        }
        Some(method)
    }
}

impl<'tcx> Visitor<'tcx> for GuardUses<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        match expr.kind {
            E::MethodCall(_, recv, args, _)
                if local_path_binding(self.check, recv) == Some(self.key) =>
            {
                if let Some(method) = self.receiver(recv, expr) {
                    self.sites.push((recv.hir_id, method));
                } else {
                    self.valid = false;
                }
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            E::Closure(..) => self.valid = false,
            E::Ret(..)
            | E::Break(..)
            | E::Continue(..)
            | E::Match(_, _, MatchSource::TryDesugar(_))
                if self.mode.is_mut() =>
            {
                self.valid = false
            }
            E::Path(_) if local_path_binding(self.check, expr) == Some(self.key) => {
                self.valid = false
            }
            _ => intravisit::walk_expr(self, expr),
        }
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn locked_table(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
    ) -> Result<Option<String>, String> {
        let [first, rest @ ..] = b.stmts else {
            return Ok(None);
        };
        let StmtKind::Let(local) = first.kind else {
            return Ok(None);
        };
        let Some(init) = local.init else {
            return Ok(None);
        };
        let Some(key) = binding(local.pat) else {
            return Ok(None);
        };
        let mode = if matches!(local.pat.kind, PatKind::Binding(hir::BindingMode::MUT, ..)) {
            hir::Mutability::Mut
        } else {
            hir::Mutability::Not
        };
        let access = if mode.is_mut() { "write" } else { "read" };
        let Some((id, owner)) = self.static_lock_payload(init, access) else {
            return Ok(None);
        };
        if local.els.is_some()
            || !self.check.expr_adjustments(init).is_empty()
            || b.expr.is_some()
            || self.in_closure
            || TableCapacity::layout(&self.program.types, owner).is_none()
        {
            return Ok(None);
        }
        let mut uses = GuardUses {
            tcx: self.tcx,
            check: self.check.raw,
            key,
            owner,
            mode,
            valid: true,
            sites: Vec::new(),
        };
        let mut expressions = Vec::new();
        for stmt in rest {
            let (StmtKind::Expr(expr) | StmtKind::Semi(expr)) = stmt.kind else {
                return Err("unproven lock scope".into());
            };
            if !self.check.expr_ty(expr).is_unit() {
                return Err("non-unit lock statement".into());
            }
            uses.visit_expr(expr);
            expressions.push(expr);
        }
        if !uses.valid || uses.sites.is_empty() {
            return Err("unproven table guard use".into());
        }
        // A syntactically single call in a loop could resize repeatedly.
        // Require the whole writer scope to be one direct method statement.
        if mode.is_mut()
            && (uses.sites.len() != 1
                || !matches!(expressions.as_slice(), [op] if matches!(op.kind,
                E::MethodCall(_, recv, _, _) if self.expr_local(recv) == Some(key))))
        {
            return Err("repeated or conditional table write".into());
        }
        let service = format!("BaLockedTable{}", id.index.as_u32());
        let ticket = self.unique_local("baTicket".into());
        let table = self.unique_local("baTable".into());
        let ty = self.ty(owner)?;
        let decl = format!(
            "pub service {service} {{
    // Lock {} until release or commit. None means poisoned.
    // Read the original Vec capacity before copying its values.
    // On unwind release outstanding guards, poisoning writers.
    fn read() -> Option<(u64, ({ty}, u64))>;
    fn release(ticket: u64);
    fn write() -> Option<(u64, {ty})>;
    // Resize the original Rust Vec to the new length, then transfer elements in place.
    fn commit(ticket: u64, move table: {ty});
}}",
            self.tcx.def_path_str(id)
        );
        if !self.effects.needs.contains(&service) && self.unique_local(service.clone()) != service
            || self
                .program
                .types
                .witness_declarations
                .borrow_mut()
                .entry(service.clone())
                .or_insert_with(|| decl.clone())
                != &decl
        {
            return Err("conflicting locked table service".into());
        }
        self.effects.needs.insert(service.clone());
        for (site, method) in uses.sites {
            let target = self
                .program
                .functions
                .get(&Key::original(method))
                .ok_or("lock target")?;
            let payload = if mode.is_mut() || target.table_capacity.is_some() {
                table.clone()
            } else {
                format!("{table}.0")
            };
            self.table_inputs.insert(site, (method, payload));
        }
        let mut lines = vec![format!(
            "let ({ticket}, {table}) = match move {service}.{access}() {{ .Some(pair) => move pair, .None => {{ assert false }} }}"
        )];
        if !mode.is_mut() {
            lines.push(format!("defer {{ {service}.release({ticket}) }}"));
        }
        for expr in expressions {
            lines.push(self.expr(expr)?);
        }
        if mode.is_mut() {
            lines.push(format!("{service}.commit({ticket}, move {table})"));
        }
        Ok(Some(block(&lines)))
    }
}
