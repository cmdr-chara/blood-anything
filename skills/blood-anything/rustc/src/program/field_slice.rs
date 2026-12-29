// A generic container need not lend its own storage: AsMut may run user code
// or select another place. In Blood a trait operation also loses write access
// to its result. Bind the container to Rust's standard Vec<E> implementation
// while keeping E generic, and lower the body with that same substitution.
use super::*;
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
use rustc_span::sym;

pub struct FieldSlice<'tcx> {
    pub args: ty::GenericArgsRef<'tcx>,
    pub container: usize,
    pub element: Ty<'tcx>,
    pub result: ViewResult,
    pub borrow: hir::HirId,
    pub getter: Option<Vec<String>>,
}

pub enum ViewResult {
    Mutation,
    Slice,
    Holder(hir::HirId),
    Fallible {
        holders: Vec<hir::HirId>,
    },
    Consumed {
        holders: Vec<hir::HirId>,
        payload: hir::HirId,
    },
    Expect {
        call: hir::HirId,
        expect: hir::HirId,
    },
    Forward {
        holder: hir::HirId,
        call: hir::HirId,
    },
    Indexed(hir::HirId),
    OptionalHolder,
    SharedElement,
}

impl<'tcx> FieldSlice<'tcx> {
    pub fn copied_element(&self) -> bool {
        matches!(self.result, ViewResult::SharedElement)
    }

    pub fn fallible(&self) -> bool {
        matches!(
            self.result,
            ViewResult::Fallible { .. } | ViewResult::Consumed { .. } | ViewResult::Forward { .. }
        )
    }

    pub fn consumed(&self) -> bool {
        matches!(self.result, ViewResult::Consumed { .. })
    }

    pub fn moved_payload(&self, site: hir::HirId) -> bool {
        matches!(self.result, ViewResult::Consumed { payload, .. } if payload == site)
    }

    pub fn forwards(&self, site: hir::HirId) -> bool {
        matches!(self.result, ViewResult::Forward { call, .. } | ViewResult::Expect { call, .. } if call == site)
    }

    pub fn expects(&self, site: hir::HirId) -> bool {
        matches!(self.result, ViewResult::Expect { expect, .. } if expect == site)
    }

    pub fn lender(&self, site: hir::HirId) -> bool {
        matches!(
            self.result,
            ViewResult::Expect { .. } | ViewResult::OptionalHolder
        ) && site == self.borrow
    }

    pub fn optional_holder(&self) -> bool {
        matches!(self.result, ViewResult::OptionalHolder)
    }

    pub fn returns_holder(&self) -> bool {
        matches!(
            self.result,
            ViewResult::Expect { .. } | ViewResult::Holder(_)
        )
    }

    pub fn returns_slice(&self) -> bool {
        matches!(self.result, ViewResult::Slice)
    }

    pub fn nested_holder(&self, site: hir::HirId) -> bool {
        matches!(&self.result, ViewResult::Fallible { holders } | ViewResult::Consumed { holders, .. } if holders.contains(&site))
            || matches!(self.result, ViewResult::Forward { holder, .. } if holder == site)
    }

    pub fn constructor(&self) -> Option<hir::HirId> {
        match self.result {
            ViewResult::Holder(site) => Some(site),
            _ => None,
        }
    }

    pub fn element(&self, types: &Types<'tcx>, args: ty::GenericArgsRef<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, params) = *args.get(self.container)?.as_type()?.kind() else {
            return None;
        };
        if !types.tcx.is_diagnostic_item(sym::Vec, def.did()) || !types.global_allocator(params) {
            return None;
        }
        let element = match self.element.kind() {
            ty::Param(param) => args.get(param.index as usize)?.as_type()?,
            // A concrete call to a generic view needs the projected
            // element for its own arguments before selecting an instance.
            _ if args == self.args => self.element,
            ty::Alias(..) if !args.has_non_region_param() => types
                .tcx
                .try_normalize_erasing_regions(
                    ty::TypingEnv::fully_monomorphized(),
                    ty::EarlyBinder::bind(types.tcx, self.element).instantiate(types.tcx, args),
                )
                .ok()?,
            _ => return None,
        };
        (params.type_at(0) == element).then_some(element)
    }

    pub fn output_type(&self, types: &Types<'tcx>, output: Ty<'tcx>) -> Code {
        if self.fallible()
            && let Some((value, error)) = result_parts(types.tcx, output)
        {
            return Ok(format!(
                "std.Result<{}, {}>",
                self.output_type(types, value)?,
                types.blood(error)?
            ));
        }
        if self.copied_element() {
            let element = self
                .element(types, self.args)
                .ok_or("unproven slice element")?;
            return Ok(format!("Option<{}>", types.blood(element)?));
        }
        if matches!(self.result, ViewResult::Slice | ViewResult::Indexed(_)) {
            return types.blood(output);
        }
        let ty::Adt(def, args) = *output.kind() else {
            return Err("expected slice holder".into());
        };
        if self.optional_holder() && types.tcx.is_lang_item(def.did(), crate::LangItem::Option) {
            return Ok(format!(
                "Option<{}>",
                self.output_type(types, args.type_at(0))?
            ));
        }
        let params = args
            .types()
            .map(|ty| types.blood(ty))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(format!("{}<{}>", types.name(def.did())?, params.join(", ")))
    }
}

