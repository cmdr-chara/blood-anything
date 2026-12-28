use crate::lower::{Lower, Operation};
use crate::types::{
    Code, Types, array_len, associated_types, ident, projection_copy,
    projection_name, projection_owner_name, result_parts, trait_name, type_param_name, wide_int,
};
use hir::{
    Expr, ExprKind, PatKind,
    def::{DefKind, Res},
    def_id::DefId,
};
use rustc_abi::Size;
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt, TypeckResults};
use rustc_span::kw;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
mod direct_result;
pub(crate) mod field_callback;
mod field_slice;
pub(crate) use field_slice::inert_debug as inert_debug_format;
mod entry_fold;
mod group_fold;
mod reference_field;
mod unsafe_bytes;
pub(crate) mod unsafe_outparams;
pub(crate) mod unsafe_utf8;
mod virtual_input;
pub(crate) use virtual_input::{FormatObject, GetterTransform, builtin_reborrow, object_reborrow};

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
    // Bitset of mutable fixed-array inputs represented as slices in a
    // dedicated private variant. The original key always has zero bits.
    pub array_views: u64,
}

impl Key<'_> {
    pub fn original(id: DefId) -> Self {
        Self {
            id,
            args: None,
            array_views: 0,
        }
    }

    pub fn is_original(&self) -> bool {
        self.args.is_none() && self.array_views == 0
    }

    pub fn is_partial(&self) -> bool {
        self.args.is_some_and(|args| args.has_non_region_param())
    }

    pub fn array_view(&self, index: usize) -> bool {
        index < 64 && self.array_views & (1u64 << index) != 0
    }
}

// #[automatically_derived] is only an attribute and can be written by hand.
// Treat an impl as a standard derive expansion only when rustc hygiene proves
// that the impl came from the derive macro for the very trait being examined.
pub(crate) fn builtin_derived_impl(
    tcx: TyCtxt<'_>,
    implementation: DefId,
    trait_id: DefId,
    macro_name: rustc_span::Symbol,
) -> bool {
    if !tcx.is_automatically_derived(implementation) {
        return false;
    }
    let expansion = tcx.def_span(implementation).ctxt().outer_expn_data();
    matches!(
        expansion.kind,
        rustc_span::hygiene::ExpnKind::Macro(
            rustc_span::hygiene::MacroKind::Derive,
            name
        ) if name == macro_name
    ) && expansion.macro_def_id.is_some_and(|mac| mac.krate == trait_id.krate)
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
    // A shared success payload can move through the callback without Copy.
    // Its concrete representation must be proved when binding the callback.
    pub snapshot_param: Option<u32>,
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
    // The loan copies out one element of the owner enum's vector payload
    // together with the whole owner. Only sound when the element type is the
    // owner type itself, so the pair shares one homogeneous vector.
    EnumVariantIndexed(String, hir::HirId, usize),
    // A direct lookup has a key expression. A forwarder returns the
    // callee's loan unchanged. The final field identifies a map wrapper.
    EnumVariantKeyed(String, Option<hir::HirId>, usize, Option<String>),
    // A one-element slice into the owner's vector. The caller writes
    // through it directly, even when several vectors can supply the loan.
    Indexed(hir::HirId),
    // A map's storage element is a pair. Only its value is the Rust place.
    MapValue(hir::HirId),
}

impl LoanProjectionKind {
    pub fn is_indexed(&self) -> bool {
        matches!(self, Self::Indexed(_) | Self::MapValue(_))
    }

    pub fn slot(&self, binding: &str) -> String {
        if matches!(self, Self::MapValue(_)) {
            format!("{binding}[0].1")
        } else {
            format!("{binding}[0]")
        }
    }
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
    pub field_slice: Option<field_slice::FieldSlice<'tcx>>,
    pub(crate) entry_fold: Option<entry_fold::EntryFold>,
    pub(crate) group_fold: Option<group_fold::GroupFold>,
    pub reference_field: Option<String>,
    pub reference_receivers: HashSet<hir::HirId>,
    // A direct constructor can return one fully represented variant even
    // when other variants have opaque owners. This is an output-only ABI.
    pub output_constructor: Option<hir::HirId>,
    // A single-variant loan with a fieldless state enum is split across
    // the boundary. The owner always stays in the first mutable argument.
    pub state_input: bool,
    pub state_mut: bool,
    pub state_output: bool,
    pub state_methods: BTreeMap<String, crate::lower::StateMethod>,
    pub loan_operations: BTreeSet<crate::lower::LoanOperation>,
    pub erased_borrows: bool,
    pub format_object: Option<FormatObject>,
    pub virtual_calls: HashMap<hir::HirId, usize>,
    pub shared_operation: Option<virtual_input::SharedOperation>,
    pub getter_transforms: HashMap<hir::HirId, GetterTransform<'tcx>>,
    pub forwarded_getter: Option<(DefId, hir::HirId)>,
    pub cell_setter: Option<crate::types::views::CellSetter<'tcx>>,
    pub rc_loan: Option<crate::types::views::RcLoan>,
    pub any_type_id: Option<u128>,
    pub static_object: Option<String>,
    // Rust input index of the sole trailing *mut u8 writer parameter.
    // Its Blood ABI is a mutable Option byte view followed by a by-value
    // signed cursor input.
    pub byte_cursor_input: Option<usize>,
    pub params: Vec<(String, String)>,
    pub owned: BTreeSet<usize>,
    pub copied_callback: Option<DefId>,
    // Owned symbolic arrays represented as vectors retain their Rust length
    // constraint through an entry assertion against the const witness.
    pub array_len_guards: BTreeMap<usize, String>,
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
    // Required methods that take a shared generic source, keyed by the
    // method DefId and the full rustc substitutions at the call site.
    pub shared_methods: HashMap<(DefId, ty::GenericArgsRef<'tcx>), String>,
    pub projections: BTreeSet<String>,
    // Two successive associated types and optional constant witness, keyed
    // by the exact Rust type so identically named items cannot alias.
    pub nested_projections: HashMap<Ty<'tcx>, (Option<DefId>, String)>,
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
    // Lifted witness arguments for the bounds this signature declares, in
    // the function's own terms: (implementor owner, trait, positional
    // arguments), exactly as recorded at the call sites inside the body.
    pub lifted_bound_seeds: Vec<(String, DefId, Vec<String>)>,
    // Concrete local trait witnesses required by generic instantiations in
    // this body. Validation waits until every candidate method body exists.
    pub component_ops: Vec<crate::lower::ComponentOp>,
    pub component_name: String,
    pub component_body: String,
    pub component_calls: HashSet<usize>,
    pub concrete_witnesses: Vec<(DefId, Ty<'tcx>)>,
    // Trait bounds discharged during lowering by the solver against a local
    // parametric impl. The witness is sound only when the impl is emitted,
    // which the post-translation validation re-checks against every trait
    // operation the port exercises.
    pub solver_witnesses: Vec<(DefId, Ty<'tcx>)>,
    // rustc's track_caller context is explicit at the Blood boundary. This is
    // the appended parameter carrying the caller location, when required.
    pub caller_context: Option<usize>,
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


// Method parameters lifted onto a synthetic trait complete the witness
// bounds in every generic signature. Positions, not spellings: the trait
// parameters are the Rust trait's own type parameters, then the associated
// type projections, then the lifted method parameters in canonical order,
// so the missing slots are exactly the trailing positions. Two formal
// slots legitimately sharing one substitution are both filled, and a bound
// whose existing argument count does not even cover the unlifted positions
// is left untouched for the downstream check to refuse.
// The Blood encoding unifies same-named method parameters into one
// trait-level parameter, so a name is only a sound key when it sits at
// the same positional index among the type parameters of every method
// that declares it. method_types entries are ordered by declaration, so
// the position within the entry list is the positional index. Returns
// None when any name is positionally inconsistent - the trait is then
// inexpressible and every dependent must be refused, never merged.
fn lifted_param_order_checked<'tcx>(operations: &[&Operation<'tcx>]) -> Option<Vec<String>> {
    let mut positions: std::collections::BTreeMap<String, usize> = Default::default();
    let mut consistent = true;
    for operation in operations {
        for (position, (name, ty)) in operation.method_types.iter().enumerate() {
            if !matches!(ty.kind(), ty::Param(_)) {
                continue;
            }
            match positions.get(name) {
                Some(&existing) if existing != position => consistent = false,
                Some(_) => {}
                None => {
                    positions.insert(name.clone(), position);
                }
            }
        }
    }
    if !consistent {
        return None;
    }
    let mut names: Vec<String> = positions.into_keys().collect();
    names.sort();
    Some(names)
}

// Emptiness tests only: inconsistency is lifted-and-inexpressible, never
// unlifted. No synthetic names are ever produced here; renderers must use
// the checked form and skip the trait entirely on inconsistency.
fn lifted_param_order<'tcx>(operations: &[Operation<'tcx>]) -> Vec<String> {
    match lifted_param_order_checked(&operations.iter().collect::<Vec<_>>()) {
        Some(names) => names,
        None => vec![String::new()],
    }
}

fn generics_with_lifted_bounds<'tcx>(
    tcx: TyCtxt<'tcx>,
    generics: &[String],
    operations: &[Operation<'tcx>],
    seeds: &[(String, DefId, Vec<String>)],
) -> Vec<String> {
    // Split a type-argument list at top-level commas, angle-bracket aware.
    fn split_top_level(args: &str) -> Vec<&str> {
        let mut parts = Vec::new();
        let mut start = 0usize;
        let mut depth = 0usize;
        for (index, ch) in args.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    parts.push(&args[start..index]);
                    start = index + 1;
                }
                _ => {}
            }
        }
        parts.push(&args[start..]);
        parts
    }
    fn bound_close(text: &str, args_start: usize) -> Option<usize> {
        let mut depth = 1usize;
        for (offset, ch) in text[args_start..].char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(args_start + offset);
                    }
                }
                _ => {}
            }
        }
        None
    }
    // Completion plans keyed by (implementor owner, trait name): the seeds
    // recorded at the call sites carry the exact caller-term substitution.
    // Two seeds disagreeing on the same bound are an ambiguity no positional
    // rule can resolve, so the bound is left incomplete and the artifact
    // refuses downstream rather than picking one.
    let mut plans: BTreeMap<(String, String), Option<Vec<String>>> = BTreeMap::new();
    for (owner, tr, vector) in seeds {
        let name = trait_name(tcx, *tr);
        let key = (owner.clone(), name);
        match plans.get_mut(&key) {
            Some(existing) => {
                if existing.as_ref() != Some(vector) {
                    *existing = None;
                }
            }
            None => {
                plans.insert(key, Some(vector.clone()));
            }
        }
    }
    // Bounds written from the function's own operations (the standalone
    // generic itself) name the function's own canonical parameters.
    let mut own_lifted: BTreeMap<String, (DefId, Vec<String>)> = BTreeMap::new();
    for operation in operations {
        let order = lifted_param_order(std::slice::from_ref(operation));
        if order.is_empty() {
            continue;
        }
        let entry = own_lifted
            .entry(trait_name(tcx, operation.owner))
            .or_insert_with(|| (operation.owner, Vec::new()));
        for param in order {
            if !entry.1.contains(&param) {
                entry.1.push(param);
            }
        }
        entry.1.sort();
        entry.1.dedup();
    }
    if plans.is_empty() && own_lifted.is_empty() {
        return generics.to_vec();
    }
    generics
        .iter()
        .map(|generic| {
            let head = generic.split(':').next().unwrap_or("").trim().to_string();
            let mut result = generic.clone();
            // Several lifted bounds can share one generic entry; complete
            // each in place. Seeds take precedence by rustc identity; the
            // function's own canonical names cover the standalone case.
            let mut completions: Vec<(String, DefId, Vec<String>)> = Vec::new();
            for ((owner, name), vector) in &plans {
                if *owner == head {
                    if let Some(vector) = vector {
                        let tr = own_lifted
                            .get(name)
                            .map(|(tr, _)| *tr)
                            .or_else(|| {
                                seeds
                                    .iter()
                                    .find(|(_, tr, _)| trait_name(tcx, *tr) == *name)
                                    .map(|(_, tr, _)| *tr)
                            });
                        if let Some(tr) = tr {
                            completions.push((name.clone(), tr, vector.clone()));
                        }
                    }
                }
            }
            for (name, (tr, params)) in &own_lifted {
                if completions.iter().any(|(existing, _, _)| existing == name) {
                    continue;
                }
                completions.push((name.clone(), *tr, params.clone()));
            }
            for (name, owner, params) in completions {
                let needle = format!("{name}<");
                let Some(at) = result.find(&needle) else {
                    continue;
                };
                let args_start = at + needle.len();
                let Some(close) = bound_close(&result, args_start) else {
                    continue;
                };
                let existing_text = &result[args_start..close];
                let existing = if existing_text.trim().is_empty() {
                    0
                } else {
                    split_top_level(existing_text).len()
                };
                let unlifted = tcx
                    .generics_of(owner)
                    .own_params
                    .iter()
                    .filter(|param| {
                        matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                            && param.name != rustc_span::kw::SelfUpper
                    })
                    .count()
                    + associated_types(tcx, owner).len();
                if existing < unlifted {
                    continue;
                }
                let filled = existing - unlifted;
                if filled >= params.len() {
                    continue;
                }
                let addition = params[filled..].join(", ");
                let separator = if existing == 0 { "" } else { ", " };
                result = format!(
                    "{}{separator}{addition}{}",
                    &result[..close],
                    &result[close..]
                );
            }
            result
        })
        .collect()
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

pub fn track_caller(tcx: TyCtxt<'_>, id: DefId) -> bool {
    tcx.codegen_fn_attrs(id)
        .flags
        .contains(rustc_middle::middle::codegen_fn_attrs::CodegenFnAttrFlags::TRACK_CALLER)
}

pub fn panic_location_caller(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if !track_caller(tcx, id) || tcx.trait_of_assoc(id).is_some() {
        return false;
    }
    let Some(imp) = tcx.impl_of_assoc(id) else {
        return false;
    };
    if matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: true }) {
        return false;
    }
    let owner = tcx.type_of(imp).instantiate_identity().skip_normalization();
    if !owner
        .ty_adt_def()
        .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::PanicLocation))
    {
        return false;
    }
    let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
    if !sig.inputs().is_empty() {
        return false;
    }
    sig.output()
        .peel_refs()
        .ty_adt_def()
        .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::PanicLocation))
}

// Index and other trait methods may inherit track_caller without ever
// observing the location. Only introduce the extra parameter at a read
// or a call that can forward it. Closures have their own caller boundary.
fn forwards_location<'tcx>(tcx: TyCtxt<'tcx>, id: DefId) -> bool {
    struct Scan<'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'tcx TypeckResults<'tcx>,
        pending: Vec<DefId>,
        found: bool,
    }
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Scan<'tcx> {
        fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
            let target = match expr.kind {
                ExprKind::Call(fun, _) => match *self.check.expr_ty(fun).kind() {
                    ty::FnDef(id, _) => Some(id),
                    _ => None,
                },
                ExprKind::MethodCall(..) => self.check.type_dependent_def_id(expr.hir_id),
                _ => None,
            };
            if let Some(callee) = target
                && matches!(self.tcx.def_kind(callee), DefKind::Fn | DefKind::AssocFn)
                && track_caller(self.tcx, callee)
            {
                if panic_location_caller(self.tcx, callee) {
                    self.found = true;
                    return;
                }
                if callee.is_local() {
                    self.pending.push(callee);
                }
            }
            hir::intravisit::walk_expr(self, expr);
        }
    }
    let mut scan = Scan {
        tcx,
        check: tcx.typeck(id.expect_local()),
        pending: vec![id],
        found: false,
    };
    let mut visited = HashSet::new();
    while let Some(callee) = scan.pending.pop() {
        if visited.insert(callee)
            && let Some(body) = tcx.hir_maybe_body_owned_by(callee.expect_local())
        {
            scan.check = tcx.typeck(callee.expect_local());
            hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
            if scan.found {
                return true;
            }
        }
    }
    false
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

// Describe the Blood function type and which arguments the callback owns.
fn callable<'tcx>(
    function: &Function<'tcx>,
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
            && let bound = tcx.instantiate_bound_regions_with_erased(bound)
            && is_param(bound.self_ty())
            && matches!(
                tcx.fn_trait_kind_from_def_id(bound.def_id()),
                Some(ty::ClosureKind::Fn | ty::ClosureKind::FnMut | ty::ClosureKind::FnOnce)
            )
        {
            kinds.push(tcx.fn_trait_kind_from_def_id(bound.def_id()).unwrap());
            inputs = Some(bound.trait_ref.args.type_at(1));
        }
        if let Some(projection) = clause.as_projection_clause()
            && let bound = projection.skip_binder()
            && is_param(bound.projection_term.self_ty())
            && tcx.is_lang_item(tcx.parent(bound.def_id()), crate::LangItem::FnOnce)
        {
            // Compare the regions within this projection's binder. The
            // separately quantified trait clause can use other bound indices.
            if output.is_some() {
                return Err("multiple callback output projections".into());
            }
            output = Some(projection);
        }
    }
    let (Some(inputs), Some(projection)) = (inputs, output) else {
        return Ok(None);
    };
    let bound = projection.skip_binder();
    let Some(output) = bound.term.as_type() else { return Ok(None) };
    let arguments = bound.projection_term.args.type_at(1);
    let erased = tcx.instantiate_bound_regions_with_erased(projection);
    if inputs != erased.projection_term.args.type_at(1) {
        return Err("ambiguous callback inputs".into());
    }
    let ty::Tuple(raw_inputs) = inputs.kind() else {
        return Ok(None);
    };
    let inputs: Vec<_> = raw_inputs
        .iter()
        .map(|ty| tcx.erase_and_anonymize_regions(ty))
        .collect();
    let static_factory = inputs.is_empty() && types.static_handle(output).is_some();
    // A function value has no fail channel. Only the outer Result travels
    // as a value, and only its success payload can be a tied snapshot.
    let result = result_parts(tcx, output);
    // Fallible FnMut calls need the stateful trait receiver so that an
    // error still leaves the caller with the updated callback.
    if result.is_some() && kinds.contains(&ty::ClosureKind::FnMut)
        && !kinds.contains(&ty::ClosureKind::Fn)
    {
        return Ok(None);
    }
    let success = result.map_or(output, |(ok, _)| ok);
    let mut snapshot_param = None;
    if let ty::Ref(region, inner, hir::Mutability::Not) = *success.kind()
        && !static_factory
    {
        let ty::Tuple(parameters) = arguments.kind() else { return Ok(None) };
        let tied = matches!(region.kind(), ty::ReBound(..))
            && parameters.iter().any(|input| matches!(*input.kind(),
                ty::Ref(source, _, hir::Mutability::Not) if source == region));
        let data = tcx.erase_and_anonymize_regions(inner);
        if !tied || types.borrowed(data) {
            return Err("unsupported callback snapshot".into());
        }
        if let ty::Param(param) = data.kind() {
            snapshot_param = Some(param.index);
        } else if !types.snapshot_cloneable_data(data) {
            return Err("unsupported callback snapshot".into());
        }
    } else if !static_factory && types.borrowed(success) {
        if kinds.contains(&ty::ClosureKind::Fn) {
            return Err("unsupported borrowed callback output".into());
        }
        return Ok(None);
    }
    let Some(erased_output) = erased.term.as_type() else { return Ok(None) };
    let output = tcx.erase_and_anonymize_regions(erased_output);
    let env = ty::TypingEnv::post_analysis(tcx, id);
    let input_ok = |ty: ty::Ty<'tcx>| {
        let inner = ty.peel_refs();
        !crate::types::wide_int(inner)
            && !ty.has_escaping_bound_vars()
            && !inner.has_escaping_bound_vars()
            && !matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && (!ty.is_ref() || inner.has_non_region_param() || inner.is_freeze(tcx, env))
    };
    let nested_result = output.walk().skip(1).filter_map(|arg| arg.as_type())
        .any(|ty| result_parts(tcx, ty).is_some());
    if inputs.iter().any(|ty| !input_ok(*ty))
        || nested_result
        || result.is_some_and(|(_, error)| types.borrowed(error))
    {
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
            && !tcx.is_impl_trait_in_trait(def_id)
            && let ty::Param(owner) = alias.args.type_at(0).kind()
        {
            let legacy = ty.is_ref()
                || tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
                || (tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tcx.parent(def_id))
                    && tcx.item_name(def_id).as_str() == "Item");
            let exact_copy_projection_callback = tcx.trait_of_assoc(id).is_some_and(|owner| {
                let sig = tcx.instantiate_bound_regions_with_erased(
                    tcx.fn_sig(id).instantiate_identity().skip_normalization(),
                );
                crate::lower::callback_bounds(tcx, id, owner, sig.inputs())
            });
            // Shared Fn values can carry an arbitrary projection once the
            // signature declares its witness. FnMut also needs proof that the
            // callback object is forwarded without duplicating its state: either
            // the copied-receiver shape with Copy inputs/result, or the exact
            // same Copy projection throughout the callback signature.
            let generalized = kinds.contains(&ty::ClosureKind::Fn)
                || ((mutable_receiver || exact_copy_projection_callback)
                    && kinds.contains(&ty::ClosureKind::FnMut));
            if legacy || generalized {
                return Ok(projection_name(
                    tcx,
                    projection_owner_name(owner.name, owner.index),
                    def_id,
                ));
            }
        }
        // Owned vectors and singleton tuples move their elements. Resolve
        // Iterator::Item with the witness already declared for its owner.
        let element = match ty.kind() {
            ty::Tuple(fields) if fields.len() == 1 => Some(fields[0]),
            ty::Adt(def, args)
                if tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                    && types.global_allocator(args) => Some(args.type_at(0)),
            _ => None,
        };
        if let Some(element) = element
            && let ty::Alias(_, alias) = element.kind()
            && let ty::AliasTyKind::Projection { def_id } = alias.kind
            && tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
            && let ty::Param(owner) = alias.args.type_at(0).kind()
            && function.traits.contains(&(tcx.parent(def_id), owner.index))
        {
            return function.blood_with_current_projections(types, ty);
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
    let output = callable_type(output);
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
        snapshot_param,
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
    if sig.output().walk().filter_map(|arg| arg.as_type()).any(
        |t| matches!(t.kind(), ty::Param(p) if p.index == index),
    ) {
        return false;
    }
    let (invoked, stored) = callback_uses(tcx, body, index);
    // Invocation can erase a callback object received as `self` or `&mut
    // self`, but not one nested inside an ADT input: that parameter is still
    // needed to name the containing type even when a BaFn* witness calls it.
    let is = |t: Ty<'_>| matches!(t.kind(), ty::Param(p) if p.index == index);
    let within = |t: Ty<'_>| t.walk().filter_map(|arg| arg.as_type()).any(is);
    let receiver_parameter = sig.inputs().iter().any(|&t| is(t.peel_refs()))
        && sig.inputs().iter().all(|&t| is(t.peel_refs()) || !within(t));
    !stored && (whole_parameter(sig, index) || (invoked && receiver_parameter))
}

fn callback_uses<'a>(tcx: TyCtxt<'a>, body: &hir::Body<'a>, index: u32) -> (bool, bool) {
    struct Scan<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        index: u32,
        found: bool,
        stored: bool,
    }
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Scan<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if let hir::ExprKind::Call(fun, args) = expr.kind {
                if let ty::Param(param) = self.check.expr_ty(fun).peel_refs().kind()
                    && param.index == self.index
                {
                    // Even a temporary owner needs the original F, not an
                    // erased closure parameter that cannot be stored.
                    if matches!(fun.kind, ExprKind::Field(..)) {
                        self.stored = true;
                    } else {
                        self.found = true;
                    }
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
                    stored: false,
                };
                hir::intravisit::Visitor::visit_expr(&mut nested, body.value);
                self.found |= nested.found;
                self.stored |= nested.stored;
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
        stored: false,
    };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    (scan.found, scan.stored)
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
// Option<&H> payloads may be represented by value in Blood. The Rust
// reference itself is Copy even when H is not, but the flattened value
// representation is only available for the Copy instantiations admitted by
// the generated Blood signature, so no separate rustc Copy proof is needed.
pub(crate) fn option_ref_copy_param<'tcx>(
    tcx: TyCtxt<'tcx>,
    ty: Ty<'tcx>,
) -> Option<Ty<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if tcx.is_lang_item(def.did(), crate::LangItem::Option)
        && let ty::Ref(_, inner, hir::Mutability::Not) = *args.type_at(0).kind()
        && matches!(inner.kind(), ty::Param(_))
    {
        return Some(inner);
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct NestedProjection {
    // An optional projected implementor. The witness still belongs to the
    // final pair of associated types, e.g. Target: Source<Item: Component>.
    pub(crate) prefix: Option<DefId>,
    first: DefId,
    second: DefId,
    owner: Option<DefId>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct NestedWitness {
    pub path: NestedProjection,
    pub index: u32,
    // A scoped slice operation dispatches on the intermediate type,
    // independently of ordinary methods on the root implementor.
    pub slice: Option<DefId>,
}

impl NestedWitness {
    pub fn name(self, tcx: TyCtxt<'_>) -> String {
        match self.slice {
            Some(method) => format!(
                "BaSlice_{}_{}",
                trait_name(tcx, tcx.parent(method)),
                ident(tcx.item_name(method))
            ),
            None => self.path.witness(tcx),
        }
    }
}

impl NestedProjection {
    pub(crate) fn from_type(ty: Ty<'_>) -> Option<(Self, u32)> {
        fn projection(ty: Ty<'_>) -> Option<(DefId, Ty<'_>)> {
            if let ty::Alias(_, alias) = ty.kind()
                && let ty::AliasTyKind::Projection { def_id } = alias.kind
                && alias.args.len() == 1
            {
                Some((def_id, alias.args.type_at(0)))
            } else {
                None
            }
        }
        let (second, inner) = projection(ty)?;
        let (first, root) = projection(inner)?;
        let (prefix, root) = match projection(root) {
            Some((item, param)) => (Some(item), param),
            None => (None, root),
        };
        let ty::Param(param) = root.kind() else {
            return None;
        };
        Some((
            Self {
                prefix,
                first,
                second,
                owner: None,
            },
            param.index,
        ))
    }

    pub(crate) fn root(self, tcx: TyCtxt<'_>) -> DefId {
        tcx.parent(self.first)
    }

    pub(crate) fn parameter(self, tcx: TyCtxt<'_>) -> String {
        projection_name(tcx, projection_name(tcx, "Self", self.first), self.second)
    }

    pub(crate) fn witness(self, tcx: TyCtxt<'_>) -> String {
        let first = tcx.def_path_str(self.first).replace("::", "_");
        let second = tcx.def_path_str(self.second).replace("::", "_");
        format!("BaNested_{first}_{second}")
    }

    fn implementor_name(self, tcx: TyCtxt<'_>, param: &ty::GenericParamDef) -> String {
        let root = projection_owner_name(param.name, param.index);
        match self.prefix {
            Some(item) => projection_name(tcx, root, item),
            None => root,
        }
    }

    fn first_name(self, tcx: TyCtxt<'_>, param: &ty::GenericParamDef) -> String {
        projection_name(tcx, self.implementor_name(tcx, param), self.first)
    }

    fn parent_path(self) -> Option<Self> {
        Some(Self {
            prefix: None,
            first: self.prefix?,
            second: self.first,
            owner: None,
        })
    }

    fn resolve<'tcx>(
        self,
        tcx: TyCtxt<'tcx>,
        id: DefId,
        param: &ty::GenericParamDef,
    ) -> Option<Ty<'tcx>> {
        let first = if let Some(parent) = self.parent_path() {
            if self.owner.is_some() {
                return None;
            }
            parent.resolve(tcx, id, param)?
        } else {
            let term = normalize_param_projection(tcx, id, param, self.first)?;
            if !same_projection(term, self.first, param) {
                return None;
            }
            term
        };
        if tcx.generics_of(self.second).count() != 1
            || !Function::implied_trait(tcx, id, tcx.parent(self.second), first)
            || tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, self.second)
        {
            return None;
        }
        let projected = Ty::new_projection(tcx, ty::IsRigid::No, self.second, [first]);
        let term = tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::post_analysis(tcx, id),
                ty::Unnormalized::new_wip(projected),
            )
            .ok()?;
        // Equalities resolved to concrete types or other projections use
        // the normal type renderer, never a fresh independent parameter.
        matches!(term.kind(), ty::Alias(_, alias)
            if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == self.second)
                && alias.args.type_at(0) == first)
        .then_some(term)
    }
}

#[derive(Default)]
struct TraitUses {
    // Native comparisons need Blood Ord + Eq, while calls to Rust Ord
    // methods need a dispatch witness for the actual operation.
    comparisons: HashSet<u32>,
    iterator_cursors: HashSet<u32>,
    shared_methods: HashSet<(DefId, u32)>,
    direct: HashSet<(DefId, u32)>,
    nested: HashSet<(NestedProjection, u32)>,
}

struct TraitUseScan<'a, 'tcx> {
    comparisons: HashSet<u32>,
    iterator_cursors: HashSet<u32>,
    shared_methods: HashSet<(DefId, u32)>,
    tcx: TyCtxt<'tcx>,
    check: &'a TypeckResults<'tcx>,
    owner: DefId,
    uses: HashSet<(DefId, u32)>,
    nested_projections: HashSet<(NestedProjection, u32)>,
    edges: Vec<(u32, DefId, u32)>,
    all_trait_impls: &'a HashMap<DefId, Vec<DefId>>,
}

// A call to Into on an integer needs the destination's From witness
// exactly when the caller has the matching From bound. Check its argument
// too, since different implementations may exist for other integer types.
pub(crate) fn integer_from_bound<'tcx>(
    tcx: TyCtxt<'tcx>,
    caller: DefId,
    source: Ty<'tcx>,
    destination: Ty<'tcx>,
) -> Option<DefId> {
    if !matches!(destination.kind(), ty::Param(_)) || !source.is_integral() {
        return None;
    }
    let tr = tcx.get_diagnostic_item(rustc_span::sym::From)?;
    let mut bounds = tcx.param_env(caller).caller_bounds().filter_map(|clause| {
        let bound = clause.as_trait_clause()?.skip_binder();
        (bound.def_id() == tr && bound.self_ty() == destination
            && bound.polarity == ty::ClausePolarity::Positive)
            .then(|| bound.trait_ref.args.type_at(1))
    });
    (bounds.next()? == source && bounds.all(|other| other == source)).then_some(tr)
}

pub(crate) fn repeated_vec_element<'tcx>(
    tcx: TyCtxt<'tcx>,
    method: DefId,
    output: Ty<'tcx>,
) -> Option<Ty<'tcx>> {
    let ty::Adt(def, types) = output.kind() else { return None };
    (!method.is_local()
        && method.krate == def.did().krate
        && tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
        && tcx.parent(method) == tcx.parent(def.did())
        && tcx.opt_item_name(method).is_some_and(|name| name.as_str() == "from_elem"))
        .then(|| types.type_at(0))
}

pub(crate) fn inherent_slice_method(tcx: TyCtxt<'_>, id: DefId, names: &[&str]) -> bool {
    !id.is_local()
        && matches!(tcx.crate_name(id.krate).as_str(), "core" | "alloc")
        && tcx.trait_of_assoc(id).is_none()
        && tcx.opt_item_name(id).is_some_and(|name| names.contains(&name.as_str()))
        && tcx.impl_of_assoc(id).is_some_and(|imp| {
            tcx.type_of(imp).instantiate_identity().skip_normalization().is_slice()
        })
}

