//! Reborrow one sized input through a pure, possibly nested record constructor.
//! A normal generic constructor takes ownership, which cannot preserve a loan.
use super::*;
use hir::ExprKind as E;

pub struct Loan {
    pub input: usize,
    pub slice: String,
    pub output: String,
    pub site: hir::HirId,
    pub value: String,
}

struct Constructor<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    slice: &'a str,
    loan: Option<hir::HirId>,
    arguments: HashMap<hir::HirId, String>,
}

impl<'tcx> Constructor<'_, 'tcx> {
    // Only scalar projections and one linear transfer of the type parameter.
    // No calls, conversions, struct updates or local evaluation to replay.
    fn value(&mut self, expr: &Expr<'tcx>) -> Option<String> {
        if !self.check.expr_adjustments(expr).is_empty() {
            return None;
        }
        let ty = self.check.expr_ty(expr);
        if let E::Struct(_, fields, hir::StructTailExpr::None) = expr.kind {
            let ty::Adt(def, args) = *ty.kind() else {
                return None;
            };
            if !def.did().is_local()
                || !def.is_struct()
                || def.has_dtor(self.types.tcx)
                || args.len() != 1
                || !args[0].as_type()?.is_param(0)
            {
                return None;
            }
            let mut entries = Vec::new();
            for field in fields {
                entries.push(format!(
                    "{}: {}",
                    ident(field.ident),
                    self.value(field.expr)?
                ));
            }
            let name = self.types.name(def.did()).ok()?;
            return Some(format!(
                "{name}<{}> {{ {} }}",
                self.slice,
                entries.join(", ")
            ));
        }
        if ty.is_param(0) {
            let binding = loan_path_local(self.check, expr)?;
            if self.loan.take()? != binding {
                return None;
            }
            return self.arguments.get(&binding).cloned();
        }
        if !ty.is_primitive() {
            return None;
        }
        let mut place = expr;
        let mut path = Vec::new();
        while let E::Field(base, field) = place.kind {
            if !self.check.expr_adjustments(base).is_empty()
                || !base_is_record(self.check.expr_ty(base))
            {
                return None;
            }
            path.push(ident(field));
            place = base;
        }
        let binding = loan_path_local(self.check, place)?;
        path.push(self.arguments.get(&binding)?.clone());
        path.reverse();
        Some(path.join("."))
    }
}

fn base_is_record(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Adt(def, args) if def.did().is_local() && def.is_struct() && args.is_empty())
}

// A holder of a single Rust reference may construct another holder over
// the same storage. Keep the original record as lender. The generic ABI
// accepts a one-element slice for the stored reference. At each call site
// require a concrete built-in reference so no user Deref effects are lost.
pub struct Nested {
    pub params: Vec<(String, String)>,
    pub site: hir::HirId,
    pub mutable: bool,
    pub readers: HashMap<hir::HirId, String>,
    constructor: DefId,
    slice: String,
    path: String,
    metadata: hir::HirId,
}

impl Nested {
    pub fn value<'tcx>(
        &self,
        types: &Types<'tcx>,
        bindings: &HashMap<hir::HirId, String>,
    ) -> Option<String> {
        let body = types
            .tcx
            .hir_maybe_body_owned_by(self.constructor.as_local()?)?;
        let [first, second] = body.params else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, loan, _, None) = first.pat.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, metadata, _, None) = second.pat.kind else {
            return None;
        };
        let mut constructor = Constructor {
            types,
            check: types.tcx.typeck_body(body.id()),
            slice: &self.slice,
            loan: Some(loan),
            arguments: HashMap::from([
                (loan, self.path.clone()),
                (metadata, bindings.get(&self.metadata)?.clone()),
            ]),
        };
        let value = constructor.value(direct_tail(body.value)?)?;
        constructor.loan.is_none().then_some(value)
    }
}

struct Uses<'tcx> {
    check: &'tcx TypeckResults<'tcx>,
    root: hir::HirId,
    readers: HashMap<hir::HirId, String>,
    invalid: bool,
}

