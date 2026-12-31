//! Exclusive loans stored in a record that outlives the call.
//!
//! `Printer { writer: &'a mut W, .. }` is stored with W by value. That is
//! exact only when nobody looks at W again after lending it, so every place
//! that fills such a field has to show that its loan is the last use.

use super::*;
use hir::intravisit::{self, Visitor};

struct Mentions<'tcx> {
    tcx: TyCtxt<'tcx>,
    binding: hir::HirId,
    sites: Vec<&'tcx Expr<'tcx>>,
}

impl<'tcx> Visitor<'tcx> for Mentions<'tcx> {
    type NestedFilter = rustc_middle::hir::nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> TyCtxt<'tcx> {
        self.tcx
    }

    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if let E::Path(hir::QPath::Resolved(None, path)) = e.kind
            && path.res == Res::Local(self.binding)
        {
            self.sites.push(e);
        }
        intravisit::walk_expr(self, e);
    }
}

pub(super) fn sites<'tcx>(tcx: TyCtxt<'tcx>, body: &'tcx hir::Body<'tcx>, binding: hir::HirId) -> Vec<&'tcx Expr<'tcx>> {
    let mut mentions = Mentions { tcx, binding, sites: Vec::new() };
    mentions.visit_expr(body.value);
    mentions.sites
}

// Closure expressions and the enclosing function can share a HIR owner.
// Check the actual capture before replacing a borrowed reader with a token.
pub(super) fn captured(tcx: TyCtxt<'_>, site: hir::HirId, binding: hir::HirId) -> bool {
    tcx.hir_parent_iter(site).any(|(_, node)| {
        let hir::Node::Expr(e) = node else {
            return false;
        };
        let E::Closure(closure) = e.kind else {
            return false;
        };
        tcx.closure_captures(closure.def_id)
            .iter()
            .any(|capture| capture.get_root_variable() == binding)
    })
}

struct Fields<'b, 'a, 'tcx> {
    lower: &'b Lower<'a, 'tcx>,
    replaced: bool,
    reused: bool,
    escaped: bool,
    compared: Vec<hir::HirId>,
}

