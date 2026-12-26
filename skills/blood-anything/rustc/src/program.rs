use crate::lower::{Lower, Operation};
use crate::types::{
    Code, Types, associated_types, encodes_trait_type_parameters, ident, projection_copy,
    projection_name, projection_owner_name, result_parts, trait_name, type_param_name, wide_int,
};
use hir::{
    PatKind,
    def::{DefKind, Res},
    def_id::DefId,
};
use rustc_abi::Size;
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt, TypeckResults};
use rustc_span::kw;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
mod virtual_input;
mod direct_result;

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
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

#[derive(Clone, Default)]
pub struct Callable {
    pub text: String,
    // Bare non-Copy inputs are consumed by the callback. Shared reference
    // inputs and Copy inputs keep Blood's default read convention.
    pub moves: Vec<bool>,
}

#[derive(Clone)]
pub enum LoanProjectionKind {
    Whole(hir::HirId),
    Field(Vec<String>),
    OptionalField(String),
    EnumVariant(String),
    // A one-element slice into the owner's vector. The caller writes
    // through it directly, even when several vectors can supply the loan.
    Indexed(hir::HirId),
}

#[derive(Clone)]
pub struct LoanProjection<'tcx> {
    pub input: usize,
    pub payload: ty::Ty<'tcx>,
    pub kind: LoanProjectionKind,
}

#[derive(Default)]
pub struct Function<'tcx> {
    pub name: String,
    // A direct constructor can return one fully represented variant even
    // when other variants have opaque owners. This is an output-only ABI.
    pub output_constructor: Option<hir::HirId>,
    pub erased_borrows: bool,
    pub virtual_calls: HashMap<hir::HirId, usize>,
    pub cell_setter: Option<crate::types::views::CellSetter<'tcx>>,
    pub any_type_id: Option<u128>,
    pub static_object: Option<String>,
    pub params: Vec<(String, String)>,
    pub owned: BTreeSet<usize>,
    pub copied_callback: Option<DefId>,
    // Repeated trait instances require a verified dispatch body. Never
    // lower the generic expression with just the first instance.
    pub(crate) repeated_bound: bool,
    pub generics: Vec<String>,
    pub ordered: BTreeSet<u32>,
    // Type parameters for which the generated Blood signature requires Copy.
    // This includes both Rust Copy bounds and the conservative legacy fallback.
    pub copies: BTreeSet<u32>,
    // Borrowed key parameters of a String map are represented as text.
    pub text_queries: BTreeSet<u32>,
    // The defining workspace crate supplies the standard Into<String> impl.
    pub imported_into_string: Option<u32>,
    // Traits whose associated types are passed as extra parameters.
    pub traits: Vec<(DefId, u32)>,
    pub projections: BTreeSet<String>,
    // Two successive associated types used as a constant receiver, keyed
    // by the exact Rust type so identically named items cannot alias.
    pub nested_constants: HashMap<Ty<'tcx>, (DefId, String)>,
    pub projection_types: BTreeMap<String, String>,
    // Type parameters exactly equal to an associated projection are printed
    // as that projection so operation witnesses typecheck.
    pub projection_substitutions: Vec<(String, String)>,
    pub projection_equalized_params: HashSet<u32>,
    // Synthetic associated-type parameter -> (trait, owner type parameter, associated item).
    pub projection_sources: BTreeMap<String, (DefId, u32, DefId)>,
    // Synthetic associated-type parameter -> concrete Rust term fixed by an equality bound.
    pub projection_terms: BTreeMap<String, ty::Ty<'tcx>>,
    // Synthetic associated-type parameters whose generated declaration carries Copy.
    pub projection_copies: BTreeSet<String>,
    // Traits required by bounds on associated types, even when no operation
    // of the trait is used directly by this body.
    pub nested_traits: HashSet<DefId>,
    // Fn parameters become Blood function values.
    pub callables: HashMap<u32, Callable>,
    // Iterator parameters received as a slice of their items.
    pub streams: HashMap<u32, ty::Ty<'tcx>>,
    // std::io::Read parameters received as the bytes a bridge has read.
    pub readers: HashSet<u32>,
    pub operations: Vec<Operation<'tcx>>,
    // Concrete local trait witnesses required by generic instantiations in
    // this body. Validation waits until every candidate method body exists.
    pub concrete_witnesses: Vec<(DefId, Ty<'tcx>)>,
    pub output: String,
    pub loan_projection: Option<LoanProjection<'tcx>>,
    // Shared slice output tied to the sole shared input of the Rust
    // signature. Blood needs the provenance row to let the view escape.
    pub shared_view_input: Option<usize>,
    pub mutable_view_output: bool,
    pub snapshot_text: bool,
    pub snapshot_borrows: bool,
    pub error: Option<String>,
    // The error type depends on type parameters or borrows, so the Result is
    // a real Blood value (std.Result) instead of a fail channel.
    pub error_value: bool,
    pub effects: Effects,
    pub calls: Vec<Call<'tcx>>,
    pub todo: Option<String>,
    pub verifiable: bool,
    // A Display::fmt impl lowers to a function of the receiver alone that
    // returns the text written. The formatter parameter is append-only and
    // infallible, so the written text is a pure function of the input.
    pub display_fmt: bool,
    pub fmt_param: Option<usize>,
    // A bound on the whole receiver (Wrapper<T>: LowerHex) cannot be
    // expressed as a bound on T. Carry its formatting operation explicitly.
    pub fmt_lower_hex: bool,
    // Relaxed affine parameters first; on a lowering failure the legacy
    // Copy-restricted signature is a strictly smaller correct subset.
    pub copy_relaxed: bool,
    pub cow_observed: std::cell::Cell<bool>,
    pub legacy_copy: bool,
    pub read_dispatch: std::cell::Cell<bool>,
}

fn type_may_hide_borrowed_source<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    ty: ty::Ty<'tcx>,
    depth: u32,
    visiting: &mut Vec<ty::Ty<'tcx>>,
) -> bool {
    if depth > 32 {
        return true;
    }
    if visiting.contains(&ty) {
        return false;
    }
    match ty.kind() {
        ty::Bool
        | ty::Char
        | ty::Int(_)
        | ty::Uint(_)
        | ty::Float(_)
        | ty::Str
        | ty::Never => false,
        ty::Ref(..) | ty::RawPtr(..) | ty::Param(_) | ty::Alias(..) | ty::Dynamic(..) => true,
        ty::Tuple(fields) => {
            visiting.push(ty);
            let result = fields
                .iter()
                .any(|field| type_may_hide_borrowed_source(tcx, types, field, depth + 1, visiting));
            visiting.pop();
            result
        }
        ty::Array(inner, _) | ty::Slice(inner) => {
            type_may_hide_borrowed_source(tcx, types, *inner, depth + 1, visiting)
        }
        ty::Adt(def, args) => {
            let id = def.did();
            if def.is_phantom_data() {
                return false;
            }
            if tcx.is_lang_item(id, crate::LangItem::String)
                || Some(id) == tcx.lang_items().ordering_enum()
            {
                return false;
            }
            if def.is_box() || tcx.is_diagnostic_item(rustc_span::sym::Vec, id) {
                return type_may_hide_borrowed_source(tcx, types, args.type_at(0), depth + 1, visiting);
            }
            let structural = id.is_local() || types.external_type(id).is_ok();
            if !structural || def.is_union() {
                return true;
            }
            visiting.push(ty);
            let result = def.all_fields().any(|field| {
                let field_ty = tcx
                    .type_of(field.did)
                    .instantiate(tcx, args)
                    .skip_normalization();
                type_may_hide_borrowed_source(tcx, types, field_ty, depth + 1, visiting)
            });
            visiting.pop();
            result
        }
        _ => true,
    }
}

// Prove which input can own a returned shared view before erasing regions.
// The output lifetime must be exactly the top-level lifetime of one input;
// every other input is rejected if it can contain any reference, raw pointer,
// or opaque type, including a mutable or nested one, because any of those can
// be coerced or cast into the result.
fn proven_shared_view_input<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    key: Key<'tcx>,
) -> Option<usize> {
    let id = key.id;
    let raw = match key.args {
        Some(args) => tcx.fn_sig(id).instantiate(tcx, args),
        None => tcx.fn_sig(id).instantiate_identity(),
    };
    let sig = raw.skip_normalization().skip_binder();
    let output = sig.output();
    let ty::Ref(output_region, inner, hir::Mutability::Not) = output.kind() else {
        return None;
    };
    // Shared string contents are immutable data in Blood, so the
    // pre-existing snapshot clone is exact there. Provenance is only
    // needed for slice views whose element copies may not leave the view.
    if !matches!(inner.kind(), ty::Slice(_)) {
        return None;
    }
    let candidates = sig
        .inputs()
        .iter()
        .enumerate()
        .filter_map(|(index, input)| {
            matches!(
                input.kind(),
                ty::Ref(input_region, _, _) if input_region == output_region
            )
            .then_some(index)
        })
        .collect::<Vec<_>>();
    let [source] = candidates.as_slice() else {
        return None;
    };
    for (index, input) in sig.inputs().iter().enumerate() {
        if index == *source {
            continue;
        }
        if type_may_hide_borrowed_source(tcx, types, *input, 0, &mut Vec::new()) {
            return None;
        }
    }
    Some(*source)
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

pub fn lower_hex_trait(tcx: TyCtxt<'_>, id: DefId) -> bool {
    tcx.crate_name(id.krate).as_str() == "core"
        && matches!(
            tcx.def_path_str(id).as_str(),
            "std::fmt::LowerHex" | "core::fmt::LowerHex"
        )
}

// format_args! constructs an Argument rather than calling the selected
// formatter directly. Both the signature scan and lowering need that edge.
pub fn lower_hex_fmt(tcx: TyCtxt<'_>) -> Option<DefId> {
    let tr = tcx
        .all_local_trait_impls(())
        .keys()
        .copied()
        .find(|id| lower_hex_trait(tcx, *id))?;
    tcx.associated_items(tr)
        .in_definition_order()
        .find(|item| item.name().as_str() == "fmt")
        .map(|item| item.def_id)
}

// Describe a parameter bounded only by Fn with scalar inputs and a Copy result.
fn callable<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    param: &ty::GenericParamDef,
) -> Result<Option<Callable>, String> {
    let tcx = types.tcx;
    let is_param = |t: ty::Ty<'tcx>| matches!(t.kind(), ty::Param(p) if p.index == param.index);
    let mut inputs = None;
    let mut output = None;
    let mut kinds = Vec::new();
    for clause in tcx.param_env(id).caller_bounds() {
        if let Some(bound) = clause.as_trait_clause()
            && let bound = bound.skip_binder()
            && is_param(bound.self_ty())
            && matches!(
                tcx.fn_trait_kind_from_def_id(bound.def_id()),
                Some(ty::ClosureKind::Fn | ty::ClosureKind::FnMut | ty::ClosureKind::FnOnce)
            )
        {
            kinds.push(tcx.fn_trait_kind_from_def_id(bound.def_id()).unwrap());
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
    let ty::Tuple(raw_inputs) = inputs.kind() else {
        return Ok(None);
    };
    let inputs: Vec<_> = raw_inputs
        .iter()
        .map(|ty| crate::types::erase_bound_regions(tcx, ty))
        .collect();
    let output = crate::types::erase_bound_regions(tcx, output);
    let input_ok = |ty: ty::Ty<'tcx>| {
        let inner = ty.peel_refs();
        !crate::types::wide_int(inner)
            && !ty.has_escaping_bound_vars()
            && !inner.has_escaping_bound_vars()
            && !matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
    };
    // A Result crosses calls on Blood's fail channel, which a function value
    // cannot declare.
    let fallible = output
        .walk()
        .filter_map(|arg| arg.as_type())
        .any(|ty| result_parts(tcx, ty).is_some());
    if inputs.iter().any(|ty| !input_ok(*ty)) || types.borrowed(output) || fallible {
        if kinds.contains(&ty::ClosureKind::Fn) {
            return Err("unsupported function parameter".into());
        }
        return Ok(None);
    }
    let moves: Vec<bool> = inputs
        .iter()
        .map(|ty| !ty.is_ref() && !types.is_copy(ty.peel_refs()))
        .collect();
    // FnMut and FnOnce may carry mutable or consumed state. Their
    // projected returns require the dedicated forwarding path below.
    let shared = kinds.contains(&ty::ClosureKind::Fn);
    let mutable_receiver = kinds.contains(&ty::ClosureKind::FnMut)
        && tcx.fn_sig(id).instantiate_identity().skip_normalization().skip_binder()
            .inputs().first().is_some_and(|ty| matches!(ty.kind(),
                ty::Ref(_, target, hir::Mutability::Mut)
                    if matches!(target.kind(), ty::Param(p) if p.index == 0)))
        && types.is_copy(output)
        && inputs.iter().all(|ty| !ty.is_ref() && types.is_copy(*ty));
    let callable_type = |ty: ty::Ty<'tcx>| {
        // An associated projection uses the same synthetic type as the
        // witness that the signature scan declares for this function.
        let inner = match ty.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => *inner,
            _ => ty,
        };
        if let ty::Alias(_, alias) = inner.kind()
            && let ty::AliasTyKind::Projection { def_id } = alias.kind
            && (shared
                || mutable_receiver
                || ty.is_ref()
                || tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
                || (tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tcx.parent(def_id))
                    && tcx.item_name(def_id).as_str() == "Item"))
            && let ty::Param(owner) = alias.args.type_at(0).kind()
        {
            return Ok(projection_name(
                tcx,
                projection_owner_name(owner.name, owner.index),
                def_id,
            ));
        }
        types.blood(ty)
    };
    let inputs = inputs
        .iter()
        .zip(&moves)
        .map(|(ty, consume)| {
            callable_type(*ty).map(|ty| if *consume { format!("move {ty}") } else { ty })
        })
        .collect::<Result<Vec<_>, _>>();
    let output = if shared || mutable_receiver { callable_type(output) } else { types.blood(output) };
    let (inputs, output) = match (inputs, output) {
        (Ok(inputs), Ok(output)) => (inputs.join(", "), output),
        (Err(error), _) | (_, Err(error)) => {
            if kinds.contains(&ty::ClosureKind::Fn) {
                return Err(error);
            }
            return Ok(None);
        }
    };
    Ok(Some(Callable {
        text: format!("({inputs}) -> {output}"),
        moves,
    }))
}

// A type that also appears inside Self or another argument still needs
// its own name, so only whole parameters can be replaced.
fn whole_parameter(sig: ty::FnSig<'_>, index: u32) -> bool {
    let is = |t: Ty<'_>| matches!(t.kind(), ty::Param(p) if p.index == index);
    let within = |t: Ty<'_>| t.walk().filter_map(|arg| arg.as_type()).any(is);
    sig.inputs().iter().any(|&t| is(t))
        && sig.inputs().iter().all(|&t| is(t) || !within(t))
        && !within(sig.output())
}

fn callable_parameter<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    index: u32,
) -> bool {
    whole_parameter(sig, index)
        || (!sig.output().walk().filter_map(|arg| arg.as_type()).any(
            |t| matches!(t.kind(), ty::Param(p) if p.index == index),
        ) && invokes_param(tcx, body, index))
}

fn invokes_param<'a>(tcx: TyCtxt<'a>, body: &hir::Body<'a>, index: u32) -> bool {
    struct Scan<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        index: u32,
        found: bool,
    }
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Scan<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if let hir::ExprKind::Call(fun, args) = expr.kind {
                if let ty::Param(param) = self.check.expr_ty(fun).peel_refs().kind()
                    && param.index == self.index
                {
                    self.found = true;
                }
                let constructor = matches!(
                    self.check.expr_ty(fun).kind(),
                    ty::FnDef(callee, _) if matches!(self.tcx.def_kind(*callee), DefKind::Ctor(..))
                );
                self.found |= !constructor
                    && args.iter().any(|arg| {
                        matches!(
                            self.check.expr_ty_adjusted(arg).peel_refs().kind(),
                            ty::Param(param) if param.index == self.index
                        )
                    });
            }
            if let hir::ExprKind::MethodCall(_, _, args, _) = expr.kind {
                self.found |= args.iter().any(|arg| {
                    matches!(
                        self.check.expr_ty_adjusted(arg).peel_refs().kind(),
                        ty::Param(param) if param.index == self.index
                    )
                });
            }
            if let hir::ExprKind::Closure(closure) = expr.kind {
                let body = self.tcx.hir_body(closure.body);
                let check = self.tcx.typeck_body(closure.body);
                let mut nested = Scan {
                    tcx: self.tcx,
                    check,
                    index: self.index,
                    found: false,
                };
                hir::intravisit::Visitor::visit_expr(&mut nested, body.value);
                self.found |= nested.found;
            }
            hir::intravisit::walk_expr(self, expr);
        }
    }
    let check = tcx.typeck_body(body.id());
    let mut scan = Scan {
        tcx,
        check,
        index,
        found: false,
    };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    scan.found
}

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

// Both the bound scan and the operator lowering must agree on which
// Option<&H> payloads may be represented by value in Blood.
pub(crate) fn option_ref_copy_param<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    ty: Ty<'tcx>,
) -> Option<Ty<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if tcx.is_lang_item(def.did(), crate::LangItem::Option)
        && let ty::Ref(_, inner, hir::Mutability::Not) = *args.type_at(0).kind()
        && matches!(inner.kind(), ty::Param(_))
        && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, owner), inner)
    {
        return Some(inner);
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct NestedConstant {
    first: DefId,
    second: DefId,
    owner: DefId,
}

#[derive(Default)]
struct TraitUses {
    // Native comparisons need Blood Ord + Eq, while calls to Rust Ord
    // methods need a dispatch witness for the actual operation.
    comparisons: HashSet<u32>,
    iterator_cursors: HashSet<u32>,
    direct: HashSet<(DefId, u32)>,
    nested: HashSet<(NestedConstant, u32)>,
}

struct TraitUseScan<'a, 'tcx> {
    comparisons: HashSet<u32>,
    iterator_cursors: HashSet<u32>,
    tcx: TyCtxt<'tcx>,
    check: &'a TypeckResults<'tcx>,
    owner: DefId,
    uses: HashSet<(DefId, u32)>,
    nested_constants: HashSet<(NestedConstant, u32)>,
    edges: Vec<(u32, DefId, u32)>,
    all_trait_impls: &'a HashMap<DefId, Vec<DefId>>,
}

impl<'tcx> TraitUseScan<'_, 'tcx> {
    fn record(&mut self, self_ty: ty::Ty<'_>, method_trait: DefId) {
        let peeled = self_ty.peel_refs();
        if crate::types::is_std_iter_fuse(self.tcx, peeled)
            && self
                .tcx
                .is_lang_item(method_trait, crate::LangItem::Iterator)
            && let ty::Adt(_, args) = peeled.kind()
            && let ty::Param(param) = args.type_at(0).peel_refs().kind()
        {
            self.uses.insert((method_trait, param.index));
        }
        match peeled.kind() {
            ty::Param(param) => {
                self.uses.insert((method_trait, param.index));
            }
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind() =>
            {
                let owner = self.tcx.parent(assoc);
                if self.tcx.def_kind(owner) == DefKind::Trait {
                    self.uses.insert((owner, param.index));
                }
            }
            _ => (),
        }
    }

    fn record_nested_constant(&mut self, receiver: Ty<'tcx>, owner: DefId) {
        if let ty::Alias(_, outer) = receiver.kind()
            && let ty::AliasTyKind::Projection { def_id: second } = outer.kind
            && outer.args.len() == 1
            && let ty::Alias(_, inner) = outer.args.type_at(0).kind()
            && let ty::AliasTyKind::Projection { def_id: first } = inner.kind
            && inner.args.len() == 1
            && let ty::Param(param) = inner.args.type_at(0).kind()
        {
            self.record(outer.args.type_at(0), self.tcx.parent(second));
            let path = NestedConstant {
                first,
                second,
                owner,
            };
            self.nested_constants.insert((path, param.index));
        }
    }

    fn native_comparison(&self, tr: DefId, ty: ty::Ty<'_>) -> Option<DefId> {
        let ty::Param(param) = ty.peel_refs().kind() else {
            return None;
        };
        let path = self.tcx.def_path_str(tr);
        let wanted = match path.as_str() {
            "core::cmp::PartialEq" | "std::cmp::PartialEq" => [rustc_span::sym::Ord].as_slice(),
            "core::cmp::PartialOrd"
            | "std::cmp::PartialOrd"
            | "core::cmp::Ord"
            | "std::cmp::Ord" => [rustc_span::sym::Ord].as_slice(),
            _ => return None,
        };
        self.tcx
            .param_env(self.owner)
            .caller_bounds()
            .find_map(|clause| {
                let bound = clause.as_trait_clause()?;
                let bound_tr = bound.skip_binder();
                (matches!(bound_tr.self_ty().kind(), ty::Param(p) if p.index == param.index)
                    && wanted
                        .iter()
                        .any(|item| self.tcx.is_diagnostic_item(*item, bound_tr.def_id())))
                .then(|| bound_tr.def_id())
            })
    }

    fn forward_edges(
        &mut self,
        method: DefId,
        args: ty::GenericArgsRef<'tcx>,
        trait_contract: bool,
    ) {
        let mut resolved_instance = false;
        let (target, args) = if self.tcx.trait_of_assoc(method).is_some() {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.owner);
            match ty::Instance::try_resolve(self.tcx, env, method, args) {
                Ok(Some(instance)) => {
                    resolved_instance = true;
                    (instance.def_id(), instance.args)
                }
                _ => (method, args),
            }
        } else {
            (method, args)
        };
        // An unresolved trait method is dynamically supplied by the caller:
        // its default body is not the callee at this edge, so requirements of
        // that body must not become requirements of the caller. Propagate only
        // through inherent or impl bodies, or an instance rustc could resolve.
        // A default method no local impl overrides always runs the default
        // body for every implementor of this crate, so its requirements do
        // propagate exactly like an inherent body.
        let target_generics = self.tcx.generics_of(target);
        let target_own_generics = target_generics.own_params.iter().any(|param| {
            matches!(
                param.kind,
                ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
            )
        });
        let default_always = target_own_generics
            && self
                .tcx
                .trait_of_assoc(target)
                .is_some_and(|tr| tr.is_local())
            && self.tcx.defaultness(target).has_value()
            && self
                .all_trait_impls
                .get(&self.tcx.trait_of_assoc(target).unwrap())
                .into_iter()
                .flatten()
                .all(|&imp| {
                    !self
                        .tcx
                        .impl_item_implementor_ids(imp)
                        .contains_key(&target)
                });
        let propagates_body = resolved_instance
            || self.tcx.trait_of_assoc(target).is_none()
            || self.tcx.impl_of_assoc(target).is_some()
            || default_always;
        let generics = self.tcx.generics_of(target);
        let type_params: Vec<u32> = (0..generics.count())
            .filter_map(|index| {
                let param = generics.param_at(index, self.tcx);
                matches!(param.kind, ty::GenericParamDefKind::Type { .. }).then_some(param.index)
            })
            .collect();
        let mut exact = HashMap::new();
        for (type_index, ty) in args.types().enumerate() {
            if let (ty::Param(caller_param), Some(&callee_param)) =
                (ty.peel_refs().kind(), type_params.get(type_index))
            {
                exact.insert(callee_param, caller_param.index);
                if propagates_body {
                    self.edges.push((caller_param.index, target, callee_param));
                }
            }
        }
        // External MIR may project associated types or dispatch through
        // Rust Ord. Forward contracts only for the same type parameter.
        if !target.is_local() && propagates_body && self.tcx.trait_of_assoc(method).is_none() {
            for clause in self.tcx.param_env(target).caller_bounds() {
                let Some(bound) = clause.as_trait_clause() else {
                    continue;
                };
                let tr = bound.skip_binder();
                let ty::Param(callee_param) = tr.self_ty().kind() else {
                    continue;
                };
                let Some(&caller_param) = exact.get(&callee_param.index) else {
                    continue;
                };
                if (self.tcx.is_diagnostic_item(rustc_span::sym::Ord, tr.def_id())
                    || self.tcx.associated_items(tr.def_id()).in_definition_order()
                        .any(|item| matches!(item.kind, ty::AssocKind::Type { .. })))
                    && representable_needed_trait(self.tcx, tr.trait_ref, callee_param.index)
                {
                    self.uses.insert((tr.def_id(), caller_param));
                }
            }
        }
        // Fully-qualified trait functions have no statically selected body in
        // a generic caller. Preserve the callee contract visible at that edge;
        // method-call syntax, by contrast, only needs the operation witness and
        // fixed-point requirements of a resolvable body.
        let contract_edge = trait_contract
            && self.tcx.trait_of_assoc(target).is_some()
            && self.tcx.impl_of_assoc(target).is_none();
        if contract_edge {
            for clause in self.tcx.param_env(target).caller_bounds() {
                let Some(bound) = clause.as_trait_clause() else {
                    continue;
                };
                let tr = bound.skip_binder();
                let ty::Param(callee_param) = tr.self_ty().kind() else {
                    continue;
                };
                let Some(&caller_param) = exact.get(&callee_param.index) else {
                    continue;
                };
                // A Clone supertrait is not an operation of this method; only a
                // `where Self: Clone` of its own, as on Iterator::cycle, is.
                let inherited_clone = self.tcx.is_lang_item(tr.def_id(), crate::LangItem::Clone)
                    && !self
                        .tcx
                        .explicit_clauses_of(target)
                        .clauses
                        .iter()
                        .any(|(own, _)| {
                            own.as_trait_clause()
                                .is_some_and(|own| own.def_id() == tr.def_id())
                        });
                if !inherited_clone
                    && representable_needed_trait(self.tcx, tr.trait_ref, callee_param.index)
                {
                    self.uses.insert((tr.def_id(), caller_param));
                }
            }
        }
    }
}

