//! Assignment evaluates the RHS before taking the exclusive borrow. The
//! provider takes ownership of the RHS, including its unwind path if the
//! borrow fails. A successful lease contains both the value and RefMut.
use super::cell_path::{CellPath, unchanged};
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::builtin_reborrow;
use crate::types::Types;

#[derive(PartialEq)]
enum Input {
    Ticket(Option<DefId>),
    Scalar,
    Flag(bool),
}

pub(crate) struct SharedWrite {
    pub(crate) path: CellPath,
    field: Option<DefId>,
    input: Input,
    forward: Option<(DefId, hir::HirId)>,
}

pub(super) fn single<'tcx>(mut expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    while let E::Block(block, None) = expr.kind {
        expr = match (block.stmts, block.expr) {
            ([], Some(tail)) => tail,
            ([stmt], None) if let StmtKind::Semi(expr) = stmt.kind => expr,
            _ => return None,
        };
    }
    Some(expr)
}

fn source<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    rhs: &'tcx Expr<'tcx>,
) -> Option<Input> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    if !unchanged(tcx, check, rhs) {
        return None;
    }
    if let E::Lit(lit) = rhs.kind
        && let rustc_ast::LitKind::Bool(b) = lit.node
    {
        return (body.params.len() == 1).then_some(Input::Flag(b));
    }
    let (value, ctor) = if let E::Call(callee, [arg]) = rhs.kind {
        let E::Path(ref path) = callee.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), id) = check.qpath_res(path, callee.hir_id) else {
            return None;
        };
        let target = check.expr_ty(rhs).ty_adt_def()?;
        if !target.is_enum()
            || tcx.parent(tcx.parent(id)) != target.did()
            || !unchanged(tcx, check, arg)
        {
            return None;
        }
        (arg, Some(tcx.parent(id)))
    } else {
        (rhs, None)
    };
    if parameter(body, value) != Some(1) {
        return None;
    }
    // HIR expressions may carry erased regions. Require the declared
    // input itself to own its data or contain only static references.
    let sig = tcx
        .fn_sig(body.id().hir_id.owner.def_id)
        .instantiate_identity()
        .skip_binder();
    let input = *sig.inputs().get(1)?;
    if tcx.erase_and_anonymize_regions(input)
        != tcx.erase_and_anonymize_regions(check.expr_ty(value))
    {
        return None;
    }
    if scalar(input) && ctor.is_none() {
        return Some(Input::Scalar);
    }
    if !matches!(input.kind(),ty::Adt(def,_) if !def.is_union())
        || input.has_non_region_param()
        || types.borrowed(input)
        || input
            .walk()
            .any(|a| a.as_region().is_some_and(|r| !r.is_static()))
    {
        return None;
    }
    Some(Input::Ticket(ctor))
}

impl SharedWrite {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let mut seen = HashSet::new();
        let mut forward = None;
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let (first, rest) = body.params.split_first()?;
            let env = ty::TypingEnv::post_analysis(tcx, first.hir_id.owner.def_id);
            if !matches!(
                check.pat_ty(first.pat).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            ) || rest.iter().skip(1).any(|param| {
                let ty = check.pat_ty(param.pat);
                !scalar(ty)
                    && !(matches!(ty.kind(), ty::Param(_))
                        && tcx.type_is_copy_modulo_regions(env, ty))
            }) {
                return None;
            }
            let expr = single(body.value)?;
            if !check.expr_ty(expr).is_unit() || !check.expr_adjustments(expr).is_empty() {
                return None;
            }
            if let E::Call(fun, [base, value, others @ ..]) = expr.kind {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, fun.hir_id) else {
                    return None;
                };
                if parameter(body, base) != Some(0)
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || parameter(body, value) != Some(1)
                    || !unchanged(tcx, check, value)
                    || others.iter().any(|arg| {
                        !check.expr_adjustments(arg).is_empty()
                            || !(parameter(body, arg).is_some_and(|i| i > 1)
                                || matches!(arg.kind, E::Lit(_)))
                    })
                {
                    return None;
                }
                forward.get_or_insert((id, base.hir_id));
                body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                continue;
            }
            let E::Assign(lhs, rhs, _) = expr.kind else {
                return None;
            };
            let guard = match lhs.kind {
                E::Unary(hir::UnOp::Deref, g) | E::Field(g, _) => g,
                _ => return None,
            };
            let (path, payload) = CellPath::prove(types, body, guard, "borrow_mut")?;
            let field = match lhs.kind {
                E::Unary(..) if check.expr_ty(lhs) == payload => None,
                E::Field(..) if check.expr_ty_adjusted(guard) == payload => {
                    let record = payload.ty_adt_def()?;
                    if !record.is_struct() || record.repr().packed() {
                        return None;
                    }
                    Some(record.non_enum_variant().fields[check.field_index(lhs.hir_id)].did)
                }
                _ => return None,
            };
            let input = source(types, body, rhs)?;
            return Some(Self {
                path,
                field,
                input,
                forward,
            });
        }
        None
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.path == next.path
            && self.field == next.field
            && self.input == next.input
            && args
                .first()
                .is_some_and(|arg| self.forward == Some((id, arg.hir_id)))
    }

    pub(crate) fn linear(&self) -> bool {
        matches!(self.input, Input::Ticket(_))
    }

    fn name(&self) -> String {
        let mut name = format!("BaSharedWrite{}", self.path.name());
        if let Some(field) = self.field {
            name.push_str(&format!("Field{}", identity(field)));
        }
        if let Input::Ticket(Some(id)) = self.input {
            name.push_str(&format!("Wrap{}", identity(id)));
        }
        name
    }

    pub(crate) fn value_type(&self, types: &Types<'_>) -> String {
        let name = format!("{}Value", self.name());
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub linear struct {name} {{ ticket: u64 }}"));
        name
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn shared_write_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &SharedWrite,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let name = proof.name();
        if self.unique_local(name.clone()) != name {
            return Err("shadowed shared write provider".into());
        }
        let lease = format!("{name}Lease");
        let guard = self.unique_local("baGuard".into());
        let function = &self.program.functions[&self.key];
        let owner = &function.params[0].0;
        let (input, value) = match proof.input {
            Input::Flag(b) => ("value: bool".to_owned(), b.to_string()),
            Input::Scalar => (
                format!("value: {}", function.params[1].1),
                function.params[1].0.clone(),
            ),
            Input::Ticket(_) => (
                format!("move value: {}", function.params[1].1),
                format!("move {}", function.params[1].0),
            ),
        };
        let path = proof.path.describe(self.tcx);
        let target = proof
            .field
            .map(|id| self.tcx.def_path_str(id))
            .unwrap_or_else(|| "the full payload".into());
        let wrap = if let Input::Ticket(Some(id)) = proof.input {
            format!("Construct {} before borrowing. ", self.tcx.def_path_str(id))
        } else {
            String::new()
        };
        let decl = format!(
            "pub linear struct {lease} {{ ticket: u64 }}\npub service {name} {{
    // {path}. {wrap}Hold value across borrow_mut, drop on unwind.
    fn begin(token: u64, {input}) -> Option<{lease}>;
    // Assign to {target} under the guard. Release on return or unwind.
    fn store(move guard: {lease});
}}"
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting shared write service".into());
        }
        self.effects.needs.insert(name.clone());
        Ok(format!(
            "{{ match move {name}.begin({owner}.token, {value}) {{
    .None => {{ assert false }},
    .Some({guard}) => {name}.store(move {guard})
}} }}"
        ))
    }
}