impl<'tcx> TraitUseScan<'_, 'tcx> {
    // Option::unwrap_or_default uses the payload's Default implicitly.
    // Record the same bound for method syntax and UFCS.
    fn option_default(&mut self, method: DefId, output: Ty<'tcx>) {
        if matches!(output.kind(), ty::Param(_))
            && self.tcx.opt_item_name(method).is_some_and(|name| name.as_str() == "unwrap_or_default")
            && self.tcx.trait_of_assoc(method).is_none()
            && let Some(implementation) = self.tcx.impl_of_assoc(method)
            && let Some(def) = self.tcx.type_of(implementation).skip_binder().ty_adt_def()
            && self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && let Some(default) = self.tcx.get_diagnostic_item(rustc_span::sym::default_fn)
            && let Some(owner) = self.tcx.trait_of_assoc(default)
        {
            self.record(output, owner);
        }
    }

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

    fn record_nested_projection(&mut self, receiver: Ty<'tcx>, owner: Option<DefId>) {
        if let Some((mut path, index)) = NestedProjection::from_type(receiver)
            && !crate::types::contains_opaque_trait_return(self.tcx, receiver)
        {
            path.owner = owner;
            self.uses
                .insert((self.tcx.parent(path.prefix.unwrap_or(path.first)), index));
            self.nested_projections.insert((path, index));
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
        // Both method syntax and UFCS resolve the slice impl's T here.
        // These operations compare elements even without a binary == in HIR.
        if inherent_slice_method(self.tcx, method, &["contains", "starts_with", "ends_with"])
            && let Some(ty::Param(param)) = args.types().next().map(|ty| ty.kind())
            && let Some(partial_eq) = self.tcx.lang_items().get(crate::LangItem::PartialEq)
        {
            self.uses.insert((partial_eq, param.index));
        }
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
                shared_methods: HashSet::new(),
                tcx: self.tcx,
                check,
                owner: self.owner,
                uses: HashSet::new(),
                nested_projections: HashSet::new(),
                edges: Vec::new(),
                all_trait_impls: self.all_trait_impls,
            };
            hir::intravisit::Visitor::visit_expr(&mut nested, body.value);
            self.comparisons.extend(nested.comparisons);
            self.iterator_cursors.extend(nested.iterator_cursors);
            self.uses.extend(nested.uses);
            self.shared_methods.extend(nested.shared_methods);
            self.nested_projections.extend(nested.nested_projections);
            self.edges.extend(nested.edges);
            return;
        }
        match expr.kind {
            hir::ExprKind::MethodCall(_, receiver, args, _) => {
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    && let Some(tr) = self.tcx.trait_of_assoc(method)
                {
                    // A projected slice may live entirely in local bindings.
                    if let ty::Ref(_, slice, hir::Mutability::Mut) =
                        *self.check.expr_ty(expr).kind()
                        && let ty::Slice(element) = *slice.kind()
                        && let Some((path, _)) = NestedProjection::from_type(element)
                        && path.prefix.is_none()
                        && self.tcx.parent(path.second) == tr
                    {
                        // Use the element's unique local scalar bound as the
                        // conversion witness, even without a constant read.
                        let tcx = self.tcx;
                        let identity = ty::GenericArgs::identity_for_item(tcx, path.second);
                        let mut owners = tcx.explicit_item_bounds(path.second)
                            .iter_instantiated_copied(tcx, identity)
                            .filter_map(|bound| {
                                let (clause, _) = bound.skip_norm_wip();
                                let bound = clause.as_trait_clause()?.skip_binder();
                                let id = bound.def_id();
                                (matches!(bound.self_ty().kind(), ty::Alias(_, a)
                                    if matches!(a.kind, ty::AliasTyKind::Projection { def_id } if def_id == path.second))
                                    && id.is_local() && tcx.generics_of(id).count() == 1
                                    && associated_types(tcx, id).is_empty()
                                    && self.all_trait_impls.get(&id).is_some_and(|impls| !impls.is_empty()
                                        && impls.iter().all(|&imp| tcx.type_of(imp).instantiate_identity().skip_normalization().is_numeric()))
                                ).then_some(id)
                            });
                        let owner = owners.next().filter(|_| owners.next().is_none());
                        self.record_nested_projection(element, owner);
                    }
                    let ty = self.check.expr_ty(receiver);
                    // Only propagate a method argument that can be recovered
                    // from the trait bound itself: P: Pick<S::Item>, pick::<S>.
                    if tr.is_local()
                        && let ty::Param(param) = ty.kind()
                        && let site = self.check.node_args(expr.hir_id)
                        && site.len() == 3
                        && self.tcx.generics_of(tr).count() == 2
                        && let Some(item) = site[1].as_type()
                        && let ty::Alias(_, projection) = item.kind()
                        && matches!(projection.kind, ty::AliasTyKind::Projection { .. })
                        && projection.args.len() == 1
                        && site[2] == projection.args[0]
                        && site[2].as_type().is_some_and(|t| matches!(t.kind(), ty::Param(_)))
                    {
                        self.shared_methods.insert((method, param.index));
                    }
                    if self.tcx.is_lang_item(method, crate::LangItem::IteratorNext)
                        && let ty::Param(param) = ty.peel_refs().kind()
                    {
                        self.iterator_cursors.insert(param.index);
                    }
                    // Terminal defaults reduced to polling next consume the
                    // iterator cursor even when Item is concrete. Treating the
                    // owned input as a plain sequence would erase its actual
                    // iterator state and drop the witness requirement.
                    let terminal = self.tcx.item_name(method);
                    let forward = Some(tr) == self.tcx.lang_items().iterator_trait()
                        && matches!(terminal.as_str(), "all" | "any" | "find" | "find_map");
                    let reverse = terminal.as_str() == "rfind"
                        && self.tcx.crate_name(tr.krate).as_str() == "core"
                        && self.tcx.item_name(tr).as_str() == "DoubleEndedIterator";
                    let mut reverse_cursor = None;
                    if forward && terminal.as_str() == "find_map"
                        && let Some((base, owner, _)) =
                            crate::types::reversed_reborrow(self.tcx, self.check, method, receiver)
                    {
                        if let ty::Param(param) = self.check.expr_ty(base).peel_refs().kind() {
                            self.uses.insert((owner, param.index));
                            self.iterator_cursors.insert(param.index);
                        } else {
                            reverse_cursor = Some((base, owner));
                        }
                    } else if terminal.as_str() == "rfold"
                        && self.tcx.crate_name(tr.krate).as_str() == "core"
                        && self.tcx.item_name(tr).as_str() == "DoubleEndedIterator"
                    {
                        reverse_cursor = Some((receiver, tr));
                    }
                    if let Some((base, owner)) = reverse_cursor
                        && let Some(inner) = crate::types::enumerate_cursor_inner(
                            self.tcx, self.check.expr_ty(base).peel_refs(),
                        )
                        && let ty::Param(param) = inner.kind()
                        && let Some(exact) = crate::types::exact_size_iterator(self.tcx)
                    {
                        self.uses.insert((owner, param.index));
                        self.uses.insert((exact, param.index));
                        self.iterator_cursors.insert(param.index);
                    }
                    if (forward || reverse)
                        && matches!(receiver.kind, hir::ExprKind::Path(_) | hir::ExprKind::Field(..))
                        && let ty::Param(param) = self
                            .check
                            .expr_ty_adjusted(receiver)
                            .peel_refs()
                            .kind()
                    {
                        self.iterator_cursors.insert(param.index);
                    }
                    // A terminal on an Enumerate cursor polls the inner
                    // parametric iterator through the same cursor
                    // representation, so the inner parameter carries the
                    // witness requirement even though the method resolves
                    // on the standard adapter.
                    if Some(tr) == self.tcx.lang_items().iterator_trait()
                        && matches!(terminal.as_str(), "find_map" | "fold")
                        && matches!(receiver.kind, hir::ExprKind::Path(_) | hir::ExprKind::Field(..))
                        && self.check.expr_ty(receiver).peel_refs()
                            == self.check.expr_ty_adjusted(receiver).peel_refs()
                        && let Some(inner) = crate::types::enumerate_cursor_inner(
                            self.tcx, self.check.expr_ty(receiver).peel_refs(),
                        )
                        && let ty::Param(param) = inner.kind()
                    {
                        self.uses.insert((tr, param.index));
                        self.iterator_cursors.insert(param.index);
                    }
                    if Some(tr) == self.tcx.lang_items().iterator_trait()
                        && matches!(self.tcx.item_name(method).as_str(), "min_by" | "max_by")
                        && let hir::ExprKind::MethodCall(_, base, [], _) = receiver.kind
                        && let Some(adapter) = self.check.type_dependent_def_id(receiver.hir_id)
                        && self.tcx.trait_of_assoc(adapter) == Some(tr)
                        && self.tcx.item_name(adapter).as_str() == "enumerate"
                        && let ty::Param(param) = self.check.expr_ty_adjusted(base).kind()
                    {
                        self.iterator_cursors.insert(param.index);
                    }
                    // A short-circuiting reduction over an opaque IntoIter
                    // needs the original cursor even through forwarders.
                    // The implicit into_iter of a for loop can still stream.
                    if self.tcx.lang_items().iterator_trait() == Some(tr)
                        && matches!(self.tcx.item_name(method).as_str(), "all" | "any")
                        && let hir::ExprKind::MethodCall(_, source, [], _) = receiver.kind
                        && let Some(into) = self.check.type_dependent_def_id(receiver.hir_id)
                        && let Some(owner) = self.tcx.trait_of_assoc(into)
                        && self.tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, owner)
                        && let ty::Param(param) = self.check.expr_ty_adjusted(source).kind()
                    {
                        self.iterator_cursors.insert(param.index);
                    }
                    if self.tcx.is_diagnostic_item(rustc_span::sym::Into, tr)
                        && let Some(from) = integer_from_bound(
                            self.tcx, self.owner, self.check.expr_ty_adjusted(receiver),
                            self.check.expr_ty(expr),
                        )
                    {
                        self.record(self.check.expr_ty(expr), from);
                    }
                    // Extend's contract requires the input to be an
                    // IntoIterator. The consuming implementation needs that
                    // witness state even though the trait method receiver is
                    // already concrete.
                    if self.tcx.item_name(method).as_str() == "extend"
                        && self.tcx.item_name(tr).as_str() == "Extend"
                        && self.tcx.crate_name(tr.krate).as_str() == "core"
                        && let [input] = args
                        && let ty::Param(param) = self.check.expr_ty(input).kind()
                        && let Some(into_iter) = self.tcx.get_diagnostic_item(rustc_span::sym::IntoIterator)
                    {
                        self.uses.insert((into_iter, param.index));
                    }
                    let native_comparison = self.native_comparison(tr, ty);
                    if native_comparison.is_some() {
                        if let ty::Param(param) = ty.peel_refs().kind() {
                            self.comparisons.insert(param.index);
                        }
                    } else if crate::types::extend_once_argument(self.tcx, self.check, method, args)
                        .is_none()
                    {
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
                    if self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
                        && self.tcx.item_name(method).as_str() == "cloned"
                        && let Some(item_id) = self.tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)
                        && let Some(clone) = self.tcx.lang_items().clone_trait()
                    {
                        let projection = ty::Ty::new_projection(
                            self.tcx,
                            ty::IsRigid::No,
                            item_id,
                            [ty],
                        );
                        let item = self
                            .tcx
                            .try_normalize_erasing_regions(
                                ty::TypingEnv::post_analysis(self.tcx, self.owner),
                                ty::Unnormalized::new_wip(projection),
                            )
                            .ok();
                        if let Some(ty::Param(param)) = item.map(|item| *item.peel_refs().kind()) {
                            self.uses.insert((clone, param.index));
                        }
                    }
                }
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id) {
                    let input = self.check.expr_ty(receiver).peel_refs();
                    let output = self.check.expr_ty(expr);
                    // Ordered set edits and map cursors depend on the key's
                    // native ordering even without an explicit comparison.
                    if let ty::Adt(def, args) = input.kind()
                        && let Some(key) = args.types().next()
                    {
                        let name = self.tcx.item_name(method);
                        let owner = self.tcx.trait_of_assoc(method);
                        let set_edit = self.tcx.is_diagnostic_item(
                            rustc_span::Symbol::intern("BTreeSet"), def.did(),
                        )
                        && owner.is_none()
                        && matches!(
                            name.as_str(),
                            "insert" | "remove" | "contains" | "pop_first"
                        );
                        let map_cursor = self.tcx.is_diagnostic_item(rustc_span::sym::BTreeMap, def.did())
                            && match name.as_str() {
                                "iter" | "keys" | "values" | "into_values" | "insert" | "remove"
                                | "entry" | "get" | "get_mut" | "contains_key" | "get_key_value" | "remove_entry" => owner.is_none(),
                                "into_iter" => owner.is_some_and(|tr| {
                                    self.tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tr)
                                }),
                                "index" => owner.is_some_and(|tr| {
                                    self.tcx.lang_items().index_trait() == Some(tr)
                                }),
                                _ => false,
                            };
                        if set_edit || map_cursor {
                            // Structural tuple keys order each leaf; a generic
                            // leaf is a hidden native comparison just like a
                            // directly generic key.
                            for part in key.walk().filter_map(|arg| arg.as_type()) {
                                if let ty::Param(param) = part.kind() {
                                    self.comparisons.insert(param.index);
                                }
                            }
                        }
                    }
                    self.option_default(method, output);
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
                    if inherent_slice_method(self.tcx, method, &["binary_search", "sort", "sort_unstable"])
                        && let ty::Slice(element) = self.check.expr_ty_adjusted(receiver).peel_refs().kind()
                    {
                        // Tuple ordering compares each generic leaf, even
                        // though the caller contains no ordering expression.
                        for part in element.walk().filter_map(|arg| arg.as_type()) {
                            if let ty::Param(param) = part.kind() {
                                self.comparisons.insert(param.index);
                            }
                        }
                    }
                    if let ty::Adt(def, args) = input.kind()
                        && !def.did().is_local()
                        && self.tcx.crate_name(def.did().krate).as_str() == "alloc"
                        && self.tcx.def_path_str(def.did()) == "std::collections::BinaryHeap"
                        && self.tcx.trait_of_assoc(method).is_none()
                        && matches!(self.tcx.item_name(method).as_str(), "push" | "pop")
                    {
                        // Heap maintenance uses the element ordering even when
                        // the source contains no explicit comparison.
                        for part in args.type_at(0).walk().filter_map(|arg| arg.as_type()) {
                            if let ty::Param(param) = part.kind() {
                                self.comparisons.insert(param.index);
                            }
                        }
                    }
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
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    && self.tcx.item_name(method).as_str() == "index"
                    && self.tcx.trait_of_assoc(method).is_some_and(|tr| {
                        self.tcx.lang_items().index_trait() == Some(tr)
                    })
                    && let ty::Adt(def, args) = self.check.expr_ty(base).peel_refs().kind()
                    && self.tcx.is_diagnostic_item(rustc_span::sym::BTreeMap, def.did())
                    && let ty::Param(param) = args.type_at(0).kind()
                {
                    // Indexing an ordered map performs the same hidden key
                    // lookup as get, even though the source uses index syntax.
                    self.comparisons.insert(param.index);
                }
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
                    let vec_eq_param = |value: ty::Ty<'tcx>| -> Option<ty::Ty<'tcx>> {
                        let ty::Adt(def, args) = *value.peel_refs().kind() else {
                            return None;
                        };
                        self.tcx
                            .is_diagnostic_item(rustc_span::sym::Vec, def.did())
                            .then(|| args.type_at(0).peel_refs())
                            .filter(|elem| matches!(elem.kind(), ty::Param(_)))
                    };
                    if self.tcx.is_lang_item(tr, crate::LangItem::PartialEq)
                        && ty == self.check.expr_ty(right)
                        && let Some(inner) = option_ref_copy_param(self.tcx, ty)
                    {
                        self.record(inner, tr);
                    } else if self.tcx.is_lang_item(tr, crate::LangItem::PartialEq)
                        && ty == self.check.expr_ty(right)
                        && let Some(elem) = vec_eq_param(ty)
                    {
                        self.record(elem, tr);
                    } else if self.native_comparison(tr, ty).is_some() {
                        if let ty::Param(param) = ty.peel_refs().kind() {
                            self.comparisons.insert(param.index);
                        }
                    } else {
                        self.record(ty, tr);
                    }
                }
            }
            hir::ExprKind::Call(fun, call_args) => {
                if let ty::FnDef(method, args) = *self.check.expr_ty(fun).kind() {
                    // The desugared head of a for loop calls
                    // IntoIterator::into_iter without method syntax. Shared
                    // ordered-map iteration still has ascending-key semantics,
                    // so record that hidden use of Ord.
                    if self.tcx.item_name(method).as_str() == "into_iter"
                        && self.tcx.trait_of_assoc(method).is_some_and(|tr| {
                            self.tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tr)
                        })
                        && let [input] = call_args
                        && let input_ty = self.check.expr_ty_adjusted(input).peel_refs()
                        && let ty::Adt(def, input_args) = input_ty.kind()
                        && self.tcx.is_diagnostic_item(rustc_span::sym::BTreeMap, def.did())
                        && let Some(key) = input_args.types().next()
                        && let ty::Param(param) = key.kind()
                    {
                        self.comparisons.insert(param.index);
                    }
                    if let Some(element) = repeated_vec_element(self.tcx, method, self.check.expr_ty(expr))
                        && let ty::Param(param) = element.kind()
                        && let Some(clone) = self.tcx.lang_items().clone_trait()
                    {
                        self.uses.insert((clone, param.index));
                    }
                    // The for-loop conversion on &mut I returns the very
                    // same reference. Its implicit next records Iterator on I.
                    // Peeling &mut and recording IntoIterator on I would demand
                    // an unrelated consuming implementation from callers.
                    if self.tcx.is_lang_item(method, crate::LangItem::IntoIterIntoIter)
                        && let [source] = call_args
                        && let ty::Ref(_, inner, hir::Mutability::Mut) = self.check.expr_ty(source).kind()
                        && matches!(inner.kind(), ty::Param(_))
                        && self.check.expr_ty(expr) == self.check.expr_ty(source)
                        && matches!(self.tcx.parent_hir_node(expr.hir_id),
                            hir::Node::Expr(parent)
                                if matches!(parent.kind, hir::ExprKind::Match(_, _, hir::MatchSource::ForLoopDesugar)))
                    {
                        self.visit_expr(source);
                        return;
                    }
                    self.option_default(method, self.check.expr_ty(expr));
                    // The FromIterator contract itself requires the input to be
                    // an IntoIterator. Even when rustc resolves a concrete
                    // external implementation, lowering that consumption needs
                    // the input iterator witness and its associated state.
                    if self.tcx.item_name(method).as_str() == "from_iter"
                        && self.tcx.trait_of_assoc(method).is_some_and(|tr| {
                            matches!(
                                self.tcx.def_path_str(tr).as_str(),
                                "core::iter::traits::collect::FromIterator" | "core::iter::FromIterator" | "std::iter::FromIterator"
                            )
                        })
                        && let [input] = call_args
                        && let ty::Param(param) = self.check.expr_ty(input).kind()
                        && let Some(into_iter) = self.tcx.get_diagnostic_item(rustc_span::sym::IntoIterator)
                    {
                        self.uses.insert((into_iter, param.index));
                    }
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
                    if let Some(conversion) = crate::lower::num_cast_free_method(self.tcx, method)
                        && let Some(tr) = self.tcx.trait_of_assoc(conversion)
                        && args.skip_binder().len() == 2
                    {
                        if let Some(input) = args.skip_binder()[0].as_type() {
                            self.record(input, tr);
                        }
                        if let Some(output) = args.skip_binder()[1].as_type() {
                            self.record(output, tr);
                        }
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
                                self.record_nested_projection(self_ty, Some(tr));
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
    types: &Types<'tcx>,
    ids: &[DefId],
) -> HashMap<DefId, TraitUses> {
    let tcx = types.tcx;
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
            shared_methods: HashSet::new(),
            tcx,
            check,
            owner: id,
            uses: HashSet::new(),
            nested_projections: HashSet::new(),
            edges: Vec::new(),
            all_trait_impls: &types.all_trait_impls,
        };
        hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
        let sig = tcx
            .liberate_late_bound_regions(id, tcx.fn_sig(id).instantiate_identity().skip_norm_wip());
        let absent = direct_tail(body.value).is_some_and(|tail| loan_option_none(tcx, check, tail));
        // In an impl, Self::Item may normalize to a chain rooted at
        // one of the impl type parameters.
        if sig.has_aliases()
            && let Ok(normal) = normalized_signature(tcx, Key::original(id))
        {
            for (index, ty) in normal.inputs_and_output.iter().enumerate() {
                if index < normal.inputs().len() || !absent {
                    for part in ty.walk().filter_map(|arg| arg.as_type()) {
                        scan.record_nested_projection(part, None);
                    }
                }
            }
        }
        for (index, ty) in sig.inputs_and_output.iter().enumerate() {
            for part in ty.walk().filter_map(|arg| arg.as_type()) {
                // A direct None already has a tag-only representation if its
                // payload cannot be rendered. Keep that ABI.
                if index < sig.inputs().len() || !absent {
                    scan.record_nested_projection(part, None);
                }
                if let ty::Alias(_, alias) = part.kind()
                    && let ty::AliasTyKind::Projection { def_id } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind()
                {
                    scan.uses.insert((tcx.parent(def_id), param.index));
                }
            }
        }
        // A nested projection may only appear in a constraint such as
        // C: Deref<Target = [<T::Element as Storage>::Word]>.
        for clause in tcx.param_env(id).caller_bounds() {
            if let Some(bound) = clause.as_projection_clause()
                && let Some(term) = bound.skip_binder().term.as_type()
            {
                for part in term.walk().filter_map(|arg| arg.as_type()) {
                    scan.record_nested_projection(part, None);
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
        // When the callee keeps its Iterator parameter (e.g. Item is
        // abstract), a forwarder with a concrete Item must keep it too.
        // Otherwise the slice parameter leaves an unbound iterator type
        // in the forwarded call.
        for &(owner, index) in &scan.uses {
            if Some(owner) == tcx.lang_items().iterator_trait()
                && (!whole_parameter(sig, index)
                    || stream(types, id, tcx.generics_of(id).param_at(index as usize, tcx)).is_none())
            {
                scan.iterator_cursors.insert(index);
            }
        }
        scans.insert(
            id,
            TraitUses {
                comparisons: scan.comparisons,
                iterator_cursors: scan.iterator_cursors,
                direct: scan.uses,
                shared_methods: scan.shared_methods,
                nested: scan.nested_projections,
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
                for &(method, index) in &requirements.shared_methods {
                    if index == callee_param {
                        additions.shared_methods.insert((method, caller_param));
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
            for addition in additions.shared_methods {
                changed |= entry.shared_methods.insert(addition);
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
                    && !tcx.is_impl_trait_in_trait(term_item)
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

// A higher-ranked input can be borrowed for just the operation. Require
// an associated output fixed independently of that loan, so no reference
// into the item can escape through the result.
pub(crate) fn shared_item_argument<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
    owner: DefId,
    receiver: Ty<'tcx>,
    item: Ty<'tcx>,
) -> Option<DefId> {
    if !owner.is_local() || tcx.generics_of(owner).count() != 2 {
        return None;
    }
    let ty::Alias(_, alias) = item.kind() else {
        return None;
    };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else {
        return None;
    };
    if !tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id) {
        return None;
    }
    tcx.param_env(id).caller_bounds().find_map(|clause| {
        let bound = clause.as_projection_clause()?.skip_binder();
        if tcx.parent(bound.def_id()) != owner
            || bound.projection_term.self_ty() != receiver
            || !matches!(bound.term.as_type()?.kind(), ty::Param(_))
        {
            return None;
        }
        let input = bound.projection_term.args.get(1)?.as_type()?;
        match *input.kind() {
            ty::Ref(region, inner, hir::Mutability::Not)
                if matches!(region.kind(), ty::ReBound(..)) && inner == item =>
            {
                Some(bound.def_id())
            }
            _ => None,
        }
    })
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
                && !tcx.is_impl_trait_in_trait(assoc)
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
    if !matches!(ty.kind(), ty::Ref(_, inner, _) if inner.is_adt() || inner.is_trait()) {
        return false;
    }
    let binding = match pat.kind {
        PatKind::Wild => return true,
        PatKind::Binding(hir::BindingMode::NONE, id, _, None) => id,
        _ => return false,
    };
    only_borrow_uses(body, binding, &HashSet::new())
}

pub(crate) fn only_borrow_uses<'tcx>(
    body: &'tcx hir::Body<'tcx>,
    binding: hir::HirId,
    allowed: &HashSet<hir::HirId>,
) -> bool {
    use hir::intravisit::{self, Visitor};
    struct Scan<'a> {
        binding: hir::HirId,
        allowed: &'a HashSet<hir::HirId>,
        used: bool,
    }
    impl<'tcx> Visitor<'tcx> for Scan<'_> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            match expr.kind {
                hir::ExprKind::Closure(..) => self.used = true,
                hir::ExprKind::Path(hir::QPath::Resolved(_, path))
                    if path.res == Res::Local(self.binding)
                        && !self.allowed.contains(&expr.hir_id) => self.used = true,
                _ => intravisit::walk_expr(self, expr),
            }
        }
    }
    let mut scan = Scan { binding, allowed, used: false };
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

// A chunk is a view into the original backing slice. Its lifetime in Rust
// belongs to the cursor's data, independent of the short mutable reborrow.
// Blood can express the narrower loan on a direct parameter projection.
fn chunk_view_input<'tcx>(tcx: TyCtxt<'tcx>, body: &hir::Body<'tcx>) -> Option<usize> {
    let tail = direct_tail(body.value)?;
    let hir::ExprKind::MethodCall(_, receiver, [], _) = tail.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let def = check.expr_ty(receiver).peel_refs().ty_adt_def()?;
    if !crate::types::is_chunks_exact(tcx, def.did()) {
        return None;
    }
    let method = check.type_dependent_def_id(tail.hir_id)?;
    let owner = tcx.trait_of_assoc(method)?;
    match tcx.item_name(method).as_str() {
        "next" if tcx.is_lang_item(owner, crate::LangItem::Iterator) => {}
        "next_back" if tcx.crate_name(owner.krate).as_str() == "core"
            && tcx.item_name(owner).as_str() == "DoubleEndedIterator" => {}
        _ => return None,
    }
    body.params.iter().position(|param| {
        matches!(param.pat.kind, PatKind::Binding(_, root, _, None)
            if matches!(check.node_type(param.pat.hir_id).kind(), ty::Ref(_, _, hir::Mutability::Mut))
                && loan_field_path(check, receiver, root).is_some())
    })
}

// Only the builtin array-to-slice coercion on a direct receiver field
// is transparent. A user Deref or even a prologue may have side effects.
pub(crate) fn projected_slice_field(tcx: TyCtxt<'_>, method: DefId) -> Option<String> {
    slice_field(tcx, method, hir::Mutability::Mut)
}

pub(crate) fn slice_field(
    tcx: TyCtxt<'_>,
    method: DefId,
    mutability: hir::Mutability,
) -> Option<String> {
    let body = tcx.hir_body_owned_by(method.as_local()?);
    let [param] = body.params else { return None };
    let PatKind::Binding(_, root, _, None) = param.pat.kind else {
        return None;
    };
    let tail = direct_tail(body.value)?;
    let hir::ExprKind::AddrOf(hir::BorrowKind::Ref, mode, place) = tail.kind else {
        return None;
    };
    let hir::ExprKind::Field(base, field) = place.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    if mode != mutability
        || loan_path_local(check, base) != Some(root)
        || !matches!(
            check.expr_ty(base).kind(),
            ty::Ref(_, _, mode) if *mode == mutability
        )
        || !matches!(check.expr_adjustments(base), [adjustment]
            if matches!(adjustment.kind, ty::adjustment::Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin)))
        || !check.expr_ty(place).is_array()
    {
        return None;
    }
    Some(ident(field))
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

pub(crate) fn loan_option_none<'tcx>(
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

// Prove the storage behind a returned map value before choosing its ABI.
// A literal expect message has no eager effects. No alternative fallback
// can supply storage, and the lookup must borrow the unique input directly.
fn map_value_loan<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    root: hir::HirId,
    output: Ty<'tcx>,
) -> Option<(hir::HirId, Ty<'tcx>)> {
    let tcx = types.tcx;
    let tail = direct_tail(body.value)?;
    let (lookup, reference) = if let Some(inner) = types.option_payload(output) {
        (tail, inner)
    } else {
        let ExprKind::MethodCall(_, source, args, _) = tail.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(tail.hir_id)?;
        // Safe, unconstrained Option<T> -> T, optionally with a literal
        // &str message. A Default bound or a caller-supplied T would allow
        // the method to return a different place when the entry is absent.
        let sig = tcx.fn_sig(method).instantiate_identity().skip_binder();
        if !types.is_option_method(method)
            || sig.safety().is_unsafe()
            || tcx.param_env(method).caller_bounds().any(|clause| {
                clause.as_trait_clause().is_some_and(|bound| {
                    !tcx.is_lang_item(bound.skip_binder().def_id(), crate::LangItem::Sized)
                })
            })
            || types.option_payload(sig.inputs()[0]) != Some(sig.output())
            || !matches!(args, [] | [Expr { kind: ExprKind::Lit(_), .. }])
            || sig.inputs().get(1).is_some_and(|arg| !arg.peel_refs().is_str())
        {
            return None;
        }
        (source, output)
    };
    let ty::Ref(_, value, hir::Mutability::Mut) = *reference.kind() else {
        return None;
    };
    let ExprKind::MethodCall(_, receiver, [query], _) = lookup.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(lookup.hir_id)?;
    let implementation = tcx.impl_of_assoc(method)?;
    let map = check.expr_ty(receiver).peel_refs();
    let (key, stored) = types.tree_map_parts(map)?;
    // Resolve the inherent BTreeMap lookup by its unique borrow contract
    // (&mut BTreeMap<K, V>, &Q) -> Option<&mut V>.
    let payload = types.option_payload(check.expr_ty(lookup))?;
    if key.has_non_region_param()
        || !matches!(tcx.def_kind(implementation), DefKind::Impl { of_trait: false })
        || tcx.type_of(implementation).skip_binder().ty_adt_def() != map.ty_adt_def()
        || !check.expr_ty_adjusted(receiver).is_mutable_ptr()
        || !matches!(check.expr_ty_adjusted(query).kind(), ty::Ref(_, _, hir::Mutability::Not))
        || !matches!(payload.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == stored)
        || loan_field_path(check, receiver, root).is_none()
        || check.expr_ty_adjusted(tail) != check.expr_ty(tail)
    {
        return None;
    }
    let mut scan = HasReturn { found: false };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    (!scan.found).then(|| (lookup.hir_id, Ty::new_tup(tcx, &[key, value])))
}

fn loan_projection<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<LoanProjection<'tcx>> {
    if !key.id.is_local() {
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
    let body = tcx.hir_body_owned_by(key.id.expect_local());
    let check = tcx.typeck(body.id().hir_id.owner.def_id);
    let Some(param) = body.params.get(input_index) else {
        return None;
    };
    let PatKind::Binding(_, root, _, None) = param.pat.kind else {
        return None;
    };
    if let Some((lookup, pair)) = map_value_loan(types, check, body, root, output) {
        return Some(LoanProjection {
            input: input_index,
            payload: pair,
            kind: LoanProjectionKind::MapValue(lookup),
        });
    }
    if let ty::Adt(def, args) = output.kind()
        && tcx.is_lang_item(def.did(), crate::LangItem::Option)
        && (crate::types::mutable_unit(args.type_at(0))
            || types.mutable_loan_payload(args.type_at(0)).is_some())
        && let Some(tail) = direct_tail(body.value)
        && let hir::ExprKind::MethodCall(_, receiver, [index], _) = tail.kind
        && check.expr_ty(index).is_usize()
        && let Some(method) = check.type_dependent_def_id(tail.hir_id)
        && inherent_slice_method(tcx, method, &["get_mut"])
        && loan_field_path(check, receiver, root).is_some()
        && matches!(check.expr_ty(receiver).peel_refs().kind(), ty::Adt(def, args)
            if tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                && types.global_allocator(args))
    {
        // A one-element slice reborrows the original storage, including for
        // generic elements. No copy or reconstruction of the owner is needed.
        return Some(LoanProjection {
            input: input_index,
            payload: args.type_at(0).peel_refs(),
            kind: LoanProjectionKind::Indexed(root),
        });
    }
    // Generic arguments unrelated to the loan (for example a callback)
    // cannot change the identity of a directly returned concrete owner.
    let generic = sig.inputs_and_output.iter().any(|ty| ty.has_non_region_param());
    if generic && (owner.has_non_region_param() || output.has_non_region_param()) {
        return None;
    }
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
        let forwarded = !generic && matches!(tail.kind, hir::ExprKind::MethodCall(_, receiver, _, _)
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
    if generic {
        return None;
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
        if payload != owner || body.params.len() != 2 {
            return None;
        }
        let kind = forwarded_keyed_loan(types, check, body, tail, input_index, owner)?;
        return Some(LoanProjection { input: input_index, payload, kind });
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
    let mut indexed = None;
    let mut none = false;
    for arm in arms {
        // A guard can run arbitrary effects and change which arm fires, so no
        // arm of a dissolved loan match may carry one. Every arm must also be
        // one of the proven shapes exactly; anything else is rejected rather
        // than skipped.
        if arm.guard.is_some() {
            return None;
        }
        if matches!(arm.pat.kind, PatKind::Wild) && loan_option_none(tcx, check, arm.body) {
            none = true;
        } else if let Some((name, _)) = loan_some_binding(tcx, check, arm) {
            if none {
                return None;
            }
            if variant.replace(name).is_some() || indexed.is_some() {
                return None;
            }
        } else if payload == owner
            && body.params.len() == 2
            && let Some(kind) =
                loan_indexed_variant_binding(tcx, types, check, arm, owner, body)
        {
            if none || variant.is_some() {
                return None;
            }
            if indexed.replace(kind).is_some() {
                return None;
            }
        } else {
            return None;
        }
    }
    if !none {
        return None;
    }
    // Copying the payload out and reconstructing the owner drops temporary
    // copies at points Rust never runs a destructor. Any handwritten Drop in
    // the owner tree makes that observable, so such owners are rejected.
    if types.has_observable_drop(owner, ty::TypingEnv::post_analysis(tcx, key.id)) {
        return None;
    }
    if let Some(kind) = indexed {
        return Some(LoanProjection {
            input: input_index,
            payload,
            kind,
        });
    }
    Some(LoanProjection {
        input: input_index,
        payload,
        kind: LoanProjectionKind::EnumVariant(variant?),
    })
}

// Both indexed projections return the selected value and a snapshot of the
// original enum. The caller can then update just the borrowed element.
fn loan_indexed_variant_binding<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    arm: &hir::Arm<'tcx>,
    owner: Ty<'tcx>,
    fn_body: &hir::Body<'tcx>,
) -> Option<LoanProjectionKind> {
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
    let binding_ty = check.node_type(key);
    let ty::Ref(_, map_ty, hir::Mutability::Mut) = binding_ty.kind() else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, arm.pat.hir_id) else {
        return None;
    };
    let variant_did = tcx.parent(ctor);
    if tcx.def_kind(variant_did) != DefKind::Variant {
        return None;
    }
    let mut body = arm.body;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = body.kind {
        body = inner;
    }
    let hir::ExprKind::MethodCall(_, receiver, [index], _) = body.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(body.hir_id)?;
    if loan_path_local(check, receiver) != Some(key) {
        return None;
    }
    let param = loan_param_position(check, index, fn_body)?;
    let variant = ident(tcx.item_name(variant_did));
    if let ty::Adt(def, args) = map_ty.kind()
        && tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
        && types.global_allocator(args)
        && args.type_at(0) == owner
        && check.expr_ty(index).is_usize()
        && inherent_slice_method(tcx, method, &["get_mut"])
    {
        return Some(LoanProjectionKind::EnumVariantIndexed(variant, index.hir_id, param));
    }
    if !check.expr_ty(index).peel_refs().is_str()
        || adjusted_deref(check, receiver) || adjusted_deref(check, index)
    {
        return None;
    }
    let direct = types.tree_map_parts(*map_ty);
    let (field, key_ty, value_ty) = if let Some((key_ty, value_ty)) = direct {
        (None, key_ty, value_ty)
    } else {
        let ty::Adt(def, args) = map_ty.kind() else {
            return None;
        };
        if !def.is_struct() || def.all_fields().count() != 1 {
            return None;
        }
        let single = def.all_fields().next()?;
        let field_ty = tcx
            .type_of(single.did)
            .instantiate(tcx, args)
            .skip_normalization();
        let Some((key_ty, value_ty)) = types.tree_map_parts(field_ty) else {
            return None;
        };
        (Some(ident(single.name).to_string()), key_ty, value_ty)
    };
    if value_ty != owner
        || !matches!(key_ty.kind(), ty::Adt(def, _) if tcx.is_lang_item(def.did(), crate::LangItem::String))
    {
        return None;
    }
    let verified = match field {
        None => inherent_tree_lookup(tcx, method),
        Some(_) => forwarding_tree_lookup(tcx, types, method),
    };
    verified.then_some(LoanProjectionKind::EnumVariantKeyed(variant, Some(index.hir_id), param, field))
}

// Only a direct call with the same mutable owner and the entire borrowed
// text can reuse the callee's writeback. Require a match in the callee
// before inspecting its projection, so cycles cannot recurse here.
fn forwarded_keyed_loan<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    body: &hir::Body<'tcx>,
    tail: &hir::Expr<'tcx>,
    input: usize,
    owner: Ty<'tcx>,
) -> Option<LoanProjectionKind> {
    let tcx = types.tcx;
    let (id, args, actual) = match tail.kind {
        hir::ExprKind::MethodCall(_, receiver, [arg], _) => (
            check.type_dependent_def_id(tail.hir_id)?,
            check.node_args(tail.hir_id),
            [receiver, arg],
        ),
        hir::ExprKind::Call(fun, [first, second]) if matches!(fun.kind, hir::ExprKind::Path(_)) => {
            let ty::FnDef(id, args) = *check.expr_ty(fun).kind() else {
                return None;
            };
            (id, args.skip_binder(), [first, second])
        }
        _ => return None,
    };
    let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
    let instance = ty::Instance::try_resolve(tcx, env, id, args).ok()??;
    let id = instance.def_id();
    let callee = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    if !matches!(direct_tail(callee.value)?.kind, hir::ExprKind::Match(..))
        || !check.expr_adjustments(tail).is_empty()
        || actual.iter().any(|arg| adjusted_deref(check, arg))
    {
        return None;
    }
    let sig = tcx.fn_sig(id).instantiate(tcx, instance.args).skip_binder();
    let key = Key { id, args: None, array_views: 0 };
    let loan = loan_projection(tcx, types, key, sig)?;
    let LoanProjectionKind::EnumVariantKeyed(variant, Some(_), param, field) = loan.kind else {
        return None;
    };
    let value = actual[loan.input];
    if loan.payload != owner || loan_param_position(check, value, body)? != input {
        return None;
    }
    let mut query = actual[param];
    if let hir::ExprKind::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, inner) = query.kind {
        query = inner;
    }
    if let hir::ExprKind::Index(base, range, _) = query.kind {
        if !matches!(range.kind, hir::ExprKind::Struct(ref path, [], _)
            if matches!(check.qpath_res(path, range.hir_id), Res::Def(_, id)
                if Some(id) == tcx.lang_items().range_full_struct()))
            || adjusted_deref(check, base)
        {
            return None;
        }
        query = base;
    }
    let ty::Ref(_, text, hir::Mutability::Not) = check.expr_ty(query).kind() else {
        return None;
    };
    if !text.is_str() && !matches!(text.kind(), ty::Adt(def, _)
        if tcx.is_lang_item(def.did(), crate::LangItem::String))
    {
        return None;
    }
    let position = loan_param_position(check, query, body)?;
    Some(LoanProjectionKind::EnumVariantKeyed(variant, None, position, field))
}

