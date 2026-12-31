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
    ForwardWrite,
    OwnedPrefix,
    Read,
    Strided {
        constructor: hir::HirId,
        projections: Vec<(hir::HirId, Vec<String>)>,
    },
    Slice,
    ProjectedSlice,
    ProjectedCursor {
        constructor: hir::HirId,
        lender: DefId,
    },
    ProjectedChunks {
        factory: DefId,
        lender: DefId,
    },
    ChunkHolder {
        constructor: hir::HirId,
        lender: DefId,
    },
    ProjectedElement,
    CheckedProjection,
    ProjectedWrite,
    UncheckedWrite,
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
    ElementRange,
    OptionalHolder,
    OptionalRecords {
        holders: Vec<hir::HirId>,
    },
    SharedElement,
}

impl<'tcx> FieldSlice<'tcx> {
    pub fn forwards_write(&self) -> bool {
        matches!(self.result, ViewResult::ForwardWrite)
    }

    pub fn owned_prefix(&self) -> bool {
        matches!(self.result, ViewResult::OwnedPrefix)
    }

    pub fn strided(&self) -> bool {
        matches!(self.result, ViewResult::Strided { .. })
    }

    pub fn strided_constructor(&self, site: hir::HirId) -> bool {
        matches!(self.result, ViewResult::Strided { constructor, .. } if constructor == site)
    }

    pub fn strided_projection(&self, site: hir::HirId) -> Option<&[String]> {
        let ViewResult::Strided { projections, .. } = &self.result else { return None };
        projections.iter().find(|(id, _)| *id == site).map(|(_, path)| path.as_slice())
    }

    pub fn projected(&self) -> bool {
        matches!(self.result, ViewResult::ProjectedSlice)
    }

    pub fn projected_element(&self) -> bool {
        matches!(self.result, ViewResult::ProjectedElement)
    }

    pub fn projected_cursor(&self) -> Option<(hir::HirId, DefId)> {
        match self.result {
            ViewResult::ProjectedCursor { constructor, lender }
            | ViewResult::ChunkHolder { constructor, lender } => Some((constructor, lender)),
            _ => None,
        }
    }

    pub fn projected_chunks(&self) -> Option<(DefId, DefId)> {
        match self.result {
            ViewResult::ProjectedChunks { factory, lender } => Some((factory, lender)),
            _ => None,
        }
    }

    pub fn projected_storage(&self) -> bool {
        self.projected() || self.projected_cursor().is_some() || self.projected_chunks().is_some()
    }

    pub fn chunk_holder(&self, site: hir::HirId) -> bool {
        matches!(self.result, ViewResult::ChunkHolder { .. }) && self.borrow == site
    }

    pub fn checked_projection(&self) -> bool {
        matches!(self.result, ViewResult::CheckedProjection)
    }

    pub fn projected_write(&self) -> bool {
        matches!(self.result, ViewResult::ProjectedWrite | ViewResult::UncheckedWrite)
    }
    pub fn unchecked_write(&self) -> bool {
        matches!(self.result, ViewResult::UncheckedWrite)
    }

    pub fn copied_element(&self) -> bool {
        matches!(self.result, ViewResult::SharedElement)
    }

