//! Lend the payloads of a two-sided enum to a scoped callback. A Blood
//! match binding is a value, so rebuild the active variant with the edited
//! payloads before returning the callback's result. The borrowed slots cannot
//! escape. Copy bounds exclude observable destruction on replacement.
use super::*;
use hir::{BindingMode, ExprKind as E, HirId, Mutability, Pat, StmtKind as St};

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Borrow,
    Project(Mutability),
    ReplaceBoth,
    Replace(usize),
    Default {
        side: usize,
        target: DefId,
        lazy: bool,
    },
}

pub(crate) struct PairLoan {
    action: Action,
    variants: [String; 3],
    owner: DefId,
}

struct Proof<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    this: HirId,
    variants: [DefId; 3],
    method: DefId,
    mode: Mutability,
}

fn binding(pat: &Pat<'_>) -> Option<HirId> {
    let PatKind::Binding(BindingMode::NONE, id, _, None) = pat.kind else {
        return None;
    };
    Some(id)
}

impl<'tcx> Proof<'tcx> {
    fn is(&self, expr: &Expr<'tcx>, id: HirId) -> bool {
        loan_path_local(self.check, expr) == Some(id)
            && builtin_reborrow(self.check.expr_adjustments(expr))
    }

    fn deref(&self, expr: &Expr<'tcx>, id: HirId) -> bool {
        matches!(expr.kind,E::Unary(hir::UnOp::Deref,base) if self.is(base,id)
            && matches!(self.check.expr_ty(base).kind(),ty::Ref(_,_,mode) if *mode == self.mode))
    }

    fn variant(&self, res: Res) -> Option<usize> {
        let Res::Def(DefKind::Ctor(hir::def::CtorOf::Variant, _), ctor) = res else {
            return None;
        };
        self.variants
            .iter()
            .position(|id| *id == self.tcx.parent(ctor))
    }

    // One slot per type parameter. A missing slot can be either an
    // absent field or an explicit wildcard in the two-field case.
    fn pattern(&self, pat: &Pat<'tcx>, tag: usize) -> Option<[Option<HirId>; 2]> {
        let PatKind::TupleStruct(ref path, fields, dots) = pat.kind else {
            return None;
        };
        if dots.as_opt_usize().is_some()
            || self.variant(self.check.qpath_res(path, pat.hir_id))? != tag
        {
            return None;
        }
        let mut result = [None, None];
        for (i, p) in fields.iter().enumerate() {
            if matches!(p.kind, PatKind::Wild) {
                continue;
            }
            let PatKind::Binding(_, id, _, None) = p.kind else {
                return None;
            };
            let expected = if self.mode.is_mut() {
                BindingMode::REF_MUT
            } else {
                BindingMode::REF
            };
            if self.check.pat_binding_modes().get(id) != Some(&expected) {
                return None;
            }
            result[if tag == 2 { i } else { tag }] = Some(id);
        }
        Some(result)
    }

