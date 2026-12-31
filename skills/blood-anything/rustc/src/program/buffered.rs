//! Cursors borrowing an owner's RefCell and a separate Cell<usize>. A live
//! owner has one host token, one index and one exclusive state slot. No
//! iterator handle owns the state. None records a conflicting RefCell loan.
//! The caller keeps the token unique for the full lifetime of every cursor,
//! and runs the normal field drop glue after the translated Drop::drop.
use super::*;
use crate::LangItem;
use hir::{BindingMode, ExprKind as E, HirId, Mutability, StmtKind as St};
use rustc_span::sym;

pub(crate) enum Plan<'tcx> {
    Create,
    Parent {
        increment: &'tcx Expr<'tcx>,
        poll: &'tcx Expr<'tcx>,
        key: Option<&'tcx Expr<'tcx>>,
        child: String,
        destructor: DefId,
    },
    Child {
        site: Site<'tcx>,
        take: bool,
    },
}

pub(crate) struct Site<'tcx> {
    id: DefId,
    args: ty::GenericArgsRef<'tcx>,
}

struct Proof<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    root: HirId,
    owner: Ty<'tcx>,
    payload: Ty<'tcx>,
    iter: Ty<'tcx>,
}

fn local(check: &TypeckResults<'_>, e: &Expr<'_>, id: HirId) -> bool {
    matches!(e.kind, E::Path(ref p) if check.qpath_res(p, e.hir_id) == Res::Local(id))
}

fn field<'tcx>(
    check: &TypeckResults<'tcx>,
    e: &'tcx Expr<'tcx>,
    i: usize,
) -> Option<&'tcx Expr<'tcx>> {
    let E::Field(base, _) = e.kind else {
        return None;
    };
    (check.field_index(e.hir_id).as_usize() == i).then_some(base)
}

fn simple_let<'tcx>(stmt: &'tcx hir::Stmt<'tcx>) -> Option<(HirId, &'tcx Expr<'tcx>)> {
    let St::Let(s) = stmt.kind else { return None };
    let PatKind::Binding(BindingMode::NONE, binding, _, None) = s.pat.kind else {
        return None;
    };
    s.els.is_none().then_some((binding, s.init?))
}

fn std_method(
    tcx: TyCtxt<'_>,
    check: &TypeckResults<'_>,
    call: &Expr<'_>,
    owner: DefId,
    name: &str,
) -> Option<()> {
    let method = check.type_dependent_def_id(call.hir_id)?;
    let imp = tcx.impl_of_assoc(method)?;
    (!owner.is_local()
        && !method.is_local()
        && tcx.trait_of_assoc(method).is_none()
        && tcx.item_name(method).as_str() == name
        && tcx
            .type_of(imp)
            .instantiate_identity()
            .skip_normalization()
            .ty_adt_def()?
            .did()
            == owner)
        .then_some(())
}