    pub fn element_range(&self) -> bool {
        matches!(self.result, ViewResult::ElementRange)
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
        matches!(self.result, ViewResult::OptionalHolder | ViewResult::OptionalRecords { .. })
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
        matches!(&self.result, ViewResult::Fallible { holders } | ViewResult::Consumed { holders, .. }
            | ViewResult::OptionalRecords { holders } if holders.contains(&site))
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
        if self.element_range() {
            return Some(params.type_at(0));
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
        if self.strided() {
            return Ok(format!("Option<BaStridedSlices<{}>>", types.blood(self.element)?));
        }
        if self.element_range() {
            return Ok(format!("[{}]", types.blood(self.element)?));
        }
        if self.projected_chunks().is_some() && let ty::Adt(_, args) = *output.kind() {
            return Ok(format!("BaProjectedChunks<{}, {}>",
                types.blood(self.element)?, types.blood(args.type_at(1))?));
        }
        if self.projected_cursor().is_some() && let ty::Adt(def, args) = *output.kind() {
            return Ok(format!("BaProjected_{}<{}, {}>", types.name(def.did())?,
                types.blood(self.element)?, types.blood(args.type_at(1))?));
        }
        if self.checked_projection() && let ty::Adt(_, args) = *output.kind() {
            return Ok(format!("Option<BaElementProjection<{}, {}>>",
                types.blood(self.element)?, types.blood(args.type_at(0).peel_refs())?));
        }
        if self.projected_element() {
            return Ok(format!("BaElementProjection<{}, {}>",
                types.blood(self.element)?, types.blood(output.peel_refs())?));
        }
        if self.projected() {
            let ty::Slice(target) = *output.peel_refs().kind() else {
                return Err("projected slice result".into());
            };
            return Ok(format!("BaSliceProjection<{}, {}>", types.blood(self.element)?, types.blood(target)?));
        }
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
    let (holders, current) = nested_records(types, id, check, arg, crate::types::mutable_slice)?;
    let init = local_slice_source(tcx, check, block, current, true)?;
    Some((view, init, ViewResult::Fallible { holders }))
}

// Follow the single borrowed payload through directly constructed records.
// Every sibling must be owned and Copy. Its expression is lowered in place.
fn nested_records<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    check: &TypeckResults<'tcx>,
    arg: &'tcx hir::Expr<'tcx>,
    slice: fn(Ty<'tcx>) -> bool,
) -> Option<(Vec<hir::HirId>, &'tcx hir::Expr<'tcx>)> {
    let tcx = types.tcx;
    let owned = |ty| {
        !types.borrowed(ty)
            && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty)
    };
    let mut holders = Vec::new();
    let mut current = arg;
    while let hir::ExprKind::Struct(_, fields, hir::StructTailExpr::None) = current.kind {
        let ty::Adt(def, args) = *check.expr_ty(current).kind() else {
            return None;
        };
        if !def.is_struct()
            || !def.did().is_local()
            || def.has_dtor(tcx)
            || args.types().count() != args.len()
            || !slice(args.types().next()?)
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
    if holders.is_empty() || !slice(check.expr_ty(current)) {
        return None;
    }
    Some((holders, current))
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
    if !tcx.type_is_copy_modulo_regions(env, ty) {
        return None;
    }
    // The standard Option formatter only inspects the active payload.
    if tcx.is_lang_item(def.did(), crate::LangItem::Option) {
        return inert_debug(tcx, id, params.type_at(0));
    }
    if !params.is_empty() {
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
    prove_view(types, key, true)
        .or_else(|| prove_mutation(types, key))
        .or_else(|| projected_call(types, key))
        .or_else(|| element_range(types, key))
        .or_else(|| shared_read(types, key))
        .or_else(|| strided_slices(types, key))
        .or_else(|| projected_iteration(types, key))
        .or_else(|| owned_prefix_call(types, key))
        .or_else(|| forward_write(types, key))
        .or_else(|| borrowed_writer(types, key))
}

fn receiver_calls<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
    index: usize,
) -> Option<Vec<&'tcx hir::Expr<'tcx>>> {
    use hir::intravisit::{self, Visitor};
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params.get(index)?.pat.kind else {
        return None;
    };
    struct Calls<'a, 'tcx> {
        check: &'a TypeckResults<'tcx>,
        root: hir::HirId,
        sites: Vec<&'tcx hir::Expr<'tcx>>,
    }
    impl<'tcx> Visitor<'tcx> for Calls<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if let hir::ExprKind::MethodCall(_, receiver, _, _) = expr.kind
                && loan_path_local(self.check, receiver) == Some(self.root)
                && builtin_reborrow(self.check.expr_adjustments(receiver))
            {
                self.sites.push(expr);
            }
            intravisit::walk_expr(self, expr);
        }
    }
    let check = tcx.typeck_body(body.id());
    let mut calls = Calls { check, root, sites: Vec::new() };
    calls.visit_expr(body.value);
    Some(calls.sites)
}

// A method can pass an independent source while reborrowing its receiver's
// projected storage. Only substitute the proven lender's standard Vec. The
// usual body lowering remains responsible for the other calls and writes.
fn borrowed_writer<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    let tcx = types.tcx;
    if !key.is_original() || !key.id.is_local() || tcx.generics_of(key.id).count() != 3
        || tcx.trait_of_assoc(key.id).is_some()
    {
        return None;
    }
    let sig = normalized_signature(tcx, key).ok()?;
    let [dest, source, rest @ ..] = sig.inputs() else { return None };
    let ty::Ref(_, buffer, hir::Mutability::Mut) = *dest.kind() else { return None };
    let ty::Adt(def, params) = *buffer.kind() else { return None };
    if !def.did().is_local() || !def.is_struct() || def.has_dtor(tcx)
        || params.len() != 2 || params.types().count() != 2
        || !params.type_at(0).is_param(0) || !params.type_at(1).is_param(1)
        || !matches!(source.kind(), ty::Ref(_, t, hir::Mutability::Not) if t.is_param(2))
        || !rest.iter().all(|arg| arg.is_integral())
        || !result_parts(tcx, sig.output()).is_some_and(|(v, e)| v.is_unit() && !types.borrowed(e))
    {
        return None;
    }
    let sites = receiver_calls(tcx, key.id, 0)?;
    let check = tcx.typeck(key.id.expect_local());
    for expr in sites {
        let site = expr.hir_id;
        if !matches!(expr.kind, hir::ExprKind::MethodCall(_, _, [], _))
            || !matches!(check.expr_ty(expr).kind(), ty::Ref(_, t, hir::Mutability::Mut) if t.is_slice())
            || check.node_args(site) != params
        {
            continue;
        }
        let target = check.type_dependent_def_id(site)?;
        let Some(lender) = prove_view(types, Key::original(target), true) else { continue };
        if lender.returns_slice() && lender.element.has_aliases() {
            return bind_container(types, key, params, params.type_at(lender.container),
                lender.element, ViewResult::ForwardWrite, site, None);
        }
    }
    None
}