    fn constructor(&self, expr: &Expr<'tcx>, tag: usize) -> Option<&'tcx [Expr<'tcx>]> {
        let E::Call(fun, args) = expr.kind else {
            return None;
        };
        let E::Path(ref path) = fun.kind else {
            return None;
        };
        (self.variant(self.check.qpath_res(path, fun.hir_id))? == tag).then_some(args)
    }

    fn construct(&self, expr: &Expr<'tcx>, tag: usize, fields: &[HirId]) -> Option<()> {
        let args = self.constructor(expr, tag)?;
        (fields.len() == args.len() && args.iter().zip(fields).all(|(e, id)| self.is(e, *id)))
            .then_some(())
    }

    // A reference to a payload is first unwrapped, then exactly one
    // user-defined dereference runs before borrowing its target.
    fn projected(&self, arg: &Expr<'tcx>, id: HirId) -> Option<()> {
        use ty::adjustment::{Adjust, DerefAdjustKind};
        let [base, deref, borrow] = self.check.expr_adjustments(arg) else {
            return None;
        };
        let ty::Alias(_, alias) = *deref.target.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else {
            return None;
        };
        (loan_path_local(self.check, arg)? == id
            && matches!(base.kind, Adjust::Deref(DerefAdjustKind::Builtin))
            && matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(op)) if op.mutbl == self.mode)
            && matches!(borrow.kind, Adjust::Borrow(_))
            && self.tcx.lang_items().deref_trait() == Some(self.tcx.parent(def_id))
            && alias.args.type_at(0) == base.target)
        .then_some(())
    }

    fn borrow(&self, tail: &Expr<'tcx>, project: bool) -> Option<Action> {
        let E::Match(head, arms, hir::MatchSource::Normal) = tail.kind else {
            return None;
        };
        if !self.deref(head, self.this) || arms.len() != 3 {
            return None;
        }
        for (tag, arm) in arms.iter().enumerate() {
            if arm.guard.is_some() {
                return None;
            }
            let fields = self.pattern(arm.pat, tag)?;
            let args = self.constructor(arm.body, tag)?;
            if args.len() != fields.iter().flatten().count() {
                return None;
            }
            for (arg, id) in args.iter().zip(fields.into_iter().flatten()) {
                if project {
                    self.projected(arg, id)?;
                } else if !self.is(arg, id) {
                    return None;
                }
            }
        }
        Some(if project {
            Action::Project(self.mode)
        } else {
            Action::Borrow
        })
    }

    fn external(&self, fun: &Expr<'tcx>, path: &str) -> Option<()> {
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        (matches!(fun.kind, E::Path(_))
            && !id.is_local()
            && matches!(self.tcx.crate_name(id.krate).as_str(), "core" | "std")
            && self.tcx.def_path_str(id).split_once("::")?.1 == path)
            .then_some(())
    }

    // The fallback is unreachable only after a proven write of the
    // two-field variant to exactly the same receiver.
    fn after_write(&self, tail: &Expr<'tcx>, side: Option<usize>) -> Option<()> {
        let E::If(cond, yes, Some(no)) = tail.kind else {
            return None;
        };
        let E::Let(test) = strip_trivial_hir(cond).kind else {
            return None;
        };
        let E::Call(fun, []) = strip_trivial_hir(no).kind else {
            return None;
        };
        self.external(fun, "hint::unreachable_unchecked")?;
        if !self.is(test.init, self.this) {
            return None;
        }
        let fields = self.pattern(test.pat, 2)?;
        let value = strip_trivial_hir(yes);
        if let Some(i) = side {
            (fields[1 - i].is_none() && self.is(value, fields[i]?)).then_some(())
        } else {
            let E::Tup([a, b]) = value.kind else {
                return None;
            };
            (self.is(a, fields[0]?) && self.is(b, fields[1]?)).then_some(())
        }
    }

    fn replace_both(&self, body: &hir::Body<'tcx>, left: HirId, right: HirId) -> Option<Action> {
        let E::Block(b, None) = body.value.kind else {
            return None;
        };
        let [stmt] = b.stmts else { return None };
        let St::Semi(assign) = stmt.kind else {
            return None;
        };
        let E::Assign(place, value, _) = assign.kind else {
            return None;
        };
        if !self.deref(place, self.this) {
            return None;
        }
        self.construct(value, 2, &[left, right])?;
        self.after_write(b.expr?, None)?;
        Some(Action::ReplaceBoth)
    }

    fn cast(&self, e: &Expr<'tcx>, id: HirId) -> Option<()> {
        let E::Cast(v, _) = e.kind else { return None };
        let ty::Ref(_, referent, Mutability::Mut) = *self.check.expr_ty(v).kind() else {
            return None;
        };
        let ty::RawPtr(target, Mutability::Mut) = *self.check.expr_ty(e).kind() else {
            return None;
        };
        (target == referent && self.is(v, id)).then_some(())
    }

    fn promote(&self, block: &Expr<'tcx>, side: usize, other: HirId, value: HirId) -> Option<()> {
        let E::Block(b, None) = block.kind else {
            return None;
        };
        let [stmt] = b.stmts else { return None };
        let St::Expr(transfer) = stmt.kind else {
            return None;
        };
        let E::Block(raw, None) = transfer.kind else {
            return None;
        };
        let ([read, write], None) = (raw.stmts, raw.expr) else {
            return None;
        };
        let (St::Let(let_old), St::Semi(store)) = (read.kind, write.kind) else {
            return None;
        };
        if let_old.els.is_some() {
            return None;
        }
        let old = binding(let_old.pat)?;
        let E::Call(load, [src]) = let_old.init?.kind else {
            return None;
        };
        let E::Call(put, [dst, both]) = store.kind else {
            return None;
        };
        self.external(load, "ptr::read")?;
        self.external(put, "ptr::write")?;
        self.cast(src, other)?;
        self.cast(dst, self.this)?;
        let fields = if side == 0 {
            [value, old]
        } else {
            [old, value]
        };
        self.construct(both, 2, &fields)?;
        self.after_write(b.expr?, Some(side))
    }

    fn target(&self, e: &Expr<'tcx>, recv: &Expr<'tcx>) -> Option<DefId> {
        let id = self.check.type_dependent_def_id(e.hir_id)?;
        (id.is_local()
            && id != self.method
            && self.tcx.parent(id) == self.tcx.parent(self.method)
            && self.tcx.trait_of_assoc(id).is_none()
            && self.is(recv, self.this))
        .then_some(id)
    }

    fn single(&self, tail: &Expr<'tcx>, side: usize, arg: HirId, lazy: bool) -> Option<Action> {
        if let E::MethodCall(_, recv, [factory], _) = tail.kind {
            let E::Closure(c) = factory.kind else {
                return None;
            };
            let body = self.tcx.hir_body(c.body);
            if lazy || !body.params.is_empty() || !self.is(body.value, arg) {
                return None;
            }
            return Some(Action::Default {
                side,
                target: self.target(tail, recv)?,
                lazy: false,
            });
        }
        let E::Match(head, [present, missing], hir::MatchSource::Normal) = tail.kind else {
            return None;
        };
        if !self.is(head, self.this) || present.guard.is_some() || missing.guard.is_some() {
            return None;
        }
        let PatKind::Or([one, two]) = present.pat.kind else {
            return None;
        };
        let first = self.pattern(one, side)?;
        let current = first[side]?;
        if self.pattern(two, 2)? != first {
            return None;
        }
        let other = self.pattern(missing.pat, 1 - side)?;
        if lazy {
            let E::MethodCall(_, recv, [call], _) = missing.body.kind else {
                return None;
            };
            let E::Call(factory, []) = call.kind else {
                return None;
            };
            let tr = self
                .tcx
                .trait_of_assoc(self.check.type_dependent_def_id(call.hir_id)?)?;
            if !self.tcx.is_lang_item(tr, crate::LangItem::FnOnce)
                || !self.is(factory, arg)
                || other != [None, None]
                || !self.is(present.body, current)
            {
                return None;
            }
            return Some(Action::Default {
                side,
                target: self.target(missing.body, recv)?,
                lazy: true,
            });
        }
        let E::Block(b, None) = present.body.kind else {
            return None;
        };
        let [stmt] = b.stmts else { return None };
        let St::Semi(assign) = stmt.kind else {
            return None;
        };
        let E::Assign(place, value, _) = assign.kind else {
            return None;
        };
        if !self.deref(place, current) || !self.is(value, arg) || !self.is(b.expr?, current) {
            return None;
        }
        self.promote(missing.body, side, other[1 - side]?, arg)?;
        Some(Action::Replace(side))
    }
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    f: &mut Function<'tcx>,
) -> Option<PairLoan> {
    let tcx = types.tcx;
    if !key.is_original()
        || tcx.def_kind(key.id) != DefKind::AssocFn
        || tcx.trait_of_assoc(key.id).is_some()
        || sig.safety().is_unsafe()
        || track_caller(tcx, key.id)
        || sig.inputs().len() != body.params.len()
    {
        return None;
    }
    let (&receiver, rest) = sig.inputs().split_first()?;
    let ty::Ref(_, owner, mode) = *receiver.kind() else {
        return None;
    };
    let ty::Adt(def, params) = *owner.kind() else {
        return None;
    };
    if (!mode.is_mut() && !rest.is_empty())
        || !def.did().is_local()
        || !def.is_enum()
        || def.variants().len() != 3
        || def.has_dtor(tcx)
        || params.len() != 2
        || params.types().count() != 2
        || types.is_partial_view(owner)
        || !types.is_copy_with_copy_params(owner)
    {
        return None;
    }
    let (a, b) = (params.type_at(0), params.type_at(1));
    let generics = ty::GenericArgs::identity_for_item(tcx, key.id);
    let params_tys: Vec<_> = generics.types().collect();
    if !params_tys.starts_with(&[a, b]) || generics.consts().next().is_some() {
        return None;
    }
    let mut variants = [None; 3];
    for v in def.variants() {
        let fields: Vec<_> = v
            .fields
            .iter()
            .map(|f| f.ty(tcx, params).skip_normalization())
            .collect();
        let i = if fields == [a] {
            0
        } else if fields == [b] {
            1
        } else if fields == [a, b] {
            2
        } else {
            return None;
        };
        v.ctor_def_id()?;
        variants[i] = Some(v.def_id);
    }
    let scan = Proof {
        tcx,
        check: tcx.typeck_body(body.id()),
        this: binding(body.params.first()?.pat)?,
        variants: [variants[0]?, variants[1]?, variants[2]?],
        method: key.id,
        mode,
    };
    let slot =
        |t: Ty<'tcx>, elem| matches!(t.kind(),ty::Ref(_,inner,Mutability::Mut) if *inner==elem);
    let projected = |t: Ty<'tcx>, elem| {
        let ty::Ref(_, target, m) = *t.kind() else {
            return false;
        };
        let ty::Alias(_, alias) = *target.kind() else {
            return false;
        };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else {
            return false;
        };
        m == mode
            && tcx.lang_items().deref_trait() == Some(tcx.parent(def_id))
            && alias.args.type_at(0) == elem
    };
    let action = match (rest, sig.output().kind()) {
        ([], ty::Adt(out, args))
            if *out == def
                && params_tys.len() == 2
                && slot(args.type_at(0), a)
                && slot(args.type_at(1), b) =>
        {
            if !mode.is_mut() {
                return None;
            }
            scan.borrow(direct_tail(body.value)?, false)?
        }
        ([], ty::Adt(out, args))
            if *out == def
                && params_tys.len() == 2
                && projected(args.type_at(0), a)
                && projected(args.type_at(1), b) =>
        {
            scan.borrow(direct_tail(body.value)?, true)?
        }
        ([x, y], ty::Tuple(t))
            if params_tys.len() == 2
                && *x == a
                && *y == b
                && t.len() == 2
                && slot(t[0], a)
                && slot(t[1], b) =>
        {
            scan.replace_both(
                body,
                binding(body.params[1].pat)?,
                binding(body.params[2].pat)?,
            )?
        }
        ([arg], ty::Ref(_, item, Mutability::Mut)) => {
            let side = [a, b].iter().position(|t| t == item)?;
            let lazy = params_tys.len() == 3 && params_tys[2] == *arg;
            if !lazy && (params_tys.len() != 2 || arg != item) {
                return None;
            }
            scan.single(
                direct_tail(body.value)?,
                side,
                binding(body.params[1].pat)?,
                lazy,
            )?
        }
        _ => return None,
    };
    types.blood(owner).ok()?;
    let owner_name = types.name(def.did()).ok()?;
    f.generics = vec![
        "A: Copy + std.Storable".into(),
        "B: Copy + std.Storable".into(),
    ];
    f.params = vec![("this".into(), format!("{owner_name}<A, B>"))];
    if matches!(action, Action::Project(_)) {
        f.generics.extend([
            "X: Copy + std.Storable".into(),
            "Y: Copy + std.Storable".into(),
        ]);
    }
    f.erased_borrows = true;
    if mode.is_mut() {
        f.effects.mutable.insert(0);
        f.generics.push("R: std.Storable".into());
        f.output = "R".into();
    }
    match action {
        Action::Project(Mutability::Not) => {
            f.output = format!("{owner_name}<X, Y>");
            f.params.extend([
                ("projectFirst".into(), "(A) -> X".into()),
                ("projectSecond".into(), "(B) -> Y".into()),
            ]);
        }
        Action::Project(Mutability::Mut) => {
            f.params.extend([
                ("projectFirst".into(), "(mut A, (mut X) -> R) -> R".into()),
                ("projectSecond".into(), "(mut B, (mut Y) -> R) -> R".into()),
                ("first".into(), "(mut X) -> R".into()),
                ("second".into(), "(mut Y) -> R".into()),
                ("both".into(), "(mut X, mut Y) -> R".into()),
            ]);
        }
        Action::Borrow => {
            f.params.extend([
                ("first".into(), "(mut A) -> R".into()),
                ("second".into(), "(mut B) -> R".into()),
                ("both".into(), "(mut A, mut B) -> R".into()),
            ]);
        }
        Action::ReplaceBoth => {
            f.params.extend([
                ("a".into(), "A".into()),
                ("b".into(), "B".into()),
                ("visit".into(), "(mut A, mut B) -> R".into()),
            ]);
        }
        Action::Default { side, .. } | Action::Replace(side) => {
            let t = ["A", "B"][side];
            if matches!(action, Action::Default { lazy: true, .. }) {
                f.params.push(("create".into(), format!("() -> {t}")));
            } else {
                f.params.push(("value".into(), t.into()));
            }
            f.params.push(("visit".into(), format!("(mut {t}) -> R")));
        }
    }
    Some(PairLoan {
        action,
        variants: scan.variants.map(|id| ident(tcx.item_name(id))),
        owner: def.did(),
    })
}

