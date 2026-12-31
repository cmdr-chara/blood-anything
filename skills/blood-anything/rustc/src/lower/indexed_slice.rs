//! A slice of a field behind Index must borrow the stored element. The usual
//! shared-read lowering returns an owned snapshot, whose fields cannot escape.
use super::*;
use crate::program::{builtin_reborrow, direct_tail};

struct Projection {
    storage: String,
    key: String,
    widen: bool,
}

// Peel only projections that cannot run code. In particular a user Deref
// between fields could change both the selected storage and the effects.
fn fields<'tcx>(
    check: &Checked<'tcx>,
    mut place: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, String)> {
    let mut path = Vec::new();
    while let E::Field(base, name) = place.kind {
        if !builtin_reborrow(check.expr_adjustments(base))
            || !matches!(check.expr_ty(base).peel_refs().kind(), ty::Adt(def, _)
                if def.is_struct() && def.did().is_local())
        {
            return None;
        }
        path.push(format!(".{}", ident(name)));
        place = base;
    }
    path.reverse();
    Some((place, path.concat()))
}

fn rooted<'tcx>(
    check: &Checked<'tcx>,
    place: &'tcx Expr<'tcx>,
    param: &hir::Param<'tcx>,
) -> Option<String> {
    let PatKind::Binding(_, local, _, None) = param.pat.kind else {
        return None;
    };
    let (root, path) = fields(check, place)?;
    let E::Path(ref name) = root.kind else {
        return None;
    };
    (check.qpath_res(name, root.hir_id) == Res::Local(local)).then_some(path)
}