impl<'tcx> hir::intravisit::Visitor<'tcx> for TraitUseScan<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        // An overloaded deref adjustment is a use of the Deref witness even
        // when the method eventually resolved on the slice is inherent. The
        // witness requirement must therefore participate in the normal
        // signature propagation like any other trait operation.
        let mut source = self.check.expr_ty(expr);
        for adjustment in self.check.expr_adjustments(expr) {
            if matches!(
                adjustment.kind,
                rustc_middle::ty::adjustment::Adjust::Deref(
                    rustc_middle::ty::adjustment::DerefAdjustKind::Overloaded(_)
                )
            ) && let ty::Param(param) = source.peel_refs().kind()
                && let Some(deref) = self.tcx.lang_items().deref_trait()
            {
                self.uses.insert((deref, param.index));
            }
            source = adjustment.target;
        }
        if let hir::ExprKind::Closure(closure) = expr.kind {
            let body = self.tcx.hir_body(closure.body);
            let check = self.tcx.typeck(closure.def_id);
            let mut nested = TraitUseScan {
                comparisons: HashSet::new(),
                iterator_cursors: HashSet::new(),
                tcx: self.tcx,
                check,
                owner: self.owner,
                uses: HashSet::new(),
                nested_constants: HashSet::new(),
                edges: Vec::new(),
                all_trait_impls: self.all_trait_impls,
            };
            hir::intravisit::Visitor::visit_expr(&mut nested, body.value);
            self.comparisons.extend(nested.comparisons);
            self.iterator_cursors.extend(nested.iterator_cursors);
            self.uses.extend(nested.uses);
            self.nested_constants.extend(nested.nested_constants);
            self.edges.extend(nested.edges);
            return;
        }
        match expr.kind {
            hir::ExprKind::MethodCall(_, receiver, args, _) => {
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    && let Some(tr) = self.tcx.trait_of_assoc(method)
                {
                    let ty = self.check.expr_ty(receiver);
                    if self.tcx.is_lang_item(method, crate::LangItem::IteratorNext)
                        && let ty::Param(param) = ty.peel_refs().kind()
                    {
                        self.iterator_cursors.insert(param.index);
                    }
                    let native_comparison = self.native_comparison(tr, ty);
                    if native_comparison.is_some() {
                        if let ty::Param(param) = ty.peel_refs().kind() {
                            self.comparisons.insert(param.index);
                        }
                    } else {
                        self.record(ty, tr);
                    }
                    if self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
                        && matches!(
                            self.tcx.item_name(method).as_str(),
                            "min_by_key" | "max_by_key"
                        )
                        && let [callback] = args
                    {
                        let key = match *self.check.expr_ty(callback).kind() {
                            ty::Closure(_, parts) => {
                                Some(parts.as_closure().sig().skip_binder().output())
                            }
                            _ => None,
                        };
                        if let Some(key) = key
                            && let ty::Param(param) = key.peel_refs().kind()
                        {
                            // The terminal compares cached keys even though no
                            // comparison appears syntactically in the caller.
                            self.comparisons.insert(param.index);
                        }
                    }
                    if self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
                        && self.tcx.item_name(method).as_str() == "cycle"
                        && let ty::Param(param) = ty.peel_refs().kind()
                        && let Some(clone) = self.tcx.lang_items().clone_trait()
                    {
                        self.uses.insert((clone, param.index));
                    }
                }
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id) {
                    let input = self.check.expr_ty(receiver).peel_refs();
                    let output = self.check.expr_ty(expr);
                    let sequence_element = match input.kind() {
                        ty::Slice(element) => Some(*element),
                        ty::Adt(def, args) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                            Some(args.type_at(0))
                        }
                        _ => None,
                    };
                    let copy_method = !method.is_local()
                        && self.tcx.crate_name(method.krate).as_str() == "alloc"
                        && matches!(self.tcx.item_name(method).as_str(), "to_vec" | "to_owned");
                    let clone_method = self.tcx.trait_of_assoc(method).is_some_and(|tr| {
                        self.tcx.is_lang_item(tr, crate::LangItem::Clone)
                    }) && self.tcx.item_name(method).as_str() == "clone";
                    if (copy_method || clone_method)
                        && let Some(element) = sequence_element
                        && let ty::Param(param) = element.kind()
                        && output.ty_adt_def().is_some_and(|d| {
                            self.tcx.is_diagnostic_item(rustc_span::sym::Vec, d.did())
                        })
                        && let Some(clone) = self.tcx.lang_items().clone_trait()
                    {
                        self.uses.insert((clone, param.index));
                    }
                    self.forward_edges(method, self.check.node_args(expr.hir_id), false);
                }
            }
            hir::ExprKind::Index(base, _, _) => {
                if let Some(deref) = self.tcx.lang_items().deref_trait()
                    && let ty::Param(param) = self.check.expr_ty(base).peel_refs().kind()
                    && self.check.expr_adjustments(base).iter().any(|adjustment| {
                        matches!(
                            adjustment.kind,
                            rustc_middle::ty::adjustment::Adjust::Deref(
                                rustc_middle::ty::adjustment::DerefAdjustKind::Overloaded(_)
                            )
                        )
                    })
                {
                    self.uses.insert((deref, param.index));
                }
            }
            hir::ExprKind::Unary(_, operand) => {
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    && let Some(tr) = self.tcx.trait_of_assoc(method)
                {
                    self.record(self.check.expr_ty(operand), tr);
                }
            }
            hir::ExprKind::Binary(_, left, right) | hir::ExprKind::AssignOp(_, left, right) => {
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    && let Some(tr) = self.tcx.trait_of_assoc(method)
                {
                    let ty = self.check.expr_ty(left);
                    // Option<&H> forwards equality to H through two library
                    // impls. The generic function needs the payload witness.
                    if self.tcx.is_lang_item(tr, crate::LangItem::PartialEq)
                        && ty == self.check.expr_ty(right)
                        && let Some(inner) = option_ref_copy_param(self.tcx, self.owner, ty)
                    {
                        self.record(inner, tr);
                    } else if self.native_comparison(tr, ty).is_some() {
                        if let ty::Param(param) = ty.peel_refs().kind() {
                            self.comparisons.insert(param.index);
                        }
                    } else {
                        self.record(ty, tr);
                    }
                }
            }
            hir::ExprKind::Call(fun, _) => {
                if let ty::FnDef(method, args) = *self.check.expr_ty(fun).kind() {
                    if self.tcx.crate_name(method.krate).as_str() == "core"
                        && self
                            .tcx
                            .opt_item_name(method)
                            .is_some_and(|n| n.as_str() == "new_lower_hex")
                        && self.tcx.def_path_str(method).contains("fmt::rt::Argument")
                        && let Some(ty) = args.skip_binder().types().next()
                        && ty.has_non_region_param()
                        && matches!(ty.kind(), ty::Adt(..))
                        && let Some(fmt) = lower_hex_fmt(self.tcx)
                    {
                        self.forward_edges(fmt, self.tcx.mk_args(&[ty.into()]), false);
                    }
                    if let Some(tr) = self.tcx.trait_of_assoc(method)
                        && let Some(self_ty) =
                            args.skip_binder().iter().find_map(|arg| arg.as_type())
                    {
                        if self.tcx.is_lang_item(method, crate::LangItem::IteratorNext)
                            && let ty::Param(param) = self_ty.peel_refs().kind()
                            // A for loop's implicit next belongs to the loop
                            // lowering, which can consume a stream directly.
                            && !matches!(self.tcx.parent_hir_node(expr.hir_id),
                                hir::Node::Expr(parent)
                                    if matches!(parent.kind, hir::ExprKind::Match(_, _, hir::MatchSource::ForLoopDesugar)))
                        {
                            self.iterator_cursors.insert(param.index);
                        }
                        self.record(self_ty, tr);
                    }
                    self.forward_edges(method, args.skip_binder(), true);
                }
            }
            hir::ExprKind::Path(ref path) => {
                if let ty::FnDef(method, args) = *self.check.expr_ty(expr).kind()
                    && let Some(tr) = self.tcx.trait_of_assoc(method)
                    && let Some(self_ty) = args.skip_binder().iter().find_map(|arg| arg.as_type())
                {
                    self.record(self_ty, tr);
                }
                if let Res::Def(DefKind::AssocConst, id) = self.check.qpath_res(path, expr.hir_id) {
                    let args = self.check.node_args(expr.hir_id);
                    if let Some(tr) = self.tcx.trait_of_assoc(id) {
                        if let Some(self_ty) = args.iter().find_map(|arg| arg.as_type()) {
                            self.record(self_ty, tr);
                            if args.len() == 1
                                && self
                                    .tcx
                                    .type_of(id)
                                    .instantiate_identity()
                                    .skip_normalization()
                                    == self.tcx.types.self_param
                            {
                                self.record_nested_constant(self_ty, tr);
                            }
                        }
                    } else if args.has_non_region_param()
                        && let Ok(value) = crate::lower::ConstantExpr::new(self.tcx, id, args)
                    {
                        value.visit_bounds(&mut |ty, tr| self.record(ty, tr));
                    }
                }
            }
            _ => (),
        }
        hir::intravisit::walk_expr(self, expr);
    }
}

fn marker_or_auto_trait(tcx: TyCtxt<'_>, owner: DefId) -> bool {
    let path = tcx.def_path_str(owner);
    path.starts_with("core::marker::")
        || path.starts_with("std::marker::")
        || tcx.trait_is_auto(owner)
}

fn representable_needed_trait(tcx: TyCtxt<'_>, tr: ty::TraitRef<'_>, param_index: u32) -> bool {
    let owner = tr.def_id;
    !marker_or_auto_trait(tcx, owner)
        && !tcx.is_diagnostic_item(rustc_span::sym::Debug, owner)
        && matches!(tr.self_ty().kind(), ty::Param(p) if p.index == param_index)
        && !tr.args.iter().skip(1).any(|arg| match arg.as_type() {
            Some(ty) => {
                ty.has_non_region_param()
                    && !matches!(ty.kind(), ty::Param(p) if p.index == param_index)
            }
            None => arg.as_region().is_none(),
        })
        && tcx.fn_trait_kind_from_def_id(owner).is_none()
}

fn representable_caller_trait(tcx: TyCtxt<'_>, tr: ty::TraitRef<'_>) -> bool {
    let ty::Param(param) = tr.self_ty().kind() else {
        return false;
    };
    representable_needed_trait(tcx, tr, param.index)
}

fn needed_trait_uses<'tcx>(
    tcx: TyCtxt<'tcx>,
    ids: &[DefId],
    all_trait_impls: &HashMap<DefId, Vec<DefId>>,
) -> HashMap<DefId, TraitUses> {
    let mut scans = HashMap::new();
    let mut edges: HashMap<DefId, Vec<(u32, DefId, u32)>> = HashMap::new();
    for &id in ids {
        if !id.is_local() {
            continue;
        }
        let body = tcx.hir_body_owned_by(id.expect_local());
        let check = tcx.typeck(body.id().hir_id.owner.def_id);
        let mut scan = TraitUseScan {
            comparisons: HashSet::new(),
            iterator_cursors: HashSet::new(),
            tcx,
            check,
            owner: id,
            uses: HashSet::new(),
            nested_constants: HashSet::new(),
            edges: Vec::new(),
            all_trait_impls,
        };
        hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
        let sig = tcx
            .liberate_late_bound_regions(id, tcx.fn_sig(id).instantiate_identity().skip_norm_wip());
        for ty in sig.inputs_and_output.iter() {
            for part in ty.walk().filter_map(|arg| arg.as_type()) {
                if let ty::Alias(_, alias) = part.kind()
                    && let ty::AliasTyKind::Projection { def_id } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind()
                {
                    scan.uses.insert((tcx.parent(def_id), param.index));
                }
            }
        }
        // Include projections in the signatures of callable parameters.
        // A closure stored inside an adaptor retains its own generic type and
        // does not impose a new witness requirement on the constructor.
        for clause in tcx.param_env(id).caller_bounds() {
            let (receiver, signature_ty) = if let Some(bound) = clause.as_trait_clause()
                && let bound = bound.skip_binder()
                && tcx.fn_trait_kind_from_def_id(bound.def_id()).is_some()
            {
                (bound.self_ty(), bound.trait_ref.args.type_at(1))
            } else if let Some(bound) = clause.as_projection_clause()
                && let bound = bound.skip_binder()
                && tcx.is_lang_item(tcx.parent(bound.def_id()), crate::LangItem::FnOnce)
                && let Some(result) = bound.term.as_type()
            {
                (bound.projection_term.self_ty(), result)
            } else {
                continue;
            };
            let ty::Param(callback) = receiver.kind() else {
                continue;
            };
            if !callable_parameter(tcx, body, sig, callback.index) {
                continue;
            }
            for part in signature_ty.walk().filter_map(|arg| arg.as_type()) {
                if let ty::Alias(_, alias) = part.kind()
                    && let ty::AliasTyKind::Projection { def_id } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind()
                {
                    scan.uses.insert((tcx.parent(def_id), param.index));
                }
            }
        }
        scans.insert(
            id,
            TraitUses {
                comparisons: scan.comparisons,
                iterator_cursors: scan.iterator_cursors,
                direct: scan.uses,
                nested: scan.nested_constants,
            },
        );
        edges.insert(id, scan.edges);
    }
    let mut needed = scans;
    loop {
        let mut changed = false;
        for (&caller, caller_edges) in &edges {
            let mut additions = TraitUses::default();
            for &(caller_param, callee, callee_param) in caller_edges {
                let Some(requirements) = needed.get(&callee) else {
                    continue;
                };
                if requirements.iterator_cursors.contains(&callee_param) {
                    additions.iterator_cursors.insert(caller_param);
                }
                if requirements.comparisons.contains(&callee_param) {
                    additions.comparisons.insert(caller_param);
                }
                for &(tr, index) in &requirements.direct {
                    if index == callee_param {
                        additions.direct.insert((tr, caller_param));
                    }
                }
                for &(path, index) in &requirements.nested {
                    if index == callee_param {
                        additions.nested.insert((path, caller_param));
                    }
                }
            }
            let entry = needed.entry(caller).or_default();
            for index in additions.iterator_cursors {
                changed |= entry.iterator_cursors.insert(index);
            }
            for index in additions.comparisons {
                changed |= entry.comparisons.insert(index);
            }
            for addition in additions.direct {
                changed |= entry.direct.insert(addition);
            }
            for addition in additions.nested {
                changed |= entry.nested.insert(addition);
            }
        }
        if !changed {
            return needed;
        }
    }
}

fn same_projection<'tcx>(ty: Ty<'tcx>, item: DefId, param: &ty::GenericParamDef) -> bool {
    matches!(ty.kind(), ty::Alias(_, alias)
        if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == item)
            && matches!(alias.args.type_at(0).kind(), ty::Param(p) if p.index == param.index))
}

fn push_generic_declaration(generics: &mut Vec<String>, declaration: String) {
    fn name_of(declaration: &str) -> &str {
        declaration.split(':').next().unwrap_or(declaration).trim()
    }
    let name = name_of(&declaration);
    let Some(position) = generics.iter().position(|old| name_of(old) == name) else {
        generics.push(declaration);
        return;
    };
    let old = generics[position].clone();
    let Some((_, old_bounds)) = old.split_once(':') else {
        generics[position] = declaration;
        return;
    };
    let Some((_, new_bounds)) = declaration.split_once(':') else {
        return;
    };
    let mut bounds: Vec<&str> = old_bounds.split('+').map(str::trim).collect();
    for bound in new_bounds.split('+').map(str::trim) {
        if !bounds.contains(&bound) {
            bounds.push(bound);
        }
    }
    generics[position] = format!("{name}: {}", bounds.join(" + "));
}

fn normalize_param_projection<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
    param: &ty::GenericParamDef,
    item: DefId,
) -> Option<ty::Ty<'tcx>> {
    let owner = tcx.parent(item);
    if tcx.generics_of(owner).count() != 1 {
        return None;
    }
    let implementor = ty::Ty::new_param(tcx, param.index, param.name);
    let args = tcx.mk_args(&[implementor.into()]);
    let alias = ty::Ty::new_projection_from_args(tcx, ty::IsRigid::No, item, args);
    tcx.try_normalize_erasing_regions(
        ty::TypingEnv::post_analysis(tcx, id),
        ty::Unnormalized::new_wip(alias),
    )
    .ok()
}

// Bounds declared on an associated type are part of the Rust witness. Blood
// has no associated types, so they become bounds on the synthetic type
// parameter that stands for the projection.
fn projection_item_bounds<'tcx>(
    types: &crate::types::Types<'tcx>,
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    concrete: &HashMap<DefId, String>,
    param: &ty::GenericParamDef,
    item: DefId,
) -> Vec<(Option<DefId>, String)> {
    let identity = ty::GenericArgs::identity_for_item(tcx, item);
    if identity.len() != 1 {
        return Vec::new();
    }
    let implementor = Ty::new_param(tcx, param.index, param.name);
    let args = tcx.mk_args(&[implementor.into()]);
    let clauses: Vec<_> = tcx
        .explicit_item_bounds(item)
        .iter_instantiated_copied(tcx, args)
        .map(|clause| clause.skip_norm_wip().0)
        .collect();
    let mut result = Vec::new();
    for clause in &clauses {
        let Some(bound) = clause.as_trait_clause() else {
            continue;
        };
        let bound = bound.skip_binder();
        if !same_projection(bound.self_ty(), item, param) {
            continue;
        }
        let nested = bound.def_id();
        if crate::types::copy_bound(tcx, nested) {
            result.push((None, "Copy".into()));
            continue;
        }
        if marker_or_auto_trait(tcx, nested)
            || tcx.is_diagnostic_item(rustc_span::sym::Ord, nested)
            || tcx.is_diagnostic_item(rustc_span::sym::Debug, nested)
        {
            continue;
        }
        if tcx.generics_of(nested).count() > 1 {
            continue;
        }
        let mut arguments = Vec::new();
        let mut complete = true;
        for assoc in associated_types(tcx, nested) {
            let mut mapped = None;
            for clause in &clauses {
                let Some(equality) = clause.as_projection_clause() else {
                    continue;
                };
                let equality = equality.skip_binder();
                if equality.def_id() != assoc
                    || !same_projection(equality.projection_term.self_ty(), item, param)
                {
                    continue;
                }
                let Some(term) = equality.term.as_type() else {
                    continue;
                };
                mapped = if let ty::Alias(_, alias) = term.kind()
                    && let ty::AliasTyKind::Projection { def_id: term_item } = alias.kind
                    && let ty::Param(owner_param) = alias.args.type_at(0).kind()
                {
                    if owner_param.index == param.index && tcx.parent(term_item) == owner {
                        concrete.get(&term_item).cloned().or_else(|| {
                            Some(projection_name(
                                tcx,
                                projection_owner_name(owner_param.name, owner_param.index),
                                term_item,
                            ))
                        })
                    } else {
                        Some(projection_name(
                            tcx,
                            projection_owner_name(owner_param.name, owner_param.index),
                            term_item,
                        ))
                    }
                } else if !term.has_aliases() {
                    types.blood(term).ok()
                } else {
                    None
                };
                break;
            }
            if let Some(mapped) = mapped {
                arguments.push(mapped);
            } else {
                complete = false;
                break;
            }
        }
        if complete {
            let name = trait_name(tcx, nested);
            let text = if arguments.is_empty() {
                name
            } else {
                format!("{}<{}>", name, arguments.join(", "))
            };
            result.push((Some(nested), text));
        }
    }
    result
}

fn uses_trait_projection<'tcx>(
    tcx: TyCtxt<'tcx>,
    ty: ty::Ty<'tcx>,
    owner: DefId,
    param_index: u32,
) -> bool {
    fn visit<'tcx>(
        tcx: TyCtxt<'tcx>,
        ty: ty::Ty<'tcx>,
        owner: DefId,
        param_index: u32,
        seen: &mut HashSet<DefId>,
    ) -> bool {
        let ty = ty.peel_refs();
        for part in ty.walk().filter_map(|arg| arg.as_type()) {
            if let ty::Alias(_, alias) = part.kind()
                && let ty::AliasTyKind::Projection { def_id } = alias.kind
                && tcx.parent(def_id) == owner
                && matches!(alias.args.type_at(0).kind(), ty::Param(param) if param.index == param_index)
            {
                return true;
            }
        }
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        if !def.did().is_local() || !seen.insert(def.did()) {
            return false;
        }
        for field in def.all_fields() {
            let field_ty = tcx
                .type_of(field.did)
                .instantiate(tcx, args)
                .skip_normalization();
            if visit(tcx, field_ty, owner, param_index, seen) {
                return true;
            }
        }
        false
    }
    visit(tcx, ty, owner, param_index, &mut HashSet::new())
}

// Convert a propagated requirement argument structurally for parameters
// and their projections: the projection registry in Types is scoped to the
// signature being built and cannot be trusted after lowering.
fn propagation_type_string<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    arg_ty: Ty<'tcx>,
) -> Result<String, ()> {
    match arg_ty.kind() {
        ty::Param(param) => Ok(type_param_name(param.name, param.index)),
        ty::Alias(_, alias)
            if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                && let ty::Param(owner_param) = alias.args.type_at(0).kind() =>
        {
            Ok(projection_name(
                tcx,
                projection_owner_name(owner_param.name, owner_param.index),
                assoc,
            ))
        }
        _ => types.signature_type(arg_ty).map_err(|_| ()),
    }
}

fn ensure_generic_bound(generics: &mut Vec<String>, name: &str, bound: &str) {
    for declaration in generics.iter_mut() {
        let head = declaration.split(':').next().unwrap_or("").trim();
        if head != name {
            continue;
        }
        if declaration.split(':').nth(1).is_none() {
            *declaration = format!("{name}: {bound}");
        } else {
            let existing = declaration
                .split_once(':')
                .map(|(_, bounds)| bounds)
                .unwrap_or("");
            if !existing.split(" + ").any(|part| part.trim() == bound) {
                declaration.push_str(" + ");
                declaration.push_str(bound);
            }
        }
        return;
    }
    generics.push(format!("{name}: {bound}"));
}

// An unused borrow has no observable data and never runs the referent's
// destructor. Reject closures here, as a nested body can capture a binding.
fn unused_borrow<'tcx>(
    body: &'tcx hir::Body<'tcx>,
    pat: &hir::Pat<'tcx>,
    ty: Ty<'tcx>,
) -> bool {
    use hir::intravisit::{self, Visitor};
    if !matches!(ty.kind(), ty::Ref(_, inner, _) if inner.is_adt() || inner.is_trait()) {
        return false;
    }
    let binding = match pat.kind {
        PatKind::Wild => return true,
        PatKind::Binding(hir::BindingMode::NONE, id, _, None) => id,
        _ => return false,
    };
    struct Scan {
        binding: hir::HirId,
        used: bool,
    }
    impl<'tcx> Visitor<'tcx> for Scan {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            match expr.kind {
                hir::ExprKind::Closure(..) => self.used = true,
                hir::ExprKind::Path(hir::QPath::Resolved(_, path))
                    if path.res == Res::Local(self.binding) => self.used = true,
                _ => intravisit::walk_expr(self, expr),
            }
        }
    }
    let mut scan = Scan { binding, used: false };
    scan.visit_expr(body.value);
    !scan.used
}

fn direct_tail<'a, 'tcx>(expr: &'a hir::Expr<'tcx>) -> Option<&'a hir::Expr<'tcx>> {
    let hir::ExprKind::Block(block, _) = expr.kind else {
        return None;
    };
    if !block.stmts.is_empty() {
        return None;
    }
    let mut tail = block.expr?;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = tail.kind {
        tail = inner;
    }
    Some(tail)
}

fn loan_path_local<'tcx>(
    check: &TypeckResults<'tcx>,
    expr: &hir::Expr<'tcx>,
) -> Option<hir::HirId> {
    let mut cursor = expr;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = cursor.kind {
        cursor = inner;
    }
    let hir::ExprKind::Path(ref path) = cursor.kind else {
        return None;
    };
    match check.qpath_res(path, cursor.hir_id) {
        Res::Local(id) => Some(id),
        _ => None,
    }
}

fn loan_field_path<'tcx>(
    check: &TypeckResults<'tcx>,
    expr: &hir::Expr<'tcx>,
    root: hir::HirId,
) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    let mut cursor = expr;
    loop {
        while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        if loan_path_local(check, cursor) == Some(root) {
            fields.reverse();
            return Some(fields);
        }
        match cursor.kind {
            hir::ExprKind::Field(base, field) => {
                fields.push(ident(field));
                cursor = base;
            }
            hir::ExprKind::Unary(hir::UnOp::Deref, base) => {
                cursor = base;
            }
            _ => return None,
        }
    }
}

fn loan_option_none<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &hir::Expr<'tcx>,
) -> bool {
    let mut cursor = expr;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = cursor.kind {
        cursor = inner;
    }
    let hir::ExprKind::Path(ref path) = cursor.kind else {
        return false;
    };
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, cursor.hir_id) else {
        return false;
    };
    tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionNone)
}

fn loan_some_binding<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    arm: &hir::Arm<'tcx>,
) -> Option<(String, hir::HirId)> {
    if arm.guard.is_some() {
        return None;
    }
    let PatKind::TupleStruct(ref path, [inner], dots) = arm.pat.kind else {
        return None;
    };
    if dots.as_opt_usize().is_some() {
        return None;
    }
    let PatKind::Binding(_, key, _, None) = inner.kind else {
        return None;
    };
    if !matches!(
        check.node_type(key).kind(),
        ty::Ref(_, _, hir::Mutability::Mut)
    ) {
        return None;
    }
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, arm.pat.hir_id) else {
        return None;
    };
    let variant_did = tcx.parent(ctor);
    if tcx.def_kind(variant_did) != DefKind::Variant {
        return None;
    }
    let enum_did = tcx.parent(variant_did);
    let ty::Adt(enum_def, _) = tcx
        .type_of(enum_did)
        .instantiate_identity()
        .skip_normalization()
        .kind()
    else {
        return None;
    };
    let variant = enum_def
        .variants()
        .iter()
        .find(|variant| variant.def_id == variant_did)?;
    if variant.fields.len() != 1
        || variant
            .fields
            .iter()
            .next()?
            .name
            .as_str()
            .parse::<u32>()
            .is_err()
    {
        return None;
    }
    let mut body = arm.body;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = body.kind {
        body = inner;
    }
    let hir::ExprKind::Call(fun, [arg]) = body.kind else {
        return None;
    };
    let hir::ExprKind::Path(ref some_path) = fun.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), some_ctor) = check.qpath_res(some_path, fun.hir_id) else {
        return None;
    };
    if !tcx.is_lang_item(tcx.parent(some_ctor), crate::LangItem::OptionSome) {
        return None;
    }
    if loan_path_local(check, arg) != Some(key) {
        return None;
    }
    Some((ident(tcx.item_name(variant_did)), key))
}

fn indexed_loan_tail(tail: &hir::Expr<'_>) -> bool {
    use hir::ExprKind as E;
    match tail.kind {
        E::Match(_, arms, hir::MatchSource::Normal) => {
            arms.iter().any(|arm| indexed_loan_tail(arm.body))
        }
        E::Call(_, [arg]) => indexed_loan_tail(arg),
        E::AddrOf(_, hir::Mutability::Mut, place) => matches!(place.kind, E::Index(..)),
        E::MethodCall(segment, lookup, [], _) => {
            segment.ident.name.as_str() == "unwrap"
                && matches!(lookup.kind, E::MethodCall(method, _, [], _)
                    if method.ident.name.as_str() == "last_mut")
        }
        E::MethodCall(segment, _, [_], _) => segment.ident.name.as_str() == "unwrap_or_else",
        _ => false,
    }
}

pub(super) fn optional_loan_field<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    tail: &'tcx hir::Expr<'tcx>,
    payload: Ty<'tcx>,
) -> Option<(&'tcx hir::Expr<'tcx>, String)> {
    let tcx = types.tcx;
    // A direct Option field can return its payload by exclusive borrow.
    // Only erase the standard Box dereference and a literal panic message.
    if let hir::ExprKind::MethodCall(_, borrowed, args, _) = tail.kind
        && let hir::ExprKind::MethodCall(_, field, [], _) = borrowed.kind
        && let hir::ExprKind::Field(base, name) = field.kind
        && let owner = check.expr_ty(base).peel_refs()
        && owner.ty_adt_def().is_some_and(|def| def.is_struct() && def.did().is_local())
        && !types.is_partial_view(owner)
        && check.expr_adjustments(base).iter().all(|adj| matches!(adj.kind,
            ty::adjustment::Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin)))
        && let ty::Adt(option, params) = *check.expr_ty(field).kind()
        && tcx.is_lang_item(option.did(), crate::LangItem::Option)
        && !payload.has_non_region_param()
        && types.snapshot_cloneable_data(payload)
    {
        let method = check.type_dependent_def_id(tail.hir_id)?;
        let borrow = check.type_dependent_def_id(borrowed.hir_id)?;
        if method.krate != option.did().krate || borrow.krate != option.did().krate
            || tcx.trait_of_assoc(method).is_some() || tcx.trait_of_assoc(borrow).is_some()
        {
            return None;
        }
        match (tcx.item_name(method).as_str(), args) {
            ("unwrap", []) => {}
            ("expect", [msg]) if matches!(msg.kind, hir::ExprKind::Lit(_)) => {}
            _ => return None,
        }
        let inner = params.type_at(0);
        match tcx.item_name(borrow).as_str() {
            "as_mut" if inner == payload => {}
            "as_deref_mut" if let ty::Adt(def, args) = *inner.kind()
                && def.is_box() && types.global_allocator(args)
                && types.erased_box(args) && args.type_at(0) == payload => {}
            _ => return None,
        }
        return Some((base, ident(name)));
    }
    None
}

fn loan_projection<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<LoanProjection<'tcx>> {
    if !key.id.is_local()
        || sig
            .inputs_and_output
            .iter()
            .any(|ty| ty.has_non_region_param())
    {
        return None;
    }
    let output = sig.output();
    let mutable_inputs = sig
        .inputs()
        .iter()
        .enumerate()
        .filter_map(|(index, input)| {
            if let ty::Ref(_, owner, hir::Mutability::Mut) = input.kind() {
                Some((index, *owner))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let [(input_index, owner)] = mutable_inputs[..] else {
        return None;
    };
    let (payload, optional) = if let ty::Ref(_, inner, hir::Mutability::Mut) = *output.kind()
        && inner == owner
        && types.is_partial_view(owner)
    {
        (owner, false)
    } else if let Some(payload) = types.mutable_loan_payload(output) {
        (payload, false)
    } else if let ty::Adt(def, args) = output.kind()
        && tcx.is_lang_item(def.did(), crate::LangItem::Option)
        && args.len() == 1
        && let Some(payload) = types.mutable_loan_payload(args.type_at(0))
    {
        (payload, true)
    } else {
        return None;
    };
    let body = tcx.hir_body_owned_by(key.id.expect_local());
    let check = tcx.typeck(body.id().hir_id.owner.def_id);
    let Some(param) = body.params.get(input_index) else {
        return None;
    };
    let PatKind::Binding(_, root, _, None) = param.pat.kind else {
        return None;
    };
    // Callers keep using their own place for a whole loan. A scalar has no
    // such place once it is passed, so its writes would be lost.
    if !optional && payload == owner && !owner.is_primitive() {
        let hir::ExprKind::Block(block, _) = body.value.kind else {
            return None;
        };
        let mut tail = block.expr?;
        while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = tail.kind {
            tail = inner;
        }
        let mut scan = HasReturn { found: false };
        hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
        // Candidate forwarding calls must also pass the resolved callee's
        // whole-loan proof during lowering, after signatures are collected.
        let forwarded = matches!(tail.kind, hir::ExprKind::MethodCall(_, receiver, _, _)
            if !types.is_partial_view(owner)
                && loan_path_local(check, receiver) == Some(root)
                && check.expr_ty_adjusted(receiver).peel_refs() == owner);
        if !scan.found && (loan_path_local(check, tail) == Some(root) || forwarded) {
            return Some(LoanProjection {
                input: input_index,
                payload,
                kind: LoanProjectionKind::Whole(tail.hir_id),
            });
        }
    }
    // Preserve the normal statement and branch lowering for lookups with
    // early returns. Lower checks the source of each returned slice.
    if let hir::ExprKind::Block(block, _) = body.value.kind
        && let Some(tail) = block.expr
        && let ty::Adt(def, _) = payload.kind()
        && def.is_struct()
        && def.did().is_local()
        && indexed_loan_tail(tail)
    {
        return Some(LoanProjection {
            input: input_index,
            payload,
            kind: LoanProjectionKind::Indexed(root),
        });
    }
    let tail = direct_tail(body.value)?;
    if !optional {
        if let Some((base, field)) = optional_loan_field(types, check, tail, payload)
            && loan_path_local(check, base) == Some(root)
            && check.expr_ty(base).peel_refs() == owner
        {
            return Some(LoanProjection {
                input: input_index,
                payload,
                kind: LoanProjectionKind::OptionalField(field),
            });
        }
        let hir::ExprKind::AddrOf(_, hir::Mutability::Mut, place) = tail.kind else {
            return None;
        };
        let fields = loan_field_path(check, place, root)?;
        if fields.is_empty() {
            return None;
        }
        return Some(LoanProjection {
            input: input_index,
            payload,
            kind: LoanProjectionKind::Field(fields),
        });
    }
    let hir::ExprKind::Match(scrutinee, arms, source) = tail.kind else {
        return None;
    };
    if !matches!(source, hir::MatchSource::Normal | hir::MatchSource::Postfix) || arms.len() != 2 {
        return None;
    }
    let mut scrutinee = scrutinee;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = scrutinee.kind {
        scrutinee = inner;
    }
    if let hir::ExprKind::Unary(hir::UnOp::Deref, inner) = scrutinee.kind {
        scrutinee = inner;
    }
    if loan_path_local(check, scrutinee) != Some(root) {
        return None;
    }
    let mut variant = None;
    let mut none = false;
    for arm in arms {
        if matches!(arm.pat.kind, PatKind::Wild) && loan_option_none(tcx, check, arm.body) {
            none = true;
        } else if let Some((name, _)) = loan_some_binding(tcx, check, arm) {
            if none {
                return None;
            }
            if variant.replace(name).is_some() {
                return None;
            }
        }
    }
    if !none {
        return None;
    }
    Some(LoanProjection {
        input: input_index,
        payload,
        kind: LoanProjectionKind::EnumVariant(variant?),
    })
}

// The host owns a concrete object and lends a handle to Blood. Erasing
// &T to &dyn Any changes only the type metadata, never the data pointer.
// Dynamic upcasts, redirects, adjusted receivers and arbitrary expressions
// need more than this single borrowed handle.
fn any_identity<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<u128> {
    use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind, PointerCoercion};
    let ty::Ref(_, erased, hir::Mutability::Not) = *sig.output().kind() else {
        return None;
    };
    if !erased.is_trait()
        || !tcx.is_diagnostic_item(
            rustc_span::Symbol::intern("Any"),
            crate::types::dynamic(erased)?,
        )
        || tcx.generics_of(id).count() != 0
    {
        return None;
    }
    let [input] = sig.inputs() else { return None };
    let ty::Ref(_, actual, hir::Mutability::Not) = *input.kind() else {
        return None;
    };
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
        return None;
    };
    let hir::ExprKind::Block(block, None) = body.value.kind else {
        return None;
    };
    let tail = block.expr?;
    let hir::ExprKind::Path(hir::QPath::Resolved(_, path)) = tail.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    if !block.stmts.is_empty()
        || path.res != Res::Local(binding)
        || !actual.is_adt()
        || !check.expr_adjustments(tail).iter().all(|adj| {
            matches!(
                adj.kind,
                Adjust::Deref(DerefAdjustKind::Builtin)
                    | Adjust::Borrow(_)
                    | Adjust::Pointer(PointerCoercion::Unsize)
            )
        })
    {
        return None;
    }
    Some(tcx.type_id_hash(actual).as_u128())
}