// The match discriminant can compute the index and have effects. Keep it
// in ordinary match lowering. Only the successful arm lends an element.
fn lookup_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    tail: &'tcx hir::Expr<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::ExprKind as E;
    let lookup = if let E::Match(head, arms, hir::MatchSource::Normal) = tail.kind {
        let ty::Adt(option, args) = *check.expr_ty(head).kind() else {
            return None;
        };
        if !tcx.is_lang_item(option.did(), crate::LangItem::Option)
            || !args.type_at(0).is_usize()
            || arms.len() != 2
            || arms.iter().any(|arm| arm.guard.is_some())
        {
            return None;
        }
        let absent = arms
            .iter()
            .position(|arm| loan_option_none(tcx, check, arm.body))?;
        arms[1 - absent].body
    } else {
        tail
    };
    let E::MethodCall(_, source, [index], _) = lookup.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(lookup.hir_id)?;
    (inherent_slice_method(tcx, method, &["get_mut"]) && check.expr_ty(index).is_usize())
        .then_some(source)
}

// Option::and_then runs the lookup only on Some. Keep the ordinary
// callback lowering for both the index computation and the closure body.
fn shared_lookup<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    tail: &'tcx hir::Expr<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::ExprKind as E;
    let (lookup, parameter) = if let E::MethodCall(_, head, [callback], _) = tail.kind
        && let E::Closure(closure) = callback.kind
    {
        let method = check.type_dependent_def_id(tail.hir_id)?;
        let ty::Adt(def, args) = *check.expr_ty(head).kind() else {
            return None;
        };
        if !tcx.is_lang_item(def.did(), crate::LangItem::Option)
            || !args.type_at(0).is_usize()
            || tcx.trait_of_assoc(method).is_some()
            || tcx.crate_name(method.krate).as_str() != "core"
            || tcx.item_name(method).as_str() != "and_then"
        {
            return None;
        }
        let body = tcx.hir_body(closure.body);
        let [parameter] = body.params else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, id, _, None) = parameter.pat.kind else {
            return None;
        };
        (body.value, Some(id))
    } else {
        (tail, None)
    };
    let E::MethodCall(_, source, [index], _) = lookup.kind else {
        return None;
    };
    if parameter.is_some() && loan_path_local(check, index) != parameter {
        return None;
    }
    let method = check.type_dependent_def_id(lookup.hir_id)?;
    (inherent_slice_method(tcx, method, &["get"]) && check.expr_ty(index).is_usize())
        .then_some(source)
}

// All exits before the tail are empty or carry only an owned error.
fn valid_exits<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    block: &'tcx hir::Block<'tcx>,
    fallible: bool,
) -> bool {
    use hir::ExprKind as E;
    use hir::intravisit::Visitor;
    struct Exits<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        fallible: bool,
        other: bool,
    }
    impl<'tcx> Visitor<'tcx> for Exits<'_, 'tcx> {
        fn visit_expr(&mut self, e: &'tcx hir::Expr<'tcx>) {
            match e.kind {
                E::Ret(Some(value)) if self.fallible => {
                    if let E::Call(fun, [error]) = value.kind
                        && let ty::FnDef(ctor, _) = *self.check.expr_ty(fun).kind()
                        && matches!(self.tcx.def_kind(ctor), DefKind::Ctor(..))
                        && self
                            .tcx
                            .is_lang_item(self.tcx.parent(ctor), crate::LangItem::ResultErr)
                    {
                        self.visit_expr(error);
                    } else {
                        self.other = true;
                    }
                }
                E::Ret(Some(value)) => self.other |= !loan_option_none(self.tcx, self.check, value),
                E::Match(head, _, hir::MatchSource::TryDesugar(_)) => {
                    // The ordinary Option ? path returns only None.
                    let E::Call(_, [operand]) = head.kind else {
                        self.other = true;
                        return;
                    };
                    self.other |= !self.check.expr_ty(operand).ty_adt_def().is_some_and(|def| {
                        self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    });
                    self.visit_expr(operand);
                }
                _ => hir::intravisit::walk_expr(self, e),
            }
        }
    }
    let mut exits = Exits {
        tcx,
        check,
        fallible,
        other: false,
    };
    exits.visit_block(block);
    !exits.other
}

fn local_slice_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    block: &'tcx hir::Block<'tcx>,
    base: &'tcx hir::Expr<'tcx>,
    fallible: bool,
) -> Option<&'tcx hir::Expr<'tcx>> {
    let local = loan_path_local(check, base)?;
    if !valid_exits(tcx, check, block, fallible) {
        return None;
    }
    block.stmts.iter().find_map(|stmt| {
        let hir::StmtKind::Let(binding) = stmt.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = binding.pat.kind else {
            return None;
        };
        let init = binding.init?;
        (local == key
            && check.expr_ty(init) == check.expr_ty(base)
            && check.expr_ty(base).peel_refs().is_slice())
        .then_some(init)
    })
}