impl<'tcx> Lower<'_, 'tcx> {
    // Compose resolved reborrows until the projection reaches a standard
    // vector. Each step must forward the same owner and the same Copy key.
    fn index_projection(&self, mut key: Key<'tcx>) -> Option<Projection> {
        let tcx = self.tcx;
        let mut visited = HashSet::new();
        loop {
            let local = key.id.as_local()?;
            if !visited.insert(local) {
                return None;
            }
            let sig = normalized_signature(tcx, key).ok()?;
            let [owner, token] = sig.inputs() else {
                return None;
            };
            if !matches!(owner.kind(), ty::Ref(_, _, hir::Mutability::Not))
                || !matches!(sig.output().kind(), ty::Ref(_, _, hir::Mutability::Not))
                || !self.program.types.is_copy(*token)
            {
                return None;
            }
            let body = tcx.hir_body_owned_by(local);
            let [source, arg] = body.params else {
                return None;
            };
            let check = Checked {
                tcx,
                raw: tcx.typeck(local),
                args: key.args,
            };
            let tail = direct_tail(body.value)?;
            if !builtin_reborrow(check.expr_adjustments(tail)) {
                return None;
            }
            if let E::MethodCall(_, base, [index], _) = tail.kind {
                if !builtin_reborrow(check.expr_adjustments(base))
                    || !check.expr_adjustments(index).is_empty()
                    || !rooted(&check, base, source)?.is_empty()
                    || !rooted(&check, index, arg)?.is_empty()
                {
                    return None;
                }
                let method = check.type_dependent_def_id(tail.hir_id)?;
                let instance = ty::Instance::try_resolve(
                    tcx,
                    ty::TypingEnv::fully_monomorphized(),
                    method,
                    check.node_args(tail.hir_id),
                )
                .ok()??;
                key = Key {
                    id: instance.def_id(),
                    args: Some(instance.args),
                    array_views: 0,
                };
                continue;
            }
            let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = tail.kind else {
                return None;
            };
            let E::Index(base, index, _) = place.kind else {
                return None;
            };
            if !builtin_reborrow(check.expr_adjustments(base))
                || !matches!(check.expr_ty(base).kind(), ty::Adt(def, args)
                    if tcx.is_diagnostic_item(sym::Vec, def.did())
                        && self.program.types.global_allocator(args)
                        && args.type_at(0) == check.expr_ty(place))
                || !check.expr_ty(index).is_usize()
            {
                return None;
            }
            let raw = match index.kind {
                E::Cast(value, _) => value,
                _ => index,
            };
            let ty::Uint(width) = check.expr_ty(raw).kind() else {
                return None;
            };
            let widen = !matches!(width, ty::UintTy::Usize);
            if widen && width.bit_width()? > tcx.data_layout.pointer_size().bits() {
                return None;
            }
            return Some(Projection {
                storage: rooted(&check, base, source)?,
                key: rooted(&check, raw, arg)?,
                widen,
            });
        }
    }

    // A wrapper can implement Index<J> by directly forwarding to the
    // standard vector field. Only a shared read with the very same key
    // can use the original field. In particular, do not erase any calls
    // or other statements preceding the delegation.
    pub(super) fn forwarded_vec_index(
        &self,
        access: &'tcx Expr<'tcx>,
        base: &'tcx Expr<'tcx>,
        index: &'tcx Expr<'tcx>,
    ) -> Option<String> {
        let tcx = self.tcx;
        let key = self.check.expr_ty(index);
        let scalar = key.is_usize();
        if !(scalar || self.program.types.integer_range(key))
            || !self.check.expr_ty(base).peel_refs().ty_adt_def()
                .is_some_and(|def| def.did().is_local() && def.is_struct())
            || !self.local_field_place(base)
            || !builtin_reborrow(self.check.expr_adjustments(base))
            || !self.check.expr_adjustments(index).is_empty()
        {
            return None;
        }
        let method = self.check.type_dependent_def_id(access.hir_id)?;
        if tcx.trait_of_assoc(method) != tcx.lang_items().index_trait() {
            return None;
        }
        let (id, args) = self.resolved(method, self.check.node_args(access.hir_id));
        let local = id.as_local()?;
        let body = tcx.hir_body_owned_by(local);
        let [source, arg] = body.params else { return None };
        let check = Checked { tcx, raw: tcx.typeck(local), args: Some(args) };
        let tail = direct_tail(body.value)?;
        let E::MethodCall(_, field, [input], _) = tail.kind else { return None };
        let ty::Adt(def, types) = check.expr_ty(field).kind() else { return None };
        if !tcx.is_diagnostic_item(sym::Vec, def.did())
            || !self.program.types.global_allocator(types)
            || check.type_dependent_def_id(tail.hir_id)? != method
            || !builtin_reborrow(check.expr_adjustments(field))
            || !check.expr_adjustments(input).is_empty()
            || !builtin_reborrow(check.expr_adjustments(tail))
            || !rooted(&check, input, arg)?.is_empty()
            || check.expr_ty(input) != key
        {
            return None;
        }
        let path = rooted(&check, field, source)?;
        let element = types.type_at(0);
        let expected = if scalar { element } else { Ty::new_slice(tcx, element) };
        (expected == self.check.expr_ty(access)).then_some(path)
    }

    pub(super) fn indexed_slice_return(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(input) = self.program.functions[&self.key].shared_view_input else {
            return Ok(None);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = expr.kind else {
            return Ok(None);
        };
        let Some((access, suffix)) = fields(&self.check, place) else {
            return Ok(None);
        };
        let E::Index(base, index, _) = access.kind else {
            return Ok(None);
        };
        if self.builtin_index(base, index)
            || suffix.is_empty()
            || !matches!(self.check.expr_ty(place).kind(), ty::Adt(def, _)
                if self.tcx.is_diagnostic_item(sym::Vec, def.did()))
        {
            return Ok(None);
        }
        let reason = "unproven shared index projection";
        let source = &self.tcx.hir_body_owned_by(self.id.expect_local()).params[input];
        if rooted(&self.check, base, source).is_none()
            || !builtin_reborrow(self.check.expr_adjustments(base))
            || !self.check.expr_adjustments(index).is_empty()
        {
            return Err(reason.into());
        }
        let method = self
            .check
            .type_dependent_def_id(access.hir_id)
            .ok_or(reason)?;
        let args = self.check.node_args(access.hir_id);
        if args.has_non_region_param()
            || self.tcx.trait_of_assoc(method) != self.tcx.lang_items().index_trait()
        {
            return Err(reason.into());
        }
        let (id, args) = self.resolved(method, args);
        let path = self
            .index_projection(Key {
                id,
                args: Some(args),
                array_views: 0,
            })
            .ok_or(reason)?;
        let owner = self.expr(base)?;
        let key = self.expr(index)?;
        let cast = if path.widen { ".to_u64()" } else { "" };
        Ok(Some(format!(
            "{owner}{}[({key}){}{cast}]{suffix}[..]",
            path.storage, path.key
        )))
    }
}