// Carry a writer's Vec substitution through a generic caller whose buffer
// stores an associated type of the source. The ordinary lowering still checks
// the body and propagates the writer's method witnesses.
fn forward_write<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    let tcx = types.tcx;
    if !key.is_original() || !key.id.is_local() || tcx.generics_of(key.id).count() != 2 {
        return None;
    }
    let sig = normalized_signature(tcx, key).ok()?;
    let [source, dest] = sig.inputs() else { return None };
    let ty::Ref(_, input, hir::Mutability::Not) = *source.kind() else { return None };
    let ty::Ref(_, buffer, hir::Mutability::Mut) = *dest.kind() else { return None };
    let ty::Adt(def, params) = *buffer.kind() else { return None };
    if !input.is_param(0) || !def.did().is_local() || params.len() != 2 || params.types().count() != 2
        || !params.type_at(1).is_param(1)
        || !matches!(params.type_at(0).kind(), ty::Alias(_, alias)
            if matches!(alias.kind, ty::AliasTyKind::Projection { .. })
            && alias.args.len() == 1 && alias.args.type_at(0) == input)
    {
        return None;
    }
    let sites = receiver_calls(tcx, key.id, 1)?;
    let check = tcx.typeck(key.id.expect_local());
    for expr in sites {
        let site = expr.hir_id;
        if check.node_args(site) != params {
            continue;
        }
        let target = check.type_dependent_def_id(site)?;
        let Some(writer) = projected_call(types, Key::original(target))
            .or_else(|| prove_mutation(types, Key::original(target)))
            .filter(|view| view.projected_write() && !view.unchecked_write()
                && view.container == 1 && view.element.has_aliases())
        else { continue };
        let env = ty::TypingEnv::post_analysis(tcx, key.id);
        let element = tcx.try_normalize_erasing_regions(env,
            ty::EarlyBinder::bind(tcx, writer.element).instantiate(tcx, params)).ok()?;
        let args = tcx.mk_args(&[input.into(), standard_vec(tcx, element)?.into()]);
        if element.has_non_region_param() && valid_substitution(tcx, key.id, args) {
            return Some(FieldSlice {
                args, container: 1, element, result: ViewResult::ForwardWrite,
                borrow: site, getter: None,
            });
        }
    }
    None
}

// A function consuming or constructing a record can lend a slice of its
// Vec to a single operation. Keep the element generic.
fn owned_prefix_call<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let body = tcx.hir_maybe_body_owned_by(key.id.as_local()?)?;
    let check = tcx.typeck_body(body.id());
    let E::Block(block, None) = body.value.kind else { return None };
    let (owner, stmt, storage_input) = match (body.params, block.stmts) {
        ([owner], [stmt]) => (owner.pat, stmt, None),
        ([width, height, storage], [binding, stmt]) => {
            let hir::StmtKind::Let(local) = binding.kind else { return None };
            let E::Match(head, _, hir::MatchSource::TryDesugar(_)) = local.init?.kind else {
                return None;
            };
            let E::Call(_, [value]) = head.kind else { return None };
            let E::Call(ctor, inputs) = value.kind else { return None };
            let ty::FnDef(id, _) = *check.expr_ty(ctor).kind() else { return None };
            if !id.is_local() || !check.pat_ty(width.pat).is_integral()
                || !check.pat_ty(height.pat).is_integral() || inputs.len() != body.params.len()
                || !inputs.iter().zip(body.params).all(|(arg, param)| {
                    matches!(param.pat.kind, PatKind::Binding(hir::BindingMode::NONE, key, _, None)
                        if loan_path_local(check, arg) == Some(key) && check.expr_adjustments(arg).is_empty())
                })
                || !check.expr_ty(value).ty_adt_def().is_some_and(|d| tcx.is_lang_item(d.did(), crate::LangItem::Option))
                || check.expr_ty(value) != check.expr_ty(block.expr?)
            {
                return None;
            }
            (local.pat, stmt, Some(check.pat_ty(storage.pat)))
        }
        _ => return None,
    };
    let PatKind::Binding(hir::BindingMode::MUT, root, _, None) = owner.kind else { return None };
    let ty::Adt(def, params) = *check.pat_ty(owner).kind() else { return None };
    if !def.is_struct() || !def.did().is_local() || def.has_dtor(tcx)
        || tcx.generics_of(key.id).count() != 2
    {
        return None;
    }
    let hir::StmtKind::Semi(call) = stmt.kind else { return None };
    let E::Call(callee, [slice]) = call.kind else { return None };
    let E::Path(_) = callee.kind else { return None };
    let ty::FnDef(operation, _) = *check.expr_ty(callee).kind() else { return None };
    tcx.trait_of_assoc(operation)?;
    let E::MethodCall(_, base, [], _) = slice.kind else { return None };
    if loan_path_local(check, base) != Some(root) || !builtin_reborrow(check.expr_adjustments(base))
        || !builtin_reborrow(check.expr_adjustments(slice))
        || !check.expr_ty(call).is_unit()
        || !crate::types::mutable_slice(check.expr_ty(slice))
        || check.node_args(slice.hir_id) != params
    {
        return None;
    }
    let method = check.type_dependent_def_id(slice.hir_id)?;
    if track_caller(tcx, method) { return None }
    let lender = prove_view(types, Key::original(method), true)?;
    let storage = params.type_at(lender.container);
    if !lender.returns_slice() || storage_input.unwrap_or(check.expr_ty(block.expr?)) != storage {
        return None;
    }
    let ty::Slice(element) = *check.expr_ty(slice).peel_refs().kind() else { return None };
    let element = tcx.try_normalize_erasing_regions(ty::TypingEnv::post_analysis(tcx, key.id),
        ty::Unnormalized::new_wip(element)).ok()?;
    bind_container(types, key, params, storage, element, ViewResult::OwnedPrefix, slice.hir_id, None)
}