// A shared static unit struct needs no allocation or field snapshot. Preserve
// the static definition separately from its concrete type: distinct statics
// of a ZST may even have the same address. The slot selects the original
// Rust static within this build, and is never used as pointer equality.
fn static_object<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    output: Ty<'tcx>,
) -> Option<(String, String)> {
    use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind, PointerCoercion};
    let tcx = types.tcx;
    let ty::Ref(region, object, hir::Mutability::Not) = *output.kind() else {
        return None;
    };
    let ty::Dynamic(predicates, _) = *object.kind() else {
        return None;
    };
    let principal = predicates.principal()?.skip_binder();
    if !region.is_static() || !principal.def_id.is_local() || predicates.len() != 1 {
        return None;
    }
    let hir::ExprKind::Block(block, None) = body.value.kind else {
        return None;
    };
    if !body.params.is_empty()
        || !block
            .stmts
            .iter()
            .all(|s| matches!(s.kind, hir::StmtKind::Item(_)))
    {
        return None;
    }
    let tail = block.expr?;
    let hir::ExprKind::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = tail.kind else {
        return None;
    };
    let hir::ExprKind::Path(ref path) = place.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let Res::Def(DefKind::Static { .. }, item) = check.qpath_res(path, place.hir_id) else {
        return None;
    };
    let ty::Adt(def, args) = *check.expr_ty(place).kind() else {
        return None;
    };
    if !item.is_local()
        || tcx.is_mutable_static(item)
        || tcx.is_thread_local_static(item)
        || !def.did().is_local()
        || !def.is_struct()
        || !def.non_enum_variant().fields.is_empty()
        || def.has_dtor(tcx)
        || !args.is_empty()
        || !check.expr_adjustments(place).is_empty()
        || !check.expr_adjustments(tail).iter().all(|adj| {
            matches!(
                adj.kind,
                Adjust::Deref(DerefAdjustKind::Builtin)
                    | Adjust::Borrow(_)
                    | Adjust::Pointer(PointerCoercion::Unsize)
            )
        })
        || !matches!(
            check.expr_adjustments(tail).last()?.kind,
            Adjust::Pointer(PointerCoercion::Unsize)
        )
    {
        return None;
    }
    let concrete = types.blood(check.expr_ty(place)).ok()?;
    let name = format!("BaStaticTrait{}", principal.def_id.index.as_u32());
    if types.names.values().any(|other| *other == name) {
        return None;
    }
    let (declaration, result) = match principal.args.as_slice() {
        [] => (format!("{name}<V>"), format!("{name}<{concrete}>")),
        [arg] if arg.as_type()?.is_param(0) => {
            let param = types.blood(arg.as_type()?).ok()?;
            (
                format!("{name}<T, V>"),
                format!("{name}<{param}, {concrete}>"),
            )
        }
        _ => return None,
    };
    types
        .witness_declarations
        .borrow_mut()
        .entry(name.clone())
        .or_insert_with(|| format!("pub struct {declaration} {{ slot: u64, value: V }}"));
    let slot = item.index.as_u32();
    Some((
        result,
        format!("{{ {name} {{ slot: {slot}u64, value: {concrete} {{}} }} }}"),
    ))
}

impl<'tcx> Function<'tcx> {
    fn supports_operation(&self, operation: &Operation) -> bool {
        let forwards_error = self.effects.fails.len() == 1
            && self
                .error
                .as_ref()
                .is_some_and(|error| self.effects.fails.contains(error));
        let error_matches = if operation.error_value {
            self.error_value || forwards_error
        } else if operation.fallible {
            forwards_error
        } else {
            self.error.is_none() && self.effects.fails.is_empty()
        };
        self.todo.is_none()
            && !self.erased_borrows
            && self.output_constructor.is_none()
            && self.cell_setter.is_none()
            && self.any_type_id.is_none()
            && self.static_object.is_none()
            && self.effects.needs.is_empty()
            && self.params.len() == operation.arg_count
            && error_matches
    }