fn optional_slice_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    block: &'tcx hir::Block<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::ExprKind as E;
    let E::Call(fun, [arg]) = block.expr?.kind else {
        return None;
    };
    let E::Path(ref path) = fun.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, fun.hir_id) else {
        return None;
    };
    if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome) {
        return None;
    }
    let base = range_source(tcx, check, arg)?;
    local_slice_source(tcx, check, block, base, false)
}

fn range_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    arg: &'tcx hir::Expr<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    use hir::ExprKind as E;
    let E::AddrOf(hir::BorrowKind::Ref, _, place) = arg.kind else {
        return None;
    };
    let E::Index(base, range, _) = place.kind else {
        return None;
    };
    let def = check.expr_ty(range).ty_adt_def()?;
    if ![
        crate::LangItem::Range,
        crate::LangItem::RangeTo,
        crate::LangItem::RangeFrom,
    ]
    .iter()
    .any(|&item| tcx.is_lang_item(def.did(), item))
    {
        return None;
    }
    Some(base)
}

// Every segment must be a direct field, including nested wrappers.
// An overloaded dereference may run code or redirect to other storage.
pub(super) fn field_of<'tcx>(
    check: &TypeckResults<'tcx>,
    mut place: &'tcx hir::Expr<'tcx>,
    root: hir::HirId,
) -> bool {
    while let hir::ExprKind::Field(parent, _) = place.kind {
        if !check
            .expr_adjustments(parent)
            .iter()
            .all(|adj| matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
            || !check
                .expr_ty(parent)
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| def.is_struct() && def.did().is_local())
        {
            return false;
        }
        place = parent;
    }
    loan_path_local(check, place) == Some(root)
}

// The usual generic getter ABI snapshots a Copy field. A slice cannot
// borrow a temporary Vec. Inline only a pure, inherent reference projection
// on the same owner, with no user-defined adjustments anywhere on its path.
fn getter_path<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    receiver: &'tcx hir::Expr<'tcx>,
    binding: hir::HirId,
) -> Option<Vec<String>> {
    use hir::ExprKind as E;
    let E::MethodCall(_, base, [], _) = receiver.kind else {
        return None;
    };
    let target = check.type_dependent_def_id(receiver.hir_id)?;
    let imp = tcx.impl_of_assoc(target)?;
    if !target.is_local()
        || matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: true })
        || loan_path_local(check, base) != Some(binding)
        || !check
            .expr_adjustments(base)
            .iter()
            .chain(check.expr_adjustments(receiver))
            .all(|adj| {
                matches!(
                    adj.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(target.expect_local());
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = param.pat.kind else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let tail = block.expr?;
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = tail.kind else {
        return None;
    };
    let callee = tcx.typeck_body(body.id());
    if !block.stmts.is_empty()
        || !callee.expr_adjustments(tail).iter().all(|adj| {
            matches!(
                adj.kind,
                Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
            )
        })
        || !callee.expr_adjustments(place).is_empty()
        || !field_of(callee, place, root)
        || !matches!(
            callee.pat_ty(param.pat).kind(),
            ty::Ref(_, _, hir::Mutability::Not)
        )
    {
        return None;
    }
    loan_field_path(callee, place, root).filter(|path| !path.is_empty())
}

// Follow the unique loan through Ok(Outer { inner: Inner { ... } }).
// Every layer holds the same mutable slice parameter. Metadata and
// errors must be owned Copy values, independent of the loan.
fn success_payload<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    tail: &'tcx hir::Expr<'tcx>,
) -> Option<&'tcx hir::Expr<'tcx>> {
    let hir::ExprKind::Call(fun, [arg]) = tail.kind else {
        return None;
    };
    let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    (matches!(tcx.def_kind(ctor), DefKind::Ctor(..))
        && tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::ResultOk))
    .then_some(arg)
}