fn projected_iteration<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let id = key.id.as_local()?;
    let body = tcx.hir_maybe_body_owned_by(id)?;
    let [owner, other] = body.params else { return None };
    let PatKind::Binding(_, root, _, None) = owner.pat.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let ty::Ref(_, rhs, hir::Mutability::Not) = *check.pat_ty(other.pat).kind() else {
        return None;
    };
    let ty::Adt(rhs_def, rhs_args) = *rhs.kind() else { return None };
    if !rhs_def.did().is_local() || !rhs_def.is_struct() || rhs_def.has_dtor(tcx) {
        return None;
    }
    let ty::Ref(_, receiver, hir::Mutability::Mut) = *check.pat_ty(owner.pat).kind()
        else { return None };
    let ty::Adt(_, params) = *receiver.kind() else { return None };
    let E::Block(block, None) = body.value.kind else { return None };
    for stmt in block.stmts {
        if let hir::StmtKind::Let(local) = stmt.kind
            && let Some(iter) = local.init
            && let E::MethodCall(_, project, [], _) = iter.kind
            && let E::MethodCall(_, base, [], _) = project.kind
            && loan_path_local(check, base) == Some(root)
            && builtin_reborrow(check.expr_adjustments(base))
            && check.type_dependent_def_id(iter.hir_id)
                .is_some_and(|def| inherent_slice_method(tcx, def, &["iter_mut"]))
            && check.node_args(project.hir_id) == params
        {
            let target = check.type_dependent_def_id(project.hir_id)?;
            let lender = prove_view(types, Key::original(target), true)?;
            if !lender.projected() { return None }
            let mut view = bind_container(types, key, params, params.type_at(lender.container),
                lender.element, ViewResult::Mutation, project.hir_id, None)?;
            // Bind only the second owner's independent Deref<Target=[T]>
            // parameter to Vec<T>. Concrete custom Deref remains observable.
            let env = ty::TypingEnv::post_analysis(tcx, key.id);
            let normalize = |t| tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(t)).ok();
            let channel = normalize(lender.element)?;
            let mut candidates = tcx.param_env(id).caller_bounds().filter_map(|clause| {
                let bound = clause.as_projection_clause()?.skip_binder();
                let storage = bound.projection_term.self_ty();
                let ty::Param(p) = *storage.kind() else { return None };
                (tcx.parent(bound.def_id()) == tcx.lang_items().deref_trait()?
                    && matches!(*bound.term.as_type()?.kind(), ty::Slice(item) if normalize(item) == Some(channel))
                    && rhs_args.types().any(|arg| arg == storage)
                    && !params.types().any(|arg| arg == storage)).then_some(p.index as usize)
            });
            let storage = candidates.next()?;
            if candidates.next().is_some() { return None }
            if key.is_original() {
                let mut args = view.args.to_vec();
                args[storage] = standard_vec(tcx, lender.element)?.into();
                view.args = tcx.mk_args(&args);
                if !valid_substitution(tcx, key.id, view.args) { return None }
            } else if types.vec_element(view.args.type_at(storage)) != Some(view.element) {
                return None;
            }
            return Some(view);
        }
    }
    None
}

// A range map may lend overlapping windows from a single immutable
// field. Bind that field to Vec and keep only pure getter projections.
// The closure's offset calculation is validated separately before emission.
fn strided_slices<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let id = key.id.as_local()?;
    let sig = tcx.fn_sig(key.id).instantiate_identity().skip_normalization().skip_binder();
    let [input] = sig.inputs() else { return None };
    let ty::Ref(_, owner, hir::Mutability::Not) = *input.kind() else { return None };
    let ty::Adt(def, params) = *owner.kind() else { return None };
    let ty::Adt(option, args) = *sig.output().kind() else { return None };
    if !def.is_struct() || !def.did().is_local() || def.has_dtor(tcx)
        || !tcx.is_lang_item(option.did(), crate::LangItem::Option)
        || crate::types::reveal_local_iterator(tcx, args.type_at(0)) == args.type_at(0)
    {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(id)?;
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else { return None };
    let tail = block.expr?;
    let E::Call(fun, [map]) = tail.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind() else { return None };
    if !matches!(tcx.def_kind(ctor), DefKind::Ctor(..))
        || !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
    {
        return None;
    }
    let E::MethodCall(_, _, [callback], _) = map.kind else { return None };
    let E::Closure(closure) = callback.kind else { return None };
    let E::Block(window, None) = tcx.hir_body(closure.body).value.kind else { return None };
    let base = range_source(tcx, check, window.expr?)?;
    let source = local_slice_source(tcx, check, block, base, false)?;
    let E::MethodCall(_, field, [], _) = source.kind else { return None };
    let ty::Ref(_, storage, hir::Mutability::Not) = *check.expr_ty(field).kind() else { return None };
    let ty::Ref(_, slice, hir::Mutability::Not) = *check.expr_ty(source).kind() else { return None };
    let ty::Slice(element) = *slice.kind() else { return None };
    let tr = tcx.trait_of_assoc(check.type_dependent_def_id(source.hir_id)?)?;
    if !tcx.is_diagnostic_item(sym::AsRef, tr)
        || check.node_args(source.hir_id).type_at(0) != storage
        || !check.expr_adjustments(source).is_empty()
    {
        return None;
    }
    let getter = getter_path(tcx, check, field, root)?;
    let mut projections = Vec::new();
    for stmt in block.stmts {
        if let hir::StmtKind::Let(local) = stmt.kind
            && let Some(init) = local.init
            && let E::Field(parent, _) = init.kind
            && matches!(check.expr_ty(parent).kind(), ty::Ref(_, _, hir::Mutability::Not))
            && let Some(path) = getter_path(tcx, check, parent, root)
        {
            projections.push((parent.hir_id, path));
        }
    }
    let result = ViewResult::Strided { constructor: tail.hir_id, projections };
    bind_container(types, key, params, storage, element, result, source.hir_id, Some(getter))
}

