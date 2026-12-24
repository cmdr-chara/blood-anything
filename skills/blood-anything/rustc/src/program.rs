use crate::lower::{Lower, Operation};
use crate::types::{
    Code, Types, associated_types, ident, projection_copy, projection_name, result_parts,
    trait_name,
};
use hir::{PatKind, def::DefKind, def_id::DefId};
use rustc_middle::ty::{self, TyCtxt, TypeVisitableExt, TypeckResults};
use rustc_span::kw;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Default, Clone)]
pub struct Effects {
    pub mutable: BTreeSet<usize>,
    pub needs: BTreeSet<String>,
    pub fails: BTreeSet<String>,
}

// Keep the original definition and its concrete instances in one call
// graph. Only original definitions contribute to the coverage denominator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key<'tcx> {
    pub id: DefId,
    pub args: Option<ty::GenericArgsRef<'tcx>>,
}

impl Key<'_> {
    pub fn original(id: DefId) -> Self {
        Self { id, args: None }
    }
}

pub struct Call<'tcx> {
    pub target: Key<'tcx>,
    pub handles_error: bool,
    // Which argument refers to which parameter of the caller?
    pub origins: Vec<Option<usize>>,
}

#[derive(Default)]
pub struct Function<'tcx> {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub owned: BTreeSet<usize>,
    pub generics: Vec<String>,
    pub ordered: BTreeSet<u32>,
    // Borrowed key parameters of a String map are represented as text.
    pub text_queries: BTreeSet<u32>,
    // Traits whose associated types are passed as extra parameters.
    pub traits: Vec<(DefId, u32)>,
    pub projections: BTreeSet<String>,
    // Fn parameters become Blood function values.
    pub callables: HashMap<u32, String>,
    // Iterator parameters received as a slice of their items.
    pub streams: HashMap<u32, ty::Ty<'tcx>>,
    // std::io::Read parameters received as the bytes a bridge has read.
    pub readers: HashSet<u32>,
    pub operations: Vec<Operation>,
    pub output: String,
    pub snapshot_text: bool,
    pub snapshot_borrows: bool,
    pub error: Option<String>,
    pub effects: Effects,
    pub calls: Vec<Call<'tcx>>,
    pub todo: Option<String>,
    pub verifiable: bool,
    // A Display::fmt impl lowers to a function of the receiver alone that
    // returns the text written. The formatter parameter is append-only and
    // infallible, so the written text is a pure function of the input.
    pub display_fmt: bool,
    pub fmt_param: Option<usize>,
}

// Both the signature and the body need the same concrete Rust types, including
// references hidden behind associated types and the error type used by '?'.
pub fn normalized_signature<'tcx>(
    tcx: TyCtxt<'tcx>,
    key: Key<'tcx>,
) -> Result<ty::FnSig<'tcx>, String> {
    let id = key.id;
    let raw = match key.args {
        Some(args) => tcx.fn_sig(id).instantiate(tcx, args),
        None => tcx.fn_sig(id).instantiate_identity(),
    };
    let sig = raw.skip_normalization();
    let sig = if sig.has_aliases() {
        tcx.try_normalize_erasing_regions(ty::TypingEnv::post_analysis(tcx, id), raw)
            .map_err(|_| "unresolved associated type")?
    } else {
        sig
    };
    Ok(tcx.instantiate_bound_regions_with_erased(sig))
}

// Describe a parameter bounded only by Fn with scalar inputs and a Copy result.
fn callable<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    param: &ty::GenericParamDef,
) -> Result<Option<String>, String> {
    let tcx = types.tcx;
    let is_param = |t: ty::Ty<'tcx>| matches!(t.kind(), ty::Param(p) if p.index == param.index);
    let mut inputs = None;
    let mut output = None;
    for clause in tcx.param_env(id).caller_bounds() {
        if let Some(bound) = clause.as_trait_clause()
            && let bound = bound.skip_binder()
            && is_param(bound.self_ty())
            && tcx.fn_trait_kind_from_def_id(bound.def_id()) == Some(ty::ClosureKind::Fn)
        {
            inputs = Some(bound.trait_ref.args.type_at(1));
        }
        if let Some(bound) = clause.as_projection_clause()
            && let bound = bound.skip_binder()
            && is_param(bound.projection_term.self_ty())
            && tcx.is_lang_item(tcx.parent(bound.def_id()), crate::LangItem::FnOnce)
        {
            output = bound.term.as_type();
        }
    }
    let (Some(inputs), Some(output)) = (inputs, output) else {
        return Ok(None);
    };
    let ty::Tuple(inputs) = inputs.kind() else {
        return Ok(None);
    };
    if inputs
        .iter()
        .any(|ty| !ty.is_primitive() || crate::types::wide_int(ty))
        || !types.is_copy(output)
        || output.has_non_region_param()
        || types.borrowed(output)
    {
        return Err("unsupported function parameter".into());
    }
    let inputs = inputs
        .iter()
        .map(|ty| types.blood(ty))
        .collect::<Result<Vec<_>, _>>()?
        .join(", ");
    Ok(Some(format!("({inputs}) -> {}", types.blood(output)?)))
}