impl<'tcx> Proof<'_, 'tcx> {
    fn option_of_item(&self, ty: Ty<'tcx>) -> bool {
        let Some(item) = self.types.option_payload(ty) else {
            return false;
        };
        let ty::Alias(_, term) = *item.kind() else {
            return false;
        };
        let ty::AliasTyKind::Projection { def_id } = term.kind else {
            return false;
        };
        self.types.tcx.is_diagnostic_item(sym::IteratorItem, def_id)
            && term.args.type_at(0) == self.iter
    }

    fn parent_field(&self, e: &'tcx Expr<'tcx>, i: usize) -> Option<()> {
        let c = self.check;
        let parent = field(c, e, i)?;
        (local(c, field(c, parent, 0)?, self.root) && c.expr_ty(parent).peel_refs() == self.owner)
            .then_some(())
    }

    fn parent(&self, body: &'tcx hir::Body<'tcx>) -> Option<Plan<'tcx>> {
        let tcx = self.types.tcx;
        let c = self.check;
        let E::Block(b, None) = body.value.kind else {
            return None;
        };
        let [read, write, loan] = b.stmts else {
            return None;
        };
        let (index, get) = simple_let(read)?;
        let E::MethodCall(_, count, [], _) = get.kind else {
            return None;
        };
        self.parent_field(count, 1)?;
        let cell = c.expr_ty(count).ty_adt_def()?.did();
        std_method(tcx, c, get, cell, "get")?;
        let St::Semi(set) = write.kind else {
            return None;
        };
        let E::MethodCall(_, dest, [increment], _) = set.kind else {
            return None;
        };
        self.parent_field(dest, 1)?;
        std_method(tcx, c, set, cell, "set")?;
        let E::Binary(op, saved, one) = increment.kind else {
            return None;
        };
        if op.node != hir::BinOpKind::Add
            || !local(c, saved, index)
            || !c.expr_ty(increment).is_usize()
            || c.type_dependent_def_id(increment.hir_id).is_some()
            || !matches!(one.kind, E::Lit(l) if matches!(l.node, rustc_ast::LitKind::Int(n, _) if n.get() == 1))
        {
            return None;
        }
        let (inner, reborrow) = simple_let(loan)?;
        let E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, deref) = reborrow.kind else {
            return None;
        };
        let E::Unary(hir::UnOp::Deref, borrow) = deref.kind else {
            return None;
        };
        let E::MethodCall(_, handle, [], _) = borrow.kind else {
            return None;
        };
        self.parent_field(handle, 0)?;
        if self
            .types
            .cell_guard_payload(c, borrow, c.expr_ty(handle), "borrow_mut")?
            != self.payload
            || c.expr_ty(deref) != self.payload
        {
            return None;
        }
        let mapped = b.expr?;
        let E::MethodCall(_, poll, [closure], _) = mapped.kind else {
            return None;
        };
        let method = c.type_dependent_def_id(mapped.hir_id)?;
        if !self.types.is_option_method(method)
            || tcx.item_name(method).as_str() != "map"
            || !c.expr_adjustments(mapped).is_empty()
            || !c.expr_adjustments(poll).is_empty()
            || !self.option_of_item(c.expr_ty(poll))
        {
            return None;
        }
        let E::Closure(closure) = closure.kind else {
            return None;
        };
        let nested = tcx.hir_body(closure.body);
        let [param] = nested.params else { return None };
        let PatKind::Binding(BindingMode::NONE, value, _, None) = param.pat.kind else {
            return None;
        };
        let (key, result) = match nested.value.kind {
            E::Block(block, None) => {
                let [stmt] = block.stmts else { return None };
                let (binding, call) = simple_let(stmt)?;
                let E::Tup([returned, result]) = block.expr?.kind else {
                    return None;
                };
                if !local(c, returned, binding) {
                    return None;
                }
                (Some(call), result)
            }
            E::Struct(..) => (None, nested.value),
            _ => return None,
        };
        for call in std::iter::once(poll).chain(key) {
            let E::MethodCall(_, receiver, [arg], _) = call.kind else {
                return None;
            };
            if !local(c, receiver, inner)
                || !local(c, arg, index)
                || !c.expr_adjustments(call).is_empty()
            {
                return None;
            }
            self.site(call, self.payload)?;
        }
        let E::Struct(_, [parent, number, first], hir::StructTailExpr::None) = result.kind else {
            return None;
        };
        let child = c.expr_ty(result);
        self.child_shape(child)?;
        if !child
            .ty_adt_def()?
            .all_fields()
            .zip([parent, number, first])
            .all(|(f, field)| f.name == field.ident.name)
            || !local(c, field(c, parent.expr, 0)?, self.root)
            || !local(c, number.expr, index)
            || !c.expr_adjustments(result).is_empty()
            || !c.expr_adjustments(first.expr).is_empty()
        {
            return None;
        }
        let E::Call(some, [item]) = first.expr.kind else {
            return None;
        };
        let E::Path(ref p) = some.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = c.qpath_res(p, some.hir_id) else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(ctor), LangItem::OptionSome) || !local(c, item, value) {
            return None;
        }
        Some(Plan::Parent {
            increment,
            poll,
            key,
            child: String::new(),
            destructor: child.ty_adt_def()?.destructor(tcx)?.did,
        })
    }

    fn child_shape(&self, cursor: Ty<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        let ty::Adt(def, args) = *cursor.kind() else {
            return None;
        };
        if !def.did().is_local() || !def.is_struct() || def.repr().packed() || !def.has_dtor(tcx) {
            return None;
        }
        let [parent, index, first] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let ty::Ref(_, owner, Mutability::Not) = *parent.ty(tcx, args).skip_normalization().kind()
        else {
            return None;
        };
        let option = first.ty(tcx, args).skip_normalization();
        (owner == self.owner
            && index.ty(tcx, args).skip_normalization().is_usize()
            && self.option_of_item(option))
        .then_some(())
    }

    fn child(&self, body: &'tcx hir::Body<'tcx>, take: bool) -> Option<Plan<'tcx>> {
        let tcx = self.types.tcx;
        let c = self.check;
        let E::Block(b, None) = body.value.kind else {
            return None;
        };
        let [stmt] = b.stmts else { return None };
        let call = if take {
            let St::Expr(test) = stmt.kind else {
                return None;
            };
            let E::If(cond, success, None) = test.kind else {
                return None;
            };
            let E::Let(binding) = strip_trivial_hir(cond).kind else {
                return None;
            };
            let PatKind::Binding(BindingMode::NONE, value, _, Some(pattern)) = binding.pat.kind
            else {
                return None;
            };
            let PatKind::TupleStruct(ref path, [], dots) = pattern.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), ctor) = c.qpath_res(path, pattern.hir_id) else {
                return None;
            };
            let E::MethodCall(_, first, [], _) = binding.init.kind else {
                return None;
            };
            let option = c.expr_ty(first).ty_adt_def()?;
            std_method(tcx, c, binding.init, option.did(), "take")?;
            let E::Block(hit, None) = success.kind else {
                return None;
            };
            let [result] = hit.stmts else { return None };
            let St::Semi(ret) = result.kind else {
                return None;
            };
            let E::Ret(Some(returned)) = ret.kind else {
                return None;
            };
            if !tcx.is_lang_item(tcx.parent(ctor), LangItem::OptionSome)
                || dots.as_opt_usize() != Some(0)
                || !local(c, field(c, first, 2)?, self.root)
                || hit.expr.is_some()
                || !local(c, returned, value)
            {
                return None;
            }
            b.expr?
        } else {
            let St::Semi(call) = stmt.kind else {
                return None;
            };
            if b.expr.is_some() {
                return None;
            }
            call
        };
        let E::MethodCall(_, parent, [index], _) = call.kind else {
            return None;
        };
        if !local(c, field(c, parent, 0)?, self.root)
            || !local(c, field(c, index, 1)?, self.root)
            || c.expr_ty(parent).peel_refs() != self.owner
            || !c.expr_adjustments(call).is_empty()
        {
            return None;
        }
        let site = self.site(call, self.owner)?;
        let inner = tcx.hir_body_owned_by(site.id.as_local()?);
        self.types.rc_loan(inner)?.1.forwarded_guard?;
        Some(Plan::Child { site, take })
    }

    fn site(&self, call: &'tcx Expr<'tcx>, target: Ty<'tcx>) -> Option<Site<'tcx>> {
        let tcx = self.types.tcx;
        let id = self.check.type_dependent_def_id(call.hir_id)?;
        let args = self.check.node_args(call.hir_id);
        let ty::Adt(_, declared) = *target.kind() else {
            return None;
        };
        if !id.is_local()
            || tcx.trait_of_assoc(id).is_some()
            || track_caller(tcx, id)
            || args != declared
            || args.len() != tcx.generics_of(id).count()
        {
            return None;
        }
        let sig = tcx
            .fn_sig(id)
            .instantiate(tcx, args)
            .skip_normalization()
            .skip_binder();
        let [receiver, index] = sig.inputs() else {
            return None;
        };
        let access = if target == self.owner {
            Mutability::Not
        } else {
            Mutability::Mut
        };
        (matches!(*receiver.kind(), ty::Ref(_, value, mode) if value == target && mode == access)
            && index.is_usize()
            && !sig.safety().is_unsafe())
        .then_some(Site { id, args })
    }
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    f: &mut Function<'tcx>,
) -> Option<Plan<'tcx>> {
    let tcx = types.tcx;
    let [input] = sig.inputs() else { return None };
    let ty::Ref(_, receiver, mode) = *input.kind() else {
        return None;
    };
    let method = tcx.opt_associated_item(id)?.trait_item_def_id()?;
    let create = tcx.is_lang_item(method, LangItem::IntoIterIntoIter)
        || (tcx.is_diagnostic_item(sym::IntoIterator, tcx.trait_of_assoc(method)?)
            && tcx.item_name(method).as_str() == "into_iter");
    let next = tcx.is_lang_item(method, LangItem::IteratorNext);
    let cursor = if create { sig.output() } else { receiver };
    let ty::Adt(d, args) = *cursor.kind() else {
        return None;
    };
    if !d.did().is_local()
        || !d.is_struct()
        || d.repr().packed()
        || tcx.data_layout.pointer_size().bits() != 64
        || create != (mode == Mutability::Not)
        || track_caller(tcx, id)
        || (!create && !next && d.destructor(tcx)?.did != id)
        || args.consts().next().is_some()
        || args.len() != args.types().count() + 1
        || !args
            .types()
            .eq(ty::GenericArgs::identity_for_item(tcx, id).types())
    {
        return None;
    }
    let parent = d.all_fields().next()?.ty(tcx, args).skip_normalization();
    let ty::Ref(_, owner, Mutability::Not) = *parent.kind() else {
        return None;
    };
    let ty::Adt(storage, params) = *owner.kind() else {
        return None;
    };
    if !storage.did().is_local()
        || !storage.is_struct()
        || storage.repr().packed()
        || storage.has_dtor(tcx)
        || !params.types().eq(args.types())
        || params.len() != args.len() - 1
    {
        return None;
    }
    let [data, count] = storage.non_enum_variant().fields.raw.as_slice() else {
        return None;
    };
    let ty::Adt(cell, values) = *data.ty(tcx, params).skip_normalization().kind() else {
        return None;
    };
    let ty::Adt(index, meta) = *count.ty(tcx, params).skip_normalization().kind() else {
        return None;
    };
    if !tcx.is_diagnostic_item(sym::RefCell, cell.did())
        || !tcx.is_diagnostic_item(sym::Cell, index.did())
        || !meta.type_at(0).is_usize()
    {
        return None;
    }
    let payload = values.type_at(0);
    let ty::Adt(state, a) = *payload.kind() else {
        return None;
    };
    if !state.did().is_local()
        || !state.is_struct()
        || state.has_dtor(tcx)
        || types.is_partial_view(payload)
        || types.borrowed(payload)
        || a.len() != 3
        || a.types().count() != 3
        || !(params == a
            || (params.len() == 1
                && params[0] == a[1]
                && a.type_at(0).is_usize()
                && !a.type_at(2).has_non_region_param()))
    {
        return None;
    }
    let ty::Param(iter) = *a.type_at(1).kind() else {
        return None;
    };
    let item_def = tcx.get_diagnostic_item(sym::IteratorItem)?;
    if !tcx.param_env(id).caller_bounds().any(|c| {
        c.as_trait_clause().is_some_and(|b| {
            let b = b.skip_binder();
            b.def_id() == tcx.parent(item_def) && b.self_ty() == a.type_at(1)
        })
    }) {
        return None;
    }
    let [param] = body.params else { return None };
    let PatKind::Binding(BindingMode::NONE, root, _, None) = param.pat.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let proof = Proof {
        types,
        check,
        root,
        owner,
        payload,
        iter: a.type_at(1),
    };
    let mut plan = if create {
        let E::Struct(_, [field], hir::StructTailExpr::None) = direct_tail(body.value)?.kind else {
            return None;
        };
        if d.has_dtor(tcx)
            || receiver != owner
            || !local(check, field.expr, root)
            || !builtin_reborrow(check.expr_adjustments(field.expr))
        {
            return None;
        }
        Plan::Create
    } else if next && d.all_fields().count() == 1 && !d.has_dtor(tcx) {
        proof.parent(body)?
    } else {
        proof.child_shape(cursor)?;
        proof.child(body, next)?
    };
    let tr = tcx.parent(item_def);
    if !f.traits.contains(&(tr, iter.index)) {
        let formal = tcx.generics_of(id).param_at(iter.index as usize, tcx);
        let bound = f.emit_projected_trait(types, id, formal, tr);
        ensure_generic_bound(
            &mut f.generics,
            &type_param_name(iter.name, iter.index),
            bound.trim_start_matches(" + "),
        );
        types.projections.replace(f.projections.clone());
    }
    let name = projection_name(tcx, projection_owner_name(iter.name, iter.index), item_def);
    let state = types.signature_type(payload).ok()?;
    let region = format!("BaBufferedOwner<{state}>");
    let outer = format!("BaParentCursor<{state}>");
    ensure_generic_bound(&mut f.generics, &name, "std.Storable");
    if let Plan::Child { site, take: true } = &plan {
        // Use the lifted predicate of the verified forwarding method. The
        // impl's leading lifetime is erased, so remap its type indices.
        let inner = tcx.hir_body_owned_by(site.id.as_local()?);
        let step = tcx
            .typeck_body(inner.id())
            .type_dependent_def_id(direct_tail(inner.value)?.hir_id)?;
        projected_bound(types, f, step, a, &name)?;
    }
    if create {
        f.params.push(("this".into(), region));
        f.output = outer;
    } else if let Plan::Parent {
        poll, key, child, ..
    } = &mut plan
    {
        projected_bound(
            types,
            f,
            check.type_dependent_def_id(poll.hir_id)?,
            a,
            &name,
        )?;
        *child = format!("BaItemCursor<{state}, {name}>");
        f.params.push(("this".into(), outer));
        f.params.push(("owner".into(), region));
        f.effects.mutable.insert(1);
        f.output = if let Some(key) = key {
            let k = types.signature_type(check.expr_ty(key)).ok()?;
            format!("Option<({k}, {child})>")
        } else {
            format!("Option<{child}>")
        };
    } else {
        f.params
            .push(("this".into(), format!("BaItemCursor<{state}, {name}>")));
        f.params.push(("owner".into(), region));
        f.effects.mutable.insert(1);
        if next {
            f.effects.mutable.insert(0);
        }
        f.output = if next {
            format!("Option<{name}>")
        } else {
            "()".into()
        };
    }
    f.erased_borrows = true;
    let mut defs = types.witness_declarations.borrow_mut();
    for (name, text) in [
        (
            "BaBufferedOwner",
            "pub struct BaBufferedOwner<T> { token: u64, index: u64, state: Option<T> }",
        ),
        (
            "BaParentCursor",
            "pub struct BaParentCursor<T> { token: u64 }",
        ),
        (
            "BaItemCursor",
            "pub struct BaItemCursor<T, A> { token: u64, index: u64, first: Option<A> }",
        ),
    ] {
        defs.entry(name.into()).or_insert_with(|| text.into());
    }
    Some(plan)
}