impl<'tcx> Visitor<'tcx> for Fields<'_, '_, 'tcx> {
    type NestedFilter = rustc_middle::hir::nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> TyCtxt<'tcx> {
        self.lower.tcx
    }

    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if let E::Assign(place, ..) | E::AddrOf(_, hir::Mutability::Mut, place) = e.kind
            && let E::Field(base, name) = place.kind
        {
            let owner = self.lower.check.expr_ty_adjusted(base).peel_refs();
            self.replaced |= self.lower.ceded_field(owner, name.name);
        }
        let lower = self.lower;
        match e.kind {
            E::Binary(op, a, b) if matches!(op.node, hir::BinOpKind::Eq | hir::BinOpKind::Ne) => {
                self.compared.extend([a.hir_id, b.hir_id]);
            }
            E::Assign(place, value, _) if lower.constant_option(value).is_some() => {
                self.compared.push(place.hir_id);
            }
            E::Struct(_, fields, tail) => {
                let ty = lower.check.expr_ty(e);
                self.escaped |= !matches!(tail, hir::StructTailExpr::None)
                    && ty
                        .ty_adt_def()
                        .is_some_and(|def| lower.has_static_slice(def.did()));
                self.escaped |= fields.iter().any(|field| {
                    lower.static_slice_of(ty, field.ident.name).is_some()
                        && !matches!(lower.constant_option(field.expr), Some(None))
                });
            }
            E::Field(base, name) if lower.static_slice(base, name.name).is_some() => {
                self.escaped |= !self.compared.contains(&e.hir_id);
            }
            _ => (),
        }
        let (callee, args): (_, Vec<_>) = match e.kind {
            E::Call(fun, args) => match lower.check.expr_ty(fun).kind() {
                ty::FnDef(id, _) => (Some(*id), args.iter().collect()),
                _ => (None, Vec::new()),
            },
            E::MethodCall(_, receiver, args, _) => (
                lower.check.type_dependent_def_id(e.hir_id),
                std::iter::once(receiver).chain(args).collect(),
            ),
            E::Struct(_, fields, _) => {
                let ty = lower.check.expr_ty(e);
                self.reused |= !lower.format_adapters.constructors.contains(&e.hir_id) && fields.iter().any(|field| {
                    lower.ceded_field(ty, field.ident.name) && !lower.ceded_argument(field.expr)
                });
                (None, Vec::new())
            }
            _ => (None, Vec::new()),
        };
        if let Some(function) =
            callee.and_then(|id| lower.program.functions.get(&Key::original(id)))
        {
            self.reused |= function
                .ceded
                .iter()
                .any(|&index| !args.get(index).is_some_and(|arg| lower.ceded_argument(arg)));
        }
        intravisit::walk_expr(self, e);
    }

    fn visit_pat(&mut self, pat: &'tcx hir::Pat<'tcx>) {
        if matches!(pat.kind, PatKind::Struct(..) | PatKind::TupleStruct(..)) {
            self.escaped |= self
                .lower
                .check
                .pat_ty(pat)
                .ty_adt_def()
                .is_some_and(|def| self.lower.has_static_slice(def.did()));
        }
        intravisit::walk_pat(self, pat);
    }
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    fn static_slice_of(&self, owner: Ty<'tcx>, field: rustc_span::Symbol) -> Option<Ty<'tcx>> {
        let ty::Adt(def, _) = owner.kind() else {
            return None;
        };
        if !def.is_struct() || !self.program.types.names.contains_key(&def.did()) {
            return None;
        }
        let item = def
            .non_enum_variant()
            .fields
            .iter()
            .find(|item| item.name == field)?;
        let ty = self
            .tcx
            .type_of(item.did)
            .instantiate_identity()
            .skip_normalization();
        self.program.types.static_slice_field(def.did(), ty)
    }

    fn has_static_slice(&self, id: DefId) -> bool {
        let ty = self
            .tcx
            .type_of(id)
            .instantiate_identity()
            .skip_normalization();
        self.tcx
            .adt_def(id)
            .all_fields()
            .any(|item| self.static_slice_of(ty, item.name).is_some())
    }

    pub(super) fn static_slice(
        &self,
        base: &'tcx Expr<'tcx>,
        field: rustc_span::Symbol,
    ) -> Option<Ty<'tcx>> {
        self.static_slice_of(self.check.expr_ty_adjusted(base).peel_refs(), field)
    }

    // `None`, or the payload of a literal `Some(..)`.
    fn constant_option(&self, value: &'tcx Expr<'tcx>) -> Option<Option<&'tcx Expr<'tcx>>> {
        let (path, id, payload) = match &value.kind {
            E::Path(path) => (path, value.hir_id, None),
            E::Call(fun, [payload]) => match &fun.kind {
                E::Path(path) => (path, fun.hir_id, Some(payload)),
                _ => return None,
            },
            _ => return None,
        };
        let Res::Def(hir::def::DefKind::Ctor(..), ctor) = self.check.qpath_res(path, id) else {
            return None;
        };
        let lang = if payload.is_some() {
            crate::LangItem::OptionSome
        } else {
            crate::LangItem::OptionNone
        };
        self.tcx
            .is_lang_item(self.tcx.parent(ctor), lang)
            .then_some(payload)
    }

    pub(super) fn static_slice_read(
        &mut self,
        base: &'tcx Expr<'tcx>,
        field: rustc_span::Ident,
    ) -> Code {
        let element = self
            .static_slice(base, field.name)
            .ok_or("static slice field")?;
        let element = self.ty(element)?;
        let owner = self.expr(base)?;
        Ok(format!(
            "(match {owner}.{} {{ .Some(baHeld) => Option<[{element}]>.Some(baHeld), .None => Option<[{element}]>.None }})",
            ident(field)
        ))
    }

    pub(super) fn static_slice_write(
        &mut self,
        place: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::Field(base, field) = place.kind else {
            return Err("static slice field".into());
        };
        let element = self
            .static_slice(base, field.name)
            .ok_or("static slice field")?;
        let element = self.ty(element)?;
        let value = match self.constant_option(value).ok_or("stored constant slice")? {
            None => ".None".into(),
            Some(payload) => {
                let payload = self.expr(payload)?;
                format!(".Some({{\n let baHeld: [{element}] = {payload}\n baHeld.to_vec()\n}})")
            }
        };
        let owner = self.expr(base)?;
        Ok(format!("{owner}.{} = {value}", ident(field)))
    }

    // Replacing the loan would need the previous writer to survive.
    pub(crate) fn validate_ceded_fields(&self, body: &'tcx hir::Body<'tcx>) -> Result<(), String> {
        let mut fields = Fields {
            lower: self,
            replaced: false,
            reused: false,
            escaped: false,
            compared: Vec::new(),
        };
        fields.visit_expr(body.value);
        if fields.replaced {
            return Err("stored loan is replaced".into());
        }
        if fields.escaped {
            return Err("stored constant slice".into());
        }
        if fields.reused {
            return Err("lent owner is used after its loan".into());
        }
        Ok(())
    }

    pub(super) fn ceded_field(&self, owner: Ty<'tcx>, field: rustc_span::Symbol) -> bool {
        let ty::Adt(def, _) = owner.kind() else {
            return false;
        };
        def.is_struct()
            && self.program.types.names.contains_key(&def.did())
            && def.non_enum_variant().fields.iter().any(|item| {
                let ty = self
                    .tcx
                    .type_of(item.did)
                    .instantiate_identity()
                    .skip_normalization();
                item.name == field && self.program.types.ceded_loan(def.did(), ty).is_some()
            })
    }

    pub(super) fn ceded_argument(&self, arg: &'tcx Expr<'tcx>) -> bool {
        let mut place = arg;
        let mut fresh = false;
        loop {
            place = match place.kind {
                E::DropTemps(inner) | E::Use(inner, _) => inner,
                E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, inner) => {
                    fresh = true;
                    match inner.kind {
                        // `&mut *loan` lends the same owner again.
                        E::Unary(hir::UnOp::Deref, loan) if self.check.expr_ty(loan).is_ref() => {
                            fresh = false;
                            loan
                        }
                        _ => inner,
                    }
                }
                _ => break,
            };
        }
        let (root, field) = match place.kind {
            E::Field(base, name)
                if !fresh && self.ceded_field(self.check.expr_ty(base), name.name) =>
            {
                (base, Some(name.name))
            }
            _ => (place, None),
        };
        let E::Path(hir::QPath::Resolved(None, path)) = root.kind else {
            return false;
        };
        let Res::Local(binding) = path.res else {
            return false;
        };
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        for (id, node) in self.tcx.hir_parent_iter(arg.hir_id) {
            if id == body.value.hir_id {
                break;
            }
            if let hir::Node::Expr(e) = node
                && matches!(e.kind, E::Loop(..) | E::Closure(_))
            {
                return false;
            }
        }
        let param = body.params.iter().position(|param| {
            matches!(param.pat.kind, PatKind::Binding(hir::BindingMode(hir::ByRef::No, _), id, _, None) if id == binding)
        });
        let sites = sites(self.tcx, body, binding);
        let function = &self.program.functions[&self.key];
        if let Some(name) = field {
            // The record is taken apart field by field, this one once.
            return param.is_some()
                && sites.iter().filter(|site| {
                    let hir::Node::Expr(parent) = self.tcx.parent_hir_node(site.hir_id) else { return true };
                    !matches!(parent.kind, E::Field(base, other) if base.hir_id == site.hir_id && other.name != name)
                }).count() == 1;
        }
        if !fresh {
            return sites.len() == 1 && param.is_some_and(|index| function.ceded.contains(&index));
        }
        let ty = self.check.expr_ty(root);
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let local = matches!(self.tcx.parent_hir_node(binding), hir::Node::LetStmt(stmt) if stmt.init.is_some());
        !ty.is_ref()
            && (local || param.is_some())
            && !ty.has_non_region_param()
            && !self.program.types.has_observable_drop(ty, env)
            && sites
                .iter()
                .all(|site| site.hir_id == root.hir_id || site.span.hi() <= arg.span.lo())
    }
}