// A by-value validator may inspect a slice and move its holder into
// Ok, either directly or field by field. Specialize only the storage. Every other
// field must be owned Copy data and every earlier return an owned Err.
fn consumed_holder<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    sig: ty::FnSig<'tcx>,
) -> Option<FieldSlice<'tcx>> {
    use hir::{ExprKind as E, intravisit::Visitor};
    let tcx = types.tcx;
    let [input] = sig.inputs() else { return None };
    let ty::Adt(owner, params) = *input.kind() else {
        return None;
    };
    let [storage] = params.as_slice() else {
        return None;
    };
    let storage = storage.as_type()?;
    let ty::Param(param) = *storage.kind() else {
        return None;
    };
    let (value, error) = result_parts(tcx, sig.output())?;
    let ty::Adt(output, args) = *value.kind() else {
        return None;
    };
    let owned = |ty| {
        !types.borrowed(ty)
            && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty)
    };
    if !owned(error)
        || ![owner, output]
            .iter()
            .all(|def| def.is_struct() && def.did().is_local() && !def.has_dtor(tcx))
        || args.types().next()? != storage
        || !args.types().skip(1).all(owned)
    {
        return None;
    }
    let mut lender = None;
    for field in owner.all_fields() {
        let ty = field.ty(tcx, params).skip_normalization();
        if ty == storage {
            if lender.replace(field.name).is_some() {
                return None;
            }
        } else if !owned(ty) {
            return None;
        }
    }
    let body = tcx.hir_body_owned_by(id.expect_local());
    let check = tcx.typeck_body(body.id());
    let PatKind::Binding(hir::BindingMode(hir::ByRef::No, _), binding, _, None) =
        body.params[0].pat.kind
    else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    if !valid_exits(tcx, check, block, true) {
        return None;
    }
    let holder = success_payload(tcx, check, block.expr?)?;
    let E::Struct(_, fields, hir::StructTailExpr::None) = holder.kind else {
        return None;
    };
    let mut payload = None;
    let mut holders = vec![holder.hir_id];
    for field in fields {
        if check.expr_ty_adjusted(field.expr) == *input {
            if loan_path_local(check, field.expr) == Some(binding) {
                payload = Some(field.expr.hir_id);
                continue;
            }
            let E::Struct(_, parts, hir::StructTailExpr::None) = field.expr.kind else {
                return None;
            };
            holders.push(field.expr.hir_id);
            for part in parts {
                let E::Field(base, name) = part.expr.kind else {
                    return None;
                };
                if loan_path_local(check, base) != Some(binding)
                    || name.name != part.ident.name
                    || !check.expr_adjustments(part.expr).is_empty()
                {
                    return None;
                }
                if name.name == lender? {
                    payload = Some(part.expr.hir_id);
                }
            }
        } else if !owned(check.expr_ty_adjusted(field.expr)) {
            return None;
        }
    }
    struct Access<'a, 'tcx> {
        check: &'a TypeckResults<'tcx>,
        binding: hir::HirId,
        field: rustc_span::Symbol,
        payload: hir::HirId,
        invalid: bool,
        uses: Vec<&'tcx hir::Expr<'tcx>>,
    }
    impl<'tcx> Visitor<'tcx> for Access<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if expr.hir_id == self.payload {
                return;
            }
            if let E::MethodCall(_, receiver, [], _) = expr.kind
                && let E::Field(base, field) = receiver.kind
                && field.name == self.field
                && loan_path_local(self.check, base) == Some(self.binding)
            {
                self.uses.push(expr);
                return;
            }
            if let E::Field(base, field) = expr.kind
                && loan_path_local(self.check, base) == Some(self.binding)
            {
                self.invalid |= field.name == self.field;
                return;
            }
            self.invalid |= loan_path_local(self.check, expr) == Some(self.binding)
                || matches!(expr.kind, E::Closure(..));
            hir::intravisit::walk_expr(self, expr);
        }
    }
    let mut access = Access {
        check,
        binding,
        field: lender?,
        payload: payload?,
        invalid: false,
        uses: Vec::new(),
    };
    access.visit_block(block);
    let [borrow] = access.uses.as_slice() else {
        return None;
    };
    if access.invalid {
        return None;
    }
    let method = check.type_dependent_def_id(borrow.hir_id)?;
    let view = check.expr_ty(borrow);
    let ty::Slice(element) = *view.peel_refs().kind() else {
        return None;
    };
    let ty::Ref(_, slice, mode) = *view.kind() else {
        return None;
    };
    let conversion = if mode == hir::Mutability::Mut {
        // The validator only observes the slice before moving it. Any
        // other access would need an independent reborrow proof.
        let hir::Node::Expr(parent) = tcx.parent_hir_node(borrow.hir_id) else {
            return None;
        };
        if !matches!(parent.kind, E::MethodCall(_, recv, [], _) if recv.hir_id == borrow.hir_id)
            || !inherent_slice_method(tcx, check.type_dependent_def_id(parent.hir_id)?, &["len"])
        {
            return None;
        }
        sym::AsMut
    } else {
        sym::AsRef
    };
    if !tcx.is_diagnostic_item(conversion, tcx.trait_of_assoc(method)?)
        || check.node_args(borrow.hir_id).type_at(0) != storage
        || !matches!(element.kind(), ty::Alias(_, alias)
            if alias.args.len() == 1 && matches!(alias.args.type_at(0).kind(), ty::Param(p) if p.index != param.index))
    {
        return None;
    }
    let container = param.index as usize;
    let mut args = ty::GenericArgs::identity_for_item(tcx, id).to_vec();
    args[container] = Ty::new_ref(tcx, tcx.lifetimes.re_erased, slice, mode).into();
    let args = tcx.mk_args(&args);
    if !valid_substitution(tcx, id, args) {
        return None;
    }
    Some(FieldSlice {
        args,
        container,
        element,
        result: ViewResult::Consumed {
            holders,
            payload: payload?,
        },
        borrow: borrow.hir_id,
        getter: None,
    })
}

