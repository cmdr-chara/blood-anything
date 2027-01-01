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
use rustc_middle::ty::adjustment::Adjust;
use rustc_middle::ty::consts::ConstExt;
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt, TypeckResults};
use rustc_span::kw;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
mod generic_impls;
mod forwarded_argument;
mod forwarded_result;
mod shared_item_impl;
mod buffered;
pub(crate) mod linked_projection;
mod error_source;
mod write_parts;
mod input_provider;
pub(crate) use generic_impls::covering_impl;
mod direct_result;
pub(crate) mod field_callback;
pub(crate) mod field_slice;
pub(crate) use field_slice::inert_debug as inert_debug_format;
pub(crate) mod entry_fold;
mod group_fold;
mod mapped_terminal;
mod format_iter;
mod pair_loan;
mod tuple_closure;
mod parallel_item;
mod enum_dispatch;
pub(crate) use group_fold::some_binding;
mod query;
pub mod quiet;
mod retained;
mod storage;
pub(crate) use retained::getter as shared_dependency_getter;
mod reference_field;
mod record_loan;
pub(crate) mod map_entry;
pub(crate) mod variant_slot;
mod row_cursor;
mod boxed_stream;
pub(crate) mod chunk_stream;
mod directional_chunks;
mod unsafe_bytes;
pub(crate) mod unsafe_outparams;
pub(crate) mod unsafe_utf8;
mod variant_output;
mod variant_loan;
pub(crate) mod initial_record;
use variant_output::VariantOutput;
mod virtual_input;
mod object_callback;
mod cursor;
pub(crate) mod cursor_loop;
pub(crate) use virtual_input::{FormatObject, GetterTransform, builtin_reborrow, mutable_object_argument, mutable_object_field, object_reborrow};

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

impl<'tcx> Key<'tcx> {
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

    // A partial instance for an adaptor's mutable cursor can keep the
    // callee's own parameters when its only substitution is I -> Cycle<I>.
    // The remaining bounds and method witnesses use the same indices.
    pub(crate) fn cycle_parameter(&self, tcx: TyCtxt<'tcx>) -> Option<ty::ParamTy> {
        let args = self.args?;
        if args.len() < 2 || !args.has_non_region_param()
            || args.len() != tcx.generics_of(self.id).count()
        {
            return None;
        }
        let identity = ty::GenericArgs::identity_for_item(tcx, self.id);
        let mut cycle = None;
        for (index, arg) in args.iter().enumerate() {
            let actual = arg.as_type()?;
            if arg == identity[index] {
                continue;
            }
            let ty::Adt(def, inner) = actual.kind() else { return None };
            if cycle.is_some() || def.did().krate != tcx.lang_items().iterator_trait()?.krate
                || crate::types::std_iter_adaptor(tcx, actual) != Some("cycle")
                || inner.len() != 1 || inner[0] != identity[index]
            {
                return None;
            }
            let ty::Param(param) = *inner.type_at(0).kind() else { return None };
            cycle = Some(param);
        }
        cycle
    }

    pub(crate) fn cycle_receiver(&self, tcx: TyCtxt<'tcx>, caller: DefId) -> Option<ty::ParamTy> {
        let cursor = self.cycle_parameter(tcx)?;
        let identity = ty::GenericArgs::identity_for_item(tcx, self.id);
        if identity != ty::GenericArgs::identity_for_item(tcx, caller) {
            return None;
        }
        let inputs = tcx.fn_sig(self.id).skip_binder().inputs().skip_binder();
        let [receiver] = inputs else { return None };
        let ty::Ref(_, inner, hir::Mutability::Mut) = receiver.kind() else { return None };
        let ty::Adt(_, fields) = inner.kind() else { return None };
        let param = identity.type_at(cursor.index as usize);
        let iterator = tcx.lang_items().iterator_trait()?;
        let clone = tcx.lang_items().clone_trait()?;
        (fields.contains(&param.into())
            && Function::implied_trait(tcx, self.id, iterator, param)
            && Function::implied_trait(tcx, caller, iterator, param)
            && Function::implied_trait(tcx, caller, clone, param))
            .then_some(cursor)
    }

    pub fn array_view(&self, index: usize) -> bool {
        index < 64 && self.array_views & (1u64 << index) != 0
    }
}

// Replace whole identifiers at once, so that a replacement is never
// itself replaced.
pub(crate) fn rename_words(text: &str, renames: &[(String, String)]) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut output = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let (head, tail) = if end == 0 {
            rest.split_at(rest.chars().next().map_or(0, char::len_utf8))
        } else {
            rest.split_at(end)
        };
        output.push_str(renames.iter().find(|(from, _)| from == head).map_or(head, |(_, to)| to));
        rest = tail;
    }
    output
}

pub(crate) fn std_io_trait(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && matches!(
            tcx.def_path_str(id).as_str(),
            "std::io::Read" | "std::io::Write" | "std::io::Seek" | "std::io::BufRead"
        )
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
    pub map_predicate: bool,
    // A shared success payload can move through the callback without Copy.
    // Its concrete representation must be proved when binding the callback.
    pub snapshot_param: Option<u32>,
    // Bare non-Copy inputs are consumed by the callback. Shared reference
    // inputs and Copy inputs keep Blood's default read convention.
    pub moves: Vec<bool>,
    pub exclusive: bool,
    pub result_view: Option<DefId>,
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
    // A probe-or-insert keyed loan. The expression ids are the probe key
    // and the inserted default; the last component is an inert owner
    // re-varianting performed before the probe.
    EnumVariantKeyedInsert(String, hir::HirId, usize, Option<String>, hir::HirId, Option<(String, hir::HirId)>),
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
    pub mapped_item: Option<MappedItem<'tcx>>,
    pub(crate) slice_reader: Option<crate::lower::SliceReader>,
    pub field_slice: Option<field_slice::FieldSlice<'tcx>>,
    pub(crate) entry_fold: Option<entry_fold::EntryFold<'tcx>>,
    pub(crate) group_fold: Option<group_fold::GroupFold>,
    pub(crate) query: Option<query::Query>,
    pub(crate) text_record: Option<(DefId, String)>,
    pub reference_field: Option<String>,
    pub reference_write: Option<reference_field::Write>,
    pub record_loan: Option<record_loan::Loan>,
    pub nested_loan: Option<record_loan::Nested>,
    pub wrapper_reborrow: bool,
    // At this Ok((value, self)) site the caller already owns the exclusive
    // place. Only the visitor's value travels back over the success channel.
    pub loan_pair: Option<hir::HirId>,
    pub regroup_body: Option<String>,
    pub boxed_stream_body: Option<String>,

    pub pod_rows: Option<crate::lower::PodRows>,
    pub chunk_stream_body: Option<String>,
    pub row_body: Option<row_cursor::RowBody>,
    pub chunk_builders: HashMap<hir::HirId, (&'tcx Expr<'tcx>, bool)>,
    pub returned_scan: Option<crate::lower::ReturnedScan<'tcx>>,
    pub map_entry: Option<map_entry::MapEntry<'tcx>>,
    pub variant_slot: Option<variant_slot::VariantSlot<'tcx>>,
    pub cursor_fields: Option<(String, String)>,
    pub stateful_reborrow: Option<(String, String, String)>,
    pub reference_receivers: HashSet<hir::HirId>,
    pub(super) cursor: Option<cursor::Cursor>,
    pub consuming_projection: Option<String>,
    pub format_iter: Option<format_iter::Plan>,
    pub pair_loan: Option<pair_loan::PairLoan>,
    pub cursor_constructor: Option<String>,
    pub cursor_witness: Option<String>,
    pub cursor_loop: Option<cursor_loop::Plan>,
    pub boxed_receiver: Option<hir::HirId>,
    // Direct Ok and None constructors never transport their opaque payload.
    pub output_constructor: Option<hir::HirId>,
    // Output-only enum variants also admit proven forwarding callers.
    pub variant_output: Option<VariantOutput>,
    // A single-variant loan with a fieldless state enum is split across
    // the boundary. The owner always stays in the first mutable argument.
    pub state_input: bool,
    pub state_mut: bool,
    pub state_output: bool,
    // Local result loan and the unique call that borrows the other field.
    pub result_loan: Option<(hir::HirId, hir::HirId)>,
    pub array_state: Option<(hir::HirId, Ty<'tcx>)>,
    pub state_methods: BTreeMap<String, crate::lower::StateMethod>,
    pub loan_operations: BTreeSet<crate::lower::LoanOperation>,
    pub erased_borrows: bool,
    // Exclusive loans that move their referent into the returned record.
    pub ceded: BTreeSet<usize>,
    pub fallback: Option<(usize, hir::HirId)>,
    pub format_object: Option<FormatObject>,
    pub virtual_calls: HashMap<hir::HirId, usize>,
    pub object_field: bool,
    pub object_forward: Option<object_callback::Forward>,
    pub object_callback: Option<object_callback::Callback>,
    pub mutable_virtual_calls: HashMap<hir::HirId, DefId>,
    pub object_names: HashMap<DefId, String>,
    pub shared_operation: Option<virtual_input::SharedOperation>,
    pub getter_transforms: HashMap<hir::HirId, GetterTransform<'tcx>>,
    pub forwarded_getter: Option<(DefId, hir::HirId)>,
    pub cell_setter: Option<crate::types::views::CellSetter<'tcx>>,
    pub rc_loan: Option<crate::types::views::RcLoan>,
    pub rc_dispatch: Option<crate::lower::RcDispatch>,
    pub box_dispatch: Option<crate::lower::BoxDispatch<'tcx>>,
    pub hook_dispatch: Option<crate::lower::HookDispatch>,
    pub callback_builder: Option<crate::lower::CallbackBuilder<'tcx>>,
    pub field_dispatch: Option<crate::lower::FieldDispatch>,
    pub buffer: Option<crate::lower::Buffer>,
    pub host_field: Option<crate::lower::HostField>,
    pub split_loan: Option<crate::lower::SplitLoan>,
    pub optional_reader: Option<crate::lower::OptionalReader>,
    pub staged_writer: Option<crate::lower::StagedWriter>,
    pub staged_reader: Option<crate::lower::StagedReader>,
    pub rc_projection: Option<crate::lower::RcProjection>,
    pub rc_owner: Option<crate::lower::RcOwner<'tcx>>,
    pub dynamic_field: Option<crate::lower::DynamicField<'tcx>>,
    pub(crate) buffered: Option<buffered::Plan<'tcx>>,
    pub cell_clone: Option<crate::lower::CellClone<'tcx>>,
    pub tagged_pair: Option<crate::lower::TaggedPair<'tcx>>,
    pub dynamic_output: Option<crate::lower::DynamicOutput<'tcx>>,
    pub indexed_read: Option<crate::lower::IndexedRead<'tcx>>,
    pub rc_slots: Option<crate::lower::RcSlots<'tcx>>,
    pub shared_write: Option<crate::lower::SharedWrite>,
    pub field_take: Option<crate::lower::FieldTake>,
    pub shared_read: Option<crate::lower::SharedRead<'tcx>>,
    pub thread_owner: Option<crate::lower::ThreadOwner>,
    pub thread_once: Option<crate::lower::ThreadOnce>,
    pub thread_notify: Option<crate::lower::ThreadNotify>,
    pub thread_load: Option<crate::lower::ThreadLoad>,
    // Qualified, linear result of a dependency's proven thread-local getter.
    pub imported_thread_ticket: Option<String>,
    pub any_type_id: Option<u128>,
    pub tuple_closure: Option<String>,
    pub(crate) enum_dispatch: Option<enum_dispatch::Dispatch>,
    pub static_object: Option<StaticObject>,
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
    // A repeated trait needs either a verified dispatch body or an exact
    // second projection for the callback. Concrete callers keep specializing.
    pub(crate) repeated_bound: bool,
    pub(crate) callback_projection: Option<Ty<'tcx>>,
    pub generics: Vec<String>,
    pub ordered: BTreeSet<u32>,
    // Type parameters for which the generated Blood signature requires Copy.
    // This includes both Rust Copy bounds and the conservative legacy fallback.
    pub copies: BTreeSet<u32>,
    // Borrowed key parameters of a String map are represented as text.
    pub text_queries: BTreeSet<u32>,
    // The defining workspace crate supplies the standard Into<String> impl.
    pub imported_into_string: Option<u32>,
    // Sole eager Into conversion of a by-value input to a shared-slice enum.
    pub slice_variant: Option<(u32, usize, hir::HirId, Ty<'tcx>)>,
    pub imported_path_view: Option<(u32, String)>,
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
    pub(crate) parallel_item: bool,
    pub mapped_terminal: Option<Key<'tcx>>,
    pub forwarded_argument: Option<ty::TraitRef<'tcx>>,
    pub callback_record: Vec<Ty<'tcx>>,
    // The body only builds a closure over its callbacks. The generated
    // function takes the closure's inputs too and returns its result.
    pub returned_closure: bool,
    // Iterator parameters received as a slice of their items.
    pub streams: HashMap<u32, ty::Ty<'tcx>>,
    // std::io::Read parameters received as the bytes a bridge has read.
    pub readers: HashSet<u32>,
    pub operations: Vec<Operation<'tcx>>,
    // Concrete local trait witnesses required by generic instantiations in
    // this body. Validation waits until every candidate method body exists.
    pub component_ops: Vec<crate::lower::ComponentOp>,
    pub component_name: String,
    pub component_body: String,
    pub component_calls: HashSet<usize>,
    pub chunk_loop_calls: HashSet<usize>,
    pub concrete_witnesses: Vec<(DefId, Ty<'tcx>)>,
    // rustc's track_caller context is explicit at the Blood boundary. This is
    // the appended parameter carrying the caller location, when required.
    pub caller_context: Option<usize>,
    pub output: String,
    pub loan_projection: Option<LoanProjection<'tcx>>,
    // Shared slice output tied to the sole shared input of the Rust
    // signature. Blood needs the provenance row to let the view escape.
    pub shared_view_input: Option<usize>,
    pub slice_view_sources: Vec<usize>,
    pub opaque_error_view: Option<String>,
    pub error_source: Option<String>,
    pub write_parts: std::cell::OnceCell<(Key<'tcx>, [String; 3])>,
    // A packed chain requires a proof of the projection before the backing
    // vector can be used as the source of a shared view or indexed loan.
    pub chain_view: Option<hir::Mutability>,
    pub chain_cursor: bool,
    pub link_view: Option<crate::lower::LinkView<'tcx>>,
    pub tree_delete: Option<crate::lower::TreeLookup<'tcx>>,
    pub tree_insert: Option<crate::lower::TreeLookup<'tcx>>,
    pub tree_write: Option<crate::lower::TreeLookup<'tcx>>,
    pub pointer_lookup: Option<crate::lower::PointerLookup<'tcx>>,
    pub pointer_cursor: Option<crate::lower::PointerCursor<'tcx>>,
    pub map_visit: Option<crate::lower::MapVisit>,
    pub table_capacity: Option<crate::lower::TableCapacity>,
    // A proven two-variant branch projection `match side { V1 => &mut self.f1,
    // V2 => &mut self.f2 }` over packed tree edges. Calls lower as atomic
    // conditional open/pack operations; the value never materializes.
    pub branch_choice: Option<BranchChoice>,
    pub mutable_view_output: bool,
    pub snapshot_text: bool,
    pub snapshot_borrows: bool,
    pub chunk_snapshot: Option<ChunkSnapshot>,
    pub snapshot_holder: Option<SnapshotHolder>,
    pub sibling_snapshot: Option<hir::HirId>,
    pub success_field: Option<(hir::HirId, String)>,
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
    // The defining crate proved that this imported Display only appends text.
    pub quiet_fmt: bool,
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

// The inputs whose lifetimes can reach a returned shared slice. Blood would
// otherwise tie the result to the first mutable parameter.
fn slice_view_sources<'tcx>(tcx: TyCtxt<'tcx>, key: Key<'tcx>) -> Vec<usize> {
    let sig = match key.args {
        Some(args) => tcx.fn_sig(key.id).instantiate(tcx, args),
        None => tcx.fn_sig(key.id).instantiate_identity(),
    }.skip_normalization().skip_binder();
    let ty::Ref(region, inner, hir::Mutability::Not) = *sig.output().kind() else { return Vec::new() };
    if !inner.is_slice() || region == tcx.lifetimes.re_static { return Vec::new(); }
    let sources: Vec<_> = sig.inputs().iter().enumerate().filter(|(_, input)| {
        input.walk().any(|part| part.as_region() == Some(region))
    }).map(|(index, _)| index).collect();
    let views = sources.iter().all(|&index| {
        sig.inputs()[index].is_ref()
    });
    if views { sources } else { Vec::new() }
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
    // The callee knows the original receiver's associated return type.
    // Normalize it before inserting Cycle<I>, whose additional I: Clone
    // constraint is established at the call site.
    if let Some(args) = key.args && key.cycle_parameter(tcx).is_some() {
        let sig = normalized_signature(tcx, Key::original(id))?;
        let sig = ty::EarlyBinder::bind(tcx, sig).instantiate(tcx, args).skip_normalization();
        if !sig.has_aliases() {
            return Ok(sig);
        }
    }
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

// A mutable callback input must be passed as a place, never a snapshot.
// Prove the sole use is the standard retain operation on the matching map.
fn forwards_map_predicate<'tcx>(
    types: &Types<'tcx>,
    id: DefId,
    index: u32,
    key: Ty<'tcx>,
    value: Ty<'tcx>,
) -> bool {
    let tcx = types.tcx;
    let body = tcx.hir_body_owned_by(id.expect_local());
    let check = tcx.typeck_body(body.id());
    let call = match body.value.kind {
        ExprKind::Block(block, _) if block.expr.is_none()
            && let [stmt] = block.stmts
            && let hir::StmtKind::Semi(expr) = stmt.kind => strip_trivial_hir(expr),
        _ => strip_trivial_hir(body.value),
    };
    let ExprKind::MethodCall(_, receiver, [arg], _) = call.kind else { return false };
    let Some(method) = check.type_dependent_def_id(call.hir_id) else { return false };
    let map = check.expr_ty(receiver).peel_refs();
    let Some((k, v)) = types.tree_map_parts(map) else { return false };
    !map.has_non_region_param()
        && tcx.item_name(method).as_str() == "retain"
        && tcx.trait_of_assoc(method).is_none()
        && tcx.impl_of_assoc(method).is_some_and(|imp| {
            tcx.type_of(imp).skip_binder().ty_adt_def() == map.ty_adt_def()
        })
        && tcx.erase_and_anonymize_regions(k) == key
        && tcx.erase_and_anonymize_regions(v) == value
        && matches!(check.expr_ty(arg).kind(), ty::Param(p) if p.index == index)
        && loan_path_local(check, arg).is_some_and(|binding| {
            body.params.iter().any(|p| binding_of_pattern(p.pat) == Some(binding))
        })
}

// A shared zero-argument Fn can be borrowed by Option::unwrap_or_else.
// No environment escapes, and only the missing arm invokes the callback.
fn borrowed_fallback<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    index: usize,
    input: Ty<'tcx>,
) -> Option<(String, hir::HirId)> {
    let tcx = types.tcx;
    let ty::Ref(_, object, hir::Mutability::Not) = *input.kind() else { return None };
    let ty::Dynamic(bounds, ..) = object.kind() else { return None };
    let principal = bounds.principal()?.skip_binder();
    if principal.def_id != tcx.lang_items().fn_trait()? || !principal.args.type_at(0).is_unit() {
        return None;
    }
    let output = bounds.projection_bounds().find_map(|bound| {
        let projection = bound.skip_binder();
        (tcx.parent(projection.def_id) == tcx.lang_items().fn_once_trait()?)
            .then(|| projection.term.as_type()).flatten()
    })?;
    let ty::Array(item, _) = *output.kind() else { return None };
    if !matches!(item.kind(), ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64)) {
        return None;
    }
    let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) =
        body.params[index].pat.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let used = std::cell::Cell::new(false);
    if !only_path_uses(body, binding, &|id| {
        let hir::Node::Expr(parent) = tcx.parent_hir_node(id) else { return false };
        let ExprKind::MethodCall(_, _, args, _) = parent.kind else { return false };
        let Some(method) = check.type_dependent_def_id(parent.hir_id) else { return false };
        if used.replace(true) || !args.iter().any(|arg| arg.hir_id == id) {
            return false;
        }
        if method.is_local() {
            let position = args.iter().position(|arg| arg.hir_id == id).unwrap() + 1;
            let Ok(sig) = normalized_signature(tcx, Key::original(method)) else { return false };
            return sig.inputs().get(position).is_some_and(|t|
                tcx.erase_and_anonymize_regions(*t) == tcx.erase_and_anonymize_regions(input));
        }
        types.is_option_method(method)
            && tcx.item_name(method).as_str() == "unwrap_or_else"
            && check.expr_ty(parent) == output
    }) || !used.get() {
        return None;
    }
    Some((format!("() -> {}", types.blood(output).ok()?), binding))
}

// Describe the Blood function type and which arguments the callback owns.
// Blood lets a function lend its own slice parameter to a function value only
// once: afterwards the parameter counts as read-only.
fn relends_parameter(tcx: TyCtxt<'_>, id: DefId, callback: u32) -> bool {
    struct Loans<'tcx> {
        typeck: &'tcx ty::TypeckResults<'tcx>,
        params: HashSet<hir::HirId>,
        callback: u32,
        loops: usize,
        seen: HashSet<hir::HirId>,
        repeated: bool,
    }
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Loans<'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if let hir::ExprKind::Call(callee, args) = expr.kind
                && let ty::Param(param) = self.typeck.expr_ty(callee).peel_refs().kind()
                && param.index == self.callback
            {
                for arg in args {
                    let mut place = arg;
                    while let hir::ExprKind::AddrOf(_, _, inner)
                    | hir::ExprKind::Unary(hir::UnOp::Deref, inner)
                    | hir::ExprKind::Index(inner, ..) = place.kind
                    {
                        place = inner;
                    }
                    if let hir::ExprKind::Path(hir::QPath::Resolved(_, path)) = place.kind
                        && let hir::def::Res::Local(local) = path.res
                        && self.params.contains(&local)
                    {
                        self.repeated |= self.loops > 0 || !self.seen.insert(local);
                    }
                }
            }
            let nested = matches!(expr.kind, hir::ExprKind::Loop(..) | hir::ExprKind::Closure(..));
            self.loops += usize::from(nested);
            hir::intravisit::walk_expr(self, expr);
            self.loops -= usize::from(nested);
        }
    }
    let Some(local) = id.as_local() else { return false };
    let Some(body) = tcx.hir_maybe_body_owned_by(local) else { return false };
    let mut params = HashSet::new();
    for param in body.params {
        param.pat.each_binding(|_, binding, _, _| {
            params.insert(binding);
        });
    }
    let mut loans = Loans {
        typeck: tcx.typeck(local), params, callback, loops: 0, seen: HashSet::new(), repeated: false,
    };
    hir::intravisit::Visitor::visit_expr(&mut loans, body.value);
    loans.repeated
}

fn callable<'tcx>(
    function: &Function<'tcx>,
    types: &Types<'tcx>,
    key: Key<'tcx>,
    param: &ty::GenericParamDef,
    direct: bool,
) -> Result<Option<Callable>, String> {
    let tcx = types.tcx;
    let id = key.id;
    let is_param = |t: ty::Ty<'tcx>| matches!(t.kind(), ty::Param(p) if p.index == param.index);
    let mut inputs = None;
    let mut output = None;
    let mut kinds = Vec::new();
    for clause in tcx.param_env(id).caller_bounds() {
        let clause = match key.args {
            Some(args) => ty::EarlyBinder::bind(tcx, clause)
                .instantiate(tcx, args).skip_normalization(),
            None => clause,
        };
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
    let normalize = |ty| match key.args {
        Some(_) => tcx.try_normalize_erasing_regions(
            ty::TypingEnv::post_analysis(tcx, id), ty::Unnormalized::new_wip(ty),
        ).map_err(|_| "unresolved callback type"),
        None => Ok(ty),
    };
    let ty::Tuple(raw_inputs) = normalize(inputs)?.kind() else {
        return Ok(None);
    };
    let inputs: Vec<_> = raw_inputs
        .iter()
        .map(|ty| tcx.erase_and_anonymize_regions(ty))
        .collect();
    // A higher-ranked FnOnce cannot return its argument's local Result loan.
    // The cursor moves into a temporary view, which the callback exclusively
    // borrows for its single invocation. Only the Result field comes back.
    if key.is_original() && kinds == [ty::ClosureKind::FnOnce]
        && matches!(output.kind(), ty::Param(_))
        && let ty::Tuple(args) = arguments.kind()
        && args.len() == 1
        && let ty::Adt(def, fields) = *args[0].kind()
        && fields.len() == 3 && fields.types().count() == 2
        && fields.regions().any(|r| matches!(r.kind(), ty::ReBound(..)))
        && let Ok(sig) = normalized_signature(tcx, key)
        && let [source, callback] = sig.inputs()
        && matches!(source.kind(), ty::Param(_)) && is_param(*callback)
        && let Some((ok, error)) = result_parts(tcx, sig.output())
        && ok == output && matches!(error.kind(), ty::Param(_))
        && let [input] = inputs.as_slice()
        && let Some((_, mapped)) = types.result_slot_with(def.did(), *input, |state, error_type| {
            if error_type != error { return Err("result callback error type".into()); }
            if state != *source && !matches!(state.kind(), ty::Alias(_, alias)
                if matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
                    if tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tcx.parent(def_id))
                        && tcx.item_name(def_id).as_str() == "IntoIter")
                    && alias.args.type_at(0) == *source)
            {
                return Err("result callback cursor".into());
            }
            function.blood_with_current_projections(types, state)
        })
    {
        return Ok(Some(Callable {
            text: format!("(mut {mapped}) -> {}", types.blood(output)?),
            exclusive: true,
            result_view: Some(def.did()),
            moves: vec![false],
            ..Callable::default()
        }));
    }
    let static_factory = inputs.is_empty() && types.static_handle(output).is_some();
    // A function value has no fail channel. Only the outer Result travels
    // as a value, and only its success payload can be a tied snapshot.
    let result = result_parts(tcx, output);
    // A callback that is only called keeps its state in the caller's captured
    // places, so an error leaves every update made before it visible there.
    if direct && key.args.is_none() && kinds.contains(&ty::ClosureKind::FnMut)
        && !kinds.contains(&ty::ClosureKind::Fn)
        && let Some((ok, error)) = result
        && ok.is_unit()
        && !types.borrowed(error)
        && !error.has_non_region_param()
        && let [input] = inputs.as_slice()
        && let ty::Ref(_, row, hir::Mutability::Mut) = *input.kind()
        && let ty::Slice(element) = *row.kind()
        && element.is_primitive()
        && !wide_int(element)
        && !relends_parameter(tcx, id, param.index)
    {
        return Ok(Some(Callable {
            text: format!("(mut {}) -> {}", types.blood(row)?, types.blood(output)?),
            exclusive: true,
            moves: vec![false],
            ..Callable::default()
        }));
    }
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
    let output = normalize(tcx.erase_and_anonymize_regions(erased_output))?;
    let env = ty::TypingEnv::post_analysis(tcx, id);
    if let [key_ref, value_ref] = inputs.as_slice()
        && let ty::Ref(_, key_ty, hir::Mutability::Not) = *key_ref.kind()
        && let ty::Ref(_, value_ty, hir::Mutability::Mut) = *value_ref.kind()
        && output.is_bool()
        && kinds.contains(&ty::ClosureKind::FnMut)
        && key.args.is_none()
        && forwards_map_predicate(types, id, param.index, key_ty, value_ty)
        && !wide_int(key_ty) && !wide_int(value_ty)
        && !types.borrowed(key_ty) && !types.borrowed(value_ty)
        && !types.has_observable_drop(key_ty, env)
        && !types.has_observable_drop(value_ty, env)
    {
        return Ok(Some(Callable {
            text: format!("({}, mut {}) -> bool", types.blood(key_ty)?, types.blood(value_ty)?),
            map_predicate: true,
            ..Callable::default()
        }));
    }
    // This callback borrows its first input for one call and returns
    // no loan. Transfer its other inputs by value.
    let exclusive = output.is_unit() && kinds.contains(&ty::ClosureKind::Fn)
        && matches!(inputs.first().map(|ty| ty.kind()),
            Some(ty::Ref(_, inner, hir::Mutability::Mut))
                if (direct && (matches!(inner.kind(), ty::Param(_))
                    || matches!(inner.kind(), ty::Adt(def, _)
                        if def.did().is_local() && !inner.has_non_region_param())))
                || (!direct && matches!(inner.kind(), ty::Adt(def, _)
                    if !def.did().is_local() && (inner.has_aliases() || (key.args.is_some() && !inner.has_non_region_param())))))
        && inputs[1..].iter().all(|ty| !ty.is_ref() && types.is_copy(*ty));
    let input_ok = |ty: ty::Ty<'tcx>| {
        let inner = ty.peel_refs();
        !crate::types::wide_int(inner)
            && !ty.has_escaping_bound_vars()
            && !inner.has_escaping_bound_vars()
            && (exclusive || !matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)))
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
        .map(|ty| !ty.is_ref() && (exclusive || !types.is_copy(ty.peel_refs())))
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
    // A by-value callback used only as a callee keeps one state slot for
    // every invocation. Copy arguments and results cannot retain that slot.
    let owned_copy_callback = direct && kinds.contains(&ty::ClosureKind::FnMut)
        && matches!(output.kind(), ty::Alias(..))
        && tcx.type_is_copy_modulo_regions(env, output)
        && inputs.iter().all(|&ty| !ty.is_ref() && tcx.type_is_copy_modulo_regions(env, ty));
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
            let generalized = kinds.contains(&ty::ClosureKind::Fn) || owned_copy_callback
                || ((mutable_receiver || exact_copy_projection_callback)
                    && kinds.contains(&ty::ClosureKind::FnMut));
            if (legacy || generalized) && let Some((_, name)) = function.nested_projections.get(&inner) {
                return Ok(name.clone());
            }
            if legacy || generalized {
                return Ok(projection_name(
                    tcx,
                    projection_owner_name(owner.name, owner.index),
                    def_id,
                ));
            }
        }
        // An owned Result may carry the associated item of an IntoIterator.
        // Both arms move their payload into the same accumulator callback.
        if kinds.contains(&ty::ClosureKind::FnMut)
            && matches!(inputs.as_slice(), [acc, item] if *acc == output && *item == ty
                && matches!(acc.kind(), ty::Param(_)))
            && let Some((ok, error)) = result_parts(tcx, ty)
            && matches!(error.kind(), ty::Param(_))
            && let ty::Alias(_, alias) = ok.kind()
            && let ty::AliasTyKind::Projection { def_id } = alias.kind
            && tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tcx.parent(def_id))
            && tcx.item_name(def_id).as_str() == "Item"
            && let ty::Param(owner) = alias.args.type_at(0).kind()
            && function.traits.contains(&(tcx.parent(def_id), owner.index))
        {
            return function.blood_with_current_projections(types, ty);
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
            if let ty::Ref(_, inner, hir::Mutability::Mut) = *ty.kind() {
                return function.blood_with_current_projections(types, inner).map(|ty| format!("mut {ty}"));
            }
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
        map_predicate: false,
        snapshot_param,
        moves,
        exclusive,
        result_view: None,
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

#[derive(PartialEq)]
pub(crate) enum CallbackUse {
    Direct,
    Parallel,
    Forwarded,
}

// A record carrying a single exclusive loan and Fn parameters need
// never be materialized. Its loan stays in the first argument slot and
// each callback becomes a trailing parameter, in declaration order.
fn callback_record<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<Vec<Ty<'tcx>>> {
    let tcx = types.tcx;
    if !key.is_original() || tcx.trait_of_assoc(key.id).is_some()
        || tcx.impl_of_assoc(key.id).is_some_and(|id| matches!(tcx.def_kind(id), DefKind::Impl { of_trait: true }))
    {
        return None;
    }
    let first = *sig.inputs().first()?;
    let record = match first.kind() {
        ty::Ref(_, inner, _) => *inner,
        _ => first,
    };
    let ty::Adt(def, args) = *record.kind() else {
        return None;
    };
    if !def.did().is_local() || !def.is_struct() || def.has_dtor(tcx)
        || types.names.contains_key(&def.did())
    {
        return None;
    }
    let fields: Vec<_> = def.non_enum_variant().fields.iter()
        .map(|field| field.ty(tcx, args).skip_normalization())
        .collect();
    let mut loans = fields.iter().filter(|ty| ty.is_ref());
    let ty::Ref(_, receiver, hir::Mutability::Mut) = *loans.next()?.kind() else {
        return None;
    };
    if fields.len() < 2 || loans.next().is_some() || !matches!(receiver.kind(), ty::Param(_)) {
        return None;
    }
    for &field in fields.iter().filter(|ty| !ty.is_ref()) {
        // Erase the callback's type parameter only when the rest of the
        // signature does not need to refer to its concrete type.
        if !matches!(field.kind(), ty::Param(_)) || field == receiver
            || sig.inputs()[1..].iter().chain([&sig.output()])
                .any(|ty| ty.walk().any(|arg| arg.as_type() == Some(field)))
        {
            return None;
        }
        let shared_fn = tcx.param_env(key.id).caller_bounds().any(|clause| {
            clause.as_trait_clause().is_some_and(|tr| {
                let tr = tr.skip_binder();
                tr.self_ty() == field
                    && tcx.fn_trait_kind_from_def_id(tr.def_id()) == Some(ty::ClosureKind::Fn)
            })
        });
        if !shared_fn {
            return None;
        }
    }
    Some(fields)
}

fn callable_parameter<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    index: u32,
) -> Option<CallbackUse> {
    // The generated signature drops the type of a returned closure.
    let opaque = matches!(sig.output().kind(), ty::Alias(..) | ty::Closure(..))
        && returned_closure(tcx, tcx.hir_body_owner_def_id(body.id()).to_def_id()).is_some();
    if !opaque && sig.output().walk().filter_map(|arg| arg.as_type()).any(
        |t| matches!(t.kind(), ty::Param(p) if p.index == index),
    ) {
        return None;
    }
    let (invoked, stored, usage) = callback_uses(tcx, body, index);
    // Invocation can erase a callback object received as `self` or `&mut
    // self`, but not one nested inside an ADT input: that parameter is still
    // needed to name the containing type even when a BaFn* witness calls it.
    let is = |t: Ty<'_>| matches!(t.kind(), ty::Param(p) if p.index == index);
    let within = |t: Ty<'_>| t.walk().filter_map(|arg| arg.as_type()).any(is);
    let receiver_parameter = sig.inputs().iter().any(|&t| is(t.peel_refs()))
        && sig.inputs().iter().all(|&t| is(t.peel_refs()) || !within(t));
    if stored {
        return None;
    }
    if whole_parameter(sig, index) {
        return Some(usage);
    }
    (invoked && receiver_parameter).then_some(CallbackUse::Forwarded)
}

// A repeated bound may reject the original signature before its callbacks
// are collected. Check the actual parameter use before retrying with only
// the callback left abstract. The partial signature checks its Fn contract.
pub(crate) fn retry_callback(tcx: TyCtxt<'_>, id: DefId, index: u32) -> bool {
    let Ok(sig) = normalized_signature(tcx, Key::original(id)) else {
        return false;
    };
    let body = tcx.hir_body_owned_by(id.expect_local());
    callable_parameter(tcx, body, sig, index).is_some()
}

pub(crate) fn item_callback<'tcx>(
    types: &Types<'tcx>,
    target: DefId,
    index: u32,
    actual: Ty<'tcx>,
) -> Option<(Callable, CallbackUse)> {
    let tcx = types.tcx;
    let ty::FnDef(id, args) = *actual.kind() else { return None };
    let original = normalized_signature(tcx, Key::original(target)).ok()?;
    let body = tcx.hir_body_owned_by(target.as_local()?);
    let usage = callable_parameter(tcx, body, original, index)?;
    if usage == CallbackUse::Forwarded || track_caller(tcx, id) {
        return None;
    }
    let key = Key { id, args: Some(args.skip_binder()), array_views: 0 };
    let sig = normalized_signature(tcx, key).ok()?;
    let [input] = sig.inputs() else { return None };
    let scalar = |t: Ty<'tcx>| t.is_primitive() && !t.is_str() && !crate::types::wide_int(t);
    if sig.safety().is_unsafe() || sig.c_variadic() || !scalar(*input) || !scalar(sig.output()) {
        return None;
    }
    let callback = Callable {
        text: format!("({}) -> {}", types.blood(*input).ok()?, types.blood(sig.output()).ok()?),
        map_predicate: false,
        snapshot_param: None,
        moves: vec![false],
        exclusive: false,
        result_view: None,
    };
    Some((callback, usage))
}

fn callback_uses<'a>(tcx: TyCtxt<'a>, body: &hir::Body<'a>, index: u32) -> (bool, bool, CallbackUse) {
    struct Scan<'a, 'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'a TypeckResults<'tcx>,
        index: u32,
        found: bool,
        stored: bool,
        direct: bool,
        parallel: bool,
    }
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Scan<'_, 'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if let ty::Param(param) = self.check.expr_ty(expr).kind()
                && param.index == self.index
                && !(matches!(expr.kind, ExprKind::Path(_))
                    && matches!(self.tcx.parent_hir_node(expr.hir_id),
                        hir::Node::Expr(parent) if matches!(parent.kind,
                            ExprKind::Call(fun, _) if fun.hir_id == expr.hir_id)))
            {
                self.direct = false;
            }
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
                    direct: true,
                    parallel: false,
                };
                hir::intravisit::Visitor::visit_expr(&mut nested, body.value);
                self.direct &= nested.direct && (!nested.found
                    || (!nested.parallel && parallel_item::mapped(self.tcx, self.check, expr)));
                self.parallel |= nested.found;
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
        direct: true,
        parallel: false,
    };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    let usage = if !scan.found || !scan.direct {
        CallbackUse::Forwarded
    } else if scan.parallel {
        CallbackUse::Parallel
    } else {
        CallbackUse::Direct
    };
    (scan.found, scan.stored, usage)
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

fn returned_receiver<'tcx>(
    body: &'tcx hir::Body<'tcx>,
    output: ty::Ty<'tcx>,
    inputs: &[ty::Ty<'tcx>],
) -> Option<hir::HirId> {
    struct Returns(bool);
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Returns {
        fn visit_expr(&mut self, e: &'tcx hir::Expr<'tcx>) {
            self.0 |= matches!(e.kind, hir::ExprKind::Ret(_));
            hir::intravisit::walk_expr(self, e);
        }
    }
    let first = body.params.first()?;
    let hir::PatKind::Binding(_, binding, _, None) = first.pat.kind else { return None };
    let mut tail = body.value;
    loop {
        tail = match tail.kind {
            hir::ExprKind::Block(block, None) => block.expr?,
            hir::ExprKind::DropTemps(inner) => inner,
            _ => break,
        };
    }
    let hir::ExprKind::Path(hir::QPath::Resolved(None, path)) = tail.kind else { return None };
    let mut returns = Returns(false);
    hir::intravisit::Visitor::visit_expr(&mut returns, body.value);
    (matches!(output.kind(), ty::Ref(_, _, hir::Mutability::Mut))
        && inputs.first() == Some(&output)
        && path.res == hir::def::Res::Local(binding)
        && !returns.0)
        .then_some(tail.hir_id)
}

// Partial reads see how the source splits its data, which the bytes a bridge
// collected up front no longer show.
fn reads_in_steps<'tcx>(tcx: TyCtxt<'tcx>, body: &'tcx hir::Body<'tcx>, index: u32) -> bool {
    struct Steps<'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'tcx ty::TypeckResults<'tcx>,
        index: u32,
        found: bool,
    }
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Steps<'tcx> {
        fn visit_expr(&mut self, e: &'tcx hir::Expr<'tcx>) {
            let source = |ty: ty::Ty<'tcx>| matches!(ty.kind(), ty::Param(p) if p.index == self.index);
            match e.kind {
                hir::ExprKind::MethodCall(_, receiver, ..) => {
                    self.found |= source(self.check.expr_ty(receiver).peel_refs())
                        && self.check.type_dependent_def_id(e.hir_id).is_some_and(|id| {
                            self.tcx.item_name(id).as_str() == "read"
                                && self.tcx.trait_of_assoc(id).is_some_and(|tr| is_io_read(self.tcx, tr))
                        });
                }
                hir::ExprKind::Call(fun, args) => {
                    self.found |= args.iter().any(|arg| source(self.check.expr_ty(arg)))
                        && self.check.expr_ty(e).ty_adt_def().is_some_and(|def| {
                            self.tcx.def_path_str(def.did()) == "std::io::BufReader"
                        })
                        && matches!(self.check.expr_ty(fun).kind(), ty::FnDef(..));
                }
                _ => (),
            }
            hir::intravisit::walk_expr(self, e);
        }
    }
    let mut steps = Steps { tcx, check: tcx.typeck_body(body.id()), index, found: false };
    hir::intravisit::Visitor::visit_expr(&mut steps, body.value);
    steps.found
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

// Only forward a generic tuple comparison if the two values can be
// materialized once without invoking a clone or retaining a loan.
pub(crate) fn copy_tuple_ne<'tcx>(tcx: TyCtxt<'tcx>, owner: DefId, ty: Ty<'tcx>) -> bool {
    matches!(ty.kind(), ty::Tuple(fields)
        if fields.len() >= 2
            && fields.iter().any(|field| matches!(field.kind(), ty::Param(_)))
            && fields.iter().all(|field| matches!(field.kind(), ty::Param(_))
                || field.is_primitive() && !wide_int(field))
            && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, owner), ty))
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
    pub fn slice_name(tcx: TyCtxt<'_>, method: DefId) -> String {
        format!(
            "BaSlice_{}_{}",
            trait_name(tcx, tcx.parent(method)),
            ident(tcx.item_name(method))
        )
    }

    pub fn name(self, tcx: TyCtxt<'_>) -> String {
        match self.slice {
            Some(method) => Self::slice_name(tcx, method),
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

    // Follow <P as Second>::B == ty and <I as First>::A == P. The chain must
    // be unique, otherwise the caller's parameter does not name one path.
    pub(crate) fn from_bounds<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, ty: Ty<'tcx>) -> Option<(Self, u32, ty::ParamTy)> {
        let sources = |term: Ty<'tcx>| {
            tcx.param_env(id).caller_bounds().filter_map(move |clause| {
                let bound = clause.as_projection_clause()?.skip_binder();
                let ty::Param(source) = *bound.projection_term.self_ty().kind() else { return None };
                (bound.term.as_type() == Some(term) && bound.projection_term.args.len() == 1)
                    .then(|| (bound.def_id(), source, bound.projection_term.self_ty()))
            }).collect::<Vec<_>>()
        };
        let mut paths = sources(ty).into_iter().flat_map(|(second, param, middle)| {
            sources(middle).into_iter().map(move |(first, root, _)| {
                (Self { prefix: None, first, second, owner: None }, root.index, param)
            })
        });
        let path = paths.next()?;
        paths.next().is_none().then_some(path)
    }

    pub(crate) fn second(self) -> DefId {
        self.second
    }

    pub(crate) fn into_iter(self, tcx: TyCtxt<'_>) -> bool {
        self.prefix.is_none() && self.owner.is_none()
            && tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tcx.parent(self.second))
            && tcx.item_name(self.second).as_str() == "IntoIter"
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

pub(crate) fn from_iterator_method(tcx: TyCtxt<'_>, method: DefId) -> bool {
    tcx.item_name(method).as_str() == "from_iter"
        && tcx.trait_of_assoc(method)
            .is_some_and(|tr| tcx.is_diagnostic_item(rustc_span::sym::FromIterator, tr))
}

// For I: Iterator the blanket IntoIterator implementation is the identity.
// The use scan and lowering must choose the same cursor and witness.
pub(crate) fn vec_from_iterator<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    input: Ty<'tcx>,
    output: Ty<'tcx>,
) -> Option<DefId> {
    let iterator = tcx.lang_items().iterator_trait()?;
    (matches!(input.kind(), ty::Param(_))
        && tcx.is_diagnostic_item(rustc_span::sym::Vec, output.ty_adt_def()?.did())
        && Function::implied_trait(tcx, owner, iterator, input))
        .then_some(iterator)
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

    fn record(&mut self, self_ty: ty::Ty<'tcx>, method_trait: DefId) {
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
        if is_io_read(self.tcx, method_trait)
            && let Some(inner) = crate::types::buffered_param(self.tcx, peeled)
            && let ty::Param(param) = inner.kind()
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
        // A Cycle partial instance calls next and clone on its inner
        // iterator. Both operations must already be visible in the caller.
        let key = Key { id: target, args: Some(args), array_views: 0 };
        if target.is_local() && propagates_body
            && let Some(param) = key.cycle_receiver(self.tcx, self.owner)
            && let Some(clone) = self.tcx.lang_items().clone_trait()
        {
            self.uses.insert((clone, param.index));
            self.edges.push((param.index, target, param.index));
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
            for param in body.params {
                let ty = check.pat_ty(param.pat);
                if let Some((path, _)) = NestedProjection::from_type(ty)
                    && path.prefix.is_none() && projection_copy(self.tcx, path.second())
                    && self.tcx.param_env(self.owner).caller_bounds().any(|clause|
                        clause.as_trait_clause().is_some_and(|bound| {
                            let bound = bound.skip_binder();
                            self.tcx.is_diagnostic_item(rustc_span::sym::Into, bound.def_id())
                                && bound.self_ty() == ty && bound.trait_ref.args.type_at(1).is_numeric()
                        }))
                {
                    nested.record_nested_projection(ty, None);
                }
            }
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
                // An inherent method can borrow a generic writer even if
                // the caller never invokes any of its methods directly.
                if let [arg] = args
                    && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    && method.is_local()
                    && self.tcx.trait_of_assoc(method).is_none()
                    && let Some((owner, param, _)) = mutable_object_argument(self.check, arg)
                {
                    self.uses.insert((owner, param.index));
                }
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    && let Some(tr) = self.tcx.trait_of_assoc(method)
                {
                    // A projected slice may live entirely in local bindings.
                    // Read-only inputs need the same scalar conversions,
                    // unless an equality already names the channel type.
                    if let ty::Ref(_, slice, mutability) = *self.check.expr_ty(expr).kind()
                        && let ty::Slice(element) = *slice.kind()
                        && let Some((path, index)) = NestedProjection::from_type(element)
                        && path.prefix.is_none()
                        && self.tcx.parent(path.second) == tr
                        && (mutability == hir::Mutability::Mut
                            || path.resolve(self.tcx, self.owner, self.tcx.generics_of(self.owner)
                                .param_at(index as usize, self.tcx)).is_some())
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
                    // Iterator::eq/eq_by consume the other iterator through
                    // IntoIterator inside the standard default body. That use
                    // is invisible in method syntax: the argument is a plain
                    // value. Record it exactly like an explicit conversion.
                    if Some(tr) == self.tcx.lang_items().iterator_trait()
                        && matches!(self.tcx.item_name(method).as_str(), "eq" | "eq_by" | "ne")
                        && let [other] = args
                        && let ty::Param(param) = self.check.expr_ty(other).peel_refs().kind()
                        && let Some(into_iterator) = self.tcx.get_diagnostic_item(rustc_span::sym::IntoIterator)
                    {
                        self.uses.insert((into_iterator, param.index));
                    }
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
                    // Zip borrows its right input for just one traversal. A
                    // later zip must resume the same cursor, including after
                    // a short left side or a break in the body.
                    if Some(tr) == self.tcx.lang_items().iterator_trait()
                        && self.tcx.item_name(method).as_str() == "zip"
                        && let [right] = args
                        && let hir::ExprKind::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, cursor) = right.kind
                        && let ty::Param(param) = self.check.expr_ty(cursor).kind()
                        && Function::implied_trait(self.tcx, self.owner, tr, self.check.expr_ty(cursor))
                    {
                        self.uses.insert((tr, param.index));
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
                    } else if crate::types::extend_singleton(self.tcx, self.check, method, args)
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
                    self.forward_edges(method, self.check.node_args(expr.hir_id), false);
                }
            }
            hir::ExprKind::Binary(_, left, right) | hir::ExprKind::AssignOp(_, left, right) => {
                if let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                    && let Some(tr) = self.tcx.trait_of_assoc(method)
                {
                    self.forward_edges(method, self.check.node_args(expr.hir_id), false);
                    let ty = self.check.expr_ty(left);
                    // Option<&H> forwards equality to H through two library
                    // impls. The generic function needs the payload witness.
                    let vec_eq_param = |value: ty::Ty<'tcx>| -> Option<ty::Ty<'tcx>> {
                        if let ty::Array(elem, _) = *value.peel_refs().kind() {
                            return Some(elem).filter(|elem| matches!(elem.kind(), ty::Param(_)));
                        }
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
                    } else if self.tcx.is_lang_item(tr, crate::LangItem::PartialEq)
                        && self.tcx.item_name(method).as_str() == "ne"
                        && ty == self.check.expr_ty(right)
                        && copy_tuple_ne(self.tcx, self.owner, ty)
                        && let ty::Tuple(fields) = ty.kind()
                    {
                        for field in fields.iter() {
                            self.record(field, tr);
                        }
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
                    if crate::lower::is_size_of(self.tcx, method)
                        && let Some(target) = args.skip_binder().types().next()
                        && let ty::Alias(_, alias) = target.kind()
                        && let ty::AliasTyKind::Projection { def_id } = alias.kind
                        && alias.args.len() == 1
                        && let ty::Param(param) = alias.args.type_at(0).kind()
                    {
                        self.uses.insert((self.tcx.parent(def_id), param.index));
                    }
                    if method.is_local()
                        && let [arg] = call_args
                        && let Some((owner, param, _)) = mutable_object_argument(self.check, arg)
                    {
                        self.uses.insert((owner, param.index));
                    }
                    if method.is_local()
                        && let [first, _, ..] = call_args
                        && let Some((owner, param, _)) = mutable_object_field(self.check, first)
                    {
                        self.uses.insert((owner, param.index));
                    }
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
                    // For a borrowed iterator or an owned exact cursor,
                    // the blanket conversion is the identity. Its implicit
                    // next already records Iterator on I. An additional
                    // IntoIterator witness would have no operation to emit.
                    if self.tcx.is_lang_item(method, crate::LangItem::IntoIterIntoIter)
                        && let [source] = call_args
                        && self.check.expr_ty(expr) == self.check.expr_ty(source)
                        && match self.check.expr_ty(source).kind() {
                            ty::Ref(_, inner, hir::Mutability::Mut) => matches!(inner.kind(), ty::Param(_)),
                            ty::Param(_) => crate::types::exact_size_iterator(self.tcx)
                                .is_some_and(|tr| Function::implied_trait(
                                    self.tcx, self.owner, tr, self.check.expr_ty(source),
                                )),
                            _ => false,
                        }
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
                    if from_iterator_method(self.tcx, method)
                        && let [input] = call_args
                        && let ty::Param(param) = self.check.expr_ty(input).kind()
                        && let Some(into_iter) = self.tcx.get_diagnostic_item(rustc_span::sym::IntoIterator)
                    {
                        let owner = vec_from_iterator(
                            self.tcx, self.owner, self.check.expr_ty(input), self.check.expr_ty(expr),
                        ).unwrap_or(into_iter);
                        self.uses.insert((owner, param.index));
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
                                || args.len() == 2
                                    && self.check.expr_ty(expr).is_integral()
                                    && args[1].as_type().is_some_and(|argument|
                                        linked_projection::output(self.tcx, tr, self_ty, argument).is_some())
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
            None => match arg.as_const() {
                Some(value) => !matches!(value.kind(), ty::ConstKind::Param(_)),
                None => arg.as_region().is_none(),
            },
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
            // Or only as an argument of a local trait bound, such as
            // P: FromColor<Luma<<I::Pixel as Pixel>::Subpixel>>.
            if let Some(bound) = clause.as_trait_clause()
                && let bound = bound.skip_binder()
                && bound.def_id().is_local()
            {
                for arg in bound.trait_ref.args.iter().skip(1).filter_map(|arg| arg.as_type()) {
                    for part in arg.walk().filter_map(|arg| arg.as_type()) {
                        scan.record_nested_projection(part, None);
                    }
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
            if callable_parameter(tcx, body, sig, callback.index).is_none() {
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
        _ => types
            .signature_type(arg_ty)
            .or_else(|_| propagation_composite_string(tcx, types, arg_ty))
            .map_err(|_| ()),
    }
}

// Structural rendering of composite types that contain a projection, for
// witness arguments like Option<(u64, Self::Item)>: the plain signature
// renderer refuses the nested alias, but the bound needs the exact shape
// with the projection rendered as its synthetic parameter name. Limited to
// tuples and the Option/Vec constructors so anything else keeps failing
// exactly as before.
fn propagation_composite_string<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    arg_ty: Ty<'tcx>,
) -> Result<String, ()> {
    match arg_ty.kind() {
        ty::Param(_) => propagation_type_string(tcx, types, arg_ty),
        ty::Alias(_, alias) if matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
                if !tcx.is_impl_trait_in_trait(def_id))
            && matches!(alias.args.type_at(0).kind(), ty::Param(_)) =>
        {
            propagation_type_string(tcx, types, arg_ty)
        }
        ty::Tuple(fields) if !fields.is_empty() => {
            let mut parts = Vec::new();
            for field in fields.iter() {
                parts.push(propagation_composite_string(tcx, types, field)?);
            }
            Ok(format!("({})", parts.join(", ")))
        }
        ty::Adt(def, args)
            if tcx.is_diagnostic_item(rustc_span::sym::Option, def.did())
                || tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) =>
        {
            let inner = propagation_composite_string(tcx, types, args.type_at(0))?;
            Ok(format!("{}<{}>", tcx.item_name(def.did()), inner))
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
    only_path_uses(body, binding, &|id| allowed.contains(&id))
}

fn only_path_uses<'tcx>(
    body: &'tcx hir::Body<'tcx>,
    binding: hir::HirId,
    allowed: &dyn Fn(hir::HirId) -> bool,
) -> bool {
    use hir::intravisit::{self, Visitor};
    struct Scan<'a> {
        binding: hir::HirId,
        allowed: &'a dyn Fn(hir::HirId) -> bool,
        used: bool,
    }
    impl<'tcx> Visitor<'tcx> for Scan<'_> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            match expr.kind {
                hir::ExprKind::Closure(..) => self.used = true,
                hir::ExprKind::Path(hir::QPath::Resolved(_, path))
                    if path.res == Res::Local(self.binding)
                        && !(self.allowed)(expr.hir_id) => self.used = true,
                _ => intravisit::walk_expr(self, expr),
            }
        }
    }
    let mut scan = Scan { binding, allowed, used: false };
    scan.visit_expr(body.value);
    !scan.used
}

// Even a mutable borrow can exchange the entire Drain with another owner
// through mem::swap. Allow only cursor observations, advances and forwarding
// to another checked local function with the same explicit loan type.
fn drain_borrow_uses<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    binding: hir::HirId,
) -> bool {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    only_path_uses(body, binding, &|id| {
        let hir::Node::Expr(parent) = tcx.parent_hir_node(id) else { return false };
        match parent.kind {
            ExprKind::MethodCall(_, receiver, [], _) if receiver.hir_id == id => {
                let Some(method) = check.type_dependent_def_id(parent.hir_id) else { return false };
                match (tcx.trait_of_assoc(method), tcx.item_name(method).as_str()) {
                    (None, "as_slice" | "as_str") => check.expr_ty(receiver).peel_refs().ty_adt_def()
                        .is_some_and(|def| def.did().krate == method.krate),
                    (Some(owner), "next" | "size_hint") => tcx.is_lang_item(owner, crate::LangItem::Iterator),
                    (Some(owner), "next_back" | "len") => {
                        tcx.crate_name(owner.krate).as_str() == "core"
                            && matches!(tcx.item_name(owner).as_str(), "DoubleEndedIterator" | "ExactSizeIterator")
                    }
                    _ => false,
                }
            }
            ExprKind::Call(fun, args) => {
                let ty::FnDef(target, _) = *check.expr_ty(fun).kind() else { return false };
                if !target.is_local() || tcx.def_kind(target) != DefKind::Fn {
                    return false;
                }
                let sig = tcx.fn_sig(target).instantiate_identity().skip_binder();
                args.iter().zip(sig.inputs()).any(|(arg, input)| {
                    arg.hir_id == id && matches!(input.kind(), ty::Ref(_, cursor, hir::Mutability::Mut)
                        if types.vec_drain_item(*cursor).is_some() || types.string_drain(*cursor))
                })
            }
            _ => false,
        }
    })
}

// A function whose whole body is a move closure over its own callback
// parameters. Building that closure has no effect of its own.
pub(crate) fn returned_closure<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
) -> Option<(&'tcx hir::Expr<'tcx>, &'tcx hir::Body<'tcx>)> {
    let local = id.as_local()?;
    if tcx.def_kind(id) != DefKind::Fn {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(local)?;
    let tail = direct_tail(body.value)?;
    let hir::ExprKind::Closure(closure) = tail.kind else { return None };
    let inner = tcx.hir_body(closure.body);
    let simple = |param: &hir::Param<'_>| matches!(param.pat.kind, PatKind::Binding(_, _, _, None));
    if !matches!(closure.kind, hir::ClosureKind::Closure)
        || !matches!(closure.capture_clause, hir::CaptureBy::Value { .. })
        || body.params.is_empty()
        || !body.params.iter().chain(inner.params).all(simple)
        || !inner.params.iter().all(|param| matches!(param.pat.kind,
            PatKind::Binding(hir::BindingMode::NONE, ..)))
        || !tcx.typeck_body(body.id()).expr_adjustments(tail).is_empty()
    {
        return None;
    }
    let mut names = HashSet::new();
    body.params.iter().chain(inner.params).all(|param| match param.pat.kind {
        PatKind::Binding(_, _, name, _) => names.insert(ident(name)),
        _ => false,
    }).then_some((tail, inner))
}

pub(crate) fn direct_tail<'a, 'tcx>(expr: &'a hir::Expr<'tcx>) -> Option<&'a hir::Expr<'tcx>> {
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

// Only a fixed slice parameter can supply the escaping storage. Keep
// wrapper provenance separate from the standalone cursor ABI.
fn chunk_source(tcx: TyCtxt<'_>, id: DefId, mutable: bool) -> Option<crate::types::ChunkSource> {
    let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
    let hir::ExprKind::Block(block, _) = body.value.kind else { return None };
    let tail = block.expr?;
    let ExprKind::Struct(_, [field], hir::StructTailExpr::None) = tail.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let def = check.expr_ty(tail).ty_adt_def()?;
    if !def.did().is_local() || !def.is_struct() || def.has_dtor(tcx)
    {
        return None;
    }
    let declared = def.non_enum_variant().fields.iter().next()?;
    let cursor = tcx.type_of(declared.did).instantiate_identity().skip_normalization();
    let is_chunk = if mutable {
        crate::types::is_chunks_exact_mut
    } else {
        crate::types::is_chunks_exact
    };
    let slice_method = if mutable { "chunks_exact_mut" } else { "chunks_exact" };
    let is_slice = if mutable { crate::types::mutable_slice } else { crate::types::shared_slice };
    if !is_chunk(tcx, cursor.ty_adt_def()?.did()) {
        return None;
    }
    let mut scan = HasReturn { found: false };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    if scan.found {
        return None;
    }
    let expr = field.expr;
    let hir::ExprKind::MethodCall(_, receiver, [_], _) = expr.kind else { return None };
    let method = check.type_dependent_def_id(expr.hir_id)?;
    if !inherent_slice_method(tcx, method, &[slice_method])
        || !is_chunk(tcx, check.expr_ty(expr).ty_adt_def()?.did())
        || !is_slice(check.expr_ty(receiver))
    {
        return None;
    }
    let root = loan_path_local(check, receiver)?;
    let input = body.params.iter().position(|param| {
        matches!(param.pat.kind, PatKind::Binding(hir::BindingMode::NONE, key, _, None) if key == root)
    })?;
    if body.params.iter().enumerate().any(|(i, p)| {
        i != input && !check.node_type(p.pat.hir_id).is_primitive()
    }) {
        return None;
    }
    Some(crate::types::ChunkSource { wrapper: def.did(), constructor: tail.hir_id, input })
}

pub struct ChunkSnapshot {
    pub site: hir::HirId,
    pub field: String,
}

pub struct SnapshotHolder {
    pub site: hir::HirId,
    pub source: SnapshotSource,
    pub field: hir::HirId,
}

#[derive(Clone, Copy)]
pub enum SnapshotSource {
    Chunks(DefId),
    ParallelSlice(DefId),
}

// Rayon borrows the full input slice. A regrouping expression already
// produces an owned vector, so retain it in the returned cursor.
fn parallel_snapshot<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    field: &Expr<'tcx>,
    element: Ty<'tcx>,
) -> Option<DefId> {
    let tcx = types.tcx;
    let ExprKind::MethodCall(_, input, [], _) = field.kind else { return None };
    let ExprKind::MethodCall(_, owner, [], _) = input.kind else { return None };
    let ty::Adt(cursor, args) = *check.expr_ty(field).kind() else { return None };
    let method = check.type_dependent_def_id(field.hir_id)?;
    let tr = tcx.trait_of_assoc(method)?;
    let lender = check.type_dependent_def_id(input.hir_id)?;
    if tr.is_local() || cursor.did().krate != tr.krate
        || tcx.def_path_str(tr) != "rayon::iter::IntoParallelRefIterator"
        || crate::types::parallel_slice_cursor(tcx, cursor.did()) != Some(hir::Mutability::Not)
        || tcx.item_name(method).as_str() != "par_iter"
        || args.types().next() != Some(element)
        || !check.expr_adjustments(field).is_empty()
        || !crate::types::shared_slice(check.expr_ty(input))
        || !matches!(check.expr_ty(input).peel_refs().kind(), ty::Slice(t) if *t == element)
        || !builtin_reborrow(check.expr_adjustments(input))
        || !builtin_reborrow(check.expr_adjustments(owner))
        || loan_path_local(check, owner).is_none()
        || !lender.is_local()
        || !crate::lower::returns_regrouped_slice(tcx, types, Key::original(lender))
    {
        return None;
    }
    Some(lender)
}

fn snapshot_record<'tcx>(types: &Types<'tcx>, ty: Ty<'tcx>) -> bool {
    matches!(ty.kind(), ty::Adt(def, args) if def.did().is_local() && def.is_struct()
        && !args.is_empty() && args.iter().all(|arg| arg.as_region().is_some()))
        && !types.is_partial_view(ty)
        && types.snapshot_borrowed_data(ty)
        && types.snapshot_cloneable_data(ty)
}

// A fallible operation on a separate mutable object may forward one
// immutable field on success. A single question-mark statement can only
// short-circuit with an error. Check its operand for explicit returns.
fn success_field<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<(hir::HirId, String)> {
    let tcx = types.tcx;
    let [owner, object] = sig.inputs() else { return None };
    let (output, _) = result_parts(tcx, sig.output())?;
    if !snapshot_record(types, *owner)
        || !matches!(object.kind(), ty::Ref(_, inner, hir::Mutability::Mut)
            if matches!(inner.kind(), ty::Dynamic(..)))
        || !types.snapshot_borrowed_data(output) || !types.snapshot_cloneable_data(output)
    {
        return None;
    }
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind
        else { return None };
    let ExprKind::Block(block, _) = body.value.kind else { return None };
    let [stmt] = block.stmts else { return None };
    let hir::StmtKind::Semi(action) = stmt.kind else { return None };
    let ExprKind::Match(head, _, hir::MatchSource::TryDesugar(_)) = action.kind else { return None };
    let mut exits = HasReturn { found: false };
    hir::intravisit::Visitor::visit_expr(&mut exits, head);
    let ExprKind::Call(ctor, [value]) = block.expr?.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(id, _) = *check.expr_ty(ctor).kind() else { return None };
    let ExprKind::Field(base, name) = value.kind else { return None };
    if exits.found || !tcx.is_lang_item(tcx.parent(id), crate::LangItem::ResultOk)
        || loan_path_local(check, base)? != root
        || !check.expr_adjustments(base).is_empty() || !check.expr_adjustments(value).is_empty()
    {
        return None;
    }
    Some((value.hir_id, ident(name)))
}

// A checked record may carry its consumed metadata alongside views
// returned by calls that inspected it. Blood would tie those results to
// a moved local. Pass the frozen metadata by read and copy it only into
// the success record. Restrict both records to lifetime-only parameters
// so snapshot_borrowed_data checks every instantiated field.
fn sibling_snapshot<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<hir::HirId> {
    let tcx = types.tcx;
    let [owner, data] = sig.inputs() else { return None };
    let (output, _) = result_parts(tcx, sig.output())?;
    if !snapshot_record(types, *owner) || !snapshot_record(types, output)
        || data.has_non_region_param() || !types.is_copy(*data)
        || !types.snapshot_borrowed_data(*data)
    {
        return None;
    }
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = body.params[0].pat.kind
        else { return None };
    let ExprKind::Block(block, _) = body.value.kind else { return None };
    let ExprKind::Call(ctor, [record]) = block.expr?.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(id, _) = *check.expr_ty(ctor).kind() else { return None };
    let ExprKind::Struct(_, fields, hir::StructTailExpr::None) = record.kind else { return None };
    if !tcx.is_lang_item(tcx.parent(id), crate::LangItem::ResultOk)
        || !fields.iter().all(|f| loan_path_local(check, f.expr).is_some()
            && check.expr_adjustments(f.expr).is_empty())
        || fields.iter().filter(|f| check.expr_ty(f.expr).walk()
            .any(|arg| arg.as_region().is_some())).count() < 2
    {
        return None;
    }
    let field = fields.iter().find(|f| loan_path_local(check, f.expr) == Some(root))?;
    only_path_uses(body, root, &|id| id == field.expr.hir_id
        || matches!(tcx.parent_hir_node(id), hir::Node::Expr(parent)
            if matches!(parent.kind, ExprKind::Field(..)))).then_some(field.expr.hir_id)
}

// One owned cursor and scalar metadata can cross the return boundary
// together. Require the direct factory proof again on the producer so
// forwarding chains cannot assume a different representation recursively.
fn snapshot_holder<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    output: Ty<'tcx>,
) -> Option<(SnapshotHolder, String)> {
    let tcx = types.tcx;
    let tail = direct_tail(body.value)?;
    let ExprKind::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else { return None };
    let ty::Adt(def, args) = *output.kind() else { return None };
    if !def.is_struct() || !def.did().is_local() || def.has_dtor(tcx)
        || args.len() != 2 || args[0].as_region().is_none()
    {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    let ty::Adt(_, outer) = *check.expr_ty(tail).kind() else { return None };
    if outer.len() != 2 || !check.expr_adjustments(tail).is_empty() {
        return None;
    }
    let element = types.blood(args[1].as_type()?).ok()?;
    let name = types.name(def.did()).ok()?;
    let holder = |field, source| {
        Some((SnapshotHolder { site: tail.hir_id, source, field }, format!("BaOwned_{name}<{element}>")))
    };
    if let Some(field) = fields.iter().find(|f| !check.expr_ty(f.expr).is_integral())
        && let Some(lender) = parallel_snapshot(types, check, field.expr, outer[1].as_type()?)
        && fields.iter().all(|f| f.expr.hir_id == field.expr.hir_id
            || (check.expr_ty(f.expr).is_integral() && check.expr_adjustments(f.expr).is_empty()))
    {
        let mut scan = HasReturn { found: false };
        hir::intravisit::Visitor::visit_expr(&mut scan, tail);
        if scan.found {
            return None;
        }
        return holder(field.expr.hir_id, SnapshotSource::ParallelSlice(lender));
    }
    let mut values = fields.iter().map(|f| f.expr).filter(|e| !scalar_capture(check, e));
    let field = values.next()?;
    let ExprKind::MethodCall(_, receiver, [], _) = field.kind else { return None };
    let ty::Adt(_, inner) = *check.expr_ty(field).kind() else { return None };
    if values.next().is_some() || !check.expr_adjustments(field).is_empty()
        || !builtin_reborrow(check.expr_adjustments(receiver))
        || loan_path_local(check, receiver).is_none()
        || inner.len() != 2 || inner[1] != outer[1]
    {
        return None;
    }
    let source = check.type_dependent_def_id(field.hir_id)?;
    if tcx.trait_of_assoc(source).is_some() {
        return None;
    }
    let callee = tcx.hir_maybe_body_owned_by(source.as_local()?)?;
    let sig = normalized_signature(tcx, Key::original(source)).ok()?;
    chunk_snapshot(types, callee, sig.output())?;
    holder(field.hir_id, SnapshotSource::Chunks(source))
}

// A converted shared slice lives in a temporary Vec. Validate the exact
// chunk factory so the result can retain that Vec and the cursor metadata.
fn chunk_snapshot<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    output: Ty<'tcx>,
) -> Option<(ChunkSnapshot, String)> {
    let tcx = types.tcx;
    let tail = direct_tail(body.value)?;
    let ExprKind::Call(fun, [first, ..]) = tail.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let ty::FnDef(factory, _) = *check.expr_ty(fun).kind() else { return None };
    let ty::Adt(def, args) = *output.kind() else { return None };
    if !matches!(fun.kind, ExprKind::Path(_))
        || !matches!(first.kind, ExprKind::MethodCall(..))
        || !crate::types::shared_slice(check.expr_ty(first))
        || !check.expr_adjustments(tail).is_empty()
        || args.len() != 2 || args[0].as_region().is_none()
    {
        return None;
    }
    let source = chunk_source(tcx, factory, false)?;
    let lender = check.type_dependent_def_id(first.hir_id)?;
    let ty::Adt(_, raw_args) = *check.expr_ty(tail).kind() else { return None };
    let ty::Slice(element) = *check.expr_ty(first).peel_refs().kind() else { return None };
    let mut scan = HasReturn { found: false };
    hir::intravisit::Visitor::visit_expr(&mut scan, tail);
    if source.wrapper != def.did() || source.input != 0
        || scan.found || raw_args[1].as_type() != Some(element)
        || !builtin_reborrow(check.expr_adjustments(first))
        || !crate::lower::returns_regrouped_slice(tcx, types, Key::original(lender))
    {
        return None;
    }
    let field = ident(def.non_enum_variant().fields.iter().next()?.name);
    let element = types.blood(args[1].as_type()?).ok()?;
    Some((ChunkSnapshot { site: tail.hir_id, field }, format!("BaOwnedChunks<{element}>")))
}

// A linear tuple map may pass along an IterMut item or wrap the entire
// borrowed chunk in a new iterator. Every sibling is a pure scalar read.
#[derive(Clone, Copy)]
pub enum MappedLoan<'tcx> {
    Item { cursor: &'tcx Expr<'tcx>, reverse: bool },
    Slice { source: &'tcx Expr<'tcx>, iterator: hir::HirId },
}

#[derive(Clone, Copy)]
pub struct MappedItem<'tcx> {
    pub site: hir::HirId,
    pub forward: Option<(hir::HirId, DefId)>,
    pub loan: MappedLoan<'tcx>,
    pub fields: &'tcx [Expr<'tcx>],
    pub item: usize,
    pub input: usize,
}

fn scalar_capture<'tcx>(check: &TypeckResults<'tcx>, expr: &Expr<'tcx>) -> bool {
    if !check.expr_ty(expr).is_primitive() || !check.expr_adjustments(expr).is_empty() {
        return false;
    }
    let mut place = expr;
    while let ExprKind::Field(base, _) = place.kind {
        if !builtin_reborrow(check.expr_adjustments(base)) {
            return false;
        }
        place = base;
    }
    matches!(place.kind, ExprKind::Lit(_)) || loan_path_local(check, place).is_some()
}

fn mapped_slice_record<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    record: &Expr<'tcx>,
    binding: hir::HirId,
) -> Option<hir::HirId> {
    let ExprKind::Struct(_, fields, hir::StructTailExpr::None) = record.kind else { return None };
    let def = check.expr_ty(record).ty_adt_def()?;
    if !def.did().is_local() || !def.is_struct() || def.has_dtor(types.tcx) {
        return None;
    }
    let mut iterator = None;
    for field in fields {
        let expr = field.expr;
        if scalar_capture(check, expr) {
            continue;
        }
        let ExprKind::MethodCall(_, slice, [], _) = expr.kind else { return None };
        if loan_path_local(check, slice)? != binding
            || !crate::types::mutable_slice(check.expr_ty(slice))
            || !inherent_slice_method(types.tcx, check.type_dependent_def_id(expr.hir_id)?, &["iter_mut"])
            || !check.expr_adjustments(expr).is_empty()
            || iterator.replace(expr.hir_id).is_some()
        {
            return None;
        }
        types.mutable_slice_iter_element(check.expr_ty(expr))?;
    }
    iterator
}

fn mapped_item<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<MappedItem<'tcx>> {
    let tcx = types.tcx;
    let ExprKind::Block(block, _) = body.value.kind else { return None };
    let tail = block.expr?;
    let ExprKind::MethodCall(_, source, [mapper], _) = tail.kind else { return None };
    let ExprKind::MethodCall(_, cursor, [], _) = source.kind else { return None };
    let ExprKind::Closure(closure) = mapper.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let map = check.type_dependent_def_id(tail.hir_id)?;
    if !types.is_option_method(map) || tcx.item_name(map).as_str() != "map" {
        return None;
    }
    let cursor_ty = check.expr_ty(cursor).peel_refs();
    let element = types.mutable_slice_iter_element(cursor_ty);
    let next = check.type_dependent_def_id(source.hir_id)?;
    let owner = tcx.trait_of_assoc(next)?;
    let reverse = match tcx.item_name(next).as_str() {
        "next" if tcx.is_lang_item(owner, crate::LangItem::Iterator) => false,
        "next_back" if tcx.crate_name(owner.krate).as_str() == "core"
            && tcx.item_name(owner).as_str() == "DoubleEndedIterator" => true,
        _ => return None,
    };
    if check.node_args(source.hir_id).type_at(0) != cursor_ty {
        return None;
    }
    let mut base = cursor;
    while let ExprKind::Field(parent, _) = base.kind {
        if !builtin_reborrow(check.expr_adjustments(parent)) {
            return None;
        }
        base = parent;
    }
    let root = loan_path_local(check, base)?;
    let input = body.params.iter().position(|p| {
        matches!(p.pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None) if id == root)
            && matches!(check.node_type(p.pat.hir_id).kind(), ty::Ref(_, _, hir::Mutability::Mut))
    })?;
    let callback = tcx.hir_body(closure.body);
    let [param] = callback.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else { return None };
    let ExprKind::Tup(fields) = strip_trivial_hir(callback.value).kind else { return None };
    let mut mapped = None;
    for (index, field) in fields.iter().enumerate() {
        if scalar_capture(check, field) {
            continue;
        }
        let loan = if let Some(element) = element {
            if loan_path_local(check, field)? != binding || !matches!(check.expr_ty_adjusted(field).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == element)
            {
                return None;
            }
            MappedLoan::Item { cursor, reverse }
        } else {
            let iterator = mapped_slice_record(types, check, field, binding)?;
            MappedLoan::Slice { source, iterator }
        };
        if mapped.replace((index, loan)).is_some() {
            return None;
        }
    }
    let mut scan = HasReturn { found: false };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    if scan.found || fields.len() < 2 {
        return None;
    }
    let (item, loan) = mapped?;
    Some(MappedItem { site: tail.hir_id, forward: None, loan, fields, item, input })
}

// A direct forwarding call preserves the same unique input. No temporary
// cursor or effectful conversion may intervene at this boundary.
fn forwarded_mapped_item<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<MappedItem<'tcx>> {
    let tail = direct_tail(body.value)?;
    let ExprKind::Call(function, args) = tail.kind else { return None };
    let ExprKind::Path(ref path) = function.kind else { return None };
    let check = types.tcx.typeck_body(body.id());
    let Res::Def(DefKind::Fn, target) = check.qpath_res(path, function.hir_id) else { return None };
    let mut proof = mapped_item(types, types.tcx.hir_maybe_body_owned_by(target.as_local()?)?)?;
    let arg = args.get(proof.input)?;
    let root = loan_path_local(check, arg)?;
    if !builtin_reborrow(check.expr_adjustments(arg))
        || !matches!(check.expr_ty(arg).kind(), ty::Ref(_, _, hir::Mutability::Mut))
        || args.iter().enumerate().any(|(i, e)| i != proof.input && !check.expr_ty(e).is_primitive())
    {
        return None;
    }
    proof.input = body.params.iter().position(|param| {
        matches!(param.pat.kind, PatKind::Binding(hir::BindingMode::NONE, key, _, None) if key == root)
    })?;
    proof.forward = Some((tail.hir_id, target));
    Some(proof)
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
    if !crate::types::is_chunks_exact(tcx, def.did())
        && !crate::types::is_chunks_exact_mut(tcx, def.did())
    {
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
    let (field, ty) = borrowed_field(tcx, method, mutability)?;
    ty.is_array().then_some(field)
}

pub(crate) fn borrowed_field<'tcx>(
    tcx: TyCtxt<'tcx>,
    method: DefId,
    mutability: hir::Mutability,
) -> Option<(String, Ty<'tcx>)> {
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
    {
        return None;
    }
    Some((ident(field), check.expr_ty(place)))
}

pub(crate) fn loan_initializer<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    output: Ty<'tcx>,
) -> Option<Option<(rustc_span::Symbol, rustc_span::Symbol, bool)>> {
    use hir::ExprKind as E;
    let tcx = types.tcx;
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
        return None;
    };
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    if !block.stmts.is_empty() {
        return None;
    }
    let value = block.expr?;
    let E::Struct(_, fields, hir::StructTailExpr::None) = value.kind else {
        return None;
    };
    // A stateful cursor owns a boolean alongside the reborrow. Pass
    // its literal initializer separately so the visitor can build the
    // cursor without copying or moving the exclusive referent.
    let (field, initial_flag) = match fields {
        [field] => (field, None),
        [first, second] => {
            let name = types.exclusive_loan(output)?;
            let (field, state) = if first.ident.name == name {
                (first, second)
            } else if second.ident.name == name {
                (second, first)
            } else {
                return None;
            };
            let E::Lit(literal) = state.expr.kind else { return None };
            let rustc_ast::LitKind::Bool(flag) = literal.node else { return None };
            (field, Some((field.ident.name, state.ident.name, flag)))
        }
        _ => return None,
    };
    let E::Path(ref path) = field.expr.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    if check.qpath_res(path, field.expr.hir_id) != Res::Local(key)
        || !builtin_reborrow(check.expr_adjustments(field.expr))
        || check.expr_ty(value).ty_adt_def()? != output.ty_adt_def()?
    {
        return None;
    }
    Some(initial_flag)
}

// A transparent wrapper may cross the boundary as a view only if its sole
// field is the original exclusive loan. Check the generic declaration too:
// substitution must not make two distinct parameters accidentally equal.
fn wrapper_reborrow<'tcx>(types: &Types<'tcx>, id: DefId, body: &'tcx hir::Body<'tcx>) -> bool {
    let tcx = types.tcx;
    let sig = tcx.fn_sig(id).instantiate_identity().skip_normalization().skip_binder();
    let [input] = sig.inputs() else { return false };
    let ty::Ref(_, inner, hir::Mutability::Mut) = *input.kind() else { return false };
    let ty::Adt(def, args) = *sig.output().kind() else { return false };
    // A fully represented record can occupy the unit array
    // directly, without moving or cloning any of its fields.
    let addressable = match *inner.kind() {
        ty::Param(_) => true,
        ty::Adt(record, params) => record.is_struct()
            && record.did().is_local()
            && !record.has_dtor(tcx)
            && !record.repr().packed()
            && if params.is_empty() {
                // A concrete scalar record is addressable as one value.
                // No field needs lifetime erasure or a projected view.
                record.all_fields().all(|field| {
                    field.ty(tcx, params).skip_normalization().is_primitive()
                })
            } else {
                params.iter().all(|p| p.as_type().is_some_and(|t| matches!(t.kind(), ty::Param(_))))
            }
            && !types.is_partial_view(inner)
            && types.name(record.did()).is_ok(),
        _ => false,
    };
    if !addressable || crate::types::loan_wrapper_inner(tcx, sig.output()) != Some(inner)
        || def.non_enum_variant().fields.raw[0].ty(tcx, args).skip_normalization() != *input
    {
        return false;
    }
    let [param] = body.params else { return false };
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = param.pat.kind else {
        return false;
    };
    let check = tcx.typeck_body(body.id());
    // Only peel empty blocks. In particular, an explicit .use on a
    // wrapper could run an implementation of Clone.
    let mut tail = body.value;
    while let ExprKind::Block(block, _) = tail.kind
        && block.stmts.is_empty()
        && let Some(value) = block.expr
    {
        tail = value;
    }
    let field = match tail.kind {
        ExprKind::Struct(_, [field], hir::StructTailExpr::None) => field.expr,
        ExprKind::Call(fun, [field])
            if matches!(fun.kind, ExprKind::Path(ref path)
                if matches!(check.qpath_res(path, fun.hir_id), Res::Def(DefKind::Ctor(..), _))) => field,
        _ => return false,
    };
    if check.expr_ty(tail).ty_adt_def() != Some(def)
        || !builtin_reborrow(check.expr_adjustments(field))
    {
        return false;
    }
    let mut source = field;
    while let ExprKind::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = source.kind {
        let ExprKind::Unary(hir::UnOp::Deref, base) = place.kind else { return false };
        if check.type_dependent_def_id(place.hir_id).is_some()
            || !check.expr_adjustments(base).is_empty()
        {
            return false;
        }
        source = base;
    }
    matches!(source.kind, ExprKind::Path(ref path)
        if check.qpath_res(path, source.hir_id) == Res::Local(root))
}

pub(crate) fn loan_path_local<'tcx>(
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

pub(crate) type BranchChoice = [(String, String); 2];

// A mutable projection selecting one of two packed branch fields through a
// match on a Copy enum parameter: every arm returns `&mut self.<field>` for
// a distinct field of the owner, both typed exactly as the instantiated
// output payload. Variants and fields are proven distinct separately,
// custom derefs are rejected, the selector must be Copy without a drop,
// and every shape detail comes from rustc DefIds.
fn branch_choice_loan<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    body: &hir::Body<'tcx>,
    tail: &hir::Expr<'tcx>,
    root: hir::HirId,
    owner: Ty<'tcx>,
    payload: Ty<'tcx>,
) -> Option<BranchChoice> {
    let hir::ExprKind::Match(scrutinee, arms, hir::MatchSource::Normal) = tail.kind else {
        return None;
    };
    if arms.len() != 2 || body.params.len() != 2 {
        return None;
    }
    let mut scrutinee = scrutinee;
    while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = scrutinee.kind {
        scrutinee = inner;
    }
    // No custom deref may appear on the scrutinee path.
    if check.expr_adjustments(scrutinee).iter().any(|adj| {
        matches!(adj.kind, ty::adjustment::Adjust::Deref(ty::adjustment::DerefAdjustKind::Overloaded(_)))
    }) {
        return None;
    }
    let PatKind::Binding(_, side_binding, _, None) = body.params[1].pat.kind else {
        return None;
    };
    if loan_path_local(check, scrutinee) != Some(side_binding) {
        return None;
    }
    let side_ty = check.expr_ty(scrutinee);
    let ty::Adt(side_def, _) = *side_ty.kind() else {
        return None;
    };
    if !side_def.is_enum() || side_def.variants().len() != 2
        || side_def.variants().iter().any(|variant| !variant.fields.is_empty())
    {
        return None;
    }
    // The selector type must be Copy without a drop: the conditional
    // lowering copies the discriminant to select the branch, and a drop
    // could observe the selection.
    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id.to_def_id());
    if !tcx.type_is_copy_modulo_regions(env, side_ty)
        || side_ty.needs_drop(tcx, env)
        || side_def.has_dtor(tcx)
    {
        return None;
    }
    let ty::Adt(owner_def, owner_args) = *owner.kind() else {
        return None;
    };
    if !types.binary_trees.contains_key(&owner_def.did()) {
        return None;
    }
    let mut projections = Vec::new();
    let mut variants = Vec::new();
    let mut fields = Vec::new();
    for arm in arms {
        if arm.guard.is_some() {
            return None;
        }
        let variant_ctor = |pat: &hir::Pat<'tcx>| -> Option<DefId> {
            let path = match pat.kind {
                PatKind::Expr(pat_expr) => match pat_expr.kind {
                    hir::PatExprKind::Path(ref path) => path,
                    _ => return None,
                },
                PatKind::TupleStruct(ref path, [], _) | PatKind::Struct(ref path, [], _) => path,
                _ => return None,
            };
            match check.qpath_res(path, pat.hir_id) {
                Res::Def(DefKind::Ctor(_, _), ctor) => Some(tcx.parent(ctor)),
                Res::Def(DefKind::Variant, variant) => Some(variant),
                _ => return None,
            }
        };
        let variant = variant_ctor(arm.pat)?;
        if tcx.parent(variant) != side_def.did() {
            return None;
        }
        let mut arm_body = arm.body;
        while let hir::ExprKind::DropTemps(inner) | hir::ExprKind::Use(inner, _) = arm_body.kind {
            arm_body = inner;
        }
        let inner = if let hir::ExprKind::Block(block, None) = arm_body.kind {
            if !block.stmts.is_empty() {
                return None;
            }
            block.expr?
        } else {
            arm_body
        };
        let hir::ExprKind::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = inner.kind
        else {
            return None;
        };
        let hir::ExprKind::Field(base, field) = place.kind else {
            return None;
        };
        // No adjustments on the place, no custom deref on the base path:
        // both would interpose user code between the loan and the field.
        if !check.expr_adjustments(place).is_empty()
            || !check.expr_adjustments(base).iter().all(|adj| {
                matches!(
                    adj.kind,
                    ty::adjustment::Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin)
                        | ty::adjustment::Adjust::Borrow(_)
                )
            })
            || loan_path_local(check, base) != Some(root)
        {
            return None;
        }
        // The field belongs to the owner, is a packed branch edge, and its
        // type instantiated with the owner's arguments is exactly the loan
        // payload.
        let field_index = check.field_index(place.hir_id);
        let field_def = owner_def.non_enum_variant().fields[field_index].did;
        if tcx.parent(field_def) != owner_def.did() {
            return None;
        }
        let field_ty = tcx
            .type_of(field_def)
            .instantiate(tcx, owner_args)
            .skip_normalization();
        if field_ty != payload || types.binary_edge(owner, field.name).is_none() {
            return None;
        }
        variants.push(variant);
        fields.push(field_def);
        projections.push((ident(tcx.item_name(variant)), ident(field)));
    }
    // Variants and fields must each be distinct across the two arms; pair
    // comparison alone would miss a repeated variant or a repeated field.
    if variants[0] == variants[1] || fields[0] == fields[1] {
        return None;
    }
    projections.try_into().ok()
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

// Borrow the stored error itself. Dereferencing a Box<dyn Error> here
// only projects its payload, so neither a clone nor a host call is needed.
fn opaque_error_view<'tcx>(
    types: &Types<'tcx>,
    body: &hir::Body<'tcx>,
    input: Ty<'tcx>,
    output: Ty<'tcx>,
) -> Option<String> {
    use hir::{BorrowKind::Ref, ExprKind as E, Mutability::Not, UnOp::Deref};
    let tcx = types.tcx;
    let ty::Ref(_, referent, Not) = *types.option_payload(output)?.kind() else {
        return None;
    };
    let ty::Ref(_, owner, Not) = *input.kind() else { return None };
    let ty::Adt(adt, _) = *owner.kind() else { return None };
    if !matches!(referent.kind(), ty::Dynamic(..))
        || !tcx.is_diagnostic_item(rustc_span::Symbol::intern("Error"), crate::types::dynamic(referent)?)
        || !adt.is_struct()
        || !adt.did().is_local()
        || types.is_partial_view(owner)
    {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    let [param] = body.params else { return None };
    let root = entry_fold::by_value(param.pat)?;
    let E::Match(scrutinee, [a, b], hir::MatchSource::Normal) = direct_tail(body.value)?.kind else {
        return None;
    };
    let E::AddrOf(Ref, Not, field) = scrutinee.kind else { return None };
    let E::Field(base, name) = field.kind else { return None };
    let payload = types.option_payload(check.expr_ty(field))?;
    if loan_path_local(check, base) != Some(root)
        || check.expr_ty_adjusted(base) != owner
        || !types.opaque_error_box(payload)
        || a.guard.is_some()
        || b.guard.is_some()
    {
        return None;
    }
    let (absent, present) = if loan_option_none(tcx, check, a.body) { (a, b) } else { (b, a) };
    let PatKind::Expr(none) = absent.pat.kind else { return None };
    let hir::PatExprKind::Path(ref path) = none.kind else { return None };
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, none.hir_id) else { return None };
    if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionNone)
        || !loan_option_none(tcx, check, absent.body)
    {
        return None;
    }
    let binding = some_binding(tcx, check, present.pat)?;
    let E::Call(fun, [arg]) = present.body.kind else { return None };
    let E::Path(ref path) = fun.kind else { return None };
    let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, fun.hir_id) else { return None };
    let E::AddrOf(Ref, Not, object) = arg.kind else { return None };
    let E::Unary(Deref, boxed) = object.kind else { return None };
    let E::Unary(Deref, local) = boxed.kind else { return None };
    (tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
        && loan_path_local(check, local) == Some(binding)
        && check.expr_ty(boxed) == payload)
        .then(|| ident(name))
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
    if matches!(*output.kind(), ty::Ref(_, payload, hir::Mutability::Mut) if payload == owner)
        && body.params.len() == 2
        && owner.ty_adt_def().is_some_and(|def| def.is_enum())
        && !sig.inputs_and_output.iter().any(|ty| ty.has_non_region_param())
        && let Some(kind) = variant_loan::insertion(types, check, body, root, owner)
    {
        return Some(LoanProjection { input: input_index, payload: owner, kind });
    }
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
        // A direct field path through local records is stable under
        // substitution. Use the existing copy-out/writeback protocol only
        // for payloads whose type parameters are represented as Copy.
        let payload = types.mutable_loan_payload(output)?;
        let ty::Adt(def, _) = payload.kind() else {
            return None;
        };
        let tail = direct_tail(body.value)?;
        let hir::ExprKind::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = tail.kind else {
            return None;
        };
        if !def.is_struct()
            || !def.did().is_local()
            || !types.is_copy(payload)
            || types.borrowed(payload)
            || payload.has_aliases()
            || !builtin_reborrow(check.expr_adjustments(tail))
            || !check.expr_adjustments(place).is_empty()
            || !field_slice::field_of(check, place, root)
        {
            return None;
        }
        let fields = loan_field_path(check, place, root)?;
        return (!fields.is_empty()).then_some(LoanProjection {
            input: input_index,
            payload,
            kind: LoanProjectionKind::Field(fields),
        });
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
        // A specialized &mut T can forward its one-element slice. Lower
        // checks the resolved callee and lender for every return path.
        && (indexed_loan_tail(tail)
            || (!optional && key.args.is_some()
                && matches!(tail.kind, hir::ExprKind::MethodCall(_, receiver, _, _)
                    if loan_path_local(check, receiver) == Some(root))
                && normalized_signature(tcx, Key::original(key.id)).is_ok_and(|sig|
                    matches!(sig.output().kind(), ty::Ref(_, inner, hir::Mutability::Mut)
                        if matches!(inner.kind(), ty::Param(_))))))
    {
        return Some(LoanProjection {
            input: input_index,
            payload,
            kind: LoanProjectionKind::Indexed(root),
        });
    }
    let tail = direct_tail(body.value)?;
    if !matches!(tail.kind, hir::ExprKind::Match(..)) {
        if payload == owner && body.params.len() == 2
            && let Some(kind) = forwarded_keyed_loan(types, check, body, tail, input_index, owner)
        {
            return Some(LoanProjection { input: input_index, payload, kind });
        }
        if optional {
            return None;
        }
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
        if matches!(arm.pat.kind, PatKind::Wild)
            && (loan_option_none(tcx, check, arm.body)
                || (!optional && variant_loan::inert_panic(types, check, arm.body, key.id)))
        {
            none = true;
        } else if optional && let Some((name, _)) = loan_some_binding(tcx, check, arm) {
            if none {
                return None;
            }
            if variant.replace(name).is_some() || indexed.is_some() {
                return None;
            }
        } else if payload == owner
            && body.params.len() == 2
            && let Some(kind) =
                loan_indexed_variant_binding(tcx, types, check, arm, owner, body, optional)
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
    optional: bool,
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
    if !optional {
        if types.handwritten_clone_data(owner) {
            return None;
        }
        if let hir::ExprKind::Block(block, _) = body.kind {
            // Only drop inert length reads of the exact borrowed vector.
            for stmt in block.stmts {
                let hir::StmtKind::Let(local) = stmt.kind else { return None };
                let init = local.init?;
                let hir::ExprKind::MethodCall(_, receiver, [], _) = init.kind else { return None };
                let method = check.type_dependent_def_id(init.hir_id)?;
                let imp = tcx.impl_of_assoc(method)?;
                let target = tcx.type_of(imp).instantiate_identity().skip_normalization();
                if local.els.is_some() || loan_path_local(check, receiver) != Some(key)
                    || tcx.trait_of_assoc(method).is_some()
                    || !target.ty_adt_def().is_some_and(|def| tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()))
                    || tcx.item_name(method).as_str() != "len"
                {
                    return None;
                }
            }
            body = block.expr?;
        }
        let hir::ExprKind::MethodCall(_, lookup, [fallback], _) = body.kind else { return None };
        let method = check.type_dependent_def_id(body.hir_id)?;
        let hir::ExprKind::Closure(closure) = fallback.kind else { return None };
        if !types.is_option_method(method)
            || check.expr_ty(fallback).needs_drop(tcx, ty::TypingEnv::post_analysis(tcx, closure.def_id))
            || tcx.item_name(method).as_str() != "unwrap_or_else"
            || !variant_loan::inert_panic(types, check, tcx.hir_body(closure.body).value, closure.def_id.to_def_id())
        {
            return None;
        }
        body = lookup;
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
    if !optional || !check.expr_ty(index).peel_refs().is_str()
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
    // A direct keyed lookup has no statements; the insertion shape may have
    // its proven inert owner replacement before the same match tail. The
    // projection call below validates those statements: here the match tail
    // only proves that this callee is not itself a forwarder, so projection
    // recursion cannot cycle.
    let hir::ExprKind::Block(block, _) = callee.value.kind else {
        return None;
    };
    let callee_tail = block.expr;
    // The result of a non-optional mutable-reference forward is often an
    // implicit builtin reborrow (`*&mut T` spelled by rustc's adjustments).
    // That reborrow is the same loan; any other adjustment can change the
    // value and rejects the composition.
    let adjustments = check.expr_adjustments(tail);
    let transparent_result = adjustments.is_empty()
        || matches!(adjustments, [deref, borrow]
            if matches!(deref.kind, Adjust::Deref(ty::adjustment::DerefAdjustKind::Builtin))
                && matches!(borrow.kind, Adjust::Borrow(_)));
    if !callee_tail.is_some_and(|tail| matches!(tail.kind, hir::ExprKind::Match(..)))
        || !transparent_result
        || actual.iter().any(|arg| adjusted_deref(check, arg))
    {
        return None;
    }
    let sig = tcx.fn_sig(id).instantiate(tcx, instance.args).skip_binder();
    let key = Key { id, args: None, array_views: 0 };
    let loan = loan_projection(tcx, types, key, sig)?;
    let (variant, param, field) = match loan.kind {
        LoanProjectionKind::EnumVariantKeyed(variant, Some(_), param, field)
        | LoanProjectionKind::EnumVariantKeyedInsert(variant, _, param, field, ..) => {
            (variant, param, field)
        }
        _ => return None,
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

pub enum StaticObject {
    Named(String),
    Promoted(String),
}

// A shared static unit struct needs no allocation or field snapshot. Preserve
// the static definition separately from its concrete type: distinct statics
// of a ZST may even have the same address. The slot selects the original
// Rust static within this build, and is never used as pointer equality.
fn static_object<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    output: Ty<'tcx>,
) -> Option<(String, StaticObject)> {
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
    let resolution = check.qpath_res(path, place.hir_id);
    let ty::Adt(def, args) = *check.expr_ty(place).kind() else {
        return None;
    };
    if !def.did().is_local()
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
    // A promoted unit constructor has no named storage or destructor.
    // Use the ordinary trait dispatch enum only for a registered concrete
    // implementation, with no trait arguments or associated bindings.
    if let Res::Def(DefKind::Ctor(hir::def::CtorOf::Struct, hir::def::CtorKind::Const), ctor) = resolution {
        let tr = principal.def_id;
        let name = types.name(tr).ok()?;
        if tcx.parent(ctor) != def.did()
            || !principal.args.is_empty()
            || types.blood(object).ok()? != name
            || !types.implementations.get(&tr)?.iter().any(|&imp| {
                tcx.type_of(imp).instantiate_identity().skip_normalization() == check.expr_ty(place)
            })
        {
            return None;
        }
        let value = format!("{{ {name}.As{concrete}({concrete} {{}}) }}");
        return Some((name, StaticObject::Promoted(value)));
    }
    let Res::Def(DefKind::Static { .. }, item) = resolution else {
        return None;
    };
    if !item.is_local() || tcx.is_mutable_static(item) || tcx.is_thread_local_static(item) {
        return None;
    }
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
        StaticObject::Named(format!("{{ {name} {{ slot: {slot}u64, value: {concrete} {{}} }} }}")),
    ))
}

impl<'tcx> Function<'tcx> {
    fn argument_mode(&self, index: usize) -> &'static str {
        if self.effects.mutable.contains(&index) {
            "mut "
        } else if self.owned.contains(&index) {
            "move "
        } else {
            ""
        }
    }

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
        let arity_matches = if matches!(operation.witness, Some(crate::lower::Witness::MapExchange(_))) {
            self.params.len() == 1
        } else if display_adapter {
            self.params.len() == operation.arg_count + 1
        } else {
            self.params.len() == operation.arg_count
        };
        self.todo.is_none()
            && !self.erased_borrows
            && !self.wrapper_reborrow
            && self.loan_pair.is_none()
            && self.stateful_reborrow.is_none()
            && self.regroup_body.is_none()
            && self.row_body.is_none()
            && self.chunk_builders.is_empty()
            && self.map_entry.is_none()
            && self.cursor_fields.is_none()
            && self.tagged_pair.is_none()
            && self.output_constructor.is_none()
            && self.variant_output.is_none()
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

    // Rust Copy on the record only copies its references. Blood stores
    // the referents inline, so check the instantiated fields too, including
    // fields hidden behind a local wrapper or a lifetime parameter.
    fn copy_record_snapshot(&self, types: &Types<'tcx>, ty: Ty<'tcx>, depth: usize) -> bool {
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        if depth > 64 || !def.did().is_local() || !def.is_struct() || !types.is_copy(ty) {
            return false;
        }
        def.all_fields().all(|field| {
            let field = field.ty(types.tcx, args).skip_normalization();
            match field.kind() {
                ty::Ref(_, inner, hir::Mutability::Not) => match inner.kind() {
                    ty::Param(p) => self.copies.contains(&p.index),
                    _ => types.is_copy(*inner) && types.owned_snapshot_data(*inner),
                },
                ty::Adt(..) => self.copy_record_snapshot(types, field, depth + 1),
                _ => field.is_primitive(),
            }
        })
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
        if key.args.is_none() && tcx.generics_of(id).count() > 0 {
            Self::check_projection_names(tcx, id, sig)?;
        }
        if crate::types::contains_opaque_trait_return(tcx, sig.output()) {
            return Err("opaque trait method return".into());
        }
        if let Some(loan) = record_loan::nested(types, key) {
            self.params = loan.params.clone();
            if key.args.is_none() {
                self.generics.push("BaTarget".into());
            }
            if loan.mutable {
                self.effects.mutable.insert(0);
            }
            self.output = self.params[0].1.clone();
            self.shared_view_input = Some(0);
            self.nested_loan = Some(loan);
            return Ok(());
        }
        if let Some((owner, path, element)) = reference_field::mutable_parameter(types, key) {
            self.params.push(("this".into(), format!("{owner}<[{element}]>")));
            self.generics.push(element.clone());
            self.effects.mutable.insert(0);
            self.output = format!("[{element}]");
            self.shared_view_input = Some(0);
            self.reference_field = Some(path);
            return Ok(());
        }
        if let Some((owner, path, output)) = reference_field::shared_record(types, key) {
            self.params.push(("this".into(), owner));
            self.output = output;
            self.shared_view_input = Some(0);
            self.reference_field = Some(path);
            self.erased_borrows = true;
            return Ok(());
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
        // A raw-link write requires the dedicated body proof below. Never
        // send it through ordinary lowering or a MIR fallback.
        self.tree_write = crate::lower::TreeLookup::write_input(types, sig);
        if sig.safety().is_unsafe()
            && unsafe_outparams.is_empty()
            && self.tree_write.is_none()
            && byte_cursor_input.is_none()
            && !unsafe_utf8::proven(types, id)
            && !crate::lower::shared_read_wrapper(types, id, sig)
        {
            if !self.field_slice.as_ref().is_some_and(|view| view.unchecked_write())
                && !crate::lower::static_handle_writer(types, id)
                && !crate::lower::atomic_store_wrapper(tcx, id)
            {
                return Err("unsafe or variadic function".into());
            }
            // Preserve caller obligations for synchronization and unchecked ranges.
            self.effects.needs.insert("std.Unsafe".into());
        }
        let body = tcx.hir_body_owned_by(id.expect_local());
        if let Some(adapter) = crate::lower::ThreadOnce::prove(tcx, key, sig) {
            adapter.signature(self);
            self.thread_once = Some(adapter);
            return Ok(());
        }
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
        // An equality like T::Item = I::Item belongs to this function
        // only, including when a partial instance requests a new signature.
        types.projection_substitutions.borrow_mut().clear();
        types.projection_types.borrow_mut().clear();
        types.nested_projections.borrow_mut().clear();
        if let Some(plan) = pair_loan::prove(types, key, body, sig, self) {
            self.pair_loan = Some(plan);
            return Ok(());
        }
        if let Some(plan) = format_iter::prove(types, key, body, sig, self) {
            self.format_iter = Some(plan);
            return Ok(());
        }
        if let Some(code) = cursor::constructor(types, key, body, sig, self) {
            self.cursor_constructor = Some(code);
            return Ok(());
        }
        if let Some(rows) = crate::lower::PodRows::prove(tcx, key, sig, body) {
            rows.signature(self);
            self.pod_rows = Some(rows);
            return Ok(());
        }
        if let Some(code) = crate::lower::mutable_regroup(types, key, sig, self) {
            self.regroup_body = Some(code);
            return Ok(());
        }
        if let Some((owner, row)) = directional_chunks::step(types, key, sig, body) {
            self.params.push(("this".into(), owner));
            self.effects.mutable.insert(0);
            self.shared_view_input = Some(0);
            self.output = row.output.clone();
            self.row_body = Some(row);
            return Ok(());
        }
        if let Some(row) = row_cursor::prove(types, key, sig, body, "this") {
            self.params.push(("this".into(), types.blood(sig.inputs()[0].peel_refs())?));
            if row.lends {
                self.effects.mutable.insert(0);
                self.shared_view_input = Some(0);
            }
            self.output = row.output.clone();
            self.row_body = Some(row);
            return Ok(());
        }
        if let Some(proof) = enum_dispatch::prove(types, key, sig, body) {
            proof.signature(types, self);
            self.enum_dispatch = Some(proof);
            return Ok(());
        }
        if let Some(proof) = tuple_closure::prove(tcx, key, sig, body) {
            proof.signature(types, self);
            return Ok(());
        }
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
        let cycle = key.cycle_parameter(tcx);
        let generics = tcx.generics_of(id);
        self.repeated_bound =
            key.args.is_none() && crate::types::repeated_parameterized_bound(types, id);
        if self.repeated_bound && let Some(selected) = forwarded_argument::select(types, id) {
            self.forwarded_argument = Some(selected);
            self.repeated_bound = false;
        }
        if self.repeated_bound && (tcx.def_kind(id) != DefKind::Fn || generics.count() != 1) {
            self.callback_projection = Some(self.split_callback_projection(types, id).ok_or(REPEATED_BOUND)?);
            // Preserve any fixed input projection in the original signature.
            // Its scalar equality and conversion bounds travel together.
            sig = tcx.instantiate_bound_regions_with_erased(
                tcx.fn_sig(id).instantiate_identity().skip_normalization(),
            );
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
            // IntoIterator has two linked projections. The nested cursor's
            // layout and its Iterator witness both depend on the sibling Item,
            // even when only IntoIter occurs in the function signature.
            for &(path, index) in &uses.nested {
                if path.into_iter(tcx)
                    && let Some(item) = associated_types(tcx, tcx.parent(path.second))
                        .into_iter().find(|&id| tcx.item_name(id).as_str() == "Item")
                {
                    paths.push((NestedProjection { second: item, ..path }, index));
                }
            }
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
        // A terminal shared loan from an indexed map can cross the
        // boundary as a Copy payload. Keep the input iterator affine.
        let map_snapshot = option_ref_copy_param(tcx, sig.output()).filter(|&item| {
            sig.inputs().iter().any(|input| {
                types.map_tree_args(*input).is_some_and(|args| args.type_at(1) == item)
            })
        });
        self.callback_record = callback_record(types, key, sig).unwrap_or_default();
        let whole = |index| whole_parameter(sig, index);
        for i in 0..generics.count() {
            let param = generics.param_at(i, tcx);
            if let Some(view) = &self.field_slice
                && (view.container == i || (key.is_original()
                    && matches!(view.result, field_slice::ViewResult::Mutation)
                    && view.args[i].as_type().is_some_and(|t| types.vec_element(t).is_some())))
            {
                if view.element_range() && key.args.is_none() {
                    self.generics.push(type_param_name(param.name, param.index));
                }
                continue;
            }
            match param.kind {
                // A partial instance still declares each identity parameter
                // (and its associated types) at the original rustc index.
                ty::GenericParamDefKind::Type { .. }
                    if key.args.is_some_and(|args| {
                        !matches!(args.type_at(i).kind(), ty::Param(p) if p.index == param.index)
                            && cycle.is_none_or(|cursor| cursor.index != param.index)
                    }) => (),
                ty::GenericParamDefKind::Type { .. }
                    if self.callback_record.iter().any(|t| t.is_param(param.index)) =>
                {
                    let cb = callable(self, types, key, param, true)?.ok_or("record callback signature")?;
                    if cb.exclusive || cb.snapshot_param.is_some() || cb.moves.contains(&true) {
                        return Err("unsupported record callback".into());
                    }
                    self.callables.insert(param.index, cb);
                }
                ty::GenericParamDefKind::Type { .. }
                    if let Some(usage) = callable_parameter(tcx, body, sig, param.index)
                        && let Some(callable) = callable(self, types, key, param, usage == CallbackUse::Direct)? =>
                {
                    self.callables.insert(param.index, callable);
                }
                ty::GenericParamDefKind::Type { .. }
                    if whole(param.index) && reader(tcx, id, param)
                        && !reads_in_steps(tcx, body, param.index) =>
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
                    let copied_item = map_snapshot.is_some_and(|inner| inner.is_param(param.index));
                    if copy_bound || copied_item || self.legacy_copy {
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
                    let mut traits = if self.repeated_bound && self.callback_projection.is_none() {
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
                    if cycle.is_some_and(|cursor| cursor.index == param.index)
                        && let Some(clone) = tcx.lang_items().clone_trait()
                        && !self.traits.contains(&(clone, param.index))
                    {
                        traits.push_str(&self.emit_projected_trait(types, id, param, clone));
                    }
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
        // A witness argument can depend on a later type parameter's
        // associated type. Retry once its projection has been declared.
        if key.args.is_none() && !self.repeated_bound {
            for clause in tcx.param_env(id).caller_bounds() {
                let Some(bound) = clause.as_trait_clause() else { continue };
                let bound = bound.skip_binder();
                let owner = bound.def_id();
                let ty::Param(p) = bound.self_ty().kind() else { continue };
                if !owner.is_local()
                    || !types.encodes_trait_type_parameters(owner)
                    || !associated_types(tcx, owner).is_empty()
                    || !needed_traits.contains(&(owner, p.index))
                    || self.traits.contains(&(owner, p.index))
                    || !bound.trait_ref.args.types().skip(1).any(|ty| ty.has_aliases())
                    || !bound.trait_ref.args.iter().skip(1).all(|arg| {
                        arg.as_type().is_some_and(|ty| self.encodable_trait_type_argument(types, ty))
                    })
                {
                    continue;
                }
                let param = generics.param_at(p.index as usize, tcx);
                let name = type_param_name(param.name, param.index);
                let witness = self.emit_projected_trait(types, id, param, owner);
                ensure_generic_bound(&mut self.generics, &name, witness.trim_start_matches(" + "));
            }
        }
        for (path, index) in nested {
            let param = generics.param_at(index as usize, tcx);
            if let Some(owner) = path.owner && tcx.generics_of(owner).count() == 2 {
                self.declare_linked_projection(types, id, param, path, owner)?;
            } else {
                self.declare_nested_projection(tcx, param, path)?;
            }
        }
        // A default ordering predicate can compare the nested element
        // through its own impl. Keep the explicit same-type order bound on
        // the synthetic parameter, including in extension methods.
        if !self.nested_projections.is_empty() {
            for clause in tcx.param_env(id).caller_bounds() {
                let Some(bound) = clause.as_trait_clause().and_then(|b| b.no_bound_vars()) else { continue };
                if tcx.is_lang_item(bound.def_id(), crate::LangItem::PartialOrd)
                    && bound.trait_ref.args.type_at(1) == bound.self_ty()
                    && let Ok(term) = tcx.try_normalize_erasing_regions(
                        ty::TypingEnv::post_analysis(tcx, id),
                        ty::Unnormalized::new_wip(bound.self_ty()),
                    )
                    && let Some((_, name)) = self.nested_projections.get(&term)
                {
                    ensure_generic_bound(&mut self.generics, name, &trait_name(tcx, bound.def_id()));
                    self.nested_traits.insert(bound.def_id());
                }
            }
        }
        // An owned cursor can be cloned before storing the original. This
        // requirement belongs to the cursor, independently of Item: Clone.
        if let Some(clone) = tcx.lang_items().clone_trait() {
            for (&term, (_, name)) in &self.nested_projections {
                if NestedProjection::from_type(term).is_some_and(|(path, _)| path.into_iter(tcx))
                    && Self::implied_trait(tcx, id, clone, term)
                {
                    ensure_generic_bound(&mut self.generics, name, &trait_name(tcx, clone));
                    self.nested_traits.insert(clone);
                }
            }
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
        if key.is_original() && crate::lower::RcOwner::signature(types, body, sig, self)? {
            return Ok(());
        }
        if let Some(code) = boxed_stream::prove(types, key, body, sig, self) {
            self.boxed_stream_body = Some(code);
            return Ok(());
        }
        if let Some(code) = chunk_stream::prove(types, key, body, sig, self) {
            self.chunk_stream_body = Some(code);
            return Ok(());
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
                    if crate::types::fmt_sink(tcx, *formatter)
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
        if key.is_original() && self.generics.is_empty()
            && let Some((forward, state)) = object_callback::forward(types, body, sig)
        {
            forward.signature(tcx, self, state);
            self.object_forward = Some(forward);
        }
        if key.is_original() && self.generics.is_empty() {
            self.object_callback = object_callback::prove(types, body, sig);
        }
        self.hook_dispatch = crate::lower::HookDispatch::prove(types, body);
        if sig.output().is_unit() {
            self.thread_notify = crate::lower::ThreadNotify::prove(types, body);
        }
        // The mutable machine is a live slice of the original storage and
        // a reverse index. Bind both operations to their exclusive input.
        if let [input] = sig.inputs()
            && let ty::Ref(_, owner, hir::Mutability::Mut) = *input.kind()
            && let [param] = body.params
            && let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = param.pat.kind
        {
            if let Some(element) = types.mutable_chain_cursor(sig.output())
                && types.chain_view_element(owner) == Some(element)
            {
                self.params.push((ident(name), types.blood(owner)?));
                self.output = format!("([{}], u64)", types.blood(element)?);
                self.chain_cursor = true;
            } else if let Some(element) = types.mutable_chain_cursor(owner)
                && let Some(item) = types.option_payload(sig.output())
                && matches!(item.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == element)
            {
                let element = types.blood(element)?;
                self.params.push((ident(name), format!("([{element}], u64)")));
                self.output = if item.has_non_region_param() {
                    format!("Option<([{element}], u64)>")
                } else {
                    format!("Option<[{element}]>")
                };
                self.chain_cursor = true;
            }
            if self.chain_cursor {
                self.effects.mutable.insert(0);
                self.shared_view_input = Some(0);
                return Ok(());
            }
        }
        self.tree_insert = crate::lower::TreeLookup::insert_input(types, sig);
        self.tree_delete = crate::lower::TreeLookup::delete_input(types, sig);
        let by_key = self.tree_insert.as_ref().or(self.tree_delete.as_ref());
        if let Some(view) = by_key.or(self.tree_write.as_ref()) {
            for ty in [view.rows.key, view.rows.value] {
                if let ty::Param(param) = *ty.kind() {
                    let name = type_param_name(param.name, param.index);
                    self.copies.insert(param.index);
                    ensure_generic_bound(&mut self.generics, &name, "Copy");
                    if by_key.is_some() && ty == view.rows.key {
                        self.ordered.insert(param.index);
                        ensure_generic_bound(&mut self.generics, &name, "Ord");
                        ensure_generic_bound(&mut self.generics, &name, "Eq");
                    }
                }
            }
            for (i, param) in body.params.iter().enumerate() {
                let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, _, name, None) =
                    param.pat.kind
                else {
                    return Err("pointer update parameter".into());
                };
                let ty = if i == 0 {
                    if self.tree_delete.is_some() {
                        format!("({}, Vec<bool>)", view.layout)
                    } else {
                        view.layout.clone()
                    }
                } else if by_key.is_some() {
                    types.blood(sig.inputs()[i])?
                } else {
                    "u64".into()
                };
                self.params.push((ident(name), ty));
            }
            self.output = types.blood(sig.output())?;
            self.effects.mutable.insert(0);
            return Ok(());
        }
        if let [first, second] = body.params
            && let PatKind::Binding(hir::BindingMode::NONE, _, owner, None) = first.pat.kind
            && let PatKind::Binding(hir::BindingMode::NONE, _, query, None) = second.pat.kind
            && let Some(view) = crate::lower::PointerLookup::input(types, sig)
        {
            let (layout, [key, value]) = view.signature();
            for ty in [key, value] {
                if let ty::Param(param) = *ty.kind() {
                    let name = type_param_name(param.name, param.index);
                    self.copies.insert(param.index);
                    ensure_generic_bound(&mut self.generics, &name, "Copy");
                    if ty == key {
                        self.ordered.insert(param.index);
                        ensure_generic_bound(&mut self.generics, &name, "Ord");
                        ensure_generic_bound(&mut self.generics, &name, "Eq");
                    }
                }
            }
            self.params.push((ident(owner), layout.to_owned()));
            self.params.push((ident(query), types.blood(key)?));
            self.output = format!("Option<{}>", types.blood(value)?);
            self.pointer_lookup = Some(view);
            return Ok(());
        }
        if let [param] = body.params
            && let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = param.pat.kind
            && let Some(cursor) = crate::lower::PointerCursor::input(types, sig)
        {
            for ty in cursor.payloads() {
                if let ty::Param(param) = *ty.kind() {
                    self.copies.insert(param.index);
                    ensure_generic_bound(&mut self.generics, &type_param_name(param.name, param.index), "Copy");
                }
            }
            let (input, output) = cursor.signature();
            self.params.push((ident(name), input));
            self.output = output;
            if cursor.advances() {
                self.effects.mutable.insert(0);
            }
            self.pointer_cursor = Some(cursor);
            return Ok(());
        }
        if let [input, rest @ ..] = sig.inputs()
            && let [first, args @ ..] = body.params
            && let PatKind::Binding(hir::BindingMode::NONE, _, owner, None) = first.pat.kind
            && let Some(argument) = (match (rest, args) {
                ([], []) => Some(None),
                ([ty], [second])
                    if let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = second.pat.kind =>
                {
                    Some(Some((*ty, name)))
                }
                _ => None,
            })
            && let Some((view, parameter, result, copy)) =
                crate::lower::LinkView::indexed(types, key, *input, argument.map(|(ty, _)| ty), sig.output())
        {
            if let Some(param) = copy {
                self.copies.insert(param.index);
                let name = type_param_name(param.name, param.index);
                ensure_generic_bound(&mut self.generics, &name, "Copy");
                if view.reclaims() {
                    ensure_generic_bound(&mut self.generics, &name, "std.Storable");
                }
            }
            if view.pushes() || view.reclaims() {
                self.effects.mutable.insert(0);
            }
            self.params.push((ident(owner), parameter));
            if let Some((ty, name)) = argument {
                self.params.push((ident(name), types.blood(ty)?));
            }
            self.output = result;
            self.link_view = Some(view);
            return Ok(());
        }
        if let [input] = sig.inputs()
            && let [param] = body.params
            && let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = param.pat.kind
            && let Some((view, parameter)) = crate::lower::LinkView::input(types, *input, sig.output())
        {
            self.params.push((ident(name), parameter));
            self.output = types.blood(sig.output())?;
            self.link_view = Some(view);
            return Ok(());
        }
        if let [input] = sig.inputs()
            && let [param] = body.params
            && let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = param.pat.kind
            && let Some(view) = crate::lower::TableCapacity::prove(types, body, *input, sig.output())
        {
            let owner = types.blood(input.peel_refs())?;
            self.params.push((ident(name), format!("({owner}, u64)")));
            self.output = types.blood(sig.output())?;
            self.table_capacity = Some(view);
            return Ok(());
        }
        if let [input] = sig.inputs()
            && let [param] = body.params
            && let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = param.pat.kind
            && let Some(visit) = crate::lower::MapVisit::prove(types, body, *input, sig.output())
        {
            let owner = types.blood(input.peel_refs())?;
            self.params.push((ident(name), format!("({owner}, Vec<str>)")));
            self.snapshot_borrows = types.borrowed(sig.output());
            self.snapshot_text = self.snapshot_borrows;
            self.output = types.snapshot_type(sig.output())?;
            self.map_visit = Some(visit);
            return Ok(());
        }
        if key.is_original() && let Some(plan) = buffered::prove(types, id, sig, body, self) {
            self.buffered = Some(plan);
            return Ok(());
        }
        self.rc_projection = crate::lower::RcProjection::prove(types, body);
        // Preserve the fixed input's witness name before alias normalization.
        // Leave the conversion and the scalar equality on the same parameter.
        if self.callback_projection.is_some() {
            for part in sig.inputs().iter().flat_map(|ty| ty.walk()).filter_map(|arg| arg.as_type()) {
                if let Some(name) = self.fixed_input_projection(tcx, part) {
                    types.nested_projections.borrow_mut().insert(part, (None, name));
                }
            }
        }
        for (index, (param, &ty)) in body.params.iter().zip(sig.inputs()).enumerate() {
            if self.object_forward.is_some() {
                break;
            }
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
            if index == 0 && sig.output().is_unit()
                && let Some((mapped, write)) = reference_field::write(types, key, self)
            {
                self.reference_write = Some(write);
                self.params.push((name, mapped));
                self.effects.mutable.insert(0);
                continue;
            }
            // The caller owns the Drain and retains responsibility for
            // restoring the tail on drop. This loan observes only the
            // remaining initialized elements of the drained range.
            if let ty::Ref(_, cursor, hir::Mutability::Mut) = *ty.kind()
                && (types.vec_drain_item(cursor).is_some() || types.string_drain(cursor))
            {
                let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
                    return Err("drain borrow pattern".into());
                };
                if !drain_borrow_uses(types, body, binding) {
                    return Err("drain owner access".into());
                }
                let mapped = if let Some(item) = types.vec_drain_item(cursor) {
                    if matches!(item.kind(), ty::Param(p) if !self.copies.contains(&p.index)) {
                        return Err("affine drain item".into());
                    }
                    format!("Vec<{}>", types.blood(item)?)
                } else {
                    "(str, u64)".into()
                };
                self.params.push((name, mapped));
                self.effects.mutable.insert(index);
                continue;
            }
            if index == 0 && key.is_original()
                && let Some(query) = query::prove(types, id, body, sig, true)
            {
                self.generics.push(format!("BaQuery: {}", query.witness));
                self.params.push((name, "BaQuery".into()));
                self.query = Some(query);
                self.erased_borrows = true;
                continue;
            }
            if index == 0 && let Some(loan) = self.callback_record.iter().find(|ty| ty.is_ref()) {
                self.params.push((name, types.signature_type(loan.peel_refs())?));
                if !matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Not)) {
                    self.effects.mutable.insert(0);
                }
                continue;
            }
            if let Some(notify) = &self.thread_notify
                && let Some((input, owned)) = notify.input(types, index)
            {
                if owned {
                    self.owned.insert(index);
                }
                self.params.push((name, input));
                self.erased_borrows = true;
                continue;
            }
            if let Some(projection) = &self.rc_projection
                && let Some(input) = projection.input(types, index)
            {
                self.params.push((name, input));
                self.erased_borrows = true;
                continue;
            }
            if index >= 2 && let Some(callback) = &self.object_callback {
                let input = if index == 2 {
                    self.generics.push("BaObject".into());
                    self.effects.mutable.insert(index);
                    "BaObject".into()
                } else {
                    format!("(mut BaObject) -> {}", callback.result)
                };
                self.params.push((name, input));
                self.erased_borrows = true;
                continue;
            }
            if let Some(dispatch) = &self.field_dispatch
                && let Some((input, exclusive)) = dispatch.argument(types, index)
            {
                self.params.push((name, input));
                if exclusive {
                    self.effects.mutable.insert(index);
                }
                continue;
            }
            if let Some(hook) = &self.hook_dispatch
                && (hook.first()..hook.first()+2).contains(&index)
            {
                self.params.push((name, hook.input(types, index - hook.first())));
                self.effects.mutable.insert(hook.first() + 1);
                self.erased_borrows = true;
                continue;
            }
            if let Some(inner) = types.ceded_input(ty, sig.output()) {
                self.owned.insert(index);
                self.ceded.insert(index);
                self.params.push((name, types.signature_type(inner)?));
                continue;
            }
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
                if key.is_original() && loan.forwarded_guard.is_some() && !sig.output().is_unit()
                {
                    self.forward_guard_bounds(types, id, body);
                }
                self.rc_loan = Some(loan);
                continue;
            }
            if index == 0
                && let Some(dispatch) = crate::lower::RcDispatch::prove(types, body, ty)
            {
                self.params.push((name, dispatch.input(types)));
                self.effects.mutable.insert(index);
                self.erased_borrows = true;
                self.rc_dispatch = Some(dispatch);
                continue;
            }
            if index == 0
                && let Some(dispatch) = crate::lower::BoxDispatch::prove(types, body, ty)
            {
                self.params.push((name, dispatch.input(types)));
                if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                    self.effects.mutable.insert(index);
                }
                self.erased_borrows = true;
                self.box_dispatch = Some(dispatch);
                continue;
            }
            if index == 0
                && let Some(output) = crate::lower::DynamicOutput::prove(types, body, sig.output())
            {
                let input = output.input(types)?;
                if output.linear() {
                    self.owned.insert(0);
                }
                self.params.push((name, input));
                self.dynamic_output = Some(output);
                continue;
            }
            if index == 0
                && let Some(field) = crate::lower::DynamicField::prove(types, body, sig.output())
            {
                self.params.push((name, field.input(types)));
                self.erased_borrows = true;
                self.dynamic_field = Some(field);
                continue;
            }
            if index == 0
                && let Some(read) = crate::lower::IndexedRead::prove(types, body, ty)
            {
                self.params.push((name, read.input(types)));
                self.erased_borrows = true;
                self.indexed_read = Some(read);
                continue;
            }
            if index == 0
                && let Some(slots) = crate::lower::RcSlots::prove(types, body, ty)
            {
                self.params.push((name, slots.input(types)));
                if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                    self.effects.mutable.insert(index);
                }
                self.erased_borrows = true;
                self.rc_slots = Some(slots);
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
            if index == 0 && sig.output().is_unit()
                && let Some(write) = crate::lower::SharedWrite::prove(types, body)
            {
                self.params.push((name, write.path.input(types)));
                if write.exclusive() {
                    self.effects.mutable.insert(index);
                }
                self.erased_borrows = true;
                self.shared_write = Some(write);
                continue;
            }
            if index == 1 && let Some(write) = &self.shared_write && write.linear() {
                self.params.push((name, write.value_type(types)));
                self.owned.insert(index);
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
            if display_fmt && index == 0 && key.is_original()
                && let Some(inner) = crate::lower::RcOwner::debug_payload(types, id, ty)
            {
                self.params.push((name, format!("Option<{}>", types.signature_type(inner)?)));
                self.erased_borrows = true;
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
                ty::FnDef(method, args) if !ty.is_ref() => {
                    let original = normalized_signature(tcx, Key::original(id))?;
                    let ty::Param(p) = original.inputs()[index].kind() else {
                        return Err("function item input".into());
                    };
                    let (callback, usage) = item_callback(types, id, p.index, ty)
                        .ok_or("function item callback")?;
                    // Check after selecting the concrete key. An impure item
                    // must not fall back to the generic Fn signature.
                    if usage == CallbackUse::Parallel
                        && !parallel_item::pure(tcx, *method, args.skip_binder())
                    {
                        return Err("unproven parallel function item".into());
                    }
                    self.parallel_item |= usage == CallbackUse::Parallel;
                    let text = callback.text.clone();
                    self.callables.insert(p.index, callback);
                    text
                }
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
                    Err(_) if index == 1 && key.is_original()
                        && let Some(reader) = crate::lower::SliceReader::prove(types, id, body, sig) =>
                    {
                        self.generics.push(reader.bound(tcx));
                        self.params.push((name, "BaSliceReader".into()));
                        self.erased_borrows = true;
                        self.slice_reader = Some(reader);
                        continue;
                    }
                    _ if index == 0 && key.is_original() && self.generics.len() == 1
                        && let Some(plan) = crate::lower::SplitLoan::prove(types, id, body, sig) =>
                    {
                        let input = plan.input.clone();
                        let name = self.generics[0].split(':').next().unwrap().to_string();
                        ensure_generic_bound(&mut self.generics, &name, &plan.bound);
                        self.split_loan = Some(plan);
                        self.erased_borrows = true;
                        input
                    }
                    _ if index == 0 && key.is_original()
                        && let Some(reader) = crate::lower::OptionalReader::prove(types, body, sig) =>
                    {
                        let input = reader.input.clone();
                        self.erased_borrows = true;
                        self.optional_reader = Some(reader);
                        input
                    }
                    _ if index == 0 && key.is_original()
                        && let Some(writer) = crate::lower::StagedWriter::prove(types, body, sig) =>
                    {
                        let input = writer.input.clone();
                        ensure_generic_bound(&mut self.generics, &writer.source, &writer.bound);
                        ensure_generic_bound(&mut self.generics, &writer.source, "std.Storable");
                        self.erased_borrows = true;
                        self.staged_writer = Some(writer);
                        input
                    }
                    _ if index == 0 && key.is_original()
                        && let Some(reader) = crate::lower::StagedReader::prove(types, body, sig) =>
                    {
                        let input = reader.input.clone();
                        self.erased_borrows = true;
                        self.staged_reader = Some(reader);
                        input
                    }
                    _ if index == 0 && key.is_original() && self.generics.is_empty()
                        && let Some(proof) = crate::lower::HostField::formatter(types, body, sig) =>
                    {
                        let input = proof.input.clone();
                        self.host_field = Some(proof);
                        self.erased_borrows = true;
                        input
                    }
                    Err(_) if index == 0 && key.is_original() && self.generics.is_empty()
                        && let Some(field) = virtual_input::object_field(types, body, sig) =>
                    {
                        self.object_field = true;
                        self.generics.push(format!("BaObject: {}", trait_name(tcx, field.principal)));
                        self.mutable_virtual_calls.extend(field.sites.into_iter().map(|site| (site, field.principal)));
                        self.erased_borrows = true;
                        field.input
                    }
                    Err(_) if index == 0 && key.is_original()
                        && let Some(proof) = crate::lower::HostField::prove(types, body, sig) =>
                    {
                        let input = proof.input.clone();
                        self.host_field = Some(proof);
                        self.erased_borrows = true;
                        input
                    }
                    Err(_) if self.fallback.is_none()
                        && let Some((callback, binding)) = borrowed_fallback(types, body, index, ty) =>
                    {
                        self.fallback = Some((index, binding));
                        callback
                    }
                    Err(_) if index == 0 && key.is_original() && !self.copy_relaxed
                        && let Some((input, alias, site)) = types.result_reduction(body, ty) =>
                    {
                        self.result_loan = Some((alias, site));
                        self.effects.mutable.insert(index);
                        self.erased_borrows = true;
                        self.params.push((name, input));
                        continue;
                    }
                    _ if let Some(owner) = crate::lower::ThreadOwner::prove(types, body, index, ty) => {
                        let mapped = owner.input(types);
                        self.thread_owner = Some(owner);
                        mapped
                    }
                    Err(_) if index == 0 && key.is_original()
                        && let Some(witness) = cursor::consuming_projection(types, id, body, sig) =>
                    {
                        self.erased_borrows = true;
                        self.owned.insert(index);
                        self.generics.push(format!("BaIter: {witness}"));
                        self.consuming_projection = Some(witness);
                        "BaIter".into()
                    }
                    Err(_) if key.is_original()
                        && let Some(cursor) = cursor::prove(types, id, body, sig) =>
                    {
                        self.erased_borrows = true;
                        self.generics.push(format!("BaIter: {}", cursor.witness));
                        self.cursor = Some(cursor);
                        "BaIter".into()
                    }
                    Err(_) if index == 0 && key.is_original()
                        && let Some((mapped, site)) = virtual_input::boxed_receiver(types, body, sig) =>
                    {
                        self.boxed_receiver = Some(site);
                        self.erased_borrows = true;
                        mapped
                    }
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
                    Err(_) if !self.copy_relaxed
                        && !ty.has_non_region_param()
                        && let Some((owner, sites)) = virtual_input::mutable_witness(types, body, index, ty) =>
                    {
                        let parameter = format!("BaObject{index}");
                        if self.generics.iter().any(|decl| decl.split(':').next() == Some(&parameter)) {
                            return Err("mutable object type parameter collision".into());
                        }
                        self.generics.push(format!("{parameter}: {}", trait_name(tcx, owner)));
                        self.mutable_virtual_calls.extend(sites.into_iter().map(|site| (site, owner)));
                        if self.object_names.insert(owner, parameter.clone()).is_some() {
                            return Err("ambiguous mutable object type substitution".into());
                        }
                        self.erased_borrows = true;
                        parameter
                    }
                    ref mapped if index == 0
                        // Even a fully mapped receiver can contain a RefCell
                        // whose derived Clone needs the original allocation.
                        && (mapped.is_err() || types.is_partial_view(ty.peel_refs())
                            || sig.output().is_adt() && ty.is_ref())
                        // A validated partial view can already expose the immutable
                        // pointee. Keep that ABI for its existing callers.
                        && !(mapped.is_ok() && types.rc_target(sig.output().peel_refs()).is_some()
                            && types.snapshot_ref(sig.output()))
                        && let Some(read) = crate::lower::SharedRead::prove(types, body, sig.output())
                        && (mapped.is_err() || types.is_partial_view(ty.peel_refs()) || read.cloned_owner(types)) =>
                    {
                        self.erased_borrows = true;
                        self.params.push((name, read.path.input(types)));
                        self.shared_read = Some(read);
                        continue;
                    }
                    Err(_) if index == 0 && sig.output().is_unit()
                        && let Some(builder) = crate::lower::CallbackBuilder::prove(types, body, ty) =>
                    {
                        self.erased_borrows = true;
                        let input = builder.input(types);
                        self.callback_builder = Some(builder);
                        input
                    }
                    // A forwarder can still map its input to a partial view
                    // even when the actual take requires a live host place.
                    ref mapped if index == 0
                        && matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                        && (mapped.is_err() || types.is_partial_view(ty.peel_refs()))
                        && let Some(take) = crate::lower::FieldTake::prove(types, body, sig.output(), mapped.is_ok()) =>
                    {
                        self.erased_borrows = true;
                        let input = take.input(types);
                        self.field_take = Some(take);
                        input
                    }
                    // Let the Copy retry choose an existing bound callback before
                    // changing a partial receiver into a projection witness.
                    ref mapped if index == 0 && !self.copy_relaxed
                        && (mapped.is_err() || types.is_partial_view(ty.peel_refs()))
                        && let Some(dispatch) = crate::lower::FieldDispatch::prove(types, body, ty, sig.output()) =>
                    {
                        self.erased_borrows = true;
                        let input = dispatch.input(types);
                        self.field_dispatch = Some(dispatch);
                        input
                    }
                    ref mapped if index == 0
                        && (mapped.is_err() || types.is_partial_view(ty.peel_refs()))
                        && let Some(slots) = crate::lower::RcSlots::prove_fields(types, body, ty) =>
                    {
                        if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                            self.effects.mutable.insert(index);
                        }
                        self.erased_borrows = true;
                        self.params.push((name, slots.input(types)));
                        self.rc_slots = Some(slots);
                        continue;
                    }
                    Ok(mapped) => {
                        if let ty::Ref(_, inner, hir::Mutability::Not) = *ty.kind()
                            && inner.ty_adt_def().is_some_and(|d| types.owned_table_records.contains(&d.did()))
                            && types.partial_view_type(inner).is_ok_and(|view| view == mapped)
                        {
                            self.erased_borrows = true;
                        }
                        mapped
                    }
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
            // Replacing an optional loan in caller storage changes its owner.
            // A snapshot of the old referent cannot represent that writeback.
            if let ty::Ref(_, slot, hir::Mutability::Mut) = *ty.kind()
                && let ty::Adt(option, args) = slot.kind()
                && tcx.is_lang_item(option.did(), crate::LangItem::Option)
                && matches!(args.type_at(0).kind(), ty::Ref(_, _, hir::Mutability::Mut))
            {
                return Err("mutable loan slot".into());
            }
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
        if key.is_original()
            && let Some(plan @ (index, input, _, dest)) = crate::lower::slice_variant_param(types, body, sig)
            && let Some((_, ty)) = self.params.get_mut(input)
            && let Some(last) = self.generics.last()
            && last.split(':').next() == Some(ty.as_str())
        {
            *ty = types.signature_type(dest)?;
            self.generics.pop();
            self.copies.remove(&index);
            self.owned.remove(&input);
            self.traits.retain(|&(_, i)| i != index);
            self.slice_variant = Some(plan);
        }
        if key.is_original() && self.owned.contains(&0)
            && let Some(field) = sibling_snapshot(types, body, sig)
        {
            self.owned.remove(&0);
            self.sibling_snapshot = Some(field);
        } else if key.is_original() && self.owned.contains(&0)
            && !self.mutable_virtual_calls.is_empty()
            && let Some(field) = success_field(types, body, sig)
        {
            self.owned.remove(&0);
            self.success_field = Some(field);
        }
        if !self.callback_record.is_empty() {
            let mut names = self.params.iter().map(|(name, _)| name.clone()).collect();
            for (i, field) in self.callback_record.iter().enumerate() {
                if let ty::Param(param) = field.kind() {
                    let name = unique_name(format!("baCallback{i}"), &mut names);
                    self.params.push((name, self.callables[&param.index].text.clone()));
                }
            }
        }
        if key.is_original()
            && let Some((closure, inner)) = returned_closure(tcx, id)
            && sig.inputs().iter().all(|ty| matches!(ty.kind(), ty::Param(param)
                if self.callables.get(&param.index).is_some_and(|callback| !callback.exclusive)))
            && let ty::Closure(_, args) = tcx.typeck_body(body.id()).expr_ty(closure).kind()
        {
            let call = tcx.instantiate_bound_regions_with_erased(args.as_closure().sig());
            let inputs = call.inputs()[0].tuple_fields();
            if inputs.iter().any(|ty| matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)))
                || call.output().is_ref()
                || types.borrowed(call.output())
            {
                return Err("borrow through a returned closure".into());
            }
            for (index, (param, ty)) in inner.params.iter().zip(inputs).enumerate() {
                let PatKind::Binding(_, _, name, _) = param.pat.kind else {
                    return Err("destructuring parameter".into());
                };
                if !ty.is_ref() {
                    self.owned.insert(sig.inputs().len() + index);
                }
                self.params.push((ident(name), types.blood(ty.peel_refs())?));
            }
            self.output = types.blood(call.output())?;
            self.returned_closure = true;
            return Ok(());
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
        // A two-variant branch projection over packed tree edges: the body
        // proof runs once here and callers rewrite operations atomically.
        // Return the materialized slot together with its discriminant.
        // Only a caller that restores this slot may consume this pair.
        if body.params.len() == 2
            && let ty::Ref(_, owner, hir::Mutability::Mut) = *sig.inputs()[0].kind()
            && let ty::Ref(_, inner, hir::Mutability::Mut) = *sig.output().kind()
        {
            let check = tcx.typeck(body.id().hir_id.owner.def_id);
            if let PatKind::Binding(_, root, _, None) = body.params[0].pat.kind
                && let Some(tail) = direct_tail(body.value)
            {
                self.branch_choice = branch_choice_loan(tcx, types, check, body, tail, root, owner, inner);
                if self.branch_choice.is_some() {
                    self.output = format!("(bool, {})", types.blood(inner)?);
                    return Ok(());
                }
            }
        }
        let mut output = sig.output();
        if key.is_original()
            && let [input] = sig.inputs()
            && let Some(field) = opaque_error_view(types, body, *input, output)
        {
            self.opaque_error_view = Some(field);
            self.shared_view_input = Some(0);
            self.output = format!("Option<view {}>", types.opaque_error_carrier());
            return Ok(());
        }
        if key.is_original()
            && let [input] = sig.inputs()
            && let Some(param) = self.params.first_mut()
            && let Some((result, code)) = error_source::project(types, body, *input, output, param)
        {
            self.error_source = Some(code);
            self.shared_view_input = Some(0);
            self.output = result;
            return Ok(());
        }
        if let Some((snapshot, result)) = chunk_snapshot(types, body, output) {
            self.chunk_snapshot = Some(snapshot);
            self.output = result;
            return Ok(());
        }
        if let Some((holder, result)) = snapshot_holder(types, body, output) {
            self.snapshot_holder = Some(holder);
            self.output = result;
            return Ok(());
        }
        if let Some(loan) = record_loan::prove(types, body, sig, &self.params) {
            self.effects.mutable.insert(loan.input);
            self.shared_view_input = Some(loan.input);
            self.params[loan.input].1 = loan.slice.clone();
            self.output = loan.output.clone();
            self.erased_borrows = true;
            self.record_loan = Some(loan);
            return Ok(());
        }
        if self.field_dispatch.is_some() {
            self.error_value = result_parts(tcx, output).is_some();
            self.output = types.blood(output)?;
            return Ok(());
        }
        if let Some(take) = &self.field_take {
            self.output = take.output(types)?;
            return Ok(());
        }
        if let Some(read) = &self.shared_read {
            self.error_value = result_parts(tcx, output).is_some();
            self.output = read.output(types)?;
            return Ok(());
        }
        if key.is_original()
            && let Some(plan) = crate::lower::CellClone::prove(types, id, sig, self)
        {
            self.cell_clone = Some(plan);
            return Ok(());
        }
        if key.is_original() && self.owned.contains(&0)
            && let Some((pair, state)) = crate::lower::TaggedPair::prove(types, body, output)
        {
            self.output = pair.output(&self.blood_with_current_projections(types, state)?);
            self.tagged_pair = Some(pair);
            return Ok(());
        }
        if let Some(constructor) = &self.dynamic_output {
            self.output = constructor.output(types);
            return Ok(());
        }
        if let Some(field) = &self.dynamic_field {
            self.error_value = result_parts(tcx, output).is_some();
            self.output = field.output(types)?;
            return Ok(());
        }
        if let Some(owner) = &self.thread_owner && owner.exchanges() {
            self.output = self.params[owner.index].1.clone();
            return Ok(());
        }
        if let Some(load) = crate::lower::ThreadLoad::prove(types, body, output) {
            self.output = load.output(types);
            self.thread_load = Some(load);
            return Ok(());
        }
        // A link payload occupies one slot in the owner's packed Vec.
        // The body must prove that exact projection or forward the same view.
        if let [input] = sig.inputs()
            && let ty::Ref(_, owner, mode) = *input.kind()
            && let ty::Adt(def, args) = *owner.kind()
            && types.owned_chains.contains_key(&def.did())
            && let Some(payload) = types.option_payload(output)
            && let ty::Ref(_, element, result_mode) = *payload.kind()
            && mode == result_mode
            && element == args.type_at(0)
            && let [param] = body.params
            && let Some(root) = crate::types::owned_chain::binding(param.pat)
        {
            if types.chain_view_element(owner).is_none() {
                return Err("observable chain payload".into());
            }
            self.chain_view = Some(mode);
            if mode == hir::Mutability::Mut {
                self.effects.mutable.insert(0);
                self.loan_projection = Some(LoanProjection {
                    input: 0,
                    payload: element,
                    kind: LoanProjectionKind::Indexed(root),
                });
            } else {
                self.shared_view_input = Some(0);
            }
            self.output = format!("Option<[{}]>", types.blood(element)?);
            return Ok(());
        }
        if let Some(payload) = types.option_payload(output)
            && let ty::Tuple(parts) = payload.kind()
            && let Some(proof) = mapped_item(types, body).or_else(|| forwarded_mapped_item(types, body))
            && parts.len() == proof.fields.len()
        {
            let mut fields = Vec::new();
            for (index, part) in parts.iter().enumerate() {
                if index == proof.item && matches!(proof.loan, MappedLoan::Item { .. }) {
                    let slice = types.mutable_view_type(part)?;
                    fields.push(if part.has_non_region_param() {
                        format!("({slice}, u64)")
                    } else {
                        slice
                    });
                } else {
                    fields.push(types.blood(part)?);
                }
            }
            self.output = format!("Option<({})>", fields.join(", "));
            self.effects.mutable.insert(proof.input);
            self.shared_view_input = Some(proof.input);
            self.mapped_item = Some(proof);
            return Ok(());
        }
        if let Some(source) = types.mutable_chunk_sources.get(&id) {
            self.effects.mutable.insert(source.input);
            self.shared_view_input = Some(source.input);
            self.output = types.signature_type(output)?;
            return Ok(());
        }
        if let ty::Adt(def, args) = output.kind()
            && tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && (crate::types::shared_slice(args.type_at(0))
                || crate::types::mutable_slice(args.type_at(0)))
            && let Some(input) = chunk_view_input(tcx, body)
        {
            self.shared_view_input = Some(input);
            self.mutable_view_output = types.mutable_view_output(output);
            self.output = if self.mutable_view_output
                && sig.inputs()[input].peel_refs().ty_adt_def().is_some_and(|def| types.chunk_wrapper(def.did()))
            {
                let slice = types.mutable_view_type(args.type_at(0))?;
                format!("Option<({slice}, (u64, u64))>")
            } else if self.mutable_view_output {
                types.mutable_view_type(output)?
            } else {
                types.signature_type(output)?
            };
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
        if let Some(view) = &self.field_slice && view_loan.is_none()
            && !matches!(view.result, field_slice::ViewResult::Mutation | field_slice::ViewResult::Read
                | field_slice::ViewResult::OwnedPrefix)
            && !view.projected_write() && !view.forwards_write()
        {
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
        if display_fmt && key.is_original() && self.generics.is_empty()
            && matches!(sig.inputs()[0].kind(), ty::Ref(_, _, hir::Mutability::Not))
            && let Some(buffer) = crate::lower::Buffer::prove(types, body, &self.params[1].0)
        {
            self.display_fmt = false;
            self.fmt_param = None;
            self.params[1].1 = "BaFmtSink".into();
            self.owned.insert(1);
            self.params.push(("baAlternate".into(), "bool".into()));
            self.buffer = Some(buffer);
        } else if display_fmt {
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
        if key.is_original() && self.error.is_some() && self.owned.contains(&0)
            && types.is_partial_view(output)
            && let Some((site, name)) = crate::lower::HostField::webp_opening(types, body, sig)
        {
            self.output_constructor = Some(site);
            self.output = name;
            return Ok(());
        }
        if let Some(plan) = &self.split_loan && let Some(output) = &plan.output {
            if self.error.is_none() && !plan.builds() {
                return Err("split loan needs a fail channel".into());
            }
            self.output = output.clone();
            return Ok(());
        }
        if self.error.is_some()
            && let Some(adapter) = self.optional_reader.as_ref().and_then(|reader| reader.factory_output())
        {
            self.output = adapter.into();
            return Ok(());
        }
        if let Some(adapter) = self.staged_reader.as_ref().and_then(|reader| reader.factory_output()) {
            self.output = adapter.into();
            return Ok(());
        }
        if self.error.is_some() && self.staged_reader.as_ref().is_some_and(|reader| reader.lends()) {
            self.output = "u64".into();
            return Ok(());
        }
        if self.error.is_some() && output.is_mutable_ptr() && types.mutable_loan_output(output)
            && crate::lower::state_loan(tcx, output).is_none()
            && loan_projection(tcx, types, key, sig).is_none()
        {
            return Err("fallible mutable return without a proven loan".into());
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
        // Err diverges on the fail channel. Only the successful record
        // reaches the same snapshot boundary as an infallible return.
        let copy_record = self.error.is_some()
            && !self.snapshot_text
            && types.borrowed(output)
            && self.copy_record_snapshot(types, output, 0);
        if key.is_original()
            && let [receiver] = sig.inputs()
            && matches!(receiver.kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && let Some((binding, item)) = crate::lower::array_state(types, body, output)
            && let name = self.blood_with_current_projections(types, item)?
            && self.projections.contains(&name)
        {
            ensure_generic_bound(&mut self.generics, &name, "Copy");
            self.projection_copies.insert(name);
            self.array_state = Some((binding, item));
        }
        if let Some(scan) = crate::lower::ReturnedScan::prove(types, key, sig, body, self) {
            scan.signature(self);
            self.returned_scan = Some(scan);
            return Ok(());
        }
        if directional_chunks::factory(types, key, sig, body, self).is_some() {
            return Ok(());
        }
        if let Some(entry) = map_entry::prove(types, key, sig, body) {
            entry.signature(self, sig.inputs()[0]);
            self.map_entry = Some(entry);
            return Ok(());
        }
        if let Some(slot) = variant_slot::prove(types, key, sig) {
            slot.signature(types, self)?;
            self.variant_slot = Some(slot);
            return Ok(());
        }
        if sig.inputs_and_output.iter().any(|ty| types.uses_map_entry(ty)) {
            return Err("map entry requires a direct operation".into());
        }
        let snapshot_borrow_type = if map_snapshot.is_some() && output == sig.output() {
            types.snapshot_type(output).ok()
        } else if self.error.is_none() && key.is_original()
            && let [receiver, rest @ ..] = sig.inputs()
            && (rest.is_empty() || rest == [tcx.types.usize])
            && matches!(receiver.kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && let ty::Adt(option, args) = output.kind()
            && tcx.is_lang_item(option.did(), crate::LangItem::Option)
            && let ty::Ref(_, item, hir::Mutability::Not) = *args.type_at(0).kind()
            && let ty::Alias(_, alias) = item.kind()
            && let ty::AliasTyKind::Projection { def_id } = alias.kind
            && tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
            && crate::lower::deque_snapshot(types, body, item)
            && let name = self.blood_with_current_projections(types, item)?
            && self.projections.contains(&name)
        {
            ensure_generic_bound(&mut self.generics, &name, "Copy");
            self.projection_copies.insert(name.clone());
            Some(format!("Option<{name}>"))
        } else if (self.error.is_none() || copy_record)
            && types.snapshot_borrowed_data(output)
            && (types.static_borrowed_output(output)
                || crate::lower::returns_static_slice(tcx, body, output)
                || (crate::types::shared_slice(output)
                    && (crate::lower::returns_regrouped_slice(tcx, types, key)
                        || crate::lower::virtual_slice_conversion(tcx, types, key).is_some()))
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
            // A setter that hands back `self` only offers chaining. A caller
            // that drops the reference sees nothing but the mutation.
            if !output.peel_refs().is_str() && let Some(site) = returned_receiver(body, output, sig.inputs()) {
                self.output_constructor = Some(site);
                self.output = "()".into();
                return Ok(());
            }
            // A direct field of a fully represented record can stay borrowed.
            // Keep the lender in the signature, including for non-Clone items.
            // Reject coercions, nested snapshots and overloaded dereferences.
            if key.is_original()
                && self.error.is_none()
                && let [input] = sig.inputs()
                && let ty::Ref(_, owner, hir::Mutability::Not) = *input.kind()
                && let ty::Ref(_, item, hir::Mutability::Not) = *output.kind()
                && [owner, item].into_iter().all(|t| {
                    t.ty_adt_def().is_some_and(|d| d.is_struct() && d.did().is_local())
                        && !types.is_partial_view(t)
                        && !types.borrowed(t)
                })
                && let Some((_, field)) = borrowed_field(tcx, id, hir::Mutability::Not)
                && field == item
                && let Some(tail) = direct_tail(body.value)
                && builtin_reborrow(tcx.typeck_body(body.id()).expr_adjustments(tail))
            {
                self.output = format!("view {}", self.blood_with_current_projections(types, item)?);
                self.shared_view_input = Some(0);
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
        // Keep T in addressable storage, including when T is affine. A
        // one-element array gives the returned view exactly one origin.
        if self.params.len() == 1
            && self.effects.mutable.contains(&0)
            && crate::types::loan_wrapper_inner(tcx, output).is_some()
            && wrapper_reborrow(types, id, body)
        {
            let element = &mut self.params[0].1;
            self.output = format!("[{element}]");
            *element = format!("[{element}]");
            self.shared_view_input = Some(0);
            self.wrapper_reborrow = true;
            return Ok(());
        }
        if self.params.len() == 2 && self.effects.mutable.contains(&0)
            && self.owned.contains(&1)
            && let Some((view, loan, state)) = record_loan::cursor(types, key, sig, body)
        {
            let element = &mut self.params[0].1;
            *element = format!("[{element}]");
            self.output = view;
            self.shared_view_input = Some(0);
            self.cursor_fields = Some((loan, state));
            return Ok(());
        }
        if self.params.len() == 1 && self.effects.mutable.contains(&0)
            && let Some((view, loan, state, initial)) = record_loan::counter(types, key, sig, body)
        {
            let element = &mut self.params[0].1;
            *element = format!("[{element}]");
            self.output = view;
            self.shared_view_input = Some(0);
            self.stateful_reborrow = Some((loan, state, initial));
            return Ok(());
        }
        // A cursor with an independent flag must retain the lender, even
        // after the flag is changed. Keep an actual slice into the owner.
        if key.args.is_none()
            && self.params.len() == 1
            && self.effects.mutable.contains(&0)
            && types.exclusive_loan(output).is_some()
            && let Some(Some((loan, state, flag))) = loan_initializer(types, body, output)
            && let ty::Ref(_, ty, hir::Mutability::Mut) = *sig.inputs()[0].kind()
            && let ty::Adt(record, args) = *ty.kind()
            && record.did().is_local() && record.is_struct() && !record.has_dtor(tcx)
            && !types.is_partial_view(ty)
            && !args.is_empty()
            && args.iter().all(|p| p.as_type().is_some_and(|t| matches!(t.kind(), ty::Param(_))))
            && let ty::Adt(def, fields) = *output.kind()
            && !def.repr().packed()
            && def.all_fields().any(|field| field.name == loan
                && field.ty(tcx, fields).skip_normalization() == sig.inputs()[0])
        {
            let element = &mut self.params[0].1;
            let name = format!("BaCursor_{}", self.name);
            types.witness_declarations.borrow_mut().insert(name.clone(), format!(
                "pub struct {name}<T> {{ {}: [T], {}: bool }}", ident(loan), ident(state)
            ));
            self.output = format!("{name}<{element}>");
            *element = format!("[{element}]");
            self.shared_view_input = Some(0);
            self.stateful_reborrow = Some((ident(loan), ident(state), flag.to_string()));
            return Ok(());
        }
        if self.error.is_some() && key.is_original()
            && let [owner, visitor] = sig.inputs()
            && let ty::Tuple(parts) = output.kind()
            && parts.len() == 2 && parts[1] == *owner
            && crate::types::loan_wrapper_inner(tcx, *owner).is_some()
            && self.effects.mutable.contains(&0) && self.owned.contains(&1)
            && matches!(visitor.kind(), ty::Param(_))
            && let ty::Alias(_, projection) = parts[0].kind()
            && matches!(projection.kind, ty::AliasTyKind::Projection { .. })
            && projection.args.type_at(0) == *visitor
            && let Some(site) = crate::lower::loan_pair_site(tcx, body)
        {
            self.output = types.signature_type(parts[0])?;
            self.loan_pair = Some(site);
            return Ok(());
        }
        // A loan wrapper inside any other return type cannot be represented: the
        // writeback discipline ends at the function boundary, so a wrapper
        // escaping as a value would sever the mutation chain.
        if output.walk().any(|arg| {
            arg.as_type().is_some_and(|t| {
                crate::types::loan_wrapper_inner(tcx, t).is_some()
                    || types.exclusive_loan(t).is_some()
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
        if self.success_field.is_some() {
            self.shared_view_input = Some(0);
        }
        if let Some(cursor) = &self.cursor {
            let mut name = "baView".to_string();
            if self.params[0].0 == name {
                name.push('1');
            }
            self.params.push((name, cursor.view.clone()));
            self.shared_view_input = Some(1);
        }
        self.slice_view_sources = slice_view_sources(tcx, key);
        self.mutable_view_output = types.mutable_view_output(output);
        self.output = if let Some(cursor) = &self.cursor {
            cursor.output.clone()
        } else if let Some(result) = value_result {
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
                    if let Some((proof, name)) = VariantOutput::initial(types, body, output) {
                        self.variant_output = Some(proof);
                        name
                    } else if types.is_partial_view(output) {
                        types.partial_view_type(output)?
                    } else {
                        let Some((proof, name)) = VariantOutput::prove(types, body, output) else {
                            return Err(reason);
                        };
                        self.variant_output = Some(proof);
                        name
                    }
                }
            }
        };
        if let Some(query) = &self.query && (query.record.is_some() || query.retained.is_some()) {
            self.shared_view_input = Some(if query.in_place { 2 } else { 1 });
        }
        if (self.query.is_some() || self.cursor.is_some()) && self.shared_view_input.is_some()
            && let Some((id, name)) = retained::text_record(types, sig.output())?
        {
            self.output = format!("Option<{name}>");
            self.text_record = Some((id, name));
        }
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
        if path.prefix.is_none() && owner.is_none()
            && tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, middle)
            && (tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, first)
                || (root == middle && tcx.item_name(first).as_str() == "Item"))
            && let [item, cursor] = associated_types(tcx, middle).as_slice()
            && tcx.item_name(*item).as_str() == "Item"
            && tcx.item_name(*cursor).as_str() == "IntoIter"
            && let Some(iterator) = tcx.lang_items().iterator_trait()
        {
            let item_name = projection_name(tcx, &first_name, *item);
            let cursor_name = projection_name(tcx, &first_name, *cursor);
            if !declared_parent
                || self.generics.iter().any(|g| g.split(':').next() == Some(&name))
                || ![*item, *cursor].into_iter().all(|assoc| {
                    let sibling = NestedProjection { second: assoc, ..path };
                    self.nested_projections.keys().any(|&term|
                        NestedProjection::from_type(term) == Some((sibling, param.index)))
                })
            {
                return Err(unsupported());
            }
            self.generics.push(format!("{name}: std.Storable"));
            if second == *cursor {
                self.nested_traits.extend([middle, iterator]);
                ensure_generic_bound(&mut self.generics, &first_name,
                    &format!("{}<{item_name}, {cursor_name}>", trait_name(tcx, middle)));
                ensure_generic_bound(&mut self.generics, &cursor_name,
                    &format!("{}<{item_name}>", trait_name(tcx, iterator)));
            }
            return Ok(());
        }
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

    // A local bound like R: Transform<I::Item> can reuse the earlier
    // witness for I. Match the rustc parameter and associated item, since
    // unrelated traits can both declare a type with the same name.
    fn structural_trait_type_argument(&self, types: &Types<'tcx>, ty: ty::Ty<'tcx>) -> bool {
        match ty.kind() {
            ty::Bool
            | ty::Char
            | ty::Int(_)
            | ty::Uint(_)
            | ty::Float(_)
            | ty::Str
            | ty::Param(_) => true,
            ty::Array(inner, _) | ty::Slice(inner) => {
                self.structural_trait_type_argument(types, *inner)
            }
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.structural_trait_type_argument(types, field)),
            ty::Adt(def, args) => {
                // Cow has an explicit owned/borrowed Blood representation,
                // so its lifetime is representation detail rather than an
                // unmodeled field hidden behind type erasure. Other ADTs may
                // hide references or const-generic layout behind arguments
                // that Blood cannot encode.
                let cow = types.tcx.is_diagnostic_item(rustc_span::sym::Cow, def.did());
                (cow
                    || args
                        .iter()
                        .all(|argument| matches!(argument.kind(), ty::GenericArgKind::Type(_))))
                    && args
                        .types()
                        .all(|inner| self.structural_trait_type_argument(types, inner))
            }
            ty::Alias(_, _) => self.blood_with_current_projections(types, ty).is_ok(),
            _ => false,
        }
    }

    fn encodable_trait_type_argument(
        &self,
        types: &Types<'tcx>,
        argument: ty::Ty<'tcx>,
    ) -> bool {
        // Match emit_projected_trait. Only direct projections use the
        // current witness environment. A composite like Option<I::Item>
        // must render as a signature type without leaking the trait's T.
        self.structural_trait_type_argument(types, argument)
            && (matches!(argument.kind(), ty::Alias(..))
                || types.signature_type(argument).is_ok())
    }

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

    fn fixed_input_projection(&self, tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<String> {
        self.callback_projection?;
        let ty::Alias(_, alias) = ty.kind() else { return None };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else { return None };
        let ty::Param(p) = alias.args.type_at(0).kind() else { return None };
        let name = projection_name(tcx, p.name, def_id);
        (self.projections.contains(&name) && self.projection_terms.contains_key(&name)).then_some(name)
    }

    // A type-only trait may provide a separate callback input. Keep that
    // exact projection as a synthetic parameter, leaving the other trait
    // instance available to generic calls.
    fn split_callback_projection(&mut self, types: &Types<'tcx>, id: DefId) -> Option<Ty<'tcx>> {
        let tcx = types.tcx;
        if tcx.def_kind(id) != DefKind::Fn { return None; }
        let mut refs = Vec::new();
        let mut callback = None;
        for clause in tcx.param_env(id).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else { continue };
            let bound = bound.skip_binder();
            let ty::Param(_) = bound.self_ty().kind() else { continue };
            if tcx.is_lang_item(bound.def_id(), crate::LangItem::Fn)
                && let ty::Tuple(args) = bound.trait_ref.args.type_at(1).kind()
                && args.len() == 1
            {
                if callback.replace(args[0]).is_some() { return None; }
            }
            if types.encodes_trait_type_parameters(bound.def_id()) && bound.trait_ref.args.len() > 1 {
                refs.push(bound.trait_ref);
            }
        }
        let [a, b] = refs.as_slice() else { return None };
        let term = callback?;
        let ty::Alias(_, alias) = term.kind() else { return None };
        let ty::AliasTyKind::Projection { def_id: item } = alias.kind else { return None };
        let ty::Param(param) = alias.args.type_at(0).kind() else { return None };
        let owner = tcx.parent(item);
        let env = ty::TypingEnv::post_analysis(tcx, id);
        if a.def_id != owner || b.def_id != owner || !owner.is_local()
            || a.self_ty() != b.self_ty() || a.args == b.args || (a.args != alias.args && b.args != alias.args)
            || tcx.associated_items(owner).in_definition_order().any(|i| i.def_id != item)
            || ![a, b].iter().all(|tr| {
                tr.args.len() == 2 && tr.args[1].as_type().is_some_and(|ty| ty.is_integral())
            })
            || !tcx.type_is_copy_modulo_regions(env, term)
            || tcx.param_env(id).caller_bounds().any(|clause| {
                clause.as_projection_clause().is_some_and(|clause| clause.skip_binder().def_id() == item)
            })
        {
            return None;
        }
        let name = format!("{}_{}", projection_name(tcx, param.name, item), alias.args.type_at(1));
        if tcx.generics_of(id).own_params.iter().any(|p| type_param_name(p.name, p.index) == name) {
            return None;
        }
        let normal = tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(term)).ok()?;
        if !matches!(normal.kind(), ty::Alias(_, resolved)
            if alias.kind == resolved.kind && alias.args == resolved.args)
        {
            return None;
        }
        self.nested_projections.insert(term, (None, name.clone()));
        self.nested_projections.insert(normal, (None, name.clone()));
        self.generics.push(format!("{name}: Copy"));
        self.projection_copies.insert(name);
        Some(normal)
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
            if let Some(ty::Alias(_, alias)) = self.callback_projection.map(|ty| ty.kind())
                && alias.args == bound.trait_ref.args && matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if tcx.parent(def_id) == owner)
            {
                return None;
            }
            (bound.def_id() == owner
                && !self.forwarded_argument.is_some_and(|selected|
                    selected.def_id == owner && selected.self_ty() == bound.self_ty()
                        && bound.trait_ref != selected)
                && matches!(bound.self_ty().kind(), ty::Param(p) if p.index == param.index))
            .then_some(bound.trait_ref)
        });
        let mut arguments = Vec::new();
        for formal in &tcx.generics_of(owner).own_params {
            if !types.encodes_trait_type_parameters(owner)
                || !matches!(
                    formal.kind,
                    ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
                )
                || formal.name == rustc_span::kw::SelfUpper
            {
                continue;
            }
            if matches!(formal.kind, ty::GenericParamDefKind::Const { .. }) {
                let rendered = explicit_trait
                    .and_then(|tr| tr.args.get(formal.index as usize))
                    .and_then(|arg| arg.as_const())
                    .filter(|value| matches!(value.kind(), ty::ConstKind::Param(_)))
                    .map_or_else(|| type_param_name(formal.name, formal.index), |value| {
                        types.const_argument(value).unwrap_or_else(|_| type_param_name(formal.name, formal.index))
                    });
                arguments.push(rendered);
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
            // The input projection may need a conversion to a different
            // target than other clients of the same scalar. Keep a generic
            // slot with a single scalar witness instead of imposing a global
            // Into implementation on the scalar.
            if let Some(ty::Alias(_, alias)) = self.callback_projection.map(|ty| ty.kind())
                && is_param(alias.args.type_at(0))
                && let Some(&scalar) = concrete_terms.get(&item)
                && scalar.is_integral() && !wide_int(scalar)
                && !matches!(scalar.kind(), ty::Uint(ty::UintTy::Usize) | ty::Int(ty::IntTy::Isize))
                && let Some(rendered) = &explicit
            {
                let marker = format!("BaFixed_{rendered}");
                types.witness_declarations.borrow_mut().insert(marker.clone(), format!(
                    "pub trait {marker} {{}}\n\nimpl {marker} for {rendered} {{}}"
                ));
                arguments.push(name.clone());
                symbolic_names.push(name.clone());
                declarations.push(format!("{name}: Copy + {marker}"));
                self.projection_copies.insert(name.clone());
                self.projection_terms.insert(name, scalar);
            } else if let Some(term) = explicit {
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
                    if self.callback_projection.is_some() && self.nested_projections.contains_key(&bound.self_ty()) {
                        continue;
                    }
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
        let mut text = if tcx.is_diagnostic_item(rustc_span::sym::AsRef, owner) {
            let mut flat = false;
            let mut slice_targets = Vec::<(ty::Ty<'tcx>, String)>::new();
            for clause in tcx.param_env(id).caller_bounds() {
                let Some(bound) = clause.as_trait_clause().map(|c| c.skip_binder()) else {
                    continue;
                };
                if bound.def_id() != owner
                    || !matches!(bound.self_ty().kind(), ty::Param(p) if p.index == param.index)
                {
                    continue;
                }
                if let Some(target) = crate::types::asref_slice_target(tcx, owner, bound.trait_ref.args)
                    && target.has_non_region_param()
                {
                    if let Ok(rendered) = self.blood_with_current_projections(types, target)
                        && !slice_targets.iter().any(|(existing, _)| *existing == target)
                    {
                        slice_targets.push((target, rendered));
                    }
                } else {
                    flat = true;
                }
            }
            let mut text = String::new();
            if flat || slice_targets.is_empty() {
                text.push_str(&format!(" + {}", trait_name(tcx, owner)));
            }
            for (_, rendered) in slice_targets {
                text.push_str(&format!(
                    " + {}<{}>",
                    crate::types::ASREF_SLICE_WITNESS,
                    rendered
                ));
            }
            text
        } else if arguments.is_empty() {
            format!(" + {}", trait_name(tcx, owner))
        } else {
            format!(" + {}<{}>", trait_name(tcx, owner), arguments.join(", "))
        };
        // A type-only relation is still part of the caller's contract.
        // Give the second instance a separate, scalar-indexed witness so
        // the callback cannot choose an unrelated associated type.
        if let Some(term) = self.callback_projection
            && let ty::Alias(_, alias) = term.kind()
            && let ty::AliasTyKind::Projection { def_id } = alias.kind
            && tcx.parent(def_id) == owner && is_param(alias.args.type_at(0))
            && let Some((_, projected)) = self.nested_projections.get(&term)
        {
            let marker = format!("BaProjection_{}_{}", trait_name(tcx, owner), alias.args.type_at(1));
            types.witness_declarations.borrow_mut().insert(
                marker.clone(), format!("pub trait {marker}<T> {{}}")
            );
            text.push_str(&format!(" + {marker}<{projected}>"));
        }
        if iterator_identity
            && let Some(iterator) = tcx.lang_items().get(crate::LangItem::Iterator)
            && !self.traits.contains(&(iterator, param.index))
        {
            text.push_str(&self.emit_projected_trait(types, id, param, iterator));
        }
        text
    }

    // The guarded call can prove a local higher-ranked trait via a blanket
    // impl (e.g. FnMut(&I::Item) -> K). Expose the callee's witness at the
    // host boundary only for an identity substitution with a fixed output.
    fn forward_guard_bounds(
        &mut self,
        types: &Types<'tcx>,
        id: DefId,
        body: &hir::Body<'tcx>,
    ) {
        let tcx = types.tcx;
        let Some(call) = direct_tail(body.value) else { return };
        let check = tcx.typeck_body(body.id());
        let Some(target) = check.type_dependent_def_id(call.hir_id) else { return };
        let args = check.node_args(call.hir_id);
        if args != ty::GenericArgs::identity_for_item(tcx, id)
            || args != ty::GenericArgs::identity_for_item(tcx, target)
            || crate::types::repeated_parameterized_bound(types, target)
        {
            return;
        }
        for clause in tcx.param_env(target).caller_bounds() {
            let Some(bound) = clause.as_projection_clause() else { continue };
            let projection = bound.skip_binder();
            let receiver = projection.projection_term.self_ty();
            let ty::Param(param) = receiver.kind() else { continue };
            let owner = tcx.parent(projection.def_id());
            let Some(input) = projection.projection_term.args.get(1).and_then(|a| a.as_type()) else {
                continue;
            };
            let ty::Ref(_, item, hir::Mutability::Not) = *input.kind() else { continue };
            if self.traits.contains(&(owner, param.index))
                || shared_item_argument(tcx, target, owner, receiver, item) != Some(projection.def_id())
                || associated_types(tcx, owner).as_slice() != [projection.def_id()]
                || !types.encodes_trait_type_parameters(owner)
                || self.blood_with_current_projections(types, item).is_err()
            {
                continue;
            }
            let formal = tcx.generics_of(id).param_at(param.index as usize, tcx);
            let name = type_param_name(formal.name, formal.index);
            let bound = self.emit_projected_trait(types, target, formal, owner);
            ensure_generic_bound(&mut self.generics, &name, bound.trim_start_matches(" + "));
        }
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
                    // A shared iterator pair stores its associated item in
                    // the state of the two handles, outside the tuple itself.
                    || matches!(ty.kind(), ty::Tuple(parts) if parts.len() == 2
                        && parts[0] == parts[1]
                        && types.uses_iterator_item_field(parts[0], owner, param.index))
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
                            !matches!(ty.kind(), ty::Param(_))
                                && !iterator_item(ty)
                                && self.projected_trait_argument(types, owner, ty).is_none()
                                && !self.encodable_trait_type_argument(types, ty)
                        }
                        None => match arg.as_const() {
                            Some(value) => !matches!(value.kind(), ty::ConstKind::Param(_)),
                            None => arg.as_region().is_none(),
                        },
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

    // rustc normalizes both projections to the same type. Keep the public
    // parameter slots for callers but use the canonical type in every bound,
    // including bounds propagated from calls after signature construction.
    fn equalize_projections(
        &mut self,
        tcx: TyCtxt<'tcx>,
        methods: &[crate::lower::IteratorMethod],
    ) {
        for (from, to) in &self.projection_substitutions {
            let Some(&(_, index, item)) = self.projection_sources.get(from) else { continue };
            let Some(&(_, other, _)) = self.projection_sources.get(to) else { continue };
            // A prefixed collect passes an iterator item directly into a
            // different trait's Item parameter. Use rustc's equality for
            // both bounds, keeping the public generic slots in place.
            if other != index && !methods.iter().any(|method| {
                method.kind == crate::lower::IteratorMethodKind::PrefixedCollect
                    && method.arguments[1] == *to
            })
            {
                continue;
            }
            let args = ty::GenericArgs::identity_for_item(tcx, item);
            for clause in tcx.explicit_item_bounds(item).iter_instantiated_copied(tcx, args) {
                let Some(bound) = clause.skip_norm_wip().0.as_trait_clause() else { continue };
                let tr = bound.skip_binder().def_id();
                if tr.is_local() && tcx.generics_of(tr).count() == 1 && associated_types(tcx, tr).is_empty() {
                    ensure_generic_bound(&mut self.generics, to, &trait_name(tcx, tr));
                    self.nested_traits.insert(tr);
                }
            }
            for decl in &mut self.generics {
                if let Some((name, bounds)) = decl.split_once(": ") {
                    *decl = format!("{name}: {}", crate::types::replace_type_token(bounds, from, to));
                }
            }
            if let Some(bounds) = self.generics.iter().find_map(|decl| decl.strip_prefix(&format!("{from}: "))).map(str::to_owned) {
                for bound in bounds.split(" + ") {
                    ensure_generic_bound(&mut self.generics, to, bound);
                }
            }
        }
    }

    pub(crate) fn code(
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
        if self.operations.is_empty() {
            for operation in &self.loan_operations {
                operation.relax_receiver(&mut generics);
            }
        }
        if !self.state_methods.is_empty() {
            let bounds = self.state_methods.keys().cloned().collect::<Vec<_>>().join(" + ");
            generics.push(format!("BaDispatch: {bounds}"));
        }
        let mut providers = BTreeMap::<_, Vec<_>>::new();
        for operation in &self.loan_operations {
            providers.entry(operation.provider()).or_default().push(operation.dispatch_bound());
        }
        for (provider, bounds) in providers {
            generics.push(format!("{provider}: {}", bounds.join(" + ")));
        }
        if !generics.is_empty() {
            head.push_str(&format!("<{}>", generics.join(", ")));
        }
        let head = self.finish_header(head, read_dispatch);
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

    fn finish_header(&self, mut head: String, read_dispatch: bool) -> String {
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
        } else if self.cursor_fields.is_some() || self.cursor_constructor.is_some() {
            head.push_str(&format!(" from {{ {}, {} }}", self.params[0].0, self.params[1].0));
        } else if let Some(input) = self.shared_view_input {
            head.push_str(&format!(" from {{ {} }}", self.params[input].0));
        } else if !self.slice_view_sources.is_empty() && !self.effects.mutable.is_empty() && self.output.starts_with('[') {
            let names = self.slice_view_sources.iter().map(|&input| self.params[input].0.as_str()).collect::<Vec<_>>();
            head.push_str(&format!(" from {{ {} }}", names.join(", ")));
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
        head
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
    // Concrete Iterator types whose BaIteratorFold witness impl is demanded by
    // an instantiation: (implementor, item, accumulator) -> rendered impl or
    // None when no sound implementation exists (a custom fold whose body did
    // not translate, or an adapter shape not yet forwarded). Demand-driven:
    // nothing is emitted for types a concrete instantiation never requires.
    pub fold_witness_impls:
        std::cell::RefCell<std::collections::BTreeMap<(String, String, String), Option<String>>>,
    // Concrete types passed to a generic function that calls into_iter.
    into_iterator_demands: std::cell::RefCell<Vec<(Key<'tcx>, Ty<'tcx>)>>,
    // Concrete numeric conversion targets demanded through the standard Into
    // witness at a resolved conversion site. The witness implementation for
    // primitive pairs is core library semantics, synthesized only for targets
    // a real conversion requires.
    pub into_numeric_demands: std::cell::RefCell<Vec<(String, String)>>,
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
    if target_ty.is_str() {
        if variant_slot::string_forward(tcx, check, receiver) != Some(self_binding) {
            return false;
        }
    } else if !matches!(receiver.kind, ExprKind::Cast(..)) {
        return false;
    }
    if let ExprKind::Cast(cast_input, _) = receiver.kind
        && (check.expr_ty(receiver) != target_ty
        || check.expr_ty(cast_input) != source_ty
        || local_path_binding(check, cast_input) != Some(self_binding))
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
        || !(same_width_primitive_ints(tcx, canonical_ty, duplicate_ty)
            || canonical_ty.is_str() && variant_slot::is_string(tcx, duplicate_ty))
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
        self.witness_impls_filtered(tr, |_| true)
    }

    fn witness_impls_filtered(
        &self,
        tr: DefId,
        include: impl Fn(DefId) -> bool,
    ) -> Vec<(DefId, Ty<'tcx>, String)> {
        let tcx = self.types.tcx;
        let mut rows = Vec::new();
        for &imp in self
            .types
            .trait_implementations
            .get(&tr)
            .into_iter()
            .flatten()
        {
            if !include(imp) {
                continue;
            }
            let ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
            if ty.has_non_region_param() || wide_int(ty) || crate::types::uninhabited_ty(tcx, ty, 0)
            {
                continue;
            }
            let rendered = if tr.is_local() && self.types.exclusive_loan(ty).is_some() {
                self.types.partial_view_type(ty)
            } else {
                self.types.blood(ty)
            };
            if let Ok(name) = rendered {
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
            nested_witness: None,
            witness: None,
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

    // Resolve Iterator::Item before selecting a comparison. Primitive
    // comparisons require matching operands, including a fixed RHS.
    fn projected_comparison(&self, op: &Operation<'tcx>, implementor: Ty<'tcx>) -> Option<String> {
        let tcx = self.types.tcx;
        let (assoc, site) = op.projection?;
        if !tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, assoc) {
            return None;
        }
        let owner = tcx.trait_of_assoc(op.method)?;
        let item = implemented_type(tcx, implementor, assoc)?;
        let body = if tcx.is_diagnostic_item(rustc_span::sym::Ord, owner)
            && tcx.item_name(op.method).as_str() == "cmp"
            && item.is_integral() && !wide_int(item)
        {
            ordering_expression("arg0", "arg1", &op.result)
        } else if (tcx.is_lang_item(owner, crate::LangItem::PartialEq)
            || tcx.is_lang_item(owner, crate::LangItem::PartialOrd))
            && item.is_integral() && !wide_int(item)
            && site.len() == 2
            && (site[0] == site[1] || site.type_at(1) == item)
            && let Some(operator) = primitive_operation(tcx.item_name(op.method).as_str(), op.arg_count)
        {
            format!("(arg0 {operator} arg1)")
        } else if tcx.is_lang_item(owner, crate::LangItem::PartialEq)
            && site.len() == 2 && site[0] == site[1]
            && matches!(site.type_at(0).peel_refs().kind(), ty::Alias(_, alias)
                if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == assoc)
                    && matches!(alias.args.type_at(0).kind(), ty::Param(_)))
        {
            match structural_comparison(tcx, item, "eq", "arg0", "arg1", 0, &op.result) {
                Some(equal) if tcx.item_name(op.method).as_str() == "ne" => format!("!({equal})"),
                Some(equal) => equal,
                None => self.projected_equality(op, owner, item)?,
            }
        } else if tcx.is_diagnostic_item(rustc_span::sym::Ord, owner)
            || (tcx.is_lang_item(owner, crate::LangItem::PartialOrd)
                && site.len() == 2 && (site[0] == site[1] || site.type_at(1) == item))
        {
            structural_comparison(tcx, item, tcx.item_name(op.method).as_str(), "arg0", "arg1", 0, &op.result)?
        } else {
            return None;
        };
        let input = self.types.blood(item).ok()?;
        Some(format!(
            "fn {}(arg0: {input}, arg1: {input}) -> {} {{ {body} }}",
            op.name, op.result
        ))
    }

    // Resolve PartialEq<Item> on the element, not on the iterator. Only
    // the inherited ne may be implemented by negating the resolved eq.
    fn projected_equality(&self, op: &Operation, owner: DefId, item: Ty<'tcx>) -> Option<String> {
        let tcx = self.types.tcx;
        let ne = tcx.item_name(op.method).as_str() == "ne";
        if self.types.vec_element(item).is_some_and(|t| t.is_integral() && !wide_int(t)) {
            let operator = if ne { "!=" } else { "==" };
            return Some(format!("arg0 {operator} arg1"));
        }
        if !matches!(item.kind(), ty::Adt(def, args) if def.did().is_local() && args.is_empty())
            || !self.types.is_copy(item)
        {
            return None;
        }
        let env = ty::TypingEnv::fully_monomorphized();
        let args = tcx.mk_args(&[item.into(), item.into()]);
        let resolve = |id| {
            ty::Instance::try_resolve(tcx, env, id, args).ok().flatten().map(|i| i.def_id())
        };
        let mut method = resolve(op.method)?;
        let inherited = ne && method == op.method;
        if inherited {
            let eq = tcx.associated_items(owner).in_definition_order()
                .find(|item| item.name().as_str() == "eq")?;
            method = resolve(eq.def_id)?;
        }
        let target = self.functions.get(&Key::original(method))?;
        if !method.is_local() || !target.generics.is_empty() || !target.supports_operation(op)
            || !target.owned.is_empty() || target.caller_context.is_some()
        {
            return None;
        }
        let prefix = if inherited { "!" } else { "" };
        Some(format!("{prefix}{}(arg0, arg1)", target.name))
    }

    // The solver proves a blanket impl for one concrete type. The witness has
    // no rows, so only the trait's own Self parameter may be involved.
    fn blanket_marker_holds(&self, owner: DefId, actual: Ty<'tcx>) -> bool {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;
        let tcx = self.types.tcx;
        if tcx.generics_of(owner).count() != 1
            || !tcx.generics_of(owner).has_self
            || actual.has_non_region_param()
            || self.types.blood(actual).is_err()
        {
            return false;
        }
        let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
        infcx.predicate_must_hold_modulo_regions(&Obligation::new(
            tcx,
            ObligationCause::dummy(),
            ty::ParamEnv::empty(),
            ty::TraitRef::new(tcx, owner, tcx.mk_args(&[actual.into()])),
        ))
    }

    fn concrete_local_witness_supported(&self, owner: DefId, actual: Ty<'tcx>) -> bool {
        let tcx = self.types.tcx;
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
        if tcx.is_diagnostic_item(rustc_span::sym::Default, owner)
            && let ty::Adt(def, args) = actual.kind()
            && tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
        {
            return self.types.global_allocator(args) && self.types.blood(actual).is_ok()
                && self.functions.values()
                    .filter(|f| f.todo.is_none())
                    .flat_map(|f| &f.operations)
                    .filter(|op| op.owner == owner)
                    .all(|op| op.name == "default" && op.arg_count == 0 && op.result == "Self");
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
            // A marker trait implemented only through a blanket impl has no
            // concrete row in witness_impls. Its empty witness restates what
            // rustc already proves: accept it when no operation row is
            // demanded anywhere and the solver confirms the obligation.
            let demanded = self
                .functions
                .values()
                .filter(|function| function.todo.is_none())
                .flat_map(|function| function.operations.iter())
                .any(|operation| operation.owner == owner);
            return !demanded && self.blanket_marker_holds(owner, actual);
        };
        let operations: BTreeMap<_, _> = self
            .functions
            .values()
            .filter(|function| function.todo.is_none())
            .flat_map(|function| function.operations.iter())
            .filter(|operation| operation.owner == owner)
            .map(|operation| (operation.name.clone(), operation.clone()))
            .collect();
        for operation in operations.values() {
            // The projected size intrinsic is emitted from the concrete
            // Rust layout. It has no translated method body to validate.
            if operation.constant && let Some((assoc, _)) = operation.projection
                && operation.method == assoc
            {
                if implemented_type(tcx, implementor_ty, assoc)
                    .and_then(|ty| crate::lower::layout_bytes(tcx, ty)).is_none()
                {
                    return false;
                }
                continue;
            }
            if let Some(crate::lower::Witness::ImplOrdinal(impls)) = &operation.witness {
                if !impls.contains(&imp) {
                    return false;
                }
                continue;
            }
            if operation.name == "into_iter_next" {
                if !self.composite_into_iter_next_supported(operation, owner, implementor_ty) {
                        return false;
                }
                continue;
            }
            if self.projected_comparison(operation, implementor_ty).is_some() {
                continue;
            }
            if !tcx.impl_item_implementor_ids(imp).contains_key(&operation.method)
                && (iterator_reduction_trait_default(tcx, operation, &operations).is_some()
                    || iterator_find_trait_default(tcx, operation, &operations).is_some()
                    || io_write_fmt_trait_default(tcx, operation, &operations).is_some()
                    || io_write_all_trait_default(tcx, operation, &operations).is_some())
                && !crate::lower::iterator_try_fold_overridden(
                    tcx, ty::TypingEnv::fully_monomorphized(), owner, implementor_ty,
                )
            {
                continue;
            }
            // Without a trait-wide next row the emitter can still implement
            // reductions using the translated local next or next_back.
            if (matches!(tcx.item_name(operation.method).as_str(), "fold" | "rfold" | "all" | "any" | "count" | "last" | "nth")
                || matches!(operation.name.as_str(), "item_clone" | "item_collect_Vec_Self_Item_" | "size_hint"))
                && let Ok(implementor) = self.types.blood(implementor_ty)
                && let Some(item) = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)
                && let Some(element) = implemented_type(tcx, implementor_ty, item)
                && let Ok(argument) = self.types.blood(element)
                && synthesized_iterator_reduction(
                    self, operation, (imp, implementor_ty), &implementor, &[item], &[argument], &[],
                ).is_some()
            {
                continue;
            }
            // A constant row holds the value that rustc evaluates for the
            // implementor, exactly as the emitted witness does.
            if matches!(tcx.def_kind(operation.method), DefKind::AssocConst) {
                let target = tcx.impl_item_implementor_ids(imp).get(&operation.method).copied();
                let args = match (target, implementor_ty.kind()) {
                    (Some(_), ty::Adt(_, args)) if !implementor_ty.has_non_region_param()
                        && tcx.generics_of(imp).count() == args.len() => *args,
                    _ => return false,
                };
                if constant_value(tcx, target.unwrap(), args).is_err() {
                    return false;
                }
                continue;
            }
            // A method on an associated type dispatches on the type that this
            // implementor selects, exactly as the emitted witness does.
            let mut dispatch = (imp, implementor_ty);
            if let Some((assoc, _)) = operation.projection
                && operation.method != assoc
                && tcx.associated_item(operation.method).is_method()
                && let Some(method_trait) = tcx.trait_of_assoc(operation.method)
                && method_trait.is_local()
                && let Some(projected) = implemented_type(tcx, implementor_ty, assoc)
                && let Some(found) = operator_impl(tcx, method_trait, projected)
            {
                dispatch = (found, projected);
            }
            let key = self.witness_key(operation, dispatch.0, dispatch.1);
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

    fn validate_concrete_witnesses(
        &mut self,
        ids: &[Key<'tcx>],
        transitive: &HashMap<Key<'tcx>, Vec<(DefId, Ty<'tcx>)>>,
        supplied: &HashSet<(Key<'tcx>, DefId, Ty<'tcx>)>,
    ) {
        loop {
            let mut changed = false;
            for &id in ids {
                let unsupported = {
                    let function = &self.functions[&id];
                    function.todo.is_none()
                        && (function
                            .concrete_witnesses
                            .iter()
                            .any(|&(owner, actual)| {
                                !supplied.contains(&(id, owner, actual))
                                    && !self.concrete_local_witness_supported(owner, actual)
                            })
                            || transitive.get(&id).is_some_and(|required| {
                                let tcx = self.types.tcx;
                                // The TrustedLen specialization of eq fires
                                // only when BOTH cursors carry the marker:
                                // it then answers false for provably different
                                // lengths without polling, changing observable
                                // poll counts. Count the eq-deferred entries of
                                // this instance; two marked sides refuse it.
                                let trusted_len = crate::types::trusted_len_def(tcx);
                                // The left cursor carries the eq entry, the
                                // right one the ne marker. The specialization
                                // fires only when one marked type appears on
                                // each side of the same instance.
                                let trusted = |name: &str| {
                                    required.iter().any(|&(owner, actual)| {
                                        tcx.item_name(owner).as_str() == name
                                            && trusted_len.is_some_and(|tr| {
                                                Function::implied_trait(tcx, id.id, tr, actual)
                                            })
                                    })
                                };
                                if trusted("eq") && trusted("ne") {
                                    return true;
                                }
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
                                    }
                                })
                            }))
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
        f.component_body = variant.code(&body, false, true, None, false);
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
        let previous_objects = self
            .types
            .object_names
            .replace(self.functions[&key].object_names.clone());
        let previous_loan_args = self.types.mutable_loan_args.replace(true);
        let previous_norm_env = self
            .types
            .norm_env
            .replace(Some(ty::TypingEnv::post_analysis(self.types.tcx, key.id)));
        let previous_env = self
            .types
            .typing_env
            .replace(if self.functions[&key].legacy_copy {
                None
            } else {
                Some(ty::TypingEnv::post_analysis(self.types.tcx, key.id))
            });
        let mut lower = Lower::new(self, key);
        if components {
            lower.component_ops = Some(Vec::new());
        }
        let body = self.types.tcx.hir_body_owned_by(key.id.expect_local());
        let dispatch_only = self.functions[&key].repeated_bound && self.functions[&key].callback_projection.is_none();
        // A cursor proof already accounts for every table use, including
        // moves on consumption and exclusive loans on short-circuit search.
        let table_uses = match self.functions[&key].entry_fold {
            Some(entry_fold::EntryFold::Cursor(_) | entry_fold::EntryFold::Flag(_) | entry_fold::EntryFold::FindFlag(_)) => Ok(()),
            // A refused find_map substitution cannot fall back to the
            // ordinary iterator ABI: the original accepts a Vec remainder.
            None if !key.is_original() && self.functions.get(&Key::original(key.id))
                .is_some_and(|f| matches!(f.entry_fold, Some(entry_fold::EntryFold::FindFlag(_)))) =>
            {
                Err("unsupported flag search substitution".into())
            }
            _ => lower.check_key_tables(body),
        };
        let mut code = (if let Err(reason) = table_uses
            .and_then(|()| lower.check_chunk_views(body))
            .and_then(|()| lower.prepare_set_visits(body))
            .and_then(|()| lower.prepare_tree_fields(body))
        {
            lower.fatal = true;
            Err(reason)
        } else if dispatch_only {
            Err(REPEATED_BOUND.into())
        } else if let Some(plan) = &self.functions[&key].object_forward {
            plan.render(self, key, &mut lower)
        } else if let Some(target) = self.functions[&key].mapped_terminal {
            mapped_terminal::render(self, key, target, &mut lower)
        } else if let Some(plan) = &self.functions[&key].pair_loan {
            plan.render(self, &mut lower)
        } else if let Some(plan) = &self.functions[&key].format_iter {
            plan.render(self, &mut lower)
        } else if let Some(code) = lower.prefix_drop(body) {
            Ok(code)
        } else if !self.functions[&key].callback_record.is_empty() {
            lower.local_effect_machine()
        } else if let Some(view) = &self.functions[&key].tree_delete {
            lower.tree_delete_body(body, view).ok_or_else(|| {
                lower.fatal = true;
                "unproved tree reclamation".to_string()
            })
        } else if let Some(view) = &self.functions[&key].tree_insert {
            lower.tree_insert_body(body, view).ok_or_else(|| {
                lower.fatal = true;
                "unproven tree insertion".to_string()
            })
        } else if let Some(view) = &self.functions[&key].tree_write {
            lower.tree_write_body(body, view).ok_or_else(|| {
                lower.fatal = true;
                "unproven pointer update".to_string()
            })
        } else if let Some(pairs) = &self.functions[&key].branch_choice {
            lower.branch_choice_body(pairs)
        } else if let Some(view) = &self.functions[&key].field_slice
            && view.projected()
        {
            lower.projected_slice_body(view.args)
        } else if let Some(view) = &self.functions[&key].field_slice
            && view.projected_element()
        {
            lower.projected_element_body(view.args, view.element)
        } else if self.functions[&key].field_slice.as_ref().is_some_and(|v| v.checked_projection()) {
            lower.expr(body.value)
        } else if let Some(view) = &self.functions[&key].field_slice
            && view.projected_write()
        {
            let result = lower.local_effect_machine();
            if result.is_err() && view.unchecked_write() {
                lower.fatal = true;
            }
            result
        } else if self.functions[&key].returned_closure {
            match returned_closure(self.types.tcx, key.id) {
                Some((_, inner)) => lower.expr(inner.value).map(|value| format!("{{ {value} }}")),
                None => Err("returned closure body".into()),
            }
        } else if let Some(chain_next) = lower.chain_iter_next_body(body) {
            Ok(chain_next)
        } else if let Some(view) = &self.functions[&key].table_capacity {
            Ok(view.body(&self.functions[&key].params[0].0))
        } else if let Some(visit) = &self.functions[&key].map_visit {
            let result = lower.map_visit_body(body, visit);
            if result.is_err() {
                lower.fatal = true;
            }
            result
        } else if let Some(view) = &self.functions[&key].pointer_lookup {
            lower.pointer_lookup_body(body, view).ok_or_else(|| {
                lower.fatal = true;
                "unproven pointer lookup".to_string()
            })
        } else if let Some(cursor) = &self.functions[&key].pointer_cursor {
            lower.pointer_cursor_body(body, cursor).ok_or_else(|| {
                lower.fatal = true;
                "unproven pointer cursor".to_string()
            })
        } else if let Some(view) = &self.functions[&key].link_view {
            let result = lower.link_view_body(body, view);
            if result.is_err() {
                lower.fatal = true;
            }
            result
        } else if self.functions[&key].chain_cursor {
            let result = lower.mutable_cursor_body(body);
            if result.is_err() {
                lower.fatal = true;
            }
            result
        } else if let Some(drain) = lower.drain_body() {
            Ok(drain)
        } else if let Some(mode) = self.functions[&key].chain_view {
            let result = lower.chain_view_body(body, mode);
            if result.is_err() {
                lower.fatal = true;
            }
            result
        } else if self.functions[&key].state_input || self.functions[&key].state_output {
            lower.state_loan_body(body)
        } else if let Some(adapter) = &self.functions[&key].thread_once {
            lower.thread_once_body(adapter)
        } else if let Some(notify) = &self.functions[&key].thread_notify
            && notify.direct()
        {
            lower.thread_notify_body(notify)
        } else if let Some(fold) = &self.functions[&key].entry_fold {
            fold.render(self, &mut lower)
        } else if let Some(fold) = &self.functions[&key].group_fold {
            Ok(fold.render(self.types.tcx.sess.overflow_checks()))
        } else if let Some(code) = &self.functions[&key].error_source {
            Ok(code.clone())
        } else if let Some(field) = &self.functions[&key].opaque_error_view {
            let owner = &self.functions[&key].params[0].0;
            Ok(format!(
                "{{ match {owner}.{field} {{ .None => .None, .Some(baCause) => .Some(baCause) }} }}"
            ))
        } else if let Some(cursor_loop::Plan::Forward(id, limit)) = self.functions[&key].cursor_loop {
            lower.cursor_forward(id, limit)
        } else if let Some(code) = &self.functions[&key].cursor_constructor {
            Ok(code.clone())
        } else if let Some(witness) = &self.functions[&key].consuming_projection {
            let root = &self.functions[&key].params[0].0;
            Ok(format!("{{ {witness}.invoke(move {root}) }}"))
        } else if let Some(code) = &self.functions[&key].boxed_stream_body {
            Ok(code.clone())
        } else if let Some(code) = &self.functions[&key].chunk_stream_body {
            Ok(code.clone())
        } else if self.functions[&key].pod_rows.is_some() {
            lower.pod_rows()
        } else if let Some(code) = &self.functions[&key].regroup_body {
            Ok(code.clone())
        } else if let Some(row) = &self.functions[&key].row_body {
            Ok(row.code.clone())
        } else if let Some(scan) = &self.functions[&key].returned_scan {
            let code = lower.returned_scan(scan);
            lower.fatal |= code.is_err();
            code
        } else if let Some(entry) = &self.functions[&key].map_entry {
            entry.render(&self.types, &mut lower)
        } else if let Some(slot) = &self.functions[&key].variant_slot {
            slot.render(self, &mut lower, &self.functions[&key].params[slot.input].0)
        } else if let Some((loan, state)) = &self.functions[&key].cursor_fields {
            let f = &self.functions[&key];
            let owner = &f.params[0].0;
            let payload = &f.params[1].0;
            let view = &f.output;
            Ok(format!("{{\n    assert {owner}.len() == 1\n    {view} {{ {loan}: {owner}, {state}: move {payload} }}\n}}"))
        } else if let Some((loan, state, initial)) = &self.functions[&key].stateful_reborrow {
            let function = &self.functions[&key];
            let owner = &function.params[0].0;
            let output = &function.output;
            Ok(format!("{{\n    assert {owner}.len() == 1\n    {output} {{ {loan}: {owner}, {state}: {initial} }}\n}}"))
        } else if self.functions[&key].wrapper_reborrow {
            let owner = &self.functions[&key].params[0].0;
            Ok(format!("{{\n    assert {owner}.len() == 1\n    {owner}\n}}"))
        } else if let Some(path) = &self.functions[&key].reference_field {
            Ok(format!("{{\n    assert this.{path}.len() == 1\n    this.{path}\n}}"))
        } else if self.functions[&key].display_fmt {
            lower.fmt_root(body.value)
        } else if let Some(mode) = self.functions[&key].format_object {
            lower.format_object_body(body, mode)
        } else if let Some(StaticObject::Named(value) | StaticObject::Promoted(value)) =
            &self.functions[&key].static_object
        {
            Ok(value.clone())
        } else if let Some(dispatch) = &self.functions[&key].enum_dispatch {
            Ok(dispatch.render(self.types.tcx, &mut lower.operations))
        } else if let Some(name) = &self.functions[&key].tuple_closure {
            lower.clone_witness().ok_or_else(|| "missing Clone witness".to_string())
                .map(|_| format!("{{ {name} {{ source: source }} }}"))
        } else if let Some(tag) = self.functions[&key].any_type_id {
            Ok(format!(
                "{{\n    BaAnyRef {{ object: this, tag: ({}u64, {}u64) }}\n}}",
                tag as u64,
                tag >> 64
            ))
        } else if let Some(plan) = &self.functions[&key].rc_owner {
            lower.rc_owner_body(plan)
        } else if let Some(loan) = &self.functions[&key].rc_loan {
            lower.rc_loan_body(body, loan)
        } else if let Some(write) = &self.functions[&key].shared_write {
            lower.shared_write_body(body, write)
        } else if let Some(projection) = &self.functions[&key].rc_projection {
            lower.rc_projection_body(body, projection)
        } else if let Some(builder) = &self.functions[&key].callback_builder {
            lower.callback_builder_body(body, builder)
        } else if let Some(dispatch) = &self.functions[&key].field_dispatch {
            lower.field_dispatch_body(body, dispatch)
        } else if let Some(take) = &self.functions[&key].field_take {
            lower.field_take_body(body, take)
        } else if let Some(read) = &self.functions[&key].shared_read {
            lower.shared_read_body(body, read)
        } else if let Some(plan) = &self.functions[&key].buffered {
            plan.render(self, key, &mut lower)
        } else if let Some(plan) = &self.functions[&key].cell_clone {
            lower.cell_clone_body(plan)
        } else if let Some(pair) = &self.functions[&key].tagged_pair {
            lower.tagged_pair_body(pair, body)
        } else if let Some(constructor) = &self.functions[&key].dynamic_output {
            lower.dynamic_output_body(body, constructor)
        } else if let Some(field) = &self.functions[&key].dynamic_field {
            lower.dynamic_field_body(body, field)
        } else if let Some(hook) = &self.functions[&key].hook_dispatch {
            lower.hook_dispatch_body(body, hook)
        } else if let Some(dispatch) = &self.functions[&key].box_dispatch {
            lower.box_dispatch_body(body, dispatch)
        } else if let Some(dispatch) = &self.functions[&key].rc_dispatch
            && dispatch.direct()
        {
            lower.rc_dispatch_body(dispatch)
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
            read.render(&self.functions[&key].params[0].0, |expr| lower.expr(expr))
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
                        | LoanProjectionKind::EnumVariantKeyedInsert(..)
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
        self.types.object_names.replace(previous_objects);
        self.types.mutable_loan_args.replace(previous_loan_args);
        if code.is_ok()
            && let Some(blocked) = &lower.blocked
        {
            code = Err(blocked.clone());
        }
        // A fallback cannot reuse the validated HIR set projections.
        if code.is_err() && lower.uses_set_visits() {
            lower.fatal = true;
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
        if code.is_err() && !lower.fatal && lower.request.is_none()
            && (key.args.is_some() || lower.has_borrowing_callback())
        {
            let mut fallback = Lower::new(self, key);
            if let Ok(machine) = fallback.local_effect_machine() {
                code = Ok(machine);
                lower = fallback;
            }
        }
        if code.is_ok()
            && let Err(reason) = lower.validate_mir_drops()
        {
            code = Err(reason);
        }
        if code.is_ok()
            && let Err(reason) = lower.validate_ceded_fields(body)
        {
            code = Err(reason);
        }
        if code.is_ok() && !lower.valid_map_tree_uses(body) {
            code = Err("unproven recursive map field use".into());
            lower.fatal = true;
        }
        if code.is_ok() && !lower.valid_chain_uses(body) {
            code = Err("unproven access to owned chain".into());
            lower.fatal = true;
        }
        self.types.nested_projections.replace(previous_nested);
        self.types.typing_env.replace(previous_env);
        self.types.norm_env.replace(previous_norm_env);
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
            // The mapped function item itself is pure. Also reject observable
            // effects from the rest of the map, including transitive calls.
            if let Some(f) = self.functions.get_mut(&target)
                && f.parallel_item && f.todo.is_none()
                && (!f.effects.needs.is_empty() || !f.effects.fails.is_empty()
                    || !f.effects.mutable.is_empty())
            {
                f.todo = Some("effectful parallel specialization".into());
            }
            for &(id, index) in callers.get(&target).into_iter().flatten() {
                let callee = &self.functions[&target];
                let effects = callee.effects.clone();
                // A caller typed against the original borrowed cursor cannot
                // access the owned vector as a pair of borrowed slices.
                let reason = if callee.todo.is_some() {
                    Some(format!("blocked by {}", callee.name))
                } else if callee.snapshot_holder.is_some()
                    || (callee.chunk_snapshot.is_some()
                        && !self.functions[&id].chunk_loop_calls.contains(&index)
                        && !self.functions[&id].snapshot_holder.as_ref()
                            .is_some_and(|holder| matches!(holder.source,
                                SnapshotSource::Chunks(id) if id == target.id)))
                {
                    Some("owned chunks require a matching consumer".into())
                } else {
                    None
                };
                let caller = self.functions.get_mut(&id).unwrap();
                if caller.todo.is_some() {
                    continue;
                }
                if caller.rc_slots.as_ref().is_some_and(|slots| slots.requires_pure(target.id))
                    && (!effects.needs.is_empty() || !effects.fails.is_empty() || !effects.mutable.is_empty())
                {
                    caller.todo = Some("effectful argument under an Rc vector loan".into());
                    queue.push(id);
                    continue;
                }
                if reason.is_some() {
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
    // fmt::Arguments exposes the already formatted text and whether it is a
    // single literal, not the internal write fragment vector used by the
    // io::Write default. Pass exactly that public view to an override.
    if operation_ty == "BaIoFmtArguments" && callee_ty == "BaFmtArguments" {
        return Some(format!(
            "{{ BaFmtArguments {{ text: {value}.text, literal: move {value}.literal }} }}"
        ));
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

// Classify a concrete iterator type for the BaIteratorFold witness and
// record the impl to emit, or None when no sound implementation exists. The
// exactness rule mirrors std: a type overriding fold is dispatched to its
// translated fold body (never a next loop, which would silently skip the
// override); a type using the std default gets the next loop, because the
// default fold in std is exactly that loop. Standard adapters and the
// vector cursor representations are refused here: their forwarding shapes
// are a separate encoding, and a wrong impl is worse than an explicit one.
fn register_fold_witness_impl<'tcx>(
    tcx: TyCtxt<'tcx>,
    program: &Program<'tcx>,
    iterator: Ty<'tcx>,
    item: Ty<'tcx>,
    reverse: bool,
) {
    let Some(iterator_trait) = tcx.lang_items().iterator_trait() else { return };
    let key = (
        program.types.blood(iterator).unwrap_or_default(),
        program.types.blood(item).unwrap_or_default(),
        String::new(),
    );
    if key.0.is_empty() || key.1.is_empty() {
        return;
    }
    let mut demands = program.fold_witness_impls.borrow_mut();
    if demands.contains_key(&key) {
        return;
    }
    let rendered = (|| {
        if reverse
            || iterator.has_non_region_param()
            || matches!(iterator.kind(), ty::Ref(..) | ty::Alias(..) | ty::Dynamic(..) | ty::Param(_))
            || program.types.vec_into_iter(iterator)
            || crate::types::std_iter_adaptor(tcx, iterator).is_some()
        {
            return None;
        }
        let erased = tcx.erase_and_anonymize_regions(iterator);
        let imp = program
            .types
            .trait_implementations
            .get(&iterator_trait)
            .into_iter()
            .flatten()
            .copied()
            .find(|&imp| {
                let self_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
                tcx.erase_and_anonymize_regions(self_ty) == erased
            })?;
        let implemented = tcx.impl_item_implementor_ids(imp);
        let mut items = tcx.associated_items(iterator_trait).in_definition_order();
        let fold_method = items.find(|item| item.name().as_str() == "fold")?;
        let mut items = tcx.associated_items(iterator_trait).in_definition_order();
        let next_method = items.find(|item| item.name().as_str() == "next")?;
        let implementor = &key.0;
        let item_ty = &key.1;
        if let Some(fold_impl) = implemented.get(&fold_method.def_id) {
            // The type overrides fold: dispatch to the translated body, with
            // the witness closure adapted into the method's own callback
            // shape. The body must be a pure two-argument plus self method
            // for the move semantics to be exact.
            let step = program.functions.get(&Key::original(*fold_impl))?;
            if step.todo.is_some() {
                return None;
            }
            let name = &step.name;
            // A body that only reads its receiver takes it by view.
            let (receiver, seed) = (step.argument_mode(0), step.argument_mode(1));
            let (callback, _) = function_type_parts(&step.params.get(2)?.1)?;
            let [_, (item_mode, _)] = callback.as_slice() else { return None };
            // A viewed item is copied into the replayed sequence.
            let kept = if *item_mode == "move " || item.is_primitive() {
                "item"
            } else if structural_comparison(tcx, item, "eq", "a", "b", 0, "bool").is_some() {
                "(item).clone()"
            } else {
                return None;
            };
            let body = format!(
                "impl BaIteratorFold<{item_ty}> for {implementor} {{
    fn begin(move iter: Self) -> BaFoldCursor<Self, {item_ty}> {{
        let items: Vec<{item_ty}> = {name}<Vec<{item_ty}>>({receiver}iter, {seed}[], {{ (move out: Vec<{item_ty}>, {item_mode}item: {item_ty}) -> Vec<{item_ty}> => {{
            out.push({kept})
            out
        }} }})
        items.reverse()
        BaFoldCursor<Self, {item_ty}> {{ source: [], items: items }}
    }}
    fn step(mut cursor: BaFoldCursor<Self, {item_ty}>) -> Option<{item_ty}> {{ cursor.items.try_pop() }}
}}"
            );
            return Some(body);
        }
        // Default fold: the std default is exactly a next loop, so the
        // witness row reproduces it through the translated next.
        let next_impl = implemented.get(&next_method.def_id)?;
        let step = program.functions.get(&Key::original(*next_impl))?;
        if step.todo.is_some()
            || !step.effects.needs.is_empty()
            || !step.effects.fails.is_empty()
            || step.params.len() != 1
            || !step.effects.mutable.contains(&0)
        {
            return None;
        }
        let name = &step.name;
        Some(format!(
            "impl BaIteratorFold<{item_ty}> for {implementor} {{
    fn begin(move iter: Self) -> BaFoldCursor<Self, {item_ty}> {{ BaFoldCursor<Self, {item_ty}> {{ source: [move iter], items: [] }} }}
    fn step(mut cursor: BaFoldCursor<Self, {item_ty}>) -> Option<{item_ty}> {{ {name}(mut cursor.source[0]) }}
}}"
        ))
    })();
    demands.insert(key, rendered);
}

// Vec::extend from a one-item source appends exactly that item.
fn register_vec_extend_impl<'tcx>(
    tcx: TyCtxt<'tcx>,
    program: &Program<'tcx>,
    operation: &str,
    collection: Ty<'tcx>,
    item: Ty<'tcx>,
) -> bool {
    let ty::Adt(def, args) = collection.kind() else { return false };
    if !tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
        || !program.types.global_allocator(args)
        || args.type_at(0) != item
        || item.has_non_region_param()
    {
        return false;
    }
    let (Ok(vector), Ok(element)) = (program.types.blood(collection), program.types.blood(item)) else {
        return false;
    };
    let body = format!(
        "impl {operation}<{element}> for {vector} {{\n    fn extend(mut collection: Self, move item: {element}) {{ collection.push(move item) }}\n}}"
    );
    program.fold_witness_impls.borrow_mut()
        .insert((operation.to_owned(), vector, element), Some(body));
    true
}

// Compare Option, Result and tuples of integers field by field, in the order
// that their std impls use: None before Some and Ok before Err.
fn structural_comparison<'tcx>(
    tcx: TyCtxt<'tcx>,
    ty: Ty<'tcx>,
    method: &str,
    left: &str,
    right: &str,
    depth: usize,
    result: &str,
) -> Option<String> {
    let nested = |ty, method: &str, left: &str, right: &str| {
        structural_comparison(tcx, ty, method, left, right, depth + 1, result)
    };
    match method {
        "ne" => return Some(format!("!({})", nested(ty, "eq", left, right)?)),
        "gt" => return nested(ty, "lt", right, left),
        "le" => return Some(format!("!({})", nested(ty, "lt", right, left)?)),
        "ge" => return Some(format!("!({})", nested(ty, "lt", left, right)?)),
        "eq" | "lt" | "cmp" => {}
        _ => return None,
    }
    let (before, same, after) = match method {
        "eq" => ("false".to_owned(), "true".to_owned(), "false".to_owned()),
        "lt" => ("true".to_owned(), "false".to_owned(), "false".to_owned()),
        _ => (format!("{result}.Less"), format!("{result}.Equal"), format!("{result}.Greater")),
    };
    if ty.is_integral() && !wide_int(ty) {
        return Some(match method {
            "eq" => format!("({left} == {right})"),
            "lt" => format!("({left} < {right})"),
            _ => ordering_expression(left, right, result),
        });
    }
    let (a, b) = (format!("baLeft{depth}"), format!("baRight{depth}"));
    match ty.kind() {
        ty::Tuple(fields) if !fields.is_empty() => {
            let mut out: Option<String> = None;
            for (index, field) in fields.iter().enumerate().rev() {
                let (l, r) = (format!("{left}.{index}"), format!("{right}.{index}"));
                let here = nested(field, method, &l, &r)?;
                out = Some(match out {
                    None => here,
                    Some(rest) => {
                        let equal = nested(field, "eq", &l, &r)?;
                        format!("(if {equal} {{ {rest} }} else {{ {here} }})")
                    }
                });
            }
            out
        }
        ty::Adt(def, args) if tcx.is_diagnostic_item(rustc_span::sym::Option, def.did()) => {
            let inner = nested(args.type_at(0), method, &a, &b)?;
            Some(format!(
                "(match {left} {{ .Some({a}) => (match {right} {{ .Some({b}) => {inner}, .None => {after} }}), .None => (match {right} {{ .Some(_) => {before}, .None => {same} }}) }})"
            ))
        }
        ty::Adt(def, args) if tcx.is_diagnostic_item(rustc_span::sym::Result, def.did()) => {
            let ok = nested(args.type_at(0), method, &a, &b)?;
            let err = nested(args.type_at(1), method, &a, &b)?;
            Some(format!(
                "(match {left} {{ .Ok({a}) => (match {right} {{ .Ok({b}) => {ok}, .Err(_) => {before} }}), .Err({a}) => (match {right} {{ .Ok(_) => {after}, .Err({b}) => {err} }}) }})"
            ))
        }
        _ => None,
    }
}

fn synthesized_iterator_reduction<'tcx>(
    program: &Program<'tcx>,
    operation: &Operation<'tcx>,
    implementation: (DefId, Ty<'tcx>),
    implementor: &str,
    associated: &[DefId],
    arguments: &[String],
    trait_substitutions: &[(String, String)],
) -> Option<String> {
    let tcx = program.types.tcx;
    let (imp, implementor_ty) = implementation;
    let double_ended = tcx.crate_name(operation.owner.krate).as_str() == "core"
        && tcx.item_name(operation.owner).as_str() == "DoubleEndedIterator";
    let iterator = tcx.is_lang_item(operation.owner, crate::LangItem::Iterator);
    if !iterator && !double_ended {
        return None;
    }
    let method_name = tcx.item_name(operation.method).as_str().to_owned();
    let folding = matches!(method_name.as_str(), "fold" | "rfold");
    let counting = matches!(method_name.as_str(), "count" | "last" | "nth");
    let item_row = matches!(
        operation.name.as_str(),
        "item_clone" | "item_collect_Vec_Self_Item_" | "size_hint"
    );
    if !folding && !matches!(method_name.as_str(), "all" | "any") && !counting && !item_row {
        return None;
    }
    if (method_name.as_str() == "rfold") != double_ended
        || (folding && method_name.as_str() == "fold" && !iterator)
        || (counting && !iterator)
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
    let expected_inputs = if folding {
        3
    } else if matches!(method_name.as_str(), "count" | "last") || item_row {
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
    if item_row {
        let step_loop_call = format!("move {}(mut baInput)", program.functions.get(&Key::original(*step_impl))?.name);
        if operation.name.as_str() == "item_clone" {
            // The clone of a primitive scalar is the value itself; any other
            // item type would need a Clone witness dispatch and is refused
            // here until that validation exists.
            let item_def = associated[item_index];
            let item_rust_ty = implemented_type(tcx, implementor_ty, item_def)?;
            if structural_comparison(tcx, item_rust_ty, "eq", "arg0", "arg1", 0, "bool").is_some()
                && !item_rust_ty.is_primitive()
            {
                return Some(format!("fn {}({}) -> {} {{ (arg0).clone() }}", operation.name, params, result));
            }
            if !matches!(
                item_rust_ty.kind(),
                ty::Int(_) | ty::Uint(_) | ty::Bool | ty::Char | ty::Float(_)
            ) {
                return None;
            }
            return Some(format!(
                "fn {}({}) -> {} {{ arg0 }}",
                operation.name, params, result
            ));
        }
        if operation.name.as_str() == "size_hint" {
            // std's default size_hint is (0, None); correct for any iterator
            // that does not override it (overrides fall through to the
            // translated body).
            return Some(format!(
                "fn {}({}) -> {} {{ (0u64, .None) }}",
                operation.name, params, result
            ));
        }
        // item_collect_Vec: Vec's FromIterator drives the source through its
        // own extend loop on next for non-TrustedLen iterators, which stable
        // user types always are; the fold/try_fold of the source is never
        // involved.
        if result != format!("Vec<{item_ty}>") {
            return None;
        }
        return Some(format!(
            "fn {}({}) -> {} {{\n    let baInput = arg0\n    let baOut: Vec<{}> = []\n    loop {{\n        match {} {{\n            .Some(baItem) => {{ baOut.push(move baItem) }},\n            .None => break\n        }}\n    }}\n    baOut\n}}",
            operation.name, params, result, item_ty, step_loop_call
        ));
    }

    if counting {
        // std pins count and last to go through fold, and nth through
        // advance_by (which for a Sized iterator rides try_fold). A plain
        // next loop is only the default-fold semantics: when the implementor
        // overrides fold, count/last must dispatch to its translated body;
        // when it overrides try_fold the channel is not representable yet.
        let mut fold_scan = tcx.associated_items(operation.owner).in_definition_order();
        let fold_trait_method = fold_scan
            .find(|item| item.name().as_str() == "fold")
            .map(|item| item.def_id)?;
        let mut try_scan = tcx.associated_items(operation.owner).in_definition_order();
        let try_fold_overridden = try_scan
            .find(|item| item.name().as_str() == "try_fold")
            .is_some_and(|try_fold| implemented.contains_key(&try_fold.def_id));
        let fold_impl = implemented.get(&fold_trait_method).copied();
        let mut lines = Vec::new();
        lines.push("let baInput = arg0".to_owned());
        let step_loop_call = format!("move {}(mut baInput)", program.functions.get(&Key::original(*step_impl))?.name);
        if matches!(method_name.as_str(), "count" | "last") {
            if let Some(fold_impl) = fold_impl {
                let fold_function = program.functions.get(&Key::original(fold_impl))?;
                if fold_function.todo.is_some()
                    || !fold_function.effects.needs.is_empty()
                    || !fold_function.effects.fails.is_empty()
                {
                    return None;
                }
                let (callback, _) = function_type_parts(&fold_function.params.get(2)?.1)?;
                let [_, (item_mode, _)] = callback.as_slice() else { return None };
                let receiver = fold_function.argument_mode(0);
                // A viewed item needs a copy before last can keep it. count
                // never looks at the item.
                let item = implemented_type(tcx, implementor_ty, associated[item_index])?;
                let kept = if *item_mode == "move " || item.is_primitive() {
                    "baLastItem"
                } else if structural_comparison(tcx, item, "eq", "arg0", "arg1", 0, "bool").is_some() {
                    "(baLastItem).clone()"
                } else if method_name.as_str() == "count" {
                    "baLastItem"
                } else {
                    return None;
                };
                if method_name.as_str() == "count" {
                    if result != "u64" {
                        return None;
                    }
                    return Some(format!(
                        "fn {}({}) -> {} {{\n    {}<u64>({receiver}arg0, 0u64, {{ (move baCntAcc: u64, {item_mode}baCntItem: {}) -> u64 => baCntAcc + 1u64 }})\n}}",
                        operation.name, params, result, fold_function.name, item_ty
                    ));
                }
                if result != format!("Option<{item_ty}>") {
                    return None;
                }
                return Some(format!(
                    "fn {}({}) -> {} {{\n    {}<Option<{}>>({receiver}arg0, .None, {{ (move baLastAcc: Option<{}>, {item_mode}baLastItem: {}) -> Option<{}> => .Some({kept}) }})\n}}",
                    operation.name, params, result, fold_function.name, item_ty, item_ty, item_ty, item_ty
                ));
            }
            if try_fold_overridden {
                return None;
            }
            if method_name.as_str() == "count" {
                if result != "u64" {
                    return None;
                }
                lines.push("let baAcc: u64 = 0u64".to_owned());
                lines.push(format!(
                    "loop {{\n    match {step_loop_call} {{\n        .Some(baItem) => {{ baAcc += 1u64 }},\n        .None => break\n    }}\n}}"
                ));
            } else {
                if result != format!("Option<{item_ty}>") {
                    return None;
                }
                lines.push(format!("let baAcc: Option<{item_ty}> = .None"));
                lines.push(format!(
                    "loop {{\n    match {step_loop_call} {{\n        .Some(baItem) => {{ baAcc = .Some(baItem) }},\n        .None => break\n    }}\n}}"
                ));
            }
            lines.push("baAcc".into());
            return Some(format!(
                "fn {}({}) -> {} {{\n    {}\n}}",
                operation.name,
                params,
                result,
                lines.join("\n    ")
            ));
        }
        // nth: std advance_by rides try_fold for Sized iterators, so a plain
        // skip loop is only exact when try_fold is not overridden.
        if try_fold_overridden {
            return None;
        }
        if result != format!("Option<{item_ty}>") {
            return None;
        }
        if concrete_inputs.len() != 2 || concrete_inputs[1].2 != "u64" {
            return None;
        }
        let step_name = &program.functions.get(&Key::original(*step_impl))?.name;
        return Some(format!(
            "fn {}({params}) -> {result} {{\n    let baIndex: u64 = 0\n    while baIndex < arg1 {{\n        match move {step_name}(mut arg0) {{ .Some(_) => (), .None => {{ return .None }} }}\n        baIndex += 1\n    }}\n    {step_name}(mut arg0)\n}}",
            operation.name,
        ));
    }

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
    let covered_sources: HashSet<String> =
        conversions.iter().map(|c| c.source_name.clone()).collect();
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
    // Numeric standard conversions demanded through the witness. For each
    // demanded target the solver decides which primitive sources core really
    // converts from: a widening pair is exactly the primitive cast, an
    // identity pair the reflexive conversion. Blood coherence admits a
    // single target per source type, so a source demanded toward two
    // different targets, or already covered by a local conversion above, is
    // skipped rather than guessed.
    let demanded: Vec<(String, String)> = program.into_numeric_demands.borrow().clone();
    // A bound toward another numeric target leaves the choice to the caller,
    // whose own witness this one would exclude.
    let mut bound_targets = HashSet::new();
    if !demanded.is_empty() {
        for key in program.functions.keys() {
            for clause in tcx.param_env(key.id).caller_bounds() {
                if let Some(bound) = clause.as_trait_clause()
                    && bound.def_id() == into
                    && let target = bound.skip_binder().trait_ref.args.type_at(1)
                    && target.is_primitive()
                {
                    bound_targets.insert(target.to_string());
                }
            }
        }
    }
    let mut by_source: HashMap<String, Vec<String>> = HashMap::new();
    for (source_name, target_name) in demanded {
        by_source.entry(source_name).or_default().push(target_name);
    }
    for (source_name, mut targets) in by_source {
        targets.sort();
        targets.dedup();
        if targets.len() != 1 || covered_sources.contains(&source_name) {
            continue;
        }
        let target_name = &targets[0];
        if bound_targets.iter().any(|bound| bound != target_name) {
            continue;
        }
        let identity = source_name == *target_name;
        let mut methods = Vec::new();
        let mut supported = operations.len() == 1;
        for operation in operations.values() {
            if operation.constant
                || operation.projection.is_some()
                || operation.arg_count != 1
                || operation.fallible
                || operation.error_value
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
            let mode = inputs[0].0;
            // Rust's boolean conversions are defined as zero/one; Blood has
            // no numeric cast from bool, so the bit pattern is written out.
            let body = if identity {
                "arg0".to_string()
            } else if source_name == "bool" {
                format!("if arg0 {{ 1{target_name} }} else {{ 0{target_name} }}")
            } else {
                format!("(arg0).to_{target_name}()")
            };
            methods.push(format!(
                "fn {}({mode}arg0: {source_name}) -> {target_name} {{ {body} }}",
                operation.name
            ));
        }
        if !supported {
            continue;
        }
        definitions.push(format!(
            "impl {trait_name}<{target_name}> for {source_name} {{\n    {}\n}}",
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
) -> (Vec<String>, bool) {
    if !operations.values().any(|operation| {
        tcx.trait_of_assoc(operation.method) == Some(into_iterator)
            && tcx.item_name(operation.method).as_str() == "into_iter"
    }) || !operations.values().any(|operation| operation.name == "into_iter_next")
    {
        return (Vec::new(), false);
    }
    let Some(iterator_trait) = tcx.lang_items().iterator_trait() else {
        return (Vec::new(), false);
    };
    let Some(next) = tcx
        .associated_items(iterator_trait)
        .in_definition_order()
        .find(|item| item.name().as_str() == "next")
        .map(|item| item.def_id)
    else {
        return (Vec::new(), false);
    };
    let Some(item_assoc) = tcx
        .associated_items(iterator_trait)
        .in_definition_order()
        .find(|item| item.name().as_str() == "Item")
        .map(|item| item.def_id)
    else {
        return (Vec::new(), false);
    };
    let requires_fold = operations.values().any(|op| {
        tcx.trait_of_assoc(op.method) == Some(iterator_trait)
            && tcx.item_name(op.method).as_str() == "fold"
    });
    if operations.len() != 2 && !requires_fold {
        return (Vec::new(), false);
    }
    let mut borrows_input = false;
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
        rows.push((implementor, item, function.name.clone(), imp, implementor_ty));
    }
    let mut counts = HashMap::<String, usize>::new();
    for (implementor, _, _, _, _) in &rows {
        *counts.entry(implementor.clone()).or_default() += 1;
    }
    rows.retain(|(implementor, _, _, _, _)| counts[implementor] == 1);
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut definitions = Vec::new();
    for (implementor, item, next_name, imp, implementor_ty) in rows {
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
                    program,
                    &reduction,
                    (imp, implementor_ty),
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
            // The blanket identity moves the iterator itself. Any reference
            // stored in it remains tied to the incoming cursor.
            borrows_input |= implementor_ty.walk().any(|a| a.as_region().is_some());
            definitions.push(format!(
                "impl {trait_name}<{item}, {implementor}> for {implementor} {{\n    {}\n}}",
                methods.join("\n    ")
            ));
        }
    }
    (definitions, borrows_input)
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
    // The trait cannot require a storable Item, so every implementation
    // supplies the loop that moves items into the predicate.
    if item_mode == "move " {
        return None;
    }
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

fn io_write_all_trait_default(
    tcx: TyCtxt<'_>,
    operation: &Operation<'_>,
    operations: &BTreeMap<String, Operation<'_>>,
) -> Option<String> {
    if !std_io_trait(tcx, operation.owner)
        || tcx.def_path_str(operation.owner).as_str() != "std::io::Write"
        || operation.name != "write_all"
        || operation.result != "std.Result<(), BaIoError>"
        || !operations.contains_key("write")
    {
        return None;
    }
    // Pinned core::io::Write::write_all retries Interrupted, treats a zero
    // progress write as WRITE_ALL_EOF, and never calls write for empty input.
    Some(format!(
        "{} {{
            let offset: u64 = 0u64
            let result: std.Result<(), BaIoError> = .Ok(())
            while offset < arg1.len() {{
                match arg0.write(arg1[offset..]) {{
                    .Ok(n) => {{
                        if n == 0u64 {{
                            result = .Err(BaIoError {{ kind: .WriteZero, message: \"failed to write whole buffer\" }})
                            break
                        }}
                        assert n <= arg1.len() - offset
                        offset = offset + n
                    }}
                    .Err(e) => {{
                        if e.kind == .Interrupted {{
                        }} else {{
                            result = .Err(e)
                            break
                        }}
                    }}
                }}
            }}
            result
        }}",
        operation.declaration
    ))
}

fn io_write_fmt_trait_default(
    tcx: TyCtxt<'_>,
    operation: &Operation<'_>,
    operations: &BTreeMap<String, Operation<'_>>,
) -> Option<String> {
    if !std_io_trait(tcx, operation.owner)
        || tcx.def_path_str(operation.owner).as_str() != "std::io::Write"
        || operation.name != "write_fmt"
        || !operation.declaration.contains("move arg1: BaIoFmtArguments")
        || !operations.contains_key("write_all")
    {
        return None;
    }
    // Pinned core/std lowers the default write_fmt through fmt::write. For
    // the supported fragment representation every write_str is forwarded as
    // exactly one write_all. The stored error is returned after fmt::write's
    // logical failure; since Blood stops the loop immediately, no additional
    // fragment is written after the first error, matching observable writes.
    Some(format!(
        "{} {{
            match move arg1.literal {{
                .Some(s) => arg0.write_all({{ let bytes: [u8] = s; bytes }})
                .None => {{
                    let result: std.Result<(), BaIoError> = .Ok(())
                    for piece in move arg1.pieces {{
                        match arg0.write_all({{ let bytes: [u8] = piece; bytes }}) {{
                            .Ok(()) => {{}}
                            .Err(e) => {{ result = .Err(e); break }}
                        }}
                    }}
                    result
                }}
            }}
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

fn scalar_text_witnesses(definitions: &mut Vec<String>, name: &str, method: &str) {
    definitions.push(format!(
        "pub trait {name} {{ fn {method}(value: Self) -> str from {{}} }}"
    ));
    definitions.push(format!(
        "impl {name} for bool {{ fn {method}(value: Self) -> str {{ if value {{ \"true\" }} else {{ \"false\" }} }} }}"
    ));
    for scalar in ["u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64"] {
        let target = if scalar.starts_with('i') { "i64" } else { "u64" };
        let value = if scalar == target { "value".into() } else { format!("value.to_{target}()") };
        definitions.push(format!(
            "impl {name} for {scalar} {{ fn {method}(value: Self) -> str {{
    let text = \"\".clone()
    std.text.push_{target}(mut text, {value})
    text
}} }}"
        ));
    }
}

fn scalar_piece_witnesses(definitions: &mut Vec<String>) {
    definitions.push(
        "pub trait BaDisplayPieces { fn render(value: Self) -> (str, Vec<str>) from {} }".into(),
    );
    definitions.push(
        r#"impl BaDisplayPieces for bool { fn render(value: Self) -> (str, Vec<str>) {
    let text = if value { ("true").clone() } else { ("false").clone() }
    let pieces: Vec<str> = []
    pieces.push((text).clone())
    (text, pieces)
} }"#
        .into(),
    );
    for scalar in ["u8", "u16", "u32", "u64"] {
        let value: String = if scalar == "u64" { "value".into() } else { "value.to_u64()".into() };
        definitions.push(format!(
            r#"impl BaDisplayPieces for {scalar} {{ fn render(value: Self) -> (str, Vec<str>) {{
    let text = "".clone()
    std.text.push_u64(mut text, {value})
    let pieces: Vec<str> = []
    pieces.push((text).clone())
    (text, pieces)
}} }}"#
        ));
    }
    for scalar in ["i8", "i16", "i32", "i64"] {
        let value: String = if scalar == "i64" { "value".into() } else { "value.to_i64()".into() };
        definitions.push(format!(
            r#"impl BaDisplayPieces for {scalar} {{ fn render(value: Self) -> (str, Vec<str>) {{
    let digits = "".clone()
    let text = "".clone()
    let pieces: Vec<str> = []
    if {value} < 0i64 {{
        pieces.push(("-").clone())
        std.text.push_u64(mut digits, ({value}).unsigned_abs())
        text.push("-")
    }} else {{
        std.text.push_i64(mut digits, {value})
    }}
    text.push(digits)
    pieces.push((digits).clone())
    (text, pieces)
}} }}"#
        ));
    }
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
    let erased = tcx.erase_and_anonymize_regions(ty);
    let candidates: Vec<_> = tcx
        .all_impls(tr)
        .filter(|&imp| {
            let actual = tcx.type_of(imp).instantiate_identity().skip_normalization();
            tcx.erase_and_anonymize_regions(actual) == erased
        })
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
        "BaClock" | "BaStdin" | "BaStdout" | "BaStderr" | "BaPathMetadata" | "BaFileRead"
            | "BaDirectoryCreate" | "BaFileWrite" | "BaPathRemove" | "BaPathRename"
            | "BaFileCopy" | "BaFileStatus" | "BaStdinLines" | "BaFileLines"
    )
}

fn bounded_name(base: String) -> String {
    // Blood identifiers are limited to 128 bytes. Keep a readable prefix and
    // a stable FNV-1a fingerprint of the complete Rust-derived name.
    if base.len() <= 120 {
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
    }
}

fn unique_name(base: String, used: &mut HashSet<String>) -> String {
    let base = bounded_name(base);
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
    // Lifetime parameters of the trait cannot select a different impl.
    let generics = tcx.generics_of(item);
    if !generics.own_params.is_empty()
        || implementor.has_non_region_param()
        || (1..generics.count()).any(|index| {
            !matches!(generics.param_at(index, tcx).kind, ty::GenericParamDefKind::Lifetime)
        })
    {
        return None;
    }
    let args = std::iter::once(ty::GenericArg::from(implementor))
        .chain((1..generics.count()).map(|_| tcx.lifetimes.re_erased.into()));
    let projection = Ty::new_projection(tcx, ty::IsRigid::No, item, args);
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

// A fold forwarded through a generic adaptor can instantiate its cursor
// with Fuse<I>. Keep the inner witness's source and buffered items intact.
// Store the sources in reverse order so a second pop loop restores them.
fn fuse_fold_implementation(fuse: &str) -> String {
    r#"impl<A: std.Storable, I: BaIteratorFold<A> + std.Storable> BaIteratorFold<A> for FUSE<I> {
    fn begin(move iter: Self) -> BaFoldCursor<Self, A> {
        let inner = match move iter.iter {
            .Some(value) => BaIteratorFold.begin<I>(move value),
            .None => return BaFoldCursor<Self, A> { source: [FUSE<I> { iter: .None }], items: [] },
        }
        let source: Vec<Self> = []
        while true {
            match inner.source.try_pop() {
                .Some(value) => source.push(FUSE<I> { iter: .Some(value) }),
                .None => break,
            }
        }
        BaFoldCursor<Self, A> { source: source, items: inner.items }
    }
    fn step(mut cursor: BaFoldCursor<Self, A>) -> Option<A> {
        let source: Vec<I> = []
        while true {
            match cursor.source.try_pop() {
                .Some(wrapper) => match move wrapper.iter {
                    .Some(value) => source.push(move value),
                    .None => return .None,
                },
                .None => break,
            }
        }
        let inner = BaFoldCursor<I, A> { source: source, items: cursor.items }
        let item = BaIteratorFold.step<I>(mut inner)
        cursor.items = inner.items
        while true {
            match inner.source.try_pop() {
                .Some(value) => cursor.source.push(FUSE<I> { iter: .Some(value) }),
                .None => break,
            }
        }
        item
    }
}"#.replace("FUSE", fuse)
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
        format!("I_Item: {clone} + std.Storable")
    } else {
        "I_Item: std.Storable".to_owned()
    };
    Some(format!(
        "impl<{item_param}, I: {name}<I_Item>> {name}<I_Item> for {fuse}<I> {{
    {}
}}",
        methods.join("\n    ")
    ))
}

// `Enumerate<I>` pairs every inner item with the running index. The row
// reproduces the standard implementation exactly, verified against the
// compiler runtime: `next` steps the counter only when an item is yielded,
// a failed `nth` leaves the counter untouched while a successful one lands
// past the yielded position, and the item operations are the lexicographic
// tuple ordering Rust derives, position first. Any demanded operation
// without an exact synthesis suppresses the row rather than guessing.
fn enumerate_iterator_implementation<'tcx>(
    tcx: TyCtxt<'tcx>,
    name: &str,
    enumerate: &str,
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
                let initial = if all { "true" } else { "false" };
                let condition = if all {
                    format!(
                        "if !arg1({item_mode}baEnumRedItem) {{ baEnumRedOut = false; break }}"
                    )
                } else {
                    format!(
                        "if arg1({item_mode}baEnumRedItem) {{ baEnumRedOut = true; break }}"
                    )
                };
                let body = format!(
                    "let baEnumRedOut = {initial}
        loop {{
            match {name}.next(mut arg0) {{
                .Some(baEnumRedItem) => {{
                    {condition}
                }},
                .None => break,
            }}
        }}
        baEnumRedOut"
                );
                let declaration = replace_type_tokens(
                    &operation.declaration,
                    &[("Self_Item".into(), "(u64, I_Item)".into())],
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
                "next" => format!(
                    "fn next(mut arg0: Self) -> Option<(u64, I_Item)> {{
    let baEnumCur = move arg0.iter
    let baEnumOut = {name}.next(mut baEnumCur)
    arg0.iter = baEnumCur
    match baEnumOut {{
        .Some(baEnumItem) => {{
            let baEnumIndex = arg0.count
            arg0.count += 1u64
            .Some((baEnumIndex, baEnumItem))
        }}
        .None => .None,
    }}
}}"
                ),
                "count" => format!(
                    "fn count(move arg0: Self) -> u64 {{
    {name}.count(move arg0.iter)
}}"
                ),
                "size_hint" => format!(
                    "fn size_hint(arg0: Self) -> (u64, Option<u64>) {{
    {name}.size_hint(arg0.iter)
}}"
                ),
                "nth" => format!(
                    "fn nth(mut arg0: Self, move arg1: u64) -> Option<(u64, I_Item)> {{
    let baEnumCur = move arg0.iter
    let baEnumN = arg1
    let baEnumOut = {name}.nth(mut baEnumCur, move baEnumN)
    arg0.iter = baEnumCur
    match baEnumOut {{
        .Some(baEnumItem) => {{
            let baEnumI = arg0.count + baEnumN
            arg0.count = baEnumI + 1u64
            .Some((baEnumI, baEnumItem))
        }}
        .None => .None,
    }}
}}"
                ),
                "last" => format!(
                    "fn last(move arg0: Self) -> Option<(u64, I_Item)> {{
    let acc: Option<(u64, I_Item)> = .None
    while true {{
        match {name}.next(mut arg0) {{
            .Some(v) => acc = .Some(v),
            .None => break,
        }}
    }}
    acc
}}"
                ),
                "item_collect_Vec_Self_Item_" | "collect_Vec_Self_Item_" => format!(
                    "fn {}(move arg0: Self) -> Vec<(u64, I_Item)> {{
    let out: Vec<(u64, I_Item)> = []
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
                // Item operations speak of the whole enumerate item, the pair
                // of position and payload. Cloning the pair clones the payload
                // because the position is a plain counter; comparisons are the
                // lexicographic tuple ordering Rust derives, position first.
                "item_clone" => format!(
                    "fn item_clone(arg0: (u64, I_Item)) -> (u64, I_Item) {{
    (arg0.0, {name}.item_clone<I>(arg0.1))
}}"
                ),
                "item_eq" => format!(
                    "fn item_eq(arg0: (u64, I_Item), arg1: (u64, I_Item)) -> bool {{
    if arg0.0 == arg1.0 {{
        {name}.item_eq<I>(arg0.1, arg1.1)
    }} else {{
        false
    }}
}}"
                ),
                "item_ne" => format!(
                    "fn item_ne(arg0: (u64, I_Item), arg1: (u64, I_Item)) -> bool {{
    if arg0.0 == arg1.0 {{
        {name}.item_ne<I>(arg0.1, arg1.1)
    }} else {{
        true
    }}
}}"
                ),
                "item_cmp" => format!(
                    "fn item_cmp(arg0: (u64, I_Item), arg1: (u64, I_Item)) -> Ext_std__cmp__Ordering {{
    if arg0.0 < arg1.0 {{
        Ext_std__cmp__Ordering.Less
    }} else if arg0.0 > arg1.0 {{
        Ext_std__cmp__Ordering.Greater
    }} else {{
        {name}.item_cmp<I>(arg0.1, arg1.1)
    }}
}}"
                ),
                "item_lt" => format!(
                    "fn item_lt(arg0: (u64, I_Item), arg1: (u64, I_Item)) -> bool {{
    if arg0.0 < arg1.0 {{
        true
    }} else if arg0.0 > arg1.0 {{
        false
    }} else {{
        {name}.item_lt<I>(arg0.1, arg1.1)
    }}
}}"
                ),
                _ => return None,
            }
        };
        methods.push(method);
    }
    Some(format!(
        "impl<I_Item: std.Storable, I: {name}<I_Item>> {name}<(u64, I_Item)> for {enumerate}<I> {{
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
        "impl<I: {name} + std.Storable> {name} for {fuse}<I> {{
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
        "impl<T: {trait_name} + std.Storable> {trait_name} for Vec<T> {{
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

fn libm_service(msvc: bool, apple_sincos: bool) -> String {
    let mut service = String::new();
    if apple_sincos {
        service.push_str("@repr(C) pub struct BaAppleSinCos32 { sin: f32, cos: f32 }\n@repr(C) pub struct BaAppleSinCos64 { sin: f64, cos: f64 }\n");
    }
    service.push_str("extern service BaFfi {\n");
    for (ty, suffix) in [("f64", ""), ("f32", "f")] {
        for name in LIBM_UNARY.iter().chain(LIBM_BINARY) {
            let args = match *name {
                "atan2" => format!("y: {ty}, x: {ty}"),
                name if LIBM_BINARY.contains(&name) => format!("x: {ty}, y: {ty}"),
                _ => format!("x: {ty}"),
            };
            let symbol = format!("{name}{suffix}");
            // Rust's MSVC std uses the underscored UCRT hypot symbols.
            let link_name = if msvc && *name == "hypot" { format!("_{symbol}") } else { symbol.clone() };
            service.push_str(&format!("    fn {symbol}({args}) -> {ty} = \"{link_name}\"\n"));
        }
    }
    if apple_sincos {
        service.push_str("    fn apple_sincosf(x: f32) -> BaAppleSinCos32 = \"__sincosf_stret\"\n    fn apple_sincos(x: f64) -> BaAppleSinCos64 = \"__sincos_stret\"\n");
    }
    service.push('}');
    service
}

pub fn translate(tcx: TyCtxt<'_>, workspace: Option<&crate::workspace::Workspace>) -> Value {
    let mut types = Types {
        mutable_chunk_sources: HashMap::new(),
        parameterized_traits: Default::default(),
        visit_set: None,
        map_trees: HashMap::new(),
        vector_trees: HashMap::new(),
        binary_trees: HashMap::new(),
        tcx,
        owned_chains: HashMap::new(),
        chain_iters: HashMap::new(),
        views: HashMap::new(),
        enum_views: HashMap::new(),
        initial_records: HashMap::new(),
        imported_crates: HashSet::new(),
        imported_functions: HashSet::new(),
        imported_cow: None,
        imported_boxes: HashMap::new(),
        imported_variants: HashMap::new(),
        names: HashMap::new(),
        helpers: Default::default(),
        boxed_callbacks: Default::default(),
        key_tables: Default::default(),
        narrowed_slices: Default::default(),
        map_entries: Default::default(),
        variant_slots: Default::default(),
        owned_table_records: Default::default(),
        witness_declarations: Default::default(),
        opaque_error_payloads: Default::default(),
        cow_param_used: false.into(),
        io_error_used: false.into(),
        any_error_used: false.into(),
        cow_str_used: false.into(),
        fmt_radix_used: false.into(),
        fmt_arguments_used: false.into(),
        io_fmt_arguments_used: false.into(),
        panic_location_used: false.into(),
        cow_bytes_used: false.into(),
        projections: Default::default(),
        projection_types: Default::default(),
        nested_projections: Default::default(),
        projection_substitutions: Default::default(),
        object_names: Default::default(),
        mutable_loan_args: std::cell::Cell::new(false),
        typing_env: std::cell::RefCell::new(None),
        norm_env: std::cell::RefCell::new(None),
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
    types.mutable_chunk_sources = ids.iter().filter_map(|&id| {
        chunk_source(tcx, id, true).map(|source| (id, source))
    }).collect();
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
                let concrete_local_as_ref = tcx.is_diagnostic_item(rustc_span::sym::AsRef, tr.def_id)
                    && matches!(tr.self_ty().kind(), ty::Adt(adt, args) if adt.did().is_local() && args.is_empty())
                    && tr.args.types().count() == 2;
                let concrete_local_io = std_io_trait(tcx, tr.def_id)
                    && matches!(tr.self_ty().kind(), ty::Adt(adt, args) if adt.did().is_local() && args.is_empty());
                if (tr.def_id.is_local()
                    || concrete_local_iterator
                    || concrete_local_io
                    || concrete_local_deref
                    || concrete_local_as_ref)
                    && (concrete_local_as_ref || tr.args.types().count() == 1)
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
            || matches!(base.as_str(), "BaDuration" | "BaDurationError" | "BaDisplayText" | "BaRustSize")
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
    // Reserve names before erasing cursor declarations so later types
    // keep their suffix. Cursors become snapshots or exclusive slices.
    data.retain(|&id| {
        let Some(iter) = types.chain_iter(id) else { return true };
        types.chain_iters.insert(id, iter);
        types.names.remove(&id);
        false
    });
    types.register_narrowed_slices();
    types.register_map_entries();
    for &id in &data {
        types.register_key_tables(id, tcx.types.unit);
        if let Some(tree) = types.map_tree(id) {
            types.map_trees.insert(id, tree);
        }
        if let Some(tree) = types.vector_tree(id, |name| unique_name(name, &mut used)) {
            types.vector_trees.insert(id, tree);
        } else if let Some(tree) = types.binary_tree(id, |name| unique_name(name, &mut used)) {
            types.binary_trees.insert(id, tree);
        }
    }
    types.register_variant_slots();
    let mut diagnostics = Vec::new();
    let mut definitions = Vec::new();
    definitions.extend(types.register_boxed_callbacks(&data, &body_owners, |name| unique_name(name, &mut used)));
    // A set's visit order is supplied by Rust at the input boundary.
    // Keep this representation distinct from both Vec<K> and Set<K>.
    if data.iter().any(|&id| {
        tcx.def_kind(id) == DefKind::Struct && tcx.adt_def(id).all_fields().any(|field| {
            let ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
            types.visit_key(ty).is_some()
        })
    }) || ids.iter().any(|&id| {
        tcx.fn_sig(id).instantiate_identity().skip_normalization().skip_binder().inputs()
            .iter().any(|input| types.visit_key(input.peel_refs()).is_some())
    }) {
        let name = unique_name("BaSetVisit".into(), &mut used);
        definitions.push(format!("pub struct {name}<K> {{ order: Vec<K> }}"));
        types.visit_set = Some(name);
    }
    let mut pruned_structs = Vec::new();
    // Remove unavailable field types transitively before lowering any signatures.
    loop {
        let size = data.len();
        data.retain(|&id| match types.declaration(id) {
            Ok(_) => true,
            Err(reason) => {
                diagnostics.push((id, reason));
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
            } else if let Some(tree) = types.binary_trees.get(&id) {
                definitions.push(tree.conversions(&types.names[&id]));
            }
        }
    }
    for (id, name) in &pruned_structs {
        if let Some(record) = types.initial_declaration(*id, name) {
            definitions.push(record);
            types.initial_records.insert(*id, name.clone());
        }
    }
    types.prepare_views(&pruned_structs, &ids, |name| unique_name(name, &mut used));
    definitions.extend(types.owned_table_declarations(pruned_structs));
    let diagnostics: Vec<_> = diagnostics.into_iter()
        .filter(|(id, _)| !types.owned_table_records.contains(id))
        .map(|(id, reason)| format!("{}: {reason}", tcx.def_path_str(id)))
        .collect();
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
        fold_witness_impls: std::cell::RefCell::new(std::collections::BTreeMap::new()),
        into_iterator_demands: Default::default(),
        into_numeric_demands: std::cell::RefCell::new(Vec::new()),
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
    mapped_terminal::prepare(&mut program, &ids);
    cursor_loop::prepare(&mut program, &ids);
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
        Storable,
    }
    type Requirement<'tcx> = (Witness, ty::GenericArgsRef<'tcx>);
    let mut seed_map: HashMap<Key, Vec<Requirement<'_>>> = HashMap::new();
    let mut hidden_format_traits = HashSet::new();
    let mut open_witnesses = HashMap::<Key, Vec<_>>::new();
    let mut open_trait_impls = Vec::new();
    let mut owned_slice_users = HashSet::new();
    let mut edge_list: Vec<(Key, Key, ty::GenericArgsRef<'_>)> = Vec::new();
    let mut composite_edge_list: Vec<(Key, Key, ty::GenericArgsRef<'_>)> = Vec::new();
    let mut fused_items = Vec::new();
    let mut fused_fold = None;
    let mut enumerate_blanket_traits = Vec::new();
    let mut fuse_blanket_users = Vec::new();
    let mut external_polls = BTreeMap::new();
    while cursor < ids.len() {
        let id = ids[cursor];
        if program.functions[&id].todo.is_some() {
            cursor += 1;
            continue;
        }
        let mut lowered = program.body(id);
        if lowered.0.is_err()
            && program.functions[&id].copy_relaxed
            && program.functions[&id].cursor_loop.is_none()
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
            let mut stem = program.types.names[&key.id].clone();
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
        fuse_blanket_users.extend(lower.fuse_blanket_rows.borrow().iter().map(|&tr| (id, tr)));
        for tr in lower.enumerate_blanket_rows.borrow().iter() {
            if !enumerate_blanket_traits.contains(tr) {
                enumerate_blanket_traits.push(*tr);
            }
        }
        let propagated_refs: Vec<ty::TraitRef<'_>> = lower.propagated_refs.borrow().clone();
        let propagation_edges = lower.propagation_edges.borrow().clone();
        let open = lower.open_witnesses.borrow().clone();
        open_trait_impls.extend(
            lower.open_trait_impls.borrow().iter().map(|&(tr, ty)| (id, tr, ty)),
        );
        if open.is_empty() {
            open_witnesses.remove(&id);
        } else {
            open_witnesses.insert(id, open);
        }
        let propagation_key_edges: Vec<(Key, ty::GenericArgsRef<'_>)> =
            lower.propagation_key_edges.borrow().clone();
        let seeds = seed_map.entry(id).or_default();
        if body.is_ok() {
            for (wrapper, item, inner) in lower.external_polls.into_inner() {
                let name = rustc_span::Symbol::intern(&format!("BaPoll_{wrapper}"));
                seeds.push((Witness::Method(name), tcx.mk_args(&[inner.into()])));
                external_polls.entry((wrapper, item)).or_insert_with(Vec::new).push(id);
            }
            hidden_format_traits.extend(lower.hidden_format_traits);
        }
        seeds.extend(propagated_refs.into_iter().map(|r| (Witness::Trait(r.def_id), r.args)));
        seeds.extend(
            lower.method_witnesses.into_iter().map(|(name, args)| {
                if name.as_str() == "std.Storable" {
                    (Witness::Storable, args)
                } else {
                    (Witness::Method(name), args)
                }
            }),
        );
        for (target, args) in propagation_edges {
            edge_list.push((id, target, args));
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
        let methods = lower.state_methods;
        let loan_operations = lower.loan_operations;
        let component_calls = lower.component_calls;
        let chunk_loop_calls = lower.chunk_loop_calls;
        let owned_slice_bounds = lower.owned_slice_bounds;
        let f = program.functions.get_mut(&id).unwrap();
        f.state_methods = methods;
        f.loan_operations = loan_operations;
        f.component_calls = component_calls;
        f.chunk_loop_calls = chunk_loop_calls;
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
    let mut debug_vectors = BTreeSet::new();
    let mut concrete_witnesses: HashMap<Key, Vec<(DefId, Ty)>> = HashMap::new();
    // Blood 0.0.23 distinguishes implementations by their rendered Self
    // type, even when Rust can select them by different const arguments.
    let mut const_sites = HashMap::<(DefId, String), HashMap<_, HashSet<_>>>::new();
    // A caller that relies on the impl of an open local type also needs what
    // the methods of that impl need for its parameters.
    let mut open_edges = Vec::new();
    for (&caller, sites) in &open_witnesses {
        for &(target, args) in sites {
            for &(tr, index) in &program.functions[&target].traits {
                let Some(ty) = args.get(index as usize).and_then(|arg| arg.as_type()) else {
                    continue;
                };
                if ty.has_non_region_param() {
                    open_edges.extend(
                        program.open_methods(tr, ty).into_iter().map(|(key, site)| (caller, key, site)),
                    );
                }
            }
        }
    }
    edge_list.extend(open_edges);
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
                // how the method is dispatched at this substitution. This
                // also applies to Clone, e.g. a specialized vec![x; n] can
                // copy inert data or invoke a local Clone body directly.
                let generic_clone = callee.is_original()
                    && matches!(kind, Witness::Trait(tr) if tcx.is_lang_item(tr, crate::LangItem::Clone));
                if (matches!(kind, Witness::Method(_)) || generic_clone)
                    && !args.has_non_region_param()
                    && program.functions[caller].calls.iter().any(|call| {
                        call.target.id == callee.id
                            && call.target.args == Some(tcx.erase_and_anonymize_regions(*args))
                    })
                {
                    continue;
                }
                let raw_instantiated = ty::EarlyBinder::bind(tcx, requirement)
                    .instantiate(tcx, args)
                    .skip_normalization();
                // Resolve method projections in the caller, including
                // <&mut I as Iterator>::Item. A separate check still requires
                // a concrete iterator witness for the borrowed receiver.
                let caller_env = ty::TypingEnv::post_analysis(tcx, caller.id);
                let f = &program.functions[caller];
                let instantiated = if raw_instantiated.types().any(|ty| f.fixed_input_projection(tcx, ty).is_some()) {
                    raw_instantiated
                } else if matches!(kind, Witness::Method(_)) && raw_instantiated.has_aliases() {
                    tcx.try_normalize_erasing_regions(
                        caller_env,
                        ty::Unnormalized::new_wip(raw_instantiated),
                    ).unwrap_or(raw_instantiated)
                } else if raw_instantiated.has_aliases() {
                    // A caller can constrain a projection such as Pixel::Subpixel.
                    // Preserve regions that might affect trait selection.
                    tcx.mk_args_from_iter(raw_instantiated.iter().map(|arg| {
                        let Some(arg_ty) = arg.as_type() else {
                            return arg;
                        };
                        if arg_ty.walk().any(|part| part.as_region().is_some()) {
                            return arg_ty.into();
                        }
                        tcx.try_normalize_erasing_regions(
                            caller_env,
                            ty::Unnormalized::new_wip(arg_ty),
                        )
                        .unwrap_or(arg_ty)
                        .into()
                    }))
                } else {
                    raw_instantiated
                };
                // Fuse::fold delegates to the inner iterator when present.
                // Propagate its witness, including overrides, through callers.
                let instantiated = if matches!(kind, Witness::Method(name) if name.as_str() == "BaIteratorFold")
                    && let ty::Adt(def, args) = instantiated.type_at(0).kind()
                    && crate::types::is_std_iter_fuse(tcx, instantiated.type_at(0))
                    && matches!(args.type_at(0).kind(), ty::Param(_))
                {
                    fused_fold = Some(program.types.external_name(def.did()));
                    tcx.mk_args(&[args.type_at(0).into(), instantiated[1]])
                } else {
                    instantiated
                };
                // The implementation of an open local type is checked and
                // emitted with its own bounds after this propagation.
                if let Witness::Trait(tr) = kind
                    && instantiated.type_at(0).has_non_region_param()
                    && covering_impl(tcx, tr, instantiated.type_at(0)).is_some()
                {
                    let sites = open_witnesses.entry(*caller).or_default();
                    if !sites.contains(&(*callee, *args)) {
                        sites.push((*callee, *args));
                    }
                    continue;
                }
                if let Witness::Trait(tr) = kind
                    && !instantiated.type_at(0).has_non_region_param()
                {
                    let input = instantiated.type_at(0);
                    // Each poll needs an emitted implementation, including
                    // when the cursor is an IntoIterator projection.
                    if (tcx.lang_items().iterator_trait() == Some(tr)
                        || (tcx.crate_name(tr.krate).as_str() == "core"
                            && tcx.item_name(tr).as_str() == "DoubleEndedIterator"))
                        && program.functions[caller].calls.iter().any(|call| call.target == *callee)
                    {
                        let cursor = tcx.try_normalize_erasing_regions(
                            ty::TypingEnv::post_analysis(tcx, caller.id),
                            ty::Unnormalized::new_wip(input),
                        ).unwrap_or(input);
                        concrete_witnesses.entry(*caller).or_default().push((tr, cursor));
                    }
                    // A concrete Vec uses the same sequence representation
                    // as direct Debug. Only forward to scalar witnesses
                    // already emitted for every Debug instantiation.
                    if tcx.is_diagnostic_item(rustc_span::sym::Debug, tr) {
                        if let ty::Float(width @ (ty::FloatTy::F32 | ty::FloatTy::F64)) = *input.kind() {
                            debug_floats.insert(width);
                        } else if let Some(element) = program.types.vec_element(input)
                            && (element.is_bool() || (element.is_integral() && !crate::types::wide_int(element)))
                            && let Ok(vector) = program.types.blood(input)
                            && program.functions[caller].calls.iter().any(|call| call.target == *callee)
                        {
                            debug_vectors.insert(vector);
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
                    if tr.is_local()
                        && instantiated.iter().skip(1).any(|arg| arg.as_const().is_some())
                        && program.types.encodes_trait_type_parameters(tr)
                    {
                        if !instantiated.has_non_region_param()
                            && let Ok(implementor) = program.types.blood(input)
                        {
                            const_sites.entry((tr, implementor)).or_default()
                                .entry(instantiated).or_default().insert(*caller);
                        } else {
                            unwritable.insert(*caller);
                        }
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
    let scalar_layouts = [
        tcx.types.bool, tcx.types.u8, tcx.types.u16, tcx.types.u32, tcx.types.u64,
        tcx.types.i8, tcx.types.i16, tcx.types.i32, tcx.types.i64, tcx.types.f32, tcx.types.f64,
    ];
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
                if matches!(kind, Witness::Method(name) if name.as_str() == "BaRustSize")
                    && scalar_layouts.contains(&self_ty)
                {
                    continue;
                }
                if matches!(kind, Witness::Method(name) if name.as_str() == "Copy")
                    && self_ty.is_primitive() && !wide_int(self_ty)
                {
                    continue;
                }
                if matches!(kind, Witness::Method(name) if matches!(name.as_str(), "BaDisplayText" | "BaDisplayPieces" | "Ord"))
                    && (self_ty.is_bool() || (self_ty.is_integral() && !crate::types::wide_int(self_ty)))
                {
                    continue;
                }
                // Concrete primitive pairs need no cross-equality row: the
                // instantiated eq machine re-lowers with concrete types and
                // emits primitive equality, so the synthetic witness never
                // appears in the instance body. User types are not skipped:
                // their instance fails honestly at the item-witness gate.
                if matches!(kind, Witness::Method(name) if name.as_str() == "BaCrossPartialEq")
                    && (self_ty.is_bool() || self_ty.is_char()
                        || (self_ty.is_integral() && !crate::types::wide_int(self_ty)))
                    && args.len() >= 2
                    && {
                        let rhs = args.type_at(1);
                        rhs.is_bool() || rhs.is_char()
                            || (rhs.is_integral() && !crate::types::wide_int(rhs))
                    }
                {
                    continue;
                }
                // Rust String is an owned Blood str. Its standard text
                // witnesses are available even without a specialized body.
                if matches!(kind, Witness::Method(name) if matches!(name.as_str(), "std.Hash" | "std.Eq"))
                    && self_ty.ty_adt_def().is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
                {
                    continue;
                }
                // A concrete iterator type satisfies the fold witness through
                // an emitted implementation: the exact custom fold when the
                // type overrides it, the standard next loop when it does not.
                // The demand is registered here, where the type arguments are
                // fully concrete, so library signatures stay unchanged and no
                // impl is emitted for types no instantiation ever requires.
                if matches!(kind, Witness::Method(name) if matches!(name.as_str(), "BaIteratorFold" | "BaIteratorRFold"))
                    && !args.type_at(1).has_non_region_param()
                    && args.get(2).is_none_or(|arg| !arg.has_non_region_param())
                {
                    register_fold_witness_impl(tcx, &program, self_ty, args.type_at(1), matches!(kind, Witness::Method(name) if name.as_str() == "BaIteratorRFold"));
                    continue;
                }
                if matches!(kind, Witness::Method(name) if matches!(name.as_str(), "BaExtendSome" | "BaExtendOnce"))
                    && let Witness::Method(name) = kind
                    && register_vec_extend_impl(tcx, &program, name.as_str(), self_ty, args.type_at(1))
                {
                    continue;
                }
                // A concrete call must use the selected Rust body. There is
                // no blanket Blood method implementation for arbitrary types.
                // Storable is structural and needs no method implementation.
                if matches!(kind, Witness::Method(_)) {
                    unwritable.insert(*key);
                }
                continue;
            }
            let owner = match self_ty.kind() {
                ty::Alias(..) if let Some((_, name)) = program.functions[key].nested_projections.get(&self_ty) =>
                    Some(name.clone()),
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
                Witness::Storable => ("std.Storable".into(), false),
            };
            // Binary operators on a linked state pass their associated Output
            // in Blood. Preserve the equality proved by the supertrait bound.
            if let Witness::Trait(tr) = kind
                && writable
                && (tcx.is_lang_item(tr, crate::LangItem::Add)
                    || tcx.is_lang_item(tr, crate::LangItem::Sub))
                && let Some((Some(_), state)) = program.functions[key].nested_projections.get(&self_ty)
            {
                if let [item] = associated_types(tcx, tr).as_slice()
                    && args.len() == 2 && args[1].as_type() == Some(self_ty)
                    && let projection = Ty::new_projection_from_args(tcx, ty::IsRigid::No, *item, args)
                    && tcx.try_normalize_erasing_regions(
                        ty::TypingEnv::post_analysis(tcx, key.id),
                        ty::Unnormalized::new_wip(projection),
                    ).ok() == Some(self_ty)
                {
                    bound = format!("{bound}<{state}>");
                } else {
                    writable = false;
                }
            }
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
                ) && let Ok(value) = program.functions[key].nested_projections.get(&ty)
                    .map(|(_, name)| Ok(name.clone()))
                    .unwrap_or_else(|| propagation_type_string(tcx, &program.types, ty))
                    // A composite Item can introduce several parameters. Check
                    // each leaf against this signature. A nested projection
                    // needs its rustc identity, not just a matching spelling.
                    && (!ty.has_non_region_param() || heads.contains(&value)
                        || ty.walk().all(|part| {
                            if let Some(leaf) = part.as_type() {
                                match leaf.kind() {
                                    ty::Param(param) => heads.contains(&type_param_name(param.name, param.index)),
                                    ty::Alias(..) => false,
                                    _ => true,
                                }
                            } else {
                                part.as_region().is_some()
                            }
                        })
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
            // An iterator extension can refer to its inherited Item. A
            // projected receiver can also require a witness with its own
            // associated type. Recover that argument in the caller.
            if let Witness::Trait(tr) = kind
                && writable
                && tcx.generics_of(tr).count() == 1
                && let [item] = associated_types(tcx, tr).as_slice()
                && ((tr.is_local() && tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, *item))
                    || (matches!(self_ty.kind(), ty::Alias(..)) && tcx.parent(*item) == tr))
            {
                let projection = Ty::new_projection(tcx, ty::IsRigid::No, *item, [self_ty]);
                if let Ok(ty) = tcx.try_normalize_erasing_regions(
                    ty::TypingEnv::post_analysis(tcx, key.id),
                    ty::Unnormalized::new_wip(projection),
                ) && let Ok(value) = program.functions[key].nested_projections.get(&ty)
                    .map(|(_, name)| Ok(name.clone()))
                    .unwrap_or_else(|| propagation_type_string(tcx, &program.types, ty))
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
                    // The blanket impl preserves Iterator::Item. A Result
                    // assembled from two declared parameters needs no extra
                    // projection parameter in the forwarding signature.
                    let result_item = iterator_identity && tcx.item_name(item).as_str() == "Item"
                        && result_parts(tcx, ty).is_some_and(|(ok, err)| {
                            [ok, err].iter().all(|t| matches!(t.kind(), ty::Param(p)
                                if heads.contains(&type_param_name(p.name, p.index))))
                        });
                    if ty.has_non_region_param() && !heads.contains(&value) && !result_item {
                        writable = false;
                        break;
                    }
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
                    if let Some(arg_ty) = arg.as_type() {
                        // Use the exact nested projection registered by the
                        // caller. Rendering the outer type alone loses its owner.
                        // A direct call can leave a nested projection in
                        // callee form, e.g. IntoIterator::Item on a caller
                        // that already implements Iterator.
                        let nested = &program.functions[key].nested_projections;
                        let rendered = nested.get(&arg_ty).or_else(|| {
                            if nested.is_empty() || !arg_ty.has_aliases()
                                || arg_ty.has_escaping_bound_vars()
                            {
                                return None;
                            }
                            let normal = tcx.try_normalize_erasing_regions(
                                ty::TypingEnv::post_analysis(tcx, key.id),
                                ty::Unnormalized::new_wip(arg_ty),
                            ).ok()?;
                            nested.get(&normal)
                        })
                            .map(|(_, name)| Ok(name.clone()))
                            .unwrap_or_else(|| propagation_type_string(tcx, &program.types, arg_ty));
                        match rendered {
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
                    } else if let Some(value) = arg.as_const() {
                        let Ok(text) = program.types.const_argument(value) else {
                            writable = false;
                            break;
                        };
                        if matches!(value.kind(), ty::ConstKind::Param(_))
                            && !heads.iter().any(|head| head == &text)
                        {
                            writable = false;
                            break;
                        }
                        arguments.push(text);
                    } else {
                        writable = false;
                        break;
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
                // A detached copy requires both the operation witness and
                // Blood's Copy bound. Record the latter before rechecking
                // callers, even when they precede the callee in source order.
                // Otherwise the late legacy retry discards the witness.
                if let Witness::Trait(tr) = kind
                    && Some(tr) == tcx.lang_items().copy_trait()
                    && let ty::Param(param) = self_ty.kind()
                {
                    let f = program.functions.get_mut(key).unwrap();
                    if f.copies.insert(param.index) {
                        ensure_generic_bound(&mut f.generics, owner.as_ref().unwrap(), "Copy");
                    }
                }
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

    // A unique-blanket trait operation can only dispatch through the blanket
    // default body, which empty witness rows cannot represent: the enumerate
    // marker rows carry no methods. A body demanding such an operation would
    // render a trait whose required methods the rows cannot satisfy, so the
    // dependency is excluded here, before rendering, keeping the refusal at
    // the demanding body instead of invalidating the package contract.
    if !enumerate_blanket_traits.is_empty() {
        let excluded: Vec<Key> = program
            .functions
            .iter()
            .filter(|(_, f)| {
                f.todo.is_none()
                    && f.operations
                        .iter()
                        .any(|op| enumerate_blanket_traits.contains(&op.owner))
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in excluded {
            if let Some(f) = program.functions.get_mut(&key) {
                f.todo = Some(
                    "unique blanket trait operation not representable in witness rows".into(),
                );
            }
        }
    }
    // A marker on Fuse cannot implement dynamic operations on the
    // extension. Keep those existing operations and refuse the adapter
    // caller when a method would be missing from the generated impl.
    let mut fuse_blanket_traits = HashSet::new();
    if !fuse_blanket_users.is_empty() {
        let dynamic: HashSet<_> = program.functions.values()
            .filter(|f| f.todo.is_none())
            .flat_map(|f| f.operations.iter().map(|op| op.owner))
            .collect();
        for (key, tr) in fuse_blanket_users {
            let f = program.functions.get_mut(&key).unwrap();
            if f.todo.is_none() {
                if dynamic.contains(&tr) {
                    f.todo = Some("Fuse extension requires dynamic dispatch".into());
                } else {
                    fuse_blanket_traits.insert(tr);
                }
            }
        }
    }
    // A single external poll implements exactly Iterator::next. A port
    // requesting other iterator operations needs a larger contract.
    if !external_polls.is_empty() && program.functions.values().any(|f| {
        f.todo.is_none() && f.operations.iter().any(|op| {
            tcx.is_lang_item(op.owner, crate::LangItem::Iterator)
                && !tcx.is_lang_item(op.method, crate::LangItem::IteratorNext)
        })
    }) {
        for key in external_polls.values().flatten() {
            program.functions.get_mut(key).unwrap().todo = Some("external iterator operations".into());
        }
        external_polls.clear();
    }
    for (key, owner, bound) in writes {
        if unwritable.contains(&key) {
            continue;
        }
        if let Some(f) = program.functions.get_mut(&key) {
            ensure_generic_bound(&mut f.generics, &owner, &bound);
        }
    }

    let mut found_conflicts = false;
    for sites in const_sites.values().filter(|sites| sites.len() > 1) {
        for caller in sites.values().flatten() {
            if let Some(f) = program.functions.get_mut(caller)
                && f.todo.is_none()
            {
                f.todo = Some("overlapping const trait witness".into());
                found_conflicts = true;
            }
        }
    }
    if found_conflicts {
        program.propagate(&ids);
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
    if program.types.io_fmt_arguments_used.get() {
        // IO formatting also observes the write_str fragment boundary. The
        // pieces are in the exact order core::fmt::write passes them to the
        // writer; text remains the concatenated message for overrides that
        // inspect the arguments themselves.
        definitions.push(
            "pub struct BaIoFmtArguments { text: str, pieces: Vec<str>, literal: Option<str> }".to_owned(),
        );
    }
    if program.types.panic_location_used.get() {
        // rustc guarantees that a Location filename is valid immutable text;
        // line and column are the complete public position state.
        definitions.push(
            "pub struct BaLocation { file: str, line: u32, column: u32 }".to_owned(),
        );
    }
    if program.types.cow_param_used.get() {
        definitions.push(
            "pub enum BaCow<S> { Borrowed { field0: S }, Owned { field0: S } }".to_owned(),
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
    if program.types.any_error_used.get() {
        // The messages of an anyhow error, from the outermost context inwards.
        definitions.push("pub struct BaAnyError { chain: Vec<str> }".to_owned());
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
    let mut external_impls = HashMap::new();
    let mut bodies = HashMap::new();
    let mut loan_operations = BTreeMap::new();
    let mut loan_bounds = HashMap::<Key<'_>, Vec<(String, String)>>::new();
    let mut loan_forwards = HashMap::new();
    let mut detached = HashMap::new();
    let mut input_helpers = HashMap::new();
    let mut generic_calls = Vec::new();
    let mut iterator_methods = HashMap::new();
    let mut composite_indices: HashMap<Key, HashSet<(DefId, u32)>> = HashMap::new();
    for &id in &ids {
        if program.functions[&id].todo.is_none() {
            let (initial_body, initial_lower) = program.body(id);
            let fatal = initial_lower.fatal;
            let mut lowered = initial_body;
            let mut final_needs = initial_lower.effects.needs;
            let mut impls = initial_lower.external_impls;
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
                // Copy relaxation can fail after the callee has acquired
                // additional method bounds. Preserve its propagated bounds:
                // the relaxed body performs the same calls, so every witness
                // requirement propagated onto the speculative signature is
                // still demanded. Only the parameters the retry keeps can
                // carry them. The call move remains conditional on exclusive
                // callables, which are the edges the relaxation can rewrite.
                let preserve: Vec<(String, Vec<String>)> = program.functions[&id]
                    .generics
                    .iter()
                    .filter_map(|declaration| {
                        let (name, bounds) = declaration.split_once(": ")?;
                        Some((name.to_string(), bounds.split(" + ").map(str::to_string).collect()))
                    })
                    .collect();
                for (name, bounds) in preserve {
                    if retry.generics.iter().any(|d| d.split(':').next() == Some(name.as_str())) {
                        for bound in bounds {
                            // Copy discipline is exactly what the relaxation
                            // recomputes; only trait witnesses propagate.
                            if bound.trim() != "Copy" {
                                ensure_generic_bound(&mut retry.generics, &name, &bound);
                            }
                        }
                    }
                }
                let current = &program.functions[&id];
                if current.calls.iter().any(|call| {
                    program.functions[&call.target].callables.values().any(|cb| cb.exclusive)
                }) {
                    retry.calls = std::mem::take(&mut program.functions.get_mut(&id).unwrap().calls);
                }
                let signature_todo = retry.todo.clone();
                program.functions.insert(id, retry);
                if let Some(reason) = signature_todo {
                    lowered = Err(reason);
                } else {
                    let (retried_body, retried_lower) = program.body(id);
                    lowered = retried_body;
                    final_needs = retried_lower.effects.needs;
                    impls = retried_lower.external_impls;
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
                    if final_loans.is_empty() {
                        forward.retain(|(target, _)| {
                            calls.iter().filter(|call| call.target == *target).count() == 1
                        });
                        loan_forwards.insert(id, forward);
                    }
                    // Copy relaxation can replace the speculative signature. Restore
                    // the edges and service requirements of the accepted body for
                    // the remaining propagation passes.
                    function.effects.needs.extend(final_needs);
                    for call in calls {
                        if call.target.is_original() {
                            generic_calls.push((id, call.target));
                        }
                        if !function.calls.iter().any(|c| c.target == call.target) {
                            function.calls.push(call);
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
                            if let Some(owner) = operation.detached {
                                detached.insert(name.clone(), owner);
                            }
                            loan_operations.insert(name, (id, operation.initial_flag.is_some(), operation.detached.is_some()));
                        }
                    }
                    if !methods.is_empty() {
                        iterator_methods.insert(id, methods);
                    }
                    function.concrete_witnesses = final_concrete_witnesses;
                    external_impls.insert(id, impls);
                    bodies.insert(id, body);
                }
                Err(reason) => program.functions.get_mut(&id).unwrap().todo = Some(reason),
            }
        }
    }
    // Propagate along identity instantiations only. Every forwarding
    // function has one proven call to the selected target. Any other
    // call requiring a loan witness is rejected after propagation.
    loop {
        let mut changed = false;
        for (&caller, (target, renames)) in loan_forwards.iter()
            .flat_map(|(caller, targets)| targets.iter().map(move |target| (caller, target)))
        {
            if !loan_bounds.contains_key(&caller)
                && let Some(bounds) = loan_bounds.get(target).cloned()
            {
                // The witness stays on a parameter of the caller. A
                // concrete implementor would need its own implementation.
                let bounds: Vec<_> = bounds.iter()
                    .map(|(receiver, bound)| (rename_words(receiver, renames), rename_words(bound, renames)))
                    .collect();
                let function = program.functions.get_mut(&caller).unwrap();
                if !bounds.iter().all(|(receiver, _)| function.generics.iter()
                    .any(|g| g.split(':').next().map(str::trim) == Some(receiver)))
                {
                    continue;
                }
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
        if loan_bounds.contains_key(&target)
            && (!loan_bounds.contains_key(&caller)
                || !loan_forwards.get(&caller).is_some_and(|targets| {
                    let mut loans = targets.iter().filter(|(callee, _)| loan_bounds.contains_key(callee));
                    loans.next().is_some_and(|(callee, _)| *callee == target) && loans.next().is_none()
                }))
        {
            if let Some((param, code)) = input_provider::plan(
                &program, caller, &bodies, &loan_bounds, &loan_forwards, &detached, &mut input_helpers,
            ) {
                program.functions.get_mut(&caller).unwrap().generics.push(param);
                bodies.insert(caller, code);
                continue;
            }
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
            if method.kind == crate::lower::IteratorMethodKind::OptionSliceMut {
                ensure_generic_bound(&mut f.generics, &method.arguments[0], "std.Storable");
                // Outer None: no such slot. Inner None: the slot is empty.
                method_traits.insert(format!(
                    "pub trait {name}<Item> {{\n    fn take_at(mut arg0: Self, at: u64) -> Option<Option<Item>>\n}}"
                ));
                continue;
            }
            if method.kind == crate::lower::IteratorMethodKind::OptionSlice {
                method_traits.insert(format!(
                    "pub trait {name}<Item> {{\n    fn as_ref(arg0: Self) -> [Option<Item>] from {{ arg0 }}\n}}"
                ));
                continue;
            }
            let (params, inputs) = if method.kind == crate::lower::IteratorMethodKind::PrefixedCollect {
                ("Source, Item", "mut source: Source, move first: Item")
            } else if method.arguments.len() == 1 {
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
    // A handwritten source may use the structural Zip constructor only
    // when its converted left cursor uses default zip and lacks the
    // random-access specialization. Carry that contract through forwarders.
    let trait_method = |owner: DefId, name: &str| {
        tcx.associated_items(owner)
            .in_definition_order()
            .find(|item| item.is_fn() && item.name().as_str() == name)
            .map(|item| item.def_id)
    };
    let zip = iterator.and_then(|tr| trait_method(tr, "zip"));
    let conversion = into_iterator.and_then(|tr| trait_method(tr, "into_iter"));
    let mut needs_default_zip = false;
    for (&key, required) in &composite_indices {
        for &(owner, index) in required {
            if Some(owner) == zip {
                let param = tcx.generics_of(key.id).param_at(index as usize, tcx);
                let function = program.functions.get_mut(&key).unwrap();
                let source = type_param_name(param.name, index);
                ensure_generic_bound(&mut function.generics, &source, "BaDefaultZipSource");
                needs_default_zip = true;
            }
        }
    }
    if needs_default_zip {
        definitions.push("pub trait BaDefaultZipSource {}".into());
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
            // A fixed operand of a projected Zip needs an exact instance:
            // neither the left override nor a right blanket conversion can
            // be inferred from the generic Blood witnesses alone.
            if Some(owner) == zip || Some(owner) == conversion {
                if !matches!(actual.kind(), ty::Param(_)) {
                    program.functions.get_mut(caller).unwrap().todo =
                        Some("projected zip requires specialization".into());
                }
                continue;
            }
            // A composite cursor such as Fuse<I> cannot forward this
            // obligation as if its size_hint were the default on I.
            let size_hint = tcx.def_kind(owner) == DefKind::AssocFn
                && tcx.item_name(owner).as_str() == "size_hint";
            if !actual.has_non_region_param()
                || ((tcx.is_lang_item(owner, crate::LangItem::FusedIterator) || size_hint)
                    && !matches!(actual.kind(), ty::Param(_)))
            {
                transitive_witnesses
                    .entry(*caller)
                    .or_default()
                    .push((owner, actual));
            }
        }
    }
    // An std::io or IntoIterator bound met by a local type needs its emitted
    // implementation.
    // An inherited method has no translated body, so the caller stays a TODO.
    for (caller, callee, args) in &edge_list {
        if !program.functions[caller].calls.iter().any(|call| call.target == *callee) {
            continue;
        }
        for clause in tcx.param_env(callee.id).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else { continue };
            let bound = bound.skip_binder();
            let ty::Param(param) = *bound.self_ty().kind() else { continue };
            if tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, bound.def_id()) {
                if let Some(actual) = args.get(param.index as usize).and_then(|arg| arg.as_type()) {
                    program.into_iterator_demands.borrow_mut().push((*caller, actual));
                }
                continue;
            }
            if !std_io_trait(tcx, bound.def_id()) {
                continue;
            }
            if let Some(actual) = args.get(param.index as usize).and_then(|arg| arg.as_type())
                && matches!(actual.kind(), ty::Adt(adt, _) if adt.did().is_local())
            {
                concrete_witnesses.entry(*caller).or_default().push((bound.def_id(), actual));
            }
        }
    }
    // A concrete Iterator bound needs the actual trait implementation.
    // A default reduction above has a separate try_fold override check.
    for (caller, required) in concrete_witnesses {
        program.functions.get_mut(&caller).unwrap().concrete_witnesses.extend(required);
    }
    let mut supplied = HashSet::new();
    let mut witness_calls = Vec::new();
    // A concrete call may require a local blanket impl for a nominal
    // receiver. Re-prove the method bodies under the actual substitution.
    for &key in &ids {
        let function = &program.functions[&key];
        if function.todo.is_some() || !function.calls.iter().any(|call| {
            let callee = &program.functions[&call.target];
            !callee.callables.is_empty() && callee.effects.mutable.contains(&0)
        }) {
            continue;
        }
        for &(owner, actual) in &function.concrete_witnesses {
            if !owner.is_local() || !matches!(actual.kind(), ty::Adt(def, args)
                if def.did().is_local() && def.is_struct() && args.is_empty())
                || !program.types.is_copy(actual)
                || program.concrete_local_witness(owner, actual).is_some()
            {
                continue;
            }
            let mut lower = Lower::new(&program, key);
            if lower.callback_impl(owner, actual, actual).is_ok()
                && lower.operations.is_empty() && lower.method_witnesses.is_empty()
                && lower.calls.iter().all(|call| program.functions.get(&call.target).is_some_and(|callee| {
                    callee.todo.is_none() && callee.effects.fails.is_empty() && callee.effects.needs.is_empty()
                }))
            {
                supplied.insert((key, owner, actual));
                witness_calls.extend(lower.calls.into_iter().map(|call| (key, call)));
                external_impls.entry(key).or_default().extend(lower.external_impls);
            }
        }
    }
    shared_item_impl::supply(&program, &edge_list, &mut supplied, &mut witness_calls, &mut definitions);
    // A concrete predicate with an open trait argument needs an impl
    // parameter. Only discharge a single, fully resolved forwarding call.
    let mut predicate_impls = HashMap::new();
    for &(caller, callee, args) in &edge_list {
        let f = &program.functions[&caller];
        if f.todo.is_some() || f.nested_projections.is_empty()
            || !matches!(f.calls.as_slice(), [call] if call.target == callee)
        {
            continue;
        }
        let [(owner, actual)] = f.concrete_witnesses.as_slice() else { continue };
        if !owner.is_local() || program.concrete_local_witness(*owner, *actual).is_some() {
            continue;
        }
        for clause in tcx.param_env(callee.id).caller_bounds() {
            let Some(bound) = clause.as_trait_clause().and_then(|b| b.no_bound_vars()) else { continue };
            if bound.def_id() != *owner { continue; }
            let site = ty::EarlyBinder::bind(tcx, bound.trait_ref)
                .instantiate(tcx, args).skip_normalization();
            let Ok(site) = tcx.try_normalize_erasing_regions(
                ty::TypingEnv::post_analysis(tcx, caller.id),
                ty::Unnormalized::new_wip(site),
            ) else { continue };
            if site.self_ty() == *actual
                && let Some((imp, target)) = program.ordered_predicate_impl(caller, site)
                && supplied.insert((caller, *owner, *actual))
            {
                predicate_impls.insert(imp, (*owner, target));
                witness_calls.push((caller, Call {
                    target, handles_error: false, origins: vec![None; program.functions[&target].params.len()],
                }));
            }
        }
    }
    for (key, call) in witness_calls {
        program.functions.get_mut(&key).unwrap().calls.push(call);
    }
    // A generic call may still determine a local conversion completely.
    // Register the exact implementation only when every live demand for
    // this receiver selects that same row. The normal witness validation
    // still requires every operation to have a translated implementation.
    let split_demands: HashSet<_> = program.functions.values()
        .filter(|f| f.todo.is_none() && f.callback_projection.is_some())
        .flat_map(|f| f.concrete_witnesses.iter().copied())
        .collect();
    let mut scalar_impls = HashMap::<_, HashSet<_>>::new();
    for &(caller, callee, args) in &edge_list {
        let f = &program.functions[&caller];
        if f.todo.is_some() || !f.calls.iter().any(|call| call.target == callee) {
            continue;
        }
        for &(owner, actual) in &f.concrete_witnesses {
            if !split_demands.contains(&(owner, actual))
                || !owner.is_local() || !actual.is_integral() || wide_int(actual)
                || tcx.generics_of(owner).count() != 2 || !program.types.encodes_trait_type_parameters(owner)
                || !associated_types(tcx, owner).is_empty()
            {
                continue;
            }
            for clause in tcx.param_env(callee.id).caller_bounds() {
                let Some(bound) = clause.as_trait_clause().and_then(|b| b.no_bound_vars()) else { continue };
                if bound.def_id() != owner { continue; }
                let site = ty::EarlyBinder::bind(tcx, bound.trait_ref.args)
                    .instantiate(tcx, args).skip_normalization();
                if site.type_at(0) == actual {
                    scalar_impls.entry((owner, actual)).or_default().insert(site);
                }
            }
        }
    }
    for ((owner, _), sites) in scalar_impls {
        if sites.len() != 1 { continue; }
        let site = sites.into_iter().next().unwrap();
        if !site[1].as_type().is_some_and(|ty| ty.is_integral() && !wide_int(ty))
            || !tcx.associated_items(owner).in_definition_order().all(|item| {
                item.is_fn() && tcx.generics_of(item.def_id).count() == 2 && {
                    let sig = tcx.fn_sig(item.def_id).instantiate_identity().skip_binder();
                    matches!(sig.inputs(), [arg] if arg.is_param(1)) && sig.output().is_param(0)
                }
            })
        {
            continue;
        }
        if let Some(imp) = tcx.all_impls(owner).find(|&imp| {
            imp.is_local() && tcx.generics_of(imp).count() == 0
                && tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization().args == site
        }) {
            let implementations = program.types.trait_implementations.entry(owner).or_default();
            if !implementations.contains(&imp) {
                implementations.push(imp);
            }
        }
    }
    program.validate_concrete_witnesses(&ids, &transitive_witnesses, &supplied);
    for (&imp, &(owner, target)) in &predicate_impls {
        if program.functions[&target].todo.is_none() {
            program.types.trait_implementations.entry(owner).or_default().push(imp);
        }
    }
    // A generic call can fix a numeric parameter while its other arguments
    // remain generic. Resolve each required external constructor with rustc
    // before accepting the caller. Emit only the operations still in use.
    let mut scalar_constructors = HashMap::new();
    for &(caller, callee, args) in &edge_list {
        let f = &program.functions[&caller];
        if f.todo.is_some() || !f.calls.iter().any(|call| call.target == callee) {
            continue;
        }
        let mut supported = true;
        for &(owner, index) in &program.functions[&callee].traits {
            let Some(scalar) = args.get(index as usize).and_then(|arg| arg.as_type()) else {
                continue;
            };
            if owner.is_local() || tcx.is_diagnostic_item(rustc_span::sym::Default, owner)
                || !(matches!(scalar.kind(), ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64))
                    || (f.callback_projection.is_some() && scalar.is_integral() && !wide_int(scalar)))
                || tcx.generics_of(owner).count() != 1 || !associated_types(tcx, owner).is_empty()
            {
                continue;
            }
            let operations = program.functions.values()
                .filter(|f| f.todo.is_none())
                .flat_map(|f| &f.operations)
                .filter(|op| op.owner == owner && op.nested_witness.is_none());
            if !operations.clone().any(|op| op.arg_count == 0 && !op.constant && op.result == "Self") {
                continue;
            }
            for op in operations {
                if op.arg_count != 0 || op.constant || op.fallible || op.projection.is_some()
                    || tcx.trait_of_assoc(op.method) != Some(owner)
                    || scalar_constructors.entry((op.method, scalar)).or_insert_with(|| {
                        Lower::new(&program, caller).mir_scalar_constructor(op.method, scalar)
                    }).is_none()
                {
                    supported = false;
                    break;
                }
            }
        }
        if !supported {
            program.functions.get_mut(&caller).unwrap().todo =
                Some("unproven scalar constructor witness".into());
        }
    }
    mapped_terminal::finish(&mut program, &ids);
    let mut part_helpers = HashMap::new();
    for &id in &ids {
        let f = &program.functions[&id];
        if f.todo.is_none() && let Some((target, fields)) = f.write_parts.get() {
            let code = bodies.get(target).and_then(|body| {
                write_parts::helper(&program.functions[target], body, fields)
            });
            if let Some(code) = code && part_helpers.get(target).is_none_or(|old| *old == code) {
                part_helpers.insert(*target, code);
            } else {
                program.functions.get_mut(&id).unwrap().todo =
                    Some("formatter adapter requires disjoint receiver fields".into());
            }
        }
    }
    program.propagate(&ids);
    crate::lower::emit_state_methods(&mut program, &ids, &mut definitions);
    program.propagate(&ids);
    // Specializations can share a blanket impl only while the original
    // function actually supplies it for the same trait and receiver.
    loop {
        let mut changed = false;
        for (&key, impls) in &external_impls {
            if program.functions[&key].todo.is_some() {
                continue;
            }
            let original = Key::original(key.id);
            for (&(owner, _), witness) in impls {
                let crate::lower::CallbackImpl::Inherited { receiver } = witness else {
                    continue;
                };
                let generic = external_impls.get(&original).and_then(|m| m.get(&(owner, *receiver)));
                if !matches!(generic, Some(crate::lower::CallbackImpl::Generated { .. }))
                    || program.functions[&original].todo.is_some()
                {
                    program.functions.get_mut(&key).unwrap().todo =
                        Some("unavailable generic callback implementation".into());
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
        program.propagate(&ids);
    }
    let generic_impls = loop {
        let mut found = generic_impls::GenericImpls::default();
        let mut failed = Vec::new();
        for (&caller, sites) in &open_witnesses {
            if program.functions[&caller].todo.is_some() {
                continue;
            }
            for &(target, args) in sites {
                if let Err(reason) = program.generic_witnesses(caller, target, args, &mut found) {
                    failed.push((caller, reason));
                    break;
                }
            }
        }
        for &(caller, tr, implementor) in &open_trait_impls {
            if program.functions[&caller].todo.is_some() {
                continue;
            }
            let mut open = Vec::new();
            if let Err(reason) = program.generic_impl(tr, implementor, &mut open, &mut found) {
                failed.push((caller, reason));
                break;
            }
        }
        if failed.is_empty() {
            break found;
        }
        for (caller, reason) in failed {
            program.functions.get_mut(&caller).unwrap().todo = Some(reason);
        }
        program.propagate(&ids);
    };
    for (name, (id, has_flag, detached)) in loan_operations {
        let flag = if has_flag { ", initial: bool" } else { "" };
        if program.functions[&id].todo.is_none() {
            definitions.push(format!(
                "pub trait {name}<Input, Output> {{\n    fn invoke({}mut input: Input{flag}) -> Output\n}}",
                if detached { "" } else { "move visitor: Self, " }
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
        // Both associated types can already be parameters of this signature.
        for param in &tcx.generics_of(key.id).own_params {
            if !matches!(param.kind, ty::GenericParamDefKind::Type { .. }) {
                continue;
            }
            let term = Ty::new_param(tcx, param.index, param.name);
            let Some((path, index, middle)) = NestedProjection::from_bounds(tcx, key.id, term) else {
                continue;
            };
            for witness in paths.iter().filter(|w| w.path == path && w.index == index && w.slice.is_none()) {
                let root = tcx.generics_of(key.id).param_at(index as usize, tcx);
                let first = if f.projection_equalized_params.contains(&middle.index) {
                    projection_name(tcx, projection_owner_name(root.name, index), path.first)
                } else {
                    type_param_name(middle.name, middle.index)
                };
                let name = if f.projection_equalized_params.contains(&param.index) {
                    projection_name(tcx, projection_owner_name(middle.name, middle.index), path.second)
                } else {
                    type_param_name(param.name, param.index)
                };
                bounds.insert((
                    type_param_name(root.name, index),
                    format!("{}<{first}, {name}>", witness.name(tcx)),
                ));
            }
        }
        for (root, bound) in bounds {
            ensure_generic_bound(&mut f.generics, &root, &bound);
        }
    }
    for (key, f) in &mut program.functions {
        f.equalize_projections(tcx, iterator_methods.get(key).map_or(&[], Vec::as_slice));
    }

    forwarded_result::finish(&mut program, &ids, &mut bodies);
    // A caller can require more of a generic parameter than the generated
    // implementation. For byte-identical method bodies, prefer an existing
    // declaration whose bounds are already proved by the other callers.
    fn covered_by(weaker: &[String], stronger: &[String]) -> bool {
        weaker.len() == stronger.len() && weaker.iter().zip(stronger).all(|(a, b)| {
            let (head, needs) = a.split_once(": ").unwrap_or((a, ""));
            let (other, has) = b.split_once(": ").unwrap_or((b, ""));
            head == other && (needs.is_empty() || needs.split(" + ").all(|bound|
                has.split(" + ").any(|candidate| candidate == bound)))
        })
    }
    let mut callback_declarations = BTreeMap::<String, Vec<Vec<String>>>::new();
    for (key, impls) in external_impls {
        let f = &program.functions[&key];
        if f.todo.is_some() {
            continue;
        }
        for witness in impls.into_values() {
            let crate::lower::CallbackImpl::Generated { parameters, text } = witness else { continue };
            let params = f.generics.iter()
                .filter(|p| parameters.iter().any(|name| p.split(':').next() == Some(name)))
                .cloned()
                .collect::<Vec<_>>();
            let headers = callback_declarations.entry(text).or_default();
            if !headers.iter().any(|other| covered_by(other, &params)) {
                headers.retain(|other| !covered_by(&params, other));
                headers.push(params);
            }
        }
    }
    let mut callback_impls = BTreeSet::new();
    for (text, headers) in callback_declarations {
        for params in headers {
            if params.is_empty() {
                callback_impls.insert(format!("impl {text}"));
            } else {
                callback_impls.insert(format!("impl<{}> {text}", params.join(", ")));
            }
        }
    }
    definitions.extend(callback_impls);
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
        if f.todo.is_none() && let Some(code) = part_helpers.remove(&id) {
            definitions.push(code);
        }
        if f.todo.is_none() && let Some((head, body)) = input_helpers.remove(&id) {
            definitions.push(format!("{} {body}", f.finish_header(head, false)));
        }
        if f.todo.is_none() && f.read_dispatch.get() {
            definitions.push(f.code(&bodies[&id], false, true, None, true));
        }
        let code = match &f.todo {
            Some(reason) => format!("// TODO {path} at {loc}: {reason}").replace(['\n', '\r'], " "),
            None => f.code(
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
        if let Some(local) = id.id.as_local() {
            let span = tcx.hir_span_with_body(tcx.local_def_id_to_hir_id(local)).source_callsite();
            item["source"] = json!(tcx.sess.source_map().span_to_snippet(span).unwrap_or_default());
        }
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
    let display_text = requirements.iter().any(|(key, refs)| {
        program.functions[key].todo.is_none() && refs.iter().any(|(kind, _)| {
            matches!(kind, Witness::Method(name) if name.as_str() == "BaDisplayText")
        })
    });
    let display_pieces = requirements.iter().any(|(key, refs)| {
        program.functions[key].todo.is_none() && refs.iter().any(|(kind, _)| {
            matches!(kind, Witness::Method(name) if name.as_str() == "BaDisplayPieces")
        })
    });
    let display_witness = display_text || display_pieces;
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
                    match &op.witness {
                        Some(crate::lower::Witness::Named(name)) => name.clone(),
                        Some(crate::lower::Witness::Slice) => NestedWitness::slice_name(tcx, op.method),
                        _ => op.nested_witness.map_or_else(|| trait_name(tcx, op.owner), |w| w.name(tcx)),
                    },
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
            // A grouped operator already exposes its own typed witness.
            // Avoid a second empty trait and unrelated primitive impls.
            if f.group_fold.as_ref().is_some_and(|fold| fold.represents_operator(tcx, tr.def_id)) {
                continue;
            }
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
    let enumerate_type = program
        .types
        .external_definitions
        .borrow()
        .keys()
        .copied()
        .find(|id| {
            matches!(tcx.crate_name(id.krate).as_str(), "core" | "std")
                && matches!(
                    tcx.def_path_str(*id).as_str(),
                    "core::iter::Enumerate" | "std::iter::Enumerate"
                )
        })
        .map(|id| program.types.external_name(id));
    for (name, (id, operations)) in traits {
        let associated = associated_types(tcx, id);
        let encode_witness_parameters = program.types.encodes_trait_type_parameters(id)
            || name == crate::types::ASREF_SLICE_WITNESS;
        let mut params: Vec<_> = tcx
            .generics_of(id)
            .own_params
            .iter()
            .filter(|param| {
                encode_witness_parameters
                    && matches!(
                        param.kind,
                        ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
                    )
                    && param.name != rustc_span::kw::SelfUpper
            })
            .map(|param| {
                if matches!(param.kind, ty::GenericParamDefKind::Const { .. }) {
                    type_param_name(param.name, param.index)
                } else {
                    ident(param.name)
                }
            })
            .collect();
        params.extend(
            associated
                .iter()
                .map(|&item| projection_name(tcx, "Self", item)),
        );
        let nested = operations.values().find_map(|op| {
            op.nested_witness
                .filter(|w| w.slice.is_none())
                .map(|w| w.path)
        });
        if let Some(path) = nested {
            params.push(path.parameter(tcx));
        }
        let (blanket_iterators, borrows_input) = if tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, id) {
            synthesized_blanket_into_iterators(tcx, &program, &name, id, &operations)
        } else {
            (Vec::new(), false)
        };
        let declarations: Vec<_> = operations
            .values()
            .map(|operation| {
                // Blood checks the provenance of every implementation against
                // the trait declaration, including the identity on a slice cursor.
                if borrows_input
                    && tcx.trait_of_assoc(operation.method) == Some(id)
                    && tcx.item_name(operation.method).as_str() == "into_iter"
                    && !operation.declaration.contains(" from {")
                {
                    return format!("{} from {{ arg0 }}", operation.declaration);
                }
                iterator_reduction_trait_default(tcx, operation, &operations)
                    .or_else(|| iterator_find_trait_default(tcx, operation, &operations))
                    .or_else(|| io_write_fmt_trait_default(tcx, operation, &operations))
                    .or_else(|| io_write_all_trait_default(tcx, operation, &operations))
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
        if let Some(method) = operations.values().find_map(|op| match op.witness {
            Some(crate::lower::Witness::Slice) => Some(op.method),
            _ => op.nested_witness?.slice,
        }) {
            let mut implementations = BTreeSet::new();
            for &imp in program.types.all_trait_impls.get(&id).into_iter().flatten() {
                let Some(&target) = tcx.impl_item_implementor_ids(imp).get(&method) else {
                    continue;
                };
                let Some((field, field_ty)) = borrowed_field(tcx, target, hir::Mutability::Mut) else {
                    continue;
                };
                let ty::Array(_, length) = field_ty.kind() else {
                    continue;
                };
                let Some(length) = length.try_to_target_usize(tcx) else {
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
                let mut generics = f.generics.clone();
                for generic in &mut generics {
                    let parameter = generic.split(':').next().unwrap_or("").trim().to_owned();
                    if crate::program::storage::mentions(element, &parameter)
                        && !generic.contains("std.Storable")
                    {
                        generic.push_str(if generic.contains(':') { " + std.Storable" } else { ": std.Storable" });
                    }
                }
                let params = if generics.is_empty() {
                    String::new()
                } else {
                    format!("<{}>", generics.join(", "))
                };
                // Passing the generic array field itself would return a copy
                // or an escaping view. A whole array parameter is a loan.
                implementations.insert(format!(
                    "priv fn baArrayWith{length}<T: std.Storable>(mut source: [T; {length}], action: (mut [T]) -> ()) {{ action(mut source) }}"
                ));
                implementations.insert(format!(
                    "impl{params} {name}<{element}> for {ty} {{\n    fn with_slice(mut arg0: Self, action: (mut [{element}]) -> ()) -> () {{ baArrayWith{length}(mut arg0.{field}, action) }}\n}}"
                ));
            }
            definitions.extend(implementations);
            continue;
        }
        let partial_eq = tcx.is_lang_item(id, crate::LangItem::PartialEq);
        if params.is_empty() && !operations.is_empty() {
            let mut scalars: Vec<_> = scalar_constructors.keys().map(|&(_, ty)| ty).collect();
            scalars.sort_by_key(|ty| ty.to_string());
            scalars.dedup();
            for scalar in scalars {
                let methods = operations.values().map(|op| {
                    let value = scalar_constructors.get(&(op.method, scalar))?.as_ref()?;
                    Some(format!("fn {}() -> Self {{ {value} }}", op.name))
                }).collect::<Option<Vec<_>>>();
                if let Some(methods) = methods {
                    definitions.push(format!(
                        "impl {name} for {scalar} {{\n    {}\n}}", methods.join("\n    ")
                    ));
                }
            }
        }
        let local_impls = if partial_eq && operations.is_empty()
            || (tcx.is_diagnostic_item(rustc_span::sym::AsRef, id)
                && name != crate::types::ASREF_SLICE_WITNESS)
        {
            // The historical flattened AsRef witness is supplied by existing
            // providers. Automatic rows cannot prove that one implementor
            // covers every concrete target gathered in that shared trait;
            // slice targets use the separate parameterized witness instead.
            Vec::new()
        } else if name == crate::types::ASREF_SLICE_WITNESS {
            program.witness_impls_filtered(id, |imp| {
                let tr = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization();
                crate::types::asref_slice_target(tcx, id, tr.args).is_some()
            })
        } else {
            program.witness_impls(id)
        };
        // Projected integers can carry a formatting bound even when the
        // actual conversion lives on the projection owner's witness.
        let display_marker = display_witness && operations.is_empty()
            && tcx.is_diagnostic_item(rustc_span::sym::Display, id);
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
        if (radix_trait || display_marker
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
            } else if display_marker {
                &["bool"][..]
            } else {
                &[][..]
            };
            'implementors: for implementor in primitive_impls.iter().chain(clone_scalars).copied() {
                if (radix_trait || display_marker) && matches!(implementor, "f32" | "f64") {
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
                    if tcx.is_diagnostic_item(rustc_span::sym::Hash, id)
                        && method_name == "hash"
                        && matches!(operation.method_types.as_slice(), [(_, hasher)] if program.types.default_hasher(*hasher))
                    {
                        let width = &implementor[1..];
                        let value = if implementor.starts_with('i') {
                            format!("arg0.to_u{width}()")
                        } else {
                            "arg0".to_owned()
                        };
                        methods.push(format!(
                            "fn {}(arg0: Self, mut arg1: BaSip) -> () {{ baSipWriteU{width}(mut arg1, {value}) }}",
                            operation.name
                        ));
                        continue;
                    }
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
        if tcx.is_lang_item(id, crate::LangItem::Iterator) {
            for ((wrapper, item), users) in &external_polls {
                if users.iter().any(|key| program.functions[key].todo.is_none()) {
                    definitions.push(format!(
                        "pub trait BaPoll_{wrapper} {{
    fn next(mut arg0: {wrapper}<Self>) -> Option<{item}>
}}

impl<R: BaPoll_{wrapper}> {name}<{item}> for {wrapper}<R> {{
    fn next(mut this: {wrapper}<R>) -> Option<{item}> {{ BaPoll_{wrapper}.next(mut this) }}
}}"
                    ));
                }
            }
        }
        if tcx.crate_name(id.krate).as_str() == "core"
            && tcx.is_lang_item(id, crate::LangItem::Iterator)
            && let Some(enumerate) = &enumerate_type
            && let Some(implementation) =
                enumerate_iterator_implementation(tcx, &name, enumerate, &operations)
        {
            definitions.push(implementation);
        }
        // A demanded blanket row over an adapter is a pure marker:
        // coherence confines the dispatch to the single blanket, the blanket
        // implements no items, and Blood resolves every method through the
        // trait defaults, so the row carries no bodies at all.
        if fuse_blanket_traits.contains(&id)
            && let Some(fuse) = &fuse_type
        {
            let iterator = tcx.lang_items().iterator_trait().expect("Iterator is a lang item");
            let iterator_name = trait_name(tcx, iterator);
            definitions.push(format!(
                "impl<I_Item, I: {iterator_name}<I_Item>> {name}<I_Item> for {fuse}<I> {{}}"
            ));
        }
        if enumerate_blanket_traits.contains(&id)
            && let Some(enumerate) = &enumerate_type
        {
            let iterator = tcx.lang_items().iterator_trait().expect("Iterator is a lang item");
            let iterator_name = trait_name(tcx, iterator);
            definitions.push(format!(
                "impl<I_Item, I: {iterator_name}<I_Item>> {name}<(u64, I_Item)> for {enumerate}<I> {{}}"
            ));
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
        if workspace.is_some()
            && tcx.is_diagnostic_item(rustc_span::sym::AsRef, id)
            && name == crate::types::trait_name(tcx, id)
            && let [operation] = operations.values().collect::<Vec<_>>()[..]
            && let Some((_, path)) = program.functions.iter().find_map(|(key, f)| {
                (f.todo.is_none() && key.args.is_none() && key.id.is_local())
                    .then(|| crate::workspace::path_view_param(tcx, key.id, f))
                    .flatten()
            })
        {
            definitions.push(format!(
                "impl {name} for {path} {{\n    fn {}(arg0: {path}) -> {path} {{ {path} {{ encoded: arg0.encoded.clone() }} }}\n}}",
                operation.name
            ));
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
            definitions.extend(blanket_iterators);
            // The blanket impl hands a local iterator back unchanged.
            if let [operation] = operations.values().collect::<Vec<_>>().as_slice()
                && operation.name == "into_iter"
            {
                let mut identities = BTreeMap::new();
                for &(caller, actual) in program.into_iterator_demands.borrow().iter() {
                    let actual = tcx.erase_and_anonymize_regions(actual);
                    if program.functions[&caller].todo.is_some()
                        || !matches!(actual.kind(), ty::Adt(def, _) if def.did().is_local())
                        || actual.has_non_region_param()
                        || program.concrete_local_witness(id, actual).is_some()
                    {
                        continue;
                    }
                    let types: Option<Vec<_>> = associated.iter()
                        .map(|&item| implemented_type(tcx, actual, item))
                        .collect();
                    let Some(types) = types else { continue };
                    if !types.iter().any(|&ty| tcx.erase_and_anonymize_regions(ty) == actual) {
                        continue;
                    }
                    let (Ok(implementor), Ok(arguments)) = (
                        program.types.blood(actual),
                        types.iter().map(|&ty| program.types.blood(ty)).collect::<Result<Vec<_>, _>>(),
                    ) else { continue };
                    identities.insert(implementor, arguments);
                }
                for (implementor, arguments) in identities {
                    definitions.push(format!(
                        "impl {name}<{}> for {implementor} {{\n    fn into_iter(move arg0: Self) -> {implementor} {{ arg0 }}\n}}",
                        arguments.join(", "),
                    ));
                }
            }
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
        if tcx.is_diagnostic_item(rustc_span::sym::Default, id) {
            let vectors: BTreeSet<_> = program.functions.values()
                .filter(|f| f.todo.is_none())
                .flat_map(|f| &f.concrete_witnesses)
                .filter(|(owner, actual)| *owner == id && actual.ty_adt_def()
                    .is_some_and(|def| tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())))
                .filter_map(|&(_, actual)| program.types.blood(actual).ok())
                .collect();
            for vector in vectors {
                let method = if operations.contains_key("default") {
                    format!("fn default() -> {vector} {{ [] }}")
                } else {
                    String::new()
                };
                definitions.push(format!("impl {name} for {vector} {{\n    {method}\n}}"));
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
        if id.is_local() && operations.is_empty() && nested.is_none() {
            let mut markers = BTreeMap::new();
            for &(owner, actual) in program.functions.values()
                .filter(|f| f.todo.is_none())
                .flat_map(|f| &f.concrete_witnesses)
            {
                let Ok(implementor) = program.types.blood(actual) else { continue };
                if owner != id || local_impls.iter().any(|(_, _, known)| *known == implementor)
                    || !program.blanket_marker_holds(id, actual)
                {
                    continue;
                }
                let arguments: Option<Vec<_>> = associated.iter()
                    .map(|&item| program.types.blood(implemented_type(tcx, actual, item)?).ok())
                    .collect();
                if let Some(arguments) = arguments {
                    markers.insert(implementor, arguments);
                }
            }
            for (implementor, arguments) in markers {
                let arguments = if arguments.is_empty() { String::new() } else { format!("<{}>", arguments.join(", ")) };
                definitions.push(format!("impl {name}{arguments} for {implementor} {{}}"));
            }
        }
        for (imp, implementor_ty, implementor) in local_impls {
            let sites = const_sites.get(&(id, implementor.clone()));
            if sites.is_some_and(|sites| sites.len() > 1) {
                continue;
            }
            // A free const on the impl needs a single concrete call site.
            // Keep the existing emission path for non-const traits.
            let instantiation = sites.and_then(|sites| sites.keys().next().copied());
            if encode_witness_parameters && instantiation.is_none()
                && tcx.generics_of(imp).own_params.iter().any(|param| {
                    matches!(param.kind, ty::GenericParamDefKind::Const { .. })
                })
            {
                continue;
            }
            let imp_trait = tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization();
            let mut trait_arguments = Vec::new();
            let mut trait_substitutions = Vec::new();
            let mut impl_substitutions = Vec::new();
            let mut impl_generics = String::new();
            if let Some(&(_, target)) = predicate_impls.get(&imp) {
                let declaration = &program.functions[&target].generics[0];
                let parameter = declaration.split(':').next().unwrap().trim().to_string();
                impl_substitutions.push((parameter.clone(), parameter));
                impl_generics = format!("<{declaration}>");
            }
            let mut trait_arguments_supported = true;
            for formal in &tcx.generics_of(id).own_params {
                if !encode_witness_parameters
                    || !matches!(
                        formal.kind,
                        ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
                    )
                    || formal.name == rustc_span::kw::SelfUpper
                {
                    continue;
                }
                if matches!(formal.kind, ty::GenericParamDefKind::Const { .. }) {
                    let Some(actual) = imp_trait
                        .args
                        .get(formal.index as usize)
                        .and_then(|arg| arg.as_const())
                    else {
                        trait_arguments_supported = false;
                        break;
                    };
                    let required = instantiation
                        .map(|args| args.const_at(formal.index as usize))
                        .unwrap_or(actual);
                    let Ok(rendered) = program.types.const_argument(required) else {
                        trait_arguments_supported = false;
                        break;
                    };
                    if let ty::ConstKind::Param(param) = actual.kind() {
                        impl_substitutions.push((
                            type_param_name(param.name, param.index),
                            rendered.clone(),
                        ));
                    }
                    trait_substitutions.push((
                        type_param_name(formal.name, formal.index),
                        rendered.clone(),
                    ));
                    trait_arguments.push(rendered);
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
                if let Some(method) = program.projected_comparison(operation, implementor_ty) {
                    methods.push(method);
                    continue;
                }
                if let Some(method) = crate::lower::num_cast_impl(tcx, operation, implementor_ty) {
                    methods.push(method);
                    continue;
                }
                if let Some(crate::lower::Witness::ImplOrdinal(impls)) = &operation.witness {
                    let Some(index) = impls.iter().position(|&id| id == imp) else {
                        supported = false;
                        break;
                    };
                    methods.push(format!("{} {{ {index}u32 }}", operation.declaration));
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
                        if operation.method == assoc {
                            let Some(bytes) = crate::lower::layout_bytes(tcx, dispatch_ty) else {
                                supported = false;
                                break;
                            };
                            methods.push(format!("fn {}() -> u64 {{ {bytes}u64 }}", operation.name));
                            continue;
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
                // Collecting drives the implementor itself. Its item projection
                // names only the element, which is no iterator to dispatch on.
                if operation.name == "item_collect_Vec_Self_Item_" {
                    let Some(method) = synthesized_iterator_reduction(
                        &program, operation, (imp, implementor_ty), &implementor, &associated, &arguments,
                        &trait_substitutions,
                    ) else {
                        supported = false;
                        break;
                    };
                    methods.push(method);
                    continue;
                }
                if operation.name == "item_clone"
                    && let Some(method) = synthesized_iterator_reduction(
                        &program, operation, (imp, implementor_ty), &implementor, &associated, &arguments,
                        &trait_substitutions,
                    )
                {
                    methods.push(method);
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
                    || iterator_find_trait_default(tcx, operation, &operations).is_some()
                    || io_write_fmt_trait_default(tcx, operation, &operations).is_some()
                    || io_write_all_trait_default(tcx, operation, &operations).is_some())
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
                    &program,
                    operation,
                    (imp, implementor_ty),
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
                if let Some(crate::lower::Witness::MapExchange(fields)) = &operation.witness {
                    let Some(field) = fields.get(&dispatch_imp) else {
                        supported = false;
                        break;
                    };
                    methods.push(format!(
                        "{} {{ std.mem.replace(mut arg0.{field}, move arg1) }}",
                        operation.declaration
                    ));
                    continue;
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
                    } else if let Some((_, actual)) = impl_substitutions
                        .iter()
                        .find(|(formal, _)| formal == name)
                    {
                        actual.clone()
                    } else if let Some((_, actual)) = trait_substitutions
                        .iter()
                        .find(|(formal, _)| formal == name)
                    {
                        actual.clone()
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
                        // The ToString witness is only materialized for
                        // supported text representations. An arbitrary Rust
                        // Display impl does not supply the Blood operation.
                        let string_impls = program.std_to_string_impls.borrow();
                        if let Some((_, bounds)) = generic.split_once(':')
                            && string_impls.iter().any(|(owner, _)| {
                                let required = trait_name(tcx, *owner);
                                bounds.split('+').any(|b| b.trim() == required)
                                    && !string_impls.iter().any(|(tr, ty)| tr == owner && ty == &value)
                            })
                        {
                            generic_defaults = false;
                            break;
                        }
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
            let arguments = if witness_arguments.is_empty() {
                String::new()
            } else {
                format!("<{}>", witness_arguments.join(", "))
            };
            let definition = format!(
                "impl{impl_generics} {name}{arguments} for {implementor} {{\n    {}\n}}",
                methods.join("\n    ")
            );
            if !definitions.contains(&definition) {
                definitions.push(definition);
            }
        }
    }
    definitions.extend(generic_impls.definitions.into_values());
    // Concrete payloads are discovered while lowering specialized bodies.
    if let Some(declaration) = program.types.opaque_error_declaration() {
        definitions.push(declaration);
    }
    let mut emitted = BTreeSet::new();
    if program.types.helpers.borrow().contains("baSipNew") {
        let big = tcx.data_layout.endian == rustc_abi::Endian::Big;
        definitions.push(format!("priv fn baSipNativeBigEndian() -> bool {{ {big} }}"));
    }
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
        definitions.insert(0, libm_service(tcx.sess.target.env.desc() == "msvc", used_external.contains("BaFfi.apple_sincos")));
    }
    // A clock consumer can inspect only is_ok(), leaving both payload
    // types implicit in the body but required by the service signature.
    let clock_used = used_external.contains("BaClock.since_unix_epoch(");
    let mut witness_types = String::new();
    for (name, declaration) in program.types.witness_declarations.borrow().iter() {
        if used_external.contains(name)
            || (clock_used && matches!(name.as_str(), "BaDuration" | "BaDurationError"))
            || (name == "BaFileMetadata" && used_external.contains("BaFileStatus."))
        {
            // A witness may be the only reference to an external payload,
            // for example when a caller only tests whether an Option is Some.
            witness_types.push('\n');
            witness_types.push_str(declaration);
            definitions.push(declaration.clone());
        }
    }
    if let Some(fuse) = fused_fold
        && used_external.contains(&fuse)
        && used_external.contains("BaIteratorFold")
    {
        definitions.push(fuse_fold_implementation(&fuse));
    }
    // Demand-registered fold witness implementations. Only impls whose
    // classification produced a sound body are emitted; a refused demand
    // leaves the instantiation failing visibly instead of silently wrong.
    definitions.extend(program.fold_witness_impls.borrow().values().flatten().cloned());
    // Concrete primitive instantiations of the eq machine still reference
    // the cross witness in the generic signature type. Rows for the scalar
    // pairs are primitive equality, exactly the Rust PartialEq behavior for
    // these types.
    if used_external.contains("BaCrossPartialEq") {
        for scalar in ["bool", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64"] {
            definitions.push(format!(
                "impl BaCrossPartialEq<{scalar}> for {scalar} {{ fn eq(arg0: Self, arg1: {scalar}) -> bool {{ arg0 == arg1 }} }}"
            ));
        }
    }
    let scalars = ["bool", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f32", "f64"];
    if requirements.iter().any(|(key, refs)| {
        program.functions[key].todo.is_none() && refs.iter().any(|(kind, _)| {
            matches!(kind, Witness::Method(name) if name.as_str() == "BaRustSize")
        })
    }) {
        definitions.push("pub trait BaRustSize { fn bytes() -> u64 }".into());
        for scalar in scalar_layouts {
            let bytes = crate::lower::layout_bytes(tcx, scalar).expect("scalar layout");
            definitions.push(format!(
                "impl BaRustSize for {scalar} {{ fn bytes() -> u64 {{ {bytes}u64 }} }}"
            ));
        }
    }
    if display_text {
        scalar_text_witnesses(&mut definitions, "BaDisplayText", "render");
    }
    if display_pieces {
        scalar_piece_witnesses(&mut definitions);
    }
    if let Some(debug) = tcx.get_diagnostic_item(rustc_span::sym::Debug)
        && used_external.contains(&format!("{}.debug_text(", trait_name(tcx, debug)))
    {
        let name = trait_name(tcx, debug);
        scalar_text_witnesses(&mut definitions, &name, "debug_text");
        for vector in debug_vectors {
            let item = format!("text.push({name}.debug_text(value[at]))");
            let sequence = crate::lower::debug_sequence("text", "value", "at", &item);
            definitions.push(format!(
                "impl {name} for {vector} {{ fn debug_text(value: Self) -> str {{
    let text = \"\".clone()
    {sequence}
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
        for (header, ty) in &generic_impls.copies {
            definitions.push(format!("impl{header} {name} for {ty} {{\n{body}\n}}"));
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
    definitions.extend(program.types.referenced_declarations(&(used_external + &witness_types)));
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
    let lenders = program.functions.iter()
        .filter(|(key, _)| tcx.def_kind(key.id).is_fn_like())
        .filter(|(key, _)| {
            let output = tcx.fn_sig(key.id).instantiate_identity().skip_normalization().output().skip_binder();
            lends_mutably(tcx, output, &mut HashSet::new())
        })
        .map(|(_, f)| f.name.clone())
        .collect();
    normalize_storage(&mut output, &lenders, program.types.imported_cow.as_deref());
    if workspace.is_none() && std::env::var_os("BA_MIR_FALLBACK").is_some() {
        let originals = ids
            .iter()
            .filter(|k| k.is_original())
            .map(|&k| (program.functions[&k].name.clone(), k.id))
            .collect();
        crate::arena::translate(tcx, originals, &mut output);
    }
    output
}

fn lends_mutably<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>, seen: &mut HashSet<Ty<'tcx>>) -> bool {
    ty.walk().filter_map(|part| part.as_type()).any(|part| match *part.kind() {
        ty::Ref(_, _, hir::Mutability::Mut) => true,
        ty::Adt(def, args) => seen.len() < 256 && seen.insert(part)
            && def.all_fields().any(|field| {
                lends_mutably(tcx, field.ty(tcx, args).skip_normalization(), seen)
            }),
        _ => false,
    })
}

fn normalize_storage(output: &mut serde_json::Value, lenders: &HashSet<String>, cow: Option<&str>) {
    let mut slots = Vec::new();
    for group in ["functions", "derived", "instances"] {
        for index in 0..output[group].as_array().map_or(0, Vec::len) {
            if output[group][index]["todo"].is_null() && output[group][index]["code"].is_string() {
                slots.push(format!("/{group}/{index}/code"));
            }
        }
    }
    for index in 0..output["definitions"].as_array().map_or(0, Vec::len) {
        slots.push(format!("/definitions/{index}"));
    }
    let mut texts: Vec<String> = slots.iter()
        .map(|slot| output.pointer(slot).and_then(|text| text.as_str()).unwrap_or("").to_owned())
        .collect();
    // A concrete Cow<str> can fill a Cow<S> parameter, so both must be one
    // type, declared by the first crate of the dependency chain that needs it.
    let own = texts.iter().any(|text| text.starts_with("pub enum BaCow<S>"));
    if own || cow.is_some() {
        let name = cow.unwrap_or("BaCow");
        for text in &mut texts {
            if cow.is_some() && text.starts_with("pub enum BaCow<S>")
                || text.starts_with("pub enum BaCowStr ")
            {
                text.clear();
            } else if cow.is_some() {
                *text = text.replace("BaCow<", &format!("{name}<"));
            }
            *text = text.replace("BaCowStr", &format!("{name}<str>"));
        }
    }
    let added = storage::normalize(&mut texts, lenders);
    for (slot, text) in slots.iter().zip(texts) {
        if let Some(value) = output.pointer_mut(slot) {
            *value = json!(text);
        }
    }
    if let Some(definitions) = output["definitions"].as_array_mut() {
        definitions.extend(added.into_iter().map(|text| json!(text)));
    }
}