    fn signature(
        &mut self,
        types: &Types<'tcx>,
        key: Key<'tcx>,
        errors: &mut BTreeMap<String, String>,
        uses: &TraitUses,
    ) -> Result<(), String> {
        let tcx = types.tcx;
        let id = key.id;
        types.typing_env.replace(if self.legacy_copy {
            None
        } else {
            Some(ty::TypingEnv::post_analysis(tcx, id))
        });
        let sig = normalized_signature(tcx, key)?;
        if sig.safety().is_unsafe() || sig.c_variadic() {
            return Err("unsafe or variadic function".into());
        }
        let body = tcx.hir_body_owned_by(id.expect_local());
        if key.args.is_none() {
            self.copied_callback = crate::lower::copied_callback(types, id, body);
            if self.copied_callback.is_some() {
                self.owned.insert(0);
            }
        }
        types.projections.borrow_mut().clear();
        types.projection_types.borrow_mut().clear();
        types.nested_constants.borrow_mut().clear();
        if let Some(tag) = any_identity(tcx, id, sig, body) {
            let mut declarations = types.witness_declarations.borrow_mut();
            declarations
                .entry("BaObjectRef".into())
                .or_insert_with(|| "pub struct BaObjectRef { token: u64 }".into());
            declarations.entry("BaAnyRef".into()).or_insert_with(|| {
                "pub struct BaAnyRef { object: view BaObjectRef, tag: (u64, u64) }".into()
            });
            self.any_type_id = Some(tag);
            self.params.push(("this".into(), "BaObjectRef".into()));
            self.output = "BaAnyRef".into();
            return Ok(());
        }
        let needed_traits = &uses.direct;
        let generics = tcx.generics_of(id);
        self.repeated_bound =
            key.args.is_none() && crate::types::repeated_parameterized_bound(tcx, id);
        if self.repeated_bound && (tcx.def_kind(id) != DefKind::Fn || generics.count() != 1) {
            return Err(REPEATED_BOUND.into());
        }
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
        let whole = |index| whole_parameter(sig, index);
        for i in 0..generics.count() {
            let param = generics.param_at(i, tcx);
            match param.kind {
                ty::GenericParamDefKind::Type { .. } if key.args.is_some() => (),
                ty::GenericParamDefKind::Type { .. }
                    if callable_parameter(tcx, body, sig, param.index)
                        && let Some(callable) = callable(types, id, param)? =>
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
                        // A call to next may consume just a prefix. Keep the
                        // actual cursor so later items stay unevaluated.
                        && !uses.iterator_cursors.contains(&param.index)
                        && let Some(item) = stream(types, id, param) =>
                {
                    self.streams.insert(param.index, item);
                }
                ty::GenericParamDefKind::Type { .. }
                    if self.text_queries.contains(&param.index) => {}
                ty::GenericParamDefKind::Type { .. } => {
                    // Blood requires separate bounds for ordering and equality,
                    // but only when the body or a propagated callee actually
                    // compares the parameter. Merely declaring Ord is not a use.
                    let ordered_trait = tcx.param_env(id).caller_bounds().find_map(|clause| {
                        let bound = clause.as_trait_clause()?;
                        let tr = bound.skip_binder();
                        (matches!(tr.self_ty().kind(), ty::Param(p) if p.index == param.index)
                            && tcx.is_diagnostic_item(rustc_span::sym::Ord, tr.def_id()))
                        .then(|| tr.def_id())
                    });
                    let ordered = ordered_trait.is_some() && uses.comparisons.contains(&param.index);
                    let copy_bound = tcx.param_env(id).caller_bounds().any(|clause| {
                        let Some(bound) = clause.as_trait_clause() else {
                            return false;
                        };
                        let tr = bound.skip_binder();
                        matches!(tr.self_ty().kind(), ty::Param(p) if p.index == param.index)
                            && Some(tr.def_id()) == tcx.lang_items().copy_trait()
                    });
                    let mut bounds = String::new();
                    if copy_bound || self.legacy_copy {
                        self.copies.insert(param.index);
                        bounds.push_str("Copy");
                    } else {
                        self.copy_relaxed = true;
                    }
                    if ordered {
                        self.ordered.insert(param.index);
                        if !bounds.is_empty() {
                            bounds.push_str(" + ");
                        }
                        bounds.push_str("Ord + Eq");
                    }
                    let mut traits = if self.repeated_bound {
                        // Only the dispatch witness is needed in the wrapper.
                        // The instances resolve all other bounds with rustc.
                        let owner = tcx.param_env(id).caller_bounds().find_map(|clause| {
                            let tr = clause.as_trait_clause()?.skip_binder();
                            let owner = tr.def_id();
                            (matches!(tr.self_ty().kind(), ty::Param(p) if p.index == param.index)
                                && private_float_candidate(tcx, owner))
                                .then_some(owner)
                        }).ok_or(REPEATED_BOUND)?;
                        self.emit_projected_trait(types, id, param, owner)
                    } else {
                        self.projected_traits(types, id, param, sig, needed_traits)
                    };
                    if param.name == kw::SelfUpper
                        && matches!(tcx.def_kind(tcx.parent(id)), DefKind::Trait)
                    {
                        let owner = tcx.parent(id);
                        if !self.traits.contains(&(owner, param.index)) {
                            let names: Vec<_> = associated_types(tcx, owner)
                                .into_iter()
                                .map(|item| {
                                    projection_name(
                                        tcx,
                                        projection_owner_name(param.name, param.index),
                                        item,
                                    )
                                })
                                .collect();
                            let declarations: Vec<_> = associated_types(tcx, owner)
                                .into_iter()
                                .map(|item| {
                                    let name = projection_name(
                                        tcx,
                                        projection_owner_name(param.name, param.index),
                                        item,
                                    );
                                    if projection_copy(tcx, item) {
                                        format!("{name}: Copy")
                                    } else {
                                        name
                                    }
                                })
                                .collect();
                            self.traits.push((owner, param.index));
                            for declaration in declarations {
                                push_generic_declaration(&mut self.generics, declaration);
                            }
                            traits.push_str(&if names.is_empty() {
                                format!(" + {}", trait_name(tcx, owner))
                            } else {
                                format!(" + {}<{}>", trait_name(tcx, owner), names.join(", "))
                            });
                            for (name, item) in names.iter().zip(associated_types(tcx, owner)) {
                                self.projection_sources
                                    .insert(name.clone(), (owner, param.index, item));
                            }
                            self.projections.extend(names);
                        }
                        if self.copied_callback.is_some() {
                            // Later FnMut parameters already mention Self::Item.
                            types.projections.replace(self.projections.clone());
                        }
                    }
                    let name = type_param_name(param.name, param.index);
                    if bounds.is_empty() && traits.is_empty() {
                        self.generics.push(name)
                    } else if bounds.is_empty() {
                        self.generics
                            .push(format!("{name}:{}", traits.replacen(" + ", " ", 1)))
                    } else {
                        self.generics.push(format!("{name}: {bounds}{traits}"))
                    }
                }
                ty::GenericParamDefKind::Lifetime => (),
                // A specialized instance has every const argument resolved;
                // nothing generic survives into the concrete Blood body.
                ty::GenericParamDefKind::Const { .. } if key.args.is_some() => (),
                ty::GenericParamDefKind::Const { .. } => {
                    let bound = types.const_param_bound(param.def_id)?;
                    let name = type_param_name(param.name, param.index);
                    self.generics.push(format!("{name}: {bound}"));
                }
            }
        }
        if key.args.is_none() {
            let mut nested: Vec<_> = uses.nested.iter().copied().collect();
            nested.sort_by_key(|(path, index)| {
                (
                    *index,
                    tcx.def_path_str(path.first),
                    tcx.def_path_str(path.second),
                )
            });
            for (path, index) in nested {
                self.nested_constant(tcx, id, generics.param_at(index as usize, tcx), path)?;
            }
            types
                .nested_constants
                .replace(self.nested_constants.clone());
        }
        for clause in tcx.param_env(id).caller_bounds() {
            let Some(bound) = clause.as_projection_clause() else {
                continue;
            };
            let bound = bound.skip_binder();
            let ty::Param(implementation) = bound.projection_term.self_ty().kind() else {
                continue;
            };
            let owner = tcx.parent(bound.def_id());
            if !self.traits.contains(&(owner, implementation.index)) {
                continue;
            }
            let to = projection_name(
                tcx,
                projection_owner_name(implementation.name, implementation.index),
                bound.def_id(),
            );
            // A witness that already names the equal parameter declares no
            // separate projection to print.
            if !self
                .generics
                .iter()
                .any(|g| g.split(':').next() == Some(to.as_str()))
            {
                continue;
            }
            match bound.term.as_type().map(|term| term.kind()) {
                Some(ty::Param(target)) => {
                    if target.index == implementation.index {
                        continue;
                    }
                    let from = type_param_name(target.name, target.index);
                    self.projection_substitutions.push((from, to));
                    self.projection_equalized_params.insert(target.index);
                }
                Some(ty::Alias(_, alias))
                    if let ty::AliasTyKind::Projection { def_id: term_item } = alias.kind
                        && let ty::Param(target_implementation) = alias.args.type_at(0).kind() =>
                {
                    let from = projection_name(
                        tcx,
                        projection_owner_name(
                            target_implementation.name,
                            target_implementation.index,
                        ),
                        term_item,
                    );
                    if from != to {
                        self.projection_substitutions.push((from, to));
                    }
                }
                _ => {}
            }
        }
        types
            .projection_substitutions
            .replace(self.projection_substitutions.clone());
        types.projections.replace(self.projections.clone());
        types
            .projection_types
            .replace(self.projection_types.clone());
        if sig.inputs().len() != body.params.len() {
            return Err("desugared signature".into());
        }
        // Display::fmt(&self, f: &mut Formatter) -> fmt::Result: the buffer is
        // append-only and cannot fail in memory, so the impl is exactly a
        // function from the receiver to the text it writes.
        // Any trait method shaped like Display::fmt uses the same in-memory
        // buffer model: exactness does not depend on which trait declared it
        // (serde's Expected::fmt, manual Debug impls, …).
        // Free helpers with a shared first argument can use this model too.
        let display_fmt = sig.inputs().len() == 2
            && (tcx.trait_of_assoc(id).is_some()
                || tcx.impl_of_assoc(id).is_some()
                || matches!(sig.inputs()[0].kind(), ty::Ref(_, _, hir::Mutability::Not)))
            && matches!(
                result_parts(tcx, sig.output()),
                Some((value, error)) if value.is_unit()
                    && matches!(error.kind(), ty::Adt(def, _) if matches!(tcx.def_path_str(def.did()).as_str(), "core::fmt::Error" | "std::fmt::Error"))
            )
            && matches!(
                sig.inputs()[1].kind(),
                ty::Ref(_, formatter, hir::Mutability::Mut)
                    if matches!(formatter.kind(), ty::Adt(def, _)
                        if matches!(tcx.def_path_str(def.did()).as_str(),
                            "core::fmt::Formatter" | "std::fmt::Formatter"))
            );
        self.display_fmt = display_fmt;
        // Only exempt the proven return place from the partial-view use
        // checks. Mutable borrows write back to the input or its direct field.
        let getter = types.nested_view_getter(body, sig.output());
        let view_loan = if let ty::Ref(_, inner, hir::Mutability::Mut) = *sig.output().kind()
            && types.is_partial_view(inner)
        {
            if let Some((field, _)) = &getter {
                Some(LoanProjection {
                    input: 0,
                    payload: inner,
                    kind: LoanProjectionKind::Field(vec![field.clone()]),
                })
            } else {
                loan_projection(tcx, types, key, sig)
                    .filter(|loan| matches!(loan.kind, LoanProjectionKind::Whole(_)))
            }
        } else {
            None
        };
        for (index, (param, &ty)) in body.params.iter().zip(sig.inputs()).enumerate() {
            let view_tail = match &view_loan {
                Some(LoanProjection {
                    input,
                    kind: LoanProjectionKind::Whole(tail),
                    ..
                }) if *input == index => Some(*tail),
                _ => getter.as_ref().map(|(_, tail)| *tail),
            };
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
            // Both Rust `self` and an explicit `this` map to Blood `this`.
            // Keep the first spelling and reserve later parameters as well
            // so a suffix never displaces a user-supplied `this_2`.
            let name = if self.params.iter().any(|(used, _)| *used == name) {
                let mut reserved: HashSet<_> = self.params.iter().map(|(n, _)| n.clone()).collect();
                for param in body.params {
                    if let PatKind::Binding(_, _, other, None) = param.pat.kind {
                        reserved.insert(ident(other));
                    }
                }
                unique_name(name, &mut reserved)
            } else {
                name
            };
            if index == 0
                && sig.output().is_unit()
                && let Some((mapped, setter)) = types.cell_setter(body)
            {
                self.params.push((name, mapped));
                self.effects.mutable.insert(index);
                self.cell_setter = Some(setter);
                continue;
            }
            if display_fmt && index == 1 {
                self.fmt_param = Some(index);
                let receiver = sig.inputs()[0].peel_refs();
                self.fmt_lower_hex = key.args.is_none()
                    && receiver.has_non_region_param()
                    && receiver.ty_adt_def().is_some()
                    && tcx.param_env(id).caller_bounds().any(|clause| {
                        clause.as_trait_clause().is_some_and(|bound| {
                            let bound = bound.skip_binder();
                            bound.self_ty() == receiver && lower_hex_trait(tcx, bound.def_id())
                        })
                    });
                let mapped = if self.fmt_lower_hex {
                    format!("fn({}) -> str", self.params[0].1)
                } else {
                    "str".into()
                };
                self.params.push((name, mapped));
                continue;
            }
            let mapped = match ty.peel_refs().kind() {
                // A symbolic array can be viewed as a slice on entry. An
                // immutable Copy input can share that view too: Rust cannot
                // write its private copy. Keep storage and returned arrays
                // on the fixed-length specialization path.
                ty::Array(element, size) if matches!(size.kind(), ty::ConstKind::Param(_)) => {
                    let can_borrow = match ty.kind() {
                        ty::Ref(_, inner, _) => {
                            !inner.is_ref() || crate::types::nested_array_view(tcx, body, index, ty)
                        }
                        _ => {
                            !matches!(param.pat.kind, PatKind::Binding(hir::BindingMode::MUT, ..))
                                && tcx.type_is_copy_modulo_regions(
                                    ty::TypingEnv::post_analysis(tcx, id),
                                    ty,
                                )
                        }
                    };
                    if !can_borrow
                        || element
                            .walk()
                            .any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))
                    {
                        return Err("unevaluated array length".into());
                    }
                    if ty.is_mutable_ptr() {
                        self.effects.mutable.insert(index);
                    }
                    self.params
                        .push((name, types.blood(Ty::new_slice(tcx, *element))?));
                    continue;
                }
                ty::Param(p) if self.text_queries.contains(&p.index) => "str".into(),
                ty::Param(p) if let Some(callable) = self.callables.get(&p.index) => {
                    callable.text.clone()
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
                _ => match types.input_type(body, index, ty, view_tail) {
                    Ok(mapped) => mapped,
                    Err(_) if key.args.is_none() && !self.copy_relaxed
                        && let Some((signature, sites)) = virtual_input::callback(types, body, index, ty) =>
                    {
                        self.erased_borrows = true;
                        self.virtual_calls.extend(sites.into_iter().map(|site| (site, index)));
                        self.params.push((name, signature));
                        continue;
                    }
                    Err(_) if !self.copy_relaxed && unused_borrow(body, param.pat, ty) => {
                        self.erased_borrows = true;
                        self.params.push((name, "()".into()));
                        continue;
                    }
                    Err(reason) => return Err(reason),
                },
            };
            let callable_mut_ref = matches!(
                ty.kind(),
                ty::Ref(_, inner, hir::Mutability::Mut)
                    if matches!(inner.kind(), ty::Param(param) if self.callables.contains_key(&param.index))
            );
            // A transparent loan wrapper parameter carries the borrow onward,
            // so it uses the same mutable writeback discipline as the plain
            // reference it wraps.
            if (matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) && !callable_mut_ref)
                || crate::types::loan_wrapper_inner(tcx, ty).is_some()
            {
                self.effects.mutable.insert(index);
            } else if !ty.is_ref() {
                let callable_input = matches!(ty.kind(), ty::Param(param) if self.callables.contains_key(&param.index));
                let copy = callable_input
                    || if self.legacy_copy {
                        types.is_copy(ty)
                    } else {
                        tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty)
                    };
                // Rust passes a non-reference input by value. Blood's move
                // mode is exact for affine parameters and is still a copy for
                // every Copy instantiation, so parameter-dependent inputs use
                // it even when the generic bound proves Copy.
                // Function-pointer values are immutable code references in
                // blood: they pass by the default read convention and a move
                // mode would make passing a named function impossible.
                let fn_value = matches!(ty.kind(), ty::FnPtr(..));
                if !callable_input && !fn_value && (!copy || ty.has_non_region_param()) {
                    self.owned.insert(index);
                }
            }
            self.params.push((name, mapped));
        }
        let mut output = sig.output();
        if key.args.is_none() && let Some((result, value)) = static_object(types, body, output) {
            self.static_object = Some(value);
            self.output = result;
            return Ok(());
        }
        if display_fmt {
            self.output = "str".into();
            return Ok(());
        }
        let mut value_result = None;
        // Instances of a generic whose error type needed the value
        // representation keep it at concrete substitutions: input types and
        // body shapes are fixed by the generic, and a channel instance could
        // not even name the input type.
        let generic_needs_value = key.args.is_some()
            && normalized_signature(tcx, Key::original(key.id))
                .ok()
                .and_then(|sig| result_parts(tcx, sig.output()))
                .is_some_and(|(_, error)| types.error_needs_value(error));
        if let Some((value, error)) = result_parts(tcx, output) {
            if types.error_needs_value(error) || generic_needs_value {
                let vb = types.signature_type(value)?;
                let eb = types.blood(error)?;
                value_result = Some(format!("std.Result<{vb}, {eb}>"));
                self.error_value = true;
            } else {
                let ty = match types.blood(error) {
                    Ok(name) => name,
                    Err(reason) => {
                        let Some((site, name)) = direct_result::success(types, body, value) else {
                            return Err(reason);
                        };
                        self.output_constructor = Some(site);
                        self.output = name;
                        self.error_value = true;
                        return Ok(());
                    }
                };
                let wrapper = format!("BaError{}", errors.len());
                let wrapper = errors.entry(ty).or_insert(wrapper).clone();
                self.error = Some(wrapper.clone());
                self.effects.fails.insert(wrapper);
                output = value;
            }
        }
        // In the fail-channel representation an Err constructor diverges while
        // lowering, so cloning the lowered result only ever copies successful
        // output data.
        self.snapshot_text = types.snapshot_output(output)
            || forwards_input_slice(tcx, types, body, output)
            // The fail channel leaves only the Ok payload to snapshot. A
            // collection of shared strings already has an owned Blood type.
            || (self.error.is_some()
                && types.borrowed(output)
                && types.owned_text(output)
                && types.snapshot_borrowed_output(output));
        let snapshot_borrow_type = if self.error.is_none()
            && types.snapshot_borrowed_data(output)
            && (types.static_borrowed_output(output)
                || crate::lower::returns_static_slice(tcx, body, output)
                || (!self.snapshot_text && types.snapshot_borrowed_output(output)))
        {
            types.snapshot_type(output).ok()
        } else {
            None
        };
        self.snapshot_borrows = snapshot_borrow_type.is_some();
        if self.snapshot_borrows {
            self.snapshot_text = true;
        }
        // A direct None creates neither a loan nor an owner of the payload.
        // Preserve the full Option ABI whenever it is available. Otherwise
        // expose only the tag at the output boundary, like direct Ok above.
        let absent = || {
            let tail = direct_tail(body.value)?;
            let check = tcx.typeck_body(body.id());
            loan_option_none(tcx, check, tail).then_some(tail.hir_id)
        };
        if !self.snapshot_text
            && !self.error_value
            && types.borrowed(output)
            && view_loan.is_none()
            && getter.is_none()
            && !types.mutable_view_output(output)
            && !types.mutable_loan_output(output)
        {
            if let Some(site) = absent() {
                self.output_constructor = Some(site);
                self.output = "Option<()>".into();
                return Ok(());
            }
            return Err("escaping borrow".into());
        }
        // Copy-out loans keep priority whenever their body projection really
        // applies: the element copy then reinserts exactly. When it does not,
        // a contiguous mutable unit view is tried next, since a borrowed
        // vector/slice element writes through without any copy.
        self.loan_projection = if view_loan.is_some() {
            view_loan
        } else if types.mutable_loan_output(output) {
            loan_projection(tcx, types, key, sig)
        } else {
            None
        };
        // A loan wrapper inside the return type cannot be represented: the
        // writeback discipline ends at the function boundary, so a wrapper
        // escaping as a value would sever the mutation chain.
        if output.walk().any(|arg| {
            arg.as_type()
                .is_some_and(|t| crate::types::loan_wrapper_inner(tcx, t).is_some())
        }) {
            return Err("loan wrapper return".into());
        }
        self.shared_view_input = if self.loan_projection.is_none()
            && types.shared_borrowed_output(output)
            && !types.static_borrowed_output(output)
        {
            proven_shared_view_input(tcx, types, key)
        } else {
            None
        };
        if snapshot_borrow_type.is_some() {
            self.shared_view_input = None;
        }
        self.mutable_view_output = types.mutable_view_output(output);
        self.output = if let Some(result) = value_result {
            result
        } else if getter.is_some() {
            let view = types.partial_view_type(output.peel_refs())?;
            if self.loan_projection.is_some() {
                format!("Vec<{view}>")
            } else {
                view
            }
        } else if let Some(snapshot) = snapshot_borrow_type {
            snapshot
        } else if let Some(LoanProjection {
            kind: LoanProjectionKind::Indexed(_),
            payload,
            ..
        }) = &self.loan_projection
        {
            let view = format!("[{}]", types.blood(*payload)?);
            if output.is_ref() {
                view
            } else {
                format!("Option<{view}>")
            }
        } else if let Some(LoanProjection {
            input,
            kind: LoanProjectionKind::Whole(_),
            payload,
        }) = &self.loan_projection
            && types.is_partial_view(*payload)
        {
            format!("Vec<{}>", self.params[*input].1)
        } else if self.loan_projection.is_some() {
            types.mutable_loan_type(output)?
        } else if types.mutable_view_output(output) {
            types.mutable_view_type(output)?
        } else if types.mutable_loan_output(output) {
            types.mutable_loan_type(output)?
        } else {
            match types.signature_type(output) {
                Ok(name) => name,
                Err(_) if let Some(site) = absent() => {
                    self.output_constructor = Some(site);
                    "Option<()>".into()
                }
                Err(reason) => {
                    if types.is_partial_view(output) {
                        types.partial_view_type(output)?
                    } else {
                        let Some(tail) = direct_tail(body.value) else {
                            return Err(reason);
                        };
                        let Some(name) = types.output_variant(body, tail, output) else {
                            return Err(reason);
                        };
                        self.output_constructor = Some(tail.hir_id);
                        name
                    }
                }
            }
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

    fn implied_trait(
        &self,
        types: &Types<'tcx>,
        id: DefId,
        owner: DefId,
        param: &ty::GenericParamDef,
    ) -> bool {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        let tcx = types.tcx;
        if tcx.generics_of(owner).count() != 1 {
            return false;
        }
        let param_ty = ty::Ty::new_param(tcx, param.index, param.name);
        let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
        let obligation = Obligation::new(
            tcx,
            ObligationCause::dummy(),
            tcx.param_env(id),
            ty::TraitRef::new(tcx, owner, [param_ty]),
        );
        infcx.predicate_must_hold_modulo_regions(&obligation)
    }

    // For T::Pixel::Subpixel, tie both synthetic parameters to their
    // respective Rust witnesses before dispatching the constant on Subpixel.
    fn nested_constant(
        &mut self,
        tcx: TyCtxt<'tcx>,
        id: DefId,
        param: &ty::GenericParamDef,
        path: NestedConstant,
    ) -> Result<(), String> {
        let NestedConstant {
            first,
            second,
            owner,
        } = path;
        let middle = tcx.parent(second);
        let root = tcx.parent(first);
        let first_name =
            projection_name(tcx, projection_owner_name(param.name, param.index), first);
        let name = projection_name(tcx, &first_name, second);
        let unsupported = || format!("unsupported nested constant {name}");
        if ![root, middle, owner]
            .iter()
            .all(|&tr| tr.is_local() && tcx.generics_of(tr).count() == 1)
            || associated_types(tcx, middle) != [second]
            || !associated_types(tcx, owner).is_empty()
            || !projection_copy(tcx, second)
            || !self.projections.contains(&first_name)
            || !self
                .projection_sources
                .get(&first_name)
                .is_some_and(|&(_, index, item)| index == param.index && item == first)
            || self
                .generics
                .iter()
                .any(|g| g.split(':').next() == Some(&name))
            || self
                .generics
                .iter()
                .filter(|g| g.split(':').next() == Some(&first_name))
                .count()
                != 1
        {
            return Err(unsupported());
        }
        let first_ty = normalize_param_projection(tcx, id, param, first).ok_or_else(unsupported)?;
        if !same_projection(first_ty, first, param) {
            return Err(unsupported());
        }
        let ty = Ty::new_projection(tcx, ty::IsRigid::No, second, [first_ty]);
        let env = ty::TypingEnv::post_analysis(tcx, id);
        let ty = tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty))
            .map_err(|_| unsupported())?;
        if !matches!(ty.kind(), ty::Alias(_, alias)
            if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == second)
                && alias.args.type_at(0) == first_ty)
        {
            return Err(unsupported());
        }
        ensure_generic_bound(
            &mut self.generics,
            &first_name,
            &format!("{}<{name}>", trait_name(tcx, middle)),
        );
        self.generics
            .push(format!("{name}: Copy + {}", trait_name(tcx, owner)));
        self.nested_traits.extend([middle, owner]);
        self.projection_copies.insert(name.clone());
        self.nested_constants.insert(ty, (owner, name));
        Ok(())
    }

    // Render a type while the signature is still being assembled. Projection
    // names of earlier parameters already exist in `self`, but Types only
    // receives the completed context at the end of signature construction.
    fn blood_with_current_projections(&self, types: &Types<'tcx>, ty: ty::Ty<'tcx>) -> Code {
        let projections = types.projections.replace(self.projections.clone());
        let projection_types = types
            .projection_types
            .replace(self.projection_types.clone());
        let substitutions = types
            .projection_substitutions
            .replace(self.projection_substitutions.clone());
        let result = types.blood(ty);
        types.projections.replace(projections);
        types.projection_types.replace(projection_types);
        types.projection_substitutions.replace(substitutions);
        result
    }

    fn emit_projected_trait(
        &mut self,
        types: &Types<'tcx>,
        id: DefId,
        param: &ty::GenericParamDef,
        owner: DefId,
    ) -> String {
        let tcx = types.tcx;
        let is_param = |t: ty::Ty<'tcx>| matches!(t.kind(), ty::Param(p) if p.index == param.index);
        let associated = associated_types(tcx, owner);
        let mut concrete = HashMap::new();
        let mut concrete_terms = HashMap::new();
        let mut concrete_ground = HashMap::new();
        for clause in tcx.param_env(id).caller_bounds() {
            let Some(bound) = clause.as_projection_clause() else {
                continue;
            };
            let bound = bound.skip_binder();
            if !is_param(bound.projection_term.self_ty())
                || !crate::types::trait_includes(tcx, owner, tcx.parent(bound.def_id()))
            {
                continue;
            }
            let Some(term) = bound.term.as_type() else {
                continue;
            };
            let symbolic = if let ty::Alias(_, alias) = term.peel_refs().kind()
                && let ty::AliasTyKind::Projection { def_id: item } = alias.kind
                && let ty::Param(owner_param) = alias.args.type_at(0).kind()
            {
                let name = projection_name(
                    tcx,
                    projection_owner_name(owner_param.name, owner_param.index),
                    item,
                );
                let declared = self.projections.contains(&name)
                    || self
                        .generics
                        .iter()
                        .any(|generic| generic.split(':').next() == Some(name.as_str()));
                (tcx.parent(item) == owner || declared).then_some(name)
            } else {
                None
            };
            if let Some(symbolic) = symbolic {
                concrete_terms.insert(bound.def_id(), term);
                concrete.insert(bound.def_id(), symbolic);
                concrete_ground.insert(bound.def_id(), false);
                continue;
            }
            // A projection equality may target a composite parametric type,
            // most importantly `Target = [T]`. The equality is part of the
            // caller's Rust bounds, so when Blood can render that term it is
            // the exact witness argument rather than an opaque synthetic type.
            if (!term.has_aliases() || matches!(term.kind(), ty::Slice(_)))
                && let Ok(rendered) = self.blood_with_current_projections(types, term)
            {
                concrete_terms.insert(bound.def_id(), term);
                concrete.insert(bound.def_id(), rendered);
                concrete_ground.insert(bound.def_id(), true);
            }
        }
        let iterator_identity = tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, owner)
            && tcx
                .lang_items()
                .get(crate::LangItem::Iterator)
                .is_some_and(|iterator| self.implied_trait(types, id, iterator, param));
        let implementor_name = type_param_name(param.name, param.index);
        let explicit_trait = tcx.param_env(id).caller_bounds().find_map(|clause| {
            let bound = clause.as_trait_clause()?.skip_binder();
            (bound.def_id() == owner
                && matches!(bound.self_ty().kind(), ty::Param(p) if p.index == param.index))
            .then_some(bound.trait_ref)
        });
        let mut arguments = Vec::new();
        for formal in &tcx.generics_of(owner).own_params {
            if !encodes_trait_type_parameters(tcx, owner)
                || !matches!(formal.kind, ty::GenericParamDefKind::Type { .. })
                || formal.name == rustc_span::kw::SelfUpper
            {
                continue;
            }
            let actual = explicit_trait
                .and_then(|tr| tr.args.get(formal.index as usize))
                .and_then(|arg| arg.as_type());
            let rendered = if let Some(actual) = actual {
                if matches!(actual.peel_refs().kind(), ty::Param(p) if p.index == param.index) {
                    implementor_name.clone()
                } else {
                    types
                        .signature_type(actual)
                        .unwrap_or_else(|_| ident(formal.name))
                }
            } else {
                ident(formal.name)
            };
            arguments.push(rendered);
        }
        let mut declarations = Vec::new();
        let mut symbolic_names = Vec::new();
        for item in associated {
            let name = projection_name(tcx, projection_owner_name(param.name, param.index), item);
            self.projection_sources
                .insert(name.clone(), (owner, param.index, item));
            if iterator_identity && tcx.item_name(item).as_str() == "IntoIter" {
                arguments.push(implementor_name.clone());
                self.projection_types.insert(name, implementor_name.clone());
                continue;
            }
            let mut explicit = concrete.get(&item).cloned();
            if explicit.is_none()
                && let Some(normalized) = normalize_param_projection(tcx, id, param, item)
            {
                explicit = match normalized.kind() {
                    ty::Alias(_, alias)
                        if let ty::AliasTyKind::Projection { def_id: target } = alias.kind
                            && target != item =>
                    {
                        concrete
                            .get(&target)
                            .filter(|_| concrete_ground.get(&target).copied().unwrap_or(false))
                            .cloned()
                    }
                    // Parametric equality terms such as `[T]` are valid
                    // witness arguments in Blood just as they are in Rust.
                    // Accept any term the type renderer can represent; the
                    // renderer remains the conservative gate for opaque or
                    // unsupported shapes.
                    _ => self.blood_with_current_projections(types, normalized).ok(),
                };
            }
            if let Some(term) = explicit {
                arguments.push(term.clone());
                self.projection_types.insert(name.clone(), term.clone());
                if let Some(original) = concrete_terms.get(&item) {
                    self.projection_terms.insert(name.clone(), *original);
                }
            } else {
                arguments.push(name.clone());
                symbolic_names.push(name.clone());
                let caller_copy = tcx.param_env(id).caller_bounds().any(|clause| {
                    let Some(bound) = clause.as_trait_clause() else {
                        return false;
                    };
                    let bound = bound.skip_binder();
                    crate::types::copy_bound(tcx, bound.def_id())
                        && matches!(
                            bound.self_ty().kind(),
                            ty::Alias(_, alias)
                                if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == item)
                                    && matches!(alias.args.type_at(0).kind(), ty::Param(p) if p.index == param.index)
                        )
                });
                let mut bound_pairs =
                    projection_item_bounds(types, tcx, owner, &concrete, param, item);
                for (nested, _) in &bound_pairs {
                    if let Some(nested) = nested {
                        self.nested_traits.insert(*nested);
                    }
                }
                let mut bounds: Vec<_> = bound_pairs.drain(..).map(|(_, text)| text).collect();
                for clause in tcx.param_env(id).caller_bounds() {
                    let Some(bound) = clause.as_trait_clause() else {
                        continue;
                    };
                    let bound = bound.skip_binder();
                    let nested = bound.def_id();
                    if !matches!(
                        bound.self_ty().kind(),
                        ty::Alias(_, alias)
                            if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == item)
                                && matches!(alias.args.type_at(0).kind(), ty::Param(p) if p.index == param.index)
                    ) || marker_or_auto_trait(tcx, nested)
                        || (tcx.is_lang_item(nested, crate::LangItem::Clone)
                            && ((tcx.is_lang_item(owner, crate::LangItem::Iterator)
                                && tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, item))
                                || projection_copy(tcx, item)
                                || caller_copy
                                || bounds.iter().any(|bound| bound == "Copy")))
                        || tcx.is_diagnostic_item(rustc_span::sym::Ord, nested)
                        || tcx.is_diagnostic_item(rustc_span::sym::Debug, nested)
                        || tcx.is_lang_item(nested, crate::LangItem::Copy)
                        || tcx.fn_trait_kind_from_def_id(nested).is_some()
                        || tcx.generics_of(nested).count() != 1
                        || !associated_types(tcx, nested).is_empty()
                    {
                        continue;
                    }
                    self.nested_traits.insert(nested);
                    bounds.push(trait_name(tcx, nested));
                }
                bounds.sort();
                bounds.dedup();
                if (projection_copy(tcx, item) || caller_copy)
                    && !bounds.iter().any(|bound| bound == "Copy")
                {
                    self.projection_copies.insert(name.clone());
                    bounds.insert(0, "Copy".into());
                }
                if bounds.is_empty() {
                    declarations.push(name);
                } else {
                    declarations.push(format!("{name}: {}", bounds.join(" + ")));
                }
            }
        }
        self.traits.push((owner, param.index));
        for declaration in declarations {
            push_generic_declaration(&mut self.generics, declaration);
        }
        self.projections.extend(symbolic_names);
        let mut text = if arguments.is_empty() {
            format!(" + {}", trait_name(tcx, owner))
        } else {
            format!(" + {}<{}>", trait_name(tcx, owner), arguments.join(", "))
        };
        if iterator_identity
            && let Some(iterator) = tcx.lang_items().get(crate::LangItem::Iterator)
            && !self.traits.contains(&(iterator, param.index))
        {
            text.push_str(&self.emit_projected_trait(types, id, param, iterator));
        }
        text
    }

    fn projected_traits(
        &mut self,
        types: &Types<'tcx>,
        id: DefId,
        param: &ty::GenericParamDef,
        sig: ty::FnSig<'tcx>,
        needed_traits: &HashSet<(DefId, u32)>,
    ) -> String {
        let tcx = types.tcx;
        let is_param = |t: ty::Ty<'tcx>| matches!(t.kind(), ty::Param(p) if p.index == param.index);
        let mut bounds = String::new();
        for clause in tcx.param_env(id).caller_bounds() {
            let Some(tr) = clause.as_trait_clause().map(|c| c.skip_binder()) else {
                continue;
            };
            let owner = tr.def_id();
            // Blood already models sizedness and Copy in the type system.
            // Debug carries no operation in this encoding; keeping it as an
            // empty synthetic trait only forces meaningless impl boilerplate.
            if marker_or_auto_trait(tcx, owner)
                || tcx.is_diagnostic_item(rustc_span::sym::Debug, owner)
            {
                continue;
            }
            let used = sig.inputs_and_output.iter().any(|ty| {
                ty.walk().filter_map(|arg| arg.as_type()).any(|t| {
                    matches!(t.kind(), ty::Alias(_, alias)
                        if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if tcx.parent(def_id) == owner)
                            && is_param(alias.args.type_at(0)))
                }) || uses_trait_projection(tcx, ty, owner, param.index)
            });
            let needed = needed_traits.contains(&(owner, param.index));

            if !(used || needed)
                || !is_param(tr.self_ty())
                || tr
                    .trait_ref
                    .args
                    .iter()
                    .skip(1)
                    .any(|arg| match arg.as_type() {
                        Some(ty) => ty.has_non_region_param() && !matches!(ty.kind(), ty::Param(_)),
                        None => arg.as_region().is_none(),
                    })
                || tcx.fn_trait_kind_from_def_id(owner).is_some()
                || self.traits.contains(&(owner, param.index))
            {
                continue;
            }

            bounds.push_str(&self.emit_projected_trait(types, id, param, owner));
        }
        let implemented_trait = tcx
            .impl_of_assoc(id)
            .filter(|&imp| {
                tcx.impl_item_implementor_ids(imp)
                    .items()
                    .any(|(_, &implemented)| implemented == id)
            })
            .map(|imp| {
                tcx.impl_trait_ref(imp)
                    .instantiate_identity()
                    .skip_normalization()
                    .def_id
            });
        let mut implied: Vec<_> = needed_traits
            .iter()
            .copied()
            .filter(|&(owner, index)| {
                index == param.index
                    && Some(owner) != implemented_trait
                    && !self.traits.contains(&(owner, param.index))
                    && !marker_or_auto_trait(tcx, owner)
                    && !tcx.is_diagnostic_item(rustc_span::sym::Debug, owner)
                    && tcx.fn_trait_kind_from_def_id(owner).is_none()
                    && self.implied_trait(types, id, owner, param)
            })
            .collect();
        implied.sort_by_key(|(owner, _)| tcx.def_path_str(*owner));
        for (owner, _) in implied {
            bounds.push_str(&self.emit_projected_trait(types, id, param, owner));
        }
        bounds
    }

    fn code(
        &self,
        body: &str,
        public: bool,
        called_in_crate: bool,
        clone_witness: Option<&str>,
        read_dispatch: bool,
    ) -> String {
        let vis = if public { "pub" } else { "priv" };
        let prefix = if read_dispatch { "baRead_" } else { "" };
        let mut head = format!("{vis} fn {prefix}{}", self.name);
        // Copy implies Clone in Rust, and the witness copy insertion clones
        // parameter operands through the Clone witness operation. The
        // insertion is only known once the body is lowered, so the witness
        // bound is added here, where body and generics meet. The only
        // implementors a parameter takes in the closed world are the
        // driver-generated primitive Clone impls.
        let generics = if let Some(witness) = clone_witness {
            self.generics
                .iter()
                .map(|declaration| {
                    if declaration.contains("Copy") && !declaration.contains(witness) {
                        format!("{declaration} + {witness}")
                    } else {
                        declaration.clone()
                    }
                })
                .collect::<Vec<_>>()
        } else {
            self.generics.clone()
        };
        if !generics.is_empty() {
            head.push_str(&format!("<{}>", generics.join(", ")));
        }
        let args = self
            .params
            .iter()
            .enumerate()
            .filter(|(i, _)| self.fmt_lower_hex || self.fmt_param != Some(*i))
            .map(|(i, (param, ty))| {
                let mode = if self.effects.mutable.contains(&i) {
                    "mut "
                } else if !read_dispatch && self.owned.contains(&i) {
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
        if self.any_type_id.is_some() {
            head.push_str(" from { this }");
        } else if let Some(LoanProjection {
            kind: LoanProjectionKind::Indexed(_),
            input,
            ..
        }) = &self.loan_projection
        {
            head.push_str(&format!(" from {{ {} }}", self.params[*input].0));
        } else if let Some(input) = self.shared_view_input {
            head.push_str(&format!(" from {{ {} }}", self.params[input].0));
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
        // Cow parameters whose only uses are variant-insensitive extractions
        // keep the erased signature (plain str / Vec<u8>) and are wrapped as
        // Owned at entry: the variant is unobservable in either world, so the
        // conversion is exact. Any other use (pattern match, is_borrowed,
        // struct storage, passthrough into another call, return) keeps the
        // variant-preserving BaCowStr/BaCowBytes signature.
        // Erasure only applies when nothing inside the crate calls the
        // function: callers would construct BaCow values whose type no
        // longer matches the erased parameter. Crate-internal callers keep
        // the variant-preserving signature consistently.
        if self.loan_projection.is_none()
            && !self.cow_observed.get()
            && !self.output.contains("BaCow")
            && !called_in_crate
        {
            let mut rewrites = Vec::new();
            for (_, (param, ty)) in self.params.iter().enumerate() {
                let erased = match ty.as_str() {
                    "BaCowStr" => "str",
                    "BaCowBytes" => "Vec<u8>",
                    _ => continue,
                };
                let mut residue = body.to_owned();
                for pat in [
                    format!("baCowStrIntoOwned(move {param})"),
                    format!("baCowStrRead(({param}).clone())"),
                    format!("baCowBytesIntoOwned(move {param})"),
                    format!("baCowBytesRead(({param}).clone())"),
                ] {
                    residue = residue.replace(&pat, "");
                }
                let bare = regex_lite_word_present(&residue, param);
                if !bare {
                    rewrites.push((param.clone(), ty.clone(), erased.to_owned()));
                }
            }
            if !rewrites.is_empty() {
                let mut args2 = String::new();
                for (i, (param, ty)) in self.params.iter().enumerate() {
                    if self.fmt_param == Some(i) {
                        continue;
                    }
                    let mode = if self.effects.mutable.contains(&i) {
                        "mut "
                    } else if self.owned.contains(&i) {
                        "move "
                    } else {
                        ""
                    };
                    let ty2 = rewrites
                        .iter()
                        .find(|(p, _, _)| p == param)
                        .map(|(_, _, e)| e.clone())
                        .unwrap_or_else(|| ty.clone());
                    if !args2.is_empty() {
                        args2.push_str(", ");
                    }
                    args2.push_str(&format!("{mode}{param}: {ty2}"));
                }
                let mut head2 = format!("{vis} fn {}", self.name);
                if !self.generics.is_empty() {
                    head2.push_str(&format!("<{}>", self.generics.join(", ")));
                }
                head2.push_str(&format!("({args2})"));
                if self.output != "()" {
                    head2.push_str(&format!(" -> {}", self.output));
                }
                for (kind, effects) in [
                    ("needs", &self.effects.needs),
                    ("fails", &self.effects.fails),
                ] {
                    if !effects.is_empty() {
                        head2.push_str(&format!(
                            " {kind} {{ {} }}",
                            effects.iter().cloned().collect::<Vec<_>>().join(", ")
                        ));
                    }
                }
                let mut wraps = Vec::new();
                for (param, ty, _) in &rewrites {
                    let ctor = if ty == "BaCowStr" {
                        "BaCowStr"
                    } else {
                        "BaCowBytes"
                    };
                    wraps.push(format!(
                        "let {param} = {ctor}.Owned {{ field0: ({param}).clone() }}"
                    ));
                }
                let body2 = if let Some(rest) = body.strip_prefix("{") {
                    format!("{{\n    {}\n{rest}", wraps.join("\n    "))
                } else {
                    body.to_owned()
                };
                return format!("{head2} {body2}");
            }
        }
        format!("{head} {body}")
    }
}

fn regex_lite_word_present(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() {
        return false;
    }
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for start in 0..bytes.len().saturating_sub(w.len().saturating_sub(1)) {
        if &bytes[start..start + w.len()] == w {
            let before = start == 0 || !ident(bytes[start - 1]);
            let after = start + w.len() >= bytes.len() || !ident(bytes[start + w.len()]);
            if before && after {
                return true;
            }
        }
    }
    false
}

pub struct Program<'tcx> {
    pub types: Types<'tcx>,
    pub functions: HashMap<Key<'tcx>, Function<'tcx>>,
    pub global_names: HashSet<String>,
    pub into_string: std::cell::Cell<bool>,
    // Vec<T> dereferences to its element slice for every T. A generic caller
    // can therefore forward the standard witness even when the element type is
    // an associated projection; emit the blanket witness once when needed.
    pub std_vec_deref_blanket: std::cell::Cell<bool>,
    // Concrete standard implementors (Vec/array/slice) that need a synthesized
    // Deref impl because a generic body is instantiated on them:
    // (trait, implementor, target, body).
    pub std_deref_impls:
        std::cell::RefCell<Vec<(rustc_span::def_id::DefId, String, String, String)>>,
    // Concrete text implementors needing the standard ToString witness:
    // (trait, implementor).
    pub std_to_string_impls:
        std::cell::RefCell<Vec<(rustc_span::def_id::DefId, String)>>,
    // Concrete integer Range implementors whose Iterator cursor is the exact
    // half-open tuple representation: (trait, implementor, item, default reductions).
    pub std_range_iterator_impls:
        std::cell::RefCell<Vec<(DefId, String, String, bool)>>,
    // Dependency-crate impls required by concrete instantiations:
    // (trait, impl block, self type).
    pub cross_impls:
        std::cell::RefCell<Vec<(rustc_span::def_id::DefId, rustc_span::def_id::DefId, String)>>,
}

const REPEATED_BOUND: &str = "two instances of one parameterized trait";

fn private_float_candidate(tcx: TyCtxt<'_>, owner: DefId) -> bool {
    owner.as_local().is_some_and(|local| {
        !tcx.effective_visibilities(()).is_exported(local)
            && tcx.generics_of(owner).count() == 1
            && !associated_types(tcx, owner).is_empty()
    })
}

impl<'tcx> Program<'tcx> {
    // Specialization and emission must agree on the concrete witnesses.
    // In particular, usize/u64 and isize/i64 can collide after erasure.
    fn witness_impls(&self, tr: DefId) -> Vec<(DefId, Ty<'tcx>, String)> {
        let tcx = self.types.tcx;
        let mut rows = Vec::new();
        let mut counts = HashMap::<_, usize>::new();
        for &imp in self
            .types
            .trait_implementations
            .get(&tr)
            .into_iter()
            .flatten()
        {
            let ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
            if ty.has_non_region_param() || wide_int(ty) || crate::types::uninhabited_ty(tcx, ty, 0)
            {
                continue;
            }
            if let Ok(name) = self.types.blood(ty) {
                *counts.entry(name.clone()).or_default() += 1;
                rows.push((imp, ty, name));
            }
        }
        rows.retain(|(_, _, name)| counts[name] == 1);
        rows
    }

    // Equal Blood representations alone cannot prove dispatch. In particular,
    // Rust can select different implementations for T and &T.
    pub fn concrete_local_witness(
        &self,
        tr: DefId,
        actual: Ty<'tcx>,
    ) -> Option<(DefId, Ty<'tcx>)> {
        let tcx = self.types.tcx;
        // Generic local Iterator impls do not appear in witness_impls, whose
        // rows are identity-instantiated. Ask rustc to resolve the concrete
        // next method instead: the selected impl is the same one Rust uses
        // for every other Iterator operation on this implementor.
        if tcx.is_lang_item(tr, crate::LangItem::Iterator)
            && !actual.has_non_region_param()
            && let Some(next) = tcx.lang_items().get(crate::LangItem::IteratorNext)
        {
            let identity = ty::GenericArgs::identity_for_item(tcx, next);
            let args = tcx.mk_args_from_iter(identity.iter().enumerate().map(|(index, arg)| {
                if index == 0 { actual.into() } else { arg }
            }));
            if let Ok(Some(instance)) = ty::Instance::try_resolve(
                tcx,
                ty::TypingEnv::fully_monomorphized(),
                next,
                args,
            ) && let Some(imp) = tcx.impl_of_assoc(instance.def_id())
                && imp.is_local()
            {
                return Some((imp, actual));
            }
        }
        let erased = tcx.erase_and_anonymize_regions(actual);
        self.witness_impls(tr)
            .into_iter()
            .find(|(_, ty, _)| tcx.erase_and_anonymize_regions(*ty) == erased)
            .map(|(imp, ty, _)| (imp, ty))
    }

    // A private trait with only concrete float implementations fixes a finite
    // set of Rust instantiations. Cross-owner projections and repeated trait
    // bounds can then be resolved separately in each concrete body.
    fn float_dispatch(&self, key: Key<'tcx>) -> Option<(Operation<'tcx>, String)> {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        let tcx = self.types.tcx;
        let f = &self.functions[&key];
        if key.args.is_some()
            || tcx.def_kind(key.id) != DefKind::Fn
            || tcx.generics_of(key.id).count() != 1
            || f.error.is_some()
            || f.error_value
            || !f.owned.contains(&0)
            || !f.effects.mutable.is_empty()
        {
            return None;
        }
        let sig = normalized_signature(tcx, key).ok()?;
        let (&first, rest) = sig.inputs().split_first()?;
        let ty::Param(param) = first.kind() else {
            return None;
        };
        if !rest.iter().all(|ty| {
            (f.repeated_bound && *ty == first)
                || !ty.has_non_region_param()
                    && (ty.is_primitive()
                        || matches!(ty.kind(), ty::Adt(def, args)
                    if def.is_enum() && args.is_empty()))
                    && self.types.is_copy(*ty)
        }) || !matches!(sig.output().kind(), ty::Adt(def, args)
                if def.did().is_local() && args.len() == 1 && args[0].as_type() == Some(first))
        {
            return None;
        }
        let owner = f.traits.iter().find_map(|&(owner, index)| {
            if index != param.index
                || !private_float_candidate(tcx, owner)
                || (!f.repeated_bound
                    && tcx
                        .associated_items(owner)
                        .in_definition_order()
                        .any(|item| item.is_fn()))
            {
                return None;
            }
            let associated = associated_types(tcx, owner);
            let rows = self.witness_impls(owner);
            if rows.is_empty() || rows.len() != tcx.all_impls(owner).count() {
                return None;
            }
            let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
            for (_, ty, _) in rows {
                if !matches!(ty.kind(), ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64)) {
                    return None;
                }
                for &item in &associated {
                    self.types.blood(implemented_type(tcx, ty, item)?).ok()?;
                }
                let args = tcx.mk_args(&[ty.into()]);
                // A function may impose stricter bounds than the private
                // trait. Prove them for every row before requesting any body.
                for clause in tcx.param_env(key.id).caller_bounds() {
                    let predicate = ty::EarlyBinder::bind(tcx, clause)
                        .instantiate(tcx, args)
                        .skip_normalization();
                    let obligation = Obligation::new(
                        tcx,
                        ObligationCause::dummy(),
                        ty::ParamEnv::empty(),
                        predicate,
                    );
                    if !infcx.predicate_must_hold_modulo_regions(&obligation) {
                        return None;
                    }
                }
            }
            Some(owner)
        })?;
        let name = format!("baDispatch_{}", f.name);
        let mut inputs = Vec::new();
        let mut values = Vec::new();
        for (index, (arg, ty)) in f.params.iter().enumerate() {
            if sig.inputs()[index] == first {
                inputs.push(format!("move arg{index}: Self"));
                values.push(format!("move {arg}"));
            } else {
                inputs.push(format!("arg{index}: {ty}"));
                values.push(arg.clone());
            }
        }
        let result = replace_type_tokens(&f.output, &[(f.params[0].1.clone(), "Self".into())]);
        let call = format!(
            "{{\n    {}.{name}({})\n}}",
            trait_name(tcx, owner),
            values.join(", ")
        );
        let operation = Operation {
            owner,
            method: key.id,
            declaration: format!("fn {name}({}) -> {result}", inputs.join(", ")),
            name,
            result,
            arg_count: inputs.len(),
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            concrete_witness: false,
        };
        Some((operation, call))
    }

    // Private float dispatch and direct local defaults need concrete
    // specializations. Projected operations have their own dispatch type.
    pub fn default_targets(&self, op: &Operation<'tcx>) -> Vec<Key<'tcx>> {
        let tcx = self.types.tcx;
        let free_function = tcx.def_kind(op.method) == DefKind::Fn;
        if op.constant
            || op.projection.is_some()
            || !op.owner.is_local()
            || (!free_function
                && (tcx.trait_of_assoc(op.method) != Some(op.owner)
                    || !tcx.defaultness(op.method).has_value()
                    || !associated_types(tcx, op.owner).is_empty()))
        {
            return Vec::new();
        }
        let rows = self.witness_impls(op.owner);
        if rows
            .iter()
            .all(|(imp, _, _)| tcx.impl_item_implementor_ids(*imp).contains_key(&op.method))
        {
            return Vec::new();
        }
        rows.into_iter()
            .map(|(imp, ty, _)| self.witness_key(op, imp, ty))
            .collect()
    }

    fn witness_key(&self, op: &Operation, imp: DefId, ty: Ty<'tcx>) -> Key<'tcx> {
        let tcx = self.types.tcx;
        if let Some(&id) = tcx.impl_item_implementor_ids(imp).get(&op.method) {
            return Key::original(id);
        }
        if tcx.def_kind(op.method) == DefKind::Fn
            || (op.projection.is_none() && associated_types(tcx, op.owner).is_empty())
        {
            return Key {
                id: op.method,
                args: Some(tcx.mk_args(&[ty.into()])),
            };
        }
        Key::original(op.method)
    }

    // The specialization worklist visits witnesses after their generic users.
    // A blocked default or override must not discard a previously usable impl.
    fn validate_defaults(&mut self, ids: &[Key<'tcx>]) {
        loop {
            let mut changed = false;
            for &id in ids {
                let f = &self.functions[&id];
                if f.todo.is_none()
                    && f.operations.iter().any(|op| {
                        self.default_targets(op).iter().any(|key| {
                            !self
                                .functions
                                .get(key)
                                .is_some_and(|target| target.supports_operation(op))
                        })
                    })
                {
                    self.functions.get_mut(&id).unwrap().todo =
                        Some("inherited trait operation witness".into());
                    changed = true;
                }
            }
            if !changed {
                break;
            }
            self.propagate(ids);
        }
    }

    // Blood trait witnesses are all-or-nothing. A generic body can mention a
    // missing witness while it remains uninstantiated, but a caller that
    // instantiates it for a concrete local implementor must prove that every
    // operation row needed by that witness has a compatible body. Otherwise
    // the emitted package would typecheck only until the caller was used.
    pub fn range_iterator_operation_supported(
        &self,
        operation: &Operation<'tcx>,
        item: &str,
        reductions_safe: bool,
    ) -> bool {
        let tcx = self.types.tcx;
        tcx.is_lang_item(operation.method, crate::LangItem::IteratorNext)
            || (reductions_safe
                && tcx.item_name(operation.method).as_str() == "sum"
                && operation.result == item)
    }

    fn concrete_local_witness_supported(&self, owner: DefId, actual: Ty<'tcx>) -> bool {
        if self.types.tcx.lang_items().iterator_trait() == Some(owner)
            && self.types.integer_range(actual)
        {
            let Ok(implementor) = self.types.blood(actual) else {
                return false;
            };
            let ranges = self.std_range_iterator_impls.borrow();
            let Some((_, _, item, reductions)) = ranges.iter().find(|(_, name, _, _)| *name == implementor) else {
                return false;
            };
            // All users contribute methods to a single Blood trait.
            return self.functions.values()
                .filter(|f| f.todo.is_none())
                .flat_map(|f| &f.operations)
                .filter(|op| op.owner == owner)
                .all(|op| self.range_iterator_operation_supported(op, item, *reductions));
        }
        let Some((imp, implementor_ty)) = self.concrete_local_witness(owner, actual) else {
            return false;
        };
        let tcx = self.types.tcx;
        let is_iterator = tcx.lang_items().iterator_trait() == Some(owner);
        let mut implementor_context = None;
        if is_iterator {
            let mut supported = true;
            let imp_trait = tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization();
            let mut trait_substitutions = Vec::new();
            for formal in &tcx.generics_of(owner).own_params {
                if !encodes_trait_type_parameters(tcx, owner)
                    || !matches!(formal.kind, ty::GenericParamDefKind::Type { .. })
                    || formal.name == rustc_span::kw::SelfUpper
                {
                    continue;
                }
                let Some(actual) = imp_trait
                    .args
                    .get(formal.index as usize)
                    .and_then(|arg| arg.as_type())
                else {
                    supported = false;
                    break;
                };
                let Ok(actual) = self.types.blood(actual) else {
                    supported = false;
                    break;
                };
                trait_substitutions.push((ident(formal.name), actual));
            }
            let associated = associated_types(tcx, owner);
            let mut arguments = Vec::new();
            if supported {
                for &item in &associated {
                    let Some(implemented) = implemented_type(tcx, implementor_ty, item) else {
                        supported = false;
                        break;
                    };
                    let Ok(implemented) = self.types.blood(implemented) else {
                        supported = false;
                        break;
                    };
                    arguments.push(implemented);
                }
            }
            if supported
                && let Ok(implementor) = self.types.blood(implementor_ty)
            {
                implementor_context = Some((implementor, associated, arguments, trait_substitutions));
            }
        }
        let operations: BTreeMap<String, Operation<'_>> = self
            .functions
            .values()
            .filter(|function| function.todo.is_none())
            .flat_map(|function| function.operations.iter())
            .filter(|operation| operation.owner == owner)
            .map(|operation| (operation.name.clone(), operation.clone()))
            .collect();
        let mut seen = HashSet::new();
        for operation in operations.values() {
            if !seen.insert(operation.name.clone()) {
                continue;
            }
            let key = self.witness_key(operation, imp, implementor_ty);
            if self
                .functions
                .get(&key)
                .is_some_and(|target| target.supports_operation(operation))
            {
                continue;
            }
            if is_iterator
                && let Some((implementor, associated, arguments, trait_substitutions)) =
                    implementor_context.as_ref()
            {
                if let Some((assoc, _)) = operation.projection
                    && let Some(dispatch_ty) = implemented_type(tcx, implementor_ty, assoc)
                    && dispatch_ty.is_primitive()
                    && primitive_operation(
                        tcx.item_name(operation.method).as_str(),
                        operation.arg_count,
                    )
                    .is_some()
                    && operation_input_parts(&operation.declaration).is_some()
                {
                    continue;
                }
                if synthesized_iterator_try_fold(
                    tcx,
                    self,
                    operation,
                    imp,
                    implementor,
                    associated,
                    arguments,
                    trait_substitutions,
                )
                .is_some()
                    || synthesized_iterator_reduction(
                        tcx,
                        self,
                        operation,
                        imp,
                        implementor_ty,
                        implementor,
                        associated,
                        arguments,
                        trait_substitutions,
                    )
                    .is_some()
                {
                    continue;
                }
                let implemented = tcx.impl_item_implementor_ids(imp);
                let try_fold_overridden = tcx
                    .associated_items(owner)
                    .in_definition_order()
                    .find(|item| item.name().as_str() == "try_fold")
                    .is_some_and(|try_fold| implemented.contains_key(&try_fold.def_id));
                if (iterator_reduction_trait_default(tcx, operation, &operations).is_some()
                    || iterator_find_trait_default(tcx, operation, &operations).is_some()
                    || iterator_size_hint_trait_default(tcx, operation).is_some())
                    && !implemented.contains_key(&operation.method)
                    && (!try_fold_overridden
                        || iterator_size_hint_trait_default(tcx, operation).is_some())
                {
                    continue;
                }
            }
            return false;
        }
        true
    }

    fn validate_concrete_witnesses(&mut self, ids: &[Key<'tcx>]) {
        loop {
            let mut changed = false;
            for &id in ids {
                let unsupported = {
                    let function = &self.functions[&id];
                    function.todo.is_none()
                        && function
                            .concrete_witnesses
                            .iter()
                            .any(|&(owner, actual)| {
                                !self.concrete_local_witness_supported(owner, actual)
                            })
                };
                if unsupported {
                    self.functions.get_mut(&id).unwrap().todo =
                        Some("concrete trait witness".into());
                    changed = true;
                }
            }
            if changed {
                self.propagate(ids);
            } else {
                break;
            }
        }
    }

    fn body(&self, key: Key<'tcx>) -> (Code, Lower<'_, 'tcx>) {
        self.types
            .projections
            .replace(self.functions[&key].projections.clone());
        self.types
            .projection_types
            .replace(self.functions[&key].projection_types.clone());
        let previous_nested = self
            .types
            .nested_constants
            .replace(self.functions[&key].nested_constants.clone());
        let previous_substitutions = self
            .types
            .projection_substitutions
            .replace(self.functions[&key].projection_substitutions.clone());
        let previous_env = self
            .types
            .typing_env
            .replace(if self.functions[&key].legacy_copy {
                None
            } else {
                Some(ty::TypingEnv::post_analysis(self.types.tcx, key.id))
            });
        let mut lower = Lower::new(self, key);
        let body = self.types.tcx.hir_body_owned_by(key.id.expect_local());
        let dispatch_only = self.functions[&key].repeated_bound;
        let mut code = (if dispatch_only {
            Err(REPEATED_BOUND.into())
        } else if self.functions[&key].display_fmt {
            lower.fmt_root(body.value)
        } else if let Some(value) = &self.functions[&key].static_object {
            Ok(value.clone())
        } else if let Some(tag) = self.functions[&key].any_type_id {
            Ok(format!(
                "{{\n    BaAnyRef {{ object: this, tag: ({}u64, {}u64) }}\n}}",
                tag as u64,
                tag >> 64
            ))
        } else if let Some(setter) = &self.functions[&key].cell_setter {
            let params = &self.functions[&key].params;
            let owner = &params[0].0;
            let cell = &setter.cell;
            let field = &setter.field;
            let mut used = params.iter().map(|p| p.0.clone()).collect();
            let state = unique_name("baState".into(), &mut used);
            let value = unique_name("baValue".into(), &mut used);
            lower.expr(setter.rhs).map(|rhs| {
                format!(
                    "{{
    let {value} = {rhs}
    match move {owner}.{cell} {{
        .Some({state}) => {{
            {state}.{field} = {value}
            {owner}.{cell} = .Some(move {state})
        }},
        .None => {{ assert false }},
    }}
}}"
                )
            })
        } else if let Some(read) = self.types.rc_collection(body) {
            let function = &self.functions[&key];
            read.render(&function.params[0].0, function.error.as_deref())
        } else if let Some(read) = self.types.field_summary(body) {
            Ok(read.render(&self.functions[&key].params[0].0))
        } else if self.functions[&key].loan_projection.is_none()
            && let Ok(sig) = normalized_signature(self.types.tcx, key)
            && let Some((field, _)) = self.types.nested_view_getter(body, sig.output())
        {
            let owner = &self.functions[&key].params[0].0;
            Ok(format!("{{\n    ({owner}.{field}).clone()\n}}"))
        } else if self.functions[&key]
            .loan_projection
            .as_ref()
            .is_some_and(|loan| {
                matches!(
                    loan.kind,
                    LoanProjectionKind::Field(_) | LoanProjectionKind::EnumVariant(_)
                        | LoanProjectionKind::OptionalField(_)
                )
            })
        {
            lower.mutable_loan_body()
        } else if self.functions[&key].loan_projection.is_none()
            && normalized_signature(self.types.tcx, key)
                .map(|sig| {
                    self.types.mutable_loan_output(sig.output())
                        && !self.types.mutable_view_output(sig.output())
                })
                .unwrap_or(false)
        {
            Err("mutable loan projection".into())
        } else {
            lower.expr(body.value)
        })
        .map(|code| lower.wrap_prologue(code));
        self.types
            .projection_substitutions
            .replace(previous_substitutions);
        if code.is_ok()
            && let Some(blocked) = &lower.blocked
        {
            code = Err(blocked.clone());
        }
        // A local graph of shared cells needs the compiler's precise drop
        // edges. Discard any effects collected by the failed HIR attempt.
        if code.is_err() && !lower.fatal && lower.request.is_none() && lower.has_local_cells() {
            let mut fallback = Lower::new(self, key);
            if let Ok(machine) = fallback.local_cells() {
                code = Ok(machine);
                lower = fallback;
            }
        }
        self.types.nested_constants.replace(previous_nested);
        self.types.typing_env.replace(previous_env);
        if (dispatch_only || matches!(&code, Err(reason) if reason == "generic trait operation"))
            && lower.request.is_none()
            && !lower.fatal
            && let Some((operation, call)) = self.float_dispatch(key)
        {
            lower = Lower::new(self, key);
            for target in self.default_targets(&operation) {
                if !self.functions.contains_key(&target) {
                    lower.request = Some(target);
                    return (code, lower);
                }
                lower.calls.push(Call {
                    target,
                    handles_error: false,
                    origins: (0..operation.arg_count).map(Some).collect(),
                });
            }
            lower.operations.push(operation);
            code = Ok(call);
        }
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
        // Imported callees already have final effects from their own crate.
        let mut queue = ids.to_vec();
        queue.extend(
            callers
                .keys()
                .filter(|target| !target.id.is_local())
                .copied(),
        );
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

pub(crate) fn scalar_width(tcx: TyCtxt<'_>, ty: ty::Ty<'_>) -> Option<u64> {
    match ty.kind() {
        ty::Bool | ty::Int(ty::IntTy::I8) | ty::Uint(ty::UintTy::U8) => Some(8),
        ty::Int(ty::IntTy::I16) | ty::Uint(ty::UintTy::U16) => Some(16),
        ty::Char
        | ty::Int(ty::IntTy::I32)
        | ty::Uint(ty::UintTy::U32)
        | ty::Float(ty::FloatTy::F32) => Some(32),
        ty::Int(ty::IntTy::I64) | ty::Uint(ty::UintTy::U64) | ty::Float(ty::FloatTy::F64) => {
            Some(64)
        }
        ty::Int(ty::IntTy::Isize) | ty::Uint(ty::UintTy::Usize) => {
            Some(tcx.data_layout.pointer_size().bits())
        }
        _ => None,
    }
}

fn render_scalar(ty: ty::Ty<'_>, bits: u128, width: u64, suffix: &str) -> Result<String, String> {
    let signed = ((bits << (128 - width)) as i128) >> (128 - width);
    match ty.kind() {
        ty::Bool => Ok(if bits == 0 { "false" } else { "true" }.into()),
        ty::Int(_) => Ok(format!("({signed}{suffix})")),
        ty::Uint(_) | ty::Char => Ok(format!("{bits}{suffix}")),
        ty::Float(ty::FloatTy::F32) => Ok(format!("f32.from_bits({bits})")),
        ty::Float(ty::FloatTy::F64) => Ok(format!("f64.from_bits({bits})")),
        _ => Err(format!("constant type {ty}")),
    }
}

fn replace_type_tokens(text: &str, replacements: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if token.is_empty() {
            return;
        }
        if let Some((_, replacement)) = replacements.iter().find(|(name, _)| name == token) {
            out.push_str(replacement);
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            token.push(c);
        } else {
            flush(&mut token, &mut out);
            out.push(c);
        }
    }
    flush(&mut token, &mut out);
    out
}

fn trait_type_parameters(tcx: TyCtxt<'_>, id: DefId) -> Vec<String> {
    if !encodes_trait_type_parameters(tcx, id) {
        return Vec::new();
    }
    tcx.generics_of(id)
        .own_params
        .iter()
        .filter(|param| {
            matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                && param.name != rustc_span::kw::SelfUpper
        })
        .map(|param| ident(param.name))
        .collect()
}

fn concrete_operation_type(
    text: &str,
    tcx: TyCtxt<'_>,
    associated: &[DefId],
    arguments: &[String],
    trait_substitutions: &[(String, String)],
    implementor: &str,
) -> String {
    let mut replacements: Vec<_> = trait_substitutions.to_vec();
    replacements.extend(
        associated
            .iter()
            .zip(arguments)
            .map(|(&item, argument)| (projection_name(tcx, "Self", item), argument.clone())),
    );
    replacements.push(("Self".into(), implementor.into()));
    replace_type_tokens(text, &replacements)
}

fn split_type_list(inside: &str) -> Option<Vec<String>> {
    if inside.trim().is_empty() {
        return Some(Vec::new());
    }
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut parens = 0usize;
    let mut brackets = 0usize;
    let mut angles = 0usize;
    for (index, c) in inside.char_indices() {
        match c {
            '(' => parens += 1,
            ')' => parens = parens.checked_sub(1)?,
            '[' => brackets += 1,
            ']' => brackets = brackets.checked_sub(1)?,
            '<' => angles += 1,
            '>' => angles = angles.saturating_sub(1),
            ',' if parens == 0 && brackets == 0 && angles == 0 => {
                parts.push(inside[start..index].trim().to_owned());
                start = index + 1;
            }
            _ => (),
        }
    }
    if parens != 0 || brackets != 0 {
        return None;
    }
    parts.push(inside[start..].trim().to_owned());
    Some(parts)
}

fn operation_input_parts_named(declaration: &str) -> Option<Vec<(&'static str, String, String)>> {
    let start = declaration.find('(')? + 1;
    let mut depth = 1usize;
    let mut end = 0usize;
    for (index, c) in declaration.char_indices().skip(start) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = index;
                    break;
                }
            }
            _ => (),
        }
    }
    if end == 0 {
        return None;
    }
    split_type_list(&declaration[start..end])?
        .iter()
        .map(|part| {
            let (name, ty) = part.split_once(':')?;
            let name = name.trim();
            let (mode, name) = if let Some(name) = name.strip_prefix("mut ") {
                ("mut ", name.trim())
            } else if let Some(name) = name.strip_prefix("move ") {
                ("move ", name.trim())
            } else {
                ("", name)
            };
            Some((mode, name.to_owned(), ty.trim().to_owned()))
        })
        .collect()
}