fn projected_bound<'tcx>(
    types: &Types<'tcx>,
    f: &mut Function<'tcx>,
    target: DefId,
    args: ty::GenericArgsRef<'tcx>,
    item: &str,
) -> Option<()> {
    let tcx = types.tcx;
    let ty::Param(callback) = *args.type_at(2).kind() else {
        return Some(());
    };
    let ty::Param(key) = *args.type_at(0).kind() else {
        return None;
    };
    let mut projections = tcx
        .param_env(target)
        .caller_bounds()
        .filter_map(|c| c.as_projection_clause())
        .filter(|p| p.skip_binder().projection_term.self_ty().is_param(2));
    let p = projections.next()?.skip_binder();
    let tr = tcx.parent(p.def_id());
    let arg = p.projection_term.args.get(1)?.as_type()?.peel_refs();
    let ty::Alias(_, term) = *arg.kind() else {
        return None;
    };
    if projections.next().is_some()
        || !term.args.get(0)?.as_type()?.is_param(1)
        || !p.term.as_type()?.is_param(0)
        || associated_types(tcx, tr).as_slice() != [p.def_id()]
        || shared_item_argument(tcx, target, tr, p.projection_term.self_ty(), arg)? != p.def_id()
        || !types.encodes_trait_type_parameters(tr)
    {
        return None;
    }
    let key_name = type_param_name(key.name, key.index);
    ensure_generic_bound(&mut f.generics, &key_name, "std.Storable");
    let cb = type_param_name(callback.name, callback.index);
    ensure_generic_bound(
        &mut f.generics,
        &cb,
        &format!("{}<{item}, {key_name}>", trait_name(tcx, tr)),
    );
    if !f.traits.contains(&(tr, callback.index)) {
        f.traits.push((tr, callback.index));
    }
    Some(())
}