fn adjusted_deref<'tcx>(check: &TypeckResults<'tcx>, expr: &hir::Expr<'tcx>) -> bool {
    check.expr_adjustments(expr).iter().any(|adjust| {
        matches!(adjust.kind, ty::adjustment::Adjust::Deref(ty::adjustment::DerefAdjustKind::Overloaded(_)))
    })
}

// The index/key of a chained projection must be exactly one function
// parameter, possibly behind the builtin dereference of a plain reference
// (the by-reference self shape). Only then can the caller repeat the value
// through the matching argument. An overloaded Deref would run user code
// the caller side never repeats, so it is rejected.
fn loan_param_position<'tcx>(
    check: &TypeckResults<'tcx>,
    expr: &hir::Expr<'tcx>,
    fn_body: &hir::Body<'tcx>,
) -> Option<usize> {
    let mut cursor = expr;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = cursor.kind {
        cursor = inner;
    }
    if let hir::ExprKind::Unary(hir::UnOp::Deref, inner) = cursor.kind {
        if !matches!(check.expr_ty(inner).kind(), ty::Ref(..)) {
            return None;
        }
        cursor = inner;
    }
    let hir::ExprKind::Path(ref path) = cursor.kind else {
        return None;
    };
    let Res::Local(local) = check.qpath_res(path, cursor.hir_id) else {
        return None;
    };
    fn_body.params.iter().position(|param| {
        matches!(param.pat.kind, PatKind::Binding(_, binding, _, None) if binding == local)
    })
}

// The inherent `BTreeMap::get_mut` lookup.
fn inherent_tree_lookup(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && matches!(tcx.crate_name(id.krate).as_str(), "core" | "alloc")
        && tcx.trait_of_assoc(id).is_none()
        && tcx.opt_item_name(id).is_some_and(|name| name.as_str() == "get_mut")
        && tcx.impl_of_assoc(id).is_some_and(|imp| {
            let self_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
            matches!(self_ty.kind(), ty::Adt(def, _) if tcx.is_diagnostic_item(rustc_span::sym::BTreeMap, def.did()))
        })
}

