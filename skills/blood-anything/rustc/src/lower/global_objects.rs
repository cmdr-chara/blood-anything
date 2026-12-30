//! Static shared trait references in a global slot are handles. A local
//! stateless implementation can travel by value. For external implementations
//! the host retains ownership and supplies the vtable operations by token.
use super::*;
use crate::types::Types;

impl<'tcx> Types<'tcx> {
    pub(crate) fn collect_global_objects(&mut self, owners: &[DefId]) {
        let tcx = self.tcx;
        for &id in owners {
            if !matches!(tcx.def_kind(id), DefKind::Static { .. })
                || !tcx.is_mutable_static(id)
                || tcx.is_thread_local_static(id)
            {
                continue;
            }
            let ty = tcx.type_of(id).instantiate_identity().skip_normalization();
            let ty::Ref(region, inner, hir::Mutability::Not) = *ty.kind() else {
                continue;
            };
            let ty::Dynamic(bounds, _) = *inner.kind() else {
                continue;
            };
            let Some(principal) = bounds.principal() else {
                continue;
            };
            let principal = principal.skip_binder();
            if !region.is_static() || bounds.len() != 1 || !principal.args.is_empty() {
                continue;
            }
            if self.initial_object(id).is_none() {
                continue;
            }
            // A reference copy must never copy a stateful Rust object.
            if let Some(impls) = self.implementations.get(&principal.def_id)
                && impls.iter().all(|&imp| {
                    let ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
                    matches!(ty.kind(), ty::Adt(def, args) if args.is_empty()
                        && def.is_struct() && !def.has_dtor(tcx)
                        && def.non_enum_variant().fields.is_empty())
                })
            {
                self.global_objects.insert(id, principal.def_id);
            }
        }
    }

    // Only the promotion of an actual unit constructor to a shared object is
    // reproducible here. Exclude arbitrary const evaluation and references
    // into other statics. The layer can use the emitted initializer verbatim.
    fn initial_object(&self, slot: DefId) -> Option<Ty<'tcx>> {
        let id = slot.as_local()?;
        let body = self.tcx.hir_body_owned_by(id);
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = body.value.kind else {
            return None;
        };
        let E::Path(ref path) = place.kind else {
            return None;
        };
        let check = self.tcx.typeck(id);
        let Res::Def(DefKind::Ctor(..), constructor) = check.qpath_res(path, place.hir_id) else {
            return None;
        };
        let ty = check.expr_ty(place);
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        (def.did() == self.tcx.parent(constructor)
            && def.is_struct()
            && args.is_empty()
            && def.did().is_local()
            && !def.has_dtor(self.tcx)
            && def.non_enum_variant().fields.is_empty())
        .then_some(ty)
    }

    pub(crate) fn handle_trait(&self, ty: Ty<'tcx>) -> Option<DefId> {
        let ty::Ref(_, inner, hir::Mutability::Not) = *ty.kind() else {
            return None;
        };
        let ty::Dynamic(bounds, _) = *inner.kind() else {
            return None;
        };
        let owner = bounds.principal()?.skip_binder().def_id;
        (bounds.len() == 1 && self.global_objects.values().any(|&id| id == owner)).then_some(owner)
    }

    pub(crate) fn static_handle(&self, ty: Ty<'tcx>) -> Option<DefId> {
        if !matches!(ty.kind(), ty::Ref(region, ..) if region.is_static()) {
            return None;
        }
        self.handle_trait(ty)
    }
}

// Admit unsafe global publication only with an already-static handle.
// Its caller still owes Rust's exclusion contract. Other unsafe operations
// must not piggyback on this exception.
pub(crate) fn static_handle_writer<'tcx>(types: &Types<'tcx>, id: DefId) -> bool {
    use intravisit::Visitor;
    if types.global_objects.is_empty() {
        return false;
    }
    let tcx = types.tcx;
    let Some(local) = id.as_local() else {
        return false;
    };
    let body = tcx.hir_body_owned_by(local);
    let [arg] = body.params else { return false };
    let sig = tcx
        .fn_sig(id)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    let Some(owner) = types.static_handle(sig.inputs()[0]) else {
        return false;
    };
    struct Scan<'a, 'tcx> {
        types: &'a Types<'tcx>,
        check: &'tcx TypeckResults<'tcx>,
        param: hir::HirId,
        owner: DefId,
        written: bool,
        valid: bool,
    }
    impl<'tcx> Visitor<'tcx> for Scan<'_, 'tcx> {
        fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
            let tcx = self.types.tcx;
            let check = self.check;
            match e.kind {
                E::Assign(place, value, _)
                    if let E::Path(ref path) = place.kind
                        && let Res::Def(DefKind::Static { .. }, slot) =
                            check.qpath_res(path, place.hir_id)
                        && self.types.global_objects.get(&slot) == Some(&self.owner)
                        && let E::Path(ref source) = value.kind
                        && check.qpath_res(source, value.hir_id) == Res::Local(self.param) =>
                {
                    self.written = true;
                    return;
                }
                E::Path(ref path)
                    if let Res::Def(DefKind::Static { .. }, slot) =
                        check.qpath_res(path, e.hir_id)
                        && (tcx.is_mutable_static(slot) || !slot.is_local()) =>
                {
                    self.valid = false
                }
                E::Call(fun, _)
                    if !matches!(check.expr_ty(fun).kind(), ty::FnDef(callee, _)
                    if !tcx.fn_sig(*callee).skip_binder().safety().is_unsafe()) =>
                {
                    self.valid = false
                }
                E::MethodCall(..)
                    if !check
                        .type_dependent_def_id(e.hir_id)
                        .is_some_and(|m| !tcx.fn_sig(m).skip_binder().safety().is_unsafe()) =>
                {
                    self.valid = false
                }
                E::Closure(_)
                | E::Cast(..)
                | E::InlineAsm(_)
                | E::Field(..)
                | E::Unary(UnOp::Deref, _)
                | E::AddrOf(hir::BorrowKind::Raw, ..) => self.valid = false,
                _ => {}
            }
            intravisit::walk_expr(self, e);
        }
    }
    let mut scan = Scan {
        types,
        check: tcx.typeck(local),
        param: arg.pat.hir_id,
        owner,
        written: false,
        valid: true,
    };
    scan.visit_expr(body.value);
    scan.valid && scan.written
}