// A local shared slice loan from a container field can be used to
// compute a Copy value. Bind the actual Vec before lowering any use.
fn shared_read<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let id = key.id;
    if !id.is_local() || tcx.generics_of(id).count() != 2 {
        return None;
    }
    let sig = normalized_signature(tcx, Key::original(id)).ok()?;
    let [first, rest @ ..] = sig.inputs() else { return None };
    let ty::Ref(_, owner, hir::Mutability::Not) = *first.kind() else { return None };
    let ty::Adt(def, params) = *owner.kind() else { return None };
    if !def.is_struct() || !def.did().is_local() || def.has_dtor(tcx)
        || !rest.iter().all(|t| t.is_integral())
        || !matches!(sig.output().kind(), ty::Param(_))
        || !tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), sig.output())
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(id.expect_local());
    let PatKind::Binding(_, root, _, None) = body.params.first()?.pat.kind else { return None };
    let E::Block(block, _) = body.value.kind else { return None };
    let check = tcx.typeck_body(body.id());
    for stmt in block.stmts {
        if let hir::StmtKind::Let(local) = stmt.kind
            && let Some(init) = local.init
            && let E::MethodCall(_, field, [], _) = init.kind
            && matches!(field.kind, E::Field(..)) && field_of(check, field, root)
            && matches!(check.expr_adjustments(field), [adj] if matches!(adj.kind, Adjust::Borrow(_)))
            && check.type_dependent_def_id(init.hir_id).and_then(|id| tcx.trait_of_assoc(id))
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::AsRef, tr))
            && let ty::Ref(_, slice, hir::Mutability::Not) = *check.expr_ty(init).kind()
            && let ty::Slice(element) = *slice.kind()
            && types.sealed_scalar_type(element)
        {
            return bind_container(types, key, params, check.expr_ty(field), element,
                ViewResult::Read, init.hir_id, None);
        }
    }
    None
}

fn standard_vec<'tcx>(tcx: TyCtxt<'tcx>, element: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let vec_id = tcx.get_diagnostic_item(sym::Vec)?;
    let allocator = tcx.generics_of(vec_id).param_at(1, tcx);
    let global = tcx.type_of(allocator.def_id).instantiate_identity().skip_normalization();
    let args = tcx.mk_args(&[element.into(), global.into()]);
    Some(Ty::new_adt(tcx, tcx.adt_def(vec_id), args))
}

// Return a one-element view for a loan of an indexed field. A user-defined
// Index implementation need not lend its own element, so restrict storage to
// Vec and normalize its associated Output before lowering the body.
fn element_range<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    use hir::ExprKind as E;
    use hir::intravisit::Visitor;
    let tcx = types.tcx;
    let id = key.id;
    if key.args.is_some() || !id.is_local() || tcx.generics_of(id).count() != 1 {
        return None;
    }
    let sig = tcx.fn_sig(id).instantiate_identity().skip_normalization().skip_binder();
    let ty::Ref(region, owner, mode) = *sig.inputs().first()?.kind() else { return None };
    let ty::Adt(def, params) = *owner.kind() else { return None };
    if !def.is_struct()
        || !def.did().is_local()
        || def.has_dtor(tcx)
        || !matches!(*sig.output().kind(), ty::Ref(out, _, m) if out == region && m == mode)
        || region.is_static()
    {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else { return None };
    let tail = block.expr?;
    let E::AddrOf(hir::BorrowKind::Ref, borrow, place) = tail.kind else { return None };
    let E::Index(field, index, _) = place.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let storage = check.expr_ty(field);
    let mut exits = HasReturn { found: false };
    exits.visit_block(block);
    if exits.found
        || borrow != mode
        || !builtin_reborrow(check.expr_adjustments(tail))
        || !matches!(field.kind, E::Field(..))
        || !field_of(check, field, root)
        || !check.expr_ty(index).is_usize()
        || !check.expr_adjustments(index).is_empty()
        || !matches!(check.expr_adjustments(field), [adj] if matches!(adj.kind, Adjust::Borrow(_)))
    {
        return None;
    }
    let tr = tcx.trait_of_assoc(check.type_dependent_def_id(place.hir_id)?)?;
    if Some(tr) != tcx.lang_items().index_trait() && !tcx.is_lang_item(tr, crate::LangItem::IndexMut) {
        return None;
    }
    // Reuse the single type parameter as the element in the generic ABI.
    let view = bind_container(
        types, key, params, storage, storage, ViewResult::ElementRange, tail.hir_id, None,
    )?;
    let sig = normalized_signature(tcx, Key { args: Some(view.args), ..key }).ok()?;
    matches!(*sig.output().kind(), ty::Ref(_, element, _) if element == storage).then_some(view)
}