// A single-field tree-map wrapper method is a key lookup when its whole body
// forwards to the inner map's own get_mut with the key parameter unchanged.
// This is verified structurally from the forwarding body's HIR, never from
// the wrapper's name or crate.
fn forwarding_tree_lookup<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    method: DefId,
) -> bool {
    if !method.is_local() || tcx.trait_of_assoc(method).is_some() {
        return false;
    }
    let Some(imp) = tcx.impl_of_assoc(method) else { return false };
    let self_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
    let ty::Adt(def, _) = self_ty.kind() else { return false };
    if !def.is_struct() || def.all_fields().count() != 1 {
        return false;
    }
    let field = def.all_fields().next().unwrap();
    let field_ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
    if types.tree_map_parts(field_ty).is_none() {
        return false;
    }
    let local = method.expect_local();
    let body = tcx.hir_body_owned_by(local);
    let [_, key_param] = body.params else { return false };
    let PatKind::Binding(_, key_local, _, None) = key_param.pat.kind else {
        return false;
    };
    let mut value = body.value;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = value.kind {
        value = inner;
    }
    if let hir::ExprKind::Block(block, _) = value.kind {
        if !block.stmts.is_empty() {
            return false;
        }
        let Some(tail) = block.expr else { return false };
        value = tail;
        while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = value.kind {
            value = inner;
        }
    }
    let hir::ExprKind::MethodCall(_, receiver, [argument], _) = value.kind else {
        return false;
    };
    let body_check = tcx.typeck_body(body.id());
    let Some(inner_method) = body_check.type_dependent_def_id(value.hir_id) else {
        return false;
    };
    if !inherent_tree_lookup(tcx, inner_method) {
        return false;
    }
    // The receiver must be the single tree-map field of self.
    let mut recv = receiver;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = recv.kind {
        recv = inner;
    }
    let hir::ExprKind::Field(base, name) = recv.kind else {
        return false;
    };
    if name.name != field.name {
        return false;
    }
    let hir::ExprKind::Path(ref self_path) = base.kind else {
        return false;
    };
    let PatKind::Binding(_, self_local, _, None) = body.params[0].pat.kind else {
        return false;
    };
    if !matches!(body_check.qpath_res(self_path, base.hir_id), Res::Local(found) if found == self_local) {
        return false;
    }
    // The receiver field access itself must not adjust through a custom
    // Deref before reaching the inner map.
    if adjusted_deref(body_check, receiver) || adjusted_deref(body_check, base)
        || adjusted_deref(body_check, argument)
    {
        return false;
    }
    // The argument must pass the key parameter unchanged.
    let mut arg = argument;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = arg.kind {
        arg = inner;
    }
    let hir::ExprKind::Path(ref arg_path) = arg.kind else {
        return false;
    };
    matches!(body_check.qpath_res(arg_path, arg.hir_id), Res::Local(found) if found == key_local)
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
        // Interior mutation can make an implementation need writeback even
        // though the Rust receiver is only shared. Blood cannot pass that
        // mutable place through a read-borrow trait ABI; such a witness must
        // be absent rather than type-invalid or silently weakened. A mutable
        // trait ABI remains usable by a non-mutating implementation.
        let mutable_compatible = self.effects.mutable.is_empty()
            || operation_input_parts(&operation.declaration).is_some_and(|inputs| {
                self.effects.mutable.iter().all(|&index| {
                    inputs.get(index).is_some_and(|(mode, _)| *mode == "mut ")
                })
            });
        let display_adapter = self.display_fmt && operation.result == "str";
        let arity_matches = if display_adapter {
            self.params.len() == operation.arg_count + 1
        } else {
            self.params.len() == operation.arg_count
        };
        self.todo.is_none()
            && !self.erased_borrows
            && self.output_constructor.is_none()
            && !self.state_input && !self.state_output
            && self.cell_setter.is_none()
            && self.any_type_id.is_none()
            && self.static_object.is_none()
            && self.shared_operation.is_none()
            && self.effects.needs.is_empty()
            && arity_matches
            && error_matches
            && mutable_compatible
    }

    // Unresolved associated types are named after the parameter and
    // associated item. Two distinct Rust projections must never use one
    // Blood type parameter just because their rendered names coincide.
    fn check_projection_names(
        tcx: TyCtxt<'tcx>,
        id: DefId,
        sig: ty::FnSig<'tcx>,
    ) -> Result<(), String> {
        let mut sources = HashMap::new();
        let mut check = |ty: Ty<'tcx>| -> Result<(), String> {
            for inner in ty.walk().filter_map(|arg| arg.as_type()) {
                if let ty::Alias(_, alias) = *inner.kind()
                    && let ty::AliasTyKind::Projection { def_id } = alias.kind
                    && !tcx.is_impl_trait_in_trait(def_id)
                    && let ty::Param(param) = alias.args.type_at(0).kind()
                {
                    let owner = projection_owner_name(param.name, param.index);
                    let name = projection_name(tcx, owner, def_id);
                    // rustc may wrap one associated type in different
                    // alias forms before and after normalization.
                    let source = (def_id, alias.args);
                    if let Some(previous) = sources.insert(name, source)
                        && previous != source
                    {
                        return Err("homonymous distinct projections".into());
                    }
                }
            }
            Ok(())
        };
        for ty in sig.inputs_and_output {
            check(ty)?;
        }
        for clause in tcx.param_env(id).caller_bounds() {
            if let Some(bound) = clause.as_trait_clause() {
                for ty in bound.skip_binder().trait_ref.args.types() {
                    check(ty)?;
                }
            } else if let Some(bound) = clause.as_projection_clause() {
                let bound = bound.skip_binder();
                check(bound.projection_term.self_ty())?;
                if let Some(term) = bound.term.as_type() {
                    check(term)?;
                }
            }
        }
        Ok(())
    }

    // Standalone external translations (seeded by exact witness needs) have
    // no local HIR, so none of the shape probes apply. The ABI is the plain
    // one: inputs render by type, non-Copy inputs move, outputs keep Result
    // as a value because the machine renderer cannot rewrite the fail
    // channel. Anything outside that envelope is refused conservatively.
    fn external_signature(
        &mut self,
        types: &Types<'tcx>,
        key: Key<'tcx>,
        sig: ty::FnSig<'tcx>,
        errors: &mut BTreeMap<String, String>,
    ) -> Result<(), String> {
        let tcx = types.tcx;
        let id = key.id;
        if sig.c_variadic() || sig.safety().is_unsafe() {
            return Err("unsafe or variadic function".into());
        }
        let generics = tcx.generics_of(id);
        for i in 0..generics.count() {
            if key.args.is_some() {
                // An instance substitutes every parameter: the concrete
                // signature must not redeclare them.
                break;
            }
            let param = generics.param_at(i, tcx);
            match param.kind {
                ty::GenericParamDefKind::Lifetime => (),
                ty::GenericParamDefKind::Type { .. } => {
                    if param.name == kw::SelfUpper {
                        continue;
                    }
                    let name = type_param_name(param.name, param.index);
                    let copy_bound = tcx.param_env(id).caller_bounds().any(|clause| {
                        let Some(bound) = clause.as_trait_clause() else {
                            return false;
                        };
                        let tr = bound.skip_binder();
                        matches!(tr.self_ty().kind(), ty::Param(p) if p.index == param.index)
                            && Some(tr.def_id()) == tcx.lang_items().copy_trait()
                    });
                    // Share the local registration: a projection such as
                    // `V::Value` in the signature is only renderable once the
                    // trait bound on the parameter has been emitted with its
                    // symbolic associated types.
                    let traits = self.projected_traits(types, id, param, sig, &HashSet::new());
                    let mut bounds = String::new();
                    if copy_bound {
                        self.copies.insert(param.index);
                        bounds.push_str("Copy");
                    } else {
                        self.copy_relaxed = true;
                    }
                    if bounds.is_empty() && traits.is_empty() {
                        self.generics.push(name)
                    } else if bounds.is_empty() {
                        self.generics
                            .push(format!("{name}:{}", traits.replacen(" + ", " ", 1)))
                    } else {
                        self.generics.push(format!("{name}: {bounds}{traits}"))
                    }
                }
                ty::GenericParamDefKind::Const { .. } => {
                    return Err("external const parameter".into());
                }
            }
        }
        for (index, input) in sig.inputs().iter().enumerate() {
            let ty = *input;
            if ty.is_ref() {
                return Err("external reference input".into());
            }
            if ty.walk().any(|arg| arg.as_type().is_some_and(|inner| inner.is_ref())) {
                return Err("external borrowed input data".into());
            }
            let name = format!("arg{index}");
            let mapped = self.signature_type_with_current_projections(types, ty)?;
            let copy = tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, id), ty);
            if !copy || ty.has_non_region_param() {
                self.owned.insert(index);
            }
            self.params.push((name, mapped));
        }
        let output = sig.output();
        if output.is_ref() {
            return Err("external reference output".into());
        }
        if output
            .walk()
            .any(|arg| arg.as_type().is_some_and(|inner| inner.is_ref()))
        {
            return Err("external borrowed output data".into());
        }
        let mut output = output;
        if let Some((value, error)) = crate::types::result_parts(tcx, output) {
            let vb = self.signature_type_with_current_projections(types, value)?;
            let eb = self.blood_with_current_projections(types, error)?;
            self.output = format!("std.Result<{vb}, {eb}>");
            self.error_value = true;
            return Ok(());
        }
        self.output = self.signature_type_with_current_projections(types, output)?;
        let _ = errors;
        let _ = &mut output;
        Ok(())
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
        let mut sig = normalized_signature(tcx, key)?;
        if !id.is_local() {
            return self.external_signature(types, key, sig, errors);
        }
        if key.args.is_none() && tcx.generics_of(id).count() > 0 {
            Self::check_projection_names(tcx, id, sig)?;
        }
        if crate::types::contains_opaque_trait_return(tcx, sig.output()) {
            return Err("opaque trait method return".into());
        }
        if let Some(field) = reference_field::prove(tcx, key.id) {
            let element = if let Some(args) = key.args {
                let ty::Ref(_, referent, mode) = *args.type_at(0).kind() else {
                    return Err("non-reference dereference".into());
                };
                if field.mutable && mode != hir::Mutability::Mut {
                    return Err("immutable field reference".into());
                }
                types.blood(referent)?
            } else {
                self.generics.push("BaTarget".into());
                "BaTarget".into()
            };
            let owner = types.name(field.owner)?;
            self.params.push(("this".into(), format!("{owner}<[{element}]>")));
            if field.mutable {
                self.effects.mutable.insert(0);
            }
            self.output = format!("[{element}]");
            self.shared_view_input = Some(0);
            self.reference_field = Some(field.path);
            return Ok(());
        }
        self.field_slice = field_slice::prove(types, key);
        if let Some(view) = &self.field_slice {
            sig = normalized_signature(tcx, Key { args: Some(view.args), ..key })?;
        }
        let unsafe_outparams = if key.args.is_none() {
            types.unsafe_outparams.get(&id).cloned().unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        let byte_cursor_input = if sig.safety().is_unsafe() && unsafe_outparams.is_empty() {
            unsafe_bytes::writer_input(types, sig)
        } else {
            None
        };
        self.byte_cursor_input = byte_cursor_input;
        if sig.c_variadic() {
            return Err("unsafe or variadic function".into());
        }
        if sig.safety().is_unsafe()
            && unsafe_outparams.is_empty()
            && byte_cursor_input.is_none()
            && !unsafe_utf8::proven(types, id)
            && !crate::lower::shared_read_wrapper(types, id, sig)
        {
            if !crate::lower::static_handle_writer(types, id)
                && !crate::lower::atomic_store_wrapper(tcx, id)
            {
                return Err("unsafe or variadic function".into());
            }
            // Callers must uphold the synchronization contract of racy setters.
            self.effects.needs.insert("std.Unsafe".into());
        }
        let body = tcx.hir_body_owned_by(id.expect_local());
        if let [_, object] = sig.inputs()
            && crate::types::dynamic(*object).is_some()
            && let Some(operation) = virtual_input::shared_operation(types, id, body)
        {
            operation.signature(types, self, sig)?;
            self.shared_operation = Some(operation);
            return Ok(());
        }
        if let Some(fold) = group_fold::prove(types, key, sig) {
            fold.signature(self);
            self.group_fold = Some(fold);
            return Ok(());
        }
        if let Some(fold) = entry_fold::prove(types, key, sig) {
            fold.signature(self);
            self.entry_fold = Some(fold);
            return Ok(());
        }
        if key.args.is_none() {
            self.copied_callback = crate::lower::copied_callback(types, id, body);
            if self.copied_callback.is_some() {
                self.owned.insert(0);
            }
        }
        types.projections.borrow_mut().clear();
        types.projection_types.borrow_mut().clear();
        types.nested_projections.borrow_mut().clear();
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
            key.args.is_none() && crate::types::repeated_parameterized_bound(types, id);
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
        // Register the exact terms before rendering any witnesses: an
        // earlier parameter can refer to a later parameter's projection.
        let mut nested = Vec::new();
        if key.args.is_none() {
            let mut paths: Vec<_> = uses.nested.iter().copied().collect();
            // A constant needs the same parameter as its receiver type.
            // Process it first so the second sighting can reuse the witness.
            paths.sort_by_key(|(path, index)| {
                (
                    *index,
                    path.prefix.map(|item| tcx.def_path_str(item)),
                    tcx.def_path_str(path.first),
                    tcx.def_path_str(path.second),
                    path.owner.is_none(),
                )
            });
            for (path, index) in paths {
                let param = generics.param_at(index as usize, tcx);
                let Some(term) = path.resolve(tcx, id, param) else {
                    if path.owner.is_some() {
                        return Err("unsupported nested constant".into());
                    }
                    continue;
                };
                if self.nested_projections.contains_key(&term) {
                    if path.owner.is_some() {
                        return Err("ambiguous nested constant".into());
                    }
                    continue;
                }
                let name = projection_name(tcx, path.first_name(tcx, param), path.second);
                self.nested_projections.insert(term, (path.owner, name));
                nested.push((path, index));
            }
            types
                .nested_projections
                .replace(self.nested_projections.clone());
        }
        let whole = |index| whole_parameter(sig, index);
        for i in 0..generics.count() {
            let param = generics.param_at(i, tcx);
            if self.field_slice.as_ref().is_some_and(|view| view.container == i) {
                continue;
            }
            match param.kind {
                // A partial instance still declares each identity parameter
                // (and its associated types) at the original rustc index.
                ty::GenericParamDefKind::Type { .. }
                    if key.args.is_some_and(|args| {
                        !matches!(args.type_at(i).kind(), ty::Param(p) if p.index == param.index)
                    }) => (),
                ty::GenericParamDefKind::Type { .. }
                    if callable_parameter(tcx, body, sig, param.index)
                        && let Some(callable) = callable(self, types, id, param)? =>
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
        for (path, index) in nested {
            self.declare_nested_projection(tcx, generics.param_at(index as usize, tcx), path)?;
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
            // A default method may have a compiler-generated equality
            // for its opaque return. It declares no witness parameter.
            if tcx.is_impl_trait_in_trait(bound.def_id())
                || !self.traits.contains(&(owner, implementation.index))
            {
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
                // A slice element may name an associated type declared by
                // a later parameter. Retry once all witnesses are in scope.
                Some(ty::Slice(element)) if element.has_aliases() => {
                    let term = bound.term.as_type().unwrap();
                    let rendered = self.blood_with_current_projections(types, term)?;
                    if !self.generics.contains(&to) {
                        return Err("constrained slice projection".into());
                    }
                    self.generics.retain(|param| param != &to);
                    for param in &mut self.generics {
                        *param = crate::types::replace_type_token(param, &to, &rendered);
                    }
                    self.projections.retain(|name| name != &to);
                    self.projection_terms.insert(to.clone(), term);
                    self.projection_types.insert(to, rendered);
                }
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
                        && !tcx.is_impl_trait_in_trait(term_item)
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
        if key.args.is_none() {
            let mut methods: Vec<_> = uses.shared_methods.iter().copied().collect();
            methods.sort_by_key(|&(method, index)| (index, tcx.def_path_str(method)));
            for (method, index) in methods {
                self.shared_method(types, id, method, index);
            }
        }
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
        let view_loan = if let Some(view) = &self.field_slice
            && let field_slice::ViewResult::Indexed(root) = view.result
        {
            Some(LoanProjection {
                input: 0,
                payload: view.element(types, view.args).ok_or("unproven slice container")?,
                kind: LoanProjectionKind::Indexed(root),
            })
        } else if crate::types::mutable_unit(sig.output()) {
            loan_projection(tcx, types, key, sig)
                .filter(|loan| matches!(loan.kind, LoanProjectionKind::MapValue(_)))
        } else if let ty::Adt(def, args) = sig.output().kind()
            && tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && crate::types::mutable_unit(args.type_at(0))
        {
            loan_projection(tcx, types, key, sig)
        } else if let ty::Ref(_, inner, hir::Mutability::Mut) = *sig.output().kind()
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
            ) && (crate::types::nested_shared_str(ty)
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
                kind if matches!(kind, PatKind::Tuple(..) | PatKind::TupleStruct(..))
                    || (matches!(kind, PatKind::Slice(_, None, []))
                        && matches!(ty.kind(), ty::Array(element, _) if crate::lower::scalar_default(*element).is_some()))
                    || matches!(kind, PatKind::Ref(inner, ..) if matches!(inner.kind, PatKind::Tuple(..))) =>
                {
                    let mut name = if matches!(kind, PatKind::Slice(..)) {
                        format!("baArray{index}")
                    } else {
                        format!("baTuple{index}")
                    };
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
                && let Some(view) = &self.field_slice
                && view.consumed()
            {
                self.owned.insert(index);
                self.params.push((name, view.output_type(types, ty)?));
                continue;
            }
            if index == 0
                && let Some((mapped, loan)) = types.rc_loan(body)
            {
                self.params.push((name, mapped));
                if loan.exclusive {
                    self.effects.mutable.insert(index);
                }
                // Only a host entry point can acquire and return the guard.
                self.erased_borrows = true;
                self.rc_loan = Some(loan);
                continue;
            }
            if index == 0
                && sig.output().is_unit()
                && let Some((mapped, setter)) = types.cell_setter(body)
            {
                self.params.push((name, mapped));
                self.effects.mutable.insert(index);
                self.cell_setter = Some(setter);
                continue;
            }
            if index == 0
                && let ty::Ref(_, inner, hir::Mutability::Mut) = *ty.kind()
                && let Some((loan, _)) = crate::lower::state_loan(tcx, inner)
                && sig.inputs()[1..].iter().all(|arg| matches!(arg.kind(), ty::Ref(_, _, hir::Mutability::Not)))
            {
                self.params.push((name, types.signature_type(loan)?));
                self.effects.mutable.insert(0);
                self.state_input = true;
                self.state_mut = true;
                continue;
            }
            if sig.inputs().len() == 1
                && let Some((loan, state)) = crate::lower::state_loan(tcx, ty)
            {
                self.params.push((name.clone(), types.signature_type(loan)?));
                let state_name = unique_name("baState".into(), &mut HashSet::from([name]));
                self.params.push((state_name, types.signature_type(state)?));
                self.effects.mutable.insert(0);
                self.owned.insert(1);
                self.state_input = true;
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
            if byte_cursor_input == Some(index) {
                let ty::RawPtr(pointee, hir::Mutability::Mut) = *ty.kind() else {
                    return Err("byte writer pointer type".into());
                };
                if !matches!(pointee.kind(), ty::Uint(ty::UintTy::U8)) {
                    return Err("byte writer pointee".into());
                }
                self.effects.mutable.insert(index);
                self.params.push((name, "[Option<u8>]".into()));
                let mut cursor = format!("baCursor{index}");
                while self.params.iter().any(|(used, _)| *used == cursor) {
                    cursor.push('_');
                }
                self.params.push((cursor, "i64".into()));
                continue;
            }
            if unsafe_outparams.contains(&index) {
                let ty::RawPtr(pointee, hir::Mutability::Mut) = *ty.kind() else {
                    return Err("proved raw out-parameter type".into());
                };
                self.effects.mutable.insert(index);
                self.params.push((name, types.blood(pointee)?));
                continue;
            }
            if key.array_view(index) {
                let ty::Ref(_, array, hir::Mutability::Mut) = ty.kind() else {
                    return Err("array view variant invariant".into());
                };
                let ty::Array(element, _) = array.kind() else {
                    return Err("array view variant invariant".into());
                };
                if element
                    .walk()
                    .any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))
                {
                    return Err("array view of borrowed elements".into());
                }
                self.effects.mutable.insert(index);
                self.params
                    .push((name, types.blood(Ty::new_slice(tcx, *element))?));
                continue;
            }
            let mapped = match ty.peel_refs().kind() {
                // A borrowed symbolic array can be viewed as a slice on
                // entry. Owned arrays instead use the Vec embedding below so
                // storage and returned values preserve ownership; concrete
                // monomorphizations still use fixed-length arrays.
                ty::Array(element, size) if matches!(size.kind(), ty::ConstKind::Param(_)) => {
                    // An owned symbolic array arrives as its Vec embedding.
                    // The move mode is deliberately stricter than Rust Copy:
                    // it never observes a shared sequence as owned data, and
                    // the length guard restores the erased array invariant.
                    if let ty::Array(_, _) = ty.kind()
                        && let PatKind::Binding(_, _, _, None) = param.pat.kind
                        && let ty::ConstKind::Param(length) = size.kind()
                    {
                        if types.borrowed(*element) {
                            return Err("borrowed symbolic array element".into());
                        }
                        self.owned.insert(index);
                        self.array_len_guards.insert(index, type_param_name(length.name, length.index));
                        self.params.push((name, format!("Vec<{}>", types.blood(*element)?)));
                        continue;
                    }
                    let can_borrow = match ty.kind() {
                        ty::Ref(_, inner, _) => {
                            !inner.is_ref() || crate::types::nested_array_view(tcx, body, index, ty)
                        }
                        _ => false,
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
                    Err(_) if let Some((mapped, sites)) =
                        reference_field::input(types, body, param, ty) =>
                    {
                        self.reference_receivers.extend(sites);
                        self.erased_borrows = true;
                        mapped
                    }
                    ref mapped if key.args.is_none() && !self.copy_relaxed
                        && (mapped.is_err() || types.is_partial_view(ty.peel_refs()))
                        && let Some((signature, sites, transform)) =
                            virtual_input::callback(types, body, index, ty, mapped.is_ok()) =>
                    {
                        self.erased_borrows = true;
                        if let Some(transform) = transform {
                            self.getter_transforms.extend(sites.iter().map(|&site| (site, transform.clone())));
                        }
                        self.virtual_calls.extend(sites.into_iter().map(|site| (site, index)));
                        self.params.push((name, signature));
                        continue;
                    }
                    ref mapped if key.args.is_none() && !self.copy_relaxed && index == 0
                        && (mapped.is_err() || types.is_partial_view(ty.peel_refs()))
                        && let Some((signature, target, receiver)) =
                            virtual_input::forwarded_getter(types, body, ty) =>
                    {
                        self.erased_borrows = true;
                        self.forwarded_getter = Some((target, receiver));
                        self.params.push((name, signature));
                        continue;
                    }
                    Ok(mapped) => mapped,
                    Err(_) if !self.copy_relaxed && unused_borrow(body, param.pat, ty) => {
                        self.erased_borrows = true;
                        self.params.push((name, "()".into()));
                        continue;
                    }
                    // A specialization of the other input still forwards
                    // the same object. Recheck the Display protocol and
                    // every use in the instantiated body during lowering.
                    Err(_) if index == 1 && key.array_views == 0
                        && let Some(mode) = virtual_input::format_object(types, id, body, sig)
                        && (key.is_original() || matches!(mode, FormatObject::Forward(_))) =>
                    {
                        self.format_object = Some(mode);
                        if mode == FormatObject::Render {
                            // Rust Copy data may contain borrowed text represented
                            // by an owned Blood string inside the formatted value.
                            self.owned.insert(0);
                        }
                        self.params.push((name, "() -> str".into()));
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
        if self.state_mut {
            let (_, state) = crate::lower::state_loan(tcx, sig.inputs()[0].peel_refs())
                .ok_or("missing state type")?;
            let mut names = self.params.iter().map(|(name,_)| name.clone()).collect();
            let state_name = unique_name("baState".into(), &mut names);
            self.effects.mutable.insert(self.params.len());
            self.params.push((state_name, types.signature_type(state)?));
        }
        if track_caller(tcx, id) && forwards_location(tcx, id) {
            let trait_impl = tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: true }));
            if tcx.trait_of_assoc(id).is_some() || trait_impl {
                return Err("track_caller trait operation".into());
            }
            let mut used: HashSet<_> = self.params.iter().map(|(name, _)| name.clone()).collect();
            for param in body.params {
                if let PatKind::Binding(_, _, name, None) = param.pat.kind {
                    used.insert(ident(name));
                }
            }
            let name = unique_name("baCallerLocation".into(), &mut used);
            types.panic_location_used.set(true);
            self.caller_context = Some(self.params.len());
            self.params.push((name, "BaLocation".into()));
        }
        let mut output = sig.output();
        if let ty::Adt(def, args) = output.kind()
            && tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && crate::types::shared_slice(args.type_at(0))
            && let Some(input) = chunk_view_input(tcx, body)
        {
            self.shared_view_input = Some(input);
            self.output = types.signature_type(output)?;
            return Ok(());
        }
        // Constructing a shared reference field copies its snapshot.
        // Forwarding a whole owned parameter just transfers that snapshot.
        if self.copy_relaxed
            && let ty::Adt(def, args) = output.kind()
            && def.did().is_local()
            && def.all_fields().any(|field| {
                let field_ty = field.ty(tcx, args).skip_normalization();
                matches!(field_ty.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                    if matches!(inner.kind(), ty::Param(p) if !self.copies.contains(&p.index)))
            })
        {
            let forwarded = direct_tail(body.value).is_some_and(|tail| {
                let hir::ExprKind::Path(hir::QPath::Resolved(_, path)) = tail.kind else {
                    return false;
                };
                body.params.iter().enumerate().any(|(index, param)| {
                    self.owned.contains(&index)
                        && sig.inputs()[index] == output
                        && matches!(param.pat.kind,
                            PatKind::Binding(hir::BindingMode::NONE, binding, _, None)
                            if path.res == hir::def::Res::Local(binding))
                })
            });
            if !forwarded {
                return Err("owned snapshot of borrowed parameter".into());
            }
        }
        if let Some(view) = &self.field_slice && view_loan.is_none() {
            self.shared_view_input = Some(0);
            self.error_value = view.fallible();
            self.output = view.output_type(types, output)?;
            return Ok(());
        }
        // Only local returns can establish the range provenance. Inputs,
        // fields and foreign calls still have no general dyn Iterator ABI.
        if let Some(item) = types.boxed_integer_iterator(output) {
            let item = types.blood(item)?;
            self.output = format!("({item}, {item}, bool)");
            return Ok(());
        }
        if types.static_handle(output).is_some() {
            self.output = types.blood(output)?;
            return Ok(());
        }
        if key.args.is_none()
            && let Some((result, value)) = static_object(types, body, output)
        {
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
        if self.error.is_some()
            && let Some((loan, state)) = crate::lower::state_loan(tcx, output)
            && let Some(&input) = sig.inputs().first()
            && tcx.erase_and_anonymize_regions(input) == tcx.erase_and_anonymize_regions(loan)
            && self.effects.mutable.contains(&0)
        {
            self.state_output = true;
            self.output = types.signature_type(state)?;
            return Ok(());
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
                || (crate::types::shared_slice(output)
                    && crate::lower::returns_regrouped_slice(tcx, key))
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
            arg.as_type().is_some_and(|t| {
                crate::types::loan_wrapper_inner(tcx, t).is_some()
                    || (types.is_partial_view(t)
                        && t.ty_adt_def()
                            .is_some_and(|def| types.exclusive_view_field(def.did()).is_some()))
            })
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
            kind: LoanProjectionKind::Indexed(_) | LoanProjectionKind::MapValue(_),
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

    fn implied_trait(tcx: TyCtxt<'tcx>, id: DefId, owner: DefId, param_ty: Ty<'tcx>) -> bool {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        if tcx.generics_of(owner).count() != 1 {
            return false;
        }
        let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
        let obligation = Obligation::new(
            tcx,
            ObligationCause::dummy(),
            tcx.param_env(id),
            ty::TraitRef::new(tcx, owner, [param_ty]),
        );
        infcx.predicate_must_hold_modulo_regions(&obligation)
    }

    // For <T::Element as Storage>::Word, tie both synthetic parameters
    // to their Rust witnesses. Only constant dispatch needs a third trait.
    fn declare_nested_projection(
        &mut self,
        tcx: TyCtxt<'tcx>,
        param: &ty::GenericParamDef,
        path: NestedProjection,
    ) -> Result<(), String> {
        let NestedProjection {
            first,
            second,
            owner,
            ..
        } = path;
        let middle = tcx.parent(second);
        let root = tcx.parent(first);
        let first_name = path.first_name(tcx, param);
        let name = projection_name(tcx, &first_name, second);
        let unsupported = || format!("unsupported nested projection {name}");
        let declared_parent = if let Some(parent) = path.parent_path() {
            self.nested_projections
                .iter()
                .any(|(&term, (_, declared))| {
                    declared == &first_name
                        && NestedProjection::from_type(term) == Some((parent, param.index))
                })
        } else {
            self.projections.contains(&first_name)
                && self
                    .projection_sources
                    .get(&first_name)
                    .is_some_and(|&(_, index, item)| index == param.index && item == first)
        };
        if owner.is_some_and(|tr| {
            ![root, middle, tr].iter().all(|&id| id.is_local())
                || tcx.generics_of(tr).count() != 1
                || !associated_types(tcx, tr).is_empty()
                || !projection_copy(tcx, second)
        }) || tcx.generics_of(middle).count() != 1
            || associated_types(tcx, middle) != [second]
            || !declared_parent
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
        ensure_generic_bound(
            &mut self.generics,
            &first_name,
            &format!("{}<{name}>", trait_name(tcx, middle)),
        );
        self.nested_traits.insert(middle);
        self.generics.push(name.clone());
        if projection_copy(tcx, second) {
            ensure_generic_bound(&mut self.generics, &name, "Copy");
            self.projection_copies.insert(name.clone());
        }
        if let Some(tr) = owner {
            ensure_generic_bound(&mut self.generics, &name, &trait_name(tcx, tr));
            self.nested_traits.insert(tr);
        }
        Ok(())
    }

    // Blood cannot dispatch a trait method with its own type parameter.
    // For P: Pick<S::Item> and pick<S>(&self, &Buffer<S>) -> Self::Out,
    // carry the complete argument and result types on a separate trait.
    // The same witness can be forwarded through another generic function.
    fn shared_method(
        &mut self,
        types: &Types<'tcx>,
        id: DefId,
        method: DefId,
        index: u32,
    ) -> Option<()> {
        let tcx = types.tcx;
        let owner = tcx.trait_of_assoc(method)?;
        if !self.traits.contains(&(owner, index)) || tcx.defaultness(method).has_value() {
            return None;
        }
        let mut bounds = tcx.param_env(id).caller_bounds().filter_map(|clause| {
            let bound = clause.as_trait_clause()?.skip_binder();
            (bound.def_id() == owner
                && matches!(bound.self_ty().kind(), ty::Param(p) if p.index == index))
                .then_some(bound.trait_ref.args)
        });
        let bound = bounds.next()?;
        let ty::Alias(_, projection) = bound.type_at(1).kind() else {
            return None;
        };
        if bounds.next().is_some() {
            return None;
        }
        self.projected_trait_argument(types, owner, bound.type_at(1))?;
        let site = tcx.mk_args(&[bound[0], bound[1], projection.args[0]]);
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method).instantiate(tcx, site).skip_normalization(),
        );
        let [receiver, input] = sig.inputs() else {
            return None;
        };
        let ty::Ref(_, data, hir::Mutability::Not) = *input.kind() else {
            return None;
        };
        if sig.safety().is_unsafe()
            || !matches!(receiver.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                if *inner == bound.type_at(0))
            || !matches!(data.kind(), ty::Adt(def, args)
                if def.is_struct() && def.did().is_local() && *args == projection.args)
            || !matches!(sig.output().kind(), ty::Alias(_, result)
                if matches!(result.kind, ty::AliasTyKind::Projection { def_id }
                    if tcx.parent(def_id) == owner) && result.args == bound)
        {
            return None;
        }
        let data = types.blood(data).ok()?;
        let output = types.blood(sig.output()).ok()?;
        let param = tcx.generics_of(id).param_at(index as usize, tcx);
        let target = type_param_name(param.name, index);
        let declaration = self.generics.iter_mut().find(|generic| {
            generic.split_once(':').is_some_and(|(name, _)| name == target)
        })?;
        let name = format!("BaMethod_{}", tcx.def_path_str(method).replace("::", "_"));
        declaration.push_str(&format!(" + {name}<{data}, {output}>"));
        types.witness_declarations.borrow_mut().insert(
            name.clone(),
            format!("pub trait {name}<A, R> {{\n    fn invoke(arg0: Self, arg1: A) -> R\n}}"),
        );
        self.shared_methods.insert((method, site), name);
        Some(())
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

    fn signature_type_with_current_projections(&self, types: &Types<'tcx>, ty: ty::Ty<'tcx>) -> Code {
        let projections = types.projections.replace(self.projections.clone());
        let projection_types = types
            .projection_types
            .replace(self.projection_types.clone());
        let substitutions = types
            .projection_substitutions
            .replace(self.projection_substitutions.clone());
        let result = types.signature_type(ty);
        types.projections.replace(projections);
        types.projection_types.replace(projection_types);
        types.projection_substitutions.replace(substitutions);
        result
    }

    // A local bound like R: Transform<I::Item> can reuse the earlier
    // witness for I. Match the rustc parameter and associated item, since
    // unrelated traits can both declare a type with the same name.
    fn projected_trait_argument(
        &self,
        types: &Types<'tcx>,
        owner: DefId,
        argument: Ty<'tcx>,
    ) -> Option<String> {
        let tcx = types.tcx;
        let ty::Alias(_, alias) = argument.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else {
            return None;
        };
        let ty::Param(source) = alias.args.type_at(0).kind() else {
            return None;
        };
        if !owner.is_local()
            || tcx.is_impl_trait_in_trait(def_id)
            || !types.encodes_trait_type_parameters(owner)
            || alias.args.len() != 1
        {
            return None;
        }
        let name = projection_name(tcx, projection_owner_name(source.name, source.index), def_id);
        let &(_, index, item) = self.projection_sources.get(&name)?;
        if index != source.index || item != def_id {
            return None;
        }
        self.blood_with_current_projections(types, argument).ok()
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
                || tcx.is_impl_trait_in_trait(bound.def_id())
                || !crate::types::trait_includes(tcx, owner, tcx.parent(bound.def_id()))
            {
                continue;
            }
            let Some(term) = bound.term.as_type() else {
                continue;
            };
            // Caller predicates can contain non-rigid projections, while
            // typeck uses the normalized rigid term in the body.
            if !self.nested_projections.is_empty()
                && term.has_aliases()
                && let Ok(normal) = tcx.try_normalize_erasing_regions(
                    ty::TypingEnv::post_analysis(tcx, id),
                    ty::Unnormalized::new_wip(term),
                )
                && normal
                    .walk()
                    .filter_map(|arg| arg.as_type())
                    .any(|ty| self.nested_projections.contains_key(&ty))
                && let Ok(rendered) = self.blood_with_current_projections(types, normal)
            {
                concrete_terms.insert(bound.def_id(), normal);
                concrete.insert(bound.def_id(), rendered);
                concrete_ground.insert(bound.def_id(), false);
                continue;
            }
            let symbolic = if let ty::Alias(_, alias) = term.peel_refs().kind()
                && let ty::AliasTyKind::Projection { def_id: item } = alias.kind
                && !tcx.is_impl_trait_in_trait(item)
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
                .is_some_and(|iterator| {
                    Self::implied_trait(
                        tcx,
                        id,
                        iterator,
                        Ty::new_param(tcx, param.index, param.name),
                    )
                });
        let implementor_name = type_param_name(param.name, param.index);
        let explicit_trait = tcx.param_env(id).caller_bounds().find_map(|clause| {
            let bound = clause.as_trait_clause()?.skip_binder();
            (bound.def_id() == owner
                && matches!(bound.self_ty().kind(), ty::Param(p) if p.index == param.index))
            .then_some(bound.trait_ref)
        });
        let mut arguments = Vec::new();
        for formal in &tcx.generics_of(owner).own_params {
            if !types.encodes_trait_type_parameters(owner)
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
                } else if let Some(projected) = self.projected_trait_argument(types, owner, actual) {
                    projected
                } else if matches!(actual.kind(), ty::Alias(..)) {
                    self.blood_with_current_projections(types, actual)
                        .unwrap_or_else(|_| ident(formal.name))
                } else if let ty::Ref(_, item, hir::Mutability::Not) = *actual.kind()
                    && let Some(bound) = explicit_trait
                    && shared_item_argument(tcx, id, owner, bound.self_ty(), item).is_some()
                {
                    self.blood_with_current_projections(types, item)
                        .unwrap_or_else(|_| ident(formal.name))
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
                    || types.uses_iterator_item_field(ty, owner, param.index)
            });
            let needed = needed_traits.contains(&(owner, param.index));
            // A local bound such as M: Map<I::Item> can reuse the item
            // argument of an already declared iterator witness. Check its
            // source as well as its spelling: other traits can also have Item.
            let iterator_item = |ty: ty::Ty<'tcx>| {
                let ty = match *ty.kind() {
                    ty::Ref(region, inner, hir::Mutability::Not)
                        if matches!(region.kind(), ty::ReBound(..))
                            && shared_item_argument(tcx, id, owner, tr.self_ty(), inner).is_some() =>
                    {
                        inner
                    }
                    _ => ty,
                };
                let ty::Alias(_, alias) = ty.kind() else {
                    return false;
                };
                let ty::AliasTyKind::Projection { def_id } = alias.kind else {
                    return false;
                };
                let ty::Param(iter) = alias.args.type_at(0).kind() else {
                    return false;
                };
                owner.is_local()
                    && tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
                    && self.traits.contains(&(tcx.parent(def_id), iter.index))
                    && types.encodes_trait_type_parameters(owner)
                    && self.blood_with_current_projections(types, ty).is_ok()
            };

            if !(used || needed)
                || !is_param(tr.self_ty())
                || tr
                    .trait_ref
                    .args
                    .iter()
                    .skip(1)
                    .any(|arg| match arg.as_type() {
                        Some(ty) => {
                            ty.has_non_region_param()
                                && !matches!(ty.kind(), ty::Param(_))
                                && !iterator_item(ty)
                                && self.projected_trait_argument(types, owner, ty).is_none()
                        }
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
                    && Self::implied_trait(
                        tcx,
                        id,
                        owner,
                        Ty::new_param(tcx, param.index, param.name),
                    )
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
        tcx: TyCtxt<'tcx>,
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
        let mut generics = if let Some(witness) = clone_witness {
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
        generics = generics_with_lifted_bounds(tcx, &generics, &self.operations, &self.lifted_bound_seeds);
        if self.operations.is_empty() {
            for operation in &self.loan_operations {
                operation.relax_receiver(&mut generics);
            }
        }
        if !self.state_methods.is_empty() {
            let bounds = self.state_methods.keys().cloned().collect::<Vec<_>>().join(" + ");
            generics.push(format!("BaDispatch: {bounds}"));
        }
        if !self.loan_operations.is_empty() {
            let bounds = self.loan_operations.iter().map(crate::lower::LoanOperation::dispatch_bound).collect::<Vec<_>>().join(" + ");
            generics.push(format!("BaProvider: {bounds}"));
        }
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
            kind: LoanProjectionKind::Indexed(_) | LoanProjectionKind::MapValue(_),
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
                    head2.push_str(&format!("<{}>", generics_with_lifted_bounds(tcx, &self.generics, &self.operations, &self.lifted_bound_seeds).join(", ")));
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
    // External instance keys whose standalone rendering failed. The decision
    // is stable for the whole translation: requesting one again must not
    // re-seed it, or callers with a valid pre-existing fallback would be
    // captured by a key that can never succeed.
    pub failed_instances: std::cell::RefCell<HashSet<Key<'tcx>>>,
    // Concrete substitutions at call sites that instantiate a generic body
    // whose synthetic trait carries lifted method parameters: (trait,
    // implementor blood name) -> (implementor type, concrete vectors). The
    // only source of witness rows for lifted operations, because rustc
    // proves each instantiation by monomorphizing it.
    pub lifted_instantiations: std::cell::RefCell<
        HashMap<(DefId, String), (Ty<'tcx>, BTreeSet<Vec<String>>, bool)>,
    >,
    // Witness bound completions recorded at the call sites themselves, in
    // caller terms: (implementor owner name, trait, positional lifted
    // arguments). The call substitution is the only place where the rustc
    // identity of what flows into each lifted slot is known; inferring it
    // from names anywhere downstream cannot survive renaming or reordering.
    pub lifted_bound_seeds: std::cell::RefCell<
        HashMap<Key<'tcx>, Vec<(String, DefId, Vec<String>)>>,
    >,
}

const REPEATED_BOUND: &str = "two instances of one parameterized trait";

fn private_float_candidate(tcx: TyCtxt<'_>, owner: DefId) -> bool {
    owner.as_local().is_some_and(|local| {
        !tcx.effective_visibilities(()).is_exported(local)
            && tcx.generics_of(owner).count() == 1
            && !associated_types(tcx, owner).is_empty()
    })
}

pub(crate) fn strip_trivial_hir<'e, 'tcx>(mut expr: &'e Expr<'tcx>) -> &'e Expr<'tcx> {
    loop {
        match expr.kind {
            ExprKind::DropTemps(inner) | ExprKind::Use(inner, _) => expr = inner,
            ExprKind::Block(block, _) if block.stmts.is_empty() && block.expr.is_some() => {
                expr = block.expr.unwrap();
            }
            _ => return expr,
        }
    }
}

fn binding_of_pattern(pattern: &hir::Pat<'_>) -> Option<hir::HirId> {
    match pattern.kind {
        PatKind::Binding(_, id, _, None) => Some(id),
        _ => None,
    }
}

pub(crate) fn local_path_binding(check: &TypeckResults<'_>, expr: &Expr<'_>) -> Option<hir::HirId> {
    let expr = strip_trivial_hir(expr);
    let ExprKind::Path(ref path) = expr.kind else {
        return None;
    };
    match check.qpath_res(path, expr.hir_id) {
        Res::Local(id) => Some(id),
        _ => None,
    }
}

fn same_width_primitive_ints<'tcx>(tcx: TyCtxt<'tcx>, left: Ty<'tcx>, right: Ty<'tcx>) -> bool {
    if !matches!(
        (left.kind(), right.kind()),
        (ty::Int(_), ty::Int(_)) | (ty::Uint(_), ty::Uint(_))
    ) {
        return false;
    }
    let env = ty::TypingEnv::fully_monomorphized();
    let left = tcx.layout_of(env.as_query_input(left));
    let right = tcx.layout_of(env.as_query_input(right));
    left.is_ok_and(|left| right.is_ok_and(|right| left.size == right.size))
}

// Prove that one concrete implementation method is exactly a forwarding call
// to another implementation of the same trait. This is not a textual shape
// match for a particular crate: rustc resolves the callee and parameter
// bindings, and the integer cast must be width-preserving for the target.
fn forwarding_impl_method<'tcx>(
    tcx: TyCtxt<'tcx>,
    trait_method: DefId,
    canonical_impl_method: DefId,
    duplicate_impl_method: DefId,
    source_ty: Ty<'tcx>,
    target_ty: Ty<'tcx>,
) -> bool {
    let Some(local) = duplicate_impl_method.as_local() else {
        return false;
    };
    if !tcx.is_mir_available(duplicate_impl_method) {
        return false;
    }
    let body = tcx.hir_body_owned_by(local);
    let check = tcx.typeck(local);
    if body.params.is_empty() {
        return false;
    }
    let Some(self_binding) = binding_of_pattern(body.params[0].pat) else {
        return false;
    };
    let value = strip_trivial_hir(body.value);
    let ExprKind::MethodCall(_, receiver, args, _) = value.kind else {
        return false;
    };
    let called = check.type_dependent_def_id(value.hir_id);
    if called == Some(trait_method) {
        // The receiver may have been auto-borrowed to dispatch on &T.
        if check.node_args(value.hir_id).type_at(0) != target_ty {
            return false;
        }
    } else if called != Some(canonical_impl_method) {
        return false;
    }
    let receiver = strip_trivial_hir(receiver);
    let ExprKind::Cast(cast_input, _) = receiver.kind else {
        return false;
    };
    if check.expr_ty(receiver) != target_ty
        || check.expr_ty(cast_input) != source_ty
        || local_path_binding(check, cast_input) != Some(self_binding)
    {
        return false;
    }
    if args.len() + 1 != body.params.len() {
        return false;
    }
    args.iter().enumerate().all(|(index, arg)| {
        check.expr_adjustments(arg).iter().all(|adjustment| matches!(
            adjustment.kind,
            ty::adjustment::Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin)
                | ty::adjustment::Adjust::Borrow(_)
        )) && binding_of_pattern(body.params[index + 1].pat)
            .is_some_and(|binding| local_path_binding(check, arg) == Some(binding))
    })
}

fn forwarding_equivalent_impls<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    canonical_imp: DefId,
    canonical_ty: Ty<'tcx>,
    duplicate_imp: DefId,
    duplicate_ty: Ty<'tcx>,
) -> bool {
    if tcx.generics_of(owner).count() != 1
        || tcx.associated_items(owner).in_definition_order().next().is_none()
        || !same_width_primitive_ints(tcx, canonical_ty, duplicate_ty)
    {
        return false;
    }
    for item in tcx.associated_items(owner).in_definition_order() {
        match item.kind {
            ty::AssocKind::Type { .. } => {
                let Some(canonical) = implemented_type(tcx, canonical_ty, item.def_id) else {
                    return false;
                };
                let Some(duplicate) = implemented_type(tcx, duplicate_ty, item.def_id) else {
                    return false;
                };
                if canonical != duplicate {
                    return false;
                }
            }
            ty::AssocKind::Const { .. } => {
                let Some(&canonical_const) = tcx
                    .impl_item_implementor_ids(canonical_imp)
                    .get(&item.def_id)
                else {
                    return false;
                };
                let Some(&duplicate_const) = tcx
                    .impl_item_implementor_ids(duplicate_imp)
                    .get(&item.def_id)
                else {
                    return false;
                };
                let canonical_args = ty::GenericArgs::identity_for_item(tcx, canonical_const);
                let duplicate_args = ty::GenericArgs::identity_for_item(tcx, duplicate_const);
                let Ok(canonical_value) = constant_value(tcx, canonical_const, canonical_args)
                else {
                    return false;
                };
                let Ok(duplicate_value) = constant_value(tcx, duplicate_const, duplicate_args)
                else {
                    return false;
                };
                if canonical_value != duplicate_value {
                    return false;
                }
            }
            ty::AssocKind::Fn { .. } => {
                // Method-level type or const arguments could be inferred
                // differently after changing the receiver type. Lifetimes erase.
                if tcx.generics_of(item.def_id).own_params.iter().any(|param| {
                    matches!(
                        param.kind,
                        ty::GenericParamDefKind::Type { .. }
                            | ty::GenericParamDefKind::Const { .. }
                    )
                }) {
                    return false;
                }
                let Some(&canonical_impl_method) = tcx
                    .impl_item_implementor_ids(canonical_imp)
                    .get(&item.def_id)
                else {
                    return false;
                };
                let Some(&duplicate_impl_method) = tcx
                    .impl_item_implementor_ids(duplicate_imp)
                    .get(&item.def_id)
                else {
                    return false;
                };
                if !forwarding_impl_method(
                    tcx,
                    item.def_id,
                    canonical_impl_method,
                    duplicate_impl_method,
                    duplicate_ty,
                    canonical_ty,
                ) {
                    return false;
                }
            }
        }
    }
    true
}

impl<'tcx> Program<'tcx> {
    // Specialization and emission must agree on the concrete witnesses.
    // In particular, usize/u64 and isize/i64 can collide after erasure.
    pub(crate) fn witness_impls(&self, tr: DefId) -> Vec<(DefId, Ty<'tcx>, String)> {
        let tcx = self.types.tcx;
        let mut rows = Vec::new();
        // A trait whose operations lift method-level type parameters onto the
        // synthetic witness is exercised through generic bodies, so the
        // propagation-driven registration never sees a concrete implementor.
        // The impl rows are still keyed by exact concrete type equality, and
        // validation proves each use through the same builder the emission
        // uses, so considering every positive local impl cannot select an
        // implementation rustc would not.
        let lifted = self.exercised_operations(tr).values().any(|operation| {
            operation
                .method_types
                .iter()
                .any(|(_, ty)| matches!(ty.kind(), ty::Param(_)))
        });
        let registered: Vec<DefId> = if lifted {
            tcx.all_impls(tr)
                .filter(|&imp| imp.is_local() && tcx.impl_polarity(imp) == ty::ImplPolarity::Positive)
                .collect()
        } else {
            self.types
                .trait_implementations
                .get(&tr)
                .into_iter()
                .flatten()
                .copied()
                .collect()
        };
        for &imp in &registered
        {
            let ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
            if ty.has_non_region_param() || wide_int(ty) || crate::types::uninhabited_ty(tcx, ty, 0)
            {
                continue;
            }
            if let Ok(name) = self.types.blood(ty) {
                rows.push((imp, ty, name));
            }
        }
        // Equal Blood representations are normally ambiguous. Keep one member
        // of a collision group only when associated types and constants are
        // equal and every duplicate method is a rustc-resolved width-preserving
        // forwarder to that canonical impl. Otherwise either implementation
        // could change behavior depending on a Rust type distinction that
        // Blood no longer carries.
        let mut groups = HashMap::<_, Vec<_>>::new();
        for &(imp, ty, ref name) in &rows {
            groups.entry(name.as_str()).or_default().push((imp, ty));
        }
        let selected: Vec<_> = rows.iter().filter(|(imp, ty, name)| {
            let group = &groups[name.as_str()];
            match group.as_slice() {
                [_] => true,
                // Prefer the fixed-width type. The other implementation
                // must forward to it, even if the Blood names coincide.
                [a, b] if !matches!(ty.kind(), ty::Int(ty::IntTy::Isize) | ty::Uint(ty::UintTy::Usize)) => {
                    let (other, other_ty) = if *imp == a.0 { *b } else { *a };
                    forwarding_equivalent_impls(tcx, tr, *imp, *ty, other, other_ty)
                }
                _ => false,
            }
        }).cloned().collect();
        selected
    }

    // Equal Blood representations alone cannot prove dispatch. In particular,
    // Rust can select different implementations for T and &T.
    pub fn concrete_local_witness(
        &self,
        tr: DefId,
        actual: Ty<'tcx>,
    ) -> Option<(DefId, Ty<'tcx>)> {
        let tcx = self.types.tcx;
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
            nested_witness: None,
            byte_buffer_args: Vec::new(),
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
                    || !tcx.defaultness(op.method).has_value()))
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
                array_views: 0,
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

    fn composite_into_iter_next_supported(
        &self,
        operation: &Operation,
        into_iterator: DefId,
        implementor_ty: Ty<'tcx>,
    ) -> bool {
        let tcx = self.types.tcx;
        let Some(into_iter_assoc) = tcx
            .associated_items(into_iterator)
            .in_definition_order()
            .find(|item| item.name().as_str() == "IntoIter")
            .map(|item| item.def_id)
        else {
            return false;
        };
        let Some(iterator_ty) = implemented_type(tcx, implementor_ty, into_iter_assoc) else {
            return false;
        };
        self.composite_iterator_next_supported(operation, iterator_ty)
    }

    fn composite_iterator_next_supported(
        &self,
        operation: &Operation,
        iterator_ty: Ty<'tcx>,
    ) -> bool {
        let tcx = self.types.tcx;
        if iterator_ty.has_non_region_param()
            || !matches!(iterator_ty.kind(), ty::Adt(def, _) if def.did().is_local())
        {
            return false;
        }
        let Some(iterator_trait) = tcx.lang_items().iterator_trait() else {
            return false;
        };
        let Some(next) = tcx
            .associated_items(iterator_trait)
            .in_definition_order()
            .find(|item| item.name().as_str() == "next")
            .map(|item| item.def_id)
        else {
            return false;
        };
        let Some(iterator_imp) = operator_impl(tcx, iterator_trait, iterator_ty) else {
            return false;
        };
        if !iterator_imp.is_local() {
            return false;
        }
        let implemented = tcx.impl_item_implementor_ids(iterator_imp);
        // The composite witness is a next-loop reduction ABI. Any override of
        // a provided Iterator method can change the virtual terminal being
        // reduced, so the witness exists only for implementations limited to
        // the required next method.
        if tcx
            .associated_items(iterator_trait)
            .in_definition_order()
            .any(|item| {
                item.is_fn() && item.def_id != next && implemented.contains_key(&item.def_id)
            })
        {
            return false;
        }
        let Some(next_impl) = implemented.get(&next).copied() else {
            return false;
        };
        let Some(item_assoc) = tcx
            .associated_items(iterator_trait)
            .in_definition_order()
            .find(|item| item.name().as_str() == "Item")
            .map(|item| item.def_id)
        else {
            return false;
        };
        let Some(item_ty) = implemented_type(tcx, iterator_ty, item_assoc) else {
            return false;
        };
        let Ok(item) = self.types.blood(item_ty) else {
            return false;
        };
        self.functions
            .get(&Key::original(next_impl))
            .is_some_and(|target| {
                target.supports_operation(operation)
                    && target.output == format!("Option<{item}>")
            })
    }

    // An Iterator witness can require Ord::cmp on its associated Item.
    // Resolve the projection before choosing the scalar comparison. A
    // user-defined Ord must still dispatch to the actual Rust impl.
    fn projected_integer_cmp(&self, op: &Operation, implementor: Ty<'tcx>) -> Option<String> {
        let tcx = self.types.tcx;
        let (assoc, _) = op.projection?;
        if !tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, assoc)
            || !tcx.is_diagnostic_item(rustc_span::sym::Ord, tcx.trait_of_assoc(op.method)?)
            || tcx.item_name(op.method).as_str() != "cmp"
        {
            return None;
        }
        let item = implemented_type(tcx, implementor, assoc)?;
        if !item.is_integral() || wide_int(item) {
            return None;
        }
        let input = self.types.blood(item).ok()?;
        let body = ordering_expression("arg0", "arg1", &op.result);
        Some(format!(
            "fn {}(arg0: {input}, arg1: {input}) -> {} {{ {body} }}",
            op.name, op.result
        ))
    }

    fn concrete_local_witness_supported(&self, owner: DefId, actual: Ty<'tcx>) -> bool {
        let tcx = self.types.tcx;
        // Lifted method parameters are witnessed only by the concrete rows
        // collected from real instances: the implementor is supported exactly
        // when the shared builder emits a row for it and reports no conflict.
        {
            let operations = self.exercised_operations(owner);
            if operations.values().any(|operation| {
                operation
                    .method_types
                    .iter()
                    .any(|(_, ty)| matches!(ty.kind(), ty::Param(_)))
            }) {
                let associated: Vec<DefId> = tcx
                    .associated_items(owner)
                    .in_definition_order()
                    .filter(|item| item.is_type())
                    .map(|item| item.def_id)
                    .collect();
                let (_, conflicted, covered) = self.lifted_concrete_rows(
                    owner,
                    &crate::types::trait_name(tcx, owner),
                    &associated,
                    &operations,
                );
                let erased = tcx.erase_and_anonymize_regions(actual);
                if conflicted
                    .iter()
                    .any(|ty| tcx.erase_and_anonymize_regions(*ty) == erased)
                {
                    return false;
                }
                if covered
                    .iter()
                    .any(|ty| tcx.erase_and_anonymize_regions(*ty) == erased)
                {
                    return true;
                }
                // No row, no conflict: concrete instances resolve and
                // inline the rustc-selected method bodies directly, so a
                // fully concrete use needs no witness row at all. Rows are
                // the encoding only for the surviving generic bodies —
                // fall through to the ordinary concrete-impl validation.
            }
        }
        if tcx.lang_items().iterator_trait() == Some(owner)
            && crate::types::is_std_iter_fuse(tcx, actual)
            && let ty::Adt(def, args) = actual.kind()
        {
            let operations = self.functions.values()
                .filter(|f| f.todo.is_none())
                .flat_map(|f| &f.operations)
                .filter(|op| op.owner == owner)
                .map(|op| (op.name.clone(), op.clone()))
                .collect();
            let fuse = self.types.external_name(def.did());
            return fuse_iterator_implementation(tcx, &trait_name(tcx, owner), &fuse, &operations).is_some()
                && self.concrete_local_witness_supported(owner, args.type_at(0));
        }
        if (tcx.is_diagnostic_item(rustc_span::sym::Borrow, owner)
            || tcx.is_diagnostic_item(rustc_span::sym::BorrowMut, owner))
            && let ty::Adt(def, args) = actual.kind()
            && tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
        {
            // Blood combines every use of Borrow into one trait. A Vec
            // can supply it only when every live row borrows its own slice.
            let Ok(slice) = self.types.blood(Ty::new_slice(tcx, args.type_at(0))) else {
                return false;
            };
            return self.types.blood(actual).is_ok()
                && self.functions.values()
                    .filter(|f| f.todo.is_none())
                    .flat_map(|f| &f.operations)
                    .filter(|op| op.owner == owner)
                    .all(|op| tcx.trait_of_assoc(op.method) == Some(owner)
                        && op.projection.is_none() && op.result == slice);
        }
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
            if tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, owner)
                && self
                    .functions
                    .values()
                    .flat_map(|function| function.operations.iter())
                    .any(|operation| operation.owner == owner)
            {
                return self
                    .functions
                    .values()
                    .flat_map(|function| function.operations.iter())
                    .filter(|operation| operation.owner == owner)
                    .all(|operation| {
                        if operation.name == "into_iter_next" {
                            self.composite_iterator_next_supported(operation, actual)
                        } else {
                            operation.name == "into_iter" && self.types.blood(actual).is_ok()
                        }
                    });
            }
            return false;
        };
        let mut seen = HashSet::new();
        for operation in self
            .functions
            .values()
            .flat_map(|function| function.operations.iter())
            .filter(|operation| operation.owner == owner)
        {
            if !seen.insert((operation.method, operation.projection.map(|(item, _)| item))) {
                continue;
            }
            if operation.name == "into_iter_next" {
                if !self.composite_into_iter_next_supported(operation, owner, implementor_ty) {
                    return false;
                }
                continue;
            }
            if self.projected_integer_cmp(operation, implementor_ty).is_some() {
                continue;
            }
            let key = self.witness_key(operation, imp, implementor_ty);
            if !self
                .functions
                .get(&key)
                .is_some_and(|target| target.supports_operation(operation))
            {
                return false;
            }
        }
        true
    }

    // The exact impl rustc trait selection uses for a concrete argument:
    // the implementor's self type must be exactly this ADT shape - never a
    // reference peel, never a blanket parameter - and no other impl may
    // apply. Coherence already forbids overlaps, so a second structural
    // candidate means the selection machinery is needed and the forwarding
    // is refused instead of guessed.
    pub(crate) fn selected_parametric_impl(&self, tr: DefId, arg: Ty<'tcx>) -> Option<DefId> {
        let tcx = self.types.tcx;
        let ty::Adt(adt, _) = arg.kind() else {
            return None;
        };
        let mut selected = None;
        for imp in tcx.all_impls(tr) {
            if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive {
                continue;
            }
            let self_ty = tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization()
                .self_ty();
            match self_ty.kind() {
                ty::Adt(candidate, _) if candidate.did() == adt.did() => {
                    if selected.is_some() {
                        return None;
                    }
                    selected = Some(imp);
                }
                // A blanket implementor applies to the argument itself:
                // the selection is ambiguous and no witness is sound.
                ty::Param(_) => return None,
                // A reference implementor can never apply to the plain
                // data constructor this selection is interrogating — the
                // caller already fixed `arg` to an Adt. For external
                // traits its presence in the crate is therefore irrelevant
                // to rustc's selection. The standard-library traits instead
                // have dedicated witness machinery (clone shims, iterator
                // pipelines) built on the historical selection behavior,
                // and widening it changes which bodies the MIR references
                // resolve to, so their poison rule is unchanged.
                ty::Ref(..)
                    if !matches!(
                        tcx.crate_name(tr.krate).as_str(),
                        "core" | "alloc" | "std"
                    ) => {}
                ty::Ref(..) => return None,
                _ => {}
            }
        }
        selected
    }

    // Build the verified forwarding witness for a parametric impl, or nothing
    // when any requirement fails. This is the single source of truth shared
    // by the forwarding validation and the emission: both must agree on
    // exactly the impl proved by rustc, its shape, its associated types and
    // every exercised operation forwarding to a translated body with a
    // compatible ABI and effects.
    // Positional correspondence between the type parameters of a trait
    // method and of its impl method: Rust lets the impl rename them, so
    // names can never identify a parameter - only the position among the
    // type parameters can. Returns the trait-side canonical key (as used
    // in operation method_types) for the impl-side parameter at
    // `impl_index`, or None when the correspondence does not hold.
    pub(crate) fn positional_method_key(
        tcx: TyCtxt<'tcx>,
        trait_method: DefId,
        impl_method: DefId,
        impl_index: u32,
    ) -> Option<String> {
        let type_params = |method: DefId| -> Vec<&ty::GenericParamDef> {
            tcx.generics_of(method)
                .own_params
                .iter()
                .filter(|param| matches!(param.kind, ty::GenericParamDefKind::Type { .. }))
                .collect()
        };
        let impl_params = type_params(impl_method);
        let position = impl_params.iter().position(|param| param.index == impl_index)?;
        let trait_params = type_params(trait_method);
        let param = trait_params.get(position)?;
        Some(crate::types::type_param_name(param.name, param.index))
    }

    // Row coherence at the rustc type level, never at the rendered
    // text: Blood cannot express a witness parametric in a variable the
    // implementor does not carry, so a use-site-concrete method parameter
    // is incoherent when any of its trait bounds would need exactly such
    // a witness. That happens whenever the bound trait is lifted - its
    // synthetic Blood form carries method-level parameters as trait type
    // arguments, which stay formal inside the row - or when the clause
    // arguments themselves mention a row-formal parameter. Copy and Sized
    // need no witness anywhere. Shared by validation and emission so the
    // two can never disagree about which rows Blood would accept.
    pub(crate) fn row_forwarding_coherent(
        &self,
        method: DefId,
        operation: &Operation<'tcx>,
        formal_indices: &[u32],
    ) -> bool {
        let tcx = self.types.tcx;
        let method_param_indices: Vec<u32> = tcx
            .generics_of(method)
            .own_params
            .iter()
            .filter(|param| {
                matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                    && !formal_indices.contains(&param.index)
            })
            .map(|param| param.index)
            .collect();
        for clause in tcx.param_env(method).caller_bounds() {
            let Some(trait_clause) = clause.as_trait_clause() else {
                continue;
            };
            let clause = trait_clause.skip_binder();
            if tcx.is_lang_item(clause.trait_ref.def_id, crate::LangItem::Sized)
                || Some(clause.trait_ref.def_id) == tcx.lang_items().copy_trait()
            {
                continue;
            }
            let ty::Param(self_param) = clause.trait_ref.self_ty().kind() else {
                continue;
            };
            if !method_param_indices.contains(&self_param.index) {
                continue;
            }
            // Does this parameter instantiate concretely at the use site?
            // A parametric instantiation stays formal in the row and the
            // bound is declared there instead.
            let instantiation = Self::positional_method_key(
                tcx,
                operation.method,
                method,
                self_param.index,
            )
            .and_then(|key| {
                operation
                    .method_types
                    .iter()
                    .find(|(n, _)| *n == key)
                    .map(|(_, ty)| *ty)
            });
            let concrete = match instantiation {
                Some(ty) => !ty.has_non_region_param(),
                None => false,
            };
            if !concrete {
                continue;
            }
            let bound_trait = clause.trait_ref.def_id;
            let lifted = !lifted_param_order(
                &self
                    .exercised_operations(bound_trait)
                    .into_values()
                    .collect::<Vec<_>>(),
            )
            .is_empty();
            let mentions_formal = clause
                .trait_ref
                .args
                .iter()
                .filter_map(|arg| arg.as_type())
                .flat_map(|ty| ty.walk())
                .filter_map(|arg| arg.as_type())
                .any(|ty| matches!(ty.kind(), ty::Param(p) if formal_indices.contains(&p.index)));
            if lifted || mentions_formal {
                return false;
            }
        }
        true
    }

    pub(crate) fn parametric_witness_definition(
        &self,
        tr: DefId,
        imp: DefId,
        name: &str,
        associated: &[DefId],
        operations: &BTreeMap<String, Operation<'tcx>>,
    ) -> Option<String> {
        self.parametric_witness_definition_gated(tr, imp, name, associated, operations, false)
    }

    // The shared builder for validation and emission. Validation answers
    // whether the witness can be satisfied at concrete instantiations -
    // which the inlining machinery needs - while emission additionally
    // requires the row itself to be coherent Blood: a forwarding target
    // whose instantiated bounds couple a use-site-concrete implementor with
    // the impl parameters can never typecheck, because Blood cannot express
    // a witness parametric in a variable the implementor does not carry.
    // Such rows are refused by the Blood checker and would poison every
    // dependent, so emission skips them; validation still passes because
    // concrete instances inline the selected bodies without any row.
    pub(crate) fn parametric_witness_definition_gated(
        &self,
        tr: DefId,
        imp: DefId,
        name: &str,
        associated: &[DefId],
        operations: &BTreeMap<String, Operation<'tcx>>,
        for_emission: bool,
    ) -> Option<String> {
        let tcx = self.types.tcx;
        if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive {
            return None;
        }
        let imp_trait = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization();
        let self_ty = imp_trait.self_ty();
        use rustc_middle::ty::ClauseKind;
        // Where-clauses on the impl are obligations the Blood impl must
        // preserve exactly: a positive, non-higher-ranked trait clause on a
        // type parameter is admissible only when every method translation
        // carries the same fully-rendered bound - trait name and every type
        // argument - on its own generics. The impl header's own trait
        // reference and the implicit Sized bound are not obligations. Every
        // other clause kind is not representable and refuses the witness.
        let mut required_bounds: Vec<(u32, String)> = Vec::new();
        let mut unpreservable = false;
        for (unnormalized, _) in tcx
            .explicit_clauses_of(imp)
            .instantiate_identity(tcx)
            .iter()
        {
            let kind = unnormalized.skip_normalization();
            if !kind.kind().bound_vars().is_empty() {
                unpreservable = true;
                break;
            }
            match kind.kind().skip_binder() {
                ClauseKind::Trait(trait_clause) => {
                    if tcx.is_lang_item(trait_clause.trait_ref.def_id, crate::LangItem::Sized)
                        || (trait_clause.trait_ref.def_id == tr
                            && trait_clause.trait_ref.self_ty() == self_ty)
                    {
                        continue;
                    }
                    if trait_clause.polarity != ty::ClausePolarity::Positive {
                        unpreservable = true;
                        break;
                    }
                    let self_param = match trait_clause.trait_ref.self_ty().kind() {
                        ty::Param(param) => param.index,
                        _ => {
                            unpreservable = true;
                            break;
                        }
                    };
                    // Render the full bound: the trait name and every type
                    // argument must be representable, so a bound with
                    // arguments can never be confused with another arity.
                    let mut rendered = crate::types::trait_name(tcx, trait_clause.trait_ref.def_id);
                    let type_args: Vec<_> = trait_clause
                        .trait_ref
                        .args
                        .iter()
                        .skip(1)
                        .filter_map(|arg| arg.as_type())
                        .collect();
                    if !type_args.is_empty() {
                        let mut parts = Vec::new();
                        for ty in type_args {
                            match self.types.blood(ty) {
                                Ok(part) => parts.push(part),
                                Err(_) => {
                                    unpreservable = true;
                                    break;
                                }
                            }
                        }
                        if unpreservable {
                            break;
                        }
                        rendered = format!("{rendered}<{}>", parts.join(", "));
                    }
                    required_bounds.push((self_param, rendered));
                }
                _ => {
                    unpreservable = true;
                    break;
                }
            }
        }
        if unpreservable {
            return None;
        }
        if !self_ty.has_non_region_param() {
            return None;
        }
        let ty::Adt(adt, adt_args) = self_ty.kind() else {
            return None;
        };
        // Locality of the implementor is no longer a gate by itself: the
        // substantive requirement is that every method the witness forwards
        // to is translated with a compatible ABI, which the operation loop
        // below verifies for local and external bodies alike. External
        // methods reach the map only through exact-witness seeding, so an
        // unseeded external impl simply has no methods and fails there.
        // The impl type arguments must be exactly its own type parameters in
        // order: a partial or reordered specialization cannot be expressed.
        let own_params: Vec<_> = tcx
            .generics_of(imp)
            .own_params
            .iter()
            .filter(|param| matches!(param.kind, ty::GenericParamDefKind::Type { .. }))
            .collect();
        if adt_args.len() != own_params.len()
            || own_params.is_empty()
            || !adt_args.iter().zip(&own_params).all(|(arg, param)| {
                arg.as_type().is_some_and(|ty| {
                    matches!(ty.kind(), ty::Param(p) if p.index == param.index)
                })
            })
        {
            return None;
        }
        // Region parameters of the impl erase in Blood exactly like they do
        // in every translated signature, so they are simply absent from the
        // witness. Const parameters have no Blood shape and refuse it.
        if tcx.generics_of(imp).own_params.iter().any(|param| {
            matches!(param.kind, ty::GenericParamDefKind::Const { .. })
        }) {
            return None;
        }
        let Some(implementor) = self.types.blood(self_ty).ok() else {
            return None;
        };
        // Associated type implementations rendered with the impl parameters
        // in place, exactly like the concrete rows.
        let mut arguments = Vec::new();
        for &item in associated {
            let implemented = parametric_implemented_type(tcx, imp, item)?;
            arguments.push(self.types.blood(implemented).ok()?);
        }
        let implementors = tcx.impl_item_implementor_ids(imp);
        let mut methods = Vec::new();
        let mut generic_names: Vec<String> = Vec::new();
        for operation in operations.values() {
            if operation.constant || operation.projection.is_some() {
                return None;
            }
            let &method = implementors.get(&operation.method)?;
            let function = self.functions.get(&Key::original(method))?;
            if function.todo.is_some() {
                return None;
            }
            // ABI and effects must be compatible with the operation exactly:
            // same check the concrete witness rows use.
            if !function.supports_operation(operation) {
                return None;
            }
            // Method-level type parameters of the target cannot be
            // parametric in the row - Blood trait methods are not generic -
            // but they are fixed by the use site that exercised the
            // operation, so the forwarding instantiates them concretely.
            // The impl parameters must each appear in the method generics
            // under their canonical name; every other position must resolve
            // to a renderable type: a method parameter fixed by the use
            // site, or a synthetic projection normalizable through rustc
            // once its owner parameter is substituted. Positions mentioning
            // the impl parameters stay symbolic, which is exactly what the
            // row is for.
            let impl_names: Vec<String> = own_params
                .iter()
                .map(|param| crate::types::type_param_name(param.name, param.index))
                .collect();
            let mut instantiation_args: Vec<String> = Vec::new();
            for declaration in &function.generics {
                let head = declaration
                    .split_once(':')
                    .map_or(declaration.as_str(), |(head, _)| head)
                    .trim()
                    .to_string();
                if impl_names.contains(&head) {
                    instantiation_args.push(head);
                    continue;
                }
                if let Some((_, ty)) = operation
                    .method_types
                    .iter()
                    .find(|(name, _)| *name == head)
                {
                    match ty.kind() {
                        ty::Param(param) => {
                            let name = crate::types::type_param_name(param.name, param.index);
                            if !impl_names.contains(&name) {
                                return None;
                            }
                            instantiation_args.push(name);
                        }
                        _ => {
                            let Ok(rendered) = self.types.blood(*ty) else {
                                return None;
                            };
                            instantiation_args.push(rendered);
                        }
                    }
                    continue;
                }
                let Some(&(projection_owner, owner_index, item)) =
                    function.projection_sources.get(&head)
                else {
                    return None;
                };
                // The projection is synthetic in the Blood signature: its
                // concrete term follows once the owner parameter is
                // substituted with the type fixed at the use site.
                let method_generics = tcx.generics_of(method);
                let Some(owner_param) = method_generics
                    .own_params
                    .iter()
                    .find(|param| param.index == owner_index)
                else {
                    return None;
                };
                let owner_name =
                    crate::types::type_param_name(owner_param.name, owner_param.index);
                let Some((_, implementor_ty)) = operation
                    .method_types
                    .iter()
                    .find(|(name, _)| *name == owner_name)
                else {
                    return None;
                };
                let mut projection_args: Vec<ty::GenericArg<'tcx>> = Vec::new();
                let mut projection_shape = true;
                for (position, trait_param) in tcx
                    .generics_of(projection_owner)
                    .own_params
                    .iter()
                    .enumerate()
                {
                    match trait_param.kind {
                        ty::GenericParamDefKind::Lifetime => projection_args
                            .push(tcx.lifetimes.re_erased.into()),
                        ty::GenericParamDefKind::Type { .. } if position == 0 => {
                            projection_args.push((*implementor_ty).into())
                        }
                        _ => {
                            projection_shape = false;
                            break;
                        }
                    }
                }
                if !projection_shape {
                    return None;
                }
                let args = tcx.mk_args(&projection_args);
                let alias =
                    ty::Ty::new_projection_from_args(tcx, ty::IsRigid::No, item, args);
                let Ok(normalized) = tcx.try_normalize_erasing_regions(
                    ty::TypingEnv::post_analysis(tcx, method),
                    ty::Unnormalized::new_wip(alias),
                ) else {
                    return None;
                };
                let Ok(rendered) = self.types.blood(normalized) else {
                    return None;
                };
                instantiation_args.push(rendered);
            }
            if for_emission
                && !self.row_forwarding_coherent(method, operation, &own_params.iter().map(|param| param.index).collect::<Vec<_>>())
            {
                return None;
            }
            if generic_names.is_empty() {
                generic_names = impl_names.clone();
            }
            // Every where-clause obligation of the impl must be preserved by
            // exactly the same fully-rendered bound - name and every type
            // argument - in the method translation generics whenever the
            // method itself relies on it. Bounds the method does not use are
            // still declared on the impl block below.
            for (param_index, bound) in &required_bounds {
                let Some(param) = own_params.iter().find(|param| param.index == *param_index)
                else {
                    return None;
                };
                let owner = crate::types::type_param_name(param.name, param.index);
                let uses_bound = function.generics.iter().any(|declaration| {
                    let (head, rest) = declaration
                        .split_once(':')
                        .map_or((declaration.as_str(), ""), |(head, rest)| (head, rest));
                    head.trim() == owner && !rest.trim().is_empty()
                });
                if !uses_bound {
                    continue;
                }
                let carried = function.generics.iter().any(|declaration| {
                    let (head, rest) = declaration
                        .split_once(':')
                        .map_or((declaration.as_str(), ""), |(head, rest)| (head, rest));
                    head.trim() == owner
                        && rest
                            .split('+')
                            .map(str::trim)
                            .any(|candidate| candidate == bound)
                });
                if !carried {
                    return None;
                }
            }
            let inputs = operation_input_parts(&operation.declaration)?;
            if inputs.len() != function.params.len() {
                return None;
            }
            let mut params = Vec::new();
            let mut forward = Vec::new();
            for (index, (mode, declared)) in inputs.iter().enumerate() {
                let rendered = concrete_operation_type(
                    declared,
                    tcx,
                    associated,
                    &arguments,
                    &[],
                    &implementor,
                );
                if rendered.is_empty() {
                    return None;
                }
                params.push(format!("{mode}arg{index}: {rendered}"));
                forward.push(format!("{mode}arg{index}"));
            }
            let result = concrete_operation_type(
                &operation.result,
                tcx,
                associated,
                &arguments,
                &[],
                &implementor,
            );
            if result.is_empty() {
                return None;
            }
            // A method body using the failure channel forwards through the
            // try-conversion the concrete method witnesses use: the trait
            // operation carries its Result as a value, so the raised error
            // payload is rewrapped exactly.
            let instantiation = if instantiation_args.is_empty() {
                String::new()
            } else {
                format!("<{}>", instantiation_args.join(", "))
            };
            let body = if !function.effects.fails.is_empty() {
                format!(
                    "match (try {}{}({})) {{ .Ok(baWitnessOk) => .Ok(baWitnessOk), .Err(baWitnessErr) => .Err(baWitnessErr.value) }}",
                    function.name,
                    instantiation,
                    forward.join(", ")
                )
            } else {
                format!("{}{}({})", function.name, instantiation, forward.join(", "))
            };
            methods.push(format!(
                "fn {}({}) -> {} {{ {} }}",
                operation.name,
                params.join(", "),
                result,
                body
            ));
        }
        if methods.len() != operations.len() || operations.is_empty() {
            return None;
        }
        // The impl block declares every bound the impl requires, even when
        // no method body exercises it: the obligation belongs to the impl.
        let mut declared_generics = generic_names.clone();
        for (param_index, bound) in &required_bounds {
            let Some(param) = own_params.iter().find(|param| param.index == *param_index)
            else {
                return None;
            };
            let owner = crate::types::type_param_name(param.name, param.index);
            let mut declared = false;
            for declaration in declared_generics.iter_mut() {
                let head_matches = {
                    let (head, _) = declaration
                        .split_once(':')
                        .map_or((declaration.as_str(), ""), |(head, rest)| (head, rest));
                    head.trim() == owner
                };
                if !head_matches {
                    continue;
                }
                let rest = declaration
                    .split_once(':')
                    .map(|(_, rest)| rest)
                    .unwrap_or("")
                    .to_owned();
                let rest = rest.as_str();
                declared = true;
                if !rest
                    .split('+')
                    .map(str::trim)
                    .any(|candidate| candidate == bound)
                {
                    if rest.trim().is_empty() {
                        *declaration = format!("{}: {}", owner, bound);
                    } else {
                        *declaration = format!("{} + {}", declaration, bound);
                    }
                }
            }
            if !declared {
                return None;
            }
        }
        let generics = if declared_generics.is_empty() {
            String::new()
        } else {
            format!("<{}>", declared_generics.join(", "))
        };
        let witness_arguments = if arguments.is_empty() {
            String::new()
        } else {
            format!("<{}>", arguments.join(", "))
        };
        Some(format!(
            "impl{generics} {name}{witness_arguments} for {implementor} {{
    {}
}}",
            methods.join("
    ")
        ))
    }

    // Build the verified forwarding witness for one exact concrete
    // instantiation of a parametric impl, or nothing when any requirement
    // fails. Blood trait methods cannot be generic, so method-level type
    // parameters have no row in a parametric forwarding; at a concrete
    // instantiation every one of them is fixed by the use site and the row
    // can forward to the rendered instance directly. Validation and
    // emission share this single builder so they cannot disagree.
    pub(crate) fn instance_witness_definition(
        &self,
        tr: DefId,
        imp: DefId,
        actual: Ty<'tcx>,
        name: &str,
        associated: &[DefId],
        operations: &BTreeMap<String, Operation<'tcx>>,
    ) -> Option<String> {
        let tcx = self.types.tcx;
        if actual.has_non_region_param() {
            return None;
        }
        if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive {
            return None;
        }
        let imp_trait = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization();
        let self_ty = imp_trait.self_ty();
        if !self_ty.has_non_region_param() {
            return None;
        }
        let ty::Adt(adt, adt_args) = self_ty.kind() else {
            return None;
        };
        let ty::Adt(actual_adt, actual_args) = actual.kind() else {
            return None;
        };
        if actual_adt.did() != adt.did() {
            return None;
        }
        let own_params: Vec<_> = tcx
            .generics_of(imp)
            .own_params
            .iter()
            .filter(|param| matches!(param.kind, ty::GenericParamDefKind::Type { .. }))
            .collect();
        if adt_args.len() != own_params.len()
            || own_params.is_empty()
            || !adt_args.iter().zip(&own_params).all(|(arg, param)| {
                arg.as_type().is_some_and(|ty| {
                    matches!(ty.kind(), ty::Param(p) if p.index == param.index)
                })
            })
        {
            return None;
        }
        if tcx.generics_of(imp).own_params.iter().any(|param| {
            matches!(param.kind, ty::GenericParamDefKind::Const { .. })
        }) {
            return None;
        }
        let subst_types: Vec<_> = actual_args.iter().filter_map(|arg| arg.as_type()).collect();
        if subst_types.len() != own_params.len() {
            return None;
        }
        // Impl-level substitution: lifetimes erase, type parameters map
        // positionally to the concrete implementor arguments.
        let mut type_iter = subst_types.iter();
        let mut impl_args_vec = Vec::new();
        for param in &tcx.generics_of(imp).own_params {
            match param.kind {
                ty::GenericParamDefKind::Lifetime => {
                    impl_args_vec.push(tcx.lifetimes.re_erased.into());
                }
                ty::GenericParamDefKind::Type { .. } => {
                    impl_args_vec.push((*type_iter.next()?).into());
                }
                ty::GenericParamDefKind::Const { .. } => return None,
            }
        }
        let impl_args = tcx.mk_args(&impl_args_vec);
        let implementor = self.types.blood(actual).ok()?;
        let mut arguments = Vec::new();
        for &item in associated {
            let implemented = parametric_implemented_type(tcx, imp, item)?;
            let instantiated = ty::EarlyBinder::bind(tcx, implemented)
                .instantiate(tcx, impl_args)
                .skip_normalization();
            if instantiated.has_non_region_param() {
                return None;
            }
            arguments.push(self.types.blood(instantiated).ok()?);
        }
        let mut methods = Vec::new();
        for operation in operations.values() {
            if operation.constant || operation.projection.is_some() {
                return None;
            }
            let (method, erased) = self.instance_method_key(imp, actual, operation)?;
            let function = self
                .functions
                .iter()
                .find(|(key, _)| key.id == method && key.args == Some(erased))
                .map(|(_, function)| function)?;
            if function.todo.is_some() {
                return None;
            }
            if !function.supports_operation(operation) {
                return None;
            }
            let inputs = operation_input_parts(&operation.declaration)?;
            if inputs.len() != function.params.len() {
                return None;
            }
            let mut params = Vec::new();
            let mut forward = Vec::new();
            for (index, (mode, declared)) in inputs.iter().enumerate() {
                let rendered = concrete_operation_type(
                    declared,
                    tcx,
                    associated,
                    &arguments,
                    &[],
                    &implementor,
                );
                if rendered.is_empty() {
                    return None;
                }
                params.push(format!("{mode}arg{index}: {rendered}"));
                // The forwarding call follows the operation mode, except
                // that a moved argument the instance only reads is a
                // convention mismatch: the row still owns the value and a
                // read borrow is the exact weakening. Mutable modes are
                // preserved as the operation declares them - validation
                // already proved the callee compatible.
                if *mode == "move " && !function.owned.contains(&index) {
                    forward.push(format!("arg{index}"));
                } else {
                    forward.push(format!("{mode}arg{index}"));
                }
            }
            let result = concrete_operation_type(
                &operation.result,
                tcx,
                associated,
                &arguments,
                &[],
                &implementor,
            );
            if result.is_empty() {
                return None;
            }
            let body = if !function.effects.fails.is_empty() {
                format!(
                    "match (try {}({})) {{ .Ok(baWitnessOk) => .Ok(baWitnessOk), .Err(baWitnessErr) => .Err(baWitnessErr.value) }}",
                    function.name,
                    forward.join(", ")
                )
            } else {
                format!("{}({})", function.name, forward.join(", "))
            };
            methods.push(format!(
                "fn {}({}) -> {} {{ {} }}",
                operation.name,
                params.join(", "),
                result,
                body
            ));
        }
        if methods.len() != operations.len() || operations.is_empty() {
            return None;
        }
        let witness_arguments = if arguments.is_empty() {
            String::new()
        } else {
            format!("<{}>", arguments.join(", "))
        };
        Some(format!(
            "impl {name}{witness_arguments} for {implementor} {{
    {}
}}",
            methods.join("
    ")
        ))
    }

    // The instance key of one impl method at a concrete instantiation:
    // the parent part is the impl substitution and every method type
    // parameter must be fixed concretely by the operation's use site.
    // Shared by the seeding, the validation and the emission so the three
    // can never disagree about which body a row forwards to.
    pub(crate) fn instance_method_key(
        &self,
        imp: DefId,
        actual: Ty<'tcx>,
        operation: &Operation<'tcx>,
    ) -> Option<(DefId, ty::GenericArgsRef<'tcx>)> {
        let tcx = self.types.tcx;
        let imp_trait = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization();
        let self_ty = imp_trait.self_ty();
        // Unify the impl self type with the actual implementor: the type
        // parameter binding comes from the exact positions rustc proves,
        // so reordered, repeated or nested parameters are never confused.
        let mut bindings: HashMap<u32, Ty<'tcx>> = HashMap::new();
        fn unify<'tcx>(
            pattern: Ty<'tcx>,
            actual: Ty<'tcx>,
            bindings: &mut HashMap<u32, Ty<'tcx>>,
        ) -> bool {
            match (pattern.kind(), actual.kind()) {
                (ty::Param(param), _) => {
                    if let Some(&bound) = bindings.get(&param.index) {
                        bound == actual
                    } else {
                        bindings.insert(param.index, actual);
                        true
                    }
                }
                (ty::Adt(def, pattern_args), ty::Adt(actual_def, actual_args)) => {
                    def.did() == actual_def.did()
                        && pattern_args.len() == actual_args.len()
                        && pattern_args.iter().zip(actual_args.iter()).all(|(p, a)| {
                            match (p.as_type(), a.as_type()) {
                                (Some(p), Some(a)) => unify(p, a, bindings),
                                (None, None) => p == a,
                                _ => false,
                            }
                        })
                }
                (ty::Tuple(patterns), ty::Tuple(actuals)) => {
                    patterns.len() == actuals.len()
                        && patterns
                            .iter()
                            .zip(actuals.iter())
                            .all(|(p, a)| unify(p, a, bindings))
                }
                _ => pattern == actual,
            }
        }
        if !unify(self_ty, actual, &mut bindings) {
            return None;
        }
        let own_params: Vec<_> = tcx
            .generics_of(imp)
            .own_params
            .iter()
            .filter(|param| matches!(param.kind, ty::GenericParamDefKind::Type { .. }))
            .collect();
        if own_params.is_empty() {
            return None;
        }
        let mut impl_args_vec = Vec::new();
        for param in &tcx.generics_of(imp).own_params {
            match param.kind {
                ty::GenericParamDefKind::Lifetime => {
                    impl_args_vec.push(tcx.lifetimes.re_erased.into());
                }
                ty::GenericParamDefKind::Type { .. } => {
                    // Rustc rejects unconstrained impl parameters, so every
                    // type parameter is bound by the unification.
                    let bound = bindings.get(&param.index)?;
                    impl_args_vec.push((*bound).into());
                }
                ty::GenericParamDefKind::Const { .. } => return None,
            }
        }
        let impl_args = tcx.mk_args(&impl_args_vec);
        // The binding is exact only when the impl self type rebuilt with it
        // is the actual implementor: constant arguments and every non-type
        // position the structural unification cannot see must compare here.
        let reconstructed = ty::EarlyBinder::bind(tcx, self_ty)
            .instantiate(tcx, impl_args)
            .skip_normalization();
        let env = ty::TypingEnv::fully_monomorphized();
        let normalized = tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(reconstructed))
            .unwrap_or(reconstructed);
        let actual_erased = tcx.erase_and_anonymize_regions(actual);
        if tcx.erase_and_anonymize_regions(normalized) != actual_erased {
            return None;
        }
        let implementors = tcx.impl_item_implementor_ids(imp);
        let &method = implementors.get(&operation.method)?;
        let parent_count = tcx.generics_of(method).parent_count;
        if parent_count != impl_args.len() {
            return None;
        }
        let mut method_args_vec: Vec<_> = impl_args.iter().collect();
        // Trait and impl methods share the shape but not the absolute
        // indices of their generics: the parents differ (Self plus the
        // trait parameters against the impl parameters). Match the own
        // type parameters by relative position, lifetime for lifetime and
        // type for type.
        let trait_own: Vec<_> = tcx
            .generics_of(operation.method)
            .own_params
            .iter()
            .collect();
        let impl_own: Vec<_> = tcx.generics_of(method).own_params.iter().collect();
        if trait_own.len() != impl_own.len() {
            return None;
        }
        for (position, param) in impl_own.iter().enumerate() {
            let trait_param = trait_own[position];
            let same_kind = matches!(
                (&param.kind, &trait_param.kind),
                (ty::GenericParamDefKind::Type { .. }, ty::GenericParamDefKind::Type { .. })
                    | (ty::GenericParamDefKind::Lifetime, ty::GenericParamDefKind::Lifetime)
                    | (ty::GenericParamDefKind::Const { .. }, ty::GenericParamDefKind::Const { .. })
            );
            if !same_kind {
                return None;
            }
            match param.kind {
                ty::GenericParamDefKind::Lifetime => {
                    method_args_vec.push(tcx.lifetimes.re_erased.into());
                }
                ty::GenericParamDefKind::Type { .. } => {
                    let rendered =
                        crate::types::type_param_name(trait_param.name, trait_param.index);
                    let Some((_, fixed)) = operation
                        .method_types
                        .iter()
                        .find(|(key, _)| *key == rendered)
                    else {
                        return None;
                    };
                    if fixed.has_non_region_param() {
                        return None;
                    }
                    method_args_vec.push((*fixed).into());
                }
                ty::GenericParamDefKind::Const { .. } => return None,
            }
        }
        let erased = tcx.erase_and_anonymize_regions(tcx.mk_args(&method_args_vec));
        Some((method, erased))
    }

    // A concrete-instantiation witness is sound only when the exact impl
    // rustc selects supports every exercised operation through a rendered
    // instance: the same builder the emission uses decides availability.
    fn instance_witness_supported(&self, tr: DefId, actual: Ty<'tcx>) -> bool {
        let tcx = self.types.tcx;
        if actual.has_non_region_param() {
            return false;
        }
        let Some(imp) = self.selected_parametric_impl(tr, actual) else {
            return false;
        };
        let associated: Vec<DefId> = tcx
            .associated_items(tr)
            .in_definition_order()
            .filter(|item| item.is_type())
            .map(|item| item.def_id)
            .collect();
        let operations = self.exercised_operations(tr);
        !operations.is_empty()
            && self
                .instance_witness_definition(
                    tr,
                    imp,
                    actual,
                    &crate::types::trait_name(tcx, tr),
                    &associated,
                    &operations,
                )
                .is_some()
    }

    // The operations a port exercises on a trait, gathered exactly like the
    // emission gathers them, so validation and emission cannot disagree.
    pub(crate) fn exercised_operations(
        &self,
        tr: DefId,
    ) -> BTreeMap<String, Operation<'tcx>> {
        let mut operations = BTreeMap::new();
        for f in self.functions.values() {
            if f.todo.is_some() {
                continue;
            }
            for op in &f.operations {
                if op.owner == tr && op.nested_witness.is_none() {
                    operations.insert(op.name.clone(), op.clone());
                }
            }
        }
        operations
    }

    // A solver-proven forwarding is sound only when the exact impl rustc
    // selects supports the verified witness: the same builder the emission
    // uses decides availability.
    fn parametric_witness_supported(&self, tr: DefId, arg: Ty<'tcx>) -> bool {
        let tcx = self.types.tcx;
        let Some(imp) = self.selected_parametric_impl(tr, arg) else {
            return false;
        };
        let associated: Vec<DefId> = tcx
            .associated_items(tr)
            .in_definition_order()
            .filter(|item| item.is_type())
            .map(|item| item.def_id)
            .collect();
        let operations = self.exercised_operations(tr);
        !operations.is_empty()
            && self
                .parametric_witness_definition(
                    tr,
                    imp,
                    &crate::types::trait_name(tcx, tr),
                    &associated,
                    &operations,
                )
                .is_some()
    }

    // Concrete witness rows for operations whose method-level type
    // parameters are lifted onto the synthetic trait. Blood rejects both a
    // generic impl parameter absent from the implementor type and two rows
    // whose Self types unify, so the only representable shape is one row per
    // proven (implementor, substitution) pair. The pairs are exactly the
    // instances rustc monomorphized: an instance exists only when a real
    // concrete use required it, so the rows cover every use and never invent
    // one. Validation and emission share this builder, and an implementor
    // reaching the trait with two distinct substitutions is a conflict that
    // refuses every dependent rather than silently picking one row.
    pub(crate) fn lifted_concrete_rows(
        &self,
        tr: DefId,
        name: &str,
        associated: &[DefId],
        operations: &BTreeMap<String, Operation<'tcx>>,
    ) -> (Vec<String>, Vec<Ty<'tcx>>, Vec<Ty<'tcx>>) {
        let tcx = self.types.tcx;
        let Some(lifted_order) = lifted_param_order_checked(
            &operations.values().collect::<Vec<_>>(),
        ) else {
            // Positionally inconsistent names can never become rows:
            // refuse every dependent through the conflicted channel.
            let conflicted = self
                .lifted_instantiations
                .borrow()
                .iter()
                .filter(|((owner, _), _)| *owner == tr)
                .map(|(_, (implementor_ty, _, _))| *implementor_ty)
                .collect();
            return (Vec::new(), conflicted, Vec::new());
        };
        if lifted_order.is_empty() {
            return (Vec::new(), Vec::new(), Vec::new());
        }
        let mut rows = Vec::new();
        let mut conflicted = Vec::new();
        let mut covered = Vec::new();
        for ((owner, implementor), (implementor_ty, vectors, poisoned)) in
            self.lifted_instantiations.borrow().iter()
        {
            if *owner != tr {
                continue;
            }
            if *poisoned {
                conflicted.push(*implementor_ty);
                continue;
            }
            if vectors.len() > 1 {
                // Two distinct substitutions for the same implementor can
                // never both be rows, and picking either would be silent:
                // refuse every dependent instead.
                conflicted.push(*implementor_ty);
                continue;
            }
            let Some(vector) = vectors.iter().next() else {
                continue;
            };
            // Every exercised operation must forward to a rendered method
            // body at this substitution, or the row would be partial.
            let Some(imp) = operator_impl(tcx, tr, *implementor_ty) else {
                continue;
            };
            let mut trait_substitutions: Vec<(String, String)> = Vec::new();
            let mut arguments: Vec<String> = Vec::new();
            let mut row_supported = true;
            for &item in associated {
                let Some(implemented) = implemented_type(tcx, *implementor_ty, item) else {
                    row_supported = false;
                    break;
                };
                let Ok(rendered) = self.types.blood(implemented) else {
                    row_supported = false;
                    break;
                };
                arguments.push(rendered);
            }
            if !row_supported {
                continue;
            }
            for (name, value) in lifted_order.iter().zip(vector.iter()) {
                trait_substitutions.push((name.clone(), value.clone()));
            }
            let mut method_rows = Vec::new();
            for operation in operations.values() {
                let target = tcx
                    .impl_item_implementor_ids(imp)
                    .get(&operation.method)
                    .copied()
                    .unwrap_or(operation.method);
                let key = Key::original(target);
                let Some(function) = self.functions.get(&key) else {
                    row_supported = false;
                    break;
                };
                if function.todo.is_some() {
                    row_supported = false;
                    break;
                }
                // The method's own type parameters instantiate with the
                // concrete vector entries in canonical order.
                let method_generics = tcx.generics_of(target);
                let mut instantiation_args = Vec::new();
                for param in &method_generics.own_params {
                    if !matches!(param.kind, ty::GenericParamDefKind::Type { .. }) {
                        continue;
                    }
                    let Some(key) = Self::positional_method_key(
                        tcx,
                        operation.method,
                        target,
                        param.index,
                    ) else {
                        row_supported = false;
                        break;
                    };
                    let Some(position) = lifted_order.iter().position(|n| *n == key)
                    else {
                        row_supported = false;
                        break;
                    };
                    instantiation_args.push(vector[position].clone());
                }
                if !row_supported {
                    break;
                }
                let instantiation = if instantiation_args.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", instantiation_args.join(", "))
                };
                let Some(inputs) = operation_input_parts(&operation.declaration) else {
                    row_supported = false;
                    break;
                };
                let params: Vec<String> = inputs
                    .iter()
                    .enumerate()
                    .map(|(index, (mode, ty))| {
                        let concrete = concrete_operation_type(
                            ty,
                            tcx,
                            &associated,
                            &arguments,
                            &trait_substitutions,
                            implementor,
                        );
                        format!("{mode}arg{index}: {concrete}")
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
                let forward: Vec<String> = inputs
                    .iter()
                    .enumerate()
                    .map(|(index, (mode, _))| format!("{mode}arg{index}"))
                    .collect();
                method_rows.push(format!(
                    "fn {}({}) -> {} {{ {}{}({}) }}",
                    operation.name,
                    params.join(", "),
                    result,
                    function.name,
                    instantiation,
                    forward.join(", ")
                ));
            }
            if !row_supported {
                continue;
            }
            let mut witness_arguments: Vec<String> = arguments.clone();
            witness_arguments.extend(vector.iter().cloned());
            rows.push(format!(
                "impl {name}<{}> for {implementor} {{\n    {}\n}}",
                witness_arguments.join(", "),
                method_rows.join("\n    ")
            ));
            covered.push(*implementor_ty);
        }
        (rows, conflicted, covered)
    }

    fn validate_concrete_witnesses(
        &mut self,
        ids: &[Key<'tcx>],
        transitive: &HashMap<Key<'tcx>, Vec<(DefId, Ty<'tcx>)>>,
    ) {
        loop {
            let mut changed = false;
            for &id in ids {
                let unsupported = {
                    let function = &self.functions[&id];
                    function.todo.is_none()
                        && (function
                            .solver_witnesses
                            .iter()
                            .any(|&(owner, actual)| {
                                !self.parametric_witness_supported(owner, actual)
                            })
                            || function
                            .concrete_witnesses
                            .iter()
                            .any(|&(owner, actual)| {
                                !self.concrete_local_witness_supported(owner, actual)
                                    && !self.parametric_witness_supported(owner, actual)
                                    && !self.instance_witness_supported(owner, actual)
                            })
                            || transitive.get(&id).is_some_and(|required| {
                                required.iter().any(|&(owner, actual)| {
                                    let tcx = self.types.tcx;
                                    if tcx.def_kind(owner) == DefKind::AssocFn {
                                        let env = ty::TypingEnv::post_analysis(tcx, id.id);
                                        crate::lower::iterator_method_overridden(tcx, env, owner, actual)
                                            // Enumerated comparisons use the concrete cursor's
                                            // next and potentially an associated item comparison.
                                            // Check the complete impl even through forwarders.
                                            || (tcx.item_name(owner).as_str() == "enumerate"
                                                && tcx.lang_items().iterator_trait().is_some_and(|tr| {
                                                    !self.concrete_local_witness_supported(tr, actual)
                                                }))
                                    } else if tcx.is_lang_item(owner, crate::LangItem::FusedIterator) {
                                        // Fuse uses the default exhaustion behavior
                                        // only when the inner type lacks the marker.
                                        actual.has_non_region_param()
                                            || Function::implied_trait(tcx, id.id, owner, actual)
                                    } else if tcx.lang_items().iterator_trait() == Some(owner) {
                                        let env = ty::TypingEnv::post_analysis(tcx, id.id);
                                        crate::lower::iterator_try_fold_overridden(
                                            self.types.tcx, env, owner, actual,
                                        )
                                    } else {
                                        !self.concrete_local_witness_supported(owner, actual)
                                            && !self.instance_witness_supported(owner, actual)
                                    }
                                })
                            }))
                };
                if unsupported {
                    if std::env::var("BA_DEBUG_LIFTED").is_ok() {
                        let f = &self.functions[&id];
                        eprintln!("cw-fail {:?}: solver={:?} concrete={:?} transitive={:?}",
                            id, f.solver_witnesses, f.concrete_witnesses,
                            transitive.get(&id));
                    }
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

    // A compound trait bound cannot be written in Blood. Re-lower only
    // closed, effect-free call graphs whose trait operations all become
    // explicit parameters. Keep the public generic ABI for direct callers.
    fn component_variant(&mut self, key: Key<'tcx>) {
        let f = &self.functions[&key];
        if f.todo.is_some()
            || f.callables.len() != 1
            || f.projection_sources.len() != 2
            || f.traits.len() != f.projection_sources.len()
            || !f.owned.is_empty()
            || f.shared_view_input.is_some()
            || f.error.is_some()
            || !f.generics.iter().all(|g| g.contains(": Copy"))
        {
            return;
        }
        let (result, lower) = self.lower_body(key, true);
        let Ok(body) = result else { return };
        if lower.request.is_some()
            || !lower.operations.is_empty()
            || !lower.calls.is_empty()
            || !lower.effects.mutable.is_empty()
            || !lower.effects.needs.is_empty()
            || !lower.effects.fails.is_empty()
        {
            return;
        }
        let Some(ops) = lower.component_ops else {
            return;
        };
        // A unary callback can take ownership of the materialized item.
        // In particular its output can contain a field of that item.
        let [read] = ops
            .iter()
            .filter(|op| op.kind == crate::lower::ComponentKind::Read)
            .collect::<Vec<_>>()[..]
        else {
            return;
        };
        let [snapshot] = ops
            .iter()
            .filter(|op| op.kind == crate::lower::ComponentKind::Snapshot)
            .collect::<Vec<_>>()[..]
        else {
            return;
        };
        let generics = self.types.tcx.generics_of(key.id);
        let parameter = |op: &crate::lower::ComponentOp| {
            crate::types::type_param_name(
                generics.param_at(op.index as usize, self.types.tcx).name,
                op.index,
            )
        };
        let input = parameter(read);
        let output = parameter(snapshot);
        let callback = format!("({input}) -> {output}");
        let mut params = f.params.clone();
        let Some((_, ty)) = params.iter_mut().find(|(_, ty)| *ty == callback) else {
            return;
        };
        *ty = format!("(move {input}) -> {output}");
        params.extend(ops.iter().map(|op| op.parameter.clone()));
        let variant = Function {
            name: unique_name(format!("baComponents_{}", f.name), &mut self.global_names),
            generics: f
                .generics
                .iter()
                .map(|g| g.split(" + ").next().unwrap().to_owned())
                .collect(),
            params,
            output: f.output.clone(),
            ..Function::default()
        };
        let f = self.functions.get_mut(&key).unwrap();
        f.component_body = variant.code(self.types.tcx, &body, false, true, None, false);
        f.component_name = variant.name;
        f.component_ops = ops;
    }

    fn body(&self, key: Key<'tcx>) -> (Code, Lower<'_, 'tcx>) {
        self.lower_body(key, false)
    }

    fn lower_body(&self, key: Key<'tcx>, components: bool) -> (Code, Lower<'_, 'tcx>) {
        self.types
            .projections
            .replace(self.functions[&key].projections.clone());
        self.types
            .projection_types
            .replace(self.functions[&key].projection_types.clone());
        let previous_nested = self
            .types
            .nested_projections
            .replace(self.functions[&key].nested_projections.clone());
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
        if !key.id.is_local() {
            let code = lower
                .external_standalone_body()
                .map(|code| lower.wrap_prologue(code));
            self.types
                .projection_substitutions
                .replace(previous_substitutions);
            self.types.nested_projections.replace(previous_nested);
            self.types.typing_env.replace(previous_env);
            return (code, lower);
        }
        if components {
            lower.component_ops = Some(Vec::new());
        }
        let body = self.types.tcx.hir_body_owned_by(key.id.expect_local());
        let dispatch_only = self.functions[&key].repeated_bound;
        let mut code = (if let Err(reason) = lower.prepare_tree_fields(body) {
            lower.fatal = true;
            Err(reason)
        } else if dispatch_only {
            Err(REPEATED_BOUND.into())
        } else if let Some(drain) = lower.drain_body() {
            Ok(drain)
        } else if self.functions[&key].state_input || self.functions[&key].state_output {
            lower.state_loan_body(body)
        } else if let Some(fold) = &self.functions[&key].entry_fold {
            Ok(fold.render())
        } else if let Some(fold) = &self.functions[&key].group_fold {
            Ok(fold.render())
        } else if let Some(path) = &self.functions[&key].reference_field {
            Ok(format!("{{\n    this.{path}[..1]\n}}"))
        } else if self.functions[&key].display_fmt {
            lower.fmt_root(body.value)
        } else if let Some(mode) = self.functions[&key].format_object {
            lower.format_object_body(body, mode)
        } else if let Some(value) = &self.functions[&key].static_object {
            Ok(value.clone())
        } else if let Some(tag) = self.functions[&key].any_type_id {
            Ok(format!(
                "{{\n    BaAnyRef {{ object: this, tag: ({}u64, {}u64) }}\n}}",
                tag as u64,
                tag >> 64
            ))
        } else if let Some(loan) = &self.functions[&key].rc_loan {
            lower.rc_loan_body(body, loan)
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
                        | LoanProjectionKind::EnumVariantIndexed(..)
                        | LoanProjectionKind::EnumVariantKeyed(..)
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
        if code.is_ok() && !lower.valid_chain_uses(body) {
            code = Err("unproven access to owned chain".into());
            lower.fatal = true;
        }
        self.types.nested_projections.replace(previous_nested);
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

fn trait_type_parameters(types: &Types<'_>, id: DefId) -> Vec<String> {
    if !types.encodes_trait_type_parameters(id) {
        return Vec::new();
    }
    types.tcx.generics_of(id)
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

fn synthesized_iterator_reduction<'tcx>(
    tcx: TyCtxt<'tcx>,
    program: &Program<'tcx>,
    operation: &Operation<'tcx>,
    imp: DefId,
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
    if !folding && !matches!(method_name.as_str(), "all" | "any") {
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
    if inputs.len() != operation.arg_count || inputs.len() != if folding { 3 } else { 2 } {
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
    let callback_index = if folding { 2 } else { 1 };
    let (callback_inputs, callback_result) =
        function_type_parts(&concrete_inputs[callback_index].2)?;
    let input_name = if folding { "baInput" } else { "arg0" };
    let step_call = format!("move {}(mut {input_name})", step.name);
    let mut lines = Vec::new();
    if folding {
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

fn synthesized_into_implementations<'tcx>(
    tcx: TyCtxt<'tcx>,
    program: &Program<'tcx>,
    trait_name: &str,
    into: DefId,
    operations: &BTreeMap<String, Operation<'tcx>>,
) -> Vec<String> {
    let Some(from_trait) = tcx.get_diagnostic_item(rustc_span::sym::From) else {
        return Vec::new();
    };
    struct Conversion {
        method: DefId,
        source_name: String,
        target_name: String,
        contains_reference: bool,
        erasure_decided_late: bool,
    }
    let mut conversions = Vec::new();
    let mut consider = |imp: DefId, method_name: &str, source: Ty<'tcx>, target: Ty<'tcx>| {
        // Into consumes the source object itself. A Rust reference source is
        // Copy and does not transfer ownership of its referent, but Blood
        // erases that distinction, so an automatic witness for it could make
        // a shared source look consumed.
        if !imp.is_local() || source.has_non_region_param() || target.has_non_region_param() {
            return;
        }
        let (Ok(source_name), Ok(target_name)) =
            (program.types.blood(source), program.types.blood(target))
        else {
            return;
        };
        let Some(method) = tcx
            .associated_items(imp)
            .in_definition_order()
            .find(|item| item.name().as_str() == method_name)
            .map(|item| item.def_id)
        else {
            return;
        };
        conversions.push(Conversion {
            method,
            source_name,
            target_name,
            contains_reference: [source, target].iter().any(|part| {
                part.walk().any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))
            }),
            erasure_decided_late: crate::types::cow_str(tcx, source)
                || crate::types::cow_byte_slice(tcx, source),
        });
    };
    for imp in tcx.all_impls(from_trait) {
        let tref = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization();
        if tref.has_non_region_param() {
            continue;
        }
        let pair: Vec<_> = tref.args.types().collect();
        if pair.len() == 2 {
            consider(imp, "from", pair[1], pair[0]);
        }
    }
    for imp in tcx.all_impls(into) {
        let tref = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization();
        if tref.has_non_region_param() {
            continue;
        }
        let pair: Vec<_> = tref.args.types().collect();
        if pair.len() == 2 {
            consider(imp, "into", pair[0], pair[1]);
        }
    }
    // Blood's coherence check treats two impls with the same Self type as
    // overlapping even when the target type parameter differs. Rust can
    // select either target from type inference, so emitting only one of such
    // a pair would choose a conversion the caller did not necessarily mean.
    let mut counts = HashMap::<String, usize>::new();
    for conversion in &conversions {
        *counts.entry(conversion.source_name.clone()).or_default() += 1;
    }
    conversions.retain(|conversion| counts[&conversion.source_name] == 1);
    conversions.sort_by_key(|conversion| {
        (conversion.source_name.clone(), conversion.target_name.clone())
    });
    let mut definitions = Vec::new();
    for conversion in conversions {
        // Cow inputs may be erased to plain text/bytes in the public
        // signature when their variant is unobserved. That decision is made
        // during final signature emission after callers are known, so this
        // earlier witness pass cannot yet know the exact parameter type.
        if conversion.contains_reference || conversion.erasure_decided_late {
            continue;
        }
        let key = Key::original(conversion.method);
        let Some(function) = program.functions.get(&key) else {
            continue;
        };
        if function.todo.is_some()
            || !function.effects.mutable.is_empty()
            || !function.effects.needs.is_empty()
            || !function.effects.fails.is_empty()
            || function.error.is_some()
            || function.output != conversion.target_name
            || function.params.len() != 1
            || function.params[0].1 != conversion.source_name
        {
            continue;
        }
        let mut methods = Vec::new();
        let mut supported = true;
        for operation in operations.values() {
            if operation.constant
                || operation.projection.is_some()
                || operation.arg_count != 1
                || operation.fallible
                || operation.error_value
                || !function.supports_operation(operation)
            {
                supported = false;
                break;
            }
            let Some(inputs) = operation_input_parts(&operation.declaration) else {
                supported = false;
                break;
            };
            if inputs.len() != 1 {
                supported = false;
                break;
            }
            // Into has one type parameter named T in all supported Rust
            // toolchains; using the trait generic's own name keeps this a
            // type substitution rather than a conversion-specific shape.
            let formal = tcx
                .generics_of(into)
                .own_params
                .iter()
                .find(|param| param.name != rustc_span::kw::SelfUpper)
                .map(|param| ident(param.name));
            let Some(formal) = formal else {
                supported = false;
                break;
            };
            let result = replace_type_tokens(
                &operation.result,
                &[(formal.clone(), conversion.target_name.clone())],
            );
            let input = replace_type_tokens(
                &inputs[0].1,
                &[
                    (formal, conversion.target_name.clone()),
                    ("Self".into(), conversion.source_name.clone()),
                ],
            );
            if input != conversion.source_name || result != conversion.target_name {
                supported = false;
                break;
            }
            let mode = inputs[0].0;
            let forward = if function.owned.contains(&0) {
                "move arg0"
            } else {
                "arg0"
            };
            methods.push(format!(
                "fn {}({mode}arg0: {}) -> {} {{ {}({forward}) }}",
                operation.name, conversion.source_name, conversion.target_name, function.name
            ));
        }
        if !supported || methods.len() != operations.len() {
            continue;
        }
        definitions.push(format!(
            "impl {trait_name}<{}> for {} {{\n    {}\n}}",
            conversion.target_name,
            conversion.source_name,
            methods.join("\n    ")
        ));
    }
    definitions
}

fn synthesized_blanket_into_iterators<'tcx>(
    tcx: TyCtxt<'tcx>,
    program: &Program<'tcx>,
    trait_name: &str,
    into_iterator: DefId,
    operations: &BTreeMap<String, Operation<'tcx>>,
) -> Vec<String> {
    if !operations.values().any(|operation| {
        tcx.trait_of_assoc(operation.method) == Some(into_iterator)
            && tcx.item_name(operation.method).as_str() == "into_iter"
    }) || !operations.values().any(|operation| operation.name == "into_iter_next")
    {
        return Vec::new();
    }
    let Some(iterator_trait) = tcx.lang_items().iterator_trait() else {
        return Vec::new();
    };
    let Some(next) = tcx
        .associated_items(iterator_trait)
        .in_definition_order()
        .find(|item| item.name().as_str() == "next")
        .map(|item| item.def_id)
    else {
        return Vec::new();
    };
    let Some(item_assoc) = tcx
        .associated_items(iterator_trait)
        .in_definition_order()
        .find(|item| item.name().as_str() == "Item")
        .map(|item| item.def_id)
    else {
        return Vec::new();
    };
    let requires_fold = operations.values().any(|op| {
        tcx.trait_of_assoc(op.method) == Some(iterator_trait)
            && tcx.item_name(op.method).as_str() == "fold"
    });
    if operations.len() != 2 && !requires_fold {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for imp in tcx.all_impls(iterator_trait) {
        if !imp.is_local() {
            continue;
        }
        let implementor_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
        if implementor_ty.has_non_region_param()
            || !matches!(implementor_ty.kind(), ty::Adt(def, _) if def.did().is_local())
        {
            continue;
        }
        // Consuming an erased mutable loan would reduce a copy of the
        // referent, losing the cursor updates visible to its owner.
        if requires_fold && crate::types::loan_wrapper_inner(tcx, implementor_ty).is_some() {
            continue;
        }
        let Ok(implementor) = program.types.blood(implementor_ty) else {
            continue;
        };
        let implemented = tcx.impl_item_implementor_ids(imp);
        // This composite witness is a next-loop. Any overridden provided
        // Iterator method may have effects or change the actual map/collect
        // chain, so only implementations that override nothing but the
        // required next method are exact.
        if tcx
            .associated_items(iterator_trait)
            .in_definition_order()
            .any(|item| {
                item.is_fn() && item.def_id != next && implemented.contains_key(&item.def_id)
            })
        {
            continue;
        }
        let Some(next_impl) = implemented.get(&next).copied() else {
            continue;
        };
        let key = Key::original(next_impl);
        let Some(function) = program.functions.get(&key) else {
            continue;
        };
        let Some(item_ty) = implemented_type(tcx, implementor_ty, item_assoc) else {
            continue;
        };
        let Ok(item) = program.types.blood(item_ty) else {
            continue;
        };
        if function.todo.is_some()
            || !function.effects.needs.is_empty()
            || !function.effects.fails.is_empty()
            || function.error.is_some()
            || function.params.len() != 1
            || !function.effects.mutable.contains(&0)
            || function.output != format!("Option<{item}>")
        {
            continue;
        }
        rows.push((implementor, item, function.name.clone(), imp));
    }
    let mut counts = HashMap::<String, usize>::new();
    for (implementor, _, _, _) in &rows {
        *counts.entry(implementor.clone()).or_default() += 1;
    }
    rows.retain(|(implementor, _, _, _)| counts[implementor] == 1);
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut definitions = Vec::new();
    for (implementor, item, next_name, imp) in rows {
        let replacements = [
            ("Self".into(), implementor.clone()),
            ("Self_Item".into(), item.clone()),
            ("Self_IntoIter".into(), implementor.clone()),
        ];
        let mut methods = Vec::new();
        let mut supported = true;
        for operation in operations.values() {
            if tcx.trait_of_assoc(operation.method) == Some(iterator_trait)
                && tcx.item_name(operation.method).as_str() == "fold"
            {
                // The blanket impl has IntoIter = Self. Use the same
                // checked default fold as a direct Iterator witness.
                let reduction = Operation { owner: iterator_trait, ..operation.clone() };
                let Some(method) = synthesized_iterator_reduction(
                    tcx,
                    program,
                    &reduction,
                    imp,
                    &implementor,
                    &[item_assoc],
                    std::slice::from_ref(&item),
                    &[("Self_IntoIter".into(), implementor.clone())],
                ) else {
                    supported = false;
                    break;
                };
                methods.push(method);
                continue;
            }
            let Some(inputs) = operation_input_parts(&operation.declaration) else {
                supported = false;
                break;
            };
            if inputs.len() != 1 {
                supported = false;
                break;
            }
            let input = replace_type_tokens(&inputs[0].1, &replacements);
            let result = replace_type_tokens(&operation.result, &replacements);
            if input != implementor {
                supported = false;
                break;
            }
            let mode = inputs[0].0;
            if tcx.trait_of_assoc(operation.method) == Some(into_iterator)
                && tcx.item_name(operation.method).as_str() == "into_iter"
            {
                if result != implementor {
                    supported = false;
                    break;
                }
                methods.push(format!(
                    "fn {}({mode}arg0: {implementor}) -> {implementor} {{ arg0 }}",
                    operation.name
                ));
            } else if operation.name == "into_iter_next" {
                if result != format!("Option<{item}>") {
                    supported = false;
                    break;
                }
                methods.push(format!(
                    "fn {}({mode}arg0: {implementor}) -> {result} {{ {next_name}(mut arg0) }}",
                    operation.name
                ));
            } else {
                supported = false;
                break;
            }
        }
        if supported && methods.len() == operations.len() {
            definitions.push(format!(
                "impl {trait_name}<{item}, {implementor}> for {implementor} {{\n    {}\n}}",
                methods.join("\n    ")
            ));
        }
    }
    definitions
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
    let item = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)?;
    let item_ty = projection_name(tcx, "Self", item);
    let symbolic_callback = format!("({item_mode}{item_ty}) -> bool");
    // `Iterator::all` and `Iterator::any` are trait rows shared by every
    // implementor. Even when one caller equates Item with a concrete type,
    // the predicate ABI belongs to the trait and must use Self::Item.
    let declaration = operation
        .declaration
        .replacen(&inputs[1].2, &symbolic_callback, 1);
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
        declaration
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
    let (item_mode, concrete_item_ty) = &callback_inputs[0];
    if operation.result != format!("Option<{concrete_item_ty}>") {
        return None;
    }
    let item = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)?;
    let item_ty = projection_name(tcx, "Self", item);
    let symbolic_callback = format!("({item_mode}{item_ty}) -> bool");
    let symbolic_result = format!("Option<{item_ty}>");
    let declaration = operation
        .declaration
        .replacen(&inputs[1].2, &symbolic_callback, 1)
        .replacen(
            &format!("-> {}", operation.result),
            &format!("-> {symbolic_result}"),
            1,
        );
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
        declaration, symbolic_result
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

pub(crate) fn ordering_expression(x: &str, y: &str, order: &str) -> String {
    format!("if {x} < {y} {{ {order}.Less }} else if {x} > {y} {{ {order}.Greater }} else {{ {order}.Equal }}")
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
        array_views: 0,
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

fn is_builtin_service(name: &str) -> bool {
    matches!(
        name,
        "BaClock" | "BaStdout" | "BaStderr" | "BaPathMetadata" | "BaFileRead"
            | "BaDirectoryCreate" | "BaFileWrite" | "BaPathRemove" | "BaPathRename"
            | "BaFileCopy"
    )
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

// The type can come from the impl of a supertrait, as MinInt::Unsigned does
// for Int.
pub(crate) fn implemented_type<'tcx>(
    tcx: TyCtxt<'tcx>,
    implementor: Ty<'tcx>,
    item: DefId,
) -> Option<Ty<'tcx>> {
    // Projection args must be exactly the implementor alone. A GAT carries
    // additional lifetime/type/const arguments; even when rustc accepts the
    // count check, constructing the projection without those arguments can
    // ICE. Ordinary associated types have no own parameters.
    if !tcx.generics_of(item).own_params.is_empty() || implementor.has_non_region_param() {
        return None;
    }
    // The projection args are the implementor for Self plus an erased
    // lifetime for every lifetime parameter of the trait; type or const
    // parameters beyond Self cannot be supplied here, because the associated
    // type could depend on them.
    let mut args = Vec::new();
    let item_generics = tcx.generics_of(item);
    let item_params: Vec<_> = (0..item_generics.count())
        .map(|i| item_generics.param_at(i, tcx))
        .collect();
    for param in &item_params {
        match &param.kind {
            ty::GenericParamDefKind::Type { .. } if param.name == rustc_span::kw::SelfUpper => {
                args.push(implementor.into());
            }
            ty::GenericParamDefKind::Lifetime => {
                args.push(tcx.lifetimes.re_erased.into());
            }
            _ => return None,
        }
    }
    let projection = Ty::new_projection(tcx, ty::IsRigid::No, item, tcx.mk_args(&args));
    tcx.try_normalize_erasing_regions(
        ty::TypingEnv::fully_monomorphized(),
        ty::Unnormalized::new_wip(projection),
    )
    .ok()
    .filter(|ty| !ty.has_aliases())
}

// The parametric counterpart of `implemented_type` for a local impl whose
// type arguments are exactly its own parameters in order: the associated
// type implementation is read directly from the impl item, keeping the impl
// parameters in place. Anything more elaborate (GATs, projections over the
// parameters) is rejected.
pub(crate) fn parametric_implemented_type<'tcx>(
    tcx: TyCtxt<'tcx>,
    imp: DefId,
    item: DefId,
) -> Option<Ty<'tcx>> {
    if !tcx.generics_of(item).own_params.is_empty() {
        return None;
    }
    let implemented = tcx.impl_item_implementor_ids(imp).get(&item)?;
    let assoc = tcx.opt_associated_item(*implemented)?;
    if !assoc.is_type() {
        return None;
    }
    Some(
        tcx.type_of(assoc.def_id)
            .instantiate_identity()
            .skip_normalization(),
    )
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
    fuse: &str,
    operations: &BTreeMap<String, Operation<'tcx>>,
) -> Option<String> {
    let clone = trait_name(tcx, tcx.lang_items().clone_trait()?);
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
                "item_clone" => format!("fn item_clone(arg0: I_Item) -> I_Item {{
    {clone}.clone_op(arg0)
}}"),
                "item_cmp" => format!(
                    "fn item_cmp(arg0: I_Item, arg1: I_Item) -> Ext_std__cmp__Ordering {{
    {name}.item_cmp<I>(arg0, arg1)
}}"
                ),
                "item_eq" => format!(
                    "fn item_eq(arg0: I_Item, arg1: I_Item) -> bool {{
    {name}.item_eq<I>(arg0, arg1)
}}"
                ),
                "item_ne" => format!(
                    "fn item_ne(arg0: I_Item, arg1: I_Item) -> bool {{
    {name}.item_ne<I>(arg0, arg1)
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
                "fuse" => format!("fn fuse(move arg0: Self) -> {fuse}<Self> {{
    {fuse}<Self> {{ iter: .Some(arg0) }}
}}"),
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
        format!("I_Item: {clone}")
    } else {
        "I_Item".to_owned()
    };
    Some(format!(
        "impl<{item_param}, I: {name}<I_Item>> {name}<I_Item> for {fuse}<I> {{
    {}
}}",
        methods.join("\n    ")
    ))
}