impl<'tcx> Lower<'_, 'tcx> {
    fn object_service(&mut self, name: String, methods: String) -> Code {
        if self.unique_local(name.clone()) != name {
            return Err("global object service name collision".into());
        }
        self.program.types.witness_declarations.borrow_mut().insert(
            name.clone(),
            format!("pub service {name} {{\n    {methods}\n}}"),
        );
        self.effects.needs.insert(name.clone());
        Ok(name)
    }

    pub(super) fn global_object_access(
        &mut self,
        id: DefId,
        rhs: Option<&'tcx Expr<'tcx>>,
    ) -> Code {
        let types = &self.program.types;
        let owner = types.global_objects[&id];
        let object = types.name(owner)?;
        let name = self.object_service(
            format!("BaStatic{}{}", object, id.index.as_u32()),
            format!("fn get() -> {object};\n    fn set(value: {object});"),
        )?;
        let initial = types
            .initial_object(id)
            .ok_or("unsupported static initializer")?;
        let variant = self.trait_object(owner, initial, &format!("{} {{}}", self.ty(initial)?))?;
        let mut declarations = types.witness_declarations.borrow_mut();
        let declaration = declarations
            .get_mut(&name)
            .ok_or("missing static object service")?;
        declaration.push_str(&format!(
            "\n\npub fn {name}Initial() -> {object} {{ {variant} }}"
        ));
        drop(declarations);
        if let Some(value) = rhs {
            if types.handle_trait(self.check.expr_ty(value)) != Some(owner) {
                return Err("unsupported static handle coercion".into());
            }
            Ok(format!("{name}.set({})", self.expr(value)?))
        } else {
            Ok(format!("{name}.get()"))
        }
    }

    pub(super) fn static_unit_object(
        &self,
        e: &'tcx Expr<'tcx>,
        place: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(tr) = self
            .program
            .types
            .handle_trait(self.check.expr_ty_adjusted(e))
        else {
            return Ok(None);
        };
        let E::Path(ref path) = place.kind else {
            return Ok(None);
        };
        let Res::Def(DefKind::Static { .. }, id) = self.check.qpath_res(path, place.hir_id) else {
            return Ok(None);
        };
        if !id.is_local()
            || self.tcx.is_mutable_static(id)
            || self.tcx.is_thread_local_static(id)
            || !self.check.expr_adjustments(place).is_empty()
        {
            return Err("unsupported static object".into());
        }
        let ty = self.check.expr_ty(place);
        self.trait_object(tr, ty, &format!("{} {{}}", self.ty(ty)?))
            .map(Some)
    }

    pub(super) fn host_dispatch(
        &mut self,
        tr: DefId,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
    ) -> Code {
        let sig = normalized_signature(self.tcx, Key::original(method))?;
        let Some((receiver, inputs)) = sig.inputs().split_first() else {
            return Err("static trait operation".into());
        };
        if self.tcx.trait_of_assoc(method) != Some(tr)
            || !matches!(receiver.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == self.tcx.types.self_param)
            || !(sig.output().is_unit() || sig.output().is_primitive())
            || sig.safety().is_unsafe()
            || inputs.len() != args.len()
        {
            return Err("unsupported static trait operation".into());
        }
        let mut params = vec!["token: u64".to_owned()];
        let mut values = vec!["baHostToken".to_owned()];
        for (index, (&ty, &arg)) in inputs.iter().zip(args).enumerate() {
            if !matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Not))
                || ty.has_non_region_param()
            {
                return Err("unsupported host method argument".into());
            }
            params.push(format!("arg{index}: {}", self.ty(ty)?));
            values.push(self.expr(arg)?);
        }
        let name = self.object_service(
            format!(
                "BaHost{}{}",
                self.program.types.name(tr)?,
                method.index.as_u32()
            ),
            format!(
                "fn {}({}) -> {};",
                ident(self.tcx.item_name(method)),
                params.join(", "),
                self.ty(sig.output())?
            ),
        )?;
        Ok(format!(
            ".Host(baHostToken) => {name}.{}({})",
            ident(self.tcx.item_name(method)),
            values.join(", ")
        ))
    }
}