fn fallible_holder<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    check: &TypeckResults<'tcx>,
    block: &'tcx hir::Block<'tcx>,
    value: Ty<'tcx>,
    error: Ty<'tcx>,
) -> Option<(Ty<'tcx>, &'tcx hir::Expr<'tcx>, ViewResult)> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let owned = |ty| {
        !types.borrowed(ty)
            && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty)
    };
    let ty::Adt(_, args) = *value.kind() else {
        return None;
    };
    let view = args.types().next()?;
    if crate::types::shared_slice(view)
        && owned(error)
        && block.stmts.is_empty()
        && valid_exits(tcx, check, block, true)
        && let E::MethodCall(_, holder, [], _) = block.expr?.kind
        && check.expr_adjustments(holder).is_empty()
        && let E::Struct(_, fields, hir::StructTailExpr::None) = holder.kind
        && let ty::Adt(def, params) = *check.expr_ty(holder).kind()
        && def.is_struct()
        && def.did().is_local()
        && !def.has_dtor(tcx)
        && params.len() == 1
        && crate::types::shared_slice(params[0].as_type()?)
        && params.type_at(0).peel_refs()
            == tcx
                .try_normalize_erasing_regions(
                    ty::TypingEnv::post_analysis(tcx, id),
                    ty::Unnormalized::new_wip(view.peel_refs()),
                )
                .ok()?
    {
        let mut source = None;
        for field in fields {
            let ty = check.expr_ty_adjusted(field.expr);
            if ty == params.type_at(0) {
                if source.replace(field.expr).is_some() {
                    return None;
                }
            } else if !owned(ty) {
                return None;
            }
        }
        return Some((
            view,
            source?,
            ViewResult::Forward {
                holder: holder.hir_id,
                call: block.expr?.hir_id,
            },
        ));
    }
    if !crate::types::mutable_slice(view) || !owned(error) {
        return None;
    }
    let arg = success_payload(tcx, check, block.expr?)?;
    let mut holders = Vec::new();
    let mut current = arg;
    while let E::Struct(_, fields, hir::StructTailExpr::None) = current.kind {
        let ty::Adt(def, args) = *check.expr_ty(current).kind() else {
            return None;
        };
        if !def.is_struct()
            || !def.did().is_local()
            || def.has_dtor(tcx)
            || args.types().count() != args.len()
            || !crate::types::mutable_slice(args.types().next()?)
            || !args.types().skip(1).all(owned)
        {
            return None;
        }
        let mut payload = None;
        for field in fields {
            let ty = check.expr_ty_adjusted(field.expr);
            if types.borrowed(ty) {
                if payload.replace(field.expr).is_some() {
                    return None;
                }
            } else if !owned(ty) {
                return None;
            }
        }
        holders.push(current.hir_id);
        current = payload?;
    }
    if holders.is_empty() || !crate::types::mutable_slice(check.expr_ty(current)) {
        return None;
    }
    let init = local_slice_source(tcx, check, block, current, true)?;
    Some((view, init, ViewResult::Fallible { holders }))
}

// Recheck the bounds after replacing the container. A user-defined
// restriction on B, or a different Deref::Target, may exclude Vec<E>.
fn valid_substitution<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, args: ty::GenericArgsRef<'tcx>) -> bool {
    use rustc_infer::infer::TyCtxtInferExt;
    use rustc_infer::traits::Obligation;
    use rustc_middle::traits::ObligationCause;
    use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

    let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
    let env = tcx.param_env(id);
    env.caller_bounds().all(|clause| {
        if clause.as_trait_clause().is_none() && clause.as_projection_clause().is_none() {
            return false;
        }
        let bound = ty::EarlyBinder::bind(tcx, clause)
            .instantiate(tcx, args)
            .skip_normalization();
        let obligation = Obligation::new(tcx, ObligationCause::dummy(), env, bound.as_predicate());
        infcx.predicate_must_hold_modulo_regions(&obligation)
    })
}

// Result::expect invokes Debug on failure. An assertion can model the
// panic only if formatting the discarded error cannot run user code.
pub(crate) fn inert_debug<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, ty: Ty<'tcx>) -> Option<()> {
    if ty.is_primitive() {
        return Some(());
    }
    let ty::Adt(def, params) = *ty.kind() else {
        return None;
    };
    let env = ty::TypingEnv::post_analysis(tcx, id);
    if !params.is_empty() || !tcx.type_is_copy_modulo_regions(env, ty) {
        return None;
    }
    let tr = tcx.get_diagnostic_item(sym::Debug)?;
    let fmt = tcx
        .associated_items(tr)
        .in_definition_order()
        .find(|item| item.name().as_str() == "fmt")?;
    let instance =
        ty::Instance::try_resolve(tcx, env, fmt.def_id, tcx.mk_args(&[ty.into()])).ok()??;
    if !builtin_derived_impl(tcx, tcx.impl_of_assoc(instance.def_id())?, tr, sym::Debug) {
        return None;
    }
    for field in def.all_fields() {
        inert_debug(tcx, id, field.ty(tcx, params).skip_normalization())?;
    }
    Some(())
}

pub(super) fn prove<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    prove_view(types, key, true).or_else(|| prove_mutation(types, key))
}