// Cloning Fuse clones the live inner iterator when one remains. A fused-out
// adapter stays fused out.
fn fuse_clone_implementation(
    name: &str,
    fuse: &str,
    operations: &BTreeMap<String, Operation>,
) -> Option<String> {
    let mut methods = Vec::<String>::new();
    for operation in operations.values() {
        let method = match operation.name.as_str() {
            "clone_op" => format!("fn clone_op(arg0: Self) -> Self {{
    {fuse}<I> {{
        iter: match arg0.iter {{
            .Some(inner) => .Some({name}.clone_op(inner)),
            .None => .None,
        }},
    }}
}}"),
            // Fuse derives Clone and inherits Clone::clone_from, which
            // assigns a fresh clone even when both iterators are live.
            "clone_from" if operations.contains_key("clone_op") =>
                format!("fn clone_from(mut arg0: Self, arg1: Self) -> () {{
    arg0 = {name}.clone_op(arg1)
}}"),
            _ => return None,
        };
        methods.push(method);
    }
    Some(format!(
        "impl<I: {name}> {name} for {fuse}<I> {{
    {}
}}",
        methods.join("\n    ")
    ))
}

// Vec<T>::clone clones elements in forward order into a fresh vector.
// clone_from reuses the overlapping slots. Rust dispatches clone_from for
// that prefix and clone for the tail, observable for custom Clone methods.
fn vec_clone_implementation(
    trait_name: &str,
    operations: &BTreeMap<String, Operation>,
) -> Option<String> {
    let mut methods = Vec::<String>::new();
    for operation in operations.values() {
        let method = match operation.name.as_str() {
            "clone_op" => format!("fn clone_op(arg0: Self) -> Self {{
    let source: [T] = arg0
    let out: Vec<T> = []
    for index in 0u64..source.len() {{ out.push({trait_name}.clone_op(source[index])) }}
    out
}}"),
            "clone_from" if operations.contains_key("clone_op") => format!("fn clone_from(mut arg0: Self, arg1: Self) -> () {{
    let source: [T] = arg1
    if arg0.len() > source.len() {{ arg0.truncate(source.len()) }}
    let common = arg0.len()
    for index in 0u64..common {{
        {trait_name}.clone_from(mut arg0[index], source[index])
    }}
    for index in common..source.len() {{
        arg0.push({trait_name}.clone_op(source[index]))
    }}
}}"),
            _ => return None,
        };
        methods.push(method);
    }
    Some(format!(
        "impl<T: {trait_name}> {trait_name} for Vec<T> {{
    {}
}}",
        methods.join("\n    ")
    ))
}