// An iterator parameter with a known item type is only consumed by the callee,
// so the items can arrive as a slice.
fn stream<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    param: &ty::GenericParamDef,
) -> Option<ty::Ty<'tcx>> {
    let tcx = types.tcx;
    let is_param = |t: ty::Ty<'tcx>| matches!(t.kind(), ty::Param(p) if p.index == param.index);
    let mut item = None;
    for clause in tcx.param_env(id).caller_bounds() {
        if let Some(bound) = clause.as_trait_clause()
            && let bound = bound.skip_binder()
            && is_param(bound.self_ty())
            && !tcx.is_lang_item(bound.def_id(), crate::LangItem::Iterator)
            && !tcx.is_lang_item(bound.def_id(), crate::LangItem::Sized)
            && !tcx.is_lang_item(bound.def_id(), crate::LangItem::MetaSized)
            && !(tcx.crate_name(bound.def_id().krate).as_str() == "core"
                && tcx.item_name(bound.def_id()).as_str() == "ExactSizeIterator")
        {
            return None;
        }
        if let Some(bound) = clause.as_projection_clause()
            && let bound = bound.skip_binder()
            && is_param(bound.projection_term.self_ty())
            && tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, bound.def_id())
        {
            item = bound.term.as_type();
        }
    }
    let item = item?;
    let value = match item.kind() {
        ty::Ref(_, inner, hir::Mutability::Not) => *inner,
        _ => item,
    };
    (!value.has_non_region_param()
        && !crate::types::wide_int(value)
        && !value.is_ref()
        && types.is_copy(value)
        && !types.borrowed(value))
    .then_some(value)
}

pub fn is_io_read(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && matches!(
            tcx.def_path_str(id).as_str(),
            "std::io::Read" | "core::io::Read"
        )
}

fn reader(tcx: TyCtxt<'_>, id: DefId, param: &ty::GenericParamDef) -> bool {
    let bounds: Vec<_> = tcx
        .param_env(id)
        .caller_bounds()
        .filter_map(|clause| clause.as_trait_clause())
        .map(|bound| bound.skip_binder())
        .filter(|bound| matches!(bound.self_ty().kind(), ty::Param(p) if p.index == param.index))
        .map(|bound| bound.def_id())
        .filter(|&bound| {
            !tcx.is_lang_item(bound, crate::LangItem::Sized)
                && !tcx.is_lang_item(bound, crate::LangItem::MetaSized)
        })
        .collect();
    matches!(bounds[..], [bound] if is_io_read(tcx, bound))
}

// A shared slice already carries its lender in Blood. Forwarding that same
// slice (or lifting it into Option) does not create a new borrow, unlike
// copying a temporary array into a slice return.
fn forwarded_slice_payload<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    output: ty::Ty<'tcx>,
) -> Option<(ty::Ty<'tcx>, bool)> {
    let shared_slice = |ty: ty::Ty<'tcx>| matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if matches!(inner.kind(), ty::Slice(element) if types.cloneable_data(*element)));
    if shared_slice(output) {
        return Some((output, false));
    }
    let ty::Adt(def, args) = output.kind() else {
        return None;
    };
    if tcx.is_lang_item(def.did(), crate::LangItem::Option)
        && args.len() == 1
        && shared_slice(args.type_at(0))
    {
        return Some((args.type_at(0), true));
    }
    None
}

fn forwarded_output_expr<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    inputs: &HashSet<hir::HirId>,
    optional: bool,
    expr: &hir::Expr<'tcx>,
) -> bool {
    use hir::ExprKind as E;
    let mut expr = expr;
    loop {
        match expr.kind {
            E::DropTemps(inner) | E::Use(inner, _) => expr = inner,
            _ => break,
        }
    }
    match expr.kind {
        E::Block(block, None) => block
            .expr
            .is_some_and(|tail| forwarded_output_expr(tcx, check, inputs, optional, tail)),
        E::If(_, yes, Some(no)) => {
            forwarded_output_expr(tcx, check, inputs, optional, yes)
                && forwarded_output_expr(tcx, check, inputs, optional, no)
        }
        E::Match(_, arms, ..) => arms
            .iter()
            .all(|arm| forwarded_output_expr(tcx, check, inputs, optional, arm.body)),
        E::Path(ref path) if optional => {
            matches!(
                check.qpath_res(path, expr.hir_id),
                hir::def::Res::Def(DefKind::Ctor(..), ctor)
                    if tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionNone)
            )
        }
        E::Call(fun, [arg]) if optional => {
            let some = matches!(fun.kind,
            E::Path(ref path)
                if matches!(
                    check.qpath_res(path, fun.hir_id),
                    hir::def::Res::Def(DefKind::Ctor(..), ctor)
                        if tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
                ));
            some && forwarded_slice_input(check, inputs, arg)
        }
        _ => !optional && forwarded_slice_input(check, inputs, expr),
    }
}

fn forwarded_slice_input<'tcx>(
    check: &TypeckResults<'tcx>,
    inputs: &HashSet<hir::HirId>,
    expr: &hir::Expr<'tcx>,
) -> bool {
    use hir::ExprKind as E;
    let mut expr = expr;
    loop {
        match expr.kind {
            E::DropTemps(inner) | E::Use(inner, _) => expr = inner,
            _ => break,
        }
    }
    if !matches!(
        check.expr_ty(expr).kind(),
        ty::Ref(_, inner, hir::Mutability::Not) if matches!(inner.kind(), ty::Slice(_))
    ) {
        return false;
    }
    matches!(expr.kind,
        E::Path(ref path)
            if matches!(check.qpath_res(path, expr.hir_id), hir::def::Res::Local(id) if inputs.contains(&id)))
}

