//! Read-only views of Rc allocation identities. The boundary projects the
//! indicated field (or each element's field in order) without touching the
//! pointee, acquiring a RefCell loan, or changing any strong counts.
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::{Types, views::RC_IDENTITY};

#[derive(PartialEq)]
enum Query {
    Address,
    Equal {
        other: Option<DefId>,
        key: Option<(DefId, String)>,
    },
    Search {
        member: Option<DefId>,
        position: bool,
    },
}

pub(crate) struct RcProjection {
    field: DefId,
    query: Query,
    forward: Option<(DefId, hir::HirId)>,
}

struct Proof<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    body: &'tcx hir::Body<'tcx>,
}

impl<'tcx> Proof<'_, 'tcx> {
    fn field(&self, expr: &Expr<'tcx>, index: usize) -> Option<DefId> {
        let E::Field(base, _) = expr.kind else {
            return None;
        };
        let check = self.check;
        let ty::Ref(_, record, hir::Mutability::Not) = *check.expr_ty(base).kind() else {
            return None;
        };
        let def = record.ty_adt_def()?;
        if !def.is_struct()
            || parameter(self.body, base) != Some(index)
            || !builtin_reborrow(check.expr_adjustments(base))
            || check.expr_ty_adjusted(base) != record
            || !check.expr_adjustments(expr).is_empty()
        {
            return None;
        }
        Some(def.non_enum_variant().fields[check.field_index(expr.hir_id)].did)
    }

    // None inside Some denotes the unprojected &Rc argument.
    fn handle(&self, arg: &Expr<'tcx>, index: usize) -> Option<Option<DefId>> {
        let check = self.check;
        let ty::Ref(_, rc, hir::Mutability::Not) = *check.expr_ty(arg).kind() else {
            return None;
        };
        self.types.rc_target(rc)?;
        if !builtin_reborrow(check.expr_adjustments(arg)) {
            return None;
        }
        if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, field) = arg.kind {
            return Some(Some(self.field(field, index)?));
        }
        (parameter(self.body, arg) == Some(index)).then_some(None)
    }

    fn comparison(&self, expr: &'tcx Expr<'tcx>) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::Call(fun, [left, right]) = expr.kind else {
            return None;
        };
        self.types.rc_inherent(self.check, fun, "ptr_eq")?;
        Some((left, right))
    }

    fn search(&self, tail: &'tcx Expr<'tcx>) -> Option<(DefId, Query)> {
        let E::MethodCall(_, iter, [predicate], _) = tail.kind else {
            return None;
        };
        let E::MethodCall(_, source, [], _) = iter.kind else {
            return None;
        };
        let E::Closure(closure) = predicate.kind else {
            return None;
        };
        let tcx = self.types.tcx;
        let check = self.check;
        let terminal = check.type_dependent_def_id(tail.hir_id)?;
        let position = match tcx.item_name(terminal).as_str() {
            "position" => true,
            "any" => false,
            _ => return None,
        };
        let ty::Adt(_, args) = *check.expr_ty(source).kind() else {
            return None;
        };
        let element = self.types.vec_element(check.expr_ty(source))?;
        if !tcx.is_lang_item(tcx.trait_of_assoc(terminal)?, crate::LangItem::Iterator)
            || !self.types.global_allocator(args)
            || !self.types.standard_slice_iter_constructor(
                check.type_dependent_def_id(iter.hir_id)?,
                check.expr_ty(iter),
            )
            || self.types.slice_iter_element(check.expr_ty(iter))? != element
            || !builtin_reborrow(check.expr_adjustments(iter))
            || !check.expr_adjustments(predicate).is_empty()
        {
            return None;
        }
        // The only overloaded deref is Vec<T> to [T] at the slice method.
        let E::Field(base, _) = source.kind else {
            return None;
        };
        let record = check.expr_ty(base).peel_refs().ty_adt_def()?;
        if !record.is_struct()
            || parameter(self.body, base) != Some(0)
            || !builtin_reborrow(check.expr_adjustments(base))
            || !matches!(*check.expr_ty_adjusted(source).kind(), ty::Ref(_, slice, hir::Mutability::Not) if matches!(*slice.kind(), ty::Slice(t) if t == element))
        {
            return None;
        }
        let field = record.non_enum_variant().fields[check.field_index(source.hir_id)].did;
        let inner = tcx.hir_body(closure.body);
        let [capture] = tcx.closure_captures(closure.def_id) else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, id, _, None) =
            self.body.params.get(1)?.pat.kind
        else {
            return None;
        };
        // rustc may capture *target by shared reborrow. The target expression
        // below must still be the original &Rc parameter with built-in
        // adjustments only, so this cannot invoke a custom Deref.
        if capture.get_root_variable() != id
            || !matches!(
                capture.info.capture_kind,
                ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable) | ty::UpvarCapture::ByValue
            )
        {
            return None;
        }
        let (candidate, target) = self.comparison(inner.value)?;
        let member = Proof {
            body: inner,
            ..*self
        }
        .handle(candidate, 0)?;
        if self.handle(target, 1)?.is_some() {
            return None;
        }
        Some((field, Query::Search { member, position }))
    }

    fn query(&self, tail: &'tcx Expr<'tcx>) -> Option<(DefId, Query)> {
        if let Some(arg) = self.types.rc_address_handle(self.check, tail) {
            return Some((self.handle(arg, 0)??, Query::Address));
        }
        if matches!(tail.kind, E::MethodCall(..)) {
            return self.search(tail);
        }
        let (test, key) = if let E::Binary(op, test, extra) = tail.kind
            && op.node == hir::BinOpKind::And
        {
            let E::Binary(eq, a, b) = extra.kind else {
                return None;
            };
            let field = self.field(a, 0)?;
            let ty = self.check.expr_ty(a);
            if eq.node != hir::BinOpKind::Eq
                || self.field(b, 1)? != field
                || !scalar(ty)
                || self.check.expr_ty(b) != ty
                || self.check.type_dependent_def_id(extra.hir_id).is_some()
            {
                return None;
            }
            (test, Some((field, self.types.signature_type(ty).ok()?)))
        } else {
            (tail, None)
        };
        let (left, right) = self.comparison(test)?;
        let field = self.handle(left, 0)??;
        let other = self.handle(right, 1)?;
        Some((field, Query::Equal { other, key }))
    }
}