fn operation_input_parts(declaration: &str) -> Option<Vec<(&'static str, String)>> {
    Some(
        operation_input_parts_named(declaration)?
            .into_iter()
            .map(|(mode, _, ty)| (mode, ty))
            .collect(),
    )
}

fn function_type_parts(ty: &str) -> Option<(Vec<(&'static str, String)>, String)> {
    let ty = ty.trim();
    if !ty.starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    let mut end = 0usize;
    for (index, c) in ty.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    end = index;
                    break;
                }
            }
            _ => (),
        }
    }
    if end == 0 {
        return None;
    }
    let result = ty[end + 1..].trim().strip_prefix("->")?.trim().to_owned();
    let inputs = split_type_list(&ty[1..end])?
        .into_iter()
        .map(|part| {
            let part = part.trim();
            let (mode, ty) = if let Some(rest) = part.strip_prefix("mut ") {
                ("mut ", rest.trim())
            } else if let Some(rest) = part.strip_prefix("move ") {
                ("move ", rest.trim())
            } else {
                ("", part)
            };
            (mode, ty.to_owned())
        })
        .collect();
    Some((inputs, result))
}

fn copy_text_type(ty: &str) -> bool {
    matches!(
        ty.trim(),
        "u8" | "u16"
            | "u32"
            | "u64"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "f32"
            | "f64"
            | "bool"
            | "char"
            | "str"
    )
}

fn adapt_function_value(value: &str, operation_ty: &str, callee_ty: &str) -> Option<String> {
    if operation_ty == callee_ty {
        return Some(value.to_owned());
    }
    let (operation_inputs, operation_result) = function_type_parts(operation_ty)?;
    let (callee_inputs, callee_result) = function_type_parts(callee_ty)?;
    if operation_result != callee_result
        || operation_inputs.len() != callee_inputs.len()
        || operation_inputs
            .iter()
            .zip(&callee_inputs)
            .any(|((_, operation_ty), (_, callee_ty))| operation_ty != callee_ty)
    {
        return None;
    }
    let mut parameters = Vec::new();
    let mut arguments = Vec::new();
    for (index, ((operation_mode, ty), (callee_mode, _))) in
        operation_inputs.iter().zip(&callee_inputs).enumerate()
    {
        let name = format!("baAdapt{index}");
        parameters.push(format!("{callee_mode}{name}: {ty}"));
        if operation_mode == &"move " && callee_mode != &"move " && !copy_text_type(ty) {
            return None;
        }
        arguments.push(format!("{operation_mode}{name}"));
    }
    Some(format!(
        "{{ ({}) -> {} => {}({}) }}",
        parameters.join(", "),
        operation_result,
        value,
        arguments.join(", ")
    ))
}

fn result_type_parts(ty: &str) -> Option<(&str, &str)> {
    let inner = ty.strip_prefix("std.Result<")?.strip_suffix('>')?;
    let mut depth = 0usize;
    let mut split = None;
    for (index, ch) in inner.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 && split.is_none() => split = Some(index),
            _ => {}
        }
    }
    let index = split?;
    let (ok, err) = inner.split_at(index);
    Some((ok.trim(), err[1..].trim()))
}

fn control_flow_type_parts(ty: &str) -> Option<(&str, &str)> {
    let inner = ty
        .strip_prefix("Ext_std__ops__ControlFlow<")?
        .strip_suffix('>')?;
    let mut depth = 0usize;
    let mut split = None;
    for (index, ch) in inner.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 && split.is_none() => split = Some(index),
            _ => {}
        }
    }
    let index = split?;
    let (break_ty, continue_ty) = inner.split_at(index);
    Some((break_ty.trim(), continue_ty[1..].trim()))
}

// The pinned rustc Iterator::try_fold default is exactly a loop over next:
// the callback error stops iteration before another next, while the final
// output wraps the residual accumulator in the Try type.  Emit that loop for
// the concrete Result instantiation after rustc resolution proves that the
// implementor did not override try_fold.
fn synthesized_iterator_try_fold<'tcx>(
    tcx: TyCtxt<'tcx>,
    program: &Program<'tcx>,
    operation: &Operation<'tcx>,
    imp: DefId,
    implementor: &str,
    associated: &[DefId],
    arguments: &[String],
    trait_substitutions: &[(String, String)],
) -> Option<String> {
    if !tcx.is_lang_item(operation.owner, crate::LangItem::Iterator)
        || tcx.item_name(operation.method).as_str() != "try_fold"
    {
        return None;
    }
    let implemented = tcx.impl_item_implementor_ids(imp);
    if implemented.contains_key(&operation.method) {
        return None;
    }
    let mut items = tcx.associated_items(operation.owner).in_definition_order();
    let step_method = items.find(|item| item.name().as_str() == "next")?.def_id;
    let step_impl = implemented.get(&step_method)?;
    let step = program.functions.get(&Key::original(*step_impl))?;
    if step.todo.is_some()
        || !step.effects.needs.is_empty()
        || !step.effects.fails.is_empty()
        || step.params.len() != 1
        || !step.effects.mutable.contains(&0)
    {
        return None;
    }
    let item_index = associated
        .iter()
        .position(|item| tcx.item_name(*item).as_str() == "Item")?;
    let item_ty = &arguments[item_index];
    if step.output != format!("Option<{item_ty}>") {
        return None;
    }
    let inputs = operation_input_parts_named(&operation.declaration)?;
    if inputs.len() != operation.arg_count || inputs.len() != 3 {
        return None;
    }
    let concrete_inputs: Vec<(&'static str, String, String)> = inputs
        .iter()
        .map(|(mode, name, ty)| {
            (
                *mode,
                name.clone(),
                concrete_operation_type(
                    ty,
                    tcx,
                    associated,
                    arguments,
                    trait_substitutions,
                    implementor,
                ),
            )
        })
        .collect();
    let result = concrete_operation_type(
        &operation.result,
        tcx,
        associated,
        arguments,
        trait_substitutions,
        implementor,
    );
    let (success, try_shape) = if let Some((success, _)) = result_type_parts(&result) {
        (success, 0)
    } else if let Some(output) = result
        .strip_prefix("Option<")
        .and_then(|inner| inner.strip_suffix('>'))
    {
        // rustc's pinned Try implementation for Option<T> branches None to
        // early None and reconstructs the final value as Some(output).
        (output, 1)
    } else if let Some((_, continue_ty)) = control_flow_type_parts(&result) {
        // ControlFlow::branch keeps the break payload in the outer Break and
        // from_output reconstructs Continue(output) in the pinned impl.
        (continue_ty, 2)
    } else {
        return None;
    };
    let accumulator_ty = &concrete_inputs[1].2;
    if success != accumulator_ty {
        return None;
    }
    let (callback_inputs, callback_result) = function_type_parts(&concrete_inputs[2].2)?;
    if callback_result != result
        || callback_inputs.len() != 2
        || callback_inputs[0].1 != *accumulator_ty
        || callback_inputs[1].1 != *item_ty
    {
        return None;
    }
    let params = concrete_inputs
        .iter()
        .map(|(mode, name, ty)| format!("{mode}{name}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    let acc_mode = callback_inputs[0].0;
    let item_mode = callback_inputs[1].0;
    let step_call = format!("move {}(mut arg0)", step.name);
    let (continue_variant, break_match, final_wrap) = match try_shape {
        1 => (
            "Some",
            format!(".None => return {result}.None"),
            format!("{result}.Some(baAcc)"),
        ),
        2 => (
            "Continue",
            format!(".Break(baError) => return {result}.Break {{ field0: baError }}"),
            format!("{result}.Continue {{ field0: baAcc }}"),
        ),
        _ => (
            "Ok",
            format!(".Err(baError) => return {result}.Err(baError)"),
            format!("{result}.Ok(baAcc)"),
        ),
    };
    Some(format!(
        "fn {}({}) -> {} {{
    let baAcc: {} = arg1
    loop {{
        match {} {{
            .Some(baItem) => {{
                match arg2({}baAcc, {}baItem) {{
                    .{}(baNextAcc) => {{ baAcc = baNextAcc }},
                    {}
                }}
            }},
            .None => break
        }}
    }}
    {}
}}",
        operation.name,
        params,
        result,
        accumulator_ty,
        step_call,
        acc_mode,
        item_mode,
        continue_variant,
        break_match,
        final_wrap
    ))
}

fn instantiated_step_output<'tcx>(
    tcx: TyCtxt<'tcx>,
    program: &Program<'tcx>,
    imp: DefId,
    implementor_ty: Ty<'tcx>,
    step: &Function<'tcx>,
) -> Option<String> {
    let substitutions = impl_type_substitutions(tcx, imp, implementor_ty);
    if substitutions.is_empty() {
        return Some(step.output.clone());
    }
    let mut replacements = Vec::new();
    for (_, (name, actual)) in &substitutions {
        replacements.push((name.clone(), program.types.blood(*actual).ok()?));
    }
    for (name, (_, owner_index, item)) in &step.projection_sources {
        let (_, owner_ty) = substitutions.get(owner_index)?;
        let implemented = implemented_type(tcx, *owner_ty, *item)?;
        replacements.push((name.clone(), program.types.blood(implemented).ok()?));
    }
    Some(replace_type_tokens(&step.output, &replacements))
}