// A standard slice mutation through an arbitrary DerefMut cannot assume
// that the receiver lends its own buffer. Restrict the generic body to the
// Vec substitution just as for a returned view. Concrete callers still
// resolve their own container and must prove their own adjustments.
fn prove_mutation<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    use hir::intravisit::{self, Visitor};
    use hir::ExprKind as E;

    let tcx = types.tcx;
    let id = key.id;
    if key.args.is_some() || !id.is_local() || tcx.generics_of(id).count() != 2 {
        return None;
    }
    let sig = tcx.fn_sig(id).instantiate_identity().skip_normalization().skip_binder();
    let ty::Ref(_, owner, hir::Mutability::Mut) = *sig.inputs().first()?.kind() else {
        return None;
    };
    let ty::Adt(def, owner_args) = *owner.kind() else {
        return None;
    };
    if !def.is_struct() || !def.did().is_local() || def.has_dtor(tcx)
        || !(sig.output().is_bool() || sig.output().is_unit())
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(id.expect_local());
    let PatKind::Binding(_, root, _, None) = body.params.first()?.pat.kind else {
        return None;
    };
    struct Mutation<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        root: hir::HirId,
        receiver: Option<&'tcx hir::Expr<'tcx>>,
    }
    impl<'tcx> Visitor<'tcx> for Mutation<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if let E::MethodCall(_, receiver, _, _) = expr.kind
                && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                && inherent_slice_method(self.tcx, method, &["copy_within"])
                && matches!(receiver.kind, E::Field(..))
                && field_of(self.check, receiver, self.root)
            {
                self.receiver = Some(receiver);
            } else if self.receiver.is_none() {
                intravisit::walk_expr(self, expr);
            }
        }
    }
    let check = tcx.typeck_body(body.id());
    let mut mutation = Mutation { tcx, check, root, receiver: None };
    mutation.visit_expr(body.value);
    let receiver = mutation.receiver?;
    let ty::Ref(_, slice, hir::Mutability::Mut) = *check.expr_ty_adjusted(receiver).kind() else {
        return None;
    };
    let ty::Slice(element) = *slice.kind() else { return None };
    if !matches!(check.expr_adjustments(receiver), [deref, borrow]
        if matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(ref op))
            if op.mutbl == hir::Mutability::Mut)
            && deref.target == slice && matches!(borrow.kind, Adjust::Borrow(_)))
    {
        return None;
    }
    bind_container(types, key, owner_args, check.expr_ty(receiver), element,
        ViewResult::Mutation, receiver.hir_id, None)
}