// Carry the Vec substitution through a forwarded mutable reference or a write.
// Resolve the receiver and the lender here. The effect machine checks each
// place and schedules evaluation of the RHS, projection and write in MIR order.
fn projected_call<'tcx>(types: &Types<'tcx>, key: Key<'tcx>) -> Option<FieldSlice<'tcx>> {
    use hir::intravisit::{self, Visitor};
    use hir::ExprKind as E;
    let tcx = types.tcx;
    if !key.id.is_local() || tcx.generics_of(key.id).count() != 2 {
        return None;
    }
    let sig = tcx.fn_sig(key.id).instantiate_identity().skip_normalization().skip_binder();
    let ty::Ref(region, _, hir::Mutability::Mut) = *sig.inputs().first()?.kind() else {
        return None;
    };
    let forward = matches!(*sig.output().kind(), ty::Ref(out, _, hir::Mutability::Mut)
        if out == region && !out.is_static());
    if !forward && (key.args.is_some() || !sig.output().is_unit()) {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(key.id.as_local()?)?;
    let PatKind::Binding(_, root, _, None) = body.params.first()?.pat.kind else {
        return None;
    };
    struct Write<'a, 'tcx> {
        check: &'a TypeckResults<'tcx>,
        root: hir::HirId,
        site: Option<hir::HirId>,
    }
    impl<'tcx> Visitor<'tcx> for Write<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if let E::Assign(place, _, _) = expr.kind
                && let E::Unary(hir::UnOp::Deref, value) = place.kind
                && let E::MethodCall(_, receiver, _, _) = value.kind
                && loan_path_local(self.check, receiver) == Some(self.root)
                && builtin_reborrow(self.check.expr_adjustments(receiver))
            {
                self.site = Some(value.hir_id);
            } else {
                intravisit::walk_expr(self, expr);
            }
        }
    }
    let check = tcx.typeck_body(body.id());
    let (site, result) = if forward {
        let tail = direct_tail(body.value)?;
        let E::MethodCall(_, receiver, _, _) = tail.kind else { return None };
        if loan_path_local(check, receiver) != Some(root)
            || !builtin_reborrow(check.expr_adjustments(receiver))
            || !builtin_reborrow(check.expr_adjustments(tail))
        {
            return None;
        }
        (tail.hir_id, ViewResult::ProjectedElement)
    } else {
        let mut write = Write { check, root, site: None };
        write.visit_expr(body.value);
        (write.site?, ViewResult::ProjectedWrite)
    };
    if check.node_args(site) != ty::GenericArgs::identity_for_item(tcx, key.id) {
        return None;
    }
    let target = check.type_dependent_def_id(site)?;
    let lender = prove_mutation(types, Key { id: target, ..key })?;
    if !lender.projected_element() || !valid_substitution(tcx, key.id, lender.args) {
        return None;
    }
    Some(FieldSlice { result, borrow: site, ..lender })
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
    if !id.is_local() || tcx.generics_of(id).count() != 2 {
        return None;
    }
    let sig = tcx.fn_sig(id).instantiate_identity().skip_normalization().skip_binder();
    let ty::Ref(region, owner, hir::Mutability::Mut) = *sig.inputs().first()?.kind() else {
        return None;
    };
    let ty::Adt(def, owner_args) = *owner.kind() else {
        return None;
    };
    let projection = matches!(*sig.output().kind(), ty::Ref(out, target, hir::Mutability::Mut)
        if out == region && !out.is_static() && matches!(target.kind(), ty::Param(_))
            && sig.inputs()[1..].iter().all(|t| t.is_integral())
            && tcx.trait_of_assoc(id).is_none());
    let unchecked = sig.safety().is_unsafe() && sig.output().is_unit();
    if !def.is_struct() || !def.did().is_local() || def.has_dtor(tcx)
        || (!projection && !unchecked && !(sig.output().is_bool() || sig.output().is_unit()))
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
        projection: bool,
        unchecked: bool,
        source: Option<(&'tcx hir::Expr<'tcx>, &'tcx hir::Expr<'tcx>)>,
    }
    impl<'tcx> Visitor<'tcx> for Mutation<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if self.source.is_some() {
                return;
            }
            let candidate = match expr.kind {
                // Only seed the substitution here. The effect machine must
                // subsequently prove every range, conversion and write.
                E::MethodCall(_, receiver, [index], _) if self.unchecked
                    && self.check.type_dependent_def_id(expr.hir_id)
                        .is_some_and(|id| inherent_slice_method(self.tcx, id, &["get_unchecked_mut"]))
                    && matches!(*self.check.expr_ty_adjusted(index).kind(), ty::Adt(def, args)
                        if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
                            && args.type_at(0) == self.tcx.types.usize) =>
                    Some((receiver, receiver)),
                _ if self.unchecked => None,
                // Seed a checked range write. MIR must still establish the
                // mutable place, bounds checks, conversion and writeback.
                E::Index(base, index, _) if !self.projection && self.check.expr_ty(expr).is_slice()
                    && matches!(*self.check.expr_ty_adjusted(index).kind(), ty::Adt(def, args)
                        if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
                            && args.type_at(0) == self.tcx.types.usize)
                    && let E::MethodCall(_, field, [], _) = base.kind
                    && self.check.type_dependent_def_id(base.hir_id)
                        .and_then(|id| self.tcx.trait_of_assoc(id))
                        .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::AsMut, tr)) =>
                    Some((field, base)),
                E::Index(base, _, _) if self.projection && self.check.expr_ty(expr).is_slice() =>
                    Some((base, base)),
                E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, field)
                    if self.check.expr_adjustments(field).is_empty()
                        && self.check.expr_ty_adjusted(expr).peel_refs().is_slice() =>
                    Some((field, expr)),
                E::MethodCall(_, receiver, _, _)
                    if self.check.type_dependent_def_id(expr.hir_id)
                        .is_some_and(|id| inherent_slice_method(self.tcx, id, &["copy_within"])) =>
                    Some((receiver, receiver)),
                _ => None,
            };
            if let Some((field, _)) = candidate
                && matches!(field.kind, E::Field(..))
                && field_of(self.check, field, self.root)
            {
                self.source = candidate;
            } else {
                intravisit::walk_expr(self, expr);
            }
        }
    }
    let check = tcx.typeck_body(body.id());
    let mut mutation = Mutation { tcx, check, root, projection, unchecked, source: None };
    mutation.visit_expr(body.value);
    let (field, receiver) = mutation.source?;
    if let E::MethodCall(..) = receiver.kind
        && sig.output().is_unit()
        && matches!(check.expr_adjustments(field), [adj] if matches!(adj.kind, Adjust::Borrow(_)))
        && let ty::Ref(_, slice, hir::Mutability::Mut) = *check.expr_ty(receiver).kind()
        && let ty::Slice(element) = *slice.kind()
    {
        return bind_container(types, key, owner_args, check.expr_ty(field), element,
            ViewResult::ProjectedWrite, receiver.hir_id, None);
    }
    if key.args.is_some() && !projection && !unchecked {
        return None;
    }
    let ty::Ref(_, slice, hir::Mutability::Mut) = *check.expr_ty_adjusted(receiver).kind() else {
        return None;
    };
    let ty::Slice(element) = *slice.kind() else { return None };
    // Explicit &mut field adds a builtin reborrow ahead of DerefMut.
    let adjustments = match check.expr_adjustments(receiver) {
        [base, rest @ ..] if field.hir_id != receiver.hir_id
            && matches!(base.kind, Adjust::Deref(DerefAdjustKind::Builtin)) => rest,
        all if field.hir_id == receiver.hir_id => all,
        _ => return None,
    };
    if !matches!(adjustments, [deref, borrow]
        if matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(ref op))
            if op.mutbl == hir::Mutability::Mut)
            && deref.target == slice && matches!(borrow.kind, Adjust::Borrow(_)))
    {
        return None;
    }
    let result = if unchecked {
        ViewResult::UncheckedWrite
    } else if projection {
        ViewResult::ProjectedElement
    } else {
        ViewResult::Mutation
    };
    bind_container(types, key, owner_args, check.expr_ty(field), element, result, receiver.hir_id, None)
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
        let mut view = consumed_holder(types, id, sig)?;
        if let Some(args) = key.args {
            if args.has_non_region_param() {
                return None;
            }
            let storage = args.type_at(view.container);
            let element = tcx.try_normalize_erasing_regions(
                ty::TypingEnv::fully_monomorphized(),
                ty::EarlyBinder::bind(tcx, view.element).instantiate(tcx, args),
            ).ok()?;
            if !crate::types::shared_slice(storage)
                || !crate::types::shared_slice(view.args.type_at(view.container))
                || !matches!(*storage.peel_refs().kind(), ty::Slice(item) if item == element)
            {
                return None;
            }
            view.args = args;
            view.element = element;
        }
        return Some(view);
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
    // Both iterator kinds retain the original lender. IterMut records carry
    // only scalar siblings. Exact chunks validate the use of the slice in
    // the constructor body before lowering its metadata.
    if allow_chain && mode == hir::Mutability::Mut && !region.is_static()
        && rest.is_empty()
        && let ty::Adt(def, fields) = *sig.output().kind()
        && def.is_struct() && def.did().is_local() && !def.has_dtor(tcx)
        && fields.len() == 2 && fields[0].as_region() == Some(region)
        && let Some(target) = fields[1].as_type()
        && matches!(target.kind(), ty::Param(_))
    {
        use hir::intravisit::Visitor;
        let mut exits = HasReturn { found: false };
        exits.visit_block(block);
        if exits.found {
            return None;
        }
        let (source, borrow, factory) = match tail.kind {
            E::Call(fun, inputs) if matches!(fun.kind, E::Path(_)) => {
                let ty::FnDef(factory, _) = *check.expr_ty(fun).kind() else { return None };
                let chunk = types.mutable_chunk_sources.get(&factory)?;
                if def.did() != chunk.wrapper {
                    return None;
                }
                (&inputs[chunk.input], tail.hir_id, Some(factory))
            }
            E::Struct(_, entries, hir::StructTailExpr::None) => {
                let mut candidates = entries.iter()
                    .map(|entry| entry.expr)
                    .filter(|expr| !check.expr_ty_adjusted(expr).is_integral());
                let cursor = candidates.next()?;
                let E::MethodCall(_, source, [], _) = cursor.kind else { return None };
                if candidates.next().is_some() || !check.expr_adjustments(cursor).is_empty() {
                    return None;
                }
                // A record may retain an entire chunk cursor. Only follow a
                // direct constructor, so recursive wrappers cannot prove a loan.
                if let ty::Adt(inner, args) = *check.expr_ty(cursor).kind()
                    && types.mutable_chunk_sources.values().any(|chunk| chunk.wrapper == inner.did())
                    && args.types().next() == Some(target)
                    && direct_receiver(cursor)
                {
                    let lender = check.type_dependent_def_id(cursor.hir_id)?;
                    let source_body = tcx.hir_body_owned_by(lender.as_local()?);
                    if !matches!(source_body.value.kind, E::Block(body, None)
                        if body.expr.is_some_and(|tail| matches!(tail.kind, E::Call(..)))) {
                        return None;
                    }
                    let view = prove_view(types, Key { id: lender, ..key }, true)?;
                    view.projected_chunks()?;
                    if !valid_substitution(tcx, id, view.args) {
                        return None;
                    }
                    return Some(FieldSlice {
                        borrow: cursor.hir_id,
                        result: ViewResult::ChunkHolder { constructor: tail.hir_id, lender },
                        ..view
                    });
                }
                let method = check.type_dependent_def_id(cursor.hir_id)?;
                let result = check.expr_ty(cursor);
                let sequential = types.mutable_slice_iter_element(result) == Some(target)
                    && inherent_slice_method(tcx, method, &["iter_mut"]);
                // Only the Rayon conversion on the slice itself preserves
                // the complete region. A custom owner may mutate or narrow it.
                let parallel = matches!(*result.kind(), ty::Adt(cursor, args)
                    if crate::types::parallel_slice_loan(tcx, cursor.did())
                        && args.types().next() == Some(target)
                        && method.krate == cursor.did().krate
                        && tcx.item_name(method).as_str() == "par_iter_mut"
                        && tcx.trait_of_assoc(method).is_some_and(|tr|
                            tcx.def_path_str(tr) == "rayon::iter::IntoParallelRefMutIterator")
                        && check.expr_ty_adjusted(source).peel_refs().is_slice());
                if !sequential && !parallel {
                    return None;
                }
                (source, cursor.hir_id, None)
            }
            _ => return None,
        };
        if !builtin_reborrow(check.expr_adjustments(source))
            || !matches!(check.expr_ty(source).kind(),
                ty::Ref(_, slice, hir::Mutability::Mut) if matches!(slice.kind(), ty::Slice(t) if *t == target))
            || !matches!(source.kind, E::MethodCall(_, base, [], _)
                if loan_path_local(check, base) == Some(binding)
                    && builtin_reborrow(check.expr_adjustments(base)))
            || check.node_args(source.hir_id) != ty::GenericArgs::identity_for_item(tcx, id)
        {
            return None;
        }
        let lender = check.type_dependent_def_id(source.hir_id)?;
        let view = prove_view(types, Key { id: lender, ..key }, true)?;
        if !view.projected() || !valid_substitution(tcx, id, view.args) {
            return None;
        }
        let result = match factory {
            Some(factory) => ViewResult::ProjectedChunks { factory, lender },
            None => ViewResult::ProjectedCursor { constructor: tail.hir_id, lender },
        };
        return Some(FieldSlice { borrow, result, ..view });
    }
    // An Option map over a checked range only borrows the field on success.
    // A function item has no captures or effects at construction. Its actual
    // projection is validated by the mutable address interpreter.
    if mode == hir::Mutability::Mut && !region.is_static()
        && let ty::Adt(option, args) = *sig.output().kind()
        && tcx.is_lang_item(option.did(), crate::LangItem::Option)
        && let ty::Ref(out, target, hir::Mutability::Mut) = *args.type_at(0).kind()
        && out == region && matches!(target.kind(), ty::Param(_))
        && let E::MethodCall(_, lookup, [callback], _) = tail.kind
        && let E::MethodCall(_, field, [range], _) = lookup.kind
        && matches!(callback.kind, E::Path(_))
        && matches!(check.expr_ty(callback).kind(), ty::FnDef(..))
        && check.expr_adjustments(callback).is_empty()
        && check.expr_adjustments(lookup).is_empty()
        && check.expr_adjustments(tail).is_empty()
        && let Some(map) = check.type_dependent_def_id(tail.hir_id)
        && tcx.trait_of_assoc(map).is_none() && map.krate == option.did().krate
        && tcx.item_name(map).as_str() == "map"
        && inherent_slice_method(tcx, check.type_dependent_def_id(lookup.hir_id)?, &["get_mut"])
        && let ty::Adt(def, indices) = *check.expr_ty(range).kind()
        && tcx.is_lang_item(def.did(), crate::LangItem::Range)
        && indices.type_at(0).is_usize()
        && field_of(check, field, binding)
        && let [deref, borrow] = check.expr_adjustments(field)
        && matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(ref op))
            if op.mutbl == hir::Mutability::Mut)
        && matches!(borrow.kind, Adjust::Borrow(_))
        && let ty::Slice(element) = *deref.target.kind()
        && valid_exits(tcx, check, block, false)
    {
        return bind_container(types, key, owner_args, check.expr_ty(field), element,
            ViewResult::CheckedProjection, tail.hir_id, None);
    }
    // Locate the lender for a conversion between distinct mutable slice
    // types. MIR checks the full control flow and the projection contract.
    if allow_chain && rest.is_empty() && mode == hir::Mutability::Mut
        && let ty::Ref(out_region, slice, hir::Mutability::Mut) = *sig.output().kind()
        && region == out_region
        && let ty::Slice(target) = *slice.kind()
        && let ty::Param(_) = target.kind()
        && let E::Call(fun, [source]) = tail.kind
        && let ty::FnDef(method, _) = *check.expr_ty(fun).kind()
        && tcx.trait_of_assoc(method).is_some()
    {
        let call = local_slice_source(tcx, check, block, source, false).unwrap_or(source);
        if !direct_receiver(call) {
            return None;
        }
        let id = check.type_dependent_def_id(call.hir_id)?;
        let lender = prove_view(types, Key { id, ..key }, false)?;
        if !lender.returns_slice() || (key.args.is_none() && !lender.element.has_aliases())
            || !valid_substitution(tcx, key.id, lender.args)
        {
            return None;
        }
        return Some(FieldSlice {
            borrow: call.hir_id,
            result: ViewResult::ProjectedSlice,
            ..lender
        });
    }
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
                && mode == hir::Mutability::Not
                && !region.is_static()
                && let ty::Adt(_, params) = *args.type_at(0).kind()
                && crate::types::shared_slice(params.types().next()?)
                && valid_exits(tcx, check, block, false)
                && let E::Call(fun, [arg]) = tail.kind
                && let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind()
                && matches!(tcx.def_kind(ctor), DefKind::Ctor(..))
                && tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome) =>
        {
            let (holders, source) = nested_records(types, id, check, arg, crate::types::shared_slice)?;
            (params.types().next()?, source, ViewResult::OptionalRecords { holders })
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
    if !owner_args.types().any(|ty| ty == storage)
        || (element_param == container && !matches!(result, ViewResult::ElementRange))
    {
        return None;
    }
    let mut args = key
        .args
        .unwrap_or_else(|| ty::GenericArgs::identity_for_item(tcx, id));
    if key.args.is_none() {
        let mut substituted = args.to_vec();
        substituted[index] = standard_vec(tcx, element)?.into();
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
