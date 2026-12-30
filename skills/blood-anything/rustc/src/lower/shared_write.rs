//! Assignment evaluates the RHS before taking the exclusive borrow. The
//! provider takes ownership of the RHS, including its unwind path if the
//! borrow fails. A successful lease contains both the value and RefMut.
//! A direct Vec push instead starts with an exclusive root. Projecting
//! the destination cannot run user code, and push consumes the ticket.
use super::cell_path::{CellPath, unchanged};
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::builtin_reborrow;
use crate::types::{Types, shared_str};

#[derive(PartialEq)]
enum Text {
    Direct,
    Optional,
    Fallback(rustc_span::Symbol),
}

#[derive(PartialEq)]
enum Input {
    Ticket(Option<DefId>),
    Text(Text),
    Copy,
    Flag(bool),
}

#[derive(PartialEq)]
enum Destination {
    Cell(Option<DefId>),
    Vector { wrap: Option<DefId> },
}

pub(crate) struct SharedWrite {
    pub(crate) path: CellPath,
    destination: Destination,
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

// Only str's standard ToString instance can be replaced by a UTF-8
// snapshot. In particular, a user Display impl can reenter the cell.
fn text_source<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    rhs: &'tcx Expr<'tcx>,
) -> Option<Text> {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let E::MethodCall(_, receiver, args, _) = rhs.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(rhs.hir_id)?;
    let (input, text, convert, substitutions) = match args {
        [] if shared_str(check.expr_ty(receiver))
            && builtin_reborrow(check.expr_adjustments(receiver)) =>
        {
            let (input, text) = match receiver.kind {
                E::MethodCall(_, option, [default], _) => {
                    let unwrap = check.type_dependent_def_id(receiver.hir_id)?;
                    let E::Lit(lit) = default.kind else {
                        return None;
                    };
                    let LitKind::Str(value, _) = lit.node else {
                        return None;
                    };
                    if !types.is_option_method(unwrap)
                        || tcx.item_name(unwrap).as_str() != "unwrap_or"
                        || !builtin_reborrow(check.expr_adjustments(default))
                    {
                        return None;
                    }
                    (option, Text::Fallback(value))
                }
                _ => (receiver, Text::Direct),
            };
            (input, text, method, check.node_args(rhs.hir_id))
        }
        [callback]
            if types.is_option_method(method)
                && tcx.item_name(method).as_str() == "map"
                && matches!(callback.kind, E::Path(_))
                && check.expr_adjustments(callback).is_empty() =>
        {
            let ty::FnDef(id, args) = *check.expr_ty(callback).kind() else {
                return None;
            };
            (receiver, Text::Optional, id, args.skip_binder())
        }
        _ => return None,
    };
    if parameter(body, input) != Some(1)
        || text != Text::Direct
            && (!shared_str(types.option_payload(check.expr_ty(input))?)
                || !check.expr_adjustments(input).is_empty())
        || !tcx.is_diagnostic_item(rustc_span::Symbol::intern("to_string_method"), convert)
        || !substitutions.type_at(0).is_str()
    {
        return None;
    }
    let env = ty::TypingEnv::post_analysis(tcx, rhs.hir_id.owner.def_id);
    ty::Instance::try_resolve(tcx, env, convert, substitutions).ok()??;
    Some(text)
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
    if let E::MethodCall(..) = rhs.kind {
        return text_source(types, body, rhs).map(Input::Text);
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
    if ctor.is_none() {
        let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
        // A fieldless Copy enum already has an exact Blood value. Keep
        // its variants available to the caller and the provider.
        if scalar(input)
            || matches!(*input.kind(), ty::Adt(def, args) if def.did().is_local()
                && def.is_enum() && args.is_empty()
                && def.variants().iter().all(|v| v.fields.is_empty())
                && tcx.type_is_copy_modulo_regions(env, input)
                && types.signature_type(input).is_ok())
        {
            return Some(Input::Copy);
        }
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

// An opaque payload stays in the original Rust allocation. Its ticket
// denotes exactly one owned argument, not a snapshot of the element.
fn push<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(CellPath, Destination)> {
    let E::MethodCall(_, place, [value], _) = expr.kind else {
        return None;
    };
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let method = check.type_dependent_def_id(expr.hir_id)?;
    let vector = check.expr_ty(place);
    let ty::Adt(def, args) = *vector.kind() else {
        return None;
    };
    let element = types.vec_element(vector)?;
    if !types.global_allocator(args)
        || tcx.trait_of_assoc(method).is_some()
        || tcx
            .type_of(tcx.impl_of_assoc(method)?)
            .skip_binder()
            .ty_adt_def()
            != Some(def)
        || tcx.item_name(method).as_str() != "push"
        || !builtin_reborrow(check.expr_adjustments(place))
        || !matches!(*check.expr_ty_adjusted(place).kind(), ty::Ref(_,inner,hir::Mutability::Mut) if inner == vector)
        || !unchanged(tcx, check, value)
        || tcx.erase_and_anonymize_regions(check.expr_ty(value))
            != tcx.erase_and_anonymize_regions(element)
    {
        return None;
    }
    let path = CellPath::project(types, body, place, hir::Mutability::Mut)?;
    let (arg, wrap) = match value.kind {
        E::Struct(_, [field], hir::StructTailExpr::None) => {
            let record = element.ty_adt_def()?;
            if !record.is_struct() || record.non_enum_variant().fields.len() != 1 {
                return None;
            }
            (
                field.expr,
                Some(record.non_enum_variant().fields[check.field_index(field.hir_id)].did),
            )
        }
        _ => (value, None),
    };
    if source(types, body, arg)? != Input::Ticket(None)
        || (!types.is_partial_view(element)
            && types.signature_type(element).is_ok()
            && types
                .input_type(body, 0, check.pat_ty(body.params[0].pat), None)
                .is_ok())
    {
        return None;
    }
    Some((path, Destination::Vector { wrap }))
}

impl SharedWrite {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let mut seen = HashSet::new();
        let mut forward = None;
        let check = tcx.typeck_body(body.id());
        let receiver = check.pat_ty(body.params.first()?.pat);
        let ty::Ref(_, _, mode) = *receiver.kind() else {
            return None;
        };
        let input = body.params.get(1).map(|param| check.pat_ty(param.pat));
        let erase = |ty: Ty<'tcx>| tcx.erase_and_anonymize_regions(ty);
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let (first, rest) = body.params.split_first()?;
            let env = ty::TypingEnv::post_analysis(tcx, first.hir_id.owner.def_id);
            if erase(check.pat_ty(first.pat)) != erase(receiver)
                || track_caller(tcx, first.hir_id.owner.def_id.to_def_id())
                || rest.first().map(|p| erase(check.pat_ty(p.pat))) != input.map(erase)
                || rest.iter().skip(1).any(|param| {
                    let ty = check.pat_ty(param.pat);
                    !scalar(ty)
                        && !(matches!(ty.kind(), ty::Param(_))
                            && tcx.type_is_copy_modulo_regions(env, ty))
                })
            {
                return None;
            }
            let expr = single(body.value)?;
            if !check.expr_ty(expr).is_unit() || !check.expr_adjustments(expr).is_empty() {
                return None;
            }
            let call = match expr.kind {
                E::Call(fun, [base, value, others @ ..]) => {
                    let E::Path(ref path) = fun.kind else {
                        return None;
                    };
                    let Res::Def(DefKind::Fn, id) = check.qpath_res(path, fun.hir_id) else {
                        return None;
                    };
                    Some((id, base, value, others))
                }
                E::MethodCall(_, base, [value, others @ ..], _) if !mode.is_mut() => {
                    let id = check.type_dependent_def_id(expr.hir_id)?;
                    if tcx.trait_of_assoc(id).is_some()
                        || erase(check.expr_ty_adjusted(base)) != erase(receiver)
                        || ty::Instance::try_resolve(tcx, env, id, check.node_args(expr.hir_id))
                            .ok()??
                            .def_id()
                            != id
                    {
                        return None;
                    }
                    Some((id, base, value, others))
                }
                _ => None,
            };
            if let Some((id, base, value, others)) = call {
                if parameter(body, base) != Some(0)
                    || mode.is_mut() && source(types, body, value)? != Input::Ticket(None)
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || parameter(body, value) != Some(1)
                    || !(unchanged(tcx, check, value)
                        || shared_str(check.expr_ty(value))
                            && shared_str(check.expr_ty_adjusted(value))
                            && builtin_reborrow(check.expr_adjustments(value)))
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
            if mode.is_mut() {
                let (path, destination) = push(types, body, expr)?;
                return Some(Self {
                    path,
                    destination,
                    input: Input::Ticket(None),
                    forward,
                });
            }
            let E::Assign(lhs, rhs, _) = expr.kind else {
                return None;
            };
            let guard = match lhs.kind {
                E::Unary(hir::UnOp::Deref, g) | E::Field(g, _) => g,
                _ => return None,
            };
            let (path, payload) = CellPath::via(types, body, guard, "borrow_mut")?;
            let field = match lhs.kind {
                E::Unary(..) if check.expr_ty(lhs) == payload => None,
                E::Field(..)
                    if check.expr_ty_adjusted(guard) == payload
                        && matches!(check.expr_adjustments(guard), [adj] if matches!(
                            adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(op)) if op.mutbl.is_mut()
                        )) =>
                {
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
                destination: Destination::Cell(field),
                input,
                forward,
            });
        }
        None
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.path == next.path
            && self.destination == next.destination
            && self.input == next.input
            && args
                .first()
                .is_some_and(|arg| self.forward == Some((id, arg.hir_id)))
    }

    pub(crate) fn linear(&self) -> bool {
        matches!(self.input, Input::Ticket(_))
    }

    pub(crate) fn exclusive(&self) -> bool {
        matches!(self.destination, Destination::Vector { .. })
    }

    fn name(&self) -> String {
        if let Destination::Vector { wrap } = self.destination {
            let mut name = format!("BaVecPush{}", self.path.name());
            if let Some(field) = wrap {
                name.push_str(&format!("Wrap{}", identity(field)));
            }
            return name;
        }
        let mut name = format!("BaSharedWrite{}", self.path.name());
        if let Destination::Cell(Some(field)) = self.destination {
            name.push_str(&format!("Field{}", identity(field)));
        }
        if let Input::Ticket(Some(id)) = self.input {
            name.push_str(&format!("Wrap{}", identity(id)));
        }
        if let Input::Text(_) = self.input {
            name.push_str("Text");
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
            Input::Text(Text::Fallback(default)) => (
                "value: str".to_owned(),
                format!(
                    "{}.clone().unwrap_or({})",
                    function.params[1].0,
                    string_literal(default.as_str())?
                ),
            ),
            Input::Text(_) | Input::Copy => (
                format!("value: {}", function.params[1].1),
                function.params[1].0.clone(),
            ),
            Input::Ticket(_) => (
                format!("move value: {}", function.params[1].1),
                format!("move {}", function.params[1].0),
            ),
        };
        let path = proof.path.describe(self.tcx);
        let field = match proof.destination {
            Destination::Cell(field) => field,
            Destination::Vector { wrap } => {
                let wrap = wrap
                    .map(|id| format!("Construct {} before insertion. ", self.tcx.def_path_str(id)))
                    .unwrap_or_default();
                let decl = format!(
                    "pub service {name} {{
    // {path}. {wrap}Move into Vec::push. Return false on unwind.
    fn push(token: u64, {input}) -> bool;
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
                    return Err("conflicting vector transfer".into());
                }
                self.effects.needs.insert(name.clone());
                return Ok(format!("{{ assert {name}.push({owner}.token, {value}) }}"));
            }
        };
        let target = field
            .map(|id| self.tcx.def_path_str(id))
            .unwrap_or_else(|| "the full payload".into());
        let wrap = match proof.input {
            Input::Ticket(Some(id)) => {
                format!("Construct {} before borrowing. ", self.tcx.def_path_str(id))
            }
            Input::Text(Text::Optional) => "Map str::to_string before borrowing. ".into(),
            Input::Text(_) => "Copy str to String before borrowing. ".into(),
            _ => String::new(),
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