fn prove_view<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    allow_chain: bool,
) -> Option<FieldSlice<'tcx>> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let id = key.id;
    if !id.is_local() || tcx.generics_of(id).count() != 2 || tcx.trait_of_assoc(id).is_some() {
        return None;
    }
    let sig = tcx
        .fn_sig(id)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    let [input, rest @ ..] = sig.inputs() else {
        return None;
    };
    if !rest.iter().all(|ty| ty.is_integral()) {
        return None;
    }
    let ty::Ref(region, owner, mode) = *input.kind() else {
        return if key.args.is_none() {
            consumed_holder(types, id, sig)
        } else {
            None
        };
    };
    let ty::Adt(owner_def, owner_args) = *owner.kind() else {
        return None;
    };
    if !owner_def.is_struct() || !owner_def.did().is_local() || owner_def.has_dtor(tcx) {
        return None;
    }
    let body = tcx.hir_body_owned_by(id.expect_local());
    let PatKind::Binding(_, binding, _, None) = body.params.first()?.pat.kind else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let tail = block.expr?;
    let check = tcx.typeck_body(body.id());
    let direct_receiver = |call: &'tcx hir::Expr<'tcx>| {
        let E::MethodCall(_, base, [], _) = call.kind else {
            return false;
        };
        loan_path_local(check, base) == Some(binding)
            && check.expr_adjustments(base).iter().all(|adj| {
                matches!(
                    adj.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
            && check.expr_adjustments(call).is_empty()
            && check.node_args(call.hir_id) == ty::GenericArgs::identity_for_item(tcx, id)
    };
    // A direct call wrapped in Some transfers the same loan. Only descend
    // into a method declared to return a struct, never another Option.
    if allow_chain
        && rest.is_empty()
        && block.stmts.is_empty()
        && let ty::Adt(option, args) = *sig.output().kind()
        && tcx.is_lang_item(option.did(), crate::LangItem::Option)
        && let ty::Adt(_, params) = *args.type_at(0).kind()
        && let ty::Ref(out_region, _, out_mode) = *params.types().next()?.kind()
        && out_region == region
        && out_mode == mode
        && let E::Call(fun, [call]) = tail.kind
        && let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind()
        && matches!(tcx.def_kind(ctor), DefKind::Ctor(..))
        && tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
        && direct_receiver(call)
    {
        let target = check.type_dependent_def_id(call.hir_id)?;
        let output = tcx
            .fn_sig(target)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder()
            .output();
        if !output.ty_adt_def()?.is_struct() {
            return None;
        }
        let lender = prove_view(types, Key { id: target, ..key }, true)?;
        if !lender.returns_holder() || !valid_substitution(tcx, id, lender.args) {
            return None;
        }
        return Some(FieldSlice {
            borrow: call.hir_id,
            result: ViewResult::OptionalHolder,
            ..lender
        });
    }
    // A direct lender and a consuming validator compose if the first call
    // uses the same type arguments and the only possible origin is self.
    if allow_chain
        && block.stmts.is_empty()
        && let E::MethodCall(_, call, [message], _) = tail.kind
        && matches!(message.kind, E::Lit(_))
        && let Some((_, error)) = result_parts(tcx, check.expr_ty(call))
        && let E::MethodCall(_, holder, [], _) = call.kind
        && direct_receiver(holder)
        && check.expr_adjustments(call).is_empty()
        && check.expr_adjustments(tail).is_empty()
        && let ty::Adt(_, output) = *sig.output().kind()
        && let ty::Ref(out_region, _, out_mode) = *output.types().next()?.kind()
        && out_region == region
        && out_mode == mode
    {
        let expect = check.type_dependent_def_id(tail.hir_id)?;
        if tcx.trait_of_assoc(expect).is_some()
            || tcx.crate_name(expect.krate).as_str() != "core"
            || tcx.item_name(expect).as_str() != "expect"
        {
            return None;
        }
        inert_debug(tcx, id, error)?;
        let target = check.type_dependent_def_id(holder.hir_id)?;
        let lender = prove_view(types, Key { id: target, ..key }, false)?;
        if lender.constructor().is_none() || !valid_substitution(tcx, id, lender.args) {
            return None;
        }
        return Some(FieldSlice {
            borrow: holder.hir_id,
            result: ViewResult::Expect {
                call: call.hir_id,
                expect: tail.hir_id,
            },
            ..lender
        });
    }
    let range = range_source(tcx, check, tail);
    // Metadata can be computed before the borrow. Keep its evaluation
    // in the ordinary statements path, with no competing live lender.
    let metadata = |stmt: &hir::Stmt<'tcx>| {
        let hir::StmtKind::Let(local) = stmt.kind else {
            return false;
        };
        let Some(value) = local.init else {
            return false;
        };
        local.els.is_none()
            && ((range.is_some() && check.expr_ty(value).is_usize())
                || matches!(value.kind, E::MethodCall(_, base, [], _)
                    if loan_path_local(check, base) == Some(binding)))
            && types.cloneable_data(check.expr_ty(value))
            && tcx.type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(tcx, id),
                check.expr_ty(value),
            )
    };
    let (view, expr, result) = match *sig.output().kind() {
        _ if let Some((value, error)) = result_parts(tcx, sig.output()) => {
            fallible_holder(types, id, check, block, value, error)?
        }
        ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                && args.type_at(0).peel_refs().is_slice() =>
        {
            (
                args.type_at(0),
                optional_slice_source(tcx, check, block)?,
                ViewResult::Slice,
            )
        }
        ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                && matches!(args.type_at(0).kind(), ty::Ref(_, _, hir::Mutability::Mut)) =>
        {
            // Bounds checks and the index calculation stay in source order.
            // Only the final lookup can return a loan, including when the
            // element is an associated type of the other parameter.
            if !valid_exits(tcx, check, block, false) {
                return None;
            }
            let source = lookup_source(tcx, check, tail)?;
            (args.type_at(0), source, ViewResult::Indexed(binding))
        }
        ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                && let ty::Ref(_, element, hir::Mutability::Not) = *args.type_at(0).kind()
                && valid_exits(tcx, check, block, false) =>
        {
            // The signature binder was removed above. An element such as
            // dyn Trait + 'a can still mention a lifetime bound by it.
            let concrete = match *element.kind() {
                ty::Param(param) => key.args.map(|args| args.type_at(param.index as usize)),
                _ => Some(element),
            };
            if let Some(ty) = concrete
                && (ty.has_escaping_bound_vars()
                    || !tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty))
            {
                return None;
            }
            let source = shared_lookup(tcx, check, tail)?;
            (args.type_at(0), source, ViewResult::SharedElement)
        }
        _ if !block.stmts.iter().all(metadata) => return None,
        ty::Ref(..) => {
            use hir::intravisit::Visitor;
            let mut exits = HasReturn { found: false };
            exits.visit_block(block);
            if exits.found {
                return None;
            }
            (sig.output(), range.unwrap_or(tail), ViewResult::Slice)
        }
        ty::Adt(def, args)
            if def.is_struct() && def.did().is_local() && !def.has_dtor(tcx) && args.len() == 1 =>
        {
            let E::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else {
                return None;
            };
            let mut payload = None;
            for field in def.all_fields() {
                let value = fields.iter().find(|f| f.ident.name == field.name)?.expr;
                let ty = tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                if matches!(ty.kind(), ty::Param(_)) {
                    if payload.is_some() {
                        return None;
                    }
                    payload = Some(value);
                } else if !(matches!(value.kind, E::Field(base, _) if loan_path_local(check, base) == Some(binding))
                    || loan_path_local(check, value).is_some()
                    || loan_option_none(tcx, check, value))
                    || ty.has_non_region_param()
                    || !types.cloneable_data(ty)
                    || !tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty)
                {
                    return None;
                }
            }
            (
                args[0].as_type()?,
                payload?,
                ViewResult::Holder(tail.hir_id),
            )
        }
        _ => return None,
    };
    let ty::Ref(out_region, target, out_mode) = *view.kind() else {
        return None;
    };
    let target = tcx
        .try_normalize_erasing_regions(
            ty::TypingEnv::post_analysis(tcx, id),
            ty::Unnormalized::new_wip(target),
        )
        .ok()?;
    let (element, target) = match result {
        ViewResult::Indexed(_) | ViewResult::SharedElement => (target, Ty::new_slice(tcx, target)),
        _ if let ty::Slice(element) = *target.kind() => (element, target),
        _ => return None,
    };
    if out_region != region || mode != out_mode {
        return None;
    }
    let receiver = match expr.kind {
        E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, field)
            if mode == hir::Mutability::Mut
                && matches!(result, ViewResult::Slice)
                && check.expr_adjustments(field).is_empty()
                && matches!(field.kind, E::Field(..)) =>
        {
            field
        }
        E::MethodCall(_, receiver, [], _) => {
            let tr = tcx.trait_of_assoc(check.type_dependent_def_id(expr.hir_id)?)?;
            let expected = if mode == hir::Mutability::Mut {
                sym::AsMut
            } else {
                sym::AsRef
            };
            if !tcx.is_diagnostic_item(expected, tr) || check.expr_ty(expr).peel_refs() != target {
                return None;
            }
            receiver
        }
        // Keep the shared Deref witness ABI. Exclusive indexing needs a
        // concrete lender, with the built-in range on its slice target.
        E::Field(..)
            if range.is_some()
                && mode == hir::Mutability::Mut
                && check.expr_ty_adjusted(expr).peel_refs() == target =>
        {
            expr
        }
        _ => return None,
    };
    let storage = check.expr_ty(receiver);
    let (getter, storage) =
        if matches!(receiver.kind, E::Field(..)) && field_of(check, receiver, binding) {
            (None, storage)
        } else if mode == hir::Mutability::Not
            && let ty::Ref(_, inner, hir::Mutability::Not) = *storage.kind()
            && check.node_args(expr.hir_id).type_at(0) == inner
        {
            (Some(getter_path(tcx, check, receiver, binding)?), inner)
        } else {
            return None;
        };
    // Concrete shared holders already use the snapshot ABI.
    if key.args.is_some() && mode == hir::Mutability::Not
        && matches!(result, ViewResult::Holder(_)) && matches!(element.kind(), ty::Alias(..))
    {
        return None;
    }
    // Do not erase a deref chain. A Vec may borrow itself directly, or
    // dereference once to its own slice for the slice's AsRef/AsMut.
    let standard_receiver = match check.expr_adjustments(receiver) {
        // For &mut owner.field rustc adjusts the borrow, not the field:
        // unwrap the reference, apply DerefMut once, then reborrow the slice.
        [] if matches!(expr.kind, E::AddrOf(..)) => {
            matches!(check.expr_adjustments(expr), [first, deref, borrow]
                if matches!(first.kind, Adjust::Deref(DerefAdjustKind::Builtin))
                && first.target == storage
                && matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(ref op))
                    if op.mutbl == hir::Mutability::Mut)
                && deref.target == target
                && matches!(borrow.kind, Adjust::Borrow(_))
                && matches!(*borrow.target.kind(), ty::Ref(_, slice, hir::Mutability::Mut)
                    if slice == target))
        }
        [borrow] => matches!(borrow.kind, Adjust::Borrow(_)),
        [deref, borrow] => {
            matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                && deref.target == target
                && matches!(borrow.kind, Adjust::Borrow(_))
        }
        _ => false,
    };
    if !standard_receiver && getter.is_none() {
        return None;
    }
    bind_container(types, key, owner_args, storage, element, result, expr.hir_id, getter)
}