fn synthesized_iterator_reduction<'tcx>(
    tcx: TyCtxt<'tcx>,
    program: &Program<'tcx>,
    operation: &Operation<'tcx>,
    imp: DefId,
    implementor_ty: Ty<'tcx>,
    implementor: &str,
    associated: &[DefId],
    arguments: &[String],
    trait_substitutions: &[(String, String)],
) -> Option<String> {
    let double_ended = tcx.crate_name(operation.owner.krate).as_str() == "core"
        && tcx.item_name(operation.owner).as_str() == "DoubleEndedIterator";
    let iterator = tcx.is_lang_item(operation.owner, crate::LangItem::Iterator);
    if !iterator && !double_ended {
        return None;
    }
    let method_name = tcx.item_name(operation.method).as_str().to_owned();
    let folding = matches!(method_name.as_str(), "fold" | "rfold");
    let extremum = matches!(method_name.as_str(), "min" | "max");
    let terminal = iterator && matches!(method_name.as_str(), "count" | "last");
    if !folding && !extremum && !terminal && !matches!(method_name.as_str(), "all" | "any") {
        return None;
    }
    if (method_name.as_str() == "rfold") != double_ended
        || (folding && method_name.as_str() == "fold" && !iterator)
    {
        return None;
    }
    let implemented = tcx.impl_item_implementor_ids(imp);
    if implemented.contains_key(&operation.method) {
        return None;
    }
    let step_name = if double_ended { "next_back" } else { "next" };
    let mut items = tcx.associated_items(operation.owner).in_definition_order();
    let step_method = items.find(|item| item.name().as_str() == step_name)?.def_id;
    if matches!(method_name.as_str(), "all" | "any") {
        let mut items = tcx.associated_items(operation.owner).in_definition_order();
        if let Some(try_fold) = items.find(|item| item.name().as_str() == "try_fold")
            && implemented.contains_key(&try_fold.def_id)
        {
            return None;
        }
    }
    if extremum || terminal {
        // Iterator::{min,max} dispatch through reduce, whose default body in
        // turn dispatches through fold. count and last dispatch through fold
        // directly. Synthesizing any inherited method here is exact only when
        // every method on that dispatch chain keeps its rustc default.
        let dependencies: &[&str] = if extremum { &["reduce", "fold"] } else { &["fold"] };
        for dependency in dependencies {
            if tcx
                .associated_items(operation.owner)
                .in_definition_order()
                .find(|item| item.name().as_str() == *dependency)
                .is_some_and(|dependency| implemented.contains_key(&dependency.def_id))
            {
                return None;
            }
        }
    }
    let step_impl = implemented.get(&step_method)?;
    let step = program.functions.get(&Key::original(*step_impl))?;
    if step.todo.is_some()
        || !step.effects.needs.is_empty()
        || !step.effects.fails.is_empty()
        || step.params.len() != 1
        || !step.effects.mutable.contains(&0)
    {
        return None;
    }
    let item_index = associated
        .iter()
        .position(|item| tcx.item_name(*item).as_str() == "Item")?;
    let item_ty = &arguments[item_index];
    let step_output = instantiated_step_output(tcx, program, imp, implementor_ty, step)?;
    if step_output != format!("Option<{item_ty}>") {
        return None;
    }
    if terminal {
        let Some(item_rust) = implemented_type(tcx, implementor_ty, associated[item_index]) else {
            return None;
        };
        if item_rust.needs_drop(tcx, ty::TypingEnv::fully_monomorphized()) {
            return None;
        }
    }
    let inputs = operation_input_parts_named(&operation.declaration)?;
    let expected_inputs = if folding {
        3
    } else if extremum || terminal {
        1
    } else {
        2
    };
    if inputs.len() != operation.arg_count || inputs.len() != expected_inputs {
        return None;
    }
    let concrete_inputs: Vec<(&'static str, String, String)> = inputs
        .iter()
        .map(|(mode, name, ty)| {
            (
                *mode,
                name.clone(),
                concrete_operation_type(
                    ty,
                    tcx,
                    associated,
                    arguments,
                    trait_substitutions,
                    implementor,
                ),
            )
        })
        .collect();
    let result = concrete_operation_type(
        &operation.result,
        tcx,
        associated,
        arguments,
        trait_substitutions,
        implementor,
    );
    let params = concrete_inputs
        .iter()
        .map(|(mode, name, ty)| format!("{mode}{name}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    let input_name = if folding || extremum || terminal { "baInput" } else { "arg0" };
    let step_call = format!("move {}(mut {input_name})", step.name);
    let mut lines = Vec::new();
    if extremum {
        if result != format!("Option<{item_ty}>")
            || !matches!(
                item_ty.as_str(),
                "u8" | "u16" | "u32" | "u64" | "i8" | "i16" | "i32" | "i64" | "f32" | "f64"
            )
        {
            return None;
        }
        lines.push("let baInput = arg0".to_owned());
        lines.push(format!("let baAcc: Option<{item_ty}> = .None"));
        let select = if method_name.as_str() == "max" {
            // Ord::max returns the second argument on equality.
            "if baItem < baBest { .Some(baBest) } else { .Some(baItem) }"
        } else {
            // Ord::min returns the first argument on equality.
            "if baItem < baBest { .Some(baItem) } else { .Some(baBest) }"
        };
        lines.push(format!(
            "loop {{
    match {step_call} {{
        .Some(baItem) => {{ baAcc = match baAcc {{ .Some(baBest) => {select}, .None => .Some(baItem) }} }},
        .None => break
    }}
}}"
        ));
        lines.push("baAcc".into());
    } else if terminal {
        lines.push("let baInput = arg0".to_owned());
        if method_name.as_str() == "count" {
            if result != "u64" {
                return None;
            }
            lines.push("let baAcc: u64 = 0u64".to_owned());
            lines.push(format!(
                "loop {{
    match {step_call} {{
        .Some(baItem) => {{ baAcc = baAcc + 1u64 }},
        .None => break
    }}
}}"
            ));
        } else {
            if result != format!("Option<{item_ty}>") {
                return None;
            }
            lines.push(format!("let baAcc: Option<{item_ty}> = .None"));
            lines.push(format!(
                "loop {{
    match {step_call} {{
        .Some(baItem) => {{ baAcc = .Some(baItem) }},
        .None => break
    }}
}}"
            ));
        }
        lines.push("baAcc".into());
    } else if folding {
        let (callback_inputs, callback_result) =
            function_type_parts(&concrete_inputs[2].2)?;
        lines.push("let baInput = arg0".to_owned());
        if callback_inputs.len() != 2 || callback_result != result {
            return None;
        }
        let accumulator_ty = &concrete_inputs[1].2;
        if *accumulator_ty != result {
            return None;
        }
        lines.push(format!("let baAcc: {result} = arg1"));
        let acc_mode = callback_inputs[0].0;
        let item_mode = callback_inputs[1].0;
        lines.push(format!(
            "loop {{\n    match {step_call} {{\n        .Some(baItem) => {{ baAcc = arg2({acc_mode}baAcc, {item_mode}baItem) }},\n        .None => break\n    }}\n}}"
        ));
        lines.push("baAcc".into());
    } else {
        let (callback_inputs, callback_result) =
            function_type_parts(&concrete_inputs[1].2)?;
        if callback_inputs.len() != 1 || callback_result != "bool" || result != "bool" {
            return None;
        }
        let item_mode = callback_inputs[0].0;
        let initial = if method_name.as_str() == "all" {
            "true"
        } else {
            "false"
        };
        lines.push(format!("let baAcc: bool = {initial}"));
        let call = format!("arg1({item_mode}baItem)");
        let update = if method_name.as_str() == "all" {
            format!("if !{call} {{ baAcc = false; break }}")
        } else {
            format!("if {call} {{ baAcc = true; break }}")
        };
        lines.push(format!(
            "loop {{\n    match {step_call} {{\n        .Some(baItem) => {{ {update} }},\n        .None => break\n    }}\n}}"
        ));
        lines.push("baAcc".into());
    }
    Some(format!(
        "fn {}({}) -> {} {{\n    {}\n}}",
        operation.name,
        params,
        result,
        lines.join("\n    ")
    ))
}

fn iterator_size_hint_trait_default(
    tcx: TyCtxt<'_>,
    operation: &Operation<'_>,
) -> Option<String> {
    if !tcx.is_lang_item(operation.owner, crate::LangItem::Iterator)
        || tcx.item_name(operation.method).as_str() != "size_hint"
        || operation.result != "(u64, Option<u64>)"
    {
        return None;
    }
    let inputs = operation_input_parts_named(&operation.declaration)?;
    if inputs.len() != operation.arg_count || inputs.len() != 1 {
        return None;
    }
    // The pinned default neither inspects nor consumes the receiver.
    Some(format!(
        "{} {{ (0u64, Option<u64>.None) }}",
        operation.declaration
    ))
}

fn iterator_reduction_trait_default(
    tcx: TyCtxt<'_>,
    operation: &Operation<'_>,
    operations: &BTreeMap<String, Operation<'_>>,
) -> Option<String> {
    if !tcx.is_lang_item(operation.owner, crate::LangItem::Iterator)
        || !matches!(tcx.item_name(operation.method).as_str(), "all" | "any")
        || !operations
            .values()
            .any(|operation| tcx.item_name(operation.method).as_str() == "next")
    {
        return None;
    }
    let inputs = operation_input_parts_named(&operation.declaration)?;
    if inputs.len() != operation.arg_count || inputs.len() != 2 {
        return None;
    }
    let (callback_inputs, callback_result) = function_type_parts(&inputs[1].2)?;
    if callback_inputs.len() != 1 || callback_result != "bool" || operation.result != "bool" {
        return None;
    }
    let item_mode = callback_inputs[0].0;
    let all = tcx.item_name(operation.method).as_str() == "all";
    let initial = if all { "true" } else { "false" };
    let call = format!("arg1({item_mode}baItem)");
    let update = if all {
        format!("if !{call} {{ baAcc = false; break }}")
    } else {
        format!("if {call} {{ baAcc = true; break }}")
    };
    Some(format!(
        "{} {{
    let baAcc: bool = {initial}
    loop {{
    match Self.next(mut arg0) {{
        .Some(baItem) => {{ {update} }},
        .None => break
    }}
}}
    baAcc
}}",
        operation.declaration
    ))
}

fn iterator_find_trait_default<'tcx>(
    tcx: TyCtxt<'tcx>,
    operation: &Operation<'tcx>,
    operations: &BTreeMap<String, Operation<'tcx>>,
) -> Option<String> {
    if !tcx.is_lang_item(operation.owner, crate::LangItem::Iterator)
        || tcx.item_name(operation.method).as_str() != "find"
        || !operations
            .values()
            .any(|operation| tcx.item_name(operation.method).as_str() == "next")
    {
        return None;
    }
    let inputs = operation_input_parts_named(&operation.declaration)?;
    if inputs.len() != operation.arg_count || inputs.len() != 2 {
        return None;
    }
    let (callback_inputs, callback_result) = function_type_parts(&inputs[1].2)?;
    if callback_inputs.len() != 1 || callback_result != "bool" {
        return None;
    }
    let (item_mode, item_ty) = &callback_inputs[0];
    if operation.result != format!("Option<{item_ty}>") {
        return None;
    }
    let call = format!("arg1({item_mode}baItem)");
    Some(format!(
        "{} {{
    let baFound: {} = .None
    loop {{
    match Self.next(mut arg0) {{
        .Some(baItem) => {{ if {call} {{ baFound = .Some(baItem); break }} }},
        .None => break
    }}
}}
    baFound
}}",
        operation.declaration, operation.result
    ))
}

fn primitive_trait_implementor_valid(trait_path: &str, implementor: &str) -> bool {
    let float = matches!(implementor, "f32" | "f64");
    let unsigned = implementor.starts_with('u');
    if unsigned && matches!(trait_path, "core::ops::Neg" | "std::ops::Neg") {
        return false;
    }
    if float
        && matches!(
            trait_path,
            "core::cmp::Eq"
                | "std::cmp::Eq"
                | "core::cmp::Ord"
                | "std::cmp::Ord"
                | "core::hash::Hash"
                | "std::hash::Hash"
                | "core::ops::Not"
                | "std::ops::Not"
                | "core::ops::Shl"
                | "std::ops::Shl"
                | "core::ops::Shr"
                | "std::ops::Shr"
                | "core::ops::BitAnd"
                | "std::ops::BitAnd"
                | "core::ops::BitOr"
                | "std::ops::BitOr"
                | "core::ops::BitXor"
                | "std::ops::BitXor"
                | "core::ops::ShlAssign"
                | "std::ops::ShlAssign"
                | "core::ops::ShrAssign"
                | "std::ops::ShrAssign"
                | "core::ops::BitAndAssign"
                | "std::ops::BitAndAssign"
                | "core::ops::BitOrAssign"
                | "std::ops::BitOrAssign"
                | "core::ops::BitXorAssign"
                | "std::ops::BitXorAssign"
        )
    {
        return false;
    }
    true
}

fn primitive_operation(method: &str, args: usize) -> Option<&'static str> {
    match (method, args) {
        ("eq", 2) => Some("=="),
        ("ne", 2) => Some("!="),
        ("lt", 2) => Some("<"),
        ("le", 2) => Some("<="),
        ("gt", 2) => Some(">"),
        ("ge", 2) => Some(">="),
        ("add", 2) => Some("+"),
        ("sub", 2) => Some("-"),
        ("mul", 2) => Some("*"),
        ("div", 2) => Some("/"),
        ("rem", 2) => Some("%"),
        ("bitand", 2) => Some("&"),
        ("bitor", 2) => Some("|"),
        ("bitxor", 2) => Some("^"),
        ("shl", 2) => Some("<<"),
        ("shr", 2) => Some(">>"),
        ("add_assign", 2) => Some("+="),
        ("sub_assign", 2) => Some("-="),
        ("mul_assign", 2) => Some("*="),
        ("div_assign", 2) => Some("/="),
        ("rem_assign", 2) => Some("%="),
        ("bitand_assign", 2) => Some("&="),
        ("bitor_assign", 2) => Some("|="),
        ("bitxor_assign", 2) => Some("^="),
        ("shl_assign", 2) => Some("<<="),
        ("shr_assign", 2) => Some(">>="),
        ("not", 1) => Some("~"),
        ("neg", 1) => Some("-"),
        _ => None,
    }
}

fn primitive_operator_valid(operator: &str, implementor: &str) -> bool {
    let float = matches!(implementor, "f32" | "f64");
    !(float
        && matches!(
            operator,
            "&" | "|" | "^" | "<<" | ">>" | "&=" | "|=" | "^=" | "<<=" | ">>=" | "~"
        ))
}

fn primitive_operation_body(operator: &str, arg_count: usize, input_types: &[String]) -> String {
    if arg_count == 1 {
        return format!("({operator}arg0)");
    }
    let shift = matches!(operator, "<<" | ">>" | "<<=" | ">>=");
    let converted = shift && input_types.len() == 2 && input_types[0] != input_types[1];
    let rhs = if converted {
        format!("arg1.to_{}()", input_types[0])
    } else {
        "arg1".into()
    };
    let operation = if operator.ends_with('=') {
        format!("arg0 {operator} {rhs}")
    } else {
        format!("(arg0 {operator} {rhs})")
    };
    if !converted {
        return operation;
    }
    // The conversion can wrap a count that Rust rejects.
    let width = input_types[0].trim_start_matches(|c: char| !c.is_ascii_digit());
    let lower = if input_types[1].starts_with('i') {
        "assert arg1 >= 0; "
    } else {
        ""
    };
    format!("{lower}assert arg1 < {width}; {operation}")
}

fn constant_value<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
    args: ty::GenericArgsRef<'tcx>,
) -> Result<String, String> {
    let env = ty::TypingEnv::fully_monomorphized();
    let ty = tcx
        .try_normalize_erasing_regions(env, tcx.type_of(id).instantiate(tcx, args))
        .map_err(|_| "unresolved associated constant type")?;
    let width = scalar_width(tcx, ty).ok_or("unsupported associated scalar")?;
    let constant = rustc_middle::mir::UnevaluatedConst::new(id, args);
    let value = tcx
        .const_eval_resolve(env, constant, rustc_span::DUMMY_SP)
        .map_err(|_| format!("unevaluated constant {}", tcx.def_path_str(id)))?;
    let bits = value
        .try_to_bits(Size::from_bits(width))
        .ok_or("aggregate associated constant")?;
    let suffix = match ty.kind() {
        ty::Bool => "",
        ty::Int(ty::IntTy::I8) => "i8",
        ty::Int(ty::IntTy::I16) => "i16",
        ty::Int(ty::IntTy::I32) => "i32",
        ty::Int(ty::IntTy::I64) => "i64",
        ty::Int(ty::IntTy::Isize) => "i64",
        ty::Uint(ty::UintTy::U8) => "u8",
        ty::Uint(ty::UintTy::U16) => "u16",
        ty::Uint(ty::UintTy::U32) => "u32",
        ty::Uint(ty::UintTy::U64) => "u64",
        ty::Uint(ty::UintTy::Usize) => "u64",
        ty::Char => "u32",
        _ => "",
    };
    render_scalar(ty, bits, width, suffix)
}

// A projection can be an argument of the trait rather than its Self
// type. Resolve the entire concrete trait reference, including the
// direction of the conversion, and use only an existing translated body.
fn projected_static_key<'tcx>(
    tcx: TyCtxt<'tcx>,
    method: DefId,
    assoc: DefId,
    site: ty::GenericArgsRef<'tcx>,
    projected: Ty<'tcx>,
) -> Option<Key<'tcx>> {
    let mut types = [site[0].as_type()?, site[1].as_type()?];
    let index = match (types[0].is_primitive(), types[1].is_primitive()) {
        (true, false) => 1,
        (false, true) => 0,
        _ => return None,
    };
    let ty::Alias(_, alias) = types[index].kind() else {
        return None;
    };
    if !matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == assoc)
        || alias.args.len() != 1
    {
        return None;
    }
    types[index] = projected;
    let args = tcx.mk_args(&[types[0].into(), types[1].into()]);
    let env = ty::TypingEnv::fully_monomorphized();
    let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
    Some(Key {
        id: instance.def_id(),
        args: (!instance.args.is_empty()).then_some(instance.args),
    })
}

fn operator_impl<'tcx>(tcx: TyCtxt<'tcx>, tr: DefId, ty: ty::Ty<'tcx>) -> Option<DefId> {
    let candidates: Vec<_> = tcx
        .all_impls(tr)
        .filter(|&imp| tcx.type_of(imp).instantiate_identity().skip_normalization() == ty)
        .collect();
    if let [only] = candidates[..] {
        return Some(only);
    }
    candidates.into_iter().find(|&imp| {
        tcx.impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization()
            .args
            .types()
            .all(|arg| arg == ty)
    })
}

fn unique_name(base: String, used: &mut HashSet<String>) -> String {
    // Blood identifiers are limited to 128 bytes. Keep a readable prefix and
    // a stable FNV-1a fingerprint of the complete Rust-derived name.
    let base = if base.len() <= 120 {
        base
    } else {
        let mut hash = 0xcbf29ce484222325u64;
        for byte in base.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        let mut end = 100.min(base.len());
        while !base.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}_ba{hash:016x}", &base[..end])
    };
    let mut name = base.clone();
    let mut n = 1;
    while !used.insert(name.clone()) {
        n += 1;
        name = format!("{base}_{n}");
    }
    name
}

fn impl_type_substitutions<'tcx>(
    tcx: TyCtxt<'tcx>,
    imp: DefId,
    actual: Ty<'tcx>,
) -> HashMap<u32, (String, Ty<'tcx>)> {
    fn walk<'tcx>(
        formal: Ty<'tcx>,
        actual: Ty<'tcx>,
        out: &mut HashMap<u32, (String, Ty<'tcx>)>,
    ) -> bool {
        if let ty::Param(param) = formal.kind() {
            return match out.get(&param.index) {
                Some((_, earlier)) if *earlier != actual => false,
                Some(_) => true,
                None => {
                    out.insert(
                        param.index,
                        (type_param_name(param.name, param.index), actual),
                    );
                    true
                }
            };
        }
        if formal.peel_refs() == actual.peel_refs()
            && !formal.has_non_region_param()
        {
            return true;
        }
        match (formal.kind(), actual.kind()) {
            (ty::Ref(_, formal_inner, fm), ty::Ref(_, actual_inner, am)) if fm == am => {
                walk(*formal_inner, *actual_inner, out)
            }
            (ty::Slice(formal_inner), ty::Slice(actual_inner)) => {
                walk(*formal_inner, *actual_inner, out)
            }
            (ty::Array(formal_inner, formal_len), ty::Array(actual_inner, actual_len)) => {
                formal_len == actual_len && walk(*formal_inner, *actual_inner, out)
            }
            (ty::Tuple(formals), ty::Tuple(actuals)) if formals.len() == actuals.len() => {
                formals.iter().zip(actuals.iter()).all(|(f, a)| walk(f, a, out))
            }
            (ty::Adt(formal_def, formal_args), ty::Adt(actual_def, actual_args))
                if formal_def == actual_def && formal_args.len() == actual_args.len() =>
            {
                formal_args.iter().zip(actual_args.iter()).all(|(f, a)| {
                    match (f.as_type(), a.as_type()) {
                        (Some(f), Some(a)) => walk(f, a, out),
                        (None, None) => f == a,
                        _ => false,
                    }
                })
            }
            _ => !formal.has_non_region_param() && formal == actual,
        }
    }
    let formal = tcx.type_of(imp).instantiate_identity().skip_normalization();
    let mut out = HashMap::new();
    if formal.has_non_region_param() && !walk(formal, actual, &mut out) {
        return HashMap::new();
    }
    out
}

// The type can come from the impl of a supertrait, as MinInt::Unsigned does
// for Int.
pub(crate) fn implemented_type<'tcx>(
    tcx: TyCtxt<'tcx>,
    implementor: Ty<'tcx>,
    item: DefId,
) -> Option<Ty<'tcx>> {
    if tcx.generics_of(item).count() != 1 || implementor.has_non_region_param() {
        return None;
    }
    let projection = Ty::new_projection(tcx, ty::IsRigid::No, item, [implementor]);
    tcx.try_normalize_erasing_regions(
        ty::TypingEnv::fully_monomorphized(),
        ty::Unnormalized::new_wip(projection),
    )
    .ok()
    .filter(|ty| !ty.has_aliases())
}

// `Fuse<I>` is a plain two-state adapter in core. Its Iterator behavior can
// therefore be forwarded without assuming anything about the representation
// of `I`. `cycle` is translated structurally at the call site instead: an
// exact implementation would have to move the receiver into the result,
// which Blood rejects inside a generic trait impl.

pub(crate) fn fuse_reduction_loop(
    witness: &str,
    place: &str,
    inner: &str,
    current: &str,
    item: &str,
    outcome: &str,
    test: &str,
    all: bool,
) -> String {
    let initial = if all { "true" } else { "false" };
    let condition = if all {
        format!("if !{test} {{ {outcome} = false; break }}")
    } else {
        format!("if {test} {{ {outcome} = true; break }}")
    };
    format!(
        "let {outcome} = {initial}
    loop {{
        match move {place}.iter {{
            .Some({inner}) => {{
                let {current} = {inner}
                match {witness}.next(mut {current}) {{
                    .Some({item}) => {{
                        {place}.iter = .Some({current})
                        {condition}
                    }},
                    .None => {{
                        {place}.iter = .None
                        break
                    }},
                }}
            }},
            .None => {{
                {place}.iter = .None
                break
            }},
        }}
    }}
    {outcome}"
    )
}

fn fuse_iterator_implementation<'tcx>(
    tcx: TyCtxt<'tcx>,
    name: &str,
    operations: &BTreeMap<String, Operation<'tcx>>,
) -> Option<String> {
    let mut methods = Vec::<String>::new();
    for operation in operations.values() {
        if iterator_find_trait_default(tcx, operation, operations).is_some() {
            continue;
        }
        let reduction = matches!(tcx.item_name(operation.method).as_str(), "all" | "any")
            .then(|| {
                let inputs = operation_input_parts(&operation.declaration)?;
                let (_, callback_ty) = inputs.get(1)?;
                let (callback_inputs, callback_result) = function_type_parts(callback_ty)?;
                if callback_inputs.len() != 1 || callback_result != "bool" {
                    return None;
                }
                let item_mode = callback_inputs[0].0;
                let all = tcx.item_name(operation.method).as_str() == "all";
                let body = fuse_reduction_loop(
                    name,
                    "arg0",
                    "baFuseInner",
                    "baFuseCurrent",
                    "baFuseItem",
                    "baFuseReductionOut",
                    &format!("arg1({item_mode}baFuseItem)"),
                    all,
                );
                let declaration = replace_type_tokens(
                    &operation.declaration,
                    &[("Self_Item".into(), "I_Item".into())],
                );
                Some(format!(
                    "{} {{\n    {}\n}}",
                    declaration,
                    body.replace('\n', "\n    ")
                ))
            })
            .flatten();
        let method = if let Some(reduction) = reduction {
            reduction
        } else if matches!(tcx.item_name(operation.method).as_str(), "all" | "any") {
            return None;
        } else {
            match operation.name.as_str() {
                "count" => format!(
                    "fn count(move arg0: Self) -> u64 {{
    match move arg0.iter {{
        .Some(inner) => {name}.count(move inner),
        .None => 0u64,
    }}
}}"
                ),
                "item_clone" => "fn item_clone(arg0: I_Item) -> I_Item {
    BaTrait_std_clone_Clone.clone_op(arg0)
}"
                .into(),
                "item_cmp" => format!(
                    "fn item_cmp(arg0: I_Item, arg1: I_Item) -> Ext_std__cmp__Ordering {{
    {name}.item_cmp<I>(arg0, arg1)
}}"
                ),
                "item_lt" => format!(
                    "fn item_lt(arg0: I_Item, arg1: I_Item) -> bool {{
    {name}.item_lt<I>(arg0, arg1)
}}"
                ),
                "item_collect_Vec_Self_Item_" | "collect_Vec_Self_Item_" => format!(
                    "fn {}(move arg0: Self) -> Vec<I_Item> {{
    let out: Vec<I_Item> = []
    while true {{
        match {name}.next(mut arg0) {{
            .Some(v) => out.push(v),
            .None => break,
        }}
    }}
    out
}}",
                    operation.name
                ),
                "last" => format!(
                    "fn last(move arg0: Self) -> Option<I_Item> {{
    match move arg0.iter {{
        .Some(inner) => {name}.last(move inner),
        .None => .None,
    }}
}}"
                ),

                "next" => format!(
                    "fn next(mut arg0: Self) -> Option<I_Item> {{
    match move arg0.iter {{
        .Some(inner) => {{
            let cur = inner
            let out = {name}.next(mut cur)
            arg0.iter = if out.is_some() {{ .Some(cur) }} else {{ .None }}
            out
        }},
        .None => {{
            arg0.iter = .None
            .None
        }},
    }}
}}"
                ),
                "nth" => format!(
                    "fn nth(mut arg0: Self, move arg1: u64) -> Option<I_Item> {{
    match move arg0.iter {{
        .Some(inner) => {{
            let cur = inner
            let out = {name}.nth(mut cur, move arg1)
            arg0.iter = if out.is_some() {{ .Some(cur) }} else {{ .None }}
            out
        }},
        .None => {{
            arg0.iter = .None
            .None
        }},
    }}
}}"
                ),
                "size_hint" => format!(
                    "fn size_hint(arg0: Self) -> (u64, Option<u64>) {{
    match arg0.iter {{
        .Some(inner) => {name}.size_hint(inner),
        .None => (0u64, .Some(0u64)),
    }}
}}"
                ),
                "enumerate" => "fn enumerate(move arg0: Self) -> Ext_std__iter__Enumerate<Self> {
    Ext_std__iter__Enumerate<Self> { iter: arg0, count: 0 }
}"
                .into(),
                "fuse" => "fn fuse(move arg0: Self) -> Ext_std__iter__Fuse<Self> {
    Ext_std__iter__Fuse<Self> { iter: .Some(arg0) }
}"
                .into(),
                "skip" => "fn skip(move arg0: Self, move arg1: u64) -> Ext_std__iter__Skip<Self> {
    Ext_std__iter__Skip<Self> { iter: arg0, n: arg1 }
}"
                .into(),
                "take" => "fn take(move arg0: Self, move arg1: u64) -> Ext_std__iter__Take<Self> {
    Ext_std__iter__Take<Self> { iter: arg0, n: arg1 }
}"
                .into(),
                _ => return None,
            }
        };
        methods.push(method);
    }
    let item_param = if operations
        .values()
        .any(|operation| operation.name == "item_clone")
    {
        "I_Item: BaTrait_std_clone_Clone"
    } else {
        "I_Item"
    };
    Some(format!(
        "impl<{item_param}, I: {name}<I_Item>> {name}<I_Item> for Ext_std__iter__Fuse<I> {{
    {}
}}",
        methods.join("\n    ")
    ))
}

// Cloning Fuse clones the live inner iterator when one remains. A fused-out
// adapter stays fused out.
fn fuse_clone_implementation(operations: &BTreeMap<String, Operation>) -> Option<String> {
    let mut methods = Vec::<String>::new();
    for operation in operations.values() {
        let method = match operation.name.as_str() {
            "clone_op" => "fn clone_op(arg0: Self) -> Self {
    Ext_std__iter__Fuse<I> {
        iter: match arg0.iter {
            .Some(inner) => .Some(BaTrait_std_clone_Clone.clone_op(inner)),
            .None => .None,
        },
    }
}"
            .into(),
            _ => return None,
        };
        methods.push(method);
    }
    Some(format!(
        "impl<I: BaTrait_std_clone_Clone> BaTrait_std_clone_Clone for Ext_std__iter__Fuse<I> {{
    {}
}}",
        methods.join("\n    ")
    ))
}

const LIBM_UNARY: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "exp", "exp2", "log",
    "log2", "log10",
];
const LIBM_BINARY: &[&str] = &["atan2", "fmod", "pow"];

pub fn libm_symbol(symbol: &str, output: Ty<'_>, arity: usize) -> bool {
    let base = match output.kind() {
        ty::Float(ty::FloatTy::F32) => symbol.strip_suffix('f'),
        ty::Float(ty::FloatTy::F64) => Some(symbol),
        _ => None,
    };
    base.is_some_and(|name| match arity {
        1 => LIBM_UNARY.contains(&name),
        2 => LIBM_BINARY.contains(&name),
        _ => false,
    })
}

fn libm_service() -> String {
    let mut service = String::from("extern service BaFfi {\n");
    for (ty, suffix) in [("f64", ""), ("f32", "f")] {
        for name in LIBM_UNARY.iter().chain(LIBM_BINARY) {
            let args = match *name {
                "atan2" => format!("y: {ty}, x: {ty}"),
                name if LIBM_BINARY.contains(&name) => format!("x: {ty}, y: {ty}"),
                _ => format!("x: {ty}"),
            };
            let symbol = format!("{name}{suffix}");
            service.push_str(&format!("    fn {symbol}({args}) -> {ty} = \"{symbol}\"\n"));
        }
    }
    service.push('}');
    service
}