impl PairLoan {
    pub(super) fn render<'tcx>(
        &self,
        program: &Program<'tcx>,
        lower: &mut Lower<'_, 'tcx>,
    ) -> Code {
        let [left, right, both] = &self.variants;
        let owner = format!("{}<A, B>", program.types.name(self.owner)?);
        match self.action {
            Action::Project(Mutability::Not) => {
                let target = format!("{}<X, Y>", program.types.name(self.owner)?);
                Ok(format!(
                    "{{
    match this {{
        .{left} {{ field0: x }} => {target}.{left} {{ field0: projectFirst(x) }},
        .{right} {{ field0: y }} => {target}.{right} {{ field0: projectSecond(y) }},
        .{both} {{ field0: x, field1: y }} => {{
            let a = projectFirst(x)
            let b = projectSecond(y)
            {target}.{both} {{ field0: a, field1: b }}
        }}
    }}
}}"
                ))
            }
            Action::Borrow | Action::Project(Mutability::Mut) => {
                // Nest the loans in source order. The first target stays
                // live until the second target has been written back.
                let (visit_left, visit_right, visit_pair) = if self.action == Action::Borrow {
                    ("first(mut a)", "second(mut b)", "both(mut a, mut b)")
                } else {
                    (
                        "projectFirst(mut a, first)",
                        "projectSecond(mut b, second)",
                        "projectFirst(mut a, { (mut left: X) -> R => projectSecond(mut b, { (mut right: Y) -> R => both(mut left, mut right) }) })",
                    )
                };
                Ok(format!(
                    "{{
    match this {{
        .{left} {{ field0: x }} => {{
            let a = x
            let result = {visit_left}
            this = {owner}.{left} {{ field0: a }}
            result
        }},
        .{right} {{ field0: y }} => {{
            let b = y
            let result = {visit_right}
            this = {owner}.{right} {{ field0: b }}
            result
        }},
        .{both} {{ field0: x, field1: y }} => {{
            let a = x
            let b = y
            let result = {visit_pair}
            this = {owner}.{both} {{ field0: a, field1: b }}
            result
        }}
    }}
}}"
                ))
            }
            Action::ReplaceBoth => Ok(format!(
                "{{
    let x = a
    let y = b
    let result = visit(mut x, mut y)
    this = {owner}.{both} {{ field0: x, field1: y }}
    result
}}"
            )),
            Action::Replace(side) => {
                let one = &self.variants[side];
                let other = &self.variants[1 - side];
                let pair = if side == 0 {
                    "field0: item, field1: peer"
                } else {
                    "field0: peer, field1: item"
                };
                let pat = if side == 0 {
                    "field0: _, field1: peer"
                } else {
                    "field0: peer, field1: _"
                };
                Ok(format!(
                    "{{
    let item = value
    let result = visit(mut item)
    this = match this {{
        .{one} {{ field0: _ }} => {owner}.{one} {{ field0: item }},
        .{other} {{ field0: peer }} => {owner}.{both} {{ {pair} }},
        .{both} {{ {pat} }} => {owner}.{both} {{ {pair} }}
    }}
    result
}}"
                ))
            }
            Action::Default { side, target, lazy } => {
                let lookup = |id| {
                    program
                        .functions
                        .get(&Key::original(id))
                        .and_then(|f| f.pair_loan.as_ref())
                        .filter(|p| p.owner == self.owner)
                        .map(|p| p.action)
                };
                // Fold only a closure returning the eager input into the
                // corresponding lazy helper, after checking both callees.
                let insert = if lazy {
                    target
                } else if let Some(Action::Default {
                    side: s,
                    target: id,
                    lazy: true,
                }) = lookup(target)
                    && s == side
                {
                    id
                } else {
                    return Err("unproven default factory".into());
                };
                if lookup(insert) != Some(Action::Replace(side)) {
                    return Err("unproven enum insertion".into());
                }
                let key = Key::original(insert);
                lower.calls.push(Call {
                    target: key,
                    handles_error: false,
                    origins: vec![Some(0), None, None],
                });
                let write = &program.functions[&key].name;
                let one = &self.variants[side];
                let other = &self.variants[1 - side];
                let present = if side == 0 {
                    "field0: x, field1: _"
                } else {
                    "field0: _, field1: x"
                };
                let missing = if lazy { "create()" } else { "value" };
                Ok(format!(
                    "{{
    let item = match this {{
        .{one} {{ field0: x }} => x,
        .{other} {{ field0: _ }} => {missing},
        .{both} {{ {present} }} => x
    }}
    {write}<A, B, R>(mut this, item, visit)
}}"
                ))
            }
        }
    }
}