fn bind_container<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    owner_args: ty::GenericArgsRef<'tcx>,
    storage: Ty<'tcx>,
    element: Ty<'tcx>,
    result: ViewResult,
    borrow: hir::HirId,
    getter: Option<Vec<String>>,
) -> Option<FieldSlice<'tcx>> {
    let tcx = types.tcx;
    let id = key.id;
    let ty::Param(container) = *storage.kind() else { return None };
    let index = container.index as usize;
    let element_param = match element.kind() {
        ty::Param(param) => *param,
        ty::Alias(_, alias)
            if matches!(alias.kind, ty::AliasTyKind::Projection { .. })
                && alias.args.len() == 1
                && let ty::Param(p) = *alias.args.type_at(0).kind() => p,
        _ => return None,
    };
    if !owner_args.types().any(|ty| ty == storage) || element_param == container {
        return None;
    }
    let mut args = key
        .args
        .unwrap_or_else(|| ty::GenericArgs::identity_for_item(tcx, id));
    if key.args.is_none() {
        let vec_id = tcx.get_diagnostic_item(sym::Vec)?;
        let allocator = tcx.generics_of(vec_id).param_at(1, tcx);
        let global = tcx
            .type_of(allocator.def_id)
            .instantiate_identity()
            .skip_normalization();
        let vector_args = tcx.mk_args(&[element.into(), global.into()]);
        let mut substituted = args.to_vec();
        substituted[index] = Ty::new_adt(tcx, tcx.adt_def(vec_id), vector_args).into();
        args = tcx.mk_args(&substituted);
        if !valid_substitution(tcx, id, args) {
            return None;
        }
    }
    let element = if key.args.is_some() && element.has_aliases() {
        tcx.try_normalize_erasing_regions(
            ty::TypingEnv::post_analysis(tcx, id),
            ty::EarlyBinder::bind(tcx, element).instantiate(tcx, args),
        )
        .ok()?
    } else {
        element
    };
    let view = FieldSlice {
        args,
        container: index,
        element,
        result,
        borrow,
        getter,
    };
    view.element(types, args)?;
    Some(view)
}