pub fn translate(tcx: TyCtxt<'_>, workspace: Option<&crate::workspace::Workspace>) -> Value {
    let mut types = Types {
        tcx,
        views: HashMap::new(),
        enum_views: HashMap::new(),
        imported_crates: HashSet::new(),
        imported_functions: HashSet::new(),
        names: HashMap::new(),
        helpers: Default::default(),
        witness_declarations: Default::default(),
        opaque_fields: Default::default(),
        io_error_used: false.into(),
        cow_str_used: false.into(),
        fmt_radix_used: false.into(),
        cow_bytes_used: false.into(),
        projections: Default::default(),
        projection_types: Default::default(),
        nested_constants: Default::default(),
        projection_substitutions: Default::default(),
        typing_env: std::cell::RefCell::new(None),
        external_definitions: Default::default(),
        external_validating: Default::default(),
        implementations: HashMap::new(),
        trait_implementations: HashMap::new(),
        all_trait_impls: HashMap::new(),
    };
    let mut functions = HashMap::new();
    if let Some(workspace) = workspace {
        workspace.import(tcx, &mut types, &mut functions);
    }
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
                if tr.def_id.is_local() {
                    types.all_trait_impls.entry(tr.def_id).or_default().push(id);
                }
                // PartialEq's RHS is erased in the Blood witness. Only an
                // exact Self/Self pair can supply its two Self arguments.
                if tcx.is_lang_item(tr.def_id, crate::LangItem::PartialEq)
                    && !tcx.is_automatically_derived(id)
                    && tr.self_ty() == tr.args.type_at(1)
                    && matches!(tr.self_ty().kind(), ty::Adt(adt, _) if adt.did().is_local())
                    && !tr.self_ty().has_non_region_param()
                {
                    types
                        .trait_implementations
                        .entry(tr.def_id)
                        .or_default()
                        .push(id);
                }
                let double_ended = tcx.crate_name(tr.def_id.krate).as_str() == "core"
                    && tcx.item_name(tr.def_id).as_str() == "DoubleEndedIterator";
                let std_iterator =
                    tcx.is_lang_item(tr.def_id, crate::LangItem::Iterator) || double_ended;
                let concrete_local_iterator = std_iterator
                    && matches!(tr.self_ty().kind(), ty::Adt(adt, args) if adt.did().is_local() && args.is_empty());
                let concrete_local_deref = tcx.lang_items().deref_trait() == Some(tr.def_id)
                    && matches!(tr.self_ty().kind(), ty::Adt(adt, args) if adt.did().is_local() && args.is_empty());
                if (tr.def_id.is_local() || concrete_local_iterator || concrete_local_deref)
                    && tr.args.types().count() == 1
                    && !tr.self_ty().has_non_region_param()
                {
                    types
                        .trait_implementations
                        .entry(tr.def_id)
                        .or_default()
                        .push(id);
                    if tr.def_id.is_local()
                        && matches!(tr.self_ty().kind(), ty::Adt(adt, args) if adt.did().is_local() && args.is_empty())
                    {
                        types.implementations.entry(tr.def_id).or_default().push(id);
                    }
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
                // Raw identifiers only exist as whole Blood names.
                base.trim_start_matches("r#")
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
        // Reserve the prefixes used by generated declarations.
        let base = if ["BaError", "BaOpaque", "BaTrait_", "BaConst_", "BaMarker_", "BaVariant_"]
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
    let mut definitions = Vec::new();
    let mut pruned_structs = Vec::new();
    // Remove unavailable field types transitively before lowering any signatures.
    loop {
        let size = data.len();
        data.retain(|&id| match types.declaration(id) {
            Ok(_) => true,
            Err(reason) => {
                diagnostics.push(format!("{}: {reason}", tcx.def_path_str(id)));
                if let Some(name) = types.names.remove(&id) {
                    match tcx.def_kind(id) {
                        DefKind::Struct => pruned_structs.push((id, name)),
                        DefKind::Enum if tcx.generics_of(id).count() == 0 => {
                            let base = format!("{}View", name.trim_start_matches("r#"));
                            types.enum_views.insert(id, unique_name(base, &mut used));
                        }
                        _ => (),
                    }
                }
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
        let text = types.declaration(id).unwrap();
        if !text.is_empty() {
            definitions.push(text);
        }
    }
    types.prepare_views(pruned_structs, &ids, |name| unique_name(name, &mut used));
    let mut errors = BTreeMap::new();
    let needed_trait_map = needed_trait_uses(tcx, &ids, &types.all_trait_impls);
    let empty_traits = TraitUses::default();
    let required_traits = |id: DefId| needed_trait_map.get(&id).unwrap_or(&empty_traits);
    let mut ids: Vec<_> = ids.into_iter().map(Key::original).collect();
    let mut program = Program {
        types,
        functions,
        into_string: std::cell::Cell::new(false),
        std_vec_deref_blanket: std::cell::Cell::new(false),
        std_deref_impls: std::cell::RefCell::new(Vec::new()),
        std_to_string_impls: std::cell::RefCell::new(Vec::new()),
        std_range_iterator_impls: std::cell::RefCell::new(Vec::new()),
        cross_impls: std::cell::RefCell::new(Vec::new()),
        global_names: used,
    };
    for &key in &ids {
        let mut f = Function {
            name: program.types.names[&key.id].clone(),
            ..Function::default()
        };
        f.todo = f
            .signature(&program.types, key, &mut errors, required_traits(key.id))
            .err();
        if f.todo.is_some() && f.copy_relaxed {
            let name = f.name.clone();
            f = Function {
                name,
                legacy_copy: true,
                ..Function::default()
            };
            f.todo = f
                .signature(&program.types, key, &mut errors, required_traits(key.id))
                .err();
        }
        program.functions.insert(key, f);
    }
    // A concrete body may request further instances. Insert signatures
    // before visiting their bodies so recursion reuses the same node.
    // Limit chains of newly requested instances, never the number of
    // independent lengths that can specialize the same function.
    let mut depths = vec![0usize; ids.len()];
    let mut cursor = 0;
    let mut seed_map: HashMap<Key, Vec<ty::TraitRef<'_>>> = HashMap::new();
    let mut edge_list: Vec<(Key, Key, ty::GenericArgsRef<'_>)> = Vec::new();
    while cursor < ids.len() {
        let id = ids[cursor];
        if program.functions[&id].todo.is_some() {
            cursor += 1;
            continue;
        }
        let mut lowered = program.body(id);
        let trait_risk = lowered.0.is_ok()
            && lowered.1.operations.iter().any(|operation| {
                operation.concrete_witness
                    || primitive_operation(
                        tcx.item_name(operation.method).as_str(),
                        operation.arg_count,
                    )
                    .is_some()
            });
        if (lowered.0.is_err() || trait_risk)
            && program.functions[&id].copy_relaxed
            && lowered.1.request.is_none()
            && !lowered.1.fatal
        {
            drop(lowered.1);
            let name = program.functions[&id].name.clone();
            let mut retry = Function {
                name,
                legacy_copy: true,
                ..Function::default()
            };
            retry.todo = retry
                .signature(&program.types, id, &mut errors, required_traits(id.id))
                .err();
            let signature_todo = retry.todo.is_some();
            program.functions.insert(id, retry);
            if signature_todo {
                cursor += 1;
                continue;
            }
            lowered = program.body(id);
        }
        let (body, lower) = lowered;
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
                name: unique_name(stem, &mut program.global_names),
                ..Function::default()
            };
            let depth = depths[cursor] + 1;
            f.todo = if tcx.recursion_limit().value_within_limit(depth) {
                f.signature(&program.types, key, &mut errors, required_traits(key.id))
                    .err()
            } else {
                Some("specialization recursion limit".into())
            };
            program.functions.insert(key, f);
            depths.push(depth);
            ids.push(key);
            continue;
        }
        let projection_trait_conflict = body.is_ok()
            && lower.operations.iter().any(|operation| {
                program.functions[&id]
                    .projection_equalized_params
                    .iter()
                    .any(|index| {
                        program.functions[&id]
                            .traits
                            .contains(&(operation.owner, *index))
                    })
            });
        let storable = lower.storable.clone();
        let fused_iterator_params: Vec<u32> = lower
            .fused_iterator_params
            .borrow()
            .iter()
            .copied()
            .collect();
        let propagated_refs: Vec<ty::TraitRef<'_>> = lower.propagated_refs.borrow().clone();
        let propagation_edges: Vec<(DefId, ty::GenericArgsRef<'_>)> =
            lower.propagation_edges.borrow().clone();
        seed_map.entry(id).or_default().extend(propagated_refs);
        for (target, args) in propagation_edges {
            edge_list.push((id, Key::original(target), args));
        }
        let (effects, calls, operations, concrete_witnesses) = (
            lower.effects,
            lower.calls,
            lower.operations,
            lower.concrete_witnesses,
        );
        let f = program.functions.get_mut(&id).unwrap();
        for name in storable {
            for declaration in &mut f.generics {
                if declaration == &name {
                    *declaration = format!("{name}: std.Storable");
                } else if let Some((head, _)) = declaration.split_once(':')
                    && head.trim() == name
                    && !declaration.contains("std.Storable")
                {
                    declaration.push_str(" + std.Storable");
                }
            }
        }
        if !fused_iterator_params.is_empty()
            && let Some(item) = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)
        {
            let iterator = tcx.parent(item);
            let iterator_name = trait_name(tcx, iterator);
            let clone_name = trait_name(
                tcx,
                tcx.lang_items()
                    .clone_trait()
                    .expect("Clone is a lang item"),
            );
            for index in fused_iterator_params {
                let generics = tcx.generics_of(id.id);
                let Some(param) = (0..generics.count())
                    .map(|i| generics.param_at(i, tcx))
                    .find(|param| param.index == index)
                else {
                    continue;
                };
                let owner = type_param_name(param.name, index);
                let projection_owner = projection_owner_name(param.name, index);
                let item_name = projection_name(tcx, projection_owner, item);
                let item_argument = f
                    .projection_types
                    .get(&item_name)
                    .cloned()
                    .unwrap_or_else(|| item_name.clone());
                ensure_generic_bound(&mut f.generics, &owner, &clone_name);
                ensure_generic_bound(
                    &mut f.generics,
                    &owner,
                    &format!("{iterator_name}<{item_argument}>"),
                );
                if item_argument == item_name {
                    ensure_generic_bound(&mut f.generics, &item_name, &clone_name);
                }
            }
        }
        f.operations = operations;
        f.concrete_witnesses = concrete_witnesses;
        f.todo = if projection_trait_conflict {
            Some("projected trait witness equality".into())
        } else {
            body.err()
        };
        f.effects = effects;
        f.calls = calls;
        cursor += 1;
    }

    // Propagated trait requirements must be visible in every caller's
    // signature: Blood resolves witnesses textually, so a requirement the
    // solver proves inside one body has to be re-declared at every level of
    // the call chain. Seeds are recorded during lowering in terms of each
    // function's own generics; propagate them along the recorded call edges,
    // substituting the call-site arguments, until a fixpoint (recursion and
    // SCCs included). The proofs compose because rustc typechecked the whole
    // crate: every caller satisfies the callee's Rust-level bounds, so any
    // fact provable in the callee stays provable in the caller.
    let mut requirements: HashMap<Key, Vec<ty::TraitRef<'_>>> = HashMap::new();
    for (key, refs) in seed_map {
        let entry = requirements.entry(key).or_default();
        for reference in refs {
            if !entry.contains(&reference) {
                entry.push(reference);
            }
        }
    }
    let mut unconverged = false;
    for round in 0..64 {
        let mut changed = false;
        for (caller, callee, args) in &edge_list {
            let Some(callee_requirements) = requirements.get(callee).cloned() else {
                continue;
            };
            for requirement in callee_requirements {
                let instantiated = ty::EarlyBinder::bind(tcx, requirement)
                    .instantiate(tcx, args)
                    .skip_normalization();
                if !instantiated.self_ty().has_non_region_param() {
                    continue;
                }
                let entry = requirements.entry(*caller).or_default();
                if !entry.contains(&instantiated) {
                    entry.push(instantiated);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
        unconverged = round == 63;
    }

    // Write the final requirements into the signatures. A requirement is
    // writable only when its self type is a type parameter of the function —
    // directly or through a projection already abstracted as a synthetic
    // parameter — and every trait argument converts. Anything else is a
    // hard TODO: emitting the body without the bound would produce code
    // Blood rejects.
    let mut writes: Vec<(Key, String, String)> = Vec::new();
    let mut unwritable: HashSet<Key> = HashSet::new();
    for (key, refs) in &requirements {
        if program.functions[key].todo.is_some() {
            continue;
        }
        let heads: Vec<String> = program.functions[key]
            .generics
            .iter()
            .map(|declaration| {
                declaration
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string()
            })
            .collect();
        for requirement in refs {
            let self_ty = requirement.self_ty();
            // A concrete self type needs no propagation: the witness is
            // resolved against the concrete implementations of the program.
            if !self_ty.has_non_region_param() {
                continue;
            }
            let owner = match self_ty.kind() {
                ty::Param(param) => Some(type_param_name(param.name, param.index)),
                ty::Alias(_, alias)
                    if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                        && let ty::Param(owner_param) = alias.args.type_at(0).kind() =>
                {
                    Some(projection_name(
                        tcx,
                        projection_owner_name(owner_param.name, owner_param.index),
                        assoc,
                    ))
                }
                _ => None,
            };
            let tr = requirement.def_id;
            let mut writable = owner
                .as_ref()
                .is_some_and(|name| heads.iter().any(|head| head == name));
            let mut bound = trait_name(tcx, tr);
            if writable && encodes_trait_type_parameters(tcx, tr) {
                let mut arguments = Vec::new();
                for arg in requirement.args.iter().skip(1) {
                    if arg.as_region().is_some() {
                        continue;
                    }
                    let Some(arg_ty) = arg.as_type() else {
                        writable = false;
                        break;
                    };
                    match propagation_type_string(tcx, &program.types, arg_ty) {
                        Ok(text) => {
                            // A parameter or projection argument is meaningful
                            // only if the synthetic parameter exists in this
                            // signature.
                            if (matches!(arg_ty.kind(), ty::Param(_) | ty::Alias(..))
                                && arg_ty.has_non_region_param())
                                && !heads.iter().any(|head| head == &text)
                            {
                                writable = false;
                                break;
                            }
                            arguments.push(text);
                        }
                        Err(_) => {
                            writable = false;
                            break;
                        }
                    }
                }
                if writable && !arguments.is_empty() {
                    bound = format!("{bound}<{}>", arguments.join(", "));
                }
            }
            if writable {
                writes.push((*key, owner.unwrap(), bound));
            } else {
                unwritable.insert(*key);
            }
        }
    }
    // Blood has one implementation of a trait per type: a parameter cannot
    // carry two instances of the same parameterized trait.
    for (at, (key, owner, bound)) in writes.iter().enumerate() {
        let Some((base, _)) = bound.split_once('<') else {
            continue;
        };
        let clashes =
            |other: &str| other.split_once('<').is_some_and(|(b, _)| b == base) && other != bound;
        let declared = program.functions[key].generics.iter().any(|declaration| {
            declaration.split_once(':').is_some_and(|(head, bounds)| {
                head.trim() == owner.as_str()
                    && bounds.split(" + ").any(|other| clashes(other.trim()))
            })
        });
        if declared
            || writes[..at]
                .iter()
                .any(|(k, o, other)| k == key && o == owner && clashes(other))
        {
            unwritable.insert(*key);
        }
    }
    if unconverged {
        for (caller, _, _) in &edge_list {
            if requirements.contains_key(caller) {
                unwritable.insert(*caller);
            }
        }
    }
    for key in &unwritable {
        if let Some(f) = program.functions.get_mut(key)
            && f.todo.is_none()
        {
            f.todo = Some("propagated trait requirement not writable in signature".into());
        }
    }
    for (key, owner, bound) in writes {
        if unwritable.contains(&key) {
            continue;
        }
        if let Some(f) = program.functions.get_mut(&key) {
            ensure_generic_bound(&mut f.generics, &owner, &bound);
        }
    }

    for (ty, name) in &errors {
        definitions.push(format!("pub struct {name} {{ value: {ty} }}"));
    }
    if program.types.fmt_radix_used.get() {
        // Rust prints the two's complement digits of the bit pattern for
        // binary/octal/hex integer holes; callers widen the same-width
        // unsigned bit cast, so extraction here is plain unsigned division.
        // Zero prints as "0" because the first frame emits its own digit.
        definitions.push(
            "fn baFmtRadix(mut buf: str, v: u64, radix: u64, upper: bool) {\n\
             if v >= radix {\n\
             baFmtRadix(mut buf, v / radix, radix, upper)\n\
             }\n\
             let d = v % radix\n\
             if d < 10 {\n\
             std.text.push_char(mut buf, std.text.Char((48 + d).to_u32()))\n\
             } else if upper {\n\
             std.text.push_char(mut buf, std.text.Char((55 + d).to_u32()))\n\
             } else {\n\
             std.text.push_char(mut buf, std.text.Char((87 + d).to_u32()))\n\
             }\n\
             }"
            .replace("\\n", "\n"),
        );
    }
    if program.types.cow_str_used.get() {
        definitions.push(
            "pub enum BaCowStr { Borrowed { field0: str }, Owned { field0: str } }".to_owned(),
        );
        definitions.push("fn baCowStrIntoOwned(move cow: BaCowStr) -> str { match cow { .Borrowed { field0: x } => move x, .Owned { field0: x } => move x } }".to_owned());
        definitions.push("fn baCowStrRead(cow: BaCowStr) -> str { match cow { .Borrowed { field0: x } => (x).clone(), .Owned { field0: x } => (x).clone() } }".to_owned());
        definitions.push("fn baCowStrClone(cow: BaCowStr) -> BaCowStr { match cow { .Borrowed { field0: x } => BaCowStr.Borrowed { field0: (x).clone() }, .Owned { field0: x } => BaCowStr.Owned { field0: (x).clone() } } }".to_owned());
        definitions.push("fn baCowStrIsBorrowed(cow: BaCowStr) -> bool { match cow { .Borrowed { field0: x } => true, .Owned { field0: x } => false } }".to_owned());
        definitions.push("fn baCowStrIsOwned(cow: BaCowStr) -> bool { match cow { .Borrowed { field0: x } => false, .Owned { field0: x } => true } }".to_owned());
    }
    if program.types.cow_bytes_used.get() {
        definitions.push(
            "pub enum BaCowBytes { Borrowed { field0: Vec<u8> }, Owned { field0: Vec<u8> } }"
                .to_owned(),
        );
        definitions.push("fn baCowBytesIntoOwned(move cow: BaCowBytes) -> Vec<u8> { match cow { .Borrowed { field0: x } => move x, .Owned { field0: x } => move x } }".to_owned());
        definitions.push("fn baCowBytesRead(cow: BaCowBytes) -> Vec<u8> { match cow { .Borrowed { field0: x } => (x).clone(), .Owned { field0: x } => (x).clone() } }".to_owned());
        definitions.push("fn baCowBytesClone(cow: BaCowBytes) -> BaCowBytes { match cow { .Borrowed { field0: x } => BaCowBytes.Borrowed { field0: (x).clone() }, .Owned { field0: x } => BaCowBytes.Owned { field0: (x).clone() } } }".to_owned());
    }
    if program.types.io_error_used.get() {
        definitions.push("@derive(Copy, Eq)\npub enum BaIoErrorKind { NotFound, PermissionDenied, ConnectionRefused, ConnectionReset, HostUnreachable, NetworkUnreachable, ConnectionAborted, NotConnected, AddrInUse, AddrNotAvailable, NetworkDown, BrokenPipe, AlreadyExists, WouldBlock, NotADirectory, IsADirectory, DirectoryNotEmpty, ReadOnlyFilesystem, FilesystemLoop, StaleNetworkFileHandle, InvalidInput, InvalidData, TimedOut, WriteZero, StorageFull, NotSeekable, QuotaExceeded, FileTooLarge, ResourceBusy, ExecutableFileBusy, Deadlock, CrossesDevices, TooManyLinks, InvalidFilename, ArgumentListTooLong, Interrupted, Unsupported, UnexpectedEof, OutOfMemory, InProgress, TooManyOpenFiles, InputOutputError, Other, Uncategorized }".to_owned());
        definitions.push("pub struct BaIoError { kind: BaIoErrorKind, message: str }".to_owned());
        definitions.push(
            "fn baIoErrorKindMessage(kind: BaIoErrorKind) -> str { match kind { .NotFound => \"entity not found\", .PermissionDenied => \"permission denied\", .ConnectionRefused => \"connection refused\", .ConnectionReset => \"connection reset\", .HostUnreachable => \"host unreachable\", .NetworkUnreachable => \"network unreachable\", .ConnectionAborted => \"connection aborted\", .NotConnected => \"not connected\", .AddrInUse => \"address in use\", .AddrNotAvailable => \"address not available\", .NetworkDown => \"network down\", .BrokenPipe => \"broken pipe\", .AlreadyExists => \"entity already exists\", .WouldBlock => \"operation would block\", .NotADirectory => \"not a directory\", .IsADirectory => \"is a directory\", .DirectoryNotEmpty => \"directory not empty\", .ReadOnlyFilesystem => \"read-only filesystem or storage medium\", .FilesystemLoop => \"filesystem loop or indirection limit (e.g. symlink loop)\", .StaleNetworkFileHandle => \"stale network file handle\", .InvalidInput => \"invalid input parameter\", .InvalidData => \"invalid data\", .TimedOut => \"timed out\", .WriteZero => \"write zero\", .StorageFull => \"no storage space\", .NotSeekable => \"seek on unseekable file\", .QuotaExceeded => \"quota exceeded\", .FileTooLarge => \"file too large\", .ResourceBusy => \"resource busy\", .ExecutableFileBusy => \"executable file busy\", .Deadlock => \"deadlock\", .CrossesDevices => \"cross-device link or rename\", .TooManyLinks => \"too many links\", .InvalidFilename => \"invalid filename\", .ArgumentListTooLong => \"argument list too long\", .Interrupted => \"operation interrupted\", .Unsupported => \"unsupported\", .UnexpectedEof => \"unexpected end of file\", .OutOfMemory => \"out of memory\", .InProgress => \"in progress\", .TooManyOpenFiles => \"too many open files\", .InputOutputError => \"input/output error\", .Other => \"other error\", .Uncategorized => \"uncategorized error\" } }".to_owned(),
        );
    }

    program.propagate(&ids);
    // Inferred mutability can invalidate a previously legal coercion. Recheck
    // call sites with final effects before committing any generated body.
    let mut bodies = HashMap::new();
    for &id in &ids {
        if program.functions[&id].todo.is_none() {
            let (initial_body, initial_lower) = program.body(id);
            let fatal = initial_lower.fatal;
            let mut lowered = initial_body;
            let mut final_operations = initial_lower.operations;
            let mut final_concrete_witnesses = initial_lower.concrete_witnesses;
            if lowered.is_err() && program.functions[&id].copy_relaxed && !fatal {
                let name = program.functions[&id].name.clone();
                let mut retry = Function {
                    name,
                    legacy_copy: true,
                    ..Function::default()
                };
                retry.todo = retry
                    .signature(&program.types, id, &mut errors, required_traits(id.id))
                    .err();
                let signature_todo = retry.todo.clone();
                program.functions.insert(id, retry);
                if let Some(reason) = signature_todo {
                    lowered = Err(reason);
                } else {
                    let (retried_body, retried_lower) = program.body(id);
                    lowered = retried_body;
                    final_operations = retried_lower.operations;
                    final_concrete_witnesses = retried_lower.concrete_witnesses;
                }
            }
            match lowered {
                Ok(body) => {
                    // The final lowering can differ from the speculative pass
                    // after copy-signature relaxation. Keep the operations it
                    // actually emitted; otherwise a virtual call can be missing
                    // from the trait declaration even though the body uses it.
                    let function = program.functions.get_mut(&id).unwrap();
                    function.operations = final_operations;
                    function.concrete_witnesses = final_concrete_witnesses;
                    bodies.insert(id, body);
                }
                Err(reason) => program.functions.get_mut(&id).unwrap().todo = Some(reason),
            }
        }
    }
    program.propagate(&ids);
    program.validate_defaults(&ids);
    program.validate_concrete_witnesses(&ids);
    // The Clone witness copy insertion is only visible in the lowered body,
    // so the witness requirement propagates to callers here, where every
    // body is available. Copy implies Clone in Rust: the bound only restates
    // what the parameter already guarantees.
    let clone_witness_name = tcx
        .lang_items()
        .clone_trait()
        .map(|id| crate::types::trait_name(tcx, id));
    let mut clone_needing = HashSet::new();
    for &id in &ids {
        if bodies
            .get(&id)
            .is_some_and(|body| body.contains(".clone_op("))
        {
            clone_needing.insert(id);
        }
    }
    loop {
        let mut grew = false;
        for &id in &ids {
            if clone_needing.contains(&id) {
                continue;
            }
            if program.functions[&id]
                .calls
                .iter()
                .any(|c| clone_needing.contains(&c.target))
            {
                clone_needing.insert(id);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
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
        if f.todo.is_none() && f.read_dispatch.get() {
            definitions.push(f.code(&bodies[&id], false, true, None, true));
        }
        let code = match &f.todo {
            Some(reason) => format!("// TODO {path} at {loc}: {reason}").replace(['\n', '\r'], " "),
            None => f.code(
                &bodies[&id],
                tcx.visibility(id.id).is_public(),
                program
                    .functions
                    .values()
                    .any(|g| g.calls.iter().any(|c| c.target == id)),
                if clone_needing.contains(&id) {
                    clone_witness_name.as_deref()
                } else {
                    None
                },
                false,
            ),
        };
        let calls: Vec<_> = f
            .calls
            .iter()
            .map(|c| &program.functions[&c.target].name)
            .collect();
        let mut item = json!({"name":name, "rust":path, "location":loc, "todo":f.todo,
            "calls":calls, "needs":f.effects.needs, "fails":f.effects.fails, "mut_params":f.effects.mutable,
            "verifiable":f.todo.is_none() && f.verifiable && f.effects.needs.iter().all(|n| n == "BaFfi") && f.effects.fails.is_empty()});
        if workspace.is_some() {
            item["module"] = json!(crate::workspace::module_path(tcx, id.id));
        }
        if let Some(args) = id.args {
            item["types"] = json!(args.types().map(|t| t.to_string()).collect::<Vec<_>>());
            item["consts"] = json!(args.consts().map(|c| c.to_string()).collect::<Vec<_>>());
            if workspace.is_some() {
                item["code"] = json!(code);
            } else {
                definitions.push(code);
            }
            instances.push(item);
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
    let mut users: Vec<_> = program
        .functions
        .values()
        .filter(|f| f.todo.is_none())
        .collect();
    users.sort_by(|a, b| a.name.cmp(&b.name));
    for f in users {
        for &(id, _) in &f.traits {
            traits
                .entry(trait_name(tcx, id))
                .or_insert_with(|| (id, BTreeMap::new()));
        }
        for &id in &f.nested_traits {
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
    // Trait witnesses are part of the visible generic surface even when a
    // body does not need them as arguments. Declaring the empty trait keeps
    // downstream manual implementations meaningful without constraining any
    // generated signature.
    for (&key, f) in &program.functions {
        if !key.id.is_local() || key.args.is_some() || f.todo.is_some() {
            continue;
        }
        for clause in tcx.param_env(key.id).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else {
                continue;
            };
            let tr = bound.skip_binder().trait_ref;
            if representable_caller_trait(tcx, tr) {
                traits
                    .entry(trait_name(tcx, tr.def_id))
                    .or_insert_with(|| (tr.def_id, BTreeMap::new()));
            }
        }
    }
    let iterator_needs_clone = traits.values().any(|(id, operations)| {
        tcx.is_lang_item(*id, crate::LangItem::Iterator)
            && operations
                .values()
                .any(|operation| matches!(operation.name.as_str(), "cycle" | "item_clone"))
    });
    if iterator_needs_clone && let Some(clone) = tcx.lang_items().clone_trait() {
        traits
            .entry(trait_name(tcx, clone))
            .or_insert_with(|| (clone, BTreeMap::new()));
    }
    let fuse_type_used = program
        .types
        .external_definitions
        .borrow()
        .keys()
        .any(|id| {
            matches!(tcx.crate_name(id.krate).as_str(), "core" | "std")
                && matches!(
                    tcx.def_path_str(*id).as_str(),
                    "core::iter::Fuse" | "std::iter::Fuse"
                )
        });
    for (name, (id, operations)) in traits {
        let associated = associated_types(tcx, id);
        let mut params: Vec<_> = tcx
            .generics_of(id)
            .own_params
            .iter()
            .filter(|param| {
                encodes_trait_type_parameters(tcx, id)
                    && matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                    && param.name != rustc_span::kw::SelfUpper
            })
            .map(|param| ident(param.name))
            .collect();
        params.extend(
            associated
                .iter()
                .map(|&item| projection_name(tcx, "Self", item)),
        );
        let declarations: Vec<_> = operations
            .values()
            .map(|operation| {
                iterator_reduction_trait_default(tcx, operation, &operations)
                    .or_else(|| iterator_find_trait_default(tcx, operation, &operations))
                    .or_else(|| iterator_size_hint_trait_default(tcx, operation))
                    .unwrap_or_else(|| operation.declaration.clone())
            })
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
        let partial_eq = tcx.is_lang_item(id, crate::LangItem::PartialEq);
        let mut local_impls = if partial_eq && operations.is_empty() {
            Vec::new()
        } else {
            program.witness_impls(id)
        };
        if tcx.is_lang_item(id, crate::LangItem::Iterator) {
            let mut extra = Vec::new();
            for (_, actual) in program
                .functions
                .values()
                .flat_map(|function| function.concrete_witnesses.iter().copied())
                .filter(|(owner, _)| *owner == id)
            {
                if let Some((imp, implementor_ty)) = program.concrete_local_witness(id, actual)
                    && imp.is_local()
                    && let Ok(implementor) = program.types.blood(implementor_ty)
                    && !local_impls.iter().chain(extra.iter()).any(|&(old_imp, old_ty, _)|
                        old_imp == imp && old_ty == implementor_ty
                    )
                {
                    extra.push((imp, implementor_ty, implementor));
                }
            }
            local_impls.extend(extra);
        }
        // Projected integers can carry a formatting bound even when the
        // actual conversion lives on the projection owner's witness.
        let radix_trait = matches!(
            tcx.def_path_str(id).as_str(),
            "core::fmt::LowerHex"
                | "std::fmt::LowerHex"
                | "core::fmt::UpperHex"
                | "std::fmt::UpperHex"
                | "core::fmt::Octal"
                | "std::fmt::Octal"
                | "core::fmt::Binary"
                | "std::fmt::Binary"
        );
        let primitive_trait = matches!(
            tcx.def_path_str(id).as_str(),
            "core::clone::Clone"
                | "std::clone::Clone"
                | "core::cmp::Eq"
                | "std::cmp::Eq"
                | "core::cmp::PartialEq"
                | "std::cmp::PartialEq"
                | "core::cmp::Ord"
                | "std::cmp::Ord"
                | "core::cmp::PartialOrd"
                | "std::cmp::PartialOrd"
                | "core::hash::Hash"
                | "std::hash::Hash"
                | "core::default::Default"
                | "std::default::Default"
                | "core::fmt::Debug"
                | "std::fmt::Debug"
                | "core::ops::Neg"
                | "std::ops::Neg"
                | "core::ops::Not"
                | "std::ops::Not"
                | "core::ops::Add"
                | "std::ops::Add"
                | "core::ops::Sub"
                | "std::ops::Sub"
                | "core::ops::Mul"
                | "std::ops::Mul"
                | "core::ops::Div"
                | "std::ops::Div"
                | "core::ops::Rem"
                | "std::ops::Rem"
                | "core::ops::Shl"
                | "std::ops::Shl"
                | "core::ops::Shr"
                | "std::ops::Shr"
                | "core::ops::BitAnd"
                | "std::ops::BitAnd"
                | "core::ops::BitOr"
                | "std::ops::BitOr"
                | "core::ops::BitXor"
                | "std::ops::BitXor"
                | "core::ops::AddAssign"
                | "std::ops::AddAssign"
                | "core::ops::SubAssign"
                | "std::ops::SubAssign"
                | "core::ops::MulAssign"
                | "std::ops::MulAssign"
                | "core::ops::DivAssign"
                | "std::ops::DivAssign"
                | "core::ops::RemAssign"
                | "std::ops::RemAssign"
                | "core::ops::ShlAssign"
                | "std::ops::ShlAssign"
                | "core::ops::ShrAssign"
                | "std::ops::ShrAssign"
                | "core::ops::BitAndAssign"
                | "std::ops::BitAndAssign"
                | "core::ops::BitOrAssign"
                | "std::ops::BitOrAssign"
                | "core::ops::BitXorAssign"
                | "std::ops::BitXorAssign"
        );
        if (radix_trait
            || primitive_trait
                && (local_impls.is_empty()
                    || partial_eq
                    || tcx.is_lang_item(id, crate::LangItem::Clone)))
            && tcx.crate_name(id.krate).as_str() == "core"
        {
            let primitive_impls = [
                "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f32", "f64",
            ];
            'implementors: for implementor in primitive_impls {
                if radix_trait && matches!(implementor, "f32" | "f64") {
                    continue;
                }
                if !primitive_trait_implementor_valid(tcx.def_path_str(id).as_str(), implementor) {
                    continue;
                }
                let mut methods = Vec::new();
                let arguments = vec![implementor.to_owned(); associated.len()];
                let trait_substitutions: Vec<_> = trait_type_parameters(tcx, id)
                    .into_iter()
                    .map(|name| (name, implementor.to_owned()))
                    .collect();
                for operation in operations.values() {
                    let method_name = tcx.item_name(operation.method).as_str().to_string();
                    let method_name = method_name.as_str();
                    if tcx.is_diagnostic_item(rustc_span::sym::Ord, id)
                        && matches!(method_name, "min" | "max")
                        && operation.arg_count == 2
                    {
                        let cmp = if method_name == "min" { "<=" } else { ">" };
                        methods.push(format!(
                            "fn {}(arg0: {implementor}, arg1: {implementor}) -> {implementor} {{ if arg0 {cmp} arg1 {{ arg0 }} else {{ arg1 }} }}",
                            operation.name
                        ));
                        continue;
                    }
                    if operation.name == "clone_op" {
                        methods.push(format!(
                            "fn clone_op(arg0: {implementor}) -> {implementor} {{ arg0 }}"
                        ));
                        continue;
                    }
                    if operation.name == "clone_from" {
                        methods.push(format!(
                            "fn clone_from(mut arg0: {implementor}, arg1: {implementor}) -> () {{ arg0 = arg1 }}"
                        ));
                        continue;
                    }
                    // partial_cmp is not a single operator, but primitives
                    // implement it exactly: the None arm is unreachable for
                    // totally ordered types and is the NaN case for floats.
                    if method_name == "partial_cmp" && operation.arg_count == 2 {
                        let Some(input_types) = operation_input_parts(&operation.declaration)
                        else {
                            continue 'implementors;
                        };
                        let concrete_inputs: Vec<String> = input_types
                            .iter()
                            .map(|(_, ty)| {
                                concrete_operation_type(
                                    ty,
                                    tcx,
                                    &associated,
                                    &arguments,
                                    &trait_substitutions,
                                    implementor,
                                )
                            })
                            .collect();
                        if concrete_inputs.iter().any(|ty| ty != implementor) {
                            continue 'implementors;
                        }
                        let params: Vec<String> = input_types
                            .iter()
                            .enumerate()
                            .map(|(index, (operation_mode, _))| {
                                format!("{operation_mode}arg{index}: {}", concrete_inputs[index])
                            })
                            .collect();
                        let result = concrete_operation_type(
                            &operation.result,
                            tcx,
                            &associated,
                            &arguments,
                            &trait_substitutions,
                            implementor,
                        );
                        // The ordering constructor is named after the payload
                        // type of the emitted Option, keeping the two in sync
                        // however the external type ends up being named.
                        let Some(ordering_name) = result
                            .strip_prefix("Option<")
                            .and_then(|rest| rest.strip_suffix(">"))
                        else {
                            continue 'implementors;
                        };
                        let body = format!(
                            "if arg0 < arg1 {{ {result}.Some({ordering_name}.Less) }} else if arg0 > arg1 {{ {result}.Some({ordering_name}.Greater) }} else if arg0 == arg1 {{ {result}.Some({ordering_name}.Equal) }} else {{ {result}.None }}"
                        );
                        methods.push(format!(
                            "fn {}({}) -> {} {{ {} }}",
                            operation.name,
                            params.join(", "),
                            result,
                            body
                        ));
                        continue;
                    }
                    let Some(operator) = primitive_operation(method_name, operation.arg_count)
                    else {
                        continue 'implementors;
                    };
                    if !primitive_operator_valid(operator, implementor)
                        || (operation.arg_count == 1
                            && operator == "-"
                            && implementor.starts_with('u'))
                    {
                        continue 'implementors;
                    }
                    let Some(input_types) = operation_input_parts(&operation.declaration) else {
                        continue 'implementors;
                    };
                    let concrete_inputs: Vec<String> = input_types
                        .iter()
                        .map(|(_, ty)| {
                            concrete_operation_type(
                                ty,
                                tcx,
                                &associated,
                                &arguments,
                                &trait_substitutions,
                                implementor,
                            )
                        })
                        .collect();
                    // A primitive only implements the operator for its own type.
                    if concrete_inputs.iter().any(|ty| ty != implementor)
                        && !matches!(operator, "<<" | ">>" | "<<=" | ">>=")
                    {
                        continue 'implementors;
                    }
                    let params: Vec<String> = input_types
                        .iter()
                        .enumerate()
                        .map(|(index, (operation_mode, _))| {
                            format!("{operation_mode}arg{index}: {}", concrete_inputs[index])
                        })
                        .collect();
                    let result = concrete_operation_type(
                        &operation.result,
                        tcx,
                        &associated,
                        &arguments,
                        &trait_substitutions,
                        implementor,
                    );
                    let body =
                        primitive_operation_body(operator, operation.arg_count, &concrete_inputs);
                    methods.push(format!(
                        "fn {}({}) -> {} {{ {} }}",
                        operation.name,
                        params.join(", "),
                        result,
                        body
                    ));
                }
                if methods.len() == operations.len() {
                    let argument_count = associated.len() + trait_substitutions.len();
                    let arguments = if argument_count == 0 {
                        String::new()
                    } else {
                        format!("<{}>", vec![implementor; argument_count].join(", "))
                    };
                    definitions.push(format!(
                        "impl {name}{arguments} for {implementor} {{
    {}
}}",
                        methods.join(
                            "
    "
                        )
                    ));
                }
            }
        }
        // Option<T>: Default is unconditional in Rust because the default is
        // None. Emit the same blanket witness whenever the Default trait is
        // part of a generated port.
        if tcx.crate_name(id.krate).as_str() == "core"
            && matches!(
                tcx.def_path_str(id).as_str(),
                "core::default::Default" | "std::default::Default"
            )
            && operations.len() == 1
            && operations
                .values()
                .next()
                .is_some_and(|operation| operation.name == "default" && operation.arg_count == 0)
        {
            definitions.push(format!(
                "impl<T> {name} for Option<T> {{
    fn default() -> Option<T> {{ Option<T>.None }}
}}"
            ));
        }
        if tcx.crate_name(id.krate).as_str() == "core"
            && tcx.is_lang_item(id, crate::LangItem::Iterator)
            && fuse_type_used
            && let Some(implementation) = fuse_iterator_implementation(tcx, &name, &operations)
        {
            definitions.push(implementation);
        }
        if tcx.crate_name(id.krate).as_str() == "core"
            && tcx.is_lang_item(id, crate::LangItem::Clone)
            && fuse_type_used
            && let Some(implementation) = fuse_clone_implementation(&operations)
        {
            definitions.push(implementation);
        }
        if tcx.crate_name(id.krate).as_str() == "core"
            && tcx.is_lang_item(id, crate::LangItem::Iterator)
        {
            let mut seen = std::collections::HashSet::new();
            for (owner, implementor, item, reductions) in program.std_range_iterator_impls.borrow().iter() {
                if *owner != id
                    || !operations.values().all(|op| program.range_iterator_operation_supported(op, item, *reductions))
                    || !seen.insert((implementor.clone(), item.clone())) {
                    continue;
                }
                if operations.is_empty() {
                    definitions.push(format!("impl {name}<{item}> for {implementor} {{}}"));
                    continue;
                }
                let next = format!(
                    "fn next(mut arg0: Self) -> Option<{item}> {{
        let baRangeNext: {item} = arg0.0
        if baRangeNext < arg0.1 {{
            arg0.0 += 1
            Option<{item}>.Some(baRangeNext)
        }} else {{
            Option<{item}>.None
        }}
    }}"
                );
                let mut methods = Vec::new();
                for operation in operations.values() {
                    if tcx.is_lang_item(operation.method, crate::LangItem::IteratorNext) {
                        methods.push(next.clone());
                        continue;
                    }
                    // Integer Sum::sum is iter.fold(0, |a, b| a + b). The
                    // registration checked that this Range impl overrides neither
                    // fold nor try_fold, so a loop over next is the same reduction.
                    let accumulate = if tcx.sess.overflow_checks() {
                        "baSumAcc += baRangeNext"
                    } else {
                        "baSumAcc = baSumAcc.wrapping_add(baRangeNext)"
                    };
                    methods.push(format!(
                        "{} {{
        let baSumAcc: {item} = 0
        while arg0.0 < arg0.1 {{
            let baRangeNext: {item} = arg0.0
            arg0.0 += 1
            {accumulate}
        }}
        baSumAcc
    }}",
                        operation.declaration
                    ));
                }
                definitions.push(format!(
                    "impl {name}<{item}> for {implementor} {{\n    {}\n}}",
                    methods.join("\n    ")
                ));
            }
        }
        // rustc's blanket `impl<I: Iterator> IntoIterator for I` is the
        // identity conversion. Coherence prevents an Iterator implementor
        // from selecting a different IntoIterator impl, so the witness body
        // can return its input directly for every concrete Iterator witness
        // representable in this port.
        if tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, id)
            && let Some(iterator) = tcx.lang_items().get(crate::LangItem::Iterator)
            && let Some(item_def) = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)
        {
            let mut rows = program.witness_impls(iterator);
            for (_, actual) in program
                .functions
                .values()
                .flat_map(|function| function.concrete_witnesses.iter().copied())
                .filter(|(owner, _)| *owner == iterator)
            {
                if let Some((imp, implementor_ty)) = program.concrete_local_witness(iterator, actual)
                    && let Ok(implementor) = program.types.blood(implementor_ty)
                    && !rows.iter().any(|&(old_imp, old_ty, _)| {
                        old_imp == imp && old_ty == implementor_ty
                    })
                {
                    rows.push((imp, implementor_ty, implementor));
                }
            }
            let mut seen = std::collections::HashSet::new();
            for (_, implementor_ty, implementor) in rows {
                if !seen.insert(implementor.clone()) {
                    continue;
                }
                let Some(item_ty) = implemented_type(tcx, implementor_ty, item_def) else {
                    continue;
                };
                let Ok(item) = program.types.blood(item_ty) else {
                    continue;
                };
                let mut arguments = Vec::new();
                let mut supported = true;
                for &associated_item in &associated {
                    let value = match tcx.item_name(associated_item).as_str() {
                        "Item" => item.clone(),
                        "IntoIter" => implementor.clone(),
                        _ => {
                            supported = false;
                            break;
                        }
                    };
                    arguments.push(value);
                }
                if !supported {
                    continue;
                }
                let arguments = if arguments.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", arguments.join(", "))
                };
                let method = if operations.contains_key("into_iter") {
                    format!(
                        "fn into_iter(move arg0: {implementor}) -> {implementor} {{ arg0 }}"
                    )
                } else {
                    String::new()
                };
                definitions.push(format!(
                    "impl {name}{arguments} for {implementor} {{
    {method}
}}"
                ));
            }
        }
        if tcx.is_diagnostic_item(rustc_span::sym::Into, id)
            && (program.into_string.get()
                || workspace.is_some() && program.functions.values().any(|f| {
                    f.todo.is_none() && crate::workspace::into_string_param(tcx, f).is_some()
                }))
        {
            // The caller has already copied any borrowed source. String's
            // identity conversion can now return the owned text directly.
            let method = if operations.is_empty() {
                ""
            } else {
                "fn into_T(move arg0: str) -> str { arg0 }"
            };
            definitions.push(format!("impl {name}<str> for str {{\n    {method}\n}}"));
        }
        // Synthesized Deref impls for the standard containers, needed when a
        // generic body using the Deref witness is instantiated on a concrete
        // Vec, array or slice. The bodies are the exact standard semantics:
        // Vec<T> and [T; N] deref to a view of their elements, [T] to itself.
        if tcx.lang_items().deref_trait() == Some(id) {
            let emit = |generics: &str, implementor: &str, target: &str, body: &str| {
                let arguments = if associated.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", vec![target; associated.len()].join(", "))
                };
                // Bounds without a live deref call only need a marker impl.
                let method = if operations.contains_key("deref") {
                    format!("fn deref(arg0: {implementor}) -> {target} {{ {body} }}")
                } else {
                    String::new()
                };
                format!("impl{generics} {name}{arguments} for {implementor} {{\n    {method}\n}}")
            };
            if program.std_vec_deref_blanket.get() {
                definitions.push(emit("<T>", "Vec<T>", "[T]", "arg0[..]"));
            }
            let mut seen = std::collections::HashSet::new();
            for (owner, implementor, target, body) in program.std_deref_impls.borrow().iter() {
                if program.std_vec_deref_blanket.get() && implementor.starts_with("Vec<") {
                    continue;
                }
                if *owner != id || !seen.insert((implementor.clone(), target.clone())) {
                    continue;
                }
                definitions.push(emit("", implementor, target, body));
            }
        }
        if matches!(
            tcx.def_path_str(id).as_str(),
            "alloc::string::ToString" | "std::string::ToString"
        ) {
            let mut seen = std::collections::HashSet::new();
            for (owner, implementor) in program.std_to_string_impls.borrow().iter() {
                if *owner != id || !seen.insert(implementor.clone()) {
                    continue;
                }
                let method = if operations.contains_key("to_string") {
                    format!("fn to_string(arg0: {implementor}) -> str {{ (arg0).clone() }}")
                } else {
                    String::new()
                };
                definitions.push(format!(
                    "impl {name} for {implementor} {{\n    {method}\n}}"
                ));
            }
        }
        for (imp, implementor_ty, implementor) in local_impls {
            let impl_substitutions = impl_type_substitutions(tcx, imp, implementor_ty);
            let imp_trait = tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization();
            let mut trait_arguments = Vec::new();
            let mut trait_substitutions = Vec::new();
            let mut trait_arguments_supported = true;
            for formal in &tcx.generics_of(id).own_params {
                if !encodes_trait_type_parameters(tcx, id)
                    || !matches!(formal.kind, ty::GenericParamDefKind::Type { .. })
                    || formal.name == rustc_span::kw::SelfUpper
                {
                    continue;
                }
                let Some(actual) = imp_trait
                    .args
                    .get(formal.index as usize)
                    .and_then(|arg| arg.as_type())
                else {
                    trait_arguments_supported = false;
                    break;
                };
                let Ok(actual) = program.types.blood(actual) else {
                    trait_arguments_supported = false;
                    break;
                };
                trait_substitutions.push((ident(formal.name), actual.clone()));
                trait_arguments.push(actual);
            }
            if !trait_arguments_supported {
                continue;
            }
            let mut arguments = Vec::new();
            let mut supported = true;
            for &item in &associated {
                let Some(implemented) = implemented_type(tcx, implementor_ty, item) else {
                    supported = false;
                    break;
                };
                let ty = implemented;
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
            let mut methods = Vec::new();
            for operation in operations.values() {
                if let Some(method) = crate::lower::num_cast_impl(tcx, operation, implementor_ty) {
                    methods.push(method);
                    continue;
                }
                if operation.constant {
                    let mut dispatch_ty = implementor_ty;
                    let mut dispatch_imp = imp;
                    if let Some((assoc, _)) = operation.projection {
                        let Some(implemented) = implemented_type(tcx, implementor_ty, assoc) else {
                            supported = false;
                            break;
                        };
                        dispatch_ty = implemented;
                        if dispatch_ty.has_non_region_param() {
                            supported = false;
                            break;
                        }
                        let Some(method_trait) = tcx.trait_of_assoc(operation.method) else {
                            supported = false;
                            break;
                        };
                        let Some(found) = operator_impl(tcx, method_trait, dispatch_ty) else {
                            supported = false;
                            break;
                        };
                        dispatch_imp = found;
                    }
                    let target = tcx
                        .impl_item_implementor_ids(dispatch_imp)
                        .get(&operation.method)
                        .copied()
                        .unwrap_or(operation.method);
                    let args = tcx.mk_args(&[dispatch_ty.into()]);
                    let Ok(value) = constant_value(tcx, target, args) else {
                        supported = false;
                        break;
                    };
                    let result = concrete_operation_type(
                        &operation.result,
                        tcx,
                        &associated,
                        &arguments,
                        &trait_substitutions,
                        &implementor,
                    );
                    methods.push(format!(
                        "fn {}() -> {} {{ {} }}",
                        operation.name, result, value
                    ));
                    continue;
                }
                let mut dispatch_ty = implementor_ty;
                let mut dispatch_imp = imp;
                let mut resolved = None;
                if let Some((assoc, site)) = operation.projection {
                    let Some(implemented) = implemented_type(tcx, implementor_ty, assoc) else {
                        supported = false;
                        break;
                    };
                    dispatch_ty = implemented;
                    if dispatch_ty.has_non_region_param() {
                        supported = false;
                        break;
                    }
                    if operation.method == assoc {
                        let Some(bits) = crate::lower::radix_bits(dispatch_ty, "arg0") else {
                            supported = false;
                            break;
                        };
                        let Ok(input) = program.types.blood(dispatch_ty) else {
                            supported = false;
                            break;
                        };
                        methods.push(format!(
                            "fn {}(arg0: {input}) -> u64 {{ {bits} }}",
                            operation.name
                        ));
                        continue;
                    }
                    let Some(method_trait) = tcx.trait_of_assoc(operation.method) else {
                        supported = false;
                        break;
                    };
                    if method_trait.is_local()
                        && site.len() == 2
                        && tcx.generics_of(method_trait).count() == 2
                        && !tcx.associated_item(operation.method).is_method()
                    {
                        resolved =
                            projected_static_key(tcx, operation.method, assoc, site, dispatch_ty);
                        if resolved.is_none() {
                            supported = false;
                            break;
                        }
                    } else if let Some(found) = operator_impl(tcx, method_trait, dispatch_ty) {
                        dispatch_imp = found;
                    } else {
                        supported = false;
                        break;
                    }
                }
                if operation.projection.is_some()
                    && resolved.is_none()
                    && dispatch_ty.is_primitive()
                    && let Some(operator) = primitive_operation(
                        tcx.item_name(operation.method).as_str(),
                        operation.arg_count,
                    )
                    && let Some(input_types) = operation_input_parts(&operation.declaration)
                {
                    let concrete_inputs: Vec<String> = input_types
                        .iter()
                        .map(|(_, ty)| {
                            concrete_operation_type(
                                ty,
                                tcx,
                                &associated,
                                &arguments,
                                &trait_substitutions,
                                &implementor,
                            )
                        })
                        .collect();
                    let params: Vec<String> = input_types
                        .iter()
                        .enumerate()
                        .map(|(index, (operation_mode, _))| {
                            format!("{operation_mode}arg{index}: {}", concrete_inputs[index])
                        })
                        .collect();
                    let result = concrete_operation_type(
                        &operation.result,
                        tcx,
                        &associated,
                        &arguments,
                        &trait_substitutions,
                        &implementor,
                    );
                    let body =
                        primitive_operation_body(operator, operation.arg_count, &concrete_inputs);
                    methods.push(format!(
                        "fn {}({}) -> {} {{ {} }}",
                        operation.name,
                        params.join(", "),
                        result,
                        body
                    ));
                    continue;
                }
                let try_fold_overridden = matches!(
                    tcx.item_name(operation.method).as_str(),
                    "all" | "any" | "find"
                ) && tcx
                    .associated_items(operation.owner)
                    .in_definition_order()
                    .find(|item| item.name().as_str() == "try_fold")
                    .is_some_and(|try_fold| {
                        tcx.impl_item_implementor_ids(imp)
                            .contains_key(&try_fold.def_id)
                    });
                if try_fold_overridden && fuse_type_used {
                    supported = false;
                    break;
                }
                if (iterator_reduction_trait_default(tcx, operation, &operations).is_some()
                    || iterator_find_trait_default(tcx, operation, &operations).is_some()
                    || iterator_size_hint_trait_default(tcx, operation).is_some())
                    && !tcx
                        .impl_item_implementor_ids(imp)
                        .contains_key(&operation.method)
                {
                    if try_fold_overridden
                        && iterator_size_hint_trait_default(tcx, operation).is_none()
                    {
                        supported = false;
                        break;
                    }
                    continue;
                }
                if let Some(method) = synthesized_iterator_try_fold(
                    tcx,
                    &program,
                    operation,
                    imp,
                    &implementor,
                    &associated,
                    &arguments,
                    &trait_substitutions,
                ) {
                    methods.push(method);
                    continue;
                }
                if let Some(method) = synthesized_iterator_reduction(
                    tcx,
                    &program,
                    operation,
                    imp,
                    implementor_ty,
                    &implementor,
                    &associated,
                    &arguments,
                    &trait_substitutions,
                ) {
                    methods.push(method);
                    continue;
                }
                let key = resolved
                    .unwrap_or_else(|| program.witness_key(operation, dispatch_imp, dispatch_ty));
                let Some(function) = program.functions.get(&key) else {
                    supported = false;
                    break;
                };
                if !function.supports_operation(operation) {
                    supported = false;
                    break;
                }
                let mut explicit = Vec::new();
                let mut generic_defaults = true;
                for generic in &function.generics {
                    let name = generic.split(':').next().unwrap_or("").trim();
                    let value = if name == "BaSelf" || name == implementor {
                        implementor.clone()
                    } else if let Some((_, actual)) = impl_substitutions
                        .values()
                        .find(|(generic_name, _)| generic_name == name)
                    {
                        match program.types.blood(*actual) {
                            Ok(value) => value,
                            Err(_) => {
                                generic_defaults = false;
                                break;
                            }
                        }
                    } else if let Some(&(_, owner_index, item)) =
                        function.projection_sources.get(name)
                        && let Some((_, owner_ty)) = impl_substitutions.get(&owner_index)
                        && let Some(implemented) = implemented_type(tcx, *owner_ty, item)
                    {
                        match program.types.blood(implemented) {
                            Ok(value) => value,
                            Err(_) => {
                                generic_defaults = false;
                                break;
                            }
                        }
                    } else if let Some(index) = associated
                        .iter()
                        .position(|&item| projection_name(tcx, "Self", item) == name)
                    {
                        arguments[index].clone()
                    } else if let Some((_, actual)) = operation
                        .method_types
                        .iter()
                        .find(|(method_name, _)| method_name == name)
                    {
                        let normalized = tcx
                            .try_normalize_erasing_regions(
                                ty::TypingEnv::fully_monomorphized(),
                                ty::Unnormalized::new_wip(*actual),
                            )
                            .unwrap_or(*actual);
                        let projected = associated.iter().position(|&item| {
                            matches!(normalized.kind(), ty::Alias(_, alias)
                                if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == item)
                                    && alias.args.type_at(0).peel_refs() == implementor_ty)
                        });
                        let value = if normalized.peel_refs() == implementor_ty {
                            Some(implementor.clone())
                        } else if let Some(index) = projected {
                            Some(arguments[index].clone())
                        } else if !normalized.has_non_region_param() {
                            program.types.blood(normalized).ok()
                        } else {
                            None
                        };
                        let Some(value) = value else {
                            generic_defaults = false;
                            break;
                        };
                        explicit.push(value);
                        continue;
                    } else {
                        generic_defaults = false;
                        break;
                    };
                    explicit.push(value);
                }
                let instantiation = if function.generics.is_empty() {
                    String::new()
                } else if generic_defaults {
                    format!("<{}>", explicit.join(", "))
                } else {
                    supported = false;
                    break;
                };
                let substitutions: Vec<(String, String)> = function
                    .generics
                    .iter()
                    .zip(&explicit)
                    .map(|(generic, value)| {
                        (
                            generic.split(':').next().unwrap_or("").trim().to_owned(),
                            value.clone(),
                        )
                    })
                    .collect();
                let mut params = Vec::new();
                let mut forward = Vec::new();
                let operation_inputs = operation_input_parts(&operation.declaration);
                for (index, (param, ty)) in function.params.iter().enumerate() {
                    let operation_input = operation_inputs
                        .as_ref()
                        .and_then(|inputs| inputs.get(index));
                    let operation_move = operation_input.is_some_and(|(mode, _)| *mode == "move ");
                    let mode = if function.effects.mutable.contains(&index) {
                        "mut "
                    } else if operation_move
                        || (operation_input.is_none() && function.owned.contains(&index))
                    {
                        "move "
                    } else {
                        ""
                    };
                    let ty = replace_type_tokens(ty, &substitutions);
                    let declared = operation_input.map(|(_, declared)| {
                        concrete_operation_type(
                            declared,
                            tcx,
                            &associated,
                            &arguments,
                            &trait_substitutions,
                            &implementor,
                        )
                    });
                    let parameter_ty = declared.clone().unwrap_or_else(|| ty.clone());
                    let mut adapted = None;
                    if let Some(declared) = declared
                        && declared != ty
                    {
                        adapted = adapt_function_value(param, &declared, &ty);
                        if adapted.is_none() {
                            supported = false;
                            break;
                        }
                    }
                    params.push(format!("{mode}{param}: {parameter_ty}"));
                    let forward_mode = if function.effects.mutable.contains(&index) {
                        "mut "
                    } else if function.owned.contains(&index) {
                        "move "
                    } else {
                        ""
                    };
                    if let Some(adapter) = adapted {
                        forward.push(adapter);
                    } else {
                        forward.push(format!("{forward_mode}{param}"));
                    }
                }
                if !supported {
                    break;
                }
                let output = replace_type_tokens(&function.output, &substitutions);
                let value = if output == "()" {
                    "()"
                } else {
                    output.as_str()
                };
                let (result, body) = if operation.error_value && function.error_value {
                    (
                        output,
                        format!("{}{}({})", function.name, instantiation, forward.join(", ")),
                    )
                } else if operation.error_value {
                    (
                        concrete_operation_type(
                            &operation.result,
                            tcx,
                            &associated,
                            &arguments,
                            &trait_substitutions,
                            &implementor,
                        ),
                        format!(
                            "match (try {}{}({})) {{ .Ok(baOk) => .Ok(baOk), .Err(baErr) => .Err(baErr.value) }}",
                            function.name,
                            instantiation,
                            forward.join(", ")
                        ),
                    )
                } else if operation.fallible {
                    (
                        concrete_operation_type(
                            &operation.result,
                            tcx,
                            &associated,
                            &arguments,
                            &trait_substitutions,
                            &implementor,
                        ),
                        format!(
                            "match (try {}{}({})) {{ .Ok(baOk) => .Ok(baOk), .Err(baErr) => .Err(baErr.value) }}",
                            function.name,
                            instantiation,
                            forward.join(", ")
                        ),
                    )
                } else {
                    (
                        value.to_owned(),
                        format!("{}{}({})", function.name, instantiation, forward.join(", ")),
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
            let mut witness_arguments = trait_arguments.clone();
            witness_arguments.extend(arguments.iter().cloned());
            let arguments = if witness_arguments.is_empty() {
                String::new()
            } else {
                format!("<{}>", witness_arguments.join(", "))
            };
            let definition = format!(
                "impl {name}{arguments} for {implementor} {{\n    {}\n}}",
                methods.join("\n    ")
            );
            if !definitions.contains(&definition) {
                definitions.push(definition);
            }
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
    let used_external = format!(
        "{}
{}",
        definitions.join("\n"),
        items
            .iter()
            .chain(&derived)
            .chain(&instances)
            .filter(|item| item["todo"].is_null())
            .filter_map(|item| item["code"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    if used_external.contains("BaFfi.") {
        // typed.py lists these symbols in the package manifest.
        definitions.insert(0, libm_service());
    }
    for (name, declaration) in program.types.witness_declarations.borrow().iter() {
        if used_external.contains(name) {
            definitions.push(declaration.clone());
        }
    }
    // Defer the scalar helper until we know a translated body uses it.
    // An unsupported iterator operation can discard the entire body.
    let scalar_case = used_external.contains("baCaseMapping(");
    if scalar_case {
        definitions.extend(crate::helpers::sources("baCaseMapping"));
    }
    if scalar_case
        || used_external.contains("baToUppercase(")
        || used_external.contains("baToLowercase(")
    {
        // Unicode case tables, emitted only in packages that case text.
        definitions.insert(0, crate::case_tables::CASE_HELPERS.trim().to_owned());
    }
    definitions.extend(program.types.referenced_declarations(&used_external));
    let mut output = json!({"functions":items, "derived":derived, "instances":instances, "definitions":definitions, "diagnostics":diagnostics});
    if let Some(workspace) = workspace {
        workspace.export(&program, &clone_needing, &mut output);
    }
    if output.to_string().contains("BaTuple1")
        && let Some(definitions) = output["definitions"].as_array_mut()
    {
        definitions.insert(
            0,
            json!("@derive(Copy, Eq)\npub struct BaTuple1<T> { field0: T }"),
        );
    }
    output
}