impl RcProjection {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let mut seen = HashSet::new();
        let mut forward = None;
        while seen.insert(body.id()) {
            let tail = direct_tail(body.value)?;
            let check = tcx.typeck_body(body.id());
            let id = body.id().hir_id.owner.def_id;
            let env = ty::TypingEnv::post_analysis(tcx, id);
            let first = check.pat_ty(body.params.first()?.pat);
            if !matches!(*first.kind(), ty::Ref(_, t, hir::Mutability::Not) if t.ty_adt_def().is_some_and(|def| def.is_struct()))
                || types.rc_identity_input(first)
                || track_caller(tcx, id.to_def_id())
                || !check.expr_adjustments(tail).is_empty()
            {
                return None;
            }
            let proof = Proof { types, check, body };
            if let Some((field, query)) = proof.query(tail) {
                let result = Self {
                    field,
                    query,
                    forward,
                };
                for param in body.params.get(result.arity()..)? {
                    let ty = check.pat_ty(param.pat);
                    if !scalar(ty)
                        && !(matches!(ty.kind(), ty::Param(_))
                            && tcx.type_is_copy_modulo_regions(env, ty))
                    {
                        return None;
                    }
                }
                return Some(result);
            }
            let E::Call(fun, [base, args @ ..]) = tail.kind else {
                return None;
            };
            let E::Path(ref path) = fun.kind else {
                return None;
            };
            let Res::Def(DefKind::Fn, target) = check.qpath_res(path, fun.hir_id) else {
                return None;
            };
            if parameter(body, base) != Some(0)
                || !check.expr_ty_adjusted(base).is_ref()
                || !builtin_reborrow(check.expr_adjustments(base))
                || !check.expr_adjustments(fun).is_empty()
                || args.iter().enumerate().any(|(i, arg)| {
                    !builtin_reborrow(check.expr_adjustments(arg))
                        || !(parameter(body, arg) == Some(i + 1)
                            || matches!(arg.kind, E::Lit(_)) && scalar(check.expr_ty(arg)))
                })
                || body.params.iter().skip(1).any(|p| {
                    let ty = check.pat_ty(p.pat);
                    !tcx.type_is_copy_modulo_regions(env, ty)
                })
            {
                return None;
            }
            forward.get_or_insert((target, base.hir_id));
            body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
        }
        None
    }

    pub(super) fn arity(&self) -> usize {
        if matches!(self.query, Query::Address) {
            1
        } else {
            2
        }
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.field == next.field
            && self.query == next.query
            && args
                .first()
                .is_some_and(|a| self.forward == Some((id, a.hir_id)))
    }

    pub(crate) fn input(&self, types: &Types<'_>, index: usize) -> Option<String> {
        if index >= self.arity() {
            return None;
        }
        let mut declarations = types.witness_declarations.borrow_mut();
        let mut origin = String::new();
        let (name, fields) = match &self.query {
            Query::Search { member, .. } if index == 0 => {
                let path = member
                    .map(|id| format!(".{}", types.tcx.item_name(id)))
                    .unwrap_or_default();
                let name = format!(
                    "BaRcSequence{}{}",
                    identity(self.field),
                    member
                        .map(|id| format!("_{}", identity(id)))
                        .unwrap_or_default()
                );
                declarations.entry(name.clone()).or_insert_with(|| {
                    format!(
                        "// Tokens in {}[]{path} order.\npub struct {name} {{ tokens: [u64] }}",
                        types.tcx.def_path_str(self.field)
                    )
                });
                return Some(name);
            }
            Query::Search { .. } | Query::Equal { other: None, .. } if index == 1 => {
                (RC_IDENTITY.into(), "token: u64".to_owned())
            }
            _ => {
                let mut field = self.field;
                let mut extra = None;
                if let Query::Equal { other, key } = &self.query {
                    if index == 1 {
                        field = (*other)?;
                    }
                    extra = key.as_ref();
                }
                let mut name = format!("BaRcProjection{}", identity(field));
                let mut fields = "token: u64".to_owned();
                origin = format!(
                    "// Allocation identity of {}",
                    types.tcx.def_path_str(field)
                );
                if let Some((id, ty)) = extra {
                    name.push_str(&format!("_{}", identity(*id)));
                    fields.push_str(&format!(", key: {ty}"));
                    origin.push_str(&format!(", key from {}", types.tcx.def_path_str(*id)));
                }
                origin.push('\n');
                (name, fields)
            }
        };
        declarations
            .entry(name.clone())
            .or_insert_with(|| format!("{origin}@derive(Copy)\npub struct {name} {{ {fields} }}"));
        Some(name)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn rc_projection_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &RcProjection,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let args = &self.program.functions[&self.key].params;
        let left = &args[0].0;
        let code = match &proof.query {
            Query::Address => self.expose_rc_address(left),
            Query::Equal { key, .. } => {
                let right = &args[1].0;
                let mut code = format!("{left}.token == {right}.token");
                if key.is_some() {
                    code.push_str(&format!(" && {left}.key == {right}.key"));
                }
                Ok(code)
            }
            Query::Search { position, .. } => {
                let right = &args[1].0;
                let at = self.unique_local("baAt".into());
                let (hit, miss) = if *position {
                    (format!(".Some({at})"), ".None")
                } else {
                    ("true".into(), "false")
                };
                Ok(format!(
                    "let {at}: u64 = 0u64\nwhile {at} < {left}.tokens.len() {{\n    if {left}.tokens[{at}] == {right}.token {{ return {hit} }}\n    {at} = {at} + 1u64\n}}\n{miss}"
                ))
            }
        }?;
        Ok(format!("{{\n    {}\n}}", code.replace('\n', "\n    ")))
    }
}