struct HasReturn {
    found: bool,
}

impl<'tcx> hir::intravisit::Visitor<'tcx> for HasReturn {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        if matches!(expr.kind, hir::ExprKind::Ret(_)) {
            self.found = true;
        }
        hir::intravisit::walk_expr(self, expr);
    }
}

fn forwards_input_slice<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    body: &hir::Body<'tcx>,
    output: ty::Ty<'tcx>,
) -> bool {
    let Some((_, optional)) = forwarded_slice_payload(tcx, types, output) else {
        return false;
    };
    let mut inputs = HashSet::new();
    for param in body.params {
        if let PatKind::Binding(_, key, _, None) = param.pat.kind {
            inputs.insert(key);
        }
        inputs.insert(param.pat.hir_id);
    }
    let mut scan = HasReturn { found: false };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    if scan.found {
        return false;
    }
    let check = tcx.typeck(body.id().hir_id.owner.def_id);
    forwarded_output_expr(tcx, check, &inputs, optional, body.value)
}

impl<'tcx> Function<'tcx> {
    fn signature(
        &mut self,
        types: &Types<'tcx>,
        key: Key<'tcx>,
        errors: &mut BTreeMap<String, String>,
    ) -> Result<(), String> {
        let tcx = types.tcx;
        let id = key.id;
        let sig = normalized_signature(tcx, key)?;
        if sig.safety().is_unsafe() || sig.c_variadic() {
            return Err("unsafe or variadic function".into());
        }
        types.projections.borrow_mut().clear();
        let body = tcx.hir_body_owned_by(id.expect_local());
        let generics = tcx.generics_of(id);
        for clause in tcx.param_env(id).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else {
                continue;
            };
            let tr = bound.skip_binder();
            let string_key = tr
                .self_ty()
                .ty_adt_def()
                .is_some_and(|d| tcx.is_lang_item(d.did(), crate::LangItem::String));
            if string_key && tcx.is_diagnostic_item(rustc_span::sym::Borrow, tr.def_id()) {
                for ty in tr.trait_ref.args.types() {
                    if let ty::Param(param) = ty.kind() {
                        self.text_queries.insert(param.index);
                    }
                }
            }
        }
        // A type that also appears inside Self or another argument still needs
        // its own name, so only whole parameters can be replaced.
        let whole = |index: u32| {
            let is = |ty: ty::Ty<'tcx>| matches!(ty.kind(), ty::Param(p) if p.index == index);
            let within = |ty: ty::Ty<'tcx>| ty.walk().filter_map(|arg| arg.as_type()).any(is);
            sig.inputs().iter().any(|&ty| is(ty))
                && sig.inputs().iter().all(|&ty| is(ty) || !within(ty))
                && !within(sig.output())
        };
        for i in 0..generics.count() {
            let param = generics.param_at(i, tcx);
            match param.kind {
                ty::GenericParamDefKind::Type { .. } if key.args.is_some() => (),
                ty::GenericParamDefKind::Type { .. }
                    if let Some(callable) = callable(types, id, param)? =>
                {
                    self.callables.insert(param.index, callable);
                }
                ty::GenericParamDefKind::Type { .. }
                    if whole(param.index) && reader(tcx, id, param) =>
                {
                    self.readers.insert(param.index);
                }
                ty::GenericParamDefKind::Type { .. }
                    if whole(param.index)
                        && let Some(item) = stream(types, id, param) =>
                {
                    self.streams.insert(param.index, item);
                }
                ty::GenericParamDefKind::Type { .. }
                    if self.text_queries.contains(&param.index) => {}
                ty::GenericParamDefKind::Type { .. } => {
                    // Blood requires separate bounds for ordering and equality.
                    let ordered = tcx.param_env(id).caller_bounds().any(|clause| {
                        let Some(bound) = clause.as_trait_clause() else {
                            return false;
                        };
                        let tr = bound.skip_binder();
                        matches!(tr.self_ty().kind(), ty::Param(p) if p.index == param.index)
                            && tcx.is_diagnostic_item(rustc_span::sym::Ord, tr.def_id())
                    });
                    let bounds = if ordered {
                        self.ordered.insert(param.index);
                        "Copy + Ord + Eq"
                    } else {
                        "Copy"
                    };
                    let mut traits = self.projected_traits(tcx, id, param, sig);
                    if param.name == kw::SelfUpper
                        && matches!(tcx.def_kind(tcx.parent(id)), DefKind::Trait)
                    {
                        let owner = tcx.parent(id);
                        if !self.traits.contains(&(owner, param.index)) {
                            let names: Vec<_> = associated_types(tcx, owner)
                                .into_iter()
                                .map(|item| projection_name(tcx, param.name, item))
                                .collect();
                            let declarations: Vec<_> = associated_types(tcx, owner)
                                .into_iter()
                                .map(|item| {
                                    let name = projection_name(tcx, param.name, item);
                                    if projection_copy(tcx, item) {
                                        format!("{name}: Copy")
                                    } else {
                                        name
                                    }
                                })
                                .collect();
                            self.traits.push((owner, param.index));
                            self.generics.extend(declarations);
                            traits.push_str(&if names.is_empty() {
                                format!(" + {}", trait_name(tcx, owner))
                            } else {
                                format!(" + {}<{}>", trait_name(tcx, owner), names.join(", "))
                            });
                            self.projections.extend(names);
                        }
                    }
                    let name = if param.name == kw::SelfUpper {
                        "BaSelf".into()
                    } else {
                        ident(param.name)
                    };
                    self.generics.push(format!("{name}: {bounds}{traits}"))
                }
                ty::GenericParamDefKind::Lifetime => (),
                // A specialized instance has every const argument resolved;
                // nothing generic survives into the concrete Blood body.
                ty::GenericParamDefKind::Const { .. } if key.args.is_some() => (),
                _ => return Err("const generic".into()),
            }
        }
        types.projections.replace(self.projections.clone());
        if sig.inputs().len() != body.params.len() {
            return Err("desugared signature".into());
        }
        // Display::fmt(&self, f: &mut Formatter) -> fmt::Result: the buffer is
        // append-only and cannot fail in memory, so the impl is exactly a
        // function from the receiver to the text it writes.
        // Any trait method shaped like Display::fmt uses the same in-memory
        // buffer model: exactness does not depend on which trait declared it
        // (serde's Expected::fmt, manual Debug impls, …).
        let display_fmt = (tcx.trait_of_assoc(id).is_some() || tcx.impl_of_assoc(id).is_some())
            && sig.inputs().len() == 2
            && matches!(
                result_parts(tcx, sig.output()),
                Some((value, error)) if value.is_unit()
                    && matches!(error.kind(), ty::Adt(def, _) if matches!(tcx.def_path_str(def.did()).as_str(), "core::fmt::Error" | "std::fmt::Error"))
            )
            && matches!(
                sig.inputs()[1].peel_refs().kind(),
                ty::Adt(def, _) if matches!(
                    tcx.def_path_str(def.did()).as_str(),
                    "core::fmt::Formatter" | "std::fmt::Formatter"
                )
            );
        self.display_fmt = display_fmt;
        for (index, (param, &ty)) in body.params.iter().zip(sig.inputs()).enumerate() {
            let rebindable_shared = matches!(
                param.pat.kind,
                PatKind::Binding(hir::BindingMode::MUT, _, _, None)
            ) && (crate::types::shared_str(ty)
                || crate::types::shared_slice(ty));
            let name = match param.pat.kind {
                PatKind::Binding(hir::BindingMode::MUT, _, _, _)
                    if ty.is_ref() && !rebindable_shared =>
                {
                    return Err("reassignable reference".into());
                }
                PatKind::Binding(_, _, name, None) if rebindable_shared => {
                    let mut hidden = format!("{}_input", ident(name));
                    while body.params.iter().any(|param| {
                        matches!(param.pat.kind, PatKind::Binding(_, _, other, None) if ident(other) == hidden)
                    }) {
                        hidden.push('_');
                    }
                    hidden
                }
                PatKind::Binding(_, _, name, None) => ident(name),
                PatKind::Wild => format!("unused{index}"),
                PatKind::Tuple(..) => {
                    let mut name = format!("baTuple{index}");
                    while body.params.iter().any(|param| {
                        matches!(param.pat.kind, PatKind::Binding(_, _, other, None) if ident(other) == name)
                    }) {
                        name.push('_');
                    }
                    name
                }
                _ => return Err("destructuring parameter".into()),
            };
            if display_fmt && index == 1 {
                self.fmt_param = Some(index);
                self.params.push((name, "str".into()));
                continue;
            }
            let mapped = match ty.peel_refs().kind() {
                ty::Param(p) if self.text_queries.contains(&p.index) => "str".into(),
                ty::Param(p) if let Some(callable) = self.callables.get(&p.index) => {
                    callable.clone()
                }
                ty::Param(p) if self.readers.contains(&p.index) => {
                    if ty.is_ref() {
                        return Err("borrowed reader parameter".into());
                    }
                    self.params.push((name, "Option<Vec<u8>>".into()));
                    continue;
                }
                ty::Param(p) if let Some(&item) = self.streams.get(&p.index) => {
                    if ty.is_ref() {
                        return Err("borrowed iterator parameter".into());
                    }
                    self.params
                        .push((name, format!("[{}]", types.blood(item)?)));
                    continue;
                }
                _ => types.signature_type(ty)?,
            };
            if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                self.effects.mutable.insert(index);
            } else if !ty.is_ref() && !types.is_copy(ty) {
                self.owned.insert(index);
            }
            self.params.push((name, mapped));
        }
        let mut output = sig.output();
        if display_fmt {
            self.output = "str".into();
            return Ok(());
        }
        if let Some((value, error)) = result_parts(tcx, output) {
            if error.has_non_region_param() || types.borrowed(error) {
                return Err("generic or borrowed error type".into());
            }
            let ty = types.blood(error)?;
            let wrapper = format!("BaError{}", errors.len());
            let wrapper = errors.entry(ty).or_insert(wrapper).clone();
            self.error = Some(wrapper.clone());
            self.effects.fails.insert(wrapper);
            output = value;
        }
        self.snapshot_text = self.error.is_none()
            && (types.snapshot_output(output) || forwards_input_slice(tcx, types, body, output));
        let snapshot_borrow_type = if !self.snapshot_text
            && self.error.is_none()
            && !output.has_aliases()
            && types.snapshot_borrowed_output(output)
        {
            types.snapshot_type(output).ok()
        } else {
            None
        };
        self.snapshot_borrows = snapshot_borrow_type.is_some();
        if self.snapshot_borrows {
            self.snapshot_text = true;
        }
        if !self.snapshot_text && types.borrowed(output) {
            return Err("escaping borrow".into());
        }
        self.output = if let Some(snapshot) = snapshot_borrow_type {
            snapshot
        } else {
            types.signature_type(output)?
        };
        let numeric = |t: ty::Ty<'_>| {
            t.is_numeric()
                && !crate::types::wide_int(t)
                && !matches!(t.to_string().as_str(), "usize" | "isize")
        };
        self.verifiable = key.args.is_none()
            && tcx.parent(id).is_crate_root()
            && tcx.visibility(id).is_public()
            && self.generics.is_empty()
            && numeric(sig.output())
            && sig.inputs().iter().copied().all(numeric)
            && types.names[&id] == tcx.item_name(id).to_string();
        Ok(())
    }

    fn projected_traits(
        &mut self,
        tcx: TyCtxt<'tcx>,
        id: DefId,
        param: &ty::GenericParamDef,
        sig: ty::FnSig<'tcx>,
    ) -> String {
        let is_param = |t: ty::Ty<'tcx>| matches!(t.kind(), ty::Param(p) if p.index == param.index);
        let mut bounds = String::new();
        for clause in tcx.param_env(id).caller_bounds() {
            let Some(tr) = clause.as_trait_clause().map(|c| c.skip_binder()) else {
                continue;
            };
            let owner = tr.def_id();
            let used = sig.inputs_and_output.iter().any(|ty| {
                ty.walk().filter_map(|arg| arg.as_type()).any(|t| {
                    matches!(t.kind(), ty::Alias(_, alias)
                        if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if tcx.parent(def_id) == owner)
                            && is_param(alias.args.type_at(0)))
                })
            });
            if !used
                || !is_param(tr.self_ty())
                || tr
                    .trait_ref
                    .args
                    .iter()
                    .skip(1)
                    .any(|arg| arg.as_region().is_none())
                || tcx.is_lang_item(owner, crate::LangItem::Iterator)
                || tcx.fn_trait_kind_from_def_id(owner).is_some()
                || self.traits.contains(&(owner, param.index))
            {
                continue;
            }
            let names: Vec<_> = associated_types(tcx, owner)
                .into_iter()
                .map(|item| projection_name(tcx, param.name, item))
                .collect();
            let declarations: Vec<_> = associated_types(tcx, owner)
                .into_iter()
                .map(|item| {
                    let name = projection_name(tcx, param.name, item);
                    if projection_copy(tcx, item) {
                        format!("{name}: Copy")
                    } else {
                        name
                    }
                })
                .collect();
            self.traits.push((owner, param.index));
            self.generics.extend(declarations);
            bounds.push_str(&format!(
                " + {}<{}>",
                trait_name(tcx, owner),
                names.join(", ")
            ));
            self.projections.extend(names);
        }
        bounds
    }

    fn code(&self, body: &str, public: bool) -> String {
        let vis = if public { "pub" } else { "priv" };
        let mut head = format!("{vis} fn {}", self.name);
        if !self.generics.is_empty() {
            head.push_str(&format!("<{}>", self.generics.join(", ")));
        }
        let args = self
            .params
            .iter()
            .enumerate()
            .filter(|(i, _)| self.fmt_param != Some(*i))
            .map(|(i, (param, ty))| {
                let mode = if self.effects.mutable.contains(&i) {
                    "mut "
                } else if self.owned.contains(&i) {
                    "move "
                } else {
                    ""
                };
                format!("{mode}{param}: {ty}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        head.push_str(&format!("({args})"));
        if self.output != "()" {
            head.push_str(&format!(" -> {}", self.output));
        }
        for (kind, effects) in [
            ("needs", &self.effects.needs),
            ("fails", &self.effects.fails),
        ] {
            if !effects.is_empty() {
                head.push_str(&format!(
                    " {kind} {{ {} }}",
                    effects.iter().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
        }
        format!("{head} {body}")
    }
}

pub struct Program<'tcx> {
    pub types: Types<'tcx>,
    pub functions: HashMap<Key<'tcx>, Function<'tcx>>,
}

impl<'tcx> Program<'tcx> {
    fn body(&self, key: Key<'tcx>) -> (Code, Lower<'_, 'tcx>) {
        self.types
            .projections
            .replace(self.functions[&key].projections.clone());
        let mut lower = Lower::new(self, key);
        let body = self.types.tcx.hir_body_owned_by(key.id.expect_local());
        let code = (if self.functions[&key].display_fmt {
            lower.fmt_root(body.value)
        } else {
            lower.expr(body.value)
        })
        .map(|code| lower.wrap_prologue(code));
        (code, lower)
    }

    // Work backwards from changed callees. Recursion terminates because each set
    // can only grow and a blocked function can never become ready again.
    fn propagate(&mut self, ids: &[Key<'tcx>]) {
        let mut callers: HashMap<_, Vec<_>> = HashMap::new();
        for &id in ids {
            for (index, call) in self.functions[&id].calls.iter().enumerate() {
                callers.entry(call.target).or_default().push((id, index));
            }
        }
        let mut queue = ids.to_vec();
        while let Some(target) = queue.pop() {
            for &(id, index) in callers.get(&target).into_iter().flatten() {
                let callee = &self.functions[&target];
                let effects = callee.effects.clone();
                let blocked = callee.todo.is_some();
                let reason = blocked.then(|| format!("blocked by {}", callee.name));
                let caller = self.functions.get_mut(&id).unwrap();
                if caller.todo.is_some() {
                    continue;
                }
                if blocked {
                    caller.todo = reason;
                    queue.push(id);
                    continue;
                }
                let call = &caller.calls[index];
                let origins = &call.origins;
                let out = &mut caller.effects;
                let before = out.mutable.len() + out.needs.len() + out.fails.len();
                out.mutable.extend(
                    effects
                        .mutable
                        .iter()
                        .filter_map(|&i| origins.get(i).copied().flatten()),
                );
                out.needs.extend(effects.needs);
                if !call.handles_error {
                    out.fails.extend(effects.fails);
                }
                if before != out.mutable.len() + out.needs.len() + out.fails.len() {
                    queue.push(id);
                }
            }
        }
    }
}

fn unique_name(base: String, used: &mut HashSet<String>) -> String {
    let mut name = base.clone();
    let mut n = 1;
    while !used.insert(name.clone()) {
        n += 1;
        name = format!("{base}_{n}");
    }
    name
}

pub fn translate(tcx: TyCtxt<'_>) -> Value {
    let mut types = Types {
        tcx,
        names: HashMap::new(),
        ordering_used: Default::default(),
        helpers: Default::default(),
        opaque_fields: Default::default(),
        projections: Default::default(),
        external_definitions: Default::default(),
        external_validating: Default::default(),
        implementations: HashMap::new(),
    };
    let ids: Vec<_> = tcx
        .hir_body_owners()
        .map(|id| id.to_def_id())
        .filter(|&id| {
            matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn)
                && (!tcx
                    .impl_of_assoc(id)
                    .is_some_and(|imp| tcx.is_automatically_derived(imp))
                    // Derived Debug is the one derive whose expansion this
                    // lowering reproduces byte for byte through the debug
                    // builder methods; other derives stay excluded.
                    || tcx.impl_of_assoc(id).is_some_and(|imp| {
                        tcx.is_automatically_derived(imp)
                            && tcx.is_diagnostic_item(
                                rustc_span::sym::Debug,
                                tcx.impl_trait_ref(imp)
                                    .instantiate_identity()
                                    .skip_normalization()
                                    .def_id,
                            )
                    }))
        })
        .collect();
    let mut data = Vec::new();
    for item in tcx.hir_free_items() {
        let id = item.owner_id.to_def_id();
        match tcx.def_kind(id) {
            DefKind::Enum | DefKind::Struct => data.push(id),
            DefKind::Impl { of_trait: true } => {
                let tr = tcx
                    .impl_trait_ref(id)
                    .instantiate_identity()
                    .skip_normalization();
                if tr.def_id.is_local()
                    && tr.args.len() == 1
                    && matches!(tr.self_ty().kind(), ty::Adt(adt, args) if adt.did().is_local() && args.is_empty())
                {
                    types.implementations.entry(tr.def_id).or_default().push(id);
                }
            }
            _ => (),
        }
    }
    let mut traits: Vec<_> = types.implementations.keys().copied().collect();
    traits.sort_by_key(|&id| tcx.def_path_str(id));
    data.extend(traits);
    let mut used = HashSet::new();
    for &id in data.iter().chain(&ids) {
        let base = ident(tcx.item_name(id));
        let base = if types.implementations.contains_key(&id) {
            format!("Dyn{base}")
        } else if let Some(imp) = tcx.impl_of_assoc(id) {
            let receiver = tcx.type_of(imp).instantiate_identity().skip_normalization();
            let stem = format!(
                "{}_{}",
                receiver
                    .to_string()
                    .replace(|c: char| !c.is_ascii_alphanumeric(), "_"),
                base
            );
            // A type can implement both Display and Debug; keep the Display
            // name stable and disambiguate the Debug one deterministically.
            let debug_impl = matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: true })
                && tcx.is_diagnostic_item(
                    rustc_span::sym::Debug,
                    tcx.impl_trait_ref(imp)
                        .instantiate_identity()
                        .skip_normalization()
                        .def_id,
                );
            if debug_impl {
                format!("{stem}_debug")
            } else {
                stem
            }
        } else {
            base
        };
        // Reserve names used by nominal Result error wrappers.
        let base = if ["BaError", "BaOpaque", "BaTrait_"]
            .iter()
            .any(|prefix| base.starts_with(prefix))
        {
            format!("rust_{base}")
        } else {
            base
        };
        types.names.insert(id, unique_name(base, &mut used));
    }
    let mut diagnostics = Vec::new();
    if let Some(ordering) = tcx.lang_items().ordering_enum() {
        types
            .names
            .insert(ordering, unique_name("BaOrdering".into(), &mut used));
    }
    let mut definitions = Vec::new();
    // Remove unavailable field types transitively before lowering any signatures.
    loop {
        let size = data.len();
        data.retain(|&id| match types.declaration(id) {
            Ok(_) => true,
            Err(reason) => {
                diagnostics.push(format!("{}: {reason}", tcx.def_path_str(id)));
                types.names.remove(&id);
                false
            }
        });
        if size == data.len() {
            break;
        }
    }
    for name in types.opaque_fields.borrow().iter() {
        definitions.push(format!("pub struct {name} {{ handle: u64 }}"));
    }
    for id in data {
        definitions.push(types.declaration(id).unwrap());
    }
    let mut errors = BTreeMap::new();
    let mut ids: Vec<_> = ids.into_iter().map(Key::original).collect();
    let mut program = Program {
        types,
        functions: HashMap::new(),
    };
    for &key in &ids {
        let mut f = Function {
            name: program.types.names[&key.id].clone(),
            ..Function::default()
        };
        f.todo = f.signature(&program.types, key, &mut errors).err();
        program.functions.insert(key, f);
    }
    // A concrete body may request further instances. Insert signatures
    // before visiting their bodies so recursion reuses the same node.
    // Limit chains of newly requested instances, never the number of
    // independent lengths that can specialize the same function.
    let mut depths = vec![0usize; ids.len()];
    let mut cursor = 0;
    while cursor < ids.len() {
        let id = ids[cursor];
        if program.functions[&id].todo.is_some() {
            cursor += 1;
            continue;
        }
        let (body, lower) = program.body(id);
        if let Some(key) = lower.request {
            let args = key.args.expect("original functions are registered first");
            let suffix = args
                .iter()
                .filter(|arg| arg.as_region().is_none())
                .map(|arg| arg.to_string())
                .collect::<Vec<_>>()
                .join("_");
            let suffix = suffix.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
            let stem = format!("{}__{suffix}", program.types.names[&key.id]);
            let mut f = Function {
                name: unique_name(stem, &mut used),
                ..Function::default()
            };
            let depth = depths[cursor] + 1;
            f.todo = if tcx.recursion_limit().value_within_limit(depth) {
                f.signature(&program.types, key, &mut errors).err()
            } else {
                Some("specialization recursion limit".into())
            };
            program.functions.insert(key, f);
            depths.push(depth);
            ids.push(key);
            continue;
        }
        let (effects, calls, operations) = (lower.effects, lower.calls, lower.operations);
        let f = program.functions.get_mut(&id).unwrap();
        f.operations = operations;
        f.todo = body.err();
        f.effects = effects;
        f.calls = calls;
        cursor += 1;
    }
    for (ty, name) in errors {
        definitions.push(format!("pub struct {name} {{ value: {ty} }}"));
    }
    program.propagate(&ids);
    // Inferred mutability can invalidate a previously legal coercion. Recheck
    // call sites with final effects before committing any generated body.
    let mut bodies = HashMap::new();
    for &id in &ids {
        if program.functions[&id].todo.is_none() {
            match program.body(id).0 {
                Ok(body) => {
                    bodies.insert(id, body);
                }
                Err(reason) => program.functions.get_mut(&id).unwrap().todo = Some(reason),
            }
        }
    }
    program.propagate(&ids);
    let mut items = Vec::new();
    let mut derived = Vec::new();
    let mut instances = Vec::new();
    for &id in &ids {
        let f = &program.functions[&id];
        let name = &f.name;
        let path = tcx.def_path_str(id.id);
        let loc = tcx
            .sess
            .source_map()
            .span_to_diagnostic_string(tcx.def_span(id.id).source_callsite());
        let code = match &f.todo {
            Some(reason) => format!("// TODO {path} at {loc}: {reason}").replace(['\n', '\r'], " "),
            None => f.code(&bodies[&id], tcx.visibility(id.id).is_public()),
        };
        let calls: Vec<_> = f
            .calls
            .iter()
            .map(|c| &program.functions[&c.target].name)
            .collect();
        let mut item = json!({"name":name, "rust":path, "location":loc, "todo":f.todo,
            "calls":calls, "needs":f.effects.needs, "fails":f.effects.fails, "mut_params":f.effects.mutable,
            "verifiable":f.todo.is_none() && f.verifiable && f.effects.needs.is_empty() && f.effects.fails.is_empty()});
        if let Some(args) = id.args {
            item["types"] = json!(args.types().map(|t| t.to_string()).collect::<Vec<_>>());
            item["consts"] = json!(args.consts().map(|c| c.to_string()).collect::<Vec<_>>());
            instances.push(item);
            definitions.push(code);
        } else {
            item["code"] = json!(code);
            // Automatically derived implementations are lowered so callers
            // can use them, but they are not inventory: the count of bodies
            // rustc writes by hand does not include them.
            if tcx
                .impl_of_assoc(id.id)
                .is_some_and(|imp| tcx.is_automatically_derived(imp))
            {
                derived.push(item);
            } else {
                items.push(item);
            }
        }
    }
    let mut traits = BTreeMap::<String, (DefId, BTreeMap<String, Operation>)>::new();
    for f in program.functions.values().filter(|f| f.todo.is_none()) {
        for &(id, _) in &f.traits {
            traits
                .entry(trait_name(tcx, id))
                .or_insert_with(|| (id, BTreeMap::new()));
        }
        for op in &f.operations {
            let (_, operations) = traits
                .entry(trait_name(tcx, op.owner))
                .or_insert_with(|| (op.owner, BTreeMap::new()));
            operations.insert(op.name.clone(), op.clone());
        }
    }
    for (name, (id, operations)) in traits {
        let associated = associated_types(tcx, id);
        let params: Vec<_> = associated
            .iter()
            .map(|&item| projection_name(tcx, "Self", item))
            .collect();
        let declarations: Vec<_> = operations
            .values()
            .map(|operation| operation.declaration.clone())
            .collect();
        let params = if params.is_empty() {
            String::new()
        } else {
            format!("<{}>", params.join(", "))
        };
        definitions.push(format!(
            "pub trait {name}{params} {{\n    {}\n}}",
            declarations.join("\n    ")
        ));
        for &imp in program.types.implementations.get(&id).into_iter().flatten() {
            let mut methods = Vec::new();
            let mut supported = true;
            for operation in operations.values() {
                let Some(&target) = tcx.impl_item_implementor_ids(imp).get(&operation.method)
                else {
                    supported = false;
                    break;
                };
                let key = Key::original(target);
                let Some(function) = program.functions.get(&key) else {
                    supported = false;
                    break;
                };
                let error_matches = if operation.fallible {
                    function.error.is_some()
                        && function.effects.fails.len() == 1
                        && function
                            .error
                            .as_ref()
                            .is_some_and(|error| function.effects.fails.contains(error))
                } else {
                    function.error.is_none() && function.effects.fails.is_empty()
                };
                if function.todo.is_some()
                    || !function.generics.is_empty()
                    || !error_matches
                    || !function.effects.needs.is_empty()
                    || function.params.len() != operation.arg_count
                {
                    supported = false;
                    break;
                }
                let mut params = Vec::new();
                let mut forward = Vec::new();
                for (index, (param, ty)) in function.params.iter().enumerate() {
                    let mode = if function.effects.mutable.contains(&index) {
                        "mut "
                    } else if function.owned.contains(&index) {
                        "move "
                    } else {
                        ""
                    };
                    params.push(format!("{mode}{param}: {ty}"));
                    forward.push(format!("{mode}{param}"));
                }
                let value = if function.output == "()" {
                    "()"
                } else {
                    function.output.as_str()
                };
                let (result, body) = if operation.fallible {
                    let error = function.error.as_ref().unwrap();
                    (
                        format!("std.Result<{value}, {error}>"),
                        format!(
                            "match (try {}({})) {{ .Ok(baOk) => .Ok(baOk), .Err(baErr) => .Err(baErr) }}",
                            function.name,
                            forward.join(", ")
                        ),
                    )
                } else {
                    (
                        value.to_owned(),
                        format!("{}({})", function.name, forward.join(", ")),
                    )
                };
                methods.push(format!(
                    "fn {}({}) -> {} {{ {} }}",
                    operation.name,
                    params.join(", "),
                    result,
                    body
                ));
            }
            if !supported {
                continue;
            }
            let mut arguments = Vec::new();
            for &item in &associated {
                let implemented =
                    tcx.associated_items(imp)
                        .in_definition_order()
                        .find(|candidate| {
                            candidate.is_type() && candidate.trait_item_def_id() == Some(item)
                        });
                let Some(implemented) = implemented else {
                    supported = false;
                    break;
                };
                let ty = tcx
                    .type_of(implemented.def_id)
                    .instantiate_identity()
                    .skip_normalization();
                match program.types.blood(ty) {
                    Ok(ty) => arguments.push(ty),
                    Err(_) => {
                        supported = false;
                        break;
                    }
                }
            }
            if !supported {
                continue;
            }
            let implementor = match program
                .types
                .blood(tcx.type_of(imp).instantiate_identity().skip_normalization())
            {
                Ok(ty) => ty,
                Err(_) => continue,
            };
            let arguments = if arguments.is_empty() {
                String::new()
            } else {
                format!("<{}>", arguments.join(", "))
            };
            definitions.push(format!(
                "impl {name}{arguments} for {implementor} {{\n    {}\n}}",
                methods.join("\n    ")
            ));
        }
    }
    let mut emitted = BTreeSet::new();
    for name in program.types.helpers.borrow().iter() {
        for source in crate::helpers::sources(name) {
            if emitted.insert(source.clone()) {
                definitions.push(source);
            }
        }
    }
    if program.types.ordering_used.get()
        && let Some(ordering) = tcx.lang_items().ordering_enum()
    {
        definitions.insert(0, program.types.declaration(ordering).unwrap());
    }
    let used_external = format!(
        "{}
{}",
        definitions.join("\n"),
        items
            .iter()
            .chain(&derived)
            .filter(|item| item["todo"].is_null())
            .filter_map(|item| item["code"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    definitions.extend(program.types.external_declarations(&used_external));
    json!({"functions":items, "derived":derived, "instances":instances, "definitions":definitions, "diagnostics":diagnostics})
}