impl<'tcx> Plan<'tcx> {
    pub(crate) fn transfers_child(&self, program: &Program<'tcx>) -> bool {
        let Self::Parent { destructor, .. } = self else {
            return false;
        };
        program
            .functions
            .get(&Key::original(*destructor))
            .is_some_and(|d| {
                d.todo.is_none() && matches!(d.buffered, Some(Plan::Child { take: false, .. }))
            })
    }

    pub(super) fn render(
        &self,
        program: &Program<'tcx>,
        caller: Key<'tcx>,
        lower: &mut Lower<'_, 'tcx>,
    ) -> Code {
        let f = &program.functions[&caller];
        match self {
            Plan::Create => Ok(format!("{{ {} {{ token: this.token }} }}", f.output)),
            Plan::Parent {
                increment,
                poll,
                key,
                child,
                destructor,
            } => {
                let drop_key = Key::original(*destructor);
                if !self.transfers_child(program) {
                    return Err("unproved cursor destructor".into());
                }
                let advance = lower.cursor_increment(increment)?;
                let step = lower.cursor_operation(poll)?;
                let (lookup, value) = match key {
                    Some(call) => (
                        format!("let key = {}", lower.cursor_operation(call)?),
                        "(move key, move child)",
                    ),
                    None => (String::new(), "move child"),
                };
                // The host runs the destructor when the returned cursor dies.
                // Require a translated entry point even if next never drops it.
                lower.calls.push(Call {
                    target: drop_key,
                    handles_error: false,
                    origins: vec![None; 2],
                });
                Ok(format!("{{
    assert this.token == owner.token
    let index = owner.index
    owner.index = {advance}
    match move owner.state {{
        .Some(state) => {{
            let result: {} = match move {step} {{
                .Some(item) => {{
                    {lookup}
                    let child = {child} {{ token: this.token, index: index, first: .Some(move item) }}
                    .Some({value})
                }},
                .None => .None,
            }}
            owner.state = .Some(move state)
            result
        }},
        .None => {{ assert false }},
    }}
}}", f.output))
            }
            Plan::Child { site, take } => {
                let key = Key::original(site.id);
                let target = program
                    .functions
                    .get(&key)
                    .ok_or("missing cursor forwarder")?;
                let state = f.params[1]
                    .1
                    .strip_prefix("BaBufferedOwner<")
                    .and_then(|s| s.strip_suffix('>'))
                    .ok_or("cursor owner")?;
                if !target
                    .rc_loan
                    .as_ref()
                    .is_some_and(|r| r.forwarded_guard.is_some() && r.exclusive)
                    || !matches!(target.params.as_slice(), [(_, t), (_, i)] if t == &format!("Option<{state}>") && i == "u64")
                    || target.output != f.output
                    || !target.effects.needs.is_empty()
                    || !target.effects.fails.is_empty()
                {
                    return Err("unproved cursor forwarder".into());
                }
                let params = target
                    .generics
                    .iter()
                    .map(|g| g.split(':').next().unwrap())
                    .collect::<Vec<_>>();
                if !params
                    .iter()
                    .all(|n| f.generics.iter().any(|p| p.split(':').next() == Some(*n)))
                {
                    return Err("unmapped cursor parameter".into());
                }
                lower.calls.push(Call {
                    target: key,
                    handles_error: false,
                    origins: vec![None; 2],
                });
                lower.propagation_edges.borrow_mut().push((key, site.args));
                let fast = if *take {
                    "
    match move this.first {
        .Some(item) => { this.first = .None
                         return .Some(move item) },
        .None => { this.first = .None },
    }"
                } else {
                    ""
                };
                Ok(format!(
                    "{{
    assert this.token == owner.token{fast}
    {}<{}>(mut owner.state, this.index)
}}",
                    target.name,
                    params.join(", ")
                ))
            }
        }
    }
}
