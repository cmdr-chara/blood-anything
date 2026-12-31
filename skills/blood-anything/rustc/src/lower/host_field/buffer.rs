//! A formatter can be lent to an initially empty byte buffer. Check every
//! use of both bindings before substituting the live sink and its flag.
//! Regular expression lowering still handles conditionals, errors and returns.
use super::*;
use crate::program::{entry_fold::by_value, initial_record::zero, loan_path_local};
use crate::types::array_len;

pub(crate) struct Buffer {
    pub(crate) record: DefId,
    pub(crate) ty: String,
    pub(crate) binding: hir::HirId,
    pub(crate) alternate: hir::HirId,
    pub(crate) init: hir::HirId,
    pub(crate) fields: String,
    pub(crate) loans: Vec<hir::HirId>,
    flush: hir::HirId,
}

impl Buffer {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sink: &str,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let check = tcx.typeck_body(body.id());
        let [receiver, formatter] = body.params else {
            return None;
        };
        let input = by_value(receiver.pat)?;
        let owner = by_value(formatter.pat)?;
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let mut stmts = block
            .stmts
            .iter()
            .filter(|s| !matches!(s.kind, StmtKind::Item(_)));
        let StmtKind::Let(flag) = stmts.next()?.kind else {
            return None;
        };
        let StmtKind::Let(local) = stmts.next()?.kind else {
            return None;
        };
        let alternate = flag.init?;
        let E::MethodCall(_, arg, [], _) = alternate.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(alternate.hir_id)?;
        if loan_path_local(check, arg) != Some(owner)
            || !builtin_reborrow(check.expr_adjustments(arg))
            || method.is_local()
            || tcx.trait_of_assoc(method).is_some()
            || tcx.item_name(method).as_str() != "alternate"
            || !crate::types::fmt_sink(tcx, tcx.type_of(tcx.impl_of_assoc(method)?).skip_binder())
            || super::super::ceded::sites(tcx, body, owner).len() != 2
        {
            return None;
        }
        let PatKind::Binding(hir::BindingMode::MUT, binding, _, None) = local.pat.kind else {
            return None;
        };
        let init = local.init?;
        let E::Struct(_, [inner, buf, len], hir::StructTailExpr::None) = init.kind else {
            return None;
        };
        let ty::Adt(def, params) = *check.expr_ty(init).kind() else {
            return None;
        };
        let E::Repeat(byte, _) = buf.expr.kind else {
            return None;
        };
        let ty::Array(element, n) = *check.expr_ty(buf.expr).kind() else {
            return None;
        };
        if !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || def.repr().packed()
            || params.types().next().is_some()
            || params.consts().next().is_some()
            || loan_path_local(check, inner.expr) != Some(owner)
            || !builtin_reborrow(check.expr_adjustments(inner.expr))
            || !super::formatter::formatter(tcx, check.expr_ty_adjusted(inner.expr))
            || element != tcx.types.u8
            || !zero(byte)
            || !zero(len.expr)
            || check.expr_ty(len.expr) != tcx.types.usize
        {
            return None;
        }
        let n = array_len(tcx, n)?;
        let fields = format!(
            "{}: move {sink}, {}: [0u8; {n}], {}: 0",
            ident(inner.ident),
            ident(buf.ident),
            ident(len.ident)
        );
        let ty = format!("BaFmtBuffer_{}", types.external_name(def.did()));
        let mut loans = Vec::new();
        let mut flush = None;
        for place in super::super::ceded::sites(tcx, body, binding) {
            let hir::Node::Expr(borrow) = tcx.parent_hir_node(place.hir_id) else {
                return None;
            };
            let hir::Node::Expr(call) = tcx.parent_hir_node(borrow.hir_id) else {
                return None;
            };
            let E::Call(fun, [first, rest @ ..]) = call.kind else {
                return None;
            };
            if call.hir_id.owner != body.id().hir_id.owner
                || first.hir_id != borrow.hir_id
                || !matches!(
                    borrow.kind,
                    E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, _)
                )
                || !matches!(fun.kind, E::Path(_))
                || !builtin_reborrow(check.expr_adjustments(borrow))
            {
                return None;
            }
            let ty::FnDef(id, _) = *check.expr_ty(fun).kind() else {
                return None;
            };
            match rest {
                [value] if id.is_local() && loan_path_local(check, value) == Some(input) => {
                    loans.push(call.hir_id);
                }
                [] if !id.is_local()
                    && tcx.item_name(id).as_str() == "flush"
                    && matches!(
                        tcx.def_path_str(tcx.trait_of_assoc(id)?).as_str(),
                        "std::io::Write" | "core::io::Write"
                    )
                    && flush.is_none() =>
                {
                    flush = Some(borrow.hir_id)
                }
                _ => return None,
            }
        }
        if loans.is_empty() {
            return None;
        }
        Some(Self {
            record: def.did(),
            ty,
            binding,
            alternate: alternate.hir_id,
            init: init.hir_id,
            fields,
            loans,
            flush: flush?,
        })
    }

    pub(crate) fn forwards(&self, host: &HostField, args: &[&Expr<'_>]) -> bool {
        matches!(args,[borrow] if borrow.hir_id==self.flush && self.ty==host.input)
    }
}