impl<'tcx> hir::intravisit::Visitor<'tcx> for Uses<'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let E::MethodCall(_, receiver, [arg], _) = expr.kind
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = arg.kind
            && field_slice::field_of(self.check, place, self.root)
            && self.check.expr_adjustments(place).is_empty()
            && let Some(path) = loan_field_path(self.check, place, self.root)
            && !path.is_empty()
        {
            self.readers
                .insert(expr.hir_id, format!("this.{}", path.join(".")));
            self.visit_expr(receiver);
        } else if matches!(expr.kind, E::Field(..))
            && self.check.expr_ty(expr).is_primitive()
            && field_slice::field_of(self.check, expr, self.root)
        {
            // Ordinary lowering preserves scalar reads and writes in order.
        } else if loan_path_local(self.check, expr) == Some(self.root)
            || matches!(expr.kind, E::Closure(..) | E::Ret(..))
        {
            self.invalid = true;
        } else {
            hir::intravisit::walk_expr(self, expr);
        }
    }
}

pub(super) fn nested<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<Nested> {
    use hir::intravisit::Visitor;
    let tcx = types.tcx;
    let id = key.id;
    if !id.is_local() || tcx.generics_of(id).count() != 1 || tcx.trait_of_assoc(id).is_some() {
        return None;
    }
    let sig = normalized_signature(tcx, Key::original(id)).ok()?;
    let [input, data] = sig.inputs() else {
        return None;
    };
    let ty::Ref(_, owner, mode) = *input.kind() else {
        return None;
    };
    let ty::Adt(def, params) = *owner.kind() else {
        return None;
    };
    let ty::Adt(out, args) = *sig.output().kind() else {
        return None;
    };
    if sig.safety().is_unsafe()
        || def != out
        || !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(tcx)
        || params.len() != 1
        || !params[0].as_type()?.is_param(0)
        || !base_is_record(*data)
        || !types.is_copy(*data)
        || types.borrowed(*data)
    {
        return None;
    }
    let ty::Ref(_, target, borrow) = *args[0].as_type()?.kind() else {
        return None;
    };
    let ty::Alias(_, alias) = *target.kind() else {
        return None;
    };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else {
        return None;
    };
    if borrow != mode
        || alias.args != params
        || tcx.lang_items().deref_trait() != Some(tcx.parent(def_id))
    {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, metadata, _, None) =
        body.params[1].pat.kind
    else {
        return None;
    };
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let tail = block.expr?;
    let E::Call(fun, [reference, extra]) = tail.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, kind, deref) = reference.kind else {
        return None;
    };
    let E::Unary(hir::UnOp::Deref, place) = deref.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(constructor, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let constructor_sig = normalized_signature(tcx, Key::original(constructor)).ok()?;
    let [value, info] = constructor_sig.inputs() else {
        return None;
    };
    if !matches!(fun.kind, E::Path(_))
        || !constructor.is_local()
        || tcx.trait_of_assoc(constructor).is_some()
        || tcx.generics_of(constructor).count() != 1
        || constructor_sig.safety().is_unsafe()
        || !value.is_param(0)
        || info != data
        || constructor_sig.output() != owner
        || !check.expr_adjustments(tail).is_empty()
        || !check.expr_adjustments(extra).is_empty()
        || loan_path_local(check, extra)? != metadata
        || mode != kind
        || !builtin_reborrow(check.expr_adjustments(reference))
        || !builtin_reborrow(check.expr_adjustments(place))
        || !check.expr_ty(place).is_param(0)
        || check.expr_ty(deref) != target
        || !field_slice::field_of(check, place, root)
    {
        return None;
    }
    let mut uses = Uses {
        check,
        root,
        readers: HashMap::new(),
        invalid: false,
    };
    for stmt in block.stmts {
        uses.visit_stmt(stmt);
    }
    if uses.invalid {
        return None;
    }
    let fields = loan_field_path(check, place, root)?;
    if fields.is_empty() {
        return None;
    }
    let mutable = mode == hir::Mutability::Mut;
    let element = if let Some(args) = key.args {
        let ty::Ref(_, inner, access) = *args.type_at(0).kind() else {
            return None;
        };
        if mutable && access != mode {
            return None;
        }
        types.blood(inner).ok()?
    } else {
        "BaTarget".into()
    };
    let slice = format!("[{element}]");
    Some(Nested {
        params: vec![
            (
                "this".into(),
                format!("{}<{slice}>", types.name(def.did()).ok()?),
            ),
            ("baMetadata".into(), types.blood(*data).ok()?),
        ],
        site: tail.hir_id,
        mutable,
        readers: uses.readers,
        constructor,
        slice,
        path: format!("this.{}", fields.join(".")),
        metadata,
    })
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    params: &[(String, String)],
) -> Option<Loan> {
    let tcx = types.tcx;
    let ty::Adt(def, args) = *sig.output().kind() else {
        return None;
    };
    if !def.did().is_local() || args.len() != 1 || params.len() != body.params.len() {
        return None;
    }
    let reference = args[0].as_type()?;
    let ty::Ref(_, target, hir::Mutability::Mut) = *reference.kind() else {
        return None;
    };
    if !matches!(target.kind(), ty::Param(_) | ty::Adt(..)) && !target.is_primitive() {
        return None;
    }
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let tail = block.expr?;
    let E::Call(fun, actuals) = tail.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(id, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    if !matches!(fun.kind, E::Path(_))
        || tcx.trait_of_assoc(id).is_some()
        || tcx.generics_of(id).count() != 1
        || !check.expr_adjustments(tail).is_empty()
    {
        return None;
    }
    let callee = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let signature = normalized_signature(tcx, Key::original(id)).ok()?;
    if signature.safety().is_unsafe() || callee.params.len() != actuals.len() {
        return None;
    }
    let mut scan = HasReturn { found: false };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    if scan.found {
        return None;
    }
    let mut arguments = HashMap::new();
    let mut origin = None;
    for (index, (actual, formal)) in actuals.iter().zip(callee.params).enumerate() {
        let PatKind::Binding(hir::BindingMode::NONE, formal_id, _, None) = formal.pat.kind else {
            return None;
        };
        let root = loan_path_local(check, actual)?;
        let input = body.params.iter().position(|p| {
            matches!(p.pat.kind, PatKind::Binding(hir::BindingMode::NONE, key, _, None) if key == root)
        })?;
        let ty = sig.inputs()[input];
        if signature.inputs()[index].is_param(0) {
            if ty != reference
                || !builtin_reborrow(check.expr_adjustments(actual))
                || origin.replace((input, formal_id)).is_some()
            {
                return None;
            }
        } else if !check.expr_adjustments(actual).is_empty()
            || !types.is_copy(ty)
            || !(ty.is_primitive() || base_is_record(ty))
            || types.borrowed(ty)
        {
            return None;
        }
        arguments.insert(formal_id, params[input].0.clone());
    }
    let (input, binding) = origin?;
    let slice = format!("[{}]", types.blood(target).ok()?);
    let mut constructor = Constructor {
        types,
        check: tcx.typeck_body(callee.id()),
        slice: &slice,
        loan: Some(binding),
        arguments,
    };
    let value = constructor.value(direct_tail(callee.value)?)?;
    if constructor.loan.is_some() {
        return None;
    }
    let output = format!("{}<{slice}>", types.name(def.did()).ok()?);
    Some(Loan {
        input,
        slice,
        output,
        site: tail.hir_id,
        value,
    })
}

// The cursor's state is moved, while its first field aliases a unique
// lender. A thin forwarding method may inline this exact constructor.
pub(super) fn cursor<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<(String, String, String)> {
    let tcx = types.tcx;
    let [source, state] = sig.inputs() else {
        return None;
    };
    let ty::Ref(_, target, hir::Mutability::Mut) = *source.kind() else {
        return None;
    };
    let ty::Adt(record, args) = *sig.output().kind() else {
        return None;
    };
    let loan = types.exclusive_loan(sig.output())?;
    if key.args.is_some()
        || sig.safety().is_unsafe()
        || track_caller(tcx, key.id)
        || tcx.generics_of(key.id).count() != 2
        || !target.is_param(0)
        || !target.is_sized(tcx, ty::TypingEnv::post_analysis(tcx, key.id))
        || !state.is_param(1)
        || record.repr().packed()
        || record.non_enum_variant().fields.len() != 2
        || !args.types().eq([target, *state])
    {
        return None;
    }
    let other = record.all_fields().find(|field| field.name != loan)?;
    if other.ty(tcx, args).skip_normalization() != *state
        || !record
            .all_fields()
            .any(|field| field.name == loan && field.ty(tcx, args).skip_normalization() == *source)
    {
        return None;
    }
    let mut current = body;
    for depth in 0..=1 {
        let [owner, payload] = current.params else {
            return None;
        };
        let check = tcx.typeck_body(current.id());
        let E::Block(block, None) = current.value.kind else {
            return None;
        };
        let tail = block.expr?;
        if !block.stmts.is_empty() || !check.expr_adjustments(tail).is_empty() {
            return None;
        }
        let (first, second, next) = match tail.kind {
            E::Struct(_, [a, b], hir::StructTailExpr::None)
                if check.expr_ty(tail).ty_adt_def()? == record =>
            {
                if a.ident.name == loan {
                    (a.expr, b.expr, None)
                } else {
                    (b.expr, a.expr, None)
                }
            }
            E::Call(fun, [a, b]) if depth == 0 && matches!(fun.kind, E::Path(_)) => {
                let ty::FnDef(id, subst) = *check.expr_ty(fun).kind() else {
                    return None;
                };
                if !id.is_local()
                    || tcx.def_kind(id) != DefKind::Fn
                    || !subst.skip_binder().types().eq([target, *state])
                    || track_caller(tcx, id)
                    || normalized_signature(
                        tcx,
                        Key {
                            args: Some(subst.skip_binder()),
                            ..Key::original(id)
                        },
                    )
                    .ok()?
                        != sig
                {
                    return None;
                }
                (a, b, Some(tcx.hir_maybe_body_owned_by(id.as_local()?)?))
            }
            _ => return None,
        };
        if !matches!(first.kind, E::Path(_))
            || !matches!(second.kind, E::Path(_))
            || loan_path_local(check, first)? != entry_fold::by_value(owner.pat)?
            || loan_path_local(check, second)? != entry_fold::by_value(payload.pat)?
            || !builtin_reborrow(check.expr_adjustments(first))
            || !check.expr_adjustments(second).is_empty()
        {
            return None;
        }
        if let Some(callee) = next {
            current = callee;
        } else {
            let output = types.cursor_view(sig.output())?;
            return Some((output, ident(loan), ident(other.name)));
        }
    }
    None
}

// An integer literal can initialize the independent counter without any
// additional arguments or evaluation. Keep the lender in a unit slice.
pub(super) fn counter<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<(String, String, String, String)> {
    let tcx = types.tcx;
    let [source] = sig.inputs() else { return None };
    let ty::Ref(_, target, hir::Mutability::Mut) = *source.kind() else { return None };
    let ty::Adt(record, args) = *sig.output().kind() else { return None };
    let loan = types.exclusive_loan(sig.output())?;
    if !key.is_original()
        || sig.safety().is_unsafe()
        || track_caller(tcx, key.id)
        || !matches!(target.kind(), ty::Param(_))
        || !target.is_sized(tcx, ty::TypingEnv::post_analysis(tcx, key.id))
        || !args.types().eq([target])
        || record.repr().packed()
        || record.non_enum_variant().fields.len() != 2
        || !record.all_fields().any(|f| f.name == loan && f.ty(tcx, args).skip_normalization() == *source)
    {
        return None;
    }
    let [owner] = body.params else { return None };
    let check = tcx.typeck_body(body.id());
    let E::Block(block, None) = body.value.kind else { return None };
    let tail = block.expr?;
    let E::Struct(_, [a, b], hir::StructTailExpr::None) = tail.kind else { return None };
    let (field, state) = if a.ident.name == loan { (a, b) } else { (b, a) };
    let E::Lit(literal) = state.expr.kind else { return None };
    let rustc_ast::LitKind::Int(n, _) = literal.node else { return None };
    let ty = check.expr_ty(state.expr);
    if !block.stmts.is_empty()
        || check.expr_ty(tail).ty_adt_def()? != record
        || !check.expr_adjustments(tail).is_empty()
        || !matches!(field.expr.kind, E::Path(_))
        || loan_path_local(check, field.expr)? != entry_fold::by_value(owner.pat)?
        || !builtin_reborrow(check.expr_adjustments(field.expr))
        || !check.expr_adjustments(state.expr).is_empty()
        || !ty.is_integral()
        || wide_int(ty)
    {
        return None;
    }
    let initial = format!("{}{}", n.get(), types.blood(ty).ok()?);
    Some((types.cursor_view(sig.output())?, ident(loan), ident(state.ident), initial))
}