const LIBM_UNARY: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "exp", "exp2", "log",
    "log2", "log10",
];
const LIBM_BINARY: &[&str] = &["atan2", "fmod", "hypot", "pow"];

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
        parameterized_traits: Default::default(),
        vector_trees: HashMap::new(),
        tcx,
        owned_chains: HashMap::new(),
        views: HashMap::new(),
        enum_views: HashMap::new(),
        imported_crates: HashSet::new(),
        imported_functions: HashSet::new(),
        names: HashMap::new(),
        helpers: Default::default(),
        witness_declarations: Default::default(),
        opaque_error_payloads: Default::default(),
        io_error_used: false.into(),
        cow_str_used: false.into(),
        fmt_radix_used: false.into(),
        fmt_arguments_used: false.into(),
        panic_location_used: false.into(),
        cow_bytes_used: false.into(),
        projections: Default::default(),
        projection_types: Default::default(),
        nested_projections: Default::default(),
        projection_substitutions: Default::default(),
        typing_env: std::cell::RefCell::new(None),
        external_definitions: Default::default(),
        external_validating: Default::default(),
        implementations: HashMap::new(),
        global_objects: HashMap::new(),
        trait_implementations: HashMap::new(),
        all_trait_impls: HashMap::new(),
        unsafe_outparams: HashMap::new(),
    };
    let mut functions = HashMap::new();
    if let Some(workspace) = workspace {
        workspace.import(tcx, &mut types, &mut functions);
    }
    let body_owners: Vec<_> = tcx.hir_body_owners().map(|id| id.to_def_id()).collect();
    let ids: Vec<_> = body_owners
        .iter()
        .copied()
        .filter(|&id| {
            matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn)
                && (!tcx
                    .impl_of_assoc(id)
                    .is_some_and(|imp| tcx.is_automatically_derived(imp))
                    // Derived Debug and PartialEq expansions have dedicated
                    // lowering support; other derives stay excluded.
                    || tcx.impl_of_assoc(id).is_some_and(|imp| {
                        tcx.is_automatically_derived(imp) && {
                            let tr = tcx
                                .impl_trait_ref(imp)
                                .instantiate_identity()
                                .skip_normalization()
                                .def_id;
                            tcx.is_diagnostic_item(rustc_span::sym::Debug, tr)
                                || tcx.is_lang_item(tr, crate::LangItem::PartialEq)
                        }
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
                // A handwritten Clone implementation is user behavior, not a
                // structural copy. Register concrete local implementors so a
                // Clone witness can forward to the actual method body.
                if tcx.is_lang_item(tr.def_id, crate::LangItem::Clone)
                    && !tcx.is_automatically_derived(id)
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
                let concrete_local_iterator = (std_iterator
                    || Some(tr.def_id) == crate::types::exact_size_iterator(tcx)
                    || tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tr.def_id))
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
    types.collect_global_objects(&body_owners);
    for &id in &data {
        if let Some(chain) = types.owned_chain(id) {
            types.owned_chains.insert(id, chain);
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
            let trait_impl = matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: true })
                .then(|| {
                    tcx.impl_trait_ref(imp)
                        .instantiate_identity()
                        .skip_normalization()
                        .def_id
                });
            let debug_impl = trait_impl
                .is_some_and(|tr| tcx.is_diagnostic_item(rustc_span::sym::Debug, tr));
            let derived_eq_impl = trait_impl
                .filter(|tr| tcx.is_lang_item(*tr, crate::LangItem::PartialEq))
                .is_some_and(|tr| builtin_derived_impl(tcx, imp, tr, rustc_span::sym::PartialEq));
            if debug_impl {
                format!("{stem}_debug")
            } else if derived_eq_impl {
                // Derived implementations are support code, not inventory.
                // Keep the names of handwritten impls stable when a derive
                // becomes representable.
                format!("{stem}_derived")
            } else {
                stem
            }
        } else {
            base
        };
        // Reserve the prefixes used by generated declarations.
        let base = if is_builtin_service(&base)
            || matches!(base.as_str(), "BaDuration" | "BaDurationError")
            || ["BaError", "BaOpaque", "BaTrait_", "BaConst_", "BaMarker_", "BaVariant_"]
            .iter()
            .any(|prefix| base.starts_with(prefix))
        {
            format!("rust_{base}")
        } else {
            base
        };
        types.names.insert(id, unique_name(base, &mut used));
    }
    for &id in &data {
        if let Some(tree) = types.vector_tree(id, |name| unique_name(name, &mut used)) {
            types.vector_trees.insert(id, tree);
        }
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
    for id in data {
        let text = types.declaration(id).unwrap();
        if !text.is_empty() {
            definitions.push(text);
            if let Some(tree) = types.vector_trees.get(&id) {
                definitions.push(tree.conversions(&types.names[&id]));
            }
        }
    }
    types.prepare_views(pruned_structs, &ids, |name| unique_name(name, &mut used));
    let mut errors = BTreeMap::new();
    let needed_trait_map = needed_trait_uses(&types, &ids);
    let empty_traits = TraitUses::default();
    let required_traits = |id: DefId| needed_trait_map.get(&id).unwrap_or(&empty_traits);
    types.unsafe_outparams = unsafe_outparams::proven(tcx, &body_owners);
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
        failed_instances: std::cell::RefCell::new(HashSet::new()),
        lifted_instantiations: std::cell::RefCell::new(HashMap::new()),
        lifted_bound_seeds: std::cell::RefCell::new(HashMap::new()),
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
    for &id in &ids {
        program.component_variant(id);
    }
    // A concrete body may request further instances. Insert signatures
    // before visiting their bodies so recursion reuses the same node.
    // Limit chains of newly requested instances, never the number of
    // independent lengths that can specialize the same function.
    let mut depths = vec![0usize; ids.len()];
    let mut cursor = 0;
    // Blood cannot declare a generic method on a witness. Carry its
    // substitution through the same edges as rustc traits.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Witness {
        Trait(DefId),
        Method(rustc_span::Symbol),
    }
    type Requirement<'tcx> = (Witness, ty::GenericArgsRef<'tcx>);
    let mut seed_map: HashMap<Key, Vec<Requirement<'_>>> = HashMap::new();
    // Instance key -> bodies whose lowering requested it. When the instance
    // rendering fails the key is removed and exactly these dependents are
    // lowered again so their pre-existing fallbacks apply.
    let mut requesters: HashMap<Key, Vec<Key>> = HashMap::new();
    let mut hidden_format_traits = HashSet::new();
    let mut owned_slice_users = HashSet::new();
    let mut edge_list: Vec<(Key, Key, ty::GenericArgsRef<'_>)> = Vec::new();
    let mut composite_edge_list: Vec<(Key, Key, ty::GenericArgsRef<'_>)> = Vec::new();
    let mut fused_items = Vec::new();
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
            if program.failed_instances.borrow().contains(&key) {
                // Stable negative decision: never seed again. The body keeps
                // its failure from this pass.
                cursor += 1;
                continue;
            }
            requesters.entry(key).or_default().push(id);
            let mut stem = program
                .types
                .names
                .get(&key.id)
                .cloned()
                .unwrap_or_else(|| program.types.external_name(key.id));
            if let Some(args) = key.args {
                let suffix = args
                    .iter()
                    .filter(|arg| arg.as_region().is_none())
                    .map(|arg| arg.to_string())
                    .collect::<Vec<_>>()
                    .join("_");
                let suffix = suffix.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
                stem = format!("{stem}__{suffix}");
            }
            if key.array_views != 0 {
                let indexes: Vec<_> = (0..64)
                    .filter(|index| key.array_view(*index))
                    .map(|index| index.to_string())
                    .collect();
                stem = format!("{stem}__baArrayMut{}", indexes.join("_"));
            }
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
            if f.todo.is_some()
                && f.todo.as_deref() != Some("specialization recursion limit")
                && !key.id.is_local()
            {
                // The signature itself is not representable, so no pass can
                // ever render this instance. Mark the stable negative
                // decision now: the very next lowering already treats the
                // key as absent and no caller can ever capture it.
                program.failed_instances.borrow_mut().insert(key);
            }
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
        let fused_iterator_params: Vec<_> = lower
            .fused_iterator_params
            .borrow()
            .iter()
            .map(|&index| {
                let clone = tcx.lang_items().clone_trait().expect("Clone is a lang item");
                (index, lower.caller_param_has_trait(index, clone))
            })
            .collect();
        let propagated_refs: Vec<ty::TraitRef<'_>> = lower.propagated_refs.borrow().clone();
        let propagation_edges: Vec<(DefId, ty::GenericArgsRef<'_>)> =
            lower.propagation_edges.borrow().clone();
        let propagation_key_edges: Vec<(Key, ty::GenericArgsRef<'_>)> =
            lower.propagation_key_edges.borrow().clone();
        let seeds = seed_map.entry(id).or_default();
        if body.is_ok() {
            hidden_format_traits.extend(lower.hidden_format_traits);
        }
        seeds.extend(propagated_refs.into_iter().map(|r| (Witness::Trait(r.def_id), r.args)));
        seeds.extend(
            lower.method_witnesses.into_iter().map(|(name, args)| (Witness::Method(name), args)),
        );
        for (target, args) in propagation_edges {
            edge_list.push((id, Key::original(target), args));
        }
        for (target, args) in propagation_key_edges {
            composite_edge_list.push((id, target, args));
        }
        let (effects, calls, operations, concrete_witnesses) = (
            lower.effects,
            lower.calls,
            lower.operations,
            lower.concrete_witnesses,
        );
        let solver_witnesses = lower.solver_witnesses.into_inner();
        let methods = lower.state_methods;
        let loan_operations = lower.loan_operations;
        let component_calls = lower.component_calls;
        let owned_slice_bounds = lower.owned_slice_bounds;
        let f = program.functions.get_mut(&id).unwrap();
        f.state_methods = methods;
        f.loan_operations = loan_operations;
        f.component_calls = component_calls;
        for (owner, bound) in owned_slice_bounds {
            ensure_generic_bound(&mut f.generics, &owner, &bound);
            owned_slice_users.insert(id);
        }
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
            for (index, cloneable) in fused_iterator_params {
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
                if cloneable {
                    ensure_generic_bound(&mut f.generics, &owner, &clone_name);
                }
                ensure_generic_bound(
                    &mut f.generics,
                    &owner,
                    &format!("{iterator_name}<{item_argument}>"),
                );
                if item_argument == item_name {
                    fused_items.push((id, item_name));
                }
            }
        }
        f.operations = operations;
        f.concrete_witnesses = concrete_witnesses;
        f.solver_witnesses = solver_witnesses;
        f.todo = if projection_trait_conflict {
            Some("projected trait witness equality".into())
        } else {
            body.err()
        };
        f.effects = effects;
        f.calls = calls;
        let failed_requested_instance = f.todo.is_some()
            && !id.id.is_local()
            && requesters.contains_key(&id);
        let depth = depths[cursor];
        if failed_requested_instance {
            // The standalone instance cannot render. Its mere presence
            // captures resolution ahead of the inlining and iterator paths
            // that served these callers before, so remove it entirely, record
            // the stable negative decision and lower every dependent again:
            // callers whose fallback was valid recover, the rest fail again
            // without re-seeding. Direct and mutual recursion terminate
            // because the negative set grows monotonically.
            program.failed_instances.borrow_mut().insert(id);
            let mut requeue: Vec<Key> = requesters.remove(&id).unwrap_or_default();
            for (&key, function) in program.functions.iter() {
                if key != id
                    && function.calls.iter().any(|call| call.target == id)
                    && !requeue.contains(&key)
                {
                    requeue.push(key);
                }
            }
            for key in requeue {
                if key == id {
                    continue;
                }
                if let Some(requester) = program.functions.get_mut(&key) {
                    requester.todo = None;
                }
                ids.push(key);
                depths.push(depth);
            }
        }
        cursor += 1;
        // Exact witness needs seed external impl methods: when the solver
        // proved a forwarding for an implementor whose selected impl is
        // external, the witness can only be emitted if the impl's methods
        // for that very trait translate as standalone machine bodies. Seed
        // exactly those, once; methods that fail become TODOs and only
        // matter when an exercised operation actually needs them.
        let mut seeds = Vec::new();
        let mut instance_seeds = Vec::new();
        for scanned in program.functions.values() {
            // A concrete witness requirement needs the impl methods at the
            // exact instantiation: nothing else seeds them when the chain
            // dispatches through generic forwarders.
            for &(tr, actual) in &scanned.concrete_witnesses {
                if actual.has_non_region_param() {
                    continue;
                }
                let Some(imp) = program.selected_parametric_impl(tr, actual) else {
                    continue;
                };
                if imp.is_local() {
                    continue;
                }
                for operation in program.exercised_operations(tr).values() {
                    // Constants and projected operations have no method
                    // body to seed, exactly like the witness row builder
                    // refuses them.
                    if operation.constant || operation.projection.is_some() {
                        continue;
                    }
                    let Some((method, erased)) =
                        program.instance_method_key(imp, actual, operation)
                    else {
                        continue;
                    };
                    let key = Key {
                        id: method,
                        args: Some(erased),
                        array_views: 0,
                    };
                    if !program.functions.contains_key(&key) && !instance_seeds.contains(&key) {
                        instance_seeds.push(key);
                    }
                }
            }
            for &(tr, arg) in &scanned.solver_witnesses {
                let Some(imp) = program.selected_parametric_impl(tr, arg) else {
                    continue;
                };
                if imp.is_local() {
                    continue;
                }
                // Seed exactly the methods the exercised operations forward
                // to - nothing more. An operation with no caller never
                // reaches the witness, so its impl method stays untranslated
                // and unemitted.
                let implementors = tcx.impl_item_implementor_ids(imp);
                for operation in program.exercised_operations(tr).values() {
                    let Some(&method) = implementors.get(&operation.method) else {
                        continue;
                    };
                    let key = Key::original(method);
                    if !program.functions.contains_key(&key) && !seeds.contains(&key) {
                        seeds.push(key);
                    }
                }
            }
        }
        for key in seeds.into_iter().chain(instance_seeds) {
            // External methods have no entry in the local name registry;
            // derive the same receiver_method stem the registry uses.
            let stem = if let Some(registered) = program.types.names.get(&key.id) {
                registered.clone()
            } else {
                let base = tcx.item_name(key.id).to_string();
                let stem = if let Some(imp) = tcx.impl_of_assoc(key.id) {
                    let receiver = tcx.type_of(imp).instantiate_identity().skip_normalization();
                    format!(
                        "{}_{}",
                        receiver
                            .to_string()
                            .replace(|c: char| !c.is_ascii_alphanumeric(), "_"),
                        base.trim_start_matches("r#")
                    )
                } else {
                    base
                };
                stem.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
            };
            let mut f = Function {
                name: unique_name(stem, &mut program.global_names),
                ..Function::default()
            };
            f.todo = f
                .signature(&program.types, key, &mut errors, required_traits(key.id))
                .err();
            program.functions.insert(key, f);
            depths.push(0);
            ids.push(key);
        }
    }

    // Failed external instances are absent for resolution but were carried
    // as TODO entries through the worklist so dependent bookkeeping stayed
    // consistent. Before the cross-function passes, drop them everywhere at
    // once: no caller admits them any more, so no edge or seed can refer to
    // them meaningfully.
    {
        // Requeued keys were appended while their original worklist entry is
        // still present; emit every key once.
        let mut seen = HashSet::new();
        ids.retain(|key| seen.insert(*key));
        let failed = program.failed_instances.borrow();
        if !failed.is_empty() {
            ids.retain(|key| !failed.contains(key));
            seed_map.retain(|key, _| !failed.contains(key));
            edge_list.retain(|(caller, callee, _)| {
                !failed.contains(caller) && !failed.contains(callee)
            });
            composite_edge_list.retain(|(caller, callee, _)| {
                !failed.contains(caller) && !failed.contains(callee)
            });
            fused_items.retain(|(key, _)| !failed.contains(key));
            owned_slice_users.retain(|key| !failed.contains(key));
            program.functions.retain(|key, _| !failed.contains(key));
        }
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
    let mut requirements: HashMap<Key, Vec<Requirement<'_>>> = HashMap::new();
    for (key, refs) in seed_map {
        let entry = requirements.entry(key).or_default();
        for reference in refs {
            if !entry.contains(&reference) {
                entry.push(reference);
            }
        }
    }
    // Acyclic forwarding can take one pass per edge in reverse order.
    // A mutually recursive call can instead grow the substitution on
    // every pass (I, &mut I, &mut &mut I, ...). Keep the existing budget
    // for cycles, and reject only callers still acquiring new requirements.
    let mut unwritable: HashSet<Key> = HashSet::new();
    let mut debug_floats = HashSet::new();
    let mut concrete_witnesses: HashMap<Key, Vec<(DefId, Ty)>> = HashMap::new();
    let limit = edge_list.len().max(64);
    for round in 0..=limit {
        let mut changed = false;
        for (caller, callee, args) in &edge_list {
            if program.functions[caller].todo.is_some() || program.functions[callee].todo.is_some() {
                continue;
            }
            let Some(callee_requirements) = requirements.get(callee).cloned() else {
                continue;
            };
            for (kind, requirement) in callee_requirements {
                // Ordering checks record the generic definition even when
                // the call selected a concrete body. Only that body decides
                // how the method is dispatched at this substitution.
                if matches!(kind, Witness::Method(_))
                    && !args.has_non_region_param()
                    && program.functions[caller].calls.iter().any(|call| {
                        call.target.id == callee.id
                            && call.target.args == Some(tcx.erase_and_anonymize_regions(*args))
                    })
                {
                    continue;
                }
                let instantiated = ty::EarlyBinder::bind(tcx, requirement)
                    .instantiate(tcx, args)
                    .skip_normalization();
                if let Witness::Trait(tr) = kind
                    && !instantiated.type_at(0).has_non_region_param()
                {
                    // Only emit float formatting helpers for precisions
                    // requested by a concrete Debug instantiation.
                    let input = instantiated.type_at(0);
                    if tcx.is_diagnostic_item(rustc_span::sym::Debug, tr) {
                        if let ty::Float(width @ (ty::FloatTy::F32 | ty::FloatTy::F64)) = *input.kind() {
                            debug_floats.insert(width);
                        } else if !input.is_bool()
                            && (!input.is_integral() || crate::types::wide_int(input))
                            && program.functions[caller].calls.iter().any(|call| call.target == *callee)
                        {
                            program.functions.get_mut(caller).unwrap().todo
                                .get_or_insert_with(|| "unsupported Debug witness".into());
                        }
                    }
                    // Only scalar implementations are emitted for Freeze.
                    // A specialized call has its own concrete body and checks.
                    if Some(tr) == tcx.lang_items().freeze_trait()
                        && (!instantiated.type_at(0).is_primitive()
                            || crate::types::wide_int(instantiated.type_at(0)))
                        && program.functions[caller].calls.iter().any(|call| call.target == *callee)
                    {
                        program.functions.get_mut(caller).unwrap().todo
                            .get_or_insert_with(|| "unsupported Freeze witness".into());
                    }
                    if tcx.fn_trait_kind_from_def_id(tr).is_some()
                        && program.functions[caller].calls.iter().any(|call| call.target == *callee)
                    {
                        // Concrete callbacks need a specialized body, not an
                        // invented implementation for the erased closure type.
                        program.functions.get_mut(caller).unwrap().todo
                            .get_or_insert_with(|| "concrete callback witness".into());
                    }
                    // A propagated bound on a concrete local type - the
                    // shape solver-forwarded impl clauses take - resolves
                    // in Blood only when the concrete row exists. Emit it
                    // through the same witness channel when rustc proves a
                    // positive local impl; anything else is not this
                    // propagation's business and keeps its own handling.
                    if !tr.is_local()
                        && matches!(input.kind(), ty::Adt(def, _) if def.did().is_local())
                        && !crate::types::exact_size_iterator(tcx).is_some_and(|x| x == tr)
                    {
                        use rustc_infer::infer::TyCtxtInferExt;
                        use rustc_infer::traits::Obligation;
                        use rustc_middle::traits::ObligationCause;
                        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;
                        let trait_ref = ty::TraitRef::new(tcx, tr, [input]);
                        let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
                        let obligation = Obligation::new(
                            tcx,
                            ObligationCause::dummy(),
                            ty::ParamEnv::empty(),
                            trait_ref,
                        );
                        if infcx.predicate_must_hold_modulo_regions(&obligation) {
                            if !program.types.trait_implementations.contains_key(&tr) {
                                let local: Vec<_> = tcx
                                    .all_impls(tr)
                                    .filter(|&imp| {
                                        imp.is_local()
                                            && tcx.impl_polarity(imp) == ty::ImplPolarity::Positive
                                    })
                                    .collect();
                                program.types.trait_implementations.insert(tr, local);
                            }
                            concrete_witnesses
                                .entry(*caller)
                                .or_default()
                                .push((tr, input));
                        }
                    }
                    // The formatter operation can be discovered only in the
                    // dependency's blanket impl. Check the concrete receiver
                    // even when the caller reaches it through generic wrappers.
                    if hidden_format_traits.contains(&tr)
                        && program.functions[caller].calls.iter().any(|call| call.target == *callee)
                    {
                        if !tr.is_local() && !program.types.trait_implementations.contains_key(&tr) {
                            let local = tcx.all_impls(tr).filter(|&imp| {
                                imp.is_local() && tcx.impl_polarity(imp) == ty::ImplPolarity::Positive
                            }).collect();
                            program.types.trait_implementations.insert(tr, local);
                        }
                        concrete_witnesses.entry(*caller).or_default().push((tr, input));
                    } else if tcx.is_lang_item(tr, crate::LangItem::Clone)
                        && input
                            .peel_refs()
                            .ty_adt_def()
                            .is_some_and(|def| def.did().is_local())
                    {
                        concrete_witnesses
                            .entry(*caller)
                            .or_default()
                            .push((tr, input));
                    }
                    continue;
                }
                let entry = requirements.entry(*caller).or_default();
                let instantiated = (kind, instantiated);
                if !entry.contains(&instantiated) {
                    if round == limit {
                        unwritable.insert(*caller);
                        continue;
                    }
                    entry.push(instantiated);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Write the final requirements into the signatures. A requirement is
    // writable only when its self type is a type parameter of the function —
    // directly or through a projection already abstracted as a synthetic
    // parameter — and every trait argument converts. Anything else is a
    // hard TODO: emitting the body without the bound would produce code
    // Blood rejects.
    let mut writes: Vec<(Key, String, String)> = Vec::new();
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
        for &(kind, args) in refs {
            let self_ty = args.type_at(0);
            // A concrete self type needs no propagation: the witness is
            // resolved against the concrete implementations of the program.
            if !self_ty.has_non_region_param() {
                // A concrete call must use the selected Rust body. There is
                // no blanket Blood method implementation for arbitrary types.
                if matches!(kind, Witness::Method(_)) {
                    unwritable.insert(*key);
                }
                continue;
            }
            let owner = match self_ty.kind() {
                ty::Param(param) => Some(type_param_name(param.name, param.index)),
                ty::Alias(_, alias)
                    if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                        && !tcx.is_impl_trait_in_trait(assoc)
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
            let mut writable = owner
                .as_ref()
                .is_some_and(|name| heads.iter().any(|head| head == name));
            let (mut bound, parameterized) = match kind {
                Witness::Trait(tr) => (trait_name(tcx, tr), program.types.encodes_trait_type_parameters(tr)),
                Witness::Method(name) => (name.to_string(), true),
            };
            // Standard iterator witnesses encode the inherited Item as a
            // trait parameter in Blood even though the Rust trait itself has
            // no type parameter.
            if let Witness::Trait(tr) = kind
                && writable
                && (tcx.is_lang_item(tr, crate::LangItem::Iterator)
                    || (tcx.crate_name(tr.krate).as_str() == "core"
                        && tcx.item_name(tr).as_str() == "DoubleEndedIterator"))
                && tcx.generics_of(tr).count() == 1
                && let Some(item) = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)
            {
                let projection = Ty::new_projection(tcx, ty::IsRigid::No, item, [self_ty]);
                if let Ok(ty) = tcx.try_normalize_erasing_regions(
                    ty::TypingEnv::post_analysis(tcx, key.id),
                    ty::Unnormalized::new_wip(projection),
                ) && let Ok(value) = propagation_type_string(tcx, &program.types, ty)
                    // A composite Item such as Result<T, E> is also writable
                    // when this same parameter already declares it on Iterator.
                    && (!ty.has_non_region_param() || heads.contains(&value)
                        || tcx.lang_items().iterator_trait().is_some_and(|iterator| {
                            let existing = format!("{}<{value}>", trait_name(tcx, iterator));
                            program.functions[key].generics.iter().any(|declaration| {
                                declaration.split_once(':').is_some_and(|(head, bounds)| {
                                    Some(head.trim()) == owner.as_deref()
                                        && bounds.split(" + ").any(|b| b.trim() == existing)
                                })
                            })
                        }))
                {
                    bound = format!("{bound}<{value}>");
                } else {
                    writable = false;
                }
            }
            // An iterator extension can refer to its inherited Item. The
            // blanket impl is selected in Rust, but the extracted default
            // still requires an explicit witness with that Item in Blood.
            if let Witness::Trait(tr) = kind
                && writable
                && tr.is_local()
                && tcx.generics_of(tr).count() == 1
                && let [item] = associated_types(tcx, tr).as_slice()
                && tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, *item)
            {
                let projection = Ty::new_projection(tcx, ty::IsRigid::No, *item, [self_ty]);
                if let Ok(ty) = tcx.try_normalize_erasing_regions(
                    ty::TypingEnv::post_analysis(tcx, key.id),
                    ty::Unnormalized::new_wip(projection),
                ) && let Ok(value) = propagation_type_string(tcx, &program.types, ty)
                    && (!ty.has_non_region_param() || heads.contains(&value))
                {
                    bound = format!("{bound}<{value}>");
                } else {
                    writable = false;
                }
            }
            if let Witness::Trait(tr) = kind
                && writable
                && tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tr)
            {
                // Rust's blanket Iterator -> IntoIterator impl supplies the
                // associated types inside the caller. Blood has no blanket
                // impls, so the propagated witness must spell out the same
                // normalized Item and IntoIter arguments explicitly.
                use rustc_infer::infer::TyCtxtInferExt;
                use rustc_infer::traits::Obligation;
                use rustc_middle::traits::ObligationCause;
                use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

                let iterator_identity = tcx.lang_items().iterator_trait().is_some_and(|iterator| {
                    let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
                    let obligation = Obligation::new(
                        tcx,
                        ObligationCause::dummy(),
                        tcx.param_env(key.id),
                        ty::TraitRef::new(tcx, iterator, [self_ty]),
                    );
                    infcx.predicate_must_hold_modulo_regions(&obligation)
                });
                let iterator_item = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem);
                let mut arguments = Vec::new();
                for item in associated_types(tcx, tr) {
                    let projection = Ty::new_projection(tcx, ty::IsRigid::No, item, [self_ty]);
                    let Ok(mut ty) = tcx.try_normalize_erasing_regions(
                        ty::TypingEnv::post_analysis(tcx, key.id),
                        ty::Unnormalized::new_wip(projection),
                    ) else {
                        writable = false;
                        break;
                    };
                    let unchanged_projection = matches!(ty.kind(), ty::Alias(_, alias)
                        if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == item));
                    if unchanged_projection && iterator_identity {
                        if tcx.item_name(item).as_str() == "IntoIter" {
                            // The standard blanket impl is the only possible
                            // implementation once the caller proves I: Iterator.
                            ty = self_ty;
                        } else if tcx.item_name(item).as_str() == "Item"
                            && let Some(iterator_item) = iterator_item
                        {
                            let projection = Ty::new_projection(
                                tcx,
                                ty::IsRigid::No,
                                iterator_item,
                                [self_ty],
                            );
                            if let Ok(item_ty) = tcx.try_normalize_erasing_regions(
                                ty::TypingEnv::post_analysis(tcx, key.id),
                                ty::Unnormalized::new_wip(projection),
                            ) {
                                ty = item_ty;
                            }
                        }
                    }
                    let Ok(value) = propagation_type_string(tcx, &program.types, ty) else {
                        writable = false;
                        break;
                    };
                    if ty.has_non_region_param() && !heads.contains(&value) {
                        writable = false;
                        break;
                    }
                    arguments.push(value);
                }
                if writable && !arguments.is_empty() {
                    bound = format!("{bound}<{}>", arguments.join(", "));
                }
            }
            // A trait whose operations lift method-level parameters carries
            // associated types positionally before those parameters. The
            // caller proves the implementor's bound, so the projections
            // normalize in the caller's environment exactly like the
            // IntoIterator case; the lifted slots are then completed
            // positionally when the signature is assembled.
            if let Witness::Trait(tr) = kind
                && writable
                && !tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tr)
                // The iterator families have their own witness machinery
                // above: their method-level accumulators (try_fold's B)
                // are body-local existentials, never caller-provable bound
                // arguments, and double-processing Item corrupts the arity.
                && !tcx.is_lang_item(tr, crate::LangItem::Iterator)
                && !(tcx.crate_name(tr.krate).as_str() == "core"
                    && tcx.item_name(tr).as_str() == "DoubleEndedIterator")
                && program.functions.values().any(|f| {
                    f.todo.is_none()
                        && f.operations.iter().any(|op| {
                            op.owner == tr
                                && op.method_types
                                    .iter()
                                    .any(|(_, ty)| matches!(ty.kind(), ty::Param(_)))
                        })
                })
            {
                let mut arguments = Vec::new();
                for item in associated_types(tcx, tr) {
                    let projection = Ty::new_projection(tcx, ty::IsRigid::No, item, [self_ty]);
                    let normalized = tcx
                        .try_normalize_erasing_regions(
                            ty::TypingEnv::post_analysis(tcx, key.id),
                            ty::Unnormalized::new_wip(projection),
                        )
                        .unwrap_or(projection);
                    let Ok(value) = propagation_type_string(tcx, &program.types, normalized)
                    else {
                        writable = false;
                        break;
                    };
                    if normalized.has_non_region_param() && !heads.contains(&value) {
                        writable = false;
                        break;
                    };
                    arguments.push(value);
                }
                if writable && !arguments.is_empty() {
                    bound = format!("{bound}<{}>", arguments.join(", "));
                }
            }
            if let Witness::Trait(tr) = kind
                && writable && tcx.fn_trait_kind_from_def_id(tr).is_some()
            {
                let requirement = ty::TraitRef::new(tcx, tr, args.iter());
                if let Some(callback) = field_callback::bound(&program.types, key.id, requirement, &heads) {
                    bound = callback;
                } else {
                    writable = false;
                }
            } else if writable && parameterized {
                let mut arguments = Vec::new();
                for arg in args.iter().skip(1) {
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
            // IntoIterator has no type parameters: for one self type its
            // Item and IntoIter are unique. A signature may already carry the
            // same witness through a different, rustc-equal projection (for
            // example Self::Item versus T::Item). Requiring both spellings
            // would falsely look like overlapping instances in Blood.
            let already_declared = matches!(kind, Witness::Trait(tr) if tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tr))
                && owner.as_ref().is_some_and(|owner| {
                    let base = bound.split_once('<').map_or(bound.as_str(), |(base, _)| base);
                    program.functions[key].generics.iter().any(|declaration| {
                        declaration.split_once(':').is_some_and(|(head, bounds)| {
                            head.trim() == owner.as_str()
                                && bounds.split(" + ").any(|existing| {
                                    existing.trim().split_once('<').map_or(existing.trim(), |(base, _)| base) == base
                                })
                        })
                    })
                });
            if writable && already_declared {
                continue;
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
    if program.types.fmt_arguments_used.get() {
        // `text` is the exact output of the supported Display subset.
        // `literal` additionally records whether rustc's Arguments::as_str
        // must return it: dynamic holes render the same text but yield None.
        definitions.push(
            "pub struct BaFmtArguments { text: str, literal: Option<str> }".to_owned(),
        );
    }
    if program.types.panic_location_used.get() {
        // rustc guarantees that a Location filename is valid immutable text;
        // line and column are the complete public position state.
        definitions.push(
            "pub struct BaLocation { file: str, line: u32, column: u32 }".to_owned(),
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

    // A manual owned-slice witness belongs to the generic entry point.
    // A caller needs its own proven implementation before forwarding it.
    for function in program.functions.values_mut() {
        if function.todo.is_none()
            && function.calls.iter().enumerate().any(|(i, call)| {
                owned_slice_users.contains(&call.target) && !function.component_calls.contains(&i)
            })
        {
            function.todo = Some("unresolved owned slice witness".into());
        }
    }
    program.propagate(&ids);
    crate::lower::propagate_state_methods(&mut program, &ids, &edge_list);
    // Blood treats a declaration named main as a program root. A translated
    // library function that takes an injected service must instead be callable
    // under a provider. Rename before regenerating the calls below.
    for &key in &ids {
        let f = program.functions.get_mut(&key).unwrap();
        if f.name == "main" && f.todo.is_none()
            && f.effects.needs.iter().any(|service| is_builtin_service(service))
        {
            f.name = unique_name("rust_main".into(), &mut program.global_names);
            program.types.names.insert(key.id, f.name.clone());
        }
    }
    // Inferred mutability can invalidate a previously legal coercion. Recheck
    // call sites with final effects before committing any generated body.
    let mut bodies = HashMap::new();
    let mut loan_operations = BTreeMap::new();
    let mut loan_bounds = HashMap::<Key<'_>, Vec<(String, String)>>::new();
    let mut loan_forwards = HashMap::new();
    let mut generic_calls = Vec::new();
    let mut iterator_methods = HashMap::new();
    let mut composite_indices: HashMap<Key, HashSet<(DefId, u32)>> = HashMap::new();
    for &id in &ids {
        if program.functions[&id].todo.is_none() {
            let (initial_body, initial_lower) = program.body(id);
            let fatal = initial_lower.fatal;
            let mut lowered = initial_body;
            let mut final_operations = initial_lower.operations;
            let mut final_loans = initial_lower.visitor_operations;
            let mut forward = initial_lower.loan_forward;
            let mut calls = initial_lower.calls;
            let mut methods = initial_lower.iterator_methods;
            let mut final_concrete_witnesses = initial_lower.concrete_witnesses;
            let mut reductions = initial_lower.default_reductions;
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
                    final_loans = retried_lower.visitor_operations;
                    forward = retried_lower.loan_forward;
                    calls = retried_lower.calls;
                    methods = retried_lower.iterator_methods;
                    final_concrete_witnesses = retried_lower.concrete_witnesses;
                    reductions = retried_lower.default_reductions;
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
                    if !reductions.is_empty() {
                        composite_indices.insert(id, reductions);
                    }
                    if let [call] = calls.as_slice()
                        && forward == Some(call.target)
                        && final_loans.is_empty()
                    {
                        loan_forwards.insert(id, call.target);
                    }
                    for call in calls {
                        if call.target.is_original() {
                            generic_calls.push((id, call.target));
                        }
                    }
                    for operation in final_loans {
                        ensure_generic_bound(
                            &mut function.generics,
                            &operation.receiver,
                            &operation.bound,
                        );
                        loan_bounds.entry(id).or_default().push((operation.receiver, operation.bound));
                        if let Some(name) = operation.name {
                            loan_operations.insert(name, id);
                        }
                    }
                    if !methods.is_empty() {
                        iterator_methods.insert(id, methods);
                    }
                    function.concrete_witnesses = final_concrete_witnesses;
                    bodies.insert(id, body);
                }
                Err(reason) => program.functions.get_mut(&id).unwrap().todo = Some(reason),
            }
        }
    }
    // Propagate along identity instantiations only. Every forwarding
    // function has one direct call, hence one source of bounds.
    loop {
        let mut changed = false;
        for (&caller, target) in &loan_forwards {
            if !loan_bounds.contains_key(&caller)
                && let Some(bounds) = loan_bounds.get(target).cloned()
            {
                let function = program.functions.get_mut(&caller).unwrap();
                for (receiver, bound) in &bounds {
                    ensure_generic_bound(&mut function.generics, receiver, bound);
                }
                loan_bounds.insert(caller, bounds);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // Concrete specializations resolve the implementation independently.
    for (caller, target) in generic_calls {
        if loan_bounds.contains_key(&target) && loan_forwards.get(&caller) != Some(&target) {
            program.functions.get_mut(&caller).unwrap().todo =
                Some("unresolved loan operation witness".into());
        }
    }
    // A direct forwarding call can reuse the method bound when both
    // signatures have the very same parameters in the same order.
    let mut forwarded = HashSet::new();
    let mut pending: Vec<_> = ids.iter().copied()
        .filter(|id| iterator_methods.contains_key(id))
        .collect();
    while let Some(target) = pending.pop() {
        for &(caller, callee, args) in &edge_list {
            if callee != target
                || !caller.is_original()
                || program.functions[&caller].todo.is_some()
                || !program.functions[&caller].calls.iter().any(|call| call.target == target)
            {
                continue;
            }
            let identity = ty::GenericArgs::identity_for_item(tcx, target.id);
            if args != identity || args != ty::GenericArgs::identity_for_item(tcx, caller.id) {
                program.functions.get_mut(&caller).unwrap().todo =
                    Some("forwarded iterator method substitution".into());
                continue;
            }
            forwarded.insert((caller, target));
            for method in iterator_methods[&target].clone() {
                let methods = iterator_methods.entry(caller).or_default();
                if methods.iter().any(|other| other.name == method.name
                    && other.owner == method.owner && other.arguments != method.arguments)
                {
                    program.functions.get_mut(&caller).unwrap().todo =
                        Some("conflicting iterator method witnesses".into());
                    break;
                }
                if !methods.contains(&method) {
                    methods.push(method);
                    pending.push(caller);
                }
            }
        }
    }
    let mut method_traits = BTreeSet::new();
    for (&key, methods) in &iterator_methods {
        let f = program.functions.get_mut(&key).unwrap();
        for method in methods {
            let name = &method.name;
            let bound = format!("{name}<{}>", method.arguments.join(", "));
            ensure_generic_bound(&mut f.generics, &method.owner, &bound);
            let (params, inputs) = if method.arguments.len() == 1 {
                ("Source", "mut source: Source")
            } else {
                ("Source, Buffer", "mut source: Source, mut buffer: Buffer")
            };
            method_traits.insert(format!(
                "pub trait {name}<{params}> {{\n    fn apply({inputs}) -> Option<Self>\n}}"
            ));
        }
    }
    definitions.extend(method_traits);
    for (key, f) in &mut program.functions {
        if f.todo.is_none() && f.calls.iter().any(|call| {
            iterator_methods.contains_key(&call.target)
                && !forwarded.contains(&(*key, call.target))
        })
        {
            f.todo = Some("forwarded iterator method witness".into());
        }
    }
    program.propagate(&ids);
    program.validate_defaults(&ids);
    // `into_iter_next` and reduction-backed `Iterator` rows are not just
    // their Rust trait bounds: the witness is correct only when the concrete
    // iterator still uses the default reduction chain. That obligation
    // travels through generic forwarders with the substituted parameter.
    // Exact specialization keys are kept separate so a concrete array body
    // lowered as a direct loop does not inherit the generic witness proof.
    let into_iterator = tcx.get_diagnostic_item(rustc_span::sym::IntoIterator);
    let iterator = tcx.lang_items().iterator_trait();
    for &id in &ids {
        let function = &program.functions[&id];
        for &(owner, index) in &function.traits {
            let composite_into = Some(owner) == into_iterator
                && function.operations.iter().any(|operation| {
                    operation.owner == owner && operation.name == "into_iter_next"
                });
            let reduction = Some(owner) == iterator
                && function.operations.iter().any(|operation| {
                    operation.owner == owner
                        && matches!(
                            tcx.item_name(operation.method).as_str(),
                            "all" | "any" | "find" | "find_map"
                        )
                });
            if composite_into || reduction {
                composite_indices
                    .entry(id)
                    .or_default()
                    .insert((owner, index));
            }
        }
    }
    loop {
        let mut changed = false;
        for (caller, callee, args) in &composite_edge_list {
            let Some(indices) = composite_indices.get(callee).cloned() else {
                continue;
            };
            for (owner, index) in indices {
                let Some(actual) = args.get(index as usize).and_then(|arg| arg.as_type())
                else {
                    continue;
                };
                if let ty::Param(param) = actual.kind()
                    && composite_indices
                        .entry(*caller)
                        .or_default()
                        .insert((owner, param.index))
                {
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut transitive_witnesses: HashMap<Key, Vec<(DefId, Ty)>> = HashMap::new();
    for (caller, callee, args) in &composite_edge_list {
        let Some(indices) = composite_indices.get(callee) else {
            continue;
        };
        for &(owner, index) in indices {
            let Some(actual) = args.get(index as usize).and_then(|arg| arg.as_type())
            else {
                continue;
            };
            if !actual.has_non_region_param()
                || (tcx.is_lang_item(owner, crate::LangItem::FusedIterator)
                    && !matches!(actual.kind(), ty::Param(_)))
            {
                transitive_witnesses
                    .entry(*caller)
                    .or_default()
                    .push((owner, actual));
            }
        }
    }
    for (caller, required) in concrete_witnesses {
        transitive_witnesses.entry(caller).or_default().extend(required);
    }
    // Concrete lifted witness rows are collected here, after every body
    // has been lowered: the callee operation lists are complete, so the
    // collection cannot depend on the order lowering happened to pick.
    // The substitution at each recorded call carries the same rustc
    // positional identity the in-lowering hook uses for the seeds.
    {
        let mut collected_rows: Vec<(DefId, String, Ty, Vec<String>)> = Vec::new();
        for (caller_key, f) in &program.functions {
            if f.todo.is_some() {
                continue;
            }
            for call in &f.calls {
                let Some(args) = call.target.args else {
                    continue;
                };
                let callee = &program.functions[&call.target];
                if callee.todo.is_some() {
                    continue;
                }
                let mut lifted_traits: HashMap<DefId, Option<Vec<(String, u32)>>> = HashMap::new();
                for operation in &callee.operations {
                    let lifted: Vec<(String, u32)> = operation
                        .method_types
                        .iter()
                        .filter_map(|(name, ty)| {
                            if let ty::Param(param) = ty.kind() {
                                Some((name.clone(), param.index))
                            } else {
                                None
                            }
                        })
                        .collect();
                    if !lifted.is_empty() {
                        let entry = lifted_traits
                            .entry(operation.owner)
                            .or_insert_with(|| Some(Vec::new()));
                        crate::lower::merge_lifted_slots(entry, lifted);
                    }
                }
                for (witness_trait, lifted) in lifted_traits {
                    let Some(lifted) = lifted else {
                        // An absorbing positional conflict: nothing is
                        // collected and validation refuses the use.
                        continue;
                    };
                    let mut implementor_index = None;
                    let mut ambiguous = false;
                    for clause in tcx.param_env(call.target.id).caller_bounds() {
                        let Some(bound) = clause.as_trait_clause() else {
                            continue;
                        };
                        let bound = bound.skip_binder();
                        if bound.trait_ref.def_id != witness_trait {
                            continue;
                        }
                        if let ty::Param(param) = bound.trait_ref.args.type_at(0).kind() {
                            if implementor_index.is_some_and(|index| index != param.index) {
                                ambiguous = true;
                                break;
                            }
                            implementor_index = Some(param.index);
                        }
                    }
                    let Some(implementor_index) = implementor_index.filter(|_| !ambiguous)
                    else {
                        continue;
                    };
                    let Some(implementor) = args
                        .get(implementor_index as usize)
                        .and_then(|arg| arg.as_type())
                    else {
                        continue;
                    };
                    if implementor.has_non_region_param() {
                        continue;
                    }
                    if lifted.iter().any(|(_, index)| match args.get(*index as usize).and_then(|arg| arg.as_type()) {
                        Some(actual) => actual.has_non_region_param(),
                        None => true,
                    }) {
                        continue;
                    }
                    let Ok(implementor_name) = program.types.blood(implementor) else {
                        continue;
                    };
                    let mut vector = Vec::new();
                    let mut vector_supported = true;
                    for (_, index) in &lifted {
                        let Some(actual) = args.get(*index as usize).and_then(|arg| arg.as_type()) else {
                            vector_supported = false;
                            break;
                        };
                        let Ok(rendered) = program.types.blood(actual) else {
                            vector_supported = false;
                            break;
                        };
                        vector.push(rendered);
                    }
                    if !vector_supported {
                        continue;
                    }
                    let mut ordered: Vec<(String, String)> = lifted
                        .iter()
                        .map(|(name, _)| name.clone())
                        .zip(vector)
                        .collect();
                    ordered.sort();
                    let vector: Vec<String> = ordered.into_iter().map(|(_, rendered)| rendered).collect();
                    collected_rows.push((witness_trait, implementor_name, implementor, vector));
                }
            }
            let _ = caller_key;
        }
        if std::env::var("BA_DEBUG_LIFTED").is_ok() {
            eprintln!("postpass rows: {:?}", collected_rows);
        }
        let mut registry = program.lifted_instantiations.borrow_mut();
        for (witness_trait, implementor_name, implementor, vector) in collected_rows {
            let key_pair = (witness_trait, implementor_name);
            let erased = tcx.erase_and_anonymize_regions(implementor);
            if let Some((existing, vectors, poisoned)) = registry.get_mut(&key_pair) {
                if tcx.erase_and_anonymize_regions(*existing) == erased {
                    vectors.insert(vector);
                } else {
                    vectors.clear();
                    *poisoned = true;
                }
            } else {
                let mut vectors = BTreeSet::new();
                vectors.insert(vector);
                registry.insert(key_pair, (implementor, vectors, false));
            }
        }
    }
    program.validate_concrete_witnesses(&ids, &transitive_witnesses);
    crate::lower::emit_state_methods(&mut program, &ids, &mut definitions);
    program.propagate(&ids);
    for (name, id) in loan_operations {
        if program.functions[&id].todo.is_none() {
            definitions.push(format!(
                "pub trait {name}<Input, Output> {{\n    fn invoke(move visitor: Self, mut input: Input) -> Output\n}}"
            ));
        }
    }
    // The Clone witness copy insertion is only visible in the lowered body,
    // so the witness requirement propagates to callers here, where every
    // body is available. Copy implies Clone in Rust: the bound only restates
    // what the parameter already guarantees.
    let clone_witness_name = tcx
        .lang_items()
        .clone_trait()
        .map(|id| crate::types::trait_name(tcx, id));
    // Only item_clone in the final Iterator operation set makes the
    // generated Fuse implementation require a Clone witness on the item.
    if let Some(clone_name) = &clone_witness_name
        && program.functions.values().any(|f| {
            f.todo.is_none() && f.operations.iter().any(|op| {
                tcx.is_lang_item(op.owner, crate::LangItem::Iterator) && op.name == "item_clone"
            })
        })
    {
        for (key, item) in fused_items {
            let f = program.functions.get_mut(&key).unwrap();
            ensure_generic_bound(&mut f.generics, &item, clone_name);
        }
    }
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
    // Nested operations have a separate witness so methods using only
    // the first projection keep their original trait arity. Forward its
    // bound along generic calls that carry the same projection path.
    let mut nested_users = HashMap::<Key, HashSet<NestedWitness>>::new();
    for &id in &ids {
        let f = &program.functions[&id];
        if f.todo.is_none() {
            for requirement in f.operations.iter().filter_map(|op| op.nested_witness) {
                nested_users.entry(id).or_default().insert(requirement);
            }
        }
    }
    loop {
        let mut grew = false;
        for &(caller, callee, args) in &edge_list {
            let Some(paths) = nested_users.get(&callee).cloned() else {
                continue;
            };
            if program.functions[&caller].todo.is_some() {
                continue;
            }
            for witness in paths {
                if let Some(ty::Param(param)) = args
                    .get(witness.index as usize)
                    .and_then(|arg| arg.as_type())
                    .map(|ty| ty.kind())
                {
                    grew |= nested_users
                        .entry(caller)
                        .or_default()
                        .insert(NestedWitness {
                            index: param.index,
                            ..witness
                        });
                }
            }
        }
        if !grew {
            break;
        }
    }
    for (key, paths) in nested_users {
        let f = program.functions.get_mut(&key).unwrap();
        let mut bounds = BTreeSet::new();
        for (&term, (_, name)) in &f.nested_projections {
            let Some((path, index)) = NestedProjection::from_type(term) else {
                continue;
            };
            for &witness in paths.iter().filter(|w| w.path == path && w.index == index) {
                let param = tcx.generics_of(key.id).param_at(index as usize, tcx);
                let root = if path.prefix.is_some() {
                    path.implementor_name(tcx, param)
                } else {
                    type_param_name(param.name, index)
                };
                let first = path.first_name(tcx, param);
                if witness.slice.is_some() {
                    bounds.insert((first, format!("{}<{name}>", witness.name(tcx))));
                } else {
                    bounds.insert((root, format!("{}<{first}, {name}>", witness.name(tcx))));
                }
            }
        }
        for (root, bound) in bounds {
            ensure_generic_bound(&mut f.generics, &root, &bound);
        }
    }
    // Seeds recorded during lowering belong to the surviving record of
    // their owner even when the body was lowered again through retries or
    // instance requests: drain them only once lowering has fully settled.
    let drained_seeds: HashMap<Key, Vec<(String, DefId, Vec<String>)>> =
        program.lifted_bound_seeds.borrow_mut().drain().collect();
    for (seed_key, seeds) in drained_seeds {
        if let Some(f) = program.functions.get_mut(&seed_key) {
            f.lifted_bound_seeds.extend(seeds);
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
            definitions.push(f.code(tcx, &bodies[&id], false, true, None, true));
        }
        let code = match &f.todo {
            Some(reason) => format!("// TODO {path} at {loc}: {reason}").replace(['\n', '\r'], " "),
            None => f.code(
                tcx,
                &bodies[&id],
                tcx.visibility(id.id).is_public() && id.array_views == 0,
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
        if !id.is_original() {
            let args = id.args.unwrap_or_else(|| ty::GenericArgs::empty());
            item["types"] = json!(args.types().map(|t| t.to_string()).collect::<Vec<_>>());
            item["consts"] = json!(args.consts().map(|c| c.to_string()).collect::<Vec<_>>());
            if id.array_views != 0 {
                item["array_views"] = json!(id.array_views);
            }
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
                .entry(
                    op.nested_witness
                        .map_or_else(|| trait_name(tcx, op.owner), |w| w.name(tcx)),
                )
                .or_insert_with(|| (op.owner, BTreeMap::new()));
            operations.insert(op.name.clone(), op.clone());
        }
    }
    // Trait witnesses are part of the visible generic surface even when a
    // body does not need them as arguments. Declaring the empty trait keeps
    // downstream manual implementations meaningful without constraining any
    // generated signature.
    for (&key, f) in &program.functions {
        if !key.id.is_local() || !key.is_original() || f.todo.is_some() {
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
    // rustc can render the same external type through core or std.
    let fuse_type = program
        .types
        .external_definitions
        .borrow()
        .keys()
        .copied()
        .find(|id| {
            matches!(tcx.crate_name(id.krate).as_str(), "core" | "std")
                && matches!(
                    tcx.def_path_str(*id).as_str(),
                    "core::iter::Fuse" | "std::iter::Fuse"
                )
        })
        .map(|id| program.types.external_name(id));
    for (name, (id, operations)) in traits {
        let associated = associated_types(tcx, id);
        let mut params: Vec<_> = tcx
            .generics_of(id)
            .own_params
            .iter()
            .filter(|param| {
                program.types.encodes_trait_type_parameters(id)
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
        // Method type arguments that stayed parametric at the use site are
        // lifted to shared parameters of the synthetic trait: the operation
        // declaration names the method's canonical parameter, so the trait
        // must bind exactly that name for the dispatch to typecheck.
        let checked_order = lifted_param_order_checked(
            &operations.values().collect::<Vec<_>>(),
        );
        let Some(lifted_order) = checked_order else {
            // Positionally inconsistent method parameters cannot encode as
            // shared trait parameters. Validation has already refused every
            // dependent through the conflicted channel, so the sound outcome
            // is no trait at all - never invented parameter names.
            continue;
        };
        for method_key in lifted_order {
            if !params.contains(&method_key) {
                params.push(method_key);
            }
        }
        let nested = operations.values().find_map(|op| {
            op.nested_witness
                .filter(|w| w.slice.is_none())
                .map(|w| w.path)
        });
        if let Some(path) = nested {
            params.push(path.parameter(tcx));
        }
        let declarations: Vec<_> = operations
            .values()
            .map(|operation| {
                iterator_reduction_trait_default(tcx, operation, &operations)
                    .or_else(|| iterator_find_trait_default(tcx, operation, &operations))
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
        if let Some(method) = operations.values().find_map(|op| op.nested_witness?.slice) {
            let mut implementations = BTreeSet::new();
            for &imp in program.types.all_trait_impls.get(&id).into_iter().flatten() {
                let Some(&target) = tcx.impl_item_implementor_ids(imp).get(&method) else {
                    continue;
                };
                let Some(field) = projected_slice_field(tcx, target) else {
                    continue;
                };
                let Some(f) = program.functions.get(&Key::original(target)) else {
                    continue;
                };
                if f.todo.is_some() {
                    continue;
                }
                let [(_, ty)] = f.params.as_slice() else {
                    continue;
                };
                let Some(element) = f.output.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
                else {
                    continue;
                };
                let params = if f.generics.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", f.generics.join(", "))
                };
                implementations.insert(format!(
                    "impl{params} {name}<{element}> for {ty} {{\n    fn with_slice(mut arg0: Self, action: (mut [{element}]) -> ()) -> () {{ action(mut arg0.{field}) }}\n}}"
                ));
            }
            definitions.extend(implementations);
            continue;
        }
        let partial_eq = tcx.is_lang_item(id, crate::LangItem::PartialEq);
        let local_impls = if partial_eq && operations.is_empty() {
            Vec::new()
        } else {
            program.witness_impls(id)
        };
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
            let clone_scalars = if tcx.is_lang_item(id, crate::LangItem::Clone) {
                &["bool", "str"][..]
            } else {
                &[][..]
            };
            'implementors: for implementor in primitive_impls.iter().chain(clone_scalars).copied() {
                if radix_trait && matches!(implementor, "f32" | "f64") {
                    continue;
                }
                if !primitive_trait_implementor_valid(tcx.def_path_str(id).as_str(), implementor) {
                    continue;
                }
                let mut methods = Vec::new();
                let arguments = vec![implementor.to_owned(); associated.len()];
                let trait_substitutions: Vec<_> = trait_type_parameters(&program.types, id)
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
                        let body = if implementor == "str" { "(arg0).clone()" } else { "arg0" };
                        methods.push(format!(
                            "fn clone_op(arg0: {implementor}) -> {implementor} {{ {body} }}"
                        ));
                        continue;
                    }
                    if operation.name == "clone_from" {
                        let source = if implementor == "str" { "arg1.clone()" } else { "arg1" };
                        methods.push(format!(
                            "fn clone_from(mut arg0: {implementor}, arg1: {implementor}) -> () {{ arg0 = {source} }}"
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
            && let Some(fuse) = &fuse_type
            && let Some(implementation) = fuse_iterator_implementation(tcx, &name, fuse, &operations)
        {
            definitions.push(implementation);
        }
        if tcx.crate_name(id.krate).as_str() == "core"
            && tcx.is_lang_item(id, crate::LangItem::Clone)
            && let Some(fuse) = &fuse_type
            && let Some(implementation) = fuse_clone_implementation(&name, fuse, &operations)
        {
            definitions.push(implementation);
        }
        if tcx.crate_name(id.krate).as_str() == "core"
            && tcx.is_lang_item(id, crate::LangItem::Clone)
            && let Some(implementation) = vec_clone_implementation(&name, &operations)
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
        if tcx.is_diagnostic_item(rustc_span::sym::Into, id) {
            definitions.extend(synthesized_into_implementations(
                tcx,
                &program,
                &name,
                id,
                &operations,
            ));
        }
        if tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, id) {
            definitions.extend(synthesized_blanket_into_iterators(
                tcx,
                &program,
                &name,
                id,
                &operations,
            ));
        }
        let mutable_borrow = tcx.is_diagnostic_item(rustc_span::sym::BorrowMut, id);
        if mutable_borrow {
            // Dispatch exactly once per loan. Blood 0.0.23 needs an explicit
            // source on the forwarding function to retain the mutable view.
            for op in operations.values() {
                if !op.declaration.ends_with(" from { arg0 }") {
                    continue;
                }
                definitions.push(format!(
                    "priv fn baLoan_{name}_{method}<A: {name}>(mut input: A) -> {result} from {{ input }} {{ {name}.{method}(mut input) }}",
                    method = op.name, result = op.result,
                ));
            }
        }
        if mutable_borrow || tcx.is_diagnostic_item(rustc_span::sym::Borrow, id) {
            let mode = if mutable_borrow { "mut " } else { "" };
            let view = if mutable_borrow { "arg0.view_of_mut()" } else { "arg0[..]" };
            let vectors: BTreeSet<_> = program.functions.values()
                .filter(|f| f.todo.is_none())
                .flat_map(|f| &f.concrete_witnesses)
                .filter(|(owner, _)| *owner == id)
                .filter_map(|&(_, actual)| program.types.blood(actual).ok())
                .collect();
            for vector in vectors {
                let methods = operations.values().map(|op| {
                    format!("fn {}({mode}arg0: {vector}) -> {} {{ {view} }}", op.name, op.result)
                }).collect::<Vec<_>>();
                definitions.push(format!(
                    "impl {name} for {vector} {{\n    {}\n}}",
                    methods.join("\n    ")
                ));
            }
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
            let imp_trait = tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization();
            let mut trait_arguments = Vec::new();
            let mut trait_substitutions = Vec::new();
            let mut trait_arguments_supported = true;
            for formal in &tcx.generics_of(id).own_params {
                if !program.types.encodes_trait_type_parameters(id)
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
            if let Some(path) = nested {
                let Some(term) = implemented_type(tcx, implementor_ty, path.first)
                    .and_then(|first| implemented_type(tcx, first, path.second))
                    .and_then(|ty| program.types.blood(ty).ok())
                else {
                    continue;
                };
                trait_substitutions.push((path.parameter(tcx), term.clone()));
                arguments.push(term);
            }
            let mut methods = Vec::new();
            for operation in operations.values() {
                if let Some(method) = program.projected_integer_cmp(operation, implementor_ty) {
                    methods.push(method);
                    continue;
                }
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
                    };
                    if supported
                        && tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, operation.owner)
                        && tcx.is_lang_item(method_trait, crate::LangItem::Iterator)
                        && tcx.item_name(operation.method).as_str() == "next"
                    {
                        // The composite opaque-iterator row is exact only when
                        // the concrete iterator uses every inherited Iterator
                        // method. An override of map/collect/fold/size_hint or
                        // any other provided method can have effects or change
                        // the chain that this next-loop witness represents.
                        let implemented = tcx.impl_item_implementor_ids(dispatch_imp);
                        if tcx
                            .associated_items(method_trait)
                            .in_definition_order()
                            .any(|item| {
                                item.is_fn()
                                    && item.def_id != operation.method
                                    && implemented.contains_key(&item.def_id)
                            })
                        {
                            supported = false;
                            break;
                        }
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
                if try_fold_overridden && fuse_type.is_some() {
                    supported = false;
                    break;
                }
                if (iterator_reduction_trait_default(tcx, operation, &operations).is_some()
                    || iterator_find_trait_default(tcx, operation, &operations).is_some())
                    && !tcx
                        .impl_item_implementor_ids(imp)
                        .contains_key(&operation.method)
                {
                    if try_fold_overridden {
                        supported = false;
                        break;
                    }
                    continue;
                }
                if let Some(method) = synthesized_iterator_reduction(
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
                    } else if let Some(index) = associated
                        .iter()
                        .position(|&item| projection_name(tcx, "Self", item) == name)
                    {
                        arguments[index].clone()
                    } else if nested.is_some_and(|path| path.parameter(tcx) == name) {
                        arguments[associated.len()].clone()
                    } else if let Some((lifted_method_name, actual)) = operation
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
                        } else if matches!(normalized.kind(), ty::Param(_)) {
                            // A lifted method parameter is bound by the
                            // synthetic trait itself: the forwarding instance
                            // keeps it formal under its canonical name and the
                            // impl row is emitted generic over it.
                            Some((*lifted_method_name).clone())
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
                // Row-level coherence: Blood cannot express a witness
                // parametric in a variable the implementor does not carry.
                // When a method-level parameter instantiates concretely but
                // its bounds mention a parameter the row keeps formal, the
                // forwarding body would need exactly such a witness and the
                // Blood checker would refuse the row, poisoning every
                // dependent. The validation side is unaffected: concrete
                // instances inline the selected bodies without any row.
                // Row-level coherence by rustc type identity through the
                // same predicate validation uses: the parameters that stay
                // formal in the row are exactly the lifted method parameters
                // plus the implementor parameters, identified positionally.
                let formal_indices: Vec<u32> = {
                    let method_generics = tcx.generics_of(key.id);
                    let mut indices: Vec<u32> = operation
                        .method_types
                        .iter()
                        .filter(|(_, ty)| matches!(ty.kind(), ty::Param(_)))
                        .filter_map(|(name, _)| {
                            // The method_types keys are trait-side canonical
                            // names; the impl may have renamed the parameter,
                            // so resolve positionally and never by name.
                            let trait_params: Vec<&ty::GenericParamDef> = tcx
                                .generics_of(operation.method)
                                .own_params
                                .iter()
                                .filter(|param| {
                                    matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                                })
                                .collect();
                            let position = trait_params.iter().position(|param| {
                                crate::types::type_param_name(param.name, param.index) == *name
                            })?;
                            method_generics
                                .own_params
                                .iter()
                                .filter(|param| {
                                    matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                                })
                                .nth(position)
                                .map(|param| param.index)
                        })
                        .collect();
                    let extra: Vec<u32> = method_generics
                        .own_params
                        .iter()
                        .filter(|param| {
                            matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                                && !indices.contains(&param.index)
                        })
                        .filter(|param| {
                            explicit.iter().zip(&function.generics).any(|(value, generic)| {
                                let head = generic.split(':').next().unwrap_or("").trim();
                                head == crate::types::type_param_name(param.name, param.index)
                                    && head == value.as_str()
                            })
                        })
                        .map(|param| param.index)
                        .collect();
                    indices.extend(extra);
                    indices
                };
                if !program.row_forwarding_coherent(key.id, operation, &formal_indices) {
                    supported = false;
                    break;
                }
                let mut params = Vec::new();
                let mut forward = Vec::new();
                let mut byte_prologues = Vec::new();
                let mut byte_writebacks = Vec::new();
                let operation_inputs = operation_input_parts(&operation.declaration);
                let display_adapter = function.display_fmt && operation.result == "str";
                for (index, (param, ty)) in function.params.iter().enumerate() {
                    if display_adapter && index == 1 {
                        continue;
                    }
                    let operation_index = if display_adapter && index > 1 {
                        index - 1
                    } else {
                        index
                    };
                    let operation_input = operation_inputs
                        .as_ref()
                        .and_then(|inputs| inputs.get(operation_index));
                    let operation_move = operation_input.is_some_and(|(mode, _)| *mode == "move ");
                    let operation_mut = operation_input.is_some_and(|(mode, _)| *mode == "mut ");
                    let mode = if operation_mut || function.effects.mutable.contains(&index) {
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
                    let byte_buffer = operation
                        .byte_buffer_args
                        .iter()
                        .find(|(input, _)| *input == index)
                        .map(|(_, assoc)| *assoc);
                    let mut byte_storage = None;
                    let mut adapted = None;
                    if let Some(assoc) = byte_buffer {
                        let Some(implemented) = implemented_type(tcx, implementor_ty, assoc) else {
                            supported = false;
                            break;
                        };
                        let ty::Array(_, len) = implemented.kind() else {
                            supported = false;
                            break;
                        };
                        let Some(width) = array_len(tcx, *len) else {
                            supported = false;
                            break;
                        };
                        let storage = format!("baByteBuffer{index}");
                        let input_at = format!("baByteIn{index}");
                        let output_at = format!("baByteOut{index}");
                        let bound = format!("baByteWidth{index}");
                        byte_prologues.push(format!(
                            "let {storage}: {ty} = [Option<u8>.None; {width}]"
                        ));
                        byte_prologues.push(format!("let {bound}: u64 = {width}"));
                        byte_prologues.push(format!("assert {bound} <= {param}.len()"));
                        byte_prologues.push(format!(
                            "for {input_at} in 0u64..{bound} {{ {storage}[{input_at}] = {param}[{input_at}] }}"
                        ));
                        // The mutable ABI sees a byte slice while the concrete
                        // method owns a fixed array. Copy in, pass the array
                        // as the mutable place, and commit the same extent.
                        byte_writebacks.push(format!(
                            "for {output_at} in 0u64..{bound} {{ {param}[{output_at}] = {storage}[{output_at}] }}"
                        ));
                        byte_storage = Some(storage);
                    } else if let Some(declared) = declared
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
                    if let Some(storage) = byte_storage {
                        forward.push(format!("mut {storage}"));
                    } else if let Some(adapter) = adapted {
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
                let body = if byte_prologues.is_empty() {
                    body
                } else {
                    byte_prologues.push(format!("defer {{ {} }}", byte_writebacks.join(" ")));
                    byte_prologues.push(body);
                    byte_prologues.join("\n")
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
            let lifted: Vec<String> = {
                let mut names: Vec<String> = operations
                    .values()
                    .flat_map(|operation| {
                        operation.method_types.iter().filter_map(|(name, ty)| {
                            matches!(ty.kind(), ty::Param(_)).then(|| name.clone())
                        })
                    })
                    .collect();
                names.sort();
                names.dedup();
                names
            };
            witness_arguments.extend(lifted.iter().cloned());
            let arguments = if witness_arguments.is_empty() {
                String::new()
            } else {
                format!("<{}>", witness_arguments.join(", "))
            };
            // Blood rejects an impl parameter that does not appear in the
            // implementor type, so a lifted operation on a non-parametric
            // implementor is witnessed only by the concrete rows collected
            // from the rendered instances below, never by a generic row.
            if !lifted.is_empty() && !implementor_ty.has_non_region_param() {
                continue;
            }
            let impl_generics = if lifted.is_empty() {
                String::new()
            } else {
                format!("<{}>", lifted.join(", "))
            };
            let definition = format!(
                "impl{impl_generics} {name}{arguments} for {implementor} {{\n    {}\n}}",
                methods.join("\n    ")
            );
            if !definitions.contains(&definition) {
                definitions.push(definition);
            }
        }
        // Parametric witness impls are emitted only for the exact implementors
        // the forwarding validation actually proved: live solver obligations
        // resolve to one impl each through the same selection the validation
        // uses, so the emission can never cover impls that were never
        // requested nor overlap the concrete rows, which are driven by their
        // own concrete witnesses.
        if !operations.is_empty() {
            let mut emitted_impls = std::collections::HashSet::new();
            for f in program.functions.values() {
                if f.todo.is_some() {
                    continue;
                }
                for &(owner, actual) in f
                    .solver_witnesses
                    .iter()
                    .chain(f.concrete_witnesses.iter())
                {
                    if owner != id {
                        continue;
                    }
                    let Some(imp) = program.selected_parametric_impl(id, actual) else {
                        continue;
                    };
                    // A concrete instantiation prefers the instance row,
                    // which forwards to the rendered instances; when no
                    // instance row is available the parametric forwarding
                    // remains the fallback exactly like validation accepts.
                    // The two never coexist for the same impl: Blood impls
                    // cannot overlap, so a parametric row is only ever
                    // emitted when no concrete row of the same impl is.
                    if !actual.has_non_region_param()
                        && emitted_impls.insert((imp, Some(actual)))
                        && let Some(definition) = program.instance_witness_definition(
                            id, imp, actual, &name, &associated, &operations,
                        )
                    {
                        if !definitions.contains(&definition) {
                            definitions.push(definition);
                        }
                        continue;
                    }
                    if emitted_impls.iter().any(|&(other, key)| other == imp && key.is_some()) {
                        continue;
                    }
                    if !emitted_impls.insert((imp, None)) {
                        continue;
                    }
                    if let Some(definition) = program.parametric_witness_definition_gated(
                        id, imp, &name, &associated, &operations, true,
                    ) {
                        if !definitions.contains(&definition) {
                            definitions.push(definition);
                        }
                    }
                }
            }
        }
    }
    // Concrete payloads are discovered while lowering specialized bodies.
    if let Some(declaration) = program.types.opaque_error_declaration() {
        definitions.push(declaration);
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
    // A clock consumer can inspect only is_ok(), leaving both payload
    // types implicit in the body but required by the service signature.
    let clock_used = used_external.contains("BaClock.since_unix_epoch(");
    for (name, declaration) in program.types.witness_declarations.borrow().iter() {
        if used_external.contains(name)
            || (clock_used && matches!(name.as_str(), "BaDuration" | "BaDurationError"))
        {
            definitions.push(declaration.clone());
        }
    }
    let scalars = ["bool", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f32", "f64"];
    if let Some(debug) = tcx.get_diagnostic_item(rustc_span::sym::Debug)
        && used_external.contains(&format!("{}.debug_text(", trait_name(tcx, debug)))
    {
        let name = trait_name(tcx, debug);
        definitions.push(format!("pub trait {name} {{ fn debug_text(value: Self) -> str from {{}} }}"));
        definitions.push(format!(
            "impl {name} for bool {{ fn debug_text(value: Self) -> str {{ if value {{ \"true\" }} else {{ \"false\" }} }} }}"
        ));
        for scalar in ["u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64"] {
            let target = if scalar.starts_with('i') { "i64" } else { "u64" };
            let value = if scalar == target { "value".into() } else { format!("value.to_{target}()") };
            definitions.push(format!(
                "impl {name} for {scalar} {{ fn debug_text(value: Self) -> str {{
    let text = \"\".clone()
    std.text.push_{target}(mut text, {value})
    text
}} }}"
            ));
        }
        for (width, scalar, helper) in [
            (ty::FloatTy::F32, "f32", "baFmtFloat32"),
            (ty::FloatTy::F64, "f64", "baFmtFloat"),
        ] {
            if !debug_floats.contains(&width) {
                continue;
            }
            for source in crate::helpers::sources(helper) {
                if emitted.insert(source.clone()) {
                    definitions.push(source);
                }
            }
            definitions.push(format!(
                "impl {name} for {scalar} {{ fn debug_text(value: Self) -> str {{
    let text = \"\".clone()
    {helper}(mut text, value, \"?\")
    text
}} }}"
            ));
        }
    }
    if let Some(freeze) = tcx.lang_items().freeze_trait()
        && used_external.contains(&trait_name(tcx, freeze))
    {
        let name = trait_name(tcx, freeze);
        definitions.push(format!("pub trait {name} {{}}"));
        // A shared read of String cannot mutate its bytes. Its Blood
        // representation can be borrowed here without making it Copy.
        for value in scalars.into_iter().chain(["str"]) {
            definitions.push(format!("impl {name} for {value} {{}}"));
        }
    }
    if let Some(copy) = tcx.lang_items().copy_trait()
        && used_external.contains(&trait_name(tcx, copy))
    {
        // Only concrete owned values can satisfy this borrow contract.
        // A Rust Copy does not dispatch through a user Clone implementation.
        // The bare trait can also appear as a witness bound even when a
        // destructured element is never read again, so emit it independently
        // of the copy_value/copy_result methods.
        let name = trait_name(tcx, copy);
        let mut methods = Vec::new();
        let mut implementations = Vec::new();
        let slice_cursor = used_external.contains("baSliceCursor<");
        if slice_cursor {
            // Detach a whole shared slice before returning the iterator. Blood
            // otherwise tracks a loop binding borrowed from a mutable cursor
            // through the surrounding Option payload.
            definitions.push(format!(
                "fn baSliceCursor<T: Copy + {name}>(items: [T]) -> (Vec<T>, (u64, u64)) from {{}} {{
    let data: Vec<T> = []
    for item in items {{ data.push({name}.copy_value(item)) }}
    (move data, (0u64, items.len()))
}}"
            ));
        }
        for (method, mode) in [("copy_value", ""), ("copy_result", "move ")] {
            if (slice_cursor && method == "copy_value")
                || used_external.contains(&format!("{name}.{method}("))
            {
                let signature = format!("fn {method}({mode}value: Self) -> Self");
                methods.push(format!("{signature} from {{}}"));
                implementations.push(format!("{signature} {{ value }}"));
            }
        }
        definitions.push(format!("pub trait {name} {{\n{}\n}}", methods.join("\n")));
        let body = implementations.join("\n");
        for scalar in scalars {
            definitions.push(format!(
                "impl {name} for {scalar} {{\n{body}\n}}"
            ));
        }
    }
    if used_external.contains("baTryArrayMut(") {
        definitions.extend(crate::helpers::sources("baTryArrayMut"));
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
